// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hotkey parsing, validation and canonical formatting.
//!
//! The canonical text form is `Ctrl+Alt+Shift+Win+Key` (modifiers in that order, only the ones
//! held), for example `Alt+F8` or `Ctrl+Shift+F9`. Parsing is case-insensitive, tolerates spaces
//! around `+`, and also accepts browser `KeyboardEvent.code` names (`KeyA`, `Digit1`, `ArrowUp`)
//! so the UI can pass a captured key straight through.

use std::fmt;
use std::str::FromStr;

/// Modifier keys held with a hotkey.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    /// Either Ctrl key.
    pub ctrl: bool,
    /// Either Alt key.
    pub alt: bool,
    /// Either Shift key.
    pub shift: bool,
    /// Either Windows key.
    pub win: bool,
}

/// A validated hotkey: modifiers plus one Windows virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    /// Modifiers that must be held.
    pub mods: Modifiers,
    /// Windows virtual-key code of the non-modifier key (`VK_*`).
    pub vk: u32,
}

/// Why a hotkey string was rejected. The messages are meant for users.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyError {
    /// The string is empty or only whitespace.
    #[error("The hotkey is empty.")]
    Empty,
    /// A `+` with nothing on one side, such as `Alt+` or `Ctrl++F8`.
    #[error("The hotkey has an empty part; check the + signs.")]
    EmptyPart,
    /// A part that is neither a modifier nor a known key.
    #[error("\"{0}\" is not a key Yoink knows.")]
    UnknownKey(String),
    /// Only modifiers, no key.
    #[error("The hotkey needs a key besides Ctrl, Alt, Shift and Win.")]
    NoKey,
    /// More than one non-modifier key.
    #[error("The hotkey can have only one key besides the modifiers ({0} and {1} were given).")]
    TooManyKeys(&'static str, &'static str),
    /// Escape is reserved for cancelling.
    #[error("Escape cannot be used as a hotkey.")]
    Escape,
    /// The key needs Ctrl, Alt or Win with it.
    #[error("{0} needs Ctrl, Alt or Win with it (Shift alone is not enough).")]
    NeedsModifier(&'static str),
    /// A virtual-key code that is not in the list of bindable keys.
    #[error("Virtual-key code {0:#04x} is not a key Yoink supports.")]
    UnsupportedVk(u32),
}

/// Every bindable key: canonical name and virtual-key code.
const KEYS: &[(&str, u32)] = &[
    ("A", 0x41),
    ("B", 0x42),
    ("C", 0x43),
    ("D", 0x44),
    ("E", 0x45),
    ("F", 0x46),
    ("G", 0x47),
    ("H", 0x48),
    ("I", 0x49),
    ("J", 0x4A),
    ("K", 0x4B),
    ("L", 0x4C),
    ("M", 0x4D),
    ("N", 0x4E),
    ("O", 0x4F),
    ("P", 0x50),
    ("Q", 0x51),
    ("R", 0x52),
    ("S", 0x53),
    ("T", 0x54),
    ("U", 0x55),
    ("V", 0x56),
    ("W", 0x57),
    ("X", 0x58),
    ("Y", 0x59),
    ("Z", 0x5A),
    ("0", 0x30),
    ("1", 0x31),
    ("2", 0x32),
    ("3", 0x33),
    ("4", 0x34),
    ("5", 0x35),
    ("6", 0x36),
    ("7", 0x37),
    ("8", 0x38),
    ("9", 0x39),
    ("F1", 0x70),
    ("F2", 0x71),
    ("F3", 0x72),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
    ("F7", 0x76),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    ("F13", 0x7C),
    ("F14", 0x7D),
    ("F15", 0x7E),
    ("F16", 0x7F),
    ("F17", 0x80),
    ("F18", 0x81),
    ("F19", 0x82),
    ("F20", 0x83),
    ("F21", 0x84),
    ("F22", 0x85),
    ("F23", 0x86),
    ("F24", 0x87),
    ("Space", 0x20),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Backspace", 0x08),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Up", 0x26),
    ("Down", 0x28),
    ("Left", 0x25),
    ("Right", 0x27),
    ("PrintScreen", 0x2C),
    ("ScrollLock", 0x91),
    ("Pause", 0x13),
    ("Numpad0", 0x60),
    ("Numpad1", 0x61),
    ("Numpad2", 0x62),
    ("Numpad3", 0x63),
    ("Numpad4", 0x64),
    ("Numpad5", 0x65),
    ("Numpad6", 0x66),
    ("Numpad7", 0x67),
    ("Numpad8", 0x68),
    ("Numpad9", 0x69),
    ("NumpadMultiply", 0x6A),
    ("NumpadAdd", 0x6B),
    ("NumpadSubtract", 0x6D),
    ("NumpadDecimal", 0x6E),
    ("NumpadDivide", 0x6F),
    ("Semicolon", 0xBA),
    ("Equal", 0xBB),
    ("Comma", 0xBC),
    ("Minus", 0xBD),
    ("Period", 0xBE),
    ("Slash", 0xBF),
    ("Backquote", 0xC0),
    ("BracketLeft", 0xDB),
    ("Backslash", 0xDC),
    ("BracketRight", 0xDD),
    ("Quote", 0xDE),
];

/// `MOD_ALT` for `RegisterHotKey`.
pub const MOD_ALT: u32 = 0x1;
/// `MOD_CONTROL` for `RegisterHotKey`.
pub const MOD_CONTROL: u32 = 0x2;
/// `MOD_SHIFT` for `RegisterHotKey`.
pub const MOD_SHIFT: u32 = 0x4;
/// `MOD_WIN` for `RegisterHotKey`.
pub const MOD_WIN: u32 = 0x8;

/// Names of every bindable key in canonical spelling, for building pickers and tests.
pub fn key_names() -> impl Iterator<Item = &'static str> {
    KEYS.iter().map(|&(name, _)| name)
}

/// Canonical name of a bindable virtual-key code, or `None` if it is not bindable.
pub fn vk_name(vk: u32) -> Option<&'static str> {
    KEYS.iter().find(|&&(_, v)| v == vk).map(|&(name, _)| name)
}

fn lookup_key(name: &str) -> Option<(&'static str, u32)> {
    KEYS.iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .copied()
}

/// Resolves a key name, including the browser `KeyboardEvent.code` aliases.
fn parse_key(token: &str) -> Option<(&'static str, u32)> {
    if let Some(found) = lookup_key(token) {
        return Some(found);
    }
    let lower_prefix = |prefix: &str| {
        token.len() > prefix.len()
            && token.is_char_boundary(prefix.len())
            && token[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    if lower_prefix("key") {
        let rest = &token[3..];
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_alphabetic() {
            return lookup_key(rest);
        }
    } else if lower_prefix("digit") {
        let rest = &token[5..];
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
            return lookup_key(rest);
        }
    } else if lower_prefix("arrow") {
        let rest = &token[5..];
        if ["up", "down", "left", "right"]
            .iter()
            .any(|d| d.eq_ignore_ascii_case(rest))
        {
            return lookup_key(rest);
        }
    }
    None
}

/// Keys that may be bound without Ctrl, Alt or Win.
fn standalone_ok(vk: u32) -> bool {
    matches!(vk,
        0x70..=0x87          // F1..F24
        | 0x2C | 0x91 | 0x13 // PrintScreen, ScrollLock, Pause
        | 0x2D | 0x24 | 0x23 | 0x21 | 0x22 // Insert, Home, End, PageUp, PageDown
        | 0x60..=0x6B | 0x6D..=0x6F // numpad
    )
}

impl Hotkey {
    /// Parses and validates a hotkey such as `"Alt+F8"`, `"ctrl + shift + f9"` or `"Alt+KeyC"`.
    pub fn parse(s: &str) -> Result<Hotkey, HotkeyError> {
        if s.trim().is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut mods = Modifiers::default();
        let mut key: Option<(&'static str, u32)> = None;
        for raw in s.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(HotkeyError::EmptyPart);
            }
            let t = |n: &str| token.eq_ignore_ascii_case(n);
            if t("ctrl") || t("control") {
                mods.ctrl = true;
            } else if t("alt") {
                mods.alt = true;
            } else if t("shift") {
                mods.shift = true;
            } else if t("win") || t("super") || t("meta") || t("cmd") {
                mods.win = true;
            } else if t("escape") || t("esc") {
                return Err(HotkeyError::Escape);
            } else {
                let found =
                    parse_key(token).ok_or_else(|| HotkeyError::UnknownKey(token.to_owned()))?;
                if let Some(first) = key {
                    return Err(HotkeyError::TooManyKeys(first.0, found.0));
                }
                key = Some(found);
            }
        }
        let (_, vk) = key.ok_or(HotkeyError::NoKey)?;
        let hk = Hotkey { mods, vk };
        hk.validate()?;
        Ok(hk)
    }

    /// Checks the validity rules on an already-built hotkey: the key must be bindable, and keys
    /// other than F1..F24, PrintScreen, ScrollLock, Pause, Insert, Home, End, PageUp, PageDown and
    /// the numpad keys need Ctrl, Alt or Win.
    pub fn validate(&self) -> Result<(), HotkeyError> {
        let name = vk_name(self.vk).ok_or(HotkeyError::UnsupportedVk(self.vk))?;
        if !(self.mods.ctrl || self.mods.alt || self.mods.win) && !standalone_ok(self.vk) {
            return Err(HotkeyError::NeedsModifier(name));
        }
        Ok(())
    }

    /// Modifier flags for `RegisterHotKey`: `MOD_ALT` 1, `MOD_CONTROL` 2, `MOD_SHIFT` 4,
    /// `MOD_WIN` 8. `MOD_NOREPEAT` is not included; the daemon adds it.
    pub fn register_modifiers(&self) -> u32 {
        let m = self.mods;
        (if m.alt { MOD_ALT } else { 0 })
            | (if m.ctrl { MOD_CONTROL } else { 0 })
            | (if m.shift { MOD_SHIFT } else { 0 })
            | (if m.win { MOD_WIN } else { 0 })
    }

    /// Canonical name of the key, such as `"F8"`. Returns `"Unknown"` for a virtual-key code
    /// that is not bindable (only possible for a hotkey built by hand, not by [`Hotkey::parse`]).
    pub fn key_name(&self) -> &'static str {
        vk_name(self.vk).unwrap_or("Unknown")
    }

    /// Canonical parts in order, such as `["Ctrl", "Shift", "F9"]`, for drawing keycaps.
    pub fn parts(&self) -> Vec<&'static str> {
        let mut v = Vec::with_capacity(5);
        if self.mods.ctrl {
            v.push("Ctrl");
        }
        if self.mods.alt {
            v.push("Alt");
        }
        if self.mods.shift {
            v.push("Shift");
        }
        if self.mods.win {
            v.push("Win");
        }
        v.push(self.key_name());
        v
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.mods.alt {
            f.write_str("Alt+")?;
        }
        if self.mods.shift {
            f.write_str("Shift+")?;
        }
        if self.mods.win {
            f.write_str("Win+")?;
        }
        f.write_str(self.key_name())
    }
}

impl FromStr for Hotkey {
    type Err = HotkeyError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Hotkey::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Hotkey {
        Hotkey::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn canonical_formatting() {
        assert_eq!(p("Alt+F8").to_string(), "Alt+F8");
        assert_eq!(p("shift+ctrl+f9").to_string(), "Ctrl+Shift+F9");
        assert_eq!(
            p("win+shift+alt+ctrl+a").to_string(),
            "Ctrl+Alt+Shift+Win+A"
        );
        assert_eq!(p("F8").to_string(), "F8");
        assert_eq!(p("Ctrl+Shift+F9").parts(), vec!["Ctrl", "Shift", "F9"]);
        assert_eq!(p("Alt+F8").parts(), vec!["Alt", "F8"]);
        assert_eq!(p("Alt+F8").key_name(), "F8");
        assert_eq!("Alt+F8".parse::<Hotkey>().unwrap(), p("Alt+F8"));
    }

    #[test]
    fn alt_s_round_trips() {
        for s in ["Alt+S", "alt+s", " ALT + s ", "Alt+KeyS"] {
            let hk = p(s);
            assert_eq!(hk.to_string(), "Alt+S", "{s}");
            assert_eq!(hk.to_string().parse::<Hotkey>().unwrap(), hk);
        }
        let hk = p("Alt+S");
        assert_eq!(hk.vk, 0x53);
        assert_eq!(hk.register_modifiers(), MOD_ALT);
        assert_eq!(hk.parts(), vec!["Alt", "S"]);
        assert_eq!(hk.validate(), Ok(()));
    }

    #[test]
    fn modifier_aliases() {
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let win = Modifiers {
            win: true,
            ..Default::default()
        };
        assert_eq!(p("Control+A").mods, ctrl);
        assert_eq!(p("CTRL+A").mods, ctrl);
        for w in ["Win", "Super", "Meta", "Cmd", "wIn", "SUPER", "meta", "cmd"] {
            assert_eq!(p(&format!("{w}+A")).mods, win, "{w}");
        }
    }

    #[test]
    fn key_aliases() {
        for (i, c) in ('A'..='Z').enumerate() {
            let hk = p(&format!("Alt+Key{c}"));
            assert_eq!(hk.vk, 0x41 + i as u32);
            let hk = p(&format!("alt+key{}", c.to_ascii_lowercase()));
            assert_eq!(hk.vk, 0x41 + i as u32);
        }
        for d in 0..=9u32 {
            assert_eq!(p(&format!("Alt+Digit{d}")).vk, 0x30 + d);
        }
        assert_eq!(p("Alt+ArrowUp").vk, 0x26);
        assert_eq!(p("Alt+ArrowDown").vk, 0x28);
        assert_eq!(p("Alt+ArrowLeft").vk, 0x25);
        assert_eq!(p("Alt+arrowright").vk, 0x27);
        assert_eq!(p("Alt+ArrowUp").to_string(), "Alt+Up");
        assert!(matches!(
            Hotkey::parse("Alt+KeyAB"),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert!(matches!(
            Hotkey::parse("Alt+Digit"),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert!(matches!(
            Hotkey::parse("Alt+ArrowSide"),
            Err(HotkeyError::UnknownKey(_))
        ));
    }

    #[test]
    fn case_and_spacing() {
        assert_eq!(p("  alt  +  f8 "), p("Alt+F8"));
        assert_eq!(p("ALT+F8"), p("Alt+F8"));
        assert_eq!(p("ctrl +shift+ pageup").to_string(), "Ctrl+Shift+PageUp");
        assert_eq!(p("Alt+numpadadd").to_string(), "Alt+NumpadAdd");
    }

    #[test]
    fn validity_rules() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyError::Empty));
        assert_eq!(Hotkey::parse("   "), Err(HotkeyError::Empty));
        assert_eq!(Hotkey::parse("Alt+"), Err(HotkeyError::EmptyPart));
        assert_eq!(Hotkey::parse("Alt++F8"), Err(HotkeyError::EmptyPart));
        assert_eq!(Hotkey::parse("Ctrl+Alt"), Err(HotkeyError::NoKey));
        assert_eq!(
            Hotkey::parse("Alt+F8+F9"),
            Err(HotkeyError::TooManyKeys("F8", "F9"))
        );
        assert_eq!(Hotkey::parse("Alt+Escape"), Err(HotkeyError::Escape));
        assert_eq!(Hotkey::parse("Esc"), Err(HotkeyError::Escape));
        assert_eq!(
            Hotkey::parse("Alt+Hyper"),
            Err(HotkeyError::UnknownKey("Hyper".into()))
        );
        // Plain keys need Ctrl, Alt or Win; Shift does not count.
        assert_eq!(Hotkey::parse("A"), Err(HotkeyError::NeedsModifier("A")));
        assert_eq!(
            Hotkey::parse("Shift+A"),
            Err(HotkeyError::NeedsModifier("A"))
        );
        assert_eq!(
            Hotkey::parse("Shift+Space"),
            Err(HotkeyError::NeedsModifier("Space"))
        );
        assert!(Hotkey::parse("Ctrl+A").is_ok());
        assert!(Hotkey::parse("Alt+A").is_ok());
        assert!(Hotkey::parse("Win+A").is_ok());
        // Standalone keys.
        for k in [
            "F1",
            "F24",
            "PrintScreen",
            "ScrollLock",
            "Pause",
            "Insert",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "Numpad0",
            "Numpad9",
            "NumpadMultiply",
            "NumpadAdd",
            "NumpadSubtract",
            "NumpadDecimal",
            "NumpadDivide",
            "Shift+F8",
        ] {
            assert!(Hotkey::parse(k).is_ok(), "{k}");
        }
        for k in ["Delete", "Enter", "Tab", "Up", "Semicolon", "1"] {
            assert!(Hotkey::parse(k).is_err(), "{k}");
        }
        // Errors read as sentences.
        assert_eq!(
            HotkeyError::NeedsModifier("A").to_string(),
            "A needs Ctrl, Alt or Win with it (Shift alone is not enough)."
        );
        let bad = Hotkey {
            mods: Modifiers {
                alt: true,
                ..Default::default()
            },
            vk: 0x1B,
        };
        assert_eq!(bad.validate(), Err(HotkeyError::UnsupportedVk(0x1B)));
        assert_eq!(bad.key_name(), "Unknown");
    }

    #[test]
    fn every_key_round_trips() {
        assert_eq!(key_names().count(), 103);
        for (name, vk) in KEYS {
            for mods in ["Ctrl+Alt+Shift+Win+", "Alt+", "Ctrl+Shift+"] {
                let text = format!("{mods}{name}");
                let hk = p(&text);
                assert_eq!(hk.vk, *vk);
                assert_eq!(hk.to_string(), text);
                assert_eq!(p(&hk.to_string().to_lowercase()), hk);
            }
        }
        // Codes are unique.
        for (i, (_, a)) in KEYS.iter().enumerate() {
            assert!(KEYS[i + 1..].iter().all(|(_, b)| a != b));
        }
    }

    #[test]
    fn register_modifier_bits() {
        assert_eq!(p("Alt+F8").register_modifiers(), 1);
        assert_eq!(p("Ctrl+F8").register_modifiers(), 2);
        assert_eq!(p("Shift+F8").register_modifiers(), 4);
        assert_eq!(p("Win+F8").register_modifiers(), 8);
        assert_eq!(p("F8").register_modifiers(), 0);
        assert_eq!(p("Ctrl+Alt+Shift+Win+F8").register_modifiers(), 15);
    }
}
