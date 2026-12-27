//! Expanded online-source controls: multi-platform login, typed search,
//! personal FM / user playlists / random playlists, B站 collections and Navidrome.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, SharedString};

use crate::online::OnlineSource;
use crate::ui;

use super::{MainWindow, Nav};

const SEARCH_TYPES: [(&str, &str); 4] = [
    ("song", "单曲"),
    ("artist", "歌手"),
    ("album", "专辑"),
    ("playlist", "歌单"),
];

impl MainWindow {
    pub(crate) fn render_online_extra(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let source = self.online_source;
        let mut col = div().flex().flex_col().gap_2();

        // Search suggestions
        if !self.online_suggestions.is_empty() {
            let mut row = div().flex().items_center().flex_wrap().gap_1();
            row = row.child(
                div()
                    .text_size(px(11.0))
                    .text_color(t.text_muted)
                    .child("搜索建议"),
            );
            for (idx, text) in self.online_suggestions.iter().cloned().enumerate() {
                let label = text.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("online-suggest-{idx}")))
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded_full()
                        .bg(t.shade())
                        .text_size(px(11.5))
                        .text_color(t.text_secondary)
                        .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.online_query = text.clone();
                            this.online_search.update(cx, |input, cx| {
                                input.set_text(&text, window, cx);
                            });
                            this.run_online_search();
                            cx.notify();
                        }))
                        .child(label),
                );
            }
            col = col.child(row);
        }

        // Typed search filter
        let mut typed = div().flex().items_center().flex_wrap().gap_1();
        typed = typed.child(
            div()
                .text_size(px(11.0))
                .text_color(t.text_muted)
                .child("分类搜索"),
        );
        for (key, label) in SEARCH_TYPES {
            typed = typed.child(
                div()
                    .id(SharedString::from(format!("online-typed-{key}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.online_search_type = key.to_string();
                        if !this.online_query.trim().is_empty() {
                            if let Some(core) = &this.core {
                                core.online_typed_search(
                                    this.online_source,
                                    this.online_query.trim().to_string(),
                                    key.to_string(),
                                    1,
                                );
                            }
                        }
                        cx.notify();
                    }))
                    .child(ui::chip(label, t, self.online_search_type == key)),
            );
        }
        col = col.child(typed);

        // Account & discovery actions
        let mut actions = div().flex().items_center().flex_wrap().gap_2();
        actions = actions.child(
            ui::button("online-status", "登录状态", t, ui::ButtonKind::Ghost).on_click(
                cx.listener(|this, _, _, _| {
                    if let Some(core) = &this.core {
                        core.online_status(this.online_source);
                    }
                }),
            ),
        );
        if source != OnlineSource::Navidrome {
            actions = actions.child(
                ui::button("online-logout", "退出登录", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.online_logout(this.online_source);
                        }
                    }),
                ),
            );
            actions = actions.child(
                ui::button("online-my-playlists", "我的歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.online_user_playlists(this.online_source);
                        }
                    }),
                ),
            );
            actions = actions.child(
                ui::button("online-random", "随机歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.online_random_playlist(this.online_source);
                        }
                    }),
                ),
            );
        }
        if source == OnlineSource::Netease {
            actions = actions.child(
                ui::button("online-fm", "私人 FM", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.online_personal_fm();
                        }
                    }),
                ),
            );
            actions = actions.child(
                ui::button("online-liked-list", "网易我喜欢", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        if let Some(core) = &this.core {
                            core.netease_like_list();
                        }
                    }),
                ),
            );
        }
        if matches!(source, OnlineSource::Netease | OnlineSource::Qq | OnlineSource::Kugou) {
            actions = actions.child(
                ui::button("online-import-pl", "导入在线歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, cx| {
                        let pid = this.online_pid_input.read(cx).text().trim().to_string();
                        if pid.is_empty() {
                            this.show_toast("请先输入在线歌单 ID".into());
                            return;
                        }
                        let name = format!("{} · {pid}", this.online_source.short());
                        if let Some(core) = &this.core {
                            core.online_import_playlist(this.online_source, pid, name);
                        }
                        cx.notify();
                    }),
                ),
            );
            actions = actions.child(
                div()
                    .w(px(140.0))
                    .h(px(34.0))
                    .px(px(8.0))
                    .rounded(px(9.0))
                    .bg(t.shade())
                    .border_1()
                    .border_color(t.border)
                    .flex()
                    .items_center()
                    .child(self.online_pid_input.clone()),
            );
        }
        if !self.online_tracks.is_empty() {
            actions = actions.child(
                ui::button("online-add-to-pl", "加入本地歌单", t, ui::ButtonKind::Ghost).on_click(
                    cx.listener(|this, _, _, _| {
                        let target = match this.nav {
                            Nav::Playlist(id) => Some(id),
                            _ => this.data.playlists.first().map(|p| p.id),
                        };
                        let Some(playlist_id) = target else {
                            this.show_toast("请先创建一个本地歌单".into());
                            return;
                        };
                        if let Some(core) = &this.core {
                            core.playlist_add_online_tracks(
                                playlist_id,
                                this.online_tracks.clone(),
                            );
                        }
                    }),
                ),
            );
        }
        col = col.child(actions);

        // Navidrome specific controls
        if source == OnlineSource::Navidrome {
            let nd_albums = self.nd_albums.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        ui::button("nd-albums", "专辑列表", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(|this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.nd_albums(String::new(), String::new());
                                }
                            }),
                        ),
                    )
                    .child(
                        ui::button("nd-all-songs", "全部歌曲", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(|this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.nd_all_songs(String::new(), String::new(), 0);
                                }
                            }),
                        ),
                    )
                    .child(
                        ui::button("nd-forget", "忘记服务器", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(|this, _, window, cx| {
                                if let Some(core) = &this.core {
                                    core.nd_forget(String::new(), String::new());
                                }
                                this.nav_pass.update(cx, |input, cx| input.set_text("", window, cx));
                                this.nav = Nav::Sources;
                                cx.notify();
                            }),
                        ),
                    ),
            );
            if !nd_albums.is_empty() {
                let mut album_row = div().flex().items_center().flex_wrap().gap_1();
                for album in nd_albums {
                    let id = album.id.clone();
                    let title = album.title.clone();
                    album_row = album_row.child(
                        div()
                            .id(SharedString::from(format!("nd-album-{id}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded_full()
                            .bg(t.shade())
                            .text_size(px(11.5))
                            .text_color(t.text_secondary)
                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                            .on_click(cx.listener(move |this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.nd_album_songs(
                                        String::new(),
                                        String::new(),
                                        id.clone(),
                                    );
                                }
                            }))
                            .child(title),
                    );
                }
                col = col.child(album_row);
            }
        }

        // Bilibili collections
        if source == OnlineSource::Bilibili {
            let favs = self.bili_fav_folders.clone();
            let input = self.bili_input.read(cx).text().trim().to_string();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        ui::button("bili-fav-folders", "收藏夹", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(|this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.bilibili_fav_folders();
                                }
                            }),
                        ),
                    )
                    .child(
                        ui::button("bili-video-info", "视频/空间详情", t, ui::ButtonKind::Ghost)
                            .on_click(cx.listener(move |this, _, _, _| {
                                if input.is_empty() {
                                    this.show_toast("请输入 BV 号或 B 站链接".into());
                                    return;
                                }
                                if let Some(core) = &this.core {
                                    core.bilibili_video_info(input.clone());
                                    core.online_collection(
                                        OnlineSource::Bilibili,
                                        "bili_space",
                                        input.clone(),
                                        1,
                                    );
                                }
                            })),
                    ),
            );
            if !favs.is_empty() {
                let mut fav_row = div().flex().items_center().flex_wrap().gap_1();
                for fav in favs {
                    let fid = fav.id.clone();
                    let title = fav.title.clone();
                    fav_row = fav_row.child(
                        div()
                            .id(SharedString::from(format!("bili-fav-{fid}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded_full()
                            .bg(t.shade())
                            .text_size(px(11.5))
                            .text_color(t.text_secondary)
                            .hover(|s| s.bg(t.shade_hover()).text_color(t.text))
                            .on_click(cx.listener(move |this, _, _, _| {
                                if let Some(core) = &this.core {
                                    core.online_collection(
                                        OnlineSource::Bilibili,
                                        "bili_fav",
                                        fid.clone(),
                                        1,
                                    );
                                }
                            }))
                            .child(title),
                    );
                }
                col = col.child(fav_row);
            }
        }

        col.into_any_element()
    }
}
