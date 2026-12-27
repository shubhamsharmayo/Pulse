use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config at {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to write config at {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse TOML config: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize TOML config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThrottleAction {
    Alert,
    BelowNormal,
    EcoQos,
    IdleAndEcoQos,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub poll_interval_secs: u64,
    pub cpu_window_secs: u64,
    pub restore_journal_path: PathBuf,
    pub pause_on_fullscreen: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            poll_interval_secs: 3,
            cpu_window_secs: 20,
            restore_journal_path: PathBuf::from("restore_journal.json"),
            pause_on_fullscreen: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RamConfig {
    pub min_process_working_set_mb: u64,
    pub cooldown_secs: u64,
    pub auto_trim_below_available_percent: u32,
    pub max_processes_per_pass: usize,
}

impl Default for RamConfig {
    fn default() -> Self {
        Self {
            min_process_working_set_mb: 150,
            cooldown_secs: 60,
            auto_trim_below_available_percent: 15,
            max_processes_per_pass: 25,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CpuConfig {
    pub throttle_threshold_percent: f64,
    pub sustained_secs: u64,
    pub cooldown_secs: u64,
    pub default_action: ThrottleAction,
    pub restore_on_focus: bool,
}

impl Default for CpuConfig {
    fn default() -> Self {
        Self {
            throttle_threshold_percent: 15.0,
            sustained_secs: 20,
            cooldown_secs: 60,
            default_action: ThrottleAction::IdleAndEcoQos,
            restore_on_focus: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    pub user_allowlist: Vec<String>,
    pub known_background_hogs: Vec<String>,
    pub skip_session_zero: bool,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            user_allowlist: vec![
                "code.exe".to_string(),
                "devenv.exe".to_string(),
                "discord.exe".to_string(),
                "spotify.exe".to_string(),
                "obs64.exe".to_string(),
            ],
            known_background_hogs: vec![
                "onedrive.exe".to_string(),
                "googleupdate.exe".to_string(),
                "microsoftedgeupdate.exe".to_string(),
                "adobeupdateservice.exe".to_string(),
            ],
            skip_session_zero: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OptimizerConfig {
    pub general: GeneralConfig,
    pub ram: RamConfig,
    pub cpu: CpuConfig,
    pub safety: SafetyConfig,
}

impl OptimizerConfig {
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let cfg: Self = toml::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), ConfigError> {
        let raw = toml::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                    path: path.to_path_buf(),
                    source,
                })?;
            }
        }
        fs::write(path, raw).map_err(|source| ConfigError::Write {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(())
    }

    pub fn is_allowlisted(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        self.safety
            .user_allowlist
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&lower))
    }

    pub fn is_known_hog(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        self.safety
            .known_background_hogs
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&lower))
    }
}
