//! Integration tests for M3.1 Canonical `song { }` block lowering & derivation (SPEC §13, ML.9).

use tonalang::{
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_clip_derivation::{derive_arrangement_slice, extract_clips_from_source_for_track},
    ffi_studio_state::StudioDomainEvent,
    lens::extract_document_lens,
};

fn create_test_instance() -> (TonaNativeStudioInstance, std::path::PathBuf) {
    let storage_dir = std::env::temp_dir().join(format!(
        "tona_m31_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let instance = TonaNativeStudioInstance::new(44_100.0, storage_dir.clone())
        .expect("Create native studio instance");
    (instance, storage_dir)
}

#[test]
fn test_materialize_song_block_on_first_clip_edit() {
    let (instance, _dir) = create_test_instance();

    let initial_source = r"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

#verse 16bars {
    kick [X _ X _  X _ X _]
}
";

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(matches!(
        load_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    // User moves kick_intro to bar 5. There is no song block yet!
    let edit_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MoveArrangementClip {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            new_start_bar: 5.0,
            target_track_id: None,
        },
    });

    let StudioBridgeResponse::DocumentUpdated {
        code: updated_source,
        studio_state: Some(state),
        ..
    } = edit_resp
    else {
        panic!("Expected DocumentUpdated response with studio_state, got: {edit_resp:?}");
    };

    // Assert song { } block was materialized
    assert!(
        updated_source.contains("song {"),
        "Source must contain materialized 'song {{' block, got:\n{updated_source}"
    );
    assert!(
        updated_source.contains("#intro"),
        "Materialized song block must include section '#intro', got:\n{updated_source}"
    );
    assert!(
        updated_source.contains("#verse"),
        "Materialized song block must include section '#verse', got:\n{updated_source}"
    );

    // Assert ZERO .clip( statements were appended or generated
    assert!(
        !updated_source.contains(".clip("),
        "Source must NEVER contain legacy .clip( statements, got:\n{updated_source}"
    );
    assert!(
        !updated_source.contains(".clip_"),
        "Source must NEVER contain legacy .clip_* statements, got:\n{updated_source}"
    );

    // Verify track clips derived correctly
    let kick_clips = state
        .metadata
        .arrangement_clips
        .get("kick")
        .expect("kick clips");
    assert!(!kick_clips.is_empty(), "kick clips should not be empty");
}

#[test]
fn test_move_clip_updates_row_inside_song_in_place() {
    let (instance, _dir) = create_test_instance();

    let initial_source = r"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

#verse 16bars {
    kick [X _ X _  X _ X _]
}

song {
    #intro
    #verse

    kick 17 #verse dur: 8bars
}
";

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadScript error: {load_resp:?}"
    );

    // Move clip to bar 25
    let edit_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MoveArrangementClip {
            track_id: "kick".to_string(),
            clip_id: "kick_verse".to_string(),
            new_start_bar: 25.0,
            target_track_id: None,
        },
    });

    let StudioBridgeResponse::DocumentUpdated {
        code: updated_source,
        ..
    } = edit_resp
    else {
        panic!("Expected DocumentUpdated response, got: {edit_resp:?}");
    };

    assert!(
        updated_source.contains("kick 25 #verse") || updated_source.contains("kick  25  #verse"),
        "Expected track row to update start bar to 25 inside song block, got:\n{updated_source}"
    );
    assert!(
        !updated_source.contains(".clip("),
        "Never emit .clip( statements, got:\n{updated_source}"
    );
}

#[test]
fn test_trim_start_advances_from_shrinks_dur_advances_start() {
    let (instance, _dir) = create_test_instance();

    let initial_source = r"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

song {
    #intro

    kick 1 #intro dur: 8bars
}
";

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadScript error: {load_resp:?}"
    );

    // Trim start: advance start from bar 1 to bar 2 (1 bar = 4 beats trimmed from start)
    // New start bar: 2.0, new length bars: 7.0
    let edit_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::TrimArrangementClip {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            new_start_bar: 2.0,
            new_length_bars: 7.0,
        },
    });

    let StudioBridgeResponse::DocumentUpdated {
        code: updated_source,
        ..
    } = edit_resp
    else {
        panic!("Expected DocumentUpdated response, got: {edit_resp:?}");
    };

    assert!(
        updated_source.contains("kick 2 #intro") || updated_source.contains("kick  2  #intro"),
        "Start position must advance to bar 2, got:\n{updated_source}"
    );
    assert!(
        updated_source.contains("from: 4beats") || updated_source.contains("from: 1bar"),
        "from: offset must advance by 4beats, got:\n{updated_source}"
    );
    assert!(
        updated_source.contains("dur: 7bars"),
        "dur: must shrink to 7bars, got:\n{updated_source}"
    );
    assert!(
        !updated_source.contains(".clip("),
        "Zero .clip( statements allowed, got:\n{updated_source}"
    );
}

#[test]
fn test_trim_end_updates_dur() {
    let (instance, _dir) = create_test_instance();

    let initial_source = r"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

song {
    #intro

    kick 1 #intro dur: 8bars
}
";

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadScript error: {load_resp:?}"
    );

    // Trim end: shrink length from 8 bars to 4 bars
    let edit_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::TrimArrangementClip {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            new_start_bar: 1.0,
            new_length_bars: 4.0,
        },
    });

    let StudioBridgeResponse::DocumentUpdated {
        code: updated_source,
        ..
    } = edit_resp
    else {
        panic!("Expected DocumentUpdated response, got: {edit_resp:?}");
    };

    assert!(
        updated_source.contains("dur: 4bars"),
        "dur: must update to 4bars, got:\n{updated_source}"
    );
    assert!(
        !updated_source.contains(".clip("),
        "Zero .clip( statements allowed, got:\n{updated_source}"
    );
}

#[test]
fn test_fade_and_mute_update_row_modifiers() {
    let (instance, _dir) = create_test_instance();

    let initial_source = r"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

song {
    #intro

    kick 1 #intro dur: 8bars
}
";

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadScript error: {load_resp:?}"
    );

    // 1. Update gain to -3 dB
    let resp1 = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpdateClipGainAndTension {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            gain_db: -3.0,
            curve_tension: 0.35,
        },
    });
    let StudioBridgeResponse::DocumentUpdated { code: src1, .. } = resp1 else {
        panic!("Expected DocumentUpdated for gain, got: {resp1:?}")
    };
    assert!(src1.contains("gain: -3db"), "Expected gain in:\n{src1}");

    // 2. Update fade in to 1 beat
    let resp2 = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpdateClipFade {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            fade_in_beats: 1.0,
            fade_out_beats: 0.0,
        },
    });
    let StudioBridgeResponse::DocumentUpdated { code: src2, .. } = resp2 else {
        panic!("Expected DocumentUpdated for fade, got: {resp2:?}")
    };
    assert!(
        src2.contains("fade_in: 1beat"),
        "Expected fade_in in:\n{src2}"
    );

    // 3. Mute clip
    let resp3 = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetClipMuted {
            track_id: "kick".to_string(),
            clip_id: "kick_intro".to_string(),
            muted: true,
        },
    });
    let StudioBridgeResponse::DocumentUpdated { code: src3, .. } = resp3 else {
        panic!("Expected DocumentUpdated for mute, got: {resp3:?}")
    };
    assert!(src3.contains("mute"), "Expected mute flag in:\n{src3}");
    assert!(
        !src3.contains(".clip("),
        "Zero .clip( statements allowed in:\n{src3}"
    );
}

#[test]
fn test_derivation_from_song_rows() {
    let source = r#"kick = Drum(#kick)

#intro 8bars {
    kick [X _ _ _  X _ _ _]
}

#verse 16bars {
    kick [X _ X _  X _ X _]
}

song {
    #intro
    17 #verse x2

    marker 57 "Last chorus"
    loop 25..41

    kick 17 #verse dur: 4bars from: 2beats gain: -3db fade_in: 1beat #exp mute
    kick 49 _
}
"#;

    let lens = extract_document_lens(source);
    let clips = extract_clips_from_source_for_track("kick", source, &lens, None);
    assert!(!clips.is_empty(), "Derived clips must not be empty");

    // Verify kick row derived directly from song { }
    let verse_clip = clips.iter().find(|c| (c.start_bar - 17.0).abs() < 1e-3);
    assert!(
        verse_clip.is_some(),
        "Expected clip at bar 17 for kick, derived clips: {clips:?}"
    );
    let vc = verse_clip.unwrap();
    assert_eq!(vc.length_bars, 4.0);
    assert_eq!(vc.slip_offset_beats, 2.0);
    assert_eq!(vc.gain_db, -3.0);
    assert_eq!(vc.fade_in_beats, 1.0);
    assert!(vc.muted);

    // Verify slice derivation
    let ast = tonalang::compile(source).ast.expect("valid AST");
    let slice = derive_arrangement_slice(source, &ast);
    assert!(slice.has_song_block);
    assert_eq!(slice.sections.len(), 2);
    assert_eq!(slice.markers.len(), 1);
    assert_eq!(slice.markers[0].label, "Last chorus");
    assert!(slice.loop_brace.is_some());
    assert_eq!(slice.loop_brace.as_ref().unwrap().start_bar, 25.0);
    assert_eq!(slice.loop_brace.as_ref().unwrap().end_bar, 41.0);
}

#[test]
fn test_loop_round_2_and_3_play_all_events_after_mid_loop_hot_reload() {
    let source = r#"
bpm: 120
kick = Drum(#kick, punch: 0.9)
sub = PolySynth(waveform: #saw, cutoff: 1.2khz)

#intro 1bar {
    kick [X _ X _]
    sub [C3 E3 G3 C4].vel(0.95)
}
"#;
    let compiled = tonalang::compile(source).graph.expect("compiled graph");
    let mut rt = tonalang::runtime::AudioRuntime::new(48_000.0);
    rt.load_graph(compiled, false);
    rt.play();

    // 1 bar at 120 BPM = 4.0 beats = 2.0 seconds = 96,000 samples (750 x 128-frame blocks).
    let mut round1_rms_sum = 0.0_f64;
    let mut round2_downbeat_rms_sum = 0.0_f64;
    let mut round2_rms_sum = 0.0_f64;
    let mut round3_rms_sum = 0.0_f64;

    for block_idx in 0..(750 * 3) {
        if block_idx == 375 {
            // Mid-loop hot-reload at beat 2.0! Previously this deleted [0.0..2.0) events!
            let reloaded = tonalang::compile(source).graph.expect("reloaded graph");
            rt.hot_reload_quantized(reloaded, 0.0);
        }
        let (l, r) = rt.render_live_block(128);
        let energy: f64 = l
            .iter()
            .zip(r.iter())
            .map(|(&lv, &rv)| f64::from(lv * lv + rv * rv))
            .sum();
        if block_idx < 750 {
            round1_rms_sum += energy;
        } else if block_idx < 1500 {
            round2_rms_sum += energy;
            if block_idx < 750 + 180 {
                // First beat [0.0..1.0) of Round 2 (before the mid-loop hot_reload beat 2.0!)
                round2_downbeat_rms_sum += energy;
            }
        } else {
            round3_rms_sum += energy;
        }
    }

    let r1_rms = (round1_rms_sum / (750.0 * 256.0)).sqrt();
    let r2_downbeat_rms = (round2_downbeat_rms_sum / (180.0 * 256.0)).sqrt();
    let r2_rms = (round2_rms_sum / (750.0 * 256.0)).sqrt();
    let r3_rms = (round3_rms_sum / (750.0 * 256.0)).sqrt();

    assert!(r1_rms > 0.02, "Round 1 must be audible (got {r1_rms})");
    assert!(
        r2_downbeat_rms > 0.02,
        "Round 2 downbeat [0.0..1.0) must NOT be silent after mid-loop hot_reload (got {r2_downbeat_rms})"
    );
    assert!(
        r2_rms > 0.02,
        "Round 2 full loop must be audible (got {r2_rms})"
    );
    assert!(
        r3_rms > 0.02,
        "Round 3 full loop must be audible (got {r3_rms})"
    );
}

#[test]
fn test_cross_track_layer_clip_move_changes_rendered_sound_and_song_block() {
    let (instance, _dir) = create_test_instance();
    let initial_source = r#"
bpm: 120
automix: off
sub = PolySynth(waveform: #sine, cutoff: 110hz, res: 0.1)
lead = PolySynth(waveform: #saw, cutoff: 8khz, res: 0.4)

#intro 1bar {
    sub [C2 C2 C2 C2].vel(0.95)
}

song {
    #intro
}
"#;
    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_source.to_string(),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadScript error: {load_resp:?}"
    );

    // Move `sub_intro` from `sub` (Bar 1) onto `lead` at Bar 2!
    let move_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MoveArrangementClip {
            track_id: "sub".to_string(),
            clip_id: "sub_intro".to_string(),
            new_start_bar: 2.0,
            target_track_id: Some("lead".to_string()),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: updated_code,
        studio_state: Some(st),
        ..
    } = move_resp
    else {
        panic!(
            "Expected DocumentUpdated after cross-track MoveArrangementClip, got: {move_resp:?}"
        );
    };

    let norm_code = updated_code
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        norm_code.contains("lead 2 #lead_intro_clip")
            && norm_code.contains("sub 1 _ dur: 1bar")
            && updated_code.contains("lead [C2 C2 C2 C2].vel(0.95)"),
        "Updated song block must place retargeted clip on target track 'lead' at bar 2:\n{updated_code}"
    );
    assert!(
        st.metadata
            .arrangement_clips
            .get("sub")
            .is_none_or(|c| c.is_empty()),
        "Source track 'sub' must no longer have sub_intro clip after moving to 'lead'"
    );
    assert!(
        st.metadata
            .arrangement_clips
            .get("lead")
            .is_some_and(|c| c.iter().any(|clip| (clip.start_bar - 2.0).abs() < 1e-3)),
        "Target track 'lead' must have the moved clip at bar 2"
    );

    // Compile and verify audio: Bar 1 (beats 0..4) must be silent, Bar 2 (beats 4..8) must play on `lead`!
    let graph = tonalang::compile(&updated_code).graph.expect("valid graph");
    assert!(
        graph
            .events
            .iter()
            .all(|e| e.event_type != "note_on" || e.target_id == "lead"),
        "All note_on events must now target 'lead' instead of 'sub', got: {:?}",
        graph.events
    );
    let mut rt = tonalang::runtime::AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    rt.play();
    let (bar1_l, _) = rt.process_block(88_000); // ~1.83s (inside Bar 1)
    let (_, _) = rt.process_block(16_000); // cross into Bar 2 (past 2.0s = 96,000 samples)
    let (bar2_l, _) = rt.process_block(64_000); // inside Bar 2

    let bar1_rms =
        (bar1_l.iter().map(|&s| f64::from(s * s)).sum::<f64>() / bar1_l.len() as f64).sqrt();
    let bar2_rms =
        (bar2_l.iter().map(|&s| f64::from(s * s)).sum::<f64>() / bar2_l.len() as f64).sqrt();
    assert!(
        bar1_rms < 1e-4,
        "Bar 1 must be silent after moving clip from bar 1 to bar 2 (got rms={bar1_rms})"
    );
    assert!(
        bar2_rms > 0.02,
        "Bar 2 must play audibly on target track 'lead' (got rms={bar2_rms})"
    );
}

#[test]
fn test_native_tona_loop_markers_and_entry_point() {
    let source = r#"
bpm: 120
kick = Drum(#kick, punch: 0.9)
lead = PolySynth(waveform: #saw, cutoff: 2.4khz)

#intro 1bar {
    kick [x _ _ _]
}

#drop 1bar {
    kick [X X X X]
    lead [C4 E4 G4 C5].vel(0.95)
}

song {
    #intro
    #drop
    marker 2 "entry"
    loop 2..3
}
"#;
    let graph = tonalang::compile(source).graph.expect("compiled graph");
    assert!(
        (graph.entry_beat - 4.0).abs() < 1e-6,
        "marker 2 \"entry\" must set entry_beat to 4.0 (Bar 2), got {}",
        graph.entry_beat
    );
    assert_eq!(
        graph.loop_region_beats,
        Some((4.0, 8.0)),
        "loop 2..3 must set loop_region_beats to Some((4.0, 8.0))"
    );
    assert!(graph.loop_enabled);

    let mut rt = tonalang::runtime::AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    assert!(
        (rt.current_beat - 4.0).abs() < 1e-6,
        "AudioRuntime::load_graph must start at entry_beat (4.0), got {}",
        rt.current_beat
    );
    // Render 2 full loop cycles of [4.0..8.0) (2 * 96,000 samples) and verify playhead stays in [4.0, 8.0)
    for _ in 0..1600 {
        let (blk_l, blk_r) = rt.render_live_block(128);
        assert_eq!(blk_l.len(), blk_r.len());
        assert!(
            rt.current_beat >= 4.0 - 1e-4 && rt.current_beat <= 8.0 + 1e-4,
            "Playhead must stay within native song loop 2..3 [4.0, 8.0), got {}",
            rt.current_beat
        );
    }
}

#[test]
fn test_sampler_slice_playback_with_builtin_fallback_and_registered_pcm() {
    let source = r#"
bpm: 120
automix: off
brk = Sample("@drums/snare.wav").slice(16)

#intro 1bar {
    brk [0 2 4 6.rev  7(pitch: +5semitones) 1 3 5].vel(0.95)
}
"#;
    let res = tonalang::compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected sampler diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled sampler graph");
    let mut rt = tonalang::runtime::AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    rt.play();

    let (left, right) = rt.process_block(48_000);
    let rms = (left
        .iter()
        .zip(right.iter())
        .map(|(&l, &r)| f64::from(l * l + r * r))
        .sum::<f64>()
        / (left.len() as f64 * 2.0))
        .sqrt();
    assert!(
        rms > 0.01,
        "Sampler with .slice(16) and slice pattern [0 2 4 6.rev 7(pitch: +5semitones) ...] must render real audio (got rms={rms})"
    );

    // Verify multi-sample isolation: registering a silent custom buffer for "silent_custom.wav"
    // must NOT clobber `brk = Sample("@drums/snare.wav")` with `silent_custom.wav`!
    let mut rt_multi = tonalang::runtime::AudioRuntime::new(48_000.0);
    rt_multi.register_sample("silent_custom.wav", vec![0.0_f32; 24_000], 48_000.0, 1);
    let graph2 = tonalang::compile(source)
        .graph
        .expect("compiled sampler graph 2");
    rt_multi.load_graph(graph2, false);
    rt_multi.play();
    let (left2, right2) = rt_multi.process_block(48_000);
    let rms2 = (left2
        .iter()
        .zip(right2.iter())
        .map(|(&l, &r)| f64::from(l * l + r * r))
        .sum::<f64>()
        / (left2.len() as f64 * 2.0))
        .sqrt();
    assert!(
        rms2 > 0.01,
        "Unrelated sample_bank entry 'silent_custom.wav' must not override Sample('@drums/snare.wav') (got rms2={rms2})"
    );
}
