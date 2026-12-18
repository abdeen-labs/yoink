# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Abdeen Industries

# Checks the license header of every source file and the license field of every manifest.
# Walks the files git tracks plus untracked files that are not ignored. Exits 1 listing every
# offender, 0 when all files pass. PowerShell 5.1 compatible.

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

$spdx = 'SPDX-License-Identifier: Apache-2.0'
$copyright = 'Copyright 2026 Abdeen Industries'

$slashExt = @('.rs', '.ts', '.js', '.mjs', '.hlsl')
$hashExt = @('.ps1', '.toml')
$markupExt = @('.svelte', '.html')

function Get-Head([string]$path, [int]$count) {
    # -Encoding UTF8 strips a BOM if present.
    $lines = @(Get-Content -LiteralPath $path -TotalCount $count -Encoding UTF8)
    return ,$lines
}

function Test-LineHeader([string]$path, [string]$prefix) {
    $lines = Get-Head $path 2
    if ($lines.Count -lt 2) { return $false }
    return ($lines[0].TrimEnd() -ceq "$prefix $spdx") -and ($lines[1].TrimEnd() -ceq "$prefix $copyright")
}

# The file must start with `open`, and the first comment (up to `close`) must contain both lines.
function Test-BlockHeader([string]$path, [string]$open, [string]$close) {
    $text = (Get-Head $path 10) -join "`n"
    if (-not $text.StartsWith($open)) { return $false }
    $end = $text.IndexOf($close, $open.Length)
    if ($end -lt 0) { return $false }
    $comment = $text.Substring(0, $end)
    return $comment.Contains($spdx) -and $comment.Contains($copyright)
}

function Test-Skipped([string]$path) {
    $p = '/' + $path
    if ($p -match '/(target|node_modules|dist|gen)/') { return $true }
    $name = Split-Path -Leaf $path
    if ($name -like '*.lock' -or $name -eq 'package-lock.json' -or $name -eq 'pnpm-lock.yaml') { return $true }
    return $false
}

$files = @(git -c core.quotepath=off ls-files --cached --others --exclude-standard)
if ($LASTEXITCODE -ne 0) {
    Write-Host 'check-headers: git ls-files failed'
    exit 1
}

$offenders = New-Object System.Collections.Generic.List[string]
foreach ($f in $files) {
    if (Test-Skipped $f) { continue }
    if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { continue }   # deleted but still tracked
    $ext = [System.IO.Path]::GetExtension($f).ToLowerInvariant()
    $name = Split-Path -Leaf $f

    if ($slashExt -contains $ext) {
        if (-not (Test-LineHeader $f '//')) { $offenders.Add("$f : missing '//' license header") }
    } elseif ($ext -eq '.css') {
        if (-not (Test-BlockHeader $f '/*' '*/')) { $offenders.Add("$f : missing '/* */' license header") }
    } elseif ($hashExt -contains $ext) {
        if (-not (Test-LineHeader $f '#')) { $offenders.Add("$f : missing '#' license header") }
    } elseif ($markupExt -contains $ext) {
        if (-not (Test-BlockHeader $f '<!--' '-->')) { $offenders.Add("$f : missing '<!-- -->' license header") }
    }

    if ($name -eq 'Cargo.toml') {
        $text = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $f).Path)
        if ($text -match '(?m)^\s*\[package\]') {
            $ok = ($text -match '(?m)^\s*license\s*=\s*"Apache-2\.0"') -or
                  ($text -match '(?m)^\s*license\.workspace\s*=\s*true') -or
                  ($text -match '(?m)^\s*license\s*=\s*\{\s*workspace\s*=\s*true\s*\}')
            if (-not $ok) { $offenders.Add("$f : [package] lacks license = `"Apache-2.0`" or license.workspace = true") }
        }
    } elseif ($name -eq 'package.json') {
        $text = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $f).Path)
        if ($text -notmatch '"license"\s*:\s*"Apache-2\.0"') { $offenders.Add("$f : lacks `"license`": `"Apache-2.0`"") }
    }
}

if ($offenders.Count -gt 0) {
    Write-Host "check-headers: $($offenders.Count) file(s) fail the license check:"
    foreach ($o in $offenders) { Write-Host "  $o" }
    exit 1
}
Write-Host "check-headers: $($files.Count) files checked, all OK"
exit 0
