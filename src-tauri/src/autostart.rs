//! Windows 开机自启(HKCU\Software\Microsoft\Windows\CurrentVersion\Run)

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "OTTO";

#[cfg(windows)]
pub fn set(enabled: bool) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(RUN_KEY)
        .map_err(|e| format!("打开注册表失败: {e}"))?;
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cmd = format!("\"{}\"", exe.display());
        key.set_value(VALUE_NAME, &cmd)
            .map_err(|e| format!("写入自启项失败: {e}"))?;
    } else {
        let _ = key.delete_value(VALUE_NAME);
    }
    Ok(())
}

#[cfg(windows)]
pub fn enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(VALUE_NAME))
        .is_ok()
}

#[cfg(target_os = "macos")]
fn plist_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("Library/LaunchAgents/com.famintt.otto.plist")
}

#[cfg(target_os = "macos")]
pub fn set(enabled: bool) -> Result<(), String> {
    let path = plist_path();
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("取可执行路径失败: {e}"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("创建 LaunchAgents 目录失败: {e}"))?;
        }
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n\
             \x20 <key>Label</key><string>com.famintt.otto</string>\n\
             \x20 <key>ProgramArguments</key><array><string>{}</string></array>\n\
             \x20 <key>RunAtLoad</key><true/>\n\
             \x20 <key>KeepAlive</key><false/>\n</dict>\n</plist>\n",
            exe.display()
        );
        std::fs::write(&path, body).map_err(|e| format!("写入 LaunchAgent 失败: {e}"))?;
        let _ = std::process::Command::new("/bin/launchctl")
            .arg("load")
            .arg("-w")
            .arg(&path)
            .status();
        Ok(())
    } else {
        let _ = std::process::Command::new("/bin/launchctl")
            .arg("unload")
            .arg("-w")
            .arg(&path)
            .status();
        let _ = std::fs::remove_file(&path);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub fn enabled() -> bool {
    plist_path().exists()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn set(_enabled: bool) -> Result<(), String> {
    Err("当前系统暂不支持开机自启".into())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn enabled() -> bool {
    false
}
