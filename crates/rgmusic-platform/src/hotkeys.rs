//! System-wide hotkeys, including live rebinding from the settings UI.
//!
//! `GlobalHotKeyManager` is not `Send` on Windows (it wraps a raw HWND), so it
//! lives exclusively on one dedicated thread. Rebinding is delivered over a
//! channel; the shared action map is `Send + Sync`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use async_channel::Sender;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use parking_lot::{Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    PlayPause,
    PrevTrack,
    NextTrack,
    VolumeUp,
    VolumeDown,
    ToggleDesktopLyrics,
    LikeCurrent,
}

type ActiveMap = Arc<RwLock<HashMap<u32, HotkeyAction>>>;

enum RebindCmd {
    Suspend(bool),
    Apply {
        bindings: Vec<(String, String)>,
        reply: mpsc::Sender<Vec<String>>,
    },
}

static REBIND_TX: OnceLock<Mutex<Option<mpsc::Sender<RebindCmd>>>> = OnceLock::new();

pub struct HotkeyService {
    _priv: (),
}

fn normalize(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| match part.trim() {
            "Mod" | "Ctrl" | "Control" => "Ctrl".to_string(),
            "Alt" => "Alt".to_string(),
            "Shift" => "Shift".to_string(),
            "Win" | "Meta" | "Super" => "Super".to_string(),
            key if key.starts_with("Key") && key.len() == 4 => key[3..].to_string(),
            key if key.starts_with("Digit") => key[5..].to_string(),
            "ArrowLeft" => "Left".to_string(),
            "ArrowRight" => "Right".to_string(),
            "ArrowUp" => "Up".to_string(),
            "ArrowDown" => "Down".to_string(),
            "Space" => "Space".to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn register_bindings(
    manager: &GlobalHotKeyManager,
    bindings: &[(String, String)],
) -> (Vec<HotKey>, HashMap<u32, HotkeyAction>, Vec<String>) {
    let mut hotkeys = Vec::new();
    let mut by_id = HashMap::new();
    let mut failed = Vec::new();
    for (action, combo) in bindings {
        let normalized = normalize(combo);
        let hotkey = match HotKey::try_from(normalized.as_str()) {
            Ok(hotkey) => hotkey,
            Err(e) => {
                log::warn!("[hotkeys] 忽略无效热键组合 {combo} ({normalized}): {e}");
                failed.push(action.clone());
                continue;
            }
        };
        if let Err(e) = manager.register(hotkey) {
            log::warn!("[hotkeys] 注册热键 {combo} ({normalized}) 失败: {e}");
            failed.push(action.clone());
            continue;
        }
        by_id.insert(hotkey.id(), parse_action(action));
        hotkeys.push(hotkey);
    }
    (hotkeys, by_id, failed)
}

impl HotkeyService {
    pub fn start(
        bindings: &[(&str, &str)],
        actions: Sender<HotkeyAction>,
    ) -> Result<Arc<Self>, String> {
        let initial: Vec<(String, String)> = bindings
            .iter()
            .map(|(a, c)| ((*a).to_string(), (*c).to_string()))
            .collect();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let (rebind_tx, rebind_rx) = mpsc::channel::<RebindCmd>();

        std::thread::Builder::new()
            .name("global-hotkeys".into())
            .spawn(move || {
                // Create and own GlobalHotKeyManager on this thread only: on
                // Windows it wraps a raw pointer and is not `Send`.
                let manager = match GlobalHotKeyManager::new() {
                    Ok(manager) => {
                        let _ = init_tx.send(Ok(()));
                        manager
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let (mut hotkeys, by_id, _) = register_bindings(&manager, &initial);
                let active_map: ActiveMap = Arc::new(RwLock::new(by_id));
                let mut active_bindings = initial;
                let mut suspended = false;
                let rx = GlobalHotKeyEvent::receiver();
                loop {
                    match rebind_rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(RebindCmd::Suspend(next)) => {
                            if next != suspended {
                                for key in hotkeys.drain(..) {
                                    let _ = manager.unregister(key);
                                }
                                if !next {
                                    let (new_keys, new_map, _) =
                                        register_bindings(&manager, &active_bindings);
                                    hotkeys = new_keys;
                                    *active_map.write() = new_map;
                                }
                                suspended = next;
                            }
                        }
                        Ok(RebindCmd::Apply { bindings, reply }) => {
                            active_bindings = bindings;
                            if suspended {
                                // Keep latest bindings pending; re-registered on resume.
                                let _ = reply.send(Vec::new());
                                continue;
                            }
                            for key in hotkeys.drain(..) {
                                let _ = manager.unregister(key);
                            }
                            let (new_keys, new_map, failed) =
                                register_bindings(&manager, &active_bindings);
                            hotkeys = new_keys;
                            *active_map.write() = new_map;
                            let _ = reply.send(failed);
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    while let Ok(event) = rx.try_recv() {
                        if !suspended && event.state() == HotKeyState::Pressed {
                            if let Some(action) = active_map.read().get(&event.id()).copied() {
                                if actions.send_blocking(action).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        init_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())??;

        let slot = REBIND_TX.get_or_init(|| Mutex::new(None));
        *slot.lock() = Some(rebind_tx);
        Ok(Arc::new(Self { _priv: () }))
    }
}

/// Temporarily release/re-acquire OS global hotkey grabs without changing config.
/// Used while the user is recording a new hotkey so pressing an existing global
/// combo (e.g. Ctrl+Alt+P) reaches the recording dialog instead of firing the
/// action at the OS level. Fire-and-forget (never blocks the UI thread).
pub fn set_suspended(suspended: bool) {
    let tx = REBIND_TX.get().and_then(|slot| slot.lock().clone());
    if let Some(tx) = tx {
        let _ = tx.send(RebindCmd::Suspend(suspended));
    }
}

/// Re-register all system hotkeys from the updated config and return failed actions.
pub fn rebind(bindings: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let tx = REBIND_TX
        .get()
        .and_then(|slot| slot.lock().clone())
        .ok_or_else(|| "全局热键服务尚未启动".to_string())?;
    let (reply_tx, reply_rx) = mpsc::channel();
    tx.send(RebindCmd::Apply {
        bindings: bindings
            .iter()
            .map(|(a, c)| ((*a).to_string(), (*c).to_string()))
            .collect(),
        reply: reply_tx,
    })
    .map_err(|e| e.to_string())?;
    reply_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())
}

fn parse_action(action: &str) -> HotkeyAction {
    match action {
        "prevTrack" => HotkeyAction::PrevTrack,
        "nextTrack" => HotkeyAction::NextTrack,
        "volumeUp" => HotkeyAction::VolumeUp,
        "volumeDown" => HotkeyAction::VolumeDown,
        "toggleDesktopLyrics" => HotkeyAction::ToggleDesktopLyrics,
        "likeCurrent" => HotkeyAction::LikeCurrent,
        _ => HotkeyAction::PlayPause,
    }
}
