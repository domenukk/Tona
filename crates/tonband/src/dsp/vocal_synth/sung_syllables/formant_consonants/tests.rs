//! Unit tests for `formant_v6` consonant separation (`"Feel"` vs `"See"`, pure `AH` `/h/`
//! `"Hold"`, woody back `/k/` `"call"`), click-free note seams, and pathological SR safety.

use alloc::{string::String, vec::Vec};

use super::{
    super::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, VoiceSynthModel,
        phonology::{
            ConsonantManner, ConsonantPlace, analyze_formant_syllable, analyze_syllable_phonology,
        },
        synthesize_sung_phrase,
    },
    ConsonantSynthState, SyllableSegmentTiming,
};

#[test]
fn test_consonant_synth_never_panics_across_pathological_and_low_sample_rates() {
    let mut state = ConsonantSynthState::default();
    let words = [
        "shine", "sky", "pa", "ta", "ka", "ba", "home", "hold", "flame", "through", "ya", "yes",
        "feel", "call",
    ];
    let bad_srs = [
        0.0_f32,
        -48_000.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        10.0,
        500.0,
        800.0,
        24_000.0,
        48_000.0,
    ];
    for word in words {
        let plan = analyze_formant_syllable(word);
        let timing = SyllableSegmentTiming::from_plan(&plan, 0.5, true, true);
        for sr in bad_srs {
            let air = state.process_breath_air(0.35, 1.0, sr);
            let ah = state.process_glottal_aspiration(-0.25, sr);
            let onset_f = state.process_frame(0.012, timing, &plan, 0.0, (0.4, 1.0, sr));
            let coda_f = state.process_frame(
                timing.coda_start_sec + 0.01,
                timing,
                &plan,
                0.0,
                (-0.3, 1.0, sr),
            );
            assert!(
                air.is_finite()
                    && ah.is_finite()
                    && onset_f.frication_out.is_finite()
                    && onset_f.voiced_gain.is_finite()
                    && onset_f.oq_boost.is_finite()
                    && coda_f.frication_out.is_finite(),
                "non-finite consonant output for `{word}` @ sr={sr}"
            );
        }
    }
}

#[test]
fn test_word_initial_y_glide_vowel_nuclei_clusters_and_medial_final_y_preserved() {
    let check_y_onset = |word: &str| {
        let p = analyze_syllable_phonology(word);
        let onset = p.onset.expect("palatal /j/ onset");
        assert_eq!(onset.manner, ConsonantManner::LiquidGlide);
        assert_eq!(onset.place, ConsonantPlace::Palatal);
        p
    };

    let ya = check_y_onset("ya");
    let la = analyze_syllable_phonology("la");
    assert_eq!(ya.nucleus.freqs_hz, la.nucleus.freqs_hz);
    assert!(ya.offglide.is_none());

    for w in ["yes", "yet", "yell", "head", "breath"] {
        let p = analyze_syllable_phonology(w);
        let bed = analyze_syllable_phonology("bed");
        assert_eq!(p.nucleus.freqs_hz, bed.nucleus.freqs_hz, "`{w}` -> /ɛ/");
        assert!(p.offglide.is_none());
    }

    let yo = check_y_onset("yo");
    let go = analyze_syllable_phonology("go");
    assert_eq!(yo.nucleus.freqs_hz, go.nucleus.freqs_hz);
    assert!(yo.offglide.is_some());

    let yum = check_y_onset("yum");
    let hum = analyze_syllable_phonology("hum");
    assert_eq!(yum.nucleus.freqs_hz, hum.nucleus.freqs_hz);
    assert_eq!(yum.coda.map(|c| c.place), Some(ConsonantPlace::Bilabial));

    let yak = check_y_onset("yak");
    let cat = analyze_syllable_phonology("cat");
    assert_eq!(yak.nucleus.freqs_hz, cat.nucleus.freqs_hz);
    assert_eq!(yak.coda.map(|c| c.place), Some(ConsonantPlace::Velar));

    for w in ["my", "by", "bye", "dye", "eye", "find", "wild", "child"] {
        let p = analyze_syllable_phonology(w);
        assert!(
            p.nucleus.freqs_hz[0] > 650.0 && p.offglide.is_some_and(|g| g.freqs_hz[1] > 1_800.0),
            "`{w}` must select /aɪ/ diphthong"
        );
    }
    for w in ["gym", "myth", "hymn"] {
        let p = analyze_syllable_phonology(w);
        let bit = analyze_syllable_phonology("bit");
        assert_eq!(p.nucleus.freqs_hz[1], bit.nucleus.freqs_hz[1]);
    }

    let flame = analyze_formant_syllable("flame");
    assert_eq!(flame.onset_glide, Some(ConsonantPlace::LateralClear));
    assert_eq!(flame.coda.map(|c| c.place), Some(ConsonantPlace::Bilabial));
    let hold = analyze_formant_syllable("hold");
    assert_eq!(
        hold.pre_coda.map(|c| c.place),
        Some(ConsonantPlace::LateralDark)
    );
    assert_eq!(
        hold.coda.map(|c| c.manner),
        Some(ConsonantManner::PlosiveVoiced)
    );
    assert!(analyze_formant_syllable("calm").pre_coda.is_none());
    let climb = analyze_formant_syllable("climb");
    assert!(climb.pre_coda.is_none());
    assert_eq!(
        climb.coda.map(|c| (c.manner, c.place)),
        Some((ConsonantManner::Nasal, ConsonantPlace::Bilabial))
    );
    let ka = analyze_formant_syllable("ka");
    let key = analyze_formant_syllable("key");
    assert!(
        ka.onset.expect("k").primary_freq_hz < 1_600.0
            && key.onset.expect("k").primary_freq_hz > 2_300.0
    );
}

#[test]
fn test_formant_consonant_smoothing_eliminates_note_boundary_step_clicks() {
    let sr = 48_000.0_f32;
    let lyrics = [
        "sa", "fa", "sha", "ka", "so", "_", "Hold", "the", "mid", "night", "light", "_",
    ];
    let midis = [60u8, 63, 65, 67, 68, 67, 65, 63, 62, 60, 58, 60];
    let mut notes = Vec::new();
    let mut t = 0.0_f32;
    for (&w, &m) in lyrics.iter().zip(&midis) {
        let dur = if matches!(w, "so" | "_" | "light") {
            0.5
        } else {
            0.25
        };
        notes.push(SungSyllableNote {
            text: String::from(w),
            midi_note: m,
            start_sec: t,
            duration_sec: dur,
            velocity: 0.90,
        });
        t += dur;
    }
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vibrato_depth: 0.10,
        breathiness: 0.04,
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };
    let out = synthesize_sung_phrase(&cfg, &notes, t + 0.1, sr);
    let n_len = out.left.len();
    for (idx, &(s_norm, _)) in out.slices.iter().enumerate().skip(1) {
        let boundary = ((s_norm * (n_len as f32)) as usize).min(n_len.saturating_sub(2));
        let pre_lo = boundary.saturating_sub(272);
        let pre_hi = boundary.saturating_sub(16).max(pre_lo + 1);
        let pre_max_dx = out.left[pre_lo..=pre_hi]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        let lo = boundary.saturating_sub(16);
        let hi = (boundary + 16).min(n_len.saturating_sub(1));
        let boundary_max_dx = out.left[lo..=hi]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        let limit = pre_max_dx * 1.75 + 0.008;
        assert!(
            boundary_max_dx <= limit,
            "note-boundary consonant step click at note {idx} (t={:.4}s): max_dx={boundary_max_dx:.5} > limit={limit:.5} (pre_max_dx={pre_max_dx:.5})",
            boundary as f32 / sr
        );
    }

    let diff_ratio = |t0: f32, t1: f32| -> f64 {
        let seg = &out.left[(t0 * sr) as usize..(t1 * sr) as usize];
        let e_tot: f64 = seg.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        let e_diff: f64 = seg
            .windows(2)
            .map(|w| {
                let d = f64::from(w[1] - w[0]);
                d * d
            })
            .sum();
        e_diff / e_tot.max(1.0e-12)
    };
    let back_oh_ratio = diff_ratio(1.10, 1.35);
    let open_aa_ratio = diff_ratio(0.80, 0.94);
    assert!(
        back_oh_ratio > 0.0055 && open_aa_ratio > 0.010 && open_aa_ratio > 1.5 * back_oh_ratio,
        "#formant vowels collapsed toward hooty fundamental sine: oh={back_oh_ratio:.5}, aa={open_aa_ratio:.5}"
    );
}

#[test]
fn test_v6_feel_vs_see_pure_ah_hold_and_woody_back_calling_separation() {
    let sr = 48_000.0_f32;
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };
    let render = |word: &str| {
        let n = [SungSyllableNote {
            text: String::from(word),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.55,
            velocity: 0.88,
        }];
        synthesize_sung_phrase(&cfg, &n, 0.60, sr).left
    };
    let centroid = |seg: &[f32], f_lo: f32, f_hi: f32| -> f32 {
        let n = seg.len() as f32;
        let (mut num, mut den) = (0.0_f64, 0.0_f64);
        for step in 0..40_usize {
            let f = f_lo + (f_hi - f_lo) * (step as f32 / 39.0);
            let w = core::f32::consts::TAU * f / sr;
            let (mut re, mut im) = (0.0_f64, 0.0_f64);
            for (i, &s) in seg.iter().enumerate() {
                let win = 0.5 - 0.5 * libm::cosf(core::f32::consts::TAU * (i as f32) / n);
                let x = f64::from(s * win);
                let (si, co) = libm::sincosf(w * (i as f32));
                re += x * f64::from(co);
                im -= x * f64::from(si);
            }
            let p = (re * re + im * im).max(1.0e-18);
            num += f64::from(f) * p;
            den += p;
        }
        (num / den.max(1.0e-18)) as f32
    };
    let rms = |s: &[f32]| libm::sqrtf(s.iter().map(|&x| x * x).sum::<f32>() / (s.len() as f32));

    // 1. `"Feel"` vs `"See"` vs `"She"`: `/s/` high crisp centroid vs `/f/` diffuse & `/ʃ/` warm.
    let (feel, see, she) = (render("Feel"), render("See"), render("She"));
    let fw = (0.008 * sr) as usize..(0.046 * sr) as usize;
    let c_see = centroid(&see[fw.clone()], 800.0, 11_000.0);
    let c_feel = centroid(&feel[fw.clone()], 800.0, 11_000.0);
    let c_she = centroid(&she[fw.clone()], 800.0, 11_000.0);
    assert!(
        c_see > c_feel + 1_200.0
            && c_see > c_she + 2_500.0
            && rms(&see[fw.clone()]) > rms(&feel[fw]) * 1.25,
        "Feel/See/She separation: c_see={c_see:.0}, c_feel={c_feel:.0}, c_she={c_she:.0}"
    );

    // 2. Pure `KLGLOTT88` `AH` `/h/` adopts following vowel cavity (`"Hold"` < `"hearts"` < `"he"`).
    let (hold, hearts, he) = (render("Hold"), render("hearts"), render("he"));
    let hw = (0.008 * sr) as usize..(0.030 * sr) as usize;
    let c_hold = centroid(&hold[hw.clone()], 300.0, 4_500.0);
    let c_hearts = centroid(&hearts[hw.clone()], 300.0, 4_500.0);
    let c_he = centroid(&he[hw.clone()], 300.0, 4_500.0);
    assert!(
        rms(&hold[hw]) > 0.003 && c_hold + 120.0 < c_hearts && c_hearts + 350.0 < c_he,
        "AH /h/ vowel tracking: Hold={c_hold:.0} Hz, hearts={c_hearts:.0} Hz, he={c_he:.0} Hz"
    );

    // 3. 3-zone velar `/kʰ/`: woody back `"call"` < open `"car"` < front `"key"`.
    let (call, car, key) = (render("call"), render("car"), render("key"));
    let kw = (0.013 * sr) as usize..(0.025 * sr) as usize;
    let c_call = centroid(&call[kw.clone()], 500.0, 6_000.0);
    let c_car = centroid(&car[kw.clone()], 500.0, 6_000.0);
    let c_key = centroid(&key[kw], 500.0, 6_000.0);
    assert!(
        c_call + 80.0 < c_car && c_car + 450.0 < c_key,
        "3-zone velar /k/: call={c_call:.0} Hz, car={c_car:.0} Hz, key={c_key:.0} Hz"
    );

    // 4. Unvoiced two-stage coda clusters (`-st` in `"lost"`, `-x` in `"box"`) never rebound voiced_gain.
    for word in ["lost", "box"] {
        let plan = analyze_formant_syllable(word);
        let timing = SyllableSegmentTiming::from_plan(&plan, 0.50, true, true);
        let mut st = ConsonantSynthState::default();
        let stage2_start =
            timing.coda_start_sec + timing.coda_sec * (super::PRE_CODA_SPLIT_FRAC + 0.08);
        let total = (0.50 * sr) as usize;
        let mut max_stage2_voiced = 0.0_f32;
        for i in 0..total {
            let t = (i as f32) / sr;
            let f = st.process_frame(t, timing, &plan, 0.0, (0.0, 1.0, sr));
            if t >= stage2_start && t <= timing.coda_start_sec + timing.coda_sec {
                max_stage2_voiced = max_stage2_voiced.max(f.voiced_gain);
            }
        }
        assert!(
            max_stage2_voiced < 0.08,
            "`{word}` rebounded voiced_gain={max_stage2_voiced:.3} inside voiceless coda cluster"
        );
    }
}
