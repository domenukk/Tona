//! Unit tests for pre-beat onset timing, breath-rest preservation, Japanese sokuon/`ん`,
//! homorganic geminate suppression (`"chug-ga"`), and preconsonantal coda stop softening.

use alloc::{string::String, vec, vec::Vec};

use super::{
    NotePrepContext, NoteRenderSpec, PRECONSONANTAL_CODA_TAP_SCALE, SungSyllableNote, VoicePreset,
    VoiceSynthConfig, adapt_glottal_shape, apply_inter_syllable_coda_coarticulation,
    prepare_note_render_spec, render_notes_with_formant_engine, singer_voice_profile,
};
use crate::dsp::vocal_synth::VoiceSynthModel;

#[test]
fn formant_pre_beat_onset_consonant_leads_into_vowel_right_on_the_beat() {
    let sr = 44_100.0_f32;
    let notes = vec![
        SungSyllableNote {
            text: String::from("sa"),
            midi_note: 60,
            start_sec: 0.30,
            duration_sec: 0.45,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("sha"),
            midi_note: 64,
            start_sec: 0.75,
            duration_sec: 0.45,
            velocity: 0.9,
        },
    ];
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vibrato_depth: 0.0,
        breathiness: 0.02,
        text: String::from("sa sha"),
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };
    let total_frames = (1.4 * sr) as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    let mut slices = Vec::new();
    let mut syllables = Vec::new();
    render_notes_with_formant_engine(
        &cfg,
        &notes,
        sr,
        &mut left,
        &mut right,
        &mut slices,
        &mut syllables,
    );

    assert!(slices[0].0 * 1.4 < 0.275);
    assert!(slices[1].0 * 1.4 < 0.725);
    assert!(slices[0].1 <= slices[1].0 + 1.0e-5);
    let pre_s_rms = (left[(0.26 * sr) as usize..(0.295 * sr) as usize]
        .iter()
        .map(|&s| s * s)
        .sum::<f32>()
        / (0.035 * sr))
        .sqrt();
    assert!(pre_s_rms > 0.005, "pre_s_rms={pre_s_rms:.5}");
    let beat_vowel_rms = (left[(0.305 * sr) as usize..(0.335 * sr) as usize]
        .iter()
        .map(|&s| s * s)
        .sum::<f32>()
        / (0.030 * sr))
        .sqrt();
    assert!(beat_vowel_rms > 0.08, "beat_vowel_rms={beat_vowel_rms:.5}");
}

#[test]
fn formant_preserves_inter_phrase_breath_rest_and_renders_japanese_sokuon_and_moraic_n() {
    let sr = 48_000.0_f32;
    let notes = vec![
        SungSyllableNote {
            text: String::from("yap"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.30,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("pa"),
            midi_note: 62,
            start_sec: 0.30,
            duration_sec: 0.30,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("sa"),
            midi_note: 64,
            start_sec: 0.64,
            duration_sec: 0.30,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("nn"),
            midi_note: 62,
            start_sec: 0.94,
            duration_sec: 0.30,
            velocity: 0.9,
        },
    ];
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };
    let total_frames = (1.30 * sr) as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    let mut slices = Vec::new();
    let mut syllables = Vec::new();
    render_notes_with_formant_engine(
        &cfg,
        &notes,
        sr,
        &mut left,
        &mut right,
        &mut slices,
        &mut syllables,
    );
    let pa_end = libm::roundf(slices[1].1 * total_frames as f32) as usize;
    let sa_start = libm::roundf(slices[2].0 * total_frames as f32) as usize;
    assert_eq!(pa_end, libm::roundf(0.60 * sr) as usize);
    assert!(sa_start > pa_end);
    assert!(left.iter().chain(&right).all(|s| s.is_finite()));
}

#[test]
fn formant_95pct_gate_sub_22ms_legato_gap_and_geminate_preconsonantal_stops() {
    let sr = 48_000.0_f32;
    let notes = vec![
        SungSyllableNote {
            text: String::from("sa"),
            midi_note: 60,
            start_sec: 0.10,
            duration_sec: 0.235,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("ah"),
            midi_note: 64,
            start_sec: 0.350,
            duration_sec: 0.250,
            velocity: 0.9,
        },
    ];
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vibrato_depth: 0.0,
        breathiness: 0.02,
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };
    let total_frames = (0.75 * sr) as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    let (mut slices, mut syllables) = (Vec::new(), Vec::new());
    render_notes_with_formant_engine(
        &cfg,
        &notes,
        sr,
        &mut left,
        &mut right,
        &mut slices,
        &mut syllables,
    );
    let seam = (0.350 * sr) as usize;
    let max_dx = left[seam - 64..seam + 64]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(max_dx < 0.08, "seam max_dx={max_dx:.4}");

    // Verify homorganic geminate `"chug-ga"` (0.0) & preconsonantal `"mid-night-light"` (0.42).
    let words = ["chug", "ga", "mid", "night", "light"];
    let seq: Vec<SungSyllableNote> = words
        .iter()
        .enumerate()
        .map(|(i, &w)| SungSyllableNote {
            text: String::from(w),
            midi_note: 60,
            start_sec: (i as f32) * 0.32,
            duration_sec: 0.32,
            velocity: 0.88,
        })
        .collect();
    let mut specs: Vec<NoteRenderSpec> = words
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            prepare_note_render_spec(
                &cfg,
                &seq,
                i,
                &NotePrepContext {
                    active_syllable: w,
                    next_non_melisma: words.get(i + 1).copied(),
                    default_vowel_str: "aah",
                    is_japanese_phrase: false,
                    prev_target_hz: (i > 0).then_some(261.63),
                    prev_end_sec: if i > 0 { (i as f32) * 0.32 } else { -1.0 },
                    prev_vel_gain: 0.88,
                    vib_offset_sec: 0.0,
                    vibrato_st: 0.0,
                    sr,
                    total_frames: (1.8 * sr) as usize,
                },
            )
        })
        .collect();
    apply_inter_syllable_coda_coarticulation(&mut specs);
    assert_eq!(specs[0].plan.coda_tap_scale, 0.0);
    assert_eq!(specs[2].plan.coda_tap_scale, PRECONSONANTAL_CODA_TAP_SCALE);
    assert_eq!(specs[3].plan.coda_tap_scale, PRECONSONANTAL_CODA_TAP_SCALE);
    assert_eq!(specs[4].plan.coda_tap_scale, 1.0);
}

#[test]
fn test_formant_v7_low_register_breath_softens_upper_harmonics_and_adds_cycle_variation() {
    let sr = 48_000.0_f32;
    let note = [SungSyllableNote {
        text: String::from("aah"),
        midi_note: 50, // D3 (146.83 Hz baritone)
        start_sec: 0.0,
        duration_sec: 0.65,
        velocity: 0.80,
    }];
    let render_with = |breathiness: f32, vibrato_depth: f32| -> Vec<f32> {
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Fable,
            model: VoiceSynthModel::Formant,
            vibrato_depth,
            breathiness,
            sample_rate: sr,
            ..VoiceSynthConfig::default()
        };
        let n = (0.70 * sr) as usize;
        let (mut l, mut r) = (vec![0.0_f32; n], vec![0.0_f32; n]);
        let (mut slices, mut syls) = (Vec::new(), Vec::new());
        render_notes_with_formant_engine(&cfg, &note, sr, &mut l, &mut r, &mut slices, &mut syls);
        l
    };

    let dry = render_with(0.0, 0.0);
    let breathy_expr = render_with(0.32, 0.14);
    assert!(
        breathy_expr
            .iter()
            .all(|s| s.is_finite() && s.abs() <= 0.99)
    );

    // Check cycle-to-cycle `1/f` jitter/shimmer/O_q flutter decorrelates sustained baritone periods.
    let period = (sr / 146.83_f32).round() as usize;
    let steady = (0.20 * sr) as usize;
    let period_diff = |buf: &[f32]| -> f32 {
        let mut acc = 0.0_f32;
        for i in 0..(period * 4) {
            acc += (buf[steady + i] - buf[steady + i + period]).abs();
        }
        acc / (period * 4) as f32
    };
    assert!(
        period_diff(&breathy_expr) > period_diff(&dry) * 1.5,
        "expressive breathy baritone should not lock to bit-identical periodic pulses"
    );

    // Low-register Fant `Rd` adaptation must yield longer return phase `tau` at D3 than at C5.
    let profile = singer_voice_profile(VoicePreset::Fable);
    let (_oq_lo, tau_lo) = adapt_glottal_shape(
        profile,
        (146.83, 0.80, 0.30, sr, 0.0),
        (0.20, 0.65, false, false),
    );
    let (_oq_hi, tau_hi) = adapt_glottal_shape(
        profile,
        (261.63, 0.80, 0.0, sr, 0.0),
        (0.20, 0.65, false, false),
    );
    assert!(
        tau_lo > tau_hi + 0.04,
        "expected softer glottal closure at D3 breathy ({tau_lo:.4}) vs C4 dry ({tau_hi:.4})"
    );
}
