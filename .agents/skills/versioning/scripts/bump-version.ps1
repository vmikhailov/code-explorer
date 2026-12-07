param(
    [Parameter(Mandatory = $false)]
    [ValidateSet('patch', 'minor', 'major')]
    [string]$Type,

    [Parameter(Mandatory = $false)]
    [string]$TargetVersion,

    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..\..")).Path

$cargoTomlPath = Join-Path $repoRoot "cli\Cargo.toml"
$cargoLockPath = Join-Path $repoRoot "cli\Cargo.lock"
$pkgPath = Join-Path $repoRoot "vscode-extension\package.json"
$pkgLockPath = Join-Path $repoRoot "vscode-extension\package-lock.json"

if (-not (Test-Path $cargoTomlPath)) {
    throw "cli\Cargo.toml not found at: $cargoTomlPath"
}

# 1. Read current version from cli/Cargo.toml ([workspace.package] version = "X.Y.Z")
$cargoContent = Get-Content $cargoTomlPath -Raw
if ($cargoContent -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"') {
    $currentMajor = [int]$Matches[1]
    $currentMinor = [int]$Matches[2]
    $currentPatch = [int]$Matches[3]
    $currentVersion = "$currentMajor.$currentMinor.$currentPatch"
} else {
    throw "Unable to parse [workspace.package] version from $cargoTomlPath"
}

Write-Host "Current Version: $currentVersion" -ForegroundColor Cyan

# 2. Determine new version
if ($TargetVersion) {
    if ($TargetVersion -notmatch '^(\d+)\.(\d+)\.(\d+)$') {
        throw "TargetVersion '$TargetVersion' must follow SemVer (e.g. 2.0.1)"
    }
    $newVersion = $TargetVersion
} elseif ($Type) {
    switch ($Type) {
        'patch' {
            $newVersion = "$currentMajor.$currentMinor.$($currentPatch + 1)"
        }
        'minor' {
            $newVersion = "$currentMajor.$($currentMinor + 1).0"
        }
        'major' {
            if (-not $Force) {
                Write-Error "MAJOR version bump ($($currentMajor + 1).0.0) changes fundamental paradigms and requires explicit user consent! Pass -Force to proceed."
                exit 1
            }
            $newVersion = "$($currentMajor + 1).0.0"
        }
    }
} else {
    Write-Host "Usage:"
    Write-Host "  .\bump-version.ps1 -Type patch       # 2.0.0 -> 2.0.1 (Bug fixes / maintenance)"
    Write-Host "  .\bump-version.ps1 -Type minor       # 2.0.0 -> 2.1.0 (New user-facing features ONLY)"
    Write-Host "  .\bump-version.ps1 -Type major -Force # 2.0.0 -> 3.0.0 (Paradigm change, explicit consent required)"
    Write-Host "  .\bump-version.ps1 -TargetVersion 2.0.0"
    exit 0
}

Write-Host "Bumping to:      $newVersion ($Type)" -ForegroundColor Green

# 3. Update cli/Cargo.toml and cli/Cargo.lock workspace package versions
$newCargo = $cargoContent -replace '(?ms)(^\[workspace\.package\].*?^version\s*=\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
Set-Content -Path $cargoTomlPath -Value $newCargo -NoNewline
Write-Host "  [OK] Updated $cargoTomlPath" -ForegroundColor Gray

if (Test-Path $cargoLockPath) {
    $lockContent = Get-Content $cargoLockPath -Raw
    $updatedCargoLock = [regex]::Replace(
        $lockContent,
        '(?ms)(name\s*=\s*"ce-[a-z0-9-]+"[\r\n]+version\s*=\s*")\d+\.\d+\.\d+(")',
        ('${1}' + $newVersion + '${2}')
    )
    Set-Content -Path $cargoLockPath -Value $updatedCargoLock -NoNewline
    Write-Host "  [OK] Updated $cargoLockPath" -ForegroundColor Gray
}

# 4. Update vscode-extension/package.json
if (Test-Path $pkgPath) {
    $pkgContent = Get-Content $pkgPath -Raw
    $newPkg = $pkgContent -replace '("version":\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
    Set-Content -Path $pkgPath -Value $newPkg -NoNewline
    Write-Host "  [OK] Updated $pkgPath" -ForegroundColor Gray
}

# 5. Update vscode-extension/package-lock.json
if (Test-Path $pkgLockPath) {
    $pkgLockContent = Get-Content $pkgLockPath -Raw
    $newLock = $pkgLockContent -replace '("name":\s*"code-explorer-vscode",\s*"version":\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
    $newLock = $newLock -replace '("":\s*\{\s*"name":\s*"code-explorer-vscode",\s*"version":\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
    Set-Content -Path $pkgLockPath -Value $newLock -NoNewline
    Write-Host "  [OK] Updated $pkgLockPath" -ForegroundColor Gray
}

# 5b. Update Agent Plugin & Extension manifests
$pluginManifests = @(
    "gemini-extension.json",
    "plugins\code-explorer\plugin.json",
    "plugins\code-explorer\.claude-plugin\plugin.json",
    "plugins\code-explorer\.cursor-plugin\plugin.json",
    "plugins\code-explorer\.codex-plugin\plugin.json"
)
foreach ($relManifest in $pluginManifests) {
    $manifestPath = Join-Path $repoRoot $relManifest
    if (Test-Path $manifestPath) {
        $manifestContent = Get-Content $manifestPath -Raw
        $updatedManifest = $manifestContent -replace '("version":\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
        Set-Content -Path $manifestPath -Value $updatedManifest -NoNewline
        Write-Host "  [OK] Updated $manifestPath" -ForegroundColor Gray
    }
}

# 5c. Update Dockerfile (ARG CE_VERSION=X.Y.Z)
$dockerfilePath = Join-Path $repoRoot "Dockerfile"
if (Test-Path $dockerfilePath) {
    $dockerContent = Get-Content $dockerfilePath -Raw
    $updatedDocker = $dockerContent -replace '(ARG CE_VERSION=)\d+\.\d+\.\d+', ('${1}' + $newVersion)
    Set-Content -Path $dockerfilePath -Value $updatedDocker -NoNewline
    Write-Host "  [OK] Updated $dockerfilePath" -ForegroundColor Gray
}

# 5d. Update site/package.json, SlabHeader.tsx, and MastFooter.tsx
$sitePkgPath = Join-Path $repoRoot "site\package.json"
if (Test-Path $sitePkgPath) {
    $sitePkgContent = Get-Content $sitePkgPath -Raw
    $updatedSitePkg = $sitePkgContent -replace '("version":\s*")\d+\.\d+\.\d+(")', ('${1}' + $newVersion + '${2}')
    Set-Content -Path $sitePkgPath -Value $updatedSitePkg -NoNewline
    Write-Host "  [OK] Updated $sitePkgPath" -ForegroundColor Gray
}
$slabHeaderPath = Join-Path $repoRoot "site\src\components\SlabHeader.tsx"
if (Test-Path $slabHeaderPath) {
    $slabContent = Get-Content $slabHeaderPath -Raw
    $updatedSlab = $slabContent -replace "(const DEFAULT_VERSION = 'v)\d+\.\d+\.\d+(';)", ('${1}' + $newVersion + '${2}')
    Set-Content -Path $slabHeaderPath -Value $updatedSlab -NoNewline
    Write-Host "  [OK] Updated $slabHeaderPath" -ForegroundColor Gray
}
$mastFooterPath = Join-Path $repoRoot "site\src\components\MastFooter.tsx"
if (Test-Path $mastFooterPath) {
    $mastContent = Get-Content $mastFooterPath -Raw
    $updatedMast = $mastContent -replace "(const DEFAULT_VERSION_LABEL = '(?:CodeExplorer CLI & Extension )?v)\d+\.\d+\.\d+(';)", ('${1}' + $newVersion + '${2}')
    Set-Content -Path $mastFooterPath -Value $updatedMast -NoNewline
    Write-Host "  [OK] Updated $mastFooterPath" -ForegroundColor Gray
}

# 6. Check & synchronize CHANGELOG.md -> vscode-extension/CHANGELOG.md
$rootChangelog = Join-Path $repoRoot "CHANGELOG.md"
$extChangelog = Join-Path $repoRoot "vscode-extension\CHANGELOG.md"
if (Test-Path $rootChangelog) {
    $changelogContent = Get-Content $rootChangelog -Raw
    if ($changelogContent -match [regex]::Escape("## [$newVersion]")) {
        Copy-Item -Path $rootChangelog -Destination $extChangelog -Force
        Write-Host "  [OK] Synchronized CHANGELOG.md -> vscode-extension/CHANGELOG.md (includes [$newVersion])" -ForegroundColor Gray
    } else {
        Write-Host "  [WARN] Root CHANGELOG.md does not yet contain '## [$newVersion]'. Update CHANGELOG.md and copy to vscode-extension/CHANGELOG.md before tagging!" -ForegroundColor Yellow
    }
}

Write-Host "`nVersion bumped successfully to $newVersion!" -ForegroundColor Green
