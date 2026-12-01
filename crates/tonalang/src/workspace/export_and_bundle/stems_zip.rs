//! Lossless FLAC encoding, normalization (`-1.0 dBTP` peak / `-14.0 LUFS` streaming),
//! 16-bit TPDF dither (`fast_rands`), and single-download Stems `.zip` packaging (`zip::ZipWriter`, `M39.9`).

#[cfg(not(feature = "std"))]
extern crate std;

#[cfg(feature = "pack-archive")]
use alloc::collections::BTreeSet;
#[cfg(any(feature = "flacenc", feature = "pack-archive"))]
use alloc::format;
use alloc::{collections::BTreeMap, string::String, vec::Vec};
#[cfg(feature = "pack-archive")]
use std::io::{Read as _, Write as _};

use audio_engine::{
    dsp::loudness_meter::LoudnessMeter,
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
    modules::loudness_finalizer::{LoudnessFinalizer, programme_gain_db},
};
use fast_rands::{Rand as _, StdRand};
use serde::{Deserialize, Serialize};
#[cfg(feature = "pack-archive")]
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::StereoAudioPair;

/// Supported studio audio export sample rates in Hz (`M39.9`).
pub const SUPPORTED_EXPORT_SAMPLE_RATES: [u32; 3] = [44_100, 48_000, 96_000];

/// Four-byte magic stream marker at the start of every valid FLAC file (`M39.9`).
pub const FLAC_STREAM_MAGIC: [u8; 4] = *b"fLaC";

/// Four-byte local file header signature at the start of a standard ZIP archive (`M39.9`).
pub const ZIP_LOCAL_HEADER_MAGIC: [u8; 4] = *b"PK\x03\x04";

const NORMALIZE_PEAK_TARGET_DBTP: f32 = -1.0;
const NORMALIZE_STREAMING_TARGET_LUFS: f32 = -14.0;
const NORMALIZE_SILENCE_FLOOR_DB: f32 = -96.0;
const NORMALIZE_MIN_GAIN_DB: f32 = -48.0;
const NORMALIZE_MAX_GAIN_DB: f32 = 48.0;
const TPDF_DITHER_DEFAULT_SEED: u64 = 0x5649_4245_3339_3901;
const TPDF_16BIT_LSB: f32 = 1.0 / 32_768.0;
#[cfg(feature = "flacenc")]
const MIN_FLAC_EXPORT_SR_HZ: u32 = audio_engine::io::MIN_FLAC_SAMPLE_RATE_HZ;
#[cfg(feature = "flacenc")]
const MAX_FLAC_EXPORT_SR_HZ: u32 = audio_engine::io::MAX_FLAC_SAMPLE_RATE_HZ;

/// Target audio container format for offline master and stem exports (`M39.9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioExportFormat {
    #[default]
    Wav,
    Flac,
}

impl AudioExportFormat {
    /// Parses a wire slug (`"wav"`, `"flac"`, `"flac16"`, `"flac24"`) into an [`AudioExportFormat`].
    #[must_use]
    pub fn from_slug(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("flac" | "flac16" | "flac24") => Self::Flac,
            _ => Self::Wav,
        }
    }

    /// Canonical lowercase file extension without leading dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
        }
    }

    /// Canonical MIME type for browser downloads.
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Wav => "audio/wav",
            Self::Flac => "audio/flac",
        }
    }
}

/// Loudness or peak normalization strategy applied prior to export encoding (`M39.9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioNormalizationMode {
    #[default]
    Off,
    PeakMinus1Dbtp,
    LufsMinus14Streaming,
}

impl AudioNormalizationMode {
    /// Parses a wire slug (`"off"`, `"peak_minus_1"`, `"lufs_minus_14"`).
    #[must_use]
    pub fn from_slug(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("peak_minus_1" | "peak" | "-1dbtp" | "peak_minus_1_dbtp" | "peak_1dbtp") => {
                Self::PeakMinus1Dbtp
            }
            Some(
                "lufs_minus_14" | "lufs" | "streaming" | "-14lufs" | "lufs_minus_14_streaming",
            ) => Self::LufsMinus14Streaming,
            _ => Self::Off,
        }
    }

    /// Canonical wire slug string.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::PeakMinus1Dbtp => "peak_minus_1",
            Self::LufsMinus14Streaming => "lufs_minus_14",
        }
    }
}

/// Dither mode applied before 16-bit integer PCM quantization (`M39.9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioDitherMode {
    #[default]
    Off,
    Tpdf16Bit,
}

impl AudioDitherMode {
    /// Parses a wire slug (`"off"`, `"tpdf"`, `"tpdf_16bit"`).
    #[must_use]
    pub fn from_slug(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("tpdf" | "tpdf_16bit" | "tpdf16" | "on" | "true") => Self::Tpdf16Bit,
            _ => Self::Off,
        }
    }

    /// Canonical wire slug string.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Tpdf16Bit => "tpdf",
        }
    }
}

/// Mastering and encoding options for offline audio exports (`M39.9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioExportMasteringOptions {
    pub format: AudioExportFormat,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub dither: AudioDitherMode,
    pub normalize: AudioNormalizationMode,
}

impl Default for AudioExportMasteringOptions {
    fn default() -> Self {
        Self {
            format: AudioExportFormat::Wav,
            sample_rate: SUPPORTED_EXPORT_SAMPLE_RATES[0],
            bit_depth: 16,
            dither: AudioDitherMode::Off,
            normalize: AudioNormalizationMode::Off,
        }
    }
}

/// Applies true-peak (`-1.0 dBTP`) or ITU-R BS.1770-4 streaming (`-14.0 LUFS`) normalization
/// in place to a stereo buffer pair (`M39.9`). Returns the static gain applied in dB.
pub fn apply_audio_export_normalization(
    left: &mut [f32],
    right: &mut [f32],
    sample_rate: u32,
    mode: AudioNormalizationMode,
) -> f32 {
    let frames = left.len().min(right.len());
    if frames == 0 || mode == AudioNormalizationMode::Off {
        return 0.0;
    }
    match mode {
        AudioNormalizationMode::Off => 0.0,
        AudioNormalizationMode::PeakMinus1Dbtp => {
            let measured = crate::analysis::digital_artifacts::measure_true_peak_dbtp(
                &left[..frames],
                &right[..frames],
            );
            if !measured.is_finite() || measured <= NORMALIZE_SILENCE_FLOOR_DB {
                return 0.0;
            }
            let gain_db = (NORMALIZE_PEAK_TARGET_DBTP - measured)
                .clamp(NORMALIZE_MIN_GAIN_DB, NORMALIZE_MAX_GAIN_DB);
            let gain = libm::powf(10.0, gain_db * 0.05);
            for s in left[..frames].iter_mut().chain(right[..frames].iter_mut()) {
                *s = (*s * gain).clamp(-1.0, 1.0);
            }
            gain_db
        }
        AudioNormalizationMode::LufsMinus14Streaming => {
            let sr = sample_rate.max(8_000) as f32;
            let mut meter = LoudnessMeter::new(sr, 2);
            let mut energy_sum = 0.0_f64;
            for (&l, &r) in left[..frames].iter().zip(&right[..frames]) {
                meter.push_frame(&[l, r]);
                energy_sum += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
            }
            let measured = meter
                .integrated_lufs_f32()
                .filter(|v| v.is_finite())
                .unwrap_or_else(|| {
                    let mean_pwr = energy_sum / (frames as f64);
                    if mean_pwr <= 1e-12 {
                        NORMALIZE_SILENCE_FLOOR_DB
                    } else {
                        (-0.691 + 10.0 * libm::log10(mean_pwr)) as f32
                    }
                });
            if !measured.is_finite() || measured <= NORMALIZE_SILENCE_FLOOR_DB {
                return 0.0;
            }
            let gain_db = programme_gain_db(measured, NORMALIZE_STREAMING_TARGET_LUFS)
                .clamp(NORMALIZE_MIN_GAIN_DB, NORMALIZE_MAX_GAIN_DB);
            let mut interleaved: Vec<f32> = left[..frames]
                .iter()
                .zip(&right[..frames])
                .flat_map(|(&l, &r)| [l, r])
                .collect();
            let mut finalizer = LoudnessFinalizer::new(sr, 2, gain_db);
            let mut finalized = Vec::with_capacity(frames * 2);
            finalized.extend_from_slice(finalizer.process(&mut interleaved));
            finalized.extend_from_slice(finalizer.finish());
            for (i, pair) in finalized.as_chunks::<2>().0.iter().take(frames).enumerate() {
                left[i] = pair[0].clamp(-1.0, 1.0);
                right[i] = pair[1].clamp(-1.0, 1.0);
            }
            gain_db
        }
    }
}

/// Applies Triangular Probability Density Function (TPDF) dither scaled to 16-bit PCM LSB
/// using `fast_rands::StdRand` (`M39.9`).
pub fn apply_tpdf_dither_16bit(left: &mut [f32], right: &mut [f32], seed: u64) {
    let mut rng = StdRand::with_seed(seed | 1);
    let mut next_tpdf = || -> f32 {
        let u1 = (rng.next() >> 40) as f32 / ((1_u64 << 24) as f32);
        let u2 = (rng.next() >> 40) as f32 / ((1_u64 << 24) as f32);
        (u1 - u2) * TPDF_16BIT_LSB
    };
    for sample in left.iter_mut().chain(right.iter_mut()) {
        if sample.is_finite() {
            *sample = (*sample + next_tpdf()).clamp(-1.0, 1.0);
        }
    }
}

#[cfg(feature = "flacenc")]
fn float_to_pcm_int(sample: f32, max_val: f64, min_magnitude: f64) -> i32 {
    if !sample.is_finite() {
        return 0;
    }
    let s = f64::from(sample).clamp(-1.0, 1.0);
    let scaled = if s < 0.0 {
        s * min_magnitude
    } else {
        s * max_val
    };
    (scaled + 0.5).floor() as i32
}

/// Encodes stereo (or mono when `right` is empty) `f32` PCM (`-1.0..=1.0`) into a lossless
/// `fLaC` stream using `flacenc` (`M39.9`).
///
/// # Errors
///
/// Returns an error string when `sample_rate`, `bits_per_sample`, or `flacenc` fails.
pub fn encode_stereo_pcm_to_flac(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    bits_per_sample: u16,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "flacenc")]
    {
        if !(MIN_FLAC_EXPORT_SR_HZ..=MAX_FLAC_EXPORT_SR_HZ).contains(&sample_rate) {
            return Err(format!("Unsupported FLAC sample rate: {sample_rate} Hz"));
        }
        if left.is_empty() {
            return Err(String::from("Cannot encode empty PCM buffer to FLAC"));
        }
        let bps: u32 = match bits_per_sample {
            8 => 8,
            24 | 32 => 24,
            _ => 16,
        };
        let channels = if right.is_empty() { 1usize } else { 2usize };
        let min_mag = (1_i64 << (bps - 1)) as f64;
        let max_val = min_mag - 1.0;
        let mut samples = Vec::with_capacity(left.len() * channels);
        for (i, &l) in left.iter().enumerate() {
            samples.push(float_to_pcm_int(l, max_val, min_mag));
            if channels == 2 {
                let r = right.get(i).copied().unwrap_or(0.0);
                samples.push(float_to_pcm_int(r, max_val, min_mag));
            }
        }
        audio_engine::io::encode_fixed_flac_bytes(
            &samples,
            channels,
            bps as usize,
            sample_rate,
            None,
        )
        .map_err(|e| format!("FLAC encoding failed: {e}"))
    }
    #[cfg(not(feature = "flacenc"))]
    {
        _ = (left, right, sample_rate, bits_per_sample);
        Err(String::from(
            "FLAC encoding requires the `flacenc` Cargo feature",
        ))
    }
}

/// Applies normalization + optional 16-bit TPDF dither and encodes stereo PCM to WAV or lossless FLAC (`M39.9`).
///
/// # Errors
/// Returns an error string if the input is empty or FLAC/WAV encoding fails.
pub fn encode_mastered_stereo_audio(
    left: &[f32],
    right: &[f32],
    options: AudioExportMasteringOptions,
) -> Result<(Vec<u8>, StereoAudioPair), String> {
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err(String::from("Cannot export empty stereo audio buffer"));
    }
    let (mut proc_l, mut proc_r) = (left[..frames].to_vec(), right[..frames].to_vec());
    let applied_db = apply_audio_export_normalization(
        &mut proc_l,
        &mut proc_r,
        options.sample_rate,
        options.normalize,
    );
    tracing::debug!(applied_db, "applied export normalization");
    if options.dither == AudioDitherMode::Tpdf16Bit && options.bit_depth == 16 {
        apply_tpdf_dither_16bit(&mut proc_l, &mut proc_r, TPDF_DITHER_DEFAULT_SEED);
    }
    let encoded = match options.format {
        AudioExportFormat::Flac => {
            encode_stereo_pcm_to_flac(&proc_l, &proc_r, options.sample_rate, options.bit_depth)?
        }
        AudioExportFormat::Wav => {
            let fmt = match options.bit_depth {
                24 => WavEncodingFormat::Pcm24,
                32 => WavEncodingFormat::Float32,
                _ => WavEncodingFormat::Pcm16,
            };
            let interleaved: Vec<f32> = proc_l
                .iter()
                .zip(proc_r.iter())
                .flat_map(|(&l, &r)| [l, r])
                .collect();
            encode_wav_bytes(&interleaved, 2, options.sample_rate, fmt).0
        }
    };
    Ok((encoded, (proc_l, proc_r)))
}

#[cfg(feature = "pack-archive")]
fn sanitize_zip_entry_name(raw_name: &str) -> String {
    let mut parts = Vec::new();
    for seg in raw_name.replace('\\', "/").split('/') {
        let clean: String = seg
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .collect();
        if !clean.is_empty() && clean != "." && clean != ".." {
            parts.push(clean);
        }
    }
    if parts.is_empty() {
        String::from("stem.wav")
    } else {
        parts.join("/")
    }
}

/// Packages rendered stem files (`(filename, bytes)`) into a single standard ZIP archive
/// using the off-the-shelf `zip::ZipWriter` crate (`M39.9`).
///
/// # Errors
/// Returns an error string if `entries` is empty or ZIP writing fails.
pub fn build_stems_zip_archive(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    #[cfg(feature = "pack-archive")]
    {
        if entries.is_empty() {
            return Err(String::from(
                "Cannot build stems ZIP archive with 0 entries",
            ));
        }
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut used = BTreeSet::new();
        for &(raw_name, data) in entries {
            let base = sanitize_zip_entry_name(raw_name);
            let mut name = base.clone();
            let mut suffix = 2usize;
            while used.contains(&name) {
                name = base.rsplit_once('.').map_or_else(
                    || format!("{base}_{suffix}"),
                    |(s, e)| format!("{s}_{suffix}.{e}"),
                );
                suffix += 1;
            }
            used.insert(name.clone());
            let is_flac = std::path::Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
            let method = if is_flac {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            writer
                .start_file(
                    &name,
                    SimpleFileOptions::default().compression_method(method),
                )
                .map_err(|e| format!("ZIP start '{name}': {e}"))?;
            writer
                .write_all(data)
                .map_err(|e| format!("ZIP write '{name}': {e}"))?;
        }
        Ok(writer
            .finish()
            .map_err(|e| format!("ZIP finish: {e}"))?
            .into_inner())
    }
    #[cfg(not(feature = "pack-archive"))]
    {
        _ = entries;
        Err(String::from(
            "ZIP stem archiving requires the `pack-archive` Cargo feature",
        ))
    }
}

/// Reads all entries from a ZIP archive via `zip::ZipArchive` (`M39.9`).
///
/// # Errors
/// Returns an error string if the archive or any entry is malformed.
pub fn read_stems_zip_entries(zip_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    #[cfg(feature = "pack-archive")]
    {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
            .map_err(|e| format!("Invalid ZIP: {e}"))?;
        let mut entries = BTreeMap::new();
        for idx in 0..archive.len() {
            let mut file = archive
                .by_index(idx)
                .map_err(|e| format!("ZIP entry {idx}: {e}"))?;
            let name = file
                .name()
                .map_err(|e| format!("ZIP name {idx}: {e}"))?
                .into_owned();
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| format!("ZIP read '{name}': {e}"))?;
            entries.insert(name, buf);
        }
        Ok(entries)
    }
    #[cfg(not(feature = "pack-archive"))]
    {
        _ = zip_bytes;
        Err(String::from(
            "ZIP stem archive reading requires the `pack-archive` Cargo feature",
        ))
    }
}
