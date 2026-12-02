use super::*;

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
        r#"// song { fake comment brace
bpm: 128
kick = Drum(#kick)
bass = Saw(cutoff: 400hz)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    bass [C2:4 C2:4 C2:4 C2:4]
}

#drop 4bars {
    kick [X _ x _  X _ x _  X _ x _  X _ x _]
    bass [C2:2 Eb2:2 G1:4 C2:8]
}

song {
    kick  1  #intro  dur: 4bars
    bass  1  #intro  dur: 4bars
}
"#,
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
        r#"bpm: 128
kick = Drum(#kick)

#main 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}

song {
    #main
    master.eq_high_gain  1: -3.5db
}
"#,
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
        r#"bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1500hz, attack: 2ms, decay: 100ms, sustain: 0.9, release: 20ms)

#intro 2bars {
    lead [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}

#drop 2bars {
    lead [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}

song {
    #intro
    #drop
}
"#,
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
        r#"bpm: 120
lead = Synth(waveform: #saw, cutoff: 2000hz, attack: 2ms, sustain: 0.9, release: 120ms)
bass = Synth(waveform: #triangle, cutoff: 900hz, attack: 2ms, sustain: 0.9, release: 120ms)
send_1 = Reverb(room: 0.8, mix: 1)
send_2 = Delay(time: 250ms, feedback: 0.3, mix: 1)

mix {
    lead    -12db
    bass    -6db
    send_1  -6db
    send_2  -6db
}

#main 1bar {
    lead [A4 A4 A4 A4  A4 A4 A4 A4  A4 A4 A4 A4  A4 A4 A4 A4]
    bass [A2 A2 A2 A2  A2 A2 A2 A2  A2 A2 A2 A2  A2 A2 A2 A2]
}

song {
    #main
}
"#,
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
        code: format_script(
            r#"bpm: 120
vox = Audio()

song {
    loop 1..5
}
"#,
        ),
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
            r#"bpm: 85
kick = Drum(#kick)

#main 4bars {
    kick.four()
}

song {
    #main
}
"#,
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
                r#"bpm: 72
pad = PolySynth(waveform: #sine)

#main 2bars {
    pad [C4:16 | G3:16]
}

song {
    #main
}
"#,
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
        r#"bpm: 132
meter: 5/4
root: C3
scale: #minor

#main 1bar { }

song {
    #main
}
"#,
    );
    ws.upsert_track_with_path(
        "vox",
        "Vocal Stem",
        "#FF4081",
        "tracks/vox.tona",
        r#"vox = Audio(warp: #complex)

mix {
    vox  -6db  pan: -0.35  mute
}

song {
    vox  1  "audio/vocals/hook.wav"  dur: 1bar
}
"#,
    );
    ws.upsert_track_with_path(
        "kick",
        "Kick",
        "#F43F5E",
        "tracks/kick.tona",
        r#"kick = Drum(#kick)

mix {
    kick  -3db  pan: 0.15
}

#main {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
"#,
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
