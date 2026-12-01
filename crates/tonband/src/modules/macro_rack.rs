use alloc::{string::String, vec, vec::Vec};
use core::f32::consts::FRAC_PI_2;

use serde::{Deserialize, Serialize};

use crate::{
    fast_math::trig::{fast_cos, fast_sin},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
    modulation::matrix::{MacroTargetSpec, ModTargetId, decode_mid_side, encode_mid_side},
    modules::multiband_transient::{BiquadSection, Lr4Branch},
};

/// Number of Macro performance knobs per Rack.
pub const MACRO_RACK_KNOB_COUNT: usize = 16;
/// Maximum number of parallel signal chains supported by `ChainSelectorMorph`.
pub const MAX_PARALLEL_RACK_CHAINS: usize = 16;
/// Default Low/Mid Linkwitz-Riley 4th-order crossover frequency in Hz.
pub const DEFAULT_LOW_CROSSOVER_HZ: f32 = 120.0;
/// Default Mid/High Linkwitz-Riley 4th-order crossover frequency in Hz.
pub const DEFAULT_HIGH_CROSSOVER_HZ: f32 = 2500.0;

/// Parallel signal chain routing topology inside a `MacroRackProcessor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ParallelChainMode {
    /// Standard parallel summing of all active chains.
    #[default]
    ParallelSum,
    /// Splits stereo input into Mid $(L+R)/\sqrt{2}$ and Side $(L-R)/\sqrt{2}$ chains.
    MidSideSplit,
    /// 4th-order Linkwitz-Riley (24 dB/oct) 3-band crossover splitting stereo into Low, Mid, High.
    Multiband3WaySplit,
    /// Equal-power crossfade morphing across up to 16 parallel chains.
    ChainSelectorMorph,
}

/// Phase-coherent 4th-order Linkwitz-Riley (24 dB/oct) 3-way crossover per channel.
#[derive(Debug, Clone, Copy, Default)]
pub struct Lr4ThreeBandSplitter {
    lp_low: Lr4Branch,
    hp_low: Lr4Branch,
    lp_high_on_low: Lr4Branch,
    hp_high_on_low: Lr4Branch,
    lp_high: Lr4Branch,
    hp_high: Lr4Branch,
}

impl Lr4ThreeBandSplitter {
    /// Configures the 24 dB/oct Linkwitz-Riley crossover frequencies (`fc_low`, `fc_high`) at `sample_rate`.
    pub fn set_crossovers(&mut self, fc_low: f32, fc_high: f32, sample_rate: f32) {
        const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
        const MIN_LOW_HZ: f32 = 20.0;
        const MIN_GAP_HZ: f32 = 20.0;
        const MAX_LOW_NYQUIST_RATIO: f32 = 0.45;
        const MAX_HIGH_NYQUIST_RATIO: f32 = 0.48;

        let sr = if sample_rate.is_finite() {
            sample_rate.max(MIN_SAMPLE_RATE_HZ)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let clean_low = if fc_low.is_finite() {
            fc_low
        } else {
            DEFAULT_LOW_CROSSOVER_HZ
        };
        let clean_high = if fc_high.is_finite() {
            fc_high
        } else {
            DEFAULT_HIGH_CROSSOVER_HZ
        };
        let low_hz = clean_low.clamp(MIN_LOW_HZ, sr * MAX_LOW_NYQUIST_RATIO);
        let high_hz = clean_high.clamp(low_hz + MIN_GAP_HZ, sr * MAX_HIGH_NYQUIST_RATIO);
        self.lp_low.stage1.set_lowpass(low_hz, sr);
        self.lp_low.stage2.set_lowpass(low_hz, sr);
        self.hp_low.stage1.set_highpass(low_hz, sr);
        self.hp_low.stage2.set_highpass(low_hz, sr);
        self.lp_high_on_low.stage1.set_lowpass(high_hz, sr);
        self.lp_high_on_low.stage2.set_lowpass(high_hz, sr);
        self.hp_high_on_low.stage1.set_highpass(high_hz, sr);
        self.hp_high_on_low.stage2.set_highpass(high_hz, sr);
        self.lp_high.stage1.set_lowpass(high_hz, sr);
        self.lp_high.stage2.set_lowpass(high_hz, sr);
        self.hp_high.stage1.set_highpass(high_hz, sr);
        self.hp_high.stage2.set_highpass(high_hz, sr);
    }

    /// Resets all internal biquad delay states to zero.
    pub const fn reset(&mut self) {
        self.lp_low.reset();
        self.hp_low.reset();
        self.lp_high_on_low.reset();
        self.hp_high_on_low.reset();
        self.lp_high.reset();
        self.hp_high.reset();
    }

    /// Splits a single mono sample `x` into phase-aligned `(low, mid, high)` bands.
    #[inline]
    pub fn split_sample(&mut self, x: f32) -> (f32, f32, f32) {
        let low_raw = self.lp_low.process(x);
        let low = self.lp_high_on_low.process(low_raw) + self.hp_high_on_low.process(low_raw);
        let mid_high = self.hp_low.process(x);
        (
            low,
            self.lp_high.process(mid_high),
            self.hp_high.process(mid_high),
        )
    }
}

/// 16-Macro Multi-Target Rack Processor supporting `ParallelSum`, `MidSideSplit`,
/// `Multiband3WaySplit`, and `ChainSelectorMorph`.
#[derive(Debug, Clone)]
pub struct MacroRackProcessor {
    pub macros: [f32; MACRO_RACK_KNOB_COUNT],
    pub targets: Vec<MacroTargetSpec>,
    pub mode: ParallelChainMode,
    pub low_crossover_hz: f32,
    pub high_crossover_hz: f32,
    pub chain_selector: f32,
    pub sample_rate: f32,
    splitters: [Lr4ThreeBandSplitter; 2],
}

/// Alias exposing `MacroRackProcessor` as `MacroRackNode` in module namespaces.
pub type MacroRackNode = MacroRackProcessor;

impl Default for MacroRackProcessor {
    fn default() -> Self {
        Self::new(
            crate::constants::DEFAULT_SAMPLE_RATE,
            ParallelChainMode::ParallelSum,
        )
    }
}

impl MacroRackProcessor {
    /// Creates a new `MacroRackProcessor` at `sample_rate` with the given `mode`.
    #[must_use]
    pub fn new(sample_rate: f32, mode: ParallelChainMode) -> Self {
        let mut splitters = [Lr4ThreeBandSplitter::default(); 2];
        for s in &mut splitters {
            s.set_crossovers(
                DEFAULT_LOW_CROSSOVER_HZ,
                DEFAULT_HIGH_CROSSOVER_HZ,
                sample_rate,
            );
        }
        Self {
            macros: [0.0; MACRO_RACK_KNOB_COUNT],
            targets: Vec::new(),
            mode,
            low_crossover_hz: DEFAULT_LOW_CROSSOVER_HZ,
            high_crossover_hz: DEFAULT_HIGH_CROSSOVER_HZ,
            chain_selector: 0.0,
            sample_rate,
            splitters,
        }
    }

    /// Updates crossover frequencies and recalculates the 4th-order Linkwitz-Riley coefficients.
    pub fn set_crossovers(&mut self, low_hz: f32, high_hz: f32) {
        let clean_low = if low_hz.is_finite() {
            low_hz
        } else {
            DEFAULT_LOW_CROSSOVER_HZ
        };
        let clean_high = if high_hz.is_finite() {
            high_hz
        } else {
            DEFAULT_HIGH_CROSSOVER_HZ
        };
        self.low_crossover_hz = clean_low;
        self.high_crossover_hz = clean_high;
        for s in &mut self.splitters {
            s.set_crossovers(clean_low, clean_high, self.sample_rate);
        }
    }

    /// Resets all internal filter states.
    pub fn reset(&mut self) {
        for s in &mut self.splitters {
            s.reset();
        }
    }

    /// Sets the normalized value `[0.0, 1.0]` of Macro knob `macro_idx` (`0..16`).
    pub const fn set_macro(&mut self, macro_idx: usize, value: f32) {
        if macro_idx < MACRO_RACK_KNOB_COUNT {
            self.macros[macro_idx] = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
    }

    /// Registers a multi-target Macro parameter mapping.
    pub fn add_target(&mut self, spec: MacroTargetSpec) {
        self.targets.push(spec);
    }

    /// Evaluates all registered `MacroTargetSpec` mappings against current `macros` positions.
    #[must_use]
    pub fn evaluate_all_targets(&self) -> Vec<(ModTargetId, f32)> {
        self.targets
            .iter()
            .map(|spec| {
                let idx = (spec.macro_index as usize).min(MACRO_RACK_KNOB_COUNT - 1);
                (spec.target, spec.evaluate(self.macros[idx]))
            })
            .collect()
    }

    /// Processes a stereo sample pair through separate Mid and Side DSP callbacks.
    #[inline]
    pub fn process_mid_side_frame(
        left: f32,
        right: f32,
        mid_chain: impl FnOnce(f32) -> f32,
        side_chain: impl FnOnce(f32) -> f32,
    ) -> (f32, f32) {
        let (mid_in, side_in) = encode_mid_side(left, right);
        decode_mid_side(mid_chain(mid_in), side_chain(side_in))
    }

    /// Splits a stereo frame `(left, right)` into 3 phase-coherent stereo bands.
    #[inline]
    pub fn split_multiband_stereo_frame(
        &mut self,
        left: f32,
        right: f32,
    ) -> ((f32, f32), (f32, f32), (f32, f32)) {
        let (low_l, mid_l, high_l) = self.splitters[0].split_sample(left);
        let (low_r, mid_r, high_r) = self.splitters[1].split_sample(right);
        ((low_l, low_r), (mid_l, mid_r), (high_l, high_r))
    }

    /// Computes equal-power crossfade weights `(chain_a, chain_b, weight_a, weight_b)`.
    #[inline]
    #[must_use]
    pub fn compute_chain_selector_weights(
        selector: f32,
        num_chains: usize,
    ) -> (usize, usize, f32, f32) {
        let count = num_chains.clamp(1, MAX_PARALLEL_RACK_CHAINS);
        if count == 1 {
            return (0, 0, 1.0, 0.0);
        }
        let clean_sel = if selector.is_finite() {
            selector.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pos = clean_sel * ((count - 1) as f32);
        let idx_a = (pos as usize).min(count - 1);
        let idx_b = (idx_a + 1).min(count - 1);
        let angle = (pos - (idx_a as f32)).clamp(0.0, 1.0) * FRAC_PI_2;
        (idx_a, idx_b, fast_cos(angle), fast_sin(angle))
    }

    /// Morphs across parallel stereo chain outputs `chains` using equal-power crossfading.
    #[inline]
    #[must_use]
    pub fn morph_chains_stereo(selector: f32, chains: &[[f32; 2]]) -> (f32, f32) {
        if chains.is_empty() {
            return (0.0, 0.0);
        }
        let (idx_a, idx_b, w_a, w_b) = Self::compute_chain_selector_weights(selector, chains.len());
        (
            chains[idx_a][0] * w_a + chains[idx_b][0] * w_b,
            chains[idx_a][1] * w_a + chains[idx_b][1] * w_b,
        )
    }
}

impl GraphNode for MacroRackProcessor {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("MacroRack"),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Optional,
                "Stereo audio input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo audio output",
            )],
        }
    }

    fn activate(&mut self, sample_rate: f64, _max_frames: usize) {
        const MIN_ACTIVATE_SR: f64 = 8_000.0;
        self.sample_rate = if sample_rate.is_finite() {
            sample_rate.max(MIN_ACTIVATE_SR) as f32
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        self.set_crossovers(self.low_crossover_hz, self.high_crossover_hz);
    }

    fn reset(&mut self) {
        Self::reset(self);
    }

    fn parameters(&self) -> Vec<crate::graph::ParameterDefinition> {
        vec![
            crate::graph::ParameterDefinition::new(
                "low_crossover",
                "Low Crossover",
                20.0,
                2000.0,
                DEFAULT_LOW_CROSSOVER_HZ,
            )
            .with_unit("Hz"),
            crate::graph::ParameterDefinition::new(
                "high_crossover",
                "High Crossover",
                500.0,
                16000.0,
                DEFAULT_HIGH_CROSSOVER_HZ,
            )
            .with_unit("Hz"),
            crate::graph::ParameterDefinition::new(
                "chain_selector",
                "Chain Selector",
                0.0,
                1.0,
                0.0,
            ),
        ]
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let DataValue::Control(v) = value {
            if !v.is_finite() {
                return;
            }
            match name {
                "low_crossover" => self.set_crossovers(v, self.high_crossover_hz),
                "high_crossover" => self.set_crossovers(self.low_crossover_hz, v),
                "chain_selector" => {
                    self.chain_selector = v.clamp(0.0, 1.0);
                }
                _ => {
                    if let Some(suffix) = name.strip_prefix("macro_")
                        && let Ok(idx) = suffix.parse::<usize>()
                    {
                        self.set_macro(idx.saturating_sub(1).min(idx), v);
                    }
                }
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "low_crossover" => Some(DataValue::Control(self.low_crossover_hz)),
            "high_crossover" => Some(DataValue::Control(self.high_crossover_hz)),
            "chain_selector" => Some(DataValue::Control(self.chain_selector)),
            _ => {
                let suffix = name.strip_prefix("macro_")?;
                let Ok(idx) = suffix.parse::<usize>() else {
                    return None;
                };
                self.macros
                    .get(idx.saturating_sub(1).min(idx))
                    .copied()
                    .map(DataValue::Control)
            }
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut buf = inputs
            .get_mut(0)
            .map(core::mem::take)
            .and_then(|v| match v {
                DataValue::Audio(mut b) => {
                    b.bake_gain();
                    Some(b)
                }
                _ => None,
            })
            .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, 2));
        let ch = buf.channels().max(1);
        let raw = buf.as_raw_mut();
        let total_frames = (raw.len() / ch).min(frames);
        for f in 0..total_frames {
            let base = f * ch;
            let l = if raw[base].is_finite() {
                raw[base]
            } else {
                0.0
            };
            let r_raw = if ch > 1 { raw[base + 1] } else { l };
            let r = if r_raw.is_finite() { r_raw } else { 0.0 };
            let (out_l, out_r) = match self.mode {
                ParallelChainMode::ParallelSum => (l, r),
                ParallelChainMode::MidSideSplit => Self::process_mid_side_frame(l, r, |m| m, |s| s),
                ParallelChainMode::Multiband3WaySplit => {
                    let ((ll, lr), (ml, mr), (hl, hr)) = self.split_multiband_stereo_frame(l, r);
                    (ll + ml + hl, lr + mr + hr)
                }
                ParallelChainMode::ChainSelectorMorph => {
                    Self::morph_chains_stereo(self.chain_selector, &[[l, r], [l, r]])
                }
            };
            raw[base] = if out_l.is_finite() { out_l } else { 0.0 };
            if ch > 1 {
                raw[base + 1] = if out_r.is_finite() { out_r } else { 0.0 };
            }
        }
        let mut out = DataBatch::with_capacity_and_pool(1, pool);
        out.push(DataValue::Audio(buf));
        out
    }
}

/// Helper 4th-order Butterworth High-Pass filter used for Side-chain sub-bass mono isolation.
#[derive(Debug, Clone, Copy, Default)]
pub struct SideHighPassFilter {
    stage1: BiquadSection,
    stage2: BiquadSection,
}

impl SideHighPassFilter {
    #[must_use]
    pub fn new(cutoff_hz: f32, sample_rate: f32) -> Self {
        let mut f = Self::default();
        f.stage1.set_highpass(cutoff_hz, sample_rate);
        f.stage2.set_highpass(cutoff_hz, sample_rate);
        f
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.stage2.process(self.stage1.process(x))
    }
}

#[cfg(test)]
mod tests {
    use core::f32::consts::TAU;

    use super::*;

    const fn spec(
        macro_index: u8,
        node_id: u32,
        param_index: u32,
        min_val: f32,
        max_val: f32,
        inverted: bool,
        curve_tension: f32,
    ) -> MacroTargetSpec {
        MacroTargetSpec {
            macro_index,
            target: ModTargetId {
                node_id,
                param_index,
            },
            min_val,
            max_val,
            inverted,
            curve_tension,
        }
    }

    #[test]
    fn test_macro_rack_16_macros_multi_target_and_curve_tension() {
        let mut rack = MacroRackProcessor::new(48000.0, ParallelChainMode::ParallelSum);
        rack.add_target(spec(0, 10, 0, 100.0, 1000.0, false, 0.5));
        rack.add_target(spec(0, 11, 1, 0.0, 1.0, true, 0.0));
        rack.set_macro(0, 0.5);
        let evaluated = rack.evaluate_all_targets();
        assert!(evaluated[0].1 > 100.0 && evaluated[0].1 < 550.0);
        assert!((evaluated[1].1 - 0.5).abs() < 1e-6);
        rack.set_macro(0, 1.0);
        let at_max = rack.evaluate_all_targets();
        assert!((at_max[0].1 - 1000.0).abs() < 1e-4 && (at_max[1].1 - 0.0).abs() < 1e-6);
    }

    #[test]
    fn test_mid_side_split_mono_sub_isolation_below_120hz() {
        let sr = 48000.0f32;
        let mut side_hpf_a = SideHighPassFilter::new(240.0, sr);
        let mut side_hpf_b = SideHighPassFilter::new(240.0, sr);
        let (mut side_energy_sum, mut mid_energy_sum, mut count) = (0.0f64, 0.0f64, 0usize);
        for i in 0..8192 {
            let sub_wave = (TAU * 25.0 * (i as f32) / sr).sin();
            let (out_l, out_r) = MacroRackProcessor::process_mid_side_frame(
                sub_wave,
                sub_wave * 0.2,
                |mid| mid,
                |side| side_hpf_b.process(side_hpf_a.process(side)),
            );
            if i >= 2048 {
                let (out_mid, out_side) = encode_mid_side(out_l, out_r);
                mid_energy_sum += f64::from(out_mid) * f64::from(out_mid);
                side_energy_sum += f64::from(out_side) * f64::from(out_side);
                count += 1;
            }
        }
        let side_db = 20.0 * (side_energy_sum / (count as f64)).sqrt().max(1e-12).log10();
        let mid_rms = (mid_energy_sum / (count as f64)).sqrt();
        assert!(side_db < -80.0 && mid_rms > 0.4);
    }

    #[test]
    fn test_chain_selector_morph_constant_power_law() {
        for num_chains in 2..=MAX_PARALLEL_RACK_CHAINS {
            for step in 0..=100 {
                let (_, _, w_a, w_b) = MacroRackProcessor::compute_chain_selector_weights(
                    (step as f32) / 100.0,
                    num_chains,
                );
                assert!((w_a * w_a + w_b * w_b - 1.0).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn test_macro_rack_node_inverted_macros_and_linkwitz_riley_3way_flat_phase_null() {
        let sr = 48_000.0f32;
        let mut rack = MacroRackNode::new(sr, ParallelChainMode::Multiband3WaySplit);
        rack.activate(f64::from(sr), 1024);
        assert_eq!(rack.definition().name, "MacroRack");
        for &freq_hz in &[35.0f32, 120.0, 440.0, 1200.0, 2500.0, 8000.0, 16000.0] {
            GraphNode::reset(&mut rack);
            let (mut in_energy, mut out_energy, mut low_e, mut mid_e) =
                (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for n in 0..8192usize {
                let x = (TAU * freq_hz * (n as f32) / sr).sin();
                let ((ll, lr), (ml, mr), (hl, hr)) = rack.split_multiband_stereo_frame(x, x);
                let (sum_l, sum_r) = (ll + ml + hl, lr + mr + hr);
                assert!((sum_l - sum_r).abs() < 1e-6);
                if n >= 2048 {
                    in_energy += f64::from(x * x);
                    out_energy += f64::from(sum_l * sum_l);
                    low_e += f64::from(ll * ll);
                    mid_e += f64::from(ml * ml);
                }
            }
            if (freq_hz - 35.0).abs() < 1e-3 {
                assert!(low_e > mid_e * 200.0);
            }
            let err_db = (10.0 * (out_energy / in_energy).log10()).abs();
            assert!(err_db < 0.05, "Error at {freq_hz} Hz was {err_db:.5} dB");
        }
        rack.add_target(spec(0, 1, 0, 200.0, 4000.0, false, 0.0));
        rack.add_target(spec(0, 2, 1, 0.1, 0.8, true, 0.0));
        rack.set_macro(0, 0.0);
        let at_zero = rack.evaluate_all_targets();
        assert!((at_zero[0].1 - 200.0).abs() < 1e-4 && (at_zero[1].1 - 0.8).abs() < 1e-5);
        rack.set_macro(0, 1.0);
        let at_one = rack.evaluate_all_targets();
        assert!((at_one[0].1 - 4000.0).abs() < 1e-4 && (at_one[1].1 - 0.1).abs() < 1e-5);
    }

    #[test]
    fn test_macro_rack_survives_non_finite_parameters() {
        let mut rack = MacroRackNode::new(48_000.0, ParallelChainMode::Multiband3WaySplit);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 2, 0);
        for name in [
            "low_crossover",
            "high_crossover",
            "chain_selector",
            "macro_1",
        ] {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                rack.set_parameter(name, DataValue::Control(bad));
                let mut out = rack.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
                if let Some(buf) = out.take_audio(0, &mut pool) {
                    assert!(buf.as_raw().iter().all(|s| s.is_finite()));
                    pool.return_audio_buffer(buf);
                }
                pool.return_data_batch(out);
            }
        }
    }
}
