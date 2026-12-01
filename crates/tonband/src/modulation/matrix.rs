//! Universal Bitwig-Style Modulation Matrix & Telemetry Engine.
//!
//! Evaluates modulation connections between dynamic sources (LFOs, MSEGs, Followers, Macros)
//! and destination node parameters with zero heap allocation on the audio hot-path,
//! generating 60 FPS modulation arc telemetry for UI visualization.

use alloc::vec::Vec;
use core::fmt::Debug;

use serde::{Deserialize, Serialize};

/// Maximum number of active modulation routes evaluated per audio graph.
pub const MAX_MODULATION_ROUTES: usize = 64;

/// Strongly typed modulation source identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModSourceId {
    /// Low Frequency Oscillator (0..15).
    Lfo(u8),
    /// Multi-Segment Envelope Generator (0..15).
    Mseg(u8),
    /// Audio envelope follower / sidechain tap (0..15).
    Follower(u8),
    /// Random / sample & hold / Turing generator (0..15).
    Random(u8),
    /// Macro performance knob (0..15).
    Macro(u8),
    /// MIDI Note Velocity.
    MidiVelocity,
    /// MIDI Pitch Bend.
    MidiPitchBend,
    /// MIDI Modulation Wheel (CC1).
    MidiModWheel,
    /// MIDI Channel Pressure / Aftertouch.
    MidiPressure,
    /// MIDI Timbre / Slide (CC74).
    MidiTimbre,
}

/// Strongly typed modulation destination parameter on an audio node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModTargetId {
    /// Audio graph node identifier.
    pub node_id: u32,
    /// Target parameter index on the node.
    pub param_index: u32,
}

/// Individual modulation route in the matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModRoute {
    /// Modulation source.
    pub source: ModSourceId,
    /// Modulation target.
    pub target: ModTargetId,
    /// Modulation depth amount in `[-1.0, 1.0]`.
    pub amount: f32,
    /// Whether modulation is bipolar (`[-amount, +amount]`) or unipolar (`[0.0, amount]`).
    pub is_bipolar: bool,
    /// Whether this route is currently enabled.
    pub is_active: bool,
}

/// 60 FPS modulation arc telemetry packet sent to the UI to render Bitwig-style rings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModArcTelemetry {
    /// Target node ID.
    pub node_id: u32,
    /// Target parameter index.
    pub param_index: u32,
    /// Unmodulated base parameter value in `[0.0, 1.0]`.
    pub base_value: f32,
    /// Instantaneous modulated value in `[0.0, 1.0]`.
    pub current_value: f32,
    /// Minimum excursion bound in `[0.0, 1.0]`.
    pub min_bound: f32,
    /// Maximum excursion bound in `[0.0, 1.0]`.
    pub max_bound: f32,
}

/// Centralized modulation routing matrix.
#[derive(Debug, Clone, Default)]
pub struct ModulationMatrix {
    pub routes: Vec<ModRoute>,
}

impl ModulationMatrix {
    #[must_use]
    pub fn new() -> Self {
        let routes = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
            Vec::new()
        } else {
            Vec::with_capacity(MAX_MODULATION_ROUTES)
        };
        Self { routes }
    }

    /// Adds or updates a modulation route.
    pub fn set_route(&mut self, route: ModRoute) {
        if let Some(existing) = self
            .routes
            .iter_mut()
            .find(|r| r.source == route.source && r.target == route.target)
        {
            *existing = route;
        } else if self.routes.len() < MAX_MODULATION_ROUTES {
            if self.routes.capacity() == 0 {
                self.routes.reserve_exact(MAX_MODULATION_ROUTES);
            }
            self.routes.push(route);
        }
    }

    /// Removes a modulation route between a source and a target.
    pub fn remove_route(&mut self, source: ModSourceId, target: ModTargetId) {
        self.routes
            .retain(|r| !(r.source == source && r.target == target));
    }

    /// Clears all routes targeting a specific node.
    pub fn clear_routes_for_node(&mut self, node_id: u32) {
        self.routes.retain(|r| r.target.node_id != node_id);
    }

    /// Computes the net modulated parameter value and telemetry bounds.
    #[must_use]
    pub fn compute_target_value(
        &self,
        target: ModTargetId,
        base_value: f32,
        get_source_value: impl Fn(ModSourceId) -> f32,
    ) -> (f32, ModArcTelemetry) {
        let mut delta_sum = 0.0f32;
        let mut min_bound = base_value;
        let mut max_bound = base_value;

        for route in &self.routes {
            if !route.is_active || route.target != target {
                continue;
            }

            let src_val = get_source_value(route.source);
            let effective_mod = if route.is_bipolar {
                src_val * route.amount
            } else {
                f32::midpoint(src_val, 1.0) * route.amount
            };

            delta_sum += effective_mod;

            let mod_reach = route.amount.abs();
            if route.is_bipolar {
                min_bound = (min_bound - mod_reach).clamp(0.0, 1.0);
                max_bound = (max_bound + mod_reach).clamp(0.0, 1.0);
            } else if route.amount >= 0.0 {
                max_bound = (max_bound + route.amount).clamp(0.0, 1.0);
            } else {
                min_bound = (min_bound + route.amount).clamp(0.0, 1.0);
            }
        }

        let current_value = (base_value + delta_sum).clamp(0.0, 1.0);
        let telemetry = ModArcTelemetry {
            node_id: target.node_id,
            param_index: target.param_index,
            base_value,
            current_value,
            min_bound,
            max_bound,
        };

        (current_value, telemetry)
    }

    /// Evaluates a batch of `(ModTargetId, base_value)` targets in-place into caller-provided
    /// `out_values` and `out_telemetry` slices with zero heap allocations.
    ///
    /// Returns the number of targets evaluated.
    pub fn evaluate_block_zero_alloc(
        &self,
        targets: &[(ModTargetId, f32)],
        out_values: &mut [f32],
        out_telemetry: &mut [ModArcTelemetry],
        get_source_value: impl Fn(ModSourceId) -> f32,
    ) -> usize {
        let count = targets.len().min(out_values.len()).min(out_telemetry.len());
        for i in 0..count {
            let (target, base_value) = targets[i];
            let (val, telem) = self.compute_target_value(target, base_value, &get_source_value);
            out_values[i] = val;
            out_telemetry[i] = telem;
        }
        count
    }
}

/// Multi-target Macro knob destination with custom `[min_val, max_val]` bounds, range inversion, and curve tension.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MacroTargetSpec {
    /// Macro knob index (`0..15`).
    pub macro_index: u8,
    /// Destination node and parameter.
    pub target: ModTargetId,
    /// Output parameter value when macro is at `0.0` (or `1.0` if `inverted`).
    pub min_val: f32,
    /// Output parameter value when macro is at `1.0` (or `0.0` if `inverted`).
    pub max_val: f32,
    /// When `true`, turning the macro clockwise (`0.0 -> 1.0`) sweeps from `max_val` down to `min_val`.
    pub inverted: bool,
    /// Non-linear curve tension in `[-1.0, 1.0]` (`0.0` = linear).
    #[serde(default)]
    pub curve_tension: f32,
}

impl MacroTargetSpec {
    /// Evaluates the target parameter value for a normalized macro knob position `macro_pos` in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn evaluate(&self, macro_pos: f32) -> f32 {
        let t = macro_pos.clamp(0.0, 1.0);
        let effective_t = if self.inverted { 1.0 - t } else { t };
        let shaped_t = if self.curve_tension.abs() <= 1e-5 {
            effective_t
        } else {
            let k = self.curve_tension.clamp(-0.95, 0.95);
            let denom = (1.0 - k * (2.0 * effective_t - 1.0)).max(1e-6);
            ((1.0 - k) * effective_t / denom).clamp(0.0, 1.0)
        };
        self.min_val + shaped_t * (self.max_val - self.min_val)
    }
}

/// Encodes stereo `(left, right)` samples into Mid/Side `(mid, side)` using constant-power $\frac{1}{\sqrt{2}}$ scaling.
#[inline]
#[must_use]
pub fn encode_mid_side(left: f32, right: f32) -> (f32, f32) {
    const INV_SQRT2: f32 = core::f32::consts::FRAC_1_SQRT_2;
    ((left + right) * INV_SQRT2, (left - right) * INV_SQRT2)
}

/// Decodes Mid/Side `(mid, side)` samples back into stereo `(left, right)` with exact reconstruction.
#[inline]
#[must_use]
pub fn decode_mid_side(mid: f32, side: f32) -> (f32, f32) {
    const INV_SQRT2: f32 = core::f32::consts::FRAC_1_SQRT_2;
    ((mid + side) * INV_SQRT2, (mid - side) * INV_SQRT2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_modulation_matrix_bipolar_and_unipolar_math() {
        let mut matrix = ModulationMatrix::new();
        let target = ModTargetId {
            node_id: 10,
            param_index: 0,
        };

        // 1. Add bipolar LFO 0 route (amount = 0.20)
        matrix.set_route(ModRoute {
            source: ModSourceId::Lfo(0),
            target,
            amount: 0.20,
            is_bipolar: true,
            is_active: true,
        });

        // Test at LFO peak (+1.0)
        let (val_peak, telem_peak) = matrix.compute_target_value(target, 0.50, |src| {
            if src == ModSourceId::Lfo(0) { 1.0 } else { 0.0 }
        });
        assert!((val_peak - 0.70).abs() < 1e-6);
        assert!((telem_peak.min_bound - 0.30).abs() < 1e-6);
        assert!((telem_peak.max_bound - 0.70).abs() < 1e-6);

        // Test at LFO trough (-1.0)
        let (val_trough, _) = matrix.compute_target_value(target, 0.50, |src| {
            if src == ModSourceId::Lfo(0) {
                -1.0
            } else {
                0.0
            }
        });
        assert!((val_trough - 0.30).abs() < 1e-6);
    }

    #[test]
    fn test_macro_rack_inverted_multi_target_modulation() {
        let cutoff_spec = MacroTargetSpec {
            macro_index: 0,
            target: ModTargetId {
                node_id: 1,
                param_index: 0,
            },
            min_val: 200.0,
            max_val: 8000.0,
            inverted: false,
            curve_tension: 0.0,
        };
        let drive_inverted_spec = MacroTargetSpec {
            macro_index: 0,
            target: ModTargetId {
                node_id: 2,
                param_index: 1,
            },
            min_val: 0.0,
            max_val: 1.0,
            inverted: true,
            curve_tension: 0.0,
        };

        // At Macro 1 = 0.0 -> Cutoff = 200 Hz, Inverted Drive = 1.0
        assert!((cutoff_spec.evaluate(0.0) - 200.0).abs() < 1e-4);
        assert!((drive_inverted_spec.evaluate(0.0) - 1.0).abs() < 1e-6);

        // At Macro 1 = 1.0 -> Cutoff = 8000 Hz, Inverted Drive = 0.0
        assert!((cutoff_spec.evaluate(1.0) - 8000.0).abs() < 1e-4);
        assert!((drive_inverted_spec.evaluate(1.0) - 0.0).abs() < 1e-6);

        // Verify Mid/Side exact unity roundtrip
        let (m, s) = encode_mid_side(0.75, -0.25);
        let (l, r) = decode_mid_side(m, s);
        assert!((l - 0.75).abs() < 1e-6);
        assert!((r - (-0.25)).abs() < 1e-6);
    }

    #[test]
    fn test_universal_modulator_matrix_drives_synth_and_emits_telemetry_arcs() {
        use crate::modulation::mseg::CurveEnvelopeModulator;

        let mut matrix = ModulationMatrix::new();
        let cutoff_target = ModTargetId {
            node_id: 1,
            param_index: 0,
        };
        let reverb_mix_target = ModTargetId {
            node_id: 2,
            param_index: 3,
        };

        matrix.set_route(ModRoute {
            source: ModSourceId::Mseg(0),
            target: cutoff_target,
            amount: 0.40,
            is_bipolar: true,
            is_active: true,
        });
        matrix.set_route(ModRoute {
            source: ModSourceId::Macro(0),
            target: reverb_mix_target,
            amount: 0.60,
            is_bipolar: true,
            is_active: true,
        });

        let inverted_macro_spec = MacroTargetSpec {
            macro_index: 0,
            target: reverb_mix_target,
            min_val: 0.0,
            max_val: 1.0,
            inverted: true,
            curve_tension: 0.0,
        };

        let mseg = CurveEnvelopeModulator::new();
        let targets = [(cutoff_target, 0.35_f32), (reverb_mix_target, 0.25_f32)];
        let mut out_values = [0.0_f32; 2];
        let mut out_telemetry = [ModArcTelemetry {
            node_id: 0,
            param_index: 0,
            base_value: 0.0,
            current_value: 0.0,
            min_bound: 0.0,
            max_bound: 0.0,
        }; 2];

        for step in 0..=16 {
            let phase = (step as f32) / 16.0;
            let mseg_val = mseg.evaluate_at_phase(phase);
            let macro_shaped = inverted_macro_spec.evaluate(phase);

            let count = matrix.evaluate_block_zero_alloc(
                &targets,
                &mut out_values,
                &mut out_telemetry,
                |src| match src {
                    ModSourceId::Mseg(0) => mseg_val,
                    ModSourceId::Macro(0) => macro_shaped,
                    _ => 0.0,
                },
            );
            assert_eq!(count, 2);

            let expected_cutoff = (0.35 + mseg_val * 0.40).clamp(0.0, 1.0);
            let expected_reverb = (0.25 + macro_shaped * 0.60).clamp(0.0, 1.0);

            assert!((out_values[0] - expected_cutoff).abs() < 1e-4);
            assert!((out_values[1] - expected_reverb).abs() < 1e-4);
            assert!((out_telemetry[0].current_value - out_values[0]).abs() < 1e-4);
            assert!((out_telemetry[1].current_value - out_values[1]).abs() < 1e-4);
            assert_eq!(out_telemetry[0].node_id, 1);
            assert_eq!(out_telemetry[1].node_id, 2);
            assert!(out_telemetry[0].min_bound <= out_telemetry[0].current_value + 1e-5);
            assert!(out_telemetry[0].max_bound >= out_telemetry[0].current_value - 1e-5);
        }
    }
}
