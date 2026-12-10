//! Zero-latency HIIR 6-section polyphase half-band IIR oversampler (`×1 / ×2 / ×4 / ×8`).
//!
//! Coefficients follow the MIT-licensed HIIR half-band allpass cascade used by `tone3000-plugin`'s
//! `ChainOversampler` (`> 90 dB` stopband rejection, 0 reported latency, zero RT heap allocation).

use alloc::{vec, vec::Vec};

/// Maximum supported oversampling factor (`×8`, 3 half-band stages).
pub const MAX_OVERSAMPLE_FACTOR: usize = 8;
const MAX_STAGES: usize = 3;
const SECTIONS_PER_BRANCH: usize = 6;

const HIIR_COEFFS_A: [f32; SECTIONS_PER_BRANCH] = [
    0.036_681_502,
    0.274_631_77,
    0.561_099,
    0.769_741_83,
    0.892_260_8,
    0.962_094_55,
];

const HIIR_COEFFS_B: [f32; SECTIONS_PER_BRANCH] = [
    0.136_547_62,
    0.423_138_62,
    0.677_540_06,
    0.839_889_65,
    0.931_541_9,
    0.987_816_4,
];

/// Supported power-of-two oversampling ratios.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OversampleFactor {
    /// 1× (bypass, 0 stages).
    X1 = 1,
    /// 2× (1 half-band stage).
    X2 = 2,
    /// 4× (2 half-band stages).
    X4 = 4,
    /// 8× (3 half-band stages).
    X8 = 8,
}

impl OversampleFactor {
    /// Maps a discrete control index (`0 => ×1, 1 => ×2, 2 => ×4, 3 => ×8`) or raw factor.
    #[must_use]
    pub const fn from_step_index(index: usize) -> Self {
        match index {
            0 => Self::X1,
            1 => Self::X2,
            2 => Self::X4,
            _ => Self::X8,
        }
    }

    /// Integer multiplier (`1`, `2`, `4`, or `8`).
    #[inline]
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self as usize
    }

    /// Number of cascaded doubling/halving stages (`0..=3`).
    #[inline]
    #[must_use]
    pub const fn stages(self) -> usize {
        match self {
            Self::X1 => 0,
            Self::X2 => 1,
            Self::X4 => 2,
            Self::X8 => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct AllpassSection {
    x1: f32,
    y1: f32,
}

impl AllpassSection {
    #[inline]
    fn process(&mut self, x: f32, coeff: f32) -> f32 {
        let y = coeff * x + self.x1 - coeff * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// Mono polyphase half-band IIR oversampler with pre-allocated stage scratch.
#[derive(Debug, Clone)]
pub struct HiirChannelOversampler {
    up_a: [[AllpassSection; SECTIONS_PER_BRANCH]; MAX_STAGES],
    up_b: [[AllpassSection; SECTIONS_PER_BRANCH]; MAX_STAGES],
    down_even: [[AllpassSection; SECTIONS_PER_BRANCH]; MAX_STAGES],
    down_odd: [[AllpassSection; SECTIONS_PER_BRANCH]; MAX_STAGES],
    scratch_a: Vec<f32>,
    scratch_b: Vec<f32>,
}

impl HiirChannelOversampler {
    /// Pre-allocates stage buffers for up to `max_base_frames * MAX_OVERSAMPLE_FACTOR`.
    #[must_use]
    pub fn new(max_base_frames: usize) -> Self {
        let cap = max_base_frames.max(1) * MAX_OVERSAMPLE_FACTOR;
        Self {
            up_a: [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES],
            up_b: [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES],
            down_even: [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES],
            down_odd: [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES],
            scratch_a: vec![0.0_f32; cap],
            scratch_b: vec![0.0_f32; cap],
        }
    }

    /// Ensures scratch capacity for `max_base_frames` without touching filter state unless resized.
    pub fn prepare(&mut self, max_base_frames: usize) {
        let cap = max_base_frames.max(1) * MAX_OVERSAMPLE_FACTOR;
        if self.scratch_a.len() < cap {
            self.scratch_a.resize(cap, 0.0);
            self.scratch_b.resize(cap, 0.0);
        }
    }

    /// Zeros all allpass delay elements.
    pub fn reset(&mut self) {
        self.up_a = [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES];
        self.up_b = [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES];
        self.down_even = [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES];
        self.down_odd = [[AllpassSection::default(); SECTIONS_PER_BRANCH]; MAX_STAGES];
    }

    /// Upsamples `input` (`n` base-rate samples) into `output[..n * factor]`.
    pub fn upsample(&mut self, factor: OversampleFactor, input: &[f32], output: &mut [f32]) {
        let n = input.len();
        let stages = factor.stages();
        if stages == 0 {
            output[..n].copy_from_slice(input);
            return;
        }
        if stages == 1 {
            upsample_stage(
                &mut self.up_a[0],
                &mut self.up_b[0],
                input,
                &mut output[..n * 2],
            );
            return;
        }
        upsample_stage(
            &mut self.up_a[0],
            &mut self.up_b[0],
            input,
            &mut self.scratch_a[..n * 2],
        );
        if stages == 2 {
            upsample_stage(
                &mut self.up_a[1],
                &mut self.up_b[1],
                &self.scratch_a[..n * 2],
                &mut output[..n * 4],
            );
            return;
        }
        upsample_stage(
            &mut self.up_a[1],
            &mut self.up_b[1],
            &self.scratch_a[..n * 2],
            &mut self.scratch_b[..n * 4],
        );
        upsample_stage(
            &mut self.up_a[2],
            &mut self.up_b[2],
            &self.scratch_b[..n * 4],
            &mut output[..n * 8],
        );
    }

    /// Decimates `input` (`n * factor` samples) into `output[..n]`.
    pub fn decimate(&mut self, factor: OversampleFactor, input: &[f32], output: &mut [f32]) {
        let stages = factor.stages();
        if stages == 0 {
            output[..input.len()].copy_from_slice(input);
            return;
        }
        let n = input.len() / factor.as_usize();
        if stages == 1 {
            decimate_stage(
                &mut self.down_even[0],
                &mut self.down_odd[0],
                &input[..n * 2],
                &mut output[..n],
            );
            return;
        }
        if stages == 2 {
            decimate_stage(
                &mut self.down_even[1],
                &mut self.down_odd[1],
                &input[..n * 4],
                &mut self.scratch_a[..n * 2],
            );
            decimate_stage(
                &mut self.down_even[0],
                &mut self.down_odd[0],
                &self.scratch_a[..n * 2],
                &mut output[..n],
            );
            return;
        }
        decimate_stage(
            &mut self.down_even[2],
            &mut self.down_odd[2],
            &input[..n * 8],
            &mut self.scratch_b[..n * 4],
        );
        decimate_stage(
            &mut self.down_even[1],
            &mut self.down_odd[1],
            &self.scratch_b[..n * 4],
            &mut self.scratch_a[..n * 2],
        );
        decimate_stage(
            &mut self.down_even[0],
            &mut self.down_odd[0],
            &self.scratch_a[..n * 2],
            &mut output[..n],
        );
    }
}

#[inline]
fn run_branch(
    mut y: f32,
    coeffs: &[f32; SECTIONS_PER_BRANCH],
    sections: &mut [AllpassSection; SECTIONS_PER_BRANCH],
) -> f32 {
    for i in 0..SECTIONS_PER_BRANCH {
        y = sections[i].process(y, coeffs[i]);
    }
    y
}

#[inline]
fn upsample_stage(
    state_a: &mut [AllpassSection; SECTIONS_PER_BRANCH],
    state_b: &mut [AllpassSection; SECTIONS_PER_BRANCH],
    input: &[f32],
    output: &mut [f32],
) {
    for (n, &x) in input.iter().enumerate() {
        output[2 * n] = run_branch(x, &HIIR_COEFFS_A, state_a);
        output[2 * n + 1] = run_branch(x, &HIIR_COEFFS_B, state_b);
    }
}

#[inline]
fn decimate_stage(
    state_even: &mut [AllpassSection; SECTIONS_PER_BRANCH],
    state_odd: &mut [AllpassSection; SECTIONS_PER_BRANCH],
    input: &[f32],
    output: &mut [f32],
) {
    for (n, out_slot) in output.iter_mut().enumerate() {
        let even = run_branch(input[2 * n], &HIIR_COEFFS_B, state_even);
        let odd = run_branch(input[2 * n + 1], &HIIR_COEFFS_A, state_odd);
        *out_slot = f32::midpoint(even, odd);
    }
}
