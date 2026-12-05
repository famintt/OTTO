//! Session-owned system proxy takeover with a durable, retryable recovery journal.

#[cfg(any(windows, target_os = "macos", test))]
#[path = "sysproxy_policy.rs"]
mod policy;

#[cfg(any(windows, target_os = "macos"))]
static OPERATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(any(windows, target_os = "macos"))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Backup<S> {
    version: u8,
    platform: String,
    original: S,
    applied: S,
    pending: Option<S>,
    restoring: bool,
}

#[cfg(any(windows, target_os = "macos"))]
fn load_backup<S: serde::de::DeserializeOwned>(
    path: &std::path::Path,
    platform: &str,
) -> Result<Option<policy::Lease<S>>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取系统代理恢复日志失败: {error}")),
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("系统代理恢复日志损坏，未更改系统代理: {error}"))?;
    // Legacy backups have no applied-state proof and must never authorize a restore.
    // A new explicit takeover replaces them with a fresh, complete snapshot.
    if value.get("version").is_none() {
        return Ok(None);
    }
    let saved: Backup<S> = serde_json::from_value(value)
        .map_err(|error| format!("系统代理恢复日志格式无效: {error}"))?;
    if saved.version != 2 || saved.platform != platform {
        return Err("系统代理恢复日志版本或平台不匹配，未更改系统代理".into());
    }
    Ok(Some(policy::Lease {
        original: saved.original,
        applied: saved.applied,
        pending: saved.pending,
        restoring: saved.restoring,
    }))
}

#[cfg(any(windows, target_os = "macos"))]
fn save_backup<S: serde::Serialize>(
    path: &std::path::Path,
    platform: &str,
    lease: &policy::Lease<S>,
) -> Result<(), String> {
    use std::io::Write;
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let bytes = serde_json::to_vec_pretty(&Backup {
        version: 2,
        platform: platform.to_owned(),
        original: &lease.original,
        applied: &lease.applied,
        pending: lease.pending.as_ref(),
        restoring: lease.restoring,
    })
    .map_err(|error| format!("编码系统代理恢复日志失败: {error}"))?;
    let parent = path.parent().ok_or("系统代理恢复日志目录无效")?;
    std::fs::create_dir_all(parent).map_err(|error| format!("创建恢复日志目录失败: {error}"))?;
    let sequence = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_extension(format!("tmp-{}-{sequence}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        crate::storage::replace(&temp, path)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "保存系统代理恢复日志失败，未继续写入系统代理: {error}"
        ));
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn clear_backup(path: &std::path::Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("删除系统代理恢复日志失败: {error}")),
    }
}

#[cfg(windows)]
mod platform {
    use super::{clear_backup, load_backup, policy, save_backup};
    use policy::{Backend, Lease};
    use winreg::enums::*;
    use winreg::types::ToRegValue;
    use winreg::{RegKey, RegValue};

    const KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    const NAMES: [&str; 3] = ["ProxyServer", "ProxyEnable", "ProxyOverride"];

    // Raw type and bytes preserve empty, missing, REG_EXPAND_SZ, and unusual values.
    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    struct Value {
        kind: u32,
        bytes: Vec<u8>,
    }
    type Snapshot = [Option<Value>; 3];

    impl Value {
        fn from_raw(value: RegValue) -> Self {
            Self {
                kind: value.vtype as u32,
                bytes: value.bytes,
            }
        }
        fn to_raw(&self) -> Result<RegValue, String> {
            let vtype = match self.kind {
                0 => REG_NONE,
                1 => REG_SZ,
                2 => REG_EXPAND_SZ,
                3 => REG_BINARY,
                4 => REG_DWORD,
                5 => REG_DWORD_BIG_ENDIAN,
                6 => REG_LINK,
                7 => REG_MULTI_SZ,
                8 => REG_RESOURCE_LIST,
                9 => REG_FULL_RESOURCE_DESCRIPTOR,
                10 => REG_RESOURCE_REQUIREMENTS_LIST,
                11 => REG_QWORD,
                _ => return Err("恢复日志含未知注册表类型，未更改系统代理".into()),
            };
            Ok(RegValue {
                vtype,
                bytes: self.bytes.clone(),
            })
        }
    }

    fn backup_path() -> Result<std::path::PathBuf, String> {
        // 与 state::app_dir() 保持一致(支持 Portable 与 OTTO_DATA_DIR,安装版仍为 %APPDATA%\OTTO)
        Ok(crate::storage::try_windows_app_dir()?.join("sysproxy-backup.json"))
    }

    fn notify_change() {
        #[link(name = "wininet")]
        extern "system" {
            fn InternetSetOptionW(
                handle: *mut std::ffi::c_void,
                option: u32,
                buffer: *const std::ffi::c_void,
                length: u32,
            ) -> i32;
        }
        unsafe {
            InternetSetOptionW(std::ptr::null_mut(), 39, std::ptr::null(), 0);
            InternetSetOptionW(std::ptr::null_mut(), 37, std::ptr::null(), 0);
        }
    }

    struct Registry {
        key: RegKey,
        path: std::path::PathBuf,
    }
    impl Registry {
        fn open(path: std::path::PathBuf) -> Result<Self, String> {
            let key = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(KEY_PATH, KEY_READ | KEY_WRITE)
                .map_err(|error| format!("打开系统代理注册表失败: {error}"))?;
            Ok(Self { key, path })
        }
    }
    impl Backend for Registry {
        type Snapshot = Snapshot;
        fn load(&mut self) -> Result<Option<Lease<Snapshot>>, String> {
            let saved: Option<Lease<Snapshot>> = load_backup(&self.path, "windows")?;
            if let Some(lease) = &saved {
                for snapshot in [&lease.original, &lease.applied]
                    .into_iter()
                    .chain(lease.pending.iter())
                {
                    for value in snapshot.iter().flatten() {
                        value.to_raw()?;
                    }
                }
            }
            Ok(saved)
        }
        fn save(&mut self, lease: &Lease<Snapshot>) -> Result<(), String> {
            save_backup(&self.path, "windows", lease)
        }
        fn clear(&mut self) -> Result<(), String> {
            clear_backup(&self.path)
        }
        fn read(&mut self) -> Result<Snapshot, String> {
            let mut snapshot = [None, None, None];
            for (index, name) in NAMES.iter().enumerate() {
                snapshot[index] = match self.key.get_raw_value(name) {
                    Ok(value) => Some(Value::from_raw(value)),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => return Err(format!("读取 {name} 失败: {error}")),
                };
            }
            Ok(snapshot)
        }
        fn steps(&self, from: &Snapshot, to: &Snapshot) -> Result<Vec<Snapshot>, String> {
            let mut current = from.clone();
            let mut steps = Vec::new();
            for index in 0..NAMES.len() {
                if current[index] != to[index] {
                    current[index] = to[index].clone();
                    steps.push(current.clone());
                }
            }
            Ok(steps)
        }
        fn write(&mut self, from: &Snapshot, to: &Snapshot) -> Result<(), String> {
            let changed: Vec<usize> = (0..NAMES.len())
                .filter(|&index| from[index] != to[index])
                .collect();
            if changed.len() != 1 {
                return Err("系统代理恢复步骤无效".into());
            }
            let index = changed[0];
            let result = match &to[index] {
                Some(value) => self.key.set_raw_value(NAMES[index], &value.to_raw()?),
                None => match self.key.delete_value(NAMES[index]) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            };
            result.map_err(|error| format!("写入/删除 {} 失败: {error}", NAMES[index]))?;
            notify_change();
            Ok(())
        }
    }

    pub(super) fn enable(port: u16) -> Result<(), String> {
        let mut registry = Registry::open(backup_path()?)?;
        policy::acquire(&mut registry, |current| {
            let mut next = current.clone();
            next[0] = Some(Value::from_raw(format!("127.0.0.1:{port}").to_reg_value()));
            next[1] = Some(Value::from_raw(1u32.to_reg_value()));
            Ok(next)
        })
    }
    pub(super) fn disable() -> Result<(), String> {
        let path = backup_path()?;
        if load_backup::<Snapshot>(&path, "windows")?.is_none() {
            return Ok(());
        }
        policy::release(&mut Registry::open(path)?)
    }
    pub(super) fn is_owned() -> Result<bool, String> {
        let path = backup_path()?;
        if load_backup::<Snapshot>(&path, "windows")?.is_none() {
            return Ok(false);
        }
        policy::is_owned(&mut Registry::open(path)?)
    }
}

// Windows tests compile this adapter too; tests below never invoke platform commands.
#[cfg(any(target_os = "macos", all(windows, test)))]
mod macos_platform {
    use super::{clear_backup, load_backup, policy, save_backup};
    use policy::{Backend, Lease};

    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    struct Proxy {
        enabled: bool,
        server: String,
        port: u16,
        authenticated: bool,
    }
    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    struct Snapshot {
        service: String,
        proxies: [Proxy; 2],
    }

    fn networksetup(args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("/usr/sbin/networksetup")
            .args(args)
            .output()
            .map_err(|error| format!("执行 networksetup 失败: {error}"))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        Err(format!(
            "networksetup 失败: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    fn quote(argument: &str) -> String {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }

    fn privileged(args: &[&str]) -> Result<(), String> {
        let command = format!(
            "/usr/sbin/networksetup {}",
            args.iter()
                .map(|arg| quote(arg))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let escaped = command
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        let script = format!("do shell script \"{escaped}\" with administrator privileges");
        let output = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
            .map_err(|error| format!("调用 osascript 失败: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "设置系统代理失败或已取消: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    fn backup_path() -> Result<std::path::PathBuf, String> {
        Ok(crate::storage::try_macos_app_dir()?.join("sysproxy-backup.json"))
    }

    fn primary_service() -> Result<String, String> {
        for line in networksetup(&["-listallnetworkservices"])?.lines().skip(1) {
            let name = line.trim();
            if name.is_empty() || name.starts_with('*') {
                continue;
            }
            if let Ok(info) = networksetup(&["-getinfo", name]) {
                if info.lines().any(|line| {
                    line.trim()
                        .strip_prefix("IP address:")
                        .is_some_and(|ip| !ip.trim().is_empty() && ip.trim() != "none")
                }) {
                    return Ok(name.to_owned());
                }
            }
        }
        Err("未找到已联网的网络服务，请确认 Wi-Fi 或以太网已连接".into())
    }

    fn parse_proxy(text: &str) -> Result<Proxy, String> {
        let mut enabled = None;
        let mut server = None;
        let mut port = None;
        let mut authenticated = None;
        for line in text.lines().map(str::trim) {
            if let Some(value) = line.strip_prefix("Enabled:") {
                enabled = match value.trim() {
                    "Yes" => Some(true),
                    "No" => Some(false),
                    _ => None,
                };
            } else if let Some(value) = line.strip_prefix("Server:") {
                server = Some(value.trim().to_owned());
            } else if let Some(value) = line.strip_prefix("Port:") {
                port = value.trim().parse::<u16>().ok();
            } else if let Some(value) = line.strip_prefix("Authenticated Proxy Enabled:") {
                authenticated = match value.trim() {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
            }
        }
        Ok(Proxy {
            enabled: enabled.ok_or("无法读取代理启用状态，未更改系统代理")?,
            server: server.ok_or("无法读取代理地址，未更改系统代理")?,
            port: port.ok_or("无法读取代理端口，未更改系统代理")?,
            authenticated: authenticated.ok_or("无法读取代理认证状态，未更改系统代理")?,
        })
    }

    struct Network {
        service: String,
        path: std::path::PathBuf,
    }
    impl Network {
        fn open() -> Result<Self, String> {
            let path = backup_path()?;
            let saved: Option<Lease<Snapshot>> = load_backup(&path, "macos")?;
            let service = match saved {
                Some(lease) => lease.original.service,
                None => primary_service()?,
            };
            Ok(Self { service, path })
        }
    }
    impl Backend for Network {
        type Snapshot = Snapshot;
        fn load(&mut self) -> Result<Option<Lease<Snapshot>>, String> {
            load_backup(&self.path, "macos")
        }
        fn save(&mut self, lease: &Lease<Snapshot>) -> Result<(), String> {
            save_backup(&self.path, "macos", lease)
        }
        fn clear(&mut self) -> Result<(), String> {
            clear_backup(&self.path)
        }
        fn read(&mut self) -> Result<Snapshot, String> {
            Ok(Snapshot {
                service: self.service.clone(),
                proxies: [
                    parse_proxy(&networksetup(&["-getwebproxy", &self.service])?)?,
                    parse_proxy(&networksetup(&["-getsecurewebproxy", &self.service])?)?,
                ],
            })
        }
        fn steps(&self, from: &Snapshot, to: &Snapshot) -> Result<Vec<Snapshot>, String> {
            if from.service != to.service {
                return Err("恢复日志网络服务不匹配".into());
            }
            let mut current = from.clone();
            let mut steps = Vec::new();
            for index in 0..2 {
                let original = &current.proxies[index];
                let desired = &to.proxies[index];
                if original.authenticated != desired.authenticated {
                    return Err("不能自动覆盖代理认证状态".into());
                }
                // Disable first so an invalid legacy endpoint cannot leave a dead proxy enabled.
                if !desired.enabled && current.proxies[index].enabled {
                    current.proxies[index].enabled = false;
                    steps.push(current.clone());
                }
                if current.proxies[index].server != desired.server
                    || current.proxies[index].port != desired.port
                {
                    // networksetup -set*proxy also enables that proxy: journal this side effect.
                    current.proxies[index] = Proxy {
                        enabled: true,
                        ..desired.clone()
                    };
                    steps.push(current.clone());
                }
                if current.proxies[index].enabled != desired.enabled {
                    current.proxies[index].enabled = desired.enabled;
                    steps.push(current.clone());
                }
            }
            Ok(steps)
        }
        fn write(&mut self, from: &Snapshot, to: &Snapshot) -> Result<(), String> {
            let changed: Vec<usize> = (0..2)
                .filter(|&index| from.proxies[index] != to.proxies[index])
                .collect();
            if changed.len() != 1 || from.service != to.service {
                return Err("系统代理恢复步骤无效".into());
            }
            let index = changed[0];
            let before = &from.proxies[index];
            let after = &to.proxies[index];
            let port = after.port.to_string();
            let args = if before.server != after.server || before.port != after.port {
                vec![
                    if index == 0 {
                        "-setwebproxy"
                    } else {
                        "-setsecurewebproxy"
                    },
                    self.service.as_str(),
                    after.server.as_str(),
                    port.as_str(),
                ]
            } else {
                vec![
                    if index == 0 {
                        "-setwebproxystate"
                    } else {
                        "-setsecurewebproxystate"
                    },
                    self.service.as_str(),
                    if after.enabled { "on" } else { "off" },
                ]
            };
            if networksetup(&args).is_err() {
                privileged(&args)?;
            }
            if self.read()? != *to {
                return Err("系统代理写入后状态不匹配，保留恢复日志".into());
            }
            Ok(())
        }
    }

    pub(super) fn enable(port: u16) -> Result<(), String> {
        policy::acquire(&mut Network::open()?, |current| {
            if current.proxies.iter().any(|proxy| proxy.authenticated) {
                return Err(
                    "当前网络使用认证代理，无法完整备份认证信息，请手动设置系统代理".into(),
                );
            }
            let mut next = current.clone();
            for proxy in &mut next.proxies {
                proxy.server = "127.0.0.1".into();
                proxy.port = port;
                proxy.enabled = true;
            }
            Ok(next)
        })
    }
    pub(super) fn disable() -> Result<(), String> {
        if load_backup::<Snapshot>(&backup_path()?, "macos")?.is_none() {
            return Ok(());
        }
        policy::release(&mut Network::open()?)
    }
    pub(super) fn is_owned() -> Result<bool, String> {
        if load_backup::<Snapshot>(&backup_path()?, "macos")?.is_none() {
            return Ok(false);
        }
        policy::is_owned(&mut Network::open()?)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn snapshot(enabled: bool, server: &str, port: u16) -> Snapshot {
            let proxy = Proxy {
                enabled,
                server: server.into(),
                port,
                authenticated: false,
            };
            Snapshot {
                service: "Wi-Fi".into(),
                proxies: [proxy.clone(), proxy],
            }
        }

        #[test]
        fn parses_disabled_empty_proxy_without_inventing_defaults() {
            let parsed =
                parse_proxy("Enabled: No\nServer: \nPort: 0\nAuthenticated Proxy Enabled: 0\n")
                    .unwrap();
            assert_eq!(parsed, snapshot(false, "", 0).proxies[0]);
            assert!(parse_proxy("Enabled: Yes\nServer: host\nPort: 80\n").is_err());
        }

        #[test]
        fn disabled_restore_turns_off_before_replacing_endpoints() {
            let from = snapshot(true, "127.0.0.1", 7890);
            let original = snapshot(false, "", 0);
            let backend = Network {
                service: from.service.clone(),
                path: std::path::PathBuf::new(),
            };
            let steps = backend.steps(&from, &original).unwrap();
            assert_eq!(steps.len(), 6);
            assert!(!steps[0].proxies[0].enabled);
            assert_eq!(steps[0].proxies[0].server, "127.0.0.1");
            assert_eq!(steps[1].proxies[0].server, "");
            assert!(steps[1].proxies[0].enabled);
            assert!(!steps[2].proxies[0].enabled);
            assert_eq!(steps.last(), Some(&original));
        }

        #[test]
        fn restore_plan_rejects_service_or_authentication_changes() {
            let from = snapshot(true, "127.0.0.1", 7890);
            let backend = Network {
                service: from.service.clone(),
                path: std::path::PathBuf::new(),
            };
            let mut changed = from.clone();
            changed.service = "Ethernet".into();
            assert!(backend.steps(&from, &changed).is_err());
            changed = from.clone();
            changed.proxies[0].authenticated = true;
            assert!(backend.steps(&from, &changed).is_err());
        }
    }
}

#[cfg(target_os = "macos")]
use macos_platform as platform;

#[cfg(any(windows, target_os = "macos"))]
pub fn enable(port: u16) -> Result<(), String> {
    if port == 0 {
        return Err("系统代理端口不能为 0".into());
    }
    let _guard = OPERATION.lock().map_err(|_| "系统代理操作锁损坏")?;
    platform::enable(port)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn disable() -> Result<(), String> {
    let _guard = OPERATION.lock().map_err(|_| "系统代理操作锁损坏")?;
    platform::disable()
}

/// Whether the live system values still match the completed OTTO lease.
#[cfg(any(windows, target_os = "macos"))]
pub fn is_owned() -> bool {
    let Ok(_guard) = OPERATION.lock() else {
        return false;
    };
    platform::is_owned().unwrap_or(false)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn enable(_port: u16) -> Result<(), String> {
    Err("当前系统暂不支持自动设置系统代理".into())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn disable() -> Result<(), String> {
    Ok(())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_owned() -> bool {
    false
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod backup_tests {
    use super::{clear_backup, load_backup, policy, save_backup};

    #[test]
    fn save_backup_atomically_overwrites_existing_journal() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("otto-sysproxy-backup-{}-{unique}", std::process::id()));
        let path = dir.join("sysproxy-backup.json");
        let first = policy::Lease {
            original: "orig".to_string(),
            applied: "step-1".to_string(),
            pending: Some("step-2".to_string()),
            restoring: false,
        };
        let second = policy::Lease {
            original: "orig".to_string(),
            applied: "step-2".to_string(),
            pending: None,
            restoring: false,
        };
        save_backup(&path, "windows", &first).unwrap();
        assert_eq!(load_backup::<String>(&path, "windows").unwrap(), Some(first));
        save_backup(&path, "windows", &second).unwrap();
        assert_eq!(load_backup::<String>(&path, "windows").unwrap(), Some(second));
        clear_backup(&path).unwrap();
        assert_eq!(load_backup::<String>(&path, "windows").unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
