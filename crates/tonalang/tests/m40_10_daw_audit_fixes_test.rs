//! Gate R regression tests for the Nov 2026 DAW AV audit Rust fixes (`M40.10`):
//! - Empty `#groove {}` / `#drop {}` sections emit zero fake clips.
//! - Live-coding hot-reload triggers equal-power crossfade without audio spikes.
//! - `read_workspace_file` & `query_module_registry` accept optional arguments.
//! - `stream_agy_bridge_response_handle` propagates `agy_bridge::StreamError` for fallback.
//! - `spawn_instrument_in_script` populates empty `song { }` and spawns audible tracks.

use tonalang::{
    compile,
    ffi_clip_derivation::{derive_arrangement_slice, extract_clips_from_source_for_track},
    lens::{extract_document_lens_with_compile_result, spawn_instrument_in_script},
    runtime::AudioRuntime,
};

#[test]
fn empty_sections_emit_zero_fake_timeline_clips() {
    let src = "\
bpm: 124
kick = Drum(#kick)
bass = AcidBass(cutoff: 720hz, res: 0.62)

#intro 4bars {
    kick [x _ _ _] * 4
    bass [C2 _ C2 _ Eb2 _ G2 _]
}

#groove 4bars {
}

#drop 4bars {
}

song {
    1 #intro
    5 #groove
    9 #drop
}
";
    let compiled = compile(src);
    let lens = extract_document_lens_with_compile_result(src, &compiled);

    for track in ["kick", "bass"] {
        let clips = extract_clips_from_source_for_track(track, src, &lens, compiled.graph.as_ref());
        assert_eq!(
            clips.len(),
            1,
            "track '{track}' must only have 1 clip (#intro), not fake clips on empty #groove/#drop: {clips:?}"
        );
        assert!(
            clips[0].label.contains("#intro"),
            "expected #intro clip, got {:?}",
            clips[0].label
        );
    }

    let ast = compiled.ast.as_ref().expect("compiled AST");
    let slice = derive_arrangement_slice(src, ast);
    assert!(
        slice.clips.iter().all(|c| c.start_beat < 16.0),
        "empty #groove/#drop bars (>= 16.0 beats) must not emit clips: {:?}",
        slice.clips
    );
}

#[test]
fn live_coding_hot_reload_crossfades_topology_and_immediate_swaps() {
    let src_v1 = "\
bpm: 122
bass = PolySynth(waveform: #saw, cutoff: 1400hz)
#main 2bars {
    bass [C2:2 Eb2:2 G2:2 Bb2:2]
}
";
    let src_v2 = "\
bpm: 122
bass = PolySynth(waveform: #saw, cutoff: 1800hz)
pad = PolySynth(waveform: #saw, cutoff: 900hz)
#main 2bars {
    bass [C2:2 Eb2:2 G2:2 Bb2:2]
    pad [C3:2 Eb3:2 G3:2 Bb3:2]
}
";
    let c1 = compile(src_v1);
    let g1 = c1
        .graph
        .unwrap_or_else(|| panic!("graph v1 diags: {:?}", c1.diagnostics));
    let c2 = compile(src_v2);
    let g2 = c2
        .graph
        .unwrap_or_else(|| panic!("graph v2 diags: {:?}", c2.diagnostics));

    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(g1, false);
    rt.play();

    let mut left = vec![0.0_f32; 512];
    let mut right = vec![0.0_f32; 512];
    for _ in 0..40 {
        rt.process(&mut left, &mut right);
    }
    let last_l_before = *left.last().unwrap_or(&0.0);
    let last_r_before = *right.last().unwrap_or(&0.0);

    rt.hot_reload_quantized(g2, 0.0);
    assert!(
        rt.wire_crossfade.is_some(),
        "topology/immediate hot reload while running must arm wire_crossfade"
    );

    let mut after_l = vec![0.0_f32; 512];
    let mut after_r = vec![0.0_f32; 512];
    rt.process(&mut after_l, &mut after_r);

    let boundary_jump = (after_l[0] - last_l_before)
        .abs()
        .max((after_r[0] - last_r_before).abs());
    assert!(
        boundary_jump < 0.25,
        "hot-reload boundary jump too large (click): {boundary_jump}"
    );
}

#[test]
fn spawn_instrument_into_empty_song_block_creates_clean_empty_lane_and_renders_when_sequenced() {
    let src = r#"bpm: 124
#intro 4bars {
}
song {
}
"#;
    let spawned = spawn_instrument_in_script(src, "clap", "ClapSynth").expect("spawn clap");
    assert!(
        spawned.new_source.contains("clap = Drum(#clap"),
        "expected clap declaration:\n{}",
        spawned.new_source
    );
    assert!(
        !spawned.new_source.contains("clap ["),
        "new track must not prefill unsolicited notes:\n{}",
        spawned.new_source
    );
    let sequenced = spawned
        .new_source
        .replace(
            "#intro 4bars {\n}",
            "#intro 4bars {\n    clap [X _ _ _] * 4\n}",
        )
        .replace("song {\n}", "song {\n    1 #intro\n}");
    let compiled = compile(&sequenced);
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(2.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .copied()
        .fold(0.0_f32, |a, b| a.max(b.abs()));
    assert!(
        peak > 0.02,
        "expected audible render once sequenced, peak={peak}\nsrc:\n{sequenced}"
    );
}

#[cfg(feature = "server")]
#[tokio::test]
async fn agent_tools_accept_optional_args_and_stream_propagates_errors() {
    use llm_tool::{RustTool, ToolContext};
    use tonalang::{
        agent_bootstrap::{AgentStreamEvent, stream_agy_bridge_response_handle},
        agent_tools::{
            QueryModuleRegistry, ReadWorkspaceFile, StudioWorkspaceState,
            set_active_workspace_state,
        },
    };

    set_active_workspace_state(StudioWorkspaceState::new(
        String::from(
            r#"bpm: 120
kick = Drum(#kick)
"#,
        ),
        1,
    ));

    let ctx = ToolContext::default();
    let read_params: <ReadWorkspaceFile as RustTool>::Params =
        serde_json::from_str(r#"{"path":"main.tona"}"#).expect("valid read params");
    let read_res = ReadWorkspaceFile
        .call(read_params, &ctx)
        .await
        .expect("read_workspace_file with omitted start_line/end_line");
    assert!(
        format!("{read_res:?}").contains("kick = Drum(#kick)"),
        "expected full file contents, got {read_res:?}"
    );

    let reg_params: <QueryModuleRegistry as RustTool>::Params =
        serde_json::from_str(r#"{"query":"reverb"}"#).expect("valid reg params");
    let reg_res = QueryModuleRegistry
        .call(reg_params, &ctx)
        .await
        .expect("query_module_registry with omitted category");
    assert!(
        format!("{reg_res:?}").contains("Reverb"),
        "expected Reverb match, got {reg_res:?}"
    );

    let (writer, handle) = agy_bridge::streaming::channel();
    let writer_task = tokio::spawn(async move {
        writer
            .send_error(agy_bridge::streaming::StreamError::with_http_code(
                "backend 500",
                500,
            ))
            .await
            .expect("send stream error");
    });
    let mut saw_error_event = false;
    let stream_res = stream_agy_bridge_response_handle("turn-err-test", handle, |ev| {
        if matches!(ev, AgentStreamEvent::TurnError { .. }) {
            saw_error_event = true;
        }
    })
    .await;
    writer_task.await.expect("writer task join");
    assert!(
        stream_res.is_err(),
        "stream_agy_bridge_response_handle must return Err on StreamError, got {stream_res:?}"
    );
    assert!(saw_error_event, "expected TurnError stream event");
}

#[test]
fn collab_ws_disconnect_evicts_peer_presence_and_starter_groove_is_studio_grade() {
    use tonalang::{
        DEFAULT_INITIAL_SCRIPT,
        analysis::AudioAnalyzer,
        collab::{CollabServerEvent, CollabSessionManager, PeerPresenceUpdate},
        compile,
        runtime::AudioRuntime,
    };

    let tmp_dir = std::env::temp_dir().join(format!(
        "tona_ws_evict_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_nanos()
    ));
    let mgr = CollabSessionManager::with_storage(&tmp_dir).expect("collab storage");
    let (sub_a, _view_a, rx_a) = mgr.subscribe_session_with_id("room_evict").expect("sub a");
    let (sub_b, _view_b, _rx_b) = mgr.subscribe_session_with_id("room_evict").expect("sub b");
    let peers = mgr
        .upsert_peer_presence(
            "room_evict",
            PeerPresenceUpdate {
                peer_id: "peer_ghost",
                identity: Some(("Ghost", "#00E5FF")),
                cursor_byte: 0,
                active_section: None,
                active_instrument: Some(String::from("lead")),
            },
        )
        .expect("upsert");
    assert_eq!(peers.len(), 1);
    while rx_a.try_recv().is_ok() {}

    mgr.disconnect_session_subscriber("room_evict", sub_b, Some("peer_ghost"));
    let ev = rx_a
        .try_recv()
        .expect("broadcast PeerPresenceUpdated on disconnect");
    match ev {
        CollabServerEvent::PeerPresenceUpdated { peers } => assert_eq!(peers.len(), 0),
        other => panic!("expected PeerPresenceUpdated, got {other:?}"),
    }
    mgr.disconnect_session_subscriber("room_evict", sub_a, None);
    let _rm = std::fs::remove_dir_all(&tmp_dir);

    let compiled = compile(DEFAULT_INITIAL_SCRIPT);
    assert!(
        compiled.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("starter graph");
    let bpm = graph.bpm;
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    let (l, r) = rt.render_offline(8.0);
    let report = AudioAnalyzer::new(48_000.0).analyze(&l, &r, bpm);
    let unexpected_diags: Vec<&String> = report
        .diagnostics
        .iter()
        .filter(|d| {
            !d.starts_with("PASS:")
                && !d.starts_with("TONAL: dull")
                && !d.starts_with("TONAL: no_air")
        })
        .collect();
    assert!(
        report.verdict().starts_with("PASSED") && unexpected_diags.is_empty(),
        "Default starter diagnostics: verdict='{}', unexpected: {:?}, all: {:?}",
        report.verdict(),
        unexpected_diags,
        report.diagnostics
    );
    assert_eq!(report.clipping_samples_count, 0);
    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
}
