# P5 core API 映射清单

由 `scripts/gen_p5_api_mapping.py` 扫描 `crates/rgmusic-core/src/api` 自动生成，不要手工编辑。

- `UI 已接入`：`crates/rgmusic-app/src` 中存在同名函数的调用或 CoreService 包装入口（包括直接调用平台 host 的同功能入口）。
- `等价入口已接入`：能力已在 GPUI 中通过更新的异步封装、直接 host 调用或等价入口接入，但未调用该同名包装函数；第四列写明对应入口。
- `历史遗留（GPUI 不适用）`：Tauri/WebView 时期的桥接、重复包装或旧协议专用接口，GPUI 不再使用；保留在 core 中仅作历史兼容或内部复用，不是待办缺口。
- `真实缺口`：当前 GPUI 界面/平台确实尚未接入的能力，已与历史遗留接口区分。

| 模块 | 方法 | 状态 | 说明 |
| --- | --- | --- | --- |
| desktop_lyrics.rs | `desktop_lyrics_open` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词窗口桥接；GPUI 使用独立桌面歌词窗口 |
| desktop_lyrics.rs | `desktop_lyrics_close` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词窗口桥接；GPUI 由 DesktopLyricsView 直接关闭 |
| desktop_lyrics.rs | `dlyrics_set_state` | 历史遗留（GPUI 不适用） | 旧 WebView 歌词状态 IPC；GPUI 使用共享快照 |
| desktop_lyrics.rs | `dlyrics_get_state` | 历史遗留（GPUI 不适用） | 旧 WebView 歌词状态 IPC；GPUI 使用共享快照 |
| desktop_lyrics.rs | `dlyrics_media_control` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词媒体控制桥接；GPUI 由主窗口直接处理 |
| desktop_lyrics.rs | `desktop_lyrics_unlock` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词解锁桥接；GPUI 直接切换锁定状态 |
| desktop_lyrics.rs | `desktop_lyrics_set_always_top` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词置顶设置；GPUI 窗口始终置顶 |
| desktop_lyrics.rs | `desktop_lyrics_is_open` | 历史遗留（GPUI 不适用） | 旧 WebView 桌面歌词状态查询；GPUI 以窗口句柄判断 |
| desktop_lyrics.rs | `dlyrics_menubar_line` | 真实缺口 | Linux 菜单栏歌词为空实现，GPUI 尚未接入 |
| desktop_lyrics.rs | `menubar_extension_install` | 真实缺口 | Linux 菜单栏歌词扩展安装未实现 |
| desktop_lyrics.rs | `dlyrics_taskbar_line` | 等价入口已接入 | UI 直接调用 host.taskbar_lyrics_push_line |
| desktop_lyrics.rs | `taskbar_lyrics_set_enabled` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| desktop_lyrics.rs | `taskbar_lyrics_list_displays` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| desktop_lyrics.rs | `taskbar_lyrics_set_display` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| desktop_lyrics.rs | `dlyrics_taskbar_set_lines` | 等价入口已接入 | UI 直接调用 host.taskbar_lyrics_set_lines |
| desktop_lyrics.rs | `dlyrics_taskbar_color` | 等价入口已接入 | UI 直接调用 host.taskbar_lyrics_set_color |
| download/mod.rs | `prepare_playlist_download_dir` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `cleanup_empty_download_subdir` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `like_online` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `download_online` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `liked_online_list` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `downloaded_online_list` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `recent_online_list` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `save_dir_get` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| download/mod.rs | `save_dir_set` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_search` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_search_suggest` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_search_typed` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_singer_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_album_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_play` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_lyric` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_qr_create` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_qr_check` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_status` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_logout` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_toplists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_toplist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_random_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_playlist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_user_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| kugou.rs | `kugou_import_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `list_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `get_scan_state` | 等价入口已接入 | CoreService::scan_state 直接读取 core.scan_last 快照 |
| library.rs | `list_folders` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `add_folder` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `remove_folder` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `rescan` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `open_folder` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `drop_paths` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `like_track` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `like_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `delete_track` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `delete_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| library.rs | `update_track_tags` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `get_lyrics` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `search_local_lyric_candidates` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `apply_local_lyric_candidate` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `clear_local_lyric_match` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `export_lyric_to_file` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| lyrics.rs | `export_local_lyric` | 历史遗留（GPUI 不适用） | 旧 sidecar/内嵌歌词写回接口；UI 改为导出 LRC（export_lyric_to_file） |
| navidrome.rs | `navidrome_save` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_connect` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_forget` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_search` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_albums` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_album_songs` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_all_songs` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_play` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| navidrome.rs | `navidrome_lyric` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_search` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_search_suggest` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_search_typed` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_artist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_album_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_playlist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_play` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_status` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_qr_create` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_qr_check` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_like_list` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_like` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_lyric` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_logout` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_toplists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_toplist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_random_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_daily_recommend` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_personal_fm` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_user_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| netease.rs | `netease_import_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `list_output_devices` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_output_device` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `engine_preload_next` | 等价入口已接入 | CoreService::set_preload_track 直接调用 engine.set_preload（带 revision/seq） |
| playback.rs | `play_track` | 等价入口已接入 | CoreService::play_track_async 用 engine.play_requested 异步起播（带请求令牌） |
| playback.rs | `set_wasapi_exclusive` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `play_pause` | 等价入口已接入 | toggle_play 组合 CoreService::pause/resume 与异步起播 |
| playback.rs | `get_play_state` | 等价入口已接入 | CoreService::snapshot 直接读取 engine.snapshot |
| playback.rs | `pause` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `resume` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `stop` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `seek` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_volume_live` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_volume` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_speed` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_eq` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `set_audio_dsp` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `fx_set_enabled` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playback.rs | `sleep_timer_set` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `list_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `get_playlist_entries` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `create_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `delete_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `delete_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `rename_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `reorder_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `add_to_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `add_tracks_to_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `export_playlist_m3u` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `import_playlist_m3u` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `remove_from_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `add_online_to_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `save_queue_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `add_online_tracks_to_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `remove_playlist_entry` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `remove_playlist_entries` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `save_manual_order` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `get_manual_order` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| playlists.rs | `reorder_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_search` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_search_suggest` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_play` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_lyric` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_qr_create` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_qr_check` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_wx_qr_create` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_wx_qr_check` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_status` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_logout` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_toplists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_toplist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_random_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_user_playlists` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_import_playlist` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_search_typed` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_singer_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_album_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| qq.rs | `qq_playlist_tracks` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| recognize.rs | `recognize_stop` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| recognize.rs | `recognize_start` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `set_play_quality` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `set_close_action` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `get_settings` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `set_auto_update` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `get_cache_dir` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `set_cache_dir` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `clear_cache` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `cache_stats` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `set_cache_limit` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `global_hotkeys_get` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| settings.rs | `global_hotkeys_set` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| skin.rs | `asset_scope_allow` | 历史遗留（GPUI 不适用） | 旧 WebView asset:// 协议放行；GPUI 直接读取本地皮肤路径 |
| skin.rs | `prepare_skin_image` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| skin.rs | `remove_skin_image` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| sources.rs | `list_sources` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| sources.rs | `add_source` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| sources.rs | `delete_source` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| sources.rs | `play_source` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| updater.rs | `check_update` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| updater.rs | `auto_check_update` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| updater.rs | `download_update` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| updater.rs | `cancel_update_download` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| updater.rs | `install_update` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_list_servers` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_save_server` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_delete_server` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_list_dir` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_play` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| webdav.rs | `webdav_lyric` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| window.rs | `enter_mini_mode` | 等价入口已接入 | MainWindow::toggle_mini 直接调整 GPUI 窗口尺寸 |
| window.rs | `exit_mini_mode` | 等价入口已接入 | MainWindow::toggle_mini 直接恢复 GPUI 窗口尺寸 |
| window.rs | `set_fullscreen` | 真实缺口 | GPUI 主窗口尚无全屏切换入口 |
| window.rs | `trim_memory` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| window.rs | `main_paint_ready` | 历史遗留（GPUI 不适用） | 旧 WebView 首帧钩子；GPUI 无对应启动时序 |
| window.rs | `drain_wake_events` | 历史遗留（GPUI 不适用） | 旧 WebView 唤醒事件通道；GPUI 使用 EventBus 与 CoreSignal |
| window.rs | `get_app_info` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |
| window.rs | `open_url` | UI 已接入 | app 中存在同名调用或 CoreService 包装 |

合计 187 个公开 API：UI 已接入 162 个，等价入口已接入 10 个，历史遗留（GPUI 不适用） 12 个，真实缺口 3 个。

真实缺口清单：desktop_lyrics::dlyrics_menubar_line、desktop_lyrics::menubar_extension_install、window::set_fullscreen（共 3 项：Linux 菜单栏歌词未实现、GPUI 主窗口暂无全屏切换入口）。
