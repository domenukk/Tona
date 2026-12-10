//! Stateful, chunk-boundary-free streaming time-stretcher (`no_std + alloc`).
//!
//! Matches one-shot [`super::time_stretch_interleaved_f32`] to floating-point epsilon (`< 1e-5`)
//! across arbitrary irregular chunk sizes for both single-band (`Pghi` / `PhaseVocoder`) and
//! 3-band multi-resolution HPSS (`MultiResHpss` / `Auto`), while keeping bounded memory and
//! supporting dynamic `set_speed` ramping (including lazy promotion out of unity `1.0×` bypass).

use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec, vec::Vec};

use super::{
    hpss::resolve_hpss_stride,
    multires::{BandPassMask, BandRole, CrossoverConfig},
    offline::{
        OLA_WEIGHT_FLOOR, OVERLAP_DIVISOR, OfflineStretchAlgorithm, OfflineStretchConfig,
        SR_TIER_2048_MIN_HZ, SR_TIER_4096_MIN_HZ, SR_TIER_8192_MIN_HZ, compute_next_hops,
        config_has_pitch_shift, zero_padded_sample,
    },
    rfft::{
        RealFft256, RealFft512, RealFft1024, RealFft2048, RealFft4096, RealFft8192, RealFftSpec,
    },
    stft_core::{FrameCursor, OlaTarget, StftFrameCore},
    wsola::{
        DEFAULT_PLAYBACK_SPEED, IDENTITY_SPEED_EPSILON, MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED,
        f32_to_pcm16_with_dither, pcm16_to_f32_vec, validate_common_stretch_args,
        wsola_stretch_interleaved_f32,
    },
};

const SESSION_DITHER_SEED: u32 = 0x517C_C1B7;
const COMPACT_THRESHOLD_FRAMES: usize = 4_096;
const SPEED_CHANGE_EPSILON: f64 = 1.0e-12;

#[derive(Debug, Clone, Copy)]
struct SpeedChangePoint {
    at_in_frame: usize,
    speed: f64,
}

#[derive(Debug)]
struct StreamingStft<S: RealFftSpec> {
    channels: usize,
    speed: f64,
    speed_changes: VecDeque<SpeedChangePoint>,
    is_constant_speed: bool,
    exact_out_frames_accum: f64,
    core: StftFrameCore<S>,
    in_buf: Vec<f32>,
    in_origin: usize,
    total_in_frames: usize,
    out_accum: Vec<f32>,
    out_weights: Vec<f32>,
    out_origin: usize,
    total_out_emitted: usize,
    first_frame: bool,
    ana_pos: usize,
    syn_pos: usize,
    ana_hop_rem: f64,
    syn_hop_rem: f64,
    pending_hops: Option<(usize, usize)>,
}

impl<S: RealFftSpec> StreamingStft<S> {
    fn new(
        channels: usize,
        speed: f64,
        config: OfflineStretchConfig,
        band_mask: Option<BandPassMask>,
        hpss_stride: Option<usize>,
    ) -> Self {
        let n = S::SIZE;
        let init_out = n * 3;
        Self {
            channels,
            speed,
            speed_changes: VecDeque::new(),
            is_constant_speed: true,
            exact_out_frames_accum: 0.0,
            core: StftFrameCore::new(channels, config, band_mask, hpss_stride),
            in_buf: Vec::with_capacity(n * 2 * channels),
            in_origin: 0,
            total_in_frames: 0,
            out_accum: vec![0.0; init_out * channels],
            out_weights: vec![0.0; init_out],
            out_origin: 0,
            total_out_emitted: 0,
            first_frame: true,
            ana_pos: 0,
            syn_pos: 0,
            ana_hop_rem: 0.0,
            syn_hop_rem: 0.0,
            pending_hops: None,
        }
    }

    fn latest_speed(&self) -> f64 {
        self.speed_changes.back().map_or(self.speed, |p| p.speed)
    }

    const fn clear_pending_hops(&mut self) {
        if self.pending_hops.take().is_some() {
            self.ana_hop_rem = 0.0;
            self.syn_hop_rem = 0.0;
        }
    }

    fn set_speed(&mut self, speed: f64) {
        if (self.latest_speed() - speed).abs() <= SPEED_CHANGE_EPSILON {
            return;
        }
        let at_in_frame = self.total_in_frames;
        if at_in_frame > 0 {
            self.is_constant_speed = false;
        }
        if at_in_frame <= self.ana_pos {
            self.speed = speed;
            self.speed_changes.clear();
            self.clear_pending_hops();
            return;
        }
        if let Some((pending_ana, _)) = self.pending_hops
            && self.ana_pos.saturating_add(pending_ana) > at_in_frame
        {
            self.clear_pending_hops();
        }
        if let Some(last) = self.speed_changes.back_mut()
            && last.at_in_frame == at_in_frame
        {
            last.speed = speed;
            return;
        }
        self.speed_changes
            .push_back(SpeedChangePoint { at_in_frame, speed });
    }

    fn apply_due_speed_changes(&mut self) {
        let mut changed = false;
        while let Some(front) = self.speed_changes.front() {
            if front.at_in_frame <= self.ana_pos {
                self.speed = front.speed;
                self.speed_changes.pop_front();
                changed = true;
            } else {
                break;
            }
        }
        if changed {
            self.clear_pending_hops();
        }
    }

    fn ensure_out_capacity(&mut self, required_end: usize) {
        let cur_end = self.out_origin + self.out_weights.len();
        if required_end <= cur_end {
            return;
        }
        let extra = required_end - cur_end;
        self.out_weights.resize(self.out_weights.len() + extra, 0.0);
        self.out_accum
            .resize(self.out_accum.len() + extra * self.channels, 0.0);
    }

    fn compact_buffers(&mut self) {
        let half = S::HALF;
        let ch = self.channels;
        // Zero-padding never folds past EOF, so only the left half-window before `ana_pos` is needed.
        let min_needed_in = self.ana_pos.saturating_sub(half);
        if min_needed_in > self.in_origin + COMPACT_THRESHOLD_FRAMES {
            let drop_frames = min_needed_in - self.in_origin;
            self.in_buf.drain(..drop_frames * ch);
            self.in_origin += drop_frames;
        }
        let finalized_end = half + self.total_out_emitted;
        if finalized_end > self.out_origin + COMPACT_THRESHOLD_FRAMES {
            let drop_frames = finalized_end - self.out_origin;
            self.out_weights.drain(..drop_frames);
            self.out_accum.drain(..drop_frames * ch);
            self.out_origin += drop_frames;
        }
    }

    fn drain_ready(&mut self, ready_padded_end: usize, out: &mut Vec<f32>) {
        let pad = S::HALF;
        let ch = self.channels;
        let emit_start_padded = pad + self.total_out_emitted;
        if ready_padded_end <= emit_start_padded {
            return;
        }
        let count = ready_padded_end - emit_start_padded;
        out.reserve(count * ch);
        for padded_idx in emit_start_padded..ready_padded_end {
            let rel = padded_idx - self.out_origin;
            let w = self.out_weights[rel];
            let base = rel * ch;
            if w > OLA_WEIGHT_FLOOR {
                let inv_w = 1.0 / w;
                for c in 0..ch {
                    out.push(self.out_accum[base + c] * inv_w);
                }
            } else {
                for _ in 0..ch {
                    out.push(0.0);
                }
            }
        }
        self.total_out_emitted += count;
    }

    fn next_hops(&mut self) -> (usize, usize) {
        self.apply_due_speed_changes();
        if let Some(hops) = self.pending_hops {
            return hops;
        }
        let mut hops = if self.first_frame {
            (0, 0)
        } else {
            let base_hop = (S::SIZE / OVERLAP_DIVISOR).max(1);
            compute_next_hops(
                base_hop,
                self.speed,
                &mut self.ana_hop_rem,
                &mut self.syn_hop_rem,
            )
        };
        if let Some(front) = self.speed_changes.front() {
            let remaining = front.at_in_frame.saturating_sub(self.ana_pos);
            if remaining > 0 && remaining < hops.0 {
                let exact_syn = (remaining as f64) / self.speed;
                let syn = (libm::round(exact_syn) as usize).clamp(1, hops.1.max(1));
                self.ana_hop_rem = 0.0;
                self.syn_hop_rem = exact_syn - (syn as f64);
                hops = (remaining, syn);
            }
        }
        self.pending_hops = Some(hops);
        hops
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        let in_frames = input.len() / ch;
        if in_frames == 0 {
            return;
        }
        self.in_buf.extend_from_slice(input);
        self.total_in_frames += in_frames;
        self.exact_out_frames_accum += (in_frames as f64) / self.latest_speed();

        let n = S::SIZE;
        let half = S::HALF;
        while self.total_in_frames >= half {
            let (cur_ana_hop, cur_syn_hop) = self.next_hops();
            let next_ana = self.ana_pos + cur_ana_hop;
            if next_ana + half > self.total_in_frames {
                break;
            }
            self.pending_hops = None;
            self.first_frame = false;
            self.ana_pos = next_ana;
            self.syn_pos += cur_syn_hop;

            self.ensure_out_capacity(self.syn_pos + n);
            let in_origin = self.in_origin;
            let total_in = self.total_in_frames;
            let in_buf = &self.in_buf;
            let ana_pos = self.ana_pos;
            let cursor = FrameCursor {
                cur_ana_hop,
                cur_syn_hop,
                syn_pos: self.syn_pos,
                out_origin: self.out_origin,
            };
            let mut ola = OlaTarget {
                accum: &mut self.out_accum,
                weights: &mut self.out_weights,
            };
            self.core.push_frame(cursor, &mut ola, |c, i| {
                let signed_src = ((ana_pos + i) as isize) - (half as isize);
                zero_padded_sample(in_buf, in_origin, total_in, signed_src, ch, c)
            });
        }

        // Only drain strictly before the last frame actually synthesized (respects HPSS lookahead).
        let ready = self.core.last_emitted_syn_pos();
        self.drain_ready(ready, out);
        self.compact_buffers();
    }

    fn flush(&mut self, out: &mut Vec<f32>) {
        let ch = self.channels;
        let total_in = self.total_in_frames;
        if total_in == 0 {
            return;
        }
        let n = S::SIZE;
        let half = S::HALF;
        let target_frames = if self.is_constant_speed {
            (libm::round((total_in as f64) / self.speed).max(1.0)) as usize
        } else {
            (libm::round(self.exact_out_frames_accum).max(1.0)) as usize
        };

        while self.syn_pos <= target_frames + half {
            let (cur_ana_hop, cur_syn_hop) = self.next_hops();
            self.pending_hops = None;
            self.first_frame = false;
            self.ana_pos += cur_ana_hop;
            self.syn_pos += cur_syn_hop;

            self.ensure_out_capacity(self.syn_pos + n);
            let in_origin = self.in_origin;
            let in_buf = &self.in_buf;
            let ana_pos = self.ana_pos;
            let cursor = FrameCursor {
                cur_ana_hop,
                cur_syn_hop,
                syn_pos: self.syn_pos,
                out_origin: self.out_origin,
            };
            let mut ola = OlaTarget {
                accum: &mut self.out_accum,
                weights: &mut self.out_weights,
            };
            self.core.push_frame(cursor, &mut ola, |c, i| {
                let signed_src = ((ana_pos + i) as isize) - (half as isize);
                zero_padded_sample(in_buf, in_origin, total_in, signed_src, ch, c)
            });
        }
        let mut ola = OlaTarget {
            accum: &mut self.out_accum,
            weights: &mut self.out_weights,
        };
        self.core.flush_pending(&mut ola, self.out_origin);

        self.ensure_out_capacity(half + target_frames);
        self.drain_ready(half + target_frames, out);
        self.reset();
    }

    fn reset(&mut self) {
        self.speed = self.latest_speed();
        self.speed_changes.clear();
        self.is_constant_speed = true;
        self.in_buf.clear();
        self.in_origin = 0;
        self.total_in_frames = 0;
        self.exact_out_frames_accum = 0.0;
        self.out_accum.fill(0.0);
        self.out_weights.fill(0.0);
        self.out_origin = 0;
        self.total_out_emitted = 0;
        self.first_frame = true;
        self.ana_pos = 0;
        self.syn_pos = 0;
        self.ana_hop_rem = 0.0;
        self.syn_hop_rem = 0.0;
        self.pending_hops = None;
        self.core.reset();
    }
}

#[derive(Debug)]
struct StreamingMultiRes<L: RealFftSpec, M: RealFftSpec, H: RealFftSpec> {
    low: StreamingStft<L>,
    mid: StreamingStft<M>,
    high: StreamingStft<H>,
    low_q: Vec<f32>,
    mid_q: Vec<f32>,
    high_q: Vec<f32>,
}

impl<L: RealFftSpec, M: RealFftSpec, H: RealFftSpec> StreamingMultiRes<L, M, H> {
    fn new(sample_rate_hz: u32, channels: usize, speed: f64, config: OfflineStretchConfig) -> Self {
        let xover = CrossoverConfig::for_sample_rate(sample_rate_hz);
        let low_mask = BandPassMask::build(L::SIZE, sample_rate_hz, BandRole::Low, xover);
        let mid_mask = BandPassMask::build(M::SIZE, sample_rate_hz, BandRole::Mid, xover);
        let high_mask = BandPassMask::build(H::SIZE, sample_rate_hz, BandRole::High, xover);
        Self {
            low: StreamingStft::new(
                channels,
                speed,
                config,
                Some(low_mask),
                Some(resolve_hpss_stride(speed, L::SIZE)),
            ),
            mid: StreamingStft::new(
                channels,
                speed,
                config,
                Some(mid_mask),
                Some(resolve_hpss_stride(speed, M::SIZE)),
            ),
            high: StreamingStft::new(
                channels,
                speed,
                config,
                Some(high_mask),
                Some(resolve_hpss_stride(speed, H::SIZE)),
            ),
            low_q: Vec::new(),
            mid_q: Vec::new(),
            high_q: Vec::new(),
        }
    }

    fn set_speed(&mut self, speed: f64) {
        self.low.set_speed(speed);
        self.mid.set_speed(speed);
        self.high.set_speed(speed);
    }

    fn mix_common(&mut self, out: &mut Vec<f32>) {
        let ready = self
            .low_q
            .len()
            .min(self.mid_q.len())
            .min(self.high_q.len());
        if ready == 0 {
            return;
        }
        out.reserve(ready);
        for i in 0..ready {
            out.push(self.low_q[i] + self.mid_q[i] + self.high_q[i]);
        }
        self.low_q.drain(..ready);
        self.mid_q.drain(..ready);
        self.high_q.drain(..ready);
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.low.push(input, &mut self.low_q);
        self.mid.push(input, &mut self.mid_q);
        self.high.push(input, &mut self.high_q);
        self.mix_common(out);
    }

    fn flush(&mut self, out: &mut Vec<f32>) {
        self.low.flush(&mut self.low_q);
        self.mid.flush(&mut self.mid_q);
        self.high.flush(&mut self.high_q);
        self.mix_common(out);
        self.low_q.clear();
        self.mid_q.clear();
        self.high_q.clear();
    }
}

#[derive(Debug)]
enum SessionBackend {
    Identity {
        sample_rate_hz: u32,
        channels: usize,
        config: OfflineStretchConfig,
    },
    WsolaBuffered {
        sample_rate_hz: u32,
        channels: usize,
        speed: f64,
        config: OfflineStretchConfig,
        buf: Vec<f32>,
    },
    MultiResLowSr(Box<StreamingMultiRes<RealFft2048, RealFft512, RealFft256>>),
    MultiResStdSr(Box<StreamingMultiRes<RealFft4096, RealFft1024, RealFft512>>),
    MultiResHiSr(Box<StreamingMultiRes<RealFft8192, RealFft2048, RealFft1024>>),
    MultiResUltraSr(Box<StreamingMultiRes<RealFft8192, RealFft4096, RealFft2048>>),
    Stft1024(Box<StreamingStft<RealFft1024>>),
    Stft2048(Box<StreamingStft<RealFft2048>>),
    Stft4096(Box<StreamingStft<RealFft4096>>),
    Stft8192(Box<StreamingStft<RealFft8192>>),
}

fn build_active_backend(
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
    config: OfflineStretchConfig,
) -> SessionBackend {
    let has_pitch_shift = config_has_pitch_shift(config);
    if matches!(config.algorithm, OfflineStretchAlgorithm::Wsola) {
        return SessionBackend::WsolaBuffered {
            sample_rate_hz,
            channels,
            speed,
            config,
            buf: Vec::new(),
        };
    }
    let use_multires = !has_pitch_shift
        && matches!(
            config.algorithm,
            OfflineStretchAlgorithm::Auto | OfflineStretchAlgorithm::MultiResHpss
        );
    if use_multires {
        if sample_rate_hz >= SR_TIER_8192_MIN_HZ {
            SessionBackend::MultiResUltraSr(Box::new(StreamingMultiRes::new(
                sample_rate_hz,
                channels,
                speed,
                config,
            )))
        } else if sample_rate_hz >= SR_TIER_4096_MIN_HZ {
            SessionBackend::MultiResHiSr(Box::new(StreamingMultiRes::new(
                sample_rate_hz,
                channels,
                speed,
                config,
            )))
        } else if sample_rate_hz >= SR_TIER_2048_MIN_HZ {
            SessionBackend::MultiResStdSr(Box::new(StreamingMultiRes::new(
                sample_rate_hz,
                channels,
                speed,
                config,
            )))
        } else {
            SessionBackend::MultiResLowSr(Box::new(StreamingMultiRes::new(
                sample_rate_hz,
                channels,
                speed,
                config,
            )))
        }
    } else if sample_rate_hz >= SR_TIER_8192_MIN_HZ {
        SessionBackend::Stft8192(Box::new(StreamingStft::new(
            channels, speed, config, None, None,
        )))
    } else if sample_rate_hz >= SR_TIER_4096_MIN_HZ {
        SessionBackend::Stft4096(Box::new(StreamingStft::new(
            channels, speed, config, None, None,
        )))
    } else if sample_rate_hz >= SR_TIER_2048_MIN_HZ {
        SessionBackend::Stft2048(Box::new(StreamingStft::new(
            channels, speed, config, None, None,
        )))
    } else {
        SessionBackend::Stft1024(Box::new(StreamingStft::new(
            channels, speed, config, None, None,
        )))
    }
}

/// Stateful, zero-seam multi-channel audio time-stretching session supporting incremental chunked
/// pushes (`f32` or `i16` PCM16) and dynamic `set_speed` updates with bounded memory.
#[derive(Debug)]
pub struct OfflineStretchSession {
    channels: usize,
    backend: SessionBackend,
    dither_rng: u32,
}

impl OfflineStretchSession {
    /// Creates a new streaming time-stretch session for `sample_rate_hz` (`8..=192 kHz`),
    /// `channels` (`1..=8`), and initial playback `speed` (`0.25..=4.0`).
    ///
    /// # Errors
    ///
    /// Returns a descriptive error string if `sample_rate_hz`, `channels`, or `speed` are invalid.
    pub fn new(
        sample_rate_hz: u32,
        channels: usize,
        speed: f64,
        config: OfflineStretchConfig,
    ) -> Result<Self, String> {
        validate_common_stretch_args(0, sample_rate_hz, channels, speed)?;
        let backend = if !config_has_pitch_shift(config)
            && (speed - DEFAULT_PLAYBACK_SPEED).abs() <= IDENTITY_SPEED_EPSILON
        {
            SessionBackend::Identity {
                sample_rate_hz,
                channels,
                config,
            }
        } else {
            build_active_backend(sample_rate_hz, channels, speed, config)
        };
        Ok(Self {
            channels,
            backend,
            dither_rng: SESSION_DITHER_SEED,
        })
    }

    /// Dynamically updates playback speed (`0.25..=4.0`) for subsequent STFT frames.
    ///
    /// Lazily promotes an initial unity-speed (`1.0×`) bypass session into an active stretcher if
    /// `speed` leaves the identity band.
    ///
    /// # Errors
    ///
    /// Returns an error string if `speed` is non-finite or outside `[0.25, 4.0]`.
    pub fn set_speed(&mut self, speed: f64) -> Result<(), String> {
        if !speed.is_finite() || !(MIN_PLAYBACK_SPEED..=MAX_PLAYBACK_SPEED).contains(&speed) {
            return Err(format!(
                "audio playback speed must be in {MIN_PLAYBACK_SPEED}..={MAX_PLAYBACK_SPEED}, got {speed}"
            ));
        }
        if let SessionBackend::Identity {
            sample_rate_hz,
            channels,
            config,
        } = self.backend
        {
            if (speed - DEFAULT_PLAYBACK_SPEED).abs() > IDENTITY_SPEED_EPSILON {
                self.backend = build_active_backend(sample_rate_hz, channels, speed, config);
            }
            return Ok(());
        }
        match &mut self.backend {
            SessionBackend::Identity { .. } => {}
            SessionBackend::WsolaBuffered { speed: s, .. } => *s = speed,
            SessionBackend::MultiResLowSr(s) => s.set_speed(speed),
            SessionBackend::MultiResStdSr(s) => s.set_speed(speed),
            SessionBackend::MultiResHiSr(s) => s.set_speed(speed),
            SessionBackend::MultiResUltraSr(s) => s.set_speed(speed),
            SessionBackend::Stft1024(s) => s.set_speed(speed),
            SessionBackend::Stft2048(s) => s.set_speed(speed),
            SessionBackend::Stft4096(s) => s.set_speed(speed),
            SessionBackend::Stft8192(s) => s.set_speed(speed),
        }
        Ok(())
    }

    /// Pushes interleaved `f32` audio samples and returns all newly finalized stretched samples.
    ///
    /// # Errors
    ///
    /// Returns an error string if `input.len()` is not divisible by `channels`.
    pub fn push_f32(&mut self, input: &[f32]) -> Result<Vec<f32>, String> {
        if !input.len().is_multiple_of(self.channels) {
            return Err(format!(
                "interleaved audio buffer length {} is not divisible by {} channel(s)",
                input.len(),
                self.channels
            ));
        }
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        match &mut self.backend {
            SessionBackend::Identity { .. } => out.extend_from_slice(input),
            SessionBackend::WsolaBuffered { buf, .. } => buf.extend_from_slice(input),
            SessionBackend::MultiResLowSr(s) => s.push(input, &mut out),
            SessionBackend::MultiResStdSr(s) => s.push(input, &mut out),
            SessionBackend::MultiResHiSr(s) => s.push(input, &mut out),
            SessionBackend::MultiResUltraSr(s) => s.push(input, &mut out),
            SessionBackend::Stft1024(s) => s.push(input, &mut out),
            SessionBackend::Stft2048(s) => s.push(input, &mut out),
            SessionBackend::Stft4096(s) => s.push(input, &mut out),
            SessionBackend::Stft8192(s) => s.push(input, &mut out),
        }
        Ok(out)
    }

    /// Flushes remaining buffered frames with end-of-stream zero padding and returns the
    /// exact final tail of stretched `f32` samples.
    pub fn flush_f32(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        match &mut self.backend {
            SessionBackend::Identity { .. } => {}
            SessionBackend::WsolaBuffered {
                sample_rate_hz,
                channels,
                speed,
                config,
                buf,
            } => {
                if !buf.is_empty() {
                    match wsola_stretch_interleaved_f32(
                        buf,
                        *sample_rate_hz,
                        *channels,
                        *speed,
                        config.wsola,
                    ) {
                        Ok(stretched) => out = stretched,
                        Err(err) => {
                            crate::logging::error!(
                                "OfflineStretchSession WSOLA flush failed despite validated args: {err}"
                            );
                        }
                    }
                    buf.clear();
                }
            }
            SessionBackend::MultiResLowSr(s) => s.flush(&mut out),
            SessionBackend::MultiResStdSr(s) => s.flush(&mut out),
            SessionBackend::MultiResHiSr(s) => s.flush(&mut out),
            SessionBackend::MultiResUltraSr(s) => s.flush(&mut out),
            SessionBackend::Stft1024(s) => s.flush(&mut out),
            SessionBackend::Stft2048(s) => s.flush(&mut out),
            SessionBackend::Stft4096(s) => s.flush(&mut out),
            SessionBackend::Stft8192(s) => s.flush(&mut out),
        }
        out
    }

    /// Pushes interleaved signed 16-bit PCM samples and returns all newly finalized stretched PCM16
    /// samples (with continuous soft-limiting and TPDF dither across chunks).
    ///
    /// # Errors
    ///
    /// Returns an error string if `input.len()` is not divisible by `channels`.
    pub fn push_pcm16(&mut self, input: &[i16]) -> Result<Vec<i16>, String> {
        if !input.len().is_multiple_of(self.channels) {
            return Err(format!(
                "interleaved audio buffer length {} is not divisible by {} channel(s)",
                input.len(),
                self.channels
            ));
        }
        if input.is_empty() {
            return Ok(Vec::new());
        }
        if matches!(self.backend, SessionBackend::Identity { .. }) {
            return Ok(input.to_vec());
        }
        let f32_in = pcm16_to_f32_vec(input);
        let f32_out = self.push_f32(&f32_in)?;
        Ok(f32_to_pcm16_with_dither(&f32_out, &mut self.dither_rng))
    }

    /// Flushes remaining buffered frames and returns the final stretched signed 16-bit PCM tail.
    pub fn flush_pcm16(&mut self) -> Vec<i16> {
        let f32_out = self.flush_f32();
        if f32_out.is_empty() {
            return Vec::new();
        }
        f32_to_pcm16_with_dither(&f32_out, &mut self.dither_rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multires_set_speed_applies_at_same_input_frame_and_reset_restores_constant_mode() {
        let mut mr: StreamingMultiRes<RealFft4096, RealFft1024, RealFft512> =
            StreamingMultiRes::new(48_000, 1, 4.0, OfflineStretchConfig::default());
        let chunk = vec![0.0_f32; 4_100];
        let mut out = Vec::new();
        mr.push(&chunk, &mut out);
        assert!(mr.low.ana_pos < mr.high.ana_pos);

        mr.set_speed(0.25);
        assert_eq!(mr.low.speed_changes.len(), 1);
        assert_eq!(mr.high.speed_changes.len(), 1);

        let chunk2 = vec![0.0_f32; 4_096];
        mr.push(&chunk2, &mut out);
        // After passing source frame 4_100, all three bands must have switched to 0.25x
        // without the ~6,720-frame bass-vs-treble desync caused by divergent ana_pos tails.
        let mut flush_low = Vec::new();
        let mut flush_mid = Vec::new();
        let mut flush_high = Vec::new();
        let low_rem = mr.low.speed_changes.len();
        let mid_rem = mr.mid.speed_changes.len();
        let high_rem = mr.high.speed_changes.len();
        assert_eq!((low_rem, mid_rem, high_rem), (0, 0, 0));
        assert!((mr.low.speed - 0.25).abs() < 1.0e-12);
        assert!((mr.mid.speed - 0.25).abs() < 1.0e-12);
        assert!((mr.high.speed - 0.25).abs() < 1.0e-12);

        // Compare output synthesis position projected to the same source frame 6_144.
        let project = |ana: usize, syn: usize, sp: f64| -> f64 {
            (syn as f64) + ((6_144.0 - (ana as f64)) / sp)
        };
        let p_low = project(mr.low.ana_pos, mr.low.syn_pos, mr.low.speed);
        let p_mid = project(mr.mid.ana_pos, mr.mid.syn_pos, mr.mid.speed);
        let p_high = project(mr.high.ana_pos, mr.high.syn_pos, mr.high.speed);
        assert!((p_low - p_high).abs() <= 8.0, "low={p_low} high={p_high}");
        assert!((p_mid - p_high).abs() <= 8.0, "mid={p_mid} high={p_high}");

        mr.low.flush(&mut flush_low);
        mr.mid.flush(&mut flush_mid);
        mr.high.flush(&mut flush_high);
        assert!(mr.low.is_constant_speed);
        assert!(mr.mid.is_constant_speed);
        assert!(mr.high.is_constant_speed);
        assert!((mr.low.speed - 0.25).abs() < 1.0e-12);
    }
}
