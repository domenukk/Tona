use alloc::{boxed::Box, string::String};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBuffer, AudioBufferPool, DataValue, ProcessContext},
};

/// Number of channels in the modulation matrix (both input and output).
const CHANNEL_COUNT: usize = 16;

/// Default gain smoothing time in milliseconds.
const SMOOTH_TIME_MS: f32 = 5.0;

/// Threshold below which a route's smoothed gain snaps to its target (or zero).
const GAIN_SETTLE_EPSILON: f32 = 1.0e-8;

#[inline]
#[must_use]
const fn pow_usize_f32(mut base: f32, mut exp: usize) -> f32 {
    let mut result = 1.0_f32;
    while exp > 0 {
        if (exp & 1) != 0 {
            result *= base;
        }
        base *= base;
        exp >>= 1;
    }
    result
}

#[derive(Clone, Copy)]
struct BlockSmoothSpec {
    frames: usize,
    active_channels: usize,
    smooth_coeff: f32,
}

#[inline]
fn advance_smoother_closed_form(
    cur: &mut f32,
    target: f32,
    smooth_coeff: f32,
    frames: usize,
    block_retain: &mut Option<f32>,
) {
    if (*cur - target).abs() < GAIN_SETTLE_EPSILON {
        *cur = target;
    } else {
        let retain = *block_retain.get_or_insert_with(|| pow_usize_f32(1.0 - smooth_coeff, frames));
        let next = target + (*cur - target) * retain;
        *cur = if (next - target).abs() < GAIN_SETTLE_EPSILON {
            target
        } else {
            next
        };
    }
}

#[inline]
fn write_settled_route(out_slice: &mut [f32], in_slice: &[f32], gain: f32, polarity: PolarityMode) {
    if polarity == PolarityMode::Unipolar {
        for (dst, &src) in out_slice.iter_mut().zip(in_slice) {
            let sample = src * gain;
            *dst = if sample > 0.0 { sample } else { 0.0 };
        }
    } else {
        for (dst, &src) in out_slice.iter_mut().zip(in_slice) {
            *dst = src * gain;
        }
    }
}

#[inline]
fn accumulate_settled_route(
    out_slice: &mut [f32],
    in_slice: &[f32],
    gain: f32,
    polarity: PolarityMode,
) {
    if polarity == PolarityMode::Unipolar {
        for (dst, &src) in out_slice.iter_mut().zip(in_slice) {
            let sample = src * gain;
            if sample > 0.0 {
                *dst += sample;
            }
        }
    } else {
        for (dst, &src) in out_slice.iter_mut().zip(in_slice) {
            *dst += src * gain;
        }
    }
}

#[inline]
fn accumulate_smoothed_route(
    out_slice: &mut [f32],
    in_slice: &[f32],
    spec: BlockSmoothSpec,
    cur_gain: &mut f32,
    target_gain: f32,
    polarity: PolarityMode,
) {
    let mut gain = *cur_gain;
    let coeff = spec.smooth_coeff;
    let channels = spec.active_channels;
    let sample_count = out_slice.len().min(in_slice.len());

    if polarity == PolarityMode::Unipolar {
        for i in 0..spec.frames {
            gain += coeff * (target_gain - gain);
            if gain.abs() < GAIN_SETTLE_EPSILON {
                continue;
            }
            let base = i * channels;
            let end = (base + channels).min(sample_count);
            if base >= end {
                continue;
            }
            for (dst, &src) in out_slice[base..end].iter_mut().zip(&in_slice[base..end]) {
                let sample = src * gain;
                if sample > 0.0 {
                    *dst += sample;
                }
            }
        }
    } else {
        for i in 0..spec.frames {
            gain += coeff * (target_gain - gain);
            if gain.abs() < GAIN_SETTLE_EPSILON {
                continue;
            }
            let base = i * channels;
            let end = (base + channels).min(sample_count);
            if base >= end {
                continue;
            }
            for (dst, &src) in out_slice[base..end].iter_mut().zip(&in_slice[base..end]) {
                *dst += src * gain;
            }
        }
    }

    if (gain - target_gain).abs() < GAIN_SETTLE_EPSILON {
        gain = target_gain;
    }
    *cur_gain = gain;
}

pub use crate::graph::{PolarityMode, ScalingCurve};

/// Parse a matrix parameter coordinate `"m<row>_<col>"` without heap allocation or panicking.
#[inline]
fn parse_matrix_coord(name: &str) -> Option<(usize, usize)> {
    let stripped = name.strip_prefix('m')?;
    let (r_str, c_str) = stripped.split_once('_')?;
    let r = match r_str.parse::<usize>() {
        Ok(val) => val,
        Err(_err) => return None,
    };
    let c = match c_str.parse::<usize>() {
        Ok(val) => val,
        Err(_err) => return None,
    };
    if r < CHANNEL_COUNT && c < CHANNEL_COUNT {
        Some((r, c))
    } else {
        None
    }
}

/// Per-route configuration for the modulation matrix.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct RouteConfig {
    /// Scaling curve for this route.
    pub curve: ScalingCurve,
    /// Polarity mode for this route.
    pub polarity: PolarityMode,
}

impl Default for RouteConfig {
    fn default() -> Self {
        Self {
            curve: ScalingCurve::Linear,
            polarity: PolarityMode::Bipolar,
        }
    }
}

/// An audio-rate modulation matrix node.
///
/// Routes 16 audio inputs to 16 audio outputs with a gain matrix.
///
/// Features:
/// - **Bipolar/unipolar mode** per routing (clips negative values in unipolar mode)
/// - **Per-route gain smoothing** to avoid zipper noise during automation
/// - **Scaling curves** (linear, exponential, logarithmic) per route
/// - **Matrix preset save/load** via state serialization
/// - **Source muting** without disrupting the matrix configuration
#[audio_node]
#[node(
    name = "AudioModMatrix",
    doc = "docs/modules/audio_mod_matrix.md",
    manual_state,
    cannot_cluster
)]
#[group(name = "channel", count = "16")]
#[group_ports(r#in(Audio, prefix = "in", doc = "Audio Input"))]
#[outputs(out(Audio, required, count = "16", doc = "Audio Output"))]
#[parameter_grid(
    field = "matrix",
    rows = "16",
    cols = "16",
    prefix = "m",
    label = "Mod {col}->{row}",
    min = -10.0,
    max = 10.0,
    default = 0.0,
)]
#[derive(Debug, Clone)]
pub struct AudioModMatrixNode {
    /// The 16×16 gain matrix. `matrix[row][col]` controls how much of input
    /// `col` is mixed into output `row`.
    pub matrix: Box<[[f32; CHANNEL_COUNT]; CHANNEL_COUNT]>,
    /// Smoothed gain values for click-free automation.
    smoothed_gains: Box<[[f32; CHANNEL_COUNT]; CHANNEL_COUNT]>,
    /// Per-route configuration (scaling curve and polarity mode).
    pub route_config: Box<[[RouteConfig; CHANNEL_COUNT]; CHANNEL_COUNT]>,
    /// Source mute flags. When true, the source is muted without changing gains.
    pub source_muted: [bool; CHANNEL_COUNT],
    /// Smoothing coefficient (computed from sample rate).
    smooth_coeff: f32,
    /// Last sample rate used to compute `smooth_coeff`, avoiding per-block `fast_exp()`.
    last_sample_rate: f32,
    /// When true, `smoothed_gains` snaps to target on next process call.
    /// This avoids ramp-up artifacts when gains are set before first processing.
    needs_snap: bool,
}

impl Default for AudioModMatrixNode {
    fn default() -> Self {
        Self {
            matrix: Box::new([[0.0; CHANNEL_COUNT]; CHANNEL_COUNT]),
            smoothed_gains: Box::new([[0.0; CHANNEL_COUNT]; CHANNEL_COUNT]),
            route_config: Box::new(core::array::from_fn(|_| {
                core::array::from_fn(|_| RouteConfig::default())
            })),
            source_muted: [false; CHANNEL_COUNT],
            smooth_coeff: Self::compute_smooth_coeff(crate::constants::DEFAULT_SAMPLE_RATE),
            last_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            needs_snap: true,
        }
    }
}

impl AudioModMatrixNode {
    /// Compute smoothing coefficient from sample rate.
    #[inline]
    #[must_use]
    fn compute_smooth_coeff(sample_rate: f32) -> f32 {
        if sample_rate > 0.0 && SMOOTH_TIME_MS > 0.0 {
            1.0 - (-core::f32::consts::TAU / (SMOOTH_TIME_MS * 0.001 * sample_rate)).fast_exp()
        } else {
            1.0
        }
    }

    /// Precomputes the gain-smoothing coefficient for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = sample_rate as f32;
        if sr.is_finite() && (sr - self.last_sample_rate).abs() > f32::EPSILON {
            self.smooth_coeff = Self::compute_smooth_coeff(sr);
            self.last_sample_rate = sr;
        }
    }

    /// Set the scaling curve for a specific route.
    pub const fn set_route_curve(&mut self, row: usize, col: usize, curve: ScalingCurve) {
        if row < CHANNEL_COUNT && col < CHANNEL_COUNT {
            self.route_config[row][col].curve = curve;
        }
    }

    /// Set the polarity mode for a specific route.
    pub const fn set_route_polarity(&mut self, row: usize, col: usize, polarity: PolarityMode) {
        if row < CHANNEL_COUNT && col < CHANNEL_COUNT {
            self.route_config[row][col].polarity = polarity;
        }
    }

    /// Mute a source channel without altering the gain matrix.
    pub const fn mute_source(&mut self, channel: usize, muted: bool) {
        if channel < CHANNEL_COUNT {
            self.source_muted[channel] = muted;
        }
    }

    /// Check if a source channel is muted.
    #[must_use]
    pub const fn is_source_muted(&self, channel: usize) -> bool {
        channel < CHANNEL_COUNT && self.source_muted[channel]
    }

    #[inline]
    fn snap_all_gains(&mut self) {
        for r in 0..CHANNEL_COUNT {
            for c in 0..CHANNEL_COUNT {
                let raw_gain = self.matrix[r][c];
                let target = if raw_gain == 0.0 || self.source_muted[c] {
                    0.0
                } else {
                    self.route_config[r][c].curve.apply(raw_gain)
                };
                self.smoothed_gains[r][c] = target;
            }
        }
        self.needs_snap = false;
    }

    #[inline]
    fn advance_inactive_row(&mut self, row: usize, frames: usize, block_retain: &mut Option<f32>) {
        for c in 0..CHANNEL_COUNT {
            let raw_gain = self.matrix[row][c];
            let is_muted = self.source_muted[c];
            if (raw_gain == 0.0 || is_muted)
                && self.smoothed_gains[row][c].abs() < GAIN_SETTLE_EPSILON
            {
                self.smoothed_gains[row][c] = 0.0;
                continue;
            }
            let target = if is_muted {
                0.0
            } else {
                self.route_config[row][c].curve.apply(raw_gain)
            };
            advance_smoother_closed_form(
                &mut self.smoothed_gains[row][c],
                target,
                self.smooth_coeff,
                frames,
                block_retain,
            );
        }
    }

    #[inline]
    fn process_active_row(
        &mut self,
        row: usize,
        in_bufs: &[Option<AudioBuffer>; CHANNEL_COUNT],
        spec: BlockSmoothSpec,
        block_retain: &mut Option<f32>,
        pool: &mut AudioBufferPool,
    ) -> AudioBuffer {
        let mut buf = pool.get_audio_buffer(spec.frames, spec.active_channels);
        let out_raw = buf.as_raw_mut();
        let mut out_initialized = false;
        let max_samples = spec.frames * spec.active_channels;

        for (c, in_buf_opt) in in_bufs.iter().enumerate() {
            let raw_gain = self.matrix[row][c];
            let is_muted = self.source_muted[c];
            if (raw_gain == 0.0 || is_muted)
                && self.smoothed_gains[row][c].abs() < GAIN_SETTLE_EPSILON
            {
                self.smoothed_gains[row][c] = 0.0;
                continue;
            }

            let config = &self.route_config[row][c];
            let target_gain = if is_muted {
                0.0
            } else {
                config.curve.apply(raw_gain)
            };

            let Some(in_buf) = in_buf_opt else {
                advance_smoother_closed_form(
                    &mut self.smoothed_gains[row][c],
                    target_gain,
                    spec.smooth_coeff,
                    spec.frames,
                    block_retain,
                );
                continue;
            };

            let cur_gain = self.smoothed_gains[row][c];
            if target_gain.abs() < GAIN_SETTLE_EPSILON && cur_gain.abs() < GAIN_SETTLE_EPSILON {
                self.smoothed_gains[row][c] = 0.0;
                continue;
            }

            let in_raw = in_buf.as_raw();
            let polarity = config.polarity;
            let sample_count = max_samples.min(in_raw.len()).min(out_raw.len());

            if (target_gain - cur_gain).abs() < GAIN_SETTLE_EPSILON {
                self.smoothed_gains[row][c] = target_gain;
                if target_gain.abs() >= GAIN_SETTLE_EPSILON {
                    if out_initialized {
                        accumulate_settled_route(
                            &mut out_raw[..sample_count],
                            &in_raw[..sample_count],
                            target_gain,
                            polarity,
                        );
                    } else {
                        write_settled_route(
                            &mut out_raw[..sample_count],
                            &in_raw[..sample_count],
                            target_gain,
                            polarity,
                        );
                        if sample_count < out_raw.len() {
                            out_raw[sample_count..].fill(0.0);
                        }
                        out_initialized = true;
                    }
                }
                continue;
            }

            if !out_initialized {
                out_raw.fill(0.0);
                out_initialized = true;
            }

            accumulate_smoothed_route(
                &mut out_raw[..sample_count],
                &in_raw[..sample_count],
                spec,
                &mut self.smoothed_gains[row][c],
                target_gain,
                polarity,
            );
        }

        if !out_initialized {
            out_raw.fill(0.0);
        }

        buf
    }

    pub(crate) fn process(
        &mut self,
        inputs: AudioModMatrixNodeInputs,
        outputs: &mut AudioModMatrixNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let sr = context.sample_rate as f32;
        if sr.is_finite() && (sr - self.last_sample_rate).abs() > f32::EPSILON {
            self.smooth_coeff = Self::compute_smooth_coeff(sr);
            self.last_sample_rate = sr;
        }

        // On first process call, snap smoothed gains to target values so that
        // statically configured matrix gains apply instantly without ramp-up.
        if self.needs_snap {
            self.snap_all_gains();
        }

        let mut in_bufs: [Option<AudioBuffer>; CHANNEL_COUNT] = core::array::from_fn(|_i| None);
        let mut in_present_mask: u16 = 0;
        let mut active_channels = context.channels;

        for (i, ch) in inputs.channel.enumerate() {
            if i < CHANNEL_COUNT
                && let Some(buf) = ch.r#in
            {
                active_channels = active_channels.max(buf.channels());
                in_bufs[i] = Some(buf);
                in_present_mask |= 1_u16 << i;
            }
        }

        let spec = BlockSmoothSpec {
            frames,
            active_channels,
            smooth_coeff: self.smooth_coeff,
        };
        let mut block_retain: Option<f32> = None;
        let mut out_buffers: [Option<AudioBuffer>; CHANNEL_COUNT] = core::array::from_fn(|_i| None);

        for (r, out_slot) in out_buffers.iter_mut().enumerate() {
            let mut has_active_route = false;
            let mut has_pending_smoother = false;

            // Check if any route contributes to this output (including active ramp-down tails)
            for c in 0..CHANNEL_COUNT {
                let raw_gain = self.matrix[r][c];
                let is_muted = self.source_muted[c];
                let target_active = raw_gain != 0.0 && !is_muted;
                let cur_gain = self.smoothed_gains[r][c];
                let smoothing_tail = cur_gain.abs() >= GAIN_SETTLE_EPSILON;
                if target_active || smoothing_tail {
                    has_pending_smoother = true;
                    if (in_present_mask & (1_u16 << c)) != 0 {
                        has_active_route = true;
                        break;
                    }
                } else if cur_gain != 0.0 {
                    self.smoothed_gains[r][c] = 0.0;
                }
            }

            if !has_active_route {
                if has_pending_smoother {
                    self.advance_inactive_row(r, frames, &mut block_retain);
                }
                continue;
            }

            *out_slot = Some(self.process_active_row(r, &in_bufs, spec, &mut block_retain, pool));
        }

        // Return input buffers before allocating silent output buffers so LIFO pool
        // buckets immediately reuse L1/L2-warm buffers instead of cycling cold pages.
        for buf in in_bufs.into_iter().flatten() {
            pool.return_audio_buffer(buf);
        }

        for (i, slot) in out_buffers.iter_mut().enumerate() {
            if let Some(buf) = slot.take() {
                outputs.set_out(i, buf, pool);
            } else {
                let mut silent = pool.get_audio_buffer_zeroed(frames, active_channels);
                silent.silent = true;
                outputs.set_out(i, silent, pool);
            }
        }
    }

    /// Resets smoothed modulation gains and forces a clean target snap on the next block.
    pub fn reset_impl(&mut self) {
        self.smoothed_gains.fill([0.0; CHANNEL_COUNT]);
        self.needs_snap = true;
    }
}

/// Serializable state for `AudioModMatrixNode`, supporting preset save/load.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct AudioModMatrixState {
    /// The gain matrix values.
    pub matrix: [[f32; CHANNEL_COUNT]; CHANNEL_COUNT],
    /// Per-route scaling curve configuration.
    pub route_curves: [[ScalingCurve; CHANNEL_COUNT]; CHANNEL_COUNT],
    /// Per-route polarity mode configuration.
    pub route_polarities: [[PolarityMode; CHANNEL_COUNT]; CHANNEL_COUNT],
    /// Source mute flags.
    pub source_muted: [bool; CHANNEL_COUNT],
    /// Optional preset name for identification.
    pub preset_name: String,
}

impl Default for AudioModMatrixState {
    fn default() -> Self {
        Self {
            matrix: [[0.0; CHANNEL_COUNT]; CHANNEL_COUNT],
            route_curves: [[ScalingCurve::Linear; CHANNEL_COUNT]; CHANNEL_COUNT],
            route_polarities: [[PolarityMode::Bipolar; CHANNEL_COUNT]; CHANNEL_COUNT],
            source_muted: [false; CHANNEL_COUNT],
            preset_name: String::new(),
        }
    }
}

impl AudioModMatrixState {
    /// Create a new preset state with the given name and matrix configuration.
    #[must_use]
    pub fn new_preset(name: &str, matrix: [[f32; CHANNEL_COUNT]; CHANNEL_COUNT]) -> Self {
        Self {
            matrix,
            preset_name: String::from(name),
            ..Default::default()
        }
    }

    /// Apply this state as a preset to a node.
    pub fn apply_to_node(&self, node: &mut AudioModMatrixNode) {
        *node.matrix = self.matrix;
        node.source_muted = self.source_muted;
        for r in 0..CHANNEL_COUNT {
            for c in 0..CHANNEL_COUNT {
                node.route_config[r][c].curve = self.route_curves[r][c];
                node.route_config[r][c].polarity = self.route_polarities[r][c];
            }
        }
        // Snap smoothed gains to new target values on next process call.
        node.needs_snap = true;
    }

    /// Capture current node state into a preset.
    #[must_use]
    pub fn capture_from_node(node: &AudioModMatrixNode, name: &str) -> Self {
        let mut state = Self {
            matrix: *node.matrix,
            source_muted: node.source_muted,
            preset_name: String::from(name),
            ..Default::default()
        };
        for r in 0..CHANNEL_COUNT {
            for c in 0..CHANNEL_COUNT {
                state.route_curves[r][c] = node.route_config[r][c].curve;
                state.route_polarities[r][c] = node.route_config[r][c].polarity;
            }
        }
        state
    }
}

crate::impl_node_state!(AudioModMatrixState, "AudioModMatrix", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        let (r, c) = parse_matrix_coord(name)?;
        Some((r * CHANNEL_COUNT + c) as u32)
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let (Some(v), Some((r, c))) = (value.as_control(), parse_matrix_coord(name)) {
            self.matrix[r][c] = v;
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let (r, c) = parse_matrix_coord(name)?;
        Some(DataValue::Control(self.matrix[r][c]))
    }
});

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reset_tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, GraphNode};

    #[test]
    fn test_audio_mod_matrix_reset_clears_smoothed_gains_and_restores_fresh_output() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const DIRTY_GAIN: f32 = 1.0;
        const TARGET_GAIN: f32 = 0.25;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = AudioModMatrixNode::default();
        node.set_parameter("m0_0", DataValue::Control(DIRTY_GAIN));
        let mut dirty_inputs: Vec<DataValue> =
            (0..CHANNEL_COUNT).map(|_| DataValue::None).collect();
        let mut dirty_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_in.as_raw_mut().fill(1.0);
        dirty_inputs[0] = DataValue::Audio(dirty_in);
        let dirty_out = node.process_buffer(DataBatch::new(dirty_inputs), FRAMES, &mut pool, &ctx);
        assert_ne!(dirty_out.len(), 0);
        assert!(!node.needs_snap);
        assert!((node.smoothed_gains[0][0] - DIRTY_GAIN).abs() < f32::EPSILON);

        node.set_parameter("m0_0", DataValue::Control(TARGET_GAIN));
        node.reset();

        assert!(node.needs_snap);
        assert!(node.smoothed_gains[0][0].abs() < f32::EPSILON);
        assert!((node.matrix[0][0] - TARGET_GAIN).abs() < f32::EPSILON);

        let mut fresh = AudioModMatrixNode::default();
        fresh.set_parameter("m0_0", DataValue::Control(TARGET_GAIN));

        let mut inputs_reset: Vec<DataValue> =
            (0..CHANNEL_COUNT).map(|_| DataValue::None).collect();
        let mut in_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_reset.as_raw_mut().fill(1.0);
        inputs_reset[0] = DataValue::Audio(in_reset);

        let mut inputs_fresh: Vec<DataValue> =
            (0..CHANNEL_COUNT).map(|_| DataValue::None).collect();
        let mut in_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_fresh.as_raw_mut().fill(1.0);
        inputs_fresh[0] = DataValue::Audio(in_fresh);

        let out_reset = node.process_buffer(DataBatch::new(inputs_reset), FRAMES, &mut pool, &ctx);
        let out_fresh = fresh.process_buffer(DataBatch::new(inputs_fresh), FRAMES, &mut pool, &ctx);

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!((a - b).abs() < 1e-6, "Mismatch after reset: {a} vs {b}");
        }
    }

    #[test]
    fn test_audio_mod_matrix_sample_rate_cache_and_inline_size() {
        const MAX_INLINE_BYTES: usize = 1024;
        const FRAMES: usize = 16;
        const CHANNELS: usize = 2;
        const SR_48K: f64 = 48_000.0;
        const SR_96K: f64 = 96_000.0;

        assert!(
            core::mem::size_of::<AudioModMatrixNode>() <= MAX_INLINE_BYTES,
            "AudioModMatrixNode size {} exceeds {MAX_INLINE_BYTES}",
            core::mem::size_of::<AudioModMatrixNode>()
        );

        let mut pool = AudioBufferPool::new();
        let mut node = AudioModMatrixNode::default();
        assert!(
            (node.last_sample_rate - crate::constants::DEFAULT_SAMPLE_RATE).abs() <= f32::EPSILON
        );

        node.activate(SR_48K, FRAMES);
        let coeff_48k = node.smooth_coeff;
        assert!((node.last_sample_rate - SR_48K as f32).abs() <= f32::EPSILON);

        let ctx_96k = ProcessContext {
            sample_rate: SR_96K,
            channels: CHANNELS,
            ..ProcessContext::default()
        };
        let inputs: Vec<DataValue> = (0..CHANNEL_COUNT).map(|_| DataValue::None).collect();
        let out = node.process_buffer(DataBatch::new(inputs), FRAMES, &mut pool, &ctx_96k);
        assert_eq!(out.len(), CHANNEL_COUNT);
        assert!((node.last_sample_rate - SR_96K as f32).abs() <= f32::EPSILON);
        assert!(
            node.smooth_coeff < coeff_48k,
            "96 kHz smooth_coeff ({}) must be smaller than 48 kHz ({coeff_48k})",
            node.smooth_coeff
        );
    }
}
