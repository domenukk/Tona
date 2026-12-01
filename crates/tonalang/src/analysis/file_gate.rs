//! Multi-format audio file decoding, sample-rate conversion, and studio mastering quality gate.
//!
//! Single-source-of-truth Rust implementation mirroring `scripts/analyze_audio.py`:
//! decodes `.wav` (PCM 8/16/24/32, `WAVE_FORMAT_EXTENSIBLE`, IEEE float 32/64), `.flac`, `.ogg`,
//! `.mp3`, and `.aiff` via Symphonia, evaluates hard technical defects and advisory checks,
//! and exports simulated device preview WAVs.

use std::{collections::BTreeMap, fs::File, path::Path, string::String, vec, vec::Vec};

#[cfg(feature = "symphonia")]
use audio_engine::io::AudioFileReader;
use audio_engine::{
    dsp::microfft_wrapper::{Complex, Fft4096, FftImpl},
    io::{BitDepth, DitherType, WavWriter},
    resample::offline_resample_interleaved,
};
use serde::{Deserialize, Serialize};

use super::{
    TonalIssue,
    device_translation::{
        DeliveryTarget, DeviceVerdict, MAX_TRANSLATION_SCORE, MultiDeviceTranslationReport,
        NO_SIGNAL_DBFS, PlaybackDevice, TRANSLATION_WINDOW_SECONDS, block_powers,
        evaluate_device_translation, gated_programme_power, loudest_window_bounds,
        phase_correlation_stereo, power_to_lufs, report_dbfs, rms_f64, round_db, round_ratio,
        simulate_device_audio, to_dbfs,
    },
    digital_artifacts::{
        DigitalArtifactReadings, MAX_ISOLATED_CLICKS_PER_MINUTE, MAX_TOP_OCTAVE_EXCESS_DB,
        MAX_TRUE_PEAK_DBTP, MAX_ZIPPER_SHARPNESS, MIN_ANALYSIS_SECONDS, TRUE_PEAK_ADVISORY_DBTP,
        measure_digital_artifacts, measure_true_peak_dbtp,
    },
    measure_tonal_balance_for_target,
    tonal::OCTAVE_CENTERS_HZ,
};

/// RMS floor (dBFS) below which an entire audio file is flagged as `silent`.
pub const SILENCE_RMS_DBFS: f64 = -60.0;
/// Linear sample magnitude threshold counted as full-scale clipping.
pub const CLIP_MAGNITUDE: f64 = 0.999;
/// Maximum permitted fraction of clipped samples before flagging `clipping`.
pub const MAX_CLIP_RATIO: f64 = 0.0001;
/// Maximum permitted absolute mean sample offset before flagging `dc_offset`.
pub const MAX_DC_OFFSET: f64 = 0.01;
/// Minimum adjacent-sample jump magnitude on mono fold-down counted as a click discontinuity.
pub const DISCONTINUITY_DELTA: f64 = 0.55;
/// Maximum permitted discontinuities per second before flagging `clicks`.
pub const MAX_DISCONTINUITIES_PER_SECOND: f64 = 1.0;
/// Minimum permitted stereo phase correlation before flagging `phase`.
pub const MIN_PHASE_CORRELATION: f64 = -0.2;
/// Minimum permitted crest factor (dB) before flagging `squashed`.
pub const MIN_CREST_FACTOR_DB: f64 = 3.0;
/// Maximum permitted fraction of 100 ms blocks below `SILENCE_RMS_DBFS` before `mostly_silent`.
pub const MAX_SILENT_RATIO: f64 = 0.5;
/// Block duration (seconds) used for silent-block ratio computation.
pub const SILENCE_BLOCK_SECONDS: f64 = 0.1;
/// Loudest-window duration (seconds) used for Goertzel spectral centroid & band probes.
pub const CENTROID_WINDOW_SECONDS: f64 = 4.0;
/// Loudest-window duration (seconds) used for file-level octave-band tonal balance.
pub const TONAL_WINDOW_SECONDS: f64 = 30.0;
/// Goertzel probe band centers (Hz) matching `PROBE_BANDS_HZ` in `scripts/audio_signal.py`.
pub const PROBE_BANDS_HZ: [u32; 14] = [
    40, 63, 100, 160, 250, 400, 630, 1000, 1600, 2500, 4000, 6300, 10_000, 16_000,
];

const SECONDS_ROUND_SCALE: f64 = 1000.0;
const DC_ROUND_SCALE: f64 = 100_000.0;
const MICRO_ROUND_SCALE: f64 = 1_000_000.0;
const TENTH_ROUND_SCALE: f64 = 10.0;
const MAX_CLICK_TIMES_LISTED: usize = 5;
const MAX_SPURS_LISTED: usize = 4;
const STEREO_CH: usize = 2;
const RIFF_MAGIC: &[u8; 4] = b"RIFF";
const WAVE_MAGIC: &[u8; 4] = b"WAVE";
const FMT_CHUNK_ID: &[u8; 4] = b"fmt ";
const DATA_CHUNK_ID: &[u8; 4] = b"data";
const WAVE_FMT_PCM: u16 = 1;
const WAVE_FMT_IEEE_FLOAT: u16 = 3;
const WAVE_FMT_EXTENSIBLE: u16 = 0xFFFE;
const PCM8_HALF: f64 = 128.0;
const PCM16_FULL: f64 = 32_768.0;
const PCM24_FULL: f64 = 8_388_608.0;
const PCM32_FULL: f64 = 2_147_483_648.0;
const TONAL_FFT_SIZE: usize = 4096;
const LR_SILENCE_FLOOR: f64 = 1e-9;
const DEFAULT_MAX_LR_IMBALANCE_DB: f64 = 1.5;
const AMBIENT_MAX_LR_IMBALANCE_DB: f64 = 2.0;

/// Deinterleaved floating-point audio decoded from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudioBuffer {
    pub channels: Vec<Vec<f32>>,
    pub sample_rate: u32,
}

impl DecodedAudioBuffer {
    /// Number of audio channels.
    #[must_use]
    pub const fn channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Number of sample frames per channel.
    #[must_use]
    pub fn frame_count(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    /// Total duration in seconds.
    #[must_use]
    pub fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            (self.frame_count() as f64) / f64::from(self.sample_rate)
        }
    }

    /// Arithmetic mono fold-down across all channels.
    #[must_use]
    pub fn to_mono(&self) -> Vec<f32> {
        let (ch, frames) = (self.channels.len(), self.frame_count());
        if ch == 0 || frames == 0 {
            return Vec::new();
        }
        if ch == 1 {
            return self.channels[0].clone();
        }
        let inv = 1.0 / (ch as f64);
        (0..frames)
            .map(|i| {
                let sum: f64 = self
                    .channels
                    .iter()
                    .map(|c| c.get(i).copied().map_or(0.0, f64::from))
                    .sum();
                (sum * inv) as f32
            })
            .collect()
    }

    /// Converts to `(left, right)` stereo (duplicating mono; taking channels 0 & 1 for >=2 ch).
    #[must_use]
    pub fn to_stereo(&self) -> (Vec<f32>, Vec<f32>) {
        match self.channels.as_slice() {
            [] => (Vec::new(), Vec::new()),
            [mono] => (mono.clone(), mono.clone()),
            [left, right, ..] => {
                let n = left.len().min(right.len());
                (left[..n].to_vec(), right[..n].to_vec())
            }
        }
    }

    /// Resamples to phase-aligned `(left, right)` stereo at `target_sr` via `StreamingLinearResampler`.
    #[must_use]
    pub fn resample_stereo_to(&self, target_sr: u32) -> (Vec<f32>, Vec<f32>) {
        let (left, right) = self.to_stereo();
        let n = left.len().min(right.len());
        if n == 0 || self.sample_rate == 0 || target_sr == 0 {
            return (Vec::new(), Vec::new());
        }
        if self.sample_rate == target_sr {
            return (left, right);
        }
        let mut inter = Vec::with_capacity(n * STEREO_CH);
        for (&l, &r) in left[..n].iter().zip(&right[..n]) {
            inter.extend_from_slice(&[l, r]);
        }
        let resampled = offline_resample_interleaved(
            &inter,
            f64::from(self.sample_rate),
            f64::from(target_sr),
            STEREO_CH,
        );
        let out_frames = resampled.len() / STEREO_CH;
        let mut out_l = Vec::with_capacity(out_frames);
        let mut out_r = Vec::with_capacity(out_frames);
        for f in 0..out_frames {
            out_l.push(resampled[f * STEREO_CH]);
            out_r.push(resampled[f * STEREO_CH + 1]);
        }
        (out_l, out_r)
    }
}

/// Options controlling [`analyze_audio_file`] and [`analyze_decoded_buffer`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAnalysisOptions {
    pub device_check: bool,
    pub target: DeliveryTarget,
}

impl FileAnalysisOptions {
    /// Enables or disables multi-device and tonal advisory evaluation.
    #[must_use]
    pub const fn with_device_check(mut self, enabled: bool) -> Self {
        self.device_check = enabled;
        self
    }

    /// Selects the [`DeliveryTarget`] threshold profile.
    #[must_use]
    pub const fn with_target(mut self, target: DeliveryTarget) -> Self {
        self.target = target;
        self
    }
}

/// Octave-band tonal balance advisory section matching `TonalBalanceReport` in `tonal_balance.py`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileTonalBalanceReport {
    pub target: DeliveryTarget,
    pub band_levels_rel_db: BTreeMap<u32, f64>,
    pub hf_slope_db_per_oct: f64,
    pub low_mid_excess_db: f64,
    pub air_rel_db: f64,
    pub stereo_width: f64,
    pub lr_balance_db: f64,
    pub issues: Vec<String>,
}

/// Complete mastering quality report for a decoded audio file (`scripts/analyze_audio.py` SSOT).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileQualityReport {
    pub path: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    pub duration_seconds: f64,
    pub peak: f64,
    pub peak_dbfs: f64,
    pub true_peak_dbtp: f64,
    pub rms: f64,
    pub rms_dbfs: f64,
    pub approx_lufs: f64,
    pub crest_factor_db: f64,
    pub dc_offset: f64,
    pub clip_count: usize,
    #[serde(alias = "clipped_sample_ratio")]
    pub clip_ratio: f64,
    pub discontinuity_count: usize,
    pub discontinuities_per_second: f64,
    #[serde(alias = "silent_ratio")]
    pub silent_block_ratio: f64,
    pub phase_correlation: f64,
    pub spectral_centroid_hz: f64,
    pub band_dbfs: BTreeMap<String, f64>,
    pub target: DeliveryTarget,
    pub defects: Vec<String>,
    pub advisories: Vec<String>,
    /// `true` iff `defects` is empty; advisories never flip `ok` to `false`.
    pub ok: bool,
    pub device_translation: Option<MultiDeviceTranslationReport>,
    pub tonal_balance: Option<FileTonalBalanceReport>,
    pub digital_artifacts: Option<DigitalArtifactReadings>,
}

#[cfg(feature = "symphonia")]
fn deinterleave(interleaved: &[f32], channels: u16, sample_rate: u32) -> DecodedAudioBuffer {
    let ch = (channels as usize).max(1);
    let frames = interleaved.len() / ch;
    let mut per_ch = vec![Vec::with_capacity(frames); ch];
    for f in 0..frames {
        for (c, dst) in per_ch.iter_mut().enumerate() {
            dst.push(interleaved[f * ch + c]);
        }
    }
    DecodedAudioBuffer {
        channels: per_ch,
        sample_rate,
    }
}

fn decode_wav_sample(fmt_tag: u16, chunk: &[u8]) -> Option<f32> {
    match (fmt_tag, chunk.len()) {
        (WAVE_FMT_PCM, 1) => Some(((f64::from(chunk[0]) - PCM8_HALF) / PCM8_HALF) as f32),
        (WAVE_FMT_PCM, 2) => {
            Some((f64::from(i16::from_le_bytes([chunk[0], chunk[1]])) / PCM16_FULL) as f32)
        }
        (WAVE_FMT_PCM, 3) => {
            let sign = if chunk[2] & 0x80 != 0 { 0xFF } else { 0x00 };
            let v = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], sign]);
            Some((f64::from(v) / PCM24_FULL) as f32)
        }
        (WAVE_FMT_PCM, 4) => {
            let v = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            Some((f64::from(v) / PCM32_FULL) as f32)
        }
        (WAVE_FMT_IEEE_FLOAT, 4) => {
            Some(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        }
        (WAVE_FMT_IEEE_FLOAT, 8) => {
            let mut arr = [0_u8; 8];
            arr.copy_from_slice(chunk);
            Some(f64::from_le_bytes(arr) as f32)
        }
        _ => None,
    }
}

fn decode_riff_wav_bytes(blob: &[u8]) -> Result<DecodedAudioBuffer, String> {
    if blob.len() < 12 || &blob[0..4] != RIFF_MAGIC || &blob[8..12] != WAVE_MAGIC {
        return Err("not a valid RIFF WAVE header".into());
    }
    let read_u16 = |o: usize| blob.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let read_u32 = |o: usize| {
        blob.get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let (mut pos, mut fmt_tag, mut channels, mut sr, mut bps) =
        (12_usize, 0_u16, 0_u16, 0_u32, 0_u16);
    let mut data_opt: Option<&[u8]> = None;

    while pos.saturating_add(8) <= blob.len() {
        let id = &blob[pos..pos + 4];
        let sz = read_u32(pos + 4).ok_or("truncated RIFF chunk")? as usize;
        let (s, e) = (pos + 8, (pos + 8).saturating_add(sz).min(blob.len()));
        if id == FMT_CHUNK_ID && sz >= 16 && e >= s + 16 {
            fmt_tag = read_u16(s).ok_or("bad fmt tag")?;
            channels = read_u16(s + 2).ok_or("bad channels")?;
            sr = read_u32(s + 4).ok_or("bad sample rate")?;
            bps = read_u16(s + 14).ok_or("bad bits_per_sample")?;
            if fmt_tag == WAVE_FMT_EXTENSIBLE && sz >= 40 && e >= s + 26 {
                fmt_tag = read_u16(s + 24).ok_or("bad extensible subformat")?;
            }
        } else if id == DATA_CHUNK_ID {
            data_opt = Some(&blob[s..e]);
            break;
        }
        pos = s.saturating_add(sz.saturating_add(sz & 1));
    }
    let data = data_opt.ok_or("WAV missing data chunk")?;
    let width = (bps / 8) as usize;
    if channels == 0 || sr == 0 || width == 0 || !bps.is_multiple_of(8) {
        return Err(format!(
            "invalid WAV fmt (ch={channels}, sr={sr}, bps={bps})"
        ));
    }
    let probe = vec![0_u8; width];
    if decode_wav_sample(fmt_tag, &probe).is_none() {
        return Err(format!("unsupported WAV tag {fmt_tag} ({bps}-bit)"));
    }
    let ch = channels as usize;
    let frame_bytes = width * ch;
    let frames = data.len() / frame_bytes;
    let mut out = vec![Vec::with_capacity(frames); ch];
    for f in 0..frames {
        for (c, dst) in out.iter_mut().enumerate() {
            let off = f * frame_bytes + c * width;
            if let Some(val) = decode_wav_sample(fmt_tag, &data[off..off + width]) {
                dst.push(val);
            }
        }
    }
    Ok(DecodedAudioBuffer {
        channels: out,
        sample_rate: sr,
    })
}

/// Decodes `.wav` (PCM 8/16/24/32, extensible, float 32/64), `.flac`, `.ogg`, `.mp3`, or `.aiff`.
///
/// # Errors
///
/// Returns a descriptive error string if the file cannot be read or decoded.
pub fn decode_audio_file(path: &Path) -> Result<DecodedAudioBuffer, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let bytes = std::fs::read(path)
        .map_err(|err| format!("failed to read audio file '{}': {err}", path.display()))?;

    if bytes.len() >= 12 && &bytes[0..4] == RIFF_MAGIC && &bytes[8..12] == WAVE_MAGIC {
        match decode_riff_wav_bytes(&bytes) {
            Ok(decoded) => return Ok(decoded),
            Err(err) => {
                tracing::debug!(error = %err, "RIFF PCM/float fast path declined; using Symphonia");
            }
        }
    }
    #[cfg(feature = "symphonia")]
    {
        match AudioFileReader::from_bytes(&bytes, ext.as_deref()) {
            Ok(r) if r.channels > 0 && r.sample_rate > 0 => {
                Ok(deinterleave(&r.data, r.channels, r.sample_rate))
            }
            Ok(r) => Err(format!(
                "invalid audio geometry ({} ch @ {} Hz)",
                r.channels, r.sample_rate
            )),
            Err(sym_err) => Err(format!("failed to decode '{}': {sym_err}", path.display())),
        }
    }
    #[cfg(not(feature = "symphonia"))]
    {
        Err(format!(
            "failed to decode '{}' (format {:?} requires `symphonia` feature)",
            path.display(),
            ext
        ))
    }
}

#[must_use]
fn round_scale(v: f64, scale: f64) -> f64 {
    if v.is_finite() {
        (v * scale).round() / scale
    } else {
        0.0
    }
}

#[must_use]
fn goertzel_power(samples: &[f32], freq_hz: f64, sr: f64) -> f64 {
    let coeff = 2.0 * (core::f64::consts::TAU * freq_hz / sr).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &sample in samples {
        let s0 = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        } + coeff * s1
            - s2;
        s2 = s1;
        s1 = s0;
    }
    (s2 * s2 + s1 * s1 - coeff * s1 * s2).max(0.0)
}

#[must_use]
fn compute_centroid_and_bands(mono: &[f32], sample_rate: u32) -> (f64, BTreeMap<String, f64>) {
    let mut bands = BTreeMap::new();
    if mono.is_empty() || sample_rate == 0 {
        return (0.0, bands);
    }
    let sr = f64::from(sample_rate);
    let (s0, s1) = loudest_window_bounds(mono, sr, CENTROID_WINDOW_SECONDS);
    let seg = &mono[s0..s1];
    if seg.is_empty() {
        return (0.0, bands);
    }
    let (nyquist, inv_n) = (0.5 * sr, 1.0 / (seg.len() as f64));
    let (mut weighted, mut total) = (0.0_f64, 0.0_f64);
    for hz in PROBE_BANDS_HZ {
        let freq = f64::from(hz);
        if freq < nyquist {
            let mag = goertzel_power(seg, freq, sr).sqrt() * inv_n;
            weighted += freq * mag;
            total += mag;
            bands.insert(
                format!("{hz}Hz"),
                report_dbfs(mag * core::f64::consts::SQRT_2),
            );
        }
    }
    (
        round_scale(
            if total > 0.0 { weighted / total } else { 0.0 },
            TENTH_ROUND_SCALE,
        ),
        bands,
    )
}

#[must_use]
fn compute_file_tonal_balance(
    buffer: &DecodedAudioBuffer,
    mono: &[f32],
    target: DeliveryTarget,
) -> Option<FileTonalBalanceReport> {
    if buffer.sample_rate == 0 || mono.len() < TONAL_FFT_SIZE {
        return None;
    }
    let sr = f64::from(buffer.sample_rate);
    let (w0, w1) = loudest_window_bounds(mono, sr, TONAL_WINDOW_SECONDS);
    let seg = &mono[w0..w1];
    if seg.len() < TONAL_FFT_SIZE {
        return None;
    }
    let hann: Vec<f32> = (0..TONAL_FFT_SIZE)
        .map(|i| {
            (0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (TONAL_FFT_SIZE as f64)).cos()))
                as f32
        })
        .collect();
    let mut bin_power = vec![0.0_f64; TONAL_FFT_SIZE / 2];
    let mut fft_buf = vec![Complex::new(0.0_f32, 0.0_f32); TONAL_FFT_SIZE];
    let (mut wins, mut off) = (0_usize, 0_usize);
    while off + TONAL_FFT_SIZE <= seg.len() {
        for j in 0..TONAL_FFT_SIZE {
            let s = seg[off + j];
            fft_buf[j] = Complex::new(if s.is_finite() { s * hann[j] } else { 0.0_f32 }, 0.0_f32);
        }
        <Fft4096 as FftImpl>::forward(&mut fft_buf);
        for (k, slot) in bin_power.iter_mut().enumerate().skip(1) {
            let c = fft_buf[k];
            *slot += f64::from(c.re) * f64::from(c.re) + f64::from(c.im) * f64::from(c.im);
        }
        wins += 1;
        off += TONAL_FFT_SIZE / 2;
    }
    if wins == 0 {
        return None;
    }
    for slot in &mut bin_power {
        *slot /= wins as f64;
    }

    let (stereo_width, lr_db) = if buffer.channels.len() >= 2 {
        let (l, r) = (&buffer.channels[0][w0..w1], &buffer.channels[1][w0..w1]);
        let side: Vec<f32> = l.iter().zip(r).map(|(&a, &b)| 0.5 * (a - b)).collect();
        let mid_r = rms_f64(seg);
        let w = if mid_r > LR_SILENCE_FLOOR {
            rms_f64(&side) / mid_r
        } else {
            0.0
        };
        let (lr_l, lr_r) = (rms_f64(l), rms_f64(r));
        let bal = if lr_l > LR_SILENCE_FLOOR && lr_r > LR_SILENCE_FLOOR {
            20.0 * (lr_r / lr_l).log10()
        } else {
            0.0
        };
        (w, bal)
    } else {
        (0.0, 0.0)
    };

    let tb = measure_tonal_balance_for_target(
        &bin_power,
        sr / (TONAL_FFT_SIZE as f64),
        stereo_width as f32,
        Some(target.as_str()),
    );
    if tb.band_levels_rel_db.is_empty() {
        return None;
    }
    let mut band_levels_rel_db = BTreeMap::new();
    for &c in &OCTAVE_CENTERS_HZ {
        if let Some(&(_, rel)) = tb.band_levels_rel_db.iter().find(|(hz, _)| *hz == c) {
            band_levels_rel_db.insert(c as u32, round_scale(f64::from(rel), TENTH_ROUND_SCALE));
        }
    }
    let mut issues: Vec<String> = tb
        .issues
        .iter()
        .map(|iss| {
            let d = match iss {
                TonalIssue::Dull | TonalIssue::Harsh => {
                    format!("1-8 kHz slope {:.1} dB/oct", tb.hf_slope_db_per_oct)
                }
                TonalIssue::Muddy => format!(
                    "250-500 Hz sits {:.1} dB over 1-2 kHz",
                    tb.low_mid_excess_db
                ),
                TonalIssue::NoAir => format!("16 kHz band {:.1} dB vs 1 kHz", tb.air_rel_db),
                TonalIssue::Narrow => format!("side/mid {stereo_width:.2}"),
            };
            format!("{}: {d}; {}", iss.tag(), iss.remedy())
        })
        .collect();
    let max_lr = if target == DeliveryTarget::Ambient {
        AMBIENT_MAX_LR_IMBALANCE_DB
    } else {
        DEFAULT_MAX_LR_IMBALANCE_DB
    };
    let lr_balance_db = round_db(lr_db);
    if lr_balance_db.abs() > max_lr {
        issues.push(format!("lr_imbalance: R-L balance {lr_balance_db:+.2} dB (max +/-{max_lr:.1} dB); center bass/lead"));
    }
    Some(FileTonalBalanceReport {
        target,
        band_levels_rel_db,
        hf_slope_db_per_oct: round_db(f64::from(tb.hf_slope_db_per_oct)),
        low_mid_excess_db: round_db(f64::from(tb.low_mid_excess_db)),
        air_rel_db: round_scale(f64::from(tb.air_rel_db), TENTH_ROUND_SCALE),
        stereo_width: round_ratio(stereo_width),
        lr_balance_db,
        issues,
    })
}

fn apply_artifact_findings(
    art: &DigitalArtifactReadings,
    defects: &mut Vec<String>,
    advisories: &mut Vec<String>,
) {
    if art.true_peak_dbtp > MAX_TRUE_PEAK_DBTP {
        defects.push(format!(
            "true_peak: {:.2} dBTP inter-sample peak clips in the DAC",
            art.true_peak_dbtp
        ));
    } else if art.true_peak_dbtp > TRUE_PEAK_ADVISORY_DBTP {
        advisories.push(format!(
            "artifact: true peak {:.2} dBTP leaves under 1 dB of codec headroom",
            art.true_peak_dbtp
        ));
    }
    if art.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE {
        let ts: Vec<String> = art
            .isolated_click_times_s
            .iter()
            .take(MAX_CLICK_TIMES_LISTED)
            .map(|t| format!("{t:.2}s"))
            .collect();
        defects.push(format!(
            "isolated_clicks: {:.2} one-sample steps/minute at {}",
            art.isolated_clicks_per_minute,
            ts.join(", ")
        ));
    }
    if art.zipper_sharpness > MAX_ZIPPER_SHARPNESS {
        defects.push(format!(
            "zipper: block-rate stepping (sharpness {:.3} at {}-sample lag)",
            art.zipper_sharpness, art.zipper_block
        ));
    }
    if art.top_octave_excess_db > MAX_TOP_OCTAVE_EXCESS_DB {
        advisories.push(format!(
            "artifact: top octave {:+.1} dB above the 3-12 kHz slope: aliasing or unfiltered noise reaching Nyquist",
            art.top_octave_excess_db
        ));
    }
    if !art.hf_spurs_hz.is_empty() {
        let sp: Vec<String> = art
            .hf_spurs_hz
            .iter()
            .take(MAX_SPURS_LISTED)
            .map(|f| format!("{f:.0} Hz"))
            .collect();
        advisories.push(format!(
            "artifact: narrowband HF spurs at {}",
            sp.join(", ")
        ));
    }
}

/// Evaluates all hard hygiene defects and optional mastering advisories on a decoded buffer.
#[must_use]
pub fn analyze_decoded_buffer(
    path_label: &str,
    buffer: &DecodedAudioBuffer,
    options: FileAnalysisOptions,
) -> FileQualityReport {
    let (channels, frames, duration) = (
        buffer.channel_count(),
        buffer.frame_count(),
        buffer.duration_seconds(),
    );
    let sr = f64::from(buffer.sample_rate);
    let mono = buffer.to_mono();

    let (mut total_samples, mut clip_count, mut nan_inf_count, mut peak) =
        (0_usize, 0_usize, 0_usize, 0.0_f64);
    for ch in &buffer.channels {
        total_samples += ch.len();
        for &s in ch {
            if s.is_finite() {
                let mag = f64::from(s).abs();
                peak = peak.max(mag);
                if mag >= CLIP_MAGNITUDE {
                    clip_count += 1;
                }
            } else {
                nan_inf_count += 1;
            }
        }
    }
    let rms = rms_f64(&mono);
    let (peak_dbfs, rms_dbfs) = (report_dbfs(peak), report_dbfs(rms));
    let crest_raw = if peak > 0.0 && rms > 0.0 {
        (to_dbfs(peak) - to_dbfs(rms)).max(0.0)
    } else {
        0.0
    };
    let dc_raw = if mono.is_empty() {
        0.0
    } else {
        mono.iter()
            .filter(|s| s.is_finite())
            .map(|&s| f64::from(s))
            .sum::<f64>()
            / (mono.len() as f64)
    };
    let clip_ratio_raw = if total_samples > 0 {
        (clip_count as f64) / (total_samples as f64)
    } else {
        0.0
    };
    let discontinuity_count = mono
        .windows(2)
        .filter(|w| {
            w[0].is_finite()
                && w[1].is_finite()
                && (f64::from(w[1]) - f64::from(w[0])).abs() > DISCONTINUITY_DELTA
        })
        .count();
    let disc_per_sec_raw = if duration > 0.0 {
        (discontinuity_count as f64) / duration
    } else {
        0.0
    };
    let phase_raw = if buffer.channels.len() >= 2 {
        phase_correlation_stereo(&buffer.channels[0], &buffer.channels[1])
    } else {
        1.0
    };
    let silent_block_ratio = if mono.is_empty() || buffer.sample_rate == 0 {
        1.0
    } else {
        let powers = block_powers(&mono, ((sr * SILENCE_BLOCK_SECONDS) as usize).max(1));
        let silent = powers
            .iter()
            .filter(|&&p| to_dbfs(p.sqrt()) < SILENCE_RMS_DBFS)
            .count();
        round_ratio(if powers.is_empty() {
            1.0
        } else {
            (silent as f64) / (powers.len() as f64)
        })
    };
    let approx_lufs = round_db(power_to_lufs(gated_programme_power(&mono, sr)));
    let (spectral_centroid_hz, band_dbfs) = compute_centroid_and_bands(&mono, buffer.sample_rate);

    let (mut defects, mut advisories) = (Vec::new(), Vec::new());
    if duration <= 0.0 || frames == 0 {
        defects.push("empty: file contains no audio frames".into());
    }
    if nan_inf_count > 0 {
        defects.push(format!("nan_inf: {nan_inf_count} non-finite audio samples"));
    }
    if rms_dbfs < SILENCE_RMS_DBFS {
        defects.push(format!(
            "silent: RMS {rms_dbfs} dBFS below {SILENCE_RMS_DBFS:.1} dBFS"
        ));
    }
    if clip_ratio_raw > MAX_CLIP_RATIO {
        defects.push(format!(
            "clipping: {:.4}% of samples at full scale",
            clip_ratio_raw * 100.0
        ));
    }
    if dc_raw.abs() > MAX_DC_OFFSET {
        defects.push(format!("dc_offset: mean {dc_raw:.4}"));
    }
    if disc_per_sec_raw > MAX_DISCONTINUITIES_PER_SECOND {
        defects.push(format!(
            "clicks: {disc_per_sec_raw:.2} discontinuities/second"
        ));
    }
    if phase_raw < MIN_PHASE_CORRELATION {
        defects.push(format!(
            "phase: correlation {phase_raw:.2} risks mono cancellation"
        ));
    }
    if crest_raw > 0.0 && crest_raw < MIN_CREST_FACTOR_DB {
        defects.push(format!("squashed: crest factor only {crest_raw:.2} dB"));
    }
    if silent_block_ratio > MAX_SILENT_RATIO {
        defects.push(format!(
            "mostly_silent: {:.0}% of blocks below the noise floor",
            silent_block_ratio * 100.0
        ));
    }

    let (left, right) = buffer.to_stereo();
    let (true_peak_dbtp, digital_artifacts) =
        if frames == 0 || buffer.sample_rate == 0 || peak <= 0.0 {
            (NO_SIGNAL_DBFS, None)
        } else if duration < MIN_ANALYSIS_SECONDS {
            let tp = round_db(f64::from(measure_true_peak_dbtp(&left, &right)));
            if tp > f64::from(MAX_TRUE_PEAK_DBTP) {
                defects.push(format!(
                    "true_peak: {tp:.2} dBTP inter-sample peak clips in the DAC"
                ));
            } else if tp > f64::from(TRUE_PEAK_ADVISORY_DBTP) {
                advisories.push(format!(
                    "artifact: true peak {tp:.2} dBTP leaves under 1 dB of codec headroom"
                ));
            }
            advisories.push(format!(
                "artifact: checks skipped: need at least {MIN_ANALYSIS_SECONDS:.0} s of audio"
            ));
            (tp, None)
        } else {
            let art = measure_digital_artifacts(&left, &right, buffer.sample_rate as f32);
            apply_artifact_findings(&art, &mut defects, &mut advisories);
            (round_db(f64::from(art.true_peak_dbtp)), Some(art))
        };

    let (device_translation, tonal_balance) = if options.device_check && frames > 0 {
        let mut dt =
            evaluate_device_translation(&left, &right, buffer.sample_rate as f32, options.target);
        if channels == 1 {
            dt.side_rms_dbfs = NO_SIGNAL_DBFS;
            dt.side_to_mid_ratio_db = NO_SIGNAL_DBFS;
            dt.stereo_width = 0.0;
            dt.mono_compatibility_loss_db = 0.0;
            dt.phase_correlation = 1.0;
        }
        for dev in dt
            .devices
            .iter()
            .filter(|d| d.verdict != DeviceVerdict::Optimal)
        {
            advisories.push(format!(
                "device: {} {} (crest {:.1} dB, harshness {:.2})",
                dev.device,
                dev.verdict.lower_str(),
                dev.crest_factor_db,
                dev.harshness_index
            ));
        }
        let tb = compute_file_tonal_balance(buffer, &mono, options.target);
        if let Some(ref tb_r) = tb {
            advisories.extend(tb_r.issues.iter().map(|i| format!("tonal: {i}")));
        }
        (Some(dt), tb)
    } else {
        (None, None)
    };

    let ok = defects.is_empty();
    FileQualityReport {
        path: path_label.into(),
        sample_rate: buffer.sample_rate,
        channels,
        frames,
        duration_seconds: round_scale(duration, SECONDS_ROUND_SCALE),
        peak: round_scale(peak, MICRO_ROUND_SCALE),
        peak_dbfs,
        true_peak_dbtp,
        rms: round_scale(rms, MICRO_ROUND_SCALE),
        rms_dbfs,
        approx_lufs,
        crest_factor_db: round_db(crest_raw),
        dc_offset: round_scale(dc_raw, DC_ROUND_SCALE),
        clip_count,
        clip_ratio: round_scale(clip_ratio_raw, MICRO_ROUND_SCALE),
        discontinuity_count,
        discontinuities_per_second: round_ratio(disc_per_sec_raw),
        silent_block_ratio,
        phase_correlation: round_ratio(phase_raw),
        spectral_centroid_hz,
        band_dbfs,
        target: options.target,
        defects,
        advisories,
        ok,
        device_translation,
        tonal_balance,
        digital_artifacts,
    }
}

/// Decodes `path` and evaluates all hard quality defects and requested mastering advisories.
///
/// # Errors
///
/// Returns an error string if the input audio file cannot be opened or decoded.
pub fn analyze_audio_file(
    path: &Path,
    options: FileAnalysisOptions,
) -> Result<FileQualityReport, String> {
    let decoded = decode_audio_file(path)?;
    Ok(analyze_decoded_buffer(
        &path.display().to_string(),
        &decoded,
        options,
    ))
}

/// Formats a [`FileQualityReport`] into a human-readable summary mirroring `scripts/analyze_audio.py`.
#[must_use]
pub fn format_file_quality_report(r: &FileQualityReport) -> String {
    let mut parts: Vec<String> = vec![format!(
        "VERDICT: {}\nFILE: {} ({} ch @ {} Hz, {:.3} s, {} frames)\n\
         LEVELS: Peak {:.2} dBFS | True Peak {:.2} dBTP | RMS {:.2} dBFS | Loudness {:.2} LUFS | Crest {:.2} dB | Phase {:.3} | DC {:.5}\n",
        if r.ok { "OK" } else { "DEFECTS FOUND" },
        r.path,
        r.channels,
        r.sample_rate,
        r.duration_seconds,
        r.frames,
        r.peak_dbfs,
        r.true_peak_dbtp,
        r.rms_dbfs,
        r.approx_lufs,
        r.crest_factor_db,
        r.phase_correlation,
        r.dc_offset,
    )];
    if !r.defects.is_empty() {
        parts.push(format!("DEFECTS ({}):\n", r.defects.len()));
        parts.extend(r.defects.iter().map(|d| format!("  - {d}\n")));
    }
    if r.advisories.is_empty() {
        parts.push("ADVISORIES: none\n".into());
    } else {
        parts.push(format!("ADVISORIES ({}):\n", r.advisories.len()));
        parts.extend(r.advisories.iter().map(|a| format!("  - {a}\n")));
    }
    if let Some(ref dt) = r.device_translation {
        parts.push(format!(
            "\n=== MULTI-DEVICE TRANSLATION (advisory, target {}) ===\n\
             \x20 Translation Score         : {}/{MAX_TRANSLATION_SCORE} (informational, not pass/fail)\n\
             \x20 Missing Fundamental Ratio : {:.3} [{}]\n\
             \x20 Laptop Harshness Index    : {:.2}\n\
             \x20 Mono Compatibility Loss   : {:.2} dB (phase {:.3})\n\
             \x20 Mid / Side Decomposition  : Mid {:.1} dBFS | Side {:.1} dBFS | Width {:.2} (S/M: {:.1} dB)\n\n\
             \x20 Device Breakdown (crest on the loudest {TRANSLATION_WINDOW_SECONDS:.0} s):\n",
            dt.target_profile.upper_str(), dt.translation_score, dt.missing_fundamental_ratio,
            dt.missing_fundamental_status, dt.laptop_harshness_index, dt.mono_compatibility_loss_db,
            dt.phase_correlation, dt.mid_rms_dbfs, dt.side_rms_dbfs, dt.stereo_width, dt.side_to_mid_ratio_db,
        ));
        parts.extend(dt.devices.iter().map(|d| {
            format!(
                "    * {:<46}: {:>6.1} LUFS | Loss: {:>4.1} dB | Crest: {:>4.1} dB -> [{}]\n",
                d.display_name, d.approx_lufs, d.level_loss_db, d.crest_factor_db, d.verdict,
            )
        }));
        parts.push("\n  Recommendations:\n".into());
        parts.extend(
            dt.recommendations
                .iter()
                .map(|rec| format!("    - {rec}\n")),
        );
    }
    if let Some(ref tb) = r.tonal_balance {
        let bands: Vec<String> = tb
            .band_levels_rel_db
            .iter()
            .map(|(hz, db)| format!("{hz}:{db:+.1}"))
            .collect();
        parts.push(format!(
            "\n=== TONAL BALANCE (advisory; octave bands vs 1 kHz on the loudest section; pink noise = 0) ===\n\
             \x20 Bands       : {}\n\
             \x20 HF slope {:+.1} dB/oct | low-mid excess {:+.1} dB | air {:+.1} dB | width {:.2} | R-L {:+.2} dB\n",
            bands.join(" "), tb.hf_slope_db_per_oct, tb.low_mid_excess_db, tb.air_rel_db, tb.stereo_width, tb.lr_balance_db,
        ));
        if tb.issues.is_empty() {
            parts.push(format!("    - balanced for target {}\n", tb.target));
        } else {
            parts.extend(tb.issues.iter().map(|iss| format!("    - {iss}\n")));
        }
    }
    parts.concat()
}

/// Filters `path` through `device`'s speaker response and writes a 16-bit PCM WAV to `out_path`.
///
/// # Errors
///
/// Returns an error string if the input cannot be decoded or the output WAV cannot be written.
pub fn export_simulated_device_wav(
    path: &Path,
    device: PlaybackDevice,
    out_path: &Path,
) -> Result<(), String> {
    let decoded = decode_audio_file(path)?;
    let (left, right) = decoded.to_stereo();
    let (sim_l, sim_r) = simulate_device_audio(&left, &right, decoded.sample_rate as f32, device);
    let out_ch: u16 = if decoded.channel_count() == 1 && device != PlaybackDevice::Mono {
        1
    } else {
        2
    };
    let file = File::create(out_path)
        .map_err(|e| format!("failed to create '{}': {e}", out_path.display()))?;
    let mut writer = WavWriter::new(
        file,
        decoded.sample_rate,
        out_ch,
        DitherType::None,
        BitDepth::Pcm16,
    )
    .map_err(|e| format!("WAV init failed '{}': {e:?}", out_path.display()))?;
    if out_ch == 1 {
        writer
            .write_samples(&sim_l)
            .map_err(|e| format!("WAV write failed: {e:?}"))?;
    } else {
        let mut inter = Vec::with_capacity(sim_l.len().min(sim_r.len()) * STEREO_CH);
        for (&l, &r) in sim_l.iter().zip(&sim_r) {
            inter.extend_from_slice(&[l, r]);
        }
        writer
            .write_samples(&inter)
            .map_err(|e| format!("WAV write failed: {e:?}"))?;
    }
    writer
        .finalize()
        .map_err(|e| format!("WAV finalize failed: {e:?}"))
}
