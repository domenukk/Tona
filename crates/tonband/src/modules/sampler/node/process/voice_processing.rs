//! Voice processing helpers and standard/granular voice dispatch.
//!
//! Contains the per-voice iteration logic, filter coefficient calculation,
//! pitch factor computation, and the granular synthesis path.

use super::{
    super::{SampleData, SamplerNode},
    types::{
        FilterCoeffsMut, GRAIN_OVERLAP, MAX_Q32_SAFE_SPEED, MIN_RELEASE_TIME, MS_TO_SECONDS,
        SamplerStaticContext, SamplerTimeStretchMode, StandardVoiceArgs, VoiceSpecificArgs,
        compute_voice_loop_bounds_q32, cutoff_hz, normalized_cutoff, q32_to_frac_f32,
        q32_to_frame_isize, try_spawn_wsola_grain, wrap_voice_loop_bounds_q32_with_reverse_mode,
    },
};
use crate::{
    dsp::hermite_interp, graph::LoopMode,
    modules::drum_machine::sample_articulation::exact_semitone_ratio_f32,
};

const DEFAULT_WARP_GRAIN_SECS: f32 = 0.088;
const DEFAULT_STRETCH_GRAIN_SECS: f32 = 0.044;
const WARP_GRAIN_OVERLAP: f32 = 4.0;
const SQUARED_HANN_NORM: f32 = 2.0 / 3.0;
impl SamplerNode {
    /// Drains one disk-stream ringbuffer slot into `voice.rolling_cache` with playhead-aware
    /// backpressure so already-buffered unread audio at and ahead of `(pos_q32 >> 32)` is never
    /// overwritten. Keeps `STREAM_CACHE_BEHIND_MARGIN_FRAMES` (clamped to `cache_frames / 4`)
    /// behind the playhead for Hermite/sinc interpolation taps.
    pub(crate) fn drain_voice_queue_slot(
        rx: &mut crate::modules::sampler::types::SyncConsumer<i16>,
        v: &mut crate::modules::sampler::state::SamplerVoice,
    ) {
        const PCM_INV_SCALE: f32 = 1.0 / 32_768.0;
        const MARGIN_CACHE_DIVISOR: u64 = 4;
        let cache_len_usize = v.rolling_cache.len();
        let Some(cache_len_nz) = core::num::NonZeroU64::new(cache_len_usize as u64) else {
            return;
        };
        let cache_len = cache_len_nz.get();
        let channels = v
            .zone
            .as_ref()
            .map_or(2u64, |z| u64::from(z.channels.max(1)));
        let cache_frames = cache_len / channels;
        if cache_frames == 0 {
            return;
        }
        let margin_frames = crate::modules::sampler::constants::STREAM_CACHE_BEHIND_MARGIN_FRAMES
            .min(cache_frames / MARGIN_CACHE_DIVISOR);
        let playhead_frame = (v.pos_q32() >> crate::fast_math::Q32_SHIFT).max(0) as u64;
        let keep_from_sample = playhead_frame
            .saturating_sub(margin_frames)
            .saturating_mul(channels);
        let max_write_pos = keep_from_sample.saturating_add(cache_len);
        let raw_room = max_write_pos.saturating_sub(v.cache_write_pos);
        // Align transfers to complete interleaved audio frames so stereo pairs never split.
        let aligned_room = raw_room - (raw_room % channels);
        if aligned_room == 0 {
            return;
        }
        let avail_samples = rx.0.slots() as u64;
        let aligned_avail = avail_samples - (avail_samples % channels);
        let to_pop = aligned_room.min(aligned_avail);
        for _ in 0..to_pop {
            match rx.0.pop() {
                Ok(val) => {
                    let fval = f32::from(val) * PCM_INV_SCALE;
                    let write_idx = (v.cache_write_pos % cache_len_nz) as usize;
                    v.rolling_cache[write_idx] = fval;
                    v.cache_write_pos = v.cache_write_pos.saturating_add(1);
                }
                Err(rtrb::PopError::Empty) => break,
            }
        }
    }

    pub(crate) fn drain_voice_queues(&mut self) {
        for (idx, rx_opt) in self.voice_rxs.iter_mut().enumerate() {
            if let Some(rx) = rx_opt {
                if let Some(v) = self
                    .voices
                    .iter_mut()
                    .find(|v| v.playing && v.stream_idx == Some(idx))
                {
                    Self::drain_voice_queue_slot(rx, v);
                } else {
                    let drained = Self::discard_voice_rx(&mut rx.0);
                    if drained > 0 {
                        crate::logging::debug!(
                            "SamplerNode: discarded {drained} stale samples on idle stream slot {idx}"
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn record_audio_input(&mut self, record_in: Option<&crate::graph::AudioBuffer>) {
        if !self.recording_active {
            return;
        }
        let (Some(record_buf), Some(tx)) = (record_in, self.record_tx.as_mut()) else {
            return;
        };
        let gain = record_buf.gain();
        let raw = record_buf.as_raw();
        let channels = record_buf.channels();
        let frames = record_buf.frames();

        for i in 0..frames {
            for c in 0..2 {
                let sample = if c < channels {
                    raw[i * channels + c]
                } else if channels == 1 {
                    raw[i]
                } else {
                    0.0
                };
                let sample_i16 = ((sample * gain).clamp(-1.0, 1.0) * 32767.0) as i16;
                if tx.0.push(sample_i16).is_err() {
                    crate::logging::debug!("Sampler: record ring buffer full, sample dropped");
                }
            }
        }
    }

    pub(crate) fn handle_midi_events_block(&mut self, evs: &[crate::TimedMidiEvent]) {
        if evs.is_empty() {
            return;
        }
        let mut sorted = core::mem::take(&mut self.scratch.midi_sort_scratch);
        super::collect_clamped_midi_events(&mut sorted, evs);
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(&mut sorted, usize::MAX);
        let slice = sorted.as_slice();
        let mut idx = 0usize;
        while idx < slice.len() {
            let group_timing = slice[idx].timing;
            let mut end = idx + 1;
            while end < slice.len() && slice[end].timing == group_timing {
                end += 1;
            }
            let delay = group_timing as usize;
            for ev in &slice[idx..end] {
                if !matches!(
                    ev.event,
                    crate::MidiEvent::NoteOn { .. } | crate::MidiEvent::NoteOff { .. }
                ) {
                    self.dispatch_midi_event(ev.event, delay);
                }
            }
            for ev in &slice[idx..end] {
                if matches!(
                    ev.event,
                    crate::MidiEvent::NoteOn { .. } | crate::MidiEvent::NoteOff { .. }
                ) {
                    self.dispatch_midi_event(ev.event, delay);
                }
            }
            idx = end;
        }
        sorted.clear();
        self.scratch.midi_sort_scratch = sorted;
    }

    pub(crate) fn handle_midi_events_at_slice(&mut self, evs: &[crate::TimedMidiEvent]) {
        for ev in evs {
            if !matches!(
                ev.event,
                crate::MidiEvent::NoteOn { .. } | crate::MidiEvent::NoteOff { .. }
            ) {
                self.dispatch_midi_event(ev.event, 0);
            }
        }
        for ev in evs {
            if matches!(
                ev.event,
                crate::MidiEvent::NoteOn { .. } | crate::MidiEvent::NoteOff { .. }
            ) {
                self.dispatch_midi_event(ev.event, 0);
            }
        }
    }

    fn dispatch_midi_event(&mut self, event: crate::MidiEvent, delay: usize) {
        match event {
            crate::MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if velocity > 0.0 {
                    self.trigger_voice_on_channel(channel, note, velocity, delay);
                } else {
                    self.release_voice_on_channel_at(Some(channel), note, 0.0, delay);
                }
            }
            crate::MidiEvent::NoteOff {
                channel,
                note,
                velocity,
            } => {
                self.release_voice_on_channel_at(Some(channel), note, velocity, delay);
            }
            crate::MidiEvent::PitchBend { value, .. } => {
                self.pitch_smoother
                    .set_target(value * 2.0 + self.pitch_offset + self.pitch_cents / 100.0);
            }
            crate::MidiEvent::ChannelPressure { pressure, .. }
            | crate::MidiEvent::PolyPressure { pressure, .. } => {
                self.cutoff_smoother
                    .set_target((normalized_cutoff(self.cutoff) + pressure * 0.5).clamp(0.0, 1.0));
            }
            crate::MidiEvent::ControlChange {
                controller, value, ..
            } => {
                if controller == 73 {
                    self.next_attack = Some(value);
                } else if controller == 72 {
                    self.next_release = Some(value);
                } else if controller == 71 {
                    let res = value.clamp(0.0, 1.0);
                    self.midi_res_override = Some(res);
                    self.last_res_param = self.resonance;
                    self.res_smoother.set_target(res);
                } else if controller == 74 {
                    let cutoff = value.clamp(0.0, 1.0);
                    self.midi_cutoff_override = Some(cutoff);
                    self.last_cutoff_param = self.cutoff;
                    self.cutoff_smoother.set_target(cutoff);
                } else if controller
                    == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_SWITCH
                {
                    let enabled = value >= 0.5;
                    self.portamento_switch = Some(enabled);
                    if !enabled {
                        for v in &mut self.voices {
                            v.glide_note_offset = 0.0;
                        }
                    }
                } else if controller
                    == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_TIME
                {
                    self.portamento_time = value.clamp(0.0, 5.0);
                } else if controller
                    == crate::modules::sequencer::engine::SequencerEngine::CC_SAMPLE_START_OFFSET
                {
                    self.next_offset = Some(value);
                } else if controller == crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF {
                    for v in &mut self.voices {
                        if v.playing {
                            if delay == 0 {
                                v.release_delay = None;
                                v.env.release();
                                v.filter_env.release();
                            } else {
                                v.release_delay = Some(delay);
                            }
                        }
                    }
                } else if controller == crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF {
                    for v in &mut self.voices {
                        if v.playing {
                            v.release_delay = None;
                            v.env.force_release_fast(self.engine_sample_rate);
                            v.filter_env.force_release_fast(self.engine_sample_rate);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn resolve_parameter_indices(&mut self, context: &crate::graph::ProcessContext<'_>) {
        if self.params_resolved {
            return;
        }
        self.pitch_idx = context.get_parameter_index(&crate::data_model::ParameterId::Standard(
            crate::data_model::StandardParameter::Pitch,
        ));
        self.cutoff_idx = context.get_parameter_index(&crate::data_model::ParameterId::Standard(
            crate::data_model::StandardParameter::Cutoff,
        ));
        self.res_idx = context.get_parameter_index(&crate::data_model::ParameterId::Standard(
            crate::data_model::StandardParameter::Resonance,
        ));
        self.params_resolved = true;
    }

    pub(crate) fn calculate_filter_coefficients(
        &self,
        chunk_frames: usize,
        c_vals: &[f32],
        r_vals: &[f32],
        coeffs: &mut FilterCoeffsMut<'_>,
    ) {
        let mut i = 0;

        while i < chunk_frames {
            let nyquist = self.engine_sample_rate * 0.45;
            let fc_hz = cutoff_hz(c_vals[i]);
            let fc = if nyquist < 20.0 {
                nyquist
            } else {
                fc_hz.clamp(20.0, nyquist)
            };
            let q = crate::dsp::filter::resonance_to_svf_q(r_vals[i]);
            let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / self.engine_sample_rate);
            coeffs.gs[i] = g;
            let k = 1.0 / q;
            coeffs.ks[i] = k;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;

            coeffs.a1s[i] = if a1 < 1e-20 { 0.0 } else { a1 };
            coeffs.a2s[i] = if a2 < 1e-20 { 0.0 } else { a2 };
            coeffs.a3s[i] = if a3 < 1e-20 { 0.0 } else { a3 };
            let g_clamped = g.clamp(0.0, 1.0);
            coeffs.ladder_factors[i] = 1.0 / (1.0 + g_clamped);
            i += 1;
        }
    }

    pub(crate) fn decay_voice_glide_offsets(&mut self, chunk_frames: usize) {
        if chunk_frames == 0 {
            return;
        }
        let glide_decay = if self.portamento_time > 0.001 {
            let tau_sec = (self.portamento_time * 0.25).max(0.002);
            crate::fast_math::fast_exp(
                -(chunk_frames as f32) / (tau_sec * self.engine_sample_rate.max(1.0)),
            )
        } else {
            0.0
        };
        for v in &mut self.voices {
            if !v.playing {
                continue;
            }
            if v.glide_note_offset.abs() > 1e-4 {
                v.glide_note_offset *= glide_decay;
                if v.glide_note_offset.abs() <= 1e-4 {
                    v.glide_note_offset = 0.0;
                }
            } else {
                v.glide_note_offset = 0.0;
            }
        }
    }

    pub(crate) fn calculate_voice_pitch_factors(
        &self,
        p_off_base: f32,
        vocoder_done: &[bool],
        factors: &mut [f32],
    ) {
        for (v_idx, v) in self.voices.iter().enumerate() {
            if v_idx >= vocoder_done.len() || v_idx >= factors.len() {
                break;
            }
            if !v.playing || vocoder_done[v_idx] {
                continue;
            }
            if let Some(zone) = &v.zone {
                let actual_p_off = p_off_base
                    + v.glide_note_offset
                    + if zone.layer == 1 {
                        self.layer_b_pitch[v.note as usize]
                    } else {
                        0.0
                    };
                let note_diff = if v.slice_range.is_some() {
                    if v.is_melodic_slice {
                        f32::from(v.note) - 60.0
                    } else {
                        0.0
                    }
                } else {
                    f32::from(v.note) - f32::from(zone.root_note)
                };
                factors[v_idx] = if let Some(tuning) = &self.tuning_table {
                    if v.slice_range.is_some() && !v.is_melodic_slice {
                        exact_semitone_ratio_f32(actual_p_off)
                    } else if v.is_melodic_slice {
                        exact_semitone_ratio_f32(actual_p_off + note_diff)
                    } else if let Some(ratio) = tuning.sample_playback_ratio(v.note, zone.root_note)
                    {
                        ratio * exact_semitone_ratio_f32(actual_p_off)
                    } else {
                        exact_semitone_ratio_f32(actual_p_off + note_diff)
                    }
                } else {
                    exact_semitone_ratio_f32(actual_p_off + note_diff)
                };
            }
        }
    }

    pub(crate) fn process_standard_voices(&mut self, mut args: StandardVoiceArgs<'_>) {
        use crate::fast_math::FastMathExt;
        if args.context.budget_exceeded() {
            self.shed_excess_voices_for_budget(self.engine_sample_rate);
        }
        let stretch_mode = SamplerTimeStretchMode::from_param(self.time_stretch);
        let static_ctx = SamplerStaticContext {
            engine_sample_rate: self.engine_sample_rate,
            storage: self.storage.0.as_deref(),
            sqrt_input_gain: (1.0 + self.drive).fast_sqrt(),
            speed: args.speed_in.max(0.01) * self.warp_speed.max(0.01),
            bpm_sync: self.bpm_sync,
            grain_size: self.grain_size,
            stretch_mode,
            filter_type: self.get_filter_type(),
            release: self.release,
            attack: self.attack,
            decay: self.decay,
            sustain: self.sustain,
            filter_attack: self.filter_attack,
            filter_decay: self.filter_decay,
            filter_sustain: self.filter_sustain,
            filter_release: self.filter_release,
            filter_env_amount: self.filter_env_amount,
            filter_keytrack: self.filter_keytrack,
            sample_start: self.sample_start,
            sample_end: self.sample_end,
            loop_start: self.loop_start,
            loop_end: self.loop_end,
            linear_interpolation: self.linear_interpolation,
            reverse_play_mode: self.reverse_play_mode,
            layer_b_cutoff: &self.layer_b_cutoff,
            layer_b_resonance: &self.layer_b_resonance,
        };

        for (v_idx, v) in self.voices.iter_mut().enumerate() {
            if !v.playing || args.vocoder_done.get(v_idx).is_some_and(|&done| done) {
                continue;
            }
            if let Some(zone) = v.zone.take() {
                if zone.loop_mode != LoopMode::PingPong {
                    v.ping_pong_reverse = false;
                }

                let total_frames = Self::zone_total_frames(&zone);
                if total_frames == 0 {
                    v.playing = false;
                    Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, v);
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, zone.data);
                    continue;
                }

                let calculated_sr_ratio = zone.sample_rate / self.engine_sample_rate;
                if calculated_sr_ratio > 32.0 {
                    crate::logging::error!(
                        "process_standard_voices: sr_ratio {calculated_sr_ratio} exceeds limit! Deactivating voice."
                    );
                    v.playing = false;
                    Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, v);
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, zone.data);
                    continue;
                }
                let sr_ratio = calculated_sr_ratio;
                if zone.layer == 1 {
                    const LAYER_B_PITCH_SMOOTH_SECS: f32 = 0.010;
                    let dt_frames = args.chunk_frames.max(1) as f32;
                    let alpha = 1.0
                        - libm::expf(
                            -dt_frames
                                / (LAYER_B_PITCH_SMOOTH_SECS * self.engine_sample_rate.max(1.0)),
                        );
                    let target = self.layer_b_pitch[v.note as usize];
                    v.smooth_layer_b_pitch += alpha * (target - v.smooth_layer_b_pitch);
                }
                let pitch_factor = args.voice_pitch_factors.get(v_idx).copied().unwrap_or(1.0);

                let db_gain = crate::fast_math::db_to_linear(zone.attenuation_db)
                    * v.layer_gain
                    * v.slice_gain;

                let pan = (zone.pan + self.pan).clamp(-1.0, 1.0);
                let left_pan =
                    crate::fast_math::fast_cos((pan + 1.0) * core::f32::consts::PI / 4.0);
                let right_pan =
                    crate::fast_math::fast_sin((pan + 1.0) * core::f32::consts::PI / 4.0);

                let voice_args = VoiceSpecificArgs {
                    v,
                    zone: &zone,
                    pitch_factor,
                    sr_ratio,
                    db_gain,
                    left_pan,
                    right_pan,
                    total_frames,
                };

                let eff_mode = match voice_args.v.clip_env.stretch_override {
                    Some(super::super::clip_engine::ClipStretchOverride::Off) => {
                        SamplerTimeStretchMode::Off
                    }
                    Some(super::super::clip_engine::ClipStretchOverride::Beats) => {
                        SamplerTimeStretchMode::Stretch
                    }
                    Some(_) => SamplerTimeStretchMode::Warp,
                    None => stretch_mode,
                };
                match eff_mode {
                    SamplerTimeStretchMode::Stretch | SamplerTimeStretchMode::Warp => {
                        Self::process_granular_voice(&static_ctx, voice_args, &mut args);
                    }
                    SamplerTimeStretchMode::Repitch => {
                        let bpm_ratio = zone
                            .base_bpm
                            .filter(|&b| b > 0.0)
                            .map_or(1.0, |b| args.context.transport.bpm / b.max(1.0));
                        let saved_speed = args.speed_in;
                        args.speed_in = (saved_speed * bpm_ratio).clamp(0.05, 8.0);
                        Self::process_regular_voice(&static_ctx, voice_args, &mut args);
                        args.speed_in = saved_speed;
                    }
                    SamplerTimeStretchMode::Off => {
                        Self::process_regular_voice(&static_ctx, voice_args, &mut args);
                    }
                }
                v.zone = Some(zone);
            }

            if v.playing && v.env.is_idle() {
                v.playing = false;
                Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, v);
                if let Some(z) = v.zone.take() {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
            } else if v.playing
                && let Some(stream_idx) = v.stream_idx
                && let Some(ref z) = v.zone
                && matches!(z.data, SampleData::Disk(_))
                && !v.rolling_cache.is_empty()
            {
                let ch_u64 = u64::from(z.channels.max(1));
                let cur_frame = (v.pos_q32() >> crate::fast_math::Q32_SHIFT).max(0) as u64;
                let cur_sample = cur_frame.saturating_mul(ch_u64);
                let earliest_valid = v
                    .cache_write_pos
                    .saturating_sub(v.rolling_cache.len() as u64)
                    .max(v.cache_origin_pos);
                if cur_sample < earliest_valid {
                    let seek_frame = cur_frame.min(u64::from(u32::MAX)) as u32;
                    Self::reseek_disk_voice_stream(
                        &mut self.command_tx,
                        &mut self.voice_rxs,
                        stream_idx,
                        z.root_note as usize,
                        seek_frame,
                        ch_u64,
                        v,
                    );
                }
            }
        }

        for slot in &mut *self.stolen_fadeout_voices {
            let Some(v) = slot.as_mut() else { continue };
            if !v.playing || v.env.is_idle() {
                v.playing = false;
                v.dying = false;
                if let Some(z) = v.zone.take() {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
                continue;
            }
            if let Some(zone) = v.zone.take() {
                let total_frames = Self::zone_total_frames(&zone);
                if total_frames == 0 {
                    v.playing = false;
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, zone.data);
                    continue;
                }
                let calculated_sr_ratio = zone.sample_rate / self.engine_sample_rate;
                let actual_p_off = self.pitch_offset
                    + (self.pitch_cents / 100.0)
                    + if zone.layer == 1 {
                        self.layer_b_pitch[v.note as usize]
                    } else {
                        0.0
                    };
                let note_diff = if v.slice_range.is_some() {
                    0.0
                } else {
                    f32::from(v.note) - f32::from(zone.root_note)
                };
                let pitch_factor = if let Some(tuning) = &self.tuning_table {
                    if v.slice_range.is_some() {
                        exact_semitone_ratio_f32(actual_p_off)
                    } else if let Some(ratio) = tuning.sample_playback_ratio(v.note, zone.root_note)
                    {
                        ratio * exact_semitone_ratio_f32(actual_p_off)
                    } else {
                        exact_semitone_ratio_f32(actual_p_off + note_diff)
                    }
                } else {
                    exact_semitone_ratio_f32(actual_p_off + note_diff)
                };
                let db_gain = crate::fast_math::db_to_linear(zone.attenuation_db)
                    * v.layer_gain
                    * v.slice_gain;
                let pan = (zone.pan + self.pan).clamp(-1.0, 1.0);
                let left_pan =
                    crate::fast_math::fast_cos((pan + 1.0) * core::f32::consts::PI / 4.0);
                let right_pan =
                    crate::fast_math::fast_sin((pan + 1.0) * core::f32::consts::PI / 4.0);
                let voice_args = VoiceSpecificArgs {
                    v,
                    zone: &zone,
                    pitch_factor,
                    sr_ratio: calculated_sr_ratio,
                    db_gain,
                    left_pan,
                    right_pan,
                    total_frames,
                };
                Self::process_regular_voice(&static_ctx, voice_args, &mut args);
                v.zone = Some(zone);
                if v.playing && v.env.is_idle() {
                    v.playing = false;
                    if let Some(z) = v.zone.take() {
                        Self::retire_sample_data(
                            &mut self.garbage_tx,
                            &mut self.garbage_rx,
                            z.data,
                        );
                    }
                }
            }
        }
    }
    fn process_granular_voice(
        static_ctx: &SamplerStaticContext<'_>,
        voice_args: VoiceSpecificArgs<'_>,
        args: &mut StandardVoiceArgs<'_>,
    ) {
        let v = &mut *voice_args.v;
        let zone = voice_args.zone;
        let sr_ratio = voice_args.sr_ratio;
        let total_frames = voice_args.total_frames;
        let chunk_frames = args.chunk_frames;
        let out_channels = args.out_channels;
        let chunk_start = args.chunk_start;

        let default_grain_secs = if static_ctx.stretch_mode == SamplerTimeStretchMode::Warp {
            DEFAULT_WARP_GRAIN_SECS
        } else {
            DEFAULT_STRETCH_GRAIN_SECS
        };
        let eff_grain_secs = if static_ctx.grain_size > 0.001 {
            (static_ctx.grain_size / MS_TO_SECONDS).max(0.01)
        } else if v.clip_env.warp_map.is_active() {
            0.020
        } else {
            default_grain_secs
        };
        let grain_size_samples = (eff_grain_secs * static_ctx.engine_sample_rate).max(1.0);
        let grain_overlap = if static_ctx.stretch_mode == SamplerTimeStretchMode::Warp {
            WARP_GRAIN_OVERLAP
        } else {
            GRAIN_OVERLAP
        };
        let (l_start_q32, l_end_q32) =
            compute_voice_loop_bounds_q32(static_ctx, v, zone, total_frames);
        let r_val = if static_ctx.release < MIN_RELEASE_TIME {
            0.0
        } else {
            v.release.unwrap_or(static_ctx.release)
        };
        v.env.set_params(
            v.attack.unwrap_or(static_ctx.attack),
            v.decay.unwrap_or(static_ctx.decay),
            v.sustain.unwrap_or(static_ctx.sustain),
            r_val,
            static_ctx.engine_sample_rate,
        );
        let step_sign = if zone.loop_mode == LoopMode::Reverse {
            -1.0
        } else {
            1.0
        };
        let is_one_shot = zone.loop_mode == LoopMode::Off
            || (zone.loop_mode == LoopMode::Reverse
                && v.clip_env.reverse_one_shot.unwrap_or(
                    static_ctx.reverse_play_mode == super::super::ReversePlayMode::OneShot,
                ));
        let eff_pf = v
            .clip_env
            .pitch_st_override
            .map_or(voice_args.pitch_factor, exact_semitone_ratio_f32);
        let grain_pitch = eff_pf * sr_ratio * step_sign;

        let mut warp_speed = v.clip_env.speed_override.unwrap_or(static_ctx.speed);
        if v.clip_env.speed_override.is_none()
            && let Some(base_bpm) = zone.base_bpm
            && base_bpm > 0.0
        {
            warp_speed *= args.context.transport.bpm / base_bpm.max(1.0);
        }
        let raw_advance = warp_speed * sr_ratio * step_sign;
        let safe_advance = if raw_advance.is_finite() {
            raw_advance.clamp(-MAX_Q32_SAFE_SPEED, MAX_Q32_SAFE_SPEED)
        } else {
            0.0
        };
        let pos_advance_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(safe_advance);
        let safe_grain_pitch = if grain_pitch.is_finite() {
            grain_pitch.clamp(-MAX_Q32_SAFE_SPEED, MAX_Q32_SAFE_SPEED)
        } else {
            0.0
        };
        let grain_pitch_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(safe_grain_pitch);

        for i in 0..chunk_frames {
            if let Some(rem) = v.release_delay {
                if rem == 0 {
                    v.release_delay = None;
                    v.env.release();
                    v.filter_env.release();
                } else {
                    v.release_delay = Some(rem - 1);
                }
            }
            if v.delay > 0 {
                v.delay -= 1;
                continue;
            }
            let _env = v.env.process();
            let _f_env = v.filter_env.process();
            if v.env.is_idle() {
                v.playing = false;
                break;
            }

            let cur_pos_q32 = if v.clip_env.warp_map.is_active() {
                let (src_f, _) = v
                    .clip_env
                    .warp_map
                    .map_frame(v.clip_env.elapsed_frames as f32);
                let q = crate::fast_math::f32_to_i64_q32_32_soft_free(src_f);
                v.set_pos_q32(q);
                q
            } else {
                v.pos_q32()
            };
            let (clip_g, clip_done) = v.clip_env.step_frame();
            let in_bounds = !is_one_shot || (cur_pos_q32 >= l_start_q32 && cur_pos_q32 < l_end_q32);
            if in_bounds {
                try_spawn_wsola_grain(
                    v,
                    zone,
                    grain_size_samples,
                    grain_overlap,
                    (l_start_q32, l_end_q32),
                );
            }
            Self::render_active_grains(
                v,
                zone,
                grain_pitch_q32,
                (
                    out_channels,
                    voice_args.db_gain * clip_g,
                    voice_args.left_pan,
                    voice_args.right_pan,
                    total_frames,
                ),
                static_ctx,
                args,
                (chunk_start, i),
            );
            if clip_done {
                v.env.state = crate::dsp::EnvelopeState::Idle;
                v.playing = false;
                break;
            }
            if !v.clip_env.warp_map.is_active() {
                let adv_q32 = if v.ping_pong_reverse {
                    pos_advance_q32.saturating_neg()
                } else {
                    pos_advance_q32
                };
                let next_q32 = cur_pos_q32.saturating_add(adv_q32);
                let wrapped_q32 = if next_q32 >= l_end_q32 || next_q32 < l_start_q32 {
                    wrap_voice_loop_bounds_q32_with_reverse_mode(
                        next_q32,
                        v,
                        zone.loop_mode,
                        static_ctx.reverse_play_mode,
                        l_start_q32,
                        l_end_q32,
                    )
                } else {
                    next_q32
                };
                v.set_pos_q32(wrapped_q32);
            }
        }
    }

    /// Renders audio from all active grains in the voice for a single sample frame.
    fn render_active_grains(
        v: &mut super::super::SamplerVoice,
        zone: &crate::modules::sampler::SampleZone,
        grain_pitch_q32: i64,
        voice: (usize, f32, f32, f32, usize),
        static_ctx: &SamplerStaticContext<'_>,
        args: &mut StandardVoiceArgs<'_>,
        frame: (usize, usize),
    ) {
        let (out_channels, db_gain, left_pan, right_pan, total_frames) = voice;
        let (chunk_start, frame_idx) = frame;
        let vel_amp_gain = if v.vel_mod_active {
            v.vel_mod.amp_gain * v.xfade_weight
        } else {
            v.velocity * v.xfade_weight
        };
        for g in &mut v.grains {
            if !g.active {
                continue;
            }

            let hann = 0.5
                * (1.0
                    - crate::fast_math::fast_cos(
                        core::f32::consts::TAU * crate::fast_math::phase_u64_to_unit_f32(g.phase),
                    ));
            let window = if static_ctx.stretch_mode == SamplerTimeStretchMode::Warp {
                hann * hann * SQUARED_HANN_NORM
            } else {
                hann
            };
            let g_pos_q32 = g.pos_q32();
            let g_idx = q32_to_frame_isize(g_pos_q32);
            let g_frac = q32_to_frac_f32(g_pos_q32);

            for ch in 0..out_channels {
                let sample_ch = match core::num::NonZeroUsize::new(zone.channels as usize) {
                    Some(zone_ch) if zone_ch.get() > 1 => ch % zone_ch,
                    Some(_) | None => 0,
                };

                let mut get_sample = |offset: isize| -> f32 {
                    let curr = g_idx.saturating_add(offset);
                    if curr < 0 || curr >= total_frames as isize {
                        return 0.0;
                    }
                    crate::modules::sampler::lookup::get_sample_flex(
                        crate::modules::sampler::lookup::SampleLookupContext {
                            block_valid: &mut v.block_valid,
                            block_start: &mut v.block_start,
                            block_buf: &mut v.block_buf,
                            byte_buf: &mut v.byte_buf,
                            stream_idx: v.stream_idx,
                            rolling_cache: &v.rolling_cache,
                            cache_write_pos: v.cache_write_pos,
                        },
                        zone,
                        (curr as u64) << crate::fast_math::Q32_SHIFT,
                        sample_ch,
                        static_ctx.storage,
                    )
                };

                let pan_gain = match (out_channels, ch) {
                    (1, _) => 1.0,
                    (_, 0) => left_pan,
                    (_, 1) => right_pan,
                    _ => 1.0,
                };
                let sample_base = if static_ctx.linear_interpolation {
                    let s1 = get_sample(0);
                    let s2 = get_sample(1);
                    s1 + g_frac * (s2 - s1)
                } else {
                    let s0 = get_sample(-1);
                    let s1 = get_sample(0);
                    let s2 = get_sample(1);
                    let s3 = get_sample(2);
                    hermite_interp(s0, s1, s2, s3, g_frac)
                };
                let sample =
                    sample_base * v.env.current_level * vel_amp_gain * db_gain * pan_gain * window;

                args.out_raw[(chunk_start + frame_idx) * out_channels + ch] += sample;
            }

            g.set_pos_q32(g_pos_q32.saturating_add(grain_pitch_q32));
            let old_phase = g.phase;
            g.phase = g
                .phase
                .wrapping_add(crate::fast_math::unit_f32_to_phase_u64(g.phase_inc));
            if g.phase < old_phase {
                g.active = false;
            }
        }
    }

    pub(crate) fn process_regular_voice(
        static_ctx: &SamplerStaticContext<'_>,
        voice_args: VoiceSpecificArgs<'_>,
        args: &mut StandardVoiceArgs<'_>,
    ) {
        match &voice_args.zone.data {
            SampleData::Ram(pcm) => {
                Self::process_regular_voice_ram(static_ctx, voice_args, args, pcm);
            }
            SampleData::Disk(_) => {
                Self::process_regular_voice_disk(static_ctx, voice_args, args);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec::Vec};

    use super::super::super::{SampleData, SampleZone, SamplerNode};
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, LoopMode, ProcessContext},
    };

    #[test]
    fn test_sampler_ladder_filter_audible_at_zero_drive() {
        let mut node = SamplerNode::new(4);
        node.drive = 0.0;
        node.cutoff = 0.5;
        node.resonance = 0.2;
        node.filter_type = 4.0; // FilterType::Ladder

        let pcm: Vec<f32> = (0..512).map(|i| (i as f32 * 0.1).sin() * 0.8).collect();
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm)),
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let mut pool = AudioBufferPool::new();
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let ctx = ProcessContext::new(44100.0, 2, 0);
        let out = node.process_buffer(inputs, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output from SamplerNode");
        };
        let peak = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak > 0.05,
            "SamplerNode with Ladder filter at drive=0.0 must be audible, got peak={peak}"
        );
    }

    #[test]
    fn test_sampler_node_pan_parameter_steers_stereo_balance() {
        let mut node = SamplerNode::new(4);
        assert_eq!(node.get_parameter("pan"), Some(DataValue::Control(0.0)));
        node.set_parameter("pan", DataValue::Control(-1.0));

        let pcm: Vec<f32> = (0..512).map(|i| (i as f32 * 0.1).sin() * 0.8).collect();
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm)),
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let mut pool = AudioBufferPool::new();
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let ctx = ProcessContext::new(48_000.0, 2, 0);
        let out = node.process_buffer(inputs, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected stereo audio output from SamplerNode");
        };
        let raw = out_buf.as_raw();
        let left_e: f32 = raw.iter().step_by(2).map(|s| s * s).sum();
        let right_e: f32 = raw.iter().skip(1).step_by(2).map(|s| s * s).sum();
        assert!(
            left_e > 0.01 && right_e < left_e * 1.0e-4,
            "Hard-left pan=-1.0 expected left_e >> right_e, got L={left_e}, R={right_e}"
        );
    }

    #[test]
    fn test_sampler_node_pan_audio_modulation_input_steers_stereo() {
        const TEST_SR: f32 = 48_000.0;
        const FRAMES: usize = 128;
        const HALF_FRAMES: usize = 64;
        const STEREO_CH: usize = 2;
        const HARD_LEFT: f32 = -1.0;
        const HARD_RIGHT: f32 = 1.0;
        const MIN_ENERGY: f32 = 0.005;
        const ISOLATION_RATIO: f32 = 1.0e-4;

        let mut node = SamplerNode::new(4);
        let pcm: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.12).sin() * 0.8).collect();
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm)),
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let mut pool = AudioBufferPool::new();
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        let mut pan_buf = pool.get_audio_buffer(FRAMES, 1);
        for (idx, sample) in pan_buf.as_raw_mut().iter_mut().enumerate() {
            *sample = if idx < HALF_FRAMES {
                HARD_LEFT
            } else {
                HARD_RIGHT
            };
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        inputs.push(DataValue::None); // pitch
        inputs.push(DataValue::None); // cutoff
        inputs.push(DataValue::None); // res
        inputs.push(DataValue::None); // record_in
        inputs.push(DataValue::None); // volume
        inputs.push(DataValue::None); // speed
        inputs.push(DataValue::Audio(pan_buf)); // pan

        let ctx = ProcessContext::new(TEST_SR, STEREO_CH, 0);
        let out = node.process_buffer(inputs, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected stereo audio output from SamplerNode");
        };
        let raw = out_buf.as_raw();
        let first_half = &raw[..HALF_FRAMES * STEREO_CH];
        let second_half = &raw[HALF_FRAMES * STEREO_CH..];
        let l1: f32 = first_half.iter().step_by(STEREO_CH).map(|s| s * s).sum();
        let r1: f32 = first_half
            .iter()
            .skip(1)
            .step_by(STEREO_CH)
            .map(|s| s * s)
            .sum();
        let l2: f32 = second_half.iter().step_by(STEREO_CH).map(|s| s * s).sum();
        let r2: f32 = second_half
            .iter()
            .skip(1)
            .step_by(STEREO_CH)
            .map(|s| s * s)
            .sum();
        assert!(
            l1 > MIN_ENERGY && r1 < l1 * ISOLATION_RATIO,
            "First half hard-left audio pan expected L >> R, got L={l1}, R={r1}"
        );
        assert!(
            r2 > MIN_ENERGY && l2 < r2 * ISOLATION_RATIO,
            "Second half hard-right audio pan expected R >> L, got L={l2}, R={r2}"
        );
    }

    #[test]
    fn test_sampler_midi_burst_overflow_preserves_note_off_on_looped_zone() {
        const TEST_SR: f32 = 48_000.0;
        const FRAMES: usize = 256;
        const OVERFLOW_EXTRA: usize = 8;
        const CC_CUTOFF: u8 = 74;
        const NOTE_C4: u8 = 60;

        let mut node = SamplerNode::new(4);
        node.release = 0.002;
        let pcm: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.1).sin() * 0.8).collect();
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm)),
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let mut pool = AudioBufferPool::new();
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_C4,
                velocity: 1.0,
            },
        });
        let total = crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK + OVERFLOW_EXTRA;
        for idx in 1..(total - 1) {
            midi.push(TimedMidiEvent {
                timing: (idx % 120) as u32,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: CC_CUTOFF,
                    value: 0.7,
                },
            });
        }
        midi.push(TimedMidiEvent {
            timing: 180,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: NOTE_C4,
                velocity: 0.0,
            },
        });

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let ctx = ProcessContext::new(TEST_SR, 2, 0);
        let out = node.process_buffer(inputs, FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);

        let stuck_sustaining = node.voices.iter().any(|v| {
            v.playing
                && !matches!(
                    v.env.state,
                    crate::dsp::EnvelopeState::Release | crate::dsp::EnvelopeState::Idle
                )
        });
        assert!(
            !stuck_sustaining,
            "SamplerNode looped voice must enter Release/Idle when NoteOff arrives after > MAX_EVENTS_PER_BLOCK burst"
        );
    }
}
