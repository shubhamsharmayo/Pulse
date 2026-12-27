use platform_api::{
    PlatformBackend, PlatformError, PriorityClass, ProcessControlSnapshot, ProcessKey,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub snapshot: ProcessControlSnapshot,
    pub applied_priority: Option<PriorityClass>,
    pub applied_eco_qos: Option<bool>,
    pub applied_affinity: Option<usize>,
    pub applied_at_unix_ms: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RestoreReport {
    pub restored: Vec<String>,
    pub pruned_stale: Vec<String>,
    pub failed: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct JournalFile {
    entries: Vec<JournalEntry>,
}

#[derive(Debug)]
pub struct RestoreJournal {
    path: PathBuf,
    entries: HashMap<ProcessKey, JournalEntry>,
}

impl RestoreJournal {
    pub fn load_or_new(path: PathBuf) -> io::Result<Self> {
        let file = match fs::read(&path) {
            Ok(raw) => serde_json::from_slice::<JournalFile>(&raw)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => JournalFile::default(),
            Err(e) => return Err(e),
        };
        let entries = file
            .entries
            .into_iter()
            .map(|e| (e.snapshot.key, e))
            .collect();
        Ok(Self { path, entries })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: &ProcessKey) -> bool {
        self.entries.contains_key(key)
    }

    pub fn entries(&self) -> impl Iterator<Item = &JournalEntry> {
        self.entries.values()
    }

    pub fn record(&mut self, entry: JournalEntry) -> io::Result<()> {
        let key = entry.snapshot.key;
        if self.contains(&key) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "already tracked",
            ));
        }
        self.replace(key, Some(entry))
    }

    pub(crate) fn replace(
        &mut self,
        key: ProcessKey,
        entry: Option<JournalEntry>,
    ) -> io::Result<()> {
        let prior = self.entries.remove(&key);
        if let Some(next) = entry {
            self.entries.insert(key, next);
        }
        if let Err(err) = self.save() {
            self.entries.remove(&key);
            if let Some(old) = prior {
                self.entries.insert(key, old);
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn save(&self) -> Result<(), std::io::Error> {
        let file = JournalFile {
            entries: self.entries.values().cloned().collect(),
        };
        let raw = serde_json::to_string_pretty(&file)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut tmp = self.path.as_os_str().to_owned();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let result = (|| {
            file.write_all(raw.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result?;
        Ok(())
    }

    pub fn restore_one(
        &mut self,
        backend: &dyn PlatformBackend,
        key: ProcessKey,
    ) -> Result<bool, PlatformError> {
        let Some(entry) = self.entries.get(&key).cloned() else {
            return Ok(false);
        };
        let restored = match apply_restore(backend, &entry) {
            Ok(()) => true,
            Err(PlatformError::ProcessNotFound(_) | PlatformError::IdentityMismatch(_)) => false,
            Err(e) => return Err(e),
        };
        self.replace(key, None).map_err(|e| PlatformError::Os {
            code: e.raw_os_error().unwrap_or_default() as u32,
            message: format!("cannot update restore journal: {e}"),
        })?;
        Ok(restored)
    }

    pub fn restore_all(&mut self, backend: &dyn PlatformBackend) -> RestoreReport {
        let mut report = RestoreReport::default();
        let keys: Vec<ProcessKey> = self.entries.keys().copied().collect();

        for key in keys {
            let entry = match self.entries.get(&key) {
                Some(e) => e.clone(),
                None => continue,
            };
            let label = format!("{} (pid={})", entry.snapshot.name, entry.snapshot.key.pid);
            match self.restore_one(backend, key) {
                Ok(true) => report.restored.push(label),
                Ok(false) => report.pruned_stale.push(label),
                Err(err) => report.failed.push(format!("{label}: {err}")),
            }
        }
        report
    }
}

fn apply_restore(backend: &dyn PlatformBackend, entry: &JournalEntry) -> Result<(), PlatformError> {
    let key = entry.snapshot.key;
    if entry.applied_priority.is_some() {
        if let Some(orig) = entry.snapshot.original_priority {
            backend.set_priority(key, orig)?;
        }
    }
    if entry.applied_eco_qos.is_some() {
        let orig = entry.snapshot.original_eco_qos.unwrap_or(false);
        // EcoQoS may be unsupported on older builds; do not fail priority restore for it.
        if let Err(err) = backend.set_eco_qos(key, orig) {
            if !matches!(err, PlatformError::Unsupported(_)) {
                return Err(err);
            }
        }
    }
    if entry.applied_affinity.is_some() {
        if let Some(orig) = entry.snapshot.original_affinity {
            backend.set_affinity(key, orig)?;
        }
    }
    Ok(())
}
