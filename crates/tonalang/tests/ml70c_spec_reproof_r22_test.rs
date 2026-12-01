//! `ML.70c` Round-22 Gate R regression suite covering `R22-F01` .. `R22-F05`:
//! - `R22-F01`: `tona-fmt` (`order_file_canonical`) places inline `module <name> { ... }`
//!   definitions before local `use` imports and `song { }` so formatted selective imports compile
//!   with zero diagnostics and audible output.
//! - `R22-F02`: User-defined instrument `preset` calls reject non-`Drum` dotted kwargs, unknown
//!   `Drum` voice prefixes, and unknown named args with `SEVERITY_ERROR`, while accepting formal
//!   preset parameters and valid underlying module overrides.
//! - `R22-F03`: `Drum` kit-wide and dotted per-pad `decay` reject wrong units (`hz`, `db`) and
//!   out-of-range SI durations (`99s`) with `SEVERITY_ERROR`, while accepting valid SI/ms values.
//! - `R22-F04`: Numeric named parameters reject `#tag` symbols (`Drum(kick.decay: #bogus_tag)`,
//!   `Saw(cutoff: #bogus_tag)`) and dotted `Drum` sub-pads reject kit-only keys (`voices`,
//!   `spread`, `master_tune`), while valid enum/tag parameters compile cleanly.
//! - `R22-F05`: Dotted `Drum` Appendix B removed spellings (`kick.resonance`, `kick.vol`,
//!   `kick.dec`) emit `DiagnosticCode::RemovedSpelling` with valid canonical suggestions, while
//!   per-pad `fine`, `model`, `slice_start`, and `slice_len` compile and apply cleanly.

use tonalang::{
    compile, format_script,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_TWO_SEC: usize = 96_000;
const TWO_BARS_MULTIPLIER: usize = 2;
const PARAM_TOL: f32 = 1.0e-4;
const MIN_AUDIBLE_RMS: f32 = 5.0e-3;

const PRESET_KIT_DECAY_RT: f32 = 0.25;
const PRESET_SNARE_DECAY_RT: f32 = 0.45;
const KICK_220MS_RT: f32 = 0.11;
const KICK_1400MS_RT: f32 = 0.70;
const KIT_600MS_RT: f32 = 0.30;

const EXPECTED_KICK_FINE: f32 = 0.50;
const EXPECTED_SNARE_MODEL: f32 = 1.0;
const EXPECTED_HAT_SLICE_START: f32 = 0.10;
const EXPECTED_HAT_SLICE_LEN: f32 = 0.80;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} [{}]: {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .or_else(|| {
            rt.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
                .map(|(_, &nid)| nid)
        })
        .unwrap_or_else(|| panic!("Missing node id for `{node_name}`"));
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("Missing dense slot for `{node_name}`"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("Missing live node for `{node_name}`"));
    node.get_parameter(param)
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
}

#[test]
fn r22_f01_tona_fmt_orders_inline_module_definitions_before_local_use_and_song() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module groove_pack {\n\
            arp_lead = Saw()\n\
            arp_lead > out\n\
            #hook 1bar {\n\
                arp_lead [C4 E4 G4 B4]\n\
            }\n\
        }\n\
        use { hook, arp_lead } from groove_pack\n\
        song {\n\
            #hook\n\
            arp_lead 2 #hook\n\
        }\n";
    let _unformatted_graph = compile_clean_graph(src);

    let fmt1 = format_script(src);
    let fmt2 = format_script(&fmt1);
    assert_eq!(fmt1, fmt2, "Expected idempotent format_script output");

    let mod_pos = fmt1
        .find("module groove_pack")
        .unwrap_or_else(|| panic!("Missing `module groove_pack` in formatted output:\n{fmt1}"));
    let use_pos = fmt1
        .find("use { hook, arp_lead } from groove_pack")
        .unwrap_or_else(|| panic!("Missing `use` import in formatted output:\n{fmt1}"));
    let song_pos = fmt1
        .find("song {")
        .unwrap_or_else(|| panic!("Missing `song` block in formatted output:\n{fmt1}"));
    assert!(
        mod_pos < use_pos && use_pos < song_pos,
        "Expected inline `module` before local `use` and `song`, got positions mod={mod_pos}, use={use_pos}, song={song_pos}:\n{fmt1}"
    );

    let fmt_graph = compile_clean_graph(&fmt1);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(fmt_graph, false);
    rt.play();
    let (left, right) = rt.process_block(FRAMES_TWO_SEC * TWO_BARS_MULTIPLIER);
    assert!(
        left.iter().chain(right.iter()).all(|s| s.is_finite()),
        "Expected finite stereo samples from formatted module composition"
    );
    let rms = rms_slice(&left).max(rms_slice(&right));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible output from formatted module composition, got peak-channel rms={rms}"
    );
}

#[test]
fn r22_f02_user_preset_calls_reject_non_drum_dotted_and_invalid_drum_voice_args() {
    let invalid_cases = [
        (
            "preset_non_drum_dotted",
            "preset p = Saw(cutoff: 1khz)\ns = p(kick.decay: 300ms)\n#s1 1bar {\n    s [C3]\n}\nsong {\n    #s1\n}\n",
        ),
        (
            "preset_drum_bogus_voice",
            "preset d = Drum(decay: 500ms)\nx = d(bogus_voice.decay: 300ms)\n#s1 1bar {\n    x [x]\n}\nsong {\n    #s1\n}\n",
        ),
        (
            "preset_unknown_named_arg",
            "preset p = Saw(cutoff: 1khz)\ns = p(nonexistent_arg: 1.0)\n#s1 1bar {\n    s [C3]\n}\nsong {\n    #s1\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_saw_preset = "bpm: 120\nmastering: #raw\nautomix: off\n\
        preset p(custom_cut: 1200hz) = Saw(cutoff: custom_cut)\n\
        s = p(custom_cut: 800hz, res: 0.4)\n\
        #s1 1bar {\n    s [C3 E3 G3 C4]\n}\n\
        song {\n    #s1\n}\n";
    let _g_saw = compile_clean_graph(valid_saw_preset);

    let valid_drum_preset = "bpm: 120\nmastering: #raw\nautomix: off\n\
        preset d = Drum(decay: 500ms)\n\
        x = d(snare.decay: 900ms)\n\
        #s1 1bar {\n    x [kick snare kick snare]\n}\n\
        song {\n    #s1\n}\n";
    let g_drum = compile_clean_graph(valid_drum_preset);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_drum, false);
    let kick_dec = read_runtime_node_param(&rt, "x", "pad0_decay");
    let snare_dec = read_runtime_node_param(&rt, "x", "pad1_decay");
    assert!(
        (kick_dec - PRESET_KIT_DECAY_RT).abs() < PARAM_TOL
            && (snare_dec - PRESET_SNARE_DECAY_RT).abs() < PARAM_TOL,
        "Expected preset Drum override pad0_decay=0.25 and pad1_decay=0.45, got ({kick_dec}, {snare_dec})"
    );
}

#[test]
fn r22_f03_drum_decay_rejects_wrong_units_and_validates_si_range() {
    let invalid_cases = [
        (
            "dotted_decay_hz",
            "drums = Drum(kick.decay: 440hz)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "kit_decay_hz",
            "drums = Drum(decay: 440hz)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_decay_db",
            "drums = Drum(kick.decay: -6db)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_decay_out_of_range_99s",
            "drums = Drum(kick.decay: 99s)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_cases = [
        ("220ms", "kick.decay: 220ms", KICK_220MS_RT),
        ("1.4s", "kick.decay: 1.4s", KICK_1400MS_RT),
        ("600ms_kit", "decay: 600ms", KIT_600MS_RT),
    ];
    for (label, arg, expected_rt) in valid_cases {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             drums = Drum({arg})\n\
             #s 1bar {{\n    drums [x]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let graph = compile_clean_graph(&src);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(graph, false);
        let got_rt = read_runtime_node_param(&rt, "drums", "pad0_decay");
        assert!(
            (got_rt - expected_rt).abs() < PARAM_TOL,
            "Case `{label}`: expected pad0_decay={expected_rt}, got {got_rt}"
        );
    }
}

#[test]
fn r22_f04_numeric_named_params_reject_symbol_tags_and_drum_subpads_reject_kit_only_keys() {
    let invalid_cases = [
        (
            "bogus_tag_dotted_drum_decay",
            "drums = Drum(kick.decay: #bogus_tag)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "bogus_tag_saw_cutoff",
            "s = Saw(cutoff: #bogus_tag)\n#s 1bar {\n    s [C3]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_drum_kit_only_voices",
            "drums = Drum(kick.voices: 4)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_drum_kit_only_spread",
            "drums = Drum(snare.spread: 0.5)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_drum_kit_only_master_tune",
            "drums = Drum(kick.master_tune: 0.5)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_enum_tags = r#"bpm: 120
mastering: #raw
automix: off
saw_trk = Saw(filter_type: #ladder24).lpf(1.2khz, type: #ladder24)
fm_trk = Fm(algo: #dual_pair)
nse_trk = Noise(color: #pink)
vox = Voice(voice: #soprano, model: #formant)
#s 1bar {
    saw_trk [C3]
    fm_trk [E3]
    nse_trk [C3]
    vox [G4]
        """
        la
        """
}
song {
    #s
}
"#;
    let _g = compile_clean_graph(valid_enum_tags);
}

#[test]
fn r22_f05_dotted_drum_removed_spellings_and_per_pad_fine_model_slice_allowlist() {
    let removed_cases: &[(&str, &str, &[&str])] = &[
        (
            "kick.resonance",
            "drums = Drum(kick.resonance: 0.5)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
            &["res", "kick.res"],
        ),
        (
            "kick.vol",
            "drums = Drum(kick.vol: 0.5)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
            &["kick.gain"],
        ),
        (
            "kick.dec",
            "drums = Drum(kick.dec: 300ms)\n#s 1bar {\n    drums [x]\n}\nsong {\n    #s\n}\n",
            &["kick.decay"],
        ),
    ];
    for &(label, script, allowed_suggestions) in removed_cases {
        let res = compile(script);
        let matching = res.diagnostics.iter().find(|d| {
            d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling)
        });
        let diag = matching.unwrap_or_else(|| {
            panic!(
                "Expected DiagnosticCode::RemovedSpelling for `{label}`, got: {:?}",
                res.diagnostics
            )
        });
        let sug = diag.suggestion.as_deref().unwrap_or("");
        assert!(
            allowed_suggestions.contains(&sug),
            "Expected suggestion in {allowed_suggestions:?} for `{label}`, got `{sug}` (msg: `{}`)",
            diag.message
        );
    }

    let valid_per_pad = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(kick.fine: 0.5, snare.model: 1, hat.slice_start: 0.1, hat.slice_len: 0.8)\n\
        #s 1bar {\n    drums [kick snare hat_c snare]\n}\n\
        song {\n    #s\n}\n";
    let graph = compile_clean_graph(valid_per_pad);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    let got_fine = read_runtime_node_param(&rt, "drums", "pad0_fine");
    let got_model = read_runtime_node_param(&rt, "drums", "pad1_model");
    let got_slice_start = read_runtime_node_param(&rt, "drums", "pad2_slice_start");
    let got_slice_len = read_runtime_node_param(&rt, "drums", "pad2_slice_len");
    assert!(
        (got_fine - EXPECTED_KICK_FINE).abs() < PARAM_TOL
            && (got_model - EXPECTED_SNARE_MODEL).abs() < PARAM_TOL
            && (got_slice_start - EXPECTED_HAT_SLICE_START).abs() < PARAM_TOL
            && (got_slice_len - EXPECTED_HAT_SLICE_LEN).abs() < PARAM_TOL,
        "Expected (fine=0.5, model=1.0, slice_start=0.1, slice_len=0.8), got ({got_fine}, {got_model}, {got_slice_start}, {got_slice_len})"
    );
}
