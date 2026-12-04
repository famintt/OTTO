use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use tauri::{AppHandle, Emitter, Manager};

use crate::model::{Connection, CoreStatus, ProxyNode, Snapshot};
use crate::state::AppState;

/// mihomo 可执行文件名(macOS/Linux 无 .exe 后缀)
fn core_name() -> &'static str {
    if cfg!(windows) { "mihomo.exe" } else { "mihomo" }
}

/// Android:应用的原生库目录(`/data/app/.../lib/<abi>`)。
///
/// Android 10+ 禁止执行应用私有目录里的文件,原生库目录是少数仍可 exec 的位置(Termux 同款做法),
/// 所以内核被打进 APK 的 jniLibs 里,落地后才可执行。
#[cfg(target_os = "android")]
fn android_lib_dir() -> Option<std::path::PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        if let Some(idx) = line.find('/') {
            let path = &line[idx..];
            if path.ends_with("/libotto_lib.so") {
                return std::path::Path::new(path).parent().map(|p| p.to_path_buf());
            }
        }
    }
    None
}

pub fn core_path(state: &AppState) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(core_name()));
            candidates.push(dir.join("core").join(core_name()));
            candidates.push(dir.join("resources").join(core_name()));
            // macOS .app:可执行在 Contents/MacOS,而 bundle.resources 落在 Contents/Resources
            candidates.push(dir.join("..").join("Resources").join(core_name()));
        }
    }
    #[cfg(target_os = "android")]
    if let Some(dir) = android_lib_dir() {
        // 打包成 libmihomo.so 放进 jniLibs,系统只会把这个目录里的文件解到可执行位置
        candidates.insert(0, dir.join("libmihomo.so"));
    }
    candidates.push(state.work.join(core_name()));
    candidates.into_iter().find(|p| p.is_file())
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// 首选端口被占用时向后顺延
pub fn pick_port(preferred: u16, tries: u16) -> u16 {
    if port_free(preferred) {
        return preferred;
    }
    for p in preferred.saturating_add(1)..=preferred.saturating_add(tries) {
        if port_free(p) {
            return p;
        }
    }
    preferred
}

/// 用内核自带的 -t 选项预校验配置,失败时不启动,直接返回可读错误
fn validate_config(exe: &std::path::Path, dir: &std::path::Path, cfg: &std::path::Path) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.arg("-t").arg("-d").arg(dir).arg("-f").arg(cfg);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("配置校验无法执行: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let detail = text
        .lines()
        .filter(|l| l.contains("level=fatal") || l.contains("level=error") || l.contains("rror"))
        .last()
        .or_else(|| text.lines().last())
        .unwrap_or("未知错误")
        .trim()
        .to_string();
    Err(format!("内核配置校验失败:{detail}"))
}

/// 启动内核;返回最新状态
pub fn start(app: &AppHandle, state: &AppState) -> Result<CoreStatus, String> {
    start_inner(app, state, true)
}

/// reset_restarts=false 时保留看门狗的自动重启计数
pub fn start_inner(app: &AppHandle, state: &AppState, reset_restarts: bool) -> Result<CoreStatus, String> {
    let already = {
        let rt = state.runtime.lock().unwrap();
        rt.child.is_some()
    };
    if already {
        return Ok(status_of(state));
    }
    let exe = core_path(state).ok_or_else(|| {
        format!(
            "未找到内核 {}。请把 mihomo 放到 {} 或安装目录下(设置 → 内核 → 下载内核)。",
            core_name(),
            state.work.display()
        )
    })?;

    // 端口被占用时自动顺延(多实例 / 残留进程)
    let mut eff = state.settings();
    let mixed = pick_port(eff.mixed_port, 100);
    let ctl = pick_port(eff.ctl_port, 100);
    if mixed != eff.mixed_port {
        state.push_log("warning", format!("混合端口 {} 被占用,改用 {mixed}", eff.mixed_port));
        eff.mixed_port = mixed;
    }
    if ctl != eff.ctl_port {
        state.push_log("warning", format!("控制端口 {} 被占用,改用 {ctl}", eff.ctl_port));
        eff.ctl_port = ctl;
    }
    let nodes = state.active_nodes();
    let clash = state.active_clash_proxies();
    let cfg = state.work.join("config.yaml");
    let otter = crate::otter::socks_list(state);

    // Android:虚拟网卡只能由 VpnService 建,建好把 fd 交给子进程(mihomo 的 tun.file-descriptor)
    #[cfg(target_os = "android")]
    let tun_fd: Option<i32> = if eff.tun {
        match crate::vpn::request_fd() {
            Ok(fd) => {
                state.push_log("info", format!("VPN 接口已建立(fd {fd})"));
                Some(fd)
            }
            Err(e) => {
                state.push_log("error", e.clone());
                let mut rt = state.runtime.lock().unwrap();
                rt.error = Some(e.clone());
                return Err(e);
            }
        }
    } else {
        None
    };
    #[cfg(not(target_os = "android"))]
    let tun_fd: Option<i32> = None;

    std::fs::write(
        &cfg,
        crate::proxy::build_config_full(&eff, &nodes, &clash, &otter, tun_fd),
    )
    .map_err(|e| format!("写入配置失败: {e}"))?;
    if let Err(e) = validate_config(&exe, &state.work, &cfg) {
        state.push_log("error", e.clone());
        let mut rt = state.runtime.lock().unwrap();
        rt.error = Some(e.clone());
        return Err(e);
    }

    let mut cmd = Command::new(&exe);
    cmd.arg("-d").arg(&state.work).arg("-f").arg(&cfg);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动内核失败: {e}"))?;
    let pid = child.id();

    // 启动后立刻退出通常意味着端口冲突/权限不足/配置不受支持,直接把错误反馈给前端
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(80));
        if let Ok(Some(code)) = child.try_wait() {
            let msg = format!("内核启动后立即退出(退出码 {code:?}),请查看日志页的 mihomo 输出");
            state.push_log("error", msg.clone());
            let mut rt = state.runtime.lock().unwrap();
            rt.error = Some(msg.clone());
            return Err(msg);
        }
    }

    if let Some(out) = child.stdout.take() {
        spawn_pipe(app.clone(), out);
    }
    if let Some(err) = child.stderr.take() {
        spawn_pipe(app.clone(), err);
    }

    {
        let mut rt = state.runtime.lock().unwrap();
        rt.child = Some(child);
        rt.pid = Some(pid);
        rt.ctl_port = ctl;
        rt.mixed_port = mixed;
        rt.stop_requested = false;
        if reset_restarts {
            rt.restarts = 0;
        }
        rt.error = None;
        rt.started = Some(std::time::Instant::now());
        rt.started_ts = chrono::Utc::now().timestamp();
        rt.version = None;
    }
    app.state::<AppState>()
        .push_log("info", format!("内核已启动 pid={pid} 代理端口={mixed} 控制端口={ctl} 节点={}", nodes.len()));
    let _ = app.emit("core://status", status_of(state));
    Ok(status_of(state))
}

fn spawn_pipe<R: std::io::Read + Send + 'static>(app: AppHandle, pipe: R) {
    std::thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines().map_while(Result::ok) {
            let st = app.state::<AppState>();
            let level = if line.contains("level=error") {
                "error"
            } else if line.contains("level=warning") {
                "warning"
            } else {
                "info"
            };
            st.push_log(level, line.clone());
            let _ = app.emit("core://log", crate::model::LogLine {
                ts: chrono::Utc::now().timestamp(),
                level: level.to_string(),
                msg: line,
            });
        }
    });
}

pub fn stop(state: &AppState) -> CoreStatus {
    {
        let mut rt = state.runtime.lock().unwrap();
        rt.stop_requested = true;
        if let Some(mut child) = rt.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        rt.pid = None;
        rt.started = None;
        rt.up_speed = 0;
        rt.down_speed = 0;
        rt.version = None;
    }
    // Android:内核停了就关掉 VPN 接口,避免残留一个空转的 tun
    crate::vpn::stop();
    status_of(state)
}

pub fn status_of(state: &AppState) -> CoreStatus {
    let rt = state.runtime.lock().unwrap();
    let s = state.settings();
    let running = rt.child.is_some();
    CoreStatus {
        running,
        pid: rt.pid,
        version: rt.version.clone(),
        uptime_secs: rt.started.map(|i| i.elapsed().as_secs()).unwrap_or(0),
        ctl_port: if running && rt.ctl_port != 0 { rt.ctl_port } else { s.ctl_port },
        error: rt.error.clone(),
    }
}

/// 看门狗:内核意外退出时按指数退避自动重启
pub fn spawn_watchdog(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let st = app.state::<AppState>();
        let exited = {
            let mut rt = st.runtime.lock().unwrap();
            match rt.child.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(Some(status)) => Some((status.code().unwrap_or(-1), rt.stop_requested)),
                    _ => None,
                },
                None => None,
            }
        };
        let Some((code, stop_requested)) = exited else { continue };

        {
            let mut rt = st.runtime.lock().unwrap();
            rt.child = None;
            rt.pid = None;
            rt.started = None;
        }
        st.push_log("warning", format!("内核进程退出 code={code}"));
        let _ = app.emit("core://status", status_of(&st));
        if stop_requested {
            continue;
        }
        // 稳定运行超过 20 秒后清零计数,避免偶发退出累积到上限
        let (mut attempts, uptime) = {
            let rt = st.runtime.lock().unwrap();
            (rt.restarts, rt.started.map(|i| i.elapsed().as_secs()).unwrap_or(0))
        };
        if uptime >= 20 {
            attempts = 0;
            st.runtime.lock().unwrap().restarts = 0;
        }
        if attempts >= 5 {
            {
                let mut rt = st.runtime.lock().unwrap();
                rt.error = Some(format!("内核连续退出 {attempts} 次,已停止自动重启"));
            }
            st.push_log("error", "内核连续退出 5 次,已停止自动重启");
            let _ = app.emit("core://status", status_of(&st));
            continue;
        }
        let delay = 1u64 << attempts.min(4);
        st.push_log("info", format!("{delay} 秒后自动重启内核(第 {} 次)", attempts + 1));
        st.runtime.lock().unwrap().restarts = attempts + 1;
        std::thread::sleep(std::time::Duration::from_secs(delay));
        if let Err(e) = start_inner(&app, &st, false) {
            st.push_log("error", format!("自动重启失败: {e}"));
            let _ = app.emit("core://status", status_of(&st));
        }
    });
}

async fn ctl(state: &AppState, path: &str) -> Result<serde_json::Value, String> {
    let s = state.settings();
    let port = {
        let rt = state.runtime.lock().unwrap();
        if rt.child.is_none() {
            return Err("内核未运行".into());
        }
        if rt.ctl_port != 0 { rt.ctl_port } else { s.ctl_port }
    };
    let url = format!("http://127.0.0.1:{}{}", port, path);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.get(url);
    if !s.ctl_secret.is_empty() {
        req = req.bearer_auth(&s.ctl_secret);
    }
    let resp = req.send().await.map_err(|e| format!("连接内核失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("内核返回 {}", resp.status()));
    }
    resp.json::<serde_json::Value>().await.map_err(|e| e.to_string())
}

pub async fn fetch_version(state: &AppState) -> Option<String> {
    let v = ctl(state, "/version").await.ok()?;
    let ver = v.get("version")?.as_str()?.to_string();
    if let Ok(mut rt) = state.runtime.lock() {
        rt.version = Some(ver.clone());
    }
    Some(ver)
}

pub async fn proxies(state: &AppState) -> Result<Vec<ProxyNode>, String> {
    let v = ctl(state, "/proxies").await?;
    let obj = v.get("proxies").and_then(|p| p.as_object()).ok_or("响应缺少 proxies")?;
    let mut out = Vec::new();
    for (name, node) in obj {
        if name == "GLOBAL" {
            continue;
        }
        let ty = node.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty == "Selector" || ty == "URLTest" || ty == "Fallback" || ty == "LoadBalance" || ty == "Relay" {
            let now = node.get("now").and_then(|n| n.as_str()).unwrap_or("");
            if let Some(all) = node.get("all").and_then(|a| a.as_array()) {
                for member in all {
                    let Some(mn) = member.as_str() else { continue };
                    let kind = obj
                        .get(mn)
                        .and_then(|m| m.get("type"))
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .to_string();
                    let delay = obj
                        .get(mn)
                        .and_then(|m| m.get("history"))
                        .and_then(|h| h.as_array())
                        .and_then(|h| h.last())
                        .and_then(|l| l.get("delay"))
                        .and_then(|d| d.as_u64())
                        .map(|d| d as u32)
                        .filter(|d| *d > 0);
                    out.push(ProxyNode {
                        name: mn.to_string(),
                        kind,
                        group: name.clone(),
                        delay,
                        selected: mn == now,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// 单节点延迟测试(mihomo /proxies/{name}/delay)
pub async fn delay_test(state: &AppState, name: &str) -> Option<u32> {
    let s = state.settings();
    let port = {
        let rt = state.runtime.lock().unwrap();
        if rt.child.is_none() {
            return None;
        }
        if rt.ctl_port != 0 {
            rt.ctl_port
        } else {
            s.ctl_port
        }
    };
    let url = format!(
        "http://127.0.0.1:{port}/proxies/{}/delay?timeout=5000&url={}",
        urlencode(name),
        urlencode(&s.test_url)
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .ok()?;
    let mut req = client.get(url);
    if !s.ctl_secret.is_empty() {
        req = req.bearer_auth(&s.ctl_secret);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: serde_json::Value = resp.json().await.ok()?;
    v.get("delay").and_then(|d| d.as_u64()).map(|d| d as u32)
}

pub async fn select_proxy(state: &AppState, group: &str, name: &str) -> Result<(), String> {
    let s = state.settings();
    let url = format!("http://127.0.0.1:{}/proxies/{}", s.ctl_port, urlencode(group));
    let client = reqwest::Client::new();
    let mut req = client.put(url).json(&serde_json::json!({ "name": name }));
    if !s.ctl_secret.is_empty() {
        req = req.bearer_auth(&s.ctl_secret);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if resp.status().is_success() { Ok(()) } else { Err(format!("切换失败 {}", resp.status())) }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub async fn connections(state: &AppState) -> Result<Vec<Connection>, String> {
    let v = ctl(state, "/connections").await?;
    let arr = v.get("connections").and_then(|c| c.as_array()).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .map(|c| {
            let meta = c.get("metadata");
            let host = meta
                .and_then(|m| m.get("host"))
                .and_then(|h| h.as_str())
                .filter(|h| !h.is_empty())
                .or_else(|| meta.and_then(|m| m.get("destinationIP")).and_then(|i| i.as_str()))
                .unwrap_or("?")
                .to_string();
            let chains = c.get("chains").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            let chain = chains
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            Connection {
                id: c.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                host,
                rule: c.get("rule").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                chain,
                up: c.get("upload").and_then(|x| x.as_u64()).unwrap_or(0),
                down: c.get("download").and_then(|x| x.as_u64()).unwrap_or(0),
                start: c
                    .get("start")
                    .and_then(|x| x.as_str())
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.timestamp())
                    .unwrap_or(0),
            }
        })
        .collect())
}

pub async fn rules(state: &AppState) -> Result<Vec<String>, String> {
    let v = ctl(state, "/rules").await?;
    let arr = v.get("rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .map(|r| {
            let ty = r.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let payload = r.get("payload").and_then(|x| x.as_str()).unwrap_or("");
            let proxy = r.get("proxy").and_then(|x| x.as_str()).unwrap_or("");
            format!("{ty},{payload},{proxy}")
        })
        .collect())
}

pub async fn snapshot(state: &AppState) -> Snapshot {
    let mut snap = Snapshot { started_at: { state.runtime.lock().unwrap().started_ts }, ..Default::default() };
    if let Ok(list) = connections(state).await {
        let up: u64 = list.iter().map(|c| c.up).sum();
        let down: u64 = list.iter().map(|c| c.down).sum();
        snap.conn_count = list.len() as u64;
        snap.up_total = up;
        snap.down_total = down;
        let mut rt = state.runtime.lock().unwrap();
        let now = std::time::Instant::now();
        if let Some((t0, up0, down0)) = rt.last_sample {
            let dt = now.duration_since(t0).as_secs_f64().max(0.001);
            rt.up_speed = ((up.saturating_sub(up0)) as f64 / dt) as u64;
            rt.down_speed = ((down.saturating_sub(down0)) as f64 / dt) as u64;
        }
        rt.last_sample = Some((now, up, down));
        snap.up_speed = rt.up_speed;
        snap.down_speed = rt.down_speed;
    }
    snap.mem_bytes = core_mem_bytes(state);
    snap
}

#[cfg(windows)]
fn core_mem_bytes(state: &AppState) -> u64 {
    let pid = state.runtime.lock().unwrap().pid;
    let Some(pid) = pid else { return 0 };
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output();
    let Ok(out) = out else { return 0 };
    let text = String::from_utf8_lossy(&out.stdout);
    // 形如 "mihomo.exe","12345","Console","1","26,272 K"
    for field in text.split(',') {
        let f = field.trim().trim_matches('"').replace(" K", "").replace([' ', ','], "");
        if let Ok(kb) = f.parse::<u64>() {
            if kb > 200 {
                return kb * 1024;
            }
        }
    }
    0
}

#[cfg(not(windows))]
fn core_mem_bytes(_state: &AppState) -> u64 {
    0
}
