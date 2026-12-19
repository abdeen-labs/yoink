# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Abdeen Industries

# Downloads the latest FFmpeg release build (the gyan.dev "essentials" build), checks its SHA-256
# against the one its author publishes for that release, and extracts ffmpeg.exe plus the
# archive's license and readme files into vendor\ffmpeg\ (git-ignored), to ship FFmpeg with
# Yoink:
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Ffmpeg vendor\ffmpeg\ffmpeg.exe
#
# No version is pinned anywhere: every run asks gyan.dev which release is the latest. What was
# fetched (version, addresses, hashes, license) is written to vendor\ffmpeg\ffmpeg.provenance.json,
# and package.ps1 copies it into the package's FFMPEG-LICENSE.txt and BUILD-INFO.txt.
#
# The archive is downloaded only when it is needed: when vendor\ffmpeg\ already holds the latest
# release (the recorded version and archive hash are the ones gyan.dev publishes now, and
# ffmpeg.exe still matches the record), the run says so and downloads nothing.
#
#   -Force              download and extract even when vendor\ffmpeg\ holds the latest release
#   -LocalArchive <zip> use an essentials archive already on disk instead of downloading one
#   -Sha256 <hex>       expected SHA-256 of the archive, instead of the one gyan.dev publishes for
#                       the latest release (with -LocalArchive: no network at all)
#
# Never run by the build (package.ps1 downloads nothing). It never executes what it downloads.
# Exit codes: 0 extracted, or the latest release was already there; 1 error or hash mismatch
# (nothing extracted). PowerShell 5.1 compatible.

param(
    [string]$Sha256 = '',
    [string]$LocalArchive = '',
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# The build's author publishes the latest release at $latest, with its version at "$latest.ver"
# and the archive's SHA-256 at "$latest.sha256", and mirrors every release on GitHub.
$latest = 'https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip'
$mirror = 'https://github.com/GyanD/codexffmpeg/releases/download/{0}/ffmpeg-{0}-essentials_build.zip'
$source = 'https://ffmpeg.org/releases/ffmpeg-{0}.tar.xz'
$dest = Join-Path $root 'vendor\ffmpeg'

function Stop-Fetch([string]$message, [int]$code = 1) {
    Write-Host "fetch-ffmpeg: $message"
    exit $code
}

# The first word of a small text file on the author's site.
function Get-Word([string]$url) {
    try {
        $content = (Invoke-WebRequest -Uri $url -UseBasicParsing).Content
    } catch {
        Stop-Fetch "cannot read $url ($($_.Exception.Message))"
    }
    if ($content -is [byte[]]) { $content = [System.Text.Encoding]::ASCII.GetString($content) }
    return (("$content").Trim() -split '\s+')[0]
}

# What an earlier run left in vendor\ffmpeg\: its record, if ffmpeg.exe is still the file the
# record describes. Nothing otherwise.
function Get-Fetched {
    $record = Join-Path $dest 'ffmpeg.provenance.json'
    $exe = Join-Path $dest 'ffmpeg.exe'
    if (-not ((Test-Path -LiteralPath $record -PathType Leaf) -and (Test-Path -LiteralPath $exe -PathType Leaf))) { return $null }
    try {
        $have = Get-Content -LiteralPath $record -Raw | ConvertFrom-Json
    } catch {
        return $null
    }
    if (-not ($have.version -and $have.archive_sha256 -and $have.ffmpeg_exe_sha256)) { return $null }
    $actual = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $have.ffmpeg_exe_sha256) { return $null }
    return $have
}

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$ProgressPreference = 'SilentlyContinue'

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ('yoink-fetch-ffmpeg-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmpDir | Out-Null
$archive = Join-Path $tmpDir 'ffmpeg-essentials.zip'
# Returns the exit code.
function Invoke-Fetch {
    $announced = ''
    if ($LocalArchive) {
        if (-not (Test-Path -LiteralPath $LocalArchive -PathType Leaf)) { Stop-Fetch "-LocalArchive: $LocalArchive not found" }
        Write-Host "fetch-ffmpeg: using local archive $LocalArchive"
        Copy-Item -LiteralPath $LocalArchive -Destination $archive
        $origin = "local archive $((Resolve-Path -LiteralPath $LocalArchive).Path)"
    } else {
        $announced = Get-Word "$latest.ver"
        if ($announced -notmatch '^\d+(\.\d+){0,3}$') { Stop-Fetch "$latest.ver does not hold a version: '$announced'" }
        # Already here? The same version and the same archive (the author can publish a version
        # again as another archive, and that one is fetched).
        $have = if ($Force) { $null } else { Get-Fetched }
        if ($have -and ($have.version -eq $announced)) {
            $published = $Sha256.Trim().ToLowerInvariant()
            if (-not $published) { $published = (Get-Word "$latest.sha256").ToLowerInvariant() }
            if ($have.archive_sha256 -eq $published) {
                Write-Host "fetch-ffmpeg: $dest holds FFmpeg $announced, the latest release (archive $published). Nothing downloaded."
                return 0
            }
        }
        $origin = ''
        foreach ($url in @(($mirror -f $announced), $latest)) {
            Write-Host "fetch-ffmpeg: downloading FFmpeg $announced from $url"
            try {
                Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
                $origin = $url
                break
            } catch {
                Write-Host "fetch-ffmpeg: that download failed ($($_.Exception.Message))"
            }
        }
        if (-not $origin) { Stop-Fetch 'the archive could not be downloaded' }
    }

    $expected = $Sha256.Trim().ToLowerInvariant()
    $checkedAgainst = 'the -Sha256 argument'
    if (-not $expected) {
        $expected = (Get-Word "$latest.sha256").ToLowerInvariant()
        $checkedAgainst = "$latest.sha256"
    }
    if ($expected -notmatch '^[0-9a-f]{64}$') { Stop-Fetch "$checkedAgainst does not hold a SHA-256: '$expected'" }
    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        Remove-Item -LiteralPath $archive -Force
        Write-Host 'fetch-ffmpeg: SHA-256 MISMATCH; the archive was deleted and nothing was extracted.'
        Write-Host "  expected: $expected (from $checkedAgainst)"
        Write-Host "  actual:   $actual"
        return 1
    }
    Write-Host "fetch-ffmpeg: SHA-256 verified against ${checkedAgainst}: $actual"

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

        # The version is the one in the archive's folder name, ffmpeg-<version>-essentials_build.
        $folder = (($exeEntries[0].FullName -replace '\\', '/') -split '/')[0]
        if ($folder -notmatch '^ffmpeg-(.+)-essentials_build$') { Stop-Fetch "the archive's folder is '$folder', not ffmpeg-<version>-essentials_build" }
        $version = $Matches[1]
        if ($announced -and ($version -ne $announced)) { Stop-Fetch "the archive holds FFmpeg $version, but the latest release is $announced" }

        # The license this script states is the one the archive's own files give: stop on any other.
        $docText = ''
        foreach ($e in $docEntries) {
            $reader = New-Object System.IO.StreamReader($e.Open())
            try { $docText += $reader.ReadToEnd() + "`n" } finally { $reader.Dispose() }
        }
        if (($docText -notmatch 'GNU GENERAL PUBLIC LICENSE') -or ($docText -notmatch 'Version 3')) {
            Stop-Fetch "the archive's license files do not hold the GNU General Public License, version 3; nothing was extracted"
        }
        $license = 'GPL-3.0-or-later (gyan.dev essentials build; it includes libx264)'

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
        version = $version
        url = ($mirror -f $version)
        obtained_from = $origin
        archive_sha256 = $actual
        sha256_checked_against = $checkedAgainst
        ffmpeg_exe_sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        license = $license
        source_url = ($source -f $version)
        files = $files
    }
    $json = ($provenance | ConvertTo-Json) -replace "`r`n", "`n"
    [System.IO.File]::WriteAllText((Join-Path $dest 'ffmpeg.provenance.json'), $json + "`n", (New-Object System.Text.UTF8Encoding($false)))

    Write-Host "fetch-ffmpeg: FFmpeg $version extracted to $dest"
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
