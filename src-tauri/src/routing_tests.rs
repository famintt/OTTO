//! Uses only loopback fixtures and an isolated work directory. Never changes OS proxy or TUN.
use crate::proxy::{build_config_checked, build_config_checked_with_bypass, OtterBypass};
use crate::model::Settings;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn headers(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    let mut byte = [0];
    while bytes.len() < 16384 {
        if stream.read(&mut byte)? == 0 {
            break;
        }
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

struct Fixture {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Fixture {
    fn start(marker: &'static str) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut requests = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Health checks can overlap a routed request to this same proxy.
                        requests.push(std::thread::spawn(move || {
                        // Windows accepted sockets inherit the nonblocking listener mode.
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                        stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
                        let Ok(request) = headers(&mut stream) else { return };
                        if request.starts_with("CONNECT ") {
                            if stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").is_err() { return; }
                            if headers(&mut stream).is_err() { return; }
                        }
                        let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{marker}", marker.len());
                        let _ = stream.write_all(response.as_bytes());
                        }));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("loopback fixture failed: {error}"),
                }
            }
            for request in requests {
                request.join().unwrap();
            }
        });
        Self {
            port,
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

struct IsolatedCore {
    directory: PathBuf,
    child: Option<Child>,
}
impl Drop for IsolatedCore {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
fn http(port: u16, method: &str, path: &str, body: &str) -> std::io::Result<(u16, String)> {
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let authority = path
        .strip_prefix("http://")
        .and_then(|url| url.split('/').next())
        .unwrap_or("127.0.0.1");
    write!(stream, "{method} {path} HTTP/1.0\r\nHost: {authority}\r\nAuthorization: Bearer isolated-routing-fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| std::io::Error::other("incomplete HTTP fixture response"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| std::io::Error::other("invalid HTTP fixture status"))?;
    Ok((status, body.to_owned()))
}
fn encode(value: &str) -> String {
    value.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

#[test]
fn real_mihomo_generated_config_starts_offline_and_global_follows_selected_node() {
    use std::os::windows::process::CommandExt;
    let a = Fixture::start("proxy-A");
    let b = Fixture::start("proxy-B");
    let origin = Fixture::start("DIRECT-origin");
    let mixed = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let control = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let settings = Settings {
        mixed_port: mixed.local_addr().unwrap().port(),
        ctl_port: control.local_addr().unwrap().port(),
        ctl_secret: "isolated-routing-fixture".into(),
        mode: "global".into(),
        active_profile: 7,
        test_url: format!("http://127.0.0.1:{}/health", origin.port),
        proxy_selections: [(7, "http-A".to_owned())].into_iter().collect(),
        ..Settings::default()
    };
    let proxies = [
        serde_yaml::to_value(
            serde_json::json!({"name":"http-A","type":"http","server":"127.0.0.1","port":a.port}),
        )
        .unwrap(),
        serde_yaml::to_value(
            serde_json::json!({"name":"http-B","type":"http","server":"127.0.0.1","port":b.port}),
        )
        .unwrap(),
    ];
    let config = build_config_checked(&settings, &[], &proxies, &[], None).unwrap();
    let mut config: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
    config["dns"]["enable"] = false.into();
    // Any accidental GeoIP dependency must fail locally, without an external download.
    config["geox-url"] = serde_yaml::to_value(serde_json::json!({"mmdb":"http://127.0.0.1:9/blocked","geoip":"http://127.0.0.1:9/blocked"})).unwrap();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut core = IsolatedCore {
        directory: std::env::temp_dir()
            .join(format!("otto-routing-{}-{unique}", std::process::id())),
        child: None,
    };
    std::fs::create_dir_all(&core.directory).unwrap();
    let path = core.directory.join("config.yaml");
    std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    let log = std::fs::File::create(core.directory.join("core.log")).unwrap();
    let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/mihomo.exe");
    assert!(exe.is_file(), "real mihomo binary is required");
    drop((mixed, control));
    core.child = Some(
        Command::new(exe)
            .args(["-d"])
            .arg(&core.directory)
            .arg("-f")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    loop {
        assert!(
            core.child.as_mut().unwrap().try_wait().unwrap().is_none(),
            "generated config failed: {}",
            std::fs::read_to_string(core.directory.join("core.log")).unwrap()
        );
        if let Ok((200, _)) = http(settings.ctl_port, "GET", "/version", "") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "isolated controller did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, group) = http(settings.ctl_port, "GET", "/proxies/GLOBAL", "").unwrap();
    assert_eq!(status, 200);
    let group: serde_json::Value = serde_json::from_str(&group).unwrap();
    assert_eq!(
        group["now"], "节点选择",
        "GLOBAL must use the app-owned selector"
    );
    let target = format!("http://127.0.0.1:{}/through-global", origin.port);
    assert_eq!(
        http(settings.mixed_port, "GET", &target, "").unwrap_or_else(|error| panic!(
            "global request failed: {error}; {}",
            std::fs::read_to_string(core.directory.join("core.log")).unwrap()
        )),
        (200, "proxy-A".into()),
        "{}",
        std::fs::read_to_string(core.directory.join("core.log")).unwrap()
    );
    let selector = format!("/proxies/{}", encode("节点选择"));
    assert_eq!(
        http(settings.ctl_port, "PUT", &selector, r#"{"name":"http-B"}"#)
            .unwrap()
            .0,
        204
    );
    assert_eq!(
        http(settings.mixed_port, "GET", &target, "").unwrap(),
        (200, "proxy-B".into())
    );
    assert_eq!(
        http(settings.ctl_port, "PATCH", "/configs", r#"{"mode":"rule"}"#)
            .unwrap()
            .0,
        204
    );
    assert_eq!(
        http(settings.mixed_port, "GET", &target, "").unwrap(),
        (200, "DIRECT-origin".into())
    );
    assert_eq!(
        http(
            settings.ctl_port,
            "PATCH",
            "/configs",
            r#"{"mode":"global"}"#
        )
        .unwrap()
        .0,
        204
    );
    assert_eq!(
        http(settings.mixed_port, "GET", &target, "").unwrap(),
        (200, "proxy-B".into())
    );
    let (status, config) = http(settings.ctl_port, "GET", "/configs", "").unwrap();
    assert_eq!(status, 200);
    let config: serde_json::Value = serde_json::from_str(&config).unwrap();
    assert_eq!(config["mixed-port"], settings.mixed_port);
    assert_eq!(config["tun"]["enable"], false);
    assert_eq!(
        http(
            settings.ctl_port,
            "PATCH",
            "/configs",
            r#"{"log-level":"silent"}"#
        )
        .unwrap()
        .0,
        204
    );
    let (_, config) = http(settings.ctl_port, "GET", "/configs", "").unwrap();
    let config: serde_json::Value = serde_json::from_str(&config).unwrap();
    assert_eq!(config["log-level"], "silent");
    assert!(!core.directory.join("Country.mmdb").exists());
    assert!(!std::fs::read_to_string(core.directory.join("core.log"))
        .unwrap()
        .contains("start download"));
}

#[test]
fn real_mihomo_validates_desktop_tun_otter_bypass_config() {
    use std::os::windows::process::CommandExt;
    let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/mihomo.exe");
    assert!(exe.is_file(), "real mihomo binary is required");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "otto-tun-otter-validate-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let bypass = OtterBypass {
        process_names: vec!["otter-client.exe".into(), "custom-otter.exe".into()],
        domains: vec!["otter.example.com".into()],
        ipv4s: vec!["203.0.113.10".parse().unwrap(), "198.51.100.20".parse().unwrap()],
        ipv6s: vec!["2001:db8::10".parse().unwrap()],
    };
    for mode in ["rule", "global"] {
        for ipv6 in [false, true] {
            let settings = Settings {
                tun: true,
                ipv6,
                mode: mode.into(),
                ctl_secret: "0123456789abcdef".into(),
                ..Settings::default()
            };
            let yaml = build_config_checked_with_bypass(
                &settings,
                &[],
                &[],
                &[("KR-DANDAN-otter".into(), 17800)],
                None,
                &bypass,
            )
            .unwrap();
            let cfg_path = dir.join(format!("config-{mode}-v6-{ipv6}.yaml"));
            std::fs::write(&cfg_path, &yaml).unwrap();
            let out = Command::new(&exe)
                .args(["-t", "-d"])
                .arg(&dir)
                .arg("-f")
                .arg(&cfg_path)
                .stdin(Stdio::null())
                .creation_flags(0x0800_0000)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "mihomo -t rejected TUN+Otter config (mode={mode}, ipv6={ipv6}):\nstdout: {}\nstderr: {}\nyaml:\n{yaml}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );

            // Also validate Android tun_fd config (stack: gvisor, find-process-mode: off, sniffer, dns-hijack)
            let android_yaml = build_config_checked(
                &settings,
                &[],
                &[],
                &[("KR-DANDAN-otter".into(), 17800)],
                Some(57),
            )
            .unwrap();
            let android_cfg_path = dir.join(format!("android-{mode}-v6-{ipv6}.yaml"));
            std::fs::write(&android_cfg_path, &android_yaml).unwrap();
            let android_out = Command::new(&exe)
                .args(["-t", "-d"])
                .arg(&dir)
                .arg("-f")
                .arg(&android_cfg_path)
                .stdin(Stdio::null())
                .creation_flags(0x0800_0000)
                .output()
                .unwrap();
            assert!(
                android_out.status.success(),
                "mihomo -t rejected Android tun_fd config (mode={mode}, ipv6={ipv6}):\nstdout: {}\nstderr: {}\nyaml:\n{android_yaml}",
                String::from_utf8_lossy(&android_out.stdout),
                String::from_utf8_lossy(&android_out.stderr),
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
