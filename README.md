<p align="center">
  <img src="installer/logo.png" width="72" height="72" alt="">
</p>

<h1 align="center">Pulse Desktop Optimizer</h1>

<p align="center">
  See which Windows apps are using CPU and memory, then choose which background processes to adjust.
</p>

<p align="center">
  <strong><a href="https://github.com/shubhamsharmayo/Pulse/releases">Download for Windows x64</a></strong>
  · <a href="#first-run">First run</a>
  · <a href="#command-line">CLI</a>
  · <a href="#build-from-source">Build from source</a>
</p>

![Pulse dashboard showing live CPU and memory usage, process counts, and the apps using the most RAM](screenshots/main.png)

## Install

Pulse runs on **Windows 10 and 11 x64**. Open [GitHub Releases](https://github.com/shubhamsharmayo/Pulse/releases) and choose a file under **Assets**.

| Download | How to use it |
| --- | --- |
| **`Pulse-Setup-x64.exe`** | Run the installer for your Windows account. It adds Pulse to the Start menu and offers a desktop shortcut. |
| **`Pulse-windows-x64.zip`** | Extract the ZIP to a writable folder. Keep `WebView2Loader.dll` beside `Pulse.exe` and double-click `Pulse.exe`. |

Both editions use Microsoft Edge WebView2. If the runtime is missing, the installer offers to download it. Choose the portable ZIP if you already have WebView2 and want to skip setup.

> [!NOTE]
> The current Windows builds are unsigned. Windows may show an unknown publisher warning.

## First run

The desktop app starts in monitoring mode. **Eligible** means a process matches your rules. Pulse waits for your confirmation before changing it.

1. Open **Processes** to sort by CPU or memory, or search by name or process ID (PID).
2. When the dashboard shows **Quick optimize**, select it to review the suggestions. Uncheck any processes you want to leave alone.
3. Choose **Apply selected**. Pulse rechecks each selection before applying changes. See **Activity log** for this session’s results.

<details>
<summary>Explore the process list, memory cleaner, CPU optimizer, and activity log</summary>

| Processes | Memory cleaner |
| --- | --- |
| ![Searchable process list with CPU, memory, and protection status](screenshots/2.png) | ![Memory cleaner showing available RAM and eligible background processes](screenshots/4.png) |
| **CPU optimizer** | **Activity log** |
| ![CPU optimizer showing a process above the threshold and the Undo all control](screenshots/5.png) | ![Activity log with a link to the CPU restore journal](screenshots/3.png) |

</details>

## What Pulse changes

### Memory cleaner

Pulse asks Windows to release RAM held by selected background processes. By default, it lists up to **25 processes** using at least **150 MiB** each, largest first.

The list shows current usage. Actual savings vary. **Memory trims can’t be undone.** If the app needs that data again, Windows may have to reload it, which can briefly slow the app down.

### CPU optimizer

By default, a background process qualifies when its rolling average stays at or above **15% of total CPU capacity for 20 seconds**. Pulse can lower its priority so other apps get CPU time first, request Windows efficiency mode (EcoQoS), or do both. Choose **Alert only** in Settings if you just want to flag busy processes.

Pulse saves the original settings before making CPU changes. **Closing Pulse leaves those changes in effect** until the process exits or you restore them. Use **CPU optimizer → Undo all → Restore all**, even after reopening Pulse.

### Protected apps

Pulse skips the foreground process, critical Windows processes, and known anti-cheat services. To protect a background app, add its executable name (for example, `studio.exe`) under **Settings → Protected apps** and select **Save settings**. Use one name per line.

## Settings and recovery

The packaged app stores `optimizer.toml` and, by default, `restore_journal.json` beside `Pulse.exe`. The installer uses `%LOCALAPPDATA%\Programs\Pulse Desktop Optimizer`. See [optimizer.example.toml](optimizer.example.toml) for the available rules.

- Keep the restore journal until you've restored any pending CPU changes.
- If you edit the configuration outside Pulse, reopen the app to load it.
- To uninstall, first restore any CPU changes you want to reverse, then remove **Pulse Desktop Optimizer** from **Windows Settings → Apps**. The uninstaller leaves your settings and restore journal in place.

## Command line

The CLI is a separate Rust package. With [Rust set up](#build-from-source), run these read-only examples from the repository root in PowerShell.

```powershell
cargo run -p optimizer-cli -- top --sort cpu --limit 15
cargo run -p optimizer-cli -- diagnose
cargo run -p optimizer-cli -- clean-ram --tier 1 --dry-run
cargo run -p optimizer-cli -- optimize --dry-run
cargo run -p optimizer-cli -- watch --dry-run
```

Remove `--dry-run` when you’re ready to apply changes.

| Command | Behavior |
| --- | --- |
| `clean-ram --tier 1` | Trims eligible working sets. Tiers 2 and 3 add system-wide memory operations that require administrator privileges. |
| `optimize` | Checks CPU usage once over a short sample, without waiting for the sustained threshold. |
| `watch` | Uses the sustained CPU rule and trims memory when available RAM falls below 15% by default. Press **Ctrl+C** to stop and restore tracked CPU settings. |
| `undo` | Restores CPU settings from the current journal. |

The CLI reads settings and the default journal from its working directory. To share them with the desktop app, run the compiled CLI from the folder containing `Pulse.exe`. Use only one tool at a time to apply changes.

## Build from source

The desktop app and CLI use the same [Rust engine](crates/optimizer-core) and [Windows backend](crates/platform-windows). Run the commands below from the repository root on Windows.

### MSVC

Install stable Rust and the Visual Studio C++ build tools with the Windows SDK.

```powershell
cargo test --workspace --locked
cargo run --release --locked -p optimizer-gui
```

### GNU toolchain and release packages

With Rustup installed, use the included PowerShell scripts to build the x64 portable package without MSVC.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component llvm-tools
.\cargo-gnu.ps1 test --workspace --locked
.\cargo-gnu.ps1 run -p optimizer-cli '--' diagnose
.\build-gui.ps1
```

The GUI build writes `Pulse.exe`, `WebView2Loader.dll`, and `Pulse-windows-x64.zip` to the repository root. Close the portable app before rebuilding.

To create `Pulse-Setup-x64.exe`, install Inno Setup 6.7.4 and run `.\build-installer.ps1`. The script builds the GUI, downloads the Microsoft WebView2 bootstrapper if needed, and verifies its publisher before packaging it.

## Report a bug

[Open an issue](https://github.com/shubhamsharmayo/Pulse/issues) with your Windows version, Pulse version, steps to reproduce the problem, and what you expected to happen. Remove personal details from screenshots and logs before sharing them.

## License

The [Cargo workspace](Cargo.toml) lists the MIT License and Apache License 2.0 as alternatives (`MIT OR Apache-2.0`).
