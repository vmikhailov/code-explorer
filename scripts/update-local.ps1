<#
.SYNOPSIS
    Builds and deploys the local native Rust 'ce' CLI binary and stages it into vscode-extension/bin.

.DESCRIPTION
    Compiles `cli/Cargo.toml` in Release mode (`ce-cli`), gracefully stops any background `ce` daemon
    processes holding file locks, installs `ce.exe` into `%LOCALAPPDATA%\CodeExplorer\bin\ce.exe` (adding
    it to User PATH if missing), and copies `ce.exe` into `vscode-extension\bin\ce.exe` for local VS Code testing.

.PARAMETER BumpPatch
    Automatically increments the PATCH version via bump-version.ps1 before building.

.PARAMETER Force
    Forces a full `cargo build --release` and redeploy even if `ce.exe` is already newer than all CLI sources.

.EXAMPLE
    pwsh scripts/update-local.ps1
    pwsh scripts/update-local.ps1 -BumpPatch
    pwsh scripts/update-local.ps1 -Force
#>

[CmdletBinding()]
param(
    [switch]$BumpPatch,
    [switch]$Force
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

function Get-LatestCliSourceInfo {
    param([string]$CliRoot)

    $skipDirs = [System.Collections.Generic.HashSet[string]]::new(
        [System.StringComparer]::OrdinalIgnoreCase
    )
    foreach ($d in @("target", ".git", "node_modules", ".ce", ".codeexplorer")) {
        [void]$skipDirs.Add($d)
    }

    $latestUtc = [DateTime]::MinValue
    $latestPath = $null

    $stack = [System.Collections.Generic.Stack[string]]::new()
    $stack.Push($CliRoot)

    while ($stack.Count -gt 0) {
        $dir = $stack.Pop()
        foreach ($sub in [System.IO.Directory]::EnumerateDirectories($dir)) {
            $name = [System.IO.Path]::GetFileName($sub)
            if (-not $skipDirs.Contains($name)) {
                $stack.Push($sub)
            }
        }
        foreach ($file in [System.IO.Directory]::EnumerateFiles($dir)) {
            $wt = [System.IO.File]::GetLastWriteTimeUtc($file)
            if ($wt -gt $latestUtc) {
                $latestUtc = $wt
                $latestPath = $file
            }
        }
    }

    return [PSCustomObject]@{
        LastWriteTimeUtc = $latestUtc
        Path             = $latestPath
    }
}

$cliDir = Join-Path $rootDir "cli"
$needsBuild = $true
if ((-not $Force) -and (-not $BumpPatch) -and (Test-Path $builtBin)) {
    $builtItem = Get-Item $builtBin
    $latestSrc = Get-LatestCliSourceInfo -CliRoot $cliDir
    if ($latestSrc.LastWriteTimeUtc -le $builtItem.LastWriteTimeUtc) {
        $needsBuild = $false
        Write-Host "`nCLI binary is up to date (newest source: $($latestSrc.LastWriteTimeUtc.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss')), binary: $($builtItem.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss'))). Skipping cargo build." -ForegroundColor Green
    } else {
        $relSrc = [System.IO.Path]::GetRelativePath($rootDir, $latestSrc.Path)
        Write-Host "`nDetected newer CLI source ($relSrc @ $($latestSrc.LastWriteTimeUtc.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss'))) -> rebuilding..." -ForegroundColor Cyan
    }
}

if ($needsBuild) {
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
}

if (-not (Test-Path $builtBin)) {
    throw "Built binary not found at: $builtBin"
}

$targetInstalled = Join-Path $installDir $binName
$targetStagedExt = Join-Path $extBinDir $binName
$cargoBinDir = Join-Path $HOME ".cargo\bin"
$targetCargoBin = if (Test-Path $cargoBinDir) { Join-Path $cargoBinDir $binName } else { $null }
$ce2BinName = if ($binName -eq "ce.exe") { "ce2.exe" } else { "ce2" }
$legacyCe2Bin = if (Test-Path $cargoBinDir) { Join-Path $cargoBinDir $ce2BinName } else { $null }

function Test-BinaryUpToDate {
    param([System.IO.FileInfo]$Source, [string]$DestPath)
    if (-not (Test-Path $DestPath)) { return $false }
    $dest = Get-Item $DestPath
    return ($dest.Length -eq $Source.Length) -and ($dest.LastWriteTimeUtc -ge $Source.LastWriteTimeUtc)
}

$builtInfo = Get-Item $builtBin
$deployTargets = @($targetInstalled, $targetStagedExt)
if ($targetCargoBin) { $deployTargets += $targetCargoBin }

$needsDeploy = $Force -or $needsBuild -or ($legacyCe2Bin -and (Test-Path $legacyCe2Bin))
if (-not $needsDeploy) {
    foreach ($t in $deployTargets) {
        if (-not (Test-BinaryUpToDate -Source $builtInfo -DestPath $t)) {
            $needsDeploy = $true
            break
        }
    }
}

if ($needsDeploy) {
    Write-Host "`nDeploying '$binName' to $installDir and $extBinDir..." -ForegroundColor Cyan
    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    New-Item -ItemType Directory -Path $extBinDir -Force | Out-Null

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
} else {
    Write-Host "`nAll installed copies of '$binName' are already up to date. Skipping deploy." -ForegroundColor Green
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
