# Builds DriftDock in release mode and packs it into an installer:
#   target\installer\DriftDock-<version>-setup.exe
#
# Run from anywhere:  powershell -ExecutionPolicy Bypass -File installer\build.ps1
# Needs Inno Setup 6 (https://jrsoftware.org/isinfo.php).
#
# That installer is unsigned. The Build workflow signs with SignPath, which
# takes files away and brings them back, so it builds in two steps:
#   -Step Programs   builds the programs and the uninstaller and puts them in
#                    target\signing\unsigned
#   -Step Installer  packs the signed ones from target\signing\signed

param([ValidateSet('All', 'Programs', 'Installer')][string]$Step = 'All')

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

$script = Join-Path $PSScriptRoot 'driftdock.iss'
$bin = Join-Path $root 'target\dist\release'
$signing = Join-Path $root 'target\signing'
$unsigned = Join-Path $signing 'unsigned'
$signed = Join-Path $signing 'signed'
# Where driftdock.iss has Inno Setup keep the uninstaller (SignedUninstallerDir).
$uninstaller = Join-Path $signing 'uninstaller'
$programs = 'driftdock.exe', 'driftdock-settings.exe'

Push-Location $root
try {
    if ($Step -ne 'Installer') {
        # Its own target folder, so a dock running from target\release does not
        # lock the files being built.
        cargo build --release --target-dir target\dist
        if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    }

    if ($Step -eq 'Programs') {
        if (Test-Path $signing) { Remove-Item $signing -Recurse -Force }
        New-Item -ItemType Directory $unsigned, $signed, $uninstaller | Out-Null
        # Inno Setup writes out the uninstaller, then stops and asks for it to
        # be signed, so this "fails" when it works.
        & $iscc /Q /DSigned "/DAppVersion=$version" $script
        $made = @(Get-ChildItem $uninstaller -File)
        if ($made.Count -ne 1) { throw 'Inno Setup did not write out the uninstaller' }
        $global:LASTEXITCODE = 0
        Copy-Item $made[0].FullName (Join-Path $unsigned 'uninstaller.exe')
        foreach ($name in $programs) { Copy-Item (Join-Path $bin $name) $unsigned }
        Write-Host "Ready to sign: $unsigned"
        return
    }

    $options = '/Q', "/DAppVersion=$version"
    if ($Step -eq 'Installer') {
        foreach ($name in $programs + 'uninstaller.exe') {
            $status = (Get-AuthenticodeSignature (Join-Path $signed $name)).Status
            if ($status -in 'NotSigned', 'HashMismatch') { throw "$name is not signed properly ($status)" }
        }
        # Back under the name Inno Setup gave it, where it looks for it.
        $made = @(Get-ChildItem $uninstaller -File)
        if ($made.Count -ne 1) { throw 'Run -Step Programs first' }
        Copy-Item (Join-Path $signed 'uninstaller.exe') $made[0].FullName -Force
        $options += '/DSigned'
    }
    & $iscc $options $script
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
