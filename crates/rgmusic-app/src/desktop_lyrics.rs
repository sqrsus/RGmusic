//! Transparent always-on-top desktop lyrics window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    div, px, rgba, Context, FocusHandle, Focusable, Render, SharedString, Window,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core_service::data_dir;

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
    #[cfg(target_os = "linux")]
    {
        if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window) {
            if let raw_window_handle::RawWindowHandle::Xcb(win) = handle.as_raw() {
                return win.window.get() as isize;
            }
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = window;
    0
}


#[cfg(target_os = "linux")]
fn x11_conn_and_xid(window: &Window) -> Option<(*mut std::ffi::c_void, u32)> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let w = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Xcb(w) = w.as_raw() else { return None };
    let d = HasDisplayHandle::display_handle(window).ok()?;
    let RawDisplayHandle::Xcb(d) = d.as_raw() else { return None };
    let conn = d.connection?.as_ptr();
    Some((conn, w.window.get()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn geometry_path() -> PathBuf {
    data_dir().join("lyrics_window.json")
}

pub fn load_geometry() -> Option<LyricsGeometry> {
    std::fs::read_to_string(geometry_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
}

fn save_geometry(geometry: LyricsGeometry) {
    if let Ok(raw) = serde_json::to_string_pretty(&geometry) {
        let _ = std::fs::write(geometry_path(), raw);
    }
}

/// All lyric text fields in one mutex so the writer and 100ms poll take a
/// single lock and can diff every field without temporary String clones.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct LyricsSnapshot {
    pub text: String,
    pub trans: String,
    pub next: String,
    pub title: String,
}

#[derive(Default)]
pub struct DesktopLyricsShared {
    snapshot: Mutex<LyricsSnapshot>,
    locked: AtomicBool,
    visible: AtomicBool,
    hwnd: AtomicIsize,
    font_size: AtomicU32,
    #[cfg(target_os = "linux")]
    x11_conn: AtomicUsize,
    #[cfg(target_os = "linux")]
    x11_xid: AtomicU32,
    #[cfg(target_os = "linux")]
    x11_synced_xid: AtomicU32,
    #[cfg(target_os = "linux")]
    x11_applied_visible: AtomicIsize,
    #[cfg(target_os = "linux")]
    x11_applied_lock: AtomicIsize,
}

impl DesktopLyricsShared {
    pub fn new() -> Arc<Self> {
        let shared = Arc::new(Self {
            font_size: AtomicU32::new(30),
            #[cfg(target_os = "linux")]
            x11_applied_visible: AtomicIsize::new(-1),
            #[cfg(target_os = "linux")]
            x11_applied_lock: AtomicIsize::new(-1),
            ..Self::default()
        });
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("lyrics-style".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(40));
                    let Some(shared) = weak.upgrade() else {
                        break;
                    };
                    let hwnd = shared.hwnd();
                    if hwnd != 0 {
                        rgmusic_platform::win::set_lyrics_click_through(hwnd, shared.locked());
                    }
                }
            })
            .ok();
        shared
    }

    pub fn update(&self, text: &str, trans: &str, next: &str, title: &str) {
        let mut s = self.snapshot.lock();
        if s.text == text && s.trans == trans && s.next == next && s.title == title {
            return;
        }
        // Reuse existing String capacities instead of allocating four new ones.
        s.text.clear();
        s.text.push_str(text);
        s.trans.clear();
        s.trans.push_str(trans);
        s.next.clear();
        s.next.push_str(next);
        s.title.clear();
        s.title.push_str(title);
    }

    /// Release native window handles and idempotent X11 sync caches when the
    /// desktop lyrics window is destroyed, so reopening always builds a fresh
    /// GPUI window instead of keeping a hidden window alive.
    pub fn reset_handle(&self) {
        self.hwnd.store(0, Ordering::SeqCst);
        self.visible.store(false, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        {
            self.x11_conn.store(0, Ordering::SeqCst);
            self.x11_xid.store(0, Ordering::SeqCst);
            self.x11_synced_xid.store(0, Ordering::SeqCst);
            self.x11_applied_visible.store(-1, Ordering::SeqCst);
            self.x11_applied_lock.store(-1, Ordering::SeqCst);
        }
    }

    pub fn set_hwnd(&self, hwnd: isize) {
        self.hwnd.store(hwnd, Ordering::SeqCst);
    }
    pub fn hwnd(&self) -> isize {
        self.hwnd.load(Ordering::SeqCst)
    }
    #[cfg(target_os = "linux")]
    pub fn set_x11_handles(&self, conn: usize, xid: u32) {
        self.x11_conn.store(conn, Ordering::SeqCst);
        self.x11_xid.store(xid, Ordering::SeqCst);
    }

    /// Apply X11 map/unmap and click-through input shape directly from shared
    /// state. Called from the 100ms polling task and user action handlers so
    /// unmapping the GPUI window never prevents it from being mapped again.
    pub fn sync_x11_overlay(&self) {
        #[cfg(target_os = "linux")]
        {
            let conn_usize = self.x11_conn.load(Ordering::SeqCst);
            let xid = self.x11_xid.load(Ordering::SeqCst);
            if conn_usize == 0 || xid == 0 {
                return;
            }
            let conn = conn_usize as *mut std::ffi::c_void;
            let visible = self.visible();
            let locked = self.locked();
            let prev_v = self.x11_applied_visible.load(Ordering::SeqCst);
            let prev_l = self.x11_applied_lock.load(Ordering::SeqCst);
            let prev_xid = self.x11_synced_xid.load(Ordering::SeqCst);
            if prev_v != (visible as isize) || prev_xid != xid {
                rgmusic_platform::win::set_x11_lyrics_visible(conn, xid, visible);
                self.x11_applied_visible.store(visible as isize, Ordering::SeqCst);
            }
            if prev_l != (locked as isize) || prev_xid != xid {
                rgmusic_platform::win::set_x11_lyrics_click_through(conn, xid, locked);
                self.x11_applied_lock.store(locked as isize, Ordering::SeqCst);
            }
            self.x11_synced_xid.store(xid, Ordering::SeqCst);
        }
    }
    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::SeqCst);
    }
    pub fn visible(&self) -> bool {
        self.visible.load(Ordering::SeqCst)
    }
    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::SeqCst);
    }
    pub fn locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }
    pub fn set_font_size(&self, size: u32) {
        self.font_size.store(size.clamp(18, 56), Ordering::SeqCst);
    }
    pub fn font_size(&self) -> u32 {
        self.font_size.load(Ordering::SeqCst)
    }
    pub fn snapshot(&self) -> LyricsSnapshot {
        self.snapshot.lock().clone()
    }

    /// Clone the four strings only when at least one field actually changed.
    pub fn snapshot_if_changed(&self, last: &LyricsSnapshot) -> Option<LyricsSnapshot> {
        let cur = self.snapshot.lock();
        if cur.text == last.text
            && cur.trans == last.trans
            && cur.next == last.next
            && cur.title == last.title
        {
            None
        } else {
            Some(cur.clone())
        }
    }
}

pub struct DesktopLyricsView {
    shared: Arc<DesktopLyricsShared>,
    text: SharedString,
    trans: SharedString,
    next: SharedString,
    title: SharedString,
    locked: bool,
    font_size: u32,
    focus_handle: FocusHandle,
    _task: gpui::Task<()>,
    _bounds_sub: gpui::Subscription,
}

impl Focusable for DesktopLyricsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DesktopLyricsView {
    pub fn new(
        shared: Arc<DesktopLyricsShared>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let hwnd = window_hwnd(window);
        #[cfg(windows)]
        {
            if hwnd != 0 {
                rgmusic_platform::win::configure_lyrics_window(hwnd, shared.locked());
            }
        }
        shared.set_hwnd(hwnd);
        shared.set_visible(true);
        #[cfg(target_os = "linux")]
        if let Some((conn, xid)) = x11_conn_and_xid(window) {
            shared.set_x11_handles(conn as usize, xid);
            shared.sync_x11_overlay();
        }
        let initial = window.bounds();
        save_geometry(LyricsGeometry {
            x: initial.origin.x.as_f32(),
            y: initial.origin.y.as_f32(),
            width: initial.size.width.as_f32(),
            height: initial.size.height.as_f32(),
        });
        let initial_snapshot = shared.snapshot();
        let initial_font = shared.font_size();
        let initial_locked = shared.locked();
        let task = {
            let shared = shared.clone();
            let initial_last_text = initial_snapshot.clone();
            cx.spawn(async move |this, cx| {
                let mut last_text = initial_last_text;
                let mut last_font = initial_font;
                let mut last_locked = initial_locked;
                let mut last_visible = true;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    shared.sync_x11_overlay();
                    let font_size = shared.font_size();
                    let locked = shared.locked();
                    let visible = shared.visible();
                    let changed_text = shared.snapshot_if_changed(&last_text);
                    let changed_state = last_font != font_size
                        || last_locked != locked
                        || last_visible != visible;
                    if changed_text.is_none() && !changed_state {
                        continue;
                    }
                    if let Some(snapshot) = &changed_text {
                        last_text = snapshot.clone();
                    }
                    last_font = font_size;
                    last_locked = locked;
                    last_visible = visible;
                    let update = this.update(cx, |this, cx| {
                        if let Some(snapshot) = changed_text {
                            this.text = SharedString::from(snapshot.text.as_str());
                            this.trans = SharedString::from(snapshot.trans.as_str());
                            this.next = SharedString::from(snapshot.next.as_str());
                            this.title = SharedString::from(snapshot.title.as_str());
                        }
                        this.font_size = font_size;
                        this.locked = locked;
                        cx.notify();
                    });
                    if update.is_err() {
                        break;
                    }
                }
            })
        };
        let bounds_sub = cx.observe_window_bounds(window, |_this, window, _cx| {
            let bounds = window.bounds();
            save_geometry(LyricsGeometry {
                x: bounds.origin.x.as_f32(),
                y: bounds.origin.y.as_f32(),
                width: bounds.size.width.as_f32(),
                height: bounds.size.height.as_f32(),
            });
        });
        Self {
            shared,
            text: SharedString::from(initial_snapshot.text),
            trans: SharedString::from(initial_snapshot.trans),
            next: SharedString::from(initial_snapshot.next),
            title: SharedString::from(initial_snapshot.title),
            locked: initial_locked,
            font_size: initial_font,
            focus_handle,
            _task: task,
            _bounds_sub: bounds_sub,
        }
    }
}

impl Drop for DesktopLyricsView {
    fn drop(&mut self) {
        // Any destruction path (close button, toggle, OS close) resets native
        // handles so the main window always recreates a fresh window next time.
        self.shared.reset_handle();
    }
}

impl Render for DesktopLyricsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.locked;
        let font = self.font_size as f32;
        #[cfg(windows)]
        let hwnd = self.shared.hwnd();
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(8.0))
            .py(px(2.0))
            .rounded_full()
            .bg(rgba(0x000000AA))
            .text_size(px(12.0))
            .text_color(rgba(0xFFFFFFEE))
            .child(
                div()
                    .id("dlyrics-smaller")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shared.set_font_size(this.font_size.saturating_sub(2));
                        cx.notify();
                    }))
                    .child("A-"),
            )
            .child(
                div()
                    .id("dlyrics-larger")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shared.set_font_size(this.font_size + 2);
                        cx.notify();
                    }))
                    .child("A+"),
            )
            .child(
                div()
                    .id("dlyrics-lock")
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        log::info!("[dlyrics] lock button clicked");
                        this.shared.set_locked(true);
                        this.shared.sync_x11_overlay();
                        #[cfg(windows)]
                        rgmusic_platform::win::configure_lyrics_window(hwnd, true);
                        this.locked = true;
                        cx.notify();
                    }))
                    .child("锁定"),
            )
            .child(
                div()
                    .id("dlyrics-close")
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        log::info!("[dlyrics] close button clicked");
                        this.shared.set_visible(false);
                        #[cfg(windows)]
                        rgmusic_platform::win::show_window(hwnd, false);
                        #[cfg(target_os = "linux")]
                        this.shared.sync_x11_overlay();
                        this.shared.reset_handle();
                        window.remove_window();
                        cx.notify();
                    }))
                    .child("✕"),
            );
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgba(0x00000000))
            .text_color(rgba(0xFFFFFFF2))
            .child(
                div()
                    .h(px(24.0))
                    .w_full()
                    .flex()
                    .justify_end()
                    .items_center()
                    .px(px(6.0))
                    .when(!locked, |this| this.child(controls)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .child(
                        {
                            let pill = div()
                                .id("lyrics-drag")
                                .px(px(18.0))
                                .py(px(6.0))
                                .rounded_full()
                                .bg(rgba(0x00000066))
                                .text_size(px(font));
                            #[cfg(windows)]
                            let pill = pill.when(!locked, |this| {
                                this.window_control_area(gpui::WindowControlArea::Drag)
                            });
                            #[cfg(not(windows))]
                            let pill = pill.on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |_, _: &gpui::MouseDownEvent, window, _| {
                                    if !locked {
                                        window.start_window_move();
                                    }
                                }),
                            );
                            pill.child(if self.text.is_empty() {
                                self.title.clone()
                            } else {
                                self.text.clone()
                            })
                        }
                    )
                    .when(!self.trans.is_empty(), |this| {
                        this.child(
                            div()
                                .px(px(12.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgba(0x00000044))
                                .text_size(px((font * 0.6).max(12.0)))
                                .text_color(rgba(0xFFFFFFCC))
                                .child(self.trans.clone()),
                        )
                    })
                    .when(!self.next.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(px((font * 0.55).max(11.0)))
                                .text_color(rgba(0xFFFFFF88))
                                .child(self.next.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}
