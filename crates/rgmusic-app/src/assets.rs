//! Embedded visual assets: brand logo and monochrome SVG icons.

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
        "pin" => include_bytes!("../assets/icons/pin.svg"),
        "maximize-2" => include_bytes!("../assets/icons/maximize-2.svg"),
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
