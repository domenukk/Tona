use smallvec::SmallVec;

use super::{LoopMode, SamplerNode};
use crate::dsp::EnvelopeState;

#[derive(Debug, Clone, Copy)]
struct ZoneCandidate {
    zone_idx: usize,
    xfade_weight: f32,
    rr_group: u8,
    seq_pos: u8,
    seq_len: u8,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VoiceSetupParams {
    pub zone_idx: usize,
    pub channel: u8,
    pub note: u8,
    pub velocity: f32,
    pub mix: f32,
    pub next_params: (Option<f32>, Option<f32>, Option<f32>),
    pub delay: usize,
    pub xfade_weight: f32,
}

impl SamplerNode {
    /// Finds an idle voice within `..self.max_voices` or steals one based on priority.
    pub(crate) fn find_or_steal_voice(&mut self) -> usize {
        if self.voices.is_empty() {
            return 0;
        }
        let voice_cap = self.max_voices.clamp(1, self.voices.len());

        // 1. Try to find a truly idle voice within the active polyphony cap.
        if let Some(idx) = self.voices[..voice_cap].iter().position(|v| !v.playing) {
            return idx;
        }

        // 2. No idle voices within `voice_cap`, must steal the lowest-priority voice.
        let mut best_idx = 0;
        let mut min_priority = i32::MAX;

        for (i, v) in self.voices[..voice_cap].iter().enumerate() {
            let priority = {
                let state_score = match v.env.state {
                    EnvelopeState::Idle => 0,
                    EnvelopeState::Release => 10,
                    EnvelopeState::Sustain => 100,
                    EnvelopeState::Decay => 200,
                    EnvelopeState::Attack => 1000,
                };
                let level_score = (v.env.current_level * 100.0) as i32;
                let age = (self.current_time - v.start_time) as i32;
                let dying_penalty = if v.dying { -5000 } else { 0 };

                state_score + level_score - age + dying_penalty
            };

            if priority < min_priority {
                min_priority = priority;
                best_idx = i;
            }
        }

        // If we are stealing a playing voice, copy to shadow fadeout pool so it fades out click-free.
        if self.voices[best_idx].playing {
            let src_voice = &self.voices[best_idx];
            if let Some(slot) = self
                .stolen_fadeout_voices
                .iter_mut()
                .find(|s| s.as_ref().is_none_or(|v| !v.playing || v.env.is_idle()))
                && let Some(existing) = slot.as_mut()
            {
                if let Some(z) = existing.zone.take() {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
                existing.copy_voice_state_from(src_voice);
                existing.dying = true;
                existing.env.force_release_fast(self.engine_sample_rate);
            }

            self.voices[best_idx].dying = true;
            self.voices[best_idx]
                .env
                .force_release_fast(self.engine_sample_rate);

            if let Some(idle_idx) = self.voices[..voice_cap].iter().position(|v| !v.playing) {
                return idle_idx;
            }
            if let Some(z) = self.voices[best_idx].zone.take() {
                Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
            }
            Self::release_voice_stream(
                &mut self.command_tx,
                &mut self.voice_rxs,
                &mut self.voices[best_idx],
            );
            self.voices[best_idx].dying = false;
            return best_idx;
        }

        best_idx
    }

    /// Retires an `Arc<MipMappedSampleBuffer>` without deallocating on the real-time audio thread.
    pub(crate) fn retire_mip_map_into(
        retired: &mut alloc::vec::Vec<
            alloc::sync::Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>,
        >,
        mm: alloc::sync::Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>,
    ) {
        if alloc::sync::Arc::strong_count(&mm) > 1 {
            drop(mm);
            return;
        }
        #[cfg(any(feature = "std", test))]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(any(feature = "std", test)))]
        let in_rt = false;
        if in_rt && retired.len() < retired.capacity() {
            retired.push(mm);
        } else {
            drop(mm);
        }
    }

    /// Removes the zone at `idx` together with its articulation, keeping the
    /// index-parallel `zones` / `zone_articulations` vectors aligned.
    pub(crate) fn remove_zone(&mut self, idx: usize) -> crate::modules::sampler::types::SampleZone {
        if idx < self.zone_articulations.len() {
            let mut art = self.zone_articulations.remove(idx);
            if let Some(old_mm) = art.mip_map.take() {
                Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
            }
        }
        self.zones.remove(idx)
    }

    /// Drops the MIP-map built from the previous PCM of the zone at `idx`.
    /// Must be called whenever a zone's `data` is replaced, otherwise voices
    /// keep playing the stale MIP-map instead of the new sample.
    pub(crate) fn invalidate_zone_mip_map(&mut self, idx: usize) {
        if let Some(articulation) = self.zone_articulations.get_mut(idx)
            && let Some(old_mm) = articulation.mip_map.take()
        {
            Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
        }
    }

    /// Pads `zone_articulations` with default (`mip_map = None`) entries to match `zones.len()`
    /// in-place within pre-reserved capacity.
    pub(crate) fn sync_zone_articulations_len(&mut self) {
        while self.zone_articulations.len() < self.zones.len() {
            self.zone_articulations
                .push(crate::modules::sampler::types::SampleZoneArticulation::default());
        }
    }

    #[inline]
    #[must_use]
    fn can_build_mip_maps_now(&self) -> bool {
        if cfg!(target_os = "none") || self.mip_map_policy != super::MipMapPolicy::BuildPyramid {
            return false;
        }
        #[cfg(any(feature = "std", test))]
        if crate::safety::is_in_real_time_context() {
            return false;
        }
        true
    }

    /// Appends a zone along with its articulation metadata (round-robin, velocity xfade, MIP-map).
    pub fn push_zone_with_articulation(
        &mut self,
        zone: crate::modules::sampler::types::SampleZone,
        mut articulation: crate::modules::sampler::types::SampleZoneArticulation,
    ) {
        if self.can_build_mip_maps_now()
            && articulation.mip_map.is_none()
            && zone.channels >= 1
            && let crate::modules::sampler::types::SampleData::Ram(ref pcm) = zone.data
            && !pcm.is_empty()
        {
            articulation.mip_map = Some(alloc::sync::Arc::new(
                crate::dsp::sinc_interp::MipMappedSampleBuffer::from_interleaved(
                    pcm,
                    zone.channels as usize,
                ),
            ));
        }
        self.sync_zone_articulations_len();
        self.zones.push(zone);
        self.zone_articulations.push(articulation);
    }

    /// Precomputes octave-decimated MIP-maps for all mono and stereo RAM sample zones
    /// when [`super::MipMapPolicy::BuildPyramid`] is active and outside real-time audio context.
    pub fn build_mip_maps(&mut self) {
        self.sync_zone_articulations_len();
        if self.can_build_mip_maps_now() {
            if !self.scratch.retired_mip_maps.is_empty() {
                self.scratch.retired_mip_maps.clear();
            }
            for (z, art) in self.zones.iter().zip(self.zone_articulations.iter_mut()) {
                if art.mip_map.is_none()
                    && z.channels >= 1
                    && let crate::modules::sampler::types::SampleData::Ram(ref pcm) = z.data
                    && !pcm.is_empty()
                {
                    art.mip_map = Some(alloc::sync::Arc::new(
                        crate::dsp::sinc_interp::MipMappedSampleBuffer::from_interleaved(
                            pcm,
                            z.channels as usize,
                        ),
                    ));
                }
            }
        }
    }

    pub(crate) fn sync_velocity_matrix(&mut self) {
        self.round_robin_mode =
            crate::modules::drum_machine::sample_articulation::RoundRobinMode::from_u8(
                crate::fast_math::round_f32(self.rr_mode.clamp(0.0, 2.0)) as u8,
            );
        self.velocity_matrix.vel_curve = self.vel_curve.clamp(-1.0, 1.0);
        self.velocity_matrix.vel_to_amp = self.vel_to_amp.clamp(0.0, 1.0);
        let cutoff_st = if (self.vel_to_cutoff - 12.0).abs() > 1e-6 {
            self.vel_to_cutoff
        } else {
            self.vel_to_cutoff_st
        };
        self.velocity_matrix.vel_to_cutoff_st = cutoff_st.clamp(-48.0, 48.0);
        self.velocity_matrix.vel_to_filter_env = self.vel_to_filter_env.clamp(-1.0, 1.0);
        self.velocity_matrix.vel_to_attack = self.vel_to_attack.clamp(-1.0, 1.0);
        self.velocity_matrix.vel_to_sample_offset = self.vel_to_sample_offset.clamp(0.0, 1.0);
        self.velocity_matrix.release_vel_to_release = self.release_vel_to_release.clamp(-1.0, 1.0);
    }

    /// Triggers a new voice on channel `0` (backward-compatible helper).
    pub(crate) fn trigger_voice(&mut self, note: u8, velocity: f32, delay: usize) {
        self.trigger_voice_on_channel(0, note, velocity, delay);
    }

    /// Triggers a new voice (or crossfaded/round-robin voices) recording MIDI `channel`
    /// so subsequent round-robin/MPE `NoteOff` events release only the matching voice.
    pub(crate) fn trigger_voice_on_channel(
        &mut self,
        channel: u8,
        note: u8,
        velocity: f32,
        delay: usize,
    ) {
        if !self.scratch.params_snapped && self.voices.iter().all(|v| !v.playing) {
            if self.scratch.smoother_initialized {
                self.pitch_smoother
                    .set_immediate(self.pitch_smoother.target);
                self.cutoff_smoother
                    .set_immediate(self.cutoff_smoother.target);
                self.res_smoother.set_immediate(self.res_smoother.target);
                self.last_cutoff_param = self.cutoff;
                self.last_res_param = self.resonance;
                self.scratch.params_snapped = true;
            } else {
                self.sync_initial_smoothers_before_midi();
            }
        }
        self.sync_velocity_matrix();
        crate::logging::debug!(
            "SamplerNode trigger_voice ch={channel}, note={note}, velocity={velocity}, zones_count={}",
            self.zones.len()
        );

        let is_slice_trigger = !self.state.slices.is_empty()
            && note >= 36
            && self
                .state
                .slices
                .get(usize::from(note - 36))
                .is_some_and(|&(s, e)| e > s);
        let slice_target_root = if is_slice_trigger {
            self.find_slice_target_zone().map(|(_, z)| z.root_note)
        } else {
            None
        };
        if is_slice_trigger && slice_target_root.is_none() {
            return;
        }
        let zone_lookup_note = if is_slice_trigger {
            self.find_slice_target_zone()
                .map_or(note, |(_, z)| z.note_range.0)
        } else {
            note
        };

        let has_articulation = self.zone_articulations.iter().any(|a| {
            a.vel_xfade_low > 0 || a.vel_xfade_high > 0 || a.seq_length > 1 || a.mip_map.is_some()
        });

        if !has_articulation {
            let mut match_indices: SmallVec<[usize; 16]> = SmallVec::new();
            for (i, z) in self.zones.iter().enumerate() {
                let note_matches = if let Some(target_root) = slice_target_root {
                    z.root_note == target_root && Self::zone_has_audio_frames(z)
                } else {
                    zone_lookup_note >= z.note_range.0 && zone_lookup_note <= z.note_range.1
                };
                if note_matches && velocity >= z.velocity_range.0 && velocity <= z.velocity_range.1
                {
                    match_indices.push(i);
                }
            }
            if match_indices.is_empty() {
                return;
            }
            let mix = self.layer_mix[slice_target_root.unwrap_or(zone_lookup_note) as usize];
            let next_params = (self.next_attack, self.next_release, self.next_offset);
            for i in match_indices {
                self.setup_single_voice_with_xfade(VoiceSetupParams {
                    zone_idx: i,
                    channel,
                    note,
                    velocity,
                    mix,
                    next_params,
                    delay,
                    xfade_weight: 1.0,
                });
            }
            self.next_attack = None;
            self.next_release = None;
            self.next_offset = None;
            return;
        }

        let mut candidates: SmallVec<[ZoneCandidate; 16]> = SmallVec::new();
        let mut group_seq_len = [0u8; 8];
        let vel_norm =
            crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(velocity);
        let vel_u8 = crate::fast_math::round_f32(vel_norm * 127.0) as u8;

        for (i, z) in self.zones.iter().enumerate() {
            let note_matches = if let Some(target_root) = slice_target_root {
                z.root_note == target_root && Self::zone_has_audio_frames(z)
            } else {
                zone_lookup_note >= z.note_range.0 && zone_lookup_note <= z.note_range.1
            };
            if !note_matches {
                continue;
            }
            let art = self.zone_articulations.get(i);
            let xfade_low = art.map_or(0, |a| a.vel_xfade_low);
            let xfade_high = art.map_or(0, |a| a.vel_xfade_high);
            let z_low_u8 = if z.velocity_range.1 <= 1.001 {
                crate::fast_math::round_f32(z.velocity_range.0.clamp(0.0, 1.0) * 127.0) as u8
            } else {
                crate::fast_math::round_f32(z.velocity_range.0.clamp(0.0, 127.0)) as u8
            };
            let z_high_u8 = if z.velocity_range.1 <= 1.001 {
                crate::fast_math::round_f32(z.velocity_range.1.clamp(0.0, 1.0) * 127.0) as u8
            } else {
                crate::fast_math::round_f32(z.velocity_range.1.clamp(0.0, 127.0)) as u8
            };
            let xfade_weight =
                crate::modules::drum_machine::sample_articulation::compute_velocity_xfade_weight(
                    vel_u8, z_low_u8, z_high_u8, xfade_low, xfade_high,
                );
            if xfade_weight > 0.0 {
                let rr_group = art.map_or(0, |a| a.rr_group).min(7);
                let seq_pos = art.map_or(0, |a| a.seq_position);
                let seq_len = art.map_or(1, |a| a.seq_length).max(1);
                if seq_len > group_seq_len[rr_group as usize] {
                    group_seq_len[rr_group as usize] = seq_len;
                }
                candidates.push(ZoneCandidate {
                    zone_idx: i,
                    xfade_weight,
                    rr_group,
                    seq_pos,
                    seq_len,
                });
            }
        }

        if candidates.is_empty() {
            return;
        }

        self.round_robin_mode =
            crate::modules::drum_machine::sample_articulation::RoundRobinMode::from_f32(
                self.rr_mode,
            );
        let mut selected_rr = [0u8; 8];
        for g in 0..8 {
            if group_seq_len[g] > 1 {
                selected_rr[g] =
                    crate::modules::drum_machine::sample_articulation::select_round_robin(
                        self.round_robin_mode,
                        group_seq_len[g],
                        &mut self.rr_counter[g],
                        &mut self.last_rr_idx[g],
                        &mut self.voice_rng_state,
                    );
            }
        }

        let mix = self.layer_mix[slice_target_root.unwrap_or(zone_lookup_note) as usize];
        let next_params = (self.next_attack, self.next_release, self.next_offset);

        for cand in candidates {
            if cand.seq_len > 1 && cand.seq_pos != selected_rr[cand.rr_group as usize] {
                continue;
            }
            self.setup_single_voice_with_xfade(VoiceSetupParams {
                zone_idx: cand.zone_idx,
                channel,
                note,
                velocity,
                mix,
                next_params,
                delay,
                xfade_weight: cand.xfade_weight,
            });
        }

        self.next_attack = None;
        self.next_release = None;
        self.next_offset = None;
    }

    #[cfg(test)]
    pub(crate) fn setup_single_voice(
        &mut self,
        zone_idx: usize,
        note: u8,
        velocity: f32,
        mix: f32,
        next_params: (Option<f32>, Option<f32>, Option<f32>),
        delay: usize,
    ) {
        self.setup_single_voice_with_xfade(VoiceSetupParams {
            zone_idx,
            channel: 0,
            note,
            velocity,
            mix,
            next_params,
            delay,
            xfade_weight: 1.0,
        });
    }

    pub(crate) fn setup_single_voice_with_xfade(&mut self, params: VoiceSetupParams) {
        let VoiceSetupParams {
            zone_idx,
            channel,
            note,
            velocity,
            mix,
            next_params,
            delay,
            xfade_weight,
        } = params;

        // Extract zone fields we need before any &mut self calls.
        // This avoids cloning the full SampleZone just to read scalars.
        let zone = &self.zones[zone_idx];
        let total_frames = Self::zone_total_frames(zone);
        if total_frames == 0 {
            crate::logging::debug!(
                "setup_single_voice: zone {} has 0 frames or channels=0; returning early.",
                zone.root_note
            );
            return;
        }
        let zone_layer = zone.layer;
        let zone_ampeg_attack = zone.ampeg_attack;
        let zone_ampeg_release = zone.ampeg_release;
        let zone_ampeg_decay = zone.ampeg_decay;
        let zone_ampeg_sustain = zone.ampeg_sustain;
        let zone_loop_mode = zone.loop_mode;
        let zone_loop_start = zone.loop_start;
        let zone_loop_end = zone.loop_end;
        let zone_offset = zone.offset;
        let zone_end = zone.end;
        let zone_root_note = zone.root_note;
        let is_pad_zone = zone.note_range.0 == zone.note_range.1;
        let zone_channels_u32 = zone.channels.max(1);
        #[cfg(feature = "time-stretch")]
        let zone_channels = zone.channels;
        let zone_art = self.zone_articulations.get(zone_idx);
        let zone_exclusive_group = zone_art.and_then(|a| a.exclusive_group);
        let zone_off_by = zone_art.and_then(|a| a.off_by);
        let is_disk = matches!(
            zone.data,
            crate::modules::sampler::types::SampleData::Disk(_)
        );
        let layer_gain = if zone_layer == 0 { 1.0 - mix } else { mix };
        if layer_gain <= 0.001 {
            return;
        }

        let mip_map = self
            .zone_articulations
            .get(zone_idx)
            .and_then(|a| a.mip_map.clone());
        self.sync_velocity_matrix();
        let vel_mod = self.velocity_matrix.evaluate_midi_velocity(velocity);
        let glide_active = self.portamento_time > 0.001 && self.portamento_switch != Some(false);
        let prev_glide_note = if glide_active {
            self.last_triggered_note
        } else {
            None
        };

        if self.state.legato
            && !is_disk
            && self.state.slices.is_empty()
            && self.try_retarget_legato_voice(
                channel,
                note,
                velocity,
                vel_mod,
                xfade_weight,
                layer_gain,
            )
        {
            return;
        }

        let voice_idx = self.find_or_steal_voice();
        self.last_triggered_voice_idx = Some(voice_idx);

        // Choke previous active voices on SFZ exclusive group (`group`/`off_by`), sliced playback,
        // or monophonic portamento glide.
        if let Some(trig_group) = zone_exclusive_group {
            for (idx, existing_v) in self.voices.iter_mut().enumerate() {
                if idx != voice_idx
                    && existing_v.playing
                    && !existing_v.dying
                    && existing_v.off_by == Some(trig_group)
                {
                    existing_v.dying = true;
                    existing_v.env.force_release_fast(self.engine_sample_rate);
                    existing_v
                        .filter_env
                        .force_release_fast(self.engine_sample_rate);
                }
            }
        }
        if self.state.slices.len() > 1 || prev_glide_note.is_some() {
            for (idx, existing_v) in self.voices.iter_mut().enumerate() {
                if idx != voice_idx
                    && existing_v.playing
                    && !existing_v.dying
                    && (prev_glide_note.is_some() || existing_v.slice_range.is_some())
                {
                    existing_v.dying = true;
                    existing_v.env.force_release_fast(self.engine_sample_rate);
                }
            }
        }

        // Release any stale disk stream left on the voice slot being overwritten.
        if self.voices[voice_idx].stream_idx.is_some() {
            Self::release_voice_stream(
                &mut self.command_tx,
                &mut self.voice_rxs,
                &mut self.voices[voice_idx],
            );
        }

        let mut free_idx = None;
        if is_disk {
            for idx in 0..crate::modules::sampler::constants::MAX_STREAM_VOICES {
                let in_use = self
                    .voices
                    .iter()
                    .any(|v| v.playing && v.stream_idx == Some(idx));
                if !in_use {
                    free_idx = Some(idx);
                    break;
                }
            }
        }

        let staged_clip_env = core::mem::take(
            &mut self.scratch.pending_clip_envs
                [usize::from(channel) % super::clip_engine::NUM_MIDI_CHANNELS],
        );
        let eff_zone_loop_mode = staged_clip_env.loop_mode_override.unwrap_or(zone_loop_mode);
        let eff_reverse_one_shot = staged_clip_env.reverse_one_shot.unwrap_or(
            eff_zone_loop_mode == LoopMode::Reverse
                && self.reverse_play_mode == super::ReversePlayMode::OneShot,
        );
        let eff_start_offset = staged_clip_env.start_offset_norm.or(next_params.2);

        let v = &mut self.voices[voice_idx];
        if let Some(old_zone) = v.zone.take() {
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_zone.data);
        }
        if let Some(old_mm) = v.mip_map.take() {
            Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
        }
        let mut voice_zone = self.zones[zone_idx].clone();
        voice_zone.loop_mode = eff_zone_loop_mode;
        v.zone = Some(voice_zone);
        v.clip_env = staged_clip_env;
        v.mip_map = mip_map;
        v.note = note;
        v.channel = channel;
        v.off_by = zone_off_by;
        v.velocity = velocity;
        v.vel_mod = vel_mod;
        v.vel_mod_active = true;
        v.xfade_weight = xfade_weight;
        v.release_delay = None;
        v.glide_note_offset = prev_glide_note.map_or(0.0, |prev| f32::from(prev) - f32::from(note));
        v.layer_gain = layer_gain;
        v.smooth_layer_b_pitch = self.layer_b_pitch[note as usize];
        v.slice_gain = 1.0;
        v.playing = true;
        v.dying = false;
        v.delay = delay;
        v.start_time = self.current_time;
        v.attack = if v.clip_env.active
            && (v.clip_env.fade_in_frames > 0 || v.clip_env.elapsed_frames > 0)
        {
            Some(0.0)
        } else if let Some(explicit_attack) = next_params.0 {
            Some(explicit_attack)
        } else if (vel_mod.attack_mult - 1.0).abs() > 1e-5 {
            Some(zone_ampeg_attack.unwrap_or(self.attack) * vel_mod.attack_mult)
        } else {
            zone_ampeg_attack
        };
        v.release = next_params.1.or(zone_ampeg_release);
        v.decay = zone_ampeg_decay;
        v.sustain = zone_ampeg_sustain;
        v.env.trigger();
        v.filter_env.set_params(
            self.filter_attack * vel_mod.attack_mult,
            self.filter_decay,
            self.filter_sustain,
            self.filter_release,
            self.engine_sample_rate,
        );
        v.filter_env.trigger();

        v.ping_pong_reverse = false;
        let stretch_mode = match v.clip_env.stretch_override {
            Some(super::clip_engine::ClipStretchOverride::Off) => {
                super::process::SamplerTimeStretchMode::Off
            }
            Some(super::clip_engine::ClipStretchOverride::Beats) => {
                super::process::SamplerTimeStretchMode::Stretch
            }
            Some(
                super::clip_engine::ClipStretchOverride::Complex
                | super::clip_engine::ClipStretchOverride::ComplexPro,
            ) => super::process::SamplerTimeStretchMode::Warp,
            None => super::process::SamplerTimeStretchMode::from_param(self.time_stretch),
        };
        if matches!(
            stretch_mode,
            super::process::SamplerTimeStretchMode::Stretch
                | super::process::SamplerTimeStretchMode::Warp
        ) {
            for g in &mut v.grains {
                g.active = false;
            }
            v.next_grain_samples = 0.0;
        }

        #[cfg(feature = "time-stretch")]
        if stretch_mode == super::process::SamplerTimeStretchMode::Warp
            && self.mip_map_policy != super::MipMapPolicy::ZeroAllocDirect
        {
            #[cfg(any(feature = "std", test))]
            let allow_cold_alloc = !crate::safety::is_in_real_time_context();
            #[cfg(not(any(feature = "std", test)))]
            let allow_cold_alloc = false;
            if v.vocoders.is_empty() && allow_cold_alloc {
                v.ensure_time_stretch_buffers();
            }
            for vocoder in v.vocoders.iter_mut().take(
                (zone_channels as usize).min(crate::modules::sampler::constants::VOCODER_CHANNELS),
            ) {
                vocoder.reset();
            }
        }

        let frame_count = total_frames.min(u32::MAX as usize) as u32;

        let slice_idx = usize::from(note.saturating_sub(36));
        let init_pos_q32 = if note >= 36
            && let Some(&(s, e)) = self.state.slices.get(slice_idx)
            && e > s
        {
            v.slice_range = Some((s, e));
            v.is_melodic_slice = false;
            v.slice_gain = self
                .state
                .slice_gains
                .get(slice_idx)
                .copied()
                .unwrap_or(1.0);
            if zone_loop_mode == LoopMode::Reverse {
                super::process::frames_u32_to_q32(e).saturating_sub(crate::fast_math::Q32_ONE_I64)
            } else {
                super::process::frames_u32_to_q32(s)
            }
        } else if let Some(slice_count) = core::num::NonZeroUsize::new(self.state.slices.len())
            && (note >= 48
                || (slice_count.get() == 1 && (note < 36 || self.state.slices[0].0 == 0)))
        {
            // Live melodic MIDI note above the explicit slice range (e.g. C4=60 from the
            // Live Piano Keyboard HUD): step through syllable slices and pitch chromatically.
            let rr_idx = (self.rr_counter[0] as usize) % slice_count;
            self.rr_counter[0] = self.rr_counter[0].wrapping_add(1);
            let (s, e) = self.state.slices[rr_idx];
            v.slice_range = Some((s, e));
            v.is_melodic_slice = true;
            v.slice_gain = self.state.slice_gains.get(rr_idx).copied().unwrap_or(1.0);
            if zone_loop_mode == LoopMode::Reverse {
                super::process::frames_u32_to_q32(e).saturating_sub(crate::fast_math::Q32_ONE_I64)
            } else {
                super::process::frames_u32_to_q32(s)
            }
        } else if v.clip_env.warp_map.is_active() {
            v.slice_range = None;
            v.is_melodic_slice = false;
            let (init_src, _) = v
                .clip_env
                .warp_map
                .map_frame(v.clip_env.elapsed_frames as f32);
            let clamped_src = init_src.clamp(0.0, frame_count.saturating_sub(1) as f32);
            crate::fast_math::f32_to_i64_q32_32_soft_free(clamped_src)
        } else {
            let is_reverse_one_shot = eff_reverse_one_shot;
            let eff_loop_end = if is_pad_zone {
                if eff_zone_loop_mode == LoopMode::Off || is_reverse_one_shot {
                    zone_end
                } else {
                    zone_loop_end
                }
            } else if is_reverse_one_shot {
                if self.sample_end < 1.0 {
                    self.sample_end.clamp(0.0, 1.0)
                } else {
                    zone_end
                }
            } else if self.loop_end < 1.0 {
                self.loop_end.clamp(0.0, 1.0)
            } else if self.sample_end < 1.0 {
                self.sample_end.clamp(0.0, 1.0)
            } else {
                zone_loop_end
            };
            let eff_offset = if is_pad_zone {
                zone_offset
            } else if self.sample_start > 0.0 {
                self.sample_start.clamp(0.0, 1.0)
            } else {
                zone_offset
            };
            v.slice_range = None;
            v.is_melodic_slice = false;
            if is_reverse_one_shot {
                let eff_start = if zone_offset.is_finite() {
                    zone_offset.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let caller_offset =
                    eff_start_offset.unwrap_or(if is_pad_zone { 0.0 } else { self.sample_start });
                let from_offset = if caller_offset.is_finite() {
                    caller_offset.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let start_ratio = (eff_loop_end - from_offset).clamp(eff_start, eff_loop_end);
                crate::fast_math::f32_to_i64_q32_32_soft_free(start_ratio * (frame_count as f32))
                    .saturating_sub(crate::fast_math::Q32_ONE_I64)
                    .max(0)
            } else if eff_zone_loop_mode == LoopMode::Reverse {
                let raw_loop_start = if is_pad_zone {
                    zone_loop_start
                } else if self.loop_start.is_finite() && self.loop_start > 0.0 {
                    self.loop_start
                } else if self.sample_start.is_finite() && self.sample_start > 0.0 {
                    self.sample_start
                } else {
                    zone_loop_start
                };
                let eff_loop_start = if raw_loop_start.is_finite() {
                    raw_loop_start.clamp(0.0, eff_loop_end)
                } else {
                    0.0
                };
                let start_ratio = if let Some(cc_offset) = eff_start_offset {
                    let from_offset = if cc_offset.is_finite() {
                        cc_offset.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (eff_loop_end - from_offset).clamp(eff_loop_start, eff_loop_end)
                } else {
                    eff_loop_end
                };
                crate::fast_math::f32_to_i64_q32_32_soft_free(start_ratio * (frame_count as f32))
                    .saturating_sub(crate::fast_math::Q32_ONE_I64)
                    .max(0)
            } else {
                let start_pos = if zone_layer == 1 {
                    self.layer_b_start[note as usize].clamp(0.0, 1.0)
                } else {
                    eff_start_offset.unwrap_or(eff_offset)
                };
                let effective_start = (start_pos + vel_mod.sample_start_offset).clamp(0.0, 1.0);
                crate::fast_math::f32_to_i64_q32_32_soft_free(
                    effective_start * (frame_count as f32),
                )
            }
        };
        v.set_pos_q32(init_pos_q32);

        if let Some(idx) = free_idx {
            let start_frame = super::process::q32_to_frame_u32(init_pos_q32);
            let origin_sample = u64::from(start_frame).saturating_mul(u64::from(zone_channels_u32));
            if let Some(Some(rx)) = self.voice_rxs.get_mut(idx) {
                let drained = Self::discard_voice_rx(&mut rx.0);
                if drained > 0 {
                    crate::logging::debug!(
                        "SamplerNode: cleared {drained} stale queued samples before start on slot {idx}"
                    );
                }
            }
            v.stream_idx = Some(idx);
            v.cache_origin_pos = origin_sample;
            v.cache_write_pos = origin_sample;
            if let Some(tx) = self.command_tx.as_mut()
                && let Err(e) =
                    tx.0.push(crate::modules::sampler::StreamCommand::PlayVoice {
                        voice_idx: idx,
                        sample_index: zone_root_note as usize,
                        start_frame,
                    })
            {
                crate::logging::warn!("SamplerNode: command_tx full, dropping PlayVoice: {e:?}");
            }
        }

        for f in &mut v.filters {
            f.reset();
        }
        for f in &mut v.ladder_filters {
            f.reset();
        }
        // In inline/synchronous backend mode (no background thread), pre-fill the rolling cache
        // immediately so same-block NoteOn events do not render a block of startup silence.
        if let Some(idx) = free_idx
            && let Some(backend) = self.backend.as_mut()
        {
            let tick_res = backend.tick();
            if tick_res == crate::modules::sampler::backend::TickResult::Shutdown {
                crate::logging::debug!("SamplerNode: backend reported shutdown on pre-warm");
            }
            if let Some(Some(rx)) = self.voice_rxs.get_mut(idx) {
                Self::drain_voice_queue_slot(rx, &mut self.voices[voice_idx]);
            }
        }
        self.last_triggered_note = Some(note);
    }

    /// Releases voices matching `note` (and `channel` when `Some(ch)`) with sample-accurate delay
    /// and release velocity scaling. Exact channel matching preserves overlapping round-robin/MPE
    /// ratchet notes on other channels at the same pitch.
    pub(crate) fn release_voice_on_channel_at(
        &mut self,
        channel: Option<u8>,
        note: u8,
        release_velocity: f32,
        delay: usize,
    ) {
        self.sync_velocity_matrix();
        let vel_u8 = (release_velocity.clamp(0.0, 1.0) * 127.0) as u8;
        let rel_mult = self.velocity_matrix.evaluate_release(vel_u8);
        for v in &mut self.voices {
            let channel_matches = channel.is_none_or(|ch| v.channel == ch);
            if v.playing && v.note == note && channel_matches {
                if (rel_mult - 1.0).abs() > 1e-5 {
                    let base_rel = v.release.unwrap_or(self.release);
                    v.release = Some((base_rel * rel_mult).clamp(0.001, 20.0));
                }
                if delay == 0 {
                    v.release_delay = None;
                    v.env.release();
                    v.filter_env.release();
                } else {
                    v.release_delay = Some(delay);
                }
            }
        }
    }

    /// Releases voices assigned to a specific note across all MIDI channels.
    pub(crate) fn release_voice_at(&mut self, note: u8, release_velocity: f32, delay: usize) {
        self.release_voice_on_channel_at(None, note, release_velocity, delay);
    }

    /// Releases voices assigned to a specific note immediately.
    pub(crate) fn release_voice(&mut self, note: u8) {
        self.release_voice_at(note, 0.5, 0);
    }

    fn try_retarget_legato_voice(
        &mut self,
        channel: u8,
        note: u8,
        velocity: f32,
        vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod,
        xfade_weight: f32,
        layer_gain: f32,
    ) -> bool {
        if self.voices.is_empty() {
            return false;
        }
        let voice_cap = self.max_voices.clamp(1, self.voices.len());
        let Some(legato_idx) = self.voices[..voice_cap].iter().position(|v| {
            v.playing
                && !v.dying
                && v.release_delay.is_none()
                && !matches!(v.env.state, EnvelopeState::Idle | EnvelopeState::Release)
                && v.zone.is_some()
        }) else {
            return false;
        };
        let layer_pitch = self.layer_b_pitch[note as usize];
        let v = &mut self.voices[legato_idx];
        v.note = note;
        v.channel = channel;
        v.velocity = velocity;
        v.vel_mod = vel_mod;
        v.vel_mod_active = true;
        v.xfade_weight = xfade_weight;
        v.layer_gain = layer_gain;
        v.smooth_layer_b_pitch = layer_pitch;
        self.last_triggered_voice_idx = Some(legato_idx);
        true
    }

    pub(crate) fn sync_initial_smoothers_before_midi(&mut self) {
        const CENTS_PER_SEMITONE: f32 = 100.0;
        if !self.scratch.params_snapped && !self.scratch.smoother_initialized {
            self.pitch_smoother
                .set_immediate(self.pitch_offset + self.pitch_cents / CENTS_PER_SEMITONE);
            self.cutoff_smoother.set_immediate(
                self.midi_cutoff_override
                    .unwrap_or_else(|| super::process::normalized_cutoff(self.cutoff)),
            );
            self.res_smoother
                .set_immediate(self.midi_res_override.unwrap_or(self.resonance));
            self.last_cutoff_param = self.cutoff;
            self.last_res_param = self.resonance;
            self.scratch.params_snapped = true;
        }
    }

    fn reset_voice_slot_in_place(
        voice: &mut super::SamplerVoice,
        garbage_tx: &mut Option<
            crate::modules::sampler::types::SyncProducer<
                crate::modules::sampler::types::SampleData,
            >,
        >,
        garbage_rx: &mut Option<
            crate::modules::sampler::types::SyncConsumer<
                crate::modules::sampler::types::SampleData,
            >,
        >,
        retired_mip_maps: &mut alloc::vec::Vec<
            alloc::sync::Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>,
        >,
    ) {
        const DEFAULT_LAYER_GAIN: f32 = 1.0;
        const DEFAULT_SLICE_GAIN: f32 = 1.0;
        const DEFAULT_XFADE_WEIGHT: f32 = 1.0;

        if let Some(zone) = voice.zone.take() {
            Self::retire_sample_data(garbage_tx, garbage_rx, zone.data);
        }
        if let Some(old_mm) = voice.mip_map.take() {
            Self::retire_mip_map_into(retired_mip_maps, old_mm);
        }
        voice.stream_idx = None;
        voice.cache_write_pos = 0;
        voice.cache_origin_pos = 0;
        if !voice.rolling_cache.is_empty() {
            voice.rolling_cache.fill(0.0);
        }
        voice.set_pos_q32(0);
        voice.playing = false;
        voice.dying = false;
        voice.note = 0;
        voice.channel = 0;
        voice.off_by = None;
        voice.velocity = 0.0;
        voice.env = crate::dsp::LiteEnvelope::default();
        voice.attack = None;
        voice.release = None;
        voice.decay = None;
        voice.sustain = None;
        for filter in &mut voice.filters {
            filter.reset();
        }
        for ladder in &mut voice.ladder_filters {
            ladder.reset();
        }
        voice.start_time = 0;
        voice.slice_range = None;
        voice.is_melodic_slice = false;
        voice.ping_pong_reverse = false;
        voice.grains =
            core::array::from_fn(|_| crate::modules::sampler::types::WarpGrain::default());
        voice.next_grain_samples = 0.0;
        #[cfg(feature = "time-stretch")]
        {
            for vocoder in &mut voice.vocoders {
                vocoder.reset();
            }
            if !voice.vocoder_in_buf.is_empty() {
                voice.vocoder_in_buf.fill(0.0);
            }
            if !voice.vocoder_out_buf.is_empty() {
                voice.vocoder_out_buf.fill(0.0);
            }
        }
        if !voice.block_buf.is_empty() {
            voice.block_buf.fill(0.0);
        }
        voice.block_start = 0;
        voice.block_valid = false;
        if !voice.byte_buf.is_empty() {
            voice.byte_buf.fill(0);
        }
        voice.layer_gain = DEFAULT_LAYER_GAIN;
        voice.smooth_layer_b_pitch = 0.0;
        voice.delay = 0;
        voice.slice_gain = DEFAULT_SLICE_GAIN;
        voice.filter_env = crate::dsp::envelope_dahdsr::DahdsrEnvelope::default();
        voice.vel_mod = crate::dsp::velocity_matrix::EvaluatedVelocityMod::default();
        voice.vel_mod_active = false;
        voice.xfade_weight = DEFAULT_XFADE_WEIGHT;
        voice.release_delay = None;
        voice.glide_note_offset = 0.0;
    }

    pub(crate) fn reset_voices_and_articulation_state(&mut self) {
        const CENTS_PER_SEMITONE: f32 = 100.0;

        let any_voice_triggered = self.last_triggered_voice_idx.is_some()
            || self.last_triggered_note.is_some()
            || self.rr_counter != [0; super::NUM_RR_GROUPS]
            || self.last_rr_idx != [u8::MAX; super::NUM_RR_GROUPS]
            || self.voices.iter().any(|v| v.playing || v.zone.is_some());
        for voice in &mut self.voices {
            Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, voice);
            Self::reset_voice_slot_in_place(
                voice,
                &mut self.garbage_tx,
                &mut self.garbage_rx,
                &mut self.scratch.retired_mip_maps,
            );
        }
        for voice_opt in &mut *self.stolen_fadeout_voices {
            if let Some(voice) = voice_opt.as_mut() {
                Self::reset_voice_slot_in_place(
                    voice,
                    &mut self.garbage_tx,
                    &mut self.garbage_rx,
                    &mut self.scratch.retired_mip_maps,
                );
            }
        }
        let had_playback_or_external_midi = self.current_time > 0
            || self.scratch.smoother_initialized
            || self.scratch.external_midi_triggered
            || (self.scratch.node_activated && any_voice_triggered);
        self.current_time = 0;
        self.recording_active = false;
        self.record_in.clear();
        self.stream_stalled = false;
        self.status_updates.clear();
        if had_playback_or_external_midi {
            self.rr_counter = [0; super::NUM_RR_GROUPS];
            self.last_rr_idx = [u8::MAX; super::NUM_RR_GROUPS];
            self.voice_rng_state = super::INITIAL_VOICE_RNG_STATE;
        }
        self.pitch_smoother
            .set_immediate(self.pitch_offset + self.pitch_cents / CENTS_PER_SEMITONE);
        self.cutoff_smoother
            .set_immediate(super::process::normalized_cutoff(self.cutoff));
        self.res_smoother.set_immediate(self.resonance);
        self.scratch.env_vals.fill(0.0);
        self.scratch.vocoder_in.fill(0.0);
        self.scratch.vocoder_out.fill(0.0);
        self.scratch.p_offs.fill(0.0);
        self.scratch.c_vals.fill(0.0);
        self.scratch.r_vals.fill(0.0);
        self.scratch.ks.fill(0.0);
        self.scratch.gs.fill(0.0);
        self.scratch.a1s.fill(0.0);
        self.scratch.a2s.fill(0.0);
        self.scratch.a3s.fill(0.0);
        self.scratch.ladder_factors.fill(0.0);
        self.scratch.midi_sort_scratch.clear();
        self.scratch.volume_smoother.set_immediate(self.volume);
        self.scratch.pan_smoother.set_immediate(self.pan);
        self.scratch.smoother_initialized = false;
        self.scratch.params_snapped = false;
        self.scratch.external_midi_triggered = false;
        self.last_triggered_voice_idx = None;
        self.next_attack = None;
        self.next_release = None;
        self.next_offset = None;
        self.midi_res_override = None;
        self.last_res_param = self.resonance;
        self.midi_cutoff_override = None;
        self.last_cutoff_param = self.cutoff;
        self.portamento_switch = None;
        self.portamento_time = 0.0;
        self.last_triggered_note = None;
    }
}
