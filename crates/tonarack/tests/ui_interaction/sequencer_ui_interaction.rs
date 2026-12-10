#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::backend::AudioCommand,
        modules::universal_sequencer::{SequencerPlayButton, UniversalSequencerPlugin},
        ui::widgets::svg_icons::{SvgIcon, SvgIconKind},
    };
    use vut::Interaction;

    #[test]
    fn test_sequencer_play_interaction() {
        use audio_engine::engine::CommandReceiver;

        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(UniversalSequencerPlugin);
        app.insert_resource(tonarack::core::state::TonaRackState::default());
        app.init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(tonarack::audio::graph::AudioGraph::default());

        // Mock AudioBackend
        let tx = audio_engine::queues::CommandQueue::new();
        let rx = tx.clone();
        app.insert_resource(tonarack::audio::backend::AudioBackend {
            command_sender: tx,
            ..Default::default()
        });

        // Spawn Button with vector SvgIcon child
        let mut icon_entity = Entity::PLACEHOLDER;
        let button_entity = app
            .world_mut()
            .spawn((
                Node::default(),
                SequencerPlayButton,
                Interaction::Pressed, // Simulate click
            ))
            .with_children(|parent| {
                icon_entity = parent
                    .spawn(SvgIcon {
                        kind: SvgIconKind::PlayTriangle,
                        color: Color::WHITE,
                    })
                    .id();
            })
            .id();
        assert!(
            app.world()
                .get::<SequencerPlayButton>(button_entity)
                .is_some(),
            "Button entity should have SequencerPlayButton component"
        );

        // Run Schedule
        app.update();

        // Check if command was sent
        let mut found_play_cmd = false;
        while let Some(cmd) = rx.try_receive() {
            if let AudioCommand::SetTransportPlaying(playing) = cmd {
                found_play_cmd = true;
                // We expect it to toggle to TRUE (playing) initially or just send the command.
                // Since we don't know current state, any SetTransportPlaying is good.
                println!("Received SetTransportPlaying: {playing}");
            }
        }

        assert!(
            found_play_cmd,
            "Should have sent SetTransportPlaying command"
        );
        assert_eq!(
            app.world().get::<SvgIcon>(icon_entity).unwrap().kind,
            SvgIconKind::StopSquare,
            "Sequencer play icon should switch to StopSquare while playing"
        );
    }
}
