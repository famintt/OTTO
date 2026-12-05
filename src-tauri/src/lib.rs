
mod autostart;
mod core;
pub mod lifecycle;
mod latency;
mod model;
mod otter;
mod proxy;
#[cfg(all(test, windows))]
mod routing_tests;
mod state;
pub mod storage;
mod sysproxy;
mod tun;
mod vpn;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::model::{Connection, CoreStatus, LogLine, OtterStatus, Profile, ProxyNode, Settings, Snapshot};
use crate::state::AppState;

#[tauri::command]
fn core_status(state: State<AppState>) -> CoreStatus {
    core::status_of(&state)
}

#[tauri::command]
fn otter_status(state: State<AppState>) -> OtterStatus {
    otter::status_of(&state)
}

#[tauri::command]
fn otter_exe(state: State<AppState>) -> Option<String> {
    otter::exe_path(&state).map(|p| p.display().to_string())
}

#[tauri::command]
async fn core_start(app: AppHandle, state: State<'_, AppState>) -> Result<CoreStatus, String> {
    let intent = core::begin_start_intent(&state);
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        core::start_with_intent(&handle, &st, intent)
    })
    .await
    .map_err(|e| format!("启动内核任务中断: {e}"))?
}

#[tauri::command]
async fn core_stop(app: AppHandle) -> Result<CoreStatus, String> {
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let result = core::stop_result(&st);
        let _ = handle.emit("core://status", core::status_of(&st));
        let _ = handle.emit("otter://status", otter::status_of(&st));
        result
    })
    .await
    .map_err(|e| format!("停止内核任务中断: {e}"))?
}

#[tauri::command]
async fn core_restart(app: AppHandle, state: State<'_, AppState>) -> Result<CoreStatus, String> {
    let intent = core::begin_start_intent(&state);
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        core::restart_with_intent(&handle, &st, intent)
    })
    .await
    .map_err(|e| format!("重启内核任务中断: {e}"))?
}

#[tauri::command]
async fn core_snapshot(state: State<'_, AppState>) -> Result<Snapshot, String> {
    // 内核刚启动或看门狗重启后版本号为空:顺带补一次
    let need_version = {
        let st: &AppState = &state;
        let rt = st.runtime.lock().unwrap();
        rt.child.is_some() && rt.version.is_none()
    };
    if need_version {
        let _ = core::fetch_version(&state).await;
    }
    Ok(core::snapshot(&state).await)
}

#[tauri::command]
fn settings_get(state: State<AppState>) -> Settings {
    state.settings()
}

#[tauri::command]
async fn settings_set(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        let profiles = st.profiles.lock().unwrap().clone();
        apply_configuration(&handle, &st, settings, profiles, false)
    })
    .await
    .map_err(|e| format!("保存设置任务中断: {e}"))?
}

/// Caller holds mutation; candidates remain private until runtime application and disk commit succeed.
fn apply_configuration(
    app: &AppHandle, state: &AppState, wanted: Settings, profiles: Vec<Profile>, force_reload: bool,
) -> Result<Settings, String> {
    let old = state.settings();
    let wanted = storage::next_settings(&old, wanted)?;
    if wanted.tun && !old.tun { core::preflight_tun(true)?; }
    if wanted.active_profile != 0 && !profiles.iter().any(|profile| profile.id == wanted.active_profile) {
        return Err("选中的配置不存在".into());
    }
    let running = core::status_of(state).running;
    let restart_needed = force_reload || old.mixed_port != wanted.mixed_port || old.ctl_port != wanted.ctl_port
        || old.ctl_secret != wanted.ctl_secret || old.active_profile != wanted.active_profile
        || old.allow_lan != wanted.allow_lan || old.ipv6 != wanted.ipv6
        || old.tun != wanted.tun || old.test_url != wanted.test_url;
    let hot_changed = old.mode != wanted.mode || old.log_level != wanted.log_level;
    let current_generation = state.generation.load(std::sync::atomic::Ordering::SeqCst);
    let prepared = if running && restart_needed { Some(core::prepare_configuration(state, &wanted, &profiles)?) } else { None };
    let hot_patch = running && !restart_needed && hot_changed;
    // Rollback is conditional on the applied session, never on a new intent captured after failure.
    let applied_generation = prepared.as_ref().map(core::prepared_result_generation).unwrap_or(current_generation);
    let proxy_changed = old.sys_proxy != wanted.sys_proxy;
    let autostart_changed = old.autostart != wanted.autostart;
    let result = storage::commit_change(
        || {
            if let Some(prepared) = prepared {
                core::restart_prepared(app, state, prepared)?;
            } else {
                if hot_patch {
                    core::hot_patch_config(state, &wanted, applied_generation)?;
                }
                if proxy_changed && (!wanted.sys_proxy || running) {
                    core::set_system_proxy(state, wanted.sys_proxy, Some(applied_generation))?;
                }
            }
            if autostart_changed { autostart::set(wanted.autostart)?; }
            Ok(())
        },
        || state.persist_document(&wanted, &profiles),
        |failure| {
            let mut errors = Vec::new();
            let cancelled = core::is_cancelled_error(failure)
                || state.generation.load(std::sync::atomic::Ordering::SeqCst) != applied_generation;
            if running && restart_needed && !cancelled {
                if let Err(e) = core::rollback_with_settings(app, state, &old, applied_generation) {
                    if !core::is_cancelled_error(&e) { errors.push(e); }
                }
            } else if !cancelled {
                if hot_patch {
                    if let Err(e) = core::hot_patch_config(state, &old, applied_generation) {
                        if !core::is_cancelled_error(&e) { errors.push(e); }
                    }
                }
                if proxy_changed {
                    if let Err(e) = core::set_system_proxy(state, old.sys_proxy && running, Some(applied_generation)) {
                        if !core::is_cancelled_error(&e) { errors.push(e); }
                    }
                }
            }
            if autostart_changed {
                if let Err(e) = autostart::set(old.autostart) { errors.push(e); }
            }
            if errors.is_empty() { Ok(()) } else { Err(errors.join("；")) }
        },
    );
    if let Err(error) = result {
        state.push_log("error", error.clone());
        let _ = app.emit("core://settings", old);
        let _ = app.emit("core://status", core::status_of(state));
        return Err(error);
    }
    *state.settings.lock().unwrap() = wanted.clone();
    *state.profiles.lock().unwrap() = profiles;
    let _ = app.emit("core://settings", wanted.clone());
    Ok(wanted)
}

#[tauri::command]
async fn vpn_consent() -> Result<(), String> {
    // 授权窗口要等用户点按,必须离开主线程等待,否则系统弹窗的结果回到主线程时会自锁
    match tokio::task::spawn_blocking(crate::vpn::ensure_permission).await {
        Ok(result) => result,
        Err(error) => Err(format!("VPN 授权任务失败: {error}")),
    }
}

#[tauri::command]
async fn proxies_list(state: State<'_, AppState>) -> Result<Vec<ProxyNode>, String> {
    core::proxies(&state).await
}

#[tauri::command]
async fn proxy_select(
    app: AppHandle,
    state: State<'_, AppState>,
    group: String,
    name: String,
) -> Result<(), String> {
    core::select_proxy(&app, &state, &group, &name).await
}

#[tauri::command]
async fn proxy_delay(
    app: AppHandle,
    state: State<'_, AppState>,
    group: Option<String>,
) -> Result<Vec<ProxyNode>, String> {
    latency::test(Some(&app), &state, group.as_deref().unwrap_or("节点选择")).await
}

#[tauri::command]
async fn proxy_delay_one(
    app: AppHandle,
    state: State<'_, AppState>,
    group: Option<String>,
    name: String,
) -> Result<Option<u32>, String> {
    latency::test_one(Some(&app), &state, group.as_deref().unwrap_or("节点选择"), &name).await
}

#[tauri::command]
fn profiles_list(state: State<AppState>) -> Vec<Profile> {
    state.profiles.lock().unwrap().clone()
}

async fn fetch_subscription(url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "订阅 URL 无效")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none()
        || !parsed.username().is_empty() || parsed.password().is_some() || url.len() > 8192 {
        return Err("订阅必须为不含用户名密码的 HTTP(S) URL，且不超过 8192 字节".into());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 { return attempt.error("redirect budget exceeded"); }
            if !attempt.url().username().is_empty() || attempt.url().password().is_some()
                || (attempt.previous().iter().any(|url| url.scheme() == "https") && attempt.url().scheme() != "https") {
                return attempt.error("unsafe redirect");
            }
            attempt.follow()
        }))
        .user_agent(concat!("OTTO/", env!("CARGO_PKG_VERSION"), " (clash-meta)"))
        .build().map_err(|_| "无法创建订阅下载客户端")?;
    // Never include reqwest errors: their Display may contain subscription credentials/tokens.
    let mut response = client.get(parsed).send().await.map_err(|_| "订阅下载失败，请检查网络、证书或重定向")?;
    if !response.status().is_success() { return Err(format!("订阅返回 HTTP {}", response.status().as_u16())); }
    if response.content_length().map(|length| length > proxy::MAX_SUBSCRIPTION_BYTES as u64).unwrap_or(false) {
        return Err("订阅超过 4 MiB 下载预算".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "读取订阅失败，请检查网络")? {
        if bytes.len().checked_add(chunk.len()).filter(|size| *size <= proxy::MAX_SUBSCRIPTION_BYTES).is_none() {
            return Err("订阅超过 4 MiB 下载预算".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "订阅必须使用有效 UTF-8 编码".into())
}

fn subscription_host(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_else(|| "订阅".into())
}

/// 添加节点链接或订阅链接
#[tauri::command]
async fn profile_add(
    app: AppHandle,
    _state: State<'_, AppState>,
    link: String,
) -> Result<Profile, String> {
    let link = link.trim().to_string();
    if link.is_empty() {
        return Err("链接为空".into());
    }
    if link.len() > proxy::MAX_URI_BYTES { return Err("链接超过 16 KiB 输入预算".into()); }
    let lower = link.to_ascii_lowercase();
    let (kind, name, url, nodes, otter_links, clash_yaml) =
        if lower.starts_with("http://") || lower.starts_with("https://") {
            let body = fetch_subscription(&link).await?;
            let uris = proxy::supported_uris(&body);
            let otter_links = proxy::otter_uris(&body);
            let clash = proxy::clash_proxies(&body);
            if uris.is_empty() && otter_links.is_empty() && clash.is_empty() {
                return Err(proxy::empty_subscription_hint(&body).into());
            }
            let host = subscription_host(&link);
            let mut name = format!("{} · {} 节点", host, uris.len() + clash.len());
            if !otter_links.is_empty() {
                name.push_str(&format!(" + {} otter", otter_links.len()));
            }
            let clash_yaml = if clash.is_empty() { None } else { Some(body.clone()) };
            (
                "remote".to_string(),
                name,
                Some(link.clone()),
                uris,
                otter_links,
                clash_yaml,
            )
        } else if lower.starts_with("otter://") {
            (
                "local".to_string(),
                "Otter 节点".to_string(),
                None,
                Vec::new(),
                vec![link.clone()],
                None,
            )
        } else if lower.contains("://") {
            let node = proxy::parse_uri(&link)?;
            let name = node.name.clone();
            ("local".to_string(), name, None, vec![link.clone()], Vec::new(), None)
        } else {
            return Err(
                "无法识别：需要 http(s) 订阅链接，或 SS/VMess/Hysteria2(hy2)/TUIC/Snell/AnyTLS/VLESS/Trojan/otter 节点链接".into(),
            );
        };

    let app_handle = app.clone();
    tokio::task::spawn_blocking(move || -> Result<Profile, String> {
        let st = app_handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        let mut profiles = st.profiles.lock().unwrap().clone();
        let id = profiles.iter().map(|profile| profile.id).max().unwrap_or(0)
            .checked_add(1).ok_or("配置编号已耗尽")?.max(chrono::Utc::now().timestamp_millis());
        let profile = Profile {
            id,
            name,
            kind,
            url,
            node_count: (nodes.len() + clash_yaml.as_deref().map(|b| proxy::clash_proxies(b).len()).unwrap_or(0))
                as u32,
            updated_at: chrono::Utc::now().timestamp(),
            nodes,
            otter_links,
            clash_yaml,
        };
        profiles.push(profile.clone());
        let mut settings = st.settings();
        settings.active_profile = profile.id;
        apply_configuration(&app_handle, &st, settings, profiles, true)?;
        Ok(profile)
    })
    .await
    .map_err(|e| format!("保存配置任务中断: {e}"))?
}

/// 刷新订阅(重新下载)
#[tauri::command]
async fn profile_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<Profile, String> {
    let existing = state
        .profiles
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or("配置不存在")?;
    let Some(url) = existing.url.clone() else {
        return Err("本地节点无需刷新".into());
    };
    let expected_revision = state.settings().revision;
    let body = fetch_subscription(&url).await?;
    let uris = proxy::supported_uris(&body);
    let otter_links = proxy::otter_uris(&body);
    let clash = proxy::clash_proxies(&body);
    if uris.is_empty() && otter_links.is_empty() && clash.is_empty() {
        return Err(proxy::empty_subscription_hint(&body).into());
    }
    let mut updated = existing.clone();
    let host = subscription_host(&url);
    let mut name = format!("{} · {} 节点", host, uris.len() + clash.len());
    if !otter_links.is_empty() {
        name.push_str(&format!(" + {} otter", otter_links.len()));
    }
    updated.name = name;
    updated.node_count = (uris.len() + clash.len()) as u32;
    updated.nodes = uris;
    updated.otter_links = otter_links;
    updated.clash_yaml = if clash.is_empty() { None } else { Some(body.clone()) };
    updated.updated_at = chrono::Utc::now().timestamp();
    let app_handle = app.clone();
    tokio::task::spawn_blocking(move || -> Result<Profile, String> {
        let st = app_handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        let settings = st.settings();
        if settings.revision != expected_revision { return Err("下载期间配置已变更，请重新刷新".into()); }
        let mut profiles = st.profiles.lock().unwrap().clone();
        let slot = profiles.iter_mut().find(|profile| profile.id == id).ok_or("配置已被删除")?;
        *slot = updated.clone();
        let active = settings.active_profile == id;
        apply_configuration(&app_handle, &st, settings, profiles, active)?;
        Ok(updated)
    })
    .await
    .map_err(|e| format!("更新订阅任务中断: {e}"))?
}

#[tauri::command]
async fn profile_activate(app: AppHandle, id: i64) -> Result<(), String> {
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        let profiles = st.profiles.lock().unwrap().clone();
        if !profiles.iter().any(|profile| profile.id == id) { return Err("配置不存在".into()); }
        let mut settings = st.settings(); settings.active_profile = id;
        apply_configuration(&handle, &st, settings, profiles, true)?;
        st.push_log("info", format!("已切换配置 #{id}"));
        Ok(())
    })
    .await
    .map_err(|e| format!("切换配置任务中断: {e}"))?
}

#[tauri::command]
async fn profile_delete(app: AppHandle, id: i64) -> Result<(), String> {
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        let mut profiles = st.profiles.lock().unwrap().clone();
        if !profiles.iter().any(|profile| profile.id == id) { return Err("配置不存在".into()); }
        let mut settings = st.settings();
        if settings.active_profile == id {
            if core::status_of(&st).running { return Err("请先停止内核，再删除当前生效配置".into()); }
            settings.active_profile = 0;
        }
        settings.proxy_selections.remove(&id);
        profiles.retain(|profile| profile.id != id);
        apply_configuration(&handle, &st, settings, profiles, false)?;
        Ok(())
    })
    .await
    .map_err(|e| format!("删除配置任务中断: {e}"))?
}

/// 当前配置解析出的节点(内核未运行时也能展示; 不等待 state.mutation，启动内核期间首屏立即响应)
#[tauri::command]
fn nodes_list(state: State<AppState>) -> Result<Vec<ProxyNode>, String> {
    let settings = state.settings();
    let profile = state
        .profiles
        .lock()
        .unwrap()
        .iter()
        .find(|profile| profile.id == settings.active_profile)
        .cloned();
    match profile {
        Some(profile) => proxy::preview_nodes(&settings, &profile),
        None if settings.active_profile == 0 => Ok(Vec::new()),
        None => Err("启用的配置不存在，请到订阅页重新启用".into()),
    }
}

#[tauri::command]
async fn connections_list(state: State<'_, AppState>) -> Result<Vec<Connection>, String> {
    core::connections(&state).await
}

#[tauri::command]
async fn connection_close(state: State<'_, AppState>, id: String) -> Result<(), String> {
    core::close_connection(&state, &id).await
}

#[tauri::command]
async fn connections_close_all(state: State<'_, AppState>) -> Result<(), String> {
    core::close_all_connections(&state).await
}

#[tauri::command]
async fn rules_list(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    core::rules(&state).await
}

#[tauri::command]
fn logs_tail(state: State<AppState>, limit: usize) -> Vec<LogLine> {
    let logs = state.logs.lock().unwrap();
    let n = limit.min(logs.len());
    logs.iter().skip(logs.len() - n).cloned().collect()
}

#[tauri::command]
async fn sysproxy_set(app: AppHandle, state: State<'_, AppState>, on: bool) -> Result<(), String> {
    let intent = state.generation.load(std::sync::atomic::Ordering::SeqCst);
    let handle = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let _mutation = st.mutation.lock().unwrap();
        if st.generation.load(std::sync::atomic::Ordering::SeqCst) != intent {
            return Err(format!("{} 系统代理操作已被后续启停请求取消", core::OPERATION_CANCELLED_PREFIX));
        }
        if on && !core::status_of(&st).running { return Err("请先启动内核再接管系统代理".into()); }
        let settings = st.settings();
        if settings.sys_proxy == on {
            return core::set_system_proxy(&st, on, Some(intent));
        }
        let mut wanted = settings; wanted.sys_proxy = on;
        let profiles = st.profiles.lock().unwrap().clone();
        apply_configuration(&handle, &st, wanted, profiles, false)?;
        Ok(())
    })
    .await
    .map_err(|e| format!("系统代理任务中断: {e}"))?
}

fn score_lan_ipv4(ip: std::net::Ipv4Addr) -> i32 {
    let [a, b, ..] = ip.octets();
    // 排除回环、链路本地以及 mihomo TUN/fake-ip 网段 198.18.0.0/15。
    if ip.is_loopback() || ip.is_link_local() || (a == 198 && (b == 18 || b == 19)) {
        return -1;
    }
    if a == 192 && b == 168 {
        return 50;
    }
    if a == 10 {
        return 30;
    }
    if a == 172 && (16..=31).contains(&b) {
        return 10;
    }
    20
}

/// 本机局域网地址:优先物理网卡,虚拟网卡(172.16/12 的 TUN/WSL/docker)降权,排除 198.18/15 TUN 网段
fn local_ip() -> String {
    use std::net::Ipv4Addr;

    let default_ip = {
        let mut out = None;
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("223.5.5.5:80").is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    if let std::net::IpAddr::V4(v4) = addr.ip() {
                        if score_lan_ipv4(v4) >= 0 {
                            out = Some(v4);
                        }
                    }
                }
            }
        }
        out
    };

    let mut best: Option<(i32, Ipv4Addr)> = None;
    if let Ok(list) = if_addrs::get_if_addrs() {
        for it in list {
            if it.is_loopback() {
                continue;
            }
            if let std::net::IpAddr::V4(v4) = it.ip() {
                let mut s = score_lan_ipv4(v4);
                if s < 0 {
                    continue;
                }
                if Some(v4) == default_ip {
                    s += 5;
                }
                if best.map(|(bs, _)| s > bs).unwrap_or(true) {
                    best = Some((s, v4));
                }
            }
        }
    }
    if let Some((_, ip)) = best {
        return ip.to_string();
    }
    default_ip.map(|i| i.to_string()).unwrap_or_else(|| "127.0.0.1".to_string())
}

#[tauri::command]
fn lan_ip() -> String {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static CACHE: OnceLock<Mutex<Option<(Instant, String)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap();
        if let Some((at, ip)) = guard.as_ref() {
            if at.elapsed() < Duration::from_secs(10) {
                return ip.clone();
            }
        }
    }
    let ip = local_ip();
    *cache.lock().unwrap() = Some((Instant::now(), ip.clone()));
    ip
}

#[tauri::command]
fn app_info(state: State<AppState>) -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "work_dir": state.work.display().to_string(),
        "core": core::core_path(&state).map(|p| p.display().to_string()),
        "core_version": core::status_of(&state).version,
    })
}

#[tauri::command]
fn core_version(state: State<AppState>) -> Option<String> {
    core::status_of(&state).version
}

#[tauri::command]
fn core_path_info(state: State<AppState>) -> Option<String> {
    core::core_path(&state).map(|p| p.display().to_string())
}

/// 托盘图标与菜单(仅桌面)
#[cfg(desktop)]
fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItemBuilder::with_id("show", "显示主界面").build(app)?;
    let start = MenuItemBuilder::with_id("start", "启动内核").build(app)?;
    let stop = MenuItemBuilder::with_id("stop", "停止内核").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "退出 OTTO").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&show, &start, &stop, &quit])
        .build()?;

    let mut builder = TrayIconBuilder::with_id("tray-main")
        .tooltip("OTTO")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            match event.id.as_ref() {
                "show" => show_window(app),
                "start" => {
                    let handle = app.clone();
                    let intent = core::begin_start_intent(&handle.state::<AppState>());
                    std::thread::spawn(move || {
                        let st = handle.state::<AppState>();
                        if let Err(e) = core::start_with_intent(&handle, &st, intent) {
                            st.push_log("error", format!("托盘启动内核失败: {e}"));
                        }
                    });
                }
                "stop" => {
                    let handle = app.clone();
                    std::thread::spawn(move || {
                        let st = handle.state::<AppState>();
                        core::stop(&st);
                        let _ = handle.emit("core://status", core::status_of(&st));
                        let _ = handle.emit("otter://status", otter::status_of(&st));
                    });
                }
                "quit" => {
                    let st = app.state::<AppState>();
                    core::stop(&st);
                    app.exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(desktop)]
fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// 判定应用启动时是否应自动在后台拉起内核。
/// 仅在已有生效配置且内核存在时自动启动；Android 开启 TUN 且尚未取得系统 VPN 授权时跳过，
/// 避免首次打开即意外弹出系统授权框或刷错误提示。
fn should_autostart_core(
    active_profile: i64,
    has_active_profile: bool,
    has_core: bool,
    is_android: bool,
    tun: bool,
    has_vpn_permission: bool,
) -> bool {
    if active_profile == 0 || !has_active_profile || !has_core {
        return false;
    }
    if is_android && tun && !has_vpn_permission {
        return false;
    }
    true
}

// 桌面(main.rs)与移动端(lib 入口)共用同一套 Builder:
//   Windows/Linux/macOS: main.rs -> otto_lib::run()
//   Android/iOS: tauri::mobile_entry_point 直接调用 run()
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(move |app| {
            // 移动端:数据目录由 Tauri 提供(Android /data/data/<pkg>/files);桌面端保持 %APPDATA%\OTTO
            #[cfg(mobile)]
            {
                let d = app.path().app_data_dir().unwrap_or_else(|_| crate::state::app_dir());
                crate::state::set_app_dir(d);
            }
            let state = AppState::new().map_err(std::io::Error::other)?;
            app.manage(state);

            let st = app.state::<AppState>();
            let _ = std::fs::create_dir_all(&st.work);
            let _ = std::fs::create_dir_all(&st.dir.clone());
            st.push_log("info", "OTTO 已启动");
            let cfg = st.active_profile();
            let has_active_profile = cfg.is_some();
            if let Some(p) = cfg {
                st.push_log("info", format!("当前配置:{} · {} 节点", p.name, p.node_count));
            }
            // 看门狗:内核退出自动重启
            core::spawn_watchdog(app.handle().clone());

            // Otter starts only with an explicit core lifecycle intent; imports never spawn a tunnel.

            // 开机自启:路径可能已变(移动/版本升级),每次启动重写一次
            let launch_settings = app.state::<AppState>().settings();
            if launch_settings.autostart {
                let _ = autostart::set(true);
            }

            // 桌面专属:关闭窗口 → 收进托盘,不退出进程;并提供托盘图标
            #[cfg(desktop)]
            {
                if let Some(win) = app.get_webview_window("main") {
                    let w = win.clone();
                    win.on_window_event(move |e| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                            api.prevent_close();
                            let _ = w.hide();
                        }
                    });
                }
                setup_tray(app.handle())?;
            }

            // 已有激活配置且内核已就绪时，应用启动后后台自动拉起内核并按保存设置应用系统代理或 TUN。
            let has_core = core::core_path(&st).is_some();
            let has_vpn_perm = if cfg!(target_os = "android") && launch_settings.tun {
                vpn::has_permission()
            } else {
                true
            };
            if should_autostart_core(
                launch_settings.active_profile,
                has_active_profile,
                has_core,
                cfg!(target_os = "android"),
                launch_settings.tun,
                has_vpn_perm,
            ) {
                let handle = app.handle().clone();
                let intent = core::begin_start_intent(&st);
                std::thread::spawn(move || {
                    let st = handle.state::<AppState>();
                    match core::start_with_intent(&handle, &st, intent) {
                        Ok(_) => {
                            let h = handle.clone();
                            tauri::async_runtime::spawn(async move {
                                let st = h.state::<AppState>();
                                if core::status_of(&st).running {
                                    let _ = core::fetch_version(&st).await;
                                }
                            });
                        }
                        Err(e) => {
                            if !core::is_cancelled_error(&e) {
                                st.push_log("warning", format!("启动时自动拉起内核失败: {e}"));
                            }
                        }
                    }
                });
            } else {
                // 后台探测内核版本,避免首屏等待
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let st = handle.state::<AppState>();
                    if core::status_of(&st).running {
                        let _ = core::fetch_version(&st).await;
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            core_status,
            core_start,
            core_stop,
            core_restart,
            core_snapshot,
            settings_get,
            settings_set,
            proxies_list,
            proxy_select,
            proxy_delay,
            proxy_delay_one,
            profiles_list,
            profile_add,
            profile_refresh,
            profile_activate,
            profile_delete,
            nodes_list,
            connections_list,
            connection_close,
            connections_close_all,
            rules_list,
            logs_tail,
            sysproxy_set,
            vpn_consent,
            lan_ip,
            app_info,
            core_version,
            core_path_info,
            otter_status,
            otter_exe
        ])
        .build(tauri::generate_context!())
        .expect("error while running OTTO");

    // 退出时确保内核子进程一并结束,避免残留 mihomo 占用端口
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            let st = handle.state::<AppState>();
            let _ = otter::stop(handle, &st);
            let _ = core::stop(&st);
        }
    });
}

#[cfg(test)]
mod lib_tests {
    use super::{score_lan_ipv4, should_autostart_core};
    use std::net::Ipv4Addr;

    #[test]
    fn lan_ip_scorer_excludes_tun_fake_ip_and_loopback() {
        assert_eq!(score_lan_ipv4(Ipv4Addr::new(198, 18, 0, 1)), -1);
        assert_eq!(score_lan_ipv4(Ipv4Addr::new(198, 19, 255, 254)), -1);
        assert_eq!(score_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)), -1);
        assert_eq!(score_lan_ipv4(Ipv4Addr::new(169, 254, 1, 2)), -1);
        assert!(score_lan_ipv4(Ipv4Addr::new(192, 168, 1, 50)) > score_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(score_lan_ipv4(Ipv4Addr::new(172, 16, 0, 5)) > 0);
    }

    #[test]
    fn autostart_policy_skips_fresh_install_missing_core_and_unconsented_android_vpn() {
        assert!(!should_autostart_core(0, false, true, false, false, true));
        assert!(!should_autostart_core(0, true, true, false, false, true));
        assert!(!should_autostart_core(42, false, true, false, false, true));
        assert!(!should_autostart_core(42, true, false, false, false, true));
        assert!(should_autostart_core(42, true, true, false, false, true));
        assert!(should_autostart_core(42, true, true, false, true, true));
        // Android: tun=true without prior VPN consent must not auto-start; once granted or tun=false it may.
        assert!(!should_autostart_core(42, true, true, true, true, false));
        assert!(should_autostart_core(42, true, true, true, true, true));
        assert!(should_autostart_core(42, true, true, true, false, false));
    }
}