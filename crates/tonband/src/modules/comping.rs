use alloc::{string::String, sync::Arc, vec::Vec};

use audio_engine_macros::audio_node;
use hashbrown::HashMap;

use crate::{
    ProcessContext,
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    data_model::sequencer::TrackCompingState,
    dsp::mixing::{FadeCurve, apply_fade_curve},
};

/// `CompingNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "Comping", doc = "docs/modules/comping.md")]
#[inputs(position_in(Audio, doc = "Current Position Ramp"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct CompingNode {
    /// Map of take ID to sample data.
    pub takes: HashMap<String, Arc<Vec<f32>>>,
    /// The `channels`.
    pub channels: usize,
    /// The `sample_rate`.
    pub sample_rate: f32,
    /// The `comping_state`.
    pub comping_state: Option<TrackCompingState>,
    /// Pre-allocated string for formatting active take IDs (avoids `format!()` on hot path).
    pub cached_take_id: String,
}

impl Default for CompingNode {
    fn default() -> Self {
        Self {
            takes: HashMap::new(),
            channels: 0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            comping_state: None,
            cached_take_id: String::with_capacity(32),
        }
    }
}

fn push_usize_decimal(buf: &mut String, mut n: usize) {
    if n == 0 {
        buf.push('0');
        return;
    }
    let mut digits = [0_u8; 20];
    let mut pos = digits.len();
    while n > 0 {
        pos -= 1;
        digits[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    for &b in &digits[pos..] {
        buf.push(char::from(b));
    }
}

impl CompingNode {
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::UpdateCompingState { comping_state } => {
                self.comping_state = Some(comping_state);
            }
            _ => {
                crate::logging::debug!("[CompingNode] Ignoring unhandled message: {message:?}");
            }
        }
    }
    pub(crate) fn process(
        &mut self,
        inputs: CompingNodeInputs,
        outputs: &mut CompingNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.sample_rate = context.sample_rate as f32;
        self.channels = context.channels;
        let mut out_buf = pool.get_audio_buffer(frames, self.channels.max(1));
        out_buf.fill(0.0);

        let Some(pos_buf) = inputs.position_in else {
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let Some(comping_state) = &self.comping_state else {
            pool.return_audio_buffer(pos_buf);
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let pos_slice = pos_buf.as_raw();

        let active_take_id: Option<&str> = context.active_take.map(|idx| {
            self.cached_take_id.clear();
            self.cached_take_id.push_str("take_");
            push_usize_decimal(&mut self.cached_take_id, idx);
            self.cached_take_id.as_str()
        });

        for (i, frame) in out_buf.frames_iter_mut().enumerate() {
            let current_pos_beats = f64::from(pos_slice.get(i).copied().unwrap_or(0.0));

            let mut playing_take_id = None;
            let mut media_offset_beats = 0.0;
            let mut start_beat = 0.0;
            let mut length_beats = f64::MAX;
            let mut fade_in_beats = 0.0;
            let mut fade_out_beats = 0.0;
            let mut fade_curve = FadeCurve::default();

            if let Some(take_id) = active_take_id {
                // Play the whole take if active_take is set
                if let Some(region) = comping_state
                    .lanes
                    .iter()
                    .flat_map(|l| l.regions.iter())
                    .find(|r| r.id == take_id)
                    && current_pos_beats >= region.start_beat
                    && current_pos_beats < region.start_beat + region.length_beats
                {
                    playing_take_id = Some(take_id);
                    media_offset_beats = region.media_offset_beats;
                    start_beat = region.start_beat;
                    length_beats = region.length_beats;
                }
            } else {
                // Find active zone for current_pos_beats
                if let Some(zone) = comping_state.active_zones.iter().find(|z| {
                    current_pos_beats >= z.start_beat
                        && current_pos_beats < z.start_beat + z.length_beats
                }) {
                    let take_region = comping_state
                        .lanes
                        .iter()
                        .flat_map(|l| l.regions.iter())
                        .find(|r| r.id == zone.take_id);

                    playing_take_id = Some(zone.take_id.as_ref());
                    media_offset_beats = take_region.map_or(0.0, |r| r.media_offset_beats);
                    start_beat = zone.start_beat;
                    length_beats = zone.length_beats;
                    fade_in_beats = zone.fade_in_beats;
                    fade_out_beats = zone.fade_out_beats;
                    fade_curve = zone.fade_curve;
                }
            }

            if let Some(take_id_str) = playing_take_id
                && let Some(take_data) = self.takes.get(take_id_str)
            {
                // Calculate offset in take
                let offset_beats = current_pos_beats - start_beat + media_offset_beats;
                // Map beat to sample (simplification: assume constant BPM for now or use context)
                let bpm = context.transport.bpm;
                let seconds = offset_beats / (f64::from(bpm) / 60.0);
                let sample_idx = (seconds * f64::from(self.sample_rate)) as usize;

                let mut fade_mult = 1.0_f64;
                if fade_in_beats > 0.0 && current_pos_beats < start_beat + fade_in_beats {
                    let t = ((current_pos_beats - start_beat) / fade_in_beats) as f32;
                    fade_mult = f64::from(apply_fade_curve(fade_curve, t));
                } else if fade_out_beats > 0.0
                    && current_pos_beats > start_beat + length_beats - fade_out_beats
                {
                    let t =
                        ((start_beat + length_beats - current_pos_beats) / fade_out_beats) as f32;
                    fade_mult = f64::from(apply_fade_curve(fade_curve, t));
                }

                for (ch, sample) in frame.iter_mut().enumerate() {
                    let idx = sample_idx * self.channels + ch;
                    if idx < take_data.len() {
                        *sample = take_data[idx] * fade_mult as f32;
                    }
                }
            }
        }

        pool.return_audio_buffer(pos_buf);
        outputs.set_audio_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        data_model::sequencer::{CompLane, CompZone, TakeRegion},
        graph::{DataBatch, GraphNode},
    };

    #[test]
    fn test_comping_node_playback() {
        let mut node = CompingNode {
            channels: 1,
            sample_rate: 44100.0,
            ..CompingNode::default()
        };

        let mut takes = HashMap::new();
        takes.insert(String::from("take1"), Arc::new(vec![1.0; 44100])); // 1 second of 1.0
        takes.insert(String::from("take2"), Arc::new(vec![2.0; 44100])); // 1 second of 2.0
        node.takes = takes;

        let mut comping_state = TrackCompingState::default();

        let mut lane1 = CompLane::default();
        lane1.regions.push(TakeRegion {
            id: "take1".into(),
            start_beat: 0.0,
            length_beats: 1.0,
            media_offset_beats: 0.0,
            notes: vec![],
        });
        comping_state.lanes.push(lane1);

        let mut lane2 = CompLane::default();
        lane2.regions.push(TakeRegion {
            id: "take2".into(),
            start_beat: 1.0,
            length_beats: 1.0,
            media_offset_beats: 0.0,
            notes: vec![],
        });
        comping_state.lanes.push(lane2);

        comping_state.active_zones.push(CompZone {
            take_id: "take1".into(),
            start_beat: 0.0,
            length_beats: 1.0,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
        });
        comping_state.active_zones.push(CompZone {
            take_id: "take2".into(),
            start_beat: 1.0,
            length_beats: 1.0,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
        });
        node.comping_state = Some(comping_state);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            channels: 1,
            transport: &crate::graph::Transport {
                bpm: 60.0, // 1 beat per second
                ..Default::default()
            },
            ..Default::default()
        };

        let frames = 100;
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        let pos_slice = pos_buf.as_raw_mut();
        for (i, p) in pos_slice[..frames].iter_mut().enumerate() {
            *p = (i as f32) / 100.0; // 0.0 to 1.0 beats
        }

        let mut inputs = DataBatch::new(vec![]);
        inputs.push(crate::DataValue::Audio(pos_buf));

        let outputs = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_val = outputs.get(0).unwrap().as_audio().unwrap();
        let out_slice = out_val.as_raw();

        // All values should be 1.0 because position is from 0.0 to 1.0 beats
        for (i, val) in out_slice[..frames].iter().enumerate() {
            assert!(*val == 1.0, "failed at i={i} (val={val})");
        }
    }

    #[test]
    fn test_comping_no_state() {
        let mut node = CompingNode {
            channels: 1,
            sample_rate: 44100.0,
            ..CompingNode::default()
        };

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        pos_buf.as_raw_mut().fill(0.0);

        let mut inputs = DataBatch::new(vec![]);
        inputs.push(crate::DataValue::Audio(pos_buf));

        let outputs = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_val = outputs.get(0).unwrap().as_audio().unwrap();
        for val in out_val.as_raw() {
            assert_eq!(*val, 0.0, "Should output silence if no comping state");
        }
    }

    #[test]
    fn test_comping_default_state() {
        let node = CompingNode::default();
        assert_eq!(node.takes.len(), 0);
        assert_eq!(node.channels, 0);
        assert_eq!(node.sample_rate, DEFAULT_SAMPLE_RATE);
        assert!(node.comping_state.is_none());
    }

    #[test]
    fn test_comping_handle_message_updates_state() {
        let mut node = CompingNode::default();
        assert!(node.comping_state.is_none());

        let state = TrackCompingState::default();
        node.handle_message_impl(crate::graph::GraphMessage::UpdateCompingState {
            comping_state: state,
        });

        assert!(node.comping_state.is_some());
    }

    #[test]
    fn test_comping_no_position_input_outputs_silence() {
        let mut node = CompingNode {
            channels: 1,
            sample_rate: 44100.0,
            ..CompingNode::default()
        };
        // Set a comping state so the node doesn't exit early on None state
        let mut comping_state = TrackCompingState::default();
        let mut lane = CompLane::default();
        lane.regions.push(TakeRegion {
            id: "take1".into(),
            start_beat: 0.0,
            length_beats: 1.0,
            media_offset_beats: 0.0,
            notes: vec![],
        });
        comping_state.lanes.push(lane);
        node.comping_state = Some(comping_state);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            channels: 1,
            ..Default::default()
        };

        // No position input
        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, 64, &mut pool, &ctx);
        let out_buf = outputs.get(0).unwrap().as_audio().unwrap();

        for &val in out_buf.as_raw() {
            assert!(
                val.abs() < f32::EPSILON,
                "Should output silence without position input, got {val}"
            );
        }
    }
}
