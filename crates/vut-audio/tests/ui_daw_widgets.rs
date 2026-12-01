use bevy::prelude::*;
use vut::{
    accessibility::{A11yNode, A11yRole},
    signals::SignalCommandsExt,
    widgets::{encoder::EncoderState, fader::FaderState, machined_button::MachinedButtonState},
};
use vut_audio::widgets::{
    advanced_meter::{AdvancedMeter, AdvancedMeterState, MeterData},
    arrangement_timeline::{
        ArrangementTimeline, ArrangementTimelineState,
        components::{RulerContent, TimelineContainer, TimelineContent, TrackHeadersContent},
    },
    automation_curve::{AutomationCurve, AutomationCurveState, CurvePointView, TensionHandleView},
    channel_strip::{ChannelStrip, ChannelStripState},
    piano_roll::{NoteView, PianoRoll, PianoRollState},
    session_launcher::{
        ClipSlotButton, EmptyClipSlotButton, SceneLaunchButton, SessionLauncher,
        SessionLauncherState,
    },
};

#[test]
fn test_daw_widgets_spawn_successfully() {
    let mut harness = vut_audio::new_audio_test_harness();

    // Signal binding for meter testing
    let meter_sig = harness.create_signal(MeterData::default());

    // 1. Spawn each and verify distinct valid entities
    let e1 = harness.spawn(ArrangementTimeline::new());
    let e2 = harness.spawn(SessionLauncher::new());
    let e3 = harness.spawn(PianoRoll::new());
    let e4 = harness.spawn(AutomationCurve::new());
    let e5 = harness.spawn(ChannelStrip::new("Master"));
    let e6 = harness.spawn(AdvancedMeter::new().bind(meter_sig));

    let entities = [e1, e2, e3, e4, e5, e6];
    for (i, a) in entities.iter().enumerate() {
        for (j, b) in entities.iter().enumerate() {
            if i != j {
                assert_ne!(a, b, "Widget entities {i} and {j} should be distinct");
            }
        }
    }

    harness.tick(2);

    // 2. Verify ArrangementTimeline child widget hierarchy, geometry, and layout
    assert!(
        !harness
            .query_entities::<ArrangementTimelineState>()
            .is_empty(),
        "ArrangementTimelineState should be spawned on timeline container"
    );
    assert!(
        harness.is_visible(e1),
        "ArrangementTimeline should be visible"
    );
    let e1_node = harness.get::<Node>(e1);
    assert_eq!(
        e1_node.flex_direction,
        FlexDirection::Row,
        "ArrangementTimeline should use Row flex direction"
    );

    assert!(
        !harness.query_entities::<RulerContent>().is_empty(),
        "ArrangementTimeline must contain RulerContent sub-component"
    );
    assert!(
        !harness.query_entities::<TimelineContent>().is_empty(),
        "ArrangementTimeline must contain TimelineContent sub-component"
    );
    assert!(
        !harness.query_entities::<TrackHeadersContent>().is_empty(),
        "ArrangementTimeline must contain TrackHeadersContent sub-component"
    );
    assert!(
        !harness.query_entities::<TimelineContainer>().is_empty(),
        "ArrangementTimeline must contain TimelineContainer sub-component"
    );

    // 3. Verify SessionLauncher child widget hierarchy and layout
    assert!(harness.has::<SessionLauncherState>(e2));
    assert!(harness.is_visible(e2), "SessionLauncher should be visible");
    let clip_slots = harness.query_entities::<ClipSlotButton>();
    let empty_slots = harness.query_entities::<EmptyClipSlotButton>();
    let scene_buttons = harness.query_entities::<SceneLaunchButton>();
    assert!(
        !clip_slots.is_empty() || !empty_slots.is_empty(),
        "SessionLauncher should spawn grid slot buttons"
    );
    assert!(
        !scene_buttons.is_empty(),
        "SessionLauncher should spawn scene launch buttons"
    );

    // 4. Verify PianoRoll child widget hierarchy and layout
    assert!(
        !harness.query_entities::<PianoRollState>().is_empty(),
        "PianoRollState should be spawned on piano roll child container"
    );
    assert!(harness.is_visible(e3), "PianoRoll should be visible");
    let note_views = harness.query_entities::<NoteView>();
    assert_eq!(
        note_views.len(),
        3,
        "PianoRoll should spawn 3 default sample NoteView items"
    );

    // 5. Verify AutomationCurve hierarchy and structure
    assert!(harness.has::<AutomationCurveState>(e4));
    assert!(harness.is_visible(e4), "AutomationCurve should be visible");
    let curve_points = harness.query_entities::<CurvePointView>();
    let tension_handles = harness.query_entities::<TensionHandleView>();
    assert_eq!(curve_points.len(), 3);
    assert_eq!(tension_handles.len(), 2);

    // 6. Verify ChannelStrip hierarchy, sub-components, and accessibility signals
    assert!(harness.has::<ChannelStripState>(e5));
    assert!(harness.is_visible(e5), "ChannelStrip should be visible");

    let faders = harness.query_entities::<FaderState>();
    let meters = harness.query_entities::<AdvancedMeterState>();
    let encoders = harness.query_entities::<EncoderState>();
    let buttons = harness.query_entities::<MachinedButtonState>();

    assert_eq!(
        faders.len(),
        1,
        "ChannelStrip must include volume FaderState"
    );
    assert!(
        !meters.is_empty(),
        "ChannelStrip must include AdvancedMeterState"
    );
    assert!(
        !encoders.is_empty(),
        "ChannelStrip must include pan EncoderState"
    );
    assert!(
        buttons.len() >= 3,
        "ChannelStrip must include Mute/Solo/Arm MachinedButtonState items"
    );

    // Verify accessibility nodes/roles on controls
    let a11y_nodes = harness.query_entities::<A11yNode>();
    let mut found_slider_role = false;
    let mut found_button_role = false;
    for node_ent in a11y_nodes {
        let a11y = harness.get::<A11yNode>(node_ent);
        if a11y.role == A11yRole::Slider {
            found_slider_role = true;
        } else if a11y.role == A11yRole::Button {
            found_button_role = true;
        }
    }
    assert!(
        found_slider_role,
        "ChannelStrip volume fader should expose A11yRole::Slider accessibility signal"
    );
    assert!(
        found_button_role,
        "ChannelStrip buttons should expose A11yRole::Button accessibility signal"
    );

    // 7. Verify AdvancedMeter signal processing and geometry update
    assert!(harness.has::<AdvancedMeterState>(e6));
    assert!(harness.is_visible(e6), "AdvancedMeter should be visible");

    // Send new meter signal value and assert state observation
    harness.app.world_mut().commands().set_signal(
        meter_sig,
        MeterData {
            l_peak: 0.85,
            r_peak: 0.75,
            l_true_peak: 0.90,
            r_true_peak: 0.00,
            l_rms: 0.50,
            r_rms: 0.40,
            lufs_momentary: -14.0,
            lufs_short_term: -16.0,
            lufs_integrated: -18.0,
        },
    );
    harness.tick(2);

    let meter_state = harness.get::<AdvancedMeterState>(e6);
    assert_eq!(meter_state.data.l_peak, 0.85);
    assert_eq!(meter_state.data.r_peak, 0.75);
}
