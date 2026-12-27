use crate::config::{OptimizerConfig, ThrottleAction};
use crate::journal::{JournalEntry, RestoreJournal, RestoreReport};
use crate::telemetry::{CpuTracker, SystemMetrics};
use platform_api::{
    PlatformBackend, PlatformError, PriorityClass, ProcessEnumerator, ProcessKey, RamCleanTier,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const TICKS_PER_SEC: u64 = 10_000_000;
const BYTES_PER_MIB: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamCleanTarget {
    pub key: ProcessKey,
    pub name: String,
    pub working_set_bytes: u64,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamCleanPlan {
    pub tier: RamCleanTier,
    pub skipped_reason: Option<String>,
    pub targets: Vec<RamCleanTarget>,
    pub purge_low_priority_standby: bool,
    pub purge_full_standby: bool,
    pub flush_modified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamCleanOutcome {
    pub name: String,
    pub pid: u32,
    pub working_set_freed_bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamCleanReport {
    pub dry_run: bool,
    pub tier: RamCleanTier,
    pub available_before_bytes: u64,
    pub available_after_bytes: u64,
    pub total_working_set_freed_bytes: u64,
    pub standby_purged: bool,
    pub modified_flushed: bool,
    pub outcomes: Vec<RamCleanOutcome>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuActionPlan {
    pub key: ProcessKey,
    pub name: String,
    pub rolling_cpu_percent: f64,
    pub sustained_secs: f64,
    pub action: ThrottleAction,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuActionOutcome {
    pub name: String,
    pub pid: u32,
    pub action: ThrottleAction,
    pub applied: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizeReport {
    pub dry_run: bool,
    pub outcomes: Vec<CpuActionOutcome>,
}

pub struct OptimizerEngine {
    config: OptimizerConfig,
    cpu_tracker: CpuTracker,
    journal: RestoreJournal,
    last_ram_clean_100ns: Option<u64>,
    last_cpu_action_100ns: HashMap<ProcessKey, u64>,
}

impl OptimizerEngine {
    pub fn new(config: OptimizerConfig) -> std::io::Result<Self> {
        let journal_path = config.general.restore_journal_path.clone();
        Ok(Self {
            config,
            cpu_tracker: CpuTracker::new(),
            journal: RestoreJournal::load_or_new(journal_path)?,
            last_ram_clean_100ns: None,
            last_cpu_action_100ns: HashMap::new(),
        })
    }

    pub fn config(&self) -> &OptimizerConfig {
        &self.config
    }

    pub fn journal(&self) -> &RestoreJournal {
        &self.journal
    }

    /// Refresh the shared CLI / desktop journal without resetting live samples or cooldowns.
    pub fn refresh_journal(&mut self) -> std::io::Result<()> {
        self.journal =
            RestoreJournal::load_or_new(self.config.general.restore_journal_path.clone())?;
        Ok(())
    }

    pub fn sample(
        &mut self,
        backend: &dyn ProcessEnumerator,
    ) -> Result<SystemMetrics, PlatformError> {
        let snap = backend.snapshot()?;
        Ok(self.cpu_tracker.update(&snap, &self.config))
    }

    pub fn plan_ram_clean(
        &self,
        metrics: &SystemMetrics,
        tier: RamCleanTier,
        ignore_cooldown: bool,
    ) -> RamCleanPlan {
        let cooldown_100ns = self.config.ram.cooldown_secs.saturating_mul(TICKS_PER_SEC);
        if !ignore_cooldown {
            if let Some(last) = self.last_ram_clean_100ns {
                if metrics.monotonic_100ns.saturating_sub(last) < cooldown_100ns {
                    return RamCleanPlan {
                        tier,
                        skipped_reason: Some(format!(
                            "cooldown active ({}s)",
                            self.config.ram.cooldown_secs
                        )),
                        targets: Vec::new(),
                        purge_low_priority_standby: false,
                        purge_full_standby: false,
                        flush_modified: false,
                    };
                }
            }
        }

        let min_ws_bytes = self
            .config
            .ram
            .min_process_working_set_mb
            .saturating_mul(BYTES_PER_MIB);

        let mut targets: Vec<RamCleanTarget> = metrics
            .processes
            .iter()
            .filter(|m| m.category.is_actionable())
            .filter(|m| m.snapshot.working_set_bytes >= min_ws_bytes)
            .map(|m| RamCleanTarget {
                key: m.snapshot.key,
                name: m.snapshot.name.clone(),
                working_set_bytes: m.snapshot.working_set_bytes,
                category: m.category.label().to_string(),
            })
            .collect();

        // Trim largest background working sets first.
        targets.sort_by(|a, b| b.working_set_bytes.cmp(&a.working_set_bytes));
        targets.truncate(self.config.ram.max_processes_per_pass.max(1));

        let (purge_low_priority_standby, purge_full_standby, flush_modified) = match tier {
            RamCleanTier::Tier1WorkingSet => (false, false, false),
            RamCleanTier::Tier2LowPriorityStandby => (true, false, false),
            RamCleanTier::Tier3FullStandbyAndModified => (false, true, true),
        };

        RamCleanPlan {
            tier,
            skipped_reason: None,
            targets,
            purge_low_priority_standby,
            purge_full_standby,
            flush_modified,
        }
    }

    pub fn execute_ram_clean(
        &mut self,
        backend: &dyn PlatformBackend,
        plan: &RamCleanPlan,
        dry_run: bool,
    ) -> Result<RamCleanReport, PlatformError> {
        let before_snap = backend.snapshot()?;
        let available_before = before_snap.memory.available_physical_bytes;
        let mut outcomes = Vec::with_capacity(plan.targets.len());
        let mut warnings = Vec::new();
        let mut total_freed = 0u64;
        let mut standby_purged = false;
        let mut modified_flushed = false;

        if let Some(reason) = &plan.skipped_reason {
            warnings.push(reason.clone());
            return Ok(RamCleanReport {
                dry_run,
                tier: plan.tier,
                available_before_bytes: available_before,
                available_after_bytes: available_before,
                total_working_set_freed_bytes: 0,
                standby_purged: false,
                modified_flushed: false,
                outcomes,
                warnings,
            });
        }

        for target in &plan.targets {
            if dry_run {
                outcomes.push(RamCleanOutcome {
                    name: target.name.clone(),
                    pid: target.key.pid,
                    working_set_freed_bytes: 0,
                    error: None,
                });
                continue;
            }
            match backend.trim_working_set(target.key) {
                Ok(freed) => {
                    total_freed = total_freed.saturating_add(freed);
                    outcomes.push(RamCleanOutcome {
                        name: target.name.clone(),
                        pid: target.key.pid,
                        working_set_freed_bytes: freed,
                        error: None,
                    });
                }
                Err(err) => {
                    outcomes.push(RamCleanOutcome {
                        name: target.name.clone(),
                        pid: target.key.pid,
                        working_set_freed_bytes: 0,
                        error: Some(err.to_string()),
                    });
                }
            }
        }

        if !dry_run {
            if plan.flush_modified {
                match backend.flush_modified_list() {
                    Ok(()) => modified_flushed = true,
                    Err(err) => warnings.push(format!("flush modified list skipped: {err}")),
                }
            }
            if plan.purge_low_priority_standby {
                match backend.purge_standby_list(true) {
                    Ok(()) => standby_purged = true,
                    Err(err) => warnings.push(format!("standby purge skipped: {err}")),
                }
            } else if plan.purge_full_standby {
                match backend.purge_standby_list(false) {
                    Ok(()) => standby_purged = true,
                    Err(err) => warnings.push(format!("full standby purge skipped: {err}")),
                }
            }
            self.last_ram_clean_100ns = Some(before_snap.monotonic_100ns);
        }

        let after_snap = if dry_run {
            before_snap
        } else {
            backend.snapshot().unwrap_or(before_snap)
        };

        Ok(RamCleanReport {
            dry_run,
            tier: plan.tier,
            available_before_bytes: available_before,
            available_after_bytes: after_snap.memory.available_physical_bytes,
            total_working_set_freed_bytes: total_freed,
            standby_purged,
            modified_flushed,
            outcomes,
            warnings,
        })
    }

    pub fn plan_cpu_actions(
        &self,
        metrics: &SystemMetrics,
        ignore_cooldown: bool,
        require_sustained: bool,
    ) -> Vec<CpuActionPlan> {
        if self.config.general.pause_on_fullscreen && metrics.is_fullscreen_app {
            return Vec::new();
        }

        let threshold = self.config.cpu.throttle_threshold_percent;
        let sustained_req = if require_sustained {
            self.config.cpu.sustained_secs as f64
        } else {
            0.0
        };
        let cooldown_100ns = self.config.cpu.cooldown_secs.saturating_mul(TICKS_PER_SEC);
        let mut plans = Vec::new();

        for m in &metrics.processes {
            if !m.category.is_actionable() {
                continue;
            }
            if m.rolling_cpu_percent < threshold {
                continue;
            }
            if m.sustained_above_threshold_secs < sustained_req {
                continue;
            }
            // Skip if already throttled to target and tracked in restore journal.
            if self.journal.contains(&m.snapshot.key) {
                continue;
            }
            if !ignore_cooldown {
                if let Some(&last) = self.last_cpu_action_100ns.get(&m.snapshot.key) {
                    if metrics.monotonic_100ns.saturating_sub(last) < cooldown_100ns {
                        continue;
                    }
                }
            }

            plans.push(CpuActionPlan {
                key: m.snapshot.key,
                name: m.snapshot.name.clone(),
                rolling_cpu_percent: m.rolling_cpu_percent,
                sustained_secs: m.sustained_above_threshold_secs,
                action: self.config.cpu.default_action,
                reason: format!(
                    "rolling CPU {:.1}% >= {:.1}% ({:.0}s sustained)",
                    m.rolling_cpu_percent, threshold, m.sustained_above_threshold_secs
                ),
            });
        }

        plans.sort_by(|a, b| {
            b.rolling_cpu_percent
                .partial_cmp(&a.rolling_cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        plans
    }

    pub fn execute_cpu_actions(
        &mut self,
        backend: &dyn PlatformBackend,
        metrics: &SystemMetrics,
        plans: &[CpuActionPlan],
        dry_run: bool,
    ) -> OptimizeReport {
        let mut outcomes = Vec::with_capacity(plans.len());

        for plan in plans {
            if dry_run || plan.action == ThrottleAction::Alert {
                outcomes.push(CpuActionOutcome {
                    name: plan.name.clone(),
                    pid: plan.key.pid,
                    action: plan.action,
                    applied: false,
                    detail: if dry_run {
                        format!("dry-run: {}", plan.reason)
                    } else {
                        format!("alert: {}", plan.reason)
                    },
                });
                continue;
            }

            let captured = match backend.capture_state(plan.key) {
                Ok(c) => c,
                Err(err) => {
                    outcomes.push(CpuActionOutcome {
                        name: plan.name.clone(),
                        pid: plan.key.pid,
                        action: plan.action,
                        applied: false,
                        detail: format!("failed to capture state: {err}"),
                    });
                    continue;
                }
            };

            let (target_priority, target_eco) = match plan.action {
                ThrottleAction::Alert => (None, None),
                ThrottleAction::BelowNormal => (Some(PriorityClass::BelowNormal), None),
                ThrottleAction::EcoQos => (None, Some(true)),
                ThrottleAction::IdleAndEcoQos => (Some(PriorityClass::Idle), Some(true)),
            };

            let mut entry = JournalEntry {
                snapshot: captured,
                applied_priority: target_priority,
                applied_eco_qos: target_eco,
                applied_affinity: None,
                applied_at_unix_ms: metrics.timestamp_unix_ms,
                reason: plan.reason.clone(),
            };
            // Persist intent before either setter so a crash between calls is recoverable.
            let error = if (target_priority.is_some() && entry.snapshot.original_priority.is_none())
                || (target_eco.is_some() && entry.snapshot.original_eco_qos.is_none())
            {
                Some("missing original process settings".to_owned())
            } else {
                self.journal
                    .record(entry.clone())
                    .err()
                    .map(|e| format!("cannot save restore journal: {e}"))
            };
            if let Some(detail) = error {
                outcomes.push(CpuActionOutcome {
                    name: plan.name.clone(),
                    pid: plan.key.pid,
                    action: plan.action,
                    applied: false,
                    detail,
                });
                continue;
            }

            let mut applied_priority = None;
            let mut applied_eco_qos = None;
            let mut notes = Vec::new();

            if let Some(prio) = target_priority {
                match backend.set_priority(plan.key, prio) {
                    Ok(()) => {
                        applied_priority = Some(prio);
                        notes.push(format!("priority->{}", prio.label()));
                    }
                    Err(err) => notes.push(format!("priority err: {err}")),
                }
            }
            if let Some(eco) = target_eco {
                match backend.set_eco_qos(plan.key, eco) {
                    Ok(()) => {
                        applied_eco_qos = Some(eco);
                        notes.push(format!("eco_qos->{eco}"));
                    }
                    Err(err) => notes.push(format!("eco_qos err: {err}")),
                }
            }

            let applied = applied_priority.is_some() || applied_eco_qos.is_some();
            if applied_priority != target_priority || applied_eco_qos != target_eco {
                entry.applied_priority = applied_priority;
                entry.applied_eco_qos = applied_eco_qos;
                if let Err(e) = self.journal.replace(plan.key, applied.then_some(entry)) {
                    notes.push(format!("restore journal retains original intent: {e}"));
                }
            }
            if applied {
                self.last_cpu_action_100ns
                    .insert(plan.key, metrics.monotonic_100ns);
            }

            outcomes.push(CpuActionOutcome {
                name: plan.name.clone(),
                pid: plan.key.pid,
                action: plan.action,
                applied,
                detail: notes.join(", "),
            });
        }

        OptimizeReport { dry_run, outcomes }
    }

    pub fn recover_watch(&mut self, backend: &dyn PlatformBackend, dry_run: bool) -> RestoreReport {
        if dry_run {
            RestoreReport::default()
        } else {
            self.restore_all(backend)
        }
    }

    pub fn restore_all(&mut self, backend: &dyn PlatformBackend) -> RestoreReport {
        self.last_cpu_action_100ns.clear();
        self.journal.restore_all(backend)
    }

    pub fn restore_focused(
        &mut self,
        backend: &dyn PlatformBackend,
        metrics: &SystemMetrics,
    ) -> RestoreReport {
        let mut report = RestoreReport::default();
        if !self.config.cpu.restore_on_focus {
            return report;
        }
        let Some(fg_pid) = metrics.foreground_pid else {
            return report;
        };
        let matching: Vec<(ProcessKey, String)> = self
            .journal
            .entries()
            .filter(|e| e.snapshot.key.pid == fg_pid)
            .map(|e| (e.snapshot.key, e.snapshot.name.clone()))
            .collect();

        for (key, name) in matching {
            match self.journal.restore_one(backend, key) {
                Ok(true) => report.restored.push(format!("{name} (pid={})", key.pid)),
                Ok(false) => report
                    .pruned_stale
                    .push(format!("{name} (pid={})", key.pid)),
                Err(err) => report
                    .failed
                    .push(format!("{name} (pid={}): {err}", key.pid)),
            }
        }
        report
    }
}
