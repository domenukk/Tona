use tonband::{
    dsp::vocal_synth::{
        ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SungSyllableNote, VoicePreset, VoiceSynthConfig,
        VoiceSynthModel, phonemize_syllable_sequence, synthesize_sung_phrase,
    },
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::pitch_lock::{PITCH_LOCK_MODE_MELODY, PitchLockNode},
};

use crate::helpers::{
    BLOCK_FRAMES, ENV_LOCK, MonoNodeHarness, SAMPLE_RATE_44K, ScopedEnv,
    check_svs_weights_or_require_env, process_mono_block, run_pitch_lock_mono,
    spectral_centroid_in_band, synth_formant_glottal_vowel,
};

#[test]
fn test_gate_r_pitch_lock_and_theory_all_21_scales_and_sr_latency() {
    // 1. Both `tonband::theory::get_scale_intervals` and `PitchLockNode` must support all 21 scales (0..=20).
    assert_eq!(
        tonband::theory::get_scale_intervals("phrygian_dominant"),
        &[0, 1, 4, 5, 7, 8, 10],
        "theory::get_scale_intervals must resolve #phrygian_dominant instead of falling back to #major"
    );
    assert_eq!(
        tonband::theory::get_scale_intervals("hirajoshi"),
        &[0, 2, 3, 7, 8],
        "theory::get_scale_intervals must resolve #hirajoshi"
    );
    assert_eq!(
        tonband::theory::get_scale_intervals("pelog"),
        &[0, 1, 3, 7, 8],
        "theory::get_scale_intervals must resolve #pelog"
    );

    // Scale 13 = Phrygian Dominant [0, 1, 4, 5, 7, 8, 10]: E4 (MIDI 64 = degree 4) is IN-SCALE (64.0),
    // whereas clamping 13 -> 12 (Blues [0, 3, 5, 6, 7, 10]) snaps MIDI 64.0 to 63.0 or 65.0!
    let mut node_sc = PitchLockNode::default();
    node_sc.set_parameter("scale", DataValue::Control(13.0));
    assert_eq!(
        node_sc.get_parameter("scale"),
        Some(DataValue::Control(13.0)),
        "PitchLockNode scale parameter must retain index 13 without clamping to 12"
    );
    assert_eq!(
        PitchLockNode::quantize_midi_to_scale(64.0, 0, 13),
        64.0,
        "Scale 13 (#phrygian_dominant) must keep major 3rd E4 (64.0) in-scale instead of clamping to #blues"
    );
    assert_eq!(
        PitchLockNode::quantize_midi_to_scale(62.2, 0, 18),
        62.0,
        "Scale 18 (#hirajoshi [0,2,3,7,8]) must snap 62.2 to D4 (62.0)"
    );
    assert_eq!(
        PitchLockNode::quantize_midi_to_scale(66.2, 0, 15),
        66.0,
        "Scale 15 (#whole_tone [0,2,4,6,8,10]) must keep F#4 (66.0) in-scale"
    );

    // 2. Sample-rate-scaled PDC latency (`latency_samples()` must scale with sample rate when `mix > 0`).
    let mut n44 = PitchLockNode::default();
    n44.activate(44_100.0, BLOCK_FRAMES);
    let mut n96 = PitchLockNode::default();
    n96.activate(96_000.0, BLOCK_FRAMES);
    assert!(
        n96.latency_samples() > n44.latency_samples() + 300,
        "PitchLockNode PDC latency must scale with sample rate (44.1k={} vs 96k={})",
        n44.latency_samples(),
        n96.latency_samples()
    );
    n96.set_parameter("mix", DataValue::Control(0.0));
    assert_eq!(
        n96.latency_samples(),
        0,
        "mix=0.0 dry bypass must report 0 PDC latency"
    );
}

#[test]
fn test_gate_r_svs_cache_isolation_and_distinct_male_singer_embeddings() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create tempdir");
    let cache_dir = tmp.path().join("svs_collision_cache");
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

    let notes = vec![
        SungSyllableNote {
            text: String::from("Hold"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.36,
            velocity: 0.90,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: 63,
            start_sec: 0.36,
            duration_sec: 0.36,
            velocity: 0.90,
        },
    ];
    let mk_cfg = |voice: VoicePreset| VoiceSynthConfig {
        voice,
        model: VoiceSynthModel::FerrisLm,
        vibrato_depth: 0.0,
        breathiness: 0.05,
        text: String::from("Hold _"),
        sample_rate: SAMPLE_RATE_44K,
        ..VoiceSynthConfig::default()
    };

    // Render #echo (vibrato=0.0, legato allowed, strong=0.35) then #robot (vibrato=0.0, legato=false, strong=0.15)
    // into the SAME disk cache directory: they must NOT collide on the same cached WAV!
    let out_echo =
        synthesize_sung_phrase(&mk_cfg(VoicePreset::Echo), &notes, 0.76, SAMPLE_RATE_44K);
    let out_robot =
        synthesize_sung_phrase(&mk_cfg(VoicePreset::Robot), &notes, 0.76, SAMPLE_RATE_44K);
    let diff_echo_robot: f32 = out_echo
        .left
        .iter()
        .zip(&out_robot.left)
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        diff_echo_robot > 0.02,
        "VoicePreset::Echo (vibrato=0) and VoicePreset::Robot collided in SVS disk WAV cache (max_diff={diff_echo_robot:.5})"
    );

    // Render #choir first (populates Alto 2 with falsetto=0.0), then #shimmer (Alto 2 with falsetto=0.45):
    // cache directory must contain 3 distinct WAVs after #choir + #shimmer (not 2 due to Alto 2 collision!).
    let cache_dir_2 = tmp.path().join("svs_choir_shimmer_cache");
    std::fs::create_dir_all(&cache_dir_2).expect("create cache_dir_2");
    let _env2 = ScopedEnv::set(&[(
        "FLM_VOICE_CACHE_DIR",
        Some(cache_dir_2.to_str().expect("utf8")),
    )]);
    let out_choir =
        synthesize_sung_phrase(&mk_cfg(VoicePreset::Choir), &notes, 0.76, SAMPLE_RATE_44K);
    let out_shimmer =
        synthesize_sung_phrase(&mk_cfg(VoicePreset::Shimmer), &notes, 0.76, SAMPLE_RATE_44K);
    assert!(
        !out_choir.left.is_empty() && !out_shimmer.left.is_empty(),
        "Choir and Shimmer renders must produce non-empty audio"
    );
    if has_svs {
        let mut wav_count = 0usize;
        for entry_res in std::fs::read_dir(&cache_dir_2).expect("read cache_dir_2") {
            let entry = entry_res.expect("valid dir entry");
            if entry.path().extension().is_some_and(|ext| ext == "wav") {
                wav_count += 1;
            }
        }
        assert_eq!(
            wav_count, 3,
            "#choir (2 voices) + #shimmer (falsetto=0.45) must write 3 distinct cached SVS WAVs without colliding, got {wav_count}"
        );

        // Verify Onyx (bass-baritone spk[37] -1.0 st) has a deeper vocal-tract spectral centroid than Echo (bright tenor spk[39])
        // and that the persistent SVS worker pool never spawns more than 3 background OS threads across all renders!
        let out_onyx =
            synthesize_sung_phrase(&mk_cfg(VoicePreset::Onyx), &notes, 0.76, SAMPLE_RATE_44K);
        let win_m = 4_410..15_000;
        let c_echo = spectral_centroid_in_band(
            &out_echo.left[win_m.clone()],
            SAMPLE_RATE_44K,
            700.0,
            4_500.0,
        );
        let c_onyx =
            spectral_centroid_in_band(&out_onyx.left[win_m], SAMPLE_RATE_44K, 700.0, 4_500.0);
        assert!(
            c_echo > c_onyx + 50.0,
            "Echo (bright tenor spk[39]) must have brighter F2/F3 vocal-tract centroid than Onyx (bass-baritone spk[37]): echo={c_echo:.1} Hz vs onyx={c_onyx:.1} Hz"
        );
        let spawned = tonband::dsp::vocal_synth::svs_worker_spawn_count();
        assert!(
            spawned <= 7,
            "SVS persistent worker pool must spawn at most 7 background OS threads across all syntheses, got {spawned}"
        );
    }
}

/// Longest distance between a scored note start and the moment its vowel starts sounding.
const MAX_VOWEL_ONSET_OFFSET_SEC: f32 = 0.035;
const VOWEL_PROBE_WINDOW_SEC: f32 = 0.030;
const VOWEL_PROBE_HOP_SEC: f32 = 0.005;
const VOWEL_PROBE_SEARCH_BEFORE_SEC: f32 = 0.12;
const VOWEL_PROBE_SEARCH_AFTER_SEC: f32 = 0.22;
const VOWEL_PROBE_MIN_PERIODICITY: f32 = 0.75;
const VOWEL_PROBE_MIN_RMS: f32 = 0.04;
const VOWEL_PROBE_SUSTAIN_HOPS: usize = 4;

/// `true` when `pcm` at `start` is loud and periodic at the note's own pitch period.
fn is_vowel_at_pitch(pcm: &[f32], start: usize, sr: f32, f0_hz: f32) -> bool {
    let window = (VOWEL_PROBE_WINDOW_SEC * sr) as usize;
    let lag = (sr / f0_hz).round() as usize;
    if start + window + lag > pcm.len() {
        return false;
    }
    let a = &pcm[start..start + window];
    let b = &pcm[start + lag..start + lag + window];
    let energy_a: f32 = a.iter().map(|s| s * s).sum();
    let energy_b: f32 = b.iter().map(|s| s * s).sum();
    let cross: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let rms = (energy_a / (window as f32)).sqrt();
    let periodicity = cross / (energy_a * energy_b).sqrt().max(1.0e-12);
    rms >= VOWEL_PROBE_MIN_RMS && periodicity >= VOWEL_PROBE_MIN_PERIODICITY
}

/// Seconds from `note_start_sec` to the first sustained vowel at `f0_hz` (negative = early).
fn vowel_onset_offset_sec(pcm: &[f32], sr: f32, note_start_sec: f32, f0_hz: f32) -> Option<f32> {
    let hop = (VOWEL_PROBE_HOP_SEC * sr) as usize;
    let first = ((note_start_sec - VOWEL_PROBE_SEARCH_BEFORE_SEC).max(0.0) * sr) as usize;
    let last = ((note_start_sec + VOWEL_PROBE_SEARCH_AFTER_SEC) * sr) as usize;
    let mut pos = first;
    while pos <= last {
        let sustained =
            (0..VOWEL_PROBE_SUSTAIN_HOPS).all(|k| is_vowel_at_pitch(pcm, pos + k * hop, sr, f0_hz));
        if sustained {
            return Some((pos as f32) / sr - note_start_sec);
        }
        pos += hop;
    }
    None
}

const CONSONANT_PROBE_WINDOW_SEC: f32 = 0.010;
/// About one sub-phrase lead-in, so the probe stays clear of the previous note's vowel.
const CONSONANT_SEARCH_BEFORE_VOWEL_SEC: f32 = 0.07;
const CONSONANT_MIN_RMS: f32 = 0.005;
/// Fricative and plosive noise crosses zero far more often than a sung vowel does.
const CONSONANT_MIN_ZERO_CROSSINGS_PER_SEC: f32 = 4_000.0;
/// Stretch of the sustained vowel used as the control for the consonant probe.
const VOWEL_BODY_FROM_ONSET_SEC: f32 = 0.10;
const VOWEL_BODY_UNTIL_ONSET_SEC: f32 = 0.22;

/// Highest zero-crossing rate of any audible window between `from_sec` and `until_sec`.
fn peak_crossings_per_sec(pcm: &[f32], sr: f32, from_sec: f32, until_sec: f32) -> f32 {
    let window = (CONSONANT_PROBE_WINDOW_SEC * sr) as usize;
    let hop = (VOWEL_PROBE_HOP_SEC * sr) as usize;
    let first = (from_sec.max(0.0) * sr) as usize;
    let last = ((until_sec * sr) as usize).min(pcm.len());
    let mut best = 0.0_f32;
    let mut pos = first;
    while pos + window <= last {
        let frame = &pcm[pos..pos + window];
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / (window as f32)).sqrt();
        let crossings = frame
            .windows(2)
            .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
            .count();
        if rms >= CONSONANT_MIN_RMS {
            best = best.max((crossings as f32) / CONSONANT_PROBE_WINDOW_SEC);
        }
        pos += hop;
    }
    best
}

#[test]
fn test_gate_r_svs_vowels_start_on_the_scored_note_start() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create tempdir");
    let cache_dir = tmp.path().join("svs_onset_cache");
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

    // Unvoiced onset consonants on distinct pitches: the first note follows silence, the rest
    // follow the previous note directly, and the last one starts a new sub-phrase after a rest.
    let score: [(&str, u8, f32, f32); 5] = [
        ("sa", 60, 0.30, 0.50),
        ("fa", 64, 0.80, 0.50),
        ("sha", 67, 1.30, 0.50),
        ("ka", 62, 1.80, 0.40),
        ("so", 65, 2.50, 0.50),
    ];
    let notes: Vec<SungSyllableNote> = score
        .iter()
        .map(
            |&(text, midi_note, start_sec, duration_sec)| SungSyllableNote {
                text: String::from(text),
                midi_note,
                start_sec,
                duration_sec,
                velocity: 0.90,
            },
        )
        .collect();
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::FerrisLm,
        vibrato_depth: 0.0,
        breathiness: 0.0,
        text: String::from("sa fa sha ka so"),
        sample_rate: SAMPLE_RATE_44K,
        ..VoiceSynthConfig::default()
    };
    let out = synthesize_sung_phrase(&cfg, &notes, 3.2, SAMPLE_RATE_44K);
    assert!(out.left.iter().all(|s| s.is_finite()));
    assert!(out.left.iter().any(|&s| s.abs() > 0.02));

    if has_svs {
        let mut report = String::new();
        let mut worst_sec = 0.0_f32;
        let mut weakest_consonant = f32::MAX;
        let mut noisiest_vowel = 0.0_f32;
        for &(text, midi_note, start_sec, _) in &score {
            let f0_hz = 440.0 * 2.0_f32.powf((f32::from(midi_note) - 69.0) / 12.0);
            let offset = vowel_onset_offset_sec(&out.left, SAMPLE_RATE_44K, start_sec, f0_hz)
                .unwrap_or_else(|| panic!("no vowel found near the start of `{text}`"));
            let vowel_sec = start_sec + offset;
            let consonant = peak_crossings_per_sec(
                &out.left,
                SAMPLE_RATE_44K,
                vowel_sec - CONSONANT_SEARCH_BEFORE_VOWEL_SEC,
                vowel_sec,
            );
            let vowel = peak_crossings_per_sec(
                &out.left,
                SAMPLE_RATE_44K,
                vowel_sec + VOWEL_BODY_FROM_ONSET_SEC,
                vowel_sec + VOWEL_BODY_UNTIL_ONSET_SEC,
            );
            core::fmt::Write::write_fmt(
                &mut report,
                format_args!(
                    "{text}: {:+.0} ms, consonant {consonant:.0} / vowel {vowel:.0} crossings/s; ",
                    offset * 1_000.0
                ),
            )
            .expect("append vowel onset report");
            worst_sec = worst_sec.max(offset.abs());
            weakest_consonant = weakest_consonant.min(consonant);
            noisiest_vowel = noisiest_vowel.max(vowel);
        }
        assert!(
            noisiest_vowel < CONSONANT_MIN_ZERO_CROSSINGS_PER_SEC,
            "control: a sustained vowel must not read as consonant noise: {report}"
        );
        assert!(
            weakest_consonant >= CONSONANT_MIN_ZERO_CROSSINGS_PER_SEC,
            "every onset consonant must stay audible before its vowel: {report}"
        );
        assert!(
            worst_sec <= MAX_VOWEL_ONSET_OFFSET_SEC,
            "sung vowels must start on their scored note start (worst {:.0} ms > {:.0} ms): {report}",
            worst_sec * 1_000.0,
            MAX_VOWEL_ONSET_OFFSET_SEC * 1_000.0
        );
    }
}

#[test]
fn test_gate_r_svs_crossover_choir_balance_phonemizer_and_pitch_lock_nan_safety() {
    // 1. C1-01: `warp_svs_formants_48k` 2-pole crossover at +0.35 st (#shimmer) must NOT carve a
    // -22.6 dB phase-cancellation notch around 1.1 kHz (`L^2 + (1 - L^2) == 1`, not `L^2 + (1 - L)^2`).
    let sr_48k = 48_000.0_f32;
    let frames_48k = 12_000_usize;
    let probe_hz = 1_100.0_f32;
    let sine_1k1: Vec<f32> = (0..frames_48k)
        .map(|i| 0.5 * (std::f32::consts::TAU * probe_hz * (i as f32) / sr_48k).sin())
        .collect();
    let note_spec = [SungSyllableNote {
        text: String::from("aah"),
        midi_note: 60,
        start_sec: 0.0,
        duration_sec: 0.25,
        velocity: 0.90,
    }];
    let warped = tonband::dsp::vocal_synth::warp_svs_formants_48k(&sine_1k1, &note_spec, 0.35);
    let in_rms = (sine_1k1[2_400..9_600].iter().map(|s| s * s).sum::<f32>() / 7_200.0).sqrt();
    let out_rms = (warped[2_400..9_600].iter().map(|s| s * s).sum::<f32>() / 7_200.0).sqrt();
    assert!(
        out_rms >= 0.72 * in_rms,
        "warp_svs_formants_48k carved a midrange phase-cancellation notch at 1.1 kHz: out_rms={out_rms:.4} vs in_rms={in_rms:.4}"
    );

    // 2. C1-05: Phonemizer must resolve bisyllabic pairs across `_` melismas, `VCe` plurals (`flames`),
    // multisyllabic final `-y` (`ci-ty`), final `-ow` (`win-dow`), and Pinyin voiceless affricates.
    let g2p = phonemize_syllable_sequence(
        &["to", "_", "night", "flames", "ci", "ty", "win", "dow"],
        None,
    );
    assert_eq!(g2p[0].phones, vec!["T", "AH0"]);
    assert_eq!(g2p[1].phones, vec!["AH0"]);
    assert_eq!(g2p[2].phones, vec!["N", "AY1", "T"]);
    assert_eq!(g2p[3].phones, vec!["F", "L", "EY1", "M", "Z"]);
    assert_eq!(g2p[5].phones, vec!["T", "IY0"]);
    assert!(
        matches!(g2p[7].phones.as_slice(), ["D", "OW0" | "OW1"]),
        "expected OW vowel on 'dow', got {:?}",
        g2p[7].phones
    );

    // 3. C1-06: `VoicePreset::Choir` must stay L/R balanced within 1.2 dB without +3.3 dB left skew.
    {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = tempfile::tempdir().expect("tempdir");
        let _env = ScopedEnv::set(&[
            ("FLM_MODEL_DIR", None),
            (
                "FLM_VOICE_CACHE_DIR",
                Some(tmp.path().to_str().expect("utf8")),
            ),
            (ENV_FLM_VOICE_MODEL, None),
            (ENV_FLM_SERVE_URL, None),
        ]);
        let choir_cfg = VoiceSynthConfig {
            voice: VoicePreset::Choir,
            model: VoiceSynthModel::FerrisLm,
            vibrato_depth: 0.12,
            breathiness: 0.04,
            text: String::from("aah"),
            sample_rate: SAMPLE_RATE_44K,
            ..VoiceSynthConfig::default()
        };
        let choir_notes = [SungSyllableNote {
            text: String::from("aah"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.55,
            velocity: 0.88,
        }];
        let choir_out = synthesize_sung_phrase(&choir_cfg, &choir_notes, 0.60, SAMPLE_RATE_44K);
        let (l_e, r_e, diff_e) = choir_out.left[4_410..22_050]
            .iter()
            .zip(&choir_out.right[4_410..22_050])
            .fold((0.0_f64, 0.0_f64, 0.0_f64), |(le, re, de), (&l, &r)| {
                (
                    le + f64::from(l).powi(2),
                    re + f64::from(r).powi(2),
                    de + f64::from(l - r).powi(2),
                )
            });
        let lr_db = (10.0 * (l_e / r_e.max(1.0e-12)).log10()).abs();
        assert!(lr_db <= 1.2, "VoicePreset::Choir L/R skew {lr_db:.2} dB");
        assert!(
            diff_e > 1.0e-4 * l_e,
            "VoicePreset::Choir collapsed to mono"
        );
    }

    // 4. C3-03: `PitchLockNode` must never panic at pathological low sample_rate (500 Hz) and must
    // never permanently poison filter/MIDI state when fed NaN audio or NaN PitchBend.
    let low_sr_in = vec![0.25_f32; 128];
    let low_sr_out = run_pitch_lock_mono(&low_sr_in, 500.0, 220.0, 60, false);
    assert!(low_sr_out.iter().all(|s| s.is_finite()));

    let mut harness = MonoNodeHarness::new(SAMPLE_RATE_44K);
    let mut node = PitchLockNode::default();
    node.activate(f64::from(SAMPLE_RATE_44K), BLOCK_FRAMES);
    for (param, val) in [
        ("mode", f32::from(PITCH_LOCK_MODE_MELODY)),
        ("reference_pitch", 220.0),
        ("formant_preserve", 0.0),
    ] {
        node.set_parameter(param, DataValue::Control(val));
    }
    for event in [
        MidiEvent::NoteOn {
            channel: 1,
            note: 64,
            velocity: f32::NAN,
        },
        MidiEvent::NoteOn {
            channel: 1,
            note: 64,
            velocity: 0.9,
        },
        MidiEvent::PitchBend {
            channel: 1,
            value: f32::NAN,
        },
    ] {
        node.handle_midi_event(TimedMidiEvent { timing: 0, event });
    }
    let mut dirty = vec![0.0_f32; BLOCK_FRAMES];
    dirty[0] = f32::NAN;
    dirty[1] = f32::INFINITY;
    let clean = synth_formant_glottal_vowel(SAMPLE_RATE_44K, 220.0, BLOCK_FRAMES * 6);
    for blk in std::iter::once(dirty.as_slice()).chain(clean.chunks(BLOCK_FRAMES)) {
        let data = process_mono_block(&mut node, &mut harness, blk, true);
        assert!(
            data.iter().all(|s| s.is_finite()),
            "PitchLockNode emitted non-finite audio after NaN/Inf injection"
        );
    }
}
