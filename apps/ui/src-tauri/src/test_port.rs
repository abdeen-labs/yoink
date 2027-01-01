// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! A test hook: `YOINK_TEST_WEBVIEW_PORT=<port>` opens the WebView2 debugging port so the
//! end-to-end smoke test (`scripts/smoke-window.mjs`) can drive the real page. Honored only
//! in a non-default profile; an installed copy (the `default` profile) never opens a port.
//!
//! Cost in a normal run: one environment lookup at window creation.

/// The environment variable naming the debugging port.
pub const PORT_VAR: &str = "YOINK_TEST_WEBVIEW_PORT";

/// What to do with the variable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The variable is not set: a normal run.
    Off,
    /// Open the debugging port.
    Port(u16),
    /// The variable is set in the `default` profile and is ignored.
    RefusedDefaultProfile,
    /// The variable is set but is not a port number (1-65535); ignored.
    Invalid(String),
}

/// Decides from the profile and the variable's value (`None` when unset).
pub fn decide(profile: &str, value: Option<&str>) -> Decision {
    let Some(raw) = value else {
        return Decision::Off;
    };
    if profile == yoink_proto::DEFAULT_PROFILE_RELEASE {
        return Decision::RefusedDefaultProfile;
    }
    match raw.trim().parse::<u16>() {
        Ok(port) if port != 0 => Decision::Port(port),
        _ => Decision::Invalid(raw.to_owned()),
    }
}

/// Reads the variable, logs the outcome when it is set, and returns the port to open (`None`: no
/// debugging port).
pub fn from_env(profile: &str) -> Option<u16> {
    let value = std::env::var_os(PORT_VAR)?;
    let value = value.to_string_lossy();
    match decide(profile, Some(&value)) {
        Decision::Off => None,
        Decision::Port(port) => {
            log::info!("test hook: WebView2 debugging port {port} on 127.0.0.1 ({PORT_VAR})");
            Some(port)
        }
        Decision::RefusedDefaultProfile => {
            log::warn!("{PORT_VAR} is ignored in the default profile; no debugging port");
            None
        }
        Decision::Invalid(raw) => {
            log::warn!("{PORT_VAR}={raw:?} is not a port number; no debugging port");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_is_off_in_every_profile() {
        assert_eq!(decide("default", None), Decision::Off);
        assert_eq!(decide("smoke", None), Decision::Off);
    }

    #[test]
    fn default_profile_never_opens_a_port() {
        assert_eq!(
            decide("default", Some("9339")),
            Decision::RefusedDefaultProfile
        );
        assert_eq!(
            decide("default", Some("x")),
            Decision::RefusedDefaultProfile
        );
    }

    #[test]
    fn valid_ports() {
        assert_eq!(decide("smoke", Some("9339")), Decision::Port(9339));
        assert_eq!(decide("dev", Some(" 1 ")), Decision::Port(1));
        assert_eq!(decide("t", Some("65535")), Decision::Port(65535));
    }

    #[test]
    fn invalid_values() {
        for v in ["", "0", "65536", "-1", "abc", "9339x", "93.39"] {
            assert_eq!(
                decide("smoke", Some(v)),
                Decision::Invalid(v.to_owned()),
                "{v:?}"
            );
        }
    }
}
