//! 后端播放监视线程：自然播完检测（预载无缝续播或 `player://track-ended`）、
//! 异常解码/IO 终止（`player://error`）、SMTC 周期进度刷新与后端睡眠定时。
//!
//! 使用 `Weak<AppCore>` 弱引用，AppCore 释放后线程自动退出，不泄漏生命周期。

use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::AppCore;

const TICK: Duration = Duration::from_millis(100);
/// 连续确认 sink 为空的 tick 数（300ms 去抖，避开换曲/seek 边界）
const END_CONFIRM_TICKS: u32 = 3;

pub fn spawn_monitor(core: &Arc<AppCore>) {
    if core.engine.monitor_started.swap(true, Ordering::SeqCst) {
        return;
    }
    let weak: Weak<AppCore> = Arc::downgrade(core);
    if let Err(e) = thread::Builder::new()
        .name("engine-monitor".into())
        .spawn(move || run(weak))
    {
        eprintln!("[engine] 启动播放 monitor 线程失败: {e}");
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn run(weak: Weak<AppCore>) {
    let mut last_end_seq: u64 = 0;
    let mut empty_ticks: u32 = 0;
    let mut last_smtc = Instant::now();

    loop {
        thread::sleep(TICK);
        let Some(core) = weak.upgrade() else {
            break;
        };
        let engine = core.engine.clone();

        // 1) 睡眠定时：后端触发，主窗口隐藏/托盘挂起期间同样准时停播
        let deadline = core.sleep_deadline_ms.load(Ordering::SeqCst);
        if deadline > 0 && now_epoch_ms() >= deadline {
            core.sleep_deadline_ms.store(0, Ordering::SeqCst);
            engine.pause();
        }

        // 2) SMTC 周期位置刷新（每 500ms，不重复写元数据）
        if last_smtc.elapsed() >= Duration::from_millis(500) {
            last_smtc = Instant::now();
            if engine.now_playing() {
                engine.notify_smtc_pos();
            }
        }

        // 3) 忙碌/手动状态检查：重建、换曲、等待取链/流缓冲期间均不判播完
        if engine.stopped.load(Ordering::Relaxed)
            || engine.user_paused.load(Ordering::Relaxed)
            || engine.is_busy()
            || engine.transition_mu.is_locked()
            || engine.has_pending_request()
        {
            empty_ticks = 0;
            continue;
        }

        let excl_state = {
            let guard = engine.excl.read();
            guard.as_ref().map(|ctl| {
                (
                    ctl.active.load(Ordering::Relaxed),
                    ctl.stop.load(Ordering::Relaxed),
                    ctl.exited.load(Ordering::Relaxed),
                )
            })
        };
        let excl_playing = excl_state.map(|(active, _, _)| active).unwrap_or(false);
        let excl_ended = excl_state
            .map(|(active, stop, exited)| !active && !stop && exited)
            .unwrap_or(false);

        if excl_playing || (!excl_ended && !engine.sink.read().empty()) {
            empty_ticks = 0;
            last_end_seq = 0;
            continue;
        }
        // 独占句柄存在但既未活跃也非自然退出（如中途停止中），交给对应状态路径处理
        if excl_state.is_some() && !excl_ended {
            empty_ticks = 0;
            continue;
        }

        let seq = engine.play_seq.load(Ordering::Relaxed);
        if seq == 0 || seq == last_end_seq {
            continue;
        }
        empty_ticks += 1;
        if empty_ticks < END_CONFIRM_TICKS {
            continue;
        }

        let Some(info) = engine.current.read().clone() else {
            empty_ticks = 0;
            continue;
        };
        // 去抖窗口内若状态已变化（新起播/暂停/切歌/取链），放弃本次播完判定
        if engine.play_seq.load(Ordering::Relaxed) != seq
            || engine.stopped.load(Ordering::Relaxed)
            || engine.user_paused.load(Ordering::Relaxed)
            || engine.has_pending_request()
            || engine.is_busy()
        {
            empty_ticks = 0;
            continue;
        }

        last_end_seq = seq;
        empty_ticks = 0;

        // 解码源显式上报的异常错误优先（网络中断、容器/解码损坏等）
        let explicit_err = engine.audio_error.lock().take();
        if let Some(err) = explicit_err {
            engine.stopped.store(true, Ordering::Release);
            engine.user_paused.store(false, Ordering::Relaxed);
            let _ = engine
                .events
                .emit_json("player://error", json!({ "message": err, "seq": seq }));
            continue;
        }

        // 起播后几乎未产出样本（非短曲）即耗尽，按播放错误处理交给 fail_streak 跳过
        let pos = engine.pos_ms.load(Ordering::Relaxed);
        let dur = engine.dur_ms.load(Ordering::Relaxed);
        if pos < 1000 && dur > 5000 {
            engine.stopped.store(true, Ordering::Release);
            engine.user_paused.store(false, Ordering::Relaxed);
            let _ = engine.events.emit_json(
                "player://error",
                json!({ "message": "音频流过早中断（未输出有效音频）", "seq": seq }),
            );
            continue;
        }

        // 自然播完：优先消费预载曲目无缝续播，成功则无需前端参与切歌决策
        if let Some((revision, next_info)) = engine.take_preload() {
            if engine.play_preloaded(revision, next_info).is_ok() {
                continue;
            }
        }

        // 无预载或预载失效：通知前端按队列/循环规则切下一首
        let _ = engine
            .events
            .emit_json("player://track-ended", json!({ "seq": seq, "id": info.id }));
    }
}
