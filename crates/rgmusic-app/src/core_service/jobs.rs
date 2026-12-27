#![allow(dead_code)]

//! Interactive job dispatch for the P5/P7 capabilities exposed in the GPUI shell.
//!
//! All core API calls run on the dedicated interactive task pool and report
//! their outcome back to `MainWindow` via `CoreSignal`, so no network or disk
//! work blocks a GPUI render frame.

use std::collections::HashMap;
use std::sync::Arc;

use rgmusic_core::api::playlists::{OnlinePlaylistBatchItem, QueueRow};
use rgmusic_core::db;
use rgmusic_core::host::GlobalHotkeysConfig;
use rgmusic_core::models::LyricsPayload;
use rgmusic_core::AppCore;

use crate::online::{parse_cards, parse_songs, OnlineSource, OnlineTrack};

use super::{spawn_task, CoreService, CoreSignal};

fn to_value<T: serde::Serialize>(value: T) -> Result<serde_json::Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

fn online_track_to_batch(track: &OnlineTrack) -> OnlinePlaylistBatchItem {
    OnlinePlaylistBatchItem {
        kind: track.source.key().to_string(),
        rid: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        cover: track.cover.clone(),
        duration_ms: track.duration_ms as i64,
        media_mid: track.media_mid.clone(),
        vip: track.vip,
    }
}

impl CoreService {
    fn report(&self, result: Result<String, String>, reload: bool) {
        match result {
            Ok(message) => {
                if reload {
                    let _ = self.signal_tx.send_blocking(CoreSignal::LibraryReloaded);
                }
                let _ = self.signal_tx.send_blocking(CoreSignal::ActionDone(message));
            }
            Err(error) => {
                let _ = self.signal_tx.send_blocking(CoreSignal::Error(error));
            }
        }
    }

    fn run_unit<F>(&self, reload: bool, job: F)
    where
        F: FnOnce(Arc<AppCore>) -> Result<String, String> + Send + 'static,
    {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match job(core) {
                Ok(message) => {
                    if reload {
                        let _ = tx.send_blocking(CoreSignal::LibraryReloaded);
                    }
                    let _ = tx.send_blocking(CoreSignal::ActionDone(message));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    fn run_value<F, T>(&self, kind: &'static str, done: Option<&'static str>, job: F)
    where
        F: FnOnce(Arc<AppCore>) -> Result<T, String> + Send + 'static,
        T: serde::Serialize + Send + 'static,
    {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match job(core).and_then(to_value) {
                Ok(value) => {
                    let _ = tx.send_blocking(CoreSignal::ValueResult { kind, value });
                    if let Some(message) = done {
                        let _ = tx.send_blocking(CoreSignal::ActionDone(message.into()));
                    }
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    fn run_detail<F, T>(&self, source: OnlineSource, title: String, job: F)
    where
        F: FnOnce(Arc<AppCore>) -> Result<T, String> + Send + 'static,
        T: serde::Serialize + Send + 'static,
    {
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match job(core).and_then(to_value) {
                Ok(value) => {
                    let tracks = parse_songs(source, &value);
                    let cards = if value.get("songs").is_some() || value.get("items").is_some() {
                        parse_cards(&value, &["id", "playlistId", "disstid", "albumId"])
                    } else {
                        parse_cards(&value, &["id", "playlistId", "disstid", "albumId", "mid", "album_mid"])
                    };
                    let _ = tx.send_blocking(CoreSignal::OnlineDetail {
                        title,
                        tracks,
                        cards,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    // -----------------------------------------------------------------------
    // Sleep timer persistence
    // -----------------------------------------------------------------------

    /// Read persisted sleep deadline (epoch milliseconds), if any.
    pub fn sleep_deadline_get(&self) -> Option<u64> {
        let conn = self.core.db.lock();
        db::get_setting(&conn, "sleep_deadline_ms")
            .and_then(|raw| raw.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
    }

    /// Persist and arm/clear the sleep deadline in both core engine and settings.
    pub fn sleep_deadline_set(&self, epoch_ms: u64) {
        {
            let conn = self.core.db.lock();
            if epoch_ms == 0 {
                // Setting an empty value keeps the key present but inert.
                db::set_setting(&conn, "sleep_deadline_ms", "");
            } else {
                db::set_setting(&conn, "sleep_deadline_ms", &epoch_ms.to_string());
            }
        }
        self.set_sleep_deadline(epoch_ms);
    }

    // -----------------------------------------------------------------------
    // Playlist management
    // -----------------------------------------------------------------------

    pub fn playlist_rename(&self, id: i64, name: String) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::rename_playlist(&core, id, name))?;
            Ok("歌单已重命名".into())
        });
    }

    pub fn playlist_delete(&self, id: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::delete_playlist(&core, id))?;
            Ok("歌单已删除".into())
        });
    }

    pub fn playlist_delete_many(&self, ids: Vec<i64>) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::delete_playlists(&core, ids.clone()))?;
            Ok(format!("已删除 {} 个歌单", ids.len()))
        });
    }

    pub fn playlist_reorder(&self, ids: Vec<i64>) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::reorder_playlists(&core, ids))?;
            Ok("歌单顺序已更新".into())
        });
    }

    pub fn playlist_add_track(&self, playlist_id: i64, track_id: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::add_to_playlist(&core, playlist_id, track_id))?;
            Ok("已添加到歌单".into())
        });
    }

    pub fn playlist_add_tracks(&self, playlist_id: i64, track_ids: Vec<i64>) {
        let count = track_ids.len();
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::add_tracks_to_playlist(
                &core,
                playlist_id,
                track_ids,
            ))?;
            Ok(format!("已添加 {count} 首到歌单"))
        });
    }

    pub fn playlist_export_m3u(&self, playlist_id: i64, path: String) {
        self.run_unit(false, move |core| {
            let n = pollster::block_on(rgmusic_core::api::export_playlist_m3u(
                &core, playlist_id, path,
            ))?;
            Ok(format!("已导出 {n} 首到 M3U"))
        });
    }

    pub fn playlist_import_m3u(&self, name: String, path: String) {
        self.run_unit(true, move |core| {
            let value = pollster::block_on(rgmusic_core::api::import_playlist_m3u(
                &core, name, path,
            ))?;
            let n = value.get("added").and_then(|v| v.as_u64()).unwrap_or(0);
            Ok(format!("已从 M3U 导入 {n} 首"))
        });
    }

    pub fn playlist_remove_track(&self, playlist_id: i64, track_id: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::remove_from_playlist(
                &core, playlist_id, track_id,
            ))?;
            Ok("已从歌单移除".into())
        });
    }

    pub fn playlist_add_online(&self, playlist_id: i64, track: OnlineTrack) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::add_online_to_playlist(
                &core,
                playlist_id,
                track.source.key().to_string(),
                track.id.clone(),
                track.title.clone(),
                (!track.artist.is_empty()).then_some(track.artist.clone()),
                (!track.album.is_empty()).then_some(track.album.clone()),
                (!track.cover.is_empty()).then_some(track.cover.clone()),
                Some(track.duration_ms as i64),
                (!track.media_mid.is_empty()).then_some(track.media_mid.clone()),
                Some(track.vip),
            ))?;
            Ok("已添加到歌单".into())
        });
    }

    pub fn playlist_save_queue(&self, name: String, rows: Vec<QueueRow>) {
        self.run_unit(true, move |core| {
            let id = pollster::block_on(rgmusic_core::api::save_queue_playlist(
                &core, name, rows,
            ))?;
            Ok(format!("播放队列已保存为歌单 #{id}"))
        });
    }

    pub fn playlist_add_online_tracks(&self, playlist_id: i64, tracks: Vec<OnlineTrack>) {
        let count = tracks.len();
        let rows: Vec<OnlinePlaylistBatchItem> = tracks.iter().map(online_track_to_batch).collect();
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::add_online_tracks_to_playlist(
                &core, playlist_id, rows,
            ))?;
            Ok(format!("已添加 {count} 首在线曲目"))
        });
    }

    pub fn playlist_remove_entry(&self, rowid: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::remove_playlist_entry(&core, rowid))?;
            Ok("已从歌单移除".into())
        });
    }

    pub fn playlist_remove_entries(&self, rowids: Vec<i64>) {
        let count = rowids.len();
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::remove_playlist_entries(&core, rowids))?;
            Ok(format!("已移除 {count} 项"))
        });
    }

    pub fn playlist_save_manual_order(&self, list: String, keys: Vec<String>) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::save_manual_order(&core, list, keys))?;
            Ok("手动排序已保存".into())
        });
    }

    pub fn playlist_get_manual_order(&self, list: String) {
        self.run_value("manual_order", None, move |core| {
            pollster::block_on(rgmusic_core::api::get_manual_order(&core, list))
        });
    }

    pub fn playlist_reorder_entries(&self, playlist_id: i64, rowids: Vec<i64>) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::reorder_playlist(
                &core, playlist_id, rowids,
            ))?;
            Ok("歌单曲目顺序已更新".into())
        });
    }

    pub fn playlist_get_entries(&self, playlist_id: i64) {
        self.run_value("playlist_entries", None, move |core| {
            pollster::block_on(rgmusic_core::api::get_playlist_entries(&core, playlist_id))
        });
    }

    // -----------------------------------------------------------------------
    // Local lyric matching & export
    // -----------------------------------------------------------------------

    pub fn lyric_search_candidates(
        &self,
        track_id: i64,
        keyword: String,
        title: String,
        artist: String,
        duration_ms: u64,
    ) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            let result = pollster::block_on(rgmusic_core::api::search_local_lyric_candidates(
                &core, keyword, title, artist, duration_ms,
            ));
            match result {
                Ok(candidates) => {
                    let _ = tx.send_blocking(CoreSignal::LyricCandidates {
                        track_id,
                        candidates,
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn lyric_apply_candidate(&self, track_id: i64, source: String, rid: String) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::apply_local_lyric_candidate(
                &core, track_id, source, rid,
            ))?;
            Ok("歌词匹配已应用".into())
        });
    }

    pub fn lyric_clear_match(&self, track_id: i64) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::clear_local_lyric_match(&core, track_id))?;
            Ok("已清除本地歌词匹配".into())
        });
    }

    pub fn lyric_export(&self, track_id: i64, mode: String, payload: LyricsPayload) {
        self.run_unit(false, move |core| {
            let path = pollster::block_on(rgmusic_core::api::export_local_lyric(
                &core, track_id, mode, payload,
            ))?;
            Ok(format!("歌词已导出：{path}"))
        });
    }

    // -----------------------------------------------------------------------
    // Downloads, library, devices & settings
    // -----------------------------------------------------------------------

    pub fn download_prepare_playlist_dir(&self, name: String) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::prepare_playlist_download_dir(&core, name)) {
                Ok(path) => {
                    let _ = tx.send_blocking(CoreSignal::ValueResult {
                        kind: "download_dir",
                        value: serde_json::json!({ "path": path }),
                    });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn download_cleanup_subdir(&self, sub_dir: String) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::cleanup_empty_download_subdir(&core, sub_dir))?;
            Ok("已清理空下载目录".into())
        });
    }

    pub fn download_liked_list(&self) {
        self.run_value("liked_online", None, |core| {
            pollster::block_on(rgmusic_core::api::liked_online_list(&core))
        });
    }

    pub fn download_recent_list(&self) {
        self.run_value("recent_online", None, |core| {
            pollster::block_on(rgmusic_core::api::recent_online_list(&core))
        });
    }

    pub fn save_dir_get(&self) {
        self.run_value("save_dir", None, |core| {
            pollster::block_on(rgmusic_core::api::save_dir_get(&core))
        });
    }

    pub fn save_dir_set(&self, dir: String) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::save_dir_set(&core, dir))?;
            Ok("下载目录已更新".into())
        });
    }

    pub fn library_list_folders(&self) {
        self.run_value("folders", None, |core| {
            pollster::block_on(rgmusic_core::api::list_folders(&core))
        });
    }

    pub fn library_remove_folder(&self, id: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::remove_folder(&core, id))?;
            Ok("文件夹已从曲库移除".into())
        });
    }

    pub fn library_open_folder(&self, path: String) {
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::open_folder(path)) {
                Ok(()) => {}
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn library_drop_paths(&self, paths: Vec<String>) {
        self.run_unit(true, move |core| {
            let result = pollster::block_on(rgmusic_core::api::drop_paths(&core, paths))?;
            Ok(format!(
                "已导入 {} 个文件夹、{} 首曲目",
                result.folders_added,
                result.tracks_added.len()
            ))
        });
    }

    pub fn library_delete_track(&self, id: i64) {
        self.run_unit(true, move |core| {
            pollster::block_on(rgmusic_core::api::delete_track(&core, id))?;
            Ok("曲目已删除".into())
        });
    }

    pub fn output_devices_list(&self) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::list_output_devices(&core)) {
                Ok(value) => {
                    let devices = value
                        .get("devices")
                        .or_else(|| value.as_array().map(|_| &value))
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|item| {
                                    item.as_str()
                                        .map(|s| s.to_string())
                                        .or_else(|| {
                                            item.get("name")
                                                .or_else(|| item.get("id"))
                                                .and_then(|v| v.as_str())
                                                .map(|s| s.to_string())
                                        })
                                        .unwrap_or_default()
                                })
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let _ = tx.send_blocking(CoreSignal::OutputDevices(devices));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn output_device_set(&self, name: Option<String>) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::set_output_device(&core, name.clone()))?;
            Ok(match name {
                Some(n) => format!("输出设备已切换：{n}"),
                None => "已恢复默认输出设备".into(),
            })
        });
    }

    pub fn audio_dsp_set(&self, replay_gain: Option<bool>, pitch_preserve: Option<bool>) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::set_audio_dsp(
                &core,
                replay_gain,
                pitch_preserve,
            ))?;
            Ok("音频 DSP 设置已保存".into())
        });
    }

    pub fn fx_set_enabled(&self, enabled: bool) {
        self.run_unit(false, move |core| {
            rgmusic_core::api::fx_set_enabled(&core, enabled);
            Ok(if enabled { "音效已开启" } else { "音效已关闭" }.into())
        });
    }

    pub fn cache_dir_get(&self) {
        self.run_value("cache_dir", None, |core| {
            pollster::block_on(rgmusic_core::api::get_cache_dir(&core))
        });
    }

    pub fn cache_dir_set(&self, dir: Option<String>) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::set_cache_dir(&core, dir))?;
            Ok("缓存目录已更新".into())
        });
    }

    pub fn cache_limit_set(&self, bytes: u64) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::set_cache_limit(&core, bytes))?;
            Ok("缓存上限已更新".into())
        });
    }

    /// Load persisted hotkey config from DB and re-register with the OS.
    /// (Startup `HotkeyService::start` only registers defaults because the DB
    /// is opened after hotkey init; this applies the user's saved bindings.)
    pub fn apply_saved_hotkeys(&self) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            let config = {
                let conn = core.db.lock();
                let enabled = db::get_setting(&conn, "global_hotkeys_enabled")
                    .map(|s| s != "false")
                    .unwrap_or(true);
                let mut bindings = rgmusic_core::host::default_bindings();
                if let Some(raw) = db::get_setting(&conn, "global_hotkeys_map") {
                    if let Ok(parsed) =
                        serde_json::from_str::<HashMap<String, String>>(&raw)
                    {
                        for action in rgmusic_core::host::GLOBAL_ACTIONS {
                            if let Some(v) = parsed.get(action) {
                                bindings.insert(action.to_string(), v.trim().to_string());
                            }
                        }
                    }
                }
                GlobalHotkeysConfig { enabled, bindings }
            };
            match pollster::block_on(rgmusic_core::api::global_hotkeys_set(&core, config)) {
                Ok(status) => {
                    let _ = tx.send_blocking(CoreSignal::HotkeysStatus(status));
                }
                Err(error) => {
                    log::warn!("[hotkeys] 恢复已保存的全局快捷键失败: {error}");
                }
            }
        });
    }

    pub fn global_hotkeys_get(&self) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::global_hotkeys_get(&core)) {
                Ok(status) => {
                    let _ = tx.send_blocking(CoreSignal::HotkeysStatus(status));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn global_hotkeys_set(&self, config: GlobalHotkeysConfig) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            match pollster::block_on(rgmusic_core::api::global_hotkeys_set(&core, config)) {
                Ok(status) => {
                    let _ = tx.send_blocking(CoreSignal::HotkeysStatus(status));
                    let _ = tx.send_blocking(CoreSignal::ActionDone("全局快捷键已保存".into()));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn sources_list(&self) {
        self.run_value("sources_list", None, |core| {
            pollster::block_on(rgmusic_core::api::list_sources(&core))
        });
    }

    pub fn source_add(&self, url: String, title: String) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            let result: Result<_, String> = pollster::block_on(async {
                rgmusic_core::api::add_source(&core, url, Some(title)).await?;
                rgmusic_core::api::list_sources(&core).await
            });
            match result {
                Ok(items) => {
                    if let Ok(value) = serde_json::to_value(items) {
                        let _ = tx.send_blocking(CoreSignal::ValueResult {
                            kind: "sources_list",
                            value,
                        });
                    }
                    let _ = tx.send_blocking(CoreSignal::ActionDone("音源已添加".into()));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn source_delete(&self, id: i64) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            let result: Result<_, String> = pollster::block_on(async {
                rgmusic_core::api::delete_source(&core, id).await?;
                rgmusic_core::api::list_sources(&core).await
            });
            match result {
                Ok(items) => {
                    if let Ok(value) = serde_json::to_value(items) {
                        let _ = tx.send_blocking(CoreSignal::ValueResult {
                            kind: "sources_list",
                            value,
                        });
                    }
                    let _ = tx.send_blocking(CoreSignal::ActionDone("音源已删除".into()));
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn source_play(&self, id: i64) {
        let req_id = self.next_request();
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::play_source(&core, req_id, id))?;
            Ok("正在解析并播放音源".into())
        });
    }

    /// Startup auto update check respecting the `auto_update` preference.
    /// Reuses `check_update` (`UpdateChecked` signal -> existing update modal)
    /// instead of the unconsumed `update://available` event bus channel.
    pub fn auto_check_update(&self) {
        if cfg!(debug_assertions) {
            return;
        }
        let enabled = {
            let conn = self.core.db.lock();
            db::get_setting(&conn, "auto_update")
                .map(|s| s != "false")
                .unwrap_or(true)
        };
        if !enabled {
            return;
        }
        let core = self.core.clone();
        let tx = self.signal_tx.clone();
        spawn_task(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            match pollster::block_on(rgmusic_core::api::check_update(&core)) {
                Ok(info) => {
                    let _ = tx.send_blocking(CoreSignal::UpdateChecked(info));
                }
                Err(message) => {
                    let _ = tx.send_blocking(CoreSignal::Error(message));
                }
            }
        });
    }

    pub fn trim_memory(&self) {
        let core = self.core.clone();
        spawn_task(move || {
            rgmusic_core::api::trim_memory(&core);
        });
    }

    pub fn get_app_info(&self) {
        self.run_value("app_info", None, |core| {
            pollster::block_on(rgmusic_core::api::get_app_info(&core))
        });
    }

    // -----------------------------------------------------------------------
    // Online sources & Navidrome
    // -----------------------------------------------------------------------

    pub fn online_status(&self, source: OnlineSource) {
        self.run_value("source_status", None, move |core| match source {
            OnlineSource::Netease => pollster::block_on(rgmusic_core::api::netease_status(&core)),
            OnlineSource::Qq => pollster::block_on(rgmusic_core::api::qq_status(&core)),
            OnlineSource::Kugou => pollster::block_on(rgmusic_core::api::kugou_status(&core)),
            OnlineSource::Bilibili => pollster::block_on(rgmusic_core::api::bilibili_status(&core)),
            OnlineSource::Navidrome => Ok(serde_json::json!({ "connected": true })),
        });
    }

    pub fn online_logout(&self, source: OnlineSource) {
        self.run_unit(false, move |core| match source {
            OnlineSource::Netease => pollster::block_on(rgmusic_core::api::netease_logout(&core)),
            OnlineSource::Qq => pollster::block_on(rgmusic_core::api::qq_logout(&core)),
            OnlineSource::Kugou => pollster::block_on(rgmusic_core::api::kugou_logout(&core)),
            OnlineSource::Bilibili => pollster::block_on(rgmusic_core::api::bilibili_logout(&core)),
            OnlineSource::Navidrome => Ok(()),
        }
        .map(|_| "已退出登录".to_string()));
    }

    pub fn online_suggest(&self, source: OnlineSource, keyword: String) {
        let tx = self.signal_tx.clone();
        let core = self.core.clone();
        spawn_task(move || {
            let result: Result<Vec<String>, String> = pollster::block_on(async {
                let value = match source {
                    OnlineSource::Netease => {
                        to_value(rgmusic_core::api::netease_search_suggest(&core, keyword).await?)
                    }
                    OnlineSource::Qq => {
                        to_value(rgmusic_core::api::qq_search_suggest(keyword).await?)
                    }
                    OnlineSource::Kugou => {
                        to_value(rgmusic_core::api::kugou_search_suggest(keyword).await?)
                    }
                    _ => return Ok(Vec::new()),
                }?;
                let mut out = Vec::new();
                if let Some(arr) = value.get("items").and_then(|v| v.as_array()) {
                    for item in arr {
                        let text = item
                            .as_str()
                            .or_else(|| item.get("text").and_then(|v| v.as_str()))
                            .or_else(|| item.get("name").and_then(|v| v.as_str()))
                            .or_else(|| item.get("keyword").and_then(|v| v.as_str()));
                        if let Some(s) = text {
                            if !s.is_empty() && !out.contains(&s.to_string()) {
                                out.push(s.to_string());
                            }
                        }
                    }
                }
                Ok(out)
            });
            match result {
                Ok(items) => {
                    let _ = tx.send_blocking(CoreSignal::OnlineSuggestions { source, items });
                }
                Err(error) => {
                    let _ = tx.send_blocking(CoreSignal::Error(error));
                }
            }
        });
    }

    pub fn online_typed_search(
        &self,
        source: OnlineSource,
        keyword: String,
        search_type: String,
        page: i64,
    ) {
        let title = format!("{} · {} 搜索", source.label(), keyword);
        match source {
            OnlineSource::Netease => self.run_detail(source, title, move |core| {
                pollster::block_on(rgmusic_core::api::netease_search_typed(
                    &core, keyword, search_type, Some(page),
                ))
            }),
            OnlineSource::Qq => self.run_detail(source, title, move |_core| {
                pollster::block_on(rgmusic_core::api::qq_search_typed(
                    keyword, search_type, Some(page),
                ))
            }),
            OnlineSource::Kugou => self.run_detail(source, title, move |_core| {
                pollster::block_on(rgmusic_core::api::kugou_search_typed(
                    keyword, search_type, Some(page),
                ))
            }),
            _ => {
                self.online_search(source, keyword, page);
            }
        }
    }

    pub fn online_random_playlist(&self, source: OnlineSource) {
        let title = format!("{} · 随机歌单", source.label());
        match source {
            OnlineSource::Netease => self.run_detail(source, title, |core| {
                pollster::block_on(rgmusic_core::api::netease_random_playlist(&core))
            }),
            OnlineSource::Qq => self.run_detail(source, title, |_core| {
                pollster::block_on(rgmusic_core::api::qq_random_playlist())
            }),
            OnlineSource::Kugou => self.run_detail(source, title, |core| {
                pollster::block_on(rgmusic_core::api::kugou_random_playlist(&core))
            }),
            _ => {}
        }
    }

    pub fn online_user_playlists(&self, source: OnlineSource) {
        let title = format!("{} · 我的歌单", source.label());
        match source {
            OnlineSource::Netease => self.run_detail(source, title, |core| {
                pollster::block_on(rgmusic_core::api::netease_user_playlists(&core))
            }),
            OnlineSource::Qq => self.run_detail(source, title, |core| {
                pollster::block_on(rgmusic_core::api::qq_user_playlists(&core))
            }),
            OnlineSource::Kugou => self.run_detail(source, title, |core| {
                pollster::block_on(rgmusic_core::api::kugou_user_playlists(&core))
            }),
            _ => {}
        }
    }

    pub fn online_import_playlist(&self, source: OnlineSource, remote_pid: String, name: String) {
        self.run_unit(true, move |core| match source {
            OnlineSource::Netease => {
                let id = remote_pid.parse::<i64>().map_err(|e| e.to_string())?;
                pollster::block_on(rgmusic_core::api::netease_import_playlist(&core, id, name))
            }
            OnlineSource::Qq => {
                let id = remote_pid.parse::<i64>().map_err(|e| e.to_string())?;
                pollster::block_on(rgmusic_core::api::qq_import_playlist(&core, id, name))
            }
            OnlineSource::Kugou => {
                pollster::block_on(rgmusic_core::api::kugou_import_playlist(&core, remote_pid, name))
            }
            _ => Err("当前音源不支持导入歌单".into()),
        }
        .map(|_| "歌单已导入".to_string()));
    }

    pub fn online_collection(
        &self,
        source: OnlineSource,
        kind: &str,
        id: String,
        page: i64,
    ) {
        let title = match kind {
            "artist" => format!("{} · 歌手曲目", source.label()),
            "album" => format!("{} · 专辑曲目", source.label()),
            "playlist" => format!("{} · 歌单曲目", source.label()),
            "bili_space" => format!("B 站 · 空间投稿 ({id})"),
            "bili_fav" => format!("B 站 · 收藏夹 ({id})"),
            _ => format!("{} · 详情", source.label()),
        };
        let kind = kind.to_string();
        match (source, kind.as_str()) {
            (OnlineSource::Netease, "artist") => {
                let id = match id.parse::<i64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |core| {
                    pollster::block_on(rgmusic_core::api::netease_artist_tracks(&core, id))
                });
            }
            (OnlineSource::Netease, "album") => {
                let id = match id.parse::<i64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |core| {
                    pollster::block_on(rgmusic_core::api::netease_album_tracks(&core, id))
                });
            }
            (OnlineSource::Netease, "playlist") => {
                let id = match id.parse::<i64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |core| {
                    pollster::block_on(rgmusic_core::api::netease_playlist_tracks(&core, id))
                });
            }
            (OnlineSource::Qq, "artist") => self.run_detail(source, title, move |_core| {
                pollster::block_on(rgmusic_core::api::qq_singer_tracks(id, Some(page)))
            }),
            (OnlineSource::Qq, "album") => self.run_detail(source, title, move |_core| {
                pollster::block_on(rgmusic_core::api::qq_album_tracks(id))
            }),
            (OnlineSource::Qq, "playlist") => {
                let id = match id.parse::<i64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |_core| {
                    pollster::block_on(rgmusic_core::api::qq_playlist_tracks(id))
                });
            }
            (OnlineSource::Kugou, "artist") => {
                let id = match id.parse::<u64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |_core| {
                    pollster::block_on(rgmusic_core::api::kugou_singer_tracks(id, Some(page)))
                });
            }
            (OnlineSource::Kugou, "album") => {
                let id = match id.parse::<u64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |_core| {
                    pollster::block_on(rgmusic_core::api::kugou_album_tracks(id, Some(page)))
                });
            }
            (OnlineSource::Kugou, "playlist") => self.run_detail(source, title, move |core| {
                pollster::block_on(rgmusic_core::api::kugou_playlist_tracks(&core, id))
            }),
            (OnlineSource::Bilibili, "bili_space") => {
                self.run_detail(source, title, move |_core| {
                    pollster::block_on(rgmusic_core::api::bilibili_space(id.clone(), "".into()))
                });
            }
            (OnlineSource::Bilibili, "bili_fav") => {
                let id = match id.parse::<i64>() { Ok(v) => v, Err(e) => { self.report(Err(e.to_string()), false); return; } };
                self.run_detail(source, title, move |_core| {
                    pollster::block_on(rgmusic_core::api::bilibili_fav_list(id, page))
                });
            }
            _ => self.report(Err("当前音源不支持打开此详情".into()), false),
        }
    }

    pub fn online_personal_fm(&self) {
        self.run_detail(OnlineSource::Netease, "网易云 · 私人 FM".into(), |core| {
            pollster::block_on(rgmusic_core::api::netease_personal_fm(&core))
        });
    }

    pub fn netease_like_list(&self) {
        self.run_value("netease_like_list", None, |core| {
            pollster::block_on(rgmusic_core::api::netease_like_list(&core))
        });
    }

    pub fn netease_like(&self, id: i64, like: bool) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::netease_like(&core, id, like))?;
            Ok(if like { "已喜欢" } else { "已取消喜欢" }.into())
        });
    }

    pub fn bilibili_space_more(&self, mid: String, order: String, pn: i64) {
        self.run_detail(OnlineSource::Bilibili, "B 站 · 空间投稿".into(), move |_core| {
            pollster::block_on(rgmusic_core::api::bilibili_space_more(mid.clone(), order.clone(), pn))
        });
    }

    pub fn bilibili_fav_folders(&self) {
        self.run_value("bili_fav_folders", None, |_core| {
            pollster::block_on(rgmusic_core::api::bilibili_fav_folders())
        });
    }

    pub fn bilibili_space_collection(&self, mid: String, id: i64, kind: String) {
        self.run_detail(OnlineSource::Bilibili, "B 站 · 收藏合集".into(), move |_core| {
            pollster::block_on(rgmusic_core::api::bilibili_space_collection(
                mid.clone(), id, kind.clone(),
            ))
        });
    }

    pub fn bilibili_video_info(&self, input: String) {
        self.run_value("bili_video_info", None, move |_core| {
            pollster::block_on(rgmusic_core::api::bilibili_video_info(input.clone()))
        });
    }

    pub fn nd_albums(&self, server: String, username: String) {
        self.run_value("nd_albums", None, move |core| {
            pollster::block_on(rgmusic_core::api::navidrome_albums(
                &core, server.clone(), username.clone(),
            ))
        });
    }

    pub fn nd_album_songs(&self, server: String, username: String, id: String) {
        self.run_detail(
            OnlineSource::Navidrome,
            "Navidrome · 专辑曲目".into(),
            move |core| {
                pollster::block_on(rgmusic_core::api::navidrome_album_songs(
                    &core, server.clone(), username.clone(), id.clone(),
                ))
            },
        );
    }

    pub fn nd_all_songs(&self, server: String, username: String, offset: u64) {
        self.run_detail(
            OnlineSource::Navidrome,
            "Navidrome · 全部歌曲".into(),
            move |core| {
                pollster::block_on(rgmusic_core::api::navidrome_all_songs(
                    &core, server.clone(), username.clone(), offset,
                ))
            },
        );
    }

    pub fn nd_forget(&self, server: String, username: String) {
        self.run_unit(false, move |core| {
            pollster::block_on(rgmusic_core::api::navidrome_forget(
                &core, server, username,
            ))?;
            Ok("已移除 Navidrome 连接".into())
        });
    }
}
