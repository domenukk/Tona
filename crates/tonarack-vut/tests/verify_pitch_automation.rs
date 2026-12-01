use audio_engine::queues::CommandReceiver;
use bevy::prelude::*;
use tonarack::audio::backend::{AudioBackend, AudioCommand};
use tonarack_vut::ui::handlers::handle_update_pitch_automation;
use uuid::Uuid;
use vut_audio::widgets::pitch_editor::{PitchBlob, PitchEditorState, UpdatePitchAutomationEvent};

#[test]
fn test_pitch_automation_event_sends_audio_command() {
    let mut app = App::new();

    // Create a CommandQueue
    let command_queue = audio_engine::queues::CommandQueue::new();
    let command_queue_clone = command_queue.clone();

    // Insert AudioBackend resource
    app.insert_resource(AudioBackend {
        command_sender: command_queue,
        ..Default::default()
    });

    // Add the observer
    app.add_observer(handle_update_pitch_automation);

    // Spawn an entity with PitchEditorState
    let node_target = Uuid::new_v4();
    let entity = app
        .world_mut()
        .spawn(PitchEditorState {
            node_target: Some(audio_engine::NodeId(node_target)),
            ..Default::default()
        })
        .id();

    // Trigger the event
    let blobs = vec![
        PitchBlob {
            start_beat: 0.0,
            duration_beats: 1.0,
            pitch_semitones: 2.0,
        },
        PitchBlob {
            start_beat: 2.0,
            duration_beats: 1.0,
            pitch_semitones: -1.0,
        },
    ];

    app.world_mut().trigger(UpdatePitchAutomationEvent {
        target: entity,
        blobs,
    });

    // Verify that the command was received
    let command = command_queue_clone.try_receive();
    assert!(command.is_some(), "Expected a command to be received");

    if let Some(AudioCommand::UpdateAutomation(curves)) = command {
        assert_eq!(curves.len(), 1);
        let curve = &curves[0];
        assert_eq!(curve.node_target, audio_engine::graph::NodeId(node_target));
        assert_eq!(
            curve.target_param,
            audio_engine::data_model::arranger::ParameterId::Custom("pitch".into())
        );
        assert_eq!(curve.lane.points.len(), 4);

        // First blob
        assert_eq!(curve.lane.points[0].position_beats, 0.0);
        assert_eq!(curve.lane.points[0].value, 2.0);
        assert_eq!(
            curve.lane.points[0].curve,
            audio_engine::data_model::automation::CurveType::Hold
        );

        assert_eq!(curve.lane.points[1].position_beats, 1.0);
        assert_eq!(curve.lane.points[1].value, 0.0);
        assert_eq!(
            curve.lane.points[1].curve,
            audio_engine::data_model::automation::CurveType::Hold
        );

        // Second blob
        assert_eq!(curve.lane.points[2].position_beats, 2.0);
        assert_eq!(curve.lane.points[2].value, -1.0);
        assert_eq!(
            curve.lane.points[2].curve,
            audio_engine::data_model::automation::CurveType::Hold
        );

        assert_eq!(curve.lane.points[3].position_beats, 3.0);
        assert_eq!(curve.lane.points[3].value, 0.0);
        assert_eq!(
            curve.lane.points[3].curve,
            audio_engine::data_model::automation::CurveType::Hold
        );
    } else {
        panic!("Expected AudioCommand::UpdateAutomation, got {command:?}");
    }
}

#[test]
fn test_pitch_automation_updates_timeline() {
    let mut app = App::new();

    // Insert AudioBackend resource (needed for handler)
    let command_queue = audio_engine::queues::CommandQueue::new();
    app.insert_resource(AudioBackend {
        command_sender: command_queue,
        ..Default::default()
    });

    app.add_observer(handle_update_pitch_automation);

    // Spawn timeline entity
    let timeline_entity = app
        .world_mut()
        .spawn(
            vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState {
                clips: vec![
                    vut_audio::widgets::arrangement_timeline::types::TimelineClip::default(),
                ],
                ..Default::default()
            },
        )
        .id();

    // Spawn editor entity
    let entity = app
        .world_mut()
        .spawn(PitchEditorState {
            node_target: Some(audio_engine::NodeId(Uuid::new_v4())),
            clip_index: Some(0),
            ..Default::default()
        })
        .id();

    let blobs = vec![PitchBlob {
        start_beat: 1.0,
        duration_beats: 2.0,
        pitch_semitones: 5.0,
    }];

    app.world_mut().trigger(UpdatePitchAutomationEvent {
        target: entity,
        blobs,
    });

    // Verify timeline was updated
    let timeline_state = app
        .world()
        .get::<vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>(
            timeline_entity,
        )
        .unwrap();
    let clip = &timeline_state.clips[0];
    assert!(clip.pitch_curve.is_some());
    let curve = clip.pitch_curve.as_ref().unwrap();
    assert_eq!(curve.lane.points.len(), 2);
    assert_eq!(curve.lane.points[0].position_beats, 1.0);
    assert_eq!(curve.lane.points[0].value, 5.0);
}

#[test]
fn test_sync_pitch_editor_with_clip() {
    let mut app = App::new();

    app.add_systems(
        Update,
        vut_audio::widgets::pitch_editor::sync_pitch_editor_with_clip,
    );

    // Spawn timeline entity
    app.world_mut().spawn(
        vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState {
            clips: vec![
                vut_audio::widgets::arrangement_timeline::types::TimelineClip {
                    pitch_curve: Some(audio_engine::data_model::arranger::PitchCurve {
                        lane: audio_engine::data_model::AutomationLane {
                            points: vec![
                                audio_engine::data_model::automation::AutomationPoint {
                                    position_beats: 1.0,
                                    value: 5.0,
                                    curve: audio_engine::data_model::automation::CurveType::Hold,
                                },
                                audio_engine::data_model::automation::AutomationPoint {
                                    position_beats: 3.0,
                                    value: 0.0,
                                    curve: audio_engine::data_model::automation::CurveType::Hold,
                                },
                            ],
                            loop_start_idx: None,
                            loop_end_idx: None,
                        },
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    );

    // Spawn editor entity
    let entity = app
        .world_mut()
        .spawn(PitchEditorState {
            clip_index: Some(0),
            ..Default::default()
        })
        .id();

    // Run systems to trigger sync
    app.update();

    // Verify editor state was updated
    let state = app.world().get::<PitchEditorState>(entity).unwrap();
    assert_eq!(state.blobs.len(), 1);
    assert_eq!(state.blobs[0].start_beat, 1.0);
    assert_eq!(state.blobs[0].duration_beats, 2.0);
    assert_eq!(state.blobs[0].pitch_semitones, 5.0);
}

#[test]
fn test_rebuild_pitch_editor_blobs() {
    let mut app = App::new();

    app.add_systems(
        Update,
        vut_audio::widgets::pitch_editor::rebuild_pitch_editor_blobs,
    );

    // Spawn content entity
    let content_entity = app
        .world_mut()
        .spawn(vut_audio::widgets::pitch_editor::PitchEditorContent)
        .id();

    // Spawn editor entity with some blobs
    app.world_mut().spawn((PitchEditorState {
        blobs: vec![PitchBlob {
            start_beat: 1.0,
            duration_beats: 2.0,
            pitch_semitones: 5.0,
        }],
        ..Default::default()
    },));

    // Run systems to trigger rebuild
    app.update();

    // Verify that a blob entity was spawned as child of content
    let children = app.world().get::<Children>(content_entity);
    assert!(children.is_some(), "Expected children on content entity");
    let children = children.unwrap();
    assert_eq!(children.len(), 101, "Expected 100 waveform bars + 1 blob");

    let mut found_blob = false;
    for child in children.iter() {
        if let Some(blob_view) = app
            .world()
            .get::<vut_audio::widgets::pitch_editor::PitchBlobView>(child)
        {
            assert_eq!(blob_view.index, 0);
            found_blob = true;
            break;
        }
    }
    assert!(found_blob, "Expected to find a PitchBlobView child");
}
