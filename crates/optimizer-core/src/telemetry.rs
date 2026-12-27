use crate::config::OptimizerConfig;
use crate::safety::{classify_process, ProcessCategory};
use platform_api::{ProcessKey, ProcessSnapshot, SystemMemoryInfo, SystemSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

const TICKS_PER_SEC: f64 = 10_000_000.0;

#[derive(Debug, Clone)]
struct SamplePoint {
    monotonic_100ns: u64,
    cpu_percent: f64,
}

#[derive(Debug, Clone)]
struct ProcHistory {
    last_monotonic_100ns: u64,
    last_total_cpu_100ns: u64,
    samples: VecDeque<SamplePoint>,
    above_threshold_since_100ns: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessMetric {
    pub snapshot: ProcessSnapshot,
    pub instant_cpu_percent: f64,
    pub rolling_cpu_percent: f64,
    pub sustained_above_threshold_secs: f64,
    pub category: ProcessCategory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemMetrics {
    pub timestamp_unix_ms: u64,
    pub monotonic_100ns: u64,
    pub logical_cores: usize,
    pub memory: SystemMemoryInfo,
    pub total_cpu_percent: f64,
    pub foreground_pid: Option<u32>,
    pub is_fullscreen_app: bool,
    pub is_elevated: bool,
    pub current_pid: u32,
    pub processes: Vec<ProcessMetric>,
}

#[derive(Debug, Default)]
pub struct CpuTracker {
    history: HashMap<ProcessKey, ProcHistory>,
}

impl CpuTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, snap: &SystemSnapshot, config: &OptimizerConfig) -> SystemMetrics {
        let window_100ns = config.general.cpu_window_secs.max(1).saturating_mul(10_000_000);
        let threshold = config.cpu.throttle_threshold_percent;
        let cores = snap.logical_cores.max(1) as f64;
        let mut live_keys = HashSet::with_capacity(snap.processes.len());
        let mut metrics = Vec::with_capacity(snap.processes.len());
        let mut total_cpu_percent = 0.0;

        for proc_snap in &snap.processes {
            live_keys.insert(proc_snap.key);
            let total_cpu_100ns = proc_snap
                .kernel_time_100ns
                .saturating_add(proc_snap.user_time_100ns);

            let (instant_cpu_percent, rolling_cpu_percent, sustained_secs) =
                if let Some(entry) = self.history.get_mut(&proc_snap.key) {
                    let wall_delta = snap
                        .monotonic_100ns
                        .saturating_sub(entry.last_monotonic_100ns);
                    let cpu_delta = total_cpu_100ns.saturating_sub(entry.last_total_cpu_100ns);

                    let instant = if wall_delta > 0 {
                        ((cpu_delta as f64) / (wall_delta as f64 * cores) * 100.0).clamp(0.0, 100.0)
                    } else {
                        entry.samples.back().map(|s| s.cpu_percent).unwrap_or(0.0)
                    };

                    if wall_delta > 0 {
                        entry.last_monotonic_100ns = snap.monotonic_100ns;
                        entry.last_total_cpu_100ns = total_cpu_100ns;
                        entry.samples.push_back(SamplePoint {
                            monotonic_100ns: snap.monotonic_100ns,
                            cpu_percent: instant,
                        });
                    }

                    // Drop samples outside the rolling window.
                    let cutoff = snap.monotonic_100ns.saturating_sub(window_100ns);
                    while entry
                        .samples
                        .front()
                        .map(|s| s.monotonic_100ns < cutoff)
                        .unwrap_or(false)
                    {
                        entry.samples.pop_front();
                    }

                    let rolling = if entry.samples.is_empty() {
                        instant
                    } else {
                        entry.samples.iter().map(|s| s.cpu_percent).sum::<f64>()
                            / entry.samples.len() as f64
                    };

                    if rolling >= threshold {
                        if entry.above_threshold_since_100ns.is_none() {
                            entry.above_threshold_since_100ns = Some(snap.monotonic_100ns);
                        }
                    } else {
                        entry.above_threshold_since_100ns = None;
                    }

                    let sustained = entry
                        .above_threshold_since_100ns
                        .map(|since| snap.monotonic_100ns.saturating_sub(since) as f64 / TICKS_PER_SEC)
                        .unwrap_or(0.0);

                    (instant, rolling, sustained)
                } else {
                    self.history.insert(
                        proc_snap.key,
                        ProcHistory {
                            last_monotonic_100ns: snap.monotonic_100ns,
                            last_total_cpu_100ns: total_cpu_100ns,
                            samples: VecDeque::new(),
                            above_threshold_since_100ns: None,
                        },
                    );
                    (0.0, 0.0, 0.0)
                };

            total_cpu_percent += instant_cpu_percent;
            let category = classify_process(proc_snap, snap, config);

            metrics.push(ProcessMetric {
                snapshot: proc_snap.clone(),
                instant_cpu_percent,
                rolling_cpu_percent,
                sustained_above_threshold_secs: sustained_secs,
                category,
            });
        }

        // Prevent unbounded memory growth from exited processes.
        self.history.retain(|k, _| live_keys.contains(k));

        SystemMetrics {
            timestamp_unix_ms: snap.timestamp_unix_ms,
            monotonic_100ns: snap.monotonic_100ns,
            logical_cores: snap.logical_cores,
            memory: snap.memory,
            total_cpu_percent: total_cpu_percent.clamp(0.0, 100.0),
            foreground_pid: snap.foreground_pid,
            is_fullscreen_app: snap.is_fullscreen_app,
            is_elevated: snap.is_elevated,
            current_pid: snap.current_pid,
            processes: metrics,
        }
    }
}
