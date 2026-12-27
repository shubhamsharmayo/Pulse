use crate::config::OptimizerConfig;
use platform_api::{ProcessSnapshot, SystemSnapshot};
use serde::{Deserialize, Serialize};

/// Immutable system-critical processes that must never be trimmed, throttled, or killed.
const PROTECTED_SYSTEM_NAMES: &[&str] = &[
    "system",
    "system idle process",
    "registry",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsm.exe",
    "svchost.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "audiodg.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "securityhealthsystray.exe",
    "sgrmbroker.exe",
    "conhost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "runtimebroker.exe",
    "spoolsv.exe",
    "searchindexer.exe",
    "ctfmon.exe",
    "wudfhost.exe",
    "dashost.exe",
    "dllhost.exe",
    "wlanext.exe",
    "nvcontainer.exe",
    "igfxem.exe",
    "amdfendrsr.exe",
    "lsaiso.exe",
];

/// Anti-cheat services and protected game helpers (never open with write rights).
const GAME_OR_ANTICHEAT_NAMES: &[&str] = &[
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
    "battleye.exe",
    "vgc.exe",
    "vgtray.exe",
    "faceitclient.exe",
    "faceitservice.exe",
    "ricochet.exe",
    "xigncode.exe",
    "nprotect.exe",
    "pnkbstra.exe",
    "pnkbstrb.exe",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessCategory {
    ProtectedSystem,
    GameOrAntiCheat,
    ProtectedUser,
    KnownBackgroundHog,
    BackgroundApp,
}

impl ProcessCategory {
    pub fn is_actionable(self) -> bool {
        matches!(
            self,
            ProcessCategory::BackgroundApp | ProcessCategory::KnownBackgroundHog
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            ProcessCategory::ProtectedSystem => "system",
            ProcessCategory::GameOrAntiCheat => "anticheat",
            ProcessCategory::ProtectedUser => "protected",
            ProcessCategory::KnownBackgroundHog => "known_hog",
            ProcessCategory::BackgroundApp => "background",
        }
    }
}

pub fn is_protected_system_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    PROTECTED_SYSTEM_NAMES.iter().any(|&p| p == lower)
}

pub fn is_anticheat_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    GAME_OR_ANTICHEAT_NAMES.iter().any(|&p| p == lower)
}

pub fn classify_process(
    proc_snap: &ProcessSnapshot,
    sys: &SystemSnapshot,
    config: &OptimizerConfig,
) -> ProcessCategory {
    // Self-protection & kernel pseudo-processes.
    if proc_snap.key.pid == 0
        || proc_snap.key.pid == 4
        || proc_snap.key.pid == sys.current_pid
        || proc_snap.is_protected
        || is_protected_system_name(&proc_snap.name)
    {
        return ProcessCategory::ProtectedSystem;
    }

    if config.safety.skip_session_zero && proc_snap.session_id == Some(0) {
        return ProcessCategory::ProtectedSystem;
    }

    if is_anticheat_name(&proc_snap.name) {
        return ProcessCategory::GameOrAntiCheat;
    }

    if sys.foreground_pid == Some(proc_snap.key.pid) || config.is_allowlisted(&proc_snap.name) {
        return ProcessCategory::ProtectedUser;
    }

    if config.is_known_hog(&proc_snap.name) {
        return ProcessCategory::KnownBackgroundHog;
    }

    ProcessCategory::BackgroundApp
}
