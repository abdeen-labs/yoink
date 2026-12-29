![The Yoink buddy, a smiling little flying saucer, beaming up the last few frames of a replay and its three audio tracks](.github/banner.svg)

# Yoink

[**Download**](https://yoink.abdeen.dev/download) · [Website](https://yoink.abdeen.dev) · [Changelog](CHANGELOG.md)

Yoink is an instant-replay clipper for Windows 11. A small background recorder keeps the last 30
seconds of your screen in memory and saves them as an MP4 when you press a hotkey. Every clip has
three separate audio tracks, **Game**, **Comms** (Discord and other voice chat) and **Mic**, so
you can turn your friends down or your own voice off after the fact. A separate window holds the
clip library, an editor and an export that fits a clip into a chosen file size.

Yoink has no account and no telemetry. It checks GitHub once a day for a new version, and you can
turn that off. It is free software under the Mozilla Public License 2.0.

![The clip library: clips grouped by day, each with a thumbnail, the game's name, the time and the size](.github/screenshots/library.png)

> [!NOTE]
> Yoink is early. It has been developed on a single PC with an NVIDIA GPU, and it has been used
> in only a few real games so far. AMD and Intel encoders use the same Windows
> path but are untested. Please report what does not work, with the
> [log files](#where-yoink-keeps-its-files).

## Features

- **Instant replay.** Keeps the last 5 to 600 seconds (30 by default) as encoded video and audio
  in RAM.
- **One hotkey.** `Alt+S` saves a clip, and you can change it. A compatibility mode covers games
  that swallow ordinary hotkeys. A second hotkey can open your clips folder, if you set one.
- **Three audio tracks.** Game, voice chat and microphone are recorded separately, per app or per
  output device, so you can balance or mute them later.
- **Game detection.** Clips are named after the game in front and sorted into a folder per game.
  Yoink can also record only while a game is running.
- **Light on the game.** The recorder is a small native program that encodes on the GPU, at up
  to your display's resolution and 120 fps. The window exists only while it is open.
- **Clip library.** Clips by day with thumbnails, search, a filter by game and hover scrubbing.
  Rename, copy the file to the clipboard, or delete to the Recycle Bin. Select several clips to
  share, export, copy, show or delete them together.
- **Share without exporting.** One click makes a copy small enough for Discord and puts it on the
  clipboard, ready to paste. Nothing is added to your exports, and the copy is removed after a day.
- **Editor.** A lane per audio track with its own waveform, gain, mute and solo. Trim, step frame
  by frame, undo and redo. Edits are saved beside the clip, and the clip file changes only when you
  save a trim into it.
- **Export to a size.** Full quality, or 10 MB, 20 MB, 50 MB, 100 MB, 1 GB or a custom size. Yoink
  picks the resolution, frame rate and bitrate that fit, and checks the result.
- **Quiet feedback.** A tray icon, a small "Yoinked!" notification that stays out of your clips,
  and an optional save sound, with three to choose from.
- **HDR desktops** are tone-mapped to SDR, so clips play everywhere.

## Requirements

- **Windows 11** (build 22621 or later), 64-bit. Windows 10 is not supported.
- **A GPU with a hardware H.264 encoder.** NVIDIA is the tested case; AMD and Intel are untested.
  There is no software encoder.
- **Windows 11 N editions** need the Media Feature Pack (Windows Settings, System, Optional
  features).
- **The Microsoft Edge WebView2 Runtime**, which ships with Windows 11. Only the window uses it.
- **FFmpeg** for thumbnails, the editor's audio and export. The downloads include it; recording
  and saving clips work without it. See [FFmpeg](#ffmpeg).

## Install

Download the installer or the portable zip from the
[releases page](https://github.com/abdeen-labs/yoink/releases). Both include FFmpeg. You can also
build them yourself, as described in [Building from source](#building-from-source).

**Installer** (`Yoink-<version>-win-x64-setup.exe`). Installs for your user account only, with no
administrator rights. It is not code-signed, so Windows SmartScreen warns the first time: choose
**More info**, then **Run anyway**. To check the file, compare its SHA-256 with its line in
`SHA256SUMS.txt`:

```powershell
(Get-FileHash .\Yoink-<version>-win-x64-setup.exe -Algorithm SHA256).Hash
```

**Portable folder** (`Yoink-<version>-win-x64`, also as a zip). Unzip it somewhere it can stay
and start `yoink.exe`. Nothing is installed.

**Updating.** The window checks once a day whether a newer version exists. When there is one, an
**Update** button appears at the top of the window and shows what is new.

- **Installed with the installer:** **Update now** downloads the new installer, checks that it
  was signed with Yoink's update key, and installs it in place. Yoink closes, updates and opens
  again. Your settings, saved edits and clips are kept, and a recorder that was running is
  started again.
- **Portable folder:** the button opens the download page. Unzip the new version and replace the
  folder.

**Settings, About** has **Check now**, and **What's new** shows what changed in the version you
are running; [CHANGELOG.md](CHANGELOG.md) has every version. Turn the daily check off under
**Settings, General, Check for updates**. You can also update by hand at any time: run a newer
installer over the installed one. Version 0.1.0 came before the updater, so from 0.1.0 that is
the way.

**Removing Yoink.** With the installer: Windows Settings, Apps, Installed apps, Yoink, Uninstall.
Tick **Delete the application data** to remove the settings, saved edits, cache and logs as well.
With the portable folder: turn off Start with Windows in Settings, choose **Quit Yoink** in the
tray menu and delete the folder. Clips and exports are never removed for you.

## Quick start

1. Start Yoink. The window starts the recorder, which sits in the tray as a little yellow flying
   saucer with its beam on while it records.
2. Press `Alt+S`. A "Yoinked!" notification appears and the clip is saved in
   `%USERPROFILE%\Videos\Yoink\`, in a folder named after the game (or `Desktop`).
3. Open the window, point at the clip and click the paper plane to share it: paste it into your
   chat with Ctrl+V. Or click the clip to edit it, and click `Export…` to keep a file.
4. Close the window when you are done. The recorder keeps recording in the tray; choose **Quit
   Yoink** in the tray menu to stop it.

The recorder starts with Windows by default. Turn that off in **Settings, General, Start with
Windows**. The replay length and the hotkey are in **Settings, Recording**, and whether Yoink
records always or only while a game is in front is in **Settings, Games**. How your clips look is one
choice, **Settings, Video, Quality**, from Small to Best. To find any other setting, type a word into the search field at
the top of Settings (**Ctrl+F** jumps to it).

![Settings, with the search field above the list of topics, open at Video: four qualities to choose from, the replay memory, HDR, and the finer settings below](.github/screenshots/settings.png)

## Using Yoink

### Saving clips

Press the hotkey, choose **Save replay** in the tray menu, or click `Save replay` in the recorder
status at the top right of the window. Clips are named after the game and the local time:

```
Counter-Strike 2\Counter-Strike 2 2026-12-17 21-04-33.mp4
Desktop\Desktop 2026-12-17 21-10-02.mp4
```

A clip is an ordinary MP4: H.264 video with three AAC stereo tracks named Game, Comms and Mic.
Most players play only the first track, Game.

Two clips saved shortly after each other both hold the moments they have in common. Turn on
**Settings, Recording, Only what's new** to have each clip start where the last one ended: with a
replay length of a minute, a clip saved ten seconds after another holds those ten seconds.

Over a game in exclusive fullscreen the notification is not shown, because a window on top would
minimize the game. Choose a sound under **Settings, Recording, Save sound** for a confirmation
there: Glint, Bloop or Marimba. Choosing one plays it, and so does the play button beside them.

Some games in real (exclusive) fullscreen take the display for themselves and send their picture
straight to it, around Windows. Yoink gets no picture from them, and holding on to the screen
would make the game's mouse pointer disappear. While a game has the display to itself like that,
Yoink lets go of the screen by itself and keeps recording sound: the status at the top of the
window reads **Sound only**, the tray tooltip says so, and clips saved meanwhile show a still
picture and are marked **Frozen picture** in the library. Yoink takes the screen back when the
game gives the display up. See [Troubleshooting](#troubleshooting) for what to try.

The tray icon is a yellow saucer with its beam on while recording, a gray saucer without the
beam while paused, starting or waiting for a game, and gray with a red dot on an error. Click it to open the window; right-click it to save, pause
recording, open the clips folder or quit.

### Editing

Click a clip in the library to open it in the editor. Each audio track has a lane with its
waveform, a gain slider, `M` (mute) and `S` (solo). Click anywhere in the timeline to move the
playhead, and drag the grips at the ends of the video strip to trim.

![The editor: the video above a timeline with a trimmed selection and a waveform lane each for Game, Comms and Mic](.github/screenshots/editor.png)

| Key | Action |
|---|---|
| Space or K | Play / pause, whatever you clicked last |
| ← / → | Previous / next frame |
| J / L | 5 s back / forward |
| I / O | Set the in / out point at the playhead |
| X | Clear the trim |
| 1 / 2 / 3, then M / S | Focus the Game / Comms / Mic lane, then mute / solo it |
| Ctrl+S | Save the trim into the clip, or as a new clip |
| Ctrl+E | Open the export panel |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Escape | Close the export panel, or go back to Clips |

### Saving a trim

Trimming alone does not make the clip smaller: it is remembered, and shared copies and exports use
it. If you keep your clips in Yoink, click `Save…` (or press Ctrl+S) to cut the clip itself. There
are two ways:

- **Save as new clip** puts the trimmed part beside the clip as a clip of its own. The clip stays as
  it is.
- **Save** keeps only the trimmed part. **This is permanent:** what you trimmed off is deleted, does
  not go to the Recycle Bin, and cannot be brought back.

The picture and the sound are kept exactly as they were recorded. The picture can only start about
once a second, so the saved clip may start up to a second before your trim; Yoink tells you
before you save. Your volume settings stay with the clip.

### Sharing a clip

Point at a clip in the library and click the paper plane, or click `Share` in the editor. Yoink
makes a copy at most 20 MB large, with the trim and the track volumes you set, and puts it on the
clipboard. When it says **Ready to paste**, press Ctrl+V in Discord or any other chat.

Another size picked in the bar afterwards makes that copy again. The size Yoink starts with is in
**Settings, Clips and sharing, Share size**. Shared copies are not exports: they are kept out of your exports
folder and removed after a day.

### Exporting for Discord

1. Open the clip, set the trim and the track volumes. Mute Mic if you do not want your voice in
   it.
2. Click `Export…` (or press Ctrl+E) and pick a size. Each tile shows what it will produce, for
   example `720p30`.
3. Click `Export`, then paste the file into Discord or use `Show in folder`.

The **20 MB** tile fits Discord's upload limit without Nitro and **50 MB** fits Nitro Basic, as
of August 2026. Services change their limits, so check the current one. Sizes are decimal
megabytes with a 3 % margin.

![The export panel beside the editor, with the 10 MB size chosen and the resolution, frame rate and bitrate it will use](.github/screenshots/export.png)

Every size except **Full quality** mixes the audio into one track, because Discord and most
players only play the first track of a file. **Full quality** keeps the original video and the
three separate tracks. Exports never overwrite an existing file.

### Working with several clips

Drag a box over clips to select them, or hover a clip and click the round check at its top right.
The check beside a day selects the whole day, Ctrl+click and Shift+click add or take out just the
clip you click, and Ctrl+A selects everything. While clips are selected, a bar at the bottom of the
library offers `Export…`, `Share`, `Copy`, show in folder and `Delete` for all of them; Escape
clears the selection.

`Export…` exports every selected clip at the size you pick, each with the trim and the track
volumes you set for it in the editor. Each file is named after its clip, like a single export.
A clip that is too long for the size is left out, and one that fails does not stop the others.

### Changing the hotkeys

In **Settings, Recording**, click the **Hotkey** field and press the new combination. The line
next to its name says "In use by another app" when another program already holds it.

- The hotkey works everywhere, so in the default **Standard** mode `Alt+S` does not reach other
  programs while the recorder runs. Choose another combination if that gets in the way, but avoid
  `Alt+F9` and `Alt+F10`, which belong to NVIDIA's overlay.
- If a game swallows the hotkey, set **Hotkey mode** to **Compatibility**. The key then still reaches
  the program in front.

**Clips folder hotkey**, in the same place, opens your clips folder from anywhere; the exports
folder is inside it unless you moved it. There is none until you set one, and Backspace in the field
removes it. It always works the **Standard** way, whatever the hotkey mode is.

## Audio tracks

Windows can capture the sound of one program at a time, and Yoink uses that to split the sound
into three tracks. Choose each track's source in **Settings, Audio**.

| Track | Sources |
|---|---|
| **Game** | **All apps except Comms** (default): every program except the Comms apps and your **Never record** list, which starts empty. **An output**: one output device. |
| **Comms** | **Chosen apps** (default): the programs on the Comms list, which starts with Discord, TeamSpeak and Mumble. **An output**: one output device. |
| **Mic** | The Windows default microphone or a device you choose, with a gain of -20 to +20 dB. |

A track that is turned off is written as silence, so every clip has the same three tracks.

![Settings, Audio: the Game, Comms and Mic tracks, each with its source, its app list and a level meter](.github/screenshots/settings-audio.png)

Things to know:

- **System sounds** belong to no program and are not recorded by the app sources.
- **The Windows volume mixer applies.** A program muted there is silent in its track.
- **New programs take a moment.** In "All apps except Comms", a program is picked up within 2
  seconds of its first sound.
- **A game started from Discord** is still the game: it goes on Game, not Comms.
- **Voice chat in a browser** is the browser's sound and cannot be separated from the rest of it.

### Audio routers

Audio routers such as Elgato Wave Link, SteelSeries Sonar and Voicemeeter replay other programs'
sound from their own process, so Yoink never records them as an app. If you use one, set Game and
Comms to **An output** instead: Game to the output your game plays on, and Comms to the chat
output. In Wave Link that is typically **System** for the game and **Voice chat** for Comms.

A track that records an output holds everything that plays on it, from any program. If both
tracks are set to the same output, both hold the same sound; Settings warns about that.

## FFmpeg

Yoink uses FFmpeg for thumbnails, the editor's audio preview and waveforms, and export. It is a
separate program under its own license, and Yoink only ever runs it as a separate process.

The installer and the zip from the releases page include FFmpeg: `ffmpeg.exe` sits next to
`yoink.exe`, with its license in `FFMPEG-LICENSE.txt`, and nothing more is needed. A package you
build yourself has it only when you build it in (see
[Building from source](#building-from-source)). Without it, get FFmpeg in one of these ways:

- Install it, for example with `winget install Gyan.FFmpeg`.
- Download a Windows build from [ffmpeg.org](https://ffmpeg.org/download.html) and put
  `ffmpeg.exe` next to `yoink.exe`.
- Point **Settings, General, FFmpeg, Locate…** at an `ffmpeg.exe` you already have.

Yoink looks in that setting first, then next to `yoink.exe`, then on `PATH`. A build with libx264
gives the best quality at small export sizes.

## Where Yoink keeps its files

| What | Where |
|---|---|
| Clips | `%USERPROFILE%\Videos\Yoink\` (change it in Settings, Clips and sharing) |
| Exports | `Exports` inside the clips folder |
| Settings and saved edits | `%APPDATA%\Yoink\` |
| Logs | `%LOCALAPPDATA%\Yoink\logs\` (`yoinkd.log`, `yoink-ui.log`) |
| Cache (thumbnails, waveforms, preview audio, shared copies for a day) | `%LOCALAPPDATA%\Yoink\` |
| Program files (installer) | `%LOCALAPPDATA%\Yoink\` unless you chose another folder |

The cache cleans itself up and is safe to delete. **Settings, About, Open logs folder** opens the
logs.

## Troubleshooting

**The hotkey does nothing in a game**

- Another program holds the combination. The tray tooltip says so; choose another one.
- The game swallows registered hotkeys. Set **Settings, Recording, Hotkey mode** to **Compatibility**.
- The game runs as administrator. Windows does not pass key presses to a normal program then.
  Quit Yoink from the tray, right-click `yoinkd.exe` and choose **Run as administrator**.
- The recorder is paused, starting, or waiting for a game. The notification gives the reason.
- It worked, but over exclusive fullscreen no notification is shown. Check the clips folder.

**In a fullscreen game the mouse pointer disappears, or clips show a frozen picture**

Some games in real (exclusive) fullscreen take the display for themselves and send their picture
straight to it, around Windows, where screen recording does not see it. While a game has the
display to itself like that, Yoink lets go of the screen by itself, so that the game keeps its
mouse pointer, and records sound only (the status reads **Sound only**). Clips saved meanwhile
are marked **Frozen picture**, and Yoink takes the screen back when the game gives the display
up. To get the picture into your clips, try these, in this order; none of them helps with every
game:

1. In the game's own settings, switch to borderless or windowed fullscreen. In Geometry Dash,
   turn on both **Borderless** and **Borderless Fix**.
2. With an NVIDIA card: in NVIDIA Control Panel, open **Manage 3D settings**, then **Program
   Settings**, choose the game and set **Vulkan/OpenGL present method** to **Prefer layered on
   DXGI Swapchain**. Then restart the game.
3. With an AMD card: in AMD Software, open **Gaming**, then the game's graphics settings, and
   turn on **OpenGL Triple Buffering**. Then restart the game.
4. If **Disable fullscreen optimizations** is turned on for the game (in the Properties of its
   `.exe`, under Compatibility), turn it off.

**How to fix** in the window opens a card with the same steps: in the recorder status, on such a
clip in the editor, and in **Settings, Games, Fullscreen games**.

**A game is not recognized, or clips are named "Desktop"**

Add the game to **Always a game** in **Settings, Games**. A program wrongly taken for a game
goes on **Never a game**.

**No sound on a track**

- The recorder status in the window shows what each track is recording, with a level meter.
- Check that the track is turned on, and that the program is not muted in the Windows volume
  mixer.
- **Game:** check that the program is not on the **Never record** list. Audio routers are never
  recorded by the app source (see [Audio routers](#audio-routers)).
- **Comms:** the chat program must be on the Comms list. Use `Add app…` while it plays sound.
- **An output:** "Output not connected" means the device is unplugged or disabled. Otherwise
  check in the Windows volume mixer which output the program really uses.
- **Mic:** "Let desktop apps access your microphone" must be on in Windows Settings, Privacy &
  security, Microphone.

**"FFmpeg not found"**

See [FFmpeg](#ffmpeg), then choose `Check again` in Settings, General.

**"Recorder not running"**

Click `Start recorder` in the window. If it stops again, look at `yoinkd.log`, or quit any
running copy and run `.\yoinkd.exe --console` in PowerShell to see its messages. The usual causes
are a GPU without a usable hardware H.264 encoder, or a Windows N edition without the Media
Feature Pack.

**HDR looks wrong**

Clips are always SDR. Make sure **Settings, Video, HDR** is on.

## Performance

While you play, only the recorder runs. It encodes on the GPU, keeps the encoded video in RAM,
runs at below-normal priority and asks Windows for low GPU priority by default.

On the one NVIDIA system it has been measured on, recording 1080p60 at 20 Mbps cost 1 to 3 % of
one CPU core and about 120 MB of memory, plus about 75 MB for 30 seconds of replay. Saving a clip
took under 0.2 seconds. The effect on a game's frame rate has not been measured yet.

**Settings, Performance** shows your own numbers live. For a benchmark, quit the recorder and
run:

```powershell
.\yoinkd.exe bench --seconds 20 --animate
```

## Privacy

- Yoink has no account and no telemetry. Your clips and settings stay on your PC.
- Yoink checks GitHub for a new version once a day, and downloads it when you choose **Update
  now**. Turn the check off under **Settings, General, Check for updates**. GitHub sees your IP
  address when Yoink connects.
- Everything on the recorded display is captured, including notifications and other windows. A
  track set to **An output** records everything that plays on that output.
- Each clip file contains the app name and version, a random clip ID, the time, the game's name
  and `.exe` name, and the video settings. Those details stay in the file when you share it.

## Known limitations

- Yoink records a whole display, not a single game window.
- Windows 11 only, and only with a hardware H.264 encoder. AMD and Intel GPUs are untested.
- Clips are SDR; HDR is tone-mapped.
- With Display set to Auto, the recording does not follow a game to a display driven by another
  GPU. Choose that display by name instead.
- The hotkey may not work while a game running as administrator is in front.
- There is no notification over exclusive-fullscreen games; use the save sound.
- A game in real (exclusive) fullscreen that has the display to itself is recorded as sound
  only, with a still picture, until it gives the display up. See
  [Troubleshooting](#troubleshooting).
- A clip can be up to one second longer than the replay length. With **Only what's new** on, it can
  begin with up to a second of the clip before it.
- A trim can be saved only into clips that Yoink recorded and that are in the clips folder.
- While the PC is locked the recorder pauses, and after sleep the recording starts
  over.
- Size-targeted exports have one mixed audio track.
- Settings cannot be changed while the recorder is not running.
- The window has a dark theme only and does not show the Windows 11 snap-layout popup.
- The installer is not code-signed. Updates from inside Yoink are checked against Yoink's own
  update key instead, which Windows SmartScreen does not know about.
- Version 0.1.0 cannot update itself: install the next version by hand once.

## Building from source

You need Windows 11 x64, Rust (stable, through `rustup`), the Visual Studio Build Tools with the
C++ workload, Node.js with npm, and PowerShell 5.1 or later.

To build both programs and make the portable folder and the installer in `dist\`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer
```

To include FFmpeg in both, fetch its latest release build first (a download of about 120 MB,
checked against the hash its author publishes, and skipped when that release is already there),
then name it when packaging:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
```

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Installer -Ffmpeg vendor\ffmpeg\ffmpeg.exe
```

To build the programs on their own, build the recorder from the repository root:

```powershell
cargo build --release -p yoink-daemon
```

and the window from `apps\ui`:

```powershell
npm ci
```

```powershell
npm run tauri build -- --no-bundle
```

Both end up in `target\release\`. A copy you build yourself checks for updates like any other,
and what it then installs is the released version, not your build: turn **Check for updates**
off to stay on your own. The checks that every change must pass:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

[AGENTS.md](AGENTS.md) has the full notes on building, testing and packaging.

## Contributing

Bug reports are welcome; please attach the log files. For code changes, read
[AGENTS.md](AGENTS.md) first: it describes the project layout, the checks and the rules a change
has to follow.

## Acknowledgments

The design learned from studying other open-source game clippers: clip, backtrack, captail,
Rewind, LeanClip, vidyaclips, discord-clip, clippiboy and ReplayCapture. They contributed ideas
and lessons about what breaks; no code from any of them is in Yoink.

Yoink is built with [windows-rs](https://github.com/microsoft/windows-rs), Tauri, Svelte, Vite,
TypeScript, serde, tokio, log, thiserror and anyhow. The window runs on the
[Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) runtime, and
editing and export use [FFmpeg](https://ffmpeg.org/) as a separate program. The window's typeface
is [Allo](https://github.com/joshpuckett/allo) by Josh Puckett, under the SIL Open Font License
1.1.

## License

Yoink is licensed under the [Mozilla Public License 2.0](LICENSE). Copyright 2026 Abdeen
Industries. See `LICENSE` and `NOTICE`.

Third-party components are listed in `THIRD_PARTY_NOTICES`. FFmpeg is not covered by Yoink's
license; a package that includes `ffmpeg.exe` also contains `FFMPEG-LICENSE.txt`.
