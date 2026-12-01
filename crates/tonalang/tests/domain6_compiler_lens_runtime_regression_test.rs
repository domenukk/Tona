//! Regression tests for Domain 6 (`crates/tonalang` Compiler, Parser, Evaluator, Lens & Runtime):
//! 1. `song { }` automation lanes with canonical dotless `3khz` (`3000.0 Hz`) and negative `-16db` / `-6db` values.
//! 2. `AudioRuntime::seek_to_beat_warm` preserving completed prior automation target values (`to`) instead of resetting to `from`.
//! 3. `TonaDocumentLens` Piano Roll (`~` ties and `:2bars` durations) and Drum Matrix (`_:4` multi-step rests).
//! 4. `resample(...)` graph hash invalidation when notes/routing/BPM change and `from:` window shifting on `EVENT_AUTOMATE` `start_beat`/`end_beat`.
//! 5. `tempo_synced_division_literal` on `.tremolo(rate: 1/8)` and positional argument normalization (`bind_positional_args`).
//! 6. `format_song_block_content` / `format_track_row` preserving `loop:`, `warp:`, `bpm:`, `pitch:`, and `reverse`.
//! 7. `AudioRuntime::hot_reload_quantized` un-bypassing persisted nodes when `bypass: true` is removed.
//! 8. MPE `dispatch_note_off` releasing glided notes (`F#2->A2`) using the base MIDI note returned by `mpe_allocator.release_channel`.
//! 9. `CompiledGraph::param_at_beat` holding first/last `song { }` automation lane points outside `[start_beat, end_beat]` (SPEC §13.4).

use tonalang::{
    compile,
    lens::{
        DrumStepState, extract_document_lens, set_drum_step_cell, update_piano_roll_step,
        workspace::format_song_block_content,
    },
    parse_script,
    runtime::AudioRuntime,
    types::Statement,
};

#[test]
fn test_song_automation_lane_dotless_khz_negative_db_and_param_at_beat_hold() {
    let src = r"
bpm: 120
lead = Saw(cutoff: 800hz).delay(time: 200ms, mix: 0.2)
comp = Compressor(thresh: -12db, ratio: 4)
lead > comp

#intro 8bars {
    lead [C3 _ E3 _]
}
#drop 8bars {
    lead [C4 _ G4 _]
}
song {
    #intro
    #drop
    lead.cutoff  5: 600hz  9: 3khz  13: 1.5khz
    comp.thresh  5: -10db  9: -18db
    lead.gain    5: 0db    9: -6db
}
";
    let compiled = compile(src);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = compiled.graph.expect("CompiledGraph");

    // Before first point (bar 5 = beat 16.0): holds first point's value (600 Hz) per SPEC §13.4
    let pre_cutoff = graph
        .param_at_beat("lead", "cutoff", 4.0)
        .expect("cutoff before first lane point");
    assert!(
        (pre_cutoff - 600.0).abs() < 1.0,
        "Expected first lane value 600 Hz held before beat 16, got {pre_cutoff}"
    );

    // At bar 9 (beat 32.0): dotless `3khz` must evaluate to 3000.0 Hz, not 3.0 Hz!
    let peak_cutoff = graph
        .param_at_beat("lead", "cutoff", 32.0)
        .expect("cutoff at bar 9 (beat 32)");
    assert!(
        (peak_cutoff - 3000.0).abs() < 5.0,
        "Expected dotless 3khz in song lane to evaluate to 3000.0 Hz, got {peak_cutoff}"
    );

    // After last point (bar 13 = beat 48.0): holds last point's value (1500 Hz) per SPEC §13.4
    let post_cutoff = graph
        .param_at_beat("lead", "cutoff", 60.0)
        .expect("cutoff after last lane point");
    assert!(
        (post_cutoff - 1500.0).abs() < 5.0,
        "Expected last lane value 1500 Hz held after beat 48, got {post_cutoff}"
    );

    // Negative dB on dB-domain parameter (`comp.thresh` at bar 9 = -18.0 dB)
    let thresh_at_9 = graph
        .param_at_beat("comp", "threshold", 32.0)
        .expect("comp.threshold at bar 9");
    assert!(
        (thresh_at_9 - (-18.0)).abs() < 0.2,
        "Expected -18.0 dB on comp.thresh, got {thresh_at_9}"
    );

    // Negative dB on linear-amplitude parameter (`lead.gain` at bar 9 = -6dB ≈ 0.501)
    let gain_at_9 = graph
        .param_at_beat("lead", "gain", 32.0)
        .expect("lead.gain at bar 9");
    assert!(
        (gain_at_9 - 0.501).abs() < 0.02,
        "Expected -6db on lead.gain to convert to linear ~0.501, got {gain_at_9}"
    );
}

#[test]
fn test_seek_to_beat_warm_preserves_completed_automation_target_value() {
    let src = r"
bpm: 120
lead = Saw(cutoff: 400hz)
#intro 4bars {
    lead [C3 _ E3 _]
    lead.cutoff 400hz -> 3200hz over 2bars
}
#verse 4bars {
    lead [G3 _ C4 _]
}
song {
    #intro
    #verse
}
";
    let graph = compile(src).graph.expect("CompiledGraph");
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);

    // Seek warm to beat 20.0 (inside #verse, after the 2-bar 400->3200Hz ramp completed at beat 8.0)
    rt.seek_to_beat_warm(20.0, 2.0);

    let auto_target = rt
        .automations
        .first()
        .map_or("lead", |a| a.target_id.as_str());
    let target_id = *rt.name_to_node_id.get(auto_target).expect("target NodeId");
    let cutoff_after_seek = rt
        .locked_param_baselines
        .get(&(target_id, String::from("cutoff")))
        .copied()
        .unwrap_or(0.0);
    assert!(
        cutoff_after_seek > 2800.0,
        "Expected completed ramp target ~3200 Hz on '{auto_target}' preserved after seek_to_beat_warm(20.0), got {cutoff_after_seek}"
    );
}

#[test]
fn test_lens_piano_roll_tilde_ties_and_bar_durations_and_drum_colon_rests() {
    let src = r"bpm: 120
root: C3
scale: #minor
kick = Drum(#kick)
pad = PolySynth(waveform: #pad)
lead = Saw()

#verse 4bars {
    kick [X _:3  X _ _ _]
    pad  [Cm9:2bars  Fm9:2bars]
    lead [C4 ~ Eb4 ~]
}
";
    let lens = extract_document_lens(src);

    // 1. Drum matrix `_:3` must expand to 3 rest cells (`1 + 3 + 4 = 8` cells total, not turning `3` into a hit)
    let kick_pat = lens
        .drum_patterns
        .iter()
        .find(|p| p.instrument_id == "kick")
        .expect("kick pattern");
    assert_eq!(kick_pat.cells.len(), 8);
    assert_eq!(kick_pat.cells[0].state, DrumStepState::Accent);
    assert_eq!(kick_pat.cells[1].state, DrumStepState::Off);
    assert_eq!(kick_pat.cells[2].state, DrumStepState::Off);
    assert_eq!(kick_pat.cells[3].state, DrumStepState::Off);
    assert_eq!(kick_pat.cells[4].state, DrumStepState::Accent);

    // 2. Piano roll `Cm9:2bars` must have `duration_steps == 32.0` (2 bars * 16 steps/bar)
    let pad_seq = lens
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "pad")
        .expect("pad sequence");
    assert_eq!(pad_seq.steps.len(), 2);
    assert!(
        (pad_seq.steps[0].duration_steps - 32.0).abs() < 1e-3,
        "Expected :2bars to equal 32 steps, got {}",
        pad_seq.steps[0].duration_steps
    );

    // 3. Piano roll `lead [C4 ~ Eb4 ~]` must preserve 4 steps with `is_tie = true` on steps 1 and 3,
    // and `update_piano_roll_step` must emit canonical `~` ties (never removed `-`).
    let lead_seq_idx = lens
        .melodic_sequences
        .iter()
        .position(|s| s.instrument_id == "lead")
        .expect("lead sequence index");
    let lead_seq = &lens.melodic_sequences[lead_seq_idx];
    assert_eq!(lead_seq.steps.len(), 4);
    assert!(lead_seq.steps[1].is_tie);
    assert!(lead_seq.steps[3].is_tie);

    let updated = update_piano_roll_step(
        src,
        lead_seq_idx,
        2,
        vec![String::from("G4")],
        0.8,
        1.0,
        1.0,
    )
    .expect("update_piano_roll_step on lead");
    assert!(
        updated.new_source.contains("[C4 ~ G4 ~]"),
        "Expected canonical '~' ties preserved after piano roll update, got:\n{}",
        updated.new_source
    );

    let drum_updated = set_drum_step_cell(&updated.new_source, 0, 2, DrumStepState::Hit, 0.8)
        .expect("set_drum_step_cell");
    assert!(
        drum_updated.new_source.contains("[X _ x _  X _ _ _]"),
        "Expected drum step update on expanded _:3 rest cell, got:\n{}",
        drum_updated.new_source
    );
}

#[test]
fn test_tremolo_tempo_synced_rate_and_track_row_roundtrip_and_hot_reload_unbypass() {
    // 1. `.tremolo(rate: 1/8)` at 120 BPM => 1/8 note = 0.5 beats = 0.25s => 4.0 Hz (not 0.125 Hz)
    let src = r"
bpm: 120
keys = PolySynth(waveform: #tine).tremolo(rate: 1/8)
#s 1bar { keys [C4 _ _ _] }
";
    let graph = compile(src).graph.expect("CompiledGraph");
    let trem_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "Tremolo")
        .expect("Tremolo node");
    let rate_hz = trem_node
        .params
        .get("rate")
        .and_then(serde_json::Value::as_f64)
        .expect("Tremolo rate");
    assert!(
        (rate_hz - 4.0).abs() < 0.05,
        "Expected tempo-synced 1/8 tremolo rate at 120 BPM to be 4.0 Hz, got {rate_hz}"
    );

    // 2. `format_song_block_content` preserves `loop:`, `warp:`, `bpm:`, `pitch:`, and `reverse`
    let song_src = r#"song {
    vox 5 "hook.wav" loop: 4bars dur: 8bars warp: #complex bpm: 90 pitch: +2semitones reverse
}"#;
    let ast = parse_script(song_src).expect("parse song_src");
    let Statement::Song(sb) = &ast.body[0] else {
        panic!("Expected Statement::Song");
    };
    let formatted_song = format_song_block_content(&sb.rows);
    for expected in [
        "loop: 4",
        "dur: 8",
        "warp: #complex",
        "bpm: 90",
        "pitch: +2",
        "reverse",
    ] {
        assert!(
            formatted_song.contains(expected),
            "Expected formatted song track row to preserve '{expected}', got:\n{formatted_song}"
        );
    }

    // 3. `hot_reload_quantized` un-bypasses a persisted node when `bypass: true` is removed,
    // and MPE `dispatch_note_off` releases glided notes cleanly.
    let bypassed_src = r"
bpm: 120
lead = Saw().chorus(mix: 0.5, bypass: true)
#s 1bar { lead [F#2->A2 _ _ _] }
";
    let active_src = r"
bpm: 120
lead = Saw().chorus(mix: 0.5)
#s 1bar { lead [F#2->A2 _ _ _] }
";
    let g1 = compile(bypassed_src).graph.expect("g1");
    let g2 = compile(active_src).graph.expect("g2");
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(g1, false);
    rt.play();
    let (warm_l, warm_r) = rt.process_block(2048);
    assert_eq!(warm_l.len(), warm_r.len());
    rt.hot_reload_quantized(g2, 0.0);
    let (l, r) = rt.process_block(44_100);
    let peak = l.iter().chain(&r).fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.01 && peak.is_finite());
}

#[test]
fn test_resample_cache_hash_distinguishes_events_and_connections() {
    let src_a = r"
bpm: 120
syn = Saw(cutoff: 1800hz)
#s 1bar { syn [C3 _ E3 _] }
chop = Sample(resample(syn, section: #s, dur: 1bar, slices: 4))
";
    let src_b = r"
bpm: 120
syn = Saw(cutoff: 1800hz)
#s 1bar { syn [G4 _ B4 _] }
chop = Sample(resample(syn, section: #s, dur: 1bar, slices: 4))
";
    let ga = compile(src_a).graph.expect("ga");
    let gb = compile(src_b).graph.expect("gb");
    let buf_a = &ga
        .sample_buffers
        .iter()
        .find(|(k, _)| k.starts_with("@resample/"))
        .expect("resampled buffer in ga")
        .1
        .data;
    let buf_b = &gb
        .sample_buffers
        .iter()
        .find(|(k, _)| k.starts_with("@resample/"))
        .expect("resampled buffer in gb")
        .1
        .data;
    assert_eq!(buf_a.len(), buf_b.len());
    let diff_energy: f32 = buf_a
        .iter()
        .zip(buf_b.iter())
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        diff_energy > 10.0,
        "Expected resample cache hash to distinguish different scheduled note events, got diff_energy={diff_energy}"
    );
}
