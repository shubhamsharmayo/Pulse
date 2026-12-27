#![forbid(unsafe_code)]

pub mod config;
pub mod engine;
pub mod journal;
pub mod safety;
pub mod telemetry;

pub use config::{OptimizerConfig, ThrottleAction};
pub use engine::{
    CpuActionOutcome, CpuActionPlan, OptimizeReport, OptimizerEngine, RamCleanOutcome,
    RamCleanPlan, RamCleanReport, RamCleanTarget,
};
pub use journal::{JournalEntry, RestoreJournal, RestoreReport};
pub use safety::{classify_process, is_anticheat_name, is_protected_system_name, ProcessCategory};
pub use telemetry::{CpuTracker, ProcessMetric, SystemMetrics};

/// Format a byte count into a human-readable MiB / GiB string.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform_api::{
        MockPlatform, PriorityClass, ProcessKey, ProcessSnapshot, RamCleanTier, SystemMemoryInfo,
        SystemSnapshot,
    };
    use std::path::PathBuf;

    fn make_mem(total_mb: u64, avail_mb: u64) -> SystemMemoryInfo {
        let total = total_mb * 1024 * 1024;
        let avail = avail_mb * 1024 * 1024;
        SystemMemoryInfo {
            total_physical_bytes: total,
            available_physical_bytes: avail,
            used_physical_bytes: total - avail,
            system_cache_bytes: 512 * 1024 * 1024,
            commit_total_bytes: total - avail,
            commit_limit_bytes: total * 2,
            memory_load_percent: (((total - avail) * 100) / total) as u32,
        }
    }

    fn make_proc(
        pid: u32,
        name: &str,
        ws_mb: u64,
        cpu_ticks: u64,
        session_id: u32,
    ) -> ProcessSnapshot {
        ProcessSnapshot {
            key: ProcessKey {
                pid,
                creation_time_100ns: 1_000 + pid as u64,
            },
            parent_pid: 1,
            session_id: Some(session_id),
            name: name.to_string(),
            exe_path: Some(format!("C:\\Apps\\{name}")),
            working_set_bytes: ws_mb * 1024 * 1024,
            private_bytes: ws_mb * 1024 * 1024,
            kernel_time_100ns: cpu_ticks / 2,
            user_time_100ns: cpu_ticks - cpu_ticks / 2,
            is_protected: false,
            priority_class: Some(PriorityClass::Normal),
            affinity_mask: Some(0xF),
            eco_qos: Some(false),
        }
    }

    fn temp_journal(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "rust_opt_test_{}_{}_{}.json",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn safety_protects_system_anticheat_foreground_and_allowlist() {
        let cfg = OptimizerConfig::default();
        let snap = SystemSnapshot {
            timestamp_unix_ms: 1000,
            monotonic_100ns: 100_000_000,
            logical_cores: 4,
            memory: make_mem(16384, 4096),
            foreground_pid: Some(200),
            is_fullscreen_app: false,
            is_elevated: false,
            current_pid: 999,
            processes: vec![],
        };

        assert_eq!(
            classify_process(&make_proc(4, "System", 50, 0, 0), &snap, &cfg),
            ProcessCategory::ProtectedSystem
        );
        assert_eq!(
            classify_process(&make_proc(100, "csrss.exe", 50, 0, 1), &snap, &cfg),
            ProcessCategory::ProtectedSystem
        );
        assert_eq!(
            classify_process(&make_proc(150, "EasyAntiCheat.exe", 50, 0, 1), &snap, &cfg),
            ProcessCategory::GameOrAntiCheat
        );
        assert_eq!(
            classify_process(&make_proc(200, "browser.exe", 800, 0, 1), &snap, &cfg),
            ProcessCategory::ProtectedUser
        );
        assert_eq!(
            classify_process(&make_proc(210, "Code.exe", 900, 0, 1), &snap, &cfg),
            ProcessCategory::ProtectedUser
        );
        assert_eq!(
            classify_process(&make_proc(220, "OneDrive.exe", 300, 0, 1), &snap, &cfg),
            ProcessCategory::KnownBackgroundHog
        );
        assert_eq!(
            classify_process(&make_proc(230, "helper.exe", 200, 0, 1), &snap, &cfg),
            ProcessCategory::BackgroundApp
        );
        assert_eq!(
            classify_process(&make_proc(999, "optimizer.exe", 15, 0, 1), &snap, &cfg),
            ProcessCategory::ProtectedSystem
        );
    }

    #[test]
    fn ram_clean_skips_protected_and_respects_threshold_and_cooldown() {
        let mut cfg = OptimizerConfig::default();
        cfg.general.restore_journal_path = temp_journal("ram");
        cfg.ram.min_process_working_set_mb = 150;
        cfg.ram.cooldown_secs = 60;

        let snap = SystemSnapshot {
            timestamp_unix_ms: 1000,
            monotonic_100ns: 100 * TICKS_PER_SEC,
            logical_cores: 4,
            memory: make_mem(16384, 2048),
            foreground_pid: Some(10),
            is_fullscreen_app: false,
            is_elevated: false,
            current_pid: 999,
            processes: vec![
                make_proc(10, "active.exe", 1000, 0, 1),
                make_proc(20, "csrss.exe", 500, 0, 1),
                make_proc(30, "small_bg.exe", 80, 0, 1),
                make_proc(40, "big_bg.exe", 400, 0, 1),
            ],
        };
        let mock = MockPlatform::with_snapshot(snap);
        let mut engine = OptimizerEngine::new(cfg).unwrap();

        let metrics = engine.sample(&mock).unwrap();
        let plan = engine.plan_ram_clean(&metrics, RamCleanTier::Tier1WorkingSet, false);
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.targets[0].key.pid, 40);

        let report = engine.execute_ram_clean(&mock, &plan, false).unwrap();
        assert_eq!(report.total_working_set_freed_bytes, 200 * 1024 * 1024);

        let metrics2 = engine.sample(&mock).unwrap();
        let cooled_plan = engine.plan_ram_clean(&metrics2, RamCleanTier::Tier1WorkingSet, false);
        assert!(cooled_plan.skipped_reason.is_some());
        assert!(cooled_plan.targets.is_empty());

        let _ = std::fs::remove_file(engine.journal().path());
    }

    #[test]
    fn cpu_throttle_sustained_and_restore_journal() {
        let mut cfg = OptimizerConfig::default();
        let journal_path = temp_journal("cpu");
        cfg.general.restore_journal_path = journal_path.clone();
        cfg.cpu.throttle_threshold_percent = 15.0;
        cfg.cpu.sustained_secs = 5;
        cfg.cpu.default_action = ThrottleAction::IdleAndEcoQos;

        let t0 = 100 * TICKS_PER_SEC;
        let snap1 = SystemSnapshot {
            timestamp_unix_ms: 1000,
            monotonic_100ns: t0,
            logical_cores: 4,
            memory: make_mem(16384, 8192),
            foreground_pid: Some(10),
            is_fullscreen_app: false,
            is_elevated: false,
            current_pid: 999,
            processes: vec![
                make_proc(10, "active.exe", 500, 0, 1),
                make_proc(50, "burner.exe", 300, 0, 1),
            ],
        };
        let mock = MockPlatform::with_snapshot(snap1);
        let mut engine = OptimizerEngine::new(cfg.clone()).unwrap();
        let _ = engine.sample(&mock).unwrap();

        // Advance 2s with 1 full core burned (25% of 4 cores).
        let t1 = t0 + 2 * TICKS_PER_SEC;
        mock.set_snapshot(SystemSnapshot {
            timestamp_unix_ms: 3000,
            monotonic_100ns: t1,
            logical_cores: 4,
            memory: make_mem(16384, 8192),
            foreground_pid: Some(10),
            is_fullscreen_app: false,
            is_elevated: false,
            current_pid: 999,
            processes: vec![
                make_proc(10, "active.exe", 500, 0, 1),
                make_proc(50, "burner.exe", 300, 2 * TICKS_PER_SEC, 1),
            ],
        });
        let m1 = engine.sample(&mock).unwrap();
        // Not sustained yet (0s < 5s).
        assert!(engine.plan_cpu_actions(&m1, false, true).is_empty());

        // Advance 6s more with 1 full core burned.
        let t2 = t1 + 6 * TICKS_PER_SEC;
        mock.set_snapshot(SystemSnapshot {
            timestamp_unix_ms: 9000,
            monotonic_100ns: t2,
            logical_cores: 4,
            memory: make_mem(16384, 8192),
            foreground_pid: Some(10),
            is_fullscreen_app: false,
            is_elevated: false,
            current_pid: 999,
            processes: vec![
                make_proc(10, "active.exe", 500, 0, 1),
                make_proc(50, "burner.exe", 300, 8 * TICKS_PER_SEC, 1),
            ],
        });
        let m2 = engine.sample(&mock).unwrap();
        let plans = engine.plan_cpu_actions(&m2, false, true);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].key.pid, 50);

        std::fs::create_dir(&journal_path).unwrap();
        let blocked = engine.execute_cpu_actions(&mock, &m2, &plans, false);
        assert!(!blocked.outcomes[0].applied);
        assert!(blocked.outcomes[0].detail.contains("journal"));
        assert!(engine.journal().is_empty());
        std::fs::remove_dir(&journal_path).unwrap();
        std::fs::write(&journal_path, "invalid").unwrap();
        assert!(OptimizerEngine::new(cfg.clone()).is_err());
        std::fs::remove_file(&journal_path).unwrap();

        let report = engine.execute_cpu_actions(&mock, &m2, &plans, false);
        assert!(report.outcomes[0].applied);
        assert_eq!(engine.journal().len(), 1);

        // Simulate crash recovery by creating a brand new engine from the same journal file.
        let mut recovered = OptimizerEngine::new(cfg).unwrap();
        assert_eq!(recovered.journal().len(), 1);
        let before = std::fs::read(&journal_path).unwrap();
        assert!(recovered.recover_watch(&mock, true).restored.is_empty());
        assert_eq!(std::fs::read(&journal_path).unwrap(), before);
        assert_eq!(recovered.journal().len(), 1);
        let restored = recovered.recover_watch(&mock, false);
        assert_eq!(restored.restored.len(), 1);
        assert_eq!(recovered.journal().len(), 0);

        let state = mock.state.lock().unwrap();
        let burner = state
            .snapshot
            .as_ref()
            .unwrap()
            .processes
            .iter()
            .find(|p| p.key.pid == 50)
            .unwrap();
        assert_eq!(burner.priority_class, Some(PriorityClass::Normal));
        assert_eq!(burner.eco_qos, Some(false));

        let _ = std::fs::remove_file(journal_path);
    }

    const TICKS_PER_SEC: u64 = 10_000_000;
}
