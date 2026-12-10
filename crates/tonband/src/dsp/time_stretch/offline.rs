//! Zero-latency-compensated multi-channel offline and variable-rate pitch-preserving time-stretcher
//! (`no_std + alloc`).
//!
//! Combines:
//! - **3-Band Multi-Resolution STFT + Centered 3-Way HPSS (`MultiResHpss`, default in `Auto`)**:
//!   long window (`4096` @ 48 kHz) for bass/vocal fundamentals, medium (`1024`) for formants and
//!   instruments, and short (`512`) for crisp attacks/sibilants, with Driedger–Müller–Disch
//!   Harmonic/Percussive/Noise soft separation, slow-motion percussive temporal focusing, and
//!   exact `0 dB` constant-power incoherent OLA noise reconstruction.
//! - **Zero-Phase (`fftshift`) Trapezoidal PGHI & Prominence-Gated IPL**: same-channel previous
//!   analysis & synthesis phase seeding (with `1.05×` hysteresis so centered stereo never glides
//!   or clicks), 8 log-spaced subband transient detectors, and True-Envelope formant preservation
//!   when pitch shifting.
//! - **Sample-Rate-Scaled Split-Real FFT (`rfft`) & Variable-Rate Speed Ramps**: constant time/freq
//!   resolution from `8 kHz` to `192 kHz` plus exact quadrature-integrated `speed(t)` curves.

use alloc::{string::String, vec, vec::Vec};

use super::{
    multires::{BandPassMask, MultiResJob, stretch_multires_hpss_f32},
    rfft::{RealFft1024, RealFft2048, RealFft4096, RealFft8192, RealFftSpec},
    stft_core::{FrameCursor, OlaTarget, StftFrameCore},
    wsola::{
        DEFAULT_PLAYBACK_SPEED, IDENTITY_SPEED_EPSILON, MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED,
        WsolaConfig, f32_to_pcm16_vec, linear_resample_interleaved_f32, pcm16_to_f32_vec,
        validate_common_stretch_args, wsola_stretch_interleaved_f32,
    },
};

pub(crate) const PV_MIN_FRAMES_FOR_STFT: usize = 1_024;
pub(crate) const SR_TIER_2048_MIN_HZ: u32 = 26_001;
pub(crate) const SR_TIER_4096_MIN_HZ: u32 = 52_001;
pub(crate) const SR_TIER_8192_MIN_HZ: u32 = 104_001;
pub(crate) const OVERLAP_DIVISOR: usize = 4;
pub(crate) const OLA_WEIGHT_FLOOR: f32 = 1.0e-6;
const RAMP_INTEGRATION_STEPS: usize = 256;

/// Algorithm choice for offline / chunked pitch-preserving time-stretching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfflineStretchAlgorithm {
    /// Automatically picks 3-band `MultiResHpss` for unity-pitch clips `>= 1024` frames (highest
    /// fidelity across bass, speech, music, transients, and ambience), unified full-band `Pghi`
    /// when pitch shifting (for coherent vocal-tract formant preservation), and `Wsola` for short
    /// clips (`< 1024` frames).
    #[default]
    Auto,
    /// 3-band complementary zero-phase multi-resolution STFT (`4096`/`1024`/`512` @ 48 kHz) with
    /// centered 3-way HPSS (Harmonic PGHI + focused Percussive + stereo-locked flat Noise).
    MultiResHpss,
    /// Single-band zero-phase trapezoidal Phase Gradient Heap Integration (PGHI) with 8-subband
    /// transient anchors and peak-prominence tonality gating.
    Pghi,
    /// Single-band zero-phase stereo-locked prominence-gated IPL STFT Phase Vocoder.
    PhaseVocoder,
    /// Multi-channel center-aligned correlation-locked time-domain WSOLA (fastest, zero FFT).
    Wsola,
}

/// Configuration for [`time_stretch_interleaved_f32`], [`time_stretch_pcm16_interleaved`],
/// [`time_stretch_ramp_interleaved_f32`], and [`super::OfflineStretchSession`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfflineStretchConfig {
    /// Selected time-stretching algorithm (`Auto` by default).
    pub algorithm: OfflineStretchAlgorithm,
    /// Optional pitch shift ratio (`1.0` = preserve original pitch; `2.0` = +1 octave).
    pub pitch_ratio: f32,
    /// Preserves vocal-tract formant spectral envelope when `pitch_ratio != 1.0`.
    pub preserve_formants: bool,
    /// Transient onset sensitivity in `[0.0, 1.0]` (`0.5` default).
    pub transient_sensitivity: f32,
    /// WSOLA window/search configuration when `Wsola` (or short-clip `Auto`) is used.
    pub wsola: WsolaConfig,
}

impl Default for OfflineStretchConfig {
    fn default() -> Self {
        Self {
            algorithm: OfflineStretchAlgorithm::Auto,
            pitch_ratio: 1.0,
            preserve_formants: true,
            transient_sensitivity: 0.5,
            wsola: WsolaConfig::default(),
        }
    }
}

/// Control point for a piecewise-linear variable-rate playback speed ramp (`speed(t)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedRampPoint {
    /// Normalized source timeline position in `[0.0, 1.0]`.
    pub position_norm: f64,
    /// Playback speed multiplier at `position_norm` (clamped to `[0.25, 4.0]`).
    pub speed: f64,
}

/// Evaluates a piecewise-linear speed ramp defined by `points` at `position_norm` in `[0.0, 1.0]`.
#[must_use]
pub fn eval_speed_ramp(points: &[SpeedRampPoint], position_norm: f64, fallback_speed: f64) -> f64 {
    let fallback = if fallback_speed.is_finite() {
        fallback_speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
    } else {
        DEFAULT_PLAYBACK_SPEED
    };
    if points.is_empty() {
        return fallback;
    }
    let pos = if position_norm.is_finite() {
        position_norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sanitize = |v: f64| {
        if v.is_finite() {
            v.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
        } else {
            fallback
        }
    };
    if pos <= points[0].position_norm || points.len() == 1 {
        return sanitize(points[0].speed);
    }
    for pair in points.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        if pos <= p1.position_norm {
            let span = (p1.position_norm - p0.position_norm).max(1.0e-12);
            let t = ((pos - p0.position_norm) / span).clamp(0.0, 1.0);
            let s0 = sanitize(p0.speed);
            let s1 = sanitize(p1.speed);
            return s0 + (s1 - s0) * t;
        }
    }
    sanitize(points[points.len() - 1].speed)
}

/// Reads an interleaved sample with exact zero-padding outside `[0, total_frames)`.
///
/// Zero-padding avoids the `±π/2` boundary phase bias, slope discontinuities at zero-crossings,
/// and phantom reversed pre-echo introduced by even-mirror reflection, keeping multi-resolution
/// crossover bands strictly phase-aligned from frame 0.
#[inline]
pub(crate) const fn zero_padded_sample(
    buf: &[f32],
    origin_frame: usize,
    total_frames: usize,
    signed_idx: isize,
    channels: usize,
    ch: usize,
) -> f32 {
    if signed_idx < 0 {
        return 0.0;
    }
    let frame = signed_idx as usize;
    if frame >= total_frames || frame < origin_frame {
        return 0.0;
    }
    buf[(frame - origin_frame) * channels + ch]
}

/// Parameters for one single-band STFT stretch pass.
pub(crate) struct SingleBandJob<'a> {
    pub(crate) input: &'a [f32],
    pub(crate) channels: usize,
    pub(crate) in_frames: usize,
    pub(crate) target_frames: usize,
    pub(crate) config: OfflineStretchConfig,
    pub(crate) band_mask: Option<BandPassMask>,
    pub(crate) hpss_stride: Option<usize>,
}

#[inline]
pub(crate) fn compute_next_hops(
    base_hop: usize,
    speed: f64,
    ana_hop_rem: &mut f64,
    syn_hop_rem: &mut f64,
) -> (usize, usize) {
    if speed < 1.0 {
        let exact_ana = (base_hop as f64) * speed + *ana_hop_rem;
        let rounded_ana = libm::round(exact_ana).max(1.0);
        *ana_hop_rem = exact_ana - rounded_ana;
        (rounded_ana as usize, base_hop)
    } else {
        let exact_syn = (base_hop as f64) / speed + *syn_hop_rem;
        let rounded_syn = libm::round(exact_syn).max(1.0);
        *syn_hop_rem = exact_syn - rounded_syn;
        (base_hop, rounded_syn as usize)
    }
}

#[inline]
pub(crate) fn config_has_pitch_shift(config: OfflineStretchConfig) -> bool {
    config.pitch_ratio.is_finite() && (config.pitch_ratio - 1.0).abs() > 1.0e-3
}

pub(crate) fn stretch_single_stft_band<S: RealFftSpec, G>(
    job: SingleBandJob<'_>,
    mut speed_at_norm: G,
) -> Vec<f32>
where
    G: FnMut(f64) -> f64,
{
    let n = S::SIZE;
    let half = S::HALF;
    let base_hop = (n / OVERLAP_DIVISOR).max(1);
    let pad = half;
    let channels = job.channels;
    let in_frames = job.in_frames;
    let target_frames = job.target_frames;
    let padded_out_frames = target_frames + 2 * n;

    let mut out_accum = vec![0.0_f32; padded_out_frames * channels];
    let mut out_weights = vec![0.0_f32; padded_out_frames];
    let mut core = StftFrameCore::<S>::new(channels, job.config, job.band_mask, job.hpss_stride);

    let mut first = true;
    let mut ana_pos = 0_usize;
    let mut syn_pos = 0_usize;
    let mut ana_hop_rem = 0.0_f64;
    let mut syn_hop_rem = 0.0_f64;
    let denom_in = in_frames.max(1) as f64;
    let mut ola = OlaTarget {
        accum: &mut out_accum,
        weights: &mut out_weights,
    };

    while syn_pos <= target_frames + half {
        let (cur_ana_hop, cur_syn_hop) = if first {
            first = false;
            (0, 0)
        } else {
            let norm = ((ana_pos as f64) / denom_in).clamp(0.0, 1.0);
            let spd = speed_at_norm(norm);
            let safe_spd = if spd.is_finite() {
                spd.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
            } else {
                DEFAULT_PLAYBACK_SPEED
            };
            compute_next_hops(base_hop, safe_spd, &mut ana_hop_rem, &mut syn_hop_rem)
        };
        ana_pos += cur_ana_hop;
        syn_pos += cur_syn_hop;
        if syn_pos + n > padded_out_frames {
            break;
        }

        let cursor = FrameCursor {
            cur_ana_hop,
            cur_syn_hop,
            syn_pos,
            out_origin: 0,
        };
        core.push_frame(cursor, &mut ola, |ch, i| {
            let signed_src = ((ana_pos + i) as isize) - (pad as isize);
            zero_padded_sample(job.input, 0, in_frames, signed_src, channels, ch)
        });
    }
    core.flush_pending(&mut ola, 0);

    let out_start = pad.min(padded_out_frames.saturating_sub(target_frames));
    let mut out = vec![0.0_f32; target_frames * channels];
    for frame in 0..target_frames {
        let src_f = out_start + frame;
        let w = out_weights[src_f];
        if w > OLA_WEIGHT_FLOOR {
            let inv_w = 1.0 / w;
            for ch in 0..channels {
                out[frame * channels + ch] = out_accum[src_f * channels + ch] * inv_w;
            }
        }
    }
    out
}

fn dispatch_single_band_by_sr<G>(
    sample_rate_hz: u32,
    job: SingleBandJob<'_>,
    speed_at_norm: G,
) -> Vec<f32>
where
    G: FnMut(f64) -> f64,
{
    if sample_rate_hz >= SR_TIER_8192_MIN_HZ {
        stretch_single_stft_band::<RealFft8192, _>(job, speed_at_norm)
    } else if sample_rate_hz >= SR_TIER_4096_MIN_HZ {
        stretch_single_stft_band::<RealFft4096, _>(job, speed_at_norm)
    } else if sample_rate_hz >= SR_TIER_2048_MIN_HZ {
        stretch_single_stft_band::<RealFft2048, _>(job, speed_at_norm)
    } else {
        stretch_single_stft_band::<RealFft1024, _>(job, speed_at_norm)
    }
}

/// Time-stretches interleaved `f32` audio by constant playback `speed` (`0.25..=4.0`).
///
/// Supports `1..=8` channels at `8..=192 kHz` (`< 1.0` slows down, `> 1.0` speeds up) with exact
/// output length `round(in_frames / speed).max(1)` and zero startup latency offset.
///
/// # Errors
///
/// Returns a descriptive error string when `channels`, `sample_rate_hz`, `speed`, or slice
/// alignment are outside supported bounds.
pub fn time_stretch_interleaved_f32(
    input: &[f32],
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
    config: OfflineStretchConfig,
) -> Result<Vec<f32>, String> {
    validate_common_stretch_args(input.len(), sample_rate_hz, channels, speed)?;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let has_pitch_shift = config_has_pitch_shift(config);
    if !has_pitch_shift && (speed - DEFAULT_PLAYBACK_SPEED).abs() <= IDENTITY_SPEED_EPSILON {
        return Ok(input.to_vec());
    }

    let in_frames = input.len() / channels;
    let target_frames = (libm::round((in_frames as f64) / speed).max(1.0)) as usize;

    match config.algorithm {
        OfflineStretchAlgorithm::Wsola => {
            wsola_stretch_interleaved_f32(input, sample_rate_hz, channels, speed, config.wsola)
        }
        OfflineStretchAlgorithm::Auto if in_frames < PV_MIN_FRAMES_FOR_STFT && !has_pitch_shift => {
            wsola_stretch_interleaved_f32(input, sample_rate_hz, channels, speed, config.wsola)
        }
        OfflineStretchAlgorithm::Auto | OfflineStretchAlgorithm::MultiResHpss
            if !has_pitch_shift =>
        {
            if in_frames < 16 {
                return Ok(linear_resample_interleaved_f32(
                    input,
                    channels,
                    in_frames,
                    target_frames,
                ));
            }
            Ok(stretch_multires_hpss_f32(
                &MultiResJob {
                    input,
                    sample_rate_hz,
                    channels,
                    in_frames,
                    target_frames,
                    ref_speed: speed,
                    config,
                },
                |_| speed,
            ))
        }
        OfflineStretchAlgorithm::Auto
        | OfflineStretchAlgorithm::MultiResHpss
        | OfflineStretchAlgorithm::Pghi
        | OfflineStretchAlgorithm::PhaseVocoder => {
            if in_frames < 16 {
                return Ok(linear_resample_interleaved_f32(
                    input,
                    channels,
                    in_frames,
                    target_frames,
                ));
            }
            Ok(dispatch_single_band_by_sr(
                sample_rate_hz,
                SingleBandJob {
                    input,
                    channels,
                    in_frames,
                    target_frames,
                    config,
                    band_mask: None,
                    hpss_stride: None,
                },
                |_| speed,
            ))
        }
    }
}

/// Time-stretches interleaved `f32` audio along a variable-rate `speed_at_norm(t)` curve
/// (`t ∈ [0.0, 1.0]`, clamped to `[0.25, 4.0]`), enabling continuous pitch-preserving speed ramps
/// (e.g. `1.0× → 0.25× → 1.0×`).
///
/// # Errors
///
/// Returns a descriptive error string when `channels`, `sample_rate_hz`, or slice alignment are
/// outside supported bounds.
pub fn time_stretch_ramp_interleaved_f32<G>(
    input: &[f32],
    sample_rate_hz: u32,
    channels: usize,
    config: OfflineStretchConfig,
    mut speed_at_norm: G,
) -> Result<Vec<f32>, String>
where
    G: FnMut(f64) -> f64,
{
    validate_common_stretch_args(
        input.len(),
        sample_rate_hz,
        channels,
        DEFAULT_PLAYBACK_SPEED,
    )?;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let in_frames = input.len() / channels;
    let mut inv_speed_sum = 0.0_f64;
    let mut min_speed = MAX_PLAYBACK_SPEED;
    for i in 0..RAMP_INTEGRATION_STEPS {
        let t = ((i as f64) + 0.5) / (RAMP_INTEGRATION_STEPS as f64);
        let s = speed_at_norm(t);
        let safe = if s.is_finite() {
            s.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
        } else {
            DEFAULT_PLAYBACK_SPEED
        };
        inv_speed_sum += 1.0 / safe;
        min_speed = min_speed.min(safe);
    }
    let avg_time_ratio = inv_speed_sum / (RAMP_INTEGRATION_STEPS as f64);
    let target_frames = (libm::round((in_frames as f64) * avg_time_ratio).max(1.0)) as usize;
    if in_frames < 16 {
        return Ok(linear_resample_interleaved_f32(
            input,
            channels,
            in_frames,
            target_frames,
        ));
    }
    let use_multires = !config_has_pitch_shift(config)
        && matches!(
            config.algorithm,
            OfflineStretchAlgorithm::Auto | OfflineStretchAlgorithm::MultiResHpss
        );
    if use_multires {
        Ok(stretch_multires_hpss_f32(
            &MultiResJob {
                input,
                sample_rate_hz,
                channels,
                in_frames,
                target_frames,
                ref_speed: min_speed,
                config,
            },
            speed_at_norm,
        ))
    } else {
        Ok(dispatch_single_band_by_sr(
            sample_rate_hz,
            SingleBandJob {
                input,
                channels,
                in_frames,
                target_frames,
                config,
                band_mask: None,
                hpss_stride: None,
            },
            speed_at_norm,
        ))
    }
}

/// Time-stretches interleaved signed 16-bit PCM audio by playback `speed` (`0.25..=4.0`).
///
/// Supports `1..=8` channels at `8..=192 kHz` with soft-limiting, TPDF dither, and exact output
/// frame count `round(in_frames / speed).max(1)`.
///
/// # Errors
///
/// Returns a descriptive error string when `channels`, `sample_rate_hz`, `speed`, or slice
/// alignment are outside supported bounds.
pub fn time_stretch_pcm16_interleaved(
    input: &[i16],
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
    config: OfflineStretchConfig,
) -> Result<Vec<i16>, String> {
    validate_common_stretch_args(input.len(), sample_rate_hz, channels, speed)?;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let has_pitch_shift = config_has_pitch_shift(config);
    if !has_pitch_shift && (speed - DEFAULT_PLAYBACK_SPEED).abs() <= IDENTITY_SPEED_EPSILON {
        return Ok(input.to_vec());
    }
    let f32_in = pcm16_to_f32_vec(input);
    let f32_out = time_stretch_interleaved_f32(&f32_in, sample_rate_hz, channels, speed, config)?;
    Ok(f32_to_pcm16_vec(&f32_out))
}
