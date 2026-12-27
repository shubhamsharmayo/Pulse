#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// Unique identifier for a running process immune to PID reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessKey {
    pub pid: u32,
    /// Process creation timestamp (Windows FILETIME in 100ns ticks; 0 if unavailable).
    pub creation_time_100ns: u64,
}

impl ProcessKey {
    pub fn matches_process(&self, other: &ProcessKey) -> bool {
        if self.pid != other.pid {
            return false;
        }
        // If either side lacked a creation time, only fall back to PID matching when both are 0.
        self.creation_time_100ns == other.creation_time_100ns
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityClass {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

impl PriorityClass {
    pub fn label(self) -> &'static str {
        match self {
            PriorityClass::Idle => "idle",
            PriorityClass::BelowNormal => "below_normal",
            PriorityClass::Normal => "normal",
            PriorityClass::AboveNormal => "above_normal",
            PriorityClass::High => "high",
            PriorityClass::Realtime => "realtime",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RamCleanTier {
    Tier1WorkingSet,
    Tier2LowPriorityStandby,
    Tier3FullStandbyAndModified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub key: ProcessKey,
    pub parent_pid: u32,
    pub session_id: Option<u32>,
    pub name: String,
    pub exe_path: Option<String>,
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub kernel_time_100ns: u64,
    pub user_time_100ns: u64,
    pub is_protected: bool,
    pub priority_class: Option<PriorityClass>,
    pub affinity_mask: Option<usize>,
    pub eco_qos: Option<bool>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SystemMemoryInfo {
    pub total_physical_bytes: u64,
    pub available_physical_bytes: u64,
    pub used_physical_bytes: u64,
    /// OS file cache / standby-related size reported by performance counters.
    pub system_cache_bytes: u64,
    pub commit_total_bytes: u64,
    pub commit_limit_bytes: u64,
    pub memory_load_percent: u32,
}

impl SystemMemoryInfo {
    pub fn available_percent(&self) -> f64 {
        if self.total_physical_bytes == 0 {
            return 0.0;
        }
        (self.available_physical_bytes as f64 / self.total_physical_bytes as f64) * 100.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub timestamp_unix_ms: u64,
    /// Monotonic system clock in 100ns units (for CPU% deltas immune to wall-clock jumps).
    pub monotonic_100ns: u64,
    pub logical_cores: usize,
    pub memory: SystemMemoryInfo,
    pub foreground_pid: Option<u32>,
    pub is_fullscreen_app: bool,
    pub is_elevated: bool,
    pub current_pid: u32,
    pub processes: Vec<ProcessSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessControlSnapshot {
    pub key: ProcessKey,
    pub name: String,
    pub original_priority: Option<PriorityClass>,
    pub original_affinity: Option<usize>,
    pub original_eco_qos: Option<bool>,
}

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("access denied")]
    AccessDenied,
    #[error("process not found (pid={0})")]
    ProcessNotFound(u32),
    #[error("process identity mismatch (pid={0} was reused)")]
    IdentityMismatch(u32),
    #[error("administrator privilege required: {0}")]
    ElevationRequired(&'static str),
    #[error("unsupported on this platform: {0}")]
    Unsupported(&'static str),
    #[error("os error ({code}): {message}")]
    Os { code: u32, message: String },
}

pub trait ProcessEnumerator: Send + Sync {
    fn snapshot(&self) -> Result<SystemSnapshot, PlatformError>;
}

pub trait MemoryReclaimer: Send + Sync {
    /// Trim working set for the specified process identity. Returns bytes reclaimed.
    fn trim_working_set(&self, key: ProcessKey) -> Result<u64, PlatformError>;

    /// Purge standby page list (requires elevation on Windows).
    fn purge_standby_list(&self, low_priority_only: bool) -> Result<(), PlatformError>;

    /// Flush modified page list to disk (requires elevation on Windows).
    fn flush_modified_list(&self) -> Result<(), PlatformError>;
}

pub trait ProcessController: Send + Sync {
    fn capture_state(&self, key: ProcessKey) -> Result<ProcessControlSnapshot, PlatformError>;
    fn set_priority(&self, key: ProcessKey, priority: PriorityClass) -> Result<(), PlatformError>;
    fn set_eco_qos(&self, key: ProcessKey, enabled: bool) -> Result<(), PlatformError>;
    fn set_affinity(&self, key: ProcessKey, mask: usize) -> Result<(), PlatformError>;
    /// Send a graceful close request (e.g. WM_CLOSE). Returns true if at least one window was signaled.
    fn request_close(&self, key: ProcessKey) -> Result<bool, PlatformError>;
    fn terminate(&self, key: ProcessKey, exit_code: u32) -> Result<(), PlatformError>;
}

pub trait PlatformBackend: ProcessEnumerator + MemoryReclaimer + ProcessController {}
impl<T: ProcessEnumerator + MemoryReclaimer + ProcessController> PlatformBackend for T {}

/// In-memory mock backend for deterministic unit tests.
#[derive(Debug, Default)]
pub struct MockState {
    pub snapshot: Option<SystemSnapshot>,
    pub trimmed_keys: Vec<ProcessKey>,
    pub purged_standby: Vec<bool>,
    pub flushed_modified_count: usize,
    pub priority_changes: Vec<(ProcessKey, PriorityClass)>,
    pub eco_qos_changes: Vec<(ProcessKey, bool)>,
    pub affinity_changes: Vec<(ProcessKey, usize)>,
    pub close_requests: Vec<ProcessKey>,
    pub terminations: Vec<(ProcessKey, u32)>,
    pub trim_reclaim_bytes: HashMap<u32, u64>,
    pub deny_pids: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct MockPlatform {
    pub state: Arc<Mutex<MockState>>,
}

impl MockPlatform {
    pub fn with_snapshot(snapshot: SystemSnapshot) -> Self {
        let mut s = MockState::default();
        s.snapshot = Some(snapshot);
        Self {
            state: Arc::new(Mutex::new(s)),
        }
    }

    pub fn set_snapshot(&self, snapshot: SystemSnapshot) {
        self.state.lock().unwrap().snapshot = Some(snapshot);
    }

    fn verify_key(state: &MockState, key: ProcessKey) -> Result<ProcessSnapshot, PlatformError> {
        if state.deny_pids.contains(&key.pid) {
            return Err(PlatformError::AccessDenied);
        }
        let snap = state
            .snapshot
            .as_ref()
            .ok_or(PlatformError::ProcessNotFound(key.pid))?;
        let proc_snap = snap
            .processes
            .iter()
            .find(|p| p.key.pid == key.pid)
            .cloned()
            .ok_or(PlatformError::ProcessNotFound(key.pid))?;
        if !proc_snap.key.matches_process(&key) {
            return Err(PlatformError::IdentityMismatch(key.pid));
        }
        Ok(proc_snap)
    }
}

impl ProcessEnumerator for MockPlatform {
    fn snapshot(&self) -> Result<SystemSnapshot, PlatformError> {
        self.state
            .lock()
            .unwrap()
            .snapshot
            .clone()
            .ok_or(PlatformError::Unsupported("mock snapshot not set"))
    }
}

impl MemoryReclaimer for MockPlatform {
    fn trim_working_set(&self, key: ProcessKey) -> Result<u64, PlatformError> {
        let mut state = self.state.lock().unwrap();
        let proc_snap = Self::verify_key(&state, key)?;
        state.trimmed_keys.push(key);
        let reclaimed = state
            .trim_reclaim_bytes
            .get(&key.pid)
            .copied()
            .unwrap_or(proc_snap.working_set_bytes / 2);
        if let Some(ref mut snap) = state.snapshot {
            if let Some(p) = snap.processes.iter_mut().find(|p| p.key == key) {
                p.working_set_bytes = p.working_set_bytes.saturating_sub(reclaimed);
            }
            snap.memory.available_physical_bytes = snap
                .memory
                .available_physical_bytes
                .saturating_add(reclaimed)
                .min(snap.memory.total_physical_bytes);
            snap.memory.used_physical_bytes = snap
                .memory
                .total_physical_bytes
                .saturating_sub(snap.memory.available_physical_bytes);
        }
        Ok(reclaimed)
    }

    fn purge_standby_list(&self, low_priority_only: bool) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let elevated = state
            .snapshot
            .as_ref()
            .map(|s| s.is_elevated)
            .unwrap_or(false);
        if !elevated {
            return Err(PlatformError::ElevationRequired("purge standby list"));
        }
        state.purged_standby.push(low_priority_only);
        Ok(())
    }

    fn flush_modified_list(&self) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let elevated = state
            .snapshot
            .as_ref()
            .map(|s| s.is_elevated)
            .unwrap_or(false);
        if !elevated {
            return Err(PlatformError::ElevationRequired("flush modified list"));
        }
        state.flushed_modified_count += 1;
        Ok(())
    }
}

impl ProcessController for MockPlatform {
    fn capture_state(&self, key: ProcessKey) -> Result<ProcessControlSnapshot, PlatformError> {
        let state = self.state.lock().unwrap();
        let p = Self::verify_key(&state, key)?;
        Ok(ProcessControlSnapshot {
            key: p.key,
            name: p.name,
            original_priority: p.priority_class,
            original_affinity: p.affinity_mask,
            original_eco_qos: p.eco_qos,
        })
    }

    fn set_priority(&self, key: ProcessKey, priority: PriorityClass) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let _ = Self::verify_key(&state, key)?;
        state.priority_changes.push((key, priority));
        if let Some(ref mut snap) = state.snapshot {
            if let Some(p) = snap.processes.iter_mut().find(|p| p.key == key) {
                p.priority_class = Some(priority);
            }
        }
        Ok(())
    }

    fn set_eco_qos(&self, key: ProcessKey, enabled: bool) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let _ = Self::verify_key(&state, key)?;
        state.eco_qos_changes.push((key, enabled));
        if let Some(ref mut snap) = state.snapshot {
            if let Some(p) = snap.processes.iter_mut().find(|p| p.key == key) {
                p.eco_qos = Some(enabled);
            }
        }
        Ok(())
    }

    fn set_affinity(&self, key: ProcessKey, mask: usize) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let _ = Self::verify_key(&state, key)?;
        state.affinity_changes.push((key, mask));
        if let Some(ref mut snap) = state.snapshot {
            if let Some(p) = snap.processes.iter_mut().find(|p| p.key == key) {
                p.affinity_mask = Some(mask);
            }
        }
        Ok(())
    }

    fn request_close(&self, key: ProcessKey) -> Result<bool, PlatformError> {
        let mut state = self.state.lock().unwrap();
        let _ = Self::verify_key(&state, key)?;
        state.close_requests.push(key);
        Ok(true)
    }

    fn terminate(&self, key: ProcessKey, exit_code: u32) -> Result<(), PlatformError> {
        let mut state = self.state.lock().unwrap();
        let _ = Self::verify_key(&state, key)?;
        state.terminations.push((key, exit_code));
        if let Some(ref mut snap) = state.snapshot {
            snap.processes.retain(|p| p.key != key);
        }
        Ok(())
    }
}
