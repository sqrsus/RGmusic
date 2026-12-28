//! P3 main window: local library, playback, scanning and the P2 shell.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use gpui::prelude::*;
use gpui::{
    anchored, canvas, deferred, div, img, linear_color_stop, linear_gradient, px, relative, rgba, svg, uniform_list, Anchor, AnyElement, App, Bounds,
    Context, Entity, FocusHandle, Focusable, Image, ImageFormat, ImageSource, ObjectFit, IntoElement, MouseButton, PathPromptOptions, SharedString, point, size,
    Stateful, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    FontWeight, WindowHandle, WindowKind, WindowOptions,
};

use rgmusic_platform::hotkeys::HotkeyAction;
use rgmusic_platform::media::{MediaAction, MediaMsg};
use rgmusic_platform::tray::{TrayAction, TrayService};

fn window_hwnd(window: &Window) -> isize {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window) {
            if let RawWindowHandle::Win32(win) = handle.as_raw() {
                return win.hwnd.get() as isize;
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
    0
}

use crate::actions::*;
use crate::bounded_image_cache::BoundedImageCache;
use crate::assets;
use crate::core_service::{CoreService, CoreSignal};
use crate::desktop_lyrics::{self, DesktopLyricsShared, DesktopLyricsView};
use crate::demo::{demo_data, from_tracks, LibraryData, UiTrack};
use crate::online::{OnlineCard, OnlineSection, OnlineSource, OnlineTrack};
use crate::play_session::{self, PlaySession};
use crate::texture_cache::TextureCache;
use crate::theme::{AppearancePrefs, Skin, Theme, ThemeKind, ThemeStyle};
use crate::ui;
use crate::ui::text_input::TextInput;
use crate::window_state::{self, WindowGeometry};

mod extra;
mod webdav_ui;

use serde::{Deserialize, Serialize};

use rgmusic_core::events::CoreEvent;
use rgmusic_core::models::{LyricLine, LyricsPayload, SettingsPayload};
use rgmusic_core::updater::UpdateInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nav {
    Library,
    NowPlaying,
    Online,
    Sources,
    Downloads,
    Favorites,
    Recent,
    Settings,
    Playlist(i64),
}

/// Floating preview rendered while dragging a queue row.
struct QueueDragGhost {
    title: SharedString,
}

impl Render for QueueDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(300.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(rgba(0x1e293bee))
            .border_1()
            .border_color(rgba(0x94a3b8aa))
            .text_size(px(12.0))
            .text_color(rgba(0xffffffff))
            .child(self.title.clone())
    }
}

/// Move queue entry `from` to `to`, keeping `queue_pos` locked to the same track.
fn reorder_queue(queue: &mut Vec<i64>, queue_pos: &mut usize, from: usize, to: usize) {
    if from == to || from >= queue.len() || to >= queue.len() {
        return;
    }
    let id = queue.remove(from);
    queue.insert(to, id);
    if *queue_pos == from {
        *queue_pos = to;
    } else if from < *queue_pos && to >= *queue_pos {
        *queue_pos -= 1;
    } else if from > *queue_pos && to <= *queue_pos {
        *queue_pos += 1;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueRemoveEffect {
    Keep,
    Play(usize),
    Stop,
}

fn queue_remove_item(
    queue: &mut Vec<i64>,
    queue_pos: &mut usize,
    pos: usize,
    playing: bool,
) -> QueueRemoveEffect {
    if pos >= queue.len() {
        return QueueRemoveEffect::Keep;
    }
    let removed_current = pos == *queue_pos;
    queue.remove(pos);
    if queue.is_empty() {
        *queue_pos = 0;
        return if removed_current {
            QueueRemoveEffect::Stop
        } else {
            QueueRemoveEffect::Keep
        };
    }
    if removed_current {
        let next_pos = pos.min(queue.len() - 1);
        *queue_pos = next_pos;
        if playing {
            QueueRemoveEffect::Play(next_pos)
        } else {
            QueueRemoveEffect::Stop
        }
    } else {
        if pos < *queue_pos {
            *queue_pos -= 1;
        }
        *queue_pos = (*queue_pos).min(queue.len() - 1);
        QueueRemoveEffect::Keep
    }
}

/// Insert/move `track_id` immediately after the currently playing queue entry
/// (matching the original `playNext` behaviour: the current song is not
/// interrupted, and both manual next and natural track end play it next).
/// Returns `Some(insert_at)` on success, or `None` when `track_id` is already
/// the current track.
fn queue_play_next(
    queue: &mut Vec<i64>,
    queue_pos: &mut usize,
    current_track_id: Option<i64>,
    track_id: i64,
) -> Option<usize> {
    if current_track_id == Some(track_id) {
        return None;
    }
    let mut anchor = current_track_id
        .and_then(|cid| queue.iter().position(|&qid| qid == cid))
        .or_else(|| {
            if queue.is_empty() {
                None
            } else {
                Some((*queue_pos).min(queue.len() - 1))
            }
        });
    let mut i = 0;
    while i < queue.len() {
        if queue[i] == track_id {
            queue.remove(i);
            if let Some(a) = anchor {
                if i < a {
                    anchor = Some(a - 1);
                }
            }
            if i < *queue_pos {
                *queue_pos -= 1;
            }
        } else {
            i += 1;
        }
    }
    let insert_at = match anchor {
        Some(a) => (a + 1).min(queue.len()),
        None => (*queue_pos + 1).min(queue.len()),
    };
    queue.insert(insert_at, track_id);
    Some(insert_at)
}

fn with_window_drag<T: gpui::InteractiveElement>(el: T) -> T {
    let el = el.window_control_area(gpui::WindowControlArea::Drag);
    #[cfg(not(windows))]
    let el = el.on_mouse_down(gpui::MouseButton::Left, |e: &gpui::MouseDownEvent, window, _| {
        if e.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    });
    el
}

pub struct PlatformHandles {
    pub tray: Option<Arc<TrayService>>,
    pub hotkeys: Option<Arc<rgmusic_platform::hotkeys::HotkeyService>>,
    pub tray_rx: Receiver<TrayAction>,
    pub hotkey_rx: Receiver<HotkeyAction>,
    pub media_rx: Receiver<MediaAction>,
    pub media_tx: Sender<MediaMsg>,
    pub hwnd_tx: Sender<isize>,
    pub core: Option<Arc<CoreService>>,
}

pub struct MainWindow {
    theme: Theme,
    nav: Nav,
    sidebar_open: bool,
    data: LibraryData,
    core: Option<Arc<CoreService>>,
    tray_text: String,
    core_signals: Option<Receiver<CoreSignal>>,
    scan: Option<ScanState>,
    /// Deadline after which a finished ("扫描完成") scan banner is dismissed.
    scan_clear_at: Option<Instant>,
    current: Option<usize>,
    queue: Vec<i64>,
    queue_pos: usize,
    fail_streak: u32,
    last_engine_seq: u64,
    pending_resume: Option<(i64, u64)>,
    local_play_req: u64,
    local_play_inflight: Option<u64>,
    library_reload_dirty: bool,
    library_initial_loaded: bool,
    initial_session_track: Option<i64>,
    /// Set when the previous session was playing; consumed by the first
    /// LibraryLoaded so startup resumes playback once the library is ready.
    resume_on_start: bool,
    playing: bool,
    progress_ms: u64,
    volume: f32,
    last_volume: f32,
    fade_target: f32,
    fade_remaining: u8,
    speed: f32,
    shuffle: bool,
    shuffle_order: Vec<usize>,
    repeat: bool,
    repeat_one: bool,
    query: String,
    sort: SortMode,
    import_modal: bool,
    tag_modal: Option<TagEditState>,
    delete_confirm: Option<Vec<i64>>,
    selection_mode: bool,
    selected: HashSet<i64>,
    queue_open: bool,
    context_menu: Option<i64>,
    context_menu_pos: gpui::Point<gpui::Pixels>,
    toast: Option<(SharedString, Instant)>,
    search: Entity<TextInput>,
    focus_handle: FocusHandle,
    geometry: WindowGeometry,
    #[cfg_attr(not(windows), allow(dead_code))]
    hwnd: isize,
    _search_sub: gpui::Subscription,
    _online_search_sub: gpui::Subscription,
    _bounds_sub: gpui::Subscription,
    _tray: Option<Arc<TrayService>>,
    _hotkeys: Option<Arc<rgmusic_platform::hotkeys::HotkeyService>>,
    media_tx: Sender<MediaMsg>,
    media_tick: u32,
    progress_bounds: Rc<Cell<Bounds<gpui::Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<gpui::Pixels>>>,
    dragging_progress: bool,
    pending_seek_commit: bool,
    dragging_volume: bool,
    spectrum: Vec<f32>,
    sleep_deadline: Option<Instant>,
    sleep_menu_open: bool,
    mini_mode: bool,
    mini_pinned: bool,
    normal_geometry: Option<WindowGeometry>,
    eq_enabled: bool,
    lyrics: Option<LyricsPayload>,
    lyrics_for: Option<i64>,
    lyrics_loading: bool,
    lyrics_error: Option<String>,
    desktop_lyrics: Arc<DesktopLyricsShared>,
    desktop_handle: Option<WindowHandle<DesktopLyricsView>>,
    desktop_opening: bool,
    last_desktop_toggle: Instant,
    taskbar_enabled: bool,
    taskbar_color: String,
    taskbar_display: String,
    last_taskbar_line: String,
    update_info: Option<UpdateInfo>,
    update_checking: bool,
    update_downloading: bool,
    update_progress: f32,
    update_downloaded: Option<String>,
    update_error: Option<String>,
    online_search: Entity<TextInput>,
    online_query: String,
    online_source: OnlineSource,
    online_section: OnlineSection,
    online_tracks: Vec<OnlineTrack>,
    online_total: i64,
    online_has_more: bool,
    online_page: i64,
    online_card_id: Option<String>,
    online_req_latest: Option<u64>,
    online_loading_more: bool,
    preload_sig: Option<(u64, Option<i64>, usize, usize)>,
    online_loading: bool,
    online_error: Option<String>,
    online_cards: Vec<OnlineCard>,
    online_cards_title: String,
    online_qr: Option<QrState>,
    online_qr_pending: Option<u64>,
    online_qr_seq: u64,
    online_qr_polled_at: Instant,
    online_bootstrapped: bool,
    nav_server: Entity<TextInput>,
    nav_user: Entity<TextInput>,
    nav_pass: Entity<TextInput>,
    nav_query: Entity<TextInput>,
    wdav_name: Entity<TextInput>,
    wdav_url: Entity<TextInput>,
    wdav_user: Entity<TextInput>,
    wdav_pass: Entity<TextInput>,
    wdav_servers: Vec<rgmusic_core::webdav::WebDavServer>,
    wdav_selected_server: Option<String>,
    wdav_path: String,
    wdav_parent: Option<String>,
    wdav_display_path: String,
    wdav_dirs: Vec<rgmusic_core::webdav::WebDavDirItem>,
    wdav_loading: bool,
    wdav_req_id: Option<u64>,
    source_status: String,
    downloads_loaded: bool,
    online_liked: HashSet<String>,
    online_downloads: Vec<OnlineTrack>,
    download_label: String,
    download_pct: f32,
    online_current: Option<OnlineTrack>,
    online_lyrics_key: Option<String>,
    settings: Option<SettingsPayload>,
    cache_bytes: u64,
    cache_files: u64,
    session_saved_at: Instant,
    textures: Arc<TextureCache>,
    cover_cache: Entity<BoundedImageCache>,
    /// Track/nav identity used to trim the cover cache when playback moves on.
    cover_trim_nav: Nav,
    cover_trim_track: Option<i64>,
    cover_trim_online: Option<String>,
    data_rev: u64,
    filter_cache: std::cell::RefCell<
        Option<(Nav, String, SortMode, u64, std::rc::Rc<Vec<usize>>)>,
    >,
    library_tab: LibraryTab,
    library_detail: Option<LibraryDetail>,
    /// Grouped album/artist cards for the current library revision + query.
    library_groups_cache: std::cell::RefCell<
        Option<(u64, LibraryTab, String, std::rc::Rc<Vec<LibraryGroup>>)>,
    >,
    /// Cached queue display rows, invalidated only when `data_rev` or `queue` changes.
    /// Avoids O(queue_len * library_len) lookups and per-frame String allocations
    /// while the queue overlay is open and the UI is otherwise idle.
    queue_items_cache: std::cell::RefCell<
        Option<(u64, Vec<i64>, std::rc::Rc<Vec<(i64, SharedString, String)>>)>,
    >,
    last_db_shrink: Instant,
    custom_bg_img: Option<(String, Arc<Image>)>,
    /// Key of a custom wallpaper that failed to load: prevents `std::fs::read`
    /// of a missing/oversized file on every render frame.
    custom_bg_failed_key: Option<String>,
    active_bg: Option<(String, Arc<Image>)>,
    skin_opacity: u8,
    fx_enabled: bool,
    custom_skin: Option<String>,
    skin_picker_open: bool,
    vol_popover_open: bool,
    quick_search_open: bool,
    quick_search: Entity<TextInput>,
    quick_search_query: String,
    _quick_search_sub: gpui::Subscription,
    new_playlist_open: bool,
    playlist_input: Entity<TextInput>,
    // P5/P7 feature state
    playlist_menu: Option<i64>,
    playlist_menu_pos: (f32, f32),
    rename_playlist_id: Option<i64>,
    rename_playlist_input: Entity<TextInput>,
    lyric_match_open: bool,
    lyric_candidates_for: Option<i64>,
    lyric_candidates: Vec<rgmusic_core::api::lyrics::LyricCandidate>,
    lyric_match_input: Entity<TextInput>,
    online_suggestions: Vec<String>,
    online_detail_title: Option<String>,
    output_devices: Vec<String>,
    hotkeys_status: Option<rgmusic_core::host::GlobalHotkeysStatus>,
    hotkey_capture: Option<String>,
    hotkey_capture_focus: FocusHandle,
    hotkeys_suspended: bool,
    online_search_type: String,
    online_pid_input: Entity<TextInput>,
    folders: Vec<(i64, String)>,
    nd_albums: Vec<OnlineCard>,
    save_dir: String,
    cache_dir: String,
    cache_limit_gb: u32,
    dsp_replay_gain: bool,
    dsp_pitch_preserve: bool,
    library_tools_open: bool,
    custom_sources: Vec<(i64, String, String)>,
    source_url_input: Entity<TextInput>,
    source_title_input: Entity<TextInput>,
    _task: gpui::Task<()>,
}

#[derive(Debug, Clone)]
struct QrState {
    req_id: u64,
    source: OnlineSource,
    wechat: bool,
    key: String,
    image_path: Option<PathBuf>,
    status: String,
    poll_inflight: bool,
}

/// Remove a temporary QR image off the UI thread; shared by modal close,
/// superseded responses, and stale created-QR signals.
fn discard_qr_image(path: Option<PathBuf>) {
    if let Some(path) = path {
        let key = format!("qr-remove:{}", path.display());
        crate::async_persist::submit(key, Duration::from_millis(0), move || {
            let _ = std::fs::remove_file(path);
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct ScanState {
    done: usize,
    total: usize,
    active: bool,
}

struct TagEditState {
    id: i64,
    album_artist: String,
    track_no: i64,
    year: i64,
    title: Entity<TextInput>,
    artist: Entity<TextInput>,
    album: Entity<TextInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Default,
    Title,
    Artist,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibraryTab {
    Tracks,
    Albums,
    Artists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibraryGroupKind {
    Album,
    Artist,
}

#[derive(Debug, Clone)]
struct LibraryDetail {
    kind: LibraryGroupKind,
    name: String,
}

#[derive(Debug, Clone)]
struct LibraryGroup {
    kind: LibraryGroupKind,
    name: String,
    subtitle: String,
    cover: Option<String>,
    count: usize,
}

fn track_in_library_group(track: &UiTrack, kind: LibraryGroupKind, name: &str) -> bool {
    let name = name.trim();
    match kind {
        LibraryGroupKind::Album => {
            let album = track.album.trim();
            if name == "未知专辑" {
                album.is_empty()
            } else {
                album.eq_ignore_ascii_case(name)
            }
        }
        LibraryGroupKind::Artist => {
            let artist = track.artist.trim();
            let album_artist = track.album_artist.trim();
            if name == "未知艺术家" {
                artist.is_empty()
            } else {
                artist.eq_ignore_ascii_case(name) || album_artist.eq_ignore_ascii_case(name)
            }
        }
    }
}

impl Focusable for MainWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MainWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        theme: Theme,
            handles: PlatformHandles,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let weak_self = cx.weak_entity();
        let search = cx.new(|cx| {
            let weak = weak_self.clone();
            TextInput::new(
                "搜索歌曲、歌手或专辑",
                "",
                cx,
                |_text, _window, _cx| {},
                move |_text, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.focus_handle.focus(window, cx);
                    });
                },
            )
        });
        let search_sub = cx.observe(&search, |this: &mut Self, input, cx| {
            this.query = input.read(cx).text().to_string();
            cx.notify();
        });
        let online_search = cx.new(|cx| {
            let weak = weak_self.clone();
            TextInput::new(
                "搜索在线曲库（回车或点击搜索）",
                "",
                cx,
                |_text, _window, _cx| {},
                move |text, _window, cx| {
                    let query = text.trim().to_string();
                    let _ = weak.update(cx, |this, cx| {
                        this.online_query = query;
                        this.run_online_search();
                        cx.notify();
                    });
                },
            )
        });
        let online_search_sub = cx.observe(&online_search, |this: &mut Self, input, cx| {
            this.online_query = input.read(cx).text().to_string();
            cx.notify();
        });
        let nav_server = cx.new(|cx| TextInput::new("Navidrome 服务器地址", "", cx, |_, _, _| {}, |_, _, _| {}));
        let nav_user = cx.new(|cx| TextInput::new("用户名", "", cx, |_, _, _| {}, |_, _, _| {}));
        let nav_pass = cx.new(|cx| TextInput::new("密码", "", cx, |_, _, _| {}, |_, _, _| {}));
        let nav_query = cx.new(|cx| TextInput::new("搜索 Navidrome 曲库", "", cx, |_, _, _| {}, |_, _, _| {}));
        let wdav_name = cx.new(|cx| TextInput::new("名称（可选，如：我的 NAS）", "", cx, |_, _, _| {}, |_, _, _| {}));
        let wdav_url = cx.new(|cx| TextInput::new("WebDAV 地址（http/https，如 https://nas:5006/dav/）", "", cx, |_, _, _| {}, |_, _, _| {}));
        let wdav_user = cx.new(|cx| TextInput::new("用户名", "", cx, |_, _, _| {}, |_, _, _| {}));
        let wdav_pass = cx.new(|cx| TextInput::new("密码", "", cx, |_, _, _| {}, |_, _, _| {}));
        let quick_search = cx.new(|cx| {
            let weak = weak_self.clone();
            TextInput::new(
                "搜索本地歌曲、歌手、专辑，或跳转在线搜索…",
                "",
                cx,
                |_text, _window, _cx| {},
                move |_text, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.submit_quick_search(window, cx);
                    });
                },
            )
        });
        let quick_search_sub = cx.observe(&quick_search, |this: &mut Self, input, cx| {
            this.quick_search_query = input.read(cx).text().to_string();
            cx.notify();
        });
        let playlist_input = cx.new(|cx| {
            let weak = weak_self.clone();
            TextInput::new(
                "歌单名称",
                "",
                cx,
                |_, _, _| {},
                move |text, window, cx| {
                    let name = text.to_string();
                    let _ = weak.update(cx, |this, cx| {
                        this.create_playlist_named(&name, window, cx);
                    });
                },
            )
        });

        let PlatformHandles {
            tray,
            hotkeys,
            tray_rx,
            hotkey_rx,
            media_rx,
            media_tx,
            hwnd_tx: _,
            core,
        } = handles;
        let geometry = window_state::load();
        let hwnd = window_hwnd(window);
        // Real libraries load asynchronously so window construction never blocks
        // on full-table queries or per-playlist entry queries on the UI thread.
        let data = match &core {
            Some(_) => from_tracks(Vec::new(), Vec::new()),
            None => demo_data(),
        };
        let session = core
            .as_ref()
            .map(|service| play_session::load(service.app_data()))
            .unwrap_or_default();
        let initial_session_track = session.track_id;
        let resume_on_start =
            core.is_some() && session.was_playing && session.track_id.is_some();
        let current = if core.is_some() {
            None
        } else {
            (!data.tracks.is_empty()).then_some(0)
        };
        let volume = if core.is_some() {
            if session.volume.is_finite() {
                session.volume.clamp(0.0, 1.0)
            } else {
                0.8
            }
        } else {
            0.75
        };
        let speed = if core.is_some() {
            if session.speed.is_finite() {
                session.speed.clamp(0.5, 2.0)
            } else {
                1.0
            }
        } else {
            1.0
        };
        if let Some(service) = &core {
            service.set_volume_live(volume);
            service.set_speed(speed);
        }
        let progress_ms = if core.is_some() && session.track_id.is_some() {
            session.pos_ms
        } else {
            0
        };
        let pending_resume = if core.is_some() {
            session
                .track_id
                .filter(|_| session.pos_ms > 0)
                .map(|id| (id, session.pos_ms))
        } else {
            None
        };
        let scan = core
            .as_ref()
            .and_then(|service| service.scan_state())
            .filter(|(_, _, active)| *active)
            .map(|(done, total, active)| ScanState {
                done,
                total,
                active,
            });
        let core_signals = core.as_ref().map(|service| service.signals());
        let queue: Vec<i64> = data
            .tracks
            .iter()
            .filter(|t| !t.missing)
            .map(|t| t.id)
            .collect();
        let queue_pos = current
            .and_then(|i| data.tracks.get(i))
            .and_then(|t| queue.iter().position(|id| *id == t.id))
            .unwrap_or(0);
        let appearance = AppearancePrefs::load();
        if let Some(service) = &core {
            service.set_fx_enabled(appearance.fx_enabled);
        }
        let taskbar_prefs = load_taskbar_prefs();
        if let Some(service) = &core {
            let color = if taskbar_prefs.color.is_empty() {
                None
            } else {
                Some(taskbar_prefs.color.clone())
            };
            service.core.host.taskbar_lyrics_set_color(color);
            let _ = service
                .core
                .host
                .taskbar_lyrics_set_display(taskbar_prefs.display.clone());
            let _ = service
                .core
                .host
                .taskbar_lyrics_set_enabled(taskbar_prefs.enabled);
        }
        let shuffle_order = if session.shuffle {
            rgmusic_core::player::build_shuffle_order(queue.len(), queue_pos as i32)
        } else {
            Vec::new()
        };
        let library_initial_loaded = core.is_none();
        let mut this = Self {
            theme,
            nav: Nav::Library,
            sidebar_open: true,
            data,
            core,
            tray_text: String::new(),
            core_signals,
            scan,
            scan_clear_at: None,
            current,
            queue,
            queue_pos,
            fail_streak: 0,
            last_engine_seq: 0,
            pending_resume,
            local_play_req: 0,
            local_play_inflight: None,
            library_reload_dirty: false,
            library_initial_loaded,
            initial_session_track,
            resume_on_start,
            playing: false,
            progress_ms,
            volume,
            last_volume: volume.max(0.05),
            fade_target: volume,
            fade_remaining: 0,
            speed,
            shuffle: session.shuffle,
            shuffle_order,
            repeat: session.repeat == 1,
            repeat_one: session.repeat == 2,
            query: String::new(),
            sort: SortMode::Default,
            import_modal: false,
            tag_modal: None,
            delete_confirm: None,
            selection_mode: false,
            selected: HashSet::new(),
            queue_open: false,
            context_menu: None,
            context_menu_pos: point(px(0.0), px(0.0)),
            toast: None,
            search,
            focus_handle,
            geometry,
            hwnd,
            _search_sub: search_sub,
            _online_search_sub: online_search_sub,
            _bounds_sub: cx.observe_window_bounds(window, |this: &mut Self, window, cx| {
                let bounds = window.bounds();
                let display = window.display(cx).map(|d| d.bounds());
                let full_size = display
                    .map(|d| {
                        bounds.size.width.as_f32() >= d.size.width.as_f32() - 8.0
                            && bounds.size.height.as_f32() >= d.size.height.as_f32() - 8.0
                    })
                    .unwrap_or(false);
                let maximized = window.is_maximized() || full_size;
                let maximized_changed = this.geometry.maximized != maximized;
                let _ = maximized_changed;
                this.geometry.maximized = maximized;
                if !maximized {
                    this.geometry.x = bounds.origin.x.as_f32();
                    this.geometry.y = bounds.origin.y.as_f32();
                    this.geometry.width = bounds.size.width.as_f32();
                    this.geometry.height = bounds.size.height.as_f32();
                }
                // Never persist the compact mini bounds as the startup geometry.
                let geometry = if this.mini_mode {
                    this.normal_geometry.unwrap_or(this.geometry)
                } else {
                    this.geometry
                };
                crate::async_persist::submit(
                    "window_geometry",
                    Duration::from_millis(300),
                    move || window_state::save(geometry),
                );
                #[cfg(windows)]
                if this.hwnd != 0 && maximized_changed {
                    rgmusic_platform::win::apply_rounded_corners(this.hwnd, !maximized);
                }
            }),
            _tray: tray,
            _hotkeys: hotkeys,
            media_tx: media_tx.clone(),
            media_tick: 0,
            progress_bounds: Rc::new(Cell::new(Bounds::default())),
            volume_bounds: Rc::new(Cell::new(Bounds::default())),
            dragging_progress: false,
            pending_seek_commit: false,
            dragging_volume: false,
            spectrum: Vec::new(),
            sleep_deadline: None,
            sleep_menu_open: false,
            mini_mode: false,
            mini_pinned: false,
            normal_geometry: None,
            eq_enabled: false,
            lyrics: None,
            lyrics_for: None,
            lyrics_loading: false,
            lyrics_error: None,
            desktop_lyrics: DesktopLyricsShared::new(),
            desktop_handle: None,
            desktop_opening: false,
            last_desktop_toggle: Instant::now(),
            taskbar_enabled: taskbar_prefs.enabled,
            taskbar_color: taskbar_prefs.color,
            taskbar_display: taskbar_prefs.display,
            last_taskbar_line: String::new(),
            update_info: None,
            update_checking: false,
            update_downloading: false,
            update_progress: 0.0,
            update_downloaded: None,
            update_error: None,
            online_search,
            online_query: String::new(),
            online_source: OnlineSource::Netease,
            online_section: OnlineSection::Search,
            online_tracks: Vec::new(),
            online_total: 0,
            online_has_more: false,
            online_page: 1,
            online_card_id: None,
            online_req_latest: None,
            online_loading_more: false,
            preload_sig: None,
            online_loading: false,
            online_error: None,
            online_cards: Vec::new(),
            online_cards_title: String::new(),
            online_qr: None,
            online_qr_pending: None,
            online_qr_seq: 0,
            online_qr_polled_at: Instant::now(),
            online_bootstrapped: false,
            nav_server,
            nav_user,
            nav_pass,
            nav_query,
            wdav_name,
            wdav_url,
            wdav_user,
            wdav_pass,
            wdav_servers: Vec::new(),
            wdav_selected_server: None,
            wdav_path: String::new(),
            wdav_parent: None,
            wdav_display_path: "/".into(),
            wdav_dirs: Vec::new(),
            wdav_loading: false,
            wdav_req_id: None,
            source_status: String::new(),
            downloads_loaded: false,
            online_liked: HashSet::new(),
            online_downloads: Vec::new(),
            download_label: String::new(),
            download_pct: 0.0,
            online_current: None,
            online_lyrics_key: None,
            settings: None,
            cache_bytes: 0,
            cache_files: 0,
            session_saved_at: Instant::now(),
            textures: Arc::new(TextureCache::default()),
            cover_cache: BoundedImageCache::new_entity(cx, 64 * 1024 * 1024, 800),
            cover_trim_nav: Nav::Library,
            cover_trim_track: None,
            cover_trim_online: None,
            data_rev: 0,
            filter_cache: std::cell::RefCell::new(None),
            library_tab: LibraryTab::Tracks,
            library_detail: None,
            library_groups_cache: std::cell::RefCell::new(None),
            queue_items_cache: std::cell::RefCell::new(None),
            last_db_shrink: Instant::now(),
            custom_bg_img: None,
            custom_bg_failed_key: None,
            active_bg: None,
            skin_opacity: appearance.skin_opacity,
            fx_enabled: appearance.fx_enabled,
            custom_skin: appearance.custom_skin.filter(|p| std::path::Path::new(p).is_file()),
            skin_picker_open: false,
            vol_popover_open: false,
            quick_search_open: false,
            quick_search,
            quick_search_query: String::new(),
            _quick_search_sub: quick_search_sub,
            new_playlist_open: false,
            playlist_input,
            playlist_menu: None,
            playlist_menu_pos: (40.0, 40.0),
            rename_playlist_id: None,
            rename_playlist_input: cx.new(|cx| {
                TextInput::new("歌单名称", "", cx, |_, _, _| {}, |_, _, _| {})
            }),
            lyric_match_open: false,
            lyric_candidates_for: None,
            lyric_candidates: Vec::new(),
            lyric_match_input: cx.new(|cx| {
                TextInput::new("搜索歌词关键词", "", cx, |_, _, _| {}, |_, _, _| {})
            }),
            online_suggestions: Vec::new(),
            online_detail_title: None,
            output_devices: Vec::new(),
            hotkeys_status: None,
            hotkey_capture: None,
            hotkey_capture_focus: cx.focus_handle(),
            hotkeys_suspended: false,
            online_search_type: "song".into(),
            online_pid_input: cx.new(|cx| {
                TextInput::new("在线歌单 ID", "", cx, |_, _, _| {}, |_, _, _| {})
            }),
            folders: Vec::new(),
            nd_albums: Vec::new(),
            save_dir: String::new(),
            cache_dir: String::new(),
            cache_limit_gb: 2,
            dsp_replay_gain: false,
            dsp_pitch_preserve: true,
            library_tools_open: false,
            custom_sources: Vec::new(),
            source_url_input: cx.new(|cx| TextInput::new("音频文件直链（http/https）", "", cx, |_, _, _| {}, |_, _, _| {})),
            source_title_input: cx.new(|cx| TextInput::new("可选标题", "", cx, |_, _, _| {}, |_, _, _| {})),
            _task: cx.spawn(async move |this, cx| {
                MainWindow::poll_platform(this, cx, tray_rx, hotkey_rx, media_rx).await;
            }),
        };
        this.push_media_update();
        if let Some(track) = this.current_track() {
            if !track.is_demo {
                let id = track.id;
                this.request_lyrics(id);
            }
        }
        if let Some(core) = &this.core {
            core.load_settings();
            core.sleep_deadline_get_async();
            core.reload_library_async();
            core.apply_saved_hotkeys();
            core.output_devices_list();
            core.library_list_folders();
            core.save_dir_get();
            core.cache_dir_get();
            core.sources_list();
            core.webdav_load_servers();
            core.auto_check_update();
        }
        this
    }

    async fn poll_platform(
        this: gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncApp,
        tray_rx: Receiver<TrayAction>,
        hotkey_rx: Receiver<HotkeyAction>,
        media_rx: Receiver<MediaAction>,
    ) {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let mut tray = Vec::new();
            while let Ok(action) = tray_rx.try_recv() {
                tray.push(action);
            }
            let mut hotkeys = Vec::new();
            while let Ok(action) = hotkey_rx.try_recv() {
                hotkeys.push(action);
            }
            let mut media = Vec::new();
            while let Ok(action) = media_rx.try_recv() {
                media.push(action);
            }
            let result = this.update(cx, |this, cx| {
                let had_input = !tray.is_empty() || !hotkeys.is_empty() || !media.is_empty();
                this.handle_tray(tray, cx);
                this.handle_hotkeys(hotkeys, cx);
                this.handle_media(media, cx);
                let dirty = this.tick(cx);
                if had_input || dirty || this.playing {
                    cx.notify();
                }
            });
            if result.is_err() {
                return;
            }
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut dirty = false;
        // The Now Playing page decodes a full 600px cover for every track. The
        // bounded cache (64 MB) fills during rapid "next" clicks and then stays
        // at budget, which reads as a leak. Trim it whenever the displayed track
        // or page changes so old decoded covers are released back to the OS.
        let trim_track = self.current_track().map(|track| track.id);
        let trim_online = self.online_current.as_ref().map(|track| track.key());
        if self.nav != self.cover_trim_nav
            || trim_track != self.cover_trim_track
            || trim_online != self.cover_trim_online
        {
            self.cover_trim_nav = self.nav;
            self.cover_trim_track = trim_track;
            self.cover_trim_online = trim_online;
            self.cover_cache
                .update(cx, |cache, cx| cache.trim_to(12, cx));
        }
        if self.fade_remaining > 0 {
            dirty = true;
            self.fade_remaining -= 1;
            let level = if self.fade_remaining == 0 {
                self.fade_target
            } else {
                self.fade_target * (5 - self.fade_remaining) as f32 / 6.0
            };
            if let Some(core) = &self.core {
                core.set_volume_live(level);
            }
        }
        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(3) {
                dirty = true;
                self.toast = None;
            }
        }
        let want_hotkey_suspend = self.hotkey_capture.is_some();
        if want_hotkey_suspend != self.hotkeys_suspended {
            self.hotkeys_suspended = want_hotkey_suspend;
            rgmusic_platform::hotkeys::set_suspended(want_hotkey_suspend);
        }
        if let Some(deadline) = self.sleep_deadline {
            if Instant::now() >= deadline {
                dirty = true;
                self.sleep_deadline = None;
                self.playing = false;
                if let Some(core) = &self.core {
                    core.sleep_deadline_set(0);
                    core.pause();
                }
                self.show_toast("睡眠定时已停止播放".into());
            }
        }
        let events = self
            .core
            .as_ref()
            .map(|core| core.drain_events())
            .unwrap_or_default();
        if !events.is_empty() {
            dirty = true;
        }
        self.process_core_events(events);
        // Only project the FFT snapshot while the visual FX layer is actually
        // rendered; otherwise this allocated a fresh `Vec<f32>` every tick for
        // a value nothing consumed.
        if self.fx_enabled {
            if let Some(spectrum) = self.core.as_ref().and_then(|core| core.latest_spectrum()) {
                self.spectrum = spectrum;
            }
        }
        let signals = self.core_signals.clone();
        if let Some(rx) = signals {
            while let Ok(signal) = rx.try_recv() {
                dirty = true;
                match signal {
                    CoreSignal::TagUpdated(meta) => {
                        if let Some(idx) = self.data.tracks.iter().position(|t| t.id == meta.id) {
                            self.data.tracks[idx].title = meta.title.clone().into();
                            self.data.tracks[idx].artist = meta.artist.clone().into();
                            self.data.tracks[idx].album = meta.album.clone().into();
                            self.data_rev += 1;
                        }
                        self.show_toast("标签已更新".into());
                    }
                    CoreSignal::Lyrics { track_id, payload } => {
                        if self.current_track().map(|track| track.id) == Some(track_id) {
                            self.lyrics = Some(payload);
                            self.lyrics_loading = false;
                            self.lyrics_error = None;
                            self.last_taskbar_line.clear();
                            self.sync_taskbar_lines();
                        }
                    }
                    CoreSignal::LyricsError { track_id, message } => {
                        if self.current_track().map(|track| track.id) == Some(track_id) {
                            self.lyrics_loading = false;
                            self.lyrics_error = Some(message);
                        }
                    }
                    CoreSignal::LibraryReloaded => {
                        self.library_reload_dirty = true;
                    }
                    CoreSignal::LibraryLoaded { tracks, playlists } => {
                        let playlists = playlists
                            .into_iter()
                            .map(|(id, name, count, track_ids)| crate::demo::UiPlaylist {
                                id,
                                name: name.into(),
                                count,
                                track_ids,
                            })
                            .collect();
                        let initial = !self.library_initial_loaded;
                        self.library_initial_loaded = true;
                        self.apply_library_data(tracks, playlists, initial);
                    }
                    CoreSignal::SleepDeadline(Some(deadline_ms)) => {
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        if deadline_ms > now_ms {
                            dirty = true;
                            self.sleep_deadline =
                                Some(Instant::now() + Duration::from_millis(deadline_ms - now_ms));
                        } else if let Some(core) = &self.core {
                            core.sleep_deadline_set(0);
                        }
                    }
                    CoreSignal::SleepDeadline(None) => {}
                    CoreSignal::FolderAdded(result) => match result {
                        Ok(true) => {
                            self.scan = Some(ScanState {
                                done: 0,
                                total: 0,
                                active: true,
                            });
                            self.show_toast("已加入文件夹，正在扫描…".into());
                        }
                        Ok(false) => self.show_toast("该文件夹已在曲库中".into()),
                        Err(e) => self.show_toast(format!("导入失败：{e}").into()),
                    },
                    CoreSignal::PlaylistCreated { name, result } => match result {
                        Ok(id) => {
                            if !self.data.playlists.iter().any(|p| p.id == id) {
                                self.data.playlists.push(crate::demo::UiPlaylist {
                                    id,
                                    name: name.clone().into(),
                                    count: 0,
                                    track_ids: Vec::new(),
                                });
                            }
                            self.data_rev += 1;
                            self.nav = Nav::Playlist(id);
                            self.show_toast(format!("已创建歌单「{name}」").into());
                        }
                        Err(err) => {
                            self.new_playlist_open = true;
                            self.show_toast(format!("创建歌单失败：{err}").into());
                        }
                    },
                    CoreSignal::LocalPlayResult { req, resume_pos, error } => {
                        // Drop stale responses from rapid clicks or superseded online plays.
                        if req != self.local_play_req {
                            continue;
                        }
                        self.local_play_inflight = None;
                        if let Some(err) = error {
                            if err != rgmusic_core::engine::SUPERSEDED {
                                self.playing = false;
                                self.show_toast(format!("播放失败：{err}").into());
                            }
                        } else {
                            if let Some(core) = &self.core {
                                core.set_volume_live(0.0);
                            }
                            self.playing = true;
                            self.fade_target = self.volume;
                            self.fade_remaining = 5;
                            if let Some(pos) = resume_pos {
                                self.progress_ms = pos;
                            }
                            self.save_session();
                            self.push_media_update();
                        }
                    }
                    CoreSignal::UpdateChecked(info) => {
                        self.update_checking = false;
                        if let Some(info) = info {
                            self.update_info = Some(info);
                            self.update_downloaded = None;
                            self.update_error = None;
                            self.update_progress = 0.0;
                        } else {
                            self.show_toast("当前已是最新版本".into());
                        }
                    }
                    CoreSignal::UpdateDownloaded(path) => {
                        self.update_downloading = false;
                        self.update_progress = 1.0;
                        self.update_downloaded = Some(path);
                        self.update_error = None;
                        self.show_toast("更新包下载并验签完成".into());
                    }
                    CoreSignal::UpdateDownloadFailed(message) => {
                        self.update_downloading = false;
                        self.update_error = Some(message);
                    }
                    CoreSignal::OnlineSearch { source, tracks, total, has_more, page, req_id, error } => {
                        // 只接受最新一次在线列表请求的响应，丢弃乱序到达的旧查询/旧分页
                        if self.online_req_latest != Some(req_id) {
                            continue;
                        }
                        self.online_loading = false;
                        self.online_loading_more = false;
                        self.online_error = error.clone();
                        if page == 0 {
                            // 榜单卡片加载失败：仅展示错误信息，不覆盖曲目列表
                            continue;
                        }
                        if error.is_none() {
                            self.online_page = page;
                            self.online_has_more = has_more;
                        } else if page > 1 {
                            // 分页失败时保持已有列表与页码，仅结束加载更多状态
                            continue;
                        }
                        if page <= 1 {
                            self.online_total = total;
                            self.online_tracks = tracks;
                        } else {
                            if total > 0 {
                                self.online_total = total;
                            }
                            let known: HashSet<String> = self
                                .online_tracks
                                .iter()
                                .map(|t| t.key())
                                .collect();
                            for t in tracks {
                                if !known.contains(&t.key()) {
                                    self.online_tracks.push(t);
                                }
                            }
                        }
                        if self.online_section == OnlineSection::Recommend {
                            self.online_total = 0;
                            let _ = source;
                        }
                    }
                    CoreSignal::OnlineCards { source, title, cards, req_id } => {
                        let _ = source;
                        if self.online_req_latest != Some(req_id) {
                            continue;
                        }
                        self.online_loading = false;
                        self.online_error = None;
                        self.online_cards_title = title;
                        self.online_cards = cards;
                    }
                    CoreSignal::OnlinePlayStarted(key) => {
                        if self.online_current.as_ref().map(|t| t.key()).as_deref()
                            == Some(key.as_str())
                        {
                            log::debug!("[online] play started {key}");
                            self.playing = true;
                            self.progress_ms = 0;
                            self.show_toast("在线播放已开始".into());
                        }
                    }
                    CoreSignal::OnlinePlayFailed { key, message } => {
                        if self.online_current.as_ref().map(|t| t.key()).as_deref()
                            == Some(key.as_str())
                        {
                            self.online_current = None;
                            self.online_lyrics_key = None;
                            self.lyrics_loading = false;
                            self.playing = self.core.as_ref().map(|c| c.is_active()).unwrap_or(false);
                            self.show_toast(format!("在线播放失败：{message}").into());
                        }
                    }
                    CoreSignal::OnlineDownloadStarted(key) => {
                        log::debug!("[online] download done {key}");
                        self.download_pct = 1.0;
                        self.download_label.clear();
                        if let Some(core) = &self.core {
                            core.online_download_list();
                        }
                        // 完成 toast 统一由 manual done 事件弹出，避免双弹
                    }
                    CoreSignal::OnlineDownloadFailed(message) => {
                        self.download_pct = 0.0;
                        self.download_label.clear();
                        self.show_toast(format!("下载失败：{message}").into());
                    }
                    CoreSignal::OnlineLiked { key, liked } => {
                        if liked {
                            self.online_liked.insert(key);
                        } else {
                            self.online_liked.remove(&key);
                        }
                    }
                    CoreSignal::OnlineQr {
                        req_id,
                        source,
                        wechat,
                        key,
                        image_path,
                    } => {
                        if self.online_qr_pending != Some(req_id) {
                            discard_qr_image(image_path);
                            continue;
                        }
                        self.online_qr_pending = None;
                        self.clear_online_qr();
                        self.online_qr_polled_at = Instant::now();
                        self.online_qr = Some(QrState {
                            req_id,
                            source,
                            wechat,
                            key,
                            image_path,
                            status: "waiting".into(),
                            poll_inflight: false,
                        });
                    }
                    CoreSignal::OnlineQrStatus {
                        req_id,
                        status,
                        nickname,
                        error,
                    } => {
                        if self.online_qr.as_ref().map(|qr| qr.req_id) != Some(req_id) {
                            continue;
                        }
                        if let Some(qr) = &mut self.online_qr {
                            qr.poll_inflight = false;
                        }
                        if let Some(error) = error {
                            self.show_toast(format!("扫码状态获取失败：{error}").into());
                            continue;
                        }
                        if let Some(qr) = &mut self.online_qr {
                            qr.status = status.clone();
                        }
                        if status == "success" {
                            self.clear_online_qr();
                            self.show_toast(
                                if nickname.is_empty() {
                                    "登录成功".into()
                                } else {
                                    format!("登录成功：{nickname}").into()
                                },
                            );
                            if let Some(core) = &self.core {
                                core.load_settings();
                            }
                        } else if status == "expired" {
                            self.clear_online_qr();
                            self.show_toast("二维码已过期，请重新获取".into());
                        }
                    }
                    CoreSignal::OnlineLyrics { key, payload } => {
                        if self.online_lyrics_key.as_deref() == Some(key.as_str()) {
                            self.lyrics = Some(payload);
                            self.lyrics_loading = false;
                            self.lyrics_error = None;
                            self.last_taskbar_line.clear();
                            self.sync_taskbar_lines();
                        }
                    }
                    CoreSignal::DownloadList(tracks) => {
                        self.online_downloads = tracks;
                    }
                    CoreSignal::SettingsLoaded(settings) => {
                        self.settings = Some(settings);
                    }
                    CoreSignal::WebdavServers(servers) => {
                        if self.wdav_selected_server.as_ref().map(|sel| !servers.iter().any(|s| &s.id == sel)).unwrap_or(true) {
                            self.wdav_selected_server = servers.first().map(|s| s.id.clone());
                        }
                        self.wdav_servers = servers;
                    }
                    CoreSignal::WebdavDir { listing, tracks, req_id, error } => {
                        if self.wdav_req_id != Some(req_id) {
                            continue;
                        }
                        self.wdav_loading = false;
                        if let Some(l) = listing {
                            self.wdav_path = l.path.clone();
                            self.wdav_parent = l.parent.clone();
                            self.wdav_display_path = l.display.clone();
                            self.wdav_dirs = l.dirs.clone();
                            self.online_total = tracks.len() as i64;
                            self.online_tracks = tracks;
                            self.online_error = None;
                        } else {
                            self.online_error = Some(error.unwrap_or_else(|| "WebDAV 目录读取失败".into()));
                        }
                    }
                    CoreSignal::SourceStatus(status) => {
                        self.source_status = status.clone();
                        self.show_toast(status.into());
                    }
                    CoreSignal::SettingsChanged => {
                        if let Some(core) = &self.core {
                            core.load_settings();
                        }
                        self.show_toast("设置已保存".into());
                    }
                    CoreSignal::CacheStats { bytes, files } => {
                        self.cache_bytes = bytes;
                        self.cache_files = files;
                    }
                    CoreSignal::SkinImagePrepared(path) => {
                        let old = self.custom_skin.replace(path.clone());
                        if let Some(old) = old {
                            if old != path {
                                if let Some(core) = &self.core {
                                    core.remove_skin_image_async(old);
                                }
                            }
                        }
                        self.theme.skin = None;
                        self.theme.save();
                        let custom_skin = self.custom_skin.clone();
                        crate::async_persist::submit(
                            "appearance_custom_skin",
                            Duration::from_millis(80),
                            move || {
                                AppearancePrefs::update(|prefs| {
                                    prefs.custom_skin = custom_skin;
                                    prefs.skin = None;
                                });
                            },
                        );
                        self.show_toast("自定义皮肤已应用".into());
                    }
                    CoreSignal::ActionDone(message) => self.show_toast(message.into()),
                    CoreSignal::LyricCandidates { track_id, candidates } => {
                        self.lyric_candidates_for = Some(track_id);
                        self.lyric_candidates = candidates;
                        self.lyric_match_open = true;
                    }
                    CoreSignal::OnlineSuggestions { source, items } => {
                        if self.online_source == source {
                            self.online_suggestions = items;
                        }
                    }
                    CoreSignal::OnlineDetail { title, tracks, cards } => {
                        self.online_detail_title = Some(title.clone());
                        self.online_cards_title = title;
                        self.online_tracks = tracks;
                        self.online_cards = cards;
                        self.online_loading = false;
                        self.online_error = None;
                        self.online_section = OnlineSection::Search;
                        self.nav = Nav::Online;
                    }
                    CoreSignal::OutputDevices(devices) => self.output_devices = devices,
                    CoreSignal::HotkeysStatus(status) => self.hotkeys_status = Some(status),
                    CoreSignal::ValueResult { kind, value } => self.handle_value_result(kind, &value),
                    CoreSignal::Error(e) => {
                        self.online_loading = false;
                        self.show_toast(e.into());
                    }
                }
            }
        }
        if std::mem::take(&mut self.library_reload_dirty) {
            if let Some(core) = &self.core {
                core.reload_library_async();
            }
        }
        let mut real_playing = false;
        if let Some(core) = &self.core {
            if let Some(snapshot) = core.snapshot() {
                real_playing = snapshot.state.playing;
                // While an async local play or a progress-bar drag is in progress,
                // do not let intermediate engine snapshots overwrite UI state.
                let local_starting = self.local_play_inflight.is_some();
                if !local_starting {
                    if self.online_current.is_none() {
                        if let Some(id) = snapshot.state.info.id {
                            let track_changed = self.last_engine_seq != 0
                                && self.last_engine_seq != snapshot.state.seq;
                            // The engine id is stable for the whole track, so only
                            // run the O(library)/O(queue) lookups when it actually
                            // changes (or the UI hasn't caught up yet).
                            if self.current_track().map(|t| t.id) == Some(id) {
                                if track_changed {
                                    self.lyrics_for = None;
                                    self.request_lyrics(id);
                                    self.save_session();
                                }
                            } else if let Some(idx) =
                                self.data.tracks.iter().position(|t| t.id == id)
                            {
                                // 引擎内预载直接续播时（seq 变化），同步 UI 队列位置与歌词
                                self.current = Some(idx);
                                if let Some(qpos) = self.queue.iter().position(|qid| *qid == id) {
                                    self.queue_pos = qpos;
                                }
                                if track_changed {
                                    self.lyrics_for = None;
                                    self.request_lyrics(id);
                                    self.save_session();
                                }
                            }
                        }
                    }
                    if snapshot.state.seq != self.last_engine_seq
                        || snapshot.state.playing != self.playing
                    {
                        dirty = true;
                    }
                    self.playing = snapshot.state.playing;
                }
                self.last_engine_seq = snapshot.state.seq;
                if !self.dragging_progress && !local_starting && snapshot.pos != self.progress_ms {
                    dirty = true;
                    self.progress_ms = snapshot.pos;
                }
                // WebDAV 等在线封面的逻辑 URI（webdav-cover://）在起播解析后落为本地缓存路径，
                // 由引擎快照回填给 online_current，驱动底栏/正在播放封面与系统媒体控件同步显示。
                if let Some(online) = self.online_current.as_mut() {
                    // Compare the path first: this runs on every 200ms tick, and
                    // the `is_file` stat is only needed when the cover actually
                    // changed (previously it hit the filesystem every tick).
                    if online.cover != snapshot.state.info.cover
                        && !snapshot.state.info.cover.is_empty()
                        && std::path::Path::new(&snapshot.state.info.cover).is_file()
                        && (snapshot.state.info.qid.as_deref() == Some(online.id.as_str())
                            || snapshot.state.info.qid.is_none())
                    {
                        online.cover = snapshot.state.info.cover.clone();
                        dirty = true;
                        self.push_media_update();
                    }
                }
                if snapshot.state.playing && snapshot.pos > 1000 && self.fail_streak > 0 {
                    self.fail_streak = 0;
                }
            } else if self
                .current_track()
                .map(|t| !t.is_demo)
                .unwrap_or(false)
            {
                self.playing = false;
            }
        }
        let demo_mode = self
            .current_track()
            .map(|t| t.is_demo)
            .unwrap_or(self.data.demo);
        if demo_mode {
            if self.playing {
                let dur = self.current_duration();
                self.progress_ms = self.progress_ms.saturating_add(200);
                if self.progress_ms >= dur {
                    self.next_track(true);
                    return true;
                }
                self.media_tick += 1;
                if self.media_tick >= 5 {
                    self.media_tick = 0;
                    let _ = self.media_tx.send_blocking(MediaMsg::Position {
                        playing: self.playing,
                        pos_ms: self.progress_ms,
                    });
                }
            }
        }
        if self.nav == Nav::Online && !self.online_bootstrapped {
            self.online_bootstrapped = true;
            dirty = true;
            if !matches!(self.online_source, OnlineSource::Webdav | OnlineSource::Navidrome) {
                self.load_online_charts();
            }
        }
        if self.nav == Nav::Downloads && !self.downloads_loaded {
            self.downloads_loaded = true;
            dirty = true;
            if let Some(core) = &self.core {
                core.online_download_list();
            }
        }
        if self.online_qr.is_some() && self.online_qr_polled_at.elapsed() > Duration::from_secs(2) {
            self.online_qr_polled_at = Instant::now();
            self.poll_online_qr();
        }
        self.sync_preload();
        self.update_desktop_lyrics();
        self.update_taskbar_lyrics();
        let tray_text = if self.playing {
            let line = self.current_lyric_line();
            if line.is_empty() {
                self.current_track()
                    .map(|track| format!("{} - {}", track.title, track.artist))
                    .unwrap_or_else(|| "RGmusic".to_string())
            } else {
                line.to_string()
            }
        } else {
            "RGmusic".to_string()
        };
        if tray_text != self.tray_text {
            if let Some(tray) = &self._tray {
                tray.set_tooltip(&tray_text);
            }
            self.tray_text = tray_text;
        }
        if !demo_mode && real_playing && self.session_saved_at.elapsed() > Duration::from_secs(2) {
            self.session_saved_at = Instant::now();
            self.save_session();
        }
        if !self.playing && self.last_db_shrink.elapsed() >= Duration::from_secs(120) {
            self.last_db_shrink = Instant::now();
            if let Some(core) = &self.core {
                core.shrink_sqlite_cache();
            }
        }
        match self.scan {
            Some(scan) if scan.active => self.scan_clear_at = None,
            Some(_) => {
                let deadline = *self
                    .scan_clear_at
                    .get_or_insert_with(|| Instant::now() + Duration::from_secs(4));
                if Instant::now() >= deadline {
                    self.scan = None;
                    self.scan_clear_at = None;
                    dirty = true;
                }
            }
            None => self.scan_clear_at = None,
        }
        dirty
    }

    fn process_core_events(&mut self, events: Vec<Arc<CoreEvent>>) {
        for event in events {
            match event.as_ref() {
                CoreEvent::ScanProgress { payload, .. } => {
                    let done = payload.get("done").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let total = payload.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let active = payload
                        .get("active")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    self.scan = if total == 0 && !active {
                        None
                    } else {
                        Some(ScanState { done, total, active })
                    };
                }
                CoreEvent::UpdateProgress(payload) => {
                    let received = payload.get("received").and_then(|v| v.as_u64()).unwrap_or(0);
                    let total = payload.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
                    if total > 0 {
                        self.update_progress = (received as f32 / total as f32).clamp(0.0, 1.0);
                    }
                }
                CoreEvent::DownloadProgress(payload) => {
                    // 仅手动下载（manual=true）驱动手动下载条；播放缓存 stream:true 不干扰
                    let manual = payload
                        .get("manual")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !manual {
                        continue;
                    }
                    let done = payload.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
                    if done {
                        let failed = payload
                            .get("failed")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false)
                            || payload
                                .get("error")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.is_empty());
                        if failed {
                            self.download_pct = 0.0;
                            self.download_label.clear();
                        } else {
                            self.download_pct = 1.0;
                            self.download_label.clear();
                            if let Some(core) = &self.core {
                                core.online_download_list();
                            }
                            self.show_toast("下载完成".into());
                        }
                    } else {
                        if let Some(title) = payload.get("url").and_then(|v| v.as_str()) {
                            self.download_label = title.to_string();
                        }
                        if let Some(pct) = payload.get("pct").and_then(|v| v.as_f64()) {
                            self.download_pct = (pct as f32 / 100.0).clamp(0.0, 1.0);
                        }
                    }
                }
                CoreEvent::LibraryChanged { .. } => {
                    self.library_reload_dirty = true;
                }
                CoreEvent::PlayerTrackEnded(payload) => {
                    let seq = payload.get("seq").and_then(|v| v.as_u64());
                    if let (Some(seq), Some(core)) = (seq, &self.core) {
                        // 丢弃过期播完事件（期间用户已手动换曲或新曲已起播）
                        if core.play_seq() != seq {
                            continue;
                        }
                    }
                    if self.online_current.is_some() {
                        self.next_track(true);
                    } else if self.repeat_one {
                        if let Some(i) = self.current {
                            if !self.play_index(i) {
                                self.fail_streak += 1;
                                if self.fail_streak >= 3 {
                                    self.fail_streak = 0;
                                    if let Some(core) = &self.core {
                                        core.stop();
                                    }
                                    self.show_toast("连续播放失败，已停止".into());
                                }
                            }
                        }
                    } else {
                        self.next_track(true);
                    }
                }
                CoreEvent::PlayerError(payload) => {
                    let seq = payload.get("seq").and_then(|v| v.as_u64());
                    if let (Some(seq), Some(core)) = (seq, &self.core) {
                        if core.play_seq() != seq && core.is_active() {
                            continue;
                        }
                    }
                    let message = payload
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("播放失败");
                    self.playing = false;
                    self.fail_streak += 1;
                    if self.fail_streak < 3 {
                        self.show_toast(format!("{message}，自动跳过").into());
                        self.next_track(false);
                    } else {
                        self.fail_streak = 0;
                        if let Some(core) = &self.core {
                            core.stop();
                        }
                        self.show_toast("连续播放失败，已停止".into());
                    }
                }
                CoreEvent::Raw { topic, payload, .. }
                    if topic == "player://download-failed" =>
                {
                    let seq = payload.get("seq").and_then(|v| v.as_u64());
                    let relevant = match (seq, &self.core) {
                        (Some(s), Some(core)) => core.play_seq() == s,
                        _ => true,
                    };
                    if relevant {
                        let err = payload
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("网络音频流下载失败");
                        if let Some(core) = &self.core {
                            self.playing = core.is_active();
                        }
                        self.show_toast(format!("在线音频加载失败：{err}").into());
                    }
                }
                CoreEvent::Raw { topic, payload, .. }
                    if topic == "player://exclusive-fallback" =>
                {
                    let reason = payload
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("独占模式不可用");
                    self.show_toast(format!("WASAPI 独占回退：{reason}").into());
                }
                _ => {}
            }
        }
    }

    fn apply_library_data(
        &mut self,
        tracks: Vec<rgmusic_core::models::TrackMeta>,
        playlists: Vec<crate::demo::UiPlaylist>,
        initial: bool,
    ) {
        let current_id = if initial {
            self.pending_resume
                .map(|(id, _)| id)
                .or(self.initial_session_track)
                .filter(|id| *id > 0)
        } else {
            self.current_track().map(|t| t.id).filter(|id| *id > 0)
        };
        self.data = from_tracks(tracks, playlists);
        self.data_rev += 1;
        self.current = current_id
            .and_then(|id| self.data.tracks.iter().position(|t| t.id == id))
            .or_else(|| (!self.data.tracks.is_empty()).then_some(0));
        if initial {
            let matched_resume = self
                .current_track()
                .map(|t| Some(t.id) == current_id)
                .unwrap_or(false);
            if !matched_resume {
                self.progress_ms = 0;
                self.pending_resume = None;
            }
        }
        // Preserve the user's queue ordering across library reloads; only drop
        // deleted tracks and append newly discovered ones.
        let track_ids: HashSet<i64> = self
            .data
            .tracks
            .iter()
            .filter(|t| !t.missing)
            .map(|t| t.id)
            .collect();
        let old_queue = std::mem::take(&mut self.queue);
        let mut new_queue: Vec<i64> = old_queue
            .into_iter()
            .filter(|id| track_ids.contains(id))
            .collect();
        let queued: HashSet<i64> = new_queue.iter().copied().collect();
        for track in &self.data.tracks {
            if !track.missing && !queued.contains(&track.id) {
                new_queue.push(track.id);
            }
        }
        self.queue = new_queue;
        self.queue_pos = current_id
            .and_then(|id| self.queue.iter().position(|qid| *qid == id))
            .unwrap_or(0);
        self.rebuild_shuffle_order();
        // Resume the track that was playing when the app was last closed. This
        // has to run after the queue is rebuilt: `play_index` maps the track
        // into the fresh queue and consumes `pending_resume` for the position.
        if initial && std::mem::take(&mut self.resume_on_start) {
            let resumable = self
                .current_track()
                .map(|t| Some(t.id) == current_id && !t.missing)
                .unwrap_or(false);
            if resumable {
                if let Some(index) = self.current {
                    self.play_index(index);
                }
            }
        }
        if !initial {
            if let Some(scan) = &mut self.scan {
                scan.active = false;
            }
            self.show_toast(format!("曲库已更新：{} 首", self.data.tracks.len()).into());
        }
    }

    fn should_close_to_tray(&self) -> bool {
        self.core
            .as_ref()
            .map(|service| service.core.close_to_tray.load(Ordering::Relaxed))
            .unwrap_or(true)
    }

    fn clear_online_qr(&mut self) {
        self.online_qr_pending = None;
        if let Some(qr) = self.online_qr.take() {
            discard_qr_image(qr.image_path);
        }
    }

    /// Intercept the main-window close request. Returns `true` when the window
    /// should actually close (exit action), `false` when it was hidden to tray.
    pub fn on_window_close_requested(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        if !self.should_close_to_tray() {
            self.save_session_now();
            crate::async_persist::flush_all_now();
            self.clear_online_qr();
            return true;
        }
        self.save_session();
        let hidden = {
            #[cfg(windows)]
            {
                if self.hwnd != 0 {
                    // `ShowWindow` dispatches WM_SIZE/WM_ACTIVATE synchronously; run it
                    // after the current GPUI App borrow has been released so window
                    // callbacks do not silently fail try_borrow_mut.
                    let hwnd = self.hwnd;
                    _cx.spawn(async move |_this, _cx| {
                        rgmusic_platform::win::show_window(hwnd, false);
                    })
                    .detach();
                    true
                } else {
                    false
                }
            }
            #[cfg(not(windows))]
            {
                _window.minimize_window();
                true
            }
        };
        if hidden {
            if let Some(core) = &self.core {
                core.set_frontend_suspended(true);
            }
            // No main-window cover is visible while hidden to the tray; keep
            // only one recent entry so the bulk of decoded covers is released.
            self.cover_cache.update(_cx, |cache, cx| cache.trim_to(1, cx));
            log::info!("[window] hidden to tray");
            false
        } else {
            true
        }
    }

    fn show_main_window(&mut self, cx: &mut Context<Self>) {
        if let Some(core) = &self.core {
            core.set_frontend_suspended(false);
            // Scan progress events are suppressed while hidden; re-sync the
            // in-flight banner from the snapshot instead of leaving it stale.
            if let Some((done, total, active)) = core.scan_state() {
                if active {
                    self.scan = Some(ScanState {
                        done,
                        total,
                        active,
                    });
                }
            }
        }
        #[cfg(windows)]
        if self.hwnd != 0 {
            let hwnd = self.hwnd;
            cx.spawn(async move |_this, _cx| {
                rgmusic_platform::win::restore_window(hwnd);
            })
            .detach();
        }
        cx.activate(true);
    }

    fn rebuild_shuffle_order(&mut self) {
        self.shuffle_order = if self.shuffle {
            rgmusic_core::player::build_shuffle_order(self.queue.len(), self.queue_pos as i32)
        } else {
            Vec::new()
        };
    }

    fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        self.rebuild_shuffle_order();
        self.save_session();
        self.show_toast(if self.shuffle { "随机播放已开启" } else { "随机播放已关闭" }.into());
        cx.notify();
    }

    fn handle_tray(&mut self, actions: Vec<TrayAction>, cx: &mut Context<Self>) {
        for action in actions {
            match action {
                TrayAction::Show => self.show_main_window(cx),
                TrayAction::PlayPause => self.toggle_play(),
                TrayAction::Next => self.next_track(false),
                TrayAction::Prev => self.prev_track(),
                TrayAction::Quit => {
                    self.save_session_now();
                    crate::async_persist::flush_all_now();
                    self.clear_online_qr();
                    cx.quit();
                }
            }
        }
    }

    fn handle_hotkeys(&mut self, actions: Vec<HotkeyAction>, cx: &mut Context<Self>) {
        for action in actions {
            match action {
                HotkeyAction::PlayPause => self.toggle_play(),
                HotkeyAction::PrevTrack => self.prev_track(),
                HotkeyAction::NextTrack => self.next_track(false),
                HotkeyAction::VolumeUp => self.change_volume(self.volume + 0.05),
                HotkeyAction::VolumeDown => self.change_volume(self.volume - 0.05),
                HotkeyAction::ToggleDesktopLyrics => self.toggle_desktop_lyrics(cx),
                HotkeyAction::LikeCurrent => {
                    if let Some(i) = self.current {
                        self.toggle_like(i);
                    }
                }
            }
            cx.notify();
        }
    }

    fn handle_media(&mut self, actions: Vec<MediaAction>, cx: &mut Context<Self>) {
        let real = self.core.is_some()
            && (self.online_current.is_some()
                || self
                    .current_track()
                    .map(|t| !t.is_demo)
                    .unwrap_or(false));
        for action in actions {
            if real {
                match action {
                    MediaAction::Play => {
                        if !self.playing {
                            self.toggle_play();
                        }
                    }
                    MediaAction::Pause => {
                        if self.playing {
                            if let Some(core) = &self.core {
                                core.pause();
                            }
                            self.playing = false;
                            self.save_session();
                        }
                    }
                    MediaAction::Toggle => self.toggle_play(),
                    MediaAction::Next => self.next_track(false),
                    MediaAction::Prev => self.prev_track(),
                    MediaAction::Stop => {
                        if let Some(core) = &self.core {
                            core.stop();
                        }
                        self.playing = false;
                        self.progress_ms = 0;
                    }
                    MediaAction::SeekForward => {
                        self.seek_to(self.progress_ms.saturating_add(10_000))
                    }
                    MediaAction::SeekBackward => {
                        self.seek_to(self.progress_ms.saturating_sub(10_000))
                    }
                    MediaAction::SetPosition(ms) => self.seek_to(ms),
                    MediaAction::Show => self.show_main_window(cx),
                }
            } else {
                match action {
                    MediaAction::Play => self.playing = true,
                    MediaAction::Pause => self.playing = false,
                    MediaAction::Toggle => self.playing = !self.playing,
                    MediaAction::Next => self.next_track(false),
                    MediaAction::Prev => self.prev_track(),
                    MediaAction::Stop => {
                        self.playing = false;
                        self.progress_ms = 0;
                    }
                    MediaAction::SeekForward => {
                        self.progress_ms =
                            (self.progress_ms + 10_000).min(self.current_duration())
                    }
                    MediaAction::SeekBackward => {
                        self.progress_ms = self.progress_ms.saturating_sub(10_000)
                    }
                    MediaAction::SetPosition(ms) => {
                        self.progress_ms = ms.min(self.current_duration())
                    }
                    MediaAction::Show => self.show_main_window(cx),
                }
                self.push_media_update();
            }
            cx.notify();
        }
    }

    fn reset_online_list_state(&mut self) {
        self.online_card_id = None;
        self.online_page = 1;
        self.online_has_more = false;
        self.online_loading_more = false;
        self.online_loading = false;
        self.online_total = 0;
    }

    fn run_online_search(&mut self) {
        self.online_bootstrapped = true;
        self.reset_online_list_state();
        self.online_section = OnlineSection::Search;
        self.online_tracks.clear();
        self.online_cards.clear();
        self.online_cards_title.clear();
        let Some(core) = &self.core else {
            self.online_error = Some("演示模式不支持在线搜索".into());
            self.online_req_latest = None;
            return;
        };
        self.online_loading = true;
        self.online_error = None;
        let keyword = self.online_query.clone();
        if self.online_search_type != "song" {
            core.online_typed_search(
                self.online_source,
                keyword.clone(),
                self.online_search_type.clone(),
                1,
            );
        } else {
            let page = core.online_search(self.online_source, keyword.clone(), 1);
            self.online_req_latest = Some(page);
        }
        if !keyword.trim().is_empty() {
            core.online_suggest(self.online_source, keyword);
        }
    }

    fn select_online_source(&mut self, source: OnlineSource) {
        self.online_source = source;
        self.online_req_latest = None;
        self.reset_online_list_state();
        self.online_tracks.clear();
        self.online_cards.clear();
        self.online_error = None;
        if source == OnlineSource::Webdav {
            self.wdav_selected_server = None;
            self.open_webdav_browser();
            return;
        }
        match self.online_section {
            OnlineSection::Charts => {
                if let Some(core) = &self.core {
                    self.online_loading = true;
                    let req = core.online_toplists(source);
                    self.online_req_latest = Some(req);
                }
            }
            OnlineSection::Recommend => self.load_online_recommend(),
            OnlineSection::Search => {
                if !self.online_query.is_empty() {
                    self.run_online_search();
                }
            }
        }
    }

    fn load_online_charts(&mut self) {
        if self.online_source == OnlineSource::Webdav {
            return;
        }
        self.online_section = OnlineSection::Charts;
        self.reset_online_list_state();
        self.online_error = None;
        self.online_tracks.clear();
        self.online_cards.clear();
        if let Some(core) = &self.core {
            self.online_loading = true;
            let req = core.online_toplists(self.online_source);
            self.online_req_latest = Some(req);
        } else {
            self.online_req_latest = None;
            self.online_error = Some("演示模式不支持在线榜单".into());
        }
    }

    fn load_online_recommend(&mut self) {
        self.online_section = OnlineSection::Recommend;
        self.reset_online_list_state();
        self.online_error = None;
        self.online_tracks.clear();
        self.online_cards.clear();
        self.online_req_latest = None;
        if let Some(core) = &self.core {
            if self.online_source == OnlineSource::Netease {
                self.online_loading = true;
                let req = core.online_recommend();
                self.online_req_latest = Some(req);
            } else {
                self.online_error = Some("个性推荐目前仅支持网易云（需登录）".into());
            }
        } else {
            self.online_error = Some("演示模式不支持个性推荐".into());
        }
    }

    fn open_online_card(&mut self, card: OnlineCard) {
        self.reset_online_list_state();
        self.online_section = OnlineSection::Search;
        self.online_tracks.clear();
        self.online_cards.clear();
        self.online_cards_title = card.title.clone();
        self.online_card_id = Some(card.id.clone());
        if let Some(core) = &self.core {
            self.online_loading = true;
            self.online_error = None;
            let req = core.online_playlist(self.online_source, card.id, 1);
            self.online_req_latest = Some(req);
        } else {
            self.online_req_latest = None;
            self.online_error = Some("演示模式不支持在线榜单曲目".into());
        }
    }

    fn load_more_online(&mut self) {
        if self.online_section != OnlineSection::Search
            || self.online_loading
            || self.online_loading_more
            || !self.online_has_more
        {
            return;
        }
        let next_page = self.online_page.saturating_add(1);
        if let Some(core) = &self.core {
            self.online_loading_more = true;
            self.online_error = None;
            let req = if let Some(card_id) = &self.online_card_id {
                core.online_playlist(self.online_source, card_id.clone(), next_page)
            } else if !self.online_query.trim().is_empty() {
                core.online_search(self.online_source, self.online_query.clone(), next_page)
            } else {
                self.online_loading_more = false;
                return;
            };
            self.online_req_latest = Some(req);
        }
    }

    fn sync_preload(&mut self) {
        let target: Option<(i64, usize)> = (|| {
            if self.core.is_none() || self.online_current.is_some() || self.repeat_one {
                return None;
            }
            let len = self.queue.len();
            if len == 0 {
                return None;
            }
            let pos = self.queue_pos.min(len - 1);
            let next_pos = if self.shuffle {
                if self.shuffle_order.len() != len {
                    return None;
                }
                let cur = self
                    .shuffle_order
                    .iter()
                    .position(|&i| i == pos)
                    .unwrap_or(0);
                if cur + 1 < len {
                    Some(self.shuffle_order[cur + 1])
                } else if self.repeat {
                    Some(self.shuffle_order[0])
                } else {
                    None
                }
            } else if pos + 1 < len {
                Some(pos + 1)
            } else if self.repeat {
                Some(0)
            } else {
                None
            }?;
            let id = *self.queue.get(next_pos)?;
            if self.data.tracks.iter().any(|t| t.id == id && !t.missing) {
                Some((id, next_pos))
            } else {
                None
            }
        })();
        let seq = self.core.as_ref().map(|c| c.play_seq()).unwrap_or(0);
        let sig = (
            seq,
            target.map(|t| t.0),
            target.map(|t| t.1).unwrap_or(usize::MAX),
            self.queue.len(),
        );
        if self.preload_sig != Some(sig) {
            self.preload_sig = Some(sig);
            if let Some(core) = &self.core {
                core.set_preload_track(target.map(|t| t.0), target.map(|t| t.1));
            }
        }
    }

    fn play_online(&mut self, track: OnlineTrack) {
        let Some(core) = &self.core else {
            return;
        };
        // Invalidate any in-flight local play UI state; engine request tokens also
        // supersede the background local play before it takes the transition lock.
        self.local_play_req = 0;
        self.local_play_inflight = None;
        let key = track.key();
        let title = track.title.clone();
        self.online_current = Some(track.clone());
        self.online_lyrics_key = Some(key);
        self.current = None;
        self.playing = true;
        self.progress_ms = 0;
        self.lyrics = None;
        self.lyrics_for = None;
        self.lyrics_loading = true;
        self.lyrics_error = None;
        self.push_media_update();
        core.online_play(track.clone());
        core.online_lyrics(track);
        self.show_toast(format!("正在解析：{title}").into());
    }

    fn download_online_track(&mut self, track: OnlineTrack) {
        if let Some(core) = &self.core {
            self.download_label = track.title.clone();
            self.download_pct = 0.0;
            core.online_download(track);
            self.show_toast("已加入下载队列".into());
        }
    }

    fn like_online_track(&mut self, track: OnlineTrack) {
        let key = track.key();
        let liked = !self.online_liked.contains(&key);
        if let Some(core) = &self.core {
            core.online_like(track, liked);
        }
    }

    /// Start a fresh QR login for the current source. `wechat` only affects QQ
    /// Music, which supports both QQ-app and WeChat QR codes.
    fn create_online_qr(&mut self, wechat: bool) {
        self.clear_online_qr();
        let source = self.online_source;
        let wechat = wechat && source == OnlineSource::Qq;
        self.online_qr_seq = self.online_qr_seq.wrapping_add(1).max(1);
        let req_id = self.online_qr_seq;
        if let Some(core) = &self.core {
            self.online_qr_pending = Some(req_id);
            self.online_qr_polled_at = Instant::now();
            core.online_qr_create(req_id, source, wechat);
        }
    }

    fn poll_online_qr(&mut self) {
        let Some(qr) = self.online_qr.as_mut() else {
            return;
        };
        if qr.poll_inflight || qr.status == "success" || qr.status == "expired" {
            return;
        }
        qr.poll_inflight = true;
        let (req_id, source, wechat, key) = (qr.req_id, qr.source, qr.wechat, qr.key.clone());
        if let Some(core) = &self.core {
            // Poll with the source/mode stored on the QR itself, not the
            // currently selected tab; switching tabs must not corrupt login.
            core.online_qr_check(req_id, source, wechat, key);
        } else {
            qr.poll_inflight = false;
        }
    }

    fn show_toast(&mut self, message: SharedString) {
        self.toast = Some((message, Instant::now()));
    }

    fn current_track(&self) -> Option<&UiTrack> {
        self.current.and_then(|i| self.data.tracks.get(i))
    }

    fn current_duration(&self) -> u64 {
        if let Some(online) = &self.online_current {
            return online.duration_ms.max(1);
        }
        self.current_track().map(|t| t.duration_ms).unwrap_or(1)
    }

    fn is_demo(&self) -> bool {
        self.current_track()
            .map(|t| t.is_demo)
            .unwrap_or(self.data.demo)
    }

    fn toggle_play(&mut self) {
        if let Some(online) = self.online_current.clone() {
            if let Some(core) = &self.core {
                if core.is_active() {
                    if self.playing {
                        core.pause();
                        self.playing = false;
                    } else {
                        core.resume();
                        self.playing = true;
                    }
                } else {
                    self.play_online(online);
                }
            }
            return;
        }
        log::debug!(
            "[ui] toggle_play current={:?} playing={} demo={}",
            self.current,
            self.playing,
            self.is_demo()
        );
        if !self.is_demo() {
            let Some(core) = &self.core else {
                return;
            };
            if self.current.is_none() {
                if !self.data.tracks.is_empty() {
                    self.play_index(0);
                }
                return;
            }
            if core.is_active() {
                if self.playing {
                    core.pause();
                    self.playing = false;
                    self.save_session();
                } else {
                    core.resume();
                    self.playing = true;
                }
            } else if let Some(i) = self.current {
                self.play_index(i);
            }
            return;
        }
        self.playing = !self.playing;
        self.push_media_update();
    }

    fn play_id(&mut self, id: i64) -> bool {
        if let Some(index) = self.data.tracks.iter().position(|t| t.id == id) {
            return self.play_index(index);
        }
        false
    }

    fn play_queue_pos(&mut self, pos: usize) -> bool {
        if let Some(id) = self.queue.get(pos).copied() {
            let ok = self.play_id(id);
            if ok {
                self.queue_pos = pos;
            }
            return ok;
        }
        false
    }

    fn next_track(&mut self, auto: bool) {
        if self.online_current.is_some() {
            if auto && self.repeat_one {
                if let Some(cur) = self.online_current.clone() {
                    self.play_online(cur);
                }
                return;
            }
            let cur_key = self.online_current.as_ref().map(|t| t.key());
            let pos = self
                .online_tracks
                .iter()
                .position(|t| Some(t.key()) == cur_key);
            let len = self.online_tracks.len();
            let next_idx = match pos {
                Some(p) if p + 1 < len => Some(p + 1),
                _ if self.repeat && len > 0 => Some(0),
                _ => None,
            };
            if let Some(idx) = next_idx {
                let track = self.online_tracks[idx].clone();
                self.play_online(track);
            } else {
                if let Some(core) = &self.core {
                    core.stop();
                }
                self.playing = false;
                self.progress_ms = 0;
            }
            return;
        }
        if auto && self.repeat_one {
            if let Some(i) = self.current {
                if !self.play_index(i) {
                    self.fail_streak += 1;
                    if self.fail_streak >= 3 {
                        self.fail_streak = 0;
                        if let Some(core) = &self.core {
                            core.stop();
                        }
                        self.show_toast("连续播放失败，已停止".into());
                    }
                }
            }
            return;
        }
        if self.queue.is_empty() {
            self.queue = self
                .data
                .tracks
                .iter()
                .filter(|t| !t.missing)
                .map(|t| t.id)
                .collect();
            self.queue_pos = 0;
        }
        let len = self.queue.len();
        if len == 0 {
            return;
        }
        let pos = self
            .current_track()
            .and_then(|t| self.queue.iter().position(|&qid| qid == t.id))
            .unwrap_or_else(|| self.queue_pos.min(len - 1));
        self.queue_pos = pos;
        let next = if self.shuffle {
            if self.shuffle_order.len() != len {
                self.shuffle_order =
                    rgmusic_core::player::build_shuffle_order(len, pos as i32);
            }
            let cur = self
                .shuffle_order
                .iter()
                .position(|&i| i == pos)
                .unwrap_or(0);
            let mut idx = cur + 1;
            if idx >= len {
                if self.repeat {
                    self.shuffle_order =
                        rgmusic_core::player::build_shuffle_order(len, pos as i32);
                    idx = if len > 1 { 1 } else { 0 };
                } else {
                    self.playing = false;
                    if let Some(core) = &self.core {
                        core.stop();
                    }
                    return;
                }
            }
            let candidate = self.shuffle_order[idx];
            if candidate == pos && len > 1 {
                self.shuffle_order =
                    rgmusic_core::player::build_shuffle_order(len, pos as i32);
                self.shuffle_order
                    .get(1)
                    .copied()
                    .unwrap_or((pos + 1) % len)
            } else {
                candidate
            }
        } else if pos + 1 < len {
            pos + 1
        } else if self.repeat {
            0
        } else {
            self.playing = false;
            if let Some(core) = &self.core {
                core.stop();
            }
            return;
        };
        if !self.play_queue_pos(next) && auto {
            self.fail_streak += 1;
            if self.fail_streak < 3 {
                self.next_track(true);
            } else {
                self.fail_streak = 0;
                self.playing = false;
                if let Some(core) = &self.core {
                    core.stop();
                }
                self.show_toast("连续播放失败，已停止".into());
            }
        }
    }

    fn prev_track(&mut self) {
        if self.online_current.is_some() {
            let cur_key = self.online_current.as_ref().map(|t| t.key());
            let pos = self
                .online_tracks
                .iter()
                .position(|t| Some(t.key()) == cur_key);
            let target = pos.and_then(|p| {
                if p > 0 {
                    Some(p - 1)
                } else if self.repeat && !self.online_tracks.is_empty() {
                    Some(self.online_tracks.len() - 1)
                } else {
                    None
                }
            });
            if let Some(idx) = target {
                let track = self.online_tracks[idx].clone();
                self.play_online(track);
            } else if let Some(core) = &self.core {
                core.seek_async(0);
            }
            return;
        }
        let len = self.queue.len();
        if len == 0 {
            return;
        }
        let pos = self.queue_pos.min(len - 1);
        let prev = if pos > 0 {
            pos - 1
        } else if self.repeat {
            len - 1
        } else {
            0
        };
        self.play_queue_pos(prev);
    }

    fn play_index(&mut self, index: usize) -> bool {
        log::debug!("[ui] play_index {index}");
        if index >= self.data.tracks.len() {
            return false;
        }
        if self.data.tracks[index].missing {
            self.show_toast("文件已缺失，无法播放".into());
            return false;
        }
        let id = self.data.tracks[index].id;
        let demo = self.data.tracks[index].is_demo;
        let resume_pos = self
            .pending_resume
            .take()
            .filter(|(pid, _)| *pid == id)
            .map(|(_, pos)| pos);
        if self.library_detail.is_some() {
            // Album/artist detail plays only the visible group, matching the
            // original detail page's "play all" behaviour.
            self.queue = self
                .filtered_indices()
                .iter()
                .filter_map(|i| self.data.tracks.get(*i).filter(|t| !t.missing).map(|t| t.id))
                .collect();
            self.queue_pos = self
                .queue
                .iter()
                .position(|qid| *qid == id)
                .unwrap_or(0);
        } else if let Some(pos) = self.queue.iter().position(|qid| *qid == id) {
            self.queue_pos = pos;
        } else {
            self.queue = self
                .filtered_indices()
                .iter()
                .filter_map(|i| self.data.tracks.get(*i).filter(|t| !t.missing).map(|t| t.id))
                .collect();
            self.queue_pos = self
                .queue
                .iter()
                .position(|qid| *qid == id)
                .unwrap_or(0);
        }
        if self.shuffle && self.shuffle_order.len() != self.queue.len() {
            self.shuffle_order =
                rgmusic_core::player::build_shuffle_order(self.queue.len(), self.queue_pos as i32);
        }
        self.current = Some(index);
        self.online_current = None;
        self.online_lyrics_key = None;
        self.progress_ms = 0;
        self.context_menu = None;
        self.data.tracks[index].last_played = now_secs();
        self.data_rev += 1;
        if demo {
            self.playing = true;
            self.push_media_update();
            return true;
        }
        self.request_lyrics(id);
        let Some(core) = &self.core else {
            self.playing = false;
            return false;
        };
        // Dispatch playback to the task pool; completion arrives via LocalPlayResult
        // and is filtered by `local_play_req` so stale clicks never override newer ones.
        let req = core.play_track_async(id, resume_pos);
        self.local_play_req = req;
        self.local_play_inflight = Some(req);
        self.progress_ms = resume_pos.unwrap_or(0);
        self.playing = true;
        self.push_media_update();
        true
    }

    fn request_lyrics(&mut self, id: i64) {
        if self.lyrics_for == Some(id) {
            return;
        }
        self.lyrics_for = Some(id);
        self.lyrics = None;
        self.lyrics_error = None;
        self.lyrics_loading = true;
        if let Some(core) = &self.core {
            core.load_lyrics_async(id);
        }
    }

    fn lyric_line_index(&self) -> Option<usize> {
        let lines = &self.lyrics.as_ref()?.lines;
        if lines.is_empty() {
            return None;
        }
        let mut result = None;
        for (index, line) in lines.iter().enumerate() {
            match line.time_ms {
                Some(time) if time <= self.progress_ms => result = Some(index),
                Some(_) => break,
                None => {}
            }
        }
        result
    }

    /// Borrow the active lyric line (text, translation, next line) instead of
    /// cloning three `String`s on every 200ms tick for the tray/taskbar/desktop
    /// lyric consumers. Empty strings mean "no synced line right now".
    fn current_lyric_parts(&self) -> (&str, &str, &str) {
        let Some(lines) = self.lyrics.as_ref().map(|payload| &payload.lines) else {
            return ("", "", "");
        };
        let Some(index) = self.lyric_line_index() else {
            return ("", "", "");
        };
        let Some(line) = lines.get(index) else {
            return ("", "", "");
        };
        let trans = line.trans.as_deref().unwrap_or("");
        let next = lines
            .get(index + 1)
            .map(|line| line.text.as_str())
            .unwrap_or("");
        (line.text.as_str(), trans, next)
    }

    fn current_lyric_line(&self) -> &str {
        self.current_lyric_parts().0
    }

    fn update_desktop_lyrics(&self) {
        if self.desktop_lyrics.hwnd() == 0 {
            return;
        }
        let (text, trans, next) = self.current_lyric_parts();
        let title = self
            .current_track()
            .map(|track| format!("{} - {}", track.title, track.artist))
            .or_else(|| {
                self.online_current
                    .as_ref()
                    .map(|track| format!("{} - {}", track.title, track.artist))
            })
            .unwrap_or_else(|| "RGmusic".to_string());
        self.desktop_lyrics.update(text, trans, next, &title);
    }

    fn save_taskbar_prefs(&self) {
        let prefs = TaskbarLyricPrefs {
            enabled: self.taskbar_enabled,
            color: self.taskbar_color.clone(),
            display: self.taskbar_display.clone(),
        };
        crate::async_persist::submit("taskbar_prefs", Duration::from_millis(200), move || {
            save_taskbar_prefs(&prefs)
        });
    }

    fn set_taskbar_enabled(&mut self, enabled: bool) {
        self.taskbar_enabled = enabled;
        self.last_taskbar_line.clear();
        if let Some(core) = &self.core {
            let _ = core.core.host.taskbar_lyrics_set_enabled(enabled);
        }
        self.save_taskbar_prefs();
        if enabled {
            self.sync_taskbar_lines();
        }
    }

    fn set_taskbar_color(&mut self, color: String) {
        self.taskbar_color = color.clone();
        self.last_taskbar_line.clear();
        if let Some(core) = &self.core {
            let opt = if color.is_empty() { None } else { Some(color) };
            core.core.host.taskbar_lyrics_set_color(opt);
        }
        self.save_taskbar_prefs();
    }

    fn set_taskbar_display(&mut self, display: String) {
        self.taskbar_display = display.clone();
        if let Some(core) = &self.core {
            let _ = core.core.host.taskbar_lyrics_set_display(display);
        }
        self.save_taskbar_prefs();
    }

    fn sync_taskbar_lines(&self) {
        let Some(core) = &self.core else {
            return;
        };
        let lines = self
            .lyrics
            .as_ref()
            .filter(|p| p.synced)
            .map(|p| {
                p.lines
                    .iter()
                    .filter(|l| l.time_ms.is_some())
                    .map(|l| rgmusic_core::host::TaskbarLine {
                        time_ms: l.time_ms.unwrap_or(0),
                        text: l.text.trim().to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        core.core.host.taskbar_lyrics_set_lines(lines);
    }

    fn update_taskbar_lyrics(&mut self) {
        if !self.taskbar_enabled {
            return;
        }
        let text = self.current_lyric_line().to_string();
        if text == self.last_taskbar_line {
            return;
        }
        self.last_taskbar_line = text.clone();
        let color = if self.taskbar_color.is_empty() {
            None
        } else {
            Some(self.taskbar_color.clone())
        };
        if let Some(core) = &self.core {
            core.core.host.taskbar_lyrics_push_line(text, color);
        }
    }

    fn seek_from_x(&mut self, x: f32) {
        self.seek_from_x_inner(x, true);
    }

    /// During drag only move the visual thumb; commit one seek on mouse release.
    fn preview_seek_from_x(&mut self, x: f32) {
        self.seek_from_x_inner(x, false);
    }

    fn seek_from_x_inner(&mut self, x: f32, commit: bool) {
        let bounds = self.progress_bounds.get();
        let width = bounds.size.width.as_f32();
        if width <= 0.0 {
            return;
        }
        let fraction = ((x - bounds.origin.x.as_f32()) / width).clamp(0.0, 1.0);
        let target = (self.current_duration() as f32 * fraction) as u64;
        if commit {
            self.seek_to(target);
        } else {
            self.progress_ms = target;
            self.pending_seek_commit = true;
        }
    }

    fn commit_pending_seek(&mut self) {
        if std::mem::take(&mut self.pending_seek_commit) {
            self.seek_to(self.progress_ms);
        }
    }

    fn volume_from_x(&mut self, x: f32) {
        let bounds = self.volume_bounds.get();
        let width = bounds.size.width.as_f32();
        if width <= 0.0 {
            return;
        }
        let fraction = ((x - bounds.origin.x.as_f32()) / width).clamp(0.0, 1.0);
        self.change_volume(fraction);
    }

    fn seek_to(&mut self, ms: u64) {
        self.pending_seek_commit = false;
        let ms = ms.min(self.current_duration());
        self.progress_ms = ms;
        if let Some(core) = &self.core {
            if !self.is_demo() {
                core.seek_async(ms);
            }
        }
        self.save_session();
    }

    fn change_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.volume = volume;
        self.fade_remaining = 0;
        if volume > 0.0 {
            self.last_volume = volume;
        }
        if let Some(core) = &self.core {
            core.set_volume(volume);
        }
    }

    fn set_sleep(&mut self, minutes: u64) {
        self.sleep_menu_open = false;
        if let Some(core) = &self.core {
            let target_ms = if minutes == 0 {
                0
            } else {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                now_ms.saturating_add(minutes.saturating_mul(60_000))
            };
            core.sleep_deadline_set(target_ms);
        }
        if minutes == 0 {
            self.sleep_deadline = None;
            self.show_toast("睡眠定时已取消".into());
        } else {
            self.sleep_deadline = Some(Instant::now() + Duration::from_secs(minutes * 60));
            self.show_toast(format!("{} 分钟后停止播放", minutes).into());
        }
    }

    /// Destroy the desktop lyrics GPUI window and release its render resources,
    /// instead of leaving a hidden window (and its ~24 MB surface + 2 threads)
    /// resident for the whole process lifetime.
    fn close_desktop_lyrics(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.desktop_handle.take() {
            self.desktop_lyrics.set_visible(false);
            #[cfg(target_os = "linux")]
            self.desktop_lyrics.sync_x11_overlay();
            // Removing the window destroys its native HWND directly; no synchronous
            // ShowWindow message-pumping call is needed inside the App borrow.
            let _ = cx.update_window(handle.into(), |_, window, _| window.remove_window());
        }
        self.desktop_opening = false;
        self.desktop_lyrics.reset_handle();
    }

    fn toggle_desktop_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.desktop_lyrics.hwnd() == 0 {
            self.desktop_handle = None;
        }
        if self.desktop_opening {
            log::info!("[dlyrics] toggle ignored while opening");
            return;
        }
        if self.last_desktop_toggle.elapsed() < Duration::from_millis(700) {
            log::info!("[dlyrics] toggle debounced");
            return;
        }
        self.last_desktop_toggle = Instant::now();
        let hwnd = self.desktop_lyrics.hwnd();
        if hwnd != 0 {
            if self.desktop_lyrics.visible() && self.desktop_lyrics.locked() {
                self.desktop_lyrics.set_locked(false);
                cx.spawn(async move |_this, _cx| {
                    rgmusic_platform::win::configure_lyrics_window(hwnd, false);
                })
                .detach();
                self.show_toast("桌面歌词已解锁".into());
            } else if self.desktop_lyrics.visible() {
                self.close_desktop_lyrics(cx);
                cx.notify();
                return;
            } else {
                self.desktop_lyrics.set_locked(false);
                cx.spawn(async move |_this, _cx| {
                    rgmusic_platform::win::configure_lyrics_window(hwnd, false);
                    rgmusic_platform::win::show_window(hwnd, true);
                })
                .detach();
                self.desktop_lyrics.set_visible(true);
                self.update_desktop_lyrics();
            }
            self.desktop_lyrics.sync_x11_overlay();
            cx.notify();
            return;
        }
        let saved = desktop_lyrics::load_geometry();
        let geometry = saved.map(|mut geometry| {
            geometry.width = 1000.0;
            geometry.height = 130.0;
            geometry
        }).unwrap_or_else(|| {
            let display = cx.primary_display().map(|display| display.bounds());
            let (display_width, display_height, origin_x, origin_y) = display
                .map(|bounds| {
                    (
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                        bounds.origin.x.as_f32(),
                        bounds.origin.y.as_f32(),
                    )
                })
                .unwrap_or((1920.0, 1080.0, 0.0, 0.0));
            let width = (display_width - 120.0).min(1000.0);
            let height = 130.0;
            desktop_lyrics::LyricsGeometry {
                x: origin_x + (display_width - width) / 2.0,
                y: origin_y + display_height - 240.0,
                width,
                height,
            }
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(geometry.x), px(geometry.y)),
                size: size(px(geometry.width), px(geometry.height)),
            })),
            titlebar: Some(TitlebarOptions {
                title: Some("桌面歌词".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            focus: false,
            show: true,
            kind: WindowKind::Normal,
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let shared = self.desktop_lyrics.clone();
        self.desktop_opening = true;
        let task = cx.open_window(options, move |window, cx| {
            cx.new(|cx| DesktopLyricsView::new(shared, window, cx))
        });
        cx.spawn(async move |this, cx| {
            match task.await {
                Ok(handle) => {
                    let _ = this.update(cx, |this, cx| {
                        this.desktop_handle = Some(handle);
                        this.desktop_opening = false;
                        let hwnd = this.desktop_lyrics.hwnd();
                        if hwnd != 0 {
                            let locked = this.desktop_lyrics.locked();
                            cx.spawn(async move |_this, _cx| {
                                rgmusic_platform::win::configure_lyrics_window(hwnd, locked);
                            })
                            .detach();
                        }
                        this.update_desktop_lyrics();
                        cx.notify();
                    });
                }
                Err(error) => {
                    log::error!("[dlyrics] open failed: {error}");
                    let _ = this.update(cx, |this, cx| {
                        this.desktop_opening = false;
                        this.show_toast(format!("桌面歌词打开失败：{error}").into());
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn toggle_mini(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dragging_volume = false;
        self.dragging_progress = false;
        self.pending_seek_commit = false;
        cx.notify();
        if self.mini_mode {
            self.mini_mode = false;
            self.mini_pinned = false;
            if let Some(geometry) = self.normal_geometry.take() {
                window.resize(size(px(geometry.width), px(geometry.height)));
                #[cfg(windows)]
                {
                    let hwnd = self.hwnd;
                    cx.spawn(async move |_this, _cx| {
                        // Leaving mini mode also releases the always-on-top state
                        // and restores the OS maximize box.
                        rgmusic_platform::win::set_window_topmost(hwnd, false);
                        rgmusic_platform::win::set_window_maximizable(hwnd, true);
                        rgmusic_platform::win::set_window_rect(
                            hwnd,
                            geometry.x,
                            geometry.y,
                            geometry.width,
                            geometry.height,
                        );
                    })
                    .detach();
                }
            }
        } else {
            self.normal_geometry = Some(self.geometry);
            self.mini_mode = true;
            // The mini player renders the current 50px cover; keep a small
            // bounded set of thumbnails instead of full-size Now Playing art.
            self.cover_cache.update(cx, |cache, cx| cache.trim_to(12, cx));
            window.resize(size(px(360.0), px(118.0)));
            #[cfg(windows)]
            {
                let hwnd = self.hwnd;
                // Mini mode must never be OS-maximized; the restore icon exits
                // mini mode instead.
                cx.spawn(async move |_this, _cx| {
                    rgmusic_platform::win::set_window_maximizable(hwnd, false);
                })
                .detach();
            }
        }
    }

    fn cycle_quality(&mut self, source: OnlineSource) {
        let current = self
            .settings
            .as_ref()
            .map(|settings| match source {
                OnlineSource::Netease => settings.quality_netease.as_str(),
                OnlineSource::Qq => settings.quality_qq.as_str(),
                OnlineSource::Kugou => settings.quality_kugou.as_str(),
                _ => settings.quality.as_str(),
            })
            .unwrap_or("standard");
        let options: &[&str] = match source {
            OnlineSource::Qq => &["standard", "high", "lossless", "hires"],
            OnlineSource::Navidrome | OnlineSource::Webdav => &["standard"],
            _ => &["standard", "high", "lossless"],
        };
        let index = options.iter().position(|item| *item == current).unwrap_or(0);
        let next = options[(index + 1) % options.len()];
        if let Some(core) = &self.core {
            core.set_quality(source, next.to_string());
        }
        self.show_toast(format!("{} 音质：{}", source.short(), next).into());
    }

    fn set_theme_style(&mut self, style: ThemeStyle) {
        self.theme = self.theme.with_style(style);
        self.theme.save();
        self.show_toast(format!("{}{}", "主题风格：", style.label()).into());
    }

    fn set_skin(&mut self, skin: Option<Skin>) {
        if let Some(old) = self.custom_skin.take() {
            if let Some(core) = &self.core {
                core.remove_skin_image_async(old);
            }
            AppearancePrefs::update(|prefs| prefs.custom_skin = None);
        }
        self.theme = self.theme.with_skin(skin);
        self.theme.save();
        let message = match skin {
            Some(skin) => format!("{}{}", "皮肤：", skin.label()),
            None => "已关闭皮肤".to_string(),
        };
        self.show_toast(message.into());
    }

    fn set_accent(&mut self, argb: Option<u32>) {
        self.theme = match argb {
            Some(argb) => self.theme.with_accent(argb),
            None => self.theme.reset_accent(),
        };
        self.theme.save();
        self.show_toast("强调色已更新".into());
    }

    fn set_skin_opacity(&mut self, opacity: u8) {
        self.skin_opacity = opacity.clamp(30, 100);
        let value = self.skin_opacity;
        crate::async_persist::submit("skin_opacity", Duration::from_millis(200), move || {
            AppearancePrefs::update(|prefs| prefs.skin_opacity = value);
        });
    }

    fn toggle_skin_fx(&mut self) {
        self.fx_enabled = !self.fx_enabled;
        let enabled = self.fx_enabled;
        crate::async_persist::submit(
            "appearance_fx",
            Duration::from_millis(80),
            move || AppearancePrefs::update(|prefs| prefs.fx_enabled = enabled),
        );
        if let Some(core) = &self.core {
            core.set_fx_enabled(self.fx_enabled);
        }
    }

    fn choose_custom_skin(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = match rx.await {
                Ok(Ok(paths)) => paths,
                Ok(Err(err)) => {
                    log::warn!("[dialog] skin image picker failed: {err}");
                    let _ = this.update(cx, |this, _| {
                        this.show_toast(format!("皮肤选择失败：{err}").into());
                    });
                    None
                }
                Err(_) => None,
            };
            let Some(path) = picked.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(core) = &this.core {
                    core.prepare_skin_image_async(path.to_string_lossy().into_owned());
                } else {
                    let old = this.custom_skin.replace(path.to_string_lossy().into_owned());
                    if let Some(old) = old {
                        if Some(old.as_str()) != this.custom_skin.as_deref() {
                            crate::async_persist::submit(
                                format!("skin-remove:{old}"),
                                Duration::from_millis(0),
                                move || {
                                    let _ = std::fs::remove_file(old);
                                },
                            );
                        }
                    }
                    this.theme.skin = None;
                    this.theme.save();
                    let custom_skin = this.custom_skin.clone();
                    crate::async_persist::submit(
                        "appearance_custom_skin",
                        Duration::from_millis(80),
                        move || {
                            AppearancePrefs::update(|prefs| {
                                prefs.custom_skin = custom_skin;
                                prefs.skin = None;
                            });
                        },
                    );
                    this.show_toast("自定义皮肤已应用".into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_custom_skin(&mut self) {
        if let Some(old) = self.custom_skin.take() {
            if let Some(core) = &self.core {
                core.remove_skin_image_async(old);
            }
        }
        crate::async_persist::submit(
            "appearance_custom_skin",
            Duration::from_millis(80),
            || AppearancePrefs::update(|prefs| prefs.custom_skin = None),
        );
        self.show_toast("已关闭皮肤".into());
    }

    /// Resolve an embedded or custom background texture through the bounded cache.
    fn cached_image(&self, key: &str, format: ImageFormat, bytes: &[u8]) -> Arc<Image> {
        if let Some(image) = self.textures.get(key) {
            return image;
        }
        let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
        self.textures.insert(key, image.clone());
        image
    }

    fn background_image(&mut self) -> Option<(String, Arc<Image>, f32)> {
        if let Some(path) = self.custom_skin.clone() {
            let key = format!("custom:{path}");
            if let Some((cached_key, image)) = &self.custom_bg_img {
                if cached_key == &key {
                    return Some((
                        cached_key.clone(),
                        image.clone(),
                        self.skin_opacity as f32 / 100.0,
                    ));
                }
            }
            // Negative cache: a missing/invalid/oversized custom wallpaper must
            // not trigger a fresh std::fs::read on every render frame.
            if self.custom_bg_failed_key.as_deref() != Some(key.as_str()) {
                let readable = std::fs::metadata(&path)
                    .map(|m| m.is_file() && m.len() <= 24 * 1024 * 1024)
                    .unwrap_or(false);
                let bytes = if readable { std::fs::read(&path).ok() } else { None };
                if let Some(bytes) = bytes {
                    let format = match path.rsplit('.').next().map(|s| s.to_ascii_lowercase()).as_deref() {
                        Some("png") => ImageFormat::Png,
                        Some("jpg") | Some("jpeg") => ImageFormat::Jpeg,
                        Some("bmp") => ImageFormat::Bmp,
                        _ => ImageFormat::Webp,
                    };
                    let image = self.cached_image(&key, format, &bytes);
                    if let Some((_, old)) = self.custom_bg_img.replace((key.clone(), image.clone())) {
                        if old.id != image.id {
                            self.textures.queue_evicted(old);
                        }
                    }
                    self.custom_bg_failed_key = None;
                    return Some((key, image, self.skin_opacity as f32 / 100.0));
                }
                self.custom_bg_failed_key = Some(key);
            }
            self.custom_bg_img = None;
        } else {
            self.custom_bg_failed_key = None;
            if let Some((_, old)) = self.custom_bg_img.take() {
                self.textures.queue_evicted(old);
            }
        }
        let skin = self.theme.skin?;
        let (bytes, format) = assets::skin_art(skin);
        let key = assets::skin_art_key(skin);
        let image = self.cached_image(&key, format, bytes);
        Some((key, image, self.skin_opacity as f32 / 100.0))
    }

    fn apply_eq_preset(&mut self, preset: usize) {
        let gains: [f32; 10] = match preset {
            0 => [0.0; 10],
            1 => [3.0, 2.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            2 => [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 1.0, 3.0, 4.0, 5.0],
            3 => [-2.0, -1.0, 0.0, 1.0, 3.0, 3.0, 2.0, 1.0, 0.0, -1.0],
            _ => [6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0],
        };
        self.eq_enabled = true;
        if let Some(core) = &self.core {
            core.set_eq(gains, true);
        }
        self.show_toast("均衡器已应用".into());
    }

    fn cycle_speed(&mut self) {
        // Original `PlayerBar.tsx` SPEEDS = [0.75, 1, 1.25, 1.5, 2].
        const SPEEDS: [f32; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];
        let next = SPEEDS
            .iter()
            .copied()
            .find(|s| *s > self.speed + 0.001)
            .unwrap_or(1.0);
        self.speed = next;
        if let Some(core) = &self.core {
            core.set_speed(next);
        }
        self.show_toast(format!("播放速度 {next}x").into());
    }

    fn create_playlist_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.show_toast("歌单名称不能为空".into());
            self.playlist_input.read(cx).handle().focus(window, cx);
            cx.notify();
            return;
        }
        if let Some(core) = &self.core {
            // Close the dialog immediately and create on the background pool;
            // PlaylistCreated signal updates nav/list or reopens on error.
            self.new_playlist_open = false;
            self.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
            self.focus_handle.focus(window, cx);
            core.create_playlist_async(&name);
        } else {
            let next_id = self
                .data
                .playlists
                .iter()
                .map(|p| p.id.saturating_abs())
                .max()
                .unwrap_or(0)
                + 1;
            let id = -next_id;
            self.data.playlists.push(crate::demo::UiPlaylist {
                id,
                name: name.clone().into(),
                count: 0,
                track_ids: Vec::new(),
            });
            self.data_rev += 1;
            self.new_playlist_open = false;
            self.nav = Nav::Playlist(id);
            self.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
            self.focus_handle.focus(window, cx);
            self.show_toast(format!("已创建歌单「{name}」（演示数据）").into());
        }
        cx.notify();
    }

    fn open_tag_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(track) = self.data.tracks.get(index) else {
            return;
        };
        if track.is_demo {
            self.show_toast("Demo 曲目没有可编辑的本地标签".into());
            return;
        }
        let (id, title, artist, album, album_artist, track_no, year, _theme) = (
            track.id,
            track.title.to_string(),
            track.artist.to_string(),
            track.album.to_string(),
            track.album_artist.clone(),
            track.track_no,
            track.year,
            self.theme,
        );
        let title_input = cx.new(|cx| {
            TextInput::new("标题", &title, cx, |_, _, _| {}, |_, _, _| {})
        });
        let artist_input = cx.new(|cx| {
            TextInput::new("歌手", &artist, cx, |_, _, _| {}, |_, _, _| {})
        });
        let album_input = cx.new(|cx| {
            TextInput::new("专辑", &album, cx, |_, _, _| {}, |_, _, _| {})
        });
        let title_handle = title_input.read(cx).handle();
        self.tag_modal = Some(TagEditState {
            id,
            album_artist,
            track_no,
            year,
            title: title_input,
            artist: artist_input,
            album: album_input,
        });
        title_handle.focus(window, cx);
    }

        fn queue_reorder(&mut self, from: usize, to: usize) {
            reorder_queue(&mut self.queue, &mut self.queue_pos, from, to);
            self.rebuild_shuffle_order();
        }

        fn queue_move(&mut self, pos: usize, delta: isize) {
        if self.queue.len() < 2 {
            return;
        }
        let target = pos as isize + delta;
        if target < 0 || target >= self.queue.len() as isize {
            return;
        }
        let target = target as usize;
        self.queue.swap(pos, target);
        if self.queue_pos == pos {
            self.queue_pos = target;
        } else if self.queue_pos == target {
            self.queue_pos = pos;
        }
        self.rebuild_shuffle_order();
    }

    fn queue_remove(&mut self, pos: usize) {
        match queue_remove_item(&mut self.queue, &mut self.queue_pos, pos, self.playing) {
            QueueRemoveEffect::Keep => {}
            QueueRemoveEffect::Play(p) => {
                self.play_queue_pos(p);
            }
            QueueRemoveEffect::Stop => {
                if let Some(core) = &self.core {
                    core.stop();
                }
                self.playing = false;
                self.progress_ms = 0;
                self.current = None;
                self.push_media_update();
            }
        }
        self.rebuild_shuffle_order();
    }

    fn queue_play_next(&mut self, track_id: i64) -> bool {
        let current_id = self.current_track().map(|t| t.id);
        let Some(insert_at) =
            queue_play_next(&mut self.queue, &mut self.queue_pos, current_id, track_id)
        else {
            return false;
        };
        self.rebuild_shuffle_order();
        if self.shuffle && !self.shuffle_order.is_empty() {
            if let Some(existing) = self.shuffle_order.iter().position(|&i| i == insert_at) {
                self.shuffle_order.remove(existing);
            }
            let cur = self
                .shuffle_order
                .iter()
                .position(|&i| i == self.queue_pos)
                .unwrap_or(0);
            let after_cur = (cur + 1).min(self.shuffle_order.len());
            self.shuffle_order.insert(after_cur, insert_at);
        }
        true
    }

    fn batch_like(&mut self, liked: bool) {
        if self.selected.is_empty() {
            self.show_toast("请先选择曲目".into());
            return;
        }
        let ids: Vec<i64> = self.selected.iter().copied().collect();
        if let Some(core) = &self.core {
            let library_ids: Vec<i64> = ids.iter().copied().filter(|id| *id > 0).collect();
            if !library_ids.is_empty() {
                core.like_tracks(&library_ids, liked);
            }
        }
        for track in &mut self.data.tracks {
            if self.selected.contains(&track.id) {
                track.liked = liked;
            }
        }
        self.data_rev += 1;
        self.show_toast(
            format!(
                "已{}喜欢 {} 首",
                if liked { "添加" } else { "取消" },
                ids.len()
            )
            .into(),
        );
    }

    fn toggle_like(&mut self, index: usize) {        if index >= self.data.tracks.len() {
            return;
        }
        let track = &mut self.data.tracks[index];
        track.liked = !track.liked;
        let (id, liked, demo) = (track.id, track.liked, track.is_demo);
        self.data_rev += 1;
        if !demo {
            if let Some(core) = &self.core {
                core.like_track(id, liked);
            }
        }
    }

    fn current_session_snapshot(&self) -> Option<(std::path::PathBuf, PlaySession)> {
        let core = self.core.as_ref()?;
        let track_id = self
            .current_track()
            .filter(|t| !t.is_demo && t.id > 0)
            .map(|t| t.id);
        Some((
            core.app_data().clone(),
            PlaySession {
                track_id,
                pos_ms: self.progress_ms,
                volume: self.volume,
                speed: self.speed,
                shuffle: self.shuffle,
                repeat: if self.repeat_one { 2 } else if self.repeat { 1 } else { 0 },
                was_playing: self.playing,
            },
        ))
    }

    fn save_session(&self) {
        let Some((dir, session)) = self.current_session_snapshot() else {
            return;
        };
        crate::async_persist::submit("play_session", Duration::from_millis(300), move || {
            play_session::save(&dir, &session);
        });
    }

    fn save_session_now(&self) {
        if let Some((dir, session)) = self.current_session_snapshot() {
            crate::async_persist::replace_now("play_session", move || {
                play_session::save(&dir, &session);
            });
        }
    }

    fn push_media_update(&self) {
        if let Some(track) = self.current_track() {
            let _ = self.media_tx.send_blocking(MediaMsg::Update {
                title: track.title.to_string(),
                artist: track.artist.to_string(),
                album: track.album.to_string(),
                duration_ms: track.duration_ms,
                playing: self.playing,
                pos_ms: self.progress_ms,
                cover: None,
            });
        } else if let Some(track) = &self.online_current {
            let cover = if !track.cover.is_empty() && std::path::Path::new(&track.cover).is_file() {
                Some(format!("file:///{}", track.cover.replace('\\', "/").trim_start_matches('/')))
            } else {
                None
            };
            let _ = self.media_tx.send_blocking(MediaMsg::Update {
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                duration_ms: track.duration_ms,
                playing: self.playing,
                pos_ms: self.progress_ms,
                cover,
            });
        }
    }

    fn queue_items(&self) -> std::rc::Rc<Vec<(i64, SharedString, String)>> {
        if let Some((rev, queue, cached)) = self.queue_items_cache.borrow().as_ref() {
            if *rev == self.data_rev && queue.as_slice() == self.queue.as_slice() {
                return cached.clone();
            }
        }
        // Index tracks once instead of a linear scan per queue entry: rebuilding
        // the queue overlay with a large library was O(queue × library) and ran
        // on the UI thread whenever `data_rev` changed.
        let by_id: std::collections::HashMap<i64, usize> = self
            .data
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id, index))
            .collect();
        let items: std::rc::Rc<Vec<(i64, SharedString, String)>> = std::rc::Rc::new(
            self.queue
                .iter()
                .copied()
                .map(|id| {
                    by_id
                        .get(&id)
                        .and_then(|index| self.data.tracks.get(*index))
                        .map(|track| (id, track.title.clone(), track.duration_text()))
                        .unwrap_or((id, SharedString::from("未知曲目"), "--:--".to_string()))
                })
                .collect(),
        );
        *self.queue_items_cache.borrow_mut() =
            Some((self.data_rev, self.queue.clone(), items.clone()));
        items
    }

    fn library_groups(&self) -> std::rc::Rc<Vec<LibraryGroup>> {
        let tab = self.library_tab;
        if tab == LibraryTab::Tracks {
            return std::rc::Rc::new(Vec::new());
        }
        if let Some((rev, cached_tab, cached_query, groups)) =
            self.library_groups_cache.borrow().as_ref()
        {
            if *rev == self.data_rev && *cached_tab == tab && cached_query == &self.query {
                return groups.clone();
            }
        }
        let mut groups = self.compute_library_groups(tab);
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            groups.retain(|group| {
                group.name.to_lowercase().contains(&query)
                    || group.subtitle.to_lowercase().contains(&query)
            });
        }
        let groups = std::rc::Rc::new(groups);
        *self.library_groups_cache.borrow_mut() =
            Some((self.data_rev, tab, self.query.clone(), groups.clone()));
        groups
    }

    fn compute_library_groups(&self, tab: LibraryTab) -> Vec<LibraryGroup> {
        use std::collections::{HashMap, HashSet};

        let unknown = match tab {
            LibraryTab::Albums => "未知专辑",
            _ => "未知艺术家",
        };
        // key -> (display name, first artist, first cover, track count, distinct albums)
        let mut map: HashMap<String, (String, String, Option<String>, usize, HashSet<String>)> =
            HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for track in &self.data.tracks {
            let raw = match tab {
                LibraryTab::Albums => track.album.trim(),
                _ => track.artist.trim(),
            };
            let display = if raw.is_empty() {
                unknown.to_string()
            } else {
                raw.to_string()
            };
            let key = display.to_lowercase();
            let entry = map.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                (display, String::new(), None, 0, HashSet::new())
            });
            if tab == LibraryTab::Albums
                && entry.1.is_empty()
                && !track.artist.trim().is_empty()
            {
                entry.1 = track.artist.trim().to_string();
            }
            if entry.2.is_none() && !track.cover.is_empty() {
                entry.2 = Some(track.cover.clone());
            }
            entry.3 += 1;
            if tab == LibraryTab::Artists && !track.album.trim().is_empty() {
                entry.4.insert(track.album.trim().to_lowercase());
            }
        }
        let kind = match tab {
            LibraryTab::Albums => LibraryGroupKind::Album,
            _ => LibraryGroupKind::Artist,
        };
        let mut groups: Vec<LibraryGroup> = order
            .into_iter()
            .filter_map(|key| {
                let (name, artist, cover, count, albums) = map.remove(&key)?;
                let subtitle = if tab == LibraryTab::Artists {
                    if albums.is_empty() {
                        format!("{count} 首")
                    } else {
                        format!("{} 张专辑 · {} 首", albums.len(), count)
                    }
                } else if artist.is_empty() {
                    format!("{count} 首")
                } else {
                    format!("{artist} · {count} 首")
                };
                Some(LibraryGroup {
                    kind,
                    name,
                    subtitle,
                    cover,
                    count,
                })
            })
            .collect();
        groups.sort_by_cached_key(|group| group.name.to_lowercase());
        groups
    }

    fn invalidate_library_filter(&self) {
        *self.filter_cache.borrow_mut() = None;
    }

    fn switch_library_tab(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        if self.library_tab == tab && self.library_detail.is_none() {
            return;
        }
        self.library_tab = tab;
        self.library_detail = None;
        self.selection_mode = false;
        self.selected.clear();
        self.invalidate_library_filter();
        cx.notify();
    }

    fn open_library_group(
        &mut self,
        kind: LibraryGroupKind,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav = Nav::Library;
        self.library_detail = Some(LibraryDetail { kind, name });
        self.selection_mode = false;
        self.selected.clear();
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_text("", window, cx));
        self.invalidate_library_filter();
        cx.notify();
    }

    fn close_library_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library_detail = None;
        self.selection_mode = false;
        self.selected.clear();
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_text("", window, cx));
        self.invalidate_library_filter();
        cx.notify();
    }

    fn group_track_indices(&self, kind: LibraryGroupKind, name: &str) -> Vec<usize> {
        self.data
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track_in_library_group(track, kind, name))
            .map(|(index, _)| index)
            .collect()
    }

    fn play_library_group(&mut self, kind: LibraryGroupKind, name: &str) {
        let mut indices = self.group_track_indices(kind, name);
        if kind == LibraryGroupKind::Album {
            indices.sort_by(|a, b| {
                let ta = &self.data.tracks[*a];
                let tb = &self.data.tracks[*b];
                let na = if ta.track_no > 0 { ta.track_no } else { i64::MAX };
                let nb = if tb.track_no > 0 { tb.track_no } else { i64::MAX };
                na.cmp(&nb).then_with(|| ta.title.cmp(&tb.title))
            });
        }
        let Some(&first) = indices.first() else {
            self.show_toast("该分组没有可播放曲目".into());
            return;
        };
        self.queue = indices
            .iter()
            .filter_map(|index| self.data.tracks.get(*index).map(|track| track.id))
            .collect();
        self.queue_pos = 0;
        self.rebuild_shuffle_order();
        self.play_index(first);
    }

    fn play_visible_list(&mut self, shuffle: bool) {
        let indices = self.filtered_indices();
        let Some(&first) = indices.first() else {
            self.show_toast("当前列表没有可播放曲目".into());
            return;
        };
        self.shuffle = shuffle;
        self.queue = indices
            .iter()
            .filter_map(|index| self.data.tracks.get(*index).map(|track| track.id))
            .collect();
        self.queue_pos = 0;
        self.rebuild_shuffle_order();
        self.play_index(first);
    }

    fn filtered_indices(&self) -> std::rc::Rc<Vec<usize>> {
        // Compare fields in place: called on every render, so avoid cloning
        // `self.query` just to build a cache key.
        if let Some((cached_nav, cached_query, cached_sort, cached_rev, cached)) =
            self.filter_cache.borrow().as_ref()
        {
            if *cached_nav == self.nav
                && cached_query == &self.query
                && *cached_sort == self.sort
                && *cached_rev == self.data_rev
            {
                return cached.clone();
            }
        }
        let computed = std::rc::Rc::new(self.compute_filtered_indices());
        *self.filter_cache.borrow_mut() = Some((
            self.nav,
            self.query.clone(),
            self.sort,
            self.data_rev,
            computed.clone(),
        ));
        computed
    }

    fn compute_filtered_indices(&self) -> Vec<usize> {
        enum PlaylistMatch<'a> {
            Slice(&'a [i64]),
            Set(std::collections::HashSet<i64>),
        }
        impl PlaylistMatch<'_> {
            fn contains(&self, id: i64) -> bool {
                match self {
                    Self::Slice(ids) => ids.contains(&id),
                    Self::Set(set) => set.contains(&id),
                }
            }
        }

        let q = self.query.trim().to_lowercase();
        let detail = if self.nav == Nav::Library {
            self.library_detail.as_ref()
        } else {
            None
        };
        let playlist_match = match self.nav {
            Nav::Playlist(id) => self
                .data
                .playlists
                .iter()
                .find(|p| p.id == id)
                .map(|p| {
                    if p.track_ids.len() > 128 {
                        PlaylistMatch::Set(p.track_ids.iter().copied().collect())
                    } else {
                        PlaylistMatch::Slice(p.track_ids.as_slice())
                    }
                }),
            _ => None,
        };
        let mut indices: Vec<usize> = self
            .data
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let nav_ok = match self.nav {
                    Nav::Library
                    | Nav::NowPlaying
                    | Nav::Online
                    | Nav::Sources
                    | Nav::Downloads
                    | Nav::Settings => !t.missing,
                    Nav::Favorites => t.liked,
                    Nav::Recent => t.last_played > 0,
                    Nav::Playlist(_) => playlist_match
                        .as_ref()
                        .map(|m| m.contains(t.id))
                        .unwrap_or(true),
                };
                let detail_ok = match detail {
                    Some(detail) => track_in_library_group(t, detail.kind, &detail.name),
                    None => true,
                };
                nav_ok
                    && detail_ok
                    && (q.is_empty()
                        || t.title.to_lowercase().contains(&q)
                        || t.artist.to_lowercase().contains(&q)
                        || t.album.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        if self.nav == Nav::Recent && self.sort == SortMode::Default {
            indices.sort_by(|a, b| {
                self.data.tracks[*b]
                    .last_played
                    .cmp(&self.data.tracks[*a].last_played)
            });
        }
        if self.sort == SortMode::Default {
            if let Some(detail) = detail {
                match detail.kind {
                    LibraryGroupKind::Album => {
                        // Album detail should follow the on-disc track order.
                        indices.sort_by(|a, b| {
                            let ta = &self.data.tracks[*a];
                            let tb = &self.data.tracks[*b];
                            let na = if ta.track_no > 0 { ta.track_no } else { i64::MAX };
                            let nb = if tb.track_no > 0 { tb.track_no } else { i64::MAX };
                            na.cmp(&nb).then_with(|| ta.title.cmp(&tb.title))
                        });
                    }
                    LibraryGroupKind::Artist => {
                        // Artist detail groups tracks by album, then track order.
                        indices.sort_by(|a, b| {
                            let ta = &self.data.tracks[*a];
                            let tb = &self.data.tracks[*b];
                            ta.album
                                .cmp(&tb.album)
                                .then_with(|| {
                                    let na = if ta.track_no > 0 {
                                        ta.track_no
                                    } else {
                                        i64::MAX
                                    };
                                    let nb = if tb.track_no > 0 {
                                        tb.track_no
                                    } else {
                                        i64::MAX
                                    };
                                    na.cmp(&nb)
                                })
                                .then_with(|| ta.title.cmp(&tb.title))
                        });
                    }
                }
            }
        }
        match self.sort {
            SortMode::Default => {}
            SortMode::Title => indices
                .sort_by_cached_key(|i| self.data.tracks[*i].title.to_lowercase()),
            SortMode::Artist => indices
                .sort_by_cached_key(|i| self.data.tracks[*i].artist.to_lowercase()),
            SortMode::Duration => indices.sort_by_key(|i| self.data.tracks[*i].duration_ms),
        }
        indices
    }

    fn on_play_pause(&mut self, _: &PlayPause, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play();
        cx.notify();
    }
    fn on_next(&mut self, _: &NextTrack, _window: &mut Window, cx: &mut Context<Self>) {
        self.next_track(false);
        cx.notify();
    }
    fn on_prev(&mut self, _: &PrevTrack, _window: &mut Window, cx: &mut Context<Self>) {
        self.prev_track();
        cx.notify();
    }
    fn on_volume_up(&mut self, _: &VolumeUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.change_volume(self.volume + 0.05);
        cx.notify();
    }
    fn on_volume_down(&mut self, _: &VolumeDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.change_volume(self.volume - 0.05);
        cx.notify();
    }
    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }
    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.nav, Nav::Library | Nav::Favorites | Nav::Recent | Nav::Playlist(_)) {
            self.nav = Nav::Library;
        }
        self.search.read(cx).handle().focus(window, cx);
        cx.notify();
    }
    fn on_open_quick_search(&mut self, _: &OpenQuickSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.skin_picker_open = false;
        self.quick_search_open = true;
        self.quick_search.read(cx).handle().focus(window, cx);
        cx.notify();
    }
    fn on_settings(&mut self, _: &OpenSettings, _window: &mut Window, cx: &mut Context<Self>) {
        self.library_detail = None;
        self.invalidate_library_filter();
        self.nav = Nav::Settings;
        if let Some(core) = &self.core {
            core.cache_stats();
            core.load_settings();
        }
        cx.notify();
    }
    fn on_toggle_theme(&mut self, _: &ToggleTheme, _window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.theme.toggle();
        self.theme.save();
        self.show_toast("主题已切换".into());
        cx.notify();
    }
    fn on_close_overlay(&mut self, _: &CloseOverlay, window: &mut Window, cx: &mut Context<Self>) {
        self.import_modal = false;
        self.tag_modal = None;
        self.delete_confirm = None;
        self.queue_open = false;
        self.context_menu = None;
        self.sleep_menu_open = false;
        self.vol_popover_open = false;
        self.skin_picker_open = false;
        self.quick_search_open = false;
        self.new_playlist_open = false;
        self.playlist_menu = None;
        self.rename_playlist_id = None;
        self.lyric_match_open = false;
        self.library_tools_open = false;
        self.hotkey_capture = None;
        self.dragging_progress = false;
        self.pending_seek_commit = false;
        self.dragging_volume = false;
        self.clear_online_qr();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
    fn on_quit(&mut self, _: &QuitApp, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_session_now();
        crate::async_persist::flush_all_now();
        self.clear_online_qr();
        cx.quit();
    }

    fn spectrum_at(&self, index: usize) -> f32 {
        let len = self.spectrum.len();
        if len == 0 {
            return 0.0;
        }
        self.spectrum[(index * 3) % len].clamp(0.0, 1.0)
    }

    fn spectrum_energy(&self) -> f32 {
        if self.spectrum.is_empty() {
            return 0.0;
        }
        let sum: f32 = self.spectrum.iter().take(24).sum();
        (sum / self.spectrum.len().min(24) as f32).clamp(0.0, 1.0)
    }

    /// Release GPUI decoded textures evicted from `TextureCache` this frame.
    /// Evicting an `Arc<Image>` alone does NOT clear `App.loading_assets`, which
    /// would otherwise retain every decoded wallpaper for the process lifetime.
    fn release_evicted_textures(&mut self, cx: &mut Context<Self>) {
        let active_ids = [
            self.active_bg.as_ref().map(|(_, img)| img.id),
            self.custom_bg_img.as_ref().map(|(_, img)| img.id),
        ];
        for image in self.textures.take_evicted() {
            if !active_ids.contains(&Some(image.id)) {
                image.remove_asset(cx);
            }
        }
    }

    fn render_background_art(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.release_evicted_textures(cx);
        let Some((key, image, opacity)) = self.background_image() else {
            if let Some((_, old_image)) = self.active_bg.take() {
                ImageSource::Image(old_image).remove_asset(cx);
            }
            return div().into_any_element();
        };
        if let Some((old_key, old_image)) = self.active_bg.as_ref() {
            if old_key != &key {
                ImageSource::Image(old_image.clone()).remove_asset(cx);
            }
        }
        self.active_bg = Some((key, image.clone()));
        let t = self.theme;
        div()
            .absolute()
            .size_full()
            .child(
                div()
                    .size_full()
                    .opacity(opacity)
                    .child(img(ImageSource::Image(image)).size_full().object_fit(ObjectFit::Cover)),
            )
            .child(div().size_full().bg(t.skin_scrim()).opacity(0.32))
            .into_any_element()
    }

    /// Audio-reactive + style signature layer. `spectrum` is refreshed by the
    /// `fx://spectrum` snapshot at ~30fps, so this only reads cached floats.
    fn render_visual_fx(&self) -> AnyElement {
        if !self.fx_enabled {
            return div().into_any_element();
        }
        let t = self.theme;
        let energy = self.spectrum_energy();
        let skin = self.theme.skin;
        let active_style_fx = skin.is_none() && self.custom_skin.is_none();

        if active_style_fx {
            if t.is_liquid() {
                let glow = px(220.0 + energy * 140.0);
                return div()
                    .absolute()
                    .size_full()
                    .child(
                        div()
                            .absolute()
                            .top(px(-80.0))
                            .right(px(-60.0))
                            .size(glow)
                            .rounded_full()
                            .bg(rgba(0x22d3ee2e))
                            .opacity(0.55 + energy * 0.35),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(40.0))
                            .left(px(160.0))
                            .size(px(260.0 + energy * 90.0))
                            .rounded_full()
                            .bg(rgba(0x818cf81f))
                            .opacity(0.45 + energy * 0.3),
                    )
                    .into_any_element();
            }
            if t.is_skeuo() {
                let mut bars: Vec<AnyElement> = Vec::new();
                for i in 0..12 {
                    let value = self.spectrum_at(i);
                    bars.push(
                        div()
                            .w(px(6.0))
                            .h(px(6.0 + value * 34.0))
                            .rounded(px(2.0))
                            .bg(t.accent)
                            .into_any_element(),
                    );
                }
                return div()
                    .absolute()
                    .right(px(28.0))
                    .bottom(px(112.0))
                    .flex()
                    .items_end()
                    .gap(px(3.0))
                    .opacity(0.22)
                    .children(bars)
                    .into_any_element();
            }
            return div().into_any_element();
        }

        let count = if skin == Some(Skin::Vinyl) { 36 } else { 24 };
        let mut bars: Vec<AnyElement> = Vec::new();
        for i in 0..count {
            let value = self.spectrum_at(i);
            bars.push(
                div()
                    .w(if skin == Some(Skin::Vinyl) { px(8.0) } else { px(3.0) })
                    .h(px(6.0 + value * if skin == Some(Skin::Vinyl) { 96.0 } else { 42.0 }))
                    .rounded_full()
                    .bg(if skin == Some(Skin::Vinyl) {
                        rgba(0xffb066cc)
                    } else {
                        t.accent
                    })
                    .into_any_element(),
            );
        }
        let reactive = skin.map(Skin::supports_fx).unwrap_or(self.custom_skin.is_some());
        div()
            .absolute()
            .right(px(28.0))
            .bottom(px(110.0))
            .flex()
            .items_end()
            .gap(px(if skin == Some(Skin::Vinyl) { 4.0 } else { 3.0 }))
            .opacity(if reactive { 0.34 } else { 0.16 + energy * 0.18 })
            .children(bars)
            .into_any_element()
    }

    fn brand_logo(&self, px_size: f32) -> AnyElement {
        let image = self.cached_image("brand:logo", ImageFormat::Png, assets::brand_logo_png());
        div()
            .size(px(px_size))
            .flex_shrink_0()
            .child(img(ImageSource::Image(image)).size(px(px_size)))
            .into_any_element()
    }

    /// Original `Titlebar.tsx` (standard): absolute top-right 3 × 44×36 buttons,
    /// no logo / title text / bottom border.
    fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let maximized = window.is_maximized() || self.geometry.maximized;
        div()
            .absolute()
            .top_0()
            .right_0()
            .h(px(36.0))
            .flex()
            .items_center()
            .child(
                div()
                    .id("tb-min")
                    .w(px(44.0))
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(t.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.shade_strong()).text_color(t.text))
                    .on_click(|_, window, _| window.minimize_window())
                    .child(icon_svg("minus", 14.0, t.text_secondary)),
            )
            .child(
                div()
                    .id("tb-max")
                    .w(px(44.0))
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(t.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.shade_strong()).text_color(t.text))
                    .on_click(|_, window, _| {
                        #[cfg(windows)]
                        rgmusic_platform::win::toggle_maximize(window_hwnd(window));
                        #[cfg(not(windows))]
                        window.zoom_window();
                    })
                    .child(icon_svg(if maximized { "copy" } else { "square" }, 11.0, t.text_secondary)),
            )
            .child(
                div()
                    .id("tb-close")
                    .w(px(44.0))
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(t.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xc73e2eff)).text_color(rgba(0xffffffff)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.on_window_close_requested(window, cx) {
                            cx.quit();
                        } else {
                            cx.notify();
                        }
                    }))
                    .child(icon_svg("x", 15.0, t.text_secondary)),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn nav_item(
        &self,
        id: &'static str,
        label: &str,
        icon_name: &'static str,
        nav: Nav,
        online_src: Option<OnlineSource>,
        count: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let t = self.theme;
        let active = match online_src {
            Some(src) => self.nav == Nav::Online && self.online_source == src,
            None => self.nav == nav,
        };
        let expanded = self.sidebar_open;
        let icon_color = if active { t.accent } else { t.text_secondary };
        if expanded {
            let row = div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .gap(px(14.0))
                .h(px(44.0))
                .pl(px(16.0))
                .pr(px(12.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(rgba(0x00000000))
                .text_size(px(13.5))
                .when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                .bg(if active { t.accent_weak() } else { rgba(0x00000000) })
                .text_color(if active { t.text } else { t.text_secondary })
                .cursor_pointer()
                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match online_src {
                        Some(src) => {
                            this.nav = Nav::Online;
                            this.select_online_source(src);
                        }
                        None => {
                            this.library_detail = None;
                            this.invalidate_library_filter();
                            this.nav = nav;
                        }
                    }
                    this.context_menu = None;
                    cx.notify();
                }));
            let mut row = row
                .when(active, |s| {
                    s.child(
                        div()
                            .absolute()
                            .left(px(3.0))
                            .top(px(12.0))
                            .w(px(3.0))
                            .h(px(20.0))
                            .rounded_full()
                            .bg(t.accent),
                    )
                })
                .child(
                    div()
                        .w(px(17.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(icon_color)
                        .child(icon_svg(icon_name, 17.0, icon_color)),
                )
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label.to_string()));
            if let Some(count) = count {
                row = row.child(
                    div()
                        .ml_auto()
                        .text_size(px(11.5))
                        .text_color(t.text_muted)
                        .child(format!("{count}")),
                );
            }
            row
        } else {
            div()
                .id(id)
                .relative()
                .mx_auto()
                .w(px(40.0))
                .h(px(40.0))
                .rounded(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if active { t.accent_weak() } else { rgba(0x00000000) })
                .text_color(if active { t.accent } else { t.text_secondary })
                .cursor_pointer()
                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match online_src {
                        Some(src) => {
                            this.nav = Nav::Online;
                            this.select_online_source(src);
                        }
                        None => {
                            this.library_detail = None;
                            this.invalidate_library_filter();
                            this.nav = nav;
                        }
                    }
                    this.context_menu = None;
                    cx.notify();
                }))
                .child(icon_svg(icon_name, 17.0, icon_color))
        }
    }

    fn open_quick_search_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_search_open = true;
        self.skin_picker_open = false;
        self.vol_popover_open = false;
        self.sleep_menu_open = false;
        self.queue_open = false;
        self.quick_search.read(cx).handle().focus(window, cx);
        cx.notify();
    }

    fn submit_quick_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.quick_search_query.trim().to_lowercase();
        let found = self.data.tracks.iter().position(|track| {
            !track.missing
                && (q.is_empty()
                    || track.title.to_lowercase().contains(&q)
                    || track.artist.to_lowercase().contains(&q)
                    || track.album.to_lowercase().contains(&q))
        });
        if let Some(index) = found {
            self.play_index(index);
            self.quick_search_open = false;
            self.focus_handle.focus(window, cx);
        } else if !q.is_empty() {
            let query = self.quick_search_query.trim().to_string();
            self.quick_search_open = false;
            self.nav = Nav::Online;
            self.online_section = OnlineSection::Search;
            self.online_query = query.clone();
            self.online_search.update(cx, |input, cx| {
                input.set_text(&query, window, cx);
            });
            self.run_online_search();
            self.online_search.read(cx).handle().focus(window, cx);
        } else {
            self.quick_search.read(cx).handle().focus(window, cx);
        }
        cx.notify();
    }

    fn open_settings_page(&mut self, cx: &mut Context<Self>) {
        self.nav = Nav::Settings;
        if let Some(core) = &self.core {
            core.cache_stats();
            core.load_settings();
        }
        cx.notify();
    }

    fn render_sidebar(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let expanded = self.sidebar_open;
        let logo = self.brand_logo(if expanded { 42.0 } else { 34.0 });

        let brand: AnyElement = if expanded {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(10.0))
                .pt(px(8.0))
                .pb(px(24.0))
                .child(logo)
                .child(with_window_drag(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child("RustMusic"),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(t.text_muted)
                                .child("HI-FI PLAYER"),
                        ),
                ))
                .child(
                    div()
                        .id("nav-collapse")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = false;
                            cx.notify();
                        }))
                        .child(icon_svg("panel-left-close", 14.0, t.text_muted)),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .pt(px(4.0))
                .pb(px(16.0))
                .child(logo)
                .child(
                    div()
                        .id("nav-expand")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = true;
                            cx.notify();
                        }))
                        .child(icon_svg("panel-left-open", 15.0, t.text_muted)),
                )
                .into_any_element()
        };

        let quick_search_btn: AnyElement = if expanded {
            div()
                .id("nav-quick-search")
                .w_full()
                .h(px(36.0))
                .mb(px(12.0))
                .px(px(12.0))
                .rounded(px(12.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .bg(t.shade())
                .border_1()
                .border_color(t.border)
                .text_size(px(12.0))
                .text_color(t.text_muted)
                .cursor_pointer()
                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_quick_search_modal(window, cx);
                }))
                .child(icon_svg("search", 14.0, t.accent))
                .child(div().flex_1().min_w(px(0.0)).truncate().child("全库 / 在线快搜…"))
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(t.shade_strong())
                        .text_size(px(10.0))
                        .text_color(t.text_muted)
                        .child("Ctrl+K"),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .justify_center()
                .mb(px(10.0))
                .child(
                    div()
                        .id("nav-quick-search")
                        .size(px(36.0))
                        .rounded(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.accent)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_quick_search_modal(window, cx);
                        }))
                        .child(icon_svg("search", 15.0, t.accent)),
                )
                .into_any_element()
        };

        // Original NAV order: 资料库 / 我喜欢 / 最近播放 / 网易云 / QQ音乐 / 酷狗 / 在线音源.
        let liked_count = self.data.tracks.iter().filter(|tr| tr.liked).count()
            + self.online_liked.len();
        let primary_navs = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.nav_item("nav-lib", "资料库", "library", Nav::Library, None, None, cx))
            .child(self.nav_item("nav-fav", "我喜欢", "heart", Nav::Favorites, None, Some(liked_count), cx))
            .child(self.nav_item("nav-recent", "最近播放", "clock-3", Nav::Recent, None, None, cx))
            .child(self.nav_item("nav-netease", "网易云", "cloud", Nav::Online, Some(OnlineSource::Netease), None, cx))
            .child(self.nav_item("nav-qq", "QQ音乐", "disc-album", Nav::Online, Some(OnlineSource::Qq), None, cx))
            .child(self.nav_item("nav-kugou", "酷狗", "music-2", Nav::Online, Some(OnlineSource::Kugou), None, cx))
            .child(self.nav_item("nav-sources", "在线音源", "radio", Nav::Sources, None, None, cx));

        let mut sidebar = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(if expanded { px(236.0) } else { px(68.0) })
            .h_full()
            .bg(if t.is_standard() { rgba(0x00000000) } else { t.bg_sidebar })
            .px(if expanded { px(16.0) } else { px(8.0) })
            .pt(px(12.0))
            .child(brand)
            .child(quick_search_btn)
            .child(primary_navs);

        if expanded {
            let mut pl_rows: Vec<Stateful<gpui::Div>> = Vec::new();
            for p in &self.data.playlists {
                let id = p.id;
                let label = p.name.to_string();
                let nav = Nav::Playlist(id);
                let active = self.nav == nav;
                pl_rows.push(
                    div()
                        .id(SharedString::from(format!("pl-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .h(px(40.0))
                        .pl(px(12.0))
                        .pr(px(12.0))
                        .rounded(px(12.0))
                        .flex_shrink_0()
                        .bg(if active { t.shade_strong() } else { rgba(0x00000000) })
                        .text_color(if active { t.text } else { t.text_secondary })
                        .text_size(px(13.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav = nav;
                            this.context_menu = None;
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_playlist_menu(
                                id,
                                ev.position.x.as_f32(),
                                ev.position.y.as_f32(),
                                cx,
                            );
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .text_color(if active { t.accent } else { t.text_muted })
                                .child(icon_svg("list-music", 15.0, if active { t.accent } else { t.text_muted })),
                        )
                        .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(t.text_muted)
                                .child(format!("{}", p.count)),
                        ),
                );
            }
            sidebar = sidebar
                .child(
                    div()
                        .mt(px(28.0))
                        .mb(px(8.0))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_muted)
                                .child("播放列表"),
                        )
                        .child(
                            div()
                                .id("nav-import-m3u")
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(8.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.0))
                                .text_color(t.text_muted)
                                .cursor_pointer()
                                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_playlist_m3u(cx);
                                }))
                                .child("M3U"),
                        )
                        .child(
                            div()
                                .id("nav-new-playlist")
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(8.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(t.text_muted)
                                .cursor_pointer()
                                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.new_playlist_open = true;
                                    this.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
                                    this.playlist_input.read(cx).handle().focus(window, cx);
                                    cx.notify();
                                }))
                                .child(icon_svg("plus", 15.0, t.text_muted)),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-playlists")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .gap(px(2.0))
                        .children(pl_rows),
                );
        } else {
            sidebar = sidebar
                .child(
                    div()
                        .my(px(12.0))
                        .h(px(1.0))
                        .w_full()
                        .bg(t.border),
                )
                .child(
                    div()
                        .id("nav-new-playlist")
                        .mx_auto()
                        .w(px(40.0))
                        .h(px(40.0))
                        .rounded(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_playlist_open = true;
                            this.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
                            this.playlist_input.read(cx).handle().focus(window, cx);
                            cx.notify();
                        }))
                        .child(icon_svg("plus", 15.0, t.text_muted)),
                )
                .child(div().flex_1());
        }

        // Bottom pinned actions: 设置 + 皮肤 (no top border, original structure).
        let settings_active = self.nav == Nav::Settings;
        let bottom = if expanded {
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pb(px(10.0))
                .when(self.scan.map(|s| s.active).unwrap_or(false), |s| {
                    let scan = self.scan.unwrap();
                    s.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(12.0))
                            .text_size(px(12.0))
                            .text_color(t.accent)
                            .child(icon_svg("loader", 13.0, t.accent))
                            .child(format!("扫描中 {}/{}", scan.done, scan.total)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("nav-settings")
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(44.0))
                                .px(px(14.0))
                                .rounded(px(12.0))
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .bg(if settings_active { t.shade_strong() } else { rgba(0x00000000) })
                                .text_color(if settings_active { t.text } else { t.text_secondary })
                                .text_size(px(13.5))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_settings_page(cx);
                                }))
                                .child(icon_svg("settings", 17.0, if settings_active { t.text } else { t.text_secondary }))
                                .child("设置"),
                        )
                        .child(
                            div()
                                .id("nav-skin")
                                .h(px(44.0))
                                .px(px(14.0))
                                .rounded(px(12.0))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.0))
                                .bg(if self.skin_picker_open { t.shade_strong() } else { rgba(0x00000000) })
                                .text_color(if self.skin_picker_open { t.text } else { t.text_secondary })
                                .text_size(px(13.5))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.skin_picker_open = !this.skin_picker_open;
                                    this.vol_popover_open = false;
                                    this.sleep_menu_open = false;
                                    this.queue_open = false;
                                    cx.notify();
                                }))
                                .child(icon_svg("palette", 17.0, if self.skin_picker_open { t.text } else { t.text_secondary }))
                                .child("皮肤"),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .pb(px(10.0))
                .child(
                    div()
                        .id("nav-settings")
                        .size(px(40.0))
                        .rounded(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if settings_active { t.shade_strong() } else { rgba(0x00000000) })
                        .text_color(if settings_active { t.text } else { t.text_secondary })
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings_page(cx);
                        }))
                        .child(icon_svg("settings", 17.0, if settings_active { t.text } else { t.text_secondary })),
                )
                .child(
                    div()
                        .id("nav-library-manage")
                        .size(px(40.0))
                        .rounded(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if self.library_tools_open { t.shade_strong() } else { rgba(0x00000000) })
                        .text_color(t.text_secondary)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.library_tools_open = true;
                            cx.notify();
                        }))
                        .child(icon_svg("folder-open", 17.0, t.text_secondary)),
                )
                .child(
                    div()
                        .id("nav-skin")
                        .size(px(40.0))
                        .rounded(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if self.skin_picker_open { t.shade_strong() } else { rgba(0x00000000) })
                        .text_color(if self.skin_picker_open { t.text } else { t.text_secondary })
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.skin_picker_open = !this.skin_picker_open;
                            cx.notify();
                        }))
                        .child(icon_svg("palette", 17.0, if self.skin_picker_open { t.text } else { t.text_secondary })),
                )
                .into_any_element()
        };

        sidebar.child(bottom).into_any_element()
    }

    fn library_tab_chip(
        &self,
        id: &'static str,
        label: &'static str,
        tab: LibraryTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let selected = self.library_tab == tab && self.library_detail.is_none();
        div()
            .id(id)
            .h(px(30.0))
            .px(px(14.0))
            .rounded_full()
            .flex()
            .items_center()
            .bg(if selected { t.accent_weak() } else { t.shade() })
            .border_1()
            .border_color(if selected { t.accent_soft } else { t.border })
            .text_size(px(12.0))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if selected { t.accent_strong() } else { t.text_secondary })
            .cursor_pointer()
            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.switch_library_tab(tab, cx);
            }))
            .child(label)
            .into_any_element()
    }

    fn render_library_search_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .h(px(32.0))
            .w(px(230.0))
            .min_w(px(150.0))
            .rounded_full()
            .bg(t.shade())
            .border_1()
            .border_color(t.border)
            .pl(px(10.0))
            .pr(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon_svg("search", 13.0, t.text_muted))
            .child(div().flex_1().min_w(px(0.0)).child(self.search.clone()))
            .when(!self.query.is_empty(), |s| {
                s.child(
                    div()
                        .id("lib-search-clear")
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|h| h.bg(t.shade_strong()).text_color(t.text))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search.update(cx, |input, cx| {
                                input.set_text("", window, cx);
                            });
                            cx.notify();
                        }))
                        .child(icon_svg("x", 12.0, t.text_muted)),
                )
            })
            .into_any_element()
    }

    fn render_library_detail_header(
        &self,
        detail: &LibraryDetail,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let filtered = self.filtered_indices();
        let count = filtered.len();
        let total_ms: u64 = filtered
            .iter()
            .map(|index| self.data.tracks[*index].duration_ms)
            .sum();
        let minutes = total_ms / 60_000;
        let subtitle = if minutes >= 1 {
            format!("{count} 首  ·  共 {minutes} 分钟")
        } else {
            format!("{count} 首")
        };
        let (icon, label) = match detail.kind {
            LibraryGroupKind::Album => ("disc-3", "专辑"),
            LibraryGroupKind::Artist => ("users", "艺术家"),
        };
        let t_name = detail.name.clone();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(with_window_drag(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child(icon_svg(icon, 12.0, t.accent))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .text_size(px(28.0))
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .text_color(t.text)
                                            .child(t_name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(t.text_secondary)
                                            .child(subtitle),
                                    ),
                            ),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                ui::button("lib-detail-back", "返回资料库", t, ui::ButtonKind::Ghost)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_library_detail(window, cx);
                                    })),
                            )
                            .child(
                                ui::button("lib-detail-play", "播放全部", t, ui::ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_visible_list(false);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("lib-detail-shuffle", "随机播放", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_visible_list(true);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_library_header(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(detail) = &self.library_detail {
            return self.render_library_detail_header(detail, cx);
        }
        let t = self.theme;
        let filtered = self.filtered_indices();
        let count = filtered.len();
        let first_index = filtered.first().copied();
        let total_ms: u64 = filtered.iter().map(|i| self.data.tracks[*i].duration_ms).sum();
        let minutes = total_ms / 60_000;
        let (eyebrow_icon, eyebrow_label, title) = match self.nav {
            Nav::Favorites => ("heart", "收藏的心动之歌".to_string(), "我喜欢".to_string()),
            Nav::Recent => ("clock-3", "刚刚听过的旋律".to_string(), "最近播放".to_string()),
            Nav::Playlist(id) => (
                "list-music",
                "播放列表".to_string(),
                self.data
                    .playlists
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.name.to_string())
                    .unwrap_or_else(|| "播放列表".to_string()),
            ),
            _ => ("library", "你的全部音乐".to_string(), "资料库".to_string()),
        };
        let library_tab = if self.nav == Nav::Library {
            self.library_tab
        } else {
            LibraryTab::Tracks
        };
        let subtitle = match library_tab {
            LibraryTab::Albums => {
                let groups = self.library_groups();
                format!("{} 张专辑 · {count} 首", groups.len())
            }
            LibraryTab::Artists => {
                let groups = self.library_groups();
                format!("{} 位艺术家 · {count} 首", groups.len())
            }
            LibraryTab::Tracks => {
                if minutes >= 1 {
                    format!("{count} 首  ·  共 {minutes} 分钟")
                } else {
                    format!("{count} 首")
                }
            }
        };
        let scan = self.scan;
        let selection_mode = self.selection_mode;
        let selected_count = self.selected.len();

        div()
            .flex()
            .flex_col()
            .child(
                // Row 1: eyebrow + 28px EXTRA_BOLD title on left, 导入 on right.
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(with_window_drag(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child(icon_svg(eyebrow_icon, 12.0, t.accent))
                                    .child(eyebrow_label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .text_size(px(28.0))
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .text_color(t.text)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(t.text_secondary)
                                            .child(subtitle),
                                    ),
                            ),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("lib-manage")
                                    .h(px(32.0))
                                    .px(px(13.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(if self.library_tools_open { t.shade_strong() } else { t.shade() })
                                    .border_1()
                                    .border_color(t.border)
                                    .text_color(t.text_secondary)
                                    .text_size(px(12.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.library_tools_open = true;
                                        cx.notify();
                                    }))
                                    .child("曲库管理"),
                            )
                            .child(
                                div()
                                    .id("lib-import")
                                    .h(px(32.0))
                                    .px(px(13.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(t.shade())
                                    .border_1()
                                    .border_color(t.border)
                                    .text_color(t.text_secondary)
                                    .text_size(px(12.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_modal = true;
                                        cx.notify();
                                    }))
                                    .child(icon_svg("folder-open", 13.0, t.text_secondary))
                                    .child("导入"),
                            ),
                    ),
            )
            .when(scan.is_some(), move |this| {
                let scan = scan.unwrap();
                let pct = if scan.total == 0 {
                    0.0
                } else {
                    (scan.done as f32 / scan.total as f32).clamp(0.0, 1.0)
                };
                this.child(
                    div()
                        .mt(px(10.0))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .bg(t.shade())
                        .text_size(px(12.0))
                        .text_color(t.accent)
                        .child(if scan.active {
                            format!("正在扫描 {}/{}", scan.done, scan.total)
                        } else {
                            format!("扫描完成 · {} 首", scan.total)
                        })
                        .child(
                            div()
                                .flex_1()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(t.shade_strong())
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(pct))
                                        .rounded_full()
                                        .bg(t.accent),
                                ),
                        ),
                )
            })
            .when(selection_mode, |this| {
                this.child(
                    div()
                        .mt(px(10.0))
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .bg(t.shade())
                        .text_size(px(12.0))
                        .text_color(t.text_secondary)
                        .child(format!("已选 {selected_count} 首"))
                        .child(
                            ui::button("sel-all", "全选", t, ui::ButtonKind::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ids: Vec<i64> = this
                                        .filtered_indices()
                                        .iter()
                                        .filter_map(|i| this.data.tracks.get(*i).map(|t| t.id))
                                        .collect();
                                    this.selected = ids.into_iter().collect();
                                    cx.notify();
                                })),
                        )
                        .child(
                            ui::button("sel-like", "喜欢", t, ui::ButtonKind::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.batch_like(true);
                                    cx.notify();
                                })),
                        )
                        .child(
                            ui::button("sel-unlike", "取消喜欢", t, ui::ButtonKind::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.batch_like(false);
                                    cx.notify();
                                })),
                        )
                        .child(
                            ui::button("sel-delete", "删除", t, ui::ButtonKind::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.selected.is_empty() {
                                        this.delete_confirm = Some(this.selected.iter().copied().collect());
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            ui::button("sel-clear", "清空", t, ui::ButtonKind::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                // Row 2 (original control row): 播放全部 / 随机 / 批量管理 | 排序 chips ... search box.
                div()
                    .mt(px(14.0))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("lib-play")
                            .h(px(32.0))
                            .px(px(14.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .bg(linear_gradient(
                                135.0,
                                linear_color_stop(t.accent_strong(), 0.0),
                                linear_color_stop(t.accent, 1.0),
                            ))
                            .text_color(t.accent_text)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.92))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.library_tab != LibraryTab::Tracks {
                                    this.play_visible_list(false);
                                } else if let Some(index) = first_index {
                                    this.play_index(index);
                                } else {
                                    this.show_toast("当前列表没有可播放曲目".into());
                                }
                                cx.notify();
                            }))
                            .child(icon_svg("play-fill", 13.0, t.accent_text))
                            .child("播放全部"),
                    )
                    .child(
                        div()
                            .id("lib-shuffle")
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .bg(t.shade())
                            .border_1()
                            .border_color(t.border)
                            .text_color(t.text)
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(t.shade_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_shuffle(cx);
                            }))
                            .child(icon_svg("shuffle", 13.0, t.text))
                            .child("随机"),
                    )
                    .when(self.nav != Nav::Library || library_tab == LibraryTab::Tracks, |s| {
                        s.child(
                            div()
                                .id("lib-select")
                                .h(px(32.0))
                                .px(px(12.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .bg(if selection_mode { t.accent_weak() } else { t.shade() })
                                .border_1()
                                .border_color(t.border)
                                .text_color(if selection_mode { t.accent_strong() } else { t.text_secondary })
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selection_mode = !this.selection_mode;
                                    if !this.selection_mode {
                                        this.selected.clear();
                                    }
                                    cx.notify();
                                }))
                                .child(icon_svg("list-checks", 13.0, if selection_mode { t.accent_strong() } else { t.text_secondary }))
                                .child(if selection_mode { "完成" } else { "批量管理" }),
                        )
                    })
                    .when(self.nav == Nav::Library, |this| {
                        this.child(self.library_tab_chip(
                            "lib-tab-tracks",
                            "歌曲",
                            LibraryTab::Tracks,
                            cx,
                        ))
                        .child(self.library_tab_chip(
                            "lib-tab-albums",
                            "专辑",
                            LibraryTab::Albums,
                            cx,
                        ))
                        .child(self.library_tab_chip(
                            "lib-tab-artists",
                            "艺术家",
                            LibraryTab::Artists,
                            cx,
                        ))
                    })
                    .when(self.nav != Nav::Library || library_tab == LibraryTab::Tracks, |s| {
                        s.child(div().w(px(1.0)).h(px(14.0)).mx(px(4.0)).bg(t.border))
                            .child(
                                div()
                                    .mr(px(2.0))
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child("排序"),
                            )
                            .children(
                                [
                                    (SortMode::Default, "默认", "lib-sort-def"),
                                    (SortMode::Title, "标题", "lib-sort-title"),
                                    (SortMode::Artist, "歌手", "lib-sort-artist"),
                                    (SortMode::Duration, "时长", "lib-sort-dur"),
                                ]
                                .into_iter()
                                .map(|(mode, label, id)| {
                                    let selected = self.sort == mode;
                                    div()
                                        .id(id)
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded_full()
                                        .text_size(px(11.5))
                                        .bg(if selected {
                                            t.accent_weak()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .text_color(if selected {
                                            t.accent_strong()
                                        } else {
                                            t.text_secondary
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.shade_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sort = mode;
                                            cx.notify();
                                        }))
                                        .child(label)
                                }),
                            )
                    })
                    .child(div().flex_1())
                    .child(self.render_library_search_box(cx)),
            )
            .into_any_element()
    }

    fn render_table_header(&self) -> AnyElement {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(40.0))
            .px(px(24.0))
            .flex_shrink_0()
            .border_b_1()
            .border_color(t.border)
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_muted)
            .child(div().w(px(40.0)).child("#"))
            .child(div().flex_1().min_w(px(0.0)).child("歌曲"))
            .child(div().w(px(180.0)).child("专辑"))
            .child(div().w(px(100.0)).child("音质"))
            .child(div().w(px(64.0)).text_align(gpui::TextAlign::Right).child("时长"))
            .child(div().w(px(64.0)).text_align(gpui::TextAlign::Right).child("操作"))
            .into_any_element()
    }

    fn render_track_row(
        &self,
        index: usize,
        track_index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let track = &self.data.tracks[track_index];
        let is_current = self.current == Some(track_index);
        let playing = is_current && self.playing;
        let row_id = format!("track-{track_index}");
        let track_id = track.id;
        let is_selected = self.selected.contains(&track_id);
        let title_color = if is_current { t.accent_strong() } else { t.text };
        let cover_path = (!track.cover.is_empty() && std::path::Path::new(&track.cover).is_file())
            .then(|| PathBuf::from(&track.cover));
        let quality_color = if is_current { t.accent_strong() } else { t.text_muted };
        let artist_name = track.artist.to_string();
        let album_name = track.album.to_string();
        let group_key = SharedString::from(format!("track-row-{track_index}"));
        div()
            .id(SharedString::from(row_id))
            .group(group_key.clone())
            .relative()
            .w_full()
            .flex()
            .items_center()
            .h(px(64.0))
            .px(px(24.0))
            .border_b_1()
            .border_color(t.border)
            .bg(if is_selected || is_current {
                t.accent_weak()
            } else {
                rgba(0x00000000)
            })
            .text_size(px(13.0))
            .cursor_pointer()
            .hover(|s| s.bg(t.shade_hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.selection_mode {
                    if !this.selected.remove(&track_id) {
                        this.selected.insert(track_id);
                    }
                } else {
                    this.play_index(track_index);
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.context_menu = Some(track_id);
                this.context_menu_pos = e.position;
                this.sleep_menu_open = false;
                this.vol_popover_open = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .w(px(40.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(if is_current { t.accent } else { t.text_muted })
                            .when(!self.selection_mode, |s| {
                                s.group_hover(group_key.clone(), |s| s.opacity(0.0))
                            })
                            .child(if self.selection_mode {
                                if is_selected { "✓".to_string() } else { "○".to_string() }
                            } else if playing {
                                "❚❚".to_string()
                            } else if is_current {
                                "▶".to_string()
                            } else {
                                format!("{:02}", index + 1)
                            }),
                    )
                    .when(!self.selection_mode, |s| {
                        s.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.0)
                                .group_hover(group_key.clone(), |s| s.opacity(1.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "row-play-{track_index}"
                                        )))
                                        .size(px(26.0))
                                        .rounded_full()
                                        .bg(t.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .occlude()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if this.current == Some(track_index) {
                                                this.toggle_play();
                                            } else {
                                                this.play_index(track_index);
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon_svg(
                                            if playing { "pause-fill" } else { "play-fill" },
                                            12.0,
                                            t.accent_text,
                                        )),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .pr(px(12.0))
                    .child(if let Some(path) = cover_path.clone() {
                        div()
                            .size(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(10.0))
                            .overflow_hidden()
                            .child(img(cover_thumb_path(&path)).size(px(44.0)).image_cache(&self.cover_cache).object_fit(ObjectFit::Cover))
                            .into_any_element()
                    } else {
                        div()
                            .size(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(10.0))
                            .bg(t.accent_weak())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_svg("music-4", 16.0, t.accent))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .when(is_current, |s| s.font_weight(FontWeight::SEMIBOLD))
                                    .text_color(title_color)
                                    .truncate()
                                    .child(track.title.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "row-artist-{track_index}"
                                    )))
                                    .text_size(px(12.0))
                                    .text_color(t.text_muted)
                                    .truncate()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(t.accent_strong()))
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_library_group(
                                                LibraryGroupKind::Artist,
                                                artist_name.clone(),
                                                window,
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(track.artist.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("row-album-{track_index}")))
                    .w(px(180.0))
                    .pr(px(12.0))
                    .text_size(px(12.5))
                    .text_color(t.text_secondary)
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.text_color(t.accent_strong()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_library_group(
                            LibraryGroupKind::Album,
                            album_name.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(track.album.clone()),
            )
            .child(
                div()
                    .w(px(100.0))
                    .pr(px(10.0))
                    .text_size(px(11.5))
                    .text_color(quality_color)
                    .truncate()
                    .child(track.quality.clone()),
            )
            .child(
                div()
                    .w(px(64.0))
                    .text_size(px(12.5))
                    .text_align(gpui::TextAlign::Right)
                    .text_color(t.text_muted)
                    .child(track.duration_text()),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("like-{track_index}")))
                            .size(px(28.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .occlude()
                            .text_color(if track.liked { t.danger } else { t.text_muted })
                            .cursor_pointer()
                            .hover(|s| s.bg(t.shade_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_like(track_index);
                                cx.notify();
                            }))
                            .child(icon_svg(if track.liked { "heart-fill" } else { "heart" }, 13.0, if track.liked { t.danger } else { t.text_muted })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("more-{track_index}")))
                            .size(px(28.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .occlude()
                            .text_color(t.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.shade_hover()))
                            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.context_menu = if this.context_menu == Some(track_id) {
                                    None
                                } else {
                                    // Open to the lower-left of `⋯` so the menu never covers the
                                    // trigger button or the adjacent like button.
                                    this.context_menu_pos =
                                        point(e.position().x - px(184.0), e.position().y + px(10.0));
                                    Some(track_id)
                                };
                                this.sleep_menu_open = false;
                                this.vol_popover_open = false;
                                cx.notify();
                            }))
                            .child("⋯"),
                    ),
            )
            .into_any_element()
    }

    fn render_library_grid(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let groups = self.library_groups();
        if groups.is_empty() {
            let (icon, hint) = match self.library_tab {
                LibraryTab::Albums => ("disc-3", "没有匹配的专辑"),
                _ => ("users", "没有匹配的艺术家"),
            };
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon_svg(icon, 30.0, t.text_muted))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(t.text_secondary)
                        .child(hint),
                )
                .into_any_element();
        }

        let viewport_w = window.viewport_size().width.as_f32();
        let sidebar_w = if self.sidebar_open { 236.0 } else { 68.0 };
        // outer content padding (24px each side) + grid padding (16px each side)
        let usable = (viewport_w - sidebar_w - 80.0).max(320.0);
        let cols = ((usable / 190.0).floor() as usize).clamp(2, 6);
        let gap = 16.0f32;
        let card_w = ((usable - gap * (cols.saturating_sub(1)) as f32) / cols as f32)
            .floor()
            .max(140.0);
        let row_h = card_w + 54.0;
        let row_count = groups.len().div_ceil(cols);
        let row_groups = groups.clone();
        let cols_f = cols;
        let card_w_f = card_w;

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(
                uniform_list(
                    "library-grid",
                    row_count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        range
                            .map(|row| {
                                let mut line = div()
                                    .flex()
                                    .w_full()
                                    .gap(px(gap))
                                    .h(px(row_h));
                                for col in 0..cols_f {
                                    let index = row * cols_f + col;
                                    if let Some(group) = row_groups.get(index) {
                                        line = line.child(this.render_library_group_card(
                                            group, card_w_f, cx,
                                        ));
                                    } else {
                                        line = line.child(div().w(px(card_w_f)));
                                    }
                                }
                                line.into_any_element()
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h(px(0.0)),
            )
            .into_any_element()
    }

    fn render_library_group_card(
        &self,
        group: &LibraryGroup,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let kind = group.kind;
        let name = group.name.clone();
        let subtitle = group.subtitle.clone();
        let count = group.count;
        let cover = group
            .cover
            .as_ref()
            .filter(|path| !path.is_empty() && std::path::Path::new(path).is_file())
            .map(PathBuf::from);
        let inner = (width - 16.0).max(80.0);
        let group_key = SharedString::from(format!(
            "lib-group-{}-{}",
            if kind == LibraryGroupKind::Album {
                "a"
            } else {
                "r"
            },
            name
        ));
        let is_artist = kind == LibraryGroupKind::Artist;
        let play_name = name.clone();
        let click_name = name.clone();

        div()
            .id(SharedString::from(format!("lib-card-{group_key}")))
            .group(group_key.clone())
            .w(px(width))
            .flex()
            .flex_col()
            .rounded(px(16.0))
            .p(px(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(t.shade_hover()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_library_group(kind, click_name.clone(), window, cx);
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(inner))
                    .rounded(if is_artist { px(inner / 2.0) } else { px(18.0) })
                    .overflow_hidden()
                    .bg(t.accent_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if let Some(path) = cover {
                        img(cover_thumb_path(&path))
                            .size_full()
                            .image_cache(&self.cover_cache)
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        icon_svg(if is_artist { "users" } else { "disc-3" }, 34.0, t.accent)
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "card-play-{}",
                                group_key
                            )))
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(8.0))
                            .size(px(32.0))
                            .rounded_full()
                            .bg(t.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover(group_key.clone(), |s| s.opacity(1.0))
                            .occlude()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.play_library_group(kind, &play_name);
                                cx.notify();
                            }))
                            .child(icon_svg("play-fill", 14.0, t.accent_text)),
                    )
                    .when(kind == LibraryGroupKind::Album, |s| {
                        s.child(
                            div()
                                .absolute()
                                .left(px(8.0))
                                .top(px(8.0))
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(rgba(0x00000088))
                                .text_size(px(10.0))
                                .text_color(rgba(0xffffffdd))
                                .child(format!("{count} 首")),
                        )
                    }),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .w_full()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .truncate()
                    .group_hover(group_key.clone(), |s| s.text_color(t.accent_strong()))
                    .child(name),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .w_full()
                    .text_size(px(11.5))
                    .text_color(t.text_muted)
                    .truncate()
                    .child(subtitle),
            )
            .into_any_element()
    }

    fn render_library(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let show_grid = self.nav == Nav::Library
            && self.library_detail.is_none()
            && self.library_tab != LibraryTab::Tracks;
        let indices = self.filtered_indices();
        let count = indices.len();
        let list_body: AnyElement = if show_grid {
            self.render_library_grid(window, cx)
        } else if count == 0 {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon_svg("music-4", 30.0, t.text_muted))
                .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("这里还没有内容"))
                .into_any_element()
        } else {
            let processor_indices = indices.clone();
            uniform_list(
                "track-list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    range
                        .map(|i| {
                            let track_index = processor_indices[i];
                            this.render_track_row(i, track_index, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .min_h(px(0.0))
            .into_any_element()
        };
        // Original ViewShell: header outside card (px-8 pt-6 pb-4), card wrapper px-6 pb-[86px],
        // card rounded-3xl glass.track-panel (no 1px border).
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .px(px(32.0))
                    .pt(px(8.0))
                    .pb(px(16.0))
                    .flex_shrink_0()
                    .child(self.render_library_header(cx))
                    .child(self.render_playlist_tools(cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .px(px(24.0))
                    .pb(px(86.0))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .rounded(px(24.0))
                            .bg(t.card_glass())
                            .overflow_hidden()
                            .when(!show_grid && count > 0, |s| {
                                s.child(self.render_table_header())
                            })
                            .child(list_body),
                    ),
            )
            .into_any_element()
    }

    fn render_now_playing(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        // Borrow: this runs on every playback frame; cloning ~6 `String`s just
        // to read title/artist/album/cover was pure churn.
        let online = self.online_current.as_ref();
        let local = self.current_track();
        if online.is_none() && local.is_none() {
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(t.text_muted)
                .child("没有正在播放的曲目")
                .into_any_element();
        }
        let cover = online.as_ref().and_then(|o| {
            (!o.cover.is_empty() && std::path::Path::new(&o.cover).is_file())
                .then(|| PathBuf::from(&o.cover))
        }).or_else(|| {
            if online.is_none() {
                local.and_then(|track| {
                    (!track.cover.is_empty() && std::path::Path::new(&track.cover).is_file())
                        .then(|| PathBuf::from(&track.cover))
                })
            } else {
                None
            }
        });
        let title = online
            .as_ref()
            .map(|track| track.title.clone())
            .or_else(|| local.map(|track| track.title.to_string()))
            .unwrap_or_default();
        let artist = online
            .as_ref()
            .map(|track| track.artist.clone())
            .or_else(|| local.map(|track| track.artist.to_string()))
            .unwrap_or_default();
        let album = online
            .as_ref()
            .map(|track| track.album.clone())
            .or_else(|| local.map(|track| track.album.to_string()))
            .unwrap_or_default();
        let quality = online
            .as_ref()
            .map(|track| {
                if track.vip {
                    format!("在线 · {} · VIP", track.source.label())
                } else {
                    format!("在线 · {}", track.source.label())
                }
            })
            .or_else(|| local.map(|track| track.quality.to_string()))
            .unwrap_or_default();
        let liked = online
            .as_ref()
            .map(|track| self.online_liked.contains(&track.key()))
            .or_else(|| local.map(|track| track.liked))
            .unwrap_or(false);
        let current_line = self.lyric_line_index();
        let progress = self.progress_ms;
        let mut lyric_rows: Vec<AnyElement> = Vec::new();
        if let Some(payload) = &self.lyrics {
            let lines = &payload.lines;
            let start = current_line.map(|index| index.saturating_sub(4)).unwrap_or(0);
            let end = (start + 14).min(lines.len());
            for index in start..end {
                let line: &LyricLine = &lines[index];
                let is_current = current_line == Some(index);
                let row_id = format!("lyric-{index}");
                let text_el: AnyElement = if let Some(words) = &line.words {
                    let spans: Vec<AnyElement> = words
                        .iter()
                        .map(|word| {
                            let active = word.start_ms <= progress;
                            div()
                                .text_color(if active { t.accent } else { t.text_muted })
                                .child(word.text.clone())
                                .into_any_element()
                        })
                        .collect();
                    div()
                        .flex()
                        .flex_wrap()
                        .text_size(px(if is_current { 18.0 } else { 14.0 }))
                        .children(spans)
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(if is_current { 18.0 } else { 14.0 }))
                        .text_color(if is_current { t.accent } else { t.text_muted })
                        .child(line.text.clone())
                        .into_any_element()
                };
                lyric_rows.push(
                    div()
                        .id(SharedString::from(row_id))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .py(px(3.0))
                        .child(text_el)
                        .when_some(line.trans.clone(), |this, trans| {
                            this.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(if is_current { t.text_secondary } else { t.text_muted })
                                    .child(trans),
                            )
                        })
                        .into_any_element(),
                );
            }
        }
        let lyric_body: AnyElement = if !lyric_rows.is_empty() {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(lyric_rows)
                .into_any_element()
        } else if self.lyrics_loading {
            div()
                .text_size(px(14.0))
                .text_color(t.text_muted)
                .child("正在加载歌词…")
                .into_any_element()
        } else if let Some(error) = &self.lyrics_error {
            div()
                .text_size(px(13.0))
                .text_color(t.text_muted)
                .child(format!("歌词加载失败：{error}"))
                .into_any_element()
        } else {
            div()
                .text_size(px(14.0))
                .text_color(t.text_muted)
                .child("暂无歌词（可在曲目右键菜单中手动匹配）")
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(26.0)).text_color(t.text).child("正在播放"))
                    .child(
                        ui::button("np-back", "返回曲库", t, ui::ButtonKind::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.nav = Nav::Library;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_8()
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(300.0))
                            .gap_3()
                            .child(
                                div()
                                    .relative()
                                    .size(px(240.0))
                                    .when(t.is_skeuo(), |s| {
                                        s.child(
                                            div()
                                                .absolute()
                                                .left(px(22.0))
                                                .top(px(10.0))
                                                .size(px(240.0))
                                                .rounded_full()
                                                .bg(linear_gradient(
                                                    135.0,
                                                    linear_color_stop(rgba(0x3d2d23), 0.0),
                                                    linear_color_stop(rgba(0x0c0908), 1.0),
                                                ))
                                                .border_1()
                                                .border_color(rgba(0x8a6f55)),
                                        )
                                    })
                                    .when(t.is_liquid(), |s| {
                                        s.child(
                                            div()
                                                .absolute()
                                                .left(px(-18.0))
                                                .top(px(-18.0))
                                                .size(px(276.0))
                                                .rounded_full()
                                                .bg(rgba(0x22d3ee33)),
                                        )
                                    })
                                    .child(if let Some(path) = cover {
                                        div()
                                            .size(px(240.0))
                                            .rounded(t.r_md())
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(if t.is_skeuo() { t.border_strong } else { t.border })
                                            .shadow_lg()
                                            .child(img(path).size(px(240.0)).image_cache(&self.cover_cache).object_fit(ObjectFit::Cover))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .size(px(240.0))
                                            .rounded(t.r_md())
                                            .bg(t.accent_soft)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(64.0))
                                            .text_color(t.accent)
                                            .child("♪")
                                            .into_any_element()
                                    }),
                            )
                            .child(div().text_size(px(21.0)).text_color(t.text).child(title))
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child(artist))
                            .child(div().text_size(px(12.0)).text_color(t.text_muted).child(album))
                            .child(div().text_size(px(11.5)).text_color(t.text_muted).child(quality))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        ui::icon_button("np-like", if liked { "♥" } else { "♡" }, t, liked, 32.0, 15.0)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(online) = this.online_current.clone() {
                                                    this.like_online_track(online);
                                                } else if let Some(index) = this.current {
                                                    this.toggle_like(index);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        ui::button("np-dlyrics", "桌面歌词", t, ui::ButtonKind::Secondary)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_desktop_lyrics(cx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        ui::button("np-reload", "刷新歌词", t, ui::ButtonKind::Ghost)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.lyrics_for = None;
                                                if let Some(track) = this.current_track() {
                                                    let id = track.id;
                                                    if id > 0 {
                                                        this.request_lyrics(id);
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_2()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_size(px(15.0)).text_color(t.text).child("歌词"))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(t.text_muted)
                                            .child(self.lyrics.as_ref().and_then(|payload| payload.source.clone()).unwrap_or_default()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(self.render_lyric_tools(cx))
                                    .child(lyric_body),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_online_track_row(
        &self,
        index: usize,
        track: &OnlineTrack,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let key = track.key();
        let liked = self.online_liked.contains(&key);
        // One clone shared by the three click closures instead of three full
        // deep copies of all String fields on every render frame.
        let shared = std::rc::Rc::new(track.clone());
        let play_track = shared.clone();
        let hover_play_track = shared.clone();
        let like_track = shared.clone();
        let download_track = shared;
        let source = track.source.short();
        let vip = track.vip;
        let active = self
            .online_current
            .as_ref()
            .map(|current| current.key() == key)
            .unwrap_or(false);
        let playing = active && self.playing;
        let cover_path = (!track.cover.is_empty()
            && std::path::Path::new(&track.cover).is_file())
            .then(|| PathBuf::from(&track.cover));
        let group_key = SharedString::from(format!("online-row-{index}-{key}"));
        div()
            .id(SharedString::from(format!("online-row-{index}-{key}")))
            .group(group_key.clone())
            .flex()
            .items_center()
            .gap_3()
            .h(px(64.0))
            .px(px(24.0))
            .w_full()
            .border_b_1()
            .border_color(t.border)
            .hover(|this| this.bg(t.shade_hover()))
            .child(
                div()
                    .relative()
                    .w(px(40.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(if active { t.accent } else { t.text_muted })
                            .group_hover(group_key.clone(), |s| s.opacity(0.0))
                            .child(format!("{}", index + 1)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover(group_key.clone(), |s| s.opacity(1.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "online-row-play-{index}-{key}"
                                    )))
                                    .size(px(26.0))
                                    .rounded_full()
                                    .bg(t.accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .occlude()
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if active {
                                            this.toggle_play();
                                        } else {
                                            this.play_online((*hover_play_track).clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon_svg(
                                        if playing { "pause-fill" } else { "play-fill" },
                                        12.0,
                                        t.accent_text,
                                    )),
                            ),
                    ),
            )
            .child(if let Some(path) = cover_path.clone() {
                div()
                    .size(px(44.0))
                    .flex_shrink_0()
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .child(
                        img(cover_thumb_path(&path))
                            .size(px(44.0))
                            .image_cache(&self.cover_cache)
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element()
            } else {
                div()
                    .size(px(44.0))
                    .flex_shrink_0()
                    .rounded(px(10.0))
                    .bg(t.accent_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg("music-4", 16.0, t.accent))
                    .into_any_element()
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .text_color(t.text)
                                    .truncate()
                                    .child(track.title.clone()),
                            )
                            .when(vip, |this| {
                                this.child(
                                    div()
                                        .px(px(4.0))
                                        .rounded(t.r_sm())
                                        .bg(t.accent_soft)
                                        .text_size(px(9.5))
                                        .text_color(t.accent)
                                        .child("VIP"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .truncate()
                            .child(format!("{} · {}", track.artist, track.album)),
                    ),
            )
            .child(
                div()
                    .w(px(46.0))
                    .text_size(px(11.5))
                    .text_color(t.text_muted)
                    .child(source),
            )
            .child(
                div()
                    .w(px(48.0))
                    .text_size(px(12.5))
                    .text_color(t.text_muted)
                    .child(track.duration_text()),
            )
            .child(
                ui::icon_button(
                    SharedString::from(format!("online-like-{index}-{key}")),
                    if liked { "♥" } else { "♡" },
                    t,
                    liked,
                    28.0,
                    13.0,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.like_online_track((*like_track).clone());
                    cx.notify();
                })),
            )
            .child(
                ui::icon_button(
                    SharedString::from(format!("online-dl-{index}-{key}")),
                    "↓",
                    t,
                    false,
                    28.0,
                    13.0,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.download_online_track((*download_track).clone());
                    cx.notify();
                })),
            )
            .child(
                ui::button(
                    SharedString::from(format!("online-play-{index}-{key}")),
                    "播放",
                    t,
                    ui::ButtonKind::Primary,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.play_online((*play_track).clone());
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    fn render_online(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.online_source == OnlineSource::Webdav {
            return self.render_webdav_online(cx);
        }
        let t = self.theme;
        let sources = [
            OnlineSource::Netease,
            OnlineSource::Qq,
            OnlineSource::Kugou,
            OnlineSource::Webdav,
        ];
        let mut results: Vec<AnyElement> = Vec::new();
        for (index, track) in self.online_tracks.iter().enumerate() {
            results.push(self.render_online_track_row(index, track, cx));
        }
        let mut cards: Vec<AnyElement> = Vec::new();
        for (index, card) in self.online_cards.iter().cloned().enumerate() {
            let card_id = card.id.clone();
            let card_for_click = card.clone();
            let cover_text = card.title.chars().next().unwrap_or('♫');
            cards.push(
                div()
                    .id(SharedString::from(format!("online-card-{index}-{card_id}")))
                    .w(px(168.0))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p(px(8.0))
                    .rounded(t.r_md())
                    .bg(t.bg_elevated)
                    .border_1()
                    .border_color(t.border)
                    .cursor_pointer()
                    .hover(|this| this.bg(t.bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_online_card(card_for_click.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .h(px(96.0))
                            .w_full()
                            .rounded(t.r_sm())
                            .bg(t.accent_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(30.0))
                            .text_color(t.accent)
                            .child(cover_text.to_string()),
                    )
                    .child(div().text_size(px(12.5)).text_color(t.text).child(card.title))
                    .child(div().text_size(px(10.5)).text_color(t.text_muted).child(card.subtitle))
                    .into_any_element(),
            );
        }
        let body: AnyElement = if self.online_section == OnlineSection::Charts
            && !self.online_cards.is_empty()
        {
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(cards)
                .into_any_element()
        } else if self.online_loading {
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_size(px(14.0))
                .text_color(t.text_muted)
                .child("正在请求在线曲库…")
                .into_any_element()
        } else if let Some(error) = &self.online_error {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_size(px(28.0)).text_color(t.text_muted).child("☁"))
                .child(div().text_size(px(13.0)).text_color(t.text_secondary).child(error.clone()))
                .into_any_element()
        } else if results.is_empty() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_size(px(30.0)).text_color(t.text_muted).child("⌕"))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(t.text_secondary)
                        .child("输入关键词搜索，或切换到榜单 / 推荐"),
                )
                .into_any_element()
        } else {
            div()
                .id("online-results-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .children(results)
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().text_size(px(28.0)).font_weight(FontWeight::EXTRA_BOLD).text_color(t.text).child("在线曲库"))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child(if self.online_total > 0 {
                                        format!("{} 条结果", self.online_total)
                                    } else {
                                        String::new()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                ui::button(
                                    "online-qr",
                                    format!("扫码登录{}", self.online_source.label()),
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_online_qr(false);
                                        cx.notify();
                                    })),
                            )
                            .when(self.online_source == OnlineSource::Qq, |row| {
                                row.child(
                                    ui::button(
                                        "online-qr-wechat",
                                        "QQ 音乐微信扫码",
                                        t,
                                        ui::ButtonKind::Secondary,
                                    )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.online_source = OnlineSource::Qq;
                                            this.create_online_qr(true);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                ui::button("online-refresh", "刷新", t, ui::ButtonKind::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_online_charts();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("online-downloads", "下载管理", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav = Nav::Downloads;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(sources.iter().map(|source| {
                        let source = *source;
                        div()
                            .id(SharedString::from(format!("online-src-{}", source.key())))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_online_source(source);
                                cx.notify();
                            }))
                            .child(ui::chip(
                                source.label(),
                                t,
                                self.online_source == source,
                            ))
                    }))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("online-sec-search")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.online_section = OnlineSection::Search;
                                cx.notify();
                            }))
                            .child(ui::chip("搜索", t, self.online_section == OnlineSection::Search)),
                    )
                    .child(
                        div()
                            .id("online-sec-charts")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_online_charts();
                                cx.notify();
                            }))
                            .child(ui::chip("榜单", t, self.online_section == OnlineSection::Charts)),
                    )
                    .child(
                        div()
                            .id("online-sec-rec")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_online_recommend();
                                cx.notify();
                            }))
                            .child(ui::chip("推荐", t, self.online_section == OnlineSection::Recommend)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_1()
                            .h(px(38.0))
                            .px(px(10.0))
                            .rounded(t.r_sm())
                            .bg(t.bg_elevated)
                            .border_1()
                            .border_color(t.border)
                            .child(div().text_color(t.text_muted).child("⌕"))
                            .child(div().flex_1().ml(px(6.0)).child(self.online_search.clone())),
                    )
                    .child(
                        ui::button("online-search-btn", "搜索", t, ui::ButtonKind::Primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_online_search();
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_online_extra(cx))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(t.text)
                    .child(if self.online_cards_title.is_empty() {
                        "搜索结果".to_string()
                    } else {
                        self.online_cards_title.clone()
                    }),
            )
            .child(body)
            .when(
                self.online_section == OnlineSection::Search && self.online_has_more,
                |this| {
                    let label = if self.online_loading_more {
                        "加载中…"
                    } else {
                        "加载更多"
                    };
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .pt(px(8.0))
                            .child(
                                div()
                                    .id("online-load-more")
                                    .cursor_pointer()
                                    .px(px(16.0))
                                    .py(px(6.0))
                                    .rounded(t.r_sm())
                                    .bg(t.bg_elevated)
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(12.0))
                                    .text_color(t.accent)
                                    .hover(|s| s.bg(t.bg_hover))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_more_online();
                                        cx.notify();
                                    }))
                                    .child(label),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    fn render_downloads(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, track) in self.online_downloads.iter().enumerate() {
            rows.push(self.render_online_track_row(index, track, cx));
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(28.0)).font_weight(FontWeight::EXTRA_BOLD).text_color(t.text).child("下载管理"))
                    .child(
                        ui::button("dl-refresh", "刷新列表", t, ui::ButtonKind::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.online_download_list();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_download_tools(cx))
            .when(!self.download_label.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p(px(12.0))
                        .rounded(t.r_sm())
                        .bg(t.bg_elevated)
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_secondary)
                                .child(format!(
                                    "正在下载：{}  {:.0}%",
                                    self.download_label,
                                    self.download_pct * 100.0
                                )),
                        )
                        .child(
                            div()
                                .h(px(5.0))
                                .w_full()
                                .rounded_full()
                                .bg(t.bg_soft)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(self.download_pct.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(t.accent),
                                ),
                        ),
                )
            })
            .child(if rows.is_empty() {
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(t.text_muted)
                    .child("暂无已下载的在线曲目")
                    .into_any_element()
            } else {
                div()
                    .id("downloads-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_sources(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let input_box = |child: AnyElement| {
            div()
                .flex()
                .items_center()
                .h(px(34.0))
                .px(px(8.0))
                .rounded(t.r_sm())
                .bg(t.bg_elevated)
                .border_1()
                .border_color(t.border)
                .child(child)
                .into_any_element()
        };
        div()
            .id("sources-scroll")
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .gap_3()
            .overflow_y_scroll()
            .child(div().text_size(px(28.0)).font_weight(FontWeight::EXTRA_BOLD).text_color(t.text).child("在线音源"))
            .child(
                ui::card(t)
                    .p(px(18.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("Navidrome（Subsonic）"))
                    .child(input_box(self.nav_server.clone().into_any_element()))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_1().child(input_box(self.nav_user.clone().into_any_element())))
                            .child(div().flex_1().child(input_box(self.nav_pass.clone().into_any_element()))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                ui::button("nd-connect", "连接并保存", t, ui::ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let server = this.nav_server.read(cx).text().to_string();
                                        let username = this.nav_user.read(cx).text().to_string();
                                        let password = this.nav_pass.read(cx).text().to_string();
                                        if let Some(core) = &this.core {
                                            core.navidrome_connect(server, username, password);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("nd-search", "搜索 Navidrome", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.online_source = OnlineSource::Navidrome;
                                        this.online_query = this.nav_query.read(cx).text().to_string();
                                        this.run_online_search();
                                        this.nav = Nav::Online;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(input_box(self.nav_query.clone().into_any_element()))
                    .when(!self.source_status.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_secondary)
                                .child(self.source_status.clone()),
                        )
                    }),
            )
            .child(
                ui::card(t)
                    .p(px(18.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("多平台扫码登录"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child("选择平台后弹出二维码，扫码并在手机端确认后自动保存凭据；退出登录入口位于在线曲库账号菜单。"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(ui::button("qr-login-netease", "网易云扫码", t, ui::ButtonKind::Secondary).on_click(cx.listener(|this, _, _, cx| {
                                this.online_source = OnlineSource::Netease;
                                this.create_online_qr(false);
                                cx.notify();
                            })))
                            .child(ui::button("qr-login-qq", "QQ 音乐扫码", t, ui::ButtonKind::Secondary).on_click(cx.listener(|this, _, _, cx| {
                                this.online_source = OnlineSource::Qq;
                                this.create_online_qr(false);
                                cx.notify();
                            })))
                            .child(ui::button("qr-login-qq-wechat", "QQ 音乐微信扫码", t, ui::ButtonKind::Secondary).on_click(cx.listener(|this, _, _, cx| {
                                this.online_source = OnlineSource::Qq;
                                this.create_online_qr(true);
                                cx.notify();
                            })))
                            .child(ui::button("qr-login-kugou", "酷狗扫码", t, ui::ButtonKind::Secondary).on_click(cx.listener(|this, _, _, cx| {
                                this.online_source = OnlineSource::Kugou;
                                this.create_online_qr(false);
                                cx.notify();
                            }))),
                    ),
            )
            .child(self.render_custom_sources_card(cx))
            .child(self.render_webdav_card(cx))
            .into_any_element()
    }

    fn render_online_qr_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let qr = self.online_qr.as_ref()?;
        let t = self.theme;
        let status = match qr.status.as_str() {
            "scanned" => "已扫码，请在手机上确认",
            "success" => "登录成功",
            "expired" => "二维码已过期",
            _ => qr.source.qr_scan_hint(qr.wechat),
        };
        Some(
            deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(rgba(0x00000066))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.clear_online_qr();
                        this.focus_handle.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(
                        ui::modal_card(t, 340.0, qr.source.qr_login_title(qr.wechat).into())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(if let Some(path) = qr.image_path.as_ref() {
                                        div()
                                            .size(px(240.0))
                                            .bg(t.bg_elevated)
                                            .child(img(path.clone()).size(px(240.0)).image_cache(&self.cover_cache))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .size(px(240.0))
                                            .bg(t.bg_elevated)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.text_muted)
                                            .child("二维码解码失败")
                                            .into_any_element()
                                    })
                                    .child(div().text_size(px(12.0)).text_color(t.text_secondary).child(status)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .child(
                                        ui::button("qr-close", "关闭", t, ui::ButtonKind::Ghost)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.clear_online_qr();
                                                this.focus_handle.focus(window, cx);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .priority(85)
            .into_any_element(),
        )
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
                div()
            .id("settings-scroll")
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .gap_4()
            .pr(px(8.0))
            .overflow_y_scroll()
            .child(div().text_size(px(28.0)).font_weight(FontWeight::EXTRA_BOLD).text_color(t.text).child("设置"))
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_4()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(t.text)
                            .child("外观"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(t.text_secondary)
                                    .child("深色模式"),
                            )
                            .child(
                                ui::button(
                                    "set-theme",
                                    if self.theme.kind == ThemeKind::Dark { "深色" } else { "浅色" },
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.theme = this.theme.toggle();
                                    this.theme.save();
                                    this.show_toast("主题已切换".into());
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(ui::divider(t))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("界面风格"))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .children(ThemeStyle::ALL.iter().map(|style| {
                                        let style = *style;
                                        div()
                                            .id(SharedString::from(format!("style-{}", style.label())))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_theme_style(style);
                                                cx.notify();
                                            }))
                                            .child(ui::chip(style.label(), t, self.theme.style == style))
                                    })),
                            ),
                    )
                    .child(ui::divider(t))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("强调色"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .max_w(px(360.0))
                                    .children(
                                        [
                                            0xf0a24affu32, 0xe8823fff, 0xe8674aff, 0xd94f6eff, 0xb04a8fff,
                                            0x8e6fd8ff, 0x6d6ee0ff, 0x3f8fd4ff, 0x3ba6c9ff, 0x3aa896ff,
                                            0x2f9e7fff, 0x7ba85fff, 0x8f9a4dff, 0x6b7280ff, 0xa83f55ff,
                                        ]
                                        .iter()
                                        .map(|color| {
                                            let color = *color;
                                            div()
                                                .id(SharedString::from(format!("accent-{color:08x}")))
                                                .size(px(18.0))
                                                .rounded_full()
                                                .bg(rgba(color))
                                                .cursor_pointer()
                                                .border_2()
                                                .border_color(if self.theme.accent_custom == Some(color) {
                                                    t.text
                                                } else {
                                                    t.border
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_accent(Some(color));
                                                    cx.notify();
                                                }))
                                        }),
                                    )
                                    .child(
                                        div()
                                            .id("accent-reset")
                                            .px(px(6.0))
                                            .text_size(px(11.0))
                                            .text_color(t.text_muted)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_accent(None);
                                                cx.notify();
                                            }))
                                            .child("跟随主题"),
                                    ),
                            ),
                    )
                    .child(ui::divider(t))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("皮肤"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("skin-none")
                                            .px(px(6.0))
                                            .text_size(px(11.0))
                                            .text_color(t.text_muted)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_skin(None);
                                                cx.notify();
                                            }))
                                            .child("无皮肤"),
                                    )
                                    .child(
                                        ui::button("skin-fx", if self.fx_enabled { "开启" } else { "关闭" }, t, if self.fx_enabled { ui::ButtonKind::Secondary } else { ui::ButtonKind::Ghost })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_skin_fx();
                                                cx.notify();
                                            }))
                                            .child(div().ml_1().text_size(px(11.0)).text_color(t.text_muted).child("音频律动")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_size(px(12.0)).text_color(t.text_muted).child("皮肤透明度"))
                                    .children([40u8, 60, 70, 85, 100].iter().map(|opacity| {
                                        let value = *opacity;
                                        div()
                                            .id(SharedString::from(format!("skin-opacity-{value}")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_skin_opacity(value);
                                                cx.notify();
                                            }))
                                            .child(ui::chip(format!("{value}%"), t, self.skin_opacity == value))
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        ui::button("skin-custom", "选择图片", t, ui::ButtonKind::Ghost)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.choose_custom_skin(cx);
                                                cx.notify();
                                            })),
                                    )
                                    .when(self.custom_skin.is_some(), |s| {
                                        s.child(
                                            ui::button("skin-custom-clear", "清除图片", t, ui::ButtonKind::Ghost)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.clear_custom_skin();
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(Skin::ALL.iter().map(|skin| {
                                let skin = *skin;
                                let (from, to) = skin.colors();
                                let active = self.theme.skin == Some(skin);
                                let (bytes, format) = assets::skin_thumb_art(skin);
                                let image = self.cached_image(&assets::skin_thumb_key(skin), format, bytes);
                                div()
                                    .id(SharedString::from(format!("skin-{}", skin.key())))
                                    .w(px(126.0))
                                    .h(px(58.0))
                                    .rounded(t.r_sm())
                                    .overflow_hidden()
                                    .border_2()
                                    .border_color(if active { t.accent } else { t.border })
                                    .bg(linear_gradient(
                                        135.0,
                                        linear_color_stop(rgba(from), 0.0),
                                        linear_color_stop(rgba(to), 1.0),
                                    ))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_skin(Some(skin));
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .absolute()
                                            .size_full()
                                            .child(img(ImageSource::Image(image)).size_full().object_fit(ObjectFit::Cover)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .size_full()
                                            .px(px(7.0))
                                            .py(px(5.0))
                                            .flex()
                                            .flex_col()
                                            .justify_end()
                                            .bg(rgba(0x00000055))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgba(0xffffffee))
                                                    .child(skin.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.0))
                                                    .text_color(rgba(0xffffffbb))
                                                    .child(skin.description()),
                                            ),
                                    )
                            })),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("均衡器与播放"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(ui::button("eq-flat", "平坦", t, if self.eq_enabled { ui::ButtonKind::Secondary } else { ui::ButtonKind::Ghost }).on_click(cx.listener(|this, _, _, cx| { this.apply_eq_preset(0); cx.notify(); })))
                            .child(ui::button("eq-pop", "流行", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, _, cx| { this.apply_eq_preset(1); cx.notify(); })))
                            .child(ui::button("eq-rock", "摇滚", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, _, cx| { this.apply_eq_preset(2); cx.notify(); })))
                            .child(ui::button("eq-vocal", "人声", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, _, cx| { this.apply_eq_preset(3); cx.notify(); })))
                            .child(ui::button("eq-bass", "低音", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, _, cx| { this.apply_eq_preset(4); cx.notify(); })))
                            .child(ui::button("eq-off", "关闭 EQ", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, _, cx| { this.eq_enabled = false; if let Some(core) = &this.core { core.set_eq([0.0; 10], false); } this.show_toast("均衡器已关闭".into()); cx.notify(); }))),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child(if self.sleep_deadline.is_some() { "睡眠定时运行中" } else { "桌面歌词快捷键 Ctrl+Alt+L · 睡眠定时在播放条 ☾" }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                ui::button("set-dlyrics", "显示/隐藏桌面歌词", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_desktop_lyrics(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button(
                                    "set-dlyrics-lock",
                                    if self.desktop_lyrics.locked() { "取消锁定" } else { "锁定穿透" },
                                    t,
                                    ui::ButtonKind::Ghost,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let locked = !this.desktop_lyrics.locked();
                                    this.desktop_lyrics.set_locked(locked);
                                    let hwnd = this.desktop_lyrics.hwnd();
                                    if hwnd != 0 {
                                        cx.spawn(async move |_this, _cx| {
                                            rgmusic_platform::win::configure_lyrics_window(hwnd, locked);
                                        })
                                        .detach();
                                    }
                                    this.desktop_lyrics.sync_x11_overlay();
                                    this.show_toast(if locked { "桌面歌词已锁定".into() } else { "桌面歌词已解锁".into() });
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(ui::divider(t))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("任务栏歌词"))
                            .child(
                                ui::button(
                                    "set-taskbar-lyrics",
                                    if self.taskbar_enabled { "已开启" } else { "已关闭" },
                                    t,
                                    if self.taskbar_enabled { ui::ButtonKind::Primary } else { ui::ButtonKind::Ghost },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_taskbar_enabled(!this.taskbar_enabled);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().text_size(px(12.0)).text_color(t.text_muted).child("文字颜色"))
                            .children(
                                [
                                    ("默认", ""),
                                    ("白色", "#ffffff"),
                                    ("暖黄", "#facc15"),
                                    ("青蓝", "#38bdf8"),
                                    ("樱粉", "#f472b6"),
                                ]
                                .into_iter()
                                .map(|(label, color)| {
                                    let color = color.to_string();
                                    let active = self.taskbar_color == color;
                                    div()
                                        .id(SharedString::from(format!("tb-lyric-color-{label}")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_taskbar_color(color.clone());
                                            cx.notify();
                                        }))
                                        .child(ui::chip(label, t, active))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().text_size(px(12.0)).text_color(t.text_muted).child("显示显示器"))
                            .child(
                                div()
                                    .id("tb-lyric-disp-all")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_taskbar_display("all".into());
                                        cx.notify();
                                    }))
                                    .child(ui::chip("全部", t, self.taskbar_display == "all")),
                            )
                            .children(
                                self.core
                                    .as_ref()
                                    .and_then(|core| core.core.host.taskbar_lyrics_list_displays().ok())
                                    .unwrap_or_default()
                                    .into_iter()
                                    .map(|d| {
                                        let id = d.id.clone();
                                        let name = d.name.clone();
                                        let active = self.taskbar_display == id;
                                        div()
                                            .id(SharedString::from(format!("tb-lyric-disp-{id}")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_taskbar_display(id.clone());
                                                cx.notify();
                                            }))
                                            .child(ui::chip(name, t, active))
                                    }),
                            ),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("音源音质"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("网易云"))
                            .child(
                                ui::button(
                                    "q-netease",
                                    self.settings.as_ref().map(|s| s.quality_netease.clone()).unwrap_or_else(|| "standard".into()),
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cycle_quality(OnlineSource::Netease);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("QQ 音乐"))
                            .child(
                                ui::button(
                                    "q-qq",
                                    self.settings.as_ref().map(|s| s.quality_qq.clone()).unwrap_or_else(|| "standard".into()),
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cycle_quality(OnlineSource::Qq);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("酷狗"))
                            .child(
                                ui::button(
                                    "q-kugou",
                                    self.settings.as_ref().map(|s| s.quality_kugou.clone()).unwrap_or_else(|| "standard".into()),
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cycle_quality(OnlineSource::Kugou);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("WASAPI 独占（下一首生效）"))
                            .child(
                                ui::button(
                                    "set-wasapi",
                                    if self.settings.as_ref().map(|s| s.wasapi_exclusive).unwrap_or(false) { "已开启" } else { "已关闭" },
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let enabled = !this.settings.as_ref().map(|s| s.wasapi_exclusive).unwrap_or(false);
                                    if let Some(core) = &this.core {
                                        core.set_wasapi_exclusive(enabled);
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("窗口与更新"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("关闭主窗口时"))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        ui::button(
                                            "set-close-tray",
                                            "隐藏到托盘",
                                            t,
                                            if self.settings.as_ref().map(|s| s.close_action == "tray").unwrap_or(true) { ui::ButtonKind::Secondary } else { ui::ButtonKind::Ghost },
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(core) = &this.core {
                                                core.set_close_action("tray".into());
                                            }
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        ui::button(
                                            "set-close-exit",
                                            "退出应用",
                                            t,
                                            if self.settings.as_ref().map(|s| s.close_action == "exit").unwrap_or(false) { ui::ButtonKind::Secondary } else { ui::ButtonKind::Ghost },
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(core) = &this.core {
                                                core.set_close_action("exit".into());
                                            }
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("启动时检查更新"))
                            .child(
                                ui::button(
                                    "set-auto-update",
                                    if self.settings.as_ref().map(|s| s.auto_update).unwrap_or(true) { "已开启" } else { "已关闭" },
                                    t,
                                    ui::ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let enabled = !this.settings.as_ref().map(|s| s.auto_update).unwrap_or(true);
                                    if let Some(core) = &this.core {
                                        core.set_auto_update(enabled);
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("存储与缓存"))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(t.text_secondary)
                            .child(format!(
                                "音频/封面缓存：{:.1} MB · {} 个文件",
                                self.cache_bytes as f64 / 1_048_576.0,
                                self.cache_files
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                ui::button("cache-stats", "刷新统计", t, ui::ButtonKind::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(core) = &this.core {
                                            core.cache_stats();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("cache-clear", "清理缓存", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(core) = &this.core {
                                            core.clear_cache();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("全局快捷键"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child("Ctrl+Alt+P 播放/暂停 · Ctrl+Alt+←/→ 切歌 · Ctrl+Alt+↑/↓ 音量 · Ctrl+Alt+H 喜欢 · Ctrl+Alt+L 桌面歌词"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child("应用内：Space 播放/暂停 · Ctrl+←/→ 切歌 · Ctrl+↑/↓ 音量 · Ctrl+F 搜索 · Ctrl+T 主题 · Ctrl+, 设置 · Ctrl+Q 退出"),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("关于"))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(t.text_muted)
                            .child(format!(
                                "RGmusic GPUI · {} · core {}",
                                env!("CARGO_PKG_VERSION"),
                                "zh"
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child("快捷键：Space 播放/暂停 · Ctrl+←/→ 切歌 · Ctrl+↑/↓ 音量 · Ctrl+F 搜索 · Ctrl+T 主题 · Ctrl+, 设置"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                ui::button("check-update", if self.update_checking { "检查中…" } else { "检查更新" }, t, ui::ButtonKind::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.update_checking {
                                            return;
                                        }
                                        this.update_checking = true;
                                        if let Some(core) = &this.core {
                                            core.check_update_async();
                                            this.show_toast("正在检查更新…".into());
                                        } else {
                                            this.update_checking = false;
                                            this.show_toast("演示模式不支持更新检查".into());
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                ui::card(t)
                    .p(px(20.0))
                    .gap_3()
                    .child(self.render_settings_extra(cx)),
            )
            .into_any_element()
    }

    fn render_content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if matches!(self.nav, Nav::Library | Nav::Favorites | Nav::Recent | Nav::Playlist(_)) {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .child(self.render_library(window, cx))
                .into_any_element();
        }
        let body = match self.nav {
            Nav::NowPlaying => self.render_now_playing(cx),
            Nav::Settings => self.render_settings(cx),
            Nav::Online => self.render_online(cx),
            Nav::Sources => self.render_sources(cx),
            Nav::Downloads => self.render_downloads(cx),
            _ => self.render_library(window, cx),
        };
        // ViewShell standard card: transparent header space + rounded-3xl glass.track-panel,
        // bottom padding pb-[86px] leaves room for the floating player capsule.
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .pt(px(8.0))
            .px(px(24.0))
            .pb(px(86.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .p(px(24.0))
                    .rounded(px(24.0))
                    .bg(self.theme.card_glass())
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }

    /// Original `PlayerBar.tsx` standard: floating rounded-[18px] 64px glass capsule
    /// positioned `bottom-0 right-0` with outer `px-6 pb-4 pt-1` and `left` following sidebar.
    fn render_player(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let track = self.current_track();
        // Borrow instead of deep-cloning the online track on every frame.
        let online = self.online_current.as_ref();
        let cover_path = if let Some(o) = &online {
            if !o.cover.is_empty() && std::path::Path::new(&o.cover).is_file() {
                Some(PathBuf::from(&o.cover))
            } else {
                None
            }
        } else {
            track.and_then(|tr| {
                (!tr.cover.is_empty() && std::path::Path::new(&tr.cover).is_file())
                    .then(|| PathBuf::from(&tr.cover))
            })
        };
        let (title, artist, liked, dur): (SharedString, SharedString, bool, u64) =
            if let Some(online) = &online {
                (
                    online.title.clone().into(),
                    online.artist.clone().into(),
                    self.online_liked.contains(&online.key()),
                    online.duration_ms.max(1),
                )
            } else {
                match track {
                    Some(tr) => (tr.title.clone(), tr.artist.clone(), tr.liked, tr.duration_ms),
                    None => (
                        SharedString::from("未在播放"),
                        SharedString::from(""),
                        false,
                        1,
                    ),
                }
            };
        let quality_badge: Option<String> = if online.is_some() {
            online.as_ref().map(|o| if o.vip { "VIP".into() } else { o.source.label().into() })
        } else {
            track.and_then(|tr| {
                if tr.quality.is_empty() {
                    None
                } else if tr.quality.chars().count() > 10 || tr.quality.contains("kHz") {
                    Some("Hi-Res".to_string())
                } else {
                    Some(tr.quality.to_string())
                }
            })
        };
        let has_media = online.is_some() || track.is_some();
        let progress = (self.progress_ms.min(dur) as f32 / dur as f32).clamp(0.0, 1.0);
        let progress_bounds = self.progress_bounds.clone();
        let lyrics_on = self.desktop_lyrics.visible();
        let speed_label = format!("{:.2}", self.speed)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
            + "x";
        let vol_icon = if self.volume <= 0.001 {
            "volume-x"
        } else if self.volume < 0.5 {
            "volume-1"
        } else {
            "volume-2"
        };

        let cover_el: AnyElement = if let Some(path) = cover_path {
            div()
                .size(px(44.0))
                .rounded(px(10.0))
                .overflow_hidden()
                .child(img(cover_thumb_path(&path)).size(px(44.0)).image_cache(&self.cover_cache).object_fit(ObjectFit::Cover))
                .into_any_element()
        } else {
            div()
                .size(px(44.0))
                .rounded(px(10.0))
                .bg(t.shade())
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.text_muted)
                .child(icon_svg(if has_media { "disc-3" } else { "play" }, 18.0, t.text_muted))
                .into_any_element()
        };

        div()
            .absolute()
            .bottom_0()
            .right_0()
            .left(if self.sidebar_open { px(236.0) } else { px(68.0) })
            .px(px(24.0))
            .pb(px(16.0))
            .pt(px(4.0))
            .child(
                div()
                    .h(px(64.0))
                    .w_full()
                    .rounded(px(18.0))
                    .flex()
                    .items_center()
                    .pl(px(20.0))
                    .pr(px(24.0))
                    .gap(px(16.0))
                    .bg(t.bar_bg())
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    // Left: cover + title/artist + like (w-[clamp(160px,23vw,260px)]).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .w(px(236.0))
                            .min_w(px(150.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("player-cover")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav = if this.nav == Nav::NowPlaying {
                                            Nav::Library
                                        } else {
                                            Nav::NowPlaying
                                        };
                                        cx.notify();
                                    }))
                                    .child(cover_el),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(3.0))
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.text)
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w(px(0.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(t.text_muted)
                                                    .truncate()
                                                    .child(artist),
                                            )
                                            .when(quality_badge.is_some(), |s| {
                                                s.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(t.accent_weak())
                                                        .text_color(t.accent_strong())
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(quality_badge.unwrap_or_default()),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pl-like")
                                    .size(px(30.0))
                                    .rounded(px(8.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if liked { rgba(0xe0533fff) } else { t.text_muted })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(online) = this.online_current.clone() {
                                            this.like_online_track(online);
                                        } else if let Some(i) = this.current {
                                            this.toggle_like(i);
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon_svg(if liked { "heart-fill" } else { "heart" }, 16.0, if liked { rgba(0xe0533fff) } else { t.text_muted })),
                            ),
                    )
                    // Center: transport row + Playhead slider (max-w-[540px]).
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("pl-shuffle")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(if self.shuffle { t.accent } else { t.text_secondary })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_shuffle(cx);
                                            }))
                                            .child(icon_svg("shuffle", 14.0, if self.shuffle { t.accent } else { t.text_secondary })),
                                    )
                                    .child(
                                        div()
                                            .id("pl-prev")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.text)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.prev_track();
                                                cx.notify();
                                            }))
                                            .child(icon_svg("skip-back-fill", 15.0, t.text)),
                                    )
                                    .child(
                                        div()
                                            .id("pl-back5")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.text_secondary)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.seek_to(this.progress_ms.saturating_sub(5_000));
                                                cx.notify();
                                            }))
                                            .child(icon_svg("rewind-fill", 15.0, t.text_secondary)),
                                    )
                                    .child(
                                        div()
                                            .id("pl-play")
                                            .size(px(38.0))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(linear_gradient(
                                                135.0,
                                                linear_color_stop(t.accent_strong(), 0.0),
                                                linear_color_stop(t.accent, 1.0),
                                            ))
                                            .text_color(t.accent_text)
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.92))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_play();
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .when(!self.playing, |s| s.ml(px(2.0)))
                                                    .child(icon_svg(if self.playing { "pause-fill" } else { "play-fill" }, 17.0, t.accent_text)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("pl-fwd5")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.text_secondary)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.seek_to(this.progress_ms.saturating_add(5_000));
                                                cx.notify();
                                            }))
                                            .child(icon_svg("fast-forward-fill", 15.0, t.text_secondary)),
                                    )
                                    .child(
                                        div()
                                            .id("pl-next")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.text)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.next_track(false);
                                                cx.notify();
                                            }))
                                            .child(icon_svg("skip-forward-fill", 15.0, t.text)),
                                    )
                                    .child(
                                        div()
                                            .id("pl-repeat")
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(if self.repeat || self.repeat_one { t.accent } else { t.text_secondary })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.shade_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.repeat_one {
                                                    this.repeat_one = false;
                                                    this.repeat = false;
                                                    this.show_toast("循环关闭".into());
                                                } else if this.repeat {
                                                    this.repeat = false;
                                                    this.repeat_one = true;
                                                    this.show_toast("单曲循环".into());
                                                } else {
                                                    this.repeat = true;
                                                    this.show_toast("列表循环".into());
                                                }
                                                cx.notify();
                                            }))
                                            .child(icon_svg(if self.repeat_one { "repeat-1" } else { "repeat" }, 14.0, if self.repeat || self.repeat_one { t.accent } else { t.text_secondary })),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(440.0))
                                    .max_w(px(540.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .w(px(34.0))
                                            .text_size(px(11.0))
                                            .text_color(t.text_muted)
                                            .text_align(gpui::TextAlign::Right)
                                            .child(format_time(self.progress_ms)),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .h(px(12.0))
                                            .flex()
                                            .items_center()
                                            .child(
                                                canvas(
                                                    move |bounds, _, _| progress_bounds.set(bounds),
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .size_full(),
                                            )
                                            .child(
                                                div()
                                                    .h(px(3.0))
                                                    .w_full()
                                                    .rounded_full()
                                                    .bg(t.shade_strong())
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(relative(progress))
                                                            .rounded_full()
                                                            .bg(t.accent),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("seek-hit")
                                                    .absolute()
                                                    .top_0()
                                                    .left_0()
                                                    .size_full()
                                                    .bg(rgba(0x00000001))
                                                    .occlude()
                                                    .cursor_pointer()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                                                            this.dragging_progress = true;
                                                            this.seek_from_x(event.position.x.as_f32());
                                                            cx.notify();
                                                        }),
                                                    )
                                                        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                                                        if this.dragging_progress {
                                                            if event.pressed_button != Some(MouseButton::Left) {
                                                                this.dragging_progress = false;
                                                                this.commit_pending_seek();
                                                            } else {
                                                                this.preview_seek_from_x(event.position.x.as_f32());
                                                            }
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .on_mouse_up(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.commit_pending_seek();
                                                            this.dragging_progress = false;
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .on_mouse_up_out(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.commit_pending_seek();
                                                            this.dragging_progress = false;
                                                            cx.notify();
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(34.0))
                                            .text_size(px(11.0))
                                            .text_color(t.text_muted)
                                            .text_align(gpui::TextAlign::Left)
                                            .child(format_time(dur)),
                                    ),
                            ),
                    )
                    // Right tools: 词 / speed / volume / timer / PiP / queue (gap-2, w-9 h-9).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .w(px(258.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("pl-lyrics")
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if lyrics_on { t.accent_weak() } else { rgba(0x00000000) })
                                    .text_color(if lyrics_on { t.accent } else { t.text_secondary })
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_desktop_lyrics(cx);
                                        cx.notify();
                                    }))
                                    .child("词"),
                            )
                            .child(
                                div()
                                    .id("pl-speed")
                                    .w(px(38.0))
                                    .h(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if (self.speed - 1.0).abs() > 0.001 { t.accent } else { t.text_secondary })
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cycle_speed();
                                        cx.notify();
                                    }))
                                    .child(speed_label),
                            )
                            .child(
                                div()
                                    .id("pl-vol")
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if self.vol_popover_open { t.accent_weak() } else { rgba(0x00000000) })
                                    .text_color(if self.vol_popover_open { t.accent } else { t.text_secondary })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.vol_popover_open = !this.vol_popover_open;
                                        this.sleep_menu_open = false;
                                        this.queue_open = false;
                                        this.dragging_volume = false;
                                        this.dragging_progress = false;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg(vol_icon, 15.0, if self.vol_popover_open { t.accent } else { t.text_secondary })),
                            )
                            .child(
                                div()
                                    .id("pl-sleep")
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if self.sleep_menu_open { t.accent_weak() } else { rgba(0x00000000) })
                                    .text_color(if self.sleep_menu_open || self.sleep_deadline.is_some() { t.accent } else { t.text_secondary })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.sleep_menu_open = !this.sleep_menu_open;
                                        this.vol_popover_open = false;
                                        this.queue_open = false;
                                        this.dragging_volume = false;
                                        this.dragging_progress = false;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("timer", 15.0, if self.sleep_menu_open || self.sleep_deadline.is_some() { t.accent } else { t.text_secondary })),
                            )
                            .child(
                                div()
                                    .id("pl-mini")
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(t.text_secondary)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_mini(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("picture-in-picture-2", 16.0, t.text_secondary)),
                            )
                            .child(
                                div()
                                    .id("pl-queue")
                                    .relative()
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if self.queue_open { t.accent_weak() } else { rgba(0x00000000) })
                                    .text_color(if self.queue_open { t.accent } else { t.text_secondary })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.queue_open = !this.queue_open;
                                        this.vol_popover_open = false;
                                        this.sleep_menu_open = false;
                                        this.dragging_volume = false;
                                        this.dragging_progress = false;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("list-music", 16.0, if self.queue_open { t.accent } else { t.text_secondary }))
                                    .when(self.queue.len() > 1, |s| {
                                        s.child(
                                            div()
                                                .absolute()
                                                .top(px(0.0))
                                                .right(px(-1.0))
                                                .text_size(px(9.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(t.accent)
                                                .child(if self.queue.len() > 99 { "99+".to_string() } else { self.queue.len().to_string() }),
                                        )
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Skin & appearance picker opened from the sidebar `皮肤` button (original SkinPicker modal).
    fn render_skin_picker_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let solid_card = gpui::Rgba { r: t.bg_elevated.r, g: t.bg_elevated.g, b: t.bg_elevated.b, a: 1.0 };
        // Original theme.ts ACCENTS presets (RGBA with ff alpha for gpui::rgba).
        const ACCENTS: [u32; 15] = [
            0xf0a24aff, 0xe8823fff, 0xe8674aff, 0xd94f6eff, 0xb04a8fff,
            0x8e6fd8ff, 0x6d6ee0ff, 0x3f8fd4ff, 0x3ba6c9ff, 0x3aa896ff,
            0x2f9e7fff, 0x7ba85fff, 0x8f9a4dff, 0x6b7280ff, 0xa83f55ff,
        ];

        let mut swatches: Vec<AnyElement> = Vec::new();
        for color in ACCENTS {
            let active = self.theme.accent_custom == Some(color);
            swatches.push(
                div()
                    .id(SharedString::from(format!("skin-acc-{color:08x}")))
                    .size(px(24.0))
                    .rounded_full()
                    .bg(rgba(color))
                    .border_2()
                    .border_color(if active { t.text } else { rgba(0x00000000) })
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_accent(Some(color));
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let mut skin_tiles: Vec<AnyElement> = Vec::new();
        for skin in Skin::ALL {
            let skin = skin;
            let (from, to) = skin.colors();
            let active = self.theme.skin == Some(skin) && self.custom_skin.is_none();
            let (bytes, format) = assets::skin_thumb_art(skin);
            let image = self.cached_image(&assets::skin_thumb_key(skin), format, bytes);
            skin_tiles.push(
                div()
                    .id(SharedString::from(format!("sp-skin-{}", skin.key())))
                    .w(px(138.0))
                    .h(px(64.0))
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .relative()
                    .flex_shrink_0()
                    .border_2()
                    .border_color(if active { t.accent } else { t.border })
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgba(from), 0.0),
                        linear_color_stop(rgba(to), 1.0),
                    ))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_skin(Some(skin));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .child(img(ImageSource::Image(image)).size_full().object_fit(ObjectFit::Cover)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .px(px(8.0))
                            .py(px(4.0))
                            .bg(rgba(0x00000066))
                            .text_size(px(11.0))
                            .text_color(rgba(0xffffffee))
                            .child(skin.label()),
                    )
                    .into_any_element(),
            );
        }

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x00000066))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.skin_picker_open = false;
                this.focus_handle.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(660.0))
                    .p(px(20.0))
                    .rounded(px(16.0))
                    .bg(solid_card)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(17.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text)
                                    .child(icon_svg("palette", 18.0, t.accent))
                                    .child("皮肤与外观"),
                            )
                            .child(
                                div()
                                    .id("skin-picker-close")
                                    .size(px(30.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.skin_picker_open = false;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("x", 15.0, t.text_muted)),
                            ),
                    )
                    .child(
                        div()
                            .id("skin-picker-scroll")
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .max_h(px(430.0))
                            .overflow_y_scroll()
                            .pr(px(4.0))
                            // Style + light/dark.
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("界面风格"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .children(ThemeStyle::ALL.iter().map(|style| {
                                                let style = *style;
                                                div()
                                                    .id(SharedString::from(format!("sp-style-{}", style.label())))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_theme_style(style);
                                                        cx.notify();
                                                    }))
                                                    .child(ui::chip(style.label(), t, self.theme.style == style))
                                            }))
                                            .child(
                                                div()
                                                    .id("sp-toggle-kind")
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.theme = this.theme.toggle();
                                                        this.theme.save();
                                                        cx.notify();
                                                    }))
                                                    .child(ui::chip(
                                                        if self.theme.kind == ThemeKind::Dark { "深色模式" } else { "浅色模式" },
                                                        t,
                                                        false,
                                                    )),
                                            ),
                                    ),
                            )
                            .child(ui::divider(t))
                            // Accent swatches.
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("主题色"))
                                            .child(
                                                div()
                                                    .id("sp-acc-reset")
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .text_size(px(11.5))
                                                    .text_color(if self.theme.accent_custom.is_none() { t.accent_strong() } else { t.text_muted })
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(t.shade_hover()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.set_accent(None);
                                                        cx.notify();
                                                    }))
                                                    .child("默认琥珀"),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap(px(10.0)).children(swatches)),
                            )
                            .child(ui::divider(t))
                            // Skins.
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(div().text_size(px(13.0)).text_color(t.text_secondary).child("皮肤壁纸"))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(
                                                        div()
                                                            .id("sp-skin-none")
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.set_skin(None);
                                                                cx.notify();
                                                            }))
                                                            .child(ui::chip("无皮肤", t, self.theme.skin.is_none() && self.custom_skin.is_none())),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("sp-skin-fx")
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.toggle_skin_fx();
                                                                cx.notify();
                                                            }))
                                                            .child(ui::chip(if self.fx_enabled { "音频律动：开" } else { "音频律动：关" }, t, self.fx_enabled)),
                                                    ),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap(px(10.0)).children(skin_tiles))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(div().mr(px(4.0)).text_size(px(12.0)).text_color(t.text_muted).child("皮肤不透明度"))
                                                    .children([40u8, 60, 70, 85, 100].iter().map(|opacity| {
                                                        let value = *opacity;
                                                        div()
                                                            .id(SharedString::from(format!("sp-opacity-{value}")))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.set_skin_opacity(value);
                                                                cx.notify();
                                                            }))
                                                            .child(ui::chip(format!("{value}%"), t, self.skin_opacity == value))
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        ui::button("sp-custom", "自定义图片", t, ui::ButtonKind::Secondary)
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.choose_custom_skin(cx);
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .when(self.custom_skin.is_some(), |s| {
                                                        s.child(
                                                            ui::button("sp-custom-clear", "清除图片", t, ui::ButtonKind::Ghost)
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.clear_custom_skin();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                    }),
                                            ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_quick_search_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let solid_card = gpui::Rgba { r: t.bg_elevated.r, g: t.bg_elevated.g, b: t.bg_elevated.b, a: 1.0 };
        let q = self.quick_search_query.trim().to_lowercase();
        let q_display = self.quick_search_query.trim().to_string();
        let mut matches: Vec<(usize, SharedString, SharedString)> = Vec::new();
        for (index, track) in self.data.tracks.iter().enumerate() {
            if track.missing {
                continue;
            }
            if q.is_empty()
                || track.title.to_lowercase().contains(&q)
                || track.artist.to_lowercase().contains(&q)
                || track.album.to_lowercase().contains(&q)
            {
                matches.push((index, track.title.clone(), track.artist.clone()));
                if matches.len() >= 8 {
                    break;
                }
            }
        }
        let list: AnyElement = if matches.is_empty() {
            div()
                .py(px(26.0))
                .flex()
                .justify_center()
                .text_size(px(12.5))
                .text_color(t.text_muted)
                .child("本地曲库中未找到匹配曲目")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .p(px(6.0))
                .children(matches.into_iter().map(|(index, title, artist)| {
                    div()
                        .id(SharedString::from(format!("qs-hit-{index}")))
                        .h(px(44.0))
                        .px(px(12.0))
                        .rounded(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.shade_hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.play_index(index);
                            this.quick_search_open = false;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }))
                        .child(div().text_color(t.accent).child(icon_svg("music-4", 15.0, t.accent)))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(13.0)).text_color(t.text).truncate().child(title))
                                .child(div().text_size(px(11.0)).text_color(t.text_muted).truncate().child(artist)),
                        )
                        .child(div().text_size(px(11.0)).text_color(t.accent_strong()).child("播放"))
                }))
                .into_any_element()
        };

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x00000055))
            .occlude()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(84.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.quick_search_open = false;
                this.focus_handle.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(580.0))
                    .rounded(px(16.0))
                    .bg(solid_card)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .overflow_hidden()
                    .occlude()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(52.0))
                            .px(px(16.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .border_b_1()
                            .border_color(t.border)
                            .child(icon_svg("search", 16.0, t.accent))
                            .child(div().flex_1().min_w(px(0.0)).child(self.quick_search.clone()))
                            .child(
                                div()
                                    .id("qs-close")
                                    .size(px(28.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.quick_search_open = false;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("x", 14.0, t.text_muted)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(16.0))
                            .pt(px(10.0))
                            .pb(px(2.0))
                            .text_size(px(11.0))
                            .text_color(t.text_muted)
                            .child(if q_display.is_empty() { "本地曲库".to_string() } else { format!("本地匹配（最多显示 8 首）") }),
                    )
                    .child(list)
                    .child(
                        div()
                            .px(px(14.0))
                            .py(px(10.0))
                            .bg(t.shade())
                            .border_t_1()
                            .border_color(t.border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(11.0)).text_color(t.text_muted).child("点击或 Enter 播放首个结果 · Esc 关闭"))
                            .child(
                                div()
                                    .id("qs-online")
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(t.accent_weak())
                                    .text_color(t.accent_strong())
                                    .text_size(px(12.0))
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.85))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let q = this.quick_search_query.trim().to_string();
                                        this.quick_search_open = false;
                                        this.nav = Nav::Online;
                                        this.online_bootstrapped = true;
                                        this.online_section = OnlineSection::Search;
                                        if !q.is_empty() {
                                            this.online_query = q.clone();
                                            this.online_search.update(cx, |input, cx| {
                                                input.set_text(&q, window, cx);
                                            });
                                            this.run_online_search();
                                        }
                                        this.online_search.read(cx).handle().focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("cloud", 13.0, t.accent_strong()))
                                    .child(if q_display.is_empty() { "前往在线曲库".to_string() } else { format!("在线搜索「{q_display}」") }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_new_playlist_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let solid_card = gpui::Rgba { r: t.bg_elevated.r, g: t.bg_elevated.g, b: t.bg_elevated.b, a: 1.0 };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x00000055))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.new_playlist_open = false;
                this.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
                this.focus_handle.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(380.0))
                    .p(px(20.0))
                    .rounded(px(16.0))
                    .bg(solid_card)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(div().text_size(px(16.0)).font_weight(FontWeight::BOLD).text_color(t.text).child("新建歌单"))
                    .child(
                        div()
                            .h(px(38.0))
                            .px(px(10.0))
                            .rounded(px(10.0))
                            .bg(t.shade())
                            .border_1()
                            .border_color(t.border)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w(px(0.0)).child(self.playlist_input.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ui::button("np-cancel", "取消", t, ui::ButtonKind::Ghost)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_playlist_open = false;
                                        this.playlist_input.update(cx, |input, cx| input.set_text("", window, cx));
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("np-create", "创建", t, ui::ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let name = this.playlist_input.read(cx).text().to_string();
                                        this.create_playlist_named(&name, window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_queue_row(
        &self,
        pos: usize,
        id: i64,
        title: SharedString,
        duration: String,
        current_id: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let drag_title = title.clone();
        div()
            .id(SharedString::from(format!("q-row-{pos}")))
            .on_drop(cx.listener(move |this, from: &usize, _, cx| {
                this.queue_reorder(*from, pos);
                cx.notify();
            }))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .h(px(34.0))
            .px(px(4.0))
            .rounded(t.r_sm())
            .text_size(px(12.0))
            .text_color(if current_id == Some(id) { t.accent } else { t.text_secondary })
            .child(
                div()
                    .id(SharedString::from(format!("q-drag-{pos}")))
                    .w(px(20.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(gpui::CursorStyle::OpenHand)
                    .text_color(t.text_muted)
                    .on_drag(pos, move |_, _, _, cx| {
                        cx.new(|_| QueueDragGhost {
                            title: drag_title.clone(),
                        })
                    })
                    .child("⋮⋮"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("q-play-{pos}")))
                    .flex_1()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_queue_pos(pos);
                        cx.notify();
                    }))
                    .child(title),
            )
            .child(
                ui::icon_button(SharedString::from(format!("q-up-{pos}")), "↑", t, false, 20.0, 10.0)
                    .occlude()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.queue_move(pos, -1);
                        this.focus_handle.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(
                ui::icon_button(SharedString::from(format!("q-down-{pos}")), "↓", t, false, 20.0, 10.0)
                    .occlude()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.queue_move(pos, 1);
                        this.focus_handle.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(
                ui::icon_button(SharedString::from(format!("q-del-{pos}")), "✕", t, false, 20.0, 10.0)
                    .occlude()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.queue_remove(pos);
                        this.focus_handle.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(38.0))
                    .flex_shrink_0()
                    .text_align(gpui::TextAlign::Right)
                    .child(duration),
            )
            .into_any_element()
    }

    fn render_overlays(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut root = div().absolute().top_0().left_0().size_full();
        if let Some(qr) = self.render_online_qr_modal(cx) {
            root = root.child(qr);
        }
        for element in self.render_extra_modals(cx) {
            root = root.child(element);
        }
        if let Some((message, _)) = &self.toast {
            root = root.child(deferred(toast_overlay(t, message.clone())).priority(70));
        }
        if self.vol_popover_open || self.sleep_menu_open || self.queue_open {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom(px(84.0))
                        .bg(rgba(0x00000001))
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.vol_popover_open = false;
                                this.sleep_menu_open = false;
                                this.queue_open = false;
                                this.dragging_volume = false;
                                this.dragging_progress = false;
                                this.focus_handle.focus(window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .priority(59),
            );
        }
        if self.vol_popover_open {
            let volume_bounds = self.volume_bounds.clone();
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .bottom(px(88.0))
                        .right(px(88.0))
                        .w(px(220.0))
                        .p(px(14.0))
                        .rounded(px(14.0))
                        .bg(gpui::Rgba { r: t.bar_bg().r, g: t.bar_bg().g, b: t.bar_bg().b, a: 1.0 })
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(px(12.5)).text_color(t.text).child("音量"))
                                .child(div().text_size(px(11.5)).text_color(t.text_muted).child(format!("{}%", (self.volume * 100.0).round() as u32))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .id("vol-mute")
                                        .size(px(28.0))
                                        .rounded(px(8.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(t.text_secondary)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.shade_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.volume > 0.001 {
                                                this.last_volume = this.volume;
                                                this.change_volume(0.0);
                                            } else {
                                                this.change_volume(this.last_volume.max(0.05));
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon_svg(if self.volume <= 0.001 { "volume-x" } else { "volume-2" }, 15.0, t.text_secondary)),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .h(px(16.0))
                                        .flex()
                                        .items_center()
                                        .child(
                                            canvas(
                                                move |bounds, _, _| volume_bounds.set(bounds),
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_full(),
                                        )
                                        .child(
                                            div()
                                                .h(px(4.0))
                                                .w_full()
                                                .rounded_full()
                                                .bg(t.shade_strong())
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(relative(self.volume))
                                                        .rounded_full()
                                                        .bg(t.accent),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("volume-hit")
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .size_full()
                                                .bg(rgba(0x00000001))
                                                .occlude()
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                                                        this.dragging_volume = true;
                                                        this.volume_from_x(event.position.x.as_f32());
                                                        cx.notify();
                                                    }),
                                                )
                                                .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                                                    if this.dragging_volume {
                                                        if event.pressed_button != Some(MouseButton::Left) {
                                                            this.dragging_volume = false;
                                                        } else {
                                                            this.volume_from_x(event.position.x.as_f32());
                                                        }
                                                        cx.notify();
                                                    }
                                                }))
                                                .on_mouse_up(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.dragging_volume = false;
                                                        cx.notify();
                                                    }),
                                                )
                                                .on_mouse_up_out(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.dragging_volume = false;
                                                        cx.notify();
                                                    }),
                                                ),
                                        ),
                                ),
                        ),
                )
                .priority(62),
            );
        }
        if self.sleep_menu_open {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .bottom(px(88.0))
                        .right(px(110.0))
                        .child(
                            ui::card(t)
                                .occlude()
                                .w(px(200.0))
                                .p(px(12.0))
                                .gap_2()
                                .child(div().text_size(px(13.0)).text_color(t.text).child("睡眠定时"))
                                .child(ui::button("sleep-15", "15 分钟", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| { this.set_sleep(15); this.focus_handle.focus(window, cx); cx.notify(); })))
                                .child(ui::button("sleep-30", "30 分钟", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| { this.set_sleep(30); this.focus_handle.focus(window, cx); cx.notify(); })))
                                .child(ui::button("sleep-60", "60 分钟", t, ui::ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| { this.set_sleep(60); this.focus_handle.focus(window, cx); cx.notify(); })))
                                .child(ui::button("sleep-off", "取消定时", t, ui::ButtonKind::Secondary).on_click(cx.listener(|this, _, window, cx| { this.set_sleep(0); this.focus_handle.focus(window, cx); cx.notify(); }))),
                        ),
                )
                .priority(61),
            );
        }
        if self.queue_open {
            let items = self.queue_items();
            let count = items.len();
            let list_h = (count.clamp(1, 10) as f32 * 34.0).max(40.0);
            let queue_body: AnyElement = if count == 0 {
                div()
                    .h(px(60.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child("播放队列暂无曲目")
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .h(px(list_h))
                    .child(
                        uniform_list(
                            "queue-list",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let current_id = this.current_track().map(|track| track.id);
                                range
                                    .map(|pos| {
                                        let (id, title, duration) = items[pos].clone();
                                        this.render_queue_row(pos, id, title, duration, current_id, cx)
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .w_full()
                        .h_full(),
                    )
                    .into_any_element()
            };
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .bottom(px(88.0))
                        .right(px(24.0))
                        .child(
                            ui::card(t)
                                .occlude()
                                .w(px(340.0))
                                .max_h(px(420.0))
                                .p(px(12.0))
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .text_color(t.text)
                                                .child(format!("{} · {} 首", "队列", self.queue.len())),
                                        )
                                        .child(
                                            div()
                                                .id("queue-close")
                                                .text_size(px(14.0))
                                                .text_color(t.text_muted)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.queue_open = false;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                }))
                                                .child("✕"),
                                        ),
                                )
                                .child(queue_body),
                        ),
                )
                .priority(60),
            );
        }
        if let Some(ids) = self.delete_confirm.clone() {
            let count = ids.len();
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(rgba(0x00000066))
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            this.delete_confirm = None;
                            this.focus_handle.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(
                            ui::modal_card(t, 420.0, "删除曲目".into())
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(t.text_secondary)
                                        .child(format!("将删除 {count} 首曲目及其本地文件，且不可恢复。")),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(t.text_muted)
                                        .child("如果其中一首正在播放，会先停止播放再删除。"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            ui::button("del-cancel", "取消", t, ui::ButtonKind::Ghost)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.delete_confirm = None;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            ui::button("del-confirm", "删除", t, ui::ButtonKind::Secondary)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.delete_confirm = None;
                                                    this.focus_handle.focus(window, cx);
                                                    if let Some(core) = &this.core {
                                                        core.delete_tracks_async(ids.clone());
                                                    } else {
                                                        let before = this.data.tracks.len();
                                                        this.data.tracks.retain(|tr| !ids.contains(&tr.id));
                                                        if this.data.tracks.len() != before {
                                                            this.data_rev += 1;
                                                            this.show_toast(format!("已从演示列表移除 {} 首（未删除文件）", before - this.data.tracks.len()).into());
                                                        } else {
                                                            this.show_toast("演示模式不会删除文件".into());
                                                        }
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
                .priority(80),
            );
        }
        if let Some(info) = self.update_info.clone() {
            let url = info.asset_url.clone().unwrap_or_default();
            let can_install = info.can_install;
            let mut card = ui::modal_card(t, 520.0, format!("发现新版本 {}", info.version).into())
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(t.text_muted)
                        .child(format!("发布时间：{}", info.published_at)),
                )
                .child(
                    div()
                        .max_h(px(220.0))
                        .overflow_hidden()
                        .text_size(px(12.5))
                        .text_color(t.text_secondary)
                        .child(info.notes.clone()),
                );
            if self.update_downloading || self.update_downloaded.is_some() {
                let label = if self.update_downloaded.is_some() {
                    "下载完成，验签通过".to_string()
                } else {
                    format!("正在下载更新… {}%", (self.update_progress * 100.0).round() as u32)
                };
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .child(label),
                        )
                        .child(
                            div()
                                .w(px(460.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(t.border)
                                .child(
                                    div()
                                        .w(px(460.0 * self.update_progress))
                                        .h_full()
                                        .rounded_full()
                                        .bg(t.accent),
                                ),
                        ),
                );
            }
            if let Some(err) = self.update_error.clone() {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgba(0xf87171ff))
                        .child(err),
                );
            }
            let mut actions = div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    ui::button("upd-later", "稍后", t, ui::ButtonKind::Ghost).on_click(
                        cx.listener(|this, _, window, cx| {
                            if this.update_downloading {
                                if let Some(core) = &this.core {
                                    core.cancel_update_download();
                                }
                                this.update_downloading = false;
                            }
                            this.update_info = None;
                            this.update_error = None;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }),
                    ),
                );
            if can_install {
                if let Some(path) = self.update_downloaded.clone() {
                    actions = actions.child(
                        ui::button("upd-install", "安装并重启", t, ui::ButtonKind::Primary)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.install_update_async(path.clone());
                                    this.show_toast("正在准备安装更新…".into());
                                }
                                cx.notify();
                            })),
                    );
                } else if self.update_downloading {
                    actions = actions.child(
                        ui::button("upd-cancel", "取消下载", t, ui::ButtonKind::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.cancel_update_download();
                                }
                                this.update_downloading = false;
                                this.show_toast("已取消更新下载".into());
                                cx.notify();
                            })),
                    );
                } else {
                    actions = actions.child(
                        ui::button("upd-download", "下载更新", t, ui::ButtonKind::Primary)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    this.update_downloading = true;
                                    this.update_progress = 0.0;
                                    this.update_error = None;
                                    core.download_update_async(info.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
            } else {
                actions = actions.child(
                    ui::button("upd-open", "打开下载页", t, ui::ButtonKind::Secondary).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if !url.is_empty() {
                                cx.open_url(&url);
                            }
                            this.update_info = None;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }),
                    ),
                );
            }
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(rgba(0x00000066))
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if this.update_downloading {
                                if let Some(core) = &this.core {
                                    core.cancel_update_download();
                                }
                                this.update_downloading = false;
                            }
                            this.update_info = None;
                            this.update_error = None;
                            this.focus_handle.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(card.child(actions)),
                )
                .priority(82),
            );
        }
        if self.import_modal {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(rgba(0x00000066))
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            this.import_modal = false;
                            this.focus_handle.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(
                            ui::modal_card(t, 420.0, "导入".into())
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(t.text_secondary)
                                        .child("选择音乐文件夹后会自动扫描并加入曲库（支持 mp3 / flac / m4a / wav / ogg 等）。"),
                                )
                                .when(self.data.demo, |this| {
                                    this.child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(t.text_muted)
                                            .child("当前为 Demo 模式，重新以普通模式启动后导入会写入本地曲库。"),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            ui::button("modal-close", "关闭", t, ui::ButtonKind::Ghost)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.import_modal = false;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            ui::button("modal-rescan", "重新扫描", t, ui::ButtonKind::Secondary)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if let Some(core) = &this.core {
                                                        core.rescan();
                                                        this.scan = Some(ScanState { done: 0, total: 0, active: true });
                                                        this.show_toast("已开始重新扫描".into());
                                                    }
                                                    this.import_modal = false;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            ui::button("modal-pick", "选择文件夹", t, ui::ButtonKind::Primary)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.pick_library_folder(cx);
                                                    this.import_modal = false;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
                .priority(80),
            );
        }
        if let Some(tag) = &self.tag_modal {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(rgba(0x00000066))
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            this.tag_modal = None;
                            this.focus_handle.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(
                            ui::modal_card(t, 420.0, "编辑标签".into())
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(div().text_size(px(11.5)).text_color(t.text_muted).child("标题"))
                                        .child(tag.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(div().text_size(px(11.5)).text_color(t.text_muted).child("歌手"))
                                        .child(tag.artist.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(div().text_size(px(11.5)).text_color(t.text_muted).child("专辑"))
                                        .child(tag.album.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            ui::button("tag-cancel", "关闭", t, ui::ButtonKind::Ghost)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.tag_modal = None;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            ui::button("tag-save", "保存标签", t, ui::ButtonKind::Primary)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let Some(tag) = &this.tag_modal else {
                                                        return;
                                                    };
                                                    let title = tag.title.read(cx).text().trim().to_string();
                                                    let artist = tag.artist.read(cx).text().trim().to_string();
                                                    let album = tag.album.read(cx).text().trim().to_string();
                                                    if title.is_empty() {
                                                        this.show_toast("标题不能为空".into());
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let req = rgmusic_core::api::UpdateTrackTagsReq {
                                                        id: tag.id,
                                                        title,
                                                        artist,
                                                        album,
                                                        album_artist: tag.album_artist.clone(),
                                                        track_no: tag.track_no,
                                                        year: tag.year,
                                                    };
                                                    if let Some(core) = &this.core {
                                                        core.update_tags_async(req);
                                                    }
                                                    this.tag_modal = None;
                                                    this.focus_handle.focus(window, cx);
                                                    this.show_toast("正在写入标签…".into());
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
                .priority(85),
            );
        }
        if self.skin_picker_open {
            root = root.child(
                deferred(self.render_skin_picker_modal(cx)).priority(76),
            );
        }
        if self.quick_search_open {
            root = root.child(
                deferred(self.render_quick_search_modal(cx)).priority(88),
            );
        }
        if self.new_playlist_open {
            root = root.child(
                deferred(self.render_new_playlist_modal(cx)).priority(89),
            );
        }
        if let Some(track_id) = self.context_menu {
            if let Some(track_index) = self.data.tracks.iter().position(|tr| tr.id == track_id) {
                let pos = self.context_menu_pos;
                let solid_panel = gpui::Rgba {
                    r: t.bg_elevated.r,
                    g: t.bg_elevated.g,
                    b: t.bg_elevated.b,
                    a: 1.0,
                };
                let panel = ui::menu_panel(t, 184.0)
                    .bg(solid_panel)
                    .occlude()
                    .child(
                        ui::menu_item("cm-play", "播放", t, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.play_index(track_index);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-next", "下一首播放", t, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.queue_play_next(track_id) {
                                    this.show_toast("将在当前曲目后优先播放".into());
                                } else {
                                    this.show_toast("当前正在播放该曲目".into());
                                }
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-queue", "加入队列", t, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.queue.contains(&track_id) {
                                    this.queue.push(track_id);
                                }
                                this.rebuild_shuffle_order();
                                this.show_toast("已加入播放队列".into());
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .child(ui::divider(t))
                    .child(
                        ui::menu_item("cm-like", "喜欢", t, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_like(track_index);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-tags", "编辑标签", t, false)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_tag_editor(track_index, window, cx);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .child(ui::divider(t))
                    .child(
                        ui::menu_item("cm-delete", "删除曲目（含文件）", t, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_confirm = Some(vec![track_id]);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    );
                root = root.child(
                    deferred(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            // Intentionally Normal hitbox behavior (no `.occlude()`): the panel itself
                            // is `.occlude()` and blocks this backdrop's hover. Outside the panel,
                            // right-clicks fall through to the underlying row after we clear the old
                            // menu, repositioning directly onto the right-clicked track.
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                this.context_menu = None;
                                this.focus_handle.focus(window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                                this.context_menu = None;
                                cx.notify();
                            }))
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.context_menu = None;
                                cx.notify();
                            }))
                            .child(
                                anchored()
                                    .position(pos)
                                    .anchor(Anchor::TopLeft)
                                    .snap_to_window_with_margin(px(8.0))
                                    .child(panel),
                            ),
                    )
                    .priority(95),
                );
            }
        }
        root.into_any_element()
    }
}

fn format_time(ms: u64) -> String {
    let total = ms / 1000;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// Compact M:SS form used by the original mini player time readout.
fn format_time_compact(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

/// Lucide SVG icon using GPUI's alpha-mask tinting (inherits parent `text_color`).
/// Map a cached 600px cover JPEG to its pre-generated 160px `_s.jpg` thumbnail
/// when present, falling back to the original path so playback/big views are unaffected.
fn cover_thumb_path(cover: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    let p = cover.as_ref();
    let candidate = p
        .file_name()
        .and_then(|n| n.to_str())
        .map(|name| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".jpg") && !lower.ends_with("_s.jpg")
        })
        .unwrap_or(false);
    if candidate {
        if let (Some(stem), Some(parent)) = (p.file_stem(), p.parent()) {
            let small = parent.join(format!("{}_s.jpg", stem.to_string_lossy()));
            if small.is_file() {
                return small;
            }
        }
    }
    p.to_path_buf()
}

fn toast_overlay(t: Theme, message: SharedString) -> gpui::Div {
    div()
        .absolute()
        .bottom(px(104.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(ui::toast(t, message))
}

fn icon_svg(name: &str, size: f32, color: gpui::Rgba) -> AnyElement {
    svg().data(assets::icon(name)).size(px(size)).text_color(color).into_any_element()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl MainWindow {
    /// Window-level slider drag tracker & release guard. Registered via a
    /// non-interactive canvas paint closure (no hitbox, never blocks clicks),
    /// independent of child hitbox hover so releasing outside the slider
    /// rectangle or even outside the OS window always ends the drag.
    fn slider_drag_guard(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event({
                    let weak = weak.clone();
                    move |event: &gpui::MouseMoveEvent, phase: gpui::DispatchPhase, _window, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let _ = weak.update(cx, |this, cx| {
                            if event.pressed_button != Some(MouseButton::Left) {
                                if this.dragging_progress || this.dragging_volume {
                                    this.commit_pending_seek();
                                    this.dragging_progress = false;
                                    this.dragging_volume = false;
                                    cx.notify();
                                }
                                return;
                            }
                            if this.dragging_progress {
                                this.preview_seek_from_x(event.position.x.as_f32());
                                cx.notify();
                            }
                            if this.dragging_volume {
                                this.volume_from_x(event.position.x.as_f32());
                                cx.notify();
                            }
                        });
                    }
                });
                window.on_mouse_event({
                    let weak = weak.clone();
                    move |event: &gpui::MouseUpEvent, phase: gpui::DispatchPhase, _window, cx| {
                        if phase != gpui::DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                        {
                            return;
                        }
                        let _ = weak.update(cx, |this, cx| {
                            if this.dragging_progress || this.dragging_volume {
                                this.commit_pending_seek();
                                this.dragging_progress = false;
                                this.dragging_volume = false;
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn render_mini(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let progress_bounds = self.progress_bounds.clone();
        let track = self.current_track();
        let online = self.online_current.as_ref();
        let has_media = online.is_some() || track.is_some();
        let title: SharedString = online
            .map(|o| o.title.clone().into())
            .or_else(|| track.map(|tr| tr.title.clone()))
            .unwrap_or_else(|| SharedString::from("RGmusic"));
        let artist: SharedString = online
            .map(|o| o.artist.clone().into())
            .or_else(|| track.map(|tr| tr.artist.clone()))
            .unwrap_or_default();
        let liked = online
            .map(|o| self.online_liked.contains(&o.key()))
            .or_else(|| track.map(|tr| tr.liked))
            .unwrap_or(false);
        let cover_path = if let Some(o) = online {
            (!o.cover.is_empty() && std::path::Path::new(&o.cover).is_file())
                .then(|| PathBuf::from(&o.cover))
        } else {
            track.and_then(|tr| {
                (!tr.cover.is_empty() && std::path::Path::new(&tr.cover).is_file())
                    .then(|| PathBuf::from(&tr.cover))
            })
        };
        let quality_badge = online
            .map(|o| {
                if o.vip {
                    "VIP".to_string()
                } else {
                    o.source.label().into()
                }
            })
            .or_else(|| {
                track.and_then(|tr| (!tr.quality.is_empty()).then(|| tr.quality.to_string()))
            });
        let duration = self.current_duration();
        let progress = if duration == 0 {
            0.0
        } else {
            (self.progress_ms as f32 / duration as f32).clamp(0.0, 1.0)
        };
        let lyric = self.current_lyric_line();
        let lyric_text = if lyric.is_empty() {
            title.to_string()
        } else {
            lyric.to_string()
        };
        let time_label = format!(
            "{} / {}",
            format_time_compact(self.progress_ms),
            format_time_compact(duration),
        );
        let like_color = if liked { rgba(0xe0533fff) } else { t.text_muted };

        // Only the cover/info blocks are drag handles. A full-width transparent
        // drag layer would register as the OS caption and swallow clicks on the
        // pin/restore/close buttons (and double-click maximize the mini window).
        let cover_el: AnyElement = if let Some(path) = cover_path {
            div()
                .size(px(50.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .child(
                    img(cover_thumb_path(&path))
                        .size(px(50.0))
                        .image_cache(&self.cover_cache)
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else {
            div()
                .size(px(50.0))
                .rounded(px(6.0))
                .bg(t.shade())
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(
                    if has_media { "disc-3" } else { "play" },
                    20.0,
                    t.text_muted,
                ))
                .into_any_element()
        };

        let mini_button = |id: &'static str, name: &str, size: f32, color| {
            div()
                .id(id)
                .size(px(18.0))
                .rounded(px(4.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(t.shade_hover()))
                .child(icon_svg(name, size, color))
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(t.mini_surface())
            .border_1()
            .border_color(t.border)
            .text_color(t.text)
            // Upper row: cover + title/artist/quality + transport + window actions.
            .child(
                div()
                    .relative()
                    .h(px(78.0))
                    .w_full()
                    .child(
                        with_window_drag(
                            div()
                                .id("mini-drag-cover")
                                .absolute()
                                .top(px(14.0))
                                .left(px(10.0))
                                .child(cover_el),
                        ),
                    )
                    .child(
                        with_window_drag(
                            div()
                                .id("mini-drag-info")
                                .absolute()
                                .top(px(14.0))
                                .left(px(68.0))
                                .w(px(156.0))
                                .h(px(50.0))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.text)
                                        .truncate()
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w(px(0.0))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(artist),
                                        )
                                        .when(quality_badge.is_some(), |s| {
                                            s.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(3.0))
                                                    .bg(t.accent_weak())
                                                    .text_color(t.accent_strong())
                                                    .text_size(px(9.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(quality_badge.unwrap_or_default()),
                                            )
                                        }),
                                ),
                        ),
                    )
                    // Top-right window actions: pin, restore, close.
                    .child(
                        div()
                            .absolute()
                            .top(px(16.0))
                            .right(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(
                                mini_button(
                                    "mini-pin",
                                    "pin",
                                    12.0,
                                    if self.mini_pinned { t.accent } else { t.text_muted },
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let hwnd = window_hwnd(window);
                                    let next = !this.mini_pinned;
                                    this.mini_pinned = next;
                                    #[cfg(windows)]
                                    {
                                        // SetWindowPos pumps messages; never call inside App borrow.
                                        cx.spawn(async move |_this, _cx| {
                                            rgmusic_platform::win::set_window_topmost(hwnd, next);
                                        })
                                        .detach();
                                    }
                                    #[cfg(not(windows))]
                                    {
                                        let _ = hwnd;
                                        this.show_toast("窗口置顶仅在 Windows 平台支持".into());
                                    }
                                    cx.notify();
                                })),
                            )
                            .child(
                                mini_button("mini-restore", "maximize-2", 12.0, t.text_muted)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_mini(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                mini_button("mini-close", "x", 13.0, t.text_muted)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.on_window_close_requested(window, cx) {
                                            cx.quit();
                                        } else {
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    // Lower-right transport: like, prev, play, next.
                    .child(
                        div()
                            .absolute()
                            .top(px(42.0))
                            .right(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                mini_button(
                                    "mini-like",
                                    if liked { "heart-fill" } else { "heart" },
                                    14.0,
                                    like_color,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(online) = this.online_current.clone() {
                                        this.like_online_track(online);
                                    } else if let Some(i) = this.current {
                                        this.toggle_like(i);
                                    }
                                    cx.notify();
                                })),
                            )
                            .child(
                                mini_button("mini-prev", "skip-back-fill", 14.0, t.text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prev_track();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("mini-play")
                                    .size(px(34.0))
                                    .rounded_full()
                                    .bg(t.accent)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(t.accent_text)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_play();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .when(!self.playing, |s| s.ml(px(2.0)))
                                            .child(icon_svg(
                                                if self.playing { "pause-fill" } else { "play-fill" },
                                                15.0,
                                                t.accent_text,
                                            )),
                                    ),
                            )
                            .child(
                                mini_button("mini-next", "skip-forward-fill", 14.0, t.text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.next_track(false);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Lyric / time strip.
            .child(
                div()
                    .relative()
                    .ml(px(13.0))
                    .mr(px(13.0))
                    .mt(px(4.0))
                    .h(px(24.0))
                    .rounded(px(4.0))
                    .bg(t.mini_lyric_bg())
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon_svg("music-2", 12.0, t.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .text_color(t.text_secondary)
                            .truncate()
                            .child(lyric_text),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.0))
                            .text_color(t.text_muted)
                            .child(time_label),
                    ),
            )
            // Hairline progress bar pinned to the bottom edge, with a taller
            // transparent hitbox so dragging remains comfortable.
            .child(
                div()
                    .absolute()
                    .bottom(px(1.0))
                    .left(px(4.0))
                    .right(px(4.0))
                    .h(px(3.0))
                    .rounded_full()
                    .bg(rgba(0xe2e5ebff))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded_full()
                            .bg(t.accent),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(4.0))
                    .right(px(4.0))
                    .h(px(12.0))
                    .child(
                        canvas(
                            move |bounds, _, _| progress_bounds.set(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .child(
                        div()
                            .id("mini-seek-hit")
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .bg(rgba(0x00000001))
                            .occlude()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                                    this.dragging_progress = true;
                                    this.seek_from_x(event.position.x.as_f32());
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(
                                |this, event: &gpui::MouseMoveEvent, _, cx| {
                                    if this.dragging_progress {
                                        if event.pressed_button != Some(MouseButton::Left) {
                                            this.dragging_progress = false;
                                            this.commit_pending_seek();
                                        } else {
                                            this.preview_seek_from_x(event.position.x.as_f32());
                                        }
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.commit_pending_seek();
                                    this.dragging_progress = false;
                                    cx.notify();
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.commit_pending_seek();
                                    this.dragging_progress = false;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }

}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.mini_mode {
            let mut root = div()
                .relative()
                .size_full()
                .child(self.render_mini(window, cx))
                .child(self.slider_drag_guard(cx));
            if let Some((message, _)) = &self.toast {
                // The regular toast sits 104px above the main-window bottom,
                // which is outside the compact mini window; anchor it inside.
                root = root.child(
                    deferred(
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(ui::toast(self.theme, message.clone())),
                    )
                    .priority(70),
                );
            }
            return root.into_any_element();
        }
        let t = self.theme;
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.background())
                        .font_family("sans-serif")
            .text_color(t.text)
            .key_context("RGmusic")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if this.hotkey_capture.is_some() {
                    this.on_hotkey_record_key(ev, window, cx);
                }
            }))
            .on_action(cx.listener(Self::on_play_pause))
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_prev))
            .on_action(cx.listener(Self::on_volume_up))
            .on_action(cx.listener(Self::on_volume_down))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_focus_search))
            .on_action(cx.listener(Self::on_open_quick_search))
            .on_action(cx.listener(Self::on_settings))
            .on_action(cx.listener(Self::on_toggle_theme))
            .on_action(cx.listener(Self::on_close_overlay))
            .on_action(cx.listener(Self::on_quit))
            .child(self.render_background_art(cx))
            .child(self.render_visual_fx())
            // Original root shell: h-3 (12px) top drag spacer, then flex-1 row [Sidebar + main].
            // Titlebar and floating PlayerBar are absolute overlays outside layout flow.
            .child(with_window_drag(
                div()
                    .id("top-drag-spacer")
                    .w_full()
                    .h(px(12.0))
                    .flex_shrink_0(),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(self.render_sidebar(window, cx))
                    .child(self.render_content(window, cx)),
            )
            .child(self.render_titlebar(window, cx))
            .child(self.render_player(cx))
            .child(self.render_overlays(cx))
            .child(self.slider_drag_guard(cx))
            .into_any_element()
    }
}

/// 任务栏歌词设置（独立持久化，与外观偏好解耦）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskbarLyricPrefs {
    enabled: bool,
    color: String,
    display: String,
}

impl Default for TaskbarLyricPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            color: String::new(),
            display: "all".to_string(),
        }
    }
}

fn taskbar_prefs_path() -> PathBuf {
    crate::core_service::data_dir().join("taskbar_lyric.json")
}

fn load_taskbar_prefs() -> TaskbarLyricPrefs {
    std::fs::read_to_string(taskbar_prefs_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_taskbar_prefs(prefs: &TaskbarLyricPrefs) {
    if let Ok(raw) = serde_json::to_string_pretty(prefs) {
        let _ = std::fs::write(taskbar_prefs_path(), raw);
    }
}

#[cfg(test)]
mod tests {
    use super::{queue_play_next, queue_remove_item, reorder_queue, QueueRemoveEffect};

    #[test]
    fn ui_and_bridge_sources_avoid_blocking_dialogs_and_sync_playback() {
        let sources = [
            include_str!("main_window.rs"),
            include_str!("main_window/extra.rs"),
            include_str!("desktop_lyrics.rs"),
        ];
        let needles = [
            ["r", "fd::"].concat(),
            ["FileDialog", "::new"].concat(),
            ["core", ".play_track("].concat(),
            ["core", ".seek("].concat(),
            ["core", ".create_playlist("].concat(),
            ["core", ".add_folder("].concat(),
            ["decode_qr", "_image("].concat(),
            ["service", ".list_tracks("].concat(),
            ["service", ".list_playlists("].concat(),
            ["core", ".list_tracks("].concat(),
            ["core", ".list_playlists("].concat(),
            ["sleep_deadline_get", "("].concat(),
            ["migrate_cover", "_thumbs"].concat(),
        ];
        for src in sources {
            for needle in &needles {
                assert!(
                    !src.contains(needle.as_str()),
                    "blocking call pattern `{needle}` must not appear in UI sources"
                );
            }
        }
        let legacy_needle = ["migrate", "_legacy"].concat();
        assert!(
            !include_str!("core_service.rs").contains(legacy_needle.as_str()),
            "legacy keyring migration must stay removed"
        );
    }

    #[test]
    fn mini_time_readout_uses_compact_minutes() {
        assert_eq!(super::format_time_compact(31_000), "0:31");
        assert_eq!(super::format_time_compact(250_000), "4:10");
        assert_eq!(super::format_time_compact(3_661_000), "61:01");
    }

    #[test]
    fn reorder_moves_current_track_and_updates_position() {
        let mut queue = vec![1, 2, 3, 4, 5];
        let mut pos = 2; // track 3
        reorder_queue(&mut queue, &mut pos, 2, 4);
        assert_eq!(queue, vec![1, 2, 4, 5, 3]);
        assert_eq!(pos, 4);
    }

    #[test]
    fn reorder_from_before_current_to_after_current() {
        let mut queue = vec![1, 2, 3, 4, 5];
        let mut pos = 3; // track 4
        reorder_queue(&mut queue, &mut pos, 0, 3);
        assert_eq!(queue, vec![2, 3, 4, 1, 5]);
        assert_eq!(pos, 2);
    }

    #[test]
    fn reorder_from_after_current_to_before_current() {
        let mut queue = vec![1, 2, 3, 4, 5];
        let mut pos = 1; // track 2
        reorder_queue(&mut queue, &mut pos, 4, 0);
        assert_eq!(queue, vec![5, 1, 2, 3, 4]);
        assert_eq!(pos, 2);
    }

    #[test]
    fn reorder_ignores_same_or_out_of_range_indices() {
        let mut queue = vec![1, 2, 3];
        let mut pos = 1;
        reorder_queue(&mut queue, &mut pos, 1, 1);
        reorder_queue(&mut queue, &mut pos, 0, 9);
        reorder_queue(&mut queue, &mut pos, 9, 0);
        assert_eq!(queue, vec![1, 2, 3]);
        assert_eq!(pos, 1);
    }

    #[test]
    fn queue_play_next_inserts_after_current_for_natural_and_manual_next() {
        let mut queue = vec![1, 2, 3, 4];
        let mut pos = 1; // playing track 2
        let at = queue_play_next(&mut queue, &mut pos, Some(2), 4);
        assert_eq!(at, Some(2));
        assert_eq!(queue, vec![1, 2, 4, 3]);
        assert_eq!(pos, 1);
        // Existing target earlier in queue moves instead of duplicating.
        let at = queue_play_next(&mut queue, &mut pos, Some(2), 1);
        assert_eq!(at, Some(1));
        assert_eq!(queue, vec![2, 1, 4, 3]);
        assert_eq!(pos, 0);
        // Choosing the currently playing track is a no-op.
        assert_eq!(queue_play_next(&mut queue, &mut pos, Some(2), 2), None);
    }

    #[test]
    fn queue_remove_current_plays_successor_or_stops_when_empty() {
        let mut queue = vec![10, 20, 30];
        let mut pos = 1; // playing 20
        assert_eq!(
            queue_remove_item(&mut queue, &mut pos, 1, true),
            QueueRemoveEffect::Play(1)
        );
        assert_eq!(queue, vec![10, 30]);
        assert_eq!(pos, 1);
        // Removing last current item wraps to the new last item.
        assert_eq!(
            queue_remove_item(&mut queue, &mut pos, 1, true),
            QueueRemoveEffect::Play(0)
        );
        assert_eq!(queue, vec![10]);
        assert_eq!(pos, 0);
        // Removing the last remaining item stops playback.
        assert_eq!(
            queue_remove_item(&mut queue, &mut pos, 0, true),
            QueueRemoveEffect::Stop
        );
        assert_eq!(pos, 0);
        // Non-current removal before current only shifts position.
        let mut queue2 = vec![1, 2, 3];
        let mut pos2 = 2;
        assert_eq!(
            queue_remove_item(&mut queue2, &mut pos2, 0, true),
            QueueRemoveEffect::Keep
        );
        assert_eq!(pos2, 1);
    }
}
