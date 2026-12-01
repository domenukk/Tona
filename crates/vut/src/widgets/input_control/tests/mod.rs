use bevy::input::touch::{TouchInput, TouchPhase, Touches, touch_screen_input_system};

use super::*;
use crate::{
    builder::Label,
    persistence::{SerializedValue, VutState},
    signals::Signal,
    testing::VutTestHarness,
    widgets::{
        encoder::Encoder,
        fader::Fader,
        machined_button::{MachinedButton, MachinedButtonState},
        radio_group::{RadioGroup, RadioGroupState},
        scroll_view::{ScrollState, ScrollView},
        tabs::{Tabs, TabsState},
        toggle_switch::{ToggleSwitch, ToggleSwitchState},
        xy_pad::{XyPad, XyPadBindSignals, XyPadState},
        zoomable_view::{ZoomContentFrame, ZoomState, ZoomableView, update_zoomable_physics},
    },
};

fn focus_on(app: &mut App, entity: Entity) {
    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(entity);
}

fn press_only(app: &mut App, key: KeyCode) {
    let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    kb.clear();
    kb.press(key);
}

fn key_ev(app: &mut App, key_code: KeyCode, logical_key: Key, text: Option<&str>, down: bool) {
    let state = if down {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    };
    let text = text.map(Into::into);
    let msg = KeyboardInput {
        key_code,
        logical_key,
        state,
        text,
        repeat: false,
        window: Entity::PLACEHOLDER,
    };
    assert!(app.world_mut().write_message(msg).is_some());
}

fn tap_key(app: &mut App, code: KeyCode, logical: Key, text: Option<&str>) {
    key_ev(app, code, logical.clone(), text, true);
    app.update();
    key_ev(app, code, logical, None, false);
    app.update();
}

fn tap_code(app: &mut App, code: KeyCode) {
    let (logical, text) = match code {
        KeyCode::Enter => (Key::Enter, None),
        KeyCode::Escape => (Key::Escape, None),
        KeyCode::Backspace => (Key::Backspace, None),
        KeyCode::Space => (Key::Space, Some(" ")),
        KeyCode::ArrowUp => (Key::ArrowUp, None),
        KeyCode::ArrowLeft => (Key::ArrowLeft, None),
        KeyCode::ArrowRight => (Key::ArrowRight, None),
        KeyCode::PageUp => (Key::PageUp, None),
        KeyCode::Home => (Key::Home, None),
        KeyCode::End => (Key::End, None),
        _ => (Key::Character(String::new().into()), None),
    };
    tap_key(app, code, logical, text);
}

fn type_chars(app: &mut App, chars: &str) {
    for ch in chars.chars() {
        let s = ch.to_string();
        tap_key(
            app,
            KeyCode::Digit0,
            Key::Character(s.clone().into()),
            Some(&s),
        );
    }
}

fn hover_wheel(h: &mut VutTestHarness, entity: Entity, y: f32) {
    h.app
        .world_mut()
        .entity_mut(entity)
        .insert(Interaction::Hovered);
    let msg = MouseWheel {
        unit: MouseScrollUnit::Line,
        x: 0.0,
        y,
        window: Entity::PLACEHOLDER,
        phase: TouchPhase::Moved,
    };
    assert!(h.app.world_mut().write_message(msg).is_some());
    h.app.update();
}

fn send_touch_pair(app: &mut App, phase: TouchPhase, p1: (f32, f32), p2: (f32, f32)) {
    for (id, (x, y)) in [(1, p1), (2, p2)] {
        let msg = TouchInput {
            phase,
            position: Vec2::new(x, y),
            window: Entity::PLACEHOLDER,
            force: None,
            id,
        };
        assert!(app.world_mut().write_message(msg).is_some());
    }
    app.update();
}

fn touch_test_app() -> App {
    let mut app = App::new();
    app.init_resource::<FocusManager>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Touches>()
        .add_message::<TouchInput>()
        .add_message::<MouseWheel>()
        .add_systems(PreUpdate, touch_screen_input_system);
    app
}

fn unit_node(size: f32) -> ComputedNode {
    ComputedNode {
        size: Vec2::splat(size),
        inverse_scale_factor: 1.0,
        ..default()
    }
}

#[test]
fn test_parse_direct_numeric_value_units_kilo_clamping_and_invalid() {
    for (raw, min, max, expected) in [
        ("440", 20.0, 20_000.0, Some(440.0)),
        ("+440", 20.0, 20_000.0, Some(440.0)),
        ("1.5e3", 0.0, 20_000.0, Some(1500.0)),
        ("1.5e-2", 0.0, 10.0, Some(0.015)),
        ("  1.5k  ", 0.0, 20_000.0, Some(1500.0)),
        ("2.4kHz", 20.0, 20_000.0, Some(2400.0)),
        ("440 Hz", 20.0, 20_000.0, Some(440.0)),
        ("-6.5dB", -60.0, 12.0, Some(-6.5)),
        ("12.5 ms", 0.0, 100.0, Some(12.5)),
        ("75%", 0.0, 100.0, Some(75.0)),
        ("99999", 0.0, 100.0, Some(100.0)),
        ("-50", 0.0, 100.0, Some(0.0)),
        ("50", 100.0, 0.0, Some(50.0)),
    ] {
        assert_eq!(parse_direct_numeric_value(raw, min, max), expected);
    }
    for bad in ["", "abc", "NaN", "inf", "k", "Hz"] {
        assert_eq!(parse_direct_numeric_value(bad, 0.0, 1000.0), None);
    }
}

#[test]
fn test_fader_direct_entry_keyboard_steps_and_wheel() {
    #[derive(Resource, Default)]
    struct AnyActiveFlag(bool);
    fn probe(q: Query<'_, '_, &DirectNumericEntry>, mut flag: ResMut<'_, AnyActiveFlag>) {
        flag.0 = is_any_direct_numeric_entry_active(&q);
    }

    let mut h = VutTestHarness::new_full();
    h.app.init_resource::<AnyActiveFlag>().add_systems(
        Update,
        probe.after(handle_fader_and_encoder_keyboard_and_direct_entry),
    );
    let sig = h.create_signal(0.0_f32);
    let fader = h.spawn(
        Fader::new("Gain")
            .min(-100.0)
            .max(100.0)
            .initial_value(0.0)
            .state_key("gain_fader")
            .bind(sig),
    );
    h.tick(1);
    focus_on(&mut h.app, fader);

    tap_code(&mut h.app, KeyCode::ArrowUp);
    assert!((h.get::<FaderState>(fader).current - 4.0).abs() < 1e-3);
    assert!((h.signal_value::<f32>(sig).unwrap() - 4.0).abs() < 1e-3);

    key_ev(&mut h.app, KeyCode::ShiftLeft, Key::Shift, None, true);
    tap_code(&mut h.app, KeyCode::ArrowUp);
    key_ev(&mut h.app, KeyCode::ShiftLeft, Key::Shift, None, false);
    h.app.update();
    assert!((h.get::<FaderState>(fader).current - 4.5).abs() < 1e-3);

    tap_code(&mut h.app, KeyCode::PageUp);
    assert!((h.get::<FaderState>(fader).current - 24.5).abs() < 1e-3);
    tap_code(&mut h.app, KeyCode::Home);
    assert!((h.get::<FaderState>(fader).current - (-100.0)).abs() < 1e-3);
    tap_code(&mut h.app, KeyCode::End);
    assert!((h.get::<FaderState>(fader).current - 100.0).abs() < 1e-3);

    type_chars(&mut h.app, "-42");
    assert!(h.app.world().resource::<AnyActiveFlag>().0);
    tap_code(&mut h.app, KeyCode::Backspace);
    type_chars(&mut h.app, "5");
    let badge = h.query_entities::<DirectEntryBadge>()[0];
    let badge_text = h.query_entities::<DirectEntryText>()[0];
    assert_eq!(h.get::<Node>(badge).display, Display::Flex);
    assert_eq!(h.get::<Text>(badge_text).as_str(), "-45|");

    tap_code(&mut h.app, KeyCode::Enter);
    assert!(!h.app.world().resource::<AnyActiveFlag>().0);
    assert_eq!(h.get::<Node>(badge).display, Display::None);
    assert!((h.get::<FaderState>(fader).current - (-45.0)).abs() < 1e-3);
    let state = h.app.world().resource::<VutState>();
    assert_eq!(
        state.values.get("gain_fader"),
        Some(&SerializedValue::Float(-45.0))
    );

    type_chars(&mut h.app, "9");
    tap_code(&mut h.app, KeyCode::Escape);
    assert!((h.get::<FaderState>(fader).current - (-45.0)).abs() < 1e-3);

    hover_wheel(&mut h, fader, 1.0);
    assert!((h.get::<FaderState>(fader).current - (-41.0)).abs() < 1e-3);
}

#[test]
fn test_encoder_direct_entry_kilo_keyboard_and_wheel() {
    let mut h = VutTestHarness::new_full();
    let sig = h.create_signal(20.0_f32);
    let enc = h.spawn(
        Encoder::new("Cutoff")
            .min(0.0)
            .max(10_000.0)
            .initial_value(100.0)
            .bind(sig),
    );
    h.tick(1);
    focus_on(&mut h.app, enc);

    type_chars(&mut h.app, "1.5k");
    tap_code(&mut h.app, KeyCode::Enter);
    assert!((h.get::<EncoderState>(enc).current - 1500.0).abs() < 1e-2);
    assert!((h.signal_value::<f32>(sig).unwrap() - 1500.0).abs() < 1e-2);

    tap_code(&mut h.app, KeyCode::ArrowRight);
    assert!((h.get::<EncoderState>(enc).current - 1700.0).abs() < 1e-2);

    hover_wheel(&mut h, enc, -1.0);
    assert!((h.get::<EncoderState>(enc).current - 1500.0).abs() < 1e-2);

    type_chars(&mut h.app, "1.25e3");
    tap_code(&mut h.app, KeyCode::Enter);
    assert!((h.get::<EncoderState>(enc).current - 1250.0).abs() < 1e-2);

    // Pre-activated double-click edit canceled by Escape restores original_value.
    {
        let mut e = h
            .app
            .world_mut()
            .get_mut::<DirectNumericEntry>(enc)
            .unwrap();
        (e.original_value, e.buffer, e.active) = (1250.0, "9999".to_owned(), true);
    }
    tap_code(&mut h.app, KeyCode::Escape);
    assert!((h.get::<EncoderState>(enc).current - 1250.0).abs() < 1e-2);
    assert!(!h.get::<DirectNumericEntry>(enc).active);
}

#[test]
fn test_xypad_multitouch_and_keyboard_control() {
    let mut app = touch_test_app();
    app.add_systems(Update, handle_xypad_touch_and_keyboard);
    let sig_x = app.world_mut().spawn(Signal::new(0.0_f32)).id();
    let sig_y = app.world_mut().spawn(Signal::new(0.0_f32)).id();
    let mk_pad = || XyPadState {
        x: 0.5,
        y: 0.5,
        is_dragging: false,
    };
    let w = app.world_mut();
    let pad_a = w
        .spawn((
            mk_pad(),
            XyPadBindSignals {
                bind_x: Some(sig_x),
                bind_y: Some(sig_y),
                min_x: 0.0,
                max_x: 100.0,
                min_y: 0.0,
                max_y: 200.0,
            },
            UiGlobalTransform::from_xy(100.0, 100.0),
            unit_node(100.0),
        ))
        .id();
    let pad_b = w
        .spawn((
            mk_pad(),
            UiGlobalTransform::from_xy(300.0, 100.0),
            unit_node(100.0),
        ))
        .id();

    send_touch_pair(&mut app, TouchPhase::Started, (75.0, 75.0), (325.0, 125.0));
    let sa = app.world().get::<XyPadState>(pad_a).unwrap();
    let sb = app.world().get::<XyPadState>(pad_b).unwrap();
    assert!((sa.x - 0.25).abs() < 1e-4 && (sa.y - 0.75).abs() < 1e-4 && sa.is_dragging);
    assert!((sb.x - 0.75).abs() < 1e-4 && (sb.y - 0.25).abs() < 1e-4);
    assert!((app.world().get::<Signal<f32>>(sig_x).unwrap().value - 25.0).abs() < 1e-3);
    assert!((app.world().get::<Signal<f32>>(sig_y).unwrap().value - 150.0).abs() < 1e-3);

    send_touch_pair(&mut app, TouchPhase::Ended, (75.0, 75.0), (325.0, 125.0));
    assert!(!app.world().get::<XyPadState>(pad_a).unwrap().is_dragging);

    focus_on(&mut app, pad_a);
    press_only(&mut app, KeyCode::ArrowRight);
    app.update();
    assert!((app.world().get::<XyPadState>(pad_a).unwrap().x - 0.27).abs() < 1e-4);
    press_only(&mut app, KeyCode::Home);
    app.update();
    let c = app.world().get::<XyPadState>(pad_a).unwrap();
    assert!((c.x - 0.5).abs() < 1e-4 && (c.y - 0.5).abs() < 1e-4);
}

#[test]
fn test_buttons_and_selectors_keyboard_activation_and_navigation() {
    let mut h = VutTestHarness::new_full();
    let (t_sig, b_sig) = (h.create_signal(false), h.create_signal(false));
    let (r_sig, tab_sig) = (h.create_signal(0_usize), h.create_signal(0_usize));
    let toggle = h.spawn(ToggleSwitch::new("Bypass").state_key("bypass").bind(t_sig));
    let btn = h.spawn(MachinedButton::new("Solo").state_key("solo").bind(b_sig));
    let radio = h.spawn(RadioGroup::new("Mode", &["LP", "BP", "HP"]).bind(r_sig));
    let tabs = h.spawn(
        Tabs::new(&["Osc", "Env", "Mod"])
            .children((Label::new("P0"), Label::new("P1"), Label::new("P2")))
            .bind(tab_sig),
    );
    h.tick(1);

    focus_on(&mut h.app, toggle);
    tap_code(&mut h.app, KeyCode::Space);
    assert!(h.get::<ToggleSwitchState>(toggle).is_on && h.signal_value(t_sig) == Some(true));

    focus_on(&mut h.app, btn);
    tap_code(&mut h.app, KeyCode::Enter);
    assert!(h.get::<MachinedButtonState>(btn).is_on && h.signal_value(b_sig) == Some(true));

    focus_on(&mut h.app, radio);
    tap_code(&mut h.app, KeyCode::ArrowRight);
    assert_eq!(h.get::<RadioGroupState>(radio).selected_index, 1);
    assert_eq!(h.signal_value::<usize>(r_sig), Some(1));
    tap_code(&mut h.app, KeyCode::End);
    assert_eq!(h.get::<RadioGroupState>(radio).selected_index, 2);
    tap_code(&mut h.app, KeyCode::Home);
    assert_eq!(h.get::<RadioGroupState>(radio).selected_index, 0);

    focus_on(&mut h.app, tabs);
    tap_code(&mut h.app, KeyCode::ArrowRight);
    assert_eq!(h.get::<TabsState>(tabs).active, 1);
    assert_eq!(h.signal_value::<usize>(tab_sig), Some(1));
    tap_code(&mut h.app, KeyCode::End);
    assert_eq!(h.get::<TabsState>(tabs).active, 2);
    tap_code(&mut h.app, KeyCode::ArrowLeft);
    assert_eq!(h.get::<TabsState>(tabs).active, 1);
}

#[test]
fn test_zoomable_view_pinch_to_zoom_and_keyboard_shortcuts() {
    let mut app = touch_test_app();
    app.add_systems(Update, update_zoomable_physics);
    let content = app
        .world_mut()
        .spawn((
            Transform::default(),
            UiTransform::IDENTITY,
            ZoomContentFrame,
        ))
        .id();
    let zoom = app
        .world_mut()
        .spawn((
            ZoomState::default(),
            Interaction::None,
            UiGlobalTransform::from_xy(200.0, 200.0),
            unit_node(400.0),
        ))
        .add_child(content)
        .id();

    send_touch_pair(
        &mut app,
        TouchPhase::Started,
        (100.0, 100.0),
        (200.0, 100.0),
    );
    send_touch_pair(&mut app, TouchPhase::Moved, (50.0, 115.0), (250.0, 115.0));
    let z = app.world().get::<ZoomState>(zoom).unwrap();
    assert!((z.scale - 2.0).abs() < 1e-3 && (z.offset.y - 15.0).abs() < 1e-3);
    let ui_tf = app.world().get::<UiTransform>(content).unwrap();
    assert!((ui_tf.scale.x - 2.0).abs() < 1e-3 && ui_tf.translation == Val2::px(0.0, 15.0));
    send_touch_pair(&mut app, TouchPhase::Ended, (50.0, 115.0), (250.0, 115.0));
    assert!(
        app.world()
            .get::<ZoomState>(zoom)
            .unwrap()
            .last_pinch_distance
            .is_none()
    );

    focus_on(&mut app, zoom);
    for (key, lo, hi) in [
        (KeyCode::Equal, 2.2, 2.4),
        (KeyCode::Minus, 1.98, 2.02),
        (KeyCode::Digit0, 0.99, 1.01),
    ] {
        press_only(&mut app, key);
        app.update();
        let s = app.world().get::<ZoomState>(zoom).unwrap().scale;
        assert!((lo..=hi).contains(&s), "key={key:?} scale={s}");
    }
    assert_eq!(
        app.world().get::<ZoomState>(zoom).unwrap().offset,
        Vec2::ZERO
    );
}

#[test]
fn test_zero_idle_churn_across_all_input_control_systems() {
    fn assert_idle<T: Component>(world: &World, entity: Entity) {
        assert!(!world.entity(entity).get_ref::<T>().unwrap().is_changed());
    }

    let mut h = VutTestHarness::new_full();
    let fader = h.spawn(Fader::new("Vol").min(0.0).max(1.0));
    let enc = h.spawn(Encoder::new("Pan").min(-1.0).max(1.0));
    let pad = h.spawn(XyPad::new());
    let toggle = h.spawn(ToggleSwitch::new("Mute"));
    let btn = h.spawn(MachinedButton::new("Arm"));
    let radio = h.spawn(RadioGroup::new("Wave", &["Sin", "Saw"]));
    let tabs = h.spawn(Tabs::new(&["A", "B"]).children((Label::new("1"), Label::new("2"))));
    let zoom = h.spawn(ZoomableView::new().children(Label::new("Canvas")));
    let scroll = h.spawn(ScrollView::new().children(Label::new("Row")));
    assert!(h.has::<ScrollState>(scroll));

    h.tick(2);
    let badge = h.query_entities::<DirectEntryBadge>()[0];
    let zoom_frame = h.query_entities::<ZoomContentFrame>()[0];
    h.app.world_mut().clear_trackers();
    h.app.world_mut().run_schedule(Update);

    let w = h.app.world();
    assert_idle::<FaderState>(w, fader);
    assert_idle::<DirectNumericEntry>(w, fader);
    assert_idle::<EncoderState>(w, enc);
    assert_idle::<Node>(w, badge);
    assert_idle::<XyPadState>(w, pad);
    assert_idle::<ToggleSwitchState>(w, toggle);
    assert_idle::<MachinedButtonState>(w, btn);
    assert_idle::<RadioGroupState>(w, radio);
    assert_idle::<TabsState>(w, tabs);
    assert_idle::<ZoomState>(w, zoom);
    assert_idle::<UiTransform>(w, zoom_frame);
}
