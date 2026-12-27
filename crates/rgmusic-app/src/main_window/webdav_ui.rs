//! WebDAV 目录浏览器界面（在线曲库 WebDAV 视图）与服务器管理卡（在线音源页）。

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, FontWeight, SharedString};

use crate::online::OnlineSource;
use crate::ui;

use super::{icon_svg, MainWindow, Nav};

impl MainWindow {
    /// 从侧栏/音源 chip 进入 WebDAV 浏览视图
    pub(crate) fn open_webdav_browser(&mut self) {
        self.online_source = OnlineSource::Webdav;
        self.online_section = crate::online::OnlineSection::Search;
        self.online_error = None;
        self.online_cards.clear();
        self.online_has_more = false;
        if let Some(core) = &self.core {
            core.webdav_load_servers();
        }
        // 若已有选中服务器则恢复当前目录，否则选第一台服务器根目录
        let current_server = self
            .wdav_selected_server
            .clone()
            .or_else(|| self.wdav_servers.first().map(|s| s.id.clone()));
        if let Some(sid) = current_server {
            let path = if self.wdav_server_touched(sid.as_str()) {
                self.wdav_path.clone()
            } else {
                String::new()
            };
            self.browse_webdav_dir(sid, path, false);
        }
    }

    fn wdav_server_touched(&self, server_id: &str) -> bool {
        self.wdav_path != String::new() && self.wdav_selected_server.as_deref() == Some(server_id)
    }

    pub(crate) fn browse_webdav_dir(&mut self, server_id: String, path: String, refresh: bool) {
        self.wdav_selected_server = Some(server_id.clone());
        self.wdav_loading = true;
        self.online_loading = false;
        self.online_error = None;
        self.online_tracks.clear();
        self.online_section = crate::online::OnlineSection::Search;
        // 使任何先前发出的榜单/搜索响应不再匹配 online_req_latest，避免污染目录视图
        self.online_req_latest = None;
        if let Some(core) = &self.core {
            let req_id = core.webdav_browse(server_id, path, refresh);
            self.wdav_req_id = Some(req_id);
        }
    }

    pub(crate) fn render_webdav_online(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut server_row = div().flex().items_center().flex_wrap().gap_2().child(
            div()
                .text_size(px(12.0))
                .text_color(t.text_muted)
                .child("WebDAV 服务器"),
        );
        for (idx, srv) in self.wdav_servers.iter().enumerate() {
            let sid = srv.id.clone();
            let active = self.wdav_selected_server.as_deref() == Some(sid.as_str());
            server_row = server_row.child(
                div()
                    .id(SharedString::from(format!("webdav-server-chip-{idx}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browse_webdav_dir(sid.clone(), String::new(), false);
                        cx.notify();
                    }))
                    .child(ui::chip(srv.name.clone(), t, active)),
            );
        }

        let selected_sid = self.wdav_selected_server.clone().unwrap_or_default();
        let root_sid = selected_sid.clone();
        let up_target = self.wdav_parent.clone();
        let refresh_sid = selected_sid.clone();
        let refresh_path = self.wdav_path.clone();

        let mut content: Vec<AnyElement> = Vec::new();
        if self.wdav_servers.is_empty() {
            content.push(
                div()
                    .p(px(24.0))
                    .rounded(t.r_md())
                    .bg(t.bg_elevated)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(div().text_size(px(14.0)).text_color(t.text).child("尚未添加 WebDAV 服务器"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child("支持坚果云、Nextcloud、群晖 NAS 等标准 WebDAV 服务，密码保存在系统凭据管理器。"),
                    )
                    .child(
                        ui::button("webdav-empty-add", "去添加 WebDAV 服务器", t, ui::ButtonKind::Primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.nav = Nav::Sources;
                                if let Some(core) = &this.core {
                                    core.webdav_load_servers();
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        } else if self.wdav_loading {
            content.push(
                div()
                    .py(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(t.text_muted)
                    .child("正在加载 WebDAV 目录…")
                    .into_any_element(),
            );
        } else if let Some(err) = &self.online_error {
            content.push(
                div()
                    .id("webdav-error-box")
                    .p(px(16.0))
                    .rounded(t.r_sm())
                    .bg(t.bg_elevated)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(13.0)).text_color(t.text).child(format!("无法读取目录：{err}")))
                    .child(
                        ui::button("webdav-retry", "重试", t, ui::ButtonKind::Secondary).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(sid) = this.wdav_selected_server.clone() {
                                    this.browse_webdav_dir(sid, this.wdav_path.clone(), true);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .into_any_element(),
            );
        } else {
            // 子目录行
            for (idx, dir) in self.wdav_dirs.iter().enumerate() {
                let dpath = dir.path.clone();
                let sid = selected_sid.clone();
                content.push(
                    div()
                        .id(SharedString::from(format!("webdav-dir-{idx}")))
                        .flex()
                        .items_center()
                        .gap_3()
                        .h(px(50.0))
                        .px(px(10.0))
                        .rounded(t.r_sm())
                        .cursor_pointer()
                        .hover(|s| s.bg(t.bg_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.browse_webdav_dir(sid.clone(), dpath.clone(), false);
                            cx.notify();
                        }))
                        .child(icon_svg("folder-open", 18.0, t.accent))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.5))
                                .text_color(t.text)
                                .child(dir.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .child("打开目录"),
                        )
                        .into_any_element(),
                );
            }
            // 音频文件行（复用通用在线行：播放 / 喜欢 / 下载 / 目录内自动连播）
            for (index, track) in self.online_tracks.iter().enumerate() {
                content.push(self.render_online_track_row(index, track, cx));
            }
            if self.wdav_dirs.is_empty() && self.online_tracks.is_empty() {
                content.push(
                    div()
                        .py(px(24.0))
                        .flex()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(t.text_muted)
                        .child("此目录下暂无支持的音频文件")
                        .into_any_element(),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(28.0))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(t.text)
                                    .child("WebDAV 音乐库"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(t.text_muted)
                                    .child("点击曲目播放，自然播完自动切换当前目录下一首"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                ui::button("webdav-manage", "管理服务器", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav = Nav::Sources;
                                        if let Some(core) = &this.core {
                                            core.webdav_load_servers();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("webdav-go-downloads", "下载管理", t, ui::ButtonKind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav = Nav::Downloads;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(server_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::button("webdav-root-btn", "根目录", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !root_sid.is_empty() {
                                    this.browse_webdav_dir(root_sid.clone(), String::new(), false);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ui::button("webdav-up-btn", "上级目录", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(parent) = &up_target {
                                    let target = parent.clone();
                                    if let Some(sid) = this.wdav_selected_server.clone() {
                                        this.browse_webdav_dir(sid, target, false);
                                    }
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                    .child(
                        ui::button("webdav-refresh-btn", "刷新", t, ui::ButtonKind::Ghost).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !refresh_sid.is_empty() {
                                    this.browse_webdav_dir(refresh_sid.clone(), refresh_path.clone(), true);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id("webdav-path-label")
                            .text_size(px(12.5))
                            .text_color(t.text_secondary)
                            .child(format!("当前位置：{}", self.wdav_display_path)),
                    ),
            )
            .child(
                div()
                    .id("webdav-browser-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap_1()
                    .overflow_y_scroll()
                    .children(content),
            )
            .into_any_element()
    }

    pub(crate) fn render_webdav_card(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let mut servers_list = div().flex().flex_col().gap_2();
        for (idx, srv) in self.wdav_servers.iter().enumerate() {
            let sid = srv.id.clone();
            let del_sid = srv.id.clone();
            servers_list = servers_list.child(
                div()
                    .id(SharedString::from(format!("webdav-server-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p(px(8.0))
                    .rounded(t.r_sm())
                    .bg(t.shade())
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(t.text)
                                    .child(format!("{}（{}）", srv.name, srv.username)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .child(srv.url.clone()),
                            ),
                    )
                    .child(
                        ui::button(
                            SharedString::from(format!("webdav-browse-{idx}")),
                            "浏览",
                            t,
                            ui::ButtonKind::Primary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_online_source(OnlineSource::Webdav);
                            this.nav = Nav::Online;
                            this.browse_webdav_dir(sid.clone(), String::new(), false);
                            cx.notify();
                        })),
                    )
                    .child(
                        ui::button(
                            SharedString::from(format!("webdav-delete-{idx}")),
                            "删除",
                            t,
                            ui::ButtonKind::Ghost,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.wdav_selected_server.as_deref() == Some(del_sid.as_str()) {
                                this.wdav_selected_server = None;
                                this.wdav_dirs.clear();
                                this.wdav_path.clear();
                            }
                            if let Some(core) = &this.core {
                                core.webdav_delete_server(del_sid.clone());
                            }
                            cx.notify();
                        })),
                    ),
            );
        }

        ui::card(t)
            .p(px(18.0))
            .gap_3()
            .child(div().text_size(px(14.0)).text_color(t.text).child("WebDAV 网盘 / NAS 音乐"))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child("支持 Basic / Digest 认证与坚果云等网盘；密码存入系统凭据管理器，同名 .lrc 与目录封面自动加载，支持在线缓存播放与下载入库。"),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(200.0)).child(input_box(self.wdav_name.clone().into_any_element())))
                    .child(div().flex_1().child(input_box(self.wdav_url.clone().into_any_element()))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(input_box(self.wdav_user.clone().into_any_element())))
                    .child(div().flex_1().child(input_box(self.wdav_pass.clone().into_any_element()))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::button("webdav-save-btn", "连接并保存", t, ui::ButtonKind::Primary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = this.wdav_name.read(cx).text().trim().to_string();
                                let url = this.wdav_url.read(cx).text().trim().to_string();
                                let username = this.wdav_user.read(cx).text().trim().to_string();
                                let password = this.wdav_pass.read(cx).text().to_string();
                                if url.is_empty() {
                                    this.show_toast("请填写 WebDAV 服务器地址".into());
                                    cx.notify();
                                    return;
                                }
                                if let Some(core) = &this.core {
                                    core.webdav_save_server(name, url, username, password);
                                }
                                this.wdav_pass.update(cx, |input, cx| input.set_text("", window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button("webdav-refresh-servers", "刷新服务器列表", t, ui::ButtonKind::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(core) = &this.core {
                                    core.webdav_load_servers();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button("webdav-open-library", "打开 WebDAV 曲库", t, ui::ButtonKind::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.nav = Nav::Online;
                                this.online_source = OnlineSource::Webdav;
                                this.open_webdav_browser();
                                cx.notify();
                            })),
                    ),
            )
            .when(!self.wdav_servers.is_empty(), |this| this.child(servers_list))
            .into_any_element()
    }
}
