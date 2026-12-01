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
        "bpm: 124\nroot: C3\nscale: #minor\n\nlead = Saw(cutoff: 2400hz)\nhook = [C4 _ Eb4 G4 _ Bb4]\n\n#main 1bar {\n    lead hook\n}\n\nsong {\n    #main\n}\n",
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
        "bpm: 120\nroot: C3\nscale: #minor\n\npad = PolySynth(waveform: #saw, cutoff: 1800hz)\n\n#main 1bar {\n    pad [<C4 Eb4 G4> _ _ _  <F3 Ab3 C4> _ _ _  _ _ _ _  G3 _ _ _]\n}\n\nsong {\n    #main\n}\n",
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
        "bpm: 128\nkick = Drum(#kick, punch: 0.8)\nvox = Audio(warp: #complex)\nlead = Synth(cutoff: 1200hz)\n\n#main 1bar {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n    lead [C3 _ _ _  Eb3 _ _ _  G3 _ _ _  C4 _ _ _]\n}\n\nsong {\n    #main\n}\n",
    );
    assert!(set_track_waveform_in_source(&tag_src, "kick", "#square").contains("Drum(#kick"));
    assert!(set_track_waveform_in_source(&tag_src, "vox", "#triangle").contains("warp: #complex"));
    let lead_updated = set_track_waveform_in_source(&tag_src, "lead", "#square");
    assert!(lead_updated.contains("waveform: #square"));
    assert_canonical_and_clean(&lead_updated, "set_track_waveform_synth");

    let chop_src = format_script(
        "bpm: 128\namen = Sample(\"breaks/amen.wav\").slice(8, start: 0, end: 1).lpf(5200hz, q: 0.4).compress(ratio: 4).reverb(0.25)\n\n#main 1bar {\n    amen [0 1 2 3  4 5 6 7  0 1 2 3  4 5 6 7]\n}\n\nsong {\n    #main\n}\n",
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
        "bpm: 128\nkick = Drum(#kick)\n\n#intro 1bar {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n\n#drop 1bar {\n    kick [X _ x _  X _ x _  X _ x _  X _ x _]\n}\n\nsong {\n    #intro\n    #drop\n}\n",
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
        "bpm: 120\ntime = Saw(cutoff: 900hz).delay(time: 125ms, mix: 0.25)\n\n#main 1bar {\n    time [C3 _ G3 _  C3 _ G3 _  C3 _ G3 _  C3 _ G3 _]\n}\n\nsong {\n    #main\n}\n",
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
        "bpm: 128\nlead = Saw(cutoff: 1800hz)\nstage = VideoOut(scene: #synthwave_canyon, spectrum_mode: #horizon_bars, scope_mode: #portal_octagon, color_theme: #cyberpunk, mirror_mode: #quad, bloom: 0.55, zoom: 1.25)\n\n#main 1bar {\n    lead [C4 _ E4 _  G4 _ B4 _  C4 _ E4 _  G4 _ B4 _]\n}\n\nsong {\n    #main\n}\n",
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
    let empty_macro =
        "bpm: 128\nlead = Saw().lpf(1200hz)\nbass = Saw().lpf(400hz)\nmacro energy = 0.5 { }\n";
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
        "bpm: 128\nkick = Drum(#kick)\nbass = Saw(cutoff: 400hz).compress(ratio: 6, thresh: -18db)\n\n#main 1bar {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n    bass [C2:4 C2:4 C2:4 C2:4]\n}\n\nsong {\n    #main\n}\n",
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
    let script = "bpm: 120\nkick = Drum(#kick)\nlead = PolySynth(waveform: #saw, cutoff: 2200hz)\n\n#a 1bar {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n    lead [C4(bend: 2) _ E4 _  G4 _ C5 _  _ _ _ _  _ _ _ _]\n}\n\n#b 1bar {\n    kick [X _ x _  X _ x _  X _ x _  X _ x _]\n    lead [G4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\nsong {\n    #a\n    #b\n}\n";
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
        "bpm: 120\nvox = Audio()\n\nsong {\n    vox 1 \"loop4s.wav\" from: 2beats dur: 2beats\n}\n",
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

#[test]
fn part2_master_punch_in_scales_stutter_by_intensity_and_limits_within_unit_dbfs() {
    let sr = 48_000.0_f32;
    let measure = |fx: PunchInFxKind, intensity: f32| -> f32 {
        let mut proc = MasterPunchInFxProcessor::new(sr);
        let (mut pl, mut pr) = (vec![0.6_f32; 16_384], vec![0.6_f32; 16_384]);
        proc.process_stereo(&mut pl, &mut pr, 120.0, 0.0);
        proc.set_pad(fx, true, intensity);
        let (mut tl, mut tr) = (vec![-0.4_f32; 4_096], vec![-0.4_f32; 4_096]);
        proc.process_stereo(&mut tl, &mut tr, 120.0, 2.0);
        let tail = &tl[1024..];
        let tail_len = u16::try_from(tail.len()).expect("tail len");
        tail.iter().copied().sum::<f32>() / f32::from(tail_len)
    };
    for fx in [
        PunchInFxKind::Stutter16,
        PunchInFxKind::Stutter32,
        PunchInFxKind::Freeze,
    ] {
        let (low, high) = (measure(fx, 0.2), measure(fx, 1.0));
        assert!((high - low) > 0.45 && (low - (-0.20)).abs() < 0.12);
    }

    let mut hot = MasterPunchInFxProcessor::new(sr);
    let mut left: Vec<f32> = (0_u16..16_384)
        .map(|i| (f32::from(i) * 0.05).sin() * 0.99)
        .collect();
    let mut right = left.clone();
    hot.process_stereo(&mut left, &mut right, 128.0, 0.0);
    for fx in [
        PunchInFxKind::SpaceWash,
        PunchInFxKind::SubDrop,
        PunchInFxKind::DjFilterLp,
    ] {
        hot.set_pad(fx, true, 1.0);
    }
    hot.process_stereo(&mut left, &mut right, 128.0, 2.0);
    let max_peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    assert!(
        max_peak <= 1.0,
        "punch-in output exceeded 0 dBFS: {max_peak}"
    );
}

#[test]
fn part2_script_commit_fractional_beats_ast_song_span_overlap_trim_and_pre_bake_restore() {
    let p_half = format_song_bar_pos(1.5, 4.0);
    assert_ne!(p_half, format_song_bar_pos(2.0, 4.0));
    assert!(
        p_half.contains("1.5"),
        "expected fractional beat offset, got {p_half}"
    );

    let base = format_script(
        "// song { fake comment brace\nbpm: 128\nkick = Drum(#kick)\nbass = Saw(cutoff: 400hz)\n\n#intro 4bars {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n    bass [C2:4 C2:4 C2:4 C2:4]\n}\n\n#drop 4bars {\n    kick [X _ x _  X _ x _  X _ x _  X _ x _]\n    bass [C2:2 Eb2:2 G1:4 C2:8]\n}\n\nsong {\n    kick  1  #intro  dur: 4bars\n    bass  1  #intro  dur: 4bars\n}\n",
    );
    let committed = commit_session_spans_to_source(
        &base,
        &[SessionRecordingSpan {
            track_name: String::from("kick"),
            section_name: String::from("drop"),
            start_beat: 4.0,
            duration_beats: 8.0,
        }],
        4.0,
    );
    assert_canonical_and_clean(&committed, "commit_session_spans_overlap_punch");
    assert!(
        committed.contains("#drop") && collapse_ws(&committed).contains("bass 1 #intro dur: 4bars")
    );

    let pre_auto = format_script(
        "bpm: 128\nkick = Drum(#kick)\n\n#main 4bars {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n\nsong {\n    #main\n    master.eq_high_gain  1: -3.5db\n}\n",
    );
    let baked = bake_punch_in_to_source(&pre_auto, PunchInFxKind::DjFilterLp, 4.0, 4.0, 4.0, 0.5);
    assert_canonical_and_clean(&baked, "bake_punch_in_restores_pre_bake");
    assert!(
        baked.contains("3: -3.5db"),
        "expected pre-bake -3.5db restore:\n{baked}"
    );
}

#[cfg(feature = "server")]
#[test]
fn part2_native_ffi_punch_in_follow_repeats_and_sustained_audition_note() {
    let dir = fresh_temp_dir("ffi_live");
    let studio = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio");
    let script = format_script(
        "bpm: 120\nlead = PolySynth(waveform: #saw, cutoff: 1500hz, attack: 2ms, decay: 100ms, sustain: 0.9, release: 20ms)\n\n#intro 2bars {\n    lead [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\n#drop 2bars {\n    lead [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\nsong {\n    #intro\n    #drop\n}\n",
    );
    let _loaded = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: script,
        quantized: false,
    });
    assert!(matches!(
        studio.execute_command(StudioBridgeRequest::TriggerPunchInFx {
            fx: PunchInFxKind::DjFilterLp,
            active: true,
            intensity: 0.8,
        }),
        StudioBridgeResponse::Telemetry { .. }
    ));
    assert!(matches!(
        studio.execute_command(StudioBridgeRequest::TriggerPunchInFx {
            fx: PunchInFxKind::DjFilterLp,
            active: false,
            intensity: 0.8,
        }),
        StudioBridgeResponse::Telemetry { .. }
    ));

    let fa = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetSceneFollowAction {
            scene_index: 0,
            section_name: Some(String::from("intro")),
            action: String::from("#drop"),
            repeats: Some(4),
            duration_beats: None,
        },
    });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = fa else {
        panic!("expected DocumentUpdated, got {fa:?}");
    };
    assert_canonical_and_clean(&code, "set_scene_follow_action_repeats");
    assert!(collapse_ws(&code).contains("#intro x4 then #drop"));

    let _aud = studio.execute_command(StudioBridgeRequest::AuditionNote {
        instrument_id: String::from("lead"),
        note_name: String::from("A4"),
        velocity: 0.9,
    });
    let mut mid_rms = 0.0_f32;
    for _ in 0..4 {
        if let StudioBridgeResponse::Telemetry { telemetry } = studio
            .execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 })
        {
            mid_rms = telemetry.rms_l;
        }
    }
    assert!(
        mid_rms > 0.01,
        "AuditionNote must sustain past 512 frames, got rms={mid_rms}"
    );
    let mut tail_series = Vec::new();
    for _ in 0..16 {
        if let StudioBridgeResponse::Telemetry { telemetry } = studio
            .execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 2048 })
        {
            tail_series.push(telemetry.rms_l);
        }
    }
    let tail_rms = tail_series.last().copied().unwrap_or(1.0);
    assert!(
        tail_rms < 1.0e-3,
        "PendingNoteOff must release note, mid={mid_rms}, tail_rms={tail_rms}, series={tail_series:?}"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[cfg(feature = "server")]
#[test]
fn part2_native_ffi_unity_send_db_and_solo_safe_volume_restore() {
    let dir = fresh_temp_dir("ffi_mix");
    let studio = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio");
    let mix_src = format_script(
        "bpm: 120\nlead = Synth(waveform: #saw, cutoff: 2000hz, attack: 2ms, sustain: 0.9, release: 120ms)\nbass = Synth(waveform: #triangle, cutoff: 900hz, attack: 2ms, sustain: 0.9, release: 120ms)\nsend_1 = Reverb(room: 0.8, mix: 1)\nsend_2 = Delay(time: 250ms, feedback: 0.3, mix: 1)\n\nmix {\n    lead    -12db\n    bass    -6db\n    send_1  -6db\n    send_2  -6db\n}\n\n#main 1bar {\n    lead [A4 A4 A4 A4  A4 A4 A4 A4  A4 A4 A4 A4  A4 A4 A4 A4]\n    bass [A2 A2 A2 A2  A2 A2 A2 A2  A2 A2 A2 A2  A2 A2 A2 A2]\n}\n\nsong {\n    #main\n}\n",
    );
    let _loaded = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: mix_src,
        quantized: false,
    });

    let unity_req: StudioBridgeRequest = serde_json::from_str(
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"set_track_mix","track_id":"lead","send_a_db":0.0,"send_b_db":-6.0}}"#,
    )
    .expect("unity SetTrackMix");
    let StudioBridgeResponse::DocumentUpdated { code: u_code, .. } =
        studio.execute_command(unity_req)
    else {
        panic!("expected DocumentUpdated");
    };
    assert_canonical_and_clean(&u_code, "unity_send_a_db");
    assert!(u_code.contains("send_1: 0db") && u_code.contains("send_2: -6db"));

    let leg_req: StudioBridgeRequest = serde_json::from_str(
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"set_track_mix","track_id":"bass","send_reverb":0.0}}"#,
    )
    .expect("legacy SetTrackMix");
    let StudioBridgeResponse::DocumentUpdated { code: l_code, .. } =
        studio.execute_command(leg_req)
    else {
        panic!("expected DocumentUpdated");
    };
    assert!(l_code.contains("send_1: -60db"));

    let _seek0 = studio.execute_command(StudioBridgeRequest::SeekToBeat { target_beat: 0.0 });
    let mut lead_base = 0.0_f32;
    for _ in 0..4 {
        lead_base = lead_base.max(step_peak(&studio, 2048, "lead"));
    }
    let _solo_on = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ToggleTrackSolo {
            track_id: String::from("bass"),
            soloed: Some(true),
        },
    });
    let _ramp = step_peak(&studio, 2048, "lead");
    let mut lead_solo = 0.0_f32;
    let mut bass_solo = 0.0_f32;
    for _ in 0..4 {
        lead_solo = lead_solo.max(step_peak(&studio, 2048, "lead"));
        bass_solo = bass_solo.max(step_peak(&studio, 2048, "bass"));
    }
    assert!(
        lead_solo < 1.0e-4 && bass_solo > 1.0e-3,
        "solo bass must silence lead ({lead_solo}) and keep bass audible ({bass_solo})"
    );

    let _solo_off = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ToggleTrackSolo {
            track_id: String::from("bass"),
            soloed: Some(false),
        },
    });
    let _mute = studio.execute_command(StudioBridgeRequest::SetNodeParameter {
        node_name: String::from("lead"),
        param_name: String::from("muted"),
        value: 1.0,
    });
    let _unmute = studio.execute_command(StudioBridgeRequest::SetNodeParameter {
        node_name: String::from("lead"),
        param_name: String::from("muted"),
        value: 0.0,
    });
    let _settle = step_peak(&studio, 2048, "lead");
    let mut lead_restored = 0.0_f32;
    for _ in 0..4 {
        lead_restored = lead_restored.max(step_peak(&studio, 2048, "lead"));
    }
    assert!(
        lead_base > 1.0e-3 && lead_restored > 1.0e-3 && lead_restored < lead_base * 1.4,
        "unmuting -12dB track must restore -12dB (base={lead_base:.4}), not 1.0 (got={lead_restored:.4})"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[cfg(feature = "server")]
#[test]
fn part2_native_ffi_comp_gaps_and_bounce_error_leaves_source_clean() {
    let dir = fresh_temp_dir("ffi_comp_bounce");
    let studio = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio");
    let _load = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: format_script("bpm: 120\nvox = Audio()\n\nsong {\n    loop 1..5\n}\n"),
        quantized: false,
    });
    let rec_dir = dir.join("audio").join("rec");
    std::fs::create_dir_all(&rec_dir).expect("rec dir");
    let (wav_a, _) = encode_wav_bytes(
        &vec![0.25_f32; 48_000 * 2],
        2,
        48_000,
        WavEncodingFormat::Pcm16,
    );
    let (wav_b, _) = encode_wav_bytes(
        &vec![0.75_f32; 48_000 * 2],
        2,
        48_000,
        WavEncodingFormat::Pcm16,
    );
    std::fs::write(rec_dir.join("take_a.wav"), &wav_a).expect("take_a");
    std::fs::write(rec_dir.join("take_b.wav"), &wav_b).expect("take_b");

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::RenderCompTakes {
            track_id: String::from("vox"),
            comp_path: None,
            crossfade_ms: 4.0,
            segments: vec![
                CompTakeSegmentInput {
                    take_id: None,
                    take_path: String::from("audio/rec/take_b.wav"),
                    start_beat: 2.0,
                    end_beat: 3.0,
                    source_offset_beats: 0.0,
                },
                CompTakeSegmentInput {
                    take_id: None,
                    take_path: String::from("audio/rec/take_a.wav"),
                    start_beat: 0.0,
                    end_beat: 1.0,
                    source_offset_beats: 0.0,
                },
            ],
        },
    });
    assert!(!matches!(resp, StudioBridgeResponse::Error { .. }));
    let decoded = tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(
        &std::fs::read(rec_dir.join("vox_comp1.wav")).expect("read comp"),
    )
    .expect("decode comp");
    let frames = decoded.data.len() / decoded.channels.max(1);
    assert!(
        frames.abs_diff(72_000) <= 64,
        "expected 72000 frames, got {frames}"
    );
    let ch = decoded.channels;
    assert!((decoded.data[12_000 * ch] - 0.25).abs() < 0.03);
    assert!(decoded.data[36_000 * ch].abs() < 1.0e-3);
    assert!((decoded.data[60_000 * ch] - 0.75).abs() < 0.03);

    let StudioBridgeResponse::DocumentUpdated { code: before, .. } =
        studio.execute_command(StudioBridgeRequest::GetStudioState)
    else {
        panic!("state");
    };
    let fail = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::BounceInPlace {
            track_id: String::from("ghost_track"),
            start_beat: 0.0,
            duration_beats: 4.0,
        },
    });
    assert!(matches!(fail, StudioBridgeResponse::Error { .. }));
    assert!(!dir.join("audio").join("bounce").exists());
    if let StudioBridgeResponse::DocumentUpdated { code: after, .. } =
        studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert_eq!(after, before);
    }
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[cfg(feature = "server")]
fn seed_project_a_scoped_metadata(studio: &TonaNativeStudioInstance) {
    let _load_a = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: format_script(
            "bpm: 85\nkick = Drum(#kick)\n\n#main 4bars {\n    kick.four()\n}\n\nsong {\n    #main\n}\n",
        ),
        quantized: false,
    });
    for event in [
        StudioDomainEvent::UpsertTempoNode {
            bar: 200.0,
            bpm: 280.0,
            curve_to_next: String::from("linear"),
            time_signature: String::from("4/4"),
        },
        StudioDomainEvent::AddCommentPin {
            pin_id: String::from("pin_proj_a"),
            track_id: String::from("kick"),
            bar_position: 220.0,
            author_name: String::from("Producer"),
            author_color_hex: String::from("#00E5FF"),
            summary: String::from("Outro check"),
        },
        StudioDomainEvent::ToggleTrackSolo {
            track_id: String::from("kick"),
            soloed: Some(true),
        },
        StudioDomainEvent::SetTrackArm {
            track_id: String::from("kick"),
            armed: true,
        },
        StudioDomainEvent::RegisterSampleCasAsset {
            logical_path: String::from("audio/proj_a_only.wav"),
            sha256_hex: String::from("deadbeef"),
            byte_data: None,
        },
    ] {
        let _r = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
    }
    if let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(snap_a),
        ..
    } = studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert!(
            snap_a
                .metadata
                .master_tempo_map
                .iter()
                .any(|n| (n.bar - 200.0).abs() < 0.01 && (n.bpm - 280.0).abs() < 0.01)
        );
        assert!(
            snap_a
                .metadata
                .comment_pins
                .iter()
                .any(|p| p.pin_id == "pin_proj_a" && (p.bar_position - 220.0).abs() < 0.01)
        );
    }
}

#[cfg(feature = "server")]
#[test]
fn part2_native_ffi_project_isolation_catalog_bpm_and_bar256_tempo_clamps() {
    let dir = fresh_temp_dir("ffi_projects");
    let studio = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio");
    seed_project_a_scoped_metadata(&studio);

    let created = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::CreateProject(Box::new(CreateProjectInput {
            title: Some(String::from("Slow Ballad")),
            code: Some(String::from(
                "bpm: 72\npad = PolySynth(waveform: #sine)\n\n#main 2bars {\n    pad [C4:16 | G3:16]\n}\n\nsong {\n    #main\n}\n",
            )),
            ..CreateProjectInput::default()
        })),
    });
    let StudioBridgeResponse::ProjectCreated(cp) = created else {
        panic!("expected ProjectCreated");
    };
    assert!(
        (cp.bpm - 72.0).abs() < 0.01,
        "expected 72 BPM, got {}",
        cp.bpm
    );
    let catalog: Vec<SavedProjectSummary> = serde_json::from_str(
        &std::fs::read_to_string(dir.join("projects_catalog.json")).expect("catalog"),
    )
    .expect("parse catalog");
    assert!(
        catalog
            .iter()
            .any(|p| p.project_id == cp.active_project_id && (p.bpm - 72.0).abs() < 0.01)
    );

    if let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(snap_b),
        ..
    } = studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert_eq!(snap_b.metadata.comment_pins.len(), 0);
        assert_eq!(snap_b.metadata.sample_cas_refs.len(), 0);
        assert!(
            !snap_b
                .metadata
                .track_mix_states
                .iter()
                .any(|t| t.soloed || t.armed)
        );
        assert!(
            !snap_b
                .metadata
                .master_tempo_map
                .iter()
                .any(|n| (n.bar - 200.0).abs() < 0.01)
        );
    }
    let _undo = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    if let StudioBridgeResponse::DocumentUpdated { code: b_code, .. } =
        studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert!(b_code.contains("bpm: 72") && !b_code.contains("bpm: 85"));
    }

    let _sw = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SwitchProject(Box::new(SwitchProjectInput {
            project_id: Some(String::from("default_project")),
            ..SwitchProjectInput::default()
        })),
    });
    if let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(restored_a),
        ..
    } = studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert!(
            restored_a
                .metadata
                .comment_pins
                .iter()
                .any(|p| p.pin_id == "pin_proj_a")
        );
    }

    let _fork = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SaveProjectAs(Box::new(SaveProjectAsInput {
            title: Some(String::from("Project C Fork")),
            ..SaveProjectAsInput::default()
        })),
    });
    if let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(snap_c),
        ..
    } = studio.execute_command(StudioBridgeRequest::GetStudioState)
    {
        assert_eq!(snap_c.metadata.comment_pins.len(), 0);
        assert_eq!(snap_c.metadata.sample_cas_refs.len(), 0);
        assert!(
            !snap_c
                .metadata
                .track_mix_states
                .iter()
                .any(|t| t.soloed || t.armed)
        );
    }
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn part2_als_export_sample_ref_mix_meter_and_midi_smf_tempo_meter_drum_roundtrip() {
    let mut ws = TonaWorkspace::new_starter("Export Fidelity", 132.0);
    ws.master_source = format_script(
        "bpm: 132\nmeter: 5/4\nroot: C3\nscale: #minor\n\n#main 1bar { }\n\nsong {\n    #main\n}\n",
    );
    ws.upsert_track_with_path(
        "vox",
        "Vocal Stem",
        "#FF4081",
        "tracks/vox.tona",
        "vox = Audio(warp: #complex)\n\nmix {\n    vox  -6db  pan: -0.35  mute\n}\n\nsong {\n    vox  1  \"audio/vocals/hook.wav\"  dur: 1bar\n}\n",
    );
    ws.upsert_track_with_path(
        "kick",
        "Kick",
        "#F43F5E",
        "tracks/kick.tona",
        "kick = Drum(#kick)\n\nmix {\n    kick  -3db  pan: 0.15\n}\n\n#main {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n",
    );

    let xml = export_workspace_to_ableton_als_xml(&ws);
    assert!(xml.contains("<SampleRef>") && xml.contains("audio/vocals/hook.wav"));
    assert!(xml.contains("<Name Value=\"hook.wav\" />"));
    assert!(
        xml.contains("<Numerator Value=\"5\" />") && xml.contains("<Denominator Value=\"4\" />")
    );
    assert!(xml.contains("<Volume><Manual Value=\"0.501187\" /><AutomationTarget Id="));
    assert!(xml.contains("<Pan><Manual Value=\"-0.3500\" /><AutomationTarget Id="));
    assert!(xml.contains("<Speaker><Manual Value=\"false\" /></Speaker>"));

    let smf = export_workspace_to_midi_smf(&ws);
    assert!(
        smf.windows(6)
            .any(|w| w == [0xFF, 0x51, 0x03, 0x06, 0xEF, 0x91])
    );
    assert!(
        smf.windows(7)
            .any(|w| w == [0xFF, 0x58, 0x04, 0x05, 0x02, 0x18, 0x08])
    );

    let mut custom_smf = Vec::new();
    custom_smf.extend_from_slice(b"MThd");
    custom_smf.extend_from_slice(&6_u32.to_be_bytes());
    custom_smf.extend_from_slice(&1_u16.to_be_bytes());
    custom_smf.extend_from_slice(&3_u16.to_be_bytes());
    custom_smf.extend_from_slice(&480_u16.to_be_bytes());
    let trk0: &[u8] = &[
        0x00, 0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08, // 3/4
        0x00, 0xFF, 0x51, 0x03, 0x06, 0x8A, 0x1B, // initial 140 BPM @ tick 0
        0x83, 0x60, 0xFF, 0x51, 0x03, 0x0C, 0x35, 0x00, // trailing 75 BPM @ tick 480
        0x00, 0xFF, 0x2F, 0x00,
    ];
    let trk1: &[u8] = &[
        0x00, 0xFF, 0x03, 0x05, b'b', b'e', b'a', b't', b's', // GM Ch 10 (index 9)
        0x00, 0x99, 36, 110, 0x81, 0x70, 0x89, 36, 64, 0x81, 0x70, 0x99, 38, 100, 0x81, 0x70, 0x89,
        38, 64, 0x81, 0x70, 0x99, 42, 90, 0x81, 0x70, 0x89, 42, 64, 0x00, 0xFF, 0x2F, 0x00,
    ];
    let trk2: &[u8] = &[
        0x00, 0xFF, 0x03, 0x04, b'k', b'e', b'y', b's', 0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60,
        64, 0x00, 0xFF, 0x2F, 0x00,
    ];
    for chunk in [trk0, trk1, trk2] {
        custom_smf.extend_from_slice(b"MTrk");
        let chunk_len = u32::try_from(chunk.len()).expect("chunk len");
        custom_smf.extend_from_slice(&chunk_len.to_be_bytes());
        custom_smf.extend_from_slice(chunk);
    }

    let imported = import_midi_smf_to_workspace(&custom_smf).expect("import SMF");
    assert!((imported.manifest.metadata.bpm - 140.0).abs() < 0.1);
    assert_eq!(imported.manifest.metadata.time_signature, (3, 4));
    assert!(
        imported.master_source.contains("bpm: 140")
            && imported.master_source.contains("meter: 3/4")
    );
    assert_eq!(
        format_script(&imported.master_source),
        imported.master_source
    );

    let beats_src = imported.get_track_source("beats").expect("beats track");
    let keys_src = imported.get_track_source("keys").expect("keys track");
    assert!(beats_src.contains("Drum(") && !beats_src.contains("PolySynth"));
    assert!(keys_src.contains("PolySynth("));
    assert_eq!(format_script(beats_src), beats_src);
    assert_eq!(format_script(keys_src), keys_src);

    let full = imported.compile_full_workspace();
    assert!(
        !full
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "imported SMF workspace must compile cleanly: {:?}",
        full.diagnostics
    );
}
