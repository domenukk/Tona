// Real-time audio telemetry analyzer (`M1.6`).
//
// `AudioTelemetryAnalyzer` computes per-track peak/RMS dBFS, master stereo peak/RMS dBFS,
// short-term and momentary EBU R128 / ITU-R BS.1770-4 K-weighted LUFS, a 64-bin
// logarithmically spaced (`20 Hz..20 kHz`) Hann-windowed FFT spectrum, and audio
// callback CPU load percentage with zero heap allocations on the audio thread.

use alloc::{vec, vec::Vec};
use core::f32::consts::TAU;

use num_complex::Complex;
use serde::{Deserialize, Serialize};

pub use crate::metronome::{
    METRONOME_BEAT_FREQ_HZ, METRONOME_BEAT_RELATIVE_GAIN, METRONOME_DOWNBEAT_FREQ_HZ,
    METRONOME_DOWNBEAT_PITCH_DROP_HZ, MetronomeClickEvent, MetronomeClickGenerator,
    SampleTransportClock, TransportClockSnapshot, VALID_COUNT_IN_BARS, db_to_linear_gain,
};
use crate::{
    dsp::{
        k_weighting::KWeightingFilter,
        loudness_meter::LoudnessMeter,
        microfft_wrapper::{Fft4096, FftImpl},
    },
    fast_math::fast_linear_to_db,
    graph::AudioBuffer,
};

/// Number of logarithmically spaced frequency bins (`20 Hz..20 kHz`) in [`RealtimeTelemetryFrame`].
pub const TELEMETRY_SPECTRUM_BINS: usize = 64;

/// FFT window size used for high-resolution logarithmic spectrum analysis.
pub const TELEMETRY_FFT_SIZE: usize = 4096;

/// Target UI refresh rate in Hz (`60 Hz`) used to hop-decimate 4096-point FFT recomputation on RT callbacks.
pub const TELEMETRY_SPECTRUM_UPDATE_HZ: f32 = 60.0;

/// Lowest frequency represented in the 64-bin logarithmic spectrum (`20 Hz`).
pub const TELEMETRY_MIN_FREQ_HZ: f32 = 20.0;

/// Highest frequency represented in the 64-bin logarithmic spectrum (`20 kHz`).
pub const TELEMETRY_MAX_FREQ_HZ: f32 = 20_000.0;

/// Digital silence floor in dBFS (`-120.0 dBFS`, strictly below `-96.0 dBFS`).
pub const TELEMETRY_SILENCE_FLOOR_DB: f32 = -120.0;

/// EBU R128 / BS.1770 loudness meter floor in LUFS when silent (`-70.0 LUFS`).
pub const TELEMETRY_LUFS_FLOOR: f32 = -70.0;

/// Linear amplitude threshold below which a signal is treated as digital silence (`1e-6`, `-120 dBFS`).
const SILENCE_LINEAR_THRESHOLD: f32 = 1.0e-6;

/// Short-term sliding window hop count (`30` hops of `100 ms` = `3.0 s`).
const SHORT_TERM_HOPS: usize = 30;

/// Linear post-stop meter decay duration in seconds (`1.0 s`).
pub const POST_STOP_METER_DECAY_SECONDS: f32 = 1.0;

/// Default number of pre-allocated per-track meter slots in [`MeterTelemetrySnapshot`].
pub const DEFAULT_ENGINE_TELEMETRY_TRACKS: usize = 16;

/// Fixed inline capacity for [`ModulationTelemetrySnapshot`] entries (zero RT allocations).
pub const MAX_MODULATION_TELEMETRY_ENTRIES: usize = 16;

/// Default transport time-signature numerator in [`TransportSnapshot`].
pub const DEFAULT_TIME_SIG_NUMERATOR: u16 = 4;

/// Default transport time-signature denominator in [`TransportSnapshot`].
pub const DEFAULT_TIME_SIG_DENOMINATOR: u16 = 4;

/// Default tempo in beats per minute for [`TransportSnapshot`].
pub const DEFAULT_TELEMETRY_BPM: f32 = 120.0;

/// Default loop end beat in [`TransportSnapshot`].
const DEFAULT_LOOP_END_BEAT: f64 = 4.0;

/// Throttle rate in Hz for `BestEffort` `StatusQueue` pushes when a triple-buffer consumer is attached.
pub const STATUS_TELEMETRY_THROTTLE_HZ: f32 = 30.0;

/// Converts a linear amplitude `>= 0.0` to dBFS, clamped down to [`TELEMETRY_SILENCE_FLOOR_DB`].
#[inline]
#[must_use]
pub fn linear_to_dbfs(linear: f32) -> f32 {
    if linear > SILENCE_LINEAR_THRESHOLD {
        // Use exact base-10 logarithm (`20.0 * log10(x)`) for metering accuracy within ±0.01 dB.
        (20.0 * libm::log10f(linear)).max(TELEMETRY_SILENCE_FLOOR_DB)
    } else {
        TELEMETRY_SILENCE_FLOOR_DB
    }
}

/// Fast-path approximation of `linear_to_dbfs` when extreme speed is preferred.
#[inline]
#[must_use]
pub fn fast_linear_to_dbfs(linear: f32) -> f32 {
    if linear > SILENCE_LINEAR_THRESHOLD {
        fast_linear_to_db(linear).max(TELEMETRY_SILENCE_FLOOR_DB)
    } else {
        TELEMETRY_SILENCE_FLOOR_DB
    }
}

/// Computes the audio callback CPU load percentage from measured callback duration and buffer budget.
///
/// Formula: `(process_duration_ns as f32 / buffer_budget_ns as f32) * 100.0`.
#[inline]
#[must_use]
pub fn compute_cpu_load_percent(process_duration_ns: u64, buffer_budget_ns: u64) -> f32 {
    if buffer_budget_ns == 0 {
        return 0.0;
    }
    ((process_duration_ns as f32) / (buffer_budget_ns as f32)) * 100.0
}

/// Computes the real-time audio callback budget in nanoseconds for `buffer_frames` at `sample_rate`.
///
/// Uses pure integer IEEE-754 binary32 mantissa/exponent arithmetic (`0` `f64` soft-float calls)
/// while matching `(buffer_frames as f64 / f64::from(sample_rate)) * 1e9` to the nanosecond.
#[inline]
#[must_use]
pub fn compute_buffer_budget_ns(buffer_frames: usize, sample_rate: f32) -> u64 {
    const NANOS_PER_SEC_U128: u128 = 1_000_000_000;
    const F32_MIN_NORMAL_BITS: u32 = 0x0080_0000;
    const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
    const F32_MANTISSA_SCALE_EXP: i32 = 150; // 127 bias + 23 mantissa bits

    if !sample_rate.is_finite() || sample_rate <= 0.0 || buffer_frames == 0 {
        return 0;
    }
    let bits = sample_rate.to_bits();
    if bits < F32_MIN_NORMAL_BITS {
        return u64::MAX;
    }
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant24 = u128::from((bits & F32_MANTISSA_MASK) | F32_MIN_NORMAL_BITS);
    let base = (buffer_frames as u128).saturating_mul(NANOS_PER_SEC_U128);
    let shift = F32_MANTISSA_SCALE_EXP - exp;
    let quotient = if shift >= 0 {
        let lshift = shift as u32;
        if lshift >= 96 || base > (u128::MAX >> lshift) {
            return u64::MAX;
        }
        (base << lshift) / mant24
    } else {
        let rshift = (-shift) as u32;
        if rshift >= 128 {
            0
        } else {
            (base >> rshift) / mant24
        }
    };
    quotient.min(u128::from(u64::MAX)) as u64
}

/// Returns the `[low_hz, high_hz]` frequency bounds of logarithmic bin `bin_index` (`0..64`).
#[inline]
#[must_use]
pub fn spectrum_bin_frequency_bounds_hz(bin_index: usize) -> (f32, f32) {
    let clamped = bin_index.min(TELEMETRY_SPECTRUM_BINS - 1);
    let ratio = TELEMETRY_MAX_FREQ_HZ / TELEMETRY_MIN_FREQ_HZ;
    let exp0 = (clamped as f32) / (TELEMETRY_SPECTRUM_BINS as f32);
    let exp1 = ((clamped + 1) as f32) / (TELEMETRY_SPECTRUM_BINS as f32);
    let low_hz = TELEMETRY_MIN_FREQ_HZ * libm::powf(ratio, exp0);
    let high_hz = TELEMETRY_MIN_FREQ_HZ * libm::powf(ratio, exp1);
    (low_hz, high_hz)
}

/// Returns the geometric center frequency in Hz of logarithmic bin `bin_index` (`0..64`).
#[inline]
#[must_use]
pub fn spectrum_bin_center_freq_hz(bin_index: usize) -> f32 {
    let clamped = bin_index.min(TELEMETRY_SPECTRUM_BINS - 1);
    let ratio = TELEMETRY_MAX_FREQ_HZ / TELEMETRY_MIN_FREQ_HZ;
    let exp_mid = ((clamped as f32) + 0.5) / (TELEMETRY_SPECTRUM_BINS as f32);
    TELEMETRY_MIN_FREQ_HZ * libm::powf(ratio, exp_mid)
}

/// Maps a frequency in Hz (`20 Hz..20 kHz`) to its corresponding 64-bin logarithmic index (`0..64`).
#[inline]
#[must_use]
pub fn frequency_to_spectrum_bin(freq_hz: f32) -> usize {
    if freq_hz <= TELEMETRY_MIN_FREQ_HZ {
        return 0;
    }
    if freq_hz >= TELEMETRY_MAX_FREQ_HZ {
        return TELEMETRY_SPECTRUM_BINS - 1;
    }
    let ratio = TELEMETRY_MAX_FREQ_HZ / TELEMETRY_MIN_FREQ_HZ;
    let norm = libm::logf(freq_hz / TELEMETRY_MIN_FREQ_HZ) / libm::logf(ratio);
    let idx = (norm * (TELEMETRY_SPECTRUM_BINS as f32)) as usize;
    idx.min(TELEMETRY_SPECTRUM_BINS - 1)
}

/// Per-track peak and RMS level telemetry in dBFS.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackMeterReading {
    /// Zero-based track index.
    pub track_index: usize,
    /// Combined peak amplitude in dBFS (`<= -96.0` when muted/silent).
    pub peak_db: f32,
    /// Combined RMS amplitude in dBFS (`<= -96.0` when muted/silent).
    pub rms_db: f32,
    /// Per-channel `[left, right]` peak amplitude in dBFS.
    pub stereo_peak_db: [f32; 2],
    /// Per-channel `[left, right]` RMS amplitude in dBFS.
    pub stereo_rms_db: [f32; 2],
}

impl TrackMeterReading {
    /// Creates a silent [`TrackMeterReading`] for `track_index` at [`TELEMETRY_SILENCE_FLOOR_DB`].
    #[inline]
    #[must_use]
    pub const fn silent(track_index: usize) -> Self {
        Self {
            track_index,
            peak_db: TELEMETRY_SILENCE_FLOOR_DB,
            rms_db: TELEMETRY_SILENCE_FLOOR_DB,
            stereo_peak_db: [TELEMETRY_SILENCE_FLOOR_DB; 2],
            stereo_rms_db: [TELEMETRY_SILENCE_FLOOR_DB; 2],
        }
    }
}

impl Default for TrackMeterReading {
    fn default() -> Self {
        Self::silent(0)
    }
}

/// Borrowed view of a single track's audio samples for one processing block.
#[derive(Debug, Clone, Copy)]
pub enum TrackAudioSlice<'a> {
    /// Mono non-interleaved buffer `&[f32]`.
    Mono(&'a [f32]),
    /// Split stereo buffers `(left, right)`.
    Stereo(&'a [f32], &'a [f32]),
    /// Interleaved multi-channel buffer with explicit channel count and gain scalar.
    Interleaved {
        samples: &'a [f32],
        channels: usize,
        gain: f32,
    },
}

impl<'a> TrackAudioSlice<'a> {
    /// Wraps a mono sample slice.
    #[inline]
    #[must_use]
    pub const fn mono(samples: &'a [f32]) -> Self {
        Self::Mono(samples)
    }

    /// Wraps split left/right stereo sample slices.
    #[inline]
    #[must_use]
    pub const fn stereo(left: &'a [f32], right: &'a [f32]) -> Self {
        Self::Stereo(left, right)
    }

    /// Wraps an interleaved buffer with `channels` channels.
    #[inline]
    #[must_use]
    pub const fn interleaved(samples: &'a [f32], channels: usize) -> Self {
        Self::Interleaved {
            samples,
            channels,
            gain: 1.0,
        }
    }
}

/// Trait implemented by track buffer types that can be analyzed without allocation.
pub trait AsTrackAudio {
    /// Converts `self` into a borrowed [`TrackAudioSlice`].
    fn as_track_audio(&self) -> TrackAudioSlice<'_>;
}

impl AsTrackAudio for TrackAudioSlice<'_> {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        *self
    }
}

impl AsTrackAudio for &[f32] {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        TrackAudioSlice::Mono(self)
    }
}

impl AsTrackAudio for Vec<f32> {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        TrackAudioSlice::Mono(self.as_slice())
    }
}

impl AsTrackAudio for (&[f32], &[f32]) {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        TrackAudioSlice::Stereo(self.0, self.1)
    }
}

impl AsTrackAudio for AudioBuffer {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        if self.is_silent() || self.channels() == 0 {
            TrackAudioSlice::Mono(&[])
        } else {
            TrackAudioSlice::Interleaved {
                samples: self.as_raw(),
                channels: self.channels(),
                gain: self.gain(),
            }
        }
    }
}

impl AsTrackAudio for &AudioBuffer {
    #[inline]
    fn as_track_audio(&self) -> TrackAudioSlice<'_> {
        (*self).as_track_audio()
    }
}

/// Complete real-time telemetry snapshot produced by [`AudioTelemetryAnalyzer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeTelemetryFrame {
    /// Master stereo peak `[left_db, right_db]` in dBFS.
    pub master_peak_db: [f32; 2],
    /// Master stereo RMS `[left_db, right_db]` in dBFS.
    pub master_rms_db: [f32; 2],
    /// Overall master peak in dBFS (`max(left, right)`).
    pub peak_db: f32,
    /// Overall master RMS in dBFS.
    pub rms_db: f32,
    /// Short-term (`3.0 s` sliding window) K-weighted EBU R128 loudness in LUFS.
    pub short_term_lufs: f32,
    /// Momentary (`400 ms` sliding window) K-weighted EBU R128 loudness in LUFS.
    pub momentary_lufs: f32,
    /// Gated integrated programme loudness in LUFS.
    pub integrated_lufs: f32,
    /// 64 logarithmically spaced (`20 Hz..20 kHz`) Hann-windowed FFT spectrum bins in dBFS.
    #[serde(with = "serde_array_64")]
    pub spectrum_db: [f32; TELEMETRY_SPECTRUM_BINS],
    /// Audio callback CPU load percentage (`(process_duration_ns / buffer_budget_ns) * 100.0`).
    pub cpu_load_percent: f32,
    /// Measured audio callback processing time in nanoseconds.
    pub process_duration_ns: u64,
    /// Total buffer deadline budget in nanoseconds.
    pub buffer_budget_ns: u64,
    /// Number of active tracks populated in `track_meters` during the latest block.
    pub active_track_count: usize,
    /// Pre-allocated per-track peak and RMS readings (`track_meters[..active_track_count]`).
    pub track_meters: Vec<TrackMeterReading>,
}

mod serde_array_64 {
    use serde::{
        Deserializer, Serializer,
        de::{Error, SeqAccess, Visitor},
        ser::SerializeTuple,
    };

    use super::{TELEMETRY_SILENCE_FLOOR_DB, TELEMETRY_SPECTRUM_BINS};

    pub fn serialize<S: Serializer>(
        arr: &[f32; TELEMETRY_SPECTRUM_BINS],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_tuple(TELEMETRY_SPECTRUM_BINS)?;
        for &item in arr {
            seq.serialize_element(&item)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[f32; TELEMETRY_SPECTRUM_BINS], D::Error> {
        struct Array64Visitor;

        impl<'de> Visitor<'de> for Array64Visitor {
            type Value = [f32; TELEMETRY_SPECTRUM_BINS];

            fn expecting(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                formatter.write_str("an array of 64 f32 spectrum bins")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = [TELEMETRY_SILENCE_FLOOR_DB; TELEMETRY_SPECTRUM_BINS];
                for (idx, slot) in out.iter_mut().enumerate() {
                    *slot = seq
                        .next_element()?
                        .ok_or_else(|| A::Error::invalid_length(idx, &self))?;
                }
                Ok(out)
            }
        }

        deserializer.deserialize_tuple(TELEMETRY_SPECTRUM_BINS, Array64Visitor)
    }
}

/// Type alias matching the `M1.6` `RealtimeTelemetry` specification name.
pub type RealtimeTelemetry = RealtimeTelemetryFrame;

impl RealtimeTelemetryFrame {
    /// Creates a pre-allocated silent frame for up to `max_tracks` tracks.
    #[must_use]
    pub fn new_preallocated(max_tracks: usize) -> Self {
        let mut track_meters = Vec::with_capacity(max_tracks);
        for idx in 0..max_tracks {
            track_meters.push(TrackMeterReading::silent(idx));
        }
        Self {
            master_peak_db: [TELEMETRY_SILENCE_FLOOR_DB; 2],
            master_rms_db: [TELEMETRY_SILENCE_FLOOR_DB; 2],
            peak_db: TELEMETRY_SILENCE_FLOOR_DB,
            rms_db: TELEMETRY_SILENCE_FLOOR_DB,
            short_term_lufs: TELEMETRY_LUFS_FLOOR,
            momentary_lufs: TELEMETRY_LUFS_FLOOR,
            integrated_lufs: TELEMETRY_LUFS_FLOOR,
            spectrum_db: [TELEMETRY_SILENCE_FLOOR_DB; TELEMETRY_SPECTRUM_BINS],
            cpu_load_percent: 0.0,
            process_duration_ns: 0,
            buffer_budget_ns: 0,
            active_track_count: 0,
            track_meters,
        }
    }

    /// Returns the slice of active track meter readings from the most recent block.
    #[inline]
    #[must_use]
    pub fn active_tracks(&self) -> &[TrackMeterReading] {
        let end = self.active_track_count.min(self.track_meters.len());
        &self.track_meters[..end]
    }

    /// Returns the [`TrackMeterReading`] for `track_index`, if within capacity.
    #[inline]
    #[must_use]
    pub fn track_meter(&self, track_index: usize) -> Option<&TrackMeterReading> {
        self.track_meters.get(track_index)
    }

    /// Returns the index (`0..64`) and value (in dBFS) of the loudest bin in `spectrum_db`.
    #[inline]
    #[must_use]
    pub fn dominant_spectrum_bin(&self) -> (usize, f32) {
        let mut best_idx = 0;
        let mut best_db = TELEMETRY_SILENCE_FLOOR_DB;
        for (idx, &db) in self.spectrum_db.iter().enumerate() {
            if db > best_db {
                best_db = db;
                best_idx = idx;
            }
        }
        (best_idx, best_db)
    }
}

/// Precomputed FFT bin range `[k_start, k_end]` and fractional center `k_center` for one log band.
#[derive(Debug, Clone, Copy, Default)]
struct LogBinMapping {
    k_start: usize,
    k_end: usize,
    k_center: f32,
}

/// Real-time-safe audio telemetry analyzer (`M1.6`).
///
/// Pre-allocates all FFT ring buffers, Hann window tables, complex scratch buffers,
/// K-weighting filters, and per-track meter slots in [`AudioTelemetryAnalyzer::new`]
/// so that [`AudioTelemetryAnalyzer::analyze_block`] performs **zero heap allocations**.
#[derive(Debug, Clone)]
pub struct AudioTelemetryAnalyzer {
    sample_rate: f32,
    max_tracks: usize,
    /// Pre-allocated circular buffer of mono-summed master samples for `4096`-point FFT.
    fft_ring: Vec<f32>,
    fft_write_pos: usize,
    fft_samples_filled: usize,
    /// Precomputed full-window `4096`-sample Hann window coefficients.
    hann_window: Vec<f32>,
    /// Pre-allocated complex FFT buffer (`4096` complex samples).
    fft_scratch: Vec<Complex<f32>>,
    /// Pre-allocated positive-frequency linear magnitude buffer (`2049` bins).
    fft_magnitudes: Vec<f32>,
    /// Precomputed mapping from `4096`-point FFT bins to 64 log-spaced (`20 Hz..20 kHz`) bands.
    log_bin_mappings: [LogBinMapping; TELEMETRY_SPECTRUM_BINS],
    /// Precomputed geometric center frequencies in Hz for the 64 log-spaced bands.
    bin_center_frequencies_hz: [f32; TELEMETRY_SPECTRUM_BINS],
    /// Standard BS.1770-4 / EBU R128 loudness meter (`100 ms` hops, `400 ms` momentary, `3 s` short-term, gated integrated).
    loudness_meter: LoudnessMeter,
    /// Direct stereo K-weighting filters for immediate sub-hop short-term energy tracking.
    short_term_k_filters: [KWeightingFilter; 2],
    /// Ring buffer of `100 ms` K-weighted hop energies for continuous 3-second short-term LUFS.
    short_term_hop_energies: [f32; SHORT_TERM_HOPS],
    short_term_hop_write: usize,
    short_term_hops_filled: usize,
    current_hop_energy: f32,
    current_hop_frames: usize,
    hop_target_frames: usize,
    /// Accumulated non-silent frames since the last 4096-point FFT recomputation (`60 Hz` hop).
    fft_hop_frames: usize,
    fft_hop_target_frames: usize,
    spectrum_primed: bool,
    /// Pre-allocated output telemetry frame mutated in place on every `analyze_block` call.
    latest_frame: RealtimeTelemetryFrame,
}

impl AudioTelemetryAnalyzer {
    /// Creates a new [`AudioTelemetryAnalyzer`] with all FFT, LUFS, and track buffers pre-allocated.
    #[must_use]
    pub fn new(sample_rate: f32, max_tracks: usize) -> Self {
        let valid_sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        let cap_tracks = max_tracks.max(1);

        let mut hann_window = vec![0.0_f32; TELEMETRY_FFT_SIZE];
        let denom = (TELEMETRY_FFT_SIZE - 1) as f32;
        for (i, w) in hann_window.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - crate::fast_math::cos_exact_f32(TAU * (i as f32) / denom));
        }

        let mut log_bin_mappings = [LogBinMapping::default(); TELEMETRY_SPECTRUM_BINS];
        let mut bin_center_frequencies_hz = [0.0_f32; TELEMETRY_SPECTRUM_BINS];
        Self::compute_log_bin_mappings(
            valid_sr,
            &mut log_bin_mappings,
            &mut bin_center_frequencies_hz,
        );

        let hop_target_frames = ((0.1 * valid_sr) as usize).max(1);
        let fft_hop_target_frames = ((valid_sr / TELEMETRY_SPECTRUM_UPDATE_HZ) as usize).max(1);

        Self {
            sample_rate: valid_sr,
            max_tracks: cap_tracks,
            fft_ring: vec![0.0_f32; TELEMETRY_FFT_SIZE],
            fft_write_pos: 0,
            fft_samples_filled: 0,
            hann_window,
            fft_scratch: vec![Complex::new(0.0, 0.0); TELEMETRY_FFT_SIZE],
            fft_magnitudes: vec![0.0_f32; TELEMETRY_FFT_SIZE / 2 + 1],
            log_bin_mappings,
            bin_center_frequencies_hz,
            loudness_meter: LoudnessMeter::new(valid_sr, 2),
            short_term_k_filters: [
                KWeightingFilter::new(valid_sr),
                KWeightingFilter::new(valid_sr),
            ],
            short_term_hop_energies: [0.0; SHORT_TERM_HOPS],
            short_term_hop_write: 0,
            short_term_hops_filled: 0,
            current_hop_energy: 0.0,
            current_hop_frames: 0,
            hop_target_frames,
            fft_hop_frames: 0,
            fft_hop_target_frames,
            spectrum_primed: false,
            latest_frame: RealtimeTelemetryFrame::new_preallocated(cap_tracks),
        }
    }

    /// Returns the configured sample rate in Hz.
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the maximum number of pre-allocated tracks.
    #[inline]
    #[must_use]
    pub const fn max_tracks(&self) -> usize {
        self.max_tracks
    }

    /// Returns the 64 geometric center frequencies (`20 Hz..20 kHz`) in Hz.
    #[inline]
    #[must_use]
    pub const fn bin_center_frequencies_hz(&self) -> &[f32; TELEMETRY_SPECTRUM_BINS] {
        &self.bin_center_frequencies_hz
    }

    /// Returns the most recently computed [`RealtimeTelemetryFrame`].
    #[inline]
    #[must_use]
    pub const fn latest_frame(&self) -> &RealtimeTelemetryFrame {
        &self.latest_frame
    }

    /// Updates the sample rate and recomputes FFT bin mappings and K-weighting filter coefficients.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate <= 0.0 || (sample_rate - self.sample_rate).abs() < f32::EPSILON {
            return;
        }
        self.sample_rate = sample_rate;
        Self::compute_log_bin_mappings(
            sample_rate,
            &mut self.log_bin_mappings,
            &mut self.bin_center_frequencies_hz,
        );
        self.loudness_meter.set_sample_rate(sample_rate);
        for filter in &mut self.short_term_k_filters {
            filter.set_sample_rate(sample_rate);
        }
        self.hop_target_frames = ((0.1 * sample_rate) as usize).max(1);
        self.fft_hop_target_frames = ((sample_rate / TELEMETRY_SPECTRUM_UPDATE_HZ) as usize).max(1);
    }

    /// Resets all internal ring buffers, loudness filters, and meter readings to silence.
    pub fn reset(&mut self) {
        self.fft_ring.fill(0.0);
        self.fft_write_pos = 0;
        self.fft_samples_filled = 0;
        self.fft_scratch.fill(Complex::new(0.0, 0.0));
        self.fft_magnitudes.fill(0.0);
        self.loudness_meter.reset();
        for filter in &mut self.short_term_k_filters {
            filter.reset();
        }
        self.short_term_hop_energies.fill(0.0);
        self.short_term_hop_write = 0;
        self.short_term_hops_filled = 0;
        self.current_hop_energy = 0.0;
        self.current_hop_frames = 0;
        self.fft_hop_frames = 0;
        self.spectrum_primed = false;
        self.latest_frame.master_peak_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
        self.latest_frame.master_rms_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
        self.latest_frame.peak_db = TELEMETRY_SILENCE_FLOOR_DB;
        self.latest_frame.rms_db = TELEMETRY_SILENCE_FLOOR_DB;
        self.latest_frame.short_term_lufs = TELEMETRY_LUFS_FLOOR;
        self.latest_frame.momentary_lufs = TELEMETRY_LUFS_FLOOR;
        self.latest_frame.integrated_lufs = TELEMETRY_LUFS_FLOOR;
        self.latest_frame
            .spectrum_db
            .fill(TELEMETRY_SILENCE_FLOOR_DB);
        self.latest_frame.cpu_load_percent = 0.0;
        self.latest_frame.process_duration_ns = 0;
        self.latest_frame.buffer_budget_ns = 0;
        for (idx, meter) in self.latest_frame.track_meters.iter_mut().enumerate() {
            *meter = TrackMeterReading::silent(idx);
        }
    }

    /// Analyzes one audio callback block across `tracks` and master stereo (`master_left`, `master_right`).
    ///
    /// Performs **zero heap allocations** on the audio thread.
    pub fn analyze_block<T: AsTrackAudio>(
        &mut self,
        tracks: &[T],
        master_left: &[f32],
        master_right: &[f32],
        process_duration_ns: u64,
    ) -> &RealtimeTelemetryFrame {
        let frames = master_left.len().min(master_right.len());
        let budget_ns = compute_buffer_budget_ns(frames, self.sample_rate);
        self.analyze_block_with_budget(
            tracks,
            master_left,
            master_right,
            process_duration_ns,
            budget_ns,
        )
    }

    /// Analyzes one audio callback block with an explicit `buffer_budget_ns` deadline.
    ///
    /// Performs **zero heap allocations** on the audio thread.
    pub fn analyze_block_with_budget<T: AsTrackAudio>(
        &mut self,
        tracks: &[T],
        master_left: &[f32],
        master_right: &[f32],
        process_duration_ns: u64,
        buffer_budget_ns: u64,
    ) -> &RealtimeTelemetryFrame {
        // 1. Per-track peak and RMS dBFS
        let track_count = tracks.len().min(self.max_tracks);
        self.latest_frame.active_track_count = track_count;

        for (idx, track_input) in tracks.iter().take(track_count).enumerate() {
            let slice = track_input.as_track_audio();
            self.latest_frame.track_meters[idx] = Self::measure_track_slice(idx, slice);
        }
        for idx in track_count..self.max_tracks {
            self.latest_frame.track_meters[idx] = TrackMeterReading::silent(idx);
        }

        // 2. Master stereo peak/RMS dBFS + K-weighted LUFS + FFT ring buffer ingestion
        let frames = master_left.len().min(master_right.len());
        if frames == 0 {
            self.latest_frame.master_peak_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
            self.latest_frame.master_rms_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
            self.latest_frame.peak_db = TELEMETRY_SILENCE_FLOOR_DB;
            self.latest_frame.rms_db = TELEMETRY_SILENCE_FLOOR_DB;
            self.latest_frame.process_duration_ns = process_duration_ns;
            self.latest_frame.buffer_budget_ns = buffer_budget_ns;
            self.latest_frame.cpu_load_percent =
                compute_cpu_load_percent(process_duration_ns, buffer_budget_ns);
            return &self.latest_frame;
        }

        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut sum_sq_l = 0.0_f32;
        let mut sum_sq_r = 0.0_f32;

        let fft_mask = TELEMETRY_FFT_SIZE - 1;
        for i in 0..frames {
            let l = master_left[i];
            let r = master_right[i];
            let abs_l = l.abs();
            let abs_r = r.abs();
            if abs_l > peak_l {
                peak_l = abs_l;
            }
            if abs_r > peak_r {
                peak_r = abs_r;
            }
            sum_sq_l += l * l;
            sum_sq_r += r * r;

            // Feed BS.1770 loudness meter and direct K-weighted short-term window
            let frame_pair = [l, r];
            self.loudness_meter.push_frame(&frame_pair);

            let kw_l = self.short_term_k_filters[0].process(l);
            let kw_r = self.short_term_k_filters[1].process(r);
            self.current_hop_energy += kw_l * kw_l + kw_r * kw_r;
            self.current_hop_frames += 1;
            if self.current_hop_frames >= self.hop_target_frames {
                let hop_mean = self.current_hop_energy / (self.current_hop_frames as f32);
                self.short_term_hop_energies[self.short_term_hop_write] = hop_mean;
                self.short_term_hop_write = (self.short_term_hop_write + 1) % SHORT_TERM_HOPS;
                if self.short_term_hops_filled < SHORT_TERM_HOPS {
                    self.short_term_hops_filled += 1;
                }
                self.current_hop_energy = 0.0;
                self.current_hop_frames = 0;
            }

            // Feed mono-mid signal `midpoint(L, R)` into the 4096-sample FFT circular buffer
            let mid = f32::midpoint(l, r);
            self.fft_ring[self.fft_write_pos] = mid;
            self.fft_write_pos = (self.fft_write_pos + 1) & fft_mask;
            if self.fft_samples_filled < TELEMETRY_FFT_SIZE {
                self.fft_samples_filled += 1;
            }
        }

        let inv_frames = 1.0 / (frames as f32);
        let rms_l = libm::sqrtf(sum_sq_l * inv_frames);
        let rms_r = libm::sqrtf(sum_sq_r * inv_frames);
        let combined_peak = peak_l.max(peak_r);
        let combined_rms = libm::sqrtf(f32::midpoint(sum_sq_l, sum_sq_r) * inv_frames);

        self.latest_frame.master_peak_db = [linear_to_dbfs(peak_l), linear_to_dbfs(peak_r)];
        self.latest_frame.master_rms_db = [linear_to_dbfs(rms_l), linear_to_dbfs(rms_r)];
        self.latest_frame.peak_db = linear_to_dbfs(combined_peak);
        self.latest_frame.rms_db = linear_to_dbfs(combined_rms);

        // 3. Short-term, momentary, and integrated EBU R128 LUFS
        self.update_lufs_readings(combined_peak);

        // 4. 64-bin log-spaced (20 Hz..20 kHz) Hann-windowed FFT spectrum (60 Hz hop-decimated)
        if combined_peak <= SILENCE_LINEAR_THRESHOLD {
            self.fft_ring.fill(0.0);
            self.fft_write_pos = 0;
            self.fft_samples_filled = 0;
            self.fft_hop_frames = 0;
            self.spectrum_primed = false;
            self.latest_frame
                .spectrum_db
                .fill(TELEMETRY_SILENCE_FLOOR_DB);
        } else {
            self.fft_hop_frames = self.fft_hop_frames.saturating_add(frames);
            if !self.spectrum_primed || self.fft_hop_frames >= self.fft_hop_target_frames {
                self.fft_hop_frames %= self.fft_hop_target_frames;
                self.spectrum_primed = true;
                self.compute_hann_fft_spectrum();
            }
        }

        // 5. Audio callback CPU load percentage
        self.latest_frame.process_duration_ns = process_duration_ns;
        self.latest_frame.buffer_budget_ns = buffer_budget_ns;
        self.latest_frame.cpu_load_percent =
            compute_cpu_load_percent(process_duration_ns, buffer_budget_ns);

        &self.latest_frame
    }

    #[inline]
    fn measure_track_slice(track_index: usize, slice: TrackAudioSlice<'_>) -> TrackMeterReading {
        match slice {
            TrackAudioSlice::Mono(samples) => {
                if samples.is_empty() {
                    return TrackMeterReading::silent(track_index);
                }
                let mut peak = 0.0_f32;
                let mut sum_sq = 0.0_f32;
                for &s in samples {
                    let abs_s = s.abs();
                    if abs_s > peak {
                        peak = abs_s;
                    }
                    sum_sq += s * s;
                }
                let rms = libm::sqrtf(sum_sq / (samples.len() as f32));
                let peak_db = linear_to_dbfs(peak);
                let rms_db = linear_to_dbfs(rms);
                TrackMeterReading {
                    track_index,
                    peak_db,
                    rms_db,
                    stereo_peak_db: [peak_db, peak_db],
                    stereo_rms_db: [rms_db, rms_db],
                }
            }
            TrackAudioSlice::Stereo(left, right) => {
                let frames = left.len().min(right.len());
                if frames == 0 {
                    return TrackMeterReading::silent(track_index);
                }
                let mut peak_l = 0.0_f32;
                let mut peak_r = 0.0_f32;
                let mut sum_sq_l = 0.0_f32;
                let mut sum_sq_r = 0.0_f32;
                for i in 0..frames {
                    let l = left[i];
                    let r = right[i];
                    let abs_l = l.abs();
                    let abs_r = r.abs();
                    if abs_l > peak_l {
                        peak_l = abs_l;
                    }
                    if abs_r > peak_r {
                        peak_r = abs_r;
                    }
                    sum_sq_l += l * l;
                    sum_sq_r += r * r;
                }
                let inv_n = 1.0 / (frames as f32);
                let rms_l = libm::sqrtf(sum_sq_l * inv_n);
                let rms_r = libm::sqrtf(sum_sq_r * inv_n);
                let combined_peak = peak_l.max(peak_r);
                let combined_rms = libm::sqrtf(f32::midpoint(sum_sq_l, sum_sq_r) * inv_n);
                TrackMeterReading {
                    track_index,
                    peak_db: linear_to_dbfs(combined_peak),
                    rms_db: linear_to_dbfs(combined_rms),
                    stereo_peak_db: [linear_to_dbfs(peak_l), linear_to_dbfs(peak_r)],
                    stereo_rms_db: [linear_to_dbfs(rms_l), linear_to_dbfs(rms_r)],
                }
            }
            TrackAudioSlice::Interleaved {
                samples,
                channels,
                gain,
            } => {
                if channels == 0 || samples.len() < channels {
                    return TrackMeterReading::silent(track_index);
                }
                let frames = samples.len() / channels;
                let mut peak_l = 0.0_f32;
                let mut peak_r = 0.0_f32;
                let mut sum_sq_l = 0.0_f32;
                let mut sum_sq_r = 0.0_f32;
                for frame in samples.chunks_exact(channels).take(frames) {
                    let l = frame[0] * gain;
                    let r = if channels > 1 { frame[1] * gain } else { l };
                    let abs_l = l.abs();
                    let abs_r = r.abs();
                    if abs_l > peak_l {
                        peak_l = abs_l;
                    }
                    if abs_r > peak_r {
                        peak_r = abs_r;
                    }
                    sum_sq_l += l * l;
                    sum_sq_r += r * r;
                }
                let inv_n = 1.0 / (frames as f32);
                let rms_l = libm::sqrtf(sum_sq_l * inv_n);
                let rms_r = libm::sqrtf(sum_sq_r * inv_n);
                let combined_peak = peak_l.max(peak_r);
                let combined_rms = libm::sqrtf(f32::midpoint(sum_sq_l, sum_sq_r) * inv_n);
                TrackMeterReading {
                    track_index,
                    peak_db: linear_to_dbfs(combined_peak),
                    rms_db: linear_to_dbfs(combined_rms),
                    stereo_peak_db: [linear_to_dbfs(peak_l), linear_to_dbfs(peak_r)],
                    stereo_rms_db: [linear_to_dbfs(rms_l), linear_to_dbfs(rms_r)],
                }
            }
        }
    }

    fn update_lufs_readings(&mut self, block_peak: f32) {
        if let Some(st) = self.loudness_meter.short_term_lufs_f32() {
            self.latest_frame.short_term_lufs = st.max(TELEMETRY_LUFS_FLOOR);
        } else {
            // Compute BS.1770 K-weighted mean energy over all hops and partial frames collected so far
            let mut total_energy = self.current_hop_energy;
            let mut total_frames = self.current_hop_frames;
            for i in 0..self.short_term_hops_filled {
                total_energy += self.short_term_hop_energies[i] * (self.hop_target_frames as f32);
                total_frames += self.hop_target_frames;
            }
            if total_frames > 0 && block_peak > SILENCE_LINEAR_THRESHOLD {
                let mean_energy = total_energy / (total_frames as f32);
                if mean_energy > 1.0e-12 {
                    let lufs = -0.691 + 10.0 * libm::log10f(mean_energy);
                    self.latest_frame.short_term_lufs = lufs.max(TELEMETRY_LUFS_FLOOR);
                } else {
                    self.latest_frame.short_term_lufs = TELEMETRY_LUFS_FLOOR;
                }
            } else if block_peak <= SILENCE_LINEAR_THRESHOLD {
                self.latest_frame.short_term_lufs = TELEMETRY_LUFS_FLOOR;
            }
        }

        self.latest_frame.momentary_lufs = self
            .loudness_meter
            .momentary_lufs_f32()
            .map_or(self.latest_frame.short_term_lufs, |m| {
                m.max(TELEMETRY_LUFS_FLOOR)
            });

        self.latest_frame.integrated_lufs = self
            .loudness_meter
            .integrated_lufs_f32()
            .map_or(self.latest_frame.short_term_lufs, |i| {
                i.max(TELEMETRY_LUFS_FLOOR)
            });
    }

    fn compute_hann_fft_spectrum(&mut self) {
        let n_avail = self.fft_samples_filled.min(TELEMETRY_FFT_SIZE);
        if n_avail == 0 {
            self.latest_frame
                .spectrum_db
                .fill(TELEMETRY_SILENCE_FLOOR_DB);
            return;
        }

        let mask = TELEMETRY_FFT_SIZE - 1;
        if n_avail == TELEMETRY_FFT_SIZE {
            for i in 0..TELEMETRY_FFT_SIZE {
                let ring_idx = (self.fft_write_pos + i) & mask;
                let windowed = self.fft_ring[ring_idx] * self.hann_window[i];
                self.fft_scratch[i] = Complex::new(windowed, 0.0);
            }
        } else {
            let start_pos = (self.fft_write_pos + TELEMETRY_FFT_SIZE - n_avail) & mask;
            let denom = (n_avail.saturating_sub(1).max(1)) as f32;
            for i in 0..n_avail {
                let ring_idx = (start_pos + i) & mask;
                let w = 0.5 * (1.0 - crate::fast_math::cos_exact_f32(TAU * (i as f32) / denom));
                self.fft_scratch[i] = Complex::new(self.fft_ring[ring_idx] * w, 0.0);
            }
            for slot in &mut self.fft_scratch[n_avail..TELEMETRY_FFT_SIZE] {
                *slot = Complex::new(0.0, 0.0);
            }
        }

        Fft4096::forward(&mut self.fft_scratch);

        // Coherent gain normalization for Hann window: `4.0 / n_avail` maps a full-scale sine wave to `1.0` (`0 dBFS`).
        let norm = 4.0 / (n_avail as f32);
        let nyquist_bins = TELEMETRY_FFT_SIZE / 2;
        for k in 0..=nyquist_bins {
            let c = self.fft_scratch[k];
            self.fft_magnitudes[k] = libm::sqrtf(c.re * c.re + c.im * c.im) * norm;
        }

        for (bin_idx, mapping) in self.log_bin_mappings.iter().enumerate() {
            let k_base = (mapping.k_center as usize).clamp(1, nyquist_bins - 1);
            let frac = (mapping.k_center - (k_base as f32)).clamp(0.0, 1.0);
            let center_mag = self.fft_magnitudes[k_base] * (1.0 - frac)
                + self.fft_magnitudes[(k_base + 1).min(nyquist_bins)] * frac;

            let mut bin_mag = center_mag;
            if mapping.k_start <= mapping.k_end {
                let start = mapping.k_start.clamp(1, nyquist_bins - 1);
                let end = mapping.k_end.clamp(start, nyquist_bins - 1);
                for k in start..=end {
                    let m = self.fft_magnitudes[k];
                    // Capture local spectral peaks inside the bin's frequency interval, or all bins when full window is filled
                    let is_local_peak =
                        m >= self.fft_magnitudes[k - 1] && m >= self.fft_magnitudes[k + 1];
                    if (is_local_peak || n_avail >= 1024) && m > bin_mag {
                        bin_mag = m;
                    }
                }
            }

            self.latest_frame.spectrum_db[bin_idx] = linear_to_dbfs(bin_mag);
        }
    }

    fn compute_log_bin_mappings(
        sample_rate: f32,
        mappings: &mut [LogBinMapping; TELEMETRY_SPECTRUM_BINS],
        centers_hz: &mut [f32; TELEMETRY_SPECTRUM_BINS],
    ) {
        let bin_hz = sample_rate / (TELEMETRY_FFT_SIZE as f32);
        let max_k = TELEMETRY_FFT_SIZE / 2 - 1;
        for bin_idx in 0..TELEMETRY_SPECTRUM_BINS {
            let (low_hz, high_hz) = spectrum_bin_frequency_bounds_hz(bin_idx);
            let center_hz = spectrum_bin_center_freq_hz(bin_idx);
            centers_hz[bin_idx] = center_hz;

            let k_low = crate::fast_math::ceil_f32(low_hz / bin_hz) as usize;
            let k_high = crate::fast_math::floor_f32(high_hz / bin_hz) as usize;
            let k_center = (center_hz / bin_hz).clamp(1.0, max_k as f32);

            mappings[bin_idx] = LogBinMapping {
                k_start: k_low.clamp(1, max_k),
                k_end: k_high.clamp(1, max_k),
                k_center,
            };
        }
    }
}

/// Lock-free triple-buffered audio meter, loudness, FFT spectrum, and CPU snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeterTelemetrySnapshot {
    /// Complete real-time telemetry frame (master peak/RMS, LUFS, 64-bin FFT, per-track meters, CPU %).
    pub frame: RealtimeTelemetryFrame,
    /// `true` while meters are smoothly decaying toward silence during the post-stop decay window.
    pub decaying_after_stop: bool,
}

impl MeterTelemetrySnapshot {
    /// Creates a pre-allocated silent snapshot with `max_tracks` per-track slots.
    #[must_use]
    pub fn new_preallocated(max_tracks: usize) -> Self {
        Self {
            frame: RealtimeTelemetryFrame::new_preallocated(max_tracks),
            decaying_after_stop: false,
        }
    }

    /// Copies all telemetry fields from `src` in place with zero heap allocations.
    pub fn copy_from_frame(&mut self, src: &RealtimeTelemetryFrame, decaying_after_stop: bool) {
        self.frame.master_peak_db = src.master_peak_db;
        self.frame.master_rms_db = src.master_rms_db;
        self.frame.peak_db = src.peak_db;
        self.frame.rms_db = src.rms_db;
        self.frame.short_term_lufs = src.short_term_lufs;
        self.frame.momentary_lufs = src.momentary_lufs;
        self.frame.integrated_lufs = src.integrated_lufs;
        self.frame.spectrum_db = src.spectrum_db;
        self.frame.cpu_load_percent = src.cpu_load_percent;
        self.frame.process_duration_ns = src.process_duration_ns;
        self.frame.buffer_budget_ns = src.buffer_budget_ns;
        let count = src.track_meters.len().min(self.frame.track_meters.len());
        self.frame.track_meters[..count].copy_from_slice(&src.track_meters[..count]);
        self.frame.active_track_count = src.active_track_count.min(count);
        self.decaying_after_stop = decaying_after_stop;
    }

    /// Resets all meter fields in place to digital silence without reallocating.
    pub fn reset_to_silence(&mut self) {
        self.frame.master_peak_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
        self.frame.master_rms_db = [TELEMETRY_SILENCE_FLOOR_DB; 2];
        self.frame.peak_db = TELEMETRY_SILENCE_FLOOR_DB;
        self.frame.rms_db = TELEMETRY_SILENCE_FLOOR_DB;
        self.frame.short_term_lufs = TELEMETRY_LUFS_FLOOR;
        self.frame.momentary_lufs = TELEMETRY_LUFS_FLOOR;
        self.frame.integrated_lufs = TELEMETRY_LUFS_FLOOR;
        self.frame.spectrum_db.fill(TELEMETRY_SILENCE_FLOOR_DB);
        self.frame.active_track_count = 0;
        for (idx, reading) in self.frame.track_meters.iter_mut().enumerate() {
            *reading = TrackMeterReading::silent(idx);
        }
        self.decaying_after_stop = false;
    }
}

impl Default for MeterTelemetrySnapshot {
    fn default() -> Self {
        Self::new_preallocated(DEFAULT_ENGINE_TELEMETRY_TRACKS)
    }
}

/// Lock-free triple-buffered transport and audible playhead snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransportSnapshot {
    /// Whether transport playback is currently running.
    pub playing: bool,
    /// Whether transport recording is currently armed/active.
    pub recording: bool,
    /// Render-ahead sample position currently processed by the DSP engine.
    pub render_sample: u64,
    /// Audible playhead sample position (`render_sample.saturating_sub(output_latency_frames)`).
    pub audible_sample: u64,
    /// Output latency in frames subtracted from `render_sample` to compute `audible_sample`.
    pub output_latency_frames: u64,
    /// Current timeline position in beats.
    pub bar_beat: f64,
    /// Current tempo in beats per minute.
    pub bpm: f32,
    /// Current time-signature numerator.
    pub time_sig_num: u16,
    /// Current time-signature denominator.
    pub time_sig_den: u16,
    /// Whether transport looping is enabled.
    pub loop_enabled: bool,
    /// Loop start position in beats.
    pub loop_start_beat: f64,
    /// Loop end position in beats.
    pub loop_end_beat: f64,
}

impl Default for TransportSnapshot {
    fn default() -> Self {
        Self {
            playing: false,
            recording: false,
            render_sample: 0,
            audible_sample: 0,
            output_latency_frames: 0,
            bar_beat: 0.0,
            bpm: DEFAULT_TELEMETRY_BPM,
            time_sig_num: DEFAULT_TIME_SIG_NUMERATOR,
            time_sig_den: DEFAULT_TIME_SIG_DENOMINATOR,
            loop_enabled: false,
            loop_start_beat: 0.0,
            loop_end_beat: DEFAULT_LOOP_END_BEAT,
        }
    }
}

/// Lock-free triple-buffered snapshot of active modulation arc telemetry.
#[derive(Debug, Clone, PartialEq)]
pub struct ModulationTelemetrySnapshot {
    /// Number of valid entries in `entries[..active_count]`.
    pub active_count: usize,
    /// Inline fixed-capacity modulation arc readings (zero RT allocations).
    pub entries: [crate::modulation::ModArcTelemetry; MAX_MODULATION_TELEMETRY_ENTRIES],
}

impl ModulationTelemetrySnapshot {
    /// Returns the slice of active modulation arc entries.
    #[inline]
    #[must_use]
    pub fn active_entries(&self) -> &[crate::modulation::ModArcTelemetry] {
        let len = self.active_count.min(MAX_MODULATION_TELEMETRY_ENTRIES);
        &self.entries[..len]
    }

    /// Copies active modulation telemetry entries in place with zero heap allocations.
    #[inline]
    pub fn copy_from_slice(&mut self, src: &[crate::modulation::ModArcTelemetry]) {
        let count = src.len().min(MAX_MODULATION_TELEMETRY_ENTRIES);
        self.entries[..count].copy_from_slice(&src[..count]);
        self.active_count = count;
    }
}

impl Default for ModulationTelemetrySnapshot {
    fn default() -> Self {
        Self {
            active_count: 0,
            entries: [crate::modulation::ModArcTelemetry {
                node_id: 0,
                param_index: 0,
                base_value: 0.0,
                current_value: 0.0,
                min_bound: 0.0,
                max_bound: 0.0,
            }; MAX_MODULATION_TELEMETRY_ENTRIES],
        }
    }
}
