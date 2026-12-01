use alloc::vec::Vec;

#[cfg(feature = "bevy")]
use bevy_reflect::{Reflect, prelude::ReflectDefault};
use serde::{Deserialize, Serialize};

use super::NoteEvent;
use crate::dsp::mixing::FadeCurve;

/// A continuous region of recorded audio or MIDI data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct TakeRegion {
    /// Unique identifier for this recorded take.
    pub id: alloc::borrow::Cow<'static, str>,
    /// Absolute start time in the project timeline (beats).
    pub start_beat: f64,
    /// Length of this recorded region (beats).
    pub length_beats: f64,
    /// Offset into the underlying media file/buffer (beats).
    pub media_offset_beats: f64,
    /// List of notes in this region (if it's a MIDI region).
    #[serde(default)]
    pub notes: Vec<NoteEvent>,
}

impl Default for TakeRegion {
    fn default() -> Self {
        Self {
            id: alloc::borrow::Cow::default(),
            start_beat: 0.0,
            length_beats: 0.0,
            media_offset_beats: 0.0,
            notes: Vec::new(),
        }
    }
}

/// A "lane" holding multiple, potentially overlapping recorded takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct CompLane {
    /// Name of the lane (e.g. "Take 1", "Overdub A").
    pub name: alloc::borrow::Cow<'static, str>,
    /// The actual takes sitting on this lane.
    pub regions: Vec<TakeRegion>,
}

/// A selected segment from a specific take that defines what is actually played back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct CompZone {
    /// The ID of the `TakeRegion` this zone references.
    pub take_id: alloc::borrow::Cow<'static, str>,
    /// Absolute start time in the track timeline (beats).
    pub start_beat: f64,
    /// Length of this selected zone (beats).
    pub length_beats: f64,
    /// Fade-in duration for gapless crossfades (beats).
    pub fade_in_beats: f64,
    /// Fade-out duration for gapless crossfades (beats).
    pub fade_out_beats: f64,
    /// Curve shape for fade-in/out envelopes.
    #[serde(default)]
    pub fade_curve: FadeCurve,
}

impl Default for CompZone {
    fn default() -> Self {
        Self {
            take_id: alloc::borrow::Cow::Borrowed(""),
            start_beat: 0.0,
            length_beats: 0.0,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
        }
    }
}

/// Tracks all comp lanes and the final resolved comped output for a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct TrackCompingState {
    /// All takes grouped into vertical visual lanes.
    pub lanes: Vec<CompLane>,
    /// The active regions that form the final composite track.
    pub active_zones: Vec<CompZone>,
}

impl TrackCompingState {
    /// Splice an active zone at the specified beat.
    ///
    /// `crossfade_beats` is clamped to each resulting part's length so that
    /// crossfades never exceed the zone they belong to.
    pub fn splice_zone(&mut self, beat: f64, crossfade_beats: f64) {
        let mut new_zones = Vec::new();
        let mut spliced = false;
        let old_zones = core::mem::take(&mut self.active_zones);

        for zone in old_zones {
            if !spliced && beat > zone.start_beat && beat < zone.start_beat + zone.length_beats {
                // Split this zone
                let first_part_len = beat - zone.start_beat;
                let second_part_len = zone.length_beats - first_part_len;

                // Clamp crossfade to the smaller of the two parts' lengths.
                let clamped_fade_out = crossfade_beats.min(first_part_len);
                let clamped_fade_in = crossfade_beats.min(second_part_len);

                // First part
                new_zones.push(CompZone {
                    take_id: zone.take_id.clone(),
                    start_beat: zone.start_beat,
                    length_beats: first_part_len,
                    fade_in_beats: zone.fade_in_beats.min(first_part_len),
                    fade_out_beats: clamped_fade_out,
                    fade_curve: zone.fade_curve,
                });

                // Second part
                new_zones.push(CompZone {
                    take_id: zone.take_id, // Move here!
                    start_beat: beat,
                    length_beats: second_part_len,
                    fade_in_beats: clamped_fade_in,
                    fade_out_beats: zone.fade_out_beats.min(second_part_len),
                    fade_curve: zone.fade_curve,
                });
                spliced = true;
            } else {
                new_zones.push(zone); // Move here instead of clone!
            }
        }

        self.active_zones = new_zones;
    }
}

#[cfg(test)]
mod tests {
    use alloc::borrow::Cow;

    use super::*;

    #[test]
    fn test_splice_zone() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 0.0,
            length_beats: 10.0,
            fade_in_beats: 1.0,
            fade_out_beats: 1.0,
            fade_curve: FadeCurve::default(),
        });

        // Splice at beat 5.0 with crossfade 0.1
        state.splice_zone(5.0, 0.1);

        assert_eq!(state.active_zones.len(), 2);

        // First part
        assert_eq!(state.active_zones[0].take_id, "take1");
        assert_eq!(state.active_zones[0].start_beat, 0.0);
        assert_eq!(state.active_zones[0].length_beats, 5.0);
        assert_eq!(state.active_zones[0].fade_in_beats, 1.0);
        assert_eq!(state.active_zones[0].fade_out_beats, 0.1);

        // Second part
        assert_eq!(state.active_zones[1].take_id, "take1");
        assert_eq!(state.active_zones[1].start_beat, 5.0);
        assert_eq!(state.active_zones[1].length_beats, 5.0);
        assert_eq!(state.active_zones[1].fade_in_beats, 0.1);
        assert_eq!(state.active_zones[1].fade_out_beats, 1.0);
    }

    #[test]
    fn test_splice_zone_outside() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 0.0,
            length_beats: 10.0,
            fade_in_beats: 1.0,
            fade_out_beats: 1.0,
            fade_curve: FadeCurve::default(),
        });

        // Splice at beat 15.0 (outside)
        state.splice_zone(15.0, 0.1);

        assert_eq!(state.active_zones.len(), 1);
        assert_eq!(state.active_zones[0].start_beat, 0.0);
        assert_eq!(state.active_zones[0].length_beats, 10.0);
    }

    #[test]
    fn test_splice_at_boundary() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 1.0,
            length_beats: 4.0,
            ..Default::default()
        });

        // Splice exactly at start
        state.splice_zone(1.0, 0.1);
        assert_eq!(
            state.active_zones.len(),
            1,
            "Splice at exact start should do nothing"
        );

        // Splice exactly at end
        state.splice_zone(5.0, 0.1);
        assert_eq!(
            state.active_zones.len(),
            1,
            "Splice at exact end should do nothing"
        );
    }

    #[test]
    fn test_splice_multiple_times() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 0.0,
            length_beats: 12.0,
            ..Default::default()
        });

        // First splice at 4.0
        state.splice_zone(4.0, 0.1);
        // Second splice at 8.0
        state.splice_zone(8.0, 0.2);

        assert_eq!(state.active_zones.len(), 3);

        // 0.0 - 4.0
        assert_eq!(state.active_zones[0].start_beat, 0.0);
        assert_eq!(state.active_zones[0].length_beats, 4.0);
        assert_eq!(state.active_zones[0].fade_out_beats, 0.1);

        // 4.0 - 8.0
        assert_eq!(state.active_zones[1].start_beat, 4.0);
        assert_eq!(state.active_zones[1].length_beats, 4.0);
        assert_eq!(state.active_zones[1].fade_in_beats, 0.1);
        assert_eq!(state.active_zones[1].fade_out_beats, 0.2);

        // 8.0 - 12.0
        assert_eq!(state.active_zones[2].start_beat, 8.0);
        assert_eq!(state.active_zones[2].length_beats, 4.0);
        assert_eq!(state.active_zones[2].fade_in_beats, 0.2);
    }

    #[test]
    fn test_splice_with_zero_crossfade() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 0.0,
            length_beats: 10.0,
            ..Default::default()
        });

        state.splice_zone(5.0, 0.0);

        assert_eq!(state.active_zones.len(), 2);
        assert_eq!(state.active_zones[0].fade_out_beats, 0.0);
        assert_eq!(state.active_zones[1].fade_in_beats, 0.0);
    }

    #[test]
    fn test_splice_zone_short_fade() {
        let mut state = TrackCompingState::default();
        state.active_zones.push(CompZone {
            take_id: Cow::Borrowed("take1"),
            start_beat: 0.0,
            length_beats: 10.0,
            fade_in_beats: 1.0,
            fade_out_beats: 1.0,
            fade_curve: FadeCurve::default(),
        });

        // Splice at beat 0.05 with crossfade 0.1
        // First part is 0.05 long, so fade_out should be clamped to 0.05
        state.splice_zone(0.05, 0.1);

        assert_eq!(state.active_zones.len(), 2);
        assert_eq!(state.active_zones[0].length_beats, 0.05);
        assert_eq!(
            state.active_zones[0].fade_out_beats, 0.05,
            "Crossfade should be clamped to zone length"
        );
        assert_eq!(
            state.active_zones[0].fade_in_beats, 0.05,
            "Original fade_in (1.0) should be clamped to zone length (0.05)"
        );
    }
}
