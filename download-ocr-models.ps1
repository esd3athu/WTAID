<#
.SYNOPSIS
Downloads the local OCR models used by `wtaid-tools neural`.

.DESCRIPTION
The models are data files (about 12 MB together) published with the ocrs
project. The full release already contains them; this script downloads them
for a local build. Nothing is uploaded when they are used; the files are only
read by the local engine.

The script puts them into wtaid_full\models, where wtaid-tools.exe looks by
default. Pass -Directory to put them elsewhere.

.EXAMPLE
.\download-ocr-models.ps1
#>
param(
    [string]$Directory = ""
)

$ErrorActionPreference = "Stop"

if (-not $Directory) {
    $Directory = Join-Path $PSScriptRoot "wtaid_full\models"
}
New-Item -ItemType Directory -Force -Path $Directory | Out-Null

$base = "https://ocrs-models.s3-accelerate.amazonaws.com"
foreach ($name in @("text-detection.onnx", "text-recognition.onnx")) {
    $target = Join-Path $Directory $name
    Write-Host "downloading $name"
    Invoke-WebRequest -Uri "$base/$name" -OutFile $target
    $size = (Get-Item $target).Length
    Write-Host ("saved {0} ({1:N1} MB)" -f $target, ($size / 1MB))
}

Set-Content -Path (Join-Path $Directory "LICENSE.txt") -Encoding UTF8 -Value @"
OCR models: text-detection.onnx and text-recognition.onnx

Ocrs models (https://github.com/robertknight/ocrs-models), trained on the
HierText dataset by Google Research. Licensed under Creative Commons
Attribution-ShareAlike 4.0 International (CC BY-SA 4.0):
https://creativecommons.org/licenses/by-sa/4.0/

The files are redistributed unmodified. Modified versions of the models must
remain under CC BY-SA 4.0.
"@

Write-Host ""
Write-Host "Models are in $Directory"
Write-Host "Try: .\wtaid_full\wtaid-tools.exe neural --region 230,222,40,24 --scale 2"
