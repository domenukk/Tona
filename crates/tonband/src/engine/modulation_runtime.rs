//! Real-time indexed modulation bank runtime for [`crate::engine::AudioThreadState`].
//!
//! Owns 16 independent LFOs, 16 MSEG envelopes, 16 envelope followers, 16 deterministic
//! `fast_rands` random generators, MIDI expression sources, and unmodulated base parameter
//! tracking with zero heap allocation and zero string parameter lookups on the audio thread.

use alloc::boxed::Box;

use fast_rands::{Rand, StdRand};

use crate::{
    graph::{DenseNodeId, GraphNode},
    modulation::{
        CurveEnvelopeModulator, LfoModulator, LfoWaveform, MAX_MODULATION_ROUTES, ModArcTelemetry,
        ModSourceId, ModTargetId, ModulationMatrix, SyncSubdivision,
    },
    telemetry::MAX_MODULATION_TELEMETRY_ENTRIES,
};

/// Number of independent indexed LFO modulators (`ModSourceId::Lfo(0..16)`).
pub const MAX_MOD_LFO_BANKS: usize = 16;
/// Number of independent indexed MSEG modulators (`ModSourceId::Mseg(0..16)`).
pub const MAX_MOD_MSEG_BANKS: usize = 16;
/// Number of independent indexed audio envelope followers (`ModSourceId::Follower(0..16)`).
pub const MAX_MOD_FOLLOWER_BANKS: usize = 16;
/// Number of independent indexed random / S&H generators (`ModSourceId::Random(0..16)`).
pub const MAX_MOD_RANDOM_BANKS: usize = 16;
/// Number of macro performance knobs (`ModSourceId::Macro(0..16)`).
pub const MAX_MOD_MACRO_BANKS: usize = 16;
/// Fixed inline telemetry capacity matching [`MAX_MODULATION_TELEMETRY_ENTRIES`].
pub const MAX_MOD_TELEMETRY_SLOTS: usize = MAX_MODULATION_TELEMETRY_ENTRIES;

const MIN_MOD_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MIN_MOD_BPM: f32 = 20.0;
const DEFAULT_RANDOM_RATE_HZ: f32 = 2.0;
const DEFAULT_MOD_RNG_SEED: u64 = 0x517C_C1B7_2722_0A95;
const NORMALIZED_MIN: f32 = 0.0;
const NORMALIZED_MAX: f32 = 1.0;
const NORMALIZED_MIDPOINT_FALLBACK: f32 = 0.5;
const MIN_RANGE_SPAN: f32 = 1.0e-6;
const BANK_INDEX_MASK: usize = 0x0F;
const U32_NORM_DIVISOR: f32 = u32::MAX as f32;

/// Configuration payload for an indexed LFO bank (`0..MAX_MOD_LFO_BANKS`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModulationLfoConfig {
    /// Target LFO bank index (`0..16`).
    pub lfo_index: u8,
    /// Periodic waveform shape.
    pub waveform: LfoWaveform,
    /// Whether rate is tempo-synced (`true`) or free-running in Hz (`false`).
    pub is_synced: bool,
    /// Metric subdivision used when `is_synced == true`.
    pub sync_rate: SyncSubdivision,
    /// Free-running oscillation frequency in Hz when `is_synced == false`.
    pub free_frequency_hz: f32,
}

/// Real-time MIDI expression modulation sources.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MidiExpressionState {
    /// Latest note-on velocity in `[0.0, 1.0]`.
    pub velocity: f32,
    /// Channel pressure / aftertouch in `[0.0, 1.0]`.
    pub aftertouch: f32,
    /// Modulation wheel (CC1) in `[0.0, 1.0]`.
    pub mod_wheel: f32,
    /// Pitch bend in `[-1.0, 1.0]`.
    pub pitch_bend: f32,
    /// Normalized note keytracking in `[-1.0, 1.0]` around middle C (MIDI 60).
    pub keytrack: f32,
    /// MPE slide / timbre (CC74) in `[0.0, 1.0]`.
    pub mpe_timbre: f32,
}

/// Block timing parameters passed into [`ModulationRuntime::step_and_apply`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulationStepContext {
    /// Number of audio frames processed in the current block.
    pub block_frames: usize,
    /// Active engine sample rate in Hz.
    pub sample_rate_hz: f32,
    /// Active transport tempo in BPM.
    pub bpm: f32,
    /// Active musical time signature `(numerator, denominator)`.
    pub time_sig: (u16, u16),
}

/// Pre-resolved range and index mapping for a modulation target slot (resolved off-RT).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulationTargetBinding {
    /// Slot identifier matched against [`ModTargetId::node_id`].
    pub slot_id: u32,
    /// Target node's dense index inside `AudioThreadState::nodes`.
    pub dense_node_id: DenseNodeId,
    /// Pre-resolved node-local parameter index used with `get_parameter_fast`/`set_parameter_fast`.
    pub param_index: u32,
    /// Minimum parameter value mapped from normalized `0.0`.
    pub min_val: f32,
    /// Maximum parameter value mapped from normalized `1.0`.
    pub max_val: f32,
}

/// Cached unmodulated base parameter value for one `(dense_node_id, param_index)` target.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BaseParamEntry {
    dense_node_id: DenseNodeId,
    param_index: u32,
    base_value: f32,
}

/// Indexed, `no_std`-compatible real-time modulation bank runtime.
#[derive(Debug, Clone)]
pub struct ModulationRuntime {
    /// 16 independent LFO modulators (`ModSourceId::Lfo(0..16)`).
    pub lfos: [LfoModulator; MAX_MOD_LFO_BANKS],
    /// 16 independent MSEG curve envelope modulators (`ModSourceId::Mseg(0..16)`).
    pub msegs: [CurveEnvelopeModulator; MAX_MOD_MSEG_BANKS],
    /// 16 audio envelope follower levels in `[0.0, 1.0]` (`ModSourceId::Follower(0..16)`).
    pub followers: [f32; MAX_MOD_FOLLOWER_BANKS],
    /// 16 deterministic stepped random / S&H values in `[-1.0, 1.0]` (`ModSourceId::Random(0..16)`).
    pub random_values: [f32; MAX_MOD_RANDOM_BANKS],
    /// Per-bank phase accumulators in `[0.0, 1.0)` for random S&H stepping.
    random_phases: [f32; MAX_MOD_RANDOM_BANKS],
    /// Per-bank update frequencies in Hz for random S&H generators.
    pub random_rates_hz: [f32; MAX_MOD_RANDOM_BANKS],
    /// Deterministic `fast_rands` PRNG driving all random modulation banks.
    rng: StdRand,
    /// Live MIDI expression source values (velocity, aftertouch, mod wheel, keytrack, MPE timbre).
    pub midi_expression: MidiExpressionState,
    /// Pre-resolved target bindings mapping slot IDs to `(dense_node_id, param_index, min, max)`.
    target_bindings: [Option<ModulationTargetBinding>; MAX_MODULATION_ROUTES],
    /// Number of populated target bindings.
    target_binding_count: usize,
    /// Cached unmodulated base parameter values per `(dense_node_id, param_index)`.
    base_param_values: [Option<BaseParamEntry>; MAX_MODULATION_ROUTES],
    /// Number of populated base parameter entries.
    base_param_count: usize,
}

impl Default for ModulationRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ModulationRuntime {
    /// Creates a fresh [`ModulationRuntime`] with 16 independent banks and deterministic RNG state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            lfos: core::array::from_fn(|_| LfoModulator::new()),
            msegs: if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
                core::array::from_fn(|_| CurveEnvelopeModulator::new_unallocated())
            } else {
                core::array::from_fn(|_| CurveEnvelopeModulator::new())
            },
            followers: [0.0; MAX_MOD_FOLLOWER_BANKS],
            random_values: [0.0; MAX_MOD_RANDOM_BANKS],
            random_phases: [0.0; MAX_MOD_RANDOM_BANKS],
            random_rates_hz: [DEFAULT_RANDOM_RATE_HZ; MAX_MOD_RANDOM_BANKS],
            rng: StdRand::with_seed(DEFAULT_MOD_RNG_SEED),
            midi_expression: MidiExpressionState::default(),
            target_bindings: [None; MAX_MODULATION_ROUTES],
            target_binding_count: 0,
            base_param_values: [None; MAX_MODULATION_ROUTES],
            base_param_count: 0,
        }
    }

    /// Configures one LFO bank (`0..16`) in place.
    pub const fn configure_lfo(&mut self, cfg: ModulationLfoConfig) {
        let idx = (cfg.lfo_index as usize) & BANK_INDEX_MASK;
        let lfo = &mut self.lfos[idx];
        lfo.waveform = cfg.waveform;
        lfo.is_synced = cfg.is_synced;
        lfo.sync_rate = cfg.sync_rate;
        lfo.free_frequency_hz = cfg.free_frequency_hz.max(0.0);
    }

    /// Feeds one envelope-follower bank (`0..16`) with an instantaneous rectified amplitude level.
    pub fn feed_follower(&mut self, bank_idx: u8, input_level: f32, attack: f32, release: f32) {
        let idx = (bank_idx as usize) & BANK_INDEX_MASK;
        let target = input_level.abs().clamp(NORMALIZED_MIN, NORMALIZED_MAX);
        let current = self.followers[idx];
        let coeff = if target > current {
            attack.clamp(NORMALIZED_MIN, NORMALIZED_MAX)
        } else {
            release.clamp(NORMALIZED_MIN, NORMALIZED_MAX)
        };
        self.followers[idx] = current + (target - current) * coeff;
    }

    /// Registers a pre-resolved target binding and returns its assigned slot index.
    pub fn bind_target(
        &mut self,
        dense_node_id: DenseNodeId,
        param_index: u32,
        min_val: f32,
        max_val: f32,
    ) -> usize {
        for (slot, entry) in self
            .target_bindings
            .iter_mut()
            .enumerate()
            .take(self.target_binding_count)
        {
            if let Some(binding) = entry
                && binding.dense_node_id == dense_node_id
                && binding.param_index == param_index
            {
                binding.min_val = min_val;
                binding.max_val = max_val;
                return slot;
            }
        }
        let slot = if self.target_binding_count < MAX_MODULATION_ROUTES {
            let idx = self.target_binding_count;
            self.target_binding_count += 1;
            idx
        } else {
            MAX_MODULATION_ROUTES - 1
        };
        self.target_bindings[slot] = Some(ModulationTargetBinding {
            slot_id: slot as u32,
            dense_node_id,
            param_index,
            min_val,
            max_val,
        });
        slot
    }

    /// Stores or updates the unmodulated base value for `(dense_node_id, param_index)`.
    pub fn set_base_param_value(
        &mut self,
        dense_node_id: DenseNodeId,
        param_index: u32,
        base_value: f32,
    ) {
        for entry in self
            .base_param_values
            .iter_mut()
            .take(self.base_param_count)
            .flatten()
        {
            if entry.dense_node_id == dense_node_id && entry.param_index == param_index {
                entry.base_value = base_value;
                return;
            }
        }
        let slot = if self.base_param_count < MAX_MODULATION_ROUTES {
            let idx = self.base_param_count;
            self.base_param_count += 1;
            idx
        } else {
            MAX_MODULATION_ROUTES - 1
        };
        self.base_param_values[slot] = Some(BaseParamEntry {
            dense_node_id,
            param_index,
            base_value,
        });
    }

    /// Updates an already-tracked base parameter value when the host/user edits that parameter.
    pub fn update_tracked_base_param_value(
        &mut self,
        dense_node_id: DenseNodeId,
        param_index: u32,
        new_value: f32,
    ) {
        for entry in self
            .base_param_values
            .iter_mut()
            .take(self.base_param_count)
            .flatten()
        {
            if entry.dense_node_id == dense_node_id && entry.param_index == param_index {
                entry.base_value = new_value;
                return;
            }
        }
    }

    /// Returns the stored unmodulated base parameter value for `(dense_node_id, param_index)`.
    #[must_use]
    pub fn get_base_param_value(
        &self,
        dense_node_id: DenseNodeId,
        param_index: u32,
    ) -> Option<f32> {
        for entry in self
            .base_param_values
            .iter()
            .take(self.base_param_count)
            .flatten()
        {
            if entry.dense_node_id == dense_node_id && entry.param_index == param_index {
                return Some(entry.base_value);
            }
        }
        None
    }

    /// Clears all cached base parameter values and target bindings referencing `dense_node_id`.
    pub fn clear_node(&mut self, dense_node_id: DenseNodeId) {
        let mut write = 0;
        for read in 0..self.base_param_count {
            if let Some(entry) = self.base_param_values[read]
                && entry.dense_node_id != dense_node_id
            {
                self.base_param_values[write] = Some(entry);
                write += 1;
            }
        }
        for slot in &mut self.base_param_values[write..self.base_param_count] {
            *slot = None;
        }
        self.base_param_count = write;

        for entry in self
            .target_bindings
            .iter_mut()
            .take(self.target_binding_count)
        {
            if entry.is_some_and(|b| b.dense_node_id == dense_node_id) {
                *entry = None;
            }
        }
    }

    /// Reads the current value of any [`ModSourceId`] from the indexed modulator banks.
    #[inline]
    #[must_use]
    pub const fn sample_source(
        &self,
        source: ModSourceId,
        mseg_outputs: &[f32; MAX_MOD_MSEG_BANKS],
        macros: &[f32; MAX_MOD_MACRO_BANKS],
    ) -> f32 {
        match source {
            ModSourceId::Lfo(idx) => self.lfos[(idx as usize) & BANK_INDEX_MASK].current_output,
            ModSourceId::Mseg(idx) => mseg_outputs[(idx as usize) & BANK_INDEX_MASK],
            ModSourceId::Follower(idx) => self.followers[(idx as usize) & BANK_INDEX_MASK],
            ModSourceId::Random(idx) => self.random_values[(idx as usize) & BANK_INDEX_MASK],
            ModSourceId::Macro(idx) => macros[(idx as usize) & BANK_INDEX_MASK],
            ModSourceId::MidiVelocity => self.midi_expression.velocity,
            ModSourceId::MidiPitchBend => self.midi_expression.pitch_bend,
            ModSourceId::MidiModWheel => self.midi_expression.mod_wheel,
            ModSourceId::MidiPressure => self.midi_expression.aftertouch,
            ModSourceId::MidiTimbre => self.midi_expression.mpe_timbre,
        }
    }

    /// Resolves `(dense_node_id, param_index, min_val, max_val)` for a route target with zero strings.
    #[must_use]
    fn resolve_target(&self, target: ModTargetId) -> (DenseNodeId, u32, f32, f32) {
        if let Some(Some(binding)) = self.target_bindings.get(target.node_id as usize)
            && (target.node_id as usize) < self.target_binding_count
            && binding.slot_id == target.node_id
        {
            let param_idx = if target.param_index == 0 {
                binding.param_index
            } else {
                target.param_index
            };
            return (
                binding.dense_node_id,
                param_idx,
                binding.min_val,
                binding.max_val,
            );
        }
        (
            target.node_id as usize,
            target.param_index,
            NORMALIZED_MIN,
            NORMALIZED_MAX,
        )
    }

    /// Draws one deterministic bipolar random value in `[-1.0, 1.0]` from `fast_rands`.
    #[inline]
    fn next_bipolar_random(&mut self) -> f32 {
        let bits = (self.rng.next() & u64::from(u32::MAX)) as u32;
        let norm = (bits as f32) / U32_NORM_DIVISOR;
        norm * 2.0 - 1.0
    }

    /// Advances active indexed modulators, evaluates active `matrix` routes around each target's
    /// true unmodulated base parameter value, writes `set_parameter_fast`, and fills `out_telemetry`.
    pub fn step_and_apply(
        &mut self,
        matrix: &ModulationMatrix,
        macros: &[f32; MAX_MOD_MACRO_BANKS],
        nodes: &mut [Option<Box<dyn GraphNode>>],
        step_ctx: ModulationStepContext,
        out_telemetry: &mut [ModArcTelemetry; MAX_MOD_TELEMETRY_SLOTS],
    ) -> usize {
        if matrix.routes.is_empty() {
            return 0;
        }

        let mut active_lfo_mask = 0u16;
        let mut active_mseg_mask = 0u16;
        let mut active_random_mask = 0u16;
        let mut unique_targets = [ModTargetId {
            node_id: 0,
            param_index: 0,
        }; MAX_MOD_TELEMETRY_SLOTS];
        let mut target_count = 0usize;

        for route in &matrix.routes {
            if !route.is_active {
                continue;
            }
            match route.source {
                ModSourceId::Lfo(idx) => {
                    active_lfo_mask |= 1u16 << ((idx as usize) & BANK_INDEX_MASK);
                }
                ModSourceId::Mseg(idx) => {
                    active_mseg_mask |= 1u16 << ((idx as usize) & BANK_INDEX_MASK);
                }
                ModSourceId::Random(idx) => {
                    active_random_mask |= 1u16 << ((idx as usize) & BANK_INDEX_MASK);
                }
                _ => {}
            }
            if !unique_targets[..target_count].contains(&route.target)
                && target_count < MAX_MOD_TELEMETRY_SLOTS
            {
                unique_targets[target_count] = route.target;
                target_count += 1;
            }
        }
        if target_count == 0 {
            return 0;
        }

        let sr = step_ctx.sample_rate_hz.max(MIN_MOD_SAMPLE_RATE_HZ);
        let clamped_bpm = step_ctx.bpm.max(MIN_MOD_BPM);
        let steps = step_ctx.block_frames.max(1);
        let (ts_num, ts_den) = step_ctx.time_sig;

        for (idx, lfo) in self.lfos.iter_mut().enumerate().take(MAX_MOD_LFO_BANKS) {
            if (active_lfo_mask & (1u16 << idx)) != 0 {
                for _ in 0..steps {
                    lfo.advance_sample_f32_with_time_sig(sr, clamped_bpm, ts_num, ts_den);
                }
            }
        }

        let mut mseg_outputs = [0.0f32; MAX_MOD_MSEG_BANKS];
        for (idx, mseg_out) in mseg_outputs.iter_mut().enumerate() {
            if (active_mseg_mask & (1u16 << idx)) != 0 {
                let mseg = &mut self.msegs[idx];
                let mut val = mseg.evaluate_at_phase(mseg.phase);
                for _ in 0..steps {
                    val = mseg.advance_sample_f32(sr, clamped_bpm);
                }
                *mseg_out = val;
            }
        }

        let steps_f32 = steps as f32;
        for idx in 0..MAX_MOD_RANDOM_BANKS {
            if (active_random_mask & (1u16 << idx)) != 0 {
                let phase_inc = (self.random_rates_hz[idx].max(0.0) / sr) * steps_f32;
                let next_phase = self.random_phases[idx] + phase_inc;
                if next_phase >= 1.0 {
                    self.random_phases[idx] = next_phase - crate::fast_math::floor_f32(next_phase);
                    self.random_values[idx] = self.next_bipolar_random();
                } else {
                    self.random_phases[idx] = next_phase;
                }
            }
        }

        for (i, &target) in unique_targets.iter().enumerate().take(target_count) {
            let (dense_id, param_idx, min_val, max_val) = self.resolve_target(target);
            let span = max_val - min_val;

            let raw_base = if let Some(cached) = self.get_base_param_value(dense_id, param_idx) {
                cached
            } else if let Some(live_val) = nodes
                .get(dense_id)
                .and_then(Option::as_ref)
                .and_then(|node| node.get_parameter_fast(param_idx))
            {
                self.set_base_param_value(dense_id, param_idx, live_val);
                live_val
            } else {
                min_val + NORMALIZED_MIDPOINT_FALLBACK * span
            };

            let base_norm = if span.abs() > MIN_RANGE_SPAN {
                ((raw_base - min_val) / span).clamp(NORMALIZED_MIN, NORMALIZED_MAX)
            } else {
                raw_base.clamp(NORMALIZED_MIN, NORMALIZED_MAX)
            };

            let (mod_norm, telem) = matrix.compute_target_value(target, base_norm, |src| {
                self.sample_source(src, &mseg_outputs, macros)
            });
            out_telemetry[i] = telem;

            let effective_val = min_val + mod_norm * span;
            if let Some(Some(node)) = nodes.get_mut(dense_id) {
                node.set_parameter_fast(param_idx, effective_val);
            }
        }

        target_count
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec};

    use crate::{
        commands::AudioCommand,
        engine::AudioThreadState,
        graph::{
            AudioBufferPool, DataBatch, DataValue, GraphNode, NodeDefinition, NodeId,
            ParameterDefinition, ProcessContext,
        },
        modulation::matrix::{ModArcTelemetry, ModRoute, ModSourceId, ModTargetId},
    };

    #[derive(Debug, Default)]
    struct CutoffTrackingNode {
        cutoff_hz: f32,
    }

    impl GraphNode for CutoffTrackingNode {
        crate::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            NodeDefinition::default()
        }

        fn parameters(&self) -> alloc::vec::Vec<ParameterDefinition> {
            vec![ParameterDefinition::new(
                "cutoff", "Cutoff", 200.0, 4_200.0, 1_000.0,
            )]
        }

        fn set_parameter(&mut self, name: &str, value: DataValue) {
            if name == "cutoff"
                && let DataValue::Control(v) = value
            {
                self.cutoff_hz = v;
            }
        }

        fn set_parameter_fast(&mut self, idx: u32, value: f32) {
            if idx == 0 {
                self.cutoff_hz = value;
            }
        }

        fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
            (idx == 0).then_some(self.cutoff_hz)
        }

        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            _frames: usize,
            _pool: &mut AudioBufferPool,
            _ctx: &ProcessContext,
        ) -> DataBatch {
            inputs
        }
    }

    #[test]
    fn test_audio_thread_state_evaluate_modulation_arcs_zero_alloc() {
        let mut state = AudioThreadState::new(2, 48_000.0);
        let t0 = ModTargetId {
            node_id: 1,
            param_index: 0,
        };
        let t1 = ModTargetId {
            node_id: 2,
            param_index: 1,
        };
        state.modulation_matrix.set_route(ModRoute {
            source: ModSourceId::Lfo(0),
            target: t0,
            amount: 0.30,
            is_bipolar: true,
            is_active: true,
        });
        state.modulation_matrix.set_route(ModRoute {
            source: ModSourceId::Macro(0),
            target: t1,
            amount: -0.40,
            is_bipolar: false,
            is_active: true,
        });

        let base_targets = [(t0, 0.50_f32), (t1, 0.80_f32)];
        let mut out_vals = [0.0_f32; 2];
        let mut out_telem = [ModArcTelemetry {
            node_id: 0,
            param_index: 0,
            base_value: 0.0,
            current_value: 0.0,
            min_bound: 0.0,
            max_bound: 0.0,
        }; 2];
        let mut macros = [0.0_f32; 16];
        macros[0] = 1.0;

        let count = state.evaluate_modulation_arcs(
            &base_targets,
            &mut out_vals,
            &mut out_telem,
            1.0,
            0.0,
            &macros,
        );
        assert_eq!(count, 2);
        assert!((out_vals[0] - 0.80).abs() < 1e-5);
        assert!((out_vals[1] - 0.40).abs() < 1e-5);
        assert_eq!(out_telem[0].node_id, 1);
        assert_eq!(out_telem[1].node_id, 2);
    }

    #[test]
    fn test_step_modulation_matrix_and_apply_modulates_node_parameter_and_emits_telemetry() {
        let mut state = AudioThreadState::new(2, 48_000.0);
        let synth_id = NodeId::new();
        assert!(state.handle_command(AudioCommand::SpawnNode(
            synth_id,
            Box::new(CutoffTrackingNode { cutoff_hz: 1_000.0 }),
        )));
        let slot = state.bind_modulation_target(0, "cutoff", 200.0, 4_200.0);
        assert_eq!(slot, 0);

        state.modulation_macros[0] = 1.0;
        state.modulation_matrix.set_route(ModRoute {
            source: ModSourceId::Macro(0),
            target: ModTargetId {
                node_id: 0,
                param_index: 0,
            },
            amount: 0.25,
            is_bipolar: true,
            is_active: true,
        });

        let telem = state.step_modulation_matrix_and_apply(128, 128.0);
        assert_eq!(telem.len(), 1);
        // True unmodulated base is 1000 Hz => (1000 - 200) / 4000 = 0.20 normalized; +0.25 => 0.45 => 2000 Hz.
        assert!((telem[0].base_value - 0.20).abs() < 1e-5);
        assert!((telem[0].current_value - 0.45).abs() < 1e-5);
        assert_eq!(state.last_modulation_count, 1);

        let tracked = state.nodes[0]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<CutoffTrackingNode>())
            .expect("CutoffTrackingNode must exist");
        assert!((tracked.cutoff_hz - 2_000.0).abs() < 1e-3);
    }
}
