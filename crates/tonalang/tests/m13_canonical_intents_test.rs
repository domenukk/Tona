//! M13.4 Integration & Property Tests: Canonical `SPEC.md` syntax everywhere the studio writes.
//!
//! Verifies that `DEFAULT_INITIAL_SCRIPT`, all `lens::track_stems` parameter/sampler mutators,
//! `lens::device_args` slot mutators, and `execute_studio_command_json` domain events:
//! 1. Emit zero Appendix B legacy spellings (dot-qualified units such as `.ms`/`.hz`, `.dB`,
//!    `{ }` constructors, `>` pipes, `.automate`, `.envelope`),
//! 2. Compile with zero error diagnostics, and
//! 3. Satisfy `format_script(&out) == out` when starting from canonical input.

use tonalang::{
    DEFAULT_INITIAL_SCRIPT,
    analysis::AudioAnalyzer,
    compile,
    formatter::format_script,
    lens::{
        SurgicalEditResult,
        device_args::{ArgValue, reset_device_arg, set_device_arg},
        module_params::ParamValueUnit,
        track_stems::{
            SampleChopParamsUpdate, SampleChopSpawnParams, VideoOutStageUpdate,
            commit_touch_automation_envelope_in_source, commit_xy_morph_pad_in_source,
            customize_spawned_sample_chop_source, replace_sample_chop_steps_in_source,
            set_track_adsr_in_source, set_track_drive_in_source, set_track_eq_low_shelf_in_source,
            set_track_filter_cutoff_resonance_in_source, set_track_macro_rack_mode_in_source,
            set_track_reverb_2d_in_source, set_track_sample_reverse_in_source,
            set_track_waveform_in_source, set_track_wavetable_2d_in_source,
            slice_sample_to_drum_pattern_in_source, spawn_sample_chop_in_source,
            update_sample_chop_parameters_in_source, update_scale_in_source,
            update_video_out_stage_in_source,
        },
    },
    types::constants::SEVERITY_ERROR,
};

const FORBIDDEN_BRACE_CONSTRUCTORS: &[&str] = &[
    "PolySynth {",
    "DrumMachine {",
    "Drum {",
    "Saw {",
    "Chorus {",
    "Reverb {",
    "Delay {",
    "Eq {",
    "LowPass {",
    "HighPass {",
    "LadderFilter {",
    "MacroRack {",
    "Sampler {",
    "Sample {",
    "VideoOut {",
];

/// Dot-qualified unit suffixes removed by SPEC Appendix B (`420.hz` is written `420hz`).
const DOT_QUALIFIED_UNITS: &[&str] =
    &["hz", "khz", "ms", "s", "db", "bar", "bars", "beat", "beats"];

fn assert_zero_appendix_b_spellings(source: &str, context: &str) {
    assert!(
        !source.contains(".dB"),
        "[{context}] Forbidden '.dB' (must be 'db') in:\n{source}"
    );
    assert!(
        !source.contains(".automate("),
        "[{context}] Forbidden '.automate(' in:\n{source}"
    );
    assert!(
        !source.contains(".envelope("),
        "[{context}] Forbidden '.envelope(' in:\n{source}"
    );
    for ctor in FORBIDDEN_BRACE_CONSTRUCTORS {
        assert!(
            !source.contains(ctor),
            "[{context}] Forbidden Appendix B brace constructor '{ctor}' in:\n{source}"
        );
    }

    for (line_idx, line) in source.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        assert!(
            !code.contains(" > "),
            "[{context}] Forbidden '>' pipe on line {}:\n{line}\nFull source:\n{source}",
            line_idx + 1
        );
        // SPEC §3 / Appendix B: units attach directly to the number (`15ms`, `2.4s`, `-3db`);
        // dot-qualified units (`15.ms`, `2.4.s`, `-3.db`) are removed spellings.
        let bytes = code.as_bytes();
        for i in 1..bytes.len() {
            if bytes[i] != b'.' || !bytes[i - 1].is_ascii_digit() {
                continue;
            }
            let word_end = bytes[i + 1..]
                .iter()
                .position(|b| !b.is_ascii_alphanumeric() && *b != b'_')
                .map_or(bytes.len(), |offset| i + 1 + offset);
            let word = &code[i + 1..word_end];
            assert!(
                !DOT_QUALIFIED_UNITS.contains(&word),
                "[{context}] Forbidden dot-qualified '.{word}' unit literal on line {}: {line}",
                line_idx + 1
            );
        }
    }
}

fn assert_compiles_cleanly(source: &str, context: &str) {
    let result = compile(source);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "[{context}] Expected 0 compile errors, got: {errors:?}\nSource:\n{source}"
    );
}

fn assert_canonical(source: &str, context: &str) {
    assert_zero_appendix_b_spellings(source, context);
    assert_compiles_cleanly(source, context);
    let formatted = format_script(source);
    assert_eq!(
        formatted, source,
        "[{context}] Expected format_script(source) == source.\nFormatted:\n{formatted}\nActual:\n{source}"
    );
}

const CANONICAL_MUTATOR_FIXTURE: &str = r#"bpm: 128
root: C3
scale: #minor

kick  = Drum(#kick, punch: 0.72, decay: 210ms, gain: 0.92)
snare = Drum(#snare, tone: 0.52, decay: 180ms, gain: 0.86)
hat   = Drum(#hat_closed, decay: 65ms, gain: 0.62)
clap  = Drum(#clap, decay: 210ms, gain: 0.78).reverb(mode: #plate, decay: 1.4s, mix: 0.24)
sub = PolySynth(
    waveform: #saw,
    cutoff: 420hz,
    decay: 260ms,
    sustain: 0.65,
    release: 240ms,
    drive: 0.34,
    gain: 0.92,
)
lead = PolySynth(waveform: #saw, cutoff: 3.6khz, res: 0.28, gain: 0.72)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    clap [x(3, 8)]
    sub  [C2 _ Eb2 _  G2 _ Bb2 _]
    lead [C4 _ Eb4 _  G4 _ F4 _]
}

song {
    #intro
}
"#;

#[test]
fn test_default_initial_script_is_canonical_and_lint_free() {
    assert_canonical(DEFAULT_INITIAL_SCRIPT, "DEFAULT_INITIAL_SCRIPT");

    let compiled = compile(DEFAULT_INITIAL_SCRIPT);
    let graph = compiled.graph.expect("DEFAULT_INITIAL_SCRIPT graph");
    let bpm = graph.bpm;
    let analyzer = AudioAnalyzer::new(44_100.0);
    let findings = analyzer.lint_graph(&graph);
    assert!(
        findings.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must have 0 mix lint findings, got: {findings:?}"
    );

    let mut rt = tonalang::runtime::AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(8.0);
    let report = analyzer.analyze(&left, &right, bpm);
    let unexpected_diags: Vec<&String> = report
        .diagnostics
        .iter()
        .filter(|d| {
            !d.starts_with("PASS:")
                && !d.starts_with("TONAL: dull")
                && !d.starts_with("TONAL: no_air")
        })
        .collect();
    assert!(
        report.verdict().starts_with("PASSED") && unexpected_diags.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must pass all technical checks (only intentional VHS low-fi tonal slope permitted), verdict='{}', unexpected: {:?}, all: {:?}",
        report.verdict(),
        unexpected_diags,
        report.diagnostics
    );
    assert_eq!(report.clipping_samples_count, 0);
    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    assert!(report.true_peak_db_l <= -1.0);
    assert!(
        report.stereo_width >= 0.25,
        "DEFAULT_INITIAL_SCRIPT stereo_width {} must be >= 0.25",
        report.stereo_width
    );
}

#[test]
fn test_all_set_track_and_sample_helpers_emit_canonical_spec_syntax() {
    // 1. ADSR on track with constructor slot 0 updates slot 0 args in place
    let adsr_slot0 =
        set_track_adsr_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", 12, 220, 0.75, 1200);
    assert!(
        adsr_slot0.contains(
            "    decay: 220ms,\n    sustain: 0.75,\n    release: 1.2s,\n    drive: 0.34,\n    gain: 0.92,\n    attack: 12ms,"
        ),
        "Unexpected adsr_slot0:\n{adsr_slot0}"
    );
    assert_canonical(&adsr_slot0, "set_track_adsr_in_source (slot 0)");

    // 2. ADSR fallback when track already has .adsr(...) statement
    let with_adsr_stmt = format!(
        "{CANONICAL_MUTATOR_FIXTURE}\nlead.adsr(attack: 10ms, decay: 100ms, sustain: 0.5, release: 200ms)\n"
    );
    let adsr_updated = set_track_adsr_in_source(&with_adsr_stmt, "lead", 25, 350, 0.8, 1500);
    assert!(
        adsr_updated.contains("lead.adsr(attack: 25ms, decay: 350ms, sustain: 0.8, release: 1.5s)"),
        "Unexpected adsr_updated:\n{adsr_updated}"
    );
    assert_canonical(&adsr_updated, "set_track_adsr_in_source (.adsr fallback)");

    // 3. EQ low-shelf fallback (`sub` has no `.eq(...)`) and slot update
    let eq_fallback =
        set_track_eq_low_shelf_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", 250.0, 4.5);
    assert!(eq_fallback.contains("sub.eq(low_freq: 250hz, low_gain: 4.5db)"));
    assert_canonical(&eq_fallback, "set_track_eq_low_shelf_in_source (fallback)");

    let eq_chained_src = r#"bpm: 128

lead = Saw(cutoff: 1.2khz).eq(low_freq: 180hz, low_gain: -2db)
"#;
    assert_canonical(eq_chained_src, "eq_chained_src initial");
    let eq_slot_updated = set_track_eq_low_shelf_in_source(eq_chained_src, "lead", 1200.0, 3.0);
    assert!(eq_slot_updated.contains(".eq(low_freq: 1.2khz, low_gain: 3db)"));
    assert_canonical(&eq_slot_updated, "set_track_eq_low_shelf_in_source (slot)");

    // 4. Filter cutoff & resonance fallback (`sub` has no `.lpf`/`.hpf` FX stage) and slot update
    let flt_fallback =
        set_track_filter_cutoff_resonance_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", 1600.0, 0.55);
    assert!(flt_fallback.contains("sub.lpf(cutoff: 1.6khz, res: 0.55)"));
    assert_canonical(
        &flt_fallback,
        "set_track_filter_cutoff_resonance_in_source (fallback)",
    );

    let flt_chained_src = r#"bpm: 128

lead = Saw(cutoff: 2khz).lpf(cutoff: 800hz, res: 0.3)
"#;
    assert_canonical(flt_chained_src, "flt_chained_src initial");
    let flt_slot_updated =
        set_track_filter_cutoff_resonance_in_source(flt_chained_src, "lead", 2400.0, 0.7);
    assert!(flt_slot_updated.contains(".lpf(cutoff: 2.4khz, res: 0.7)"));
    assert_canonical(
        &flt_slot_updated,
        "set_track_filter_cutoff_resonance_in_source (slot)",
    );

    // 5. Wavetable 2D & Drive
    let wt = set_track_wavetable_2d_in_source(CANONICAL_MUTATOR_FIXTURE, "lead", 0.64, 0.4);
    assert!(wt.contains("lead.wavetable(morph: 0.64, drive: 0.4)"));
    assert_canonical(&wt, "set_track_wavetable_2d_in_source");

    let drv = set_track_drive_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", 0.5);
    assert!(drv.contains("sub.drive(0.5)"));
    assert_canonical(&drv, "set_track_drive_in_source");

    // 6. Reverb 2D inline slot update (`clap` chains `.reverb(...)`) and fallback (`sub` has none)
    let rev_slot = set_track_reverb_2d_in_source(CANONICAL_MUTATOR_FIXTURE, "clap", 0.35, 2.4);
    assert!(
        rev_slot.contains(".reverb(mode: #plate, decay: 2.4s, mix: 0.35)"),
        "Expected inline .reverb slot update on clap, got:\n{rev_slot}"
    );
    assert_canonical(&rev_slot, "set_track_reverb_2d_in_source (slot)");

    let rev_fallback = set_track_reverb_2d_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", 0.35, 2.4);
    assert!(
        rev_fallback.contains("sub.reverb(mix: 0.35, decay: 2.4s)"),
        "Expected fallback sub.reverb(...) statement, got:\n{rev_fallback}"
    );
    assert_canonical(&rev_fallback, "set_track_reverb_2d_in_source (fallback)");

    // 7. Sample reverse (on a Sample track) & MacroRack mode
    let sample_track_src = r#"bpm: 128
root: C3
scale: #minor

amen = Sample("drum_break_120bpm.wav")
"#;
    assert_canonical(sample_track_src, "sample_track_src initial");
    let rev_smp = set_track_sample_reverse_in_source(sample_track_src, "amen", true);
    assert!(rev_smp.contains("amen.reverse()"));
    assert_canonical(&rev_smp, "set_track_sample_reverse_in_source");

    let rack = set_track_macro_rack_mode_in_source(CANONICAL_MUTATOR_FIXTURE, "lead", "parallel");
    assert!(rack.contains("lead_rack = MacroRack(mode: #parallel)"));
    assert_zero_appendix_b_spellings(&rack, "set_track_macro_rack_mode_in_source");
    assert_eq!(format_script(&rack), rack);

    // 8. Waveform selection
    let wave = set_track_waveform_in_source(CANONICAL_MUTATOR_FIXTURE, "sub", "#triangle");
    assert!(wave.contains("waveform: #triangle"));
    assert_canonical(&wave, "set_track_waveform_in_source");

    // 9. Touch automation envelope -> canonical song { } automation lane
    let auto = commit_touch_automation_envelope_in_source(
        CANONICAL_MUTATOR_FIXTURE,
        "lead",
        "cutoff",
        &[(0.0, 420.0), (4.0, 2400.0)],
    );
    assert!(auto.contains("lead.cutoff  1: 420hz  2: 2.4khz"));
    assert_canonical(&auto, "commit_touch_automation_envelope_in_source");

    let auto_gain = commit_touch_automation_envelope_in_source(
        &auto,
        "sub",
        "gain",
        &[(0.0, -3.0), (4.0, 1.5)],
    );
    // SPEC §13.4 layout: lane target columns are aligned within the lanes group, in dB units.
    assert!(
        auto_gain.contains("sub.gain     1: -3db  2: 1.5db"),
        "{auto_gain}"
    );
    assert_canonical(
        &auto_gain,
        "commit_touch_automation_envelope_in_source (db)",
    );

    // 10. XY morph pad & VideoOut stage
    let xy = commit_xy_morph_pad_in_source(CANONICAL_MUTATOR_FIXTURE, "lead", 0.4, 0.85, 120);
    assert!(xy.contains("lead.morph_xy(x: 0.4, y: 0.85, return: 120ms)"));
    assert_canonical(&xy, "commit_xy_morph_pad_in_source");

    let stage = update_video_out_stage_in_source(
        CANONICAL_MUTATOR_FIXTURE,
        &VideoOutStageUpdate {
            var_name: "stage",
            scene: "#neon_tunnel",
            spectrum_mode: "#horizon_bars",
            scope_mode: "#lissajous",
            color_theme: "#cyberpunk",
            mirror_mode: "#quad",
            bloom: 0.75,
            strobe: 0.15,
        },
    );
    assert!(stage.contains("stage = VideoOut("));
    assert_canonical(&stage, "update_video_out_stage_in_source");

    // 11. Sample chop helpers & customize_spawned_sample_chop_source
    let sample_base = r#"bpm: 128
root: C3
scale: #minor

#intro 4bars {
    amen_chop [0 1 2 3]
}
"#;
    let spawned = spawn_sample_chop_in_source(
        r#"bpm: 128
root: C3
scale: #minor
"#,
        &SampleChopSpawnParams {
            instrument_id: "amen_chop",
            file_name: "drum_break_120bpm.wav",
            slice_count: 8,
            start_ratio: 0.0,
            end_ratio: 1.0,
            pitch_semitones: 0.0,
            cutoff_hz: 5200.0,
            resonance_q: 0.35,
            filter_mode: "lpf",
        },
    );
    assert_zero_appendix_b_spellings(&spawned, "spawn_sample_chop_in_source");
    assert_compiles_cleanly(&spawned, "spawn_sample_chop_in_source");

    let chopped = update_sample_chop_parameters_in_source(
        sample_base,
        &SampleChopParamsUpdate {
            instrument_id: "amen_chop",
            sample_path: "drum_break_120bpm.wav",
            slice_count: 8,
            start_ratio: 0.1,
            end_ratio: 0.9,
            pitch_semitones: 2.0,
            cutoff_hz: 3600.0,
            resonance_q: 0.45,
            filter_mode: "hpf",
            fade_in_ratio: 0.0,
            fade_out_ratio: 0.0,
            update_bounds_comment: false,
            wrapped_step_tokens: &[
                String::from("0"),
                String::from("1"),
                String::from("2"),
                String::from("3"),
            ],
        },
    );
    assert_canonical(&chopped, "update_sample_chop_parameters_in_source");

    let replaced_steps = replace_sample_chop_steps_in_source(
        &chopped,
        "amen_chop",
        &[
            String::from("3"),
            String::from("2"),
            String::from("1"),
            String::from("0"),
        ],
    );
    assert_canonical(&replaced_steps, "replace_sample_chop_steps_in_source");

    let resliced = slice_sample_to_drum_pattern_in_source(&replaced_steps, "amen_chop", 4);
    assert_zero_appendix_b_spellings(&resliced, "slice_sample_to_drum_pattern_in_source");
    assert_compiles_cleanly(&resliced, "slice_sample_to_drum_pattern_in_source");

    let customized = customize_spawned_sample_chop_source(
        SurgicalEditResult {
            new_source: String::from(
                r#"bpm: 128

chop_1 = Sampler { waveform: #saw }
"#,
            ),
            edit_start_byte: 0,
            edit_end_byte: 0,
            replacement_text: String::new(),
            diagnostics: Vec::new(),
        },
        "chop_1",
        Some("drum_break_120bpm.wav"),
        Some(16),
    );
    assert_eq!(
        customized.new_source,
        r#"bpm: 128

chop_1 = Sample("drum_break_120bpm.wav").slice(16)
"#
    );
    assert_canonical(
        &customized.new_source,
        "customize_spawned_sample_chop_source",
    );
}

#[test]
fn test_property_fuzz_all_studio_intents_preserve_canonical_formatting() {
    use fast_rands::Rand as _;
    let mut rng = fast_rands::RomuDuoJrRand::with_seed(0x1340_CAFE_BEEF_1337);
    let mut next_usize = |bound: usize| (rng.next() as usize) % bound;
    let tracks = ["warm_bass", "lead", "kick", "snare", "hat_c", "pad"];
    let waveforms = ["#saw", "#square", "#triangle", "#sine"];
    let scales = ["minor", "dorian", "phrygian", "major"];
    let roots = ["C3", "D3", "Eb3", "F3", "G3"];
    let rack_modes = ["parallel", "serial", "band_split", "mid_side"];

    for run in 0..8 {
        let mut current = String::from(DEFAULT_INITIAL_SCRIPT);
        assert_canonical(&current, "fuzz initial");

        for step in 0..16 {
            let action = next_usize(12);
            let ctx = format!("fuzz run={run} step={step} action={action}");
            current = match action {
                0 => {
                    let root = roots[next_usize(roots.len())];
                    let scale = scales[next_usize(scales.len())];
                    update_scale_in_source(&current, root, scale)
                }
                1 => {
                    let target = if next_usize(2) == 0 {
                        "warm_bass"
                    } else {
                        "lead"
                    };
                    let a = (next_usize(90) as u32) + 5;
                    let d = (next_usize(800) as u32) + 100;
                    let s = ((next_usize(90) as f64) + 10.0) / 100.0;
                    let r = (next_usize(1500) as u32) + 50;
                    set_track_adsr_in_source(&current, target, a, d, s, r)
                }
                2 => {
                    let target = tracks[next_usize(tracks.len())];
                    let freq = ((next_usize(18) + 1) * 100) as f64;
                    let gain = (next_usize(25) as f64) - 12.0;
                    set_track_eq_low_shelf_in_source(&current, target, freq, gain)
                }
                3 => {
                    let target = tracks[next_usize(tracks.len())];
                    let cutoff = ((next_usize(30) + 2) * 100) as f64;
                    let res = ((next_usize(85) + 10) as f64) / 100.0;
                    set_track_filter_cutoff_resonance_in_source(&current, target, cutoff, res)
                }
                4 => {
                    let target = if next_usize(2) == 0 {
                        "warm_bass"
                    } else {
                        "lead"
                    };
                    let morph = ((next_usize(90) + 5) as f64) / 100.0;
                    let drive = ((next_usize(90) + 5) as f64) / 100.0;
                    set_track_wavetable_2d_in_source(&current, target, morph, drive)
                }
                5 => {
                    let target = tracks[next_usize(tracks.len())];
                    let drive = ((next_usize(100) + 1) as f64) / 100.0;
                    set_track_drive_in_source(&current, target, drive)
                }
                6 => {
                    let target = tracks[next_usize(tracks.len())];
                    let mix = ((next_usize(90) + 5) as f64) / 100.0;
                    let decay = ((next_usize(40) + 5) as f64) / 10.0;
                    set_track_reverb_2d_in_source(&current, target, mix, decay)
                }
                7 => {
                    let rate = ((next_usize(30) + 2) as f64) / 10.0;
                    let val = ArgValue::Number {
                        value: rate,
                        unit: ParamValueUnit::Hertz,
                    };
                    match set_device_arg(&current, "lead", 1, "rate", &val) {
                        Ok(edit) => edit.new_source,
                        Err(_err) => current,
                    }
                }
                8 => {
                    let target = if next_usize(2) == 0 {
                        "warm_bass"
                    } else {
                        "lead"
                    };
                    let wave = waveforms[next_usize(waveforms.len())];
                    set_track_waveform_in_source(&current, target, wave)
                }
                9 => {
                    let target = if next_usize(2) == 0 {
                        "warm_bass"
                    } else {
                        "lead"
                    };
                    let v1 = ((next_usize(8) + 2) * 100) as f64;
                    let v2 = ((next_usize(20) + 10) * 100) as f64;
                    commit_touch_automation_envelope_in_source(
                        &current,
                        target,
                        "cutoff",
                        &[(0.0, v1), (4.0, v2)],
                    )
                }
                10 => {
                    let target = tracks[next_usize(tracks.len())];
                    let x = ((next_usize(90) + 5) as f64) / 100.0;
                    let y = ((next_usize(90) + 5) as f64) / 100.0;
                    let ret = ((next_usize(15) + 1) * 100) as u32;
                    commit_xy_morph_pad_in_source(&current, target, x, y, ret)
                }
                _ => {
                    let punch = ((next_usize(80) + 10) as f64) / 100.0;
                    let val = ArgValue::Number {
                        value: punch,
                        unit: ParamValueUnit::Plain,
                    };
                    match set_device_arg(&current, "kick", 0, "punch", &val) {
                        Ok(edit) => edit.new_source,
                        Err(_err) => current,
                    }
                }
            };
            assert_canonical(&current, &ctx);
        }

        // Also test reset_device_arg on a newly inserted device arg
        let with_tone = set_device_arg(
            &current,
            "kick",
            0,
            "tone",
            &ArgValue::Number {
                value: 0.6,
                unit: ParamValueUnit::Plain,
            },
        )
        .expect("insert kick tone");
        assert_canonical(&with_tone.new_source, "after set_device_arg kick tone");
        let after_reset =
            reset_device_arg(&with_tone.new_source, "kick", 0, "tone").expect("reset kick tone");
        assert_canonical(&after_reset.new_source, "after reset_device_arg kick tone");

        for mode in rack_modes {
            let with_rack =
                set_track_macro_rack_mode_in_source(&after_reset.new_source, "lead", mode);
            assert_zero_appendix_b_spellings(&with_rack, "fuzz macro rack mode");
            assert_eq!(format_script(&with_rack), with_rack);
        }
    }
}

#[cfg(feature = "server")]
#[test]
fn test_studio_domain_events_dispatch_emit_canonical_spec_syntax() {
    let events = [
        serde_json::json!({ "event_kind": "reset_project_to_starter" }),
        serde_json::json!({
            "event_kind": "set_track_adsr",
            "track_id": "warm_bass",
            "attack_ms": 15,
            "decay_ms": 240,
            "sustain": 0.72,
            "release_ms": 1200
        }),
        serde_json::json!({
            "event_kind": "set_track_eq_low_shelf",
            "track_id": "lead",
            "freq_hz": 220.0,
            "gain_db": 4.5
        }),
        serde_json::json!({
            "event_kind": "set_track_filter_cutoff_resonance",
            "track_id": "lead",
            "cutoff_hz": 1600.0,
            "resonance": 0.55
        }),
        serde_json::json!({
            "event_kind": "set_track_wavetable_2d",
            "track_id": "lead",
            "morph": 0.64,
            "drive": 0.42
        }),
        serde_json::json!({
            "event_kind": "set_track_drive",
            "track_id": "warm_bass",
            "drive": 0.5
        }),
        serde_json::json!({
            "event_kind": "set_track_reverb_2d",
            "track_id": "lead",
            "mix": 0.35,
            "decay_sec": 2.4
        }),
        serde_json::json!({
            "event_kind": "set_track_waveform",
            "track_id": "warm_bass",
            "waveform": "#triangle"
        }),
        serde_json::json!({
            "event_kind": "commit_touch_automation_envelope",
            "track_id": "lead",
            "param_name": "cutoff",
            "points": [[0.0, 420.0], [4.0, 2400.0]]
        }),
        serde_json::json!({
            "event_kind": "commit_xy_morph_pad",
            "track_id": "lead",
            "x": 0.42,
            "y": 0.78,
            "return_ms": 100
        }),
        serde_json::json!({
            "event_kind": "update_video_out_stage",
            "var_name": "stage",
            "scene": "#neon_tunnel",
            "spectrum_mode": "#horizon_bars",
            "scope_mode": "#lissajous",
            "color_theme": "#cyberpunk",
            "mirror_mode": "#quad",
            "bloom": 0.68,
            "strobe": 0.12
        }),
    ];

    for (idx, event) in events.iter().enumerate() {
        let raw = tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": event
            })
            .to_string(),
        );
        let resp: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON response");
        assert_eq!(resp["type"], "document_updated", "event {idx}: {resp}");
        let code = resp["code"].as_str().expect("code string");
        assert_canonical(code, &format!("StudioDomainEvent step {idx}: {event}"));
    }
}
