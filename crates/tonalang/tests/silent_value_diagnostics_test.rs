//! Values that used to compile and then do nothing (`SPEC.md` §20):
//! - an out-of-range literal the engine clamps (`SubBass(pitch: -12)`, `.chorus(mix: 9)`) now
//!   carries a `ClampedParameter` warning at the call site;
//! - a tempo-synced division assigned or step-sequenced to a modulator rate inside a section
//!   (`wub.rate = 1/16`) converts to Hz exactly like the declaration `Lfo(rate: 1/16)`;
//! - a pattern transform rejects arguments it does not read (`riff.vel(banana: 3)`,
//!   `riff.vel()`, `riff.fast(2, 3, 4)`, `riff.transpose(semitones: 7)`);
//! - an inverted range or empty list (`riff[6..2]`, `riff.clamp(80, 40)`, `riff.alternate([])`)
//!   no longer panics the compiler;
//! - a modulator without a cable carries an `UnusedModulator` warning;
//! - a musical division passed through a `fn` or preset parameter stays tempo-synced;
//! - a `kit:` setting applies a kit defined later in the same file (canonical order), and
//!   `kit:` in a section header (which replaced the kit for the whole song) is an error;
//! - a keyword used as a binding name is rejected where it is declared;
//! - `up(n)` and `down(n)` both shift by octaves, `sometimes(p)` works without a lambda and
//!   `jux(#invert)` honours its tag.

use tonalang::{
    compile,
    types::{
        Diagnostic, DiagnosticCode,
        constants::{EVENT_AUTOMATE, SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

/// Song tempo of the fixtures.
const BPM: f64 = 120.0;
/// Seconds per minute.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Tolerance for tempo-synced rate comparisons in Hz.
const RATE_TOLERANCE_HZ: f64 = 1.0e-3;

fn diagnostics_of(src: &str) -> Vec<Diagnostic> {
    compile(src).diagnostics
}

fn clamp_warnings(src: &str) -> Vec<Diagnostic> {
    diagnostics_of(src)
        .into_iter()
        .filter(|d| {
            d.severity == SEVERITY_WARNING && d.code == Some(DiagnosticCode::ClampedParameter)
        })
        .collect()
}

fn song_with_bass(declaration: &str) -> String {
    format!(
        "\
bpm: 120

{declaration}

#a 1bar {{
    bass [E2 _ _ E2  _ G2 _ A2  _ _ B2 _  D3 _ E3 _]
}}

song {{
    #a
}}
"
    )
}

#[test]
fn out_of_range_literal_that_the_engine_clamps_warns_at_the_call_site() {
    let cases = [
        ("bass = SubBass(pitch: -12)", "pitch", 3_usize),
        ("bass = Saw(cutoff: 900hz, attack: -5ms)", "attack", 3),
        ("bass = Saw(cutoff: 900hz).chorus(mix: 9)", "mix", 3),
    ];
    for (declaration, param, line) in cases {
        let src = song_with_bass(declaration);
        let warnings = clamp_warnings(&src);
        assert_eq!(
            warnings.len(),
            1,
            "expected one ClampedParameter warning for `{declaration}`, got {:?}",
            diagnostics_of(&src)
        );
        let warning = &warnings[0];
        assert_eq!(warning.line, line, "{warning:?}");
        assert!(
            warning.message.contains(&format!("'{param}'")),
            "warning must name the parameter: {warning:?}"
        );
        assert!(
            warning.message.contains("is clamped to"),
            "warning must state the applied value: {warning:?}"
        );
        assert!(
            compile(&src).graph.is_some(),
            "a clamp warning must not block compilation of `{declaration}`"
        );
    }
}

#[test]
fn in_range_literals_stay_free_of_clamp_warnings() {
    let declarations = [
        "bass = SubBass(pitch: 0.5)",
        "bass = Saw(cutoff: 900hz, attack: 5ms, res: 0.3)",
        "bass = Saw(cutoff: 900hz).chorus(mix: 0.4).saturate(0.3)",
        "bass = Saw(cutoff: 900hz).reverb(mix: 0.2, decay: 1.4s)",
    ];
    for declaration in declarations {
        let src = song_with_bass(declaration);
        assert!(
            diagnostics_of(&src).is_empty(),
            "`{declaration}` must compile with 0 diagnostics, got {:?}",
            diagnostics_of(&src)
        );
    }
}

#[test]
fn enforced_ranges_remain_errors_not_clamp_warnings() {
    let src = song_with_bass("bass = Saw(cutoff: 90khz)");
    let diags = diagnostics_of(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("out of range")),
        "{diags:?}"
    );
    assert!(clamp_warnings(&src).is_empty(), "{diags:?}");
}

/// Hz of a tempo-synced division (`1/8` -> eighth notes per second) at [`BPM`].
fn division_hz(denominator: f64) -> f64 {
    const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
    (BPM / SECONDS_PER_MINUTE) / (BEATS_PER_WHOLE_NOTE / denominator)
}

fn lfo_rate_automation_values(section_line: &str) -> Vec<f64> {
    let src = format!(
        "\
bpm: 120

bass = Saw(cutoff: 600hz)
wub  = Lfo(rate: 1/8, shape: #sine)

wub * 700hz -> bass.cutoff

#a 2bars {{
    bass [E2 ~ ~ ~  ~ ~ ~ ~  ~ ~ ~ ~  ~ ~ ~ ~]
    {section_line}
}}

song {{
    #a
}}
"
    );
    let result = compile(&src);
    assert!(
        result.diagnostics.is_empty(),
        "`{section_line}` must compile with 0 diagnostics, got {:?}",
        result.diagnostics
    );
    let graph = result.graph.expect("graph");
    let rates: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE && e.target_id == "wub")
        .filter_map(|e| {
            let is_rate_set = e
                .params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("rate");
            let key = if is_rate_set { "to" } else { "rate" };
            e.params.get(key).and_then(serde_json::Value::as_f64)
        })
        .collect();
    assert!(
        !rates.is_empty(),
        "`{section_line}` must schedule a rate automation on the Lfo; non-note events: {:?}",
        graph
            .events
            .iter()
            .filter(|e| e.event_type == EVENT_AUTOMATE)
            .map(|e| (e.time_in_beats, e.target_id.as_str(), &e.params))
            .collect::<Vec<_>>()
    );
    rates
}

#[test]
fn section_assignment_of_a_division_to_a_modulator_rate_converts_to_hz() {
    for rate in lfo_rate_automation_values("wub.rate = 1/16") {
        assert!(
            (rate - division_hz(16.0)).abs() < RATE_TOLERANCE_HZ,
            "`wub.rate = 1/16` at {BPM} BPM must be {} Hz, got {rate}",
            division_hz(16.0)
        );
    }
}

#[test]
fn section_step_sequence_of_divisions_on_a_modulator_rate_converts_to_hz() {
    let rates = lfo_rate_automation_values("wub.rate [1/8 1/16]");
    assert!(
        rates
            .iter()
            .any(|r| (r - division_hz(8.0)).abs() < RATE_TOLERANCE_HZ),
        "expected the 1/8 step at {} Hz in {rates:?}",
        division_hz(8.0)
    );
    assert!(
        rates
            .iter()
            .any(|r| (r - division_hz(16.0)).abs() < RATE_TOLERANCE_HZ),
        "expected the 1/16 step at {} Hz in {rates:?}",
        division_hz(16.0)
    );
}

fn song_with_part(part: &str) -> String {
    format!(
        "\
bpm: 120

riff = [E2 _ _ E2  _ G2 _ A2  _ _ B2 _  D3 _ E3 _]

bass = Saw(cutoff: 900hz)

#a 1bar {{
    bass {part}
}}

song {{
    #a
}}
"
    )
}

/// Messages of the `UnreadTransformArgument` errors in `src`.
fn error_messages(src: &str) -> Vec<String> {
    diagnostics_of(src)
        .into_iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::UnreadTransformArgument)
        })
        .map(|d| d.message.to_string())
        .collect()
}

/// Mean note-on velocity of the `bass` track.
fn mean_bass_velocity(src: &str) -> f64 {
    let result = compile(src);
    assert!(
        result.diagnostics.is_empty(),
        "expected 0 diagnostics, got {:?}\n{src}",
        result.diagnostics
    );
    let velocities: Vec<f64> = result
        .graph
        .expect("graph")
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.is_onset())
        .filter_map(|e| e.params.get("velocity").and_then(serde_json::Value::as_f64))
        .collect();
    assert!(!velocities.is_empty(), "no bass note-on events\n{src}");
    velocities.iter().sum::<f64>() / velocities.len() as f64
}

#[test]
fn pattern_transform_rejects_arguments_it_does_not_read() {
    let cases = [
        (
            "riff.vel(banana: 3)",
            "Unrecognized parameter 'banana' for '.vel()'",
        ),
        ("riff.accent(evry: 2)", "did you mean 'every'"),
        ("riff.vel()", "'.vel()' without arguments"),
        ("riff.gate()", "'.gate()' without arguments"),
        ("riff.fast(2, 3, 4)", "'.fast()' reads at most 1 positional"),
        ("riff.reverse(2)", "'.reverse()' takes no arguments"),
        (
            "riff.transpose(semitones: 7)",
            "'.transpose()' takes no named arguments",
        ),
        ("riff.fast(factor: 4)", "'.fast()' takes no named arguments"),
    ];
    for (part, expected) in cases {
        let errors = error_messages(&song_with_part(part));
        assert!(
            errors.iter().any(|m| m.contains(expected)),
            "`{part}` must report `{expected}`, got {errors:?}"
        );
    }
}

#[test]
fn pattern_transforms_keep_accepting_the_arguments_they_read() {
    let parts = [
        "riff",
        "riff.vel(0.6)",
        "riff.vel([1 0.4 0.7 0.4])",
        "riff.vel(0.3 -> 1)",
        "riff.vel(from: 0.3, to: 1, curve: #exp)",
        "riff.accent(every: 4, boost: 1.25)",
        "riff.accent(4, 1.25)",
        "riff.dynamics(0.5, 0.9)",
        "riff.dynamics(min: 0.5, max: 0.9)",
        "riff.gate(0.4)",
        "riff.gate([0.9 0.4])",
        "riff.fast(2)",
        "riff.slow(2)",
        "riff.reverse()",
        "riff.rotate(2)",
        "riff.palindrome()",
        "riff.invert()",
        "riff.every(4, riff.fast(2))",
        "riff.mask([1 0 1 1])",
        "riff.interleave(riff)",
        "riff.quantize(#dorian)",
        "riff.swing(0.2)",
        "riff.nudge(15ms)",
        "riff.humanize(timing: 4ms, vel: 0.08)",
        "riff.drunk(step: 2)",
        "riff.mutate(prob: 0.35)",
        "riff.map_velocity((i, v) => v * 0.9)",
        "riff.harmonize(third: #above)",
        "riff[0..8]",
        "riff.clamp(40, 80)",
        "riff + 12semitones",
    ];
    for part in parts {
        let src = song_with_part(part);
        assert!(
            diagnostics_of(&src).is_empty(),
            "`{part}` must compile with 0 diagnostics, got {:?}",
            diagnostics_of(&src)
        );
    }
}

#[test]
fn velocity_lane_scales_each_step_and_cycles() {
    const DEFAULT_PATTERN_VELOCITY: f64 = 0.85;
    const VELOCITY_TOLERANCE: f64 = 1.0e-6;
    // Notes sit on steps 0, 3, 5, 7, 10, 12 and 14; a two-entry lane alternates per step.
    let lane = [1.0, 0.4];
    let note_steps = [0_usize, 3, 5, 7, 10, 12, 14];
    let expected =
        note_steps.iter().map(|s| lane[s % lane.len()]).sum::<f64>() / note_steps.len() as f64;
    let with_lane = mean_bass_velocity(&song_with_part("riff.vel([1 0.4])"));
    assert!(
        (with_lane - expected).abs() < VELOCITY_TOLERANCE,
        "`.vel([1 0.4])` must apply one lane entry per step: expected {expected}, got {with_lane}"
    );
    let plain = mean_bass_velocity(&song_with_part("riff"));
    assert!(
        (plain - DEFAULT_PATTERN_VELOCITY).abs() < VELOCITY_TOLERANCE,
        "a pattern without `.vel()` plays at {DEFAULT_PATTERN_VELOCITY}, got {plain}"
    );
}

#[test]
fn inverted_ranges_and_empty_lists_report_instead_of_panicking() {
    let reported = [
        ("riff[6..2]", "lower bound above its upper bound"),
        ("riff.clamp(80, 40)", "lower bound above its upper bound"),
    ];
    for (part, expected) in reported {
        let errors = error_messages(&song_with_part(part));
        assert!(
            errors.iter().any(|m| m.contains(expected)),
            "`{part}` must report `{expected}`, got {errors:?}"
        );
    }
    // An empty shift list leaves the pattern as written.
    let unchanged = compile(&song_with_part("riff.alternate([])"));
    assert!(
        unchanged.graph.is_some(),
        "`riff.alternate([])` must compile, got {:?}",
        unchanged.diagnostics
    );
}

fn song_with_modulator(routing: &str) -> String {
    format!(
        "\
bpm: 120

bass = Saw(cutoff: 600hz)
{routing}

#a 1bar {{
    bass [E2 ~ ~ ~  ~ ~ ~ ~  E3 ~ ~ ~  ~ ~ ~ ~]
}}

song {{
    #a
}}
"
    )
}

#[test]
fn modulator_without_a_cable_warns_and_a_cabled_one_does_not() {
    let unused = diagnostics_of(&song_with_modulator("wub  = Lfo(rate: 1/8)"));
    assert!(
        unused.iter().any(|d| d.severity == SEVERITY_WARNING
            && d.code == Some(DiagnosticCode::UnusedModulator)
            && d.message.contains("'wub'")
            && d.line == 4),
        "an uncabled Lfo must warn at its declaration, got {unused:?}"
    );
    let cabled = diagnostics_of(&song_with_modulator(
        "wub  = Lfo(rate: 1/8)\n\nwub * 400hz -> bass.cutoff",
    ));
    assert!(
        cabled.is_empty(),
        "a cabled Lfo must stay clean: {cabled:?}"
    );
    let silenced = diagnostics_of(&song_with_modulator("_wub = Lfo(rate: 1/8)"));
    assert!(
        !silenced
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::UnusedModulator)),
        "a leading underscore marks the modulator as intentionally unused: {silenced:?}"
    );
}

/// Rate in Hz of the single `Lfo` node the declaration creates.
fn lfo_rate_hz(declaration: &str) -> f64 {
    let src = format!(
        "\
bpm: 120

{declaration}

#a 1bar {{
    bass [E2 ~ ~ ~  ~ ~ ~ ~  E3 ~ ~ ~  ~ ~ ~ ~]
}}

song {{
    #a
}}
"
    );
    let result = compile(&src);
    assert!(
        result.diagnostics.is_empty(),
        "expected 0 diagnostics, got {:?}\n{src}",
        result.diagnostics
    );
    let graph = result.graph.expect("graph");
    let rates: Vec<f64> = graph
        .nodes
        .values()
        .filter(|node| node.module_type == "Lfo")
        .filter_map(|node| node.params.get("rate").and_then(serde_json::Value::as_f64))
        .collect();
    assert_eq!(
        rates.len(),
        1,
        "expected exactly one Lfo with a rate\n{src}"
    );
    rates[0]
}

#[test]
fn division_passed_through_fn_or_preset_parameter_stays_tempo_synced() {
    const THREE_HZ: f64 = 3.0;
    let literal = lfo_rate_hz("bass = Saw(cutoff: 500hz + Lfo(rate: 1/8) * 300hz)");
    assert!(
        (literal - division_hz(8.0)).abs() < RATE_TOLERANCE_HZ,
        "literal 1/8 at {BPM} BPM must be {} Hz, got {literal}",
        division_hz(8.0)
    );
    let through_bindings = [
        "fn wobble(rate) {\n    Saw(cutoff: 500hz + Lfo(rate: rate) * 300hz)\n}\n\nbass = wobble(1/8)",
        "fn wobble(rate) {\n    Saw(cutoff: 500hz + Lfo(rate) * 300hz)\n}\n\nbass = wobble(1/8)",
        "preset Wob(rate = 1/8) = Saw(cutoff: 500hz + Lfo(rate: rate) * 300hz)\n\nbass = Wob()",
        "preset Wob(rate = 1/4) = Saw(cutoff: 500hz + Lfo(rate: rate) * 300hz)\n\nbass = Wob(rate: 1/8)",
        "wobble_rate = 1/8\n\nbass = Saw(cutoff: 500hz + Lfo(rate: wobble_rate) * 300hz)",
    ];
    for declaration in through_bindings {
        let rate = lfo_rate_hz(declaration);
        assert!(
            (rate - literal).abs() < RATE_TOLERANCE_HZ,
            "a division passed through a binding must equal the literal ({literal} Hz), got {rate} Hz for:\n{declaration}"
        );
    }
    // A plain number passed the same way stays a rate in Hz.
    let hertz = lfo_rate_hz(
        "fn wobble(rate) {\n    Saw(cutoff: 500hz + Lfo(rate: rate) * 300hz)\n}\n\nbass = wobble(3hz)",
    );
    assert!((hertz - THREE_HZ).abs() < RATE_TOLERANCE_HZ, "got {hertz}");
}

/// Drum parameters of the compiled graph for a song whose kit is defined in the file itself,
/// with the definition written before or after the `kit:` setting.
fn kick_decay_with_in_file_kit(definition_first: bool, decay: &str) -> Option<f64> {
    let setting = "kit: #dry_kit\n";
    let definition = format!(
        "kit dry_kit = {{\n    kit {{\n        kick  (punch: 0.8, decay: {decay})\n        snare (snap: 0.7, decay: 150ms)\n    }}\n}}\n"
    );
    let (first, second) = if definition_first {
        (definition.as_str(), setting)
    } else {
        (setting, definition.as_str())
    };
    let src = format!(
        "bpm: 110\n{first}\n{second}\n#a 1bar {{\n    kick  [X _ _ _  _ _ X _  _ _ X _  _ _ _ _]\n    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n}}\n\nsong {{\n    #a\n}}\n"
    );
    let result = compile(&src);
    assert!(
        result.diagnostics.is_empty(),
        "expected 0 diagnostics, got {:?}\n{src}",
        result.diagnostics
    );
    let graph = result.graph.expect("graph");
    graph
        .nodes
        .get("kick")
        .and_then(|node| node.params.get("decay"))
        .and_then(serde_json::Value::as_f64)
}

#[test]
fn kit_setting_applies_a_kit_defined_later_in_the_same_file() {
    let before_short = kick_decay_with_in_file_kit(true, "200ms");
    let before_long = kick_decay_with_in_file_kit(true, "900ms");
    assert_ne!(
        before_short, before_long,
        "a kit defined above `kit:` must set the kick decay"
    );
    for decay in ["200ms", "900ms"] {
        assert_eq!(
            kick_decay_with_in_file_kit(false, decay),
            kick_decay_with_in_file_kit(true, decay),
            "`kit:` written above the definition (canonical order) must apply the same kit (decay {decay})"
        );
    }
}

#[test]
fn keyword_binding_name_is_rejected_at_its_declaration() {
    for keyword in ["slow", "fast", "speed", "drop", "last", "song"] {
        let src = song_with_modulator(&format!(
            "{keyword} = Lfo(rate: 1/8)\n\n{keyword} * 400hz -> bass.cutoff"
        ));
        let errors: Vec<Diagnostic> = diagnostics_of(&src)
            .into_iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            errors.iter().any(|d| d.line == 4
                && d.message
                    .contains(&format!("'{keyword}' cannot be used as a binding name"))),
            "`{keyword} = ...` must be rejected on its own line, got {errors:?}"
        );
    }
}

/// MIDI notes of the `bass` track in onset order.
fn bass_notes(part: &str) -> Vec<f64> {
    let src = song_with_part(part);
    let result = compile(&src);
    assert!(
        result.diagnostics.is_empty(),
        "`{part}` must compile with 0 diagnostics, got {:?}",
        result.diagnostics
    );
    let mut onsets: Vec<(f64, f64)> = result
        .graph
        .expect("graph")
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.is_onset())
        .filter_map(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .map(|note| (e.time_in_beats, note))
        })
        .collect();
    onsets.sort_by(|a, b| a.0.total_cmp(&b.0));
    onsets.into_iter().map(|(_, note)| note).collect()
}

#[test]
fn up_and_down_shift_by_octaves_and_jux_honours_its_tag() {
    const SEMITONES_PER_OCTAVE: f64 = 12.0;
    let plain = bass_notes("riff");
    let shifted = |part: &str, octaves: f64| {
        let expected: Vec<f64> = plain
            .iter()
            .map(|note| note + octaves * SEMITONES_PER_OCTAVE)
            .collect();
        assert_eq!(bass_notes(part), expected, "`{part}`");
    };
    shifted("riff.up(1)", 1.0);
    shifted("riff.down(1)", -1.0);
    shifted("riff.octave(2)", 2.0);
    shifted("riff.up(2).down(2)", 0.0);
    assert_ne!(
        bass_notes("riff.jux(#invert)"),
        bass_notes("riff.jux(#reverse)"),
        "`jux(#invert)` must apply the named transform, not always the reverse"
    );
}

#[test]
fn sometimes_with_a_bare_probability_compiles() {
    for part in ["riff.sometimes(0.3)", "riff.often()", "riff.rarely(0.1)"] {
        let src = song_with_part(part);
        assert!(
            diagnostics_of(&src).is_empty(),
            "`{part}` must compile with 0 diagnostics, got {:?}",
            diagnostics_of(&src)
        );
    }
}

#[test]
fn kit_in_a_section_header_is_rejected() {
    let src = "\
bpm: 110
kit: #dry_kit

kit dry_kit = {
    kit {
        kick  (punch: 0.8, decay: 200ms)
    }
}

kit boom_kit = {
    kit {
        kick  (punch: 0.4, decay: 600ms)
    }
}

#a 1bar {
    kick [X _ _ _  _ _ X _  _ _ X _  _ _ _ _]
}

#b 1bar, kit: #boom_kit {
    kick [X _ _ _  _ _ X _  _ _ X _  _ _ _ _]
}

song {
    #a
    #b
}
";
    let errors: Vec<Diagnostic> = diagnostics_of(src)
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors
            .iter()
            .any(|d| d.line == 20 && d.message.contains("'kit:' is a song setting")),
        "a section-level `kit:` must be rejected on the section header line, got {errors:?}"
    );
}

/// Parameters of one drum voice in the compiled graph, sorted by name.
fn voice_params(src: &str, voice: &str) -> Vec<(String, String)> {
    let result = compile(src);
    assert!(
        result.diagnostics.is_empty(),
        "expected 0 diagnostics, got {:?}\n{src}",
        result.diagnostics
    );
    let graph = result.graph.expect("graph");
    let mut params: Vec<(String, String)> = graph.nodes[voice]
        .params
        .iter()
        .map(|(key, value)| (key.clone(), value.to_string()))
        .collect();
    params.sort();
    params
}

#[test]
fn kit_row_adjusts_the_standard_voice_while_drum_builds_a_new_one() {
    let section =
        "\n#a 1bar {\n    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n}\n\nsong {\n    #a\n}\n";
    let row = format!("bpm: 110\n\nkit {{\n    snare #snare (decay: 180ms)\n}}\n{section}");
    let declaration = format!("bpm: 110\n\nsnare = Drum(#snare, decay: 180ms)\n{section}");
    let row_params = voice_params(&row, "snare");
    let declaration_params = voice_params(&declaration, "snare");
    let names = |params: &[(String, String)]| -> Vec<String> {
        params.iter().map(|(name, _)| name.clone()).collect()
    };
    assert!(
        names(&row_params).contains(&"snap".to_string()),
        "a kit row keeps the standard snare's `snap`: {row_params:?}"
    );
    assert!(
        !names(&declaration_params).contains(&"snap".to_string()),
        "`Drum(#snare, ...)` starts from engine defaults: {declaration_params:?}"
    );
    for (name, value) in &declaration_params {
        assert!(
            row_params.contains(&(name.clone(), value.clone())),
            "every argument of the declaration must have the same value in the row form: {name}={value} vs {row_params:?}"
        );
    }
}

#[test]
fn audited_range_modules_warn_on_every_out_of_range_bound() {
    let cases = [
        ("bass = Saw(cutoff: 900hz, gain: 12)", "gain"),
        ("bass = Saw(cutoff: 900hz, decay: 45s)", "decay"),
        (
            "bass = Saw(cutoff: 900hz).eq(peak1_gain: 30db)",
            "peak1_gain",
        ),
        (
            "bass = Saw(cutoff: 900hz)\nwub = Lfo(rate: 40hz)\nwub * 200hz -> bass.cutoff",
            "rate",
        ),
    ];
    for (declaration, param) in cases {
        let src = song_with_bass(declaration);
        let warnings = clamp_warnings(&src);
        assert!(
            warnings
                .iter()
                .any(|w| w.message.contains(&format!("'{param}'"))),
            "expected ClampedParameter for `{param}` in `{declaration}`, got {:?}",
            diagnostics_of(&src)
        );
    }
    // Widened bounds that existing stdlib presets and examples rely on must stay clean.
    let valid = [
        "bass = Saw(cutoff: 900hz, gain: 5.45, decay: 24s, env_mod: 1500)",
        "bass = Saw(cutoff: 900hz).eq(peak1_freq: 6.5khz, peak2_freq: 320hz, high_freq: 680hz)",
        "bass = Saw(cutoff: 900hz)\nwub = Lfo(rate: 0.05hz)\nwub * 200hz -> bass.cutoff",
    ];
    for declaration in valid {
        let src = song_with_bass(declaration);
        assert!(
            diagnostics_of(&src).is_empty(),
            "`{declaration}` must compile with 0 diagnostics, got {:?}",
            diagnostics_of(&src)
        );
    }
}

#[test]
fn dj_remix_deck_length_scale_accepts_four_and_warns_when_negative() {
    let ok_src = "\
bpm: 120
mastering: #raw
automix: off

deck = DjRemixDeck(dur: 4)
deck > out
";
    assert!(
        clamp_warnings(ok_src).is_empty(),
        "DjRemixDeck(dur: 4) is within its 0..=4 length scale range: {:?}",
        diagnostics_of(ok_src)
    );
    let bad_src = "\
bpm: 120
mastering: #raw
automix: off

deck = DjRemixDeck(dur: -1)
deck > out
";
    assert!(
        clamp_warnings(bad_src)
            .iter()
            .any(|w| w.message.contains("'dur'")),
        "DjRemixDeck(dur: -1) must emit ClampedParameter: {:?}",
        diagnostics_of(bad_src)
    );
}
