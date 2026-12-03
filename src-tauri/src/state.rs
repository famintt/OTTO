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

/// 单个 otter 二级内核实例(一条 otter:// 链接 = 一个进程 = 一个本地 SOCKS 端口)
pub struct OtterInstance {
    pub name: String,
    pub link: String,
    pub port: u16,
    pub pid: u32,
    pub child: std::process::Child,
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

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("OTTO")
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

    /// 当前应该运行的 otter 链接:订阅里夹带的优先(订阅是配置的唯一来源),
    /// 当前配置没有 otter 节点时才用设置页手填的链接。
    pub fn active_otter_links(&self) -> Vec<String> {
        if let Some(p) = self.active_profile() {
            if !p.otter_links.is_empty() {
                return p.otter_links;
            }
        }
        let manual = self.settings().otter_link.trim().to_string();
        if manual.is_empty() {
            Vec::new()
        } else {
            vec![manual]
        }
    }

    pub fn active_profile(&self) -> Option<Profile> {
        let active = self.settings().active_profile;
        self.profiles.lock().unwrap().iter().find(|p| p.id == active).cloned()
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
