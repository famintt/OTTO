use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub mixed_port: u16,
    pub ctl_port: u16,
    pub mode: String,
    pub sys_proxy: bool,
    pub tun: bool,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub autostart: bool,
    pub log_level: String,
    pub test_url: String,
    pub ctl_secret: String,
    /// 当前生效的订阅/节点集 id(0 = 无)
    #[serde(default)]
    pub active_profile: i64,
    /// otter 节点链接(otter://… 或 invitation.json 内容);留空表示不用 otter
    #[serde(default)]
    pub otter_link: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mixed_port: 7890,
            ctl_port: 9090,
            mode: "rule".into(),
            sys_proxy: false,
            tun: false,
            allow_lan: false,
            ipv6: false,
            autostart: false,
            log_level: "info".into(),
            test_url: "https://www.gstatic.com/generate_204".into(),
            ctl_secret: String::new(),
            active_profile: 0,
            otter_link: String::new(),
        }
    }
}

/// otter 二级内核状态(官方 otter-client.exe 桥接到本地 SOCKS5)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtterStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub socks_port: u16,
    pub uptime_secs: u64,
    pub link: String,
    pub exe: Option<String>,
    pub error: Option<String>,
}

impl Default for OtterStatus {
    fn default() -> Self {
        Self { running: false, pid: None, socks_port: 0, uptime_secs: 0, link: String::new(), exe: None, error: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub uptime_secs: u64,
    pub ctl_port: u16,
    pub error: Option<String>,
}

impl CoreStatus {
    pub fn stopped(ctl_port: u16) -> Self {
        Self { running: false, pid: None, version: None, uptime_secs: 0, ctl_port, error: None }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub up_speed: u64,
    pub down_speed: u64,
    pub up_total: u64,
    pub down_total: u64,
    pub conn_count: u64,
    pub mem_bytes: u64,
    pub started_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyNode {
    pub name: String,
    pub kind: String,
    pub group: String,
    pub delay: Option<u32>,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub url: Option<String>,
    pub node_count: u32,
    pub updated_at: i64,
    /// 该配置包含的节点链接(tuic/snell/anytls/vless/trojan ...)
    #[serde(default)]
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub ts: i64,
    pub level: String,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    pub id: String,
    pub host: String,
    pub rule: String,
    pub chain: String,
    pub up: u64,
    pub down: u64,
    pub start: i64,
}
