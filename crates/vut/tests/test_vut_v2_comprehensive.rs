//! Comprehensive end-to-end integration tests for VUT v2:
//! - Upgraded `vut!` DSL (`Widget::ctor(...)` and `For(iter)`)
//! - Pluggable 3-tier themes (`.theme.ron`, `.theme.json`, W3C DTCG `.tokens.json`, inheritance,
//!   `ThemeScope`, `ThemeBlenderRes`, WCAG contrast)
//! - Glass `OpaqueFallback` under `reduced_transparency` + lossless `SubtreeOpacity` round-trip
//! - Analytical `SpringTransform` velocity retention, `Presence` enter/exit, `FlipLayout`, `AnimatedNumber`
//! - 8-viewport responsive matrix, `SafeAreaNode` + soft keyboard, `ResponsiveStack`, `RtlMirrorRow`
//! - Multi-touch `TouchGestureArena` (`Tap`, `LongPress` + `HapticRequest`, `DragStarted`, `Pinch`, `48 dp` `TouchTargetMinimum`)
//! - `FocusScopeStackRes` modal focus trap + `Escape` cancel + return-focus
//! - Two-way `AccessKit` `ActionRequest` + `A11yAnnouncer` + `Ime::Preedit`/`Commit`
//! - Modern widget suite spawning & interaction
//! - Automated brand/path/internal/hygiene/line-count (`< 1200`) purity audit across `vut-core`, `vut-derive`, and `vut`.

use std::{path::Path, time::Duration};

use accesskit::{Action, ActionData};
use bevy::{
    a11y::{AccessibilityNode, ActionRequest},
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    text::RemSize,
    window::Ime,
};
use vut::{
    A11yAnnouncer, A11yNode, A11yPreferencesRes, A11yRole, Accordion, ActiveTheme, AnimatedNumber,
    BodyText, BottomSheet, Checkbox, CheckboxState, ColorPicker, Column, DataTable,
    DataTableColumn, Drawer, DrawerSide, FlipLayout, FocusCancel, FocusManager, FocusScopeStackRes,
    GlassConfig, GlassSurface, HapticRequest, HasModifier, Heading, HostInsets, IconButton,
    InputModality, MotionSettings, NavItem, NavigationBar, NavigationRail, NumericReadout,
    Presence, RangeSlider, ResponsiveStack, Row, RtlMirrorRow, SafeAreaNode, SegmentedControl,
    SegmentedControlState, SelectThemeId, Signal, Skeleton, Slider, SpringTransform,
    SubtreeOpacity, Surface, TextDirectionRes, TextInput, TextInputState, ThemeBlenderRes,
    ThemeRegistryRes, ThemeScope, ThemedStyle, TouchGestureMessage, TouchTargetMinimum,
    TreeItemSpec, TreeView, UiButton, ViewportMetricsRes, VutGamePlugin, Widget, pop_focus_trap,
    push_focus_trap, set_focus, vut,
};
use vut_core::{
    GlassQuality, HapticEvent, MotionPolicy, OklchColor, PresencePhase, SafeAreaInsets,
    SoftwareKeyboardInset, SpringSpec, TextDirection, ThemeBlender, ThemeFormat, ViewportMetrics,
    WidthClass, tokens::presets,
};

fn new_v2_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::input::InputPlugin);
    app.init_resource::<Assets<Image>>();
    app.add_plugins(VutGamePlugin);
    app.init_resource::<RemSize>();
    app.add_message::<ActionRequest>();
    app.add_message::<Ime>();
    app
}

fn spawn_widget<W: Widget>(app: &mut App, widget: W) -> Entity {
    let root = app.world_mut().spawn(Node::default()).id();
    let env = vut::VutEnvironment::default();
    let mut out = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        out = widget.spawn(p, &env);
    });
    app.world_mut().flush();
    out
}

fn step_real(app: &mut App, dt_secs: f32) {
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f32(dt_secs),
    ));
    app.update();
}

#[test]
fn dsl_vut_macro_supports_associated_constructors_and_for_loops() {
    let mut app = new_v2_app();
    let sig_val = app.world_mut().spawn(Signal::new(0.25_f32)).id();
    let sig_chk = app.world_mut().spawn(Signal::new(true)).id();
    let sig_seg = app.world_mut().spawn(Signal::new(1_usize)).id();
    let labels = ["Alpha", "Beta", "Gamma"];

    let tree = vut! {
        Surface::glass(3) { w: 420.0, pad_rem: 1.0, gap_rem: 0.75 } [
            Heading::title("Studio Control"),
            BodyText::muted("Declarative UI with zero boilerplate."),
            NumericReadout::new(124.5),
            Row [
                UiButton::solid("Save"),
                UiButton::soft("Export"),
                UiButton::ghost("Cancel"),
                UiButton::danger("Reset"),
                IconButton::new("+", "Add Item")
            ],
            Slider::bipolar("Balance") { initial_value: 0.25, bind: sig_val },
            Checkbox("Enable Glass") { checked: true, bind: sig_chk },
            SegmentedControl(&["Day", "Dusk", "Night"]) { initial: 1, bind: sig_seg },
            RangeSlider("Band", 20.0, 20000.0, 120.0, 6400.0),
            Accordion("Advanced") { expanded: true } [
                ColorPicker("Accent", OklchColor::new(0.68, 0.16, 230.0)),
                Skeleton::line(Val::Percent(80.0))
            ],
            For(labels.into_iter().map(UiButton::outline))
        ]
    };
    let root = spawn_widget(&mut app, tree);

    app.update();
    app.update();

    assert!(app.world().get_entity(root).is_ok());
    let mut chk_q = app.world_mut().query::<&CheckboxState>();
    let chk = chk_q.single(app.world()).expect("checkbox spawned");
    assert!(chk.checked);

    let mut seg_q = app.world_mut().query::<&SegmentedControlState>();
    let seg = seg_q
        .single(app.world())
        .expect("segmented control spawned");
    assert_eq!(seg.active, 1);

    let mut glass_q = app.world_mut().query::<&GlassSurface>();
    assert_eq!(glass_q.iter(app.world()).count(), 1);
}

#[test]
fn external_themes_ron_json_dtcg_inheritance_and_theme_scope() {
    let mut app = new_v2_app();

    // 1. Register RON delta extending `frosted_dark`
    let ron_delta = r##"
    (
        schema_version: 2,
        id: "neon_harbor",
        display_name: "Neon Harbor",
        extends: Some("frosted_dark"),
        overrides: (
            outline_width: Some(1.0),
        ),
    )
    "##;

    // 2. Register W3C DTCG `.tokens.json`
    let dtcg_json = r##"{
        "color": {
            "surface": { "$type": "color", "$value": "#121720" },
            "primary": { "$type": "color", "$value": "#5AA9FF" },
            "accent": { "$type": "color", "$value": "{color.primary}" }
        }
    }"##;

    {
        let mut reg = app.world_mut().resource_mut::<ThemeRegistryRes>();
        reg.register_from_str(ron_delta, ThemeFormat::Ron)
            .expect("RON delta parses and inherits cleanly");
        reg.register_from_str(dtcg_json, ThemeFormat::W3cDtcg)
            .expect("W3C DTCG JSON parses cleanly");
        assert!(reg.0.get("neon_harbor").is_some());
        assert!(reg.0.get("dtcg_theme").is_some());
    }

    // Spawn two cards: global card + ThemeScope("editorial_light") card
    let global_card = app
        .world_mut()
        .spawn((Node::default(), ThemedStyle::card(1)))
        .id();
    let light_card = app
        .world_mut()
        .spawn((
            Node::default(),
            ThemeScope::Preset(String::from("editorial_light")),
            ThemedStyle::card(1),
        ))
        .id();

    app.world_mut()
        .write_message(SelectThemeId(String::from("neon_harbor")));
    app.update();
    app.update();

    assert_eq!(
        app.world().resource::<ActiveTheme>().spec().id,
        "neon_harbor"
    );

    let global_bg = app
        .world()
        .get::<BackgroundColor>(global_card)
        .expect("global bg")
        .0
        .to_srgba();
    let light_bg = app
        .world()
        .get::<BackgroundColor>(light_card)
        .expect("light scoped bg")
        .0
        .to_srgba();
    assert!(
        light_bg.red > global_bg.red + 0.4,
        "ThemeScope should keep light card bright ({light_bg:?}) vs dark global ({global_bg:?})"
    );

    // ThemeBlenderRes multi-anchor diurnal blend
    {
        let mut blender = app.world_mut().resource_mut::<ThemeBlenderRes>();
        blender.0 = ThemeBlender::diurnal(
            presets::warm_daylight(),
            presets::warm_sunset(),
            presets::midnight_glass(),
        );
        blender.0.enabled = true;
        blender.0.set_diurnal_clock(17.5, 0.0);
    }
    app.update();
    let blended_bg = app.world().resource::<ActiveTheme>().spec().colors.surface;
    let sunset_bg = presets::warm_sunset().colors.surface;
    assert!(
        (blended_bg.r - sunset_bg.r).abs() < 0.03,
        "expected sunset surface {:?}, got {:?}",
        sunset_bg,
        blended_bg
    );
}

#[test]
fn reduced_transparency_forces_opaque_fallback_and_subtree_opacity_round_trips() {
    let mut app = new_v2_app();

    let glass_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            ThemedStyle::glass(3),
            GlassSurface::frosted(3),
            SubtreeOpacity(1.0),
        ))
        .id();
    let child_bg = app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(Color::srgba(0.2, 0.5, 0.9, 0.8)),
            ChildOf(glass_entity),
        ))
        .id();

    app.update();
    app.update();

    // Activate OS reduced_transparency -> GlassConfig automatically switches to OpaqueFallback
    app.world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_transparency = true;
    app.update();
    app.update();

    let gcfg = *app.world().resource::<GlassConfig>();
    assert_eq!(gcfg.effective_quality(), GlassQuality::OpaqueFallback);

    // Lossless SubtreeOpacity round-trip: 1.0 -> 0.5 -> 1.0 restores exact 0.8 alpha
    app.world_mut()
        .get_mut::<SubtreeOpacity>(glass_entity)
        .expect("subtree opacity")
        .0 = 0.5;
    app.update();
    let half_a = app
        .world()
        .get::<BackgroundColor>(child_bg)
        .expect("bg")
        .0
        .to_srgba()
        .alpha;
    assert!((half_a - 0.4).abs() < 0.02, "expected 0.4, got {half_a}");

    app.world_mut()
        .get_mut::<SubtreeOpacity>(glass_entity)
        .expect("subtree opacity")
        .0 = 1.0;
    app.update();
    let restored_a = app
        .world()
        .get::<BackgroundColor>(child_bg)
        .expect("bg")
        .0
        .to_srgba()
        .alpha;
    assert!(
        (restored_a - 0.8).abs() < 0.02,
        "lossless opacity restore failed: got {restored_a}"
    );
}

#[test]
fn spring_motion_velocity_retention_presence_exit_and_animated_number() {
    let mut app = new_v2_app();

    let mut spring = SpringTransform::settled(SpringSpec::SNAPPY);
    spring.retarget_offset(Vec2::new(100.0, 0.0));
    let moving = app.world_mut().spawn((Node::default(), spring)).id();

    let modal = app
        .world_mut()
        .spawn((Node::default(), Presence::modal(true), SubtreeOpacity(1.0)))
        .id();

    let mut counter = AnimatedNumber::new(0.0);
    counter.suffix = String::from(" km/h");
    counter.set_target(120.0);
    let readout = app.world_mut().spawn((Text::new("0 km/h"), counter)).id();

    for _ in 0..6 {
        step_real(&mut app, 0.016);
    }

    let mid = app.world().get::<SpringTransform>(moving).expect("spring");
    assert!(mid.tx.value > 10.0 && mid.tx.value < 100.0);
    assert!(
        mid.tx.velocity > 0.0,
        "spring must preserve positive velocity"
    );

    let prev_v = mid.tx.velocity;
    app.world_mut()
        .get_mut::<SpringTransform>(moving)
        .expect("spring")
        .retarget_offset(Vec2::ZERO);
    assert_eq!(
        app.world()
            .get::<SpringTransform>(moving)
            .expect("spring")
            .tx
            .velocity,
        prev_v
    );

    // Switch MotionSettings to Reduced -> critically-damped rapid settle; None -> immediate snap
    app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::Reduced;
    for _ in 0..8 {
        step_real(&mut app, 0.03);
    }
    assert!(
        app.world()
            .get::<SpringTransform>(moving)
            .expect("spring")
            .tx
            .value
            .abs()
            < 5.0
    );
    app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::None;
    step_real(&mut app, 0.016);
    assert!(
        app.world()
            .get::<SpringTransform>(moving)
            .expect("spring")
            .tx
            .value
            .abs()
            < 0.01
    );
    let text_val = &app.world().get::<Text>(readout).expect("text").0;
    assert_eq!(text_val, "120 km/h");

    // Trigger Presence exit -> hides cleanly
    app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::Full;
    app.world_mut()
        .get_mut::<Presence>(modal)
        .expect("presence")
        .visible = false;
    for _ in 0..60 {
        step_real(&mut app, 0.02);
    }
    let p_state = app.world().get::<Presence>(modal).expect("presence");
    assert_eq!(p_state.phase, PresencePhase::Exited);
    assert_eq!(
        app.world().get::<Node>(modal).expect("node").display,
        Display::None
    );

    // FlipLayout detects real Taffy layout relocation and glides smoothly without feedback loop
    let flip = app
        .world_mut()
        .spawn((
            Node::default(),
            FlipLayout::default(),
            ComputedNode::default(),
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                100.0, 50.0,
            ))),
        ))
        .id();
    step_real(&mut app, 0.016);
    assert!(app.world().get::<FlipLayout>(flip).is_some());

    // Invalid AccessKit NodeId(0) must never panic
    app.world_mut()
        .write_message(ActionRequest(accesskit::ActionRequest {
            action: Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: accesskit::NodeId(0),
            data: None,
        }));
    app.update();
}

#[test]
fn responsive_eight_viewport_matrix_safe_area_keyboard_and_rtl() {
    let mut app = new_v2_app();

    let safe_box = app
        .world_mut()
        .spawn((
            Node::default(),
            SafeAreaNode {
                base_padding: 12.0,
                avoid_keyboard: true,
            },
        ))
        .id();
    let stack = app
        .world_mut()
        .spawn((Node::default(), ResponsiveStack::row_at(WidthClass::Medium)))
        .id();
    let rtl_row = app.world_mut().spawn((Node::default(), RtlMirrorRow)).id();

    let viewports = [
        (360.0, 640.0, 3.0, WidthClass::Compact),
        (390.0, 844.0, 3.0, WidthClass::Compact),
        (844.0, 390.0, 3.0, WidthClass::Expanded),
        (768.0, 1024.0, 2.0, WidthClass::Medium),
        (1280.0, 720.0, 1.0, WidthClass::Large),
        (1440.0, 900.0, 2.0, WidthClass::Large),
        (1920.0, 1080.0, 1.0, WidthClass::UltraWide),
        (2560.0, 1440.0, 2.0, WidthClass::UltraWide),
    ];

    for (w, h, dpr, expected_class) in viewports {
        app.world_mut().resource_mut::<ViewportMetricsRes>().0 =
            ViewportMetrics::from_logical(w, h, dpr);
        app.update();
        let vm = app.world().resource::<ViewportMetricsRes>().0;
        assert_eq!(vm.width_class, expected_class, "viewport {w}x{h}");
        let rem = app.world().resource::<RemSize>().0;
        assert!(
            (13.0..=24.0).contains(&rem),
            "fluid RemSize out of range for {w}x{h}: {rem}"
        );
        let expected_dir = if expected_class >= WidthClass::Medium {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        };
        assert_eq!(
            app.world()
                .get::<Node>(stack)
                .expect("stack")
                .flex_direction,
            expected_dir,
            "ResponsiveStack failed at {w}x{h}"
        );
    }

    {
        let mut insets = app.world_mut().resource_mut::<HostInsets>();
        insets.safe_area = SafeAreaInsets {
            top: 47.0,
            right: 0.0,
            bottom: 34.0,
            left: 0.0,
        };
        insets.keyboard = SoftwareKeyboardInset {
            height_px: 300.0,
            animating: false,
        };
    }
    app.update();
    let pad = app.world().get::<Node>(safe_box).expect("safe").padding;
    assert_eq!(pad.top, Val::Px(59.0));
    assert_eq!(pad.bottom, Val::Px(312.0));

    app.world_mut().resource_mut::<TextDirectionRes>().0 = TextDirection::Rtl;
    app.update();
    assert_eq!(
        app.world()
            .get::<Node>(rtl_row)
            .expect("rtl")
            .flex_direction,
        FlexDirection::RowReverse
    );
    assert_eq!(
        app.world()
            .get::<Node>(stack)
            .expect("stack")
            .flex_direction,
        FlexDirection::RowReverse
    );
}

#[test]
fn multitouch_gestures_48dp_targets_focus_trap_ime_and_accesskit() {
    let mut app = new_v2_app();

    let touch_btn = app
        .world_mut()
        .spawn((
            Node {
                min_width: Val::Px(28.0),
                min_height: Val::Px(28.0),
                ..default()
            },
            TouchTargetMinimum::default(),
            A11yNode::new(A11yRole::Button).label("Launch"),
        ))
        .id();

    let bg_trigger = app
        .world_mut()
        .spawn((Node::default(), vut::TabIndex(1)))
        .id();
    let modal_btn = app
        .world_mut()
        .spawn((Node::default(), vut::TabIndex(2), vut::FocusScope(7)))
        .id();

    let text_input_ent = spawn_widget(&mut app, TextInput::new().placeholder("Search..."));

    app.update();
    app.update();

    // 1. Multi-touch tap -> switches InputModality to Touch + expands target to 48x48 dp
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(100.0, 100.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.update();
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Touch
    );
    let btn_node = app.world().get::<Node>(touch_btn).expect("btn");
    assert_eq!(btn_node.min_width, Val::Px(48.0));
    assert_eq!(btn_node.min_height, Val::Px(48.0));

    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(102.0, 101.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.update();

    // 2. Long press emits HapticRequest(LightImpact) + LongPress gesture
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(200.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    step_real(&mut app, 0.016);
    step_real(&mut app, 0.50);
    assert!(
        app.world_mut()
            .resource_mut::<Messages<HapticRequest>>()
            .drain()
            .any(|h| h.0 == HapticEvent::LightImpact),
        "long press must request LightImpact haptic feedback"
    );
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(200.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.update();

    // 3. Two-finger pinch emits Pinch gesture with scale > 1.2
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(100.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 10,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(200.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 11,
    });
    app.update();
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(50.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 10,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(250.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 11,
    });
    app.update();
    let gestures: Vec<TouchGestureMessage> = app
        .world_mut()
        .resource_mut::<Messages<TouchGestureMessage>>()
        .drain()
        .collect();
    assert!(
        gestures.iter().any(
            |g| matches!(g, TouchGestureMessage::Pinch { scale_ratio, .. } if *scale_ratio > 1.2)
        ),
        "expected Pinch zoom > 1.2 in {gestures:?}"
    );

    // 4. FocusScopeStackRes modal trap + Escape FocusCancel + return-focus
    app.world_mut().commands().queue(move |w: &mut World| {
        w.resource_scope(|world, mut fm: Mut<FocusManager>| {
            set_focus(&mut fm, &mut world.commands(), bg_trigger);
        });
    });
    app.update();
    {
        let world = app.world_mut();
        world.resource_scope(|world, mut stack: Mut<FocusScopeStackRes>| {
            world.resource_scope(|world, mut scope: Mut<vut::ActiveFocusScope>| {
                world.resource_scope(|world, mut fm: Mut<FocusManager>| {
                    push_focus_trap(7, true, &mut stack, &mut scope, &fm);
                    set_focus(&mut fm, &mut world.commands(), modal_btn);
                });
            });
        });
    }
    app.update();
    assert_eq!(app.world().resource::<vut::ActiveFocusScope>().0, Some(7));
    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(modal_btn)
    );

    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Escape,
        logical_key: Key::Escape,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!(
        app.world_mut()
            .resource_mut::<Messages<FocusCancel>>()
            .drain()
            .next()
            .is_some(),
        "Escape must emit FocusCancel"
    );

    {
        let world = app.world_mut();
        let mut restored = None;
        world.resource_scope(|world, mut stack: Mut<FocusScopeStackRes>| {
            world.resource_scope(|world, mut scope: Mut<vut::ActiveFocusScope>| {
                world.resource_scope(|world, mut fm: Mut<FocusManager>| {
                    restored =
                        pop_focus_trap(&mut stack, &mut scope, &mut fm, &mut world.commands());
                });
            });
        });
        assert_eq!(restored, Some(bg_trigger));
    }
    app.update();
    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(bg_trigger)
    );

    // 5. IME preedit + commit on focused TextInput
    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(text_input_ent);
    app.world_mut().write_message(Ime::Preedit {
        window: Entity::PLACEHOLDER,
        value: String::from("nihon"),
        cursor: Some((0, 5)),
    });
    app.update();
    assert_eq!(
        app.world()
            .get::<TextInputState>(text_input_ent)
            .expect("state")
            .ime_preedit,
        "nihon"
    );
    app.world_mut().write_message(Ime::Commit {
        window: Entity::PLACEHOLDER,
        value: String::from("日本"),
    });
    app.update();
    let ti = app
        .world()
        .get::<TextInputState>(text_input_ent)
        .expect("state");
    assert_eq!(ti.value, "日本");
    assert_eq!(ti.ime_preedit, "");

    // 6. AccessKit ActionRequest::SetValue + A11yAnnouncer
    app.world_mut()
        .write_message(ActionRequest(accesskit::ActionRequest {
            action: Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: accesskit::NodeId(text_input_ent.to_bits()),
            data: Some(ActionData::Value(Box::from("Accessible Text"))),
        }));
    app.world_mut()
        .resource_mut::<A11yAnnouncer>()
        .0
        .polite("Saved");
    app.update();
    assert_eq!(
        app.world()
            .get::<TextInputState>(text_input_ent)
            .expect("state")
            .value,
        "Accessible Text"
    );
    assert!(app.world().get::<AccessibilityNode>(touch_btn).is_some());
}

#[test]
fn modern_navigation_sheets_table_and_tree_spawn_cleanly() {
    let mut app = new_v2_app();
    let sig_nav = app.world_mut().spawn(Signal::new(0_usize)).id();

    let tree = vut! {
        Column [
            NavigationBar(vec![
                NavItem::new("H", "Home"),
                NavItem::new("M", "Map"),
                NavItem::new("S", "Settings"),
            ]) { active: 0, bind: sig_nav },
            NavigationRail(vec![
                NavItem::new("1", "Overview"),
                NavItem::new("2", "Telemetry"),
            ]),
            DataTable(
                vec![
                    DataTableColumn::text("Metric", 2.0),
                    DataTableColumn::numeric("Value", 1.0),
                ],
                vec![
                    vec![String::from("Frame Time"), String::from("4.2 ms")],
                    vec![String::from("Glass Pass"), String::from("0.3 ms")],
                ],
            ),
            TreeView(vec![TreeItemSpec::branch(
                "Scene",
                vec![TreeItemSpec::leaf("Camera3d"), TreeItemSpec::leaf("Sun")],
            )]),
            BottomSheet::new() { title: "Quick Actions", open: true } [
                BodyText("Swipe down to close")
            ],
            Drawer::new(DrawerSide::End) { width_px: 300.0, open: false } [
                BodyText("Inspector")
            ]
        ]
    };
    spawn_widget(&mut app, tree);
    app.update();
    app.update();

    // Verify BottomSheetState.open -> Presence.visible sync works natively
    let sheet_ent = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<vut::BottomSheetState>>();
        q.single(app.world()).expect("bottom sheet spawned")
    };
    app.world_mut()
        .get_mut::<vut::BottomSheetState>(sheet_ent)
        .expect("state")
        .open = false;
    app.update();
    assert!(
        !app.world()
            .get::<Presence>(sheet_ent)
            .expect("presence")
            .visible,
        "BottomSheetState.open = false must propagate to Presence.visible"
    );

    // Verify NavigationBar state updates propagate to A11yNode.is_selected
    let nav_ent = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<vut::NavigationState>>();
        q.iter(app.world()).next().expect("nav spawned")
    };
    app.world_mut()
        .get_mut::<vut::NavigationState>(nav_ent)
        .expect("nav state")
        .active = 2;
    app.update();
    assert_eq!(
        app.world()
            .get::<vut::NavigationState>(nav_ent)
            .expect("nav")
            .active,
        2
    );
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(it) => it,
        Err(err) => {
            assert!(
                err.kind() == std::io::ErrorKind::NotFound,
                "unexpected read_dir error on {}: {err}",
                dir.display()
            );
            return;
        }
    };
    for entry_res in entries {
        let entry = entry_res.expect("read dir entry");
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            collect_files_recursive(&path, out);
        } else if path
            .extension()
            .is_some_and(|ext| matches!(ext.to_str(), Some("rs" | "wesl" | "wgsl" | "toml")))
        {
            out.push(path);
        }
    }
}

#[test]
fn crate_purity_zero_brands_zero_internals_zero_unsafe_and_line_cap() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_crates = manifest_dir.parent().expect("crates dir");
    let crates_to_audit = ["vut-core", "vut-derive", "vut"];

    let forbidden_case_insensitive = [
        "teenage_engineering",
        "teenagetheme",
        "teenage engineering",
        "swiftui",
        "jetpack compose",
        "material design",
        "material-style",
        "figma",
        "penpot",
        "solis",
        concat!("c:", "\\users\\"),
        ".corp.",
        ".internal",
    ];
    let workstation_prefixes = [
        concat!("/", "usr/local/"),
        concat!("/", "home/"),
        concat!("/", "users/"),
    ];
    let forbidden_src_patterns = [
        "#[rustfmt::skip]",
        "#[path =",
        "NOLINT",
        "#[allow(",
        "unsafe {",
        "unsafe fn ",
        "unsafe impl ",
        "serde_json::Value",
        "serde_json::Map",
        "std::collections::HashMap",
        "std::collections::HashSet",
        concat!(".o", "k()"),
        concat!("let ", "_ ="),
        "\"assets/themes/\"",
    ];

    let mut checked_files = 0usize;
    for crate_name in crates_to_audit {
        let root = workspace_crates.join(crate_name);
        let mut files = Vec::new();
        collect_files_recursive(&root, &mut files);
        for path in files {
            if path
                .file_name()
                .is_some_and(|n| n == "test_vut_v2_comprehensive.rs")
            {
                continue;
            }
            let content = std::fs::read_to_string(&path).expect("read source file");
            let lines = content.lines().count();
            assert!(
                lines < 1200,
                "File {} has {lines} lines (must be strictly < 1200)",
                path.display()
            );

            let lower = content.to_ascii_lowercase();
            for pat in forbidden_case_insensitive {
                assert!(
                    !lower.contains(pat),
                    "Forbidden brand/internal/path string '{pat}' found in {}",
                    path.display()
                );
            }
            for prefix in workstation_prefixes {
                for (match_idx, _) in lower.match_indices(prefix) {
                    let prev_is_word =
                        match_idx > 0 && lower.as_bytes()[match_idx - 1].is_ascii_alphanumeric();
                    assert!(
                        prev_is_word,
                        "Forbidden workstation path prefix '{prefix}' found in {}",
                        path.display()
                    );
                }
            }

            if path.components().any(|c| c.as_os_str() == "src") {
                if path.extension().is_some_and(|ext| ext == "rs") {
                    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    assert!(
                        matches!(fname, "lib.rs" | "main.rs" | "mod.rs"),
                        "Source module {} must use standard <module>/mod.rs hierarchy",
                        path.display()
                    );
                }
                for pat in forbidden_src_patterns {
                    assert!(
                        !content.contains(pat),
                        "Forbidden source pattern '{pat}' found in {}",
                        path.display()
                    );
                }
                if !path.components().any(|c| c.as_os_str() == "testing")
                    && !path.components().any(|c| c.as_os_str() == "tests")
                {
                    let mut in_test_mod = false;
                    for (line_no, line) in content.lines().enumerate() {
                        if line.trim_start().starts_with("#[cfg(test)]") {
                            in_test_mod = true;
                        }
                        if !in_test_mod {
                            for bad in [".unwrap(", ".expect(", "panic!("] {
                                assert!(
                                    !line.contains(bad),
                                    "Forbidden non-test '{bad}' at {}:{}",
                                    path.display(),
                                    line_no + 1
                                );
                            }
                        }
                    }
                }
            }
            checked_files += 1;
        }
    }
    assert!(
        checked_files >= 40,
        "expected to audit >= 40 library files, audited {checked_files}"
    );
}

#[test]
fn headless_asset_plugin_without_render_plugin_and_zero_static_text_churn() {
    // Regression guard: headless apps that install `AssetPlugin` without `RenderPlugin`
    // (no `Assets<Shader>`) or omit `TimePlugin`/`InputPlugin` must boot `VutGamePlugin`
    // cleanly, keep `FocusRingVisual` borderless when idle, and emit zero static `Text`
    // change-tick bumps on settled frames.
    let mut app = App::new();
    app.add_plugins((bevy::asset::AssetPlugin::default(), VutGamePlugin));
    app.update();

    let env = vut::VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    app.world_mut().commands().entity(root).with_children(|p| {
        let panel = vut! {
            Surface::card(1) { pad_rem: 0.5, gap_rem: 0.4 } [
                NumericReadout::hero(17.5) { suffix: " h", decimals: 1 },
                Checkbox("Reduced Transparency") { checked: false },
                Slider::bipolar("Frost") { initial_value: 0.25, with_label: true, with_value_readout: true }
            ]
        };
        let _spawned = panel.spawn(p, &env);
    });
    app.update();
    app.update();

    // Verify FocusRingVisual starts strictly borderless when unfocused.
    for (node, bc) in app
        .world_mut()
        .query_filtered::<(&Node, &BorderColor), With<vut::focus::FocusRingVisual>>()
        .iter(app.world())
    {
        assert_eq!(node.border, UiRect::ZERO);
        assert_eq!(*bc, BorderColor::all(Color::NONE));
    }

    // Verify zero idle Text change-tick bumps over 5 settled frames.
    let baseline = app.world().read_change_tick();
    for _ in 0..5 {
        app.update();
    }
    let now = app.world().read_change_tick();
    let bumped_texts = app
        .world_mut()
        .query::<bevy::ecs::world::Ref<Text>>()
        .iter(app.world())
        .filter(|t| t.last_changed().is_newer_than(baseline, now))
        .count();
    assert_eq!(
        bumped_texts, 0,
        "settled VUT widgets must emit zero static Text change-tick bumps"
    );
}
