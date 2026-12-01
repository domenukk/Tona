//! Realtime relative spectral balancer ("tonal-balance" auto-EQ).
//!
//! [`SpectralBalancerNode`] enforces a target *tonal balance* on the master bus by measuring
//! how the signal's energy is distributed across three bands (low `<low_split`, mid, high
//! `>high_split`) and applying **bounded, band-specific gains** that nudge the distribution
//! toward a musical target:
//!
//! * If the **low** band dominates (fraction above `low_max_fraction`) it is
//!   *attenuated* just enough to bring the low fraction down to the ceiling — de-mudding a
//!   bass-buried mix.
//! * If the **high** band is deficient (fraction below `high_min_fraction`) it is
//!   *boosted* (bounded) to reach the floor — restoring "air"/presence to a dull mix.
//! * The **mid** band is passed through; balanced material is left essentially untouched.
//!
//! # Why *relative* (fraction-based) detection?
//!
//! The corrections are computed from energy **fractions**, not absolute levels, so they are
//! completely **loudness-invariant**: a −38 LUFS ambient bed and a −8 LUFS club master with
//! the same tonal shape get the *same* correction. This is what lets the balancer sit
//! *upstream* of the loudness normalizer — it fixes the *spectrum* regardless of level, and
//! the normalizer then fixes the *level*. It also means the balancer preserves gain→loudness
//! monotonicity (a source rendered louder gets the identical per-band gains, so it stays
//! proportionally louder).
//!
//! The exact gain to hit a target fraction `t` for a band with energy `B` against the rest
//! `R` is derived from `g²·B / (g²·B + R) = t`, i.e. `g² = t/(1−t) · R/B`. Both gains are
//! clamped to musical bounds and smoothed, so the node can only ever make a *bounded* tonal
//! adjustment — never a metric-faking brick-wall move.
//!
//! `#![no_std]`: the only audio-path allocation is the per-channel crossover bank and a small
//! per-channel band scratch, both sized once.

mod dsp;

use alloc::{string::String, vec, vec::Vec};

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::{
        ParameterSmoother,
        crossover::{Lr4Allpass, Lr4Crossover, Lr4ThreeWayCrossover},
    },
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition, PortType,
        ProcessContext,
    },
    impl_graph_node_as_any,
};

/// Low/mid band boundary (Hz). Matches the analyzer's `<250 Hz` "bass" band edge.
pub const LOW_SPLIT_HZ: f32 = 250.0;

/// Mud/upper-mid band boundary (Hz). Splits `250-550 Hz` (mud) from `550-4000 Hz` (presence).
pub const MUD_SPLIT_HZ: f32 = 550.0;

/// Mid/high band boundary (Hz). Matches the analyzer's `>4000 Hz` "HF" band edge.
pub const HIGH_SPLIT_HZ: f32 = 4000.0;

/// Default low-band dominance CEILING (fraction of total energy).
///
/// Comfortably below the acceptance ceiling (0.72) so a tamed mix passes with margin, while leaving genuinely
/// bass-forward-but-balanced material (already below this) untouched.
pub const LOW_MAX_FRACTION_DEFAULT: f32 = 0.56;

/// Default low-mid mud dominance CEILING (`250-550 Hz` fraction of total energy).
pub const MUD_MAX_FRACTION_DEFAULT: f32 = 0.28;

/// Default high-band presence FLOOR (fraction of total energy). Above the acceptance floor
/// (0.02) for margin, low enough that only genuinely dull mixes are lifted.
pub const MID_MIN_FRACTION_DEFAULT: f32 = 0.24;

/// Default high-band presence FLOOR (fraction of total energy). Above the acceptance floor
/// (0.02) for margin, low enough that only genuinely dull mixes are lifted.
pub const HIGH_MIN_FRACTION_DEFAULT: f32 = 0.045;

/// Default high-band harshness CEILING (fraction of total energy). Prevents excessive top-end
/// energy (>4000 Hz) from burying the melodic midrange.
pub const HIGH_MAX_FRACTION_DEFAULT: f32 = 0.20;

/// Maximum low-band attenuation (dB, magnitude). Bounds the de-mudding cut.
pub const MAX_LOW_CUT_DB: f32 = 12.0;

/// Maximum low-mid mud attenuation (dB, magnitude). Bounds the surgical low-mid cut.
pub const MAX_MUD_CUT_DB: f32 = 6.0;

/// Maximum high-band boost (dB). Bounds the air lift so a near-silent HF band cannot request
/// unbounded gain (which would only amplify hiss).
pub const MAX_MID_BOOST_DB: f32 = 10.0;

/// Maximum high-band boost (dB). Bounds the air lift so a near-silent HF band cannot request
/// unbounded gain (which would only amplify hiss).
pub const MAX_HIGH_BOOST_DB: f32 = 12.0;

/// Maximum high-band attenuation (dB, magnitude). Bounds the top-end taming cut.
pub const MAX_HIGH_CUT_DB: f32 = 6.0;

/// Energy-detector time constant (seconds): fast enough to track the mix's tonal balance,
/// slow enough to ignore individual transients.
const DETECTOR_TIME_CONSTANT_S: f32 = 0.3;

/// Band-gain smoothing time constant (seconds): click-free gain moves. Spectral (not level)
/// smoothing, so it does not affect loudness monotonicity.
const GAIN_TIME_CONSTANT_S: f32 = 0.12;

/// Energy floor guarding the fraction/log math against silence.
const ENERGY_FLOOR: f32 = 1e-10;

/// Computes a one-pole EMA coefficient for a time constant and sample rate.
#[inline]
fn ema_alpha(time_constant_s: f32, sample_rate: f32) -> f32 {
    let tc = time_constant_s.max(1e-6);
    let sr = sample_rate.max(1.0);
    1.0 - libm::expf(-1.0 / (tc * sr))
}

/// A reusable realtime relative (fraction-based) four-band tonal balancer.
#[derive(Debug)]
pub struct SpectralBalancerNode {
    /// When `false`, a transparent unity passthrough.
    pub enabled: bool,
    /// Low-band dominance ceiling (fraction of total energy).
    pub low_max_fraction: f32,
    /// Low-mid mud dominance ceiling (`250-550 Hz` fraction of total energy).
    pub mud_max_fraction: f32,
    /// Midrange presence floor (`250-4000 Hz` fraction of total energy).
    pub mid_min_fraction: f32,
    /// High-band presence floor (fraction of total energy).
    pub high_min_fraction: f32,
    /// High-band harshness ceiling (fraction of total energy).
    pub high_max_fraction: f32,
    /// Maximum low-band attenuation (dB, magnitude).
    pub max_low_cut_db: f32,
    /// Maximum low-mid mud attenuation (dB, magnitude).
    pub max_mud_cut_db: f32,
    /// Maximum upper-mid presence boost (dB).
    pub max_mid_boost_db: f32,
    /// Maximum high-band boost (dB).
    pub max_high_boost_db: f32,
    /// Maximum high-band attenuation (dB, magnitude).
    pub max_high_cut_db: f32,
    /// Sample rate the crossover bank / smoothers are tuned for.
    sample_rate: f32,
    /// One perfect-reconstruction 3-way crossover per channel, used to split low/mid/high.
    crossovers: Vec<Lr4ThreeWayCrossover>,
    /// LR4 crossovers splitting `250-4000 Hz` into `250-550 Hz` (mud) and `550-4000 Hz` (upper-mid).
    mud_splitters: Vec<Lr4Crossover>,
    /// Allpass delay compensation for low band matching `mud_splitters`.
    low_mud_ap: Vec<Lr4Allpass>,
    /// Allpass delay compensation for high band matching `mud_splitters`.
    high_mud_ap: Vec<Lr4Allpass>,
    /// One true LR4 crossover per channel tuned to `HIGH_SPLIT_HZ`, used ONLY to MEASURE the
    /// high band: its true highpass output is magnitude-accurate (the 3-way's subtraction-
    /// derived high band leaks bass and would over-read HF presence).
    high_meters: Vec<Lr4Crossover>,
    /// Reusable per-channel band scratch `[low, mud, upper_mid, high]` (sized to channel count).
    scratch: Vec<[f32; 4]>,
    /// Low-band (`<250 Hz`) mean-square energy EMA (summed across channels).
    e_low: f32,
    /// Low-mid mud (`250-550 Hz`) mean-square energy EMA (summed across channels).
    e_mud: f32,
    /// Upper-mid (`550-4000 Hz`) mean-square energy EMA (summed across channels).
    e_upper_mid: f32,
    /// High-band (`>4000 Hz`) mean-square energy EMA (summed across channels).
    e_high: f32,
    /// Total mean-square energy EMA (summed across channels).
    e_total: f32,
    /// Energy-detector EMA coefficient.
    detector_alpha: f32,
    /// Smoothed low-band gain (dB, `<= 0`).
    low_gain_db: ParameterSmoother,
    /// Smoothed low-mid mud gain (dB, `<= 0`).
    mud_gain_db: ParameterSmoother,
    /// Smoothed upper-mid presence gain (dB, `>= 0`).
    upper_mid_gain_db: ParameterSmoother,
    /// Smoothed high-band gain (dB).
    high_gain_db: ParameterSmoother,
}

impl Default for SpectralBalancerNode {
    fn default() -> Self {
        Self::new(48_000.0)
    }
}

impl SpectralBalancerNode {
    /// Creates a balancer tuned for `sample_rate`, initialised to a transparent (unity) state.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        const INITIAL_CHANNELS: usize = 2;
        const MAX_CHANNELS_CAPACITY: usize = 8;
        let sr = sample_rate.max(1.0);
        let mut crossovers = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        let mut mud_splitters = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        let mut low_mud_ap = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        let mut high_mud_ap = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        let mut high_meters = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        let mut scratch = Vec::with_capacity(MAX_CHANNELS_CAPACITY);
        for _ in 0..INITIAL_CHANNELS {
            let mut xover = Lr4ThreeWayCrossover::default();
            xover.set_freqs(LOW_SPLIT_HZ, HIGH_SPLIT_HZ, sr);
            crossovers.push(xover);

            let mut splitter = Lr4Crossover::default();
            splitter.set_freq(MUD_SPLIT_HZ, sr);
            mud_splitters.push(splitter);

            let mut lap = Lr4Allpass::default();
            lap.set_freq(MUD_SPLIT_HZ, sr);
            low_mud_ap.push(lap);

            let mut hap = Lr4Allpass::default();
            hap.set_freq(MUD_SPLIT_HZ, sr);
            high_mud_ap.push(hap);

            let mut meter = Lr4Crossover::default();
            meter.set_freq(HIGH_SPLIT_HZ, sr);
            high_meters.push(meter);

            scratch.push([0.0; 4]);
        }
        Self {
            enabled: true,
            low_max_fraction: LOW_MAX_FRACTION_DEFAULT,
            mud_max_fraction: MUD_MAX_FRACTION_DEFAULT,
            mid_min_fraction: MID_MIN_FRACTION_DEFAULT,
            high_min_fraction: HIGH_MIN_FRACTION_DEFAULT,
            high_max_fraction: HIGH_MAX_FRACTION_DEFAULT,
            max_low_cut_db: MAX_LOW_CUT_DB,
            max_mud_cut_db: MAX_MUD_CUT_DB,
            max_mid_boost_db: MAX_MID_BOOST_DB,
            max_high_boost_db: MAX_HIGH_BOOST_DB,
            max_high_cut_db: MAX_HIGH_CUT_DB,
            sample_rate: sr,
            crossovers,
            mud_splitters,
            low_mud_ap,
            high_mud_ap,
            high_meters,
            scratch,
            e_low: ENERGY_FLOOR,
            e_mud: ENERGY_FLOOR,
            e_upper_mid: ENERGY_FLOOR,
            e_high: ENERGY_FLOOR,
            e_total: ENERGY_FLOOR,
            detector_alpha: ema_alpha(DETECTOR_TIME_CONSTANT_S, sr),
            low_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                GAIN_TIME_CONSTANT_S,
                f64::from(sr),
            ),
            mud_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                GAIN_TIME_CONSTANT_S,
                f64::from(sr),
            ),
            upper_mid_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                GAIN_TIME_CONSTANT_S,
                f64::from(sr),
            ),
            high_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                GAIN_TIME_CONSTANT_S,
                f64::from(sr),
            ),
        }
    }

    /// Pre-allocates and tunes per-channel crossover state ahead of real-time processing.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.set_sample_rate(sample_rate as f32);
    }

    /// Re-tunes sample-rate-dependent coefficients when the rate changes.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if (sr - self.sample_rate).abs() < f32::EPSILON {
            return;
        }
        self.sample_rate = sr;
        self.detector_alpha = ema_alpha(DETECTOR_TIME_CONSTANT_S, sr);
        self.low_gain_db
            .set_alpha_from_time_constant(GAIN_TIME_CONSTANT_S, f64::from(sr));
        self.mud_gain_db
            .set_alpha_from_time_constant(GAIN_TIME_CONSTANT_S, f64::from(sr));
        self.upper_mid_gain_db
            .set_alpha_from_time_constant(GAIN_TIME_CONSTANT_S, f64::from(sr));
        self.high_gain_db
            .set_alpha_from_time_constant(GAIN_TIME_CONSTANT_S, f64::from(sr));
        for xover in &mut self.crossovers {
            xover.set_freqs(LOW_SPLIT_HZ, HIGH_SPLIT_HZ, sr);
        }
        for splitter in &mut self.mud_splitters {
            splitter.set_freq(MUD_SPLIT_HZ, sr);
        }
        for ap in &mut self.low_mud_ap {
            ap.set_freq(MUD_SPLIT_HZ, sr);
        }
        for ap in &mut self.high_mud_ap {
            ap.set_freq(MUD_SPLIT_HZ, sr);
        }
        for meter in &mut self.high_meters {
            meter.set_freq(HIGH_SPLIT_HZ, sr);
        }
    }

    /// Resets detector, crossover, and gain state.
    pub fn reset(&mut self) {
        for xover in &mut self.crossovers {
            xover.reset();
        }
        for splitter in &mut self.mud_splitters {
            splitter.reset();
        }
        for ap in &mut self.low_mud_ap {
            ap.reset();
        }
        for ap in &mut self.high_mud_ap {
            ap.reset();
        }
        for meter in &mut self.high_meters {
            meter.reset();
        }
        self.e_low = ENERGY_FLOOR;
        self.e_mud = ENERGY_FLOOR;
        self.e_upper_mid = ENERGY_FLOOR;
        self.e_high = ENERGY_FLOOR;
        self.e_total = ENERGY_FLOOR;
        self.low_gain_db.set_immediate(0.0);
        self.mud_gain_db.set_immediate(0.0);
        self.upper_mid_gain_db.set_immediate(0.0);
        self.high_gain_db.set_immediate(0.0);
    }

    /// Advances the band-gain smoothers across `skipped_frames` of symbolic fast-forward.
    pub fn advance_skipped_frames(&mut self, skipped_frames: usize) {
        if self.enabled && skipped_frames > 0 {
            self.low_gain_db.advance_n(skipped_frames);
            self.mud_gain_db.advance_n(skipped_frames);
            self.upper_mid_gain_db.advance_n(skipped_frames);
            self.high_gain_db.advance_n(skipped_frames);
        }
    }

    /// Current smoothed low-band gain in dB (for tests/metering).
    #[must_use]
    pub const fn current_low_gain_db(&self) -> f32 {
        self.low_gain_db.current
    }

    /// Current smoothed low-mid mud gain in dB (for tests/metering).
    #[must_use]
    pub const fn current_mud_gain_db(&self) -> f32 {
        self.mud_gain_db.current
    }

    /// Current smoothed high-band gain in dB (for tests/metering).
    #[must_use]
    pub const fn current_high_gain_db(&self) -> f32 {
        self.high_gain_db.current
    }

    /// Current detected band energy fractions `(low, mid, high)` of total energy (for
    /// tests/metering). `low` and `high` are measured with magnitude-accurate LR4 filters;
    /// `mid` is the remainder.
    #[must_use]
    pub fn band_fractions(&self) -> (f32, f32, f32) {
        let total = self.e_total.max(ENERGY_FLOOR);
        let f_low = self.e_low / total;
        let f_high = self.e_high / total;
        let f_mid = (1.0 - f_low - f_high).max(0.0);
        (f_low, f_mid, f_high)
    }
}

impl GraphNode for SpectralBalancerNode {
    impl_graph_node_as_any!(SpectralBalancerNode);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("Spectral Balancer"),
            inputs: vec![
                PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "Audio Input",
                ),
                PortDefinition::new(
                    "low_max",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Low-Band Dominance Ceiling (0.0..1.0)",
                ),
                PortDefinition::new(
                    "mud_max",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Mud Dominance Ceiling (0.0..1.0)",
                ),
                PortDefinition::new(
                    "high_min",
                    vec![DataType::Control],
                    PortType::Optional,
                    "High-Band Presence Floor (0.0..1.0)",
                ),
                PortDefinition::new(
                    "max_low_cut_db",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Max Low Cut (dB)",
                ),
                PortDefinition::new(
                    "max_mud_cut_db",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Max Mud Cut (dB)",
                ),
                PortDefinition::new(
                    "max_high_boost_db",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Max High Boost (dB)",
                ),
                PortDefinition::new(
                    "enabled",
                    vec![DataType::Control],
                    PortType::Optional,
                    "Enable/Disable Balancer (1.0 = Enabled, 0.0 = Disabled)",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Audio Output",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_in = match inputs.take_audio(0, pool) {
            Some(a) => a,
            None => pool.get_audio_buffer_zeroed(frames, ctx.channels.max(2)),
        };

        if let Some(v) = inputs
            .get(1)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.low_max_fraction = v;
        }
        if let Some(v) = inputs
            .get(2)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.mud_max_fraction = v;
        }
        if let Some(v) = inputs
            .get(3)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.high_min_fraction = v;
        }
        if let Some(v) = inputs
            .get(4)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.max_low_cut_db = v.abs();
        }
        if let Some(v) = inputs
            .get(5)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.max_mud_cut_db = v.abs();
        }
        if let Some(v) = inputs
            .get(6)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.max_high_boost_db = v.abs();
        }
        if let Some(v) = inputs
            .get(7)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            self.enabled = v > 0.5;
        }
        inputs.return_to_pool(pool);

        let channels = audio_in.channels();
        if channels == 0 || frames == 0 {
            let mut out_batch = pool.get_data_batch(1);
            out_batch.truncate(0);
            out_batch.push(DataValue::Audio(audio_in));
            return out_batch;
        }

        audio_in.bake_gain();
        self.process_in_place(
            audio_in.as_raw_mut(),
            channels,
            frames,
            ctx.sample_rate as f32,
        );

        let mut out_batch = pool.get_data_batch(1);
        out_batch.truncate(0);
        out_batch.push(DataValue::Audio(audio_in));
        out_batch
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        let eq = |target: &str| name.eq_ignore_ascii_case(target);
        if eq("low_max") || eq("low_max_fraction") || eq("low_ceiling") {
            self.low_max_fraction = v;
        } else if eq("mud_max") || eq("mud_max_fraction") || eq("mud_ceiling") {
            self.mud_max_fraction = v;
        } else if eq("high_min") || eq("high_min_fraction") || eq("high_floor") || eq("air_min") {
            self.high_min_fraction = v;
        } else if eq("max_low_cut_db") || eq("low_cut") || eq("max_low_cut") {
            self.max_low_cut_db = v.abs();
        } else if eq("max_mud_cut_db") || eq("mud_cut") || eq("max_mud_cut") {
            self.max_mud_cut_db = v.abs();
        } else if eq("max_high_boost_db")
            || eq("high_boost")
            || eq("air_boost")
            || eq("max_air_boost")
        {
            self.max_high_boost_db = v.abs();
        } else if eq("enabled") || eq("enable") {
            self.enabled = v > 0.5;
        } else if eq("off") || eq("bypass") {
            self.enabled = v <= 0.5;
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let eq = |target: &str| name.eq_ignore_ascii_case(target);
        if eq("low_max") || eq("low_max_fraction") || eq("low_ceiling") {
            Some(DataValue::Control(self.low_max_fraction))
        } else if eq("mud_max") || eq("mud_max_fraction") || eq("mud_ceiling") {
            Some(DataValue::Control(self.mud_max_fraction))
        } else if eq("high_min") || eq("high_min_fraction") || eq("high_floor") || eq("air_min") {
            Some(DataValue::Control(self.high_min_fraction))
        } else if eq("max_low_cut_db") || eq("low_cut") || eq("max_low_cut") {
            Some(DataValue::Control(self.max_low_cut_db))
        } else if eq("max_mud_cut_db") || eq("mud_cut") || eq("max_mud_cut") {
            Some(DataValue::Control(self.max_mud_cut_db))
        } else if eq("max_high_boost_db")
            || eq("high_boost")
            || eq("air_boost")
            || eq("max_air_boost")
        {
            Some(DataValue::Control(self.max_high_boost_db))
        } else if eq("enabled") || eq("enable") {
            Some(DataValue::Control(if self.enabled { 1.0 } else { 0.0 }))
        } else {
            None
        }
    }

    fn activate(&mut self, sample_rate: f64, max_frames: usize) {
        self.activate_impl(sample_rate, max_frames);
    }

    fn reset(&mut self) {
        Self::reset(self);
    }
}

#[cfg(test)]
mod tests;
