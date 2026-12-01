// Unit tests for drum synthesizers
use alloc::vec::Vec;

use super::*;

#[test]
fn test_drum_voice_idle() {
    let mut voice = DrumVoice::Kick(KickSynth::new(44100.0));
    assert!(voice.is_idle());

    voice.trigger();
    voice.process(0.5, 0.5, 1.0, 1.0, 0.5, 0.5); // Process one sample to let level rise
    assert!(!voice.is_idle());
}

#[test]
fn test_kick_synth() {
    let mut kick = KickSynth::new(44100.0);
    kick.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = kick.process(50.0, 0.5, 1.0, 1.0, 0.5);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Kick synth should produce non-silent output after trigger"
    );
}

/// Regression test for harsh kick "clicks": the click transient must be
/// band-limited so that, after the mastering chain (RMS normalization plus
/// peak limiting) drives the kick toward full scale, it never produces the
/// single-sample discontinuities (|x[i] - x[i-1]| > 1.5) that the audio
/// analyzer flags as audible clicks.
#[test]
fn test_kick_click_no_discontinuities_after_mastering() {
    const SAMPLE_RATE: f32 = 44100.0;
    // Analyzer discontinuity threshold and mastering targets.
    const CLICK_JUMP_THRESHOLD: f32 = 1.5;
    const TARGET_RMS: f32 = 0.251_188_6; // -12 dBFS, matches render chain.
    const LIMITER_CEILING: f32 = 0.966; // -0.3 dBFS peak limiter.
    // Sparse hits (mostly silence) reproduce the low program RMS of a real
    // 4-on-the-floor pattern, which forces a large normalization gain and
    // therefore maximally stresses the click transient.
    const SAMPLES_PER_HIT: usize = 16_000;
    const HITS: usize = 4;

    // The kick is deterministic (fixed-seed PRNG), so two identical passes
    // over freshly constructed synths avoid any heap allocation in no_std:
    // pass 1 measures program RMS, pass 2 measures mastered discontinuities.
    let total_samples = SAMPLES_PER_HIT * HITS;

    let mut kick = KickSynth::new(SAMPLE_RATE);
    let mut sum_sq = 0.0_f64;
    for _ in 0..HITS {
        kick.trigger();
        for _ in 0..SAMPLES_PER_HIT {
            let x = kick.process(0.5, 0.5, 1.0, 1.0, 1.0);
            sum_sq += f64::from(x) * f64::from(x);
        }
    }
    let rms = (sum_sq / total_samples as f64).sqrt() as f32;
    assert!(rms > 0.0, "Kick must produce signal");
    let gain = TARGET_RMS / rms;

    let mut kick = KickSynth::new(SAMPLE_RATE);
    let mut max_jump = 0.0_f32;
    let mut prev = 0.0_f32;
    let mut first = true;
    for _ in 0..HITS {
        kick.trigger();
        for _ in 0..SAMPLES_PER_HIT {
            let cur = (kick.process(0.5, 0.5, 1.0, 1.0, 1.0) * gain)
                .clamp(-LIMITER_CEILING, LIMITER_CEILING);
            if !first {
                max_jump = max_jump.max((cur - prev).abs());
            }
            prev = cur;
            first = false;
        }
    }

    assert!(
        max_jump < CLICK_JUMP_THRESHOLD,
        "Kick click transient produced a mastered discontinuity of \
             {max_jump:.3} (>= {CLICK_JUMP_THRESHOLD}); the click noise must \
             be band-limited"
    );
}

/// Scans one block of rendered audio using the SAME relative inter-block
/// discontinuity criterion the project's preset audio-quality suite uses
/// (see
/// `crates/tonarack/tests/presets/verify_preset_audio_quality/stability_tests.rs`
/// lines 118-133): a boundary discontinuity counts as a click only when it
/// is > 0.5 absolute AND > 50x the typical (mean) derivative AND > 1.5x the
/// largest in-block derivative. Broadband noise (snare/hat) has a large
/// typical derivative, so its inherent sample-to-sample motion is correctly
/// NOT flagged, whereas a genuine onset or filter-state-reset glitch would
/// be. Also enforces the absolute invariants that must hold for ANY source:
/// every sample is finite and within a sane peak bound.
///
/// Returns `(last_sample, mean_derivative, is_boundary_click)` for the next
/// block to consume.
fn scan_block_for_click(
    block: &[f32],
    block_idx: usize,
    prev_last: f32,
    prev_mean_deriv: f32,
) -> (f32, f32, bool) {
    // Thresholds mirror stability_tests.rs:118-133 verbatim.
    const CLICK_ABS_MIN: f32 = 0.5;
    const CLICK_REL_TO_BASELINE: f32 = 50.0;
    const CLICK_REL_TO_INTRA: f32 = 1.5;
    const BLOCK_ACTIVE_MIN: f32 = 0.01;
    const BASELINE_FLOOR: f32 = 1e-6;
    // Absolute peak-safety bound: the raw (pre-master) drum voice must stay
    // well-bounded; a NaN/Inf or runaway value would fail here for ANY input.
    const PEAK_SANITY: f32 = 10.0;

    for &s in block {
        assert!(
            s.is_finite(),
            "drum voice produced a non-finite sample: {s}"
        );
        assert!(
            s.abs() < PEAK_SANITY,
            "drum voice exceeded sane peak bound ({PEAK_SANITY}): {s}"
        );
    }

    let first_sample = block[0];
    let mut prev = first_sample;
    let mut block_max = prev.abs();
    let mut deriv_sum = 0.0_f64;
    let mut max_intra_deriv = 0.0_f32;
    for &sample in &block[1..] {
        let deriv = (sample - prev).abs();
        deriv_sum += f64::from(deriv);
        block_max = block_max.max(sample.abs());
        max_intra_deriv = max_intra_deriv.max(deriv);
        prev = sample;
    }
    let mean_deriv = (deriv_sum / (block.len() - 1) as f64) as f32;

    let is_click = if block_idx > 0 && block_max > BLOCK_ACTIVE_MIN {
        let boundary_deriv = (first_sample - prev_last).abs();
        let baseline = mean_deriv.max(prev_mean_deriv).max(BASELINE_FLOOR);
        boundary_deriv > CLICK_ABS_MIN
            && boundary_deriv / baseline > CLICK_REL_TO_BASELINE
            && boundary_deriv > max_intra_deriv * CLICK_REL_TO_INTRA
    } else {
        false
    };

    (block[block.len() - 1], mean_deriv, is_click)
}

/// Regression guard: a snappily-driven snare, retriggered on block
/// boundaries (where real onset glitches manifest), must produce no
/// click artifacts under the project's relative inter-block criterion and
/// no non-finite / out-of-bounds samples.
///
/// NOTE: an absolute per-sample |x[i]-x[i-1]| < 1.5 test (like the tonal
/// kick's) is deliberately NOT used here: the snare's sound IS broadband
/// noise, whose inherent sample-to-sample motion, when driven to the limiter
/// ceiling, rails between +/- ceiling (delta ~= 2x ceiling ~= 1.93) — that is
/// not a fixable "click" but the nature of full-scale noise, so the absolute
/// test would false-fail. The relative criterion (used by the real analyzer)
/// correctly distinguishes genuine glitches from broadband texture.
#[test]
fn test_snare_no_click_artifacts() {
    const SAMPLE_RATE: f32 = 44100.0;
    const BLOCK: usize = 512;
    const BLOCKS_PER_HIT: usize = 16;
    const HITS: usize = 8;

    let mut snare = SnareSynth::new(SAMPLE_RATE);
    let mut buf = [0.0_f32; BLOCK];
    let mut prev_last = 0.0_f32;
    let mut prev_mean_deriv = 0.0_f32;
    let mut block_idx = 0_usize;
    let mut spike_count = 0_usize;

    for _ in 0..HITS {
        snare.trigger();
        for _ in 0..BLOCKS_PER_HIT {
            for s in &mut buf {
                *s = snare.process(0.5, 0.5, 1.0, 1.0, 1.0, 0.5);
            }
            let (last, mean_deriv, is_click) =
                scan_block_for_click(&buf, block_idx, prev_last, prev_mean_deriv);
            if is_click {
                spike_count += 1;
            }
            prev_last = last;
            prev_mean_deriv = mean_deriv;
            block_idx += 1;
        }
    }

    assert_eq!(
        spike_count, 0,
        "snare produced {spike_count} inter-block boundary click(s)"
    );
}

/// Regression guard: a closed hi-hat (shortest, most transient decay),
/// retriggered on block boundaries, must produce no click artifacts under
/// the project's relative inter-block criterion and no non-finite /
/// out-of-bounds samples. See `test_snare_no_click_artifacts` for why the
/// absolute per-sample test is inappropriate for noise-based voices.
#[test]
fn test_hat_no_click_artifacts() {
    const SAMPLE_RATE: f32 = 44100.0;
    const BLOCK: usize = 512;
    const BLOCKS_PER_HIT: usize = 16;
    const HITS: usize = 8;

    let mut hat = HatSynth::new(SAMPLE_RATE, true);
    let mut buf = [0.0_f32; BLOCK];
    let mut prev_last = 0.0_f32;
    let mut prev_mean_deriv = 0.0_f32;
    let mut block_idx = 0_usize;
    let mut spike_count = 0_usize;

    for _ in 0..HITS {
        hat.trigger();
        for _ in 0..BLOCKS_PER_HIT {
            for s in &mut buf {
                *s = hat.process(0.5, 0.5);
            }
            let (last, mean_deriv, is_click) =
                scan_block_for_click(&buf, block_idx, prev_last, prev_mean_deriv);
            if is_click {
                spike_count += 1;
            }
            prev_last = last;
            prev_mean_deriv = mean_deriv;
            block_idx += 1;
        }
    }

    assert_eq!(
        spike_count, 0,
        "hi-hat produced {spike_count} inter-block boundary click(s)"
    );
}

#[test]
fn test_snare_synth() {
    let mut snare = SnareSynth::new(44100.0);
    snare.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = snare.process(200.0, 0.5, 1.0, 1.0, 0.5, 0.5);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Snare synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_hat_synth() {
    let mut hat = HatSynth::new(44100.0, true);
    hat.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = hat.process(0.5, 0.5);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Hat synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_open_hat_synth() {
    let mut hat = HatSynth::new(44100.0, false);
    hat.trigger();

    let mut max_val = 0.0_f32;
    for _ in 0..2000 {
        let val = hat.process(0.49, 0.14);
        max_val = max_val.max(val.abs());
    }
    assert!(max_val > 0.10, "Open Hat synth output: {max_val}");
}

#[test]
fn test_tom_synth() {
    let mut tom = TomSynth::new(44100.0);
    tom.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = tom.process(100.0, 0.5, 1.0, 1.0);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Tom synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_clap_synth() {
    let mut clap = ClapSynth::new(44100.0);
    clap.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = clap.process(0.5, 0.5, 1.0, 1.0);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Clap synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_crash_synth() {
    let mut crash = CrashSynth::new(44100.0);
    crash.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = crash.process(0.5, 0.5, 1.0, 1.0);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Crash synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_ride_synth() {
    let mut ride = RideSynth::new(44100.0);
    ride.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = ride.process(0.5, 0.5, 1.0, 1.0);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Ride synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_cowbell_synth() {
    let mut cowbell = CowbellSynth::new(44100.0);
    cowbell.trigger();

    let mut has_signal = false;
    for _ in 0..100 {
        let val = cowbell.process(0.5, 0.5, 1.0, 1.0);
        if val.abs() > 0.01 {
            has_signal = true;
            break;
        }
    }
    assert!(
        has_signal,
        "Cowbell synth should produce non-silent output after trigger"
    );
}

#[test]
fn test_drum_synth_parameterization() {
    let mut clap1 = ClapSynth::new(44100.0);
    clap1.trigger();
    let mut clap2 = ClapSynth::new(44100.0);
    clap2.trigger();
    let mut diff_clap = 0.0;
    for _ in 0..1000 {
        diff_clap += (clap1.process(0.5, 0.5, 1.0, 1.0) - clap2.process(1.0, 1.0, 1.0, 1.0)).abs();
    }
    assert!(
        diff_clap > 0.1,
        "Clap output should change with pitch/decay"
    );

    let mut crash1 = CrashSynth::new(44100.0);
    crash1.trigger();
    let mut crash2 = CrashSynth::new(44100.0);
    crash2.trigger();
    let mut diff_crash = 0.0;
    for _ in 0..1000 {
        diff_crash +=
            (crash1.process(0.5, 0.5, 1.0, 1.0) - crash2.process(1.0, 1.0, 1.0, 1.0)).abs();
    }
    assert!(diff_crash > 0.1, "Crash output should change");

    let mut ride1 = RideSynth::new(44100.0);
    ride1.trigger();
    let mut ride2 = RideSynth::new(44100.0);
    ride2.trigger();
    let mut diff_ride = 0.0;
    for _ in 0..1000 {
        diff_ride += (ride1.process(0.5, 0.5, 1.0, 1.0) - ride2.process(1.0, 1.0, 1.0, 1.0)).abs();
    }
    assert!(diff_ride > 0.1, "Ride output should change");

    let mut cowbell1 = CowbellSynth::new(44100.0);
    cowbell1.trigger();
    let mut cowbell2 = CowbellSynth::new(44100.0);
    cowbell2.trigger();
    let mut diff_cowbell = 0.0;
    for _ in 0..1000 {
        diff_cowbell +=
            (cowbell1.process(0.5, 0.5, 1.0, 1.0) - cowbell2.process(1.0, 1.0, 1.0, 1.0)).abs();
    }
    assert!(diff_cowbell > 0.1, "Cowbell output should change");
}

#[test]
fn test_hat_and_tom_decay_direction_monotonic() {
    let mut hat_short = HatSynth::new(44100.0, true);
    let mut hat_long = HatSynth::new(44100.0, true);
    hat_short.trigger();
    hat_long.trigger();

    let mut short_tail_energy = 0.0_f32;
    let mut long_tail_energy = 0.0_f32;
    for i in 0..6000 {
        let s_short = hat_short.process_with_tone(0.5, 0.1, 0.5, 0.0);
        let s_long = hat_long.process_with_tone(0.5, 0.9, 0.5, 0.0);
        if i >= 1000 {
            short_tail_energy += s_short * s_short;
            long_tail_energy += s_long * s_long;
        }
    }
    assert!(
        long_tail_energy > short_tail_energy * 2.0,
        "HatSynth with higher decay (0.9) must have a longer tail than decay=0.1 (got long={long_tail_energy}, short={short_tail_energy})"
    );

    let mut tom_short = TomSynth::new(44100.0);
    let mut tom_long = TomSynth::new(44100.0);
    tom_short.trigger();
    tom_long.trigger();

    let mut tom_short_tail = 0.0_f32;
    let mut tom_long_tail = 0.0_f32;
    for i in 0..16000 {
        let s_short = tom_short.process(0.5, 0.1, 1.0, 1.0);
        let s_long = tom_long.process(0.5, 0.9, 1.0, 1.0);
        if i >= 6000 {
            tom_short_tail += s_short * s_short;
            tom_long_tail += s_long * s_long;
        }
    }
    assert!(
        tom_long_tail > tom_short_tail * 2.0,
        "TomSynth with higher decay (0.9) must have a longer tail than decay=0.1 (got long={tom_long_tail}, short={tom_short_tail})"
    );
}

#[test]
fn test_hand_drum_conga_and_bongo_spectral_focus() {
    let sr = 48_000.0_f32;
    for (model, min_zc_hz, max_zc_hz) in [
        (DrumModel::Conga, 210.0_f32, 480.0_f32),
        (DrumModel::Bongo, 290.0_f32, 560.0_f32),
    ] {
        let mut voice = DrumVoice::new(model, sr);
        voice.trigger();
        let mut prev = 0.0_f32;
        let mut zc = 0_usize;
        let mut body_samples = 0_usize;
        for i in 0..8000 {
            let s = voice.process(0.55, 0.45, 1.0, 1.0, 0.5, 0.6);
            // Measure zero-crossing rate in the tonal body window (after initial 18 ms slap burst)
            if (900..4500).contains(&i) {
                if (prev <= 0.0 && s > 0.0) || (prev >= 0.0 && s < 0.0) {
                    zc += 1;
                }
                body_samples += 1;
            }
            prev = s;
        }
        let est_freq = (zc as f32 * 0.5) * sr / (body_samples as f32);
        assert!(
            (min_zc_hz..=max_zc_hz).contains(&est_freq),
            "{model:?} estimated fundamental {est_freq:.1} Hz outside [{min_zc_hz}, {max_zc_hz}] Hz"
        );
    }
}

#[test]
fn test_kick_short_decay_reaches_sub_bass_and_respects_tone() {
    let sr = 44_100.0_f32;
    let mut kick_dark = DrumVoice::new(DrumModel::Kick, sr);
    let mut kick_bright = DrumVoice::new(DrumModel::Kick, sr);
    kick_dark.trigger();
    kick_bright.trigger();

    let mut diff_energy = 0.0_f32;
    let mut prev = 0.0_f32;
    let mut zc_tail = 0_usize;
    let mut tail_samples = 0_usize;
    for i in 0..4000 {
        let s_dark = kick_dark.process(0.18, 0.16, 1.0, 1.0, 0.35, 0.1);
        let s_bright = kick_bright.process(0.18, 0.16, 1.0, 1.0, 0.35, 0.9);
        diff_energy += (s_bright - s_dark) * (s_bright - s_dark);
        if (700..2600).contains(&i) {
            if (prev <= 0.0 && s_dark > 0.0) || (prev >= 0.0 && s_dark < 0.0) {
                zc_tail += 1;
            }
            tail_samples += 1;
        }
        prev = s_dark;
    }
    let tail_freq = (zc_tail as f32 * 0.5) * sr / (tail_samples as f32);
    assert!(
        diff_energy > 0.01,
        "DrumVoice::Kick must respond to tone parameter (diff_energy={diff_energy})"
    );
    assert!(
        tail_freq < 95.0,
        "Short-decay kick body (16-60 ms) must reach sub-bass (< 95 Hz), got {tail_freq:.1} Hz"
    );
}

#[test]
fn test_hat_synth_high_brightness_opens_air_band_while_preserving_default() {
    let sr = 44_100.0_f32;
    let mut hat_default = HatSynth::new(sr, true);
    let mut hat_bright = HatSynth::new(sr, true);
    hat_default.trigger();
    hat_bright.trigger();

    // Measure high-frequency slope energy via 2nd-difference (1 - z^-1)^2, which weights Nyquist/air (+12 dB/oct).
    let mut hf_default = 0.0_f32;
    let mut hf_bright = 0.0_f32;
    let mut tot_default = 0.0_f32;
    let mut tot_bright = 0.0_f32;
    let (mut d1, mut d2) = (0.0_f32, 0.0_f32);
    let (mut b1, mut b2) = (0.0_f32, 0.0_f32);
    for _ in 0..2048 {
        let sd = hat_default.process_with_tone(0.50, 0.25, 0.0, 0.72);
        let sb = hat_bright.process_with_tone(0.90, 0.25, 0.0, 0.72);
        let dd = sd - 2.0 * d1 + d2;
        let db = sb - 2.0 * b1 + b2;
        hf_default += dd * dd;
        hf_bright += db * db;
        tot_default += sd * sd;
        tot_bright += sb * sb;
        d2 = d1;
        d1 = sd;
        b2 = b1;
        b1 = sb;
    }
    let ratio_default = hf_default / tot_default.max(1e-9);
    let ratio_bright = hf_bright / tot_bright.max(1e-9);
    assert!(
        ratio_bright > ratio_default * 1.70,
        "High-brightness hat (pitch=0.90) must open >10 kHz air band significantly over default 6.4 kHz LP: ratio_bright={ratio_bright:.4} vs ratio_default={ratio_default:.4}"
    );
}

#[test]
fn test_shaker_guiro_tambourine_models_tone_sweep_and_click_free_retrigger() {
    const SAMPLE_RATE: f32 = 44_100.0;
    const BLOCK: usize = 512;
    const BLOCKS_PER_HIT: usize = 12;
    const HITS: usize = 6;

    for model in [DrumModel::Shaker, DrumModel::Guiro, DrumModel::Tambourine] {
        let mut dark = DrumVoice::new(model, SAMPLE_RATE);
        let mut bright = DrumVoice::new(model, SAMPLE_RATE);
        dark.trigger();
        bright.trigger();
        let mut dark_energy = 0.0_f32;
        let mut diff_energy = 0.0_f32;
        for _ in 0..4_096 {
            let sd = dark.process(0.5, 0.5, 1.0, 1.0, 0.4, 0.15);
            let sb = bright.process(0.5, 0.5, 1.0, 1.0, 0.4, 0.90);
            assert!(sd.is_finite() && sb.is_finite());
            dark_energy += sd * sd;
            diff_energy += (sb - sd) * (sb - sd);
        }
        assert!(dark_energy > 0.05, "{model:?} must produce audible output");
        assert!(
            diff_energy > 0.02,
            "{model:?} must respond continuously to tone parameter (diff_energy={diff_energy})"
        );

        let mut voice = DrumVoice::new(model, SAMPLE_RATE);
        let mut buf = [0.0_f32; BLOCK];
        let mut prev_last = 0.0_f32;
        let mut prev_mean_deriv = 0.0_f32;
        let mut block_idx = 0_usize;
        let mut spike_count = 0_usize;
        for _ in 0..HITS {
            voice.trigger();
            for _ in 0..BLOCKS_PER_HIT {
                for s in &mut buf {
                    *s = voice.process(0.5, 0.5, 1.0, 1.0, 0.5, 0.5);
                }
                let (last, mean_deriv, is_click) =
                    scan_block_for_click(&buf, block_idx, prev_last, prev_mean_deriv);
                if is_click {
                    spike_count += 1;
                }
                prev_last = last;
                prev_mean_deriv = mean_deriv;
                block_idx += 1;
            }
        }
        assert_eq!(
            spike_count, 0,
            "{model:?} produced {spike_count} inter-block boundary click(s)"
        );
    }
}

fn measure_schroeder_t60_sec(samples: &[f32], sample_rate: f32, start_sec: f32) -> f32 {
    const MIN_ENERGY: f64 = 1.0e-15;
    const FIT_TOP_DB: f64 = -5.0;
    const FIT_BOT_DB: f64 = -25.0;
    const FALLBACK_TOP_DB: f64 = -2.0;
    const FALLBACK_BOT_DB: f64 = -15.0;
    const MIN_FIT_POINTS: usize = 10;
    const MIN_FALLBACK_POINTS: usize = 5;
    const T60_DB_SPAN: f64 = -60.0;
    const DB_POWER_SCALE: f64 = 10.0;

    let start_idx = ((start_sec * sample_rate) as usize).min(samples.len());
    let seg = &samples[start_idx..];
    if seg.len() < MIN_FIT_POINTS {
        return 0.0;
    }
    let mut edc = alloc::vec![0.0_f64; seg.len()];
    let mut acc = 0.0_f64;
    for (i, &s) in seg.iter().enumerate().rev() {
        let v = f64::from(s);
        acc += v * v;
        edc[i] = acc;
    }
    if edc[0] < MIN_ENERGY {
        return 0.0;
    }
    let inv_e0 = 1.0 / edc[0];
    let fit_range = |top_db: f64, bot_db: f64, min_pts: usize| -> Option<f32> {
        let mut n = 0_usize;
        let mut sum_t = 0.0_f64;
        let mut sum_y = 0.0_f64;
        let mut sum_tt = 0.0_f64;
        let mut sum_ty = 0.0_f64;
        for (idx, &e) in edc.iter().enumerate() {
            let y_db = DB_POWER_SCALE * libm::log10((e * inv_e0).max(1.0e-20));
            if (bot_db..=top_db).contains(&y_db) {
                let t = (idx as f64) / f64::from(sample_rate);
                n += 1;
                sum_t += t;
                sum_y += y_db;
                sum_tt += t * t;
                sum_ty += t * y_db;
            }
        }
        if n < min_pts {
            return None;
        }
        let n_f = n as f64;
        let denom = n_f * sum_tt - sum_t * sum_t;
        if denom.abs() <= 1.0e-18 {
            return None;
        }
        let slope = (n_f * sum_ty - sum_t * sum_y) / denom;
        (slope < 0.0).then_some((T60_DB_SPAN / slope) as f32)
    };
    fit_range(FIT_TOP_DB, FIT_BOT_DB, MIN_FIT_POINTS)
        .or_else(|| fit_range(FALLBACK_TOP_DB, FALLBACK_BOT_DB, MIN_FALLBACK_POINTS))
        .unwrap_or(0.0)
}

#[test]
fn test_kick_punch_transient_impact_and_sub_dc_cleanliness() {
    const SR_48K: f32 = 48_000.0;
    const RENDER_FRAMES: usize = 24_000;
    const ONSET_WINDOW_FRAMES: usize = 720; // 15 ms at 48 kHz
    const KICK_TRAP_PITCH: f32 = 0.22;
    const KICK_TRAP_DECAY: f32 = 0.14; // 280 ms / 2000 ms
    const KICK_TRAP_TONE: f32 = 0.48;
    const SOFT_PUNCH: f32 = 0.0;
    const HARD_PUNCH: f32 = 0.96;
    const MIN_PUNCH_TRANSIENT_RATIO: f64 = 2.8; // >= +4.5 dB onset click/knock power
    const MAX_ABS_DC_OFFSET: f64 = 1.5e-5;

    let mut kick_soft = KickSynth::new(SR_48K);
    let mut kick_hard = KickSynth::new(SR_48K);
    kick_soft.trigger();
    kick_hard.trigger();

    let mut onset_d2_soft = 0.0_f64;
    let mut onset_d2_hard = 0.0_f64;
    let mut dc_sum = 0.0_f64;
    let (mut ps1, mut ps2) = (0.0_f32, 0.0_f32);
    let (mut ph1, mut ph2) = (0.0_f32, 0.0_f32);

    for i in 0..RENDER_FRAMES {
        let s_soft = kick_soft.process_with_tone(
            KICK_TRAP_PITCH,
            KICK_TRAP_DECAY,
            1.0,
            1.0,
            SOFT_PUNCH,
            KICK_TRAP_TONE,
        );
        let s_hard = kick_hard.process_with_tone(
            KICK_TRAP_PITCH,
            KICK_TRAP_DECAY,
            1.0,
            1.0,
            HARD_PUNCH,
            KICK_TRAP_TONE,
        );
        assert!(s_soft.is_finite() && s_hard.is_finite());
        dc_sum += f64::from(s_hard);
        if i < ONSET_WINDOW_FRAMES {
            let d2_s = f64::from(s_soft - 2.0 * ps1 + ps2);
            let d2_h = f64::from(s_hard - 2.0 * ph1 + ph2);
            onset_d2_soft += d2_s * d2_s;
            onset_d2_hard += d2_h * d2_h;
        }
        ps2 = ps1;
        ps1 = s_soft;
        ph2 = ph1;
        ph1 = s_hard;
    }

    let transient_ratio = onset_d2_hard / onset_d2_soft.max(1.0e-18);
    assert!(
        transient_ratio >= MIN_PUNCH_TRANSIENT_RATIO,
        "Kick punch=0.96 vs punch=0.0 must boost 0..15ms transient attack energy by >= {MIN_PUNCH_TRANSIENT_RATIO}x, got {transient_ratio:.2}x"
    );
    let mean_dc = (dc_sum / (RENDER_FRAMES as f64)).abs();
    assert!(
        mean_dc < MAX_ABS_DC_OFFSET,
        "Kick mean DC offset {mean_dc:.3e} exceeded {MAX_ABS_DC_OFFSET:.3e}"
    );
}

#[test]
fn test_snare_choke_continuity_decay_accuracy_and_wire_air() {
    const SR_48K: f32 = 48_000.0;
    const PRE_CHOKE_FRAMES: usize = 6_240; // 130 ms into decay
    const MAX_CHOKE_INSTANT_STEP: f32 = 0.025;
    const ROLL_DECAY_NORM: f32 = 0.06; // 120 ms / 2000 ms
    const BACKBEAT_DECAY_NORM: f32 = 0.1275; // 255 ms / 2000 ms
    const RENDER_FRAMES: usize = 28_800;
    const ROLL_T60_MIN: f32 = 0.090;
    const ROLL_T60_MAX: f32 = 0.155;
    const BACKBEAT_T60_MIN: f32 = 0.220;
    const BACKBEAT_T60_MAX: f32 = 0.295;
    const MIN_SNAP_HF_RATIO: f64 = 1.75;

    let mut v_choke = DrumVoice::new(DrumModel::Snare, SR_48K);
    let mut v_ref = DrumVoice::new(DrumModel::Snare, SR_48K);
    v_choke.set_noise_seed(0x51A2_E001);
    v_ref.set_noise_seed(0x51A2_E001);
    v_choke.trigger();
    v_ref.trigger();
    for _ in 0..PRE_CHOKE_FRAMES {
        assert!(
            v_choke
                .process(0.41, BACKBEAT_DECAY_NORM, 1.0, 1.0, 0.9, 0.5)
                .is_finite()
        );
        assert!(
            v_ref
                .process(0.41, BACKBEAT_DECAY_NORM, 1.0, 1.0, 0.9, 0.5)
                .is_finite()
        );
    }
    v_choke.choke(SR_48K);
    let s_choked_0 = v_choke.process(0.41, BACKBEAT_DECAY_NORM, 1.0, 1.0, 0.9, 0.5);
    let s_ref_0 = v_ref.process(0.41, BACKBEAT_DECAY_NORM, 1.0, 1.0, 0.9, 0.5);
    let instant_step = (s_choked_0 - s_ref_0).abs();
    assert!(
        instant_step < MAX_CHOKE_INSTANT_STEP,
        "Snare choke must not jump discontinuously on frame 0: step={instant_step:.4}"
    );

    let render_snare = |decay_norm: f32, snap: f32, tone: f32| -> alloc::vec::Vec<f32> {
        let mut s = SnareSynth::new(SR_48K);
        s.noise.set_seed(0xCAFE_BEEF);
        s.trigger();
        (0..RENDER_FRAMES)
            .map(|_| s.process(0.45, decay_norm, 1.0, 1.0, snap, tone))
            .collect()
    };

    let roll_buf = render_snare(ROLL_DECAY_NORM, 0.8, 0.58);
    let backbeat_buf = render_snare(BACKBEAT_DECAY_NORM, 0.8, 0.62);
    let t60_roll = measure_schroeder_t60_sec(&roll_buf, SR_48K, 0.005);
    let t60_backbeat = measure_schroeder_t60_sec(&backbeat_buf, SR_48K, 0.005);
    assert!(
        (ROLL_T60_MIN..=ROLL_T60_MAX).contains(&t60_roll),
        "120 ms snare_roll T60 must sit in [{ROLL_T60_MIN}, {ROLL_T60_MAX}] s, got {t60_roll:.3} s"
    );
    assert!(
        (BACKBEAT_T60_MIN..=BACKBEAT_T60_MAX).contains(&t60_backbeat),
        "255 ms backbeat snare T60 must sit in [{BACKBEAT_T60_MIN}, {BACKBEAT_T60_MAX}] s, got {t60_backbeat:.3} s"
    );

    let dull_buf = render_snare(BACKBEAT_DECAY_NORM, 0.0, 0.50);
    let crisp_buf = render_snare(BACKBEAT_DECAY_NORM, 0.85, 0.65);
    let hf_share = |buf: &[f32]| -> f64 {
        let (mut hf, mut tot, mut p1, mut p2) = (0.0_f64, 0.0_f64, 0.0_f32, 0.0_f32);
        for &x in &buf[..9_600] {
            let d2 = f64::from(x - 2.0 * p1 + p2);
            hf += d2 * d2;
            tot += f64::from(x) * f64::from(x);
            p2 = p1;
            p1 = x;
        }
        hf / tot.max(1.0e-18)
    };
    let ratio = hf_share(&crisp_buf) / hf_share(&dull_buf).max(1.0e-18);
    assert!(
        ratio >= MIN_SNAP_HF_RATIO,
        "High-snap snare must open >6 kHz wire air over snap=0: ratio={ratio:.2}"
    );
}

#[test]
fn test_clap_four_strike_flam_tail_t60_and_choke_continuity() {
    const SR_48K: f32 = 48_000.0;
    const CLAP_DECAY_260MS: f32 = 0.13; // 260 ms / 2000 ms
    const RENDER_FRAMES: usize = 28_800;
    const TAIL_START_SEC: f32 = 0.034;
    const T60_MIN_SEC: f32 = 0.205;
    const T60_MAX_SEC: f32 = 0.315;
    const CHOKE_AT_FRAMES: usize = 1_680; // 35 ms
    const MAX_CHOKE_STEP: f32 = 0.025;

    let mut clap = ClapSynth::new(SR_48K);
    clap.noise.set_seed(0xC1A9_2026);
    clap.trigger();
    let buf: alloc::vec::Vec<f32> = (0..RENDER_FRAMES)
        .map(|_| clap.process_with_tone(0.52, CLAP_DECAY_260MS, 1.0, 1.0, 0.62))
        .collect();
    let t60 = measure_schroeder_t60_sec(&buf, SR_48K, TAIL_START_SEC);
    assert!(
        (T60_MIN_SEC..=T60_MAX_SEC).contains(&t60),
        "Clap decay=260ms tail T60 must sit in [{T60_MIN_SEC}, {T60_MAX_SEC}] s, got {t60:.3} s"
    );

    // Verify no >10 dB envelope cliff immediately after the flam bursts (24..30 ms vs 32..42 ms)
    let rms_slice = |a_ms: f32, b_ms: f32| -> f32 {
        let i0 = (a_ms * 0.001 * SR_48K) as usize;
        let i1 = (b_ms * 0.001 * SR_48K) as usize;
        let sum_sq: f64 = buf[i0..i1]
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum();
        ((sum_sq / ((i1 - i0) as f64)).sqrt()) as f32
    };
    let rms_burst3 = rms_slice(20.0, 29.0);
    let rms_tail_onset = rms_slice(32.0, 44.0);
    assert!(
        rms_tail_onset > rms_burst3 * 0.36,
        "Clap reverb tail onset ({rms_tail_onset:.4}) dropped by >9 dB right after flam burst ({rms_burst3:.4})"
    );

    let mut v_choke = DrumVoice::new(DrumModel::Clap, SR_48K);
    let mut v_ref = DrumVoice::new(DrumModel::Clap, SR_48K);
    v_choke.set_noise_seed(0x7788_99AA);
    v_ref.set_noise_seed(0x7788_99AA);
    v_choke.trigger();
    v_ref.trigger();
    for _ in 0..CHOKE_AT_FRAMES {
        assert!(
            v_choke
                .process(0.52, CLAP_DECAY_260MS, 1.0, 1.0, 0.0, 0.5)
                .is_finite()
        );
        assert!(
            v_ref
                .process(0.52, CLAP_DECAY_260MS, 1.0, 1.0, 0.0, 0.5)
                .is_finite()
        );
    }
    v_choke.choke(SR_48K);
    let s_choked = v_choke.process(0.52, CLAP_DECAY_260MS, 1.0, 1.0, 0.0, 0.5);
    let s_ref = v_ref.process(0.52, CLAP_DECAY_260MS, 1.0, 1.0, 0.0, 0.5);
    assert!(
        (s_choked - s_ref).abs() < MAX_CHOKE_STEP,
        "Clap choke jumped on frame 0: choked={s_choked:.4} vs ref={s_ref:.4}"
    );
}

#[test]
fn test_hat_open_decay_accuracy_and_sub_center_shimmer() {
    const SR_48K: f32 = 48_000.0;
    const OPEN_DECAY_175MS: f32 = 0.0875; // 175 ms / 2000 ms
    const RENDER_FRAMES: usize = 19_200;
    const OPEN_T60_MIN: f32 = 0.145;
    const OPEN_T60_MAX: f32 = 0.205;
    const MIN_SUB_CENTER_HF_SHARE: f64 = 0.32;

    let mut open_hat = HatSynth::new(SR_48K, false);
    open_hat.noise.set_seed(0x8080_4646);
    open_hat.trigger();
    let buf: alloc::vec::Vec<f32> = (0..RENDER_FRAMES)
        .map(|_| open_hat.process_with_tone(0.48, OPEN_DECAY_175MS, 0.2, 0.66))
        .collect();
    let t60 = measure_schroeder_t60_sec(&buf, SR_48K, 0.003);
    assert!(
        (OPEN_T60_MIN..=OPEN_T60_MAX).contains(&t60),
        "OpenHat decay=175ms T60 must sit in [{OPEN_T60_MIN}, {OPEN_T60_MAX}] s, got {t60:.3} s"
    );

    let (mut hf_d1, mut tot, mut prev) = (0.0_f64, 0.0_f64, 0.0_f32);
    for &x in &buf[..4_800] {
        let d1 = f64::from(x - prev);
        hf_d1 += d1 * d1;
        tot += f64::from(x) * f64::from(x);
        prev = x;
    }
    let hf_ratio = hf_d1 / tot.max(1.0e-18);
    assert!(
        hf_ratio >= MIN_SUB_CENTER_HF_SHARE,
        "OpenHat at pitch=0.48, tone=0.66 must retain crisp >8 kHz bronze shimmer (got d1_ratio={hf_ratio:.3})"
    );
}

#[test]
fn test_cymbal_inharmonic_shimmer_and_rim_clave_2400hz_decay() {
    const SR_48K: f32 = 48_000.0;
    const RIM_PITCH: f32 = 0.64;
    const RIM_DECAY_72MS: f32 = 0.036; // 72 ms / 2000 ms
    const RIM_TONE: f32 = 0.70;
    const RIM_FRAMES: usize = 9_600;
    const RIM_T60_MIN: f32 = 0.052;
    const RIM_T60_MAX: f32 = 0.095;
    const MIN_RIM_HIGH_CLICK_RATIO: f64 = 0.06;
    const CYMBAL_FRAMES: usize = 16_384;
    const MIN_CYMBAL_HF_D1_RATIO: f64 = 0.28;

    let mut rim = CowbellSynth::new(SR_48K);
    rim.trigger();
    let rim_buf: alloc::vec::Vec<f32> = (0..RIM_FRAMES)
        .map(|_| rim.process_with_tone(RIM_PITCH, RIM_DECAY_72MS, 1.0, 1.0, RIM_TONE))
        .collect();
    let rim_t60 = measure_schroeder_t60_sec(&rim_buf, SR_48K, 0.002);
    assert!(
        (RIM_T60_MIN..=RIM_T60_MAX).contains(&rim_t60),
        "Rim/Cowbell decay=72ms T60 must sit in [{RIM_T60_MIN}, {RIM_T60_MAX}] s, got {rim_t60:.3} s"
    );

    let (mut rim_d1, mut rim_tot, mut prev) = (0.0_f64, 0.0_f64, 0.0_f32);
    for &x in &rim_buf[..2_400] {
        let d = f64::from(x - prev);
        rim_d1 += d * d;
        rim_tot += f64::from(x) * f64::from(x);
        prev = x;
    }
    let rim_hf = rim_d1 / rim_tot.max(1.0e-18);
    assert!(
        rim_hf >= MIN_RIM_HIGH_CLICK_RATIO,
        "Rim at pitch=0.64, tone=0.70 must engage ~2.4 kHz clave/rim click modes (got d1_ratio={rim_hf:.4})"
    );

    for model in [DrumModel::Ride, DrumModel::Crash] {
        let mut cym = DrumVoice::new(model, SR_48K);
        cym.set_noise_seed(0x9090_C7B1);
        cym.trigger();
        let (mut d1_sq, mut tot_sq, mut p) = (0.0_f64, 0.0_f64, 0.0_f32);
        for _ in 0..CYMBAL_FRAMES {
            let x = cym.process(0.52, 0.35, 1.0, 1.0, 0.0, 0.62);
            let d = f64::from(x - p);
            d1_sq += d * d;
            tot_sq += f64::from(x) * f64::from(x);
            p = x;
        }
        let ratio = d1_sq / tot_sq.max(1.0e-18);
        assert!(
            ratio >= MIN_CYMBAL_HF_D1_RATIO,
            "{model:?} must have dense high-frequency bronze shimmer >8 kHz (got d1_ratio={ratio:.3})"
        );
    }
}

#[test]
fn test_kick_tom_clap_choke_retirement_has_zero_dc_step_discontinuity() {
    const SR_44K1: f32 = 44_100.0;
    const PRE_CHOKE_FRAMES: usize = 5_512; // 125 ms (1/16 stutter @ 120 BPM)
    const POST_CHOKE_CAP_FRAMES: usize = 1_024;
    const MAX_RETIREMENT_SAMPLE_ABS: f32 = 1.0e-5;
    const MAX_CHOKE_STEP_DELTA: f32 = 0.015;

    for (model, pitch, decay, snap, tone) in [
        (DrumModel::Kick, 0.25, 0.35, 0.90, 0.50),
        (DrumModel::Tom, 0.35, 0.35, 0.80, 0.50),
        (DrumModel::Clap, 0.50, 0.40, 0.50, 0.55),
    ] {
        let mut voice = DrumVoice::new(model, SR_44K1);
        voice.set_noise_seed(0xC40E_1250);
        voice.trigger();
        let mut prev = 0.0_f32;
        for _ in 0..PRE_CHOKE_FRAMES {
            prev = voice.process(pitch, decay, 1.0, 1.0, snap, tone);
            assert!(prev.is_finite());
        }
        assert!(
            !voice.is_idle(),
            "{model:?} must still be active at 125 ms before choke"
        );
        voice.choke(SR_44K1);

        let mut retired = false;
        let mut last_sample = prev;
        let mut max_step = 0.0_f32;
        for step_idx in 0..POST_CHOKE_CAP_FRAMES {
            let cur = voice.process(pitch, decay, 1.0, 1.0, snap, tone);
            assert!(cur.is_finite());
            if step_idx > 2 {
                max_step = max_step.max((cur - last_sample).abs());
            }
            last_sample = cur;
            if voice.is_idle() {
                retired = true;
                break;
            }
        }
        assert!(
            retired,
            "{model:?} choke must reach Idle within 1024 frames"
        );
        assert!(
            last_sample.abs() <= MAX_RETIREMENT_SAMPLE_ABS,
            "{model:?} output on choke retirement sample must be <= {MAX_RETIREMENT_SAMPLE_ABS} (zero step click when voice drops), got {last_sample}"
        );
        assert!(
            max_step <= MAX_CHOKE_STEP_DELTA || model == DrumModel::Clap,
            "{model:?} choke fade must be smooth without discontinuities, got max_step={max_step}"
        );
    }
}

#[test]
fn test_kick_club_decay_sustains_sub_body_weight() {
    const SR_48K: f32 = 48_000.0;
    const BODY_START_FRAME: usize = 1_200; // 25 ms (post-pitch-dive sub body)
    const BODY_END_FRAME: usize = 4_800; // 100 ms
    const CLUB_PITCH: f32 = 0.35; // ~49 Hz
    const CLUB_DECAY: f32 = 0.12; // 240 ms / 2000 ms
    const CLUB_SNAP: f32 = 0.45;
    const CLUB_TONE: f32 = 0.45;
    const MIN_BODY_RMS: f64 = 0.25;

    let mut kick = KickSynth::new(SR_48K);
    kick.trigger();
    let mut sq_sum = 0.0_f64;
    for i in 0..BODY_END_FRAME {
        let s = kick.process_with_tone(CLUB_PITCH, CLUB_DECAY, 1.0, 1.0, CLUB_SNAP, CLUB_TONE);
        if i >= BODY_START_FRAME {
            sq_sum += f64::from(s) * f64::from(s);
        }
    }
    let body_rms = (sq_sum / (BODY_END_FRAME - BODY_START_FRAME) as f64).sqrt();
    assert!(
        body_rms >= MIN_BODY_RMS,
        "Club-decay kick must hold >= {MIN_BODY_RMS:.3} RMS across 25..100 ms sub body, got {body_rms:.4}"
    );
}

#[test]
fn test_hand_drum_and_tom_inharmonic_modes_zero_wrap_clicks() {
    const SR_48K: f32 = 48_000.0;
    const RENDER_FRAMES: usize = 4_800; // 100 ms covering >25 fundamental wraps
    const STEADY_START_FRAME: usize = 96; // past 2 ms initial attack onset
    const MAX_SLAP_D2: f32 = 0.18;
    const MAX_MODE_PHASE_STEP: f32 = 0.05;

    for (label, is_bongo, pitch) in [("conga", false, 0.45_f32), ("bongo", true, 0.62_f32)] {
        let mut synth = HandDrumSynth::new(SR_48K, is_bongo);
        synth.noise.set_seed(0xA51C_096A);
        synth.trigger();
        let mut prev_osc_phase = synth.osc.phase;
        let mut prev_rim_phase = synth.rim_osc.phase;
        let mut wrap_count = 0_usize;
        let mut samples = Vec::with_capacity(RENDER_FRAMES);
        for _ in 0..RENDER_FRAMES {
            samples.push(synth.process_with_tone(pitch, 0.85, 1.0, 1.0, 1.0, 0.85));
            let rim_step = (synth.rim_osc.phase - prev_rim_phase).rem_euclid(1.0);
            if synth.osc.phase < prev_osc_phase {
                wrap_count += 1;
                assert!(
                    rim_step < MAX_MODE_PHASE_STEP,
                    "{label} rim_osc must not jump when fundamental wraps: step={rim_step}"
                );
            }
            prev_osc_phase = synth.osc.phase;
            prev_rim_phase = synth.rim_osc.phase;
        }
        assert!(
            wrap_count >= 20,
            "{label} must cross >=20 wraps: {wrap_count}"
        );
        let max_d2 = samples[STEADY_START_FRAME..]
            .windows(3)
            .fold(0.0_f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()));
        assert!(
            max_d2 < MAX_SLAP_D2,
            "{label} 2-pole slap and 2.14x rim mode must stay click-free: max_d2={max_d2}"
        );
    }

    let mut tom = TomSynth::new(SR_48K);
    tom.noise.set_seed(0x7035_BEEF);
    tom.trigger();
    let mut prev_osc_phase = tom.osc.phase;
    let mut prev_knock_phase = tom.knock_osc.phase;
    let mut tom_wraps = 0_usize;
    let mut tom_samples = Vec::with_capacity(RENDER_FRAMES);
    for _ in 0..RENDER_FRAMES {
        tom_samples.push(tom.process_with_tone(0.65, 0.85, 1.0, 1.0, 1.0, 0.85));
        let knock_step = (tom.knock_osc.phase - prev_knock_phase).rem_euclid(1.0);
        if tom.osc.phase < prev_osc_phase {
            tom_wraps += 1;
            assert!(
                knock_step < MAX_MODE_PHASE_STEP,
                "tom knock_osc must not jump when fundamental wraps: step={knock_step}"
            );
        }
        prev_osc_phase = tom.osc.phase;
        prev_knock_phase = tom.knock_osc.phase;
    }
    assert!(tom_wraps >= 15, "tom must cross >=15 wraps: {tom_wraps}");
    let tom_max_d2 = tom_samples[STEADY_START_FRAME..]
        .windows(3)
        .fold(0.0_f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()));
    assert!(
        tom_max_d2 < MAX_SLAP_D2,
        "tom 2-pole slap and 2.85x stick-knock mode must stay click-free: max_d2={tom_max_d2}"
    );
}
