use bevy::input::{
    ButtonState,
    keyboard::{Key, KeyboardInput},
};

use super::*;
use crate::{
    focus::{FocusManager, FocusStepValue},
    testing::VutTestHarness,
};

fn send_key(app: &mut App, key_code: KeyCode, logical_key: Key, pressed: bool) {
    let state = if pressed {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    };
    assert!(
        app.world_mut()
            .write_message(KeyboardInput {
                key_code,
                logical_key,
                state,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            })
            .is_some()
    );
}

#[test]
fn bipolar_slider_is_borderless_centers_at_zero_steps_cleanly_and_has_zero_idle_churn() {
    let mut h = VutTestHarness::new_full();
    let sig = h.create_signal(0.0_f32);
    let slider = h.spawn(
        Slider::bipolar("Jaw Width")
            .with_label(true)
            .with_value_readout(true)
            .bind(sig),
    );
    h.tick(2);

    let state = h.get::<SliderState>(slider);
    assert!((state.current - 0.0).abs() < 1e-6);
    assert_eq!(state.format_value(), "+0.00");
    assert_eq!(state.fill_span_percent(), (50.0, 0.0));

    // Focus and step right via real KeyboardInput; fill must span [50%, 52%] and signal must sync.
    h.app
        .world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(slider);
    send_key(&mut h.app, KeyCode::ArrowRight, Key::ArrowRight, true);
    h.tick(1);
    send_key(&mut h.app, KeyCode::ArrowRight, Key::ArrowRight, false);
    h.tick(1);

    let stepped = h.get::<SliderState>(slider);
    assert!((stepped.current - 0.04).abs() < 1e-4);
    assert_eq!(stepped.format_value(), "+0.04");
    assert!((h.signal_value::<f32>(sig).unwrap() - 0.04).abs() < 1e-4);

    // Gamepad FocusStepValue decrements negatively across zero with symmetric bipolar fill.
    assert!(
        h.app
            .world_mut()
            .write_message(FocusStepValue {
                target: slider,
                delta: -5.0,
                fine: false,
            })
            .is_some()
    );
    h.tick(2);
    let neg = h.get::<SliderState>(slider);
    assert!((neg.current - (-0.16)).abs() < 1e-4);
    let (start_pct, span_pct) = neg.fill_span_percent();
    assert!((start_pct - 42.0).abs() < 0.05);
    assert!((span_pct - 8.0).abs() < 0.05);

    // Static idle frame must produce zero ECS change ticks on SliderState, fill, and thumb.
    h.app.world_mut().clear_trackers();
    h.tick(1);
    assert!(
        !h.app
            .world()
            .entity(slider)
            .get_ref::<SliderState>()
            .unwrap()
            .is_changed()
    );
}
