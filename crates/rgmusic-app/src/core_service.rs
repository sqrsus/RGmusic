//! Thin bridge between the UI-agnostic core and the GPUI shell.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_channel::{Receiver, Sender};
use parking_lot::Mutex;

use rgmusic_core::db;
use rgmusic_core::engine::{Engine, TrackInfo};
use rgmusic_core::eq::EqShared;
use rgmusic_core::events::{CoreEvent, EventBus};
use rgmusic_core::host::Host;
use rgmusic_core::models::TrackMeta;
use rgmusic_core::smtc::SmtcMsg;
use rgmusic_core::AppCore;

use rgmusic_platform::media::MediaMsg;

use crate::online::{OnlineCard, OnlineSource, OnlineTrack};

mod jobs;

const TASK_WORKERS: usize = 8;
const LONG_TASK_WORKERS: usize = 4;

type BoxTask = Box<dyn FnOnce() + Send + 'static>;

fn make_pool(name_prefix: &str, workers: usize) -> Sender<BoxTask> {
    // bounded 队列使 try_send 在满队列时返回 Full，从而触发 fallback 分支
    let (tx, rx) = async_channel::bounded::<BoxTask>(128);
    for worker in 0..workers {
        let rx = rx.clone();
        let _ = std::thread::Builder::new()
            .name(format!("{name_prefix}-{worker}"))
            .spawn(move || {
                while let Ok(task) = rx.recv_blocking() {
                    task();
                }
            });
    }
    tx
}

fn task_pool() -> &'static Sender<BoxTask> {
    static POOL: std::sync::OnceLock<Sender<BoxTask>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| make_pool("rgmusic-task", TASK_WORKERS))
}

fn long_task_pool() -> &'static Sender<BoxTask> {
    static POOL: std::sync::OnceLock<Sender<BoxTask>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| make_pool("rgmusic-long-task", LONG_TASK_WORKERS))
}

fn dispatch(pool: &Sender<BoxTask>, task: BoxTask, fallback_name: &str) {
    match pool.try_send(task) {
        Ok(()) => {}
        Err(async_channel::TrySendError::Full(original))
        | Err(async_channel::TrySendError::Closed(original)) => {
            let _ = std::thread::Builder::new()
                .name(fallback_name.into())
                .spawn(move || original());
        }
    }
}

/// 交互式短任务（搜索、点播、歌单查询、设置等）使用独立池，不被长下载占用。
fn spawn_task<F>(task: F)
where
    F: FnOnce() + Send + 'static,
{
    dispatch(task_pool(), Box::new(task), "rgmusic-task-fallback");
}

/// 长耗时任务（下载、更新包下载）走独立池，避免阻塞点播与搜索。
fn spawn_long_task<F>(task: F)
where
    F: FnOnce() + Send + 'static,
{
    dispatch(long_task_pool(), Box::new(task), "rgmusic-long-fallback");
}

#[derive(Debug, Clone)]
pub enum CoreSignal {
    WebdavServers(Vec<rgmusic_core::webdav::WebDavServer>),
    WebdavDir {
        listing: Option<rgmusic_core::webdav::WebDavListing>,
        tracks: Vec<OnlineTrack>,
        req_id: u64,
        error: Option<String>,
    },
    LibraryReloaded,
    LibraryLoaded {
        tracks: Vec<TrackMeta>,
        playlists: Vec<(i64, String, usize, Vec<i64>)>,
    },
    FolderAdded(Result<bool, String>),
    PlaylistCreated {
        name: String,
        result: Result<i64, String>,
    },
    LocalPlayResult {
        req: u64,
        resume_pos: Option<u64>,
        error: Option<String>,
    },
    SleepDeadline(Option<u64>),
    TagUpdated(TrackMeta),
    Lyrics {
        track_id: i64,
        payload: rgmusic_core::models::LyricsPayload,
    },
    LyricsError {
        track_id: i64,
        message: String,
    },
    UpdateChecked(Option<rgmusic_core::updater::UpdateInfo>),
    UpdateDownloaded(String),
    UpdateDownloadFailed(String),
    OnlineSearch {
        source: OnlineSource,
        tracks: Vec<OnlineTrack>,
        total: i64,
        has_more: bool,
        page: i64,
        req_id: u64,
        error: Option<String>,
    },
    OnlineCards {
        source: OnlineSource,
        title: String,
        cards: Vec<OnlineCard>,
        req_id: u64,
    },
    OnlinePlayStarted(String),
    OnlinePlayFailed {
        key: String,
        message: String,
    },
    OnlineLiked {
        key: String,
        liked: bool,
    },
    OnlineQr {
        req_id: u64,
        source: OnlineSource,
        wechat: bool,
        key: String,
        image_path: Option<std::path::PathBuf>,
    },
    OnlineQrStatus {
        req_id: u64,
        status: String,
        nickname: String,
        error: Option<String>,
    },
    OnlineLyrics {
        key: String,
        payload: rgmusic_core::models::LyricsPayload,
    },
    OnlineDownloadStarted(String),
    OnlineDownloadFailed(String),
    DownloadList(Vec<OnlineTrack>),
    SettingsLoaded(rgmusic_core::models::SettingsPayload),
    SettingsChanged,
    SourceStatus(String),
    CacheStats {
        bytes: u64,
        files: u64,
    },
    #[cfg_attr(not(windows), allow(dead_code))]
    SkinImagePrepared(String),
    ActionDone(String),
    LyricCandidates {
        track_id: i64,
        candidates: Vec<rgmusic_core::api::lyrics::LyricCandidate>,
    },
    OnlineSuggestions {
        source: OnlineSource,
        items: Vec<String>,
    },
    OnlineDetail {
        title: String,
        tracks: Vec<OnlineTrack>,
        cards: Vec<OnlineCard>,
    },
    OutputDevices(Vec<String>),
    HotkeysStatus(rgmusic_core::host::GlobalHotkeysStatus),
    ValueResult {
        kind: &'static str,
        value: serde_json::Value,
    },
    Error(String),
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RGMUSIC_APPDATA") {
        return PathBuf::from(dir);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("RGmusic");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/rgmusic");
    }
    std::env::temp_dir().join("rgmusic")
}

pub struct CoreService {
    pub core: Arc<AppCore>,
    events: Mutex<Option<Receiver<Arc<CoreEvent>>>>,
    signal_tx: Sender<CoreSignal>,
    signal_rx: Receiver<CoreSignal>,
    request_id: AtomicU64,
    lyrics_seq: Arc<AtomicU64>,
    library_load_gate: Arc<Mutex<(bool, bool)>>, // (inflight, dirty)
    app_data: PathBuf,
}

static QR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Decode a PNG/JPEG/WebP/GIF `data:` URL (or bare base64 PNG) returned by the
/// online QR endpoints. QQ Music WeChat login returns JPEG while QQ/NetEase/Kugou
/// return PNG, so both MIME prefixes and the output extension must be preserved.
fn decode_qr_data_url(data_url: &str) -> Option<(&'static str, Vec<u8>)> {
    use base64::Engine;
    let (ext, raw) = if let Some(rest) = data_url.strip_prefix("data:") {
        let (meta, raw) = rest.split_once(',')?;
        if !meta.contains(";base64") {
            return None;
        }
        let ext = if meta.starts_with("image/jpeg") || meta.starts_with("image/jpg") {
            "jpg"
        } else if meta.starts_with("image/webp") {
            "webp"
        } else if meta.starts_with("image/gif") {
            "gif"
        } else {
            "png"
        };
        (ext, raw)
    } else {
        ("png", data_url)
    };
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((ext, bytes))
}

fn write_qr_image(data_url: &str) -> Option<std::path::PathBuf> {
    let (ext, bytes) = decode_qr_data_url(data_url)?;
    let seq = QR_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "rgmusic-qr-{}-{seq}.{ext}",
        std::process::id()
    ));
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

fn add_folder_blocking(core: &Arc<AppCore>, path: &str) -> Result<bool, String> {
    let p = PathBuf::from(path);
    if !p.is_dir() {
        return Err("不是有效的文件夹".into());
    }
    let norm = rgmusic_core::library::norm_path(&p);
    let added = {
        let conn = core.db.lock();
        db::add_folder(&conn, &norm).map(|(_, added)| added)?
    };
    if added {
        rgmusic_core::library::spawn_scan(core);
    }
    Ok(added)
}

fn cover_url(cover: &str) -> Option<String> {
    if cover.is_empty() {
        return None;
    }
    if cover.starts_with("http://") || cover.starts_with("https://") {
        return Some(cover.to_string());
    }
    let path = cover.replace('\\', "/");
    Some(format!("file:///{}", path.trim_start_matches('/')))
}

fn bridge_smtc(rx: std::sync::mpsc::Receiver<SmtcMsg>, media_tx: Sender<MediaMsg>) {
    while let Ok(msg) = rx.recv() {
        match msg {
            SmtcMsg::Update {
                info,
                playing,
                pos_ms,
            } => match info {
                Some(info) => {
                    let _ = media_tx.send_blocking(MediaMsg::Update {
                        title: info.title,
                        artist: info.artist,
                        album: info.album,
                        duration_ms: info.duration_ms,
                        playing,
                        pos_ms,
                        cover: cover_url(&info.cover),
                    });
                }
                None => {
                    let _ = media_tx.send_blocking(MediaMsg::Clear);
                }
            },
            SmtcMsg::Position { playing, pos_ms } => {
                let _ = media_tx.send_blocking(MediaMsg::Position { playing, pos_ms });
            }
            SmtcMsg::RefreshCover => {}
        }
    }
}

fn track_info(meta: TrackMeta) -> TrackInfo {
    let quality = if meta.bit_depth >= 16 && meta.sample_rate >= 44100 {
        format!(
            "{}kHz/{}bit",
            meta.sample_rate / 1000,
            meta.bit_depth.max(16)
        )
    } else if meta.bitrate >= 1000 {
        format!("{}kbps", meta.bitrate / 1000)
    } else if !meta.format.is_empty() {
        meta.format.to_uppercase()
    } else {
        String::new()
    };
    TrackInfo {
        preload_index: None,
        id: Some(meta.id),
        kind: "track".into(),
        path: meta.path,
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        cover: meta.cover,
        duration_ms: (meta.duration * 1000.0) as u64,
        nid: None,
        qid: None,
        kgid: None,
        quality: (!quality.is_empty()).then_some(quality),
    }
}

impl CoreService {
    pub fn init(media_tx: Sender<MediaMsg>) -> Result<Arc<Self>, String> {
        let app_data = data_dir();
        std::fs::create_dir_all(&app_data).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(app_data.join("covers")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(app_data.join("downloads")).map_err(|e| e.to_string())?;

        let conn = db::init(&app_data.join("library.db"))?;
        let volume: f32 = db::get_setting(&conn, "volume")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.8);
        let speed: f32 = db::get_setting(&conn, "speed")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0);
        let mut gains = [0f32; 10];
        if let Some(values) = db::get_setting(&conn, "eq_gains")
            .and_then(|s| serde_json::from_str::<Vec<f32>>(&s).ok())
        {
            for (slot, value) in gains.iter_mut().zip(values.into_iter().take(10)) {
                *slot = value;
            }
        }
        let eq_enabled = db::get_setting(&conn, "eq_enabled")
            .map(|s| s == "true")
            .unwrap_or(false);
        let eq_preamp: f32 = db::get_setting(&conn, "eq_preamp")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let eq_anti_clip = db::get_setting(&conn, "eq_anti_clip")
            .map(|s| s != "false")
            .unwrap_or(true);
        let replay_gain = db::get_setting(&conn, "replay_gain")
            .map(|s| s == "true")
            .unwrap_or(false);
        let pitch_preserve = db::get_setting(&conn, "pitch_preserve")
            .map(|s| s != "false")
            .unwrap_or(true);
        let cache_limit: u64 = db::get_setting(&conn, "cache_limit")
            .and_then(|v| v.parse().ok())
            .unwrap_or(2 * 1024 * 1024 * 1024);
        let output_device = db::get_setting(&conn, "output_device").filter(|s| !s.is_empty());

        let events = EventBus::new();
        let (smtc_tx, smtc_rx) = std::sync::mpsc::channel::<SmtcMsg>();
        std::thread::Builder::new()
            .name("smtc-bridge".into())
            .spawn(move || bridge_smtc(smtc_rx, media_tx))
            .map_err(|e| e.to_string())?;

        let eq = Arc::new(EqShared::new(gains, eq_enabled));
        eq.set_preamp(eq_preamp);
        eq.set_anti_clip(eq_anti_clip);
        eq.set_replay_gain_enabled(replay_gain);

        let engine = Engine::new(
            events.clone(),
            &app_data,
            volume,
            speed,
            eq,
            cache_limit,
            smtc_tx,
            output_device,
        )?;
        engine.set_pitch_preserve(pitch_preserve);
        let wasapi_exclusive = db::get_setting(&conn, "wasapi_exclusive")
            .map(|s| s == "true")
            .unwrap_or(false);
        engine.set_exclusive_enabled(wasapi_exclusive);
        let engine = Arc::new(engine);
        let host: Arc<dyn Host> = Arc::new(rgmusic_platform::DesktopHost::new());
        let core = AppCore::new(
            conn,
            engine,
            app_data.clone(),
            events.clone(),
            host,
        );
        rgmusic_core::library::spawn_folder_watcher(core.clone());
        let event_rx = events.subscribe();
        // Bounded with backpressure (all producers use send_blocking): a stalled
        // or suspended UI can no longer accumulate unbounded Vec<OnlineTrack>
        // payloads in an unbounded queue.
        let (signal_tx, signal_rx) = async_channel::bounded(256);
        Ok(Arc::new(Self {
            core,
            events: Mutex::new(Some(event_rx)),
            signal_tx,
            signal_rx,
            request_id: AtomicU64::new(1),
            lyrics_seq: Arc::new(AtomicU64::new(0)),
            library_load_gate: Arc::new(Mutex::new((false, false))),
            app_data,
        }))
    }

    pub fn app_data(&self) -> &PathBuf {
        &self.app_data
    }

    /// Release unused SQLite page-cache pages back to the OS (best effort, non-fatal).
    pub fn shrink_sqlite_cache(&self) {
        let core = self.core.clone();
        spawn_task(move || {
            let conn = core.db.lock();
            let _ = conn.execute_batch("PRAGMA shrink_memory;");
        });
    }

    pub fn signals(&self) -> Receiver<CoreSignal> {
        self.signal_rx.clone()
    }

    pub fn drain_events(&self) -> Vec<Arc<CoreEvent>> {
        let mut guard = self.events.lock();
        let mut result = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = guard.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(event) => result.push(event),
                    Err(async_channel::TryRecvError::Empty) => break,
                    Err(async_channel::TryRecvError::Closed) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            // 订阅通道意外关闭时自动重订阅，而不是永久静默丢失事件
            *guard = Some(self.core.events.subscribe());
        }
        result
    }

    pub fn create_playlist_async(&self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            let _ = self
                .signal_tx
                .try_send(CoreSignal::PlaylistCreated { name, result: Err("歌单名称不能为空".into()) });
            return;
        }
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = {
                let conn = core.db.lock();
                db::create_playlist(&conn, &name)
            };
            let _ = tx.send_blocking(CoreSignal::PlaylistCreated { name, result });
        });
    }

    /// Reload tracks and playlists on the task pool, coalescing concurrent reload
    /// requests into at most one in-flight pass plus one follow-up pass.
    pub fn reload_library_async(&self) {
        {
            let mut gate = self.library_load_gate.lock();
            if gate.0 {
                gate.1 = true;
                return;
            }
            gate.0 = true;
        }
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        let gate = self.library_load_gate.clone();
        spawn_task(move || loop {
            let tracks = {
                let conn = core.db.lock();
                db::list_tracks(&conn)
            };
            let playlists = {
                let conn = core.db.lock();
                db::list_playlists(&conn)
                    .into_iter()
                    .map(|p| {
                        let entries = db::get_playlist_entries_meta(&conn, p.id);
                        let ids: Vec<i64> = entries
                            .iter()
                            .filter(|e| e.kind == "local")
                            .filter_map(|e| e.track_id)
                            .collect();
                        (p.id, p.name, p.entry_count.max(ids.len()), ids)
                    })
                    .collect()
            };
            if tx
                .send_blocking(CoreSignal::LibraryLoaded { tracks, playlists })
                .is_err()
            {
                gate.lock().0 = false;
                break;
            }
            let mut state = gate.lock();
            if state.1 {
                state.1 = false;
                drop(state);
                continue;
            }
            state.0 = false;
            break;
        });
    }

    pub fn add_folder(&self, path: &str) -> Result<bool, String> {
        add_folder_blocking(&self.core, path)
    }

    pub fn add_folder_async(&self, path: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = add_folder_blocking(&core, &path);
            let _ = tx.send_blocking(CoreSignal::FolderAdded(result));
        });
    }

    pub fn rescan(&self) {
        rgmusic_core::library::spawn_scan(&self.core);
    }

    pub fn scan_state(&self) -> Option<(usize, usize, bool)> {
        let value = self.core.scan_last.lock().clone();
        let done = value.get("done")?.as_u64()? as usize;
        let total = value.get("total")?.as_u64()? as usize;
        let active = value.get("active")?.as_bool()?;
        Some((done, total, active))
    }

    pub fn next_request(&self) -> u64 {
        self.request_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Play a local track without blocking the UI thread on `transition_mu`,
    /// device open, tag probing or SQLite. Returns the monotonic request id.
    pub fn play_track_async(&self, id: i64, resume_pos: Option<u64>) -> u64 {
        let req = self.next_request();
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = (|| -> Result<(), String> {
                core.engine.begin_request(req)?;
                let meta = {
                    let conn = core.db.lock();
                    match db::get_track(&conn, id) {
                        Some(meta) => meta,
                        None => {
                            let _ = core.engine.finish_request(req);
                            return Err("曲目不存在".into());
                        }
                    }
                };
                core.engine.play_requested(req, track_info(meta)).map_err(|e| {
                    let _ = core.engine.finish_request(req);
                    e
                })?;
                if let Some(pos) = resume_pos.filter(|p| *p > 0) {
                    let ticket = core.engine.reserve_seek();
                    let _ = core.engine.seek(pos, ticket);
                }
                {
                    let conn = core.db.lock();
                    db::record_play(&conn, id);
                }
                core.bump_recent_rev();
                Ok(())
            })();
            let error = result.err();
            let _ = tx.send_blocking(CoreSignal::LocalPlayResult {
                req,
                resume_pos,
                error,
            });
        });
        req
    }

    pub fn pause(&self) {
        self.core.engine.pause();
    }
    /// `resume` may call `play_file` when the sink drained and `stop` waits on
    /// `transition_mu`, so both are dispatched to background workers.
    pub fn resume(&self) {
        let engine = self.core.engine.clone();
        spawn_task(move || engine.resume());
    }
    pub fn stop(&self) {
        let engine = self.core.engine.clone();
        spawn_task(move || engine.stop());
    }
    pub fn is_active(&self) -> bool {
        self.core.engine.is_active()
    }

    pub fn play_seq(&self) -> u64 {
        self.core.engine.play_seq_value()
    }

    pub fn set_sleep_deadline(&self, epoch_ms: u64) {
        rgmusic_core::api::playback::sleep_timer_set(&self.core, epoch_ms);
    }

    /// 预载自然播完后的下一首本地曲目（repeat_one 或播放到队列末尾时不预载）。
    pub fn set_preload_track(&self, track_id: Option<i64>, queue_index: Option<usize>) {
        let engine = self.core.engine.clone();
        let core = self.core.clone();
        let seq = engine.play_seq_value();
        let revision = self.request_id.fetch_add(1, Ordering::Relaxed);
        spawn_task(move || {
            let info = track_id
                .and_then(|id| {
                    let conn = core.db.lock();
                    db::get_track(&conn, id).map(track_info)
                })
                .map(|mut t| {
                    t.preload_index = queue_index;
                    t
                });
            // Monotonic `revision` in engine.set_preload discards out-of-order workers.
            engine.set_preload(revision, seq, info);
        });
    }
    pub fn snapshot(&self) -> Option<rgmusic_core::engine::PlayStateSnapshot> {
        self.core.engine.snapshot()
    }
    /// Latest FFT band snapshot for frame-based polling (no event fan-out).
    /// Projects the JSON snapshot in place instead of cloning the whole Value.
    pub fn latest_spectrum(&self) -> Option<Vec<f32>> {
        self.core.events.latest_with("fx://spectrum", |value| {
            let bands = value.get("bands")?.as_array()?;
            Some(
                bands
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .map(|v| v as f32)
                    .collect(),
            )
        })?
    }
    pub fn set_fx_enabled(&self, enabled: bool) {
        self.core.engine.fx.set_enabled(enabled);
    }

    /// Tell background producers (FFT analysis, scan/download progress fan-out)
    /// that the main window cannot consume updates right now. Used while the
    /// window is hidden to the tray, so background CPU and allocation churn drop
    /// without affecting playback.
    pub fn set_frontend_suspended(&self, suspended: bool) {
        self.core
            .engine
            .frontend_suspended
            .store(suspended, Ordering::Relaxed);
    }
    pub fn seek_async(&self, ms: u64) {
        // Reserve on the UI thread so a later seek always invalidates an older
        // in-flight seek that is still rebuilding its stream.
        let ticket = self.core.engine.reserve_seek();
        let engine = self.core.engine.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            if let Err(e) = engine.seek(ms, ticket) {
                if e != rgmusic_core::engine::SUPERSEDED {
                    let _ = tx.send_blocking(CoreSignal::Error(format!("跳转失败：{e}")));
                }
            }
        });
    }
    /// 请求在线搜索（page 为 1 起始页码，单页 30 条），返回请求序号供 UI 丢弃乱序旧响应。
    pub fn online_search(&self, source: OnlineSource, keyword: String, page: i64) -> u64 {
        let page = page.clamp(1, 10_000);
        let offset = (page - 1) * 30;
        let req_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result: Result<(Vec<OnlineTrack>, i64, bool), String> = pollster::block_on(async {
                match source {
                    OnlineSource::Netease => {
                        let result = rgmusic_core::api::netease_search(
                            &core,
                            keyword.clone(),
                            Some(offset),
                        )
                        .await?;
                        let total = result.total;
                        let value = serde_json::to_value(result.songs)
                            .map_err(|e| e.to_string())?;
                        let tracks = crate::online::parse_songs(source, &value);
                        let has_more = if total > 0 {
                            total > offset + tracks.len() as i64
                        } else {
                            tracks.len() >= 30
                        };
                        Ok((tracks, total, has_more))
                    }
                    OnlineSource::Qq => {
                        let value = rgmusic_core::api::qq_search(keyword.clone(), Some(page)).await?;
                        let tracks = crate::online::parse_songs(source, &value);
                        let has_more = tracks.len() >= 30;
                        Ok((tracks, 0, has_more))
                    }
                    OnlineSource::Kugou => {
                        let value = rgmusic_core::api::kugou_search(keyword.clone(), Some(page)).await?;
                        let tracks = crate::online::parse_songs(source, &value);
                        let has_more = tracks.len() >= 30;
                        Ok((tracks, 0, has_more))
                    }
                    OnlineSource::Navidrome => {
                        let songs = rgmusic_core::api::navidrome_search(
                            &core,
                            String::new(),
                            String::new(),
                            keyword.clone(),
                        )
                        .await?;
                        let value = serde_json::to_value(songs).map_err(|e| e.to_string())?;
                        Ok((crate::online::parse_songs(source, &value), 0, false))
                    }
                    OnlineSource::Webdav => {
                        Err("WebDAV 请通过目录浏览查看音乐文件".to_string())
                    }
                }
            });
            let signal = match result {
                Ok((tracks, total, has_more)) => CoreSignal::OnlineSearch {
                    source,
                    tracks,
                    total,
                    has_more,
                    page,
                    req_id,
                    error: None,
                },
                Err(error) => CoreSignal::OnlineSearch {
                    source,
                    tracks: Vec::new(),
                    total: 0,
                    has_more: false,
                    page,
                    req_id,
                    error: Some(error),
                },
            };
            let _ = tx.send_blocking(signal);
        });
        req_id
    }

    pub fn online_toplists(&self, source: OnlineSource) -> u64 {
        let req_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let value: Result<serde_json::Value, String> = pollster::block_on(async {
                match source {
                    OnlineSource::Netease => rgmusic_core::api::netease_toplists().await,
                    OnlineSource::Qq => rgmusic_core::api::qq_toplists().await,
                    OnlineSource::Kugou => rgmusic_core::api::kugou_toplists().await,
                    _ => Err("该音源暂不支持榜单".to_string()),
                }
            });
            match value {
                Ok(value) => {
                    let cards = crate::online::parse_cards(&value, &["id", "dissid"]);
                    let _ = tx.send_blocking(CoreSignal::OnlineCards {
                        source,
                        title: format!("{} · 榜单", source.label()),
                        cards,
                        req_id,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineSearch {
                        source,
                        tracks: Vec::new(),
                        total: 0,
                        has_more: false,
                        page: 0,
                        req_id,
                        error: Some(error),
                    });
                }
            }
        });
        req_id
    }

    pub fn online_playlist(&self, source: OnlineSource, id: String, page: i64) -> u64 {
        let page = page.max(1);
        let req_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result: Result<serde_json::Value, String> = pollster::block_on(async {
                let parsed = id
                    .parse::<i64>()
                    .map_err(|_| "榜单 ID 格式无效".to_string())?;
                match source {
                    OnlineSource::Netease => {
                        rgmusic_core::api::netease_toplist_tracks(&core, parsed, Some(page)).await
                    }
                    OnlineSource::Qq => {
                        rgmusic_core::api::qq_toplist_tracks(parsed, Some(page)).await
                    }
                    OnlineSource::Kugou => {
                        rgmusic_core::api::kugou_toplist_tracks(&core, parsed, Some(page)).await
                    }
                    _ => Err("该音源暂不支持榜单曲目".to_string()),
                }
            });
            let signal = match result {
                Ok(value) => {
                    let tracks = crate::online::parse_songs(source, &value);
                    let total = value.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
                    let has_more = value
                        .get("hasMore")
                        .and_then(|v| v.as_bool())
                        .unwrap_or_else(|| total > 0 && page * 100 < total);
                    CoreSignal::OnlineSearch {
                        source,
                        tracks,
                        total,
                        has_more,
                        page,
                        req_id,
                        error: None,
                    }
                }
                Err(error) => CoreSignal::OnlineSearch {
                    source,
                    tracks: Vec::new(),
                    total: 0,
                    has_more: false,
                    page,
                    req_id,
                    error: Some(error),
                },
            };
            let _ = tx.send_blocking(signal);
        });
        req_id
    }

    pub fn online_recommend(&self) -> u64 {
        let req_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = pollster::block_on(rgmusic_core::api::netease_daily_recommend(&core));
            let signal = match result {
                Ok(value) => {
                    let tracks = crate::online::parse_songs(OnlineSource::Netease, &value);
                    CoreSignal::OnlineSearch {
                        source: OnlineSource::Netease,
                        tracks,
                        total: 0,
                        has_more: false,
                        page: 1,
                        req_id,
                        error: None,
                    }
                }
                Err(error) => CoreSignal::OnlineSearch {
                    source: OnlineSource::Netease,
                    tracks: Vec::new(),
                    total: 0,
                    has_more: false,
                    page: 1,
                    req_id,
                    error: Some(error),
                },
            };
            let _ = tx.send_blocking(signal);
        });
        req_id
    }

    pub fn online_play(&self, track: OnlineTrack) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        let request_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let key = track.key();
        spawn_task(move || {
            let result = pollster::block_on(async {
                match track.source {
                    OnlineSource::Netease => {
                        let nid = track
                            .id
                            .parse::<i64>()
                            .map_err(|_| "网易云歌曲 ID 无效".to_string())?;
                        rgmusic_core::api::netease_play(
                            &core,
                            request_id,
                            rgmusic_core::api::netease::NeteasePlayReq {
                                id: nid,
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone(),
                                cover: track.cover.clone(),
                                duration_ms: track.duration_ms,
                            },
                        )
                        .await
                    }
                    OnlineSource::Qq => {
                        rgmusic_core::api::qq_play(
                            &core,
                            request_id,
                            rgmusic_core::api::qq::QqPlayReq {
                                songmid: track.id.clone(),
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone(),
                                album_mid: track.album_mid.clone(),
                                media_mid: track.media_mid.clone(),
                                duration_ms: track.duration_ms,
                                vip: track.vip,
                            },
                        )
                        .await
                    }
                    OnlineSource::Kugou => {
                        rgmusic_core::api::kugou_play(
                            &core,
                            request_id,
                            rgmusic_core::api::kugou::KgPlayReq {
                                hash: track.id.clone(),
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone(),
                                cover: track.cover.clone(),
                                duration_ms: track.duration_ms,
                                vip: track.vip,
                                album_audio_id: track.album_audio_id,
                                album_id: 0,
                                hq_hash: track.hq_hash.clone(),
                                sq_hash: track.sq_hash.clone(),
                                super_hash: track.super_hash.clone(),
                            },
                        )
                        .await
                    }
                    OnlineSource::Navidrome => {
                        rgmusic_core::api::navidrome_play(
                            &core,
                            request_id,
                            String::new(),
                            String::new(),
                            rgmusic_core::api::navidrome::NdPlayReq {
                                id: track.id.clone(),
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone(),
                                cover: track.cover.clone(),
                                duration_ms: track.duration_ms,
                            },
                        )
                        .await
                    }
                    OnlineSource::Webdav => {
                        rgmusic_core::api::webdav_play(
                            &core,
                            request_id,
                            rgmusic_core::api::webdav::WebDavPlayReq {
                                server_id: track.media_mid.clone(),
                                path: track.id.clone(),
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone(),
                                cover: track.cover.clone(),
                                duration_ms: track.duration_ms,
                            },
                        )
                        .await
                    }
                }
            });
            match result {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::OnlinePlayStarted(key));
                }
                Err(error) => {
                    // 用户主动切歌/停止导致的 PLAY_SUPERSEDED 属于正常取消，不弹错误提示
                    if error != rgmusic_core::engine::SUPERSEDED {
                        let _ = tx.send_blocking(CoreSignal::OnlinePlayFailed { key, message: error });
                    }
                }
            }
        });
    }

    pub fn online_like(&self, track: OnlineTrack, liked: bool) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        let key = track.key();
        spawn_task(move || {
            let result = pollster::block_on(rgmusic_core::api::like_online(
                &core,
                track.source.key().to_string(),
                track.id.clone(),
                track.title.clone(),
                Some(track.artist.clone()),
                Some(track.album.clone()),
                Some(track.cover.clone()),
                Some(track.duration_ms as i64),
                Some(track.media_mid.clone()),
                Some(track.vip),
                Some(liked),
            ));
            match result {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineLiked { key, liked });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn online_download(&self, track: OnlineTrack) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        let key = track.key();
        spawn_long_task(move || {
            if matches!(track.source, OnlineSource::Navidrome) {
                let _ = tx.send_blocking(CoreSignal::Error(
                    "该音源暂不支持下载".to_string(),
                ));
                return;
            }
            let req = rgmusic_core::api::download::OnlineSaveReq {
                kind: track.source.key().to_string(),
                id: track.id.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                cover_url: track.cover.clone(),
                duration_ms: track.duration_ms,
                media_mid: track.media_mid.clone(),
                album_audio_id: track.album_audio_id,
                hq_hash: track.hq_hash.clone(),
                sq_hash: track.sq_hash.clone(),
                super_hash: track.super_hash.clone(),
                sub_dir: None,
            };
            match pollster::block_on(rgmusic_core::api::download::download_online(&core, req)) {
                Ok(_) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineDownloadStarted(key));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineDownloadFailed(error));
                }
            }
        });
    }

    pub fn webdav_load_servers(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::webdav_list_servers(&core)) {
                Ok(servers) => {
                    let _ = tx.send_blocking(CoreSignal::WebdavServers(servers));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn webdav_save_server(&self, name: String, url: String, username: String, password: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let req = rgmusic_core::api::webdav::WebDavSaveReq {
                id: None,
                name,
                url,
                username,
                password,
            };
            match pollster::block_on(rgmusic_core::api::webdav_save_server(&core, req)) {
                Ok(res) => {
                    if let Ok(servers) = pollster::block_on(rgmusic_core::api::webdav_list_servers(&core)) {
                        let _ = tx.send_blocking(CoreSignal::WebdavServers(servers));
                    }
                    let msg = if res.password_persisted {
                        format!("WebDAV 已连接并保存：{}（密码已写入系统凭据库）", res.server.name)
                    } else {
                        format!("WebDAV 已连接并保存：{}（系统凭据库不可用，密码仅在本次运行保留）", res.server.name)
                    };
                    let _ = tx.send_blocking(CoreSignal::SourceStatus(msg));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(format!("WebDAV 连接失败：{error}")));
                }
            }
        });
    }

    pub fn webdav_delete_server(&self, server_id: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::webdav_delete_server(&core, server_id)) {
                Ok(()) => {
                    if let Ok(servers) = pollster::block_on(rgmusic_core::api::webdav_list_servers(&core)) {
                        let _ = tx.send_blocking(CoreSignal::WebdavServers(servers));
                    }
                    let _ = tx.send_blocking(CoreSignal::SourceStatus("已删除 WebDAV 服务器".to_string()));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn webdav_browse(&self, server_id: String, path: String, refresh: bool) -> u64 {
        let req_id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::webdav_list_dir(&core, server_id, path, refresh)) {
                Ok(listing) => {
                    let tracks = serde_json::to_value(&listing.tracks)
                        .map(|v| crate::online::parse_songs(OnlineSource::Webdav, &v))
                        .unwrap_or_default();
                    let _ = tx.send_blocking(CoreSignal::WebdavDir {
                        listing: Some(listing),
                        tracks,
                        req_id,
                        error: None,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::WebdavDir {
                        listing: None,
                        tracks: Vec::new(),
                        req_id,
                        error: Some(error),
                    });
                }
            }
        });
        req_id
    }

    pub fn navidrome_connect(&self, server: String, username: String, password: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let req = rgmusic_core::api::navidrome::NdSaveReq {
                server,
                username,
                password,
            };
            match pollster::block_on(rgmusic_core::api::navidrome_save(&core, req)) {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::SourceStatus(
                        "Navidrome 连接成功".to_string(),
                    ));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn online_qr_create(&self, req_id: u64, source: OnlineSource, wechat: bool) {
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result: Result<(String, String), String> = pollster::block_on(async {
                let value = match (source, wechat) {
                    (OnlineSource::Netease, _) => rgmusic_core::api::netease_qr_create().await?,
                    (OnlineSource::Qq, true) => rgmusic_core::api::qq_wx_qr_create().await?,
                    (OnlineSource::Qq, false) => rgmusic_core::api::qq_qr_create().await?,
                    (OnlineSource::Kugou, _) => rgmusic_core::api::kugou_qr_create().await?,
                    (OnlineSource::Navidrome | OnlineSource::Webdav, _) => {
                        return Err("当前音源使用用户名密码登录，无需扫码".to_string());
                    }
                };
                let key = value
                    .get("key")
                    .or_else(|| value.get("qrsig"))
                    .or_else(|| value.get("uuid"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let qr = value
                    .get("qr")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Ok((key, qr))
            });
            match result {
                Ok((key, image)) => {
                    // Base64 decode and image temp write run on this worker thread,
                    // never inside the UI signal-draining loop.
                    let image_path = write_qr_image(&image);
                    let _ = tx.send_blocking(CoreSignal::OnlineQr {
                        req_id,
                        source,
                        wechat,
                        key,
                        image_path,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn online_qr_check(&self, req_id: u64, source: OnlineSource, wechat: bool, key: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = pollster::block_on(async {
                match (source, wechat) {
                    (OnlineSource::Netease, _) => {
                        rgmusic_core::api::netease_qr_check(&core, key).await
                    }
                    (OnlineSource::Qq, true) => {
                        rgmusic_core::api::qq_wx_qr_check(&core, key).await
                    }
                    (OnlineSource::Qq, false) => rgmusic_core::api::qq_qr_check(&core, key).await,
                    (OnlineSource::Kugou, _) => rgmusic_core::api::kugou_qr_check(&core, key).await,
                    (OnlineSource::Navidrome | OnlineSource::Webdav, _) => {
                        Err("当前音源使用用户名密码登录，无需扫码".to_string())
                    }
                }
            });
            match result {
                Ok(value) => {
                    let status = value.get("status").and_then(|v| v.as_str()).unwrap_or("waiting");
                    let nickname = value
                        .get("nickname")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let _ = tx.send_blocking(CoreSignal::OnlineQrStatus {
                        req_id,
                        status: status.to_string(),
                        nickname,
                        error: None,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineQrStatus {
                        req_id,
                        status: String::new(),
                        nickname: String::new(),
                        error: Some(error),
                    });
                }
            }
        });
    }

    pub fn online_lyrics(&self, track: OnlineTrack) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        let key = track.key();
        spawn_task(move || {
            let result = pollster::block_on(async {
                match track.source {
                    OnlineSource::Netease => {
                        let nid = track
                            .id
                            .parse::<i64>()
                            .map_err(|_| "网易云歌曲 ID 无效".to_string())?;
                        rgmusic_core::api::netease_lyric(&core, nid).await
                    }
                    OnlineSource::Qq => {
                        rgmusic_core::api::qq_lyric(&core, track.id.clone()).await
                    }
                    OnlineSource::Kugou => {
                        rgmusic_core::api::kugou_lyric(&core, track.id.clone()).await
                    }
                    OnlineSource::Navidrome => {
                        rgmusic_core::api::navidrome_lyric(
                            &core,
                            track.id.clone(),
                        )
                        .await
                    }
                    OnlineSource::Webdav => {
                        rgmusic_core::api::webdav_lyric(
                            &core,
                            track.media_mid.clone(),
                            track.id.clone(),
                        )
                        .await
                    }
                }
            });
            match result {
                Ok(payload) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineLyrics { key, payload });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn online_download_list(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::download::downloaded_online_list(&core)) {
                Ok(entries) => {
                    let tracks = entries
                        .into_iter()
                        .filter_map(|entry| {
                            Some(OnlineTrack {
                                source: OnlineSource::from_key(&entry.kind),
                                id: entry.online_id?,
                                title: entry.title,
                                artist: entry.artist,
                                album: entry.album,
                                cover: entry.cover,
                                duration_ms: (entry.duration * 1000.0) as u64,
                                vip: entry.vip,
                                media_mid: entry.media_mid,
                                album_mid: String::new(),
                                album_audio_id: 0,
                                hq_hash: String::new(),
                                sq_hash: String::new(),
                                super_hash: String::new(),
                            })
                        })
                        .collect();
                    let _ = tx.send_blocking(CoreSignal::DownloadList(tracks));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn load_settings(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::get_settings(&core)) {
                Ok(settings) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsLoaded(settings));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn set_quality(&self, source: OnlineSource, quality: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            let result = pollster::block_on(rgmusic_core::api::set_play_quality(
                &core,
                source.key().to_string(),
                quality,
            ));
            match result {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsChanged);
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn set_close_action(&self, action: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::set_close_action(&core, action)) {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsChanged);
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn set_auto_update(&self, enabled: bool) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::set_auto_update(&core, enabled)) {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsChanged);
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn set_wasapi_exclusive(&self, enabled: bool) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::set_wasapi_exclusive(&core, enabled)) {
                Ok(()) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsChanged);
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn cache_stats(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::cache_stats(&core)) {
                Ok(value) => {
                    let bytes = value.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                    let files = value.get("files").and_then(|v| v.as_u64()).unwrap_or(0);
                    let _ = tx.send_blocking(CoreSignal::CacheStats { bytes, files });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn clear_cache(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::clear_cache(&core)) {
                Ok(_) => {
                    let _ = tx.send_blocking(CoreSignal::SettingsChanged);
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn set_eq(&self, gains: [f32; 10], enabled: bool) {
        self.core.engine.eq.set(gains, enabled);
        let core = self.core.clone();
        crate::async_persist::submit("db:eq", std::time::Duration::from_millis(200), move || {
            let conn = core.db.lock();
            db::set_setting(&conn, "eq_gains", &serde_json::to_string(&gains).unwrap());
            db::set_setting(&conn, "eq_enabled", if enabled { "true" } else { "false" });
        });
    }

    pub fn set_volume(&self, v: f32) {
        if !v.is_finite() {
            return;
        }
        let v = v.clamp(0.0, 1.0);
        self.core.engine.set_volume(v);
        let core = self.core.clone();
        crate::async_persist::submit("db:volume", std::time::Duration::from_millis(200), move || {
            let conn = core.db.lock();
            db::set_setting(&conn, "volume", &format!("{v}"));
        });
    }
    pub fn set_volume_live(&self, v: f32) {
        if v.is_finite() {
            self.core.engine.set_volume(v.clamp(0.0, 1.0));
        }
    }
    pub fn set_speed(&self, v: f32) {
        if !v.is_finite() {
            return;
        }
        let v = v.clamp(0.5, 2.0);
        self.core.engine.set_speed(v);
        let core = self.core.clone();
        crate::async_persist::submit("db:speed", std::time::Duration::from_millis(200), move || {
            let conn = core.db.lock();
            db::set_setting(&conn, "speed", &format!("{v}"));
        });
    }
    pub fn like_track(&self, id: i64, liked: bool) {
        self.like_tracks(&[id], liked);
    }

    pub fn like_tracks(&self, ids: &[i64], liked: bool) {
        if ids.is_empty() {
            return;
        }
        let core = self.core.clone();
        let ids = ids.to_vec();
        spawn_task(move || {
            let conn = core.db.lock();
            for id in ids {
                db::like_track(&conn, id, liked);
            }
        });
    }

    pub fn delete_tracks_async(&self, ids: Vec<i64>) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::delete_tracks(&core, ids)) {
                Ok(_) => {
                    let _ = tx.send_blocking(CoreSignal::LibraryReloaded);
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::Error(message));
                }
            }
        });
    }

    pub fn check_update_async(&self) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::check_update(&core)) {
                Ok(info) => {
                    let _ = tx.send_blocking(CoreSignal::UpdateChecked(info));
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::Error(message));
                }
            }
        });
    }

    pub fn download_update_async(&self, info: rgmusic_core::updater::UpdateInfo) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_long_task(move || {
            let Some(url) = info.asset_url.clone() else {
                let _ = tx.send_blocking(CoreSignal::UpdateDownloadFailed("更新包地址无效".into()));
                return;
            };
            let Some(name) = info.asset_name.clone() else {
                let _ = tx.send_blocking(CoreSignal::UpdateDownloadFailed("更新包名称无效".into()));
                return;
            };
            match pollster::block_on(rgmusic_core::api::download_update(
                &core,
                url,
                name,
                info.asset_size,
                info.asset_digest.clone(),
                info.asset_sig_url.clone(),
            )) {
                Ok(path) => {
                    let _ = tx.send_blocking(CoreSignal::UpdateDownloaded(path));
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::UpdateDownloadFailed(message));
                }
            }
        });
    }

    pub fn cancel_update_download(&self) {
        rgmusic_core::updater::cancel_download();
    }

    pub fn install_update_async(&self, path: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            if let Err(message) =
                pollster::block_on(rgmusic_core::api::install_update(&core, path))
            {
                let _ = tx.send_blocking(CoreSignal::Error(message));
            }
        });
    }

    pub fn load_lyrics_async(&self, track_id: i64) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        // Invalidate any older in-flight lyric fetch so stale responses are
        // dropped instead of overwriting the newly selected track's lyrics.
        let seq = self.lyrics_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let token = self.lyrics_seq.clone();
        spawn_task(move || {
            let result = pollster::block_on(rgmusic_core::api::get_lyrics(&core, track_id));
            if token.load(Ordering::SeqCst) != seq {
                return;
            }
            match result {
                Ok(payload) => {
                    let _ = tx.send_blocking(CoreSignal::Lyrics { track_id, payload });
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::LyricsError { track_id, message });
                }
            }
        });
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn prepare_skin_image_async(&self, path: String) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::skin::prepare_skin_image(
                &core, path,
            )) {
                Ok(dest) => {
                    let _ = tx.send_blocking(CoreSignal::SkinImagePrepared(dest));
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::Error(message));
                }
            }
        });
    }

    /// Delete a superseded custom-skin copy from `$APPDATA/skins/` on the task
    /// pool; core refuses paths outside that directory.
    pub fn remove_skin_image_async(&self, path: String) {
        let core = self.core.clone();
        spawn_task(move || {
            if let Err(message) =
                pollster::block_on(rgmusic_core::api::skin::remove_skin_image(&core, path))
            {
                log::warn!("[skin] remove custom skin copy failed: {message}");
            }
        });
    }

    pub fn update_tags_async(&self, req: rgmusic_core::api::UpdateTrackTagsReq) {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(
            move || match pollster::block_on(rgmusic_core::api::update_track_tags(&core, req)) {
                Ok(meta) => {
                    let _ = tx.send_blocking(CoreSignal::TagUpdated(meta));
                }
                Err(e) => {
                    let _ = tx.send_blocking(CoreSignal::Error(e));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn data_url(mime: &str, bytes: &[u8]) -> String {
        format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[test]
    fn decodes_jpeg_wechat_qr_and_keeps_jpg_extension() {
        let raw = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        let url = data_url("image/jpeg", &raw);
        let (ext, decoded) = decode_qr_data_url(&url).expect("jpeg data url");
        assert_eq!(ext, "jpg");
        assert_eq!(decoded, raw);
    }

    #[test]
    fn decodes_png_data_url_and_bare_base64() {
        let raw = vec![0x89, b'P', b'N', b'G'];
        let url = data_url("image/png", &raw);
        assert_eq!(decode_qr_data_url(&url), Some(("png", raw.clone())));
        let bare = base64::engine::general_purpose::STANDARD.encode(&raw);
        assert_eq!(decode_qr_data_url(&bare), Some(("png", raw)));
    }

    #[test]
    fn rejects_non_base64_and_empty_qr_payloads() {
        assert!(decode_qr_data_url("data:image/png,not-base64").is_none());
        assert!(decode_qr_data_url("data:image/png;base64,").is_none());
        assert!(decode_qr_data_url("!!!").is_none());
    }

    #[test]
    fn write_qr_image_uses_mime_extension_and_cleans_up() {
        let url = data_url("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xD9]);
        let path = write_qr_image(&url).expect("qr image written");
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(std::fs::read(&path).unwrap(), vec![0xFF, 0xD8, 0xFF, 0xD9]);
        assert!(path.starts_with(std::env::temp_dir()));
        std::fs::remove_file(&path).unwrap();
    }
}
