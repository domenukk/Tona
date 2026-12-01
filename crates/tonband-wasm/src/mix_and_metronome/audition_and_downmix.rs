//! Zero-allocation sample-slice audition, lead-synth ADSR/reverb controls, and surround-to-stereo
//! PCM downmixing helpers for [`crate::WasmAudioRuntime`].

use std::borrow::Cow;

use audio_engine::{
    commands::AudioCommand,
    data_model::MidiEvent,
    events::TimedMidiEvent,
    graph::{GraphMessage, LoopMode},
};

use crate::{
    WasmAudioRuntime,
    constants::{
        DEFAULT_SLICE_COUNT, DEFAULT_SLICE_CUTOFF_HZ, DEFAULT_SLICE_DURATION_SECS,
        DEFAULT_SLICE_RESONANCE_Q, DEFAULT_SLICE_VELOCITY, MAX_BOUNDED_SLICE_OFFSET,
        MAX_NOTE_DURATION_SECS, MAX_SLICE_CUTOFF_HZ, MAX_SLICE_PITCH_SEMITONES, MAX_SLICE_REPEATS,
        MAX_SLICE_RESONANCE_NORM, MIN_AUDITION_VELOCITY, MIN_NOTE_DURATION_FRAMES,
        MIN_NOTE_DURATION_SECS, MIN_SLICE_CUTOFF_HZ, MS_PER_SECOND, PARAM_ATTACK, PARAM_CUTOFF,
        PARAM_DECAY, PARAM_DRIVE, PARAM_END, PARAM_MIX, PARAM_PITCH, PARAM_RELEASE,
        PARAM_RESONANCE, PARAM_START, PARAM_SUSTAIN, SLICE_BASE_MIDI_NOTE,
        SLICE_RESONANCE_Q_DIVISOR, STEREO_CHANNEL_COUNT,
    },
    node_lookup::SliceAuditionParams,
    runtime_render::PendingNoteOff,
};

const MIN_ATTACK_SECS: f32 = 0.001;
const MIN_DECAY_RELEASE_SECS: f32 = 0.005;
const MAX_ATTACK_DECAY_SECS: f32 = 5.0;
const MAX_START_RATIO: f32 = 0.99;
const MIN_END_RATIO: f32 = 0.01;
const MAX_SLICE_COUNT_U32: u32 = 4_096;
const DEFAULT_SAW_WAVEFORM_KEY: &str = "saw";

#[inline]
fn finite_param_or(params: &[f32], idx: usize, default: f32) -> f32 {
    params
        .get(idx)
        .copied()
        .filter(|val| val.is_finite())
        .unwrap_or(default)
}

impl WasmAudioRuntime {
    pub(crate) fn play_sample_slice_internal(
        &mut self,
        sample_name: &str,
        params: &[f32],
        is_reversed: bool,
    ) -> bool {
        if params.get(4).is_some_and(|dur| !dur.is_finite())
            || params.get(8).is_some_and(|vel| !vel.is_finite())
        {
            return false;
        }
        self.flush_armed_stop_declick_before_audition();
        let slice_index =
            finite_param_or(params, 0, 0.0).clamp(0.0, MAX_SLICE_COUNT_U32 as f32) as u32;
        let slice_count = finite_param_or(params, 1, DEFAULT_SLICE_COUNT)
            .clamp(1.0, MAX_SLICE_COUNT_U32 as f32) as u32;
        let start_ratio = finite_param_or(params, 2, 0.0);
        let end_ratio = finite_param_or(params, 3, 1.0);
        let duration_sec = finite_param_or(params, 4, DEFAULT_SLICE_DURATION_SECS);
        let pitch_semitones = finite_param_or(params, 5, 0.0);
        let cutoff_hz = finite_param_or(params, 6, DEFAULT_SLICE_CUTOFF_HZ);
        let resonance_q = finite_param_or(params, 7, DEFAULT_SLICE_RESONANCE_Q);
        let velocity = finite_param_or(params, 8, DEFAULT_SLICE_VELOCITY);
        let repeat_count =
            finite_param_or(params, 9, 1.0).clamp(1.0, MAX_SLICE_REPEATS as f32) as u32;
        self.ensure_default_graph();
        let sampler_node = self.find_sampler_node_id(sample_name);
        if sampler_node.is_none()
            && self.enqueue_slice_audition_voice(SliceAuditionParams {
                sample_name,
                slice_index,
                slice_count,
                start_ratio,
                end_ratio,
                pitch_semitones,
                velocity,
                repeat_count,
                is_reversed,
            })
        {
            return true;
        }
        let Some(node_id) = sampler_node else {
            return false;
        };

        for (param, val) in [
            (
                PARAM_CUTOFF,
                cutoff_hz.clamp(MIN_SLICE_CUTOFF_HZ, MAX_SLICE_CUTOFF_HZ),
            ),
            (
                PARAM_RESONANCE,
                (resonance_q / SLICE_RESONANCE_Q_DIVISOR).clamp(0.0, MAX_SLICE_RESONANCE_NORM),
            ),
            (
                PARAM_PITCH,
                pitch_semitones.clamp(-MAX_SLICE_PITCH_SEMITONES, MAX_SLICE_PITCH_SEMITONES),
            ),
            (PARAM_START, start_ratio.clamp(0.0, MAX_START_RATIO)),
            (PARAM_END, end_ratio.clamp(MIN_END_RATIO, 1.0)),
        ] {
            if !self.punch_in_active {
                self.lookup.update_punch_in_baseline(node_id, param, val);
            }
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    node_id,
                    Cow::Borrowed(param),
                    val,
                ));
        }

        let mode = if is_reversed {
            LoopMode::Reverse
        } else {
            LoopMode::Off
        };
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::SetLoopMode(mode),
            ));

        let bounded_slice = (slice_index % slice_count.max(1)).min(MAX_BOUNDED_SLICE_OFFSET) as u8;
        let note = SLICE_BASE_MIDI_NOTE.saturating_add(bounded_slice);
        let clamped_vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
        let repeats = repeat_count.clamp(1, MAX_SLICE_REPEATS);
        for _ in 0..repeats {
            self.runtime.context.state.inject_midi_event_in_place(
                node_id,
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: clamped_vel,
                    },
                },
            );
        }
        let dur_frames = ((duration_sec.clamp(MIN_NOTE_DURATION_SECS, MAX_NOTE_DURATION_SECS)
            * self.sample_rate)
            .round() as usize)
            .max(MIN_NOTE_DURATION_FRAMES);
        self.enqueue_pending_note_off(PendingNoteOff {
            target_node_id: node_id,
            note,
            remaining_frames: dur_frames,
        });
        self.audition_frames_remaining = self
            .audition_frames_remaining
            .max(dur_frames + (self.sample_rate as usize));
        true
    }

    pub(crate) fn set_synth_params_internal(
        &mut self,
        attack_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
        drive: f32,
        reverb_mix: f32,
    ) {
        self.ensure_default_graph();
        let attack_s = attack_ms
            .is_finite()
            .then(|| (attack_ms / MS_PER_SECOND).clamp(MIN_ATTACK_SECS, MAX_ATTACK_DECAY_SECS));
        let decay_s = decay_ms.is_finite().then(|| {
            (decay_ms / MS_PER_SECOND).clamp(MIN_DECAY_RELEASE_SECS, MAX_ATTACK_DECAY_SECS)
        });
        let sustain_clamped = sustain.is_finite().then(|| sustain.clamp(0.0, 1.0));
        let release_s = release_ms.is_finite().then(|| {
            (release_ms / MS_PER_SECOND).clamp(MIN_DECAY_RELEASE_SECS, MAX_NOTE_DURATION_SECS)
        });
        let drive_clamped = drive.is_finite().then(|| drive.clamp(0.0, 1.0));

        if let Some(node_id) = self.find_synth_node_id(DEFAULT_SAW_WAVEFORM_KEY) {
            for (param, maybe_val) in [
                (PARAM_ATTACK, attack_s),
                (PARAM_DECAY, decay_s),
                (PARAM_SUSTAIN, sustain_clamped),
                (PARAM_RELEASE, release_s),
                (PARAM_DRIVE, drive_clamped),
            ] {
                let Some(val) = maybe_val else {
                    continue;
                };
                if !self.punch_in_active {
                    self.lookup.update_punch_in_baseline(node_id, param, val);
                }
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::UpdateParam(
                        node_id,
                        Cow::Borrowed(param),
                        val,
                    ));
            }
        }

        if let Some(mix_clamped) = reverb_mix.is_finite().then(|| reverb_mix.clamp(0.0, 1.0)) {
            let node_count = self.lookup.nodes.len();
            for idx in 0..node_count {
                if self.lookup.nodes[idx].is_reverb {
                    let reverb_id = self.lookup.nodes[idx].node_id;
                    if !self.punch_in_active {
                        self.lookup
                            .update_punch_in_baseline(reverb_id, PARAM_MIX, mix_clamped);
                    }
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            reverb_id,
                            Cow::Borrowed(PARAM_MIX),
                            mix_clamped,
                        ));
                }
            }
        }
    }
}

/// Downmixes multi-channel interleaved PCM (`channels > 2`) cleanly into interleaved stereo (`2` ch),
/// preserving exact frame count, timing, and symmetric L/R channel energy without stride corruption.
#[must_use]
pub fn downmix_multichannel_to_stereo(pcm: &[f32], channels: usize) -> Vec<f32> {
    const CENTER_WEIGHT: f32 = core::f32::consts::FRAC_1_SQRT_2;
    const SURROUND_3CH_INV: f32 = 1.0 / (1.0 + CENTER_WEIGHT);
    const SURROUND_51_INV: f32 = 1.0 / (1.0 + CENTER_WEIGHT + CENTER_WEIGHT);

    let frames = pcm.len() / channels;
    let mut stereo = Vec::with_capacity(frames * STEREO_CHANNEL_COUNT);
    match channels {
        3 => {
            for frame in pcm.as_chunks::<3>().0 {
                let c = CENTER_WEIGHT * frame[2];
                stereo.push((frame[0] + c) * SURROUND_3CH_INV);
                stereo.push((frame[1] + c) * SURROUND_3CH_INV);
            }
        }
        6 => {
            for frame in pcm.as_chunks::<6>().0 {
                let c = CENTER_WEIGHT * frame[2];
                let sl = CENTER_WEIGHT * frame[4];
                let sr = CENTER_WEIGHT * frame[5];
                stereo.push((frame[0] + c + sl) * SURROUND_51_INV);
                stereo.push((frame[1] + c + sr) * SURROUND_51_INV);
            }
        }
        _ => {
            let left_count = channels.div_ceil(STEREO_CHANNEL_COUNT) as f32;
            let right_count = (channels / STEREO_CHANNEL_COUNT).max(1) as f32;
            let inv_l = 1.0 / left_count;
            let inv_r = 1.0 / right_count;
            for frame in pcm.chunks_exact(channels) {
                let mut l = 0.0_f32;
                let mut r = 0.0_f32;
                for (ch_idx, &sample) in frame.iter().enumerate() {
                    if ch_idx % STEREO_CHANNEL_COUNT == 0 {
                        l += sample;
                    } else {
                        r += sample;
                    }
                }
                stereo.push(l * inv_l);
                stereo.push(r * inv_r);
            }
        }
    }
    stereo
}
