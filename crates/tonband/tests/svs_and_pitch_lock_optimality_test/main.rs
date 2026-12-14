//! Gate R & production optimality tests for:
//! 1. Pure-Rust `TechSinger` + `HifiGAN_NSF` Singing Voice Synthesis (`SVS`) discovery & 2-octave singing
//! 2. `PitchLockNode` true glottal-epoch-locked formant preservation (`formant_preserve = 1.0` vs `0.0`)
//! 3. `PitchLockNode` unvoiced sibilant (`/s/`) dry-bypass preservation during active pitch shifts

#![cfg(feature = "all_modules")]

mod gate_r_svs;
mod helpers;

use std::path::Path;

use helpers::{
    CENTS_PER_OCTAVE, ENV_LOCK, SAMPLE_RATE_44K, ScopedEnv, check_svs_weights_or_require_env,
    goertzel_power, run_pitch_lock_mono, run_pitch_lock_mono_with_mix, spectral_centroid_in_band,
    synth_formant_glottal_vowel,
};
use tonband::{
    dsp::vocal_synth::{
        ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SungSyllableNote, VoicePreset, VoiceSynthConfig,
        VoiceSynthModel, is_ferrislm_available, is_ferrislm_rvq_available,
        phonemize_syllable_sequence, synthesize_sung_phrase,
    },
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

#[test]
fn test_pitch_lock_formant_preserve_locks_pitch_without_chipmunk_formant_shift() {
    let total_frames = (1.5 * SAMPLE_RATE_44K) as usize;
    let src_f0 = 196.0_f32; // G3
    let dst_midi = 64_u8; // E4 = 329.6276 Hz (+9 semitones = 1.682x!)
    let dst_f0 = 329.627_56_f32;
    let src = synth_formant_glottal_vowel(SAMPLE_RATE_44K, src_f0, total_frames);

    let shifted_varispeed = run_pitch_lock_mono(&src, SAMPLE_RATE_44K, src_f0, dst_midi, false);
    let shifted_preserved = run_pitch_lock_mono(&src, SAMPLE_RATE_44K, src_f0, dst_midi, true);

    let win = total_frames / 2..total_frames / 2 + 8_192;
    let det_pres = detect_pitch_yin(
        &shifted_preserved[win.clone()],
        SAMPLE_RATE_44K,
        80.0,
        900.0,
        DEFAULT_YIN_THRESHOLD,
    )
    .expect("formant-preserved PitchLock output must have clear fundamental pitch");
    let cents_err = (CENTS_PER_OCTAVE * (det_pres / dst_f0).log2()).abs();
    assert!(
        cents_err <= 12.0,
        "Expected locked E4 ({dst_f0:.2} Hz) within 12 cents, got {det_pres:.2} Hz ({cents_err:.2}c)"
    );

    let orig_centroid =
        spectral_centroid_in_band(&src[win.clone()], SAMPLE_RATE_44K, 500.0, 3_200.0);
    let vari_centroid = spectral_centroid_in_band(
        &shifted_varispeed[win.clone()],
        SAMPLE_RATE_44K,
        500.0,
        3_200.0,
    );
    let pres_centroid =
        spectral_centroid_in_band(&shifted_preserved[win], SAMPLE_RATE_44K, 500.0, 3_200.0);

    let vari_drift = (vari_centroid - orig_centroid).abs();
    let pres_drift = (pres_centroid - orig_centroid).abs();
    assert!(
        pres_drift <= 190.0 && pres_drift * 2.0 < vari_drift,
        "formant_preserve=1.0 failed to anchor F1/F2 vocal tract envelope on +9 st shift: orig={orig_centroid:.1} Hz, preserved={pres_centroid:.1} Hz (drift {pres_drift:.1} Hz), varispeed={vari_centroid:.1} Hz (drift {vari_drift:.1} Hz)"
    );
}

#[test]
fn test_pitch_lock_unvoiced_sibilant_bypasses_grain_varispeed_chipmunking() {
    let vowel_frames = (0.70 * SAMPLE_RATE_44K) as usize;
    let sib_frames = (0.35 * SAMPLE_RATE_44K) as usize;
    let mut input = synth_formant_glottal_vowel(SAMPLE_RATE_44K, 196.0, vowel_frames);

    // Append a realistic narrowband /s/ sibilant centered at 5.4 kHz (2-pole resonator, bw = 650 Hz).
    let r_pole = (-std::f32::consts::PI * 650.0 / SAMPLE_RATE_44K).exp();
    let a1 = -2.0 * r_pole * (std::f32::consts::TAU * 5_400.0 / SAMPLE_RATE_44K).cos();
    let a2 = r_pole * r_pole;
    let norm_g = 1.0 - r_pole;
    let mut y1 = 0.0_f32;
    let mut y2 = 0.0_f32;
    let mut rng_state = 0x51B1_1A47_9988_7766_u64;
    for _ in 0..sib_frames {
        rng_state = rng_state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let white = (((rng_state >> 33) as f32) / (u32::MAX as f32 / 2.0)) - 1.0;
        let y = norm_g * white - a1 * y1 - a2 * y2;
        y2 = y1;
        y1 = y;
        input.push(y * 0.45);
    }

    // Active +9 st shift (G3 -> E4, 1.682x) with unconstrained live YIN (`reference_pitch = 0.0`)
    let out = run_pitch_lock_mono(&input, SAMPLE_RATE_44K, 0.0, 64, true);
    let sib_win = &out[vowel_frames + (0.08 * SAMPLE_RATE_44K) as usize
        ..vowel_frames + (0.28 * SAMPLE_RATE_44K) as usize];

    let mut band_5k4 = 0.0_f32;
    let mut band_9k1 = 0.0_f32;
    for offset in (-6..=6).map(|k| (k as f32) * 80.0) {
        band_5k4 += goertzel_power(sib_win, 5_400.0 + offset, SAMPLE_RATE_44K);
        band_9k1 += goertzel_power(sib_win, 9_080.0 + offset, SAMPLE_RATE_44K);
    }
    assert!(
        band_5k4 >= 3.0 * band_9k1,
        "Unvoiced /s/ sibilant was pitch-shifted from 5.4 kHz up to 9.1 kHz instead of dry-bypassed: band_5k4={band_5k4:.3e} vs band_9k1={band_9k1:.3e}"
    );
}

fn write_minimal_techsinger_header_fixture(path: &Path) {
    let emb = vec![0.01_f32; 126 * 256];
    let post = vec![0.01_f32; 32 * 7];
    let tensors: &[(&str, &[usize], &[f32])] = &[
        ("s1.encoder.emb.weight", &[126, 256], &emb),
        ("hg.conv_post.weight", &[1, 32, 7], &post),
    ];
    let mut payload = Vec::new();
    let mut entries = Vec::new();
    for &(name, shape, vals) in tensors {
        let s = payload.len();
        for &v in vals {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        let e = payload.len();
        let scsv = shape
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        entries.push(format!(
            "\"{name}\":{{\"dtype\":\"F32\",\"shape\":[{scsv}],\"data_offsets\":[{s},{e}]}}"
        ));
    }
    let hdr = format!("{{{}}}", entries.join(","));
    let hlen = hdr.len() as u64;
    let mut bytes = Vec::with_capacity(8 + hdr.len() + payload.len());
    bytes.extend_from_slice(&hlen.to_le_bytes());
    bytes.extend_from_slice(hdr.as_bytes());
    bytes.extend_from_slice(&payload);
    std::fs::write(path, bytes).expect("write minimal TechSinger fixture");
}

#[test]
fn test_techsinger_svs_safetensors_discovery_and_singing_synthesis() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create tempdir");
    let svs_dir = tmp.path().join("techsinger");
    std::fs::create_dir_all(&svs_dir).expect("create svs_dir");
    let fixture_path = svs_dir.join("techsinger_svs.safetensors");
    write_minimal_techsinger_header_fixture(&fixture_path);

    {
        let _env = ScopedEnv::set(&[
            ("FLM_DISABLE_EXTERNAL_TTS", None),
            ("FLM_MODEL_DIR", Some(svs_dir.to_str().expect("utf8"))),
            ("FLM_VOICE_CACHE_DIR", Some(svs_dir.to_str().expect("utf8"))),
            (ENV_FLM_VOICE_MODEL, None),
            (ENV_FLM_SERVE_URL, None),
        ]);
        assert!(
            is_ferrislm_rvq_available() && is_ferrislm_available(),
            "Directory containing techsinger_svs.safetensors must report SVS/RVQ neural singing available"
        );
    }

    // If full local TechSinger weights are installed on this machine, also verify real neural singing!
    let cache_dir = tmp.path().join("svs_wav_cache");
    std::fs::create_dir_all(&cache_dir).expect("create cache_dir");
    let _env_default = ScopedEnv::set(&[
        ("FLM_MODEL_DIR", None),
        (
            "FLM_VOICE_CACHE_DIR",
            Some(cache_dir.to_str().expect("utf8")),
        ),
        (ENV_FLM_VOICE_MODEL, None),
        (ENV_FLM_SERVE_URL, None),
    ]);
    if tonband::dsp::vocal_synth::is_ferrislm_rvq_available() {
        let notes = vec![
            SungSyllableNote {
                text: String::from("Hold"),
                midi_note: 60,
                start_sec: 0.0,
                duration_sec: 0.42,
                velocity: 0.92,
            },
            SungSyllableNote {
                text: String::from("the"),
                midi_note: 63,
                start_sec: 0.42,
                duration_sec: 0.30,
                velocity: 0.86,
            },
            SungSyllableNote {
                text: String::from("light"),
                midi_note: 65,
                start_sec: 0.72,
                duration_sec: 0.48,
                velocity: 0.94,
            },
            SungSyllableNote {
                text: String::from("_"),
                midi_note: 67,
                start_sec: 1.20,
                duration_sec: 0.48,
                velocity: 0.92,
            },
        ];
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::FerrisLm,
            vibrato_depth: 0.0,
            breathiness: 0.05,
            text: String::from("Hold the light _"),
            sample_rate: SAMPLE_RATE_44K,
            ..VoiceSynthConfig::default()
        };
        let out = synthesize_sung_phrase(&cfg, &notes, 1.72, SAMPLE_RATE_44K);
        assert!(out.left.iter().all(|s| s.is_finite()));
        for note in &notes {
            let target_hz = 440.0 * 2.0_f32.powf((f32::from(note.midi_note) - 69.0) / 12.0);
            let s0 = ((note.start_sec + 0.08) * SAMPLE_RATE_44K) as usize;
            let s1 = ((note.start_sec + note.duration_sec - 0.06) * SAMPLE_RATE_44K) as usize;
            let seg = &out.left[s0..s1];
            let rms = (seg.iter().map(|&x| x * x).sum::<f32>() / (seg.len() as f32)).sqrt();
            assert!(
                rms > 0.04,
                "Expected audible neural SVS vowel on '{}' (midi {}), got rms={rms:.4}",
                note.text,
                note.midi_note
            );
            let det = detect_pitch_yin(seg, SAMPLE_RATE_44K, 100.0, 800.0, DEFAULT_YIN_THRESHOLD)
                .expect("YIN must detect neural SVS sung pitch");
            let err_c = (CENTS_PER_OCTAVE * (det / target_hz).log2()).abs();
            assert!(
                err_c <= 12.0,
                "Neural SVS note '{}' (MIDI {}) expected {target_hz:.2} Hz, got {det:.2} Hz ({err_c:.2}c)",
                note.text,
                note.midi_note
            );
        }

        // Verify mel-domain formant shift warps upper vocal-tract centroid cleanly!
        let mut cfg_bright = cfg.clone();
        cfg_bright.formant_shift = 4.0;
        cfg_bright.formant_shift_semitones = 4.0;
        let mut cfg_warm = cfg;
        cfg_warm.formant_shift = -4.0;
        cfg_warm.formant_shift_semitones = -4.0;
        let single_note = vec![SungSyllableNote {
            text: String::from("aah"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.55,
            velocity: 0.90,
        }];
        let out_bright = synthesize_sung_phrase(&cfg_bright, &single_note, 0.60, SAMPLE_RATE_44K);
        let out_warm = synthesize_sung_phrase(&cfg_warm, &single_note, 0.60, SAMPLE_RATE_44K);
        let seg_slice = 4_410..19_845;
        let c_bright = spectral_centroid_in_band(
            &out_bright.left[seg_slice.clone()],
            SAMPLE_RATE_44K,
            700.0,
            4_500.0,
        );
        let c_warm =
            spectral_centroid_in_band(&out_warm.left[seg_slice], SAMPLE_RATE_44K, 700.0, 4_500.0);
        assert!(
            c_bright > c_warm + 80.0,
            "SVS formant_shift (+4 st vs -4 st) must shift vocal-tract centroid upward: bright={c_bright:.1} Hz vs warm={c_warm:.1} Hz"
        );
    }
}

#[test]
fn test_svs_phonemizer_melisma_coda_deferral_and_orthographic_coverage() {
    let seq = phonemize_syllable_sequence(&["Hold", "the", "light", "_", "_"], Some("aah"));
    assert_eq!(seq.len(), 5);
    assert_eq!(seq[0].phones, vec!["HH", "OW1", "L", "D"]);
    assert_eq!(seq[0].note_type, 2);
    // "light _ _": onset + vowel ["L", "AY1"] on note 2, pure vowel ["AY1"] on note 3,
    // and vowel + deferred coda ["AY1", "T"] on the final melisma note 4!
    assert_eq!(seq[2].phones, vec!["L", "AY1"]);
    assert_eq!(seq[2].note_type, 2);
    assert_eq!(seq[3].phones, vec!["AY1"]);
    assert_eq!(seq[3].note_type, 3);
    assert_eq!(seq[4].phones, vec!["AY1", "T"]);
    assert_eq!(seq[4].note_type, 3);

    // Pure vowels & unseen orthography must produce non-empty valid phonemes
    let unseen = phonemize_syllable_sequence(&["#ooh", "strato", "sphere"], None);
    assert_eq!(unseen[0].phones, vec!["UW1"]);
    assert_ne!(unseen[1].phones, [] as [&str; 0]);
    assert_ne!(unseen[2].phones, [] as [&str; 0]);
}

#[test]
fn test_pitch_lock_parallel_dry_wet_mix_has_zero_comb_filtering() {
    let total_frames = (1.2 * SAMPLE_RATE_44K) as usize;
    let src_f0 = 196.0_f32; // G3; 2nd harmonic = 392 Hz (~3.5 cycles across ~8.96 ms lookback!)
    let src = synth_formant_glottal_vowel(SAMPLE_RATE_44K, src_f0, total_frames);

    let bypassed = run_pitch_lock_mono_with_mix(&src, SAMPLE_RATE_44K, src_f0, 55, true, 0.0);
    let max_bypass_diff = src
        .iter()
        .zip(&bypassed)
        .fold(0.0_f32, |m, (&a, &b)| m.max((a - b).abs()));
    assert!(
        max_bypass_diff <= 1.0e-6,
        "mix=0.0 must preserve zero-latency dry input cleanly, max_diff={max_bypass_diff:.3e}"
    );

    let full_wet = run_pitch_lock_mono_with_mix(&src, SAMPLE_RATE_44K, src_f0, 55, true, 1.0);
    let half_mix = run_pitch_lock_mono_with_mix(&src, SAMPLE_RATE_44K, src_f0, 55, true, 0.5);

    let win = total_frames / 2..total_frames / 2 + 8_192;
    let p_wet_h2 = goertzel_power(&full_wet[win.clone()], 392.0, SAMPLE_RATE_44K);
    let p_half_h2 = goertzel_power(&half_mix[win], 392.0, SAMPLE_RATE_44K);
    assert!(
        p_half_h2 >= 0.72 * p_wet_h2,
        "Parallel PitchLock mix=0.5 suffered severe comb-filtering cancellation at 392 Hz: half_mix={p_half_h2:.3e} vs full_wet={p_wet_h2:.3e}"
    );
}

#[test]
fn test_svs_operatic_high_soprano_e6_and_extreme_midi_108_safety() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create tempdir");
    let cache_dir = tmp.path().join("svs_high_cache");
    std::fs::create_dir_all(&cache_dir).expect("create cache_dir");
    let _env = ScopedEnv::set(&[
        ("FLM_MODEL_DIR", None),
        (
            "FLM_VOICE_CACHE_DIR",
            Some(cache_dir.to_str().expect("utf8")),
        ),
        (ENV_FLM_VOICE_MODEL, None),
        (ENV_FLM_SERVE_URL, None),
    ]);
    let has_svs = check_svs_weights_or_require_env();

    // 1. Operatic soprano E6 (MIDI 88 = 1318.51 Hz > 900 Hz coarse pitch table ceiling)
    let e6_note = vec![SungSyllableNote {
        text: String::from("aah"),
        midi_note: 88,
        start_sec: 0.0,
        duration_sec: 0.56,
        velocity: 0.90,
    }];
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Shimmer,
        model: VoiceSynthModel::FerrisLm,
        vibrato_depth: 0.0,
        breathiness: 0.03,
        text: String::from("aah"),
        sample_rate: SAMPLE_RATE_44K,
        ..VoiceSynthConfig::default()
    };
    let out_e6 = synthesize_sung_phrase(&cfg, &e6_note, 0.60, SAMPLE_RATE_44K);
    assert!(out_e6.left.iter().all(|s| s.is_finite()));
    let seg = &out_e6.left[4_410..20_286];
    assert!(seg.iter().any(|&s| s.abs() > 0.01));
    if has_svs {
        // One E6 period is 33.4 samples at 44.1 kHz, so a single-period lag resolves pitch only to
        // about +-26 cents. Measuring the lag of `e6_periods_per_lag` periods resolves it to +-3 cents;
        // the +-6 % search range excludes the neighbouring 9- and 11-period lags.
        let e6_periods_per_lag = 10.0_f32;
        let e6_lag_search_ratio = 1.06_f32;
        let target_e6 = 1_318.510_3_f32;
        let multi_period_hz = target_e6 / e6_periods_per_lag;
        let det_e6 = e6_periods_per_lag
            * detect_pitch_yin(
                seg,
                SAMPLE_RATE_44K,
                multi_period_hz / e6_lag_search_ratio,
                multi_period_hz * e6_lag_search_ratio,
                DEFAULT_YIN_THRESHOLD,
            )
            .expect("YIN must detect operatic E6 (1318.51 Hz) periodicity");
        let cents_err = (CENTS_PER_OCTAVE * (det_e6 / target_e6).log2()).abs();
        assert!(
            cents_err <= 18.0,
            "Operatic E6 (MIDI 88) expected {target_e6:.2} Hz within 18c, got {det_e6:.2} Hz ({cents_err:.2}c)"
        );
    }

    // 2. Extreme MIDI 108 (C8, exceeding s1.note_encoder.emb.weight [100, 256] table rows) must never panic!
    let c8_note = vec![SungSyllableNote {
        text: String::from("ooh"),
        midi_note: 108,
        start_sec: 0.0,
        duration_sec: 0.30,
        velocity: 0.80,
    }];
    let out_c8 = synthesize_sung_phrase(&cfg, &c8_note, 0.34, SAMPLE_RATE_44K);
    assert!(
        out_c8.left.iter().all(|s| s.is_finite()),
        "MIDI 108 synthesis must clamp embedding row safely and produce finite audio"
    );
}

#[test]
fn test_svs_multilingual_romaji_and_spanish_open_syllable_g2p() {
    let seq =
        phonemize_syllable_sequence(&["ho", "te", "fue", "go", "no", "che", "be", "she"], None);
    assert_eq!(seq[0].phones, vec!["HH", "OW1"]);
    assert_eq!(seq[1].phones, vec!["T", "EH1"]);
    assert_eq!(seq[2].phones, vec!["F", "W", "EH1"]);
    assert_eq!(seq[3].phones, vec!["G", "OW1"]);
    assert_eq!(seq[4].phones, vec!["N", "OW1"]);
    assert_eq!(seq[5].phones, vec!["CH", "EH1"]);
    assert_eq!(seq[6].phones, vec!["B", "IY1"]);
    assert_eq!(seq[7].phones, vec!["SH", "IY1"]);
}

#[test]
fn test_svs_hifigan_nsf_harmonic_purity_and_zero_staircase_aliasing() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create tempdir");
    let cache_dir = tmp.path().join("svs_hnr_cache");
    std::fs::create_dir_all(&cache_dir).expect("create cache_dir");
    let _env = ScopedEnv::set(&[
        ("FLM_MODEL_DIR", None),
        (
            "FLM_VOICE_CACHE_DIR",
            Some(cache_dir.to_str().expect("utf8")),
        ),
        (ENV_FLM_VOICE_MODEL, None),
        (ENV_FLM_SERVE_URL, None),
    ]);
    let has_svs = check_svs_weights_or_require_env();

    let c4_hz = 261.625_55_f32;
    let note = vec![SungSyllableNote {
        text: String::from("aah"),
        midi_note: 60,
        start_sec: 0.0,
        duration_sec: 0.70,
        velocity: 0.90,
    }];
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::FerrisLm,
        vibrato_depth: 0.0,
        breathiness: 0.0,
        text: String::from("aah"),
        sample_rate: SAMPLE_RATE_44K,
        ..VoiceSynthConfig::default()
    };
    let out = synthesize_sung_phrase(&cfg, &note, 0.75, SAMPLE_RATE_44K);
    assert!(out.left.iter().all(|s| s.is_finite()));
    let win = &out.left[6_615..14_807]; // 8,192 steady-state vowel samples
    assert!(win.iter().any(|&s| s.abs() > 0.01));

    if has_svs {
        let mut harm_mid_power = 0.0_f64;
        for &h in &[4_u32, 5, 6, 7] {
            harm_mid_power += f64::from(goertzel_power(win, (h as f32) * c4_hz, SAMPLE_RATE_44K));
        }
        let spurs = [
            1_500.0_f32,
            1_500.0 - c4_hz,
            1_500.0 + c4_hz,
            1_500.0 - 2.0 * c4_hz,
        ];
        let staircase_spur_power: f64 = spurs
            .iter()
            .map(|&f| f64::from(goertzel_power(win, f, SAMPLE_RATE_44K)))
            .sum();
        let spur_suppression_db =
            10.0 * (harm_mid_power / staircase_spur_power.max(1.0e-18)).log10();
        let p_1500 = goertzel_power(win, 1_500.0, SAMPLE_RATE_44K);
        let p_lo = goertzel_power(win, 1_435.0, SAMPLE_RATE_44K);
        let p_hi = goertzel_power(win, 1_635.0, SAMPLE_RATE_44K);
        let p_floor = f32::midpoint(p_lo, p_hi);
        assert!(
            spur_suppression_db >= 22.0 && p_1500 <= 4.0 * p_floor.max(1.0e-12),
            "HifiGAN_NSF 1.5 kHz staircase/noise-stride aliasing too high (supp={spur_suppression_db:.2} dB, p1500={p_1500:.3e} vs floor={p_floor:.3e})"
        );
    }
}
