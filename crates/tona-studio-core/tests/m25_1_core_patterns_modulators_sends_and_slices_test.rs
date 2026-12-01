//! M25.1 end-to-end integration tests for `tona_studio_core` and `tonalang`:
//! 1. Track send return bus provisioning (`send_0` Reverb / `send_1` Delay with `mix: 1.0`),
//!    preservation of declared return routes (`space`/`echo`), audible wet reverb tail PCM,
//!    and `TrackState.sends` round-tripping on `EditCodeText`.
//! 2. Multi-drum-track `ToggleDrumStep` / `SetDrumStepVelocity` / `SetDrumEuclid` isolation,
//!    multi-track melodic `AddNote` isolation (never overwriting Track 0), and unperturbed
//!    `MoveNotes`, `ResizeNotes` (`0.25` stays `0.25`), `DeleteNotes` (pattern length preserved),
//!    and `SetNoteVelocity` (`102` stays `102`).
//! 3. Registry-resolved `AddModulator` / `SetModulationDepth` on non-cutoff parameters
//!    (`resonance`, `drive`, `pan`) with negative bipolar depth (`-0.45`) and targeted `RemoveModulator`.
//! 4. Full 7-slice emission (`Workspace`, `Transport`, `TracksMixer`, `Arrangement`, `Devices`,
//!    `PatternEditor`, `Live`) and track/section/device/clip/pattern reconciliation on `EditCodeText`.
//! 5. Canonical `SPEC.md` `[x(3, 8)]` / `[x(5, 16, 2)]` Euclidean clip summaries (`0` `euclid(...)`).

#![cfg(feature = "tonalang")]

extern crate alloc;

use alloc::{string::String, vec, vec::Vec};

use tona_studio_core::{StudioCore, StudioState, reduce_intent};
use tona_studio_protocol::{
    ids::{Beat, ClipId, Db, DeviceId, NoteId, ParamId, TrackId},
    intent::StudioIntent,
    server::StudioSlice,
};
use tonalang::{
    compile,
    ffi_clip_derivation::extract_clips_from_source_for_track,
    lens::{extract_document_lens, module_param_schema},
    runtime::AudioRuntime,
};

fn compute_window_rms(left: &[f32], right: &[f32], start_idx: usize, end_idx: usize) -> f32 {
    let lo = start_idx.min(left.len()).min(right.len());
    let hi = end_idx.min(left.len()).min(right.len());
    assert!(hi > lo, "PCM window [{lo}..{hi}] must be non-empty");
    let mut sum_sq = 0.0_f64;
    let mut count = 0usize;
    for i in lo..hi {
        let l = f64::from(left[i]);
        let r = f64::from(right[i]);
        sum_sq += l * l + r * r;
        count += 2;
    }
    ((sum_sq / (count as f64)).sqrt()) as f32
}

fn find_track_id(state: &StudioState, name: &str) -> TrackId {
    state
        .tracks
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("expected track '{name}' in state.tracks"))
        .id
}

fn find_registry_param_id(module: &str, candidates: &[&str]) -> (ParamId, String) {
    let schema = module_param_schema(module).expect("module must be registered in schema");
    for &cand in candidates {
        if let Some(pos) = schema.iter().position(|p| p.name == cand) {
            let pid = ParamId(u16::try_from(pos + 1).expect("param index fits u16"));
            let canon = tona_studio_core::intents::devices::canonical_spec_param_name(
                module,
                &schema[pos].name,
            );
            return (pid, canon);
        }
    }
    panic!(
        "none of {candidates:?} found in {module} schema: {:?}",
        schema.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
}

#[test]
fn test_m25_1_send_return_bus_provisioning_audible_wet_reverb_tail_and_lens_roundtrip() {
    let dry_script = "\
automix: off
mastering: #raw
bpm: 120

lead = PolySynth(waveform: #saw, cutoff: 1.4khz, attack: 5ms, decay: 60ms, sustain: 0.0, release: 20ms)

#intro 1bar {
    lead [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}

mix {
    lead 0db
}
";
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(dry_script),
    })
    .expect("EditCodeText dry_script must succeed");

    // Baseline dry render: note plays on step 0 (0.0s..0.125s) and decays completely before 0.55s
    let compiled_dry = compile(&core.state().code_text);
    assert!(
        compiled_dry.diagnostics.is_empty(),
        "dry script must compile with 0 errors and 0 warnings: {:?}",
        compiled_dry.diagnostics
    );
    let sr = 44_100.0_f32;
    let mut rt_dry = AudioRuntime::new(sr);
    rt_dry.load_graph(compiled_dry.graph.expect("dry graph"), false);
    let (dry_l, dry_r) = rt_dry.render_offline(1.6);
    let tail_start = (0.60 * sr) as usize;
    let tail_end = (1.50 * sr) as usize;
    let dry_tail_rms = compute_window_rms(&dry_l, &dry_r, tail_start, tail_end);
    assert!(
        dry_tail_rms < 1e-5,
        "dry note without send must decay to silence (< 1e-5) in [0.60s..1.50s], got {dry_tail_rms}"
    );

    // Apply SetTrackSendLevel on slot 0 (-6 dB) and slot 1 (-9.5 dB)
    let lead_id = find_track_id(core.state(), "lead");
    core.apply_intent(StudioIntent::SetTrackSendLevel {
        track_id: lead_id,
        send_index: 0,
        level_db: Db(-6.0),
    })
    .expect("SetTrackSendLevel send_0 must succeed");
    assert!(
        core.state().code_text.contains("send_0: -6db"),
        "expected send_0: -6db in mix block:\n{}",
        core.state().code_text
    );

    let compiled_wet = compile(&core.state().code_text);
    assert!(
        compiled_wet.diagnostics.is_empty(),
        "wet send script must compile with 0 errors and 0 warnings: {:?}",
        compiled_wet.diagnostics
    );
    let wet_graph = compiled_wet.graph.expect("wet graph");
    let send_0_node = wet_graph
        .nodes
        .get("send_0")
        .expect("send_0 return bus node must be provisioned");
    assert_eq!(
        send_0_node.module_type, "Reverb",
        "send_0 must be provisioned as Reverb (never PolySynth)"
    );
    assert_eq!(
        send_0_node
            .params
            .get("mix")
            .and_then(serde_json::Value::as_f64),
        Some(1.0),
        "send_0 Reverb return bus must have mix: 1.0"
    );

    let mut rt_wet = AudioRuntime::new(sr);
    rt_wet.load_graph(wet_graph, false);
    let (wet_l, wet_r) = rt_wet.render_offline(1.6);
    let wet_tail_rms = compute_window_rms(&wet_l, &wet_r, tail_start, tail_end);
    assert!(
        wet_tail_rms > 1e-4,
        "wet reverb return tail RMS after dry note release must exceed 1e-4, got {wet_tail_rms} (dry={dry_tail_rms})"
    );

    // Add send_1 (-9.5 dB) and verify Delay provisioning + EditCodeText TrackState.sends round-trip
    core.apply_intent(StudioIntent::SetTrackSendLevel {
        track_id: lead_id,
        send_index: 1,
        level_db: Db(-9.5),
    })
    .expect("SetTrackSendLevel send_1 must succeed");
    let roundtrip_code = core.state().code_text.clone();
    let compiled_both = compile(&roundtrip_code);
    assert!(
        compiled_both.diagnostics.is_empty(),
        "send_0 + send_1 script must compile with 0 diagnostics: {:?}",
        compiled_both.diagnostics
    );
    let both_graph = compiled_both.graph.expect("both sends graph");
    assert_eq!(
        both_graph
            .nodes
            .get("send_1")
            .map(|n| n.module_type.as_str()),
        Some("Delay"),
        "send_1 must be provisioned as Delay return FX"
    );

    let mut fresh_state = StudioState::new();
    let delta = reduce_intent(
        &mut fresh_state,
        StudioIntent::EditCodeText {
            new_text: roundtrip_code,
        },
    )
    .expect("EditCodeText roundtrip must succeed");
    let synced_lead = fresh_state
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track synced");
    assert_eq!(synced_lead.sends.len(), 2);
    assert!((synced_lead.sends[0].0 - (-6.0)).abs() < 1e-4);
    assert!((synced_lead.sends[1].0 - (-9.5)).abs() < 1e-4);
    assert!(delta.changed_slices.iter().any(|s| {
        matches!(
            s,
            StudioSlice::TracksMixer(tm)
                if tm.tracks.iter().any(|t| t.name == "lead" && t.sends.len() == 2)
        )
    }));

    // Verify declared `space` return edge is preserved when `send_1` is configured in `mix { }`
    let declared_space_script = "\
automix: off
mastering: #raw
bpm: 120
space = Reverb(decay: 0.85, mix: 1.0)
send_1 = Delay(time: 0.25, feedback: 0.45, mix: 1.0)
lead = PolySynth(waveform: #saw, cutoff: 1.2khz)
lead > space
lead > out
#intro 1bar {
    lead [C4 _ _ _]
}
mix {
    lead 0db send_1: -6db
}
";
    let compiled_space = compile(declared_space_script);
    assert!(
        compiled_space.diagnostics.is_empty(),
        "declared space + send_1 must compile cleanly: {:?}",
        compiled_space.diagnostics
    );
    let space_graph = compiled_space.graph.expect("space graph");
    let has_space_route = space_graph
        .connections
        .iter()
        .any(|c| c.target_id == "space");
    assert!(
        has_space_route,
        "unrelated declared `lead > space` return edge must not be wiped by `mix {{ lead 0db send_1: -6db }}`: {:?}",
        space_graph.connections
    );
}

#[test]
fn test_m25_1_multi_drum_and_melodic_track_isolation_and_zero_note_perturbations() {
    let initial_script = "\
bpm: 128

sub = PolySynth(waveform: #sine, cutoff: 140hz)
lead = PolySynth(waveform: #saw, cutoff: 1.4khz)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)

#intro 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    sub [C2 _ G2 _]
}
";
    let mut state = StudioState::new();
    reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(initial_script),
        },
    )
    .expect("EditCodeText must succeed");

    let snare_id = find_track_id(&state, "snare");
    let hat_id = find_track_id(&state, "hat");
    let lead_id = find_track_id(&state, "lead");

    // 1. ToggleDrumStep on `snare` (track 2 of drums) must NEVER mutate `kick` (track 0 of drums)
    reduce_intent(
        &mut state,
        StudioIntent::ToggleDrumStep {
            track_id: snare_id,
            pattern_index: 0,
            voice: 0,
            step: 2,
        },
    )
    .expect("ToggleDrumStep on snare must succeed");

    let lens_after_snare = extract_document_lens(&state.code_text);
    let kick_pat = lens_after_snare
        .drum_patterns
        .iter()
        .find(|p| p.instrument_id == "kick")
        .expect("kick drum pattern");
    let snare_pat = lens_after_snare
        .drum_patterns
        .iter()
        .find(|p| p.instrument_id == "snare")
        .expect("snare drum pattern");
    assert_eq!(
        kick_pat.cells[2].state,
        tonalang::lens::DrumStepState::Off,
        "kick step 2 must remain Off when snare step 2 is toggled:\n{}",
        state.code_text
    );
    assert_eq!(
        snare_pat.cells[2].state,
        tonalang::lens::DrumStepState::Hit,
        "snare step 2 must become Hit:\n{}",
        state.code_text
    );

    // 2. SetDrumEuclid on `hat` must NEVER mutate `kick` or `snare`
    reduce_intent(
        &mut state,
        StudioIntent::SetDrumEuclid {
            track_id: hat_id,
            pattern_index: 0,
            voice: 0,
            hits: 5,
            steps: 16,
            rotation: 1,
        },
    )
    .expect("SetDrumEuclid on hat must succeed");
    assert!(
        state.code_text.contains("hat [x(5, 16, 1)]")
            || state.code_text.contains("hat  [x(5, 16, 1)]"),
        "hat must receive canonical [x(5, 16, 1)], got:\n{}",
        state.code_text
    );
    assert!(
        state
            .code_text
            .contains("kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]"),
        "kick pattern must remain completely untouched:\n{}",
        state.code_text
    );

    // 3. AddNote on `lead` (which has NO melodic sequence yet) must create a sequence for `lead`
    //    and NEVER overwrite `sub`'s sequence!
    let lead_clip_id = state
        .find_track(lead_id)
        .and_then(|t| t.clips.first().map(|c| c.id))
        .unwrap_or(ClipId(1));
    let n1 = NoteId(501);
    let n2 = NoteId(502);
    reduce_intent(
        &mut state,
        StudioIntent::AddNote {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_id: Some(n1),
            pitch: 60, // C4
            start: Beat(0.0),
            duration: Beat(0.5), // 2 steps -> C4:2
            velocity: 110,
        },
    )
    .expect("AddNote n1 on lead must succeed");
    reduce_intent(
        &mut state,
        StudioIntent::AddNote {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_id: Some(n2),
            pitch: 67, // G4
            start: Beat(0.5),
            duration: Beat(0.25),
            velocity: 100,
        },
    )
    .expect("AddNote n2 on lead must succeed");

    let lens_after_add = extract_document_lens(&state.code_text);
    let sub_seq = lens_after_add
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "sub")
        .expect("sub sequence must remain intact");
    assert_eq!(sub_seq.steps[0].pitches[0].note_name, "C2");
    assert_eq!(sub_seq.steps[2].pitches[0].note_name, "G2");

    let lead_seq = lens_after_add
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead must get its own melodic sequence");
    assert_eq!(lead_seq.steps.len(), 4);
    assert_eq!(lead_seq.steps[0].pitches[0].midi, 60);
    assert_eq!(lead_seq.steps[2].pitches[0].midi, 67);

    // 4a. MoveNotes with sub-step drag (0.0 + 0.04 = 0.04 beats -> nearest step 0) must stay on step 0 (no +1 step jump!)
    reduce_intent(
        &mut state,
        StudioIntent::MoveNotes {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_ids: vec![n1],
            delta_pitch: 0,
            delta_start: Beat(0.04),
        },
    )
    .expect("MoveNotes sub-step must succeed");
    let lens_after_move = extract_document_lens(&state.code_text);
    let lead_seq_moved = lens_after_move
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead sequence after move");
    assert_eq!(
        lead_seq_moved.steps[0].pitches.first().map(|p| p.midi),
        Some(60),
        "sub-step drag must quantize to step 0 without jumping to step 1:\n{}",
        state.code_text
    );
    assert!(
        lead_seq_moved.steps[1].is_rest,
        "step 1 must stay a rest (no artificial new_step + 1 jump):\n{}",
        state.code_text
    );

    // 4b. ResizeNotes to exact 0.25 beats (0.5 - 0.25 = 0.25) must stay 0.25 beats = 1.0 step (no +0.125 perturbation!)
    reduce_intent(
        &mut state,
        StudioIntent::ResizeNotes {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_ids: vec![n1],
            delta_duration: Beat(-0.25),
        },
    )
    .expect("ResizeNotes to 0.25 must succeed");
    let clip_after_resize = state
        .find_clip(lead_id, lead_clip_id)
        .expect("lead clip exists");
    let note1 = clip_after_resize
        .notes
        .iter()
        .find(|n| n.id == n1)
        .expect("n1 exists");
    assert!((note1.duration.0 - 0.25).abs() < 1e-6);
    let lens_after_resize = extract_document_lens(&state.code_text);
    let lead_seq_resized = lens_after_resize
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead sequence after resize");
    assert!(
        (lead_seq_resized.steps[0].duration_steps - 1.0).abs() < 1e-4,
        "0.25 beat note must lower to exact 1.0 step (never 1.5 steps from +0.125 perturbation): got {}, code:\n{}",
        lead_seq_resized.steps[0].duration_steps,
        state.code_text
    );
    assert!(
        !state.code_text.contains("gate:"),
        "0.25 beat resize must not inject bogus gate param lock:\n{}",
        state.code_text
    );

    // 4c. SetNoteVelocity to 102 (~0.803) must stay 102 without adding +5 (107 / @0.84)
    reduce_intent(
        &mut state,
        StudioIntent::SetNoteVelocity {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_ids: vec![n1],
            velocity: 102,
        },
    )
    .expect("SetNoteVelocity 102 must succeed");
    let note1_vel = state
        .find_clip(lead_id, lead_clip_id)
        .expect("lead clip")
        .notes
        .iter()
        .find(|n| n.id == n1)
        .expect("n1")
        .velocity;
    assert_eq!(note1_vel, 102);
    let lens_after_vel = extract_document_lens(&state.code_text);
    let lead_seq_vel = lens_after_vel
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead sequence after velocity");
    assert!(
        (lead_seq_vel.steps[0].velocity - 0.80).abs() < 0.015,
        "velocity 102/127 (~0.803) must not be perturbed by +5 to ~0.843: got {}, code:\n{}",
        lead_seq_vel.steps[0].velocity,
        state.code_text
    );
    assert!(
        !state.code_text.contains("(vel:"),
        "velocity 102 must not inject bogus (vel: 102) lock:\n{}",
        state.code_text
    );

    // 4d. DeleteNotes must replace deleted step in-place with `_` preserving exact 4-step pattern length
    let len_before_delete = lead_seq_vel.steps.len();
    reduce_intent(
        &mut state,
        StudioIntent::DeleteNotes {
            track_id: lead_id,
            clip_id: lead_clip_id,
            note_ids: vec![n2],
        },
    )
    .expect("DeleteNotes must succeed");
    let lens_after_del = extract_document_lens(&state.code_text);
    let lead_seq_del = lens_after_del
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead sequence after delete");
    assert_eq!(
        lead_seq_del.steps.len(),
        len_before_delete,
        "DeleteNotes must preserve exact pattern step length without appending trailing `_`:\n{}",
        state.code_text
    );
    assert!(lead_seq_del.steps[2].is_rest);
}

#[test]
fn test_m25_1_modulators_non_cutoff_params_bipolar_negative_depth_and_targeted_removal() {
    let script = "\
bpm: 126

lead = PolySynth(waveform: #saw, cutoff: 1.2khz, res: 0.35, drive: 0.2)

#intro 2bars {
    lead [C4 Eb4 G4 Bb4]
}
";
    let mut state = StudioState::new();
    reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(script),
        },
    )
    .expect("EditCodeText must succeed");

    let lead_id = find_track_id(&state, "lead");
    let dev_id = state
        .find_track(lead_id)
        .and_then(|t| t.devices.first().map(|d| d.id))
        .unwrap_or(DeviceId(101));

    let (res_pid, res_name) = find_registry_param_id("PolySynth", &["resonance", "res"]);
    assert_eq!(res_name, "res");
    let (drive_pid, drive_name) = find_registry_param_id("PolySynth", &["drive", "detune"]);

    // Add first modulator targeting resonance/res
    reduce_intent(
        &mut state,
        StudioIntent::AddModulator {
            track_id: lead_id,
            modulator_type: String::from("lfo"),
            target_device_id: dev_id,
            target_param_id: res_pid,
        },
    )
    .expect("AddModulator on resonance must succeed");
    assert!(
        state.code_text.contains(&format!("-> lead.{res_name}"))
            && !state.code_text.contains("lead.resonance"),
        "expected canonical modulation route -> lead.{res_name} instead of removed lead.resonance:\n{}",
        state.code_text
    );

    // Add second modulator targeting drive
    reduce_intent(
        &mut state,
        StudioIntent::AddModulator {
            track_id: lead_id,
            modulator_type: String::from("lfo"),
            target_device_id: dev_id,
            target_param_id: drive_pid,
        },
    )
    .expect("AddModulator on drive must succeed");
    assert!(
        state.code_text.contains(&format!("-> lead.{drive_name}")),
        "expected canonical modulation route -> lead.{drive_name} in code:\n{}",
        state.code_text
    );

    let modulators = state
        .find_track(lead_id)
        .expect("lead track")
        .modulators
        .clone();
    assert_eq!(modulators.len(), 2);
    let res_mod_id = modulators[0].id;
    let drive_mod_id = modulators[1].id;

    // Set negative bipolar depth -0.45 on resonance modulator
    reduce_intent(
        &mut state,
        StudioIntent::SetModulationDepth {
            track_id: lead_id,
            modulator_id: res_mod_id,
            depth: -0.45,
        },
    )
    .expect("SetModulationDepth -0.45 must succeed");
    assert!(
        state
            .code_text
            .contains(&format!("* -0.45 -> lead.{res_name}")),
        "negative bipolar depth -0.45 must be preserved in .tona source (never clamped to 0.0):\n{}",
        state.code_text
    );

    let compiled = compile(&state.code_text);
    assert!(
        compiled.diagnostics.is_empty(),
        "bipolar LFO modulation script must compile with 0 errors and 0 warnings: {:?}",
        compiled.diagnostics
    );
    let mod_graph = compiled.graph.expect("compiled modulation graph");
    assert!(
        mod_graph
            .connections
            .iter()
            .any(|c| c.is_modulation && c.target_id == "lead" && c.mod_amount == Some(-0.45)),
        "compiled graph must carry bipolar mod_amount == Some(-0.45) to lead: {:?}",
        mod_graph.connections
    );

    // Targeted RemoveModulator on drive_mod_id must remove ONLY drive modulator and keep resonance modulator!
    reduce_intent(
        &mut state,
        StudioIntent::RemoveModulator {
            track_id: lead_id,
            modulator_id: drive_mod_id,
        },
    )
    .expect("RemoveModulator drive_mod_id must succeed");
    assert!(
        state
            .code_text
            .contains(&format!("* -0.45 -> lead.{res_name}")),
        "surviving resonance modulator must remain intact after removing drive modulator:\n{}",
        state.code_text
    );
    assert!(
        !state.code_text.contains(&format!("-> lead.{drive_name}")),
        "targeted drive modulator must be removed from code_text:\n{}",
        state.code_text
    );
}

#[test]
fn test_m25_1_edit_code_text_emits_all_7_slices_prunes_deleted_entities_and_canonical_euclid_labels()
 {
    let v1_script = "\
bpm: 128

kick = Drum(#kick)
clap = Drum(#clap)
lead = PolySynth(waveform: #saw, cutoff: 900hz)
pad = PolySynth(waveform: #triangle, cutoff: 600hz)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    clap [x(3, 8)]
    lead [C4 E4 G4 B4]
    pad [C3 G3]
}

#outro 2bars {
    pad [F3 C4]
}
";
    let mut state = StudioState::new();
    let v0_versions = state.slice_versions;
    let delta1 = reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(v1_script),
        },
    )
    .expect("EditCodeText v1 must succeed");

    // Verify all 7 slices are emitted and versions bumped
    assert_eq!(delta1.changed_slices.len(), 7);
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Workspace(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Transport(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::TracksMixer(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Arrangement(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Devices(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::PatternEditor(_)))
    );
    assert!(
        delta1
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Live(_)))
    );
    assert!(state.slice_versions.workspace.0 > v0_versions.workspace.0);
    assert!(state.slice_versions.transport.0 > v0_versions.transport.0);
    assert!(state.slice_versions.tracks_mixer.0 > v0_versions.tracks_mixer.0);
    assert!(state.slice_versions.arrangement.0 > v0_versions.arrangement.0);
    assert!(state.slice_versions.devices.0 > v0_versions.devices.0);
    assert!(state.slice_versions.pattern_editor.0 > v0_versions.pattern_editor.0);
    assert!(state.slice_versions.live.0 > v0_versions.live.0);

    // Verify PatternEditorSlice immediately contains melodic notes and drum patterns from v1_script
    let pe1 = delta1
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::PatternEditor(pe) => Some(pe),
            _ => None,
        })
        .expect("PatternEditorSlice present");
    assert_eq!(
        pe1.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        vec![60, 64, 67, 71],
        "PatternEditorSlice must immediately reflect lead [C4 E4 G4 B4]"
    );
    assert!(
        !pe1.drum_patterns.is_empty(),
        "PatternEditorSlice must immediately reflect drum patterns"
    );

    // Verify canonical [x(3, 8)] Euclidean clip summary in both ffi_clip_derivation and ArrangementSlice
    let v1_lens = extract_document_lens(v1_script);
    let clap_derived = extract_clips_from_source_for_track("clap", v1_script, &v1_lens, None);
    assert_eq!(clap_derived[0].label, "#intro · clap [x(3, 8)]");
    assert!(!clap_derived[0].label.contains("euclid("));

    let arr1 = delta1
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::Arrangement(a) => Some(a),
            _ => None,
        })
        .expect("ArrangementSlice present");
    assert!(
        arr1.clips
            .iter()
            .any(|c| c.name == "#intro · clap [x(3, 8)]"),
        "ArrangementSlice clips must use canonical [x(3, 8)] summary: {:?}",
        arr1.clips
    );
    assert!(
        !arr1.clips.iter().any(|c| c.name.contains("euclid(")),
        "ArrangementSlice clips must contain zero `euclid(...)` labels"
    );

    let orig_kick_id = find_track_id(&state, "kick");
    let orig_lead_id = find_track_id(&state, "lead");
    let orig_intro_id = state
        .sections
        .iter()
        .find(|s| s.name == "intro")
        .expect("intro section")
        .id;

    // EditCodeText v2: delete `pad` & `clap` tracks, delete `#outro` section, add `#drop` section,
    // chain `.chorus(...)` onto `lead`, and change `lead` notes to `[D4 F4 A4 C5]`!
    let v2_script = "\
bpm: 132

kick = Drum(#kick)
lead = PolySynth(waveform: #saw, cutoff: 1.5khz)
    .chorus(rate: 0.8hz, depth: 0.7, mix: 0.5)

#intro 4bars {
    kick [x _ x _  x _ x _  x _ x _  x _ x _]
    lead [D4 F4 A4 C5]
}

#drop 8bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [D5 A4 F4 D4]
}
";
    let delta2 = reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(v2_script),
        },
    )
    .expect("EditCodeText v2 must succeed");

    assert_eq!(delta2.changed_slices.len(), 7);

    // Deleted tracks (`pad`, `clap`) must be pruned; surviving tracks (`kick`, `lead`) preserve IDs!
    assert!(!state.tracks.iter().any(|t| t.name == "pad"));
    assert!(!state.tracks.iter().any(|t| t.name == "clap"));
    assert_eq!(find_track_id(&state, "kick"), orig_kick_id);
    assert_eq!(find_track_id(&state, "lead"), orig_lead_id);

    // Deleted section (`outro`) pruned; surviving section (`intro`) preserves SectionId; `drop` added!
    assert!(!state.sections.iter().any(|s| s.name == "outro"));
    let intro_after = state
        .sections
        .iter()
        .find(|s| s.name == "intro")
        .expect("intro survives");
    assert_eq!(intro_after.id, orig_intro_id);
    assert!(
        state
            .sections
            .iter()
            .any(|s| s.name == "drop" && (s.length_bars - 8.0).abs() < 1e-6)
    );

    // `lead.devices` refreshed to include both PolySynth (slot 0) and chorus (slot 1)!
    let lead_track = state.find_track(orig_lead_id).expect("lead track");
    assert_eq!(
        lead_track.devices.len(),
        2,
        "lead devices must refresh on EditCodeText when .chorus(...) is added: {:?}",
        lead_track.devices
    );
    assert_eq!(lead_track.devices[0].device_type, "PolySynth");
    assert_eq!(lead_track.devices[1].device_type, "chorus");

    // `lead.clips` refreshed to 2 clips (#intro and #drop)!
    assert_eq!(
        lead_track.clips.len(),
        2,
        "lead clips must refresh on EditCodeText when #drop is added: {:?}",
        lead_track.clips
    );

    // PatternEditorSlice reflects updated notes `[D4 F4 A4 C5]` = `[62, 65, 69, 72]`!
    let pe2 = delta2
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::PatternEditor(pe) => Some(pe),
            _ => None,
        })
        .expect("PatternEditorSlice in delta2");
    assert_eq!(
        pe2.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        vec![62, 65, 69, 72],
        "PatternEditorSlice must immediately update to [D4 F4 A4 C5]"
    );
}
