extern crate alloc;

use tona_studio_core::{
    StudioCore, StudioCoreSyncExt, StudioState, SyncEngine, SyncStudioCore, decode_framed_records,
    encode_framed_record,
};
use tona_studio_protocol::{
    ids::{Beat, ClientSeq, Db, DeviceId, MarkerId, OpId, Pan, ParamId, Rev, SectionId, TrackId},
    intent::StudioIntent,
    server::SaveStatus,
    sync::{ConflictResolution, OpLogRecord, ServerCatchUp, SyncState},
};

/// 1. Test 6-state lifecycle transitions.
#[test]
fn test_sync_engine_six_state_transitions() {
    let mut engine = SyncEngine::new("session-test", "client-1");
    let mut state = StudioState::default();

    // Initial state: LocalOffline
    assert_eq!(engine.state(), SyncState::LocalOffline);
    assert_eq!(
        engine.save_status(0),
        SaveStatus::SavedLocal { local_ops_count: 0 }
    );

    // Transition: LocalOffline -> Connecting
    engine
        .connect()
        .expect("Connect must succeed from LocalOffline");
    assert_eq!(engine.state(), SyncState::Connecting);
    assert_eq!(engine.save_status(0), SaveStatus::Saving);

    // Transition: Connecting -> Handshaking
    let hello = engine
        .initiate_handshake()
        .expect("Handshake must succeed from Connecting");
    assert_eq!(engine.state(), SyncState::Handshaking);
    assert_eq!(hello.session_id, "session-test");
    assert_eq!(hello.client_id, "client-1");
    assert_eq!(hello.last_seen_server_rev, Rev(1));
    assert_eq!(hello.outbox_len, 0);

    // Transition: Handshaking -> RebasingOutbox -> OnlineSynced (clean catchup)
    let catchup = ServerCatchUp::new(Rev(1), alloc::vec![], 100);
    let outcome = engine
        .process_server_catchup(catchup, &mut state)
        .expect("Process catchup must succeed");
    assert!(outcome.is_synced());
    assert_eq!(engine.state(), SyncState::OnlineSynced);
    assert_eq!(
        engine.save_status(2),
        SaveStatus::Synced {
            rev: Rev(1),
            peer_count: 2
        }
    );

    // Disconnect -> LocalOffline
    engine.disconnect();
    assert_eq!(engine.state(), SyncState::LocalOffline);

    // Now test transition into ConflictPending:
    // Queue local intent offline: set track 1 volume to -10.0 dB
    engine.queue_committed_op(
        OpId(101),
        Rev(1),
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-10.0),
        },
        None,
    );
    assert_eq!(engine.outbox_len(), 1);

    // Reconnect flow
    engine.connect().expect("Connect");
    let _hello = engine.initiate_handshake().expect("Handshake");

    // Server sends concurrent conflicting edit on Track 1 volume
    let remote_op = OpLogRecord::new(
        OpId(201),
        Rev(1),
        ClientSeq(1),
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(4.0),
        },
        None,
    );
    let conflicting_catchup = ServerCatchUp::new(Rev(2), alloc::vec![remote_op], 100);

    let conflict_outcome = engine
        .process_server_catchup(conflicting_catchup, &mut state)
        .expect("Catchup processing must yield conflict outcome");
    assert!(conflict_outcome.is_conflict());
    assert_eq!(engine.state(), SyncState::ConflictPending);
    assert_eq!(engine.pending_conflicts().len(), 1);
    assert_eq!(engine.fork_bookmarks().len(), 1);

    // Resolve conflict with KeepMine
    let conflict_id = engine.pending_conflicts()[0].conflict_id.clone();
    engine
        .resolve_conflict(&conflict_id, ConflictResolution::KeepMine, &mut state)
        .expect("Resolve conflict");
    assert_eq!(engine.state(), SyncState::OnlineSynced);
    assert_eq!(engine.pending_conflicts().len(), 0);
}

/// 2. Test outbox accumulation during offline state and persistent binary framing.
#[test]
fn test_outbox_accumulation_and_persistent_framing() {
    let mut studio = SyncStudioCore::new("session-wal", "client-a");
    assert_eq!(studio.sync_engine.state(), SyncState::LocalOffline);
    assert_eq!(studio.sync_engine.outbox_len(), 0);

    // Commit 5 intents while offline
    studio
        .apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-6.0),
        })
        .expect("apply 1");
    studio
        .apply_intent(StudioIntent::SetTrackPan {
            track_id: TrackId(1),
            pan: Pan(-0.5),
        })
        .expect("apply 2");
    studio
        .apply_intent(StudioIntent::AddTrack {
            name: alloc::string::String::from("LeadSynth"),
            track_type: alloc::string::String::from("synth"),
        })
        .expect("apply 3");
    studio
        .apply_intent(StudioIntent::SetTempoBpm { bpm: 130.0 })
        .expect("apply 4");
    studio
        .apply_intent(StudioIntent::SetLoopRegion {
            start: Beat(0.0),
            end: Beat(16.0),
        })
        .expect("apply 5");

    assert_eq!(studio.sync_engine.outbox_len(), 5);
    assert_eq!(
        studio.save_status(),
        SaveStatus::SavedLocal { local_ops_count: 5 }
    );

    // Verify binary framing serialization and roundtrip
    let framed_bytes = studio
        .sync_engine
        .serialize_outbox()
        .expect("Serialization must succeed");
    assert_ne!(framed_bytes.len(), 0);

    let decoded_records = decode_framed_records(&framed_bytes).expect("Framed decode must succeed");
    assert_eq!(decoded_records.len(), 5);
    assert_eq!(
        decoded_records[0].intent,
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-6.0),
        }
    );
    assert_eq!(
        decoded_records[3].intent,
        StudioIntent::SetTempoBpm { bpm: 130.0 }
    );

    // Restore into a fresh SyncEngine instance
    let mut restored = SyncEngine::new("session-wal", "client-a");
    let loaded = restored
        .load_outbox_from_bytes(&framed_bytes)
        .expect("Load outbox");
    assert_eq!(loaded, 5);
    assert_eq!(restored.outbox_len(), 5);

    // Test ACK draining
    restored.ack_through_client_seq(ClientSeq(3));
    assert_eq!(restored.outbox_len(), 2);
    restored.ack_through_client_seq(ClientSeq(5));
    assert_eq!(restored.outbox_len(), 0);

    // Test corrupt frame header handling
    let corrupt_header = b"BADMAGIC0100000000";
    assert!(decode_framed_records(corrupt_header).is_err());

    // Test corrupt postcard payload surfaces underlying deserialization error details
    let mut corrupt_payload_frame = Vec::from(&b"VOBX"[..]);
    corrupt_payload_frame.extend_from_slice(&1_u16.to_le_bytes());
    corrupt_payload_frame.extend_from_slice(&4_u32.to_le_bytes());
    corrupt_payload_frame.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    let payload_err = decode_framed_records(&corrupt_payload_frame)
        .expect_err("corrupt postcard payload must fail frame decoding");
    let err_msg = payload_err.to_string();
    assert!(
        err_msg.contains("Postcard payload deserialization failed:"),
        "expected formatted postcard error detail, got: {err_msg}"
    );

    // Test truncated frame tolerance (partial buffer returns decoded records up to truncation)
    let single_frame = encode_framed_record(&decoded_records[0]).expect("encode single frame");
    let truncated = &single_frame[..single_frame.len() - 3];
    let partial = decode_framed_records(truncated).expect("decode partial tail");
    assert_eq!(partial.len(), 0); // Truncated frame ignored safely
}

/// 3. Test reconnect catch-up: transforming outbox operations against concurrent server operations.
#[test]
fn test_reconnect_catchup_ot_rebase() {
    let mut core = StudioCore::new();
    let mut engine = SyncEngine::new("session-ot", "peer-1");

    // Peer 1 applies 3 intents while offline against Rev 1
    core.apply_intent_synced(
        &mut engine,
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-4.0),
        },
    )
    .expect("intent 1");
    core.apply_intent_synced(
        &mut engine,
        StudioIntent::AddTrack {
            name: alloc::string::String::from("Bass"),
            track_type: alloc::string::String::from("synth"),
        },
    )
    .expect("intent 2");
    core.apply_intent_synced(
        &mut engine,
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(10)),
            position: Beat(16.0),
            label: alloc::string::String::from("Verse"),
            color_hex: None,
        },
    )
    .expect("intent 3");

    assert_eq!(engine.outbox_len(), 3);
    for op in engine.outbox() {
        assert_eq!(op.base_rev, Rev(1));
    }

    // Concurrently, server committed 2 non-conflicting operations (Rev 2 and Rev 3)
    let server_ops = alloc::vec![
        OpLogRecord::new(
            OpId(501),
            Rev(1),
            ClientSeq(1),
            StudioIntent::SetTempoBpm { bpm: 144.0 },
            None,
        ),
        OpLogRecord::new(
            OpId(502),
            Rev(2),
            ClientSeq(2),
            StudioIntent::SetTrackPan {
                track_id: TrackId(1),
                pan: Pan(0.4),
            },
            None,
        ),
    ];
    let catchup = ServerCatchUp::new(Rev(3), server_ops, 1_000);

    // Peer 1 reconnects and catches up
    engine.connect().expect("connect");
    let _hello = engine.initiate_handshake().expect("handshake");

    let outcome = engine
        .process_server_catchup(catchup, &mut core.state)
        .expect("catchup rebase");

    assert!(outcome.is_synced());
    let ack = outcome.ack().expect("synced ack");
    assert_eq!(ack.rebased_ops.len(), 3);

    // Verify all rebased outbox operations now target server base_rev Rev(3)
    for op in &ack.rebased_ops {
        assert_eq!(op.base_rev, Rev(3));
    }

    // Verify converged local state reflects BOTH remote server changes AND rebased local changes
    assert_eq!(core.state.transport.bpm, 144.0);
    assert_eq!(core.state.find_track(TrackId(1)).unwrap().pan, Pan(0.4));
    assert_eq!(core.state.find_track(TrackId(1)).unwrap().volume, Db(-4.0));
    assert!(core.state.find_track(TrackId(11)).is_some());
    assert_eq!(core.state.markers.len(), 1);
    assert_eq!(core.state.markers[0].label, "Verse");
    assert_eq!(engine.state(), SyncState::OnlineSynced);
}

/// 4. Test conflict detection and fork bookmark generation with `KeepMine`, `KeepRemote`, `OpenDiff`.
#[test]
fn test_conflict_detection_and_fork_bookmark_resolutions() {
    // Scenario A: KeepMine
    {
        let mut core = StudioCore::new();
        let mut engine = SyncEngine::new("session-c", "peer-a");
        engine.set_clock_ms(1_718_000_123);

        core.apply_intent_synced(
            &mut engine,
            StudioIntent::SetTrackVolumeDb {
                track_id: TrackId(1),
                volume: Db(-12.0),
            },
        )
        .expect("offline intent");

        engine.connect().expect("connect");
        let _hello = engine.initiate_handshake().expect("handshake");

        // Concurrent remote edit on the exact same track volume
        let remote_op = OpLogRecord::new(
            OpId(901),
            Rev(1),
            ClientSeq(1),
            StudioIntent::SetTrackVolumeDb {
                track_id: TrackId(1),
                volume: Db(3.0),
            },
            None,
        );
        let catchup = ServerCatchUp::new(Rev(2), alloc::vec![remote_op], 2_000);

        let outcome = engine
            .process_server_catchup(catchup, &mut core.state)
            .expect("process catchup");
        assert!(outcome.is_conflict());
        assert_eq!(engine.state(), SyncState::ConflictPending);

        // Verify bookmark name format: offline-<peer>-<ts>
        let bookmarks = engine.fork_bookmarks();
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].name, "offline-peer-a-1718000123");
        assert_eq!(bookmarks[0].peer_id, "peer-a");

        let conflict = &engine.pending_conflicts()[0];
        assert_eq!(conflict.target_key, "track_volume:1");
        assert_eq!(conflict.resolution, ConflictResolution::OpenDiff);

        // Resolve via KeepMine
        let conflict_id = conflict.conflict_id.clone();
        engine
            .resolve_conflict(&conflict_id, ConflictResolution::KeepMine, &mut core.state)
            .expect("resolve keep_mine");
        assert_eq!(engine.state(), SyncState::OnlineSynced);
        assert_eq!(core.state.find_track(TrackId(1)).unwrap().volume, Db(-12.0));
    }

    // Scenario B: KeepRemote
    {
        let mut core = StudioCore::new();
        let mut engine = SyncEngine::new("session-c", "peer-b");
        engine.set_clock_ms(1_718_000_456);

        core.apply_intent_synced(&mut engine, StudioIntent::SetTempoBpm { bpm: 110.0 })
            .expect("offline intent");

        engine.connect().expect("connect");
        let _hello = engine.initiate_handshake().expect("handshake");

        let remote_op = OpLogRecord::new(
            OpId(902),
            Rev(1),
            ClientSeq(1),
            StudioIntent::SetTempoBpm { bpm: 150.0 },
            None,
        );
        let catchup = ServerCatchUp::new(Rev(2), alloc::vec![remote_op], 2_000);

        let outcome = engine
            .process_server_catchup(catchup, &mut core.state)
            .expect("process catchup");
        assert!(outcome.is_conflict());

        let conflict_id = engine.pending_conflicts()[0].conflict_id.clone();
        engine
            .resolve_conflict(
                &conflict_id,
                ConflictResolution::KeepRemote,
                &mut core.state,
            )
            .expect("resolve keep_remote");
        assert_eq!(engine.state(), SyncState::OnlineSynced);
        assert_eq!(core.state.transport.bpm, 150.0);
    }

    // Scenario C: OpenDiff
    {
        let mut core = StudioCore::new();
        let mut engine = SyncEngine::new("session-c", "peer-c");
        engine.set_clock_ms(1_718_000_789);

        core.apply_intent_synced(
            &mut engine,
            StudioIntent::EditCodeText {
                new_text: alloc::string::String::from("// peer c code"),
            },
        )
        .expect("offline intent");

        engine.connect().expect("connect");
        let _hello = engine.initiate_handshake().expect("handshake");

        let remote_op = OpLogRecord::new(
            OpId(903),
            Rev(1),
            ClientSeq(1),
            StudioIntent::EditCodeText {
                new_text: alloc::string::String::from("// server code"),
            },
            None,
        );
        let catchup = ServerCatchUp::new(Rev(2), alloc::vec![remote_op], 2_000);

        let outcome = engine
            .process_server_catchup(catchup, &mut core.state)
            .expect("process catchup");
        assert!(outcome.is_conflict());

        let conflict_id = engine.pending_conflicts()[0].conflict_id.clone();
        engine
            .resolve_conflict(&conflict_id, ConflictResolution::OpenDiff, &mut core.state)
            .expect("resolve open_diff");
        assert_eq!(engine.state(), SyncState::OnlineSynced);
        assert_eq!(engine.fork_bookmarks().len(), 1);
        assert_eq!(engine.fork_bookmarks()[0].name, "offline-peer-c-1718000789");
    }
}

/// 5. Two-client offline convergence test (`persistence_offline.md` §5.2):
///
/// Simulates Client A and Client B disconnected, applies 20 edits on each while offline,
/// reconnects both to server, and asserts both clients and server converge to identical state and rev.
#[test]
fn test_two_client_offline_convergence_twenty_edits() {
    // Shared initial server state at Rev(1) with pre-created arrangement tracks
    let mut initial_state = StudioState::default();
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddTrack {
            name: alloc::string::String::from("LeadSynth"),
            track_type: alloc::string::String::from("synth"),
        },
    )
    .unwrap(); // TrackId(11)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddTrack {
            name: alloc::string::String::from("SubBass"),
            track_type: alloc::string::String::from("synth"),
        },
    )
    .unwrap(); // TrackId(12)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddTrack {
            name: alloc::string::String::from("DrumRack"),
            track_type: alloc::string::String::from("drum_rack"),
        },
    )
    .unwrap(); // TrackId(13)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddTrack {
            name: alloc::string::String::from("PadAmbience"),
            track_type: alloc::string::String::from("synth"),
        },
    )
    .unwrap(); // TrackId(14)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddSection {
            name: alloc::string::String::from("SectionA"),
            length_bars: 8.0,
        },
    )
    .unwrap(); // SectionId(15)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddSection {
            name: alloc::string::String::from("SectionB"),
            length_bars: 16.0,
        },
    )
    .unwrap(); // SectionId(16)
    tona_studio_core::reduce_intent(
        &mut initial_state,
        StudioIntent::AddSection {
            name: alloc::string::String::from("SectionC"),
            length_bars: 24.0,
        },
    )
    .unwrap(); // SectionId(17)
    initial_state.revision = Rev(1);

    let mut server_state = initial_state.clone();
    let mut server_log: alloc::vec::Vec<OpLogRecord> = alloc::vec![];

    // Client A and Client B initialize with exact same state at Rev(1)
    let mut client_a = SyncStudioCore::with_core_and_sync(
        StudioCore::with_state(initial_state.clone()),
        SyncEngine::new("collab-epos", "clientA"),
    );
    let mut client_b = SyncStudioCore::with_core_and_sync(
        StudioCore::with_state(initial_state),
        SyncEngine::new("collab-epos", "clientB"),
    );

    assert_eq!(client_a.sync_engine.state(), SyncState::LocalOffline);
    assert_eq!(client_b.sync_engine.state(), SyncState::LocalOffline);

    // ========================================================================
    // Client A: 20 offline edits
    // ========================================================================
    let a_intents = [
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-3.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(1),
            pan: Pan(-0.25),
        },
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(1),
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(11),
            name: alloc::string::String::from("LeadSynthSolo"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(11),
            volume: Db(-6.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(11),
            pan: Pan(0.4),
        },
        StudioIntent::SetTrackColor {
            track_id: TrackId(11),
            color_hex: alloc::string::String::from("#ff5500"),
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(12),
            name: alloc::string::String::from("SubBassDeep"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(12),
            volume: Db(-2.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(12),
            pan: Pan(-0.15),
        },
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(21)),
            device_type: alloc::string::String::from("distortion"),
            slot_index: 0,
        },
        StudioIntent::SetDeviceParam {
            track_id: TrackId(11),
            device_id: DeviceId(21),
            param_id: ParamId(1),
            value: 0.8,
        },
        StudioIntent::InsertDevice {
            track_id: TrackId(12),
            device_id: Some(DeviceId(22)),
            device_type: alloc::string::String::from("filter"),
            slot_index: 0,
        },
        StudioIntent::SetDeviceParam {
            track_id: TrackId(12),
            device_id: DeviceId(22),
            param_id: ParamId(2),
            value: 0.45,
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(31)),
            position: Beat(0.0),
            label: alloc::string::String::from("Intro"),
            color_hex: None,
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(32)),
            position: Beat(16.0),
            label: alloc::string::String::from("Verse"),
            color_hex: None,
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(33)),
            position: Beat(32.0),
            label: alloc::string::String::from("Chorus"),
            color_hex: None,
        },
        StudioIntent::ResizeSection {
            section_id: SectionId(15),
            new_length_bars: 12.0,
        },
        StudioIntent::RenameSection {
            section_id: SectionId(16),
            new_name: alloc::string::String::from("SectionBVerse"),
        },
        StudioIntent::SetLoopRegion {
            start: Beat(16.0),
            end: Beat(32.0),
        },
    ];

    for intent in a_intents {
        client_a.apply_intent(intent).expect("client A edit");
    }
    assert_eq!(client_a.sync_engine.outbox_len(), 20);

    // ========================================================================
    // Client B: 20 offline edits (different non-conflicting domains and entities)
    // ========================================================================
    let b_intents = [
        StudioIntent::SetTempoBpm { bpm: 126.0 },
        StudioIntent::SetTimeSignature {
            numerator: 3,
            denominator: 4,
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(13),
            name: alloc::string::String::from("ElectroDrums"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(13),
            volume: Db(-1.5),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(13),
            pan: Pan(0.0),
        },
        StudioIntent::SetTrackColor {
            track_id: TrackId(13),
            color_hex: alloc::string::String::from("#00aaff"),
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 1,
            step: 0,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 1,
            step: 4,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 1,
            step: 8,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 1,
            step: 12,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 2,
            step: 2,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 2,
            step: 6,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 2,
            step: 10,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 2,
            step: 14,
        },
        StudioIntent::SetDrumStepVelocity {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 1,
            step: 0,
            velocity: 120,
        },
        StudioIntent::SetDrumEuclid {
            track_id: TrackId(13),
            pattern_index: 0,
            voice: 3,
            hits: 5,
            steps: 16,
            rotation: 1,
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(14),
            name: alloc::string::String::from("AtmospherePad"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(14),
            volume: Db(-8.0),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(34)),
            position: Beat(48.0),
            label: alloc::string::String::from("Bridge"),
            color_hex: None,
        },
        StudioIntent::ResizeSection {
            section_id: SectionId(17),
            new_length_bars: 32.0,
        },
    ];

    for intent in b_intents {
        client_b.apply_intent(intent).expect("client B edit");
    }
    assert_eq!(client_b.sync_engine.outbox_len(), 20);

    // ========================================================================
    // Reconnect Client A to Server
    // ========================================================================
    client_a.sync_engine.connect().expect("client A connect");
    let hello_a = client_a
        .sync_engine
        .initiate_handshake()
        .expect("client A hello");
    assert_eq!(hello_a.last_seen_server_rev, Rev(1));
    assert_eq!(hello_a.outbox_len, 20);

    // Server has no missed ops for Client A
    let catchup_for_a = ServerCatchUp::new(server_state.revision, alloc::vec![], 500);
    let outcome_a = client_a
        .sync_engine
        .process_server_catchup(catchup_for_a, &mut client_a.core.state)
        .expect("client A catchup");
    assert!(outcome_a.is_synced());
    let ack_a = outcome_a.ack().expect("ack A");
    assert_eq!(ack_a.rebased_ops.len(), 20);

    // Server applies Client A's 20 ops sequentially
    for op in &ack_a.rebased_ops {
        tona_studio_core::reduce_intent(&mut server_state, op.intent.clone())
            .expect("server apply A");
        server_log.push(op.clone());
    }
    assert_eq!(server_state.revision, Rev(21));
    assert_eq!(client_a.core.state.revision, Rev(21));
    assert_eq!(client_a.sync_engine.state(), SyncState::OnlineSynced);

    // ========================================================================
    // Reconnect Client B to Server (with missed ops from Client A)
    // ========================================================================
    client_b.sync_engine.connect().expect("client B connect");
    let hello_b = client_b
        .sync_engine
        .initiate_handshake()
        .expect("client B hello");
    assert_eq!(hello_b.last_seen_server_rev, Rev(1));
    assert_eq!(hello_b.outbox_len, 20);

    // Server sends catchup to Client B containing Client A's 20 missed ops!
    let catchup_for_b = ServerCatchUp::new(server_state.revision, server_log.clone(), 500);
    let outcome_b = client_b
        .sync_engine
        .process_server_catchup(catchup_for_b, &mut client_b.core.state)
        .expect("client B OT rebase catchup");

    assert!(outcome_b.is_synced());
    let ack_b = outcome_b.ack().expect("ack B");
    assert_eq!(ack_b.rebased_ops.len(), 20);

    // Server applies Client B's 20 rebased ops
    let mut b_server_ops = alloc::vec![];
    for op in &ack_b.rebased_ops {
        tona_studio_core::reduce_intent(&mut server_state, op.intent.clone())
            .expect("server apply B");
        b_server_ops.push(op.clone());
    }
    assert_eq!(server_state.revision, Rev(41));
    assert_eq!(client_b.core.state.revision, Rev(41));
    assert_eq!(client_b.sync_engine.state(), SyncState::OnlineSynced);

    // ========================================================================
    // Push Client B's ops to Client A
    // ========================================================================
    for op in &b_server_ops {
        tona_studio_core::reduce_intent(&mut client_a.core.state, op.intent.clone())
            .expect("client A apply B's ops");
    }
    assert_eq!(client_a.core.state.revision, Rev(41));

    // ========================================================================
    // Convergence Invariants: Client A == Client B == Server
    // ========================================================================
    assert_eq!(server_state.revision, Rev(41));
    assert_eq!(client_a.core.state.revision, Rev(41));
    assert_eq!(client_b.core.state.revision, Rev(41));

    // Full state equality assertions
    assert_eq!(client_a.core.state, server_state);
    assert_eq!(client_b.core.state, server_state);
    assert_eq!(client_a.core.state, client_b.core.state);

    // Structural checks:
    // Tracks: 1 (Master) + 2 (from A: LeadSynth, SubBass) + 2 (from B: DrumRack, PadAmbience) = 5 tracks
    assert_eq!(server_state.tracks.len(), 5);
    assert_eq!(client_a.core.state.tracks.len(), 5);
    assert_eq!(client_b.core.state.tracks.len(), 5);

    // Markers: 3 from A + 1 from B = 4 markers
    assert_eq!(server_state.markers.len(), 4);
    assert_eq!(client_a.core.state.markers.len(), 4);
    assert_eq!(client_b.core.state.markers.len(), 4);

    // Sections: 2 from A + 1 from B = 3 sections
    assert_eq!(server_state.sections.len(), 3);
    assert_eq!(client_a.core.state.sections.len(), 3);
    assert_eq!(client_b.core.state.sections.len(), 3);

    // Transport: tempo 126.0 (from B), time sig 3/4 (from B), loop 4..8 bars = 12..24 beats in 3/4
    assert_eq!(server_state.transport.bpm, 126.0);
    assert_eq!(server_state.transport.time_signature, (3, 4));
    assert_eq!(server_state.transport.loop_region, (Beat(12.0), Beat(24.0)));
    assert!(!server_state.transport.loop_enabled);

    // Drum steps from B present on all replicas (8 manual + 16 euclid steps = 24 total)
    let drum_track = server_state.find_track(TrackId(13)).unwrap();
    assert_eq!(drum_track.drum_patterns[0].steps.len(), 24);
}
