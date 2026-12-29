//! Design tokens and appearance presets for the GPUI shell.

use std::path::PathBuf;

use gpui::{
    linear_color_stop, linear_gradient, px, rgb, rgba, Background, Pixels, Rgba,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeKind {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ThemeStyle {
    Standard,
    Skeuo,
    Liquid,
}

impl<'de> Deserialize<'de> for ThemeStyle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // The Sheep style was removed. Older appearance.json files still contain
        // `"style":"Sheep"`; map those (and any unknown value) to Standard instead
        // of failing the whole AppearancePrefs parse and resetting every setting.
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "Skeuo" => Self::Skeuo,
            "Liquid" => Self::Liquid,
            _ => Self::Standard,
        })
    }
}

impl ThemeStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "标准",
            Self::Skeuo => "拟物",
            Self::Liquid => "液态",
        }
    }
    pub const ALL: [Self; 3] = [Self::Standard, Self::Skeuo, Self::Liquid];
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub kind: ThemeKind,
    pub style: ThemeStyle,
    pub accent_custom: Option<u32>,
    pub bg: Rgba,
    pub bg_soft: Rgba,
    pub bg_elevated: Rgba,
    pub bg_sidebar: Rgba,
    pub bg_player: Rgba,
    pub bg_hover: Rgba,
    pub bg_active: Rgba,
    pub border: Rgba,
    pub border_strong: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_text: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppearancePrefs {
    pub kind: ThemeKind,
    pub style: ThemeStyle,
    pub accent: Option<u32>,
}

impl Default for AppearancePrefs {
    fn default() -> Self {
        Self {
            kind: ThemeKind::Light,
            style: ThemeStyle::Standard,
            accent: None,
        }
    }
}

impl AppearancePrefs {
    pub fn load() -> Self {
        let Ok(raw) = std::fs::read_to_string(prefs_path()) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(raw) = serde_json::to_string_pretty(self) {
            let path = prefs_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, raw);
        }
    }

    pub fn update(f: impl FnOnce(&mut Self)) {
        let mut prefs = Self::load();
        f(&mut prefs);
        prefs.save();
    }
}

fn prefs_path() -> PathBuf {
    if let Ok(dir) = std::env::var("RGMUSIC_APPDATA") {
        return PathBuf::from(dir).join("appearance.json");
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("RGmusic").join("appearance.json");
    }
    std::env::temp_dir().join("rgmusic-appearance.json")
}

impl Theme {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn standard(kind: ThemeKind) -> Self {
        Self::new(kind, ThemeStyle::Standard)
    }

    pub fn new(kind: ThemeKind, style: ThemeStyle) -> Self {
        let mut theme = Self::palette(kind, style);
        theme.style = style;
        theme
    }

    fn palette(kind: ThemeKind, style: ThemeStyle) -> Self {
        match style {
            ThemeStyle::Skeuo if kind == ThemeKind::Light => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0xece3d2),
                bg_soft: rgb(0xe3d8c3),
                bg_elevated: rgb(0xfaf4e8),
                bg_sidebar: rgb(0xf1e8d8),
                bg_player: rgb(0xf8f1e4),
                bg_hover: rgb(0xe7dcc8),
                bg_active: rgb(0xf0e0c0),
                border: rgb(0xc8b89a),
                border_strong: rgb(0xb09a76),
                text: rgb(0x3b2d20),
                text_secondary: rgb(0x6d5a43),
                text_muted: rgb(0x9a866d),
                accent: rgb(0xb47b2f),
                accent_soft: rgb(0xf0dfbd),
                accent_text: rgb(0xfffaf0),
                success: rgb(0x4f8a54),
                danger: rgb(0xb84a3a),
            },
            ThemeStyle::Skeuo => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0x1d1814),
                bg_soft: rgb(0x29221c),
                bg_elevated: rgb(0x352b22),
                bg_sidebar: rgb(0x221c17),
                bg_player: rgb(0x2e251d),
                bg_hover: rgba(0xffe0b022),
                bg_active: rgb(0x4a3927),
                border: rgb(0x4a3b2b),
                border_strong: rgb(0x6b5540),
                text: rgb(0xf8eeda),
                text_secondary: rgb(0xd2bea2),
                text_muted: rgb(0x9c886f),
                accent: rgb(0xd6a24a),
                accent_soft: rgb(0x4a3720),
                accent_text: rgb(0x24180b),
                success: rgb(0x7abf86),
                danger: rgb(0xe0705e),
            },
            ThemeStyle::Liquid if kind == ThemeKind::Light => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0xedf5ff),
                bg_soft: rgba(0xffffff66),
                bg_elevated: rgba(0xffffffd9),
                bg_sidebar: rgba(0xf4f9ffcc),
                bg_player: rgba(0xffffffd9),
                bg_hover: rgba(0x9fd8ff40),
                bg_active: rgba(0x7cc6ff40),
                border: rgba(0x7da7cc55),
                border_strong: rgba(0x5f8fb866),
                text: rgb(0x102333),
                text_secondary: rgb(0x456278),
                text_muted: rgb(0x8098a8),
                accent: rgb(0x0ea5c6),
                accent_soft: rgba(0x22d3ee33),
                accent_text: rgb(0xffffff),
                success: rgb(0x0f9f74),
                danger: rgb(0xe25576),
            },
            ThemeStyle::Liquid => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0x08111d),
                bg_soft: rgba(0xffffff0a),
                bg_elevated: rgba(0x1b2a3a99),
                bg_sidebar: rgba(0x0c1724bb),
                bg_player: rgba(0x122132c9),
                bg_hover: rgba(0x6ee7ff1f),
                bg_active: rgba(0x22d3ee2e),
                border: rgba(0x63b8d733),
                border_strong: rgba(0x7dd3fc55),
                text: rgb(0xeaf8ff),
                text_secondary: rgb(0xa8c6d8),
                text_muted: rgb(0x6f8fa3),
                accent: rgb(0x22d3ee),
                accent_soft: rgba(0x22d3ee33),
                accent_text: rgb(0x03141b),
                success: rgb(0x5eead4),
                danger: rgb(0xfb7185),
            },
            ThemeStyle::Standard => Self::standard_palette(kind),
        }
    }

    /// Original RustMusic v1.0.0 Standard palette (`themes/standard.css` tokens
    /// plus the default `amber` accent from `theme.ts`).
    fn standard_palette(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Light => Self {
                kind,
                style: ThemeStyle::Standard,
                accent_custom: None,
                bg: rgb(0xeef1f7),
                bg_soft: rgba(0x2b35460e),
                bg_elevated: rgba(0xeef1f7f5),
                bg_sidebar: rgba(0x00000000),
                bg_player: rgba(0xeef1f7e0),
                bg_hover: rgba(0x2b35460b),
                bg_active: rgba(0xf0a24a24),
                border: rgba(0x2b35461a),
                border_strong: rgba(0x2b354626),
                text: rgb(0x2b3546),
                text_secondary: rgb(0x5d6a7e),
                text_muted: rgb(0x8d99ab),
                accent: rgb(0xf0a24a),
                accent_soft: rgba(0xf0a24a59),
                accent_text: rgb(0xffffff),
                success: rgb(0x22a06b),
                danger: rgb(0xe0533f),
            },
            ThemeKind::Dark => Self {
                kind,
                style: ThemeStyle::Standard,
                accent_custom: None,
                bg: rgb(0x0f0c09),
                bg_soft: rgba(0xf3ede30d),
                bg_elevated: rgba(0x1a1510b8),
                bg_sidebar: rgba(0x00000000),
                bg_player: rgba(0x0f0c09d1),
                bg_hover: rgba(0xf3ede30b),
                bg_active: rgba(0xf0a24a24),
                border: rgba(0xf3e9d817),
                border_strong: rgba(0xf3e9d826),
                text: rgb(0xf3ede3),
                text_secondary: rgb(0xb3a897),
                text_muted: rgb(0x7d7365),
                accent: rgb(0xf0a24a),
                accent_soft: rgba(0xf0a24a59),
                accent_text: rgb(0xffffff),
                success: rgb(0x34d399),
                danger: rgb(0xe0533f),
            },
        }
    }

    pub fn with_style(self, style: ThemeStyle) -> Self {
        let mut next = Self::new(self.kind, style);
        if let Some(accent) = self.accent_custom {
            next = next.with_accent(accent);
        }
        next
    }

    pub fn with_accent(mut self, argb: u32) -> Self {
        let accent = rgba(argb);
        let (_, _, l) = rgb_to_hsl(accent);
        self.accent = accent;
        self.accent_soft = with_alpha(accent, 0.35);
        self.accent_custom = Some(argb);
        // Original `theme.ts applyAccent`: custom accents with l > 0.72 use `#5a3a10` on buttons.
        self.accent_text = if l > 0.72 {
            rgb(0x5a3a10)
        } else {
            rgb(0xffffff)
        };
        self
    }

    /// Recompute the style's default accent and clear the custom override.
    pub fn reset_accent(self) -> Self {
        Self::palette(self.kind, self.style)
    }

    pub fn is_standard(&self) -> bool {
        self.style == ThemeStyle::Standard
    }

    pub fn is_skeuo(&self) -> bool {
        self.style == ThemeStyle::Skeuo
    }

    pub fn is_liquid(&self) -> bool {
        self.style == ThemeStyle::Liquid
    }

    pub fn toggle(&self) -> Self {
        let kind = match self.kind {
            ThemeKind::Light => ThemeKind::Dark,
            ThemeKind::Dark => ThemeKind::Light,
        };
        let mut next = Self::new(kind, self.style);
        if let Some(accent) = self.accent_custom {
            next = next.with_accent(accent);
        }
        next
    }

    /// Opaque surfaces for the compact mini player. In light mode these match
    /// the original compact card (#f7f9fe) and lyric strip (#ebeef4); dark mode
    /// uses opaque theme tones for compact-player legibility.
    pub fn mini_surface(&self) -> Rgba {
        if matches!(self.kind, ThemeKind::Light) {
            rgb(0xf7f9fe)
        } else {
            rgb(0x1a1510)
        }
    }

    pub fn mini_lyric_bg(&self) -> Rgba {
        if matches!(self.kind, ThemeKind::Light) {
            rgb(0xebeef4)
        } else {
            rgb(0x2b241c)
        }
    }

    pub fn background(&self) -> Background {
        if self.is_standard() {
            // Original DynamicBackdrop: backdrop-1 -> backdrop-2 (60%) -> bg (100%).
            let (b1, b2) = if self.kind == ThemeKind::Light {
                (rgba(0xe7ecf4ff), rgba(0xeef1f7ff))
            } else {
                (rgba(0x241a10ff), rgba(0x14100bff))
            };
            linear_gradient(
                180.0,
                linear_color_stop(b1, 0.0),
                linear_color_stop(b2, 1.0),
            )
        } else {
            self.bg.into()
        }
    }

    /// `--accent-strong` derived like `theme.ts applyAccent` (darkened in light mode).
    pub fn accent_strong(&self) -> Rgba {
        let (h, s, l) = rgb_to_hsl(self.accent);
        if self.kind == ThemeKind::Light {
            hsl_to_rgb(h, (s * 1.04).min(1.0), (l - 0.12).max(0.3))
        } else {
            hsl_to_rgb(h, (s * 0.9).max(0.0), (l + 0.12).min(0.94))
        }
    }

    /// `--accent-weak`: accent at 0.14 alpha (original selection tint).
    pub fn accent_weak(&self) -> Rgba {
        with_alpha(self.accent, 0.14)
    }

    /// `--shade`: subtle resting surface fill.
    pub fn shade(&self) -> Rgba {
        self.bg_soft
    }

    /// `--shade-strong`: ghost button hover / kbd background.
    pub fn shade_strong(&self) -> Rgba {
        if self.is_standard() {
            if self.kind == ThemeKind::Light {
                rgba(0x2b35461a)
            } else {
                rgba(0xf3ede317)
            }
        } else {
            self.border
        }
    }

    /// `--shade-hover`: ghost item hover fill.
    pub fn shade_hover(&self) -> Rgba {
        self.bg_hover
    }

    /// Track-panel glass surface (`.glass.track-panel` in standard theme).
    pub fn card_glass(&self) -> Rgba {
        if self.is_standard() {
            if self.kind == ThemeKind::Light {
                rgba(0x2b354609)
            } else {
                rgba(0x0d0a0840)
            }
        } else {
            self.bg_elevated
        }
    }

    /// Player capsule background (uses the opaque-enough `--bar-tint` so text stays legible
    /// in GPUI which has no backdrop blur filter).
    pub fn bar_bg(&self) -> Rgba {
        self.bg_player
    }

    pub fn load() -> Self {
        let prefs = AppearancePrefs::load();
        let mut theme = Self::new(prefs.kind, prefs.style);
        if let Some(accent) = prefs.accent {
            theme = theme.with_accent(accent);
        }
        theme
    }

    pub fn save(&self) {
        // Coalesce appearance writes onto the persist worker instead of touching
        // appearance.json on the UI thread; shutdown flushes via `flush_all_now`.
        let (kind, style, accent) = (self.kind, self.style, self.accent_custom);
        crate::async_persist::submit(
            "appearance",
            std::time::Duration::from_millis(80),
            move || {
                AppearancePrefs::update(|prefs| {
                    prefs.kind = kind;
                    prefs.style = style;
                    prefs.accent = accent;
                });
            },
        );
    }

    pub fn r_sm(&self) -> Pixels {
        match self.style {
            ThemeStyle::Standard => px(8.0),
            ThemeStyle::Skeuo => px(4.0),
            ThemeStyle::Liquid => px(10.0),
        }
    }
    pub fn r_md(&self) -> Pixels {
        match self.style {
            ThemeStyle::Standard => px(12.0),
            ThemeStyle::Skeuo => px(8.0),
            ThemeStyle::Liquid => px(18.0),
        }
    }
    pub fn r_lg(&self) -> Pixels {
        match self.style {
            ThemeStyle::Standard => px(24.0),
            ThemeStyle::Skeuo => px(14.0),
            ThemeStyle::Liquid => px(26.0),
        }
    }
}

fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba { r: color.r, g: color.g, b: color.b, a: alpha.clamp(0.0, 1.0) }
}

fn rgb_to_hsl(c: Rgba) -> (f32, f32, f32) {
    let (r, g, b) = (c.r, c.g, c.b);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 1.0 / 2.0 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgba {
    if s <= 1e-6 {
        return gpui::rgb(((l * 255.0) as u32) << 16 | ((l * 255.0) as u32) << 8 | (l * 255.0) as u32);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    Rgba { r, g, b, a: 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_styles_are_distinct() {
        assert_eq!(ThemeStyle::ALL.len(), 3);
        for style in ThemeStyle::ALL {
            for kind in [ThemeKind::Light, ThemeKind::Dark] {
                let theme = Theme::new(kind, style);
                assert_eq!(theme.style, style);
                assert_eq!(theme.kind, kind);
                assert!(theme.r_md() > px(0.0));
            }
        }
    }

    #[test]
    fn style_switch_preserves_custom_accent() {
        let theme = Theme::standard(ThemeKind::Light).with_accent(0xd77f95ff);
        let switched = theme.with_style(ThemeStyle::Liquid);
        assert_eq!(switched.accent_custom, Some(0xd77f95ff));
        assert_eq!(switched.style, ThemeStyle::Liquid);
    }

    #[test]
    fn reset_accent_restores_style_default() {
        let base = Theme::new(ThemeKind::Dark, ThemeStyle::Liquid);
        let custom = base.with_accent(0x22d3eeff);
        let reset = custom.reset_accent();
        assert_eq!(reset.accent_custom, None);
        assert_eq!(reset.accent, base.accent);
        assert_eq!(reset.style, ThemeStyle::Liquid);
    }
}
