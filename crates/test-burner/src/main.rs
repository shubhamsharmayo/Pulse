#![forbid(unsafe_code)]

use clap::Parser;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Parser)]
#[command(
    name = "test-burner",
    about = "Safe dummy workload for testing RAM trimming and CPU throttling"
)]
struct Args {
    /// Megabytes of RAM to allocate and touch (commits pages into working set)
    #[arg(long, default_value_t = 256)]
    ram_mb: usize,

    /// Number of CPU-spinning threads
    #[arg(long, default_value_t = 1)]
    cpu_threads: usize,

    /// Auto-exit after this many seconds
    #[arg(long, default_value_t = 30)]
    duration_secs: u64,
}

fn main() {
    let args = Args::parse();
    let pid = std::process::id();
    println!(
        "test-burner started: pid={pid} ram_mb={} cpu_threads={} duration_secs={}",
        args.ram_mb, args.cpu_threads, args.duration_secs
    );

    // Allocate and touch every 4 KiB page so OS commits real physical memory.
    let total_bytes = args.ram_mb.saturating_mul(1024 * 1024);
    let mut buffer = vec![0u8; total_bytes];
    for chunk in buffer.chunks_mut(4096) {
        chunk[0] = 42;
    }
    black_box(&buffer);

    let stop = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(args.cpu_threads);
    for tid in 0..args.cpu_threads {
        let stop_flag = Arc::clone(&stop);
        handles.push(thread::spawn(move || {
            let mut acc: u64 = tid as u64 + 1;
            while !stop_flag.load(Ordering::Relaxed) {
                acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                black_box(acc);
            }
        }));
    }

    let deadline = Instant::now() + Duration::from_secs(args.duration_secs);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(200));
    }

    stop.store(true, Ordering::Relaxed);
    for h in handles {
        let _ = h.join();
    }
    black_box(&buffer);
    println!("test-burner exiting: pid={pid}");
}
