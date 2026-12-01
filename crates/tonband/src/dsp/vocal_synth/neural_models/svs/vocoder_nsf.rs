//! Pure-Rust 48 kHz Neural Source-Filter HiFi-GAN (`HifiGanGenerator` + `SineGen`) vocoder.
//!
//! Synthesizes phase-locked 48 kHz studio singing waveforms from 80-band mel spectrograms and
//! continuous `f0_hz` pitch contours (`hop_size = 256`, upsample strides `[8, 4, 4, 2]`).

use alloc::{format, string::String, vec, vec::Vec};
#[cfg(not(target_arch = "wasm32"))]
use core::cell::RefCell;

use fast_rands::{Rand, StdRand};
use hashbrown::HashMap;

use super::ops::{
    Conv1dLayer, ConvTranspose1dLayer, SvsTensorView, apply_leaky_relu_slice,
    copy_leaky_relu_slice, sample_standard_normal,
};

/// Native neural vocoder sample rate (`48,000 Hz`).
pub const SVS_VOCODER_SR_HZ: f32 = 48_000.0;
/// Mel-frame hop size in 48 kHz audio samples (`256` samples ≈ `5.333 ms`).
pub const SVS_HOP_SAMPLES: usize = 256;
/// Number of harmonic sine partials synthesized in `SineGen` (`fundamental + 8 overtones`).
const NUM_SINE_HARMONICS: usize = 9;
/// Sine amplitude matching `SineGen(sine_amp = 0.1)`.
const SINE_AMP: f32 = 0.1;
/// Standard deviation of additive harmonic excitation noise (`noise_std = 0.003`).
const SINE_NOISE_STD: f32 = 0.003;
/// Standard deviation of unvoiced excitation noise (`0.1 / 3.0`).
const UNVOICED_NOISE_STD: f32 = 0.1 / 3.0;
/// Minimum frequency (Hz) treated as voiced by `SineGen`.
const VOICED_F0_FLOOR_HZ: f32 = 10.0;
/// `LeakyReLU` negative slope inside upsample and `ResBlock1` stages (`LRELU_SLOPE = 0.1`).
const RESBLOCK_LRELU_SLOPE: f32 = 0.1;
/// `PyTorch` default `F.leaky_relu(x)` negative slope (`0.01`) applied right before `conv_post`.
const POST_LRELU_SLOPE: f32 = 0.01;
/// `ResBlock1` kernel sizes (`[3, 7, 11]`).
const RESBLOCK_KERNELS: [usize; 3] = [3, 7, 11];
/// `ResBlock1` dilation schedule (`[1, 3, 5]`).
const RESBLOCK_DILATIONS: [usize; 3] = [1, 3, 5];
/// Reciprocal of `RESBLOCK_KERNELS.len()` for averaging the 3 parallel `ResBlock1` outputs.
const INV_NUM_RESBLOCK_KERNELS: f32 = 1.0 / (RESBLOCK_KERNELS.len() as f32);
/// Per-vector high-water cap (`12M` floats = `48 MiB`) retained in thread-local vocoder scratch.
const MAX_RETAINED_SCRATCH_FLOATS: usize = 12 * 1024 * 1024;

#[derive(Default)]
struct VocoderStageScratch {
    x_cur: Vec<f32>,
    x_up: Vec<f32>,
    x_src: Vec<f32>,
    rb_acc: Vec<f32>,
    rb_out: Vec<f32>,
    rb_s1: Vec<f32>,
    rb_s2: Vec<f32>,
}

impl VocoderStageScratch {
    #[cfg(not(target_arch = "wasm32"))]
    const fn new() -> Self {
        Self {
            x_cur: Vec::new(),
            x_up: Vec::new(),
            x_src: Vec::new(),
            rb_acc: Vec::new(),
            rb_out: Vec::new(),
            rb_s1: Vec::new(),
            rb_s2: Vec::new(),
        }
    }

    fn trim_oversized(&mut self) {
        for buf in [
            &mut self.x_cur,
            &mut self.x_up,
            &mut self.x_src,
            &mut self.rb_acc,
            &mut self.rb_out,
            &mut self.rb_s1,
            &mut self.rb_s2,
        ] {
            if buf.capacity() > MAX_RETAINED_SCRATCH_FLOATS {
                buf.clear();
                buf.shrink_to_fit();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
std::thread_local! {
    static VOCODER_STAGE_SCRATCH: RefCell<VocoderStageScratch> =
        const { RefCell::new(VocoderStageScratch::new()) };
}

/// One dilated residual sub-stack (`ResBlock1`) with 3 dilated + 3 undilated `Conv1d` layers.
#[derive(Debug, Clone)]
struct ResBlock1Weights {
    kernel_size: usize,
    convs1: [Conv1dLayer; 3],
    convs2: [Conv1dLayer; 3],
}

impl ResBlock1Weights {
    #[must_use]
    fn load(
        tensors: &HashMap<String, SvsTensorView<'_>>,
        block_idx: usize,
        kernel_size: usize,
    ) -> Option<Self> {
        let load_c = |branch: &str, d_idx: usize| -> Option<Conv1dLayer> {
            let prefix = format!("hg.resblocks.{block_idx}.{branch}.{d_idx}");
            Conv1dLayer::from_tensors(
                tensors.get(&format!("{prefix}.weight"))?,
                Some(tensors.get(&format!("{prefix}.bias"))?),
            )
        };
        Some(Self {
            kernel_size,
            convs1: [
                load_c("convs1", 0)?,
                load_c("convs1", 1)?,
                load_c("convs1", 2)?,
            ],
            convs2: [
                load_c("convs2", 0)?,
                load_c("convs2", 1)?,
                load_c("convs2", 2)?,
            ],
        })
    }

    fn forward_into_pool(
        &self,
        x_in: &[f32],
        t_len: usize,
        accumulate_into_out: bool,
        out_pool: &mut Vec<f32>,
        branch_pool: &mut Vec<f32>,
        (scratch_a, scratch_b): (&mut Vec<f32>, &mut Vec<f32>),
    ) {
        let n = x_in.len();
        if out_pool.len() < n {
            out_pool.resize(n, 0.0);
        }
        let pad_undilated = (self.kernel_size - 1) / 2;
        if !accumulate_into_out {
            out_pool[..n].copy_from_slice(x_in);
            for (d_idx, &dil) in RESBLOCK_DILATIONS.iter().enumerate() {
                let pad_dil = (self.kernel_size * dil - dil) / 2;
                copy_leaky_relu_into_pool(&out_pool[..n], scratch_a, RESBLOCK_LRELU_SLOPE);
                let t1 = self.convs1[d_idx].forward_into_pool(
                    &scratch_a[..n],
                    t_len,
                    (1, pad_dil, dil),
                    Some(RESBLOCK_LRELU_SLOPE),
                    scratch_b,
                );
                debug_assert_eq!(t1, t_len);
                let t2 = self.convs2[d_idx].forward_accumulate_slice(
                    &scratch_b[..n],
                    t_len,
                    (1, pad_undilated, 1),
                    &mut out_pool[..n],
                );
                debug_assert_eq!(t2, t_len);
            }
            return;
        }

        // Keep this branch's running `y` isolated in `branch_pool` across `d_idx = 0..3`, then
        // fuse the final `d_idx == 2` residual + `convs2[2]` accumulation directly into `out_pool`.
        if branch_pool.len() < n {
            branch_pool.resize(n, 0.0);
        }
        branch_pool[..n].copy_from_slice(x_in);
        let last_d = RESBLOCK_DILATIONS.len() - 1;
        for (d_idx, &dil) in RESBLOCK_DILATIONS.iter().enumerate() {
            let pad_dil = (self.kernel_size * dil - dil) / 2;
            copy_leaky_relu_into_pool(&branch_pool[..n], scratch_a, RESBLOCK_LRELU_SLOPE);
            let t1 = self.convs1[d_idx].forward_into_pool(
                &scratch_a[..n],
                t_len,
                (1, pad_dil, dil),
                Some(RESBLOCK_LRELU_SLOPE),
                scratch_b,
            );
            debug_assert_eq!(t1, t_len);
            let dst_slice = if d_idx == last_d {
                for (acc, &yv) in out_pool[..n].iter_mut().zip(&branch_pool[..n]) {
                    *acc += yv;
                }
                &mut out_pool[..n]
            } else {
                &mut branch_pool[..n]
            };
            let t2 = self.convs2[d_idx].forward_accumulate_slice(
                &scratch_b[..n],
                t_len,
                (1, pad_undilated, 1),
                dst_slice,
            );
            debug_assert_eq!(t2, t_len);
        }
    }
}

/// Pre-loaded, pre-transposed 48 kHz `HifiGanGenerator` neural source-filter vocoder.
#[derive(Debug, Clone)]
pub struct HifiGanNsfVocoder {
    source_weights: [f32; NUM_SINE_HARMONICS],
    source_noise_l2: f32,
    source_bias: f32,
    conv_pre: Conv1dLayer,
    ups: [ConvTranspose1dLayer; 4],
    noise_convs: [Conv1dLayer; 4],
    resblocks: Vec<ResBlock1Weights>,
    conv_post: Conv1dLayer,
}

impl HifiGanNsfVocoder {
    /// Loads and pre-transposes all `hg.*` vocoder tensors from zero-copy `tensors`.
    #[must_use]
    pub fn load(tensors: &HashMap<String, SvsTensorView<'_>>) -> Option<Self> {
        let src_w = tensors.get("hg.m_source.l_linear.weight")?;
        let src_b = tensors.get("hg.m_source.l_linear.bias")?;
        if src_w.len() != NUM_SINE_HARMONICS || src_b.len() != 1 {
            return None;
        }
        let mut source_weights = [0.0_f32; NUM_SINE_HARMONICS];
        for (idx, dst) in source_weights.iter_mut().enumerate() {
            *dst = src_w.read_f32(idx);
        }
        let source_noise_l2 = libm::sqrtf(source_weights.iter().map(|&w| w * w).sum::<f32>());
        let source_bias = src_b.read_f32(0);

        let conv_pre = Conv1dLayer::from_tensors(
            tensors.get("hg.conv_pre.weight")?,
            Some(tensors.get("hg.conv_pre.bias")?),
        )?;

        let load_up = |idx: usize| -> Option<ConvTranspose1dLayer> {
            ConvTranspose1dLayer::from_tensors(
                tensors.get(&format!("hg.ups.{idx}.weight"))?,
                tensors.get(&format!("hg.ups.{idx}.bias"))?,
            )
        };
        let load_nc = |idx: usize| -> Option<Conv1dLayer> {
            Conv1dLayer::from_tensors(
                tensors.get(&format!("hg.noise_convs.{idx}.weight"))?,
                Some(tensors.get(&format!("hg.noise_convs.{idx}.bias"))?),
            )
        };
        let ups = [load_up(0)?, load_up(1)?, load_up(2)?, load_up(3)?];
        let noise_convs = [load_nc(0)?, load_nc(1)?, load_nc(2)?, load_nc(3)?];
        if conv_pre.c_in != 80 || conv_pre.c_out != ups[0].c_in {
            return None;
        }
        for stage in 0..4 {
            if ups[stage].c_out != noise_convs[stage].c_out || noise_convs[stage].c_in != 1 {
                return None;
            }
            if stage + 1 < 4 && ups[stage].c_out != ups[stage + 1].c_in {
                return None;
            }
        }

        let mut resblocks = Vec::with_capacity(12);
        for (stage, up) in ups.iter().enumerate() {
            for (k_idx, &k_size) in RESBLOCK_KERNELS.iter().enumerate() {
                let rb = ResBlock1Weights::load(tensors, stage * 3 + k_idx, k_size)?;
                let valid = rb
                    .convs1
                    .iter()
                    .chain(&rb.convs2)
                    .all(|c| c.c_in == up.c_out && c.c_out == up.c_out && c.k_size == k_size);
                if !valid {
                    return None;
                }
                resblocks.push(rb);
            }
        }

        let conv_post = Conv1dLayer::from_tensors(
            tensors.get("hg.conv_post.weight")?,
            Some(tensors.get("hg.conv_post.bias")?),
        )?;
        if conv_post.c_in != ups[3].c_out || conv_post.c_out != 1 {
            return None;
        }

        Some(Self {
            source_weights,
            source_noise_l2,
            source_bias,
            conv_pre,
            ups,
            noise_convs,
            resblocks,
            conv_post,
        })
    }

    /// Synthesizes a 48 kHz mono waveform of length `t_mel * SVS_HOP_SAMPLES` from `mel_tc` (`[t_mel, 80]`)
    /// and `f0_hz` (`[t_mel]`).
    #[must_use]
    pub fn synthesize_48k(
        &self,
        mel_tc: &[f32],
        f0_hz: &[f32],
        t_mel: usize,
        rng: &mut StdRand,
    ) -> Vec<f32> {
        if t_mel == 0 || f0_hz.len() < t_mel || mel_tc.len() < t_mel.saturating_mul(80) {
            return Vec::new();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            VOCODER_STAGE_SCRATCH.with(|cell| match cell.try_borrow_mut() {
                Ok(mut sc) => self.synthesize_48k_with_scratch(mel_tc, f0_hz, t_mel, rng, &mut sc),
                Err(err) => {
                    crate::logging::debug!(
                        "SVS thread-local vocoder scratch busy ({err}); using fresh scratch"
                    );
                    let mut fallback = VocoderStageScratch::default();
                    self.synthesize_48k_with_scratch(mel_tc, f0_hz, t_mel, rng, &mut fallback)
                }
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut sc = VocoderStageScratch::default();
            self.synthesize_48k_with_scratch(mel_tc, f0_hz, t_mel, rng, &mut sc)
        }
    }

    fn synthesize_48k_with_scratch(
        &self,
        mel_tc: &[f32],
        f0_hz: &[f32],
        t_mel: usize,
        rng: &mut StdRand,
        sc: &mut VocoderStageScratch,
    ) -> Vec<f32> {
        let har_source = self.synthesize_harmonic_source(f0_hz, t_mel, rng);
        let mut t_cur =
            self.conv_pre
                .forward_into_pool(mel_tc, t_mel, (1, 3, 1), None, &mut sc.x_cur);
        let mut x_len = t_cur * self.conv_pre.c_out;

        for stage in 0..4 {
            apply_leaky_relu_slice(&mut sc.x_cur[..x_len], RESBLOCK_LRELU_SLOPE);
            let up_k = self.ups[stage].k_size;
            let u_stride = (up_k / 2).max(1);
            let u_pad = (up_k - u_stride) / 2;
            let t_up = self.ups[stage].forward_into_pool(
                &sc.x_cur[..x_len],
                t_cur,
                u_stride,
                u_pad,
                &mut sc.x_up,
            );
            core::mem::swap(&mut sc.x_cur, &mut sc.x_up);
            t_cur = t_up;
            let ch = self.ups[stage].c_out;
            x_len = t_cur * ch;

            let nk = self.noise_convs[stage].k_size;
            let (n_stride, n_pad) = if nk > 1 {
                let ns = nk / 2;
                (ns, ns / 2)
            } else {
                (1, 0)
            };
            let t_src = self.noise_convs[stage].forward_into_pool(
                &har_source,
                har_source.len(),
                (n_stride, n_pad, 1),
                None,
                &mut sc.x_src,
            );
            let merge_len = t_cur.min(t_src) * ch;
            for (dst, &s) in sc.x_cur[..merge_len].iter_mut().zip(&sc.x_src[..merge_len]) {
                *dst += s;
            }

            // Initialize `rb_acc` on `k_idx == 0` and fuse final `convs2[2]` add on `k_idx == 1, 2`.
            for k_idx in 0..RESBLOCK_KERNELS.len() {
                self.resblocks[stage * 3 + k_idx].forward_into_pool(
                    &sc.x_cur[..x_len],
                    t_cur,
                    k_idx > 0,
                    &mut sc.rb_acc,
                    &mut sc.rb_out,
                    (&mut sc.rb_s1, &mut sc.rb_s2),
                );
            }
            for (dst, &acc) in sc.x_cur[..x_len].iter_mut().zip(&sc.rb_acc[..x_len]) {
                *dst = acc * INV_NUM_RESBLOCK_KERNELS;
            }
        }

        apply_leaky_relu_slice(&mut sc.x_cur[..x_len], POST_LRELU_SLOPE);
        let (mut wav, _) = self.conv_post.forward(&sc.x_cur[..x_len], t_cur, 1, 3, 1);
        for s in &mut wav {
            *s = libm::tanhf(*s);
        }
        cancel_ups0_clock_pedestal_32(&mut wav);
        sc.trim_oversized();
        wav
    }

    fn synthesize_harmonic_source(
        &self,
        f0_hz: &[f32],
        t_mel: usize,
        rng: &mut StdRand,
    ) -> Vec<f32> {
        const MAX_SVS_HARMONIC_NYQUIST_FRAC: f32 = 0.475;
        let nyq_hz = f64::from(MAX_SVS_HARMONIC_NYQUIST_FRAC * SVS_VOCODER_SR_HZ);
        let n_wav = t_mel * SVS_HOP_SAMPLES;
        let mut phases = [0.0_f64; NUM_SINE_HARMONICS];
        for p in phases.iter_mut().skip(1) {
            *p = rng.next_float();
        }
        let inv_sr = 1.0 / f64::from(SVS_VOCODER_SR_HZ);
        let inv_hop = 1.0 / (SVS_HOP_SAMPLES as f64);
        let mut har_source = Vec::with_capacity(n_wav);
        let is_voiced_finite = |f: f32| f.is_finite() && f > VOICED_F0_FLOOR_HZ;
        // C^1-continuous quadratic B-spline voiced F0 upsampling (`f0(0) = midpoint(f[i-1], f[i])`,
        // `f0(1) = midpoint(f[i], f[i+1])`, matching both value and slope across hop boundaries
        // with zero 187.5/375/1500 Hz slope-kink FM sidebands and exact binary voicing at edges).
        for fi in 0..t_mel {
            let raw_cur = f0_hz[fi];
            let voiced = is_voiced_finite(raw_cur);
            let f0_cur = if voiced { f64::from(raw_cur) } else { 0.0 };
            let f0_left = if voiced && fi > 0 && is_voiced_finite(f0_hz[fi - 1]) {
                f64::midpoint(f64::from(f0_hz[fi - 1]), f0_cur)
            } else {
                f0_cur
            };
            let f0_right = if voiced && fi + 1 < t_mel && is_voiced_finite(f0_hz[fi + 1]) {
                f64::midpoint(f0_cur, f64::from(f0_hz[fi + 1]))
            } else {
                f0_cur
            };
            let c1 = 2.0 * (f0_cur - f0_left);
            let c2 = f0_left - 2.0 * f0_cur + f0_right;
            let eff_noise_std = (if voiced {
                SINE_NOISE_STD
            } else {
                UNVOICED_NOISE_STD
            }) * self.source_noise_l2;
            for sub in 0..SVS_HOP_SAMPLES {
                let mut lin_acc =
                    sample_standard_normal(rng).mul_add(eff_noise_std, self.source_bias);
                if voiced {
                    let u = ((sub as f64) + 0.5) * inv_hop;
                    let f0 = u.mul_add(u.mul_add(c2, c1), f0_left);
                    for (h_idx, ph) in phases.iter_mut().enumerate() {
                        let freq = f0 * ((h_idx + 1) as f64);
                        if freq < nyq_hz {
                            *ph = (*ph + freq * inv_sr).fract();
                            let sine_term = SINE_AMP * sin_unit_phase_f32(*ph as f32);
                            lin_acc = sine_term.mul_add(self.source_weights[h_idx], lin_acc);
                        }
                    }
                }
                har_source.push(libm::tanhf(lin_acc));
            }
        }
        har_source
    }
}

/// Evaluates `sin(2 * pi * ph)` for unit phase `ph in [0.0, 1.0)` via quadrant symmetry and a
/// degree-9 Cephes minimax polynomial (`< 2.5e-7` absolute error across `[0.0, 1.0)`).
#[inline(always)]
fn sin_unit_phase_f32(ph: f32) -> f32 {
    const SIN_C3: f32 = -1.666_665_7e-1;
    const SIN_C5: f32 = 8.333_025e-3;
    const SIN_C7: f32 = -1.980_741_8e-4;
    const SIN_C9: f32 = 2.601_903e-6;
    if !ph.is_finite() {
        return 0.0;
    }
    let p = ph - libm::floorf(ph);
    let w = if p < 0.25 {
        p
    } else if p < 0.75 {
        0.5 - p
    } else {
        p - 1.0
    };
    let x = core::f32::consts::TAU * w;
    let x2 = x * x;
    let poly = x2.mul_add(
        x2.mul_add(x2.mul_add(x2.mul_add(SIN_C9, SIN_C7), SIN_C5), SIN_C3),
        1.0,
    );
    x * poly
}

#[inline]
fn copy_leaky_relu_into_pool(src: &[f32], dst_pool: &mut Vec<f32>, neg_slope: f32) {
    let n = src.len();
    if dst_pool.len() < n {
        dst_pool.resize(n, 0.0);
    }
    copy_leaky_relu_slice(src, &mut dst_pool[..n], neg_slope);
}

/// Cancels the deterministic `48 kHz / 32 = 1,500.0 Hz` (`ups[0]` frame-clock) polyphase
/// transpose-convolution pedestal (`<= -48 dBFS` cap) without disturbing musical harmonics.
fn cancel_ups0_clock_pedestal_32(wav: &mut [f32]) {
    const CLOCK_PERIOD: usize = 32;
    const CLOCK_MASK: usize = CLOCK_PERIOD - 1;
    const MIN_PEDESTAL_SAMPLES: usize = 512;
    const MAX_PEDESTAL_AMP: f32 = 0.004;
    let n_aligned = wav.len() & !CLOCK_MASK;
    if n_aligned < MIN_PEDESTAL_SAMPLES {
        return;
    }
    let mut lut_cos = [0.0_f32; CLOCK_PERIOD];
    let mut lut_sin = [0.0_f32; CLOCK_PERIOD];
    for r in 0..CLOCK_PERIOD {
        let ph = (r as f32) * (1.0 / (CLOCK_PERIOD as f32));
        lut_sin[r] = sin_unit_phase_f32(ph);
        lut_cos[r] = sin_unit_phase_f32(ph + 0.25);
    }
    let mut acc_c = 0.0_f64;
    let mut acc_s = 0.0_f64;
    for (i, &x) in wav[..n_aligned].iter().enumerate() {
        let r = i & CLOCK_MASK;
        acc_c += f64::from(x) * f64::from(lut_cos[r]);
        acc_s += f64::from(x) * f64::from(lut_sin[r]);
    }
    let scale = 2.0 / (n_aligned as f64);
    let mut amp_c = (acc_c * scale) as f32;
    let mut amp_s = (acc_s * scale) as f32;
    let mag = libm::hypotf(amp_c, amp_s);
    if mag <= 1.0e-7 {
        return;
    }
    if mag > MAX_PEDESTAL_AMP {
        let clamp_ratio = MAX_PEDESTAL_AMP / mag;
        amp_c *= clamp_ratio;
        amp_s *= clamp_ratio;
    }
    for (i, slot) in wav.iter_mut().enumerate() {
        let r = i & CLOCK_MASK;
        *slot -= amp_c.mul_add(lut_cos[r], amp_s * lut_sin[r]);
    }
}

/// Resamples a 48 kHz mono slice onto `dst_len` frames via Catmull-Rom cubic interpolation,
/// smoothly tapering to zero if `dst_len` slightly overhangs the rounded 48 kHz sub-phrase length.
#[must_use]
pub fn resample_cubic_to_length(src: &[f32], src_sr: f32, dst_sr: f32, dst_len: usize) -> Vec<f32> {
    const SHORTFALL_TAPER_SAMPLES: f32 = 32.0;
    if src.is_empty() || dst_len == 0 || !src_sr.is_finite() || !dst_sr.is_finite() || src_sr <= 0.0
    {
        return vec![0.0_f32; dst_len];
    }
    let ratio = f64::from(src_sr) / f64::from(dst_sr.max(8_000.0));
    let last = src.len() - 1;
    let last_f64 = last as f64;
    let mut out = Vec::with_capacity(dst_len);
    for i in 0..dst_len {
        let pos = (i as f64) * ratio;
        if pos >= last_f64 {
            let over = (pos - last_f64) as f32;
            let taper = if over >= SHORTFALL_TAPER_SAMPLES {
                0.0
            } else {
                f32::midpoint(
                    1.0,
                    libm::cosf(core::f32::consts::PI * over / SHORTFALL_TAPER_SAMPLES),
                )
            };
            out.push(src[last] * taper);
            continue;
        }
        let idx = (pos as usize).min(last);
        let t = (pos - (idx as f64)).clamp(0.0, 1.0) as f32;
        let p0 = src[idx.saturating_sub(1)];
        let p1 = src[idx];
        let p2 = src[(idx + 1).min(last)];
        let p3 = src[(idx + 2).min(last)];
        let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let a2 = -0.5 * p0 + 0.5 * p2;
        out.push(((a0 * t + a1) * t + a2) * t + p1);
    }
    out
}

/// Minimum MIDI note (`C2 = 36`, `65.4 Hz`) in `TechSinger`'s trained `note_encoder` range.
pub const MIN_TRAINED_SVS_MIDI: i32 = 36;
/// Maximum MIDI note (`A5 = 81`, `880.0 Hz`) within `TechSinger`'s trained `note_encoder` and `< 900 Hz` `pitch_embed` range.
pub const MAX_TRAINED_SVS_MIDI: i32 = 81;
/// Zero-crossing frequency (`Hz`) above which local frames bypass formant time-warping to keep sibilants crisp.
const SIBILANT_UNVOICED_ZCR_HZ: f32 = 4_200.0;
/// Minimum overlap-add weight (`0.25`) for full normalized grain output before smooth dry crossfade.
const MIN_WEIGHT_ACC_FULL: f32 = 0.25;
/// 1-pole coefficient at `48 kHz` (`~1.55 kHz` 2-pole `-3 dB` corner) separating vowel `F1/low-F2` body from upper `F2/F3/F4` formants.
const ALPHA_SPLIT_48K: f32 = 0.25;
/// Semitone range normalizing `clean_shift` into `[-1.0, 1.0]` for chest/formant spectral tilt.
const FORMANT_TILT_SEMITONE_SPAN: f32 = 5.0;
/// Positive-tilt headroom attenuation coefficient preventing high-band clipping.
const FORMANT_TILT_HEADROOM_COEFF: f32 = 0.28;
/// Chest-band (`< 1.55 kHz`) gain slope across normalized formant shift.
const FORMANT_TILT_LOW_COEFF: f32 = 0.64;
/// Formant-band (`> 1.55 kHz`) gain slope across normalized formant shift.
const FORMANT_TILT_HIGH_COEFF: f32 = 1.32;
/// Smooth 1-pole voicing-gate slew (`~3 ms` at `48 kHz`) bypassing spectral tilt on unvoiced frames.
const VOICED_TILT_GATE_ALPHA_48K: f32 = 0.007;

/// Folds extreme bass (`< C2`) or operatic soprano (`> A5`) MIDI notes by whole octaves into
/// `[36, 81]` for clean `TechSinger` + `HifiGAN_NSF` synthesis, returning `(synth_midi, post_pitch_shift_st)`.
#[must_use]
pub const fn fold_midi_into_trained_svs_range(midi: u8) -> (u8, f32) {
    let m = midi as i32;
    if m > MAX_TRAINED_SVS_MIDI {
        let octs = (m - MAX_TRAINED_SVS_MIDI + 11) / 12;
        let folded = if m - 12 * octs < MIN_TRAINED_SVS_MIDI {
            MIN_TRAINED_SVS_MIDI
        } else {
            m - 12 * octs
        };
        (folded as u8, (m - folded) as f32)
    } else if m > 0 && m < MIN_TRAINED_SVS_MIDI {
        let octs = (MIN_TRAINED_SVS_MIDI - m + 11) / 12;
        let folded = if m + 12 * octs > MAX_TRAINED_SVS_MIDI {
            MAX_TRAINED_SVS_MIDI
        } else {
            m + 12 * octs
        };
        (folded as u8, (m - folded) as f32)
    } else {
        (midi, 0.0)
    }
}

/// Pitch-synchronous epoch-anchored pitch & vocal-tract formant shifter at `48 kHz`.
///
/// Preserves exact syllable timing, natural human vocal-tract formants on octave-folded
/// operatic notes (`> A5`), and unvoiced sibilant clarity.
#[must_use]
pub fn warp_svs_formants_48k(
    pcm: &[f32],
    sub_notes: &[crate::dsp::vocal_synth::SungSyllableNote],
    shift_semitones: f32,
) -> Vec<f32> {
    warp_svs_formants_48k_with_f0(pcm, sub_notes, shift_semitones, None)
}

/// Internal variant of [`warp_svs_formants_48k`] accepting the continuous post-`ReflowF0`
/// `(f0_hz_frames, raw_midi_frames)` contours (`[t_active]`, hop = `SVS_HOP_SAMPLES`) so PSOLA
/// windows track exact instantaneous vibrato/portamento periods and pre-beat acoustic note owners.
#[must_use]
pub(super) fn warp_svs_formants_48k_with_f0(
    pcm: &[f32],
    sub_notes: &[crate::dsp::vocal_synth::SungSyllableNote],
    shift_semitones: f32,
    f0_and_midi_frames: Option<(&[f32], &[u8])>,
) -> Vec<f32> {
    let (f0_hz_frames, raw_midi_frames) = match f0_and_midi_frames {
        Some((f0s, midis)) => (Some(f0s), Some(midis)),
        None => (None, None),
    };
    let n = pcm.len();
    let clean_shift = if shift_semitones.is_finite() {
        shift_semitones.clamp(-12.0, 12.0)
    } else {
        0.0
    };
    let has_pitch_fold = sub_notes
        .iter()
        .any(|nt| fold_midi_into_trained_svs_range(nt.midi_note).1.abs() > 0.05);
    if n < 256 || (clean_shift.abs() <= 0.05 && !has_pitch_fold) || sub_notes.is_empty() {
        return pcm.to_vec();
    }
    let formant_ratio = crate::fast_math::semitone_ratio(clean_shift);
    let t0_phrase = sub_notes[0].start_sec;
    let last_idx = n - 1;
    let mut out = vec![0.0_f32; n];
    let mut weight_acc = vec![0.0_f32; n];

    let mut dst_center_f = 0.0_f32;
    let mut last_voiced_peak: Option<usize> = None;
    while (dst_center_f as usize) < n {
        let c_nom = (dst_center_f as usize).min(last_idx);
        let rel_sec = dst_center_f / SVS_VOCODER_SR_HZ;
        let frame_midi_opt = raw_midi_frames.and_then(|midis| {
            if midis.is_empty() {
                None
            } else {
                let fi = (c_nom / SVS_HOP_SAMPLES).min(midis.len() - 1);
                (midis[fi] > 0).then_some(midis[fi])
            }
        });
        let raw_midi = frame_midi_opt.unwrap_or_else(|| {
            sub_notes
                .iter()
                .enumerate()
                .find(|&(idx, nt)| {
                    let s = (nt.start_sec - t0_phrase).max(0.0);
                    let end = sub_notes
                        .get(idx + 1)
                        .map_or(s + nt.duration_sec + 0.02, |next_nt| {
                            (next_nt.start_sec - t0_phrase).max(s)
                        });
                    rel_sec >= s && rel_sec < end
                })
                .map_or_else(
                    || sub_notes.last().map_or(60, |nt| nt.midi_note),
                    |(_, nt)| nt.midi_note,
                )
        });
        let (synth_midi, pitch_fold_st) = fold_midi_into_trained_svs_range(raw_midi);
        let score_f0_src =
            (440.0 * libm::powf(2.0, (f32::from(synth_midi) - 69.0) / 12.0)).clamp(60.0, 900.0);
        let frame_f0_opt = f0_hz_frames.and_then(|frames| {
            if frames.is_empty() {
                None
            } else {
                let fi = (c_nom / SVS_HOP_SAMPLES).min(frames.len() - 1);
                Some(frames[fi])
            }
        });
        let known_unvoiced = frame_f0_opt.is_some_and(|f| f <= VOICED_F0_FLOOR_HZ);
        let f0_src = match frame_f0_opt {
            Some(f) if f > VOICED_F0_FLOOR_HZ => f.clamp(60.0, 900.0),
            _ => score_f0_src,
        };
        let period_src = (SVS_VOCODER_SR_HZ / f0_src).clamp(48.0, 800.0);
        let is_pitch_folded = pitch_fold_st.abs() > 0.05 && !known_unvoiced;
        let pitch_ratio = if is_pitch_folded {
            crate::fast_math::semitone_ratio(pitch_fold_st.clamp(-24.0, 36.0))
        } else {
            1.0
        };
        let period_dst = (period_src / pitch_ratio).clamp(10.0, 800.0);

        let rad = ((0.46 * period_src) as usize).max(4);
        let mut s_lo = c_nom.saturating_sub(rad);
        let mut s_hi = (c_nom + rad).min(last_idx);

        let local_formant = if known_unvoiced {
            1.0
        } else {
            let mut zc = 0_usize;
            for i in (s_lo + 1)..=s_hi {
                if (pcm[i] >= 0.0) != (pcm[i - 1] >= 0.0) {
                    zc += 1;
                }
            }
            let zcr_hz = (zc as f32) * 0.5 * SVS_VOCODER_SR_HZ / ((s_hi - s_lo).max(1) as f32);
            if zcr_hz >= SIBILANT_UNVOICED_ZCR_HZ {
                1.0
            } else {
                formant_ratio
            }
        };

        let is_unwarped_frame = known_unvoiced || (local_formant - 1.0).abs() <= 1.0e-5;
        let mut peak_idx = c_nom;
        if is_unwarped_frame && !is_pitch_folded {
            last_voiced_peak = None;
        } else if !known_unvoiced {
            if let Some(prev_pk) = last_voiced_peak {
                let min_adv = ((0.65 * period_src) as usize).max(1);
                let max_adv = ((1.35 * period_src) as usize).max(min_adv + 1);
                s_lo = s_lo.max(prev_pk.saturating_add(min_adv)).min(last_idx);
                s_hi = s_hi.min(prev_pk.saturating_add(max_adv)).min(last_idx);
            }
            if s_lo <= s_hi {
                let mut peak_val = f32::NEG_INFINITY;
                for (idx, &v) in pcm.iter().enumerate().take(s_hi + 1).skip(s_lo) {
                    if v > peak_val {
                        peak_val = v;
                        peak_idx = idx;
                    }
                }
            }
            last_voiced_peak = Some(peak_idx);
        }

        let write_center = if is_pitch_folded {
            dst_center_f
        } else {
            peak_idx as f32
        };
        // Lent pitch-synchronous formant scaling: `weight_acc` accumulates the exact pitch-period
        // COLA Hann partition of unity (`period_dst`, summing to `1.0` with zero inter-pulse dry
        // bleed or tail boost), while each formant-scaled impulse uses tapered support `h_sup` with
        // energy-preserving `sqrt(period_dst / h_sup)` makeup so `F1..F4` scale cleanly by `local_formant`.
        let h_sup = if local_formant > 1.0 {
            period_dst.min(0.98 * period_src / local_formant)
        } else {
            period_dst
        };
        let makeup = libm::sqrtf((period_dst / h_sup.max(1.0)).clamp(1.0, 4.0));
        let center_i = libm::roundf(write_center) as isize;
        let half_i = (libm::ceilf(period_dst) as isize + 1).max(8);

        for rel in -half_i..=half_i {
            let dst_i = center_i + rel;
            if dst_i < 0 || dst_i >= (n as isize) {
                continue;
            }
            let tau = (dst_i as f32) - write_center;
            if tau.abs() >= period_dst {
                continue;
            }
            let hann_cola =
                f32::midpoint(1.0, libm::cosf((tau / period_dst) * core::f32::consts::PI));
            weight_acc[dst_i as usize] += hann_cola;
            if tau.abs() >= h_sup {
                continue;
            }
            let src_pos = (peak_idx as f32) + tau * local_formant;
            if src_pos < 0.0 || src_pos > (last_idx as f32) {
                continue;
            }
            let i1 = (src_pos as usize).min(last_idx);
            let frac = src_pos - (i1 as f32);
            let p0 = pcm[i1.saturating_sub(1)];
            let p1 = pcm[i1];
            let p2 = pcm[(i1 + 1).min(last_idx)];
            let p3 = pcm[(i1 + 2).min(last_idx)];
            let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
            let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
            let a2 = -0.5 * p0 + 0.5 * p2;
            let val = ((a0 * frac + a1) * frac + a2) * frac + p1;
            let w_imp =
                f32::midpoint(1.0, libm::cosf((tau / h_sup) * core::f32::consts::PI)) * makeup;
            out[dst_i as usize] += val * w_imp;
        }
        dst_center_f = if is_pitch_folded {
            dst_center_f + period_dst
        } else {
            (write_center + period_dst).max(dst_center_f + 0.5 * period_dst)
        };
    }

    for i in 0..n {
        let w = weight_acc[i];
        if w >= MIN_WEIGHT_ACC_FULL {
            out[i] /= w;
        } else if w > 1.0e-5 {
            let blend = w / MIN_WEIGHT_ACC_FULL;
            out[i] = (out[i] / w) * blend + pcm[i] * (1.0 - blend);
        } else {
            out[i] = pcm[i];
        }
    }
    if clean_shift.abs() > 0.05 {
        // Exact complementary 2-pole (~1.08 kHz at 48 kHz) chest-vs-formant split (`lp2 + (x - lp2) == x`),
        // smoothly gated to voiced frames when `f0_hz_frames` is supplied (defaulting to `1.0` when `None`)
        // so downward shifts like `#onyx` (`-1.5 st`) retain crisp full-level unvoiced `/s, t, k, f/`.
        let tilt = (clean_shift / FORMANT_TILT_SEMITONE_SPAN).clamp(-1.0, 1.0);
        let headroom = 1.0 / (1.0 + FORMANT_TILT_HEADROOM_COEFF * tilt.max(0.0));
        let low_g = (1.0 - FORMANT_TILT_LOW_COEFF * tilt) * headroom;
        let high_g = (1.0 + FORMANT_TILT_HIGH_COEFF * tilt) * headroom;
        let active_f0 = f0_hz_frames.filter(|frames| !frames.is_empty());
        let mut voiced_gate = active_f0.map_or(1.0_f32, |frames| {
            if frames[0].is_finite() && frames[0] > VOICED_F0_FLOOR_HZ {
                1.0
            } else {
                0.0
            }
        });
        let mut lp1 = 0.0_f32;
        let mut lp2 = 0.0_f32;
        for (idx, s) in out.iter_mut().enumerate() {
            let x = *s;
            lp1 += ALPHA_SPLIT_48K * (x - lp1);
            lp2 += ALPHA_SPLIT_48K * (lp1 - lp2);
            let tilted = lp2 * low_g + (x - lp2) * high_g;
            if let Some(frames) = active_f0 {
                let f = frames[(idx / SVS_HOP_SAMPLES).min(frames.len() - 1)];
                let target = if f.is_finite() && f > VOICED_F0_FLOOR_HZ {
                    1.0
                } else {
                    0.0
                };
                voiced_gate += VOICED_TILT_GATE_ALPHA_48K * (target - voiced_gate);
                *s = x + voiced_gate * (tilted - x);
            } else {
                *s = tilted;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::vocal_synth::SungSyllableNote;

    #[test]
    fn test_warp_svs_formants_downward_preserves_unvoiced_and_voiced_envelope() {
        let sr = SVS_VOCODER_SR_HZ;
        let n_frames = 80usize;
        let n = n_frames * SVS_HOP_SAMPLES;
        let f0 = 440.0_f32;
        let mut pcm = vec![0.0_f32; n];
        let mut f0_frames = vec![f0; n_frames];
        // Frames 0..40 voiced 440 Hz harmonic tone; frames 40..60 unvoiced consonant noise; 60..80 voiced.
        for f in f0_frames.iter_mut().take(60).skip(40) {
            *f = 0.0;
        }
        let mut rng = fast_rands::StdRand::with_seed(0x564F_434F);
        for (i, slot) in pcm.iter_mut().enumerate() {
            let fi = i / SVS_HOP_SAMPLES;
            if f0_frames[fi] > 0.0 {
                let t = i as f32 / sr;
                *slot = 0.45 * libm::sinf(core::f32::consts::TAU * f0 * t)
                    + 0.25 * libm::sinf(core::f32::consts::TAU * 2.0 * f0 * t)
                    + 0.12 * libm::sinf(core::f32::consts::TAU * 3.0 * f0 * t);
            } else {
                *slot = ((fast_rands::Rand::next_float(&mut rng) * 2.0 - 1.0) as f32) * 0.25;
            }
        }
        let notes = [SungSyllableNote {
            text: alloc::string::String::from("ki"),
            midi_note: 69,
            start_sec: 0.0,
            duration_sec: n as f32 / sr,
            velocity: 0.9,
        }];
        let raw_midis = vec![69u8; n_frames];
        let out =
            warp_svs_formants_48k_with_f0(&pcm, &notes, -0.25, Some((&f0_frames, &raw_midis)));
        assert_eq!(out.len(), n);
        assert!(out.iter().all(|s| s.is_finite()));

        // Verify steady-state voiced cycle RMS stays smooth (zero f0-rate AM ripple or double-peak holes).
        let period = (sr / f0) as usize;
        let mut cycle_rms = Vec::new();
        for c in 10..45 {
            let a = c * period;
            let b = a + period;
            let e = out[a..b].iter().map(|&s| s * s).sum::<f32>() / (period as f32);
            cycle_rms.push(libm::sqrtf(e));
        }
        let min_r = cycle_rms.iter().copied().fold(f32::INFINITY, f32::min);
        let max_r = cycle_rms.iter().copied().fold(0.0_f32, f32::max);
        let ripple_db = 20.0 * libm::log10f(max_r / min_r.max(1.0e-6));
        assert!(
            ripple_db < 0.6,
            "excessive AM ripple during -0.25 st formant warp: {ripple_db:.3} dB"
        );

        // Verify interior unvoiced consonant burst (`frames 43..57`) passes with high fidelity.
        let u0 = 43 * SVS_HOP_SAMPLES;
        let u1 = 57 * SVS_HOP_SAMPLES;
        let mut dot = 0.0_f64;
        let mut p_in = 0.0_f64;
        let mut p_out = 0.0_f64;
        for i in u0..u1 {
            dot += f64::from(pcm[i]) * f64::from(out[i]);
            p_in += f64::from(pcm[i]) * f64::from(pcm[i]);
            p_out += f64::from(out[i]) * f64::from(out[i]);
        }
        let corr = dot / (p_in * p_out).sqrt().max(1.0e-12);
        assert!(
            corr > 0.99,
            "unvoiced consonant burst distorted by formant warp: corr={corr:.5}"
        );

        // At `#onyx` (`-1.5 st`), voiced-gated spectral tilt must keep unvoiced HF bursts at full level.
        let out_onyx =
            warp_svs_formants_48k_with_f0(&pcm, &notes, -1.5, Some((&f0_frames, &raw_midis)));
        let p_onyx: f64 = out_onyx[u0..u1]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        let gain_ratio = (p_onyx / p_in.max(1.0e-12)).sqrt();
        assert!(
            (gain_ratio - 1.0).abs() < 0.02,
            "#onyx -1.5 st attenuated unvoiced consonant burst: gain_ratio={gain_ratio:.4}"
        );

        // Upward Lent formant shift (`+3.0 st`) preserves steady cycle-to-cycle energy and raises HF energy.
        let out_up =
            warp_svs_formants_48k_with_f0(&pcm, &notes, 3.0, Some((&f0_frames, &raw_midis)));
        let v_slice = 4 * SVS_HOP_SAMPLES..36 * SVS_HOP_SAMPLES;
        let up_rms = libm::sqrtf(
            out_up[v_slice.clone()].iter().map(|&s| s * s).sum::<f32>() / (v_slice.len() as f32),
        );
        let up_diff_rms = libm::sqrtf(
            out_up[v_slice.clone()]
                .windows(2)
                .map(|w| (w[1] - w[0]) * (w[1] - w[0]))
                .sum::<f32>()
                / (v_slice.len() as f32),
        );
        let in_rms = libm::sqrtf(
            pcm[v_slice.clone()].iter().map(|&s| s * s).sum::<f32>() / (v_slice.len() as f32),
        );
        let in_diff_rms = libm::sqrtf(
            pcm[v_slice]
                .windows(2)
                .map(|w| (w[1] - w[0]) * (w[1] - w[0]))
                .sum::<f32>()
                / ((32 * SVS_HOP_SAMPLES) as f32),
        );
        assert!(
            up_diff_rms / up_rms.max(1.0e-6) > in_diff_rms / in_rms.max(1.0e-6) * 1.12,
            "upward +3 st formant shift failed to brighten spectral envelope"
        );
    }

    #[test]
    fn test_simd_leaky_relu_matches_scalar_across_tail_lengths() {
        for len in [0usize, 1, 7, 8, 9, 15, 16, 37] {
            let mut got: Vec<f32> = (0..len)
                .map(|i| libm::sinf((i as f32) * 0.73 - 1.2) * 2.5)
                .collect();
            let expected: Vec<f32> = got
                .iter()
                .map(|&v| if v < 0.0 { v * RESBLOCK_LRELU_SLOPE } else { v })
                .collect();
            let mut pooled = Vec::new();
            copy_leaky_relu_into_pool(&got, &mut pooled, RESBLOCK_LRELU_SLOPE);
            apply_leaky_relu_slice(&mut got, RESBLOCK_LRELU_SLOPE);
            for (i, (&g, &e)) in got.iter().zip(&expected).enumerate() {
                assert!(
                    (g - e).abs() < 1.0e-6 && (pooled[i] - e).abs() < 1.0e-6,
                    "SIMD leaky_relu mismatch at len={len}, idx={i}: got={g}, exp={e}"
                );
            }
        }
    }

    #[test]
    fn test_sin_unit_phase_f32_matches_libm_across_quadrants() {
        for k in -200..=1_200 {
            let ph = (k as f32) / 1_000.0;
            let got = sin_unit_phase_f32(ph);
            let exp = libm::sin(core::f64::consts::TAU * f64::from(ph)) as f32;
            assert!(
                (got - exp).abs() < 3.0e-7,
                "sin_unit_phase_f32 mismatch at ph={ph}: got={got} vs exp={exp}"
            );
        }
    }
}
