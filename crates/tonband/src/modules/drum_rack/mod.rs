use alloc::{format, string::String, sync::Arc, vec::Vec};
use core::fmt::Debug;

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    events::MidiEvent,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

pub mod pad_voice;
pub use pad_voice::ActivePadVoice;

pub const DRUM_RACK_PAD_COUNT: usize = 128;
pub const DRUM_RACK_CHOKE_GROUPS: usize = 16;
pub const DRUM_RACK_RETURN_BUSSES: usize = 16;
const DEFAULT_HAT_CHOKE_PADS: [usize; 3] = [42, 44, 46];

/// Downmixes an interleaved `channels`-wide buffer to mono and resamples to `target_sample_rate`.
///
/// Averages across channels, then resamples from `source_sample_rate` to `target_sample_rate`
/// using a continuous 32-tap Kaiser-windowed sinc filter.
#[must_use]
pub fn downmix_and_resample_mono(
    data: &[f32],
    channels: usize,
    source_sample_rate: f32,
    target_sample_rate: f32,
) -> Vec<f32> {
    if data.is_empty() {
        return Vec::new();
    }
    let ch = channels.max(1);
    let mono: Vec<f32> = if ch >= 2 {
        let frames = data.len() / ch;
        let inv_ch = 1.0 / (ch as f32);
        let mut out = Vec::with_capacity(frames);
        for frame in data.chunks_exact(ch) {
            let sum: f32 = frame.iter().copied().sum();
            out.push(sum * inv_ch);
        }
        out
    } else {
        data.to_vec()
    };
    if mono.is_empty() {
        return mono;
    }
    let dst_sr = if target_sample_rate.is_finite() && target_sample_rate > 0.0 {
        f64::from(target_sample_rate)
    } else {
        f64::from(crate::constants::DEFAULT_SAMPLE_RATE)
    };
    let src_sr = if source_sample_rate.is_finite() && source_sample_rate > 0.0 {
        f64::from(source_sample_rate)
    } else {
        dst_sr
    };
    if (src_sr - dst_sr).abs() <= 1e-2 {
        return mono;
    }

    let ratio = src_sr / dst_sr;
    let out_len = libm::round((mono.len() as f64) * dst_sr / src_sr).max(1.0) as usize;
    let mut resampled = Vec::with_capacity(out_len);
    let max_idx = (mono.len() - 1) as isize;
    let half_taps = 16isize;
    let cutoff = if ratio > 1.0 {
        (0.90 / ratio).clamp(0.05, 0.95)
    } else {
        0.90
    };
    let beta = 8.0_f64;
    let inv_i0_beta = 1.0 / crate::dsp::sinc_interp::const_bessel_i0(beta);

    for out_i in 0..out_len {
        let src_pos = (out_i as f64) * ratio;
        let base = libm::floor(src_pos) as isize;
        let frac = src_pos - (base as f64);
        let mut acc = 0.0_f64;
        let mut w_sum = 0.0_f64;
        for k in (-half_taps + 1)..=half_taps {
            let x = (k as f64) - frac;
            let u = (x.abs() / (half_taps as f64)).min(1.0);
            let arg_sq = (1.0 - u * u).max(0.0);
            let win =
                crate::dsp::sinc_interp::const_bessel_i0(beta * libm::sqrt(arg_sq)) * inv_i0_beta;
            let sx = x * cutoff;
            let sinc = if sx.abs() < 1e-9 {
                1.0
            } else {
                let pi_sx = core::f64::consts::PI * sx;
                libm::sin(pi_sx) / pi_sx
            };
            let w = cutoff * sinc * win;
            w_sum += w;
            let sample_idx = (base + k).clamp(0, max_idx) as usize;
            acc += f64::from(mono[sample_idx]) * w;
        }
        let val = if w_sum.abs() > 1e-12 {
            (acc / w_sum) as f32
        } else {
            0.0
        };
        resampled.push(val);
    }
    resampled
}

/// Prefix of per-pad parameter names (`pad_<index>_<field>`).
const PAD_PARAMETER_PREFIX: &str = "pad_";
/// Suffix selecting a pad's linear gain.
const PAD_GAIN_SUFFIX: &str = "_gain";
/// Suffix selecting a pad's stereo pan.
const PAD_PAN_SUFFIX: &str = "_pan";

/// Per-pad field addressed by a `pad_<index>_<field>` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PadParameter {
    Gain,
    Pan,
}

/// Voice trigger state for an individual pad within the Drum Rack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrumRackPadState {
    pub pad_index: u8,
    pub name: String,
    pub choke_group: Option<u8>, // 0..15
    pub gain: f32,               // Linear gain [0.0, 2.0]
    pub pan: f32,                // Stereo pan [-1.0, 1.0]
    pub muted: bool,
    pub soloed: bool,
    pub send_levels: [f32; DRUM_RACK_RETURN_BUSSES], // Send level to internal returns
    #[serde(skip)]
    pub sample_buffer: Option<Arc<Vec<f32>>>,
}

impl Default for DrumRackPadState {
    fn default() -> Self {
        Self {
            pad_index: 0,
            name: String::from("Pad"),
            choke_group: None,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            soloed: false,
            send_levels: [0.0; DRUM_RACK_RETURN_BUSSES],
            sample_buffer: None,
        }
    }
}

/// Pre-allocated raw output slices passed into `render_voices_slice`.
struct DrumRackSliceBuffers<'a> {
    out: &'a mut [f32],
    out_kick: &'a mut [f32],
    out_snare: &'a mut [f32],
    out_hat_closed: &'a mut [f32],
    out_hat_open: &'a mut [f32],
    out_perc: &'a mut [f32],
    ret0: &'a mut [f32],
    ret1: &'a mut [f32],
    ret2: &'a mut [f32],
    ret3: &'a mut [f32],
}

#[derive(Debug, Clone)]
#[audio_node]
#[node(
    name = "DrumRack",
    doc = "docs/modules/drum_rack.md",
    source,
    manual_state
)]
#[inputs(midi(Midi, required, doc = "MIDI Input"))]
#[outputs(
    out(Audio, required, doc = "Drum rack mix output."),
    out_kick(Audio, doc = "Isolated kick stem output (Pad 36)."),
    out_snare(
        Audio,
        doc = "Isolated snare, rimshot, and clap stem output (Pads 37-40)."
    ),
    out_hat_closed(
        Audio,
        doc = "Isolated closed and pedal hi-hat stem output (Pads 42, 44)."
    ),
    out_hat_open(Audio, doc = "Isolated open hi-hat stem output (Pad 46)."),
    out_perc(Audio, doc = "Isolated percussion and remaining pads stem output."),
    return_0(Audio, doc = "Auxiliary return bus 0 output."),
    return_1(Audio, doc = "Auxiliary return bus 1 output."),
    return_2(Audio, doc = "Auxiliary return bus 2 output."),
    return_3(Audio, doc = "Auxiliary return bus 3 output.")
)]
pub struct DrumRackNode {
    pub pads: Vec<DrumRackPadState>,
    voices: Vec<ActivePadVoice>,
    pub sample_rate: f32,
}

impl Default for DrumRackNode {
    fn default() -> Self {
        let mut pads = Vec::with_capacity(DRUM_RACK_PAD_COUNT);
        for i in 0..DRUM_RACK_PAD_COUNT {
            let mut pad = DrumRackPadState {
                pad_index: i as u8,
                name: format!("Pad {}", i + 1),
                choke_group: if DEFAULT_HAT_CHOKE_PADS.contains(&i) {
                    Some(1)
                } else {
                    None
                }, // Hi-Hats (42, 44, 46) choke group 1 by default
                gain: 1.0,
                pan: 0.0,
                muted: false,
                soloed: false,
                send_levels: [0.0; DRUM_RACK_RETURN_BUSSES],
                sample_buffer: None,
            };
            // Default reverb send on snare/clap
            if i == 38 || i == 39 {
                pad.send_levels[0] = 0.25;
            }
            pads.push(pad);
        }

        let mut voices = Vec::with_capacity(64);
        for _ in 0..64 {
            voices.push(ActivePadVoice::default());
        }

        Self {
            pads,
            voices,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl DrumRackNode {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Assigns a custom PCM mono sample buffer to `pad_idx` (`0..128`).
    /// When `sample_buffer` is `None`, the pad falls back to built-in analog drum synthesis.
    pub fn set_pad_sample(&mut self, pad_idx: usize, sample: Arc<Vec<f32>>) {
        if pad_idx < self.pads.len() {
            self.pads[pad_idx].sample_buffer = Some(sample);
        }
    }

    /// Triggers a pad note event with anti-click choke handling.
    pub fn trigger_pad(&mut self, pad_idx: usize, velocity: f32) {
        if pad_idx >= self.pads.len() {
            return;
        }

        let pad = &self.pads[pad_idx];
        if pad.muted {
            return;
        }

        // 1. If this pad belongs to a choke group, smoothly choke all existing voices in the same choke group
        if let Some(cg) = pad.choke_group {
            for v in &mut self.voices {
                if v.is_active && v.choke_group == Some(cg) && !v.is_choking {
                    v.begin_choke(self.sample_rate);
                }
            }
        }

        // 2. Find free voice slot or steal the oldest choking voice
        let free_slot = self
            .voices
            .iter()
            .position(|v| !v.is_active)
            .or_else(|| self.voices.iter().position(|v| v.is_choking));

        let Some(slot_idx) = free_slot else {
            return;
        };

        self.voices[slot_idx].trigger(
            pad_idx,
            self.sample_rate,
            velocity,
            pad.gain,
            pad.pan,
            pad.choke_group,
        );
    }

    /// Sets choke group for a pad (0..15 or None).
    pub fn set_choke_group(&mut self, pad_idx: usize, choke_group: Option<u8>) {
        if pad_idx < self.pads.len() {
            self.pads[pad_idx].choke_group = choke_group;
        }
    }

    /// Slices `pcm` into `num_slices` (`1..=64`) contiguous segments across pads `36..`.
    ///
    /// Uses `detect_transients_spectral_flux` (falling back to uniform slices if fewer
    /// transients than `num_slices` are found) and assigns `choke_group` to each target pad.
    pub fn slice_sample_to_pads(
        &mut self,
        pcm: &[f32],
        num_slices: usize,
        choke_group: Option<u8>,
    ) -> Vec<usize> {
        let count = num_slices.clamp(1, 64);
        if pcm.is_empty() {
            return Vec::new();
        }
        let detected =
            crate::modules::warp::detect_transients_spectral_flux(pcm, self.sample_rate, 0.5);
        let starts: Vec<usize> = if count == 1 {
            alloc::vec![0]
        } else if detected.len() >= count {
            detected
                .iter()
                .take(count)
                .map(|onset| onset.sample_frame.min(pcm.len().saturating_sub(1)))
                .collect()
        } else {
            (0..count).map(|i| (i * pcm.len()) / count).collect()
        };

        for i in 0..count {
            let start = starts[i].min(pcm.len());
            let end = if i + 1 < count {
                starts[i + 1].min(pcm.len())
            } else {
                pcm.len()
            };
            let segment = if start < end {
                pcm[start..end].to_vec()
            } else {
                Vec::new()
            };
            let pad_idx = 36 + i;
            if pad_idx < self.pads.len() {
                self.pads[pad_idx].sample_buffer = Some(Arc::new(segment));
                self.pads[pad_idx].choke_group = choke_group;
            }
        }

        starts
    }

    /// Resolves `pad_<index>_<field>` to an in-range pad index and its field.
    fn parse_pad_parameter(&self, name: &str) -> Option<(usize, PadParameter)> {
        let rest = name.strip_prefix(PAD_PARAMETER_PREFIX)?;
        let index = match rest.split('_').next()?.parse::<usize>() {
            Ok(idx) => idx,
            Err(err) => {
                crate::logging::debug!("Invalid pad index in '{name}': {err}");
                return None;
            }
        };
        if index >= self.pads.len() {
            return None;
        }
        let field = if rest.ends_with(PAD_GAIN_SUFFIX) {
            PadParameter::Gain
        } else if rest.ends_with(PAD_PAN_SUFFIX) {
            PadParameter::Pan
        } else {
            return None;
        };
        Some((index, field))
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        if let DataValue::Control(v) = value
            && let Some((index, field)) = self.parse_pad_parameter(name)
        {
            match field {
                PadParameter::Gain => self.pads[index].gain = v,
                PadParameter::Pan => self.pads[index].pan = v,
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let (index, field) = self.parse_pad_parameter(name)?;
        let pad = &self.pads[index];
        Some(DataValue::Control(match field {
            PadParameter::Gain => pad.gain,
            PadParameter::Pan => pad.pan,
        }))
    }

    pub fn reset_impl(&mut self) {
        for voice in &mut self.voices {
            *voice = ActivePadVoice::default();
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DrumRackNodeInputs,
        outputs: &mut DrumRackNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.sample_rate = context.sample_rate as f32;

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut kick_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut snare_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut hat_c_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut hat_o_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut perc_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut ret0_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut ret1_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut ret2_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let mut ret3_buf = pool.get_audio_buffer_zeroed(frames, 2);

        let mut slice_bufs = DrumRackSliceBuffers {
            out: out_buf.as_raw_mut(),
            out_kick: kick_buf.as_raw_mut(),
            out_snare: snare_buf.as_raw_mut(),
            out_hat_closed: hat_c_buf.as_raw_mut(),
            out_hat_open: hat_o_buf.as_raw_mut(),
            out_perc: perc_buf.as_raw_mut(),
            ret0: ret0_buf.as_raw_mut(),
            ret1: ret1_buf.as_raw_mut(),
            ret2: ret2_buf.as_raw_mut(),
            ret3: ret3_buf.as_raw_mut(),
        };

        let has_solo = self.pads.iter().any(|p| p.soloed);

        if let Some(m) = inputs.midi {
            let events = m.as_vec();
            let slicer = crate::dsp::sub_block_slicer::SubBlockSlicer::new(events, frames);
            for slice in slicer {
                for timed_event in slice.events_at_start {
                    if let MidiEvent::NoteOn { note, velocity, .. } = timed_event.event
                        && velocity > 0.0
                    {
                        self.trigger_pad(note as usize, velocity);
                    }
                }
                self.render_voices_slice(
                    slice.start_frame,
                    slice.end_frame,
                    has_solo,
                    &mut slice_bufs,
                );
            }
            pool.return_midi_buffer(m);
        } else {
            self.render_voices_slice(0, frames, has_solo, &mut slice_bufs);
        }

        outputs.set_out(out_buf, pool);
        outputs.set_out_kick(kick_buf, pool);
        outputs.set_out_snare(snare_buf, pool);
        outputs.set_out_hat_closed(hat_c_buf, pool);
        outputs.set_out_hat_open(hat_o_buf, pool);
        outputs.set_out_perc(perc_buf, pool);
        outputs.set_return_0(ret0_buf, pool);
        outputs.set_return_1(ret1_buf, pool);
        outputs.set_return_2(ret2_buf, pool);
        outputs.set_return_3(ret3_buf, pool);
    }

    fn render_voices_slice(
        &mut self,
        start_frame: usize,
        end_frame: usize,
        has_solo: bool,
        bufs: &mut DrumRackSliceBuffers<'_>,
    ) {
        for voice in &mut self.voices {
            if !voice.is_active {
                continue;
            }

            let pad = &self.pads[voice.pad_index];
            if pad.muted || (has_solo && !pad.soloed) {
                continue;
            }
            let send0 = pad.send_levels[0];
            let send1 = pad.send_levels[1];
            let send2 = pad.send_levels[2];
            let send3 = pad.send_levels[3];
            let custom_pcm = pad.sample_buffer.as_deref().map(Vec::as_slice);

            let stem_buf: &mut [f32] = match voice.pad_index {
                36 => bufs.out_kick,
                37..=40 => bufs.out_snare,
                42 | 44 => bufs.out_hat_closed,
                46 => bufs.out_hat_open,
                _ => bufs.out_perc,
            };

            for frame in start_frame..end_frame {
                let Some((l, r)) = voice.render_next_stereo(custom_pcm) else {
                    break;
                };
                let base_idx = frame * 2;
                if base_idx + 1 < bufs.out.len() {
                    bufs.out[base_idx] += l;
                    bufs.out[base_idx + 1] += r;
                    stem_buf[base_idx] += l;
                    stem_buf[base_idx + 1] += r;
                    if send0 > 0.0 {
                        bufs.ret0[base_idx] += l * send0;
                        bufs.ret0[base_idx + 1] += r * send0;
                    }
                    if send1 > 0.0 {
                        bufs.ret1[base_idx] += l * send1;
                        bufs.ret1[base_idx + 1] += r * send1;
                    }
                    if send2 > 0.0 {
                        bufs.ret2[base_idx] += l * send2;
                        bufs.ret2[base_idx + 1] += r * send2;
                    }
                    if send3 > 0.0 {
                        bufs.ret3[base_idx] += l * send3;
                        bufs.ret3[base_idx + 1] += r * send3;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec, vec::Vec};

    use super::DrumRackNode;
    use crate::{
        buffer_pool::AudioBufferPool,
        events::{MidiEvent, TimedMidiEvent},
        graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    };

    #[test]
    fn test_drum_rack_128_pads_initialization() {
        let rack = DrumRackNode::new();
        assert_eq!(rack.pads.len(), 128);
        assert_eq!(rack.pads[36].name, "Pad 37");
        assert_eq!(rack.pads[42].choke_group, Some(1)); // Closed hat choke
        assert_eq!(rack.pads[46].choke_group, Some(1)); // Open hat choke
    }

    #[test]
    fn test_drum_rack_choke_group_anti_click() {
        let mut rack = DrumRackNode::new();
        // Trigger Open Hat (pad 46) on choke group 1
        rack.trigger_pad(46, 1.0);
        assert!(rack.voices[0].is_active);
        assert_eq!(rack.voices[0].choke_group, Some(1));
        assert!(!rack.voices[0].is_choking);

        // Trigger Closed Hat (pad 42) on choke group 1
        rack.trigger_pad(42, 1.0);
        // First voice should now be choking (fading out smoothly in 2ms)
        assert!(rack.voices[0].is_choking);
        // Second voice is now active
        assert!(rack.voices[1].is_active);
        assert!(!rack.voices[1].is_choking);
    }

    #[test]
    fn test_drum_rack_128_pad_voice_isolation_and_chokes() {
        let mut rack = DrumRackNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48000.0, 2, 5333);

        let mut midi_buf = pool.get_midi_buffer();
        // Open Hat at sample 0, Closed Hat at sample 113 in the same 256-sample block
        midi_buf.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 46,
                velocity: 0.9,
            },
        });
        midi_buf.push(TimedMidiEvent {
            timing: 113,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 42,
                velocity: 0.9,
            },
        });

        let inputs = DataBatch::new(vec![DataValue::Midi(midi_buf)]);
        let _outputs = GraphNode::process_buffer(&mut rack, inputs, 256, &mut pool, &ctx);

        // At sample 113 + 96 (2ms @ 48kHz = 96 samples -> sample 209 < 256), Open Hat voice[0] has finished choking!
        assert!(
            !rack.voices[0].is_active,
            "Open hat voice should be completely choked before sample 256"
        );
        assert!(
            rack.voices[1].is_active,
            "Closed hat voice should still be active"
        );
    }

    #[test]
    fn test_drum_rack_node_zero_rt_allocations_and_sub_block_choke_precision() {
        let test_lock = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut rack = DrumRackNode::new();
        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(64);
        let ctx = ProcessContext::new(48_000.0, 2, 5333);

        // Pre-warm one block and return buffers to pool
        {
            let warm_inputs = pool.get_data_batch(1);
            let warm_outputs =
                GraphNode::process_buffer(&mut rack, warm_inputs, 256, &mut pool, &ctx);
            warm_outputs.return_to_pool(&mut pool);
        }

        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 46,
                velocity: 0.9,
            },
        });
        midi_buf.push(TimedMidiEvent {
            timing: 113,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 42,
                velocity: 0.9,
            },
        });
        let mut inputs = pool.get_data_batch(1);
        inputs.set(0, DataValue::Midi(midi_buf), &mut pool);

        pool.set_expansion_policy(false);
        let exhaust_before =
            crate::buffer_pool::POOL_EXHAUSTION_COUNT.load(core::sync::atomic::Ordering::SeqCst);

        let outputs = GraphNode::process_buffer(&mut rack, inputs, 256, &mut pool, &ctx);

        let exhaust_after =
            crate::buffer_pool::POOL_EXHAUSTION_COUNT.load(core::sync::atomic::Ordering::SeqCst);
        drop(test_lock);
        assert_eq!(
            exhaust_before, exhaust_after,
            "DrumRackNode::process must not exhaust pool or allocate on the real-time path"
        );

        let DataValue::Audio(ref open_hat_buf) = outputs[4] else {
            panic!("Expected audio output on out_hat_open (port 4)");
        };
        let raw = open_hat_buf.as_raw();

        let pre_choke_energy: f32 = (0..113)
            .map(|n| {
                let s = raw[n * 2];
                s * s
            })
            .sum();
        assert!(
            pre_choke_energy > 0.1,
            "Open hat must be active during samples 0..113, got energy {pre_choke_energy}"
        );

        // 2 ms at 48 kHz = 96 samples -> choke completes by sample 113 + 96 = 209
        let post_choke_energy: f32 = (210..256)
            .map(|n| {
                let s = raw[n * 2];
                s * s
            })
            .sum();
        assert!(
            post_choke_energy < 1e-12,
            "Open hat must be fully silenced after 2 ms choke ramp, got {post_choke_energy}"
        );

        // Verify smooth decay with no click transient across the choke boundary
        let mut max_second_deriv = 0.0f32;
        for n in 2..256 {
            let y0 = raw[(n - 2) * 2];
            let y1 = raw[(n - 1) * 2];
            let y2 = raw[n * 2];
            let d2 = (y2 - 2.0 * y1 + y0).abs();
            if d2 > max_second_deriv {
                max_second_deriv = d2;
            }
        }
        assert!(
            max_second_deriv < 0.15,
            "Choke transition must have no click transient (max second derivative {max_second_deriv} >= 0.15)"
        );

        outputs.return_to_pool(&mut pool);
    }

    #[test]
    fn test_drum_rack_multi_stem_outputs_and_custom_pad_samples() {
        let mut rack = DrumRackNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48000.0, 2, 5333);

        // Assign custom PCM sample slice to Kick (Pad 36)
        let custom_kick: Vec<f32> = (0..64).map(|i| 0.5 + (i as f32) * 0.005).collect();
        rack.set_pad_sample(36, Arc::new(custom_kick.clone()));

        // Trigger Kick (36), Snare (38), Closed Hat (42) — and keep Open Hat (46) silent
        let mut midi_buf = pool.get_midi_buffer();
        for &note in &[36u8, 38, 42] {
            midi_buf.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 1.0,
                },
            });
        }

        let inputs = DataBatch::new(vec![DataValue::Midi(midi_buf)]);
        let outputs = GraphNode::process_buffer(&mut rack, inputs, 64, &mut pool, &ctx);

        let port_energy = |port_idx: usize| -> f32 {
            let DataValue::Audio(ref buf) = outputs[port_idx] else {
                panic!("Expected audio output at port {port_idx}");
            };
            buf.as_raw().iter().map(|s| s * s).sum()
        };

        let mix_e = port_energy(0);
        let kick_e = port_energy(1);
        let snare_e = port_energy(2);
        let hat_c_e = port_energy(3);
        let hat_o_e = port_energy(4);
        let perc_e = port_energy(5);

        assert!(kick_e > 1.0, "out_kick must contain custom sample energy");
        assert!(snare_e > 0.01, "out_snare must contain snare energy");
        assert!(
            hat_c_e > 0.01,
            "out_hat_closed must contain closed hat energy"
        );
        assert!(
            hat_o_e < 1e-12,
            "out_hat_open must be silent when untriggered"
        );
        assert!(perc_e < 1e-12, "out_perc must be silent when untriggered");
        assert!(mix_e > kick_e, "Master mix must sum all triggered stems");

        // Verify exact custom PCM sample playback on out_kick (pan=0.0 -> cos(pi/4) = sin(pi/4))
        let DataValue::Audio(ref kick_buf) = outputs[1] else {
            panic!("Expected audio buffer on out_kick");
        };
        let pan_gain = rack.voices[0].pan_l;
        for (frame, &expected_pcm) in custom_kick.iter().enumerate() {
            let actual_l = kick_buf.as_raw()[frame * 2];
            assert!(
                (actual_l - expected_pcm * pan_gain).abs() < 1e-5,
                "Frame {frame} custom sample mismatch: actual={actual_l}, expected={}",
                expected_pcm * pan_gain
            );
        }
    }

    #[test]
    fn test_drum_rack_slice_sample_to_pads_transients_and_uniform_fallback() {
        let mut rack = DrumRackNode::new();
        let sr = rack.sample_rate;
        let total = 48_000usize;
        let mut break_pcm = vec![0.0_f32; total];
        let hits = [0usize, 12_000, 24_000, 36_000];
        for &onset in &hits {
            for i in 0..2_000 {
                let t = (i as f32) / sr;
                let env = libm::expf(-t * 60.0);
                let wave = libm::sinf(t * 3500.0 * core::f32::consts::TAU);
                break_pcm[onset + i] = wave * env * 0.8;
            }
        }

        let starts = rack.slice_sample_to_pads(&break_pcm, 4, Some(1));
        assert_eq!(starts.len(), 4);
        for (i, &expected) in hits.iter().enumerate() {
            assert!(
                starts[i].abs_diff(expected) <= 96,
                "Slice {i} start {} differed from expected {expected}",
                starts[i]
            );
            assert_eq!(rack.pads[36 + i].choke_group, Some(1));
            assert!(
                rack.pads[36 + i]
                    .sample_buffer
                    .as_ref()
                    .is_some_and(|b| !b.is_empty())
            );
        }

        // Uniform fallback when fewer transients than requested slices
        let flat_pcm = vec![0.25_f32; 1600];
        let uniform_starts = rack.slice_sample_to_pads(&flat_pcm, 16, Some(2));
        assert_eq!(uniform_starts.len(), 16);
        for (i, &s) in uniform_starts.iter().enumerate() {
            assert_eq!(s, i * 100);
            assert_eq!(rack.pads[36 + i].choke_group, Some(2));
            assert_eq!(
                rack.pads[36 + i].sample_buffer.as_ref().map(|b| b.len()),
                Some(100)
            );
        }
    }
}
