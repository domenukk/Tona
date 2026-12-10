//! Ergonomic Rust embedding API for compiling, rendering, and live-reloading `Tona` (`.tona`).
//!
//! Supports `std`, `no_std` + `alloc`, `wasm32`, and strictly permissive builds without requiring
//! `native-codecs` or `server`.

use alloc::{format, string::String, vec::Vec};
use core::fmt;

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
#[cfg(feature = "flacenc")]
use audio_engine::io::{MAX_FLAC_SAMPLE_RATE_HZ, encode_fixed_flac_bytes};

use crate::{
    compile,
    ffi_offline_render::prepare_offline_runtime_window,
    runtime::{AudioRuntime, offline_render::MAX_IN_MEMORY_OFFLINE_FRAMES},
    types::{
        CompiledGraph, Diagnostic,
        constants::{DEFAULT_BPM, PARAM_DURATION, PARAM_DURATION_BEATS, SEVERITY_ERROR},
    },
};

/// Minimum valid embedding sample rate in Hz.
pub const MIN_EMBED_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Maximum valid embedding sample rate in Hz for PCM and WAV rendering.
pub const MAX_EMBED_SAMPLE_RATE_HZ: f32 = 192_000.0;
#[cfg(feature = "flacenc")]
const MAX_FLAC_SR_U32: u32 = MAX_FLAC_SAMPLE_RATE_HZ;
#[cfg(not(feature = "flacenc"))]
const MAX_FLAC_SR_U32: u32 = 96_000;

/// Maximum valid embedding sample rate in Hz for lossless FLAC encoding (`flacenc` ceiling).
pub const MAX_EMBED_FLAC_SAMPLE_RATE_HZ: f32 = MAX_FLAC_SR_U32 as f32;

const MIN_EFFECTIVE_BPM: f64 = 20.0;
const MAX_EFFECTIVE_BPM: f64 = 999.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const DEFAULT_FALLBACK_BEATS: f64 = 16.0;
const STEREO_CHANNELS: u16 = 2;
const STEREO_STRIDE: usize = 2;
const PCM16_BYTES_PER_SAMPLE: usize = 2;
const WAV_HEADER_BYTES: usize = 44;
const WAV_MAX_DATA_BYTES: usize = (u32::MAX - 36) as usize;
#[cfg(feature = "flacenc")]
const FLAC_MIN_CHANNELS: u16 = 1;
#[cfg(feature = "flacenc")]
const FLAC_MAX_CHANNELS: u16 = 8;
#[cfg(feature = "flacenc")]
const FLAC_PCM16_BITS: usize = 16;
#[cfg(feature = "flacenc")]
const PCM16_POS_SCALE: f32 = 32_767.0;
#[cfg(feature = "flacenc")]
const PCM16_NEG_MIN: f32 = -32_768.0;
const HOT_RELOAD_QUANTIZE_BARS: f64 = 1.0;
const INTERLEAVED_CHUNK_FRAMES: usize = 256;

/// Strongly-typed error returned by [`render_script`], [`RenderedAudio`] encoders, and
/// [`AudioRuntime`] script-loading helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// Source compilation failed with one or more error diagnostics.
    Compile {
        /// Complete diagnostic list produced by the compiler (errors and any warnings).
        diagnostics: Vec<Diagnostic>,
    },
    /// Sample rate or duration configuration was non-finite, non-positive, or out of range.
    InvalidConfig {
        /// Human-readable explanation of the invalid parameter.
        message: String,
    },
    /// Serializing rendered PCM samples into WAV or FLAC failed.
    Encode {
        /// Human-readable explanation of the encoding failure.
        message: String,
    },
}

impl ScriptError {
    /// Returns the compiler diagnostics carried by [`Self::Compile`], or `&[]` otherwise.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            Self::Compile { diagnostics } => diagnostics,
            Self::InvalidConfig { .. } | Self::Encode { .. } => &[],
        }
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile { diagnostics } => {
                let only_errors = diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR);
                let mut wrote_any = false;
                for d in diagnostics
                    .iter()
                    .filter(|d| !only_errors || d.severity == SEVERITY_ERROR)
                {
                    if wrote_any {
                        f.write_str("\n")?;
                    }
                    if let Some(code) = d.code {
                        write!(
                            f,
                            "{}:{}: [{}] {}",
                            d.line,
                            d.column,
                            code.as_str(),
                            d.message
                        )?;
                    } else {
                        write!(f, "{}:{}: {}", d.line, d.column, d.message)?;
                    }
                    wrote_any = true;
                }
                if !wrote_any {
                    f.write_str("1:1: compilation produced no runnable audio graph")?;
                }
                Ok(())
            }
            Self::InvalidConfig { message } => write!(f, "invalid configuration: {message}"),
            Self::Encode { message } => write!(f, "audio encode error: {message}"),
        }
    }
}

impl core::error::Error for ScriptError {}

/// Interleaved stereo PCM buffer and composition metadata produced by [`render_script`].
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedAudio {
    /// Interleaved stereo `f32` PCM samples (`[L0, R0, L1, R1, ...]`).
    pub samples: Vec<f32>,
    /// Output sample rate in Hz (e.g. `44_100` or `48_000`).
    pub sample_rate: u32,
    /// Interleaved channel count (`2` for stereo).
    pub channels: u16,
    /// Compiled song tempo in beats per minute.
    pub bpm: f64,
    /// Actual rendered audio duration in seconds.
    pub duration_secs: f64,
    /// Non-error diagnostics (warnings and hints) emitted during compilation.
    pub warnings: Vec<Diagnostic>,
}

impl RenderedAudio {
    /// Returns the number of multi-channel audio frames in [`Self::samples`].
    #[must_use]
    pub const fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / (self.channels as usize)
        }
    }

    /// Returns the maximum absolute linear sample amplitude across [`Self::samples`].
    #[must_use]
    pub fn peak_amplitude(&self) -> f32 {
        let mut peak = 0.0_f32;
        for &sample in &self.samples {
            let abs = sample.abs();
            if abs > peak {
                peak = abs;
            }
        }
        peak
    }

    /// Returns the root-mean-square (RMS) linear amplitude across [`Self::samples`].
    #[must_use]
    pub fn rms_amplitude(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let energy: f64 = self
            .samples
            .iter()
            .filter(|s| s.is_finite())
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        libm::sqrt(energy / (self.samples.len() as f64)) as f32
    }

    /// Encodes [`Self::samples`] into a 16-bit signed little-endian RIFF/WAVE byte buffer in pure
    /// Rust without requiring the `native-codecs` feature.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError::Encode`] on zero channels/sample rate, unaligned samples, or RIFF size overflow.
    pub fn to_wav16_bytes(&self) -> Result<Vec<u8>, ScriptError> {
        if self.channels == 0 || self.sample_rate == 0 {
            return Err(ScriptError::Encode {
                message: String::from("WAV channels and sample_rate must be non-zero"),
            });
        }
        let ch = usize::from(self.channels);
        if !self.samples.len().is_multiple_of(ch) {
            return Err(ScriptError::Encode {
                message: format!(
                    "PCM sample count ({}) is not divisible by channels ({})",
                    self.samples.len(),
                    self.channels
                ),
            });
        }
        let block_align = u32::from(self.channels).saturating_mul(PCM16_BYTES_PER_SAMPLE as u32);
        if self.sample_rate.checked_mul(block_align).is_none() {
            return Err(ScriptError::Encode {
                message: format!(
                    "WAV byte rate overflows u32 ({} Hz x {} ch)",
                    self.sample_rate, self.channels
                ),
            });
        }
        let data_bytes = self
            .samples
            .len()
            .checked_mul(PCM16_BYTES_PER_SAMPLE)
            .filter(|&n| n <= WAV_MAX_DATA_BYTES)
            .ok_or_else(|| ScriptError::Encode {
                message: String::from("WAV PCM16 payload exceeds 32-bit RIFF limit"),
            })?;
        let (wav, _sha256) = encode_wav_bytes(
            &self.samples,
            self.channels,
            self.sample_rate,
            WavEncodingFormat::Pcm16,
        );
        debug_assert_eq!(wav.len(), WAV_HEADER_BYTES + data_bytes);
        Ok(wav)
    }

    /// Encodes [`Self::samples`] into a lossless 16-bit FLAC (`fLaC`) stream using `flacenc`
    /// (`MIT OR Apache-2.0`) without requiring the `native-codecs` feature.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError::Encode`] if `channels` is outside `1..=8`, `sample_rate` is outside
    /// `8_000..=96_000` Hz, the buffer is empty or unaligned, or `flacenc` fails.
    pub fn to_flac16_bytes(&self) -> Result<Vec<u8>, ScriptError> {
        #[cfg(feature = "flacenc")]
        {
            let min_sr = MIN_EMBED_SAMPLE_RATE_HZ as u32;
            let max_sr = MAX_FLAC_SAMPLE_RATE_HZ;
            if !(FLAC_MIN_CHANNELS..=FLAC_MAX_CHANNELS).contains(&self.channels)
                || !(min_sr..=max_sr).contains(&self.sample_rate)
            {
                return Err(ScriptError::Encode {
                    message: format!(
                        "FLAC requires {FLAC_MIN_CHANNELS}..={FLAC_MAX_CHANNELS} ch and {min_sr}..={max_sr} Hz (got {} ch @ {} Hz)",
                        self.channels, self.sample_rate
                    ),
                });
            }
            let ch = usize::from(self.channels);
            if self.samples.is_empty() || !self.samples.len().is_multiple_of(ch) {
                return Err(ScriptError::Encode {
                    message: format!(
                        "FLAC requires at least one aligned {ch}-channel frame (got {} samples)",
                        self.samples.len()
                    ),
                });
            }
            let pcm_i32: Vec<i32> = self
                .samples
                .iter()
                .map(|&s| {
                    if s.is_finite() {
                        libm::roundf((s * PCM16_POS_SCALE).clamp(PCM16_NEG_MIN, PCM16_POS_SCALE))
                            as i32
                    } else {
                        0
                    }
                })
                .collect();
            encode_fixed_flac_bytes(&pcm_i32, ch, FLAC_PCM16_BITS, self.sample_rate, None).map_err(
                |err| ScriptError::Encode {
                    message: format!("{err}"),
                },
            )
        }
        #[cfg(not(feature = "flacenc"))]
        {
            _ = self;
            Err(ScriptError::Encode {
                message: String::from("FLAC encoding requires the `flacenc` Cargo feature"),
            })
        }
    }
}

fn validate_sample_rate(sample_rate: f32) -> Result<u32, ScriptError> {
    if !sample_rate.is_finite()
        || !(MIN_EMBED_SAMPLE_RATE_HZ..=MAX_EMBED_SAMPLE_RATE_HZ).contains(&sample_rate)
    {
        return Err(ScriptError::InvalidConfig {
            message: format!(
                "sample_rate must be finite within {MIN_EMBED_SAMPLE_RATE_HZ}..={MAX_EMBED_SAMPLE_RATE_HZ} Hz, got {sample_rate}"
            ),
        });
    }
    Ok(libm::roundf(sample_rate) as u32)
}

fn validate_duration_secs(duration_secs: f64, sample_rate_u32: u32) -> Result<f32, ScriptError> {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return Err(ScriptError::InvalidConfig {
            message: format!("duration_secs must be finite and > 0.0, got {duration_secs}"),
        });
    }
    let frames = libm::round(duration_secs * f64::from(sample_rate_u32));
    if !(1.0..=(MAX_IN_MEMORY_OFFLINE_FRAMES as f64)).contains(&frames) {
        return Err(ScriptError::InvalidConfig {
            message: format!(
                "duration_secs ({duration_secs}) produces out-of-range frame count ({frames}) at {sample_rate_u32} Hz"
            ),
        });
    }
    Ok(duration_secs as f32)
}

fn compile_checked(source: &str) -> Result<(CompiledGraph, Vec<Diagnostic>), ScriptError> {
    let res = compile(source);
    let has_err = res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR);
    match (has_err, res.graph) {
        (false, Some(graph)) => Ok((graph, res.diagnostics)),
        _ => Err(ScriptError::Compile {
            diagnostics: res.diagnostics,
        }),
    }
}

fn validate_flac_sample_rate(sample_rate: f32) -> Result<u32, ScriptError> {
    if !sample_rate.is_finite()
        || !(MIN_EMBED_SAMPLE_RATE_HZ..=MAX_EMBED_FLAC_SAMPLE_RATE_HZ).contains(&sample_rate)
    {
        return Err(ScriptError::InvalidConfig {
            message: format!(
                "FLAC sample_rate must be finite within {MIN_EMBED_SAMPLE_RATE_HZ}..={MAX_EMBED_FLAC_SAMPLE_RATE_HZ} Hz, got {sample_rate}"
            ),
        });
    }
    let rounded = libm::roundf(sample_rate) as u32;
    if rounded > MAX_FLAC_SR_U32 {
        return Err(ScriptError::InvalidConfig {
            message: format!(
                "FLAC sample_rate must be within {MIN_EMBED_SAMPLE_RATE_HZ}..={MAX_EMBED_FLAC_SAMPLE_RATE_HZ} Hz, got {sample_rate}"
            ),
        });
    }
    Ok(rounded)
}

#[inline]
const fn sanitize_effective_bpm(raw_bpm: f64) -> f64 {
    if raw_bpm.is_finite() && raw_bpm > 0.0 {
        raw_bpm.clamp(MIN_EFFECTIVE_BPM, MAX_EFFECTIVE_BPM)
    } else {
        DEFAULT_BPM
    }
}

#[inline]
const fn sanitize_entry_beat(raw_entry_beat: f64) -> f64 {
    if raw_entry_beat.is_finite() && raw_entry_beat > 0.0 {
        raw_entry_beat
    } else {
        0.0
    }
}

fn natural_song_duration_secs(graph: &CompiledGraph, bpm: f64) -> f64 {
    let entry = sanitize_entry_beat(graph.entry_beat);
    let beats = if graph.loop_length_beats.is_finite() && graph.loop_length_beats > entry {
        graph.loop_length_beats - entry
    } else {
        let max_end = graph
            .events
            .iter()
            .filter_map(|ev| {
                if !ev.time_in_beats.is_finite() {
                    return None;
                }
                let dur = ev
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| ev.params.get(PARAM_DURATION))
                    .and_then(serde_json::Value::as_f64)
                    .filter(|b| b.is_finite() && *b > 0.0)
                    .unwrap_or(0.0);
                let end = ev.time_in_beats + dur;
                end.is_finite().then_some(end)
            })
            .fold(0.0_f64, f64::max);
        if max_end > entry {
            max_end - entry
        } else {
            DEFAULT_FALLBACK_BEATS
        }
    };
    beats * (SECONDS_PER_MINUTE / bpm)
}

/// Compiles `source` and renders stereo `f32` PCM offline at `sample_rate` Hz, computing the
/// natural arrangement duration automatically when `duration_secs` is `None`.
///
/// # Errors
///
/// Returns [`ScriptError::InvalidConfig`] on invalid `sample_rate`/`duration_secs` or
/// [`ScriptError::Compile`] if `source` emits any error diagnostics.
///
/// # Examples
///
/// ```
/// use tonalang::render_script;
///
/// let src = r#"
/// bpm: 120
/// lead = PolySynth(waveform: #saw)
/// #a 1bar {
///     lead [C4 E4 G4 C5]
/// }
/// song {
///     #a
/// }
/// "#;
/// let audio = render_script(src, 48_000.0, Some(0.25))?;
/// assert_eq!(audio.frames(), 12_000);
/// assert!(audio.peak_amplitude() > 1.0e-3);
/// # Ok::<(), tonalang::ScriptError>(())
/// ```
pub fn render_script(
    source: &str,
    sample_rate: f32,
    duration_secs: Option<f64>,
) -> Result<RenderedAudio, ScriptError> {
    let sr_u32 = validate_sample_rate(sample_rate)?;
    let explicit_dur = duration_secs
        .map(|s| validate_duration_secs(s, sr_u32))
        .transpose()?;
    let (mut graph, warnings) = compile_checked(source)?;
    let bpm = sanitize_effective_bpm(graph.bpm);
    let entry_beat = sanitize_entry_beat(graph.entry_beat);
    graph.bpm = bpm;
    graph.entry_beat = entry_beat;
    let render_secs = match explicit_dur {
        Some(secs) => secs,
        None => validate_duration_secs(natural_song_duration_secs(&graph, bpm), sr_u32)?,
    };
    let mut runtime = AudioRuntime::from_graph_embedded(sr_u32 as f32, graph);
    prepare_offline_runtime_window(
        &mut runtime,
        entry_beat,
        f64::from(render_secs) * (bpm / SECONDS_PER_MINUTE),
    );
    let total_frames = crate::runtime::offline_render::checked_offline_frame_count(
        render_secs,
        runtime.sample_rate,
    );
    let bounded_frames = usize::try_from(total_frames.min(MAX_IN_MEMORY_OFFLINE_FRAMES as u64))
        .unwrap_or(MAX_IN_MEMORY_OFFLINE_FRAMES);
    let mut samples = alloc::vec![0.0_f32; bounded_frames * STEREO_STRIDE];
    let prev_rt = runtime.context.state.realtime_safety_checks;
    let prev_bypass = runtime.context.state.auto_bypass_active;
    runtime.context.state.realtime_safety_checks = false;
    runtime.context.state.auto_bypass_active = false;
    runtime.play();
    if runtime.can_use_direct_interleaved() {
        runtime.process_interleaved_direct(&mut samples);
    } else {
        let (left, right) = runtime.render_offline(render_secs);
        let frames = left.len().min(right.len()).min(bounded_frames);
        samples.truncate(frames * STEREO_STRIDE);
        for (i, (&l, &r)) in left[..frames].iter().zip(&right[..frames]).enumerate() {
            samples[i * STEREO_STRIDE] = l;
            samples[i * STEREO_STRIDE + 1] = r;
        }
    }
    runtime.context.state.realtime_safety_checks = prev_rt;
    runtime.context.state.auto_bypass_active = prev_bypass;
    let frames = samples.len() / STEREO_STRIDE;
    Ok(RenderedAudio {
        samples,
        sample_rate: sr_u32,
        channels: STEREO_CHANNELS,
        bpm,
        duration_secs: (frames as f64) / f64::from(sr_u32),
        warnings,
    })
}

/// Compiles `source`, renders stereo audio at `sample_rate` Hz, and returns 16-bit PCM WAV bytes.
///
/// # Errors
///
/// Propagates [`ScriptError`] from [`render_script`] or [`RenderedAudio::to_wav16_bytes`].
pub fn render_script_wav16(
    source: &str,
    sample_rate: f32,
    duration_secs: Option<f64>,
) -> Result<Vec<u8>, ScriptError> {
    render_script(source, sample_rate, duration_secs)?.to_wav16_bytes()
}

/// Default seamless loop overlap-add crossfade duration in seconds (`250 ms`).
pub const DEFAULT_SEAMLESS_LOOP_CROSSFADE_SECS: f32 = 0.25;

/// Default `-1.0 dBTP` soft peak ceiling (`10^(-1/20) ≈ 0.89125`) preventing DAC inter-sample clips.
pub const DEFAULT_SOFT_LIMIT_CEILING_LINEAR: f32 = 0.891_250_9;

/// Minimum allowed seamless loop duration in seconds (`0.25 s`).
pub const MIN_SEAMLESS_LOOP_SECS: f32 = 0.25;

/// Maximum allowed seamless loop duration in seconds (`60.0 s`).
pub const MAX_SEAMLESS_LOOP_SECS: f32 = 60.0;

const MAX_PHRASE_SNAP_MULTIPLIER: u32 = 16;

/// Strongly-typed configuration for offline seamless loop pre-rendering (`.tona` -> stereo loop
/// PCM / RIFF-WAVE PCM16 suitable for zero-CPU `AudioBufferSourceNode` or `rodio` looping).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeamlessLoopConfig {
    /// Desired target loop length in seconds (clamped to `[min_secs, max_secs]`).
    pub target_secs: f32,
    /// Minimum permitted loop length in seconds (`>= MIN_SEAMLESS_LOOP_SECS`).
    pub min_secs: f32,
    /// Maximum permitted loop length in seconds (`<= MAX_SEAMLESS_LOOP_SECS`).
    pub max_secs: f32,
    /// Optional musical phrase grid in beats (e.g. `Some(16.0)` for 4-bar 4/4 phrase snapping).
    pub phrase_beats: Option<f64>,
    /// Equal-power half-cosine tail-to-head overlap-add crossfade duration in seconds (`0.0` = none).
    pub crossfade_secs: f32,
    /// Linear output gain trim applied before peak soft-limiting (`1.0` = unity).
    pub linear_trim: f32,
    /// Soft `tanh` peak ceiling in linear amplitude (`<= 0.0` disables soft limiting).
    pub peak_ceiling_linear: f32,
    /// Optional initial seek/warm-preroll beat offset (e.g. skipping sparse opening intro sections).
    pub start_beat: Option<f64>,
}

impl Default for SeamlessLoopConfig {
    fn default() -> Self {
        Self {
            target_secs: 10.0,
            min_secs: 1.0,
            max_secs: 32.0,
            phrase_beats: None,
            crossfade_secs: DEFAULT_SEAMLESS_LOOP_CROSSFADE_SECS,
            linear_trim: 1.0,
            peak_ceiling_linear: DEFAULT_SOFT_LIMIT_CEILING_LINEAR,
            start_beat: None,
        }
    }
}

/// Resolves the exact stereo frame count for a seamless loop, optionally snapping `target_secs`
/// to the nearest integer multiple of `phrase_beats` within `[min_secs, max_secs]`.
#[must_use]
pub fn resolve_seamless_loop_frames(
    sample_rate_hz: u32,
    graph_bpm: f64,
    config: &SeamlessLoopConfig,
) -> usize {
    let sr = sample_rate_hz.max(1);
    let min_s = f64::from(
        if config.min_secs.is_finite() {
            config.min_secs
        } else {
            MIN_SEAMLESS_LOOP_SECS
        }
        .clamp(MIN_SEAMLESS_LOOP_SECS, MAX_SEAMLESS_LOOP_SECS),
    );
    let max_s = f64::from(
        if config.max_secs.is_finite() {
            config.max_secs
        } else {
            MAX_SEAMLESS_LOOP_SECS
        }
        .clamp(min_s as f32, MAX_SEAMLESS_LOOP_SECS),
    );
    let target_s = f64::from(if config.target_secs.is_finite() {
        config.target_secs
    } else {
        min_s as f32
    })
    .clamp(min_s, max_s);

    let snapped_s = if let Some(phrase_beats) = config.phrase_beats
        && phrase_beats.is_finite()
        && phrase_beats >= 1.0
        && graph_bpm.is_finite()
        && (MIN_EFFECTIVE_BPM..=MAX_EFFECTIVE_BPM).contains(&graph_bpm)
    {
        let phrase_s = phrase_beats * (SECONDS_PER_MINUTE / graph_bpm);
        if phrase_s.is_finite() && phrase_s >= 0.5 {
            let mut best: Option<f64> = None;
            for mult in 1_u32..=MAX_PHRASE_SNAP_MULTIPLIER {
                let candidate = phrase_s * f64::from(mult);
                if candidate < min_s {
                    continue;
                }
                if candidate > max_s {
                    break;
                }
                let replace = match best {
                    None => true,
                    Some(prev) => (candidate - target_s).abs() <= (prev - target_s).abs(),
                };
                if replace {
                    best = Some(candidate);
                }
            }
            best.unwrap_or(target_s)
        } else {
            target_s
        }
    } else {
        target_s
    };

    let min_frames = libm::round(min_s * f64::from(sr)).max(1.0) as usize;
    let max_frames = libm::round(max_s * f64::from(sr)).max(min_frames as f64) as usize;
    let frames = libm::round(snapped_s * f64::from(sr)).max(1.0) as usize;
    frames.clamp(min_frames, max_frames)
}

/// Folds trailing overlap frames onto the loop head with an equal-power half-cosine curve.
///
/// Crossfades `[loop_frames .. loop_frames + xfade_frames]` onto `[0 .. xfade_frames]` of an
/// interleaved stereo `[L, R, ...]` buffer and truncates to `loop_frames * 2` samples.
pub fn apply_equal_power_loop_crossfade(
    interleaved: &mut Vec<f32>,
    loop_frames: usize,
    xfade_frames: usize,
) {
    let target_samples = loop_frames.saturating_mul(STEREO_STRIDE);
    if loop_frames == 0 || xfade_frames == 0 {
        interleaved.truncate(target_samples);
        return;
    }
    let available_extra = interleaved.len().saturating_sub(target_samples) / STEREO_STRIDE;
    let blend_frames = xfade_frames.min(loop_frames / 4).min(available_extra);
    if blend_frames == 0 {
        interleaved.truncate(target_samples);
        return;
    }
    let denom = blend_frames as f32;
    for frame in 0..blend_frames {
        let t = ((frame as f32) / denom).clamp(0.0, 1.0);
        let fade_in = 0.5 * (1.0 - libm::cosf(core::f32::consts::PI * t));
        let head_w = libm::sqrtf(fade_in.max(0.0));
        let tail_w = libm::sqrtf((1.0 - fade_in).max(0.0));
        let head_l = frame * STEREO_STRIDE;
        let head_r = head_l + 1;
        let tail_l = target_samples + head_l;
        let tail_r = tail_l + 1;
        let tail_left = interleaved[tail_l];
        let tail_right = interleaved[tail_r];
        interleaved[head_l] = interleaved[head_l] * head_w + tail_left * tail_w;
        interleaved[head_r] = interleaved[head_r] * head_w + tail_right * tail_w;
    }
    interleaved.truncate(target_samples);
}

#[inline]
fn soft_limit_sample(sample: f32, ceiling: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    if ceiling <= 0.0 || !ceiling.is_finite() {
        return sample;
    }
    ceiling * libm::tanhf(sample / ceiling)
}

/// Compiles `source` and renders a phrase-aligned, equal-power crossfaded seamless stereo loop
/// at `sample_rate` Hz (ideal for game/WebAudio `AudioBufferSourceNode` pre-baking).
///
/// # Errors
///
/// Returns [`ScriptError::InvalidConfig`] on empty source or invalid `sample_rate`, or
/// [`ScriptError::Compile`] if `source` emits compiler errors.
pub fn render_seamless_loop(
    source: &str,
    sample_rate: f32,
    config: &SeamlessLoopConfig,
) -> Result<RenderedAudio, ScriptError> {
    if source.trim().is_empty() {
        return Err(ScriptError::InvalidConfig {
            message: String::from("source script must not be empty"),
        });
    }
    let sr_u32 = validate_sample_rate(sample_rate)?;
    let (mut graph, warnings) = compile_checked(source)?;
    let bpm = sanitize_effective_bpm(graph.bpm);
    let entry_beat = config.start_beat.map_or_else(
        || sanitize_entry_beat(graph.entry_beat),
        sanitize_entry_beat,
    );
    graph.bpm = bpm;
    graph.entry_beat = entry_beat;
    graph.loop_enabled = true;

    let loop_frames = resolve_seamless_loop_frames(sr_u32, bpm, config);
    let xfade_secs = if config.crossfade_secs.is_finite() && config.crossfade_secs > 0.0 {
        f64::from(config.crossfade_secs)
    } else {
        0.0
    };
    let xfade_frames = (libm::round(xfade_secs * f64::from(sr_u32)) as usize).min(loop_frames / 4);
    let total_frames = loop_frames.saturating_add(xfade_frames);
    if total_frames > MAX_IN_MEMORY_OFFLINE_FRAMES {
        return Err(ScriptError::InvalidConfig {
            message: format!(
                "seamless loop frame count ({total_frames}) exceeds limit ({MAX_IN_MEMORY_OFFLINE_FRAMES})"
            ),
        });
    }

    let mut runtime = AudioRuntime::from_graph_embedded(sr_u32 as f32, graph);
    runtime.play();
    if entry_beat > 1.0e-3 {
        runtime.seek_to_beat_warm(entry_beat, 0.25);
    }

    let mut samples = alloc::vec![0.0_f32; total_frames * STEREO_STRIDE];
    runtime.render_interleaved_into(&mut samples);

    let trim = if config.linear_trim.is_finite() && config.linear_trim >= 0.0 {
        config.linear_trim
    } else {
        1.0
    };
    if (trim - 1.0).abs() > 1.0e-6 {
        for sample in &mut samples {
            *sample = if sample.is_finite() {
                *sample * trim
            } else {
                0.0
            };
        }
    }
    apply_equal_power_loop_crossfade(&mut samples, loop_frames, xfade_frames);
    for sample in &mut samples {
        *sample = soft_limit_sample(*sample, config.peak_ceiling_linear);
    }

    Ok(RenderedAudio {
        samples,
        sample_rate: sr_u32,
        channels: STEREO_CHANNELS,
        bpm,
        duration_secs: (loop_frames as f64) / f64::from(sr_u32),
        warnings,
    })
}

/// Compiles `source`, renders a seamless crossfaded stereo loop at `sample_rate` Hz, and encodes
/// a 16-bit PCM RIFF/WAVE byte vector.
///
/// # Errors
///
/// Propagates [`ScriptError`] from [`render_seamless_loop`] or [`RenderedAudio::to_wav16_bytes`].
pub fn render_seamless_loop_wav16(
    source: &str,
    sample_rate: f32,
    config: &SeamlessLoopConfig,
) -> Result<Vec<u8>, ScriptError> {
    render_seamless_loop(source, sample_rate, config)?.to_wav16_bytes()
}

/// Compiles `source`, renders stereo audio at `sample_rate` Hz (`8_000.0..=96_000.0`), and returns
/// lossless 16-bit FLAC bytes.
///
/// # Errors
///
/// Returns [`ScriptError::InvalidConfig`] if `sample_rate` is non-finite or outside
/// `8_000.0..=96_000.0` Hz, or propagates [`ScriptError`] from [`render_script`] or
/// [`RenderedAudio::to_flac16_bytes`].
pub fn render_script_flac16(
    source: &str,
    sample_rate: f32,
    duration_secs: Option<f64>,
) -> Result<Vec<u8>, ScriptError> {
    let sr_u32 = validate_flac_sample_rate(sample_rate)?;
    render_script(source, sr_u32 as f32, duration_secs)?.to_flac16_bytes()
}

impl AudioRuntime {
    /// Compiles `source`, loads the graph into a new [`AudioRuntime`] at `sample_rate` Hz, and
    /// starts playback immediately.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError::InvalidConfig`] on invalid `sample_rate` or [`ScriptError::Compile`] on syntax/semantic errors.
    pub fn from_script(source: &str, sample_rate: f32) -> Result<Self, ScriptError> {
        let sr_u32 = validate_sample_rate(sample_rate)?;
        let (graph, _warnings) = compile_checked(source)?;
        let mut runtime = Self::new(sr_u32 as f32);
        runtime.load_graph(graph, false);
        runtime.play();
        Ok(runtime)
    }

    /// Compiles `source` and hot-reloads the running graph at the next bar boundary, leaving
    /// existing playback completely uninterrupted if compilation fails.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError::Compile`] without modifying `self` if `source` contains errors.
    pub fn hot_reload_script(&mut self, source: &str) -> Result<Vec<Diagnostic>, ScriptError> {
        let (graph, warnings) = compile_checked(source)?;
        if self.current_graph.is_some() {
            self.hot_reload_quantized(graph, HOT_RELOAD_QUANTIZE_BARS);
        } else {
            let was_running = self.is_running;
            self.load_graph(graph, false);
            if was_running {
                self.play();
            }
        }
        Ok(warnings)
    }

    /// Renders up to `left.len().min(right.len())` looping stereo frames into planar slices.
    pub fn render_planar_into(&mut self, left: &mut [f32], right: &mut [f32]) -> usize {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return 0;
        }
        if !self.is_running {
            left[..frames].fill(0.0);
            right[..frames].fill(0.0);
            return frames;
        }
        self.process_live_looping(&mut left[..frames], &mut right[..frames], None);
        frames
    }

    /// Renders looping interleaved stereo `[L0, R0, L1, R1, ...]` samples into `interleaved_out`
    /// and returns stereo frames written (`interleaved_out.len() / 2`), zeroing any odd trailing sample.
    ///
    /// When studio telemetry (`enable_spectrum`, `enable_scope`), metronome, wire crossfade, and
    /// punch-in FX are all inactive, renders directly into `interleaved_out` with zero planar
    /// de-interleave/re-interleave copies.
    pub fn render_interleaved_into(&mut self, interleaved_out: &mut [f32]) -> usize {
        let total_frames = interleaved_out.len() / STEREO_STRIDE;
        let aligned = total_frames * STEREO_STRIDE;
        if aligned < interleaved_out.len() {
            interleaved_out[aligned..].fill(0.0);
        }
        if total_frames == 0 {
            return 0;
        }
        if !self.is_running {
            interleaved_out[..aligned].fill(0.0);
            return total_frames;
        }
        if self.can_use_direct_interleaved() {
            self.process_live_looping_interleaved(&mut interleaved_out[..aligned], None);
            return total_frames;
        }
        let mut left_chunk = [0.0_f32; INTERLEAVED_CHUNK_FRAMES];
        let mut right_chunk = [0.0_f32; INTERLEAVED_CHUNK_FRAMES];
        let mut offset = 0usize;
        while offset < total_frames {
            let chunk = (total_frames - offset).min(INTERLEAVED_CHUNK_FRAMES);
            self.render_planar_into(&mut left_chunk[..chunk], &mut right_chunk[..chunk]);
            let base = offset * STEREO_STRIDE;
            for i in 0..chunk {
                interleaved_out[base + i * STEREO_STRIDE] = left_chunk[i];
                interleaved_out[base + i * STEREO_STRIDE + 1] = right_chunk[i];
            }
            offset += chunk;
        }
        total_frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_bpm_and_entry_beat_handle_extremes_and_non_finite_values() {
        assert_eq!(sanitize_effective_bpm(1.0), MIN_EFFECTIVE_BPM);
        assert_eq!(sanitize_effective_bpm(128.0), 128.0);
        assert_eq!(sanitize_effective_bpm(10_000.0), MAX_EFFECTIVE_BPM);
        assert_eq!(sanitize_effective_bpm(f64::MAX), MAX_EFFECTIVE_BPM);
        assert_eq!(sanitize_effective_bpm(0.0), DEFAULT_BPM);
        assert_eq!(sanitize_effective_bpm(-120.0), DEFAULT_BPM);
        assert_eq!(sanitize_effective_bpm(f64::NAN), DEFAULT_BPM);
        assert_eq!(sanitize_effective_bpm(f64::INFINITY), DEFAULT_BPM);
        assert_eq!(sanitize_effective_bpm(f64::NEG_INFINITY), DEFAULT_BPM);

        assert_eq!(sanitize_entry_beat(0.0), 0.0);
        assert_eq!(sanitize_entry_beat(8.0), 8.0);
        assert_eq!(sanitize_entry_beat(-4.0), 0.0);
        assert_eq!(sanitize_entry_beat(f64::NAN), 0.0);
        assert_eq!(sanitize_entry_beat(f64::INFINITY), 0.0);
        assert_eq!(sanitize_entry_beat(f64::NEG_INFINITY), 0.0);

        let minimal = r#"
bpm: 120
lead = PolySynth()
#a 1bar {
    lead [C4]
}
song {
    #a
}
"#;
        let (mut graph, _warnings) = compile_checked(minimal).expect("compile minimal song");
        graph.entry_beat = f64::NAN;
        let dur_nan = natural_song_duration_secs(&graph, 120.0);
        assert!(dur_nan.is_finite() && (dur_nan - 2.0).abs() < 1.0e-6);

        graph.entry_beat = f64::INFINITY;
        let dur_inf = natural_song_duration_secs(&graph, 120.0);
        assert!(dur_inf.is_finite() && (dur_inf - 2.0).abs() < 1.0e-6);
    }

    #[test]
    fn seamless_loop_snaps_phrases_crossfades_and_encodes_wav16() {
        let cfg = SeamlessLoopConfig {
            target_secs: 24.0,
            phrase_beats: Some(16.0),
            ..SeamlessLoopConfig::default()
        };
        let frames = resolve_seamless_loop_frames(48_000, 116.0, &cfg);
        let expected_secs = 48.0 * (60.0 / 116.0);
        let actual_secs = f64::from(frames as u32) / 48_000.0;
        assert!((actual_secs - expected_secs).abs() < 0.002);

        let mut buf = alloc::vec![0.0_f32; (400 + 100) * 2];
        for i in 400..500 {
            buf[i * 2] = 1.0;
            buf[i * 2 + 1] = -1.0;
        }
        apply_equal_power_loop_crossfade(&mut buf, 400, 100);
        assert_eq!(buf.len(), 800);
        assert!((buf[0] - 1.0).abs() < 1.0e-5);
        assert!((buf[1] + 1.0).abs() < 1.0e-5);
        assert!(buf[200].abs() < 1.0e-5);

        let src = r#"
bpm: 120
lead = PolySynth(waveform: #saw)
#a 1bar {
    lead [C4 E4 G4 C5]
}
song {
    #a
}
"#;
        let wav = render_seamless_loop_wav16(
            src,
            48_000.0,
            &SeamlessLoopConfig {
                target_secs: 1.0,
                min_secs: 0.5,
                max_secs: 4.0,
                crossfade_secs: 0.1,
                ..SeamlessLoopConfig::default()
            },
        )
        .expect("render seamless loop wav16");
        assert!(wav.starts_with(b"RIFF"));
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 48_000 * 4);

        // Defect #7 regression: phrase > max_secs falls back to target_secs (not clamped max_secs).
        let slow_frames = resolve_seamless_loop_frames(
            48_000,
            20.0,
            &SeamlessLoopConfig {
                target_secs: 10.0,
                min_secs: 4.0,
                max_secs: 32.0,
                phrase_beats: Some(16.0),
                ..SeamlessLoopConfig::default()
            },
        );
        assert_eq!(slow_frames, 48_000 * 10);

        // Defect #7 regression: phrase < min_secs skips out-of-range 1x (8s) and picks 2x (16s).
        let fast_frames = resolve_seamless_loop_frames(
            48_000,
            120.0,
            &SeamlessLoopConfig {
                target_secs: 10.0,
                min_secs: 10.0,
                max_secs: 32.0,
                phrase_beats: Some(16.0),
                ..SeamlessLoopConfig::default()
            },
        );
        assert_eq!(fast_frames, 48_000 * 16);
    }
}
