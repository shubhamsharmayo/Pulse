use crate::session::{Request, Session};
use optimizer_core::OptimizerConfig;
use platform_api::{
    MockPlatform, PriorityClass, ProcessEnumerator, ProcessKey, ProcessSnapshot, SystemMemoryInfo,
    SystemSnapshot,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn fixture(name: &str) -> (PathBuf, Session, MockPlatform) {
    let base = std::env::temp_dir().join(format!("pulse-{}-{name}", std::process::id()));
    fs::create_dir_all(&base).unwrap();
    let path = base.join("optimizer.toml");
    let mut cfg = OptimizerConfig::default();
    cfg.general.restore_journal_path = base.join("restore.json");
    cfg.cpu.sustained_secs = 0;
    cfg.save_to_path(&path).unwrap();
    let proc = |pid, parent_pid| ProcessSnapshot {
        key: ProcessKey {
            pid,
            creation_time_100ns: 130_000_000_000_000_001,
        },
        name: format!("app{pid}.exe"),
        parent_pid,
        session_id: Some(1),
        exe_path: None,
        working_set_bytes: 300 << 20,
        private_bytes: 0,
        kernel_time_100ns: 0,
        user_time_100ns: 0,
        is_protected: false,
        priority_class: Some(PriorityClass::Normal),
        affinity_mask: None,
        eco_qos: Some(false),
    };
    let mock = MockPlatform::with_snapshot(SystemSnapshot {
        timestamp_unix_ms: 1000,
        monotonic_100ns: 10_000_000,
        logical_cores: 1,
        memory: SystemMemoryInfo {
            total_physical_bytes: 4 << 30,
            available_physical_bytes: 2 << 30,
            used_physical_bytes: 2 << 30,
            system_cache_bytes: 0,
            commit_total_bytes: 0,
            commit_limit_bytes: 0,
            memory_load_percent: 50,
        },
        foreground_pid: Some(10),
        is_fullscreen_app: false,
        is_elevated: false,
        current_pid: 42,
        processes: vec![
            proc(10, 1),
            proc(11, 1),
            proc(12, 1),
            proc(44, 43),
            proc(43, 42),
            proc(42, 1),
        ],
    });
    let session = Session::open(path).unwrap();
    (base, session, mock)
}

fn request(v: Value) -> Request {
    serde_json::from_value(v).unwrap()
}

#[test]
fn review_only_allows_current_eligible_selections() {
    let (dir, mut app, platform) = fixture("ram");
    let view = app.handle(&platform, Request::Sample).unwrap();
    let ids = &view["data"]["ram"];
    assert_eq!(ids.as_array().unwrap().len(), 2);
    assert_eq!(ids[0], "11-130000000000000001");
    assert!(platform.state.lock().unwrap().trimmed_keys.is_empty());
    let apply = |keys: Value| request(json!({"type":"apply","ram":keys,"cpu":[]}));
    let mut snap = platform.snapshot().unwrap();
    snap.processes[2].key.creation_time_100ns += 1;
    platform.set_snapshot(snap);
    assert!(app.handle(&platform, apply(ids.clone())).is_err());
    assert!(platform.state.lock().unwrap().trimmed_keys.is_empty());
    app.handle(&platform, apply(json!([ids[0]]))).unwrap();
    let state = platform.state.lock().unwrap();
    assert_eq!(state.trimmed_keys.len(), 1);
    assert_eq!(state.trimmed_keys[0].pid, 11);
    assert!(state.purged_standby.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cpu_changes_survive_restart_and_require_a_matching_restore_list() {
    let (dir, mut app, platform) = fixture("cpu");
    app.handle(&platform, Request::Sample).unwrap();
    let mut snap = platform.snapshot().unwrap();
    snap.monotonic_100ns += 10_000_000;
    snap.processes[1].user_time_100ns += 8_000_000;
    platform.set_snapshot(snap);
    let reply = app.handle(&platform, Request::Sample).unwrap();
    let ids = &reply["data"]["cpu"];
    assert_eq!(ids.as_array().unwrap().len(), 1);
    app.handle(
        &platform,
        request(json!({"type":"apply","ram":[],"cpu":ids})),
    )
    .unwrap();
    let mut app = Session::open(dir.join("optimizer.toml")).unwrap();
    let restore = |keys: Value| request(json!({"type":"restore","keys":keys}));
    assert!(app.handle(&platform, restore(json!([]))).is_err());
    assert_eq!(platform.state.lock().unwrap().priority_changes.len(), 1);
    let reply = app.handle(&platform, restore(ids.clone())).unwrap();
    assert_eq!(reply["data"]["entries"], json!([]));
    let state = platform.state.lock().unwrap();
    assert_eq!(state.priority_changes[1].1, PriorityClass::Normal);
    assert!(!state.eco_qos_changes[1].1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn settings_create_preserve_and_detect_conflicts() {
    use crate::settings::Settings;
    let path = std::env::temp_dir().join(format!("pulse-settings-{}.toml", std::process::id()));
    let save = || {
        serde_json::from_value(
            json!({"interval":5,"minimum":200,"maximum":4,"threshold":12.5,
        "sustain":15,"action":"below_normal","pause":true,"protected":["studio.exe"]}),
        )
        .unwrap()
    };
    let (mut settings, _) = Settings::open(path.clone()).unwrap();
    let cfg = settings.save(save()).unwrap();
    assert!(cfg.is_allowlisted("STUDIO.EXE"));
    fs::write(
        &path,
        "[general]\npoll_interval_secs = 3 # keep me\ncpu_window_secs = 70\n",
    )
    .unwrap();
    assert!(settings.save(save()).is_err());
    let (mut settings, _) = Settings::open(path.clone()).unwrap();
    let cfg = settings.save(save()).unwrap();
    assert_eq!(cfg.general.cpu_window_secs, 70);
    assert_eq!(cfg.cpu.throttle_threshold_percent, 12.5);
    assert!(fs::read_to_string(&path).unwrap().contains("5 # keep me"));
    fs::remove_file(path).unwrap();
}
