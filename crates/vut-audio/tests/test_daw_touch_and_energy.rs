//! Integration tests for `vut-audio` multi-touch pan/pinch (`TouchGestureArena`-aware) and
//! automatic `KeepAwake` energy-saving synchronization.

use core::time::Duration;

use bevy::{
    input::{
        InputPlugin,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
#[cfg(feature = "throttler")]
use vut::{KeepAwake, VutAppThrottler};
use vut::{TouchGestureArena, TouchGestureMessage, VutPlugin, core::PointerIdKey};
use vut_audio::{
    ArrangementTimelineState, PianoRollState, PitchEditorState, ScoreEditorState, VutAudioPlugin,
};

fn new_audio_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin::default(),
        InputPlugin,
        bevy::transform::TransformPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        bevy::text::TextPlugin,
        VutPlugin,
        VutAudioPlugin,
    ));
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    #[cfg(feature = "throttler")]
    app.insert_resource(VutAppThrottler::event_driven());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.world_mut().spawn(Camera2d);
    app
}

fn send_touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: None,
        id,
    });
    app.update();
}

#[test]
fn daw_editors_pan_on_touch_drag_zoom_on_pinch_and_respect_claimed_pointers() {
    let mut app = new_audio_app();
    let tl = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(800.0),
                height: Val::Px(200.0),
                ..default()
            },
            ArrangementTimelineState::default(),
        ))
        .id();
    let pr = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(200.0),
                width: Val::Px(800.0),
                height: Val::Px(200.0),
                ..default()
            },
            PianoRollState::default(),
        ))
        .id();
    let pe = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(400.0),
                width: Val::Px(400.0),
                height: Val::Px(200.0),
                ..default()
            },
            PitchEditorState::default(),
        ))
        .id();
    let sc = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(400.0),
                top: Val::Px(400.0),
                width: Val::Px(400.0),
                height: Val::Px(200.0),
                ..default()
            },
            ScoreEditorState::default(),
        ))
        .id();
    let other_owner = app.world_mut().spawn_empty().id();
    app.update();
    app.update();

    let init_tl_off = app
        .world()
        .get::<ArrangementTimelineState>(tl)
        .expect("tl")
        .offset;
    let init_pr_off = app.world().get::<PianoRollState>(pr).expect("pr").offset;
    let init_pr_zx = app.world().get::<PianoRollState>(pr).expect("pr").zoom_x;
    let init_pe_off = app.world().get::<PitchEditorState>(pe).expect("pe").offset;
    let init_sc_off = app.world().get::<ScoreEditorState>(sc).expect("sc").offset;

    // 1. Pan ArrangementTimeline via 1-finger touch drag (inside y=0..200).
    send_touch(&mut app, 1, TouchPhase::Started, Vec2::new(200.0, 100.0));
    send_touch(&mut app, 1, TouchPhase::Moved, Vec2::new(240.0, 115.0));
    send_touch(&mut app, 1, TouchPhase::Ended, Vec2::new(240.0, 115.0));
    let tl_st = app.world().get::<ArrangementTimelineState>(tl).expect("tl");
    assert!(
        ((tl_st.offset - init_tl_off) - Vec2::new(40.0, 15.0)).length() < 1e-3,
        "timeline offset should pan by (40, 15), got {:?}",
        tl_st.offset - init_tl_off
    );
    assert_eq!(
        app.world().get::<PianoRollState>(pr).expect("pr").offset,
        init_pr_off
    );

    // 2. Claimed pointer inside PianoRoll must be ignored.
    send_touch(&mut app, 2, TouchPhase::Started, Vec2::new(200.0, 300.0));
    app.world_mut()
        .resource_mut::<TouchGestureArena>()
        .claim_pointer(PointerIdKey(2), other_owner);
    send_touch(&mut app, 2, TouchPhase::Moved, Vec2::new(260.0, 300.0));
    send_touch(&mut app, 2, TouchPhase::Ended, Vec2::new(260.0, 300.0));
    assert_eq!(
        app.world().get::<PianoRollState>(pr).expect("pr").offset,
        init_pr_off,
        "claimed pointer must not pan PianoRoll"
    );

    // 3. 2-finger pinch inside PianoRoll scales zoom_x.
    app.world_mut().write_message(TouchGestureMessage::Pinch {
        scale_ratio: 1.25,
        pan_delta: Vec2::new(10.0, -5.0),
        focal_point: Vec2::new(300.0, 300.0),
    });
    app.update();
    let pr_st = app.world().get::<PianoRollState>(pr).expect("pr");
    assert!(pr_st.zoom_x > init_pr_zx, "pinch should zoom in PianoRoll");
    assert_eq!(pr_st.offset, init_pr_off + Vec2::new(10.0, -5.0));

    // 4. Touch pan on PitchEditor and ScoreEditor.
    send_touch(&mut app, 3, TouchPhase::Started, Vec2::new(200.0, 500.0));
    send_touch(&mut app, 3, TouchPhase::Moved, Vec2::new(225.0, 510.0));
    send_touch(&mut app, 3, TouchPhase::Ended, Vec2::new(225.0, 510.0));
    assert!(
        ((app.world().get::<PitchEditorState>(pe).expect("pe").offset - init_pe_off)
            - Vec2::new(25.0, 10.0))
        .length()
            < 1e-3
    );

    send_touch(&mut app, 4, TouchPhase::Started, Vec2::new(600.0, 500.0));
    send_touch(&mut app, 4, TouchPhase::Moved, Vec2::new(580.0, 505.0));
    send_touch(&mut app, 4, TouchPhase::Ended, Vec2::new(580.0, 505.0));
    assert!(
        ((app.world().get::<ScoreEditorState>(sc).expect("sc").offset - init_sc_off)
            - Vec2::new(-20.0, 5.0))
        .length()
            < 1e-3
    );
}

#[cfg(feature = "throttler")]
#[test]
fn timeline_keep_awake_activates_only_during_recording_or_interpolation() {
    let mut app = new_audio_app();
    let tl = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(800.0),
                height: Val::Px(200.0),
                ..default()
            },
            ArrangementTimelineState::default(),
        ))
        .id();
    app.update();
    assert!(
        app.world().get::<KeepAwake>(tl).is_none(),
        "idle ArrangementTimeline must not hold KeepAwake"
    );

    app.world_mut()
        .get_mut::<ArrangementTimelineState>(tl)
        .expect("tl")
        .is_master_recording = true;
    app.update();
    assert!(
        app.world().get::<KeepAwake>(tl).is_some(),
        "recording ArrangementTimeline must hold KeepAwake"
    );

    app.world_mut()
        .get_mut::<ArrangementTimelineState>(tl)
        .expect("tl")
        .is_master_recording = false;
    app.update();
    assert!(
        app.world().get::<KeepAwake>(tl).is_none(),
        "KeepAwake must be removed once recording stops so app sleeps at 0 Hz"
    );
}
