// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Test support (compiled for tests only): judging a test tone read back from an output that may
//! carry other sound.
//!
//! Endpoint loopback records everything on an output, and the person at the dev machine may be
//! using it (music, a game, a call) while a hardware test plays its tone. This module turns
//! levels measured from one capture into a verdict that accounts for that sound. It is pure code
//! on numbers and samples in memory; it never sees a device.
//!
//! It lives in `yoink-audio` as a `#[cfg(test)]` module, so it is not part of the shipped
//! recorder, and `yoink-daemon`'s hardware test includes the same file with `#[path]`, so both
//! test sets use one implementation without a dependency or a public item.
//!
//! # The arithmetic
//!
//! - **Reading.** [`level_db`] evaluates the DTFT at exactly the tone's frequency (Goertzel) with
//!   a Hann window, scaled so that a sine of amplitude `A` reads `20 log10 A` (full scale 0 dB).
//!   Tests read 0.5 s windows ([`WINDOW`] samples at 48 kHz, 2 Hz per DFT bin) in steps of
//!   0.1 s.
//! - **Neighbours.** The other sound at the tone's frequency while the tone plays is estimated
//!   from the same windows at [`NEIGHBOUR_OFFSETS_HZ`] (+-40, +-60, +-80 Hz). The Hann window's
//!   spectrum at `k` bins from its centre is bounded by `1 / (pi k (k^2 - 1))`; 40 Hz is 20 bins
//!   of a 0.5 s window, so the tone's own leakage into the nearest neighbour is at least 88 dB
//!   below the tone (98 dB at 60 Hz, 105 dB at 80 Hz): under -118 dBFS for a -30 dBFS tone,
//!   far below any sound worth measuring (the unit test `leakage_of_the_tone_into_neighbours`
//!   checks it on a synthetic tone). The neighbour estimate is the largest neighbour reading over
//!   all windows wholly inside the tone: a high quantile of the sound around the tone, which a
//!   reading at the tone's frequency rarely exceeds.
//! - **Without the tone.** The level at the tone's frequency in windows wholly before and after
//!   the tone (its largest value) catches steady sound exactly at the tone's frequency, which the
//!   neighbours would miss.
//! - The **interference estimate** is the larger of the two ([`Interference::level_db`]).
//!
//! **Level check** ([`judge_level`]). An interferer of amplitude `i` changes the reading of a
//! tone of amplitude `a` by at most `i` (amplitudes add in phase, cancel in antiphase), so with
//! `r = i / a` the reading is off by at most `-20 log10 (1 - r)` dB (the larger of the two
//! directions). The tolerance is the base tolerance plus that. Tests read the tone as the
//! **median** over the windows wholly inside the tone: a steady tone reads the same in each, the
//! median ignores the odd window where the other sound peaks, and a missing or wrong-level tone
//! moves every window. When the tolerance would exceed [`MAX_LEVEL_TOLERANCE_DB`] (3 dB, the
//! smallest error the check exists to catch: half or double the power) the check cannot mean
//! anything and the verdict is [`Verdict::NotJudgeable`]: for a base of 0.5 dB that is
//! interference above `expected - 12.0 dB`, for 1 dB above `expected - 13.7 dB`.
//!
//! **Isolation check** ([`judge_isolation`]). The other output (or track) passes when its median
//! reading at the tone's frequency while the tone plays is the required number of dB below the
//! tone, **or** not above its own interference estimate plus [`ISOLATION_MARGIN_DB`] (3 dB: the
//! estimate is a maximum over many readings, the median of readings of the same sound is below
//! it; 3 dB covers the spread when there are few readings and a tilt of the sound's spectrum
//! over +-80 Hz). A leak is a steady copy of the tone in every window, so it raises the median to
//! its own level: any leak more than 3 dB above the other sound fails. The check is not
//! judgeable when even a leak 10 dB below the tone would hide under the other sound plus the
//! margin ([`ISOLATION_MIN_LEAK_DB`]).
//!
//! **Quiet outputs.** An output is quiet when its neighbour estimate is at least
//! [`QUIET_BELOW_DB`] (40 dB) below the expected tone. A check on a quiet output is never
//! "not judgeable": sound exactly at the tone's frequency, outside the tone, with nothing around
//! it, is not someone's music but the tone in the wrong place, and fails.

/// Sample rate of every reading.
pub const RATE: f64 = 48_000.0;
/// Reading window: 0.5 s.
pub const WINDOW: usize = 24_000;
/// Step between windows: 0.1 s.
pub const STEP: usize = 4_800;
/// Where the other sound is read around the tone's frequency, in Hz.
pub const NEIGHBOUR_OFFSETS_HZ: [f64; 6] = [-80.0, -60.0, -40.0, 40.0, 60.0, 80.0];
/// The largest tolerance a level check may use before it is not judgeable.
pub const MAX_LEVEL_TOLERANCE_DB: f64 = 3.0;
/// How far above its own interference estimate the other output may read and still pass.
pub const ISOLATION_MARGIN_DB: f64 = 3.0;
/// An isolation check must be able to see a leak this many dB below the tone.
pub const ISOLATION_MIN_LEAK_DB: f64 = 10.0;
/// An output whose neighbour estimate is this far below the expected tone is quiet.
pub const QUIET_BELOW_DB: f64 = 40.0;
/// Most tries of a test whose checks were not judgeable.
pub const MAX_TRIES: usize = 3;

/// Level of `freq` in the `n` samples `x(0..n)` (floats, full scale 1.0), in dBFS of a sine's
/// amplitude, Hann window, Goertzel at exactly `freq`. -200 for fewer than two samples or
/// silence.
pub fn level_db(n: usize, x: impl Fn(usize) -> f64, freq: f64) -> f64 {
    if n < 2 {
        return -200.0;
    }
    let w = 2.0 * std::f64::consts::PI * freq / RATE;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2, mut wsum) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let win = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
        let s0 = x(i) * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
        wsum += win;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    let amp = 2.0 * power.sqrt() / wsum;
    20.0 * amp.max(1e-10).log10()
}

/// The largest reading at the neighbours of `freq` in a window.
pub fn neighbours_db(n: usize, x: impl Fn(usize) -> f64, freq: f64) -> f64 {
    NEIGHBOUR_OFFSETS_HZ
        .iter()
        .map(|d| level_db(n, &x, freq + d))
        .fold(-200.0, f64::max)
}

/// Median of `v` (-200 when empty).
pub fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => -200.0,
        m if m % 2 == 1 => v[m / 2],
        m => (v[m / 2 - 1] + v[m / 2]) / 2.0,
    }
}

/// Largest of `v` (-200 when empty).
pub fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(-200.0, f64::max)
}

/// The other sound on an output at the tone's frequency, in dBFS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interference {
    /// Largest reading at the neighbouring frequencies in the windows inside the tone.
    pub neighbours_db: f64,
    /// Largest reading at the tone's frequency in the windows without the tone.
    pub without_tone_db: f64,
}

impl Interference {
    /// Digital silence.
    pub const QUIET: Interference = Interference {
        neighbours_db: -200.0,
        without_tone_db: -200.0,
    };

    /// The estimate: the larger of the two.
    pub fn level_db(&self) -> f64 {
        self.neighbours_db.max(self.without_tone_db)
    }

    /// Whether nothing sounds around the tone's frequency (see the module notes).
    pub fn quiet(&self, expected_db: f64) -> bool {
        self.neighbours_db <= expected_db - QUIET_BELOW_DB
    }
}

/// The outcome of one check.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// The check passed; the tolerance (level) or the allowed level (isolation) it used.
    Pass(f64),
    /// The check failed, and why.
    Fail(String),
    /// The other sound is too strong for the check to mean anything, and why.
    NotJudgeable(String),
}

impl Verdict {
    pub fn is_pass(&self) -> bool {
        matches!(self, Verdict::Pass(_))
    }
}

/// The widest error, in dB, that an interferer at `interference_db` can cause on a tone at
/// `tone_db`; infinite when the interferer is as strong as the tone.
pub fn interference_error_db(tone_db: f64, interference_db: f64) -> f64 {
    let r = 10f64.powf((interference_db - tone_db) / 20.0);
    if r >= 1.0 {
        f64::INFINITY
    } else {
        -20.0 * (1.0 - r).log10()
    }
}

/// The level check: a tone expected at `expected_db` read at `measured_db`, with `base_db`
/// tolerance on a quiet output.
pub fn judge_level(
    expected_db: f64,
    measured_db: f64,
    interference: &Interference,
    base_db: f64,
) -> Verdict {
    let i = interference.level_db();
    let tolerance = base_db + interference_error_db(expected_db, i);
    if tolerance > MAX_LEVEL_TOLERANCE_DB {
        if interference.quiet(expected_db) {
            return Verdict::Fail(format!(
                "{:.1} dBFS at the tone's frequency without the tone and nothing around it \
                 ({:.1} dBFS): the tone is in the wrong place",
                interference.without_tone_db, interference.neighbours_db
            ));
        }
        return Verdict::NotJudgeable(format!(
            "other sound at {i:.1} dBFS, within {:.1} dB of the tone at {expected_db:.1} dBFS",
            expected_db - i
        ));
    }
    let off = measured_db - expected_db;
    if off.abs() <= tolerance {
        Verdict::Pass(tolerance)
    } else {
        Verdict::Fail(format!(
            "read {measured_db:.2} dBFS, {off:+.2} dB from {expected_db:.2}; tolerance \
             {tolerance:.2} dB with other sound at {i:.1} dBFS"
        ))
    }
}

/// The isolation check: a tone read at `tone_db` on its own output; the other output reads
/// `other_db` at the tone's frequency while it plays and carries `other` sound of its own; it
/// must be `required_db` below the tone, or no louder than its own sound.
pub fn judge_isolation(
    tone_db: f64,
    other_db: f64,
    other: &Interference,
    required_db: f64,
) -> Verdict {
    let i = other.level_db();
    let floor = i + ISOLATION_MARGIN_DB;
    if floor > tone_db - ISOLATION_MIN_LEAK_DB {
        if other.quiet(tone_db) {
            return Verdict::Fail(format!(
                "the other output has {:.1} dBFS at the tone's frequency without the tone and \
                 nothing around it ({:.1} dBFS): the tone is in the wrong place",
                other.without_tone_db, other.neighbours_db
            ));
        }
        return Verdict::NotJudgeable(format!(
            "other sound at {i:.1} dBFS on the other output would hide a leak 10 dB below the \
             tone at {tone_db:.1} dBFS"
        ));
    }
    let allowed = (tone_db - required_db).max(floor);
    if other_db <= allowed {
        Verdict::Pass(allowed)
    } else {
        Verdict::Fail(format!(
            "the other output reads {other_db:.1} dBFS at the tone's frequency, {:.1} dB below \
             the tone (required {required_db:.0}) and {:.1} dB above its own sound at {i:.1} \
             dBFS",
            tone_db - other_db,
            other_db - i
        ))
    }
}

/// The checks of one hardware test over its tries: a check passes once it was judged and
/// passed; a failure panics at once (a check that ran always asserts); a check that was never
/// judgeable in [`MAX_TRIES`] tries is reported by [`Checks::finish`] with a `SKIPPED` line.
pub struct Checks {
    checks: Vec<(&'static str, bool, String)>,
}

impl Checks {
    pub fn new(names: &[&'static str]) -> Self {
        Self {
            checks: names.iter().map(|&n| (n, false, String::new())).collect(),
        }
    }

    /// Records the verdict of check `name` in this try; panics on a failure.
    pub fn record(&mut self, name: &str, v: &Verdict) {
        let c = self
            .checks
            .iter_mut()
            .find(|c| c.0 == name)
            .expect("a known check");
        match v {
            Verdict::Pass(_) => c.1 = true,
            Verdict::Fail(why) => panic!("the {name} check failed: {why}"),
            Verdict::NotJudgeable(why) => {
                if !c.1 {
                    c.2 = why.clone();
                }
            }
        }
    }

    /// Whether every check has passed.
    pub fn done(&self) -> bool {
        self.checks.iter().all(|c| c.1)
    }

    /// Prints a `SKIPPED` line for every check that was never judgeable.
    pub fn finish(&self) {
        for (name, passed, why) in &self.checks {
            if !passed {
                println!("SKIPPED the {name} check after {MAX_TRIES} tries: {why}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Interference {
        Interference::QUIET
    }

    fn sound(db: f64) -> Interference {
        Interference {
            neighbours_db: db,
            without_tone_db: db,
        }
    }

    #[test]
    fn quiet_output_exact_tone_passes() {
        let v = judge_level(-30.0, -30.0, &quiet(), 0.5);
        assert!(
            matches!(v, Verdict::Pass(t) if (t - 0.5).abs() < 1e-6),
            "{v:?}"
        );
        assert!(judge_level(-30.0, -29.6, &quiet(), 0.5).is_pass());
    }

    #[test]
    fn quiet_output_tone_two_db_off_fails() {
        for m in [-32.0, -28.0] {
            assert!(matches!(
                judge_level(-30.0, m, &quiet(), 0.5),
                Verdict::Fail(_)
            ));
            assert!(matches!(
                judge_level(-30.0, m, &quiet(), 1.0),
                Verdict::Fail(_)
            ));
        }
    }

    #[test]
    fn missing_tone_on_quiet_output_fails() {
        assert!(matches!(
            judge_level(-30.0, -200.0, &quiet(), 1.0),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn interference_20_db_below_widens_tolerance() {
        // r = 0.1: 0.5 + 0.915 = 1.415 dB.
        let v = judge_level(-30.0, -30.7, &sound(-50.0), 0.5);
        let Verdict::Pass(t) = v else { panic!("{v:?}") };
        assert!((t - 1.415).abs() < 0.001, "{t}");
        assert!(judge_level(-30.0, -29.3, &sound(-50.0), 0.5).is_pass());
        // Still fails beyond the widened tolerance.
        assert!(matches!(
            judge_level(-30.0, -31.5, &sound(-50.0), 0.5),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn interference_3_db_below_is_not_judgeable() {
        assert!(matches!(
            judge_level(-30.0, -28.0, &sound(-33.0), 0.5),
            Verdict::NotJudgeable(_)
        ));
        assert!(matches!(
            judge_level(-30.0, -30.0, &sound(-33.0), 1.0),
            Verdict::NotJudgeable(_)
        ));
    }

    #[test]
    fn judgeable_threshold_follows_from_the_tolerance() {
        // Base 0.5 dB: judgeable up to 12.0 dB below the tone; base 1 dB: up to 13.7 dB.
        assert!(judge_level(-30.0, -30.0, &sound(-42.1), 0.5).is_pass());
        assert!(matches!(
            judge_level(-30.0, -30.0, &sound(-41.9), 0.5),
            Verdict::NotJudgeable(_)
        ));
        assert!(judge_level(-30.0, -30.0, &sound(-43.8), 1.0).is_pass());
        assert!(matches!(
            judge_level(-30.0, -30.0, &sound(-43.6), 1.0),
            Verdict::NotJudgeable(_)
        ));
    }

    #[test]
    fn never_not_judgeable_on_a_quiet_output() {
        // The tone's frequency is loud outside the tone, nothing around it: a misplaced tone.
        let stray = Interference {
            neighbours_db: -120.0,
            without_tone_db: -31.0,
        };
        assert!(matches!(
            judge_level(-30.0, -30.0, &stray, 0.5),
            Verdict::Fail(_)
        ));
        assert!(matches!(
            judge_isolation(-30.0, -100.0, &stray, 40.0),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn leak_20_db_down_on_quiet_output_fails() {
        assert!(matches!(
            judge_isolation(-30.0, -50.0, &quiet(), 40.0),
            Verdict::Fail(_)
        ));
        assert!(matches!(
            judge_isolation(-30.0, -50.0, &quiet(), 60.0),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn quiet_other_output_passes() {
        assert_eq!(
            judge_isolation(-30.0, -200.0, &quiet(), 60.0),
            Verdict::Pass(-90.0)
        );
        assert!(judge_isolation(-30.0, -75.0, &sound(-140.0), 40.0).is_pass());
    }

    #[test]
    fn other_sound_at_minus_45_without_leak_passes() {
        // The median reading of the other sound at the tone's frequency is at or below its
        // estimate (a maximum); even 2 dB above it passes.
        assert!(judge_isolation(-30.0, -47.0, &sound(-45.0), 40.0).is_pass());
        assert_eq!(
            judge_isolation(-30.0, -43.0, &sound(-45.0), 60.0),
            Verdict::Pass(-42.0)
        );
    }

    #[test]
    fn leak_at_minus_30_on_output_with_sound_at_minus_45_fails() {
        assert!(matches!(
            judge_isolation(-30.0, -30.0, &sound(-45.0), 40.0),
            Verdict::Fail(_)
        ));
        // A leak 10 dB below the tone is still seen there.
        assert!(matches!(
            judge_isolation(-30.0, -40.0, &sound(-45.0), 40.0),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn isolation_not_judgeable_under_loud_sound() {
        assert!(matches!(
            judge_isolation(-30.0, -36.0, &sound(-36.0), 40.0),
            Verdict::NotJudgeable(_)
        ));
    }

    /// A synthetic -30 dBFS tone at the test frequencies: it reads -30.00 in a 0.5 s window, and
    /// its leakage into the neighbours stays at least 85 dB below it.
    #[test]
    fn leakage_of_the_tone_into_neighbours() {
        for f in [1187.0, 1433.0] {
            let a = 10f64.powf(-30.0 / 20.0);
            let x = |i: usize| a * (2.0 * std::f64::consts::PI * f * i as f64 / RATE + 0.3).sin();
            let l = level_db(WINDOW, x, f);
            assert!((l + 30.0).abs() < 0.01, "{l}");
            let n = neighbours_db(WINDOW, x, f);
            println!("{f} Hz: tone {l:.3} dBFS, largest neighbour reading {n:.1} dBFS");
            assert!(n < -30.0 - 85.0, "leakage {n} dBFS");
        }
    }

    #[test]
    fn interference_adds_at_most_its_amplitude() {
        // A tone at -30 with an interferer 20 dB down at the same frequency, in and out of phase:
        // the reading stays within the error bound.
        let bound = interference_error_db(-30.0, -50.0);
        for phase in [0.0, std::f64::consts::PI] {
            let a = 10f64.powf(-30.0 / 20.0);
            let b = 10f64.powf(-50.0 / 20.0);
            let w = 2.0 * std::f64::consts::PI * 1187.0 / RATE;
            let x = |i: usize| a * (w * i as f64).sin() + b * (w * i as f64 + phase).sin();
            let l = level_db(WINDOW, x, 1187.0);
            assert!((l + 30.0).abs() <= bound + 1e-3, "{l} vs bound {bound}");
            assert!((l + 30.0).abs() >= bound * 0.8, "{l}");
        }
    }

    #[test]
    fn median_and_max() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[]), -200.0);
        assert_eq!(max(&[-5.0, -3.0]), -3.0);
    }
    #[test]
    fn checks_pass_after_a_not_judgeable_try() {
        let mut c = Checks::new(&["level", "isolation"]);
        c.record("level", &Verdict::NotJudgeable("loud".into()));
        c.record("isolation", &Verdict::Pass(-90.0));
        assert!(!c.done());
        c.record("level", &Verdict::Pass(0.5));
        // A later not-judgeable try does not undo a pass.
        c.record("isolation", &Verdict::NotJudgeable("loud".into()));
        assert!(c.done());
    }

    #[test]
    #[should_panic(expected = "the level check failed")]
    fn checks_panic_on_a_failure() {
        let mut c = Checks::new(&["level"]);
        c.record("level", &Verdict::Fail("2 dB off".into()));
    }
}
