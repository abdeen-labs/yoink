![Yoink banner: flying saucer mascot capturing video frames and three audio tracks](.github/banner.svg)

# Yoink

[**Download**](https://yoink.abdeen.dev/download) · [Website](https://yoink.abdeen.dev) · [Changelog](CHANGELOG.md)

Yoink is a lightweight instant-replay clipper for Windows 11. A native background recorder keeps the
last 30 seconds of your screen in RAM and saves an MP4 when you press a hotkey. Every clip records
three separate audio tracks—**Game**, **Comms** (Discord and other voice chat), and **Mic**—so you
can adjust or mute any track afterward. The desktop app handles your clip library, timeline editor,
and size-targeted exports.

No account, no telemetry. Yoink checks GitHub once a day for updates (which you can disable) and is
free software under the Mozilla Public License 2.0.

![Yoink clip library grouped by day with thumbnails, game names, timestamps, and file sizes](.github/screenshots/library.png)

> [!NOTE]
> Yoink is early-stage software. It has been developed and tested on a single PC with an NVIDIA GPU
> in a handful of games. AMD and Intel hardware encoders use the same Windows Media Foundation path
> but have not been tested yet. Please report bugs along with your
> [log files](#where-yoink-keeps-its-files).

## Features

- **Instant replay:** Keeps the last 5 to 600 seconds (30 seconds by default) of encoded video and
  audio in RAM.
- **Global hotkeys:** Press `Alt+S` (customizable) to save a clip. Includes a Compatibility mode for
  games that block standard hotkeys, plus an optional hotkey to open your clips folder.
- **Three audio tracks:** Captures Game, voice chat, and Mic on separate tracks—either per app or
  per output device—so you can rebalance or mute them later.
- **Automatic game detection:** Names clips after the active game and sorts them into per-game
  folders. Optionally records only while a game is running.
- **Low overhead:** The recorder is a native Windows executable using GPU hardware encoding up to
  native display resolution and 120 fps. The UI process only runs while the window is open.
- **Clip library:** Browse clips grouped by day with thumbnails, search, game filters, and hover
  scrubbing. Rename, copy to clipboard, send to the Recycle Bin, or multi-select clips for batch
  export, sharing, copying, and deletion.
- **One-click Share:** Compresses a clip (with your edits) to fit Discord and copies it straight to
  your clipboard. Shared copies stay out of your exports folder and expire after 24 hours.
- **Non-destructive editor:** Per-track waveforms, gain sliders, mute, and solo, plus frame-by-frame
  scrubbing, trimming, cropping, and undo/redo. Edits save alongside the clip without modifying the
  original file unless you choose to save a trim or crop directly.
- **Export to file size:** Export at Full quality, or target 10 MB, 20 MB, 50 MB, 100 MB, 1 GB, or a
  custom size. Yoink calculates the resolution, frame rate, and bitrate to hit the target and
  verifies the output size.
- **Minimal feedback:** System tray icon, a small "Yoinked!" overlay excluded from recordings, and
  three optional save sounds.
- **HDR tone-mapping:** Automatically tone-maps HDR displays to SDR so clips look right on standard
  monitors and players.

## Requirements

- **Windows 11** (build 22621 or later), 64-bit. Windows 10 is not supported.
- **GPU with a hardware H.264 encoder.** NVIDIA is tested; AMD and Intel are untested. Software
  encoding is not supported.
- **Windows 11 N editions** require the Media Feature Pack (**Windows Settings → System → Optional
  features**).
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11, used by the UI window only).
- **FFmpeg** for thumbnails, editor audio previews, waveforms, exports, and saving crops. Release
  downloads bundle it; recording and saving clips work without it. See [FFmpeg](#ffmpeg).

## Installation

Download either the installer or the portable zip from the
[GitHub releases page](https://github.com/abdeen-labs/yoink/releases). Both include FFmpeg. You can
also [build from source](#building-from-source).

- **Installer (`Yoink-<version>-win-x64-setup.exe`):** Per-user install with no administrator
  privileges required. Because the installer is not code-signed, Windows SmartScreen will show a
  warning on first run—click **More info**, then **Run anyway**. You can verify the download against
  `SHA256SUMS.txt`:

  ```powershell
  (Get-FileHash .\Yoink-<version>-win-x64-setup.exe -Algorithm SHA256).Hash
  ```

- **Portable zip (`Yoink-<version>-win-x64`):** Extract to any folder and run `yoink.exe`.

### Updating

The app checks GitHub once a day for newer versions. When an update is available, an **Update**
button appears in the top bar with release notes:

- **Installed builds:** Click **Update now** to download the installer, verify its signature against
  Yoink's update key, and install in place. Yoink closes, updates, and reopens with your settings,
  edits, and clips intact (restarting the recorder if it was running).
- **Portable builds:** Click **Open download page**, download the new zip, and replace the folder.

You can check manually or read release notes in **Settings → About**, and disable daily checks in
**Settings → General → Check for updates**. You can also update manually at any time by running a
newer installer over an existing install (required when upgrading from v0.1.0, which predates the
updater).

### Uninstalling

- **Installed builds:** Uninstall Yoink from **Windows Settings → Apps → Installed apps**. Check
  **Delete the application data** if you also want to remove settings, saved edits, cache, and logs.
- **Portable builds:** Disable **Start with Windows** in Settings, choose **Quit Yoink** from the
  tray menu, and delete the folder.

Uninstalling never deletes your clips or exports.

## Quick start

1. Open Yoink. The app launches the background recorder, which appears in the system tray as a
   yellow flying saucer with its beam lit while recording.
2. Press `Alt+S`. A "Yoinked!" popup confirms the save, and the clip is written to
   `%USERPROFILE%\Videos\Yoink\<Game>\` (or `Desktop`).
3. Hover over a clip in the library and click the Share icon to copy a Discord-ready version to your
   clipboard (`Ctrl+V` to paste), or click the clip to edit and export it.
4. Close the window when you are done. The recorder keeps running in the tray; right-click the tray
   icon and choose **Quit Yoink** to exit completely.

The recorder starts with Windows by default (toggle in **Settings → General → Start with Windows**).
Configure replay length and hotkeys in **Settings → Recording**, automatic game recording in
**Settings → Games**, and video quality presets (Small to Best) in **Settings → Video**. Use the
search box at the top of Settings (or press `Ctrl+F`) to jump to any option.

![Yoink Settings open to the Video section, showing quality presets, replay memory estimate, HDR toggle, and fine-tuning controls](.github/screenshots/settings.png)

## Usage

### Saving clips

Press your save hotkey, click **Save replay** in the tray menu, or click **Save replay** in the top
bar's recorder status popover. Clips are named after the active game and local timestamp:

```
Counter-Strike 2\Counter-Strike 2 2026-12-17 21-04-33.mp4
Desktop\Desktop 2026-12-17 21-10-02.mp4
```

Clips are standard MP4 files containing H.264 video and three stereo AAC audio tracks (`Game`,
`Comms`, and `Mic`). Most media players play only the first track (`Game`).

- **Only what's new:** By default, saving two clips back-to-back includes the overlapping footage.
  Enable **Settings → Recording → Only what's new** to start each clip where the previous one ended
  (for example, with a 1-minute replay length, saving again 10 seconds later saves only those 10
  seconds).
- **Exclusive fullscreen feedback:** The save popup is suppressed over exclusive-fullscreen games so
  Windows will not minimize them. Enable a save sound (**Glint**, **Bloop**, or **Marimba**) in
  **Settings → Recording → Save sound** for audio confirmation instead.
- **Exclusive fullscreen video capture:** Some exclusive-fullscreen games bypass Windows display
  capture. When this happens, Yoink automatically switches to **Audio only** so the game keeps its
  mouse cursor, and marks affected clips as **Frozen video**. See
  [Troubleshooting](#troubleshooting) for workarounds.

**Tray icon states:**
- **Yellow saucer with beam:** Recording.
- **Gray saucer (no beam):** Paused, starting, or waiting for a game.
- **Gray saucer with red dot:** Recorder error.

Left-click the tray icon to open the window; right-click to save a replay, pause/resume recording,
open the clips folder, or quit.

### Editing clips

Click any clip in the library to open the editor. Each audio track has its own waveform lane with a
gain slider, mute (`M`), and solo (`S`). Click the timeline to scrub and drag the handles on the
video strip to trim.

To crop the picture, press `C` or click the crop button beside Loop. Drag inside the frame to move it
and drag its edges or corners to resize it, or pick a shape: **16:9**, **9:16**, **1:1**, or **4:5**.
**Done** shows the clip as it will look; **Reset** brings the whole picture back.

![Yoink clip editor showing video preview, trimmed timeline, and waveforms for Game, Comms, and Mic tracks](.github/screenshots/editor.png)

| Shortcut | Action |
|---|---|
| `Space` or `K` | Play / pause |
| `←` / `→` | Previous / next frame |
| `J` / `L` | Seek 5 s backward / forward |
| `I` / `O` | Set trim in / out point at playhead |
| `X` | Clear trim |
| `C` | Crop; press again, or `Enter` or `Escape`, when done |
| Arrow keys while cropping | Move the frame (`Ctrl`: resize, `Shift`: larger steps) |
| `1` / `2` / `3`, then `M` / `S` | Focus Game / Comms / Mic lane, then mute / solo |
| `Ctrl+S` | Save trim and crop (new clip or overwrite original) |
| `Ctrl+E` | Toggle export panel |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / redo |
| `Escape` | Close export panel, or return to Clips |

### Saving a trim or crop

Trimming and cropping in the editor are non-destructive—they are saved separately and applied when
you share or export. To change the clip file itself, click **Save…** (or press `Ctrl+S`):

- **Save as new clip:** Writes the trimmed and cropped part as a new clip alongside the original.
- **Overwrite original clip:** Permanently replaces the original clip file with that part. Deleted
  footage does not go to the Recycle Bin and cannot be recovered.

Both options keep your audio volume edits and all three audio tracks.

A trim on its own is a lossless stream copy (no FFmpeg required). Because H.264 stream cuts must
start on a keyframe (roughly once per second), the saved clip may start up to a second before your
trim point; Yoink shows the exact duration before you confirm.

A crop encodes the video again at high quality, so it needs FFmpeg and takes a moment; the sound is
copied as it is. With a crop, the clip starts exactly at your trim point.

### Sharing clips

Click the Share button on a clip in the library (or in the editor) to create a compressed copy
(20 MB by default) with your trim, crop, and audio mix applied and copy it to the clipboard. Once it says
**Ready to paste**, press `Ctrl+V` in Discord or another chat app.

You can pick a different target size from the Share bar afterward to re-encode that clip, or change
the default size in **Settings → Clips and sharing → Share size**. Shared copies are stored in a
temporary cache (not your exports folder) and cleaned up automatically after 24 hours.

### Exporting for Discord

1. Open a clip, trim it, and adjust track volumes (mute Mic if you want to exclude your voice).
2. Click **Export…** (or press `Ctrl+E`) and choose a target size. Each tile previews the output
   format, such as `720p30`.
3. Click **Export**, then paste the file into Discord or click **Show in folder**.

As of August 2026, **20 MB** fits Discord's free upload limit and **50 MB** fits Nitro Basic
(limits vary by platform and plan). File sizes use decimal megabytes with a 3% safety margin.

![Yoink export panel open beside the editor with the 10 MB preset selected and output resolution, frame rate, and bitrate previewed](.github/screenshots/export.png)

All size-targeted presets mix audio down to a single stereo track for compatibility with Discord and
web players. **Full quality** copies the original video stream (a cropped clip is encoded at high
quality instead) and preserves all three separate audio tracks by default. Exports never overwrite
existing files.

### Multi-select and batch actions

Drag a selection box over clips, click the circle checkbox on a clip or day header, use
`Ctrl+click` / `Shift+click` to toggle individual clips, or press `Ctrl+A` to select all visible
clips. Press `Escape` to clear the selection.

The bottom action bar lets you **Export…**, **Share**, **Copy**, **Show in folder**, or **Delete**
all selected clips at once. Batch exports apply each clip's saved trim, crop, and audio mix, skip
clips that are too long for the chosen target size, and continue if an individual clip fails.

### Customizing hotkeys

Go to **Settings → Recording**, click **Hotkey**, and press a new key combination. If another app
already registered it, Yoink displays "In use by another app".

- **Standard mode (default):** Registers a system-wide hotkey, which prevents the key combination
  from reaching other apps while Yoink is running. Avoid `Alt+F9` and `Alt+F10` if you use NVIDIA's
  overlay.
- **Compatibility mode:** Uses a low-level keyboard hook for games that block registered hotkeys.
  The key press still passes through to the active app.

**Clips folder hotkey** opens your clips folder from anywhere. It is unassigned by default; press
`Backspace` while capturing to clear it. It always uses Standard registration.

## Audio tracks

Yoink uses Windows per-process audio capture to separate sound into three tracks. Configure each
track in **Settings → Audio**:

| Track | Sources |
|---|---|
| **Game** | **All apps except Comms** (default): captures all apps except Comms apps and your **Never record** list. **An output**: captures a specific output device. |
| **Comms** | **Chosen apps** (default): captures apps on the Comms list (Discord, TeamSpeak, and Mumble by default). **An output**: captures a specific output device. |
| **Mic** | Windows default microphone or a specific input device, with -20 to +20 dB gain. |

Disabled tracks are written as silence so every clip keeps a consistent three-track layout.

![Yoink Settings open to the Audio section showing Game, Comms, and Mic sources, app lists, and live level meters](.github/screenshots/settings-audio.png)

Notes on per-app capture:
- **Windows system sounds** do not belong to an app process and are not captured in app mode.
- **Windows Volume Mixer applies:** Muting an app in Windows mutes it in Yoink as well.
- **Newly launched apps** are picked up within about 2 seconds of playing audio.
- **Games launched from Discord** are routed to Game, not Comms.
- **Browser-based voice chat** cannot be separated from other audio in the same browser.

### Audio routers

Virtual audio routers (Elgato Wave Link, SteelSeries Sonar, Voicemeeter, AudioRelay) re-render
other apps' audio from their own process, so Yoink automatically excludes them in app mode. If you
use a router, switch Game and Comms to **An output** instead—for example, Wave Link's **System**
output for Game and **Voice Chat** for Comms.

Output mode records all audio sent to that device. Settings warns you if Game and Comms point to
the same output.

## FFmpeg

Yoink uses FFmpeg as an external process for thumbnails, editor audio previews, waveforms, exports,
and saving crops. Yoink does not link FFmpeg or contain FFmpeg code.

Official release downloads bundle `ffmpeg.exe` alongside `yoink.exe` (with its license in
`FFMPEG-LICENSE.txt`). If you build from source without bundling FFmpeg, you can provide it in any
of three ways:

- Install via winget: `winget install Gyan.FFmpeg`
- Download a Windows build from [ffmpeg.org](https://ffmpeg.org/download.html) and place `ffmpeg.exe`
  next to `yoink.exe`
- Point **Settings → General → FFmpeg → Locate…** to an existing `ffmpeg.exe`

Yoink checks the configured path first, then the directory next to `yoink.exe`, then `PATH`. A build
including `libx264` gives the best quality at small file-size targets.

## Where Yoink keeps its files

| Data | Location |
|---|---|
| Clips | `%USERPROFILE%\Videos\Yoink\` (configurable in Settings → Clips and sharing) |
| Exports | `Exports\` inside your clips folder (configurable) |
| Settings & saved edits | `%APPDATA%\Yoink\` |
| Logs | `%LOCALAPPDATA%\Yoink\logs\` (`yoinkd.log`, `yoink-ui.log`) |
| Cache (thumbnails, waveforms, audio previews, 24 h shared copies) | `%LOCALAPPDATA%\Yoink\cache\` |
| Program files (installer) | `%LOCALAPPDATA%\Yoink\` (default install folder) |

The cache manages its own size and can be deleted safely at any time. Use
**Settings → About → Open logs folder** to jump straight to the logs.

## Troubleshooting

**Hotkey does nothing in a game**
- Check the tray tooltip or Settings to see if another app already uses that key combination.
- Switch **Settings → Recording → Hotkey mode** to **Compatibility** if the game blocks standard
  hotkeys.
- If the game runs as administrator, Windows blocks standard apps from seeing its input. Quit Yoink
  from the tray, right-click `yoinkd.exe`, and select **Run as administrator**.
- Verify the recorder is not paused, starting, or waiting for a game.
- In exclusive fullscreen, the save notification is suppressed—check your clips folder to see if the
  clip saved.

**Cursor disappears or video freezes in a fullscreen game**

Some games in exclusive fullscreen bypass Windows display capture, preventing Yoink from capturing
video. Continuing to capture can also hide the game's cursor, so Yoink automatically switches to
**Audio only** and marks affected clips as **Frozen video** until the game exits exclusive
fullscreen. Try these workarounds in order (none works for every game):

1. Switch the game to **Borderless** or **Windowed Fullscreen** in its video settings, and enable
   **Borderless Fix** if the game has it.
2. **NVIDIA GPUs:** Open NVIDIA Control Panel → **Manage 3D settings** → **Program Settings**,
   select the game, set **Vulkan/OpenGL present method** to **Prefer layered on DXGI Swapchain**,
   and restart the game.
3. **AMD GPUs:** Open AMD Software → **Gaming** → select the game, enable **OpenGL Triple
   Buffering**, and restart the game.
4. Open the game `.exe` Properties → **Compatibility** and uncheck **Disable fullscreen
   optimizations** if it is checked.

You can also view these steps in the app by clicking **How to fix** in the status popover, on an
affected clip in the editor, or in **Settings → Games → Fullscreen games**.

**Game not detected (or clips named "Desktop")**

Add the game's `.exe` to **Always a game** in **Settings → Games**. Add misclassified non-game apps
to **Never a game**.

**No audio on a track**
- Open the top-bar recorder status popover to see active sources and live meters.
- Confirm the track is enabled and the app is not muted in Windows Volume Mixer.
- **Game:** Verify the app is not in **Never record**. Audio routers are excluded in app mode (see
  [Audio routers](#audio-routers)).
- **Comms:** Ensure your chat app is listed in Comms apps (use **Add app…** while it plays audio).
- **Output mode:** "Output not connected" means the device is unplugged or disabled. Otherwise,
  check Windows Volume Mixer to confirm which output the app uses.
- **Mic:** Ensure **Let desktop apps access your microphone** is enabled in **Windows Settings →
  Privacy & security → Microphone**.

**"FFmpeg not found"**

See [FFmpeg](#ffmpeg), then click **Check again** in **Settings → General**.

**"Recorder not running"**

Click **Start recorder**. If it exits immediately, inspect `yoinkd.log` or run
`.\yoinkd.exe --console` in PowerShell. The most common causes are a GPU without hardware H.264
encoding or a Windows 11 N edition missing the Media Feature Pack.

**HDR colors look washed out or clipped**

Clips are always encoded in SDR. Make sure **Settings → Video → HDR** is enabled.

## Performance

While you play, only the native recorder process runs. It encodes on the GPU, buffers encoded
packets in RAM, runs at below-normal CPU priority, and requests low GPU priority by default.

On the development system (NVIDIA GPU, 1080p60 at 20 Mbps), recording used 1–3% of one CPU core
and ~120 MB of RAM, plus ~75 MB for 30 seconds of replay memory, with clips saving in under 0.2 s.
In-game frame-rate impact has not been benchmarked yet.

View live usage in **Settings → Performance**, or run the built-in benchmark (quit the recorder
first):

```powershell
.\yoinkd.exe bench --seconds 20 --animate
```

## Privacy

- No accounts, analytics, or telemetry. Clips and settings stay local.
- Daily update checks query GitHub releases and download installers only when you click **Update
  now**. GitHub receives standard HTTP request metadata (including your IP address). You can disable
  automatic checks in **Settings → General → Check for updates**.
- Display capture records everything visible on the selected monitor, including desktop
  notifications. Output-mode audio tracks capture all audio sent to that output device.
- Saved clip files embed metadata: app name/version, a random clip ID, timestamp, game name and
  `.exe` name, and video settings. This metadata remains in shared and exported clips.

## Known limitations

- Captures an entire monitor rather than individual game windows.
- Windows 11 only; requires a hardware H.264 encoder (AMD and Intel are untested).
- Output is always SDR (HDR displays are tone-mapped).
- With Display set to **Auto**, capture does not follow a game across monitors connected to
  different GPUs—select the monitor explicitly instead.
- Hotkeys may not trigger while an elevated (administrator) game has focus.
- Save notifications are not shown over exclusive-fullscreen games; use a save sound instead.
- Games in true exclusive fullscreen that bypass Windows capture record as audio only with frozen
  video until they exit fullscreen (see [Troubleshooting](#troubleshooting)).
- Saved clips may be up to 1 second longer than the configured replay length (and with **Only what's
  new**, may include up to 1 second of overlap from the previous clip).
- Saving a trim or crop into a clip works only on clips recorded by Yoink inside the clips folder.
- Recording pauses while the PC is locked and resets after sleep.
- Size-targeted exports mix audio into a single track.
- Changing settings requires the recorder to be running.
- Dark theme only; the custom title bar does not trigger the Windows 11 snap-layout hover popup.
- The installer is not Windows code-signed; in-app updates verify signatures against Yoink's own
  update key instead.
- Upgrading from v0.1.0 requires running a newer installer manually once.

## Building from source

Prerequisites: Windows 11 x64, Rust (stable via `rustup`), Visual Studio Build Tools (C++ workload),
Node.js with npm, and PowerShell 5.1+.

Build the portable folder and installer into `dist\`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer
```

To bundle FFmpeg (downloads the ~120 MB gyan.dev essentials release and verifies its SHA-256 hash;
skipped if already up to date):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe
```

To build binaries directly without packaging:

```powershell
# Recorder (from repo root)
cargo build --release -p yoink-daemon

# UI window (from apps\ui)
npm ci
npm run tauri build -- --no-bundle
```

Outputs are written to `target\release\`. Self-built release binaries still check for official
GitHub updates; disable **Check for updates** if you want to stay on your local build.

Run the full verification suite:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

See [AGENTS.md](AGENTS.md) for detailed build, test, and packaging documentation.

## Contributing

Bug reports are welcome—please attach your log files. Before submitting code changes, read
[AGENTS.md](AGENTS.md) for repository layout, coding rules, and verification steps.

## Acknowledgments

Yoink's design drew lessons from open-source clippers including clip, backtrack, captail, Rewind,
LeanClip, vidyaclips, discord-clip, clippiboy, and ReplayCapture. No code from those projects is
used in Yoink.

Built with [windows-rs](https://github.com/microsoft/windows-rs), Tauri, Svelte, Vite, TypeScript,
serde, tokio, log, thiserror, and anyhow. The UI runs on
[Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), uses
[FFmpeg](https://ffmpeg.org/) as an external tool for editing and exports, and sets its interface in
[Allo](https://github.com/joshpuckett/allo) by Josh Puckett (SIL Open Font License 1.1).

## License

Licensed under the [Mozilla Public License 2.0](LICENSE). Copyright Abdeen Industries. See
`LICENSE` and `NOTICE`.

Third-party components are listed in `THIRD_PARTY_NOTICES`. FFmpeg is distributed separately under
its own license; packages that bundle `ffmpeg.exe` include `FFMPEG-LICENSE.txt`.
