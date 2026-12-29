# AGENTS.md

Notes for coding agents and contributors working on Yoink. What Yoink is and how to use it is in
[README.md](README.md). This file covers the code base, the build, the tests, packaging, the
behavior a change must keep, and the rules a change has to follow.

## Overview

Yoink is two programs:

- **`yoinkd.exe`**, the recorder (`crates/yoink-daemon`). A small native program with a tray icon.
  It captures a display, encodes on the GPU, keeps the encoded video and audio in RAM, and writes
  an MP4 on a hotkey. It has no web runtime, and recording and saving never use FFmpeg.
- **`yoink.exe`**, the window (`apps/ui`). Tauri 2 with Svelte 5 and TypeScript: the clip library,
  the editor, export and settings. It exists only while it is open, and it runs `ffmpeg.exe` as a
  separate process for thumbnails, preview audio, waveforms and export.

The two talk through a local named pipe that only the current user account can open and that
refuses connections from other computers. The recorder never makes a network connection. The
window makes one kind: it asks the project's GitHub releases whether a newer version exists and
downloads it when the user says so (see [Updates](#updates)).

## Project layout

| Path | Contents |
|---|---|
| `crates/yoink-media` | Time base, shared packet types, H.264 bitstream utilities, the replay ring buffer |
| `crates/yoink-mp4` | The MP4 writer (index first), a minimal reader, and cutting a part out of a clip without encoding |
| `crates/yoink-proto` | Settings schema, IPC messages, status types, hotkey parsing, paths, clip metadata |
| `crates/yoink-win` | Windows glue: clock, timer, COM and Media Foundation guards, D3D11 device, process table, performance helpers |
| `crates/yoink-capture` | Windows Graphics Capture source, HDR tone-mapping, conversion to NV12 |
| `crates/yoink-encode` | Hardware H.264 encoder through Media Foundation, AAC encoder |
| `crates/yoink-audio` | Process-loopback, output-device (endpoint-loopback) and microphone capture, routing to the three tracks, mixing |
| `crates/yoink-export` | Runs FFmpeg: detection, export planning and running, thumbnails, waveforms |
| `crates/yoink-game` | Foreground window probe, game classifier, current-game tracker |
| `crates/yoink-shell` | Tray icon and menu, save notification and sound, keyboard-hook hotkey |
| `crates/yoink-daemon` | `yoinkd.exe`: the recorder, IPC server, self-tests and bench |
| `apps/ui` | `yoink.exe`: Svelte 5 and TypeScript in `src/` (design tokens in `src/styles/`), the Rust side in `src-tauri/` (the updater in `src-tauri/src/update/`) |
| `apps/ui/src-tauri/installer`, `tauri.installer.conf.json` | The installer's hooks and the bundle settings used only for the installer build |
| `scripts` | The gate, the license-header check, packaging, the license bundle, the FFmpeg fetch, the changelog and release script, the smoke test of the real window, the generator of the save sounds |
| `CHANGELOG.md` | What changed in each version, for users. It is the source of the release notes, of the notes an update shows and of What's new in the window |

### Design documents

The design documents (architecture, decisions, UI specification, manual tests) are not part of
this repository. Comments in the code cite them by section or number, for example
`architecture 7.5`, `ui-spec 6.2`, `D-52` or `M-104`. If your checkout has a `docs/` folder, those
are the documents: read them, keep them current with your change, and never commit them. The
folder is ignored by git.

## Prerequisites

- Windows 11, x64.
- Rust, stable channel, through `rustup`. `rust-toolchain.toml` selects the stable channel with
  the `x86_64-pc-windows-msvc` target and the `clippy` and `rustfmt` components. The workspace
  uses edition 2024. (Developed with Rust 1.100.)
- The MSVC build tools and Windows SDK that the target needs (Visual Studio Build Tools with the
  C++ workload).
- Node.js with npm (developed with Node 26). The UI uses npm and a committed `package-lock.json`.
- Git, and PowerShell 5.1 or later for the scripts.
- FFmpeg on `PATH` for the tests that use it (they are hardware tests, see below).

Versions of the main libraries are fixed in `Cargo.toml` (for example `windows` 0.101, `tauri`
2.13) and `apps/ui/package.json` (for example `svelte` 5.63, `vite` 8.4, `@tauri-apps/cli` 2.13).

Every build links the C runtime statically (`.cargo/config.toml`). Do not set the `RUSTFLAGS`
environment variable: it replaces those flags instead of adding to them, and `package.ps1`
refuses to run while it is set.

## Build

The recorder, from the repository root:

```powershell
cargo build --release -p yoink-daemon
```

The result is `target\release\yoinkd.exe`.

The window, from `apps\ui`:

```powershell
npm ci
npm run tauri build -- --no-bundle
```

The result is `target\release\yoink.exe`. It must be built this way: a plain `cargo build` of the
`yoink-ui` crate produces a development binary that loads the page from the Vite development
server (`npm run dev`, on `127.0.0.1:1420`) and shows an empty window without it. If the typeface
package `allo-font` is missing, the build and `npm run dev` stop with a message saying so; `npm
ci` fixes it.

### Development builds and profiles

Debug builds use the profile `dev`: their settings, logs and clips live in `%APPDATA%\Yoink-dev`,
`%LOCALAPPDATA%\Yoink-dev` and `%USERPROFILE%\Videos\Yoink-dev`, apart from an installed copy.
`YOINK_PROFILE` selects another profile and `YOINK_DATA_DIR` moves all data folders (the tests use
it). Start with Windows only ever touches the Run key for the `default` profile without
`YOINK_DATA_DIR`.

## The gate

This must pass before a change is merged:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

It runs, in order and stopping at the first failure:

1. the license-header check (`scripts\check-headers.ps1`);
2. the changelog check (`node scripts/changelog.mjs check`): the form of `CHANGELOG.md`, that its
   newest version is the version in `Cargo.toml` and `apps/ui/package.json`, and the script's own
   tests;
3. `cargo fmt --all --check`;
4. `npm ci` in `apps\ui`, if `node_modules` is missing or older than `package-lock.json`;
5. `npm run check` (svelte-check, the TypeScript check and the UI's unit tests);
6. `npm run build`;
7. `cargo clippy --workspace --all-targets -- -D warnings`;
8. `cargo test --workspace`.

## Hardware tests

Tests that need the GPU, audio devices, a desktop session or FFmpeg are marked
`#[ignore = "hardware"]`. Run them with the gate:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1 -Hardware
```

or on their own with `cargo test --workspace -- --ignored`. Changes that touch capture, encoding,
audio or the recorder should run them on a real machine.

They use the desktop of the machine they run on:

- They run recorders under a test profile with a temporary data folder, and each shows a tray
  icon while it runs.
- They put a small topmost window in a corner of the primary display, show a save notification,
  send two F24 key presses, play short tones and clicks through the audio devices (and each
  save sound once, on the default output), and some show color patches on the screen.
- Do not run them while someone plays a game on the machine.
- They need a quiet machine: the tests that assert zero dropped frames, the bench figures and the
  frame rate of saved clips fail when other work keeps every core busy.
- A dialog that dims the desktop (such as a Windows Security prompt) makes the color tests fail.

### Output-recording tests and other sound

The tests of output recording (`hw_endpoint_*` in the audio crate, and
`device_mode::hw_device_mode_tracks` in the recorder's suite) play a quiet test tone (-30 dBFS,
up to 2 seconds) on the default output. `hw_endpoint_isolation` plays one on a second output
instead, when there is one. The recorder's test records the default output for a few seconds into
a clip in its temporary data folder, which is deleted at the end. Only levels are printed, and no
system setting is changed.

Recording an output records everything played on it, so these tests do not assume silence:

- They measure the other sound on the output (around the tone's frequency while the tone plays,
  and at its frequency before and after it) and widen the level tolerance by exactly the largest
  error sound of that level can cause.
- The other output passes isolation if it reads the required number of dB below the tone, or no
  more than 3 dB above its own sound.
- A check that cannot mean anything under the sound that is playing is tried up to three times,
  then prints a line starting with `SKIPPED` that names the check and the level, and does not
  fail.
- A wrong level, a missing tone or a real leak still fail.
- `hw_endpoint_default_level_other_sound` plays its own quiet sound with the tone (well below it,
  2 seconds) to exercise this path.

For the full strength of these tests, nothing else should be playing while they run: then no
check is skipped because of other sound.

## Smoke test of the real window

```powershell
node scripts/smoke-window.mjs --dir <folder that holds yoink.exe and yoinkd.exe>
```

This runs the real window against the real recorder and drives its page through the WebView2
debugging port. It needs Node 22 or later.

- It uses the test profile `smoke` and a new data folder in the temporary directory, which is
  deleted at the end (`--keep` keeps it). `--port` chooses the debugging port (default 9339).
- It runs twice: once with the recorder already running before the window starts (the frameless
  window and its top bar, the window controls, status, typeface, settings, an update, a clip
  through the library, the editor and an export, that clip and a copy exported together
  from the library's selection bar, and a trim saved as a new clip and in place), and once with the window starting the recorder itself and
  closed with its own Close button.
- The update is made up: a server on `127.0.0.1` stands in for GitHub and offers version 99.0.0,
  signed with a key made for that run. The first run checks that the daily check finds it, that
  its notes are shown as text, that the download passes the signature check, and that a changed
  installer and one signed for another version are refused. The second run has no test hook and
  checks that the window then never asks. No installer is ever run, nothing reaches the network,
  and no real signing key is involved.
- The clip is made up by FFmpeg (next to the programs or on `PATH`; without it, the clip steps
  are skipped), so nothing of the screen is written.
- It shows a window for about a minute, takes no screenshot, sends no input to the system, plays
  no save sound, never touches an installed copy, and refuses to start while a program from that
  folder is running.
- It ends with `SMOKE PASSED` (exit code 0) or `SMOKE FAILED` (1), and fails when the window
  exits, on a page error, or on a panic or error line in either log.

The window opens the debugging port only when the environment variable `YOINK_TEST_WEBVIEW_PORT`
is set **and** the profile is not the default one, so an installed copy never opens it. Keep it
that way.

The same rule holds for the update test hook: `YOINK_TEST_UPDATE_URL` (an `http` address on this
computer to check instead of GitHub) and `YOINK_TEST_UPDATE_PUBKEY` (the key to verify with) are
honored only when the profile is not the default one, and with the hook on the window never runs
an installer. An installed copy can therefore not be pointed at another server or another key
through its environment. Keep it that way.

## Packaging

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
```

This checks the license headers, builds both programs in release mode (`cargo build --release
--locked -p yoink-daemon` and `npm run tauri -- build --no-bundle --ci -- --locked`, with `npm ci`
first when `node_modules` is missing or older than `package-lock.json`), generates
`THIRD_PARTY_LICENSES.txt` with `scripts\licenses.mjs`, checks that both executables are x64 and
import no C runtime DLL, stages `dist\Yoink-<version>-win-x64\` and zips it. It never downloads
anything, never starts `yoink.exe`, never runs the installer, and warns when the working tree has
uncommitted changes.

| Option | Effect |
|---|---|
| `-OutDir <dir>` | Output folder (default `dist`, relative to the repository root) |
| `-SkipBuild` | Use the binaries already in the cargo target folder |
| `-Ffmpeg <path>` | Include this `ffmpeg.exe`, with `FFMPEG-LICENSE.txt`, in the folder and the installer |
| `-Installer` | Also build the per-user installer, `dist\Yoink-<version>-win-x64-setup.exe`, from the same binaries and license bundle as the portable folder |
| `-UpdateKey <path>` | With `-Installer`: sign the installer for in-app updates with this private key, and write `dist\latest.json` and `dist\RELEASE-NOTES.md` (see [Changelog and releases](#changelog-and-releases)) |
| `-NoZip` | Stage the folder only |
| `-SmokeTest` | Run the staged `yoinkd.exe selftest clip` under a test profile and a temporary data folder |
| `-VerifyOnly <exe>` | Only check that an executable is x64 and imports no C runtime DLL; builds nothing |

The script writes `dist\SHA256SUMS.txt` with the SHA-256 of the zip and, with `-Installer`, of
the installer. It stops when `CHANGELOG.md` is out of order or has no section for the version
being packaged.

The portable folder contains:

| File | What it is |
|---|---|
| `yoinkd.exe` | The recorder |
| `yoink.exe` | The window |
| `README.md` | The user-facing README |
| `LICENSE`, `NOTICE` | Yoink's license (MPL-2.0) and copyright notice |
| `THIRD_PARTY_NOTICES`, `THIRD_PARTY_LICENSES.txt` | Third-party components and their license texts |
| `BUILD-INFO.txt` | The commit, tool versions, and whether FFmpeg and all license texts are included |
| `ffmpeg.exe`, `FFMPEG-LICENSE.txt` | Only in packages built with `-Ffmpeg` |

The install folder holds the same files except `BUILD-INFO.txt`, plus `uninstall.exe`.

### License bundle

`THIRD_PARTY_LICENSES.txt` lists every crate and npm package that goes into the two programs, with
license texts. The build fails if one has a license outside the allow-list of permissive
licenses, or if `THIRD_PARTY_NOTICES` does not list a direct dependency with its current version.

The WebView2 SDK loader inside `yoink.exe` comes from no package that carries its license text, so
the text is kept in the repository at `scripts/license-texts/webview2-sdk.txt` (`LICENSE.txt` of
the `Microsoft.Web.WebView2` NuGet package, version 1.0.3800.47, the SDK that `webview2-com-sys`
0.39.1 contains). When that crate moves to another SDK, compare the file with the new package's
`LICENSE.txt`. Without the file, the bundle says where the text is published and the package's
`BUILD-INFO.txt` reads "Licenses: incomplete".

The Apache License 2.0 text, for the packages that declare it without shipping a license file, is
`scripts/license-texts/apache-2.0.txt`.

### Installer

The installer is made by the Tauri bundler with NSIS, using the overlay
`apps\ui\src-tauri\tauri.installer.conf.json` and the hooks in `apps\ui\src-tauri\installer\`. The
bundler keeps NSIS in its own cache (`%LOCALAPPDATA%\tauri`) and fetches it the first time on a
machine that has never built a Tauri installer; the script itself downloads nothing. The
installer is not code-signed.

### Including FFmpeg

FFmpeg is GPL in the builds that have the x264 encoder. Yoink never links it or contains its
code. A package includes it only when it is built with `-Ffmpeg`, and the packages made for a
release are built that way:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
```

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe
```

A release adds `-UpdateKey` to the second command, so that installed copies can update to it
(see [Changelog and releases](#changelog-and-releases)).

`scripts\fetch-ffmpeg.ps1` gets the latest release of the gyan.dev "essentials" build. No
version is pinned anywhere: run it before building a release, so that the package holds the
latest FFmpeg. It downloads only when it has to: when `vendor\ffmpeg\` already holds the latest
release, it says so and downloads nothing. The build never runs it, and it never runs anything
it downloads.

- `vendor\ffmpeg\` holds the latest release when its record names the version and the archive
  hash that gyan.dev publishes now, and `ffmpeg.exe` still has the hash in the record. `-Force`
  downloads and extracts anyway.
- It asks gyan.dev for the version of the latest release and for the SHA-256 that the author
  publishes for its archive, and downloads the archive from the GitHub releases of
  `GyanD/codexffmpeg` (or from gyan.dev when that fails).
- On a hash mismatch it deletes the archive, extracts nothing and exits with code 1.
- It also stops when the archive's own license files do not hold the GPL, version 3, because
  that is the license it records.
- On success it extracts only `ffmpeg.exe` and the archive's top-level license and readme files
  into `vendor\ffmpeg\` (ignored by git), with a record of what it fetched
  (`ffmpeg.provenance.json`: version, addresses, hashes and license).
- `-LocalArchive <zip>` uses an archive already on disk instead of downloading; `-Sha256 <hash>`
  gives the expected hash instead of asking gyan.dev.

When the included `ffmpeg.exe` matches that record, the package's `FFMPEG-LICENSE.txt` names its
version, license, download address and source code address, and where the source code of each
library built into it is. `BUILD-INFO.txt` names the version. Otherwise both say the origin is not
recorded.

## Updates

The window updates an installed copy in place. The request, the signature check and starting the
installer are Tauri's updater plugin (`tauri-plugin-updater`); Yoink's own part is
`apps/ui/src-tauri/src/update/` and the page's update card. For someone who knows the Mac: this
is what Sparkle does there, `latest.json` is the appcast, and the update key is Sparkle's EdDSA
key.

- **The feed.** Copies ask
  `https://github.com/abdeen-labs/yoink/releases/latest/download/latest.json`: the file of that
  name on the GitHub release marked as the latest. It names the version, its notes, and the
  address and signature of the installer. The address is compiled into every copy
  (`plugins.updater.endpoints` in `tauri.conf.json`), so copies in the field keep asking there
  whatever a later version does.
- **The key.** The installer is signed with a minisign (Ed25519) key. The public half is in
  `tauri.conf.json` (`plugins.updater.pubkey`) and so in every `yoink.exe`. The private half is
  a file outside the repository: it is never committed, printed or copied into the repository,
  and `package.ps1` refuses a key file inside it. Whoever holds it can sign an update that every
  installed copy accepts. If it is lost, no installed copy can be updated in place again: users
  would have to install a build with a new public key by hand. It is not Windows code signing,
  and SmartScreen does not know it.
- **What is trusted.** `latest.json` is not signed, only the installer is, so the window takes
  nothing from it on faith. The version must be newer than the running one. The signature must
  be made for exactly that version (`requireSignedVersion`), so an old signed installer cannot
  be offered under a new number. The notes are cut to 16 KiB and shown as text: the page never
  makes HTML from them. No address from it is ever opened in a browser.
- **Who checks.** A release build in the `default` profile with its data in the usual place.
  With `uninstall.exe` next to `yoink.exe` it is an installed copy and updates in place. Without
  it, it is a portable copy, which is told about the version and offered the releases page.
  Debug builds, other profiles and runs with `YOINK_DATA_DIR` never check.
- **The page** reaches updates only through Yoink's own commands (`update_status`,
  `update_check`, `update_install`, `update_open_download_page`) and the `update://status`
  event. The plugin's own commands are not granted in `capabilities/default.json`. Keep it that
  way.
- **State.** `update.json` in the local data folder holds when the last check succeeded and the
  version it found. The plugin leaves each installer it ran in the temporary folder; the window
  removes those of earlier updates when it starts.

## Changelog and releases

[CHANGELOG.md](CHANGELOG.md) is written for the people who use Yoink, in the form of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). A version's section is used three
times: as the text of its GitHub release, as the notes the update card shows before installing
it, and as **What's new** in Settings, About (the page gets the whole file at build time).

**Adding an entry.** A change that a user can notice adds a line under `## [Unreleased]`, in
`### Added`, `### Changed`, `### Fixed` or `### Removed`. Say what changed for the person using
Yoink, in the words the window uses, and not how the code changed. The rules for text the user
sees apply: plain words, so "recording" and never "buffering". The window shows `**bold**`,
`` `code` ``, list items and `###` headings; a link becomes its text, so do not rely on one.

**Making a release.**

1. Start it:

   ```powershell
   node scripts/changelog.mjs release <version>
   ```

   This moves what is under Unreleased into a section for the version, dated today, and writes
   the version into `Cargo.toml`, `Cargo.lock`, `apps/ui/package.json` and
   `apps/ui/package-lock.json`. It changes files only: it commits, tags and publishes nothing.
2. Read the new section, run the gate, and commit.
3. Fetch the latest FFmpeg and build the packages with the update key:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
   ```

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe -UpdateKey <path of the private key>
   ```

   With `-UpdateKey` the script signs the installer for that version, checks the signature
   against the public key in `tauri.conf.json`, and writes `dist\latest.json` and
   `dist\RELEASE-NOTES.md`. Without it, it warns that the installer must not be published.
4. Run the smoke test on `dist\Yoink-<version>-win-x64`.
5. Tag the commit `v<version>`, push, and publish a GitHub release for that tag with
   `RELEASE-NOTES.md` as its text and these files from `dist\`: the zip, the installer,
   `latest.json` and `SHA256SUMS.txt`. Publish it as the latest release, not as a draft or a
   pre-release: installed copies are offered the update from that moment.

The names are part of the flow. `latest.json` points at
`releases/download/v<version>/Yoink-<version>-win-x64-setup.exe`, so the tag is `v<version>` and
the installer keeps its name. A published installer is never replaced by another file: its
signature is in `latest.json`, and a different file would be refused by every copy.

`node scripts/changelog.mjs notes <version>` prints one version's section, and `notes
unreleased` what is waiting.

## Recorder commands

Run these from the folder that holds `yoinkd.exe`, with the recorder quit first (only one
recorder runs at a time).

| Command | Does |
|---|---|
| `.\yoinkd.exe --console` | Runs the recorder as usual (with its tray icon) and also prints its log and the overhead once per second |
| `.\yoinkd.exe bench --seconds 20 --animate` | Runs the recording pipeline for 20 seconds after a 3 s warm-up and prints averages, 95th percentiles and maxima. `--fps`, `--height` (720, 1080, 1440, 2160 or native) and `--bitrate-kbps` override the settings for the run |
| `.\yoinkd.exe selftest sync` | Measures audio/video sync: flashes a small window in a corner of the primary display eight times with a click through the default output, records it, and checks the saved clip. Needs FFmpeg next to `yoinkd.exe`, on `PATH`, or named by `YOINK_FFMPEG` (it does not read the setting). Passes when the median offset is under 25 ms. Exit code 0 is a pass, 1 a fail, 3 skipped (no FFmpeg) |
| `.\yoinkd.exe selftest clip` | Records and saves a 5 s clip of the primary display, checks its structure and deletes it |
| `.\yoinkd.exe quit [--wait N]` | Asks a running recorder to shut down and waits up to N seconds (default 10). Exit code 0 means it has gone or none was running, 1 that it is still running, 2 bad arguments |

The recorder only measures CPU and GPU load while Settings, Performance or the recorder status in
the window is on screen.

## Save sounds

The three save sounds are WAV files in `crates\yoink-shell\sounds` (48 kHz, stereo, 16-bit) that
are built into `yoinkd.exe`. They are synthesized from nothing by `scripts\save-sounds.mjs`, so
there is no third-party sound to license.

```powershell
node scripts/save-sounds.mjs --check
```

renders the sounds and compares them with the files; without `--check` it writes the files. It is
not part of the gate: the files were made with Node 26, and another version may differ in a last
bit. Unit tests in `crates\yoink-shell\src\sound.rs` hold each file's format, length, level,
silent start and end, and its notes.

Do not change a sound by its numbers alone. Render a few candidates, have a person pick one by
ear, and only then replace the file.

## Reference measurements

Measured on one machine with an NVIDIA H.264 encoder, at 20 Mbps VBR with a 30 s replay, as
averages over 20 s runs of `yoinkd bench`. The machine was doing other work at the time, so read
the CPU figures as upper bounds. "Animated" means a small moving window, so every frame is new.

| | 1080p60, static desktop | 1080p60, animated | 1440p120, animated | 2160p60, animated |
|---|---|---|---|---|
| CPU, % of one core | 1.3 | 3.1 | 3.8 | 4.5 |
| Working set, MiB (buffer nearly empty) | 119 | 122 | 132 | 145 |
| Private bytes, MiB | 156 | 161 | 185 | 256 |
| GPU video-encode engine, % | 16.3 | 11.9 | 41.6 | 46.5 |
| GPU 3D engine, % | 0.07 | 0.64 | 0.85 | 1.72 |
| Encoded fps | 60.0 | 60.0 | 119.9 | 60.0 |
| Frames dropped | 0 | 0 | 2 | 0 |

Other figures from the same machine:

- The buffer comes on top of the working set: a real game at the default 20 Mbps fills about
  75 MB for 30 s, with a hard limit of 142 MB. Native 4K60 at 50 Mbps needs about 190 MB for 30 s.
- A save took 165 to 185 ms.
- Sound landed 0 to 15 ms after the picture. No correction is applied.
- With the app sources, a program is at least 94 dB down in a track it does not belong to.
- A program that starts playing sound is added within 2 seconds of its first sound (1.2 s
  measured).
- Every output device accepted the recorder's 48 kHz stereo format. A test tone played at
  -30 dBFS on an output was recorded at -30.00 dBFS, a tone on a second virtual output was absent
  (digital silence) from the track recording the first, and one output feed costs 0.13 % of one
  core.

The effect on a game's frame rate has not been measured.

## Behavior to keep

The README describes Yoink to users in short. These are the details behind it that a change must
not break without saying so.

**Recording**

- A clip is at least the replay length and up to one second longer.
- **Only what's new** (`replay.only_new`, off by default): a clip starts where the last one ended,
  and still never goes back further than the replay length. A clip starts at a full picture, so it
  can repeat up to a second of the one before. A save that failed does not count, a restart of the
  recording (a change of the video settings, "Only in games") starts over, and turning the switch
  on counts the clip saved before that.
- Yoink never scales a picture up. Clips are always SDR H.264; on an HDR desktop the brightest
  part of SDR content is slightly compressed to leave room for HDR highlights.
- A track that is turned off is written as silence, so every clip has the same three tracks.
- While the PC is locked the recorder pauses buffering; after sleep it starts with an empty
  buffer. A pause from the tray is not remembered when the recorder restarts.
- With Display set to Auto, the recording follows the game between displays driven by the GPU it
  started on, and not to a display on another adapter.
- The fullscreen guard: about four times a second the recorder asks Windows whether another
  program owns the recorded display exclusively (`D3DKMTCheckVidPnExclusiveOwnership`), which a
  game in true exclusive fullscreen does and a fullscreen game with fullscreen optimizations does
  not. Owned for about a second without a break: the recorder lets go of the capture and records
  sound only, so Windows draws the game's mouse pointer again; sound, the replay and saving go
  on, and the last picture repeats. Free again for about a second without a break: it takes the
  capture back. Shorter flickers change nothing; a move to another display starts over. An
  answer it cannot read counts as free.
- While it holds, the status carries the warning `picture_hidden` (the state stays recording),
  the top bar reads **Sound only** and the tray tooltip says so; the tray icon does not change,
  and nothing pops up, takes focus or plays a sound. A clip whose time includes such a moment
  has `video.picture_frozen` in its metadata and shows **Frozen picture**. Each step is one
  `fullscreen guard:` line in `yoinkd.log`. The test hook `YOINK_TEST_HIDE_PICTURE_S` (honored
  only when the profile is not the default one) makes the guard see the display as owned for
  that many seconds after each pipeline start.

**Hotkey and feedback**

- Standard mode registers the hotkey with Windows and reports "In use by another app" when
  another program holds it. The setting is kept.
- Compatibility mode watches with a low-level keyboard hook. It never takes keys away, and
  presses less than 0.8 s apart count as one.
- The clips folder hotkey (`replay.folder_hotkey`) is off until the user sets one. It opens the same
  folder as **Open clips folder** in the tray menu, and is registered with Windows in both modes: only
  a registered hotkey lets the folder's window come to the front. It cannot be the combination that
  saves a clip. When another program holds it, only its row in Settings says so.
- The save notification sits at the bottom right of the recorded display, is kept out of clips,
  never takes focus, and is not shown over a game in exclusive fullscreen.
- The save sound is off by default. There are three, Glint (the default choice), Bloop and
  Marimba, each about a second long and equally loud. Turning the sound off keeps the choice.
- Choosing a sound in Settings, or pressing the play button beside them, plays it once. The
  recorder plays it, with the same call as after a save, so what is heard there is what a save
  sounds like.

**Game detection**

- A game is a window that covers its whole display, a program in a known game-library folder
  (Steam, Epic Games, Riot Games, GOG Galaxy, Xbox, Ubisoft, Battle.net, EA), or a program on
  **Always a game**. The user's lists win over the built-in list of non-games, and "Never" beats
  "Always".
- A window must be in front for about a second before it becomes the current game.
- A game stays current while the user alt-tabs, and for 15 seconds after it closes: a clip saved
  then is still named after it, and "Only in games" keeps buffering. After that, clips are named
  `Desktop` and "Only in games" stops and drops the buffer.
- Game window titles are never written to the log.

**Audio**

- The app sources use process loopback and never record "everything except" a program: with an
  audio router that would record the router's mix, voices included.
- The Game track's app source is **All apps except Comms**: every program except the Comms apps,
  the Never record list (empty by default) and the audio routers.
- Programs that started each other are kept together: a game started from Discord counts as the
  game and goes on Game, not Comms.
- Audio routers (Elgato Wave Link, SteelSeries Sonar and SteelSeries GG, Voicemeeter, AudioRelay)
  are never recorded by the app sources, whatever the Never record list says. The rule is built
  in, so the list never shows them: their names are dropped from it when settings are read.
- A track set to **An output** records everything on that device. **Default** follows a change of
  the Windows default output within about 2 seconds. An unplugged or disabled output shows
  "Output not connected", gives a silent track and is picked up again within a few seconds.
- While a track records an output its app lists are hidden, never cleared. Settings warns when
  Game and Comms record the same output.

**Library, editor and export**

- A click on a clip opens it in the editor and never selects it. Selecting is always deliberate: a
  check, a box dragged over clips, Ctrl+click or Shift+click, or the keys. Ctrl+click and
  Shift+click add or take out exactly the clip that was clicked, never the ones in between.
- Share makes copies at the size in Settings (`export.share_preset`, 20 MB by default) with each
  clip's saved edit and one mixed track, writes them to `cache\shared` in the local data folder,
  never to the exports folder, and always puts them on the clipboard. A size picked in the bar
  afterwards is for that share only.
- Shared copies are removed when they are older than a day, at the next share or when the window
  next tidies its cache. They must outlive the paste, because the clipboard holds only their
  paths.
- Delete only ever moves clips to the Recycle Bin. If Windows would delete a file permanently,
  Yoink refuses.
- The clip file is never changed by editing. Edits are saved automatically and restored when the
  clip is opened again. The one thing that changes a clip file is **Save** in the card that
  `Save…` or Ctrl+S opens.
- That card always comes first, says that **Save** is permanent, and offers **Save as new clip**
  beside it. Both copy the picture and the sound and never encode, need no FFmpeg, and start at the
  last full picture before the trim, up to a second early; the card says so when it matters.
- **Save** writes the trimmed clip to a `.part` file beside the clip, reads it back, and only then
  puts it in the clip's place in one step. If anything fails before that, the clip is untouched. The
  clip keeps its name, time, game and volumes. A new clip gets an id of its own, and the clip it
  came from keeps its trim.
- Only clips of the library with Yoink's metadata can be saved like this, and not while an export or
  a share runs.
- Clips and exports never overwrite a file: an existing name gets ` (2)`, ` (3)`.
- Export sizes are decimal megabytes and aim about 3 % under the target. Every size except Full
  quality mixes the audio into one track, lowers the frame rate and resolution only when the size
  needs it, and encodes again, at most twice, when the result is over the target.
- Size-targeted exports use libx264 (two-pass) when the FFmpeg has it; otherwise a hardware
  encoder through FFmpeg (NVIDIA, AMD, Intel or Media Foundation, in that order).
- In the editor Space plays and pauses wherever the focus is, except in a text field and in a card over
  the window. A control used with the mouse gives the focus back, so the next key is the editor's.
- What is heard in the preview is what is exported.

**FFmpeg lookup order**

1. The path in Settings, General, FFmpeg, if that file exists.
2. `ffmpeg.exe` next to `yoink.exe`.
3. `ffmpeg.exe` in a folder on the `PATH` that Yoink was started with.
4. `ffmpeg.exe` in a folder on the `PATH` as Windows holds it now, so an FFmpeg installed while
   Yoink is running is found too.

**The window**

- There is no Windows title bar. The top bar drags the window, a double-click there maximizes or
  restores it, and the three round buttons are Minimize, Maximize or Restore, and Close.
- Windows still draws the shadow and the rounded corners, the edges resize the window, and Win+Z,
  the Win+arrow keys and dragging to a screen edge work. The Windows 11 snap-layout popup does not
  appear.
- The window does not act like a browser: no browser menu on a right-click outside text, no browser
  shortcuts (reload, print), no scrolling with Space, and a focus ring only while the keyboard moves
  the focus (`apps/ui/src/lib/desktop-input.ts`).
- Closing the window ends the window program completely and leaves the recorder running.
- Without the recorder, Settings cannot be changed; the library, editor and export still work.

**Updates**

- Only the window checks, at most once a day: about 5 seconds after it opens, and a window that
  stays open looks at the clock again every hour. It does so only while **Check for updates** is
  on. **Check now** works with the switch off.
- The request carries nothing about the user or the machine, not even the running version.
- An update is installed only on the user's click, only when its signature verifies against the
  key in the program and names the announced version, and only when that version is newer.
- An install is refused while an export runs.
- A portable copy is never changed: it is told about the version, and its button opens the
  releases page.
- A failed check keeps what was known and is said in one sentence in the update card and in
  Settings, About. It never puts anything in the top bar.
- After an update the window says once that Yoink was updated and offers What's new.

**Installing, updating and removing**

- The installer installs for the current user only, needs no administrator rights, shows no UAC
  prompt, makes no network connection and does not install WebView2. It suggests
  `%LOCALAPPDATA%\Yoink` and starts no recorder itself.
- On an update, a recorder running from the install folder is asked to quit (it finishes a save
  in progress first) and is started again afterward; one that was not running stays stopped. If
  it does not quit within about 10 seconds the installer ends it, and if even that fails the
  installer stops with a message.
- An update started from the window runs that same installer in passive mode (a progress window
  and no questions), with the same handling of the recorder, and the installer opens the window
  again when it is done.
- A portable copy running from another folder is never stopped, restarted or changed by the
  installer or the uninstaller.
- The uninstaller removes the program files, the shortcuts and the `Yoink` Run value (it leaves
  that value alone when it points at a portable copy). The application data is removed only on
  request, and then only the files Yoink itself writes. Clips and exports are never removed.
- The recorder adds itself to `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`
  the first time it starts and updates that entry every time it starts.

**Files**

- Settings and saved edits are in `%APPDATA%\Yoink\` (`settings.json`, `edits\`). Logs, the cache,
  the updater's state (`update.json`) and the window's WebView2 data are in
  `%LOCALAPPDATA%\Yoink\`.
- The cache removes files that belong to clips that no longer exist after a day, and stays under
  1 GiB by dropping the least recently used files. Shared copies are kept for a day and do not
  count toward that limit. Saved edits are not cache and are never
  removed automatically.
- Each log is limited to 1 MiB, and one older copy (`.old`) is kept.

## What a person has not yet verified

Much of the program is covered by automated tests, including tests that run the real recorder
against the real GPU and audio devices and a smoke test that drives the real window. These cases
have not yet been through hands-on testing:

- launchers and anti-cheat restarts;
- a live voice call, and a call through an audio router;
- exclusive fullscreen, elevated games and Compatibility hotkey mode in a game;
- the fullscreen guard with a real game that takes the display for itself (it has only been run
  against test programs that do), whether the game then keeps its mouse pointer, and the fix
  steps;
- AMD and Intel hardware encoders;
- HDR displays, two monitors, sleep and lock, unplugging devices, long sessions;
- following a change of the Windows default output;
- the effect on a game's frame rate;
- uploads of exports to Discord;
- dragging and resizing the window, and the look of its border, shadow and corners;
- uninstalling;
- **Only what's new** while playing, and saving a trim into a clip of a real game;
- updating an installed copy from inside the window (the installer in passive mode, the recorder
  and the window coming back afterward), and a portable copy being told about a new version;
- a Windows N edition without the Media Feature Pack.

Do not describe any of these as tested, in the README or anywhere else, until someone has done
it.

A person has done these by hand: saving clips with the hotkey in three games in borderless
fullscreen (Deadlock and Ready or Not among them), and installing on a second PC that never had
Yoink.

## Rules for a change

- `scripts\check.ps1` must pass.
- Every source file starts with the two license lines, in the comment syntax of the language:

  ```rust
  // SPDX-License-Identifier: MPL-2.0
  // Copyright 2026 Abdeen Industries
  ```

  Every `Cargo.toml` and `package.json` carries the license `MPL-2.0`. The gate checks both.
- A new third-party dependency needs a reason and an entry in
  [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). Only permissive licenses can be shipped.
- No code is copied from GPL projects, or from any of the clippers studied for the design: they
  informed the ideas only.
- Every `unsafe` block carries a `// SAFETY:` comment.
- American English everywhere: text in the window, code, comments, identifiers and documents.
  Names that belong to an API or a standard keep their spelling.
- Text the user sees describes what Yoink does in plain words, without technical terms: the
  recorder is "recording", never "buffering", and the memory it uses is the "replay memory".
  The rule is about how Yoink describes itself, so the name of another product's setting is
  written the way that product writes it. The code, the logs and these notes keep the technical
  terms.
- When a change alters what the README tells users, update the README in the same change.
- A change that a user can notice adds a line under `## [Unreleased]` in
  [CHANGELOG.md](CHANGELOG.md) in the same change (see
  [Changelog and releases](#changelog-and-releases)).

## Subagents

When you delegate work to subagents, choose the model by the kind of work:

- Implementation (writing or changing code, tests, scripts or documents): Opus agents.
- Research (reading and searching the code base, looking things up, gathering facts): Sonnet agents.
