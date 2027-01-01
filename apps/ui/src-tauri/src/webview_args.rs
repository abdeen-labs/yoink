// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The browser arguments the window's WebView2 starts with.

/// What the window always passes. Setting our own arguments replaces the ones wry passes when the
/// app sets none (wry 0.58, `webview2/mod.rs`), so those are repeated here: no mini menu, no
/// SmartScreen, and autoplay without a gesture (Tauri's `autoplay` default). Chromium honors only
/// the last `--disable-features`, so every disabled feature goes in this one list.
///
/// `AudioServiceOutOfProcess` is off so that sharing the window in a call carries its sound.
/// Windows' per-app audio capture (process loopback) on `yoink.exe` reaches its direct children
/// and no deeper (`yoink_audio::router::TREE_REACH`). By default WebView2 plays sound from an
/// audio process started by its browser process, a grandchild of `yoink.exe`. With the feature
/// off, the browser process, a direct child, plays it.
const BASE: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,\
                    AudioServiceOutOfProcess --autoplay-policy=no-user-gesture-required";

/// The browser arguments, with the debugging port when the test hook asks for one.
pub fn browser_args(debug_port: Option<u16>) -> String {
    match debug_port {
        Some(port) => format!("{BASE} --remote-debugging-port={port}"),
        None => BASE.to_owned(),
    }
}
