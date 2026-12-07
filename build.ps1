<#
.SYNOPSIS
Builds WTAID into two self-contained folders: wtaid_lite and wtaid_full.

.DESCRIPTION
WTAID lite holds the settings window (wtaid.exe) and the overlay. It has no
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

    # One-time migration from the pre-rename folders. Copy missing user data,
    # never old executables.
    foreach ($pair in @(@("wthud_lite", "wtaid_lite"), @("wthud_full", "wtaid_full"))) {
        $old = Join-Path $PSScriptRoot $pair[0]
        $new = Join-Path $PSScriptRoot $pair[1]
        if (Test-Path $old) {
            New-Item -ItemType Directory -Force -Path $new | Out-Null
            foreach ($item in @("config.json", "profiles", "glyphs", "sounds", "models")) {
                $source = Join-Path $old $item
                $target = Join-Path $new $item
                if ((Test-Path $source) -and -not (Test-Path $target)) {
                    Copy-Item $source $target -Recurse -Force
                }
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
    Copy-Item "target\$target\wtaid.exe" (Join-Path $lite "wtaid.exe") -Force
    Copy-Item "target\$target\wtaid.exe" (Join-Path $full "wtaid.exe") -Force
    Copy-Item "target\$target\wtaid-tools.exe" (Join-Path $full "wtaid-tools.exe") -Force
    Write-Host "copied wtaid.exe and wtaid-tools.exe"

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

    Set-Content -Path (Join-Path $lite "README.txt") -Encoding UTF8 -Value @"
WTAID lite

Запуск: wtaid.exe — двойной клик, командная строка не открывается.
Кнопка запуска в окне настроек поднимает HUD.
wtaid-overlay.exe запускается сам, трогать его не нужно.
Настройки, профили и звуки: в этой же папке, рядом с wtaid.exe
(старые настройки из %APPDATA%\wtaid или %APPDATA%\wthud переносятся при первом запуске).
Оверлей скрывается, когда War Thunder свёрнут.
Текст с экрана в этой версии не распознаётся: только телеметрия игры.
"@

    Set-Content -Path (Join-Path $full "README.txt") -Encoding UTF8 -Value @"
WTAID full

Окно настроек и HUD: wtaid.exe — двойной клик.
Инструменты: wtaid-tools.exe probe | capture | replay | stats | ocr | glyphs | neural
Текстовые индикаторы HUD: нужны модели — .\download-ocr-models.ps1 (один раз, ~12 МБ)
Настройки, профили и звуки: в этой же папке, рядом с wtaid.exe
Оверлей скрывается, когда War Thunder свёрнут.
Эта версия дополнительно умеет читать текст с экрана (OCR) и
калибровать глифы HUD.
"@

    Write-Host ""
    Write-Host "WTAID lite  - send this folder as is"
    Write-Host "WTAID full  - same, plus wtaid-tools.exe with OCR and glyph tools"
} finally {
    Pop-Location
}
