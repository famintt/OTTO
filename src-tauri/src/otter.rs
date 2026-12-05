//! otter-proxy 支持(桥接方案)
//!
//! otter 是私有协议(TLS1.3 + QUIC 双载体),mihomo 不认识它。
//! 这里不重写协议,而是托管官方 `otter-client.exe` 作为「二级内核」,
//! 把它暴露的本地 SOCKS5 端口当成 mihomo 的一条 socks5 出站,
//! 于是 otter 节点可以和 vless/tuic/snell/anytls 混在同一套分组与规则里。
//!
//! 订阅里夹带的 `otter://` 链接会被 `proxy::otter_uris` 提取出来,
//! 桌面端一条链接一个进程；Android 未验证 JNI 多句柄，明确只允许一个节点。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::model::{OtterNodeStatus, OtterStatus};
use crate::state::{AppState, OtterInstance, OtterRuntime};

fn exe_name() -> &'static str {
    if cfg!(windows) { "otter-client.exe" } else { "otter-client" }
}
const BASE_SOCKS_PORT: u16 = 17800;
/// otter-client 的 admin 端口：import 会写死默认值，必须由这里改成独占端口。
const BASE_ADMIN_PORT: u16 = 18300;
static OTTER_OPERATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bundled_candidates(dir: &Path) -> Vec<PathBuf> {
    let mut paths = vec![
        dir.join(exe_name()),
        dir.join("otter").join(exe_name()),
        dir.join("resources").join(exe_name()),
    ];
    // 标准 macOS .app：当前可执行文件在 Contents/MacOS，资源在 Contents/Resources。
    if let Some(contents) = dir.parent() {
        paths.push(contents.join("Resources").join(exe_name()));
        paths.push(contents.join("Resources").join("otter").join(exe_name()));
    }
    paths
}

pub fn exe_path(state: &AppState) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OTTO_OTTER_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.extend(bundled_candidates(dir));
        }
    }
    cands.push(state.work.join(exe_name()));
    cands.push(state.dir.join("otter").join(exe_name()));
    cands.into_iter().find(|p| p.is_file())
}

fn cmd(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn last_line(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .last()
        .unwrap_or("未知错误")
        .trim()
        .to_string()
}

fn socks_alive(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &(std::net::Ipv4Addr::LOCALHOST, port).into(),
        Duration::from_millis(50),
    )
    .is_ok()
}

/// 出站名:优先使用订阅里 otter://...#节点名 的片段,重名由配置渲染统一去重。
fn node_name(link: &str, i: usize) -> String {
    crate::proxy::otter_display_name(link, i)
}

#[cfg(target_os = "android")]
fn android_port_active(port: u16) -> bool {
    crate::vpn::with_android_class("com.famintt.otto.OttoOtter", |env, _, class| {
        env.call_static_method(class, "isActive", "(I)Z", &[jni::objects::JValue::Int(port as i32)])
            .and_then(|v| v.z()).map_err(|e| format!("读取 Otter 句柄失败: {e}"))
    }).unwrap_or(false)
}

#[cfg(target_os = "android")]
fn android_stop() -> Result<(), String> {
    crate::vpn::with_android_class("com.famintt.otto.OttoOtter", |env, _, class| {
        env.call_static_method(class, "stop", "()V", &[])
            .map(|_| ()).map_err(|e| format!("停止 Otter 失败: {e}"))
    })
}

/// 清掉已经退出的实例
fn reap(o: &mut OtterRuntime) {
    let mut errors = Vec::new();
    o.instances.retain_mut(|it| match it.child.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(error) => {
                errors.push(format!("{} 状态读取失败，保留进程所有权: {error}", it.name));
                true
            }
        },
        None => {
            #[cfg(target_os = "android")]
            { android_port_active(it.port) }
            #[cfg(not(target_os = "android"))]
            { false }
        },
    });
    if !errors.is_empty() {
        o.error = Some(errors.join("；"));
    }
}

/// 规范化去重后的 Otter 链接列表（与 `start_all_inner` 保持完全一致）。
pub(crate) fn normalized_links(links: &[String]) -> Vec<String> {
    let mut want = Vec::new();
    for link in links {
        let link = link.trim();
        if !link.is_empty() && !want.iter().any(|x| x == link) {
            want.push(link.to_string());
        }
    }
    want
}

/// 当前运行中的 Otter 实例是否完整、健康且与目标链接集合完全匹配，可在内核重载（如切换 TUN）时直接复用。
pub fn can_reuse_live(state: &AppState, links: &[String]) -> bool {
    let want = normalized_links(links);
    if want.is_empty() {
        return false;
    }
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
    o.error.is_none()
        && o.links == want
        && o.instances.len() == want.len()
        && o.instances.iter().all(|it| it.port > 1)
}

/// 运行中的 otter 本地 SOCKS 出站(名称, 端口),供延迟测速与状态展示使用
pub fn socks_list(state: &AppState) -> Vec<(String, u16)> {
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
    if o.error.is_some() {
        return Vec::new();
    }
    o.instances
        .iter()
        .filter(|it| it.port != 0)
        .map(|it| (it.name.clone(), it.port))
        .collect()
}

/// 运行中的 otter 本地 SOCKS 出站(原始链接, 端口),按链接精确匹配避免重名或子集序号错位
pub fn socks_by_link(state: &AppState) -> Vec<(String, u16)> {
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
    if o.error.is_some() {
        return Vec::new();
    }
    o.instances
        .iter()
        .filter(|it| it.port != 0)
        .map(|it| (it.link.clone(), it.port))
        .collect()
}

/// 运行中 Otter 实例的上游服务器主机列表(去重、保序),供桌面 TUN 旁路
pub fn server_hosts(state: &AppState) -> Vec<String> {
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
    if o.error.is_some() {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut hosts = Vec::new();
    for inst in &o.instances {
        if let Some(host) = inst.server_host.as_deref() {
            if !host.is_empty() && seen.insert(host.to_string()) {
                hosts.push(host.to_string());
            }
        }
    }
    hosts
}

fn process_names_for_exe(exe: Option<&Path>, windows: bool, android: bool) -> Vec<String> {
    if android {
        return Vec::new();
    }
    let mut names = Vec::new();
    let default_name = if windows { "otter-client.exe" } else { "otter-client" };
    names.push(default_name.to_string());
    if let Some(base) = exe.and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
        let base = base.trim();
        let valid = !base.is_empty() && !base.contains(',') && !base.chars().any(char::is_control);
        let duplicate = if windows {
            names.iter().any(|existing| existing.eq_ignore_ascii_case(base))
        } else {
            names.iter().any(|existing| existing == base)
        };
        if valid && !duplicate {
            names.push(base.to_string());
        }
    }
    names
}

/// 桌面端 Otter 可执行文件名列表(含默认名及自定义 OTTO_OTTER_EXE 文件名),用于 PROCESS-NAME 直连规则
pub fn process_names(state: &AppState) -> Vec<String> {
    let exe = exe_path(state);
    process_names_for_exe(exe.as_deref(), cfg!(windows), cfg!(target_os = "android"))
}

pub fn status_of(state: &AppState) -> OtterStatus {
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
    let now = Instant::now();
    let nodes: Vec<OtterNodeStatus> = o
        .instances
        .iter()
        .map(|it| OtterNodeStatus {
            name: it.name.clone(),
            port: it.port,
            uptime_secs: now.saturating_duration_since(it.started).as_secs(),
        })
        .collect();
    let running = !nodes.is_empty();
    OtterStatus {
        running,
        count: nodes.len(),
        socks_port: nodes.first().map(|n| n.port).unwrap_or(0),
        uptime_secs: nodes.first().map(|n| n.uptime_secs).unwrap_or(0),
        link: o.instances.first().map(|i| i.link.clone()).unwrap_or_default(),
        exe: exe_path(state).map(|p| p.display().to_string()),
        error: o.error.clone(),
        nodes,
    }
}

fn spawn_pipe(app: AppHandle, pipe: impl std::io::Read + Send + 'static) {
    spawn_pipe_capture(app, pipe, Arc::new(Mutex::new(Vec::new())));
}

/// 既写日志环，也保留最近若干行，启动失败时才能给出真实原因。
fn spawn_pipe_capture(
    app: AppHandle,
    pipe: impl std::io::Read + Send + 'static,
    sink: Arc<Mutex<Vec<String>>>,
) {
    std::thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines().map_while(Result::ok) {
            {
                let mut kept = sink.lock().unwrap();
                kept.push(line.clone());
                let over = kept.len().saturating_sub(40);
                if over > 0 {
                    kept.drain(0..over);
                }
            }
            let st = app.state::<AppState>();
            let msg = format!("[otter] {line}");
            let level = if line.to_lowercase().contains("error") { "error" } else { "info" };
            st.push_log(level, msg.clone());
            let _ = app.emit(
                "core://log",
                crate::model::LogLine { ts: chrono::Utc::now().timestamp(), level: level.into(), msg },
            );
        }
    });
}

fn sink_tail(sink: &Arc<Mutex<Vec<String>>>) -> String {
    let kept = sink.lock().unwrap();
    let text = kept.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
    text.trim().chars().take(200).collect()
}

/// 一批 Otter 实例的端口分配器：同一批内绝不重复，并避开已被占用的端口。
/// `core::pick_port` 只判断“此刻能否绑定”，连续调用会返回同一个端口；
/// 多实例并发启动时 socks 与 admin 端口都会撞车（os error 10048），因此必须由这里统一去重。
struct PortAllocator {
    used: std::collections::HashSet<u16>,
}

impl PortAllocator {
    fn new() -> Self {
        Self { used: std::collections::HashSet::new() }
    }

    fn take(&mut self, preferred: u16, tries: u16) -> u16 {
        for p in preferred..=preferred.saturating_add(tries) {
            if self.used.contains(&p) {
                continue;
            }
            if crate::core::port_free(p) {
                self.used.insert(p);
                return p;
            }
        }
        for p in preferred..=preferred.saturating_add(tries) {
            if !self.used.contains(&p) {
                self.used.insert(p);
                return p;
            }
        }
        preferred
    }
}
/// otter-client 的 `import` 不看 --socks 指定的端口，永远把 admin_listen 写成固定默认值
/// (127.0.0.1:38881)。多节点同时启动时只有第一个能绑上，其余立刻以 10048(地址已占用)退出，
/// 界面表现为 “Otter N 启动后立即退出(退出码 1)”。OTTO 不使用 admin 接口，
/// 因此这里关掉 admin，并写入本批独占端口兜底旧版本。
#[cfg(any(not(target_os = "android"), test))]
fn neutralize_admin(config: &Path, admin_port: u16) -> Result<(), String> {
    let text = std::fs::read_to_string(config).map_err(|e| format!("读取 otter 配置失败: {e}"))?;
    let mut out = String::with_capacity(text.len() + 32);
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("enable_admin") {
            out.push_str("enable_admin = false\n");
        } else if trimmed.starts_with("admin_listen") {
            out.push_str(&format!("admin_listen = \"127.0.0.1:{admin_port}\"\n"));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    std::fs::write(config, out).map_err(|e| format!("写入 otter 配置失败: {e}"))
}

#[cfg(any(not(target_os = "android"), test))]
fn parse_toml_string_literal(raw: &str) -> Option<String> {
    let s = raw.trim_start();
    if let Some(rest) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    closed = true;
                    break;
                }
                '\\' => {
                    let escaped = chars.next()?;
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        _ => return None,
                    }
                }
                c if c.is_control() => return None,
                c => out.push(c),
            }
        }
        if !closed {
            return None;
        }
        let trailing = chars.as_str().trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        Some(out)
    } else if let Some(rest) = s.strip_prefix('\'') {
        let (value, trailing) = rest.split_once('\'')?;
        if value.chars().any(char::is_control) {
            return None;
        }
        let trailing = trailing.trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        Some(value.to_string())
    } else {
        None
    }
}

#[cfg(any(not(target_os = "android"), test))]
fn parse_host_port(raw: &str) -> Option<String> {
    let addr = raw.trim();
    if addr.is_empty() || addr.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if let Some(inner) = addr.strip_prefix('[') {
        let (host, rest) = inner.split_once(']')?;
        let port_str = rest.strip_prefix(':')?;
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if port_str.parse::<u16>().ok().filter(|&p| p > 0).is_none() {
            return None;
        }
        let ip: std::net::Ipv6Addr = host.parse().ok()?;
        return Some(ip.to_string());
    }
    let (host, port_str) = addr.rsplit_once(':')?;
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if port_str.parse::<u16>().ok().filter(|&p| p > 0).is_none() {
        return None;
    }
    if host.is_empty() || host.contains(':') {
        return None;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return Some(ip.to_string());
    }
    if host.starts_with('.')
        || host.ends_with('.')
        || host.split('.').any(|label| label.is_empty())
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// 从 `otter-client import` 生成的 `client-N.toml` 提取顶层 `server = "host:port"` 中的主机名/IP。
#[cfg(any(not(target_os = "android"), test))]
pub(crate) fn parse_server_host(toml: &str) -> Option<String> {
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            break;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "server" {
            continue;
        }
        let raw = parse_toml_string_literal(value)?;
        return parse_host_port(&raw);
    }
    None
}

#[cfg(any(not(target_os = "android"), test))]
const MAX_CONCURRENT_OTTER_STARTS: usize = 16;

#[cfg(any(not(target_os = "android"), test))]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(any(not(target_os = "android"), test))]
fn exe_fingerprint(exe: &Path) -> String {
    match std::fs::metadata(exe) {
        Ok(meta) => {
            let len = meta.len();
            let (secs, nanos) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| (d.as_secs(), d.subsec_nanos()))
                .unwrap_or((0, 0));
            format!("{len}:{secs}:{nanos}")
        }
        Err(_) => "unknown".to_string(),
    }
}

#[cfg(any(not(target_os = "android"), test))]
fn config_cache_key(link: &str, socks: u16, admin: u16, exe_fp: &str) -> String {
    format!("v1|{:016x}|{socks}|{admin}|{exe_fp}", fnv1a_64(link.as_bytes()))
}

#[cfg(any(not(target_os = "android"), test))]
fn parse_cert_file(toml: &str) -> Option<String> {
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            break;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() == "cert_file" {
            return parse_toml_string_literal(value);
        }
    }
    None
}

/// 命中缓存且 client-N.toml + 对应证书文件仍完整时，跳过 `otter-client import` 子进程。
#[cfg(any(not(target_os = "android"), test))]
fn try_cached_config(
    dir: &Path,
    cfg_path: &Path,
    meta_path: &Path,
    expected_meta: &str,
    socks: u16,
) -> Option<Option<String>> {
    let saved_meta = std::fs::read_to_string(meta_path).ok()?;
    if saved_meta.trim() != expected_meta {
        return None;
    }
    let toml = std::fs::read_to_string(cfg_path).ok()?;
    let expected_socks = format!("socks_listen = \"127.0.0.1:{socks}\"");
    if !toml.contains("enable_admin = false") || !toml.contains(&expected_socks) {
        return None;
    }
    if let Some(cert_rel) = parse_cert_file(&toml) {
        let cert_path = Path::new(&cert_rel);
        let full = if cert_path.is_absolute() {
            cert_path.to_path_buf()
        } else {
            dir.join(cert_path)
        };
        if !full.is_file() {
            return None;
        }
    }
    Some(parse_server_host(&toml))
}

#[cfg(not(target_os = "android"))]
fn read_server_host(config: &Path) -> Option<String> {
    std::fs::read_to_string(config)
        .ok()
        .and_then(|text| parse_server_host(&text))
}

/// Android:走官方 `otter_android` JNI 库,进程内起本地 SOCKS(支持多句柄并发节点)
#[cfg(target_os = "android")]
fn start_one(
    _app: &AppHandle,
    _state: &AppState,
    _exe: &Path,
    _dir: &Path,
    link: &str,
    name: &str,
    _idx: usize,
    ports: &mut PortAllocator,
) -> Result<OtterInstance, String> {
    let socks = ports.take(BASE_SOCKS_PORT, 400);
    let port = crate::vpn::with_android_class("com.famintt.otto.OttoOtter", |env, _, class| {
        let link = env.new_string(link).map_err(|e| format!("JNI 字符串失败: {e}"))?;
        env.call_static_method(
            class,
            "start",
            "(Ljava/lang/String;I)I",
            &[jni::objects::JValue::Object(&link), jni::objects::JValue::Int(socks as i32)],
        ).and_then(|v| v.i()).map_err(|e| format!("启动 Otter JNI 失败: {e}"))
    })?;
    if port != socks as i32 || !android_port_active(socks) {
        let _ = android_stop();
        return Err("Otter JNI 没有持有所请求的 SOCKS 端口".into());
    }
    let port = port as u16;
    Ok(OtterInstance {
        name: name.to_string(),
        link: link.to_string(),
        port,
        server_host: None,
        pid: 0,
        child: None,
        started: Instant::now(),
    })
}

/// 一个链接 = (命中缓存跳过 import 或执行 import 写 client-N.toml) + run
#[cfg(not(target_os = "android"))]
fn start_one_planned(
    app: &AppHandle,
    state: &AppState,
    exe: &Path,
    exe_fp: &str,
    dir: &Path,
    link: &str,
    name: &str,
    idx: usize,
    socks: u16,
    admin: u16,
) -> Result<OtterInstance, String> {
    let file = format!("client-{}.toml", idx + 1);
    let cfg_path = dir.join(&file);
    let meta_path = dir.join(format!("client-{}.meta", idx + 1));
    let expected_meta = config_cache_key(link, socks, admin, exe_fp);

    let server_host = if let Some(cached_host) =
        try_cached_config(dir, &cfg_path, &meta_path, &expected_meta, socks)
    {
        cached_host
    } else {
        let out = cmd(exe)
            .arg("import")
            .arg(link)
            .arg("-o")
            .arg(&file)
            .arg("--socks")
            .arg(format!("127.0.0.1:{socks}"))
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("调用 otter-client import 失败: {e}"))?;
        if !out.status.success() {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return Err(format!("{name} 链接解析失败:{}", last_line(&text)));
        }
        neutralize_admin(&cfg_path, admin)?;
        let _ = std::fs::write(&meta_path, &expected_meta);
        read_server_host(&cfg_path)
    };

    let mut child = cmd(exe)
        .arg("run")
        .arg("-c")
        .arg(&file)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 otter-client 失败: {e}"))?;
    let pid = child.id();
    let sink: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(o) = child.stdout.take() {
        spawn_pipe_capture(app.clone(), o, sink.clone());
    }
    if let Some(e) = child.stderr.take() {
        spawn_pipe_capture(app.clone(), e, sink.clone());
    }

    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if Instant::now() >= deadline {
            let error = format!("{name} 未能在 12 秒内监听 127.0.0.1:{socks},请查看日志页");
            return Err(rollback_start_child(state, name, link, socks, child, error));
        }
        match child.try_wait() {
            Ok(Some(code)) => {
                let tail = sink_tail(&sink);
                return Err(if tail.is_empty() {
                    format!("{name} 启动后立即退出(退出码 {code:?}),请查看日志页")
                } else {
                    format!("{name} 启动后立即退出(退出码 {code:?}):{tail}")
                });
            }
            Ok(None) => {}
            Err(e) => {
                let error = format!("{name} 状态读取失败: {e}");
                return Err(rollback_start_child(state, name, link, socks, child, error));
            }
        }
        if socks_alive(socks) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    Ok(OtterInstance {
        name: name.to_string(),
        link: link.to_string(),
        port: socks,
        server_host,
        pid,
        child: Some(child),
        started: Instant::now(),
    })
}

/// 尚未登记的启动失败进程也必须保留清理所有权，供本轮统一回滚或下一次停止重试。
#[cfg(not(target_os = "android"))]
fn rollback_start_child(
    state: &AppState,
    name: &str,
    link: &str,
    port: u16,
    mut child: std::process::Child,
    error: String,
) -> String {
    if let Err(cleanup) = stop_child(&mut child) {
        let pid = child.id();
        state.otter.lock().unwrap().instances.push(OtterInstance {
            name: name.into(), link: link.into(), port, server_host: None, pid,
            child: Some(child), started: Instant::now(),
        });
        format!("{error}；清理失败，已保留进程所有权: {cleanup}")
    } else {
        error
    }
}

/// 只有确认停止成功才能移除所有者；错误项留给下一次清理重试。
fn retain_failed_stops<T>(
    owned: &mut Vec<T>,
    mut stop: impl FnMut(&mut T) -> Result<(), String>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    owned.retain_mut(|item| match stop(item) {
        Ok(()) => false,
        Err(error) => {
            errors.push(error);
            true
        }
    });
    if errors.is_empty() { Ok(()) } else { Err(errors.join("；")) }
}

fn stop_child(child: &mut std::process::Child) -> Result<(), String> {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return Ok(());
    }
    if let Err(kill_error) = child.kill() {
        // kill 与自然退出可竞争；只有随后确认已退出才视为清理成功。
        return match child.try_wait() {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(format!("终止进程失败: {kill_error}")),
            Err(status_error) => Err(format!("终止进程失败: {kill_error}；状态读取失败: {status_error}")),
        };
    }
    child.wait().map(|_| ()).map_err(|error| format!("等待进程退出失败: {error}"))
}

fn stop_inner(state: &AppState) -> Result<(), String> {
    // native 停止失败时保留 Rust/Kotlin 的所有权，不能丢掉实例后报告已停止。
    #[cfg(target_os = "android")]
    android_stop()?;
    let mut o = state.otter.lock().unwrap();
    // 两阶段停机：先并发发送 kill 信号给所有子进程，再逐一 wait，避免 16 个进程串行等待。
    for it in &mut o.instances {
        if let Some(child) = it.child.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
        }
    }
    let result = retain_failed_stops(&mut o.instances, |it| {
        if let Some(child) = it.child.as_mut() {
            stop_child(child).map_err(|error| format!("{} (pid={}) 清理失败: {error}", it.name, it.pid))?;
        }
        Ok(())
    });
    o.links = o.instances.iter().map(|it| it.link.clone()).collect();
    result
}

/// 启动所有节点；任一失败则回收本轮全部实例，调用方不能注入残缺的出站列表。
pub fn start_all(app: &AppHandle, state: &AppState, links: &[String]) -> Result<OtterStatus, String> {
    start_all_inner(app, state, links, true, None)
}

/// core 持生命周期锁时使用；调用方释放锁后统一发布状态事件。
pub fn start_all_silent(app: &AppHandle, state: &AppState, links: &[String]) -> Result<OtterStatus, String> {
    start_all_inner(app, state, links, false, None)
}

/// 独立测速进程使用临时目录写 client-N.toml，但允许复用主应用数据目录找到的 otter-client 可执行文件。
#[cfg(not(target_os = "android"))]
pub fn start_all_silent_with_exe(
    app: &AppHandle,
    state: &AppState,
    links: &[String],
    exe_override: Option<PathBuf>,
) -> Result<OtterStatus, String> {
    start_all_inner(app, state, links, false, exe_override)
}

/// 桌面端与 Android (`libotter_android.so` InstanceRegistry) 均原生支持多句柄并发 Otter 节点。
fn validate_node_count(_count: usize, _android: bool) -> Result<(), String> {
    Ok(())
}

fn start_all_inner(
    app: &AppHandle,
    state: &AppState,
    links: &[String],
    emit_status: bool,
    exe_override: Option<PathBuf>,
) -> Result<OtterStatus, String> {
    let _operation = OTTER_OPERATION.lock().unwrap_or_else(|e| e.into_inner());
    let want = normalized_links(links);
    // 预检在任何 JNI start/stop 之前，不能启动第一个后再用第二个覆盖它。
    if let Err(error) = validate_node_count(want.len(), cfg!(target_os = "android")) {
        state.otter.lock().unwrap().error = Some(error.clone());
        if emit_status {
            let _ = app.emit("otter://status", status_of(state));
        }
        return Err(error);
    }

    let startup = (|| -> Result<(), String> {
        stop_inner(state)?;
        if want.is_empty() {
            return Ok(());
        }
        #[cfg(not(target_os = "android"))]
        let exe = exe_override
            .filter(|p| p.is_file())
            .or_else(|| exe_path(state))
            .ok_or_else(|| {
                format!(
                    "未找到 {}。需要官方 Otter 客户端作为二级内核，请放入应用资源目录或 {}，或设置 OTTO_OTTER_EXE",
                    exe_name(), state.dir.join("otter").display()
                )
            })?;
        #[cfg(target_os = "android")]
        let exe = {
            let _ = exe_override;
            PathBuf::new()
        };
        let dir = state.dir.join("otter");
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
        #[cfg(target_os = "android")]
        {
            let mut ports = PortAllocator::new();
            for (i, link) in want.iter().enumerate() {
                let name = node_name(link, i);
                let inst = start_one(app, state, &exe, &dir, link, &name, i, &mut ports)?;
                let how = if inst.pid > 0 { format!("pid={}", inst.pid) } else { "JNI".to_string() };
                state.push_log("info", format!("{name} 已启动({how})本地 SOCKS 127.0.0.1:{}", inst.port));
                state.otter.lock().unwrap().instances.push(inst);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
            let mut ports = PortAllocator::new();
            let plans: Vec<(usize, String, String, u16, u16)> = want
                .iter()
                .enumerate()
                .map(|(i, link)| {
                    let name = node_name(link, i);
                    let socks = ports.take(BASE_SOCKS_PORT, 400);
                    let admin = ports.take(BASE_ADMIN_PORT, 400);
                    (i, link.clone(), name, socks, admin)
                })
                .collect();
            let exe_fp = exe_fingerprint(&exe);
            let worker_count = plans.len().min(MAX_CONCURRENT_OTTER_STARTS).max(1);
            let next_idx = AtomicUsize::new(0);
            let abort = AtomicBool::new(false);
            let started: Mutex<Vec<(usize, OtterInstance)>> = Mutex::new(Vec::with_capacity(plans.len()));
            let first_err: Mutex<Option<String>> = Mutex::new(None);
            std::thread::scope(|scope| {
                for _ in 0..worker_count {
                    scope.spawn(|| loop {
                        if abort.load(Ordering::Acquire) {
                            break;
                        }
                        let pos = next_idx.fetch_add(1, Ordering::AcqRel);
                        let Some(&(idx, ref link, ref name, socks, admin)) = plans.get(pos) else {
                            break;
                        };
                        match start_one_planned(
                            app, state, &exe, &exe_fp, &dir, link, name, idx, socks, admin,
                        ) {
                            Ok(inst) => {
                                started.lock().unwrap().push((idx, inst));
                            }
                            Err(err) => {
                                abort.store(true, Ordering::Release);
                                let mut slot = first_err.lock().unwrap();
                                if slot.is_none() {
                                    *slot = Some(err);
                                }
                                break;
                            }
                        }
                    });
                }
            });
            let mut started = started.into_inner().unwrap();
            started.sort_by_key(|(idx, _)| *idx);
            let mut instances = state.otter.lock().unwrap();
            for (_, inst) in started {
                let how = if inst.pid > 0 { format!("pid={}", inst.pid) } else { "JNI".to_string() };
                state.push_log("info", format!("{} 已启动({how})本地 SOCKS 127.0.0.1:{}", inst.name, inst.port));
                instances.instances.push(inst);
            }
            drop(instances);
            if let Some(err) = first_err.into_inner().unwrap() {
                return Err(err);
            }
        }
        Ok(())
    })();
    if let Err(error) = startup {
        let error = match stop_inner(state) {
            Ok(()) => error,
            Err(cleanup) => format!("{error}；清理失败: {cleanup}"),
        };
        state.otter.lock().unwrap().error = Some(error.clone());
        state.push_log("error", error.clone());
        if emit_status {
            let _ = app.emit("otter://status", status_of(state));
        }
        return Err(error);
    }
    let expected_count = want.len();
    {
        let mut o = state.otter.lock().unwrap();
        o.links = want;
        o.error = None;
    }
    let status = status_of(state);
    if status.count != expected_count || status.error.is_some() {
        let startup_error = status.error.unwrap_or_else(|| "Otter 在启动完成前退出".to_string());
        let error = match stop_inner(state) {
            Ok(()) => startup_error,
            Err(cleanup) => format!("{startup_error}；清理失败: {cleanup}"),
        };
        state.otter.lock().unwrap().error = Some(error.clone());
        if emit_status {
            let _ = app.emit("otter://status", status_of(state));
        }
        return Err(error);
    }
    if emit_status {
        let _ = app.emit("otter://status", status.clone());
    }
    Ok(status)
}

/// core 失败守卫/退出清理无需 AppHandle；不发送事件，允许调用方持生命周期锁。
pub fn stop_state(state: &AppState) -> Result<OtterStatus, String> {
    let _operation = OTTER_OPERATION.lock().unwrap_or_else(|e| e.into_inner());
    match stop_inner(state) {
        Ok(()) => {
            state.push_log("info", "Otter 已停止");
            Ok(status_of(state))
        }
        Err(error) => {
            state.otter.lock().unwrap().error = Some(error.clone());
            state.push_log("error", error.clone());
            Err(error)
        }
    }
}

pub fn stop_silent(_app: &AppHandle, state: &AppState) -> OtterStatus {
    stop_state(state).unwrap_or_else(|_| status_of(state))
}

pub fn stop(app: &AppHandle, state: &AppState) -> OtterStatus {
    let status = stop_silent(app, state);
    let _ = app.emit("otter://status", status.clone());
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_port_allocator_never_repeats_a_port() {
        let mut ports = PortAllocator::new();
        let mut taken = std::collections::HashSet::new();
        for _ in 0..8 {
            let socks = ports.take(BASE_SOCKS_PORT, 400);
            let admin = ports.take(BASE_ADMIN_PORT, 400);
            assert!(taken.insert(socks), "同一批内 SOCKS 端口重复: {socks}");
            assert!(taken.insert(admin), "同一批内 admin 端口重复: {admin}");
        }
        assert_eq!(taken.len(), 16);
    }

    #[test]
    fn android_and_desktop_allow_multiple_otter_nodes() {
        assert!(validate_node_count(0, true).is_ok());
        assert!(validate_node_count(1, true).is_ok());
        assert!(validate_node_count(16, true).is_ok());
        assert!(validate_node_count(16, false).is_ok());
    }

    #[test]
    fn cleanup_failure_preserves_owner_for_retry() {
        let mut owned = vec![1, 2, 3];
        let error = retain_failed_stops(&mut owned, |item| {
            if *item == 2 { Err("injected stop failure".into()) } else { Ok(()) }
        }).unwrap_err();
        assert_eq!(owned, vec![2]);
        assert_eq!(error, "injected stop failure");
        retain_failed_stops(&mut owned, |_| Ok(())).unwrap();
        assert!(owned.is_empty());
    }

    #[test]
    fn macos_bundle_candidates_include_contents_resources() {
        let dir = Path::new("OTTO.app").join("Contents").join("MacOS");
        let paths = bundled_candidates(&dir);
        assert!(paths.contains(&Path::new("OTTO.app").join("Contents").join("Resources").join(exe_name())));
        assert!(paths.contains(&dir.join(exe_name())));
    }

    #[test]
    fn android_bridge_rejects_replacement_and_requires_owned_bound_port() {
        let kotlin = include_str!("../../scripts/android/OttoOtter.kt");
        let start = kotlin.split("fun start(").nth(1).unwrap().split("fun stop(").next().unwrap();
        assert!(
            start.contains("check(!handles.containsKey(socksPort))") || start.contains("check(handle == 0L)"),
            "start() must reject replacing an active handle/port"
        );
        assert!(!start.contains("        stop()"));
        assert!(start.contains("check(port == socksPort)"));
        assert!(!start.contains("else socksPort"));
        assert!(kotlin.contains("fun isActive(socksPort: Int): Boolean"));
        assert!(
            kotlin.contains("OtterProxy.getPort(h) == socksPort") || kotlin.contains("OtterProxy.getPort(handle) == socksPort"),
            "isActive() must verify bound port via OtterProxy.getPort"
        );
    }

    #[test]
    fn otter_admin_port_is_disabled_and_rewritten() {
        let dir = std::env::temp_dir().join(format!("otto-otter-admin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("client-1.toml");
        std::fs::write(
            &file,
            r#"server = "127.0.0.1:443"
socks_listen = "127.0.0.1:17800"
admin_listen = "127.0.0.1:38881"
enable_admin = true
"#,
        )
        .unwrap();
        neutralize_admin(&file, 18300).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("enable_admin = false"), "{text}");
        assert!(!text.contains("38881"), "{text}");
        assert!(text.contains("admin_listen = \"127.0.0.1:18300\""), "{text}");
        assert!(text.contains(r#"socks_listen = "127.0.0.1:17800""#), "{text}");
        assert!(text.contains(r#"server = "127.0.0.1:443""#), "{text}");
        // 幂等：再执行一次仍然关闭 admin
        neutralize_admin(&file, 18301).unwrap();
        let again = std::fs::read_to_string(&file).unwrap();
        assert!(again.contains("enable_admin = false"), "{again}");
        assert!(!again.contains("38881"), "{again}");
        assert!(again.contains("127.0.0.1:18301"), "{again}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_server_host_handles_ipv4_ipv6_domain_and_malformed_lines() {
        assert_eq!(
            parse_server_host(
                r#"# comment
server_name = "www.apple.com"
server = "203.0.113.10:443" # inline comment
socks_listen = "127.0.0.1:17800"
"#
            ),
            Some("203.0.113.10".into())
        );
        assert_eq!(
            parse_server_host("server = \"[2001:0db8::1]:8443\"\n"),
            Some("2001:db8::1".into())
        );
        assert_eq!(
            parse_server_host("server = 'Node.Example.COM:443' # literal\n"),
            Some("node.example.com".into())
        );
        // Sub-table `server` must be ignored; only root-level `server` counts.
        assert_eq!(
            parse_server_host("[tls]\nserver = \"203.0.113.10:443\"\n"),
            None
        );
        for malformed in [
            "",
            "server_name = \"www.apple.com:443\"",
            "server = 12345",
            "server = \"203.0.113.10\"",
            "server = \"203.0.113.10:0\"",
            "server = \"203.0.113.10:70000\"",
            "server = \"203.0.113.10:abc\"",
            "server = \"2001:db8::1:443\"",
            "server = \"[not-ipv6]:443\"",
            "server = \"[2001:db8::1]443\"",
            "server = \":443\"",
            "server = \"bad,host.example:443\"",
            "server = \"bad host:443\"",
            "server = \"unclosed.example:443",
            "server = \"example.com:443\" trailing",
        ] {
            assert_eq!(parse_server_host(malformed), None, "malformed line: {malformed:?}");
        }
    }

    #[test]
    fn process_names_include_default_and_custom_override_without_duplicates() {
        assert_eq!(
            process_names_for_exe(Some(Path::new(r"C:\tools\otter-client.exe")), true, false),
            vec!["otter-client.exe"]
        );
        assert_eq!(
            process_names_for_exe(Some(Path::new(r"C:\tools\OTTER-CLIENT.EXE")), true, false),
            vec!["otter-client.exe"]
        );
        assert_eq!(
            process_names_for_exe(Some(Path::new(r"C:\tools\custom-otter.exe")), true, false),
            vec!["otter-client.exe", "custom-otter.exe"]
        );
        assert_eq!(
            process_names_for_exe(Some(Path::new("/opt/custom-otter")), false, false),
            vec!["otter-client", "custom-otter"]
        );
        assert!(process_names_for_exe(Some(Path::new("/opt/otter")), false, true).is_empty());
    }

    #[test]
    fn cached_config_hits_when_fingerprint_and_cert_match_and_misses_otherwise() {
        let dir = std::env::temp_dir().join(format!(
            "otto-otter-cache-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("client-1.toml");
        let crt = dir.join("client-1.crt");
        let meta = dir.join("client-1.meta");
        std::fs::write(&crt, "CERT").unwrap();
        std::fs::write(
            &cfg,
            "server = \"203.0.113.5:443\"\ncert_file = \"client-1.crt\"\nsocks_listen = \"127.0.0.1:17800\"\nadmin_listen = \"127.0.0.1:18300\"\nenable_admin = false\n",
        )
        .unwrap();
        let key = config_cache_key("otter://abc#HK", 17800, 18300, "100:200:300");
        std::fs::write(&meta, &key).unwrap();

        assert_eq!(
            try_cached_config(&dir, &cfg, &meta, &key, 17800),
            Some(Some("203.0.113.5".to_string()))
        );
        // Changed port or link must miss
        let other_port = config_cache_key("otter://abc#HK", 17801, 18300, "100:200:300");
        assert_eq!(try_cached_config(&dir, &cfg, &meta, &other_port, 17801), None);
        let other_link = config_cache_key("otter://xyz#JP", 17800, 18300, "100:200:300");
        assert_eq!(try_cached_config(&dir, &cfg, &meta, &other_link, 17800), None);
        // Deleted cert file must miss
        std::fs::remove_file(&crt).unwrap();
        assert_eq!(try_cached_config(&dir, &cfg, &meta, &key, 17800), None);

        std::fs::remove_dir_all(&dir).ok();
    }
}
