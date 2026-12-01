//! VUT v3 optimality invariants: component memory budgets, zero-idle ECS churn,
//! CPU-side `OKLab` contour gradient pre-conversion parity, and throughput sanity gates.

use core::{fmt::Write, hint::black_box, mem::size_of};
use std::time::Instant;

use bevy::prelude::*;
use vut::{
    AnimationTrack, ArcGauge, ArcGaugeState, CachedLogicalBounds, CompactInteractionPatch,
    ContourHitMask, ContourSurface, HeroTag, IconGlyph, IconUiMaterial, InheritedThemeScope,
    InlineStr, InteractionSpring, Label, Modifier, RouteContext, SaveRouteState,
    ScopedSignalObservers, ShapeContour, SignalId, StatefulStyles, StyledContourMaterial,
    StylizedSurfaceSpec, ThemedStyle, VutEnvironment, VutGamePlugin, VutIcon, VutState, Widget,
    WidgetBindExt, persistence::SaveStateKey, surfaces::build_contour_uniform,
};
use vut_core::{GradientFillSpec, RgbaColor};

#[derive(Resource, Debug, Default)]
struct BenchTelemetry {
    speed_kmh: u32,
    boost: f32,
    warning: bool,
}

#[test]
fn hot_ecs_component_sizes_meet_v3_memory_budgets() {
    assert!(
        size_of::<Modifier>() <= 96,
        "Modifier grew to {} B (> 96 B)",
        size_of::<Modifier>()
    );
    assert!(
        size_of::<StatefulStyles>() <= 96,
        "StatefulStyles grew to {} B (> 96 B)",
        size_of::<StatefulStyles>()
    );
    assert!(
        size_of::<CompactInteractionPatch>() <= 96,
        "CompactInteractionPatch grew to {} B (> 96 B)",
        size_of::<CompactInteractionPatch>()
    );
    assert_eq!(size_of::<SignalId<f32>>(), 8);
    assert_eq!(size_of::<InheritedThemeScope>(), 2);
    assert!(
        size_of::<CachedLogicalBounds>() <= 40,
        "CachedLogicalBounds grew to {} B (> 40 B)",
        size_of::<CachedLogicalBounds>()
    );
    assert!(
        size_of::<ThemedStyle>() <= 32,
        "ThemedStyle grew to {} B (> 32 B)",
        size_of::<ThemedStyle>()
    );
    assert!(
        size_of::<ContourHitMask>() <= 64,
        "ContourHitMask grew to {} B (> 64 B)",
        size_of::<ContourHitMask>()
    );
    assert!(
        size_of::<InteractionSpring>() <= 48,
        "InteractionSpring grew to {} B (> 48 B)",
        size_of::<InteractionSpring>()
    );
    assert!(
        size_of::<AnimationTrack>() <= 48,
        "AnimationTrack grew to {} B (> 48 B)",
        size_of::<AnimationTrack>()
    );
    assert!(
        size_of::<HeroTag>() <= 72,
        "HeroTag grew to {} B (> 72 B)",
        size_of::<HeroTag>()
    );
    assert!(
        size_of::<RouteContext>() <= 32,
        "RouteContext grew to {} B (> 32 B)",
        size_of::<RouteContext>()
    );
    assert!(
        size_of::<ScopedSignalObservers>() <= 32,
        "ScopedSignalObservers grew to {} B (> 32 B)",
        size_of::<ScopedSignalObservers>()
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OptRoute {
    Gallery,
    Editor,
}

#[derive(Component, Debug, Clone, Copy)]
struct OptHeroProbe(usize);

#[test]
fn persistence_triggers_skip_unchanged_mutations_without_churning_vut_state() {
    use vut::persistence::SerializedValue;

    let mut app = App::new();
    app.add_plugins(vut::persistence::VutPersistencePlugin);

    app.world_mut().trigger(SaveRouteState {
        key: String::from("main_nav"),
        uri_path: String::from("@0|/root/detail:7"),
    });
    app.world_mut().trigger(SaveStateKey {
        key: String::from("mixer_zoom"),
        value: SerializedValue::String(String::from("1.25")),
    });
    app.world_mut().flush();
    assert_eq!(
        app.world()
            .resource::<VutState>()
            .routes
            .get("main_nav")
            .map(String::as_str),
        Some("@0|/root/detail:7")
    );
    assert_eq!(
        app.world()
            .resource::<VutState>()
            .values
            .get("mixer_zoom")
            .and_then(|v| match v {
                SerializedValue::String(s) => Some(s.as_str()),
                _ => None,
            }),
        Some("1.25")
    );

    // Clear change trackers, then re-trigger identical values: VutState must NOT be marked Changed.
    app.world_mut().clear_trackers();
    app.world_mut().trigger(SaveRouteState {
        key: String::from("main_nav"),
        uri_path: String::from("@0|/root/detail:7"),
    });
    app.world_mut().trigger(SaveStateKey {
        key: String::from("mixer_zoom"),
        value: SerializedValue::String(String::from("1.25")),
    });
    app.world_mut().flush();
    assert!(
        !app.world().is_resource_changed::<VutState>(),
        "Identical SaveRouteState / SaveStateKey must not mark VutState as Changed"
    );

    // Triggering an actual route update marks VutState Changed and updates in place.
    app.world_mut().trigger(SaveRouteState {
        key: String::from("main_nav"),
        uri_path: String::from("@1|/root/detail:7|/settings"),
    });
    app.world_mut().flush();
    assert!(app.world().is_resource_changed::<VutState>());
    assert_eq!(
        app.world()
            .resource::<VutState>()
            .routes
            .get("main_nav")
            .map(String::as_str),
        Some("@1|/root/detail:7|/settings")
    );
}

#[test]
fn navigator_drains_stale_escape_and_hydrates_frame_zero_pop_guard_and_five_hero_overflow() {
    use bevy::input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
    };
    use vut::{
        BodyText, Column, HasModifier, Heading, Navigator, NavigatorCommandsExt, NavigatorState,
        RouteStack, SignalWorldExt, SpringTransform, WidgetExt, WidgetNavigatorExt,
        WidgetScreenExt, testing::VutTestHarness, vut,
    };

    let mut harness = VutTestHarness::new_full();

    // 1. Emit Escape BEFORE any Navigator exists (e.g. dismissing a title screen on frame 0):
    // cursor must drain cleanly so spawning a depth-2 Navigator on frame 1 does NOT pop it!
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(1);

    let pre_dirty_id = harness.app.world_mut().spawn_signal(true);
    let depth_id = harness.app.world_mut().spawn_signal(0_usize);
    let can_pop_id = harness.app.world_mut().spawn_signal(false);

    let mut hydrated_stack = RouteStack::new(OptRoute::Gallery);
    assert_eq!(
        hydrated_stack.push(OptRoute::Editor).active.route,
        OptRoute::Editor
    );
    let initial_nav = harness.spawn(Navigator::from_stack(
        hydrated_stack,
        |route, _ctx| match *route {
            OptRoute::Gallery => Heading::title("Gallery").into_screen(),
            OptRoute::Editor => Heading::title("Editor").into_screen(),
        },
    ));
    harness.tick(3);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<OptRoute>>(initial_nav)
            .map(NavigatorState::depth),
        Some(2),
        "Stale Escape from frame 0 before Navigator spawn must not pop depth-2 Navigator on frame 1"
    );
    harness.app.world_mut().despawn(initial_nav);
    harness.tick(1);

    // 2. Frame-0 `guard_pop_signal_id(false, pre_dirty_id)` + `bind_*_id` + 5 simultaneous HeroTags!
    let hero_nav = harness.spawn(
        Navigator::new(OptRoute::Gallery, move |route, _ctx| match *route {
            OptRoute::Gallery => vut! {
                Column { fill } [
                    Heading::title("Gallery"),
                    For((0..5_usize).map(|i| {
                        BodyText::new(format!("Card {i}"))
                            .hero_tag(format!("hero_card_{i}"))
                            .insert(OptHeroProbe(i))
                    }))
                ]
            }
            .into_screen(),
            OptRoute::Editor => vut! {
                Column { fill } [
                    Heading::title("Detail Editor"),
                    For((0..5_usize).map(|i| {
                        BodyText::new(format!("Expanded {i}"))
                            .hero_tag(format!("hero_card_{i}"))
                            .insert(OptHeroProbe(i + 10))
                    }))
                ]
            }
            .guard_pop_signal_id(false, pre_dirty_id)
            .into_screen(),
        })
        .bind_depth_id(depth_id)
        .bind_can_pop_id(can_pop_id),
    );
    harness.tick(2);
    assert_eq!(harness.signal_value::<usize>(depth_id.entity()), Some(1));
    assert_eq!(
        harness.signal_value::<bool>(can_pop_id.entity()),
        Some(false)
    );

    let outgoing: Vec<(Entity, usize)> = harness
        .app
        .world_mut()
        .query::<(Entity, &OptHeroProbe)>()
        .iter(harness.app.world())
        .map(|(e, m)| (e, m.0))
        .collect();
    assert_eq!(outgoing.len(), 5);
    for (ent, idx) in outgoing {
        let min = Vec2::new(10.0, (idx as f32) * 50.0);
        let size = Vec2::new(80.0, 40.0);
        harness
            .app
            .world_mut()
            .entity_mut(ent)
            .insert(CachedLogicalBounds {
                min,
                max: min + size,
                center: min + size * 0.5,
                size,
                inverse_scale_factor: 1.0,
                valid: true,
            });
    }

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(hero_nav, OptRoute::Editor);
    harness.app.world_mut().flush();
    assert_eq!(harness.signal_value::<usize>(depth_id.entity()), Some(2));
    assert_eq!(
        harness.signal_value::<bool>(can_pop_id.entity()),
        Some(true)
    );

    let incoming: Vec<(Entity, usize)> = harness
        .app
        .world_mut()
        .query::<(Entity, &OptHeroProbe)>()
        .iter(harness.app.world())
        .filter(|(_, m)| m.0 >= 10)
        .map(|(e, m)| (e, m.0 - 10))
        .collect();
    assert_eq!(incoming.len(), 5);
    for (ent, idx) in &incoming {
        let min = Vec2::new(40.0, (*idx as f32) * 80.0 + 120.0);
        let size = Vec2::new(160.0, 60.0);
        harness
            .app
            .world_mut()
            .entity_mut(*ent)
            .insert(CachedLogicalBounds {
                min,
                max: min + size,
                center: min + size * 0.5,
                size,
                inverse_scale_factor: 1.0,
                valid: true,
            });
    }

    // Immediate `nav_pop` without mutating `pre_dirty_id`: frame-0 hydration blocks it!
    harness.app.world_mut().commands().nav_pop(hero_nav);
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<OptRoute>>(hero_nav)
            .map(NavigatorState::current_route),
        Some(&OptRoute::Editor)
    );
    let sprung = incoming
        .iter()
        .filter(|(ent, _)| harness.app.world().get::<SpringTransform>(*ent).is_some())
        .count();
    assert_eq!(sprung, 5);
}

#[test]
fn contour_uniform_preconverts_oklab_stops_cleanly_on_cpu() {
    let theme = vut_core::tokens::presets::frosted_dark();
    let spec = StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
        skew_tan: 0.25,
        radius_px: 6.0,
    })
    .with_gradient(GradientFillSpec::linear(
        45.0,
        RgbaColor::new(0.0, 0.0, 0.0, 1.0),
        RgbaColor::new(1.0, 0.4, 0.2, 0.8),
        RgbaColor::new(1.0, 1.0, 1.0, 1.0),
    ));
    let u = build_contour_uniform(&ContourSurface::new(spec), &theme);

    // Pure black -> OKLab L ~= 0, a ~= 0, b ~= 0; pure white -> L ~= 1, a ~= 0, b ~= 0.
    assert!(u.grad_start.x.abs() < 1e-4 && u.grad_start.w == 1.0);
    assert!(
        (u.grad_end.x - 1.0).abs() < 1e-3 && u.grad_end.y.abs() < 1e-3 && u.grad_end.z.abs() < 1e-3
    );
    assert!(u.grad_mid.x > 0.5 && u.grad_mid.x < 0.9 && (u.grad_mid.w - 0.8).abs() < 1e-4);
}

#[test]
fn settled_vut_game_scene_has_zero_idle_churn_and_interned_materials() {
    let mut app = App::new();
    app.init_resource::<Assets<IconUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .insert_resource(BenchTelemetry {
            speed_kmh: 142,
            boost: 0.75,
            warning: true,
        })
        .add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let mut hud_text = Entity::PLACEHOLDER;
    let mut hud_gauge = Entity::PLACEHOLDER;
    let mut icons = Vec::with_capacity(64);
    let mut contours = Vec::with_capacity(16);

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            hud_text = Label::new("0")
                .text_from_res(|t: &BenchTelemetry, out: &mut InlineStr<64>| {
                    assert!(write!(out, "{} KM/H", t.speed_kmh).is_ok());
                })
                .show_when_res(|t: &BenchTelemetry| t.warning)
                .spawn(root, &env);
            hud_gauge = ArcGauge::new(0.0, 1.0)
                .smooth(false)
                .value_from(|t: &BenchTelemetry| t.boost)
                .spawn(root, &env);
            for _ in 0..64 {
                icons.push(VutIcon::new(IconGlyph::Sun).size(18.0).spawn(root, &env));
            }
            let spec = StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon {
                chamfer_px: 10.0,
            })
            .with_fill(RgbaColor::new(0.1, 0.2, 0.3, 1.0));
            for _ in 0..16 {
                contours.push(
                    root.spawn((Node::default(), ContourSurface::new(spec.clone())))
                        .id(),
                );
            }
        });
    app.world_mut().flush();

    // Warm up and settle.
    app.update();
    app.update();

    assert_eq!(
        app.world().get::<Text>(hud_text).expect("text").0,
        "142 KM/H"
    );
    assert!(
        (app.world()
            .get::<ArcGaugeState>(hud_gauge)
            .expect("gauge")
            .value
            - 0.75)
            .abs()
            < 1e-4
    );
    let shared_icon_id = app
        .world()
        .get::<bevy::ui_render::ui_material::MaterialNode<IconUiMaterial>>(icons[0])
        .expect("icon material")
        .0
        .id();
    for &ic in &icons[1..] {
        assert_eq!(
            app.world()
                .get::<bevy::ui_render::ui_material::MaterialNode<IconUiMaterial>>(ic)
                .expect("peer icon material")
                .0
                .id(),
            shared_icon_id
        );
    }
    assert_eq!(
        app.world().resource::<Assets<IconUiMaterial>>().len(),
        1,
        "64 identical VutIcons must intern to 1 GPU material asset"
    );
    let shared_octagon_id = app
        .world()
        .get::<bevy::ui_render::ui_material::MaterialNode<StyledContourMaterial>>(contours[0])
        .expect("octagon material")
        .0
        .id();
    for &c in &contours[1..] {
        assert_eq!(
            app.world()
                .get::<bevy::ui_render::ui_material::MaterialNode<StyledContourMaterial>>(c)
                .expect("peer octagon material")
                .0
                .id(),
            shared_octagon_id,
            "all 16 identical octagon contours must share 1 interned AssetId"
        );
    }
    assert!(
        app.world()
            .resource::<Assets<StyledContourMaterial>>()
            .len()
            <= 4,
        "16 identical octagons + ArcGauge track/initial/updated fill must stay <= 4 interned assets"
    );

    // Clear change trackers and run 5 idle frames: ZERO components should churn.
    app.world_mut().clear_trackers();
    for _ in 0..5 {
        app.update();
    }
    assert!(
        !app.world()
            .entity(hud_text)
            .get_ref::<Text>()
            .expect("text ref")
            .is_changed(),
        "Idle frame must not mark lens-bound Text as Changed"
    );
    assert!(
        !app.world()
            .entity(hud_gauge)
            .get_ref::<ArcGaugeState>()
            .expect("gauge ref")
            .is_changed(),
        "Idle frame must not mark settled ArcGaugeState as Changed"
    );
    for &c in &contours {
        assert!(
            !app.world()
                .entity(c)
                .get_ref::<ContourHitMask>()
                .expect("mask ref")
                .is_changed(),
            "Idle frame must not churn ContourHitMask"
        );
    }

    // Mutate telemetry at 60 Hz across 60 frames: reusable scratch buffers update text & gauge live.
    let t0 = Instant::now();
    for frame in 1_u32..=60 {
        {
            let mut telem = app.world_mut().resource_mut::<BenchTelemetry>();
            telem.speed_kmh = 100 + frame;
            telem.boost = (frame as f32) / 60.0;
        }
        app.update();
    }
    let elapsed_us = t0.elapsed().as_micros();
    assert_eq!(
        app.world().get::<Text>(hud_text).expect("text").0,
        "160 KM/H"
    );
    assert!(
        (app.world()
            .get::<ArcGaugeState>(hud_gauge)
            .expect("gauge")
            .value
            - 1.0)
            .abs()
            < 1e-4
    );
    assert!(
        app.world()
            .resource::<Assets<StyledContourMaterial>>()
            .len()
            <= 3,
        "60 Hz ArcGauge updates must reuse one private GPU handle in place (<= 3 total contour assets, got {})",
        app.world()
            .resource::<Assets<StyledContourMaterial>>()
            .len()
    );

    // Micro-throughput check across all 15 ShapeContour analytical SDFs.
    let all_contours = [
        ShapeContour::Rect,
        ShapeContour::RoundedRect { radius_px: 12.0 },
        ShapeContour::Pill,
        ShapeContour::Circle,
        ShapeContour::SlantedParallelogram {
            skew_tan: 0.25,
            radius_px: 6.0,
        },
        ShapeContour::stepped_ziggurat(3, 10.0),
        ShapeContour::ChamferedOctagon { chamfer_px: 12.0 },
        ShapeContour::SunburstArch {
            arch_height_ratio: 0.35,
            radius_px: 8.0,
        },
        ShapeContour::TicketNotch {
            notch_radius_px: 8.0,
            radius_px: 10.0,
        },
        ShapeContour::AnnularSector {
            inner_r_ratio: 0.45,
            start_rad: -1.0,
            sweep_rad: 2.2,
            gap_px: 4.0,
        },
        ShapeContour::HandDrawnRibbon {
            taper: 0.22,
            wave_amp_px: 3.0,
        },
        ShapeContour::RegularStar {
            points: 5,
            inner_ratio: 0.44,
            radius_px: 2.0,
        },
        ShapeContour::squircle(16.0),
        ShapeContour::diagonal_dossier(16.0),
        ShapeContour::chevron_banner(18.0, 10.0, 3.0),
    ];
    let sdf_t0 = Instant::now();
    let mut acc = 0.0_f32;
    for i in 0..2000_u32 {
        let p = [((i % 200) as f32) - 100.0, ((i / 200) as f32) * 8.0 - 40.0];
        for c in all_contours {
            acc += c.signed_distance(black_box(p), black_box([200.0, 80.0]));
        }
    }
    let sdf_ns = sdf_t0.elapsed().as_nanos();
    assert!(black_box(acc).is_finite());
    eprintln!(
        "[VUT v3 OPTIMALITY] Modifier={}B StatefulStyles={}B Patch={}B SignalId={}B ThemedStyle={}B ContourHitMask={}B CachedBounds={}B | 60_frames_hud={}us | 30k_sdf_evals={}us",
        size_of::<Modifier>(),
        size_of::<StatefulStyles>(),
        size_of::<CompactInteractionPatch>(),
        size_of::<SignalId<f32>>(),
        size_of::<ThemedStyle>(),
        size_of::<ContourHitMask>(),
        size_of::<CachedLogicalBounds>(),
        elapsed_us,
        sdf_ns / 1000,
    );
}

#[test]
fn non_rectangular_windows_modals_and_surfaces_have_zero_rectangular_bleed_and_opaque_mode() {
    use bevy::ui_render::ui_material::MaterialNode;
    use vut::{
        A11yPreferencesRes, EdgeFadeSpec, HasModifier, Modal, SubWindow, SubWindowHeader, Surface,
        portal::ModalContent,
    };

    let mut app = App::new();
    app.init_resource::<Assets<IconUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let mut sub_win = Entity::PLACEHOLDER;
    let mut banner = Entity::PLACEHOLDER;

    let root = app
        .world_mut()
        .commands()
        .spawn(Node {
            width: Val::Px(1280.0),
            height: Val::Px(720.0),
            ..default()
        })
        .id();
    app.world_mut()
        .commands()
        .entity(root)
        .with_children(|parent| {
            sub_win = SubWindow::new("Dossier", root)
                .contour(ShapeContour::diagonal_dossier(20.0))
                .size(360.0, 240.0)
                .children(Label::new("Field Report"))
                .spawn(parent, &env);

            let _modal = Modal::new()
                .show(true)
                .contour(ShapeContour::stepped_ziggurat(2, 12.0))
                .children(Label::new("Briefing"))
                .spawn(parent, &env);

            banner = Surface::card(2)
                .skin(
                    StylizedSurfaceSpec::from_contour(ShapeContour::chevron_banner(18.0, 8.0, 3.0))
                        .with_fill(RgbaColor::new(0.12, 0.16, 0.24, 0.78))
                        .with_edge_fade(EdgeFadeSpec::fade_right(0.35)),
                )
                .children(Label::new("Objective"))
                .spawn(parent, &env);
        });
    app.world_mut().flush();
    app.update();

    // 1. Contoured SubWindow has zero rectangular border/background bleed and padded header clearance.
    let win_node = app.world().get::<Node>(sub_win).expect("window node");
    assert_eq!(win_node.border, UiRect::ZERO);
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(sub_win)
            .expect("window bg")
            .0,
        Color::NONE
    );
    assert!(
        app.world()
            .get::<BorderColor>(sub_win)
            .is_none_or(|b| *b == BorderColor::DEFAULT)
    );
    assert!(app.world().get::<ContourHitMask>(sub_win).is_some());

    let (header_node, header_bg) = app
        .world_mut()
        .query_filtered::<(&Node, &BackgroundColor), With<SubWindowHeader>>()
        .single(app.world())
        .expect("subwindow header");
    assert_eq!(header_bg.0, Color::NONE);
    assert!(matches!(header_node.padding.right, Val::Px(v) if v >= 24.0));

    // 2. Contoured ModalContent has zero rectangular BorderColor or BoxShadow bleed.
    let (modal_node, modal_bg, modal_border, modal_shadow, modal_mask) = app
        .world_mut()
        .query_filtered::<(
            &Node,
            &BackgroundColor,
            Option<&BorderColor>,
            Option<&BoxShadow>,
            Option<&ContourHitMask>,
        ), With<ModalContent>>()
        .single(app.world())
        .expect("modal content");
    assert_eq!(modal_node.border, UiRect::ZERO);
    assert_eq!(modal_bg.0, Color::NONE);
    assert!(modal_border.is_none_or(|b| *b == BorderColor::DEFAULT));
    assert!(modal_shadow.is_none_or(|s| s.0.is_empty()));
    assert!(modal_mask.is_some());

    // 3. Contoured Surface carries EdgeFadeSpec in GPU uniform and promotes cleanly in Opaque A11y mode.
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(banner)
            .expect("banner bg")
            .0,
        Color::NONE
    );
    assert!(
        app.world()
            .get::<BorderColor>(banner)
            .is_none_or(|b| *b == BorderColor::DEFAULT)
    );
    assert!(
        app.world()
            .get::<BoxShadow>(banner)
            .is_none_or(|s| s.0.is_empty())
    );

    let mat_handle = &app
        .world()
        .get::<MaterialNode<StyledContourMaterial>>(banner)
        .expect("banner mat")
        .0;
    let mat_initial = app
        .world()
        .resource::<Assets<StyledContourMaterial>>()
        .get(mat_handle)
        .expect("mat asset");
    assert!((mat_initial.uniform.edge_fade.y - 0.35).abs() < 1e-4);
    assert!((mat_initial.uniform.fill.w - 0.78).abs() < 1e-4);

    // Enable Accessibility Reduced Transparency ("Opaque" mode): fill promotes to 1.0 & edge_fade zeroes.
    app.world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_transparency = true;
    app.update();
    let mat_opaque_handle = &app
        .world()
        .get::<MaterialNode<StyledContourMaterial>>(banner)
        .expect("opaque banner mat")
        .0;
    let mat_opaque = app
        .world()
        .resource::<Assets<StyledContourMaterial>>()
        .get(mat_opaque_handle)
        .expect("opaque mat asset");
    assert!((mat_opaque.uniform.fill.w - 1.0).abs() < 1e-4);
    assert_eq!(mat_opaque.uniform.edge_fade, Vec4::ZERO);
}

#[test]
fn hud_auto_fade_propagates_to_contour_surface_and_culls_with_zero_settled_churn() {
    use core::time::Duration;

    use vut::{HasModifier, HudAutoFade, SubtreeOpacity, Surface};

    let mut app = App::new();
    app.init_resource::<Assets<IconUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let mut hud_cluster = Entity::PLACEHOLDER;
    let mut hud_label = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            hud_cluster = Surface::card(0)
                .contour(ShapeContour::chevron_banner(16.0, 6.0, 2.0))
                .auto_fade(HudAutoFade::transient(0.20).with_rates(10.0, 5.0))
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.world_mut()
        .commands()
        .entity(hud_cluster)
        .with_children(|p| {
            hud_label = Label::new("CASH $500").spawn(p, &env);
        });
    app.world_mut().flush();

    app.update();
    assert_eq!(
        app.world()
            .get::<ContourSurface>(hud_cluster)
            .expect("contour")
            .opacity,
        1.0
    );

    // Advance past hold_secs (0.20s) + full fade-out (0.20s @ rate 5.0/s)
    for _ in 0..8 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(60));
        app.update();
    }

    assert!(
        app.world()
            .get::<ContourSurface>(hud_cluster)
            .expect("faded contour")
            .opacity
            <= 0.001
    );
    assert!(
        app.world()
            .get::<TextColor>(hud_label)
            .expect("faded label")
            .0
            .alpha()
            <= 0.001
    );
    assert_eq!(
        *app.world().get::<Visibility>(hud_cluster).expect("vis"),
        Visibility::Hidden
    );

    // Settled idle frame: zero component mutation churn!
    app.world_mut().clear_trackers();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();
    assert!(
        !app.world()
            .entity(hud_cluster)
            .get_ref::<SubtreeOpacity>()
            .expect("subtree op")
            .is_changed()
    );
    assert!(
        !app.world()
            .entity(hud_cluster)
            .get_ref::<ContourSurface>()
            .expect("contour ref")
            .is_changed()
    );

    // Wake up and pin awake -> restores Visibility::Inherited and fades back to 1.0!
    app.world_mut()
        .get_mut::<HudAutoFade>(hud_cluster)
        .expect("auto fade")
        .set_pinned_awake(true);
    for _ in 0..4 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(60));
        app.update();
    }
    assert_eq!(
        *app.world()
            .get::<Visibility>(hud_cluster)
            .expect("woken vis"),
        Visibility::Inherited
    );
    assert!(
        (app.world()
            .get::<ContourSurface>(hud_cluster)
            .expect("woken contour")
            .opacity
            - 1.0)
            .abs()
            < 1e-4
    );
}

#[cfg(feature = "glass")]
#[test]
fn sustained_240_frame_hud_and_autofade_keeps_gpu_assets_bounded() {
    use core::time::Duration;

    use vut::{GlassSurface, GlassUiMaterial, HasModifier, HudAutoFade, Surface};

    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<IconUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .insert_resource(BenchTelemetry {
            speed_kmh: 60,
            boost: 0.25,
            warning: true,
        })
        .add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let mut hud_cluster = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            hud_cluster = Surface::glass(2)
                .contour(ShapeContour::chevron_banner(16.0, 6.0, 2.0))
                .auto_fade(HudAutoFade::transient(0.05).with_rates(6.0, 4.0))
                .spawn(root, &env);
            let gauge_ent = ArcGauge::new(0.25, 1.0)
                .smooth(false)
                .value_from(|t: &BenchTelemetry| t.boost)
                .spawn(root, &env);
            assert_ne!(gauge_ent, Entity::PLACEHOLDER);
        });
    app.world_mut().flush();
    app.world_mut()
        .commands()
        .entity(hud_cluster)
        .with_children(|p| {
            let icon_ent = VutIcon::new(IconGlyph::Sun).size(18.0).spawn(p, &env);
            let glass_ent = p.spawn((Node::default(), GlassSurface::frosted(2))).id();
            assert_ne!(icon_ent, Entity::PLACEHOLDER);
            assert_ne!(glass_ent, Entity::PLACEHOLDER);
        });
    app.world_mut().flush();

    for frame in 0_u32..240 {
        {
            let mut telem = app.world_mut().resource_mut::<BenchTelemetry>();
            telem.boost = ((frame % 60) as f32) / 59.0;
        }
        if frame % 40 == 0 {
            app.world_mut()
                .get_mut::<HudAutoFade>(hud_cluster)
                .expect("auto fade")
                .set_pinned_awake(frame % 80 == 0);
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
    }

    let contour_assets = app
        .world()
        .resource::<Assets<StyledContourMaterial>>()
        .len();
    let icon_assets = app.world().resource::<Assets<IconUiMaterial>>().len();
    let glass_assets = app.world().resource::<Assets<GlassUiMaterial>>().len();
    assert!(
        contour_assets <= 6,
        "240 frames of 60 Hz ArcGauge + HudAutoFade must not leak contour assets (got {contour_assets})"
    );
    assert!(
        icon_assets <= 4,
        "240 frames of HudAutoFade must not leak icon assets (got {icon_assets})"
    );
    assert!(
        glass_assets <= 4,
        "240 frames of HudAutoFade must not leak glass assets (got {glass_assets})"
    );
}

#[test]
fn skinned_buttons_minimap_arch_and_pie_radial_enforce_contrast_and_clean_geometry() {
    use vut::{
        ButtonShape, HasModifier, MinimapFrame, OffsetInkShadowSpec, RadialItem, RadialMenu,
        RadialPage, ThemeFonts, UiButton,
    };
    use vut_core::{FontSlot, TextRole, TypographyScale, color::wcag_contrast_ratio};

    // 1. StylizedSurfaceSpec auto-contrast & asymmetric shadow-inset compensation
    let bright_sunset = StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
        skew_tan: 0.24,
        radius_px: 5.0,
    })
    .with_gradient(GradientFillSpec::linear(
        10.0,
        RgbaColor::new(0.98, 0.88, 0.62, 1.0),
        RgbaColor::new(0.99, 0.80, 0.46, 1.0),
        RgbaColor::new(1.0, 0.90, 0.56, 1.0),
    ))
    .with_ink_shadow(OffsetInkShadowSpec {
        offset_px: [4.0, 6.0],
        blur_px: 0.0,
        color: RgbaColor::new(0.05, 0.02, 0.10, 0.90),
    });
    let (ink, _) = bright_sunset.contrasting_ink(RgbaColor::BLACK, 4.8);
    assert!(
        wcag_contrast_ratio(ink, bright_sunset.gradient.stops[1]) >= 4.8,
        "Skinned bright gradient must resolve crisp dark ink with >= 4.8:1 contrast"
    );
    let [il, ir, it, ib] = bright_sunset.content_inset_lrtb(42.0);
    assert!(ir - il >= 3.9 && ib - it >= 5.9);

    // 2. Static single-weight Sans .ttf handle promotes weight >= 500 roles to SemiBold `display`
    let dummy_reg = Handle::<Font>::from(bevy::asset::uuid::Uuid::from_u128(101));
    let dummy_semi = Handle::<Font>::from(bevy::asset::uuid::Uuid::from_u128(202));
    let mut fonts = ThemeFonts::default();
    fonts.sans = bevy::text::FontSource::Handle(dummy_reg.clone());
    fonts.display = bevy::text::FontSource::Handle(dummy_semi.clone());
    let typo = TypographyScale::default();
    assert_eq!(
        *fonts.ref_for_role_spec(typo.role(TextRole::Label)),
        bevy::text::FontSource::Handle(dummy_semi)
    );
    assert_eq!(
        *fonts.ref_for_role_spec(typo.role(TextRole::Body)),
        bevy::text::FontSource::Handle(dummy_reg)
    );
    assert_eq!(typo.role(TextRole::Label).slot, FontSlot::Sans);

    // 3. Contoured MinimapFrame::sunburst_arch strips rectangular Border / BoxShadow,
    //    UiButton::skin pads asymmetrically, and RadialMenu::pie_wedges hides bottom accent bars.
    let mut app = App::new();
    app.init_resource::<Assets<IconUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let mut btn_ent = Entity::PLACEHOLDER;
    let mut arch_map = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            btn_ent = UiButton::solid("BOOST")
                .shape(ButtonShape::Contour(ShapeContour::SlantedParallelogram {
                    skew_tan: 0.24,
                    radius_px: 5.0,
                }))
                .skin(bright_sunset.clone())
                .w(Val::Px(134.0))
                .h(Val::Px(42.0))
                .spawn(root, &env);
            arch_map = MinimapFrame::new(166.0)
                .sunburst_arch(0.32, 10.0)
                .spawn(root, &env);
            let radial = RadialMenu::new(vec![RadialPage::new(
                "LOADOUT",
                vec![
                    RadialItem::new("a", "Solar Flare")
                        .meta("x2")
                        .glyph(IconGlyph::Sun)
                        .accent(Color::srgb(0.68, 0.46, 1.0)),
                    RadialItem::new("b", "Sidearm")
                        .meta("15/90")
                        .glyph(IconGlyph::Dot)
                        .accent(Color::srgb(0.24, 0.92, 0.86)),
                ],
            )])
            .pie_wedges(true)
            .start_open(true)
            .highlighted(0)
            .spawn(root, &env);
            assert_ne!(radial, Entity::PLACEHOLDER);
        });
    app.world_mut().flush();
    app.update();
    app.update();

    let approx_px = |v: Val| match v {
        Val::Px(p) => p,
        Val::Rem(r) => r * 16.0,
        _ => panic!("Unexpected padding Val {v:?}"),
    };
    let btn_node = app.world().get::<Node>(btn_ent).expect("btn node");
    let pt = approx_px(btn_node.padding.top);
    let pb = approx_px(btn_node.padding.bottom);
    let pl = approx_px(btn_node.padding.left);
    let pr = approx_px(btn_node.padding.right);
    assert!(
        pb - pt >= 5.5 && pr - pl >= 3.5,
        "Skinned button padding ({pl}, {pr}, {pt}, {pb}) must compensate +[4, 6] px ink shadow"
    );

    let map_node = app.world().get::<Node>(arch_map).expect("arch map node");
    assert_eq!(
        map_node.border,
        UiRect::ZERO,
        "Contoured SunburstArch MinimapFrame must never draw a rectangular Node border"
    );
    assert!(
        app.world()
            .get::<BoxShadow>(arch_map)
            .is_none_or(|s| s.0.is_empty()),
        "Contoured SunburstArch MinimapFrame must never draw a rectangular BoxShadow"
    );
}
