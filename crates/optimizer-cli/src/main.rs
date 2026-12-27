#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use optimizer_core::{
    format_bytes, OptimizerConfig, OptimizerEngine, SystemMetrics, ThrottleAction,
};
use platform_api::{PlatformBackend, RamCleanTier};
use platform_windows::WindowsPlatform;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "optimizer-cli",
    about = "Lightweight Windows desktop optimizer in Rust (RAM reclaim + reversible CPU throttling)",
    version
)]
struct Cli {
    /// Optional path to TOML configuration file
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SortBy {
    Cpu,
    Ram,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ActionArg {
    Alert,
    BelowNormal,
    EcoQos,
    IdleAndEcoQos,
}

impl From<ActionArg> for ThrottleAction {
    fn from(value: ActionArg) -> Self {
        match value {
            ActionArg::Alert => ThrottleAction::Alert,
            ActionArg::BelowNormal => ThrottleAction::BelowNormal,
            ActionArg::EcoQos => ThrottleAction::EcoQos,
            ActionArg::IdleAndEcoQos => ThrottleAction::IdleAndEcoQos,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Show live memory breakdown and top processes
    Top {
        #[arg(long, default_value_t = 15)]
        limit: usize,
        #[arg(long, default_value_t = 1000)]
        sample_ms: u64,
        #[arg(long, value_enum, default_value_t = SortBy::Ram)]
        sort: SortBy,
    },
    /// Read-only system diagnosis and optimization preview
    Diagnose {
        #[arg(long, default_value_t = 1000)]
        sample_ms: u64,
    },
    /// Reclaim RAM using tiered strategy (1=working set, 2=+low-prio standby, 3=+full standby/modified)
    CleanRam {
        #[arg(long, default_value_t = 1)]
        tier: u8,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        ignore_cooldown: bool,
    },
    /// Detect high-CPU background processes and apply reversible throttling
    Optimize {
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value_t = 1500)]
        sample_ms: u64,
        #[arg(long, value_enum)]
        action: Option<ActionArg>,
    },
    /// Run background rule-based watcher (Ctrl+C cleanly restores throttled processes)
    Watch {
        /// Override polling interval in seconds
        #[arg(long)]
        interval: Option<u64>,
        /// Preview actions without applying them
        #[arg(long)]
        dry_run: bool,
    },
    /// Restore all throttled processes recorded in the restore journal
    Undo,
    /// Generate a default TOML configuration file
    ConfigInit {
        #[arg(long, default_value = "optimizer.toml")]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
}

fn load_config(path: Option<&Path>) -> Result<OptimizerConfig> {
    if let Some(p) = path {
        return OptimizerConfig::load_from_path(p)
            .with_context(|| format!("failed to load config from {}", p.display()));
    }
    let default_path = Path::new("optimizer.toml");
    if default_path.exists() {
        return OptimizerConfig::load_from_path(default_path)
            .context("failed to load ./optimizer.toml");
    }
    Ok(OptimizerConfig::default())
}

fn sample_with_cpu(
    engine: &mut OptimizerEngine,
    backend: &dyn PlatformBackend,
    sample_ms: u64,
) -> Result<SystemMetrics> {
    let _ = engine.sample(backend)?;
    thread::sleep(Duration::from_millis(sample_ms.max(200)));
    Ok(engine.sample(backend)?)
}

fn print_memory_header(m: &SystemMetrics) {
    println!(
        "RAM: {} used / {} total ({:.1}% available: {}) | Cache: {} | Commit: {} / {} | Elevated: {} | Fullscreen: {}",
        format_bytes(m.memory.used_physical_bytes),
        format_bytes(m.memory.total_physical_bytes),
        m.memory.available_percent(),
        format_bytes(m.memory.available_physical_bytes),
        format_bytes(m.memory.system_cache_bytes),
        format_bytes(m.memory.commit_total_bytes),
        format_bytes(m.memory.commit_limit_bytes),
        if m.is_elevated { "yes" } else { "no" },
        if m.is_fullscreen_app { "yes" } else { "no" },
    );
    println!(
        "CPU: {:.1}% total ({} logical cores) | Foreground PID: {}",
        m.total_cpu_percent,
        m.logical_cores,
        m.foreground_pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "none".to_string())
    );
}

fn print_process_table(m: &SystemMetrics, sort: SortBy, limit: usize) {
    let mut procs = m.processes.clone();
    match sort {
        SortBy::Cpu => procs.sort_by(|a, b| {
            b.instant_cpu_percent
                .partial_cmp(&a.instant_cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    b.snapshot
                        .working_set_bytes
                        .cmp(&a.snapshot.working_set_bytes)
                })
        }),
        SortBy::Ram => procs.sort_by(|a, b| {
            b.snapshot
                .working_set_bytes
                .cmp(&a.snapshot.working_set_bytes)
        }),
    }

    println!(
        "\n{:<7} {:<26} {:>7} {:>11} {:>12} {:<10} {:<4}",
        "PID", "NAME", "CPU%", "WORKING SET", "PRIORITY", "CATEGORY", "ECO"
    );
    println!("{}", "-".repeat(84));
    for p in procs.into_iter().take(limit) {
        let prio = p.snapshot.priority_class.map(|c| c.label()).unwrap_or("-");
        let eco = match p.snapshot.eco_qos {
            Some(true) => "on",
            Some(false) => "off",
            None => "-",
        };
        let mut name = p.snapshot.name;
        if name.len() > 25 {
            name.truncate(22);
            name.push_str("...");
        }
        println!(
            "{:<7} {:<26} {:>6.1}% {:>11} {:>12} {:<10} {:<4}",
            p.snapshot.key.pid,
            name,
            p.instant_cpu_percent,
            format_bytes(p.snapshot.working_set_bytes),
            prio,
            p.category.label(),
            eco
        );
    }
}

fn parse_tier(tier: u8) -> Result<RamCleanTier> {
    match tier {
        1 => Ok(RamCleanTier::Tier1WorkingSet),
        2 => Ok(RamCleanTier::Tier2LowPriorityStandby),
        3 => Ok(RamCleanTier::Tier3FullStandbyAndModified),
        other => anyhow::bail!("invalid tier {other}: expected 1, 2, or 3"),
    }
}

fn print_ram_report(report: &optimizer_core::RamCleanReport) {
    let mode = if report.dry_run { "DRY-RUN" } else { "APPLIED" };
    println!("[{mode}] RAM clean ({:?})", report.tier);
    println!(
        "  Available RAM: {} -> {} (delta: {})",
        format_bytes(report.available_before_bytes),
        format_bytes(report.available_after_bytes),
        if report.available_after_bytes >= report.available_before_bytes {
            format!(
                "+{}",
                format_bytes(report.available_after_bytes - report.available_before_bytes)
            )
        } else {
            format!(
                "-{}",
                format_bytes(report.available_before_bytes - report.available_after_bytes)
            )
        }
    );
    println!(
        "  Working set freed across {} targets: {} | Standby purged: {} | Modified flushed: {}",
        report.outcomes.len(),
        format_bytes(report.total_working_set_freed_bytes),
        report.standby_purged,
        report.modified_flushed
    );
    for o in &report.outcomes {
        if let Some(err) = &o.error {
            println!("  [skip] {} (pid={}): {}", o.name, o.pid, err);
        } else if report.dry_run {
            println!("  [plan] {} (pid={})", o.name, o.pid);
        } else {
            println!(
                "  [trim] {} (pid={}): freed {}",
                o.name,
                o.pid,
                format_bytes(o.working_set_freed_bytes)
            );
        }
    }
    for w in &report.warnings {
        println!("  [warn] {w}");
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .without_time()
        .init();

    let cli = Cli::parse();
    let backend = WindowsPlatform::new();

    match cli.command {
        Commands::ConfigInit { output, force } => {
            if output.exists() && !force {
                anyhow::bail!(
                    "{} already exists (pass --force to overwrite)",
                    output.display()
                );
            }
            OptimizerConfig::default().save_to_path(&output)?;
            println!("Wrote default configuration to {}", output.display());
        }
        Commands::Top {
            limit,
            sample_ms,
            sort,
        } => {
            let cfg = load_config(cli.config.as_deref())?;
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;
            let metrics = sample_with_cpu(&mut engine, &backend, sample_ms)?;
            print_memory_header(&metrics);
            print_process_table(&metrics, sort, limit);
        }
        Commands::Diagnose { sample_ms } => {
            let cfg = load_config(cli.config.as_deref())?;
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;
            let metrics = sample_with_cpu(&mut engine, &backend, sample_ms)?;
            print_memory_header(&metrics);
            println!(
                "Restore journal: {} ({} active entries)",
                engine.journal().path().display(),
                engine.journal().len()
            );

            let ram_plan = engine.plan_ram_clean(&metrics, RamCleanTier::Tier1WorkingSet, true);
            println!(
                "\nRAM Tier 1 candidates (working set >= {} MiB): {}",
                engine.config().ram.min_process_working_set_mb,
                ram_plan.targets.len()
            );
            for t in &ram_plan.targets {
                println!(
                    "  - {} (pid={}, {}): {}",
                    t.name,
                    t.key.pid,
                    t.category,
                    format_bytes(t.working_set_bytes)
                );
            }

            let cpu_plans = engine.plan_cpu_actions(&metrics, true, false);
            println!(
                "\nCPU throttle candidates (>= {:.1}% CPU): {}",
                engine.config().cpu.throttle_threshold_percent,
                cpu_plans.len()
            );
            for c in &cpu_plans {
                println!("  - {} (pid={}): {}", c.name, c.key.pid, c.reason);
            }
        }
        Commands::CleanRam {
            tier,
            dry_run,
            ignore_cooldown,
        } => {
            let parsed_tier = parse_tier(tier)?;
            let cfg = load_config(cli.config.as_deref())?;
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;
            let metrics = engine.sample(&backend)?;
            let plan = engine.plan_ram_clean(&metrics, parsed_tier, ignore_cooldown);
            let report = engine.execute_ram_clean(&backend, &plan, dry_run)?;
            print_ram_report(&report);
        }
        Commands::Optimize {
            dry_run,
            sample_ms,
            action,
        } => {
            let mut cfg = load_config(cli.config.as_deref())?;
            if let Some(a) = action {
                cfg.cpu.default_action = a.into();
            }
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;
            let metrics = sample_with_cpu(&mut engine, &backend, sample_ms)?;
            let plans = engine.plan_cpu_actions(&metrics, true, false);
            if plans.is_empty() {
                println!(
                    "No actionable background processes above {:.1}% CPU.",
                    engine.config().cpu.throttle_threshold_percent
                );
                return Ok(());
            }
            let report = engine.execute_cpu_actions(&backend, &metrics, &plans, dry_run);
            let mode = if report.dry_run { "DRY-RUN" } else { "APPLIED" };
            println!(
                "[{mode}] CPU optimization ({} targets):",
                report.outcomes.len()
            );
            for o in report.outcomes {
                println!(
                    "  - {} (pid={}): applied={} | {}",
                    o.name, o.pid, o.applied, o.detail
                );
            }
        }
        Commands::Watch { interval, dry_run } => {
            let mut cfg = load_config(cli.config.as_deref())?;
            if let Some(secs) = interval {
                cfg.general.poll_interval_secs = secs.max(1);
            }
            let poll_secs = cfg.general.poll_interval_secs.max(1);
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;

            // Clean up stale entries from a previous crash on startup.
            let initial_restore = engine.recover_watch(&backend, dry_run);
            for failure in initial_restore.failed {
                eprintln!("[startup] {failure}");
            }
            if !initial_restore.restored.is_empty() || !initial_restore.pruned_stale.is_empty() {
                println!(
                    "Recovered previous session journal: restored={}, pruned={}",
                    initial_restore.restored.len(),
                    initial_restore.pruned_stale.len()
                );
            }

            let running = Arc::new(AtomicBool::new(true));
            let flag = Arc::clone(&running);
            ctrlc::set_handler(move || {
                flag.store(false, Ordering::SeqCst);
            })
            .context("failed to install Ctrl+C handler")?;

            println!(
                "Watching every {}s (dry_run={}) — press Ctrl+C to stop and restore all throttled processes.",
                poll_secs, dry_run
            );

            while running.load(Ordering::SeqCst) {
                let metrics = engine.sample(&backend)?;

                // Restore any throttled app that regained user focus.
                if !dry_run {
                    let focused = engine.restore_focused(&backend, &metrics);
                    for failure in focused.failed {
                        eprintln!("[restore-focus] {failure}");
                    }
                    for label in focused.restored {
                        println!("[restore-focus] {label}");
                    }
                }

                // Auto Tier 1 RAM trim when available RAM drops below threshold.
                let trigger_pct = engine.config().ram.auto_trim_below_available_percent;
                if trigger_pct > 0 && metrics.memory.available_percent() < trigger_pct as f64 {
                    let plan =
                        engine.plan_ram_clean(&metrics, RamCleanTier::Tier1WorkingSet, false);
                    if !plan.targets.is_empty() {
                        let report = engine.execute_ram_clean(&backend, &plan, dry_run)?;
                        print_ram_report(&report);
                    }
                }

                // Auto CPU throttle for sustained background hogs.
                let cpu_plans = engine.plan_cpu_actions(&metrics, false, true);
                if !cpu_plans.is_empty() {
                    let report =
                        engine.execute_cpu_actions(&backend, &metrics, &cpu_plans, dry_run);
                    for o in report.outcomes {
                        println!(
                            "[cpu] {} (pid={}): applied={} | {}",
                            o.name, o.pid, o.applied, o.detail
                        );
                    }
                }

                for _ in 0..(poll_secs * 10) {
                    if !running.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }

            if !dry_run && !engine.journal().is_empty() {
                let restored = engine.restore_all(&backend);
                for failure in &restored.failed {
                    eprintln!("[shutdown] {failure}");
                }
                println!(
                    "Shutdown restore: restored={}, pruned={}, failed={}",
                    restored.restored.len(),
                    restored.pruned_stale.len(),
                    restored.failed.len()
                );
            }
        }
        Commands::Undo => {
            let cfg = load_config(cli.config.as_deref())?;
            let mut engine = OptimizerEngine::new(cfg).context("cannot load restore journal")?;
            let report = engine.restore_all(&backend);
            println!(
                "Undo complete: restored={}, pruned_stale={}, failed={}",
                report.restored.len(),
                report.pruned_stale.len(),
                report.failed.len()
            );
            for s in report.restored {
                println!("  [restored] {s}");
            }
            for s in report.pruned_stale {
                println!("  [pruned]   {s}");
            }
            for s in report.failed {
                println!("  [failed]   {s}");
            }
        }
    }

    Ok(())
}

#[test]
fn watch_accepts_dry_run() {
    let cli = Cli::try_parse_from(["optimizer-cli", "watch", "--dry-run"]).unwrap();
    assert!(matches!(cli.command, Commands::Watch { dry_run: true, .. }));
}
