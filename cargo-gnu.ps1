# Run Cargo with the Windows GNU toolchain, without changing the default toolchain.
$ErrorActionPreference = "Stop"
$oldPath = $env:Path
Push-Location $PSScriptRoot
try {
    $env:Path = "$HOME\.cargo\bin;$oldPath"
    $toolchain = "stable-x86_64-pc-windows-gnu"
    $sysroot = rustup run $toolchain rustc --print sysroot
    if ($LASTEXITCODE) { throw "Install the GNU toolchain as described in README.md" }
    $bin = Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\bin"
    $tools = Join-Path $PSScriptRoot "target\llvm-tools"
    New-Item -ItemType Directory -Force -Path $tools | Out-Null
    # LLVM selects the dlltool driver by executable name.
    Copy-Item -LiteralPath "$bin\llvm-ar.exe" -Destination "$tools\dlltool.exe" -Force
    $env:Path = "$tools;$sysroot\bin;$bin\self-contained;$oldPath"
    & "$sysroot\bin\cargo.exe" @args
    $status = $LASTEXITCODE
} finally {
    $env:Path = $oldPath
    Pop-Location
}
exit $status
