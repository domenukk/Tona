use tonband::{
    commands::AudioCommand, graph::NodeId, modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_native_10s_playback_no_errors() {
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let osc_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(osc_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Render 10 seconds (in blocks of 1 second or similar)
    // 48_000 sample rate -> 10.0 seconds
    let mut rendered_seconds = 0;
    while rendered_seconds < 10 {
        let out = context.render(1.0, |_| {});
        assert_eq!(out.len(), 48_000 * 2, "Failed to render full block");
        rendered_seconds += 1;
    }
}
