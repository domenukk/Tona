//! End-to-end SSOT hardening regression suite (`Wave 1A` Part 1 + Part 2).
//!
//! Verifies surgical source mutations, formatter idempotence (`format_script(&out) == out`),
//! zero compiler error diagnostics, `LiveSessionLauncher` & `MasterPunchInFxProcessor` RT fidelity,
//! Native FFI parity (unity dB sends, solo-safe mixer gain restore, gap-padded take comping,
//! zero-silent-WAV bounce error handling, multi-project isolation, bar-256 / 20..300 BPM ranges,
//! sustained note audition), and `.als` / MIDI SMF round-trip fidelity.

#[cfg(feature = "server")]
use std::path::PathBuf;

#[cfg(feature = "server")]
use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use audio_engine::{data_model::MidiEvent, modules::sequencer::engine::SequencerEngine};
use tonalang::{
    DiagnosticCode, compile,
    formatter::format_script,
    lens::{
        apply_device_preset, attach_modulator_to_param,
        devices::canonical_fx_chain_method,
        drums::{add_drum_voice, set_drum_euclidean_with_rotation},
        piano_roll::{PianoRollNoteEdit, set_melodic_grid_division, upsert_polyphonic_note},
        remove_modulation_route, save_device_as_preset_snippet, set_sidechain_source,
        track_stems::{
            SampleChopParamsUpdate, set_piano_roll_step_lock_in_source,
            set_track_waveform_in_source, update_sample_chop_parameters_in_source,
        },
        workspace::{
            delete_track_in_source, rename_track_in_source, set_video_shader_param_in_source,
        },
    },
    runtime::{
        AudioRuntime, PunchInFxKind,
        live_control::{
            LiveSessionLauncher, MasterPunchInFxProcessor, PreResolvedClipEventKind,
            SessionRecordingSpan, bake_punch_in_to_source, commit_session_spans_to_source,
            format_song_bar_pos,
        },
    },
    types::constants::SEVERITY_ERROR,
    workspace::{
        TonaWorkspace, export_workspace_to_ableton_als_xml, export_workspace_to_midi_smf,
        import_midi_smf_to_workspace,
    },
};
#[cfg(feature = "server")]
use tonalang::{
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::{
        CompTakeSegmentInput, CreateProjectInput, SaveProjectAsInput, SavedProjectSummary,
        StudioDomainEvent, SwitchProjectInput,
    },
};

fn assert_canonical_and_clean(source: &str, label: &str) {
    assert_eq!(
        format_script(source),
        source,
        "[{label}] output must be canonical (format_script(out) == out)"
    );
    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                && !matches!(d.code, Some(DiagnosticCode::MissingSampleFile))
        })
        .collect();
    assert!(
        errors.is_empty(),
        "[{label}] expected 0 error diagnostics, got {errors:?}\nsource:\n{source}"
    );
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(feature = "server")]
fn fresh_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "tona_ssot_hardening_{tag}_{}_{nanos}",
        std::process::id()
    ));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean stale test dir");
    }
    std::fs::create_dir_all(&dir).expect("create test dir");
    dir
}

#[cfg(feature = "server")]
fn step_peak(studio: &TonaNativeStudioInstance, frames: usize, track: &str) -> f32 {
    match studio.execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames }) {
        StudioBridgeResponse::Telemetry { telemetry } => telemetry
            .track_peaks
            .get(track)
            .map_or(0.0, |&[l, r]| l.max(r)),
        other => panic!("expected telemetry response, got {other:?}"),
    }
}

#[test]
fn part1_variable_backed_piano_roll_triplet_and_chord_step_lock_preserve_source() {
    let var_src = format_script(
        r#"bpm: 124
root: C3
scale: #minor

lead = Saw(cutoff: 2400hz)
hook = [C4 _ Eb4 G4 _ Bb4]

#main 1bar {
    lead hook
}

song {
    #main
}
"#,
    );
    let triplet = set_melodic_grid_division(&var_src, 0, "1/8T").expect("set /8t on var sequence");
    assert!(triplet.new_source.contains("hook = [") && triplet.new_source.contains("/8t"));
    let edited = upsert_polyphonic_note(
        &triplet.new_source,
        0,
        1,
        PianoRollNoteEdit {
            note_name: String::from("D4"),
            velocity: Some(0.85),
            duration_steps: Some(1.0),
            ratchet: Some(1),
            nudge_beats: Some(0.0),
            param_locks: None,
        },
    )
    .expect("upsert note on var-backed /8t sequence");
    assert!(edited.new_source.contains("D4") && edited.new_source.contains("/8t"));
    assert_canonical_and_clean(&edited.new_source, "var_backed_piano_roll_8t");

    let chord_src = format_script(
        r#"bpm: 120
root: C3
scale: #minor

pad = PolySynth(waveform: #saw, cutoff: 1800hz)

#main 1bar {
    pad [<C4 Eb4 G4> _ _ _  <F3 Ab3 C4> _ _ _  _ _ _ _  G3 _ _ _]
}

song {
    #main
}
"#,
    );
    let locked = set_piano_roll_step_lock_in_source(&chord_src, 0, 0, "cutoff", 3200.0);
    assert!(
        locked.contains("<C4 Eb4 G4>(cutoff: 3.2khz)")
            && locked.contains("<F3 Ab3 C4>")
            && locked.contains("_ _ _ _"),
        "chord pitches, cutoff lock, and rests must all stay intact:\n{locked}"
    );
    assert_canonical_and_clean(&locked, "chord_step_lock");
}

#[test]
fn part1_waveform_tag_safety_chop_chain_drum_section_zero_euclid_fx_and_preset_path() {
    let tag_src = format_script(
        r#"bpm: 128
kick = Drum(#kick, punch: 0.8)
vox = Audio(warp: #complex)
lead = Synth(cutoff: 1200hz)

#main 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    lead [C3 _ _ _  Eb3 _ _ _  G3 _ _ _  C4 _ _ _]
}

song {
    #main
}
"#,
    );
    assert!(set_track_waveform_in_source(&tag_src, "kick", "#square").contains("Drum(#kick"));
    assert!(set_track_waveform_in_source(&tag_src, "vox", "#triangle").contains("warp: #complex"));
    let lead_updated = set_track_waveform_in_source(&tag_src, "lead", "#square");
    assert!(lead_updated.contains("waveform: #square"));
    assert_canonical_and_clean(&lead_updated, "set_track_waveform_synth");

    let chop_src = format_script(
        r#"bpm: 128
amen = Sample("breaks/amen.wav").slice(8, start: 0, end: 1).lpf(5200hz, q: 0.4).compress(ratio: 4).reverb(0.25)

#main 1bar {
    amen [0 1 2 3  4 5 6 7  0 1 2 3  4 5 6 7]
}

song {
    #main
}
"#,
    );
    let chop_out = update_sample_chop_parameters_in_source(
        &chop_src,
        &SampleChopParamsUpdate {
            instrument_id: "amen",
            sample_path: "",
            slice_count: 4,
            start_ratio: 0.1,
            end_ratio: 0.9,
            fade_in_ratio: 0.0,
            fade_out_ratio: 0.0,
            update_bounds_comment: false,
            pitch_semitones: 2.0,
            cutoff_hz: 3600.0,
            resonance_q: 0.5,
            filter_mode: "lpf",
            wrapped_step_tokens: &[],
        },
    );
    assert!(
        chop_out.contains("\"breaks/amen.wav\"")
            && chop_out.contains(".compress(ratio: 4)")
            && chop_out.contains(".reverb(0.25)")
    );
    assert_canonical_and_clean(&chop_out, "sample_chop_fx_chain_preserved");

    let drum_src = format_script(
        r#"bpm: 128
kick = Drum(#kick)

#intro 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}

#drop 1bar {
    kick [X _ x _  X _ x _  X _ x _  X _ x _]
}

song {
    #intro
    #drop
}
"#,
    );
    let with_snare = add_drum_voice(&drum_src, Some("drop"), "snare").expect("add snare to #drop");
    assert_canonical_and_clean(&with_snare.new_source, "add_drum_voice_drop");
    assert!(
        with_snare
            .new_source
            .split("#drop")
            .nth(1)
            .expect("drop")
            .contains("snare [")
    );
    let intro_sec = with_snare
        .new_source
        .split("#intro")
        .nth(1)
        .and_then(|s| s.split("#drop").next())
        .expect("intro");
    assert!(!intro_sec.contains("snare ["));

    let zero_euc =
        set_drum_euclidean_with_rotation(&drum_src, 0, 0, 16, 0).expect("0-pulse euclid");
    assert!(
        zero_euc.new_source.contains("x(0, 16)") && !zero_euc.new_source.contains("x(1,"),
        "0-pulse Euclid must emit x(0, 16) without coercing to 1 pulse:\n{}",
        zero_euc.new_source
    );
    assert_canonical_and_clean(&zero_euc.new_source, "zero_pulse_euclid");

    assert_eq!(canonical_fx_chain_method("Compressor"), "compress");
    assert_eq!(canonical_fx_chain_method("NoiseGate"), "gate");
    assert_eq!(canonical_fx_chain_method("LadderFilter"), "lpf");
    assert_eq!(canonical_fx_chain_method("Reverb"), "reverb");

    let saved = save_device_as_preset_snippet(&chop_src, "amen", "compress", "PunchGlue")
        .expect("save chained compress preset");
    assert_eq!(saved, "preset PunchGlue = Compressor(ratio: 4)");
    let applied =
        apply_device_preset(&chop_src, "amen", "Sample", "gain: 0.8").expect("apply Sample preset");
    assert!(
        applied
            .new_source
            .contains("Sample(\"breaks/amen.wav\", gain: 0.8)")
    );
    assert_canonical_and_clean(&applied.new_source, "sample_preset_path_preserved");
}

#[test]
fn part2_delete_track_strips_sidechain_kwarg_bus_arg_mix_sends_and_preserves_siblings_and_live() {
    let src = format_script(
        "\
bpm: 128
root: C3
scale: #minor

kick = Drum(#kick)
snare = Drum(#snare)
bass = Saw(cutoff: 400hz).compress(sidechain: kick, ratio: 6)
verb = Reverb(room: 0.8, mix: 1)
drums = Bus(kick, snare)

mix {
    kick   -2db
    snare  -3db  verb: -8db
    bass   -4db  pan: -0.1  verb: -6db
    verb   -6db
    drums  -1db
}

#intro 1bar {
    kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    bass  [C2 _ _ _  C2 _ G1 _  C2 _ _ _  Eb2 _ _ _]
}

#drop 1bar {
    kick  [X _ x _  X _ x _  X _ x _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass  [C2 C2 _ C2  Eb2 _ G1 _  C2 C2 _ C2  F2 _ Eb2 _]
}

song {
    #intro
    #drop
}

live {
    launch: 1bar
    #intro x2 then #drop
    #drop then back
}
",
    );
    let after_kick = delete_track_in_source(&src, "kick");
    assert_canonical_and_clean(&after_kick, "delete_kick");
    let flat_kick = collapse_ws(&after_kick);
    assert!(
        !after_kick.contains("kick"),
        "kick must be gone:\n{after_kick}"
    );
    assert!(flat_kick.contains("bass = Saw(cutoff: 400hz).compress(ratio: 6)"));
    assert!(flat_kick.contains("drums = Bus(snare)"));
    assert!(
        flat_kick.contains("live { launch: 1bar #intro x2 then #drop #drop then back }"),
        "live block must survive track deletion intact:\n{after_kick}"
    );

    let after_verb = delete_track_in_source(&after_kick, "verb");
    assert_canonical_and_clean(&after_verb, "delete_verb");
    let flat_verb = collapse_ws(&after_verb);
    assert!(
        !after_verb.contains("verb"),
        "verb must be stripped:\n{after_verb}"
    );
    assert!(flat_verb.contains("snare -3db"));
    assert!(flat_verb.contains("bass -4db pan: -0.1"));
}

#[test]
fn part2_rename_track_is_lexer_aware_and_rejects_existing_track_collision() {
    let src = format_script(
        "\
bpm: 126
kick = Sample(\"samples/kick.wav\")
delay = Synth(waveform: #saw, cutoff: 1800hz).delay(time: 250ms, mix: 0.3)
pad = PolySynth(waveform: #triangle).reverb(0.4)

mix {
    kick   -2db
    delay  -4db
    pad    -5db
}

#main 1bar {
    kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    delay [C4 _ E4 _  G4 _ E4 _  C4 _ E4 _  G4 _ B4 _]
}

song {
    #main
}
",
    );
    assert_eq!(
        rename_track_in_source(&src, "kick", "pad"),
        src,
        "renaming onto an existing track name must be rejected"
    );

    let renamed_kick = rename_track_in_source(&src, "kick", "bd");
    assert_canonical_and_clean(&renamed_kick, "rename_kick_keeps_string_literal");
    assert!(collapse_ws(&renamed_kick).contains("bd = Sample(\"samples/kick.wav\")"));

    let renamed_delay = rename_track_in_source(&renamed_kick, "delay", "arp");
    assert_canonical_and_clean(&renamed_delay, "rename_delay_keeps_method");
    assert!(
        collapse_ws(&renamed_delay)
            .contains("arp = Synth(waveform: #saw, cutoff: 1.8khz).delay(time: 250ms, mix: 0.3)")
    );

    let kwarg_src = format_script(
        r#"bpm: 120
time = Saw(cutoff: 900hz).delay(time: 125ms, mix: 0.25)

#main 1bar {
    time [C3 _ G3 _  C3 _ G3 _  C3 _ G3 _  C3 _ G3 _]
}

song {
    #main
}
"#,
    );
    let renamed_time = rename_track_in_source(&kwarg_src, "time", "pulse");
    assert_canonical_and_clean(&renamed_time, "rename_time_keeps_param_key");
    assert!(
        collapse_ws(&renamed_time)
            .contains("pulse = Saw(cutoff: 900hz).delay(time: 125ms, mix: 0.25)")
    );
}

#[test]
fn part2_video_out_shader_param_and_native_stage_update_are_surgical() {
    let base = format_script(
        r#"bpm: 128
lead = Saw(cutoff: 1800hz)
stage = VideoOut(scene: #synthwave_canyon, spectrum_mode: #horizon_bars, scope_mode: #portal_octagon, color_theme: #cyberpunk, mirror_mode: #quad, bloom: 0.55, zoom: 1.25)

#main 1bar {
    lead [C4 _ E4 _  G4 _ B4 _  C4 _ E4 _  G4 _ B4 _]
}

song {
    #main
}
"#,
    );
    let s1 = set_video_shader_param_in_source(&base, None, 10, 0.72);
    let s2 = set_video_shader_param_in_source(&s1, None, 1, 6.0);
    let s3 = set_video_shader_param_in_source(&s2, None, 2, 0.88);
    let s4 = set_video_shader_param_in_source(&s3, None, 15, 0.35);
    assert_canonical_and_clean(&s4, "video_shader_surgical_kwargs");
    assert!(
        s4.contains("stage = VideoOut(")
            && !s4.contains("video = VideoOut(")
            && s4.contains("scene: #synthwave_canyon")
            && s4.contains("spectrum_mode: #horizon_bars")
            && s4.contains("scope_mode: #portal_octagon")
            && s4.contains("mirror_mode: #quad")
            && s4.contains("bloom: 0.55")
            && s4.contains("zoom: 1.25")
            && s4.contains("aberration: 0.72")
            && s4.contains("kaleidoscope: 6")
            && s4.contains("reactivity: 0.88")
            && s4.contains("strobe: 0.35"),
        "surgical shader param updates must keep stage var and every sibling kwarg:\n{s4}"
    );

    #[cfg(feature = "server")]
    {
        let dir = fresh_temp_dir("video_stage");
        let studio = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("create studio");
        let _loaded = studio.execute_command(StudioBridgeRequest::LoadScript {
            code: s4,
            quantized: false,
        });
        let req: StudioBridgeRequest = serde_json::from_str(
            r##"{"cmd":"dispatch_studio_event","event":{"event_kind":"update_video_out_stage","scene":"#neon_tunnel"}}"##,
        )
        .expect("parse partial UpdateVideoOutStage");
        let StudioBridgeResponse::DocumentUpdated { code, .. } = studio.execute_command(req) else {
            panic!("expected DocumentUpdated");
        };
        assert_canonical_and_clean(&code, "native_partial_update_video_out_stage");
        assert!(
            code.contains("stage = VideoOut(")
                && code.contains("scene: #neon_tunnel")
                && code.contains("spectrum_mode: #horizon_bars")
                && code.contains("bloom: 0.55")
                && code.contains("strobe: 0.35")
                && code.contains("aberration: 0.72")
                && code.contains("kaleidoscope: 6")
                && code.contains("zoom: 1.25"),
            "partial update_video_out_stage must preserve modes, bloom, strobe & sibling kwargs:\n{code}"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup test dir");
    }
}

#[test]
fn part2_modulators_empty_macro_single_route_removal_crlf_and_sidechain_display_name() {
    let empty_macro = r#"bpm: 128
lead = Saw().lpf(1200hz)
bass = Saw().lpf(400hz)
macro energy = 0.5 { }
"#;
    let attached1 = attach_modulator_to_param(
        empty_macro,
        "energy",
        "macro",
        "lead.lpf.cutoff",
        "400hz..6khz",
    )
    .expect("attach first target to empty macro");
    assert!(!attached1.new_source.contains("{ ,") && !attached1.new_source.contains("{,"));
    let formatted1 = format_script(&attached1.new_source);
    assert_canonical_and_clean(&formatted1, "empty_macro_first_target");

    let attached2 = attach_modulator_to_param(
        &formatted1,
        "energy",
        "macro",
        "bass.lpf.cutoff",
        "120hz..1800hz",
    )
    .expect("attach second macro target");
    let removed1 = remove_modulation_route(&attached2.new_source, "energy", "lead.lpf.cutoff")
        .expect("remove single target from multi-target macro");
    assert!(
        removed1.new_source.contains("macro energy")
            && !removed1.new_source.contains("lead.lpf.cutoff")
            && removed1
                .new_source
                .contains("bass.lpf.cutoff: 120hz..1800hz")
    );
    assert_canonical_and_clean(&format_script(&removed1.new_source), "macro_single_remove");

    let crlf_src = "bpm: 128\r\nroot: C3\r\nscale: #minor\r\nbass = Saw().lpf(600hz)\r\n";
    let crlf_mod = attach_modulator_to_param(crlf_src, "wob", "Lfo", "bass.lpf.cutoff", "800hz")
        .expect("attach LFO on CRLF source");
    let formatted_crlf = format_script(&crlf_mod.new_source);
    assert_canonical_and_clean(&formatted_crlf, "crlf_modulator_attach");
    assert!(collapse_ws(&formatted_crlf).contains("wob = Lfo("));
    assert!(formatted_crlf.contains("wob * 800hz -> bass.lpf.cutoff"));

    let sc_src = format_script(
        r#"bpm: 128
kick = Drum(#kick)
bass = Saw(cutoff: 400hz).compress(ratio: 6, thresh: -18db)

#main 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    bass [C2:4 C2:4 C2:4 C2:4]
}

song {
    #main
}
"#,
    );
    let sc_res = set_sidechain_source(&sc_src, "bass", "Compressor", Some("kick"))
        .expect("set sidechain via UI display name Compressor");
    let formatted_sc = format_script(&sc_res.new_source);
    assert_canonical_and_clean(&formatted_sc, "sidechain_compressor_to_compress");
    assert!(
        formatted_sc.contains("sidechain: kick")
            && tonalang::lens::extract_sidechain_source(&formatted_sc, "bass", "compress")
                .as_deref()
                == Some("kick"),
        "expected canonical chained sidechain: kick, got:\n{formatted_sc}"
    );
}

#[test]
fn part2_session_launcher_all_channel_silence_loop_wrap_bend_scaling_and_beat_offset() {
    let script = r#"bpm: 120
kick = Drum(#kick)
lead = PolySynth(waveform: #saw, cutoff: 2200hz)

#a 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    lead [C4(bend: 2) _ E4 _  G4 _ C5 _  _ _ _ _  _ _ _ _]
}

#b 1bar {
    kick [X _ x _  X _ x _  X _ x _  X _ x _]
    lead [G4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}

song {
    #a
    #b
}
"#;
    let compiled = compile(script);
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(compiled.graph.expect("graph"), false);
    rt.play();
    let mut launcher = LiveSessionLauncher::from_runtime(&rt);

    let lead_idx = launcher.resolve_track_index("lead").expect("lead track");
    let bent_ok = launcher.tracks[lead_idx].section_clips[0]
        .iter()
        .any(|ev| match ev.kind {
            PreResolvedClipEventKind::NoteOn { midi: 60, bend, .. } => {
                (bend - (2.0_f32 / 48.0_f32)).abs() < 1.0e-3
            }
            _ => false,
        });
    assert!(
        bent_ok,
        "expected C4 NoteOn scaled by 48st default MPE range"
    );

    let lead_node = launcher.tracks[lead_idx].node_id;
    let lead_key = lead_node.0.as_u128() as usize;
    assert!((1..=14).contains(&rt.mpe_allocator.allocate_channel(lead_key, 60, 0.0)));
    rt.context.state.single_midi_scratch.clear();
    assert!(launcher.stop_clip_track_idx(&mut rt, lead_idx, true));
    assert_eq!(rt.mpe_allocator.lookup_channel(lead_key, 60), None);
    let queued = &rt.context.state.single_midi_scratch;
    for ch in 0..16u8 {
        assert!(queued.iter().any(|(nid, ev)| *nid == lead_node
            && matches!(ev.event, MidiEvent::ControlChange { channel, controller: 123, .. } if channel == ch)));
        assert!(queued.iter().any(|(nid, ev)| *nid == lead_node
            && matches!(ev.event, MidiEvent::ControlChange { channel, controller: 120, .. } if channel == ch)));
    }

    let mut buf_l = vec![0.0_f32; 2048];
    let mut buf_r = vec![0.0_f32; 2048];
    for _ in 0..120 {
        launcher.process_block(&mut rt, &mut buf_l, &mut buf_r, Some((0.0, 8.0)));
    }
    assert!(
        rt.current_beat < 8.0,
        "playhead must wrap at 8.0, got {}",
        rt.current_beat
    );
    let mut post_wrap_energy = 0.0_f64;
    for _ in 0..50 {
        launcher.process_block(&mut rt, &mut buf_l, &mut buf_r, Some((0.0, 8.0)));
        post_wrap_energy += buf_l.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
    }
    assert!(
        post_wrap_energy > 1.0e-3,
        "non-overridden kick must keep looping"
    );

    let mut audio_rt = AudioRuntime::new(48_000.0);
    audio_rt.register_sample("loop4s.wav", vec![0.25_f32; 48_000 * 4], 48_000.0, 1);
    let audio_graph = compile(
        r#"bpm: 120
vox = Audio()

song {
    vox 1 "loop4s.wav" from: 2beats dur: 2beats
}
"#,
    )
    .graph
    .expect("audio clip graph");
    audio_rt.load_graph(audio_graph, false);
    let audio_launcher = LiveSessionLauncher::from_runtime(&audio_rt);
    let vox_idx = audio_launcher.resolve_track_index("vox").expect("vox slot");
    let saw_quarter_offset = audio_launcher.tracks[vox_idx]
        .arrangement_events
        .iter()
        .any(|ev| match ev.kind {
            PreResolvedClipEventKind::NoteOn {
                sample_offset_norm,
                has_sample_offset: true,
                ..
            } => {
                assert!(
                    (sample_offset_norm - 0.25).abs() < 0.02,
                    "2-beat offset on 8-beat sample must be 0.25, got {sample_offset_norm} (CC={})",
                    SequencerEngine::CC_SAMPLE_START_OFFSET
                );
                true
            }
            _ => false,
        });
    assert!(
        saw_quarter_offset,
        "expected pre-resolved sample offset on vox clip"
    );
}

mod part2;
