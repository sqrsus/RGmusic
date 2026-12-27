//! P5/P7 feature panels: playlist management, lyric matching, downloads,
//! library folders, devices, cache settings and global hotkeys.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{deferred, div, px, rgba, AnyElement, Context, FontWeight, KeyDownEvent, MouseButton, PathPromptOptions, SharedString, Window};
use rgmusic_core::api::playlists::QueueRow;
use rgmusic_core::host::{GlobalHotkeysConfig, GLOBAL_ACTIONS};
use serde_json::Value;

use crate::online::OnlineCard;
use crate::ui;

use super::{MainWindow, Nav};

mod online_extra;

/// Runs GPUI's native path prompt asynchronously. The prompt is executed on
/// the platform's dialog thread; it must never be called with a blocking
/// dialog API from a UI callback (that re-enters the app while GPUI still
/// holds its mutable borrow and aborts the process).
fn prompt_paths(
    cx: &mut Context<MainWindow>,
    files: bool,
    directories: bool,
    multiple: bool,
) -> impl std::future::Future<Output = Result<Option<Vec<PathBuf>>, String>> + 'static {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files,
        directories,
        multiple,
        prompt: None,
    });
    async move {
        match rx.await {
            Ok(Ok(paths)) => Ok(paths),
            Ok(Err(err)) => {
                log::warn!("[dialog] path prompt failed: {err}");
                Err(format!("无法打开文件选择对话框：{err}"))
            }
            // Channel dropped (e.g. window closed): do not toast after teardown.
            Err(_) => Ok(None),
        }
    }
}

fn prompt_save_path(
    cx: &mut Context<MainWindow>,
    directory: &std::path::Path,
    suggested_name: &str,
) -> impl std::future::Future<Output = Result<Option<PathBuf>, String>> + 'static {
    let rx = cx.prompt_for_new_path(directory, Some(suggested_name));
    async move {
        match rx.await {
            Ok(Ok(path)) => Ok(path),
            Ok(Err(err)) => {
                log::warn!("[dialog] save path prompt failed: {err}");
                Err(format!("无法打开保存对话框：{err}"))
            }
            Err(_) => Ok(None),
        }
    }
}

fn unwrap_prompt<T>(this: &mut MainWindow, res: Result<Option<T>, String>) -> Option<T> {
    match res {
        Ok(value) => value,
        Err(message) => {
            this.show_toast(message.into());
            None
        }
    }
}

fn solid_card(t: crate::theme::Theme) -> gpui::Rgba {
    gpui::Rgba {
        r: t.bg_elevated.r,
        g: t.bg_elevated.g,
        b: t.bg_elevated.b,
        a: 1.0,
    }
}

fn text_at(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        match value.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => return s.clone(),
            Some(Value::Number(n)) if n.is_i64() || n.is_u64() => return n.to_string(),
            _ => {}
        }
    }
    String::new()
}

fn cards_from_value(value: &Value, id_keys: &[&str]) -> Vec<OnlineCard> {
    let list = if let Some(array) = value.as_array() {
        array
    } else if let Some(array) = value.get("albums").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("items").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("data").and_then(|v| v.as_array()) {
        array
    } else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let id = text_at(item, id_keys);
            let title = text_at(item, &["name", "title", "album"]);
            if id.is_empty() || title.is_empty() {
                return None;
            }
            let subtitle = text_at(item, &["artist", "artistName", "subtitle", "creator"]);
            Some(OnlineCard {
                id,
                title,
                subtitle,
            })
        })
        .collect()
}

impl MainWindow {
    // -----------------------------------------------------------------------
    // CoreSignal::ValueResult handling
    // -----------------------------------------------------------------------

    pub(super) fn handle_value_result(&mut self, kind: &str, value: &Value) {
        match kind {
            "download_dir" => {
                let path = text_at(value, &["path", "dir"]);
                if !path.is_empty() {
                    self.show_toast(format!("歌单下载目录：{path}").into());
                }
            }
            "folders" => {
                self.folders = value
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let id = item.get("id").and_then(|v| v.as_i64())?;
                                let path = text_at(item, &["path"]);
                                (!path.is_empty()).then_some((id, path))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "nd_albums" => self.nd_albums = cards_from_value(value, &["id"]),
            "save_dir" => self.save_dir = text_at(value, &["dir", "path", "saveDir"]),
            "cache_dir" => self.cache_dir = text_at(value, &["dir", "path", "cacheDir"]),
            "source_status" => {
                let status = text_at(value, &["nickname", "status", "message"]);
                if !status.is_empty() {
                    self.source_status = status;
                }
            }
            "app_info" => {
                let version = text_at(value, &["version"]);
                let platform = text_at(value, &["platform"]);
                self.show_toast(format!("RGmusic {version} · {platform}").into());
            }
            "netease_like_list" => {
                if let Some(arr) = value.as_array() {
                    self.show_toast(format!("网易云我喜欢 {} 首", arr.len()).into());
                }
            }
            "sources_list" => {
                self.custom_sources = value
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let id = item.get("id")?.as_i64()?;
                                let url = text_at(item, &["url"]);
                                let title = text_at(item, &["title"]);
                                Some((id, title, url))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Modal / overlay router
    // -----------------------------------------------------------------------

    pub(super) fn render_extra_modals(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut items: Vec<AnyElement> = Vec::new();
        if let Some(menu) = self.render_playlist_menu(cx) {
            items.push(deferred(menu).priority(63).into_any_element());
        }
        if let Some(modal) = self.render_rename_playlist_modal(cx) {
            items.push(deferred(modal).priority(84).into_any_element());
        }
        if let Some(modal) = self.render_lyric_match_modal(cx) {
            items.push(deferred(modal).priority(84).into_any_element());
        }
        if let Some(modal) = self.render_library_tools_modal(cx) {
            items.push(deferred(modal).priority(84).into_any_element());
        }
        if let Some(modal) = self.render_hotkey_capture_modal(cx) {
            items.push(deferred(modal).priority(86).into_any_element());
        }
        items
    }

    // -----------------------------------------------------------------------
    // Playlist management
    // -----------------------------------------------------------------------

    fn active_playlist_id(&self) -> Option<i64> {
        match self.nav {
            Nav::Playlist(id) => Some(id),
            _ => None,
        }
    }

    pub(super) fn open_playlist_menu(&mut self, id: i64, x: f32, y: f32, cx: &mut Context<Self>) {
        self.playlist_menu = Some(id);
        self.playlist_menu_pos = (x.clamp(0.0, 980.0), y.clamp(0.0, 470.0));
        self.context_menu = None;
        cx.notify();
    }

    fn playlist_order(&self) -> Vec<i64> {
        self.data.playlists.iter().map(|p| p.id).collect()
    }

    fn render_playlist_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.playlist_menu?;
        let t = self.theme;
        let names = self.playlist_order();
        let pos = names.iter().position(|item| *item == id).unwrap_or(0);
        let label = self
            .data
            .playlists
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.to_string())
            .unwrap_or_default();
        let mut items: Vec<(&'static str, String)> = Vec::new();
        items.push(("plm-rename", "重命名".into()));
        items.push(("plm-export", "导出 M3U".into()));
        if pos > 0 {
            items.push(("plm-up", "上移".into()));
        }
        if pos + 1 < names.len() {
            items.push(("plm-down", "下移".into()));
        }
        items.push(("plm-delete", "删除歌单".into()));

        let mut menu = div()
            .absolute()
            .top(px(self.playlist_menu_pos.1))
            .left(px(self.playlist_menu_pos.0))
            .w(px(176.0))
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(solid_card(t))
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(t.text_muted)
                    .truncate()
                    .child(format!("歌单：{label}")),
            );
        for (action_id, label) in items {
            let is_danger = action_id == "plm-delete";
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("{action_id}-{id}")))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .text_size(px(12.5))
                    .text_color(if is_danger { t.danger } else { t.text })
                    .cursor_pointer()
                    .hover(|s| s.bg(t.shade_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.playlist_menu = None;
                        match action_id {
                            "plm-rename" => this.open_rename_playlist(id, window, cx),
                            "plm-export" => this.export_playlist_m3u(id, cx),
                            "plm-up" => {
                                let mut order = this.playlist_order();
                                if pos > 0 {
                                    order.swap(pos, pos - 1);
                                    if let Some(core) = &this.core {
                                        core.playlist_reorder(order);
                                    }
                                }
                            }
                            "plm-down" => {
                                let mut order = this.playlist_order();
                                if pos + 1 < order.len() {
                                    order.swap(pos, pos + 1);
                                    if let Some(core) = &this.core {
                                        core.playlist_reorder(order);
                                    }
                                }
                            }
                            "plm-delete" => {
                                if let Some(core) = &this.core {
                                    core.playlist_delete(id);
                                }
                                if this.nav == Nav::Playlist(id) {
                                    this.nav = Nav::Library;
                                }
                            }
                            _ => {}
                        }
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(rgba(0x00000001))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    this.playlist_menu = None;
                    this.focus_handle.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(menu)
                .into_any_element(),
        )
    }

    pub(super) fn open_rename_playlist(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .data
            .playlists
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.to_string())
            .unwrap_or_default();
        self.rename_playlist_id = Some(id);
        self.rename_playlist_input.update(cx, |input, cx| {
            input.set_text(&current, window, cx);
        });
        self.rename_playlist_input.read(cx).handle().focus(window, cx);
        cx.notify();
    }

    fn render_rename_playlist_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.rename_playlist_id?;
        let t = self.theme;
        Some(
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
                    this.rename_playlist_id = None;
                    this.focus_handle.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(380.0))
                        .p(px(20.0))
                        .rounded(px(16.0))
                        .bg(solid_card(t))
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child("重命名歌单"),
                        )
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
                                .child(div().flex_1().min_w(px(0.0)).child(self.rename_playlist_input.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    ui::button("rp-cancel", "取消", t, ui::ButtonKind::Ghost)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.rename_playlist_id = None;
                                            this.focus_handle.focus(window, cx);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ui::button("rp-save", "保存", t, ui::ButtonKind::Primary)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let name = this
                                                .rename_playlist_input
                                                .read(cx)
                                                .text()
                                                .trim()
                                                .to_string();
                                            this.rename_playlist_id = None;
                                            if !name.is_empty() {
                                                if let Some(core) = &this.core {
                                                    core.playlist_rename(id, name);
                                                }
                                            }
                                            this.focus_handle.focus(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn dialog_start_dir(&self) -> PathBuf {
        self.core
            .as_ref()
            .map(|core| core.app_data().clone())
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub(super) fn export_playlist_m3u(&mut self, playlist_id: i64, cx: &mut Context<Self>) {
        let name = self
            .data
            .playlists
            .iter()
            .find(|p| p.id == playlist_id)
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| format!("playlist-{playlist_id}"));
        let dir = self.dialog_start_dir();
        let picked = prompt_save_path(cx, &dir, &format!("{name}.m3u"));
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(path) = unwrap_prompt(this, res) {
                    if let Some(core) = &this.core {
                        core.playlist_export_m3u(playlist_id, path.to_string_lossy().to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import_playlist_m3u(&mut self, cx: &mut Context<Self>) {
        let picked = prompt_paths(cx, true, false, false);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(path) = unwrap_prompt(this, res).and_then(|paths| paths.into_iter().next()) {
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "导入歌单".into());
                    if let Some(core) = &this.core {
                        core.playlist_import_m3u(name, path.to_string_lossy().to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_library_folder(&mut self, cx: &mut Context<Self>) {
        let picked = prompt_paths(cx, false, true, false);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dir) = unwrap_prompt(this, res).and_then(|paths| paths.into_iter().next()) {
                    this.add_library_folder(dir, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_library_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(core) = &self.core {
            // Path validation, canonicalization and SQLite writes run off UI thread;
            // FolderAdded signal reports the outcome and starts scan state.
            core.add_folder_async(dir.to_string_lossy().into_owned());
        }
        cx.notify();
    }

    pub(super) fn import_library_paths(&mut self, cx: &mut Context<Self>) {
        // Windows and XDG portals do not support mixed file+folder selection;
        // multi-file selection pairs with the dedicated "添加文件夹" button.
        let picked = prompt_paths(cx, true, false, true);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                let paths: Vec<String> = unwrap_prompt(this, res)
                    .unwrap_or_default()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                if !paths.is_empty() {
                    if let Some(core) = &this.core {
                        core.library_drop_paths(paths);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn choose_download_dir(&mut self, cx: &mut Context<Self>) {
        let picked = prompt_paths(cx, false, true, false);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dir) = unwrap_prompt(this, res).and_then(|paths| paths.into_iter().next()) {
                    if let Some(core) = &this.core {
                        core.save_dir_set(dir.to_string_lossy().to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn choose_cache_dir(&mut self, cx: &mut Context<Self>) {
        let picked = prompt_paths(cx, false, true, false);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dir) = unwrap_prompt(this, res).and_then(|paths| paths.into_iter().next()) {
                    if let Some(core) = &this.core {
                        core.cache_dir_set(Some(dir.to_string_lossy().to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Toolbar displayed on the playlist detail page.
    pub(super) fn render_playlist_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(id) = self.active_playlist_id() else {
            return div().into_any_element();
        };
        let name = SharedString::from(
            self.data
                .playlists
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.name.to_string())
                .unwrap_or_default(),
        );
        let selected_ids: Vec<i64> = self.selected.iter().copied().collect();
        let queue_rows: Vec<QueueRow> = self
            .queue
            .iter()
            .filter(|id| **id > 0)
            .map(|id| QueueRow::Local(*id))
            .collect();
        div()
            .flex()
            .items_center()
            .gap_2()
            .py(px(8.0))
            .child(
                ui::button("pl-tools-rename", "重命名", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.open_rename_playlist(id, window, cx);
                    }),
                ),
            )
            .child(
                ui::button("pl-tools-export", "导出 M3U", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.export_playlist_m3u(id, cx);
                    }),
                ),
            )
            .child(
                ui::button("pl-tools-delete", "删除歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(core) = &this.core {
                            core.playlist_delete(id);
                        }
                        this.nav = Nav::Library;
                        cx.notify();
                    }),
                ),
            )
            .when(self.current_track().is_some(), |this| {
                this.child(
                    ui::button("pl-tools-add-current", "添加当前曲目", t, ui::ButtonKind::Ghost)
                        .on_click(cx.listener(move |this, _, _, _| {
                            let Some(track) = this.current_track() else { return };
                            let tid = track.id;
                            if let Some(core) = &this.core {
                                core.playlist_add_track(id, tid);
                            }
                        })),
                )
            })
            .when(!selected_ids.is_empty(), |this| {
                let remove_ids = selected_ids.clone();
                let add_ids = selected_ids.clone();
                this.child(
                    ui::button(
                        "pl-tools-remove-selected",
                        format!("移除选中 {} 首", remove_ids.len()),
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(core) = &this.core {
                            for tid in &remove_ids {
                                core.playlist_remove_track(id, *tid);
                            }
                        }
                        this.selection_mode = false;
                        this.selected.clear();
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "pl-tools-add-selected",
                        format!("添加选中 {} 首", add_ids.len()),
                        t,
                        ui::ButtonKind::Secondary,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(core) = &this.core {
                            core.playlist_add_tracks(id, add_ids.clone());
                        }
                        this.selection_mode = false;
                        this.selected.clear();
                        cx.notify();
                    })),
                )
            })
            .when(!queue_rows.is_empty(), |this| {
                let name = name.clone();
                this.child(
                    ui::button("pl-tools-save-queue", "保存队列", t, ui::ButtonKind::Ghost)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let default_name = format!("{name} - 播放队列");
                            this.playlist_input.update(cx, |input, cx| {
                                input.set_text(&default_name, window, cx);
                            });
                            this.new_playlist_open = true;
                            this.playlist_input.read(cx).handle().focus(window, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                ui::button("pl-tools-dl-dir", "歌单下载目录", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(move |this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.download_prepare_playlist_dir(name.to_string());
                        }
                    }),
                ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Lyric manual match / export
    // -----------------------------------------------------------------------

    pub(super) fn open_lyric_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(track) = self.current_track() else {
            self.show_toast("当前没有曲目".into());
            return;
        };
        let id = track.id;
        let title = track.title.to_string();
        let artist = track.artist.to_string();
        let duration_ms = track.duration_ms;
        self.lyric_match_open = true;
        self.lyric_candidates.clear();
        self.lyric_candidates_for = Some(id);
        self.lyric_match_input.update(cx, |input, cx| {
            let keyword = if artist.is_empty() {
                title.clone()
            } else {
                format!("{artist} {title}")
            };
            input.set_text(&keyword, window, cx);
        });
        if let Some(core) = &self.core {
            core.lyric_search_candidates(
                id,
                format!("{artist} {title}"),
                title,
                artist,
                duration_ms,
            );
        }
        cx.notify();
    }

    pub(super) fn export_current_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.current_track() else {
            self.show_toast("当前没有曲目".into());
            return;
        };
        let Some(payload) = self.lyrics.clone() else {
            self.show_toast("当前曲目暂无歌词".into());
            return;
        };
        let name = format!("{}.lrc", track.title);
        let dir = self.dialog_start_dir();
        let picked = prompt_save_path(cx, &dir, &name);
        cx.spawn(async move |this, cx| {
            let res = picked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(path) = unwrap_prompt(this, res) {
                    if let Some(core) = &this.core {
                        // Write to the exact path selected in the save prompt.
                        core.lyric_export(path, payload);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_lyric_match_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.lyric_match_open {
            return None;
        }
        let t = self.theme;
        let track_id = self.lyric_candidates_for.unwrap_or(0);
        let mut rows = div().flex().flex_col().gap_1();
        if self.lyric_candidates.is_empty() {
            rows = rows.child(
                div()
                    .py(px(18.0))
                    .text_size(px(12.5))
                    .text_color(t.text_muted)
                    .child("未找到匹配的歌词候选，可修改关键词后重试"),
            );
        }
        for (idx, cand) in self.lyric_candidates.iter().enumerate() {
            let source = cand.source.clone();
            let rid = cand.rid.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("lyric-cand-{idx}")))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(t.shade())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(t.text)
                                    .truncate()
                                    .child(format!("{} - {}", cand.title, cand.artist)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child(format!(
                                        "{} · {} · 匹配 {} 分",
                                        cand.source, cand.album, cand.score
                                    )),
                            ),
                    )
                    .child(
                        ui::button(
                            SharedString::from(format!("lyric-use-{idx}")),
                            "选用",
                            t,
                            ui::ButtonKind::Secondary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(core) = &this.core {
                                core.lyric_apply_candidate(
                                    track_id,
                                    source.clone(),
                                    rid.clone(),
                                );
                            }
                            this.lyric_match_open = false;
                            cx.notify();
                        })),
                    ),
            );
        }
        Some(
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
                    this.lyric_match_open = false;
                    this.focus_handle.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(540.0))
                        .max_h(px(520.0))
                        .p(px(20.0))
                        .rounded(px(16.0))
                        .bg(solid_card(t))
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child("手动匹配歌词"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(38.0))
                                        .px(px(10.0))
                                        .rounded(px(10.0))
                                        .bg(t.shade())
                                        .border_1()
                                        .border_color(t.border)
                                        .flex()
                                        .items_center()
                                        .child(self.lyric_match_input.clone()),
                                )
                                .child(
                                    ui::button("lyric-search", "搜索", t, ui::ButtonKind::Primary)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let keyword = this
                                                .lyric_match_input
                                                .read(cx)
                                                .text()
                                                .to_string();
                                            let track_info = this.current_track().map(|t| {
                                                (
                                                    t.id,
                                                    t.title.to_string(),
                                                    t.artist.to_string(),
                                                    t.duration_ms,
                                                )
                                            });
                                            if let (Some(core), Some((tid, title, artist, dur))) =
                                                (&this.core, track_info)
                                            {
                                                this.lyric_candidates.clear();
                                                core.lyric_search_candidates(
                                                    tid, keyword, title, artist, dur,
                                                );
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(div().id("lyric-candidates-scroll").flex_1().min_h(px(0.0)).overflow_y_scroll().child(rows))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    ui::button("lyric-clear", "清除匹配", t, ui::ButtonKind::Ghost)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(core) = &this.core {
                                                core.lyric_clear_match(track_id);
                                            }
                                            this.lyric_match_open = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ui::button("lyric-close", "关闭", t, ui::ButtonKind::Secondary)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.lyric_match_open = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_lyric_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div().flex().items_center().gap_2().child(
            ui::button("lyric-match-open", "匹配歌词", t, ui::ButtonKind::Ghost).on_click(
                cx.listener(|this, _, window, cx| {
                    this.open_lyric_match(window, cx);
                }),
            ),
        ).child(
            ui::button("lyric-export", "导出 LRC", t, ui::ButtonKind::Ghost).on_click(
                cx.listener(|this, _, _, cx| {
                    this.export_current_lyrics(cx);
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Downloads & library tools
    // -----------------------------------------------------------------------

    pub(super) fn render_download_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let tracks = self.online_tracks.clone();
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .py(px(8.0))
            .child(
                ui::button("dl-open-dir", "打开下载目录", t, ui::ButtonKind::Secondary).on_click(
                    cx.listener(|this, _, _, _| {
                        let dir = this.save_dir.clone();
                        if dir.is_empty() {
                            this.show_toast("下载目录尚未设置".into());
                            return;
                        }
                        if let Some(core) = &this.core {
                            core.library_open_folder(dir);
                        }
                    }),
                ),
            )
            .child(
                ui::button("dl-set-dir", "选择下载目录", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.choose_download_dir(cx);
                    }),
                ),
            )
            .child(
                ui::button("dl-batch", "批量下载当前列表", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if tracks.is_empty() {
                            this.show_toast("当前没有可下载的在线曲目".into());
                            return;
                        }
                        let count = tracks.len();
                        for track in &tracks {
                            this.download_online_track(track.clone());
                        }
                        this.show_toast(format!("已开始下载 {count} 首曲目").into());
                        cx.notify();
                    }),
                ),
            )
            .child(
                ui::button("dl-liked", "在线我喜欢", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.download_liked_list();
                        }
                    }),
                ),
            )
            .child(
                ui::button("dl-recent", "最近在线", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.download_recent_list();
                        }
                    }),
                ),
            )
            .into_any_element()
    }

    pub(super) fn render_custom_sources_card(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let mut card = ui::card(t)
            .p(px(18.0))
            .gap_3()
            .child(div().text_size(px(14.0)).text_color(t.text).child("自定义 URL 音频音源"))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child("支持音频文件直链（mp3/flac 等，不支持 m3u8）；可直接播放或保存到列表。"),
            )
            .child(input_box(self.source_url_input.clone().into_any_element()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(input_box(self.source_title_input.clone().into_any_element())),
                    )
                    .child(
                        ui::button("source-add", "添加音源", t, ui::ButtonKind::Primary).on_click(
                            cx.listener(|this, _, window, cx| {
                                let url = this.source_url_input.read(cx).text().trim().to_string();
                                let title = this.source_title_input.read(cx).text().trim().to_string();
                                if let Some(core) = &this.core {
                                    core.source_add(url, title);
                                }
                                this.source_url_input.update(cx, |input, cx| input.set_text("", window, cx));
                                this.source_title_input.update(cx, |input, cx| input.set_text("", window, cx));
                                cx.notify();
                            }),
                        ),
                    ),
            );
        if self.custom_sources.is_empty() {
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child("暂无已保存的自定义音源"),
            );
        } else {
            for (id, title, url) in &self.custom_sources {
                let id = *id;
                let label: SharedString = if title.is_empty() {
                    url.clone().into()
                } else {
                    format!("{title} · {url}").into()
                };
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .text_color(t.text_secondary)
                                .truncate()
                                .child(label),
                        )
                        .child(
                            ui::button(
                                SharedString::from(format!("source-play-{id}")),
                                "播放",
                                t,
                                ui::ButtonKind::Secondary,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.source_play(id);
                                }
                                cx.notify();
                            })),
                        )
                        .child(
                            ui::button(
                                SharedString::from(format!("source-del-{id}")),
                                "删除",
                                t,
                                ui::ButtonKind::Ghost,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.source_delete(id);
                                }
                                cx.notify();
                            })),
                        ),
                );
            }
        }
        card.into_any_element()
    }

    fn render_library_tools_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.library_tools_open {
            return None;
        }
        let t = self.theme;
        let folders = self.folders.clone();
        Some(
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
                    this.library_tools_open = false;
                    this.focus_handle.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(560.0))
                        .max_h(px(480.0))
                        .p(px(20.0))
                        .rounded(px(16.0))
                        .bg(solid_card(t))
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child("曲库管理"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_2()
                                .py(px(4.0))
            .child(
                ui::button("lib-add-folder", "添加文件夹", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.pick_library_folder(cx);
                    }),
                ),
            )
            .child(
                ui::button("lib-drop-paths", "导入文件或文件夹", t, ui::ButtonKind::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.import_library_paths(cx);
                    })),
            )
            .child(
                ui::button("lib-import-m3u", "导入 M3U 歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.import_playlist_m3u(cx);
                    }),
                ),
            )
            .when(!folders.is_empty(), |this| {
                let mut row = div().flex().items_center().flex_wrap().gap_1();
                for (id, path) in folders {
                    let label = PathBuf::from(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("lib-folder-{id}")))
                            .flex()
                            .items_center()
                            .gap_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded_full()
                            .bg(t.shade())
                            .text_size(px(11.0))
                            .text_color(t.text_secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                            .on_click(cx.listener(move |this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.library_open_folder(path.clone());
                                }
                            }))
                            .child(label)
                            .child(
                                div()
                                    .id(SharedString::from(format!("lib-folder-rm-{id}")))
                                    .px(px(4.0))
                                    .text_color(t.text_muted)
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(core) = &this.core {
                                            core.library_remove_folder(id);
                                        }
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    );
                }
                this.child(row)
            })
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .child(
                                    ui::button("lib-tools-close", "关闭", t, ui::ButtonKind::Secondary)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.library_tools_open = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------
    // Settings extras: devices, DSP, cache, hotkeys, memory
    // -----------------------------------------------------------------------

    pub(super) fn render_settings_extra(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let devices = self.output_devices.clone();
        let hotkeys = self
            .hotkeys_status
            .clone()
            .unwrap_or(rgmusic_core::host::GlobalHotkeysStatus {
                supported: true,
                enabled: true,
                bindings: rgmusic_core::host::default_bindings(),
                failed: Vec::new(),
            });
        let capture = self.hotkey_capture.clone();
        let mut col = div().flex().flex_col().gap_2();

        // Output device selector
        if !devices.is_empty() {
            let mut row = div().flex().items_center().flex_wrap().gap_2();
            row = row.child(
                div()
                    .text_size(px(12.5))
                    .text_color(t.text_secondary)
                    .child("输出设备"),
            );
            row = row.child(
                ui::button("dev-default", "系统默认", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.output_device_set(None);
                        }
                    }),
                ),
            );
            for dev in devices {
                let name = dev.clone();
                row = row.child(
                    ui::button(
                        SharedString::from(format!("dev-{name}")),
                        name.clone(),
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(move |this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.output_device_set(Some(name.clone()));
                        }
                    })),
                );
            }
            col = col.child(row);
        }

        // DSP toggles
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ui::button(
                        "dsp-replay-gain",
                        if self.dsp_replay_gain { "ReplayGain：开" } else { "ReplayGain：关" },
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dsp_replay_gain = !this.dsp_replay_gain;
                        if let Some(core) = &this.core {
                            core.audio_dsp_set(Some(this.dsp_replay_gain), None);
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "dsp-pitch",
                        if self.dsp_pitch_preserve { "变速保调：开" } else { "变速保调：关" },
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dsp_pitch_preserve = !this.dsp_pitch_preserve;
                        if let Some(core) = &this.core {
                            core.audio_dsp_set(None, Some(this.dsp_pitch_preserve));
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "dsp-audio-fx",
                        if self.fx_enabled { "音效：开" } else { "音效：关" },
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fx_enabled = !this.fx_enabled;
                        if let Some(core) = &this.core {
                            core.fx_set_enabled(this.fx_enabled);
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "settings-trim-mem",
                        "回收内存",
                        t,
                        ui::ButtonKind::Ghost,
                    )
                    .on_click(cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.trim_memory();
                            this.show_toast("已请求回收缓存内存".into());
                        }
                    })),
                ),
        );

        // Cache directory and limit
        let cache_dir = self.cache_dir.clone();
        col = col.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(t.text_secondary)
                        .child(format!("缓存目录：{}", if cache_dir.is_empty() { "默认" } else { &cache_dir })),
                )
                .child(
                    ui::button("cache-pick-dir", "修改缓存目录", t, ui::ButtonKind::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_cache_dir(cx);
                        })),
                )
                .child(
                    ui::button("cache-default-dir", "恢复默认缓存", t, ui::ButtonKind::Ghost)
                        .on_click(cx.listener(|this, _, _, _| {
                            if let Some(core) = &this.core {
                                core.cache_dir_set(None);
                            }
                        })),
                )
                .children([1u64, 2, 4, 8].into_iter().map(|gb| {
                    ui::button(
                        SharedString::from(format!("cache-limit-{gb}")),
                        format!("{gb} GB"),
                        t,
                        if self.cache_limit_gb == gb as u32 {
                            ui::ButtonKind::Primary
                        } else {
                            ui::ButtonKind::Ghost
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cache_limit_gb = gb as u32;
                        if let Some(core) = &this.core {
                            core.cache_limit_set(gb * 1024 * 1024 * 1024);
                        }
                        cx.notify();
                    }))
                })),
        );

        // Global hotkey rebinding (press-to-record modal)
        col = col.child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child("全局快捷键（点击组合键后直接按下新组合键，Esc 取消）"),
        );
        if !hotkeys.supported {
            col = col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(t.text_secondary)
                    .child("当前平台不支持系统全局快捷键"),
            );
        }
        if !hotkeys.failed.is_empty() {
            col = col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(gpui::rgb(0xd97706))
                    .child(format!("部分热键注册失败（可能被占用）：{}", hotkeys.failed.join("、"))),
            );
        }
        for action in GLOBAL_ACTIONS {
            let combo = hotkeys
                .bindings
                .get(action)
                .cloned()
                .unwrap_or_default();
            let is_capturing = capture.as_deref() == Some(action);
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(140.0))
                            .text_size(px(12.0))
                            .text_color(t.text_secondary)
                            .child(action_label(action)),
                    )
                    .child(
                        ui::button(
                            SharedString::from(format!("hotkey-edit-{action}")),
                            if is_capturing { "录制中…".to_string() } else { combo },
                            t,
                            if is_capturing { ui::ButtonKind::Primary } else { ui::ButtonKind::Secondary },
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.hotkey_capture = Some(action.to_string());
                            this.hotkey_capture_focus.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        })),
                    ),
            );
        }
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ui::button("hotkey-reset", "恢复默认快捷键", t, ui::ButtonKind::Ghost).on_click(
                        cx.listener(|this, _, _, cx| {
                            let bindings = rgmusic_core::host::default_bindings();
                            if let Some(core) = &this.core {
                                core.global_hotkeys_set(GlobalHotkeysConfig {
                                    enabled: true,
                                    bindings,
                                });
                            }
                            this.hotkey_capture = None;
                            cx.notify();
                        }),
                    ),
                ),
        );
        col.child(
            div()
                .flex()
                .gap_2()
                .child(
                    ui::button("settings-app-info", "应用信息", t, ui::ButtonKind::Ghost).on_click(
                        cx.listener(|this, _, _, _| {
                            if let Some(core) = &this.core {
                                core.get_app_info();
                            }
                        }),
                    ),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::canonical_combo;

    #[test]
    fn canonical_combo_normalizes_modifiers_and_keys() {
        assert_eq!(canonical_combo("Ctrl+Alt+P"), "Alt+Mod+KeyP");
        assert_eq!(canonical_combo("Mod+Alt+KeyP"), "Alt+Mod+KeyP");
        assert_eq!(canonical_combo("Alt+Ctrl+J"), "Alt+Mod+KeyJ");
        assert_eq!(canonical_combo("Shift+Control+1"), "Mod+Shift+Digit1");
    }
}

fn canonical_combo(raw: &str) -> String {
    let mut mods = Vec::new();
    let mut key = String::new();
    for part in raw.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part {
            "Mod" | "Ctrl" | "Control" => mods.push("Mod"),
            "Alt" | "Option" => mods.push("Alt"),
            "Shift" => mods.push("Shift"),
            "Super" | "Win" | "Meta" | "Command" | "Cmd" => mods.push("Super"),
            other => key = other.to_string(),
        }
    }
    mods.sort_unstable();
    mods.dedup();
    let key_upper = if key.len() == 1 && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        format!("Key{}", key.to_uppercase())
    } else if key.len() == 1 && key.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("Digit{key}")
    } else {
        key
    };
    if mods.is_empty() {
        key_upper
    } else {
        format!("{}+{}", mods.join("+"), key_upper)
    }
}

fn keystroke_to_combo(event: &KeyDownEvent) -> Result<Option<String>, String> {
    let ks = &event.keystroke;
    let raw_key = ks.key.to_lowercase();
    if matches!(
        raw_key.as_str(),
        "shift" | "control" | "ctrl" | "alt" | "super" | "meta" | "platform" | "cmd" | "command"
            | "capslock" | "fn" | "function"
    ) {
        return Ok(None);
    }
    let m = &ks.modifiers;
    let mut parts: Vec<String> = Vec::new();
    if m.control || m.platform {
        parts.push("Mod".into());
    }
    if m.alt {
        parts.push("Alt".into());
    }
    if m.shift {
        parts.push("Shift".into());
    }
    let has_mod = !parts.is_empty();
    let key_token: String = match raw_key.as_str() {
        "arrowleft" | "left" => "ArrowLeft".into(),
        "arrowright" | "right" => "ArrowRight".into(),
        "arrowup" | "up" => "ArrowUp".into(),
        "arrowdown" | "down" => "ArrowDown".into(),
        "space" | " " => "Space".into(),
        "enter" | "return" => "Enter".into(),
        "tab" => "Tab".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        k if k.len() == 1 && k.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", k.to_uppercase())
        }
        k if k.len() == 1 && k.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
            format!("Digit{k}")
        }
        k if k.starts_with('f') && k.len() >= 2 && k[1..].chars().all(|c| c.is_ascii_digit()) => {
            k.to_uppercase()
        }
        _ => return Err("暂不支持该按键，请换一个组合键".into()),
    };
    let is_function_key = key_token.starts_with('F')
        && key_token[1..].chars().all(|c| c.is_ascii_digit());
    if !has_mod && !is_function_key {
        return Err("普通按键需搭配 Ctrl / Alt / Shift，避免全局劫持日常输入".into());
    }
    parts.push(key_token);
    Ok(Some(parts.join("+")))
}

impl MainWindow {
    pub(super) fn cancel_hotkey_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hotkey_capture = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn on_hotkey_record_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.hotkey_capture.is_none() {
            return;
        }
        cx.stop_propagation();
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.cancel_hotkey_capture(window, cx);
            return;
        }
        if event.is_held {
            return;
        }
        let combo = match keystroke_to_combo(event) {
            Ok(None) => return,
            Ok(Some(combo)) => combo,
            Err(msg) => {
                self.show_toast(msg.into());
                cx.notify();
                return;
            }
        };
        let Some(action) = self.hotkey_capture.clone() else { return };
        let mut bindings: HashMap<String, String> = self
            .hotkeys_status
            .as_ref()
            .map(|s| s.bindings.clone())
            .unwrap_or_else(rgmusic_core::host::default_bindings);
        let target = canonical_combo(&combo);
        if let Some((other, _)) = bindings.iter().find(|(name, existing)| {
            name.as_str() != action.as_str() && canonical_combo(existing) == target
        }) {
            self.show_toast(format!("组合键冲突：已被「{}」占用", action_label(other)).into());
            cx.notify();
            return;
        }
        bindings.insert(action, combo);
        if let Some(core) = &self.core {
            core.global_hotkeys_set(GlobalHotkeysConfig { enabled: true, bindings });
        } else {
            self.show_toast("核心服务未就绪，无法保存快捷键".into());
        }
        self.hotkey_capture = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn render_hotkey_capture_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let action = self.hotkey_capture.as_ref()?;
        let t = self.theme;
        Some(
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
                    this.cancel_hotkey_capture(window, cx);
                }))
                .child(
                    div()
                        .w(px(460.0))
                        .p(px(24.0))
                        .rounded(px(16.0))
                        .bg(solid_card(t))
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .occlude()
                        .track_focus(&self.hotkey_capture_focus)
                        .flex()
                        .flex_col()
                        .gap_4()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child(format!("录制快捷键 · {}", action_label(action))),
                        )
                        .child(
                            div()
                                .py(px(14.0))
                                .px(px(16.0))
                                .rounded(px(12.0))
                                .bg(t.shade())
                                .border_1()
                                .border_color(t.accent)
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text)
                                .child("请直接按下新的组合键（如 Ctrl+Alt+P）"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_secondary)
                                .child("普通按键需包含 Ctrl/Alt/Shift；F1~F12 可单独使用；按 Esc 或点击外部取消。"),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .child(
                                    ui::button("hotkey-cancel", "取消", t, ui::ButtonKind::Secondary)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_hotkey_capture(window, cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn action_label(action: &str) -> &'static str {
    match action {
        "playPause" => "播放 / 暂停",
        "prevTrack" => "上一首",
        "nextTrack" => "下一首",
        "volumeUp" => "音量增加",
        "volumeDown" => "音量减少",
        "toggleDesktopLyrics" => "桌面歌词",
        "likeCurrent" => "喜欢当前曲目",
        _ => "快捷键",
    }
}
