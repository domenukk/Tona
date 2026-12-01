//! `ML.69b` Gate R integration tests covering strict single-dialect diagnostics closure:
//! - `F-01`: Appendix B removed spellings rejected with `DiagnosticCode::RemovedSpelling` (`SEVERITY_ERROR`)
//!   naming the canonical replacement, while preserving `->`/`>` named-node/sidechain/external-sink
//!   routing and WGSL `let` bindings inside `fn` shader bodies.
//! - `F-03`: Zero silent unknown `#tags` across all 18 enum domains, unknown `Voice`/`Audio`/`Sample`
//!   constructor args, unknown `song`/`live` `#section` references, unknown `mix` channel strips,
//!   and unknown `(param: v)` step-lock keys.
//! - `F-04`: Per-generator parameter validation rejecting phantom/cross-module parameters (`warmth`,
//!   `sub_octave`, `pwm_rate`, `pwm_depth`, `filter_slope`, `sub_level` on `PolySynth`, and
//!   `sub_octave`/`pwm_rate`/`pwm_depth` on `Synth`, `fm_depth` on `Noise`).

use tonalang::{
    compile,
    types::{
        DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

fn assert_removed_spelling_error(case_name: &str, script: &str, expected_hint_substr: &str) {
    let res = compile(script);
    let removed_errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert!(
        !removed_errors.is_empty(),
        "[{case_name}] Expected SEVERITY_ERROR with DiagnosticCode::RemovedSpelling, got diagnostics: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    let combined = removed_errors
        .iter()
        .map(|d| {
            format!(
                "{} {} {}",
                d.message,
                d.suggestion.as_deref().unwrap_or(""),
                d.help.as_deref().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
        .to_ascii_lowercase();
    let needle = expected_hint_substr.to_ascii_lowercase();
    assert!(
        combined.contains(&needle),
        "[{case_name}] Expected RemovedSpelling diagnostic to mention replacement '{expected_hint_substr}', got: {combined}"
    );
}

fn assert_strict_error(case_name: &str, script: &str) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
        "[{case_name}] Expected SEVERITY_ERROR diagnostic, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
}

fn assert_compiles_zero_diags(case_name: &str, script: &str) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "[{case_name}] Expected 0 errors and 0 warnings, got: {bad:?}\nScript:\n{script}"
    );
}

#[test]
fn f01_appendix_b_removed_spellings_rejected_with_severity_error_and_replacement() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "curve_kw_arg",
            "bpm: 120\nlead = Saw()\n#s 4bars {\n    lead [C3 _ _ _]\n    lead.cutoff 200hz -> 2khz over 4bars curve: #exp\n}\n",
            "#exp",
        ),
        (
            "dot_rest_in_pattern",
            "bpm: 120\nlead = Saw()\nlead [C3 . E3 .]\n",
            "_",
        ),
        (
            "percent_step_velocity",
            "bpm: 120\nlead = Saw()\nlead [C3@80% _ _ _]\n",
            "0.8",
        ),
        (
            "percent_number_literal",
            "bpm: 120\nlead = Saw().reverb(mix: 75%)\nlead [C3 _ _ _]\n",
            "0.75",
        ),
        (
            "tilde_arrow_cable",
            "bpm: 120\nlead = Saw(cutoff: 800hz)\nwob = Lfo(2hz)\nwob * 200hz ~> lead.cutoff\nlead [C3 _ _ _]\n",
            "->",
        ),
        (
            "pipe_forward_operator",
            "bpm: 120\nlead = Saw() |> Reverb(0.3)\nlead [C3 _ _ _]\n",
            ".reverb",
        ),
        (
            "gt_inline_device_pipe",
            "bpm: 120\nlead = Saw() > Reverb(0.3)\nlead [C3 _ _ _]\n",
            "method",
        ),
        (
            "array_gt_bus_pipe",
            "bpm: 120\nk = Drum(#kick)\ns = Drum(#snare)\ndrums = [k s] > Bus()\nk [x _ _ _]\ns [_ x _ x]\n",
            "Bus(",
        ),
        (
            "dot_play_method",
            "bpm: 120\nlead = Saw()\nlead.play([C3 E3 G3 C4])\n",
            "lead [",
        ),
        (
            "dot_degrees_method",
            "bpm: 120\nroot: #c\nscale: #minor\nlead = Saw()\nlead.degrees([1 3 5 8])\n",
            "lead [",
        ),
        (
            "velocity_tuple_step",
            "bpm: 120\nlead = Saw()\nlead [[C3, 0.8] _ _ _]\n",
            "@",
        ),
        (
            "hold_kw_in_tuple",
            "bpm: 120\nlead = Saw()\np = [[C3, hold: 2]]\nlead p\n",
            ":",
        ),
        (
            "arrange_array_stmt",
            "bpm: 120\nlead = Saw()\n#v 4bars {\n    lead [C3 _ _ _]\n}\narrange [#v]\n",
            "song",
        ),
        (
            "arrangement_block_stmt",
            "bpm: 120\nlead = Saw()\n#v 4bars {\n    lead [C3 _ _ _]\n}\narrangement {\n    #v\n}\n",
            "song",
        ),
        (
            "perform_block_stmt",
            "bpm: 120\nlead = Saw()\n#v 4bars {\n    lead [C3 _ _ _]\n}\nperform {\n    loop #v\n}\n",
            "live",
        ),
        (
            "let_decl_prefix",
            "bpm: 120\nlet lead = Saw()\nlead [C3 _ _ _]\n",
            "lead =",
        ),
        (
            "synth_decl_prefix",
            "bpm: 120\nsynth lead = Saw()\nlead [C3 _ _ _]\n",
            "lead =",
        ),
        (
            "tempo_header",
            "tempo: 120\nlead = Saw()\nlead [C3 _ _ _]\n",
            "bpm:",
        ),
        (
            "key_header",
            "bpm: 120\nkey: #c_minor\nlead = Saw()\nlead [C3 _ _ _]\n",
            "root:",
        ),
        (
            "param_cut",
            "bpm: 120\nlead = Saw(cut: 800hz)\nlead [C3 _ _ _]\n",
            "cutoff",
        ),
        (
            "param_resonance",
            "bpm: 120\nlead = Saw(resonance: 0.4)\nlead [C3 _ _ _]\n",
            "res",
        ),
        (
            "param_vol",
            "bpm: 120\nlead = Saw(vol: 0.5)\nlead [C3 _ _ _]\n",
            "gain",
        ),
        (
            "param_volume",
            "bpm: 120\nlead = Saw(volume: 0.5)\nlead [C3 _ _ _]\n",
            "gain",
        ),
        (
            "param_duration",
            "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\", duration: 2bars)\ns [C3 _ _ _]\n",
            "dur",
        ),
        (
            "param_length",
            "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\", length: 2bars)\ns [C3 _ _ _]\n",
            "dur",
        ),
        (
            "param_len",
            "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\", len: 2bars)\ns [C3 _ _ _]\n",
            "dur",
        ),
        (
            "dot_unit_hz",
            "bpm: 120\nlead = Saw(cutoff: 400.hz)\nlead [C3 _ _ _]\n",
            "hz",
        ),
        (
            "dot_unit_ms",
            "bpm: 120\nlead = Saw(attack: 25.ms)\nlead [C3 _ _ _]\n",
            "ms",
        ),
        (
            "dot_unit_db",
            "bpm: 120\nlead = Saw().gain(-3.db)\nlead [C3 _ _ _]\n",
            "db",
        ),
        (
            "dot_ladder_method",
            "bpm: 120\nlead = Saw().ladder(cutoff: 900hz, res: 0.4)\nlead [C3 _ _ _]\n",
            ".lpf",
        ),
        (
            "dot_zdf_method",
            "bpm: 120\nlead = Saw().zdf(cutoff: 900hz)\nlead [C3 _ _ _]\n",
            ".lpf",
        ),
        (
            "dot_svf_method",
            "bpm: 120\nlead = Saw().svf(cutoff: 900hz)\nlead [C3 _ _ _]\n",
            ".lpf",
        ),
        (
            "dot_chop_method",
            "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\").chop(8)\ns [0 1 2 3]\n",
            ".slice",
        ),
        (
            "dot_send_method",
            "bpm: 120\nverb = Bus().reverb(0.8)\nlead = Saw().send(verb, -6db)\nlead [C3 _ _ _]\n",
            "mix",
        ),
        (
            "dot_pan_method",
            "bpm: 120\nlead = Saw().pan(-0.3)\nlead [C3 _ _ _]\n",
            "mix",
        ),
        (
            "dot_set_method",
            "bpm: 120\nlead = Saw()\nlead.set(cutoff: 1khz)\nlead [C3 _ _ _]\n",
            "declaration",
        ),
        (
            "dot_clone_method",
            "bpm: 120\na = Saw()\nb = a.clone()\na [C3 _ _ _]\nb [E3 _ _ _]\n",
            "preset",
        ),
        (
            "dot_seq_method",
            "bpm: 120\nlead = Saw()\nlead.cutoff.seq([400hz 800hz])\nlead [C3 _ _ _]\n",
            "lead.cutoff [",
        ),
        (
            "ctor_plugin",
            "bpm: 120\np = Plugin(\"synth.vst3\")\np [C3 _ _ _]\n",
            "Vst3",
        ),
        ("ctor_mic", "bpm: 120\n_m = Mic()\n", "Audio"),
        ("ctor_audio_in", "bpm: 120\n_m = AudioIn()\n", "Audio"),
        (
            "ctor_oscillator",
            "bpm: 120\no = Oscillator(#saw)\no [C3 _ _ _]\n",
            "Osc",
        ),
        (
            "ctor_cv_gate",
            "bpm: 120\n_c = CvGate(channel: 1)\n",
            "CvOut",
        ),
        (
            "ctor_drum_machine",
            "bpm: 120\nd = DrumMachine(#kick)\nd [x _ _ _]\n",
            "Drum",
        ),
        (
            "ctor_pitch_lock",
            "bpm: 120\n_p = PitchLock(#scale)\n",
            ".pitch_lock",
        ),
        (
            "voice_positional_string",
            "bpm: 120\nvox = Voice(\"hello world\")\nvox [C4 _ _ _]\n",
            "lyric",
        ),
        (
            "tts_call",
            "bpm: 120\nvox = tts(\"hello world\")\nvox [C4 _ _ _]\n",
            "Voice(",
        ),
        (
            "dot_text_assign",
            "bpm: 120\nvox = Voice(model: #formant)\nvox.text = \"hello\"\nvox [C4 _ _ _]\n",
            "lyric",
        ),
        (
            "wgsl_stem1_feature",
            "bpm: 120\nk = Drum(#kick)\nk [x _ _ _]\nfn ring(p, t) {\n    let e = stem1.env\n    vec3(e, e, e)\n}\n_viz = VideoOut(shader: ring)\n",
            "kick.env",
        ),
    ];

    for &(name, src, hint) in cases {
        assert_removed_spelling_error(name, src, hint);
    }
}

#[test]
fn round2_all_58_remaining_appendix_b_constructs_rejected_with_removed_spelling() {
    let cases: &[(&str, &str, &str)] = &[
        // Row 1 (SPEC.md:1126)
        (
            "r01_at_8_tenths",
            "bpm: 120\nx = Saw()\nx [C3@8 _ _ _]\n",
            "@0.8",
        ),
        (
            "r01_bang_accent",
            "bpm: 120\nx = Saw()\nx [!C3 _ _ _]\n",
            "@1",
        ),
        (
            "r01_tilde_ghost",
            "bpm: 120\nx = Saw()\nx [~C3 _ _ _]\n",
            "@0.35",
        ),
        (
            "r01_prefix_q_note",
            "bpm: 120\nx = Saw()\nx [?Eb3 _ _ _]\n",
            "eb3?",
        ),
        // Row 2 (SPEC.md:1127)
        (
            "r02_macro_arrow_block",
            "bpm: 120\nx = Saw()\nmacro m = 0.5 -> {\n    x.cutoff: 200hz..2khz\n}\nx [C3 _ _ _]\n",
            "macro",
        ),
        // Row 3 (SPEC.md:1128)
        (
            "r03_bare_param_juxtaposition",
            "bpm: 120\nx = Saw()\n#s 4bars {\n    x [C3 _ _ _]\n    x.cutoff 4khz\n}\n",
            "->",
        ),
        (
            "r03_bpm_mul_2",
            "bpm: 120\nx = Saw()\n#s 4bars {\n    bpm *2\n    x [C3 _ _ _]\n}\n",
            "bpm = bpm * 2",
        ),
        (
            "r03_bpm_assign_mul_2",
            "bpm: 120\nx = Saw()\n#s 4bars {\n    bpm =*2\n    x [C3 _ _ _]\n}\n",
            "bpm = bpm * 2",
        ),
        // Row 4 (SPEC.md:1129)
        (
            "r04_step_kw_arg",
            "bpm: 120\nx = Saw()\nx [C3 E3], step: 1/8\n",
            "/8",
        ),
        (
            "r04_dur_kw_arg_seq",
            "bpm: 120\nx = Saw()\nx [C3 E3], dur: 2bars\n",
            ":dur",
        ),
        (
            "r04_repeat_kw_arg",
            "bpm: 120\nx = Saw()\nx [C3 E3], repeat: 2\n",
            "*",
        ),
        (
            "r04_vels_kw_arg",
            "bpm: 120\nx = Saw()\nx [C3 E3], vels: [0.8 0.5]\n",
            ".vel",
        ),
        (
            "r04_gate_kw_arg",
            "bpm: 120\nx = Saw()\nx [C3 E3], gate: 0.5\n",
            ".gate",
        ),
        // Row 6 (SPEC.md:1131)
        (
            "r06_colon_3t",
            "bpm: 120\nx = Saw()\nx [C3:3t E3:3t G3:3t _]\n",
            "/8t",
        ),
        (
            "r06_polymeter_pct",
            "bpm: 120\nk = Drum(#kick)\nk [X _ x]%3\n",
            ":length",
        ),
        (
            "r06_euclid_fn",
            "bpm: 120\nk = Drum(#kick)\nk euclid(3, 8)\n",
            "x(",
        ),
        (
            "r06_pat_slice_2arg",
            "bpm: 120\nx = Saw()\np = [C3 D3 E3 F3].slice(0, 2)\nx p\n",
            "..",
        ),
        (
            "r06_pat_take",
            "bpm: 120\nx = Saw()\np = [C3 D3 E3 F3].take(2)\nx p\n",
            "..",
        ),
        (
            "r06_pat_drop",
            "bpm: 120\nx = Saw()\np = [C3 D3 E3 F3].drop(2)\nx p\n",
            "..",
        ),
        (
            "r06_colon_1st",
            "bpm: 120\nk = Drum(#kick)\nk [x:1st _ _ _]\n",
            "?1st",
        ),
        (
            "r06_colon_fill",
            "bpm: 120\nk = Drum(#kick)\nk [x:fill _ _ _]\n",
            "?fill",
        ),
        // Row 7 (SPEC.md:1132)
        (
            "r07_gates_kw",
            "bpm: 120\nx = Saw()\nx [C3 E3 G3 C4], gates: [0.2 0.8]\n",
            ".gate",
        ),
        (
            "r07_cutoffs_kw_arg",
            "bpm: 120\nx = Saw()\nx [C3 E3], cutoffs: [400hz 1200hz]\n",
            ".cutoff [",
        ),
        (
            "r07_dot_crescendo",
            "bpm: 120\nx = Saw()\nx [C3 E3 G3 C4].crescendo()\n",
            ".vel",
        ),
        (
            "r07_dot_decrescendo",
            "bpm: 120\nx = Saw()\nx [C3 E3 G3 C4].decrescendo()\n",
            ".vel",
        ),
        (
            "r07_vel_plus",
            "bpm: 120\nx = Saw()\nx [C3 E3 G3 C4].vel(+0.1)\n",
            ".vel",
        ),
        // Row 8 (SPEC.md:1133)
        (
            "r08_section_kw_tag",
            "bpm: 120\nx = Saw()\nsection #verse(4bars) {\n    x [C3 _ _ _]\n}\n",
            "#verse",
        ),
        (
            "r08_sec_kw_tag",
            "bpm: 120\nx = Saw()\nsec #verse(4bars) {\n    x [C3 _ _ _]\n}\n",
            "#verse",
        ),
        (
            "r08_paren_dur_tag",
            "bpm: 120\nx = Saw()\n#verse(4bars) {\n    x [C3 _ _ _]\n}\n",
            "#verse 4bars",
        ),
        (
            "r08_section_string_name",
            "bpm: 120\nx = Saw()\nsection \"verse\" (4bars) {\n    x [C3 _ _ _]\n}\n",
            "#",
        ),
        (
            "r08_section_call_string",
            "bpm: 120\nx = Saw()\nsection(\"verse\", bars: 4) {\n    x [C3 _ _ _]\n}\n",
            "#",
        ),
        (
            "r08_pickup_block",
            "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    pickup(1bar) {\n        x [G3 _ _ _]\n    }\n}\n",
            "last",
        ),
        // Row 9 (SPEC.md:1134)
        (
            "r09_transition_stmt",
            "bpm: 120\nx = Saw()\n#v 4bars {\n    transition(#riser)\n    x [C3 _ _ _]\n}\n",
            "transition:",
        ),
        (
            "r09_cue_stmt",
            "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n}\ncue #v\n",
            "live",
        ),
        // Row 10 (SPEC.md:1135)
        (
            "r10_kit_stmt",
            "bpm: 120\nkit #punchy_dance\nkick [x _ _ _]\n",
            "kit:",
        ),
        (
            "r10_drumkit_call",
            "bpm: 120\ndrumkit(#punchy_dance)\nkick [x _ _ _]\n",
            "kit:",
        ),
        // Row 12 (SPEC.md:1137)
        (
            "r12_unit_2sec",
            "bpm: 120\nx = Saw(release: 2sec)\nx [C3 _ _ _]\n",
            "2s",
        ),
        (
            "r12_unit_secs",
            "bpm: 120\nx = Saw(release: 2secs)\nx [C3 _ _ _]\n",
            "2s",
        ),
        (
            "r12_unit_2bt",
            "bpm: 120\nx = Saw().delay(time: 2bt)\nx [C3 _ _ _]\n",
            "beats",
        ),
        (
            "r12_unit_dotted",
            "bpm: 120\nx = Saw().delay(time: 1dotted)\nx [C3 _ _ _]\n",
            "3/8",
        ),
        (
            "r12_unit_triplet",
            "bpm: 120\nx = Saw().delay(time: 1triplet)\nx [C3 _ _ _]\n",
            "/8t",
        ),
        (
            "r12_unit_120bpm",
            "bpm: 120bpm\nx = Saw()\nx [C3 _ _ _]\n",
            "120",
        ),
        // Row 13 (SPEC.md:1138)
        (
            "r13_dot_filter_mode",
            "bpm: 120\nx = Saw().filter(cutoff: 800hz, mode: #lp)\nx [C3 _ _ _]\n",
            ".lpf",
        ),
        // Row 15 (SPEC.md:1140)
        (
            "r15_clip_fade",
            "bpm: 120\nx = Audio(\"vocal_chop_1.wav\")\nx.clip_fade(1bar)\n",
            "song",
        ),
        (
            "r15_clip_gain",
            "bpm: 120\nx = Audio(\"vocal_chop_1.wav\")\nx.clip_gain(-3db)\n",
            "song",
        ),
        (
            "r15_clip_mute",
            "bpm: 120\nx = Audio(\"vocal_chop_1.wav\")\nx.clip_mute()\n",
            "song",
        ),
        (
            "r15_clip_slip",
            "bpm: 120\nx = Audio(\"vocal_chop_1.wav\")\nx.clip_slip(1beat)\n",
            "song",
        ),
        (
            "r15_automate_clip",
            "bpm: 120\nx = Saw()\nautomate(x.cutoff, 200hz, 2khz)\nx [C3 _ _ _]\n",
            "song",
        ),
        (
            "r15_master_tempo_ramp",
            "bpm: 120\nx = Saw()\nmaster.tempo_ramp(120, 140, 4bars)\nx [C3 _ _ _]\n",
            "song",
        ),
        (
            "r15_gain_db_fn",
            "bpm: 120\nx = Saw()\nx.gain_db(-3)\nx [C3 _ _ _]\n",
            ".gain",
        ),
        // Row 16 (SPEC.md:1141)
        (
            "r16_toplevel_param_assign",
            "bpm: 120\nx = Saw()\nx.cutoff = 1khz\nx [C3 _ _ _]\n",
            "declaration",
        ),
        // Row 17 (SPEC.md:1142)
        (
            "r17_preset_gt_pipe",
            "bpm: 120\npreset ch = > Chorus(0.3) > Reverb(0.3)\nx = Saw()\nx [C3 _ _ _]\n",
            ".chorus",
        ),
        (
            "r17_duck_bracket",
            "bpm: 120\nk = Drum(#kick)\nb = Saw()\nk.duck [b]\nk [x _ _ _]\nb [C2 _ _ _]\n",
            ".duck(",
        ),
        // Row 22 (SPEC.md:1147)
        (
            "r22_pl_key_arg",
            "bpm: 120\nx = Saw().pitch_lock(#scale, key: #c)\nx [C3 _ _ _]\n",
            "root",
        ),
        (
            "r22_pl_formant_shift_arg",
            "bpm: 120\nx = Saw().pitch_lock(#scale, formant_shift: 2)\nx [C3 _ _ _]\n",
            "formant",
        ),
        (
            "r22_pl_pitch_shift_arg",
            "bpm: 120\nx = Saw().pitch_lock(#scale, pitch_shift: 2)\nx [C3 _ _ _]\n",
            "transpose",
        ),
        (
            "r22_chord_colon_step",
            "bpm: 120\nx = Saw()\nx [chord:Cm9]\n",
            "harmony",
        ),
        // Row 25 (SPEC.md:1150)
        (
            "r25_macro_pattern",
            "bpm: 120\nk = Drum(#kick)\nmacro p = [X _ _ _]\nk p\n",
            "p =",
        ),
    ];

    assert_eq!(cases.len(), 58, "Expected all 58 Round-2 Appendix B probes");
    for &(name, src, hint) in cases {
        assert_removed_spelling_error(name, src, hint);
    }
}

#[test]
fn round2_canonical_counterparts_compile_with_zero_diagnostics() {
    let src = r#"
bpm: 120
root: C3
scale: #minor
kit: #punchy_dance

preset ch = .chorus(0.3).reverb(0.3)
lead = Saw(cutoff: 800hz, release: 2s).pitch_lock(#scale, root: #c, formant: 2, transpose: 2)
chop = Sample("vocal_chop_1.wav", dur: 2bars).slice(8)
bass = Saw(cutoff: 300hz)
kick.duck(bass)

macro brightness = 0.5 {
    lead.cutoff: 300hz..2.4khz
}

notes = [1, 2, 3, 4].filter(n => n > 2)

#verse 4bars transition: #riser {
    harmony [Cm9:2bars Fm9:2bars]
    kick [X _ x?0.5 _  x?1st _ x?fill _]
    lead [C3@0 C3@0.8 C3@1 ~  Eb3? C3~ G3 _]/8t
    lead.cutoff [400hz 800hz 1.2khz 600hz]
    lead.cutoff = 900hz
    bass [C2 E2 G2 C3].vel(0.4 -> 1.0)
    chop [0 1 2 3].vel([0.8 0.5 0.9 0.6]).gate(0.75)
    bpm = bpm * 1
    last(1bar) {
        snare [x x x X]
    }
}

#chorus < #verse {
    lead [G3 C4 Eb4 G4].vel(0.85)
}

song {
    #verse
    #chorus
}
"#;
    assert_compiles_zero_diags("round2_canonical_counterparts", src);
}

#[test]
fn f01_preserved_canonical_routing_and_wgsl_let_bindings_compile_cleanly() {
    let canonical_src = r#"
bpm: 120
kick = Drum(#kick)
bass = Saw(cutoff: 220hz).compress(ratio: 4, thresh: -18db)
amp_bus = Amplifier(gain: 0.9)
osc_sink = OscOut(target: "127.0.0.1:9000", address: "/kick")

kick -> bass.compress.sidechain
kick > amp_bus
kick -> osc_sink

fn pulse_shader(p, t) {
    let r = length(p)
    let glow_amt = kick.env * 0.5 + r * 0.2
    vec3(glow_amt, glow_amt * 0.5, r)
}

_viz = VideoOut(shader: pulse_shader)

kick [x _ x _]
bass [C2 _ G1 _]
"#;
    assert_compiles_zero_diags("canonical_routing_and_wgsl_let", canonical_src);
}

#[test]
fn f03_unknown_voice_sample_audio_looper_args_rejected_with_error() {
    assert_strict_error(
        "unknown_voice_arg_bare",
        "bpm: 120\n_v = Voice(totally_unknown_param: 0.5)\n",
    );
    assert_strict_error(
        "unknown_voice_arg",
        "bpm: 120\nv = Voice(model: #formant, totally_unknown_param: 0.5)\nv [C4 _ _ _]\n\"la\"\n",
    );
    assert_strict_error(
        "unknown_sample_arg",
        "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\", totally_unknown_param: 0.5)\ns [C3 _ _ _]\n",
    );
    assert_strict_error(
        "unknown_audio_arg",
        "bpm: 120\n_a = Audio(in: 1, totally_unknown_param: 0.5)\n",
    );
    assert_strict_error(
        "unknown_looper_arg",
        "bpm: 120\n_l = Looper(dur: 4bars, totally_unknown_param: 0.5)\n",
    );
}

#[test]
fn f03_all_18_tag_enum_domains_reject_unknown_tags_and_accept_canonical_tags() {
    let invalid_tag_cases: &[(&str, &str)] = &[
        (
            "1_saw_waveform",
            "bpm: 120\nx = Saw(waveform: #fake_wave)\nx [C3 _ _ _]\n",
        ),
        (
            "2_polysynth_waveform",
            "bpm: 120\nx = PolySynth(waveform: #fake_wave)\nx [C3 _ _ _]\n",
        ),
        (
            "3_polysynth_filter_type",
            "bpm: 120\nx = PolySynth(filter_type: #fake_filter)\nx [C3 _ _ _]\n",
        ),
        (
            "4_drum_voice",
            "bpm: 120\nd = Drum(#fake_drum_voice)\nd [x _ _ _]\n",
        ),
        (
            "5_noise_color",
            "bpm: 120\nn = Noise(#fake_color)\nn [x _ _ _]\n",
        ),
        (
            "6_distortion_mode",
            "bpm: 120\nx = Saw().distortion(#fake_dist_mode)\nx [C3 _ _ _]\n",
        ),
        (
            "7_lfo_shape",
            "bpm: 120\nw = Lfo(rate: 2hz, shape: #fake_shape)\nx = Saw(cutoff: 800hz)\nw * 100hz -> x.cutoff\nx [C3 _ _ _]\n",
        ),
        (
            "8_voice_preset",
            "bpm: 120\nv = Voice(voice: #fake_singer, model: #formant)\nv [C4 _ _ _]\n\"la\"\n",
        ),
        (
            "9_voice_model",
            "bpm: 120\nv = Voice(model: #fake_engine)\nv [C4 _ _ _]\n\"la\"\n",
        ),
        (
            "10_voice_vowel",
            "bpm: 120\nv = Voice(model: #formant, vowel: #fake_vowel)\nv [C4 _ _ _]\n\"la\"\n",
        ),
        (
            "11_pitch_lock_mode",
            "bpm: 120\nx = Saw().pitch_lock(#fake_pl_mode)\nx [C3 _ _ _]\n",
        ),
        (
            "12_audio_warp",
            "bpm: 120\n_a = Audio(\"assets/samples/vocal_chop_1.wav\", warp: #fake_warp)\n",
        ),
        (
            "13_sample_rr_mode",
            "bpm: 120\ns = Sample(\"assets/samples/vocal_chop_1.wav\", rr_mode: #fake_rr)\ns [C3 _ _ _]\n",
        ),
        (
            "14_video_out_theme",
            "bpm: 120\n_v = VideoOut(theme: #fake_theme)\n",
        ),
        (
            "15_video_out_scene",
            "bpm: 120\nv = VideoOut()\n#intro 4bars {\n    v #fake_scene\n}\n",
        ),
        (
            "16_arp_mode",
            "bpm: 120\nx = Saw()\nx [C3 E3 G3].arp(#fake_arp_mode)\n",
        ),
        (
            "17_groove_header",
            "bpm: 120\ngroove: #fake_groove\nx = Saw()\nx [C3 _ _ _]\n",
        ),
        (
            "18_kit_header",
            "bpm: 120\nkit: #fake_kit_9999\nkick [x _ _ _]\n",
        ),
        (
            "19_section_transition",
            "bpm: 120\nx = Saw()\n#intro 4bars transition: #fake_transition {\n    x [C3 _ _ _]\n}\n",
        ),
        (
            "20_mastering_header",
            "bpm: 120\nmastering: #fake_mastering\nx = Saw()\nx [C3 _ _ _]\n",
        ),
    ];

    for &(name, src) in invalid_tag_cases {
        assert_strict_error(name, src);
    }

    for filter_tag in [
        "#svf",
        "#ladder",
        "#ladder12",
        "#ladder18",
        "#ladder24",
        "#diode",
        "#sallen_key",
        "#sallen_key_hp",
        "#morph",
    ] {
        let src = format!(
            "bpm: 120\nx = Saw(filter_type: {filter_tag}).lpf(1.2khz, type: {filter_tag})\nx [C3 _ _ _]\n"
        );
        assert_compiles_zero_diags(&format!("valid_filter_{filter_tag}"), &src);
    }

    for mastering_tag in [
        "#auto",
        "#raw",
        "#club",
        "#deep_house",
        "#dub_techno",
        "#lofi",
        "#boom_bap",
        "#ambient",
        "#mobile",
    ] {
        let src = format!("bpm: 120\nmastering: {mastering_tag}\nx = Saw()\nx [C3 _ _ _]\n");
        assert_compiles_zero_diags(&format!("valid_mastering_{mastering_tag}"), &src);
    }
}

#[test]
fn f03_unknown_song_live_sections_mix_channels_and_step_locks_rejected() {
    assert_strict_error(
        "unknown_section_in_song",
        "bpm: 120\nx = Saw()\n#intro 4bars {\n    x [C3 _ _ _]\n}\nsong {\n    #intro\n    #nonexistent_section\n}\n",
    );
    assert_strict_error(
        "unknown_section_in_song_track_row",
        "bpm: 120\nx = Saw()\n#intro 4bars {\n    x [C3 _ _ _]\n}\nsong {\n    x 1 #nonexistent_section\n}\n",
    );
    assert_compiles_zero_diags(
        "valid_video_scene_in_song_track_row",
        "bpm: 120\nx = Saw()\nvisuals = VideoOut()\n#intro 4bars {\n    x [C3 _ _ _]\n    visuals #neon_tunnel\n}\nsong {\n    #intro\n    visuals 1 #minimal_spline\n}\n",
    );
    assert_strict_error(
        "unknown_video_scene_in_song_track_row",
        "bpm: 120\nx = Saw()\nvisuals = VideoOut()\n#intro 4bars {\n    x [C3 _ _ _]\n}\nsong {\n    #intro\n    visuals 1 #fake_scene\n}\n",
    );
    assert_strict_error(
        "unknown_section_in_live",
        "bpm: 120\nx = Saw()\n#intro 4bars {\n    x [C3 _ _ _]\n}\nlive {\n    loop #nonexistent_section\n}\n",
    );
    assert_strict_error(
        "unknown_channel_in_mix",
        "bpm: 120\nx = Saw()\nx [C3 _ _ _]\nmix {\n    nonexistent_track -3db\n}\n",
    );
    assert_strict_error(
        "unknown_step_lock_key",
        "bpm: 120\nx = Saw()\nx [C3(totally_fake_lock: 0.5) _ _ _]\n",
    );
}

#[test]
fn f04_per_generator_parameter_validation_rejects_phantom_and_cross_module_params() {
    let rejected: &[(&str, &str)] = &[
        (
            "polysynth_warmth",
            "bpm: 120\nx = Saw(warmth: 0.5)\nx [C3 _ _ _]\n",
        ),
        (
            "polysynth_sub_level",
            "bpm: 120\nx = Saw(sub_level: 0.5)\nx [C3 _ _ _]\n",
        ),
        (
            "polysynth_sub_octave",
            "bpm: 120\nx = Saw(sub_octave: -1)\nx [C3 _ _ _]\n",
        ),
        (
            "polysynth_pwm_rate",
            "bpm: 120\nx = Pulse(pwm_rate: 2hz)\nx [C3 _ _ _]\n",
        ),
        (
            "polysynth_pwm_depth",
            "bpm: 120\nx = Pulse(pwm_depth: 0.4)\nx [C3 _ _ _]\n",
        ),
        (
            "polysynth_filter_slope",
            "bpm: 120\nx = Saw(filter_slope: 24)\nx [C3 _ _ _]\n",
        ),
        (
            "synth_sub_octave",
            "bpm: 120\nx = Synth(sub_octave: -2)\nx [C3 _ _ _]\n",
        ),
        (
            "synth_pwm_rate",
            "bpm: 120\nx = Synth(pwm_rate: 2hz)\nx [C3 _ _ _]\n",
        ),
        (
            "synth_pwm_depth",
            "bpm: 120\nx = Synth(pwm_depth: 0.4)\nx [C3 _ _ _]\n",
        ),
        (
            "noise_fm_depth",
            "bpm: 120\nn = Noise(#pink, fm_depth: 0.5)\nn [x _ _ _]\n",
        ),
    ];
    for &(name, src) in rejected {
        assert_strict_error(name, src);
    }

    assert_compiles_zero_diags(
        "polysynth_and_synth_real_curves",
        "bpm: 120\na = Saw(mode: #mono, attack_curve: -0.4, decay_curve: -0.5, release_curve: -0.5)\nb = Synth(mode: #legato, sub_level: 0.35, attack_curve: -0.3, decay_curve: -0.5, release_curve: -0.5)\na [C3 _ E3 _]\nb [C2 _ G2 _]\n",
    );
}
