//! 远程封面缓存拉取与封面色板提取 IPC 命令（业务实现在 `crate::cover`）。


use crate::AppCore;
/// 远程封面图经后端拉取落盘后返回本地路径。
pub async fn fetch_cover(core: &std::sync::Arc<AppCore>, url: String) -> Result<String, String> {
    if url.trim().starts_with(crate::webdav::COVER_URI_PREFIX) {
        let uri = url.trim().to_string();
        let cache_root = core.cache_root();
        let (raw_json, ) = {
            let conn = core.db.lock();
            (crate::db::get_setting(&conn, crate::webdav::settings_key()),)
        };
        return crate::api::blocking(move || -> Result<String, String> {
            let (server_id, cover_rel) = crate::webdav::parse_cover_uri(&uri)
                .ok_or_else(|| "无效的 WebDAV 封面地址".to_string())?;
            let server = crate::webdav::find_server(raw_json, &server_id)?;
            let password = crate::webdav::get_password(&server_id);
            crate::webdav::fetch_cover_to_local(&cache_root, &server, &password, &cover_rel)
        })
        .await;
    }
    let cache_root = core.cache_root();
    let resolved = crate::cover::resolve_cover_url_if_nd(&core, url.trim())?;
    crate::api::blocking(move || crate::cover::fetch_cover_to_cache(cache_root, url, resolved)).await
}

/// 提取封面代表色板（HSL 数组），支持本地封面、远程 HTTP(S) 与 `nd-cover://`。
pub async fn extract_cover_palette(
    core: &std::sync::Arc<AppCore>,
    url: String,
) -> Result<Vec<String>, String> {
    let raw = url.trim().to_string();
    let resolved = if raw.starts_with("nd-cover://") {
        crate::cover::resolve_cover_url_if_nd(&core, &raw)?
    } else {
        raw.clone()
    };
    crate::api::blocking(move || crate::cover::extract_cover_palette(raw, resolved)).await
}
