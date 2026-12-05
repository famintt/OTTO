//! Explicit node probes use a private worker while the main core is stopped.
//! Never call core::start/stop here: those own the user's proxy and VPN state.
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

use crate::lifecycle::ControllerSession;
use crate::model::{Profile, ProxyNode, Settings};
use crate::state::{AppState, OtterRuntime, Runtime};

static OPERATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const CONCURRENCY: usize = 24;
const NODE_TIMEOUT: Duration = Duration::from_secs(8);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(8);

fn is_leaf(node: &ProxyNode) -> bool {
    !matches!(node.name.as_str(), "DIRECT" | "REJECT")
        && !matches!(
            node.kind.to_ascii_lowercase().as_str(),
            "selector"
                | "urltest"
                | "url-test"
                | "fallback"
                | "loadbalance"
                | "load-balance"
                | "relay"
                | "direct"
                | "reject"
                | "rejectdrop"
                | "reject-drop"
                | "pass"
        )
}

fn check_snapshot(
    state: &AppState,
    revision: u64,
    generation: u64,
    session: Option<&ControllerSession>,
) -> Result<(), String> {
    if state.settings().revision != revision
        || state.generation.load(Ordering::SeqCst) != generation
    {
        return Err("配置或内核状态已变化，延迟测试已取消，请重新测试".into());
    }
    if let Some(session) = session {
        crate::core::ensure_session(state, session)?;
    }
    Ok(())
}

async fn changed(
    state: &AppState,
    revision: u64,
    generation: u64,
    session: Option<&ControllerSession>,
) {
    loop {
        if check_snapshot(state, revision, generation, session).is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

struct Worker {
    state: AppState,
    directory: PathBuf,
    otter_started: bool,
}

impl Worker {
    fn start(
        app: Option<tauri::AppHandle>,
        source_work: PathBuf,
        exe: PathBuf,
        otter_exe: Option<PathBuf>,
        mut settings: Settings,
        profile: Profile,
    ) -> Result<Self, String> {
        let directory = source_work.join(format!("latency-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&directory).map_err(|_| "创建独立测速目录失败")?;
        settings.sys_proxy = false;
        settings.tun = false;
        settings.autostart = false;
        settings.allow_lan = false;
        settings.mode = "rule".into();
        settings.ctl_secret = format!("{:032x}", rand::random::<u128>());
        let mut worker = Self {
            state: AppState {
                dir: directory.clone(),
                work: source_work,
                mutation: Mutex::new(()),
                lifecycle: Mutex::new(()),
                generation: AtomicU64::new(1),
                settings: Mutex::new(settings.clone()),
                logs: Mutex::new(VecDeque::new()),
                runtime: Mutex::new(Runtime::default()),
                profiles: Mutex::new(Vec::new()),
                otter: Mutex::new(OtterRuntime::default()),
            },
            directory,
            otter_started: false,
        };
        let (nodes, clash, links) = crate::proxy::profile_inputs(&profile)?;
        if !links.is_empty() {
            // Android's JNI bridge owns one global Otter handle; private probes cannot share it.
            #[cfg(target_os = "android")]
            {
                let _ = otter_exe;
                return Err("Android Otter 节点请先启动内核，再测试延迟".into());
            }
            #[cfg(not(target_os = "android"))]
            {
                worker.otter_started = true;
                crate::otter::start_all_silent_with_exe(
                    app.as_ref().ok_or("Otter 测速需要应用上下文")?,
                    &worker.state,
                    &links,
                    otter_exe,
                )?;
            }
        }
        let otter = crate::otter::socks_list(&worker.state);
        let reservation =
            std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "无法分配测速控制端口")?;
        settings.ctl_port = reservation
            .local_addr()
            .map_err(|_| "无法读取测速控制端口")?
            .port();
        let text = crate::proxy::build_config_checked(&settings, &nodes, &clash, &otter, None)?;
        let mut config: serde_yaml::Value =
            serde_yaml::from_str(&text).map_err(|_| "生成测速配置失败")?;
        // Controller-only: no local proxy listener, DNS hijack, GeoIP download, or routing takeover.
        config["mixed-port"] = 0.into();
        config["dns"] =
            serde_yaml::from_str("enable: false").map_err(|_| "生成测速 DNS 配置失败")?;
        config["profile"] = serde_yaml::from_str("{store-selected: false, store-fake-ip: false}")
            .map_err(|_| "生成测速缓存配置失败")?;
        config["rules"] =
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::String("MATCH,DIRECT".into())]);
        if let Some(groups) = config["proxy-groups"].as_sequence_mut() {
            for group in groups {
                if group["type"].as_str() == Some("url-test") {
                    group["interval"] = 0.into();
                    group["lazy"] = true.into();
                }
            }
        }
        let path = worker.directory.join("config.yaml");
        std::fs::write(
            &path,
            serde_yaml::to_string(&config).map_err(|_| "序列化测速配置失败")?,
        )
        .map_err(|_| "写入测速配置失败")?;
        let mut command = Command::new(exe);
        command
            .arg("-d")
            .arg(&worker.directory)
            .arg("-f")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        // TcpListener closes its socket on drop; free the reserved port before mihomo binds it.
        #[allow(clippy::drop_non_drop)]
        drop(reservation);
        let child = command
            .spawn()
            .map_err(|_| "启动独立测速内核失败，请检查内核文件")?;
        {
            let mut runtime = worker.state.runtime.lock().unwrap();
            runtime.pid = Some(child.id());
            runtime.child = Some(child);
            runtime.ctl_port = settings.ctl_port;
            runtime.ctl_secret = settings.ctl_secret.clone();
            runtime.generation = 1;
        }
        *worker.state.settings.lock().unwrap() = settings;
        Ok(worker)
    }

    async fn ready(&self) -> Result<(), String> {
        let began = Instant::now();
        let client = crate::core::local_http_client()?;
        loop {
            let session = crate::core::controller_session(&self.state)
                .map_err(|_| "独立测速内核已退出，请检查订阅节点配置和内核文件")?;
            if let Ok(response) = client
                .get(session.url("/version"))
                .bearer_auth(&session.secret)
                .timeout(Duration::from_millis(350))
                .send()
                .await
            {
                if response.status().is_success() {
                    return Ok(());
                }
            }
            if began.elapsed() >= STARTUP_TIMEOUT {
                return Err("独立测速内核启动超时，请检查内核文件".into());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn close(&mut self) -> Result<(), String> {
        {
            let mut runtime = self.state.runtime.lock().unwrap();
            if let Some(child) = runtime.child.as_mut() {
                crate::core::terminate_child(child).map_err(|_| "回收独立测速内核失败")?;
            }
            runtime.child = None;
        }
        if self.otter_started {
            crate::otter::stop_state(&self.state).map_err(|_| "回收测速 Otter 进程失败")?;
            self.otter_started = false;
        }
        if self.directory.exists() {
            std::fs::remove_dir_all(&self.directory).map_err(|_| "清理独立测速目录失败")?;
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

async fn one(
    client: reqwest::Client,
    session: ControllerSession,
    name: String,
    test_url: String,
) -> Result<Option<u32>, String> {
    let path = format!(
        "/proxies/{}/delay?timeout=5000&url={}",
        crate::core::urlencode(&name),
        crate::core::urlencode(&test_url)
    );
    let response = client
        .get(session.url(&path))
        .bearer_auth(&session.secret)
        .timeout(NODE_TIMEOUT)
        .send()
        .await
        .map_err(|_| "连接测速控制器失败或超时，请刷新内核状态后重试")?;
    match response.status().as_u16() {
        401 | 403 => return Err("测速控制器认证失败，请重启内核后重试".into()),
        404 => return Err("测速节点已失效，请刷新节点后重试".into()),
        200 => {}
        _ => return Ok(None),
    }
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|_| "测速控制器返回无效数据")?;
    value
        .get("delay")
        .and_then(|value| value.as_u64())
        .and_then(|delay| u32::try_from(delay).ok())
        .map(|delay| (delay > 0).then_some(delay))
        .ok_or_else(|| "测速控制器未返回有效延迟".into())
}

async fn measure(
    session: ControllerSession,
    mut nodes: Vec<ProxyNode>,
    test_url: &str,
) -> Result<Vec<ProxyNode>, String> {
    let client = crate::core::local_http_client()?.clone();
    let mut pending = 0;
    let mut tasks = tokio::task::JoinSet::new();
    while pending < nodes.len() || !tasks.is_empty() {
        while pending < nodes.len() && tasks.len() < CONCURRENCY {
            let index = pending;
            let (client, session, name, url) = (
                client.clone(),
                session.clone(),
                nodes[index].name.clone(),
                test_url.to_owned(),
            );
            tasks.spawn(async move { (index, one(client, session, name, url).await) });
            pending += 1;
        }
        if let Some(result) = tasks.join_next().await {
            let (index, delay) = result.map_err(|_| "节点延迟测试任务中断")?;
            nodes[index].delay = delay?;
        }
    }
    if nodes.iter().all(|node| node.delay.is_none()) {
        return Err(
            "所有节点延迟测试均失败，请检查节点是否可用，或在设置中更换延迟测试地址".into(),
        );
    }
    Ok(nodes)
}

pub async fn test(
    app: Option<&tauri::AppHandle>,
    state: &AppState,
    group: &str,
) -> Result<Vec<ProxyNode>, String> {
    let group = if group.trim().is_empty() { "节点选择" } else { group.trim() };
    let _operation = OPERATION
        .try_lock()
        .map_err(|_| "已有延迟测试正在进行，请稍后重试")?;
    let (settings, profile, generation, session) = {
        let _mutation = state.mutation.lock().unwrap();
        let settings = state.settings();
        let generation = state.generation.load(Ordering::SeqCst);
        let has_child = state.runtime.lock().unwrap().child.is_some();
        let session = if has_child {
            Some(crate::core::controller_session(state)?)
        } else {
            None
        };
        let profile = state
            .profiles
            .lock()
            .unwrap()
            .iter()
            .find(|profile| profile.id == settings.active_profile)
            .cloned();
        (settings, profile, generation, session)
    };
    crate::storage::validate_settings(&settings)?;
    let revision = settings.revision;
    let operation = async {
        let mut worker = if session.is_none() {
            let mut profile = profile.ok_or("请先在订阅页导入并启用一份含节点的订阅")?;
            if !crate::proxy::preview_nodes(&settings, &profile)?
                .iter()
                .any(is_leaf)
            {
                return Err("当前订阅没有可测速的节点".into());
            }
            // Android 的 JNI 桥只持有一个全局 Otter 句柄,私有测速进程无法再起 Otter。
            // 这种情况跳过 Otter 出口,把其余节点测完,而不是整批失败。
            if cfg!(target_os = "android") && !profile.otter_links.is_empty() {
                profile.otter_links.clear();
                if !crate::proxy::preview_nodes(&settings, &profile)?
                    .iter()
                    .any(is_leaf)
                {
                    return Err("Android 上 Otter 节点需要先启动内核才能测速:请先点“启动内核”,再测试延迟".into());
                }
            }
            let (app, work, exe, otter_exe, settings) = (
                app.cloned(),
                state.work.clone(),
                crate::core::require_core(state)?,
                crate::otter::exe_path(state),
                settings.clone(),
            );
            Some(
                tokio::task::spawn_blocking(move || {
                    Worker::start(app, work, exe, otter_exe, settings, profile)
                })
                .await
                .map_err(|_| "独立测速内核准备任务中断")??,
            )
        } else {
            None
        };
        let target = worker.as_ref().map(|worker| &worker.state).unwrap_or(state);
        let result = async {
            if let Some(worker) = worker.as_ref() {
                worker.ready().await?;
            }
            let probe_session = crate::core::controller_session(target)?;
            let nodes: Vec<_> = crate::core::proxies(target)
                .await?
                .into_iter()
                .filter(|node| node.group == group && is_leaf(node))
                .collect();
            if nodes.is_empty() {
                return Err("该代理组没有可测速的节点".into());
            }
            measure(probe_session.clone(), nodes, &settings.test_url)
                .await
                .and_then(|nodes| {
                    crate::core::ensure_session(target, &probe_session)?;
                    Ok(nodes)
                })
        }
        .await;
        if let Some(worker) = worker.as_mut() {
            worker.close()?;
        }
        result
    };
    tokio::select! {
        biased;
        _ = changed(state, revision, generation, session.as_ref()) => Err("配置或内核状态已变化，延迟测试已取消，请重新测试".into()),
        result = operation => { check_snapshot(state, revision, generation, session.as_ref())?; result }
    }
}

/// 单个节点延迟测试：内核运行时直连活动控制器，停机时启动独立临时测速进程。
pub async fn test_one(
    app: Option<&tauri::AppHandle>,
    state: &AppState,
    group: &str,
    name: &str,
) -> Result<Option<u32>, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("节点名称不能为空".into());
    }
    let (settings, profile, generation, session) = {
        let _mutation = state.mutation.lock().unwrap();
        let settings = state.settings();
        let generation = state.generation.load(Ordering::SeqCst);
        let has_child = state.runtime.lock().unwrap().child.is_some();
        let session = if has_child {
            Some(crate::core::controller_session(state)?)
        } else {
            None
        };
        let profile = state
            .profiles
            .lock()
            .unwrap()
            .iter()
            .find(|profile| profile.id == settings.active_profile)
            .cloned();
        (settings, profile, generation, session)
    };
    crate::storage::validate_settings(&settings)?;
    let revision = settings.revision;
    let _operation = if session.is_none() {
        Some(
            OPERATION
                .try_lock()
                .map_err(|_| "已有延迟测试正在进行，请稍后重试")?,
        )
    } else {
        None
    };
    let operation = async {
        let mut worker = if session.is_none() {
            let mut profile = profile.ok_or("请先在订阅页导入并启用一份含节点的订阅")?;
            let preview = crate::proxy::preview_nodes(&settings, &profile)?;
            let matched = preview
                .iter()
                .find(|node| node.name == name)
                .ok_or("未找到指定节点，请刷新节点列表后重试")?;
            if !is_leaf(matched) {
                return Err("该节点不支持延迟测试".into());
            }
            if cfg!(target_os = "android") && !profile.otter_links.is_empty() {
                let (nodes, clash, otter_links) = crate::proxy::profile_inputs(&profile)?;
                if crate::proxy::otter_link_for_proxy_name(&nodes, &clash, &otter_links, name)
                    .is_some()
                {
                    return Err("Android 上 Otter 节点需要先启动内核才能测速:请先点“启动内核”,再测试延迟".into());
                }
                profile.otter_links.clear();
            }
            let (app, work, exe, otter_exe, settings) = (
                app.cloned(),
                state.work.clone(),
                crate::core::require_core(state)?,
                crate::otter::exe_path(state),
                settings.clone(),
            );
            Some(
                tokio::task::spawn_blocking(move || {
                    Worker::start(app, work, exe, otter_exe, settings, profile)
                })
                .await
                .map_err(|_| "独立测速内核准备任务中断")??,
            )
        } else {
            None
        };
        let target = worker.as_ref().map(|worker| &worker.state).unwrap_or(state);
        let result = async {
            if let Some(worker) = worker.as_ref() {
                worker.ready().await?;
            }
            let probe_session = crate::core::controller_session(target)?;
            let matched = crate::core::proxies(target)
                .await?
                .into_iter()
                .find(|node| node.group == group && node.name == name)
                .ok_or("该代理组中未找到指定节点，请刷新后重试")?;
            if !is_leaf(&matched) {
                return Err("该节点不支持延迟测试".into());
            }
            let client = crate::core::local_http_client()?.clone();
            let delay = one(client, probe_session.clone(), matched.name, settings.test_url.clone()).await?;
            crate::core::ensure_session(target, &probe_session)?;
            Ok(delay)
        }
        .await;
        if let Some(worker) = worker.as_mut() {
            worker.close()?;
        }
        result
    };
    tokio::select! {
        biased;
        _ = changed(state, revision, generation, session.as_ref()) => Err("配置或内核状态已变化，延迟测试已取消，请重新测试".into()),
        result = operation => { check_snapshot(state, revision, generation, session.as_ref())?; result }
    }
}

#[cfg(test)]
#[path = "latency_tests.rs"]
mod tests;
