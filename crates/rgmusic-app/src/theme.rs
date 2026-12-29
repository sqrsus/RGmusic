//! Design tokens and appearance presets for the GPUI shell.

use std::path::PathBuf;

use gpui::{
    linear_color_stop, linear_gradient, px, rgb, rgba, Background, BoxShadow, Pixels, Rgba,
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

/// Unified brand palette shared by all visual styles. Styles only change
/// material treatment (radius/elevation/surface), never the brand hue.
pub const BRAND_PRIMARY_LIGHT: u32 = 0x4f46e5ff; // 星云靛蓝
pub const BRAND_PRIMARY_DARK: u32 = 0x818cf8ff;
pub const BRAND_SECONDARY_LIGHT: u32 = 0x0891b2ff; // 声波青
pub const BRAND_SECONDARY_DARK: u32 = 0x22d3eeff;

/// Cross-platform UI font stack entry. GPUI performs glyph fallback for missing
/// families, so each platform only names its preferred primary UI face.
#[cfg(target_os = "windows")]
pub const FONT_FAMILY: &str = "Microsoft YaHei UI";
#[cfg(target_os = "linux")]
pub const FONT_FAMILY: &str = "Noto Sans CJK SC";
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub const FONT_FAMILY: &str = "sans-serif";

/// Typography scale (px). Every screen uses these steps so hierarchy stays
/// predictable: display > title > heading > subtitle > body > secondary >
/// caption > micro.
pub const FS_DISPLAY: f32 = 30.0;
pub const FS_TITLE: f32 = 22.0;
pub const FS_HEADING: f32 = 16.0;
pub const FS_SUBTITLE: f32 = 14.0;
pub const FS_BODY: f32 = 13.0;
pub const FS_SECONDARY: f32 = 12.0;
pub const FS_CAPTION: f32 = 11.0;
pub const FS_MICRO: f32 = 10.0;

/// Motion durations (ms). Interaction feedback is immediate; these cover
/// entrance transitions and emphasized state changes.
#[allow(dead_code)]
pub const MOTION_FAST_MS: u64 = 140;
pub const MOTION_BASE_MS: u64 = 220;
#[allow(dead_code)]
pub const MOTION_SLOW_MS: u64 = 360;

/// Responsive shell breakpoints and fixed rail widths (px).
pub const COMPACT_BREAKPOINT: f32 = 1040.0;
pub const SIDEBAR_WIDTH: f32 = 236.0;
pub const SIDEBAR_WIDTH_COMPACT: f32 = 204.0;
pub const SIDEBAR_COLLAPSED: f32 = 68.0;
pub const SIDEBAR_COLLAPSED_COMPACT: f32 = 60.0;

/// Layout values derived from the live viewport width so every page shares the
/// same spacing rhythm and narrow windows stay readable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutMetrics {
    pub compact: bool,
    pub sidebar_width: f32,
    pub content_pad: f32,
    pub card_pad: f32,
    pub header_pad: f32,
    pub card_radius: f32,
    pub player_pad: f32,
    pub player_info_width: f32,
    pub show_player_extras: bool,
}

pub fn layout_metrics(viewport_width: f32, sidebar_expanded: bool) -> LayoutMetrics {
    let compact = viewport_width < COMPACT_BREAKPOINT;
    let sidebar_width = match (sidebar_expanded, compact) {
        (true, false) => SIDEBAR_WIDTH,
        (true, true) => SIDEBAR_WIDTH_COMPACT,
        (false, false) => SIDEBAR_COLLAPSED,
        (false, true) => SIDEBAR_COLLAPSED_COMPACT,
    };
    LayoutMetrics {
        compact,
        sidebar_width,
        content_pad: if compact { 16.0 } else { 24.0 },
        card_pad: if compact { 16.0 } else { 20.0 },
        header_pad: if compact { 20.0 } else { 32.0 },
        card_radius: if compact { 20.0 } else { 24.0 },
        player_pad: if compact { 14.0 } else { 24.0 },
        player_info_width: if compact { 168.0 } else { 236.0 },
        show_player_extras: viewport_width >= 980.0,
    }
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
    pub accent_secondary: Rgba,
    pub accent_soft: Rgba,
    pub accent_text: Rgba,
    #[allow(dead_code)]
    pub success: Rgba,
    pub warning: Rgba,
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
        // Brand hues are shared across all styles; surface materials stay
        // style-specific so switching style never changes the brand identity.
        let (accent, accent_secondary, accent_text) = match kind {
            ThemeKind::Light => (
                rgba(BRAND_PRIMARY_LIGHT),
                rgba(BRAND_SECONDARY_LIGHT),
                rgb(0xffffff),
            ),
            ThemeKind::Dark => (
                rgba(BRAND_PRIMARY_DARK),
                rgba(BRAND_SECONDARY_DARK),
                rgb(0x0b1020),
            ),
        };
        let accent_soft = with_alpha(accent, 0.20);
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
                bg_active: rgb(0xe7def5),
                border: rgb(0xc8b89a),
                border_strong: rgb(0xb09a76),
                text: rgb(0x3b2d20),
                text_secondary: rgb(0x6d5a43),
                text_muted: rgb(0x927d64),
                accent,
                accent_secondary,
                accent_soft,
                accent_text,
                success: rgb(0x3f8a5c),
                warning: rgb(0xb7791f),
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
                bg_active: rgb(0x3c3350),
                border: rgb(0x4a3b2b),
                border_strong: rgb(0x6b5540),
                text: rgb(0xf8eeda),
                text_secondary: rgb(0xd2bea2),
                text_muted: rgb(0x9c886f),
                accent,
                accent_secondary,
                accent_soft,
                accent_text,
                success: rgb(0x7abf86),
                warning: rgb(0xf0b45a),
                danger: rgb(0xe0705e),
            },
            ThemeStyle::Liquid if kind == ThemeKind::Light => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0xedf4ff),
                bg_soft: rgba(0xffffff66),
                bg_elevated: rgba(0xffffffd9),
                bg_sidebar: rgba(0xf2f7ffd9),
                bg_player: rgba(0xffffffd9),
                bg_hover: rgba(0x818cf840),
                bg_active: rgba(0x818cf84d),
                border: rgba(0x6d7fb055),
                border_strong: rgba(0x5669a066),
                text: rgb(0x0e1a2f),
                text_secondary: rgb(0x415678),
                text_muted: rgb(0x7589a6),
                accent,
                accent_secondary,
                accent_soft,
                accent_text,
                success: rgb(0x0f9f74),
                warning: rgb(0xd97706),
                danger: rgb(0xe25576),
            },
            ThemeStyle::Liquid => Self {
                kind,
                style,
                accent_custom: None,
                bg: rgb(0x070d1a),
                bg_soft: rgba(0xffffff0a),
                bg_elevated: rgba(0x18243b99),
                bg_sidebar: rgba(0x0a1324bb),
                bg_player: rgba(0x101c33c9),
                bg_hover: rgba(0x93a4ff1f),
                bg_active: rgba(0x818cf838),
                border: rgba(0x8fa8ff33),
                border_strong: rgba(0xa9baff55),
                text: rgb(0xeaf2ff),
                text_secondary: rgb(0xaec0de),
                text_muted: rgb(0x7488a8),
                accent,
                accent_secondary,
                accent_soft,
                accent_text,
                success: rgb(0x5eead4),
                warning: rgb(0xfbbf24),
                danger: rgb(0xfb7185),
            },
            ThemeStyle::Standard => Self::standard_palette(kind),
        }
    }

    /// "Aurora Studio" default palette: porcelain light / ink-navy dark
    /// surfaces with the unified indigo primary and cyan secondary.
    fn standard_palette(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Light => Self {
                kind,
                style: ThemeStyle::Standard,
                accent_custom: None,
                bg: rgb(0xf2f4fa),
                bg_soft: rgba(0x0f172a0b),
                bg_elevated: rgba(0xfffffff7),
                bg_sidebar: rgba(0xeef1f8fa),
                bg_player: rgba(0xfffffff2),
                bg_hover: rgba(0x4f46e512),
                bg_active: rgba(0x4f46e521),
                border: rgba(0x0f172a17),
                border_strong: rgba(0x0f172a29),
                text: rgb(0x0b1220),
                text_secondary: rgb(0x475569),
                text_muted: rgb(0x6f7d93),
                accent: rgba(BRAND_PRIMARY_LIGHT),
                accent_secondary: rgba(BRAND_SECONDARY_LIGHT),
                accent_soft: rgba(0x4f46e52e),
                accent_text: rgb(0xffffff),
                success: rgb(0x059669),
                warning: rgb(0xd97706),
                danger: rgb(0xe5484d),
            },
            ThemeKind::Dark => Self {
                kind,
                style: ThemeStyle::Standard,
                accent_custom: None,
                bg: rgb(0x080b14),
                bg_soft: rgba(0xffffff0b),
                bg_elevated: rgba(0x111827f2),
                bg_sidebar: rgba(0x0b1020f5),
                bg_player: rgba(0x111827f5),
                bg_hover: rgba(0x818cf814),
                bg_active: rgba(0x818cf829),
                border: rgba(0xe2e8f017),
                border_strong: rgba(0xe2e8f029),
                text: rgb(0xf4f7ff),
                text_secondary: rgb(0xb7c3db),
                text_muted: rgb(0x7f8da8),
                accent: rgba(BRAND_PRIMARY_DARK),
                accent_secondary: rgba(BRAND_SECONDARY_DARK),
                accent_soft: rgba(0x818cf833),
                accent_text: rgb(0x0b1020),
                success: rgb(0x34d399),
                warning: rgb(0xfbbf24),
                danger: rgb(0xfb7185),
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
        let (h, s, l) = rgb_to_hsl(accent);
        self.accent = accent;
        self.accent_soft = with_alpha(accent, 0.20);
        // Derive a harmonious secondary hue so custom accents keep a duotone
        // gradient instead of mixing with a stale default secondary.
        self.accent_secondary = hsl_to_rgb(
            (h + 0.13) % 1.0,
            s.clamp(0.55, 0.92),
            l.clamp(0.42, 0.62),
        );
        self.accent_custom = Some(argb);
        // Pick whichever foreground yields the higher WCAG contrast; a fixed
        // luminance cutoff fails for mid-luminance accents such as cyan/teal.
        let on_dark = rgb(0x0b1020);
        let on_light = rgb(0xffffff);
        let lum = relative_luminance(accent);
        let dark_ratio = (lum + 0.05) / (relative_luminance(on_dark) + 0.05);
        let light_ratio = (1.0 + 0.05) / (lum + 0.05);
        self.accent_text = if dark_ratio >= light_ratio { on_dark } else { on_light };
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

    pub fn is_dark(&self) -> bool {
        self.kind == ThemeKind::Dark
    }

    /// Platform-aware UI font family shared by every screen.
    pub fn font_family(&self) -> &'static str {
        FONT_FAMILY
    }

    pub fn fs_display(&self) -> Pixels {
        px(FS_DISPLAY)
    }
    pub fn fs_title(&self) -> Pixels {
        px(FS_TITLE)
    }
    pub fn fs_heading(&self) -> Pixels {
        px(FS_HEADING)
    }
    pub fn fs_subtitle(&self) -> Pixels {
        px(FS_SUBTITLE)
    }
    pub fn fs_body(&self) -> Pixels {
        px(FS_BODY)
    }
    pub fn fs_secondary(&self) -> Pixels {
        px(FS_SECONDARY)
    }
    pub fn fs_caption(&self) -> Pixels {
        px(FS_CAPTION)
    }
    pub fn fs_micro(&self) -> Pixels {
        px(FS_MICRO)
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

    /// Opaque surfaces for the compact mini player.
    pub fn mini_surface(&self) -> Rgba {
        if matches!(self.kind, ThemeKind::Light) {
            rgb(0xf7f9fe)
        } else {
            rgb(0x111827)
        }
    }

    pub fn mini_lyric_bg(&self) -> Rgba {
        if matches!(self.kind, ThemeKind::Light) {
            rgb(0xe9edf7)
        } else {
            rgb(0x1a2235)
        }
    }

    pub fn background(&self) -> Background {
        if self.is_standard() {
            let (top, bottom) = if self.kind == ThemeKind::Light {
                (rgba(0xeef1ffff), rgba(0xf6f8fdff))
            } else {
                (rgba(0x0b1022ff), rgba(0x070a12ff))
            };
            linear_gradient(
                160.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bottom, 1.0),
            )
        } else if self.is_liquid() {
            let (top, bottom) = if self.kind == ThemeKind::Light {
                (rgba(0xedf4fffc), rgba(0xf7fbfffc))
            } else {
                (rgba(0x091223ff), rgba(0x050912ff))
            };
            linear_gradient(
                150.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bottom, 1.0),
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

    /// Primary CTA gradient: high-contrast in both modes (light -> deep
    /// indigo, dark -> luminous periwinkle) while keeping `accent_text` legible.
    pub fn primary_gradient(&self) -> Background {
        let (from, to) = if self.kind == ThemeKind::Light {
            (self.accent_strong(), self.accent)
        } else {
            (
                hsl_to_rgb(
                    rgb_to_hsl(self.accent).0,
                    rgb_to_hsl(self.accent).1.min(0.95),
                    (rgb_to_hsl(self.accent).2 + 0.05).min(0.78),
                ),
                self.accent,
            )
        };
        linear_gradient(
            135.0,
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        )
    }

    /// Brand duo-tone gradient (primary -> secondary) for decorative accents,
    /// active indicators, progress fills and ambient highlights.
    pub fn brand_gradient(&self) -> Background {
        linear_gradient(
            120.0,
            linear_color_stop(self.accent, 0.0),
            linear_color_stop(self.accent_secondary, 1.0),
        )
    }

    #[allow(dead_code)]
    pub fn accent_secondary_soft(&self) -> Rgba {
        with_alpha(self.accent_secondary, 0.14)
    }

    /// Soft ambient orb used behind the shell. GPUI has no backdrop blur, so a
    /// gradient that fades to transparent approximates a light bloom.
    pub fn glow_primary(&self) -> Background {
        let alpha = if self.kind == ThemeKind::Light { 0.16 } else { 0.20 };
        linear_gradient(
            135.0,
            linear_color_stop(with_alpha(self.accent, alpha), 0.0),
            linear_color_stop(with_alpha(self.accent, 0.0), 1.0),
        )
    }

    pub fn glow_secondary(&self) -> Background {
        let alpha = if self.kind == ThemeKind::Light { 0.12 } else { 0.16 };
        linear_gradient(
            315.0,
            linear_color_stop(with_alpha(self.accent_secondary, alpha), 0.0),
            linear_color_stop(with_alpha(self.accent_secondary, 0.0), 1.0),
        )
    }

    /// Header / hero surface tint used by page headers and the brand banner.
    #[allow(dead_code)]
    pub fn hero_surface(&self) -> Background {
        let base = opaque(self.bg_elevated);
        let (from, to) = if self.kind == ThemeKind::Light {
            (
                mix_rgba(base, self.accent, 0.08),
                mix_rgba(base, self.accent_secondary, 0.05),
            )
        } else {
            (
                mix_rgba(base, self.accent, 0.12),
                mix_rgba(base, self.accent_secondary, 0.06),
            )
        };
        linear_gradient(
            120.0,
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        )
    }

    /// Sidebar shell with a subtle vertical depth gradient.
    pub fn sidebar_background(&self) -> Background {
        let top = self.bg_sidebar;
        let bottom = mix_rgba(opaque(top), self.bg, 0.35);
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bottom, 1.0),
        )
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
            with_alpha(self.text, 0.11)
        } else {
            self.border
        }
    }

    /// `--shade-hover`: ghost item hover fill.
    pub fn shade_hover(&self) -> Rgba {
        self.bg_hover
    }

    /// Main content panel surface (opaque enough for long scrolling lists).
    pub fn card_glass(&self) -> Rgba {
        if self.is_standard() {
            let base = opaque(self.bg_elevated);
            mix_rgba(base, self.accent, if self.kind == ThemeKind::Light { 0.018 } else { 0.035 })
        } else {
            self.bg_elevated
        }
    }

    /// Player capsule background (opaque enough for text legibility on GPUI).
    pub fn bar_bg(&self) -> Rgba {
        if self.is_standard() {
            let base = opaque(self.bg_player);
            mix_rgba(base, self.accent, if self.kind == ThemeKind::Light { 0.02 } else { 0.05 })
        } else {
            self.bg_player
        }
    }

    /// Soft elevated card shadow with a faint brand-tinted ambient layer.
    pub fn card_shadow(&self) -> Vec<BoxShadow> {
        let drop = if self.is_dark() {
            rgba(0x00000059)
        } else {
            rgba(0x0f172a14)
        };
        let tint = with_alpha(self.accent, if self.is_dark() { 0.10 } else { 0.07 });
        vec![
            BoxShadow::new(px(0.0), px(8.0), drop.into())
                .blur_radius(px(24.0))
                .spread_radius(px(-10.0)),
            BoxShadow::new(px(0.0), px(2.0), tint.into())
                .blur_radius(px(12.0))
                .spread_radius(px(-6.0)),
        ]
    }

    /// Floating surface shadow (player capsule, popovers, modals, toasts).
    pub fn floating_shadow(&self) -> Vec<BoxShadow> {
        let drop = if self.is_dark() {
            rgba(0x00000099)
        } else {
            rgba(0x0f172a29)
        };
        let tint = with_alpha(self.accent, if self.is_dark() { 0.24 } else { 0.14 });
        vec![
            BoxShadow::new(px(0.0), px(12.0), drop.into())
                .blur_radius(px(32.0))
                .spread_radius(px(-10.0)),
            BoxShadow::new(px(0.0), px(3.0), tint.into())
                .blur_radius(px(18.0))
                .spread_radius(px(-6.0)),
        ]
    }

    /// Accent halo for primary buttons and focused controls.
    pub fn accent_glow(&self) -> Vec<BoxShadow> {
        let tint = with_alpha(self.accent, if self.is_dark() { 0.34 } else { 0.26 });
        vec![
            BoxShadow::new(px(0.0), px(5.0), tint.into())
                .blur_radius(px(16.0))
                .spread_radius(px(-5.0)),
        ]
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
            ThemeStyle::Standard => px(10.0),
            ThemeStyle::Skeuo => px(4.0),
            ThemeStyle::Liquid => px(10.0),
        }
    }
    pub fn r_md(&self) -> Pixels {
        match self.style {
            ThemeStyle::Standard => px(14.0),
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

fn opaque(color: Rgba) -> Rgba {
    Rgba { r: color.r, g: color.g, b: color.b, a: 1.0 }
}

fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba { r: color.r, g: color.g, b: color.b, a: alpha.clamp(0.0, 1.0) }
}

fn mix_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Relative luminance (WCAG) used to pick legible foreground text on accents.
fn relative_luminance(c: Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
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

    fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn brand_hues_are_unified_across_styles() {
        for kind in [ThemeKind::Light, ThemeKind::Dark] {
            let expected = Theme::standard(kind);
            for style in ThemeStyle::ALL {
                let theme = Theme::new(kind, style);
                assert_eq!(theme.accent, expected.accent, "accent drifted for {style:?}");
                assert_eq!(theme.accent_secondary, expected.accent_secondary);
                assert!(theme.accent_secondary != theme.accent);
                assert!(!theme.card_shadow().is_empty());
                assert!(!theme.floating_shadow().is_empty());
                assert!(!theme.accent_glow().is_empty());
                assert!(
                    contrast_ratio(theme.accent, theme.accent_text) >= 4.5,
                    "accent text contrast too low for {kind:?}/{style:?}"
                );
            }
        }
    }

    #[test]
    fn custom_accent_keeps_duotone_and_legible_foreground() {
        for raw in [0x4f46e5ff, 0x0891b2ff, 0xf0a24aff, 0x22d3eeff, 0xe5484dff] {
            let theme = Theme::standard(ThemeKind::Light).with_accent(raw);
            assert_eq!(theme.accent_custom, Some(raw));
            assert!(theme.accent_secondary != theme.accent);
            assert!(
                contrast_ratio(theme.accent, theme.accent_text) >= 4.5,
                "custom accent {raw:08x} has unreadable button text"
            );
        }
    }

    #[test]
    fn typography_motion_and_layout_tokens_are_ordered() {
        assert!(FS_DISPLAY > FS_TITLE);
        assert!(FS_TITLE > FS_HEADING);
        assert!(FS_HEADING > FS_SUBTITLE);
        assert!(FS_SUBTITLE > FS_BODY);
        assert!(FS_BODY > FS_SECONDARY);
        assert!(FS_SECONDARY > FS_CAPTION);
        assert!(FS_CAPTION > FS_MICRO);
        assert!(MOTION_FAST_MS < MOTION_BASE_MS);
        assert!(MOTION_BASE_MS < MOTION_SLOW_MS);
        assert!(!FONT_FAMILY.is_empty());

        let wide = layout_metrics(1280.0, true);
        assert!(!wide.compact);
        assert_eq!(wide.sidebar_width, SIDEBAR_WIDTH);
        assert_eq!(wide.content_pad, 24.0);
        assert!(wide.show_player_extras);

        let compact = layout_metrics(960.0, true);
        assert!(compact.compact);
        assert_eq!(compact.sidebar_width, SIDEBAR_WIDTH_COMPACT);
        assert_eq!(compact.content_pad, 16.0);
        assert_eq!(compact.player_info_width, 168.0);
        assert!(compact.sidebar_width < SIDEBAR_WIDTH);

        let collapsed = layout_metrics(960.0, false);
        assert_eq!(collapsed.sidebar_width, SIDEBAR_COLLAPSED_COMPACT);

        let narrow = layout_metrics(900.0, true);
        assert!(!narrow.show_player_extras);
    }
}
