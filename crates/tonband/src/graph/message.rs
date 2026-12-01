use alloc::{boxed::Box, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    data_model::storage::SampleInfo,
    graph::{DebugStorage, GraphNodeBounds, NodeId},
};

/// Mode for looping audio samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum LoopMode {
    #[default]
    /// No looping.
    Off,
    /// Loop forward.
    Forward,
    /// Loop in reverse.
    Reverse,
    /// Loop forward and then reverse.
    PingPong,
}

/// Recording mode controlling when audio is captured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum RecordMode {
    /// Standard free-running recording.
    #[default]
    FreeRecord,
    /// Record only within a specific region (start/end in beats).
    PunchIn {
        /// Punch-in position in beats.
        start: f64,
        /// Punch-out position in beats.
        end: f64,
    },
    /// Loop over a region, stacking takes as comping lanes.
    LoopRecord {
        /// Loop region start in beats.
        start: f64,
        /// Loop region end in beats.
        end: f64,
    },
}

/// Trait for custom messages sent to graph nodes.
pub trait CustomGraphMessage: core::any::Any + GraphNodeBounds + core::fmt::Debug {
    fn as_any(&self) -> &dyn core::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any;
}

impl<T: core::any::Any + GraphNodeBounds + core::fmt::Debug> CustomGraphMessage for T {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
}

/// Messages that can be sent to graph nodes.
#[derive(Debug, Clone)]
pub enum GraphMessage {
    KillLowestPriorityVoice,
    RecordArm,
    RecordDisarm,
    RecordStart,
    RecordStop,
    LoadSample {
        note: u8,
        data: alloc::sync::Arc<Vec<f32>>,
        sample_rate: Option<f32>,
        channels: Option<usize>,
        note_range: Option<(u8, u8)>,
        velocity_range: Option<(u8, u8)>,
        base_bpm: Option<f32>,
        layer: u8,
    },
    StartRecording {
        sample_index: usize,
    },
    StopRecording {
        trim: u32,
    },
    #[cfg(feature = "super-nodes")]
    LoadSampleZones {
        zones: Vec<crate::modules::sampler::SampleZone>,
    },
    #[cfg(feature = "super-nodes")]
    LoadSampleZonesWithArticulations {
        zones: Vec<crate::modules::sampler::SampleZone>,
        articulations: Vec<crate::modules::sampler::SampleZoneArticulation>,
    },
    SetZoneRange {
        note: u8,
        note_range: (u8, u8),
    },
    SetSampleBounds {
        note: u8,
        loop_start: f32,
        loop_end: f32,
    },
    LoadPlugin {
        path: String,
    },
    LoadPluginBlob {
        data: alloc::sync::Arc<Vec<u8>>,
    },
    SetLoopPoints {
        start: usize,
        end: usize,
    },
    SetLoopMode(LoopMode),
    SetSlices {
        slices: Vec<(f32, f32)>,
    },
    SetSliceGains {
        gains: Vec<f32>,
    },
    LoadScl {
        data: Vec<u8>,
    },
    LoadKbm {
        data: Vec<u8>,
    },
    MidiEvent(Vec<crate::events::TimedMidiEvent>),
    /// Single MIDI event variant — avoids Vec allocation for the common single-event case.
    SingleMidiEvent(crate::events::TimedMidiEvent),
    UpdateSequencer(Box<crate::data_model::SequencerData>),
    UpdateClipLauncher(Box<crate::modules::clip_launcher::ClipLauncherState>),
    SetActiveTrack(usize),
    SetPattern(usize),
    SetRecording(bool),
    SetMasterOutput(NodeId),
    SetBypass(bool),
    TriggerPad(usize),
    ReleasePad(usize),
    TriggerNote {
        note: u8,
        velocity: f32,
    },
    ReleaseNote {
        note: u8,
    },
    StartBouncing {
        duration_samples: Option<usize>,
        target_pad: Option<u8>,
    },
    StopBouncing,
    DiskWriterRotateFile,
    LoadStreamingSample {
        note: u8,
        info: SampleInfo,
    },
    SetStorage(DebugStorage),
    UpdateWarpMarkers {
        warp_markers: Vec<crate::data_model::arranger::WarpMarker>,
    },
    UpdatePitchCurve {
        pitch_curve: Option<crate::data_model::arranger::PitchCurve>,
    },
    UpdateCompingState {
        comping_state: crate::data_model::sequencer::TrackCompingState,
    },
    HardStop,
    Custom(alloc::sync::Arc<dyn CustomGraphMessage>),

    /// Drops a transient marker at the current playing position of the last triggered voice.
    DropMarker,
    /// Normalizes the sample data.
    Normalize {
        note: u8,
    },
    /// Clears all slices on a sampler node.
    ClearSlices,
    /// Clears the sample for a specific note.
    ClearSample {
        note: u8,
    },
    /// Renders a voice offline and replaces its sample data.
    RenderVoiceToSample {
        note: u8,
    },
    /// Sets the crossfade mix between Layer A (0.0) and Layer B (1.0).
    SetLayerMix {
        note: u8,
        mix: f32,
    },
    SetLayerBPitch {
        note: u8,
        pitch: i8,
    },
    SetLayerBStart {
        note: u8,
        start: f32,
    },
    SetLayerBCutoff {
        note: u8,
        cutoff: f32,
    },
    SetLayerBResonance {
        note: u8,
        resonance: f32,
    },
    /// Toggles the reverse playback flag for a given pad/sample index
    ToggleReverse(usize),

    /// Indicates the user started adjusting a parameter (e.g. clicked a knob).
    /// Hosts use this to begin recording an automation gesture.
    /// Maps to CLAP's `CLAP_EVENT_PARAM_GESTURE_BEGIN`.
    ParamGestureBegin {
        /// Parameter index (stable, matches `set_parameter_fast` indices).
        param_idx: u32,
    },
    /// Indicates the user finished adjusting a parameter (e.g. released a knob).
    /// Hosts use this to commit the automation gesture.
    /// Maps to CLAP's `CLAP_EVENT_PARAM_GESTURE_END`.
    ParamGestureEnd {
        /// Parameter index (stable, matches `set_parameter_fast` indices).
        param_idx: u32,
    },
    /// Trigger a latency ping for `ExternalHardwareFxNode`
    TriggerLatencyPing,
    /// Update plugin-reported latency
    UpdateLatency(u32),
    /// Update plugin-reported tail size
    UpdateTail(u32),
    /// Set the recording mode (free, punch-in, or loop).
    SetRecordMode(RecordMode),
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── LoopMode ──

    #[test]
    fn test_loop_mode_default_is_off() {
        assert_eq!(LoopMode::default(), LoopMode::Off);
    }

    #[test]
    fn test_loop_mode_variants_distinct() {
        let modes = [
            LoopMode::Off,
            LoopMode::Forward,
            LoopMode::Reverse,
            LoopMode::PingPong,
        ];
        for (i, a) in modes.iter().enumerate() {
            for (j, b) in modes.iter().enumerate() {
                if i == j {
                    assert_eq!(a, b);
                } else {
                    assert_ne!(a, b);
                }
            }
        }
    }

    #[test]
    fn test_loop_mode_clone() {
        let mode = LoopMode::PingPong;
        let cloned = mode;
        assert_eq!(mode, cloned);
    }

    // ── RecordMode ──

    #[test]
    fn test_record_mode_default_is_free_record() {
        assert_eq!(RecordMode::default(), RecordMode::FreeRecord);
    }

    #[test]
    fn test_record_mode_punch_in() {
        let mode = RecordMode::PunchIn {
            start: 1.0,
            end: 4.0,
        };
        if let RecordMode::PunchIn { start, end } = mode {
            assert_eq!(start, 1.0);
            assert_eq!(end, 4.0);
        } else {
            panic!("Expected PunchIn variant");
        }
    }

    #[test]
    fn test_record_mode_loop_record() {
        let mode = RecordMode::LoopRecord {
            start: 0.0,
            end: 8.0,
        };
        if let RecordMode::LoopRecord { start, end } = mode {
            assert_eq!(start, 0.0);
            assert_eq!(end, 8.0);
        } else {
            panic!("Expected LoopRecord variant");
        }
    }

    // ── GraphMessage ──

    #[test]
    fn test_graph_message_set_bypass() {
        let msg = GraphMessage::SetBypass(true);
        if let GraphMessage::SetBypass(v) = msg {
            assert!(v);
        } else {
            panic!("Expected SetBypass");
        }
    }

    #[test]
    fn test_graph_message_trigger_note() {
        let msg = GraphMessage::TriggerNote {
            note: 60,
            velocity: 0.8,
        };
        if let GraphMessage::TriggerNote { note, velocity } = msg {
            assert_eq!(note, 60);
            assert!((velocity - 0.8).abs() < f32::EPSILON);
        } else {
            panic!("Expected TriggerNote");
        }
    }

    #[test]
    fn test_graph_message_load_sample() {
        let data = alloc::sync::Arc::new(vec![0.0f32; 1024]);
        let msg = GraphMessage::LoadSample {
            note: 48,
            data,
            sample_rate: Some(44100.0),
            channels: Some(2),
            note_range: Some((36, 72)),
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        };
        if let GraphMessage::LoadSample {
            note,
            sample_rate,
            channels,
            ..
        } = msg
        {
            assert_eq!(note, 48);
            assert_eq!(sample_rate, Some(44100.0));
            assert_eq!(channels, Some(2));
        } else {
            panic!("Expected LoadSample");
        }
    }

    #[test]
    fn test_graph_message_set_loop_mode() {
        let msg = GraphMessage::SetLoopMode(LoopMode::Forward);
        if let GraphMessage::SetLoopMode(mode) = msg {
            assert_eq!(mode, LoopMode::Forward);
        } else {
            panic!("Expected SetLoopMode");
        }
    }

    #[test]
    fn test_graph_message_param_gesture() {
        let begin = GraphMessage::ParamGestureBegin { param_idx: 5 };
        let end = GraphMessage::ParamGestureEnd { param_idx: 5 };
        if let GraphMessage::ParamGestureBegin { param_idx } = begin {
            assert_eq!(param_idx, 5);
        } else {
            panic!("Expected ParamGestureBegin");
        }
        if let GraphMessage::ParamGestureEnd { param_idx } = end {
            assert_eq!(param_idx, 5);
        } else {
            panic!("Expected ParamGestureEnd");
        }
    }

    #[test]
    fn test_graph_message_clone() {
        let msg = GraphMessage::SetBypass(false);
        let cloned = msg;
        if let GraphMessage::SetBypass(v) = cloned {
            assert!(!v);
        } else {
            panic!("Expected SetBypass clone");
        }
    }

    #[test]
    fn test_graph_message_set_record_mode() {
        let msg = GraphMessage::SetRecordMode(RecordMode::PunchIn {
            start: 2.0,
            end: 6.0,
        });
        if let GraphMessage::SetRecordMode(RecordMode::PunchIn { start, end }) = msg {
            assert_eq!(start, 2.0);
            assert_eq!(end, 6.0);
        } else {
            panic!("Expected SetRecordMode(PunchIn)");
        }
    }
}
