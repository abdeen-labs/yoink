# Changelog

All notable user-facing changes to Yoink, newest first. Follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Each release section doubles as the GitHub release notes, the in-app update notes, and **What's
new** in **Settings → About**. See [AGENTS.md](AGENTS.md#changelog-and-releases) for release
instructions.

## [Unreleased]

## [0.10.0] - 2027-01-01

### Added

- **Cropping:** Press `C` in the editor or click the crop button to crop the video freely or lock to
  a `16:9`, `9:16`, `1:1`, or `4:5` aspect ratio. Crops save alongside your other edits and apply to
  shares and exports.
- **Save cropped clips:** Click **Save…** (`Ctrl+S`) to save a crop (alone or with a trim) as a new
  clip or overwrite the original. Overwriting permanently deletes areas outside the crop. Saving a
  crop re-encodes the video using FFmpeg; saving a trim alone remains instant and lossless.

### Fixed

- Sharing only the Yoink window in a Discord call now includes clip audio during playback.

## [0.9.0] - 2026-12-29

### Added

- **Only what's new** toggle in **Settings → Recording**: starts each saved clip where the previous
  one ended instead of recording overlapping footage. Off by default.
- **Lossless trim saving:** Click **Save…** in the editor (or press `Ctrl+S`) to save the trimmed
  section as a new clip or overwrite the original file directly—without re-encoding. Overwriting
  permanently deletes the trimmed-out sections.

### Changed

- Rewrote UI text, error messages, and documentation for clarity and consistency.

## [0.8.1] - 2026-12-26

### Changed

- **Space always plays and pauses** in the editor, whatever you clicked last. It used to press that
  button again. It is still a space where you type a name.
- The other keys go to the editor too after you use a button or a volume slider with the mouse, so
  the arrow keys step through frames again. Enter in a volume field takes the number and lets go of
  the field.
- The window behaves less like a web page: a right-click no longer opens a browser menu with Reload
  and Print, F5, Ctrl+R and Ctrl+P do nothing, and Space no longer scrolls your clips.

### Fixed

- A white outline no longer appears around the timeline, or around a button you clicked, when you
  press a key. It shows only while you move through the window with the keyboard.

## [0.8.0] - 2026-12-26

### Added

- **A hotkey for your clips folder.** Set one in Settings, Recording, **Clips folder hotkey**, and
  it opens the folder from anywhere. There is none until you set it.

## [0.7.1] - 2026-12-26

### Changed

- The libraries Yoink is built with are updated to their latest versions. Yoink looks and works the
  same as before.

## [0.7.0] - 2026-12-23

### Added

- **Share.** Send a clip to a friend without exporting it. **Share** makes a copy small enough
  for Discord, with the trim and the track volumes you set, and puts it on the clipboard: press
  Ctrl+V in your chat. Nothing is added to your exports folder, and Yoink removes the copy after a
  day. It is on every clip when you point at it, in the menu of a right-click, in the bar for
  selected clips and in the editor.
- **Share size.** Settings, Clips and sharing has the size that Share aims for, 20 MB to start
  with. After sharing you can pick another size for that clip in the bar.
- **Drag to select.** Drag a box over clips in the library to select them.
- **Quality.** Settings, Video starts with a choice of qualities from Small to Best. One click sets
  the resolution, the frame rate and the bitrate together.

### Changed

- **Friendlier Settings.** Settings shows one topic at a time instead of one long page, each with its
  own icon and color, and every setting says in plain words what it does. What belongs together
  stands together: the hotkey, the notification and the save sound are in Recording, the game lists
  have their own page, Games, and your folders are in Clips and sharing. The finer video settings are
  in a card of their own, Fine-tuning. Every setting is still there, and the search still finds all
  of them.
- **A click opens a clip.** One click on a clip in the library opens it in the editor and no longer
  selects it. To select, use the round check, drag a box, or hold Ctrl or Shift while you click:
  each click then adds or takes out just that clip.
- The bar at the bottom of the library appears as soon as one clip is selected, and leaves as
  smoothly as it comes.
- **Show in folder** is a folder button without words in the editor and in the bar.

## [0.6.0] - 2026-12-20

### Added

- **Selecting several clips.** Every clip in the library has a round check at the top right, and
  every day has one beside its name that selects the whole day. With several clips selected, a
  bar at the bottom of the library shows how many and how large they are, and exports, copies,
  shows in folder or deletes them all at once. Right-clicking one of them offers the same for
  all of them.
- **Exporting several clips.** Pick one size for all the selected clips. Each clip is exported
  with the trim and the track volumes set for it in the editor, one after another, and the
  files can go to the clipboard together. If a clip cannot be exported, the others still are,
  and **What went wrong** says why.

### Changed

- **License.** Yoink is now under the Mozilla Public License 2.0 instead of the Apache License 2.0.
  It is still free and open source.

## [0.5.0] - 2026-12-19

### Changed

- **What's new** opens as a card over the window, from the notice after an update and from
  **Settings, About**, and no longer unfolds inside Settings.

### Fixed

- **Editor.** The sound no longer repeats a split second when you jump to another place while a
  clip is playing, or when you press Play. It now starts together with the picture.
- **Game names.** Clips of games built on the LÖVE engine, such as Balatro, are named after the
  game. They were named after the engine ("LÖVE 11.5").
- **Games in real fullscreen.** Some games in exclusive fullscreen take the display for
  themselves and send their picture straight to it, around Windows. Yoink used to make their
  mouse pointer disappear there, and their clips showed a frozen picture. Now Yoink lets go of
  the screen by itself while such a game has the display, and records sound only: the status
  reads **Sound only**, and clips saved meanwhile are marked **Frozen picture**. Yoink takes the
  screen back when the game gives the display up. **How to fix** opens a card with what to try:
  from the recorder status, from such a clip in the editor, and from **Settings, Recording,
  Fullscreen games**.

## [0.4.0] - 2026-12-19

### Changed

- **A simpler Game track.** In **Settings, Audio**, the Game track's source is now **All apps
  except Comms** (the default) or **An output**. **Detected game** is gone: it recorded nearly
  the same thing. Your setting moves over by itself, and a game started from Discord still goes
  on Game.
- **Never record starts empty.** Audio routers such as Wave Link, Sonar and Voicemeeter are
  always skipped without being on the list, so their names no longer fill it. Apps you added
  yourself stay.

## [0.3.0] - 2026-12-18

### Added

- **Search in Settings.** Type a word such as "bitrate", "mic" or "Glint" in the new search
  field to see only the settings that match. **Ctrl+F** jumps to it.

### Changed

- **A new look.** Yoink is now a little flying saucer that beams up the moment you just
  yoinked: the app icon, the character in the window, the mark at the top left, the notification
  and the tray icon. In the tray the saucer's beam is on while Yoink records, and off, with the
  saucer gray, while recording is paused.

## [0.2.0] - 2026-12-18

### Added

- **Updates from inside Yoink.** The window now checks once a day whether a newer version
  exists. When there is one, an **Update** button appears at the top, shows what is new, and
  installs it in place: your settings, saved edits and clips are kept, and the recorder comes
  back on its own. A portable copy is told about the new version and sent to the download page.
  Turn the check off under **Settings, General, Check for updates**.
- **What's new.** **Settings, About** shows what changed in the version you are running, and
  Yoink tells you once after it has been updated.

### Changed

- Plainer words in the window and the tray menu: the recorder is **Recording**, the memory it
  uses is the **Replay memory**, and the setting for when it runs is **When to record**. Nothing
  about how it works changed.

## [0.1.0] - 2026-12-18

The first release.

### Added

- Instant replay: the last 5 to 600 seconds of a display, saved as an MP4 with one hotkey.
- Three separate audio tracks in every clip: Game, Comms and Mic.
- Game detection: clips are named after the game and sorted into a folder per game.
- The clip library, with thumbnails, search and a filter by game.
- The editor: trim, and a gain, mute and solo for each audio track.
- Export to a file size, such as 10 MB for Discord.
- An installer for the current user, and a portable zip. Both include FFmpeg.

[Unreleased]: https://github.com/abdeen-labs/yoink/compare/v0.10.0...HEAD
[0.10.0]: https://github.com/abdeen-labs/yoink/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/abdeen-labs/yoink/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/abdeen-labs/yoink/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/abdeen-labs/yoink/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/abdeen-labs/yoink/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/abdeen-labs/yoink/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/abdeen-labs/yoink/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/abdeen-labs/yoink/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/abdeen-labs/yoink/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/abdeen-labs/yoink/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/abdeen-labs/yoink/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/abdeen-labs/yoink/releases/tag/v0.1.0
