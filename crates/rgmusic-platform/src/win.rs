//! Win32 window chrome helpers reached through GPUI's raw window handle.

#[cfg(windows)]
pub fn apply_rounded_corners(hwnd: isize, rounded: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    };
    let hwnd = HWND(hwnd as *mut _);
    let preference: i32 = if rounded { 2 } else { 1 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_rounded_corners(_hwnd: isize, _rounded: bool) {}

/// Ask the OS to trim this process' working set (the "回收内存" action).
/// `SetProcessWorkingSetSize(-1, -1)` is the documented equivalent of
/// `EmptyWorkingSet`: pages nobody references are released back to the system
/// without touching live allocations. This is best-effort and never fatal.
#[cfg(windows)]
pub fn trim_process_memory() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(windows))]
pub fn trim_process_memory() {
    // No portable equivalent without extra platform crates; the button stays a
    // no-op on Linux/macOS instead of silently pretending to free memory.
}

#[cfg(windows)]
pub fn set_window_rect(hwnd: isize, x: f32, y: f32, width: f32, height: f32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOZORDER, SWP_NOACTIVATE};
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            x as i32,
            y as i32,
            width as i32,
            height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn set_window_rect(_hwnd: isize, _x: f32, _y: f32, _width: f32, _height: f32) {}

/// Pin the window above others (mini mode always-on-top toggle).
#[cfg(windows)]
pub fn set_window_topmost(hwnd: isize, topmost: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    let hwnd = HWND(hwnd as *mut _);
    let position = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(position),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn set_window_topmost(_hwnd: isize, _topmost: bool) {}

#[cfg(windows)]
pub fn configure_lyrics_window(hwnd: isize, click_through: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WS_CAPTION,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        ex |= WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0;
        if click_through {
            ex |= WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
        } else {
            ex &= !(WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0);
        }
        let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
        let mut style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        style &= !(WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0);
        let _ = SetWindowLongW(hwnd, GWL_STYLE, style as i32);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(not(windows))]
pub fn configure_lyrics_window(_hwnd: isize, _click_through: bool) {}

#[cfg(windows)]
pub fn show_window(hwnd: isize, show: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

#[cfg(not(windows))]
pub fn show_window(_hwnd: isize, _show: bool) {}

/// Enable/disable the OS maximize box. Mini mode disables it so clicking the
/// restore icon (or double-clicking the drag area) cannot maximize the compact
/// window; the normal window re-enables it on exit.
#[cfg(windows)]
pub fn set_window_maximizable(hwnd: isize, enabled: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, GWL_STYLE, WS_MAXIMIZEBOX,
    };
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if enabled {
            style |= WS_MAXIMIZEBOX.0;
        } else {
            style &= !WS_MAXIMIZEBOX.0;
        }
        let _ = SetWindowLongW(hwnd, GWL_STYLE, style as i32);
    }
}

#[cfg(not(windows))]
pub fn set_window_maximizable(_hwnd: isize, _enabled: bool) {}

// HWND -> (original WndProc, resizing allowed, locked outer frame size).
// Only the main window is subclassed through this map.
#[cfg(windows)]
static RESIZE_GUARDS: std::sync::Mutex<
    Option<std::collections::HashMap<isize, (isize, bool, Option<(i32, i32)>)>>,
> = std::sync::Mutex::new(None);

/// Enable/disable Win32 edge and corner resizing at runtime (mini mode).
///
/// GPUI 0.3 stores `is_resizable` as an immutable creation-time flag and uses
/// it to answer `WM_NCHITTEST` for the top frame. We therefore subclass the
/// window procedure instead of mutating `GWL_STYLE`:
///
/// * Clearing `WS_THICKFRAME` + `SWP_FRAMECHANGED` changes the non-client
///   border thickness, while GPUI caches `WindowBorderOffset` at creation time
///   (only refreshed on DPI/system-setting changes). The mismatch makes the
///   window jump in size when `WM_SIZE` / `WM_NCCALCSIZE` runs and Windows
///   normalizes the frame during a move loop (dragging the title bar grew the
///   mini window). Keeping the frame geometry untouched avoids that entirely.
/// * `WM_NCHITTEST` rewrite resize hits to `HTCLIENT`, so no resize cursor or
///   drag handle appears, while `HTCAPTION` (window dragging) and button hits
///   are preserved.
/// * `WM_GETMINMAXINFO` locks `ptMinTrackSize` and `ptMaxTrackSize` to the
///   mini outer frame size, so Windows cannot resize the window while it is
///   being dragged.
/// * `WM_SYSCOMMAND(SC_MAXIMIZE)` and caption double-click are suppressed.
#[cfg(windows)]
pub fn set_window_resizable(hwnd: isize, enabled: bool) {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn is_resize_hit(hit: isize) -> bool {
        const RESIZE_HITS: [isize; 9] = [
            HTSIZE as isize,
            HTLEFT as isize,
            HTRIGHT as isize,
            HTTOP as isize,
            HTTOPLEFT as isize,
            HTTOPRIGHT as isize,
            HTBOTTOM as isize,
            HTBOTTOMLEFT as isize,
            HTBOTTOMRIGHT as isize,
        ];
        RESIZE_HITS.contains(&hit)
    }

    unsafe extern "system" fn resize_guard_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let key = hwnd.0 as isize;
        let entry = {
            let guard = RESIZE_GUARDS.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().and_then(|m| m.get(&key)).copied()
        };
        let Some((original, allow_resize, locked_size)) = entry else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        let prev: WNDPROC = std::mem::transmute(original);
        if !allow_resize {
            match msg {
                WM_NCHITTEST => {
                    let hit = CallWindowProcW(prev, hwnd, msg, wparam, lparam).0;
                    return LRESULT(if is_resize_hit(hit) { HTCLIENT as isize } else { hit });
                }
                WM_GETMINMAXINFO => {
                    let size = locked_size.unwrap_or_else(|| {
                        let mut rect = RECT::default();
                        if GetWindowRect(hwnd, &mut rect).is_ok() {
                            (rect.right - rect.left, rect.bottom - rect.top)
                        } else {
                            (0, 0)
                        }
                    });
                    if size.0 > 0 && size.1 > 0 {
                        let info = &mut *(lparam.0 as *mut MINMAXINFO);
                        info.ptMinTrackSize = POINT { x: size.0, y: size.1 };
                        info.ptMaxTrackSize = POINT { x: size.0, y: size.1 };
                        info.ptMaxSize = POINT { x: size.0, y: size.1 };
                        return LRESULT(0);
                    }
                }
                WM_SYSCOMMAND => {
                    if (wparam.0 & 0xFFF0) == (SC_MAXIMIZE as usize & 0xFFF0) {
                        return LRESULT(0);
                    }
                }
                WM_NCLBUTTONDBLCLK if wparam.0 as u32 == HTCAPTION as u32 => {
                    return LRESULT(0);
                }
                WM_SETCURSOR if (lparam.0 as u32 & 0xFFFF) != HTCLIENT as u32 => {
                    let _ = SetCursor(LoadCursorW(None, IDC_ARROW).ok());
                    return LRESULT(1);
                }
                _ => {}
            }
        }
        if msg == WM_NCDESTROY {
            let _ = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, original);
            if let Ok(mut guard) = RESIZE_GUARDS.lock() {
                if let Some(map) = guard.as_mut() {
                    map.remove(&key);
                }
            }
        }
        CallWindowProcW(prev, hwnd, msg, wparam, lparam)
    }

    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let key = hwnd.0 as isize;
        let mut guard = RESIZE_GUARDS.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(std::collections::HashMap::new);
        if let Some((_, allow, locked)) = map.get_mut(&key) {
            *allow = enabled;
            *locked = if enabled { None } else { *locked };
        } else {
            let original = SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                resize_guard_proc as *const () as usize as isize,
            );
            if original != 0 {
                map.insert(key, (original, enabled, None));
            }
        }
    }
}

#[cfg(not(windows))]
pub fn set_window_resizable(_hwnd: isize, _enabled: bool) {}

/// Fix the locked outer frame size used while resizing is disabled.
///
/// `width` / `height` are the desired *client* size in logical pixels; the
/// current non-client border thickness is added so the locked `WM_GETMINMAXINFO`
/// track size matches the exact frame produced by GPUI's `Window::resize`.
/// Call immediately after `set_window_resizable(hwnd, false)` in the same
/// synchronous block to avoid any window where the lock uses stale bounds.
#[cfg(windows)]
pub fn set_window_locked_client_size(hwnd: isize, width: f32, height: f32) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut window = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &mut window).is_err() || GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
        let dx = (window.right - window.left) - (client.right - client.left);
        let dy = (window.bottom - window.top) - (client.bottom - client.top);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let locked = (
            (width * scale).round() as i32 + dx,
            (height * scale).round() as i32 + dy,
        );
        let key = hwnd.0 as isize;
        let mut guard = RESIZE_GUARDS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = guard.as_mut() {
            if let Some((_, allow, locked_size)) = map.get_mut(&key) {
                if !*allow {
                    *locked_size = Some(locked);
                }
            }
        }
    }
}

#[cfg(not(windows))]
pub fn set_window_locked_client_size(_hwnd: isize, _width: f32, _height: f32) {}

/// Toggle the maximized/restored state of a window.
///
/// GPUI 0.3 on Windows implements `Window::zoom_window()` as a one-way
/// `SW_MAXIMIZE`, so a custom titlebar button must inspect `IsZoomed` itself
/// to be able to restore the window on the second click.
#[cfg(windows)]
pub fn toggle_maximize(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsZoomed, ShowWindowAsync, SW_MAXIMIZE, SW_RESTORE,
    };
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let cmd = if IsZoomed(hwnd).as_bool() {
            SW_RESTORE
        } else {
            SW_MAXIMIZE
        };
        let _ = ShowWindowAsync(hwnd, cmd);
    }
}

#[cfg(not(windows))]
pub fn toggle_maximize(_hwnd: isize) {}

/// Restore, show and focus a window by HWND.
#[cfg(windows)]
pub fn restore_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
    };
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let cmd = if IsIconic(hwnd).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOWNORMAL
        };
        let _ = ShowWindow(hwnd, cmd);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
pub fn restore_window(_hwnd: isize) {}

/// Find a top-level window by its title.
#[cfg(windows)]
pub fn find_window_by_title(title: &str) -> isize {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { FindWindowW(None, PCWSTR(wide.as_ptr())) }
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or(0)
}

#[cfg(not(windows))]
pub fn find_window_by_title(_title: &str) -> isize {
    0
}

/// Set or clear the X11 `ShapeInput` region on a lyrics window so that a locked
/// lyrics overlay lets mouse clicks pass through to windows beneath it.
///
/// Uses XFixes over GPUI's existing XCB connection (`xcb_xfixes_*` functions are
/// loaded dynamically from `libxcb-xfixes.so.0`, which is part of standard desktop
/// stacks; no libxcb-xfixes-devel package is needed at build time). Setting region
/// `0` (XCB_NONE) restores the default input region (the bounding shape).
#[cfg(target_os = "linux")]
pub fn set_x11_lyrics_click_through(
    conn: *mut std::ffi::c_void,
    xid: u32,
    click_through: bool,
) {
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    #[repr(C)]
    struct RegionCookie(u32);
    #[repr(C)]
    struct VoidCookie(u32);

    type CreateRegionFn = unsafe extern "C" fn(*mut c_void, u32, u32, *const c_void) -> RegionCookie;
    type SetShapeRegionFn = unsafe extern "C" fn(*mut c_void, u32, u8, i32, i32, u32) -> VoidCookie;
    type DestroyRegionFn = unsafe extern "C" fn(*mut c_void, u32) -> VoidCookie;

    struct XFixesApi {
        create_region: CreateRegionFn,
        set_window_shape_region: SetShapeRegionFn,
        destroy_region: DestroyRegionFn,
    }

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    #[link(name = "xcb")]
    unsafe extern "C" {
        fn xcb_flush(conn: *mut c_void) -> c_int;
        fn xcb_generate_id(conn: *mut c_void) -> u32;
    }

    if conn.is_null() || xid == 0 {
        return;
    }

    static API: OnceLock<Option<XFixesApi>> = OnceLock::new();
    let api = API.get_or_init(|| unsafe {
        let lib_name = c"libxcb-xfixes.so.0";
        // RTLD_NOW = 2; intentionally never dlclose: XFixes is needed for app lifetime.
        let handle = dlopen(lib_name.as_ptr(), 2);
        if handle.is_null() {
            log::warn!("[win] libxcb-xfixes.so.0 not available; X11 lyrics click-through disabled");
            return None;
        }
        let load = |name: &std::ffi::CStr| -> *mut c_void { dlsym(handle, name.as_ptr()) };
        let p1 = load(c"xcb_xfixes_create_region");
        let p2 = load(c"xcb_xfixes_set_window_shape_region_checked");
        let p3 = load(c"xcb_xfixes_destroy_region");
        if p1.is_null() || p2.is_null() || p3.is_null() {
            log::warn!("[win] XFixes symbols missing; X11 lyrics click-through disabled");
            return None;
        }
        Some(XFixesApi {
            create_region: std::mem::transmute::<*mut c_void, CreateRegionFn>(p1),
            set_window_shape_region: std::mem::transmute::<*mut c_void, SetShapeRegionFn>(p2),
            destroy_region: std::mem::transmute::<*mut c_void, DestroyRegionFn>(p3),
        })
    });
    let Some(api) = api else { return };

    unsafe extern "C" {
        fn xcb_request_check(c: *mut c_void, sequence: u32) -> *mut c_void;
        fn free(p: *mut c_void);
    }

    const SHAPE_INPUT: u8 = 2; // X11/extensions/shapeconst.h: ShapeInput
    unsafe {
        let log_xcb_err = |seq: u32, label: &str| {
            let err_ptr = xcb_request_check(conn, seq);
            if !err_ptr.is_null() {
                let raw = std::slice::from_raw_parts(err_ptr as *const u8, 12);
                let ecode = raw[1];
                let seqn = u16::from_ne_bytes([raw[2], raw[3]]);
                let minor = u16::from_ne_bytes([raw[8], raw[9]]);
                let major = raw[10];
                log::warn!(
                    "[win] XFixes {label} failed: err={ecode} seq={seqn} major={major} minor={minor} conn={conn:p} xid={xid}"
                );
                free(err_ptr);
            } else {
                log::debug!(
                    "[win] XFixes {label} ok: conn={conn:p} xid={xid} click_through={click_through}"
                );
            }
        };
        if click_through {
            let region_id = xcb_generate_id(conn);
            if region_id != 0 {
                // xcb_xfixes_create_region takes the region XID as `region_id` and
                // returns a cookie holding only the request sequence number; the
                // region resource itself must be referenced by `region_id`.
                (api.create_region)(conn, region_id, 0, std::ptr::null());
                let cookie = (api.set_window_shape_region)(conn, xid, SHAPE_INPUT, 0, 0, region_id);
                (api.destroy_region)(conn, region_id);
                xcb_flush(conn);
                log_xcb_err(cookie.0, "set_window_shape_region(empty)");
            }
        } else {
            let cookie = (api.set_window_shape_region)(conn, xid, SHAPE_INPUT, 0, 0, 0);
            xcb_flush(conn);
            log_xcb_err(cookie.0, "set_window_shape_region(default)");
            return;
        }
        xcb_flush(conn);
    }
}

/// Map or unmap an X11 lyrics overlay window without closing it.
#[cfg(target_os = "linux")]
pub fn set_x11_lyrics_visible(conn: *mut std::ffi::c_void, xid: u32, visible: bool) {
    use std::ffi::{c_int, c_void};
    #[link(name = "xcb")]
    unsafe extern "C" {
        fn xcb_map_window(conn: *mut c_void, window: u32) -> u32;
        fn xcb_unmap_window(conn: *mut c_void, window: u32) -> u32;
        fn xcb_flush(conn: *mut c_void) -> c_int;
    }
    if conn.is_null() || xid == 0 {
        return;
    }
    unsafe {
        if visible {
            xcb_map_window(conn, xid);
        } else {
            xcb_unmap_window(conn, xid);
        }
        xcb_flush(conn);
    }
}
