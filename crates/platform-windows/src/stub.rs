#![forbid(unsafe_code)]

use platform_api::{
    MemoryReclaimer, PlatformError, PriorityClass, ProcessControlSnapshot, ProcessController,
    ProcessEnumerator, ProcessKey, SystemSnapshot,
};

#[derive(Debug, Default)]
pub struct WindowsPlatform;

impl WindowsPlatform {
    pub fn new() -> Self {
        Self
    }
}

impl ProcessEnumerator for WindowsPlatform {
    fn snapshot(&self) -> Result<SystemSnapshot, PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }
}

impl MemoryReclaimer for WindowsPlatform {
    fn trim_working_set(&self, _key: ProcessKey) -> Result<u64, PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn purge_standby_list(&self, _low_priority_only: bool) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn flush_modified_list(&self) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }
}

impl ProcessController for WindowsPlatform {
    fn capture_state(&self, _key: ProcessKey) -> Result<ProcessControlSnapshot, PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn set_priority(&self, _key: ProcessKey, _priority: PriorityClass) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn set_eco_qos(&self, _key: ProcessKey, _enabled: bool) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn set_affinity(&self, _key: ProcessKey, _mask: usize) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn request_close(&self, _key: ProcessKey) -> Result<bool, PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }

    fn terminate(&self, _key: ProcessKey, _exit_code: u32) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported("Windows backend unavailable on this OS"))
    }
}
