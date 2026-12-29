// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Tests of the updater's own logic: which copies check, the test hook, the stored state and
//! the clean-up. The request, the signature check and the installer are the plugin's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::json;

use super::state::{self, Available, NOTES_LIMIT, Stored};
use super::test_hook::{self, Decision};
use super::{Channel, Facts, channel, due};

/// A temporary folder under `%TEMP%`, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yoink-ui-test-update-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn facts() -> Facts<'static> {
    Facts {
        profile: "default",
        debug: false,
        data_dir_moved: false,
        uninstaller: true,
        test_hook: false,
    }
}

#[test]
fn only_a_normal_release_copy_checks() {
    assert_eq!(channel(&facts()), Channel::Installed);
    assert_eq!(
        channel(&Facts {
            uninstaller: false,
            ..facts()
        }),
        Channel::Portable
    );
    // A debug build, another profile and a moved data folder never check, installed or not.
    for uninstaller in [true, false] {
        let base = Facts {
            uninstaller,
            ..facts()
        };
        assert_eq!(
            channel(&Facts {
                debug: true,
                ..base
            }),
            Channel::Off
        );
        assert_eq!(
            channel(&Facts {
                profile: "smoke",
                ..base
            }),
            Channel::Off
        );
        assert_eq!(
            channel(&Facts {
                profile: "dev",
                ..base
            }),
            Channel::Off
        );
        assert_eq!(
            channel(&Facts {
                data_dir_moved: true,
                ..base
            }),
            Channel::Off
        );
    }
}

#[test]
fn the_test_hook_stands_in_for_an_installed_copy() {
    let hooked = Facts {
        profile: "smoke",
        data_dir_moved: true,
        uninstaller: false,
        test_hook: true,
        ..facts()
    };
    assert_eq!(channel(&hooked), Channel::Installed);
}

#[test]
fn hook_is_off_without_the_variable() {
    assert_eq!(test_hook::decide("default", None, None), Decision::Off);
    assert_eq!(test_hook::decide("smoke", None, Some("key")), Decision::Off);
}

#[test]
fn hook_is_refused_in_the_default_profile() {
    for url in ["http://127.0.0.1:9340/latest.json", "nonsense", ""] {
        assert_eq!(
            test_hook::decide("default", Some(url), Some("key")),
            Decision::RefusedDefaultProfile,
            "{url:?}"
        );
    }
}

#[test]
fn hook_takes_only_loopback_http() {
    for url in [
        "http://127.0.0.1:9340/latest.json",
        " http://localhost:8080/x/latest.json ",
    ] {
        assert_eq!(
            test_hook::decide("smoke", Some(url), None),
            Decision::On {
                url: url.trim().to_owned(),
                pubkey: None
            },
            "{url:?}"
        );
    }
    for url in [
        "",
        "latest.json",
        "https://127.0.0.1:9340/latest.json",
        "http://127.0.0.1/latest.json",
        "http://example.com:9340/latest.json",
        "http://127.0.0.1.example.com:9340/latest.json",
        "http://user@127.0.0.1:9340/latest.json",
        "http://192.168.1.10:9340/latest.json",
        "file:///C:/latest.json",
    ] {
        assert_eq!(
            test_hook::decide("smoke", Some(url), None),
            Decision::Invalid(url.to_owned()),
            "{url:?}"
        );
    }
}

#[test]
fn hook_key_is_optional_and_trimmed() {
    let url = "http://127.0.0.1:9340/latest.json";
    for (given, want) in [
        (Some(" abc "), Some("abc")),
        (Some(""), None),
        (Some("  "), None),
        (None, None),
    ] {
        assert_eq!(
            test_hook::decide("smoke", Some(url), given),
            Decision::On {
                url: url.to_owned(),
                pubkey: want.map(str::to_owned)
            },
            "{given:?}"
        );
    }
}

#[test]
fn hook_rewrites_only_what_it_needs() {
    let mut plugins = HashMap::new();
    plugins.insert(
        "updater".to_owned(),
        json!({
            "pubkey": "real",
            "endpoints": ["https://github.com/abdeen-labs/yoink/releases/latest/download/latest.json"],
            "requireSignedVersion": true,
            "windows": { "installMode": "passive" }
        }),
    );
    test_hook::apply(&mut plugins, "http://127.0.0.1:9340/latest.json", None);
    assert_eq!(
        plugins["updater"],
        json!({
            "pubkey": "real",
            "endpoints": ["http://127.0.0.1:9340/latest.json"],
            "dangerousInsecureTransportProtocol": true,
            "requireSignedVersion": true,
            "windows": { "installMode": "passive" }
        })
    );
    test_hook::apply(&mut plugins, "http://127.0.0.1:1/l.json", Some("test"));
    assert_eq!(plugins["updater"]["pubkey"], "test");
    assert_eq!(plugins["updater"]["requireSignedVersion"], true);
}

#[test]
fn the_shipped_configuration_is_strict() {
    // What an installed copy runs with: the project's releases over https, a key, and a
    // signature that must name the version.
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let updater = &conf["plugins"]["updater"];
    assert_eq!(
        updater["endpoints"],
        json!(["https://github.com/abdeen-labs/yoink/releases/latest/download/latest.json"])
    );
    assert_eq!(updater["requireSignedVersion"], true);
    assert!(updater["pubkey"].as_str().is_some_and(|k| k.len() > 40));
    assert!(updater.get("dangerousInsecureTransportProtocol").is_none());
    assert!(updater.get("dangerousAcceptInvalidCerts").is_none());
    assert!(updater.get("allowDowngrades").is_none());
    assert!(super::RELEASES_PAGE.starts_with("https://github.com/abdeen-labs/yoink/"));
    // The page gets the updater only through Yoink's own commands.
    let capability = include_str!("../../capabilities/default.json");
    assert!(!capability.contains("updater:"));
}

#[test]
fn automatic_check_once_a_day() {
    let day = 24 * 60 * 60;
    assert!(due(None, 1_000));
    assert!(!due(Some(1_000), 1_000));
    assert!(!due(Some(1_000), 1_000 + day - 1));
    assert!(due(Some(1_000), 1_000 + day));
    // The clock was set back past the last check.
    assert!(due(Some(5_000), 4_000));
}

#[test]
fn a_download_is_stopped_by_its_size() {
    let limit = 512 * 1024 * 1024;
    assert!(!super::too_large_download(0, None));
    assert!(!super::too_large_download(limit, Some(limit)));
    assert!(!super::too_large_download(100_000_000, Some(120_000_000)));
    // Grown past the limit without an announced size, or announced as larger.
    assert!(super::too_large_download(limit + 1, None));
    assert!(super::too_large_download(1, Some(limit + 1)));
    assert!(!super::TOO_LARGE.to_lowercase().contains("buffer"));
}

#[test]
fn utc_iso_dates() {
    assert_eq!(state::utc_iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(state::utc_iso(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(state::utc_iso(1_797_627_873), "2026-12-18T21:04:33Z");
    assert_eq!(state::utc_iso(4_102_444_799), "2099-12-31T23:59:59Z");
}

#[test]
fn manifest_text_is_limited() {
    let a = Available::from_parts(
        "0.2.0",
        Some("### Added\r\n- One\u{7}\r\n\t- Two\r\n\r\n"),
        Some("2026-12-19T10:00:00Z"),
    );
    assert_eq!(a.version, "0.2.0");
    assert_eq!(a.notes, "### Added\n- One\n\t- Two");
    assert_eq!(a.published.as_deref(), Some("2026-12-19T10:00:00Z"));

    assert_eq!(Available::from_parts("0.2.0", None, None).notes, "");
    for bad in [
        "",
        "soon",
        "<b>2026</b>-12-19",
        "2026-12-19T10:00:00Z; drop table",
    ] {
        assert_eq!(
            Available::from_parts("0.2.0", None, Some(bad)).published,
            None,
            "{bad:?}"
        );
    }
    assert_eq!(
        Available::from_parts("0.2.0", None, Some("2026-12-19T10:00:00.5+01:00"))
            .published
            .as_deref(),
        Some("2026-12-19T10:00:00.5+01:00")
    );

    // Cut at a character boundary, with an ellipsis line.
    let long = "é".repeat(NOTES_LIMIT);
    let cut = Available::from_parts("0.2.0", Some(&long), None).notes;
    assert!(cut.len() <= NOTES_LIMIT + 4);
    assert!(cut.ends_with("\n…"));
    assert!(cut.trim_end_matches("\n…").chars().all(|c| c == 'é'));
}

fn stored(version: &str) -> Stored {
    Stored {
        checked_unix: Some(1_797_627_873),
        available: Some(Available::from_parts(version, Some("- A change"), None)),
    }
}

#[test]
fn a_stored_update_must_be_newer() {
    let current = semver::Version::parse("0.2.0").unwrap();
    for (version, kept) in [
        ("0.2.1", true),
        ("0.3.0", true),
        ("v1.0.0", true),
        ("0.2.0", false),
        ("0.1.9", false),
        ("0.2.0-beta.1", false),
        ("latest", false),
        ("", false),
    ] {
        let s = stored(version).kept_for(&current);
        assert_eq!(s.available.is_some(), kept, "{version:?}");
        // The time of the check stays either way.
        assert_eq!(s.checked_unix, Some(1_797_627_873));
    }
    assert_eq!(Stored::default().kept_for(&current), Stored::default());
}

#[test]
fn state_file_round_trip() {
    let dir = TempDir::new("state");
    let file = state::file(&dir.path().join("local"));
    assert_eq!(file.file_name().unwrap(), "update.json");
    // Missing: empty, and nothing is created by reading.
    assert_eq!(state::load(&file), Stored::default());
    assert!(!file.exists());

    let s = stored("0.2.0");
    state::save(&file, &s);
    assert_eq!(state::load(&file), s);
    assert!(!file.with_extension("json.tmp").exists());

    // Overwrites.
    state::save(&file, &Stored::default());
    assert_eq!(state::load(&file), Stored::default());

    // Nonsense and other shapes are an empty state; unknown fields are ignored.
    std::fs::write(&file, b"{ not json").unwrap();
    assert_eq!(state::load(&file), Stored::default());
    std::fs::write(&file, br#"[1, 2]"#).unwrap();
    assert_eq!(state::load(&file), Stored::default());
    std::fs::write(
        &file,
        br#"{ "checked_unix": 5, "later": true, "available": { "version": "0.3.0" } }"#,
    )
    .unwrap();
    let loaded = state::load(&file);
    assert_eq!(loaded.checked_unix, Some(5));
    assert_eq!(
        loaded.available,
        Some(Available {
            version: "0.3.0".into(),
            notes: String::new(),
            published: None
        })
    );
}

#[test]
fn old_installers_are_removed_and_nothing_else() {
    let temp = TempDir::new("installers");
    let t = temp.path();
    let make = |dir: &str, files: &[&str]| {
        let d = t.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    };
    let gone = make("Yoink-0.2.0-updater-a1B2c3", &["Yoink-0.2.0-installer.exe"]);
    let empty = make("Yoink-0.3.0-updater-zzzzzz", &[]);
    // Something else is in the folder: the installer goes, the folder and the file stay.
    let mixed = make(
        "Yoink-0.2.1-updater-q",
        &["Yoink-0.2.1-installer.exe", "notes.txt"],
    );
    // Not the plugin's folders.
    let other_app = make("Other-0.2.0-updater-a", &["Other-0.2.0-installer.exe"]);
    let no_version = make("Yoink-updater-a", &["Yoink--installer.exe"]);
    let not_semver = make("Yoink-two-updater-a", &["Yoink-two-installer.exe"]);
    let prefix_only = make("Yoinked-0.2.0-updater-a", &["Yoinked-0.2.0-installer.exe"]);
    let no_random = make("Yoink-0.2.0-updater-", &["Yoink-0.2.0-installer.exe"]);
    std::fs::write(t.join("Yoink-0.9.0-updater-file"), b"a file, not a folder").unwrap();

    // Everything was made just now: too young to touch.
    assert_eq!(
        state::remove_old_installers(t, "Yoink", SystemTime::now()),
        0
    );
    assert!(gone.join("Yoink-0.2.0-installer.exe").is_file());

    let later = SystemTime::now() + Duration::from_secs(3_600);
    assert_eq!(state::remove_old_installers(t, "Yoink", later), 2);
    assert!(!gone.exists());
    assert!(!empty.exists());
    assert!(mixed.is_dir());
    assert!(!mixed.join("Yoink-0.2.1-installer.exe").exists());
    assert!(mixed.join("notes.txt").is_file());
    for (dir, file) in [
        (&other_app, "Other-0.2.0-installer.exe"),
        (&no_version, "Yoink--installer.exe"),
        (&not_semver, "Yoink-two-installer.exe"),
        (&prefix_only, "Yoinked-0.2.0-installer.exe"),
        (&no_random, "Yoink-0.2.0-installer.exe"),
    ] {
        assert!(dir.join(file).is_file(), "{}", dir.display());
    }
    assert!(t.join("Yoink-0.9.0-updater-file").is_file());

    // A folder that does not exist is nothing to do.
    assert_eq!(
        state::remove_old_installers(&t.join("missing"), "Yoink", later),
        0
    );
}

#[test]
fn failures_are_said_in_plain_words() {
    use tauri_plugin_updater::Error as E;
    assert!(super::describe(&E::Network("502".into())).contains("Could not reach GitHub"));
    assert!(super::describe(&E::ReleaseNotFound).contains("release information"));
    assert!(super::describe(&E::MissingSignedVersion).contains("signature verification"));
    assert!(
        super::describe(&E::SignedVersionMismatch {
            signed: "0.1.0".into(),
            announced: "9.9.9".into()
        })
        .contains("was not installed")
    );
    assert!(super::describe(&E::InvalidUpdaterFormat).contains("not a valid installer"));
    for message in [
        super::describe(&E::ReleaseNotFound),
        super::describe(&E::EmptyEndpoints),
        test_hook::NOT_INSTALLED.to_owned(),
    ] {
        assert!(!message.to_lowercase().contains("buffer"), "{message}");
    }
}
