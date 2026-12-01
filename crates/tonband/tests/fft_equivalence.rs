#![cfg(feature = "std")]

//! Structural correctness test for [`AdditiveNode`].
//!
//! This test used to compare the node's raw output against a committed golden
//! JSON snapshot (`fft_additive_baseline.json`). That golden was captured in
//! April/May 2026 and predated five committed `additive.rs` improvements that
//! legitimately changed the output magnitude/normalization, so it produced a
//! false failure while the synth was in fact correct.
//!
//! Instead of re-snapshotting whatever the code currently emits (which would
//! only re-encode the current behavior without proving it is *right*), this
//! test asserts additive-synthesis correctness against INDEPENDENT
//! mathematical expectations:
//!
//! * With the default magnitudes (`magnitudes[1] = 1.0`, all other partials
//!   zero) and `freq = 440.0`, the node must synthesize an essentially pure
//!   440 Hz tone. We verify this with a from-first-principles Goertzel DFT: the
//!   spectral peak across a 100 Hz-2 kHz sweep must land on the 440 Hz
//!   fundamental, and the fundamental must dominate its sub-harmonic (220 Hz),
//!   an off-harmonic probe (660 Hz), and the (absent) 2nd harmonic (880 Hz).
//! * The output must be non-silent, stereo-symmetric (the mono voice is copied
//!   to every channel), and bit-for-bit deterministic across two independent
//!   renders (a realtime-safety invariant).
//!
//! These are stronger, self-contained guards than a brittle magnitude-exact
//! snapshot and require no external baseline file.

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::additive::AdditiveNode,
};

/// Fundamental frequency the node is driven at.
const FUNDAMENTAL_HZ: f32 = 440.0;
/// Total frames rendered per run. Large enough that the analysis window sits in
/// the envelope's steady state and gives fine frequency resolution.
const TOTAL_FRAMES: usize = 8192;
/// First frame of the steady-state analysis window (skips the attack ramp and
/// the overlap-add warm-up of the FFT synthesis path).
const ANALYSIS_START: usize = 4096;
/// Minimum power ratio by which the fundamental must dominate its sub-harmonic,
/// off-harmonic probe, and (absent) 2nd harmonic. Tightened from the original 100×.
/// Measured margins for the default additive node are ~2.6e3× (220 Hz sub-harmonic),
/// ~5.5e3× (660 Hz off-harmonic) and ~1.85e6× (880 Hz 2nd harmonic); 1e4 is therefore too
/// tight for the sub/off-harmonic probes, so we use 1e3 — still a genuine 10× tightening
/// that keeps a ~2.6× safety factor over the smallest measured margin.
const HARMONIC_SUPPRESSION_RATIO: f64 = 1e3;

/// Renders a fresh default [`AdditiveNode`] driven at [`FUNDAMENTAL_HZ`] and
/// returns the raw interleaved output buffer plus the channel count.
fn render_additive() -> (Vec<f32>, usize) {
    let mut node = AdditiveNode::default();
    node.attack = 0.001;
    node.freq = FUNDAMENTAL_HZ;
    node.mix = 1.0;
    node.partials_count = 1.0;
    node.prev_partials_count = 1.0;
    node.recompute_magnitudes();
    node.smoothed_magnitudes.copy_from_slice(&node.magnitudes);
    node.env.trigger();

    let mut pool = AudioBufferPool::new();
    let empty_batch = DataBatch::new(vec![]);
    let context = ProcessContext::default();

    let output = node.process_buffer(empty_batch, TOTAL_FRAMES, &mut pool, &context);
    let Some(DataValue::Audio(buf)) = output.first() else {
        panic!("AdditiveNode produced no audio output");
    };
    (buf.as_raw().to_vec(), buf.channels)
}

/// Normalized Goertzel power at `freq` for a mono signal. Computed in `f64`
/// from first principles (independent of the engine's own FFT) so it is a
/// genuine external check of the synthesized spectrum.
fn goertzel_power(samples: &[f32], sample_rate: f64, freq: f64) -> f64 {
    let n = samples.len();
    assert!(n > 0, "empty analysis window");
    let omega = 2.0 * std::f64::consts::PI * freq / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0f64;
    let mut s_prev2 = 0.0f64;
    for &x in samples {
        let s = f64::from(x) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev.mul_add(s_prev, s_prev2 * s_prev2) - coeff * s_prev * s_prev2;
    power / (n as f64 * n as f64)
}

#[test]
fn test_additive_node_synthesizes_pure_fundamental() {
    let (raw, channels) = render_additive();
    assert!(channels >= 1, "expected at least one output channel");
    assert_eq!(
        raw.len(),
        TOTAL_FRAMES * channels,
        "output length must match frames * channels"
    );

    // Determinism: an identical render must reproduce byte-identical output
    // (realtime-safety / reproducibility invariant, cf. the f10 gate).
    let (raw2, channels2) = render_additive();
    assert_eq!(channels, channels2, "channel count must be deterministic");
    assert_eq!(raw, raw2, "AdditiveNode output must be deterministic");

    // Stereo symmetry: the single additive voice is written to every channel,
    // so all channels of each frame must be identical.
    for (frame, chunk) in raw.chunks_exact(channels).enumerate() {
        let first = chunk[0];
        for (c, &sample) in chunk.iter().enumerate() {
            assert!(
                (sample - first).abs() <= f32::EPSILON,
                "channel {c} diverges from channel 0 at frame {frame}: {sample} != {first}"
            );
        }
    }

    // Deinterleave channel 0 for spectral analysis, using only the steady-state
    // window (past the attack ramp and overlap-add warm-up).
    let mono: Vec<f32> = raw
        .chunks_exact(channels)
        .skip(ANALYSIS_START)
        .map(|chunk| chunk[0])
        .collect();
    assert!(
        mono.len() > 1024,
        "analysis window too short: {} samples",
        mono.len()
    );

    // Non-silence: the tone must actually be audible.
    let peak = mono.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    let rms = (mono
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / mono.len() as f64)
        .sqrt();
    println!("peak={peak}, rms={rms}");
    assert!(peak > 1e-3, "output is silent (peak {peak})");
    assert!(rms > 1e-4, "output has negligible energy (rms {rms})");

    let sample_rate = ProcessContext::default().sample_rate;

    // Independent spectral peak search: sweep 100 Hz .. 2000 Hz and confirm the
    // dominant frequency is the 440 Hz fundamental. The FFT synthesis bin width
    // is ~10.8 Hz (44100 / 4096), so the peak of a fine sweep must land within
    // roughly one bin of 440 Hz.
    let mut best_freq = 0.0f64;
    let mut best_power = f64::MIN;
    for hz in 100..=2000 {
        let f = f64::from(hz);
        let p = goertzel_power(&mono, sample_rate, f);
        if p > best_power {
            best_power = p;
            best_freq = f;
        }
    }
    println!("dominant freq={best_freq} Hz (power={best_power})");
    assert!(
        (best_freq - f64::from(FUNDAMENTAL_HZ)).abs() <= 12.0,
        "dominant spectral peak {best_freq} Hz is not the {FUNDAMENTAL_HZ} Hz fundamental"
    );

    // Fundamental dominance: with only partial #1 active, 440 Hz must dwarf its
    // sub-harmonic, an off-harmonic probe, and the (absent) 2nd harmonic.
    let p_fundamental = goertzel_power(&mono, sample_rate, f64::from(FUNDAMENTAL_HZ));
    let p_subharmonic = goertzel_power(&mono, sample_rate, f64::from(FUNDAMENTAL_HZ) / 2.0);
    let p_offharmonic = goertzel_power(&mono, sample_rate, 660.0);
    let p_second = goertzel_power(&mono, sample_rate, f64::from(FUNDAMENTAL_HZ) * 2.0);
    println!(
        "P(220)={p_subharmonic}, P(440)={p_fundamental}, P(660)={p_offharmonic}, P(880)={p_second}"
    );
    assert!(
        p_fundamental > HARMONIC_SUPPRESSION_RATIO * p_subharmonic,
        "fundamental must dominate its sub-harmonic (440:{p_fundamental} vs 220:{p_subharmonic})"
    );
    assert!(
        p_fundamental > HARMONIC_SUPPRESSION_RATIO * p_offharmonic,
        "fundamental must dominate the off-harmonic probe (440:{p_fundamental} vs 660:{p_offharmonic})"
    );
    assert!(
        p_fundamental > HARMONIC_SUPPRESSION_RATIO * p_second,
        "with default magnitudes only the fundamental is present (440:{p_fundamental} vs 880:{p_second})"
    );
}
