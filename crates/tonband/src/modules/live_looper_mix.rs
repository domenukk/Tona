//! Off-hot-path views of the Live Looper buffers (UX.md §13): the mixed
//! loop for slot export, and per-layer peaks for the stacked layer display.

use alloc::vec::Vec;

use super::live_looper::{
    EMBEDDED_UNDO_LAYERS, LiveLooperNode, MAX_OVERDUB_LAYERS,
    embedded_slabs::{f32_to_slab_i16, slab_i16_to_f32},
};
use crate::{
    fast_math::ext::FastMathExt,
    status::{LOOPER_LAYER_PEAK_BINS, LOOPER_MAX_LAYERS, PooledStatusF32Slice, StatusUpdate},
};

/// Interleaved channels of the looper buffers (matches the graph default).
pub(super) const LOOPER_CHANNELS: usize = 2;
/// Waveform reports between two per-layer peak reports (~5 Hz at 256 frames).
pub(super) const LAYER_STATUS_INTERVAL_POLLS: u32 = 32;
/// Stereo frames inspected per peak bin at most on host `f32` buffers.
const MAX_HOST_FRAME_PROBES_PER_BIN: usize = 2_048;
/// Maximum loop-boundary raised-cosine crossfade length in frames.
const XFADE_FRAMES: f32 = 128.0;
/// Minimum crossfade length in frames for micro-loops.
const MIN_XFADE_FRAMES: f32 = 2.0;
/// Maximum fraction of loop length devoted to seam crossfading.
const MAX_XFADE_LOOP_FRACTION: f32 = 0.25;
/// Half-scale factor for raised-cosine (`0.5 * (1 - cos(pi * t))`) crossfade weights.
const RAISED_COSINE_HALF: f32 = 0.5;

impl LiveLooperNode {
    #[inline]
    pub(super) fn filter_looper_channel(
        &mut self,
        ch: usize,
        mixed: f32,
        hp_alpha: Option<f32>,
        lp_alpha: Option<f32>,
    ) -> f32 {
        let clean = if mixed.is_finite() { mixed } else { 0.0 };
        if ch >= self.hp_state.len() {
            return clean;
        }
        if !self.hp_state[ch].is_finite() || !self.hp_prev_input[ch].is_finite() {
            self.hp_state[ch] = 0.0;
            self.hp_prev_input[ch] = 0.0;
        }
        if !self.lp_state[ch].is_finite() {
            self.lp_state[ch] = 0.0;
        }
        let hp_out = if let Some(alpha) = hp_alpha {
            let out = alpha * (self.hp_state[ch] + clean - self.hp_prev_input[ch]);
            self.hp_state[ch] = if out.is_finite() { out } else { 0.0 };
            self.hp_prev_input[ch] = clean;
            self.hp_state[ch]
        } else {
            self.hp_state[ch] = clean;
            self.hp_prev_input[ch] = clean;
            clean
        };
        if let Some(alpha) = lp_alpha {
            let out = self.lp_state[ch] + alpha * (hp_out - self.lp_state[ch]);
            self.lp_state[ch] = if out.is_finite() { out } else { 0.0 };
            self.lp_state[ch]
        } else {
            self.lp_state[ch] = hp_out;
            hp_out
        }
    }

    pub(super) fn compute_filter_alphas(&self) -> (Option<f32>, Option<f32>) {
        let sr = if self.sample_rate.is_finite() && self.sample_rate > 1.0 {
            self.sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let dt = 1.0 / sr;
        let low_cut = if self.low_cut.is_finite() {
            self.low_cut.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let high_cut = if self.high_cut.is_finite() {
            self.high_cut.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let hp_alpha = (low_cut > 0.001).then(|| {
            let cutoff_hz = crate::constants::MIN_CUTOFF_HZ
                * (crate::constants::MAX_CUTOFF_HZ / crate::constants::MIN_CUTOFF_HZ)
                    .fast_powf(low_cut);
            let rc = 1.0 / (core::f32::consts::TAU * cutoff_hz);
            rc / (rc + dt)
        });
        let lp_alpha = (high_cut < 0.999).then(|| {
            let cutoff_hz = 2000.0 + high_cut * 18000.0;
            let rc = 1.0 / (core::f32::consts::TAU * cutoff_hz);
            dt / (rc + dt)
        });
        (hp_alpha, lp_alpha)
    }

    /// Reads one playback sample at `self.read_cursor` with zero-lag endpoint de-click smoothing.
    ///
    /// Adds the decaying boundary step difference `(end - start) * 0.5 * (1 + cos(pi * t))` across
    /// the first `xfade` frames after a seam wrap:
    /// - For seamless periodic audio (`end ≈ start`), `|delta| <= |ideal_dx|` -> zero backward time
    ///   jump, zero comb filtering, and near-ideal `~1.01×` sample step smoothness.
    /// - For hard non-zero DC/waveform steps (e.g. `+0.7 -> -0.7`), the step decays smoothly over
    ///   `xfade` frames instead of clicking.
    pub(super) fn read_playback_sample(
        &self,
        ch: usize,
        channels: usize,
        buf_len: usize,
        is_rev: bool,
    ) -> f32 {
        let loop_len_f = self.loop_length as f32;
        let xfade = XFADE_FRAMES.min((loop_len_f * MAX_XFADE_LOOP_FRACTION).fast_floor());
        let last_pos = (loop_len_f - 1.0).max(0.0);
        if xfade >= MIN_XFADE_FRAMES && !is_rev && self.read_cursor < xfade {
            let phase = ((self.read_cursor / xfade).clamp(0.0, 1.0)) * core::f32::consts::PI;
            let decay = RAISED_COSINE_HALF * (1.0 + crate::fast_math::fast_cos(phase));
            let s_main = self.read_sample_at(self.read_cursor, ch, channels, buf_len);
            let s_start = self.read_sample_at(0.0, ch, channels, buf_len);
            let s_end = self.read_sample_at(last_pos, ch, channels, buf_len);
            s_main + (s_end - s_start) * decay
        } else if xfade >= MIN_XFADE_FRAMES && is_rev && self.read_cursor > last_pos - xfade {
            let dist = (last_pos - self.read_cursor).max(0.0);
            let phase = ((dist / xfade).clamp(0.0, 1.0)) * core::f32::consts::PI;
            let decay = RAISED_COSINE_HALF * (1.0 + crate::fast_math::fast_cos(phase));
            let s_main = self.read_sample_at(self.read_cursor, ch, channels, buf_len);
            let s_start = self.read_sample_at(0.0, ch, channels, buf_len);
            let s_end = self.read_sample_at(last_pos, ch, channels, buf_len);
            s_main + (s_start - s_end) * decay
        } else {
            self.read_sample(ch, channels, buf_len)
        }
    }
    /// Base loop (`layer 0`) plus every unmuted active overdub layer (`layer 1..`) at index `idx`.
    pub(crate) fn mixed_sample(&self, idx: usize) -> f32 {
        if let Some(ref slabs) = self.embedded_slabs {
            return slabs.mixed_sample(idx, self.layer_mutes);
        }
        let mut base = if self.merging_oldest_layer || !self.layer_mutes[0] {
            self.base_buffer.get(idx).map_or(0.0, |&v| v)
        } else {
            0.0
        };
        if self.merging_oldest_layer {
            let merge_phys = (self.oldest_layer_idx + LOOPER_MAX_LAYERS - 1) % LOOPER_MAX_LAYERS;
            base += self.layers[merge_phys].get(idx).map_or(0.0, |&v| v);
        }
        (0..self.active_layers.min(MAX_OVERDUB_LAYERS))
            .filter(|&layer| !self.layer_mutes[layer + 1])
            .filter_map(|layer| self.layer(layer).get(idx))
            .fold(base, |mixed, sample| mixed + sample)
    }

    /// Physical buffer of logical overdub layer `layer` (0 = oldest).
    fn layer(&self, layer: usize) -> &[f32] {
        &self.layers[(self.oldest_layer_idx + layer) % LOOPER_MAX_LAYERS]
    }

    /// Mixes the current loop into a fresh buffer for pad slot `slot` and
    /// queues it for the next status poll. The redo buffer is left intact.
    pub(crate) fn queue_export(&mut self, slot: usize) {
        let export_len = (self.loop_length * LOOPER_CHANNELS).min(self.sample_capacity());
        if export_len == 0 {
            return;
        }
        let data = (0..export_len).map(|idx| self.mixed_sample(idx)).collect();
        self.pending_export = Some((slot, data));
    }

    /// Populates a pre-allocated export `Vec<f32>` in-place with zero RT allocations and returns
    /// any displaced `Vec<f32>` (or unused incoming `Vec<f32>`) for `DeferredDrop` retirement.
    pub(crate) fn queue_export_with_buffer(
        &mut self,
        slot: usize,
        buffer_mutex: &spin::Mutex<Option<Vec<f32>>>,
    ) -> Option<Vec<f32>> {
        let mut buf = buffer_mutex.try_lock().and_then(|mut guard| guard.take())?;
        let export_len = (self.loop_length * LOOPER_CHANNELS)
            .min(self.sample_capacity())
            .min(buf.capacity());
        if export_len == 0 {
            return Some(buf);
        }
        buf.clear();
        for idx in 0..export_len {
            buf.push(self.mixed_sample(idx));
        }
        self.pending_export.replace((slot, buf)).map(|(_, old)| old)
    }

    /// A queued export, or (at a low rate) the per-layer peak report; these
    /// take precedence over the combined waveform for one poll.
    pub(crate) fn take_priority_status(&mut self) -> Option<StatusUpdate> {
        if let Some((slot, data)) = self.pending_export.take() {
            return Some(StatusUpdate::LooperExport {
                slot,
                channels: LOOPER_CHANNELS,
                data,
            });
        }
        if self.loop_length == 0 && !self.layers_dirty {
            return None;
        }
        if self.layers_status_countdown > 0 && !self.layers_dirty {
            self.layers_status_countdown -= 1;
            return None;
        }
        let Some(peaks) = self.status_pools.layers.try_checkout() else {
            self.layers_dirty = true;
            return None;
        };
        self.layers_dirty = false;
        self.layers_status_countdown = LAYER_STATUS_INTERVAL_POLLS;
        Some(self.layer_peaks_status(peaks))
    }

    #[inline]
    fn peak_of_stereo_f32_bin(buf: &[f32], loop_frames: usize, bin: usize) -> f32 {
        let frame_start = (bin * loop_frames) / LOOPER_LAYER_PEAK_BINS;
        let frame_end = (((bin + 1) * loop_frames) / LOOPER_LAYER_PEAK_BINS)
            .max(frame_start + 1)
            .min(loop_frames);
        let sample_start = frame_start * LOOPER_CHANNELS;
        let sample_end = (frame_end * LOOPER_CHANNELS).min(buf.len());
        let Some(slice) = buf.get(sample_start..sample_end) else {
            return 0.0;
        };
        let frames_in_bin = slice.len() / LOOPER_CHANNELS;
        if frames_in_bin == 0 {
            return 0.0;
        }
        let frame_stride = (frames_in_bin / MAX_HOST_FRAME_PROBES_PER_BIN).max(1);
        slice
            .as_chunks::<LOOPER_CHANNELS>()
            .0
            .iter()
            .step_by(frame_stride)
            .fold(0.0_f32, |acc, frame| {
                acc.max(frame[0].abs()).max(frame[1].abs())
            })
    }

    fn layer_peaks_status(&self, mut peaks: PooledStatusF32Slice) -> StatusUpdate {
        peaks.fill(0.0);
        let mut reported_layers = 0usize;
        if self.loop_length > 0 {
            if let Some(ref slabs) = self.embedded_slabs {
                reported_layers = slabs.fill_layer_peaks(self.loop_length, &mut peaks);
            } else {
                reported_layers = 1;
                // Lane 0 is always the base recording (`base_buffer`).
                if let Some(base_lane) = peaks.chunks_mut(LOOPER_LAYER_PEAK_BINS).next() {
                    for (bin, peak) in base_lane.iter_mut().enumerate() {
                        *peak =
                            Self::peak_of_stereo_f32_bin(&self.base_buffer, self.loop_length, bin);
                    }
                }
                // Lanes 1.. report overdub layers `0..self.active_layers`.
                for (layer, lane) in peaks
                    .chunks_mut(LOOPER_LAYER_PEAK_BINS)
                    .skip(1)
                    .enumerate()
                    .take(self.active_layers.min(MAX_OVERDUB_LAYERS))
                {
                    let buffer = self.layer(layer);
                    let mut lane_non_zero = false;
                    for (bin, peak) in lane.iter_mut().enumerate() {
                        let v = Self::peak_of_stereo_f32_bin(buffer, self.loop_length, bin);
                        if v > 0.0 {
                            lane_non_zero = true;
                        }
                        *peak = v;
                    }
                    if lane_non_zero || self.active_layers > 1 {
                        reported_layers = (layer + 2).min(LOOPER_MAX_LAYERS);
                    }
                }
            }
        }
        StatusUpdate::LooperLayers {
            active_layers: reported_layers,
            mutes: self.layer_mutes,
            peaks,
        }
    }

    /// Resamples recorded stereo loop audio in-place across sample-rate hot-swaps (`44.1 <-> 48 kHz`)
    /// using pure `f32` arithmetic across both desktop `f32` buffers and embedded `i16` slabs.
    pub fn resample_stereo_in_place(&mut self, old_sr: f32, new_sr: f32) {
        const MIN_SR_HZ: f32 = 8_000.0;
        const RATIO_EPSILON: f32 = 1e-4;
        if !old_sr.is_finite() || !new_sr.is_finite() || old_sr < MIN_SR_HZ || new_sr < MIN_SR_HZ {
            return;
        }
        let ratio = new_sr / old_sr;
        if (ratio - 1.0).abs() < RATIO_EPSILON {
            return;
        }
        let old_frames = self.loop_length;
        let cap = self.sample_capacity();
        if old_frames == 0 || cap < 4 {
            return;
        }
        let max_frames = cap / LOOPER_CHANNELS;
        let new_frames =
            (((old_frames as f32) * ratio).fast_round().max(1.0) as usize).clamp(1, max_frames);
        if new_frames == old_frames {
            return;
        }
        let inv_ratio = (old_frames as f32) / (new_frames as f32);
        if let Some(ref mut slabs) = self.embedded_slabs {
            let resample_i16 = |buf: &mut Vec<i16>| {
                if buf.len() < new_frames * 2 || buf.len() < old_frames * 2 {
                    return;
                }
                if new_frames > old_frames {
                    for dst_f in (0..new_frames).rev() {
                        let src_pos = (dst_f as f32) * inv_ratio;
                        let f0 = (src_pos.fast_floor().max(0.0) as usize).min(old_frames - 1);
                        let f1 = (f0 + 1).min(old_frames - 1);
                        let frac = (src_pos - (f0 as f32)).clamp(0.0, 1.0);
                        let l0 = slab_i16_to_f32(buf[f0 * 2]);
                        let l1 = slab_i16_to_f32(buf[f1 * 2]);
                        let r0 = slab_i16_to_f32(buf[f0 * 2 + 1]);
                        let r1 = slab_i16_to_f32(buf[f1 * 2 + 1]);
                        buf[dst_f * 2] = f32_to_slab_i16(l0 + (l1 - l0) * frac);
                        buf[dst_f * 2 + 1] = f32_to_slab_i16(r0 + (r1 - r0) * frac);
                    }
                } else {
                    for dst_f in 0..new_frames {
                        let src_pos = (dst_f as f32) * inv_ratio;
                        let f0 = (src_pos.fast_floor().max(0.0) as usize).min(old_frames - 1);
                        let f1 = (f0 + 1).min(old_frames - 1);
                        let frac = (src_pos - (f0 as f32)).clamp(0.0, 1.0);
                        let l0 = slab_i16_to_f32(buf[f0 * 2]);
                        let l1 = slab_i16_to_f32(buf[f1 * 2]);
                        let r0 = slab_i16_to_f32(buf[f0 * 2 + 1]);
                        let r1 = slab_i16_to_f32(buf[f1 * 2 + 1]);
                        buf[dst_f * 2] = f32_to_slab_i16(l0 + (l1 - l0) * frac);
                        buf[dst_f * 2 + 1] = f32_to_slab_i16(r0 + (r1 - r0) * frac);
                    }
                    buf[new_frames * 2..old_frames * 2].fill(0);
                }
            };
            resample_i16(&mut slabs.base);
            let active = usize::from(slabs.active_overdubs).min(EMBEDDED_UNDO_LAYERS);
            for layer in slabs.layers.iter_mut().take(active) {
                resample_i16(layer);
            }
            slabs.undone_count = 0;
            self.has_redo = false;
        } else {
            let resample_f32 = |buf: &mut Vec<f32>| {
                if buf.len() < new_frames * 2 || buf.len() < old_frames * 2 {
                    return;
                }
                if new_frames > old_frames {
                    for dst_f in (0..new_frames).rev() {
                        let src_pos = (dst_f as f32) * inv_ratio;
                        let f0 = (src_pos.fast_floor().max(0.0) as usize).min(old_frames - 1);
                        let f1 = (f0 + 1).min(old_frames - 1);
                        let frac = (src_pos - (f0 as f32)).clamp(0.0, 1.0);
                        buf[dst_f * 2] = buf[f0 * 2] + (buf[f1 * 2] - buf[f0 * 2]) * frac;
                        buf[dst_f * 2 + 1] =
                            buf[f0 * 2 + 1] + (buf[f1 * 2 + 1] - buf[f0 * 2 + 1]) * frac;
                    }
                } else {
                    for dst_f in 0..new_frames {
                        let src_pos = (dst_f as f32) * inv_ratio;
                        let f0 = (src_pos.fast_floor().max(0.0) as usize).min(old_frames - 1);
                        let f1 = (f0 + 1).min(old_frames - 1);
                        let frac = (src_pos - (f0 as f32)).clamp(0.0, 1.0);
                        buf[dst_f * 2] = buf[f0 * 2] + (buf[f1 * 2] - buf[f0 * 2]) * frac;
                        buf[dst_f * 2 + 1] =
                            buf[f0 * 2 + 1] + (buf[f1 * 2 + 1] - buf[f0 * 2 + 1]) * frac;
                    }
                    buf[new_frames * 2..old_frames * 2].fill(0.0);
                }
            };
            resample_f32(&mut self.base_buffer);
            for layer in &mut self.layers {
                resample_f32(layer);
            }
        }
        self.loop_length = new_frames;
        self.read_cursor = (self.read_cursor * ratio).clamp(0.0, new_frames as f32);
        self.write_cursor = (((self.write_cursor as f32) * ratio).fast_round().max(0.0) as usize)
            .min(new_frames * LOOPER_CHANNELS);
    }

    /// Resets the live looper buffers, layer state, cursors, filters, and queued exports.
    pub fn reset_impl(&mut self) {
        if let Some(ref mut slabs) = self.embedded_slabs {
            slabs.clear();
        } else {
            self.base_buffer.fill(0.0);
            for layer in &mut self.layers {
                layer.fill(0.0);
            }
            self.redo_buffer.fill(0.0);
        }
        self.has_redo = false;
        self.undo_layer_flags = 0;
        self.layer_mutes = [false; LOOPER_MAX_LAYERS];
        self.oldest_layer_idx = 0;
        self.active_layers = 1;
        self.write_cursor = 0;
        self.read_cursor = 0.0;
        self.loop_length = 0;
        self.is_playing = false;
        self.is_recording = false;
        self.merging_oldest_layer = false;
        self.last_record_trigger = 0.0;
        self.last_play_trigger = 0.0;
        self.hp_state = [0.0; LOOPER_CHANNELS];
        self.lp_state = [0.0; LOOPER_CHANNELS];
        self.hp_prev_input = [0.0; LOOPER_CHANNELS];
        self.pending_record = false;
        self.pending_stop = false;
        self.sync_offset = None;
        self.last_playing = false;
        self.merging_oldest_layer = false;
        self.last_overdub_frame = usize::MAX;
        self.last_overdub_input = [0.0; 8];
        self.has_last_overdub_input = false;
        self.pending_export = None;
        self.layers_status_countdown = LAYER_STATUS_INTERVAL_POLLS;
        self.layers_dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::GraphNode;

    /// The slot and samples of a looper export report.
    fn export_of(status: StatusUpdate) -> Option<(usize, Vec<f32>)> {
        match status {
            StatusUpdate::LooperExport { slot, data, .. } => Some((slot, data)),
            _ => None,
        }
    }

    const LOOP_FRAMES: usize = 480;
    const BASE_LEVEL: f32 = 0.25;
    const LAYER_LEVEL: f32 = 0.5;
    const EXPORT_SLOT: usize = 8;

    fn recorded_looper() -> LiveLooperNode {
        let mut looper = LiveLooperNode::new();
        looper.activate_impl(48_000.0, 256);
        looper.loop_length = LOOP_FRAMES;
        looper.base_buffer[..LOOP_FRAMES * LOOPER_CHANNELS].fill(BASE_LEVEL);
        let first_layer = looper.oldest_layer_idx;
        looper.layers[first_layer][..LOOP_FRAMES * LOOPER_CHANNELS].fill(LAYER_LEVEL);
        looper.active_layers = 1;
        looper
    }

    #[test]
    fn test_export_delivers_mixed_loop_and_keeps_redo_buffer() {
        let mut looper = recorded_looper();
        looper.redo_buffer[0] = LAYER_LEVEL;
        looper.queue_export(EXPORT_SLOT);
        let (slot, data) = looper
            .take_priority_status()
            .and_then(export_of)
            .expect("export is reported on the next poll");
        assert_eq!(slot, EXPORT_SLOT);
        assert_eq!(data.len(), LOOP_FRAMES * LOOPER_CHANNELS);
        assert!(
            data.iter()
                .all(|&s| (s - (BASE_LEVEL + LAYER_LEVEL)).abs() < f32::EPSILON)
        );
        assert!(
            (looper.redo_buffer[0] - LAYER_LEVEL).abs() < f32::EPSILON,
            "redo buffer untouched"
        );
    }

    #[test]
    fn test_layer_report_carries_peaks_and_mutes() {
        let mut looper = recorded_looper();
        looper.layer_mutes[0] = true;
        looper.layers_status_countdown = 0;
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers {
                active_layers,
                mutes,
                peaks,
            }) => {
                assert_eq!(active_layers, 2);
                assert!(mutes[0]);
                assert!(
                    peaks[..LOOPER_LAYER_PEAK_BINS]
                        .iter()
                        .all(|&p| (p - BASE_LEVEL).abs() < f32::EPSILON)
                );
                assert!(
                    peaks[LOOPER_LAYER_PEAK_BINS..2 * LOOPER_LAYER_PEAK_BINS]
                        .iter()
                        .all(|&p| (p - LAYER_LEVEL).abs() < f32::EPSILON)
                );
                assert!(
                    peaks[2 * LOOPER_LAYER_PEAK_BINS..]
                        .iter()
                        .all(|&p| p == 0.0)
                );
            }
            other => panic!("expected LooperLayers, got {other:?}"),
        }
        assert!(
            looper.take_priority_status().is_none(),
            "layer reports are rate-limited"
        );
    }

    #[test]
    fn test_first_polls_report_waveform_before_layers() {
        let mut looper = recorded_looper();
        for _poll in 0..LAYER_STATUS_INTERVAL_POLLS {
            assert!(looper.take_priority_status().is_none());
        }
        assert!(matches!(
            looper.take_priority_status(),
            Some(StatusUpdate::LooperLayers { .. })
        ));
    }

    #[test]
    fn test_empty_looper_reports_no_layers() {
        let mut looper = LiveLooperNode::new();
        looper.layers_status_countdown = 0;
        assert!(
            looper.take_priority_status().is_none(),
            "clean empty looper must not allocate or emit periodic layer status"
        );
        looper.layers_dirty = true;
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { active_layers, .. }) => assert_eq!(active_layers, 0),
            other => panic!("expected LooperLayers when dirty, got {other:?}"),
        }
        looper.layers_status_countdown = 0;
        assert!(looper.take_priority_status().is_none());
    }

    #[test]
    fn test_live_looper_reset_clears_buffers_and_state() {
        const DIRTY_WRITE_CURSOR: usize = 24;
        const DIRTY_READ_CURSOR: f32 = 12.0;
        const DIRTY_SYNC_OFFSET: usize = 16;
        const DIRTY_COUNTDOWN: u32 = 3;
        const DIRTY_TRIGGER_VAL: f32 = 1.0;
        const DIRTY_FILTER_VAL: f32 = 0.42;

        let mut looper = recorded_looper();
        looper.redo_buffer[0] = LAYER_LEVEL;
        looper.layer_mutes[0] = true;
        looper.write_cursor = DIRTY_WRITE_CURSOR;
        looper.read_cursor = DIRTY_READ_CURSOR;
        looper.is_playing = true;
        looper.is_recording = true;
        looper.last_record_trigger = DIRTY_TRIGGER_VAL;
        looper.last_play_trigger = DIRTY_TRIGGER_VAL;
        looper.hp_state = [DIRTY_FILTER_VAL; LOOPER_CHANNELS];
        looper.lp_state = [DIRTY_FILTER_VAL; LOOPER_CHANNELS];
        looper.hp_prev_input = [DIRTY_FILTER_VAL; LOOPER_CHANNELS];
        looper.pending_record = true;
        looper.pending_stop = true;
        looper.sync_offset = Some(DIRTY_SYNC_OFFSET);
        looper.last_playing = true;
        looper.merging_oldest_layer = true;
        looper.queue_export(EXPORT_SLOT);
        looper.layers_status_countdown = DIRTY_COUNTDOWN;

        looper.reset();

        assert_eq!(looper.loop_length, 0);
        assert_eq!(looper.write_cursor, 0);
        assert!((looper.read_cursor - 0.0).abs() < f32::EPSILON);
        assert_eq!(looper.oldest_layer_idx, 0);
        assert_eq!(looper.active_layers, 1);
        assert!(!looper.is_playing);
        assert!(!looper.is_recording);
        assert!((looper.last_record_trigger - 0.0).abs() < f32::EPSILON);
        assert!((looper.last_play_trigger - 0.0).abs() < f32::EPSILON);
        assert_eq!(looper.hp_state, [0.0; LOOPER_CHANNELS]);
        assert_eq!(looper.lp_state, [0.0; LOOPER_CHANNELS]);
        assert_eq!(looper.hp_prev_input, [0.0; LOOPER_CHANNELS]);
        assert!(!looper.pending_record);
        assert!(!looper.pending_stop);
        assert!(looper.sync_offset.is_none());
        assert!(!looper.last_playing);
        assert!(!looper.merging_oldest_layer);
        assert!(looper.pending_export.is_none());
        assert_eq!(looper.layers_status_countdown, LAYER_STATUS_INTERVAL_POLLS);
        assert_eq!(looper.layer_mutes, [false; LOOPER_MAX_LAYERS]);
        assert!(
            looper.base_buffer[..LOOP_FRAMES * LOOPER_CHANNELS]
                .iter()
                .all(|&s| s == 0.0)
        );
        assert!(
            looper.layers[0][..LOOP_FRAMES * LOOPER_CHANNELS]
                .iter()
                .all(|&s| s == 0.0)
        );
        assert!((looper.redo_buffer[0] - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_initial_base_buffer_loop_peaks_and_layer_one_mute() {
        let mut looper = LiveLooperNode::new();
        looper.activate_impl(48_000.0, 256);
        looper.loop_length = LOOP_FRAMES;
        looper.base_buffer[..LOOP_FRAMES * LOOPER_CHANNELS].fill(BASE_LEVEL);
        looper.active_layers = 1;
        looper.layers_status_countdown = 0;

        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers {
                active_layers,
                peaks,
                ..
            }) => {
                assert_eq!(active_layers, 1);
                assert!(
                    peaks[..LOOPER_LAYER_PEAK_BINS]
                        .iter()
                        .all(|&p| (p - BASE_LEVEL).abs() < f32::EPSILON),
                    "Layer 0 peaks must reflect initial loop recorded in base_buffer"
                );
            }
            other => panic!("expected LooperLayers, got {other:?}"),
        }

        let buf_len = looper.base_buffer.len();
        assert!((looper.mixed_sample(0) - BASE_LEVEL).abs() < f32::EPSILON);
        assert!(
            (looper.read_sample_at(0.0, 0, LOOPER_CHANNELS, buf_len) - BASE_LEVEL).abs()
                < f32::EPSILON
        );

        looper.layer_mutes[0] = true;
        assert!(looper.mixed_sample(0).abs() < f32::EPSILON);
        assert!(
            looper
                .read_sample_at(0.0, 0, LOOPER_CHANNELS, buf_len)
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn test_overdub_cap_mutes_top_lane_and_rotates_mutes_on_wrap() {
        let mut looper = LiveLooperNode::new();
        looper.activate_impl(48_000.0, 256);
        looper.loop_length = LOOP_FRAMES;
        let buf_len = looper.base_buffer.len();
        looper.base_buffer[..LOOP_FRAMES * LOOPER_CHANNELS].fill(0.01);
        for (phys, val) in [0.02_f32, 0.04, 0.08, 0.16, 0.32, 0.64, 1.28]
            .iter()
            .enumerate()
        {
            looper.layers[phys][..LOOP_FRAMES * LOOPER_CHANNELS].fill(*val);
        }

        // Advance from 1 -> 7 overdub layers (cap = LOOPER_MAX_LAYERS - 1 = 7).
        for _ in 0..6 {
            looper.advance_overdub_layer();
        }
        assert_eq!(looper.active_layers, LOOPER_MAX_LAYERS - 1);
        assert_eq!(looper.oldest_layer_idx, 0);

        // Mute logical layer 2 (phys 2, val 0.08 -> mute_idx 3) and top layer 6 (phys 6, val 1.28 -> mute_idx 7).
        looper.layer_mutes[3] = true;
        looper.layer_mutes[7] = true;
        let expected_before_wrap = 0.01 + 0.02 + 0.04 + 0.16 + 0.32 + 0.64;
        assert!(
            (looper.mixed_sample(0) - expected_before_wrap).abs() < 1e-5,
            "Top overdub lane 7 must be mutable: got {}, expected {expected_before_wrap}",
            looper.mixed_sample(0)
        );
        assert!(
            (looper.read_sample_at(0.0, 0, LOOPER_CHANNELS, buf_len) - expected_before_wrap).abs()
                < 1e-5
        );

        // One more advance wraps oldest_layer_idx 0 -> 1 and rotates layer_mutes[1..] left by 1.
        looper.advance_overdub_layer();
        assert_eq!(looper.active_layers, LOOPER_MAX_LAYERS - 1);
        assert_eq!(looper.oldest_layer_idx, 1);
        assert!(looper.layer_mutes[2], "phys 2 mute must shift 3 -> 2");
        assert!(looper.layer_mutes[6], "phys 6 mute must shift 7 -> 6");
        assert!(
            !looper.layer_mutes[3] && !looper.layer_mutes[7],
            "Old slots 3 and newly allocated slot 7 must be unmuted after wrap"
        );
        // Phys 2 (0.08) and phys 6 (1.28) remain muted; unmerged oldest phys 0 (0.02) still audible while merging.
        assert!(
            (looper.mixed_sample(0) - expected_before_wrap).abs() < 1e-5,
            "Rotated mutes must stay attached to phys 2 & phys 6 after wrap: got {}",
            looper.mixed_sample(0)
        );
    }

    #[test]
    fn test_e1a_dirty_layers_flush_immediately_and_stereo_peaks_capture_right_channel() {
        use alloc::{boxed::Box, sync::Arc};

        use crate::{graph::GraphMessage, modules::live_looper::LiveLooperCommand};

        const TWO_SEC_FRAMES: usize = 88_200;
        const RIGHT_TRANSIENT_AMP: f32 = 0.92;
        const TRANSIENT_BIN: usize = 10;

        let mut looper = recorded_looper();
        looper.layers_status_countdown = 0;
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { active_layers, .. }) => assert_eq!(active_layers, 2),
            other => panic!("expected initial LooperLayers, got {other:?}"),
        }
        assert_eq!(
            looper.layers_status_countdown, LAYER_STATUS_INTERVAL_POLLS,
            "countdown resets to 32 after periodic layer poll"
        );

        // UndoLayer sets layers_dirty = true while countdown == 32; VERY NEXT poll must flush active_layers == 1!
        looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::UndoLayer)));
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { active_layers, .. }) => {
                assert_eq!(
                    active_layers, 1,
                    "UndoLayer must flush updated LooperLayers(active_layers=1) on the very next poll"
                );
            }
            other => panic!("UndoLayer must bypass countdown when layers_dirty, got {other:?}"),
        }

        // RedoLayer must also flush immediately on the very next poll.
        looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::RedoLayer)));
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { active_layers, .. }) => assert_eq!(active_layers, 2),
            other => panic!("RedoLayer must flush immediately, got {other:?}"),
        }

        // ToggleLayerMute must also flush immediately on the very next poll.
        looper.handle_message(GraphMessage::Custom(Arc::new(
            LiveLooperCommand::ToggleLayerMute(1),
        )));
        match looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { mutes, .. }) => assert!(mutes[1]),
            other => panic!("ToggleLayerMute must flush immediately, got {other:?}"),
        }

        // Right-channel-only drum transient in a 2.0 s (88,200-frame) stereo loop where old sample stride was 86 (even!).
        let mut stereo_looper = LiveLooperNode::new();
        stereo_looper.activate_impl(48_000.0, 256);
        stereo_looper.loop_length = TWO_SEC_FRAMES;
        let bin_start_frame = (TRANSIENT_BIN * TWO_SEC_FRAMES) / LOOPER_LAYER_PEAK_BINS;
        // Write a 24-frame (~0.54 ms) right-channel-only rimshot transient inside bin 10 (Left == 0.0).
        for f in (bin_start_frame + 3)..(bin_start_frame + 27) {
            stereo_looper.base_buffer[f * LOOPER_CHANNELS] = 0.0;
            stereo_looper.base_buffer[f * LOOPER_CHANNELS + 1] = RIGHT_TRANSIENT_AMP;
        }
        stereo_looper.layers_dirty = true;
        match stereo_looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { peaks, .. }) => {
                assert!(
                    peaks[TRANSIENT_BIN] > 0.85,
                    "Right-channel stereo transient must be captured in peak bin {TRANSIENT_BIN}, got {}",
                    peaks[TRANSIENT_BIN]
                );
            }
            other => panic!("expected LooperLayers for stereo peak test, got {other:?}"),
        }

        // Verify EmbeddedLooperSlabs (`i16`) also captures the exact same Right-channel stereo transient.
        let mut emb_slabs = super::super::live_looper::embedded_slabs::EmbeddedLooperSlabs::new();
        for f in (bin_start_frame + 3)..(bin_start_frame + 27) {
            emb_slabs.write_base_sample(f * LOOPER_CHANNELS, 0.0);
            emb_slabs.write_base_sample(f * LOOPER_CHANNELS + 1, RIGHT_TRANSIENT_AMP);
        }
        stereo_looper.embedded_slabs = Some(Box::new(emb_slabs));
        stereo_looper.layers_dirty = true;
        match stereo_looper.take_priority_status() {
            Some(StatusUpdate::LooperLayers { peaks, .. }) => {
                assert!(
                    peaks[TRANSIENT_BIN] > 0.85,
                    "Embedded i16 stereo slabs must capture Right-channel transient in bin {TRANSIENT_BIN}, got {}",
                    peaks[TRANSIENT_BIN]
                );
            }
            other => panic!("expected embedded LooperLayers, got {other:?}"),
        }
    }
}
