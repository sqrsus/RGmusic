//! Window geometry persistence.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            x: 120.0,
            y: 80.0,
            width: 1180.0,
            height: 760.0,
            maximized: false,
        }
    }
}

fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("RGmusic")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("rgmusic")
    } else {
        std::env::temp_dir().join("rgmusic")
    }
}

fn path() -> PathBuf {
    config_dir().join("window.json")
}

fn sanitize(g: WindowGeometry) -> WindowGeometry {
    let d = WindowGeometry::default();
    let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
    WindowGeometry {
        x: finite(g.x, d.x),
        y: finite(g.y, d.y),
        width: finite(g.width, d.width).clamp(900.0, 7680.0),
        height: finite(g.height, d.height).clamp(600.0, 4320.0),
        maximized: g.maximized,
    }
}

/// 将窗口几何位置约束到可见显示器工作区 `(x, y, w, h)` 内，避免拔掉外接屏后窗口跑到屏幕外。
pub fn clamp_to_visible(
    geometry: WindowGeometry,
    displays: &[(f32, f32, f32, f32)],
) -> WindowGeometry {
    let mut g = sanitize(geometry);
    if displays.is_empty() {
        return g;
    }
    let cx = g.x + g.width / 2.0;
    let cy = g.y + g.height / 2.0;
    // 优先选包含窗口中心的显示器，否则选面积重叠最大的显示器，再否则用主屏（第一个）
    let contains = |d: &(f32, f32, f32, f32)| {
        cx >= d.0 && cx <= d.0 + d.2 && cy >= d.1 && cy <= d.1 + d.3
    };
    let overlap_area = |d: &(f32, f32, f32, f32)| {
        let ox = (g.x + g.width).min(d.0 + d.2) - g.x.max(d.0);
        let oy = (g.y + g.height).min(d.1 + d.3) - g.y.max(d.1);
        (ox.max(0.0) * oy.max(0.0)) as i64
    };
    let picked = displays
        .iter()
        .find(|d| contains(d))
        .or_else(|| displays.iter().max_by_key(|d| overlap_area(d)))
        .or_else(|| displays.first());
    if let Some(&(dx, dy, dw, dh)) = picked {
        let dw = dw.max(1.0);
        let dh = dh.max(1.0);
        g.width = g.width.min(dw);
        g.height = g.height.min(dh);
        let max_x = (dx + dw - g.width).max(dx);
        let max_y = (dy + dh - g.height).max(dy);
        g.x = g.x.clamp(dx, max_x);
        g.y = g.y.clamp(dy, max_y);
    }
    g
}

pub fn load() -> WindowGeometry {
    let path = path();
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<WindowGeometry>(&raw).ok())
        .map(sanitize)
        .unwrap_or_default()
}

pub fn save(geometry: WindowGeometry) {
    let path = path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(&geometry) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &raw).is_ok() {
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&path);
                if std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::write(&path, &raw);
                }
                let _ = std::fs::remove_file(&tmp);
            }
        } else {
            let _ = std::fs::write(&path, &raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_geometry_falls_back_to_defaults() {
        let g = sanitize(WindowGeometry {
            x: f32::NAN,
            y: f32::INFINITY,
            width: f32::NEG_INFINITY,
            height: f32::NAN,
            maximized: false,
        });
        assert!(g.x.is_finite() && g.y.is_finite());
        assert!(g.width >= 900.0 && g.height >= 600.0);
    }

    #[test]
    fn offscreen_window_is_pulled_back_onto_display() {
        let g = clamp_to_visible(
            WindowGeometry {
                x: 5000.0,
                y: -3000.0,
                width: 2400.0,
                height: 1400.0,
                maximized: false,
            },
            &[(0.0, 0.0, 1920.0, 1040.0)],
        );
        assert_eq!((g.width, g.height), (1920.0, 1040.0));
        assert!(g.x >= 0.0 && g.x + g.width <= 1920.0);
        assert!(g.y >= 0.0 && g.y + g.height <= 1040.0);
    }

    #[test]
    fn second_monitor_geometry_is_preserved() {
        let g = clamp_to_visible(
            WindowGeometry {
                x: 2050.0,
                y: 100.0,
                width: 1180.0,
                height: 760.0,
                maximized: false,
            },
            &[(0.0, 0.0, 1920.0, 1040.0), (1920.0, 0.0, 1920.0, 1040.0)],
        );
        assert!(g.x >= 1920.0);
    }
}
