// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Which audio track is which: roles and names from the clip's Yoink metadata when it has them,
//! else by position (Game, Comms, Mic; further tracks are `other`).

use serde::Serialize;
use yoink_mp4::{ClipInfo, TrackKind};
use yoink_proto::{ClipTrack, TrackRole};

/// Channel count reported for every track: `yoink_mp4::TrackInfo` does not carry the sample
/// entry's channel count, and Yoink always records stereo.
const ASSUMED_CHANNELS: u32 = 2;

/// One audio track of `clip_open`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrackDto {
    /// Zero-based audio track index (`0:a:<index>`).
    pub index: u32,
    /// `game`, `comms`, `mic` or `other`.
    pub role: String,
    /// Display name of the lane.
    pub name: String,
    /// Channels (always 2, see [`ASSUMED_CHANNELS`]).
    pub channels: u32,
    /// Sample rate (the track's media timescale).
    pub sample_rate: u32,
    /// The track has no samples.
    pub empty: bool,
}

fn role_str(role: TrackRole) -> &'static str {
    match role {
        TrackRole::Game => "game",
        TrackRole::Comms => "comms",
        TrackRole::Mic => "mic",
    }
}

/// The track list of the metadata JSON, if it has one: entries that parse, in any order.
fn meta_tracks(meta_json: Option<&str>) -> Vec<ClipTrack> {
    let Some(v) = meta_json.and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok()) else {
        return Vec::new();
    };
    v.get("tracks")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|e| serde_json::from_value::<ClipTrack>(e.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// A track name worth showing: not empty and not a muxer's generic handler name
/// (`SoundHandler`).
fn useful_name(name: &str) -> Option<String> {
    let n = name.trim();
    (!n.is_empty() && !n.to_lowercase().contains("handler")).then(|| n.to_owned())
}

/// The audio tracks of a clip with their roles and names.
pub fn tracks_of(info: &ClipInfo) -> Vec<TrackDto> {
    let meta = meta_tracks(info.meta_json.as_deref());
    info.tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .enumerate()
        .map(|(i, t)| {
            let index = i as u32;
            let from_meta = meta.iter().find(|m| m.index == index);
            let (role, name) = match from_meta {
                Some(m) => (
                    role_str(m.role).to_owned(),
                    useful_name(&m.name).unwrap_or_else(|| m.role.display_name().to_owned()),
                ),
                None => match TrackRole::ALL.get(i) {
                    Some(&r) => (role_str(r).to_owned(), r.display_name().to_owned()),
                    None => (
                        "other".to_owned(),
                        useful_name(&t.name).unwrap_or_else(|| format!("Audio {}", i + 1)),
                    ),
                },
            };
            TrackDto {
                index,
                role,
                name,
                channels: ASSUMED_CHANNELS,
                sample_rate: t.timescale,
                empty: t.sample_count == 0,
            }
        })
        .collect()
}
