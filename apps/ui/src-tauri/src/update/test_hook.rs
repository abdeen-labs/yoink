// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A test hook: `YOINK_TEST_UPDATE_URL=http://127.0.0.1:<port>/latest.json` points the update
//! check at a local server, so the smoke test (`scripts/smoke-window.mjs`) can drive a check, a
//! download and the signature check of the real window without touching the network.
//! `YOINK_TEST_UPDATE_PUBKEY` replaces the public key with the test's own, so no real signing
//! key is ever needed for a test.
//!
//! Honored only in a non-default profile, and only for a loopback address. With the hook on,
//! the installer is never run: an installed copy (the `default` profile) cannot be pointed at
//! another server or another key, and a test profile cannot install anything.
//!
//! Cost in a normal run: two environment lookups at start.

use serde_json::{Value, json};

/// The environment variable naming the manifest address.
pub const URL_VAR: &str = "YOINK_TEST_UPDATE_URL";
/// The environment variable holding the public key to verify with.
pub const PUBKEY_VAR: &str = "YOINK_TEST_UPDATE_PUBKEY";
/// What the page is told when a download passed the signature check under the hook.
pub const NOT_INSTALLED: &str = "Verified. A test profile does not run the installer.";

/// What to do with the variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The address variable is not set: a normal run.
    Off,
    /// Check this address, verifying with this key when one is given.
    On {
        /// The manifest address.
        url: String,
        /// The public key, when the variable is set.
        pubkey: Option<String>,
    },
    /// The variable is set in the `default` profile and is ignored.
    RefusedDefaultProfile,
    /// The variable is set but is not an `http` address on this computer; ignored.
    Invalid(String),
}

/// Whether `raw` is `http://127.0.0.1:<port>/...` or `http://localhost:<port>/...`.
fn loopback_http(raw: &str) -> bool {
    let Ok(url) = tauri::Url::parse(raw) else {
        return false;
    };
    url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

/// Decides from the profile and the variables' values (`None` when unset).
pub fn decide(profile: &str, url: Option<&str>, pubkey: Option<&str>) -> Decision {
    let Some(raw) = url else {
        return Decision::Off;
    };
    if profile == yoink_proto::DEFAULT_PROFILE_RELEASE {
        return Decision::RefusedDefaultProfile;
    }
    let raw = raw.trim();
    if !loopback_http(raw) {
        return Decision::Invalid(raw.to_owned());
    }
    Decision::On {
        url: raw.to_owned(),
        pubkey: pubkey
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_owned),
    }
}

/// Rewrites the updater plugin's configuration for the hook: the one endpoint, plain `http`
/// allowed for it, and the test's key.
pub fn apply(
    plugins: &mut std::collections::HashMap<String, Value>,
    url: &str,
    pubkey: Option<&str>,
) {
    let entry = plugins
        .entry("updater".to_owned())
        .or_insert_with(|| json!({}));
    if let Some(config) = entry.as_object_mut() {
        config.insert("endpoints".to_owned(), json!([url]));
        config.insert("dangerousInsecureTransportProtocol".to_owned(), json!(true));
        if let Some(key) = pubkey {
            config.insert("pubkey".to_owned(), json!(key));
        }
    }
}

/// Reads the variables, logs the outcome when the address is set, and applies the hook to the
/// plugin configuration. True when the hook is on.
pub fn from_env(profile: &str, config: &mut tauri::Config) -> bool {
    let Some(url) = std::env::var_os(URL_VAR) else {
        return false;
    };
    let url = url.to_string_lossy();
    let pubkey = std::env::var_os(PUBKEY_VAR).map(|k| k.to_string_lossy().into_owned());
    match decide(profile, Some(&url), pubkey.as_deref()) {
        Decision::Off => false,
        Decision::On { url, pubkey } => {
            log::info!(
                "test hook: updates are checked at {url}{} and never installed ({URL_VAR})",
                if pubkey.is_some() {
                    " with the test's key"
                } else {
                    ""
                }
            );
            apply(&mut config.plugins.0, &url, pubkey.as_deref());
            true
        }
        Decision::RefusedDefaultProfile => {
            log::warn!("{URL_VAR} is ignored in the default profile");
            false
        }
        Decision::Invalid(raw) => {
            log::warn!("{URL_VAR}={raw:?} is not an http address on this computer; ignored");
            false
        }
    }
}
