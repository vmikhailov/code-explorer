#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Runs the exact same verification steps locally as .github/workflows/ci.yml
    so pushes and releases never fail CI unexpectedly.
#>
param(
    [switch]$SkipRust,
    [switch]$SkipWeb,
    [switch]$SkipExtension
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root

try {
    # Ensure Cargo & MinGW (if installed on Windows) are on PATH
    $extraPaths = @(
        "$env:USERPROFILE\.cargo\bin"
    )
    $mingw = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs*" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($mingw) {
        $extraPaths += (Join-Path $mingw.FullName "mingw64\bin")
    }
    foreach ($p in $extraPaths) {
        if ((Test-Path $p) -and ($env:PATH -notlike "*$p*")) {
            $env:PATH = "$p;$env:PATH"
        }
    }

    $ceBin = if ($IsWindows -or $env:OS -eq 'Windows_NT') {
        Join-Path $root 'cli\target\debug\ce.exe'
    } else {
        Join-Path $root 'cli/target/debug/ce'
    }

    if (-not $SkipRust) {
        Write-Host "`n[1/6] Clippy (workspace, -D warnings)..." -ForegroundColor Cyan
        cargo clippy --manifest-path cli/Cargo.toml --workspace --lib --bins -- -D warnings
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

        Write-Host "`n[2/6] Building native CLI (shared dev target)..." -ForegroundColor Cyan
        cargo build --manifest-path cli/Cargo.toml -p ce-cli --bin ce
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

        Write-Host "`n[3/6] Dogfooding Semantic Invariant Gates (ce scan + ce gate check)..." -ForegroundColor Cyan
        & $ceBin scan . --clear --progress quiet
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & $ceBin gate check
        if ($LASTEXITCODE -ne 0) {
            & $ceBin gate details
            exit 1
        }

        Write-Host "`n[4/6] Running full Rust workspace & cypher-sql tests..." -ForegroundColor Cyan
        cargo test --manifest-path cli/Cargo.toml --workspace
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        cargo test --manifest-path cli/crates/core/cypher-sql/Cargo.toml
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    if (-not $SkipExtension) {
        Write-Host "`n[5/6] Typechecking & testing VS Code extension (live native engine)..." -ForegroundColor Cyan
        Push-Location (Join-Path $root 'vscode-extension')
        try {
            if (Test-Path $ceBin) {
                $env:RUST_CE_BIN = $ceBin
            }
            npm run typecheck
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            npm run test
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            Pop-Location
        }
    }

    if (-not $SkipWeb) {
        Write-Host "`n[6/6] Typechecking & building website SPA..." -ForegroundColor Cyan
        Push-Location (Join-Path $root 'site')
        try {
            npm run typecheck
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            npm run build
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            Pop-Location
        }
    }

    Write-Host "`nALL CI CHECKS PASSED." -ForegroundColor Green
} finally {
    Pop-Location
}
