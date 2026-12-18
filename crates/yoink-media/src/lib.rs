// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Pure Rust media core for Yoink: the time base, shared packet and snapshot types, H.264
//! bitstream utilities and the GOP ring buffer.

pub mod h264;
pub mod ring;
#[cfg(test)]
mod test_util;
mod types;

pub use ring::{ReplayRing, RingConfig, RingStats};
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn track_ids() {
        for (i, t) in TrackId::ALL.iter().enumerate() {
            assert_eq!(t.index(), i);
        }
        assert_eq!(TrackId::Game.name(), "Game");
        assert_eq!(TrackId::Comms.name(), "Comms");
        assert_eq!(TrackId::Mic.name(), "Mic");
        assert_eq!(TrackId::Game.role(), "game");
        assert_eq!(TrackId::Comms.role(), "comms");
        assert_eq!(TrackId::Mic.role(), "mic");
    }

    #[test]
    fn gop_and_chunk_bytes() {
        let gop = Gop {
            samples: vec![
                SampleRef {
                    pts: 100,
                    offset: 0,
                    len: 3,
                },
                SampleRef {
                    pts: 200,
                    offset: 3,
                    len: 2,
                },
                SampleRef {
                    pts: 300,
                    offset: 5,
                    len: 0,
                },
            ],
            data: vec![1, 2, 3, 4, 5],
        };
        assert_eq!(gop.start_pts(), 100);
        assert_eq!(gop.bytes(&gop.samples[0]), &[1, 2, 3]);
        assert_eq!(gop.bytes(&gop.samples[1]), &[4, 5]);
        assert!(gop.bytes(&gop.samples[2]).is_empty());

        let chunk = AudioChunk {
            samples: vec![SampleRef {
                pts: 0,
                offset: 1,
                len: 2,
            }],
            data: vec![9, 8, 7],
        };
        assert_eq!(chunk.bytes(&chunk.samples[0]), &[8, 7]);
    }

    #[test]
    #[should_panic]
    fn bytes_out_of_range_panics() {
        let chunk = AudioChunk {
            samples: vec![],
            data: vec![0; 4],
        };
        let _ = chunk.bytes(&SampleRef {
            pts: 0,
            offset: 3,
            len: 2,
        });
    }

    #[test]
    fn snapshot_clones_share_arenas() {
        let params = AudioParams {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            bitrate_bps: 160_000,
            asc: vec![0x11, 0x90],
        };
        let track = AudioTrackSnapshot {
            params,
            chunks: vec![],
        };
        let gop = Arc::new(Gop {
            samples: vec![SampleRef {
                pts: 0,
                offset: 0,
                len: 0,
            }],
            data: vec![],
        });
        let snap = ClipSnapshot {
            video: VideoParams {
                width: 1920,
                height: 1080,
                fps: 60,
                sps: vec![],
                pps: vec![],
            },
            gops: vec![gop.clone()],
            audio: [track.clone(), track.clone(), track],
            start_pts: 0,
            end_pts: HNS_PER_SEC,
            frame_duration: HNS_PER_SEC / 60,
        };
        let copy = snap.clone();
        assert!(Arc::ptr_eq(&copy.gops[0], &gop));
        assert_eq!(Arc::strong_count(&gop), 3);
    }

    #[test]
    fn frame_pts_exact() {
        assert_eq!(frame_pts(0, 60), 0);
        assert_eq!(frame_pts(1, 60), 166_666);
        assert_eq!(frame_pts(3, 60), 500_000);
        assert_eq!(frame_pts(60, 60), HNS_PER_SEC);
        assert_eq!(frame_pts(144, 144), HNS_PER_SEC);
        assert_eq!(frame_pts(7, 30), 2_333_333);
        // No accumulated rounding: slot n is exact even far from zero.
        let n = 60 * 60 * 24 * 365 * 240; // a year of 240 fps slots
        assert_eq!(frame_pts(n, 240), 60 * 60 * 24 * 365 * HNS_PER_SEC);
        // i64::MAX * 10^7 overflows i64 but not i128.
        let big = i64::MAX / 4;
        assert_eq!(
            frame_pts(big, 1_000_000_000),
            (big as i128 * HNS_PER_SEC as i128 / 1_000_000_000) as i64
        );
        assert_eq!(frame_pts(1 << 50, 1 << 20), (1i64 << 30) * HNS_PER_SEC);
    }

    #[test]
    fn sample_pts_exact() {
        assert_eq!(sample_pts(0), 0);
        assert_eq!(sample_pts(48_000), HNS_PER_SEC);
        assert_eq!(sample_pts(AAC_FRAME_SAMPLES as i64), 213_333);
        assert_eq!(sample_pts(3), 625);
        // 10 days of samples: i * 10^7 overflows nothing here, but larger values would in i64.
        let i = 48_000i64 * 86_400 * 10;
        assert_eq!(sample_pts(i), 86_400 * 10 * HNS_PER_SEC);
        let huge = 48_000i64 * 100_000_000_000; // i * 10^7 > i64::MAX
        assert_eq!(sample_pts(huge), 100_000_000_000 * HNS_PER_SEC);
    }

    #[test]
    fn pts_to_sample_rounds_to_nearest() {
        assert_eq!(pts_to_sample(0), 0);
        assert_eq!(pts_to_sample(HNS_PER_SEC), 48_000);
        assert_eq!(pts_to_sample(625), 3);
        // One sample is 208.33 hns: 104 rounds down, 105 rounds up.
        assert_eq!(pts_to_sample(104), 0);
        assert_eq!(pts_to_sample(105), 1);
        assert_eq!(pts_to_sample(-104), 0);
        assert_eq!(pts_to_sample(-105), -1);
        for i in [
            -1_000_003i64,
            -1,
            0,
            1,
            1023,
            1024,
            47_999,
            123_456_789,
            48_000 * 100_000_000_000,
        ] {
            assert_eq!(pts_to_sample(sample_pts(i)), i, "round trip of {i}");
        }
    }
}
