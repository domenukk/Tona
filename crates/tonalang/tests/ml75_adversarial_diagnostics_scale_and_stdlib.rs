//! Round-2 adversarial QA tests (`ML.75-T`) for:
//! - Strict diagnostics on unknown parameters, wrong units, and out-of-range values on `Voice`,
//!   `.de_ess(...)`, and `.follow(...)`,
//! - 148-bar song compile scaling (sub-quadratic bound) and multi-thread determinism,
//! - `--listen` buried-lead carrier rule (`Warning` vs `Notice`) and 3/4 odd-meter section tracking,
//! - Stdlib preset verification (`studio_kit`, `FingerBass`, `FmBass`, `UprightBass`, `AcousticGuitar`,
//!   `NylonPluck`, plus dynamic discovery of any presets in `stdlib/instruments/guitars.tona`).

use std::{fmt::Write as _, path::Path, thread, time::Instant};

use tonalang::{
    analysis::listening::{
        arrangement::SectionSpan,
        balance::{Audibility, PartLevel},
        findings::{
            BURIED_LEAD_MAX_MUTE_DROP_LU, BURIED_LEAD_MIN_UNDER_MIX_LU, FindingInputs, FindingKind,
            Severity, derive_findings,
        },
        notes::PartRole,
        report::SectionProfile,
    },
    compile,
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_TWO_SECS: f32 = 2.0;
const MIN_AUDIBLE_PEAK: f32 = 0.01;
const MAX_UNIT_PEAK: f32 = 1.0;
const MIN_MONO_BASS_CORRELATION: f64 = 0.98;

const SMALL_SONG_SECTIONS: usize = 9; // 9 * 4 = 36 bars
const FULL_148_BAR_SECTIONS: usize = 37; // 37 * 4 = 148 bars
const MAX_148_BAR_COMPILE_SECS: f64 = 12.0;
const MAX_SUBQUADRATIC_RATIO: f64 = 9.5; // Linear 37/9 = 4.11x; quadratic = 16.9x.

const SECTION_LOUDNESS_LUFS: f64 = -11.0;
const HEALTHY_CORR: f64 = 0.90;
const MELODY_BAND_HZ: f32 = 2_000.0;
const BAND_SLOTS: usize = 10;
const CARRIER_BARS: usize = 8;

const E3_HZ: f32 = 164.813_8;
const B3_HZ: f32 = 246.941_7;
const G_SHARP_4_HZ: f32 = 415.304_7;

fn assert_has_error_diagnostic(label: &str, script: &str) {
    let res = compile(script);
    let has_err = res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR);
    assert!(
        has_err,
        "{label}: expected SEVERITY_ERROR diagnostic, but compiled with diagnostics={:?}\nScript:\n{script}",
        res.diagnostics
    );
}

#[must_use]
fn render_and_check_bounds(label: &str, script: &str, secs: f32) -> (Vec<f32>, Vec<f32>, f32) {
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "{label}: expected 0 diagnostics, got: {:?}\nScript:\n{script}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("clean compile must yield graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(graph, false);
    rt.play();
    let frames = (SAMPLE_RATE_HZ * secs) as usize;
    let (left, right) = rt.process_block(frames);
    let mut peak = 0.0_f32;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(
            l.is_finite() && r.is_finite(),
            "{label}: non-finite sample rendered"
        );
        peak = peak.max(l.abs()).max(r.abs());
    }
    assert!(
        (MIN_AUDIBLE_PEAK..=MAX_UNIT_PEAK).contains(&peak),
        "{label}: expected peak in [{MIN_AUDIBLE_PEAK}, {MAX_UNIT_PEAK}], got {peak:.4}"
    );
    (left, right, peak)
}

#[must_use]
fn stereo_correlation(left: &[f32], right: &[f32]) -> f64 {
    let mut sum_ll = 0.0_f64;
    let mut sum_rr = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        let lf = f64::from(l);
        let rf = f64::from(r);
        sum_ll += lf * lf;
        sum_rr += rf * rf;
        sum_lr += lf * rf;
    }
    let denom = (sum_ll * sum_rr).sqrt().max(1e-12);
    sum_lr / denom
}

#[must_use]
fn dft_mag_at(samples: &[f32], freq_hz: f32) -> f64 {
    let n = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(SAMPLE_RATE_HZ);
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (idx, &s) in samples.iter().enumerate() {
        let phase = omega * (idx as f64);
        re += f64::from(s) * phase.cos();
        im -= f64::from(s) * phase.sin();
    }
    2.0 * re.hypot(im) / n
}

#[must_use]
fn build_multi_phrase_song(section_count: usize, run_salt: &str) -> String {
    let mut out = String::from(
        "\
bpm: 128
root: F3
scale: #minor
mastering: #raw
harmony [Fm9:1bar  Dbmaj7:1bar  Abmaj7:1bar  Eb7:1bar]

kick = Drum(#kick)
bass = Saw(cutoff: 340hz, decay: 200ms)
lead = Voice(voice: #nova, model: #formant, gain: 1.4)

",
    );
    for idx in 0..section_count {
        write!(
            out,
            "\
#sec_{idx} 4bars {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass.follow(harmony, [1 ~ _ 1  _ _ 5 _  1 ~ _ 1  _ _ <1 5> _])
    lead.gain 1.0 -> 1.6 over 4bars
    lead [F4:4 Ab4:4 C5:4 Bb4:4 | Ab4:4 G4:4 F4:8 | G4:4 Ab4:4 Bb4:4 C5:4 | Ab4:4 G4:4 F4:8]
        \"\"\"
        {run_salt}sec{idx}a two three four
        five six sev
        eight nine ten elev
        twel thir four
        \"\"\"
}}
"
        )
        .expect("append section to multi-phrase song");
    }
    out.push_str("\nsong {\n");
    for idx in 0..section_count {
        writeln!(out, "    #sec_{idx}").expect("append song row");
    }
    out.push_str("}\n");
    out
}

#[test]
fn diagnostics_reject_unknown_params_on_voice_de_ess_and_follow() {
    let cases = [
        (
            "Voice unknown kwarg",
            "bpm: 120\nlead = Voice(voice: #nova, totally_unknown_voice_param: 42)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "de_ess unknown kwarg",
            "bpm: 120\nlead = Saw().de_ess(threshold: -20db, totally_unknown_deess_param: 42)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "de_ess unknown kwarg alongside dur:",
            "bpm: 120\nlead = Saw()\n#v 1bar {\n    lead [C4:4 _ _ _]\n    lead.de_ess(dur: 1bar, totally_unknown_deess_param: 42)\n}\n",
        ),
        (
            "follow unknown kwarg",
            "bpm: 120\nroot: C3\nscale: #major\nharmony [C:1bar]\nbass = Saw()\n#v 1bar {\n    bass.follow(harmony, [1 5 1 5], totally_unknown_follow_param: 42)\n}\n",
        ),
    ];
    let mut accepted_silently = Vec::new();
    for (label, script) in cases {
        let res = compile(script);
        if !res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR) {
            accepted_silently.push(label);
        }
    }
    assert!(
        accepted_silently.is_empty(),
        "Compiler silently accepted unknown parameters without SEVERITY_ERROR diagnostics: {accepted_silently:?}"
    );
}

#[test]
fn diagnostics_reject_out_of_range_and_wrong_unit_on_voice_and_de_ess() {
    // SPEC.md §14.4:
    // `vibrato: 0..2 semitones; breath: 0..1; formant: -12..+12 semitones; gain: 0..4 or in dB.
    //  Values outside these ranges are errors.`
    // SPEC.md §9 & §20:
    // `Dynamics thresholds are always in dB: .de_ess(threshold: -26db, ratio: 4)`
    // `values without a unit or with the wrong unit; values out of range`
    let invalid_cases = [
        (
            "Voice(breath: 2.5) > 1.0",
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, breath: 2.5)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "Voice(breath: -0.2) < 0.0",
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, breath: -0.2)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "Voice(formant: +24semitones) > +12st",
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, formant: +24semitones)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "Voice(formant: -18semitones) < -12st",
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, formant: -18semitones)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "Voice(vibrato: 500hz) wrong unit hz",
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: 500hz)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "de_ess(threshold: 500hz) wrong unit hz",
            "bpm: 120\nlead = Saw().de_ess(threshold: 500hz, ratio: 4)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "de_ess(threshold: +12db) > 0dB",
            "bpm: 120\nlead = Saw().de_ess(threshold: +12db, ratio: 4)\nlead [C4:4 _ _ _]\n",
        ),
        (
            "de_ess(ratio: 50) > 20",
            "bpm: 120\nlead = Saw().de_ess(threshold: -20db, ratio: 50)\nlead [C4:4 _ _ _]\n",
        ),
    ];

    let mut accepted_silently = Vec::new();
    for (label, script) in invalid_cases {
        let res = compile(script);
        if !res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR) {
            accepted_silently.push(label);
        }
    }
    assert!(
        accepted_silently.is_empty(),
        "Compiler silently accepted out-of-range / wrong-unit parameters without error diagnostics: {accepted_silently:?}"
    );
}

#[test]
fn performance_148_bar_song_with_many_voice_phrases_scales_sub_quadratically_and_deterministically()
{
    let small_song = build_multi_phrase_song(SMALL_SONG_SECTIONS, "s36");
    let full_148_song = build_multi_phrase_song(FULL_148_BAR_SECTIONS, "s148");

    let t0 = Instant::now();
    let res_small = compile(&small_song);
    let small_secs = t0.elapsed().as_secs_f64().max(1e-4);
    assert!(
        res_small.diagnostics.is_empty(),
        "36-bar baseline must compile cleanly: {:?}",
        res_small.diagnostics
    );

    let t1 = Instant::now();
    let res_full = compile(&full_148_song);
    let full_secs = t1.elapsed().as_secs_f64();
    assert!(
        res_full.diagnostics.is_empty(),
        "148-bar Voice song must compile cleanly: {:?}",
        res_full.diagnostics
    );
    let full_graph = res_full.graph.expect("148-bar graph");
    assert!(
        (full_graph.loop_length_beats - 592.0).abs() < 1e-3,
        "148 bars in 4/4 must equal 592.0 beats, got {}",
        full_graph.loop_length_beats
    );

    let ratio = full_secs / small_secs;
    assert!(
        full_secs <= MAX_148_BAR_COMPILE_SECS && ratio <= MAX_SUBQUADRATIC_RATIO,
        "148-bar Voice compilation exhibited super-linear / quadratic cliff: T(36 bars)={small_secs:.3}s, T(148 bars)={full_secs:.3}s (ratio={ratio:.2}x, max={MAX_SUBQUADRATIC_RATIO:.1}x)"
    );

    // Multi-thread compile + offline render determinism check.
    let det_script = build_multi_phrase_song(2, "det");
    let renders: Vec<Vec<f32>> = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(2);
        for _ in 0..2 {
            let src = det_script.as_str();
            handles.push(scope.spawn(move || {
                let g = compile(src).graph.expect("deterministic graph");
                let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
                rt.load_graph(g, false);
                rt.render_offline(1.5).0
            }));
        }
        let mut results = Vec::with_capacity(handles.len());
        for handle in handles {
            results.push(handle.join().expect("render worker must not panic"));
        }
        results
    });
    assert!(
        renders[0]
            .iter()
            .zip(&renders[1])
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "Parallel compile + offline Voice renders must be bit-identical across threads"
    );
}

#[test]
fn listening_buried_lead_carrier_rule_downgrades_backing_melody_to_notice() {
    let carrier_part = PartLevel {
        part: String::from("main_lead"),
        role: PartRole::Melody,
        bars_playing: CARRIER_BARS,
        band_ratio_db: vec![None; BAND_SLOTS],
        main_band_hz: Some(MELODY_BAND_HZ),
        main_ratio_db: Some(2.0),
        loudness_share_lu: BURIED_LEAD_MAX_MUTE_DROP_LU + 1.2,
        audibility: Audibility::Leading,
        solo_lufs: Some(SECTION_LOUDNESS_LUFS - (BURIED_LEAD_MIN_UNDER_MIX_LU - 2.5)),
        solo_correlation: Some(HEALTHY_CORR),
    };
    let backing_part = PartLevel {
        part: String::from("backing_vox"),
        role: PartRole::Melody,
        bars_playing: CARRIER_BARS,
        band_ratio_db: vec![None; BAND_SLOTS],
        main_band_hz: Some(MELODY_BAND_HZ),
        main_ratio_db: Some(-10.0),
        loudness_share_lu: 0.2,
        audibility: Audibility::Buried,
        solo_lufs: Some(SECTION_LOUDNESS_LUFS - 9.0),
        solo_correlation: Some(HEALTHY_CORR),
    };
    let section = SectionProfile {
        span: SectionSpan {
            name: String::from("chorus"),
            start_bar: 0,
            end_bar: CARRIER_BARS,
        },
        start_secs: 0.0,
        loudness_lufs: SECTION_LOUDNESS_LUFS,
        loudness_change_lu: None,
        stereo_width: 0.45,
        crest_db: Some(9.0),
        tone: None,
        parts_playing: vec![String::from("main_lead"), String::from("backing_vox")],
        onsets_per_bar: 8.0,
        roughness: None,
        key: None,
        levels: vec![carrier_part, backing_part],
        part_dynamics: Vec::new(),
    };
    let sections = [section];
    let findings = derive_findings(&FindingInputs {
        sections: &sections,
        parts: &[],
        part_bars_playing: &[],
        events: &[],
        first_bar: 0,
        clashes: &[],
        bar_roughness: &[],
        static_stretches: &[],
        repeated_sections: &[],
    });
    let buried: Vec<_> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::BuriedLead)
        .collect();
    assert_eq!(
        buried.len(),
        1,
        "Expected 1 BuriedLead finding: {findings:?}"
    );
    assert_eq!(buried[0].severity, Severity::Notice);
    assert_eq!(buried[0].parts, vec![String::from("backing_vox")]);
    assert!(
        buried[0].detail.contains("main_lead"),
        "Notice detail must name carrier `main_lead`, got: {}",
        buried[0].detail
    );
}

#[cfg(feature = "native-codecs")]
#[test]
fn listening_session_preserves_all_sections_and_detects_buried_lead_in_3_4_meter() {
    use tonalang::analysis::listening::session::{ListenRequest, run_listening_session};

    // Three 1-bar sections in `meter: 3/4` (`0..3`, `3..6`, `6..9` beats = 3 bars total).
    // In `#chorus` (bar 3), `lead` drops to `@0.12` and is buried beneath `kick` + `pad`.
    let script = "\
bpm: 120
meter: 3/4
mastering: #raw
automix: false
kick = Drum(#kick, gain: 0.9)
pad  = Saw(voices: 4, cutoff: 1.8khz, gain: 0.55)
lead = Voice(voice: #nova, model: #formant, gain: 1.6)

#intro 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _]
    pad  [Cm:3beats]
    lead [G4@1.0:4 C5@1.0:4 Eb5@1.0:4]
        \"loud clear one\"
}

#verse 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _]
    pad  [Ab:3beats]
    lead [C5@1.0:4 Bb4@1.0:4 G4@1.0:4]
        \"loud clear two\"
}

#chorus 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _]
    pad  [Fm:3beats]
    lead [F4@0.12:4 Ab4@0.12:4 C5@0.12:4]
        \"lost in mix\"
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "3/4 listening script must compile cleanly: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("3/4 compiled graph");
    let out_dir = tempfile::tempdir().expect("temp listening output dir");
    let outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "ml75_three_four_buried_lead",
        sample_rate: SAMPLE_RATE_HZ,
        window: None,
        out_dir: out_dir.path(),
    })
    .expect("run_listening_session must succeed on 3/4 song");

    let section_names: Vec<&str> = outcome
        .report
        .sections
        .iter()
        .map(|s| s.span.name.as_str())
        .collect();
    assert_eq!(
        section_names,
        vec!["intro", "verse", "chorus"],
        "`--listen` hardcoded 4/4 `BEATS_PER_BAR = 4.0` and dropped `#chorus` from a 3-bar `meter: 3/4` song: sections={section_names:?}"
    );
    let chorus_buried = outcome.report.findings.iter().any(|f| {
        f.kind == FindingKind::BuriedLead
            && f.section.as_deref() == Some("chorus")
            && f.parts.iter().any(|p| p == "lead")
    });
    assert!(
        chorus_buried,
        "Expected `--listen` to flag buried `lead` in 3/4 `#chorus`, got findings={:#?}",
        outcome.report.findings
    );
}

#[test]
fn stdlib_kits_basses_and_guitars_compile_render_and_uphold_documented_character() {
    // 1. `kit: #studio_kit` (`drums/kits.tona`): maps kick/snare/rim/hats/ride/crash/toms cleanly,
    //    `hat_o` sustains longer than `hat_c`, and missing `clap` is a compile error.
    let studio_kit_script = "\
bpm: 120
mastering: #raw
automix: false
kit: #studio_kit
#groove 1bar {
    kick   [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    snare  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    rim    [_ _ x _  _ _ _ _  _ _ x _  _ _ _ _]
    hat_c  [x _ x _  x _ x _  x _ x _  x _ x _]
    hat_o  [_ _ _ x  _ _ _ _  _ _ _ x  _ _ _ _]
    ride   [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    crash  [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    tom_lo [_ _ _ _  _ _ _ _  _ _ _ _  x _ _ _]
    tom_hi [_ _ _ _  _ _ _ _  _ _ _ _  _ _ x _]
}
";
    let (_, _, kit_peak) = render_and_check_bounds(
        "studio_kit full mapping",
        studio_kit_script,
        RENDER_TWO_SECS,
    );
    assert!(kit_peak >= MIN_AUDIBLE_PEAK);

    let (hat_c_l, _, _) = render_and_check_bounds(
        "studio_kit hat_c",
        "bpm: 120\nmastering: #raw\nautomix: false\nkit: #studio_kit\n#g 1bar {\n    hat_c [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n",
        1.0,
    );
    let (hat_o_l, _, _) = render_and_check_bounds(
        "studio_kit hat_o",
        "bpm: 120\nmastering: #raw\nautomix: false\nkit: #studio_kit\n#g 1bar {\n    hat_o [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n",
        1.0,
    );
    let tail_lo = (0.12 * SAMPLE_RATE_HZ) as usize;
    let tail_hi = (0.38 * SAMPLE_RATE_HZ) as usize;
    let hat_c_tail_e: f64 = hat_c_l[tail_lo..tail_hi]
        .iter()
        .map(|&s| f64::from(s).powi(2))
        .sum();
    let hat_o_tail_e: f64 = hat_o_l[tail_lo..tail_hi]
        .iter()
        .map(|&s| f64::from(s).powi(2))
        .sum();
    assert!(
        hat_o_tail_e > hat_c_tail_e * 4.0,
        "`studio_kit` open hat (`hat_o`) must sustain longer than closed hat (`hat_c`): hat_o_tail={hat_o_tail_e:.6}, hat_c_tail={hat_c_tail_e:.6}"
    );

    // 2. Bass presets (`FingerBass`, `FmBass`, `UprightBass`, `SubBass` in `bass.tona`):
    //    documented invariant: "Every bass is mono-compatible and centred (`keyboard_pan: 0`)".
    for bass_preset in ["FingerBass", "FmBass", "UprightBass", "SubBass"] {
        let script = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nbass = {bass_preset}()\n#g 1bar {{\n    bass [E1:4 G1:4 A1:4 B1:4]\n}}\n"
        );
        let (left, right, _) = render_and_check_bounds(bass_preset, &script, RENDER_TWO_SECS);
        let corr = stereo_correlation(&left, &right);
        assert!(
            corr >= MIN_MONO_BASS_CORRELATION,
            "{bass_preset} violated bass.tona mono-compatible centred invariant: L/R correlation={corr:.4} (< {MIN_MONO_BASS_CORRELATION})"
        );
    }

    // 3. Plucked / guitar presets (`AcousticGuitar`, `NylonPluck`, plus any `preset Name` in
    //    `stdlib/instruments/guitars.tona` if added by a parallel session): polyphonic chord test.
    let mut guitar_presets = vec![String::from("AcousticGuitar"), String::from("NylonPluck")];
    let guitars_vs_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib/instruments/guitars.tona");
    if guitars_vs_path.is_file() {
        let raw = std::fs::read_to_string(&guitars_vs_path).expect("read guitars.tona");
        for line in raw.lines() {
            if let Some(rest) = line.trim().strip_prefix("preset ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() && !guitar_presets.contains(&name) {
                    guitar_presets.push(name);
                }
            }
        }
    }

    for preset_name in &guitar_presets {
        let chord_script = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ngtr = {preset_name}()\n#g 1bar {{\n    gtr [<E3 B3 G#4>:16]\n}}\n"
        );
        let (chord_l, _, _) = render_and_check_bounds(preset_name, &chord_script, RENDER_TWO_SECS);
        let seg = &chord_l[(0.05 * SAMPLE_RATE_HZ) as usize..(0.80 * SAMPLE_RATE_HZ) as usize];
        let e3_mag = dft_mag_at(seg, E3_HZ);
        let b3_mag = dft_mag_at(seg, B3_HZ);
        let gs4_mag = dft_mag_at(seg, G_SHARP_4_HZ);
        assert!(
            e3_mag > 1e-4 && b3_mag > 1e-4 && gs4_mag > 1e-4,
            "{preset_name} failed polyphonic triad check `<E3 B3 G#4>`: mag(E3)={e3_mag:.5}, mag(B3)={b3_mag:.5}, mag(G#4)={gs4_mag:.5}"
        );
    }
}

#[test]
fn stdlib_kit_missing_voice_reports_diagnostic_per_kits_vs_contract() {
    // `crates/tonalang/stdlib/drums/kits.tona` lines 5–6:
    // "Not every kit has every voice (a jazz kit has no clap); sequencing a missing voice is an error,
    //  so you hear about it instead of getting silence."
    assert_has_error_diagnostic(
        "jazz_kit missing clap voice",
        "bpm: 120\nkit: #jazz_kit\n#g 1bar {\n    clap [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n}\n",
    );
    assert_has_error_diagnostic(
        "studio_kit missing clap voice",
        "bpm: 120\nkit: #studio_kit\n#g 1bar {\n    clap [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n}\n",
    );
}
