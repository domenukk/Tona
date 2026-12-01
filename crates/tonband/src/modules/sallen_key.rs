//! Korg-35 (MS-20) 2-pole Sallen-Key resonant filter node (`SallenKeyNode` / `Ms20Filter`).
//!
//! Smooths `cutoff`, `resonance`, and `drive` per sample using a 12 ms one-pole
//! [`crate::dsp::ParameterSmoother`] and updates [`crate::dsp::filter_korg35::Korg35Coeffs`] per sample while ramping
//! without resetting the trapezoidal integrator states (`s1`, `s2`).

use alloc::{string::String, vec, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::{
        ParameterSmoother,
        filter_korg35::{Korg35Coeffs, Korg35Kernel, Korg35Mode},
    },
    fast_math::FastMathExt,
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, ParameterDefinition,
        PortDefinition, PortType, ProcessContext,
    },
    impl_graph_node_as_any,
    modules::zdf_filter::{
        MAX_OVERSAMPLE_CHUNK, MAX_ZDF_CUTOFF_HZ, MIN_ZDF_CUTOFF_HZ, PARAM_CUTOFF, PARAM_DRIVE,
        PARAM_OVERSAMPLE, PARAM_OVERSAMPLE_MODE, PARAM_RESONANCE,
    },
    resample::{Downsampler, OversampleMode, Upsampler},
};

/// Default per-sample parameter smoothing time constant in seconds (`12.0 ms`).
pub const DEFAULT_SALLEN_KEY_SMOOTH_SECS: f32 = 0.012;
/// Pre-allocated channel count for real-time zero-allocation processing.
const DEFAULT_PREALLOC_CHANNELS: usize = 8;
/// Maximum cascade stages for `8x` oversampling (`2^3 = 8`).
const MAX_OVERSAMPLE_STAGES: usize = 3;
/// Maximum oversampled buffer length for a single chunk at `8x` (`256 * 8 = 2048`).
const MAX_OS_BUFFER_LEN: usize = MAX_OVERSAMPLE_CHUNK * 8;

/// Operating mode of the Korg-35 (MS-20) 2-pole Sallen-Key filter.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SallenKeyMode {
    /// 2-pole (-12 dB/octave) Low-Pass Sallen-Key topology with diode feedback clipper.
    #[default]
    LowPass12 = 0,
    /// 2-pole (+12 dB/octave) High-Pass Sallen-Key topology with resonant low-end bump.
    HighPass12 = 1,
}

impl SallenKeyMode {
    /// Converts `SallenKeyMode` to the underlying [`Korg35Mode`].
    #[inline(always)]
    #[must_use]
    pub const fn to_korg35_mode(self) -> Korg35Mode {
        match self {
            Self::LowPass12 => Korg35Mode::LowPass12,
            Self::HighPass12 => Korg35Mode::HighPass12,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SallenKeyChannelState {
    kernel: Korg35Kernel,
    upsamplers: [Upsampler; MAX_OVERSAMPLE_STAGES],
    downsamplers: [Downsampler; MAX_OVERSAMPLE_STAGES],
}

impl SallenKeyChannelState {
    const fn new(mode: OversampleMode) -> Self {
        Self {
            kernel: Korg35Kernel::new(),
            upsamplers: [Upsampler::new_with_mode(mode); MAX_OVERSAMPLE_STAGES],
            downsamplers: [Downsampler::new_with_mode(mode); MAX_OVERSAMPLE_STAGES],
        }
    }

    const fn reset(&mut self) {
        self.kernel.reset();
        let mut i = 0;
        while i < MAX_OVERSAMPLE_STAGES {
            self.upsamplers[i].reset();
            self.downsamplers[i].reset();
            i += 1;
        }
    }

    fn set_oversample_mode(&mut self, mode: OversampleMode) {
        for up in &mut self.upsamplers {
            up.set_mode(mode);
        }
        for down in &mut self.downsamplers {
            down.set_mode(mode);
        }
    }
}

/// Korg-35 (MS-20) 2-pole Sallen-Key filter node with per-sample parameter smoothing.
#[derive(Debug)]
pub struct SallenKeyNode {
    pub mode: SallenKeyMode,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive_db: f32,
    pub oversample_factor: usize,
    pub oversample_mode: OversampleMode,
    pub cutoff_smoother: ParameterSmoother,
    pub resonance_smoother: ParameterSmoother,
    pub drive_smoother: ParameterSmoother,
    smoothers_initialized: bool,
    states: Vec<SallenKeyChannelState>,
}

/// Alias for [`SallenKeyNode`] matching the MS-20 Korg-35 filter nomenclature.
pub type Ms20Filter = SallenKeyNode;

impl Default for SallenKeyNode {
    fn default() -> Self {
        Self {
            mode: SallenKeyMode::LowPass12,
            cutoff: 1000.0,
            resonance: 0.0,
            drive_db: 0.0,
            oversample_factor: 1,
            oversample_mode: OversampleMode::MinimumPhaseIir,
            cutoff_smoother: ParameterSmoother::new_with_time_constant(
                1000.0,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                48_000.0,
            ),
            resonance_smoother: ParameterSmoother::new_with_time_constant(
                0.0,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                48_000.0,
            ),
            drive_smoother: ParameterSmoother::new_with_time_constant(
                0.0,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                48_000.0,
            ),
            smoothers_initialized: false,
            states: vec![
                SallenKeyChannelState::new(OversampleMode::MinimumPhaseIir);
                DEFAULT_PREALLOC_CHANNELS
            ],
        }
    }
}

impl SallenKeyNode {
    /// Documentation path for module registry and doc integrity checks.
    pub const NODE_DOC: &'static str = "docs/modules/zdf_filter.md";

    /// Creates a new `SallenKeyNode` (`Ms20Filter`) with the given [`SallenKeyMode`].
    #[must_use]
    pub fn new(mode: SallenKeyMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// Returns the trapezoidal integrator states `(s1, s2)` for `channel`.
    #[must_use]
    pub fn integrator_states(&self, channel: usize) -> (f32, f32) {
        self.states
            .get(channel)
            .map_or((0.0, 0.0), |st| (st.kernel.s1, st.kernel.s2))
    }

    /// Applies a [`SallenKeyState`] snapshot to this node.
    pub fn set_state(&mut self, state: &SallenKeyState) {
        self.cutoff = state.cutoff.clamp(MIN_ZDF_CUTOFF_HZ, MAX_ZDF_CUTOFF_HZ);
        self.resonance = state.resonance.clamp(0.0, 1.0);
        self.drive_db = state.drive.clamp(0.0, 36.0);
        self.set_parameter("mode", DataValue::Control(state.mode));
        self.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(state.oversample));
        self.set_parameter(
            PARAM_OVERSAMPLE_MODE,
            DataValue::Control(state.oversample_mode),
        );
    }

    /// Returns a [`SallenKeyState`] snapshot of the current node parameters.
    #[must_use]
    pub const fn get_state(&self) -> SallenKeyState {
        SallenKeyState {
            cutoff: self.cutoff,
            resonance: self.resonance,
            drive: self.drive_db,
            mode: self.mode as u8 as f32,
            oversample: self.oversample_factor as f32,
            oversample_mode: self.oversample_mode as u8 as f32,
        }
    }

    /// Returns the Plugin Delay Compensation (PDC) latency in base-rate samples.
    #[inline]
    #[must_use]
    pub const fn get_latency(&self) -> u32 {
        let factor = if self.oversample_factor <= 1 {
            1
        } else {
            self.oversample_factor
        };
        self.oversample_mode.latency_samples(factor)
    }

    /// Sets the oversampling phase mode (`MinimumPhaseIir` or `LinearPhaseFir`).
    pub fn set_oversample_mode(&mut self, mode: OversampleMode) {
        self.oversample_mode = mode;
        for state in &mut self.states {
            state.set_oversample_mode(mode);
        }
    }

    fn ensure_states(&mut self, channels: usize) {
        if self.states.len() < channels {
            self.states
                .resize(channels, SallenKeyChannelState::new(self.oversample_mode));
        }
        for state in &mut self.states[..channels] {
            state.set_oversample_mode(self.oversample_mode);
        }
    }

    #[inline(always)]
    fn take_mod_buffer(
        inputs: &mut DataBatch,
        index: usize,
        pool: &mut AudioBufferPool,
    ) -> Option<crate::graph::AudioBuffer> {
        match inputs.take(index) {
            Some(DataValue::Audio(b)) => Some(b),
            Some(DataValue::Automation(b)) => Some(b.audio),
            Some(other) => {
                other.recycle(pool);
                None
            }
            None => None,
        }
    }

    #[inline(always)]
    fn read_mod_sample(buf_opt: Option<(&[f32], usize)>, frame: usize) -> Option<f32> {
        let (slice, ch_count) = buf_opt?;
        let stride = ch_count.max(1);
        let total_frames = slice.len() / stride;
        if total_frames == 0 {
            return None;
        }
        let f = frame.min(total_frames - 1);
        slice.get(f * stride).copied()
    }
}

impl GraphNode for SallenKeyNode {
    impl_graph_node_as_any!(SallenKeyNode);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("Sallen-Key Filter"),
            inputs: vec![
                PortDefinition::new(
                    "in_audio",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "Audio Input",
                ),
                PortDefinition::new(
                    "cutoff",
                    vec![DataType::Audio, DataType::Control],
                    PortType::Optional,
                    "Cutoff Frequency Modulation",
                ),
                PortDefinition::new(
                    "resonance",
                    vec![DataType::Audio, DataType::Control],
                    PortType::Optional,
                    "Resonance Modulation",
                ),
                PortDefinition::new(
                    "drive",
                    vec![DataType::Audio, DataType::Control],
                    PortType::Optional,
                    "Drive Modulation",
                ),
                PortDefinition::new(
                    "mode",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Filter Mode (0=LowPass12, 1=HighPass12)",
                ),
                PortDefinition::new(
                    "oversample",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Oversampling Factor (1, 2, 4, 8)",
                ),
                PortDefinition::new(
                    "oversample_mode",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Oversampling Phase Mode (0=MinimumPhaseIir, 1=LinearPhaseFir)",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out_audio",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Audio Output",
            )],
        }
    }

    fn latency_samples(&self) -> u32 {
        self.get_latency()
    }

    fn handle_message(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(payload) = message
            && let Some(state) = payload.as_any().downcast_ref::<SallenKeyState>()
        {
            self.set_state(state);
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let _denormal_guard = crate::dsp::denormal::ScopedFlushDenormal::new();
        if let Some(&DataValue::Control(v)) = inputs.get(1)
            && v.is_finite()
        {
            self.cutoff = v.clamp(MIN_ZDF_CUTOFF_HZ, MAX_ZDF_CUTOFF_HZ);
        }
        if let Some(&DataValue::Control(v)) = inputs.get(2)
            && v.is_finite()
        {
            self.resonance = v.clamp(0.0, 1.0);
        }
        if let Some(&DataValue::Control(v)) = inputs.get(3)
            && v.is_finite()
        {
            self.drive_db = v.clamp(0.0, 36.0);
        }
        if let Some(&DataValue::Control(v)) = inputs.get(4)
            && v.is_finite()
        {
            self.set_parameter("mode", DataValue::Control(v));
        }
        if let Some(&DataValue::Control(v)) = inputs.get(5)
            && v.is_finite()
        {
            self.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(v));
        }
        if let Some(&DataValue::Control(v)) = inputs.get(6)
            && v.is_finite()
        {
            self.set_parameter(PARAM_OVERSAMPLE_MODE, DataValue::Control(v));
        }

        let drive_mod_audio = Self::take_mod_buffer(&mut inputs, 3, pool);
        let res_mod_audio = Self::take_mod_buffer(&mut inputs, 2, pool);
        let cutoff_mod_audio = Self::take_mod_buffer(&mut inputs, 1, pool);
        let mut audio_in = match inputs.take_audio(0, pool) {
            Some(a) => a,
            None => pool.get_audio_buffer(frames, 2),
        };

        let channels = audio_in.channels();
        if channels == 0 || frames == 0 {
            if let Some(b) = cutoff_mod_audio {
                pool.return_audio_buffer(b);
            }
            if let Some(b) = res_mod_audio {
                pool.return_audio_buffer(b);
            }
            if let Some(b) = drive_mod_audio {
                pool.return_audio_buffer(b);
            }
            for val in inputs.drain_all() {
                if let DataValue::Audio(b) = val {
                    pool.return_audio_buffer(b);
                }
            }
            inputs.truncate(0);
            inputs.push(DataValue::Audio(audio_in));
            return inputs;
        }

        self.ensure_states(channels);

        let base_sr = (ctx.sample_rate as f32).max(1.0);
        if self.smoothers_initialized {
            self.cutoff_smoother
                .set_alpha_from_time_constant(DEFAULT_SALLEN_KEY_SMOOTH_SECS, f64::from(base_sr));
            self.resonance_smoother
                .set_alpha_from_time_constant(DEFAULT_SALLEN_KEY_SMOOTH_SECS, f64::from(base_sr));
            self.drive_smoother
                .set_alpha_from_time_constant(DEFAULT_SALLEN_KEY_SMOOTH_SECS, f64::from(base_sr));
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
            self.drive_smoother.set_target(self.drive_db);
        } else {
            self.cutoff_smoother = ParameterSmoother::new_with_time_constant(
                self.cutoff,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                f64::from(base_sr),
            );
            self.resonance_smoother = ParameterSmoother::new_with_time_constant(
                self.resonance,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                f64::from(base_sr),
            );
            self.drive_smoother = ParameterSmoother::new_with_time_constant(
                self.drive_db,
                DEFAULT_SALLEN_KEY_SMOOTH_SECS,
                f64::from(base_sr),
            );
            self.smoothers_initialized = true;
        }

        let factor = match self.oversample_factor {
            2 => 2,
            4 => 4,
            8 => 8,
            _ => 1,
        };
        let stages = match factor {
            2 => 1,
            4 => 2,
            8 => 3,
            _ => 0,
        };
        let eff_sr = base_sr * (factor as f32);
        let max_fc = (eff_sr * 0.49).min(MAX_ZDF_CUTOFF_HZ);

        audio_in.bake_gain();

        let cutoff_mod_buf = cutoff_mod_audio
            .as_ref()
            .map(|b| (b.as_raw(), b.channels()));
        let res_mod_buf = res_mod_audio.as_ref().map(|b| (b.as_raw(), b.channels()));
        let drive_mod_buf = drive_mod_audio.as_ref().map(|b| (b.as_raw(), b.channels()));

        let raw_audio = audio_in.as_raw_mut();
        let korg_mode = self.mode.to_korg35_mode();

        let mut chunk_start = 0usize;
        let mut fc_chunk = [0.0f32; MAX_OVERSAMPLE_CHUNK];
        let mut res_chunk = [0.0f32; MAX_OVERSAMPLE_CHUNK];
        let mut drive_chunk = [0.0f32; MAX_OVERSAMPLE_CHUNK];
        let mut os_buf_a = [0.0f32; MAX_OS_BUFFER_LEN];
        let mut os_buf_b = [0.0f32; MAX_OS_BUFFER_LEN];

        while chunk_start < frames {
            let chunk_frames = (frames - chunk_start).min(MAX_OVERSAMPLE_CHUNK);

            for i in 0..chunk_frames {
                let global_f = chunk_start + i;
                let base_fc = self
                    .cutoff_smoother
                    .process()
                    .clamp(MIN_ZDF_CUTOFF_HZ, max_fc);
                let base_res = self.resonance_smoother.process().clamp(0.0, 1.0);
                let base_drv_db = self.drive_smoother.process().clamp(0.0, 36.0);

                let fc = if let Some(m) = Self::read_mod_sample(cutoff_mod_buf, global_f) {
                    if m.is_finite() {
                        if m.abs() <= 1.05 {
                            (base_fc * (m * 3.0).fast_exp2()).clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                        } else if m.abs() <= 10.0 {
                            (base_fc * m.fast_exp2()).clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                        } else {
                            m.clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                        }
                    } else {
                        base_fc
                    }
                } else {
                    base_fc
                };

                let res = if let Some(m) = Self::read_mod_sample(res_mod_buf, global_f) {
                    if m.is_finite() {
                        (base_res + m).clamp(0.0, 1.0)
                    } else {
                        base_res
                    }
                } else {
                    base_res
                };

                let drv_db = if let Some(m) = Self::read_mod_sample(drive_mod_buf, global_f) {
                    if m.is_finite() {
                        (base_drv_db + m * 12.0).clamp(0.0, 36.0)
                    } else {
                        base_drv_db
                    }
                } else {
                    base_drv_db
                };

                fc_chunk[i] = fc;
                res_chunk[i] = res;
                drive_chunk[i] = crate::fast_math::db_to_linear(drv_db);
            }

            if stages == 0 {
                let mut last_fc = fc_chunk[0];
                let mut last_res = res_chunk[0];
                let mut last_drv = drive_chunk[0];
                let mut coeffs =
                    Korg35Coeffs::from_normalized_resonance(last_fc, last_res, last_drv, eff_sr);
                for i in 0..chunk_frames {
                    let fc = fc_chunk[i];
                    let res = res_chunk[i];
                    let drv = drive_chunk[i];
                    if (fc - last_fc).abs() >= 1e-4
                        || (res - last_res).abs() >= 1e-5
                        || (drv - last_drv).abs() >= 1e-5
                    {
                        coeffs = Korg35Coeffs::from_normalized_resonance(fc, res, drv, eff_sr);
                        last_fc = fc;
                        last_res = res;
                        last_drv = drv;
                    }
                    let base_idx = (chunk_start + i) * channels;
                    for ch in 0..channels {
                        let s_in = raw_audio[base_idx + ch];
                        raw_audio[base_idx + ch] = self.states[ch]
                            .kernel
                            .process_sample(s_in, &coeffs, korg_mode);
                    }
                }
            } else {
                let os_frames = chunk_frames * factor;
                for ch in 0..channels {
                    for i in 0..chunk_frames {
                        os_buf_a[i] = raw_audio[(chunk_start + i) * channels + ch];
                    }

                    let state = &mut self.states[ch];
                    let mut cur_len = chunk_frames;
                    for upsampler in state.upsamplers.iter_mut().take(stages) {
                        let next_len = cur_len * 2;
                        upsampler.process_block(&os_buf_a[..cur_len], &mut os_buf_b[..next_len]);
                        os_buf_a[..next_len].copy_from_slice(&os_buf_b[..next_len]);
                        cur_len = next_len;
                    }

                    let mut last_fc = fc_chunk[0];
                    let mut last_res = res_chunk[0];
                    let mut last_drv = drive_chunk[0];
                    let mut coeffs = Korg35Coeffs::from_normalized_resonance(
                        last_fc, last_res, last_drv, eff_sr,
                    );
                    for (os_idx, sample) in os_buf_a[..os_frames].iter_mut().enumerate() {
                        let base_i = os_idx / factor;
                        let fc = fc_chunk[base_i];
                        let res = res_chunk[base_i];
                        let drv = drive_chunk[base_i];
                        if (fc - last_fc).abs() >= 1e-4
                            || (res - last_res).abs() >= 1e-5
                            || (drv - last_drv).abs() >= 1e-5
                        {
                            coeffs = Korg35Coeffs::from_normalized_resonance(fc, res, drv, eff_sr);
                            last_fc = fc;
                            last_res = res;
                            last_drv = drv;
                        }
                        *sample = state.kernel.process_sample(*sample, &coeffs, korg_mode);
                    }

                    cur_len = os_frames;
                    for st in (0..stages).rev() {
                        let next_len = cur_len / 2;
                        state.downsamplers[st]
                            .process_block(&os_buf_a[..cur_len], &mut os_buf_b[..next_len]);
                        os_buf_a[..next_len].copy_from_slice(&os_buf_b[..next_len]);
                        cur_len = next_len;
                    }

                    for i in 0..chunk_frames {
                        raw_audio[(chunk_start + i) * channels + ch] = os_buf_a[i];
                    }
                }
            }

            chunk_start += chunk_frames;
        }

        if let Some(b) = cutoff_mod_audio {
            pool.return_audio_buffer(b);
        }
        if let Some(b) = res_mod_audio {
            pool.return_audio_buffer(b);
        }
        if let Some(b) = drive_mod_audio {
            pool.return_audio_buffer(b);
        }
        for val in inputs.drain_all() {
            if let DataValue::Audio(b) = val {
                pool.return_audio_buffer(b);
            }
        }
        inputs.truncate(0);
        inputs.push(DataValue::Audio(audio_in));
        inputs
    }

    fn reset(&mut self) {
        for state in &mut self.states {
            state.reset();
        }
        self.smoothers_initialized = false;
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            if !v.is_finite() {
                return;
            }
            match name {
                PARAM_CUTOFF => self.cutoff = v.clamp(MIN_ZDF_CUTOFF_HZ, MAX_ZDF_CUTOFF_HZ),
                PARAM_RESONANCE | "res" => self.resonance = v.clamp(0.0, 1.0),
                PARAM_DRIVE => self.drive_db = v.clamp(0.0, 36.0),
                "mode" | "filter_type" | "type" => {
                    self.mode = match libm::roundf(v) as i32 {
                        1 => SallenKeyMode::HighPass12,
                        _ => SallenKeyMode::LowPass12,
                    };
                }
                PARAM_OVERSAMPLE => {
                    self.oversample_factor = match v as usize {
                        2 => 2,
                        4 => 4,
                        8 => 8,
                        _ => 1,
                    };
                }
                PARAM_OVERSAMPLE_MODE => {
                    self.set_oversample_mode(OversampleMode::from_u8(v as u8));
                }
                _ => {}
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            PARAM_CUTOFF => Some(DataValue::Control(self.cutoff)),
            PARAM_RESONANCE | "res" => Some(DataValue::Control(self.resonance)),
            PARAM_DRIVE => Some(DataValue::Control(self.drive_db)),
            "mode" | "filter_type" | "type" => Some(DataValue::Control(self.mode as u8 as f32)),
            PARAM_OVERSAMPLE => Some(DataValue::Control(self.oversample_factor as f32)),
            PARAM_OVERSAMPLE_MODE => Some(DataValue::Control(self.oversample_mode as u8 as f32)),
            _ => None,
        }
    }

    fn parameters(&self) -> Vec<ParameterDefinition> {
        vec![
            ParameterDefinition::new(
                PARAM_CUTOFF,
                "Cutoff Frequency",
                MIN_ZDF_CUTOFF_HZ,
                MAX_ZDF_CUTOFF_HZ,
                1000.0,
            ),
            ParameterDefinition::new(PARAM_RESONANCE, "Resonance", 0.0, 1.0, 0.0),
            ParameterDefinition::new(PARAM_DRIVE, "Drive (dB)", 0.0, 36.0, 0.0),
            ParameterDefinition::new_int("mode", "Filter Mode", 0.0, 1.0, 0.0),
            ParameterDefinition::new_int(PARAM_OVERSAMPLE, "Oversampling Factor", 1.0, 8.0, 1.0),
            ParameterDefinition::new_int(PARAM_OVERSAMPLE_MODE, "Oversampling Mode", 0.0, 1.0, 0.0),
        ]
    }
}

/// Serializable state snapshot for [`SallenKeyNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SallenKeyState {
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub mode: f32,
    pub oversample: f32,
    pub oversample_mode: f32,
}

impl Default for SallenKeyState {
    fn default() -> Self {
        Self {
            cutoff: 1000.0,
            resonance: 0.0,
            drive: 0.0,
            mode: 0.0,
            oversample: 1.0,
            oversample_mode: 0.0,
        }
    }
}

crate::impl_node_state!(
    SallenKeyState,
    "Sallen-Key Filter",
    params {
        cutoff,
        resonance,
        drive,
        mode,
        oversample,
        oversample_mode
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sallen_key_node_state_and_reset() {
        let mut node = SallenKeyNode::new(SallenKeyMode::HighPass12);
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(1500.0));
        node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.45));
        node.set_parameter(PARAM_DRIVE, DataValue::Control(9.0));
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(2.0));
        node.set_parameter(PARAM_OVERSAMPLE_MODE, DataValue::Control(1.0));

        let state = node.get_state();
        assert!((state.cutoff - 1500.0).abs() < 1e-5);
        assert!((state.resonance - 0.45).abs() < 1e-5);
        assert!((state.drive - 9.0).abs() < 1e-5);
        assert!((state.mode - 1.0).abs() < 1e-5);
        assert!((state.oversample - 2.0).abs() < 1e-5);
        assert!((state.oversample_mode - 1.0).abs() < 1e-5);
        assert!(node.get_latency() > 0);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let mut in_buf = pool.get_audio_buffer(64, 2);
        for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *s = ((i as f32) * 0.25).sin() * 0.5;
        }
        let mut batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);
        batch = node.process_buffer(batch, 64, &mut pool, &ctx);
        assert_ne!(node.integrator_states(0), (0.0, 0.0));
        batch.return_to_pool(&mut pool);

        node.reset();
        assert_eq!(node.integrator_states(0), (0.0, 0.0));
        assert_eq!(node.integrator_states(1), (0.0, 0.0));
    }
}
