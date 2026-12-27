//! Coalescing background persistence queue for UI-thread callers.
//!
//! Volume/EQ drags, window moves and progress ticks fire far faster than disk or
//! SQLite needs to be touched. `submit` only records the latest closure per key
//! and wakes a single dedicated worker; all closures for one key are serialized
//! and a stale in-flight write is skipped if a newer value has already replaced it.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

type JobFn = Box<dyn FnOnce() + Send + 'static>;

struct Pending {
    due: Instant,
    gen: u64,
    job: JobFn,
}

struct Inner {
    jobs: HashMap<String, Pending>,
    next_gen: u64,
    latest_gen: HashMap<String, u64>,
}

pub struct Coalescer {
    inner: Mutex<Inner>,
    cv: Condvar,
    /// Serializes actual job execution. Always acquired BEFORE `inner` if both
    /// are needed, so lock order never inverts.
    exec_lock: Mutex<()>,
}

impl Coalescer {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                jobs: HashMap::new(),
                next_gen: 0,
                latest_gen: HashMap::new(),
            }),
            cv: Condvar::new(),
            exec_lock: Mutex::new(()),
        }
    }

    pub fn submit<F>(&self, key: &str, delay: Duration, job: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.next_gen += 1;
        let gen = inner.next_gen;
        inner.latest_gen.insert(key.to_string(), gen);
        inner.jobs.insert(
            key.to_string(),
            Pending {
                due: Instant::now() + delay,
                gen,
                job: Box::new(job),
            },
        );
        drop(inner);
        self.cv.notify_one();
    }

    /// Cancel any queued write for `key` and run `job` synchronously now, after
    /// any already-running write for that key finishes. Used on exit paths.
    pub fn replace_now<F>(&self, key: &str, job: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let _serial = self.exec_lock.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.jobs.remove(key);
            inner.next_gen += 1;
            let next_gen = inner.next_gen;
            inner.latest_gen.insert(key.to_string(), next_gen);
        }
        job();
    }

    /// Drain every queued write synchronously (exit path). Skips superseded jobs.
    pub fn flush_all_now(&self) {
        let _serial = self.exec_lock.lock().unwrap_or_else(|e| e.into_inner());
        let batch: Vec<Pending> = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.jobs.drain().map(|(_, p)| p).collect()
        };
        for item in batch {
            let current = {
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.latest_gen.values().any(|g| *g == item.gen)
            };
            if current {
                (item.job)();
            }
        }
    }

    /// Wait up to `max_wait` for due jobs; returns due jobs removed from queue.
    fn next_batch(&self, max_wait: Duration) -> Vec<(String, Pending)> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + max_wait;
        loop {
            let now = Instant::now();
            let due_keys: Vec<String> = inner
                .jobs
                .iter()
                .filter(|(_, item)| item.due <= now)
                .map(|(k, _)| k.clone())
                .collect();
            if !due_keys.is_empty() {
                return due_keys
                    .into_iter()
                    .filter_map(|k| inner.jobs.remove(&k).map(|p| (k, p)))
                    .collect();
            }
            if now >= deadline {
                return Vec::new();
            }
            let wake_at = inner
                .jobs
                .values()
                .map(|item| item.due)
                .min()
                .map(|d| d.min(deadline))
                .unwrap_or(deadline);
            let wait = wake_at.saturating_duration_since(now);
            let (guard, _) = self
                .cv
                .wait_timeout(inner, wait)
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
        }
    }

    fn run_one(&self, key: String, item: Pending) {
        let _serial = self.exec_lock.lock().unwrap_or_else(|e| e.into_inner());
        let current = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.latest_gen.get(&key).copied() == Some(item.gen)
        };
        if current {
            (item.job)();
        }
    }

    pub fn start_worker(self: &Arc<Self>) {
        let this = self.clone();
        let _ = std::thread::Builder::new()
            .name("rgmusic-persist".into())
            .spawn(move || loop {
                let batch = this.next_batch(Duration::from_millis(500));
                for (key, item) in batch {
                    this.run_one(key, item);
                }
            });
    }
}

fn global() -> &'static Arc<Coalescer> {
    static CELL: OnceLock<Arc<Coalescer>> = OnceLock::new();
    CELL.get_or_init(|| {
        let c = Arc::new(Coalescer::new());
        c.start_worker();
        c
    })
}

/// Enqueue a background write; newer submissions for `key` replace older ones.
pub fn submit<F>(key: impl Into<String>, delay: Duration, job: F)
where
    F: FnOnce() + Send + 'static,
{
    global().submit(&key.into(), delay, job);
}

/// Cancel queued write for `key` and execute `job` synchronously right now.
pub fn replace_now<F>(key: &str, job: F)
where
    F: FnOnce() + Send + 'static,
{
    global().replace_now(key, job);
}

/// Execute all queued writes synchronously (call on exit before process teardown).
pub fn flush_all_now() {
    global().flush_all_now();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn rapid_submissions_coalesce_and_latest_value_wins() {
        let c = Arc::new(Coalescer::new());
        let counter = Arc::new(AtomicUsize::new(0));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        for i in 0..30 {
            let recorded = recorded.clone();
            let counter = counter.clone();
            c.submit("volume", Duration::from_millis(20), move || {
                counter.fetch_add(1, Ordering::SeqCst);
                recorded.lock().unwrap().push(i);
            });
        }
        // Nothing runs before the quiet window elapses.
        assert_eq!(counter.load(Ordering::SeqCst), 0);
        std::thread::sleep(Duration::from_millis(60));
        let batch = c.next_batch(Duration::from_millis(50));
        assert_eq!(batch.len(), 1, "same key must coalesce into one pending job");
        for (key, item) in batch {
            c.run_one(key, item);
        }
        assert_eq!(*recorded.lock().unwrap(), vec![29]);
    }

    #[test]
    fn replace_now_overrides_queued_job_without_rerunning_it() {
        let c = Coalescer::new();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_a = log.clone();
        c.submit("session", Duration::from_secs(30), move || {
            log_a.lock().unwrap().push("old");
        });
        let log_b = log.clone();
        c.replace_now("session", move || {
            log_b.lock().unwrap().push("new");
        });
        assert_eq!(*log.lock().unwrap(), vec!["new"]);
        // Old job was removed and its generation invalidated.
        let batch = c.next_batch(Duration::from_millis(10));
        assert!(batch.is_empty());
    }

    #[test]
    fn flush_all_now_runs_each_pending_key_once() {
        let c = Coalescer::new();
        let count = Arc::new(AtomicUsize::new(0));
        for key in ["a", "b", "c", "a"] {
            let count = count.clone();
            c.submit(key, Duration::from_secs(30), move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
        }
        c.flush_all_now();
        assert_eq!(count.load(Ordering::SeqCst), 3);
        assert!(c.next_batch(Duration::from_millis(5)).is_empty());
    }
}
