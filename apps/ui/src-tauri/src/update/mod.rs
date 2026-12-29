// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! In-app updates (D-57, architecture 17).
//!
//! This module is the only place where Yoink makes a network connection. The window, never the
//! recorder, asks the project's GitHub releases for `latest.json` once a day and when the user
//! asks. Nothing about the user or the machine is sent: the request is a plain GET of a fixed
//! address.
//!
//! What a copy can do depends on its [`Channel`]:
//!
//! - **Installed** (the installer put it there): the new installer is downloaded, its signature
//!   is checked against the public key compiled into this program, and it is run in passive
//!   mode. The window exits; the installer's hooks stop and restart the recorder (D-46) and the
//!   installer opens the window again.
//! - **Portable**: the copy is only told about the new version. Replacing the folder is up to
//!   the user, so the page offers the download page.
//! - **Off**: a debug build, a non-default profile or a moved data folder never checks.
//!
//! The work itself (the request, the signature check, starting the installer) is Tauri's
//! updater plugin. Its own commands are not granted to the page (`capabilities/default.json`):
//! the page reaches updates only through the four commands in `commands.rs`.
//!
//! `latest.json` is not signed, only the installer is. Everything read from it is therefore
//! treated as untrusted text: the version must be newer and must match the version the
//! signature was made for (`requireSignedVersion`), the notes are length-limited and shown as
//! text, and no address from it is ever opened in a browser.

pub mod commands;
mod state;
pub mod test_hook;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::daemon::IpcErrorDto;
use crate::export::Exporter;
use crate::library::{Library, code, err};
use crate::window_state::WindowState;
pub use state::{Available, Stored};

/// The Tauri event that carries an [`UpdateStatus`] whenever anything in it changes.
pub const STATUS_EVENT: &str = "update://status";
/// The page a portable copy is sent to. A constant: no address from the network is opened.
pub const RELEASES_PAGE: &str = "https://github.com/abdeen-labs/yoink/releases/latest";

/// The installer writes this next to `yoink.exe`; a portable folder does not have it.
const UNINSTALLER: &str = "uninstall.exe";
/// How long after the window opens the first automatic check may run.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// An automatic check runs when the last successful one is this old.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often a window that stays open looks at the clock again.
const RECHECK_AFTER: Duration = Duration::from_secs(60 * 60);
/// The whole manifest request.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// The whole download of an installer, set on every download. The plugin documents that the
/// check's timeout also applies to the download, which would cut a slow one off, while its
/// version 2.14 gives the download no limit at all; setting it here makes neither matter. A
/// stalled download ends by [`READ_TIMEOUT`] long before this.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// A download is stopped beyond this size. The address comes from `latest.json`, which is not
/// signed, and the plugin keeps the download in memory until its signature is checked.
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// Connecting to a server, for the check and the download.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest silence in a response before it counts as stalled.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Progress events are at least this far apart.
const PROGRESS_EVERY: Duration = Duration::from_millis(120);
/// Lets the page draw "Installing" before the process exits.
const INSTALL_PAUSE: Duration = Duration::from_millis(600);

/// Error codes of the update commands (the page's `ErrorCode`).
pub mod update_code {
    /// This copy never checks for updates.
    pub const OFF: &str = "update_off";
    /// There is nothing to install.
    pub const NONE: &str = "update_none";
    /// A portable copy cannot be updated in place.
    pub const PORTABLE: &str = "update_portable";
}

/// How this copy gets updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Installed with the installer: updates in place.
    Installed,
    /// A portable folder: told about a new version, not changed.
    Portable,
    /// Never checks.
    Off,
}

/// What decides the [`Channel`].
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// The active profile.
    pub profile: &'a str,
    /// A debug build.
    pub debug: bool,
    /// `YOINK_DATA_DIR` moved the data folders.
    pub data_dir_moved: bool,
    /// `uninstall.exe` is next to the program.
    pub uninstaller: bool,
    /// The test hook is on (only ever in a non-default profile, see [`test_hook`]).
    pub test_hook: bool,
}

/// The channel of a copy. Only a release build in the default profile with its data in the
/// usual place ever checks, the same rule as for Start with Windows; the test hook stands in
/// for an installed copy whose installer is never run.
pub fn channel(f: &Facts<'_>) -> Channel {
    if f.test_hook {
        return Channel::Installed;
    }
    if f.debug || f.profile != yoink_proto::DEFAULT_PROFILE_RELEASE || f.data_dir_moved {
        return Channel::Off;
    }
    if f.uninstaller {
        Channel::Installed
    } else {
        Channel::Portable
    }
}

/// What the updater is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Nothing.
    Idle,
    /// Asking for the manifest.
    Checking,
    /// Downloading the installer.
    Downloading,
    /// The installer is verified and about to start.
    Installing,
}

/// Download progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Progress {
    /// Bytes received.
    pub received: u64,
    /// Bytes in total, when the server said.
    pub total: Option<u64>,
}

/// Result of `update_status()` and `update_check()`, and the payload of [`STATUS_EVENT`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UpdateStatus {
    /// How this copy gets updates.
    pub channel: Channel,
    /// The running version.
    pub current: String,
    /// What the updater is doing.
    pub phase: Phase,
    /// A newer version found by the last check.
    pub available: Option<Available>,
    /// When the last check finished successfully (`2026-12-18T21:04:33Z`).
    pub checked_at: Option<String>,
    /// A sentence about the last check or install that failed.
    pub error: Option<String>,
    /// Only while downloading.
    pub progress: Option<Progress>,
}

/// What changes while the window runs.
struct Live {
    phase: Phase,
    stored: Stored,
    error: Option<String>,
    progress: Option<Progress>,
    /// The plugin's handle of `stored.available`, when this run found it.
    update: Option<Update>,
    /// When the last progress event went out.
    progress_sent: Option<Instant>,
}

/// The updater of one window (managed as Tauri state).
pub struct Updater {
    app: AppHandle,
    channel: Channel,
    /// The test hook is on: everything runs except the installer.
    test: bool,
    current: semver::Version,
    state_file: PathBuf,
    live: Mutex<Live>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether an automatic check is due: never checked, the last check is old enough, or the clock
/// went backward past it.
pub fn due(checked_unix: Option<u64>, now_unix: u64) -> bool {
    match checked_unix {
        None => true,
        Some(t) => now_unix < t || now_unix - t >= CHECK_EVERY.as_secs(),
    }
}

/// What the page is told when an update is asked for, or ready, while an export runs.
pub const EXPORT_RUNNING: &str =
    "An export is running. Wait for it to finish or cancel it before updating.";
/// What the page is told when a download was stopped for its size.
pub const TOO_LARGE: &str = "Update download exceeded the maximum allowed size and was canceled.";

/// Whether a download has to be stopped: it has grown past [`MAX_DOWNLOAD_BYTES`], or the
/// server announced more than that.
pub fn too_large_download(received: u64, total: Option<u64>) -> bool {
    received > MAX_DOWNLOAD_BYTES || total.is_some_and(|t| t > MAX_DOWNLOAD_BYTES)
}

/// A sentence for a failed check or download. The plugin's own text goes to the log.
pub fn describe(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(_) | E::Network(_) => {
            "Could not reach GitHub. Check your internet connection and try again.".to_owned()
        }
        E::ReleaseNotFound | E::Serialization(_) | E::TargetNotFound(_) | E::TargetsNotFound(_) => {
            "Could not read release information from GitHub. Try again later.".to_owned()
        }
        E::Minisign(_)
        | E::Base64(_)
        | E::SignatureUtf8(_)
        | E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion => {
            "Update failed signature verification and was not installed.".to_owned()
        }
        E::InvalidUpdaterFormat => {
            "Downloaded file is not a valid installer and was not installed.".to_owned()
        }
        E::Io(_) | E::TempDirNotFound => {
            "Could not write the update to the temporary folder.".to_owned()
        }
        other => format!("Update failed: {other}"),
    }
}

impl Updater {
    fn new(app: AppHandle, channel: Channel, test: bool, local_dir: &Path) -> Arc<Updater> {
        let current = app.package_info().version.clone();
        let state_file = state::file(local_dir);
        let stored = if channel == Channel::Off {
            Stored::default()
        } else {
            state::load(&state_file).kept_for(&current)
        };
        Arc::new(Updater {
            app,
            channel,
            test,
            current,
            state_file,
            live: Mutex::new(Live {
                phase: Phase::Idle,
                stored,
                error: None,
                progress: None,
                update: None,
                progress_sent: None,
            }),
        })
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn status_of(&self, live: &Live) -> UpdateStatus {
        UpdateStatus {
            channel: self.channel,
            current: self.current.to_string(),
            phase: live.phase,
            available: live.stored.available.clone(),
            checked_at: live.stored.checked_unix.map(state::utc_iso),
            error: live.error.clone(),
            progress: live.progress,
        }
    }

    /// The status now.
    pub fn status(&self) -> UpdateStatus {
        self.status_of(&self.live())
    }

    fn emit(&self, status: &UpdateStatus) {
        if let Err(e) = self.app.emit(STATUS_EVENT, status) {
            log::debug!("could not emit {STATUS_EVENT}: {e}");
        }
    }

    /// Changes the live state and tells the page.
    fn change(&self, f: impl FnOnce(&mut Live)) -> UpdateStatus {
        let status = {
            let mut live = self.live();
            f(&mut live);
            self.status_of(&live)
        };
        self.emit(&status);
        status
    }

    /// Leaves `Idle` for `phase`; `busy` when something is already running.
    fn begin(&self, phase: Phase) -> Result<(), IpcErrorDto> {
        if self.channel == Channel::Off {
            return Err(err(
                update_code::OFF,
                "Update checks are disabled in development builds and test profiles.",
            ));
        }
        let status = {
            let mut live = self.live();
            if live.phase != Phase::Idle {
                return Err(err(
                    code::BUSY,
                    "An update check or installation is already in progress.",
                ));
            }
            live.phase = phase;
            live.error = None;
            live.progress = None;
            live.progress_sent = None;
            self.status_of(&live)
        };
        self.emit(&status);
        Ok(())
    }

    /// One request for the manifest.
    async fn fetch(&self) -> tauri_plugin_updater::Result<Option<Update>> {
        let app = self.app.clone();
        self.app
            .updater_builder()
            .timeout(CHECK_TIMEOUT)
            .configure_client(|client| {
                client
                    .connect_timeout(CONNECT_TIMEOUT)
                    .read_timeout(READ_TIMEOUT)
            })
            // Runs on Windows right before the installer starts and the process exits: what a
            // normal close does first.
            .on_before_exit(move || {
                if let (Some(window), Some(state)) = (
                    app.get_webview_window(crate::MAIN_WINDOW),
                    app.try_state::<Arc<WindowState>>(),
                ) {
                    state.save(&window);
                }
                // As on a normal close: an export that started during the download removes its
                // partial file (architecture 14.2).
                if let Some(exporter) = app.try_state::<Arc<Exporter>>() {
                    exporter.shutdown(crate::export::SHUTDOWN_WAIT);
                }
                log::info!("update: starting the installer; the window exits now");
                app.cleanup_before_exit();
                log::logger().flush();
            })
            .build()?
            .check()
            .await
    }

    /// Stores the outcome of a check and returns to `Idle`.
    fn finish_check(&self, result: tauri_plugin_updater::Result<Option<Update>>) -> UpdateStatus {
        let now = unix_now();
        let mut write = None;
        let status = self.change(|live| {
            live.phase = Phase::Idle;
            match result {
                Ok(found) => {
                    live.stored.checked_unix = Some(now);
                    live.stored.available = found.as_ref().map(Available::of);
                    match &found {
                        Some(u) => log::info!("update: {} is available", u.version),
                        None => log::info!("update: up to date"),
                    }
                    live.update = found;
                    write = Some(live.stored.clone());
                }
                Err(e) => {
                    log::warn!("update: check failed: {e}");
                    live.error = Some(describe(&e));
                }
            }
        });
        if let Some(stored) = write {
            state::save(&self.state_file, &stored);
        }
        status
    }

    /// Asks GitHub whether a newer version exists.
    pub async fn check(&self) -> Result<UpdateStatus, IpcErrorDto> {
        self.begin(Phase::Checking)?;
        let result = self.fetch().await;
        Ok(self.finish_check(result))
    }

    /// Whether the daily check is on in the settings and due by the clock.
    fn automatic_due(&self) -> bool {
        if self.channel == Channel::Off {
            return false;
        }
        let enabled = self
            .app
            .try_state::<Arc<Library>>()
            .is_some_and(|lib| lib.settings().general.check_for_updates);
        let live = self.live();
        enabled && live.phase == Phase::Idle && due(live.stored.checked_unix, unix_now())
    }

    /// Progress of the download, sent to the page at most every [`PROGRESS_EVERY`]. Returns
    /// the bytes received so far.
    fn progress(&self, chunk: usize, total: Option<u64>) -> u64 {
        let (received, status) = {
            let mut live = self.live();
            let received = live.progress.map_or(0, |p| p.received) + chunk as u64;
            live.progress = Some(Progress { received, total });
            let now = Instant::now();
            if live
                .progress_sent
                .is_some_and(|t| now.duration_since(t) < PROGRESS_EVERY)
            {
                return received;
            }
            live.progress_sent = Some(now);
            (received, self.status_of(&live))
        };
        self.emit(&status);
        received
    }

    /// Back to `Idle` with a sentence for the page.
    fn fail(&self, message: String) {
        self.change(|live| {
            live.phase = Phase::Idle;
            live.progress = None;
            live.error = Some(message);
        });
    }

    fn export_running(&self) -> bool {
        self.app
            .try_state::<Arc<Exporter>>()
            .is_some_and(|e| e.running().is_some())
    }

    /// Starts downloading and installing the available update. Returns once it has started;
    /// the rest reaches the page as status events, and on success the process exits.
    pub fn install(self: &Arc<Self>) -> Result<(), IpcErrorDto> {
        match self.channel {
            Channel::Off => {
                return Err(err(
                    update_code::OFF,
                    "Update checks are disabled in development builds and test profiles.",
                ));
            }
            Channel::Portable => {
                return Err(err(
                    update_code::PORTABLE,
                    "Portable builds cannot update in place. Download the new release and replace the folder.",
                ));
            }
            Channel::Installed => {}
        }
        if self.live().stored.available.is_none() {
            return Err(err(update_code::NONE, "No update available to install."));
        }
        // The installer ends this process: an export would be cut off halfway.
        if self.export_running() {
            return Err(err(code::BUSY, EXPORT_RUNNING));
        }
        self.begin(Phase::Downloading)?;
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move { this.download_and_install().await });
        Ok(())
    }

    async fn download_and_install(self: Arc<Self>) {
        // The handle of this run's check, or a new check when the update is only known from
        // an earlier run.
        let known = self.live().update.take();
        let mut update = match known {
            Some(u) => u,
            None => match self.fetch().await {
                Ok(Some(u)) => {
                    // What is installed is what the card shows, also when a newer version
                    // came out since the stored check.
                    self.change(|live| live.stored.available = Some(Available::of(&u)));
                    u
                }
                Ok(None) => {
                    self.change(|live| {
                        live.phase = Phase::Idle;
                        live.stored.available = None;
                    });
                    return;
                }
                Err(e) => {
                    log::warn!("update: check before the download failed: {e}");
                    return self.fail(describe(&e));
                }
            },
        };
        log::info!("update: downloading {}", update.version);
        self.change(|live| {
            live.progress = Some(Progress {
                received: 0,
                total: None,
            })
        });
        update.timeout = Some(DOWNLOAD_TIMEOUT);
        let too_large = tokio::sync::Notify::new();
        let downloaded = {
            let mut download = std::pin::pin!(update.download(
                |chunk, total| {
                    let received = self.progress(chunk, total);
                    if too_large_download(received, total) {
                        too_large.notify_one();
                    }
                },
                || {},
            ));
            let mut stop = std::pin::pin!(too_large.notified());
            // The download, unless it is stopped first. Leaving this block drops the download,
            // which ends the request and frees what was received.
            std::future::poll_fn(|cx| {
                if let Poll::Ready(result) = download.as_mut().poll(cx) {
                    return Poll::Ready(Some(result));
                }
                if stop.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(None);
                }
                Poll::Pending
            })
            .await
        };
        // `download` has checked the signature.
        let bytes = match downloaded {
            Some(Ok(b)) => b,
            Some(Err(e)) => {
                log::warn!("update: download of {} failed: {e}", update.version);
                self.change(|live| live.update = Some(update));
                return self.fail(describe(&e));
            }
            None => {
                log::warn!(
                    "update: download of {} stopped: larger than {MAX_DOWNLOAD_BYTES} bytes",
                    update.version
                );
                self.change(|live| live.update = Some(update));
                return self.fail(TOO_LARGE.to_owned());
            }
        };
        log::info!(
            "update: {} downloaded and verified ({} bytes)",
            update.version,
            bytes.len()
        );
        // An export that was started while the download ran is not cut off either.
        if self.export_running() {
            self.change(|live| live.update = Some(update));
            return self.fail(EXPORT_RUNNING.to_owned());
        }
        self.change(|live| {
            live.phase = Phase::Installing;
            live.progress = None;
        });
        tokio::time::sleep(INSTALL_PAUSE).await;

        if self.test {
            log::info!("update: test hook: verified, the installer is not run");
            self.change(|live| live.update = Some(update));
            return self.fail(test_hook::NOT_INSTALLED.to_owned());
        }
        // Writes the installer to the temporary folder, starts it and exits this process.
        let version = update.version.clone();
        let result = tokio::task::spawn_blocking(move || update.install(bytes)).await;
        let message = match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) => {
                log::error!("update: the installer of {version} could not be started: {e}");
                describe(&e)
            }
            Err(e) => {
                log::error!("update: the install task failed: {e}");
                "Could not start the update installer.".to_owned()
            }
        };
        self.fail(message);
    }
}

/// Opens [`RELEASES_PAGE`] in the default browser. Call on an STA thread.
pub fn open_releases_page() -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    let url: Vec<u16> = RELEASES_PAGE
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `url` is NUL-terminated and outlives the call; the other strings are static or
    // null, as ShellExecuteW allows.
    let h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW reports success with a value above 32.
    if h.0 as isize > 32 {
        Ok(())
    } else {
        Err("Could not open the download page in your browser.".to_owned())
    }
}

/// Creates the updater, hands it to the app and starts the daily check. `hook` is the test
/// hook as [`test_hook::from_env`] decided it before the app was built.
pub fn setup(app: &tauri::App, paths: &yoink_proto::Paths, hook: bool) {
    let program_dir = crate::settings::program_dir();
    let facts = Facts {
        profile: &paths.profile,
        debug: cfg!(debug_assertions),
        data_dir_moved: std::env::var_os(yoink_proto::paths::ENV_DATA_DIR)
            .is_some_and(|v| !v.is_empty()),
        uninstaller: program_dir
            .as_deref()
            .is_some_and(|d| d.join(UNINSTALLER).is_file()),
        test_hook: hook,
    };
    let channel = channel(&facts);
    log::info!(
        "update: channel {channel:?}{}",
        if hook { " (test hook)" } else { "" }
    );

    let updater = Updater::new(app.handle().clone(), channel, hook, &paths.local_dir);
    app.manage(Arc::clone(&updater));
    if channel == Channel::Off {
        return;
    }
    if channel == Channel::Installed && !hook {
        // Installers of earlier updates, left in the temporary folder by the plugin.
        let name = app.package_info().name.clone();
        std::thread::spawn(move || {
            state::remove_old_installers(&std::env::temp_dir(), &name, SystemTime::now())
        });
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_DELAY).await;
        loop {
            if updater.automatic_due() {
                // `busy` only when the user started a check at the same moment.
                let _ = updater.check().await;
            }
            tokio::time::sleep(RECHECK_AFTER).await;
        }
    });
}
