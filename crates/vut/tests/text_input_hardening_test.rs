//! Hardening regression tests for `vut::widgets::text_input`:
//! - Single `PointerPress` observer registration + focus/blur/disabled/a11y handling
//! - `ime_preedit` preservation in `sync_text_input_children`, clearing on committed key input,
//!   and caret advancement in `update_text_input_cursor` (both unmasked and password-masked)
//! - `InputValidation::Numeric` and `InputValidation::Integer` leading-only `'-'` and single `'.'`
//! - Password visibility toggle button text (`"Show"` <-> `"Hide"`).

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
    window::Ime,
};
use bevy_picking::{
    backend::HitData,
    pointer::{self, PointerId},
    prelude::{Pointer, PointerButton, PointerPress},
};
use vut::{
    A11yNode, A11yRole, A11yToggled, FocusManager, HasModifier, OnBlur, OnFocus, UiDisabled,
    testing::VutTestHarness,
    widgets::text_input::{
        InputValidation, TextInput, TextInputCursorMarker, TextInputPasswordToggle, TextInputState,
        TextInputTextMarker,
    },
};

const EXPECTED_OBSERVERS_PER_PLAIN_INPUT: usize = 2;
const SINGLE_TRANSITION_COUNT: usize = 1;
const ZERO_TRANSITIONS: usize = 0;
const SETTLE_TICKS: usize = 2;
const CURSOR_ADVANCE_TOLERANCE_PX: f32 = 1.0;
const DUMMY_TARGET_DIMENSION: u32 = 1;
const PRIMARY_PRESS_COUNT: u8 = 1;
const EXPECTED_SHOW_TEXT: &str = "Show";
const EXPECTED_HIDE_TEXT: &str = "Hide";

fn simulate_press(harness: &mut VutTestHarness, entity: Entity) {
    let target = match bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
        .normalize(Some(Entity::PLACEHOLDER))
    {
        Some(normalized) => normalized,
        None => bevy_camera::NormalizedRenderTarget::None {
            width: DUMMY_TARGET_DIMENSION,
            height: DUMMY_TARGET_DIMENSION,
        },
    };
    let location = pointer::Location {
        target,
        position: Vec2::ZERO,
    };
    harness
        .app
        .world_mut()
        .entity_mut(entity)
        .trigger(|e| PointerPress {
            entity: e,
            pointer: Pointer::new(PointerId::Mouse, location),
            button: PointerButton::Primary,
            count: PRIMARY_PRESS_COUNT,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
    harness.app.world_mut().flush();
}

#[test]
fn pointer_press_registers_single_press_observer_and_respects_disabled_state() {
    let mut harness = VutTestHarness::new_full();

    let observers_before = harness.count::<Observer>();
    let input_a = harness.spawn(TextInput::new().initial_value("first"));
    let observers_after_one = harness.count::<Observer>();
    assert_eq!(
        observers_after_one - observers_before,
        EXPECTED_OBSERVERS_PER_PLAIN_INPUT,
        "TextInput without bind/state_key should attach exactly 2 observers (press + drag), without duplicate PointerPress observer"
    );

    let input_b = harness.spawn(TextInput::new().initial_value("second"));
    let disabled_ui_input = harness.spawn(TextInput::new().initial_value("disabled_ui"));
    harness
        .app
        .world_mut()
        .entity_mut(disabled_ui_input)
        .insert(UiDisabled(true));

    let disabled_a11y_input = harness.spawn(TextInput::new().initial_value("disabled_a11y"));
    harness
        .app
        .world_mut()
        .entity_mut(disabled_a11y_input)
        .insert(A11yNode::new(A11yRole::TextField).disabled(true));

    let blur_a_count = Arc::new(AtomicUsize::new(ZERO_TRANSITIONS));
    let focus_b_count = Arc::new(AtomicUsize::new(ZERO_TRANSITIONS));
    let focus_disabled_count = Arc::new(AtomicUsize::new(ZERO_TRANSITIONS));

    {
        let blur_counter = Arc::clone(&blur_a_count);
        harness
            .app
            .world_mut()
            .entity_mut(input_a)
            .observe(move |_: On<'_, '_, OnBlur>| {
                blur_counter.fetch_add(SINGLE_TRANSITION_COUNT, Ordering::SeqCst);
            });
    }
    {
        let focus_counter = Arc::clone(&focus_b_count);
        harness
            .app
            .world_mut()
            .entity_mut(input_b)
            .observe(move |_: On<'_, '_, OnFocus>| {
                focus_counter.fetch_add(SINGLE_TRANSITION_COUNT, Ordering::SeqCst);
            });
    }
    for disabled_ent in [disabled_ui_input, disabled_a11y_input] {
        let disabled_counter = Arc::clone(&focus_disabled_count);
        harness
            .app
            .world_mut()
            .entity_mut(disabled_ent)
            .observe(move |_: On<'_, '_, OnFocus>| {
                disabled_counter.fetch_add(SINGLE_TRANSITION_COUNT, Ordering::SeqCst);
            });
    }
    harness.app.world_mut().flush();

    simulate_press(&mut harness, input_a);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<FocusManager>()
            .focused_entity,
        Some(input_a)
    );

    simulate_press(&mut harness, input_b);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<FocusManager>()
            .focused_entity,
        Some(input_b)
    );
    assert_eq!(
        blur_a_count.load(Ordering::SeqCst),
        SINGLE_TRANSITION_COUNT,
        "OnBlur on previous input must fire exactly once"
    );
    assert_eq!(
        focus_b_count.load(Ordering::SeqCst),
        SINGLE_TRANSITION_COUNT,
        "OnFocus on newly pressed input must fire exactly once"
    );

    // Pressing disabled inputs (via UiDisabled or A11yNode::disabled) must not steal focus.
    simulate_press(&mut harness, disabled_ui_input);
    simulate_press(&mut harness, disabled_a11y_input);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<FocusManager>()
            .focused_entity,
        Some(input_b),
        "Disabled TextInput must not capture focus on PointerPress"
    );
    assert_eq!(
        focus_disabled_count.load(Ordering::SeqCst),
        ZERO_TRANSITIONS,
        "Disabled TextInput must not emit OnFocus"
    );
}

fn read_input_text_and_cursor_left(
    harness: &VutTestHarness,
    input_entity: Entity,
) -> (String, f32) {
    let children = harness
        .app
        .world()
        .get::<Children>(input_entity)
        .expect("TextInput children");
    let mut rendered_text = None;
    let mut cursor_left_px = None;
    for child in children.iter() {
        if harness
            .app
            .world()
            .get::<TextInputTextMarker>(child)
            .is_some()
        {
            let text = harness
                .app
                .world()
                .get::<Text>(child)
                .expect("Text child component");
            rendered_text = Some(text.0.clone());
        }
        if harness
            .app
            .world()
            .get::<TextInputCursorMarker>(child)
            .is_some()
        {
            let node = harness
                .app
                .world()
                .get::<Node>(child)
                .expect("Cursor Node component");
            if let Val::Px(px_val) = node.left {
                cursor_left_px = Some(px_val);
            }
        }
    }
    (
        rendered_text.expect("TextInputTextMarker child exists"),
        cursor_left_px.expect("TextInputCursorMarker Val::Px left exists"),
    )
}

#[test]
fn ime_preedit_advances_cursor_survives_child_sync_and_clears_on_committed_key() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    harness.app.add_message::<KeyboardInput>();
    harness.app.add_message::<Ime>();

    let input_entity = harness.spawn(
        TextInput::new()
            .initial_value("ab")
            .password_mask('•')
            .password_toggle(true),
    );
    harness.tick(SETTLE_TICKS);
    harness
        .app
        .world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(input_entity);
    harness.tick(SETTLE_TICKS);

    let (initial_text, cursor_before_preedit) =
        read_input_text_and_cursor_left(&harness, input_entity);
    assert_eq!(initial_text, "••");

    // 1. Active IME preedit splices after masked value AND advances visual caret past preedit.
    harness.app.world_mut().write_message(Ime::Preedit {
        window: Entity::PLACEHOLDER,
        value: String::from("か"),
        cursor: Some((0, "か".len())),
    });
    harness.tick(SETTLE_TICKS);

    let (preedit_masked_text, cursor_during_preedit) =
        read_input_text_and_cursor_left(&harness, input_entity);
    assert_eq!(preedit_masked_text, "••か");
    assert!(
        cursor_during_preedit > cursor_before_preedit + CURSOR_ADVANCE_TOLERANCE_PX,
        "Caret left ({cursor_during_preedit}) must advance past active IME preedit relative to base ({cursor_before_preedit})"
    );

    // 2. Toggling password visibility invokes `sync_text_input_children` and must preserve `ime_preedit`.
    let toggle_entities = harness.query_entities::<TextInputPasswordToggle>();
    assert_eq!(toggle_entities.len(), SINGLE_TRANSITION_COUNT);
    let toggle_btn = toggle_entities[0];
    harness.simulate_click(toggle_btn);
    harness.tick(SETTLE_TICKS);

    let (preedit_unmasked_text, cursor_unmasked_preedit) =
        read_input_text_and_cursor_left(&harness, input_entity);
    assert_eq!(
        preedit_unmasked_text, "abか",
        "sync_text_input_children must preserve active ime_preedit when re-rendering"
    );
    assert!(
        cursor_unmasked_preedit > cursor_before_preedit + CURSOR_ADVANCE_TOLERANCE_PX,
        "Unmasked caret ({cursor_unmasked_preedit}) must still include active IME preedit advance"
    );

    // 3. Typing a committed key clears stale `ime_preedit` and keeps `Text` + `state` consistent.
    harness.app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Digit1,
        logical_key: Key::Character("!".into()),
        text: Some("!".into()),
        state: ButtonState::Pressed,
        window: Entity::PLACEHOLDER,
        repeat: false,
    });
    harness.tick(SETTLE_TICKS);

    let state = harness.get::<TextInputState>(input_entity);
    assert_eq!(state.value, "ab!");
    assert_eq!(
        state.ime_preedit, "",
        "Committed key insertion must clear stale ime_preedit"
    );
    let (after_key_text, _) = read_input_text_and_cursor_left(&harness, input_entity);
    assert_eq!(after_key_text, "ab!");
}

#[test]
fn numeric_and_integer_validation_restrict_minus_to_leading_index_and_single_dot() {
    for valid_int in ["", "-", "0", "-42", "98765"] {
        assert!(
            InputValidation::Integer.accepts(valid_int),
            "Integer should accept `{valid_int}`"
        );
    }
    for invalid_int in ["--", "---", "12-34", "-12-34", "42-", "3.14", "-3.14"] {
        assert!(
            !InputValidation::Integer.accepts(invalid_int),
            "Integer must reject `{invalid_int}`"
        );
    }

    for valid_num in ["", "-", ".", "-.", ".5", "-.5", "42", "-3.14", "3.", "-3."] {
        assert!(
            InputValidation::Numeric.accepts(valid_num),
            "Numeric should accept `{valid_num}`"
        );
    }
    for invalid_num in [
        "--", "---", "12-34", "-1.2-3", "1.2.3", "..", "-..", "1.-2", "42-",
    ] {
        assert!(
            !InputValidation::Numeric.accepts(invalid_num),
            "Numeric must reject `{invalid_num}`"
        );
    }
}

#[test]
fn password_toggle_updates_button_text_between_show_and_hide() {
    let mut harness = VutTestHarness::new_full();
    let input_entity = harness.spawn(
        TextInput::new()
            .initial_value("s3cr3t")
            .password_mask('*')
            .password_toggle(true)
            .width(Val::Px(220.0)),
    );

    let toggle_entities = harness.query_entities::<TextInputPasswordToggle>();
    assert_eq!(toggle_entities.len(), SINGLE_TRANSITION_COUNT);
    let toggle_btn = toggle_entities[0];

    let read_toggle_label = |h: &VutTestHarness| -> String {
        let btn_children = h
            .app
            .world()
            .get::<Children>(toggle_btn)
            .expect("toggle button children");
        let label_child = btn_children
            .iter()
            .next()
            .expect("toggle button Text child");
        h.app
            .world()
            .get::<Text>(label_child)
            .expect("toggle button Text")
            .0
            .clone()
    };

    assert_eq!(read_toggle_label(&harness), EXPECTED_SHOW_TEXT);
    assert_eq!(
        harness
            .app
            .world()
            .get::<A11yNode>(toggle_btn)
            .expect("toggle A11yNode")
            .toggled,
        Some(A11yToggled::False)
    );

    // First click reveals password and updates toggle button label to "Hide".
    harness.simulate_click(toggle_btn);
    assert_eq!(
        harness.get::<TextInputState>(input_entity).password_mask,
        None
    );
    assert_eq!(read_toggle_label(&harness), EXPECTED_HIDE_TEXT);
    assert_eq!(
        harness
            .app
            .world()
            .get::<A11yNode>(toggle_btn)
            .expect("toggle A11yNode")
            .toggled,
        Some(A11yToggled::True)
    );

    // Second click re-masks password and restores toggle button label to "Show".
    harness.simulate_click(toggle_btn);
    assert_eq!(
        harness.get::<TextInputState>(input_entity).password_mask,
        Some('*')
    );
    assert_eq!(read_toggle_label(&harness), EXPECTED_SHOW_TEXT);
    assert_eq!(
        harness
            .app
            .world()
            .get::<A11yNode>(toggle_btn)
            .expect("toggle A11yNode")
            .toggled,
        Some(A11yToggled::False)
    );
}
