# Build Pulse-Setup-x64.exe with Inno Setup 6.7.4 or later.
[CmdletBinding()]
param(
    [string]$Compiler,
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if (!$Compiler) {
        $Compiler = @(
            'target\inno\ISCC.exe'
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            ("{0}\Inno Setup 6\ISCC.exe" -f [Environment]::GetFolderPath('ProgramFilesX86'))
            (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
        ) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
    }
    if (!$Compiler) { throw 'Install Inno Setup 6.7.4 or specify -Compiler with the path to ISCC.exe.' }
    if (!$SkipBuild) { & .\build-gui.ps1 }
    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(\d+\.\d+\.\d+)"' |
        Select-Object -First 1).Matches.Groups[1].Value
    if (!$version) { throw 'Expected a three-part version in Cargo.toml.' }

    # Only run the bootstrapper on the destination PC if WebView2 is missing
    # and the installing user agrees. Keep a verified copy for offline builds.
    New-Item -ItemType Directory -Force -Path target | Out-Null
    $bootstrapper = 'target\MicrosoftEdgeWebview2Setup.exe'
    if (!(Test-Path -LiteralPath $bootstrapper)) {
        Invoke-WebRequest -UseBasicParsing -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $bootstrapper
    }
    $signature = Get-AuthenticodeSignature -FilePath $bootstrapper
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )CN=Microsoft Corporation(,|$)') {
        throw "WebView2 signature verification failed. Check $bootstrapper."
    }

    & $Compiler "/DAppVersion=$version" 'installer\Pulse.iss'
    if ($LASTEXITCODE) { throw "Inno Setup failed (exit $LASTEXITCODE)." }
    Get-Item -LiteralPath '.\Pulse-Setup-x64.exe'
} finally {
    Pop-Location
}
