// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Launch arguments: `yoink.exe` (clips), `yoink.exe --settings`, `yoink.exe --clip <path>`.

use std::path::Path;

use serde::Serialize;

/// Tauri event a running instance receives when the app is launched again.
pub const LAUNCH_EVENT: &str = "app://launch";

/// Which view a launch asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchView {
    /// The clip library.
    #[default]
    Clips,
    /// The settings page.
    Settings,
    /// The editor on [`LaunchArgs::clip`].
    Editor,
}

/// Payload of `launch_args()` and of the `app://launch` event.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LaunchArgs {
    /// Requested view.
    pub view: LaunchView,
    /// Clip path for the editor view.
    pub clip: Option<String>,
}

impl LaunchArgs {
    /// Parses the arguments after the program name. Unknown arguments are ignored; the last of
    /// `--settings` and `--clip` wins. A relative clip path is resolved against `cwd`.
    pub fn parse<S: AsRef<str>>(args: &[S], cwd: Option<&Path>) -> LaunchArgs {
        let mut out = LaunchArgs::default();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_ref() {
                "--settings" => {
                    out = LaunchArgs {
                        view: LaunchView::Settings,
                        clip: None,
                    };
                }
                "--clip" => {
                    if let Some(p) = args.get(i + 1).map(AsRef::as_ref)
                        && !p.trim().is_empty()
                    {
                        let path = Path::new(p);
                        let full = match cwd {
                            Some(dir) if path.is_relative() => dir.join(path),
                            _ => path.to_path_buf(),
                        };
                        out = LaunchArgs {
                            view: LaunchView::Editor,
                            clip: Some(full.to_string_lossy().into_owned()),
                        };
                        i += 1;
                    }
                }
                other => log::debug!("ignoring launch argument {other:?}"),
            }
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let none: [&str; 0] = [];
        assert_eq!(LaunchArgs::parse(&none, None), LaunchArgs::default());
        assert_eq!(
            LaunchArgs::parse(&["--settings"], None).view,
            LaunchView::Settings
        );
        let a = LaunchArgs::parse(&["--clip", r"C:\v\a.mp4"], None);
        assert_eq!(a.view, LaunchView::Editor);
        assert_eq!(a.clip.as_deref(), Some(r"C:\v\a.mp4"));
        let a = LaunchArgs::parse(&["--clip", "a.mp4"], Some(Path::new(r"D:\clips")));
        assert_eq!(a.clip.as_deref(), Some(r"D:\clips\a.mp4"));
        // A missing path is ignored.
        assert_eq!(LaunchArgs::parse(&["--clip"], None), LaunchArgs::default());
        assert_eq!(
            serde_json::to_value(LaunchArgs::default()).unwrap(),
            serde_json::json!({"view": "clips", "clip": null})
        );
    }
}
