//! TUN startup checks. These helpers never elevate, create adapters, or modify routes.
use std::time::Duration;

pub const STARTUP_SETTLE: Duration = Duration::from_millis(960);
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);

/// Validate before stopping an existing core or persisting a TUN setting.
pub fn preflight(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    return require_elevation(enabled, process_is_elevated);
    #[cfg(not(windows))]
    { let _ = enabled; Ok(()) }
}

fn require_elevation(enabled: bool, query: impl FnOnce() -> std::io::Result<bool>) -> Result<(), String> {
    if !enabled { return Ok(()); }
    match query() {
        Ok(true) => Ok(()),
        Ok(false) => Err("TUN 需要管理员权限。请退出 OTTO，右键 OTTO 选择“以管理员身份运行”后重试；也可关闭 TUN 使用系统代理。".into()),
        Err(error) => Err(format!("无法检查 TUN 管理员权限: {error}；未更改当前内核与设置")),
    }
}

#[cfg(windows)]
fn process_is_elevated() -> std::io::Result<bool> {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(token: Handle, class: u32, info: *mut c_void, length: u32, returned: *mut u32) -> i32;
    }
    struct Token(Handle);
    impl Drop for Token {
        fn drop(&mut self) { unsafe { CloseHandle(self.0); } }
    }
    let mut token = std::ptr::null_mut();
    // TOKEN_QUERY; querying the current token does not show UAC or request privileges.
    if unsafe { OpenProcessToken(GetCurrentProcess(), 0x0008, &mut token) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let token = Token(token);
    let mut elevated = 0u32;
    let mut returned = 0u32;
    // TokenElevation (20) returns a TOKEN_ELEVATION containing one DWORD.
    if unsafe { GetTokenInformation(token.0, 20, (&mut elevated as *mut u32).cast(),
        std::mem::size_of::<u32>() as u32, &mut returned) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if returned != std::mem::size_of::<u32>() as u32 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unexpected TOKEN_ELEVATION size"));
    }
    Ok(elevated != 0)
}

/// Startup needs the actual child listener event even when the user chose silent logging.
/// The controller restores the requested level after TUN has been verified.
pub fn startup_log_level(requested: &str, tun_required: bool) -> &str {
    if tun_required && !matches!(requested, "debug" | "info") { "info" } else { requested }
}

#[derive(Debug)]
pub struct StartupReadiness {
    tun_required: bool,
    tun_ready: bool,
    api_ready: bool,
    failure: Option<String>,
    fatal_line: Option<String>,
}

impl StartupReadiness {
    pub fn new(tun_required: bool) -> Self {
        Self {
            tun_required,
            tun_ready: false,
            api_ready: false,
            failure: None,
            fatal_line: None,
        }
    }

    /// Consume only this spawned child's output, never the shared history or another core.
    pub fn observe(&mut self, line: &str) {
        if line.contains("level=fatal") || (line.contains("level=error") && self.fatal_line.is_none()) {
            self.fatal_line = Some(line.trim().to_string());
        }
        if line.contains("RESTful API listening at:") {
            self.api_ready = true;
        }
        if !self.tun_required {
            return;
        }
        if let Some((_, detail)) = line.split_once("Start TUN listening error:") {
            if self.failure.is_none() {
                self.failure = Some(format!(
                    "TUN 启动失败: {}。请检查管理员权限、虚拟网卡驱动及其他 VPN 占用",
                    detail.trim()
                ));
            }
        } else if line.contains("[TUN] Tun adapter listening at:") {
            self.tun_ready = true;
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.fatal_line.clone()
    }

    pub fn check(&self, elapsed: Duration) -> Result<bool, String> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        if !self.tun_required {
            if self.api_ready || elapsed >= STARTUP_SETTLE {
                return Ok(true);
            }
            return Ok(false);
        }
        if self.tun_ready && (self.api_ready || elapsed >= STARTUP_SETTLE) {
            return Ok(true);
        }
        if elapsed >= STARTUP_TIMEOUT {
            return Err("TUN 启动超时：15 秒内未确认虚拟网卡就绪；内核进程存活不代表 TUN 已启动。请查看日志中的网卡、权限或驱动错误".into());
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_tun_does_not_query_or_require_admin() {
        require_elevation(false, || panic!("disabled TUN must not query the token")).unwrap();
    }

    #[test]
    fn non_elevated_tun_is_rejected_before_side_effects() {
        let error = require_elevation(true, || Ok(false)).unwrap_err();
        assert!(error.contains("以管理员身份运行"));
        require_elevation(true, || Ok(true)).unwrap();
    }

    #[test]
    fn token_query_failure_is_visible() {
        let error = require_elevation(true, || Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "token denied"))).unwrap_err();
        assert!(error.contains("token denied"));
    }

    #[test]
    fn live_core_and_configured_tun_are_not_listener_readiness() {
        let mut startup = StartupReadiness::new(true);
        startup.observe(r#"level=info msg="Mixed(http+socks) proxy listening at: 127.0.0.1:7890""#);
        startup.observe(r#"level=info msg="RESTful API listening at: 127.0.0.1:9090""#);
        startup.observe(r#"level=info msg="TUN configured enable=true""#);
        assert!(!startup.check(STARTUP_SETTLE).unwrap());
        assert!(startup.check(STARTUP_TIMEOUT).unwrap_err().contains("未确认虚拟网卡就绪"));
    }

    #[test]
    fn child_tun_listener_event_confirms_startup() {
        let mut startup = StartupReadiness::new(true);
        startup.observe(r#"level=info msg="[TUN] Tun adapter listening at: Meta([198.18.0.1/30], mtu: 9000)""#);
        assert!(!startup.check(Duration::ZERO).unwrap());
        assert!(startup.check(STARTUP_SETTLE).unwrap());
    }

    #[test]
    fn nonfatal_mihomo_tun_failure_fails_otto_startup() {
        let mut startup = StartupReadiness::new(true);
        startup.observe(r#"level=error msg="Start TUN listening error: configure tun interface: Access is denied.""#);
        let error = startup.check(Duration::ZERO).unwrap_err();
        assert!(error.contains("Access is denied"));
        // A later informational line cannot erase a failed initialization.
        startup.observe(r#"level=info msg="[TUN] Tun adapter listening at: Meta""#);
        assert!(startup.check(STARTUP_SETTLE).is_err());
    }

    #[test]
    fn non_tun_start_keeps_existing_settle_behavior() {
        let mut startup = StartupReadiness::new(false);
        startup.observe("Start TUN listening error: unrelated stale output");
        assert!(!startup.check(Duration::ZERO).unwrap());
        assert!(startup.check(STARTUP_SETTLE).unwrap());
    }

    #[test]
    fn non_tun_start_becomes_ready_immediately_on_api_listener() {
        let mut startup = StartupReadiness::new(false);
        startup.observe(r#"level=info msg="RESTful API listening at: 127.0.0.1:9090""#);
        assert!(startup.check(Duration::ZERO).unwrap());
    }

    #[test]
    fn tun_start_becomes_ready_immediately_when_both_tun_and_api_listen() {
        let mut startup = StartupReadiness::new(true);
        startup.observe(r#"level=info msg="RESTful API listening at: 127.0.0.1:9090""#);
        assert!(!startup.check(Duration::ZERO).unwrap());
        startup.observe(r#"level=info msg="[TUN] Tun adapter listening at: OTTO([198.18.0.1/30], mtu: 9000)""#);
        assert!(startup.check(Duration::ZERO).unwrap());
    }

    #[test]
    fn startup_readiness_captures_last_fatal_line() {
        let mut startup = StartupReadiness::new(false);
        startup.observe(r#"level=error msg="minor warning""#);
        assert!(startup.last_error().unwrap().contains("minor warning"));
        startup.observe(r#"level=fatal msg="Parse config error: invalid yaml""#);
        assert!(startup.last_error().unwrap().contains("Parse config error"));
    }

    #[test]
    fn restricted_log_levels_temporarily_allow_tun_listener_confirmation() {
        for level in ["warning", "error", "silent"] {
            assert_eq!(startup_log_level(level, true), "info");
            assert_eq!(startup_log_level(level, false), level);
        }
        assert_eq!(startup_log_level("debug", true), "debug");
        assert_eq!(startup_log_level("info", true), "info");
    }

    #[cfg(windows)]
    #[test]
    fn current_process_elevation_query_is_read_only_and_succeeds() {
        let _ = process_is_elevated().unwrap();
    }
}
