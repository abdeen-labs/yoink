# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Abdeen Industries

# Downloads the FFmpeg build pinned in scripts/ffmpeg.lock.json, verifies its SHA-256 and
# extracts ffmpeg.exe plus the archive's license and readme files into vendor\ffmpeg\
# (git-ignored), for packagers who want to ship FFmpeg with Yoink:
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Ffmpeg vendor\ffmpeg\ffmpeg.exe
#
#   -Sha256 <hex>       expected SHA-256 of the archive (overrides the lock file's)
#   -TrustFirstUse      when the lock file has no hash: accept this download and write its hash
#                       into the lock file (review the change, then commit it)
#   -LocalArchive <zip> use a file on disk instead of downloading (no network)
#   -LockFile <path>    lock file to use (default scripts\ffmpeg.lock.json)
#
# Run by a person only; the build never runs it. It never executes what it downloads.
# Exit codes: 0 extracted; 1 error or hash mismatch (nothing extracted); 2 the lock file has no
# hash and -TrustFirstUse was not given (nothing extracted). PowerShell 5.1 compatible.

param(
    [string]$Sha256 = '',
    [switch]$TrustFirstUse,
    [string]$LocalArchive = '',
    [string]$LockFile = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Stop-Fetch([string]$message, [int]$code = 1) {
    Write-Host "fetch-ffmpeg: $message"
    exit $code
}

if (-not $LockFile) { $LockFile = Join-Path $root 'scripts\ffmpeg.lock.json' }
if (-not (Test-Path -LiteralPath $LockFile -PathType Leaf)) { Stop-Fetch "lock file $LockFile not found" }
$LockFile = (Resolve-Path -LiteralPath $LockFile).Path
$lockText = [System.IO.File]::ReadAllText($LockFile)
$lock = $lockText | ConvertFrom-Json
foreach ($k in @('version', 'file', 'url', 'license', 'source_url')) {
    if (-not $lock.$k) { Stop-Fetch "lock file $LockFile has no '$k'" }
}
$dest = Join-Path $root 'vendor\ffmpeg'

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ('yoink-fetch-ffmpeg-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmpDir | Out-Null
$archive = Join-Path $tmpDir $lock.file
# Returns the exit code.
function Invoke-Fetch {
    if ($LocalArchive) {
        if (-not (Test-Path -LiteralPath $LocalArchive -PathType Leaf)) { Stop-Fetch "-LocalArchive: $LocalArchive not found" }
        Write-Host "fetch-ffmpeg: using local archive $LocalArchive"
        Copy-Item -LiteralPath $LocalArchive -Destination $archive
        $origin = "local archive $((Resolve-Path -LiteralPath $LocalArchive).Path)"
    } else {
        Write-Host "fetch-ffmpeg: downloading FFmpeg $($lock.version) from $($lock.url)"
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        $ProgressPreference = 'SilentlyContinue'
        Invoke-WebRequest -Uri $lock.url -OutFile $archive -UseBasicParsing
        $origin = $lock.url
    }

    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    $expected = ''
    if ($Sha256) { $expected = $Sha256.Trim().ToLowerInvariant() }
    elseif ($lock.sha256) { $expected = "$($lock.sha256)".Trim().ToLowerInvariant() }

    if ($expected) {
        if ($actual -ne $expected) {
            Remove-Item -LiteralPath $archive -Force
            Write-Host 'fetch-ffmpeg: SHA-256 MISMATCH; the archive was deleted and nothing was extracted.'
            Write-Host "  expected: $expected"
            Write-Host "  actual:   $actual"
            return 1
        }
        Write-Host "fetch-ffmpeg: SHA-256 verified: $actual"
    } elseif ($TrustFirstUse) {
        $pattern = '("sha256"\s*:\s*)null'
        if ($lockText -notmatch $pattern) { Stop-Fetch "cannot find `"sha256`": null in $LockFile" }
        $newText = [regex]::Replace($lockText, $pattern, "`${1}`"$actual`"", 1)
        [System.IO.File]::WriteAllText($LockFile, $newText, (New-Object System.Text.UTF8Encoding($false)))
        $lock.sha256 = $actual
        Write-Host "fetch-ffmpeg: trust on first use: wrote sha256 $actual into $LockFile"
        Write-Host '  Review this change (compare the hash with one published by the build''s author if you can) and commit it.'
    } else {
        Write-Host "fetch-ffmpeg: the lock file pins no SHA-256, so this archive cannot be verified."
        Write-Host "  SHA-256 of the archive: $actual"
        Write-Host '  Compare it with a hash published by the build''s author, then run again with'
        Write-Host "  -Sha256 $actual   (verify once), or -TrustFirstUse (write it into the lock file to commit)."
        Write-Host '  Nothing was extracted.'
        return 2
    }

    # Extract ffmpeg.exe (the archive's <folder>\bin\ffmpeg.exe) and the top-level license and
    # readme files. Entries are written under their leaf names only.
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($archive)
    try {
        $exeEntries = @($zip.Entries | Where-Object { ($_.FullName -replace '\\', '/') -match '^[^/]+/bin/ffmpeg\.exe$' })
        if ($exeEntries.Count -ne 1) { Stop-Fetch "expected one <folder>/bin/ffmpeg.exe in the archive, found $($exeEntries.Count)" }
        $docEntries = @($zip.Entries | Where-Object {
                (($_.FullName -replace '\\', '/') -match '^[^/]+/[^/]+$') -and ($_.Name -match '^(LICEN[CS]E|COPYING|README)')
            } | Sort-Object Name)
        if ($docEntries.Count -eq 0) { Stop-Fetch 'the archive has no top-level LICENSE, COPYING or README file' }

        if (Test-Path -LiteralPath $dest) { Remove-Item -LiteralPath $dest -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        $files = @()
        foreach ($e in @($exeEntries) + @($docEntries)) {
            $target = Join-Path $dest $e.Name
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $target, $true)
            $files += $e.Name
        }
    } finally {
        $zip.Dispose()
    }

    $exe = Join-Path $dest 'ffmpeg.exe'
    $provenance = [ordered]@{
        version = $lock.version
        url = $lock.url
        obtained_from = $origin
        archive_sha256 = $actual
        ffmpeg_exe_sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        license = $lock.license
        source_url = $lock.source_url
        files = $files
    }
    $json = ($provenance | ConvertTo-Json) -replace "`r`n", "`n"
    [System.IO.File]::WriteAllText((Join-Path $dest 'ffmpeg.provenance.json'), $json + "`n", (New-Object System.Text.UTF8Encoding($false)))

    Write-Host "fetch-ffmpeg: extracted to $dest"
    foreach ($f in (Get-ChildItem -LiteralPath $dest -File | Sort-Object Name)) { Write-Host ('  {0,12:N0}  {1}' -f $f.Length, $f.Name) }
    Write-Host ''
    Write-Host 'Package with:'
    Write-Host "  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Ffmpeg $exe"
    return 0
}

$exitCode = 1
try {
    $exitCode = @(Invoke-Fetch)[-1]
} finally {
    Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
exit $exitCode
