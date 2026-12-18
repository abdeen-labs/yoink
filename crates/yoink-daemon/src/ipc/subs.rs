// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Event subscriptions per client, and whether anyone watches the expensive topics.

use std::collections::BTreeMap;

use yoink_proto::ipc::Topic;

use super::handle::ClientId;

/// A set of topics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Topics(u8);

fn bit(t: Topic) -> u8 {
    match t {
        Topic::Status => 1,
        Topic::Stats => 2,
        Topic::Meters => 4,
        Topic::Clips => 8,
    }
}

impl Topics {
    /// Adds `t`.
    pub fn insert(&mut self, t: Topic) {
        self.0 |= bit(t);
    }

    /// Contains `t`.
    pub fn has(self, t: Topic) -> bool {
        self.0 & bit(t) != 0
    }

    /// No topic.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The set of `ts`.
    #[cfg(test)]
    pub fn of(ts: &[Topic]) -> Topics {
        let mut t = Topics::default();
        for &x in ts {
            t.insert(x);
        }
        t
    }
}

/// Who receives which events. `--console` counts as a permanent `stats` watcher.
#[derive(Debug, Default)]
pub struct Subscriptions {
    clients: BTreeMap<ClientId, Topics>,
    console: bool,
}

impl Subscriptions {
    /// Bookkeeping with or without the console watcher.
    pub fn new(console: bool) -> Self {
        Self {
            clients: BTreeMap::new(),
            console,
        }
    }

    /// Replaces `client`'s subscription (an empty set unsubscribes).
    pub fn set(&mut self, client: ClientId, topics: Topics) {
        if topics.is_empty() {
            self.clients.remove(&client);
        } else {
            self.clients.insert(client, topics);
        }
    }

    /// Forgets `client` (it disconnected).
    pub fn remove(&mut self, client: ClientId) {
        self.clients.remove(&client);
    }

    /// The clients subscribed to `t`.
    pub fn subscribers(&self, t: Topic) -> impl Iterator<Item = ClientId> + '_ {
        self.clients
            .iter()
            .filter(move |(_, s)| s.has(t))
            .map(|(&c, _)| c)
    }

    /// `client` is subscribed to `t`.
    pub fn has(&self, client: ClientId, t: Topic) -> bool {
        self.clients.get(&client).is_some_and(|s| s.has(t))
    }

    /// At least one client is subscribed to `t`.
    pub fn any(&self, t: Topic) -> bool {
        self.subscribers(t).next().is_some()
    }

    /// The expensive samplers (process CPU and memory, GPU counters) must run.
    pub fn stats_watched(&self) -> bool {
        self.console || self.any(Topic::Stats)
    }

    /// Meters must be computed (10 Hz).
    pub fn meters_watched(&self) -> bool {
        self.any(Topic::Meters)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_sets() {
        let t = Topics::of(&[Topic::Stats, Topic::Clips]);
        assert!(t.has(Topic::Stats) && t.has(Topic::Clips));
        assert!(!t.has(Topic::Status) && !t.has(Topic::Meters));
        assert!(Topics::default().is_empty());
    }

    #[test]
    fn sampling_follows_watchers() {
        let mut s = Subscriptions::new(false);
        assert!(!s.stats_watched() && !s.meters_watched());
        s.set(1, Topics::of(&[Topic::Status]));
        assert!(!s.stats_watched());
        s.set(2, Topics::of(&[Topic::Stats, Topic::Meters]));
        s.set(3, Topics::of(&[Topic::Stats]));
        assert!(s.stats_watched() && s.meters_watched());
        assert_eq!(s.subscribers(Topic::Stats).collect::<Vec<_>>(), [2, 3]);
        // One stats watcher unsubscribes: the other keeps it on.
        s.set(2, Topics::default());
        assert!(s.stats_watched());
        assert!(!s.meters_watched());
        // The last one disconnects: off.
        s.remove(3);
        assert!(!s.stats_watched());
        assert_eq!(s.subscribers(Topic::Status).collect::<Vec<_>>(), [1]);
        // Re-subscribing replaces the set.
        s.set(1, Topics::of(&[Topic::Meters]));
        assert!(!s.any(Topic::Status) && s.meters_watched());
        s.remove(1);
        assert!(!s.meters_watched());
        s.remove(99); // unknown client: harmless
    }

    #[test]
    fn console_is_a_stats_watcher() {
        let mut s = Subscriptions::new(true);
        assert!(s.stats_watched());
        assert!(!s.meters_watched());
        assert!(!s.any(Topic::Stats));
        s.set(1, Topics::of(&[Topic::Stats]));
        s.remove(1);
        assert!(s.stats_watched());
    }
}
