use alloc::{string::String, vec, vec::Vec};
use core::f32::consts::PI;

use serde::{Deserialize, Serialize};

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::{
        ParameterSmoother,
        filter_diode::{DiodeLadderCoeffs, DiodeLadderKernel},
        filter_korg35::{Korg35Coeffs, Korg35Kernel, Korg35Mode},
        zdf_ladder::{
            DEFAULT_BASS_COMP, LadderMode, ZdfLadderCoeffs, ZdfLadderKernel, flush_denormal,
            ladder_tanh,
        },
    },
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, ParameterDefinition,
        PortDefinition, PortType, ProcessContext,
    },
    impl_graph_node_as_any,
    resample::{Downsampler, OversampleMode, Upsampler},
};

/// Canonical parameter name for filter cutoff frequency (Hz).
pub const PARAM_CUTOFF: &str = "cutoff";
/// Canonical parameter name for filter resonance (`0.0..=1.0`).
pub const PARAM_RESONANCE: &str = "resonance";
/// Canonical parameter name for input drive (dB).
pub const PARAM_DRIVE: &str = "drive";
/// Canonical parameter name for SVF morph position (`0.0..=1.0`).
pub const PARAM_MORPH: &str = "morph";
/// Canonical parameter name for oversampling factor (`1, 2, 4, 8`).
pub const PARAM_OVERSAMPLE: &str = "oversample";
/// Canonical parameter name for oversampling phase mode (`0 = MinimumPhaseIir, 1 = LinearPhaseFir`).
pub const PARAM_OVERSAMPLE_MODE: &str = "oversample_mode";
/// Canonical parameter name for passband bass compensation (`0.0..=1.0`).
pub const PARAM_BASS_COMP: &str = "bass_comp";

/// Maximum base-rate frames processed per stack chunk (supports up to `8x` = `2048` oversampled samples on stack).
pub const MAX_OVERSAMPLE_CHUNK: usize = 256;
/// Maximum oversampled buffer length for a single chunk at `8x` (`256 * 8 = 2048`).
const MAX_OS_BUFFER_LEN: usize = MAX_OVERSAMPLE_CHUNK * 8;
/// Maximum cascade stages for `8x` oversampling (`2^3 = 8`).
const MAX_OVERSAMPLE_STAGES: usize = 3;
/// Pre-allocated channel count for real-time zero-allocation processing.
const DEFAULT_PREALLOC_CHANNELS: usize = 8;
/// Default parameter smoothing time constant in seconds (`12.0 ms`).
pub const DEFAULT_SMOOTH_TIME_SECS: f32 = 0.012;
/// Minimum cutoff frequency in Hz.
pub const MIN_ZDF_CUTOFF_HZ: f32 = 20.0;
/// Maximum cutoff frequency in Hz.
pub const MAX_ZDF_CUTOFF_HZ: f32 = 20_000.0;
/// Cutoff threshold in Hz above which a low-resonance, zero-drive `SvfLowpass` smoothly blends into wide-open passthrough.
const WIDE_OPEN_BLEND_START_HZ: f32 = 18_000.0;
/// Frequency span in Hz over which the wide-open blend ramps from `0.0` (`18 kHz`) to `1.0` (`20 kHz`).
const WIDE_OPEN_BLEND_SPAN_HZ: f32 = 2_000.0;
/// Nonlinear state-dependent damping scale for high-resonance SVF self-oscillation stability.
const SVF_NL_DAMP_SCALE: f32 = 0.45;

/// Type of Zero-Delay Feedback (ZDF) Filter topology.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ZdfFilterType {
    /// 2-pole Cytomic TPT State Variable Filter (Low-Pass).
    #[default]
    SvfLowpass = 0,
    /// 2-pole Cytomic TPT State Variable Filter (High-Pass).
    SvfHighpass = 1,
    /// 2-pole Cytomic TPT State Variable Filter (Band-Pass).
    SvfBandpass = 2,
    /// 2-pole Cytomic TPT State Variable Filter (Notch / Band-Reject).
    SvfNotch = 3,
    /// 2-pole (-12 dB/oct) implicit TPT Moog transistor ladder tap.
    Ladder12dB = 4,
    /// 4-pole (-24 dB/oct) implicit TPT Moog transistor ladder with Newton-Raphson solver.
    Ladder24dB = 5,
    /// 2-pole Korg-35 (MS-20) Sallen-Key Low-Pass with anti-parallel diode feedback clipper.
    Korg35 = 6,
    /// 2-pole Korg-35 (MS-20) Sallen-Key High-Pass with resonant low-end bump.
    Korg35Hp = 7,
    /// 4-stage coupled TPT Diode Ladder (TB-303 / VCS3) with inter-stage loading and asymmetric diodes.
    DiodeLadder = 8,
    /// Continuous multimode morphing TPT State Variable Filter (`LP -> BP -> HP -> Notch`).
    SvfMorph = 9,
}

#[expect(
    non_upper_case_globals,
    reason = "CamelCase associated constants provide backward-compatible enum variant aliases"
)]
impl ZdfFilterType {
    /// Alias for [`ZdfFilterType::SvfLowpass`].
    pub const SvfLp: Self = Self::SvfLowpass;
    /// Alias for [`ZdfFilterType::SvfHighpass`].
    pub const SvfHp: Self = Self::SvfHighpass;
    /// Alias for [`ZdfFilterType::SvfBandpass`].
    pub const SvfBp: Self = Self::SvfBandpass;
    /// Alias for [`ZdfFilterType::Ladder12dB`].
    pub const Ladder2P: Self = Self::Ladder12dB;
    /// Alias for [`ZdfFilterType::Ladder24dB`].
    pub const Ladder4P: Self = Self::Ladder24dB;
    /// Alias for [`ZdfFilterType::Korg35`].
    pub const Korg35Lp: Self = Self::Korg35;
}

/// Self-contained per-channel filter and oversampling state (zero internal heap pointers).
#[derive(Debug, Clone, Copy)]
struct ZdfChannelState {
    svf_s1: f32,
    svf_s2: f32,
    ladder: ZdfLadderKernel,
    korg35: Korg35Kernel,
    diode: DiodeLadderKernel,
    upsamplers: [Upsampler; MAX_OVERSAMPLE_STAGES],
    downsamplers: [Downsampler; MAX_OVERSAMPLE_STAGES],
}

impl Default for ZdfChannelState {
    fn default() -> Self {
        Self::new(OversampleMode::MinimumPhaseIir)
    }
}

impl ZdfChannelState {
    const fn new(mode: OversampleMode) -> Self {
        Self {
            svf_s1: 0.0,
            svf_s2: 0.0,
            ladder: ZdfLadderKernel::new(),
            korg35: Korg35Kernel::new(),
            diode: DiodeLadderKernel::new(),
            upsamplers: [Upsampler::new_with_mode(mode); MAX_OVERSAMPLE_STAGES],
            downsamplers: [Downsampler::new_with_mode(mode); MAX_OVERSAMPLE_STAGES],
        }
    }

    const fn reset(&mut self) {
        self.svf_s1 = 0.0;
        self.svf_s2 = 0.0;
        self.ladder.reset();
        self.korg35.reset();
        self.diode.reset();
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

/// Cached per-sample filter coefficients across all supported ZDF topologies.
#[derive(Debug, Clone, Copy)]
struct CachedZdfCoeffs {
    last_fc: f32,
    last_res: f32,
    last_drive_gain: f32,
    svf_g: f32,
    svf_k: f32,
    svf_inv_den: f32,
    ladder: ZdfLadderCoeffs,
    korg35: Korg35Coeffs,
    diode: DiodeLadderCoeffs,
    wide_open_blend: f32,
}

impl CachedZdfCoeffs {
    fn compute(
        filter_type: ZdfFilterType,
        fc: f32,
        res: f32,
        drive_gain: f32,
        bass_comp: f32,
        eff_sr: f32,
    ) -> Self {
        let wide_open_blend = if filter_type == ZdfFilterType::SvfLowpass
            && fc > WIDE_OPEN_BLEND_START_HZ
            && res <= 0.08
            && (drive_gain - 1.0).abs() <= 0.001
        {
            let t_fc = ((fc - WIDE_OPEN_BLEND_START_HZ) / WIDE_OPEN_BLEND_SPAN_HZ).clamp(0.0, 1.0);
            let s_fc = t_fc * t_fc * (3.0 - 2.0 * t_fc);
            let t_res = (1.0 - res.max(0.0) / 0.08).clamp(0.0, 1.0);
            let s_res = t_res * t_res * (3.0 - 2.0 * t_res);
            s_fc * s_res
        } else {
            0.0
        };

        let norm_fc = (fc / eff_sr).clamp(1e-5, 0.49);
        let svf_g = crate::fast_math::fast_tan(PI * norm_fc);
        let svf_k = (2.0 - 1.96 * res.clamp(0.0, 1.0)).clamp(0.02, 2.0);
        let svf_inv_den = 1.0 / (1.0 + svf_g * (svf_g + svf_k));

        let ladder = match filter_type {
            ZdfFilterType::Ladder12dB | ZdfFilterType::Ladder24dB => {
                ZdfLadderCoeffs::from_normalized_resonance(fc, res, drive_gain, bass_comp, eff_sr)
            }
            _ => ZdfLadderCoeffs::default(),
        };
        let korg35 = match filter_type {
            ZdfFilterType::Korg35 | ZdfFilterType::Korg35Hp => {
                Korg35Coeffs::from_normalized_resonance(fc, res, drive_gain, eff_sr)
            }
            _ => Korg35Coeffs::default(),
        };
        let diode = if filter_type == ZdfFilterType::DiodeLadder {
            DiodeLadderCoeffs::from_normalized_resonance(fc, res, drive_gain, bass_comp, eff_sr)
        } else {
            DiodeLadderCoeffs::default()
        };

        Self {
            last_fc: fc,
            last_res: res,
            last_drive_gain: drive_gain,
            svf_g,
            svf_k,
            svf_inv_den,
            ladder,
            korg35,
            diode,
            wide_open_blend,
        }
    }

    #[inline(always)]
    fn update_if_needed(
        &mut self,
        filter_type: ZdfFilterType,
        fc: f32,
        res: f32,
        drive_gain: f32,
        bass_comp: f32,
        eff_sr: f32,
    ) {
        if (fc - self.last_fc).abs() >= 1e-4
            || (res - self.last_res).abs() >= 1e-5
            || (drive_gain - self.last_drive_gain).abs() >= 1e-5
        {
            *self = Self::compute(filter_type, fc, res, drive_gain, bass_comp, eff_sr);
        }
    }
}

/// Oversampled Zero-Delay Feedback (TPT implicit solving) SVF, Moog Ladder, Korg-35 & Diode Ladder Node.
#[derive(Debug)]
pub struct ZdfFilterNode {
    pub filter_type: ZdfFilterType,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive_db: f32,
    pub morph: f32,
    pub bass_comp: f32,
    pub oversample_factor: usize,
    pub oversample_mode: OversampleMode,
    pub cutoff_smoother: ParameterSmoother,
    pub resonance_smoother: ParameterSmoother,
    pub drive_smoother: ParameterSmoother,
    pub morph_smoother: ParameterSmoother,
    smoothers_initialized: bool,
    states: Vec<ZdfChannelState>,
}

impl Default for ZdfFilterNode {
    fn default() -> Self {
        Self {
            filter_type: ZdfFilterType::SvfLowpass,
            cutoff: 1000.0,
            resonance: 0.0,
            drive_db: 0.0,
            morph: 0.0,
            bass_comp: DEFAULT_BASS_COMP,
            oversample_factor: 1,
            oversample_mode: OversampleMode::MinimumPhaseIir,
            cutoff_smoother: ParameterSmoother::new_with_time_constant(
                1000.0,
                DEFAULT_SMOOTH_TIME_SECS,
                48_000.0,
            ),
            resonance_smoother: ParameterSmoother::new_with_time_constant(
                0.0,
                DEFAULT_SMOOTH_TIME_SECS,
                48_000.0,
            ),
            drive_smoother: ParameterSmoother::new_with_time_constant(
                0.0,
                DEFAULT_SMOOTH_TIME_SECS,
                48_000.0,
            ),
            morph_smoother: ParameterSmoother::new_with_time_constant(
                0.0,
                DEFAULT_SMOOTH_TIME_SECS,
                48_000.0,
            ),
            smoothers_initialized: false,
            states: vec![
                ZdfChannelState::new(OversampleMode::MinimumPhaseIir);
                DEFAULT_PREALLOC_CHANNELS
            ],
        }
    }
}

impl ZdfFilterNode {
    /// Documentation path for module registry and doc integrity checks.
    pub const NODE_DOC: &'static str = "docs/modules/zdf_filter.md";

    /// Creates a new `ZdfFilterNode` with the specified [`ZdfFilterType`] and pre-allocated RT state.
    #[must_use]
    pub fn new(filter_type: ZdfFilterType) -> Self {
        Self {
            filter_type,
            ..Self::default()
        }
    }

    /// Returns the primary two integrator states `(s1, s2)` for `channel` across any active topology.
    #[must_use]
    pub fn integrator_states(&self, channel: usize) -> (f32, f32) {
        let Some(st) = self.states.get(channel) else {
            return (0.0, 0.0);
        };
        match self.filter_type {
            ZdfFilterType::Ladder12dB | ZdfFilterType::Ladder24dB => (st.ladder.s1, st.ladder.s2),
            ZdfFilterType::Korg35 | ZdfFilterType::Korg35Hp => (st.korg35.s1, st.korg35.s2),
            ZdfFilterType::DiodeLadder => (st.diode.s1, st.diode.s2),
            _ => (st.svf_s1, st.svf_s2),
        }
    }

    /// Applies a [`ZdfFilterState`] snapshot to this node.
    pub fn set_state(&mut self, state: &ZdfFilterState) {
        self.cutoff = state.cutoff.clamp(MIN_ZDF_CUTOFF_HZ, MAX_ZDF_CUTOFF_HZ);
        self.resonance = state.resonance.clamp(0.0, 1.0);
        self.drive_db = state.drive.clamp(0.0, 36.0);
        self.morph = state.morph.clamp(0.0, 1.0);
        self.bass_comp = state.bass_comp.clamp(0.0, 1.0);
        self.set_parameter("filter_type", DataValue::Control(state.filter_type));
        self.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(state.oversample));
        self.set_parameter(
            PARAM_OVERSAMPLE_MODE,
            DataValue::Control(state.oversample_mode),
        );
    }

    /// Returns a [`ZdfFilterState`] snapshot of the current node parameters.
    #[must_use]
    pub const fn get_state(&self) -> ZdfFilterState {
        ZdfFilterState {
            cutoff: self.cutoff,
            resonance: self.resonance,
            drive: self.drive_db,
            morph: self.morph,
            filter_type: match self.filter_type {
                ZdfFilterType::SvfLowpass => 0.0,
                ZdfFilterType::SvfHighpass => 1.0,
                ZdfFilterType::SvfBandpass => 2.0,
                ZdfFilterType::SvfNotch => 3.0,
                ZdfFilterType::Ladder12dB => 4.0,
                ZdfFilterType::Ladder24dB => 5.0,
                ZdfFilterType::Korg35 => 6.0,
                ZdfFilterType::Korg35Hp => 7.0,
                ZdfFilterType::DiodeLadder => 8.0,
                ZdfFilterType::SvfMorph => 9.0,
            },
            oversample: self.oversample_factor as f32,
            oversample_mode: self.oversample_mode as u8 as f32,
            bass_comp: self.bass_comp,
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
                .resize(channels, ZdfChannelState::new(self.oversample_mode));
        }
        for state in &mut self.states[..channels] {
            state.set_oversample_mode(self.oversample_mode);
        }
    }

    #[inline(always)]
    fn process_sample_svf(
        state: &mut ZdfChannelState,
        input: f32,
        g: f32,
        k: f32,
        inv_den: f32,
        drive_gain: f32,
    ) -> (f32, f32, f32, f32) {
        if !state.svf_s1.is_finite() {
            state.svf_s1 = 0.0;
        }
        if !state.svf_s2.is_finite() {
            state.svf_s2 = 0.0;
        }
        let input = if input.is_finite() { input } else { 0.0 };
        let x = if (drive_gain - 1.0).abs() > 1e-3 {
            ladder_tanh(input * drive_gain)
        } else {
            input
        };

        let (k_eff, inv_den_nl) = if k < 1.0 {
            let k_nl = k + (1.0 - k) * SVF_NL_DAMP_SCALE * state.svf_s1 * state.svf_s1;
            (k_nl, 1.0 / (1.0 + g * (g + k_nl)))
        } else {
            (k, inv_den)
        };
        let hp = (x - (g + k_eff) * state.svf_s1 - state.svf_s2) * inv_den_nl;
        let v1 = g * hp;
        let bp = v1 + state.svf_s1;
        let v2 = g * bp;
        let lp = v2 + state.svf_s2;

        state.svf_s1 = flush_denormal(bp + v1);
        state.svf_s2 = flush_denormal(lp + v2);

        let notch = x - k * bp;
        (lp, bp, hp, notch)
    }

    #[inline(always)]
    fn process_one_sample(
        filter_type: ZdfFilterType,
        morph: f32,
        state: &mut ZdfChannelState,
        s_in: f32,
        coeffs: &CachedZdfCoeffs,
    ) -> f32 {
        let (g, k, inv_den, drv) = (
            coeffs.svf_g,
            coeffs.svf_k,
            coeffs.svf_inv_den,
            coeffs.last_drive_gain,
        );
        match filter_type {
            ZdfFilterType::SvfLowpass => {
                let lp = Self::process_sample_svf(state, s_in, g, k, inv_den, drv).0;
                if coeffs.wide_open_blend > 0.0 {
                    lp * (1.0 - coeffs.wide_open_blend) + s_in * coeffs.wide_open_blend
                } else {
                    lp
                }
            }
            ZdfFilterType::SvfHighpass => {
                Self::process_sample_svf(state, s_in, g, k, inv_den, drv).2
            }
            ZdfFilterType::SvfBandpass => {
                Self::process_sample_svf(state, s_in, g, k, inv_den, drv).1
            }
            ZdfFilterType::SvfNotch => Self::process_sample_svf(state, s_in, g, k, inv_den, drv).3,
            ZdfFilterType::SvfMorph => {
                const INV_0_33: f32 = 1.0 / 0.33;
                const INV_0_34: f32 = 1.0 / 0.34;
                let (lp, bp, hp, notch) = Self::process_sample_svf(state, s_in, g, k, inv_den, drv);
                let m = morph.clamp(0.0, 1.0);
                if m < 0.33 {
                    let t = m * INV_0_33;
                    lp * (1.0 - t) + bp * t
                } else if m < 0.66 {
                    let t = (m - 0.33) * INV_0_33;
                    bp * (1.0 - t) + hp * t
                } else {
                    let t = (m - 0.66) * INV_0_34;
                    hp * (1.0 - t) + notch * t
                }
            }
            ZdfFilterType::Ladder12dB => {
                state
                    .ladder
                    .process_sample(s_in, &coeffs.ladder, LadderMode::LowPass12)
            }
            ZdfFilterType::Ladder24dB => {
                state
                    .ladder
                    .process_sample(s_in, &coeffs.ladder, LadderMode::LowPass24)
            }
            ZdfFilterType::Korg35 => {
                state
                    .korg35
                    .process_sample(s_in, &coeffs.korg35, Korg35Mode::LowPass12)
            }
            ZdfFilterType::Korg35Hp => {
                state
                    .korg35
                    .process_sample(s_in, &coeffs.korg35, Korg35Mode::HighPass12)
            }
            ZdfFilterType::DiodeLadder => state.diode.process_sample(s_in, &coeffs.diode),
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

    fn apply_control_inputs(&mut self, inputs: &DataBatch) {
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
            self.morph = v.clamp(0.0, 1.0);
        }
        if let Some(&DataValue::Control(v)) = inputs.get(5)
            && v.is_finite()
        {
            self.set_parameter("filter_type", DataValue::Control(v));
        }
        if let Some(&DataValue::Control(v)) = inputs.get(6)
            && v.is_finite()
        {
            self.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(v));
        }
        if let Some(&DataValue::Control(v)) = inputs.get(7)
            && v.is_finite()
        {
            self.set_parameter(PARAM_OVERSAMPLE_MODE, DataValue::Control(v));
        }
        if let Some(&DataValue::Control(v)) = inputs.get(8)
            && v.is_finite()
        {
            self.bass_comp = v.clamp(0.0, 1.0);
        }
    }

    fn sync_smoothers(&mut self, base_sr: f32) {
        let sr = f64::from(base_sr);
        if self.smoothers_initialized {
            self.cutoff_smoother
                .set_alpha_from_time_constant(DEFAULT_SMOOTH_TIME_SECS, sr);
            self.resonance_smoother
                .set_alpha_from_time_constant(DEFAULT_SMOOTH_TIME_SECS, sr);
            self.drive_smoother
                .set_alpha_from_time_constant(DEFAULT_SMOOTH_TIME_SECS, sr);
            self.morph_smoother
                .set_alpha_from_time_constant(DEFAULT_SMOOTH_TIME_SECS, sr);
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
            self.drive_smoother.set_target(self.drive_db);
            self.morph_smoother.set_target(self.morph);
        } else {
            self.cutoff_smoother = ParameterSmoother::new_with_time_constant(
                self.cutoff,
                DEFAULT_SMOOTH_TIME_SECS,
                sr,
            );
            self.resonance_smoother = ParameterSmoother::new_with_time_constant(
                self.resonance,
                DEFAULT_SMOOTH_TIME_SECS,
                sr,
            );
            self.drive_smoother = ParameterSmoother::new_with_time_constant(
                self.drive_db,
                DEFAULT_SMOOTH_TIME_SECS,
                sr,
            );
            self.morph_smoother =
                ParameterSmoother::new_with_time_constant(self.morph, DEFAULT_SMOOTH_TIME_SECS, sr);
            self.smoothers_initialized = true;
        }
    }

    fn evaluate_mod_chunk(
        &mut self,
        chunk_start: usize,
        chunk_frames: usize,
        max_fc: f32,
        mod_inputs: ZdfModInputs<'_>,
        mod_chunk: &mut ZdfModChunk,
    ) {
        for i in 0..chunk_frames {
            let global_f = chunk_start + i;
            let base_fc = self
                .cutoff_smoother
                .process()
                .clamp(MIN_ZDF_CUTOFF_HZ, max_fc);
            let base_res = self.resonance_smoother.process().clamp(0.0, 1.0);
            let base_drv_db = self.drive_smoother.process().clamp(0.0, 36.0);
            mod_chunk.morph[i] = self.morph_smoother.process().clamp(0.0, 1.0);

            mod_chunk.fc_hz[i] = match Self::read_mod_sample(mod_inputs.cutoff, global_f) {
                Some(m) if m.is_finite() => {
                    if m.abs() <= 1.05 {
                        (base_fc * (m * 3.0).fast_exp2()).clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                    } else if m.abs() <= 10.0 {
                        (base_fc * m.fast_exp2()).clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                    } else {
                        m.clamp(MIN_ZDF_CUTOFF_HZ, max_fc)
                    }
                }
                _ => base_fc,
            };
            mod_chunk.res[i] = match Self::read_mod_sample(mod_inputs.resonance, global_f) {
                Some(m) if m.is_finite() => (base_res + m).clamp(0.0, 1.0),
                _ => base_res,
            };
            let drv_db = match Self::read_mod_sample(mod_inputs.drive, global_f) {
                Some(m) if m.is_finite() => (base_drv_db + m * 12.0).clamp(0.0, 36.0),
                _ => base_drv_db,
            };
            mod_chunk.drive[i] = crate::fast_math::db_to_linear(drv_db);
        }
    }

    fn process_oversampled_chunk(
        &mut self,
        raw_audio: &mut [f32],
        spec: OversampleChunkSpec,
        mod_chunk: &ZdfModChunk,
    ) {
        let filter_type = self.filter_type;
        let bass_comp = self.bass_comp;
        let os_frames = spec.chunk_frames * spec.factor;
        let mut os_buf_a = [0.0f32; MAX_OS_BUFFER_LEN];
        let mut os_buf_b = [0.0f32; MAX_OS_BUFFER_LEN];
        for ch in 0..spec.channels {
            for i in 0..spec.chunk_frames {
                os_buf_a[i] = raw_audio[(spec.chunk_start + i) * spec.channels + ch];
            }
            let state = &mut self.states[ch];
            let mut cur_len = spec.chunk_frames;
            for up in state.upsamplers.iter_mut().take(spec.stages) {
                let next_len = cur_len * 2;
                up.process_block(&os_buf_a[..cur_len], &mut os_buf_b[..next_len]);
                os_buf_a[..next_len].copy_from_slice(&os_buf_b[..next_len]);
                cur_len = next_len;
            }
            let mut cached = CachedZdfCoeffs::compute(
                filter_type,
                mod_chunk.fc_hz[0],
                mod_chunk.res[0],
                mod_chunk.drive[0],
                bass_comp,
                spec.eff_sr_hz,
            );
            for (os_idx, sample) in os_buf_a[..os_frames].iter_mut().enumerate() {
                let b = os_idx / spec.factor;
                cached.update_if_needed(
                    filter_type,
                    mod_chunk.fc_hz[b],
                    mod_chunk.res[b],
                    mod_chunk.drive[b],
                    bass_comp,
                    spec.eff_sr_hz,
                );
                *sample = Self::process_one_sample(
                    filter_type,
                    mod_chunk.morph[b],
                    state,
                    *sample,
                    &cached,
                );
            }
            cur_len = os_frames;
            for st in (0..spec.stages).rev() {
                let next_len = cur_len / 2;
                state.downsamplers[st]
                    .process_block(&os_buf_a[..cur_len], &mut os_buf_b[..next_len]);
                os_buf_a[..next_len].copy_from_slice(&os_buf_b[..next_len]);
                cur_len = next_len;
            }
            for i in 0..spec.chunk_frames {
                raw_audio[(spec.chunk_start + i) * spec.channels + ch] = os_buf_a[i];
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ZdfModInputs<'a> {
    cutoff: Option<(&'a [f32], usize)>,
    resonance: Option<(&'a [f32], usize)>,
    drive: Option<(&'a [f32], usize)>,
}

struct ZdfModChunk {
    fc_hz: [f32; MAX_OVERSAMPLE_CHUNK],
    res: [f32; MAX_OVERSAMPLE_CHUNK],
    drive: [f32; MAX_OVERSAMPLE_CHUNK],
    morph: [f32; MAX_OVERSAMPLE_CHUNK],
}

#[derive(Clone, Copy)]
struct OversampleChunkSpec {
    channels: usize,
    chunk_start: usize,
    chunk_frames: usize,
    factor: usize,
    stages: usize,
    eff_sr_hz: f32,
}

impl GraphNode for ZdfFilterNode {
    impl_graph_node_as_any!(ZdfFilterNode);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("Zero-Delay Feedback Filter"),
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
                    "morph",
                    vec![DataType::Control],
                    PortType::Optional,
                    "SVF Morph Position (0.0..1.0)",
                ),
                PortDefinition::new(
                    "filter_type",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Filter Topology (0=SVF LP, 1=SVF HP, 2=SVF BP, 3=SVF Notch, 4=Ladder 12dB, 5=Ladder 24dB, 6=Sallen-Key LP, 7=Sallen-Key HP, 8=Diode Ladder, 9=SVF Morph)",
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
                PortDefinition::new(
                    "bass_comp",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Passband Bass Compensation (0.0..1.0)",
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
            && let Some(state) = payload.as_any().downcast_ref::<ZdfFilterState>()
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
        self.apply_control_inputs(&inputs);
        let drive_mod_audio = Self::take_mod_buffer(&mut inputs, 3, pool);
        let res_mod_audio = Self::take_mod_buffer(&mut inputs, 2, pool);
        let cutoff_mod_audio = Self::take_mod_buffer(&mut inputs, 1, pool);
        let mut audio_in = match inputs.take_audio(0, pool) {
            Some(a) => a,
            None => pool.get_audio_buffer_zeroed(frames, 2),
        };

        let channels = audio_in.channels();
        if channels > 0 && frames > 0 {
            self.ensure_states(channels);
            let base_sr = (ctx.sample_rate as f32).max(1.0);
            self.sync_smoothers(base_sr);

            let (factor, stages) = match self.oversample_factor {
                2 => (2, 1),
                4 => (4, 2),
                8 => (8, 3),
                _ => (1, 0),
            };
            let eff_sr = base_sr * (factor as f32);
            let max_fc = (eff_sr * 0.49).min(MAX_ZDF_CUTOFF_HZ);
            audio_in.bake_gain();

            let mod_inputs = ZdfModInputs {
                cutoff: cutoff_mod_audio
                    .as_ref()
                    .map(|b| (b.as_raw(), b.channels())),
                resonance: res_mod_audio.as_ref().map(|b| (b.as_raw(), b.channels())),
                drive: drive_mod_audio.as_ref().map(|b| (b.as_raw(), b.channels())),
            };
            let raw_audio = audio_in.as_raw_mut();
            let filter_type = self.filter_type;
            let bass_comp = self.bass_comp;

            let mut chunk_start = 0usize;
            let mut mod_chunk = ZdfModChunk {
                fc_hz: [0.0f32; MAX_OVERSAMPLE_CHUNK],
                res: [0.0f32; MAX_OVERSAMPLE_CHUNK],
                drive: [0.0f32; MAX_OVERSAMPLE_CHUNK],
                morph: [0.0f32; MAX_OVERSAMPLE_CHUNK],
            };

            while chunk_start < frames {
                let chunk_frames = (frames - chunk_start).min(MAX_OVERSAMPLE_CHUNK);
                self.evaluate_mod_chunk(
                    chunk_start,
                    chunk_frames,
                    max_fc,
                    mod_inputs,
                    &mut mod_chunk,
                );
                if stages == 0 {
                    let mut cached = CachedZdfCoeffs::compute(
                        filter_type,
                        mod_chunk.fc_hz[0],
                        mod_chunk.res[0],
                        mod_chunk.drive[0],
                        bass_comp,
                        eff_sr,
                    );
                    for i in 0..chunk_frames {
                        cached.update_if_needed(
                            filter_type,
                            mod_chunk.fc_hz[i],
                            mod_chunk.res[i],
                            mod_chunk.drive[i],
                            bass_comp,
                            eff_sr,
                        );
                        let base_idx = (chunk_start + i) * channels;
                        for ch in 0..channels {
                            let s_in = raw_audio[base_idx + ch];
                            raw_audio[base_idx + ch] = Self::process_one_sample(
                                filter_type,
                                mod_chunk.morph[i],
                                &mut self.states[ch],
                                s_in,
                                &cached,
                            );
                        }
                    }
                } else {
                    let spec = OversampleChunkSpec {
                        channels,
                        chunk_start,
                        chunk_frames,
                        factor,
                        stages,
                        eff_sr_hz: eff_sr,
                    };
                    self.process_oversampled_chunk(raw_audio, spec, &mod_chunk);
                }
                chunk_start += chunk_frames;
            }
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
            val.recycle(pool);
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
                PARAM_CUTOFF | "freq" | "frequency" | "fc" => {
                    self.cutoff = v.clamp(MIN_ZDF_CUTOFF_HZ, MAX_ZDF_CUTOFF_HZ);
                }
                PARAM_RESONANCE | "res" | "q" | "filter_res" | "filter_resonance" => {
                    self.resonance = v.clamp(0.0, 1.0);
                }
                PARAM_DRIVE | "saturation" | "gain" => self.drive_db = v.clamp(0.0, 36.0),
                PARAM_MORPH | "position" | "shape" => self.morph = v.clamp(0.0, 1.0),
                PARAM_BASS_COMP | "compensation" | "bass" => self.bass_comp = v.clamp(0.0, 1.0),
                "filter_type" | "type" | "mode" => {
                    self.filter_type = match MissingFloatExt::round(v) as i32 {
                        1 => ZdfFilterType::SvfHighpass,
                        2 => ZdfFilterType::SvfBandpass,
                        3 => ZdfFilterType::SvfNotch,
                        4 => ZdfFilterType::Ladder12dB,
                        5 => ZdfFilterType::Ladder24dB,
                        6 => ZdfFilterType::Korg35,
                        7 => ZdfFilterType::Korg35Hp,
                        8 => ZdfFilterType::DiodeLadder,
                        9 => ZdfFilterType::SvfMorph,
                        _ => ZdfFilterType::SvfLowpass,
                    };
                }
                PARAM_OVERSAMPLE | "os" => {
                    self.oversample_factor = match libm::roundf(v.clamp(1.0, 8.0)) as usize {
                        0 | 1 => 1,
                        2 | 3 => 2,
                        4..=6 => 4,
                        _ => 8,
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
            PARAM_CUTOFF | "freq" | "frequency" | "fc" => Some(DataValue::Control(self.cutoff)),
            PARAM_RESONANCE | "res" | "q" | "filter_res" | "filter_resonance" => {
                Some(DataValue::Control(self.resonance))
            }
            PARAM_DRIVE | "saturation" | "gain" => Some(DataValue::Control(self.drive_db)),
            PARAM_MORPH | "position" | "shape" => Some(DataValue::Control(self.morph)),
            PARAM_BASS_COMP | "compensation" | "bass" => Some(DataValue::Control(self.bass_comp)),
            "filter_type" | "type" | "mode" => Some(DataValue::Control(match self.filter_type {
                ZdfFilterType::SvfLowpass => 0.0,
                ZdfFilterType::SvfHighpass => 1.0,
                ZdfFilterType::SvfBandpass => 2.0,
                ZdfFilterType::SvfNotch => 3.0,
                ZdfFilterType::Ladder12dB => 4.0,
                ZdfFilterType::Ladder24dB => 5.0,
                ZdfFilterType::Korg35 => 6.0,
                ZdfFilterType::Korg35Hp => 7.0,
                ZdfFilterType::DiodeLadder => 8.0,
                ZdfFilterType::SvfMorph => 9.0,
            })),
            PARAM_OVERSAMPLE | "os" => Some(DataValue::Control(self.oversample_factor as f32)),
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
            ParameterDefinition::new(PARAM_MORPH, "Morph Position", 0.0, 1.0, 0.0),
            ParameterDefinition::new_enum(
                "filter_type",
                "Filter Topology",
                vec![
                    "lp",
                    "hp",
                    "bp",
                    "notch",
                    "ladder_2p",
                    "ladder_4p",
                    "sallen_key_lp",
                    "sallen_key_hp",
                    "diode_lp",
                    "svf_morph",
                ]
                .into_iter()
                .map(String::from)
                .collect(),
                0,
            ),
            ParameterDefinition::new_int(PARAM_OVERSAMPLE, "Oversampling Factor", 1.0, 8.0, 1.0),
            ParameterDefinition::new_enum(
                PARAM_OVERSAMPLE_MODE,
                "Oversampling Mode",
                vec![String::from("minimum_phase"), String::from("linear_phase")],
                0,
            ),
            ParameterDefinition::new(
                PARAM_BASS_COMP,
                "Bass Compensation",
                0.0,
                1.0,
                DEFAULT_BASS_COMP,
            ),
        ]
    }
}

/// Serializable state snapshot for [`ZdfFilterNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZdfFilterState {
    /// Cutoff frequency in Hz (`10.0..=20000.0`).
    pub cutoff: f32,
    /// Normalized resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Pre-saturation drive in dB (`0.0..=36.0`).
    pub drive: f32,
    /// Continuous SVF morph position (`0.0..=1.0`).
    pub morph: f32,
    /// Filter topology index (`0.0..=9.0`).
    pub filter_type: f32,
    /// Oversampling factor (`1.0, 2.0, 4.0, 8.0`).
    pub oversample: f32,
    /// Oversampling phase mode (`0.0 = MinimumPhaseIir, 1.0 = LinearPhaseFir`).
    pub oversample_mode: f32,
    /// Passband bass compensation (`0.0..=1.0`).
    pub bass_comp: f32,
}

impl Default for ZdfFilterState {
    fn default() -> Self {
        Self {
            cutoff: 1000.0,
            resonance: 0.0,
            drive: 0.0,
            morph: 0.0,
            filter_type: 0.0,
            oversample: 1.0,
            oversample_mode: 0.0,
            bass_comp: DEFAULT_BASS_COMP,
        }
    }
}

crate::impl_node_state!(
    ZdfFilterState,
    "Zdf Filter",
    params {
        cutoff,
        resonance,
        drive,
        morph,
        filter_type,
        oversample,
        oversample_mode,
        bass_comp
    }
);

/// Dedicated Korg-35 (MS-20) 2-pole Sallen-Key filter module.
pub use super::sallen_key::{self, Ms20Filter, SallenKeyMode, SallenKeyNode, SallenKeyState};

#[cfg(test)]
mod tests;
