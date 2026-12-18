// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Remembers the window's size, position and maximised state in `<local_dir>\ui-state.json`.
//!
//! The size is stored in logical pixels and the position in physical (screen) pixels. While the
//! window is neither maximised nor minimised its geometry is tracked from move and resize
//! events, so the file always holds the restored ("normal") geometry plus the maximised flag.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{Monitor, PhysicalPosition, Runtime, WebviewWindow};

/// Default inner size in logical pixels.
pub const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
/// Minimum inner size in logical pixels.
pub const MIN_SIZE: (f64, f64) = (960.0, 600.0);

/// The persisted geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    /// Inner width, logical pixels.
    pub width: f64,
    /// Inner height, logical pixels.
    pub height: f64,
    /// Outer left edge, physical pixels; `None` lets the window centre itself.
    pub x: Option<i32>,
    /// Outer top edge, physical pixels.
    pub y: Option<i32>,
    /// The window was maximised.
    pub maximized: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        WindowGeometry {
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
            x: None,
            y: None,
            maximized: false,
        }
    }
}

impl WindowGeometry {
    /// Clamps the size to the minimum and to something sane.
    fn sanitized(mut self) -> Self {
        let fix = |v: f64, min: f64, def: f64| {
            if v.is_finite() {
                v.clamp(min, 16_384.0)
            } else {
                def
            }
        };
        self.width = fix(self.width, MIN_SIZE.0, DEFAULT_SIZE.0);
        self.height = fix(self.height, MIN_SIZE.1, DEFAULT_SIZE.1);
        self
    }

    /// Drops a saved position whose title bar would not be on any of `monitors`
    /// (`(x, y, width, height)` in physical pixels).
    pub fn on_monitors(mut self, monitors: &[(i32, i32, u32, u32)]) -> Self {
        if let (Some(x), Some(y)) = (self.x, self.y) {
            // A point inside the title bar, a little in from the left edge.
            let (px, py) = (x.saturating_add(48), y.saturating_add(16));
            let visible = monitors.iter().any(|&(mx, my, mw, mh)| {
                px >= mx
                    && py >= my
                    && i64::from(px) < i64::from(mx) + i64::from(mw)
                    && i64::from(py) < i64::from(my) + i64::from(mh)
            });
            if !visible {
                self.x = None;
                self.y = None;
            }
        } else {
            self.x = None;
            self.y = None;
        }
        self
    }
}

/// Loads, tracks and saves the geometry.
pub struct WindowState {
    path: PathBuf,
    current: Mutex<WindowGeometry>,
}

impl WindowState {
    /// Reads `<local_dir>\ui-state.json`; a missing or unreadable file gives the defaults.
    pub fn load(local_dir: &Path) -> WindowState {
        let path = local_dir.join("ui-state.json");
        let geometry = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<WindowGeometry>(&b).ok())
            .unwrap_or_default()
            .sanitized();
        WindowState {
            path,
            current: Mutex::new(geometry),
        }
    }

    /// The geometry to restore, with an off-screen position dropped.
    pub fn initial(&self, monitors: &[Monitor]) -> WindowGeometry {
        let rects: Vec<_> = monitors
            .iter()
            .map(|m| {
                (
                    m.position().x,
                    m.position().y,
                    m.size().width,
                    m.size().height,
                )
            })
            .collect();
        self.get().on_monitors(&rects)
    }

    fn get(&self) -> WindowGeometry {
        *self.current.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Records the window's current geometry if it is in the normal (restored) state.
    pub fn track<R: Runtime>(&self, window: &WebviewWindow<R>) {
        let normal =
            !window.is_maximized().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
        if !normal {
            return;
        }
        let (Ok(pos), Ok(size), Ok(scale)) = (
            window.outer_position(),
            window.inner_size(),
            window.scale_factor(),
        ) else {
            return;
        };
        let logical = size.to_logical::<f64>(scale);
        let mut g = self.current.lock().unwrap_or_else(|p| p.into_inner());
        g.x = Some(pos.x);
        g.y = Some(pos.y);
        g.width = logical.width;
        g.height = logical.height;
    }

    /// Writes the file with the tracked geometry and the window's maximised state.
    pub fn save<R: Runtime>(&self, window: &WebviewWindow<R>) {
        let mut g = self.get();
        g.maximized = window.is_maximized().unwrap_or(false);
        let g = g.sanitized();
        if let Some(dir) = self.path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        match serde_json::to_vec_pretty(&g) {
            Ok(bytes) => {
                if let Err(e) = fs::write(&self.path, bytes) {
                    log::warn!("could not write {}: {e}", self.path.display());
                }
            }
            Err(e) => log::warn!("could not encode the window state: {e}"),
        }
    }
}

/// Applies a saved position (physical pixels) to a window that is not shown yet.
pub fn apply_position<R: Runtime>(window: &WebviewWindow<R>, g: &WindowGeometry) {
    if let (Some(x), Some(y)) = (g.x, g.y) {
        if let Err(e) = window.set_position(PhysicalPosition::new(x, y)) {
            log::warn!("could not restore the window position: {e}");
        }
    } else if let Err(e) = window.center() {
        log::debug!("could not centre the window: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_must_be_on_a_monitor() {
        let monitors = [(0, 0, 3840, 2160), (3840, 0, 1920, 1080)];
        let g = WindowGeometry {
            x: Some(100),
            y: Some(100),
            ..Default::default()
        };
        assert_eq!(g.on_monitors(&monitors).x, Some(100));
        let g = WindowGeometry {
            x: Some(4000),
            y: Some(900),
            ..Default::default()
        };
        assert_eq!(g.on_monitors(&monitors).x, Some(4000));
        let g = WindowGeometry {
            x: Some(4000),
            y: Some(1500),
            ..Default::default()
        };
        assert_eq!(g.on_monitors(&monitors).x, None);
        let g = WindowGeometry {
            x: Some(-3000),
            y: Some(10),
            ..Default::default()
        };
        assert_eq!(g.on_monitors(&monitors).y, None);
    }

    #[test]
    fn sanitizes_and_defaults() {
        let g: WindowGeometry = serde_json::from_str(r#"{"width": 100, "height": 1e9}"#).unwrap();
        let g = g.sanitized();
        assert_eq!((g.width, g.height), (960.0, 16_384.0));
        let g: WindowGeometry = serde_json::from_str("{}").unwrap();
        assert_eq!(g, WindowGeometry::default());
    }
}
