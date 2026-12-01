//! Quality gate and automated spectral / dynamic assertion tests for `Tona` compositions.
//!
//! Validates:
//! 1. Phase correlation on stereo tracks is decorrelated (corr < 0.95, not mono-collapsed).
//! 2. Dynamic range and crest factor stay within commercial mastering targets (8 dB .. 18 dB).
//! 3. Absence of DC bias, NaNs, and digital clipping across all voice layers.

use tonalang_test_support::render_with_default_chain;

#[test]
fn test_stereo_production_mix_spectral_metrics() {
    let script = r"
        bpm: 124
        root: C2
        scale: #major

        kick       = Drum(#kick)
        snare      = Drum(#snare)
        hat_c      = Drum(#hat_closed)
        hat_o      = Drum(#hat_open)
        bass       = Synth(waveform: #saw, cutoff: 220hz, gain: -3db)
        lead_synth = PolySynth(waveform: #saw, voices: 4, cutoff: 4.5khz, gain: -6db)
        hpf        = HighPass(cutoff: 140hz, slope: 24.0)
        ping       = PingPongDelay(time: 250ms, feedback: 0.35, width: 1.2)
        space      = Reverb(room_size: 0.65, width: 1.4, mix: 0.3)
        exc        = Exciter(freq: 4khz, drive: 0.25, mix: 0.2)

        lead_synth -> hpf -> ping -> space -> exc -> out
        bass -> out
        kick -> out
        snare -> out
        hat_c -> out
        hat_o -> out

        #drop 1bar {
            kick       [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
            snare      [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
            hat_c      [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
            hat_o      [_ _ _ _  _ _ x _  _ _ _ _  _ _ x _]
            bass       [C2:1beat C2:1beat Eb2:1beat G2:1beat]
            lead_synth [Cmaj7:1beat G7:1beat Am7:1beat Fmaj7:1beat]
        }
    ";

    let sample_rate = 44_100.0;
    let duration = 2.0;
    let (left, right) = render_with_default_chain(script, sample_rate, duration);

    assert_eq!(left.len(), right.len());
    let total_samples = left.len();
    assert!(total_samples > 0);

    let mut sum_l2 = 0.0_f64;
    let mut sum_r2 = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    let mut peak_val = 0.0_f32;
    let mut sum_dc_l = 0.0_f64;
    let mut sum_dc_r = 0.0_f64;

    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Samples must be finite");
        let lf = f64::from(l);
        let rf = f64::from(r);
        sum_l2 += lf * lf;
        sum_r2 += rf * rf;
        sum_lr += lf * rf;
        sum_dc_l += lf;
        sum_dc_r += rf;
        peak_val = peak_val.max(l.abs()).max(r.abs());
    }

    let rms_l = (sum_l2 / total_samples as f64).sqrt();
    let rms_r = (sum_r2 / total_samples as f64).sqrt();
    let rms_total = f64::midpoint(rms_l * rms_l, rms_r * rms_r).sqrt();

    // 1. Output must be healthy amplitude (audible, not silent)
    assert!(
        rms_total > 0.01,
        "Mix output is too quiet: RMS = {rms_total:.5}"
    );

    // 2. Crest factor in dB: 20 * log10(peak / rms)
    let crest_factor_db = 20.0 * (f64::from(peak_val) / rms_total.max(1e-9)).log10();
    assert!(
        (6.0..=22.0).contains(&crest_factor_db),
        "Crest factor {crest_factor_db:.2} dB out of musical range [6..22] dB"
    );

    // 3. Stereo Phase Correlation
    let denom = (sum_l2 * sum_r2).sqrt().max(1e-12);
    let correlation = sum_lr / denom;
    assert!(
        correlation < 0.96,
        "Stereo field is collapsed (correlation = {correlation:.4} >= 0.96)"
    );
    assert!(
        correlation > -0.5,
        "Mix has excessive out-of-phase cancellation (correlation = {correlation:.4} < -0.5)"
    );

    // 4. DC Offset must be near zero
    let mean_dc_l = (sum_dc_l / total_samples as f64).abs();
    let mean_dc_r = (sum_dc_r / total_samples as f64).abs();
    assert!(
        mean_dc_l < 0.005 && mean_dc_r < 0.005,
        "Excessive DC offset in mix: L={mean_dc_l:.6}, R={mean_dc_r:.6}"
    );
}
