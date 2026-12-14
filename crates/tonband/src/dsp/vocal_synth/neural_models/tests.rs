use std::{ffi::OsStr, path::PathBuf};

use super::*;

#[test]
fn test_resolve_voice_cache_dir_precedence_and_zero_tmp() {
    assert_eq!(
        resolve_voice_cache_dir_from(
            Some("custom/voice_cache"),
            Some(OsStr::new("xdg_root")),
            Some(OsStr::new("home_root")),
        ),
        PathBuf::from("custom/voice_cache")
    );
    assert_eq!(
        resolve_voice_cache_dir_from(
            Some("   "),
            Some(OsStr::new("xdg_root")),
            Some(OsStr::new("home_root")),
        ),
        PathBuf::from("xdg_root/tona/flm_voice_cache")
    );
    assert_eq!(
        resolve_voice_cache_dir_from(None, None, Some(OsStr::new("home_root"))),
        PathBuf::from("home_root/.cache/tona/flm_voice_cache")
    );
    assert_eq!(
        resolve_voice_cache_dir_from(None, None, None),
        PathBuf::from("target/flm_voice_cache")
    );
}

#[test]
fn test_neural_pcm_formant_shift_warps_spectral_centroid_preserving_duration() {
    let sr = 44_100.0_f32;
    let frames = 22_050;
    let mut synthetic_speech = vec![0.0_f32; frames];
    for (i, sample) in synthetic_speech.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let f0 = 150.0_f32;
        let mut acc = 0.0_f32;
        for h in 1..=20 {
            let fh = f0 * h as f32;
            let dist = (fh - 750.0) / 280.0;
            let weight = libm::expf(-0.5 * dist * dist);
            acc += weight * libm::sinf(core::f32::consts::TAU * fh * t);
        }
        *sample = acc * 0.15;
    }
    let syllables = vec!["la".to_string(), "dies".to_string()];
    let cfg_low = VocalSynthConfig {
        text: "ladies".to_string(),
        voice: VoicePreset::Onyx,
        model: super::super::VoiceSynthModel::FerrisLm,
        base_midi: 50,
        syllable_duration_secs: 0.25,
        sample_rate: sr,
        formant_shift_semitones: -5.5,
        breathiness_override: None,
    };
    let mut cfg_high = cfg_low.clone();
    cfg_high.formant_shift_semitones = 5.0;

    let v_low =
        process_and_pitch_lock_neural_pcm(&synthetic_speech, sr, &cfg_low, &syllables, true)
            .expect("low formant vocal");
    let v_high =
        process_and_pitch_lock_neural_pcm(&synthetic_speech, sr, &cfg_high, &syllables, true)
            .expect("high formant vocal");
    assert_eq!(v_low.pcm.len(), v_high.pcm.len());
    let diff_ratio = |buf: &[f32]| -> f32 {
        let e_sig: f32 = buf.iter().map(|s| s * s).sum::<f32>().max(1e-9);
        let e_dif: f32 = buf
            .windows(2)
            .map(|w| (w[1] - w[0]) * (w[1] - w[0]))
            .sum::<f32>();
        (e_dif / e_sig).sqrt()
    };
    let r_low = diff_ratio(&v_low.pcm);
    let r_high = diff_ratio(&v_high.pcm);
    assert!(
        r_high > r_low * 1.35,
        "Expected +5.0st formant shift to raise spectral centroid: r_high={r_high:.4} vs r_low={r_low:.4}"
    );
}

#[test]
fn test_warp_neural_formants_psola_indexed_frames_cover_full_phrase() {
    let sr = 44_100.0_f32;
    let frames = 88_200;
    let dc = vec![0.42_f32; frames];
    let dc_warped = warp_neural_formants_psola(&dc, sr, 57, 4.5);
    assert_eq!(dc_warped.len(), frames);
    for &s in &dc_warped {
        assert!(
            (s - 0.42).abs() < 1e-5,
            "Hann OLA normalization must reconstruct constant DC: got {s}"
        );
    }

    let harmonic: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / sr;
            0.5 * libm::sinf(core::f32::consts::TAU * 660.0 * t)
        })
        .collect();
    let shifted = warp_neural_formants_psola(&harmonic, sr, 57, 5.0);
    assert_eq!(shifted.len(), frames);
    assert!(shifted.iter().all(|s| s.is_finite()));
    let tail_diff: f32 = harmonic[frames - 1024..frames - 256]
        .iter()
        .zip(&shifted[frames - 1024..frames - 256])
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        tail_diff > 1.0,
        "Expected indexed PSOLA grains to warp tail frames: tail_diff={tail_diff}"
    );
}

#[test]
fn test_neural_pcm_natural_speaker_preserves_prosodic_contour_vs_robot_monotone() {
    let sr = 44_100.0_f32;
    let frames = 44_100;
    let mut speech = vec![0.0_f32; frames];
    let mut phase = 0.0_f32;
    for (i, sample) in speech.iter_mut().enumerate() {
        let p = i as f32 / frames as f32;
        let inst_f0 = 145.0 + 40.0 * libm::sinf(core::f32::consts::PI * p);
        phase = (phase + inst_f0 / sr).fract();
        let s1 = libm::sinf(core::f32::consts::TAU * phase);
        let s2 = 0.55 * libm::sinf(2.0 * core::f32::consts::TAU * phase);
        let s3 = 0.30 * libm::sinf(3.0 * core::f32::consts::TAU * phase);
        *sample = 0.25 * (s1 + s2 + s3);
    }
    let syllables = vec!["stamina".to_string()];
    let cfg_onyx = VocalSynthConfig {
        text: "stamina".to_string(),
        voice: VoicePreset::Onyx,
        model: super::super::VoiceSynthModel::FerrisLm,
        base_midi: 52,
        syllable_duration_secs: 0.5,
        sample_rate: sr,
        formant_shift_semitones: 0.0,
        breathiness_override: None,
    };
    let mut cfg_robot = cfg_onyx.clone();
    cfg_robot.voice = VoicePreset::Robot;

    let v_onyx = process_and_pitch_lock_neural_pcm(&speech, sr, &cfg_onyx, &syllables, true)
        .expect("onyx speech");
    let v_robot = process_and_pitch_lock_neural_pcm(&speech, sr, &cfg_robot, &syllables, true)
        .expect("robot speech");

    let f0_spread_hz = |buf: &[f32]| -> f32 {
        let win = 1411_usize;
        let min_tau = (sr / 300.0) as usize;
        let max_tau = (sr / 90.0) as usize;
        let mut d = vec![0.0_f32; max_tau + 2];
        let mut cmnd = vec![1.0_f32; max_tau + 2];
        let mut f0s = Vec::new();
        for start in (4410..buf.len().saturating_sub(win + 4410)).step_by(2205) {
            if let Some(f0) = estimate_frame_yin_f0(
                &buf[start..start + win],
                sr,
                min_tau,
                max_tau,
                &mut d,
                &mut cmnd,
            ) {
                f0s.push(f0);
            }
        }
        f0s.sort_by(f32::total_cmp);
        if f0s.len() >= 4 {
            f0s[f0s.len() - 2] - f0s[1]
        } else {
            0.0
        }
    };
    let spread_onyx = f0_spread_hz(&v_onyx.pcm);
    let spread_robot = f0_spread_hz(&v_robot.pcm);
    assert!(
        spread_onyx > spread_robot + 12.0 && spread_onyx >= 18.0,
        "spread_onyx={spread_onyx:.2} Hz vs spread_robot={spread_robot:.2} Hz"
    );
}

#[test]
fn test_flm_speaker_mapping_selects_high_f0_soprano_and_register_matched_voices() {
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Shimmer),
        SPEAKER_SOPRANO_LEAD
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Nova),
        SPEAKER_SOPRANO_LEAD
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Echo),
        SPEAKER_LYRIC_HIGH
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Fable),
        SPEAKER_LIGHT_BARITONE
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Onyx),
        SPEAKER_RESONANT_BASS
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Robot),
        SPEAKER_VOCODER_CARRIER
    );
    assert_eq!(
        flm_speaker_for_preset(VoicePreset::Choir),
        SPEAKER_ENSEMBLE_ALTO
    );
}

#[test]
fn test_pocket_tts_cache_prefix_namespaces_and_length_framed_hash() {
    use std::path::Path;

    assert_eq!(MODEL_CACHE_NAMESPACES, ["tona", "tonarack", "tonband"]);
    assert!(is_cached_pocket_tts_wav_path(Path::new(
        "flm_pocket_0123456789abcdef.wav"
    )));
    assert!(is_cached_pocket_tts_wav_path(Path::new(
        "cache/flm_pocket_fedcba9876543210.WAV"
    )));
    assert!(!is_cached_pocket_tts_wav_path(Path::new(
        "svs_v15_0123456789abcdef.wav"
    )));
    assert!(!is_cached_pocket_tts_wav_path(Path::new(
        "svs_v14_0123456789abcdef.wav"
    )));
    assert!(!is_cached_pocket_tts_wav_path(Path::new(
        "resample_0123456789abcdef.wav"
    )));
    assert!(!is_cached_pocket_tts_wav_path(Path::new(
        "flm_pocket_0123456789abcdef.tmp.999.0.wav"
    )));

    let make_cfg = |text: &str| VocalSynthConfig {
        text: String::from(text),
        voice: VoicePreset::Nova,
        model: super::super::VoiceSynthModel::PocketTts,
        base_midi: 60,
        syllable_duration_secs: 0.25,
        sample_rate: 44_100.0,
        formant_shift_semitones: 0.0,
        breathiness_override: None,
    };

    // Length framing prevents boundary shift between `(model_tag, text)`.
    let h_a = compute_voice_cache_hash_with_checkpoint(&make_cfg("bc"), "tag_a", None);
    let h_b = compute_voice_cache_hash_with_checkpoint(&make_cfg("c"), "tag_ab", None);
    assert_ne!(h_a, h_b);

    // Surrounding whitespace trims to identical cache key.
    let h_clean = compute_voice_cache_hash_with_checkpoint(&make_cfg("hello"), "tag", None);
    let h_padded = compute_voice_cache_hash_with_checkpoint(&make_cfg("  hello \n"), "tag", None);
    assert_eq!(h_clean, h_padded);

    // Checkpoint `(path, len, mtime)` invalidates cached speech when weights change.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let ckpt = dir.path().join("tts_b6369a24.safetensors");
        std::fs::write(&ckpt, b"weights_v1").expect("write v1");
        let h_v1 = compute_voice_cache_hash_with_checkpoint(&make_cfg("hello"), "tag", Some(&ckpt));
        std::fs::write(&ckpt, b"weights_v2_longer").expect("write v2");
        let h_v2 = compute_voice_cache_hash_with_checkpoint(&make_cfg("hello"), "tag", Some(&ckpt));
        assert_ne!(h_clean, h_v1);
        assert_ne!(h_v1, h_v2);
    }
}

#[test]
fn test_pocket_tts_wgpu_feature_helper_matches_cfg() {
    assert_eq!(
        is_pocket_tts_wgpu_feature_enabled(),
        cfg!(feature = "flm-gpu-wgpu")
    );
    assert_eq!(
        crate::dsp::vocal_synth::is_pocket_tts_wgpu_feature_enabled(),
        cfg!(feature = "flm-gpu-wgpu")
    );
}

#[cfg(feature = "flm-gpu-wgpu")]
#[test]
fn test_enable_pocket_tts_wgpu_async_resolves_cleanly() {
    use core::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let mut fut = pin!(enable_pocket_tts_wgpu_async());
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut outcome = None;
    for _ in 0..10_000 {
        if let Poll::Ready(res) = fut.as_mut().poll(&mut cx) {
            outcome = Some(res);
            break;
        }
        std::thread::yield_now();
    }
    let res = outcome.expect("enable_pocket_tts_wgpu_async future must resolve");
    match res {
        Ok(()) => {
            assert!(
                wgpu_accel::load_cached_wgpu_device().is_some(),
                "successful async wgpu init must populate cached compute device"
            );
        }
        Err(err) => {
            assert!(
                err.contains("Failed creating async wgpu device for PocketTTS"),
                "unexpected async wgpu error message: {err}"
            );
        }
    }
}
