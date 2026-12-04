
mod autostart;
mod core;
mod model;
mod otter;
#[cfg(target_os = "android")]
mod otter_android;
mod proxy;
mod state;
mod sysproxy;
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

/// 让 otter 实例与「当前配置里夹带的 otter 节点」保持一致
fn apply_otter(app: &AppHandle, state: &AppState) {
    let links = state.active_otter_links();
    if links.is_empty() {
        if otter::status_of(state).running {
            otter::stop(app, state);
        }
        return;
    }
    // 桌面端需要 otter-client 可执行文件;Android 走官方 JNI 库,不需要
    #[cfg(not(target_os = "android"))]
    if otter::exe_path(state).is_none() {
        state.push_log("warning", "未找到 otter-client.exe,otter 节点不可用");
        return;
    }
    match otter::start_all(app, state, &links) {
        Ok(s) => state.push_log(
            "info",
            format!("Otter 已就绪:{} 个节点(本地 SOCKS {})", s.count, s.socks_port),
        ),
        Err(e) => state.push_log("warning", format!("Otter 启动失败: {e}")),
    }
}

#[tauri::command]
fn core_start(app: AppHandle, state: State<AppState>) -> Result<CoreStatus, String> {
    core::start(&app, &state)
}

#[tauri::command]
fn core_stop(app: AppHandle, state: State<AppState>) -> CoreStatus {
    let st = core::stop(&state);
    let _ = app.emit("core://status", st.clone());
    st
}

#[tauri::command]
fn core_restart(app: AppHandle, state: State<AppState>) -> Result<CoreStatus, String> {
    core::stop(&state);
    let st = core::start(&app, &state)?;
    let _ = app.emit("core://status", st.clone());
    Ok(st)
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
fn settings_set(
    app: AppHandle,
    state: State<AppState>,
    settings: Settings,
) -> Result<Settings, String> {
    let old = state.settings();
    {
        let mut cur = state.settings.lock().unwrap();
        let secret = cur.ctl_secret.clone();
        *cur = settings;
        if cur.ctl_secret.is_empty() {
            cur.ctl_secret = secret;
        }
    }
    state.save_settings();
    let s = state.settings();
    if old.autostart != s.autostart {
        if let Err(e) = autostart::set(s.autostart) {
            state.push_log("error", format!("开机自启设置失败: {e}"));
        } else {
            state.push_log("info", if s.autostart { "已开启开机自启" } else { "已关闭开机自启" });
        }
    }
    let _ = app.emit("core://settings", s.clone());
    // 影响内核的字段变化 → 重载内核配置
    let net_changed = old.mixed_port != s.mixed_port
        || old.ctl_port != s.ctl_port
        || old.allow_lan != s.allow_lan
        || old.ipv6 != s.ipv6
        || old.mode != s.mode
        || old.tun != s.tun
        || old.log_level != s.log_level
        || old.test_url != s.test_url;
    if net_changed && core::status_of(&state).running {
        reload_core(&app, &state);
    }
    Ok(s)
}

fn reload_core(app: &AppHandle, state: &AppState) {
    if !core::status_of(state).running {
        return;
    }
    core::stop(state);
    match core::start(app, state) {
        Ok(st) => {
            let _ = app.emit("core://status", st);
        }
        Err(e) => {
            state.push_log("error", format!("重载内核失败: {e}"));
            let _ = app.emit("core://status", core::status_of(state));
        }
    }
}

#[tauri::command]
async fn proxies_list(state: State<'_, AppState>) -> Result<Vec<ProxyNode>, String> {
    core::proxies(&state).await.or_else(|_| Ok(Vec::new()))
}

#[tauri::command]
async fn proxy_select(
    state: State<'_, AppState>,
    group: String,
    name: String,
) -> Result<(), String> {
    core::select_proxy(&state, &group, &name).await
}

#[tauri::command]
async fn proxy_delay(
    state: State<'_, AppState>,
    group: Option<String>,
) -> Result<Vec<ProxyNode>, String> {
    let group = group.unwrap_or_else(|| "节点选择".to_string());
    let list = core::proxies(&state).await.unwrap_or_default();
    let names: Vec<String> = list
        .iter()
        .filter(|n| n.group == group && n.name != "DIRECT")
        .map(|n| n.name.clone())
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for name in names {
        let delay = core::delay_test(&state, &name).await;
        out.push(ProxyNode {
            name,
            kind: String::new(),
            group: group.clone(),
            delay,
            selected: false,
        });
    }
    Ok(out)
}

#[tauri::command]
fn profiles_list(state: State<AppState>) -> Vec<Profile> {
    state.profiles.lock().unwrap().clone()
}

async fn fetch_subscription(url: &str) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .user_agent("OTTO/1.0 (clash-meta)")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("订阅下载失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("订阅返回 {}", resp.status()));
    }
    resp.text().await.map_err(|e| e.to_string())
}

/// 添加节点链接或订阅链接
#[tauri::command]
async fn profile_add(
    app: AppHandle,
    state: State<'_, AppState>,
    link: String,
) -> Result<Profile, String> {
    let link = link.trim().to_string();
    if link.is_empty() {
        return Err("链接为空".into());
    }
    let lower = link.to_ascii_lowercase();
    let (kind, name, url, nodes, otter_links, clash_yaml) =
        if lower.starts_with("http://") || lower.starts_with("https://") {
            let body = fetch_subscription(&link).await?;
            let uris = proxy::supported_uris(&body);
            let otter_links = proxy::otter_uris(&body);
            let clash = proxy::clash_proxies(&body);
            if uris.is_empty() && otter_links.is_empty() && clash.is_empty() {
                let hint = if body.contains("\"outbounds\"") || body.contains("\"type\":\"selector\"") {
                    "这份是 sing-box 格式,请在订阅链接后加 ?format=clash 再导入"
                } else if body.trim_start().starts_with('{') {
                    "返回的是 JSON,不是节点列表;请确认链接是订阅地址(带 token)"
                } else {
                    "订阅里没有可识别的节点(tuic/snell/anytls/vless/trojan、otter,或 Clash 配置的 proxies 列表)"
                };
                return Err(hint.to_string());
            }
            let host = link.split('/').nth(2).unwrap_or("订阅").to_string();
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
                "无法识别:需要 http(s) 订阅链接,或 tuic/snell/anytls/vless/trojan/otter 节点链接".into(),
            );
        };

    let profile = Profile {
        id: chrono::Utc::now().timestamp_millis(),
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
    {
        let mut list = state.profiles.lock().unwrap();
        list.push(profile.clone());
    }
    state.save_profiles();
    // 新配置自动生效
    {
        let mut s = state.settings.lock().unwrap();
        s.active_profile = profile.id;
    }
    state.save_settings();
    // 订阅里夹带 otter 节点时,先把二级内核拉起来,内核才能把它编进分组
    apply_otter(&app, &state);
    reload_core(&app, &state);
    Ok(profile)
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
    let body = fetch_subscription(&url).await?;
    let uris = proxy::supported_uris(&body);
    let otter_links = proxy::otter_uris(&body);
    let clash = proxy::clash_proxies(&body);
    if uris.is_empty() && otter_links.is_empty() && clash.is_empty() {
        return Err("订阅里没有可识别的节点".into());
    }
    let mut updated = existing.clone();
    let host = url.split('/').nth(2).unwrap_or("订阅").to_string();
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
    {
        let mut list = state.profiles.lock().unwrap();
        if let Some(slot) = list.iter_mut().find(|p| p.id == id) {
            *slot = updated.clone();
        }
    }
    state.save_profiles();
    if state.settings().active_profile == id {
        apply_otter(&app, &state);
    }
    reload_core(&app, &state);
    Ok(updated)
}

#[tauri::command]
fn profile_activate(app: AppHandle, state: State<AppState>, id: i64) -> Result<(), String> {
    {
        let list = state.profiles.lock().unwrap();
        if !list.iter().any(|p| p.id == id) {
            return Err("配置不存在".into());
        }
    }
    state.settings.lock().unwrap().active_profile = id;
    state.save_settings();
    state.push_log("info", format!("已切换配置 #{id}"));
    apply_otter(&app, &state);
    reload_core(&app, &state);
    Ok(())
}

#[tauri::command]
fn profile_delete(app: AppHandle, state: State<AppState>, id: i64) -> Result<(), String> {
    {
        let mut list = state.profiles.lock().unwrap();
        list.retain(|p| p.id != id);
    }
    state.save_profiles();
    let mut clear = false;
    {
        let mut s = state.settings.lock().unwrap();
        if s.active_profile == id {
            s.active_profile = 0;
            clear = true;
        }
    }
    if clear {
        state.save_settings();
        apply_otter(&app, &state);
        reload_core(&app, &state);
    }
    Ok(())
}

/// 当前配置解析出的节点(内核未运行时也能展示)
#[tauri::command]
fn nodes_list(state: State<AppState>) -> Vec<ProxyNode> {
    let mut out: Vec<ProxyNode> = state
        .active_nodes()
        .iter()
        .map(|n| ProxyNode {
            name: n.name.clone(),
            kind: proxy::node_kind(n),
            group: "节点选择".to_string(),
            delay: None,
            selected: false,
        })
        .collect();
    // otter 走二级内核桥接,mihomo 没起来时也要能在节点页看到
    for (name, _port) in otter::socks_list(&state) {
        out.push(ProxyNode {
            name,
            kind: "Socks5".to_string(),
            group: "节点选择".to_string(),
            delay: None,
            selected: false,
        });
    }
    out
}

#[tauri::command]
async fn connections_list(state: State<'_, AppState>) -> Result<Vec<Connection>, String> {
    Ok(core::connections(&state).await.unwrap_or_default())
}

#[tauri::command]
async fn rules_list(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    Ok(core::rules(&state).await.unwrap_or_default())
}

#[tauri::command]
fn logs_tail(state: State<AppState>, limit: usize) -> Vec<LogLine> {
    let logs = state.logs.lock().unwrap();
    let n = limit.min(logs.len());
    logs.iter().skip(logs.len() - n).cloned().collect()
}

#[tauri::command]
fn sysproxy_set(state: State<AppState>, on: bool) -> Result<(), String> {
    let mixed = {
        let eff = state.runtime.lock().unwrap().mixed_port;
        if eff != 0 { eff } else { state.settings().mixed_port }
    };
    if on {
        sysproxy::enable(mixed)
    } else {
        sysproxy::disable()
    }
}

/// 本机局域网地址:优先物理网卡,虚拟网卡(172.16/12 的 TUN/WSL/docker)降权
fn local_ip() -> String {
    use std::net::Ipv4Addr;

    let default_ip = {
        let mut out = None;
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("223.5.5.5:80").is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    if let std::net::IpAddr::V4(v4) = addr.ip() {
                        out = Some(v4);
                    }
                }
            }
        }
        out
    };

    fn score(ip: Ipv4Addr) -> i32 {
        let [a, b, ..] = ip.octets();
        if ip.is_loopback() || ip.is_link_local() {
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

    let mut best: Option<(i32, Ipv4Addr)> = None;
    if let Ok(list) = if_addrs::get_if_addrs() {
        for it in list {
            if it.is_loopback() {
                continue;
            }
            if let std::net::IpAddr::V4(v4) = it.ip() {
                let mut s = score(v4);
                if Some(v4) == default_ip {
                    s += 5;
                }
                if s < 0 {
                    continue;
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
    local_ip()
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
            let st = app.state::<AppState>();
            match event.id.as_ref() {
                "show" => show_window(app),
                "start" => {
                    if let Err(e) = core::start(app, &st) {
                        st.push_log("error", format!("托盘启动内核失败: {e}"));
                    }
                }
                "stop" => {
                    core::stop(&st);
                    let _ = app.emit("core://status", core::status_of(&st));
                }
                "quit" => {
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
            app.manage(AppState::new());

            let st = app.state::<AppState>();
            let _ = std::fs::create_dir_all(&st.work);
            let _ = std::fs::create_dir_all(&st.dir.clone());
            st.push_log("info", "OTTO 已启动");
            let cfg = st.active_profile();
            if let Some(p) = cfg {
                st.push_log("info", format!("当前配置:{} · {} 节点", p.name, p.node_count));
            }
            drop(st);

            // 看门狗:内核退出自动重启
            core::spawn_watchdog(app.handle().clone());

            // 手填链接或当前配置里夹带 otter 节点:开机后自动把二级内核拉起来
            let otter_links = app.state::<AppState>().active_otter_links();
            if !otter_links.is_empty() {
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    let st = h.state::<AppState>();
                    if otter::exe_path(&st).is_some() {
                        match otter::start_all(&h, &st, &otter_links) {
                            Ok(s) => st.push_log(
                                "info",
                                format!("Otter 已自动启动:{} 个节点(本地 SOCKS {})", s.count, s.socks_port),
                            ),
                            Err(e) => st.push_log("warning", format!("Otter 自动启动失败: {e}")),
                        }
                    } else {
                        st.push_log("warning", "未找到 otter-client.exe,otter 节点不可用");
                    }
                });
            }

            // 开机自启:路径可能已变(移动/版本升级),每次启动重写一次
            if app.state::<AppState>().settings().autostart {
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

            // 后台探测内核版本,避免首屏等待
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let st = handle.state::<AppState>();
                if core::status_of(&st).running {
                    let _ = core::fetch_version(&st).await;
                }
            });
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
            profiles_list,
            profile_add,
            profile_refresh,
            profile_activate,
            profile_delete,
            nodes_list,
            connections_list,
            rules_list,
            logs_tail,
            sysproxy_set,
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