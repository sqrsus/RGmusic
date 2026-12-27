//! WebDAV 客户端与曲目模型：
//! - 多服务器配置（非敏感字段存 settings JSON，密码统一存系统凭据管理器 keyring）；
//! - PROPFIND Depth:1 目录浏览（roxmltree 解析 multistatus，忽略命名空间前缀差异）；
//! - Basic / Digest（RFC 7616 MD5 / SHA-256 及 -sess，qop=auth）认证；
//! - 手动处理 3xx 重定向：同源（scheme+host+port）保留凭据，跨源立即剥离 Authorization；
//! - 路径段单重百分号编码（基于 url::Url::path_segments_mut，杜绝 %2520 二次编码）；
//! - 30s 目录列表内存缓存与 429 限流提示；
//! - 边车 .lrc 歌词与目录内 cover.jpg / folder.jpg 封面（落本地缓存路径供 UI/SMTC/下载使用）。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use md5::Md5;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::models::{LyricsPayload};
use crate::{credentials, lyrics};

/// 目录列表内存缓存有效期（兼顾坚果云等 30s 级限流策略）
pub const LIST_CACHE_TTL: Duration = Duration::from_secs(30);
const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LRC_BYTES: u64 = 2 * 1024 * 1024;
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 6;

const SETTINGS_KEY: &str = "webdav_servers";
pub const COVER_URI_PREFIX: &str = "webdav-cover://";

/// 音频扩展名（与当前解码器支持能力对齐；不引入不支持的 opus/wma 以免播放失败）
const AUDIO_EXTS: [&str; 9] = ["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "mp4", "m4b"];
const COVER_NAMES: [&str; 6] = ["cover.jpg", "cover.png", "cover.jpeg", "folder.jpg", "folder.png", "front.jpg"];

const PROPFIND_BODY: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:displayname/>
    <d:resourcetype/>
    <d:getcontentlength/>
    <d:getcontenttype/>
  </d:prop>
</d:propfind>"#;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavServer {
    pub id: String,
    pub name: String,
    pub url: String,
    pub username: String,
}

/// 流式/下载传输鉴权上下文（仅存内存，不写入 TrackInfo、数据库或日志）
#[derive(Clone)]
pub struct StreamAuth {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for StreamAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamAuth")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavDirItem {
    pub name: String,
    /// 相对服务器根目录的解码后路径（如 "/华语"，根目录为 ""）
    pub path: String,
}

/// 面向前端的 WebDAV 曲目（字段名与 `OnlineTrack` JSON 解析键对齐）
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavTrack {
    /// 相对服务器根目录的解码后文件路径（如 "/华语/歌.mp3"），作为曲目稳定 ID
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// `webdav-cover://...` 逻辑封面地址或空串
    pub cover: String,
    pub duration_ms: u64,
    /// 携带所属服务器 ID（前端 `OnlineTrack.media_mid` 原样透传）
    pub media_mid: String,
    pub size: u64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavListing {
    pub server_id: String,
    /// 当前目录绝对解码路径（导航时原样回传）
    pub path: String,
    pub parent: Option<String>,
    pub dirs: Vec<WebDavDirItem>,
    pub tracks: Vec<WebDavTrack>,
    /// 相对服务器根目录的展示路径（如 "/" 或 "/华语"）
    pub display: String,
    pub root_path: String,
}

// ---------------------------------------------------------------------------
// 配置与凭据
// ---------------------------------------------------------------------------

pub fn settings_key() -> &'static str {
    SETTINGS_KEY
}

pub fn password_key(server_id: &str) -> String {
    format!("webdav_pass_{server_id}")
}

pub fn load_servers(raw: Option<String>) -> Vec<WebDavServer> {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<WebDavServer>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.id.is_empty() && norm_base(&s.url).is_ok())
        .map(|mut s| {
            s.url = norm_base(&s.url).unwrap_or(s.url);
            s
        })
        .collect()
}

pub fn dump_servers(servers: &[WebDavServer]) -> String {
    serde_json::to_string(servers).unwrap_or_else(|_| "[]".into())
}

pub fn new_server_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = nanos.wrapping_add(SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u128);
    format!("{:016x}", n as u64)
}

pub fn find_server(raw_json: Option<String>, server_id: &str) -> Result<WebDavServer, String> {
    load_servers(raw_json)
        .into_iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| "未找到该 WebDAV 服务器配置，请重新添加".to_string())
}

fn session_passwords() -> &'static parking_lot::RwLock<HashMap<String, String>> {
    static MAP: std::sync::OnceLock<parking_lot::RwLock<HashMap<String, String>>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| parking_lot::RwLock::new(HashMap::new()))
}

/// 密码优先写系统凭据管理器（keyring）；同时缓存到进程内存供本次会话兜底。
/// 返回 true 表示已成功持久化到 keyring，false 表示系统凭据服务不可用、仅内存保留。
pub fn save_password(server_id: &str, password: &str) -> bool {
    let persisted = credentials::set(&password_key(server_id), password).is_ok();
    if password.is_empty() {
        session_passwords().write().remove(server_id);
    } else {
        session_passwords().write().insert(server_id.to_string(), password.to_string());
    }
    persisted
}

pub fn get_password(server_id: &str) -> String {
    if let Some(pw) = credentials::get(&password_key(server_id)) {
        return pw;
    }
    session_passwords()
        .read()
        .get(server_id)
        .cloned()
        .unwrap_or_default()
}

pub fn delete_password(server_id: &str) {
    session_passwords().write().remove(server_id);
    credentials::clear(&password_key(server_id));
}

// ---------------------------------------------------------------------------
// URL 归一化与单重编码拼接
// ---------------------------------------------------------------------------

/// 校验并归一化服务器根地址（必须 http/https、保留路径前缀、去掉 query/fragment 与内嵌账号密码）
pub fn norm_base(input: &str) -> Result<String, String> {
    let s = input.trim();
    if !s.starts_with("http://") && !s.starts_with("https://") {
        return Err("WebDAV 地址须以 http:// 或 https:// 开头".into());
    }
    let mut u = Url::parse(s).map_err(|e| format!("WebDAV 地址格式无效: {e}"))?;
    if u.host_str().unwrap_or("").is_empty() {
        return Err("WebDAV 地址缺少主机名".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("请把用户名和密码填写到对应输入框，不要写在 URL 中".into());
    }
    u.set_query(None);
    u.set_fragment(None);
    if !u.path().ends_with('/') {
        let mut segs = u
            .path_segments_mut()
            .map_err(|_| "WebDAV 地址路径无效".to_string())?;
        segs.pop_if_empty();
        segs.push("");
    }
    Ok(u.to_string())
}

/// 清理相对路径：去除首尾斜杠、忽略 "."，拒绝 ".." 防目录穿越。返回规范化相对路径（根为 ""，其余以 "/" 开头）。
pub fn normalize_rel_path(rel: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in rel.trim().trim_matches('/').split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("路径包含非法上级目录引用（..）".into());
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!("/{}", parts.join("/")))
    }
}

/// 由服务器 base URL + 解码后相对路径构造请求 URL。
/// base 路径中的已有百分号编码保持不变，新增段通过 `path_segments_mut().push` 逐段编码一次。
pub fn url_for_path(base_url: &str, rel_path: &str, is_dir: bool) -> Result<String, String> {
    let norm = normalize_rel_path(rel_path)?;
    let mut u = Url::parse(base_url).map_err(|e| format!("服务器地址无效: {e}"))?;
    {
        let mut segs = u
            .path_segments_mut()
            .map_err(|_| "服务器地址不支持路径段拼接".to_string())?;
        segs.pop_if_empty();
        for seg in norm.trim_matches('/').split('/').filter(|s| !s.is_empty()) {
            segs.push(seg);
        }
        if is_dir {
            segs.push("");
        }
    }
    u.set_query(None);
    u.set_fragment(None);
    Ok(u.to_string())
}

/// 归一化服务器源站绝对解码路径（以 "/" 开头、去末尾斜杠；根为 "/"），拒绝 ".." 目录穿越。
pub fn normalize_abs_path(path: &str) -> Result<String, String> {
    let rel = normalize_rel_path(path)?;
    if rel.is_empty() {
        Ok("/".to_string())
    } else {
        Ok(rel)
    }
}

/// 服务器 base URL 的根绝对解码路径（如 http://h/dav/ -> "/dav"，http://h/ -> "/"）
pub fn server_root_abs(server_url: &str) -> Result<String, String> {
    let u = Url::parse(server_url).map_err(|e| format!("服务器地址无效: {e}"))?;
    let dec = percent_decode_str(u.path()).decode_utf8().map_err(|_| "服务器路径编码无效".to_string())?;
    normalize_abs_path(&dec)
}

/// 由服务器源站（scheme+host+port）+ 绝对解码路径构造 URL（用于 PROPFIND href 定位的文件，天然规避根路径重定向差异）。
pub fn url_for_abs_path(base_url: &str, abs_path: &str, is_dir: bool) -> Result<String, String> {
    let norm = normalize_abs_path(abs_path)?;
    let bu = Url::parse(base_url).map_err(|e| format!("服务器地址无效: {e}"))?;
    let origin = bu.origin().ascii_serialization();
    let mut u = Url::parse(&origin).map_err(|e| format!("服务器源站无效: {e}"))?;
    {
        let mut segs = u.path_segments_mut().map_err(|_| "无法构造 WebDAV URL".to_string())?;
        segs.pop_if_empty();
        for seg in norm.trim_matches('/').split('/').filter(|s| !s.is_empty()) {
            segs.push(seg);
        }
        if is_dir || norm == "/" {
            segs.push("");
        }
    }
    Ok(u.to_string())
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str().map(|h| h.to_ascii_lowercase()) == b.host_str().map(|h| h.to_ascii_lowercase())
        && a.port_or_known_default() == b.port_or_known_default()
}

fn is_audio_file(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn split_stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

fn encode_cover_uri(server_id: &str, cover_rel: &str) -> String {
    let segs: Vec<String> = cover_rel
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string())
        .collect();
    format!("{COVER_URI_PREFIX}{server_id}/{}", segs.join("/"))
}

/// 解析 `webdav-cover://<server_id>/<encoded_path>`，返回 (server_id, 解码后的相对封面路径)。
pub fn parse_cover_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.trim().strip_prefix(COVER_URI_PREFIX)?;
    let (server_id, enc_path) = rest.split_once('/')?;
    if server_id.is_empty() {
        return None;
    }
    let decoded = percent_decode_str(enc_path)
        .decode_utf8()
        .ok()?
        .into_owned();
    let rel = normalize_rel_path(&decoded).ok()?;
    if rel.is_empty() {
        return None;
    }
    Some((server_id.to_string(), rel))
}

fn parent_abs(path: &str) -> String {
    let norm = path.trim_end_matches('/');
    match norm.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(pos) => norm[..pos].to_string(),
    }
}

fn last_segment(rel: &str) -> &str {
    rel.trim_matches('/').rsplit('/').next().unwrap_or("")
}

fn sha256_hex16(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    hex::encode(&digest[..8])
}

/// 稳定流式缓存 ID（完整 URL 的 SHA-256 前 16 位十六进制）：
/// 避免 `sanitize_seg` 96 字符截断导致长路径中文目录撞缓存，也不受 URL 中签名轮换影响（WebDAV 无轮换参数）。
pub fn stream_cache_id(url: &str) -> String {
    sha256_hex16(url)
}

fn url_hash(s: &str) -> String {
    // 供内部稳定哈希（与 DefaultHasher 相比跨平台版本固定）
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let out = h.finalize();
    hex::encode(&out[..8])
}

// ---------------------------------------------------------------------------
// HTTP：认证（Basic / Digest）、手动重定向、错误处理
// ---------------------------------------------------------------------------

fn basic_auth_header(auth: &StreamAuth) -> Option<String> {
    if auth.username.is_empty() {
        return None;
    }
    use base64::Engine as _;
    let raw = format!("{}:{}", auth.username, auth.password);
    Some(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(raw)))
}

/// 解析 `WWW-Authenticate` 的 key=value 参数（正确处理引号内的逗号与转义引号）
fn parse_auth_params(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        let key = s[key_start..i].trim().to_ascii_lowercase();
        i += 1; // '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value;
        if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let mut v = String::new();
            while i < bytes.len() {
                let b = bytes[i];
                if b == b'\\' && i + 1 < bytes.len() {
                    v.push(bytes[i + 1] as char);
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    i += 1;
                    break;
                }
                v.push(b as char);
                i += 1;
            }
            value = v;
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            value = s[start..i].trim().to_string();
        }
        if !key.is_empty() {
            map.insert(key, value);
        }
    }
    map
}

fn find_digest_challenge(resp: &ureq::Response) -> Option<HashMap<String, String>> {
    for h in resp.all("WWW-Authenticate") {
        let trimmed = h.trim();
        if trimmed.len() > 6 && trimmed[..6].eq_ignore_ascii_case("digest") {
            return Some(parse_auth_params(trimmed[6..].trim()));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_digest_header(
    params: &HashMap<String, String>,
    method: &str,
    uri: &str,
    auth: &StreamAuth,
    nc: &str,
    cnonce: &str,
) -> Result<String, String> {
    let realm = params.get("realm").cloned().unwrap_or_default();
    let nonce = params.get("nonce").cloned().ok_or("Digest 质询缺少 nonce")?;
    let algorithm = params.get("algorithm").map(|s| s.as_str()).unwrap_or("MD5");
    let algo_up = algorithm.to_ascii_uppercase();
    let sess = algo_up.ends_with("-SESS");
    let use_sha256 = algo_up.starts_with("SHA-256");
    if algo_up != "MD5" && algo_up != "MD5-SESS" && algo_up != "SHA-256" && algo_up != "SHA-256-SESS" {
        return Err(format!("不支持的 Digest 算法: {algorithm}"));
    }
    let hash = |s: &str| -> String {
        if use_sha256 {
            hex::encode(Sha256::digest(s.as_bytes()))
        } else {
            let d = Md5::digest(s.as_bytes());
            hex::encode(d)
        }
    };
    let qop_raw = params.get("qop").cloned().unwrap_or_default();
    let use_auth_qop = if qop_raw.is_empty() {
        false
    } else {
        qop_raw.split(',').any(|q| q.trim().eq_ignore_ascii_case("auth"))
    };
    if !qop_raw.is_empty() && !use_auth_qop {
        return Err("Digest 服务器仅支持不兼容的 qop=auth-int".into());
    }

    let mut ha1 = hash(&format!("{}:{}:{}", auth.username, realm, auth.password));
    if sess {
        ha1 = hash(&format!("{ha1}:{nonce}:{cnonce}"));
    }
    let ha2 = hash(&format!("{method}:{uri}"));
    let response = if use_auth_qop {
        hash(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"))
    } else {
        hash(&format!("{ha1}:{nonce}:{ha2}"))
    };

    let esc = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{}\", algorithm={}",
        esc(&auth.username),
        esc(&realm),
        esc(&nonce),
        esc(uri),
        response,
        algorithm
    );
    if use_auth_qop {
        out.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
    } else if sess {
        out.push_str(&format!(", cnonce=\"{cnonce}\""));
    }
    if let Some(opaque) = params.get("opaque") {
        out.push_str(&format!(", opaque=\"{}\"", esc(opaque)));
    }
    Ok(out)
}

fn new_cnonce() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    url_hash(&format!("{now}:{}", std::process::id()))[..16].to_string()
}

fn request_uri(url: &str) -> String {
    match Url::parse(url) {
        Ok(u) => {
            let mut s = u.path().to_string();
            if let Some(q) = u.query() {
                s.push('?');
                s.push_str(q);
            }
            if s.is_empty() { "/".into() } else { s }
        }
        Err(_) => "/".into(),
    }
}

fn into_raw_resp(r: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, ureq::Error> {
    match r {
        Ok(resp) => Ok(resp),
        Err(ureq::Error::Status(_, resp)) => Ok(resp),
        Err(e) => Err(e),
    }
}

#[allow(clippy::too_many_arguments)]
fn send_auth_redirect_loop(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    extra_headers: &[(String, String)],
    body: Option<&[u8]>,
    auth: Option<&StreamAuth>,
    req_timeout: Duration,
) -> Result<ureq::Response, ureq::Error> {
    let mut cur_url = url.to_string();
    let mut auth_hdr = auth.and_then(basic_auth_header);
    let mut tried_digest = false;
    let mut auth_allowed = true; // 一旦跨源剥离凭据后不再恢复

    for _hop in 0..=MAX_REDIRECTS {
        let mut req = agent.request(method, &cur_url).timeout(req_timeout);
        for (k, v) in extra_headers {
            req = req.set(k, v);
        }
        if auth_allowed {
            if let Some(ref a) = auth_hdr {
                req = req.set("Authorization", a);
            }
        }
        let resp = into_raw_resp(match body {
            Some(b) => req.send_bytes(b),
            None => req.call(),
        })?;

        // 401：若服务端提供 Digest 质询且本轮尚未尝试过 Digest，则计算 Digest 头原 URL 重试一次
        if resp.status() == 401 && auth_allowed {
            if let (Some(a), false) = (auth, tried_digest) {
                if let Some(params) = find_digest_challenge(&resp) {
                    let uri = request_uri(&cur_url);
                    let cnonce = new_cnonce();
                    if let Ok(dh) = build_digest_header(&params, method, &uri, a, "00000001", &cnonce) {
                        tried_digest = true;
                        auth_hdr = Some(dh);
                        drop(resp);
                        continue;
                    }
                }
            }
            return Ok(resp);
        }

        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.header("Location").map(|s| s.to_string()) else {
                return Ok(resp);
            };
            let Ok(prev_u) = Url::parse(&cur_url) else {
                return Ok(resp);
            };
            let Ok(next_u) = prev_u.join(&loc) else {
                return Ok(resp);
            };
            if next_u.scheme() != "http" && next_u.scheme() != "https" {
                return Ok(resp);
            }
            let is_same = same_origin(&prev_u, &next_u);
            drop(resp);
            // 仅同源（scheme+host+port 完全一致）携带 Authorization；跨源一律剥离
            if !is_same {
                auth_allowed = false;
                auth_hdr = None;
                tried_digest = true;
            }
            cur_url = next_u.to_string();
            continue;
        }

        return Ok(resp);
    }
    // 超出最大重定向次数：做最后一次无认证重试仅返回状态码（调用方会按非 207 拒绝）
    let mut req = agent.request(method, &cur_url).timeout(req_timeout);
    for (k, v) in extra_headers {
        req = req.set(k, v);
    }
    if auth_allowed {
        if let Some(ref a) = auth_hdr {
            req = req.set("Authorization", a);
        }
    }
    into_raw_resp(match body {
        Some(b) => req.send_bytes(b),
        None => req.call(),
    })
}

fn execute(
    method: &str,
    url: &str,
    extra_headers: &[(String, String)],
    body: Option<&[u8]>,
    auth: Option<&StreamAuth>,
    req_timeout: Duration,
) -> Result<ureq::Response, String> {
    let extra_headers = extra_headers.to_vec();
    let body_owned = body.map(|b| b.to_vec());
    crate::net::call_webdav(url, Duration::from_secs(20), |agent| {
        let body_ref = body_owned.as_deref();
        send_auth_redirect_loop(
            agent,
            method,
            url,
            &extra_headers,
            body_ref,
            auth,
            req_timeout,
        )
    })
    .map_err(|e| {
        if crate::net::is_transport_err(&e) {
            crate::net::transport_text().to_string()
        } else {
            crate::net::sanitize_err(&e)
        }
    })
}

/// 打开带鉴权的流式 GET 响应（供引擎边下边播与手动下载使用；支持同源重定向与 Digest 401 协商）。
pub fn get_stream(url: &str, auth: Option<&StreamAuth>) -> Result<ureq::Response, String> {
    let resp = execute("GET", url, &[], None, auth, Duration::from_secs(600))?;
    match resp.status() {
        200..=299 => Ok(resp),
        401 => Err("WebDAV 认证失败（401），请检查用户名或密码".into()),
        403 => Err("WebDAV 无权限读取该文件（403）".into()),
        404 => Err("WebDAV 文件不存在或已被移动（404）".into()),
        429 => Err("WebDAV 服务器限流（429），请稍后再试".into()),
        s => Err(format!("WebDAV 读取音频失败（HTTP {s}）")),
    }
}

// ---------------------------------------------------------------------------
// PROPFIND 目录列表 + 30s 缓存
// ---------------------------------------------------------------------------

struct CacheEntry {
    at: Instant,
    listing: WebDavListing,
}

fn list_cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn root_path_cache() -> &'static Mutex<HashMap<(String, String), String>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn target_under_root(target: &str, root: &str) -> bool {
    if root == "/" || target == root {
        return true;
    }
    target.starts_with(&format!("{root}/"))
}

pub fn clear_list_cache() {
    list_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    root_path_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn http_err_msg(prefix: &str, status: u16, resp: &ureq::Response) -> String {
    match status {
        401 => "WebDAV 认证失败（401），请检查用户名或密码".to_string(),
        403 => "WebDAV 无权限访问该目录（403）".to_string(),
        404 => "WebDAV 目录不存在（404）".to_string(),
        429 => {
            let retry = resp
                .header("Retry-After")
                .and_then(|v| v.parse::<u64>().ok())
                .map(|s| format!("，请约 {s} 秒后再试"))
                .unwrap_or_else(|| "，请约 30 秒后再试".into());
            format!("WebDAV 服务器请求过于频繁（429）{retry}")
        }
        _ => format!("{prefix}（HTTP {status}）"),
    }
}

fn read_body_limited(resp: ureq::Response, max: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    resp.into_reader()
        .take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取 WebDAV 响应失败: {e}"))?;
    if buf.len() as u64 > max {
        return Err("WebDAV 响应体超出大小上限".into());
    }
    Ok(buf)
}

fn child_text<'a, 'b>(parent: roxmltree::Node<'a, 'b>, local_name: &str) -> Option<String> {
    parent
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == local_name)
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
}

/// 从 response 节点提取 200 状态的 prop（忽略 404 propstat 中的占位项）
fn response_props<'a, 'b>(response: roxmltree::Node<'a, 'b>) -> Option<roxmltree::Node<'a, 'b>> {
    let propstats: Vec<_> = response
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "propstat")
        .collect();
    for ps in &propstats {
        let is_200 = match child_text(*ps, "status") {
            Some(s) => s.split_whitespace().any(|tok| tok == "200"),
            None => true,
        };
        if is_200 {
            if let Some(p) = ps
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == "prop")
            {
                return Some(p);
            }
        }
    }
    response
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "prop")
}

pub fn list_dir(
    server: &WebDavServer,
    password: &str,
    rel_path: &str,
    force_refresh: bool,
) -> Result<WebDavListing, String> {
    let cfg_root = server_root_abs(&server.url)?;
    let root_key = (server.id.clone(), server.url.clone());
    let cached_root = {
        let guard = root_path_cache().lock().unwrap_or_else(|e| e.into_inner());
        guard.get(&root_key).cloned()
    };
    let mut root_abs = cached_root.unwrap_or_else(|| cfg_root.clone());

    let mut target = if rel_path.trim().is_empty() {
        root_abs.clone()
    } else {
        normalize_abs_path(rel_path)?
    };

    // 越界保护：目录路径不得低于服务器真实根路径前缀。
    // 若服务器 base URL 经 301/302 跳到了不同路径（如 /davlink/ -> /dav/），子目录绝对路径以真实根为准，
    // 首次直接进入子目录时先浏览一次根目录解析真实根路径。
    if !target_under_root(&target, &root_abs) {
        if !rel_path.trim().is_empty() {
            let root_listing = list_dir(server, password, "", force_refresh)?;
            root_abs = root_listing.root_path.clone();
            target = normalize_abs_path(rel_path)?;
        }
        if !target_under_root(&target, &root_abs) {
            return Err("目录路径超出 WebDAV 服务器根目录范围".into());
        }
    }

    let cache_key = format!("{}|{}|{}", server.id, server.url, target);
    if !force_refresh {
        let guard = list_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(&cache_key) {
            if entry.at.elapsed() < LIST_CACHE_TTL {
                return Ok(entry.listing.clone());
            }
        }
    }

    let dir_url = url_for_abs_path(&server.url, &target, true)?;
    let auth = if server.username.is_empty() && password.is_empty() {
        None
    } else {
        Some(StreamAuth { username: server.username.clone(), password: password.to_string() })
    };
    let headers = vec![
        ("Depth".to_string(), "1".to_string()),
        ("Content-Type".to_string(), "application/xml; charset=utf-8".to_string()),
        ("Accept".to_string(), "application/xml".to_string()),
    ];
    let resp = execute("PROPFIND", &dir_url, &headers, Some(PROPFIND_BODY), auth.as_ref(), Duration::from_secs(25))?;
    let status = resp.status();
    if !(200..300).contains(&status) {
        return Err(http_err_msg("读取 WebDAV 目录失败", status, &resp));
    }
    let xml_bytes = read_body_limited(resp, MAX_XML_BYTES)?;
    let xml_text = std::str::from_utf8(&xml_bytes)
        .map_err(|_| "WebDAV 目录响应不是有效 UTF-8 XML".to_string())?;
    let doc = roxmltree::Document::parse(xml_text)
        .map_err(|e| format!("解析 WebDAV 目录 XML 失败: {e}"))?;

    struct RawEntry {
        abs: String, // 解码后的服务器绝对路径（目录已去末尾斜杠）
        name: String,
        is_dir: bool,
        size: u64,
    }
    let mut all: Vec<RawEntry> = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "response") {
        let Some(href) = child_text(node, "href").filter(|h| !h.is_empty()) else { continue };
        let Ok(href_u) = base_url_for_href(&server.url, &href) else { continue };
        let Ok(dec_path) = percent_decode_str(href_u.path()).decode_utf8() else { continue };
        let Ok(abs) = normalize_abs_path(&dec_path) else { continue };
        let props = response_props(node);
        let is_dir = props
            .map(|p| {
                p.children().any(|n| {
                    n.is_element()
                        && n.tag_name().name() == "resourcetype"
                        && n.children().any(|c| c.is_element() && c.tag_name().name() == "collection")
                })
            })
            .unwrap_or(false);
        let name = props
            .and_then(|p| child_text(p, "displayname"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| last_segment(&abs).to_string());
        let size = props
            .and_then(|p| child_text(p, "getcontentlength"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        all.push(RawEntry { abs, name, is_dir, size });
    }

    // 定位 self（被请求目录自身的 response）：
    // 1) href 绝对路径与请求目录一致；
    // 2) 301 重定向后 fallback 为作为其它所有条目父目录的集合项；
    // 3) 空集合目录只有 1 个 response 时取该集合项作为自身。
    let self_abs = all
        .iter()
        .find(|e| e.abs == target)
        .map(|e| e.abs.clone())
        .or_else(|| {
            all.iter()
                .filter(|c| c.is_dir && c.abs != "/")
                .filter(|c| {
                    let prefix = format!("{}/", c.abs);
                    all.iter().filter(|o| o.abs != c.abs).any(|o| o.abs.starts_with(&prefix))
                        && all.iter().filter(|o| o.abs != c.abs).all(|o| o.abs.starts_with(&prefix))
                })
                .map(|c| c.abs.clone())
                .next()
        })
        .or_else(|| {
            if all.len() == 1 && all[0].is_dir {
                Some(all[0].abs.clone())
            } else {
                None
            }
        });

    let mut eff_dir = self_abs.unwrap_or_else(|| target.clone());
    let is_root_request = rel_path.trim().is_empty() || target == cfg_root || target == root_abs;
    let canon_root = if is_root_request {
        // 根目录请求时，自身条目的真实 href 路径即服务器根（覆盖 base URL 路径重定向场景）
        let canon = eff_dir.clone();
        let mut guard = root_path_cache().lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(root_key, canon.clone());
        canon
    } else {
        root_abs.clone()
    };
    if !target_under_root(&eff_dir, &canon_root) {
        eff_dir = target.clone();
    }

    let mut raw_entries: Vec<RawEntry> = all
        .into_iter()
        .filter(|e| e.abs != eff_dir)
        .collect();

    // 目录优先、同类按名称（不区分大小写）排序
    raw_entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));

    let mut dir_covers: HashMap<String, (usize, String)> = HashMap::new();
    for e in &raw_entries {
        if e.is_dir { continue; }
        let low = last_segment(&e.abs).to_ascii_lowercase();
        if COVER_NAMES.contains(&low.as_str()) {
            let parent = parent_abs(&e.abs);
            let prio = COVER_NAMES.iter().position(|c| *c == low).unwrap_or(99);
            match dir_covers.entry(parent) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    if prio < slot.get().0 {
                        slot.insert((prio, e.abs.clone()));
                    }
                }
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert((prio, e.abs.clone()));
                }
            }
        }
    }

    let mut dirs = Vec::new();
    let mut tracks = Vec::new();
    for e in raw_entries {
        if e.is_dir {
            dirs.push(WebDavDirItem { name: e.name, path: e.abs });
            continue;
        }
        let file_name = last_segment(&e.abs);
        if !is_audio_file(file_name) {
            continue;
        }
        let parent = parent_abs(&e.abs);
        let parent_name = if parent == canon_root || parent == "/" {
            if parent == canon_root && canon_root != "/" {
                last_segment(&canon_root).to_string()
            } else {
                server.name.clone()
            }
        } else {
            last_segment(&parent).to_string()
        };
        let stem = split_stem(file_name);
        let (title, artist, album) = match stem.split_once(" - ") {
            Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
                (t.trim().to_string(), a.trim().to_string(), parent_name)
            }
            _ => (stem.to_string(), parent_name.clone(), parent_name),
        };
        let cover = dir_covers
            .get(&parent)
            .map(|(_, cr)| encode_cover_uri(&server.id, cr))
            .unwrap_or_default();
        tracks.push(WebDavTrack {
            id: e.abs,
            title,
            artist,
            album,
            cover,
            duration_ms: 0,
            media_mid: server.id.clone(),
            size: e.size,
        });
    }

    let parent = if eff_dir == canon_root {
        None
    } else {
        let pa = parent_abs(&eff_dir);
        if pa == canon_root || eff_dir.starts_with(&format!("{pa}/")) {
            if eff_dir == pa { None } else { Some(pa) }
        } else {
            None
        }
    };
    let display = if eff_dir == canon_root {
        "/".to_string()
    } else {
        let pfx = if canon_root == "/" { "/".to_string() } else { format!("{canon_root}/") };
        eff_dir.strip_prefix(&pfx).map(|s| format!("/{s}")).unwrap_or_else(|| eff_dir.clone())
    };
    let listing = WebDavListing {
        server_id: server.id.clone(),
        path: eff_dir.clone(),
        parent,
        dirs,
        tracks,
        display,
        root_path: canon_root.clone(),
    };
    {
        let mut guard = list_cache().lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > 256 {
            guard.clear();
        }
        guard.insert(cache_key, CacheEntry { at: Instant::now(), listing: listing.clone() });
        let eff_key = format!("{}|{}|{}", server.id, server.url, eff_dir);
        guard.entry(eff_key).or_insert_with(|| CacheEntry { at: Instant::now(), listing: listing.clone() });
    }
    Ok(listing)
}

fn base_url_for_href(server_url: &str, href: &str) -> Result<Url, ()> {
    let base = Url::parse(server_url).map_err(|_| ())?;
    base.join(href).map_err(|_| ())
}

// ---------------------------------------------------------------------------
// 边车 .lrc 歌词与封面本地缓存
// ---------------------------------------------------------------------------

/// 拉取边车 .lrc 歌词（同名不同扩展名）；无 .lrc 或 404 时返回空行集而非报错。
pub fn lyrics_for(
    server: &WebDavServer,
    password: &str,
    track_rel: &str,
) -> Result<LyricsPayload, String> {
    let norm = normalize_abs_path(track_rel)?;
    let stem = split_stem(&norm);
    let lrc_abs = format!("{stem}.lrc");
    let url = url_for_abs_path(&server.url, &lrc_abs, false)?;
    let auth = if server.username.is_empty() && password.is_empty() {
        None
    } else {
        Some(StreamAuth { username: server.username.clone(), password: password.to_string() })
    };
    let resp = execute("GET", &url, &[], None, auth.as_ref(), Duration::from_secs(15))?;
    if resp.status() == 404 {
        return Ok(LyricsPayload { synced: false, lines: Vec::new(), source: Some("无边车歌词".into()) });
    }
    if !(200..300).contains(&resp.status()) {
        return Err(http_err_msg("读取 .lrc 歌词失败", resp.status(), &resp));
    }
    let bytes = read_body_limited(resp, MAX_LRC_BYTES)?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GB18030.decode(&bytes);
            cow.into_owned()
        }
    };
    let parsed = lyrics::parse(&text);
    Ok(LyricsPayload {
        synced: parsed.synced,
        lines: parsed.lines,
        source: Some("WebDAV 边车 LRC".into()),
    })
}

/// 拉取 `.lrc` 原文（供下载后写入标签 Lyrics）
pub fn lrc_text_for(server: &WebDavServer, password: &str, track_rel: &str) -> Option<String> {
    let norm = normalize_abs_path(track_rel).ok()?;
    let lrc_abs = format!("{}.lrc", split_stem(&norm));
    let url = url_for_abs_path(&server.url, &lrc_abs, false).ok()?;
    let auth = if server.username.is_empty() && password.is_empty() {
        None
    } else {
        Some(StreamAuth { username: server.username.clone(), password: password.to_string() })
    };
    let resp = execute("GET", &url, &[], None, auth.as_ref(), Duration::from_secs(15)).ok()?;
    if !(200..300).contains(&resp.status()) {
        return None;
    }
    let bytes = read_body_limited(resp, MAX_LRC_BYTES).ok()?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_string(),
        Err(_) => encoding_rs::GB18030.decode(&bytes).0.into_owned(),
    };
    (!text.trim().is_empty()).then_some(text)
}

/// 把 `webdav-cover://` 封面下载到本地 `cover-cache/` 并返回本地文件路径（命中磁盘缓存直接返回）。
pub fn fetch_cover_to_local(
    cache_root: &Path,
    server: &WebDavServer,
    password: &str,
    cover_rel: &str,
) -> Result<String, String> {
    let norm = normalize_abs_path(cover_rel)?;
    if norm == "/" {
        return Err("封面路径为空".into());
    }
    let stem = format!("webdav-{}", sha256_hex16(&format!("{}|{}", server.url, norm)));
    let dir = cache_root.join("cover-cache");
    let _ = std::fs::create_dir_all(&dir);
    let is_png = norm.to_ascii_lowercase().ends_with(".png");
    let ext = if is_png { "png" } else { "jpg" };
    let dest = dir.join(format!("{stem}.{ext}"));
    let thumb_dest = dir.join(format!("{stem}_s.jpg"));
    if dest.metadata().is_ok_and(|m| m.len() > 0) {
        let _ = std::fs::set_times(&dest, std::fs::FileTimes::new().set_modified(SystemTime::now()));
        return Ok(dest.to_string_lossy().into_owned());
    }

    let url = url_for_abs_path(&server.url, &norm, false)?;
    let auth = if server.username.is_empty() && password.is_empty() {
        None
    } else {
        Some(StreamAuth { username: server.username.clone(), password: password.to_string() })
    };
    let resp = execute("GET", &url, &[], None, auth.as_ref(), Duration::from_secs(15))?;
    if !(200..300).contains(&resp.status()) {
        return Err(format!("封面下载失败（HTTP {}）", resp.status()));
    }
    let buf = read_body_limited(resp, MAX_COVER_BYTES)?;
    if image::guess_format(&buf).is_err() {
        return Err("WebDAV 封面不是有效图像".into());
    }
    let img = image::load_from_memory(&buf).map_err(|e| e.to_string())?;
    let (img, _) = crate::cover::trim_scan_white_border(img);
    let img = if img.width() > 600 || img.height() > 600 { img.thumbnail(600, 600) } else { img };
    crate::cover::write_thumbnail(&img, &thumb_dest);
    let tmp = dir.join(format!("{stem}.{}.tmp", std::process::id()));
    let save_res = if is_png {
        img.save_with_format(&tmp, image::ImageFormat::Png)
    } else {
        img.into_rgb8().save_with_format(&tmp, image::ImageFormat::Jpeg)
    };
    if let Err(e) = save_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let _ = std::fs::rename(&tmp, &dest);
    Ok(dest.to_string_lossy().into_owned())
}

/// 供封面/缩略图路径辅助使用
pub fn cover_thumb_path_for(cover_path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(cover_path);
    p.parent().and_then(|dir| {
        let stem = p.file_stem()?.to_string_lossy();
        Some(dir.join(format!("{stem}_s.jpg")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    fn http_resp(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
        let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        out
    }

    struct MiniServer {
        base_url: String,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Drop for MiniServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn read_req(stream: &mut TcpStream) -> (String, String, HashMap<String, String>, Vec<u8>) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        loop {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 { break; }
            buf.extend_from_slice(&tmp[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") { break; }
            if buf.len() > 65536 { break; }
        }
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
        let mut lines = head.lines();
        let first = lines.next().unwrap_or("");
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let clen: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut body = rest.as_bytes().to_vec();
        while body.len() < clen {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 { break; }
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(clen);
        (method, path, headers, body)
    }

    fn spawn_server<F>(handler: F) -> MiniServer
    where
        F: Fn(&str, &str, &HashMap<String, String>, &[u8]) -> Vec<u8> + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let handle = thread::spawn(move || {
            let handler = handler;
            while !stop_t.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let (method, path, headers, body) = read_req(&mut stream);
                        let resp = handler(&method, &path, &headers, &body);
                        use std::io::Write;
                        let _ = stream.write_all(&resp);
                        let _ = stream.flush();
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        MiniServer {
            base_url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }

    fn basic_val(user: &str, pw: &str) -> String {
        use base64::Engine as _;
        format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pw}")))
    }

    fn sample_multistatus(base_href: &str) -> String {
        // href 中包含 percent-encoded 中文与空格；包含 404 propstat 干扰项与 200 propstat
        format!(r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>{base_href}</d:href>
    <d:propstat><d:prop><d:displayname/><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>{base_href}%E5%8D%8E%E8%AF%AD/</d:href>
    <d:propstat><d:prop><d:getcontentlength/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
    <d:propstat><d:prop><d:displayname>华语流行</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>{base_href}%E5%91%A8%E6%9D%B0%E4%BC%A6%20-%20%E6%99%B4%E5%A4%A9.mp3</d:href>
    <d:propstat><d:prop><d:displayname>%E5%91%A8%E6%9D%B0%E4%BC%A6 - %E6%99%B4%E5%A4%A9.mp3</d:displayname><d:resourcetype/><d:getcontentlength>8388608</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>{base_href}cover.jpg</d:href>
    <d:propstat><d:prop><d:displayname>cover.jpg</d:displayname><d:resourcetype/><d:getcontentlength>500</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>{base_href}readme.txt</d:href>
    <d:propstat><d:prop><d:displayname>readme.txt</d:displayname><d:resourcetype/><d:getcontentlength>10</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
</d:multistatus>"#)
    }

    #[test]
    fn url_normalization_and_single_percent_encoding() {
        let base = norm_base("https://nas.example.com:5006/dav/files/user%20name/").unwrap();
        assert_eq!(base, "https://nas.example.com:5006/dav/files/user%20name/");
        // 文件名含空格、中文和字面 % 号：各自只编码一次
        let u = url_for_path(&base, "音乐%收藏/我的 歌.flac", false).unwrap();
        assert_eq!(u, "https://nas.example.com:5006/dav/files/user%20name/%E9%9F%B3%E4%B9%90%25%E6%94%B6%E8%97%8F/%E6%88%91%E7%9A%84%20%E6%AD%8C.flac");
        assert!(!u.contains("%2520"));
        // 目录末尾带斜杠，根目录保持 base 不变
        let d = url_for_path(&base, "/音乐%收藏", true).unwrap();
        assert!(d.ends_with("/%E9%9F%B3%E4%B9%90%25%E6%94%B6%E8%97%8F/"));
        assert_eq!(url_for_path(&base, "", true).unwrap(), base);
        assert!(normalize_rel_path("../escape").is_err());
        assert!(norm_base("ftp://x/dav").is_err());
        assert!(norm_base("https://user:pw@example.com/dav").is_err());
    }

    #[test]
    fn digest_auth_rfc2617_vector_and_quoted_comma() {
        let params = parse_auth_params(r#"realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#);
        assert_eq!(params.get("qop").map(String::as_str), Some("auth,auth-int"));
        let auth = StreamAuth { username: "Mufasa".into(), password: "Circle Of Life".into() };
        let hdr = build_digest_header(&params, "GET", "/dir/index.html", &auth, "00000001", "0a4f113b").unwrap();
        assert!(hdr.contains("response=\"6629fae49393a05397450978507c4ef1\""), "header: {hdr}");
        assert!(hdr.contains("nc=00000001"));
    }

    #[test]
    fn propfind_basic_auth_cache_lyrics_cover_and_redirect_rules() {
        let propfind_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_t = propfind_hits.clone();
        let server = spawn_server(move |method, path, headers, _body| {
            let authed = headers.get("authorization").map(String::as_str) == Some(basic_val("alice", "s3cret").as_str());
            if !authed {
                return http_resp("401 Unauthorized", &[("WWW-Authenticate", "Basic realm=\"test\"")], b"unauthorized");
            }
            match (method, path) {
                ("PROPFIND", "/dav/") => {
                    hits_t.fetch_add(1, Ordering::SeqCst);
                    http_resp("207 Multi-Status", &[("Content-Type", "application/xml; charset=utf-8")], sample_multistatus("/dav/").as_bytes())
                }
                ("PROPFIND", "/dav/ratelimit/") => {
                    http_resp("429 Too Many Requests", &[("Retry-After", "30")], b"too many")
                }
                // 同源 301：客户端须保持 PROPFIND 方法与 Authorization
                ("PROPFIND", "/moved/") => {
                    http_resp("301 Moved Permanently", &[("Location", "/dav/")], b"")
                }
                ("GET", "/dav/%E5%91%A8%E6%9D%B0%E4%BC%A6%20-%20%E6%99%B4%E5%A4%A9.lrc") => {
                    http_resp("200 OK", &[("Content-Type", "text/plain")], b"[00:01.00]\xe7\xac\xac\xe4\xb8\x80\xe5\x8f\xa5\n[00:03.50]\xe7\xac\xac\xe4\xba\x8c\xe5\x8f\xa5\n")
                }
                ("GET", "/dav/cover.jpg") => {
                    // 构造 1x1 PNG 图像
                    let mut png = std::io::Cursor::new(Vec::new());
                    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 40, 255])));
                    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
                    let png = png.into_inner();
                    http_resp("200 OK", &[("Content-Type", "image/png")], &png)
                }
                ("GET", "/redirect-audio") => {
                    http_resp("302 Found", &[("Location", "/dav/song.mp3")], b"")
                }
                ("GET", "/dav/song.mp3") => {
                    http_resp("200 OK", &[], b"FAKE-AUDIO-BYTES-123")
                }
                _ => http_resp("404 Not Found", &[], b"not found"),
            }
        });

        let srv = WebDavServer {
            id: "srv1".into(),
            name: "测试盘".into(),
            url: format!("{}/dav/", server.base_url),
            username: "alice".into(),
        };
        clear_list_cache();
        let listing = list_dir(&srv, "s3cret", "", false).unwrap();
        assert_eq!(propfind_hits.load(Ordering::SeqCst), 1);
        assert_eq!(listing.dirs.len(), 1);
        assert_eq!(listing.dirs[0].name, "华语流行");
        assert_eq!(listing.dirs[0].path, "/dav/华语");
        assert_eq!(listing.tracks.len(), 1, "只应保留音频文件");
        let tr = &listing.tracks[0];
        assert_eq!(tr.id, "/dav/周杰伦 - 晴天.mp3");
        assert_eq!(tr.title, "晴天");
        assert_eq!(tr.artist, "周杰伦");
        assert_eq!(tr.size, 8388608);
        assert!(tr.cover.starts_with(COVER_URI_PREFIX), "应识别同目录 cover.jpg: {}", tr.cover);
        let (csid, crel) = parse_cover_uri(&tr.cover).unwrap();
        assert_eq!(csid, "srv1");
        assert_eq!(crel, "/dav/cover.jpg");

        // 30s 缓存命中：不重复发 PROPFIND；force_refresh 强制刷新
        let l2 = list_dir(&srv, "s3cret", "", false).unwrap();
        assert_eq!(l2.tracks.len(), 1);
        assert_eq!(propfind_hits.load(Ordering::SeqCst), 1, "第二次应命中缓存");
        list_dir(&srv, "s3cret", "", true).unwrap();
        assert_eq!(propfind_hits.load(Ordering::SeqCst), 2);

        // 同源 301 PROPFIND 保持方法与 Authorization
        let srv_moved = WebDavServer { url: format!("{}/moved/", server.base_url), ..srv.clone() };
        let lm = list_dir(&srv_moved, "s3cret", "", true).unwrap();
        assert_eq!(lm.tracks.len(), 1);

        // 429 限流提示
        let err429 = list_dir(&srv, "s3cret", "/dav/ratelimit", true).unwrap_err();
        assert!(err429.contains("429") && err429.contains("30"), "429 提示: {err429}");

        // 401 错误密码提示
        let err401 = list_dir(&srv, "wrong", "", true).unwrap_err();
        assert!(err401.contains("401") || err401.contains("认证失败"), "401 提示: {err401}");

        // 边车歌词
        let lyrics = lyrics_for(&srv, "s3cret", "/dav/周杰伦 - 晴天.mp3").unwrap();
        assert!(lyrics.synced && lyrics.lines.len() >= 2);

        // 封面落本地缓存
        let cache_dir = std::env::temp_dir().join(format!("wdav-cover-test-{}", std::process::id()));
        let local_cover = fetch_cover_to_local(&cache_dir, &srv, "s3cret", "/dav/cover.jpg").unwrap();
        assert!(Path::new(&local_cover).is_file());
        let _ = std::fs::remove_dir_all(&cache_dir);

        // get_stream 同源 302 携带 Authorization
        let bytes = read_stream_bytes(&format!("{}/redirect-audio", server.base_url), "alice", "s3cret");
        assert_eq!(bytes, b"FAKE-AUDIO-BYTES-123");
    }

    fn read_stream_bytes(url: &str, user: &str, pw: &str) -> Vec<u8> {
        let auth = StreamAuth { username: user.into(), password: pw.into() };
        let resp = get_stream(url, Some(&auth)).unwrap();
        let mut out = Vec::new();
        resp.into_reader().read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn cross_origin_redirect_strips_authorization_and_digest_works() {
        let seen_auth_on_target = Arc::new(parking_lot::Mutex::new(Vec::<Option<String>>::new()));
        let seen_t = seen_auth_on_target.clone();
        // 目标服务器（不同端口 => 不同源）
        let target = spawn_server(move |_method, _path, headers, _body| {
            seen_t.lock().push(headers.get("authorization").cloned());
            http_resp("200 OK", &[], b"REDIRECTED-AUDIO")
        });

        let target_url = format!("{}/audio.mp3", target.base_url);
        let server = spawn_server(move |method, path, headers, _body| {
            // Digest-only 子空间
            if path.starts_with("/digest/") {
                let auth_hdr = headers.get("authorization").map(String::as_str).unwrap_or("");
                if auth_hdr.starts_with("Digest ") {
                    // 独立在服务端验证 username/response 字段存在（客户端使用正确密钥计算）
                    assert!(auth_hdr.contains("username=\"bob\""));
                    assert!(auth_hdr.contains("nonce=\"fixednonce123\""));
                    let params = parse_auth_params(&auth_hdr[7..]);
                    if let Some(resp_hex) = params.get("response") {
                        // 服务端独立按 RFC 公式重算
                        let ha1 = hex::encode(md5::Md5::digest(b"bob:testrealm:bobpass"));
                        let uri = params.get("uri").cloned().unwrap_or_default();
                        let ha2 = hex::encode(md5::Md5::digest(format!("{method}:{uri}").as_bytes()));
                        let expected = hex::encode(md5::Md5::digest(
                            format!("{ha1}:fixednonce123:00000001:{}:auth:{ha2}", params.get("cnonce").cloned().unwrap_or_default()).as_bytes(),
                        ));
                        if resp_hex == &expected {
                            if method == "PROPFIND" {
                                return http_resp("207 Multi-Status", &[], sample_multistatus("/digest/").as_bytes());
                            }
                            return http_resp("200 OK", &[], b"DIGEST-OK");
                        }
                    }
                }
                return http_resp("401 Unauthorized", &[("WWW-Authenticate", "Digest realm=\"testrealm\", qop=\"auth,auth-int\", nonce=\"fixednonce123\"")], b"digest required");
            }
            if path == "/jump" {
                return http_resp("302 Found", &[("Location", target_url.as_str())], b"");
            }
            http_resp("404 Not Found", &[], b"nf")
        });

        // 跨源 302 后 Authorization 必须被剥离
        let bytes = read_stream_bytes(&format!("{}/jump", server.base_url), "alice", "s3cret");
        assert_eq!(bytes, b"REDIRECTED-AUDIO");
        let seen = seen_auth_on_target.lock();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].is_none(), "跨源重定向绝不能携带 Authorization，实际收到: {:?}", seen[0]);
        drop(seen);

        // Digest 认证端到端（401 -> Digest 计算 -> 200/207）
        let dsrv = WebDavServer {
            id: "dsrv".into(),
            name: "Digest盘".into(),
            url: format!("{}/digest/", server.base_url),
            username: "bob".into(),
        };
        clear_list_cache();
        let dl = list_dir(&dsrv, "bobpass", "", true).unwrap();
        assert_eq!(dl.tracks.len(), 1, "Digest PROPFIND 应成功");
    }

    #[test]
    fn redirected_base_root_resolves_canonical_paths_for_subdirs() {
        let xml_real = sample_multistatus("/real/");
        let xml_sub = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/real/%E5%8D%8E%E8%AF%AD/</d:href><d:propstat><d:prop><d:displayname>华语</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
  <d:response><d:href>/real/%E5%8D%8E%E8%AF%AD/%E5%86%85.mp3</d:href><d:propstat><d:prop><d:displayname>内.mp3</d:displayname><d:resourcetype/><d:getcontentlength>123</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>"#.to_string();
        let server = spawn_server(move |method, path, _h, _b| {
            if method != "PROPFIND" { return http_resp("405 Method Not Allowed", &[], b""); }
            if path == "/alias/" {
                return http_resp("301 Moved Permanently", &[("Location", "/real/")], b"");
            }
            if path == "/real/" || path == "/real" {
                return http_resp("207 Multi-Status", &[("Content-Type", "application/xml")], xml_real.as_bytes());
            }
            let dec = percent_decode_str(path).decode_utf8_lossy().into_owned();
            if dec == "/real/华语/" {
                return http_resp("207 Multi-Status", &[("Content-Type", "application/xml")], xml_sub.as_bytes());
            }
            http_resp("404 Not Found", &[], b"nf")
        });
        clear_list_cache();
        let srv = WebDavServer {
            id: "redir-root".into(),
            name: "重定向根".into(),
            url: format!("{}/alias/", server.base_url),
            username: String::new(),
        };
        let root = list_dir(&srv, "", "", true).unwrap();
        assert_eq!(root.path, "/real");
        assert_eq!(root.root_path, "/real");
        assert_eq!(root.display, "/");
        assert!(root.parent.is_none());
        assert_eq!(root.dirs.len(), 1);
        assert_eq!(root.dirs[0].path, "/real/华语");

        // 子目录导航必须基于真实根 /real 而非配置别名 /alias
        let sub = list_dir(&srv, "", &root.dirs[0].path, true).unwrap();
        assert_eq!(sub.path, "/real/华语");
        assert_eq!(sub.parent.as_deref(), Some("/real"));
        assert_eq!(sub.display, "/华语");
        assert_eq!(sub.tracks.len(), 1);
        assert_eq!(sub.tracks[0].id, "/real/华语/内.mp3");

        // 根外路径仍拒绝访问
        let outside = list_dir(&srv, "", "/outside", false);
        assert!(outside.is_err(), "根外目录必须被拒绝");
        clear_list_cache();
    }
}

