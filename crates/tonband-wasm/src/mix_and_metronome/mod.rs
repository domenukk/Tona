//! Zero-allocation per-node live parameter routing, solo/mute gain resolution, macro modulation,
//! metronome control, and calibration test tone synthesis for [`WasmAudioRuntime`].

mod audition_and_downmix;

use std::borrow::Cow;

use audio_engine::{commands::AudioCommand, db_to_linear_gain, graph::NodeId};
pub use audition_and_downmix::downmix_multichannel_to_stereo;
use tona_studio_protocol::params::{
    BOUND_HZ_PER_KHZ, BOUND_MAX_LIMITER_CEILING_DB, BOUND_MAX_STEREO_WIDTH, BOUND_MIN_CUTOFF_HZ,
    BOUND_MIN_LIMITER_CEILING_DB, PARAM_RATIO, SendBusSlot, is_master_node_name,
};

use crate::{
    WasmAudioRuntime,
    constants::{
        BOOL_PARAM_THRESHOLD, FX_INFIX, MAX_CALIBRATION_FREQ_HZ, MAX_CALIBRATION_LEVEL_DB,
        MAX_LINEAR_FADER_GAIN, MAX_METRONOME_VOLUME_DB, MIN_CALIBRATION_FREQ_HZ, MUTE_FLOOR_DB,
        NODE_GLOBAL, NODE_LOUDNESS_METER, NODE_MACRO, NODE_METRONOME, PARAM_ATTACK, PARAM_BYPASS,
        PARAM_CEILING, PARAM_CEILING_DB, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE, PARAM_GAIN,
        PARAM_GAIN_DB, PARAM_HPF_CUTOFF, PARAM_INVERT_PHASE, PARAM_LIMITER_CEILING,
        PARAM_METRONOME_ENABLED, PARAM_METRONOME_VOLUME_DB, PARAM_MUTED, PARAM_PAN, PARAM_PITCH,
        PARAM_RELEASE, PARAM_RESET_LOUDNESS_METER, PARAM_RESONANCE, PARAM_SOLO, PARAM_SOLOED,
        PARAM_STEREO_WIDTH, PARAM_SUSTAIN, PARAM_VOLUME_DB, PARAM_WIDTH, SRC_SUFFIX, TRACK_PREFIX,
    },
    telemetry_ext::DynamicsNodeKind,
};

const MAX_SEND_BIT_COUNT: u32 = u64::BITS;

impl WasmAudioRuntime {
    pub(crate) fn set_metronome_internal(&mut self, enabled: bool, volume_db: f32) {
        self.runtime.set_metronome_enabled(enabled);
        if volume_db.is_finite() {
            self.runtime
                .set_metronome_volume_db(volume_db.clamp(MUTE_FLOOR_DB, MAX_METRONOME_VOLUME_DB));
        }
    }

    pub(crate) fn set_calibration_test_tone_internal(
        &mut self,
        enabled: bool,
        frequency_hz: f32,
        level_db: f32,
    ) {
        self.calibration_tone_enabled = enabled;
        if frequency_hz.is_finite() {
            self.calibration_tone_freq_hz =
                frequency_hz.clamp(MIN_CALIBRATION_FREQ_HZ, MAX_CALIBRATION_FREQ_HZ);
        }
        if level_db.is_finite() {
            self.calibration_tone_gain = if level_db <= MUTE_FLOOR_DB {
                0.0
            } else {
                db_to_linear_gain(level_db.clamp(MUTE_FLOOR_DB, MAX_CALIBRATION_LEVEL_DB))
            };
        }
        if !enabled {
            self.calibration_tone_phase = 0.0;
        }
    }

    pub(crate) fn mix_calibration_test_tone(&mut self, left: &mut [f32], right: &mut [f32]) {
        if !self.calibration_tone_enabled || self.calibration_tone_gain <= 0.0 {
            return;
        }
        let frames = left.len().min(right.len());
        let phase_inc =
            f64::from(self.calibration_tone_freq_hz) / f64::from(self.sample_rate.max(1.0));
        let gain = self.calibration_tone_gain;
        for i in 0..frames {
            let s = ((self.calibration_tone_phase * core::f64::consts::TAU).sin() as f32) * gain;
            left[i] = (left[i] + s).clamp(-1.0, 1.0);
            right[i] = (right[i] + s).clamp(-1.0, 1.0);
            self.calibration_tone_phase = (self.calibration_tone_phase + phase_inc).fract();
        }
    }

    pub(crate) fn set_track_solo_internal(&mut self, track_name: &str, solo: bool) -> bool {
        let trimmed = track_name.trim();
        let stripped = trimmed.strip_prefix(TRACK_PREFIX).unwrap_or(trimmed);
        if stripped.is_empty() || is_master_node_name(stripped) {
            return false;
        }
        let mut matched = false;
        for slot in &mut self.lookup.tracks {
            if slot.name.eq_ignore_ascii_case(stripped) {
                slot.is_soloed = solo;
                matched = true;
            }
        }
        if !matched {
            return false;
        }
        self.sync_solo_gains_to_graph()
    }

    pub(crate) fn clear_solo_states_internal(&mut self) {
        let mut had_any = false;
        for slot in &mut self.lookup.tracks {
            if slot.is_soloed {
                slot.is_soloed = false;
                had_any = true;
            }
        }
        if had_any {
            let _synced = self.sync_solo_gains_to_graph();
        }
    }

    #[inline]
    fn is_directly_or_folder_soloed(&self, track_idx: usize) -> bool {
        let slot = &self.lookup.tracks[track_idx];
        slot.is_soloed
            || slot
                .transitive_ancestor_indices
                .iter()
                .any(|&anc_idx| self.lookup.tracks[anc_idx].is_soloed)
    }

    #[inline]
    fn is_track_audible(&self, track_idx: usize, any_soloed: bool) -> bool {
        let slot = &self.lookup.tracks[track_idx];
        if slot.is_muted
            || slot
                .transitive_ancestor_indices
                .iter()
                .any(|&anc_idx| self.lookup.tracks[anc_idx].is_muted)
        {
            return false;
        }
        if !any_soloed {
            return true;
        }
        slot.is_soloed
            || slot.is_solo_safe
            || slot
                .transitive_ancestor_indices
                .iter()
                .any(|&anc_idx| self.lookup.tracks[anc_idx].is_soloed)
            || slot
                .transitive_descendant_indices
                .iter()
                .any(|&desc_idx| self.lookup.tracks[desc_idx].is_soloed)
            || slot
                .transitive_upstream_feeder_indices
                .iter()
                .any(|&up_idx| self.is_directly_or_folder_soloed(up_idx))
            || slot
                .transitive_downstream_target_indices
                .iter()
                .any(|&down_idx| self.is_directly_or_folder_soloed(down_idx))
    }

    fn apply_track_slot_gains(&mut self, track_idx: usize, should_be_audible: bool) {
        if let Some(strip_id) = self.lookup.tracks[track_idx].strip_or_fader_id {
            let strip_gain = if should_be_audible {
                self.lookup.tracks[track_idx].strip_unmuted_gain
            } else {
                0.0
            };
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetGain(strip_id, strip_gain));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    strip_id,
                    Cow::Borrowed(PARAM_GAIN),
                    strip_gain,
                ));
            self.sync_track_send_gains(track_idx, should_be_audible);
            return;
        }

        let root_id = self.lookup.tracks[track_idx].root_id;
        let is_generator = self.lookup.tracks[track_idx].is_generator;
        let root_gain = if should_be_audible {
            self.lookup.tracks[track_idx].unmuted_gain
        } else {
            0.0
        };
        if is_generator {
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetNodeBypass(root_id, !should_be_audible));
        }
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::SetGain(root_id, root_gain));
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::UpdateParam(
                root_id,
                Cow::Borrowed(PARAM_GAIN),
                root_gain,
            ));
        self.sync_track_send_gains(track_idx, should_be_audible);
    }

    pub(crate) fn sync_solo_gains_to_graph(&mut self) -> bool {
        if self.runtime.current_graph.is_none() || self.lookup.tracks.is_empty() {
            return false;
        }
        let any_soloed = self.lookup.tracks.iter().any(|t| t.is_soloed);
        let track_count = self.lookup.tracks.len();
        for track_idx in 0..track_count {
            let audible = self.is_track_audible(track_idx, any_soloed);
            self.apply_track_slot_gains(track_idx, audible);
        }
        true
    }

    /// Resolves `macro_name` to its precomputed slot index with zero heap allocations.
    #[inline]
    #[must_use]
    pub(crate) fn find_macro_slot_index(&self, macro_name: &str) -> Option<usize> {
        let trimmed = macro_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.lookup
            .macros
            .iter()
            .position(|m| m.name == trimmed)
            .or_else(|| {
                self.lookup
                    .macros
                    .iter()
                    .position(|m| m.name.eq_ignore_ascii_case(trimmed))
            })
    }

    /// Evaluates and dispatches all target bindings for `macro_idx` at `value` (`0.0..=1.0`)
    /// with strictly zero heap allocations.
    pub(crate) fn apply_macro_slot_value(&mut self, macro_idx: usize, value: f32) {
        if !value.is_finite() {
            return;
        }
        let clamped = value.clamp(0.0, 1.0);
        self.lookup.macros[macro_idx].current_value = clamped;
        let t = f64::from(clamped);
        let target_count = self.lookup.macros[macro_idx].targets.len();
        for t_idx in 0..target_count {
            let target_node_id = self.lookup.macros[macro_idx].targets[t_idx].node_id;
            let static_p = self.lookup.macros[macro_idx].targets[t_idx].param_name;
            let raw_interp = self.lookup.macros[macro_idx].targets[t_idx]
                .binding
                .eval_at(t);
            if !raw_interp.is_finite() {
                continue;
            }
            let resolved_val = if self.lookup.macros[macro_idx].targets[t_idx].convert_db_to_linear
            {
                db_to_linear_gain(raw_interp as f32)
            } else {
                raw_interp as f32
            };
            if !resolved_val.is_finite() {
                continue;
            }
            if !self.punch_in_active {
                self.lookup
                    .update_punch_in_baseline(target_node_id, static_p, resolved_val);
            }
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    target_node_id,
                    Cow::Borrowed(static_p),
                    resolved_val,
                ));
        }
    }

    /// Sets `macro_name` to normalized `value` (`0.0..=1.0`) with zero heap allocations.
    pub(crate) fn set_macro_value_internal(&mut self, macro_name: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(macro_idx) = self.find_macro_slot_index(macro_name) else {
            return false;
        };
        self.apply_macro_slot_value(macro_idx, value);
        true
    }

    fn try_apply_macro_parameter(&mut self, node_name: &str, param_name: &str, value: f32) -> bool {
        let Some(macro_idx) = self.lookup.macros.iter().position(|m| {
            m.name == node_name
                || (matches!(node_name, NODE_MACRO | NODE_GLOBAL) && m.name == param_name)
        }) else {
            return false;
        };
        self.apply_macro_slot_value(macro_idx, value);
        true
    }

    fn supersede_matching_automations(&mut self, node_idx: usize, static_param: &'static str) {
        if !self.runtime.is_running || self.runtime.automations.is_empty() {
            return;
        }
        let cur_beat = self.runtime.current_beat;
        let node_name = self.lookup.nodes[node_idx].name.as_str();
        for auto in &mut self.runtime.automations {
            if auto.target_id.eq_ignore_ascii_case(node_name)
                && auto.parameter.eq_ignore_ascii_case(static_param)
                && auto.drives_at(cur_beat)
            {
                auto.superseded_at_beat = auto.superseded_at_beat.min(cur_beat);
            }
        }
    }

    fn apply_track_volume_db(&mut self, node_idx: usize, stripped: &str, value: f32) {
        let linear = if value <= MUTE_FLOOR_DB {
            0.0
        } else {
            db_to_linear_gain(value).clamp(0.0, MAX_LINEAR_FADER_GAIN)
        };
        let any_soloed = self.lookup.tracks.iter().any(|t| t.is_soloed);
        if let Some(track_idx) = self
            .lookup
            .tracks
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(stripped))
        {
            let target_id: NodeId;
            let unmuted_gain: f32;
            if let Some(strip_id) = self.lookup.tracks[track_idx].strip_or_fader_id {
                self.lookup.tracks[track_idx].strip_unmuted_gain = linear;
                target_id = strip_id;
                unmuted_gain = linear;
            } else {
                let scaled = linear * self.lookup.tracks[track_idx].base_gain;
                self.lookup.tracks[track_idx].unmuted_gain = scaled;
                target_id = self.lookup.tracks[track_idx].root_id;
                unmuted_gain = scaled;
            }
            let audible = self.is_track_audible(track_idx, any_soloed);
            let effective = if audible { unmuted_gain } else { 0.0 };
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetGain(target_id, effective));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    target_id,
                    Cow::Borrowed(PARAM_VOLUME_DB),
                    value,
                ));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    target_id,
                    Cow::Borrowed(PARAM_GAIN),
                    effective,
                ));
            self.sync_track_send_gains(track_idx, audible);
            return;
        }

        let node_id = self.lookup.nodes[node_idx].node_id;
        let scaled = linear * self.lookup.nodes[node_idx].base_gain;
        self.lookup.nodes[node_idx].unmuted_gain = scaled;
        let effective = if self.lookup.nodes[node_idx].is_muted {
            0.0
        } else {
            scaled
        };
        let mut matched_send_track: Option<usize> = None;
        for (t_idx, track) in self.lookup.tracks.iter_mut().enumerate() {
            for send in &mut track.send_nodes {
                if send.post_send_id == node_id {
                    send.base_gain = effective;
                    matched_send_track = Some(t_idx);
                }
            }
        }
        if let Some(t_idx) = matched_send_track {
            let audible = self.is_track_audible(t_idx, any_soloed);
            self.sync_track_send_gains(t_idx, audible);
            return;
        }
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::SetGain(node_id, effective));
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::UpdateParam(
                node_id,
                Cow::Borrowed(PARAM_VOLUME_DB),
                value,
            ));
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::UpdateParam(
                node_id,
                Cow::Borrowed(PARAM_GAIN),
                effective,
            ));
    }

    fn sync_track_send_gains(&mut self, track_idx: usize, audible: bool) {
        let Some(track_name) = self.lookup.tracks.get(track_idx).map(|t| t.name.as_str()) else {
            return;
        };
        let pre_mask = self
            .telemetry_ext
            .track_meters
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(track_name))
            .map_or(0_u64, |m| m.pre_fader_send_mask);
        let send_count = self.lookup.tracks[track_idx].send_nodes.len();
        for s_idx in 0..send_count {
            let send = self.lookup.tracks[track_idx].send_nodes[s_idx];
            let is_pre =
                send.send_bit < MAX_SEND_BIT_COUNT && ((pre_mask >> send.send_bit) & 1) != 0;
            let (post_gain, pre_gain) = if !audible {
                (0.0, 0.0)
            } else if is_pre && send.pre_send_id.is_some() {
                (0.0, send.base_gain)
            } else {
                (send.base_gain, 0.0)
            };
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetGain(send.post_send_id, post_gain));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    send.post_send_id,
                    Cow::Borrowed(PARAM_GAIN),
                    post_gain,
                ));
            if let Some(pre_id) = send.pre_send_id {
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::SetGain(pre_id, pre_gain));
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::UpdateParam(
                        pre_id,
                        Cow::Borrowed(PARAM_GAIN),
                        pre_gain,
                    ));
            }
        }
    }

    fn try_apply_master_limiter_ceiling(&mut self, value: f32) -> bool {
        let clamped = value.clamp(BOUND_MIN_LIMITER_CEILING_DB, BOUND_MAX_LIMITER_CEILING_DB);
        let mut applied = false;
        if let Some(master_id) = self.lookup.master_node_id {
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    master_id,
                    Cow::Borrowed(PARAM_LIMITER_CEILING),
                    clamped,
                ));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    master_id,
                    Cow::Borrowed(PARAM_CEILING),
                    clamped,
                ));
            applied = true;
        }
        let comp_count = self.telemetry_ext.compressor_slots.len();
        for idx in 0..comp_count {
            let slot = &self.telemetry_ext.compressor_slots[idx];
            if slot.kind == DynamicsNodeKind::Limiter && is_master_node_name(&slot.track_id) {
                let lim_id = slot.node_id;
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::UpdateParam(
                        lim_id,
                        Cow::Borrowed(PARAM_CEILING),
                        clamped,
                    ));
                applied = true;
            }
        }
        applied
    }

    fn try_apply_mixer_ext_param(
        &mut self,
        node_name: &str,
        param_name: &str,
        value: f32,
    ) -> Option<bool> {
        let is_master = is_master_node_name(node_name);

        if is_master
            && (param_name.eq_ignore_ascii_case(PARAM_LIMITER_CEILING)
                || param_name.eq_ignore_ascii_case(PARAM_CEILING_DB)
                || param_name.eq_ignore_ascii_case(PARAM_CEILING))
        {
            return Some(self.try_apply_master_limiter_ceiling(value));
        }

        if param_name.eq_ignore_ascii_case(PARAM_INVERT_PHASE) {
            let inverted = value >= BOOL_PARAM_THRESHOLD;
            if is_master {
                self.telemetry_ext.master_phase_inverted = inverted;
                return Some(true);
            }
            let stripped = node_name.strip_prefix(TRACK_PREFIX).unwrap_or(node_name);
            let mut matched = false;
            if let Some(slot) = self
                .telemetry_ext
                .track_meters
                .iter_mut()
                .find(|m| m.name.eq_ignore_ascii_case(stripped))
            {
                slot.phase_inverted = inverted;
                matched = true;
            }
            if let Some(phase_id) = self
                .lookup
                .tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(stripped))
                .and_then(|t| t.phase_node_id)
            {
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::UpdateParam(
                        phase_id,
                        Cow::Borrowed(PARAM_INVERT_PHASE),
                        if inverted { 1.0 } else { 0.0 },
                    ));
                matched = true;
            }
            return Some(matched);
        }

        if param_name.eq_ignore_ascii_case(PARAM_STEREO_WIDTH)
            || (param_name.eq_ignore_ascii_case(PARAM_WIDTH) && !node_name.contains(FX_INFIX))
        {
            let clamped = value.clamp(0.0, BOUND_MAX_STEREO_WIDTH);
            if is_master {
                if let Some(master_id) = self.lookup.master_node_id {
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            master_id,
                            Cow::Borrowed(PARAM_STEREO_WIDTH),
                            clamped,
                        ));
                    return Some(true);
                }
                return Some(false);
            }
            let stripped = node_name.strip_prefix(TRACK_PREFIX).unwrap_or(node_name);
            if let Some(width_id) = self
                .telemetry_ext
                .track_meters
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(stripped))
                .and_then(|m| m.stereo_width_node_id)
            {
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::UpdateParam(
                        width_id,
                        Cow::Borrowed(PARAM_WIDTH),
                        clamped,
                    ));
                return Some(true);
            }
            if param_name.eq_ignore_ascii_case(PARAM_STEREO_WIDTH) {
                return Some(false);
            }
        }

        if let Some(send_slot) = SendBusSlot::from_level_db_param(param_name) {
            let send_bit = send_slot.bit_index();
            let stripped = node_name.strip_prefix(TRACK_PREFIX).unwrap_or(node_name);
            if let Some(track_idx) = self
                .lookup
                .tracks
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(stripped))
            {
                let linear = if value <= MUTE_FLOOR_DB {
                    0.0
                } else {
                    db_to_linear_gain(value).clamp(0.0, MAX_LINEAR_FADER_GAIN)
                };
                let mut updated = false;
                for send in &mut self.lookup.tracks[track_idx].send_nodes {
                    if send.send_bit == send_bit {
                        send.base_gain = linear;
                        updated = true;
                    }
                }
                if updated {
                    let any_soloed = self.lookup.tracks.iter().any(|t| t.is_soloed);
                    let audible = self.is_track_audible(track_idx, any_soloed);
                    self.sync_track_send_gains(track_idx, audible);
                }
                return Some(updated);
            }
            return Some(false);
        }

        if let Some(send_slot) = SendBusSlot::from_pre_fader_param(param_name) {
            let send_bit = send_slot.bit_index();
            let enabled = value >= BOOL_PARAM_THRESHOLD;
            let stripped = node_name.strip_prefix(TRACK_PREFIX).unwrap_or(node_name);
            if let Some(slot) = self
                .telemetry_ext
                .track_meters
                .iter_mut()
                .find(|m| m.name.eq_ignore_ascii_case(stripped))
            {
                if enabled {
                    slot.pre_fader_send_mask |= 1_u64 << send_bit;
                } else {
                    slot.pre_fader_send_mask &= !(1_u64 << send_bit);
                }
                if let Some(track_idx) = self
                    .lookup
                    .tracks
                    .iter()
                    .position(|t| t.name.eq_ignore_ascii_case(stripped))
                {
                    let any_soloed = self.lookup.tracks.iter().any(|t| t.is_soloed);
                    let audible = self.is_track_audible(track_idx, any_soloed);
                    self.sync_track_send_gains(track_idx, audible);
                }
                return Some(true);
            }
            return Some(false);
        }

        None
    }

    pub(crate) fn set_node_parameter_internal(
        &mut self,
        node_name: &str,
        param_name: &str,
        value: f32,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        if (is_master_node_name(node_name) || node_name.eq_ignore_ascii_case(NODE_LOUDNESS_METER))
            && param_name.eq_ignore_ascii_case(PARAM_RESET_LOUDNESS_METER)
        {
            if value >= BOOL_PARAM_THRESHOLD {
                self.reset_loudness_meter();
            }
            return true;
        }
        if (is_master_node_name(node_name) || node_name.eq_ignore_ascii_case(NODE_METRONOME))
            && (param_name.eq_ignore_ascii_case(PARAM_METRONOME_ENABLED)
                || param_name.eq_ignore_ascii_case(PARAM_METRONOME_VOLUME_DB))
        {
            if param_name.eq_ignore_ascii_case(PARAM_METRONOME_ENABLED) {
                self.runtime
                    .set_metronome_enabled(value >= BOOL_PARAM_THRESHOLD);
            } else {
                self.runtime
                    .set_metronome_volume_db(value.clamp(MUTE_FLOOR_DB, MAX_METRONOME_VOLUME_DB));
            }
            return true;
        }
        if self.try_apply_macro_parameter(node_name, param_name, value) {
            return true;
        }
        if param_name.eq_ignore_ascii_case(PARAM_SOLO)
            || param_name.eq_ignore_ascii_case(PARAM_SOLOED)
        {
            return self.set_track_solo_internal(node_name, value >= BOOL_PARAM_THRESHOLD);
        }
        if let Some(handled) = self.try_apply_mixer_ext_param(node_name, param_name, value) {
            return handled;
        }

        let Some(node_idx) = self.resolve_node_slot_index(node_name) else {
            return false;
        };
        let resolved_name = self.resolve_return_alias_name(node_name);
        let stripped = resolved_name
            .strip_prefix(TRACK_PREFIX)
            .unwrap_or(resolved_name);

        if param_name.eq_ignore_ascii_case(PARAM_BYPASS) {
            let node_id = self.lookup.nodes[node_idx].node_id;
            let bypassed = value >= BOOL_PARAM_THRESHOLD;
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetNodeBypass(node_id, bypassed));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    node_id,
                    Cow::Borrowed(PARAM_BYPASS),
                    if bypassed { 1.0 } else { 0.0 },
                ));
            return true;
        }

        if param_name.eq_ignore_ascii_case(PARAM_GAIN_DB)
            || param_name.eq_ignore_ascii_case(PARAM_VOLUME_DB)
        {
            self.apply_track_volume_db(node_idx, stripped, value);
            return true;
        }
        if param_name.eq_ignore_ascii_case(PARAM_MUTED) {
            let muted = value >= BOOL_PARAM_THRESHOLD;
            if let Some(track_idx) = self
                .lookup
                .tracks
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(stripped))
            {
                self.lookup.tracks[track_idx].is_muted = muted;
                return self.sync_solo_gains_to_graph();
            }
            let node_id = self.lookup.nodes[node_idx].node_id;
            self.lookup.nodes[node_idx].is_muted = muted;
            let effective = if muted {
                0.0
            } else {
                self.lookup.nodes[node_idx].unmuted_gain
            };
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::SetGain(node_id, effective));
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    node_id,
                    Cow::Borrowed(PARAM_GAIN),
                    effective,
                ));
            return true;
        }
        if param_name.eq_ignore_ascii_case(PARAM_PAN) {
            let target_id = self
                .lookup
                .tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(stripped))
                .and_then(|t| t.strip_or_fader_id)
                .unwrap_or(self.lookup.nodes[node_idx].node_id);
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    target_id,
                    Cow::Borrowed(PARAM_PAN),
                    value,
                ));
            return true;
        }

        let is_explicit_fx_slot = node_name.contains(FX_INFIX);
        let raw_leaf_param = param_name
            .trim()
            .rsplit_once('.')
            .map_or_else(|| param_name.trim(), |(_, leaf)| leaf.trim());
        let mut effective_idx = node_idx;
        if !is_explicit_fx_slot
            && !self.lookup.nodes[effective_idx].is_generator
            && let Some(gen_idx) = self.lookup.nodes[effective_idx].generator_fallback_idx
        {
            if stripped.ends_with(SRC_SUFFIX) {
                effective_idx = gen_idx;
            } else if let Some(gen_static_p) =
                self.lookup.nodes[gen_idx].resolve_static_param(raw_leaf_param)
            {
                let cur_owns = self.lookup.nodes[effective_idx]
                    .resolve_static_param(raw_leaf_param)
                    .is_some_and(|cp| self.lookup.nodes[effective_idx].supports_static_param(cp));
                let gen_owns =
                    self.lookup.nodes[gen_idx].supports_param_or_companion_filter(gen_static_p);
                if gen_owns && (!cur_owns || is_generator_priority_param(gen_static_p)) {
                    effective_idx = gen_idx;
                }
            }
        }

        let Some(static_param) =
            self.lookup.nodes[effective_idx].resolve_static_param(raw_leaf_param)
        else {
            return false;
        };
        let (target_param, resolved_value) = if self.lookup.nodes[effective_idx].is_drum_machine {
            let voice = self.lookup.nodes[effective_idx]
                .drum_voice_type
                .as_deref()
                .unwrap_or(self.lookup.nodes[effective_idx].name.as_str());
            let pad_idx = self.lookup.nodes[effective_idx].drum_pad_index;
            resolve_live_drum_machine_param(static_param, value, voice, pad_idx)
        } else {
            (
                static_param,
                normalize_live_cutoff_domain_value(static_param, value),
            )
        };
        let node_id = self.lookup.nodes[effective_idx].node_id;
        self.supersede_matching_automations(effective_idx, target_param);
        if !self.punch_in_active {
            self.lookup
                .update_punch_in_baseline(node_id, target_param, resolved_value);
        }
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::UpdateParam(
                node_id,
                Cow::Borrowed(target_param),
                resolved_value,
            ));
        if !is_explicit_fx_slot
            && matches!(
                static_param,
                PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE | PARAM_HPF_CUTOFF
            )
            && let Some(comp_filter_id) = self.lookup.nodes[effective_idx].companion_filter_node_id
        {
            if !self.punch_in_active {
                self.lookup
                    .update_punch_in_baseline(comp_filter_id, static_param, resolved_value);
            }
            self.runtime
                .context
                .state
                .handle_command(AudioCommand::UpdateParam(
                    comp_filter_id,
                    Cow::Borrowed(static_param),
                    resolved_value,
                ));
        }
        true
    }
}
const PARAM_LPF_CUTOFF: &str = "lpf_cutoff";
const PARAM_DETUNE: &str = "detune";
const PARAM_OSC_DETUNE: &str = "osc_detune";
const PARAM_UNISON: &str = "unison";
const PARAM_SUB: &str = "sub";
const PARAM_MORPH: &str = "morph";
const PARAM_WAVETABLE_POS: &str = "wavetable_pos";
const PARAM_INDEX: &str = "index";
const PARAM_OP1_RATIO: &str = "op1_ratio";
const PARAM_OP1_LEVEL: &str = "op1_level";
const PARAM_WAVEFORM: &str = "waveform";
const PARAM_OSC_MIX: &str = "osc_mix";
const PARAM_TIMBRE: &str = "timbre";
const PARAM_COLOR: &str = "color";
const PARAM_SLOP: &str = "slop";
const PARAM_GLIDE: &str = "glide";
const PARAM_PITCH_BEND: &str = "pitch_bend";
const PARAM_FILTER_ENV_AMOUNT: &str = "filter_env_amount";

const DRUM_LIVE_HZ_PITCH_THRESHOLD: f32 = 16.0;
const DRUM_LIVE_MS_DECAY_THRESHOLD: f32 = 1.5;

const PAD_PITCH_PARAMS: [&str; 16] = [
    "pad0_pitch",
    "pad1_pitch",
    "pad2_pitch",
    "pad3_pitch",
    "pad4_pitch",
    "pad5_pitch",
    "pad6_pitch",
    "pad7_pitch",
    "pad8_pitch",
    "pad9_pitch",
    "pad10_pitch",
    "pad11_pitch",
    "pad12_pitch",
    "pad13_pitch",
    "pad14_pitch",
    "pad15_pitch",
];
const PAD_DECAY_PARAMS: [&str; 16] = [
    "pad0_decay",
    "pad1_decay",
    "pad2_decay",
    "pad3_decay",
    "pad4_decay",
    "pad5_decay",
    "pad6_decay",
    "pad7_decay",
    "pad8_decay",
    "pad9_decay",
    "pad10_decay",
    "pad11_decay",
    "pad12_decay",
    "pad13_decay",
    "pad14_decay",
    "pad15_decay",
];
const PAD_TONE_PARAMS: [&str; 16] = [
    "pad0_tone",
    "pad1_tone",
    "pad2_tone",
    "pad3_tone",
    "pad4_tone",
    "pad5_tone",
    "pad6_tone",
    "pad7_tone",
    "pad8_tone",
    "pad9_tone",
    "pad10_tone",
    "pad11_tone",
    "pad12_tone",
    "pad13_tone",
    "pad14_tone",
    "pad15_tone",
];
const PAD_SNAP_PARAMS: [&str; 16] = [
    "pad0_snap",
    "pad1_snap",
    "pad2_snap",
    "pad3_snap",
    "pad4_snap",
    "pad5_snap",
    "pad6_snap",
    "pad7_snap",
    "pad8_snap",
    "pad9_snap",
    "pad10_snap",
    "pad11_snap",
    "pad12_snap",
    "pad13_snap",
    "pad14_snap",
    "pad15_snap",
];
const PAD_GAIN_PARAMS: [&str; 16] = [
    "pad0_gain",
    "pad1_gain",
    "pad2_gain",
    "pad3_gain",
    "pad4_gain",
    "pad5_gain",
    "pad6_gain",
    "pad7_gain",
    "pad8_gain",
    "pad9_gain",
    "pad10_gain",
    "pad11_gain",
    "pad12_gain",
    "pad13_gain",
    "pad14_gain",
    "pad15_gain",
];
const PAD_NOISE_PARAMS: [&str; 16] = [
    "pad0_noise",
    "pad1_noise",
    "pad2_noise",
    "pad3_noise",
    "pad4_noise",
    "pad5_noise",
    "pad6_noise",
    "pad7_noise",
    "pad8_noise",
    "pad9_noise",
    "pad10_noise",
    "pad11_noise",
    "pad12_noise",
    "pad13_noise",
    "pad14_noise",
    "pad15_noise",
];

#[inline]
fn resolve_live_drum_machine_param(
    static_param: &'static str,
    value: f32,
    voice_type: &str,
    pad_index: Option<u8>,
) -> (&'static str, f32) {
    let normalized_val = match static_param {
        "pitch" if value > DRUM_LIVE_HZ_PITCH_THRESHOLD => {
            tonalang::audio_engine_bridge::drum_params::normalize_brightness_hz(value, voice_type)
        }
        "decay" if value > DRUM_LIVE_MS_DECAY_THRESHOLD => {
            tonalang::audio_engine_bridge::drum_params::normalize_decay_ms(value)
        }
        "tone" if value > 1.0 => {
            tonalang::audio_engine_bridge::drum_params::normalize_brightness_hz(value, voice_type)
        }
        _ => value,
    };
    let Some(idx) = pad_index.map(usize::from).filter(|&i| i < 16) else {
        return (static_param, normalized_val);
    };
    let pad_param = match static_param {
        "pitch" => PAD_PITCH_PARAMS[idx],
        "decay" => PAD_DECAY_PARAMS[idx],
        "tone" => PAD_TONE_PARAMS[idx],
        "snap" | "punch" => PAD_SNAP_PARAMS[idx],
        "gain" => PAD_GAIN_PARAMS[idx],
        "noise" => PAD_NOISE_PARAMS[idx],
        _ => static_param,
    };
    (pad_param, normalized_val)
}

#[inline]
fn normalize_live_cutoff_domain_value(static_param: &str, value: f32) -> f32 {
    if matches!(
        static_param,
        PARAM_CUTOFF | PARAM_HPF_CUTOFF | PARAM_LPF_CUTOFF
    ) && value > 0.0
        && value < BOUND_MIN_CUTOFF_HZ
    {
        value * BOUND_HZ_PER_KHZ
    } else {
        value
    }
}

#[inline]
fn is_generator_priority_param(static_param: &str) -> bool {
    matches!(
        static_param,
        PARAM_CUTOFF
            | PARAM_RESONANCE
            | PARAM_DRIVE
            | PARAM_HPF_CUTOFF
            | PARAM_LPF_CUTOFF
            | PARAM_ATTACK
            | PARAM_DECAY
            | PARAM_SUSTAIN
            | PARAM_RELEASE
            | PARAM_PITCH
            | PARAM_PITCH_BEND
            | PARAM_DETUNE
            | PARAM_OSC_DETUNE
            | PARAM_UNISON
            | PARAM_SUB
            | PARAM_MORPH
            | PARAM_WAVETABLE_POS
            | PARAM_INDEX
            | PARAM_RATIO
            | PARAM_OP1_RATIO
            | PARAM_OP1_LEVEL
            | PARAM_WAVEFORM
            | PARAM_OSC_MIX
            | PARAM_TIMBRE
            | PARAM_COLOR
            | PARAM_SLOP
            | PARAM_GLIDE
            | PARAM_FILTER_ENV_AMOUNT
    )
}
