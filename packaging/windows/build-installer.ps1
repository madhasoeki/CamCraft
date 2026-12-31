param(
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
$DesktopDir = Join-Path $RepoRoot "desktop"
$ReleaseDir = Join-Path $DesktopDir "target\release"
$DistDir = Join-Path $RepoRoot "dist"

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Get-Content (Join-Path $DesktopDir "Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not determine workspace version from desktop/Cargo.toml"
    }
}

Write-Host "[CamCraft] Building Windows release binaries and setup stub (v$Version)..."
Push-Location $DesktopDir
try {
    cargo build --release --locked -p camcraft-gui -p camcraft-cli -p camcraft-vcam-dshow -p camcraft-setup
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

# 1. Build portable ZIP archive
$PortableDir = Join-Path $DistDir "camcraft-desktop-windows-x86_64"
$PortableZip = Join-Path $DistDir "camcraft-desktop-windows-x86_64.zip"
if (Test-Path $PortableDir) { Remove-Item $PortableDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $PortableDir | Out-Null

Copy-Item (Join-Path $ReleaseDir "camcraft-gui.exe") $PortableDir
Copy-Item (Join-Path $ReleaseDir "camcraft-cli.exe") $PortableDir
Copy-Item (Join-Path $ReleaseDir "camcraft_vcam_dshow.dll") $PortableDir
Copy-Item (Join-Path $PSScriptRoot "camcraft.ico") $PortableDir
Copy-Item (Join-Path $PSScriptRoot "..\..\desktop\crates\camcraft-gui\assets\fonts\OFL-Inter.txt") $PortableDir
Copy-Item (Join-Path $PSScriptRoot "register-vcam.bat") $PortableDir
Copy-Item (Join-Path $PSScriptRoot "unregister-vcam.bat") $PortableDir
Compress-Archive -Path (Join-Path $PortableDir "*") -DestinationPath $PortableZip -Force
Remove-Item $PortableDir -Recurse -Force

# 2. Build self-extracting CamCraft-Setup-v<Version>-x86_64.exe (PE stub + compressed payload ZIP)
$PayloadDir = Join-Path $DistDir "_setup_payload"
$PayloadZip = Join-Path $DistDir "_setup_payload.zip"
$SetupStub = Join-Path $ReleaseDir "camcraft-setup.exe"
$SetupOut = Join-Path $DistDir "CamCraft-Setup-v$Version-x86_64.exe"

if (Test-Path $PayloadDir) { Remove-Item $PayloadDir -Recurse -Force }
if (Test-Path $PayloadZip) { Remove-Item $PayloadZip -Force }
New-Item -ItemType Directory -Force -Path $PayloadDir | Out-Null

Copy-Item (Join-Path $ReleaseDir "camcraft-gui.exe") $PayloadDir
Copy-Item (Join-Path $ReleaseDir "camcraft-cli.exe") $PayloadDir
Copy-Item (Join-Path $ReleaseDir "camcraft_vcam_dshow.dll") $PayloadDir
Copy-Item (Join-Path $PSScriptRoot "camcraft.ico") $PayloadDir
Copy-Item (Join-Path $PSScriptRoot "..\..\desktop\crates\camcraft-gui\assets\fonts\OFL-Inter.txt") $PayloadDir
Compress-Archive -Path (Join-Path $PayloadDir "*") -DestinationPath $PayloadZip -Force

$outStream = [System.IO.File]::Open($SetupOut, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
try {
    $stubStream = [System.IO.File]::OpenRead($SetupStub)
    try {
        $stubStream.CopyTo($outStream)
    } finally {
        $stubStream.Dispose()
    }
    $zipStream = [System.IO.File]::OpenRead($PayloadZip)
    try {
        $zipStream.CopyTo($outStream)
    } finally {
        $zipStream.Dispose()
    }
} finally {
    $outStream.Dispose()
}

Remove-Item $PayloadDir -Recurse -Force
Remove-Item $PayloadZip -Force

Write-Host "[CamCraft] Created installer: $SetupOut"
Write-Host "[CamCraft] Created portable : $PortableZip"
