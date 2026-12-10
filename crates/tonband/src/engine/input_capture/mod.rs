//! Live audio input capture, take recording, and CAS sample storage (`SPEC.md` §14.3, `ML.16`).
//!
//! Provides hardware input routing for `Audio(in: 1)` tracks, lock-free ring buffer
//! capture with zero allocations on the audio callback thread, level metering,
//! canonical RIFF/WAV encoding with SHA-256 CAS paths, multi-take recording lifecycle,
//! round-trip latency compensation, sample-accurate intra-block punch/loop splitting,
//! incremental bounded peak stripes, and background streaming WAV recording.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
#[cfg(target_has_atomic = "64")]
use core::sync::atomic::AtomicU64 as DroppedFramesAtomic;
#[cfg(not(target_has_atomic = "64"))]
use core::sync::atomic::AtomicUsize as DroppedFramesAtomic;
use core::sync::atomic::{AtomicUsize, Ordering};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{fast_math::FastMathExt, telemetry::linear_to_dbfs};

#[cfg(not(feature = "logging"))]
const EMPTY_INPUT_ERR: &str = "";

#[cfg(feature = "std")]
pub mod disk_sink;
pub mod stripes;
pub mod timing;

#[cfg(feature = "std")]
pub use disk_sink::{
    RecordedTakeFile, RecordingPreviewSnapshot, StreamingDiskRecorder, StreamingDiskRecorderConfig,
};
pub use stripes::{
    MAX_LIVE_PREVIEW_STRIPES, PeakStripeBin, RECORDING_STRIPE_FRAMES, RecordingPeakStripes,
};
pub use timing::{
    RecorderTimingState, RecordingCycleSegment, RecordingTimingConfig, beats_to_samples_u64,
    clamp_record_discard_seed, recording_segments_for_cycle, resolve_block_start_sample,
    segment_discard_split,
};

/// Default sample rate for input capture and encoding (44.1 kHz).
pub const DEFAULT_INPUT_SAMPLE_RATE: u32 = 44100;

/// Default capacity for the lock-free input ring buffer (60 seconds of stereo at 48 kHz).
pub const DEFAULT_CAPTURE_BUFFER_CAPACITY: usize = 48000 * 2 * 60;

/// Root relative path for content-addressed audio sample blobs.
pub const SAMPLES_CAS_PREFIX: &str = ".tona/samples/sha256";

/// Directory for recorded take aliases.
pub const RECORDINGS_ALIAS_DIR: &str = "audio/rec";

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Hardware audio input channel assignment for an `Audio(in:)` track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioInputChannel {
    /// Mono input channel (1-indexed, e.g. Channel 1 = left, Channel 2 = right).
    Mono(u16),
    /// Stereo pair input channels (1-indexed, e.g. 1 & 2).
    Stereo(u16, u16),
}

impl Default for AudioInputChannel {
    fn default() -> Self {
        Self::Mono(1)
    }
}

impl AudioInputChannel {
    /// Maximum supported 1-based physical input channel index.
    pub const MAX_CHANNEL: u16 = 64;

    /// Strictly parses a 1-based mono (`"1"`, `"Mono 2"`, `"in3"`) or stereo (`"1/2"`, `"3/4"`,
    /// `"Stereo 3/4"`, `"[3, 4]"`, `"1+2"`) channel route, rejecting invalid or 0-based inputs.
    ///
    /// # Errors
    /// Returns a static diagnostic reason when `s` is empty, 0-based, duplicated, or malformed.
    pub fn try_parse(s: &str) -> Result<Self, &'static str> {
        fn parse_ch(tok: &str) -> Result<u16, &'static str> {
            let t = tok.trim();
            if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
                return Err("malformed audio input channel number");
            }
            let ch = match t.parse::<u16>() {
                Ok(parsed) => parsed,
                Err(_overflow) => return Err("audio input channel exceeds maximum"),
            };
            if ch == 0 {
                Err("audio input channel is 1-based; 0 is invalid")
            } else if ch > AudioInputChannel::MAX_CHANNEL {
                Err("audio input channel exceeds 64-channel limit")
            } else {
                Ok(ch)
            }
        }

        let clean = s.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return Err("audio input channel spec is empty");
        }
        match clean.as_str() {
            "left" => return Ok(Self::Mono(1)),
            "right" => return Ok(Self::Mono(2)),
            "stereo" => return Ok(Self::Stereo(1, 2)),
            _ => {}
        }
        if let Some(inner) = clean.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let mut parts = inner.split(',');
            let a = parse_ch(parts.next().ok_or("missing first stereo channel")?)?;
            let b = parse_ch(parts.next().ok_or("missing second stereo channel")?)?;
            if parts.next().is_some() {
                return Err("stereo channel pair expects exactly two channels");
            }
            if a == b {
                return Err("stereo channel pair requires distinct channels");
            }
            return Ok(Self::Stereo(a, b));
        }
        let explicit_mono = clean.starts_with("mono ");
        let explicit_stereo = clean.starts_with("stereo ");
        let body = if let Some(r) = clean.strip_prefix("stereo ") {
            r.trim()
        } else if let Some(r) = clean.strip_prefix("mono ") {
            r.trim()
        } else if let Some(r) = clean.strip_prefix("input ") {
            r.trim()
        } else if let Some(r) = clean.strip_prefix("in ") {
            r.trim()
        } else if let Some(r) = clean
            .strip_prefix("in")
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        {
            r
        } else {
            clean.as_str()
        };
        if let Some((lhs, rhs)) = body
            .split_once('/')
            .or_else(|| body.split_once('+'))
            .or_else(|| body.split_once('-'))
        {
            if explicit_mono {
                return Err("mono route cannot contain a channel pair");
            }
            let a = parse_ch(lhs)?;
            let b = parse_ch(rhs)?;
            if a == b {
                return Err("stereo channel pair requires distinct channels");
            }
            return Ok(Self::Stereo(a, b));
        }
        if explicit_stereo {
            return Err("stereo route requires a pair such as 1/2 or 3/4");
        }
        Ok(Self::Mono(parse_ch(body)?))
    }

    /// Parses an input channel configuration from string or numeric description.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match Self::try_parse(s) {
            Ok(channel) => channel,
            Err(err) => {
                #[cfg(feature = "logging")]
                log::warn!("Invalid AudioInputChannel '{s}' ({err}); defaulting to Mono(1)");
                #[cfg(not(feature = "logging"))]
                debug_assert_ne!(err, EMPTY_INPUT_ERR);
                Self::Mono(1)
            }
        }
    }

    /// Canonical display string (`"Mono 1"`, `"Mono 2"`, `"Stereo 1/2"`, `"Stereo 3/4"`).
    #[must_use]
    pub fn display_label(self) -> String {
        match self {
            Self::Mono(ch) => format!("Mono {ch}"),
            Self::Stereo(a, b) => format!("Stereo {a}/{b}"),
        }
    }

    /// Number of audio channels (1 for Mono, 2 for Stereo).
    #[must_use]
    pub const fn channel_count(&self) -> u16 {
        match self {
            Self::Mono(_) => 1,
            Self::Stereo(_, _) => 2,
        }
    }

    /// Extracts samples for a single frame from `frame_slice` (length `hw_channels`) into `dst`,
    /// silencing out-of-range channels safely without panicking or substituting channel 1.
    #[must_use]
    pub fn extract_frame(self, frame_slice: &[f32]) -> ([f32; 2], usize) {
        match self {
            Self::Mono(ch) => {
                let sample = ch
                    .checked_sub(1)
                    .and_then(|idx| frame_slice.get(usize::from(idx)).copied())
                    .unwrap_or(0.0);
                ([sample, 0.0], 1)
            }
            Self::Stereo(first, second) => {
                let left = first
                    .checked_sub(1)
                    .and_then(|idx| frame_slice.get(usize::from(idx)).copied())
                    .unwrap_or(0.0);
                let right = second
                    .checked_sub(1)
                    .and_then(|idx| frame_slice.get(usize::from(idx)).copied())
                    .unwrap_or(0.0);
                ([left, right], 2)
            }
        }
    }
}

/// Input monitoring mode for an armed audio track (`SPEC.md` §14.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InputMonitorMode {
    /// Never monitor incoming audio through the track DSP chain.
    Off,
    /// Monitor incoming audio when track is armed and transport is stopped or recording.
    #[default]
    Auto,
    /// Always monitor incoming audio through track DSP chain regardless of transport.
    In,
}

impl InputMonitorMode {
    /// Parses a monitor mode tag into canonical `InputMonitorMode`.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        let clean = s.trim_start_matches('#').to_ascii_lowercase();
        match clean.as_str() {
            "off" | "none" => Self::Off,
            "in" | "always" => Self::In,
            _ => Self::Auto,
        }
    }

    /// Canonical string tag representation.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "#off",
            Self::Auto => "#auto",
            Self::In => "#in",
        }
    }
}

/// Real-time peak and RMS level meter for an input channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputLevelMeter {
    /// Peak amplitude in dBFS `[-96.0, 0.0]`.
    pub peak_dbfs: f32,
    /// RMS energy in dBFS `[-96.0, 0.0]`.
    pub rms_dbfs: f32,
}

impl Default for InputLevelMeter {
    fn default() -> Self {
        Self {
            peak_dbfs: -96.0,
            rms_dbfs: -96.0,
        }
    }
}

impl InputLevelMeter {
    /// Computes peak and RMS level from a slice of PCM samples.
    #[must_use]
    pub fn from_pcm(samples: &[f32]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }

        let mut peak_linear: f32 = 0.0;
        let mut sum_sq: f32 = 0.0;

        for &s in samples {
            let abs_s = s.abs();
            if abs_s > peak_linear {
                peak_linear = abs_s;
            }
            sum_sq += s * s;
        }

        let rms_linear = (sum_sq / samples.len() as f32).fast_sqrt();

        Self {
            peak_dbfs: linear_to_dbfs(peak_linear),
            rms_dbfs: linear_to_dbfs(rms_linear),
        }
    }
}

/// Lock-free, bounded ring buffer for hardware audio input capture.
///
/// Ensures zero heap allocations during real-time sample insertion.
/// Tracks dropped frames atomically if the buffer is exhausted.
pub struct InputCaptureBuffer {
    buffer: Vec<f32>,
    capacity: usize,
    write_pos: AtomicUsize,
    read_pos: AtomicUsize,
    count: AtomicUsize,
    dropped_frames: DroppedFramesAtomic,
}

impl core::fmt::Debug for InputCaptureBuffer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InputCaptureBuffer")
            .field("capacity", &self.capacity)
            .field("write_pos", &self.write_pos.load(Ordering::Relaxed))
            .field("read_pos", &self.read_pos.load(Ordering::Relaxed))
            .field("count", &self.count.load(Ordering::Relaxed))
            .field(
                "dropped_frames",
                &self.dropped_frames.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl InputCaptureBuffer {
    /// Creates a new capture buffer with the specified capacity in samples.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1024);
        Self {
            buffer: vec![0.0; cap],
            capacity: cap,
            write_pos: AtomicUsize::new(0),
            read_pos: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            dropped_frames: DroppedFramesAtomic::new(0),
        }
    }

    /// Pushes interleaved PCM samples into the capture buffer.
    ///
    /// If the buffer is full, excess samples are dropped and the atomic
    /// `dropped_frames` counter is incremented.
    pub fn push_interleaved(&mut self, samples: &[f32]) -> usize {
        let current_count = self.count.load(Ordering::Acquire);
        let available_space = self.capacity.saturating_sub(current_count);
        let to_write = samples.len().min(available_space);
        let dropped = samples.len() - to_write;

        if dropped > 0 {
            #[cfg(target_has_atomic = "64")]
            let dropped_delta = dropped as u64;
            #[cfg(not(target_has_atomic = "64"))]
            let dropped_delta = dropped;
            self.dropped_frames
                .fetch_add(dropped_delta, Ordering::Relaxed);
        }

        let mut w_pos = self.write_pos.load(Ordering::Relaxed);
        for &sample in &samples[..to_write] {
            self.buffer[w_pos] = sample;
            w_pos += 1;
            if w_pos >= self.capacity {
                w_pos = 0;
            }
        }

        self.write_pos.store(w_pos, Ordering::Release);
        self.count.fetch_add(to_write, Ordering::Release);
        to_write
    }

    /// Drains all currently captured PCM samples into a newly allocated vector.
    pub fn drain_to_vec(&mut self) -> Vec<f32> {
        let total = self.count.swap(0, Ordering::AcqRel);
        let mut out = Vec::with_capacity(total);
        let mut r_pos = self.read_pos.load(Ordering::Relaxed);
        for _ in 0..total {
            out.push(self.buffer[r_pos]);
            r_pos += 1;
            if r_pos >= self.capacity {
                r_pos = 0;
            }
        }
        self.read_pos.store(r_pos, Ordering::Release);
        out
    }

    /// Clears all buffered samples and resets the dropped frames counter.
    pub fn clear(&mut self) {
        self.count.store(0, Ordering::Release);
        self.read_pos.store(0, Ordering::Release);
        self.write_pos.store(0, Ordering::Release);
        self.dropped_frames.store(0, Ordering::Release);
    }

    /// Number of samples currently held in the buffer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    /// Whether the buffer is currently empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total number of dropped frames due to overflow since last clear.
    #[must_use]
    pub fn dropped_frames_count(&self) -> u64 {
        let count = self.dropped_frames.load(Ordering::Acquire);
        #[cfg(target_has_atomic = "64")]
        {
            count
        }
        #[cfg(not(target_has_atomic = "64"))]
        {
            count as u64
        }
    }
}

/// Canonical WAV encoder generating 16-bit, 24-bit, or 32-bit float PCM audio bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavEncodingFormat {
    /// Standard 16-bit signed integer PCM.
    Pcm16,
    /// High-resolution 24-bit signed integer PCM.
    Pcm24,
    /// 32-bit IEEE 754 floating-point PCM.
    Float32,
}

/// Encodes raw PCM samples into canonical RIFF/WAV format and computes its SHA-256 digest.
///
/// # Arguments
/// - `pcm`: Interleaved floating point audio samples `[-1.0, 1.0]`.
/// - `channels`: Channel count (1 for mono, 2 for stereo).
/// - `sample_rate`: Sample rate in Hz (e.g. 44100, 48000).
/// - `format`: Desired WAV encoding format (Pcm16, Pcm24, or Float32).
fn init_wav_buffer(
    sample_count: usize,
    channels: u16,
    sample_rate: u32,
    format: WavEncodingFormat,
) -> Vec<u8> {
    let bits_per_sample: u16 = match format {
        WavEncodingFormat::Pcm16 => 16,
        WavEncodingFormat::Pcm24 => 24,
        WavEncodingFormat::Float32 => 32,
    };
    let audio_format_code: u16 = match format {
        WavEncodingFormat::Pcm16 | WavEncodingFormat::Pcm24 => WAV_FORMAT_PCM,
        WavEncodingFormat::Float32 => WAV_FORMAT_IEEE_FLOAT,
    };

    let bytes_per_sample = u32::from(bits_per_sample / 8);
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let data_len = (sample_count as u32).saturating_mul(bytes_per_sample);
    let file_len = 36u32.saturating_add(data_len);

    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&file_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&audio_format_code.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav
}

#[inline]
fn push_wav_sample_pcm16(wav: &mut Vec<u8>, sample: f32) {
    const PCM16_MAX: f32 = 32767.0;
    const PCM16_MIN: f32 = -32768.0;
    let int_val = (sample * PCM16_MAX)
        .clamp(PCM16_MIN, PCM16_MAX)
        .fast_round() as i16;
    wav.extend_from_slice(&int_val.to_le_bytes());
}

#[inline]
fn push_wav_sample_pcm24(wav: &mut Vec<u8>, sample: f32) {
    const PCM24_MAX: f32 = 8_388_607.0;
    const PCM24_MIN: f32 = -8_388_608.0;
    let bytes = ((sample * PCM24_MAX)
        .clamp(PCM24_MIN, PCM24_MAX)
        .fast_round() as i32)
        .to_le_bytes();
    wav.extend_from_slice(&bytes[..3]);
}

/// Encodes planar stereo `f32` PCM directly into a RIFF/WAVE byte buffer without an intermediate
/// interleaved allocation or SHA-256 digest computation.
#[must_use]
pub fn encode_stereo_wav_bytes_raw(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    format: WavEncodingFormat,
) -> Vec<u8> {
    let frames = left.len().min(right.len());
    let mut wav = init_wav_buffer(frames.saturating_mul(2), 2, sample_rate, format);
    match format {
        WavEncodingFormat::Pcm16 => {
            for (&l, &r) in left[..frames].iter().zip(&right[..frames]) {
                push_wav_sample_pcm16(&mut wav, l);
                push_wav_sample_pcm16(&mut wav, r);
            }
        }
        WavEncodingFormat::Pcm24 => {
            for (&l, &r) in left[..frames].iter().zip(&right[..frames]) {
                push_wav_sample_pcm24(&mut wav, l);
                push_wav_sample_pcm24(&mut wav, r);
            }
        }
        WavEncodingFormat::Float32 => {
            for (&l, &r) in left[..frames].iter().zip(&right[..frames]) {
                wav.extend_from_slice(&l.to_le_bytes());
                wav.extend_from_slice(&r.to_le_bytes());
            }
        }
    }
    wav
}

/// # Returns
/// A tuple containing:
/// 1. `Vec<u8>`: Valid WAV file byte buffer.
/// 2. `String`: 64-character lowercase SHA-256 hexadecimal digest.
#[must_use]
pub fn encode_wav_bytes(
    pcm: &[f32],
    channels: u16,
    sample_rate: u32,
    format: WavEncodingFormat,
) -> (Vec<u8>, String) {
    let mut wav = init_wav_buffer(pcm.len(), channels, sample_rate, format);
    match format {
        WavEncodingFormat::Pcm16 => {
            for &sample in pcm {
                push_wav_sample_pcm16(&mut wav, sample);
            }
        }
        WavEncodingFormat::Pcm24 => {
            for &sample in pcm {
                push_wav_sample_pcm24(&mut wav, sample);
            }
        }
        WavEncodingFormat::Float32 => {
            for &sample in pcm {
                wav.extend_from_slice(&sample.to_le_bytes());
            }
        }
    }

    let mut hasher = Sha256::new();
    hasher.update(&wav);
    let hash_result = hasher.finalize();
    let mut sha256_hex = String::with_capacity(64);
    for byte in hash_result {
        sha256_hex.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        sha256_hex.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }

    (wav, sha256_hex)
}

/// Minimum byte length for a RIFF/WAVE container preamble (`RIFF` + size + `WAVE`).
const WAV_RIFF_PREAMBLE_BYTES: usize = 12;

/// Byte length of an individual RIFF chunk header (`FourCC` + `u32` size).
const WAV_CHUNK_HEADER_BYTES: usize = 8;

/// Minimum payload size of a RIFF `fmt ` chunk.
const WAV_FMT_MIN_BODY_BYTES: usize = 16;

/// RIFF WAVE format tag for uncompressed integer PCM.
const WAV_FORMAT_PCM: u16 = 1;

/// RIFF WAVE format tag for IEEE 754 floating-point PCM.
const WAV_FORMAT_IEEE_FLOAT: u16 = 3;

/// Stack batch size used when feeding unaligned WAV sample bytes into SIMD converters.
const WAV_DECODE_BATCH_SAMPLES: usize = 64;

/// Decodes raw WAV bytes back into normalized float PCM samples.
///
/// Supports 16-bit, 24-bit, and 32-bit signed integer PCM (`audio_format == 1`) as well as
/// 32-bit IEEE 754 floating-point PCM (`audio_format == 3`), skipping auxiliary RIFF chunks
/// such as `fact`, `LIST`, or `smpl`.
///
/// # Errors
/// Returns an error string if header validation fails or format is unsupported.
pub fn decode_wav_pcm(wav_bytes: &[u8]) -> Result<(Vec<f32>, u32, u16), String> {
    if wav_bytes.len() < WAV_RIFF_PREAMBLE_BYTES {
        return Err("WAV buffer too small (< 12 bytes)".to_string());
    }
    if &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err("Invalid RIFF/WAVE header".to_string());
    }

    let mut pos = WAV_RIFF_PREAMBLE_BYTES;
    let mut fmt_fields: Option<(u16, u16, u32, u16)> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos.saturating_add(WAV_CHUNK_HEADER_BYTES) <= wav_bytes.len() {
        let chunk_id = &wav_bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            wav_bytes[pos + 4],
            wav_bytes[pos + 5],
            wav_bytes[pos + 6],
            wav_bytes[pos + 7],
        ]) as usize;
        let body_start = pos + WAV_CHUNK_HEADER_BYTES;
        let available = wav_bytes.len().saturating_sub(body_start);

        if chunk_id == b"fmt " {
            if chunk_size < WAV_FMT_MIN_BODY_BYTES || available < WAV_FMT_MIN_BODY_BYTES {
                return Err("WAV fmt chunk too small".to_string());
            }
            let fmt = &wav_bytes[body_start..body_start + WAV_FMT_MIN_BODY_BYTES];
            let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
            fmt_fields = Some((audio_format, channels, sample_rate, bits_per_sample));
        } else if chunk_id == b"data" {
            let actual_len = chunk_size.min(available);
            data_slice = Some(&wav_bytes[body_start..body_start + actual_len]);
        }

        let padded_size = chunk_size.saturating_add(chunk_size & 1);
        let Some(next_pos) = body_start.checked_add(padded_size) else {
            break;
        };
        pos = next_pos;
    }

    let Some((audio_format, channels, sample_rate, bits_per_sample)) = fmt_fields else {
        return Err("Missing WAV fmt chunk".to_string());
    };
    let Some(raw_data) = data_slice else {
        return Err("Missing WAV data chunk".to_string());
    };

    let samples = match (audio_format, bits_per_sample) {
        (WAV_FORMAT_PCM, 16) => {
            let (chunks, _) = raw_data.as_chunks::<2>();
            let mut out = vec![0.0_f32; chunks.len()];
            let mut int_batch = [0_i16; WAV_DECODE_BATCH_SAMPLES];
            for (in_blk, out_blk) in chunks
                .chunks(WAV_DECODE_BATCH_SAMPLES)
                .zip(out.chunks_mut(WAV_DECODE_BATCH_SAMPLES))
            {
                for (dst_i, bytes) in int_batch.iter_mut().zip(in_blk.iter()) {
                    *dst_i = i16::from_le_bytes(*bytes);
                }
                crate::dsp::simd::convert_i16_to_f32(&int_batch[..in_blk.len()], out_blk);
            }
            out
        }
        (WAV_FORMAT_PCM, 24) => {
            let sample_count = raw_data.len() / 3;
            let mut out = vec![0.0_f32; sample_count];
            crate::dsp::simd::convert_i24_packed_to_f32(raw_data, &mut out);
            out
        }
        (WAV_FORMAT_PCM, 32) => {
            let (chunks, _) = raw_data.as_chunks::<4>();
            let mut out = vec![0.0_f32; chunks.len()];
            let mut int_batch = [0_i32; WAV_DECODE_BATCH_SAMPLES];
            for (in_blk, out_blk) in chunks
                .chunks(WAV_DECODE_BATCH_SAMPLES)
                .zip(out.chunks_mut(WAV_DECODE_BATCH_SAMPLES))
            {
                for (dst_i, bytes) in int_batch.iter_mut().zip(in_blk.iter()) {
                    *dst_i = i32::from_le_bytes(*bytes);
                }
                crate::dsp::simd::convert_i32_to_f32(&int_batch[..in_blk.len()], out_blk);
            }
            out
        }
        (WAV_FORMAT_IEEE_FLOAT, 32) => {
            let (chunks, _) = raw_data.as_chunks::<4>();
            let mut out = Vec::with_capacity(chunks.len());
            for chunk in chunks {
                out.push(f32::from_le_bytes(*chunk));
            }
            out
        }
        _ => {
            return Err(format!(
                "Unsupported WAV format: format={audio_format}, bits={bits_per_sample}"
            ));
        }
    };

    Ok((samples, sample_rate, channels))
}

/// Metadata and audio content for a recorded audio take (`SPEC.md` §14.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedTake {
    /// Track identifier (e.g. `"vox"`, `"guitar"`).
    pub track_id: String,
    /// 1-based sequential take number on this track.
    pub take_number: u32,
    /// Start timeline position in quarter-note beats where recording punched in.
    pub punch_in_beat: f64,
    /// Duration of the recorded take in quarter-note beats.
    pub duration_beats: f64,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Number of audio channels (1 for Mono, 2 for Stereo).
    pub channels: u16,
    /// Cryptographic SHA-256 digest hex string.
    pub sha256_hex: String,
    /// Relative path inside CAS (`.tona/samples/sha256/<xx>/<hash>.wav`).
    pub cas_relative_path: String,
    /// Human-friendly alias path (`audio/rec/<track>_take<N>.wav`).
    pub alias_path: String,
    /// Peak amplitude in dBFS.
    pub peak_dbfs: f32,
    /// RMS energy in dBFS.
    pub rms_dbfs: f32,
    /// Encoded WAV file byte buffer.
    #[serde(skip)]
    pub wav_bytes: Vec<u8>,
}

impl RecordedTake {
    /// Formats the song timeline clip row for insertion into `song { }`.
    ///
    /// Example output: `vox  5  "audio/rec/vox_take1.wav"  bpm: 120.0`
    #[must_use]
    pub fn format_song_clip_row(&self, bpm: f64, meter_bpb: f64) -> String {
        let punch_in_bar = ((self.punch_in_beat / meter_bpb) + 1.5) as usize;
        format!(
            "{}  {}  \"{}\"  bpm: {:.1}",
            self.track_id, punch_in_bar, self.alias_path, bpm
        )
    }
}

/// Configuration settings for an armed track's input capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackCaptureConfig {
    /// Track identifier.
    pub track_id: String,
    /// Input channel assignment.
    pub input_channel: AudioInputChannel,
    /// Monitoring mode.
    pub monitor_mode: InputMonitorMode,
    /// Whether the track is armed for recording.
    pub is_armed: bool,
    /// Sequential take counter for this track.
    pub take_counter: u32,
}

/// Coordinates hardware audio input capture, track arming, and take recording.
pub struct InputCaptureManager {
    tracks: HashMap<String, TrackCaptureConfig>,
    capture_buffers: HashMap<String, InputCaptureBuffer>,
    is_recording: bool,
    start_beat: f64,
    sample_rate: u32,
}

impl core::fmt::Debug for InputCaptureManager {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InputCaptureManager")
            .field("tracks", &self.tracks)
            .field("capture_buffers", &self.capture_buffers)
            .field("is_recording", &self.is_recording)
            .field("start_beat", &self.start_beat)
            .field("sample_rate", &self.sample_rate)
            .finish()
    }
}

impl InputCaptureManager {
    /// Constructs a new input capture manager.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            tracks: HashMap::new(),
            capture_buffers: HashMap::new(),
            is_recording: false,
            start_beat: 0.0,
            sample_rate: if sample_rate > 0 {
                sample_rate
            } else {
                DEFAULT_INPUT_SAMPLE_RATE
            },
        }
    }

    /// Arms a track for recording with the specified channel assignment and monitoring mode.
    pub fn arm_track(
        &mut self,
        track_id: &str,
        channel: AudioInputChannel,
        monitor: InputMonitorMode,
    ) {
        let entry = self
            .tracks
            .entry(track_id.to_string())
            .or_insert_with(|| TrackCaptureConfig {
                track_id: track_id.to_string(),
                input_channel: channel,
                monitor_mode: monitor,
                is_armed: true,
                take_counter: 0,
            });
        entry.input_channel = channel;
        entry.monitor_mode = monitor;
        entry.is_armed = true;

        self.capture_buffers
            .entry(track_id.to_string())
            .or_insert_with(|| InputCaptureBuffer::new(DEFAULT_CAPTURE_BUFFER_CAPACITY));
    }

    /// Disarms a track from recording.
    pub fn disarm_track(&mut self, track_id: &str) {
        if let Some(cfg) = self.tracks.get_mut(track_id) {
            cfg.is_armed = false;
        }
    }

    /// Whether a track is currently armed for recording.
    #[must_use]
    pub fn is_track_armed(&self, track_id: &str) -> bool {
        self.tracks.get(track_id).is_some_and(|c| c.is_armed)
    }

    /// Whether at least one track is currently armed for recording.
    #[must_use]
    pub fn has_any_armed_track(&self) -> bool {
        self.tracks.values().any(|cfg| cfg.is_armed)
    }

    /// Snapshot of currently armed track routing configurations (used across stream reconfigure).
    #[must_use]
    pub fn armed_track_configs(&self) -> Vec<TrackCaptureConfig> {
        self.tracks
            .values()
            .filter(|cfg| cfg.is_armed)
            .cloned()
            .collect()
    }

    /// Begins recording across all currently armed tracks at the specified timeline beat.
    pub fn start_recording(&mut self, punch_in_beat: f64) {
        self.is_recording = true;
        self.start_beat = punch_in_beat;

        for (track_id, cfg) in &self.tracks {
            if cfg.is_armed
                && let Some(buf) = self.capture_buffers.get_mut(track_id)
            {
                buf.clear();
            }
        }
    }

    /// Feeds incoming real-time PCM samples for an armed track into its capture buffer.
    pub fn feed_input_pcm(&mut self, track_id: &str, pcm: &[f32]) {
        if !self.is_recording {
            return;
        }
        if let Some(cfg) = self.tracks.get(track_id)
            && cfg.is_armed
            && let Some(buf) = self.capture_buffers.get_mut(track_id)
        {
            buf.push_interleaved(pcm);
        }
    }

    /// Returns the configured [`AudioInputChannel`] route for `track_id`, if registered.
    #[must_use]
    pub fn track_input_channel(&self, track_id: &str) -> Option<AudioInputChannel> {
        self.tracks.get(track_id).map(|cfg| cfg.input_channel)
    }

    /// Demultiplexes an interleaved `hw_channels` hardware capture buffer across every armed
    /// track according to its configured [`AudioInputChannel`] (`Mono(1..=N)` or `Stereo(a, b)`),
    /// with zero bounds panics and zero silent channel-1 substitution on out-of-range channels.
    pub fn feed_hardware_interleaved_pcm(&mut self, interleaved_hw: &[f32], hw_channels: usize) {
        if !self.is_recording || hw_channels == 0 || interleaved_hw.len() < hw_channels {
            return;
        }
        for (track_id, cfg) in &self.tracks {
            if !cfg.is_armed {
                continue;
            }
            let Some(buf) = self.capture_buffers.get_mut(track_id) else {
                continue;
            };
            for frame in interleaved_hw.chunks_exact(hw_channels) {
                let (samples, count) = cfg.input_channel.extract_frame(frame);
                buf.push_interleaved(&samples[..count]);
            }
        }
    }

    /// Stops recording and finalizes recorded takes for all armed tracks.
    ///
    /// Encodes each track's captured buffer to WAV, computes SHA-256 CAS paths,
    /// increments take counters, and returns all finalized [`RecordedTake`] records.
    pub fn stop_recording(&mut self, end_beat: f64, _bpm: f64) -> Vec<RecordedTake> {
        if !self.is_recording {
            return Vec::new();
        }

        self.is_recording = false;
        let duration_beats = (end_beat - self.start_beat).max(0.25);
        let mut takes = Vec::new();

        for (track_id, cfg) in &mut self.tracks {
            if !cfg.is_armed {
                continue;
            }

            let pcm = if let Some(buf) = self.capture_buffers.get_mut(track_id) {
                buf.drain_to_vec()
            } else {
                Vec::new()
            };

            cfg.take_counter += 1;
            let take_num = cfg.take_counter;
            let channels = cfg.input_channel.channel_count();

            let (wav_bytes, sha256_hex) =
                encode_wav_bytes(&pcm, channels, self.sample_rate, WavEncodingFormat::Pcm16);

            let prefix = &sha256_hex[..2];
            let cas_relative_path = format!("{SAMPLES_CAS_PREFIX}/{prefix}/{sha256_hex}.wav");
            let alias_path = format!("{RECORDINGS_ALIAS_DIR}/{track_id}_take{take_num}.wav");

            let level = InputLevelMeter::from_pcm(&pcm);

            takes.push(RecordedTake {
                track_id: track_id.clone(),
                take_number: take_num,
                punch_in_beat: self.start_beat,
                duration_beats,
                sample_rate: self.sample_rate,
                channels,
                sha256_hex,
                cas_relative_path,
                alias_path,
                peak_dbfs: level.peak_dbfs,
                rms_dbfs: level.rms_dbfs,
                wav_bytes,
            });
        }

        takes
    }

    /// Whether recording is currently active.
    #[must_use]
    pub const fn is_recording(&self) -> bool {
        self.is_recording
    }
}

/// Real-time single-source audio input recorder and level meter (`SPEC.md` §14.3).
pub struct AudioInputRecorder {
    capture_buffer: InputCaptureBuffer,
    sample_rate: u32,
    channels: u16,
    is_recording: bool,
    meter: InputLevelMeter,
}

impl core::fmt::Debug for AudioInputRecorder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AudioInputRecorder")
            .field("capture_buffer", &self.capture_buffer)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("is_recording", &self.is_recording)
            .field("meter", &self.meter)
            .finish()
    }
}

impl AudioInputRecorder {
    /// Creates a new audio input recorder with preallocated ring buffer capacity.
    #[must_use]
    pub fn new(sample_rate: u32, channels: u16, capacity: usize) -> Self {
        let sr = if sample_rate > 0 {
            sample_rate
        } else {
            DEFAULT_INPUT_SAMPLE_RATE
        };
        let ch = channels.max(1);
        let cap = if capacity > 0 {
            capacity
        } else {
            DEFAULT_CAPTURE_BUFFER_CAPACITY
        };
        Self {
            capture_buffer: InputCaptureBuffer::new(cap),
            sample_rate: sr,
            channels: ch,
            is_recording: false,
            meter: InputLevelMeter::default(),
        }
    }

    /// Begins recording incoming audio blocks.
    pub const fn start_recording(&mut self) {
        self.is_recording = true;
    }

    /// Whether recording is actively capturing blocks.
    #[must_use]
    pub const fn is_recording(&self) -> bool {
        self.is_recording
    }

    /// Records an interleaved PCM block and computes peak and RMS levels.
    pub fn record_block(&mut self, pcm: &[f32]) -> usize {
        if !self.is_recording {
            return 0;
        }
        self.meter = InputLevelMeter::from_pcm(pcm);
        self.capture_buffer.push_interleaved(pcm)
    }

    /// Peak level in dBFS from the most recent PCM block.
    #[must_use]
    pub const fn peak_dbfs(&self) -> f32 {
        self.meter.peak_dbfs
    }

    /// RMS energy in dBFS from the most recent PCM block.
    #[must_use]
    pub const fn rms_dbfs(&self) -> f32 {
        self.meter.rms_dbfs
    }

    /// Current peak and RMS meter values.
    #[must_use]
    pub const fn level_meter(&self) -> InputLevelMeter {
        self.meter
    }

    /// Stops recording and drains the captured PCM samples into a newly allocated vector.
    pub fn stop_recording(&mut self) -> Vec<f32> {
        self.is_recording = false;
        self.capture_buffer.drain_to_vec()
    }

    /// Stops recording and encodes the captured audio to canonical WAV bytes and SHA-256 digest.
    pub fn encode_wav(&mut self, format: WavEncodingFormat) -> (Vec<u8>, String) {
        let pcm = self.stop_recording();
        encode_wav_bytes(&pcm, self.channels, self.sample_rate, format)
    }

    /// Number of dropped samples due to ring buffer exhaustion.
    #[must_use]
    pub fn dropped_frames_count(&self) -> u64 {
        self.capture_buffer.dropped_frames_count()
    }

    /// Resets the buffer, dropped frames, and recording state.
    pub fn clear(&mut self) {
        self.is_recording = false;
        self.capture_buffer.clear();
        self.meter = InputLevelMeter::default();
    }
}

/// Formats a bounced clip timeline row for insertion into `song { }`.
///
/// Example output: `    lead 1 "audio/bounce/lead.wav" dur: 4.bars`
#[must_use]
pub fn format_bounce_clip_row(
    track_id: &str,
    start_bar: usize,
    wav_path: &str,
    dur_bars: f64,
) -> String {
    let unit = if (dur_bars - 1.0).abs() < 1e-4 {
        "bar"
    } else {
        "bars"
    };
    format!("    {track_id} {start_bar} \"{wav_path}\" dur: {dur_bars:.0}.{unit}")
}

/// Formats a bounced clip row from beat positions.
#[must_use]
pub fn format_bounced_song_row(
    track_id: &str,
    start_beat: f64,
    duration_beats: f64,
    wav_path: &str,
    meter_bpb: f64,
) -> String {
    let bpb = if meter_bpb <= 0.0 { 4.0 } else { meter_bpb };
    let start_bar = ((start_beat / bpb) + 1.5) as usize;
    let dur_bars = (duration_beats / bpb).max(0.25);
    format_bounce_clip_row(track_id, start_bar, wav_path, dur_bars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_input_capture_buffer_dropped_frames_atomic_and_clear() {
        let mut buf = InputCaptureBuffer::new(1024);
        assert_eq!(buf.dropped_frames_count(), 0);
        let written = buf.push_interleaved(&[0.25_f32; 1030]);
        assert_eq!(written, 1024);
        assert_eq!(buf.dropped_frames_count(), 6);
        let drained = buf.drain_to_vec();
        assert_eq!(drained.len(), 1024);
        assert!(drained.iter().all(|&s| (s - 0.25).abs() < f32::EPSILON));
        buf.clear();
        assert_eq!(buf.dropped_frames_count(), 0);
    }

    #[test]
    fn test_encode_wav_bytes_sha256_hex_and_roundtrip() {
        let pcm = [0.25_f32, -0.25_f32, 0.5_f32, -0.5_f32];
        let (wav, sha256_hex) = encode_wav_bytes(&pcm, 2, 48_000, WavEncodingFormat::Float32);
        assert_eq!(sha256_hex.len(), 64);
        assert!(
            sha256_hex
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        let (decoded, sr, ch) = decode_wav_pcm(&wav).expect("valid float32 wav");
        assert_eq!(sr, 48_000);
        assert_eq!(ch, 2);
        assert_eq!(decoded, pcm);
    }
}
