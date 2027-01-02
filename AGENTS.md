# AGENTS.md

Contributor and coding-agent reference for Yoink. See [README.md](README.md) for user-facing
documentation. This file covers repository layout, builds, tests, packaging, behavioral invariants,
and contribution rules.

## Overview

Yoink consists of two executables:

- **`yoinkd.exe`** (`crates/yoink-daemon`): the native background recorder with a system tray icon.
  Captures a display, encodes video/audio on the GPU, buffers encoded packets in RAM, and writes MP4
  clips on hotkey. Has no web runtime and never invokes FFmpeg.
- **`yoink.exe`** (`apps/ui`): the Tauri 2 + Svelte 5 + TypeScript desktop UI for the clip library,
  editor, export, and settings. Runs only while its window is open and invokes `ffmpeg.exe` as a
  subprocess for thumbnails, preview audio, waveforms, and exports.

Both processes communicate over a local named pipe restricted to the current Windows user account
(rejecting remote connections). `yoinkd.exe` makes no network connections. `yoink.exe` makes only
one type: checking GitHub releases for updates and downloading the installer on user confirmation
(see [Updates](#updates)).

## Project layout

| Path | Contents |
|---|---|
| `crates/yoink-media` | Time base, shared packet types, H.264 bitstream utilities, replay ring buffer |
| `crates/yoink-mp4` | Index-first (`moov`-first) MP4 writer, minimal reader, lossless clip cutter |
| `crates/yoink-proto` | Settings schema, IPC messages, status types, hotkey parsing, paths, clip metadata |
| `crates/yoink-win` | Windows utilities: QPC clock, timer, COM/Media Foundation guards, D3D11 device, process table, perf helpers |
| `crates/yoink-capture` | Windows Graphics Capture source, HDR tone-mapping, BGRA-to-NV12 conversion |
| `crates/yoink-encode` | Hardware H.264 encoder (Media Foundation), AAC encoder |
| `crates/yoink-audio` | Process-loopback, endpoint-loopback, and mic capture; three-track routing and mixing |
| `crates/yoink-export` | FFmpeg detection, export planning/execution, thumbnails, waveforms |
| `crates/yoink-game` | Foreground window probe, game classifier, active-game tracker |
| `crates/yoink-shell` | Tray icon and menu, save notification toast and sound, low-level keyboard hook |
| `crates/yoink-daemon` | `yoinkd.exe`: recording pipeline, IPC server, self-tests, benchmark |
| `apps/ui` | `yoink.exe`: Svelte 5 + TypeScript (`src/`, design tokens in `src/styles/`) and Tauri Rust backend (`src-tauri/`, updater in `src-tauri/src/update/`) |
| `apps/ui/src-tauri/installer`, `tauri.installer.conf.json` | NSIS installer hooks and installer-only Tauri bundle config |
| `scripts` | Gate (`check.ps1`), packaging, license bundle generator, FFmpeg fetcher, changelog/release CLI, real-window smoke test, save-sound synthesizer |
| `CHANGELOG.md` | User-facing changelog; source for GitHub release notes, in-app update notes, and **What's new** |

### Design documents

Design specs (architecture, decisions, UI spec, manual tests) are not tracked in git. Code comments
reference them by section or ID (e.g., `architecture 7.5`, `ui-spec 6.2`, `D-52`, `M-104`). If a
gitignored `docs/` directory exists in your checkout, read it, keep it up to date with your
changes, and never commit it.

## Prerequisites

- Windows 11, x64.
- Rust (stable via `rustup`). `rust-toolchain.toml` selects stable with `x86_64-pc-windows-msvc`,
  `clippy`, and `rustfmt`. Workspace uses Rust edition 2024 (developed on Rust 1.100).
- Visual Studio Build Tools with the C++ workload and Windows SDK.
- Node.js with npm (developed on Node 26). UI uses npm with a committed `package-lock.json`.
- Git and PowerShell 5.1+.
- FFmpeg on `PATH` for hardware tests that require it.

Core dependency versions are pinned in `Cargo.toml` (`windows` 0.101, `tauri` 2.13) and
`apps/ui/package.json` (`svelte` 5.63, `vite` 8.4, `@tauri-apps/cli` 2.13).

All builds statically link the C runtime (`.cargo/config.toml`). Do not set `RUSTFLAGS`: it
overrides `.cargo/config.toml` rather than appending, and `package.ps1` refuses to run while it is
set.

## Build

Recorder (from repository root):

```powershell
cargo build --release -p yoink-daemon
```

Produces `target\release\yoinkd.exe`.

Window (from `apps\ui`):

```powershell
npm ci
npm run tauri build -- --no-bundle
```

Produces `target\release\yoink.exe`. Always build the UI via Tauri—a plain `cargo build` of
`yoink-ui` produces a dev binary that expects the Vite server (`npm run dev` on `127.0.0.1:1420`)
and opens an empty window without it. If `allo-font` is missing, builds and `npm run dev` fail
until you run `npm ci`.

### Development builds and profiles

Debug builds default to the `dev` profile, isolating settings, logs, and clips under
`%APPDATA%\Yoink-dev`, `%LOCALAPPDATA%\Yoink-dev`, and `%USERPROFILE%\Videos\Yoink-dev`. Set
`YOINK_PROFILE` to select another profile, or `YOINK_DATA_DIR` to redirect all data directories
(used by tests). **Start with Windows** modifies the `Run` registry key only in the `default`
profile without `YOINK_DATA_DIR`.

## The gate

Run this before merging any change:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

Steps executed in order (fail-fast):

1. Changelog validation (`node scripts/changelog.mjs check`): validates `CHANGELOG.md` format,
   confirms its newest release matches `Cargo.toml` and `apps/ui/package.json`, and runs script
   unit tests
2. `cargo fmt --all --check`
3. `npm ci` in `apps\ui` (when `node_modules` is missing or older than `package-lock.json`)
4. `npm run check` (`svelte-check`, TypeScript check, and UI unit tests)
5. `npm run build`
6. `cargo clippy --workspace --all-targets -- -D warnings`
7. `cargo test --workspace`

## Hardware tests

Tests requiring a GPU, audio devices, an interactive desktop session, or FFmpeg are marked
`#[ignore = "hardware"]`. Run them via the gate:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1 -Hardware
```

Or directly with `cargo test --workspace -- --ignored`. Run these on real hardware whenever you
modify capture, encoding, audio, or the recorder.

Desktop impact while running:

- Launches temporary test-profile recorders (displaying tray icons briefly) with isolated temp data
  directories.
- Displays a small topmost corner window, triggers a save toast, injects two `F24` key presses,
  plays brief tones/clicks (plus each save sound once on the default output), and flashes color
  patches for color-accuracy checks.
- Do not run while playing a game.
- Requires an otherwise idle machine: zero-dropped-frame assertions, benchmarks, and clip FPS checks
  will fail under heavy CPU/GPU contention.
- Any UAC or Windows Security prompt dimming the desktop will fail color tests.

### Output-recording tests and background audio

Output-recording tests (`hw_endpoint_*` in `yoink-audio` and `device_mode::hw_device_mode_tracks`
in `yoink-daemon`) play a quiet -30 dBFS test tone (up to 2 s) on the default output
(`hw_endpoint_isolation` uses a second output if available). The daemon test records the default
output into a temporary clip and deletes it afterward. No system audio settings are changed.

Because endpoint loopback captures all audio on the device, these tests tolerate ambient audio:

- They measure ambient noise around the test frequency and widen level tolerances by the maximum
  error that noise could introduce.
- Isolation passes if the secondary output reads below threshold or within 3 dB of its own noise
  floor.
- If background audio makes a check inconclusive, it retries up to 3 times, prints `SKIPPED` with
  the check name and measured level, and passes rather than flaking.
- Incorrect levels, missing tones, or real leaks still fail.
- `hw_endpoint_default_level_other_sound` injects its own quiet background audio alongside the tone
  to exercise this tolerance path.

For maximum test coverage with zero skips, keep other audio quiet while running hardware tests.

## Smoke test of the real window

```powershell
node scripts/smoke-window.mjs --dir <folder containing yoink.exe and yoinkd.exe>
```

Drives the built `yoink.exe` against the built `yoinkd.exe` via the WebView2 debugging port
(requires Node 22+).

- Uses profile `smoke` and a fresh temp data directory (cleaned up automatically unless `--keep` is
  passed). Use `--port` to override the debugging port (default `9339`).
- Executes two runs:
  - **Run A** (recorder pre-started): verifies frameless window chrome, window controls, status
    popover, Allo font loading, Settings, synthetic in-app updates, clip library, editor, single and
    batch export, and saving trims (new clip and overwrite) and crops.
  - **Run B** (window launches recorder): verifies cold launch, update-off behavior without test
    hooks, window state persistence, and closing via the custom Close button.
- Updates are tested against a local `127.0.0.1` HTTP server serving synthetic version `99.0.0`
  signed with an ephemeral test key. Run A verifies automatic checking, plain-text release note
  rendering, signature verification, tampered-installer rejection, and wrong-version-signature
  rejection. Run B verifies no requests are made without test hooks. No installer is executed and no
  network requests leave localhost.
- Test clips are generated via FFmpeg (adjacent to binaries or on `PATH`; clip steps are skipped if
  unavailable).
- Displays a window for ~1 minute, takes no screenshots, injects no OS-level input, plays no save
  sounds, leaves installed copies untouched, and aborts if binaries from `--dir` are already
  running.
- Prints `SMOKE PASSED` (exit 0) or `SMOKE FAILED` (exit 1). Fails on unexpected exits, uncaught
  page errors, or panic/`ERROR` log lines.

**Security invariants to preserve:**
- `YOINK_TEST_WEBVIEW_PORT` opens the WebView2 debugging port **only** in non-default profiles.
- `YOINK_TEST_UPDATE_URL` (loopback `http://` only) and `YOINK_TEST_UPDATE_PUBKEY` are honored
  **only** in non-default profiles, and disable running the installer.

Installed copies can never be redirected or debugged via environment variables.

## Packaging

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
```

Builds both release binaries (`cargo build --release --locked -p yoink-daemon`
and `npm run tauri -- build --no-bundle --ci -- --locked`, running `npm ci` first if needed),
generates `THIRD_PARTY_LICENSES.txt` via `scripts\licenses.mjs`, verifies both binaries are x64 with
no dynamic CRT imports, stages `dist\Yoink-<version>-win-x64\`, and zips it. Makes no network
requests, never launches `yoink.exe` or the installer, and warns on a dirty working tree.

| Option | Effect |
|---|---|
| `-OutDir <dir>` | Output directory (default `dist`, relative to repo root) |
| `-SkipBuild` | Reuse existing release binaries from `target\release\` |
| `-Ffmpeg <path>` | Bundle `ffmpeg.exe` and `FFMPEG-LICENSE.txt` in portable folder and installer |
| `-Installer` | Build per-user NSIS installer (`dist\Yoink-<version>-win-x64-setup.exe`) from staged files |
| `-UpdateKey <path>` | With `-Installer`: sign installer for in-app updates and write `dist\latest.json` + `dist\RELEASE-NOTES.md` |
| `-NoZip` | Stage folder without zipping |
| `-SmokeTest` | Run staged `yoinkd.exe selftest clip` under a temporary test profile |
| `-VerifyOnly <exe>` | Verify x64 architecture and static CRT linkage only; skips build |

Writes `dist\SHA256SUMS.txt` for the zip (and installer if built). Aborts if `CHANGELOG.md` is
invalid or missing a section for the packaged version.

Portable folder contents:

| File | Purpose |
|---|---|
| `yoinkd.exe` | Background recorder |
| `yoink.exe` | Desktop UI window |
| `README.md` | User documentation |
| `LICENSE`, `NOTICE` | MPL-2.0 license and copyright notice |
| `THIRD_PARTY_NOTICES`, `THIRD_PARTY_LICENSES.txt` | Direct dependency notices and full transitive license bundle |
| `BUILD-INFO.txt` | Commit hash, toolchain versions, FFmpeg and license status |
| `ffmpeg.exe`, `FFMPEG-LICENSE.txt` | Included only with `-Ffmpeg` |

Installed folder contents match the above minus `BUILD-INFO.txt`, plus `uninstall.exe`.

### License bundle

`THIRD_PARTY_LICENSES.txt` includes every Rust crate and npm package compiled into Yoink along with
its license text. Packaging fails if any dependency uses a license outside the permissive allowlist
or if a direct dependency is missing or mismatched in `THIRD_PARTY_NOTICES`.

Because `webview2-com-sys` (0.39.1) embeds the WebView2 SDK loader without a license file, its
license (`Microsoft.Web.WebView2` NuGet v1.0.3800.47 `LICENSE.txt`) is checked into
`scripts/license-texts/webview2-sdk.txt`. Update this file whenever `webview2-com-sys` upgrades its
SDK version. Apache-2.0 fallback text for packages omitting a license file lives at
`scripts/license-texts/apache-2.0.txt`.

### Installer

Built via Tauri's NSIS bundler using `apps\ui\src-tauri\tauri.installer.conf.json` and hooks in
`apps\ui\src-tauri\installer\`. Tauri caches NSIS under `%LOCALAPPDATA%\tauri` (downloaded once on
first installer build). The installer is not Authenticode code-signed.

### Including FFmpeg

Builds of FFmpeg with `libx264` are GPL-licensed. Yoink never links FFmpeg or embeds FFmpeg code;
it is bundled only when packaging with `-Ffmpeg` (standard for official releases):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe
```

Official releases add `-UpdateKey <path>` to sign the installer for in-app updates.

`scripts\fetch-ffmpeg.ps1` fetches the latest gyan.dev "essentials" release without pinning a
version. It skips downloading when `vendor\ffmpeg\ffmpeg.provenance.json` already matches the latest
published version/hash and `ffmpeg.exe` passes hash verification (`-Force` overrides).

- Queries gyan.dev for the latest release version and expected SHA-256, downloads the archive from
  `GyanD/codexffmpeg` GitHub releases (falling back to gyan.dev), and deletes the archive and exits
  `1` on any hash mismatch or if the archive does not include GPLv3 license files.
- Extracts only `ffmpeg.exe` and top-level license/readme files into gitignored `vendor\ffmpeg\`
  with `ffmpeg.provenance.json`.
- Supports `-LocalArchive <zip>` and `-Sha256 <hash>` for offline runs.

When `ffmpeg.exe` matches `ffmpeg.provenance.json`, `FFMPEG-LICENSE.txt` records its version,
license, download URL, and source links for FFmpeg and its bundled libraries, and `BUILD-INFO.txt`
lists its version. Otherwise both report an unrecorded origin.

## Updates

In-app updates use `tauri-plugin-updater` for manifest fetching, signature verification, and running
the installer, wrapped by `apps/ui/src-tauri/src/update/` and the UI update popover/card.

- **Feed:** `https://github.com/abdeen-labs/yoink/releases/latest/download/latest.json`, compiled
  into `yoink.exe` via `plugins.updater.endpoints` in `tauri.conf.json`.
- **Signing key:** Minisign (Ed25519). The public key lives in `tauri.conf.json`
  (`plugins.updater.pubkey`). The private key is kept outside the repository—never commit, print, or
  copy it into the repo (`package.ps1` rejects keys inside the repo). Losing the private key breaks
  in-place updates for existing installs. This is separate from Windows Authenticode / SmartScreen.
- **Trust model:** `latest.json` is unsigned and treated as untrusted. Only the installer binary is
  signed. The updater requires a strictly newer semver version, enforces `requireSignedVersion`
  (preventing replay of an older signed installer under a newer version number), caps release notes
  at 16 KiB rendered as plain text (never HTML), caps download size, and never opens URLs from
  `latest.json`.
- **Channels:** Only release builds in the `default` profile without `YOINK_DATA_DIR` check for
  updates. Presence of `uninstall.exe` beside `yoink.exe` selects **Installed** (in-place update);
  absence selects **Portable** (links to GitHub releases). Debug builds and non-default profiles are
  **Off**.
- **IPC boundary:** The frontend accesses updates solely through Yoink's four Tauri commands
  (`update_status`, `update_check`, `update_install`, `update_open_download_page`) and the
  `update://status` event. Raw `updater:*` plugin permissions are intentionally omitted from
  `capabilities/default.json`—keep it that way.
- **State:** `%LOCALAPPDATA%\Yoink\update.json` stores the last check timestamp and available
  version. Stale installer files left in `%TEMP%` by previous updates are cleaned up at startup.

## Changelog and releases

[CHANGELOG.md](CHANGELOG.md) follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
serves as GitHub release notes, in-app update notes, and **What's new** in **Settings → About**
(bundled at build time).

**Adding entries:** Add user-visible changes under `## [Unreleased]` (`### Added`, `### Changed`,
`### Fixed`, or `### Removed`). Describe user impact using UI terminology ("recording", never
"buffering"). The UI notes renderer supports `**bold**`, `` `code` ``, bullet lists, and `###`
headings; markdown links render as plain text.

**Release procedure:**

1. Bump version and stamp the changelog:

   ```powershell
   node scripts/changelog.mjs release <version>
   ```

   Moves `[Unreleased]` items into a dated section for `<version>` and updates `Cargo.toml`,
   `Cargo.lock`, `apps/ui/package.json`, and `apps/ui/package-lock.json` (no git operations).
2. Review `CHANGELOG.md`, run `scripts\check.ps1`, and commit.
3. Fetch FFmpeg and build signed release artifacts:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe -UpdateKey <path-to-private-key>
   ```

   Verifies the signature against `tauri.conf.json` and writes `dist\latest.json` and
   `dist\RELEASE-NOTES.md`.
4. Run `node scripts/smoke-window.mjs --dir dist\Yoink-<version>-win-x64`.
5. Tag `v<version>`, push, and publish a non-draft, non-prerelease GitHub release using
   `dist\RELEASE-NOTES.md` and attaching the zip, installer, `latest.json`, and `SHA256SUMS.txt`.

Keep artifact filenames consistent: `latest.json` references
`releases/download/v<version>/Yoink-<version>-win-x64-setup.exe`. Never replace a published
installer in place (its signature in `latest.json` would fail verification).

Useful helpers: `node scripts/changelog.mjs notes <version>` and
`node scripts/changelog.mjs notes unreleased`.

## Recorder commands

Run from the directory containing `yoinkd.exe` after quitting any running instance (single-instance
per profile).

| Command | Purpose |
|---|---|
| `.\yoinkd.exe --console` | Runs the recorder normally (with tray icon) while logging and printing 1 Hz performance stats to the console |
| `.\yoinkd.exe bench --seconds 20 --animate` | Benchmarks the pipeline for 20 s after a 3 s warm-up, printing avg/p95/max metrics. Supports `--fps`, `--height` (`720\|1080\|1440\|2160\|native`), and `--bitrate-kbps` overrides |
| `.\yoinkd.exe selftest sync` | Measures A/V sync using 8 corner flashes + default-output clicks and verifies the saved clip via FFmpeg (adjacent, `PATH`, or `YOINK_FFMPEG`). Passes if median offset < 25 ms. Exit codes: `0` pass, `1` fail, `3` skipped (no FFmpeg) |
| `.\yoinkd.exe selftest clip` | Records and saves a 5 s clip of the primary monitor, validates its MP4 structure, and deletes it |
| `.\yoinkd.exe quit [--wait N]` | Requests clean shutdown of a running recorder and waits up to `N` s (default 10). Exit codes: `0` stopped/not running, `1` still running, `2` invalid args |

CPU and GPU overhead sampling runs only while **Settings → Performance** or the top-bar status
popover is visible.

## Save sounds

The three built-in save sounds (`crates\yoink-shell\sounds\`, 48 kHz stereo 16-bit WAV) are
procedurally synthesized by `scripts\save-sounds.mjs` (no third-party audio licenses needed).

```powershell
node scripts/save-sounds.mjs --check
```

Verifies generated audio matches the committed WAVs (omit `--check` to regenerate). Excluded from
the gate because different Node versions can differ by 1 LSB.

Do not adjust sounds by numbers alone—audition candidates by ear before replacing WAV files.

## Reference measurements

Measured on one NVIDIA H.264 machine at 20 Mbps VBR with a 30 s replay (`yoinkd bench`, 20 s runs).
Other background activity was present, so CPU figures are upper bounds. "Animated" displays a moving
window so every frame updates.

| Metric | 1080p60 static | 1080p60 animated | 1440p120 animated | 2160p60 animated |
|---|---|---|---|---|
| CPU (% of one core) | 1.3 | 3.1 | 3.8 | 4.5 |
| Working set (MiB, nearly empty ring) | 119 | 122 | 132 | 145 |
| Private bytes (MiB) | 156 | 161 | 185 | 256 |
| GPU video-encode engine (%) | 16.3 | 11.9 | 41.6 | 46.5 |
| GPU 3D engine (%) | 0.07 | 0.64 | 0.85 | 1.72 |
| Encoded fps | 60.0 | 60.0 | 119.9 | 60.0 |
| Frames dropped | 0 | 0 | 2 | 0 |

Additional single-machine measurements:

- Ring memory is in addition to working set: ~75 MB for 30 s of gameplay at 20 Mbps (142 MB hard
  cap); ~190 MB for 30 s of native 4K60 at 50 Mbps.
- Clip save latency: 165–185 ms.
- A/V sync offset: audio 0–15 ms behind video (no artificial offset applied).
- Per-app audio isolation: ≥ 94 dB rejection between tracks.
- New audio-producing apps are captured within 2 s (1.2 s measured).
- Endpoint loopback: all tested outputs accepted 48 kHz stereo; -30 dBFS tone recorded at
  -30.00 dBFS; secondary virtual output showed digital silence on the primary feed; ~0.13% of one
  CPU core per endpoint feed.

In-game FPS impact has not been benchmarked.

## Behavioral invariants

Keep these behaviors intact unless a change intentionally revises them (and updates documentation):

**Recording**

- Saved clips are at least the configured replay length and up to 1 s longer (keyframe alignment).
- **Only what's new** (`replay.only_new`, off by default): starts each clip at the previous clip's
  end (capped at replay length, aligned to the preceding keyframe so up to 1 s may overlap). Failed
  saves do not advance the marker; pipeline restarts (video setting changes, **Only in games**
  transitions) reset it; enabling the toggle respects the most recent saved clip.
- Video is never upscaled and is always SDR H.264. On HDR desktops, upper SDR highlights are gently
  compressed to preserve HDR headroom.
- Disabled audio tracks are written as silence so every clip has all three tracks.
- Buffering pauses while the PC is locked and resets with an empty ring after sleep. Manual tray
  pauses are not persisted across recorder restarts.
- With Display set to **Auto**, capture follows the active game across monitors on the initial GPU
  adapter only.
- **Fullscreen guard:** polls `D3DKMTCheckVidPnExclusiveOwnership` ~4 times/sec on the captured
  display. After ~1 s of continuous exclusive ownership (true exclusive fullscreen without
  fullscreen optimizations), releases screen capture and records audio only (repeating the last
  video frame) so Windows renders the game's cursor again. After ~1 s free, resumes capture. Brief
  flickers are ignored; monitor switches reset state; unreadable results count as free.
- While active: status adds warning `picture_hidden` (state stays `buffering`), top bar displays
  **Audio only**, tray tooltip reflects audio-only mode (no icon change, popup, focus steal, or
  sound), affected clips record `video.picture_frozen` metadata and display **Frozen video**, and
  each transition logs a `fullscreen guard:` line in `yoinkd.log`. Test hook
  `YOINK_TEST_HIDE_PICTURE_S` (non-default profiles only) simulates exclusive ownership for N
  seconds after each pipeline start.

**Hotkeys and feedback**

- Standard mode uses `RegisterHotKey` and reports "In use by another app" on conflict while keeping
  the configured setting.
- Compatibility mode uses a low-level keyboard hook that never suppresses keys and debounces presses
  within 0.8 s.
- **Clips folder hotkey** (`replay.folder_hotkey`, unset by default) opens the clips folder via
  `RegisterHotKey` in both modes (required to bring Explorer to the foreground). Cannot match the
  save hotkey; conflicts display only on its Settings row.
- Save toast sits at the bottom-right of the recorded monitor, uses `WDA_EXCLUDEFROMCAPTURE`, never
  steals focus, and is suppressed over exclusive-fullscreen games.
- Save sound is off by default with three options: Glint (default), Bloop, and Marimba (~1 s each,
  matched loudness). Turning it off preserves the selected sound. Selecting a sound or clicking
  preview plays it through `yoinkd.exe` via the exact save-sound playback path.

**Game detection**

- Classifies a process as a game if its window covers the monitor, it lives in a known game library
  path (Steam, Epic Games, Riot Games, GOG Galaxy, Xbox, Ubisoft, Battle.net, EA), or it is listed
  in **Always a game**. User lists override built-in exclusions, and **Never a game** overrides
  **Always a game**.
- Requires ~1 s of foreground focus before switching the active game.
- Retains the active game across alt-tabs and for 15 s after the game exits (keeping clip naming and
  **Only in games** active) before reverting to `Desktop` and dropping the buffer.
- Never writes game window titles to logs.

**Audio**

- App sources use include-mode process loopback (never exclude-mode, which would capture virtual
  audio router mixes including voice chat).
- Game track app mode (**All apps except Comms**) captures all apps except Comms apps, **Never
  record** (empty by default), and built-in audio routers.
- Process-tree ownership keeps launched games on Game even if launched from Discord.
- Built-in audio routers (Elgato Wave Link, SteelSeries Sonar/GG, Voicemeeter, AudioRelay) are
  always excluded in app mode and stripped from **Never record** on load.
- Output mode (**An output**) captures all audio on the chosen device; **Default** follows Windows
  default-output changes within ~2 s. Disconnected/disabled outputs report "Output not connected",
  record silence, and recover automatically when reconnected.
- Switching a track to output mode hides its app list without clearing it. Settings warns if Game
  and Comms point to the same output.

**Library, editor, and export**

- Single-clicking a clip opens the editor without selecting it. Selection requires explicit action
  (checkbox, marquee drag, `Ctrl+click`, `Shift+click`, or keyboard). `Ctrl+click` and `Shift+click`
  toggle only the clicked clip (no range selection).
- **Share** encodes to `export.share_preset` (20 MB default) with each clip's saved edits and a
  single mixed audio track, saves to `%LOCALAPPDATA%\Yoink\cache\shared` (never the exports folder),
  and copies file paths to the clipboard. Changing size in the Share bar applies only to that share.
  Shared copies are pruned after 24 hours on the next share or cache upkeep pass.
- Delete always uses the Recycle Bin and refuses if Windows would permanently delete the file.
- Editing never modifies clip files directly; edits auto-save separately. Only **Save** inside the
  save dialog (`Save…` / `Ctrl+S`) mutates a clip file.
- A crop uses even pixel coordinates and dimensions (at least 160 px per side) and applies to the
  preview, exports, and shares. Cropped exports always re-encode and start exactly at the in point.
- The save dialog (**Save trim**, **Save crop**, or **Save trim and crop**) always warns that
  overwriting is permanent and places **Save as new clip** first. Saving a trim alone performs a
  lossless stream copy without FFmpeg and snaps its start to the preceding keyframe (up to 1 s
  early, disclosed when ≥ 0.05 s). Saving a crop re-encodes video frames with FFmpeg (preserving
  1:1 frame timestamps) and stream-copies the three audio tracks; it cuts at the exact trim
  boundaries, reports progress, and can be canceled.
- Overwriting writes to a `.part` sibling, verifies duration by reading it back, and atomically
  renames over the original—leaving the original untouched on any error or cancel while keeping its
  name, timestamp, game metadata, and volume edits. **Save as new clip** assigns a new clip ID and
  leaves the original's trim and crop intact.
- Saving edits directly to clip files is restricted to Yoink-recorded clips in the clips folder and
  blocked while an export or share is active.
- Clips and exports never overwrite existing files (` (2)`, ` (3)`, etc.).
- Export size targets use decimal megabytes with a 3% safety margin. All presets except **Full
  quality** mix audio to one track, downscale FPS/resolution only as needed, and retry encoding up
  to twice if output exceeds the target.
- Size-targeted exports prefer `libx264` (two-pass) when available, falling back to FFmpeg hardware
  encoders (NVIDIA, AMD, Intel, Media Foundation in that order).
- In the editor, `Space` toggles playback regardless of focused control (except in text fields and
  modal dialogs), and mouse-activated controls blur themselves so keyboard shortcuts keep working.
- Audio preview matches exported audio.

**FFmpeg lookup order**

1. Configured path in **Settings → General → FFmpeg** (if file exists).
2. `ffmpeg.exe` adjacent to `yoink.exe`.
3. `ffmpeg.exe` on the process's initial `PATH`.
4. `ffmpeg.exe` on the current Windows user/system `PATH` (detects newly installed FFmpeg without
   restarting).

**Window behavior**

- Custom frameless title bar: empty top-bar regions drag the window, double-clicking maximizes or
  restores, and the three right-hand buttons are Minimize, Maximize/Restore, and Close.
- Retains native Windows shadow, rounded corners, edge resizing, `Win+Z`, `Win+Arrow`, and edge
  snapping (Windows 11 snap-layout hover popup is not supported).
- Suppresses browser behaviors: no default context menu outside text inputs, no reload/print
  shortcuts, no `Space` scrolling, and focus rings shown only during keyboard navigation
  (`apps/ui/src/lib/desktop-input.ts`).
- Sharing only the Yoink window in a call includes its audio. Windows' per-app capture reaches only
  direct children of `yoink.exe`, so WebView2 plays audio from its browser process instead of a
  separate audio process (`apps/ui/src-tauri/src/webview_args.rs`).
- Closing the window terminates `yoink.exe` completely while leaving `yoinkd.exe` running.
- Without `yoinkd.exe`, Settings are read-only, while the library, editor, and export remain usable.

**Updates**

- Only `yoink.exe` checks (at most once every 24 hours: ~5 s after launch and hourly while open)
  when **Check for updates** is enabled. **Check now** works even when automatic checks are off.
- Update requests send no user, machine, or version telemetry.
- Installations require explicit user click, valid signature matching the embedded public key and
  announced version, strictly newer semver, and no active export.
- Portable copies never self-modify and link to the releases page.
- Failed checks retain previously discovered update state and display a concise error in the update
  card and **Settings → About** (never in the top bar).
- Displays a one-time post-update banner with a **What's new** button after upgrading.

**Installing, updating, and uninstalling**

- Per-user installer: no admin rights, no UAC prompt, no network calls, does not install WebView2,
  defaults to `%LOCALAPPDATA%\Yoink`, and does not auto-launch the recorder.
- During upgrades, stops any `yoinkd.exe` running from the install directory (`yoinkd.exe quit
  --wait 10`, falling back to Restart Manager termination, aborting on failure) and restarts it
  afterward only if it was running.
- In-app updates invoke the installer in passive mode and reopen `yoink.exe` on completion.
- Portable copies in other directories are never touched by installer or uninstaller.
- Uninstaller removes binaries, shortcuts, and the `Yoink` `Run` registry value (unless it points to
  a portable copy). Application data is removed only when checked, deleting only Yoink-owned files.
  Clips and exports are never deleted.
- `yoinkd.exe` writes and refreshes its `HKCU\...\Run` entry on startup (default profile only).

**Files and storage**

- Settings and edits: `%APPDATA%\Yoink\` (`settings.json`, `edits\`).
- Logs, cache, update state (`update.json`), and WebView2 profile: `%LOCALAPPDATA%\Yoink\`.
- Cache prunes orphaned clip entries after 24 hours and enforces a 1 GiB LRU cap. Shared copies
  expire after 24 hours and are excluded from the 1 GiB cap. Saved edits are never auto-deleted.
- Log files rotate at 1 MiB, keeping one `.old` backup.

## Untested areas (manual verification pending)

Automated tests cover core pipelines, GPU/audio hardware paths, and the real-window smoke test. The
following scenarios have **not** yet been manually verified on real hardware—do not claim they are
tested until verified:

- Game launchers and anti-cheat process relaunches
- Live voice calls and calls routed through virtual audio routers
- Exclusive fullscreen, elevated (admin) games, and Compatibility hotkey mode in-game
- Fullscreen guard behavior, cursor visibility, and driver workarounds in real exclusive-fullscreen
  games (verified only against synthetic test apps)
- AMD and Intel hardware encoders
- HDR displays, multi-monitor setups, sleep/lock cycles, device hot-unplugging, and long sessions
- Following Windows default-output changes live
- In-game frame-rate impact
- Uploading exported clips to Discord
- Window dragging/resizing and native border/shadow/corner appearance
- Uninstaller flow
- **Only what's new** and saving trims or crops on real gameplay clips
- End-to-end in-app updates (passive installer, recorder/window restart) and portable update prompts
- Windows 11 N editions without the Media Feature Pack

Manually verified so far: hotkey clip saving in three borderless-fullscreen games (including
Deadlock and Ready or Not) and fresh installation on a second PC.

## Rules for changes

- `scripts\check.ps1` must pass before merging.
- Tests must verify real runtime behavior.
- Source files start with this header, in their language's comment syntax and without a year:

  ```rust
  // SPDX-License-Identifier: MPL-2.0
  // Copyright Abdeen Industries
  ```

  `Cargo.toml` and `package.json` files declare `MPL-2.0`.
- New third-party dependencies require justification and an entry in
  [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). Only permissive licenses are allowed.
- Do not copy code from GPL projects or any studied reference clippers.
- Every `unsafe` block must include a `// SAFETY:` comment.
- Use American English across UI copy, code, comments, identifiers, and docs (preserving exact
  third-party API/product spellings).
- Keep user-facing UI terminology plain: use **"recording"** (never "buffering") and **"replay
  memory"**. Third-party setting names keep their exact vendor wording. Code, logs, and internal
  docs may use technical terms.
- Update [README.md](README.md) whenever a change affects user-facing behavior documented there.
- Add user-visible changes under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) (see
  [Changelog and releases](#changelog-and-releases)).

## Subagents

Choose subagent models by task type:

- Implementation (writing/editing code, tests, scripts, or docs): Opus agents.
- Research (reading/searching the codebase, looking up facts): Sonnet agents.
