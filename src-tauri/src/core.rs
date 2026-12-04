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

pub(crate) fn port_free(port: u16) -> bool {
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

struct ValidationChild<'a> { state: &'a AppState, child: std::process::Child }

impl Drop for ValidationChild<'_> {
    fn drop(&mut self) {
        if let Err(error) = terminate_child(&mut self.child) {
            self.state.push_log("error", format!("回收配置校验进程失败: {error}"));
        }
    }
}

fn capture_validation<R: std::io::Read + Send + 'static>(mut pipe: R, sender: std::sync::mpsc::Sender<Vec<u8>>) {
    std::thread::spawn(move || {
        let mut captured = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let retained = count.min((64 * 1024usize).saturating_sub(captured.len()));
                    captured.extend_from_slice(&buffer[..retained]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = sender.send(captured);
    });
}

/// Validation is cancellable even while the caller owns the lifecycle mutex.
fn validate_config(state: &AppState, exe: &std::path::Path, dir: &std::path::Path, cfg: &std::path::Path, generation: u64) -> Result<(), String> {
    ensure_generation(state, generation)?;
    let mut cmd = Command::new(exe);
    cmd.arg("-t").arg("-d").arg(dir).arg("-f").arg(cfg);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let began = std::time::Instant::now();
    let child = cmd.spawn().map_err(|e| format!("配置校验无法执行: {e}"))?;
    let mut guard = ValidationChild { state, child };
    let (sender, receiver) = std::sync::mpsc::channel();
    if let Some(pipe) = guard.child.stdout.take() { capture_validation(pipe, sender.clone()); }
    if let Some(pipe) = guard.child.stderr.take() { capture_validation(pipe, sender.clone()); }
    drop(sender);
    let status = loop {
        match crate::lifecycle::validation_check(&state.generation, generation, began.elapsed()) {
            crate::lifecycle::ValidationCheck::Cancelled => return Err(cancelled_error()),
            crate::lifecycle::ValidationCheck::TimedOut => return Err("内核配置校验超时(15 秒)".into()),
            crate::lifecycle::ValidationCheck::Continue => {}
        }
        if let Some(status) = guard.child.try_wait().map_err(|e| format!("检查配置校验进程失败: {e}"))? { break status; }
        std::thread::sleep(crate::lifecycle::VALIDATION_POLL_INTERVAL);
    };
    ensure_generation(state, generation)?;
    if status.success() { return Ok(()); }
    let mut text = String::new();
    let mut captured = 0;
    // Never wait indefinitely for an inherited stdout/stderr handle after exit.
    for _ in 0..5 {
        ensure_generation(state, generation)?;
        match receiver.recv_timeout(crate::lifecycle::VALIDATION_POLL_INTERVAL) {
            Ok(bytes) => {
                text.push_str(&String::from_utf8_lossy(&bytes));
                captured += 1;
                if captured == 2 { break; }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let detail = text.lines()
        .filter(|line| line.contains("level=fatal") || line.contains("level=error") || line.contains("rror"))
        .last().or_else(|| text.lines().last()).unwrap_or("未知错误").trim();
    Err(format!("内核配置校验失败:{detail}"))
}

/// Candidate inputs are captured before stopping the old process. No OS state is acquired here.
pub struct PreparedConfig {
    expected_generation: u64,
    settings: crate::model::Settings,
    nodes: Vec<crate::proxy::Node>,
    clash: Vec<serde_yaml::Value>,
    otter_links: Vec<String>,
}

impl PreparedConfig {
    /// Capture before restart_prepared consumes the candidate; rollback must still own this token.
    pub fn restart_generation(&self) -> u64 { self.expected_generation.wrapping_add(1).max(1) }
}

pub fn prepared_result_generation(prepared: &PreparedConfig) -> u64 { prepared.restart_generation() }

fn candidate(state: &AppState, settings: &crate::model::Settings) -> Result<PreparedConfig, String> {
    let profiles = state.profiles.lock().unwrap().clone();
    candidate_from_profiles(state, settings, &profiles)
}

/// Read-only Windows privilege preflight, also used before persisting a stopped TUN setting.
pub fn preflight_tun(enabled: bool) -> Result<(), String> { crate::tun::preflight(enabled) }

fn candidate_from_profiles(state: &AppState, settings: &crate::model::Settings, profiles: &[crate::model::Profile]) -> Result<PreparedConfig, String> {
    preflight_tun(settings.tun)?;
    let expected_generation = state.generation.load(std::sync::atomic::Ordering::SeqCst);
    let profile = profiles.iter().find(|profile| profile.id == settings.active_profile).cloned();
    if settings.active_profile != 0 && profile.is_none() {
        return Err("选中的配置不存在".into());
    }
    let (nodes, clash, otter_links) = match profile {
        Some(profile) => crate::proxy::profile_inputs(&profile)?,
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    Ok(PreparedConfig { expected_generation, settings: settings.clone(), nodes, clash, otter_links })
}

/// Validate a candidate without changing settings, stopping the running core, or requesting VPN.
/// The returned snapshot can be passed to restart_prepared after the caller's persistence step.
pub fn prepare_settings(state: &AppState, settings: &crate::model::Settings) -> Result<PreparedConfig, String> {
    let expected_generation = state.generation.load(std::sync::atomic::Ordering::SeqCst);
    let profiles = state.profiles.lock().unwrap().clone();
    prepare_configuration_for_generation(state, settings, &profiles, expected_generation)
}

/// Profiles and settings stay private to the transaction until its final commit.
pub fn prepare_configuration(state: &AppState, settings: &crate::model::Settings, profiles: &[crate::model::Profile]) -> Result<PreparedConfig, String> {
    let generation = state.generation.load(std::sync::atomic::Ordering::SeqCst);
    prepare_configuration_for_generation(state, settings, profiles, generation)
}

fn prepare_configuration_for_generation(state: &AppState, settings: &crate::model::Settings, profiles: &[crate::model::Profile], generation: u64) -> Result<PreparedConfig, String> {
    ensure_generation(state, generation)?;
    let mut prepared = candidate_from_profiles(state, settings, profiles)?;
    prepared.expected_generation = generation;
    let otter = crate::proxy::preview_otter(&prepared.otter_links);
    let body = crate::proxy::build_config_checked(settings, &prepared.nodes, &prepared.clash, &otter, None)?;
    let exe = require_core(state)?;
    let cfg = state.work.join(format!("config-check-{:016x}.yaml", rand::random::<u64>()));
    std::fs::write(&cfg, body).map_err(|e| format!("写入候选配置失败: {e}"))?;
    let result = validate_config(state, &exe, &state.work, &cfg, generation);
    if let Err(e) = std::fs::remove_file(&cfg) {
        state.push_log("warning", format!("删除候选配置失败: {e}"));
    }
    result?;
    Ok(prepared)
}

pub(crate) fn require_core(state: &AppState) -> Result<std::path::PathBuf, String> {
    core_path(state).ok_or_else(|| format!(
        "未找到内核 {}。请把 mihomo 放到 {} 或安装目录下(设置 → 内核 → 下载内核)。",
        core_name(), state.work.display()
    ))
}

pub const OPERATION_CANCELLED_PREFIX: &str = "OTTO_CORE_CANCELLED:";

pub fn is_cancelled_error(error: &str) -> bool { error.starts_with(OPERATION_CANCELLED_PREFIX) }

fn cancelled_error() -> String { format!("{OPERATION_CANCELLED_PREFIX} 内核操作已被后续启停请求取消") }

fn ensure_generation(state: &AppState, generation: u64) -> Result<(), String> {
    if crate::lifecycle::is_current(&state.generation, generation) { Ok(()) }
    else { Err(cancelled_error()) }
}

/// Serialize proxy changes with core shutdown; a transaction may supply its original token.
pub fn set_system_proxy(state: &AppState, on: bool, expected_generation: Option<u64>) -> Result<(), String> {
    let generation = expected_generation.unwrap_or_else(|| state.generation.load(std::sync::atomic::Ordering::SeqCst));
    let _lifecycle = state.lifecycle.lock().unwrap();
    // Validate the supplied token without changing the running process generation.
    state.generation.compare_exchange(generation, generation, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst)
        .map_err(|_| cancelled_error())?;
    if !on {
        let result = crate::sysproxy::disable();
        ensure_generation(state, generation)?;
        return result;
    }
    let port = {
        let mut rt = state.runtime.lock().unwrap();
        let running = match rt.child.as_mut().map(|child| child.try_wait()) {
            Some(Ok(None)) => true,
            Some(Err(error)) => return Err(format!("检查内核状态失败: {error}")),
            _ => false,
        };
        crate::lifecycle::proxy_target_port(&state.generation, generation, rt.generation, running, rt.stop_requested, rt.mixed_port)
            .ok_or_else(|| "仅内核运行且代理端口有效时可启用系统代理".to_string())?
    };
    ensure_generation(state, generation)?;
    let applied = crate::sysproxy::enable(port);
    let current = ensure_generation(state, generation);
    if applied.is_err() || current.is_err() {
        let cleanup = crate::sysproxy::disable();
        let error = current.err().or_else(|| applied.err()).unwrap();
        return Err(match cleanup { Ok(()) => error, Err(cleanup) => format!("{error}; 恢复系统代理失败: {cleanup}") });
    }
    Ok(())
}

fn publish_result(app: &AppHandle, state: &AppState, generation: u64, result: Result<(), String>) -> Result<CoreStatus, String> {
    if let Err(error) = &result {
        let _lifecycle = state.lifecycle.lock().unwrap();
        if crate::lifecycle::is_current(&state.generation, generation) && !is_cancelled_error(error) {
            state.runtime.lock().unwrap().error = Some(error.clone());
            state.push_log("error", error.clone());
        }
    }
    // Both runtime and lifecycle guards have been released before emitting.
    let status = status_of(state);
    let _ = app.emit("core://status", status.clone());
    let _ = app.emit("otter://status", crate::otter::status_of(state));
    result.map(|()| status)
}

/// Call before waiting for the settings mutation mutex, including from tray commands.
pub fn begin_start_intent(state: &AppState) -> u64 { crate::lifecycle::next_generation(&state.generation) }

pub fn start(app: &AppHandle, state: &AppState) -> Result<CoreStatus, String> {
    start_with_intent(app, state, begin_start_intent(state))
}

/// Execute the token reserved by the caller; never create a fresh intent after queueing.
pub fn start_with_intent(app: &AppHandle, state: &AppState, generation: u64) -> Result<CoreStatus, String> {
    let result = {
        let _lifecycle = state.lifecycle.lock().unwrap();
        (|| {
            ensure_generation(state, generation)?;
            let active_vpn = crate::vpn::is_active();
            let cleanup = {
                let mut rt = state.runtime.lock().unwrap();
                let reusable = match rt.child.as_mut().map(|child| child.try_wait()) {
                    Some(Ok(None)) => !rt.stop_requested && (!rt.vpn_active || active_vpn),
                    Some(Err(e)) => return Err(format!("检查内核状态失败: {e}")),
                    _ => false,
                };
                if reusable {
                    rt.generation = generation;
                    rt.restarts = 0;
                    rt.error = None;
                    return Ok(());
                }
                rt.child.is_some() || rt.vpn_active
            };
            if cleanup || crate::sysproxy::is_owned() {
                stop_locked(state, generation)?;
                ensure_generation(state, generation)?;
            }
            let prepared = candidate(state, &state.settings())?;
            start_prepared_locked(app, state, generation, prepared, true)
        })()
    };
    publish_result(app, state, generation, result)
}

pub fn restart(app: &AppHandle, state: &AppState) -> Result<CoreStatus, String> {
    restart_with_intent(app, state, begin_start_intent(state))
}

pub fn restart_with_intent(app: &AppHandle, state: &AppState, generation: u64) -> Result<CoreStatus, String> {
    let prepared = (|| {
        ensure_generation(state, generation)?;
        let settings = state.settings();
        let profiles = state.profiles.lock().unwrap().clone();
        prepare_configuration_for_generation(state, &settings, &profiles, generation)
    })();
    match prepared {
        Ok(prepared) => restart_prepared_with_intent(app, state, prepared, generation),
        Err(error) => {
            {
                let _lifecycle = state.lifecycle.lock().unwrap();
                if crate::lifecycle::is_current(&state.generation, generation) {
                    let mut rt = state.runtime.lock().unwrap();
                    if !rt.stop_requested && matches!(rt.child.as_mut().map(|child| child.try_wait()), Some(Ok(None))) {
                        rt.generation = generation;
                    }
                }
            }
            publish_result(app, state, generation, Err(error))
        }
    }
}

/// Does not mutate the in-memory or persisted Settings; the caller owns commit/rollback.
pub fn restart_with_settings(app: &AppHandle, state: &AppState, settings: &crate::model::Settings) -> Result<CoreStatus, String> {
    restart_prepared(app, state, prepare_settings(state, settings)?)
}

/// Restore a failed transaction only if no later start/stop has superseded it.
pub fn restart_with_settings_if_current(app: &AppHandle, state: &AppState, settings: &crate::model::Settings, generation: u64) -> Result<CoreStatus, String> {
    ensure_generation(state, generation)?;
    let profiles = state.profiles.lock().unwrap().clone();
    let prepared = prepare_configuration_for_generation(state, settings, &profiles, generation)?;
    restart_prepared(app, state, prepared)
}

pub fn rollback_with_settings(app: &AppHandle, state: &AppState, settings: &crate::model::Settings, expected_generation: u64) -> Result<CoreStatus, String> {
    restart_with_settings_if_current(app, state, settings, expected_generation)
}

pub fn restart_prepared(app: &AppHandle, state: &AppState, prepared: PreparedConfig) -> Result<CoreStatus, String> {
    let generation = crate::lifecycle::claim_restart(&state.generation, prepared.expected_generation)
        .ok_or_else(cancelled_error)?;
    restart_prepared_with_intent(app, state, prepared, generation)
}

fn restart_prepared_with_intent(app: &AppHandle, state: &AppState, prepared: PreparedConfig, generation: u64) -> Result<CoreStatus, String> {
    // Recheck a prepared candidate before releasing the running core and its routes.
    preflight_tun(prepared.settings.tun)?;
    let result = {
        let _lifecycle = state.lifecycle.lock().unwrap();
        (|| {
            ensure_generation(state, generation)?;
            stop_locked(state, generation)?;
            ensure_generation(state, generation)?;
            start_prepared_locked(app, state, generation, prepared, true)
        })()
    };
    publish_result(app, state, generation, result)
}

struct StartupGuard<'a> {
    state: &'a AppState,
    child: Option<std::process::Child>,
    vpn_requested: bool,
    proxy_touched: bool,
    otter_touched: bool,
    committed: bool,
}

impl Drop for StartupGuard<'_> {
    fn drop(&mut self) {
        if self.committed { return; }
        if let Some(mut child) = self.child.take() {
            if let Err(e) = terminate_child(&mut child) {
                self.state.push_log("error", format!("启动回滚未能停止内核: {e}"));
                let mut rt = self.state.runtime.lock().unwrap();
                rt.pid = Some(child.id());
                rt.child = Some(child);
                rt.stop_requested = true;
            }
        }
        if self.vpn_requested { crate::vpn::stop(); }
        if self.proxy_touched {
            if let Err(e) = crate::sysproxy::disable() {
                self.state.push_log("error", format!("启动回滚未能恢复系统代理: {e}"));
            }
        }
        if self.otter_touched {
            if let Err(error) = crate::otter::stop_state(self.state) {
                self.state.runtime.lock().unwrap().stop_requested = true;
                self.state.push_log("error", format!("启动回滚未能停止 Otter: {error}"));
            }
        }
    }
}

fn start_prepared_locked(app: &AppHandle, state: &AppState, generation: u64, prepared: PreparedConfig, reset_restarts: bool) -> Result<(), String> {
    ensure_generation(state, generation)?;
    let mut resources = StartupGuard { state, child: None, vpn_requested: false, proxy_touched: false, otter_touched: false, committed: false };
    let exe = require_core(state)?;
    let PreparedConfig { settings: mut eff, nodes, clash, otter_links, .. } = prepared;
    preflight_tun(eff.tun)?;
    let verify_tun = cfg!(windows) && eff.tun;
    let requested_log_level = eff.log_level.clone();
    eff.log_level = crate::tun::startup_log_level(&requested_log_level, verify_tun).to_string();
    // Android 的 JNI 桥只持有一个全局 Otter 句柄,只启用当前选中的那个节点;
    // 其余节点仍留在配置里但指向一个没有监听者的端口,名称与分组因此保持稳定。
    let wanted_links = if cfg!(target_os = "android") && otter_links.len() > 1 {
        let selected = eff.proxy_selections.get(&eff.active_profile).cloned();
        let index = selected
            .as_deref()
            .and_then(|name| {
                otter_links
                    .iter()
                    .enumerate()
                    .position(|(i, link)| crate::proxy::otter_display_name(link, i) == name)
            })
            .unwrap_or(0);
        let name = crate::proxy::otter_display_name(&otter_links[index], index);
        state.push_log(
            "info",
            format!("Android 只启用一个 Otter 节点:{name}(其余 {} 个节点需在其他端使用)", otter_links.len() - 1),
        );
        vec![otter_links[index].clone()]
    } else {
        otter_links.clone()
    };
    if !otter_links.is_empty() {
        resources.otter_touched = true;
        let current = crate::otter::status_of(state);
        let same_links = state.otter.lock().unwrap().links == wanted_links;
        if !same_links || !current.running || current.count != wanted_links.len() || current.error.is_some() {
            let ready = crate::otter::start_all_silent(app, state, &wanted_links)?;
            if ready.error.is_some() || ready.count != wanted_links.len() {
                return Err(ready.error.unwrap_or_else(|| "Otter 节点未全部就绪".into()));
            }
        }
    }
    ensure_generation(state, generation)?;
    let otter: Vec<(String, u16)> = if otter_links.is_empty() {
        Vec::new()
    } else {
        let started = crate::otter::socks_list(state);
        otter_links
            .iter()
            .enumerate()
            .map(|(index, link)| {
                let name = crate::proxy::otter_display_name(link, index);
                let port = started.iter().find(|(n, _)| *n == name).map(|(_, p)| *p).unwrap_or(1);
                (name, port)
            })
            .collect()
    };
    if !otter_links.is_empty() {
        let live = otter.iter().filter(|(_, port)| *port > 1).count();
        let required = if cfg!(target_os = "android") { 1 } else { otter_links.len() };
        if live < required { return Err("Otter 节点未全部就绪".into()); }
    }
    let mixed = pick_port(eff.mixed_port, 100);
    let mut ctl = pick_port(eff.ctl_port, 100);
    if ctl == mixed { ctl = pick_port(ctl.saturating_add(1), 100); }
    if mixed == 0 || ctl == 0 || mixed == ctl || !port_free(mixed) || !port_free(ctl) {
        return Err("未找到可用的代理/控制端口".into());
    }
    if mixed != eff.mixed_port {
        state.push_log("warning", format!("混合端口 {} 被占用,改用 {mixed}", eff.mixed_port));
    }
    if ctl != eff.ctl_port {
        state.push_log("warning", format!("控制端口 {} 被占用,改用 {ctl}", eff.ctl_port));
    }
    eff.mixed_port = mixed;
    eff.ctl_port = ctl;
    #[cfg(target_os = "android")]
    let tun_fd = if eff.tun {
        resources.vpn_requested = true;
        Some(crate::vpn::request_fd()?)
    } else { None };
    #[cfg(not(target_os = "android"))]
    let tun_fd: Option<i32> = None;
    ensure_generation(state, generation)?;
    let cfg = state.work.join("config.yaml");
    let body = crate::proxy::build_config_checked(&eff, &nodes, &clash, &otter, tun_fd)?;
    std::fs::write(&cfg, body).map_err(|e| format!("写入配置失败: {e}"))?;
    validate_config(state, &exe, &state.work, &cfg, generation)?;
    ensure_generation(state, generation)?;
    let mut cmd = Command::new(&exe);
    cmd.arg("-d").arg(&state.work).arg("-f").arg(&cfg);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    resources.child = Some(cmd.spawn().map_err(|e| format!("启动内核失败: {e}"))?);
    let child = resources.child.as_mut().unwrap();
    let pid = child.id();
    let startup = std::sync::Arc::new(std::sync::Mutex::new(crate::tun::StartupReadiness::new(verify_tun)));
    if let Some(out) = child.stdout.take() { spawn_pipe(app.clone(), out, startup.clone()); }
    if let Some(err) = child.stderr.take() { spawn_pipe(app.clone(), err, startup.clone()); }
    let started = std::time::Instant::now();
    loop {
        ensure_generation(state, generation)?;
        if let Some(code) = resources.child.as_mut().unwrap().try_wait().map_err(|e| format!("检查内核失败: {e}"))? {
            return Err(format!("内核启动后立即退出(退出码 {code:?}),请查看日志页的 mihomo 输出"));
        }
        // mihomo keeps serving the controller and mixed port when TUN initialization fails.
        // Only this child's listener event can establish TUN readiness.
        if startup.lock().unwrap().check(started.elapsed())? { break; }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    ensure_generation(state, generation)?;
    if verify_tun {
        confirm_tun_startup(ctl, mixed, &eff.ctl_secret, &requested_log_level, &eff.log_level)?;
        ensure_generation(state, generation)?;
        if eff.log_level != requested_log_level {
            // Keep the generated file consistent with both settings and the restored live level.
            eff.log_level = requested_log_level;
            let body = crate::proxy::build_config_checked(&eff, &nodes, &clash, &otter, tun_fd)?;
            std::fs::write(&cfg, body).map_err(|e| format!("恢复配置日志等级失败: {e}"))?;
        }
    }
    if eff.sys_proxy {
        resources.proxy_touched = true;
        crate::sysproxy::enable(mixed)?;
    }
    ensure_generation(state, generation)?;
    {
        let mut rt = state.runtime.lock().unwrap();
        ensure_generation(state, generation)?;
        let vpn_active = cfg!(target_os = "android") && eff.tun && crate::vpn::is_active();
        if cfg!(target_os = "android") && eff.tun && !vpn_active {
            return Err("VPN 授权在内核启动期间已被撤销".into());
        }
        rt.child = resources.child.take();
        rt.pid = Some(pid);
        rt.ctl_port = ctl;
        rt.ctl_secret = eff.ctl_secret;
        rt.mixed_port = mixed;
        rt.generation = generation;
        rt.stop_requested = false;
        rt.vpn_active = vpn_active;
        if reset_restarts { rt.restarts = 0; }
        rt.error = None;
        rt.started = Some(std::time::Instant::now());
        rt.started_ts = chrono::Utc::now().timestamp();
        rt.version = None;
        rt.last_sample = None;
        rt.up_total = 0;
        rt.down_total = 0;
        rt.up_speed = 0;
        rt.down_speed = 0;
    }
    resources.committed = true;
    state.push_log("info", format!("内核已启动 pid={pid} 代理端口={mixed} 控制端口={ctl} 节点={}", nodes.len() + clash.len() + otter.len()));
    Ok(())
}

/// The API is checked only after the child emitted its successful TUN listener event.
/// Reading /configs alone is insufficient: configuration intent can outlive a failed listener.
fn confirm_tun_startup(port: u16, mixed: u16, secret: &str, requested_level: &str, startup_level: &str) -> Result<(), String> {
    tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder().no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_millis(800))
            .build().map_err(|e| format!("无法验证 TUN 控制接口: {e}"))?;
        let url = format!("http://127.0.0.1:{port}/configs");
        let response = client.get(&url).bearer_auth(secret).send().await
            .map_err(|e| format!("TUN 已创建但无法连接控制接口: {e}"))?;
        if !response.status().is_success() { return Err(format!("TUN 控制接口返回 {}", response.status())); }
        let config: serde_json::Value = response.json().await.map_err(|e| format!("无法读取 TUN 状态: {e}"))?;
        if config.get("tun").and_then(|tun| tun.get("enable")).and_then(|enabled| enabled.as_bool()) != Some(true)
            || config.get("mixed-port").and_then(|port| port.as_u64()) != Some(mixed as u64) {
            return Err("控制接口未确认当前 TUN 与代理端口生效；已取消本次启动".into());
        }
        if requested_level != startup_level {
            let response = client.patch(&url).bearer_auth(secret)
                .json(&serde_json::json!({ "log-level": requested_level })).send().await
                .map_err(|e| format!("恢复日志等级失败: {e}"))?;
            if !response.status().is_success() { return Err(format!("恢复日志等级返回 {}", response.status())); }
        }
        Ok(())
    })
}

fn spawn_pipe<R: std::io::Read + Send + 'static>(app: AppHandle, pipe: R, startup: std::sync::Arc<std::sync::Mutex<crate::tun::StartupReadiness>>) {
    std::thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines().map_while(Result::ok) {
            startup.lock().unwrap().observe(&line);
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

pub(crate) fn terminate_child(child: &mut std::process::Child) -> Result<(), String> {
    if child.try_wait().map_err(|e| e.to_string())?.is_some() { return Ok(()); }
    child.kill().map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

fn clear_runtime(rt: &mut crate::state::Runtime) {
    rt.pid = None;
    rt.started = None;
    rt.started_ts = 0;
    rt.ctl_port = 0;
    rt.ctl_secret.clear();
    rt.mixed_port = 0;
    rt.vpn_active = false;
    rt.up_speed = 0;
    rt.down_speed = 0;
    rt.up_total = 0;
    rt.down_total = 0;
    rt.last_sample = None;
    rt.version = None;
}

fn cleanup_network(state: &AppState) -> Result<(), String> {
    crate::vpn::stop();
    let mut errors = Vec::new();
    if let Err(error) = crate::sysproxy::disable() { errors.push(format!("恢复系统代理失败: {error}")); }
    if let Err(error) = crate::otter::stop_state(state) { errors.push(format!("停止 Otter 失败: {error}")); }
    if errors.is_empty() { Ok(()) } else {
        let error = errors.join("; ");
        state.push_log("error", error.clone());
        Err(error)
    }
}

fn stop_locked(state: &AppState, generation: u64) -> Result<(), String> {
    let child = {
        let mut rt = state.runtime.lock().unwrap();
        rt.stop_requested = true;
        rt.generation = generation;
        let child = rt.child.take();
        clear_runtime(&mut rt);
        rt.error = None;
        child
    };
    let mut errors = Vec::new();
    if let Some(mut child) = child {
        if let Err(e) = terminate_child(&mut child) {
            errors.push(format!("停止内核失败: {e}"));
            let mut rt = state.runtime.lock().unwrap();
            rt.pid = Some(child.id());
            rt.child = Some(child);
        }
    }
    if let Err(e) = cleanup_network(state) { errors.push(e); }
    if errors.is_empty() { Ok(()) } else {
        let error = errors.join("; ");
        state.runtime.lock().unwrap().error = Some(error.clone());
        state.push_log("error", error.clone());
        Err(error)
    }
}

pub fn stop_result(state: &AppState) -> Result<CoreStatus, String> {
    let generation = crate::lifecycle::next_generation(&state.generation);
    let result = {
        let _lifecycle = state.lifecycle.lock().unwrap();
        if crate::lifecycle::is_current(&state.generation, generation) {
            stop_locked(state, generation)
        } else { Ok(()) }
    };
    result.map(|()| status_of(state))
}

pub fn stop(state: &AppState) -> CoreStatus {
    let _ = stop_result(state);
    status_of(state)
}

pub fn status_of(state: &AppState) -> CoreStatus {
    let fallback_port = state.settings().ctl_port;
    let active_vpn = crate::vpn::is_active();
    let rt = state.runtime.lock().unwrap();
    let running = rt.child.is_some();
    CoreStatus {
        running,
        pid: rt.pid,
        version: rt.version.clone(),
        uptime_secs: rt.started.map(|i| i.elapsed().as_secs()).unwrap_or(0),
        ctl_port: if running && rt.ctl_port != 0 { rt.ctl_port } else { fallback_port },
        vpn_active: running && !rt.stop_requested && rt.vpn_active && active_vpn,
        error: rt.error.clone(),
    }
}

/// Observe and retire one process while holding the same mutex used by manual start/stop.
fn observe_exit(state: &AppState) -> Option<(u64, Option<crate::lifecycle::RestartPlan>)> {
    let _lifecycle = state.lifecycle.lock().unwrap();
    let revoked = {
        let rt = state.runtime.lock().unwrap();
        (rt.child.is_some() && rt.vpn_active && !rt.stop_requested
            && !crate::vpn::is_active()).then_some(rt.generation)
    };
    if let Some(previous) = revoked {
        let generation = crate::lifecycle::claim_restart(&state.generation, previous)?;
        let cleanup = stop_locked(state, generation);
        let error = match cleanup {
            Ok(()) => "VPN 已被系统撤销,内核已停止".to_string(),
            Err(e) => format!("VPN 已被系统撤销; {e}"),
        };
        state.runtime.lock().unwrap().error = Some(error.clone());
        state.push_log("warning", error);
        return Some((generation, None));
    }
    let (generation, code, attempts, uptime, stop_requested) = {
        let mut rt = state.runtime.lock().unwrap();
        let code = match rt.child.as_mut()?.try_wait() {
            Ok(Some(status)) => status.code().unwrap_or(-1),
            Ok(None) => return None,
            Err(e) => {
                rt.error = Some(format!("检查内核状态失败: {e}"));
                return None;
            }
        };
        // Capture uptime before clearing started, otherwise stable-budget reset is unreachable.
        let uptime = rt.started.map(|started| started.elapsed()).unwrap_or_default();
        let captured = (rt.generation, code, rt.restarts, uptime, rt.stop_requested);
        rt.child = None;
        clear_runtime(&mut rt);
        captured
    };
    let cleanup = cleanup_network(state);
    state.push_log("warning", format!("内核进程退出 code={code}"));
    let mut rt = state.runtime.lock().unwrap();
    if let Err(error) = cleanup {
        rt.error = Some(error);
        rt.stop_requested = true;
        return Some((generation, None));
    }
    if stop_requested || !crate::lifecycle::is_current(&state.generation, generation) {
        return Some((generation, None));
    }
    let plan = crate::lifecycle::restart_plan(attempts, uptime);
    if let Some(plan) = plan {
        rt.restarts = plan.attempts;
        rt.error = Some(format!("内核退出 code={code}; {} 秒后重试 {}/{}", plan.delay.as_secs(), plan.attempts, crate::lifecycle::MAX_RESTARTS));
    } else {
        rt.stop_requested = true;
        rt.error = Some(format!("内核连续退出,已用尽 {} 次自动重启预算", crate::lifecycle::MAX_RESTARTS));
    }
    Some((generation, plan))
}

fn wait_for_retry(state: &AppState, generation: u64, delay: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + delay;
    loop {
        if !crate::lifecycle::is_current(&state.generation, generation) { return false; }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() { return true; }
        std::thread::sleep(remaining.min(std::time::Duration::from_millis(50)));
    }
}

fn retry_after_failed_start(state: &AppState, generation: u64) -> Option<crate::lifecycle::RestartPlan> {
    let _lifecycle = state.lifecycle.lock().unwrap();
    let mut rt = state.runtime.lock().unwrap();
    if !crate::lifecycle::is_current(&state.generation, generation)
        || rt.generation != generation || rt.child.is_some() || rt.stop_requested { return None; }
    if crate::sysproxy::is_owned() {
        rt.stop_requested = true;
        rt.error = Some(format!("{}; 系统代理恢复未完成,已停止自动重试", rt.error.as_deref().unwrap_or("启动失败")));
        return None;
    }
    let plan = crate::lifecycle::restart_plan(rt.restarts, std::time::Duration::ZERO);
    if let Some(plan) = plan {
        rt.restarts = plan.attempts;
        rt.error = Some(format!("{}; {} 秒后重试 {}/{}", rt.error.as_deref().unwrap_or("启动失败"), plan.delay.as_secs(), plan.attempts, crate::lifecycle::MAX_RESTARTS));
    } else {
        rt.stop_requested = true;
        rt.error = Some(format!("{}; 已用尽 {} 次自动重启预算", rt.error.as_deref().unwrap_or("启动失败"), crate::lifecycle::MAX_RESTARTS));
    }
    plan
}

/// The retry token is checked after backoff, before spawn, and before registration.
pub fn spawn_watchdog(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let state = app.state::<AppState>();
        let Some((mut previous, mut plan)) = observe_exit(&state) else { continue };
        let _ = app.emit("core://status", status_of(&state));
        let _ = app.emit("otter://status", crate::otter::status_of(&state));
        while let Some(pending) = plan.take() {
            if !wait_for_retry(&state, previous, pending.delay) { break; }
            let retry = {
                // Wait for persistence/rollback before reading committed settings and profiles.
                let _mutation = state.mutation.lock().unwrap();
                let _lifecycle = state.lifecycle.lock().unwrap();
                let eligible = {
                    let rt = state.runtime.lock().unwrap();
                    rt.child.is_none() && !rt.stop_requested && rt.generation == previous
                };
                if !eligible { None } else {
                    crate::lifecycle::claim_restart(&state.generation, previous).map(|generation| {
                        state.runtime.lock().unwrap().generation = generation;
                        let result = candidate(&state, &state.settings()).and_then(|prepared| {
                            start_prepared_locked(&app, &state, generation, prepared, false)
                        });
                        (generation, result)
                    })
                }
            };
            let Some((generation, result)) = retry else { break };
            let failed = result.is_err();
            let _ = publish_result(&app, &state, generation, result);
            if !failed { break; }
            previous = generation;
            plan = retry_after_failed_start(&state, generation);
            let _ = app.emit("core://status", status_of(&state));
            let _ = app.emit("otter://status", crate::otter::status_of(&state));
        }
    });
}

fn session_matches(state: &AppState, rt: &crate::state::Runtime, session: &crate::lifecycle::ControllerSession) -> bool {
    rt.child.is_some() && !rt.stop_requested
        && crate::lifecycle::is_current(&state.generation, session.generation)
        && rt.generation == session.generation && rt.ctl_port == session.port
        && rt.ctl_secret == session.secret && rt.pid == Some(session.pid)
}

pub(crate) fn controller_session(state: &AppState) -> Result<crate::lifecycle::ControllerSession, String> {
    let mut rt = state.runtime.lock().unwrap();
    if rt.stop_requested || !crate::lifecycle::is_current(&state.generation, rt.generation) {
        return Err("内核已停止或控制会话已变更".into());
    }
    let child = rt.child.as_mut().ok_or("内核未运行")?;
    match child.try_wait() {
        Ok(None) => {}
        Ok(Some(_)) => return Err("内核已退出".into()),
        Err(e) => return Err(format!("检查内核控制会话失败: {e}")),
    }
    // No settings fallback is allowed for authentication or endpoint selection.
    crate::lifecycle::ControllerSession::new(rt.generation, rt.ctl_port, rt.ctl_secret.clone(), rt.pid.ok_or("内核PID缺失")?)
}

pub(crate) fn ensure_session(state: &AppState, expected: &crate::lifecycle::ControllerSession) -> Result<(), String> {
    let current = controller_session(state)?;
    if current == *expected { Ok(()) } else { Err("内核控制会话已变更".into()) }
}

async fn session_changed(state: &AppState, session: &crate::lifecycle::ControllerSession) {
    loop {
        if ensure_session(state, session).is_err() { return; }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
}

async fn request_session(state: &AppState, session: &crate::lifecycle::ControllerSession,
    method: reqwest::Method, path: &str, body: Option<serde_json::Value>, timeout: std::time::Duration,
) -> Result<serde_json::Value, String> {
    ensure_session(state, session)?;
    let client = reqwest::Client::builder().timeout(timeout).no_proxy()
        .redirect(reqwest::redirect::Policy::none()).build().map_err(|e| e.to_string())?;
    let mut request = client.request(method, session.url(path));
    if !session.secret.is_empty() { request = request.bearer_auth(&session.secret); }
    if let Some(body) = &body { request = request.json(body); }
    let operation = async {
        ensure_session(state, session)?;
        let response = request.send().await.map_err(|e| format!("连接内核失败: {e}"))?;
        if !response.status().is_success() { return Err(format!("内核返回 {}", response.status())); }
        if body.is_some() { return Ok(serde_json::Value::Null); }
        response.json::<serde_json::Value>().await.map_err(|e| e.to_string())
    };
    tokio::select! {
        biased;
        _ = session_changed(state, session) => Err("内核已停止或控制会话已变更".into()),
        result = operation => {
            ensure_session(state, session)?;
            result
        }
    }
}

async fn ctl(state: &AppState, path: &str) -> Result<(crate::lifecycle::ControllerSession, serde_json::Value), String> {
    let session = controller_session(state)?;
    let value = request_session(state, &session, reqwest::Method::GET, path, None, std::time::Duration::from_secs(5)).await?;
    Ok((session, value))
}

pub async fn fetch_version(state: &AppState) -> Option<String> {
    let (session, value) = ctl(state, "/version").await.ok()?;
    let version = value.get("version")?.as_str()?.to_string();
    let mut rt = state.runtime.lock().ok()?;
    if !session_matches(state, &rt, &session) { return None; }
    rt.version = Some(version.clone());
    Some(version)
}

pub async fn proxies(state: &AppState) -> Result<Vec<ProxyNode>, String> {
    let (session, v) = ctl(state, "/proxies").await?;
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
                        selectable: ty == "Selector" && name == "节点选择",
                    });
                }
            }
        }
    }
    ensure_session(state, &session)?;
    Ok(out)
}

// Only selections serialize across await; mutation/lifecycle guards stay in short sync scopes.
static PROXY_SELECTION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn commit_selection(app: &AppHandle, state: &AppState, wanted: crate::model::Settings, profiles: &[crate::model::Profile]) -> Result<(), String> {
    state.persist_document(&wanted, profiles)?;
    *state.settings.lock().unwrap() = wanted.clone();
    let _ = app.emit("core://settings", wanted);
    Ok(())
}

pub async fn select_proxy(app: &AppHandle, state: &AppState, group: &str, name: &str) -> Result<(), String> {
    let _selection = PROXY_SELECTION.lock().await;
    let (old, wanted, profiles, session) = {
        let _mutation = state.mutation.lock().unwrap();
        let old = state.settings();
        let profiles = state.profiles.lock().unwrap().clone();
        let wanted = crate::storage::next_settings(&old, crate::proxy::selection_candidate(&old, &profiles, group, name)?)?;
        let has_child = state.runtime.lock().unwrap().child.is_some();
        if !has_child {
            let _lifecycle = state.lifecycle.lock().unwrap();
            if state.runtime.lock().unwrap().child.is_some() { return Err("内核状态已变化，请刷新后重试".into()); }
            commit_selection(app, state, wanted, &profiles)?;
            return Ok(());
        }
        // A running controller error never silently becomes an offline selection.
        let session = controller_session(state)?;
        (old, wanted, profiles, session)
    };
    let path = format!("/proxies/{}", urlencode(group));
    let timeout = std::time::Duration::from_secs(5);
    let before = request_session(state, &session, reqwest::Method::GET, &path, None, timeout).await?;
    if before.get("type").and_then(|value| value.as_str()) != Some("Selector") {
        return Err("该代理组不能手动选择节点".into());
    }
    if !before.get("all").and_then(|value| value.as_array()).map(|all| all.iter().any(|member| member.as_str() == Some(name))).unwrap_or(false) {
        return Err("运行中的代理组不含所选节点，请刷新后重试".into());
    }
    let previous = before.get("now").and_then(|value| value.as_str()).ok_or("控制器未返回当前选择")?.to_string();
    let applied = async {
        request_session(state, &session, reqwest::Method::PUT, &path, Some(serde_json::json!({ "name": name })), timeout).await?;
        let after = request_session(state, &session, reqwest::Method::GET, &path, None, timeout).await?;
        if after.get("now").and_then(|value| value.as_str()) != Some(name) { return Err("控制器未应用所选节点，请重试".into()); }
        {
            let _mutation = state.mutation.lock().unwrap();
            let _lifecycle = state.lifecycle.lock().unwrap();
            ensure_session(state, &session)?;
            if state.settings().revision != old.revision { return Err("配置已被其他操作更新，请刷新后重新选择".into()); }
            commit_selection(app, state, wanted, &profiles)?;
        }
        Ok::<(), String>(())
    }.await;
    if let Err(error) = applied {
        // Restore only the captured process, with its token and actual port. A new core is never touched.
        if ensure_session(state, &session).is_err() { return Err(error); }
        let recovery = async {
            request_session(state, &session, reqwest::Method::PUT, &path, Some(serde_json::json!({ "name": previous })), timeout).await?;
            let after = request_session(state, &session, reqwest::Method::GET, &path, None, timeout).await?;
            if after.get("now").and_then(|value| value.as_str()) != Some(previous.as_str()) { return Err("控制器未恢复原选择".into()); }
            Ok::<(), String>(())
        }.await;
        return match recovery {
            Ok(()) => Err(format!("节点选择未保存，已恢复原选择：{error}")),
            Err(recovery) => Err(format!("节点选择未保存：{error}；恢复原选择失败：{recovery}。请刷新后检查当前节点")),
        };
    }
    Ok(())
}

pub(crate) fn urlencode(s: &str) -> String {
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
    let (session, v) = ctl(state, "/connections").await?;
    let arr = v.get("connections").and_then(|c| c.as_array()).cloned().unwrap_or_default();
    let out = arr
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
        .collect();
    ensure_session(state, &session)?;
    Ok(out)
}

pub async fn rules(state: &AppState) -> Result<Vec<String>, String> {
    let (session, v) = ctl(state, "/rules").await?;
    let arr = v.get("rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let out = arr
        .iter()
        .map(|r| {
            let ty = r.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let payload = r.get("payload").and_then(|x| x.as_str()).unwrap_or("");
            let proxy = r.get("proxy").and_then(|x| x.as_str()).unwrap_or("");
            format!("{ty},{payload},{proxy}")
        })
        .collect();
    ensure_session(state, &session)?;
    Ok(out)
}

pub async fn snapshot(state: &AppState) -> Snapshot {
    let Ok(session) = controller_session(state) else { return Snapshot::default() };
    let Ok(list) = connections(state).await else { return Snapshot::default() };
    let up: u64 = list.iter().map(|connection| connection.up).sum();
    let down: u64 = list.iter().map(|connection| connection.down).sum();
    let mut snap = {
        let mut rt = state.runtime.lock().unwrap();
        if !session_matches(state, &rt, &session) { return Snapshot::default(); }
        let now = std::time::Instant::now();
        if let Some((t0, up0, down0)) = rt.last_sample {
            let elapsed = now.duration_since(t0).as_secs_f64().max(0.001);
            rt.up_speed = ((up.saturating_sub(up0)) as f64 / elapsed) as u64;
            rt.down_speed = ((down.saturating_sub(down0)) as f64 / elapsed) as u64;
        }
        rt.last_sample = Some((now, up, down));
        rt.up_total = up;
        rt.down_total = down;
        Snapshot {
            started_at: rt.started_ts,
            conn_count: list.len() as u64,
            up_total: up,
            down_total: down,
            up_speed: rt.up_speed,
            down_speed: rt.down_speed,
            ..Default::default()
        }
    };
    snap.mem_bytes = core_mem_bytes(state);
    if ensure_session(state, &session).is_err() { return Snapshot::default(); }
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
