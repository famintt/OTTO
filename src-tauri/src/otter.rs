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
        Duration::from_millis(200),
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

/// 运行中的 otter 本地 SOCKS 出站(名称, 端口),供 mihomo 配置注入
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

/// Android:走官方 `otter_android` JNI 库,进程内起本地 SOCKS(没有可执行文件)
#[cfg(target_os = "android")]
fn start_one(
    _app: &AppHandle,
    _state: &AppState,
    _exe: &Path,
    _dir: &Path,
    link: &str,
    name: &str,
    _idx: usize,
    _ports: &mut PortAllocator,
) -> Result<OtterInstance, String> {
    let socks = crate::core::pick_port(BASE_SOCKS_PORT, 400);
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
        pid: 0,
        child: None,
        started: Instant::now(),
    })
}

/// 一个链接 = import(写 client-N.toml,指定本地 SOCKS 端口) + run
#[cfg(not(target_os = "android"))]
fn start_one(
    app: &AppHandle,
    state: &AppState,
    exe: &Path,
    dir: &Path,
    link: &str,
    name: &str,
    idx: usize,
    ports: &mut PortAllocator,
) -> Result<OtterInstance, String> {
    let socks = ports.take(BASE_SOCKS_PORT, 400);
    let admin = ports.take(BASE_ADMIN_PORT, 400);
    let file = format!("client-{}.toml", idx + 1);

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
    neutralize_admin(&dir.join(&file), admin)?;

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
        std::thread::sleep(Duration::from_millis(250));
    }

    Ok(OtterInstance {
        name: name.to_string(),
        link: link.to_string(),
        port: socks,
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
            name: name.into(), link: link.into(), port, pid,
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
    start_all_inner(app, state, links, true)
}

/// core 持生命周期锁时使用；调用方释放锁后统一发布状态事件。
pub fn start_all_silent(app: &AppHandle, state: &AppState, links: &[String]) -> Result<OtterStatus, String> {
    start_all_inner(app, state, links, false)
}

fn validate_node_count(count: usize, android: bool) -> Result<(), String> {
    if android && count > 1 {
        return Err("Android 当前仅支持一个 Otter 节点；JNI 多句柄尚未完成双出口验证，请只选择一个节点".into());
    }
    Ok(())
}

fn start_all_inner(
    app: &AppHandle,
    state: &AppState,
    links: &[String],
    emit_status: bool,
) -> Result<OtterStatus, String> {
    let _operation = OTTER_OPERATION.lock().unwrap_or_else(|e| e.into_inner());
    let mut want: Vec<String> = Vec::new();
    for link in links {
        let link = link.trim();
        if !link.is_empty() && !want.iter().any(|x| x == link) {
            want.push(link.to_string());
        }
    }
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
        let exe = exe_path(state).ok_or_else(|| {
            format!(
                "未找到 {}。需要官方 Otter 客户端作为二级内核，请放入应用资源目录或 {}，或设置 OTTO_OTTER_EXE",
                exe_name(), state.dir.join("otter").display()
            )
        })?;
        #[cfg(target_os = "android")]
        let exe = PathBuf::new();
        let dir = state.dir.join("otter");
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
        let mut ports = PortAllocator::new();
        for (i, link) in want.iter().enumerate() {
            let name = node_name(link, i);
            let inst = start_one(app, state, &exe, &dir, link, &name, i, &mut ports)?;
            let how = if inst.pid > 0 { format!("pid={}", inst.pid) } else { "JNI".to_string() };
            state.push_log("info", format!("{name} 已启动({how})本地 SOCKS 127.0.0.1:{}", inst.port));
            state.otter.lock().unwrap().instances.push(inst);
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
    fn android_rejects_multiple_nodes_before_start_but_desktop_keeps_support() {
        assert!(validate_node_count(0, true).is_ok());
        assert!(validate_node_count(1, true).is_ok());
        assert!(validate_node_count(2, true).unwrap_err().contains("仅支持一个"));
        assert!(validate_node_count(2, false).is_ok());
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
        assert!(start.contains("check(handle == 0L)"));
        assert!(!start.contains("        stop()"));
        assert!(start.contains("check(port == socksPort)"));
        assert!(!start.contains("else socksPort"));
        assert!(kotlin.contains("fun isActive(socksPort: Int): Boolean"));
        assert!(kotlin.contains("OtterProxy.getPort(handle) == socksPort"));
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
}
