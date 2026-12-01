//! Dedicated unit & ECS interaction tests for all 10 Game UI & HUD VUT widgets.

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
};
use vut_core::IconGlyph;

use super::*;
use crate::{A11yNode, A11yRole, FocusManager, InputModality, VutEnvironment, VutPlugin, Widget};

fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutPlugin));
    app
}

#[test]
fn virtual_joystick_and_touch_action_button_work_with_multitouch() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut stick_ent = Entity::PLACEHOLDER;
    let mut btn_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            stick_ent = VirtualJoystick::new("Move")
                .mode(VirtualJoystickMode::Floating)
                .config(50.0, 0.1)
                .spawn(p, &env);
            btn_ent = TouchActionButton::new("jump", "JUMP")
                .icon(IconGlyph::ChevronUp)
                .spawn(p, &env);
        });
    app.update();

    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(100.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 7,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(150.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 7,
    });
    app.update();
    assert!(
        app.world()
            .get::<VirtualJoystickState>(stick_ent)
            .is_some_and(|st| (st.axis.x - 1.0).abs() < 1e-3 && st.magnitude > 0.99)
    );

    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(150.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 7,
    });
    app.update();
    assert!(
        app.world()
            .get::<VirtualJoystickState>(stick_ent)
            .is_some_and(|st| st.axis.length() < 1e-4)
    );
    assert_eq!(
        app.world().get::<A11yNode>(btn_ent).map(|a| a.role),
        Some(A11yRole::Button)
    );
}

#[test]
fn compass_minimap_resource_bar_cooldown_and_input_prompt_work() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut compass_ent = Entity::PLACEHOLDER;
    let mut mini_ent = Entity::PLACEHOLDER;
    let mut hp_ent = Entity::PLACEHOLDER;
    let mut cd_ent = Entity::PLACEHOLDER;
    let mut prompt_ent = Entity::PLACEHOLDER;
    let mut marker_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            compass_ent = CompassBar::new(350.0)
                .pois(vec![CompassPoi {
                    tag: "A".into(),
                    bearing_deg: 5.0,
                    distance_meters: 120.0,
                }])
                .spawn(p, &env);
            mini_ent = MinimapFrame::new(160.0)
                .orientation(MinimapOrientation::PlayerRotating)
                .heading(90.0)
                .blips(vec![MinimapBlip {
                    offset: Vec2::new(0.4, 0.3),
                    hostile: true,
                }])
                .spawn(p, &env);
            hp_ent = ResourceBar::new("Health", 80.0, 100.0)
                .segments(5)
                .shield(0.25)
                .spawn(p, &env);
            cd_ent = CooldownIcon::new("dash", "Dash", IconGlyph::Sun, 4.0)
                .charges(2)
                .prompt(InputPromptBinding::new("Q", "LB", "TAP"))
                .spawn(p, &env);
            prompt_ent =
                InputPromptBadge::new(InputPromptBinding::new("E", "X", "TAP"), "Interact")
                    .spawn(p, &env);
            marker_ent = WorldSpaceMarker::new(Vec3::new(0.0, 2.0, -10.0), "Beacon").spawn(p, &env);
        });
    app.update();

    assert_eq!(
        app.world().get::<A11yNode>(compass_ent).map(|a| a.role),
        Some(A11yRole::Status)
    );
    assert!(app.world().get::<MinimapFrameState>(mini_ent).is_some());
    assert!(
        app.world()
            .get::<WorldSpaceMarkerState>(marker_ent)
            .is_some()
    );

    if let Some(mut hp) = app.world_mut().get_mut::<ResourceBarState>(hp_ent) {
        hp.set_value(40.0);
        assert!(hp.trail.trail > hp.trail.current);
    }
    if let Some(mut cd) = app.world_mut().get_mut::<CooldownIconState>(cd_ent) {
        assert!(cd.cooldown.trigger());
        assert_eq!(cd.cooldown.charges, 1);
    }

    *app.world_mut().resource_mut::<InputModality>() = InputModality::Gamepad;
    app.update();
    assert_eq!(
        app.world()
            .get::<A11yNode>(prompt_ent)
            .and_then(|a| a.value.as_deref()),
        Some("X")
    );
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Touch;
    app.update();
    assert_eq!(
        app.world()
            .get::<A11yNode>(prompt_ent)
            .and_then(|a| a.value.as_deref()),
        Some("TAP")
    );
}

#[test]
fn inventory_grid_subtitle_box_and_keybind_capture_with_conflict_detection_work() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut inv_ent = Entity::PLACEHOLDER;
    let mut sub_ent = Entity::PLACEHOLDER;
    let mut kb_a = Entity::PLACEHOLDER;
    let mut kb_b = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            inv_ent = InventoryGrid::new(
                "Backpack",
                3,
                2,
                vec![
                    Some(InventoryItem {
                        id: "medkit".into(),
                        label: "Medkit".into(),
                        icon: IconGlyph::Plus,
                        stack_count: 3,
                        rarity: ItemRarity::Rare,
                    }),
                    None,
                    Some(InventoryItem {
                        id: "cell".into(),
                        label: "Energy Cell".into(),
                        icon: IconGlyph::Layers,
                        stack_count: 12,
                        rarity: ItemRarity::Legendary,
                    }),
                ],
            )
            .spawn(p, &env);
            sub_ent = SubtitleBox::new().spawn(p, &env);
            kb_a = KeybindCapture::new("jump", "Jump", KeybindValue::Key(KeyCode::Space))
                .spawn(p, &env);
            kb_b = KeybindCapture::new("dash", "Dash", KeybindValue::Key(KeyCode::ShiftLeft))
                .spawn(p, &env);
        });
    app.world_mut()
        .resource_mut::<KeybindMap>()
        .assign("jump", KeybindValue::Key(KeyCode::Space));
    app.update();

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(inv_ent);
    for code in [KeyCode::Space, KeyCode::ArrowRight, KeyCode::Space] {
        app.world_mut().write_message(KeyboardInput {
            key_code: code,
            logical_key: Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }
    app.update();
    assert!(
        app.world()
            .get::<InventoryGridState>(inv_ent)
            .is_some_and(|inv| {
                inv.slots.first().is_some_and(Option::is_none)
                    && inv
                        .slots
                        .get(1)
                        .and_then(|o| o.as_ref())
                        .is_some_and(|i| i.id == "medkit")
            })
    );

    app.world_mut()
        .resource_mut::<SubtitleQueue>()
        .push(SubtitleEntry::new(
            "Pilot",
            "Approaching orbital ring.",
            4.0,
        ));
    app.update();
    assert_eq!(
        app.world().get::<Node>(sub_ent).map(|n| n.display),
        Some(Display::Flex)
    );

    if let Some(mut kb) = app.world_mut().get_mut::<KeybindCaptureState>(kb_b) {
        kb.listening = true;
    }
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Space,
        logical_key: Key::Space,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert_eq!(
        app.world()
            .get::<KeybindCaptureState>(kb_b)
            .and_then(|s| s.conflict.as_deref()),
        Some("jump")
    );
    assert!(app.world().get::<KeybindCaptureState>(kb_a).is_some());
}

fn spawn_all_settled_hud_widgets(app: &mut App) -> Entity {
    let env = VutEnvironment::default();
    let mut sub_ent = Entity::PLACEHOLDER;
    let mut spawned = Vec::new();
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            spawned.push(VirtualJoystick::new("Move").spawn(p, &env));
            spawned.push(
                TouchActionButton::new("jump", "JUMP")
                    .icon(IconGlyph::ChevronUp)
                    .spawn(p, &env),
            );
            spawned.push(
                CompassBar::new(120.0)
                    .pois(vec![CompassPoi {
                        tag: "N".into(),
                        bearing_deg: 0.0,
                        distance_meters: 80.0,
                    }])
                    .spawn(p, &env),
            );
            spawned.push(
                MinimapFrame::new(140.0)
                    .orientation(MinimapOrientation::PlayerRotating)
                    .heading(45.0)
                    .spawn(p, &env),
            );
            spawned.push(ResourceBar::new("Health", 100.0, 100.0).spawn(p, &env));
            spawned.push(
                CooldownIcon::new("dash", "Dash", IconGlyph::Sun, 4.0)
                    .charges(2)
                    .prompt(InputPromptBinding::new("Q", "LB", "TAP"))
                    .spawn(p, &env),
            );
            spawned.push(
                InputPromptBadge::new(InputPromptBinding::new("E", "X", "TAP"), "Use")
                    .spawn(p, &env),
            );
            spawned.push(WorldSpaceMarker::new(Vec3::new(0.0, 2.0, -10.0), "Nav").spawn(p, &env));
            spawned.push(
                WorldProximityCallout::new(Vec3::new(0.0, 0.0, -3.0), "Console")
                    .hint("E")
                    .spawn(p, &env),
            );
            spawned.push(InventoryGrid::new("Bag", 2, 2, vec![None; 4]).spawn(p, &env));
            sub_ent = SubtitleBox::new().spawn(p, &env);
            spawned.push(
                KeybindCapture::new("fire", "Fire", KeybindValue::Key(KeyCode::KeyF))
                    .spawn(p, &env),
            );
        });
    assert_eq!(spawned.len(), 11);
    sub_ent
}

#[test]
fn settled_hud_and_active_subtitle_produce_zero_redundant_ecs_churn() {
    use core::time::Duration;

    use crate::{ThemedStyle, VutIconSurface};

    let mut app = build_app();
    let sub_ent = spawn_all_settled_hud_widgets(&mut app);
    for _ in 0..3 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
    }

    for _ in 0..8 {
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        assert_eq!(w.query_filtered::<(), Changed<Node>>().iter(w).count(), 0);
        assert_eq!(
            w.query_filtered::<(), Changed<ThemedStyle>>()
                .iter(w)
                .count(),
            0
        );
        assert_eq!(
            w.query_filtered::<(), Changed<A11yNode>>().iter(w).count(),
            0
        );
        assert_eq!(
            w.query_filtered::<(), Changed<VutIconSurface>>()
                .iter(w)
                .count(),
            0
        );
        assert_eq!(
            w.query_filtered::<(), Changed<TextFont>>().iter(w).count(),
            0
        );
    }

    // Active subtitle ticks must not churn TextFont (which would trigger Parley re-shaping).
    app.world_mut()
        .resource_mut::<SubtitleQueue>()
        .push(SubtitleEntry::new("Dispatch", "Hold position.", 5.0));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();
    assert_eq!(
        app.world().get::<Node>(sub_ent).map(|n| n.display),
        Some(Display::Flex)
    );
    for _ in 0..8 {
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        assert_eq!(
            w.query_filtered::<(), Changed<TextFont>>().iter(w).count(),
            0
        );
        assert_eq!(w.query_filtered::<(), Changed<Node>>().iter(w).count(), 0);
    }
}

#[test]
fn world_proximity_callout_projects_in_range_and_hides_beyond_radius_or_behind_camera() {
    use vut_core::ProximityCalloutConfig;

    use crate::{A11yPreferencesRes, SubtreeOpacity};

    let mut app = build_app();
    let env = VutEnvironment::default();
    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        Projection::Perspective(PerspectiveProjection::default()),
        GlobalTransform::IDENTITY,
    ));

    let mut near_ent = Entity::PLACEHOLDER;
    let mut far_ent = Entity::PLACEHOLDER;
    let mut behind_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            near_ent = WorldProximityCallout::new(Vec3::new(0.0, -0.5, -2.2), "Terminal")
                .observer(Vec3::ZERO)
                .height_offset(0.5)
                .hint("E")
                .config(ProximityCalloutConfig::new(2.5, 5.5))
                .spawn(p, &env);
            far_ent = WorldProximityCallout::new(Vec3::new(0.0, -0.5, -9.0), "Distant Crate")
                .observer(Vec3::ZERO)
                .config(ProximityCalloutConfig::new(2.5, 5.5))
                .spawn(p, &env);
            behind_ent = WorldProximityCallout::new(Vec3::new(0.0, 0.0, 2.0), "Behind Door")
                .observer(Vec3::ZERO)
                .config(ProximityCalloutConfig::new(2.5, 5.5))
                .spawn(p, &env);
        });

    app.update();
    assert_eq!(
        app.world().get::<Visibility>(near_ent).copied(),
        Some(Visibility::Visible)
    );
    let near_alpha = app
        .world()
        .get::<SubtreeOpacity>(near_ent)
        .map_or(0.0, |o| o.0);
    assert!((near_alpha - 1.0).abs() < 1e-3);
    assert_eq!(
        app.world().get::<Visibility>(far_ent).copied(),
        Some(Visibility::Hidden)
    );
    assert_eq!(
        app.world().get::<Visibility>(behind_ent).copied(),
        Some(Visibility::Hidden)
    );

    // Move near_ent into feather band (4.0m) -> translucent (< 1.0), then test reduced_transparency -> 1.0
    if let Some(mut st) = app
        .world_mut()
        .get_mut::<WorldProximityCalloutState>(near_ent)
    {
        st.set_positions(Vec3::new(0.0, -0.5, -4.0), Some(Vec3::ZERO));
    }
    app.update();
    let mid_alpha = app
        .world()
        .get::<SubtreeOpacity>(near_ent)
        .map_or(0.0, |o| o.0);
    assert!(mid_alpha > 0.1 && mid_alpha < 0.9);

    app.world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_transparency = true;
    app.update();
    let opaque_alpha = app
        .world()
        .get::<SubtreeOpacity>(near_ent)
        .map_or(0.0, |o| o.0);
    assert!((opaque_alpha - 1.0).abs() < 1e-4);
}
