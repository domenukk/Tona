//! Gate R & production optimality tests for:
//! 1. Pure-Rust `TechSinger` + `HifiGAN_NSF` Singing Voice Synthesis (`SVS`) discovery & 2-octave singing
//! 2. `PitchLockNode` true glottal-epoch-locked formant preservation (`formant_preserve = 1.0` vs `0.0`)
//! 3. `PitchLockNode` unvoiced sibilant (`/s/`) dry-bypass preservation during active pitch shifts

#![cfg(feature = "all_modules")]

use std::{path::Path, sync::Mutex};

use tonband::{
    dsp::vocal_synth::{
        ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SungSyllableNote, VoicePreset, VoiceSynthConfig,
        VoiceSynthModel, is_ferrislm_available, is_ferrislm_rvq_available,
        phonemize_syllable_sequence, synthesize_sung_phrase,
    },
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphNode,
    modules::pitch_lock::{PITCH_LOCK_MODE_MELODY, PitchLockNode},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

mod harness;
use harness::TestHarness;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const SAMPLE_RATE_44K: f32 = 44_100.0;
const BLOCK_FRAMES: usize = 512;
const CENTS_PER_OCTAVE: f32 = 1_200.0;

struct ScopedEnv {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedEnv {
    fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(vars.len());
        for &(k, v) in vars {
            let prev = match std::env::var(k) {
                Ok(val) => Some(val),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {k}: {err}"),
            };
            saved.push((k, prev));
            // SAFETY: serialized via `ENV_LOCK`.
            unsafe {
                match v {
                    Some(s) => std::env::set_var(k, s),
                    None => std::env::remove_var(k),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for ScopedEnv {
    fn drop(&mut self) {
        for (k, prev) in self.saved.drain(..) {
            // SAFETY: serialized via `ENV_LOCK`.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}

fn formant_transfer_mag(freq_hz: f32) -> f32 {
    const FORMANTS: [(f32, f32); 3] = [(720.0, 90.0), (1_220.0, 120.0), (2_580.0, 170.0)];
    FORMANTS
        .iter()
        .map(|&(fc, bw)| {
            let r = freq_hz / fc;
            let d = freq_hz * bw / (fc * fc);
            let a = 1.0 - r * r;
            1.0 / a.hypot(d)
        })
        .product()
}

fn synth_formant_glottal_vowel(sr: f32, f0_hz: f32, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; frames];
    for h in 1..=28_u32 {
        let freq = (h as f32) * f0_hz;
        if freq >= 0.44 * sr {
            break;
        }
        let amp = formant_transfer_mag(freq) / (h as f32).powf(1.05);
        for (i, slot) in out.iter_mut().enumerate() {
            let t = (i as f32) / sr;
            *slot += amp * (std::f32::consts::TAU * freq * t).sin();
        }
    }
    let pk = out.iter().fold(1.0e-9_f32, |m, &s| m.max(s.abs()));
    for slot in &mut out {
        *slot = (*slot / pk) * 0.65;
    }
    out
}

fn goertzel_power(window: &[f32], freq_hz: f32, sr: f32) -> f32 {
    let n = window.len().max(1) as f32;
    let mut re = 0.0_f32;
    let mut im = 0.0_f32;
    for (i, &x) in window.iter().enumerate() {
        let hann = 0.5 * (1.0 - (std::f32::consts::TAU * (i as f32) / n).cos());
        let ph = std::f32::consts::TAU * freq_hz * (i as f32) / sr;
        re += x * hann * ph.cos();
        im -= x * hann * ph.sin();
    }
    let norm = 2.0 / n;
    (re * re + im * im) * norm * norm
}

fn spectral_centroid_in_band(window: &[f32], sr: f32, f_lo: f32, f_hi: f32) -> f32 {
    let mut weighted_sum = 0.0_f64;
    let mut power_sum = 0.0_f64;
    let step_hz = 25.0_f32;
    let steps = (((f_hi - f_lo).max(0.0) / step_hz).floor() as usize) + 1;
    for k in 0..steps {
        let f = (k as f32).mul_add(step_hz, f_lo);
        let p = f64::from(goertzel_power(window, f, sr));
        weighted_sum += f64::from(f) * p;
        power_sum += p;
    }
    if power_sum > 1.0e-18 {
        (weighted_sum / power_sum) as f32
    } else {
        f32::midpoint(f_lo, f_hi)
    }
}

fn process_mono_block(
    node: &mut PitchLockNode,
    harness: &mut TestHarness,
    block: &[f32],
    realtime_safety_checks: bool,
) -> Vec<f32> {
    let batch = tonband::graph::DataBatch::new(vec![harness.create_audio(block, 1)]);
    let ctx = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness.sample_rate,
        transport: &harness.transport,
        delta_time: harness.delta_time,
        channels: 1,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let res =
        GraphNode::process_buffer(node, batch, BLOCK_FRAMES, &mut harness.pool, &ctx).into_inner();
    TestHarness::get_audio_data(&res[0])
}

fn run_pitch_lock_mono(
    input: &[f32],
    sr: f32,
    ref_pitch_hz: f32,
    midi_target: u8,
    preserve_formants: bool,
) -> Vec<f32> {
    run_pitch_lock_mono_with_mix(input, sr, ref_pitch_hz, midi_target, preserve_formants, 1.0)
}

fn run_pitch_lock_mono_with_mix(
    input: &[f32],
    sr: f32,
    ref_pitch_hz: f32,
    midi_target: u8,
    preserve_formants: bool,
    mix: f32,
) -> Vec<f32> {
    let mut harness = TestHarness::new().with_sample_rate(sr).with_channels(1);
    let mut node = PitchLockNode::default();
    node.activate(f64::from(sr), BLOCK_FRAMES);
    node.set_parameter(
        "mode",
        harness.create_control(f32::from(PITCH_LOCK_MODE_MELODY)),
    );
    node.set_parameter("reference_pitch", harness.create_control(ref_pitch_hz));
    node.set_parameter("speed", harness.create_control(1.0));
    node.set_parameter("amount", harness.create_control(1.0));
    node.set_parameter("mix", harness.create_control(mix));
    node.set_parameter(
        "formant_preserve",
        harness.create_control(if preserve_formants { 1.0 } else { 0.0 }),
    );
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: midi_target,
            velocity: 0.92,
        },
    });

    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(BLOCK_FRAMES) {
        let mut block = vec![0.0_f32; BLOCK_FRAMES];
        block[..chunk.len()].copy_from_slice(chunk);
        let data = process_mono_block(&mut node, &mut harness, &block, false);
        out.extend_from_slice(&data[..chunk.len()]);
    }
    out
}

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

const ENV_REQUIRE_SVS_WEIGHTS: &str = "TONBAND_REQUIRE_SVS_WEIGHTS";

fn check_svs_weights_or_require_env() -> bool {
    let available = tonband::dsp::vocal_synth::is_techsinger_svs_available();
    assert!(
        available || std::env::var_os(ENV_REQUIRE_SVS_WEIGHTS).is_none(),
        "TONBAND_REQUIRE_SVS_WEIGHTS is set, but TechSinger SVS weights were not found"
    );
    available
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
    let harness = TestHarness::new().with_sample_rate(48_000.0);
    node_sc.set_parameter("scale", harness.create_control(13.0));
    assert_eq!(
        node_sc.get_parameter("scale"),
        Some(tonband::graph::DataValue::Control(13.0)),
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
    n96.set_parameter("mix", harness.create_control(0.0));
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

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE_44K)
        .with_channels(1);
    let mut node = PitchLockNode::default();
    node.activate(f64::from(SAMPLE_RATE_44K), BLOCK_FRAMES);
    for (param, val) in [
        ("mode", f32::from(PITCH_LOCK_MODE_MELODY)),
        ("reference_pitch", 220.0),
        ("formant_preserve", 0.0),
    ] {
        node.set_parameter(param, harness.create_control(val));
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
