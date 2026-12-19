// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The display name of a game.

/// Maximum length of a display name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// Used when every source is empty (an unknown exe with no title and no description).
pub const UNKNOWN_GAME_NAME: &str = "Game";

/// `FileDescription` values that name a runtime or engine shared by many games rather than the
/// game (Minecraft Java runs in `javaw.exe`, described as "OpenJDK Platform binary"; Balatro's
/// program is the LÖVE engine with the game attached, described as "LÖVE 11.5"). Such a
/// description is treated as absent, with or without a version number after it. Lower-case,
/// sorted (byte order), no duplicates; compared case-insensitively with the trimmed description.
pub const GENERIC_DESCRIPTIONS: &[&str] = &[
    "bootstrappackagedgame",
    "electron",
    "godot engine",
    "java(tm) platform se binary",
    "löve",
    "openjdk platform binary",
    "python",
    "ue4game",
    "ue5game",
    "unity player",
    "unreal engine",
    "unrealengine",
    "unrealgame",
];

/// True when `description` (trimmed, any case) is one of [`GENERIC_DESCRIPTIONS`], alone or
/// followed by a version number ("LÖVE 11.5", "Python 3.12").
pub fn is_generic_description(description: &str) -> bool {
    let d = description.trim().to_lowercase();
    GENERIC_DESCRIPTIONS.iter().any(|g| {
        d.strip_prefix(g)
            .is_some_and(|rest| rest.is_empty() || is_version(rest))
    })
}

/// A space, then a version number: digits and dots, starting with a digit (" 11.5").
fn is_version(rest: &str) -> bool {
    rest.strip_prefix(' ').is_some_and(|v| {
        v.starts_with(|c: char| c.is_ascii_digit())
            && v.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

/// Display name rule: FileDescription (unless generic, see [`GENERIC_DESCRIPTIONS`]), else
/// window title, else exe stem; trimmed, control characters removed, at most 64 characters.
/// Never empty: when all three are empty after cleaning, [`UNKNOWN_GAME_NAME`]. Pure.
pub fn display_name(file_description: Option<&str>, title: &str, exe: &str) -> String {
    let stem = exe_stem(exe);
    let description = file_description
        .filter(|d| !is_generic_description(d))
        .unwrap_or("");
    [description, title, stem]
        .into_iter()
        .map(clean)
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| UNKNOWN_GAME_NAME.to_owned())
}

/// The file name without its last extension (`"cs2.exe"` -> `"cs2"`, `"a.b.exe"` -> `"a.b"`).
fn exe_stem(exe: &str) -> &str {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// Control characters removed, whitespace runs kept as they are, trimmed, capped at
/// [`MAX_NAME_CHARS`] characters, trimmed again.
fn clean(s: &str) -> String {
    let mut out: String = s
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let trimmed = out.trim();
    if trimmed.len() != out.len() {
        out = trimmed.to_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_first() {
        assert_eq!(
            display_name(
                Some("Counter-Strike 2"),
                "Counter-Strike 2 window",
                "cs2.exe"
            ),
            "Counter-Strike 2"
        );
    }

    #[test]
    fn title_when_no_description() {
        assert_eq!(display_name(None, "Hades II", "hades2.exe"), "Hades II");
        assert_eq!(
            display_name(Some("   "), "Hades II", "hades2.exe"),
            "Hades II"
        );
        assert_eq!(
            display_name(Some("\u{7}\t"), "Hades II", "hades2.exe"),
            "Hades II"
        );
    }

    #[test]
    fn stem_when_no_description_and_no_title() {
        assert_eq!(display_name(None, "", "eldenring.exe"), "eldenring");
        assert_eq!(display_name(None, " \r\n", "My.Game.EXE"), "My.Game");
        assert_eq!(display_name(None, "", "noext"), "noext");
        assert_eq!(display_name(None, "", r"C:\x\cs2.exe"), "cs2");
        assert_eq!(display_name(None, "", ".exe"), ".exe");
    }

    #[test]
    fn generic_description_falls_through() {
        // Minecraft (Java edition).
        assert_eq!(
            display_name(
                Some("OpenJDK Platform binary"),
                "Minecraft 1.21.4",
                "javaw.exe"
            ),
            "Minecraft 1.21.4"
        );
        // Case and outer spaces do not matter.
        assert_eq!(
            display_name(Some("  UNITY PLAYER "), "My Game", "mygame.exe"),
            "My Game"
        );
        // Generic description and no title: the exe stem.
        assert_eq!(
            display_name(Some("Java(TM) Platform SE binary"), "", "javaw.exe"),
            "javaw"
        );
        assert_eq!(
            display_name(Some("UnrealGame"), " ", "Hero-Win64-Shipping.exe"),
            "Hero-Win64-Shipping"
        );
        // An engine's name with its version: Balatro is the LÖVE engine with the game attached.
        assert_eq!(
            display_name(Some("LÖVE 11.5"), "Balatro", "Balatro.exe"),
            "Balatro"
        );
        assert_eq!(
            display_name(Some("löve 12.0"), "", "Balatro.exe"),
            "Balatro"
        );
        assert_eq!(display_name(Some("LÖVE"), "Balatro", "x.exe"), "Balatro");
        assert_eq!(
            display_name(Some("Python 3.12"), "My Game", "python.exe"),
            "My Game"
        );
        // Only a version number makes it the engine: a name that goes on is a game's.
        assert_eq!(
            display_name(Some("LÖVE Letters"), "title", "x.exe"),
            "LÖVE Letters"
        );
        assert_eq!(
            display_name(Some("Electron 2 Dash"), "title", "x.exe"),
            "Electron 2 Dash"
        );
        assert_eq!(
            display_name(Some("Python 3D"), "title", "x.exe"),
            "Python 3D"
        );
        // A normal description is unchanged, also one that merely contains a generic word.
        assert_eq!(
            display_name(Some("Hades II"), "title", "hades2.exe"),
            "Hades II"
        );
        assert_eq!(
            display_name(Some("Electron Dash"), "title", "x.exe"),
            "Electron Dash"
        );
    }

    #[test]
    fn generic_list_is_well_formed() {
        for g in GENERIC_DESCRIPTIONS {
            assert_eq!(*g, g.to_lowercase(), "{g}");
            assert_eq!(g.trim(), *g, "{g}");
            assert!(!g.is_empty());
            assert!(is_generic_description(&g.to_uppercase()));
        }
        for pair in GENERIC_DESCRIPTIONS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "not sorted or duplicate: {} {}",
                pair[0],
                pair[1]
            );
        }
        for required in [
            "bootstrappackagedgame",
            "electron",
            "java(tm) platform se binary",
            "löve",
            "openjdk platform binary",
            "ue4game",
            "ue5game",
            "unity player",
            "unreal engine",
            "unrealengine",
            "unrealgame",
        ] {
            assert!(GENERIC_DESCRIPTIONS.contains(&required), "{required}");
        }
    }

    #[test]
    fn never_empty() {
        assert_eq!(display_name(None, "", ""), UNKNOWN_GAME_NAME);
        assert_eq!(display_name(Some(""), "\0", "  "), UNKNOWN_GAME_NAME);
    }

    #[test]
    fn trimming_and_control_characters() {
        assert_eq!(display_name(Some("  Doom  "), "", ""), "Doom");
        assert_eq!(
            display_name(Some("Doom\u{0}\u{1b}[31m Eternal\r\n"), "", ""),
            "Doom[31m Eternal"
        );
        assert_eq!(display_name(Some("\u{85}Halo\u{9f}"), "", ""), "Halo");
        // Inner whitespace is kept.
        assert_eq!(display_name(Some("Half  Life"), "", ""), "Half  Life");
    }

    #[test]
    fn length_cap() {
        let long = "a".repeat(200);
        assert_eq!(display_name(Some(&long), "", "").chars().count(), 64);
        let multi = "é".repeat(100);
        let n = display_name(Some(&multi), "", "");
        assert_eq!(n.chars().count(), 64);
        assert!(n.chars().all(|c| c == 'é'));
        // A space at the cut is trimmed.
        let spaced = format!("{} tail", "b".repeat(63));
        assert_eq!(display_name(Some(&spaced), "", ""), "b".repeat(63));
        // Exactly 64 stays.
        let exact = "c".repeat(64);
        assert_eq!(display_name(Some(&exact), "", ""), exact);
    }
}
