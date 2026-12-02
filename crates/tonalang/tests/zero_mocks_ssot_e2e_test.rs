//! End-to-End Integration Tests for Rust SSOT Zero-Mock Clip/Metadata Derivation,
//! `jj` Named Snapshots & 3-Way Merge Conflict Auditioning, Universal Deep Links (`t=1m12s`),
//! Style Mutation, Custom `.wav` + Mipmap Waveform Pyramids, `.tona` v3 Bundles,
//! Audio Route Manager (`64`-sample de-click + A2DP Guard), Spatial Head-Tracking, and 3-Tier Remote VST.

#![cfg(feature = "server")]

use std::path::PathBuf;

use audio_engine::{
    engine::rt_os::{BUILTIN_MIC_A2DP_GUARD_DEVICE, HEADPHONE_UNPLUG_BANNER},
    graph::RenderSubsystemMask,
};
use tonalang::{
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_clip_derivation::derive_project_metadata_from_workspace,
    ffi_studio_state::StudioDomainEvent,
    workspace::{DeepLinkMode, TONA_BUNDLE_MAGIC_V3, TonaDeepLink, TonaWorkspace},
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "tona_zero_mocks_{tag}_{}_{nanos}",
        std::process::id()
    ))
}

fn cleanup_temp_dir(path: &std::path::Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

fn assert_studio_ok(resp: &StudioBridgeResponse) {
    assert!(
        !matches!(resp, StudioBridgeResponse::Error { .. }),
        "Unexpected StudioBridgeResponse::Error: {resp:?}"
    );
}

fn build_test_wav_16bit_mono(sample_rate: u32, num_samples: usize, freq_hz: f32) -> Vec<u8> {
    let data_bytes = (num_samples * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + num_samples * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1_u16.to_le_bytes()); // 1 channel
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes()); // block align
    out.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_samples {
        let phase = 2.0 * core::f32::consts::PI * freq_hz * (i as f32) / (sample_rate as f32);
        let sample_i16 = (phase.sin() * 24_000.0).round() as i16;
        out.extend_from_slice(&sample_i16.to_le_bytes());
    }
    out
}

#[test]
fn test_arrangement_clips_derived_from_ast_sections_and_sequences_not_hardcoded_3_clips() {
    let dir = unique_temp_dir("ast_clips");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let custom_script = r"
bpm: 132
root: F2
scale: #minor

sub = PolySynth(waveform: #saw, cutoff: 620hz, res: 0.40)

#intro 4bars {
    sub [F2 _ Ab2 _  C3 _ Eb3 _].vel(0.88)
}

#drop 8bars {
    sub [F2 F2 Ab2 C3  Db3 C3 Ab2 G2].vel(0.95)
}
";

    let resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(custom_script),
        quantized: false,
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(state),
        ..
    } = resp
    else {
        panic!("Expected DocumentUpdated with studio_state");
    };

    let sub_clips = state
        .metadata
        .arrangement_clips
        .get("sub")
        .expect("sub clips derived from AST");
    assert_eq!(
        sub_clips.len(),
        2,
        "2 AST sections (#intro 4bars, #drop 8bars) must derive 2 clips, not 3 hardcoded clips"
    );
    assert_eq!(sub_clips[0].clip_id, "sub_intro");
    assert!((sub_clips[0].start_bar - 1.0).abs() < 1e-6);
    assert!((sub_clips[0].length_bars - 4.0).abs() < 1e-6);
    assert!(sub_clips[0].label.contains("#intro"));

    assert_eq!(sub_clips[1].clip_id, "sub_drop");
    assert!((sub_clips[1].start_bar - 5.0).abs() < 1e-6);
    assert!((sub_clips[1].length_bars - 8.0).abs() < 1e-6);
    assert!(sub_clips[1].label.contains("#drop"));

    // Baseline automation points are derived from `cutoff: 620hz` -> (620 - 40) / 4000 = 0.145
    let derived_intro_pts: Vec<f64> = sub_clips[0]
        .automation_points
        .iter()
        .map(|p| p.normalized_value)
        .collect();
    assert_eq!(derived_intro_pts, vec![0.145, 0.145]);
    assert_ne!(derived_intro_pts, vec![0.25, 0.78, 0.42, 0.88]);

    // Dispatch canonical clip automation point edits and verify persistence into `song { }`
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::UpdateClipAutomationPoint {
                track_id: String::from("sub"),
                clip_id: String::from("sub_intro"),
                point_index: 0,
                beat_offset: 0.0,
                normalized_value: 0.15,
                curve_to_next: Some(String::from("sCurve")),
                tension: None,
            },
        }),
    );
    let auto_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpdateClipAutomationPoint {
            track_id: String::from("sub"),
            clip_id: String::from("sub_intro"),
            point_index: 1,
            beat_offset: 1.0,
            normalized_value: 0.92,
            curve_to_next: Some(String::from("linear")),
            tension: None,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: updated_code,
        studio_state: Some(updated_state),
        ..
    } = auto_resp
    else {
        panic!("Expected DocumentUpdated after UpdateClipAutomationPoint");
    };
    assert!(updated_code.contains("sub.gain"));
    let intro_pts: Vec<f64> = updated_state.metadata.arrangement_clips["sub"][0]
        .automation_points
        .iter()
        .map(|p| p.normalized_value)
        .collect();
    assert_eq!(intro_pts, vec![0.15, 0.92]);

    cleanup_temp_dir(&dir);
}

#[test]
fn test_project_metadata_derived_from_workspace_without_hardcoded_comment_pins_or_fake_tempo_nodes()
{
    let master_src = r#"bpm: 124
root: D3
scale: #dorian
use "tracks/01_drums.tona"
use "tracks/02_bass.tona"
"#;
    let mut tracks = std::collections::BTreeMap::new();
    tracks.insert(
        String::from("tracks/01_drums.tona"),
        String::from(
            r#"kick = Sample("samples/kick_909.wav")
kick.four()
"#,
        ),
    );
    tracks.insert(
        String::from("tracks/02_bass.tona"),
        String::from(
            r#"sub = PolySynth(waveform: #saw, cutoff: 380hz)
#loop_sec 2bars {
    sub [D2 F2 A2 C3]
}
"#,
        ),
    );
    let ws = TonaWorkspace::from_bare_sources(String::from(master_src), tracks);
    let meta = derive_project_metadata_from_workspace(master_src, &ws, None);

    assert!(
        meta.comment_pins.is_empty(),
        "Fresh workspace without @pin annotations must have 0 fake comment pins, got {:?}",
        meta.comment_pins
    );
    assert_eq!(
        meta.master_tempo_map.len(),
        1,
        "Fresh workspace without tempo_ramp calls must have 1 initial tempo node from bpm: 124"
    );
    assert!((meta.master_tempo_map[0].bpm - 124.0).abs() < 1e-6);
    assert_eq!(meta.master_tempo_map[0].time_signature, "4/4");
    assert!(
        meta.sample_cas_refs.contains_key("samples/kick_909.wav"),
        "Expected samples/kick_909.wav extracted from track source"
    );
    assert!(
        !meta
            .sample_cas_refs
            .contains_key("samples/drum_break_120bpm.wav"),
        "Must not contain hardcoded samples/drum_break_120bpm.wav"
    );
}

#[test]
fn test_jj_named_snapshot_bookmark_creation_and_checkout_restores_full_studio_state() {
    let dir = unique_temp_dir("jj_named_snap");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let v1_code = r#"bpm: 122
sub = PolySynth(waveform: #sine, cutoff: 310hz, res: 0.25)
#intro 4bars {
    sub [C2 C2 G2 C2]
}
"#;
    assert_studio_ok(&instance.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(v1_code),
        quantized: false,
    }));
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::SetTrackMix {
                track_id: String::from("sub"),
                volume_db: Some(-4.5),
                pan: None,
                muted: None,
                soloed: None,
                armed: None,
                send_reverb: None,
                send_delay: None,
                output_bus: None,
            },
        }),
    );

    // Save named snapshot "v1_clean"
    let snap_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjCreateNamedSnapshot {
            bookmark_name: String::from("v1_clean"),
            description: String::from("Baseline clean mix"),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: saved_v1_code,
        studio_state: Some(snap_state),
        ..
    } = snap_resp
    else {
        panic!("Expected DocumentUpdated after JjCreateNamedSnapshot");
    };
    assert!(
        snap_state
            .jj_snapshots
            .iter()
            .any(|s| s.bookmark_name == "v1_clean" && s.description == "Baseline clean mix"),
        "Expected v1_clean in jj_snapshots: {:?}",
        snap_state.jj_snapshots
    );

    // Mutate script and mixer heavily (V2)
    let v2_code = r#"bpm: 150
sub = PolySynth(waveform: #saw, cutoff: 2.4khz, res: 0.25)
#intro 4bars {
    sub [F2 F2 Ab2 C3]
}
"#;
    assert_studio_ok(&instance.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(v2_code),
        quantized: false,
    }));
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::SetTrackMix {
                track_id: String::from("sub"),
                volume_db: Some(3.0),
                pan: None,
                muted: None,
                soloed: None,
                armed: None,
                send_reverb: None,
                send_delay: None,
                output_bus: None,
            },
        }),
    );

    // Checkout "v1_clean" and verify full restoration
    let checkout_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjCheckoutRevision {
            target_rev: String::from("v1_clean"),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: restored_code,
        studio_state: Some(restored_state),
        ..
    } = checkout_resp
    else {
        panic!("Expected DocumentUpdated after JjCheckoutRevision");
    };
    assert_eq!(restored_code, saved_v1_code);
    let sub_mix = restored_state
        .metadata
        .track_mix_states
        .iter()
        .find(|t| t.track_id == "sub")
        .expect("sub mix state");
    assert!((sub_mix.volume_db - -4.5).abs() < 1e-5);

    cleanup_temp_dir(&dir);
}

#[test]
fn test_deep_link_parser_supports_time_minute_second_beat_bar_track_rev_and_roundtrips() {
    let uri = "https://studio.tona.internal/s/live8f4a2c1e?rev=kpqxywonmtvr&track=02_bass&t=1m12s&bar=17.2&pin=pin_1&mode=fork";
    let link = TonaDeepLink::parse(uri).expect("Parse full deep link");
    assert_eq!(link.session_hash, "live8f4a2c1e");
    assert_eq!(link.rev.as_deref(), Some("kpqxywonmtvr"));
    assert_eq!(link.track.as_deref(), Some("02_bass"));
    assert_eq!(link.time_seconds, Some(72.0));
    assert_eq!(link.bar, Some(17.2));
    assert_eq!(link.pin.as_deref(), Some("pin_1"));
    assert_eq!(link.mode, DeepLinkMode::Fork);

    let roundtripped = TonaDeepLink::parse(&link.to_uri()).expect("Roundtrip deep link");
    assert_eq!(roundtripped, link);

    // Verify time-only deep link resolution at 120 BPM (1m12s = 72s = 144 beats)
    let time_link =
        TonaDeepLink::parse("tona://s/live8f4a2c1e?t=1m12s&track=02_bass").expect("Time link");
    assert_eq!(time_link.resolve_target_beat(120.0), Some(144.0));

    // Verify min/sec query parameters and #fragment syntax
    let frag_link =
        TonaDeepLink::parse("http://localhost:8080/#s=99aabbccdde0&min=1&sec=15&beat=32.5")
            .expect("Fragment link");
    assert_eq!(frag_link.session_hash, "99aabbccdde0");
    assert_eq!(frag_link.time_seconds, Some(75.0));
    assert_eq!(frag_link.beat, Some(32.5));
    assert_eq!(frag_link.resolve_target_beat(128.0), Some(32.5));

    // ApplyDeepLink via StudioDomainEvent
    let dir = unique_temp_dir("deep_link_apply");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");
    let apply_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ApplyDeepLink {
            uri: String::from("tona://s/live8f4a2c1e?track=02_bass&beat=16.0&mode=fork"),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(st),
        ..
    } = apply_resp
    else {
        panic!("Expected DocumentUpdated from ApplyDeepLink");
    };
    assert_eq!(st.active_track_id.as_deref(), Some("02_bass"));
    assert_eq!(st.active_track_file, "tracks/02_bass.tona");
    assert_eq!(st.deep_link_mode, "fork");
    assert!(st.current_beat >= 16.0);

    cleanup_temp_dir(&dir);
}

#[test]
fn test_mutate_track_style_and_custom_wav_loader_and_mipmap_waveform_pyramid_via_ffi() {
    let dir = unique_temp_dir("style_wav_pyramid");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let style_resp = instance.execute_command(StudioBridgeRequest::MutateTrackStyle {
        track_id: None,
        humanize_pct: 65.0,
        harmonic_tension_pct: 70.0,
        strum_ms: 18.0,
        euclidean_density: 5,
        syncopation_pct: 40.0,
    });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = style_resp else {
        panic!("Expected DocumentUpdated from MutateTrackStyle, got: {style_resp:?}");
    };
    // Euclidean density is written as the canonical `x(k, n)` step (SPEC Appendix B removes
    // `euclid(k, n)` and `%` literals).
    assert!(
        code.contains("[x(5, 16)]"),
        "Mutated script must contain style mutation markers: {code}"
    );

    let wav_bytes = build_test_wav_16bit_mono(48_000, 8_192, 440.0);
    let wav_resp = instance.execute_command(StudioBridgeRequest::LoadCustomSampleWav {
        sample_name: String::from("samples/custom_sine.wav"),
        wav_bytes,
    });
    let StudioBridgeResponse::WaveformPyramidReady {
        track_id,
        sha256_hex,
        total_frames,
        pyramid,
        ..
    } = wav_resp
    else {
        panic!("Expected WaveformPyramidReady from LoadCustomSampleWav");
    };
    assert_eq!(track_id, "samples/custom_sine.wav");
    assert!(sha256_hex.is_some());
    assert_eq!(total_frames, 8_192);
    assert!(!pyramid.channels.is_empty(), "expected non-empty");
    assert_eq!(pyramid.channels[0].level1_16.len(), 8_192 / 16);
    assert_eq!(pyramid.channels[0].level2_256.len(), 8_192 / 256);
    assert_eq!(pyramid.channels[0].level3_4096.len(), 8_192 / 4_096);
    assert!(pyramid.channels[0].level1_16[0].max_peak > 0.1);

    let synth_pyr_resp = instance.execute_command(StudioBridgeRequest::GetMipmapWaveformPyramid {
        track_id: String::from("02_bass"),
        duration_beats: Some(2.0),
    });
    let StudioBridgeResponse::WaveformPyramidReady {
        pyramid: synth_pyr, ..
    } = synth_pyr_resp
    else {
        panic!("Expected WaveformPyramidReady from GetMipmapWaveformPyramid");
    };
    assert_eq!(synth_pyr.channels.len(), 2);
    assert!(
        synth_pyr.channels[0]
            .level1_16
            .iter()
            .any(|b| b.max_peak > 0.01)
    );

    cleanup_temp_dir(&dir);
}

#[test]
fn test_video_subsystem_mask_disables_gpu_video_passes_and_seekable_tona_v3_export_import() {
    let dir = unique_temp_dir("video_v3_bundle");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let disable_resp =
        instance.execute_command(StudioBridgeRequest::SetVideoSubsystemEnabled { enabled: false });
    let StudioBridgeResponse::AudioRouteStatus {
        video_subsystem_enabled,
        video_dispatch_count,
        subsystem_mask_bits,
        ..
    } = disable_resp
    else {
        panic!("Expected AudioRouteStatus");
    };
    assert!(!video_subsystem_enabled);
    assert_eq!(video_dispatch_count, 0);
    assert_eq!(
        subsystem_mask_bits,
        RenderSubsystemMask::HEADLESS_AUDIO_ONLY.0
    );

    assert_studio_ok(
        &instance
            .execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 }),
    );
    let status_after_step = instance.execute_command(StudioBridgeRequest::GetAudioRouteStatus);
    let StudioBridgeResponse::AudioRouteStatus {
        video_dispatch_count: count_after_disabled_step,
        ..
    } = status_after_step
    else {
        panic!("Expected AudioRouteStatus");
    };
    assert_eq!(
        count_after_disabled_step, 0,
        "Audio-only mode must perform 0 GPU video dispatches"
    );

    // Export .tona v3 seekable bundle
    let export_resp = instance.execute_command(StudioBridgeRequest::ExportSeekableTonaBundleV3 {
        session_hash: None,
        revision: None,
    });
    let StudioBridgeResponse::TonaBundleV3Exported {
        bundle_bytes,
        toc_entry_count,
    } = export_resp
    else {
        panic!("Expected TonaBundleV3Exported");
    };
    assert!(bundle_bytes.starts_with(TONA_BUNDLE_MAGIC_V3));
    assert!(toc_entry_count >= 3);

    // Import into a second instance
    let dir2 = unique_temp_dir("video_v3_import");
    let instance2 = TonaNativeStudioInstance::new(48_000.0, dir2.clone()).expect("Create studio 2");
    let import_resp =
        instance2.execute_command(StudioBridgeRequest::ImportSeekableTonaBundleV3 { bundle_bytes });
    assert!(matches!(
        import_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    cleanup_temp_dir(&dir);
    cleanup_temp_dir(&dir2);
}

#[test]
fn test_audio_route_manager_headphone_unplug_64_sample_declick_and_bluetooth_a2dp_guard_via_ffi() {
    let dir = unique_temp_dir("audio_route_mgr");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::AudioRouteEvent {
                event_type: String::from("old_device_unavailable"),
                device_name: String::from("Default Studio Output"),
                input_device: None,
                is_bluetooth_a2dp: None,
                sample_rate: None,
                buffer_frames: None,
                channels: None,
                output_latency_ms: None,
            },
        }),
    );

    let unplug_status = instance.execute_command(StudioBridgeRequest::GetAudioRouteStatus);
    let StudioBridgeResponse::AudioRouteStatus {
        transport_state,
        status_banner,
        ..
    } = unplug_status
    else {
        panic!("Expected AudioRouteStatus after unplug");
    };
    assert_eq!(transport_state, "paused_by_headphone_unplug");
    assert_eq!(status_banner.as_deref(), Some(HEADPHONE_UNPLUG_BANNER));

    // Select Bluetooth A2DP output device and verify input device switches to BUILTIN_MIC_A2DP_GUARD_DEVICE
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::AudioRouteEvent {
                event_type: String::from("user_selected_device"),
                device_name: String::from("AirPods Max (A2DP)"),
                input_device: Some(String::from("AirPods Max Hands-Free")),
                is_bluetooth_a2dp: Some(true),
                sample_rate: Some(48_000),
                buffer_frames: Some(256),
                channels: Some(2),
                output_latency_ms: Some(110.0),
            },
        }),
    );

    let bt_status = instance.execute_command(StudioBridgeRequest::GetAudioRouteStatus);
    let StudioBridgeResponse::AudioRouteStatus {
        active_output_device,
        effective_input_device,
        is_bluetooth_a2dp_output,
        buffer_frames,
        ..
    } = bt_status
    else {
        panic!("Expected AudioRouteStatus after BT select");
    };
    assert_eq!(active_output_device, "AirPods Max (A2DP)");
    assert!(is_bluetooth_a2dp_output);
    assert_eq!(effective_input_device, BUILTIN_MIC_A2DP_GUARD_DEVICE);
    assert_eq!(buffer_frames, 256);

    cleanup_temp_dir(&dir);
}

#[test]
fn test_jj_three_way_merge_conflict_audition_on_cue_bus_and_one_tap_resolution() {
    let dir = unique_temp_dir("jj_merge_cue");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let base_code = r#"bpm: 128
sub = PolySynth(waveform: #saw, cutoff: 300hz, res: 0.25)
#drop 4bars {
    sub [C2 C2 Eb2 G2]
}
"#;
    let base_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(base_code),
        quantized: false,
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(base_state),
        ..
    } = base_resp
    else {
        panic!("Expected base state");
    };
    let base_cid = base_state.jj_working_copy_commit_id.clone();

    // Branch A: cutoff 400hz
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::JjCreateNamedSnapshot {
                bookmark_name: String::from("branch_a_start"),
                description: String::from("Branch A"),
            },
        }),
    );
    let side_a_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: base_code.replace("300hz", "400hz"),
        quantized: false,
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(side_a_state),
        ..
    } = side_a_resp
    else {
        panic!("Expected Side A state");
    };
    let side_a_cid = side_a_state.jj_working_copy_commit_id.clone();

    // Checkout base and create Branch B: cutoff 1600hz
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::JjCheckoutRevision {
                target_rev: base_cid.clone(),
            },
        }),
    );
    let side_b_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: base_code.replace("300hz", "1600hz"),
        quantized: false,
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(side_b_state),
        ..
    } = side_b_resp
    else {
        panic!("Expected Side B state");
    };
    let side_b_cid = side_b_state.jj_working_copy_commit_id.clone();

    // Trigger 3-way AST merge via MergeJjCommits
    let merge_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MergeJjCommits {
            base_commit_id: base_cid,
            side_a_commit_id: side_a_cid,
            side_b_commit_id: side_b_cid,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(merged_state),
        ..
    } = merge_resp
    else {
        panic!("Expected DocumentUpdated after MergeJjCommits");
    };
    assert_eq!(merged_state.active_conflicts.len(), 1);
    assert_eq!(merged_state.active_conflicts[0].file_path, "main.tona");
    assert!(
        merged_state.active_conflicts[0]
            .side_a_source
            .contains("400hz")
    );
    assert!(
        merged_state.active_conflicts[0]
            .side_b_source
            .contains("1600hz")
            || merged_state.active_conflicts[0]
                .side_b_source
                .contains("1.6khz")
    );

    let master_beat_before = merged_state.current_beat;

    // Audition Side 1 (1600hz / 1.6khz) on private Cue Bus (Outputs 3/4) without disturbing master beat
    let audition_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::AuditionMergeConflictSide {
            file_path: String::from("main.tona"),
            side_index: 1,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        telemetry,
        studio_state: Some(audition_state),
        ..
    } = audition_resp
    else {
        panic!("Expected DocumentUpdated after AuditionMergeConflictSide");
    };
    assert!(
        telemetry.peak_l > 0.001 || telemetry.rms_l > 0.0001,
        "Cue bus audition must render non-zero audio"
    );
    assert!(
        (audition_state.current_beat - master_beat_before).abs() < 1e-6,
        "Cue bus audition must not advance master lockstep playhead"
    );

    // One-tap resolution choosing Side 1 (1600hz / 1.6khz)
    let resolve_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ResolveMergeConflict {
            file_path: String::from("main.tona"),
            chosen_side_index: 1,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: resolved_code,
        studio_state: Some(resolved_state),
        ..
    } = resolve_resp
    else {
        panic!("Expected DocumentUpdated after ResolveMergeConflict");
    };
    assert!(resolved_state.active_conflicts.is_empty(), "expected empty");
    assert!(resolved_code.contains("1600hz") || resolved_code.contains("1.6khz"));

    // Derived `tracks/*.tona` stems follow the resolved `main.tona`: none stay conflicted in the
    // working-copy tree, and the persisted `sub` stem carries the chosen side's cutoff.
    let head = resolved_state
        .latest_sync_bundle
        .as_ref()
        .and_then(|bundle| bundle.commits.first())
        .expect("sync bundle must carry the working-copy commit");
    assert!(
        head.tree
            .files
            .iter()
            .all(|(path, merge)| !(path.starts_with("tracks/") && merge.is_conflicted())),
        "no derived track stem may remain conflicted after resolving main.tona"
    );
    let sub_stem = std::fs::read_to_string(dir.join("workspace/tracks/sub.tona"))
        .expect("resolved sub stem must be persisted");
    // Derived stems are emitted in canonical form (`SPEC.md` §18: `khz` at 1000 Hz and up), so
    // `1600hz` is formatted as `1.6khz`.
    assert!(
        sub_stem.contains("cutoff: 1.6khz"),
        "persisted sub stem must follow the resolved main.tona, got:\n{sub_stem}"
    );

    cleanup_temp_dir(&dir);
}

#[test]
fn test_spatial_binaural_ambisonics_head_tracking_rotates_sound_field() {
    let dir = unique_temp_dir("spatial_head_track");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let center_resp = instance.execute_command(StudioBridgeRequest::SetSpatialHeadTracking {
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        output_mode: Some(String::from("binaural")),
    });
    let StudioBridgeResponse::AudioRouteStatus {
        spatial_head_quaternion: q_center,
        spatial_left_right_rms: (l_center, r_center),
        ..
    } = center_resp
    else {
        panic!("Expected AudioRouteStatus for center head pose");
    };
    assert!((q_center.0 - 1.0).abs() < 1e-5);
    assert!((l_center - r_center).abs() < 1e-4);

    let rotated_resp = instance.execute_command(StudioBridgeRequest::SetSpatialHeadTracking {
        yaw_rad: 1.2,
        pitch_rad: 0.1,
        roll_rad: 0.0,
        output_mode: Some(String::from("7.1.4")),
    });
    let StudioBridgeResponse::AudioRouteStatus {
        spatial_head_quaternion: q_rot,
        spatial_output_mode,
        spatial_left_right_rms: (l_rot, r_rot),
        ..
    } = rotated_resp
    else {
        panic!("Expected AudioRouteStatus for rotated head pose");
    };
    assert_eq!(spatial_output_mode, "7.1.4");
    assert!((q_rot.0 - q_center.0).abs() > 0.05);
    assert!(
        (l_rot - r_rot).abs() > 0.01,
        "Rotating head yaw by 1.2 rad must shift binaural ILD balance: L={l_rot}, R={r_rot}"
    );

    cleanup_temp_dir(&dir);
}

#[test]
fn test_remote_vst_authority_session_tier1_live_and_tier2_idle_vstem_freeze_via_ffi() {
    let dir = unique_temp_dir("remote_vst");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("Create studio");

    let snap1 = instance.execute_command(StudioBridgeRequest::DispatchRemoteVstEvent {
        track_id: String::from("02_bass"),
        event_kind: String::from("param_automation"),
        index_or_note: Some(0),
        value: Some(0.82),
        active: Some(true),
        advance_micros: None,
    });
    let StudioBridgeResponse::RemoteVstSnapshot {
        active_tier,
        is_frozen,
        param_preview,
        ..
    } = snap1
    else {
        panic!("Expected RemoteVstSnapshot on Tier 1");
    };
    assert_eq!(active_tier, "tier1_live_stream");
    assert!(!is_frozen);
    assert!((param_preview[0] - 0.82).abs() < 1e-5);

    // Advance idle >= 500ms to trigger Tier 2 lossless .vstem freeze
    let snap2 = instance.execute_command(StudioBridgeRequest::DispatchRemoteVstEvent {
        track_id: String::from("02_bass"),
        event_kind: String::from("advance_idle"),
        index_or_note: None,
        value: None,
        active: None,
        advance_micros: Some(650_000),
    });
    let StudioBridgeResponse::RemoteVstSnapshot {
        active_tier: tier_after_idle,
        is_frozen: frozen_after_idle,
        frozen_vstem_hash,
        ..
    } = snap2
    else {
        panic!("Expected RemoteVstSnapshot on Tier 2");
    };
    assert_eq!(tier_after_idle, "tier2_frozen_vstem");
    assert!(frozen_after_idle);
    assert!(
        frozen_vstem_hash
            .as_deref()
            .is_some_and(|h| h.starts_with("sha256:")),
        "Expected sha256: digest on frozen .vstem container, got {frozen_vstem_hash:?}"
    );

    // Dispatch MIDI NoteOn and verify immediate unfreeze back to Tier 1
    let snap3 = instance.execute_command(StudioBridgeRequest::DispatchRemoteVstEvent {
        track_id: String::from("02_bass"),
        event_kind: String::from("midi_note"),
        index_or_note: Some(48),
        value: Some(0.95),
        active: Some(true),
        advance_micros: None,
    });
    let StudioBridgeResponse::RemoteVstSnapshot {
        active_tier: tier_unfrozen,
        is_frozen: frozen_unfrozen,
        ..
    } = snap3
    else {
        panic!("Expected RemoteVstSnapshot after MIDI unfreeze");
    };
    assert_eq!(tier_unfrozen, "tier1_live_stream");
    assert!(!frozen_unfrozen);

    cleanup_temp_dir(&dir);
}
