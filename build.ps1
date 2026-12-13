<#
.SYNOPSIS
Builds WTAID into two self-contained folders: wtaid_lite and wtaid_full.

.DESCRIPTION
WTAID lite holds the settings window (WTAID.exe) and the overlay. It has no
text recognition: no OCR, no glyph calibration, no command line tools, and the
exes are built without a console. The folder can be zipped and sent as is.

WTAID full holds the same files plus wtaid-tools.exe, the command line tools
for probing the game API, recording telemetry and calibrating HUD glyphs.

-DebugBuild keeps debug symbols and the console, for development.

.EXAMPLE
.\build.ps1
#>
param(
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    $cargoArgs = @("build")
    $target = "release"
    if ($DebugBuild) {
        $target = "debug"
    } else {
        $cargoArgs += "--release"
    }

    # One-time migration from the pre-rename folders. User data goes into the
    # new `config` folder; models stay next to the executables. Never copy old
    # executables.
    foreach ($pair in @(@("wthud_lite", "wtaid_lite"), @("wthud_full", "wtaid_full"))) {
        $old = Join-Path $PSScriptRoot $pair[0]
        $new = Join-Path $PSScriptRoot $pair[1]
        if (Test-Path $old) {
            $data = Join-Path $new "config"
            New-Item -ItemType Directory -Force -Path $data | Out-Null
            foreach ($item in @("config.json", "selection.json", "window.json", "profiles", "glyphs", "sounds")) {
                $source = Join-Path $old $item
                $target = Join-Path $data $item
                if ((Test-Path $source) -and -not (Test-Path $target)) {
                    Copy-Item $source $target -Recurse -Force
                }
            }
            $source = Join-Path $old "models"
            $target = Join-Path $new "models"
            if ((Test-Path $source) -and -not (Test-Path $target)) {
                Copy-Item $source $target -Recurse -Force
            }
        }
    }

    $lite = Join-Path $PSScriptRoot "wtaid_lite"
    $full = Join-Path $PSScriptRoot "wtaid_full"
    New-Item -ItemType Directory -Force -Path $lite | Out-Null
    New-Item -ItemType Directory -Force -Path $full | Out-Null

    foreach ($package in @("wtaid-gui", "wtaid-cli")) {
        Write-Host "building $package"
        cargo @cargoArgs -p $package
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed for $package"
        }
    }
    # Keep the display name uppercase: Windows uses the executable file name
    # for a Start-menu tile when the exe itself is pinned.
    foreach ($dir in @($lite, $full)) {
        Remove-Item (Join-Path $dir "wtaid.exe") -ErrorAction SilentlyContinue
        Remove-Item (Join-Path $dir "WTAID.exe") -ErrorAction SilentlyContinue
        Copy-Item "target\$target\wtaid.exe" (Join-Path $dir "WTAID.exe") -Force
    }
    Copy-Item "target\$target\wtaid-tools.exe" (Join-Path $full "wtaid-tools.exe") -Force
    Write-Host "copied WTAID.exe and wtaid-tools.exe"

    # The lite overlay has no screen text: no OCR, no glyphs, no neural model.
    Write-Host "building wtaid-overlay (lite)"
    cargo @cargoArgs -p wtaid-overlay
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed for wtaid-overlay (lite)"
    }
    Copy-Item "target\$target\wtaid-overlay.exe" (Join-Path $lite "wtaid-overlay.exe") -Force
    Write-Host "copied wtaid-overlay.exe (lite)"

    # The full overlay reads text indicators with the local model.
    Write-Host "building wtaid-overlay (text)"
    cargo @cargoArgs -p wtaid-overlay --features text
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed for wtaid-overlay (text)"
    }
    Copy-Item "target\$target\wtaid-overlay.exe" (Join-Path $full "wtaid-overlay.exe") -Force
    Write-Host "copied wtaid-overlay.exe (text)"

    # Ship the project README and third-party notices next to the executables.
    # Remove the old README.txt if a previous build left it behind.
    foreach ($dir in @($lite, $full)) {
        Remove-Item (Join-Path $dir "README.txt") -ErrorAction SilentlyContinue
        foreach ($name in @("README.md", "README_RU.md", "THIRD_PARTY_NOTICES.md")) {
            $source = Join-Path $PSScriptRoot $name
            if (Test-Path $source) {
                Copy-Item $source (Join-Path $dir $name) -Force
            }
        }
    }
    Write-Host "copied README.md, README_RU.md and THIRD_PARTY_NOTICES.md"

    Write-Host ""
    Write-Host "WTAID lite  - send this folder as is"
    Write-Host "WTAID full  - same, plus wtaid-tools.exe with OCR and glyph tools"
} finally {
    Pop-Location
}
