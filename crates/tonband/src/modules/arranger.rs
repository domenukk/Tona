pub use crate::data_model::{
    arranger::{ArrangerState, AutomationCurve, AutomationEvent},
    automation::{AutomationPoint, CurveType},
};
use crate::{
    DataBatch, DataType, GraphNode, ProcessContext,
    buffer_pool::AudioBufferPool,
    graph::{NodeDefinition, PortDefinition},
};

#[doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/arranger.md"))]
#[derive(Debug)]
pub struct ArrangerNode {
    /// The `state`.
    pub state: alloc::boxed::Box<ArrangerState>,
    /// The `last_position`.
    pub last_position: f64,
}

impl ArrangerNode {
    pub const NODE_DOC: &'static str = "docs/modules/arranger.md";
}

impl Default for ArrangerNode {
    fn default() -> Self {
        Self {
            state: alloc::boxed::Box::new(ArrangerState::default()),
            last_position: 0.0,
        }
    }
}

impl GraphNode for ArrangerNode {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        let mut outputs = alloc::vec![
            PortDefinition::new(
                "trigger_out",
                alloc::vec![DataType::Audio],
                crate::graph::PortType::Mandatory,
                "Clip Triggers"
            ),
            PortDefinition::new(
                "midi_out",
                alloc::vec![DataType::Midi],
                crate::graph::PortType::Optional,
                "MIDI Output"
            ),
        ];

        for curve in &self.state.automation_curves {
            let port_name = alloc::format!("node_{}_{}", curve.node_target.0, curve.target_param);
            outputs.push(PortDefinition::new(
                port_name,
                alloc::vec![DataType::Audio],
                crate::graph::PortType::Optional,
                alloc::format!(
                    "Automation for node {} param {}",
                    curve.node_target.0,
                    curve.target_param
                ),
            ));
        }

        NodeDefinition {
            name: "Arranger".into(),
            inputs: alloc::vec![PortDefinition::new(
                "position_in",
                alloc::vec![DataType::Audio],
                crate::graph::PortType::Mandatory,
                "Current Position Ramp"
            ),],
            outputs,
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) -> DataBatch {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut trigger_buf = pool.get_audio_buffer(frames, 1);
        trigger_buf.fill(0.0);

        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.as_vec_mut().clear();

        let mut outputs = pool.get_data_batch(self.state.automation_curves.len() + 2);

        // Push dummy items so we can index them. Actually, just create the buffers and push them.
        outputs.push(crate::DataValue::Audio(trigger_buf));
        outputs.push(crate::DataValue::Midi(midi_buf));
        for _ in 0..self.state.automation_curves.len() {
            let mut buf = pool.get_audio_buffer(frames, 1);
            buf.fill(0.0);
            outputs.push(crate::DataValue::Audio(buf));
        }

        if let Some(pos_buf) = inputs.get(0).and_then(|v| v.as_audio()) {
            let pos_slice = pos_buf.as_raw();
            for (i, &pos_val) in pos_slice.iter().enumerate().take(frames) {
                if !pos_val.is_finite() {
                    continue;
                }
                let current_pos = f64::from(pos_val);
                let prev_pos = self.last_position;

                // Check if we crossed a clip boundary
                for clip in &self.state.clips {
                    if self
                        .state
                        .track_overrides
                        .get(clip.track_target)
                        .copied()
                        // NOLINT: a track with no override entry is not overridden; absence is the default "no override" state.
                        .unwrap_or(false)
                    {
                        continue;
                    }

                    if prev_pos < clip.start_beat && current_pos >= clip.start_beat {
                        if let Some(crate::DataValue::Audio(tb)) = outputs.get_mut(0) {
                            tb.as_raw_mut()[i] = 1.0; // trigger hit
                        }

                        if let Some(preset) = clip.preset_override {
                            let timing = i as u32;
                            if let Some(crate::DataValue::Midi(mb)) = outputs.get_mut(1) {
                                mb.as_vec_mut().push(crate::events::TimedMidiEvent {
                                    timing,
                                    event: crate::events::MidiEvent::ProgramChange {
                                        channel: 0,
                                        program: preset,
                                    },
                                });
                            }
                        }
                    }
                }

                // Evaluate automation curves
                for (c_idx, curve) in self.state.automation_curves.iter().enumerate() {
                    let val = curve.evaluate_at(current_pos);
                    if let Some(crate::DataValue::Audio(cb)) = outputs.get_mut(2 + c_idx) {
                        cb.as_raw_mut()[i] = if val.is_finite() { val } else { 0.0 };
                    }
                }

                self.last_position = current_pos;
            }
        }

        inputs.clear(pool);
        inputs.return_to_pool(pool);

        outputs
    }

    fn reset(&mut self) {
        self.last_position = 0.0;
    }

    fn is_generator(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::{
        data_model::arranger::{Clip, ClipData, ParameterId, StandardParameter, WarpMode},
        graph::{DataValue, NodeId},
    };

    #[test]
    fn test_arranger_continuous_automation() {
        let mut arranger = ArrangerNode::default();
        arranger.state.clips.push(Clip {
            start_beat: 1.0,
            length_beats: 1.0,
            start_bar: 0,
            length_bars: 0,
            track_target: 0,
            data: ClipData::String("test".into()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });
        let target_node = NodeId::new();
        arranger.state.automation_curves.push(AutomationCurve {
            node_target: target_node,
            target_param: ParameterId::Standard(StandardParameter::Cutoff),
            lane: crate::data_model::AutomationLane {
                points: alloc::vec![
                    AutomationPoint {
                        position_beats: 0.0,
                        value: 1000.0,
                        curve: CurveType::Linear,
                    },
                    AutomationPoint {
                        position_beats: 1.0,
                        value: 2000.0,
                        curve: CurveType::Linear,
                    },
                ],
                loop_start_idx: None,
                loop_end_idx: None,
            },
        });

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        let pos_slice = pos_buf.as_raw_mut();
        for (i, p) in pos_slice[..frames].iter_mut().enumerate() {
            *p = (i as f32) / 50.0; // 0.0 to 2.0
        }

        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Audio(pos_buf));

        let outputs = arranger.process_buffer(inputs, frames, &mut pool, &ctx);

        // Output 0 is trigger, Output 1 is MIDI, Output 2 is dynamic curve
        let Some(trigger_out) = outputs.get(0).and_then(|o| o.as_audio()) else {
            return;
        };
        let Some(cv_out) = outputs.get(2).and_then(|o| o.as_audio()) else {
            return;
        };

        let t_slice = trigger_out.as_raw();
        let c_slice = cv_out.as_raw();

        // At index 50, position is 1.0, which should trigger the clip
        assert_eq!(t_slice[49], 0.0);
        assert_eq!(t_slice[50], 1.0);
        assert_eq!(t_slice[51], 0.0);

        // Automation evaluates from 1000 to 2000 over 1 beat (index 0 to 50)
        assert_eq!(c_slice[0], 1000.0);
        assert!((c_slice[25] - 1500.0).abs() < 1e-1); // halfway
        assert_eq!(c_slice[50], 2000.0);
        assert_eq!(c_slice[75], 2000.0); // stays at last value
    }

    #[test]
    fn test_arranger_preset_override() {
        let mut arranger = ArrangerNode::default();
        arranger.state.clips.push(Clip {
            start_beat: 1.0,
            length_beats: 1.0,
            start_bar: 0,
            length_bars: 0,
            track_target: 0,
            data: ClipData::String("test".into()),
            preset_override: Some(42),
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        let pos_slice = pos_buf.as_raw_mut();
        for (i, p) in pos_slice[..frames].iter_mut().enumerate() {
            *p = (i as f32) / 50.0; // 0.0 to 2.0
        }

        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Audio(pos_buf));

        let outputs = arranger.process_buffer(inputs, frames, &mut pool, &ctx);

        // Output 0 is trigger, Output 1 is MIDI
        let Some(midi_out) = outputs.get(1).and_then(|o| o.as_midi()) else {
            return;
        };

        let events = midi_out.as_vec();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timing, 50);
        assert!(matches!(
            events[0].event,
            crate::events::MidiEvent::ProgramChange { program: 42, .. }
        ));
    }

    #[test]
    fn test_arranger_default_state() {
        let node = ArrangerNode::default();
        assert_eq!(node.last_position, 0.0);
        assert_eq!(node.state.clips.len(), 0);
        assert_eq!(node.state.automation_curves.len(), 0);
    }

    #[test]
    fn test_arranger_no_input_produces_zero_triggers() {
        let mut arranger = ArrangerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        // No position input
        let inputs = DataBatch::default();
        let outputs = arranger.process_buffer(inputs, 64, &mut pool, &ctx);

        // Trigger output should be all zeros
        let trigger = outputs.get(0).unwrap().as_audio().unwrap();
        for &val in trigger.as_raw() {
            assert!(
                val.abs() < f32::EPSILON,
                "No input should produce zero triggers, got {val}"
            );
        }
    }

    #[test]
    fn test_arranger_track_override_skips_clip() {
        let mut arranger = ArrangerNode::default();
        arranger.state.clips.push(Clip {
            start_beat: 1.0,
            length_beats: 1.0,
            start_bar: 0,
            length_bars: 0,
            track_target: 0,
            data: ClipData::String("test".into()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });
        // Override track 0 so the clip is skipped
        arranger.state.track_overrides.push(true);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        for (i, p) in pos_buf.as_raw_mut()[..frames].iter_mut().enumerate() {
            *p = (i as f32) / 50.0; // 0.0 to 2.0
        }

        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Audio(pos_buf));

        let outputs = arranger.process_buffer(inputs, frames, &mut pool, &ctx);

        let trigger = outputs.get(0).unwrap().as_audio().unwrap();
        // No trigger should fire because track is overridden
        for &val in trigger.as_raw() {
            assert!(
                val.abs() < f32::EPSILON,
                "Track override should prevent triggers, got {val}"
            );
        }
    }
}
