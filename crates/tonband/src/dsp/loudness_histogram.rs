//! Constant-memory loudness-block histogram for BS.1770 gating and EBU Tech 3342 LRA.
//!
//! Each gating block is filed into a 0.1 LU bin between the absolute gate and
//! [`crate::dsp::loudness_histogram::HISTOGRAM_MAX_LUFS`]. Every bin keeps its block count *and* the exact sum of the block
//! energies, so gated means are exact for every bin above the gate; only blocks inside the
//! single bin that straddles a relative gate can be misclassified (by at most one bin width).
//! Memory is fixed (~13 KB) no matter how long the programme runs, so the same histogram
//! serves a live master bus and a one-hour offline render.

use alloc::{vec, vec::Vec};

/// BS.1770 loudness offset (dB) applied to the K-weighted mean square.
pub const LUFS_OFFSET_DB: f64 = -0.691;
/// BS.1770 loudness offset (dB) in single precision for zero-`f64` hot-path metering.
const LUFS_OFFSET_DB_F32: f32 = -0.691;
/// BS.1770 absolute gate (LUFS); blocks at or below it never count.
pub const ABSOLUTE_GATE_LUFS: f64 = -70.0;
/// BS.1770 absolute gate (LUFS) in single precision.
const ABSOLUTE_GATE_LUFS_F32: f32 = -70.0;
/// Loudest block the histogram resolves; louder blocks share the top bin (energy stays exact).
pub const HISTOGRAM_MAX_LUFS: f64 = 10.0;
/// Bins per loudness unit (0.1 LU resolution).
pub const HISTOGRAM_BINS_PER_LU: f64 = 10.0;
/// Bins per loudness unit in single precision.
const HISTOGRAM_BINS_PER_LU_F32: f32 = 10.0;
/// Power-to-decibels log10 scale factor in single precision.
const LUFS_LOG_SCALE_F32: f32 = 10.0;
/// Scale `2^32` for converting the high half of `u64` block counts to `f32` without `__aeabi_ul2f`.
const U32_SCALE_F32: f32 = 4_294_967_296.0;
/// Total bin count between the absolute gate and [`HISTOGRAM_MAX_LUFS`].
const HISTOGRAM_BINS: usize =
    ((HISTOGRAM_MAX_LUFS - ABSOLUTE_GATE_LUFS) * HISTOGRAM_BINS_PER_LU) as usize;

/// Error-free Knuth `TwoSum` in single precision (`a + b == s + e` with `|e| <= 0.5 ulp(s)`).
#[inline]
#[must_use]
fn two_sum_f32(a: f32, b: f32) -> (f32, f32) {
    let s = a + b;
    let v = s - a;
    let e = (a - (s - v)) + (b - v);
    (s, e)
}

/// Accumulates a double-float `(x_hi, x_lo)` into `(acc_hi, acc_lo)` with 48-bit significand
/// accuracy using only hardware `f32` instructions (`0` `f64` soft-float calls).
#[inline]
fn add_dd_f32(acc_hi: &mut f32, acc_lo: &mut f32, x_hi: f32, x_lo: f32) {
    let (s, e) = two_sum_f32(*acc_hi, x_hi);
    let lo = *acc_lo + x_lo + e;
    let (new_hi, new_lo) = two_sum_f32(s, lo);
    *acc_hi = new_hi;
    *acc_lo = new_lo;
}

/// Converts a `u64` block count to `f32` via `u32` halves (`0` `__aeabi_ul2d` / `__aeabi_ul2f`).
#[inline]
#[must_use]
fn u64_to_f32_fast(n: u64) -> f32 {
    let hi = (n >> 32) as u32;
    let lo = n as u32;
    if hi == 0 {
        lo as f32
    } else {
        (hi as f32) * U32_SCALE_F32 + (lo as f32)
    }
}

/// Loudness (LUFS) of a K-weighted, channel-weighted mean square; `None` for silence.
#[must_use]
pub fn energy_to_lufs(mean_energy: f64) -> Option<f64> {
    (mean_energy > f64::MIN_POSITIVE).then(|| LUFS_OFFSET_DB + 10.0 * libm::log10(mean_energy))
}

/// Single-precision loudness (LUFS) of a K-weighted, channel-weighted mean square (`0` `f64` calls).
#[must_use]
pub fn energy_to_lufs_f32(mean_energy: f32) -> Option<f32> {
    (mean_energy.is_finite() && mean_energy > f32::MIN_POSITIVE)
        .then(|| LUFS_OFFSET_DB_F32 + LUFS_LOG_SCALE_F32 * libm::log10f(mean_energy))
}

/// K-weighted mean square for a loudness in LUFS (inverse of [`energy_to_lufs`]).
#[must_use]
pub fn lufs_to_energy(lufs: f64) -> f64 {
    libm::pow(10.0, (lufs - LUFS_OFFSET_DB) / 10.0)
}

/// Histogram of gating-block loudness with compensated double-float `(hi, lo)` per-bin energy sums.
#[derive(Debug, Clone)]
pub struct LoudnessHistogram {
    counts: Vec<u64>,
    energy_sums: Vec<(f32, f32)>,
}

impl Default for LoudnessHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl LoudnessHistogram {
    /// Creates an empty histogram.
    #[must_use]
    pub fn new() -> Self {
        Self {
            counts: vec![0; HISTOGRAM_BINS],
            energy_sums: vec![(0.0, 0.0); HISTOGRAM_BINS],
        }
    }

    /// Forgets every block.
    pub fn reset(&mut self) {
        self.counts.fill(0);
        self.energy_sums.fill((0.0, 0.0));
    }

    /// Files one block by its mean energy; blocks at or below the absolute gate are dropped.
    pub fn add(&mut self, mean_energy: f64) {
        let Some(lufs) = energy_to_lufs(mean_energy) else {
            return;
        };
        if lufs <= ABSOLUTE_GATE_LUFS {
            return;
        }
        let bin = bin_index(lufs);
        self.counts[bin] += 1;
        let hi = mean_energy as f32;
        let lo = (mean_energy - f64::from(hi)) as f32;
        let (acc_hi, acc_lo) = &mut self.energy_sums[bin];
        add_dd_f32(acc_hi, acc_lo, hi, lo);
    }

    /// Files one block by its single-precision mean energy with zero `f64` operations;
    /// blocks at or below the absolute gate are dropped.
    pub fn add_f32(&mut self, mean_energy: f32) {
        let Some(lufs) = energy_to_lufs_f32(mean_energy) else {
            return;
        };
        if lufs <= ABSOLUTE_GATE_LUFS_F32 {
            return;
        }
        let bin = bin_index_f32(lufs);
        self.counts[bin] += 1;
        let (acc_hi, acc_lo) = &mut self.energy_sums[bin];
        add_dd_f32(acc_hi, acc_lo, mean_energy, 0.0);
    }

    /// Number of blocks above the absolute gate.
    #[must_use]
    pub fn block_count(&self) -> u64 {
        self.counts.iter().sum()
    }

    /// Two-stage gated loudness (LUFS): absolute gate, then `relative_gate_lu` below the
    /// absolute-gated mean. `None` until a block passes the absolute gate.
    #[must_use]
    pub fn gated_loudness(&self, relative_gate_lu: f64) -> Option<f64> {
        let first_bin = self.relative_gate_bin(relative_gate_lu)?;
        energy_to_lufs(self.mean_energy_from(first_bin)?)
    }

    /// Single-precision two-stage gated loudness (LUFS) with zero `f64` operations.
    #[must_use]
    pub fn gated_loudness_f32(&self, relative_gate_lu: f32) -> Option<f32> {
        let first_bin = self.relative_gate_bin_f32(relative_gate_lu)?;
        energy_to_lufs_f32(self.mean_energy_from_f32(first_bin)?)
    }

    /// Loudness range (LU) between the `low` and `high` percentiles of the blocks that pass
    /// `relative_gate_lu` (EBU Tech 3342 uses -20 LU, 10 % and 95 %).
    #[must_use]
    pub fn loudness_range(&self, relative_gate_lu: f64, low: f64, high: f64) -> f64 {
        let Some(first_bin) = self.relative_gate_bin(relative_gate_lu) else {
            return 0.0;
        };
        let gated = &self.counts[first_bin..];
        let total: u64 = gated.iter().sum();
        if total == 0 {
            return 0.0;
        }
        let percentile_lufs = |fraction: f64| {
            let rank = libm::round((total - 1) as f64 * fraction) as u64;
            let mut seen = 0_u64;
            gated
                .iter()
                .position(|&count| {
                    seen += count;
                    seen > rank
                })
                .and_then(|offset| self.bin_mean_lufs(first_bin + offset))
        };
        match (percentile_lufs(low), percentile_lufs(high)) {
            (Some(low_lufs), Some(high_lufs)) => (high_lufs - low_lufs).max(0.0),
            _ => 0.0,
        }
    }

    /// First bin at or above the relative gate, or `None` when no block passed the
    /// absolute gate.
    fn relative_gate_bin(&self, relative_gate_lu: f64) -> Option<usize> {
        let absolute_mean = self.mean_energy_from(0)?;
        let threshold = energy_to_lufs(absolute_mean)? + relative_gate_lu;
        Some(if threshold <= ABSOLUTE_GATE_LUFS {
            0
        } else {
            bin_index(threshold)
        })
    }

    fn relative_gate_bin_f32(&self, relative_gate_lu: f32) -> Option<usize> {
        let absolute_mean = self.mean_energy_from_f32(0)?;
        let threshold = energy_to_lufs_f32(absolute_mean)? + relative_gate_lu;
        Some(if threshold <= ABSOLUTE_GATE_LUFS_F32 {
            0
        } else {
            bin_index_f32(threshold)
        })
    }

    fn mean_energy_from(&self, first_bin: usize) -> Option<f64> {
        let count: u64 = self.counts[first_bin..].iter().sum();
        (count > 0).then(|| {
            self.energy_sums[first_bin..]
                .iter()
                .map(|&(hi, lo)| f64::from(hi) + f64::from(lo))
                .sum::<f64>()
                / count as f64
        })
    }

    fn mean_energy_from_f32(&self, first_bin: usize) -> Option<f32> {
        let mut count = 0_u64;
        let mut sum_hi = 0.0_f32;
        let mut sum_lo = 0.0_f32;
        for (&c, &(hi, lo)) in self.counts[first_bin..]
            .iter()
            .zip(&self.energy_sums[first_bin..])
        {
            count += c;
            if c > 0 {
                add_dd_f32(&mut sum_hi, &mut sum_lo, hi, lo);
            }
        }
        (count > 0).then(|| (sum_hi + sum_lo) / u64_to_f32_fast(count))
    }

    fn bin_mean_lufs(&self, bin: usize) -> Option<f64> {
        let count = self.counts[bin];
        if count == 0 {
            return None;
        }
        let (hi, lo) = self.energy_sums[bin];
        energy_to_lufs((f64::from(hi) + f64::from(lo)) / count as f64)
    }
}

/// Bin holding a block of `lufs` (> absolute gate); louder than the range clamps to the top.
fn bin_index(lufs: f64) -> usize {
    let offset = (lufs - ABSOLUTE_GATE_LUFS) * HISTOGRAM_BINS_PER_LU;
    (offset.max(0.0) as usize).min(HISTOGRAM_BINS - 1)
}

/// Single-precision bin lookup for `lufs` (> absolute gate), clamped to `[0, HISTOGRAM_BINS - 1]`.
fn bin_index_f32(lufs: f32) -> usize {
    let offset = (lufs - ABSOLUTE_GATE_LUFS_F32) * HISTOGRAM_BINS_PER_LU_F32;
    (offset.max(0.0) as usize).min(HISTOGRAM_BINS - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELATIVE_GATE_LU: f64 = -10.0;
    const LRA_GATE_LU: f64 = -20.0;
    const LRA_LOW: f64 = 0.10;
    const LRA_HIGH: f64 = 0.95;
    const TOLERANCE_LU: f64 = 1e-9;

    fn histogram_of(blocks_lufs: &[f64]) -> LoudnessHistogram {
        let mut histogram = LoudnessHistogram::new();
        for &lufs in blocks_lufs {
            histogram.add(lufs_to_energy(lufs));
        }
        histogram
    }

    #[test]
    fn energy_and_lufs_round_trip() {
        for lufs in [-60.0, -23.0, -0.691, 3.0] {
            let back = energy_to_lufs(lufs_to_energy(lufs)).expect("audible");
            assert!((back - lufs).abs() < TOLERANCE_LU, "{lufs} -> {back}");
        }
        assert_eq!(energy_to_lufs(0.0), None);
    }

    #[test]
    fn steady_programme_reads_its_block_loudness_exactly() {
        let histogram = histogram_of(&[-23.04; 50]);
        let integrated = histogram.gated_loudness(RELATIVE_GATE_LU).expect("gated");
        assert!((integrated + 23.04).abs() < TOLERANCE_LU, "{integrated}");
        assert!(histogram.loudness_range(LRA_GATE_LU, LRA_LOW, LRA_HIGH) < TOLERANCE_LU);
    }

    #[test]
    fn absolute_gate_drops_silence_and_relative_gate_drops_quiet_blocks() {
        let mut blocks = vec![-20.0; 10];
        blocks.extend([-45.0; 10]);
        blocks.extend([-90.0; 10]);
        let histogram = histogram_of(&blocks);
        assert_eq!(
            histogram.block_count(),
            20,
            "-90 LUFS blocks fail the absolute gate"
        );
        let integrated = histogram.gated_loudness(RELATIVE_GATE_LU).expect("gated");
        assert!((integrated + 20.0).abs() < TOLERANCE_LU, "{integrated}");
    }

    #[test]
    fn loudness_range_spans_percentiles_of_gated_blocks() {
        // 100 blocks evenly spread over -30..-10 LUFS: 10th..95th percentile ~= 17 LU.
        let blocks: Vec<f64> = (0..100)
            .map(|i| -30.0 + 20.0 * f64::from(i) / 99.0)
            .collect();
        let range = histogram_of(&blocks).loudness_range(LRA_GATE_LU, LRA_LOW, LRA_HIGH);
        assert!((range - 17.0).abs() < 0.25, "LRA {range}");
    }

    #[test]
    fn empty_histogram_has_no_loudness() {
        let histogram = LoudnessHistogram::new();
        assert_eq!(histogram.gated_loudness(RELATIVE_GATE_LU), None);
        assert!(
            histogram
                .loudness_range(LRA_GATE_LU, LRA_LOW, LRA_HIGH)
                .abs()
                < TOLERANCE_LU
        );
    }

    #[test]
    fn blocks_above_range_keep_exact_energy() {
        let histogram = histogram_of(&[20.0; 4]);
        let integrated = histogram.gated_loudness(RELATIVE_GATE_LU).expect("gated");
        assert!((integrated - 20.0).abs() < TOLERANCE_LU, "{integrated}");
    }

    #[test]
    fn f32_path_matches_f64_gated_loudness() {
        let mut hist_f32 = LoudnessHistogram::new();
        let mut hist_f64 = LoudnessHistogram::new();
        for &lufs in &[-20.0, -20.0, -23.0, -45.0, -90.0] {
            let e = lufs_to_energy(lufs);
            hist_f32.add_f32(e as f32);
            hist_f64.add(e);
        }
        assert_eq!(hist_f32.block_count(), hist_f64.block_count());
        let l32 = hist_f32
            .gated_loudness_f32(RELATIVE_GATE_LU as f32)
            .expect("audible f32");
        let l64 = hist_f64
            .gated_loudness(RELATIVE_GATE_LU)
            .expect("audible f64");
        assert!(
            (f64::from(l32) - l64).abs() < 1.0e-4,
            "f32={l32} vs f64={l64}"
        );
        assert_eq!(energy_to_lufs_f32(0.0), None);
    }

    #[test]
    fn non_finite_f32_energy_is_rejected_and_leaves_histogram_finite() {
        assert!(energy_to_lufs_f32(f32::INFINITY).is_none());
        assert!(energy_to_lufs_f32(f32::NAN).is_none());
        let mut hist = LoudnessHistogram::new();
        hist.add_f32(lufs_to_energy(-20.0) as f32);
        hist.add_f32(f32::INFINITY);
        assert_eq!(hist.block_count(), 1);
        assert!(
            hist.gated_loudness_f32(RELATIVE_GATE_LU as f32)
                .is_some_and(f32::is_finite)
        );
    }
}
