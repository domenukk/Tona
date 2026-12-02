//! Integration tests for M16.7:
//! 1. `song {}` Automation Lane Dotless `khz` (`3khz` -> `3000 Hz`), Negative Values (`-16db`),
//!    Linear Gain Conversion & Pre/Post Value Holding (`parser/statements.rs`,
//!    `evaluator/expressions/{song_evaluation,song_param_query}.rs`)
//! 2. `AudioRuntime::seek_to_beat_warm` Completed Automation Preservation (`runtime/live_control.rs`,
//!    `runtime/control_slicing.rs`)
//! 3. `hot_reload_quantized` Un-Bypass & MPE `dispatch_note_off` `base_midi_note` (`runtime/mod.rs`,
//!    `runtime/events.rs`)
//! 4. `TonaDocumentLens` Piano Roll/Drum Matrix `~` Ties & `:2bars`/`:N` Durations
//!    (`lens/{piano_roll,drums}.rs`, `lens/workspace/song_mutations.rs`)
//! 5. `SessionActor::to_snapshot_record` Comment/Chat/DAG Preservation (`collab/rbac_and_offline.rs`)
//! 6. `TonaJjRepo` 32-Op Undo Monotonic IDs (`workspace/jj_vcs/mod.rs`, `ffi_studio_events/mod.rs`)
//! 7. `resolve_char_boundary_spans` UTF-8 Byte-Span Handling (`ffi_collab_dispatch.rs`)

use std::collections::BTreeMap;

use tonalang::{
    collab::{
        ChatMessage, CommentAnchor, CommentMessage, CommentStatus, CommentThread, OpLogRecord,
        SessionActor, SessionSnapshotRecord, SessionStorageBackend, TextSpanPatch,
        span_ot_dag::{MultiFileRevisionDag, MultiFileSurgicalEdit},
        types::CollabIntentOp,
    },
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::StudioDomainEvent,
    lens::{
        DrumStepState, extract_document_lens, update_piano_roll_step,
        workspace::{
            SongClipMutation, apply_song_clip_mutation_to_source, format_song_block_content,
        },
    },
    parse_script,
    runtime::AudioRuntime,
    workspace::{TonaJjRepo, TonaWorkspace},
};

#[test]
fn test_m167_song_automation_lane_dotless_khz_negative_db_and_pre_post_hold() {
    let source = r"
bpm: 120
lead = Saw(cutoff: 800hz)
sub = Sub()

#intro 16bars {
    lead [C4]
    sub [C2]
}

song {
    #intro
    lead.cutoff  3: 500hz  5: 3khz  9: 1.5khz #lin
    sub.gain     2: -16db  6: 0db   10: -80db #lin
}
";
    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res.graph.expect("Expected compiled graph");

    // 1. Pre-hold before bar 3 (beat 8.0): holds first breakpoint's `from` (500 Hz)
    let cutoff_pre = graph
        .param_at_beat("lead", "cutoff", 0.0)
        .expect("cutoff at beat 0.0");
    assert!(
        (cutoff_pre - 500.0).abs() < 1e-3,
        "Expected pre-hold 500 Hz before first lane breakpoint, got {cutoff_pre}"
    );

    // 2. Dotless `3khz` at bar 5 (beat 16.0): must be 3000.0 Hz (never 3.0 Hz)
    let cutoff_bar5 = graph
        .param_at_beat("lead", "cutoff", 16.0)
        .expect("cutoff at beat 16.0");
    assert!(
        (cutoff_bar5 - 3000.0).abs() < 1.0,
        "Expected dotless 3khz -> 3000 Hz at bar 5 (beat 16), got {cutoff_bar5}"
    );

    // 3. Post-hold after bar 9 (beat 32.0): holds last breakpoint's `to` (1500 Hz)
    let cutoff_post = graph
        .param_at_beat("lead", "cutoff", 48.0)
        .expect("cutoff at beat 48.0");
    assert!(
        (cutoff_post - 1500.0).abs() < 1.0,
        "Expected post-hold 1500 Hz after last lane breakpoint, got {cutoff_post}"
    );

    // 4. Negative dB linear gain conversion: -16db -> 10^(-16/20) ≈ 0.158489, 0db -> 1.0, -80db -> 0.0
    let gain_pre = graph
        .param_at_beat("sub", "gain", 0.0)
        .expect("sub gain at beat 0.0");
    let expected_m16 = 10.0_f64.powf(-16.0 / 20.0);
    assert!(
        (gain_pre - expected_m16).abs() < 1e-3,
        "Expected -16db -> ~{expected_m16:.4} linear gain, got {gain_pre}"
    );

    let gain_bar6 = graph
        .param_at_beat("sub", "gain", 20.0)
        .expect("sub gain at bar 6 (beat 20.0)");
    assert!(
        (gain_bar6 - 1.0).abs() < 1e-3,
        "Expected 0db -> 1.0 linear gain at bar 6, got {gain_bar6}"
    );

    let gain_post = graph
        .param_at_beat("sub", "gain", 44.0)
        .expect("sub gain at beat 44.0");
    assert!(
        gain_post.abs() < 1e-4,
        "Expected -80db -> 0.0 linear gain after bar 10, got {gain_post}"
    );
}

#[test]
fn test_m167_seek_to_beat_warm_preserves_completed_automations() {
    let source = r"
bpm: 120
lead = Saw(cutoff: 300hz)

#intro 8bars {
    lead [C4 _ _ _  C4 _ _ _  C4 _ _ _  C4 _ _ _]
    lead.cutoff 300hz -> 3.2khz over 2bars #lin
}

song {
    #intro
}
";
    let graph = compile(source).graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, true);

    // Ramp finishes at 2 bars = 8.0 beats (3200 Hz).
    // Seek warm to beat 16.0 with a 2.0-beat tail (warm_start_beat = 14.0 > 8.0).
    rt.seek_to_beat_warm(16.0, 2.0);

    let lead_id = rt.name_to_node_id["lead"];
    let dense_id = rt.context.state.node_id_to_dense[&lead_id];
    let node = rt.context.state.nodes[dense_id]
        .as_ref()
        .expect("lead node must exist");
    let actual_cutoff = match node.get_parameter("cutoff") {
        Some(audio_engine::graph::data_value::DataValue::Control(v)) => v,
        other => panic!("Expected Control(cutoff), got {other:?}"),
    };
    assert!(
        (actual_cutoff - 3200.0).abs() < 5.0,
        "Completed automation at beat 8.0 must remain at 3200 Hz after seek_to_beat_warm(16.0, 2.0), got {actual_cutoff}"
    );
}

#[test]
fn test_m167_hot_reload_unbypass_and_despawn_and_mpe_glide_note_off() {
    // Part A: hot_reload_quantized un-bypasses when `bypass: true` is removed and despawns removed nodes
    let src_bypassed = r"
bpm: 120
viz = Visualizer().bypass(true)
extra = Saw(cutoff: 800hz)
#intro 4bars {
    extra [E4]
}
";
    let src_unbypassed = r"
bpm: 120
viz = Visualizer()
lead = Saw(cutoff: 1.2khz)
#intro 4bars {
    lead [C4]
}
";
    let g1 = compile(src_bypassed).graph.expect("g1");
    let g2 = compile(src_unbypassed).graph.expect("g2");

    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(g1, true);
    let viz_id = rt.name_to_node_id["viz"];
    let extra_id = rt.name_to_node_id["extra"];
    let viz_dense = rt.context.state.node_id_to_dense[&viz_id];
    assert!(
        rt.context.state.nodes[viz_dense]
            .as_ref()
            .is_some_and(|n| n.is_bypassed()),
        "viz must be bypassed initially"
    );
    assert!(rt.context.state.node_id_to_dense.contains_key(&extra_id));

    rt.hot_reload_quantized(g2, 0.0);
    let viz_id_after = rt.name_to_node_id["viz"];
    let viz_dense_after = rt.context.state.node_id_to_dense[&viz_id_after];
    assert!(
        rt.context.state.nodes[viz_dense_after]
            .as_ref()
            .is_some_and(|n| !n.is_bypassed()),
        "Removing bypass: true on hot_reload_quantized must un-bypass viz"
    );
    assert!(
        !rt.context.state.node_id_to_dense.contains_key(&extra_id),
        "Removed node 'extra' must be despawned from context.state"
    );

    // Part B: MPE glided note `F#2->A2` releases `base_midi_note` cleanly on NoteOff
    let glide_src = r"
bpm: 120
bass = Saw()
#intro 1bar {
    bass [F#2->A2 _ _ _]
}
";
    let glide_graph = compile(glide_src).graph.expect("glide_graph");
    let mut glide_rt = AudioRuntime::new(48_000.0);
    glide_rt.load_graph(glide_graph, true);
    // Render 2 beats (48000 samples at 120 BPM) so F#2->A2 triggers and releases
    drop(glide_rt.process_block(48_000));
    let bass_id = glide_rt.name_to_node_id["bass"];
    let active_ch = glide_rt
        .mpe_allocator
        .find_channel(bass_id.0.as_u128() as usize, 42)
        .or_else(|| {
            glide_rt
                .mpe_allocator
                .find_channel(bass_id.0.as_u128() as usize, 45)
        });
    assert!(
        active_ch.is_none(),
        "Glided note F#2->A2 must release its MPE channel after NoteOff"
    );
}

#[test]
fn test_m167_lens_piano_roll_ties_durations_drum_durations_and_track_row_props() {
    // 1. Piano roll standalone `~` tie & `:2bars` / `:2beats` durations
    let source = r"
bpm: 120
root: C3
scale: #minor
lead = Saw()
pad = Pad()
drums = Kit()

#main 4bars {
    lead [C4 ~ Eb4 ~  G4:2beats _ _ _]
    pad [Fm:2bars]
    drums.kick [x:4 _:4 x:2 _:6]
}
";
    let lens = extract_document_lens(source);
    let lead_seq = lens
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "lead")
        .expect("lead sequence");
    assert_eq!(lead_seq.steps.len(), 8);
    assert!(!lead_seq.steps[0].is_tie);
    assert_eq!(lead_seq.steps[0].pitches[0].note_name, "C4");
    assert!(
        lead_seq.steps[1].is_tie,
        "Step 1 ('~') must be parsed as a tie, not swallowed as a ghost velocity prefix"
    );
    assert!(!lead_seq.steps[2].is_tie);
    assert_eq!(lead_seq.steps[2].pitches[0].note_name, "Eb4");
    assert!(lead_seq.steps[3].is_tie);
    assert!(
        (lead_seq.steps[4].duration_steps - 8.0).abs() < 1e-3,
        "G4:2beats must have duration_steps = 8.0 (2 * 4 sixteenth steps), got {}",
        lead_seq.steps[4].duration_steps
    );

    let pad_seq = lens
        .melodic_sequences
        .iter()
        .find(|s| s.instrument_id == "pad")
        .expect("pad sequence");
    assert!(
        (pad_seq.steps[0].duration_steps - 32.0).abs() < 1e-3,
        "Fm:2bars must have duration_steps = 32.0 (2 * 16 sixteenth steps), got {}",
        pad_seq.steps[0].duration_steps
    );

    // Surgical update round-trip emits canonical `~` for ties
    let edit = update_piano_roll_step(
        source,
        lead_seq.sequence_index,
        1,
        vec![String::from("~")],
        0.8,
        1.0,
        1.0,
    )
    .expect("update_piano_roll_step");
    assert!(
        edit.new_source.contains("C4 ~ Eb4 ~"),
        "Formatted piano roll steps must emit canonical '~' for ties: {}",
        edit.new_source
    );

    // 2. Drum matrix `:N` durations (`x:4` -> 1 Hit + 3 Off, `_:4` -> 4 Off)
    let kick_pat = lens
        .drum_patterns
        .iter()
        .find(|p| p.instrument_id.contains("kick"))
        .expect("kick pattern");
    assert_eq!(kick_pat.cells.len(), 16);
    assert_eq!(kick_pat.cells[0].state, DrumStepState::Hit);
    assert_eq!(kick_pat.cells[1].state, DrumStepState::Off);
    assert_eq!(kick_pat.cells[2].state, DrumStepState::Off);
    assert_eq!(kick_pat.cells[3].state, DrumStepState::Off);
    for cell in kick_pat.cells.iter().take(8).skip(4) {
        assert_eq!(cell.state, DrumStepState::Off);
    }
    assert_eq!(kick_pat.cells[8].state, DrumStepState::Hit);
    assert_eq!(kick_pat.cells[9].state, DrumStepState::Off);
    for cell in kick_pat.cells.iter().take(16).skip(10) {
        assert_eq!(cell.state, DrumStepState::Off);
    }

    // 3. Song track row property preservation (`loop`, `warp`, `bpm`, `pitch`, `reverse`)
    let song_src = r#"
bpm: 120
vox = Audio()
song {
    vox 1 "vocal.wav" loop: 4bars dur: 8bars warp: #complex bpm: 125 pitch: +2semitones reverse
}
"#;
    let ast = parse_script(song_src).expect("parse song_src");
    let sb = ast
        .body
        .iter()
        .find_map(|s| match s {
            tonalang::types::ast::Statement::Song(b) => Some(b),
            _ => None,
        })
        .expect("SongBlock");
    let formatted_song = format_song_block_content(&sb.rows);
    assert!(formatted_song.contains("loop: 4bars"), "{formatted_song}");
    assert!(
        formatted_song.contains("warp: #complex"),
        "{formatted_song}"
    );
    assert!(formatted_song.contains("bpm: 125"), "{formatted_song}");
    assert!(formatted_song.contains("pitch: +2"), "{formatted_song}");
    assert!(formatted_song.contains("reverse"), "{formatted_song}");

    let song_lens = extract_document_lens(song_src);
    let (updated_clip_src, _) = apply_song_clip_mutation_to_source(
        song_src,
        "vox",
        "vox",
        &SongClipMutation::UpdateProperties {
            gain_db: Some(-3.0),
            fade_in_beats: None,
            fade_out_beats: None,
            fade_curve: None,
            loop_enabled: Some(true),
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("vocal.wav")),
        },
        &song_lens,
    )
    .expect("UpdateProperties");
    assert!(
        !updated_clip_src.contains("loop: true"),
        "Must never emit unparseable 'loop: true': {updated_clip_src}"
    );
}

#[test]
fn test_m167_session_actor_snapshot_preserves_comments_chat_and_dag() {
    let temp_dir =
        std::env::temp_dir().join(format!("tona_m167_session_snap_{}", std::process::id()));
    drop(std::fs::remove_dir_all(&temp_dir));
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("storage");

    let mut files = BTreeMap::new();
    files.insert(String::from("main.tona"), String::from("bpm: 120\n"));
    let mut dag = MultiFileRevisionDag::new(files);
    dag.apply_edit(MultiFileSurgicalEdit {
        peer_id: String::from("alice"),
        base_revision: 1,
        relative_file_path: String::from("main.tona"),
        start_byte: 5,
        end_byte: 8,
        replacement_text: String::from("128"),
        timestamp_us: 1000,
    })
    .expect("dag edit");

    let mut comment_threads = BTreeMap::new();
    comment_threads.insert(
        String::from("thread_1"),
        CommentThread {
            id: String::from("thread_1"),
            session_hash: String::from("sess_m167"),
            author_peer_id: String::from("alice"),
            author_name: String::from("Alice"),
            author_color: String::from("#FF00AA"),
            created_at_ms: 100,
            anchor: CommentAnchor::Timeline {
                start_beat: 4.0,
                end_beat: 8.0,
                track_id: Some(String::from("lead")),
            },
            anchor_beat: 4.0,
            audio_preview_id: None,
            preview_sha256: None,
            preview_pcm: Vec::new(),
            file_path: None,
            line: None,
            track_id: Some(String::from("lead")),
            bar_beat: Some(4.0),
            element_kind: None,
            element_id: None,
            device_id: None,
            status: CommentStatus::Open,
            messages: vec![CommentMessage {
                id: String::from("m1"),
                author_peer_id: String::from("alice"),
                author_name: String::from("Alice"),
                content_markdown: String::from("Boost cutoff here"),
                timestamp_ms: 100,
                mentioned_peer_ids: Vec::new(),
            }],
            awaiting_producer_agent_approval: false,
            agent_invocation_count: 0,
        },
    );

    let chat_messages = vec![ChatMessage {
        id: String::from("msg_1"),
        session_hash: String::from("sess_m167"),
        author_peer_id: String::from("alice"),
        author_name: String::from("Alice"),
        author_color: String::from("#FF00AA"),
        text: String::from("Ready for drop"),
        timestamp_ms: 150,
        referenced_line: None,
        referenced_track_id: None,
    }];

    let initial_record = SessionSnapshotRecord {
        session_hash: String::from("sess_m167"),
        title: String::from("M16.7 Session"),
        revision: 2,
        sha256_hex: String::from("00"),
        source: String::from("bpm: 128\n"),
        updated_at_unix_ms: 200,
        history: Vec::new(),
        comment_threads,
        chat_messages,
        revision_dag: Some(dag),
        sample_cas_refs: std::collections::BTreeMap::new(),
        track_locks: std::collections::BTreeMap::new(),
        peer_roles: std::collections::BTreeMap::new(),
        agent_room_policy: tonalang::agent_tools::SharedRoomAgentPolicy::Everyone,
    };
    storage
        .save_session_atomic(&initial_record)
        .expect("save initial");

    let mut actor = SessionActor::from_snapshot_record(initial_record, Some(storage.clone()));
    drop(actor.submit_op(OpLogRecord {
        op_id: String::from("op_edit_bpm"),
        author: String::from("alice"),
        base_rev: 2,
        relative_path: String::from("main.tona"),
        committed_rev: 0,
        op: CollabIntentOp::EditCodeSpan {
            patch: TextSpanPatch::new(5, 8, String::from("135")),
            target_track_id: None,
        },
        committed_patch: None,
        full_source_hash: String::new(),
        timestamp_unix_ms: 300,
    }));

    let reloaded = storage
        .load_session("sess_m167")
        .expect("load_session")
        .expect("session exists");
    assert_eq!(
        reloaded.comment_threads.len(),
        1,
        "comment_threads must be preserved across SessionActor::submit_op"
    );
    assert_eq!(
        reloaded.chat_messages.len(),
        1,
        "chat_messages must be preserved across SessionActor::submit_op"
    );
    assert!(
        reloaded
            .revision_dag
            .as_ref()
            .is_some_and(|d| d.nodes.len() >= 2),
        "revision_dag history nodes must be preserved across SessionActor::submit_op"
    );

    drop(std::fs::remove_dir_all(&temp_dir));
}

#[test]
fn test_m167_jj_repo_32_op_undo_monotonic_ids() {
    let ws = TonaWorkspace::new_starter("Monotonic Undo", 120.0);
    let mut repo = TonaJjRepo::init(&ws, "producer", 1000);

    // Perform 36 snapshots so `op_log` exceeds MAX_JJ_OP_LOG_ENTRIES (32)
    for i in 1..=36 {
        let src = format!("bpm: {}\n", 100 + i);
        repo.snapshot_working_copy("main.tona", src, &format!("edit {i}"), 1000 + i);
    }
    assert_eq!(repo.op_log.len(), 32);
    let last_op_id = repo.op_log.last().unwrap().op_id;
    assert_eq!(
        last_op_id, 36,
        "Monotonic op_id must be 36 after 36 snapshots, not renumbered to 31"
    );

    // Also verify TonaNativeStudioInstance JjUndo walks backward monotonically across >32 ops
    let temp_dir = std::env::temp_dir().join(format!("tona_m167_jj_undo_{}", std::process::id()));
    drop(std::fs::remove_dir_all(&temp_dir));
    let studio = TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("studio");
    drop(studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from("bpm: 100\n"),
        quantized: false,
    }));
    for i in 1..=35 {
        drop(
            studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
                event: StudioDomainEvent::SetBpm {
                    bpm: 100.0 + (i as f64),
                },
            }),
        );
    }

    let resp_1 = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    let src_1 = match resp_1 {
        StudioBridgeResponse::DocumentUpdated { code, .. }
        | StudioBridgeResponse::ProjectSaved { code, .. } => code,
        other => panic!("Unexpected response after 1st JjUndo: {other:?}"),
    };
    assert!(
        src_1.contains("134"),
        "1st JjUndo after 35 ops should restore 134, got: {src_1}"
    );

    let resp_2 = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    let src_2 = match resp_2 {
        StudioBridgeResponse::DocumentUpdated { code, .. }
        | StudioBridgeResponse::ProjectSaved { code, .. } => code,
        other => panic!("Unexpected response after 2nd JjUndo: {other:?}"),
    };
    assert!(
        src_2.contains("133"),
        "2nd JjUndo after 35 ops should restore 133 (not loop on 134), got: {src_2}"
    );
    drop(std::fs::remove_dir_all(&temp_dir));
}

#[test]
fn test_m167_resolve_char_boundary_spans_utf8_byte_offsets() {
    let temp_dir = std::env::temp_dir().join(format!("tona_m167_utf8_span_{}", std::process::id()));
    drop(std::fs::remove_dir_all(&temp_dir));
    let studio = TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("studio");

    // Contains 3-byte UTF-8 box-drawing characters `─` (U+2500, 3 bytes each)
    let source = r#"// ─────── Section ───────
bpm: 128
"#;
    drop(studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(source),
        quantized: false,
    }));
    let bpm_val_start = source.find("128").expect("find 128");
    let bpm_val_end = bpm_val_start + 3;

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ApplySurgicalEdit {
            start_byte: bpm_val_start,
            end_byte: bpm_val_end,
            replacement_text: String::from("140"),
            relative_path: None,
        },
    });
    let updated_src = match resp {
        StudioBridgeResponse::DocumentUpdated { code, .. }
        | StudioBridgeResponse::ProjectSaved { code, .. } => code,
        other => panic!("Unexpected response after ApplySurgicalEdit: {other:?}"),
    };
    assert!(
        updated_src.contains("bpm: 140") || updated_src.contains("bpm 140"),
        "UTF-8 byte offsets after multi-byte characters must replace 128 with 140 cleanly, got: {updated_src}"
    );
    drop(std::fs::remove_dir_all(&temp_dir));
}
