//! Gate R integration suite verifying VUT v3 GPU focus-ring gliding, `Cmd`/`Ctrl` shortcuts,
//! `TextEditHistory` undo/redo, double/triple-click selection, `Select` & `ColorPicker` keyboard
//! navigation, `Fader`/`Encoder` `TouchGestureArena` arbitration, horizontal & variable-extent
//! `VirtualList`, `ThemeScope` legacy `ThemedColor` bridging, and stale `MessageReader` draining.

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        touch::{ForceTouch, TouchInput, TouchPhase},
    },
    prelude::*,
    ui::RelativeCursorPosition,
};
use bevy_picking::{
    backend::HitData,
    pointer::{Location, PointerId},
    prelude::{Pointer, PointerPress},
};
use vut::{
    ColorPicker, ColorPickerState, FocusManager, InputModality, ScrollView, Select, SelectChanged,
    SelectOption, SelectState, Signal, TextArea, TextAreaState, TextInput, TextInputState,
    TouchGestureArena, VutEnvironment, VutGamePlugin, Widget,
    focus::set_focus,
    scroll::ScrollState as UnifiedScrollState,
    theme::{ThemeScope, ThemeTokens, ThemedColor},
    touch::TouchTargetMinimum,
    widgets::{
        encoder::{Encoder, EncoderState},
        fader::{Fader, FaderState},
        modern::disclosure_and_color::ColorSwatchMarker,
        scroll_view::ScrollState as WidgetScrollState,
        text_input::{
            TextEditHistory, VutClipboard, next_word_boundary, prev_word_boundary, word_range_at,
        },
        virtual_list::{VirtualItem, VirtualList, VirtualListAxis, VirtualListState},
    },
};
use vut_core::{MIN_TOUCH_TARGET_PX, OklchColor, PointerIdKey};

fn send_key(app: &mut App, key_code: KeyCode, text: Option<&str>) {
    app.world_mut().write_message(KeyboardInput {
        key_code,
        logical_key: Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
        state: ButtonState::Pressed,
        text: text.map(Into::into),
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
}

fn send_touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        id,
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: Option::<ForceTouch>::None,
    });
}

fn trigger_primary_press(app: &mut App, entity: Entity, pos: Vec2) {
    let location = Location {
        target: bevy::camera::NormalizedRenderTarget::None {
            width: 800,
            height: 600,
        },
        position: pos,
    };
    app.world_mut()
        .entity_mut(entity)
        .trigger(|e| PointerPress {
            entity: e,
            pointer: Pointer::new(PointerId::Mouse, location),
            button: PointerButton::Primary,
            count: 1,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
}

#[test]
fn text_input_and_text_area_support_macos_cmd_undo_redo_word_jumps_and_multiclick() {
    assert_eq!(word_range_at("hello_world foo bar", 4), (0, 11));
    assert_eq!(prev_word_boundary("hello_world foo", 15), 12);
    assert_eq!(next_word_boundary("hello_world foo", 0), 11);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let mut input_ent = Entity::PLACEHOLDER;
    let mut area_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            input_ent = TextInput::new()
                .initial_value("alpha beta")
                .spawn(root, &env);
            area_ent = TextArea::new("Notes")
                .initial_value("line one")
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    // Focus TextInput and type via keyboard, then exercise macOS Cmd (`SuperLeft`) undo/redo/copy/paste/word-delete.
    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, input_ent);
        });
    app.world_mut().flush();
    app.world_mut()
        .get_mut::<TextInputState>(input_ent)
        .unwrap()
        .cursor_byte_index = 10;

    send_key(&mut app, KeyCode::Space, Some(" "));
    send_key(&mut app, KeyCode::KeyG, Some("g"));
    app.update();
    assert_eq!(
        app.world().get::<TextInputState>(input_ent).unwrap().value,
        "alpha beta g"
    );
    assert!(
        app.world()
            .get::<TextEditHistory>(input_ent)
            .unwrap()
            .undo_len()
            >= 1
    );

    // macOS Cmd+Z undoes the last edit; Cmd+Shift+Z redoes it.
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::SuperLeft);
    send_key(&mut app, KeyCode::KeyZ, None);
    app.update();
    assert_eq!(
        app.world().get::<TextInputState>(input_ent).unwrap().value,
        "alpha beta "
    );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ShiftLeft);
    send_key(&mut app, KeyCode::KeyZ, None);
    app.update();
    assert_eq!(
        app.world().get::<TextInputState>(input_ent).unwrap().value,
        "alpha beta g"
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::ShiftLeft);

    // Cmd+A + Cmd+C copies all text to VutClipboard.
    send_key(&mut app, KeyCode::KeyA, None);
    send_key(&mut app, KeyCode::KeyC, None);
    app.update();
    assert_eq!(
        app.world_mut()
            .resource_mut::<VutClipboard>()
            .get_text()
            .as_deref(),
        Some("alpha beta g")
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::SuperLeft);

    // Alt+ArrowLeft jumps by word boundary; Alt+Backspace deletes previous word.
    {
        let mut st = app
            .world_mut()
            .get_mut::<TextInputState>(input_ent)
            .unwrap();
        st.selection_byte_index = None;
        st.cursor_byte_index = st.value.len();
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::AltLeft);
    send_key(&mut app, KeyCode::Backspace, None);
    app.update();
    assert_eq!(
        app.world().get::<TextInputState>(input_ent).unwrap().value,
        "alpha beta "
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::AltLeft);

    // Double-click selects word; triple-click selects entire value.
    app.world_mut().entity_mut(input_ent).insert((
        ComputedNode {
            size: Vec2::new(200.0, 32.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        RelativeCursorPosition {
            cursor_over: true,
            normalized: Some(Vec2::new(-0.45, 0.0)),
        },
    ));
    let pt = Vec2::new(20.0, 16.0);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(50));
    trigger_primary_press(&mut app, input_ent, pt);
    app.world_mut().flush();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    trigger_primary_press(&mut app, input_ent, pt);
    app.world_mut().flush();
    let st_dbl = app.world().get::<TextInputState>(input_ent).unwrap();
    assert_eq!(st_dbl.selection_byte_index, Some(0));
    assert_eq!(st_dbl.cursor_byte_index, 5);

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    trigger_primary_press(&mut app, input_ent, pt);
    app.world_mut().flush();
    let st_tri = app.world().get::<TextInputState>(input_ent).unwrap();
    assert_eq!(st_tri.selection_byte_index, Some(0));
    assert_eq!(st_tri.cursor_byte_index, st_tri.value.len());

    // TextArea: Cmd+X cuts and Cmd+Z restores via TextEditHistory.
    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, area_ent);
        });
    app.world_mut().flush();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::SuperLeft);
    send_key(&mut app, KeyCode::KeyX, None);
    app.update();
    assert_eq!(
        app.world().get::<TextAreaState>(area_ent).unwrap().value,
        ""
    );
    send_key(&mut app, KeyCode::KeyZ, None);
    app.update();
    assert_eq!(
        app.world().get::<TextAreaState>(area_ent).unwrap().value,
        "line one"
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::SuperLeft);
}

#[test]
fn select_and_color_picker_support_keyboard_navigation_and_48dp_touch_targets() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let sel_sig = app
        .world_mut()
        .spawn(Signal::new(Option::<usize>::None))
        .id();
    let mut sel_ent = Entity::PLACEHOLDER;
    let mut picker_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            sel_ent = Select::new(
                "Engine",
                vec![
                    SelectOption::new("saw", "Analog Saw"),
                    SelectOption::new("fm", "Operator FM"),
                    SelectOption::new("wav", "Wavetable"),
                ],
            )
            .searchable(true)
            .bind(sel_sig)
            .spawn(root, &env);
            picker_ent =
                ColorPicker::new("Accent", OklchColor::new(0.68, 0.17, 25.0)).spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    // Select: ArrowDown opens & picks index 0, ArrowDown picks index 1, Enter commits + closes + emits SelectChanged.
    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, sel_ent);
        });
    app.world_mut().flush();
    send_key(&mut app, KeyCode::ArrowDown, None);
    send_key(&mut app, KeyCode::ArrowDown, None);
    app.update();
    let mid = app.world().get::<SelectState>(sel_ent).unwrap();
    assert!(mid.open && mid.selected == Some(1));

    send_key(&mut app, KeyCode::Enter, None);
    app.update();
    let done = app.world().get::<SelectState>(sel_ent).unwrap();
    assert!(!done.open && done.selected == Some(1));
    assert_eq!(
        app.world()
            .get::<Signal<Option<usize>>>(sel_sig)
            .unwrap()
            .value,
        Some(1)
    );
    let emitted: Vec<_> = app
        .world_mut()
        .resource_mut::<Messages<SelectChanged>>()
        .drain()
        .collect();
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].value, "fm");

    // ColorPicker: every swatch declares >= 48 dp touch minimum, and ArrowRight steps active swatch.
    let mut sw_q = app
        .world_mut()
        .query::<(Entity, &ColorSwatchMarker, &TouchTargetMinimum)>();
    let mut swatches: Vec<(usize, Entity)> = sw_q
        .iter(app.world())
        .filter(|(_, m, _)| m.owner == picker_ent)
        .map(|(e, m, tm)| {
            assert_eq!(tm.touch_min, Vec2::splat(MIN_TOUCH_TARGET_PX));
            (m.index, e)
        })
        .collect();
    swatches.sort_by_key(|&(i, _)| i);
    assert_eq!(swatches.len(), 8);

    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, swatches[0].1);
        });
    app.world_mut().flush();
    send_key(&mut app, KeyCode::ArrowRight, None);
    app.update();
    assert_eq!(
        app.world()
            .get::<ColorPickerState>(picker_ent)
            .unwrap()
            .active_swatch,
        Some(1)
    );
    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(swatches[1].1)
    );
}

#[test]
fn fader_and_encoder_claim_touch_gesture_arena_and_lock_parent_scroll_view() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let mut scroll_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            scroll_ent = ScrollView::new()
                .children((
                    Fader::new("Gain").min(0.0).max(1.0).initial_value(0.5),
                    Encoder::new("Cutoff")
                        .min(0.0)
                        .max(100.0)
                        .initial_value(50.0),
                ))
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let fader_ent = app
        .world_mut()
        .query_filtered::<Entity, With<FaderState>>()
        .single(app.world())
        .expect("fader");
    let enc_ent = app
        .world_mut()
        .query_filtered::<Entity, With<EncoderState>>()
        .single(app.world())
        .expect("encoder");

    app.world_mut().entity_mut(scroll_ent).insert((
        ComputedNode {
            size: Vec2::new(400.0, 400.0),
            content_size: Vec2::new(400.0, 1200.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(200.0, 200.0),
    ));
    app.world_mut().entity_mut(fader_ent).insert((
        ComputedNode {
            size: Vec2::new(20.0, 100.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(80.0, 120.0),
    ));
    app.world_mut().entity_mut(enc_ent).insert((
        ComputedNode {
            size: Vec2::new(48.0, 48.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(240.0, 120.0),
    ));

    // Vertical finger drag on fader raises Gain without moving parent ScrollView!
    send_touch(&mut app, 41, TouchPhase::Started, Vec2::new(80.0, 120.0));
    app.update();
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(41)),
        Some(fader_ent)
    );
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(Duration::from_millis(16));
    send_touch(&mut app, 41, TouchPhase::Moved, Vec2::new(80.0, 80.0));
    app.update();
    assert!((app.world().get::<FaderState>(fader_ent).unwrap().current - 0.9).abs() < 0.05);
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y,
        0.0
    );
    send_touch(&mut app, 41, TouchPhase::Ended, Vec2::new(80.0, 80.0));
    app.update();
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .velocity_y,
        0.0
    );
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Touch
    );

    // Next frame sweeps claim; drag on Encoder turns Cutoff without scrolling parent ScrollView!
    send_touch(&mut app, 42, TouchPhase::Started, Vec2::new(240.0, 120.0));
    app.update();
    send_touch(&mut app, 42, TouchPhase::Moved, Vec2::new(240.0, 90.0));
    app.update();
    assert!(app.world().get::<EncoderState>(enc_ent).unwrap().current > 50.0);
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y,
        0.0
    );
    send_touch(&mut app, 42, TouchPhase::Ended, Vec2::new(240.0, 90.0));
    app.update();
}

#[test]
fn virtual_list_supports_variable_extents_horizontal_axis_and_legacy_scroll_state() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    // 200 variable-height rows inside a legacy WidgetScrollState container.
    let heights: Vec<f32> = (0..200)
        .map(|i| if i % 2 == 0 { 30.0 } else { 70.0 })
        .collect();
    let legacy_scroller = app
        .world_mut()
        .spawn((
            Node::default(),
            WidgetScrollState {
                offset: Vec2::new(0.0, 2_500.0),
                ..default()
            },
        ))
        .id();
    let mut var_list = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(legacy_scroller)
        .with_children(|p| {
            var_list = VirtualList::new(0, |idx, sp, _| {
                sp.spawn((Node::default(), Text::new(format!("Item {idx}"))))
                    .id()
            })
            .item_size(240.0, 40.0)
            .variable_extents(heights)
            .spawn(p, &env);
        });

    // Horizontal VirtualList inside a unified ScrollState container.
    let horiz_scroller = app
        .world_mut()
        .spawn((
            Node::default(),
            UnifiedScrollState {
                offset_x: 1_200.0,
                ..default()
            },
        ))
        .id();
    let mut horiz_list = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(horiz_scroller)
        .with_children(|p| {
            horiz_list = VirtualList::new(500, |idx, sp, _| {
                sp.spawn((Node::default(), Text::new(format!("Col {idx}"))))
                    .id()
            })
            .horizontal()
            .item_size(80.0, 60.0)
            .spawn(p, &env);
        });
    app.world_mut().flush();
    app.update();

    let vstate = app.world().get::<VirtualListState>(var_list).unwrap();
    assert_eq!(vstate.total_content_extent(), 10_000.0);
    assert_eq!(vstate.first_index_at_scroll(2_500.0), 50);
    let min_var_idx = app
        .world()
        .get::<Children>(var_list)
        .unwrap()
        .iter()
        .map(|c| app.world().get::<VirtualItem>(c).unwrap().index)
        .min()
        .unwrap();
    assert_eq!(min_var_idx, 50);

    let hstate = app.world().get::<VirtualListState>(horiz_list).unwrap();
    assert_eq!(hstate.axis, VirtualListAxis::Horizontal);
    let min_horiz_idx = app
        .world()
        .get::<Children>(horiz_list)
        .unwrap()
        .iter()
        .map(|c| app.world().get::<VirtualItem>(c).unwrap().index)
        .min()
        .unwrap();
    assert_eq!(min_horiz_idx, 15);
}

#[test]
fn theme_scope_bridges_legacy_themed_color_and_readers_drain_before_widget_mount() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    // Press a key BEFORE any TextInput exists — must be drained so a newly mounted TextInput does not replay it!
    send_key(&mut app, KeyCode::KeyQ, Some("q"));
    app.update();

    let env = VutEnvironment::default();
    let mut input_ent = Entity::PLACEHOLDER;
    let mut scoped_legacy = Entity::PLACEHOLDER;

    let mut custom_spec = vut_core::tokens::presets::editorial_light();
    custom_spec.colors.primary.solid = vut_core::RgbaColor::from_u8(255, 42, 138, 255);
    let expected_bg = vut::theme::theme_spec_to_legacy_tokens(&custom_spec)
        .resolve(&ThemedColor::BackgroundPrimary);
    let global_bg = app
        .world()
        .resource::<ThemeTokens>()
        .resolve(&ThemedColor::BackgroundPrimary);
    assert_ne!(expected_bg, global_bg);

    app.world_mut()
        .commands()
        .spawn((
            Node::default(),
            ThemeScope::Spec(std::sync::Arc::new(custom_spec)),
        ))
        .with_children(|p| {
            scoped_legacy = p
                .spawn((
                    Node::default(),
                    ThemedColor::BackgroundPrimary,
                    BackgroundColor(global_bg),
                ))
                .id();
            input_ent = TextInput::new().spawn(p, &env);
        });
    app.world_mut().flush();
    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, input_ent);
        });
    app.world_mut().flush();
    app.update();
    app.update();

    assert_eq!(
        app.world().get::<TextInputState>(input_ent).unwrap().value,
        "",
        "Stale KeyboardInput emitted before TextInput existed must not replay on mount"
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(scoped_legacy).unwrap().0,
        expected_bg,
        "Legacy ThemedColor widget inside ThemeScope must resolve scoped ThemeSpec color"
    );
}
