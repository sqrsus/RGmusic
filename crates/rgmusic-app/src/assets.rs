//! Embedded visual assets: built-in skin artwork and sheep-theme originals.
//!
//! Raster skin scenes are derived from the legacy `src/skins/presets.ts` SVG
//! scenes and `src/assets/skins/*.jpg` wallpapers, resized to a uniform
//! 1280x800 WebP budget so the exe stays compact and texture memory is bounded.

use gpui::ImageFormat;

use crate::theme::{Skin, ThemeKind};

const WEBP: ImageFormat = ImageFormat::Webp;

pub fn skin_art(skin: Skin) -> (&'static [u8], ImageFormat) {
    let bytes: &'static [u8] = match skin {
        Skin::Starry => &include_bytes!("../assets/skins/starry.webp")[..],
        Skin::Aurora => &include_bytes!("../assets/skins/aurora.webp")[..],
        Skin::Sunset => &include_bytes!("../assets/skins/sunset.webp")[..],
        Skin::Ink => &include_bytes!("../assets/skins/ink.webp")[..],
        Skin::Neon => &include_bytes!("../assets/skins/neon.webp")[..],
        Skin::Forest => &include_bytes!("../assets/skins/forest.webp")[..],
        Skin::Snow => &include_bytes!("../assets/skins/snow.webp")[..],
        Skin::Desert => &include_bytes!("../assets/skins/desert.webp")[..],
        Skin::Sakura => &include_bytes!("../assets/skins/sakura.webp")[..],
        Skin::Abyss => &include_bytes!("../assets/skins/abyss.webp")[..],
        Skin::Wheat => &include_bytes!("../assets/skins/wheat.webp")[..],
        Skin::Firefly => &include_bytes!("../assets/skins/firefly.webp")[..],
        Skin::Vinyl => &include_bytes!("../assets/skins/vinyl.webp")[..],
        Skin::XmasNight => &include_bytes!("../assets/skins/xmas-night.webp")[..],
        Skin::XmasHearth => &include_bytes!("../assets/skins/xmas-hearth.webp")[..],
    };
    (bytes, WEBP)
}

pub fn sheep_emblem(kind: ThemeKind) -> &'static [u8] {
    match kind {
        ThemeKind::Light => &include_bytes!("../assets/sheep/sheep-emblem-light.webp")[..],
        ThemeKind::Dark => &include_bytes!("../assets/sheep/sheep-emblem-dark.webp")[..],
    }
}

pub fn sheep_hero(kind: ThemeKind) -> &'static [u8] {
    match kind {
        ThemeKind::Light => &include_bytes!("../assets/sheep/sheep-hero-light.webp")[..],
        ThemeKind::Dark => &include_bytes!("../assets/sheep/sheep-hero-dark.webp")[..],
    }
}

pub fn sheep_mountains(kind: ThemeKind) -> &'static [u8] {
    match kind {
        ThemeKind::Light => &include_bytes!("../assets/sheep/mountains-light.webp")[..],
        ThemeKind::Dark => &include_bytes!("../assets/sheep/mountains-dark.webp")[..],
    }
}

pub fn sheep_album_art() -> &'static [u8] {
    include_bytes!("../assets/sheep/album-art.webp")
}

pub fn sheep_brocade() -> &'static [u8] {
    include_bytes!("../assets/sheep/brocade.svg")
}

pub fn sheep_waves() -> &'static [u8] {
    include_bytes!("../assets/sheep/waves.svg")
}

/// True 320x200 preview thumbnails (~250 KB decoded RGBA each instead of ~4 MB per
/// 1280x800 wallpaper), so all 15 picker tiles together stay under 4 MB decoded.
pub fn skin_thumb_art(skin: Skin) -> (&'static [u8], ImageFormat) {
    let bytes: &'static [u8] = match skin {
        Skin::Starry => &include_bytes!("../assets/skins/thumbs/starry.jpg")[..],
        Skin::Aurora => &include_bytes!("../assets/skins/thumbs/aurora.jpg")[..],
        Skin::Sunset => &include_bytes!("../assets/skins/thumbs/sunset.jpg")[..],
        Skin::Ink => &include_bytes!("../assets/skins/thumbs/ink.jpg")[..],
        Skin::Neon => &include_bytes!("../assets/skins/thumbs/neon.jpg")[..],
        Skin::Forest => &include_bytes!("../assets/skins/thumbs/forest.jpg")[..],
        Skin::Snow => &include_bytes!("../assets/skins/thumbs/snow.jpg")[..],
        Skin::Desert => &include_bytes!("../assets/skins/thumbs/desert.jpg")[..],
        Skin::Sakura => &include_bytes!("../assets/skins/thumbs/sakura.jpg")[..],
        Skin::Abyss => &include_bytes!("../assets/skins/thumbs/abyss.jpg")[..],
        Skin::Wheat => &include_bytes!("../assets/skins/thumbs/wheat.jpg")[..],
        Skin::Firefly => &include_bytes!("../assets/skins/thumbs/firefly.jpg")[..],
        Skin::Vinyl => &include_bytes!("../assets/skins/thumbs/vinyl.jpg")[..],
        Skin::XmasNight => &include_bytes!("../assets/skins/thumbs/xmas-night.jpg")[..],
        Skin::XmasHearth => &include_bytes!("../assets/skins/thumbs/xmas-hearth.jpg")[..],
    };
    (bytes, ImageFormat::Jpeg)
}

pub fn skin_thumb_key(skin: Skin) -> String {
    format!("skin-thumb:{}", skin.key())
}

/// Full-resolution wallpaper cache key (distinct from the picker thumbnail key).
pub fn skin_art_key(skin: Skin) -> String {
    format!("skin:{}", skin.key())
}

/// Brand logo (dark rounded tile + six rainbow bars) as a full-color PNG.
/// Rendered with `img(...)` because GPUI's `svg(...)` pipeline rasterizes
/// monochrome alpha masks for tinting.
pub fn brand_logo_png() -> &'static [u8] {
    include_bytes!("../assets/brand-logo.png")
}

/// Lucide 0.469 SVG icon bytes (viewBox 24, stroke=currentColor, stroke-width=2)
/// for monochrome rendering through GPUI's alpha-mask SVG element.
/// `*-fill` names correspond to Lucide's `fill-current` variants.
pub fn icon(name: &str) -> &'static [u8] {
    match name {
        "library" => include_bytes!("../assets/icons/library.svg"),
        "heart" => include_bytes!("../assets/icons/heart.svg"),
        "clock-3" => include_bytes!("../assets/icons/clock-3.svg"),
        "cloud" => include_bytes!("../assets/icons/cloud.svg"),
        "disc-album" => include_bytes!("../assets/icons/disc-album.svg"),
        "music-2" => include_bytes!("../assets/icons/music-2.svg"),
        "audio-lines" => include_bytes!("../assets/icons/audio-lines.svg"),
        "radio" => include_bytes!("../assets/icons/radio.svg"),
        "settings" => include_bytes!("../assets/icons/settings.svg"),
        "palette" => include_bytes!("../assets/icons/palette.svg"),
        "panel-left-close" => include_bytes!("../assets/icons/panel-left-close.svg"),
        "panel-left-open" => include_bytes!("../assets/icons/panel-left-open.svg"),
        "search" => include_bytes!("../assets/icons/search.svg"),
        "plus" => include_bytes!("../assets/icons/plus.svg"),
        "list-checks" => include_bytes!("../assets/icons/list-checks.svg"),
        "list-music" => include_bytes!("../assets/icons/list-music.svg"),
        "music-4" => include_bytes!("../assets/icons/music-4.svg"),
        "folder-open" => include_bytes!("../assets/icons/folder-open.svg"),
        "x" => include_bytes!("../assets/icons/x.svg"),
        "minus" => include_bytes!("../assets/icons/minus.svg"),
        "square" => include_bytes!("../assets/icons/square.svg"),
        "copy" => include_bytes!("../assets/icons/copy.svg"),
        "chevron-up" => include_bytes!("../assets/icons/chevron-up.svg"),
        "chevron-down" => include_bytes!("../assets/icons/chevron-down.svg"),
        "download" => include_bytes!("../assets/icons/download.svg"),
        "play" => include_bytes!("../assets/icons/play.svg"),
        "pause" => include_bytes!("../assets/icons/pause.svg"),
        "skip-back" => include_bytes!("../assets/icons/skip-back.svg"),
        "rewind" => include_bytes!("../assets/icons/rewind.svg"),
        "fast-forward" => include_bytes!("../assets/icons/fast-forward.svg"),
        "skip-forward" => include_bytes!("../assets/icons/skip-forward.svg"),
        "shuffle" => include_bytes!("../assets/icons/shuffle.svg"),
        "repeat" => include_bytes!("../assets/icons/repeat.svg"),
        "repeat-1" => include_bytes!("../assets/icons/repeat-1.svg"),
        "volume-1" => include_bytes!("../assets/icons/volume-1.svg"),
        "volume-2" => include_bytes!("../assets/icons/volume-2.svg"),
        "volume-x" => include_bytes!("../assets/icons/volume-x.svg"),
        "timer" => include_bytes!("../assets/icons/timer.svg"),
        "picture-in-picture-2" => include_bytes!("../assets/icons/picture-in-picture-2.svg"),
        "disc-3" => include_bytes!("../assets/icons/disc-3.svg"),
        "users" => include_bytes!("../assets/icons/users.svg"),
        "folder-tree" => include_bytes!("../assets/icons/folder-tree.svg"),
        "loader" => include_bytes!("../assets/icons/loader.svg"),
        "play-fill" => include_bytes!("../assets/icons/play-fill.svg"),
        "pause-fill" => include_bytes!("../assets/icons/pause-fill.svg"),
        "skip-back-fill" => include_bytes!("../assets/icons/skip-back-fill.svg"),
        "rewind-fill" => include_bytes!("../assets/icons/rewind-fill.svg"),
        "fast-forward-fill" => include_bytes!("../assets/icons/fast-forward-fill.svg"),
        "skip-forward-fill" => include_bytes!("../assets/icons/skip-forward-fill.svg"),
        "heart-fill" => include_bytes!("../assets/icons/heart-fill.svg"),
        _ => include_bytes!("../assets/icons/music-4.svg"),
    }
}
