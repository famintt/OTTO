//! Platform-independent ownership and write-ahead recovery policy.
//! Tests use only an in-memory backend; no registry, proxy, process, or network access.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lease<S> {
    pub original: S,
    pub applied: S,
    // Persisted before a platform write: either state is recoverable after a crash.
    pub pending: Option<S>,
    pub restoring: bool,
}

pub(crate) trait Backend {
    type Snapshot: Clone + Eq;

    fn load(&mut self) -> Result<Option<Lease<Self::Snapshot>>, String>;
    fn save(&mut self, lease: &Lease<Self::Snapshot>) -> Result<(), String>;
    fn clear(&mut self) -> Result<(), String>;
    fn read(&mut self) -> Result<Self::Snapshot, String>;
    // Each step must describe the complete result of one platform write.
    fn steps(
        &self,
        from: &Self::Snapshot,
        to: &Self::Snapshot,
    ) -> Result<Vec<Self::Snapshot>, String>;
    fn write(&mut self, from: &Self::Snapshot, to: &Self::Snapshot) -> Result<(), String>;
}

fn apply<B: Backend>(
    backend: &mut B,
    lease: &mut Lease<B::Snapshot>,
    target: &B::Snapshot,
) -> Result<(), String> {
    for next in backend.steps(&lease.applied, target)? {
        if next == lease.applied {
            continue;
        }
        lease.pending = Some(next.clone());
        backend.save(lease)?;
        // Recheck after persisting and immediately before changing the system.
        if backend.read()? != lease.applied {
            return Err("系统代理已被用户或其他应用修改，本次写入已取消".into());
        }
        backend.write(&lease.applied, &next)?;
        lease.applied = next;
        lease.pending = None;
        backend.save(lease)?;
    }
    Ok(())
}

/// Release only a lease whose complete current state is still ours.
/// A failed restore retains its journal so the next cleanup can retry safely.
pub(crate) fn release<B: Backend>(backend: &mut B) -> Result<(), String> {
    let Some(mut lease) = backend.load()? else {
        return Ok(());
    };
    let current = backend.read()?;
    if current != lease.applied && lease.pending.as_ref() != Some(&current) {
        // The user's later choice supersedes our lease, including its old backup.
        return backend.clear();
    }
    lease.applied = current;
    lease.pending = None;
    lease.restoring = true;
    backend.save(&lease)?;
    let original = lease.original.clone();
    apply(backend, &mut lease, &original)?;
    backend.clear()
}

/// Repeated enables keep the first snapshot; a completed release starts a new lease.
pub(crate) fn acquire<B: Backend>(
    backend: &mut B,
    target: impl FnOnce(&B::Snapshot) -> Result<B::Snapshot, String>,
) -> Result<(), String> {
    let mut saved = backend.load()?;
    if saved
        .as_ref()
        .is_some_and(|lease| lease.restoring || lease.pending.is_some())
    {
        release(backend)?;
        saved = None;
    }
    let current = backend.read()?;
    if saved.as_ref().is_some_and(|lease| lease.applied != current) {
        backend.clear()?;
        saved = None;
    }
    let desired = target(&current)?;
    let established = saved.is_some();
    let mut lease = saved.unwrap_or_else(|| Lease {
        original: current.clone(),
        applied: current,
        pending: None,
        restoring: false,
    });
    if desired == lease.applied {
        // An explicit takeover still has a lease when no system write is needed.
        // Releasing it later preserves that already-matching original exactly.
        if !established {
            backend.save(&lease)?;
        }
        return Ok(());
    }
    if let Err(error) = apply(backend, &mut lease, &desired) {
        return match release(backend) {
            Ok(()) => Err(error),
            Err(restore) => Err(format!(
                "{error}；还原系统代理失败，将保留恢复日志: {restore}"
            )),
        };
    }
    Ok(())
}

pub(crate) fn is_owned<B: Backend>(backend: &mut B) -> Result<bool, String> {
    let Some(lease) = backend.load()? else {
        return Ok(false);
    };
    Ok(!lease.restoring && lease.pending.is_none() && backend.read()? == lease.applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Snapshot = [Option<String>; 3];

    struct Fake {
        current: Snapshot,
        saved: Option<Lease<Snapshot>>,
        writes: usize,
        saves: usize,
        reads: usize,
        fail_write: Option<usize>,
        fail_after_write: bool,
        fail_save: Option<usize>,
        fail_clear: bool,
        change_on_save: Option<Snapshot>,
    }

    impl Fake {
        fn new(current: Snapshot) -> Self {
            Self {
                current,
                saved: None,
                writes: 0,
                saves: 0,
                reads: 0,
                fail_write: None,
                fail_after_write: false,
                fail_save: None,
                fail_clear: false,
                change_on_save: None,
            }
        }
    }

    impl Backend for Fake {
        type Snapshot = Snapshot;
        fn load(&mut self) -> Result<Option<Lease<Snapshot>>, String> {
            Ok(self.saved.clone())
        }
        fn save(&mut self, lease: &Lease<Snapshot>) -> Result<(), String> {
            self.saves += 1;
            if self.fail_save == Some(self.saves) {
                return Err("journal unavailable".into());
            }
            self.saved = Some(lease.clone());
            if let Some(other) = self.change_on_save.take() {
                self.current = other;
            }
            Ok(())
        }
        fn clear(&mut self) -> Result<(), String> {
            if self.fail_clear {
                return Err("journal cannot be removed".into());
            }
            self.saved = None;
            Ok(())
        }
        fn read(&mut self) -> Result<Snapshot, String> {
            self.reads += 1;
            Ok(self.current.clone())
        }
        fn steps(&self, from: &Snapshot, to: &Snapshot) -> Result<Vec<Snapshot>, String> {
            let mut current = from.clone();
            let mut steps = Vec::new();
            for index in 0..current.len() {
                if current[index] != to[index] {
                    current[index] = to[index].clone();
                    steps.push(current.clone());
                }
            }
            Ok(steps)
        }
        fn write(&mut self, from: &Snapshot, to: &Snapshot) -> Result<(), String> {
            assert!(
                self.saved.is_some(),
                "journal must precede any system write"
            );
            assert_eq!(&self.current, from);
            self.writes += 1;
            if self.fail_write == Some(self.writes) {
                if self.fail_after_write {
                    self.current = to.clone();
                }
                return Err("platform write failed".into());
            }
            self.current = to.clone();
            Ok(())
        }
    }

    fn snapshot(enable: Option<&str>, server: Option<&str>, bypass: Option<&str>) -> Snapshot {
        [
            server.map(str::to_owned),
            enable.map(str::to_owned),
            bypass.map(str::to_owned),
        ]
    }

    fn enable(backend: &mut Fake, port: u16) -> Result<(), String> {
        acquire(backend, |current| {
            let mut next = current.clone();
            next[0] = Some(format!("127.0.0.1:{port}"));
            next[1] = Some("1".into());
            Ok(next)
        })
    }

    #[test]
    fn restores_original_enabled_proxy_and_bypass() {
        let original = snapshot(Some("1"), Some("enterprise:8080"), Some("<local>"));
        let mut backend = Fake::new(original.clone());
        enable(&mut backend, 7890).unwrap();
        assert!(is_owned(&mut backend).unwrap());
        release(&mut backend).unwrap();
        assert_eq!(backend.current, original);
        assert!(backend.saved.is_none());
    }

    #[test]
    fn restores_missing_empty_and_disabled_values_exactly() {
        for enable_value in [None, Some("0"), Some("1")] {
            for server in [None, Some(""), Some("previous:8080")] {
                for bypass in [None, Some(""), Some("<local>")] {
                    let original = snapshot(enable_value, server, bypass);
                    let mut backend = Fake::new(original.clone());
                    enable(&mut backend, 7890).unwrap();
                    release(&mut backend).unwrap();
                    assert_eq!(backend.current, original);
                    assert!(backend.saved.is_none());
                }
            }
        }
    }

    #[test]
    fn repeated_enable_and_disable_are_idempotent() {
        let mut backend = Fake::new(snapshot(None, None, None));
        enable(&mut backend, 7890).unwrap();
        let writes = backend.writes;
        let saves = backend.saves;
        enable(&mut backend, 7890).unwrap();
        assert_eq!((backend.writes, backend.saves), (writes, saves));
        release(&mut backend).unwrap();
        let writes = backend.writes;
        let reads = backend.reads;
        release(&mut backend).unwrap();
        assert_eq!((backend.writes, backend.reads), (writes, reads));
    }

    #[test]
    fn already_matching_proxy_gets_a_lease_without_system_writes() {
        let original = snapshot(Some("1"), Some("127.0.0.1:7890"), Some("<local>"));
        let mut backend = Fake::new(original.clone());
        enable(&mut backend, 7890).unwrap();
        assert!(is_owned(&mut backend).unwrap());
        assert_eq!(backend.writes, 0);
        assert_eq!(backend.saved.as_ref().unwrap().original, original);
        release(&mut backend).unwrap();
        assert_eq!(backend.current, original);
        assert_eq!(backend.writes, 0);
        assert!(backend.saved.is_none());
    }

    #[test]
    fn next_takeover_uses_a_fresh_snapshot() {
        let first = snapshot(Some("1"), Some("A:80"), Some(""));
        let second = snapshot(Some("0"), Some("B:81"), None);
        let mut backend = Fake::new(first.clone());
        enable(&mut backend, 7890).unwrap();
        release(&mut backend).unwrap();
        assert_eq!(backend.current, first);
        backend.current = second.clone();
        enable(&mut backend, 7891).unwrap();
        assert_eq!(backend.saved.as_ref().unwrap().original, second);
        release(&mut backend).unwrap();
        assert_eq!(backend.current, second);
    }

    #[test]
    fn retarget_keeps_the_first_snapshot() {
        let original = snapshot(Some("1"), Some("A:80"), None);
        let mut backend = Fake::new(original.clone());
        enable(&mut backend, 7890).unwrap();
        enable(&mut backend, 7891).unwrap();
        assert_eq!(backend.saved.as_ref().unwrap().original, original);
        release(&mut backend).unwrap();
        assert_eq!(backend.current, original);
    }

    #[test]
    fn user_changes_any_field_supersede_the_whole_lease() {
        for index in 0..3 {
            let mut backend = Fake::new(snapshot(Some("0"), Some("A:80"), None));
            enable(&mut backend, 7890).unwrap();
            backend.current[index] = Some("user choice".into());
            let user = backend.current.clone();
            let writes = backend.writes;
            assert!(!is_owned(&mut backend).unwrap());
            release(&mut backend).unwrap();
            assert_eq!(backend.current, user);
            assert_eq!(backend.writes, writes);
            assert!(backend.saved.is_none());
        }
    }

    #[test]
    fn explicit_retake_after_user_edit_backs_up_the_user_choice() {
        let mut backend = Fake::new(snapshot(Some("0"), None, None));
        enable(&mut backend, 7890).unwrap();
        let user = snapshot(Some("1"), Some("user:8888"), Some("user bypass"));
        backend.current = user.clone();
        enable(&mut backend, 7891).unwrap();
        release(&mut backend).unwrap();
        assert_eq!(backend.current, user);
    }

    #[test]
    fn no_lease_never_reads_or_writes_the_system() {
        let mut backend = Fake::new(snapshot(Some("1"), Some("user:80"), None));
        release(&mut backend).unwrap();
        assert!(!is_owned(&mut backend).unwrap());
        assert_eq!((backend.reads, backend.writes), (0, 0));
    }

    #[test]
    fn journal_failure_prevents_takeover() {
        let original = snapshot(Some("1"), Some("A:80"), None);
        let mut backend = Fake::new(original.clone());
        backend.fail_save = Some(1);
        assert!(enable(&mut backend, 7890).is_err());
        assert_eq!(backend.current, original);
        assert_eq!(backend.writes, 0);
    }

    #[test]
    fn partial_takeover_failure_restores_the_original() {
        for after_write in [false, true] {
            let original = snapshot(Some("0"), Some("A:80"), Some(""));
            let mut backend = Fake::new(original.clone());
            backend.fail_write = Some(2);
            backend.fail_after_write = after_write;
            assert!(enable(&mut backend, 7890).is_err());
            assert_eq!(backend.current, original);
            assert!(backend.saved.is_none());
        }
    }

    #[test]
    fn journal_failure_after_write_still_allows_rollback() {
        let original = snapshot(Some("0"), None, None);
        let mut backend = Fake::new(original.clone());
        backend.fail_save = Some(2);
        assert!(enable(&mut backend, 7890).is_err());
        assert_eq!(backend.current, original);
        assert!(backend.saved.is_none());
    }

    #[test]
    fn failed_restore_retains_a_retryable_journal() {
        let original = snapshot(Some("0"), Some("A:80"), None);
        let mut backend = Fake::new(original.clone());
        enable(&mut backend, 7890).unwrap();
        backend.fail_write = Some(backend.writes + 2);
        backend.fail_after_write = true;
        assert!(release(&mut backend).is_err());
        assert!(backend.saved.as_ref().unwrap().restoring);
        assert!(!is_owned(&mut backend).unwrap());
        release(&mut backend).unwrap();
        assert_eq!(backend.current, original);
        assert!(backend.saved.is_none());
    }

    #[test]
    fn failed_journal_removal_retries_without_rewriting_system_values() {
        let original = snapshot(None, None, None);
        let mut backend = Fake::new(original.clone());
        enable(&mut backend, 7890).unwrap();
        backend.fail_clear = true;
        assert!(release(&mut backend).is_err());
        assert_eq!(backend.current, original);
        let writes = backend.writes;
        backend.fail_clear = false;
        release(&mut backend).unwrap();
        assert_eq!(backend.writes, writes);
        assert!(backend.saved.is_none());
    }

    #[test]
    fn changes_between_journal_and_write_cancel_takeover() {
        let mut backend = Fake::new(snapshot(Some("0"), None, None));
        let user = snapshot(Some("1"), Some("user:8888"), None);
        backend.change_on_save = Some(user.clone());
        assert!(enable(&mut backend, 7890).is_err());
        assert_eq!(backend.current, user);
        assert_eq!(backend.writes, 0);
        assert!(backend.saved.is_none());
    }
}
