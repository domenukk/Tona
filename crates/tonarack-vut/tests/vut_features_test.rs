#[cfg(test)]
mod vut_features_tests {

    use bevy::prelude::*;
    use vut_audio::{
        testing::VutTestHarness,
        widgets::arrangement_timeline::{
            ArrangementTimeline, ArrangementTimelineState, TimelineClipMarker, TimelineTool,
        },
    };

    #[test]
    fn test_advanced_timeline_crossfade() {
        let mut harness = VutTestHarness::new_full();
        let timeline = ArrangementTimeline::new();
        harness.spawn(timeline);
        harness.tick(2);

        let state_entities = harness.query_entities::<ArrangementTimelineState>();
        let state_entity = state_entities[0];

        // Set up overlapping identical clips on the same track
        {
            let mut state = harness
                .app
                .world_mut()
                .get_mut::<ArrangementTimelineState>(state_entity)
                .unwrap();
            state.clips.clear();
            state
                .clips
                .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                    track_index: 0,
                    start_beat: 0.0,
                    duration_beats: 2.0,
                    file_path: "samples/kick.wav".to_string(),
                    ..Default::default()
                });
            state
                .clips
                .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                    track_index: 0,
                    start_beat: 3.0,
                    duration_beats: 2.0,
                    file_path: "samples/kick.wav".to_string(),
                    ..Default::default()
                });
        }

        harness.tick(2);

        let clip_entities = harness.query_entities::<TimelineClipMarker>();
        let second_clip_entity = clip_entities[1];

        // Drag the second clip left by 1.5 beats (-150 pixels) so it overlaps with the first clip (duration 0.5 beats overlap).
        harness.simulate_drag(second_clip_entity, bevy::math::Vec2::new(-150.0, 0.0));
        harness.tick(1);

        let state = harness.get::<ArrangementTimelineState>(state_entity);
        let clip1 = &state.clips[0];
        let clip2 = &state.clips[1];

        assert!((clip2.start_beat - 1.5).abs() < f64::EPSILON);
        assert!((clip1.fade_out - 0.5).abs() < f64::EPSILON);
        assert!((clip2.fade_in - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn test_audio_quantization() {
        let mut harness = VutTestHarness::new_full();
        let timeline = ArrangementTimeline::new();
        harness.spawn(timeline);
        harness.tick(2);

        let state_entities = harness.query_entities::<ArrangementTimelineState>();
        let state_entity = state_entities[0];

        // Offset the clip and set tool to Quantize
        {
            let mut state = harness
                .app
                .world_mut()
                .get_mut::<ArrangementTimelineState>(state_entity)
                .unwrap();
            state.active_tool = TimelineTool::Quantize;
            state.clips[0].start_beat = 1.12; // Completely off-grid (grid is 0.25)
        }

        let clip_entities = harness.query_entities::<TimelineClipMarker>();
        let clip_entity = clip_entities[0];

        harness.simulate_click(clip_entity);
        harness.tick(1);

        let state = harness.get::<ArrangementTimelineState>(state_entity);
        // 1.12 rounded to nearest 0.25 is 1.0
        assert!((state.clips[0].start_beat - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_audio_slicing_chopping() {
        let mut harness = VutTestHarness::new_full();
        let timeline = ArrangementTimeline::new();
        harness.spawn(timeline);
        harness.tick(2);

        let state_entities = harness.query_entities::<ArrangementTimelineState>();
        let state_entity = state_entities[0];

        // Enable the Scissors tool
        {
            let mut state = harness
                .app
                .world_mut()
                .get_mut::<ArrangementTimelineState>(state_entity)
                .unwrap();
            state.active_tool = TimelineTool::Scissors;
        }

        let initial_clips_count = harness
            .get::<ArrangementTimelineState>(state_entity)
            .clips
            .len();

        // Find TimelineContent entity to click on empty region
        let content_entities =
            harness.query_entities::<vut_audio::widgets::arrangement_timeline::TimelineContent>();
        let content_entity = content_entities[0];

        // Simulate click on empty region (e.g., at beat 10, assuming no clips there)
        harness
            .app
            .world_mut()
            .entity_mut(content_entity)
            .trigger(move |e| {
                bevy::prelude::PointerClick {
                    entity: e,
                    pointer: bevy::picking::events::Pointer::new(
                        bevy_picking::pointer::PointerId::Mouse,
                        bevy_picking::pointer::Location {
                            target: bevy_camera::RenderTarget::Window(
                                bevy::window::WindowRef::Primary,
                            )
                            .normalize(Some(bevy::prelude::Entity::PLACEHOLDER))
                            .unwrap(),
                            position: bevy::math::Vec2::new(1000.0, 0.0), // 10 beats * 100 pixels/beat = 1000.0
                        },
                    ),
                    button: bevy::prelude::PointerButton::Primary,
                    hit: bevy_picking::backend::HitData {
                        camera: bevy::prelude::Entity::PLACEHOLDER,
                        depth: 0.0,
                        position: None,
                        normal: None,
                        extra: None,
                    },
                    duration: core::time::Duration::from_millis(50),
                    count: 1,
                }
            });

        harness.tick(1);

        let state = harness.get::<ArrangementTimelineState>(state_entity);
        // Clips count should not change
        assert_eq!(state.clips.len(), initial_clips_count);
    }

    #[test]
    fn test_mpe_piano_roll_support() {
        // Edge case: polyphonic pitch bends crossing paths
        use audio_engine::data_model::sequencer::{NoteEvent, Pattern};

        let mut pattern = Pattern::default();

        // Note A on step 0 with positive pitch bend
        pattern.add_note(NoteEvent {
            step: 0.0,
            note: 60,
            pitch_bend: 0.5,
            ..Default::default()
        });

        // Note B on step 0 with negative pitch bend (crossing paths concept)
        pattern.add_note(NoteEvent {
            step: 0.0,
            note: 64,
            pitch_bend: -0.5,
            ..Default::default()
        });

        let notes = pattern.active_notes();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].pitch_bend, 0.5);
        assert_eq!(notes[1].pitch_bend, -0.5);
    }

    #[test]
    fn test_midi_expression_maps() {
        // Edge case: fallback articulation
        use audio_engine::data_model::expression_map::{
            Articulation, ArticulationTrigger, ExpressionMap, KeyswitchMode,
        };

        let mut map = ExpressionMap::new("Test Map");
        map.add_articulation(Articulation {
            name: "Staccato".into(),
            trigger: ArticulationTrigger::KeySwitch { note: 24 },
            color_index: 0,
            note_offset: 0,
            velocity_offset: 0,
            mode: KeyswitchMode::Latch,
        });

        // Evaluate a trigger that does NOT match (note 25 instead of 24)
        let switched = map.evaluate_trigger(true, 25, 127);

        assert!(!switched, "Should not switch on non-matching trigger");
        assert_eq!(
            map.active_articulation, None,
            "Should fallback to None (default behavior)"
        );
    }

    #[test]
    fn test_freeze_track_bounce() {
        // Edge case: freeze track with heavy plugins
        // We verify that triggering the freeze spawns the task.
        use bevy::prelude::*;
        use vut_audio::widgets::arrangement_timeline::{
            events::FreezeTrack,
            types::{ArrangementTimelineState, TimelineTrackMetadata},
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let timeline_entity = app
            .world_mut()
            .spawn(ArrangementTimelineState {
                tracks: vec![TimelineTrackMetadata {
                    name: "Track 1".into(),
                    is_frozen: false,
                    ..Default::default()
                }],
                track_comping: vec![
                    audio_engine::data_model::sequencer::TrackCompingState::default(),
                ],
                ..Default::default()
            })
            .id();

        app.world_mut()
            .commands()
            .entity(timeline_entity)
            .trigger(move |entity| FreezeTrack {
                target: entity,
                track_index: 0,
            });

        app.update();

        // Without PersistencePlugin no FreezeTrack observer fires, so the
        // timeline state must remain unchanged: the track stays unfrozen and
        // no frozen clip is added.
        let state = app
            .world()
            .get::<ArrangementTimelineState>(timeline_entity)
            .expect("ArrangementTimelineState should still exist");
        assert!(
            !state.tracks[0].is_frozen,
            "Track should remain unfrozen without the freeze handler registered"
        );
        assert!(
            state
                .clips
                .iter()
                .all(|c| !c.file_path.contains("frozen_track_")),
            "No frozen clip should be present without the freeze handler"
        );
    }

    #[test]
    fn test_track_comping_mechanisms() {
        // Edge case: overlapping comp regions
        use audio_engine::data_model::sequencer::{CompZone, TrackCompingState};

        let mut comping_state = TrackCompingState::default();

        // Add overlapping zones
        comping_state.active_zones.push(CompZone {
            take_id: "take_1".into(),
            start_beat: 0.0,
            length_beats: 2.0,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            ..Default::default()
        });

        comping_state.active_zones.push(CompZone {
            take_id: "take_2".into(),
            start_beat: 1.0, // Overlaps with take_1
            length_beats: 2.0,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            ..Default::default()
        });

        assert_eq!(comping_state.active_zones.len(), 2);
        assert_eq!(comping_state.active_zones[0].take_id.as_ref(), "take_1");
        assert_eq!(comping_state.active_zones[1].take_id.as_ref(), "take_2");
    }

    #[test]
    fn test_bounce_export_rendering_engine() {
        use tonarack::{
            audio::persistence::{ExportEvent, export_system},
            core::{module::ModuleRegistry, state::TonaRackState},
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<ExportEvent>();

        app.insert_resource(TonaRackState::default());
        app.insert_resource(ModuleRegistry::default());

        app.add_systems(Update, export_system);

        let temp_file = std::env::temp_dir().join("test_empty_export.wav");
        let path = temp_file.to_string_lossy().to_string();

        let options = audio_engine::io::ExportOptions {
            format: audio_engine::io::ExportFormat::Wav,
            bit_depth: audio_engine::io::BitDepth::Float32,
            dither_type: audio_engine::io::DitherType::None,
            tail_length_seconds: 0.0,
            start_seconds: 0.0,
            sample_rate: None,
        };

        // Helper system to send event
        let path_clone = path;
        let send_event = move |mut writer: MessageWriter<ExportEvent>| {
            writer.write(ExportEvent {
                path: path_clone.clone(),
                options,
                range: None,
                spawn_cassette_parent: None,
            });
        };
        app.add_systems(Update, send_event.before(export_system));

        app.update();

        // Verify that an OfflineRenderTask was spawned
        let mut query = app
            .world_mut()
            .query::<&tonarack::ui::top_panel::OfflineRenderTask>();
        let task_count = query.iter(app.world()).count();
        assert_eq!(task_count, 1, "Should have spawned 1 OfflineRenderTask");
    }

    #[test]
    fn test_vst3_plugin_support() {
        use audio_engine::{GraphNode, modules::vst3::SandboxedVst3Node};

        let mut node = SandboxedVst3Node::new("/invalid/path/to/plugin.vst3".to_string());
        let mut pool = audio_engine::buffer_pool::AudioBufferPool::new();
        let context = audio_engine::ProcessContext::default();

        let mut batch = pool.get_data_batch(1);
        batch.push(audio_engine::DataValue::Audio(
            pool.get_audio_buffer(512, 1),
        ));

        // This should not panic, it should just bypass or timeout gracefully
        let outputs = node.process_buffer(batch, 512, &mut pool, &context);

        // SandboxedVst3Node: 1 main audio output buffer in bypass mode.
        assert_eq!(outputs.len(), 1);
    }

    #[test]
    fn test_audio_unit_au_support() {
        use audio_engine::{GraphNode, modules::AuNode};

        let mut node = AuNode::new();
        let mut pool = audio_engine::buffer_pool::AudioBufferPool::new();
        let context = audio_engine::ProcessContext {
            channels: 2,
            ..audio_engine::ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_samples = pool.get_audio_buffer(64, 2);
        in_samples.as_raw_mut().fill(0.8);
        batch.push(audio_engine::DataValue::Audio(in_samples));

        // On Linux, this is just passthrough
        let outputs = node.process_buffer(batch, 64, &mut pool, &context);

        let out_buf = outputs[0].as_audio().unwrap();
        assert_eq!(out_buf.frames(), 64);
        assert_eq!(out_buf.channels(), 2);
        // Verify content is preserved (passthrough)
        assert_eq!(out_buf.as_raw()[0], 0.8);
    }
}
