//! Extended zero-allocation binary telemetry layout (`768` `f32`s).
//!
//! Provides ITU-R BS.1770-4 K-weighted loudness metering, per-track/return peak taps,
//! per-slot compressor/limiter gain reduction, live modulation arc extraction,
//! precomputed log-scale per-track EQ FFT bin mapping, and binary-searched source spans.

mod rebuild;
mod runtime_meters;

use audio_engine::{
    dsp::{loudness_meter::LoudnessMeter, microfft_wrapper::Complex},
    graph::NodeId,
};
use serde::{Deserialize, Serialize};

use crate::constants::{
    BINARY_TELEMETRY_HEADER_LEN, BINARY_TELEMETRY_SCOPE_LEN, BINARY_TELEMETRY_SPECTRUM_LEN,
    MASTER_FFT_RING_LEN,
};

/// Binary telemetry index `[8]`: stereo Pearson phase correlation in `[-1.0, +1.0]`.
pub const TELEM_IDX_PHASE_CORRELATION: usize = 8;
/// Binary telemetry index `[9]`: ITU-R BS.1770-4 K-weighted momentary loudness (400 ms, LUFS).
pub const TELEM_IDX_MOMENTARY_LUFS: usize = 9;
/// Binary telemetry index `[10]`: ITU-R BS.1770-4 K-weighted short-term loudness (3 s, LUFS).
pub const TELEM_IDX_SHORT_TERM_LUFS: usize = 10;
/// Binary telemetry index `[11]`: ITU-R BS.1770-4 K-weighted gated integrated loudness (LUFS).
pub const TELEM_IDX_INTEGRATED_LUFS: usize = 11;

/// Base 460-float legacy section end offset (header + 3x128 scopes + 64 master spectrum).
pub const BINARY_TELEMETRY_BASE_LEN: usize =
    BINARY_TELEMETRY_HEADER_LEN + BINARY_TELEMETRY_SCOPE_LEN * 3 + BINARY_TELEMETRY_SPECTRUM_LEN;

/// Binary telemetry index `[460]`: active per-track/return peak meter count (`0..=32`).
pub const TELEM_IDX_TRACK_METER_COUNT: usize = BINARY_TELEMETRY_BASE_LEN;
/// Binary telemetry index `[461]`: active compressor/limiter gain-reduction slot count (`0..=16`).
pub const TELEM_IDX_COMP_GR_COUNT: usize = BINARY_TELEMETRY_BASE_LEN + 1;
/// Binary telemetry index `[462]`: active modulation arc count (`0..=16`).
pub const TELEM_IDX_MOD_ARC_COUNT: usize = BINARY_TELEMETRY_BASE_LEN + 2;
/// Binary telemetry index `[463]`: active source span count (`0..=32`).
pub const TELEM_IDX_ACTIVE_SPAN_COUNT: usize = BINARY_TELEMETRY_BASE_LEN + 3;

/// Maximum per-track and return bus L/R meter slots in binary telemetry.
pub const TELEM_MAX_TRACK_METERS: usize = 32;
/// Floats per track meter slot (`[peak_l, peak_r]`).
pub const TELEM_TRACK_PEAK_STRIDE: usize = 2;
/// Start index (`464`) of the per-track/return L/R peak pairs (`64` floats).
pub const TELEM_OFFSET_TRACK_PEAKS: usize = BINARY_TELEMETRY_BASE_LEN + 4;

/// Maximum per-slot compressor/limiter gain-reduction entries in binary telemetry.
pub const TELEM_MAX_COMP_SLOTS: usize = 16;
/// Start index (`528`) of the per-slot compressor/limiter GR dB values (`16` floats).
pub const TELEM_OFFSET_COMP_GR: usize =
    TELEM_OFFSET_TRACK_PEAKS + TELEM_MAX_TRACK_METERS * TELEM_TRACK_PEAK_STRIDE;

/// Maximum active modulation arc entries in binary telemetry.
pub const TELEM_MAX_MOD_ARCS: usize = 16;
/// Floats per modulation arc entry (`[base_value, current_value, depth, excursion]`).
pub const TELEM_MOD_ARC_STRIDE: usize = 4;
/// Start index (`544`) of the modulation arc tuples (`64` floats).
pub const TELEM_OFFSET_MOD_ARCS: usize = TELEM_OFFSET_COMP_GR + TELEM_MAX_COMP_SLOTS;

/// Number of log-spaced (`20 Hz .. 20 kHz`) per-track post-EQ FFT bins in binary telemetry.
pub const TELEM_TRACK_EQ_SPECTRUM_LEN: usize = 64;
/// Start index (`608`) of the 64-bin log-scale per-track post-EQ spectrum (`64` floats).
pub const TELEM_OFFSET_TRACK_EQ_SPECTRUM: usize =
    TELEM_OFFSET_MOD_ARCS + TELEM_MAX_MOD_ARCS * TELEM_MOD_ARC_STRIDE;

/// Maximum active source spans streamed in binary telemetry.
pub const TELEM_MAX_ACTIVE_SPANS: usize = 32;
/// Floats per active source span (`[start_byte, end_byte, until_beat]`).
pub const TELEM_ACTIVE_SPAN_STRIDE: usize = 3;
/// Start index (`672`) of the active source spans slice (`96` floats).
pub const TELEM_OFFSET_ACTIVE_SPANS: usize =
    TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN;

/// Total fixed `f32` length (`768` floats = `3,072` bytes) of the zero-allocation binary
/// telemetry buffer (`[0..460]` backward-compatible base + `[460..768]` extended meters/GR/mod/EQ/spans).
pub const BINARY_TELEMETRY_F32_LEN: usize =
    TELEM_OFFSET_ACTIVE_SPANS + TELEM_MAX_ACTIVE_SPANS * TELEM_ACTIVE_SPAN_STRIDE;

/// Standard EBU R128 / ITU-R BS.1770-4 silence loudness floor in LUFS.
pub const LUFS_SILENCE_FLOOR: f32 = -70.0;
/// Maximum positive gain reduction magnitude reported in dB.
pub const MAX_COMP_GR_DB: f32 = 48.0;
/// Log-scale EQ FFT ring length (`2048` samples -> `1024` real FFT bins, `23.4 Hz` @ `48 kHz`).
pub const EQ_FFT_RING_LEN: usize = 2_048;
/// Real half-spectrum bin count (`2048 / 2 = 1024`) for the per-track post-EQ RTA.
pub const EQ_FFT_SPEC_LEN: usize = EQ_FFT_RING_LEN / 2;
/// Minimum log-scale EQ FFT display frequency in Hz.
pub const EQ_LOG_MIN_HZ: f32 = 20.0;
/// Maximum log-scale EQ FFT display frequency in Hz.
pub const EQ_LOG_MAX_HZ: f32 = 20_000.0;

pub(crate) const WARM_MASTER_SPECTRUM: u8 = 1 << 0;
pub(crate) const WARM_EQ_SPECTRUM: u8 = 1 << 1;

const SEND_PREFIX_LEN: usize = 5;
const RETURN_PREFIX_LEN: usize = 7;
const MAX_SEND_BIT_INDEX: usize = 64;
const MIN_LOG_FREQ_RATIO: f32 = 1.01;
const SAMPLE_RATE_CACHE_EPS_HZ: f32 = 1.0e-3;

/// Precomputed mapping from one log-spaced display bin (`0..64`) into linear FFT bins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogEqBinSpec {
    /// Inclusive lower linear FFT bin index.
    pub b0: u16,
    /// Inclusive upper linear FFT bin index (used when `!interpolate`).
    pub b1: u16,
    /// Fractional interpolation weight in `[0.0, 1.0]` between `b0` and `b0 + 1`.
    pub frac: f32,
    /// `true` to linearly interpolate `(b0, b0 + 1)`; `false` to take peak magnitude across `b0..=b1`.
    pub interpolate: bool,
}

impl LogEqBinSpec {
    const ZERO: Self = Self {
        b0: 0,
        b1: 0,
        frac: 0.0,
        interpolate: true,
    };
}

/// Precomputes the 64-bin logarithmic (`20 Hz .. 20 kHz`) FFT bin table for `(sample_rate, spec_len)`.
#[must_use]
pub fn build_log_eq_bin_table(
    sample_rate: f32,
    spec_len: usize,
) -> [LogEqBinSpec; TELEM_TRACK_EQ_SPECTRUM_LEN] {
    let mut table = [LogEqBinSpec::ZERO; TELEM_TRACK_EQ_SPECTRUM_LEN];
    if spec_len == 0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return table;
    }
    let max_bin = spec_len.saturating_sub(1).min(usize::from(u16::MAX));
    let max_bin_f32 = max_bin as f32;
    let nyquist = (sample_rate * 0.5).max(EQ_LOG_MIN_HZ * 2.0);
    let max_hz = EQ_LOG_MAX_HZ.min(nyquist);
    let ratio = (max_hz / EQ_LOG_MIN_HZ).max(MIN_LOG_FREQ_RATIO);
    let bin_hz = nyquist / (spec_len as f32);
    let inv_bins = 1.0_f32 / (TELEM_TRACK_EQ_SPECTRUM_LEN as f32);

    for (idx, entry) in table.iter_mut().enumerate() {
        let t0 = (idx as f32) * inv_bins;
        let t1 = ((idx + 1) as f32) * inv_bins;
        let f0 = EQ_LOG_MIN_HZ * ratio.powf(t0);
        let f1 = EQ_LOG_MIN_HZ * ratio.powf(t1);
        let exact_b0 = (f0 / bin_hz).clamp(0.0, max_bin_f32);
        let exact_b1 = (f1 / bin_hz).clamp(exact_b0, max_bin_f32);
        let b0 = (exact_b0.floor() as usize).min(max_bin);
        let b1 = (exact_b1.ceil() as usize).min(max_bin);
        let interpolate = b0 == b1 || b1 <= b0 + 1;
        *entry = LogEqBinSpec {
            b0: b0 as u16,
            b1: b1 as u16,
            frac: exact_b0 - (b0 as f32),
            interpolate,
        };
    }
    table
}

/// Returns `true` when `name` refers to an internal return bus (`send_0`, `send_1`, `send_2`, `return_*`).
#[must_use]
pub fn is_return_bus_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.len() >= SEND_PREFIX_LEN && trimmed[..SEND_PREFIX_LEN].eq_ignore_ascii_case("send_")
    {
        return true;
    }
    if trimmed.len() >= RETURN_PREFIX_LEN
        && trimmed[..RETURN_PREFIX_LEN].eq_ignore_ascii_case("return_")
    {
        return true;
    }
    trimmed.eq_ignore_ascii_case("reverb_bus")
        || trimmed.eq_ignore_ascii_case("delay_bus")
        || trimmed.eq_ignore_ascii_case("fx_return")
}

/// Concrete dynamics node kind inspected for real-time gain reduction metering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicsNodeKind {
    /// `CompressorNode` (`envelope` in positive dB).
    Compressor,
    /// `LimiterNode` (`current_gr` linear gain in `(0..=1]`).
    Limiter,
    /// `MultibandCompNode` (max `-band.current_gr_db` across bands).
    MultibandComp,
    /// `MasterBusNode` (`limiter_node.current_gr` linear gain).
    MasterBus,
}

/// Pre-resolved per-track or return bus meter and FX chain metadata.
#[derive(Debug, Clone)]
pub struct TrackMeterSlot {
    /// Canonical track or return bus identifier (e.g. `"lead"`, `"send_1"`).
    pub name: String,
    /// Final output node ID tapped for stereo L/R peak metering.
    pub meter_node_id: NodeId,
    /// Pre-resolved dense engine slot for `meter_node_id` (avoids RT `HashMap` probes).
    pub meter_dense_id: Option<usize>,
    /// Root generator or return entry node ID.
    pub root_node_id: NodeId,
    /// Whether this slot represents a solo-safe return bus.
    pub is_return: bool,
    /// Post-EQ node ID tapped for log-scale per-track EQ FFT (falls back to `meter_node_id`).
    pub eq_tap_node_id: NodeId,
    /// Pre-resolved dense engine slot for `eq_tap_node_id` (avoids RT `HashMap` probes).
    pub eq_tap_dense_id: Option<usize>,
    /// Ordered FX stage node IDs (`slot 1 -> fx_chain_nodes[0]`, `slot 2 -> fx_chain_nodes[1]`).
    pub fx_chain_nodes: Vec<NodeId>,
    /// Optional `StereoImager` node ID on this track for live stereo width updates.
    pub stereo_width_node_id: Option<NodeId>,
    /// Live track polarity inversion flag.
    pub phase_inverted: bool,
    /// Bitmask of send indices (`bit 0 = send_1`, `bit 1 = send_2`, ...) operating pre-fader.
    pub pre_fader_send_mask: u64,
}

/// Pre-resolved compressor/limiter node entry for live gain reduction telemetry.
#[derive(Debug, Clone)]
pub struct CompressorGrSlot {
    /// Deterministic slot key (`"<track>_fx_<n>"` or `"master"`).
    pub slot_key: String,
    /// Owning track ID (or `"master"`).
    pub track_id: String,
    /// 1-based FX slot index (`0` for master/root).
    pub slot_index: usize,
    /// Compiled graph node name.
    pub node_name: String,
    /// Live engine `NodeId`.
    pub node_id: NodeId,
    /// Pre-resolved dense engine slot for `node_id` (avoids RT `HashMap` probes).
    pub dense_id: Option<usize>,
    /// Dynamics node type for zero-alloc downcast.
    pub kind: DynamicsNodeKind,
}

/// Pre-resolved modulation route entry for live modulation ring telemetry.
#[derive(Debug, Clone)]
pub struct ModRouteSlot {
    /// Modulator source identifier (e.g. `"lfo_1"`).
    pub source_id: String,
    /// Target graph node name.
    pub target_node: String,
    /// Target track name.
    pub target_track: String,
    /// Target parameter name.
    pub target_param: String,
    /// Optional source `NodeId` for graph modulation cables.
    pub source_node_id: Option<NodeId>,
    /// Pre-resolved dense engine slot for `source_node_id` (avoids RT `HashMap` probes).
    pub source_dense_id: Option<usize>,
    /// Target `NodeId`.
    pub target_node_id: NodeId,
    /// Static configured depth.
    pub depth: f32,
    /// Unmodulated base value in `[0.0, 1.0]`.
    pub base_value: f32,
}

/// Pre-computed source byte span interval sorted by `start_beat` for zero-alloc RT queries.
#[derive(Debug, Clone, Copy)]
pub struct PrecomputedSourceSpan {
    /// Inclusive onset beat.
    pub start_beat: f64,
    /// Exclusive offset beat.
    pub until_beat: f64,
    /// UTF-8 start byte offset in `.tona` source.
    pub start_byte: u32,
    /// UTF-8 end byte offset in `.tona` source.
    pub end_byte: u32,
}

/// Off-RT telemetry manifest DTO describing deterministic slot indices in the binary `f32` buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryManifestDto {
    /// Ordered track and return IDs matching binary `track_peaks[0..count]`.
    pub track_ids: Vec<String>,
    /// Ordered compressor/limiter slots matching binary `comp_gr[0..count]`.
    pub compressor_slots: Vec<TelemetryCompressorSlotDto>,
    /// Ordered modulation routes matching binary `mod_arcs[0..count]`.
    pub mod_routes: Vec<TelemetryModRouteDto>,
    /// Currently selected track ID for the 64-bin log-scale post-EQ spectrum.
    pub selected_eq_track: Option<String>,
}

/// Single compressor/limiter slot entry inside [`TelemetryManifestDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryCompressorSlotDto {
    /// Deterministic slot key (`"<track>_fx_<n>"` or `"master"`).
    pub slot_key: String,
    /// Owning track ID (or `"master"`).
    pub track_id: String,
    /// 1-based FX slot index (`0` for master/root).
    pub slot_index: usize,
    /// Graph node name.
    pub node_name: String,
}

/// Single modulation route entry inside [`TelemetryManifestDto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryModRouteDto {
    /// Modulator source name.
    pub source_id: String,
    /// Target graph node name.
    pub target_node: String,
    /// Target track ID.
    pub target_track: String,
    /// Target parameter name.
    pub target_param: String,
    /// Configured modulation depth.
    pub depth: f32,
}

/// Pre-allocated extended telemetry state owned by [`crate::WasmAudioRuntime`].
#[derive(Debug)]
pub struct TelemetryExtState {
    /// Streaming ITU-R BS.1770-4 K-weighted stereo loudness meter (constant memory, zero RT allocs).
    pub loudness_meter: LoudnessMeter,
    /// Pre-resolved per-track and return bus meter and FX chain descriptors.
    pub track_meters: Vec<TrackMeterSlot>,
    /// Pre-resolved compressor/limiter nodes for gain reduction metering.
    pub compressor_slots: Vec<CompressorGrSlot>,
    /// Pre-resolved modulation routes for live modulation ring arcs.
    pub mod_routes: Vec<ModRouteSlot>,
    /// Pre-extracted sorted source spans from `CompiledGraph::events`.
    pub precomputed_spans: Vec<PrecomputedSourceSpan>,
    /// Monotonic running maximum of `until_beat` for `precomputed_spans[0..=i]` (`O(log E)` lower bound).
    pub span_prefix_max_until: Vec<f64>,
    /// Index into `track_meters` for the track feeding the log-scale EQ FFT ring.
    pub selected_eq_track_idx: Option<usize>,
    /// Pre-allocated 512-sample stereo-midpoint ring buffer for Master Spectrum RTA.
    pub master_fft_ring: Vec<f32>,
    /// Current write cursor inside `master_fft_ring`.
    pub master_fft_write_pos: usize,
    /// Pre-allocated 512-sample contiguous scratch buffer for Master `compute_real_spectrum`.
    pub master_fft_linear_scratch: Vec<f32>,
    /// Pre-allocated 2048-sample stereo-midpoint ring buffer for the selected track's post-EQ RTA.
    pub eq_fft_ring: Vec<f32>,
    /// Current write cursor inside `eq_fft_ring`.
    pub eq_fft_write_pos: usize,
    /// Pre-allocated 2048-sample contiguous scratch buffer for Track EQ RTA.
    pub eq_fft_linear_scratch: Vec<f32>,
    /// Pre-allocated 2048-point complex scratch buffer for zero-alloc `Fft2048::forward`.
    pub(crate) eq_fft_complex_scratch: Vec<Complex<f32>>,
    /// Precomputed 2048-point Hann window weights (`0.5 * (1 - cos(2*pi*i/(N-1)))`).
    pub(crate) eq_fft_hann_window: Vec<f32>,
    /// Persistent 1024-bin smoothed magnitude state for Track EQ RTA (eliminates `-12.04 dB` wipe).
    pub(crate) eq_spectrum_smoothed: Vec<f32>,
    /// Precomputed 64-bin logarithmic (`20 Hz .. 20 kHz`) FFT lookup table (zero RT `powf`).
    pub eq_log_bins: [LogEqBinSpec; TELEM_TRACK_EQ_SPECTRUM_LEN],
    /// Sample rate in Hz for which `eq_log_bins` was computed.
    pub eq_log_bins_sample_rate: f32,
    /// Linear FFT magnitude buffer length for which `eq_log_bins` was computed.
    pub eq_log_bins_spec_len: usize,
    /// Live master polarity inversion flag.
    pub master_phase_inverted: bool,
    /// Bitmask tracking cold-start warm state for Master (`bit 0`) and Track EQ (`bit 1`) RTAs.
    pub(crate) spectrum_warm_mask: u8,
    /// Multi-block master left peak accumulator since the previous `capture_telemetry_in_place`.
    pub(crate) accum_peak_l: f32,
    /// Multi-block master right peak accumulator since the previous `capture_telemetry_in_place`.
    pub(crate) accum_peak_r: f32,
    /// Multi-block master left squared-energy accumulator since the previous capture.
    pub(crate) accum_sum_sq_l: f64,
    /// Multi-block master right squared-energy accumulator since the previous capture.
    pub(crate) accum_sum_sq_r: f64,
    /// Multi-block master stereo cross-product accumulator since the previous capture.
    pub(crate) accum_sum_lr: f64,
    /// Total stereo frames accumulated across all `feed_telemetry_block` calls since last capture.
    pub(crate) accum_frames: usize,
    /// Ballistic-released master left peak (`~300 ms / 20 dB`).
    pub(crate) ballistic_peak_l: f32,
    /// Ballistic-released master right peak (`~300 ms / 20 dB`).
    pub(crate) ballistic_peak_r: f32,
    /// Ballistic-released master stereo RMS (`~300 ms / 20 dB`).
    pub(crate) ballistic_rms: f32,
    /// Multi-block per-track L/R peak accumulators across every rendered 128-frame block.
    pub(crate) track_running_peaks: [[f32; 2]; TELEM_MAX_TRACK_METERS],
    /// Ballistic-released per-track L/R peaks (`~300 ms / 20 dB`).
    pub(crate) track_ballistic_peaks: [[f32; 2]; TELEM_MAX_TRACK_METERS],
    /// Smoothed momentary LUFS decaying toward `-70.0` when transport is stopped & silent (`M40.5`).
    pub(crate) decayed_momentary_lufs: f32,
    /// Smoothed short-term LUFS decaying toward `-70.0` when transport is stopped & silent (`M40.5`).
    pub(crate) decayed_short_term_lufs: f32,
}

impl TelemetryExtState {
    /// Creates a pre-allocated [`TelemetryExtState`] for `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let hann_denom = (EQ_FFT_RING_LEN.saturating_sub(1)).max(1) as f32;
        let eq_fft_hann_window: Vec<f32> = (0..EQ_FFT_RING_LEN)
            .map(|i| 0.5 * (1.0 - (core::f32::consts::TAU * (i as f32) / hann_denom).cos()))
            .collect();
        Self {
            loudness_meter: LoudnessMeter::new(sample_rate, 2),
            track_meters: Vec::new(),
            compressor_slots: Vec::new(),
            mod_routes: Vec::new(),
            precomputed_spans: Vec::new(),
            span_prefix_max_until: Vec::new(),
            selected_eq_track_idx: None,
            master_fft_ring: vec![0.0_f32; MASTER_FFT_RING_LEN],
            master_fft_write_pos: 0,
            master_fft_linear_scratch: vec![0.0_f32; MASTER_FFT_RING_LEN],
            eq_fft_ring: vec![0.0_f32; EQ_FFT_RING_LEN],
            eq_fft_write_pos: 0,
            eq_fft_linear_scratch: vec![0.0_f32; EQ_FFT_RING_LEN],
            eq_fft_complex_scratch: vec![Complex::new(0.0, 0.0); EQ_FFT_RING_LEN],
            eq_fft_hann_window,
            eq_spectrum_smoothed: vec![0.0_f32; EQ_FFT_SPEC_LEN],
            eq_log_bins: build_log_eq_bin_table(sample_rate, EQ_FFT_SPEC_LEN),
            eq_log_bins_sample_rate: sample_rate,
            eq_log_bins_spec_len: EQ_FFT_SPEC_LEN,
            master_phase_inverted: false,
            spectrum_warm_mask: 0,
            accum_peak_l: 0.0,
            accum_peak_r: 0.0,
            accum_sum_sq_l: 0.0,
            accum_sum_sq_r: 0.0,
            accum_sum_lr: 0.0,
            accum_frames: 0,
            ballistic_peak_l: 0.0,
            ballistic_peak_r: 0.0,
            ballistic_rms: 0.0,
            track_running_peaks: [[0.0; 2]; TELEM_MAX_TRACK_METERS],
            track_ballistic_peaks: [[0.0; 2]; TELEM_MAX_TRACK_METERS],
            decayed_momentary_lufs: LUFS_SILENCE_FLOOR,
            decayed_short_term_lufs: LUFS_SILENCE_FLOOR,
        }
    }

    /// Returns the cached 64-bin log-EQ lookup table, refreshing only if `(sample_rate, spec_len)` changed.
    #[inline]
    pub fn ensure_eq_log_bins(
        &mut self,
        sample_rate: f32,
        spec_len: usize,
    ) -> &[LogEqBinSpec; TELEM_TRACK_EQ_SPECTRUM_LEN] {
        if self.eq_log_bins_spec_len != spec_len
            || (self.eq_log_bins_sample_rate - sample_rate).abs() > SAMPLE_RATE_CACHE_EPS_HZ
        {
            self.eq_log_bins = build_log_eq_bin_table(sample_rate, spec_len);
            self.eq_log_bins_sample_rate = sample_rate;
            self.eq_log_bins_spec_len = spec_len;
        }
        &self.eq_log_bins
    }

    /// Resets loudness history, multi-block peak/RMS accumulators, and FFT RTA state without freeing storage.
    pub fn reset_meters(&mut self) {
        self.loudness_meter.reset();
        self.master_fft_ring.fill(0.0);
        self.master_fft_write_pos = 0;
        self.eq_fft_ring.fill(0.0);
        self.eq_fft_write_pos = 0;
        self.eq_spectrum_smoothed.fill(0.0);
        self.spectrum_warm_mask = 0;
        self.accum_peak_l = 0.0;
        self.accum_peak_r = 0.0;
        self.accum_sum_sq_l = 0.0;
        self.accum_sum_sq_r = 0.0;
        self.accum_sum_lr = 0.0;
        self.accum_frames = 0;
        self.ballistic_peak_l = 0.0;
        self.ballistic_peak_r = 0.0;
        self.ballistic_rms = 0.0;
        self.track_running_peaks.fill([0.0, 0.0]);
        self.track_ballistic_peaks.fill([0.0, 0.0]);
        self.decayed_momentary_lufs = LUFS_SILENCE_FLOOR;
        self.decayed_short_term_lufs = LUFS_SILENCE_FLOOR;
    }
}

#[inline]
pub(crate) fn parse_ascii_usize(s: &str) -> Option<usize> {
    if s.is_empty() {
        return None;
    }
    let mut acc = 0usize;
    for b in s.bytes() {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    Some(acc)
}

#[inline]
pub(crate) fn send_bus_name_to_bit(bus: &str) -> Option<u32> {
    let trimmed = bus.trim();
    if let Some(slot) = tona_studio_protocol::params::SendBusSlot::from_bus_name(trimmed) {
        return Some(slot.bit_index());
    }
    let prefix = tona_studio_protocol::params::SEND_NODE_PREFIX;
    if trimmed.len() > prefix.len() && trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
        let idx = parse_ascii_usize(&trimmed[prefix.len()..])?;
        if idx < MAX_SEND_BIT_INDEX {
            return Some(idx.saturating_sub(1) as u32);
        }
    }
    None
}
