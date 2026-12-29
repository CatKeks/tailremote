<#
.SYNOPSIS
  Runs controlled local synthetic benchmarks on a physical Windows 10/11 PC
  using the portable tailremote-native-viewer.exe artifact.

.DESCRIPTION
  Exercises:
    1. Hardware D3D11 H.264 decode + WASAPI shared/event-driven 48 kHz 24-bit PCM stereo
    2. Hardware D3D11 H.264 decode + WASAPI shared/event-driven 44.1 kHz 16-bit PCM stereo
    3. Forced Software CPU H.264 fallback + WASAPI shared/event-driven 48 kHz 16-bit PCM stereo
    4. Forced Software CPU H.264 fallback + WASAPI shared/event-driven 44.1 kHz 24-bit PCM stereo

  No network ports are opened and no user desktop/media files are accessed.
#>
param(
    [double]$DurationSec = 4.0,
    [int]$Width = 1280,
    [int]$Height = 720,
    [int]$Fps = 60,
    [string]$ReportDir = ".\benchmark-reports"
)

$ErrorActionPreference = "Stop"
$exe = Join-Path $PSScriptRoot "tailremote-native-viewer.exe"
if (-not (Test-Path -LiteralPath $exe)) {
    throw "tailremote-native-viewer.exe not found next to this script ($exe)"
}

New-Item -ItemType Directory -Force -Path $ReportDir | Out-Null

$runs = @(
    @{ Name = "hw-48k-24bit"; Decode = "auto";     Rate = 48000; Bits = "24" },
    @{ Name = "hw-44k1-16bit"; Decode = "auto";    Rate = 44100; Bits = "16" },
    @{ Name = "sw-48k-16bit"; Decode = "software"; Rate = 48000; Bits = "16" },
    @{ Name = "sw-44k1-24bit"; Decode = "software"; Rate = 44100; Bits = "24" }
)

foreach ($r in $runs) {
    $reportPath = Join-Path $ReportDir ("report-" + $r.Name + ".json")
    Write-Host ""
    Write-Host "=== Running $($r.Name) (decode=$($r.Decode), $($r.Rate)Hz $($r.Bits)-bit, ${Width}x${Height}@${Fps}fps, ${DurationSec}s) ==="
    & $exe `
        --synthetic-test `
        --duration-sec $DurationSec `
        --width $Width `
        --height $Height `
        --fps $Fps `
        --decode-mode $r.Decode `
        --audio-rate $r.Rate `
        --audio-bits $r.Bits `
        --audio-backend wasapi `
        --json-report $reportPath
    if ($LASTEXITCODE -ne 0) {
        throw "Run $($r.Name) exited with code $LASTEXITCODE"
    }
}

Write-Host ""
Write-Host "All physical benchmark runs completed. JSON reports saved in: $ReportDir"
