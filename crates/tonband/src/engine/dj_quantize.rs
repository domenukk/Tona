extern crate alloc;
use alloc::vec::Vec;

use crate::graph::ProcessContext;

const DEFAULT_BEATS_PER_BAR: u16 = 4;
const SECONDS_PER_MINUTE: f32 = 60.0;
const F64_SIGN_MASK: u64 = 1_u64 << 63;
const F64_EXP_SHIFT: u32 = 52;
const F64_EXP_MASK: u64 = 0x7FF;
const F64_MANT_MASK: u64 = 0x000F_FFFF_FFFF_FFFF;
const F64_IMPLICIT_ONE: u64 = 0x0010_0000_0000_0000;
const F64_EXP_BIAS: i32 = 1023;
const MAX_WHOLE_BEAT_SHIFT: i32 = 32;
const Q52_TO_Q24_SHIFT: u32 = 28;
const Q24_ROUND_HALF: u64 = 1_u64 << (Q52_TO_Q24_SHIFT - 1);
const Q24_ONE: u64 = 1_u64 << 24;
const INV_24BIT_SCALE: f32 = 1.0 / 16_777_216.0;

/// Resolves the active time-signature numerator at `beat_position` using pure `f32` comparisons
/// (`0` Cortex-M33 `__aeabi_dcmp*` soft-float calls).
#[inline]
#[must_use]
fn beats_per_bar_at(time_sig_map: &[(f64, u16, u16)], beat_position: f32) -> u32 {
    if time_sig_map.is_empty() {
        return u32::from(DEFAULT_BEATS_PER_BAR);
    }
    if time_sig_map.len() == 1 {
        return u32::from(time_sig_map[0].1);
    }
    let idx = time_sig_map
        .partition_point(|&(b, _, _)| crate::fast_math::f64_to_f32_soft_free(b) <= beat_position);
    let num = if idx == 0 {
        time_sig_map[0].1
    } else {
        time_sig_map[idx - 1].1
    };
    u32::from(num)
}

/// Decomposes a non-negative `f64` beat position `< 2^32` into `(whole_beats, frac_beat)` in
/// `[0.0, 1.0)` with full 24-bit sub-beat precision and zero `f64` instructions.
#[inline]
#[must_use]
fn split_nonneg_f64_beats(bar_beat: f64) -> Option<(u32, f32)> {
    let bits = bar_beat.to_bits();
    if (bits & F64_SIGN_MASK) != 0 {
        return None;
    }
    let exp = ((bits >> F64_EXP_SHIFT) & F64_EXP_MASK) as i32;
    if exp == (F64_EXP_MASK as i32) {
        return None;
    }
    if exp == 0 {
        return Some((0, 0.0));
    }
    let unbiased = exp - F64_EXP_BIAS;
    if unbiased < 0 {
        let frac = crate::fast_math::f64_to_f32_soft_free(bar_beat);
        return if frac >= 1.0 {
            Some((1, 0.0))
        } else {
            Some((0, frac))
        };
    }
    if unbiased >= MAX_WHOLE_BEAT_SHIFT {
        return None;
    }
    let shift = unbiased as u32;
    let sig53 = F64_IMPLICIT_ONE | (bits & F64_MANT_MASK);
    let frac_bits_width = F64_EXP_SHIFT - shift;
    let whole = (sig53 >> frac_bits_width) as u32;
    let frac_mask = (1_u64 << frac_bits_width) - 1;
    let frac_q52 = (sig53 & frac_mask) << shift;
    let rounded_q24 = (frac_q52 + Q24_ROUND_HALF) >> Q52_TO_Q24_SHIFT;
    if rounded_q24 >= Q24_ONE {
        whole.checked_add(1).map(|next_whole| (next_whole, 0.0))
    } else {
        Some((whole, (rounded_q24 as u32) as f32 * INV_24BIT_SCALE))
    }
}

/// Computes remaining beats until the next `interval_beats` boundary without `f64` arithmetic.
#[inline]
#[must_use]
fn beats_until_boundary(
    split_beats: Option<(u32, f32)>,
    current_beat_f32: f32,
    interval_beats: u32,
) -> Option<f32> {
    if interval_beats == 0 {
        return None;
    }
    if let Some((whole, frac)) = split_beats {
        let rem = whole % interval_beats;
        if frac == 0.0 {
            if rem == 0 {
                Some(0.0)
            } else {
                Some((interval_beats - rem) as f32)
            }
        } else {
            Some(((interval_beats - 1 - rem) as f32) + (1.0 - frac))
        }
    } else {
        let iv = interval_beats as f32;
        let next_boundary = libm::ceilf(current_beat_f32 / iv) * iv;
        Some(next_boundary - current_beat_f32)
    }
}

/// Defines the quantize boundary for clip/cell launching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantizeBoundary {
    None,
    Beat(u8), // e.g. 1 Beat, 2 Beats
    Bar(u8),  // e.g. 1 Bar, 4 Bars
}

/// A deferred trigger event waiting for the correct playback phase boundary.
#[derive(Debug, Clone)]
pub struct DeferredLaunch {
    pub slot_idx: usize,
    pub boundary: QuantizeBoundary,
    pub triggered_at_samples: u64,
}

#[derive(Debug, Clone)]
pub struct DjQuantizer {
    pub deferred_launches: Vec<DeferredLaunch>,
}

impl Default for DjQuantizer {
    fn default() -> Self {
        Self::new()
    }
}

impl DjQuantizer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            deferred_launches: Vec::with_capacity(16),
        }
    }

    /// Schedule a slot launch to occur at the specified boundary.
    pub fn schedule_launch(
        &mut self,
        slot_idx: usize,
        boundary: QuantizeBoundary,
        current_time_samples: u64,
    ) {
        if boundary == QuantizeBoundary::None {
            // Immediate launch logic could go directly here, but usually caller handles it
            return;
        }

        // Only keep the most recent trigger for a slot
        self.deferred_launches.retain(|l| l.slot_idx != slot_idx);

        self.deferred_launches.push(DeferredLaunch {
            slot_idx,
            boundary,
            triggered_at_samples: current_time_samples,
        });
    }

    /// Process the current transport phase to determine if any deferred launches should fire now,
    /// writing `(slot_idx, sample_idx)` pairs into `triggers_to_fire` without allocating.
    pub fn process_block_into(
        &mut self,
        context: &ProcessContext,
        frames: usize,
        triggers_to_fire: &mut Vec<(usize, usize)>,
    ) {
        triggers_to_fire.clear();
        if self.deferred_launches.is_empty() {
            return;
        }

        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        let bpm = context.transport.bpm;
        if !(bpm > 0.0 && bpm.is_finite()) {
            return;
        }
        let samples_per_beat = (SECONDS_PER_MINUTE / bpm) * sample_rate;

        let current_beat_f32 = crate::fast_math::f64_to_f32_soft_free(context.transport.bar_beat);
        let split_beats = split_nonneg_f64_beats(context.transport.bar_beat);
        let beats_per_bar = beats_per_bar_at(&context.transport.time_sig_map, current_beat_f32);
        let frames_f32 = frames as f32;

        self.deferred_launches.retain(|launch| {
            let fire_sample = match launch.boundary {
                QuantizeBoundary::Beat(b) => {
                    beats_until_boundary(split_beats, current_beat_f32, u32::from(b)).and_then(
                        |beats_until| {
                            let samples_until = beats_until * samples_per_beat;
                            (samples_until < frames_f32)
                                .then(|| libm::roundf(samples_until).max(0.0) as usize)
                        },
                    )
                }
                QuantizeBoundary::Bar(b) => {
                    let bar_interval = u32::from(b).saturating_mul(beats_per_bar);
                    beats_until_boundary(split_beats, current_beat_f32, bar_interval).and_then(
                        |beats_until| {
                            let samples_until = beats_until * samples_per_beat;
                            (samples_until < frames_f32)
                                .then(|| libm::roundf(samples_until).max(0.0) as usize)
                        },
                    )
                }
                QuantizeBoundary::None => Some(0),
            };

            if let Some(sample_idx) = fire_sample {
                triggers_to_fire.push((launch.slot_idx, sample_idx));
                false // Remove from deferred list
            } else {
                true // Keep waiting
            }
        });
    }

    /// Process the current transport phase to determine if any deferred launches should fire now.
    /// Returns a list of slot indices that should be launched at the given sample index within the current block.
    pub fn process_block(
        &mut self,
        context: &ProcessContext,
        frames: usize,
    ) -> Vec<(usize, usize)> {
        let mut triggers_to_fire = Vec::new();
        self.process_block_into(context, frames, &mut triggers_to_fire);
        triggers_to_fire
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec};

    use super::*;
    use crate::graph::{
        NodeId, Transport,
        context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
    };

    fn make_ctx(transport: &Transport, sample_rate: f64) -> ProcessContext<'_> {
        ProcessContext {
            sample_rate,
            transport,
            delta_time: 512.0 / sample_rate as f32,
            channels: 2,
            node_id: NodeId::default(),
            precision: ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            visualizer_config: VisualizerConfig::default(),
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
            budget_start_time: None,
            budget_micros: u64::MAX,
            hardware_input: None,
            realtime_safety_checks: false,
            param_slices: &EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            active_take: None,
        }
    }

    #[test]
    fn test_dj_quantizer_beat_and_bar_boundaries_match_sample_accuracy() {
        let mut transport = Transport::default();
        transport.bpm = 120.0; // 24_000 samples/beat at 48 kHz
        transport.bar_beat = 3.995; // 0.005 beats = 120 samples before bar 1 (beat 4.0)
        let ctx = make_ctx(&transport, 48_000.0);

        let mut q = DjQuantizer::new();
        q.schedule_launch(0, QuantizeBoundary::Beat(1), 0);
        q.schedule_launch(1, QuantizeBoundary::Bar(1), 0);
        q.schedule_launch(2, QuantizeBoundary::Bar(2), 0);

        let fired = q.process_block(&ctx, 512);
        assert_eq!(fired, vec![(0, 120), (1, 120)]);
        assert_eq!(q.deferred_launches.len(), 1);
        assert_eq!(q.deferred_launches[0].slot_idx, 2);
    }

    #[test]
    fn test_dj_quantizer_retains_precision_at_large_bar_beat_and_custom_time_sig() {
        let mut transport = Transport::default();
        transport.bpm = 120.0;
        transport.time_sig_map = Arc::new(vec![(0.0, 4, 4), (16.0, 3, 4)]);
        // 300_002.995 is 0.005 beats (120 samples) before beat 300_003 (multiple of 3 in 3/4)
        transport.bar_beat = 300_002.995;
        let ctx = make_ctx(&transport, 48_000.0);

        let mut q = DjQuantizer::new();
        q.schedule_launch(5, QuantizeBoundary::Bar(1), 0);
        let fired = q.process_block(&ctx, 512);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].0, 5);
        assert!(
            fired[0].1.abs_diff(120) <= 1,
            "expected ~120 samples at large bar_beat, got {}",
            fired[0].1
        );
    }
}
