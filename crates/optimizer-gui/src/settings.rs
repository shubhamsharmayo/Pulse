use anyhow::{ensure, Context, Result};
use optimizer_core::{OptimizerConfig, ThrottleAction};
use serde::Deserialize;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use toml_edit::{Array, Document, Item, Value};

// Preserve inline comments on values as well as comments between sections.
fn update(item: &mut Item, value: impl Into<Value>) {
    let mut next = value.into();
    if let Some(old) = item.as_value() {
        *next.decor_mut() = old.decor().clone();
    }
    *item = Item::Value(next);
}

#[derive(Deserialize)]
pub struct Preferences {
    interval: i64,
    minimum: i64,
    maximum: i64,
    threshold: f64,
    sustain: i64,
    action: ThrottleAction,
    pause: bool,
    protected: Vec<String>,
}

pub struct Settings {
    path: PathBuf,
    original: String,
}

fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(raw),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

impl Settings {
    pub fn open(path: PathBuf) -> Result<(Self, OptimizerConfig)> {
        let original = read(&path)?;
        let cfg = toml::from_str(&original).context("Check optimizer.toml")?;
        Ok((Self { path, original }, cfg))
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            read(&self.path)? == self.original,
            "optimizer.toml changed outside Pulse. Reopen the app to load it."
        );
        Ok(())
    }

    pub fn save(&mut self, prefs: Preferences) -> Result<OptimizerConfig> {
        ensure!(
            (1..=60).contains(&prefs.interval)
                && (1..=65536).contains(&prefs.minimum)
                && (1..=200).contains(&prefs.maximum)
                && (0.1..=100.).contains(&prefs.threshold)
                && (0..=3600).contains(&prefs.sustain),
            "Check the ranges in settings."
        );
        ensure!(
            prefs
                .protected
                .iter()
                .all(|name| !name.trim().is_empty() && !name.contains(['/', '\\'])),
            "Use executable names without folders."
        );
        self.check()?;
        let mut doc = self.original.parse::<Document>()?;
        update(&mut doc["general"]["poll_interval_secs"], prefs.interval);
        update(&mut doc["general"]["pause_on_fullscreen"], prefs.pause);
        update(&mut doc["ram"]["min_process_working_set_mb"], prefs.minimum);
        update(&mut doc["ram"]["max_processes_per_pass"], prefs.maximum);
        update(
            &mut doc["cpu"]["throttle_threshold_percent"],
            prefs.threshold,
        );
        update(&mut doc["cpu"]["sustained_secs"], prefs.sustain);
        update(
            &mut doc["cpu"]["default_action"],
            serde_json::to_value(prefs.action)?
                .as_str()
                .context("Unknown CPU action")?,
        );
        update(
            &mut doc["safety"]["user_allowlist"],
            prefs.protected.into_iter().collect::<Array>(),
        );
        let raw = doc.to_string();
        let cfg = toml::from_str(&raw)?;
        let tmp = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let result = (|| -> Result<()> {
            file.write_all(raw.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result?;
        self.original = raw;
        Ok(cfg)
    }
}
