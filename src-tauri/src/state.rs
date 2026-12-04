use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use crate::model::{LogLine, Profile, Settings};

pub struct Runtime {
    pub child: Option<std::process::Child>,
    /// 用户主动停止:看门狗不再自动重启
    pub stop_requested: bool,
    /// 自动重启次数
    pub restarts: u32,
    /// 实际生效的控制端口(被占用时会顺延)
    pub ctl_port: u16,
    /// 实际生效的混合端口
    pub mixed_port: u16,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub error: Option<String>,
    pub started: Option<Instant>,
    pub started_ts: i64,
    pub up_total: u64,
    pub down_total: u64,
    pub up_speed: u64,
    pub down_speed: u64,
    pub last_sample: Option<(Instant, u64, u64)>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            child: None,
            stop_requested: false,
            restarts: 0,
            ctl_port: 0,
            mixed_port: 0,
            pid: None,
            version: None,
            error: None,
            started: None,
            started_ts: 0,
            up_total: 0,
            down_total: 0,
            up_speed: 0,
            down_speed: 0,
            last_sample: None,
        }
    }
}

/// 单个 otter 二级内核实例(一条 otter:// 链接 = 一个本地 SOCKS 端口)
///
/// 桌面端是 `otter-client` 子进程(`child = Some`);Android 走官方 JNI 库,进程内运行(`child = None`)。
pub struct OtterInstance {
    pub name: String,
    pub link: String,
    pub port: u16,
    /// 桌面端子进程 pid;Android JNI 实例为 0
    pub pid: u32,
    pub child: Option<std::process::Child>,
    pub started: Instant,
}

/// otter 二级内核(官方 otter-client.exe 子进程,可以多个)
pub struct OtterRuntime {
    pub instances: Vec<OtterInstance>,
    /// 本次启动使用的链接(供 UI 回显)
    pub links: Vec<String>,
    pub error: Option<String>,
}

impl Default for OtterRuntime {
    fn default() -> Self {
        Self { instances: Vec::new(), links: Vec::new(), error: None }
    }
}

pub struct AppState {
    pub dir: PathBuf,
    pub work: PathBuf,
    pub settings: Mutex<Settings>,
    pub logs: Mutex<VecDeque<LogLine>>,
    pub runtime: Mutex<Runtime>,
    pub profiles: Mutex<Vec<Profile>>,
    pub otter: Mutex<OtterRuntime>,
}

static DIR_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 移动端在 setup 里用 Tauri 的 app_data_dir 覆盖(Android: /data/data/<pkg>/files)
pub fn set_app_dir(p: PathBuf) {
    let _ = DIR_OVERRIDE.set(p);
}

/// 各平台的默认数据目录(桌面端保持历史位置 %APPDATA%\OTTO,老用户数据不丢)
fn default_app_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OTTO_DATA_DIR") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("OTTO");
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        return home.join("Library").join("Application Support").join("com.famintt.otto");
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("OTTO");
    }
    #[allow(unreachable_code)]
    PathBuf::from(".")
}

pub fn app_dir() -> PathBuf {
    if let Some(p) = DIR_OVERRIDE.get() {
        return p.clone();
    }
    default_app_dir()
}

impl AppState {
    pub fn new() -> Self {
        let dir = app_dir();
        let work = dir.join("work");
        let _ = std::fs::create_dir_all(&work);
        let settings: Settings = std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let profiles: Vec<Profile> = std::fs::read_to_string(dir.join("profiles.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let state = Self {
            dir,
            work,
            settings: Mutex::new(settings),
            logs: Mutex::new(VecDeque::with_capacity(2048)),
            runtime: Mutex::new(Runtime::default()),
            profiles: Mutex::new(profiles),
            otter: Mutex::new(OtterRuntime::default()),
        };
        if state.settings.lock().unwrap().ctl_secret.is_empty() {
            let secret: String = (0..16)
                .map(|_| {
                    let alphabet = b"abcdefghijkmnpqrstuvwxyz23456789";
                    let i = (rand::random::<u8>() as usize) % alphabet.len();
                    alphabet[i] as char
                })
                .collect();
            state.settings.lock().unwrap().ctl_secret = secret;
            state.save_settings();
        }
        state
    }

    pub fn save_settings(&self) {
        let s = self.settings.lock().unwrap().clone();
        if let Ok(txt) = serde_json::to_string_pretty(&s) {
            let _ = std::fs::write(self.dir.join("settings.json"), txt);
        }
    }

    pub fn save_profiles(&self) {
        let p = self.profiles.lock().unwrap().clone();
        if let Ok(txt) = serde_json::to_string_pretty(&p) {
            let _ = std::fs::write(self.dir.join("profiles.json"), txt);
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// 当前生效配置的节点链接
    pub fn active_node_uris(&self) -> Vec<String> {
        let active = self.settings().active_profile;
        let list = self.profiles.lock().unwrap();
        list.iter().find(|p| p.id == active).map(|p| p.nodes.clone()).unwrap_or_default()
    }

    /// 当前应该运行的 otter 链接:只认当前配置里夹带的 otter 节点
    pub fn active_otter_links(&self) -> Vec<String> {
        self.active_profile().map(|p| p.otter_links).unwrap_or_default()
    }

    pub fn active_profile(&self) -> Option<Profile> {
        let active = self.settings().active_profile;
        self.profiles.lock().unwrap().iter().find(|p| p.id == active).cloned()
    }

    /// 当前配置若是 Clash 格式,取出其 proxies 条目
    pub fn active_clash_proxies(&self) -> Vec<serde_yaml::Value> {
        self.active_profile()
            .and_then(|p| p.clash_yaml)
            .map(|body| crate::proxy::clash_proxies(&body))
            .unwrap_or_default()
    }

    /// 解析后的节点列表(已去重命名)
    pub fn active_nodes(&self) -> Vec<crate::proxy::Node> {
        let mut nodes: Vec<crate::proxy::Node> = self
            .active_node_uris()
            .iter()
            .filter_map(|u| crate::proxy::parse_uri(u).ok())
            .collect();
        crate::proxy::dedupe(&mut nodes);
        nodes
    }

    pub fn push_log(&self, level: &str, msg: impl Into<String>) {
        let line = LogLine {
            ts: chrono::Utc::now().timestamp(),
            level: level.to_string(),
            msg: msg.into(),
        };
        let mut logs = self.logs.lock().unwrap();
        if logs.len() >= 2000 {
            logs.pop_front();
        }
        logs.push_back(line);
    }
}
