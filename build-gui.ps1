# Package the x64 GNU build beside the workspace configuration. Requires the
# Rust GNU toolchain and llvm-tools described in README.md.
$ErrorActionPreference = "Stop"
$oldLinker = $env:PULSE_LINKER
Push-Location $PSScriptRoot
try {
    $rustup = Join-Path $HOME ".cargo\bin\rustup.exe"
    $toolchain = "stable-x86_64-pc-windows-gnu"
    $sysroot = & $rustup run $toolchain rustc --print sysroot
    if ($LASTEXITCODE) { throw "Install the GNU Rust toolchain first." }
    $runtime = Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu"
    $linker = Join-Path $runtime "bin\rust-lld.exe"
    $crt = Join-Path $runtime "lib\self-contained"

    # Keep LLVM's import libraries and PE linker together. The bundled GNU ld
    # can leave unresolved imports at startup when linking the WebView2 host.
    $options = @("rustc", "-p", "optimizer-gui", "--release", "--locked",
        "--message-format=json-render-diagnostics", "--",
        "-C", "linker=$linker", "-C", "linker-flavor=ld.lld",
        "-C", "link-arg=-mi386pep", "-L", $crt)
    $env:PULSE_LINKER = "rust-lld"
    $messages = & .\cargo-gnu.ps1 @options
    if ($LASTEXITCODE) { throw "GUI build failed." }
    $loader = $null
    $exe = $null
    foreach ($line in $messages) {
        $msg = ConvertFrom-Json -InputObject $line
        if ($msg.reason -eq "build-script-executed" -and $msg.package_id -match "webview2-com-sys") {
            $loader = Join-Path $msg.out_dir "x64\WebView2Loader.dll"
        }
        if ($msg.reason -eq "compiler-artifact" -and $msg.target.name -eq "optimizer-gui") {
            $exe = $msg.executable
        }
    }
    if (!$exe -or !$loader) { throw "Missing executable or WebView2 loader in Cargo output." }
    Copy-Item -LiteralPath $loader -Destination ".\WebView2Loader.dll" -Force
    Copy-Item -LiteralPath $exe -Destination ".\Pulse.exe" -Force
    Compress-Archive -LiteralPath ".\Pulse.exe", ".\WebView2Loader.dll" -DestinationPath ".\Pulse-windows-x64.zip" -Force
    Write-Host "Ready: Pulse.exe and Pulse-windows-x64.zip"
} finally {
    $env:PULSE_LINKER = $oldLinker
    Pop-Location
}
