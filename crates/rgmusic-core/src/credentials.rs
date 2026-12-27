//! 登录凭据存取：平台 token 统一走系统凭据管理器（keyring），不再明文落库。
//! SQLite 只保留非敏感字段（昵称、uid 等）。
//!
//! 不做旧版本明文 token 迁移；启动与登录态读取均只查进程内缓存和 keyring。
//!
//! 引擎/命令层的读取统一走 get；测试代码（#[ignore] 网络用例）仍可直连
//! 本机数据库或 keyring 自行取值。

use std::collections::HashMap;
use std::sync::OnceLock;

use parking_lot::RwLock;

/// 进程内凭据缓存：消除每次业务命令都触发系统凭据管理器同步 IPC
/// （Windows CredRead / Linux D-Bus Secret Service / macOS Keychain），
/// 写入或清除时立即同步更新缓存
static CRED_CACHE: OnceLock<RwLock<HashMap<String, Option<String>>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<String, Option<String>>> {
    CRED_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// keyring 服务名（Entry::new(SERVICE, user)，user 复用 settings 表历史键名）
const SERVICE: &str = "RGmusic";

fn entry(key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, key).map_err(|e| {
        format!("凭据管理器不可用: {e}")
    })
}

/// 读取平台 token；无凭据返回 None（含空串视为无）
pub fn get(key: &str) -> Option<String> {
    if let Some(hit) = cache().read().get(key) {
        return hit.clone();
    }
    let val = match entry(key).ok()?.get_password() {
        Ok(value) => Some(value).filter(|s| !s.is_empty()),
        Err(keyring::Error::NoEntry) => None,
        Err(_) => return None,
    };
    cache().write().insert(key.to_string(), val.clone());
    val
}

/// 写入平台 token（空串 = 清除）
pub fn set(key: &str, value: &str) -> Result<(), String> {
    let e = entry(key)?;
    if value.is_empty() {
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {
                cache().write().insert(key.to_string(), None);
                Ok(())
            }
            Err(err) => Err(format!("清除凭据失败: {err}")),
        }
    } else {
        e.set_password(value).map_err(|err| {
            format!("保存凭据失败: {err}")
        })?;
        cache()
            .write()
            .insert(key.to_string(), Some(value.to_string()));
        Ok(())
    }
}

/// 清除平台 token（幂等）
pub fn clear(key: &str) {
    let _ = set(key, "");
}

