use super::*;

#[test]
fn test_comment_thread_creation_and_mentions() {
    let mut thread = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_01",
        session_hash: "7f3a9c2e",
        author_peer_id: "peer_alice",
        author_name: "Alice",
        author_color: "#38BDF8",
        start_beat: 4.0,
        end_beat: 8.0,
        track_id: Some(String::from("track_bass")),
        initial_message_markdown: "The low end clashes around 200Hz. @Agent please inspect.",
        timestamp_ms: 1_790_985_600_000,
    });

    assert_eq!(thread.status, CommentStatus::Open);
    assert_eq!(thread.messages[0].mentioned_peer_ids, alloc::vec!["Agent"]);

    let script = "bpm: 120\nsub = Synth(waveform: #saw)\nsub > out\n#main 4bars {\n    sub [C2:1bar Eb2:1bar G2:1bar Bb2:1bar]\n}\n";
    let preview = thread.render_and_attach_1bar_preview(script, 44_100.0);
    assert!(!preview.is_empty(), "expected non-empty");
    assert_eq!(
        thread.audio_preview_id.as_deref(),
        Some("preview_pin_01_4.0")
    );

    thread.add_reply(
        "pin_01_r1",
        "agent",
        "AI Co-Producer",
        "Carving 200 Hz with HighPass on the bass bus now.",
        1_790_985_610_000,
    );
    assert_eq!(thread.messages.len(), 2);

    thread.resolve();
    assert_eq!(thread.status, CommentStatus::Resolved);
}

#[test]
fn test_comment_pin_renders_warm_1bar_audio_snippet_and_syncs_via_ws() {
    let mut thread = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_warm_16",
        session_hash: "8a9b0c1d",
        author_peer_id: "peer_alice",
        author_name: "Alice",
        author_color: "#00E5FF",
        start_beat: 8.0,
        end_beat: 12.0,
        track_id: Some(String::from("02_bass")),
        initial_message_markdown: "Check the reverb tail entering Bar 3.",
        timestamp_ms: 1_790_985_700_000,
    });

    let track_src = "bpm: 120\nsub = PolySynth(waveform: #saw, cutoff: 1400hz, release: 250ms)\nhall = Reverb(size: 0.88, decay: 2.8s, mix: 0.45)\nsub > hall > out\n#main 1bar {\n    sub [C2 Eb2 G2 Bb2]/4\n}\n";
    let pcm = thread
        .render_warm_1bar_preview(track_src, 22_050.0)
        .expect("Render warm 1-bar preview");
    assert!(!pcm.is_empty(), "expected non-empty");
    let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / (pcm.len() as f32)).sqrt();
    assert!(
        rms > 1e-3,
        "Warm 1-bar comment preview must be non-silent (rms={rms})"
    );
    assert!(thread.preview_sha256.is_some());
    assert_eq!(thread.preview_pcm.len(), pcm.len());

    // Verify JSON serialization roundtrip for WebSocket broadcast sync
    let ws_json = serde_json::to_string(&thread).expect("Serialize CommentThread for WS");
    let synced: CommentThread =
        serde_json::from_str(&ws_json).expect("Deserialize synced CommentThread");
    assert_eq!(synced.id, "pin_warm_16");
    assert_eq!(synced.preview_sha256, thread.preview_sha256);
    assert_eq!(
        synced.audio_preview_id.as_deref(),
        Some("preview_pin_warm_16_8.0")
    );
}

#[test]
fn test_agent_comment_mention_generates_ab_audition_diff_and_atomic_commit() {
    let mut ws = TonaWorkspace::new_starter("Agent Audition Demo", 128.0);
    ws.upsert_track(
        "bass",
        "Bass",
        "#7C4DFF",
        "sub = Synth(waveform: #saw, cutoff: 1800hz, gain: 0.85)\nsub > out\n#main 2bars {\n    sub [C2:2beats C2:2beats Eb2:2beats G2:2beats]\n}\n",
    );

    let mut thread = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_agent_01",
        session_hash: "9f8e7d6c",
        author_peer_id: "peer_bob",
        author_name: "Bob",
        author_color: "#FF007F",
        start_beat: 0.0,
        end_beat: 8.0,
        track_id: Some(String::from("bass")),
        initial_message_markdown: "@Agent fix the 300 Hz mud on bass",
        timestamp_ms: 1_790_985_800_000,
    });

    let proposal = handle_agent_comment_mention(&mut thread, &ws, 22_050.0)
        .expect("Generate @Agent A/B audition proposal");
    assert_eq!(proposal.target_track_id, "bass");
    assert_ne!(proposal.before_source, proposal.after_source);
    assert!(!proposal.after_source.contains("cutoff: 1800hz"));
    assert!(!proposal.rendered_prompt.is_empty(), "expected non-empty");
    assert!(proposal.spectral_summary.contains("centroid="));
    assert!(!proposal.before_pcm.is_empty(), "expected non-empty");
    assert_eq!(proposal.before_pcm.len(), proposal.after_pcm.len());
    assert!(proposal.rms_before > 1e-3);
    assert!(proposal.rms_after > 1e-3);
    assert_ne!(proposal.before_pcm, proposal.after_pcm);
    assert_eq!(thread.status, CommentStatus::InProgress);
    assert_eq!(thread.messages.len(), 2);

    // Workspace track source must remain unchanged until commit_agent_proposal is invoked
    assert!(
        ws.get_track_source("bass")
            .expect("bass track source")
            .contains("cutoff: 1800hz")
    );
    commit_agent_proposal(&mut ws, &proposal);
    assert_eq!(
        ws.get_track_source("bass"),
        Some(proposal.after_source.as_str())
    );
}

#[test]
fn test_comment_pin_persists_in_collab_session_and_broadcasts_warm_1bar_preview_over_ws() {
    use crate::collab::{CollabServerEvent, CollabSessionManager, SessionStorageBackend};

    let temp_dir = std::env::temp_dir().join(alloc::format!(
        "tona_test_comment_pin_{}",
        std::process::id()
    ));
    if let Err(err) = std::fs::remove_dir_all(&temp_dir) {
        assert!(
            err.kind() == std::io::ErrorKind::NotFound,
            "cleanup failed: {err}"
        );
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Init storage");
    let manager = CollabSessionManager::new(storage);

    manager
        .create_or_get_session(Some("commentpin01"), Some("Comment Pin Session"), None)
        .expect("Create session");
    let (_sub_view, rx_peer_b) = manager
        .subscribe_session("commentpin01")
        .expect("Subscribe Peer B");

    let thread = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_beat_16",
        session_hash: "commentpin01",
        author_peer_id: "peer_alice",
        author_name: "Alice",
        author_color: "#00E5FF",
        start_beat: 16.0,
        end_beat: 20.0,
        track_id: Some(String::from("02_bass")),
        initial_message_markdown: "Check the bass entry at Bar 5.",
        timestamp_ms: 1_790_985_900_000,
    });

    let saved = manager
        .upsert_comment_pin("commentpin01", thread)
        .expect("Upsert comment pin");
    assert!(!saved.preview_pcm.is_empty(), "expected non-empty");
    assert!(saved.preview_sha256.is_some());

    let mut received_broadcast = false;
    while let Ok(ev) = rx_peer_b.try_recv() {
        if let CollabServerEvent::CommentThreadUpdated { thread: b_thread } = ev
            && b_thread.id == "pin_beat_16"
        {
            received_broadcast = true;
            assert!(!b_thread.preview_pcm.is_empty(), "expected non-empty");
        }
    }
    assert!(
        received_broadcast,
        "Expected CommentThreadUpdated broadcast"
    );

    // Verify persistence across manager reload
    let storage_reloaded = SessionStorageBackend::new(&temp_dir, None).expect("Reload storage");
    let manager_reloaded = CollabSessionManager::new(storage_reloaded);
    let persisted = manager_reloaded
        .get_comment_thread("commentpin01", "pin_beat_16")
        .expect("Retrieve persisted comment pin");
    assert_eq!(persisted.anchor_beat, 16.0);
    assert_eq!(persisted.preview_sha256, saved.preview_sha256);

    if let Err(err) = std::fs::remove_dir_all(&temp_dir) {
        assert!(
            err.kind() == std::io::ErrorKind::NotFound,
            "cleanup failed: {err}"
        );
    }
}

#[test]
fn test_agent_comment_mention_invokes_real_llm_tool_pipeline_and_renders_cue_ab_diff() {
    crate::agent_tools::reset_agent_session();

    let mut ws = TonaWorkspace::new_starter("Agent Pipeline Suite", 128.0);
    ws.upsert_track(
        "bass",
        "Bass",
        "#7C4DFF",
        "sub = Synth(waveform: #saw, cutoff: 1800hz, gain: 0.85)\nsub > out\n#main 2bars {\n    sub [C2:2beats C2:2beats Eb2:2beats G2:2beats]\n}\n",
    );

    // Prompt A: 4-bar filter riser
    let mut thread_riser = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_riser",
        session_hash: "ab01",
        author_peer_id: "peer_a",
        author_name: "Alice",
        author_color: "#00E5FF",
        start_beat: 0.0,
        end_beat: 8.0,
        track_id: Some(String::from("bass")),
        initial_message_markdown: "@Agent add a 4-bar filter riser",
        timestamp_ms: 1_000,
    });
    let prop_riser =
        handle_agent_comment_mention(&mut thread_riser, &ws, 22_050.0).expect("Riser proposal");
    assert!(
        prop_riser
            .after_source
            .contains(".lpf(from: 220hz, to: 4800hz, dur: 4bars)")
    );

    // Prompt B: highpass the bass mud at 120 Hz
    let mut thread_hpf = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_hpf",
        session_hash: "ab01",
        author_peer_id: "peer_a",
        author_name: "Alice",
        author_color: "#00E5FF",
        start_beat: 0.0,
        end_beat: 8.0,
        track_id: Some(String::from("bass")),
        initial_message_markdown: "@Agent highpass the bass mud at 120 Hz",
        timestamp_ms: 2_000,
    });
    let prop_hpf =
        handle_agent_comment_mention(&mut thread_hpf, &ws, 22_050.0).expect("HPF proposal");
    assert!(prop_hpf.after_source.contains("HighPass(cutoff: 120hz)"));

    // Prompt C: sidechain ducking from kick
    let mut thread_sc = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_sc",
        session_hash: "ab01",
        author_peer_id: "peer_a",
        author_name: "Alice",
        author_color: "#00E5FF",
        start_beat: 0.0,
        end_beat: 8.0,
        track_id: Some(String::from("bass")),
        initial_message_markdown: "@Agent add sidechain ducking from kick",
        timestamp_ms: 3_000,
    });
    let prop_sc = handle_agent_comment_mention(&mut thread_sc, &ws, 22_050.0).expect("SC proposal");
    assert!(prop_sc.after_source.contains(".sidechain"));

    // Verify all 3 proposals produced distinct AST mutations and recorded #[llm_tool] traces
    assert_ne!(prop_riser.after_source, prop_hpf.after_source);
    assert_ne!(prop_hpf.after_source, prop_sc.after_source);
    let trace = crate::agent_tools::get_session_tool_trace();
    assert!(trace.iter().any(|t| t.tool == "surgical_edit_track"));
    assert!(trace.iter().any(|t| t.tool == "render_ab_audition_diff"));
}
