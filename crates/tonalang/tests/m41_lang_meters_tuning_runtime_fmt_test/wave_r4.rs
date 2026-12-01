//! Wave R4A Gate-R regression tests:
//! - Item 2: Formatter UTF-8 boundary safety (`ii°:2`, NBSP `\u{00A0}`)
//! - Item 3: `remove_bare_terminal_hop` (`kick -> out`, `let loud = rms(sig) > master`, `(a + 1) > out`)
//! - Item 4: Allman-brace `fn` attachment in `canonical_order` + `{ f(x) > master` line
//! - Item 5: Single-quoted strings (`'https://example.com'`), `'''...'''`, `""" }` block close, `normalize_singular_units`
//! - Item 8: Selective `use { ... }` pruning/restoration, `SynthDef`/`Lambda`, sibling `../` import root
//! - Item 9: Drums (`kick(5, 8)`, `[x x]@0.8`, `?cond`, `(...)`), Piano Roll (`?2nd`, `C4?fill@0.7`, `^N`), multi-line `Drum(\n #kick\n)`
//! - Item 10: `load_impulse_response_samples` non-swallowed error handling

use tonalang::{
    compile, compile_with_base_dir,
    formatter::{canonical_order::normalize_singular_units, tona_fmt},
    lens::{
        drums::{DrumStepState, add_drum_voice, update_drum_step_cell},
        extract_document_lens,
        mix::route_track_to_bus_in_source,
        piano_roll::{append_piano_roll_step, transpose_melodic_sequence, update_piano_roll_step},
    },
    runtime::sampler_loader::load_impulse_response_samples,
    types::constants::{EVENT_NOTE_ON, SEVERITY_ERROR},
};

struct DirCleanup(std::path::PathBuf);

impl Drop for DirCleanup {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.0) {
            tracing::debug!(path = %self.0.display(), error = %err, "Cleanup scratch dir failed");
        }
    }
}

#[test]
fn gate_r_wave_r4_items_2_to_5_formatter_hardening() {
    // Item 2: UTF-8 multi-byte chars before `:` and `->` must never panic.
    let utf8_colon = tona_fmt("x = ii°:2\n");
    assert!(utf8_colon.contains("ii°:2"), "got:\n{utf8_colon}");
    let utf8_nbsp = tona_fmt("a\u{00A0}b -> c\n");
    assert!(utf8_nbsp.contains("-> c"), "got:\n{utf8_nbsp}");

    // Item 3: standalone single-hop `kick -> out` / `synth_bus -> out` and comparisons preserved;
    // redundant multi-hop and constructor terminal hops stripped.
    let hop_src = "\
kick -> out
synth_bus -> out
let loud = rms(sig) > master
let ok = (a + 1) > out
loud2 = rms(sig) > master
ok2 = (a + 1) > out
a -> b -> out
lead = Saw() -> out
bass = Saw() > out
";
    let hop_fmt = tona_fmt(hop_src);
    for keep in [
        "kick -> out",
        "synth_bus -> out",
        "let loud = rms(sig) > master",
        "let ok = (a + 1) > out",
        "loud2 = rms(sig) > master",
        "ok2   = (a + 1) > out",
    ] {
        assert!(
            hop_fmt.contains(keep),
            "formatter wrongly stripped `{keep}`:\n{hop_fmt}"
        );
    }
    assert!(
        hop_fmt.contains("a -> b\n") && !hop_fmt.contains("a -> b -> out"),
        "multi-hop terminal `-> out` should be stripped:\n{hop_fmt}"
    );
    assert!(
        !hop_fmt.contains("Saw() -> out") && !hop_fmt.contains("Saw() > out"),
        "constructor terminal `-> out` / `> out` should be stripped:\n{hop_fmt}"
    );

    // Item 4: Allman-brace `fn` must stay attached to its body across canonical ordering,
    // and `{ f(x) > master` on the opening-brace line must not strip `> master`.
    let allman_src = "\
lead = Saw()
fn check(x, master)
{ f(x) > master
    return x > master
}
";
    let allman_fmt = tona_fmt(allman_src);
    let fn_pos = allman_fmt.find("fn check(x, master)").expect("fn header");
    let brace_pos = allman_fmt
        .find("{ f(x) > master")
        .expect("opening brace body");
    let lead_pos = allman_fmt.find("lead = Saw()").expect("lead decl");
    assert!(
        fn_pos < brace_pos && brace_pos < lead_pos,
        "Allman fn body detached from fn header:\n{allman_fmt}"
    );

    // Item 5: Single-quoted URLs (`//`), triple single quotes `'''...'''`, `""" }` closing brace,
    // and `normalize_singular_units` skipping triple-quoted literals.
    let str_src = "\
bpm: 120
url = 'https://example.com'
fn greet() {
    let a = \"\"\"
1500ms
\"\"\" }
fn greet2() {
    let b = '''
1500ms
''' }
lead = Saw() > out
";
    let str_fmt = tona_fmt(str_src);
    assert!(
        str_fmt.contains("'https://example.com'"),
        "single-quoted URL corrupted:\n{str_fmt}"
    );
    assert!(
        str_fmt.contains("1500ms"),
        "triple-quoted 1500ms should not be converted to 1.5s:\n{str_fmt}"
    );
    assert!(
        str_fmt.contains("\nlead = Saw()\n"),
        "closing `\"\"\" }}` / `''' }}` must exit fn_body_state & indent_depth so `lead = Saw()` is at col 0 without `> out`:\n{str_fmt}"
    );
    assert_eq!(
        normalize_singular_units("x = \"\"\"1500ms\"\"\" + '''2000ms''' + 1500ms"),
        "x = \"\"\"1500ms\"\"\" + '''2000ms''' + 1.5s"
    );
}

#[test]
fn gate_r_wave_r4_item8_selective_use_pruning_and_sibling_import_root() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).expect("mkdir proj");

    // 8a + 8b + 8c: SynthDef helper preservation, Lambda lexical scope, and restoring overwritten caller node.
    std::fs::write(
        proj.join("lib.tona"),
        "\
bass = Saw(cutoff: 9000hz)
bass [G2:1bar]
helper_val = 440
helper_node = Saw(cutoff: 800hz)
helper_mix_node = Saw(cutoff: 600hz)
unused_node = Saw(cutoff: 500hz)
lead = Saw(cutoff: 1200hz)
synth MyPad() {
    helper_node [C4:1bar]
}
fn setup_mix() {
    mix {
        helper_mix_node -3db
    }
}
get_hz = (mult) => helper_val * mult
",
    )
    .expect("write lib.tona");

    let main_src = "\
bpm: 120
bass = Saw(cutoff: 300hz)
use { lead, MyPad, setup_mix, get_hz } from \"lib.tona\"
assert_eq(get_hz(2), 880)
#a 1bar {
    lead [C4:1bar]
}
";
    let res = compile_with_base_dir(main_src, &proj);
    let errs: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    let g = res.graph.expect("compiled graph");
    assert!(
        g.nodes.contains_key("helper_node"),
        "node referenced by imported SynthDef must be preserved"
    );
    assert!(
        g.nodes.contains_key("helper_mix_node"),
        "node referenced inside imported fn mix block must be preserved"
    );
    assert!(
        !g.nodes.contains_key("unused_node"),
        "unselected unused_node must be pruned"
    );
    let bass_cutoff = g.nodes["bass"]
        .params
        .get("cutoff")
        .and_then(serde_json::Value::as_f64)
        .expect("caller bass cutoff");
    assert!(
        (bass_cutoff - 300.0).abs() < 1.0,
        "unselected lib `bass` overwrote caller `bass` cutoff: got {bass_cutoff}"
    );
    let bass_events = g
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert_eq!(
        bass_events, 0,
        "unselected lib `bass` events leaked into caller graph"
    );

    // 8d: Empty `source_dir_stack` top-level `use "sub/a.tona"` importing sibling `use "../b.tona"` inside cwd.
    let cwd = std::env::current_dir().expect("cwd");
    let scratch_root = cwd.join("target").join("wave_r4_import_root_test");
    let _guard = DirCleanup(scratch_root.clone());
    let scratch_sub = scratch_root.join("sub");
    std::fs::create_dir_all(&scratch_sub).expect("mkdir scratch_sub");
    std::fs::write(scratch_root.join("b.tona"), "sib_hz = 660\n").expect("write b");
    std::fs::write(
        scratch_sub.join("a.tona"),
        "use \"../b.tona\"\nout_hz = sib_hz\n",
    )
    .expect("write a");
    let sib_res =
        compile("use \"target/wave_r4_import_root_test/sub/a.tona\"\nassert_eq(out_hz, 660)\n");
    let sib_errs: Vec<&str> = sib_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        sib_errs.is_empty(),
        "sibling `../b.tona` import inside cwd must succeed when source_dir_stack starts empty: {sib_errs:?}"
    );
}

#[test]
fn gate_r_wave_r4_items_9_and_10_lens_and_sampler_loader() {
    // 9a: `kick(5, 8)` expands to 8 steps (5 hits) in drums lens.
    let euc_src = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [kick(5, 8)]\n}\n";
    let euc_lens = extract_document_lens(euc_src);
    assert_eq!(euc_lens.drum_patterns[0].cells.len(), 8);
    let euc_hits = euc_lens.drum_patterns[0]
        .cells
        .iter()
        .filter(|c| c.state != DrumStepState::Off)
        .count();
    assert_eq!(euc_hits, 5);

    // 9b: `[x x]@0.8`, `?fill@0.7`, `?1/4`, `?2nd`, `(cutoff: 400hz)` must not spawn phantom Hit steps.
    let drum_rich = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [[x x]@0.8 x?fill@0.7 x?1/4 x?2nd x(cutoff: 400hz)]\n}\n";
    let dr_lens = extract_document_lens(drum_rich);
    let cells = &dr_lens.drum_patterns[0].cells;
    assert_eq!(
        cells.len(),
        5,
        "drum modifiers spawned phantom steps: {cells:?}"
    );
    assert!((cells[0].velocity - 0.8).abs() < 0.02);
    assert!((cells[1].velocity - 0.7).abs() < 0.02);
    assert!((cells[2].probability - 1.0).abs() < 0.01);
    assert!((cells[3].probability - 1.0).abs() < 0.01);
    let dr_ed = update_drum_step_cell(drum_rich, 0, 2, DrumStepState::Accent, 1.0, 1.0, 1)
        .expect("edit drum step 2");
    assert!(
        dr_ed.new_source.contains("[x x]@0.8")
            && dr_ed.new_source.contains("x?fill@0.7")
            && dr_ed.new_source.contains("x(cutoff: 400hz)"),
        "surgical edit misaligned:\n{}",
        dr_ed.new_source
    );

    // 9c: Piano roll `?2nd` / `?4th` preserve probability = 1.0 (not 0.02/0.04) and `C4?fill@0.7` parses cleanly.
    let pr_ord = "bpm: 120\nlead = Saw()\n#a 1bar {\n    lead [C4?2nd D4?4th E4?fill@0.7 _]\n}\n";
    let pr_lens = extract_document_lens(pr_ord);
    let pr_steps = &pr_lens.melodic_sequences[0].steps;
    assert_eq!(pr_steps.len(), 4);
    assert!(
        (pr_steps[0].probability - 1.0).abs() < 0.01,
        "?2nd misparsed as probability {}",
        pr_steps[0].probability
    );
    assert!(
        (pr_steps[1].probability - 1.0).abs() < 0.01,
        "?4th misparsed as probability {}",
        pr_steps[1].probability
    );
    let pr_ed =
        update_piano_roll_step(pr_ord, 0, 0, vec!["C4?fill@0.7".to_string()], 0.7, 1.0, 1.0)
            .expect("update_piano_roll_step must accept C4?fill@0.7");
    assert!(
        pr_ed.new_source.contains("C4@0.7?2nd") || pr_ed.new_source.contains("?2nd"),
        "expected ?2nd preserved:\n{}",
        pr_ed.new_source
    );

    // 9d: `^N` preserved on `D4^2`, `Cm9^1`, and `<D4^2@0.9 F4>` across parse, append, and transpose.
    let hat_src = "bpm: 120\nlead = Saw()\n#a 1bar {\n    lead [D4^2 Cm9^1 <D4^2@0.9 F4> _]\n}\n";
    let hat_lens = extract_document_lens(hat_src);
    let hat_steps = &hat_lens.melodic_sequences[0].steps;
    assert_eq!(hat_steps[0].pitches[0].note_name, "D4^2");
    assert_eq!(hat_steps[1].chord_symbol.as_deref(), Some("Cm9^1"));
    assert_eq!(hat_steps[2].pitches[0].note_name, "D4^2");
    assert!(
        hat_steps[2].pitches[0]
            .velocity
            .is_some_and(|v| (v - 0.9).abs() < 0.02),
        "<D4^2@0.9 F4> dropped @0.9: {:?}",
        hat_steps[2].pitches
    );
    let appended = append_piano_roll_step(hat_src, 0, "G4", 0.8).expect("append after hat steps");
    assert!(
        appended.new_source.contains("D4^2")
            && appended.new_source.contains("Cm9^1")
            && appended.new_source.contains("<D4^2@0.9 F4>"),
        "append dropped ^N or @0.9:\n{}",
        appended.new_source
    );
    let transposed = transpose_melodic_sequence(hat_src, 0, 2).expect("transpose hat steps");
    assert!(
        transposed.new_source.contains("E4^2") && transposed.new_source.contains("<E4^2@0.9 G4>"),
        "transpose dropped ^N or @0.9:\n{}",
        transposed.new_source
    );

    // 9e: Multi-line `Drum(\n  #kick\n)` must NOT be split by `route_track_to_bus_in_source` or `add_drum_voice`.
    let ml_drum = "bpm: 120\nkick = Drum(\n    #kick\n)\n#verse 1bar {\n    kick [X _ _ _]\n}\n";
    let bus_ed =
        route_track_to_bus_in_source(ml_drum, "kick", Some("drums")).expect("route_track_to_bus");
    let close_p = bus_ed.find(')').expect("closing paren");
    let bus_pos = bus_ed.find("drums = Bus(kick)").expect("bus decl");
    let verse_pos = bus_ed.find("#verse").expect("#verse");
    assert!(
        close_p < bus_pos && bus_pos < verse_pos,
        "Bus inserted inside multi-line Drum():\n{bus_ed}"
    );
    let voice_ed = add_drum_voice(ml_drum, Some("verse"), "snare").expect("add_drum_voice");
    let v_close_p = voice_ed.new_source.find(')').expect("closing paren");
    let snare_pos = voice_ed
        .new_source
        .find("snare = Drum(#snare)")
        .expect("snare decl");
    let v_verse_pos = voice_ed.new_source.find("#verse").expect("#verse");
    assert!(
        v_close_p < snare_pos && snare_pos < v_verse_pos,
        "snare decl inserted inside multi-line Drum():\n{}",
        voice_ed.new_source
    );

    // Item 10: Corrupt IR file returns None cleanly without panicking.
    let tmp = tempfile::tempdir().expect("tempdir");
    let bad_ir = tmp.path().join("corrupt.wav");
    std::fs::write(&bad_ir, b"NOT_A_VALID_WAV_HEADER").expect("write bad ir");
    assert!(load_impulse_response_samples(bad_ir.to_str().expect("utf8 path")).is_none());
}
