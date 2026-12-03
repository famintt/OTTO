//! otter-proxy 支持(桥接方案)
//!
//! otter 是私有协议(TLS1.3 + QUIC 双载体),mihomo 不认识它。
//! 这里不重写协议,而是托管官方 `otter-client.exe` 作为「二级内核」,
//! 把它暴露的本地 SOCKS5 端口当成 mihomo 的一条 socks5 出站,
//! 于是 otter 节点可以和 vless/tuic/snell/anytls 混在同一套分组与规则里。
//!
//! 订阅里夹带的 `otter://` 链接会被 `proxy::otter_uris` 提取出来,
//! 一条链接一个实例(一个进程 + 一个 SOCKS 端口),因此这里支持多实例。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::model::{OtterNodeStatus, OtterStatus};
use crate::state::{AppState, OtterInstance, OtterRuntime};

fn exe_name() -> &'static str {
    if cfg!(windows) { "otter-client.exe" } else { "otter-client" }
}
const BASE_SOCKS_PORT: u16 = 17800;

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
            cands.push(dir.join(exe_name()));
            cands.push(dir.join("otter").join(exe_name()));
            cands.push(dir.join("resources").join(exe_name()));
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

/// 出站名:mihomo 里显示的名字,重名会冲突,所以带序号
fn node_name(i: usize) -> String {
    if i == 0 {
        "Otter".to_string()
    } else {
        format!("Otter {}", i + 1)
    }
}

/// 清掉已经退出的实例
fn reap(o: &mut OtterRuntime) {
    o.instances.retain_mut(|it| match it.child.as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        // JNI 实例没有子进程,端口还在监听就算活着
        None => socks_alive(it.port),
    });
}

/// 运行中的 otter 本地 SOCKS 出站(名称, 端口),供 mihomo 配置注入
pub fn socks_list(state: &AppState) -> Vec<(String, u16)> {
    let mut o = state.otter.lock().unwrap();
    reap(&mut o);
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
    std::thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines().map_while(Result::ok) {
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

/// Android:走官方 `otter_android` JNI 库,进程内起本地 SOCKS(没有可执行文件)
#[cfg(target_os = "android")]
fn start_one(
    _app: &AppHandle,
    _exe: &Path,
    _dir: &Path,
    link: &str,
    name: &str,
    _idx: usize,
) -> Result<OtterInstance, String> {
    let socks = crate::core::pick_port(BASE_SOCKS_PORT, 400);
    let port = crate::otter_android::start(link, socks)?;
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
    exe: &Path,
    dir: &Path,
    link: &str,
    name: &str,
    idx: usize,
) -> Result<OtterInstance, String> {
    let socks = crate::core::pick_port(BASE_SOCKS_PORT, 400);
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
    if let Some(o) = child.stdout.take() {
        spawn_pipe(app.clone(), o);
    }
    if let Some(e) = child.stderr.take() {
        spawn_pipe(app.clone(), e);
    }

    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} 未能在 12 秒内监听 127.0.0.1:{socks},请查看日志页"));
        }
        match child.try_wait() {
            Ok(Some(code)) => {
                return Err(format!("{name} 启动后立即退出(退出码 {code:?}),请查看日志页"));
            }
            Ok(None) => {}
            Err(e) => return Err(format!("{name} 状态读取失败: {e}")),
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

fn stop_inner(state: &AppState) {
    {
        let mut o = state.otter.lock().unwrap();
        let instances = std::mem::take(&mut o.instances);
        for mut it in instances {
            if let Some(mut child) = it.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        o.links.clear();
    }
    // JNI 实例在本进程内,单独收尾(不持锁,避免阻塞其它命令)
    #[cfg(target_os = "android")]
    crate::otter_android::stop();
}

/// 启动(或重启)所有 otter 节点;部分失败时返回成功的那部分
pub fn start_all(app: &AppHandle, state: &AppState, links: &[String]) -> Result<OtterStatus, String> {
    let mut want: Vec<String> = Vec::new();
    for l in links {
        let l = l.trim();
        if !l.is_empty() && !want.iter().any(|x| x == l) {
            want.push(l.to_string());
        }
    }

    stop_inner(state);
    if want.is_empty() {
        {
            let mut o = state.otter.lock().unwrap();
            o.error = None;
        }
        let st = status_of(state);
        let _ = app.emit("otter://status", st.clone());
        return Ok(st);
    }

    // 桌面端需要一个 otter-client 可执行文件;Android 走 JNI 库,不需要
    #[cfg(not(target_os = "android"))]
    let exe = exe_path(state).ok_or_else(|| {
        format!(
            "未找到 {}。OTTO 不重写 otter 协议,需要官方 otter 客户端作为二级内核:\n\
             把它放到 {}\n(或与 OTTO 同目录、或设置环境变量 OTTO_OTTER_EXE 指向它)",
            exe_name(),
            state.dir.join("otter").display()
        )
    })?;
    #[cfg(target_os = "android")]
    let exe = std::path::PathBuf::new();
    let dir = state.dir.join("otter");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let mut errors: Vec<String> = Vec::new();
    for (i, link) in want.iter().enumerate() {
        let name = node_name(i);
        match start_one(app, &exe, &dir, link, &name, i) {
            Ok(inst) => {
                let how = if inst.pid > 0 {
                    format!("pid={}", inst.pid)
                } else {
                    "JNI".to_string()
                };
                state.push_log(
                    "info",
                    format!("{name} 已启动({how})本地 SOCKS 127.0.0.1:{}", inst.port),
                );
                state.otter.lock().unwrap().instances.push(inst);
            }
            Err(e) => {
                state.push_log("error", e.clone());
                errors.push(e);
            }
        }
    }

    {
        let mut o = state.otter.lock().unwrap();
        o.links = want.clone();
        o.error = if errors.is_empty() { None } else { Some(errors.join("; ")) };
    }

    let st = status_of(state);
    let _ = app.emit("otter://status", st.clone());
    if !st.running {
        return Err(errors.first().cloned().unwrap_or_else(|| "otter 启动失败".into()));
    }
    Ok(st)
}

pub fn stop(app: &AppHandle, state: &AppState) -> OtterStatus {
    stop_inner(state);
    state.push_log("info", "Otter 已停止");
    let st = status_of(state);
    let _ = app.emit("otter://status", st.clone());
    st
}
