//! Reusable P2 widgets: buttons, inputs, dropdown, modal, toast, menus.
//! P6 extends them with theme-style surfaces (skeuo bevel, liquid glass).
//! All widgets consume the shared design tokens in `theme.rs`.

pub mod text_input;

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    div, linear_color_stop, linear_gradient, px, rgba, Animation, AnimationExt, Background,
    BoxShadow, Div, ElementId, FontWeight, IntoElement, SharedString, Stateful,
};

use crate::theme::{self, Theme, ThemeStyle};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
}

fn shade(rgba: gpui::Rgba, factor: f32) -> gpui::Rgba {
    gpui::rgba(
        (((rgba.r * factor).clamp(0.0, 1.0) * 255.0) as u32) << 24
            | (((rgba.g * factor).clamp(0.0, 1.0) * 255.0) as u32) << 16
            | (((rgba.b * factor).clamp(0.0, 1.0) * 255.0) as u32) << 8
            | (rgba.a * 255.0) as u32,
    )
}

fn surface_gradient(base: gpui::Rgba, top: f32, bottom: f32) -> Background {
    linear_gradient(
        90.0,
        linear_color_stop(shade(base, top), 0.0),
        linear_color_stop(shade(base, bottom), 1.0),
    )
}

/// Shared enter animation: fade in while rising slightly into place.
/// GPUI automatically disables this when `App::reduce_motion` is enabled.
pub fn enter_animation() -> Animation {
    Animation::new(Duration::from_millis(theme::MOTION_BASE_MS))
        .with_easing(gpui::ease_out_quint())
}

/// Fade + rise entrance for pages, modals, toasts and popovers.
pub fn animate_enter(el: Div, id: impl Into<ElementId>, rise: f32) -> impl IntoElement {
    el.relative().with_animation(
        id,
        enter_animation(),
        move |el, delta| {
            let progress = delta.clamp(0.0, 1.0);
            el.opacity(progress).top(px(rise * (1.0 - progress)))
        },
    )
}

pub fn page_title(theme: Theme, title: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme.fs_display())
        .font_weight(FontWeight::BOLD)
        .text_color(theme.text)
        .child(title.into())
}

pub fn section_title(theme: Theme, title: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme.fs_heading())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .child(title.into())
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
    kind: ButtonKind,
) -> Stateful<Div> {
    let (fg, border) = match kind {
        ButtonKind::Primary => (theme.accent_text, theme.accent_strong()),
        ButtonKind::Secondary => (theme.text, theme.border_strong),
        ButtonKind::Ghost => (theme.text_secondary, rgba(0x00000000)),
    };
    let bg: Background = match kind {
        ButtonKind::Primary => theme.primary_gradient(),
        ButtonKind::Ghost => rgba(0x00000000).into(),
        ButtonKind::Secondary => match theme.style {
            ThemeStyle::Skeuo => surface_gradient(theme.bg_elevated, 1.12, 0.9),
            ThemeStyle::Liquid => linear_gradient(
                135.0,
                linear_color_stop(rgba(0xffffff3d), 0.0),
                linear_color_stop(rgba(0xffffff12), 1.0),
            ),
            ThemeStyle::Standard => theme.bg_elevated.into(),
        },
    };
    let weight = if kind == ButtonKind::Primary {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(34.0))
        .px(px(14.0))
        .rounded(theme.r_sm())
        .bg(bg)
        .text_color(fg)
        .text_size(theme.fs_body())
        .font_weight(weight)
        .border_1()
        .border_color(border)
        .when(kind == ButtonKind::Primary, |s| {
            s.shadow(theme.accent_glow())
        })
        .when(kind == ButtonKind::Secondary && theme.is_skeuo(), |s| {
            s.shadow_sm()
        })
        .when(kind == ButtonKind::Secondary && theme.is_liquid(), |s| {
            s.shadow_md()
        })
        .cursor_pointer()
        .hover(move |s| match kind {
            ButtonKind::Primary => s.opacity(0.94),
            ButtonKind::Secondary => s
                .bg(theme.bg_hover)
                .border_color(theme.accent_soft),
            ButtonKind::Ghost => s.bg(theme.bg_hover).text_color(theme.text),
        })
        .active(move |s| match kind {
            ButtonKind::Primary => s.opacity(0.82),
            _ => s.bg(theme.bg_active),
        })
        .child(label.into())
}

pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: impl Into<SharedString>,
    theme: Theme,
    active: bool,
    size: f32,
    font_size: f32,
) -> Stateful<Div> {
    let bg = if active {
        theme.accent_weak()
    } else {
        rgba(0x00000000)
    };
    let fg = if active {
        theme.accent
    } else {
        theme.text_secondary
    };
    let border = if active {
        theme.accent_soft
    } else {
        rgba(0x00000000)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(theme.r_sm())
        .bg(if theme.is_skeuo() && active {
            surface_gradient(theme.accent_weak(), 1.08, 0.9)
        } else {
            bg.into()
        })
        .text_color(fg)
        .text_size(px(font_size))
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.bg_hover).text_color(theme.text))
        .active(move |s| s.bg(theme.bg_active).opacity(0.85))
        .child(glyph.into())
}

pub fn chip(label: impl Into<SharedString>, theme: Theme, active: bool) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(28.0))
        .px(px(12.0))
        .rounded(if theme.is_skeuo() {
            theme.r_sm()
        } else {
            px(999.0)
        })
        .text_size(theme.fs_secondary())
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .bg(if active {
            theme.accent_weak().into()
        } else if theme.is_skeuo() {
            surface_gradient(theme.bg_soft, 1.1, 0.92)
        } else {
            theme.bg_soft.into()
        })
        .text_color(if active {
            theme.accent
        } else {
            theme.text_secondary
        })
        .border_1()
        .border_color(if active {
            theme.accent_soft
        } else if theme.is_skeuo() {
            theme.border_strong
        } else {
            theme.border
        })
        .child(label.into())
}

/// Force alpha=1 on floating card/menu/toast surfaces so underlying text never bleeds through.
fn opaque(color: gpui::Rgba) -> gpui::Rgba {
    gpui::Rgba { r: color.r, g: color.g, b: color.b, a: 1.0 }
}

pub fn card(theme: Theme) -> Div {
    let elevated = opaque(theme.card_glass());
    let bg = match theme.style {
        ThemeStyle::Liquid => linear_gradient(
            135.0,
            linear_color_stop(elevated, 0.0),
            linear_color_stop(opaque(theme.bg_soft), 1.0),
        ),
        ThemeStyle::Skeuo => surface_gradient(elevated, 1.04, 0.96),
        ThemeStyle::Standard => elevated.into(),
    };
    div()
        .flex()
        .flex_col()
        .bg(bg)
        .border_1()
        .border_color(if theme.is_liquid() {
            theme.border_strong
        } else {
            theme.border
        })
        .rounded(theme.r_lg())
        .shadow(theme.card_shadow())
        .when(theme.is_skeuo(), |s| {
            s.border_t_1().border_color(shade(theme.border_strong, 1.3))
        })
}

pub fn menu_panel(theme: Theme, width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .w(px(width))
        .p(px(6.0))
        .bg(opaque(theme.bg_elevated))
        .border_1()
        .border_color(theme.border_strong)
        .rounded(theme.r_md())
        .shadow(theme.floating_shadow())
}

pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
    danger: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(34.0))
        .px(px(10.0))
        .rounded(theme.r_sm())
        .text_size(theme.fs_body())
        .font_weight(FontWeight::MEDIUM)
        .text_color(if danger { theme.danger } else { theme.text })
        .cursor_pointer()
        .hover(move |s| s.bg(theme.bg_hover))
        .active(move |s| s.bg(theme.bg_active))
        .child(label.into())
}

pub fn toast(theme: Theme, message: SharedString) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(16.0))
        .py(px(10.0))
        .rounded(theme.r_md())
        .bg(opaque(theme.bg_elevated))
        .border_1()
        .border_color(theme.border_strong)
        .shadow(theme.floating_shadow())
        .text_size(theme.fs_body())
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text)
        .child(
            div()
                .size(px(8.0))
                .rounded_full()
                .bg(theme.brand_gradient()),
        )
        .child(message)
}

pub fn modal_card(theme: Theme, width: f32, title: SharedString) -> Div {
    card(theme)
        .occlude()
        .w(px(width))
        .p(px(24.0))
        .gap(px(16.0))
        .child(
            div()
                .text_size(theme.fs_heading())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(title),
        )
}

pub fn divider(theme: Theme) -> Div {
    div().h(px(1.0)).w_full().bg(theme.border)
}

/// Small helper used by hover/active treatments that want the accent glow
/// without depending on theme internals.
#[allow(dead_code)]
pub fn accent_glow(theme: Theme) -> Vec<BoxShadow> {
    theme.accent_glow()
}
