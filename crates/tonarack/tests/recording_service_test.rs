use audio_engine::{
    commands::AudioCommand, engine::CommandReceiver, graph::NodeId,
    modules::oscillator::OscillatorNode, offline_renderer::OfflineRenderContext,
    queues::CommandQueue,
};
use tonarack::audio::recording_service::{BackgroundRecordingService, RecordingConfig};

#[test]
fn test_recording_service_lifecycle() {
    // 1. Setup Engine & Service
    let mut context = OfflineRenderContext::new(48000.0, 2);
    let mut service = BackgroundRecordingService::new();

    let tx = CommandQueue::new();
    let context_sender = context.command_sender();

    let osc_id = NodeId::new();
    tx.send(AudioCommand::SpawnNode(
        osc_id,
        Box::new(OscillatorNode::default()),
    ))
    .unwrap();
    tx.send(AudioCommand::SetMasterOutput(Some(osc_id)))
        .unwrap();

    // 2. Start Recording
    let temp_path_gen = format!(
        "{}/../../target/test_rec_service_{}.wav",
        env!("CARGO_MANIFEST_DIR"),
        std::process::id()
    );
    let temp_path = &temp_path_gen;
    service
        .start_recording(
            &tx,
            osc_id,
            "out",
            RecordingConfig {
                path: temp_path.clone(),
                sample_rate: 48000,
                channels: 2,
                target_rate: None,
            },
        )
        .unwrap();

    tx.send(AudioCommand::SetTransportRecording(true)).unwrap();

    assert_eq!(service.active_recordings().len(), 1);

    // Flush commands to context
    while let Some(cmd) = tx.try_receive() {
        context_sender.send(cmd).unwrap();
    }

    // 3. Render some audio to trigger commands and processing
    context.render(0.5, |_| {});

    // 4. Stop Recording (sends command, returns handle)
    let thread_handle = service.stop_recording(&tx, osc_id, "out").unwrap();
    assert_eq!(service.active_recordings().len(), 0);

    // Flush commands to context again
    while let Some(cmd) = tx.try_receive() {
        context_sender.send(cmd).unwrap();
    }

    // We NEED to render at least once so the engine can handle the RemoveTrackingTap command
    context.render(0.01, |_| {});

    // Now we can join the thread
    if let Some(handle) = thread_handle {
        handle.join().unwrap();
    }

    // 5. Verify file exists and has data (basic check)
    let out_path = std::path::Path::new(temp_path);
    if !out_path.exists() {
        println!("FILE DOES NOT EXIST: {temp_path}");
        if let Some(parent) = out_path.parent() {
            match std::fs::read_dir(parent) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        println!("  In target: {:?}", entry.file_name());
                    }
                }
                Err(err) => println!("  Failed to read {}: {err}", parent.display()),
            }
        }
    }
    let metadata = std::fs::metadata(temp_path).unwrap();
    assert!(metadata.len() > 44); // More than just the header

    // Clean up
    std::fs::remove_file(temp_path).unwrap();
}
