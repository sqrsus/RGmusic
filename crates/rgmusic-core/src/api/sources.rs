//! 在线音源（URL 直链）管理与播放


use crate::db;
use crate::engine::TrackInfo;
use crate::models::SourceItem;
use crate::AppCore;
// ---------- 在线音源 ----------
pub async fn list_sources(core: &std::sync::Arc<AppCore>) -> Result<Vec<SourceItem>, String> {
    let conn = core.db.lock();
    Ok(db::list_sources(&conn))
}
pub async fn add_source(
    core: &std::sync::Arc<AppCore>,
    url: String,
    title: Option<String>,
) -> Result<i64, String> {
    let url = url.trim().to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("音源地址必须以 http:// 或 https:// 开头"
        .into());
    }
    if url.contains(".m3u8") {
        return Err("暂不支持 m3u8/HLS，请使用音频文件直链"
        .into());
    }
    let conn = core.db.lock();
    if let Some(item) = db::get_source_by_url(&conn, &url) {
        return Ok(item.id);
    }
    db::add_source(&conn, &url, title.as_deref().unwrap_or(""))
}
pub async fn delete_source(core: &std::sync::Arc<AppCore>, id: i64) -> Result<(), String> {
    let conn = core.db.lock();
    db::delete_source(&conn, id);
    Ok(())
}
pub async fn play_source(core: &std::sync::Arc<AppCore>, request_id: u64, id: i64) -> Result<(), String> {
    crate::api::resolve_play(core, request_id, move |core| {
        play_source_task(core, request_id, id)
    }).await
}

fn play_source_task(core: &std::sync::Arc<AppCore>, request_id: u64, id: i64) -> Result<(), String> {
    let item = {
        let conn = core.db.lock();
        db::get_source(&conn, id).ok_or_else(|| "音源不存在")?
    };
    let info = TrackInfo {
        preload_index: None,
        id: None,
        kind: "url".into(),
        path: String::new(),
        title: if item.title.is_empty() {
            item.url
                .split('/')
                .next_back()
                .unwrap_or_else(|| "在线音源")
                .to_string()
        } else {
            item.title.clone()
        },
        artist: "在线音源".into(),
        album: String::new(),
        cover: String::new(),
        duration_ms: 0,
        nid: None,
        qid: None,
        kgid: None,
        quality: None,
    };
    core.engine.clone().play_url(request_id, item.url, info)
}
