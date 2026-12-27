# Rust Desktop Optimizer

A lightweight, safety-first Windows 10/11 desktop optimizer written in Rust. It reclaims RAM from idle background processes and reduces sustained CPU usage from unnecessary background apps using reversible throttling (priority lowering + Windows Efficiency Mode / EcoQoS).

![Pulse](screenshots/main.png)

## Windows installer

Run **Pulse-Setup-x64.exe** on Windows 10 or 11 x64. Setup installs Pulse for the current user under `%LOCALAPPDATA%\Programs\Pulse Desktop Optimizer`, adds a Start menu entry and offers a desktop shortcut. If WebView2 is missing, Setup asks before downloading the runtime from Microsoft. Remove Pulse through Windows Settings > Apps. User-created settings and restore journals are preserved.

To rebuild, install Inno Setup 6.7.4, set up the Rust GNU tools below, then run `.\build-installer.ps1`. Use `-Compiler <path-to-ISCC.exe>` for a portable compiler. The first build downloads the Microsoft WebView2 bootstrapper and verifies its publisher before bundling it. The app icon is in `crates/optimizer-gui/Pulse.ico`. Close the portable app before rebuilding.

## Pulse desktop app

Extract **Pulse-windows-x64.zip** to a writable folder and double-click **Pulse.exe**. Keep `WebView2Loader.dll` beside it. The app uses the Microsoft Edge WebView2 Runtime on Windows 10 or 11. Its interface is embedded in the executable and runs locally without a web server.

The dashboard monitors CPU, memory and process activity. **Quick optimize** opens a checklist. Select the actions you want and choose **Apply selected**. The engine rechecks eligibility and process identities before applying the selection.

- **Processes** supports sorting, filtering and search by executable name or PID.
- **Memory cleaner** trims background working sets. Current usage is not a savings estimate. Windows may reload pages later. There is no undo for a trim.
- **CPU optimizer** uses sustained load rules. Use **Undo all** to review and restore CPU changes, including those from a previous session. Closing Pulse leaves CPU changes in effect until restored or the process exits.
- **Settings** edits `optimizer.toml`. Settings and the default restore journal live next to the packaged executable. Run CLI commands from the same folder to share them. Avoid making changes from multiple instances or the CLI watcher simultaneously.
- **Activity log** shows results for the current session. The GUI never starts the CLI watcher or purges standby memory.

To build with MSVC, use `cargo run --release -p optimizer-gui` from the workspace root. For the GNU toolchain, use the packaging script below so that the correct Windows linker and runtime DLL are used.

## Workspace Structure

- `crates/platform-api` — Platform traits (`ProcessEnumerator`, `MemoryReclaimer`, `ProcessController`), identity-safe `ProcessKey`, and `MockPlatform` for unit tests.
- `crates/platform-windows` — Win32/NT backend using the official `windows` crate with minimal, audited `unsafe` wrappers.
- `crates/optimizer-core` — Rolling CPU telemetry, immutable system/anti-cheat safety lists, TOML rule engine, cooldowns, tiered RAM reclamation planner, and crash-safe JSON restore journal.
- `crates/optimizer-cli` — CLI tool (`top`, `diagnose`, `clean-ram`, `optimize`, `watch`, `undo`, `config-init`).
- `crates/optimizer-gui` — Pulse desktop window, WebView2 dashboard and Rust worker for monitoring and reviewed actions.
- `crates/test-burner` — Safe dummy workload generator for verifying RAM trim and CPU throttling without touching real desktop apps.

## Windows builds without MSVC

If Cargo cannot find `link.exe`, run these commands in PowerShell from the workspace root.
The helper uses the Rust GNU toolchain and LLVM for this invocation only.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component llvm-tools
.\build-gui.ps1
.\cargo-gnu.ps1 test --workspace --locked
.\cargo-gnu.ps1 run -p optimizer-cli -- diagnose
```

## Quick Start

```powershell
# Run unit tests
cargo test

# Inspect live memory breakdown and top processes (read-only)
cargo run -p optimizer-cli -- top --sort cpu --limit 15

# Preview what RAM trim & CPU throttling would target (read-only)
cargo run -p optimizer-cli -- diagnose

# Preview a safe Tier 1 RAM working-set trim
cargo run -p optimizer-cli -- clean-ram --tier 1 --dry-run

# Apply Tier 1 RAM working-set trim (non-elevated)
cargo run -p optimizer-cli -- clean-ram --tier 1

# Optional deep standby-list purge (requires Administrator prompt)
cargo run -p optimizer-cli -- clean-ram --tier 2

# Preview / apply reversible CPU throttling on background hogs
cargo run -p optimizer-cli -- optimize --dry-run
cargo run -p optimizer-cli -- optimize

# Restore every throttled process back to its original priority & EcoQoS state
cargo run -p optimizer-cli -- undo

# Generate an editable TOML config
cargo run -p optimizer-cli -- config-init --output optimizer.toml

# Run rule-based background watcher (Ctrl+C restores all throttled processes)
cargo run -p optimizer-cli -- watch
```

## Safety Guardrails

- **Immutable denylist:** Kernel processes (`PID 0/4`), critical Windows services (`csrss.exe`, `winlogon.exe`, `lsass.exe`, `dwm.exe`, `svchost.exe`, `explorer.exe`, Defender, audio graph), Session 0 services (configurable), and anti-cheat services are never modified.
- **Active app protection:** The foreground window process, allowlisted apps, and fullscreen apps/games (`pause_on_fullscreen = true`) are skipped.
- **PID-reuse immunity:** All process operations and restore journal entries verify `(pid, creation_time_100ns)`.
- **Least privilege:** Normal monitoring, Tier 1 working-set trim, and user-process priority/EcoQoS throttling require no Administrator rights.
