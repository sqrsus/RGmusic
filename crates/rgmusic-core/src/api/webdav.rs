//! WebDAV 音源 API：多服务器管理（密码存 keyring）、目录浏览、流式播放与边车歌词。

use std::sync::Arc;

use crate::db;
use crate::engine::TrackInfo;
use crate::webdav::{
    self, StreamAuth, WebDavListing, WebDavServer,
};
use crate::AppCore;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavSaveReq {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavSaveResult {
    pub server: WebDavServer,
    pub password_persisted: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavPlayReq {
    pub server_id: String,
    /// 相对服务器根目录的解码后路径（OnlineTrack.id）
    pub path: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub duration_ms: u64,
}

fn saved_servers_json(core: &AppCore) -> Option<String> {
    let conn = core.db.lock();
    db::get_setting(&conn, webdav::settings_key())
}

fn persist_servers_json(core: &AppCore, servers: &[WebDavServer]) {
    let conn = core.db.lock();
    db::set_setting(&conn, webdav::settings_key(), &webdav::dump_servers(servers));
}

pub async fn webdav_list_servers(core: &Arc<AppCore>) -> Result<Vec<WebDavServer>, String> {
    Ok(webdav::load_servers(saved_servers_json(core)))
}

pub async fn webdav_save_server(
    core: &Arc<AppCore>,
    req: WebDavSaveReq,
) -> Result<WebDavSaveResult, String> {
    let url = webdav::norm_base(&req.url)?;
    let username = req.username.trim().to_string();
    let existing_servers = webdav::load_servers(saved_servers_json(core));
    let edit_id = req.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let id = edit_id.map(str::to_string).unwrap_or_else(webdav::new_server_id);
    let name = if req.name.trim().is_empty() {
        url::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "WebDAV".to_string())
    } else {
        req.name.trim().to_string()
    };
    // 编辑且密码框留空时沿用已存密码
    let password = if req.password.is_empty() {
        webdav::get_password(&id)
    } else {
        req.password
    };
    let candidate = WebDavServer { id: id.clone(), name, url, username };
    let test_server = candidate.clone();
    let test_pw = password.clone();
    // 先真实 PROPFIND 根目录验证连通性与凭据（网络在阻塞线程池执行）
    crate::api::blocking(move || webdav::list_dir(&test_server, &test_pw, "", true)).await?;

    // 验证通过后保存密码与配置
    let password_persisted = webdav::save_password(&id, &password);
    let mut servers = existing_servers;
    if let Some(slot) = servers.iter_mut().find(|s| s.id == id) {
        *slot = candidate.clone();
    } else {
        servers.push(candidate.clone());
    }
    webdav::clear_list_cache();
    persist_servers_json(core, &servers);
    Ok(WebDavSaveResult { server: candidate, password_persisted })
}

pub async fn webdav_delete_server(core: &Arc<AppCore>, server_id: String) -> Result<(), String> {
    webdav::delete_password(&server_id);
    let mut servers = webdav::load_servers(saved_servers_json(core));
    servers.retain(|s| s.id != server_id);
    webdav::clear_list_cache();
    persist_servers_json(core, &servers);
    Ok(())
}

pub async fn webdav_list_dir(
    core: &Arc<AppCore>,
    server_id: String,
    path: String,
    refresh: bool,
) -> Result<WebDavListing, String> {
    let raw = saved_servers_json(core);
    crate::api::blocking(move || -> Result<WebDavListing, String> {
        let server = webdav::find_server(raw, &server_id)?;
        let password = webdav::get_password(&server.id);
        webdav::list_dir(&server, &password, &path, refresh)
    })
    .await
}

pub async fn webdav_play(
    core: &Arc<AppCore>,
    request_id: u64,
    req: WebDavPlayReq,
) -> Result<(), String> {
    crate::api::resolve_play(core, request_id, move |core| {
        webdav_play_task(core, request_id, req)
    })
    .await
}

fn webdav_play_task(core: &Arc<AppCore>, request_id: u64, req: WebDavPlayReq) -> Result<(), String> {
    let raw = saved_servers_json(core);
    let server = webdav::find_server(raw, &req.server_id)?;
    let password = webdav::get_password(&server.id);
    let url = webdav::url_for_abs_path(&server.url, &req.path, false)?;

    // 若封面为 webdav-cover:// 逻辑 URI，尽力下载落本地缓存文件（命中磁盘缓存零网络请求）
    let mut cover_local = String::new();
    if req.cover.starts_with(webdav::COVER_URI_PREFIX) {
        if let Some((_, cover_rel)) = webdav::parse_cover_uri(&req.cover) {
            if let Ok(local) = webdav::fetch_cover_to_local(&core.cache_root(), &server, &password, &cover_rel) {
                cover_local = local;
            }
        }
    } else if !req.cover.is_empty() && std::path::Path::new(&req.cover).is_file() {
        cover_local = req.cover.clone();
    }

    let info = TrackInfo {
        preload_index: None,
        id: None,
        kind: "webdav".into(),
        path: String::new(),
        title: req.title,
        artist: req.artist,
        album: req.album,
        cover: cover_local,
        duration_ms: req.duration_ms,
        nid: None,
        qid: Some(req.path.clone()),
        kgid: None,
        quality: None,
    };
    core.engine.clone().check_request(request_id)?;
    crate::api::record_online_play(core, &info, &server.id, false);
    let auth = if server.username.is_empty() && password.is_empty() {
        None
    } else {
        Some(StreamAuth { username: server.username, password })
    };
    core.engine.clone().play_url_with_auth(request_id, url, info, auth)
}

pub async fn webdav_lyric(
    core: &Arc<AppCore>,
    server_id: String,
    path: String,
) -> Result<crate::models::LyricsPayload, String> {
    let raw = saved_servers_json(core);
    crate::api::blocking(move || -> Result<crate::models::LyricsPayload, String> {
        let server = webdav::find_server(raw, &server_id)?;
        let password = webdav::get_password(&server.id);
        webdav::lyrics_for(&server, &password, &path)
    })
    .await
}
