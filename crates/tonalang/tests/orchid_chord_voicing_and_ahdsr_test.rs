//! Behavioral & acoustic integration tests for continuous chord voicing, multi-octave
//! `.strum` / `.harp`, unordered `.slop`, idiomatic `.comp`, `FxPinMode`, and AHDSR `hold:` /
//! `filter_hold:` on `PolySynth` and `Synth`.

use tonalang::{
    compile,
    lens::arrangement_and_fx::chain_mutations::{
        FxPinMode, swap_track_instrument_with_pin_in_source,
    },
    runtime::AudioRuntime,
    types::constants::{EVENT_NOTE_ON, PARAM_NOTE, SEVERITY_ERROR},
};

fn compile_ok(source: &str) -> tonalang::types::CompiledGraph {
    let compiled = compile(source);
    let errors: Vec<&str> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        errors.is_empty(),
        "compile errors: {errors:?}\nsource:\n{source}"
    );
    let Some(graph) = compiled.graph else {
        panic!("expected compiled graph for:\n{source}");
    };
    graph
}

fn render_rms(source: &str, duration_secs: f32) -> f32 {
    let graph = compile_ok(source);
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs);
    let energy: f64 = left
        .iter()
        .chain(right.iter())
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    let count = (left.len() + right.len()).max(1) as f64;
    (energy / count).sqrt() as f32
}

#[test]
fn test_polysynth_and_synth_ahdsr_hold_extends_peak_envelope_energy() {
    let short_poly = r#"
bpm: 120
keys = PolySynth(waveform: #saw, attack: 1ms, hold: 0ms, decay: 15ms, sustain: 0.0, release: 15ms, cutoff: 4khz)
#a 1bar {
    keys [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let held_poly = r#"
bpm: 120
keys = PolySynth(waveform: #saw, attack: 1ms, hold: 250ms, decay: 15ms, sustain: 0.0, release: 15ms, cutoff: 4khz)
#a 1bar {
    keys [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let rms_short_poly = render_rms(short_poly, 0.5);
    let rms_held_poly = render_rms(held_poly, 0.5);
    assert!(
        rms_held_poly > rms_short_poly * 2.0,
        "PolySynth hold: 250ms should keep peak amplitude far longer than hold: 0ms (short={rms_short_poly}, held={rms_held_poly})"
    );

    let short_synth = r#"
bpm: 120
lead = Synth(attack: 1ms, hold: 0ms, decay: 15ms, sustain: 0.0, release: 15ms, cutoff: 3khz)
#a 1bar {
    lead [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let held_synth = r#"
bpm: 120
lead = Synth(attack: 1ms, hold: 250ms, filter_hold: 250ms, decay: 15ms, sustain: 0.0, release: 15ms, cutoff: 3khz)
#a 1bar {
    lead [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let rms_short_synth = render_rms(short_synth, 0.5);
    let rms_held_synth = render_rms(held_synth, 0.5);
    assert!(
        rms_held_synth > rms_short_synth * 2.0,
        "Synth hold: 250ms should keep peak amplitude far longer than hold: 0ms (short={rms_short_synth}, held={rms_held_synth})"
    );
}

#[test]
fn test_continuous_voicing_ramp_lifts_later_chords_note_by_note() {
    let source = r#"
bpm: 120
root: C3
scale: #major
harmony [I:1bar  I:1bar  I:1bar  I:1bar]
keys = PolySynth(waveform: #tine_piano, cutoff: 5khz)
#verse 4bars {
    keys harmony
    keys.voicing 0.0 -> 0.5 over 4bars #lin
}
"#;
    let graph = compile_ok(source);

    let mut bar1_notes: Vec<i32> = Vec::new();
    let mut bar4_notes: Vec<i32> = Vec::new();
    for ev in &graph.events {
        if ev.target_id != "keys" {
            continue;
        }
        let target_vec = if ev.time_in_beats < 0.1 {
            Some(&mut bar1_notes)
        } else if (ev.time_in_beats - 12.0).abs() < 0.1 {
            Some(&mut bar4_notes)
        } else {
            None
        };
        let Some(dst) = target_vec else {
            continue;
        };
        if ev.event_type == EVENT_NOTE_ON
            && let Some(midi) = ev
                .params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
        {
            dst.push(midi.round() as i32);
        } else if ev.event_type == "play_chord"
            && let Some(arr) = ev.params.get("notes").and_then(serde_json::Value::as_array)
        {
            for item in arr {
                if let Some(midi) = item.as_f64() {
                    dst.push(midi.round() as i32);
                }
            }
        }
    }
    bar1_notes.sort_unstable();
    bar4_notes.sort_unstable();
    assert_eq!(bar1_notes.len(), 3);
    assert_eq!(bar4_notes.len(), 3);
    let avg1: f64 = bar1_notes.iter().map(|&n| f64::from(n)).sum::<f64>() / 3.0;
    let avg4: f64 = bar4_notes.iter().map(|&n| f64::from(n)).sum::<f64>() / 3.0;
    assert!(
        avg4 > avg1 + 8.0,
        "expected bar 4 chord voicing to climb substantially over bar 1: bar1={bar1_notes:?} bar4={bar4_notes:?}"
    );
}

#[test]
fn test_multi_octave_harp_strum_slop_and_comp_compile_and_render_audibly() {
    let source = r#"
bpm: 120
root: C3
scale: #minor
seed: 7
harmony [i:1bar  bVI:1bar]
harp_keys = PolySynth(waveform: #pluck, cutoff: 6khz)
comp_keys = PolySynth(waveform: #tine_piano, cutoff: 4khz)
slop_keys = PolySynth(waveform: #tine_piano, cutoff: 4khz)
#a 2bars {
    harp_keys.harp(harmony, spread: 24ms, octaves: 3, direction: #updown, bass: true)
    comp_keys.comp(harmony, #bossa, voicing: 0.25, slop: 16ms, bass: true)
    slop_keys harmony
    slop_keys.slop(22ms)
}
"#;
    let graph = compile_ok(source);

    let harp_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "harp_keys" && e.event_type == EVENT_NOTE_ON)
        .count();
    let comp_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "comp_keys" && e.event_type == EVENT_NOTE_ON)
        .count();
    let slop_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "slop_keys" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 1.0
        })
        .map(|e| e.time_in_beats)
        .collect();

    assert!(
        harp_count >= 30,
        "3-octave updown harp should emit full ascending+descending bounce (>= 30 notes across 2 chords), got {harp_count}"
    );
    assert!(
        comp_count >= 30,
        "2-bar bossa comp with bass split should emit >= 30 notes, got {comp_count}"
    );
    assert!(
        slop_times.contains(&0.0),
        "one finger must stay anchored on beat 0: {slop_times:?}"
    );
    assert!(
        slop_times.iter().any(|&t| t > 0.0 && t <= 0.06),
        "other fingers must spread within slop bound: {slop_times:?}"
    );

    let rms = render_rms(source, 1.0);
    assert!(rms > 0.01, "expected audible render, got RMS {rms}");
}

#[test]
fn test_fx_pin_mode_preserves_or_replaces_trailing_fx_chain() {
    let source = r#"
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 2khz)
    .chorus(mix: 0.4)
    .reverb(mix: 0.3)

#intro 2bars {
    lead [Cm9:1bar  Fm9:1bar]
}
"#;
    let pinned = match swap_track_instrument_with_pin_in_source(
        source,
        "lead",
        "Fm(algo: 3, index: 2.0)",
        FxPinMode::PreserveFxChain,
    ) {
        Ok(res) => res,
        Err(err) => panic!("pinned swap failed: {err}"),
    };
    assert!(pinned.new_source.contains("Fm(algo: 3, index: 2.0)"));
    assert!(pinned.new_source.contains(".chorus(mix: 0.4)"));
    assert!(pinned.new_source.contains(".reverb(mix: 0.3)"));
    assert!(pinned.new_source.contains("lead [Cm9:1bar  Fm9:1bar]"));

    let unpinned = match swap_track_instrument_with_pin_in_source(
        source,
        "lead",
        "Fm(algo: 3, index: 2.0)",
        FxPinMode::ReplaceFullChain,
    ) {
        Ok(res) => res,
        Err(err) => panic!("unpinned swap failed: {err}"),
    };
    assert!(unpinned.new_source.contains("Fm(algo: 3, index: 2.0)"));
    assert!(!unpinned.new_source.contains(".chorus(mix: 0.4)"));
    assert!(unpinned.new_source.contains("lead [Cm9:1bar  Fm9:1bar]"));

    let semi_src = "lead = Saw().reverb(mix: 0.3); bass = Saw()\n";
    let semi_res = match swap_track_instrument_with_pin_in_source(
        semi_src,
        "lead",
        "Fm()",
        FxPinMode::ReplaceFullChain,
    ) {
        Ok(res) => res,
        Err(err) => panic!("semicolon swap failed: {err}"),
    };
    assert_eq!(semi_res.new_source, "lead = Fm(); bass = Saw()\n");

    let pipe_src = "lead = Saw().chorus(mix: 0.4) > master_bus\n";
    let pipe_res = match swap_track_instrument_with_pin_in_source(
        pipe_src,
        "lead",
        "Fm()",
        FxPinMode::ReplaceFullChain,
    ) {
        Ok(res) => res,
        Err(err) => panic!("pipe swap failed: {err}"),
    };
    assert_eq!(pipe_res.new_source, "lead = Fm() > master_bus\n");
}

#[test]
fn test_synth_zero_decay_hold_stays_audible_and_filter_hold_inherits_amp_adsr() {
    let zero_decay_held = r#"
bpm: 120
lead = Synth(attack: 1ms, hold: 250ms, decay: 0ms, sustain: 0.0, release: 15ms, cutoff: 3khz)
#a 1bar {
    lead [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let rms_zero_decay = render_rms(zero_decay_held, 0.5);
    assert!(
        rms_zero_decay > 0.02,
        "Synth with decay: 0ms and hold: 250ms must stay audible during Hold, got RMS {rms_zero_decay}"
    );

    let base_poly = r#"
bpm: 120
keys = PolySynth(waveform: #saw, attack: 1ms, decay: 80ms, sustain: 0.0, release: 15ms, cutoff: 300hz, filter_env_amount: 36)
#a 1bar {
    keys [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let zero_fhold_poly = r#"
bpm: 120
keys = PolySynth(waveform: #saw, attack: 1ms, decay: 80ms, sustain: 0.0, release: 15ms, cutoff: 300hz, filter_env_amount: 36, filter_hold: 0ms)
#a 1bar {
    keys [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let rms_base = render_rms(base_poly, 0.4);
    let rms_fhold = render_rms(zero_fhold_poly, 0.4);
    assert!(
        (rms_base - rms_fhold).abs() < 0.01,
        "filter_hold: 0ms must inherit amp ADSR instead of detaching to defaults (base={rms_base}, fhold={rms_fhold})"
    );

    let adsr_obj = r#"
bpm: 120
keys = PolySynth(waveform: #saw, adsr: { attack: 1ms, hold: 250ms, decay: 15ms, sustain: 0.0, release: 15ms }, cutoff: 4khz)
#a 1bar {
    keys [C4:4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    assert!(render_rms(adsr_obj, 0.5) > 0.02);
}

#[test]
fn test_broken_harp_voicing_bass_false_and_chord_span_durations() {
    let broken_src = r#"
bpm: 120
root: C4
scale: #major
keys = PolySynth(waveform: #tine_piano, cutoff: 5khz)
#a 1bar {
    keys.comp([Cmaj], #broken, voicing: 0.25, bass: true, dur: 1bar)
}
"#;
    let graph = compile_ok(broken_src);
    let beat0_notes: Vec<i32> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "keys" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 0.05
        })
        .filter_map(|e| e.params.get(PARAM_NOTE)?.as_f64())
        .map(|n| n.round() as i32)
        .collect();
    let offbeat_notes: Vec<i32> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "keys"
                && e.event_type == EVENT_NOTE_ON
                && (e.time_in_beats - 0.5).abs() < 0.05
        })
        .filter_map(|e| e.params.get(PARAM_NOTE)?.as_f64())
        .map(|n| n.round() as i32)
        .collect();
    let max_beat0 = beat0_notes
        .iter()
        .copied()
        .max()
        .expect("BrokenHarp beat 0 must emit voiced pitches");
    assert_eq!(
        offbeat_notes,
        vec![max_beat0],
        "BrokenHarp offbeat tier-1 hit must be single highest voiced pitch with no bass split"
    );

    let no_bass_src = r#"
bpm: 120
keys = PolySynth(waveform: #tine_piano)
#a 1bar {
    keys.strum([C4maj], spread: 0ms, bass: false, bass_voicing: -1.0, dur: 1bar)
}
"#;
    let no_bass_graph = compile_ok(no_bass_src);
    let no_bass_count = no_bass_graph
        .events
        .iter()
        .filter(|e| e.target_id == "keys" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert_eq!(
        no_bass_count, 3,
        "explicit bass: false must suppress bass_voicing"
    );

    let dur_and_cluster_src = r#"
bpm: 120
chords = [Cm9:2bars Fm9:1bar G7:1bar]
a = PolySynth(waveform: #tine_piano)
b = PolySynth(waveform: #tine_piano)
c = PolySynth(waveform: #tine_piano)
#main 4bars {
    a.strum(chords, spread: 0ms)
    b.strum([<C4 E4 G4> <F4 A4 C5>], spread: 0ms)
    c.comp(chords, #bossa)
}
"#;
    let dc_graph = compile_ok(dur_and_cluster_src);
    let mut a_starts: Vec<i32> = dc_graph
        .events
        .iter()
        .filter(|e| e.target_id == "a" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats.round() as i32)
        .collect();
    a_starts.sort_unstable();
    a_starts.dedup();
    assert_eq!(
        a_starts,
        vec![0, 8, 12],
        "expected :2bars/:1bar/:1bar starts"
    );

    let b_count = dc_graph
        .events
        .iter()
        .filter(|e| e.target_id == "b" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert_eq!(
        b_count, 6,
        "expected both <...> chord clusters to emit all 6 notes"
    );

    let c_count = dc_graph
        .events
        .iter()
        .filter(|e| e.target_id == "c" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert!(
        c_count > 10,
        "expected variable chord array + #bossa to route to chord comping"
    );
}

#[test]
fn test_multi_segment_voicing_scalar_slop_reads_harmony_and_strict_diag() {
    let sweep_src = r#"
bpm: 120
root: C3
scale: #major
harmony [I:1bar  I:1bar  I:1bar  I:1bar]
keys = PolySynth(waveform: #tine_piano)
#s 4bars {
    keys harmony
    keys.voicing 0.0 -> 0.5 over 2bars #lin -> 0.0 over 2bars #lin
}
"#;
    let graph = compile_ok(sweep_src);
    let chord_avg_at = |beat: f64| -> f64 {
        let pitches: Vec<f64> = graph
            .events
            .iter()
            .filter(|e| e.target_id == "keys" && (e.time_in_beats - beat).abs() < 0.05)
            .flat_map(|e| {
                e.params
                    .get("notes")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_f64)
            })
            .collect();
        assert_eq!(pitches.len(), 3, "expected 3 chord pitches at beat {beat}");
        pitches.iter().sum::<f64>() / 3.0
    };
    let avg_bar1 = chord_avg_at(0.0);
    let avg_bar3 = chord_avg_at(8.0);
    let avg_bar4 = chord_avg_at(12.0);
    assert!(
        avg_bar3 > avg_bar1 + 8.0 && avg_bar4 < avg_bar3,
        "multi-segment voicing ramp should peak at bar 3 and return on bar 4: b1={avg_bar1}, b3={avg_bar3}, b4={avg_bar4}"
    );

    let slop_src = r#"
bpm: 120
root: C3
scale: #minor
harmony [i:1bar]
scalar_keys = PolySynth(waveform: #saw)
step_keys = PolySynth(waveform: #saw)
harm_keys = PolySynth(waveform: #saw)
#a 1bar {
    scalar_keys.slop(0.5)
    scalar_keys [C4 _ _ _]
    step_keys [C4 D4 E4 F4].slop(20ms)
    harm_keys harmony
    harm_keys.slop(22ms)
}
"#;
    let slop_graph = compile_ok(slop_src);
    let has_scalar_slop_auto = slop_graph.events.iter().any(|e| {
        e.target_id == "scalar_keys"
            && e.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("slop")
    }) || slop_graph
        .nodes
        .get("scalar_keys")
        .and_then(|n| n.params.get("slop"))
        .and_then(serde_json::Value::as_f64)
        .is_some_and(|v| (v - 0.5).abs() < 1.0e-4);
    assert!(
        has_scalar_slop_auto,
        "scalar PolySynth.slop(0.5) must not be hijacked as timing slop"
    );
    assert!(
        slop_graph
            .events
            .iter()
            .filter(|e| e.target_id == "step_keys" && e.event_type == EVENT_NOTE_ON)
            .all(|e| !e.params.contains_key("slop")),
        "step lock 'slop' must not leak into note_on DSP params"
    );
    assert!(
        slop_graph
            .events
            .iter()
            .filter(|e| e.target_id == "harm_keys" && e.event_type == EVENT_NOTE_ON)
            .all(|e| e.params.get("reads_harmony") == Some(&serde_json::Value::Bool(true))),
        "eval_seq_slop must preserve reads_harmony when expanding play_chord"
    );

    let bad_src = "bpm: 120\n#a 2bars {\n    typo_track.voicing -> 0.5 over 2bars\n}\n";
    let bad_compiled = compile(bad_src);
    assert!(
        bad_compiled
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("typo_track")),
        "expected strict diagnostic for unknown track in .voicing sweep"
    );
}
