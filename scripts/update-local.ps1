<#
.SYNOPSIS
    Builds and deploys the local native Rust 'ce' CLI binary and stages it into vscode-extension/bin.

.DESCRIPTION
    Compiles `cli/Cargo.toml` in Release mode (`ce-cli`), gracefully stops any background `ce` daemon
    processes holding file locks, installs `ce.exe` into `%LOCALAPPDATA%\CodeExplorer\bin\ce.exe` (adding
    it to User PATH if missing), and copies `ce.exe` into `vscode-extension\bin\ce.exe` for local VS Code testing.

.PARAMETER BumpPatch
    Automatically increments the PATCH version via bump-version.ps1 before building.

.EXAMPLE
    pwsh scripts/update-local.ps1
    pwsh scripts/update-local.ps1 -BumpPatch
#>

[CmdletBinding()]
param(
    [switch]$BumpPatch
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$rootDir = (Resolve-Path (Join-Path $scriptDir "..")).Path
$cargoManifest = Join-Path $rootDir "cli\Cargo.toml"
$binName = if ($IsWindows -or $env:OS -eq "Windows_NT") { "ce.exe" } else { "ce" }
$builtBin = Join-Path $rootDir "cli\target\release\$binName"
$extBinDir = Join-Path $rootDir "vscode-extension\bin"
$installDir = if ($env:CE_INSTALL_DIR) {
    $env:CE_INSTALL_DIR
} elseif ($IsWindows -or $env:OS -eq "Windows_NT") {
    Join-Path $env:LOCALAPPDATA "CodeExplorer\bin"
} else {
    Join-Path $HOME ".local/bin"
}

Write-Host "=== CodeExplorer Native Rust Local Updater ===" -ForegroundColor Cyan
Write-Host "Workspace: $rootDir"

if ($BumpPatch) {
    $bumpScript = Join-Path $rootDir ".agents\skills\versioning\scripts\bump-version.ps1"
    if (Test-Path $bumpScript) {
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $bumpScript -Type patch
    }
}

Write-Host "`nBuilding native Rust CLI (cargo build --release)..." -ForegroundColor Cyan
$staleBuiltBin = "$builtBin.old"
if (Test-Path $staleBuiltBin) {
    Remove-Item -Path $staleBuiltBin -Force -ErrorAction SilentlyContinue
}
if (Test-Path $builtBin) {
    # Windows allows renaming a running .exe; moving it out of the way prevents
    # auto-respawning MCP/IDE hosts from locking `$builtBin` during the final link.
    Move-Item -Path $builtBin -Destination $staleBuiltBin -Force -ErrorAction SilentlyContinue
}
& cargo build --release --manifest-path $cargoManifest -p ce-cli
if ($LASTEXITCODE -ne 0) {
    if ((-not (Test-Path $builtBin)) -and (Test-Path $staleBuiltBin)) {
        Move-Item -Path $staleBuiltBin -Destination $builtBin -Force -ErrorAction SilentlyContinue
    }
    Write-Host "Error: cargo build failed with exit code $LASTEXITCODE." -ForegroundColor Red
    exit $LASTEXITCODE
}
Remove-Item -Path $staleBuiltBin -Force -ErrorAction SilentlyContinue

if (-not (Test-Path $builtBin)) {
    throw "Built binary not found at: $builtBin"
}

Write-Host "`nDeploying '$binName' to $installDir and $extBinDir..." -ForegroundColor Cyan
New-Item -ItemType Directory -Path $installDir -Force | Out-Null
New-Item -ItemType Directory -Path $extBinDir -Force | Out-Null

$targetInstalled = Join-Path $installDir $binName
$targetStagedExt = Join-Path $extBinDir $binName
$cargoBinDir = Join-Path $HOME ".cargo\bin"
$targetCargoBin = if (Test-Path $cargoBinDir) { Join-Path $cargoBinDir $binName } else { $null }
$ce2BinName = if ($binName -eq "ce.exe") { "ce2.exe" } else { "ce2" }
$legacyCe2Bin = if (Test-Path $cargoBinDir) { Join-Path $cargoBinDir $ce2BinName } else { $null }

$killer = Start-Job -ScriptBlock {
    while ($true) {
        Get-Process ce, ce2 -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 75
    }
}

try {
    Start-Sleep -Milliseconds 150
    Copy-Item -Path $builtBin -Destination $targetInstalled -Force
    Copy-Item -Path $builtBin -Destination $targetStagedExt -Force
    if ($targetCargoBin) {
        Copy-Item -Path $builtBin -Destination $targetCargoBin -Force
    }
    if ($legacyCe2Bin -and (Test-Path $legacyCe2Bin)) {
        Remove-Item -Path $legacyCe2Bin -Force
    }
} finally {
    Stop-Job $killer -ErrorAction SilentlyContinue
    Remove-Job $killer -ErrorAction SilentlyContinue
}

if ($IsWindows -or $env:OS -eq "Windows_NT") {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -notlike "*$installDir*") {
        Write-Host "Adding $installDir to User PATH..." -ForegroundColor Yellow
        [Environment]::SetEnvironmentVariable("Path", "$userPath;$installDir", "User")
        $env:Path = "$env:Path;$installDir"
    }
} else {
    chmod +x $targetInstalled $targetStagedExt
}

Write-Host "`nVerification:" -ForegroundColor Cyan
$verOutput = & $targetInstalled --version
Write-Host "Installed CLI:       $verOutput ($targetInstalled)" -ForegroundColor Green
Write-Host "Staged Extension:    $targetStagedExt" -ForegroundColor Green
Write-Host "`n✓ Native CodeExplorer local tool and VS Code binary updated successfully!" -ForegroundColor Green
