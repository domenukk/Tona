//! Compact `i16` PSRAM slab storage for embedded [`super::LiveLooperNode`] full-bar overdubs,
//! two-level zero-copy undo/redo, per-layer mutes, and 64-bin peak metering.

use alloc::vec::Vec;

use super::{EMBEDDED_UNDO_LAYERS, LiveLooperNode, MAX_LAYERS};
use crate::{
    fast_math::ext::FastMathExt,
    status::{LOOPER_LAYER_PEAK_BINS, LOOPER_MAX_LAYERS},
};

/// Interleaved stereo sample capacity per embedded PSRAM slab (`117,600` stereo frames = `2.67s`
/// @ `44.1 kHz`, covering `1.42` bars @ 128 BPM and a full bar down to 90 BPM in `470,400 B`).
pub const EMBEDDED_LOOPER_SAMPLES: usize = 235_200;

/// Fixed-point linear scale (`16,384` counts per `1.0`, providing `±2.0` `+6 dB` headroom per slab).
const I16_LOOPER_SCALE: f32 = 16_384.0;
/// Reciprocal scale converting `i16` slab samples back to linear `f32`.
const INV_I16_LOOPER_SCALE: f32 = 1.0 / I16_LOOPER_SCALE;
const I16_MIN_F32: f32 = i16::MIN as f32;
const I16_MAX_F32: f32 = i16::MAX as f32;
const UNITY_RETENTION_EPSILON: f32 = 1e-6;

#[inline]
#[must_use]
pub fn f32_to_slab_i16(sample: f32) -> i16 {
    if !sample.is_finite() {
        return 0;
    }
    let scaled = (sample * I16_LOOPER_SCALE)
        .fast_round()
        .clamp(I16_MIN_F32, I16_MAX_F32);
    scaled as i16
}

#[inline]
#[must_use]
pub fn slab_i16_to_f32(sample: i16) -> f32 {
    f32::from(sample) * INV_I16_LOOPER_SCALE
}

/// Fixed 3-slab PSRAM pool (`base` + `2` independent overdub layers = `1,411,200 B`, `0 B` extra
/// `redo_buffer`) supporting full-bar overdubs, mute, and 2-step undo/redo with `0` RT allocations.
#[derive(Debug, Clone)]
pub struct EmbeddedLooperSlabs {
    pub(crate) base: Vec<i16>,
    pub(crate) layers: [Vec<i16>; EMBEDDED_UNDO_LAYERS],
    pub(crate) layer_has_audio: [bool; EMBEDDED_UNDO_LAYERS],
    pub(crate) active_overdubs: u8,
    pub(crate) undone_count: u8,
}

fn reset_slab_exact(slab: &mut Vec<i16>) {
    if slab.len() == EMBEDDED_LOOPER_SAMPLES && slab.capacity() == EMBEDDED_LOOPER_SAMPLES {
        slab.fill(0);
        return;
    }
    slab.clear();
    slab.shrink_to_fit();
    slab.reserve_exact(EMBEDDED_LOOPER_SAMPLES);
    slab.resize(EMBEDDED_LOOPER_SAMPLES, 0);
}

#[inline]
const fn frame_channel_index(
    frame_pos: usize,
    channels: usize,
    ch: usize,
    buf_len: usize,
) -> Option<usize> {
    if buf_len == 0 {
        return None;
    }
    let Some(base) = frame_pos.checked_mul(channels) else {
        return None;
    };
    let Some(linear) = base.checked_add(ch) else {
        return None;
    };
    Some(linear % buf_len)
}

impl EmbeddedLooperSlabs {
    #[must_use]
    pub(crate) fn new() -> Self {
        let mut slabs = Self {
            base: Vec::new(),
            layers: [Vec::new(), Vec::new()],
            layer_has_audio: [false; EMBEDDED_UNDO_LAYERS],
            active_overdubs: 0,
            undone_count: 0,
        };
        slabs.activate_or_clear();
        slabs
    }

    pub(crate) fn activate_or_clear(&mut self) {
        reset_slab_exact(&mut self.base);
        for layer in &mut self.layers {
            reset_slab_exact(layer);
        }
        self.layer_has_audio = [false; EMBEDDED_UNDO_LAYERS];
        self.active_overdubs = 0;
        self.undone_count = 0;
    }

    pub(crate) fn clear(&mut self) {
        self.base.fill(0);
        for layer in &mut self.layers {
            layer.fill(0);
        }
        self.layer_has_audio = [false; EMBEDDED_UNDO_LAYERS];
        self.active_overdubs = 0;
        self.undone_count = 0;
    }

    #[inline]
    pub(crate) fn write_base_sample(&mut self, idx: usize, sample: f32) {
        if let Some(slot) = self.base.get_mut(idx) {
            *slot = f32_to_slab_i16(sample);
        }
    }

    fn discard_undone_from(&mut self, start_slot: usize) {
        if self.undone_count == 0 {
            return;
        }
        let end_slot = (usize::from(self.active_overdubs) + usize::from(self.undone_count))
            .min(EMBEDDED_UNDO_LAYERS);
        for slot in start_slot..end_slot {
            self.layers[slot].fill(0);
            self.layer_has_audio[slot] = false;
        }
        self.undone_count = 0;
    }

    pub(crate) fn ensure_overdub_slot_open(&mut self) {
        if self.active_overdubs == 0 {
            self.discard_undone_from(0);
            self.layers[0].fill(0);
            self.layer_has_audio[0] = false;
            self.active_overdubs = 1;
        }
    }

    pub(crate) fn advance_overdub_layer(
        &mut self,
        loop_samples: usize,
        layer_mutes: &mut [bool; MAX_LAYERS],
    ) -> usize {
        if usize::from(self.active_overdubs) < EMBEDDED_UNDO_LAYERS {
            let next_slot = usize::from(self.active_overdubs);
            self.discard_undone_from(next_slot);
            self.layers[next_slot].fill(0);
            self.layer_has_audio[next_slot] = false;
            self.active_overdubs += 1;
        } else {
            let n = loop_samples.min(self.base.len()).min(self.layers[0].len());
            if !layer_mutes[1] {
                for idx in 0..n {
                    let s = self.layers[0][idx];
                    if s != 0 {
                        let sum = slab_i16_to_f32(self.base[idx]) + slab_i16_to_f32(s);
                        self.base[idx] = f32_to_slab_i16(sum);
                    }
                }
            }
            self.layers.swap(0, 1);
            self.layers[1].fill(0);
            self.layer_has_audio[0] = self.layer_has_audio[1];
            self.layer_has_audio[1] = false;
            layer_mutes[1] = layer_mutes[2];
            layer_mutes[2] = false;
            self.undone_count = 0;
        }
        usize::from(self.active_overdubs).max(1)
    }

    pub(crate) fn attenuate_frame(
        &mut self,
        frame_pos: usize,
        channels: usize,
        buf_len: usize,
        scale: f32,
    ) {
        if buf_len == 0
            || channels == 0
            || !scale.is_finite()
            || (scale - 1.0).abs() <= UNITY_RETENTION_EPSILON
        {
            return;
        }
        let active = usize::from(self.active_overdubs).min(EMBEDDED_UNDO_LAYERS);
        for ch in 0..channels {
            let Some(write_idx) = frame_channel_index(frame_pos, channels, ch, buf_len) else {
                continue;
            };
            if let Some(b) = self.base.get_mut(write_idx)
                && *b != 0
            {
                *b = f32_to_slab_i16(slab_i16_to_f32(*b) * scale);
            }
            for layer in self.layers.iter_mut().take(active) {
                if let Some(l) = layer.get_mut(write_idx)
                    && *l != 0
                {
                    *l = f32_to_slab_i16(slab_i16_to_f32(*l) * scale);
                }
            }
        }
    }

    pub(crate) fn accumulate_frame(
        &mut self,
        frame_pos: usize,
        channels: usize,
        buf_len: usize,
        samples: &[f32],
        clean_gain: f32,
    ) -> bool {
        if buf_len == 0 || channels == 0 || !clean_gain.is_finite() || clean_gain <= 0.0 {
            return false;
        }
        if self.active_overdubs == 0 {
            self.ensure_overdub_slot_open();
        } else if self.undone_count > 0 {
            self.discard_undone_from(usize::from(self.active_overdubs));
        }
        let slot =
            usize::from(self.active_overdubs.saturating_sub(1)).min(EMBEDDED_UNDO_LAYERS - 1);
        let mut wrote_nonzero = false;
        for (ch, &s) in samples.iter().enumerate().take(channels) {
            let delta = LiveLooperNode::clean_finite(s) * clean_gain;
            if !delta.is_finite() || delta == 0.0 {
                continue;
            }
            let Some(write_idx) = frame_channel_index(frame_pos, channels, ch, buf_len) else {
                continue;
            };
            if let Some(cell) = self.layers[slot].get_mut(write_idx) {
                let updated = slab_i16_to_f32(*cell) + delta;
                *cell = f32_to_slab_i16(updated);
                self.layer_has_audio[slot] = true;
                wrote_nonzero = true;
            }
        }
        wrote_nonzero
    }

    pub(crate) fn undo_layer(&mut self) -> Option<(usize, bool, bool)> {
        while self.active_overdubs > 0 {
            let top_slot = usize::from(self.active_overdubs - 1);
            if self.layer_has_audio[top_slot] {
                self.active_overdubs -= 1;
                self.undone_count = self
                    .undone_count
                    .saturating_add(1)
                    .min(EMBEDDED_UNDO_LAYERS as u8);
                let new_active_layers = usize::from(self.active_overdubs).max(1);
                let prev_written = self.active_overdubs > 0
                    && self.layer_has_audio[usize::from(self.active_overdubs - 1)];
                return Some((new_active_layers, prev_written, true));
            }
            self.active_overdubs -= 1;
        }
        None
    }

    pub(crate) fn redo_layer(&mut self) -> Option<(usize, bool)> {
        if self.undone_count == 0 || usize::from(self.active_overdubs) >= EMBEDDED_UNDO_LAYERS {
            return None;
        }
        let slot = usize::from(self.active_overdubs);
        self.layer_has_audio[slot] = true;
        self.active_overdubs += 1;
        self.undone_count -= 1;
        Some((
            usize::from(self.active_overdubs).max(1),
            self.undone_count > 0,
        ))
    }

    #[inline]
    #[must_use]
    pub(crate) fn read_sample_pair(
        &self,
        idx0: usize,
        idx1: usize,
        layer_mutes: [bool; MAX_LAYERS],
    ) -> (f32, f32) {
        let (mut s0, mut s1) = if layer_mutes[0] {
            (0.0, 0.0)
        } else {
            (
                self.base.get(idx0).copied().map_or(0.0, slab_i16_to_f32),
                self.base.get(idx1).copied().map_or(0.0, slab_i16_to_f32),
            )
        };
        let active = usize::from(self.active_overdubs).min(EMBEDDED_UNDO_LAYERS);
        for slot in 0..active {
            if !layer_mutes[slot + 1] {
                s0 += self.layers[slot]
                    .get(idx0)
                    .copied()
                    .map_or(0.0, slab_i16_to_f32);
                s1 += self.layers[slot]
                    .get(idx1)
                    .copied()
                    .map_or(0.0, slab_i16_to_f32);
            }
        }
        (s0, s1)
    }

    #[inline]
    #[must_use]
    pub(crate) fn mixed_sample(&self, idx: usize, layer_mutes: [bool; MAX_LAYERS]) -> f32 {
        let mut acc = if layer_mutes[0] {
            0.0
        } else {
            self.base.get(idx).copied().map_or(0.0, slab_i16_to_f32)
        };
        let active = usize::from(self.active_overdubs).min(EMBEDDED_UNDO_LAYERS);
        for slot in 0..active {
            if !layer_mutes[slot + 1] {
                acc += self.layers[slot]
                    .get(idx)
                    .copied()
                    .map_or(0.0, slab_i16_to_f32);
            }
        }
        acc
    }

    #[inline]
    fn peak_of_stereo_i16_bin(buf: &[i16], loop_frames: usize, bin: usize) -> f32 {
        const STEREO_CHANNELS: usize = 2;
        const MAX_EMBEDDED_FRAME_PROBES_PER_BIN: usize = 128;

        let frame_start = (bin * loop_frames) / LOOPER_LAYER_PEAK_BINS;
        let frame_end = (((bin + 1) * loop_frames) / LOOPER_LAYER_PEAK_BINS)
            .max(frame_start + 1)
            .min(loop_frames);
        let sample_start = frame_start * STEREO_CHANNELS;
        let sample_end = (frame_end * STEREO_CHANNELS).min(buf.len());
        let Some(slice) = buf.get(sample_start..sample_end) else {
            return 0.0;
        };
        let frames_in_bin = slice.len() / STEREO_CHANNELS;
        if frames_in_bin == 0 {
            return 0.0;
        }
        let frame_stride = (frames_in_bin / MAX_EMBEDDED_FRAME_PROBES_PER_BIN).max(1);
        let max_i16 = slice
            .as_chunks::<STEREO_CHANNELS>()
            .0
            .iter()
            .step_by(frame_stride)
            .fold(0_i16, |acc, frame| {
                acc.max(frame[0].saturating_abs())
                    .max(frame[1].saturating_abs())
            });
        slab_i16_to_f32(max_i16)
    }

    pub(crate) fn fill_layer_peaks(&self, loop_frames: usize, peaks: &mut [f32]) -> usize {
        if let Some(base_lane) = peaks.chunks_mut(LOOPER_LAYER_PEAK_BINS).next() {
            for (bin, peak) in base_lane.iter_mut().enumerate() {
                *peak = Self::peak_of_stereo_i16_bin(&self.base, loop_frames, bin);
            }
        }
        let active = usize::from(self.active_overdubs).min(EMBEDDED_UNDO_LAYERS);
        let mut reported_layers = 1usize;
        for (slot, lane) in peaks
            .chunks_mut(LOOPER_LAYER_PEAK_BINS)
            .skip(1)
            .enumerate()
            .take(active)
        {
            let mut lane_non_zero = false;
            for (bin, peak) in lane.iter_mut().enumerate() {
                let v = Self::peak_of_stereo_i16_bin(&self.layers[slot], loop_frames, bin);
                if v > 0.0 {
                    lane_non_zero = true;
                }
                *peak = v;
            }
            if lane_non_zero || self.layer_has_audio[slot] || slot > 0 {
                reported_layers = (slot + 2).min(LOOPER_MAX_LAYERS);
            }
        }
        reported_layers
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn assert_all_slabs_exact_and_zeroed(slabs: &EmbeddedLooperSlabs) {
        assert_eq!(slabs.base.len(), EMBEDDED_LOOPER_SAMPLES);
        assert_eq!(slabs.base.capacity(), EMBEDDED_LOOPER_SAMPLES);
        assert!(slabs.base.iter().all(|&s| s == 0));
        for layer in &slabs.layers {
            assert_eq!(layer.len(), EMBEDDED_LOOPER_SAMPLES);
            assert_eq!(layer.capacity(), EMBEDDED_LOOPER_SAMPLES);
            assert!(layer.iter().all(|&s| s == 0));
        }
        assert_eq!(slabs.layer_has_audio, [false; EMBEDDED_UNDO_LAYERS]);
        assert_eq!(slabs.active_overdubs, 0);
        assert_eq!(slabs.undone_count, 0);
    }

    #[test]
    fn activate_or_clear_enforces_exact_capacity_across_all_slab_states() {
        // 1. Fresh construction and in-place zeroing reuse exact capacity.
        let mut slabs = EmbeddedLooperSlabs::new();
        assert_all_slabs_exact_and_zeroed(&slabs);
        let base_ptr = slabs.base.as_ptr();
        let layer0_ptr = slabs.layers[0].as_ptr();
        slabs.write_base_sample(0, 0.5);
        slabs.layers[0][7] = 1024;
        slabs.layer_has_audio = [true; EMBEDDED_UNDO_LAYERS];
        slabs.active_overdubs = 2;
        slabs.undone_count = 1;
        slabs.activate_or_clear();
        assert_all_slabs_exact_and_zeroed(&slabs);
        assert_eq!(slabs.base.as_ptr(), base_ptr);
        assert_eq!(slabs.layers[0].as_ptr(), layer0_ptr);

        // 2. Empty slabs allocate exact capacity without amortized over-allocation.
        slabs.base = Vec::new();
        slabs.layers = [Vec::new(), Vec::new()];
        slabs.activate_or_clear();
        assert_all_slabs_exact_and_zeroed(&slabs);

        // 3. Undersized slabs (both len and reserved capacity) reallocate to exact capacity.
        slabs.base = vec![42_i16; 128];
        let mut partial = Vec::with_capacity(EMBEDDED_LOOPER_SAMPLES / 2 + 17);
        partial.resize(64, -19);
        slabs.layers[0] = partial;
        slabs.layers[1] = vec![-7_i16; 1];
        slabs.activate_or_clear();
        assert_all_slabs_exact_and_zeroed(&slabs);

        // 4. Oversized slabs (excess capacity with exact len AND excess len) shed surplus PSRAM.
        let mut over_cap_exact_len = Vec::with_capacity(EMBEDDED_LOOPER_SAMPLES * 2);
        over_cap_exact_len.resize(EMBEDDED_LOOPER_SAMPLES, 99);
        slabs.base = over_cap_exact_len;
        slabs.layers[0] = vec![77_i16; EMBEDDED_LOOPER_SAMPLES + 512];
        let mut over_cap_short_len = Vec::with_capacity(EMBEDDED_LOOPER_SAMPLES + 4096);
        over_cap_short_len.resize(32, -33);
        slabs.layers[1] = over_cap_short_len;
        slabs.activate_or_clear();
        assert_all_slabs_exact_and_zeroed(&slabs);
    }

    #[test]
    fn attenuate_and_accumulate_handle_zero_buf_len_and_index_overflow_safely() {
        const STEREO: usize = 2;
        const LOOP_LEN: usize = 64;
        const HALF_GAIN: f32 = 0.5;

        let mut slabs = EmbeddedLooperSlabs::new();
        slabs.write_base_sample(0, 0.5);
        let initial_base = slabs.base[0];
        assert!(initial_base > 0);

        // Zero `buf_len`, zero `channels`, non-finite gains, and `usize::MAX` frame indices.
        slabs.attenuate_frame(0, STEREO, 0, HALF_GAIN);
        slabs.attenuate_frame(0, 0, LOOP_LEN, HALF_GAIN);
        slabs.attenuate_frame(0, STEREO, LOOP_LEN, f32::NAN);
        slabs.attenuate_frame(0, STEREO, LOOP_LEN, f32::INFINITY);
        slabs.attenuate_frame(usize::MAX, STEREO, LOOP_LEN, HALF_GAIN);
        assert_eq!(slabs.base[0], initial_base);

        assert!(!slabs.accumulate_frame(0, STEREO, 0, &[0.5, -0.5], 1.0));
        assert!(!slabs.accumulate_frame(0, 0, LOOP_LEN, &[0.5, -0.5], 1.0));
        assert!(!slabs.accumulate_frame(0, STEREO, LOOP_LEN, &[0.5, -0.5], f32::NAN));
        assert!(!slabs.accumulate_frame(0, STEREO, LOOP_LEN, &[0.5, -0.5], f32::INFINITY));
        assert_eq!(slabs.active_overdubs, 0);

        assert!(!slabs.accumulate_frame(usize::MAX, STEREO, LOOP_LEN, &[0.5, -0.5], 1.0));
        assert!(!slabs.layer_has_audio[0]);

        // Normal in-range wrap still accumulates and attenuates accurately.
        assert!(slabs.accumulate_frame(
            LOOP_LEN / STEREO + 1,
            STEREO,
            LOOP_LEN,
            &[0.25, -0.25],
            1.0
        ));
        assert!(slabs.layers[0][STEREO] > 0);
        assert!(slabs.layers[0][STEREO + 1] < 0);
        let pre_atten = slabs.layers[0][STEREO];
        slabs.attenuate_frame(1, STEREO, LOOP_LEN, HALF_GAIN);
        assert!(slabs.layers[0][STEREO] > 0 && slabs.layers[0][STEREO] < pre_atten);
    }
}
