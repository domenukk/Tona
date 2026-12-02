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
            r#"bpm: 120
lead = Saw()
#s 4bars {
    lead [C3 _ _ _]
    lead.cutoff 200hz -> 2khz over 4bars curve: #exp
}
"#,
            "#exp",
        ),
        (
            "dot_rest_in_pattern",
            r#"bpm: 120
lead = Saw()
lead [C3 . E3 .]
"#,
            "_",
        ),
        (
            "percent_step_velocity",
            r#"bpm: 120
lead = Saw()
lead [C3@80% _ _ _]
"#,
            "0.8",
        ),
        (
            "percent_number_literal",
            r#"bpm: 120
lead = Saw().reverb(mix: 75%)
lead [C3 _ _ _]
"#,
            "0.75",
        ),
        (
            "tilde_arrow_cable",
            r#"bpm: 120
lead = Saw(cutoff: 800hz)
wob = Lfo(2hz)
wob * 200hz ~> lead.cutoff
lead [C3 _ _ _]
"#,
            "->",
        ),
        (
            "pipe_forward_operator",
            r#"bpm: 120
lead = Saw() |> Reverb(0.3)
lead [C3 _ _ _]
"#,
            ".reverb",
        ),
        (
            "gt_inline_device_pipe",
            r#"bpm: 120
lead = Saw() > Reverb(0.3)
lead [C3 _ _ _]
"#,
            "method",
        ),
        (
            "array_gt_bus_pipe",
            r#"bpm: 120
k = Drum(#kick)
s = Drum(#snare)
drums = [k s] > Bus()
k [x _ _ _]
s [_ x _ x]
"#,
            "Bus(",
        ),
        (
            "dot_play_method",
            r#"bpm: 120
lead = Saw()
lead.play([C3 E3 G3 C4])
"#,
            "lead [",
        ),
        (
            "dot_degrees_method",
            r#"bpm: 120
root: #c
scale: #minor
lead = Saw()
lead.degrees([1 3 5 8])
"#,
            "lead [",
        ),
        (
            "velocity_tuple_step",
            r#"bpm: 120
lead = Saw()
lead [[C3, 0.8] _ _ _]
"#,
            "@",
        ),
        (
            "hold_kw_in_tuple",
            r#"bpm: 120
lead = Saw()
p = [[C3, hold: 2]]
lead p
"#,
            ":",
        ),
        (
            "arrange_array_stmt",
            r#"bpm: 120
lead = Saw()
#v 4bars {
    lead [C3 _ _ _]
}
arrange [#v]
"#,
            "song",
        ),
        (
            "arrangement_block_stmt",
            r#"bpm: 120
lead = Saw()
#v 4bars {
    lead [C3 _ _ _]
}
arrangement {
    #v
}
"#,
            "song",
        ),
        (
            "perform_block_stmt",
            r#"bpm: 120
lead = Saw()
#v 4bars {
    lead [C3 _ _ _]
}
perform {
    loop #v
}
"#,
            "live",
        ),
        (
            "let_decl_prefix",
            r#"bpm: 120
let lead = Saw()
lead [C3 _ _ _]
"#,
            "lead =",
        ),
        (
            "synth_decl_prefix",
            r#"bpm: 120
synth lead = Saw()
lead [C3 _ _ _]
"#,
            "lead =",
        ),
        (
            "tempo_header",
            r#"tempo: 120
lead = Saw()
lead [C3 _ _ _]
"#,
            "bpm:",
        ),
        (
            "key_header",
            r#"bpm: 120
key: #c_minor
lead = Saw()
lead [C3 _ _ _]
"#,
            "root:",
        ),
        (
            "param_cut",
            r#"bpm: 120
lead = Saw(cut: 800hz)
lead [C3 _ _ _]
"#,
            "cutoff",
        ),
        (
            "param_resonance",
            r#"bpm: 120
lead = Saw(resonance: 0.4)
lead [C3 _ _ _]
"#,
            "res",
        ),
        (
            "param_vol",
            r#"bpm: 120
lead = Saw(vol: 0.5)
lead [C3 _ _ _]
"#,
            "gain",
        ),
        (
            "param_volume",
            r#"bpm: 120
lead = Saw(volume: 0.5)
lead [C3 _ _ _]
"#,
            "gain",
        ),
        (
            "param_duration",
            r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav", duration: 2bars)
s [C3 _ _ _]
"#,
            "dur",
        ),
        (
            "param_length",
            r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav", length: 2bars)
s [C3 _ _ _]
"#,
            "dur",
        ),
        (
            "param_len",
            r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav", len: 2bars)
s [C3 _ _ _]
"#,
            "dur",
        ),
        (
            "dot_unit_hz",
            r#"bpm: 120
lead = Saw(cutoff: 400.hz)
lead [C3 _ _ _]
"#,
            "hz",
        ),
        (
            "dot_unit_ms",
            r#"bpm: 120
lead = Saw(attack: 25.ms)
lead [C3 _ _ _]
"#,
            "ms",
        ),
        (
            "dot_unit_db",
            r#"bpm: 120
lead = Saw().gain(-3.db)
lead [C3 _ _ _]
"#,
            "db",
        ),
        (
            "dot_ladder_method",
            r#"bpm: 120
lead = Saw().ladder(cutoff: 900hz, res: 0.4)
lead [C3 _ _ _]
"#,
            ".lpf",
        ),
        (
            "dot_zdf_method",
            r#"bpm: 120
lead = Saw().zdf(cutoff: 900hz)
lead [C3 _ _ _]
"#,
            ".lpf",
        ),
        (
            "dot_svf_method",
            r#"bpm: 120
lead = Saw().svf(cutoff: 900hz)
lead [C3 _ _ _]
"#,
            ".lpf",
        ),
        (
            "dot_chop_method",
            r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav").chop(8)
s [0 1 2 3]
"#,
            ".slice",
        ),
        (
            "dot_send_method",
            r#"bpm: 120
verb = Bus().reverb(0.8)
lead = Saw().send(verb, -6db)
lead [C3 _ _ _]
"#,
            "mix",
        ),
        (
            "dot_pan_method",
            r#"bpm: 120
lead = Saw().pan(-0.3)
lead [C3 _ _ _]
"#,
            "mix",
        ),
        (
            "dot_set_method",
            r#"bpm: 120
lead = Saw()
lead.set(cutoff: 1khz)
lead [C3 _ _ _]
"#,
            "declaration",
        ),
        (
            "dot_clone_method",
            r#"bpm: 120
a = Saw()
b = a.clone()
a [C3 _ _ _]
b [E3 _ _ _]
"#,
            "preset",
        ),
        (
            "dot_seq_method",
            r#"bpm: 120
lead = Saw()
lead.cutoff.seq([400hz 800hz])
lead [C3 _ _ _]
"#,
            "lead.cutoff [",
        ),
        (
            "ctor_plugin",
            r#"bpm: 120
p = Plugin("synth.vst3")
p [C3 _ _ _]
"#,
            "Vst3",
        ),
        (
            "ctor_mic",
            r#"bpm: 120
_m = Mic()
"#,
            "Audio",
        ),
        (
            "ctor_audio_in",
            r#"bpm: 120
_m = AudioIn()
"#,
            "Audio",
        ),
        (
            "ctor_oscillator",
            r#"bpm: 120
o = Oscillator(#saw)
o [C3 _ _ _]
"#,
            "Osc",
        ),
        (
            "ctor_cv_gate",
            r#"bpm: 120
_c = CvGate(channel: 1)
"#,
            "CvOut",
        ),
        (
            "ctor_drum_machine",
            r#"bpm: 120
d = DrumMachine(#kick)
d [x _ _ _]
"#,
            "Drum",
        ),
        (
            "ctor_pitch_lock",
            r#"bpm: 120
_p = PitchLock(#scale)
"#,
            ".pitch_lock",
        ),
        (
            "voice_positional_string",
            r#"bpm: 120
vox = Voice("hello world")
vox [C4 _ _ _]
"#,
            "lyric",
        ),
        (
            "tts_call",
            r#"bpm: 120
vox = tts("hello world")
vox [C4 _ _ _]
"#,
            "Voice(",
        ),
        (
            "dot_text_assign",
            r#"bpm: 120
vox = Voice(model: #formant)
vox.text = "hello"
vox [C4 _ _ _]
"#,
            "lyric",
        ),
        (
            "wgsl_stem1_feature",
            r#"bpm: 120
k = Drum(#kick)
k [x _ _ _]
fn ring(p, t) {
    let e = stem1.env
    vec3(e, e, e)
}
_viz = VideoOut(shader: ring)
"#,
            "kick.env",
        ),
    ];

    for &(name, src, hint) in cases {
        assert_removed_spelling_error(name, src, hint);
    }
}

mod part2;
