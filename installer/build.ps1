# Builds DriftDock in release mode and packs it into an installer:
#   target\installer\DriftDock-<version>-setup.exe
#
# Run from anywhere:  powershell -ExecutionPolicy Bypass -File installer\build.ps1
# Needs Inno Setup 6 (https://jrsoftware.org/isinfo.php).

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

# The version comes from Cargo.toml, so the installer, the program and the
# release tag (v<version>) always agree.
$manifest = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'No version in Cargo.toml' }
$version = $Matches[1]

$iscc = @(
    (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source,
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found. Install it from https://jrsoftware.org/isinfo.php' }

Push-Location $root
try {
    # Its own target folder, so a dock running from target\release does not
    # lock the files being built.
    cargo build --release --target-dir target\dist
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

    & $iscc /Q "/DAppVersion=$version" (Join-Path $PSScriptRoot 'driftdock.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
} finally {
    Pop-Location
}

$out = Join-Path $root "target\installer\DriftDock-$version-setup.exe"
$hash = (Get-FileHash $out -Algorithm SHA256).Hash.ToLower()
Write-Host ""
Write-Host "Built $out"
Write-Host "  $([math]::Round((Get-Item $out).Length / 1MB, 2)) MB, SHA-256 $hash"
Write-Host ""
Write-Host "To release it: bump the version in Cargo.toml, push, then run the Build workflow on GitHub with 'Publish a release' ticked."
