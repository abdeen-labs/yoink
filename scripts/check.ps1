# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Abdeen Industries

# The gate: licence headers, rustfmt, clippy, tests and (once it exists) the UI check and build.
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
Invoke-Step 'cargo clippy' { & cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Step 'cargo test' { & cargo test --workspace }
if ($Hardware) {
    Invoke-Step 'cargo test (hardware)' { & cargo test --workspace -- --ignored }
}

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

Write-Host ""
Write-Host "check: all steps passed"
exit 0
