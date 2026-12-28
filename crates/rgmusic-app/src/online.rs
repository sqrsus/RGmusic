//! Unified online-source models and JSON adapters for the GPUI shell.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnlineSource {
    Netease,
    Qq,
    Kugou,
    Navidrome,
    Webdav,
}

impl OnlineSource {
    pub fn key(self) -> &'static str {
        match self {
            Self::Netease => "netease",
            Self::Qq => "qq",
            Self::Kugou => "kugou",
            Self::Navidrome => "navidrome",
            Self::Webdav => "webdav",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Netease => "网易云",
            Self::Qq => "QQ 音乐",
            Self::Kugou => "酷狗",
            Self::Navidrome => "Navidrome",
            Self::Webdav => "WebDAV",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Netease => "网易",
            Self::Qq => "QQ",
            Self::Kugou => "酷狗",
            Self::Navidrome => "ND",
            Self::Webdav => "DAV",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "qq" => Self::Qq,
            "kugou" => Self::Kugou,
            "navidrome" => Self::Navidrome,
            "webdav" => Self::Webdav,
            _ => Self::Netease,
        }
    }

    /// Modal title for QR login; QQ Music supports both QQ and WeChat QR codes.
    pub fn qr_login_title(self, wechat: bool) -> String {
        if self == Self::Qq && wechat {
            "QQ 音乐微信扫码登录".to_string()
        } else {
            format!("{}扫码登录", self.label())
        }
    }

    /// Hint shown under the QR image while waiting for a scan.
    pub fn qr_scan_hint(self, wechat: bool) -> &'static str {
        match (self, wechat) {
            (Self::Netease, _) => "请使用网易云音乐 App 扫码",
            (Self::Qq, true) => "请使用微信扫码",
            (Self::Qq, false) => "请使用手机 QQ 扫码",
            (Self::Kugou, _) => "请使用酷狗音乐 App 扫码",
            (Self::Navidrome | Self::Webdav, _) => "当前音源使用用户名密码登录，无需扫码",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnlineSection {
    Search,
    Charts,
    Recommend,
}

#[derive(Clone, Debug)]
pub struct OnlineTrack {
    pub source: OnlineSource,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: String,
    pub duration_ms: u64,
    pub vip: bool,
    pub media_mid: String,
    pub album_mid: String,
    pub album_audio_id: u64,
    pub hq_hash: String,
    pub sq_hash: String,
    pub super_hash: String,
}

impl OnlineTrack {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.key(), self.id)
    }

    pub fn duration_text(&self) -> String {
        let seconds = self.duration_ms / 1000;
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

#[derive(Clone, Debug)]
pub struct OnlineCard {
    pub id: String,
    pub title: String,
    pub subtitle: String,
}

fn text_at(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        match value.get(*key) {
            Some(Value::String(text)) if !text.is_empty() => return text.clone(),
            // 核心侧 NetSong / Toplist 的 id 是 i64，serde 序列化为 JSON 数字
            Some(Value::Number(num)) if num.is_i64() || num.is_u64() => return num.to_string(),
            _ => {}
        }
    }
    String::new()
}

fn number_at(value: &Value, keys: &[&str]) -> u64 {
    for key in keys {
        let raw = match value.get(*key) {
            Some(v @ Value::Number(_)) => v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .map(|n| n as u64)
            }),
            Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
            _ => None,
        };
        if let Some(number) = raw {
            if number > 0 {
                return number;
            }
        }
    }
    0
}

fn bool_at(value: &Value, keys: &[&str]) -> bool {
    for key in keys {
        match value.get(*key) {
            Some(Value::Bool(flag)) => {
                if *flag {
                    return true;
                }
            }
            Some(Value::Number(number)) => {
                if number.as_i64().unwrap_or(0) != 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn nested_artist(value: &Value) -> String {
    if let Some(items) = value.get("ar").and_then(|v| v.as_array()) {
        let names: Vec<String> = items
            .iter()
            .filter_map(|item| item.get("name").and_then(|v| v.as_str()))
            .map(|name| name.to_string())
            .collect();
        if !names.is_empty() {
            return names.join(" / ");
        }
    }
    if let Some(items) = value.get("artists").and_then(|v| v.as_array()) {
        let names: Vec<String> = items
            .iter()
            .filter_map(|item| item.get("name").and_then(|v| v.as_str()))
            .map(|name| name.to_string())
            .collect();
        if !names.is_empty() {
            return names.join(" / ");
        }
    }
    String::new()
}

fn nested_album(value: &Value) -> (String, String) {
    if let Some(album) = value
        .get("al")
        .filter(|v| !v.is_null())
        .or_else(|| value.get("album").filter(|v| !v.is_null()))
    {
        if let Some(name) = album.as_str() {
            return (name.to_string(), String::new());
        }
        let name = text_at(album, &["name"]);
        let cover = text_at(album, &["picUrl", "pic", "cover"]);
        if !name.is_empty() || !cover.is_empty() {
            return (name, cover);
        }
    }
    (String::new(), String::new())
}

pub fn parse_track(source: OnlineSource, value: &Value) -> Option<OnlineTrack> {
    let id = text_at(value, &["id", "songmid", "hash", "rid", "songId"]);
    if id.is_empty() {
        return None;
    }
    let title = text_at(value, &["name", "title", "songName"]);
    if title.is_empty() {
        return None;
    }
    let mut artist = text_at(value, &["singer", "artist", "author"]);
    if artist.is_empty() {
        artist = nested_artist(value);
    }
    let (album, album_cover) = nested_album(value);
    let mut cover = text_at(value, &["cover", "pic", "coverUrl", "picUrl", "cover_url"]);
    if cover.is_empty() {
        cover = album_cover;
    }
    // NdSong.duration 单位为秒（见 navidrome.rs 字段注释），其余源的 durationMs/duration_ms/dt 已是毫秒
    let duration_ms = number_at(value, &["duration_ms", "durationMs", "dt"]);
    let duration_ms = if duration_ms > 0 {
        duration_ms
    } else if source == OnlineSource::Navidrome {
        number_at(value, &["duration"]).saturating_mul(1000)
    } else {
        number_at(value, &["duration", "interval"])
    };
    Some(OnlineTrack {
        source,
        id,
        title,
        artist,
        album,
        cover,
        duration_ms,
        vip: bool_at(value, &["vip", "fee", "pay"]),
        media_mid: text_at(value, &["media_mid", "mediaMid"]),
        album_mid: text_at(value, &["album_mid", "albumMid"]),
        album_audio_id: number_at(value, &["album_audio_id", "albumAudioId"]),
        hq_hash: text_at(value, &["hq_hash", "hqHash"]),
        sq_hash: text_at(value, &["sq_hash", "sqHash"]),
        super_hash: text_at(value, &["super_hash", "superHash"]),
    })
}

pub fn parse_songs(source: OnlineSource, value: &Value) -> Vec<OnlineTrack> {
    let list = if let Some(array) = value.as_array() {
        array
    } else if let Some(array) = value.get("songs").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("items").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("data").and_then(|v| v.as_array()) {
        array
    } else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| parse_track(source, item))
        .collect()
}

pub fn parse_cards(value: &Value, id_keys: &[&str]) -> Vec<OnlineCard> {
    let list = if let Some(array) = value.as_array() {
        array
    } else if let Some(array) = value.get("toplists").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("playlists").and_then(|v| v.as_array()) {
        array
    } else if let Some(array) = value.get("items").and_then(|v| v.as_array()) {
        array
    } else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let id = text_at(item, id_keys);
            let title = text_at(item, &["name", "title"]);
            if id.is_empty() || title.is_empty() {
                return None;
            }
            let subtitle = text_at(item, &["updateFrequency", "updateTime", "subtitle", "creator"]);
            Some(OnlineCard {
                id,
                title,
                subtitle,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn netease_numeric_id_is_accepted() {
        let value = json!({
            "id": 347230, "name": "Song", "ar": [{"name": "A1"}, {"name": "A2"}],
            "al": {"name": "Album", "picUrl": "https://p/c.jpg"}, "dt": 210000, "fee": 8
        });
        let t = parse_track(OnlineSource::Netease, &value).expect("numeric id parsed");
        assert_eq!(t.id, "347230");
        assert_eq!(t.artist, "A1 / A2");
        assert_eq!(t.album, "Album");
        assert_eq!(t.cover, "https://p/c.jpg");
        assert_eq!(t.duration_ms, 210000);
        assert!(t.vip);
    }

    #[test]
    fn navidrome_seconds_and_string_album() {
        let value = json!({
            "id": "nd-1", "title": "ND", "artist": "NA", "album": "ND Album",
            "duration": 245, "coverUrl": "https://p/nd.jpg"
        });
        let t = parse_track(OnlineSource::Navidrome, &value).unwrap();
        assert_eq!(t.duration_ms, 245_000);
        assert_eq!(t.album, "ND Album");
        assert_eq!(t.cover, "https://p/nd.jpg");
    }

    #[test]
    fn numeric_toplists_and_qq_subtitle() {
        let net = json!([{"id": 19723756, "name": "飙升榜", "updateFrequency": "每天更新"}]);
        let cards = parse_cards(&net, &["id", "dissid"]);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "19723756");

        let qq = json!([{"id": 4, "title": "流行指数", "updateTime": "2026-12-26"}]);
        let cards = parse_cards(&qq, &["id", "dissid"]);
        assert_eq!(cards[0].subtitle, "2026-12-26");
    }

    #[test]
    fn string_number_fields_are_tolerated() {
        let value = json!({"songmid": "003abc", "title": "QQ", "durationMs": "180000", "album": "QA"});
        let t = parse_track(OnlineSource::Qq, &value).unwrap();
        assert_eq!(t.duration_ms, 180_000);
        assert_eq!(t.album, "QA");
    }

    #[test]
    fn qq_wechat_and_qq_qr_use_distinct_titles_and_hints() {
        assert_eq!(OnlineSource::Qq.qr_login_title(false), "QQ 音乐扫码登录");
        assert_eq!(OnlineSource::Qq.qr_login_title(true), "QQ 音乐微信扫码登录");
        assert_eq!(OnlineSource::Qq.qr_scan_hint(false), "请使用手机 QQ 扫码");
        assert_eq!(OnlineSource::Qq.qr_scan_hint(true), "请使用微信扫码");
        assert_eq!(
            OnlineSource::Netease.qr_scan_hint(true),
            "请使用网易云音乐 App 扫码"
        );
    }
}
