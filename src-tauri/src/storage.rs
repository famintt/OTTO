//! Unified, atomic settings/profile persistence. Legacy JSON files are read once and retained.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use crate::model::{Profile, Settings};

pub const DOCUMENT_NAME: &str = "state.json";
pub const SCHEMA_VERSION: u32 = 1;
const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub schema_version: u32,
    pub settings: Settings,
    pub profiles: Vec<Profile>,
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("无法读取 {}: {e}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_STATE_BYTES + 1).read_to_end(&mut bytes)
        .map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!("{} 超出 64 MiB 本地状态预算，请备份后检查", path.display()));
    }
    serde_json::from_slice(&bytes).map(Some)
        .map_err(|e| format!("{} 已损坏，原文件已保留；请备份后修复 JSON: {e}", path.display()))
}

pub fn load(dir: &Path) -> Result<Document, String> {
    if let Some(doc) = read_json::<Document>(&dir.join(DOCUMENT_NAME))? {
        if doc.schema_version != SCHEMA_VERSION {
            return Err(format!("不支持的状态版本 {}，请使用兼容版本；未覆盖文件", doc.schema_version));
        }
        return Ok(doc);
    }
    // Missing files are defaults; malformed or inaccessible legacy files are errors.
    Ok(Document {
        schema_version: SCHEMA_VERSION,
        settings: read_json(&dir.join("settings.json"))?.unwrap_or_default(),
        profiles: read_json(&dir.join("profiles.json"))?.unwrap_or_default(),
    })
}

/// The temporary file is created on the same volume; a failed replacement leaves the old document intact.
pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| format!("序列化状态失败: {e}"))?;
    if bytes.len() as u64 > MAX_STATE_BYTES { return Err("本地状态超出 64 MiB 预算".into()); }
    let parent = path.parent().ok_or("状态文件没有父目录")?;
    fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
    let file_name = path.file_name().ok_or("状态文件名为空")?.to_string_lossy();
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".{file_name}.{}.{}.tmp", std::process::id(), sequence));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|e| format!("创建状态临时文件失败: {e}"))?;
    let result = (|| {
        file.write_all(&bytes).map_err(|e| format!("写入状态失败: {e}"))?;
        file.sync_all().map_err(|e| format!("同步状态失败: {e}"))?;
        drop(file);
        replace(&temporary, path).map_err(|e| format!("原子替换状态失败: {e}"))?;
        // Rename is the commit point. Directory fsync is best effort after commit,
        // because reporting a post-commit error would wrongly roll memory back.
        #[cfg(unix)] { let _ = File::open(parent).and_then(|directory| directory.sync_all()); }
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&temporary); }
    result
}

#[cfg(not(windows))]
fn replace(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(windows)]
fn replace(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(replaced: *const u16, replacement: *const u16, backup: *const u16,
            flags: u32, exclude: *mut std::ffi::c_void, reserved: *mut std::ffi::c_void) -> i32;
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let dest: Vec<u16> = destination.as_os_str().encode_wide().chain(Some(0)).collect();
    let exists = destination.try_exists()?;
    let ok = unsafe {
        if exists {
            ReplaceFileW(dest.as_ptr(), source.as_ptr(), std::ptr::null(), 0,
                std::ptr::null_mut(), std::ptr::null_mut())
        } else {
            MoveFileExW(source.as_ptr(), dest.as_ptr(), 0x8 /* MOVEFILE_WRITE_THROUGH */)
        }
    };
    if ok != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

pub fn next_settings(old: &Settings, mut candidate: Settings) -> Result<Settings, String> {
    if candidate.revision != old.revision {
        return Err("设置已被其他操作更新，请重新加载后保存".into());
    }
    if candidate.ctl_secret.is_empty() { candidate.ctl_secret = old.ctl_secret.clone(); }
    validate_settings(&candidate)?;
    candidate.revision = old.revision.checked_add(1).ok_or("设置版本已耗尽")?;
    Ok(candidate)
}

pub fn validate_settings(settings: &Settings) -> Result<(), String> {
    if settings.mixed_port == 0 || settings.ctl_port == 0 || settings.mixed_port == settings.ctl_port {
        return Err("混合端口与控制端口必须为不同的 1–65535 端口".into());
    }
    if !matches!(settings.mode.as_str(), "rule" | "global" | "direct") { return Err("未知代理模式".into()); }
    if !matches!(settings.log_level.as_str(), "debug" | "info" | "warning" | "error" | "silent") {
        return Err("未知日志等级".into());
    }
    if settings.ctl_secret.len() < 16 || settings.ctl_secret.len() > 256
        || settings.ctl_secret.chars().any(|c| c.is_control()) {
        return Err("控制器密钥长度应为 16–256 字节且不得包含控制字符".into());
    }
    if settings.test_url.len() > 2048 || settings.test_url.chars().any(|c| c.is_control())
        || !(settings.test_url.starts_with("https://") || settings.test_url.starts_with("http://")) {
        return Err("测速地址必须为不超过 2048 字节的 HTTP(S) URL".into());
    }
    Ok(())
}

/// Apply first, persist second; either failure is visible and triggers runtime rollback.
pub fn commit_change(
    apply: impl FnOnce() -> Result<(), String>,
    persist: impl FnOnce() -> Result<(), String>,
    rollback: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    match apply().and_then(|_| persist()) {
        Ok(()) => Ok(()),
        Err(error) => match rollback(&error) {
            Ok(()) => Err(format!("修改未提交，已恢复原配置: {error}")),
            Err(recovery) => Err(format!("修改未提交: {error}；恢复原配置失败: {recovery}。请停止内核并检查日志")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    fn settings() -> Settings { Settings { ctl_secret: "0123456789abcdef".into(), ..Settings::default() } }
    fn sandbox(label: &str) -> std::path::PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("otto-storage-{label}-{}-{sequence}", std::process::id()));
        fs::create_dir_all(&dir).unwrap(); dir
    }
    #[test]
    fn corruption_is_not_replaced_by_defaults() {
        let dir = sandbox("corrupt");
        fs::write(dir.join("settings.json"), b"{broken").unwrap();
        assert!(load(&dir).unwrap_err().contains("已损坏"));
        assert_eq!(fs::read(dir.join("settings.json")).unwrap(), b"{broken");
        assert!(!dir.join(DOCUMENT_NAME).exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_migration_keeps_clash_profiles_and_original_files() {
        let dir = sandbox("legacy");
        let profile: Profile = serde_json::from_value(serde_json::json!({"id":7,"name":"Clash","kind":"remote","url":null,"node_count":1,"updated_at":1,"clash_yaml":"proxies: []"})).unwrap();
        fs::write(dir.join("settings.json"), serde_json::to_vec(&settings()).unwrap()).unwrap();
        fs::write(dir.join("profiles.json"), serde_json::to_vec(&vec![profile]).unwrap()).unwrap();
        let document = load(&dir).unwrap();
        atomic_write_json(&dir.join(DOCUMENT_NAME), &document).unwrap();
        assert_eq!(load(&dir).unwrap().profiles[0].clash_yaml.as_deref(), Some("proxies: []"));
        assert!(dir.join("settings.json").exists() && dir.join("profiles.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn atomic_replacement_preserves_old_document_on_failure() {
        let dir = sandbox("replace"); let path = dir.join(DOCUMENT_NAME);
        atomic_write_json(&path, &serde_json::json!({"revision": 1})).unwrap();
        atomic_write_json(&path, &serde_json::json!({"revision": 2})).unwrap();
        assert_eq!(read_json::<serde_json::Value>(&path).unwrap().unwrap()["revision"], 2);
        let invalid = dir.join("directory"); fs::create_dir(&invalid).unwrap();
        assert!(atomic_write_json(&invalid, &settings()).is_err());
        assert!(invalid.is_dir());
        assert_eq!(read_json::<serde_json::Value>(&path).unwrap().unwrap()["revision"], 2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn stale_saves_cannot_overwrite_newer_settings() {
        let old = settings(); let mut wanted = old.clone(); wanted.mixed_port = 7891;
        let current = next_settings(&old, wanted.clone()).unwrap();
        assert_eq!(current.revision, 1);
        assert!(next_settings(&current, wanted).unwrap_err().contains("重新加载"));
    }
    #[test]
    fn persistence_failure_rolls_back_runtime_and_reports_recovery_failure() {
        let calls = RefCell::new(Vec::new());
        let error = commit_change(|| { calls.borrow_mut().push("apply"); Ok(()) },
            || { calls.borrow_mut().push("persist"); Err("disk full".into()) },
            |_| { calls.borrow_mut().push("rollback"); Err("old core unavailable".into()) }).unwrap_err();
        assert_eq!(*calls.borrow(), vec!["apply", "persist", "rollback"]);
        assert!(error.contains("disk full") && error.contains("old core unavailable"));
    }
    #[test]
    fn apply_failure_never_persists_candidate() {
        let persisted = RefCell::new(false);
        let result = commit_change(|| Err("invalid config".into()),
            || { *persisted.borrow_mut() = true; Ok(()) }, |_| Ok(()));
        assert!(result.unwrap_err().contains("已恢复")); assert!(!*persisted.borrow());
    }
}
