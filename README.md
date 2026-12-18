# Yoink

Yoink is an instant-replay clipper for Windows 11. A small recorder keeps the last 30 seconds (or
however long you choose) of your screen in memory, and saves it as an MP4 clip when you press a
hotkey. Every clip has three separate audio tracks: **Game**, **Comms** (Discord and other voice
chat) and **Mic**, so you can turn your friends down or your own voice off after the fact. A
separate window holds the clip library, an editor with per-track volume, mute and trim, and an
export that fits a clip into a chosen file size. The recorder is built to cost very little while
it buffers, and Yoink has no account and makes no network connections.

Yoink is free software under the Apache License 2.0.

## Contents

- [Status](#status)
- [Features](#features)
- [Requirements](#requirements)
- [Install and first run](#install-and-first-run)
- [FFmpeg](#ffmpeg)
- [Using Yoink](#using-yoink)
- [How the audio tracks work](#how-the-audio-tracks-work)
- [Performance](#performance)
- [Troubleshooting](#troubleshooting)
- [Privacy](#privacy)
- [Known limitations](#known-limitations)
- [Building from source](#building-from-source)
- [Project layout](#project-layout)
- [Contributing](#contributing)
- [Acknowledgements](#acknowledgements)
- [Licence](#licence)

## Status

Version 0.1. Early.

- Yoink has been developed and tested on one machine: Windows 11 with an NVIDIA RTX 4070 Ti.
- AMD and Intel hardware encoders are reached through the same Windows Media Foundation path as
  NVIDIA's, but they have not been tested at all.
- Much of the program is covered by automated tests, including tests that run the real recorder
  against the real GPU and audio devices. Much of it has **not yet been through hands-on testing
  in real games**: real game windows and launchers, a live Discord call, exclusive fullscreen,
  elevated games, HDR displays, two monitors, sleep and lock, unplugging devices, and uploads to
  Discord. Where this README describes such a case, it says so.
- The window (library, editor, export and settings) has been checked by automated tests and in a
  browser against simulated data. A person has started the real window from an installed build
  and briefly used it (the Settings page, changing the hotkey). That first use found a crash that
  closed the window when it was opened while the recorder was already running; it is fixed, and
  an automated smoke test now starts the real window against the real recorder and drives it. It
  checks that the window has no Windows title bar, that its own Minimise, Maximise and Close
  buttons are there, that Maximise, Restore and Close work, and that the controls do not drag the
  window. Not yet done by a person: saving a clip with the hotkey, the library, the editor and
  export with real clips, dragging the window, resizing it from the edges, the look of its
  border, shadow and corners, and the manual tests in general.
- The installer has been built. Installing with it, and updating over an installed copy while
  the recorder was running (the installer asked the recorder to quit and started the new one),
  have each been done once on the development machine. Uninstalling has not been tried yet, and
  neither has installing on a clean machine.
- A track that records an output device (for audio routers such as Elgato Wave Link) has been
  measured with test tones on the development machine, but not yet used by a person in a real
  call through a router.
- The list of checks still waiting for a person is `docs/manual-tests.md` in the source
  repository.

Please report what does not work, with the log files (see [Logs](#logs)).

## Features

**Instant replay**

- Always keeps the last 30 seconds in memory (adjustable from 5 to 600 seconds). Only the encoded
  video and audio are kept, in RAM; nothing is written to disk until you save.
- A global hotkey saves a clip: `Alt+S` by default, and you can change it. A clip is at least
  the length you set and up to one second longer.
- Two hotkey modes: **Standard** (a registered Windows hotkey) and **Compatibility** (a keyboard
  hook, for games that swallow registered hotkeys).
- **Buffer when**: **Always** (the default), or **Only in games**, which records nothing until a
  game is in front.

**Video quality**

- Resolution: Native, 2160p, 1440p, 1080p (default) or 720p. Yoink never scales a picture up.
- Frame rate: 30, 60 (default) or 120 fps.
- Bitrate: 2 to 150 Mbps (default 20 Mbps), with a suggested value for the chosen resolution and
  frame rate.
- Rate control: VBR (default) or CBR. Encoder preset: Performance, Balanced (default) or Quality.
- Encoder: Auto (the hardware encoder on the GPU that drives the captured display), NVIDIA, AMD
  or Intel.
- HDR: on an HDR desktop, Yoink can tone-map the picture to SDR ("Tone-map HDR to SDR", on by
  default). Clips are always SDR H.264.
- Mouse cursor on or off.
- The settings show how much memory the buffer will use (about 75 MB for 30 s at the defaults).

**Three audio tracks** (details in [How the audio tracks work](#how-the-audio-tracks-work))

- **Game**: the sound of the detected game, of all apps except chat, or of one output device.
- **Comms**: the sound of the voice-chat apps in a list (Discord, Discord PTB, Discord Canary,
  TeamSpeak and Mumble by default), or of one output device.
- Recording an output device is the way to use Yoink with an audio router (Elgato Wave Link,
  SteelSeries Sonar, Voicemeeter) that plays the game and the voice chat on separate outputs.
- **Mic**: your microphone (the Windows default or a device you choose), with a gain of -20 to
  +20 dB.
- Each track can be turned off; it is then written as silence, so every clip has the same three
  tracks. Audio bitrate 96, 128, 160 (default) or 192 kbps.

**Game detection**

Yoink watches which window is in front and decides whether it is a game: a window that covers its
whole display (fullscreen or borderless), a program installed in a known game-library folder
(Steam, Epic Games, Riot Games, GOG Galaxy, Xbox, Ubisoft, Battle.net, EA), or a program you put
on the **Always a game** list. Programs on the **Never a game** list, and a built-in list of
programs that are not games (browsers, launchers, chat apps, media players and the like), are
never taken for games. Your lists always win over the built-in one. The detected game drives:

- the clip's name and folder (`Counter-Strike 2\Counter-Strike 2 2026-12-17 21-04-33.mp4`);
- the Game track, when it is set to **Detected game**;
- which display is recorded when Display is set to **Auto: follow the game**;
- **Only in games** mode.

A game stays the current game while you alt-tab, and for 15 seconds after it closes (see
[The 15 seconds after a game](#the-15-seconds-after-a-game)).

**Clip library**

- Clips grouped by day, newest first, with thumbnails, the game's name, time and size.
- A filter by game, search, and hover scrubbing through a clip.
- Rename (F2), delete (to the Recycle Bin only), copy the file to the clipboard (Ctrl+C) to paste
  it into Explorer or a chat, show in folder.

**Editor**

- A preview of the clip with a lane per audio track, each with its own waveform.
- Per-track gain from -60 dB (silence) to +12 dB, mute and solo. What you hear in the preview is
  what is exported.
- Trim with two grips at the ends of the video strip; frame-by-frame stepping, loop, zoom, undo
  and redo.
- Edits are saved automatically and restored when you open the clip again. The clip file itself
  is never changed.

**Export**

- Sizes, shown as tiles: **Full quality**, **10 MB**, **20 MB**, **50 MB**, **100 MB**, **1 GB**
  and **Custom** (1 to 10000 MB). Sizes are decimal: 20 MB is 20,000,000 bytes, and Yoink aims
  about 3 % under it.
- **Full quality** keeps the original video and, by default, the three separate tracks ("Keep
  separate tracks"); turn that off to mix them into one track.
- The other sizes mix the audio into **one track**, because Discord and most players only play
  the first audio track of a file. They lower the frame rate and resolution only when the size
  needs it, and check the result: a file over the target is encoded again, at most twice.
- Before you export, each tile shows in short what it will produce (for example `720p30`), and
  a line under the tiles shows the whole plan for the selected size (for example
  `720p30 · 2.4 Mbps`, or `Fits already · video copied`) and its size. A clip too long for a
  size says so.
- Optionally copies the exported file to the clipboard when done.

**Feedback**

- A tray icon, a small sparkle, with a menu (save, open the window or the clips folder, pause,
  settings, quit).
- A small "Yoinked!" notification at the bottom right of the recorded display, with the game and
  the clip's length. It is kept out of your clips and never takes focus. Turn it off in
  **Settings, General, Save notification**.
- An optional short sound on save (off by default).

## Requirements

- **Windows 11** (build 22621 or later), 64-bit. Windows 10 is not supported.
- **A GPU with a hardware H.264 encoder** that Windows Media Foundation can use. NVIDIA is the
  tested case; AMD and Intel are untested. There is no software encoder: without a hardware
  encoder the recorder does not record.
- **Windows 11 N editions** need the Media Feature Pack (it provides Media Foundation). Install it
  in Windows Settings, System, Optional features. Without it Windows refuses to start the recorder
  and shows its own message that `MFPlat.DLL` was not found; the window still opens and shows
  "Recorder not running". (This follows from how the recorder is built; it has not been observed
  in practice.)
- **The Microsoft Edge WebView2 Runtime**, which ships with Windows 11. Only the window uses it.
- **FFmpeg**, for thumbnails, the editor's audio preview and waveforms, and export. Recording and
  saving clips do not need it. See [FFmpeg](#ffmpeg).

No Visual C++ redistributable is needed: both programs carry their C runtime.

## Install and first run

Yoink 0.1 comes in two forms with the same two programs in them: an installer,
`Yoink-<version>-win-x64-setup.exe`, and a portable folder (and a zip of it),
`Yoink-<version>-win-x64`. There is no download page yet; you can make both yourself as
described in [Make a package](#make-a-package).

Installing with the installer, and updating over an installed copy, have each been done once on
the development machine. Uninstalling has not been tried yet, and neither has installing on a
clean machine.

### With the installer

The installer installs Yoink for your user account only. It needs no administrator rights, shows
no UAC prompt and makes no network connections. It does not install or download WebView2:
Windows 11 already has it.

1. Run `Yoink-<version>-win-x64-setup.exe`. The installer is not code-signed in 0.1, so the first
   time Windows SmartScreen shows "Windows protected your PC": choose **More info**, then **Run
   anyway**. To check that the file is the one that was built, compare its SHA-256 with its line
   in `SHA256SUMS.txt`, which is made next to the installer:

   ```powershell
   (Get-FileHash .\Yoink-<version>-win-x64-setup.exe -Algorithm SHA256).Hash
   ```

   The two must be the same (upper or lower case does not matter).
2. The installer suggests the folder `%LOCALAPPDATA%\Yoink`; you can choose another. It adds
   Yoink to the Start menu. The last page has a **Create desktop shortcut** box (ticked) and a
   **Run Yoink** box.
3. Start Yoink from the Start menu, or leave **Run Yoink** ticked. The installer itself starts no
   recorder; the window starts it when it opens. Then go on with [First run](#first-run).

The install folder holds the same files as the portable folder below except `BUILD-INFO.txt`,
plus the uninstaller, `uninstall.exe`.

**Updating.** Run a newer installer over the installed one. A recorder running from the install
folder is asked to quit (it finishes a save in progress first) and is started again when the
installer has finished; one that was not running stays stopped. If it does not quit within about
10 seconds the installer ends it, and if even that fails the installer stops with a message
asking you to quit it from the tray. Your settings, saved edits and clips are kept. If the window
is open, the installer says that Yoink is running and offers to close it (OK) or to stop
(Cancel).

A portable copy of Yoink running from another folder is never stopped, restarted or changed by
the installer or the uninstaller.

### With the portable folder

The portable folder contains:

| File | What it is |
|---|---|
| `yoinkd.exe` | The recorder. Runs in the background with a tray icon. |
| `yoink.exe` | The window: clip library, editor, export and settings. |
| `README.md` | This file. |
| `LICENSE`, `NOTICE` | Yoink's licence (Apache-2.0) and copyright notice. |
| `THIRD_PARTY_NOTICES`, `THIRD_PARTY_LICENSES.txt` | Third-party components and their licence texts. |
| `BUILD-INFO.txt` | The commit, tool versions, and whether FFmpeg and all licence texts are included. |
| `ffmpeg.exe`, `FFMPEG-LICENSE.txt` | Only in packages built with FFmpeg included. |

Unzip the package into a folder where it can stay, for example a folder in your user profile. No
installation and no administrator rights are needed. Then start `yoink.exe` and go on with
[First run](#first-run).

### First run

1. Start Yoink: from the Start menu or the desktop shortcut if you used the installer, or
   `yoink.exe` in the portable folder. The window opens and starts the recorder, `yoinkd.exe`, if
   it is not running. The tray icon appears (a yellow sparkle while buffering). You can also
   start `yoinkd.exe` alone, without the window.
2. **Start with Windows is on by default.** When the recorder starts for the first time it adds
   itself to your account's startup programs (the value `Yoink` under
   `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`), so it is running after
   you sign in. It updates that entry every time it starts, so if you move the portable folder,
   start `yoinkd.exe` once from the new place. Turn it off in **Settings, General, Start with
   Windows**.
3. Press `Alt+S`. A "Yoinked!" notification appears and the clip is in
   `%USERPROFILE%\Videos\Yoink\Desktop\` (or in a folder named after the game).
4. For thumbnails, the editor's audio and export, install FFmpeg (next section).
5. Close the window when you are done. Closing it ends the window program completely; the
   recorder keeps buffering in the tray. To stop the recorder, choose **Quit Yoink** in the tray
   menu.

### Where Yoink keeps its files

| What | Where |
|---|---|
| Program files (installer) | `%LOCALAPPDATA%\Yoink\` unless you chose another folder |
| Program files (portable) | The folder you unzipped |
| Clips | `%USERPROFILE%\Videos\Yoink\` (change it in Settings, Storage) |
| Exports | `Exports` inside the clips folder (change it in Settings, Storage, or in the export panel) |
| Settings, saved edits | `%APPDATA%\Yoink\` (`settings.json`, `edits\`) |
| Logs | `%LOCALAPPDATA%\Yoink\logs\` (`yoinkd.log`, `yoink-ui.log`) |
| Cache (thumbnails, waveforms, preview audio) and the window's WebView2 data | `%LOCALAPPDATA%\Yoink\` |

With the installer's default folder, the program files and the cache and logs share
`%LOCALAPPDATA%\Yoink`.

The cache cleans itself up: files that belong to clips that no longer exist are removed after a
day, and the cache is kept under 1 GiB by dropping the least recently used files. It is safe to
delete by hand, because everything in it is made again from the clips. Saved edits
(`%APPDATA%\Yoink\edits\`) are not cache and are never removed automatically.

### Removing Yoink

**If you used the installer:** in Windows Settings, Apps, Installed apps, choose Yoink, then
Uninstall. The uninstaller stops the recorder and removes the program files, the shortcuts and
the `Yoink` value under the Run key named above (it leaves that value alone when it points at a
portable copy). Your settings, saved edits, cache and logs are removed only if you tick
**Delete the application data**; then only the files Yoink itself writes in `%APPDATA%\Yoink` and
`%LOCALAPPDATA%\Yoink` are deleted, and anything else you put there stays. Clips and exports are
never removed.

**If you used the portable folder:** turn off Start with Windows in Settings, choose Quit Yoink
in the tray menu, and delete the folder. Delete `%APPDATA%\Yoink` and `%LOCALAPPDATA%\Yoink` too
if you want the settings, logs and cache gone; your clips stay in the clips folder until you
delete them. If you deleted the folder without turning Start with Windows off first, remove the
`Yoink` value from the Run key named above. If Yoink is also installed with the installer in its
default folder, the installed program is in `%LOCALAPPDATA%\Yoink`: delete only `cache`, `logs`,
`webview` and `ui-state.json` there, or remove the installed copy with its uninstaller.

## FFmpeg

Yoink uses FFmpeg for thumbnails, the editor's preview audio and waveforms, and export. FFmpeg is
a separate program under its own licence (the useful builds, the ones with the x264 encoder, are
GPL). Yoink never links FFmpeg or contains its code: the window runs `ffmpeg.exe` as a separate
process. To keep Yoink's own download small and purely Apache-2.0, FFmpeg is not included in the
package unless whoever built it chose to include it. The recorder never uses FFmpeg; recording and
saving clips work without it.

Yoink looks for FFmpeg in this order:

1. The path set in **Settings, General, FFmpeg** (`Locate…`), if that file exists.
2. `ffmpeg.exe` next to `yoink.exe`.
3. `ffmpeg.exe` in a folder on the `PATH` that Yoink was started with.
4. `ffmpeg.exe` in a folder on the `PATH` as Windows holds it now (your account's and the
   machine's), so an FFmpeg installed while Yoink is running is found too.

How to get it:

- Install a Windows build of FFmpeg, for example with `winget install Gyan.FFmpeg`, or download
  one from the builds linked at [ffmpeg.org](https://ffmpeg.org/download.html) and put
  `ffmpeg.exe` next to `yoink.exe`.
- Or point Settings, General, FFmpeg at an `ffmpeg.exe` you already have. The status line there
  shows what was found, its version and whether it has libx264.

Size-targeted exports use libx264 (two-pass) when your FFmpeg has it, which gives the best
quality at small sizes; otherwise they use a hardware encoder through FFmpeg (NVIDIA, AMD, Intel
or Media Foundation, in that order).

**For packagers:** `scripts\fetch-ffmpeg.ps1` in the source repository downloads the FFmpeg build
pinned in `scripts\ffmpeg.lock.json` (the gyan.dev "essentials" build of FFmpeg 9.1, GPL), and
`scripts\package.ps1 -Ffmpeg <path>` then includes it. The fetch script is run by a person, never
by the build, and it never runs anything it downloads. It checks the archive's SHA-256:

- The lock file starts without a hash. The first run downloads the archive, prints its SHA-256,
  extracts nothing and exits with code 2. Compare that hash with one published by the build's
  author.
- Then run it again with `-Sha256 <hash>` (checks once) or `-TrustFirstUse` (writes the hash into
  the lock file, for you to review and commit). From then on the pinned hash is checked.
- On a mismatch it deletes the archive, extracts nothing and exits with code 1.
- On success it extracts only `ffmpeg.exe` and the archive's top-level licence and readme files
  into `vendor\ffmpeg\` (ignored by git), with a provenance record (`ffmpeg.provenance.json`).
- `-LocalArchive <zip>` uses an archive already on disk instead of downloading; `-LockFile <path>`
  uses another lock file.

When the included `ffmpeg.exe` matches that record and the lock file, the package's
`FFMPEG-LICENSE.txt` names its version, licence, download address and source code address;
otherwise it says the origin is not recorded.

## Using Yoink

### Saving a clip

Press the hotkey (`Alt+S` by default), choose **Save replay** in the tray menu, or click
`Save replay` in the recorder status at the top right of the window. Yoink writes the last 30
seconds (or your replay length) to an MP4 file, usually in well under a second, and shows
"Yoinked!" with the game's name and the clip's length on a second line
(`Counter-Strike 2 · 0:30`). If the save fails, the notification says "Couldn't save the clip"
and why. If the recorder is not buffering when you press the hotkey (it is paused, starting, or
waiting for a game), the notification says so.

The notification is not shown over a game in exclusive fullscreen, because a window on top would
minimise the game. Turn on **Settings, General, Save sound** if you want a confirmation there:
a rising two-note chime of about half a second.

### Where clips go and how they are named

Clips are saved in the clips folder (`%USERPROFILE%\Videos\Yoink\` by default), in a folder per
game:

```
Counter-Strike 2\Counter-Strike 2 2026-12-17 21-04-33.mp4
Desktop\Desktop 2026-12-17 21-10-02.mp4
```

The time is local time. Without a detected game, clips go to `Desktop`. Two clips with the same
name get ` (2)`, ` (3)`. Changing the clips folder affects new clips only; existing clips stay
where they are.

A clip is an ordinary MP4 (H.264 video, three AAC stereo tracks named Game, Comms and Mic) that
any player opens. Most players play only the first track, Game. To hear another track outside
Yoink, use a player that can switch audio tracks, for example `ffplay -ast 1 clip.mp4` (0 = Game,
1 = Comms, 2 = Mic).

### The tray icon

The icon is a four-point sparkle: yellow while buffering, grey while paused, starting or waiting
for a game, and grey with a red dot when the recorder has an error. Hover it for the state; a
second line warns when the hotkey is taken by another program or the current game runs as
administrator.

Click or double-click the icon to open the window. Right-click for the menu:

| Entry | Does |
|---|---|
| Save replay | Saves a clip (greyed out while not buffering) |
| Open Yoink | Opens the window |
| Open clips folder | Opens the clips folder in Explorer |
| Buffering | Pauses or resumes buffering. A pause is not remembered when the recorder restarts |
| (status line) | The game, resolution and replay length |
| Settings… | Opens the window on Settings |
| Quit Yoink | Stops the recorder |

### The window

The window has no Windows title bar: its own top bar, with the logo, the **Clips** and
**Settings** tabs and the recorder status, is the title bar. Drag the window by any empty part
of it (the logo and name included), and double-click there to maximise or restore it. The three
round buttons at its right end are Minimise, Maximise (Restore while maximised) and Close.
Closing the window leaves the recorder running in the tray. Windows still draws the shadow and
the rounded corners, the edges resize the window, and Win+Z, the Win+arrow keys and dragging the
window to a screen edge work as usual.

### The library

Open the window (`yoink.exe`, or the tray icon). **Clips** shows every clip in the clips folder.
Double-click a clip (or press Enter) to open it in the editor. Right-click for Open, Export…, Show
in folder, Copy file, Rename and Delete. Delete moves clips to the Recycle Bin; if Windows would
delete a file permanently instead (a drive without a Recycle Bin), Yoink refuses. Without FFmpeg
the clips are listed without thumbnails.

### Editing a clip

In the editor each audio track has a lane with its waveform, a gain slider (double-click resets it
to 0 dB), `M` (mute) and `S` (solo). A click anywhere in the timeline, in the ruler or in any lane,
moves the playhead there; hold the button and drag to scrub. To trim, drag the two grips at the
ends of the video strip, or press `I` and `O` at the playhead. Your edits are kept with the clip
and come back when you open it again; the clip file is not changed. Some keys:

| Key | Action |
|---|---|
| Space or K | Play / pause |
| ← / → | Previous / next frame |
| J / L | 5 s back / forward |
| I / O | Set the in / out point at the playhead |
| X | Clear the trim |
| 1 / 2 / 3, then M / S | Focus the Game / Comms / Mic lane, then mute / solo it |
| Ctrl+E | Open the export panel |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Escape | Close the export panel, or go back to Clips |

### Exporting a clip for Discord

1. Open the clip in the editor and set the trim and the track volumes. Mute Mic if you do not want
   your voice in it.
2. Click `Export…` (or press Ctrl+E). Under **Size**, pick a tile. Each tile shows in short what
   it will make (`720p30`, `Fits already`); the line under the tiles shows the resolution, frame
   rate and bitrate the selected size will use (`720p30 · 2.4 Mbps`) and the resulting size.
3. Check the file name and folder, and "Copy the file to the clipboard when done".
4. Click `Export`. When it is done, paste the file into Discord, or use `Show in folder`.

Which size to choose: the **20 MB** tile carries a "Discord" sticker and **50 MB** a "Nitro
Basic" one. When last checked (August 2026), Discord's upload limit was 20 MB without Nitro (it
used to be 10 MB) and 50 MB with Nitro Basic. Services change their limits, so check the current
one; **10 MB** fits under both. Sizes are decimal megabytes with a 3 % margin, so the file is
under the limit whichever definition of a megabyte the service uses. Uploading these exports to
Discord has not yet been tested in practice.

Every size except **Full quality** puts all audio into one track, so the people you send it to
hear the game, the voices and your mic together, as you set them in the editor. If a clip is too
long for a size, its tile says "Too long" and the line under the tiles says how short the clip
must be ("Too long for this size. Trim the clip to 42.0 s or less."); trim it or choose a larger
size. **Full quality** with "Keep separate tracks" keeps the three tracks for later editing in
another program, but most players and Discord will only play the Game track of such a file.

Exports never overwrite a file: an existing name gets ` (2)`, ` (3)`.

### Changing the hotkey

In **Settings, Hotkey**, click the **Save replay** field and press the new combination. Escape
cancels; Backspace puts back the default `Alt+S`. Most keys need Ctrl, Alt or Win with them;
Yoink tells you when a combination cannot be used. The line next to the field says "Registered",
or "In use by another app" when another program already holds that combination (the setting is
kept, but the hotkey will not work until the other program lets it go, or you choose another).

`Alt+S` is the default. The hotkey works everywhere, not only in games, so while the recorder runs
in the **Standard** mode (the default), `Alt+S` does not reach other programs (some use it as a
menu shortcut); in the **Compatibility** mode the key still reaches the program in front. Choose
another combination here if that gets in the way, but avoid `Alt+F9` and `Alt+F10`, which belong
to NVIDIA's overlay. If another program has already taken `Alt+S` (SteelSeries GG Moments does
while it runs), the tray icon's tooltip says it is in use by another program.

### Compatibility hotkey mode

**Settings, Hotkey, Mode** has two choices:

- **Standard**: the hotkey is registered with Windows. This is the default and the right choice
  for most games.
- **Compatibility**: Yoink watches the keyboard with a low-level keyboard hook instead. Use it if a
  game swallows the hotkey, so pressing it in that game does nothing. The hook never takes keys
  away: the game and other programs still receive the key press. Presses less than 0.8 s apart
  count as one.

Compatibility mode has not yet been tested in practice in a game.

## How the audio tracks work

Windows can capture the sound of one program at a time ("process loopback"). Yoink uses that to
split the sound into three tracks. It never records "everything except Discord": on PCs with an
audio router, that would record the router's mix, voices included. Game and Comms can also record
one output device instead (see [Recording an output device](#recording-an-output-device)).

- **Comms** has two sources, chosen under *Source* in **Settings, Audio**:
  - **Chosen apps** (the default) records every program whose file name is on the Comms list
    (*Apps*): `discord.exe`, `discordptb.exe`, `discordcanary.exe`, `ts3client_win64.exe`,
    `teamspeak.exe` and `mumble.exe` by default. `Add app…` lists the programs playing sound
    right now, or takes a typed `.exe` name.
  - **An output** records one output device.
- **Game** has three sources:
  - **Detected game** (the default) records only the detected game and the programs it started.
    While no game is detected, it records all other apps instead, so desktop clips are not silent.
  - **All apps except chat** always records every program that plays sound, except the Comms apps,
    the programs on the **Never record** list, and Yoink itself.
  - **An output** records one output device.
- **Mic** records one microphone: the Windows default input (it follows changes of the default),
  or a device you choose, with the gain you set.

Programs that started each other are kept together: a game started from Discord counts as the
game, and its sound goes to Game, not Comms. Each program's own sound is recorded, so the level in
a clip matches the level that program plays at.

Limits you should know (for the app sources; an output has its own, below):

- **System sounds** (Windows notification and error sounds) belong to no program and are not
  recorded.
- **The Windows volume mixer applies.** Yoink records a program's sound after the mixer, so a
  program muted there is silent in its track, and one turned down there is quieter in the clip.
- **New programs take a moment.** In "All apps except chat" (and on the desktop), a program that
  starts playing sound is added within 2 seconds of its first sound (1.2 s measured); that first
  moment is missing from the track.
- **Audio routers** such as SteelSeries Sonar, Voicemeeter and Elgato Wave Link play other
  programs' sound again from their own process. With the app sources Yoink never records them,
  whatever the Never record list says, because that would put a second, delayed copy of the
  voices into the Game track. Each program's sound is recorded from the program itself, so what
  you get is the program's own output, not the router's processed mix. If you use a router, set
  Game and Comms to **An output** instead (next section).
- **Only listed programs go to Comms.** A voice chat in a browser tab is the browser's sound: it
  goes to Game in "All apps except chat" (and while no game is detected), and to no track while a
  game is detected in "Detected game" mode. Adding the browser to the Comms list moves all of the
  browser's sound to Comms, not just the call.
- **Sound and picture**: in automated measurements on the development machine, the sound landed
  0 to 15 ms after the picture. No correction is applied; that is well below what people notice.

The separation of the three tracks has been measured with test tones (a program is at least 94 dB
down in a track it does not belong to), but not yet tested in practice in a live call.

### Recording an output device

With *Source* set to **An output**, a track records everything that plays on one Windows output
device, whichever program it comes from. Choose the device in the *Output* list: **Default**
(shown with the current device's name) follows the Windows default output, and below it every
output device is listed by its Windows name. While a track records an output, its app lists
(*Never record* for Game, *Apps* for Comms) are hidden; they come back unchanged when you switch
back. Mic is unchanged, and the two kinds of source can be mixed, for example Game from an
output and Comms from chosen apps.

This is the setting for audio routers (Elgato Wave Link, SteelSeries Sonar, Voicemeeter), where
the game and the voice chat already play on separate virtual outputs: set Game to the output
your game plays on and Comms to the chat output. In Wave Link, for example, that is typically the
output named System for the game and the one named Voice chat for Comms.

Limits you should know:

- **Everything on the output is in the track**: Yoink's own save sound and the editor's playback
  if they play there, and Windows' system sounds too.
- **The Windows volume mixer applies.** The level is the one after each program's volume in the
  mixer, so a program muted there is silent in the track.
- **The same output twice.** If Game and Comms are set to the same output, both tracks hold the
  same sound. Settings warns when that is the case.
- **A physical output that carries a router's monitor mix** (your headphones or speakers, when
  the router plays all its outputs there) has everything in it, voices included.
- **An output that is unplugged or disabled** shows "Output not connected" and its track is
  silent; clips still have three tracks. It is picked up again within a few seconds of coming
  back.
- **Default** follows a change of the Windows default output within about 2 seconds. This is
  covered by unit tests but has not yet been observed on a real machine.

Measured on the development machine, which has seven outputs, among them Wave Link's virtual
ones: every output accepted the recorder's 48 kHz stereo format; a test tone played at -30 dBFS
on an output was recorded at -30.00 dBFS; a tone on a second virtual output was absent (digital
silence) from the track recording the first; and one output feed costs 0.13 % of one core. A
real call through a router has not yet been tested by a person.

## Performance

The recorder is a small native program. While you play, only `yoinkd.exe` runs: the window and
its WebView2 processes exist only while the window is open. The recorder keeps the encoded video
in RAM (nothing goes to disk until you save), encodes on the GPU, runs at below-normal priority,
and asks Windows for low GPU priority by default (**Settings, Performance, GPU priority**: Low or
Normal).

Measured on the development machine only (RTX 4070 Ti, a 3840x2160 240 Hz display, NVIDIA H.264
encoder, 20 Mbps VBR, 30 s replay; averages over 20 s runs of `yoinkd bench`). Other builds were
running on the machine at the time, so read the CPU figures as upper bounds. "Animated" means a
small moving window, so every frame is new; a static desktop costs almost nothing.

| | 1080p60, static desktop | 1080p60, animated | 1440p120, animated | 2160p60, animated |
|---|---|---|---|---|
| CPU, % of one core | 1.3 | 3.1 | 3.8 | 4.5 |
| CPU, % of the whole machine | 0.08 | 0.19 | 0.23 | 0.28 |
| Working set, MiB (buffer nearly empty) | 119 | 122 | 132 | 145 |
| Private bytes, MiB | 156 | 161 | 185 | 256 |
| GPU video-encode engine, % | 16.3 | 11.9 | 41.6 | 46.5 |
| GPU 3D engine, % | 0.07 | 0.64 | 0.85 | 1.72 |
| Encoded fps | 60.0 | 60.0 | 119.9 | 60.0 |
| Frames dropped | 0 | 0 | 2 | 0 |

The buffer comes on top of the working set above: a real game at the default 20 Mbps fills about
75 MB for 30 s, with a hard limit of 142 MB. Native 4K60 at 50 Mbps needs about 190 MB for 30 s.
Settings shows the estimate for your settings. A save took 165 to 185 ms on the same machine.

The effect on a game's frame rate has not yet been measured in a real game.

To see your own numbers:

- **Settings, Performance** shows CPU, memory, buffer use, GPU encode and 3D load, encode time,
  frames per second (encoded, repeated, dropped) and audio gaps, live. The recorder status at the
  top right of the window shows a short version. The recorder only measures CPU and GPU load while
  one of these is on screen.
- From a PowerShell window in the Yoink folder, with the recorder quit first (from the tray, or
  with `.\yoinkd.exe quit`; only one recorder runs at a time):

  ```powershell
  .\yoinkd.exe --console
  ```

  runs the recorder as usual (with its tray icon) and also prints its log and the overhead once
  per second in the console, and

  ```powershell
  .\yoinkd.exe bench --seconds 20 --animate
  ```

  runs the recording pipeline for 20 seconds after a 3 s warm-up and prints averages, 95th
  percentiles and maxima. `--fps`, `--height` (720, 1080, 1440, 2160 or native) and
  `--bitrate-kbps` override your settings for the run.
- `.\yoinkd.exe selftest sync` measures audio/video sync: it flashes a small window in a corner of
  the primary display eight times and plays a click with each flash through the default output,
  records it, and checks the saved clip. It needs FFmpeg next to `yoinkd.exe`, on `PATH`, or named
  by the environment variable `YOINK_FFMPEG` (it does not read the setting). It passes when the
  median offset is under 25 ms; exit code 0 is a pass, 1 a fail, 3 skipped (no FFmpeg).
- `.\yoinkd.exe selftest clip` records and saves a 5 s clip of the primary display, checks its
  structure and deletes it.

## Troubleshooting

### The hotkey does nothing in a game

- **Another program holds the combination.** The tray tooltip and Settings, Hotkey say "In use by
  another app". Choose another combination.
- **The game swallows registered hotkeys.** Set **Settings, Hotkey, Mode** to **Compatibility**.
- **The game runs as administrator.** Windows does not pass key presses to a normal program while
  a program running as administrator is in front, and Yoink does not run as administrator. When
  the detected game is elevated, the tray tooltip says the hotkey may not work. The workaround is
  to run the recorder as administrator too: choose Quit Yoink in the tray menu, then right-click
  `yoinkd.exe` and choose **Run as administrator**. (Start with Windows starts it normally again
  at the next sign-in.) This workaround has not yet been tested in practice.
- **The recorder is not buffering.** It may be paused (tray menu, Buffering), starting, or
  waiting for a game in "Only in games" mode. The notification gives the reason.
- **It worked, but you saw nothing.** Over a game in exclusive fullscreen, no notification is
  shown. Check the clips folder, or turn on Save sound.

### A game is not recognised, or a program is wrongly taken for a game

Use the two lists in **Settings, Recording**:

- **Always a game**: for a game Yoink does not recognise, for example a windowed game installed
  outside the known game-library folders.
- **Never a game**: for a program Yoink wrongly takes for a game, for example a fullscreen
  program that is not a game. "Never" beats "Always".

A window must be in front for about a second before it becomes the current game. Games launched
through real launchers and anti-cheat restarts have not yet been tested in practice; please
report games that are not detected or get a wrong name, with their `.exe` name.

### Clips are named "Desktop"

No game was detected when you saved (and none had closed in the 15 seconds before). See the
previous section. A game on the Never a game list is never detected.

### No sound on a track

- Look at the recorder status in the window (top right) or Settings, Audio: each track shows what
  it is recording ("Counter-Strike 2", "Discord", "Not running") and a level meter.
- Check that the track is turned on in Settings, Audio.
- Check the Windows volume mixer: a muted program is silent in its track.
- **Game**: with **Detected game**, only the game and the programs it started are recorded. If a
  game plays its sound from a separate program, switch the source to **All apps except chat**.
  Check that the game is not on the **Never record** list.
- **Comms**: with **Chosen apps**, the chat program must be on the Comms list. Use `Add app…`
  while it plays sound.
- **A track set to An output**:
  - The status reads "Output not connected": the output is unplugged or disabled. Plug it in or
    enable it in Windows; the track picks it up again within a few seconds.
  - The program plays on a different output than the one chosen. Windows shows which output
    each program uses in Windows Settings, System, Sound, Volume mixer.
  - Nothing plays on the chosen output. Choose the output your game or chat actually uses.
- **Mic**: check the device in Settings, Audio, Mic. A device that is unplugged is shown as "(not
  connected)". Also check the Windows setting in Windows Settings, Privacy & security,
  Microphone: "Let desktop apps access your microphone" must be on.

A track with nothing to record is still in the clip, as silence.

### HDR looks wrong

Clips are always SDR. On an HDR desktop, make sure **Settings, Video, HDR, "Tone-map HDR to SDR"**
is on. By design the brightest part of normal (SDR) content is slightly compressed to leave room
for HDR highlights, so white on an HDR desktop comes out a little below full white. The HDR path
has been checked against a reference calculation but has not yet been tested on an HDR display;
please report what you see, with a clip.

### "FFmpeg not found"

Yoink did not find `ffmpeg.exe` in Settings, next to `yoink.exe`, or on `PATH` (see
[FFmpeg](#ffmpeg)). Point **Settings, General, FFmpeg, Locate…** at `ffmpeg.exe`, or put it next to
`yoink.exe`, or install it so that it is on `PATH`, then choose `Check again` in Settings,
General. An FFmpeg installed while Yoink is running is found this way without restarting
anything.

### The recorder is not running

The window shows "Recorder not running" at the top right, with a `Start recorder` button, and
Settings cannot be changed. The library, editor and export still work. If the recorder does not
start or stops again, look at `yoinkd.log` (below), or quit any running copy and start
`.\yoinkd.exe --console` in PowerShell to see its messages. If the recorder is in an error state,
the status popover in the window shows the message and a `Retry` button.

To stop a running recorder without the tray, for example from a script, run
`.\yoinkd.exe quit [--wait N]` in the Yoink folder. It asks the recorder to shut down and waits up
to N seconds (default 10) for it to go. Exit code 0 means it has gone or none was running, 1 that
it is still running, 2 bad arguments.

Common causes of a recorder that does not run:

- No usable hardware H.264 encoder: the recorder reports that no encoder is available.
- A Windows N edition without the Media Feature Pack: Windows refuses to start `yoinkd.exe` and
  shows a message that `MFPlat.DLL` was not found. Install the Media Feature Pack in Windows
  Settings, System, Optional features, then start Yoink again. (Not observed in practice: the
  development machine has the pack.)

### Logs

Logs are in `%LOCALAPPDATA%\Yoink\logs\`: `yoinkd.log` (the recorder) and `yoink-ui.log` (the
window). Each is limited to 1 MiB, and one older copy (`.old`) is kept. **Settings, About, Open
logs folder** opens the folder. Game window titles are never written to the log.

### The 15 seconds after a game

When a game closes, Yoink still treats it as the current game for 15 seconds: a clip you save then
is named after the game and goes into its folder, and in "Only in games" mode the buffer keeps
running, so you can still save the moment the match ended. After 15 seconds, clips are named
Desktop again, and "Only in games" stops buffering and drops the buffer ("Waiting for a game").

## Privacy

- Yoink makes no network connections and listens on none. There is no telemetry, no update check
  and no account. The recorder and the window talk through a local named pipe that only your own
  user account can open and that refuses connections from other computers.
- Yoink never downloads anything, including FFmpeg. The window's typeface, Allo, is built into
  `yoink.exe`; no font is fetched from the network. The installer makes no network connections
  either.
- What Yoink writes to disk: your clips and exports (where you choose); `settings.json` and the
  saved edits in `%APPDATA%\Yoink\`; logs, thumbnails, waveforms, preview audio and the window's
  WebView2 data in `%LOCALAPPDATA%\Yoink\`; and, while Start with Windows is on, the `Yoink`
  value in `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`. The installer also
  writes the program files to the install folder, a Start menu entry, a desktop shortcut if you
  keep that box ticked, and the entry that lists Yoink under Installed apps.
- Clips contain a small block of metadata: the app name and version, a random clip id, the time,
  the game's name and `.exe` name (if any), and the video settings.
- The buffer exists only in memory. Nothing is written until you save a clip.
- What is on the recorded display is recorded, including notifications and other windows on it.
- A track set to **An output** records whatever plays on that output, from any program: calls,
  videos, notification sounds and anything else you hear on it, not only the game or the chat.

## Known limitations

- **No game-window capture in 0.1.** Yoink records a whole display. Notifications and other
  windows on that display are in the clip, and an alt-tab shows the desktop.
- **The capture does not follow a game to a display on another GPU.** With Display set to Auto,
  the recording follows the game between displays driven by the GPU it started on. A display
  driven by another graphics adapter (for example a laptop's built-in screen on the integrated GPU)
  is not followed; choose that display by name in Settings, Recording, Display to record it.
- **Windows 11 only.** No Windows 10.
- **AMD and Intel GPUs are untested.** There is no software encoder: without a hardware H.264
  encoder the recorder does not record. Windows N editions need the Media Feature Pack.
- **FFmpeg is not included** by default. Without it there are no thumbnails, no audio preview or
  waveforms in the editor, and no export.
- **Clips are SDR.** HDR is tone-mapped to SDR; the HDR path has not been tested on an HDR
  display.
- **Audio from the app sources**: system sounds are not recorded; a program muted in the Windows
  volume mixer is silent in its track; a new program's first moment of sound (up to 2 s) is
  missing in "All apps except chat"; voice chat in a browser cannot be separated from the
  browser's other sound; sound lands 0 to 15 ms after the picture (measured on one machine, not
  corrected).
- **A track that records an output** holds everything on it, Yoink's own save sound, the
  editor's playback and Windows' system sounds included if they play there; the level is the one
  after the Windows volume mixer; Game and Comms on the same output hold the same sound; and a
  physical output that carries a router's monitor mix has everything in it.
- **An output that is not connected** gives a silent track until it comes back. Following a
  change of the Windows default output (with **Default**) has not yet been observed on a real
  machine.
- **No snap-layout popup.** The window draws its own Maximise button, so the snap layouts that
  Windows 11 shows when the pointer rests on a native maximise button do not appear. Win+Z, the
  Win+arrow keys and dragging to a screen edge work.
- **Elevated games**: the hotkey may not work while a game running as administrator is in front,
  unless the recorder also runs as administrator.
- **The default hotkey is taken everywhere**: while the recorder runs in the Standard hotkey mode,
  `Alt+S` saves a clip in every program and no longer reaches the program in front; choose another
  in Settings, Hotkey.
- **No notification over exclusive-fullscreen games** (use the save sound).
- **Clip length**: a clip is up to one second longer than the replay length.
- **Locking and sleep.** While the PC is locked the recorder pauses buffering, and after sleep it
  starts with an empty buffer: what happened before the lock or sleep cannot be saved afterwards.
- **Heavy load.** The recorder runs below normal priority. A program that keeps every CPU core
  busy can cost frames; with GPU priority Low, a GPU at its limit may cost frames too (choose
  Normal in Settings, Performance if clips stutter).
- **Size-targeted exports** have one mixed audio track. Full-quality exports with separate tracks
  play only the Game track in most players and in Discord.
- **Pausing is not remembered**: after the recorder restarts, it buffers again.
- **Settings need the recorder**: without it running, Settings cannot be changed.
- **The window has a dark theme only** in 0.1.
- **The installer is not code-signed** in 0.1, so Windows SmartScreen warns the first time you
  run it.
- **No updater.** Yoink makes no network connections, so it never looks for a new version. To
  update, run a newer installer over the installed one.
- **Not yet tested in practice**: real games and launchers, a live voice call, audio routers
  (with the app sources and with **An output**), exclusive fullscreen, elevated games, two
  monitors, HDR, sleep and lock, unplugged devices, long sessions, the effect on a game's frame
  rate, uploads to Discord, dragging and resizing the window and the look of its border, shadow
  and corners, uninstalling, and installing on a clean machine. See
  `docs/manual-tests.md` in the source repository.

## Building from source

### Prerequisites

- Windows 11, x64.
- Rust, stable channel, through `rustup`. `rust-toolchain.toml` selects the stable channel with
  the `x86_64-pc-windows-msvc` target and the `clippy` and `rustfmt` components. The workspace
  uses edition 2024. (Developed with Rust 1.100.)
- The MSVC build tools and Windows SDK that the `x86_64-pc-windows-msvc` target needs (Visual
  Studio Build Tools with the C++ workload).
- Node.js with npm (developed with Node 26). The UI uses npm and a committed `package-lock.json`.
- Git, and PowerShell 5.1 or later for the scripts.
- FFmpeg on `PATH` for the tests that use it (they are hardware tests, see below), and for using
  the editor and export.

Versions of the main libraries are fixed in `Cargo.toml` (for example `windows` 0.101, `tauri`
2.13) and `apps/ui/package.json` (for example `svelte` 5.61, `vite` 8.4, `@tauri-apps/cli`
2.13).

Every build links the C runtime statically (`.cargo/config.toml`). Do not set the `RUSTFLAGS`
environment variable: it replaces those flags instead of adding to them, and `package.ps1`
refuses to run while it is set.

### Build the recorder

```powershell
cargo build --release -p yoink-daemon
```

The result is `target\release\yoinkd.exe`.

### Build the window

From `apps\ui`:

```powershell
npm ci
```

```powershell
npm run tauri build -- --no-bundle
```

The result is `target\release\yoink.exe`. It must be built this way: a plain `cargo build` of the
`yoink-ui` crate produces a development binary that loads the page from the Vite development
server (`npm run dev`, on `127.0.0.1:1420`) and shows an empty window without it. If the
typeface package `allo-font` is missing, the build and `npm run dev` stop with a message saying so;
`npm ci` fixes it.

### Development builds and profiles

Debug builds use the profile `dev`: their settings, logs and clips live in `%APPDATA%\Yoink-dev`,
`%LOCALAPPDATA%\Yoink-dev` and `%USERPROFILE%\Videos\Yoink-dev`, apart from an installed copy.
`YOINK_PROFILE` selects another profile and `YOINK_DATA_DIR` moves all data folders (the tests use
it). Start with Windows only ever touches the Run key for the `default` profile without
`YOINK_DATA_DIR`.

### Run the checks

The gate, which must pass before a change is merged:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

It runs, in order and stopping at the first failure: the licence-header check
(`scripts\check-headers.ps1`), `cargo fmt --all --check`, `npm ci` in `apps\ui` if `node_modules`
is missing or older than `package-lock.json`, `npm run check` (svelte-check, the TypeScript check
and the UI's unit tests),
`npm run build`, `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace`.

### Hardware tests

Tests that need the GPU, audio devices, a desktop session or FFmpeg are marked
`#[ignore = "hardware"]`. Run them with the gate:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1 -Hardware
```

or on their own with `cargo test --workspace -- --ignored`.

They use your desktop. They run recorders under a test profile with a temporary data folder, and
each shows a tray icon while it runs; they put a small topmost window in a corner of the primary
display, show a save notification, send two F24 key presses, play short tones and clicks through
your audio devices, and some show colour patches on the screen. Do not run them while you play
a game. They also need a quiet machine: the tests that assert zero dropped frames, the bench
figures and the frame rate of saved clips fail when other work keeps every core busy. A dialog
that dims the desktop (such as a Windows Security prompt) makes the colour tests fail.

The tests of output recording (`hw_endpoint_*` in the audio crate, and
`device_mode::hw_device_mode_tracks` in the recorder's suite) play a quiet test tone (-30 dBFS,
up to 2 seconds) on your default output; `hw_endpoint_isolation` plays one on a second output
instead, when you have one. The recorder's test records the default output for a few seconds
into a clip in its temporary data folder, which is deleted at the end. Only levels are printed;
no system setting is changed.

Recording an output records everything played on it, so these tests do not assume silence. They
measure the other sound on the output (around the tone's frequency while the tone plays, and at
its frequency before and after it) and widen the level tolerance by exactly the largest error
sound of that level can cause; the other output passes isolation if it reads the required number
of dB below the tone, or no more than 3 dB above its own sound. A check that cannot mean anything
under the sound that is playing is tried up to three times, then prints a line starting with
`SKIPPED` that names the check and the level, and does not fail. A wrong level, a missing tone or
a real leak still fail. `hw_endpoint_default_level_other_sound` plays its own quiet sound with
the tone (well below it, 2 seconds) to exercise this. For the full strength of these tests, pause
what is playing while they run: then no check is skipped because of other sound (manual test
M-102 in `docs/manual-tests.md`).

### Smoke test of the real window

```powershell
node scripts/smoke-window.mjs --dir <folder that holds yoink.exe and yoinkd.exe>
```

runs the real window against the real recorder and drives its page through the WebView2
debugging port. It needs Node 22 or later. It uses the test profile `smoke` and a new data
folder in the temporary directory, which is deleted at the end (`--keep` keeps it); `--port`
chooses the debugging port (default 9339). It runs twice: once with the recorder already
running before the window starts (the frameless window and its top bar, the window controls,
status, typeface, settings, and a clip through the library, the editor and an export), and once
with the window starting the recorder itself and closed with its own Close button. The clip is
made up by FFmpeg (next to the programs or on `PATH`; without it, the clip steps are skipped), so
nothing of your screen is written. It shows a window for about a minute, takes no screenshot,
sends no input to the system, never touches an installed copy, and ends with `SMOKE PASSED` (exit
code 0) or `SMOKE FAILED` (1). It refuses to start while a program from that folder is running.

The window opens the debugging port only when the environment variable
`YOINK_TEST_WEBVIEW_PORT` is set **and** the profile is not the default one, so Yoink as you
normally run it never opens it.

### Make a package

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
```

This checks the licence headers, builds both programs in release mode (`cargo build --release
--locked -p yoink-daemon` and `npm run tauri -- build --no-bundle --ci -- --locked`, with `npm ci`
first when `node_modules` is missing or older than `package-lock.json`), generates
`THIRD_PARTY_LICENSES.txt` with `scripts\licenses.mjs`, checks that both executables are x64 and
import no C runtime DLL, stages `dist\Yoink-<version>-win-x64\` and zips it. It never downloads
anything, never starts `yoink.exe`, never runs the installer, and warns when the working tree has
uncommitted changes. Options:

| Option | Effect |
|---|---|
| `-OutDir <dir>` | Output folder (default `dist`, relative to the repository root) |
| `-SkipBuild` | Use the binaries already in the cargo target folder |
| `-Ffmpeg <path>` | Include this `ffmpeg.exe`, with `FFMPEG-LICENSE.txt` (see [FFmpeg](#ffmpeg)), in the folder and the installer |
| `-Installer` | Also build the per-user installer, `dist\Yoink-<version>-win-x64-setup.exe`, from the same binaries and licence bundle as the portable folder |
| `-NoZip` | Stage the folder only |
| `-SmokeTest` | Run the staged `yoinkd.exe selftest clip` under a test profile and a temporary data folder |
| `-VerifyOnly <exe>` | Only check that an executable is x64 and imports no C runtime DLL; builds nothing |

`THIRD_PARTY_LICENSES.txt` lists every crate and npm package that goes into the two programs, with
licence texts, and the build fails if one has a licence outside the allow-list of permissive
licences or if `THIRD_PARTY_NOTICES` does not list a direct dependency with its current version.

The script writes `dist\SHA256SUMS.txt` with the SHA-256 of the zip and, with `-Installer`, of
the installer. The installer is made by the Tauri bundler with NSIS, using the overlay
`apps\ui\src-tauri\tauri.installer.conf.json` and the hooks in `apps\ui\src-tauri\installer\`.
The bundler keeps NSIS in its own cache (`%LOCALAPPDATA%\tauri`) and fetches it the first time on
a machine that has never built a Tauri installer; the script itself downloads nothing.

## Project layout

| Path | Contents |
|---|---|
| `crates/yoink-media` | Time base, shared packet types, H.264 bitstream utilities, the replay ring buffer |
| `crates/yoink-mp4` | The MP4 writer (index first) and a minimal reader |
| `crates/yoink-proto` | Settings schema, IPC messages, status types, hotkey parsing, paths, clip metadata |
| `crates/yoink-win` | Windows glue: clock, timer, COM and Media Foundation guards, D3D11 device, process table, performance helpers |
| `crates/yoink-capture` | Windows Graphics Capture source, HDR tone-mapping, conversion to NV12 |
| `crates/yoink-encode` | Hardware H.264 encoder through Media Foundation, AAC encoder |
| `crates/yoink-audio` | Process-loopback, output-device (endpoint-loopback) and microphone capture, routing to the three tracks, mixing |
| `crates/yoink-export` | Runs FFmpeg: detection, export planning and running, thumbnails, waveforms |
| `crates/yoink-game` | Foreground window probe, game classifier, current-game tracker |
| `crates/yoink-shell` | Tray icon and menu, save notification and sound, keyboard-hook hotkey |
| `crates/yoink-daemon` | `yoinkd.exe`: the recorder, IPC server, self-tests and bench |
| `apps/ui` | `yoink.exe`: the Tauri 2 window, Svelte 5 and TypeScript in `src/` (design tokens in `src/styles/`), the Rust side in `src-tauri/` |
| `apps/ui/src-tauri/installer`, `tauri.installer.conf.json` | The installer's hooks and the bundle settings used only for the installer build |
| `docs` | Architecture, decisions, UI specification, research notes, manual tests, build plan, and in `docs/design` the drawings of the mark, the buddy and the app icon |
| `scripts` | The gate, the licence-header check, packaging, the licence bundle, the FFmpeg fetch, the smoke test of the real window |

The design is described in [docs/architecture.md](docs/architecture.md), the reasons behind it in
[docs/decisions.md](docs/decisions.md), and the window in [docs/ui-spec.md](docs/ui-spec.md).

## Contributing

- `scripts\check.ps1` must pass. Changes that touch capture, encoding, audio or the recorder should
  also run the hardware tests on a real machine.
- Every source file starts with the two licence lines, in the comment syntax of the language:

  ```rust
  // SPDX-License-Identifier: Apache-2.0
  // Copyright 2026 Abdeen Industries
  ```

  Every `Cargo.toml` and `package.json` carries the licence `Apache-2.0`. The gate checks both.
- Decisions that are not obvious go into [docs/decisions.md](docs/decisions.md) as a new entry,
  and [docs/architecture.md](docs/architecture.md) is updated in the same change.
- A new third-party dependency needs a reason and an entry in
  [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES); only permissive licences can be shipped.
- No code is copied from GPL projects, or from any of the clippers studied for the design: they
  informed the ideas only.
- Every `unsafe` block carries a `// SAFETY:` comment.

## Acknowledgements

The design learned from studying the source code of other open-source game clippers: clip,
backtrack, captail, Rewind, LeanClip, vidyaclips, discord-clip, clippiboy and ReplayCapture. They
contributed ideas and lessons about what breaks; no code from any of them is in Yoink. What came
from where is in [docs/research-notes.md](docs/research-notes.md), and the projects are listed in
full in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

Yoink is built with [windows-rs](https://github.com/microsoft/windows-rs), Tauri, Svelte, Vite,
TypeScript, serde, tokio, log, thiserror and anyhow. The window runs on the
[Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) runtime, and
editing and export use [FFmpeg](https://ffmpeg.org/) as a separate program.

The window's typeface is [Allo](https://github.com/joshpuckett/allo) by Josh Puckett, under the
SIL Open Font License 1.1, built into `yoink.exe` unmodified.

## Licence

Yoink is licensed under the Apache License, Version 2.0. Copyright 2026 Abdeen Industries. See
`LICENSE` and `NOTICE`.

Third-party components are listed in `THIRD_PARTY_NOTICES`. Every package also contains
`THIRD_PARTY_LICENSES.txt`, with every third-party package compiled into Yoink and its licence
text. The licence text of the WebView2 SDK loader inside `yoink.exe` is not yet in the repository;
until it is, that file says where the text is published and the package's `BUILD-INFO.txt` reads
"Licences: incomplete".

FFmpeg is not covered by Yoink's licence. A package that includes `ffmpeg.exe` also contains
`FFMPEG-LICENSE.txt`, which names that build's licence (GPL for builds with libx264) and where to
get its source code.
