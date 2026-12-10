//! Centered sliding-window 3-way Harmonic / Percussive / Noise Separation (HPSS)
//! (`no_std + alloc`).
//!
//! Implements the soft-margin 3-way median decomposition of Driedger, Müller & Disch (`DAFx` 2014):
//! - **Harmonic (`w_h`)**: sustained horizontally across time → stretched via zero-phase PGHI.
//! - **Percussive (`w_p`)**: concentrated vertically across frequency → rendered with exact
//!   zero-phase vertical alignment and slow-motion temporal-peak focusing to suppress pre-echo
//!   and transient doubling.
//! - **Noise / Residual (`w_n = 1 - w_h - w_p`)**: diffuse broadband ambience, wind, room tone,
//!   and sibilants → synthesized with deterministic uncorrelated phase (preserving inter-channel
//!   stereo offsets) and exact incoherent OLA energy compensation.

use alloc::{collections::VecDeque, vec, vec::Vec};

/// Half-width of the 9-tap temporal and frequency median filters.
const HPSS_HALF_TAPS: usize = 4;
/// Total taps of the branchless median sorting network.
const HPSS_TAPS: usize = HPSS_HALF_TAPS * 2 + 1;
/// Maximum temporal tap stride used in slow-motion so the physical median span stays `±N` samples.
const HPSS_MAX_STRIDE: usize = 4;
/// Soft-separation margin `β` between harmonic/percussive classes and residual noise.
const HPSS_SEPARATION_BETA: f32 = 2.0;
/// Floor preventing division by zero in harmonic/percussive ratio tests.
const HPSS_RATIO_EPS: f32 = 1.0e-9;
/// Minimum local percussive-median band energy before applying slow-motion temporal focusing.
const PERC_FOCUS_ENERGY_FLOOR: f32 = 1.0e-8;
/// Maximum slow-motion focusing exponent applied to off-peak percussive copies.
const PERC_FOCUS_MAX_GAMMA: f32 = 2.5;
/// Maximum incoherent OLA noise gain (`sqrt(N / H_s)` at `4×` speed with `N/4` base hop).
const MAX_NOISE_OLA_GAIN: f32 = 4.0;
/// Mean squared value of a periodic Hann window (`3/8`).
const HANN_MEAN_SQ: f32 = 0.375;

#[inline]
const fn sort2(a: &mut [f32; HPSS_TAPS], i: usize, j: usize) {
    let x = a[i];
    let y = a[j];
    a[i] = x.min(y);
    a[j] = x.max(y);
}

/// Optimal 19-comparator branchless median-of-9 network.
#[inline]
#[must_use]
const fn median9(mut v: [f32; HPSS_TAPS]) -> f32 {
    sort2(&mut v, 1, 2);
    sort2(&mut v, 4, 5);
    sort2(&mut v, 7, 8);
    sort2(&mut v, 0, 1);
    sort2(&mut v, 3, 4);
    sort2(&mut v, 6, 7);
    sort2(&mut v, 1, 2);
    sort2(&mut v, 4, 5);
    sort2(&mut v, 7, 8);
    sort2(&mut v, 0, 3);
    sort2(&mut v, 5, 8);
    sort2(&mut v, 4, 7);
    sort2(&mut v, 3, 6);
    sort2(&mut v, 1, 4);
    sort2(&mut v, 2, 5);
    sort2(&mut v, 4, 7);
    sort2(&mut v, 4, 2);
    sort2(&mut v, 6, 4);
    sort2(&mut v, 4, 2);
    v[4]
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Computes `(w_harmonic, w_percussive, w_noise)` summing smoothly to `1.0`.
#[inline]
#[must_use]
fn classify_hpss_soft(h: f32, p: f32) -> (f32, f32, f32) {
    if h <= HPSS_RATIO_EPS && p <= HPSS_RATIO_EPS {
        return (1.0, 0.0, 0.0);
    }
    let r_h = h / (p + HPSS_RATIO_EPS);
    let r_p = p / (h + HPSS_RATIO_EPS);
    let w_h = smoothstep(1.0, HPSS_SEPARATION_BETA, r_h);
    let w_p = smoothstep(1.0, HPSS_SEPARATION_BETA, r_p);
    let w_n = (1.0 - w_h - w_p).max(0.0);
    (w_h, w_p, w_n)
}

/// Computes the temporal HPSS tap stride so slow-motion keeps a constant `±N` input span.
#[inline]
#[must_use]
pub(super) fn resolve_hpss_stride(speed: f64, fft_size: usize) -> usize {
    let raw = if speed < 1.0 && speed > 0.0 {
        libm::round(1.0 / speed) as usize
    } else {
        1
    };
    let cap = if fft_size >= 8_192 {
        2
    } else {
        HPSS_MAX_STRIDE
    };
    raw.clamp(1, cap)
}

/// Computes the exact incoherent OLA RMS compensation for fully phase-randomized stationary noise.
#[inline]
#[must_use]
pub(super) fn noise_incoherent_ola_gain(fft_size: usize, syn_hop: usize) -> f32 {
    let hop = syn_hop.max(1) as f32;
    let expected_w = HANN_MEAN_SQ * (fft_size as f32) / hop;
    libm::sqrtf((expected_w / HANN_MEAN_SQ).max(1.0)).clamp(1.0, MAX_NOISE_OLA_GAIN)
}

/// Borrowed analyzed frame passed into [`HpssDelayLine::push_frame`].
pub(super) struct HpssFrameInput<'a> {
    pub(super) cur_ana_hop: usize,
    pub(super) cur_syn_hop: usize,
    pub(super) syn_pos: usize,
    pub(super) half: usize,
    pub(super) full_joint_mag: &'a [f32],
    pub(super) ch_mag: &'a [Vec<f32>],
    pub(super) ch_phase: &'a [Vec<f32>],
}

/// One analyzed STFT frame stored in the centered HPSS sliding lookahead buffer.
#[derive(Debug, Clone)]
pub(super) struct HpssBufferedFrame {
    pub(super) cur_ana_hop: usize,
    pub(super) cur_syn_hop: usize,
    pub(super) syn_pos: usize,
    pub(super) joint_mag: Vec<f32>,
    perc_median: Vec<f32>,
    perc_energy: f32,
    pub(super) ch_mag: Vec<f32>,
    pub(super) ch_phase: Vec<f32>,
}

/// Centered sliding-window HPSS frame buffer guaranteeing bit-exact parity between streaming
/// pushes and one-shot offline processing.
#[derive(Debug, Clone)]
pub(super) struct HpssDelayLine {
    stride: usize,
    lookahead: usize,
    buf_lo: usize,
    buf_len: usize,
    active_rel_lo: usize,
    active_rel_hi: usize,
    channels: usize,
    frames: VecDeque<HpssBufferedFrame>,
    pool: Vec<HpssBufferedFrame>,
    cursor: usize,
}

impl HpssDelayLine {
    #[must_use]
    pub(super) fn new(
        channels: usize,
        buf_lo: usize,
        buf_hi: usize,
        active_lo: usize,
        active_hi: usize,
        stride: usize,
    ) -> Self {
        let safe_stride = stride.clamp(1, HPSS_MAX_STRIDE);
        let lookahead = HPSS_HALF_TAPS * safe_stride;
        let buf_len = buf_hi.saturating_sub(buf_lo) + 1;
        let cap = lookahead * 2 + 2;
        Self {
            stride: safe_stride,
            lookahead,
            buf_lo,
            buf_len,
            active_rel_lo: active_lo.saturating_sub(buf_lo),
            active_rel_hi: active_hi.saturating_sub(buf_lo).min(buf_len - 1),
            channels,
            frames: VecDeque::with_capacity(cap),
            pool: Vec::with_capacity(cap),
            cursor: 0,
        }
    }

    pub(super) fn reset(&mut self) {
        while let Some(f) = self.frames.pop_front() {
            self.pool.push(f);
        }
        self.cursor = 0;
    }

    #[inline]
    #[must_use]
    pub(super) const fn buf_lo(&self) -> usize {
        self.buf_lo
    }

    #[inline]
    #[must_use]
    pub(super) const fn buf_len(&self) -> usize {
        self.buf_len
    }

    /// Enqueues a newly analyzed frame and computes its vertical frequency-median spectrum once.
    pub(super) fn push_frame(&mut self, inp: &HpssFrameInput<'_>) {
        let buf_lo = self.buf_lo;
        let buf_len = self.buf_len;
        let ch_count = self.channels;
        let mut frame = self.pool.pop().unwrap_or_else(|| HpssBufferedFrame {
            cur_ana_hop: 0,
            cur_syn_hop: 0,
            syn_pos: 0,
            joint_mag: vec![0.0; buf_len],
            perc_median: vec![0.0; buf_len],
            perc_energy: 0.0,
            ch_mag: vec![0.0; buf_len * ch_count],
            ch_phase: vec![0.0; buf_len * ch_count],
        });
        frame.cur_ana_hop = inp.cur_ana_hop;
        frame.cur_syn_hop = inp.cur_syn_hop;
        frame.syn_pos = inp.syn_pos;
        frame
            .joint_mag
            .copy_from_slice(&inp.full_joint_mag[buf_lo..buf_lo + buf_len]);

        let mut perc_energy = 0.0_f32;
        let half_i = inp.half as isize;
        for (rel, perc_slot) in frame.perc_median.iter_mut().enumerate() {
            let k = buf_lo + rel;
            let p = if k == 0 {
                0.0
            } else {
                let mut taps = [0.0_f32; HPSS_TAPS];
                for (ti, slot) in taps.iter_mut().enumerate() {
                    let signed = (k as isize) + (ti as isize) - (HPSS_HALF_TAPS as isize);
                    let clamped = signed.clamp(1, half_i) as usize;
                    *slot = inp.full_joint_mag[clamped];
                }
                median9(taps)
            };
            *perc_slot = p;
            if rel >= self.active_rel_lo && rel <= self.active_rel_hi {
                perc_energy += p * p;
            }
        }
        frame.perc_energy = perc_energy;

        for ch in 0..ch_count {
            let dst = ch * buf_len;
            frame.ch_mag[dst..dst + buf_len]
                .copy_from_slice(&inp.ch_mag[ch][buf_lo..buf_lo + buf_len]);
            frame.ch_phase[dst..dst + buf_len]
                .copy_from_slice(&inp.ch_phase[ch][buf_lo..buf_lo + buf_len]);
        }
        self.frames.push_back(frame);
    }

    #[inline]
    #[must_use]
    pub(super) fn has_ready(&self, flushing: bool) -> bool {
        if flushing {
            self.cursor < self.frames.len()
        } else {
            self.cursor + self.lookahead < self.frames.len()
        }
    }

    /// Computes `(w_h, w_p, w_n)` and slow-motion percussive temporal-focus gain for the ready frame.
    pub(super) fn compute_ready_masks(
        &self,
        w_h_out: &mut [f32],
        w_p_out: &mut [f32],
        w_n_out: &mut [f32],
    ) -> (&HpssBufferedFrame, f32) {
        let last = self.frames.len() - 1;
        let center = self.cursor;
        let stride = self.stride as isize;
        let mut tap_indices = [0_usize; HPSS_TAPS];
        for (ti, slot) in tap_indices.iter_mut().enumerate() {
            let off = ((ti as isize) - (HPSS_HALF_TAPS as isize)) * stride;
            *slot = ((center as isize) + off).clamp(0, last as isize) as usize;
        }

        let cur = &self.frames[center];
        for (rel, &p) in cur.perc_median.iter().enumerate() {
            let k = self.buf_lo + rel;
            if k == 0 {
                w_h_out[k] = 1.0;
                w_p_out[k] = 0.0;
                w_n_out[k] = 0.0;
                continue;
            }
            let mut h_taps = [0.0_f32; HPSS_TAPS];
            for (ti, &fi) in tap_indices.iter().enumerate() {
                h_taps[ti] = self.frames[fi].joint_mag[rel];
            }
            let (wh, wp, wn) = classify_hpss_soft(median9(h_taps), p);
            w_h_out[k] = wh;
            w_p_out[k] = wp;
            w_n_out[k] = wn;
        }

        let perc_focus = if cur.cur_ana_hop > 0 && cur.cur_syn_hop > cur.cur_ana_hop {
            let span = self.stride * 2;
            let lo = center.saturating_sub(span);
            let hi = (center + span).min(last);
            let mut max_e = cur.perc_energy;
            for frame in self.frames.range(lo..=hi) {
                max_e = max_e.max(frame.perc_energy);
            }
            if max_e > PERC_FOCUS_ENERGY_FLOOR {
                let ratio = (cur.perc_energy / max_e).clamp(0.0, 1.0);
                let stretch = (cur.cur_syn_hop as f32) / (cur.cur_ana_hop as f32);
                let gamma = (stretch - 1.0).clamp(0.0, PERC_FOCUS_MAX_GAMMA);
                libm::powf(ratio, gamma)
            } else {
                1.0
            }
        } else {
            1.0
        };

        (cur, perc_focus)
    }

    pub(super) fn advance(&mut self) {
        self.cursor += 1;
        while self.cursor > self.lookahead {
            if let Some(old) = self.frames.pop_front() {
                self.pool.push(old);
            }
            self.cursor -= 1;
        }
    }
}
