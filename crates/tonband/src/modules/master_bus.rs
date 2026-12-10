//! Default mastering chain and loudness/true-peak stage.
//!
//! Chain: `SpectralBalancer -> EQ -> Exciter -> MonoMaker -> Compressor(+SC) ->
//! LoudnessNormalizer -> Limiter -> DcBlocker -> TruePeakMaximizer -> Metering`.
//!
//! Zero-config default behavior (`MasterBusPreset::Default`, `preset = 0.0`):
//! - **Spectrally neutral**: flat `0.0 dB` across all four EQ bands, with `SpectralBalancer`,
//!   `Exciter`, and `LoudnessNormalizer` bypassed (`balance_off = 1.0`, `exciter_off = 1.0`,
//!   `loudness_off = 1.0`) so calibrated instrument spectra and quiet intros/breakdowns/fadeouts
//!   survive intact.
//! - **Sub-bass mono & transparent glue**: phase-coherent Linkwitz-Riley sub-bass mono below
//!   `120 Hz` (`mono_width = 1.0`) plus gentle `1.5:1 @ -14.0 dB` glue compression (`25 ms / 160 ms`,
//!   `6.0 dB` soft knee, `0.0 dB` makeup, `110 Hz` sidechain HPF).
//! - **Streaming-safe true-peak ceiling**: unified `-1.2 dB` limiter / `-1.2 dBTP` 4× true-peak
//!   ceiling (`maximizer_drive = 0.0 dB`), keeping delivered output strictly `<= -1.0 dBTP`.
//! - **Opt-in genre contours**: `#club` (`1`), `#warm` (`2`), `#dynamic` (`3`), `#cinematic` (`4`),
//!   and `#transparent` (`5`) remain selectable via `preset:` / `style:`, and individual parameters
//!   (`eq_high_gain`, `exciter_off`, `loudness_off`, `loudness_target`, etc.) override cleanly.

use alloc::{boxed::Box, vec, vec::Vec};

use super::{
    compressor::CompressorNode,
    eq::EqNode,
    limiter::LimiterNode,
    loudness_normalizer::{LoudnessNormalizerNode, MAKEUP_MAX_DB_DEFAULT, TARGET_LUFS_DEFAULT},
    metering::{CorrelationMeterNode, LufsMeterNode, SpectrumAnalyzerNode},
    spectral_balancer::SpectralBalancerNode,
    true_peak_maximizer::{MAXIMIZER_DEFAULT_DRIVE_DB, TruePeakMaximizerNode},
};
use crate::graph::{
    AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition,
    ParameterDefinition, PortDefinition, ProcessContext,
};

// Transparent zero-config MasterBus defaults (spectrally flat, coloration/auto-gain stages off).
const DEFAULT_MASTER_PRESET_ID: f32 = 0.0;
const UNIT_MIN: f32 = 0.0;
const UNIT_MAX: f32 = 1.0;
const EQ_MIN_FREQ_HZ: f32 = 20.0;
const EQ_MAX_FREQ_HZ: f32 = 20_000.0;
const LIMITER_MIN_RELEASE_MS: f32 = 1.0;
const LIMITER_MAX_RELEASE_MS: f32 = 1_000.0;
const MAXIMIZER_MAX_DRIVE_DB: f32 = 24.0;
const MAXIMIZER_MIN_CEILING_DB: f32 = -24.0;
const LOUDNESS_MIN_TARGET_LUFS: f32 = -24.0;
const LOUDNESS_MAX_RANGE_DB: f32 = 48.0;
const BALANCE_LOW_MIN_FRAC: f32 = 0.3;
const BALANCE_MUD_MIN_FRAC: f32 = 0.1;
const BALANCE_HIGH_MAX_FRAC: f32 = 0.3;

/// Returns `true` when a `0..=1` bypass flag (clamped to its listed range) keeps the stage active.
#[inline]
#[must_use]
const fn is_stage_enabled(flag: f32) -> bool {
    flag.clamp(UNIT_MIN, UNIT_MAX) == MASTER_STAGE_ENABLED
}
const EXCITER_MIN_FREQ_HZ: f32 = 800.0;
const EXCITER_MAX_FREQ_HZ: f32 = 12_000.0;
const MONO_MIN_CROSSOVER_HZ: f32 = 20.0;
const MONO_MAX_CROSSOVER_HZ: f32 = 500.0;
const MONO_MAX_WIDTH: f32 = 2.0;

const MASTER_EQ_LOW_FREQ: f32 = 90.0;
const MASTER_EQ_LOW_GAIN: f32 = TRANSPARENT_EQ_GAIN_DB;
const MASTER_EQ_PEAK1_FREQ: f32 = 320.0;
const MASTER_EQ_PEAK1_GAIN: f32 = TRANSPARENT_EQ_GAIN_DB;
const MASTER_EQ_PEAK1_Q: f32 = 1.0;
const MASTER_EQ_PEAK2_FREQ: f32 = 4000.0;
const MASTER_EQ_PEAK2_GAIN: f32 = TRANSPARENT_EQ_GAIN_DB;
const MASTER_EQ_PEAK2_Q: f32 = 0.9;
const MASTER_EQ_HIGH_FREQ: f32 = 6800.0;
const MASTER_EQ_HIGH_GAIN: f32 = TRANSPARENT_EQ_GAIN_DB;

const MASTER_COMP_THRESH: f32 = TRANSPARENT_COMP_THRESH_DB;
const MASTER_COMP_RATIO: f32 = TRANSPARENT_COMP_RATIO;
const MASTER_COMP_ATTACK: f32 = TRANSPARENT_COMP_ATTACK_MS;
const MASTER_COMP_RELEASE: f32 = TRANSPARENT_COMP_RELEASE_MS;
const MASTER_COMP_MAKEUP: f32 = TRANSPARENT_COMP_MAKEUP_DB;
const MASTER_COMP_KNEE: f32 = TRANSPARENT_COMP_KNEE_DB;
const MASTER_COMP_SC_HPF: f32 = TRANSPARENT_COMP_SC_HPF_HZ;

const MASTER_LIMITER_CEILING: f32 = TRANSPARENT_CEILING_DB;
const MASTER_LIMITER_RELEASE: f32 = 120.0;
const MASTER_LIMITER_OVERSAMPLE: f32 = 1.0;
const MASTER_MAXIMIZER_CEILING_DBTP: f32 = TRANSPARENT_CEILING_DB;
const MASTER_MONO_CROSSOVER_HZ: f32 = TRANSPARENT_MONO_CROSSOVER_HZ;
const MASTER_MONO_AMOUNT: f32 = TRANSPARENT_MONO_AMOUNT;
const MASTER_MONO_WIDTH: f32 = TRANSPARENT_MONO_WIDTH;
const MASTER_EXCITER_FREQ_HZ: f32 = 3_800.0;
const MASTER_EXCITER_DRIVE: f32 = 0.22;
const MASTER_EXCITER_MIX: f32 = 0.08;
const MASTER_STAGE_ENABLED: f32 = 0.0;
const MASTER_STAGE_BYPASSED: f32 = 1.0;
/// Sample-rate-invariant compressor makeup smoothing time constant in seconds (`5 ms`).
const MAKEUP_SMOOTH_TIME_SECS: f32 = 0.005;

/// Cutoff frequency (Hz) of the first-order DC-blocking high-pass (~3.8 Hz, pole ~0.9995 @ 48 kHz).
const DC_BLOCK_CUTOFF_HZ: f32 = 3.8;

/// Bitmask decimating spectrum FFT visualization updates to once every 4 blocks (~42 ms @ 48 kHz).
const SPECTRUM_DECIMATION_MASK: u8 = 3;

/// First-order DC blocker with per-channel state and cached sample-rate pole.
#[derive(Debug)]
struct DcBlocker {
    /// Previous input sample per channel (`x[n-1]`).
    x_prev: [f32; crate::buffer_pool::MAX_CHANNELS],
    /// Previous output sample per channel (`y[n-1]`).
    y_prev: [f32; crate::buffer_pool::MAX_CHANNELS],
    /// Last active channel count.
    channels: usize,
    /// Sample rate at which `dc_pole` was last computed.
    cached_sample_rate: f32,
    /// Cached one-pole coefficient `exp(-TAU * DC_BLOCK_CUTOFF_HZ / sample_rate)`.
    dc_pole: f32,
}

impl Default for DcBlocker {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            x_prev: [0.0; crate::buffer_pool::MAX_CHANNELS],
            y_prev: [0.0; crate::buffer_pool::MAX_CHANNELS],
            channels: 0,
            cached_sample_rate: default_sr,
            dc_pole: libm::expf(-core::f32::consts::TAU * DC_BLOCK_CUTOFF_HZ / default_sr),
        }
    }
}

impl DcBlocker {
    /// Ensures per-channel state is initialized for `channels`, resetting on channel-count change.
    fn ensure(&mut self, channels: usize) {
        let clamped = channels.min(crate::buffer_pool::MAX_CHANNELS);
        if self.channels != clamped {
            self.x_prev.fill(0.0);
            self.y_prev.fill(0.0);
            self.channels = clamped;
        }
    }

    #[inline]
    fn update_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if (sr - self.cached_sample_rate).abs() > 0.5 {
            self.cached_sample_rate = sr;
            self.dc_pole = libm::expf(-core::f32::consts::TAU * DC_BLOCK_CUTOFF_HZ / sr);
        }
    }

    /// Applies the DC blocker in place to an interleaved `[frame][channel]` buffer.
    fn process_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        if channels == 0 || frames == 0 {
            return;
        }
        self.ensure(channels);
        self.update_sample_rate(sample_rate);
        let dc_pole = self.dc_pole;

        if channels == 2 && raw.len() >= frames * 2 {
            let mut x_l = self.x_prev[0];
            let mut y_l = self.y_prev[0];
            let mut x_r = self.x_prev[1];
            let mut y_r = self.y_prev[1];
            for pair in raw[..frames * 2].as_chunks_mut::<2>().0 {
                let in_l = pair[0];
                let out_l = in_l - x_l + dc_pole * y_l;
                x_l = in_l;
                y_l = if out_l.is_finite() { out_l } else { 0.0 };
                pair[0] = y_l;

                let in_r = pair[1];
                let out_r = in_r - x_r + dc_pole * y_r;
                x_r = in_r;
                y_r = if out_r.is_finite() { out_r } else { 0.0 };
                pair[1] = y_r;
            }
            self.x_prev[0] = x_l;
            self.y_prev[0] = crate::dsp::zdf_ladder::flush_denormal(y_l);
            self.x_prev[1] = x_r;
            self.y_prev[1] = crate::dsp::zdf_ladder::flush_denormal(y_r);
            return;
        }

        let safe_channels = channels.min(crate::buffer_pool::MAX_CHANNELS);
        for i in 0..frames {
            for ch in 0..safe_channels {
                let idx = i * channels + ch;
                if idx >= raw.len() {
                    continue;
                }
                let x = raw[idx];
                let y = x - self.x_prev[ch] + dc_pole * self.y_prev[ch];
                self.x_prev[ch] = x;
                self.y_prev[ch] = if y.is_finite() { y } else { 0.0 };
                raw[idx] = self.y_prev[ch];
            }
        }
    }
}

/// Tracks whether individual sub-parameters (`eq_*`, `comp_*`, `limiter_*`, etc.) have been
/// explicitly set since the last `apply_preset` call so redundant `preset`/`style` hydration
/// at the unchanged preset index never clobbers explicit user/serialized overrides.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PresetOverrideState {
    #[default]
    Unmodified = 0,
    Customized = 1,
}

const PRESET_CHANGE_EPSILON: f32 = 1.0e-5;

/// `MasterBusNode` struct (`size_of <= 1,024 B` via boxed sub-nodes).
#[derive(Debug)]
pub struct MasterBusNode {
    /// Master 4-band parametric EQ.
    pub eq_node: Box<EqNode>,
    /// Relative multi-band tonal balancer.
    pub balancer_node: Box<SpectralBalancerNode>,
    /// High-frequency harmonic exciter for upper-mid presence and air sparkle.
    pub exciter_node: Box<super::exciter::ExciterNode>,
    /// Sub-bass `MonoMaker` keeping stereo bass phase-coherent.
    pub mono_maker: Box<super::mono_maker::MonoMakerNode>,
    /// Genre/reference mastering preset ID (`0` = Default, `1` = Club, `2` = Warm,
    /// `3` = Dynamic, `4` = Cinematic, `5` = Transparent).
    pub preset: f32,
    /// Bus glue compressor.
    pub comp_node: Box<CompressorNode>,
    /// Look-ahead brickwall limiter.
    pub limiter_node: Box<LimiterNode>,
    /// Slow-adapting programme loudness normalizer.
    pub loudness_node: Box<LoudnessNormalizerNode>,
    /// Sub-audio DC blocker upstream of the true-peak maximizer.
    dc_blocker: DcBlocker,
    /// Final 4× true-peak ceiling stage.
    pub maximizer_node: Box<TruePeakMaximizerNode>,
    /// ITU-R BS.1770-4 LUFS telemetry meter.
    pub lufs_node: Box<LufsMeterNode>,
    /// Real-time FFT spectrum analyzer (decimated 4×).
    pub spectrum_node: Box<SpectrumAnalyzerNode>,
    /// Stereo correlation telemetry meter.
    pub correlation_node: Box<CorrelationMeterNode>,
    /// Round-robin status poll index.
    pub poll_counter: usize,
    /// Block counter decimating `spectrum_node` FFT execution to once every 4 blocks.
    spectrum_block_counter: u8,
    override_state: PresetOverrideState,
    last_mono_fc: f32,
    last_mono_sr: f32,
    fast_state: Box<fast_dsp::MasterBusFastState>,
}

impl MasterBusNode {
    /// Constructs a spectrally neutral, dynamics-preserving zero-config `MasterBusNode`
    /// (`MasterBusPreset::Default`, `preset = 0.0`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sr_f32 = (sample_rate as f32).max(1.0);
        self.dc_blocker.ensure(2);
        self.dc_blocker.update_sample_rate(sr_f32);
        GraphNode::activate(&mut *self.eq_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.balancer_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.exciter_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.mono_maker, sample_rate, max_frames);
        GraphNode::activate(&mut *self.comp_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.limiter_node, sample_rate, max_frames);
        self.loudness_node.set_sample_rate(sr_f32);
        GraphNode::activate(&mut *self.loudness_node, sample_rate, max_frames);
        self.maximizer_node.activate(sr_f32, max_frames);
        GraphNode::activate(&mut *self.lufs_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.spectrum_node, sample_rate, max_frames);
        GraphNode::activate(&mut *self.correlation_node, sample_rate, max_frames);
        self.fast_state.activate(sr_f32);
    }

    /// Total look-ahead / oversampling latency across all active inner mastering stages.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let eq_lat = self.eq_node.latency_samples();
        let bal_lat = if self.balancer_node.enabled {
            self.balancer_node.latency_samples()
        } else {
            0
        };
        let exc_lat = if self.exciter_node.bypass <= 0.5 && self.exciter_node.mix > 0.0 {
            self.exciter_node.latency_samples()
        } else {
            0
        };
        let mono_lat = if self.mono_maker.enabled {
            self.mono_maker.latency_samples()
        } else {
            0
        };
        let comp_lat = self.comp_node.latency_samples();
        let loud_lat = if self.loudness_node.enabled {
            self.loudness_node.latency_samples()
        } else {
            0
        };
        let lim_lat = self.limiter_node.latency_samples();
        let max_lat = self.maximizer_node.latency_samples();
        eq_lat + bal_lat + exc_lat + mono_lat + comp_lat + loud_lat + lim_lat + max_lat
    }
}

impl Default for MasterBusNode {
    /// Builds a `MasterBus` with spectrally neutral, dynamics-preserving zero-config defaults
    /// (`apply_preset(0.0)`), keeping coloration and auto-gain stages bypassed until opted in.
    fn default() -> Self {
        let comp_node = CompressorNode {
            makeup_smoother: crate::dsp::ParameterSmoother::new_with_time_constant(
                MASTER_COMP_MAKEUP,
                MAKEUP_SMOOTH_TIME_SECS,
                f64::from(crate::constants::DEFAULT_SAMPLE_RATE),
            ),
            ..CompressorNode::default()
        };
        let mut limiter_node = LimiterNode::default();
        limiter_node.oversample = MASTER_LIMITER_OVERSAMPLE;

        let mut bus = Self {
            eq_node: Box::default(),
            balancer_node: Box::default(),
            exciter_node: Box::default(),
            mono_maker: Box::default(),
            preset: 0.0,
            comp_node: Box::new(comp_node),
            limiter_node: Box::new(limiter_node),
            loudness_node: Box::default(),
            dc_blocker: DcBlocker::default(),
            maximizer_node: Box::default(),
            lufs_node: Box::default(),
            spectrum_node: Box::default(),
            correlation_node: Box::default(),
            poll_counter: 0,
            spectrum_block_counter: 0,
            override_state: PresetOverrideState::Unmodified,
            last_mono_fc: -1.0,
            last_mono_sr: 0.0,
            fast_state: Box::new(fast_dsp::MasterBusFastState::new(
                crate::constants::DEFAULT_SAMPLE_RATE,
            )),
        };
        bus.apply_preset(0.0);
        bus
    }
}

impl GraphNode for MasterBusNode {
    crate::impl_graph_node_as_any!();

    fn can_cluster(&self) -> bool {
        false
    }

    fn subsystem_role(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::AudioSink
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MasterBus".into(),
            inputs: vec![
                PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    crate::graph::PortType::Mandatory,
                    "Main Mix In",
                ),
                PortDefinition::new(
                    "sidechain",
                    vec![DataType::Audio],
                    crate::graph::PortType::Optional,
                    "Comp Sidechain",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                crate::graph::PortType::Mandatory,
                "Master Out",
            )],
        }
    }

    fn parameters(&self) -> Vec<ParameterDefinition> {
        use super::spectral_balancer::{
            HIGH_MIN_FRACTION_DEFAULT as BAL_HI, LOW_MAX_FRACTION_DEFAULT as BAL_LO,
            MUD_MAX_FRACTION_DEFAULT as BAL_MUD,
        };
        let hz = |n, l, a, b, d| ParameterDefinition::new(n, l, a, b, d).with_unit("Hz");
        let db = |n, l, a, b, d| ParameterDefinition::new(n, l, a, b, d).with_unit("dB");
        let ms = |n, l, a, b, d| ParameterDefinition::new(n, l, a, b, d).with_unit("ms");
        let int = |n, l, a, b, d| ParameterDefinition::new(n, l, a, b, d).as_integer();
        let raw = ParameterDefinition::new;
        vec![
            ParameterDefinition::new(
                "preset",
                "Mastering Preset",
                DEFAULT_MASTER_PRESET_ID,
                MAX_MASTER_PRESET_ID,
                DEFAULT_MASTER_PRESET_ID,
            )
            .with_param_enum::<MasterBusPreset>(),
            hz(
                "eq_low_freq",
                "Low Freq",
                EQ_MIN_FREQ_HZ,
                EQ_MAX_FREQ_HZ,
                MASTER_EQ_LOW_FREQ,
            ),
            db("eq_low_gain", "Low Gain", -24.0, 24.0, MASTER_EQ_LOW_GAIN),
            hz(
                "eq_peak1_freq",
                "Low Mid Freq",
                EQ_MIN_FREQ_HZ,
                EQ_MAX_FREQ_HZ,
                MASTER_EQ_PEAK1_FREQ,
            ),
            db(
                "eq_peak1_gain",
                "Low Mid Gain",
                -24.0,
                24.0,
                MASTER_EQ_PEAK1_GAIN,
            ),
            raw("eq_peak1_q", "Low Mid Q", 0.1, 10.0, MASTER_EQ_PEAK1_Q),
            hz(
                "eq_peak2_freq",
                "High Mid Freq",
                EQ_MIN_FREQ_HZ,
                EQ_MAX_FREQ_HZ,
                MASTER_EQ_PEAK2_FREQ,
            ),
            db(
                "eq_peak2_gain",
                "High Mid Gain",
                -24.0,
                24.0,
                MASTER_EQ_PEAK2_GAIN,
            ),
            raw("eq_peak2_q", "High Mid Q", 0.1, 10.0, MASTER_EQ_PEAK2_Q),
            hz(
                "eq_high_freq",
                "High Freq",
                EQ_MIN_FREQ_HZ,
                EQ_MAX_FREQ_HZ,
                MASTER_EQ_HIGH_FREQ,
            ),
            db(
                "eq_high_gain",
                "High Gain",
                -24.0,
                24.0,
                MASTER_EQ_HIGH_GAIN,
            ),
            db(
                "comp_thresh",
                "Comp Threshold",
                -60.0,
                0.0,
                MASTER_COMP_THRESH,
            ),
            raw("comp_ratio", "Comp Ratio", 1.0, 20.0, MASTER_COMP_RATIO),
            ms("comp_attack", "Comp Attack", 0.1, 500.0, MASTER_COMP_ATTACK),
            ms(
                "comp_release",
                "Comp Release",
                10.0,
                2000.0,
                MASTER_COMP_RELEASE,
            ),
            db("comp_makeup", "Comp Gain", 0.0, 24.0, MASTER_COMP_MAKEUP),
            db("comp_knee", "Comp Knee", 0.0, 24.0, MASTER_COMP_KNEE),
            db(
                "limiter_ceiling",
                "Limiter Ceiling",
                -24.0,
                0.0,
                MASTER_LIMITER_CEILING,
            ),
            ms(
                "limiter_release",
                "Limiter Release",
                LIMITER_MIN_RELEASE_MS,
                LIMITER_MAX_RELEASE_MS,
                MASTER_LIMITER_RELEASE,
            ),
            raw(
                "limiter_oversample",
                "Limiter Oversampling",
                0.0,
                1.0,
                MASTER_LIMITER_OVERSAMPLE,
            ),
            db(
                "maximizer_drive",
                "Maximizer Drive",
                0.0,
                24.0,
                MAXIMIZER_DEFAULT_DRIVE_DB,
            ),
            db(
                "maximizer_ceiling",
                "Maximizer Ceiling",
                -24.0,
                0.0,
                MASTER_MAXIMIZER_CEILING_DBTP,
            ),
            raw(
                "loudness_target",
                "Loudness Target",
                -24.0,
                0.0,
                TARGET_LUFS_DEFAULT,
            )
            .with_unit("LUFS"),
            db(
                "loudness_range",
                "Loudness Max Makeup",
                0.0,
                48.0,
                MAKEUP_MAX_DB_DEFAULT,
            ),
            int(
                "loudness_off",
                "Loudness Bypass",
                0.0,
                1.0,
                MASTER_STAGE_BYPASSED,
            ),
            raw("balance_low_max", "Balance Low Ceiling", 0.3, 1.0, BAL_LO),
            raw("balance_mud_max", "Balance Mud Ceiling", 0.1, 1.0, BAL_MUD),
            raw("balance_high_min", "Balance High Floor", 0.0, 0.3, BAL_HI),
            int(
                "balance_off",
                "Balance Bypass",
                0.0,
                1.0,
                MASTER_STAGE_BYPASSED,
            ),
            hz(
                "mono_crossover",
                "Mono Crossover Freq",
                20.0,
                500.0,
                MASTER_MONO_CROSSOVER_HZ,
            ),
            raw("mono_amount", "Mono Amount", 0.0, 1.0, MASTER_MONO_AMOUNT),
            raw(
                "mono_width",
                "Mono Stereo Width",
                0.0,
                2.0,
                MASTER_MONO_WIDTH,
            ),
            int(
                "mono_off",
                "Mono Maker Bypass",
                0.0,
                1.0,
                MASTER_STAGE_ENABLED,
            ),
            hz(
                "exciter_freq",
                "Exciter Freq",
                800.0,
                12000.0,
                MASTER_EXCITER_FREQ_HZ,
            ),
            raw(
                "exciter_drive",
                "Exciter Drive",
                0.0,
                1.0,
                MASTER_EXCITER_DRIVE,
            ),
            raw("exciter_mix", "Exciter Mix", 0.0, 1.0, MASTER_EXCITER_MIX),
            int(
                "exciter_off",
                "Exciter Bypass",
                0.0,
                1.0,
                MASTER_STAGE_BYPASSED,
            ),
            hz(
                "comp_sc_hpf",
                "Comp Sidechain HPF",
                0.0,
                500.0,
                MASTER_COMP_SC_HPF,
            ),
        ]
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if value.as_control().is_some_and(|v| !v.is_finite()) {
            return;
        }
        if name == "preset" || name == "style" {
            if let Some(v) = value.as_control()
                && ((v - self.preset).abs() > PRESET_CHANGE_EPSILON
                    || self.override_state == PresetOverrideState::Unmodified)
            {
                self.apply_preset(v);
            }
            return;
        }
        if let Some(n) = name.strip_prefix("eq_") {
            self.override_state = PresetOverrideState::Customized;
            self.eq_node.set_parameter(n, value);
        } else if let Some(n) = name.strip_prefix("comp_") {
            self.override_state = PresetOverrideState::Customized;
            if n == "sc_hpf" || n == "sidechain_hpf" {
                if let Some(v) = value.as_control() {
                    self.comp_node.sidechain_hpf = v.clamp(0.0, 500.0);
                }
            } else {
                self.comp_node.set_parameter(n, value);
            }
        } else if let Some(n) = name.strip_prefix("limiter_") {
            self.override_state = PresetOverrideState::Customized;
            self.limiter_node.set_parameter(n, value);
        } else if let Some(n) = name.strip_prefix("maximizer_") {
            self.override_state = PresetOverrideState::Customized;
            if let DataValue::Control(v) = value {
                match n {
                    "drive" => {
                        self.maximizer_node.drive = v.clamp(UNIT_MIN, MAXIMIZER_MAX_DRIVE_DB);
                    }
                    "ceiling" => {
                        self.maximizer_node.ceiling = v.clamp(MAXIMIZER_MIN_CEILING_DB, UNIT_MIN);
                    }
                    _ => {}
                }
            }
        } else if let Some(n) = name.strip_prefix("loudness_") {
            self.override_state = PresetOverrideState::Customized;
            if let DataValue::Control(v) = value {
                match n {
                    // Target integrated loudness (LUFS).
                    "target" => {
                        self.loudness_node.target_lufs =
                            v.clamp(LOUDNESS_MIN_TARGET_LUFS, UNIT_MIN);
                    }
                    // Maximum upward auto-makeup (dB).
                    "range" | "max_makeup" => {
                        self.loudness_node.max_makeup_db = v.clamp(UNIT_MIN, LOUDNESS_MAX_RANGE_DB);
                    }
                    // Non-zero disables the normalizer (transparent unity passthrough).
                    "off" => self.loudness_node.enabled = is_stage_enabled(v),
                    _ => {}
                }
            }
        } else if let Some(n) = name.strip_prefix("balance_")
            && let DataValue::Control(v) = value
        {
            self.override_state = PresetOverrideState::Customized;
            match n {
                // Low-band dominance ceiling (fraction of total energy).
                "low_max" => {
                    self.balancer_node.low_max_fraction = v.clamp(BALANCE_LOW_MIN_FRAC, UNIT_MAX);
                }
                // Low-mid mud dominance ceiling (fraction of total energy).
                "mud_max" => {
                    self.balancer_node.mud_max_fraction = v.clamp(BALANCE_MUD_MIN_FRAC, UNIT_MAX);
                }
                // High-band presence floor (fraction of total energy).
                "high_min" => {
                    self.balancer_node.high_min_fraction = v.clamp(UNIT_MIN, BALANCE_HIGH_MAX_FRAC);
                }
                // Non-zero disables the balancer (transparent unity passthrough).
                "off" => self.balancer_node.enabled = is_stage_enabled(v),
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("exciter_")
            && let DataValue::Control(v) = value
        {
            self.override_state = PresetOverrideState::Customized;
            match n {
                "freq" => {
                    self.exciter_node.freq = v.clamp(EXCITER_MIN_FREQ_HZ, EXCITER_MAX_FREQ_HZ);
                }
                "drive" => self.exciter_node.drive = v.clamp(UNIT_MIN, UNIT_MAX),
                "mix" => self.exciter_node.mix = v.clamp(UNIT_MIN, UNIT_MAX),
                "off" => {
                    self.exciter_node.bypass = if is_stage_enabled(v) {
                        MASTER_STAGE_ENABLED
                    } else {
                        MASTER_STAGE_BYPASSED
                    };
                }
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("mono_") {
            self.override_state = PresetOverrideState::Customized;
            if let Some(v) = value.as_control() {
                match n {
                    "crossover" | "freq" => {
                        self.mono_maker.crossover =
                            v.clamp(MONO_MIN_CROSSOVER_HZ, MONO_MAX_CROSSOVER_HZ);
                    }
                    "amount" => self.mono_maker.mono_amount = v.clamp(UNIT_MIN, UNIT_MAX),
                    "width" | "stereo_width" => {
                        self.mono_maker.stereo_width = v.clamp(UNIT_MIN, MONO_MAX_WIDTH);
                    }
                    "off" => self.mono_maker.enabled = is_stage_enabled(v),
                    _ => {}
                }
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let ctrl = |v: f32| Some(DataValue::Control(v));
        let off = |enabled: bool| ctrl(f32::from(u8::from(!enabled)));
        if let Some(n) = name.strip_prefix("eq_") {
            self.eq_node.get_parameter(n)
        } else if let Some(n) = name.strip_prefix("comp_") {
            if n == "sc_hpf" || n == "sidechain_hpf" {
                ctrl(self.comp_node.sidechain_hpf)
            } else {
                self.comp_node.get_parameter(n)
            }
        } else if let Some(n) = name.strip_prefix("limiter_") {
            self.limiter_node.get_parameter(n)
        } else if let Some(n) = name.strip_prefix("maximizer_") {
            match n {
                "drive" => ctrl(self.maximizer_node.drive),
                "ceiling" => ctrl(self.maximizer_node.ceiling),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("loudness_") {
            match n {
                "target" => ctrl(self.loudness_node.target_lufs),
                "range" | "max_makeup" => ctrl(self.loudness_node.max_makeup_db),
                "off" => off(self.loudness_node.enabled),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("balance_") {
            match n {
                "low_max" => ctrl(self.balancer_node.low_max_fraction),
                "mud_max" => ctrl(self.balancer_node.mud_max_fraction),
                "high_min" => ctrl(self.balancer_node.high_min_fraction),
                "off" => off(self.balancer_node.enabled),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("exciter_") {
            match n {
                "freq" => ctrl(self.exciter_node.freq),
                "drive" => ctrl(self.exciter_node.drive),
                "mix" => ctrl(self.exciter_node.mix),
                "off" => ctrl(self.exciter_node.bypass),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("mono_") {
            match n {
                "crossover" | "freq" => ctrl(self.mono_maker.crossover),
                "amount" => ctrl(self.mono_maker.mono_amount),
                "width" | "stereo_width" => ctrl(self.mono_maker.stereo_width),
                "off" => off(self.mono_maker.enabled),
                _ => None,
            }
        } else if name == "preset" || name == "style" {
            ctrl(self.preset)
        } else {
            None
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut sc_in = if inputs.len() > 1 {
            let sc = inputs.remove(1);
            if sc.is_audio() && sc.as_audio().is_some_and(|b| b.channels() > 0) {
                Some(sc)
            } else {
                sc.recycle(pool);
                None
            }
        } else {
            None
        };

        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = context.sample_rate as f32;
        if let Some(DataValue::Audio(buf)) = inputs.get_mut(0) {
            buf.bake_gain();
            let channels = buf.channels;
            Self::process_balancer_fast(
                &mut self.balancer_node,
                &mut self.fast_state,
                buf.as_raw_mut(),
                channels,
                frames,
                sr,
            );
        }

        let mut inner_ctx = *context;
        inner_ctx.param_slices = &crate::graph::context::EMPTY_PARAM_SLICES;
        inner_ctx.parameters = &[];

        let mut out_eq = self
            .eq_node
            .process_buffer(inputs, frames, pool, &inner_ctx);

        if let Some(DataValue::Audio(buf)) = out_eq.get_mut(0) {
            let channels = buf.channels;
            let raw = buf.as_raw_mut();
            Self::process_exciter_chunked(
                &mut self.exciter_node,
                &mut self.fast_state,
                raw,
                channels,
                frames,
                sr,
            );
            Self::process_mono_maker_fast(
                &mut self.mono_maker,
                &mut self.last_mono_fc,
                &mut self.last_mono_sr,
                raw,
                channels,
                frames,
                sr,
            );
        }

        let mut out_comp = if Self::try_process_comp_in_place(
            &mut self.comp_node,
            &mut out_eq,
            &mut sc_in,
            frames,
            pool,
            sr,
        ) {
            out_eq
        } else {
            let mut comp_in = out_eq;
            if let Some(sc) = sc_in {
                comp_in.push(sc);
            }
            self.comp_node
                .process_buffer(comp_in, frames, pool, &inner_ctx)
        };

        if let Some(DataValue::Audio(buf)) = out_comp.get_mut(0) {
            let channels = buf.channels;
            self.loudness_node
                .process_in_place(buf.as_raw_mut(), channels, frames, sr);
        }

        let mut out_limiter = if Self::try_process_limiter_in_place(
            &mut self.limiter_node,
            &mut self.fast_state,
            &mut out_comp,
            frames,
            sr,
        ) {
            out_comp
        } else {
            self.limiter_node
                .process_buffer(out_comp, frames, pool, &inner_ctx)
        };

        if let Some(DataValue::Audio(buf)) = out_limiter.get_mut(0) {
            let channels = buf.channels;
            let raw = buf.as_raw_mut();
            self.dc_blocker.process_in_place(raw, channels, frames, sr);
            self.maximizer_node
                .process_in_place(raw, channels, frames, sr);
        }

        if !context
            .subsystem_mask
            .contains(crate::graph::RenderSubsystemMask::UI_TELEMETRY)
        {
            return out_limiter;
        }
        let out_lufs = if Self::try_update_lufs_in_place(
            &mut self.lufs_node,
            &mut self.fast_state,
            &out_limiter,
            frames,
            sr,
        ) {
            out_limiter
        } else {
            let mut batch = self
                .lufs_node
                .process_buffer(out_limiter, frames, pool, &inner_ctx);
            while batch.len() > 1 {
                batch.remove(batch.len() - 1).recycle(pool);
            }
            batch
        };
        let run_vis = self.spectrum_block_counter == 0;
        self.spectrum_block_counter = (self.spectrum_block_counter + 1) & SPECTRUM_DECIMATION_MASK;
        if !run_vis {
            return out_lufs;
        }
        let mut out_spectrum = self
            .spectrum_node
            .process_buffer(out_lufs, frames, pool, &inner_ctx);
        while out_spectrum.len() > 1 {
            out_spectrum.remove(out_spectrum.len() - 1).recycle(pool);
        }
        if Self::try_update_correlation_in_place(&mut self.correlation_node, &out_spectrum, frames)
        {
            return out_spectrum;
        }
        let mut out_corr =
            self.correlation_node
                .process_buffer(out_spectrum, frames, pool, &inner_ctx);
        while out_corr.len() > 1 {
            out_corr.remove(out_corr.len() - 1).recycle(pool);
        }
        out_corr
    }

    fn latency_samples(&self) -> u32 {
        self.latency_samples_impl()
    }

    fn activate(&mut self, sample_rate: f64, max_frames: usize) {
        self.activate_impl(sample_rate, max_frames);
    }

    fn reset(&mut self) {
        self.eq_node.reset();
        self.balancer_node.reset();
        self.exciter_node.reset_impl();
        self.mono_maker.reset_impl();
        self.comp_node.reset();
        self.limiter_node.reset();
        self.loudness_node.reset();
        self.dc_blocker.x_prev.fill(0.0);
        self.dc_blocker.y_prev.fill(0.0);
        self.maximizer_node.reset();
        self.lufs_node.reset();
        self.spectrum_node.reset();
        self.correlation_node.reset();
        self.fast_state.reset();
        self.poll_counter = 0;
        self.spectrum_block_counter = 0;
        self.last_mono_fc = -1.0;
        self.last_mono_sr = 0.0;
    }

    fn poll_status(&mut self) -> Option<crate::status::StatusUpdate> {
        self.poll_counter = (self.poll_counter + 1) % 3;
        match self.poll_counter {
            0 => self.lufs_node.poll_status(),
            1 => self.spectrum_node.poll_status(),
            2 => self.correlation_node.poll_status(),
            _ => None,
        }
    }
}

mod fast_dsp;
mod fast_limiter;
mod presets;
mod state;

pub use presets::{
    MAX_MASTER_PRESET_ID, MasterBusPreset, PRESET_TRANSPARENT_ID, TRANSPARENT_CEILING_DB,
    TRANSPARENT_COMP_ATTACK_MS, TRANSPARENT_COMP_KNEE_DB, TRANSPARENT_COMP_MAKEUP_DB,
    TRANSPARENT_COMP_RATIO, TRANSPARENT_COMP_RELEASE_MS, TRANSPARENT_COMP_SC_HPF_HZ,
    TRANSPARENT_COMP_THRESH_DB, TRANSPARENT_EQ_GAIN_DB, TRANSPARENT_MAXIMIZER_DRIVE_DB,
    TRANSPARENT_MONO_AMOUNT, TRANSPARENT_MONO_CROSSOVER_HZ, TRANSPARENT_MONO_WIDTH,
};
pub use state::MasterBusState;

impl MasterBusNode {
    /// Advances slow master-bus adaptation smoothers across `skipped_frames` of symbolic fast-forward.
    pub fn advance_skipped_frames(&mut self, skipped_frames: usize) {
        self.balancer_node.advance_skipped_frames(skipped_frames);
        self.loudness_node.advance_skipped_frames(skipped_frames);
        self.fast_state
            .advance_skipped_frames(self.balancer_node.enabled, skipped_frames);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod preset_ordering_tests {
    use super::*;
    use crate::data_model::NodeState;

    const SAVED_PRESET_ID: f32 = 0.0;
    const SAVED_EQ_LOW_GAIN_DB: f32 = -4.0;
    const SAVED_COMP_THRESH_DB: f32 = -18.0;
    const SAVED_LIMITER_CEILING_DB: f32 = -2.5;
    const CLUB_STYLE_ID: f32 = 1.0;

    #[test]
    fn test_master_bus_parameters_apply_preset_before_overrides() {
        let mut state = MasterBusState::default();
        state.set_parameter("preset", DataValue::Control(SAVED_PRESET_ID));
        state.set_parameter("eq_low_gain", DataValue::Control(SAVED_EQ_LOW_GAIN_DB));
        state.set_parameter("comp_thresh", DataValue::Control(SAVED_COMP_THRESH_DB));
        state.set_parameter(
            "limiter_ceiling",
            DataValue::Control(SAVED_LIMITER_CEILING_DB),
        );

        let mut node = MasterBusNode::default();
        let params = node.parameters();
        assert_eq!(
            params.first().map(|p| p.name.as_str()),
            Some("preset"),
            "preset must be at index 0 so state hydration applies it before sub-stage overrides"
        );
        assert!(
            !params.iter().any(|p| p.name == "style"),
            "duplicate style alias must not appear in parameters() list"
        );

        for param in &params {
            if let Some(val) = state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }

        assert_eq!(
            node.get_parameter("eq_low_gain"),
            Some(DataValue::Control(SAVED_EQ_LOW_GAIN_DB)),
            "saved eq_low_gain override must survive parameter hydration"
        );
        assert_eq!(
            node.get_parameter("comp_thresh"),
            Some(DataValue::Control(SAVED_COMP_THRESH_DB)),
            "saved comp_thresh override must survive parameter hydration"
        );
        assert_eq!(
            node.get_parameter("limiter_ceiling"),
            Some(DataValue::Control(SAVED_LIMITER_CEILING_DB)),
            "saved limiter_ceiling override must survive parameter hydration"
        );

        // Verify "style" remains accepted as a direct parameter alias.
        node.set_parameter("style", DataValue::Control(CLUB_STYLE_ID));
        assert_eq!(
            node.get_parameter("preset"),
            Some(DataValue::Control(CLUB_STYLE_ID))
        );
    }
}
