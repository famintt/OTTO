//! otter-proxy 支持(桥接方案)
//!
//! otter 是私有协议(TLS1.3 + QUIC 双载体),mihomo 不认识它。
//! 这里不重写协议,而是托管官方 `otter-client.exe` 作为「二级内核」,
//! 把它暴露的本地 SOCKS5 端口当成 mihomo 的一条 socks5 出站,
//! 于是 otter 节点可以和 vless/tuic/snell/anytls 混在同一套分组与规则里。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::model::OtterStatus;
use crate::state::AppState;

const EXE_NAME: &str = "otter-client.exe";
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
            cands.push(dir.join(EXE_NAME));
            cands.push(dir.join("otter").join(EXE_NAME));
            cands.push(dir.join("resources").join(EXE_NAME));
        }
    }
    cands.push(state.work.join(EXE_NAME));
    cands.push(state.dir.join("otter").join(EXE_NAME));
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

/// 正在运行的 otter 本地 SOCKS 端口(供 mihomo 配置注入)
pub fn socks_of(state: &AppState) -> Option<u16> {
    let mut o = state.otter.lock().ok()?;
    let port = o.socks_port;
    if let Some(ch) = o.child.as_mut() {
        if matches!(ch.try_wait(), Ok(None)) && port != 0 {
            return Some(port);
        }
    }
    None
}

pub fn status_of(state: &AppState) -> OtterStatus {
    let running = socks_of(state).is_some();
    let o = state.otter.lock().unwrap();
    OtterStatus {
        running,
        pid: if running { o.pid } else { None },
        socks_port: o.socks_port,
        uptime_secs: if running { o.started.map(|i| i.elapsed().as_secs()).unwrap_or(0) } else { 0 },
        link: o.link.clone(),
        exe: exe_path(state).map(|p| p.display().to_string()),
        error: o.error.clone(),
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

/// 启动二级内核:import(写 client.toml,指定本地 SOCKS 端口) + run
pub fn start(app: &AppHandle, state: &AppState, link: &str) -> Result<OtterStatus, String> {
    let link = link.trim();
    if link.is_empty() {
        return Err("请先填入 otter 节点链接(otter://… 或 invitation.json 的内容)".into());
    }
    if socks_of(state).is_some() {
        return Ok(status_of(state));
    }
    let exe = exe_path(state).ok_or_else(|| {
        format!(
            "未找到 {EXE_NAME}。OTTO 不重写 otter 协议,需要官方 otter 客户端作为二级内核:\n\
             把它放到 {}\n(或与 OTTO.exe 同目录、或设置环境变量 OTTO_OTTER_EXE 指向它)",
            state.dir.join("otter").display()
        )
    })?;
    let dir = state.dir.join("otter");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let socks = crate::core::pick_port(BASE_SOCKS_PORT, 200);

    let out = cmd(&exe)
        .arg("import")
        .arg(link)
        .arg("-o")
        .arg("client.toml")
        .arg("--socks")
        .arg(format!("127.0.0.1:{socks}"))
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("调用 otter-client import 失败: {e}"))?;
    if !out.status.success() {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let msg = format!("otter 链接解析失败:{}", last_line(&text));
        state.push_log("error", msg.clone());
        return Err(msg);
    }

    let mut child = cmd(&exe)
        .arg("run")
        .arg("-c")
        .arg("client.toml")
        .current_dir(&dir)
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
    let mut ready = false;
    while Instant::now() < deadline {
        if let Ok(Some(code)) = child.try_wait() {
            let msg = format!("otter-client 启动后立即退出(退出码 {code:?}),请查看日志页");
            state.push_log("error", msg.clone());
            return Err(msg);
        }
        if socks_alive(socks) {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !ready {
        let _ = child.kill();
        let msg = format!("otter-client 未能在 12 秒内监听 127.0.0.1:{socks},请查看日志页");
        state.push_log("error", msg.clone());
        return Err(msg);
    }

    {
        let mut o = state.otter.lock().unwrap();
        o.child = Some(child);
        o.pid = Some(pid);
        o.socks_port = socks;
        o.error = None;
        o.started = Some(Instant::now());
        o.link = link.to_string();
    }
    state.push_log("info", format!("Otter 已启动 pid={pid} 本地 SOCKS 127.0.0.1:{socks}"));
    let _ = app.emit("otter://status", status_of(state));
    Ok(status_of(state))
}

pub fn stop(app: &AppHandle, state: &AppState) -> OtterStatus {
    {
        let mut o = state.otter.lock().unwrap();
        if let Some(mut ch) = o.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        o.pid = None;
        o.started = None;
        o.socks_port = 0;
    }
    state.push_log("info", "Otter 已停止");
    let _ = app.emit("otter://status", status_of(state));
    status_of(state)
}
