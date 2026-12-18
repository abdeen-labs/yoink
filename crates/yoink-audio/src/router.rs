// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Routing: which process goes to which track, and which process-loopback feeds to open
//! (architecture 8.3). [`plan`] is a pure function of the process table, the session-holding pids
//! and the policy.
//!
//! Ownership is decided per process by walking from the process up through its ancestors
//! (nearest first, PID-reuse-safe through [`ProcessTable::parent`]): the first comms root or game
//! root met decides. So a game started by Discord belongs to Game, and Discord started by a game
//! launcher belongs to Comms. Processes that are neither are "other" apps on the Game track when
//! the Game track records everything else, unless they or an ancestor are excluded by exe name or
//! are one of the engine's own processes.

use std::collections::{HashMap, HashSet};

use yoink_media::TrackId;
use yoink_win::ProcessTable;

use crate::RoutingPolicy;

/// How far an include-mode process-loopback client reaches down the target's process tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeReach {
    /// The target and its direct children only.
    DirectChildren,
    /// The target and every descendant.
    AllDescendants,
}

/// The reach of include-mode process loopback, measured on the dev machine (Windows 11 Pro N
/// build 26300) by the hardware test `hw_tree_reach`: with helper P (silent) -> C -> G, a feed on
/// P captured a -30 dBFS tone played by its child C at -30.0 dBFS, and nothing at all of the same
/// tone played by its grandchild G (while a feed on G itself heard it at -30.0 dBFS). That matches
/// the reference measurement on build 26340. The test is the guard that this constant matches the
/// running build.
pub const TREE_REACH: TreeReach = TreeReach::DirectChildren;

/// Exe names of audio routers: programs that render other applications' audio again from their
/// own process. Recording one of them as an "other" app records everything it routes a second
/// time (with its own delay), comms included, so they belong on the exclusion list (D-10).
///
/// `elgato.wavelink.exe` was observed on the dev machine: it holds a render session and, with the
/// default output set to "System (Elgato Virtual Audio)", a feed on it captured another
/// process's test tone at full level. The other names are those the vendors' programs run as,
/// not verified on this machine. [`RoutingPolicy::default`] excludes all of them; the daemon's
/// settings default should too.
pub const KNOWN_AUDIO_ROUTERS: &[&str] = &[
    "elgato.wavelink.exe",
    "wavelink.exe",
    "steelseriessonar.exe",
    "voicemeeter.exe",
    "voicemeeter_x64.exe",
    "voicemeeterpro.exe",
    "voicemeeterpro_x64.exe",
    "voicemeeter8.exe",
    "voicemeeter8x64.exe",
];

/// Identity of a feed: a process id together with the process creation time, so that a reused
/// pid is a different feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FeedKey {
    /// Process id.
    pub pid: u32,
    /// Process creation FILETIME; 0 when unknown.
    pub created: u64,
}

/// One process-loopback feed of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFeed {
    /// The process the feed targets.
    pub key: FeedKey,
    /// Game or Comms.
    pub track: TrackId,
    /// Exe name of the process.
    pub exe: String,
    /// Whether the process is a comms root or the game root (opened even without a session).
    pub root: bool,
}

/// A process that holds audio (or is a root) but cannot be captured without also capturing a
/// process of another track or a process that must not be recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedProcess {
    /// Process id.
    pub pid: u32,
    /// Exe name.
    pub exe: String,
    /// The track it belongs to.
    pub track: TrackId,
}

/// Result of [`plan`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoutingPlan {
    /// Feeds to run, sorted by track, then depth in the process tree, then pid.
    pub feeds: Vec<PlannedFeed>,
    /// One entry per session-holding process, in the order given: the track it goes to, or None
    /// when it is not recorded.
    pub ownership: Vec<(u32, Option<TrackId>)>,
    /// What the Game track records, for display.
    pub game_description: String,
    /// What the Comms track records, for display.
    pub comms_description: String,
    /// Processes left out by the leak guard (also named in the descriptions). Addition to the
    /// contract.
    pub skipped: Vec<SkippedProcess>,
}

/// Feeds to open and close to go from the running set to a plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanDiff {
    /// Planned feeds that are not running.
    pub open: Vec<PlannedFeed>,
    /// Running feeds that are not planned.
    pub close: Vec<(FeedKey, TrackId)>,
}

impl PlanDiff {
    /// Whether nothing changes.
    pub fn is_empty(&self) -> bool {
        self.open.is_empty() && self.close.is_empty()
    }
}

impl RoutingPlan {
    /// The (key, track) pairs of the planned feeds.
    pub fn keys(&self) -> Vec<(FeedKey, TrackId)> {
        self.feeds.iter().map(|f| (f.key, f.track)).collect()
    }

    /// What to open and close, given the feeds that are running. A feed whose process moved to
    /// the other track is closed and opened again.
    pub fn diff(&self, running: &[(FeedKey, TrackId)]) -> PlanDiff {
        let planned: HashSet<(FeedKey, TrackId)> = self.keys().into_iter().collect();
        let running_set: HashSet<(FeedKey, TrackId)> = running.iter().copied().collect();
        PlanDiff {
            open: self
                .feeds
                .iter()
                .filter(|f| !running_set.contains(&(f.key, f.track)))
                .cloned()
                .collect(),
            close: running
                .iter()
                .filter(|k| !planned.contains(k))
                .copied()
                .collect(),
        }
    }
}

/// Classification of one process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// A comms root or below one (nearest root).
    Comms,
    /// The game root or below it (nearest root).
    Game,
    /// An "other" app recorded on Game.
    Other,
    /// Never recorded: own process, or excluded by exe name in "other" mode.
    Excluded,
    /// Not recorded (game-only mode, not part of the game).
    Unowned,
}

impl Class {
    fn track(self) -> Option<TrackId> {
        match self {
            Class::Comms => Some(TrackId::Comms),
            Class::Game | Class::Other => Some(TrackId::Game),
            Class::Excluded | Class::Unowned => None,
        }
    }
}

struct Ctx<'a> {
    table: &'a ProcessTable,
    comms_apps: HashSet<String>,
    exclude: HashSet<String>,
    own: HashSet<u32>,
    game_root: Option<u32>,
    other_mode: bool,
    children: HashMap<u32, Vec<u32>>,
    class_cache: HashMap<u32, Class>,
}

impl<'a> Ctx<'a> {
    fn new(table: &'a ProcessTable, policy: &'a RoutingPolicy) -> Self {
        let own: HashSet<u32> = policy.own_pids.iter().copied().collect();
        let game_root = policy
            .game_pid
            .filter(|&p| table.get(p).is_some() && !own.contains(&p));
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for e in table.entries() {
            if let Some(p) = table.parent(e.pid) {
                children.entry(p.pid).or_default().push(e.pid);
            }
        }
        for v in children.values_mut() {
            v.sort_unstable();
            v.dedup();
        }
        Self {
            table,
            comms_apps: policy.comms_apps.iter().map(|s| s.to_lowercase()).collect(),
            exclude: policy.exclude.iter().map(|s| s.to_lowercase()).collect(),
            own,
            game_root,
            // No game detected (or the game's process is gone): Game records every other app
            // (D-22).
            other_mode: policy.game_all_other || game_root.is_none(),
            children,
            class_cache: HashMap::new(),
        }
    }

    fn is_comms_root(&self, pid: u32) -> bool {
        let Some(e) = self.table.get(pid) else {
            return false;
        };
        !self.own.contains(&pid)
            && self.comms_apps.contains(&e.exe)
            && self.table.parent(pid).is_none_or(|p| p.exe != e.exe)
    }

    fn class(&mut self, pid: u32) -> Class {
        if let Some(&c) = self.class_cache.get(&pid) {
            return c;
        }
        let c = self.classify(pid);
        self.class_cache.insert(pid, c);
        c
    }

    fn classify(&self, pid: u32) -> Class {
        let Some(entry) = self.table.get(pid) else {
            return Class::Unowned;
        };
        let mut chain = vec![entry];
        chain.extend(self.table.ancestors(pid));
        if chain.iter().any(|e| self.own.contains(&e.pid)) {
            return Class::Excluded;
        }
        for e in &chain {
            if self.is_comms_root(e.pid) {
                return Class::Comms;
            }
            if Some(e.pid) == self.game_root {
                return Class::Game;
            }
        }
        if self.other_mode {
            if chain.iter().any(|e| self.exclude.contains(&e.exe)) {
                Class::Excluded
            } else {
                Class::Other
            }
        } else {
            Class::Unowned
        }
    }

    fn depth(&self, pid: u32) -> usize {
        self.table.ancestors(pid).len()
    }

    /// Processes a feed on `pid` captures.
    fn coverage(&self, pid: u32, reach: TreeReach) -> Vec<u32> {
        let mut out = vec![pid];
        match reach {
            TreeReach::DirectChildren => {
                if let Some(c) = self.children.get(&pid) {
                    out.extend(c.iter().copied());
                }
            }
            TreeReach::AllDescendants => {
                let mut seen: HashSet<u32> = HashSet::from([pid]);
                let mut i = 0;
                while i < out.len() {
                    if let Some(c) = self.children.get(&out[i]) {
                        for &k in c {
                            if seen.insert(k) {
                                out.push(k);
                            }
                        }
                    }
                    i += 1;
                }
            }
        }
        out
    }
}

/// Computes the routing plan. `session_pids` are the processes that hold an audio session on an
/// active render endpoint (system-sounds and expired sessions and pid 0 already removed); a pid
/// that is not in `table` is reported as unowned.
pub fn plan(
    table: &ProcessTable,
    session_pids: &[u32],
    policy: &RoutingPolicy,
    reach: TreeReach,
) -> RoutingPlan {
    let mut cx = Ctx::new(table, policy);

    // Session holders, deduplicated, in the order given.
    let mut sessions: Vec<u32> = Vec::with_capacity(session_pids.len());
    for &p in session_pids {
        if p != 0 && !sessions.contains(&p) {
            sessions.push(p);
        }
    }
    let ownership: Vec<(u32, Option<TrackId>)> =
        sessions.iter().map(|&p| (p, cx.class(p).track())).collect();

    // Roots, in table order.
    let comms_roots: Vec<u32> = table
        .entries()
        .iter()
        .map(|e| e.pid)
        .filter(|&p| cx.is_comms_root(p))
        .collect();

    let mut feeds = Vec::new();
    let mut skipped = Vec::new();
    for track in [TrackId::Game, TrackId::Comms] {
        let enabled = match track {
            TrackId::Game => policy.game_enabled,
            _ => policy.comms_enabled,
        };
        if !enabled {
            continue;
        }
        let roots: Vec<u32> = match track {
            TrackId::Game => cx.game_root.into_iter().collect(),
            _ => comms_roots.clone(),
        };
        let mut candidates: Vec<(usize, u32, bool)> = Vec::new();
        for &r in &roots {
            if cx.class(r).track() == Some(track) {
                candidates.push((cx.depth(r), r, true));
            }
        }
        for &(p, t) in &ownership {
            if t == Some(track) && table.get(p).is_some() && !roots.contains(&p) {
                candidates.push((cx.depth(p), p, false));
            }
        }
        candidates.sort_unstable();
        let mut covered: HashSet<u32> = HashSet::new();
        for (_, pid, root) in candidates {
            if covered.contains(&pid) {
                continue;
            }
            let cov = cx.coverage(pid, reach);
            let leaks = cov.iter().any(|&x| cx.class(x).track() != Some(track));
            let entry = table.get(pid).expect("candidate is in the table");
            if leaks {
                skipped.push(SkippedProcess {
                    pid,
                    exe: entry.exe.clone(),
                    track,
                });
                continue;
            }
            feeds.push(PlannedFeed {
                key: FeedKey {
                    pid,
                    created: entry.created,
                },
                track,
                exe: entry.exe.clone(),
                root,
            });
            covered.extend(cov);
        }
    }

    // Descriptions.
    let skipped_names = |track: TrackId| -> String {
        let mut names: Vec<&str> = skipped
            .iter()
            .filter(|s| s.track == track)
            .map(|s| s.exe.as_str())
            .collect();
        names.dedup();
        if names.is_empty() {
            String::new()
        } else {
            format!("; not recorded to avoid leaks: {}", names.join(", "))
        }
    };
    let game_description = if !policy.game_enabled {
        "Disabled".to_string()
    } else if cx.other_mode {
        let n = ownership
            .iter()
            .filter(|(_, t)| *t == Some(TrackId::Game))
            .count();
        format!("All other apps ({n}){}", skipped_names(TrackId::Game))
    } else {
        let exe = cx
            .game_root
            .and_then(|p| table.get(p))
            .map(|e| e.exe.clone())
            .unwrap_or_default();
        format!("{exe}{}", skipped_names(TrackId::Game))
    };
    let comms_description = if !policy.comms_enabled {
        "Disabled".to_string()
    } else {
        // Distinct root exe names, in the order of the policy's list.
        let mut names: Vec<String> = Vec::new();
        for app in &policy.comms_apps {
            let app = app.to_lowercase();
            let running = comms_roots
                .iter()
                .any(|&r| table.get(r).is_some_and(|e| e.exe == app));
            if running && !names.contains(&app) {
                names.push(app);
            }
        }
        if names.is_empty() {
            format!("Not running{}", skipped_names(TrackId::Comms))
        } else {
            format!("{}{}", names.join(", "), skipped_names(TrackId::Comms))
        }
    };

    feeds.sort_by_key(|f| (f.track.index(), cx.depth(f.key.pid), f.key.pid));
    RoutingPlan {
        feeds,
        ownership,
        game_description,
        comms_description,
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_win::ProcessEntry;

    const BOTH: [TreeReach; 2] = [TreeReach::DirectChildren, TreeReach::AllDescendants];

    fn p(pid: u32, parent_pid: u32, exe: &str) -> ProcessEntry {
        ProcessEntry {
            pid,
            parent_pid,
            exe: exe.to_string(),
            // Creation time increases with pid unless a test says otherwise.
            created: 1000 + pid as u64,
        }
    }

    fn base() -> Vec<ProcessEntry> {
        vec![
            ProcessEntry {
                pid: 4,
                parent_pid: 0,
                exe: "system".into(),
                created: 1,
            },
            p(50, 4, "winlogon.exe"),
            p(100, 50, "explorer.exe"),
        ]
    }

    fn table(extra: Vec<ProcessEntry>) -> ProcessTable {
        let mut v = base();
        v.extend(extra);
        ProcessTable::from_entries(v)
    }

    fn policy() -> RoutingPolicy {
        RoutingPolicy {
            comms_apps: vec![
                "discord.exe".into(),
                "discordptb.exe".into(),
                "discordcanary.exe".into(),
            ],
            exclude: vec!["sonar.exe".into()],
            ..RoutingPolicy::default()
        }
    }

    fn feeds(plan: &RoutingPlan, track: TrackId) -> Vec<u32> {
        plan.feeds
            .iter()
            .filter(|f| f.track == track)
            .map(|f| f.key.pid)
            .collect()
    }

    fn owner(plan: &RoutingPlan, pid: u32) -> Option<TrackId> {
        plan.ownership
            .iter()
            .find(|(p, _)| *p == pid)
            .expect("pid in ownership")
            .1
    }

    fn discord_tree() -> Vec<ProcessEntry> {
        vec![
            p(200, 100, "discord.exe"),
            p(201, 200, "discord.exe"),
            p(202, 200, "discord.exe"),
            p(203, 200, "discord.exe"),
            p(210, 202, "discord.exe"),
        ]
    }

    #[test]
    fn discord_tree_and_ptb() {
        let mut v = discord_tree();
        v.extend([p(300, 100, "discordptb.exe"), p(301, 300, "discordptb.exe")]);
        let t = table(v);
        for reach in BOTH {
            // The session lives in a child.
            let plan = plan(&t, &[203, 301], &policy(), reach);
            assert_eq!(feeds(&plan, TrackId::Comms), [200, 300], "{reach:?}");
            assert!(feeds(&plan, TrackId::Game).is_empty());
            assert_eq!(owner(&plan, 203), Some(TrackId::Comms));
            assert_eq!(owner(&plan, 301), Some(TrackId::Comms));
            assert_eq!(plan.comms_description, "discord.exe, discordptb.exe");
            assert_eq!(plan.game_description, "All other apps (0)");
            assert!(plan.feeds.iter().all(|f| f.root));
            assert!(plan.skipped.is_empty());

            // A grandchild of the root holds the session.
            let plan = super::plan(&t, &[210], &policy(), reach);
            let want: &[u32] = match reach {
                TreeReach::DirectChildren => &[200, 300, 210],
                TreeReach::AllDescendants => &[200, 300],
            };
            assert_eq!(feeds(&plan, TrackId::Comms), want, "{reach:?}");
        }
        // Roots get feeds before they hold any session.
        let plan = plan(&t, &[], &policy(), TreeReach::DirectChildren);
        assert_eq!(feeds(&plan, TrackId::Comms), [200, 300]);
        assert_eq!(plan.feeds[0].key.created, 1200);
    }

    #[test]
    fn game_started_by_a_launcher() {
        let t = table(vec![
            p(400, 100, "launcher.exe"),
            p(401, 400, "game.exe"),
            p(402, 401, "helper.exe"),
            p(403, 401, "worker.exe"),
            p(404, 403, "audio.exe"),
            p(450, 100, "spotify.exe"),
        ]);
        let pol = RoutingPolicy {
            game_pid: Some(401),
            ..policy()
        };
        for reach in BOTH {
            let plan = plan(&t, &[402, 450], &pol, reach);
            assert_eq!(feeds(&plan, TrackId::Game), [401], "{reach:?}");
            assert_eq!(owner(&plan, 402), Some(TrackId::Game));
            assert_eq!(owner(&plan, 450), None); // game-only mode
            assert_eq!(plan.game_description, "game.exe");
            assert_eq!(plan.comms_description, "Not running");
            assert!(plan.feeds[0].root);

            // A grandchild holds a session.
            let plan = super::plan(&t, &[404], &pol, reach);
            let want: &[u32] = match reach {
                TreeReach::DirectChildren => &[401, 404],
                TreeReach::AllDescendants => &[401],
            };
            assert_eq!(feeds(&plan, TrackId::Game), want, "{reach:?}");
            assert_eq!(owner(&plan, 404), Some(TrackId::Game));
        }
        // With "all other" the rest is added.
        let pol = RoutingPolicy {
            game_all_other: true,
            ..pol
        };
        let plan = plan(&t, &[402, 450], &pol, TreeReach::DirectChildren);
        assert_eq!(feeds(&plan, TrackId::Game), [450, 401]);
        assert_eq!(owner(&plan, 450), Some(TrackId::Game));
        assert_eq!(plan.game_description, "All other apps (2)");
    }

    #[test]
    fn all_other_mode_with_a_browser() {
        let t = table(vec![
            p(500, 100, "chrome.exe"),
            p(501, 500, "chrome.exe"),
            p(502, 500, "chrome.exe"),
            p(510, 100, "spotify.exe"),
        ]);
        for reach in BOTH {
            let plan = plan(&t, &[501, 510, 501], &policy(), reach);
            // No game detected: everything else goes to Game; the browser's audio lives in a
            // utility child, which gets the feed (the browser root has no session).
            assert_eq!(feeds(&plan, TrackId::Game), [510, 501], "{reach:?}");
            assert_eq!(plan.ownership.len(), 2);
            assert_eq!(plan.game_description, "All other apps (2)");
            assert!(plan.feeds.iter().all(|f| !f.root));
        }
        // The browser root itself also plays: one feed on it covers the child.
        let plan = plan(&t, &[501, 500], &policy(), TreeReach::DirectChildren);
        assert_eq!(feeds(&plan, TrackId::Game), [500]);
    }

    #[test]
    fn exclusion_by_exe_by_ancestor_and_own_pids() {
        let t = table(vec![
            p(600, 100, "sonar.exe"),
            p(601, 600, "sonarhelper.exe"),
            p(700, 100, "yoinkd.exe"),
            p(701, 700, "ffmpeg.exe"),
            p(710, 100, "game.exe"),
        ]);
        let pol = RoutingPolicy {
            own_pids: vec![700],
            ..policy()
        };
        for reach in BOTH {
            let plan = plan(&t, &[600, 601, 700, 701, 710], &pol, reach);
            assert_eq!(owner(&plan, 600), None);
            assert_eq!(owner(&plan, 601), None);
            assert_eq!(owner(&plan, 700), None);
            assert_eq!(owner(&plan, 701), None);
            assert_eq!(owner(&plan, 710), Some(TrackId::Game));
            assert_eq!(feeds(&plan, TrackId::Game), [710]);
        }
        // An own pid is never a root either.
        let pol = RoutingPolicy {
            own_pids: vec![710],
            game_pid: Some(710),
            ..policy()
        };
        let plan = plan(&t, &[710], &pol, TreeReach::DirectChildren);
        assert!(plan.feeds.is_empty());
        assert_eq!(owner(&plan, 710), None);
    }

    #[test]
    fn exclusion_makes_a_parent_uncapturable() {
        // explorer plays a sound itself and launched Discord and Sonar: a feed on explorer would
        // record both, so it is skipped and named.
        let mut v = discord_tree();
        v.extend([p(600, 100, "sonar.exe"), p(610, 100, "spotify.exe")]);
        let t = table(v);
        for reach in BOTH {
            let plan = plan(&t, &[100, 203, 600, 610], &policy(), reach);
            assert_eq!(feeds(&plan, TrackId::Game), [610], "{reach:?}");
            assert_eq!(feeds(&plan, TrackId::Comms), [200]);
            assert_eq!(owner(&plan, 100), Some(TrackId::Game));
            assert_eq!(
                plan.skipped,
                [SkippedProcess {
                    pid: 100,
                    exe: "explorer.exe".into(),
                    track: TrackId::Game
                }]
            );
            assert_eq!(
                plan.game_description,
                "All other apps (2); not recorded to avoid leaks: explorer.exe"
            );
        }
    }

    #[test]
    fn comms_disabled_still_classifies() {
        let t = table(discord_tree());
        let pol = RoutingPolicy {
            comms_enabled: false,
            ..policy()
        };
        for reach in BOTH {
            let plan = plan(&t, &[203], &pol, reach);
            assert!(plan.feeds.is_empty());
            assert_eq!(owner(&plan, 203), Some(TrackId::Comms));
            assert_eq!(plan.comms_description, "Disabled");
            assert_eq!(plan.game_description, "All other apps (0)");
        }
    }

    #[test]
    fn game_disabled() {
        let t = table(vec![p(401, 100, "game.exe"), p(450, 100, "spotify.exe")]);
        let pol = RoutingPolicy {
            game_enabled: false,
            game_pid: Some(401),
            ..policy()
        };
        let plan = plan(&t, &[401, 450], &pol, TreeReach::DirectChildren);
        assert!(plan.feeds.is_empty());
        assert_eq!(owner(&plan, 401), Some(TrackId::Game));
        assert_eq!(owner(&plan, 450), None);
        assert_eq!(plan.game_description, "Disabled");
    }

    #[test]
    fn no_game_or_vanished_game_means_all_other() {
        let t = table(vec![p(450, 100, "spotify.exe")]);
        for game_pid in [None, Some(9999)] {
            let pol = RoutingPolicy {
                game_pid,
                ..policy()
            };
            let plan = plan(&t, &[450], &pol, TreeReach::DirectChildren);
            assert_eq!(feeds(&plan, TrackId::Game), [450]);
            assert_eq!(plan.game_description, "All other apps (1)");
        }
    }

    #[test]
    fn leak_guard_comms_app_under_the_game_launcher() {
        // The detected game is the launcher; it plays itself, runs the game, and also started
        // Discord.
        let t = table(vec![
            p(800, 100, "launcher.exe"),
            p(801, 800, "game.exe"),
            p(802, 800, "discord.exe"),
            p(803, 802, "discord.exe"),
        ]);
        let pol = RoutingPolicy {
            game_pid: Some(800),
            ..policy()
        };
        for reach in BOTH {
            let plan = plan(&t, &[800, 801, 803], &pol, reach);
            assert_eq!(owner(&plan, 800), Some(TrackId::Game));
            assert_eq!(owner(&plan, 801), Some(TrackId::Game));
            assert_eq!(owner(&plan, 803), Some(TrackId::Comms));
            assert_eq!(feeds(&plan, TrackId::Game), [801], "{reach:?}");
            assert_eq!(feeds(&plan, TrackId::Comms), [802]);
            assert_eq!(plan.skipped.len(), 1);
            assert_eq!(plan.skipped[0].pid, 800);
            assert!(
                plan.game_description
                    .starts_with("launcher.exe; not recorded")
            );
        }
        // Same in "all other" mode with no game: the launcher is an "other" app.
        let plan = plan(&t, &[800, 801, 803], &policy(), TreeReach::DirectChildren);
        assert_eq!(feeds(&plan, TrackId::Game), [801]);
        assert_eq!(plan.skipped[0].pid, 800);
        // Without Discord under it, the launcher's feed covers the game.
        let t2 = table(vec![p(800, 100, "launcher.exe"), p(801, 800, "game.exe")]);
        let plan = super::plan(&t2, &[800, 801], &pol, TreeReach::DirectChildren);
        assert_eq!(feeds(&plan, TrackId::Game), [800]);
    }

    #[test]
    fn leak_guard_game_under_a_comms_process() {
        // Discord's child launched the game (nearest root wins: the game is Game).
        let t = table(vec![
            p(900, 100, "discord.exe"),
            p(901, 900, "discord.exe"),
            p(902, 901, "game.exe"),
            p(903, 902, "gamehelper.exe"),
        ]);
        let pol = RoutingPolicy {
            game_pid: Some(902),
            ..policy()
        };
        let plan_d = plan(&t, &[901, 903], &pol, TreeReach::DirectChildren);
        assert_eq!(owner(&plan_d, 901), Some(TrackId::Comms));
        assert_eq!(owner(&plan_d, 903), Some(TrackId::Game));
        // Direct children only: the root's feed reaches 901 but not the game.
        assert_eq!(feeds(&plan_d, TrackId::Comms), [900]);
        assert_eq!(feeds(&plan_d, TrackId::Game), [902]);
        assert!(plan_d.skipped.is_empty());
        // Whole subtree: neither 900 nor 901 can be captured without the game.
        let plan_a = plan(&t, &[901, 903], &pol, TreeReach::AllDescendants);
        assert!(feeds(&plan_a, TrackId::Comms).is_empty());
        assert_eq!(feeds(&plan_a, TrackId::Game), [902]);
        let sk: Vec<u32> = plan_a.skipped.iter().map(|s| s.pid).collect();
        assert_eq!(sk, [900, 901]);
        assert_eq!(
            plan_a.comms_description,
            "discord.exe; not recorded to avoid leaks: discord.exe"
        );
    }

    #[test]
    fn pid_reuse_breaks_the_family() {
        let t = table(vec![
            // 1100 was the launcher of 1000, but pid 1100 now belongs to a newer process.
            ProcessEntry {
                pid: 1000,
                parent_pid: 1100,
                exe: "game.exe".into(),
                created: 1500,
            },
            ProcessEntry {
                pid: 1100,
                parent_pid: 100,
                exe: "launcher.exe".into(),
                created: 1900,
            },
            // A Discord child whose parent pid was reused by another discord.exe: the child is a
            // root of its own.
            ProcessEntry {
                pid: 1201,
                parent_pid: 1200,
                exe: "discord.exe".into(),
                created: 1600,
            },
            ProcessEntry {
                pid: 1200,
                parent_pid: 100,
                exe: "discord.exe".into(),
                created: 1700,
            },
        ]);
        assert!(t.parent(1000).is_none());
        let pol = RoutingPolicy {
            game_pid: Some(1100),
            ..policy()
        };
        let plan = plan(&t, &[1000, 1201], &pol, TreeReach::DirectChildren);
        assert_eq!(owner(&plan, 1000), None); // not part of the game's family
        assert_eq!(feeds(&plan, TrackId::Game), [1100]);
        assert_eq!(feeds(&plan, TrackId::Comms), [1201, 1200]);
    }

    #[test]
    fn plan_is_stable_and_diffs() {
        let mut v = discord_tree();
        v.extend([
            p(500, 100, "chrome.exe"),
            p(501, 500, "chrome.exe"),
            p(510, 100, "spotify.exe"),
        ]);
        let t = table(v);
        for reach in BOTH {
            let a = plan(&t, &[510, 501, 203], &policy(), reach);
            let b = plan(&t, &[510, 501, 203], &policy(), reach);
            assert_eq!(a, b);
            assert!(a.diff(&a.keys()).is_empty());
            // A process goes away and another appears.
            let c = plan(&t, &[501, 203, 202], &policy(), reach);
            let d = c.diff(&a.keys());
            assert!(d.open.is_empty());
            assert_eq!(
                d.close,
                [(
                    FeedKey {
                        pid: 510,
                        created: 1510
                    },
                    TrackId::Game
                )]
            );
            // A track change closes and reopens.
            let moved = vec![(a.feeds[0].key, TrackId::Comms)];
            let d = a.diff(&moved);
            assert_eq!(d.close, moved);
            assert_eq!(d.open.len(), a.feeds.len());
        }
    }

    #[test]
    fn unknown_session_pid_is_unowned() {
        let t = table(vec![]);
        let plan = plan(&t, &[0, 4242], &policy(), TreeReach::DirectChildren);
        assert_eq!(plan.ownership, [(4242, None)]);
        assert!(plan.feeds.is_empty());
    }
}
