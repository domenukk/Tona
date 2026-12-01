//! Zero-allocation real-time block metering, gain-reduction inspection, modulation arc reads,
//! and off-RT manifest serialization for [`crate::WasmAudioRuntime`].

use audio_engine::{
    engine::types::BufferRef,
    graph::{AudioBuffer, DataValue, NodeId, buffers::audio_buffer::stereo_balance_gains},
    modules::{
        compressor::CompressorNode, limiter::LimiterNode, master_bus::MasterBusNode,
        multiband_comp::MultibandCompNode,
    },
};

use super::{
    DynamicsNodeKind, EQ_FFT_RING_LEN, MAX_COMP_GR_DB, TELEM_MAX_TRACK_METERS,
    TelemetryCompressorSlotDto, TelemetryManifestDto, TelemetryModRouteDto, WARM_EQ_SPECTRUM,
    parse_ascii_usize,
};
use crate::{
    WasmAudioRuntime,
    constants::{FX_INFIX, MASTER_FFT_RING_LEN, TRACK_PREFIX},
};

const MASTER_FFT_RING_MASK: usize = MASTER_FFT_RING_LEN - 1;
const EQ_FFT_RING_MASK: usize = EQ_FFT_RING_LEN - 1;

const LINEAR_GR_EPS: f32 = 1.0e-6;
const PAN_CENTER_EPS: f32 = 1.0e-6;
const GAIN_TO_DB_SCALE: f32 = 20.0;
const FALLBACK_EMPTY_MANIFEST_JSON: &str =
    r#"{"track_ids":[],"compressor_slots":[],"mod_routes":[],"selected_eq_track":null}"#;

/// Zero-allocation view of a node's output audio buffer honoring `silent`, lazy `gain`, and `pan`.
#[derive(Debug, Clone, Copy)]
struct NodeAudioTap<'a> {
    samples: &'a [f32],
    channels: usize,
    gain_l: f32,
    gain_r: f32,
    silent: bool,
}

impl<'a> NodeAudioTap<'a> {
    #[inline]
    fn from_audio_buffer(buf: &'a AudioBuffer) -> Self {
        let channels = buf.channels().max(1);
        let gain = buf.gain;
        if buf.is_silent() || !gain.is_finite() || gain == 0.0 {
            return Self {
                samples: &[],
                channels,
                gain_l: 0.0,
                gain_r: 0.0,
                silent: true,
            };
        }
        let pan = if buf.pan.is_finite() {
            buf.pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let (gain_l, gain_r) = if pan.abs() <= PAN_CENTER_EPS {
            (gain, gain)
        } else {
            match channels {
                1 => {
                    let (bal_l, bal_r) = stereo_balance_gains(pan);
                    let mono_gain = gain * core::f32::consts::FRAC_1_SQRT_2;
                    (mono_gain * bal_l, mono_gain * bal_r)
                }
                2 => {
                    let (bal_l, bal_r) = stereo_balance_gains(pan);
                    (gain * bal_l, gain * bal_r)
                }
                _ => (gain, gain),
            }
        };
        Self {
            samples: buf.as_raw(),
            channels,
            gain_l,
            gain_r,
            silent: false,
        }
    }

    #[inline]
    fn stereo_peaks(self) -> [f32; 2] {
        if self.silent || self.samples.is_empty() {
            return [0.0, 0.0];
        }
        let mut raw_peak_l = 0.0_f32;
        let mut raw_peak_r = 0.0_f32;
        for frame in self.samples.chunks(self.channels) {
            if let Some(&s0) = frame.first() {
                let al = if s0.is_finite() { s0.abs() } else { 0.0 };
                if al > raw_peak_l {
                    raw_peak_l = al;
                }
                let ar = frame
                    .get(1)
                    .map_or(al, |&s1| if s1.is_finite() { s1.abs() } else { 0.0 });
                if ar > raw_peak_r {
                    raw_peak_r = ar;
                }
            }
        }
        let peak_l = raw_peak_l * self.gain_l.abs();
        let peak_r = raw_peak_r * self.gain_r.abs();
        [
            if peak_l.is_finite() { peak_l } else { 0.0 },
            if peak_r.is_finite() { peak_r } else { 0.0 },
        ]
    }
}

/// Resolves `node_id` in `O(1)` via `cached_dense` when `state.dense_to_id` matches, falling back
/// to `node_id_to_dense` only if graph compaction ran without a telemetry rebuild.
#[inline]
fn resolve_verified_dense_id(
    state: &audio_engine::engine::AudioThreadState,
    node_id: NodeId,
    cached_dense: Option<usize>,
) -> Option<usize> {
    if let Some(dense) = cached_dense
        && state.dense_to_id.get(dense).copied() == Some(node_id)
    {
        return Some(dense);
    }
    state.node_id_to_dense.get(&node_id).copied()
}

fn read_node_audio_tap(
    state: &audio_engine::engine::AudioThreadState,
    node_id: NodeId,
    cached_dense: Option<usize>,
) -> Option<NodeAudioTap<'_>> {
    let dense_id = resolve_verified_dense_id(state, node_id, cached_dense)?;
    let alloc = state.node_allocations.get(dense_id)?.as_ref()?;
    for out_ref in &alloc.outputs {
        if let BufferRef::Audio(buf_idx) = *out_ref
            && let Some(Some(DataValue::Audio(buf))) = state.buffers.get(buf_idx)
        {
            return Some(NodeAudioTap::from_audio_buffer(buf));
        }
    }
    None
}

#[inline]
fn read_audio_buffer_control_scalar(buf: &AudioBuffer) -> f32 {
    if buf.is_silent() || !buf.gain.is_finite() || buf.gain == 0.0 {
        return 0.0;
    }
    let Some(&last) = buf.as_raw().last() else {
        return 0.0;
    };
    let scaled = last * buf.gain;
    if scaled.is_finite() { scaled } else { 0.0 }
}

fn read_node_control_scalar(
    state: &audio_engine::engine::AudioThreadState,
    node_id: NodeId,
    cached_dense: Option<usize>,
) -> Option<f32> {
    let dense_id = resolve_verified_dense_id(state, node_id, cached_dense)?;
    let alloc = state.node_allocations.get(dense_id)?.as_ref()?;
    for out_ref in &alloc.outputs {
        match *out_ref {
            BufferRef::Control(buf_idx) => {
                if let Some(Some(DataValue::Control(val))) = state.buffers.get(buf_idx) {
                    return Some(if val.is_finite() { *val } else { 0.0 });
                }
            }
            BufferRef::Audio(buf_idx) => {
                if let Some(Some(DataValue::Audio(buf))) = state.buffers.get(buf_idx) {
                    return Some(read_audio_buffer_control_scalar(buf));
                }
            }
            _ => {}
        }
    }
    None
}

#[inline]
fn linear_gr_to_positive_db(linear_gain: f32) -> f32 {
    if !linear_gain.is_finite() || linear_gain >= 1.0 - LINEAR_GR_EPS {
        return 0.0;
    }
    (-GAIN_TO_DB_SCALE * linear_gain.max(LINEAR_GR_EPS).log10()).clamp(0.0, MAX_COMP_GR_DB)
}

impl WasmAudioRuntime {
    /// Feeds newly rendered stereo audio into multi-block peak/RMS/correlation accumulators,
    /// Master & Track EQ stereo-midpoint FFT rings, per-track running peak meters, and (strictly
    /// while `is_running`) the K-weighted BS.1770-4 loudness meter with zero heap allocations.
    pub(crate) fn feed_telemetry_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        if self.telemetry_ext.master_phase_inverted {
            for i in 0..frames {
                left[i] = -left[i];
                right[i] = -right[i];
            }
        }

        let mut peak_l = self.telemetry_ext.accum_peak_l;
        let mut peak_r = self.telemetry_ext.accum_peak_r;
        let mut sum_sq_l = self.telemetry_ext.accum_sum_sq_l;
        let mut sum_sq_r = self.telemetry_ext.accum_sum_sq_r;
        let mut sum_lr = self.telemetry_ext.accum_sum_lr;
        let mut master_pos = self.telemetry_ext.master_fft_write_pos & MASTER_FFT_RING_MASK;

        for i in 0..frames {
            let raw_l = left[i];
            let raw_r = right[i];
            let l = if raw_l.is_finite() { raw_l } else { 0.0 };
            let r = if raw_r.is_finite() { raw_r } else { 0.0 };
            let al = l.abs();
            let ar = r.abs();
            if al > peak_l {
                peak_l = al;
            }
            if ar > peak_r {
                peak_r = ar;
            }
            let dl = f64::from(l);
            let dr = f64::from(r);
            sum_sq_l += dl * dl;
            sum_sq_r += dr * dr;
            sum_lr += dl * dr;
            self.telemetry_ext.master_fft_ring[master_pos] = f32::midpoint(l, r);
            master_pos = (master_pos + 1) & MASTER_FFT_RING_MASK;
        }
        self.telemetry_ext.accum_peak_l = peak_l;
        self.telemetry_ext.accum_peak_r = peak_r;
        self.telemetry_ext.accum_sum_sq_l = sum_sq_l;
        self.telemetry_ext.accum_sum_sq_r = sum_sq_r;
        self.telemetry_ext.accum_sum_lr = sum_lr;
        self.telemetry_ext.accum_frames = self.telemetry_ext.accum_frames.saturating_add(frames);
        self.telemetry_ext.master_fft_write_pos = master_pos;

        if self.runtime.is_running {
            for i in 0..frames {
                self.telemetry_ext
                    .loudness_meter
                    .push_frame(&[left[i], right[i]]);
            }
        }

        if self.runtime.is_running || self.audition_frames_remaining > 0 {
            let track_count = self
                .telemetry_ext
                .track_meters
                .len()
                .min(TELEM_MAX_TRACK_METERS);
            for slot_idx in 0..track_count {
                let peaks = self.sample_track_tap_peaks_in_place(slot_idx);
                let running = &mut self.telemetry_ext.track_running_peaks[slot_idx];
                if peaks[0] > running[0] {
                    running[0] = peaks[0];
                }
                if peaks[1] > running[1] {
                    running[1] = peaks[1];
                }
            }
        }

        self.push_selected_track_eq_ring(left, right, frames);
    }

    fn push_selected_track_eq_ring(&mut self, left: &[f32], right: &[f32], frames: usize) {
        if self.telemetry_ext.eq_fft_ring.len() < EQ_FFT_RING_LEN {
            return;
        }
        let tap_target = self
            .telemetry_ext
            .selected_eq_track_idx
            .and_then(|idx| self.telemetry_ext.track_meters.get(idx))
            .map(|slot| (slot.eq_tap_node_id, slot.eq_tap_dense_id));

        if let Some((node_id, cached_dense)) = tap_target {
            if let Some(tap) =
                read_node_audio_tap(&self.runtime.context.state, node_id, cached_dense)
                && !tap.silent
            {
                let avail_frames = tap.samples.len() / tap.channels;
                if avail_frames > 0 {
                    let mut pos = self.telemetry_ext.eq_fft_write_pos & EQ_FFT_RING_MASK;
                    for frame_idx in 0..avail_frames {
                        let base = frame_idx * tap.channels;
                        let raw_l = tap.samples[base];
                        let raw_r = if tap.channels > 1 {
                            tap.samples[base + 1]
                        } else {
                            raw_l
                        };
                        let scaled_l = raw_l * tap.gain_l;
                        let scaled_r = raw_r * tap.gain_r;
                        let l = if scaled_l.is_finite() { scaled_l } else { 0.0 };
                        let r = if scaled_r.is_finite() { scaled_r } else { 0.0 };
                        self.telemetry_ext.eq_fft_ring[pos] = f32::midpoint(l, r);
                        pos = (pos + 1) & EQ_FFT_RING_MASK;
                    }
                    self.telemetry_ext.eq_fft_write_pos = pos;
                    return;
                }
            }
            let mut pos = self.telemetry_ext.eq_fft_write_pos & EQ_FFT_RING_MASK;
            for _ in 0..frames {
                self.telemetry_ext.eq_fft_ring[pos] = 0.0;
                pos = (pos + 1) & EQ_FFT_RING_MASK;
            }
            self.telemetry_ext.eq_fft_write_pos = pos;
            return;
        }

        let mut pos = self.telemetry_ext.eq_fft_write_pos & EQ_FFT_RING_MASK;
        for i in 0..frames {
            self.telemetry_ext.eq_fft_ring[pos] = f32::midpoint(left[i], right[i]);
            pos = (pos + 1) & EQ_FFT_RING_MASK;
        }
        self.telemetry_ext.eq_fft_write_pos = pos;
    }

    #[inline]
    fn sample_track_tap_peaks_in_place(&self, slot_idx: usize) -> [f32; 2] {
        let Some(slot) = self.telemetry_ext.track_meters.get(slot_idx) else {
            return [0.0, 0.0];
        };
        let Some(tap) = read_node_audio_tap(
            &self.runtime.context.state,
            slot.meter_node_id,
            slot.meter_dense_id,
        ) else {
            return [0.0, 0.0];
        };
        tap.stereo_peaks()
    }

    /// Reads ballistic-released multi-block stereo peak `[peak_l, peak_r]` for `slot_idx` (zero allocs).
    #[must_use]
    pub(crate) const fn read_track_meter_peaks_in_place(&self, slot_idx: usize) -> [f32; 2] {
        if slot_idx >= TELEM_MAX_TRACK_METERS {
            return [0.0, 0.0];
        }
        self.telemetry_ext.track_ballistic_peaks[slot_idx]
    }

    /// Reads positive gain reduction in dB (`0.0..=48.0`) for `slot_idx` (zero allocs).
    #[must_use]
    pub(crate) fn read_compressor_gr_db_in_place(&self, slot_idx: usize) -> f32 {
        let Some(slot) = self.telemetry_ext.compressor_slots.get(slot_idx) else {
            return 0.0;
        };
        let Some(dense_id) =
            resolve_verified_dense_id(&self.runtime.context.state, slot.node_id, slot.dense_id)
        else {
            return 0.0;
        };
        let Some(Some(node_box)) = self.runtime.context.state.nodes.get(dense_id) else {
            return 0.0;
        };
        let any_ref = node_box.as_any();
        match slot.kind {
            DynamicsNodeKind::Compressor => {
                any_ref.downcast_ref::<CompressorNode>().map_or(0.0, |c| {
                    if c.envelope.is_finite() {
                        c.envelope.clamp(0.0, MAX_COMP_GR_DB)
                    } else {
                        0.0
                    }
                })
            }
            DynamicsNodeKind::Limiter => any_ref
                .downcast_ref::<LimiterNode>()
                .map_or(0.0, |l| linear_gr_to_positive_db(l.current_gr)),
            DynamicsNodeKind::MasterBus => any_ref
                .downcast_ref::<MasterBusNode>()
                .map_or(0.0, |m| linear_gr_to_positive_db(m.limiter_node.current_gr)),
            DynamicsNodeKind::MultibandComp => {
                any_ref
                    .downcast_ref::<MultibandCompNode>()
                    .map_or(0.0, |mb| {
                        let mut max_gr = 0.0_f32;
                        for band in &mb.bands {
                            if band.current_gr_db.is_finite() {
                                let gr = (-band.current_gr_db).max(0.0);
                                if gr > max_gr {
                                    max_gr = gr;
                                }
                            }
                        }
                        max_gr.clamp(0.0, MAX_COMP_GR_DB)
                    })
            }
        }
    }

    /// Reads live `[base_value, current_value, depth, excursion]` for modulation route `route_idx` (zero allocs).
    #[must_use]
    pub(crate) fn read_mod_arc_in_place(&self, route_idx: usize) -> [f32; 4] {
        if let Some(matrix_arc) = self.runtime.active_modulations.get(route_idx) {
            let depth = (matrix_arc.max_bound - matrix_arc.min_bound)
                .abs()
                .clamp(0.0, 1.0);
            let excursion = (matrix_arc.current_value - matrix_arc.base_value).clamp(-1.0, 1.0);
            return [
                matrix_arc.base_value,
                matrix_arc.current_value,
                depth,
                excursion,
            ];
        }
        let Some(route) = self.telemetry_ext.mod_routes.get(route_idx) else {
            return [0.0; 4];
        };
        let live_signal = route
            .source_node_id
            .and_then(|nid| {
                read_node_control_scalar(&self.runtime.context.state, nid, route.source_dense_id)
            })
            .unwrap_or(0.0);
        let excursion = (live_signal * route.depth).clamp(-1.0, 1.0);
        let current = (route.base_value + excursion).clamp(0.0, 1.0);
        [route.base_value, current, route.depth, excursion]
    }

    /// Selects the active track whose post-EQ buffer feeds the 64-bin log-scale EQ FFT (zero allocs).
    pub(crate) fn set_selected_telemetry_track_internal(&mut self, track_name: &str) -> bool {
        let trimmed = track_name.trim();
        let stripped = trimmed.strip_prefix(TRACK_PREFIX).unwrap_or(trimmed);
        if let Some(idx) = self
            .telemetry_ext
            .track_meters
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(stripped))
        {
            if self.telemetry_ext.selected_eq_track_idx != Some(idx) {
                self.telemetry_ext.selected_eq_track_idx = Some(idx);
                self.telemetry_ext.eq_fft_ring.fill(0.0);
                self.telemetry_ext.eq_fft_write_pos = 0;
                self.telemetry_ext.eq_spectrum_smoothed.fill(0.0);
                self.telemetry_ext.spectrum_warm_mask &= !WARM_EQ_SPECTRUM;
            }
            return true;
        }
        false
    }

    /// Serializes the deterministic binary-telemetry slot manifest as JSON off the real-time thread.
    #[must_use]
    pub(crate) fn build_telemetry_manifest_json(&self) -> String {
        let selected_eq_track = self
            .telemetry_ext
            .selected_eq_track_idx
            .and_then(|idx| self.telemetry_ext.track_meters.get(idx))
            .map(|slot| slot.name.clone());
        let manifest = TelemetryManifestDto {
            track_ids: self
                .telemetry_ext
                .track_meters
                .iter()
                .map(|t| t.name.clone())
                .collect(),
            compressor_slots: self
                .telemetry_ext
                .compressor_slots
                .iter()
                .map(|c| TelemetryCompressorSlotDto {
                    slot_key: c.slot_key.clone(),
                    track_id: c.track_id.clone(),
                    slot_index: c.slot_index,
                    node_name: c.node_name.clone(),
                })
                .collect(),
            mod_routes: self
                .telemetry_ext
                .mod_routes
                .iter()
                .map(|m| TelemetryModRouteDto {
                    source_id: m.source_id.clone(),
                    target_node: m.target_node.clone(),
                    target_track: m.target_track.clone(),
                    target_param: m.target_param.clone(),
                    depth: m.depth,
                })
                .collect(),
            selected_eq_track,
        };
        match serde_json::to_string(&manifest) {
            Ok(json) => json,
            Err(err) => {
                audio_engine::logging::warn!(
                    "[tonband_wasm] telemetry_manifest_json serialization failed: {err}"
                );
                String::from(FALLBACK_EMPTY_MANIFEST_JSON)
            }
        }
    }

    /// Resolves `<track>_fx_<n>` to the exact live `NodeId` on `track`'s FX chain (zero allocs).
    #[must_use]
    pub(crate) fn resolve_fx_slot_node_id(&self, requested_name: &str) -> Option<NodeId> {
        let fx_pos = requested_name.rfind(FX_INFIX)?;
        let raw_track = &requested_name[..fx_pos];
        let slot_str = &requested_name[fx_pos + FX_INFIX.len()..];
        if raw_track.is_empty() || slot_str.is_empty() {
            return None;
        }
        let slot_num = parse_ascii_usize(slot_str)?;
        let stripped = raw_track.strip_prefix(TRACK_PREFIX).unwrap_or(raw_track);
        let meter_slot = self
            .telemetry_ext
            .track_meters
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(stripped))?;
        if slot_num == 0 {
            return Some(meter_slot.root_node_id);
        }
        meter_slot.fx_chain_nodes.get(slot_num - 1).copied()
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::{buffer_pool::PooledBuffer, engine::AudioThreadState};

    use super::*;

    fn make_stereo_buffer(samples: &[f32], silent: bool, gain: f32, pan: f32) -> AudioBuffer {
        let mut buf = AudioBuffer::from_pooled(PooledBuffer::new(samples.to_vec()), 2);
        buf.silent = silent;
        buf.gain = gain;
        buf.pan = pan;
        buf
    }

    #[test]
    fn node_audio_tap_silences_stale_recycled_and_zero_or_nan_gain_buffers() {
        let stale_silent = make_stereo_buffer(&[0.9, -0.8, 0.7, -0.6], true, 1.0, 0.0);
        let tap = NodeAudioTap::from_audio_buffer(&stale_silent);
        assert!(tap.silent);
        assert_eq!(tap.stereo_peaks(), [0.0, 0.0]);
        assert_eq!(read_audio_buffer_control_scalar(&stale_silent), 0.0);

        let zero_gain = make_stereo_buffer(&[0.9, -0.8], false, 0.0, 0.0);
        assert_eq!(
            NodeAudioTap::from_audio_buffer(&zero_gain).stereo_peaks(),
            [0.0, 0.0]
        );
        assert_eq!(read_audio_buffer_control_scalar(&zero_gain), 0.0);

        let nan_gain = make_stereo_buffer(&[0.9, -0.8], false, f32::NAN, 0.0);
        assert_eq!(
            NodeAudioTap::from_audio_buffer(&nan_gain).stereo_peaks(),
            [0.0, 0.0]
        );
        assert_eq!(read_audio_buffer_control_scalar(&nan_gain), 0.0);
    }

    #[test]
    fn node_audio_tap_applies_lazy_gain_polarity_and_constant_power_pan() {
        let scaled = make_stereo_buffer(&[0.8, -0.4, -0.2, 0.6], false, -0.25, 0.0);
        let peaks = NodeAudioTap::from_audio_buffer(&scaled).stereo_peaks();
        assert!((peaks[0] - 0.20).abs() < 1.0e-6, "peak_l={}", peaks[0]);
        assert!((peaks[1] - 0.15).abs() < 1.0e-6, "peak_r={}", peaks[1]);
        assert!((read_audio_buffer_control_scalar(&scaled) - (-0.15)).abs() < 1.0e-6);

        let hard_left = make_stereo_buffer(&[0.5, 0.5], false, 1.0, -1.0);
        let left_peaks = NodeAudioTap::from_audio_buffer(&hard_left).stereo_peaks();
        let expected_boost = 0.5 * core::f32::consts::SQRT_2;
        assert!(
            (left_peaks[0] - expected_boost).abs() < 1.0e-3,
            "left={left_peaks:?}"
        );
        assert!(
            left_peaks[1] < 1.0e-3,
            "hard-left right peak must mute: {left_peaks:?}"
        );

        let hard_right = make_stereo_buffer(&[0.5, 0.5], false, 1.0, 1.0);
        let right_peaks = NodeAudioTap::from_audio_buffer(&hard_right).stereo_peaks();
        assert!(
            right_peaks[0] < 1.0e-3,
            "hard-right left peak must mute: {right_peaks:?}"
        );
        assert!(
            (right_peaks[1] - expected_boost).abs() < 1.0e-3,
            "right={right_peaks:?}"
        );

        // Mono equal-power pan (`AudioBuffer::mix_from`): unity at hard extremes (`0.5 -> [0.5, 0.0]`),
        // `-3.01 dB` near center; multi-channel (`channels > 2`) mixes unpanned.
        let mut mono_left = AudioBuffer::from_pooled(PooledBuffer::new(vec![0.5]), 1);
        mono_left.silent = false;
        mono_left.pan = -1.0;
        let mono_peaks = NodeAudioTap::from_audio_buffer(&mono_left).stereo_peaks();
        assert!((mono_peaks[0] - 0.5).abs() < 1.0e-3, "mono={mono_peaks:?}");
        assert!(mono_peaks[1] < 1.0e-3, "mono={mono_peaks:?}");

        let mut quad = AudioBuffer::from_pooled(PooledBuffer::new(vec![0.5, 0.25, 0.1, 0.1]), 4);
        quad.silent = false;
        quad.pan = -1.0;
        let quad_peaks = NodeAudioTap::from_audio_buffer(&quad).stereo_peaks();
        assert!((quad_peaks[0] - 0.5).abs() < 1.0e-6 && (quad_peaks[1] - 0.25).abs() < 1.0e-6);
    }

    #[test]
    fn resolve_verified_dense_id_uses_cached_slot_and_rejects_stale_id() {
        let mut state = AudioThreadState::new(2, 48_000.0);
        let node_a = NodeId::new();
        let node_b = NodeId::new();
        let missing = NodeId::new();
        state.dense_to_id.push(node_a);
        state.dense_to_id.push(node_b);
        state.node_id_to_dense.insert(node_b, 1);

        // Cached slot 0 resolves `node_a` directly via `dense_to_id` even without a HashMap entry.
        assert_eq!(resolve_verified_dense_id(&state, node_a, Some(0)), Some(0));
        // Stale cached slot 0 for `node_b` detects mismatch and falls back to `node_id_to_dense`.
        assert_eq!(resolve_verified_dense_id(&state, node_b, Some(0)), Some(1));
        assert_eq!(resolve_verified_dense_id(&state, missing, Some(99)), None);
    }

    #[test]
    fn runtime_load_and_hot_reload_populate_verified_dense_ids_for_all_taps() {
        let script_v1 = concat!(
            "bpm: 120\n",
            "lead = PolySynth(waveform: #saw, cutoff: 1200hz).eq(low_freq: 120hz, low_gain: 2db).compress(thresh: -18db, ratio: 4)\n",
            "Lfo(rate: 2hz) * 0.3 -> lead.cutoff\n",
            "#a 1bar { lead [C4 E4 G4 B4] }\n",
            "song { #a }\n",
        );
        let script_v2 = concat!(
            "bpm: 128\n",
            "bass = PolySynth(waveform: #square, cutoff: 400hz)\n",
            "lead = PolySynth(waveform: #saw, cutoff: 1600hz).eq(high_freq: 6000hz, high_gain: 2db).compress(thresh: -14db, ratio: 3)\n",
            "Lfo(rate: 4hz) * 0.4 -> lead.cutoff\n",
            "#a 1bar {\n    bass [C2 _ C2 _]\n    lead [C4 E4 G4 B4]\n}\n",
            "song { #a }\n",
        );
        let mut rt = WasmAudioRuntime::new(48_000.0);
        for (idx, script) in [script_v1, script_v2].into_iter().enumerate() {
            rt.load_script_quantized(script, 0.0)
                .expect("telemetry dense_id script must load");
            assert_eq!(rt.render_planar_in_place(128), 128);
            let state = &rt.runtime.context.state;
            assert!(!rt.telemetry_ext.track_meters.is_empty(), "pass {idx}");
            assert!(!rt.telemetry_ext.compressor_slots.is_empty(), "pass {idx}");
            assert!(!rt.telemetry_ext.mod_routes.is_empty(), "pass {idx}");
            for slot in &rt.telemetry_ext.track_meters {
                let meter_dense = slot.meter_dense_id.expect("meter_dense_id cached");
                assert_eq!(
                    state.dense_to_id.get(meter_dense),
                    Some(&slot.meter_node_id)
                );
                let eq_dense = slot.eq_tap_dense_id.expect("eq_tap_dense_id cached");
                assert_eq!(state.dense_to_id.get(eq_dense), Some(&slot.eq_tap_node_id));
            }
            for comp in &rt.telemetry_ext.compressor_slots {
                let dense = comp.dense_id.expect("compressor dense_id cached");
                assert_eq!(state.dense_to_id.get(dense), Some(&comp.node_id));
            }
            for route in &rt.telemetry_ext.mod_routes {
                let src_id = route.source_node_id.expect("mod route source_node_id");
                let dense = route
                    .source_dense_id
                    .expect("mod route source_dense_id cached");
                assert_eq!(state.dense_to_id.get(dense), Some(&src_id));
            }
        }
    }
}
