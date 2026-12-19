# SPDX-License-Identifier: MPL-2.0
# Copyright 2026 Abdeen Industries

# Builds and stages the portable package <OutDir>\Yoink-<version>-win-x64\ (and its .zip):
# yoink.exe, yoinkd.exe, LICENSE, NOTICE, THIRD_PARTY_NOTICES, THIRD_PARTY_LICENSES.txt,
# README.md, BUILD-INFO.txt and, with -Ffmpeg, ffmpeg.exe with FFMPEG-LICENSE.txt.
#
#   -OutDir <dir>     output folder (default: dist, relative to the repository root)
#   -SkipBuild        use the binaries already in the cargo target folder
#   -Ffmpeg <path>    include this ffmpeg.exe (default: no FFmpeg in the package)
#   -NoZip            stage the folder only
#   -VerifyOnly <exe> only check that exe (x64, no C runtime DLL imported) and exit; builds
#                     and stages nothing
#   -SmokeTest        run the staged `yoinkd.exe selftest clip` (profile t41, temporary data
#                     folder; the self-test checks its clip's structure and deletes it)
#   -Installer        also build the per-user NSIS installer (D-46) with the Tauri bundler,
#                     <OutDir>\Yoink-<version>-win-x64-setup.exe, from the same binaries and
#                     license bundle as the portable folder (FFmpeg only with -Ffmpeg)
#   -UpdateKey <path> with -Installer: sign the installer for in-app updates (D-57) with this
#                     private key and write what a release needs for them:
#                     <OutDir>\Yoink-<version>-win-x64-setup.exe.sig, <OutDir>\latest.json (what
#                     installed copies ask GitHub for) and <OutDir>\RELEASE-NOTES.md (the
#                     version's section of CHANGELOG.md). The signature is checked against the
#                     public key in tauri.conf.json before anything is written. A key with a
#                     password: the Tauri CLI asks for it, or reads it from the environment
#                     variable TAURI_SIGNING_PRIVATE_KEY_PASSWORD. The key itself is only read
#                     by the Tauri CLI; this script never prints or copies it.
#
# <OutDir>\SHA256SUMS.txt lists the SHA-256 of the zip and of the installer, when made.
#
# Stops when CHANGELOG.md is out of order or has no section for the version being packaged
# (scripts/changelog.mjs check): that section is the release notes, and the window shows it.
#
# Never downloads anything (the Tauri bundler fetches NSIS into its own cache,
# %LOCALAPPDATA%\tauri, only on a machine that has never built a Tauri installer), never starts
# yoink.exe and never runs the installer. Stops at the first failing step with a non-zero exit
# code. PowerShell 5.1 compatible; needs no elevation.

param(
    [string]$OutDir = 'dist',
    [switch]$SkipBuild,
    [string]$Ffmpeg = '',
    [switch]$NoZip,
    [switch]$SmokeTest,
    [switch]$Installer,
    [string]$UpdateKey = '',
    [string[]]$VerifyOnly = @()
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Stop-Package([string]$message) {
    Write-Host ''
    Write-Host "package: FAILED: $message" -ForegroundColor Red
    exit 1
}

function Write-Step([string]$name) {
    Write-Host ''
    Write-Host "==> $name"
}

function Write-Warn([string]$message) {
    Write-Host ''
    Write-Host '!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!' -ForegroundColor Yellow
    Write-Host "!! WARNING: $message" -ForegroundColor Yellow
    Write-Host '!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!' -ForegroundColor Yellow
}

# Runs a native command; stops the script when it exits non-zero.
function Invoke-Native([string]$what, [scriptblock]$body) {
    & $body
    if ($LASTEXITCODE -ne 0) { Stop-Package "$what (exit code $LASTEXITCODE)" }
}

function Get-ToolVersion([string]$exe, [string[]]$arguments) {
    if (-not (Get-Command $exe -ErrorAction SilentlyContinue)) { Stop-Package "$exe is not on PATH" }
    $out = @(& $exe @arguments)
    if ($LASTEXITCODE -ne 0 -or $out.Count -eq 0) { Stop-Package "$exe $($arguments -join ' ') failed" }
    return "$($out[0])".Trim()
}

function Write-Utf8File([string]$path, [string]$text) {
    # UTF-8 without BOM, LF line endings.
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($path, ($text -replace "`r`n", "`n"), $enc)
}

function Get-Sha256([string]$path) {
    return (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# --- PE import table reader ------------------------------------------------------------------

# Returns @{ Machine; Imports; DelayImports } of a PE image: the DLL names of its normal and
# delay-load import tables.
function Get-PeImports([string]$path) {
    $b = [System.IO.File]::ReadAllBytes($path)
    if ($b.Length -lt 64 -or $b[0] -ne 0x4D -or $b[1] -ne 0x5A) { throw "$path is not a PE image (no MZ header)" }
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    if ($pe -lt 0 -or $pe + 24 -gt $b.Length -or [BitConverter]::ToUInt32($b, $pe) -ne 0x00004550) {
        throw "$path is not a PE image (no PE signature)"
    }
    $machine = [BitConverter]::ToUInt16($b, $pe + 4)
    $sectionCount = [BitConverter]::ToUInt16($b, $pe + 6)
    $optSize = [BitConverter]::ToUInt16($b, $pe + 20)
    $opt = $pe + 24
    $magic = [BitConverter]::ToUInt16($b, $opt)
    if ($magic -eq 0x20B) {
        $imageBase = [BitConverter]::ToUInt64($b, $opt + 24)
        $rvaCount = [BitConverter]::ToUInt32($b, $opt + 108)
        $dirs = $opt + 112
    } elseif ($magic -eq 0x10B) {
        $imageBase = [uint64][BitConverter]::ToUInt32($b, $opt + 28)
        $rvaCount = [BitConverter]::ToUInt32($b, $opt + 92)
        $dirs = $opt + 96
    } else {
        throw "$path has an unknown optional header magic 0x$('{0:X}' -f $magic)"
    }
    $sections = @()
    $s = $opt + $optSize
    for ($i = 0; $i -lt $sectionCount; $i++) {
        $o = $s + 40 * $i
        $sections += [pscustomobject]@{
            VirtualSize = [BitConverter]::ToUInt32($b, $o + 8)
            VirtualAddress = [BitConverter]::ToUInt32($b, $o + 12)
            RawSize = [BitConverter]::ToUInt32($b, $o + 16)
            RawPointer = [BitConverter]::ToUInt32($b, $o + 20)
        }
    }
    $toOffset = {
        param([uint64]$rva)
        foreach ($sec in $sections) {
            $size = [Math]::Max([uint64]$sec.VirtualSize, [uint64]$sec.RawSize)
            if ($rva -ge $sec.VirtualAddress -and $rva -lt ([uint64]$sec.VirtualAddress + $size)) {
                return [int64]($rva - $sec.VirtualAddress + $sec.RawPointer)
            }
        }
        throw "RVA 0x$('{0:X}' -f $rva) is outside every section of $path"
    }
    $readString = {
        param([int64]$offset)
        $end = $offset
        while ($end -lt $b.Length -and $b[$end] -ne 0) { $end++ }
        return [System.Text.Encoding]::ASCII.GetString($b, [int]$offset, [int]($end - $offset))
    }
    $dirRva = {
        param([int]$index)
        if ($index -ge $rvaCount) { return 0 }
        return [BitConverter]::ToUInt32($b, $dirs + 8 * $index)
    }

    $imports = @()
    $rva = & $dirRva 1
    if ($rva -ne 0) {
        $o = & $toOffset $rva
        for (;;) {
            $originalThunk = [BitConverter]::ToUInt32($b, $o)
            $nameRva = [BitConverter]::ToUInt32($b, $o + 12)
            $firstThunk = [BitConverter]::ToUInt32($b, $o + 16)
            if ($originalThunk -eq 0 -and $nameRva -eq 0 -and $firstThunk -eq 0) { break }
            $imports += (& $readString (& $toOffset $nameRva))
            $o += 20
        }
    }
    $delay = @()
    $rva = & $dirRva 13
    if ($rva -ne 0) {
        $o = & $toOffset $rva
        for (;;) {
            $attributes = [BitConverter]::ToUInt32($b, $o)
            $nameRva = [uint64][BitConverter]::ToUInt32($b, $o + 4)
            if ($nameRva -eq 0) { break }
            # Attribute bit 0 clear: an old-style descriptor holding virtual addresses.
            if (($attributes -band 1) -eq 0) { $nameRva = $nameRva - $imageBase }
            $delay += (& $readString (& $toOffset $nameRva))
            $o += 32
        }
    }
    return [pscustomobject]@{ Machine = $machine; Imports = $imports; DelayImports = $delay }
}

# C runtime DLLs (release and debug) that a statically linked binary must not import.
$crtPattern = '^(vcruntime\d*.*|msvcp\d*.*|msvcr\d*.*|ucrtbase.*|api-ms-win-crt-.*|concrt\d*.*|vccorlib\d*.*)\.dll$'

# Stops the script unless the exe is x64 and imports no C runtime DLL; prints its imports.
function Test-StaticExe([string]$name, [string]$path) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { Stop-Package "$path does not exist (build first, or drop -SkipBuild)" }
    try { $pe = Get-PeImports $path } catch { Stop-Package "$($name): $($_.Exception.Message)" }
    if ($pe.Machine -ne 0x8664) { Stop-Package "$name is not x64 (machine 0x$('{0:X4}' -f $pe.Machine))" }
    Write-Host "  $($name): x64, $((Get-Item -LiteralPath $path).Length) bytes"
    Write-Host "    imports:       $(($pe.Imports | Sort-Object) -join ', ')"
    Write-Host "    delay imports: $(if ($pe.DelayImports.Count) { ($pe.DelayImports | Sort-Object) -join ', ' } else { '(none)' })"
    $bad = @(@($pe.Imports) + @($pe.DelayImports) | Where-Object { $_ -match $crtPattern })
    if ($bad.Count -gt 0) { Stop-Package "$name imports the C runtime: $($bad -join ', ') (are crt-static in .cargo/config.toml and staticVCRuntime = false in tauri.conf.json in effect?)" }
}

if ($VerifyOnly.Count -gt 0) {
    Write-Step 'verify only (x64, statically linked C runtime)'
    foreach ($v in $VerifyOnly) { Test-StaticExe $v $v }
    Write-Host '  no C runtime DLL imported'
    exit 0
}

# --- 1. Tools and version ---------------------------------------------------------------------

Write-Step 'tools'
$rustcVersion = Get-ToolVersion 'rustc' @('--version')
$cargoVersion = Get-ToolVersion 'cargo' @('--version')
$nodeVersion = Get-ToolVersion 'node' @('--version')
$npmVersion = Get-ToolVersion 'npm.cmd' @('--version')
$gitVersion = Get-ToolVersion 'git' @('--version')
Write-Host "  $rustcVersion"
Write-Host "  $cargoVersion"
Write-Host "  node $nodeVersion"
Write-Host "  npm $npmVersion"
Write-Host "  $gitVersion"
Write-Host "  PowerShell $($PSVersionTable.PSVersion)"

foreach ($name in @('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_BUILD_RUSTFLAGS', 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS')) {
    if ([Environment]::GetEnvironmentVariable($name)) {
        Stop-Package "$name is set; it replaces the static C runtime flags of .cargo/config.toml. Unset it and run again."
    }
}

$cargoToml = [System.IO.File]::ReadAllText((Join-Path $root 'Cargo.toml')) -replace "`r`n", "`n"
$m = [regex]::Match($cargoToml, '(?ms)^\[workspace\.package\]\n(.*?)(?=^\[|\z)')
if (-not $m.Success) { Stop-Package 'no [workspace.package] section in Cargo.toml' }
$vm = [regex]::Match($m.Groups[1].Value, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $vm.Success) { Stop-Package 'no version in [workspace.package] of Cargo.toml' }
$version = $vm.Groups[1].Value

$commit = (& git rev-parse --short HEAD).Trim()
if ($LASTEXITCODE -ne 0) { Stop-Package 'git rev-parse failed' }
$porcelain = @(& git status --porcelain)
$dirty = $porcelain.Count -gt 0
Write-Host "  Yoink $version, commit $commit$(if ($dirty) { ' (dirty)' } else { '' })"
if ($dirty) {
    Write-Warn "the working tree has uncommitted changes ($($porcelain.Count) path(s)); this package does not match commit $commit."
}

$updateKeyPath = $null
if ($UpdateKey) {
    if (-not $Installer) { Stop-Package '-UpdateKey signs the installer, so it needs -Installer' }
    if (-not (Test-Path -LiteralPath $UpdateKey -PathType Leaf)) { Stop-Package "-UpdateKey: $UpdateKey does not exist" }
    $updateKeyPath = (Resolve-Path -LiteralPath $UpdateKey).Path
    # The key must stay out of the repository: a committed key lets anyone sign an update.
    if ($updateKeyPath.StartsWith($root + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
        Stop-Package '-UpdateKey names a file inside the repository. Keep the private key outside it.'
    }
}

Write-Step 'changelog (scripts/changelog.mjs check)'
Invoke-Native 'changelog.mjs check' { & node (Join-Path $root 'scripts\changelog.mjs') check }

$ffmpegSource = $null
if ($Ffmpeg) {
    if (-not (Test-Path -LiteralPath $Ffmpeg -PathType Leaf)) { Stop-Package "-Ffmpeg: $Ffmpeg does not exist" }
    $ffmpegSource = (Resolve-Path -LiteralPath $Ffmpeg).Path
    if ((Split-Path -Leaf $ffmpegSource) -ne 'ffmpeg.exe') { Write-Warn "-Ffmpeg names $(Split-Path -Leaf $ffmpegSource); it is staged as ffmpeg.exe" }
}

# --- 2. License headers -----------------------------------------------------------------------

Write-Step 'license headers'
Invoke-Native 'check-headers.ps1' { & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'scripts\check-headers.ps1') }

# --- 3. Build ---------------------------------------------------------------------------------

$ui = Join-Path $root 'apps\ui'

# Runs `npm ci` in apps\ui when node_modules is missing or older than package-lock.json.
function Update-NodeModules {
    $stamp = Join-Path $ui 'node_modules\.package-lock.json'
    $lock = Join-Path $ui 'package-lock.json'
    $needCi = $true
    if (Test-Path -LiteralPath $stamp) {
        $needCi = (Get-Item -LiteralPath $stamp).LastWriteTimeUtc -lt (Get-Item -LiteralPath $lock).LastWriteTimeUtc
    }
    if ($needCi) {
        Write-Host '  node_modules is missing or older than package-lock.json: npm ci'
        Push-Location $ui
        try { Invoke-Native 'npm ci' { & npm.cmd ci } } finally { Pop-Location }
    } else {
        Write-Host '  node_modules is up to date'
    }
}

if ($SkipBuild) {
    Write-Step 'build (skipped: -SkipBuild)'
} else {
    Write-Step 'build yoinkd.exe (cargo build --release --locked -p yoink-daemon)'
    Invoke-Native 'cargo build of yoink-daemon' { & cargo build --release --locked -p yoink-daemon }

    Write-Step 'build yoink.exe (tauri build --no-bundle)'
    Update-NodeModules
    Push-Location $ui
    # The C runtime is fully static for every build: crt-static in .cargo/config.toml, and
    # tauri's own hybrid-runtime switch turned off in tauri.conf.json (build.windows.staticVCRuntime).
    Invoke-Native 'tauri build' { & npm.cmd run tauri -- build --no-bundle --ci -- --locked }
    Pop-Location
}

# Where cargo puts the binaries: the workspace target folder.
$metaJson = & cargo metadata --format-version 1 --no-deps --offline --locked
if ($LASTEXITCODE -ne 0) { Stop-Package 'cargo metadata failed' }
$targetDir = ($metaJson | Out-String | ConvertFrom-Json).target_directory
$releaseDir = Join-Path $targetDir 'release'
$exes = @(
    @{ Name = 'yoinkd.exe'; Path = (Join-Path $releaseDir 'yoinkd.exe') },
    @{ Name = 'yoink.exe'; Path = (Join-Path $releaseDir 'yoink.exe') }
)
Write-Host "  binaries: $releaseDir"

# --- 4. Third-party licenses ------------------------------------------------------------------

if (-not [System.IO.Path]::IsPathRooted($OutDir)) { $OutDir = Join-Path $root $OutDir }
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
$packageName = "Yoink-$version-win-x64"
$stage = Join-Path $OutDir $packageName
$zip = Join-Path $OutDir "$packageName.zip"
$setupName = "$packageName-setup.exe"
$setup = Join-Path $OutDir $setupName
$sums = Join-Path $OutDir 'SHA256SUMS.txt'
# Only made with -UpdateKey; removed first either way, so none is left over from another build.
$setupSig = "$setup.sig"
$latest = Join-Path $OutDir 'latest.json'
$releaseNotes = Join-Path $OutDir 'RELEASE-NOTES.md'
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
foreach ($old in @($zip, $setup, $sums, $setupSig, $latest, $releaseNotes)) {
    if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force }
}
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Write-Step 'third-party licenses (scripts/licenses.mjs: policy, THIRD_PARTY_NOTICES check, license texts)'
$licenses = Join-Path $stage 'THIRD_PARTY_LICENSES.txt'
$licenseOutput = @(& node (Join-Path $root 'scripts\licenses.mjs') --out $licenses)
$licenseExit = $LASTEXITCODE
foreach ($l in $licenseOutput) { Write-Host $l }
if ($licenseExit -ne 0) { Stop-Package "licenses.mjs (exit code $licenseExit)" }
# A license text that a person still has to add (licenses.mjs prints "warning: <what> (<how>)").
$licenseGaps = @($licenseOutput | Where-Object { "$_" -match '^warning: ' } | ForEach-Object { "$_".Substring(9) })
foreach ($g in $licenseGaps) { Write-Warn "THIRD_PARTY_LICENSES.txt is incomplete: $g" }
if ($licenseGaps.Count -gt 0) {
    $licenseLine = 'incomplete (' + (($licenseGaps | ForEach-Object { ($_ -split ' \(', 2)[0] }) -join '; ') + ')'
} else {
    $licenseLine = 'complete'
}

# --- 5. Verify the binaries -------------------------------------------------------------------

Write-Step 'verify binaries (x64, statically linked C runtime)'
foreach ($e in $exes) { Test-StaticExe $e.Name $e.Path }
Write-Host '  no C runtime DLL imported'

# --- 6. Stage ---------------------------------------------------------------------------------

Write-Step "stage $stage"
foreach ($e in $exes) { Copy-Item -LiteralPath $e.Path -Destination (Join-Path $stage $e.Name) }
foreach ($f in @('LICENSE', 'NOTICE', 'THIRD_PARTY_NOTICES', 'README.md')) {
    Copy-Item -LiteralPath (Join-Path $root $f) -Destination (Join-Path $stage $f)
}

$ffmpegLine = 'no'
if ($ffmpegSource) {
    $ffmpegHash = Get-Sha256 $ffmpegSource
    Copy-Item -LiteralPath $ffmpegSource -Destination (Join-Path $stage 'ffmpeg.exe')
    # fetch-ffmpeg.ps1 writes ffmpeg.provenance.json next to the ffmpeg.exe it extracts: the
    # version, the addresses, the hashes and the license of what it fetched. The origin is known
    # when that record is complete and names this exact ffmpeg.exe.
    $provFile = Join-Path (Split-Path -Parent $ffmpegSource) 'ffmpeg.provenance.json'
    $known = $false
    $prov = $null
    if (Test-Path -LiteralPath $provFile) {
        $prov = Get-Content -LiteralPath $provFile -Raw -Encoding UTF8 | ConvertFrom-Json
        $known = ($prov.ffmpeg_exe_sha256 -eq $ffmpegHash) -and $prov.version -and $prov.url -and
            $prov.archive_sha256 -and $prov.license -and $prov.source_url
    }
    $t = New-Object System.Collections.Generic.List[string]
    $t.Add('FFmpeg (ffmpeg.exe)')
    $t.Add('===================')
    $t.Add('')
    $t.Add('ffmpeg.exe in this folder is FFmpeg, a separate program under its own license. Yoink does')
    $t.Add('not link FFmpeg and contains no FFmpeg code: the Yoink window runs ffmpeg.exe as a child')
    $t.Add('process for thumbnails, waveforms, preview audio and export. Yoink''s MPL-2.0 license')
    $t.Add('does not apply to ffmpeg.exe, and FFmpeg''s license does not apply to Yoink.')
    $t.Add('')
    $t.Add('FFmpeg is licensed under the LGPL-2.1-or-later or, when built with GPL components such as')
    $t.Add('libx264, under the GPL. You may obtain the complete corresponding source code of this')
    $t.Add('build as stated below.')
    $t.Add('')
    $t.Add("SHA-256 of ffmpeg.exe: $ffmpegHash")
    if ($known) {
        $t.Add("Version:               $($prov.version)")
        $t.Add("License of this build: $($prov.license)")
        $t.Add("Binary from:           $($prov.url)")
        $t.Add("Archive SHA-256:       $($prov.archive_sha256)")
        $t.Add("Source code:           $($prov.source_url)")
        $t.Add("FFmpeg upstream:       https://ffmpeg.org/")
        # FFmpeg's source does not hold the libraries compiled into ffmpeg.exe, so the notice also
        # says where theirs is. Their versions are in the archive's README.txt, which is copied
        # below. Compare this list with that one when the essentials build gains a library.
        $t.Add('')
        $t.Add('The source code above is FFmpeg''s own. ffmpeg.exe also has the libraries below built')
        $t.Add('into it. README.txt, at the end of this file, lists their versions. In a version such as')
        $t.Add('0.17.5-25-g21b5a54, the part after the "g" is the Git commit. Their source code is at:')
        $t.Add('')
        foreach ($lib in @(
                'amf-headers     https://github.com/GPUOpen-LibrariesAndSDKs/AMF',
                'aom             https://aomedia.googlesource.com/aom',
                'avisynth+       https://github.com/AviSynth/AviSynthPlus',
                'cairo           https://gitlab.freedesktop.org/cairo/cairo',
                'curl            https://github.com/curl/curl',
                'ffnvcodec       https://github.com/FFmpeg/nv-codec-headers',
                'freetype        https://gitlab.freedesktop.org/freetype/freetype',
                'fribidi         https://github.com/fribidi/fribidi',
                'game-music-emu  https://github.com/libgme/game-music-emu',
                'gsm             https://www.quut.com/gsm/',
                'harfbuzz        https://github.com/harfbuzz/harfbuzz',
                'lame            https://sourceforge.net/projects/lame/files/lame/',
                'libass          https://github.com/libass/libass',
                'libssh          https://www.libssh.org/files/',
                'libvo-amrwbenc  https://github.com/mstorsjo/vo-amrwbenc',
                'libvpl          https://github.com/intel/libvpl',
                'libwebp         https://chromium.googlesource.com/webm/libwebp',
                'openal-soft     https://github.com/kcat/openal-soft',
                'opencore-amr    https://sourceforge.net/projects/opencore-amr/files/',
                'openjpeg2       https://github.com/uclouvain/openjpeg',
                'openmpt         https://github.com/OpenMPT/openmpt',
                'opus            https://github.com/xiph/opus',
                'rubberband      https://github.com/breakfastquay/rubberband',
                'SDL             https://github.com/libsdl-org/SDL',
                'speex           https://github.com/xiph/speex',
                'srt             https://github.com/Haivision/srt',
                'theora          https://github.com/xiph/theora',
                'vaapi           https://github.com/intel/libva',
                'vapoursynth     https://github.com/vapoursynth/vapoursynth',
                'vidstab         https://github.com/georgmartius/vid.stab',
                'vmaf            https://github.com/Netflix/vmaf',
                'vorbis          https://github.com/xiph/vorbis',
                'vpx             https://chromium.googlesource.com/webm/libvpx',
                'x264            https://code.videolan.org/videolan/x264',
                'x265            https://github.com/Multicorewareinc/x265',
                'xvidcore        https://downloads.xvid.com/downloads/',
                'zeromq          https://github.com/zeromq/libzmq',
                'zimg            https://github.com/sekrit-twc/zimg'
            )) { $t.Add("  $lib") }
        $t.Add('')
        $t.Add('README.txt names these libraries too, without their versions:')
        $t.Add('')
        foreach ($lib in @(
                'bzip2           https://sourceware.org/pub/bzip2/',
                'fontconfig      https://gitlab.freedesktop.org/fontconfig/fontconfig',
                'gmp             https://gmplib.org/download/gmp/',
                'gnutls          https://www.gnupg.org/ftp/gcrypt/gnutls/',
                'libiconv        https://ftp.gnu.org/pub/gnu/libiconv/',
                'libxml2         https://gitlab.gnome.org/GNOME/libxml2',
                'xz              https://github.com/tukaani-project/xz',
                'zlib            https://github.com/madler/zlib'
            )) { $t.Add("  $lib") }
        foreach ($lf in @($prov.files)) {
            $p = Join-Path (Split-Path -Parent $ffmpegSource) $lf
            if ($lf -ne 'ffmpeg.exe' -and (Test-Path -LiteralPath $p -PathType Leaf)) {
                $t.Add('')
                $t.Add("--- $lf (from the FFmpeg archive) ---")
                $t.Add(([System.IO.File]::ReadAllText($p) -replace "`r`n", "`n").TrimEnd())
            }
        }
        $ffmpegLine = "yes, $($prov.version) from $($prov.url) (sha256 $ffmpegHash)"
    } else {
        $t.Add('Origin:                not recorded. This ffmpeg.exe was supplied by the packager; it is')
        $t.Add('                       not one that scripts/fetch-ffmpeg.ps1 fetched and recorded. Run')
        $t.Add('                       "ffmpeg.exe -L" for its license and "ffmpeg.exe -version" for')
        $t.Add('                       its configuration.')
        $t.Add("FFmpeg upstream:       https://ffmpeg.org/ (source: https://ffmpeg.org/download.html)")
        $ffmpegLine = "yes, supplied by the packager, origin not recorded (sha256 $ffmpegHash)"
        Write-Warn "ffmpeg.exe has no matching record from scripts/fetch-ffmpeg.ps1 (ffmpeg.provenance.json next to it); FFMPEG-LICENSE.txt says its origin is not recorded."
    }
    Write-Utf8File (Join-Path $stage 'FFMPEG-LICENSE.txt') (($t -join "`n") + "`n")
}

# BUILD-INFO.txt is written once the installer step (if any) is done, so it can say so.
$builtAt = [DateTime]::UtcNow.ToString('yyyy-MM-dd HH:mm:ss')
function Write-BuildInfo([string]$installerLine) {
    $buildInfo = @(
        "Yoink $version (portable, Windows x64)",
        "Commit:     $commit",
        "Tree:       $(if ($dirty) { 'dirty (uncommitted changes were built)' } else { 'clean' })",
        "Built:      $builtAt UTC",
        "Rust:       $rustcVersion",
        "Node:       $nodeVersion",
        "C runtime:  statically linked (no Visual C++ redistributable needed)",
        "FFmpeg:     $ffmpegLine",
        "Licenses:   $licenseLine",
        "Installer:  $installerLine"
    )
    Write-Utf8File (Join-Path $stage 'BUILD-INFO.txt') (($buildInfo -join "`n") + "`n")
}
Write-BuildInfo 'no'

# --- 7. Smoke test ----------------------------------------------------------------------------

if ($SmokeTest) {
    Write-Step 'smoke test (staged yoinkd.exe selftest clip, profile t41, temporary data folder)'
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("yoink-t41-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    $oldProfile = $env:YOINK_PROFILE
    $oldData = $env:YOINK_DATA_DIR
    $env:YOINK_PROFILE = 't41'
    $env:YOINK_DATA_DIR = $tmp
    $outFile = Join-Path $tmp 'selftest.out.txt'
    $errFile = Join-Path $tmp 'selftest.err.txt'
    $code = $null
    try {
        $p = Start-Process -FilePath (Join-Path $stage 'yoinkd.exe') -ArgumentList @('selftest', 'clip') `
            -WorkingDirectory $tmp -NoNewWindow -PassThru `
            -RedirectStandardOutput $outFile -RedirectStandardError $errFile
        $null = $p.Handle   # keeps the exit code readable after the process ends
        if (-not $p.WaitForExit(180000)) {
            Stop-Process -Id $p.Id -Force
            $code = 'timeout'
        } else {
            $code = $p.ExitCode
        }
    } finally {
        $env:YOINK_PROFILE = $oldProfile
        $env:YOINK_DATA_DIR = $oldData
    }
    $lines = @()
    if (Test-Path -LiteralPath $outFile) { $lines += @(Get-Content -LiteralPath $outFile -Encoding UTF8) }
    if (Test-Path -LiteralPath $errFile) { $lines += @(Get-Content -LiteralPath $errFile -Encoding UTF8) }
    foreach ($l in $lines) { Write-Host "  | $l" }
    $passed = ($code -eq 0) -and (@($lines | Where-Object { $_ -match '^selftest clip: PASS' }).Count -gt 0)
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $tmp) { Write-Warn "could not remove $tmp" }
    if (-not $passed) { Stop-Package "smoke test failed (exit code $code)" }
    Write-Host "  smoke test passed (exit code 0); temporary folder removed"
}

# --- 8. Installer -----------------------------------------------------------------------------

if ($Installer) {
    Write-Step "installer (Tauri bundler, NSIS, per user): $setup"
    # What the bundler installs comes from the portable folder just staged, so the installer
    # and the zip carry the same bytes: the recorder as the external binary the bundler expects
    # (installed as yoinkd.exe), the license files and the README (installed beside yoink.exe,
    # where the About page looks for them) and, with -Ffmpeg, FFmpeg and its license note.
    $tauriDir = Join-Path $ui 'src-tauri'
    $bundleStage = Join-Path $tauriDir 'installer\stage'
    if (Test-Path -LiteralPath $bundleStage) { Remove-Item -LiteralPath $bundleStage -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $bundleStage | Out-Null
    Copy-Item -LiteralPath (Join-Path $stage 'yoinkd.exe') -Destination (Join-Path $bundleStage 'yoinkd-x86_64-pc-windows-msvc.exe')
    foreach ($f in @('LICENSE', 'NOTICE', 'THIRD_PARTY_NOTICES', 'THIRD_PARTY_LICENSES.txt', 'README.md')) {
        Copy-Item -LiteralPath (Join-Path $stage $f) -Destination (Join-Path $bundleStage $f)
    }
    $configs = @('--config', (Join-Path $tauriDir 'tauri.installer.conf.json'))
    if ($ffmpegSource) {
        foreach ($f in @('ffmpeg.exe', 'FFMPEG-LICENSE.txt')) {
            Copy-Item -LiteralPath (Join-Path $stage $f) -Destination (Join-Path $bundleStage $f)
        }
        # A second overlay, merged into the first one's resources.
        $ffmpegConfig = Join-Path $bundleStage 'ffmpeg.conf.json'
        Write-Utf8File $ffmpegConfig ('{ "bundle": { "resources": { ' +
            '"installer/stage/ffmpeg.exe": "ffmpeg.exe", ' +
            '"installer/stage/FFMPEG-LICENSE.txt": "FFMPEG-LICENSE.txt" } } }' + "`n")
        $configs += @('--config', $ffmpegConfig)
    }
    Get-ChildItem -LiteralPath $bundleStage -File | Sort-Object Name | ForEach-Object {
        Write-Host ('  staged {0,12:N0}  {1}' -f $_.Length, $_.Name)
    }

    Update-NodeModules
    # The overlay changes the configuration compiled into yoink.exe, so cargo builds yoink.exe
    # again here; the portable folder takes that build below, so both carry the same binary.
    Push-Location $ui
    try {
        Invoke-Native 'tauri build (installer)' { & npm.cmd run tauri -- build @configs --bundles nsis --ci -- --locked }
    } finally { Pop-Location }

    # The Tauri build copies the bundle resources next to target\release\yoink.exe. An
    # ffmpeg.exe left there would be found by yoinkd.exe's `selftest sync` and the tests run from
    # that folder, so the FFmpeg copies are removed again (the license files are harmless).
    if ($ffmpegSource) {
        foreach ($f in @('ffmpeg.exe', 'FFMPEG-LICENSE.txt')) {
            $copy = Join-Path $releaseDir $f
            if ((Test-Path -LiteralPath $copy -PathType Leaf) -and
                ((Get-Sha256 $copy) -eq (Get-Sha256 (Join-Path $bundleStage $f)))) {
                Remove-Item -LiteralPath $copy -Force
            }
        }
    }

    $nsisDir = Join-Path $releaseDir 'bundle\nsis'
    $built = @(Get-ChildItem -LiteralPath $nsisDir -Filter "*_$($version)_x64-setup.exe" -File -ErrorAction SilentlyContinue)
    if ($built.Count -ne 1) { Stop-Package "expected one *_$($version)_x64-setup.exe in $nsisDir, found $($built.Count)" }
    Copy-Item -LiteralPath $built[0].FullName -Destination $setup

    # Same binaries in the installer and the portable folder. The rendered script must pack
    # target\release\yoink.exe and the staged recorder; the portable folder then takes that
    # yoink.exe. The bundler writes its bundle-type marker into the copy it packs (three bytes,
    # __TAURI_BUNDLE_TYPE_VAR_UNK becomes _NSS; Tauri's updater reads it only to pick the entry
    # of latest.json, where it falls back to the one entry that file has) and puts the file back
    # afterwards, so the installed yoink.exe differs from the portable one in those three bytes
    # only.
    $nsi = Join-Path $releaseDir 'nsis\x64\installer.nsi'
    $nsiText = [System.IO.File]::ReadAllText($nsi)
    $newUi = Join-Path $releaseDir 'yoink.exe'
    $packedUi = '!define MAINBINARYSRCPATH "' + $newUi + '"'
    $packedRecorder = '"/oname=yoinkd.exe" "' + (Join-Path $bundleStage 'yoinkd-x86_64-pc-windows-msvc.exe') + '"'
    if (-not $nsiText.Contains($packedUi)) { Stop-Package "$nsi does not pack $newUi" }
    if (-not $nsiText.Contains($packedRecorder)) { Stop-Package "$nsi does not pack the staged recorder as yoinkd.exe" }
    Test-StaticExe 'yoink.exe (installer build)' $newUi
    if ((Get-Sha256 $newUi) -ne (Get-Sha256 (Join-Path $stage 'yoink.exe'))) {
        Write-Host '  yoink.exe was rebuilt with the installer configuration; the portable folder takes this build'
        Copy-Item -LiteralPath $newUi -Destination (Join-Path $stage 'yoink.exe') -Force
    }
    if ((Get-Sha256 (Join-Path $bundleStage 'yoinkd-x86_64-pc-windows-msvc.exe')) -ne (Get-Sha256 (Join-Path $stage 'yoinkd.exe'))) {
        Stop-Package 'the recorder staged for the installer differs from the portable one'
    }
    $s = Get-Item -LiteralPath $setup
    Write-Host "  installer: $($s.Name), $('{0:N0}' -f $s.Length) bytes (not code-signed)"
    Write-Host "  rendered script: $nsi"
    Write-BuildInfo "yes, $setupName (NSIS, per user, not code-signed), with this folder's yoinkd.exe and yoink.exe (the installed yoink.exe carries the bundler's bundle-type marker)"

    # --- 8b. Update signature, latest.json and release notes (D-57) ---------------------------
    if ($updateKeyPath) {
        Write-Step 'update signature (tauri signer sign), latest.json and RELEASE-NOTES.md'
        # The key reaches the Tauri CLI as a path in its environment, for this one call.
        $oldKeyPath = $env:TAURI_SIGNING_PRIVATE_KEY_PATH
        $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $updateKeyPath
        Push-Location $ui
        try {
            # --app-version binds the signature to the version: the window refuses an update
            # whose latest.json announces another one (requireSignedVersion).
            # No redirection here: the CLI writes its notes to stderr, and Windows PowerShell 5.1
            # turns a redirected stderr line of a native program into an error that stops the
            # script. What it prints is the path of the .sig file and the signature, never the key.
            & npm.cmd run --silent tauri -- signer sign --app-version $version $setup
            $signExit = $LASTEXITCODE
        } finally {
            Pop-Location
            $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $oldKeyPath
        }
        if ($signExit -ne 0) {
            Stop-Package "tauri signer sign (exit code $signExit). A key with a password needs TAURI_SIGNING_PRIVATE_KEY_PASSWORD, or an interactive console."
        }
        if (-not (Test-Path -LiteralPath $setupSig -PathType Leaf)) { Stop-Package "tauri signer sign did not write $setupSig" }
        Write-Host "  signed: $(Split-Path -Leaf $setupSig)"
        # Checks the signature against the public key compiled into yoink.exe and the version,
        # then writes latest.json and RELEASE-NOTES.md.
        Invoke-Native 'changelog.mjs manifest' {
            & node (Join-Path $root 'scripts\changelog.mjs') manifest --installer $setup --signature $setupSig --out $OutDir
        }
    } else {
        Write-Warn "no -UpdateKey: this installer is not signed for in-app updates and no latest.json was written. Do not publish it as a release: installed copies of Yoink could not update to it."
    }
}

# --- 9. Zip and summary -----------------------------------------------------------------------

if (-not $NoZip) {
    Write-Step "zip $zip"
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $fs = [System.IO.File]::Open($zip, [System.IO.FileMode]::CreateNew)
    try {
        $archive = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($f in (Get-ChildItem -LiteralPath $stage -File | Sort-Object Name)) {
                $entry = $archive.CreateEntry("$packageName/$($f.Name)", [System.IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime = $f.LastWriteTime
                $w = $entry.Open()
                try {
                    $r = [System.IO.File]::OpenRead($f.FullName)
                    try { $r.CopyTo($w) } finally { $r.Dispose() }
                } finally { $w.Dispose() }
            }
        } finally { $archive.Dispose() }
    } finally { $fs.Dispose() }
}

Write-Step 'package contents'
foreach ($f in (Get-ChildItem -LiteralPath $stage -File | Sort-Object Name)) {
    Write-Host ('  {0,12:N0}  {1}' -f $f.Length, $f.Name)
}
Write-Host ''
foreach ($e in $exes) { Write-Host "  SHA-256 $((Get-Sha256 (Join-Path $stage $e.Name)))  $($e.Name)" }
$sumLines = @()
foreach ($a in @($zip, $setup)) {
    if (Test-Path -LiteralPath $a -PathType Leaf) {
        $item = Get-Item -LiteralPath $a
        $hash = Get-Sha256 $a
        Write-Host "  SHA-256 $hash  $($item.Name) ($('{0:N0}' -f $item.Length) bytes)"
        $sumLines += "$hash  $($item.Name)"
    }
}
if ($sumLines.Count -gt 0) {
    Write-Utf8File $sums (($sumLines -join "`n") + "`n")
    Write-Host "  $sums"
}
if (Test-Path -LiteralPath $latest -PathType Leaf) {
    Write-Host ''
    Write-Host "  For the GitHub release v$($version): upload $(Split-Path -Leaf $zip), $setupName,"
    Write-Host "  latest.json and SHA256SUMS.txt, and use RELEASE-NOTES.md as its text. Installed copies"
    Write-Host "  see the update once the release is published as the latest one."
}
foreach ($g in $licenseGaps) { Write-Warn "THIRD_PARTY_LICENSES.txt is incomplete: $g" }
if ($dirty) { Write-Warn "built from a dirty working tree (commit $commit plus uncommitted changes)." }
Write-Host ''
Write-Host "package: done: $stage"
exit 0
