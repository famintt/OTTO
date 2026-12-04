//! Pure lifecycle decisions. Tests run without Tauri, a process, or OS networking.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const MAX_RESTARTS: u32 = 5;
pub const STABLE_UPTIME: Duration = Duration::from_secs(20);
pub const CONFIG_VALIDATION_TIMEOUT: Duration = Duration::from_secs(15);
pub const VALIDATION_POLL_INTERVAL: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationCheck { Continue, Cancelled, TimedOut }

pub fn validation_check(generation: &AtomicU64, expected: u64, elapsed: Duration) -> ValidationCheck {
    if !is_current(generation, expected) { ValidationCheck::Cancelled }
    else if elapsed >= CONFIG_VALIDATION_TIMEOUT { ValidationCheck::TimedOut }
    else { ValidationCheck::Continue }
}

/// Publish intent before waiting for the lifecycle mutex so an in-progress start can stop.
pub fn next_generation(generation: &AtomicU64) -> u64 {
    loop {
        let previous = generation.load(Ordering::SeqCst);
        if let Some(next) = claim_restart(generation, previous) { return next; }
    }
}

pub fn is_current(generation: &AtomicU64, expected: u64) -> bool {
    generation.load(Ordering::SeqCst) == expected
}

/// A takeover may only target the live process owned by the caller's current intent.
pub fn proxy_target_port(generation: &AtomicU64, expected: u64, runtime_generation: u64, running: bool, stop_requested: bool, port: u16) -> Option<u16> {
    (is_current(generation, expected) && runtime_generation == expected && running && !stop_requested && port != 0).then_some(port)
}

/// A delayed retry may claim a new process generation only while its old intent is current.
pub fn claim_restart(generation: &AtomicU64, expected: u64) -> Option<u64> {
    let next = expected.wrapping_add(1).max(1);
    generation.compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| next)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPlan {
    pub attempts: u32,
    pub delay: Duration,
}

pub fn restart_plan(attempts: u32, uptime: Duration) -> Option<RestartPlan> {
    let attempts = if uptime >= STABLE_UPTIME { 0 } else { attempts };
    (attempts < MAX_RESTARTS).then(|| RestartPlan {
        attempts: attempts + 1,
        delay: Duration::from_secs(1u64 << attempts.min(4)),
    })
}

/// Immutable authentication/address pair taken only from a live runtime.
#[derive(Clone, PartialEq, Eq)]
pub struct ControllerSession {
    pub generation: u64,
    pub port: u16,
    pub secret: String,
    pub pid: u32,
}

impl ControllerSession {
    pub fn new(generation: u64, port: u16, secret: String, pid: u32) -> Result<Self, String> {
        if generation == 0 || port == 0 || pid == 0 {
            return Err("内核控制会话尚未就绪".into());
        }
        Ok(Self { generation, port, secret, pid })
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier, Mutex};

    #[test]
    fn validation_deadline_is_bounded_and_stop_takes_priority() {
        let generation = AtomicU64::new(7);
        assert_eq!(validation_check(&generation, 7, CONFIG_VALIDATION_TIMEOUT - Duration::from_millis(1)), ValidationCheck::Continue);
        assert_eq!(validation_check(&generation, 7, CONFIG_VALIDATION_TIMEOUT), ValidationCheck::TimedOut);
        next_generation(&generation);
        assert_eq!(validation_check(&generation, 7, CONFIG_VALIDATION_TIMEOUT), ValidationCheck::Cancelled);
        assert_eq!(VALIDATION_POLL_INTERVAL, Duration::from_millis(40));
    }

    #[test]
    fn queued_start_keeps_its_original_intent_after_stop() {
        let generation = Arc::new(AtomicU64::new(7));
        let mutation = Arc::new(Mutex::new(()));
        let held = mutation.lock().unwrap();
        let queued = next_generation(&generation);
        let started = {
            let generation = Arc::clone(&generation);
            let mutation = Arc::clone(&mutation);
            std::thread::spawn(move || {
                let _mutation = mutation.lock().unwrap();
                is_current(&generation, queued)
            })
        };
        let stopped = next_generation(&generation);
        drop(held);
        assert!(!started.join().unwrap());
        assert!(is_current(&generation, stopped));
    }

    #[test]
    fn io_failure_does_not_allow_rollback_to_override_a_later_stop() {
        let generation = AtomicU64::new(7);
        let applied = claim_restart(&generation, 7).unwrap();
        let stopped = next_generation(&generation);
        assert_eq!(claim_restart(&generation, applied), None);
        assert!(is_current(&generation, stopped));
        let later_start = next_generation(&generation);
        assert_eq!(claim_restart(&generation, applied), None);
        assert!(is_current(&generation, later_start));
    }

    #[test]
    fn system_proxy_requires_live_matching_runtime_port() {
        let generation = AtomicU64::new(7);
        assert_eq!(proxy_target_port(&generation, 7, 7, true, false, 7891), Some(7891));
        for (runtime, running, stopping, port) in [(6, true, false, 7891), (7, false, false, 7891), (7, true, true, 7891), (7, true, false, 0)] {
            assert_eq!(proxy_target_port(&generation, 7, runtime, running, stopping, port), None);
        }
    }

    #[test]
    fn stopping_cancels_pending_system_proxy_takeover() {
        let generation = AtomicU64::new(7);
        let stopped = next_generation(&generation);
        assert_eq!(proxy_target_port(&generation, 7, 7, true, false, 7891), None);
        assert_eq!(proxy_target_port(&generation, stopped, 7, true, false, 7891), None);
        assert_eq!(proxy_target_port(&generation, stopped, stopped, false, true, 7891), None);
    }

    #[test]
    fn stopping_cancels_every_backoff_stage() {
        for attempts in 0..MAX_RESTARTS {
            let generation = AtomicU64::new(0);
            let delayed = next_generation(&generation);
            assert_eq!(restart_plan(attempts, Duration::ZERO).unwrap().delay.as_secs(), 1 << attempts);
            next_generation(&generation);
            assert!(!is_current(&generation, delayed));
            assert_eq!(claim_restart(&generation, delayed), None);
        }
    }

    #[test]
    fn manual_start_supersedes_a_delayed_restart() {
        let generation = AtomicU64::new(0);
        let old = next_generation(&generation);
        let manual = next_generation(&generation);
        assert_eq!(claim_restart(&generation, old), None);
        assert!(is_current(&generation, manual));
    }

    #[test]
    fn stop_during_configuration_preparation_cannot_be_overridden() {
        let generation = AtomicU64::new(7);
        let prepared_at = generation.load(Ordering::SeqCst);
        let stop = next_generation(&generation);
        assert_eq!(claim_restart(&generation, prepared_at), None);
        assert!(is_current(&generation, stop));
    }

    #[test]
    fn generation_wraparound_never_uses_the_uninitialized_token() {
        let generation = AtomicU64::new(u64::MAX);
        assert_eq!(next_generation(&generation), 1);
        assert_eq!(claim_restart(&generation, 1), Some(2));
        assert_eq!(claim_restart(&generation, 0), None);
    }

    #[test]
    fn retry_gets_a_new_process_generation() {
        let generation = AtomicU64::new(9);
        assert_eq!(claim_restart(&generation, 9), Some(10));
        assert!(!is_current(&generation, 9));
        assert!(is_current(&generation, 10));
        assert_eq!(claim_restart(&generation, 9), None);
    }

    #[test]
    fn stop_published_while_start_holds_lock_prevents_registration() {
        let generation = Arc::new(AtomicU64::new(0));
        let registered = Arc::new(Mutex::new(false));
        let ready = Arc::new(Barrier::new(2));
        let stopped = Arc::new(Barrier::new(2));
        let token = next_generation(&generation);
        let start = {
            let generation = Arc::clone(&generation);
            let registered = Arc::clone(&registered);
            let ready = Arc::clone(&ready);
            let stopped = Arc::clone(&stopped);
            std::thread::spawn(move || {
                let mut slot = registered.lock().unwrap();
                ready.wait();
                stopped.wait();
                if is_current(&generation, token) { *slot = true; }
            })
        };
        ready.wait();
        next_generation(&generation);
        stopped.wait();
        start.join().unwrap();
        assert!(!*registered.lock().unwrap());
    }

    #[test]
    fn stable_uptime_resets_budget_for_more_than_six_cycles() {
        let mut attempts = 0;
        for _ in 0..8 {
            let plan = restart_plan(attempts, STABLE_UPTIME).unwrap();
            assert_eq!(plan.attempts, 1);
            assert_eq!(plan.delay.as_secs(), 1);
            attempts = plan.attempts;
        }
    }

    #[test]
    fn short_crashes_exhaust_exactly_five_retries() {
        let mut attempts = 0;
        for expected in 1..=MAX_RESTARTS {
            let plan = restart_plan(attempts, Duration::from_secs(19)).unwrap();
            assert_eq!(plan.attempts, expected);
            attempts = plan.attempts;
        }
        assert!(restart_plan(attempts, Duration::from_secs(19)).is_none());
        assert_eq!(restart_plan(attempts, Duration::from_secs(20)).unwrap().attempts, 1);
    }

    #[test]
    fn controller_uses_actual_port_and_runtime_secret() {
        let session = ControllerSession::new(7, 9091, "running-secret".into(), 123).unwrap();
        assert_eq!(session.url("/proxies/OTTO"), "http://127.0.0.1:9091/proxies/OTTO");
        assert_eq!(session.secret, "running-secret");
        assert!(ControllerSession::new(7, 0, "secret".into(), 123).is_err());
    }

    #[test]
    fn session_changes_reject_old_results_even_when_port_is_reused() {
        let session = ControllerSession::new(7, 9091, "old".into(), 123).unwrap();
        for current in [
            ControllerSession::new(8, 9091, "old".into(), 123).unwrap(),
            ControllerSession::new(7, 9092, "old".into(), 123).unwrap(),
            ControllerSession::new(7, 9091, "new".into(), 123).unwrap(),
            ControllerSession::new(7, 9091, "old".into(), 124).unwrap(),
        ] { assert!(session != current); }
    }
}
