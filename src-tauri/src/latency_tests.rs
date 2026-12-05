//! Offline integration regressions using the repository's real Windows mihomo.
//! No application directories, environment variables, system proxy, or external
//! network are used. Each process is scoped to a unique temporary work directory.
#![cfg(windows)]

use crate::model::{Profile, ProxyNode, Settings};
use crate::state::{AppState, OtterRuntime, Runtime};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SELECT_GROUP: &str = "节点选择";
const AUTO_GROUP: &str = "自动选择";
const GENERATION: u64 = 71;
const RUNTIME_GENERATION: u64 = 29;

#[derive(Clone, Copy)]
enum Reply {
    NoContent,
    Disconnect,
}

struct HttpProxy {
    port: u16,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    inflight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    lines: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

// Count a complete HTTP probe, after any CONNECT handshake, until its delayed
// response becomes available. The guard also decrements on a failure or unwind.
struct Inflight(Arc<AtomicUsize>);

impl Drop for Inflight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn read_headers(stream: &mut TcpStream, stop: &AtomicBool) -> Option<String> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 1024];
    while !stop.load(Ordering::SeqCst) && bytes.len() < 16 * 1024 {
        match stream.read(&mut buffer) {
            Ok(0) => return None,
            Ok(count) => {
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    return String::from_utf8(bytes).ok();
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return None,
        }
    }
    None
}

impl HttpProxy {
    fn start(delay: Duration, reply: Reply) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let inflight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (pending, maximum) = (inflight.clone(), peak.clone());
        let lines = Arc::new(Mutex::new(Vec::new()));
        let (stopped, seen, captured) = (stop.clone(), requests.clone(), lines.clone());
        let thread = std::thread::spawn(move || {
            let mut workers = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let (stop, seen, captured) =
                            (stopped.clone(), seen.clone(), captured.clone());
                        let (pending, maximum) = (pending.clone(), maximum.clone());
                        workers.push(std::thread::spawn(move || {
                            stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
                            stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
                            let Some(mut headers) = read_headers(&mut stream, &stop) else { return };
                            let first = headers.lines().next().unwrap_or("").to_string();
                            captured.lock().unwrap().push(first.clone());
                            if first.starts_with("CONNECT ") {
                                if !first.starts_with("CONNECT 127.0.0.1:") { return; }
                                if stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").is_err() { return; }
                                let Some(next) = read_headers(&mut stream, &stop) else { return };
                                headers = next;
                                captured.lock().unwrap().push(headers.lines().next().unwrap_or("").into());
                            }
                            let request = headers.lines().next().unwrap_or("");
                            if !request.starts_with("GET ") && !request.starts_with("HEAD ") { return; }
                            let active = pending.fetch_add(1, Ordering::SeqCst) + 1;
                            maximum.fetch_max(active, Ordering::SeqCst);
                            let pending = Inflight(pending);
                            seen.fetch_add(1, Ordering::SeqCst);
                            let until = Instant::now() + delay;
                            while Instant::now() < until && !stop.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            drop(pending);
                            if !stop.load(Ordering::SeqCst) && matches!(reply, Reply::NoContent) {
                                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                            }
                        }));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("fixture accept failed: {error}"),
                }
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Self {
            port,
            stop,
            requests,
            inflight,
            peak,
            lines,
            thread: Some(thread),
        }
    }

    fn received(&self) -> bool {
        self.requests.load(Ordering::SeqCst) > 0
    }

    fn assert_local_requests(&self, target_port: u16) {
        let lines = self.lines.lock().unwrap();
        assert!(
            !lines.is_empty(),
            "real mihomo never contacted the local proxy"
        );
        let absolute = format!("http://127.0.0.1:{target_port}/generate_204?");
        let tunnel = format!("CONNECT 127.0.0.1:{target_port} ");
        let mut probes = 0;
        for line in lines.iter() {
            if let Some(target) = line
                .strip_prefix("GET ")
                .or_else(|| line.strip_prefix("HEAD "))
            {
                assert!(
                    target.starts_with(&absolute) || target.starts_with("/generate_204?"),
                    "unexpected proxy request: {line}"
                );
                assert!(
                    line.contains("fixture=a%2Bb%2Fc%3F%25%23&check=1"),
                    "test URL query was not preserved: {line}"
                );
                probes += 1;
            } else {
                assert!(
                    line.starts_with(&tunnel),
                    "unexpected CONNECT target: {line}"
                );
            }
        }
        assert!(probes > 0, "real mihomo did not send an HTTP probe");
    }
}

impl Drop for HttpProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() && !std::thread::panicking() {
                panic!("local HTTP proxy fixture panicked");
            }
        }
    }
}

struct TestState {
    state: AppState,
    target: TcpListener,
    settings_before: serde_json::Value,
    profiles_before: serde_json::Value,
    document_before: Vec<u8>,
    work_before: Vec<PathBuf>,
}

fn directory_entries(path: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    entries
}

impl TestState {
    fn new(nodes: &[(&str, u16)]) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "otto-latency-regression-{}-{unique}",
            std::process::id()
        ));
        let work = dir.join("独立 work with spaces");
        std::fs::create_dir_all(work.join("existing directory")).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/mihomo.exe");
        assert!(
            source.is_file(),
            "real mihomo fixture is required: {}",
            source.display()
        );
        let destination = work.join("mihomo.exe");
        if std::fs::hard_link(&source, &destination).is_err() {
            std::fs::copy(&source, &destination).unwrap();
        }
        std::fs::write(work.join("config.yaml"), b"main runtime config sentinel").unwrap();
        std::fs::write(work.join("cache.db"), b"main runtime cache sentinel").unwrap();
        std::fs::write(
            work.join("existing directory/keep.txt"),
            b"preserve existing work",
        )
        .unwrap();
        let target = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let target_port = target.local_addr().unwrap().port();
        let mut settings = Settings {
            revision: 12,
            active_profile: 47,
            ctl_port: 45117,
            mixed_port: 45118,
            ctl_secret: "main settings token must stay unchanged".into(),
            test_url: format!(
                "http://127.0.0.1:{target_port}/generate_204?fixture=a%2Bb%2Fc%3F%25%23&check=1"
            ),
            ..Settings::default()
        };
        if let Some((name, _)) = nodes.first() {
            settings
                .proxy_selections
                .insert(settings.active_profile, (*name).into());
        }
        let proxies: Vec<_> = nodes
            .iter()
            .map(|(name, port)| {
                serde_json::json!({
                    "name": name, "type": "http", "server": "127.0.0.1", "port": port
                })
            })
            .collect();
        let profile = Profile {
            id: settings.active_profile,
            name: "isolated local latency fixture".into(),
            kind: "clash".into(),
            url: None,
            node_count: nodes.len() as u32,
            updated_at: 0,
            nodes: Vec::new(),
            otter_links: Vec::new(),
            clash_yaml: Some(
                serde_yaml::to_string(&serde_json::json!({"proxies": proxies})).unwrap(),
            ),
        };
        let state = AppState {
            dir,
            work,
            mutation: Mutex::new(()),
            lifecycle: Mutex::new(()),
            generation: AtomicU64::new(GENERATION),
            settings: Mutex::new(settings),
            logs: Mutex::new(VecDeque::new()),
            runtime: Mutex::new(Runtime {
                stop_requested: true,
                generation: RUNTIME_GENERATION,
                ctl_port: 45119,
                ctl_secret: "stopped main runtime token".into(),
                restarts: 3,
                error: Some("stopped runtime sentinel".into()),
                ..Runtime::default()
            }),
            profiles: Mutex::new(vec![profile]),
            otter: Mutex::new(OtterRuntime::default()),
        };
        assert_eq!(
            crate::core::core_path(&state),
            Some(state.work.join("mihomo.exe")),
            "regression must use its isolated copy of mihomo"
        );
        state
            .persist_document(&state.settings(), &state.profiles.lock().unwrap())
            .unwrap();
        let document_before = std::fs::read(state.dir.join(crate::storage::DOCUMENT_NAME)).unwrap();
        let settings_before = serde_json::to_value(state.settings()).unwrap();
        let profiles_before = serde_json::to_value(&*state.profiles.lock().unwrap()).unwrap();
        let work_before = directory_entries(&state.work);
        Self {
            state,
            target,
            settings_before,
            profiles_before,
            document_before,
            work_before,
        }
    }

    fn assert_saved_unchanged(&self) {
        assert_eq!(
            serde_json::to_value(self.state.settings()).unwrap(),
            self.settings_before
        );
        assert_eq!(
            serde_json::to_value(&*self.state.profiles.lock().unwrap()).unwrap(),
            self.profiles_before
        );
        assert_eq!(
            std::fs::read(self.state.dir.join(crate::storage::DOCUMENT_NAME)).unwrap(),
            self.document_before
        );
    }

    fn assert_main_unchanged(&self) {
        self.assert_saved_unchanged();
        let runtime = self.state.runtime.lock().unwrap();
        assert!(runtime.child.is_none(), "latency started the main core");
        assert!(runtime.stop_requested);
        assert_eq!(runtime.generation, RUNTIME_GENERATION);
        assert_eq!(runtime.restarts, 3);
        assert_eq!(runtime.ctl_port, 45119);
        assert_eq!(runtime.ctl_secret, "stopped main runtime token");
        assert_eq!(runtime.error.as_deref(), Some("stopped runtime sentinel"));
        assert_eq!(runtime.mixed_port, 0);
        assert!(runtime.pid.is_none() && runtime.started.is_none() && runtime.version.is_none());
        assert!(!runtime.vpn_active);
        assert_eq!(
            (
                runtime.started_ts,
                runtime.up_total,
                runtime.down_total,
                runtime.up_speed,
                runtime.down_speed
            ),
            (0, 0, 0, 0, 0)
        );
        assert!(runtime.last_sample.is_none());
        assert!(self.state.otter.lock().unwrap().instances.is_empty());
    }

    fn assert_work_unchanged(&self) {
        assert_eq!(
            directory_entries(&self.state.work),
            self.work_before,
            "temporary latency directory leaked"
        );
        assert_eq!(
            std::fs::read(self.state.work.join("config.yaml")).unwrap(),
            b"main runtime config sentinel"
        );
        assert_eq!(
            std::fs::read(self.state.work.join("cache.db")).unwrap(),
            b"main runtime cache sentinel"
        );
        assert_eq!(
            std::fs::read(self.state.work.join("existing directory/keep.txt")).unwrap(),
            b"preserve existing work"
        );
    }
}

impl Drop for TestState {
    fn drop(&mut self) {
        // Failure cleanup is limited to this test's copied executable. Assertions
        // run before this fallback, so killing a leaked child cannot hide a bug.
        if let Ok(processes) = observed_processes(&self.state.work.join("mihomo.exe")) {
            for process in processes {
                process.terminate_if_alive();
            }
        }
        let _ = std::fs::remove_dir_all(&self.state.dir);
    }
}

mod process {
    use super::*;
    use std::ffi::c_void;
    type Handle = *mut c_void;

    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        executable: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut Entry) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut Entry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn QueryFullProcessImageNameW(
            process: Handle,
            flags: u32,
            path: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn TerminateProcess(process: Handle, code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub(super) struct ObservedProcess(Handle, pub(super) u32);

    impl ObservedProcess {
        pub(super) fn assert_exited(&self) {
            assert_eq!(
                unsafe { WaitForSingleObject(self.0, 1000) },
                0,
                "mihomo process {} was not reaped",
                self.1
            );
        }

        pub(super) fn terminate_if_alive(&self) {
            unsafe {
                if WaitForSingleObject(self.0, 0) == 258 {
                    TerminateProcess(self.0, 1);
                    WaitForSingleObject(self.0, 2000);
                }
            }
        }
    }

    impl Drop for ObservedProcess {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub(super) fn observed_processes(executable: &Path) -> std::io::Result<Vec<ObservedProcess>> {
        let expected = std::fs::canonicalize(executable)?;
        let snapshot = unsafe { CreateToolhelp32Snapshot(2, 0) };
        if snapshot as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let snapshot = ObservedProcess(snapshot, 0);
        let mut entry: Entry = unsafe { std::mem::zeroed() };
        entry.size = std::mem::size_of::<Entry>() as u32;
        let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) } != 0;
        let mut processes = Vec::new();
        while more {
            if entry.parent == std::process::id() {
                let handle = unsafe { OpenProcess(0x0010_1001, 0, entry.pid) };
                if !handle.is_null() {
                    let process = ObservedProcess(handle, entry.pid);
                    let mut path = vec![0u16; 32768];
                    let mut length = path.len() as u32;
                    if unsafe {
                        QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut length)
                    } != 0
                    {
                        let path =
                            PathBuf::from(String::from_utf16_lossy(&path[..length as usize]));
                        if std::fs::canonicalize(path).ok().as_ref() == Some(&expected) {
                            processes.push(process);
                        }
                    }
                }
            }
            more = unsafe { Process32NextW(snapshot.0, &mut entry) } != 0;
        }
        Ok(processes)
    }
}

use process::{observed_processes, ObservedProcess};

// Test-local serialization also makes a plain cargo test safe: production permits
// one user-triggered batch at a time through its global operation guard.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Observation {
    directory: PathBuf,
    processes: Vec<ObservedProcess>,
    controller_port: u16,
}

impl Observation {
    fn capture(context: &TestState) -> Self {
        let directories: Vec<_> = directory_entries(&context.state.work)
            .into_iter()
            .filter(|path| {
                path.is_dir()
                    && path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("latency-")
            })
            .collect();
        assert_eq!(
            directories.len(),
            1,
            "expected one private latency worker directory"
        );
        let directory = directories[0].clone();
        let config: serde_yaml::Value =
            serde_yaml::from_slice(&std::fs::read(directory.join("config.yaml")).unwrap()).unwrap();
        assert_eq!(config["mixed-port"].as_u64(), Some(0));
        assert_eq!(config["dns"]["enable"].as_bool(), Some(false));
        assert_ne!(config["tun"]["enable"].as_bool(), Some(true));
        assert_eq!(config["allow-lan"].as_bool(), Some(false));
        assert_eq!(config["profile"]["store-selected"].as_bool(), Some(false));
        assert_eq!(config["profile"]["store-fake-ip"].as_bool(), Some(false));
        assert_ne!(
            config["secret"].as_str(),
            Some(context.state.settings().ctl_secret.as_str())
        );
        let controller = config["external-controller"].as_str().unwrap();
        assert!(controller.starts_with("127.0.0.1:"));
        let controller_port = controller.rsplit(':').next().unwrap().parse().unwrap();
        let processes = observed_processes(&context.state.work.join("mihomo.exe")).unwrap();
        assert_eq!(
            processes.len(),
            1,
            "expected the real child mihomo process from this work directory"
        );
        Self {
            directory,
            processes,
            controller_port,
        }
    }

    fn assert_reclaimed(&self, context: &TestState) {
        for process in &self.processes {
            process.assert_exited();
        }
        assert!(
            !self.directory.exists(),
            "latency worker directory still exists: {}",
            self.directory.display()
        );
        assert!(
            TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], self.controller_port)),
                Duration::from_millis(150)
            )
            .is_err(),
            "worker controller still accepts connections"
        );
        assert!(
            observed_processes(&context.state.work.join("mihomo.exe"))
                .unwrap()
                .is_empty(),
            "an additional child process leaked"
        );
        context.assert_work_unchanged();
    }
}

async fn observe_during<F>(
    context: &TestState,
    proxy: &HttpProxy,
    mut operation: std::pin::Pin<&mut F>,
) -> Observation
where
    F: std::future::Future<Output = Result<Vec<ProxyNode>, String>>,
{
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            tokio::select! {
                biased;
                result = operation.as_mut() => panic!("latency returned before the real proxy received a probe: {result:?}; raw proxy requests: {:?}", proxy.lines.lock().unwrap()),
                _ = tokio::time::sleep(Duration::from_millis(10)) => {
                    if proxy.received() { return Observation::capture(context); }
                }
            }
        }
    }).await.expect("real mihomo did not issue a local probe within 15 seconds")
}

fn assert_leaf_results(nodes: &[ProxyNode], group: &str, names: &[&str]) {
    let mut actual: Vec<_> = nodes.iter().map(|node| node.name.as_str()).collect();
    let mut expected = names.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        actual, expected,
        "results must contain each requested leaf exactly once"
    );
    assert!(nodes
        .iter()
        .all(|node| node.group == group && node.kind.eq_ignore_ascii_case("http")));
    assert!(nodes
        .iter()
        .all(|node| node.selectable == (group == SELECT_GROUP)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_stopped_core_special_names_and_requested_group() {
    let _serial = SERIAL.lock().await;
    let proxy = HttpProxy::start(Duration::from_millis(180), Reply::NoContent);
    let names = [
        "中文 节点",
        "香港 / path",
        "问号?百分号%加号+井号#",
        "空 格 / ?%+#",
    ];
    let entries: Vec<_> = names.iter().map(|name| (*name, proxy.port)).collect();
    let context = TestState::new(&entries);
    // Real /proxies repeats every leaf in these two groups; each response must
    // still contain only the requested group's probeable leaves.
    for group in [SELECT_GROUP, AUTO_GROUP] {
        proxy.requests.store(0, Ordering::SeqCst);
        let mut operation = Box::pin(super::test(None, &context.state, group));
        let observed = observe_during(&context, &proxy, operation.as_mut()).await;
        let nodes = tokio::time::timeout(Duration::from_secs(12), operation.as_mut())
            .await
            .unwrap()
            .unwrap();
        assert_leaf_results(&nodes, group, &names);
        assert!(
            nodes
                .iter()
                .all(|node| node.delay.is_some_and(|delay| delay > 0)),
            "each special name must receive a real nonzero delay: {nodes:?}"
        );
        if group == SELECT_GROUP {
            assert!(
                nodes
                    .iter()
                    .find(|node| node.name == names[0])
                    .unwrap()
                    .selected
            );
        }
        observed.assert_reclaimed(&context);
        context.assert_main_unchanged();
        assert_eq!(context.state.generation.load(Ordering::SeqCst), GENERATION);
    }
    proxy.assert_local_requests(context.target.local_addr().unwrap().port());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_partial_failure_retains_success_and_failed_leaf() {
    let _serial = SERIAL.lock().await;
    let good = HttpProxy::start(Duration::from_millis(160), Reply::NoContent);
    let bad = HttpProxy::start(Duration::from_millis(30), Reply::Disconnect);
    let names = ["成功 / ?%+#", "失败 中文 空格"];
    let context = TestState::new(&[(names[0], good.port), (names[1], bad.port)]);
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    let observed = observe_during(&context, &good, operation.as_mut()).await;
    let nodes = tokio::time::timeout(Duration::from_secs(12), operation.as_mut())
        .await
        .unwrap()
        .unwrap();
    assert_leaf_results(&nodes, SELECT_GROUP, &names);
    assert!(nodes
        .iter()
        .find(|node| node.name == names[0])
        .unwrap()
        .delay
        .is_some_and(|delay| delay > 0));
    assert_eq!(
        nodes
            .iter()
            .find(|node| node.name == names[1])
            .unwrap()
            .delay,
        None
    );
    assert!(bad.received(), "failed leaf was not actually probed");
    good.assert_local_requests(context.target.local_addr().unwrap().port());
    bad.assert_local_requests(context.target.local_addr().unwrap().port());
    observed.assert_reclaimed(&context);
    context.assert_main_unchanged();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_all_failed_returns_explicit_error_and_reclaims_worker() {
    let _serial = SERIAL.lock().await;
    let bad = HttpProxy::start(Duration::from_millis(180), Reply::Disconnect);
    let context = TestState::new(&[("失败 A / ?%+#", bad.port), ("失败 B 中文", bad.port)]);
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    let observed = observe_during(&context, &bad, operation.as_mut()).await;
    let error = tokio::time::timeout(Duration::from_secs(12), operation.as_mut())
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        error.contains("所有节点延迟测试均失败"),
        "unexpected all-failed error: {error}"
    );
    bad.assert_local_requests(context.target.local_addr().unwrap().port());
    observed.assert_reclaimed(&context);
    context.assert_main_unchanged();
}

async fn assert_change_cancels(revision: bool) {
    let proxy = HttpProxy::start(Duration::from_secs(15), Reply::NoContent);
    let mut context = TestState::new(&[("取消中的真实节点 / ?%+#", proxy.port)]);
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    let observed = observe_during(&context, &proxy, operation.as_mut()).await;
    let began = Instant::now();
    {
        let _mutation = context.state.mutation.lock().unwrap();
        if revision {
            context.state.settings.lock().unwrap().revision += 1;
        } else {
            context.state.generation.fetch_add(1, Ordering::SeqCst);
        }
    }
    let error = tokio::time::timeout(Duration::from_secs(2), operation.as_mut())
        .await
        .expect("state change did not cancel the in-flight probe promptly")
        .unwrap_err();
    assert!(
        error.contains("配置或内核状态已变化，延迟测试已取消"),
        "unexpected cancellation error: {error}"
    );
    assert!(began.elapsed() < Duration::from_secs(2));
    drop(operation);
    if revision {
        context.settings_before["revision"] = 13.into();
    }
    assert_eq!(
        context.state.generation.load(Ordering::SeqCst),
        GENERATION + u64::from(!revision)
    );
    observed.assert_reclaimed(&context);
    context.assert_main_unchanged();
    proxy.assert_local_requests(context.target.local_addr().unwrap().port());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_configuration_revision_change_cancels_and_reclaims() {
    let _serial = SERIAL.lock().await;
    assert_change_cancels(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_start_generation_change_cancels_and_reclaims() {
    let _serial = SERIAL.lock().await;
    assert_change_cancels(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_dropped_future_reclaims_process_and_directory() {
    let _serial = SERIAL.lock().await;
    let proxy = HttpProxy::start(Duration::from_secs(15), Reply::NoContent);
    let context = TestState::new(&[("丢弃中的真实节点 / ?%+#", proxy.port)]);
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    let observed = observe_during(&context, &proxy, operation.as_mut()).await;
    drop(operation);
    observed.assert_reclaimed(&context);
    context.assert_main_unchanged();
    assert_eq!(context.state.generation.load(Ordering::SeqCst), GENERATION);
}

async fn start_live_controller_fixture(context: &TestState) -> crate::lifecycle::ControllerSession {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let directory = context
        .state
        .dir
        .join("running main controller with spaces");
    std::fs::create_dir(&directory).unwrap();
    let reservation = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = reservation.local_addr().unwrap().port();
    let profile = context.state.profiles.lock().unwrap()[0]
        .clash_yaml
        .clone()
        .unwrap();
    let profile: serde_yaml::Value = serde_yaml::from_str(&profile).unwrap();
    let names: Vec<_> = profile["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|proxy| proxy["name"].as_str().unwrap())
        .collect();
    let secret = "independent live runtime session token";
    let config = serde_json::json!({
        "mixed-port": 0, "allow-lan": false, "ipv6": false, "log-level": "silent",
        "external-controller": format!("127.0.0.1:{port}"), "secret": secret,
        "dns": {"enable": false}, "tun": {"enable": false},
        "profile": {"store-selected": false, "store-fake-ip": false},
        "proxies": profile["proxies"],
        // A URLTest group issues an initial health check at startup, before the
        // user-triggered batch; this fixture keeps only the explicit selector.
        "proxy-groups": [
            {"name": SELECT_GROUP, "type": "select", "proxies": names}
        ],
        "rules": ["MATCH,DIRECT"]
    });
    let path = directory.join("config.yaml");
    std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    let mut command = Command::new(context.state.work.join("mihomo.exe"));
    command
        .arg("-d")
        .arg(&directory)
        .arg("-f")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000);
    drop(reservation);
    let child = command.spawn().unwrap();
    {
        let mut runtime = context.state.runtime.lock().unwrap();
        runtime.pid = Some(child.id());
        runtime.child = Some(child);
        runtime.stop_requested = false;
        runtime.generation = GENERATION;
        runtime.ctl_port = port;
        runtime.ctl_secret = secret.into();
        runtime.version = Some("unchanged live runtime metadata".into());
        runtime.error = Some("unchanged live runtime diagnostic".into());
        runtime.started = Some(Instant::now());
        runtime.started_ts = 1234;
        runtime.up_total = 91;
        runtime.down_total = 92;
        runtime.up_speed = 13;
        runtime.down_speed = 14;
        runtime.last_sample = Some((Instant::now(), 91, 92));
    }
    let session = crate::core::controller_session(&context.state).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(350))
        .build()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            crate::core::ensure_session(&context.state, &session).unwrap();
            if let Ok(response) = client
                .get(session.url("/version"))
                .bearer_auth(&session.secret)
                .send()
                .await
            {
                if response.status().is_success() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("isolated live controller fixture did not become ready");
    session
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_live_controller_reuses_session_and_preserves_main_runtime() {
    let _serial = SERIAL.lock().await;
    let proxy = HttpProxy::start(Duration::from_millis(180), Reply::NoContent);
    let name = "运行中 中文 / ?%+# 节点";
    let context = TestState::new(&[(name, proxy.port)]);
    let session = start_live_controller_fixture(&context).await;
    let processes = observed_processes(&context.state.work.join("mihomo.exe")).unwrap();
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].1, session.pid);
    assert!(
        !proxy.received(),
        "fixture issued an unsolicited probe before the user test"
    );
    let metadata_before = {
        let runtime = context.state.runtime.lock().unwrap();
        (
            (
                runtime.stop_requested,
                runtime.restarts,
                runtime.vpn_active,
                runtime.mixed_port,
            ),
            (
                runtime.version.clone(),
                runtime.error.clone(),
                runtime.started,
                runtime.started_ts,
            ),
            (
                runtime.up_total,
                runtime.down_total,
                runtime.up_speed,
                runtime.down_speed,
                runtime.last_sample,
            ),
        )
    };
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            tokio::select! {
                biased;
                result = operation.as_mut() => panic!("live controller test completed before probe observation: {result:?}; raw requests: {:?}", proxy.lines.lock().unwrap()),
                _ = tokio::time::sleep(Duration::from_millis(10)) => {
                    if proxy.received() { break; }
                }
            }
        }
    }).await.unwrap();
    // Inspect while a real request is pending, so a worker created and reclaimed
    // during the call cannot slip past the post-completion assertions.
    context.assert_work_unchanged();
    let during = observed_processes(&context.state.work.join("mihomo.exe")).unwrap();
    assert_eq!(
        during.len(),
        1,
        "live latency started an additional mihomo process"
    );
    assert_eq!(during[0].1, session.pid);
    let nodes = tokio::time::timeout(Duration::from_secs(12), operation.as_mut())
        .await
        .unwrap()
        .unwrap();
    assert_leaf_results(&nodes, SELECT_GROUP, &[name]);
    assert!(nodes[0].delay.is_some_and(|delay| delay > 0));
    assert!(
        crate::core::controller_session(&context.state).unwrap() == session,
        "live controller session changed during latency testing"
    );
    {
        let mut runtime = context.state.runtime.lock().unwrap();
        assert_eq!(runtime.child.as_mut().unwrap().id(), session.pid);
        assert!(
            runtime
                .child
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_none(),
            "live main child exited"
        );
        assert_eq!(
            (
                (
                    runtime.stop_requested,
                    runtime.restarts,
                    runtime.vpn_active,
                    runtime.mixed_port
                ),
                (
                    runtime.version.clone(),
                    runtime.error.clone(),
                    runtime.started,
                    runtime.started_ts
                ),
                (
                    runtime.up_total,
                    runtime.down_total,
                    runtime.up_speed,
                    runtime.down_speed,
                    runtime.last_sample
                )
            ),
            metadata_before
        );
    }
    context.assert_saved_unchanged();
    context.assert_work_unchanged();
    assert_eq!(context.state.generation.load(Ordering::SeqCst), GENERATION);
    assert!(context.state.otter.lock().unwrap().instances.is_empty());
    proxy.assert_local_requests(context.target.local_addr().unwrap().port());
    let after = observed_processes(&context.state.work.join("mihomo.exe")).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].1, session.pid);
    let mut child = context.state.runtime.lock().unwrap().child.take().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    for process in &processes {
        process.assert_exited();
    }
    assert!(TcpStream::connect_timeout(
        &format!("127.0.0.1:{}", session.port).parse().unwrap(),
        Duration::from_millis(100)
    )
    .is_err());
    assert!(observed_processes(&context.state.work.join("mihomo.exe"))
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_probe_concurrency_is_bounded_and_not_serial() {
    let _serial = SERIAL.lock().await;
    let proxy = HttpProxy::start(Duration::from_millis(180), Reply::NoContent);
    let names: Vec<_> = (0..20)
        .map(|index| format!("并发节点 {index:02} / ?%+#"))
        .collect();
    let entries: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), proxy.port))
        .collect();
    let context = TestState::new(&entries);
    let mut operation = Box::pin(super::test(None, &context.state, SELECT_GROUP));
    let observed = observe_during(&context, &proxy, operation.as_mut()).await;
    let nodes = tokio::time::timeout(Duration::from_secs(12), operation.as_mut())
        .await
        .unwrap()
        .unwrap();
    let expected: Vec<_> = names.iter().map(String::as_str).collect();
    assert_leaf_results(&nodes, SELECT_GROUP, &expected);
    assert!(nodes
        .iter()
        .all(|node| node.delay.is_some_and(|delay| delay > 0)));
    let peak = proxy.peak.load(Ordering::SeqCst);
    eprintln!("real mihomo local proxy: 20 leaves, peak in-flight probes={peak}");
    assert!(peak > 1, "latency probes were serialized");
    // 我们自己只放 16 个探测并发;但内核可能给同一个节点额外开一条连接(组健康检查/CONNECT 回退),
    // 代理侧看到的是连接数,因此这里只断言不会出现无界并发。
    assert!(
        peak <= 32,
        "latency probes far exceeded the 16 probe limit: {peak}"
    );
    assert_eq!(proxy.inflight.load(Ordering::SeqCst), 0);
    assert!(proxy.requests.load(Ordering::SeqCst) >= 20);
    observed.assert_reclaimed(&context);
    context.assert_main_unchanged();
    proxy.assert_local_requests(context.target.local_addr().unwrap().port());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_mihomo_single_node_delay_works_stopped_and_running() {
    let _serial = SERIAL.lock().await;
    let good = HttpProxy::start(Duration::from_millis(120), Reply::NoContent);
    let bad = HttpProxy::start(Duration::from_millis(30), Reply::Disconnect);
    let context = TestState::new(&[("单测成功节点", good.port), ("单测超时节点", bad.port)]);

    // 停机模式：单测成功节点、失败节点、拒绝非叶子节点
    assert!(super::test_one(None, &context.state, SELECT_GROUP, "").await.is_err());
    assert!(super::test_one(None, &context.state, SELECT_GROUP, "DIRECT").await.is_err());
    assert!(super::test_one(None, &context.state, SELECT_GROUP, AUTO_GROUP).await.is_err());
    let ok_delay = super::test_one(None, &context.state, SELECT_GROUP, "单测成功节点")
        .await
        .unwrap();
    assert!(ok_delay.is_some_and(|d| d > 0), "expected nonzero delay, got {ok_delay:?}");
    let timeout_delay = super::test_one(None, &context.state, SELECT_GROUP, "单测超时节点")
        .await
        .unwrap();
    assert_eq!(timeout_delay, None);
    context.assert_work_unchanged();
    context.assert_main_unchanged();

    // 运行中模式：直连活动控制器，不拉起额外测速进程
    let session = start_live_controller_fixture(&context).await;
    let live_delay = super::test_one(None, &context.state, SELECT_GROUP, "单测成功节点")
        .await
        .unwrap();
    assert!(live_delay.is_some_and(|d| d > 0), "expected live nonzero delay, got {live_delay:?}");
    let live_timeout = super::test_one(None, &context.state, SELECT_GROUP, "单测超时节点")
        .await
        .unwrap();
    assert_eq!(live_timeout, None);
    assert!(super::test_one(None, &context.state, SELECT_GROUP, "DIRECT").await.is_err());
    assert!(crate::core::controller_session(&context.state).unwrap() == session);
    let mut child = context.state.runtime.lock().unwrap().child.take().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    context.assert_work_unchanged();
}
