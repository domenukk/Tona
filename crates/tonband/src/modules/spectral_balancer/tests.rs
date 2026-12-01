use alloc::vec;

use super::*;

const SR: f32 = 48_000.0;

/// Generates `secs` of `sum(amp·sin(2π f t))` for the given (freq, amp) partials, runs it
/// through the node in blocks, and returns the OUTPUT energy fractions `(low, mid, high)`
/// (split at `LOW_SPLIT_HZ` / `HIGH_SPLIT_HZ`).
///
/// The output energy is measured over the settled tail by a **DFT (Goertzel-style
/// correlation) at each partial frequency**, exactly the frequencies present in a purely
/// linear (gain-only) process. This is phase-insensitive and matches how the acceptance
/// test measures band energy from an FFT — unlike re-filtering the output with an LR4
/// crossover, whose group delay would bias the measured fractions.
fn run_partials(
    node: &mut SpectralBalancerNode,
    partials: &[(f32, f32)],
    secs: f32,
) -> (f32, f32, f32) {
    let total = (SR * secs) as usize;
    let measure_from = total.saturating_sub((SR * 1.0) as usize);
    let block = 256usize;

    // Accumulated DFT real/imag parts per partial over the measurement window.
    let mut re = vec![0.0_f64; partials.len()];
    let mut im = vec![0.0_f64; partials.len()];
    let mut measured = 0usize;

    let mut done = 0usize;
    while done < total {
        let this = block.min(total - done);
        let mut buf = vec![0.0_f32; this];
        for (i, s) in buf.iter_mut().enumerate() {
            let n = done + i;
            let mut v = 0.0_f32;
            for &(freq, amp) in partials {
                let phase = (n as f64) * core::f64::consts::TAU * (freq as f64) / (SR as f64);
                v += amp * (libm::sin(phase) as f32);
            }
            *s = v;
        }
        node.process_in_place(&mut buf, 1, this, SR);
        for (i, &s) in buf.iter().enumerate() {
            assert!(s.is_finite(), "output must be finite");
            let n = done + i;
            if n >= measure_from {
                let sample_time = n as f64;
                for (p, &(freq, _)) in partials.iter().enumerate() {
                    let w = core::f64::consts::TAU * f64::from(freq) / f64::from(SR) * sample_time;
                    re[p] += f64::from(s) * libm::sin(w);
                    im[p] += f64::from(s) * libm::cos(w);
                }
                measured += 1;
            }
        }
        done += this;
    }

    let n = (measured.max(1)) as f64;
    let (mut e_low, mut e_mid, mut e_high) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (p, &(freq, _)) in partials.iter().enumerate() {
        // Amplitude of this partial in the output; its power is amp²/2.
        let amp = 2.0 / n * re[p].hypot(im[p]);
        let power = amp * amp * 0.5;
        if freq < LOW_SPLIT_HZ {
            e_low += power;
        } else if freq > HIGH_SPLIT_HZ {
            e_high += power;
        } else {
            e_mid += power;
        }
    }
    let tot = (e_low + e_mid + e_high).max(1e-12);
    (
        (e_low / tot) as f32,
        (e_mid / tot) as f32,
        (e_high / tot) as f32,
    )
}

#[test]
fn bass_dominant_input_gets_tamed() {
    // A heavily bass-forward mix (~0.93 low fraction, like the bass-dominant corpus
    // songs) + some mid/air: the low fraction must be pulled down significantly (from 0.93 to <= 0.76).
    let mut node = SpectralBalancerNode::new(SR);
    let (f_low, _mid, _high) =
        run_partials(&mut node, &[(60.0, 0.8), (1000.0, 0.2), (8000.0, 0.1)], 3.0);
    assert!(
        f_low <= 0.76,
        "low fraction {f_low} should be tamed from 0.93 to <= 0.76"
    );
}

#[test]
fn hf_deficient_input_gets_lifted() {
    // Strong low/mid with a present-but-deficient top end (below the 0.035 floor): the
    // high fraction must be lifted above the acceptance floor with a bounded boost.
    let mut node = SpectralBalancerNode::new(SR);
    let (_low, _mid, f_high) =
        run_partials(&mut node, &[(80.0, 0.7), (700.0, 0.5), (9000.0, 0.04)], 3.0);
    assert!(
        f_high >= 0.02,
        "high fraction {f_high} should be lifted above the 0.02 acceptance floor"
    );
}

#[test]
fn balanced_input_is_left_essentially_untouched() {
    // A already-balanced spectrum should trigger little/no correction.
    let mut node = SpectralBalancerNode::new(SR);
    let out = run_partials(&mut node, &[(80.0, 0.4), (700.0, 0.4), (8000.0, 0.25)], 3.0);
    assert!(out.0 >= 0.0 && out.1 >= 0.0 && out.2 >= 0.0);
    assert!(
        node.current_low_gain_db() >= -1.5 && node.current_high_gain_db() <= 1.5,
        "balanced input should be near-transparent (low {} dB, high {} dB)",
        node.current_low_gain_db(),
        node.current_high_gain_db()
    );
}

#[test]
fn gains_are_bounded() {
    // A pathological all-bass input must not exceed the configured gain bounds.
    let mut node = SpectralBalancerNode::new(SR);
    let out = run_partials(&mut node, &[(50.0, 0.95), (12000.0, 0.0005)], 3.0);
    assert!(out.0 >= 0.0 && out.1 >= 0.0 && out.2 >= 0.0);
    assert!(node.current_low_gain_db() >= -node.max_low_cut_db - 1e-2);
    assert!(node.current_high_gain_db() <= node.max_high_boost_db + 1e-2);
}

#[test]
fn stereo_bass_dominant_input_gets_cut() {
    // Reproduce the master-bus integration path: STEREO interleaved buffer at 44.1 kHz.
    // A bass-forward stereo mix must trigger a real low-band cut (gain well below 0 dB).
    const SR2: f32 = 44_100.0;
    let mut node = SpectralBalancerNode::new(SR2);
    let partials = [(60.0_f32, 0.8_f32), (1000.0, 0.2), (8000.0, 0.1)];
    let frames = 512usize;
    let total_frames = (SR2 * 2.0) as usize;
    let mut phases = [0.0_f32; 3];
    let mut done = 0usize;
    while done < total_frames {
        let this = frames.min(total_frames - done);
        let mut buf = vec![0.0_f32; this * 2]; // interleaved stereo
        for f in 0..this {
            let mut v = 0.0;
            for (p, &(freq, amp)) in partials.iter().enumerate() {
                v += amp * libm::sinf(phases[p]);
                phases[p] += core::f32::consts::TAU * freq / SR2;
                if phases[p] > core::f32::consts::TAU {
                    phases[p] -= core::f32::consts::TAU;
                }
            }
            buf[f * 2] = v;
            buf[f * 2 + 1] = v;
        }
        node.process_in_place(&mut buf, 2, this, SR2);
        done += this;
    }
    assert!(
        node.current_low_gain_db() < -3.0,
        "stereo bass-dominant input must be cut (low gain {} dB should be < -3)",
        node.current_low_gain_db()
    );
}

#[test]
fn disabled_is_transparent() {
    let mut node = SpectralBalancerNode::new(SR);
    node.enabled = false;
    let mut buf = vec![0.3_f32; 512];
    let before = buf.clone();
    node.process_in_place(&mut buf, 2, 256, SR);
    assert_eq!(
        buf, before,
        "disabled balancer must be a bit-exact passthrough"
    );
}

#[test]
fn is_level_invariant_preserving_monotonicity() {
    // The balancer is homogeneous of degree 1: because detection uses energy FRACTIONS
    // (scale-invariant) and the band gains are applied linearly, feeding a scaled copy
    // `k*x` of any input must produce exactly `k*` the output of `x`. This is precisely
    // what preserves gain->loudness monotonicity: a source rendered louder gets the
    // identical per-band gains and stays proportionally louder. Here we drive two nodes
    // with the same signal at two scales and confirm the outputs differ only by that
    // scale, sample for sample.
    const K: f32 = 0.25;
    let partials = [(60.0_f32, 0.8_f32), (900.0, 0.15), (9000.0, 0.02)];
    let block = 256usize;
    let total = (SR * 1.5) as usize;

    let mut unit = SpectralBalancerNode::new(SR);
    let mut scaled = SpectralBalancerNode::new(SR);
    let mut phases = [0.0_f32; 3];
    // Energy-based (RMS) relative error over the whole signal: robust to per-sample
    // zero-crossings (where an instantaneous relative error is ill-defined).
    let mut sum_diff2 = 0.0_f64;
    let mut sum_expected2 = 0.0_f64;

    let mut done = 0usize;
    while done < total {
        let this = block.min(total - done);
        let mut buf_unit = vec![0.0_f32; this];
        for s in &mut buf_unit {
            let mut v = 0.0;
            for (p, &(freq, amp)) in partials.iter().enumerate() {
                v += amp * libm::sinf(phases[p]);
                phases[p] += core::f32::consts::TAU * freq / SR;
                if phases[p] > core::f32::consts::TAU {
                    phases[p] -= core::f32::consts::TAU;
                }
            }
            *s = v;
        }
        let mut buf_scaled: Vec<f32> = buf_unit.iter().map(|&s| K * s).collect();
        unit.process_in_place(&mut buf_unit, 1, this, SR);
        scaled.process_in_place(&mut buf_scaled, 1, this, SR);
        for (u, sc) in buf_unit.iter().zip(buf_scaled.iter()) {
            let expected = K * u;
            sum_diff2 += f64::from(sc - expected).powi(2);
            sum_expected2 += f64::from(expected).powi(2);
        }
        done += this;
    }
    let rel_err = (sum_diff2 / sum_expected2.max(1e-30)).sqrt();
    assert!(
        rel_err < 1e-4,
        "balancer must be level-invariant (f(k*x) == k*f(x)); RMS relative error {rel_err}"
    );
}
