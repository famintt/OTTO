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
        .map(|p| p.join("OTTO").join("sysproxy-backup.json"))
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
        let path = std::path::Path::new(&appdata).join("OTTO").join("sysproxy-backup.json");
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

#[cfg(target_os = "macos")]
fn sh(script: &str) -> Result<String, String> {
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .output()
        .map_err(|e| format!("执行失败: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "命令执行失败".into() } else { err })
    }
}

/// 提权执行:把脚本落到临时文件,再用 osascript 以管理员身份运行(系统会弹密码框)。
#[cfg(target_os = "macos")]
fn run_privileged(script: &str) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!("otto-sysproxy-{}.sh", std::process::id()));
    std::fs::write(&path, format!("#!/bin/sh\nset -e\n{script}\n"))
        .map_err(|e| format!("写临时脚本失败: {e}"))?;
    let _ = std::process::Command::new("/bin/chmod").arg("755").arg(&path).status();
    let osa = format!(
        "do shell script \"/bin/sh '{}'\" with administrator privileges",
        path.display()
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&osa)
        .output()
        .map_err(|e| format!("调用 osascript 失败: {e}"))?;
    let _ = std::fs::remove_file(&path);
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "设置系统代理需要管理员权限,已取消".into() } else { err })
    }
}

#[cfg(target_os = "macos")]
fn backup_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("Library/Application Support/com.famintt.otto/sysproxy-backup.json")
}

/// 当前有 IP 的网络服务(通常是 Wi-Fi 或 Ethernet)
#[cfg(target_os = "macos")]
fn primary_service() -> Option<String> {
    let txt = sh("/usr/sbin/networksetup -listallnetworkservices").ok()?;
    for line in txt.lines().skip(1) {
        let name = line.trim();
        if name.is_empty() || name.starts_with('*') {
            continue; // * 开头表示该服务已停用
        }
        let cmd = format!("/usr/sbin/networksetup -getinfo \"{}\"", name);
        if let Ok(info) = sh(&cmd) {
            let has_ip = info.lines().any(|l| {
                let t = l.trim();
                t.starts_with("IP address:") && t.len() > "IP address:".len() + 1
            });
            if has_ip {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// 从 networksetup -getwebproxy 输出里解出 (server, port)
#[cfg(target_os = "macos")]
fn parse_proxy(text: &str) -> Option<(String, u16)> {
    let mut enabled = false;
    let mut server = String::new();
    let mut port: u16 = 0;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Enabled:") {
            enabled = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = line.strip_prefix("Server:") {
            server = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Port:") {
            port = v.trim().parse().unwrap_or(0);
        }
    }
    if enabled && !server.is_empty() && port > 0 {
        Some((server, port))
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
pub fn enable(port: u16) -> Result<(), String> {
    let svc = primary_service()
        .ok_or_else(|| "未找到已联网的网络服务(请确认 Wi-Fi 或以太网已连接)".to_string())?;
    let path = backup_path();
    if !path.exists() {
        let web = sh(&format!("/usr/sbin/networksetup -getwebproxy \"{}\"", svc)).unwrap_or_default();
        let sec = sh(&format!("/usr/sbin/networksetup -getsecurewebproxy \"{}\"", svc)).unwrap_or_default();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let body = serde_json::json!({ "service": svc, "web": web, "secure": sec });
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap_or_default());
    }
    let script = format!(
        "/usr/sbin/networksetup -setwebproxy '{svc}' 127.0.0.1 {port}\n\
         /usr/sbin/networksetup -setsecurewebproxy '{svc}' 127.0.0.1 {port}\n\
         /usr/sbin/networksetup -setwebproxystate '{svc}' on\n\
         /usr/sbin/networksetup -setsecurewebproxystate '{svc}' on",
        svc = svc,
        port = port
    );
    match sh(&script) {
        Ok(_) => Ok(()),
        Err(_) => run_privileged(&script),
    }
}

#[cfg(target_os = "macos")]
pub fn disable() -> Result<(), String> {
    let path = backup_path();
    let mut svc = primary_service().unwrap_or_default();
    let mut restore: Option<(String, String)> = None;
    if let Ok(txt) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
            if let Some(s) = v.get("service").and_then(|x| x.as_str()) {
                if !s.is_empty() {
                    svc = s.to_string();
                }
            }
            restore = Some((
                v.get("web").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                v.get("secure").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            ));
        }
    }
    if svc.is_empty() {
        return Err("未找到网络服务,无法还原系统代理".into());
    }
    let mut script = format!(
        "/usr/sbin/networksetup -setwebproxystate '{svc}' off\n\
         /usr/sbin/networksetup -setsecurewebproxystate '{svc}' off",
        svc = svc
    );
    if let Some((web, sec)) = restore {
        if let Some((server, port)) = parse_proxy(&web) {
            script.push_str(&format!(
                "\n/usr/sbin/networksetup -setwebproxy '{svc}' {server} {port}\n\
                 /usr/sbin/networksetup -setwebproxystate '{svc}' on",
                svc = svc
            ));
        }
        if let Some((server, port)) = parse_proxy(&sec) {
            script.push_str(&format!(
                "\n/usr/sbin/networksetup -setsecurewebproxy '{svc}' {server} {port}\n\
                 /usr/sbin/networksetup -setsecurewebproxystate '{svc}' on",
                svc = svc
            ));
        }
    }
    let res = match sh(&script) {
        Ok(_) => Ok(()),
        Err(_) => run_privileged(&script),
    };
    if res.is_ok() {
        let _ = std::fs::remove_file(&path);
    }
    res
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn enable(_port: u16) -> Result<(), String> {
    Err("当前系统暂不支持自动设置系统代理".into())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn disable() -> Result<(), String> {
    Err("当前系统暂不支持自动设置系统代理".into())
}
