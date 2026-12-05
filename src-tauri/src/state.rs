use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{atomic::AtomicU64, Mutex};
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
    /// Immutable controller token for the active process, independent of settings edits.
    pub ctl_secret: String,
    pub generation: u64,
    pub vpn_active: bool,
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
            ctl_secret: String::new(),
            generation: 0,
            vpn_active: false,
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
    /// Otter 上游服务器主机名或 IP(用于桌面 TUN 旁路,防止回环)
    pub server_host: Option<String>,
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
    /// Lock order: mutation -> lifecycle -> individual data mutexes. Never across await.
    pub mutation: Mutex<()>,
    pub lifecycle: Mutex<()>,
    pub generation: AtomicU64,
    pub settings: Mutex<Settings>,
    pub logs: Mutex<VecDeque<LogLine>>,
    pub runtime: Mutex<Runtime>,
    pub profiles: Mutex<Vec<Profile>>,
    pub otter: Mutex<OtterRuntime>,
}

#[allow(unused_imports)]
pub use crate::storage::{app_dir, set_app_dir};

impl AppState {
    pub fn new() -> Result<Self, String> {
        let dir = app_dir();
        let work = dir.join("work");
        std::fs::create_dir_all(&work).map_err(|e| format!("创建工作目录失败: {e}"))?;
        let mut document = crate::storage::load(&dir)?;
        if document.settings.ctl_secret.is_empty() {
            let alphabet = b"abcdefghijkmnpqrstuvwxyz23456789";
            document.settings.ctl_secret = (0..32).map(|_| {
                alphabet[(rand::random::<u8>() as usize) % alphabet.len()] as char
            }).collect();
        }
        crate::storage::validate_settings(&document.settings)?;
        // Migration commits one bundle; neither legacy source file is removed or overwritten.
        crate::storage::atomic_write_json(&dir.join(crate::storage::DOCUMENT_NAME), &document)?;
        Ok(Self {
            dir, work, mutation: Mutex::new(()), lifecycle: Mutex::new(()),
            generation: AtomicU64::new(0),
            settings: Mutex::new(document.settings),
            logs: Mutex::new(VecDeque::with_capacity(2048)),
            runtime: Mutex::new(Runtime::default()),
            profiles: Mutex::new(document.profiles),
            otter: Mutex::new(OtterRuntime::default()),
        })
    }

    /// Caller holds mutation. Persist both collections before publishing either in memory.
    pub fn persist_document(&self, settings: &Settings, profiles: &[Profile]) -> Result<(), String> {
        let document = crate::storage::Document {
            schema_version: crate::storage::SCHEMA_VERSION,
            settings: settings.clone(), profiles: profiles.to_vec(),
        };
        crate::storage::atomic_write_json(&self.dir.join(crate::storage::DOCUMENT_NAME), &document)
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
