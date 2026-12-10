use super::*;

#[test]
fn test_session_audio_recorder_lifecycle() {
    let target_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target_dir).expect("target dir must exist");
    let file_path = target_dir.join(format!("test_capture_{}.wav", uuid::Uuid::new_v4()));
    let file_path_str = file_path.to_string_lossy().to_string();

    let mut recorder = SessionAudioRecorder::try_create(&file_path_str, 48000, 2)
        .expect("SessionAudioRecorder creation should succeed");

    let capture = recorder.capture();
    let test_buffer = vec![0.1f32; 1024];
    capture.record(&test_buffer);
    assert_eq!(recorder.dropped_chunks(), 0);

    std::thread::sleep(std::time::Duration::from_millis(100));
    recorder.stop_and_wait();

    assert!(file_path.exists(), "Recorded file must exist");
    let metadata = std::fs::metadata(&file_path).expect("File metadata must be readable");
    assert!(
        metadata.len() >= 44 + 4096,
        "File length ({}) must include header and samples",
        metadata.len()
    );

    if file_path.exists()
        && let Err(err) = std::fs::remove_file(&file_path)
    {
        bevy::log::debug!("Temporary test audio file cleanup notice: {err}");
    }
}

#[test]
fn test_command_status_channel_dropped_ack_and_nack_surface_in_backend_health() {
    let backend = AudioBackend::default();
    let mut tracker = AudioDiagnosticsTracker::default();
    let baseline = backend.health_snapshot();
    let init_deltas = tracker.observe(baseline);
    assert_eq!(init_deltas.dropped_acks, baseline.dropped_ack_count);

    for idx in 0..(STATUS_QUEUE_CAPACITY + 5) {
        backend.command_channel.send_ack(CommandAck {
            command_id: idx as u64,
            command_name: "SpawnNode".to_string(),
            node_id: None,
        });
    }
    for idx in 0..(STATUS_QUEUE_CAPACITY + 3) {
        backend.command_channel.send_nack(CommandNack {
            command_id: idx as u64,
            command_name: "UpdateTopology".to_string(),
            node_id: None,
            error: "queue full".to_string(),
        });
    }

    let snap = backend.health_snapshot();
    assert!(
        snap.dropped_ack_count >= baseline.dropped_ack_count + 5,
        "Expected >= 5 dropped ACKs, baseline={}, current={}",
        baseline.dropped_ack_count,
        snap.dropped_ack_count
    );
    assert!(
        snap.dropped_nack_count >= baseline.dropped_nack_count + 3,
        "Expected >= 3 dropped NACKs, baseline={}, current={}",
        baseline.dropped_nack_count,
        snap.dropped_nack_count
    );

    let deltas = tracker.observe(snap);
    assert!(deltas.dropped_acks >= 5);
    assert!(deltas.dropped_nacks >= 3);
}

#[test]
fn test_session_audio_capture_dropped_chunks_surface_in_backend_health() {
    let (capture, rx) = SessionAudioCapture::new_bounded_for_test(2, 64);
    assert_eq!(capture.dropped_chunks(), 0);

    let valid_chunk = [0.2_f32; 64];
    capture.record(&valid_chunk);
    capture.record(&valid_chunk);
    assert_eq!(capture.dropped_chunks(), 0);

    // Pool is now exhausted (2 preallocated buffers in flight inside `rx`).
    capture.record(&valid_chunk);
    capture.record(&valid_chunk);
    assert_eq!(capture.dropped_chunks(), 2);

    // Oversized chunk relative to preallocated capacity also increments `dropped_chunks`.
    let recycled = rx.try_recv().expect("first captured buffer must be queued");
    assert_eq!(recycled.len(), 64);

    let mut backend = AudioBackend {
        active_capture: Some(capture.clone()),
        ..AudioBackend::default()
    };
    let mut tracker = AudioDiagnosticsTracker::default();
    let snap = backend.health_snapshot();
    assert_eq!(snap.dropped_capture_chunks, 2);
    let deltas = tracker.observe(snap);
    assert_eq!(deltas.dropped_capture_chunks, 2);

    capture.record(&valid_chunk);
    let snap_after = backend.health_snapshot();
    assert_eq!(snap_after.dropped_capture_chunks, 3);
    assert_eq!(tracker.observe(snap_after).dropped_capture_chunks, 1);

    backend.active_capture = None;
    assert_eq!(backend.health_snapshot().dropped_capture_chunks, 0);
}

#[test]
fn test_sync_state_wire_reroute_changes_hash() {
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    let n3 = NodeId::new();

    let wires_a = vec![crate::audio::graph::Wire {
        source_node: n1,
        source_pin: "out".to_string(),
        target_node: n2,
        target_pin: "in".to_string(),
    }];
    let wires_b = vec![crate::audio::graph::Wire {
        source_node: n1,
        source_pin: "out".to_string(),
        target_node: n3,
        target_pin: "in".to_string(),
    }];
    assert_eq!(wires_a.len(), wires_b.len());
    assert_ne!(
        compute_wires_hash(&wires_a),
        compute_wires_hash(&wires_b),
        "Rerouting a wire while keeping wire_count constant must produce a distinct wires_hash"
    );
}

#[test]
fn test_unresolvable_wire_does_not_flood_topology_updates() {
    use audio_engine::{
        engine::CommandReceiver,
        graph::{DataType, NodeDefinition, PortDefinition, PortType},
    };

    let mut app = App::new();
    let backend = AudioBackend::default();
    let rx = backend.command_sender.clone();
    app.insert_resource(backend)
        .init_resource::<SyncState>()
        .init_resource::<crate::audio::graph::AudioGraph>()
        .init_resource::<crate::core::module::ModuleRegistry>()
        .init_resource::<crate::core::state::TonaRackState>()
        .add_systems(Update, sync_audio_graph);

    let n1 = NodeId::new();
    let n2 = NodeId::new();

    app.world_mut().spawn((
        n1,
        crate::core::module::ModuleTypeComponent("MockSrc".to_string()),
        crate::audio::graph::NodeDefinitionComponent(NodeDefinition {
            name: "MockSrc".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Out",
            )],
        }),
    ));
    let n2_entity = app
        .world_mut()
        .spawn((
            n2,
            crate::core::module::ModuleTypeComponent("MockDst".to_string()),
        ))
        .id();

    app.world_mut()
        .resource_mut::<crate::audio::graph::AudioGraph>()
        .wires
        .push(crate::audio::graph::Wire {
            source_node: n1,
            source_pin: "out".to_string(),
            target_node: n2,
            target_pin: "in".to_string(),
        });

    let count_topology_cmds = || {
        let mut count = 0usize;
        while let Some(cmd) = rx.try_receive() {
            if matches!(cmd, AudioCommand::UpdateTopology { .. }) {
                count += 1;
            }
        }
        count
    };

    app.update();
    assert_eq!(count_topology_cmds(), 1);
    assert!(app.world().resource::<SyncState>().has_dropped_wires);

    // Subsequent frames with unchanged missing definition must NOT flood UpdateTopology.
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(
        count_topology_cmds(),
        0,
        "Unresolvable wire must not flood UpdateTopology on subsequent idle frames"
    );

    // Once the missing NodeDefinitionComponent arrives, topology syncs and resolves the wire.
    app.world_mut()
        .entity_mut(n2_entity)
        .insert(crate::audio::graph::NodeDefinitionComponent(
            NodeDefinition {
                name: "MockDst".into(),
                inputs: vec![PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "In",
                )],
                outputs: vec![],
            },
        ));
    app.update();
    assert_eq!(count_topology_cmds(), 1);
    assert!(!app.world().resource::<SyncState>().has_dropped_wires);

    app.update();
    assert_eq!(count_topology_cmds(), 0);
}

#[test]
fn permanently_invalid_wire_is_pruned_and_surfaces_toast() {
    use audio_engine::graph::{DataType, NodeDefinition, PortDefinition, PortType};

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let backend = AudioBackend::default();
    app.insert_resource(backend)
        .init_resource::<SyncState>()
        .init_resource::<crate::audio::graph::AudioGraph>()
        .init_resource::<crate::core::module::ModuleRegistry>()
        .init_resource::<crate::core::state::TonaRackState>()
        .add_message::<crate::audio::graph::WireDisconnected>()
        .add_systems(Update, sync_audio_graph);

    #[cfg(feature = "std")]
    app.init_resource::<crate::audio::persistence::PersistenceStatusToast>();

    let n1 = NodeId::new();
    let n2 = NodeId::new();
    app.world_mut().spawn((
        n1,
        crate::core::module::ModuleTypeComponent("MockAudio".to_string()),
        crate::audio::graph::NodeDefinitionComponent(NodeDefinition {
            name: "MockAudio".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Out",
            )],
        }),
    ));
    app.world_mut().spawn((
        n2,
        crate::core::module::ModuleTypeComponent("MockMidi".to_string()),
        crate::audio::graph::NodeDefinitionComponent(NodeDefinition {
            name: "MockMidi".into(),
            inputs: vec![PortDefinition::new(
                "midi",
                vec![DataType::Midi],
                PortType::Mandatory,
                "MIDI",
            )],
            outputs: vec![],
        }),
    ));
    app.world_mut()
        .resource_mut::<crate::audio::graph::AudioGraph>()
        .wires
        .push(crate::audio::graph::Wire {
            source_node: n1,
            source_pin: "out".to_string(),
            target_node: n2,
            target_pin: "midi".to_string(),
        });

    app.update();
    assert!(
        app.world()
            .resource::<crate::audio::graph::AudioGraph>()
            .wires
            .is_empty(),
        "Incompatible Audio -> Midi wire must be pruned instead of staying visually connected"
    );
    #[cfg(feature = "std")]
    {
        let toast = app
            .world()
            .resource::<crate::audio::persistence::PersistenceStatusToast>();
        let (msg, _) = toast
            .active
            .as_ref()
            .expect("Pruned invalid wire must post a UI toast message");
        assert!(
            msg.contains("Disconnected invalid cable") && msg.contains("Incompatible"),
            "Unexpected toast message: {msg}"
        );
        assert_eq!(
            toast.severity,
            crate::audio::persistence::StatusToastSeverity::Warning
        );
    }
}
