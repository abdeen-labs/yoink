# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Abdeen Industries

# The gate: licence headers, rustfmt, the UI check and build (apps/ui, before the cargo steps,
# so apps/ui/dist exists for yoink-ui), clippy and tests.
# Run from any directory. Stops at the first failing step with a non-zero exit code.
# -Hardware additionally runs the #[ignore = "hardware"] tests (needs the dev machine's desktop,
# GPU and audio devices). PowerShell 5.1 compatible.

param(
    [switch]$Hardware
)

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Step([string]$name, [scriptblock]$body) {
    Write-Host ""
    Write-Host "==> $name"
    & $body
    if ($LASTEXITCODE -ne 0) {
        Write-Host ""
        Write-Host "check: FAILED at step '$name' (exit code $LASTEXITCODE)"
        exit $LASTEXITCODE
    }
}

Invoke-Step 'licence headers' { & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'scripts\check-headers.ps1') }
Invoke-Step 'cargo fmt' { & cargo fmt --all --check }

# The UI runs before the cargo steps so apps/ui/dist exists when yoink-ui (apps/ui/src-tauri) is
# compiled: tauri embeds it when built with its custom-protocol feature (tauri build).
$ui = Join-Path $root 'apps\ui'
if (Test-Path -LiteralPath (Join-Path $ui 'package.json')) {
    Push-Location $ui
    if (-not (Test-Path -LiteralPath (Join-Path $ui 'node_modules'))) {
        Invoke-Step 'npm ci' { & npm ci }
    }
    Invoke-Step 'npm run check' { & npm run check }
    Invoke-Step 'npm run build' { & npm run build }
    Pop-Location
}

Invoke-Step 'cargo clippy' { & cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Step 'cargo test' { & cargo test --workspace }
if ($Hardware) {
    Invoke-Step 'cargo test (hardware)' { & cargo test --workspace -- --ignored }
}

Write-Host ""
Write-Host "check: all steps passed"
exit 0
