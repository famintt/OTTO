//! Windows 系统代理接管(HKCU\...\Internet Settings)

#[cfg(windows)]
const KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

#[cfg(windows)]
fn notify_change() {
    #[link(name = "wininet")]
    extern "system" {
        fn InternetSetOptionW(
            hinternet: *mut std::ffi::c_void,
            dwoption: u32,
            lpbuffer: *const std::ffi::c_void,
            dwbufferlength: u32,
        ) -> i32;
    }
    const INTERNET_OPTION_SETTINGS_CHANGED: u32 = 39;
    const INTERNET_OPTION_REFRESH: u32 = 37;
    unsafe {
        InternetSetOptionW(std::ptr::null_mut(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null(), 0);
        InternetSetOptionW(std::ptr::null_mut(), INTERNET_OPTION_REFRESH, std::ptr::null(), 0);
    }
}

#[cfg(windows)]
pub fn enable(port: u16) -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(KEY_PATH, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开注册表失败: {e}"))?;
    // 备份原值,便于还原
    let backup = std::env::var("APPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("OTTOX").join("sysproxy-backup.json"))
        .ok();
    if let Some(path) = &backup {
        if !path.exists() {
            let prev_enable: u32 = key.get_value("ProxyEnable").unwrap_or(0);
            let prev_server: String = key.get_value("ProxyServer").unwrap_or_default();
            let prev_override: String = key.get_value("ProxyOverride").unwrap_or_default();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let body = serde_json::json!({
                "ProxyEnable": prev_enable,
                "ProxyServer": prev_server,
                "ProxyOverride": prev_override,
            });
            let _ = std::fs::write(path, serde_json::to_string_pretty(&body).unwrap_or_default());
        }
    }
    key.set_value("ProxyServer", &format!("127.0.0.1:{port}"))
        .map_err(|e| format!("写入 ProxyServer 失败: {e}"))?;
    key.set_value("ProxyEnable", &1u32)
        .map_err(|e| format!("写入 ProxyEnable 失败: {e}"))?;
    notify_change();
    Ok(())
}

#[cfg(windows)]
pub fn disable() -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(KEY_PATH, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开注册表失败: {e}"))?;
    key.set_value("ProxyEnable", &0u32)
        .map_err(|e| format!("写入 ProxyEnable 失败: {e}"))?;
    // 有备份则还原服务器值
    if let Ok(appdata) = std::env::var("APPDATA") {
        let path = std::path::Path::new(&appdata).join("OTTOX").join("sysproxy-backup.json");
        if let Ok(txt) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                if let Some(server) = v.get("ProxyServer").and_then(|x| x.as_str()) {
                    if !server.is_empty() {
                        let _ = key.set_value("ProxyServer", &server);
                    }
                }
                if let Some(ov) = v.get("ProxyOverride").and_then(|x| x.as_str()) {
                    if !ov.is_empty() {
                        let _ = key.set_value("ProxyOverride", &ov);
                    }
                }
            }
        }
    }
    notify_change();
    Ok(())
}

#[cfg(not(windows))]
pub fn enable(_port: u16) -> Result<(), String> {
    Err("仅支持 Windows".into())
}

#[cfg(not(windows))]
pub fn disable() -> Result<(), String> {
    Err("仅支持 Windows".into())
}
