//! Node output buffer extraction (with equal-power lazy pan), multi-tap summing, peak limiting,
//! and pre-fader fader state neutralization/restoration for single-pass multi-stem bounces.

use alloc::vec::Vec;

use hashbrown::HashMap;

use super::{MultiTapStemSpec, StemTapSpec};
use crate::{
    engine::{AudioThreadState, types::BufferRef},
    graph::{AudioBuffer, DataValue, NodeId, buffers::audio_buffer::stereo_balance_gains},
    modules::AmplifierNode,
    track::TrackOutputRouting,
};

/// Neutralized unity fader gain applied during pre-fader freeze renders.
const PRE_FADER_UNITY_GAIN: f32 = 1.0;

/// Neutralized center fader pan applied during pre-fader freeze renders.
const PRE_FADER_CENTER_PAN: f32 = 0.0;

/// Minimum normalized stereo pan (`-1.0` = hard left).
const MIN_PAN: f32 = -1.0;

/// Maximum normalized stereo pan (`+1.0` = hard right).
const MAX_PAN: f32 = 1.0;

/// Offset shifting `[-1.0, 1.0]` pan into `[0.0, 2.0]` before scaling by `FRAC_PI_4`.
const PAN_ANGLE_OFFSET: f32 = 1.0;

/// Mono channel count.
const MONO_CHANNELS: usize = 1;

/// Stereo channel count.
const STEREO_CHANNELS: usize = 2;

/// Equal-weight stereo-to-mono averaging factor (`0.5`).
const STEREO_TO_MONO_SCALE: f32 = 0.5;

/// Canonical parameter key for linear gain on generic fader nodes.
const PARAM_FADER_GAIN: &str = "gain";

/// Canonical parameter key for stereo pan on generic fader nodes.
const PARAM_FADER_PAN: &str = "pan";

/// Primary audio output port index (`0`).
const PRIMARY_OUTPUT_PORT: usize = 0;

/// Saved fader parameters restored after a pre-fader freeze bounce.
#[derive(Debug)]
enum SavedFaderState {
    Amplifier {
        node_id: NodeId,
        gain: f32,
        pan: f32,
        initialized: bool,
    },
    GenericParams {
        node_id: NodeId,
        gain: Option<DataValue>,
        pan: Option<DataValue>,
    },
}

/// Borrowed descriptor covering one logical stem's primary [`StemTapSpec`] and optional extra taps.
#[derive(Clone, Copy)]
pub(super) struct StemTapGroup<'a> {
    pub(super) primary: &'a StemTapSpec,
    pub(super) additional_taps: &'a [(NodeId, usize)],
}

impl<'a> StemTapGroup<'a> {
    #[must_use]
    pub(super) const fn single(primary: &'a StemTapSpec) -> Self {
        Self {
            primary,
            additional_taps: &[],
        }
    }

    #[must_use]
    pub(super) const fn from_multi(spec: &'a MultiTapStemSpec) -> Self {
        Self {
            primary: &spec.primary,
            additional_taps: spec.additional_taps.as_slice(),
        }
    }
}

/// Saved engine topology/fader state restored unconditionally when a multi-stem bounce finishes.
pub(super) struct StemPassRestoreState {
    bounce_target_node: Option<NodeId>,
    parallel_enabled: bool,
    track_output_nodes: HashMap<usize, NodeId>,
    track_output_routings: HashMap<usize, TrackOutputRouting>,
    #[cfg(feature = "jit")]
    jit_chains: HashMap<
        Vec<crate::graph::DenseNodeId>,
        alloc::boxed::Box<crate::jit::jit_compiler::JitChain>,
    >,
    saved_faders: Vec<SavedFaderState>,
}

impl StemPassRestoreState {
    pub(super) fn prepare(state: &mut AudioThreadState, groups: &[StemTapGroup<'_>]) -> Self {
        let bounce_target_node = state.bounce_target_node.take();
        let parallel_enabled = state.parallel_enabled;
        let track_output_nodes = state.track_output_nodes.clone();
        let track_output_routings = state.track_output_routings.clone();
        #[cfg(feature = "jit")]
        let jit_chains = core::mem::take(&mut state.jit_chains);

        // Execute chains sequentially so every intermediate tapped node writes to `state.buffers`.
        state.parallel_enabled = false;

        // Register every unique tapped node (primary + multi-tap) as a synthetic `DirectToDisk`
        // track output so `allocate_track_output_buffers`, `restore_ref_counts`, chain clustering,
        // and `subsystem_pruning` keep its output buffer allocated, active, and un-moved until
        // `process_finish_only`.
        let mut registered_nodes: Vec<NodeId> = Vec::with_capacity(groups.len());
        for group in groups {
            register_synthetic_tap_node(
                state,
                &mut registered_nodes,
                group.primary.effective_tap_node_id(),
            );
            for &(extra_node, _) in group.additional_taps {
                register_synthetic_tap_node(state, &mut registered_nodes, extra_node);
            }
        }

        // Neutralize fader gain/pan for pre-fader stems without an explicit pre-fader node.
        let mut neutralized_nodes: Vec<NodeId> = Vec::new();
        let mut saved_faders: Vec<SavedFaderState> = Vec::new();
        for group in groups {
            let spec = group.primary;
            if spec.apply_fader || spec.pre_fader_node_id.is_some() {
                continue;
            }
            if neutralized_nodes.contains(&spec.tap_node_id) {
                continue;
            }
            neutralized_nodes.push(spec.tap_node_id);
            if let Some(saved) = neutralize_node_fader(state, spec.tap_node_id) {
                saved_faders.push(saved);
            }
        }

        state.pending_rebuild = true;
        state.compute_active_nodes_for_subsystems();

        Self {
            bounce_target_node,
            parallel_enabled,
            track_output_nodes,
            track_output_routings,
            #[cfg(feature = "jit")]
            jit_chains,
            saved_faders,
        }
    }

    pub(super) fn restore(self, state: &mut AudioThreadState) {
        for saved in self.saved_faders {
            restore_node_fader(state, saved);
        }
        state.bounce_target_node = self.bounce_target_node;
        state.parallel_enabled = self.parallel_enabled;
        state.track_output_nodes = self.track_output_nodes;
        state.track_output_routings = self.track_output_routings;
        #[cfg(feature = "jit")]
        {
            state.jit_chains = self.jit_chains;
        }
        state.pending_rebuild = true;
        state.compute_active_nodes_for_subsystems();
    }
}

fn register_synthetic_tap_node(
    state: &mut AudioThreadState,
    registered_nodes: &mut Vec<NodeId>,
    tap_node: NodeId,
) {
    if registered_nodes.contains(&tap_node) {
        return;
    }
    let synthetic_tid = usize::MAX - registered_nodes.len();
    registered_nodes.push(tap_node);
    state.track_output_nodes.insert(synthetic_tid, tap_node);
    state
        .track_output_routings
        .insert(synthetic_tid, TrackOutputRouting::DirectToDisk(tap_node));
}

fn neutralize_node_fader(state: &mut AudioThreadState, node_id: NodeId) -> Option<SavedFaderState> {
    let dense_id = state.node_id_to_dense.get(&node_id).copied()?;
    let node = state.nodes.get_mut(dense_id)?.as_mut()?;

    if let Some(amp) = node.as_any_mut().downcast_mut::<AmplifierNode>() {
        let saved = SavedFaderState::Amplifier {
            node_id,
            gain: amp.gain,
            pan: amp.pan,
            initialized: amp.initialized,
        };
        amp.gain = PRE_FADER_UNITY_GAIN;
        amp.pan = PRE_FADER_CENTER_PAN;
        amp.gain_smoother.reset(PRE_FADER_UNITY_GAIN);
        amp.pan_smoother.reset(PRE_FADER_CENTER_PAN);
        amp.initialized = false;
        return Some(saved);
    }

    let orig_gain = node.get_parameter(PARAM_FADER_GAIN);
    let orig_pan = node.get_parameter(PARAM_FADER_PAN);
    if orig_gain.is_none() && orig_pan.is_none() {
        return None;
    }
    if orig_gain.is_some() {
        node.set_parameter(PARAM_FADER_GAIN, DataValue::Control(PRE_FADER_UNITY_GAIN));
    }
    if orig_pan.is_some() {
        node.set_parameter(PARAM_FADER_PAN, DataValue::Control(PRE_FADER_CENTER_PAN));
    }
    Some(SavedFaderState::GenericParams {
        node_id,
        gain: orig_gain,
        pan: orig_pan,
    })
}

fn restore_node_fader(state: &mut AudioThreadState, saved: SavedFaderState) {
    match saved {
        SavedFaderState::Amplifier {
            node_id,
            gain,
            pan,
            initialized,
        } => {
            if let Some(&dense_id) = state.node_id_to_dense.get(&node_id)
                && let Some(Some(node)) = state.nodes.get_mut(dense_id)
                && let Some(amp) = node.as_any_mut().downcast_mut::<AmplifierNode>()
            {
                amp.gain = gain;
                amp.pan = pan;
                amp.gain_smoother.reset(gain);
                amp.pan_smoother.reset(pan);
                amp.initialized = initialized;
            }
        }
        SavedFaderState::GenericParams { node_id, gain, pan } => {
            if let Some(&dense_id) = state.node_id_to_dense.get(&node_id)
                && let Some(Some(node)) = state.nodes.get_mut(dense_id)
            {
                if let Some(orig_gain) = gain {
                    node.set_parameter(PARAM_FADER_GAIN, orig_gain);
                }
                if let Some(orig_pan) = pan {
                    node.set_parameter(PARAM_FADER_PAN, orig_pan);
                }
            }
        }
    }
}

/// Resolves the live [`AudioBuffer`] for `(node_id, output_port)` after `process_without_finish`.
#[must_use]
pub(super) fn lookup_node_output_buffer(
    state: &AudioThreadState,
    node_id: NodeId,
    output_port: usize,
) -> Option<&AudioBuffer> {
    let dense_id = state.node_id_to_dense.get(&node_id).copied()?;
    let alloc = state.node_allocations.get(dense_id)?.as_ref()?;
    if let Some(&BufferRef::Audio(idx)) = alloc.outputs.get(output_port)
        && let Some(Some(DataValue::Audio(buf))) = state.buffers.get(idx)
    {
        return Some(buf);
    }
    if output_port == PRIMARY_OUTPUT_PORT {
        for out_ref in &alloc.outputs {
            if let BufferRef::Audio(idx) = *out_ref
                && let Some(Some(DataValue::Audio(buf))) = state.buffers.get(idx)
            {
                return Some(buf);
            }
        }
    }
    None
}

/// Computes constant-power mono-to-stereo pan gains `(cos(theta), sin(theta))` for
/// `theta = (clamp(pan, -1, 1) + 1) * FRAC_PI_4`, matching [`AudioBuffer::mix_from`].
#[inline]
#[must_use]
fn mono_equal_power_pan_gains(pan: f32) -> (f32, f32) {
    let clamped = pan.clamp(MIN_PAN, MAX_PAN);
    let theta = (clamped + PAN_ANGLE_OFFSET) * core::f32::consts::FRAC_PI_4;
    (
        crate::fast_math::fast_cos(theta),
        crate::fast_math::fast_sin(theta),
    )
}

/// Extracts `frames` interleaved samples at `target_channels` from a node's [`AudioBuffer`],
/// applying any unbaked lazy `gain`, constant-power `pan` (matching [`AudioBuffer::mix_from`]),
/// and channel layout adaptation.
pub(super) fn extract_audio_buffer_interleaved(
    buf_opt: Option<&AudioBuffer>,
    frames: usize,
    target_channels: usize,
    dst: &mut [f32],
) {
    let needed = frames * target_channels;
    dst[..needed].fill(0.0);
    accumulate_audio_buffer_interleaved(buf_opt, frames, target_channels, &mut dst[..needed]);
}

/// Extracts and linearly sums a primary tap plus zero or more `additional_taps` into `dst`.
pub(super) fn extract_stem_taps_interleaved(
    state: &AudioThreadState,
    primary_tap: (NodeId, usize),
    additional_taps: &[(NodeId, usize)],
    frames: usize,
    target_channels: usize,
    dst: &mut [f32],
) {
    let primary_buf = lookup_node_output_buffer(state, primary_tap.0, primary_tap.1);
    extract_audio_buffer_interleaved(primary_buf, frames, target_channels, dst);
    for &(extra_node, extra_port) in additional_taps {
        let extra_buf = lookup_node_output_buffer(state, extra_node, extra_port);
        accumulate_audio_buffer_interleaved(extra_buf, frames, target_channels, dst);
    }
}

/// Accumulates `frames` interleaved samples at `target_channels` from `buf_opt` into `dst`,
/// applying lazy `buf.gain` and constant-power `buf.pan` identically to [`AudioBuffer::mix_from`].
pub(super) fn accumulate_audio_buffer_interleaved(
    buf_opt: Option<&AudioBuffer>,
    frames: usize,
    target_channels: usize,
    dst: &mut [f32],
) {
    if frames == 0 || target_channels == 0 {
        return;
    }
    let Some(buf) = buf_opt else {
        return;
    };
    if buf.is_silent() || buf.channels() == 0 {
        return;
    }

    let gain = if buf.gain.is_finite() { buf.gain } else { 0.0 };
    if gain == 0.0 {
        return;
    }
    let pan = if buf.pan.is_finite() {
        buf.pan.clamp(MIN_PAN, MAX_PAN)
    } else {
        PRE_FADER_CENTER_PAN
    };

    let src_channels = buf.channels();
    let src_raw = buf.as_raw();
    let copy_frames = frames.min(buf.frames());

    if src_channels == MONO_CHANNELS && target_channels >= STEREO_CHANNELS {
        let (pan_l, pan_r) = mono_equal_power_pan_gains(pan);
        let gain_l = gain * pan_l;
        let gain_r = gain * pan_r;
        for (&raw_s, out_frame) in src_raw
            .iter()
            .take(copy_frames)
            .zip(dst.chunks_exact_mut(target_channels))
        {
            out_frame[0] += raw_s * gain_l;
            out_frame[1] += raw_s * gain_r;
        }
    } else if src_channels == STEREO_CHANNELS && target_channels == STEREO_CHANNELS {
        if pan == PRE_FADER_CENTER_PAN {
            let sample_count = copy_frames * STEREO_CHANNELS;
            for (out_s, &in_s) in dst[..sample_count].iter_mut().zip(&src_raw[..sample_count]) {
                *out_s += in_s * gain;
            }
        } else {
            let (pan_l, pan_r) = stereo_balance_gains(pan);
            let gain_l = gain * pan_l;
            let gain_r = gain * pan_r;
            for (src_frame, out_frame) in src_raw
                .as_chunks::<STEREO_CHANNELS>()
                .0
                .iter()
                .take(copy_frames)
                .zip(dst.as_chunks_mut::<STEREO_CHANNELS>().0.iter_mut())
            {
                out_frame[0] += src_frame[0] * gain_l;
                out_frame[1] += src_frame[1] * gain_r;
            }
        }
    } else if src_channels == target_channels {
        let sample_count = copy_frames * target_channels;
        for (out_s, &in_s) in dst[..sample_count].iter_mut().zip(&src_raw[..sample_count]) {
            *out_s += in_s * gain;
        }
    } else if target_channels == MONO_CHANNELS && src_channels == STEREO_CHANNELS {
        let scale = STEREO_TO_MONO_SCALE * gain;
        let src_pairs = src_raw.as_chunks::<STEREO_CHANNELS>().0.iter();
        if pan == PRE_FADER_CENTER_PAN {
            for (out_sample, &[src_l, src_r]) in dst.iter_mut().take(copy_frames).zip(src_pairs) {
                *out_sample += (src_l + src_r) * scale;
            }
        } else {
            let (pan_l, pan_r) = stereo_balance_gains(pan);
            for (out_sample, &[src_l, src_r]) in dst.iter_mut().take(copy_frames).zip(src_pairs) {
                *out_sample += (src_l * pan_l + src_r * pan_r) * scale;
            }
        }
    } else if target_channels == MONO_CHANNELS && src_channels > STEREO_CHANNELS {
        let inv_ch = (1.0_f32 / (src_channels as f32)) * gain;
        for (out_sample, src_frame) in dst
            .iter_mut()
            .take(copy_frames)
            .zip(src_raw.chunks_exact(src_channels))
        {
            let sum: f32 = src_frame.iter().copied().sum();
            *out_sample += sum * inv_ch;
        }
    } else {
        let copy_ch = src_channels.min(target_channels);
        let apply_stereo_pan = src_channels == STEREO_CHANNELS
            && target_channels > STEREO_CHANNELS
            && pan != PRE_FADER_CENTER_PAN;
        let (gain_l, gain_r) = if apply_stereo_pan {
            let (pan_l, pan_r) = stereo_balance_gains(pan);
            (gain * pan_l, gain * pan_r)
        } else {
            (gain, gain)
        };
        for frame_idx in 0..copy_frames {
            let src_base = frame_idx * src_channels;
            let dst_base = frame_idx * target_channels;
            if apply_stereo_pan {
                dst[dst_base] += src_raw[src_base] * gain_l;
                dst[dst_base + 1] += src_raw[src_base + 1] * gain_r;
            } else {
                for ch in 0..copy_ch {
                    dst[dst_base + ch] += src_raw[src_base + ch] * gain;
                }
            }
        }
    }
}

/// Applies optional peak limiting + non-finite scrubbing into `out` and returns `(peak, sum_sq, count)`.
pub(super) fn apply_limiter_and_measure(
    chunk: &[f32],
    ceiling: Option<f32>,
    out: &mut Vec<f32>,
) -> (f32, f64, u64) {
    out.clear();
    out.reserve(chunk.len());
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    for &raw in chunk {
        let finite = if raw.is_finite() { raw } else { 0.0 };
        let sample = match ceiling {
            Some(limit) => finite.clamp(-limit, limit),
            None => finite,
        };
        let abs_s = sample.abs();
        if abs_s > peak {
            peak = abs_s;
        }
        sum_sq += f64::from(sample) * f64::from(sample);
        out.push(sample);
    }
    (peak, sum_sq, chunk.len() as u64)
}
