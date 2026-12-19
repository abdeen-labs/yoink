// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Routing: which process goes to which track, and which process-loopback feeds to open
//! (architecture 8.3). [`plan`] is a pure function of the process table, the session-holding pids
//! and the policy.
//!
//! Ownership is decided per process by walking from the process up through its ancestors
//! (nearest first, PID-reuse-safe through [`ProcessTable::parent`]): the first comms root or game
//! root met decides. So a game started by Discord belongs to Game, and Discord started by a game
//! launcher belongs to Comms. Processes that are neither are "other" apps on the Game track,
//! unless they or an ancestor are excluded by exe name (the policy's list or a
//! [known audio router](KNOWN_AUDIO_ROUTERS)) or are one of the engine's own processes.
//!
//! Device mode (D-50): a track whose policy names an output device gets exactly one
//! endpoint-loopback feed on that output (when it is active) and no process feeds. Ownership is
//! computed exactly as in app mode, so the other track's routing does not change.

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

/// The reach of include-mode process loopback, measured on the dev machine (Windows 11
/// build 26300) by the hardware test `hw_tree_reach`: with helper P (silent) -> C -> G, a feed on
/// P captured a -30 dBFS tone played by its child C at -30.0 dBFS, and nothing at all of the same
/// tone played by its grandchild G (while a feed on G itself heard it at -30.0 dBFS). That matches
/// the reference measurement on build 26340. The test is the guard that this constant matches the
/// running build.
pub const TREE_REACH: TreeReach = TreeReach::DirectChildren;

/// Exe names of audio routers: programs that render other applications' audio again from their
/// own process. Recording one of them as an "other" app records everything it routes a second
/// time (with its own delay), comms included, so [`plan`] never records them, nor anything they
/// started, whatever the policy's exclusion list says (D-10).
///
/// `elgato.wavelink.exe` was observed on the dev machine: it holds a render session and, with the
/// default output set to "System (Elgato Virtual Audio)", a feed on it captured another
/// process's test tone at full level. The other names are those the vendors' programs run as,
/// not verified on this machine.
pub const KNOWN_AUDIO_ROUTERS: &[&str] = &[
    "elgato.wavelink.exe",
    "wavelink.exe",
    "steelseriessonar.exe",
    "steelseriesgg.exe",
    "audiorelay.exe",
    "voicemeeter.exe",
    "voicemeeter_x64.exe",
    "voicemeeterpro.exe",
    "voicemeeterpro_x64.exe",
    "voicemeeter8.exe",
    "voicemeeter8x64.exe",
];

/// Description of a device-mode track whose output is not an active render endpoint.
pub const OUTPUT_NOT_CONNECTED: &str = "Output not connected";

/// The output device a track records in device mode.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OutputDevice {
    /// The Windows default output (`eRender`, `eConsole`), resolved again on every plan.
    Default,
    /// A render endpoint id (`IMMDevice::GetId`).
    Id(String),
}

/// One active render endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderEndpoint {
    /// Endpoint id.
    pub id: String,
    /// Friendly name; the id when the name cannot be read.
    pub name: String,
}

/// The active render endpoints and the default one, as the supervisor last saw them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderEndpoints {
    /// Every active render endpoint.
    pub active: Vec<RenderEndpoint>,
    /// Id of the default render endpoint (console role), if there is one.
    pub default_id: Option<String>,
}

impl RenderEndpoints {
    /// The active endpoint `device` stands for now: the default output for
    /// [`OutputDevice::Default`], the endpoint with that id otherwise. `None` when it is not
    /// active (unplugged, disabled, or no default output).
    pub fn resolve(&self, device: &OutputDevice) -> Option<&RenderEndpoint> {
        let id = match device {
            OutputDevice::Default => self.default_id.as_deref()?,
            OutputDevice::Id(id) => id.as_str(),
        };
        self.active.iter().find(|e| e.id == id)
    }
}

/// One endpoint-loopback feed of a plan. Its identity is `(endpoint_id, track)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedEndpointFeed {
    /// Game or Comms.
    pub track: TrackId,
    /// The resolved endpoint id (the default output is resolved to its id).
    pub endpoint_id: String,
    /// The endpoint's friendly name.
    pub name: String,
}

/// Endpoint feeds to open and close to go from the running set to a plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointDiff {
    /// Planned endpoint feeds that are not running.
    pub open: Vec<PlannedEndpointFeed>,
    /// Running endpoint feeds (endpoint id, track) that are not planned.
    pub close: Vec<(String, TrackId)>,
}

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
    /// Process feeds to run, sorted by track, then depth in the process tree, then pid.
    pub feeds: Vec<PlannedFeed>,
    /// Endpoint-loopback feeds to run (device mode), at most one per track, Game first.
    pub endpoint_feeds: Vec<PlannedEndpointFeed>,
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

    /// What endpoint feeds to open and close, given the (endpoint id, track) of the running ones.
    /// A track whose resolved endpoint changed (another device chosen, or the Windows default
    /// moved) closes the old feed and opens a new one.
    pub fn endpoint_diff(&self, running: &[(String, TrackId)]) -> EndpointDiff {
        let planned = |id: &str, t: TrackId| {
            self.endpoint_feeds
                .iter()
                .any(|f| f.endpoint_id == id && f.track == t)
        };
        EndpointDiff {
            open: self
                .endpoint_feeds
                .iter()
                .filter(|f| {
                    !running
                        .iter()
                        .any(|(id, t)| *id == f.endpoint_id && *t == f.track)
                })
                .cloned()
                .collect(),
            close: running
                .iter()
                .filter(|(id, t)| !planned(id, *t))
                .cloned()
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
    /// Never recorded: own process, or excluded by exe name.
    Excluded,
    /// Not in the process table, so not recorded.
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
            exclude: policy
                .exclude
                .iter()
                .map(|s| s.to_lowercase())
                .chain(KNOWN_AUDIO_ROUTERS.iter().map(|s| s.to_string()))
                .collect(),
            own,
            game_root,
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
        if chain.iter().any(|e| self.exclude.contains(&e.exe)) {
            Class::Excluded
        } else {
            Class::Other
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
/// that is not in `table` is reported as unowned. `outputs` are the active render endpoints and
/// the default one, for the tracks in device mode.
pub fn plan(
    table: &ProcessTable,
    session_pids: &[u32],
    outputs: &RenderEndpoints,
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
    let mut endpoint_feeds = Vec::new();
    let mut skipped = Vec::new();
    // Device mode: the description of each track that records an output ("Output not
    // connected" when the output is not active).
    let mut device_desc: [Option<String>; 2] = [None, None];
    for track in [TrackId::Game, TrackId::Comms] {
        let (enabled, device) = match track {
            TrackId::Game => (policy.game_enabled, &policy.game_device),
            _ => (policy.comms_enabled, &policy.comms_device),
        };
        if !enabled {
            continue;
        }
        if let Some(device) = device {
            let desc = match outputs.resolve(device) {
                Some(ep) => {
                    endpoint_feeds.push(PlannedEndpointFeed {
                        track,
                        endpoint_id: ep.id.clone(),
                        name: ep.name.clone(),
                    });
                    ep.name.clone()
                }
                None => OUTPUT_NOT_CONNECTED.to_string(),
            };
            device_desc[track.index()] = Some(desc);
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
    let [game_device_desc, comms_device_desc] = device_desc;
    let game_description = if !policy.game_enabled {
        "Disabled".to_string()
    } else if let Some(d) = game_device_desc {
        d
    } else {
        let n = ownership
            .iter()
            .filter(|(_, t)| *t == Some(TrackId::Game))
            .count();
        format!(
            "All apps except Comms ({n}){}",
            skipped_names(TrackId::Game)
        )
    };
    let comms_description = if !policy.comms_enabled {
        "Disabled".to_string()
    } else if let Some(d) = comms_device_desc {
        d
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
        endpoint_feeds,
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
            let plan = plan(&t, &[203, 301], &no_outputs(), &policy(), reach);
            assert_eq!(feeds(&plan, TrackId::Comms), [200, 300], "{reach:?}");
            assert!(feeds(&plan, TrackId::Game).is_empty());
            assert_eq!(owner(&plan, 203), Some(TrackId::Comms));
            assert_eq!(owner(&plan, 301), Some(TrackId::Comms));
            assert_eq!(plan.comms_description, "discord.exe, discordptb.exe");
            assert_eq!(plan.game_description, "All apps except Comms (0)");
            assert!(plan.feeds.iter().all(|f| f.root));
            assert!(plan.skipped.is_empty());

            // A grandchild of the root holds the session.
            let plan = super::plan(&t, &[210], &no_outputs(), &policy(), reach);
            let want: &[u32] = match reach {
                TreeReach::DirectChildren => &[200, 300, 210],
                TreeReach::AllDescendants => &[200, 300],
            };
            assert_eq!(feeds(&plan, TrackId::Comms), want, "{reach:?}");
        }
        // Roots get feeds before they hold any session.
        let plan = plan(&t, &[], &no_outputs(), &policy(), TreeReach::DirectChildren);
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
            // The game's root gets a feed of its own, which covers its helper; the other apps
            // are on Game too.
            let plan = plan(&t, &[402, 450], &no_outputs(), &pol, reach);
            assert_eq!(feeds(&plan, TrackId::Game), [450, 401], "{reach:?}");
            assert_eq!(owner(&plan, 402), Some(TrackId::Game));
            assert_eq!(owner(&plan, 450), Some(TrackId::Game));
            assert_eq!(plan.game_description, "All apps except Comms (2)");
            assert_eq!(plan.comms_description, "Not running");
            assert!(plan.feeds.iter().find(|f| f.key.pid == 401).unwrap().root);

            // A grandchild holds a session.
            let plan = super::plan(&t, &[404], &no_outputs(), &pol, reach);
            let want: &[u32] = match reach {
                TreeReach::DirectChildren => &[401, 404],
                TreeReach::AllDescendants => &[401],
            };
            assert_eq!(feeds(&plan, TrackId::Game), want, "{reach:?}");
            assert_eq!(owner(&plan, 404), Some(TrackId::Game));
        }
    }

    #[test]
    fn other_apps_with_a_browser() {
        let t = table(vec![
            p(500, 100, "chrome.exe"),
            p(501, 500, "chrome.exe"),
            p(502, 500, "chrome.exe"),
            p(510, 100, "spotify.exe"),
        ]);
        for reach in BOTH {
            let plan = plan(&t, &[501, 510, 501], &no_outputs(), &policy(), reach);
            // Everything but comms goes to Game; the browser's audio lives in a utility child,
            // which gets the feed (the browser root has no session).
            assert_eq!(feeds(&plan, TrackId::Game), [510, 501], "{reach:?}");
            assert_eq!(plan.ownership.len(), 2);
            assert_eq!(plan.game_description, "All apps except Comms (2)");
            assert!(plan.feeds.iter().all(|f| !f.root));
        }
        // The browser root itself also plays: one feed on it covers the child.
        let plan = plan(
            &t,
            &[501, 500],
            &no_outputs(),
            &policy(),
            TreeReach::DirectChildren,
        );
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
            let plan = plan(&t, &[600, 601, 700, 701, 710], &no_outputs(), &pol, reach);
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
        let plan = plan(&t, &[710], &no_outputs(), &pol, TreeReach::DirectChildren);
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
            let plan = plan(&t, &[100, 203, 600, 610], &no_outputs(), &policy(), reach);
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
                "All apps except Comms (2); not recorded to avoid leaks: explorer.exe"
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
            let plan = plan(&t, &[203], &no_outputs(), &pol, reach);
            assert!(plan.feeds.is_empty());
            assert_eq!(owner(&plan, 203), Some(TrackId::Comms));
            assert_eq!(plan.comms_description, "Disabled");
            assert_eq!(plan.game_description, "All apps except Comms (0)");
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
        let plan = plan(
            &t,
            &[401, 450],
            &no_outputs(),
            &pol,
            TreeReach::DirectChildren,
        );
        assert!(plan.feeds.is_empty());
        assert_eq!(owner(&plan, 401), Some(TrackId::Game));
        assert_eq!(owner(&plan, 450), Some(TrackId::Game));
        assert_eq!(plan.game_description, "Disabled");
    }

    #[test]
    fn known_routers_are_never_recorded() {
        // An empty exclusion list: the routers, and what they started, are still left out.
        let t = table(vec![
            p(600, 100, "elgato.wavelink.exe"),
            p(601, 600, "helper.exe"),
            p(610, 100, "steelseriessonar.exe"),
            p(620, 100, "voicemeeter8x64.exe"),
            p(630, 100, "spotify.exe"),
        ]);
        let pol = RoutingPolicy {
            exclude: Vec::new(),
            ..policy()
        };
        for reach in BOTH {
            let plan = plan(&t, &[600, 601, 610, 620, 630], &no_outputs(), &pol, reach);
            for pid in [600, 601, 610, 620] {
                assert_eq!(owner(&plan, pid), None, "{pid}");
            }
            assert_eq!(feeds(&plan, TrackId::Game), [630], "{reach:?}");
            assert_eq!(plan.game_description, "All apps except Comms (1)");
        }
        // Every known router, by name.
        for (i, exe) in KNOWN_AUDIO_ROUTERS.iter().enumerate() {
            let pid = 700 + i as u32;
            let t = table(vec![p(pid, 100, exe)]);
            let plan = plan(&t, &[pid], &no_outputs(), &pol, TreeReach::DirectChildren);
            assert_eq!(owner(&plan, pid), None, "{exe}");
        }
    }

    #[test]
    fn a_vanished_game_is_ignored() {
        let t = table(vec![p(450, 100, "spotify.exe")]);
        for game_pid in [None, Some(9999)] {
            let pol = RoutingPolicy {
                game_pid,
                ..policy()
            };
            let plan = plan(&t, &[450], &no_outputs(), &pol, TreeReach::DirectChildren);
            assert_eq!(feeds(&plan, TrackId::Game), [450]);
            assert_eq!(plan.game_description, "All apps except Comms (1)");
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
            let plan = plan(&t, &[800, 801, 803], &no_outputs(), &pol, reach);
            assert_eq!(owner(&plan, 800), Some(TrackId::Game));
            assert_eq!(owner(&plan, 801), Some(TrackId::Game));
            assert_eq!(owner(&plan, 803), Some(TrackId::Comms));
            assert_eq!(feeds(&plan, TrackId::Game), [801], "{reach:?}");
            assert_eq!(feeds(&plan, TrackId::Comms), [802]);
            assert_eq!(plan.skipped.len(), 1);
            assert_eq!(plan.skipped[0].pid, 800);
            assert_eq!(
                plan.game_description,
                "All apps except Comms (2); not recorded to avoid leaks: launcher.exe"
            );
        }
        // Same with no game detected: the launcher is an "other" app.
        let plan = plan(
            &t,
            &[800, 801, 803],
            &no_outputs(),
            &policy(),
            TreeReach::DirectChildren,
        );
        assert_eq!(feeds(&plan, TrackId::Game), [801]);
        assert_eq!(plan.skipped[0].pid, 800);
        // Without Discord under it, the launcher's feed covers the game.
        let t2 = table(vec![p(800, 100, "launcher.exe"), p(801, 800, "game.exe")]);
        let plan = super::plan(
            &t2,
            &[800, 801],
            &no_outputs(),
            &pol,
            TreeReach::DirectChildren,
        );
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
        let plan_d = plan(
            &t,
            &[901, 903],
            &no_outputs(),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(owner(&plan_d, 901), Some(TrackId::Comms));
        assert_eq!(owner(&plan_d, 903), Some(TrackId::Game));
        // Direct children only: the root's feed reaches 901 but not the game.
        assert_eq!(feeds(&plan_d, TrackId::Comms), [900]);
        assert_eq!(feeds(&plan_d, TrackId::Game), [902]);
        assert!(plan_d.skipped.is_empty());
        // Whole subtree: neither 900 nor 901 can be captured without the game.
        let plan_a = plan(
            &t,
            &[901, 903],
            &no_outputs(),
            &pol,
            TreeReach::AllDescendants,
        );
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
            // 1100 was the launcher of 1000, but pid 1100 now belongs to a newer Discord.
            ProcessEntry {
                pid: 1000,
                parent_pid: 1100,
                exe: "game.exe".into(),
                created: 1500,
            },
            ProcessEntry {
                pid: 1100,
                parent_pid: 100,
                exe: "discord.exe".into(),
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
        let plan = plan(
            &t,
            &[1000, 1201],
            &no_outputs(),
            &policy(),
            TreeReach::DirectChildren,
        );
        // Not part of the new Discord's family: the game stays on Game.
        assert_eq!(owner(&plan, 1000), Some(TrackId::Game));
        assert_eq!(owner(&plan, 1201), Some(TrackId::Comms));
        assert_eq!(feeds(&plan, TrackId::Game), [1000]);
        assert_eq!(feeds(&plan, TrackId::Comms), [1201, 1100, 1200]);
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
            let a = plan(&t, &[510, 501, 203], &no_outputs(), &policy(), reach);
            let b = plan(&t, &[510, 501, 203], &no_outputs(), &policy(), reach);
            assert_eq!(a, b);
            assert!(a.diff(&a.keys()).is_empty());
            // A process goes away and another appears.
            let c = plan(&t, &[501, 203, 202], &no_outputs(), &policy(), reach);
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
        let plan = plan(
            &t,
            &[0, 4242],
            &no_outputs(),
            &policy(),
            TreeReach::DirectChildren,
        );
        assert_eq!(plan.ownership, [(4242, None)]);
        assert!(plan.feeds.is_empty());
    }

    // --- Device mode (D-50) -------------------------------------------------------------------

    const GAME_OUT: &str = "{0.0.0.00000000}.{game}";
    const CHAT_OUT: &str = "{0.0.0.00000000}.{chat}";
    const SYS_OUT: &str = "{0.0.0.00000000}.{system}";

    fn no_outputs() -> RenderEndpoints {
        RenderEndpoints::default()
    }

    /// Three active outputs as Wave Link has them; `default` is the default output's id.
    fn outputs(default: Option<&str>) -> RenderEndpoints {
        let e = |id: &str, name: &str| RenderEndpoint {
            id: id.into(),
            name: name.into(),
        };
        RenderEndpoints {
            active: vec![
                e(SYS_OUT, "System (Elgato Virtual Audio)"),
                e(GAME_OUT, "Game (Elgato Virtual Audio)"),
                e(CHAT_OUT, "Voice Chat (Elgato Virtual Audio)"),
            ],
            default_id: default.map(str::to_string),
        }
    }

    fn id(s: &str) -> Option<OutputDevice> {
        Some(OutputDevice::Id(s.into()))
    }

    fn endpoints(plan: &RoutingPlan) -> Vec<(TrackId, &str)> {
        plan.endpoint_feeds
            .iter()
            .map(|f| (f.track, f.endpoint_id.as_str()))
            .collect()
    }

    /// Discord (comms), a game started by a launcher, Spotify, and explorer, which plays itself
    /// and started Discord.
    fn mixed_table() -> ProcessTable {
        let mut v = discord_tree();
        v.extend([
            p(400, 100, "launcher.exe"),
            p(401, 400, "game.exe"),
            p(450, 100, "spotify.exe"),
        ]);
        table(v)
    }

    const MIXED_SESSIONS: [u32; 4] = [100, 203, 401, 450];

    #[test]
    fn device_mode_for_the_game_track_only() {
        let t = mixed_table();
        let outs = outputs(Some(SYS_OUT));
        for game_pid in [None, Some(401)] {
            let apps = RoutingPolicy {
                game_pid,
                ..policy()
            };
            let dev = RoutingPolicy {
                game_device: id(GAME_OUT),
                ..apps.clone()
            };
            for reach in BOTH {
                let a = plan(&t, &MIXED_SESSIONS, &outs, &apps, reach);
                let d = plan(&t, &MIXED_SESSIONS, &outs, &dev, reach);
                assert_eq!(endpoints(&d), [(TrackId::Game, GAME_OUT)]);
                assert_eq!(d.endpoint_feeds[0].name, "Game (Elgato Virtual Audio)");
                assert!(feeds(&d, TrackId::Game).is_empty(), "{reach:?}");
                assert_eq!(d.game_description, "Game (Elgato Virtual Audio)");
                // Comms routing and every process's owner are exactly as in app mode.
                assert_eq!(feeds(&d, TrackId::Comms), [200]);
                assert_eq!(feeds(&d, TrackId::Comms), feeds(&a, TrackId::Comms));
                assert_eq!(d.ownership, a.ownership);
                assert_eq!(d.comms_description, "discord.exe");
                assert!(d.skipped.iter().all(|s| s.track == TrackId::Comms));
                // App mode has no endpoint feed.
                assert!(a.endpoint_feeds.is_empty());
            }
        }
    }

    #[test]
    fn device_mode_for_the_comms_track_only() {
        let t = mixed_table();
        let outs = outputs(Some(SYS_OUT));
        let apps = policy();
        let dev = RoutingPolicy {
            comms_device: id(CHAT_OUT),
            ..policy()
        };
        for reach in BOTH {
            let a = plan(&t, &MIXED_SESSIONS, &outs, &apps, reach);
            let d = plan(&t, &MIXED_SESSIONS, &outs, &dev, reach);
            assert_eq!(endpoints(&d), [(TrackId::Comms, CHAT_OUT)]);
            assert!(feeds(&d, TrackId::Comms).is_empty());
            assert_eq!(d.comms_description, "Voice Chat (Elgato Virtual Audio)");
            // Discord is still comms: it never goes to the app-mode Game track, and explorer
            // (which started Discord) is still left out by the leak guard.
            assert_eq!(owner(&d, 203), Some(TrackId::Comms));
            assert_eq!(d.ownership, a.ownership);
            assert_eq!(feeds(&d, TrackId::Game), feeds(&a, TrackId::Game));
            assert!(!feeds(&d, TrackId::Game).contains(&200));
            assert!(!feeds(&d, TrackId::Game).contains(&203));
            assert!(d.skipped.iter().any(|s| s.pid == 100));
            assert_eq!(d.game_description, a.game_description);
        }
    }

    #[test]
    fn device_mode_for_both_tracks() {
        let t = mixed_table();
        let pol = RoutingPolicy {
            game_device: id(GAME_OUT),
            comms_device: id(CHAT_OUT),
            game_pid: Some(401),
            ..policy()
        };
        let d = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(SYS_OUT)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(
            endpoints(&d),
            [(TrackId::Game, GAME_OUT), (TrackId::Comms, CHAT_OUT)]
        );
        assert!(d.feeds.is_empty());
        assert!(d.skipped.is_empty());
        assert_eq!(d.game_description, "Game (Elgato Virtual Audio)");
        assert_eq!(d.comms_description, "Voice Chat (Elgato Virtual Audio)");
        // Ownership is still reported for audio.sessions.
        assert_eq!(owner(&d, 203), Some(TrackId::Comms));
        assert_eq!(owner(&d, 401), Some(TrackId::Game));
        // Stable: diffing against itself changes nothing.
        let running: Vec<(String, TrackId)> = d
            .endpoint_feeds
            .iter()
            .map(|f| (f.endpoint_id.clone(), f.track))
            .collect();
        assert_eq!(d.endpoint_diff(&running), EndpointDiff::default());
        assert_eq!(d.endpoint_diff(&[]).open, d.endpoint_feeds);
    }

    #[test]
    fn both_tracks_on_the_same_endpoint() {
        let t = mixed_table();
        // Once by id, once as the default output that has the same id.
        let pol = RoutingPolicy {
            game_device: id(SYS_OUT),
            comms_device: Some(OutputDevice::Default),
            ..policy()
        };
        let d = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(SYS_OUT)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(
            endpoints(&d),
            [(TrackId::Game, SYS_OUT), (TrackId::Comms, SYS_OUT)]
        );
        assert_eq!(d.game_description, d.comms_description);
        // Two feeds of their own: one running on Game does not stand for the Comms one.
        let diff = d.endpoint_diff(&[(SYS_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.open.len(), 1);
        assert_eq!(diff.open[0].track, TrackId::Comms);
        assert!(diff.close.is_empty());
    }

    #[test]
    fn default_output_is_resolved_on_every_plan() {
        let t = mixed_table();
        let pol = RoutingPolicy {
            game_device: Some(OutputDevice::Default),
            ..policy()
        };
        let first = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(SYS_OUT)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(endpoints(&first), [(TrackId::Game, SYS_OUT)]);
        assert_eq!(first.game_description, "System (Elgato Virtual Audio)");
        // The Windows default output moves: the next plan moves the feed.
        let second = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(GAME_OUT)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(endpoints(&second), [(TrackId::Game, GAME_OUT)]);
        assert_eq!(second.game_description, "Game (Elgato Virtual Audio)");
        let diff = second.endpoint_diff(&[(SYS_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.close, [(SYS_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.open, second.endpoint_feeds);
        // A choice of the user moves it the same way.
        let by_id = RoutingPolicy {
            game_device: id(CHAT_OUT),
            ..pol.clone()
        };
        let third = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(GAME_OUT)),
            &by_id,
            TreeReach::DirectChildren,
        );
        let diff = third.endpoint_diff(&[(GAME_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.close, [(GAME_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.open[0].endpoint_id, CHAT_OUT);
        // Back to app mode: the endpoint feed closes, the process feeds return.
        let apps = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(GAME_OUT)),
            &policy(),
            TreeReach::DirectChildren,
        );
        let diff = apps.endpoint_diff(&[(CHAT_OUT.to_string(), TrackId::Game)]);
        assert_eq!(diff.close, [(CHAT_OUT.to_string(), TrackId::Game)]);
        assert!(diff.open.is_empty());
        assert!(!feeds(&apps, TrackId::Game).is_empty());
    }

    #[test]
    fn output_not_connected() {
        let t = mixed_table();
        let gone = "{0.0.0.00000000}.{unplugged}";
        let pol = RoutingPolicy {
            game_device: id(gone),
            comms_device: Some(OutputDevice::Default),
            ..policy()
        };
        // An id that is not active, and no default output at all.
        let d = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(None),
            &pol,
            TreeReach::DirectChildren,
        );
        assert!(d.endpoint_feeds.is_empty());
        assert!(d.feeds.is_empty(), "no process feeds instead");
        assert_eq!(d.game_description, OUTPUT_NOT_CONNECTED);
        assert_eq!(d.comms_description, "Output not connected");
        // A default id that is not in the active list (it just went away) is not connected
        // either.
        let d = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(gone)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert_eq!(endpoints(&d), []);
        // Plugged in again: found on the next plan.
        let mut outs = outputs(Some(SYS_OUT));
        outs.active.push(RenderEndpoint {
            id: gone.into(),
            name: "Headphones (USB)".into(),
        });
        let d = plan(&t, &MIXED_SESSIONS, &outs, &pol, TreeReach::DirectChildren);
        assert_eq!(
            endpoints(&d),
            [(TrackId::Game, gone), (TrackId::Comms, SYS_OUT)]
        );
        assert_eq!(d.game_description, "Headphones (USB)");
    }

    #[test]
    fn disabled_track_in_device_mode() {
        let t = mixed_table();
        let pol = RoutingPolicy {
            game_enabled: false,
            game_device: id(GAME_OUT),
            comms_enabled: false,
            comms_device: id(CHAT_OUT),
            ..policy()
        };
        let d = plan(
            &t,
            &MIXED_SESSIONS,
            &outputs(Some(SYS_OUT)),
            &pol,
            TreeReach::DirectChildren,
        );
        assert!(d.endpoint_feeds.is_empty() && d.feeds.is_empty());
        assert_eq!(d.game_description, "Disabled");
        assert_eq!(d.comms_description, "Disabled");
    }

    #[test]
    fn default_output_lookup_only_when_used() {
        assert!(!policy().records_default_output());
        let p = RoutingPolicy {
            game_device: id(GAME_OUT),
            comms_device: id(CHAT_OUT),
            ..policy()
        };
        assert!(!p.records_default_output());
        let p = RoutingPolicy {
            comms_device: Some(OutputDevice::Default),
            ..policy()
        };
        assert!(p.records_default_output());
        // A disabled track records nothing.
        let p = RoutingPolicy {
            comms_enabled: false,
            ..p
        };
        assert!(!p.records_default_output());
        let p = RoutingPolicy {
            game_device: Some(OutputDevice::Default),
            ..p
        };
        assert!(p.records_default_output());
    }

    #[test]
    fn resolve_rules() {
        let outs = outputs(Some(CHAT_OUT));
        assert_eq!(
            outs.resolve(&OutputDevice::Default).map(|e| e.id.as_str()),
            Some(CHAT_OUT)
        );
        assert_eq!(
            outs.resolve(&OutputDevice::Id(GAME_OUT.into()))
                .map(|e| e.name.as_str()),
            Some("Game (Elgato Virtual Audio)")
        );
        assert_eq!(outs.resolve(&OutputDevice::Id("x".into())), None);
        assert_eq!(no_outputs().resolve(&OutputDevice::Default), None);
    }
}
