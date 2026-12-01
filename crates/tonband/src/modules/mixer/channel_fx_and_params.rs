//! Per-channel shelving EQ, alignment delay, and dynamic parameter dispatch for [`super::MixerNode`].

use super::{MAX_MIXER_LINEAR_GAIN, MAX_MIXER_PAN, MIN_MIXER_PAN, MixerNode, parse_prefixed_index};
use crate::graph::{AudioBuffer, DataValue};

impl MixerNode {
    pub(super) fn apply_channel_eq(&mut self, i: usize, buf: &mut AudioBuffer, sample_rate: f32) {
        let low_norm = self.eq_low.get(i).copied().unwrap_or(0.5);
        let high_norm = self.eq_high.get(i).copied().unwrap_or(0.5);
        if !low_norm.is_finite()
            || !high_norm.is_finite()
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
        {
            return;
        }
        if (low_norm - 0.5).abs() <= 1e-4 && (high_norm - 0.5).abs() <= 1e-4 {
            return;
        }
        let low_db = (low_norm.clamp(0.0, 1.0) - 0.5) * 24.0;
        let high_db = (high_norm.clamp(0.0, 1.0) - 0.5) * 24.0;
        let low_gain = crate::fast_math::db_to_linear(low_db);
        let high_gain = crate::fast_math::db_to_linear(high_db);
        let sr = sample_rate.max(8000.0);
        let a_low = (core::f32::consts::TAU * 250.0 / sr).clamp(0.005, 0.45);
        let a_high = (core::f32::consts::TAU * 3200.0 / sr).clamp(0.02, 0.75);
        let ch_count = buf.channels().max(1);
        let frames = buf.frames();
        let raw = buf.as_raw_mut();
        let state = &mut self.eq_filter_state[i];
        if state.iter().any(|s| !s.is_finite()) {
            *state = [0.0; 4];
        }
        for f in 0..frames {
            for ch in 0..ch_count.min(2) {
                let idx = f * ch_count + ch;
                let x = if raw[idx].is_finite() { raw[idx] } else { 0.0 };
                state[ch] += a_low * (x - state[ch]);
                state[2 + ch] += a_high * (x - state[2 + ch]);
                let low_band = state[ch];
                let high_band = x - state[2 + ch];
                let mid_band = x - low_band - high_band;
                let out_val = low_band * low_gain + mid_band + high_band * high_gain;
                if out_val.is_finite() {
                    raw[idx] = out_val;
                } else {
                    *state = [0.0; 4];
                    raw[idx] = 0.0;
                }
            }
        }
    }

    pub(super) fn apply_channel_delay(
        &mut self,
        i: usize,
        buf: &mut AudioBuffer,
        sample_rate: f32,
    ) {
        let delay_sec = self.delays[i];
        if !delay_sec.is_finite()
            || delay_sec <= 0.0
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
        {
            return;
        }
        let input_channels = buf.channels();
        if input_channels == 0 {
            return;
        }
        let frames = buf.frames();
        let buf_len = self.delay_buffers[i].len();
        let Some(max_frames) = buf_len.checked_div(input_channels) else {
            return;
        };
        if max_frames <= 1 {
            return;
        }
        let max_delay_frames = max_frames - 1;
        let raw_frames = delay_sec.max(0.0) * sample_rate;
        let delay_frames = if raw_frames >= max_delay_frames as f32 {
            max_delay_frames
        } else {
            raw_frames as usize
        };
        let actual_delay = delay_frames
            .saturating_mul(input_channels)
            .min(buf_len.saturating_sub(input_channels));
        if actual_delay == 0 {
            return;
        }
        let raw = buf.as_raw_mut();
        for f in 0..frames {
            for ch in 0..input_channels {
                let idx = f * input_channels + ch;
                let input = if raw[idx].is_finite() { raw[idx] } else { 0.0 };
                let write_pos = self.delay_cursors[i];
                self.delay_buffers[i][write_pos] = input;
                let read_pos = if write_pos >= actual_delay {
                    write_pos - actual_delay
                } else {
                    write_pos + buf_len - actual_delay
                };
                let delayed = self.delay_buffers[i][read_pos];
                raw[idx] = if delayed.is_finite() { delayed } else { 0.0 };
                let next_cursor = self.delay_cursors[i] + 1;
                self.delay_cursors[i] = if next_cursor >= buf_len {
                    0
                } else {
                    next_cursor
                };
            }
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        let control_value = match value {
            DataValue::Control(v) => Some(v),
            DataValue::Automation(buf) => buf.as_raw().first().copied(),
            DataValue::Audio(buf) => buf.as_raw().first().copied(),
            _ => None,
        };
        let Some(v) = control_value.filter(|v| v.is_finite()) else {
            return;
        };
        let clamped_gain = v.clamp(0.0, MAX_MIXER_LINEAR_GAIN);
        let unit = v.clamp(0.0, 1.0);
        let pan = v.clamp(MIN_MIXER_PAN, MAX_MIXER_PAN);
        for (prefix, slice, mapped) in [
            ("aux1_send", self.aux1_sends.as_mut_slice(), clamped_gain),
            ("aux2_send", self.aux2_sends.as_mut_slice(), clamped_gain),
            ("aux1_pre", self.aux1_pre_fader_f32.as_mut_slice(), unit),
            ("aux2_pre", self.aux2_pre_fader_f32.as_mut_slice(), unit),
            ("pan", self.pans.as_mut_slice(), pan),
            ("mute", self.mutes_f32.as_mut_slice(), unit),
            ("solo", self.solos_f32.as_mut_slice(), unit),
            ("delay", self.delays.as_mut_slice(), v),
            ("vca_assign", self.vca_assignments_f32.as_mut_slice(), v),
            ("eq_low", self.eq_low.as_mut_slice(), unit),
            ("eq_high", self.eq_high.as_mut_slice(), unit),
            ("cued", self.cued_f32.as_mut_slice(), unit),
        ] {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                if let Some(slot) = slice.get_mut(idx) {
                    *slot = mapped;
                }
                return;
            }
        }
        if let Some(idx) = parse_prefixed_index(name, "vca") {
            if idx < self.vca_gains.len() {
                self.vca_gains[idx] = clamped_gain;
                self.vca_smoothers[idx].set_target(clamped_gain);
            }
        } else if let Some(idx) = parse_prefixed_index(name, "gain") {
            if idx < self.gains.len() {
                self.gains[idx] = clamped_gain;
                self.gain_smoothers[idx].set_target(clamped_gain);
            }
        } else if matches!(name, "master_gain" | "gain" | "vol" | "volume") {
            self.master_gain = clamped_gain;
            self.master_gain_smoother.set_target(clamped_gain);
        } else {
            crate::logging::warn!("MixerNode: unknown parameter '{name}'");
        }
    }

    pub fn set_parameter(&mut self, name: &str, value: DataValue) {
        self.set_parameter_impl(name, value);
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        if matches!(name, "master_gain" | "gain" | "vol" | "volume") {
            return Some(DataValue::Control(self.master_gain));
        }
        let tables: [(&str, &[f32]); 12] = [
            ("aux1_send", &self.aux1_sends),
            ("aux2_send", &self.aux2_sends),
            ("aux1_pre", &self.aux1_pre_fader_f32),
            ("aux2_pre", &self.aux2_pre_fader_f32),
            ("pan", &self.pans),
            ("mute", &self.mutes_f32),
            ("solo", &self.solos_f32),
            ("eq_low", &self.eq_low),
            ("eq_high", &self.eq_high),
            ("cued", &self.cued_f32),
            ("vca_assign", &self.vca_assignments_f32),
            ("vca", &self.vca_gains),
        ];
        for (prefix, slice) in tables {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                return slice.get(idx).copied().map(DataValue::Control);
            }
        }
        None
    }
}
