use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

const DEFAULT_MIXER_CHANNELS: usize = 18;
const DEFAULT_CHANNEL_GAIN: f32 = 0.8;
const DEFAULT_VCA_UNASSIGNED: f32 = -1.0;
const MAX_MIXER_CHANNELS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MixerState {
    pub channels: usize,
    pub gains: Vec<f32>,
    pub mutes: Vec<bool>,
    pub solos: Vec<bool>,
    pub pans: Vec<f32>,
    pub aux1_sends: Vec<f32>,
    pub aux2_sends: Vec<f32>,
    pub aux1_pre_fader: Vec<bool>,
    pub aux2_pre_fader: Vec<bool>,
    pub cued: Vec<bool>,
    pub master_gain: f32,
    pub delays: Vec<f32>,
    pub vca_assignments: Vec<f32>,
}

impl Default for MixerState {
    fn default() -> Self {
        let channels = DEFAULT_MIXER_CHANNELS;
        Self {
            channels,
            gains: vec![DEFAULT_CHANNEL_GAIN; channels],
            mutes: vec![false; channels],
            solos: vec![false; channels],
            pans: vec![0.0; channels],
            aux1_sends: vec![0.0; channels],
            aux2_sends: vec![0.0; channels],
            aux1_pre_fader: vec![false; channels],
            aux2_pre_fader: vec![false; channels],
            cued: vec![false; channels],
            master_gain: 1.0,
            delays: vec![0.0; channels],
            vca_assignments: vec![DEFAULT_VCA_UNASSIGNED; channels],
        }
    }
}

impl MixerState {
    fn resize_channels(&mut self, new_count: usize) {
        #[inline]
        fn grow<T: Clone>(vec: &mut Vec<T>, target: usize, default: T) {
            if vec.len() < target {
                vec.resize(target, default);
            }
        }
        let target = new_count.clamp(1, MAX_MIXER_CHANNELS);
        self.channels = target;
        grow(&mut self.gains, target, DEFAULT_CHANNEL_GAIN);
        grow(&mut self.mutes, target, false);
        grow(&mut self.solos, target, false);
        grow(&mut self.pans, target, 0.0);
        grow(&mut self.aux1_sends, target, 0.0);
        grow(&mut self.aux2_sends, target, 0.0);
        grow(&mut self.aux1_pre_fader, target, false);
        grow(&mut self.aux2_pre_fader, target, false);
        grow(&mut self.cued, target, false);
        grow(&mut self.delays, target, 0.0);
        grow(&mut self.vca_assignments, target, DEFAULT_VCA_UNASSIGNED);
    }
}

const MAX_MIXER_LINEAR_GAIN: f32 = 16.0;
const MIN_MIXER_PAN: f32 = -1.0;
const MAX_MIXER_PAN: f32 = 1.0;

#[inline]
#[must_use]
const fn sanitize_mixer_gain(v: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_MIXER_LINEAR_GAIN)
    } else {
        default
    }
}

#[inline]
#[must_use]
const fn sanitize_mixer_cv(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-MAX_MIXER_LINEAR_GAIN, MAX_MIXER_LINEAR_GAIN)
    } else {
        0.0
    }
}

fn sanitize_audio_buffer(buf: &mut crate::graph::AudioBuffer) {
    if !buf.gain.is_finite() {
        buf.gain = 0.0;
    } else if buf.gain.abs() > MAX_MIXER_LINEAR_GAIN {
        buf.gain = buf
            .gain
            .clamp(-MAX_MIXER_LINEAR_GAIN, MAX_MIXER_LINEAR_GAIN);
    }
    if !buf.pan.is_finite() {
        buf.pan = 0.0;
    }
    if buf.as_raw().iter().all(|s| s.is_finite()) {
        return;
    }
    for sample in buf.as_raw_mut() {
        if !sample.is_finite() {
            *sample = 0.0;
        }
    }
}

#[inline]
#[must_use]
fn parse_prefixed_index(name: &str, prefix: &str) -> Option<usize> {
    let rest = name.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match rest.parse::<usize>() {
        Ok(idx) => Some(idx),
        Err(err) => {
            crate::logging::debug!("Mixer channel index overflow in '{name}': {err}");
            None
        }
    }
}

crate::impl_node_state!(MixerState, "Mixer", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        if matches!(name, "master_gain" | "gain" | "vol" | "volume") {
            Some(0)
        } else {
            None
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if idx == 0 && value.is_finite() {
            self.master_gain = value;
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        if idx == 0 {
            Some(self.master_gain)
        } else {
            None
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        if name == "channels" {
            self.resize_channels(if v >= 1.0 { (v + 0.5) as usize } else { 1 });
            return;
        }
        if matches!(name, "master_gain" | "gain" | "vol" | "volume") {
            self.master_gain = v;
            return;
        }
        for (prefix, slice) in [
            ("gain", self.gains.as_mut_slice()),
            ("pan", self.pans.as_mut_slice()),
            ("aux1_send", self.aux1_sends.as_mut_slice()),
            ("aux2_send", self.aux2_sends.as_mut_slice()),
            ("delay", self.delays.as_mut_slice()),
        ] {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                if let Some(slot) = slice.get_mut(idx) {
                    *slot = v;
                }
                return;
            }
        }
        for (prefix, slice) in [
            ("mute", self.mutes.as_mut_slice()),
            ("solo", self.solos.as_mut_slice()),
            ("aux1_pre", self.aux1_pre_fader.as_mut_slice()),
            ("aux2_pre", self.aux2_pre_fader.as_mut_slice()),
            ("cued", self.cued.as_mut_slice()),
        ] {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                if let Some(slot) = slice.get_mut(idx) {
                    *slot = v > 0.5;
                }
                return;
            }
        }
        if let Some(idx) = parse_prefixed_index(name, "vca_assign")
            && idx < self.channels
        {
            if self.vca_assignments.len() <= idx {
                self.vca_assignments
                    .resize(self.channels, DEFAULT_VCA_UNASSIGNED);
            }
            self.vca_assignments[idx] = v;
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name == "channels" {
            return Some(DataValue::Control(self.channels as f32));
        }
        if matches!(name, "master_gain" | "gain" | "vol" | "volume") {
            return Some(DataValue::Control(self.master_gain));
        }
        let f32_tables: [(&str, &[f32]); 5] = [
            ("gain", &self.gains),
            ("pan", &self.pans),
            ("aux1_send", &self.aux1_sends),
            ("aux2_send", &self.aux2_sends),
            ("delay", &self.delays),
        ];
        for (prefix, slice) in f32_tables {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                return slice.get(idx).copied().map(DataValue::Control);
            }
        }
        let bool_tables: [(&str, &[bool]); 5] = [
            ("mute", &self.mutes),
            ("solo", &self.solos),
            ("aux1_pre", &self.aux1_pre_fader),
            ("aux2_pre", &self.aux2_pre_fader),
            ("cued", &self.cued),
        ];
        for (prefix, slice) in bool_tables {
            if let Some(idx) = parse_prefixed_index(name, prefix) {
                return slice
                    .get(idx)
                    .map(|&b| DataValue::Control(if b { 1.0 } else { 0.0 }));
            }
        }
        if let Some(idx) = parse_prefixed_index(name, "vca_assign")
            && idx < self.channels
        {
            return Some(DataValue::Control(
                self.vca_assignments
                    .get(idx)
                    .map_or(DEFAULT_VCA_UNASSIGNED, |&v| v),
            ));
        }
        None
    }
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMixerChannels {
    pub channels: usize,
}

/// A multi-channel mixer node that sums multiple audio inputs with individual gain, pan, and aux sends.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Mixer",
    doc = "docs/modules/mixer.md",
    leading = "members",
    manual_state,
    cannot_cluster
)]
#[inputs(
    master_gain(Control, default = 1.0, min = 0.0, max = 2.0, doc = "Master Volume"),
    aux1_in(Audio, doc = "Aux 1 Return"),
    aux2_in(Audio, doc = "Aux 2 Return")
)]
#[group(name = "channel", count = "self.channels")]
#[group_ports(
    r#in(Audio, prefix = "in", doc = "Channel Input"),
    pan(Control, prefix = "pan", default = 0.0, min = -1.0, max = 1.0, field = "pans", doc = "Channel Pan"),
    vol_cv(Audio, prefix = "vol_cv", doc = "Volume CV"),
    gain(Control, prefix = "gain", default = 0.8, min = 0.0, max = 2.0, field = "gains", doc = "Channel Gain"),
    mute(Control, prefix = "mute", default = 0.0, min = 0.0, max = 1.0, field = "mutes_f32", doc = "Channel Mute"),
    solo(Control, prefix = "solo", default = 0.0, min = 0.0, max = 1.0, field = "solos_f32", doc = "Channel Solo"),
    aux1_send(Control, prefix = "aux1_send", default = 0.0, min = 0.0, max = 1.0, field = "aux1_sends", doc = "Aux 1 Send"),
    aux2_send(Control, prefix = "aux2_send", default = 0.0, min = 0.0, max = 1.0, field = "aux2_sends", doc = "Aux 2 Send"),
    aux1_pre(Control, prefix = "aux1_pre", default = 0.0, min = 0.0, max = 1.0, field = "aux1_pre_fader_f32", doc = "Aux 1 Pre-Fader"),
    aux2_pre(Control, prefix = "aux2_pre", default = 0.0, min = 0.0, max = 1.0, field = "aux2_pre_fader_f32", doc = "Aux 2 Pre-Fader"),
    delay(Control, prefix = "delay", default = 0.0, min = -0.05, max = 0.05, field = "delays", doc = "Delay"),
    cued(Control, prefix = "cued", default = 0.0, min = 0.0, max = 1.0, field = "cued_f32", doc = "Cue Active"),
    vca_assign(Control, prefix = "vca_assign", default = -1.0, min = -1.0, max = 7.0, field = "vca_assignments_f32", doc = "VCA Assign")
)]
#[outputs(
    out(Audio, required, doc = "Main Output"),
    aux1_out(Audio, doc = "Aux 1 Send"),
    aux2_out(Audio, doc = "Aux 2 Send"),
    cue_out(Audio, doc = "Cue Output")
)]
pub struct MixerNode {
    pub master_gain: f32,
    pub channels: usize,
    pub gains: Vec<f32>,
    pub pans: Vec<f32>,
    pub mutes_f32: Vec<f32>,
    pub solos_f32: Vec<f32>,
    pub aux1_sends: Vec<f32>,
    pub aux2_sends: Vec<f32>,
    pub aux1_pre_fader_f32: Vec<f32>,
    pub aux2_pre_fader_f32: Vec<f32>,
    pub cued_f32: Vec<f32>,
    pub delays: Vec<f32>,
    pub vca_assignments_f32: Vec<f32>,
    pub eq_low: Vec<f32>,
    pub eq_high: Vec<f32>,
    pub eq_filter_state: Vec<[f32; 4]>,

    pub gain_smoothers: Vec<crate::dsp::ParameterSmoother>,
    pub master_gain_smoother: crate::dsp::ParameterSmoother,
    pub peaks: Vec<f32>,
    pub delay_buffers: Vec<Vec<f32>>,
    pub delay_cursors: Vec<usize>,
    pub initialized: bool,
    pub emit_meter_status: bool,

    // VCA Groups
    pub vca_count: usize,
    pub vca_gains: Vec<f32>,
    pub vca_smoothers: Vec<crate::dsp::ParameterSmoother>,
    pub vca_envs_scratch: Vec<Vec<f32>>,
    pub vca_names: Vec<alloc::string::String>,
    /// Tracks the last `vca_count` for which names were generated.
    pub prev_vca_name_count: usize,

    // Internal scratch (heap-resident so `MixerNode::process` stack frame stays < 1 KiB on Cortex-M33)
    pub vol_env_scratch: Vec<f32>,
    pub vol_cv_scratch: Vec<f32>,
    /// Per-channel audio buffer scratch slots used during `process()`.
    pub ch_audio_scratch: Vec<Option<crate::graph::AudioBuffer>>,
    /// Per-channel volume CV buffer scratch slots used during `process()`.
    pub ch_vol_cv_scratch: Vec<Option<crate::graph::AudioBuffer>>,
    /// Per-channel resolved control scalar scratch rows (`11` floats per channel).
    pub ch_resolved_scratch: Vec<[f32; 11]>,
    /// Most recent sample rate (Hz) used to configure fader smoother alphas.
    pub last_sample_rate: f32,
}

impl Default for MixerNode {
    fn default() -> Self {
        let channels = 18;
        let vca_count = 8;
        Self {
            master_gain: 1.0,
            channels,
            gains: vec![0.8; channels],
            pans: vec![0.0; channels],
            mutes_f32: vec![0.0; channels],
            solos_f32: vec![0.0; channels],
            aux1_sends: vec![0.0; channels],
            aux2_sends: vec![0.0; channels],
            aux1_pre_fader_f32: vec![0.0; channels],
            aux2_pre_fader_f32: vec![0.0; channels],
            cued_f32: vec![0.0; channels],
            delays: vec![0.0; channels],
            vca_assignments_f32: vec![-1.0; channels],
            eq_low: vec![0.5; channels],
            eq_high: vec![0.5; channels],
            eq_filter_state: vec![[0.0; 4]; channels],

            gain_smoothers: core::iter::repeat_with(|| {
                crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                    DEFAULT_MIXER_CHANNEL_GAIN,
                    MIXER_GAIN_SMOOTH_SECS,
                    crate::constants::DEFAULT_SAMPLE_RATE,
                )
            })
            .take(channels)
            .collect(),
            master_gain_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                1.0,
                MIXER_GAIN_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            peaks: vec![0.0; channels],
            #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
            delay_buffers: vec![vec![0.0; crate::constants::MIXER_STD_DELAY_FRAMES]; channels],
            #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
            delay_buffers: vec![vec![0.0; crate::constants::MIXER_FIRMWARE_DELAY_FRAMES]; channels], // Minimal delay for firmware to save RAM
            delay_cursors: vec![0; channels],
            initialized: false,
            emit_meter_status: true,

            vca_count,
            vca_gains: vec![1.0; vca_count],
            vca_smoothers: core::iter::repeat_with(|| {
                crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                    1.0,
                    MIXER_GAIN_SMOOTH_SECS,
                    crate::constants::DEFAULT_SAMPLE_RATE,
                )
            })
            .take(vca_count)
            .collect(),
            vca_envs_scratch: core::iter::repeat_with(|| {
                Vec::with_capacity(crate::constants::MIXER_SCRATCH_CAPACITY)
            })
            .take(vca_count)
            .collect(),
            vca_names: (0..vca_count).map(|i| alloc::format!("vca{i}")).collect(),
            prev_vca_name_count: vca_count,

            vol_env_scratch: Vec::with_capacity(crate::constants::MIXER_SCRATCH_CAPACITY),
            vol_cv_scratch: Vec::with_capacity(crate::constants::MIXER_SCRATCH_CAPACITY),
            ch_audio_scratch: (0..channels).map(|_| None).collect(),
            ch_vol_cv_scratch: (0..channels).map(|_| None).collect(),
            ch_resolved_scratch: vec![[0.0; 11]; channels],
            last_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

/// Default per-channel linear gain on `MixerNode`.
const DEFAULT_MIXER_CHANNEL_GAIN: f32 = 0.8;
/// Sample-rate-invariant smoothing time constant for mixer channel, master, and VCA faders (5 ms).
const MIXER_GAIN_SMOOTH_SECS: f32 = 0.005;
/// Sample-rate change tolerance (Hz) triggering smoother retuning.
const MIXER_SR_EPSILON_HZ: f32 = 0.5;

impl MixerNode {
    /// Retunes all channel, master, and VCA fader smoothers for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::sample_rate_f32(sample_rate);
        self.retune_gain_smoothers(sr_f32);
    }

    fn retune_gain_smoothers(&mut self, sample_rate_hz: f32) {
        let sr = sample_rate_hz.max(1.0);
        self.last_sample_rate = sample_rate_hz;
        self.master_gain_smoother
            .set_alpha_from_time_constant_f32(MIXER_GAIN_SMOOTH_SECS, sr);
        for sm in &mut self.gain_smoothers {
            sm.set_alpha_from_time_constant_f32(MIXER_GAIN_SMOOTH_SECS, sr);
        }
        for sm in &mut self.vca_smoothers {
            sm.set_alpha_from_time_constant_f32(MIXER_GAIN_SMOOTH_SECS, sr);
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        if !self.emit_meter_status {
            self.peaks.fill(0.0);
            return None;
        }
        let mut levels = [0.0; 16];
        for (i, level) in levels.iter_mut().enumerate().take(16) {
            if i < self.peaks.len() {
                *level = self.peaks[i];
                self.peaks[i] = 0.0;
            }
        }
        Some(crate::status::StatusUpdate::MeterLevels(levels))
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Clears delay lines, EQ state, and meters, and resets gain smoothers.
    pub fn reset_impl(&mut self) {
        self.master_gain_smoother
            .set_immediate(sanitize_mixer_gain(self.master_gain, 1.0));
        for (smoother, &g) in self.gain_smoothers.iter_mut().zip(self.gains.iter()) {
            smoother.set_immediate(sanitize_mixer_gain(g, 0.8));
        }
        for (smoother, &vg) in self.vca_smoothers.iter_mut().zip(self.vca_gains.iter()) {
            smoother.set_immediate(sanitize_mixer_gain(vg, 1.0));
        }
        self.initialized = false;
        self.peaks.fill(0.0);
        for line in &mut self.delay_buffers {
            line.fill(0.0);
        }
        self.delay_cursors.fill(0);
        self.eq_filter_state.fill([0.0; 4]);
    }

    pub fn apply_state(&mut self, state: &MixerState) {
        #[inline]
        fn copy_f32(dst: &mut [f32], src: &[f32], count: usize) {
            let n = dst.len().min(src.len()).min(count);
            dst[..n].copy_from_slice(&src[..n]);
        }
        #[inline]
        fn copy_flags(dst: &mut [f32], src: &[bool], count: usize) {
            for (d, &b) in dst.iter_mut().zip(src.iter()).take(count) {
                *d = if b { 1.0 } else { 0.0 };
            }
        }
        let target_channels = state.channels.max(state.gains.len()).max(1);
        if target_channels != self.channels {
            self.resize_channels(target_channels);
        }
        self.master_gain = state.master_gain;
        self.master_gain_smoother.set_immediate(state.master_gain);
        for (i, &g) in state.gains.iter().enumerate().take(self.channels) {
            self.gains[i] = g;
            self.gain_smoothers[i].set_immediate(g);
        }
        let ch = self.channels;
        copy_f32(&mut self.pans, &state.pans, ch);
        copy_flags(&mut self.mutes_f32, &state.mutes, ch);
        copy_flags(&mut self.solos_f32, &state.solos, ch);
        copy_f32(&mut self.aux1_sends, &state.aux1_sends, ch);
        copy_f32(&mut self.aux2_sends, &state.aux2_sends, ch);
        copy_flags(&mut self.aux1_pre_fader_f32, &state.aux1_pre_fader, ch);
        copy_flags(&mut self.aux2_pre_fader_f32, &state.aux2_pre_fader, ch);
        copy_flags(&mut self.cued_f32, &state.cued, ch);
        copy_f32(&mut self.delays, &state.delays, ch);
        copy_f32(&mut self.vca_assignments_f32, &state.vca_assignments, ch);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::Custom(custom) => {
                if let Some(update) = custom.as_any().downcast_ref::<UpdateMixerChannels>()
                    && update.channels != self.channels
                {
                    self.resize_channels(update.channels);
                } else if let Some(state) = custom.as_any().downcast_ref::<MixerState>() {
                    self.apply_state(state);
                }
            }
            message => {
                crate::logging::error!("[MixerNode] Unexpected message: {message:?}");
            }
        }
    }

    fn resize_channels(&mut self, new_count: usize) {
        self.channels = new_count;
        self.gains.resize(new_count, 0.8);
        self.pans.resize(new_count, 0.0);
        self.mutes_f32.resize(new_count, 0.0);
        self.solos_f32.resize(new_count, 0.0);
        self.aux1_sends.resize(new_count, 0.0);
        self.aux2_sends.resize(new_count, 0.0);
        self.aux1_pre_fader_f32.resize(new_count, 0.0);
        self.aux2_pre_fader_f32.resize(new_count, 0.0);
        self.cued_f32.resize(new_count, 0.0);
        self.delays.resize(new_count, 0.0);
        self.vca_assignments_f32.resize(new_count, -1.0);
        self.eq_low.resize(new_count, 0.5);
        self.eq_high.resize(new_count, 0.5);
        self.eq_filter_state.resize(new_count, [0.0; 4]);
        self.gain_smoothers.resize(
            new_count,
            crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MIXER_CHANNEL_GAIN,
                MIXER_GAIN_SMOOTH_SECS,
                self.last_sample_rate.max(1.0),
            ),
        );
        self.peaks.resize(new_count, 0.0);
        #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
        self.delay_buffers.resize(
            new_count,
            vec![0.0; crate::constants::MIXER_STD_DELAY_FRAMES],
        );
        #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
        self.delay_buffers.resize(
            new_count,
            vec![0.0; crate::constants::MIXER_FIRMWARE_DELAY_FRAMES],
        );
        self.delay_cursors.resize(new_count, 0);
        self.ch_audio_scratch.resize_with(new_count, || None);
        self.ch_vol_cv_scratch.resize_with(new_count, || None);
        self.ch_resolved_scratch.resize(new_count, [0.0; 11]);
    }

    #[inline]
    fn process_vcas(&mut self, frames: usize, context: &ProcessContext<'_>, port_vca_used: bool) {
        if self.vca_count == 0 {
            return;
        }
        let any_vca_used = port_vca_used || self.vca_assignments_f32.iter().any(|&a| a >= 0.0);
        if !any_vca_used {
            return;
        }

        if self.prev_vca_name_count != self.vca_count {
            self.vca_names.clear();
            for i in 0..self.vca_count {
                self.vca_names.push(alloc::format!("vca{i}"));
            }
            self.prev_vca_name_count = self.vca_count;
        }

        for i in 0..self.vca_count {
            if self.vca_envs_scratch[i].len() < frames {
                self.vca_envs_scratch[i].resize(frames, 0.0);
            }

            let vca_name = &self.vca_names[i];
            let vca_slice = if let Some(registry_idx) =
                context.parameter_registry.iter().position(|p| {
                    if let crate::data_model::ParameterId::Custom(name) = p {
                        name == vca_name
                    } else {
                        false
                    }
                }) {
                context.get_parameter_slice_by_idx(registry_idx)
            } else {
                None
            };

            for f in 0..frames {
                let raw_target = if let Some(slice) = vca_slice {
                    slice.get(f).copied().unwrap_or(self.vca_gains[i])
                } else {
                    self.vca_gains[i]
                };
                let target = sanitize_mixer_gain(raw_target, 1.0);
                if !self.initialized && f == 0 {
                    self.vca_smoothers[i].set_immediate(target);
                }
                self.vca_smoothers[i].set_target(target);
                self.vca_envs_scratch[i][f] =
                    sanitize_mixer_gain(self.vca_smoothers[i].process(), 0.0);
            }
        }
    }

    fn resolve_channel_control_scalars(&self, i: usize, scalars: [Option<f32>; 11]) -> [f32; 11] {
        let [
            pan,
            gain,
            mute,
            solo,
            aux1_send,
            aux2_send,
            aux1_pre,
            aux2_pre,
            delay,
            cued,
            vca_assign,
        ] = scalars;
        [
            pan.filter(|v| v.is_finite())
                .map_or(self.pans[i], |v| v.clamp(MIN_MIXER_PAN, MAX_MIXER_PAN)),
            gain.filter(|v| v.is_finite())
                .map_or(self.gains[i], |v| v.clamp(0.0, MAX_MIXER_LINEAR_GAIN)),
            mute.filter(|v| v.is_finite())
                .map_or(self.mutes_f32[i], |v| v.clamp(0.0, 1.0)),
            solo.filter(|v| v.is_finite())
                .map_or(self.solos_f32[i], |v| v.clamp(0.0, 1.0)),
            aux1_send
                .filter(|v| v.is_finite())
                .map_or(self.aux1_sends[i], |v| v.clamp(0.0, MAX_MIXER_LINEAR_GAIN)),
            aux2_send
                .filter(|v| v.is_finite())
                .map_or(self.aux2_sends[i], |v| v.clamp(0.0, MAX_MIXER_LINEAR_GAIN)),
            aux1_pre
                .filter(|v| v.is_finite())
                .map_or(self.aux1_pre_fader_f32[i], |v| v.clamp(0.0, 1.0)),
            aux2_pre
                .filter(|v| v.is_finite())
                .map_or(self.aux2_pre_fader_f32[i], |v| v.clamp(0.0, 1.0)),
            delay.filter(|v| v.is_finite()).unwrap_or(self.delays[i]),
            cued.filter(|v| v.is_finite())
                .map_or(self.cued_f32[i], |v| v.clamp(0.0, 1.0)),
            vca_assign
                .filter(|v| v.is_finite())
                .unwrap_or(self.vca_assignments_f32[i]),
        ]
    }

    pub(crate) fn process(
        &mut self,
        inputs: MixerNodeInputs,
        outputs: &mut MixerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::denormal::ScopedFlushDenormal::new();
        let channels = context.channels;
        let mut acc_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let mut aux1_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let mut aux2_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let mut cue_buffer = pool.get_audio_buffer_zeroed(frames, channels);

        let sr_f32 = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (sr_f32 - self.last_sample_rate).abs() > MIXER_SR_EPSILON_HZ {
            self.retune_gain_smoothers(sr_f32);
        }

        let target_master = sanitize_mixer_gain(inputs.master_gain.base(), 1.0);
        if !self.initialized {
            self.master_gain_smoother.set_immediate(target_master);
        }
        self.master_gain_smoother.set_target(target_master);
        let master_vol = sanitize_mixer_gain(self.master_gain_smoother.advance_n(frames), 0.0);

        if self.ch_audio_scratch.len() < self.channels {
            self.ch_audio_scratch.resize_with(self.channels, || None);
            self.ch_vol_cv_scratch.resize_with(self.channels, || None);
            self.ch_resolved_scratch.resize(self.channels, [0.0; 11]);
        }
        let max_slots = self.ch_audio_scratch.len();
        let mut enumerated_count = 0usize;
        for (i, chan_inputs) in inputs.channel.enumerate() {
            if i >= max_slots {
                if let Some(b) = chan_inputs.r#in {
                    pool.return_audio_buffer(b);
                }
                if let Some(cv) = chan_inputs.vol_cv {
                    pool.return_audio_buffer(cv);
                }
                continue;
            }
            enumerated_count = i + 1;
            self.ch_resolved_scratch[i] = self.resolve_channel_control_scalars(
                i,
                [
                    chan_inputs.pan,
                    chan_inputs.gain,
                    chan_inputs.mute,
                    chan_inputs.solo,
                    chan_inputs.aux1_send,
                    chan_inputs.aux2_send,
                    chan_inputs.aux1_pre,
                    chan_inputs.aux2_pre,
                    chan_inputs.delay,
                    chan_inputs.cued,
                    chan_inputs.vca_assign,
                ],
            );
            self.ch_audio_scratch[i] = chan_inputs.r#in;
            self.ch_vol_cv_scratch[i] = chan_inputs.vol_cv;
        }
        let port_vca_used = (0..enumerated_count).any(|idx| {
            self.ch_resolved_scratch[idx][10].is_finite()
                && self.ch_resolved_scratch[idx][10] >= 0.0
        });
        self.process_vcas(frames, context, port_vca_used);
        let any_soloed = (0..enumerated_count).any(|idx| self.ch_resolved_scratch[idx][3] > 0.5)
            || self
                .solos_f32
                .iter()
                .skip(enumerated_count)
                .any(|&s| s > 0.5);

        for i in 0..enumerated_count {
            let [
                eff_pan,
                eff_gain,
                eff_mute,
                eff_solo,
                eff_aux1,
                eff_aux2,
                eff_aux1_pre,
                eff_aux2_pre,
                eff_delay,
                eff_cued,
                eff_vca_assign,
            ] = self.ch_resolved_scratch[i];

            if let Some(mut buf) = self.ch_audio_scratch[i].take() {
                let pan = if eff_pan.is_finite() {
                    eff_pan.clamp(MIN_MIXER_PAN, MAX_MIXER_PAN)
                } else {
                    0.0
                };
                let vol_cv = self.ch_vol_cv_scratch[i].take();
                let cued = eff_cued > 0.5;
                let aux1_send = sanitize_mixer_gain(eff_aux1, 0.0);
                let aux2_send = sanitize_mixer_gain(eff_aux2, 0.0);

                let vca_idx = if eff_vca_assign.is_finite() && eff_vca_assign >= 0.0 {
                    let idx = eff_vca_assign as usize;
                    (idx < self.vca_count).then_some(idx)
                } else {
                    None
                };

                let gain_slice = context.param_slice((1 + self.channels + i) as u32);
                let active = if any_soloed {
                    eff_solo > 0.5
                } else {
                    eff_mute < 0.5
                };

                let has_gain_slice = gain_slice.is_some();
                let has_vca = vca_idx.is_some();
                let has_cv = vol_cv.is_some();

                let target_gain = if active {
                    sanitize_mixer_gain(eff_gain, 0.0)
                } else {
                    0.0
                };
                if !self.initialized {
                    self.gain_smoothers[i].set_immediate(target_gain);
                }
                self.gain_smoothers[i].set_target(target_gain);

                let is_constant_gain =
                    !has_gain_slice && !has_vca && !has_cv && !self.gain_smoothers[i].is_active();

                let saved_delay = self.delays[i];
                self.delays[i] = eff_delay;

                if is_constant_gain {
                    let vol = sanitize_mixer_gain(self.gain_smoothers[i].advance_n(frames), 0.0);
                    if let Some(vol_cv_buf) = vol_cv {
                        pool.return_audio_buffer(vol_cv_buf);
                    }

                    let pre_aux_needed = (aux1_send > 0.0 && eff_aux1_pre > 0.5)
                        || (aux2_send > 0.0 && eff_aux2_pre > 0.5);
                    if (!active && vol == 0.0 && !pre_aux_needed)
                        || (buf.is_silent()
                            && buf.gain.is_finite()
                            && (!eff_delay.is_finite() || eff_delay.abs() <= f32::EPSILON))
                    {
                        self.delays[i] = saved_delay;
                        self.peaks[i] = 0.0;
                        pool.return_audio_buffer(buf);
                        continue;
                    }

                    sanitize_audio_buffer(&mut buf);
                    self.apply_channel_eq(i, &mut buf, sr_f32);
                    buf.set_pan(pan);
                    self.apply_channel_delay(i, &mut buf, sr_f32);
                    let ch_peak = if active {
                        (buf.peak() * vol).min(1.0)
                    } else {
                        0.0
                    };
                    self.peaks[i] = self.peaks[i].max(ch_peak);

                    if aux1_send > 0.0 {
                        if eff_aux1_pre > 0.5 {
                            if let Err(e) = aux1_buffer.mix_from(&buf, aux1_send) {
                                crate::logging::error!("mix_from failed: {e:?}");
                            }
                        } else if active
                            && vol > 0.0
                            && let Err(e) = aux1_buffer.mix_from(&buf, aux1_send * vol)
                        {
                            crate::logging::error!("mix_from failed: {e:?}");
                        }
                    }
                    if aux2_send > 0.0 {
                        if eff_aux2_pre > 0.5 {
                            if let Err(e) = aux2_buffer.mix_from(&buf, aux2_send) {
                                crate::logging::error!("mix_from failed: {e:?}");
                            }
                        } else if active
                            && vol > 0.0
                            && let Err(e) = aux2_buffer.mix_from(&buf, aux2_send * vol)
                        {
                            crate::logging::error!("mix_from failed: {e:?}");
                        }
                    }

                    if active && vol > 0.0 {
                        let final_gain = master_vol * vol;
                        if cued {
                            if let Err(e) = cue_buffer.mix_from(&buf, final_gain) {
                                crate::logging::error!("mix_from failed: {e:?}");
                            }
                        } else if let Err(e) = acc_buffer.mix_from(&buf, final_gain) {
                            crate::logging::error!("mix_from failed: {e:?}");
                        }
                    }
                } else {
                    self.vol_env_scratch.clear();
                    for f in 0..frames {
                        let sample_target = if active {
                            let raw_g = if let Some(slice) = gain_slice {
                                slice.get(f).copied().unwrap_or(eff_gain)
                            } else {
                                eff_gain
                            };
                            sanitize_mixer_gain(raw_g, 0.0)
                        } else {
                            0.0
                        };
                        self.gain_smoothers[i].set_target(sample_target);
                        let mut vol = sanitize_mixer_gain(self.gain_smoothers[i].process(), 0.0);
                        if let Some(v_idx) = vca_idx {
                            vol *= self
                                .vca_envs_scratch
                                .get(v_idx)
                                .and_then(|env| env.get(f))
                                .copied()
                                .unwrap_or(1.0);
                        }
                        if let Some(ref cv) = vol_cv {
                            vol *= cv.get(f, 0).map_or(1.0, sanitize_mixer_cv);
                        }
                        self.vol_env_scratch.push(sanitize_mixer_cv(vol));
                    }
                    if let Some(vol_cv_buf) = vol_cv {
                        pool.return_audio_buffer(vol_cv_buf);
                    }

                    sanitize_audio_buffer(&mut buf);
                    self.apply_channel_eq(i, &mut buf, sr_f32);
                    buf.set_pan(pan);
                    self.apply_channel_delay(i, &mut buf, sr_f32);
                    let max_env = self
                        .vol_env_scratch
                        .iter()
                        .copied()
                        .map(f32::abs)
                        .fold(0.0_f32, f32::max);
                    let ch_peak = if active {
                        (buf.peak() * max_env).min(1.0)
                    } else {
                        0.0
                    };
                    self.peaks[i] = self.peaks[i].max(ch_peak);

                    if aux1_send > 0.0 {
                        if eff_aux1_pre > 0.5 {
                            if let Err(e) = aux1_buffer.mix_from(&buf, aux1_send) {
                                crate::logging::error!("mix_from failed: {e:?}");
                            }
                        } else if active
                            && let Err(e) = aux1_buffer.mix_from_envelope(
                                &buf,
                                aux1_send,
                                &self.vol_env_scratch,
                            )
                        {
                            crate::logging::error!("mix_from_envelope failed: {e:?}");
                        }
                    }
                    if aux2_send > 0.0 {
                        if eff_aux2_pre > 0.5 {
                            if let Err(e) = aux2_buffer.mix_from(&buf, aux2_send) {
                                crate::logging::error!("mix_from failed: {e:?}");
                            }
                        } else if active
                            && let Err(e) = aux2_buffer.mix_from_envelope(
                                &buf,
                                aux2_send,
                                &self.vol_env_scratch,
                            )
                        {
                            crate::logging::error!("mix_from_envelope failed: {e:?}");
                        }
                    }

                    if active {
                        if cued {
                            if let Err(e) = cue_buffer.mix_from_envelope(
                                &buf,
                                master_vol,
                                &self.vol_env_scratch,
                            ) {
                                crate::logging::error!("mix_from_envelope failed: {e:?}");
                            }
                        } else if let Err(e) =
                            acc_buffer.mix_from_envelope(&buf, master_vol, &self.vol_env_scratch)
                        {
                            crate::logging::error!("mix_from_envelope failed: {e:?}");
                        }
                    }
                }
                self.delays[i] = saved_delay;
                pool.return_audio_buffer(buf);
            } else {
                self.gain_smoothers[i].set_immediate(0.0);
                self.peaks[i] = 0.0;
                if let Some(vol_cv_buf) = self.ch_vol_cv_scratch[i].take() {
                    pool.return_audio_buffer(vol_cv_buf);
                }
            }
        }
        self.initialized = true;

        for aux_in in [inputs.aux1_in, inputs.aux2_in].into_iter().flatten() {
            let mut buf = aux_in;
            if !(buf.is_silent() && buf.gain.is_finite()) {
                buf.ensure_size(frames, channels);
                sanitize_audio_buffer(&mut buf);
                if let Err(e) = acc_buffer.mix_from(&buf, master_vol) {
                    crate::logging::error!("mix_from failed: {e:?}");
                }
            }
            pool.return_audio_buffer(buf);
        }

        outputs.set_out(acc_buffer, pool);
        outputs.set_aux1_out(aux1_buffer, pool);
        outputs.set_aux2_out(aux2_buffer, pool);
        outputs.set_cue_out(cue_buffer, pool);
    }
}

mod channel_fx_and_params;

#[cfg(test)]
mod tests;
