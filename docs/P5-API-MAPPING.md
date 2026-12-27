# P5 core API 映射清单

由 `crates/rgmusic-core/src/api` 与 `crates/rgmusic-app/src` 的当前源码核对生成。

- `UI 已接入`：`crates/rgmusic-app/src` 中存在同名函数的调用或 CoreService 包装入口（包括直接调用平台 host 的同功能入口）。
- `核心已映射`：核心层已实现并测试，但当前 GPUI 界面尚未调用/暴露该能力。

| 模块 | 方法 | 状态 |
| --- | --- | --- |
| bilibili.rs | `bilibili_add` | UI 已接入 |
| bilibili.rs | `bilibili_qr_create` | UI 已接入 |
| bilibili.rs | `bilibili_qr_check` | UI 已接入 |
| bilibili.rs | `bilibili_status` | UI 已接入 |
| bilibili.rs | `bilibili_logout` | UI 已接入 |
| bilibili.rs | `bilibili_lyric` | UI 已接入 |
| bilibili.rs | `bilibili_search` | UI 已接入 |
| bilibili.rs | `bilibili_space` | UI 已接入 |
| bilibili.rs | `bilibili_space_more` | UI 已接入 |
| bilibili.rs | `bilibili_fav_folders` | UI 已接入 |
| bilibili.rs | `bilibili_fav_list` | UI 已接入 |
| bilibili.rs | `bilibili_space_collection` | UI 已接入 |
| bilibili.rs | `bilibili_space_collection_more` | 核心已映射 |
| bilibili.rs | `bilibili_video_info` | UI 已接入 |
| bilibili.rs | `bilibili_play` | UI 已接入 |
| cover.rs | `fetch_cover` | 核心已映射 |
| cover.rs | `extract_cover_palette` | 核心已映射 |
| desktop_lyrics.rs | `desktop_lyrics_open` | 核心已映射 |
| desktop_lyrics.rs | `desktop_lyrics_close` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_set_state` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_get_state` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_media_control` | 核心已映射 |
| desktop_lyrics.rs | `desktop_lyrics_unlock` | 核心已映射 |
| desktop_lyrics.rs | `desktop_lyrics_set_always_top` | 核心已映射 |
| desktop_lyrics.rs | `desktop_lyrics_is_open` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_menubar_line` | 核心已映射 |
| desktop_lyrics.rs | `menubar_extension_install` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_taskbar_line` | 核心已映射 |
| desktop_lyrics.rs | `taskbar_lyrics_set_enabled` | UI 已接入 |
| desktop_lyrics.rs | `taskbar_lyrics_list_displays` | UI 已接入 |
| desktop_lyrics.rs | `taskbar_lyrics_set_display` | UI 已接入 |
| desktop_lyrics.rs | `dlyrics_taskbar_set_lines` | 核心已映射 |
| desktop_lyrics.rs | `dlyrics_taskbar_color` | 核心已映射 |
| download/mod.rs | `prepare_playlist_download_dir` | UI 已接入 |
| download/mod.rs | `cleanup_empty_download_subdir` | UI 已接入 |
| download/mod.rs | `like_online` | UI 已接入 |
| download/mod.rs | `download_online` | UI 已接入 |
| download/mod.rs | `liked_online_list` | UI 已接入 |
| download/mod.rs | `downloaded_online_list` | UI 已接入 |
| download/mod.rs | `recent_online_list` | UI 已接入 |
| download/mod.rs | `save_dir_get` | UI 已接入 |
| download/mod.rs | `save_dir_set` | UI 已接入 |
| kugou.rs | `kugou_search` | UI 已接入 |
| kugou.rs | `kugou_search_suggest` | UI 已接入 |
| kugou.rs | `kugou_search_typed` | UI 已接入 |
| kugou.rs | `kugou_singer_tracks` | UI 已接入 |
| kugou.rs | `kugou_album_tracks` | UI 已接入 |
| kugou.rs | `kugou_play` | UI 已接入 |
| kugou.rs | `kugou_lyric` | UI 已接入 |
| kugou.rs | `kugou_qr_create` | UI 已接入 |
| kugou.rs | `kugou_qr_check` | UI 已接入 |
| kugou.rs | `kugou_status` | UI 已接入 |
| kugou.rs | `kugou_logout` | UI 已接入 |
| kugou.rs | `kugou_toplists` | UI 已接入 |
| kugou.rs | `kugou_toplist_tracks` | UI 已接入 |
| kugou.rs | `kugou_random_playlist` | UI 已接入 |
| kugou.rs | `kugou_playlist_tracks` | UI 已接入 |
| kugou.rs | `kugou_user_playlists` | UI 已接入 |
| kugou.rs | `kugou_import_playlist` | UI 已接入 |
| library.rs | `list_tracks` | UI 已接入 |
| library.rs | `get_scan_state` | 核心已映射 |
| library.rs | `list_folders` | UI 已接入 |
| library.rs | `add_folder` | UI 已接入 |
| library.rs | `remove_folder` | UI 已接入 |
| library.rs | `rescan` | UI 已接入 |
| library.rs | `open_folder` | UI 已接入 |
| library.rs | `drop_paths` | UI 已接入 |
| library.rs | `like_track` | UI 已接入 |
| library.rs | `like_tracks` | UI 已接入 |
| library.rs | `delete_track` | UI 已接入 |
| library.rs | `delete_tracks` | UI 已接入 |
| library.rs | `update_track_tags` | UI 已接入 |
| lyrics.rs | `get_lyrics` | UI 已接入 |
| lyrics.rs | `search_local_lyric_candidates` | UI 已接入 |
| lyrics.rs | `apply_local_lyric_candidate` | UI 已接入 |
| lyrics.rs | `clear_local_lyric_match` | UI 已接入 |
| lyrics.rs | `export_local_lyric` | UI 已接入 |
| navidrome.rs | `navidrome_save` | UI 已接入 |
| navidrome.rs | `navidrome_connect` | UI 已接入 |
| navidrome.rs | `navidrome_forget` | UI 已接入 |
| navidrome.rs | `navidrome_search` | UI 已接入 |
| navidrome.rs | `navidrome_albums` | UI 已接入 |
| navidrome.rs | `navidrome_album_songs` | UI 已接入 |
| navidrome.rs | `navidrome_all_songs` | UI 已接入 |
| navidrome.rs | `navidrome_play` | UI 已接入 |
| navidrome.rs | `navidrome_lyric` | UI 已接入 |
| netease.rs | `netease_search` | UI 已接入 |
| netease.rs | `netease_search_suggest` | UI 已接入 |
| netease.rs | `netease_search_typed` | UI 已接入 |
| netease.rs | `netease_artist_tracks` | UI 已接入 |
| netease.rs | `netease_album_tracks` | UI 已接入 |
| netease.rs | `netease_playlist_tracks` | UI 已接入 |
| netease.rs | `netease_play` | UI 已接入 |
| netease.rs | `netease_status` | UI 已接入 |
| netease.rs | `netease_qr_create` | UI 已接入 |
| netease.rs | `netease_qr_check` | UI 已接入 |
| netease.rs | `netease_like_list` | UI 已接入 |
| netease.rs | `netease_like` | UI 已接入 |
| netease.rs | `netease_lyric` | UI 已接入 |
| netease.rs | `netease_logout` | UI 已接入 |
| netease.rs | `netease_toplists` | UI 已接入 |
| netease.rs | `netease_toplist_tracks` | UI 已接入 |
| netease.rs | `netease_random_playlist` | UI 已接入 |
| netease.rs | `netease_daily_recommend` | UI 已接入 |
| netease.rs | `netease_personal_fm` | UI 已接入 |
| netease.rs | `netease_user_playlists` | UI 已接入 |
| netease.rs | `netease_import_playlist` | UI 已接入 |
| playback.rs | `list_output_devices` | UI 已接入 |
| playback.rs | `set_output_device` | UI 已接入 |
| playback.rs | `engine_preload_next` | 核心已映射 |
| playback.rs | `play_track` | UI 已接入 |
| playback.rs | `set_wasapi_exclusive` | UI 已接入 |
| playback.rs | `play_pause` | 核心已映射 |
| playback.rs | `get_play_state` | 核心已映射 |
| playback.rs | `pause` | UI 已接入 |
| playback.rs | `resume` | UI 已接入 |
| playback.rs | `stop` | UI 已接入 |
| playback.rs | `seek` | UI 已接入 |
| playback.rs | `set_volume_live` | UI 已接入 |
| playback.rs | `set_volume` | UI 已接入 |
| playback.rs | `set_speed` | UI 已接入 |
| playback.rs | `set_eq` | UI 已接入 |
| playback.rs | `set_audio_dsp` | UI 已接入 |
| playback.rs | `fx_set_enabled` | UI 已接入 |
| playback.rs | `sleep_timer_set` | UI 已接入 |
| playlists.rs | `list_playlists` | UI 已接入 |
| playlists.rs | `get_playlist_entries` | UI 已接入 |
| playlists.rs | `create_playlist` | UI 已接入 |
| playlists.rs | `delete_playlist` | UI 已接入 |
| playlists.rs | `delete_playlists` | UI 已接入 |
| playlists.rs | `rename_playlist` | UI 已接入 |
| playlists.rs | `reorder_playlists` | UI 已接入 |
| playlists.rs | `add_to_playlist` | UI 已接入 |
| playlists.rs | `add_tracks_to_playlist` | UI 已接入 |
| playlists.rs | `export_playlist_m3u` | UI 已接入 |
| playlists.rs | `import_playlist_m3u` | UI 已接入 |
| playlists.rs | `remove_from_playlist` | UI 已接入 |
| playlists.rs | `add_online_to_playlist` | UI 已接入 |
| playlists.rs | `save_queue_playlist` | UI 已接入 |
| playlists.rs | `add_online_tracks_to_playlist` | UI 已接入 |
| playlists.rs | `remove_playlist_entry` | UI 已接入 |
| playlists.rs | `remove_playlist_entries` | UI 已接入 |
| playlists.rs | `save_manual_order` | UI 已接入 |
| playlists.rs | `get_manual_order` | UI 已接入 |
| playlists.rs | `reorder_playlist` | UI 已接入 |
| qq.rs | `qq_search` | UI 已接入 |
| qq.rs | `qq_search_suggest` | UI 已接入 |
| qq.rs | `qq_play` | UI 已接入 |
| qq.rs | `qq_lyric` | UI 已接入 |
| qq.rs | `qq_qr_create` | UI 已接入 |
| qq.rs | `qq_qr_check` | UI 已接入 |
| qq.rs | `qq_wx_qr_create` | 核心已映射 |
| qq.rs | `qq_wx_qr_check` | 核心已映射 |
| qq.rs | `qq_status` | UI 已接入 |
| qq.rs | `qq_logout` | UI 已接入 |
| qq.rs | `qq_toplists` | UI 已接入 |
| qq.rs | `qq_toplist_tracks` | UI 已接入 |
| qq.rs | `qq_random_playlist` | UI 已接入 |
| qq.rs | `qq_user_playlists` | UI 已接入 |
| qq.rs | `qq_import_playlist` | UI 已接入 |
| qq.rs | `qq_search_typed` | UI 已接入 |
| qq.rs | `qq_singer_tracks` | UI 已接入 |
| qq.rs | `qq_album_tracks` | UI 已接入 |
| qq.rs | `qq_playlist_tracks` | UI 已接入 |
| recognize.rs | `recognize_stop` | UI 已接入 |
| recognize.rs | `recognize_start` | UI 已接入 |
| settings.rs | `set_play_quality` | UI 已接入 |
| settings.rs | `set_close_action` | UI 已接入 |
| settings.rs | `get_settings` | UI 已接入 |
| settings.rs | `set_auto_update` | UI 已接入 |
| settings.rs | `get_cache_dir` | UI 已接入 |
| settings.rs | `set_cache_dir` | UI 已接入 |
| settings.rs | `clear_cache` | UI 已接入 |
| settings.rs | `cache_stats` | UI 已接入 |
| settings.rs | `set_cache_limit` | UI 已接入 |
| settings.rs | `global_hotkeys_get` | UI 已接入 |
| settings.rs | `global_hotkeys_set` | UI 已接入 |
| skin.rs | `asset_scope_allow` | 核心已映射 |
| skin.rs | `prepare_skin_image` | UI 已接入 |
| skin.rs | `remove_skin_image` | 核心已映射 |
| sources.rs | `list_sources` | UI 已接入 |
| sources.rs | `add_source` | UI 已接入 |
| sources.rs | `delete_source` | UI 已接入 |
| sources.rs | `play_source` | UI 已接入 |
| updater.rs | `check_update` | UI 已接入 |
| updater.rs | `auto_check_update` | UI 已接入 |
| updater.rs | `download_update` | UI 已接入 |
| updater.rs | `cancel_update_download` | UI 已接入 |
| updater.rs | `install_update` | UI 已接入 |
| window.rs | `enter_mini_mode` | 核心已映射 |
| window.rs | `exit_mini_mode` | 核心已映射 |
| window.rs | `set_fullscreen` | 核心已映射 |
| window.rs | `trim_memory` | UI 已接入 |
| window.rs | `main_paint_ready` | 核心已映射 |
| window.rs | `drain_wake_events` | 核心已映射 |
| window.rs | `get_app_info` | UI 已接入 |
| window.rs | `open_url` | UI 已接入 |

合计 197 个公开 API：UI 已接入 168 个，核心已映射 29 个。
