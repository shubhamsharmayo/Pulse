use crate::settings::{Preferences, Settings};
use anyhow::{ensure, Context, Result};
use optimizer_core::{format_bytes, OptimizerEngine, ProcessCategory, SystemMetrics};
use platform_api::{PlatformBackend, ProcessKey, RamCleanTier};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

// FILETIME exceeds JavaScript's safe integer range. Keep the complete identity opaque.
fn id(key: ProcessKey) -> String {
    format!("{}-{}", key.pid, key.creation_time_100ns)
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Sample,
    Apply {
        ram: HashSet<String>,
        cpu: HashSet<String>,
    },
    Restore {
        keys: HashSet<String>,
    },
    Save {
        prefs: Preferences,
    },
}

pub struct Session {
    settings: Settings,
    engine: OptimizerEngine,
    icons: HashMap<String, Option<usize>>,
    warmed: bool,
}

fn restrict_targets(metrics: &mut SystemMetrics) {
    // A WebView2 renderer belongs to this window even when its parent is another helper.
    let mut own = HashSet::from([metrics.current_pid]);
    loop {
        let n = own.len();
        for m in &metrics.processes {
            if own.contains(&m.snapshot.parent_pid) {
                own.insert(m.snapshot.key.pid);
            }
        }
        if n == own.len() {
            break;
        }
    }
    for m in &mut metrics.processes {
        let key = m.snapshot.key;
        if own.contains(&key.pid) || key.creation_time_100ns == 0 {
            m.category = ProcessCategory::ProtectedSystem;
        }
    }
}

impl Session {
    pub fn open(path: PathBuf) -> Result<Self> {
        let (settings, config) = Settings::open(path)?;
        let engine = OptimizerEngine::new(config).context("Cannot open restore journal")?;
        Ok(Self {
            settings,
            engine,
            icons: HashMap::new(),
            warmed: false,
        })
    }

    pub fn handle(&mut self, backend: &dyn PlatformBackend, request: Request) -> Result<Value> {
        self.engine
            .refresh_journal()
            .context("Cannot read restore journal")?;
        let mut report = Value::Null;
        if let Request::Save { prefs } = request {
            let config = self.settings.save(prefs)?;
            self.engine = OptimizerEngine::new(config)?;
            self.warmed = false;
            report = json!({"title":"Settings saved","lines":["Updated optimizer.toml. CPU sampling has restarted."]});
        } else {
            self.settings.check()?;
            match request {
                Request::Apply { ram, cpu } => {
                    let mut now = self.engine.sample(backend)?;
                    restrict_targets(&mut now);
                    report = self.apply(backend, &now, ram, cpu)?;
                }
                Request::Restore { keys } => {
                    let current: HashSet<_> = self
                        .engine
                        .journal()
                        .entries()
                        .map(|e| id(e.snapshot.key))
                        .collect();
                    ensure!(
                        !current.is_empty() && current == keys,
                        "The restore list changed. Review it again."
                    );
                    let restored = self.engine.restore_all(backend);
                    let mut lines = Vec::new();
                    for label in &restored.restored {
                        lines.push(format!("Restored {label}"));
                    }
                    for label in restored.pruned_stale {
                        lines.push(format!("Already exited: {label}"));
                    }
                    for label in restored.failed {
                        lines.push(format!("Failed: {label}"));
                    }
                    report = json!({"title":format!("Restored {} of {} processes",restored.restored.len(),keys.len()),"lines":lines});
                }
                _ => {}
            }
        }
        let mut m = match self.engine.sample(backend) {
            Ok(m) => m,
            Err(err) if !report.is_null() => {
                return Ok(json!({"report":report, "error":err.to_string()}))
            }
            Err(err) => return Err(err.into()),
        };
        restrict_targets(&mut m);
        m.processes
            .sort_by_key(|p| std::cmp::Reverse(p.snapshot.working_set_bytes));
        let ram = self
            .engine
            .plan_ram_clean(&m, RamCleanTier::Tier1WorkingSet, false);
        let cpu = self.engine.plan_cpu_actions(&m, false, true);
        let ram_ids: Vec<_> = ram.targets.iter().map(|p| id(p.key)).collect();
        let cpu_ids: Vec<_> = cpu.iter().map(|p| id(p.key)).collect();
        let entries: Vec<_> = self.engine.journal().entries().map(|e|
            json!({"id":id(e.snapshot.key),"pid":e.snapshot.key.pid,"name":e.snapshot.name,"time":e.applied_at_unix_ms})
        ).collect();
        let mut icons = HashMap::<usize, Vec<u32>>::new();
        let processes: Vec<_> = m.processes.iter().map(|p| {
            let s = &p.snapshot;
            let icon = s.exe_path.as_deref().and_then(|path| self.icon(path,&mut icons));
            json!({"id":id(s.key),"pid":s.key.pid,"name":s.name, "icon":icon,
                   "ram":s.working_set_bytes, "cpu":p.instant_cpu_percent, "avg":p.rolling_cpu_percent,
                   "category":p.category.label(), "active":Some(s.key.pid)==m.foreground_pid,
                   "tracked":self.engine.journal().contains(&s.key)})
        }).collect();
        let cpu_usage = self.warmed.then_some(m.total_cpu_percent);
        self.warmed = true;
        Ok(json!({
            "data":{"time":m.timestamp_unix_ms,"cores":m.logical_cores,"memory":m.memory,
                "usage":cpu_usage, "processes":processes,"ram":ram_ids,"cpu":cpu_ids,
                "cooldown":ram.skipped_reason,"entries":entries,"config":self.engine.config(),
                "computer":std::env::var("COMPUTERNAME").unwrap_or_else(|_|"This PC".into()),
                "paused":m.is_fullscreen_app && self.engine.config().general.pause_on_fullscreen},
            "report":report, "icons":icons
        }))
    }

    fn icon(&mut self, path: &str, pending: &mut HashMap<usize, Vec<u32>>) -> Option<usize> {
        if let Some(found) = self.icons.get(path) {
            return *found;
        }
        if self.icons.len() >= 512 || pending.len() >= 12 {
            return None;
        }
        #[cfg(all(windows, not(test)))]
        let pixels = crate::icons::pixels(path);
        #[cfg(any(not(windows), test))]
        let pixels: Option<Vec<u32>> = None;
        let key = self.icons.len();
        let index = pixels.map(|rgba| {
            pending.insert(key, rgba);
            key
        });
        self.icons.insert(path.to_owned(), index);
        index
    }

    fn apply(
        &mut self,
        backend: &dyn PlatformBackend,
        now: &SystemMetrics,
        ram: HashSet<String>,
        cpu: HashSet<String>,
    ) -> Result<Value> {
        // Never accept a PID, a scheduling policy or a purge tier from the page.
        // Reject the entire review if even one selection is stale or newly protected.
        let mut trim = self
            .engine
            .plan_ram_clean(now, RamCleanTier::Tier1WorkingSet, false);
        trim.targets.retain(|p| ram.contains(&id(p.key)));
        let mut throttle = self.engine.plan_cpu_actions(now, false, true);
        throttle.retain(|p| cpu.contains(&id(p.key)));
        ensure!(
            !ram.is_empty() || !cpu.is_empty(),
            "Select an action first."
        );
        ensure!(
            trim.targets.len() == ram.len() && throttle.len() == cpu.len(),
            "A selected process is no longer eligible. Refresh and review the current list."
        );
        let mut lines = Vec::new();
        let mut totals = Vec::new();
        if !ram.is_empty() {
            let result = self.engine.execute_ram_clean(backend, &trim, false)?;
            totals.push(format!(
                "{} trimmed",
                format_bytes(result.total_working_set_freed_bytes)
            ));
            for o in result.outcomes {
                let detail = o.error.unwrap_or_else(|| {
                    format!("{} trimmed", format_bytes(o.working_set_freed_bytes))
                });
                lines.push(format!("{} ({}): {detail}", o.name, o.pid));
            }
            lines.extend(result.warnings);
        }
        if !cpu.is_empty() {
            let result = self
                .engine
                .execute_cpu_actions(backend, now, &throttle, false);
            let applied = result.outcomes.iter().filter(|o| o.applied).count();
            totals.push(format!("{applied} CPU changes"));
            for o in result.outcomes {
                lines.push(format!("{} ({}): {}", o.name, o.pid, o.detail));
            }
        }
        Ok(json!({"title":totals.join(" · "),"lines":lines}))
    }
}
