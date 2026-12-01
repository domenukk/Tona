//! Deterministic regression tests for zero-layout-churn HUD motion, hidden-entity gating,
//! hidden-glass backdrop polling, `BackdropRefreshMode` throttling, `ThemeBlender` glass
//! material re-interning, and `ArcGauge` opacity/track preservation.

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::{
    camera::Projection, prelude::*, time::TimeUpdateStrategy, ui_render::ui_material::MaterialNode,
};
use vut::{
    A11yNode, ArcGauge, ArcGaugeState, BackdropActivity, BackdropRefreshMode, Bg, CompassBar,
    CompassBarState, CompassPoi, ContourSurface, CooldownIcon, CooldownIconState, GlassSurface,
    GlassUiMaterial, HasModifier, Heading, MinimapBlip, MinimapFrame, MinimapFrameState,
    MinimapOrientation, Panel, RadialItem, RadialMenu, RadialMenuPageChanged, RadialMenuState,
    RadialPage, Signal, StyledContourMaterial, SubtreeOpacity, Surface, TelemetryHud,
    TelemetryHudState, ThemeBlenderRes, VutEnvironment, VutPlugin, Widget, WorldProximityCallout,
    WorldProximityCalloutState, WorldSpaceMarker, WorldSpaceMarkerState, bounds::VutBoundsPlugin,
    surfaces::glass::VutGlassPlugin, theme::VutThemePlugin, vut,
    widgets::radial_menu::RadialPageStripNode,
};
use vut_core::{IconGlyph, ProximityCalloutConfig, ThemeBlender, tokens::presets};

const FRAME_DT: Duration = Duration::from_micros(16_667);
const ORBIT_FRAMES: u32 = 60;
const HIDDEN_FRAMES: u32 = 30;
const SWEEP_FRAMES: u32 = 30;
const SETTLE_FRAMES: u32 = 4;
const IDENTICAL_GLASS_PANEL_COUNT: usize = 24;
const FULL_TURN_DEG: f32 = 360.0;
const FADED_SUBTREE_ALPHA: f32 = 0.42;

#[derive(Resource, Default)]
struct FrameMutationCounters {
    tracking: bool,
    changed_nodes: usize,
    changed_node_entities: Vec<Entity>,
    changed_ui_transforms: usize,
    changed_contours: usize,
}

fn count_frame_mutations(
    mut counters: ResMut<'_, FrameMutationCounters>,
    changed_nodes: Query<'_, '_, Entity, Changed<Node>>,
    changed_ui_tfs: Query<'_, '_, Entity, Changed<UiTransform>>,
    changed_contours: Query<'_, '_, Entity, Changed<ContourSurface>>,
) {
    if !counters.tracking {
        return;
    }
    for e in &changed_nodes {
        counters.changed_nodes += 1;
        counters.changed_node_entities.push(e);
    }
    counters.changed_ui_transforms += changed_ui_tfs.iter().count();
    counters.changed_contours += changed_contours.iter().count();
}

fn step_app(app: &mut App, count: u32) {
    for _ in 0..count {
        app.update();
    }
}

#[test]
fn dynamic_hud_widgets_incur_zero_node_mutations_across_orbit_frames() {
    let mut app = App::new();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME_DT))
        .init_resource::<FrameMutationCounters>()
        .add_plugins((MinimalPlugins, VutPlugin))
        .add_systems(Last, count_frame_mutations);

    let cam = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Camera {
                is_active: true,
                ..default()
            },
            Projection::Perspective(PerspectiveProjection::default()),
            GlobalTransform::from_xyz(0.0, 2.0, 12.0),
        ))
        .id();

    let env = VutEnvironment::new();
    let hud_root = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(1280.0),
                height: Val::Px(720.0),
                ..default()
            },
            Visibility::Visible,
        ))
        .id();

    let mut marker_in = Entity::PLACEHOLDER;
    let mut marker_edge = Entity::PLACEHOLDER;
    let mut callout = Entity::PLACEHOLDER;
    let mut compass = Entity::PLACEHOLDER;
    let mut minimap = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .entity(hud_root)
        .with_children(|root| {
            marker_in = WorldSpaceMarker::new(Vec3::new(0.0, 1.5, 0.0), "Alpha").spawn(root, &env);
            marker_edge =
                WorldSpaceMarker::new(Vec3::new(0.0, 1.5, 40.0), "Bravo").spawn(root, &env);
            callout = WorldProximityCallout::new(Vec3::new(1.0, 1.2, 4.0), "Terminal")
                .hint("E")
                .config(ProximityCalloutConfig {
                    max_radius_m: 30.0,
                    ..ProximityCalloutConfig::default()
                })
                .float_bob(4.0, 1.2)
                .spawn(root, &env);
            compass = CompassBar::new(0.0)
                .pois(vec![
                    CompassPoi {
                        tag: "A".to_owned(),
                        bearing_deg: 25.0,
                        distance_meters: 42.0,
                    },
                    CompassPoi {
                        tag: "B".to_owned(),
                        bearing_deg: 140.0,
                        distance_meters: 95.0,
                    },
                    CompassPoi {
                        tag: "C".to_owned(),
                        bearing_deg: 285.0,
                        distance_meters: 60.0,
                    },
                ])
                .spawn(root, &env);
            minimap = MinimapFrame::new(160.0)
                .orientation(MinimapOrientation::PlayerRotating)
                .blips(vec![
                    MinimapBlip {
                        offset: Vec2::new(0.3, 0.4),
                        hostile: false,
                    },
                    MinimapBlip {
                        offset: Vec2::new(-0.5, 0.2),
                        hostile: true,
                    },
                ])
                .spawn(root, &env);
        });

    step_app(&mut app, SETTLE_FRAMES);
    let initial_marker_tr = app
        .world()
        .get::<UiTransform>(marker_in)
        .expect("marker UiTransform")
        .translation;
    let initial_callout_tr = app
        .world()
        .get::<UiTransform>(callout)
        .expect("callout UiTransform")
        .translation;

    app.world_mut()
        .resource_mut::<FrameMutationCounters>()
        .tracking = true;

    for frame in 1..=ORBIT_FRAMES {
        let phase = (frame as f32) / (ORBIT_FRAMES as f32);
        let sway_x = (phase * core::f32::consts::TAU).sin() * 2.5;
        let heading = (phase * FULL_TURN_DEG) % FULL_TURN_DEG;
        *app.world_mut()
            .get_mut::<GlobalTransform>(cam)
            .expect("camera transform") = GlobalTransform::from_xyz(sway_x, 2.0, 12.0);
        app.world_mut()
            .get_mut::<CompassBarState>(compass)
            .expect("compass state")
            .heading_deg = heading;
        app.world_mut()
            .get_mut::<MinimapFrameState>(minimap)
            .expect("minimap state")
            .heading_deg = heading;
        app.update();
    }

    let (marker_in_node_changes, sample_names) = {
        let w = app.world();
        let counters = w.resource::<FrameMutationCounters>();
        let names: Vec<String> = counters
            .changed_node_entities
            .iter()
            .take(8)
            .map(|&e| {
                format!(
                    "{e:?}(child_of={:?}, text={:?})",
                    w.get::<ChildOf>(e).map(ChildOf::parent),
                    w.get::<Text>(e).map(|t| t.0.as_str())
                )
            })
            .collect();
        (counters.changed_nodes, names)
    };
    assert_eq!(
        marker_in_node_changes, 0,
        "Continuous camera sway, float-bob callout, 360-deg compass, and rotating minimap must trigger 0 Node layout mutations (saw {marker_in_node_changes}: {sample_names:?})"
    );
    let counters = app.world().resource::<FrameMutationCounters>();
    assert!(
        counters.changed_ui_transforms >= ORBIT_FRAMES as usize,
        "HUD motion must drive UiTransform updates (saw {})",
        counters.changed_ui_transforms
    );

    let moved_marker_tr = app
        .world()
        .get::<UiTransform>(marker_in)
        .expect("marker UiTransform")
        .translation;
    let moved_callout_tr = app
        .world()
        .get::<UiTransform>(callout)
        .expect("callout UiTransform")
        .translation;
    assert_ne!(initial_marker_tr, Val2::ZERO);
    assert_ne!(moved_marker_tr, Val2::ZERO);
    assert_ne!(moved_callout_tr, initial_callout_tr);
    assert!(
        !app.world()
            .get::<WorldSpaceMarkerState>(marker_edge)
            .expect("edge marker")
            .in_bounds
    );
    assert!(
        app.world()
            .get::<WorldProximityCalloutState>(callout)
            .expect("callout state")
            .current_alpha
            > 0.1
    );
}

#[test]
fn hidden_hud_widgets_skip_visual_updates_and_resync_on_show() {
    let mut app = App::new();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME_DT))
        .init_resource::<FrameMutationCounters>()
        .add_plugins((MinimalPlugins, VutPlugin))
        .add_systems(Last, count_frame_mutations);

    let cam = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Camera {
                is_active: true,
                ..default()
            },
            Projection::Perspective(PerspectiveProjection::default()),
            GlobalTransform::from_xyz(0.0, 2.0, 10.0),
        ))
        .id();

    let env = VutEnvironment::new();
    let hud_root = app
        .world_mut()
        .spawn((Node::default(), Visibility::Visible))
        .id();

    let mut marker = Entity::PLACEHOLDER;
    let mut compass = Entity::PLACEHOLDER;
    let mut minimap = Entity::PLACEHOLDER;
    let mut gauge = Entity::PLACEHOLDER;
    let mut cooldown = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .entity(hud_root)
        .with_children(|root| {
            marker = WorldSpaceMarker::new(Vec3::new(0.0, 1.0, 0.0), "Target").spawn(root, &env);
            compass = CompassBar::new(0.0).spawn(root, &env);
            minimap = MinimapFrame::new(160.0)
                .orientation(MinimapOrientation::PlayerRotating)
                .spawn(root, &env);
            gauge = ArcGauge::new(20.0, 100.0).smooth(false).spawn(root, &env);
            cooldown = CooldownIcon::new("dash", "Dash", IconGlyph::Check, 4.0)
                .initial_remaining(3.0)
                .spawn(root, &env);
        });

    step_app(&mut app, SETTLE_FRAMES);

    // Hide the entire HUD container (e.g. cutscene or photo mode).
    *app.world_mut()
        .get_mut::<Visibility>(hud_root)
        .expect("vis") = Visibility::Hidden;
    step_app(&mut app, 2);

    let cd_before = app
        .world()
        .get::<CooldownIconState>(cooldown)
        .expect("cd")
        .cooldown
        .remaining_secs;

    {
        let mut c = app.world_mut().resource_mut::<FrameMutationCounters>();
        c.changed_nodes = 0;
        c.changed_ui_transforms = 0;
        c.changed_contours = 0;
        c.tracking = true;
    }

    for frame in 1..=HIDDEN_FRAMES {
        let f = frame as f32;
        *app.world_mut()
            .get_mut::<GlobalTransform>(cam)
            .expect("cam") = GlobalTransform::from_xyz(f * 0.4, 2.0, 10.0);
        app.world_mut()
            .get_mut::<CompassBarState>(compass)
            .expect("compass")
            .heading_deg = f * 6.0;
        app.world_mut()
            .get_mut::<MinimapFrameState>(minimap)
            .expect("minimap")
            .heading_deg = f * 6.0;
        app.world_mut()
            .get_mut::<ArcGaugeState>(gauge)
            .expect("gauge")
            .value = 85.0;
        app.update();
    }

    let hidden_counts = {
        let c = app.world().resource::<FrameMutationCounters>();
        (c.changed_nodes, c.changed_ui_transforms, c.changed_contours)
    };
    assert_eq!(
        hidden_counts,
        (0, 0, 0),
        "Hidden HUD subtree must incur zero Node/UiTransform/ContourSurface writes while off-screen"
    );

    // Cooldown timer must still progress logically while hidden.
    let cd_after = app
        .world()
        .get::<CooldownIconState>(cooldown)
        .expect("cd")
        .cooldown
        .remaining_secs;
    assert!(
        cd_after < cd_before - 0.3,
        "Cooldown timer should advance while HUD is hidden ({cd_before} -> {cd_after})"
    );
    assert_ne!(marker, Entity::PLACEHOLDER);

    // Re-show the HUD root: widgets must immediately catch up to the latest state.
    *app.world_mut()
        .get_mut::<Visibility>(hud_root)
        .expect("vis") = Visibility::Visible;
    step_app(&mut app, 2);

    let synced_counts = {
        let c = app.world().resource::<FrameMutationCounters>();
        c.changed_ui_transforms + c.changed_contours
    };
    assert!(
        synced_counts > 0,
        "Re-showing HUD root must immediately synchronize pending visual updates"
    );
    assert!(
        (app.world()
            .get::<ArcGaugeState>(gauge)
            .expect("gauge")
            .display_value
            - 85.0)
            .abs()
            < 1.0e-3
    );
}

#[test]
fn hidden_glass_modals_skip_scene_polling_and_refresh_on_open() {
    assert_eq!(
        BackdropRefreshMode::throttled(0),
        BackdropRefreshMode::throttled(1)
    );
    assert_eq!(BackdropRefreshMode::half_rate().min_interval_frames(), 2);
    assert_eq!(BackdropRefreshMode::Auto.min_interval_frames(), 1);

    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((VutThemePlugin, VutGlassPlugin, VutBoundsPlugin));
    app.world_mut().resource_mut::<vut::ActiveTheme>().0 = presets::frosted_dark().into();

    app.world_mut().spawn(Camera {
        is_active: true,
        ..default()
    });
    let actor_3d = app.world_mut().spawn(GlobalTransform::IDENTITY).id();
    let hidden_modal = app
        .world_mut()
        .spawn((
            Node::default(),
            Visibility::Hidden,
            GlassSurface::frosted(3),
        ))
        .id();

    step_app(&mut app, 2);
    let gen_hidden = app.world().resource::<BackdropActivity>().generation();
    let blur_gen_hidden = app.world().resource::<BackdropActivity>().blur_generation();

    // 60 frames of continuous 3D motion with all glass modals hidden -> 0 generation bumps.
    for frame in 1..=ORBIT_FRAMES {
        *app.world_mut()
            .get_mut::<GlobalTransform>(actor_3d)
            .expect("actor") = GlobalTransform::from_xyz(frame as f32, 0.0, 0.0);
        app.update();
    }
    assert_eq!(
        app.world().resource::<BackdropActivity>().generation(),
        gen_hidden,
        "Hidden glass modals must skip 3D backdrop change bumps completely"
    );
    assert_eq!(
        app.world().resource::<BackdropActivity>().blur_generation(),
        blur_gen_hidden,
        "Hidden glass modals must not advance blur_generation while hidden"
    );

    // Opening the modal without moving any 3D entity must immediately invalidate the blur cache
    // once without emitting a spurious scene-change wake.
    *app.world_mut()
        .get_mut::<Visibility>(hidden_modal)
        .expect("modal vis") = Visibility::Visible;
    step_app(&mut app, 2);
    assert_eq!(
        app.world().resource::<BackdropActivity>().generation(),
        gen_hidden,
        "Opening a glass modal over a stationary scene must not spoof a scene redraw"
    );
    let blur_gen_opened = app.world().resource::<BackdropActivity>().blur_generation();
    assert_eq!(
        blur_gen_opened,
        blur_gen_hidden + 1,
        "Opening a glass modal must invalidate the stale backdrop pyramid exactly once"
    );

    // Static scene stays at zero additional bumps.
    step_app(&mut app, 8);
    assert_eq!(
        app.world().resource::<BackdropActivity>().blur_generation(),
        blur_gen_opened
    );

    // Throttled half-rate mode also tracks live scene motion strictly while glass is visible.
    app.world_mut().resource_mut::<BackdropActivity>().mode = BackdropRefreshMode::half_rate();
    *app.world_mut()
        .get_mut::<GlobalTransform>(actor_3d)
        .expect("actor") = GlobalTransform::from_xyz(999.0, 0.0, 0.0);
    app.update();
    assert_eq!(
        app.world().resource::<BackdropActivity>().generation(),
        gen_hidden + 1
    );
    assert_eq!(
        app.world().resource::<BackdropActivity>().blur_generation(),
        blur_gen_opened + 1
    );
}

#[test]
fn steady_theme_blender_shares_one_glass_material_and_reinterns_after_sweep() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((VutThemePlugin, VutGlassPlugin));

    let mut blender = ThemeBlender::diurnal(
        presets::warm_daylight(),
        presets::warm_sunset(),
        presets::midnight_glass(),
    );
    blender.enabled = true;
    blender.set_diurnal_clock(18.0, 0.0);
    app.world_mut().resource_mut::<ThemeBlenderRes>().0 = blender;

    let cam = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();

    let mut panels = Vec::with_capacity(IDENTICAL_GLASS_PANEL_COUNT);
    for _ in 0..IDENTICAL_GLASS_PANEL_COUNT {
        panels.push(
            app.world_mut()
                .spawn((
                    Node::default(),
                    UiTargetCamera(cam),
                    GlassSurface::frosted(2),
                ))
                .id(),
        );
    }

    step_app(&mut app, SETTLE_FRAMES);

    let initial_shared = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(panels[0])
        .expect("panel 0 mat")
        .0
        .id();
    for &p in &panels[1..] {
        assert_eq!(
            app.world()
                .get::<MaterialNode<GlassUiMaterial>>(p)
                .expect("panel mat")
                .0
                .id(),
            initial_shared,
            "All stationary ThemeBlender glass panels must share 1 interned AssetId"
        );
    }
    assert_eq!(
        app.world().resource::<Assets<GlassUiMaterial>>().len(),
        1,
        "Stationary ThemeBlender must allocate only 1 shared GlassUiMaterial"
    );

    // Continuous 30-frame diurnal sweep mutates private handles in place without cache explosion.
    for step in 1..=SWEEP_FRAMES {
        let hour = 18.0 + (step as f32) * 0.1;
        app.world_mut()
            .resource_mut::<ThemeBlenderRes>()
            .0
            .set_diurnal_clock(hour, 0.0);
        app.update();
    }
    let mid_sweep_len = app.world().resource::<Assets<GlassUiMaterial>>().len();
    assert!(
        mid_sweep_len <= IDENTICAL_GLASS_PANEL_COUNT + 2,
        "Continuous ThemeBlender sweep must not leak per-frame GlassUiMaterial assets (got {mid_sweep_len})"
    );

    // Once the blender clock stabilizes, private handles automatically fold back into 1 shared asset.
    step_app(&mut app, SETTLE_FRAMES);
    let settled_shared = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(panels[0])
        .expect("settled panel 0 mat")
        .0
        .id();
    for &p in &panels[1..] {
        assert_eq!(
            app.world()
                .get::<MaterialNode<GlassUiMaterial>>(p)
                .expect("settled panel mat")
                .0
                .id(),
            settled_shared,
            "Settled ThemeBlender panels must re-intern onto 1 shared AssetId"
        );
    }
    assert!(
        app.world().resource::<Assets<GlassUiMaterial>>().len() <= 2,
        "All temporary private GlassUiMaterial handles must be reclaimed after settling"
    );
}

#[test]
fn arc_gauge_preserves_subtree_opacity_and_skips_track_churn_on_value_sweeps() {
    #[derive(Resource, Default)]
    struct ArcMutationLog {
        track: Option<Entity>,
        fill: Option<Entity>,
        track_changes: usize,
        fill_changes: usize,
    }

    fn record_arc_mutations(
        mut log: ResMut<'_, ArcMutationLog>,
        changed: Query<'_, '_, Entity, Changed<ContourSurface>>,
    ) {
        if let Some(t) = log.track
            && changed.contains(t)
        {
            log.track_changes += 1;
        }
        if let Some(f) = log.fill
            && changed.contains(f)
        {
            log.fill_changes += 1;
        }
    }

    let mut app = App::new();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME_DT))
        .init_resource::<ArcMutationLog>()
        .add_plugins((MinimalPlugins, VutPlugin))
        .add_systems(Last, record_arc_mutations);

    let env = VutEnvironment::new();
    let root = app
        .world_mut()
        .spawn((
            Node::default(),
            Visibility::Visible,
            SubtreeOpacity(FADED_SUBTREE_ALPHA),
        ))
        .id();

    let mut gauge = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        gauge = ArcGauge::new(25.0, 100.0).smooth(true).spawn(p, &env);
    });

    step_app(&mut app, SETTLE_FRAMES);

    let children: Vec<Entity> = app
        .world()
        .get::<Children>(gauge)
        .expect("ArcGauge children")
        .iter()
        .collect();
    assert_eq!(children.len(), 2);
    let (track, fill) = (children[0], children[1]);

    let initial_track_alpha = app
        .world()
        .get::<ContourSurface>(track)
        .expect("track contour")
        .opacity;
    let initial_fill_alpha = app
        .world()
        .get::<ContourSurface>(fill)
        .expect("fill contour")
        .opacity;
    assert!((initial_track_alpha - FADED_SUBTREE_ALPHA).abs() < 1.0e-3);
    assert!((initial_fill_alpha - FADED_SUBTREE_ALPHA).abs() < 1.0e-3);

    {
        let mut log = app.world_mut().resource_mut::<ArcMutationLog>();
        log.track = Some(track);
        log.fill = Some(fill);
    }

    // Sweep value smoothly toward 90.0: track must never churn and SubtreeOpacity must hold.
    app.world_mut()
        .get_mut::<ArcGaugeState>(gauge)
        .expect("gauge state")
        .value = 90.0;

    for _ in 0..SWEEP_FRAMES {
        app.update();
        let t_a = app.world().get::<ContourSurface>(track).unwrap().opacity;
        let f_a = app.world().get::<ContourSurface>(fill).unwrap().opacity;
        assert!(
            (t_a - FADED_SUBTREE_ALPHA).abs() < 1.0e-3,
            "Track opacity was clobbered during sweep: {t_a}"
        );
        assert!(
            (f_a - FADED_SUBTREE_ALPHA).abs() < 1.0e-3,
            "Fill opacity was clobbered during sweep: {f_a}"
        );
    }

    let (track_mutations, fill_mutations) = {
        let log = app.world().resource::<ArcMutationLog>();
        (log.track_changes, log.fill_changes)
    };
    assert_eq!(
        track_mutations, 0,
        "Value-only ArcGauge sweep must incur 0 track ContourSurface mutations"
    );
    assert!(fill_mutations > 0);
    assert!(
        fill_mutations < SWEEP_FRAMES as usize,
        "Smooth ArcGauge sweep should coalesce sub-pixel asymptotic tail updates (got {fill_mutations}/{SWEEP_FRAMES})"
    );
}

#[test]
fn telemetry_hud_reacts_to_signal_and_settles_with_zero_idle_mutations() {
    let mut app = App::new();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME_DT))
        .init_resource::<FrameMutationCounters>()
        .add_plugins((MinimalPlugins, VutPlugin))
        .add_systems(Last, count_frame_mutations);

    let env = VutEnvironment::new();
    let speed_sig = app.world_mut().spawn(Signal::new(118.4_f32)).id();
    let root = app
        .world_mut()
        .spawn((Node::default(), Visibility::Visible))
        .id();

    let mut dial_pod = Entity::PLACEHOLDER;
    let mut bar_pod = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        dial_pod = TelemetryHud::new("SPEED", 118.4, "KM/H")
            .max(180.0)
            .decimals(1)
            .badge("G5")
            .meta("6 400 RPM")
            .smooth(false)
            .bind(speed_sig)
            .spawn(p, &env);
        bar_pod = TelemetryHud::new("ALTITUDE", 420.0, "M")
            .max(800.0)
            .dial(false)
            .badge("21° · CLEAR")
            .smooth(false)
            .spawn(p, &env);
    });

    step_app(&mut app, SETTLE_FRAMES);

    assert_eq!(
        app.world()
            .get::<A11yNode>(dial_pod)
            .and_then(|a| a.value.as_deref()),
        Some("118.4 KM/H")
    );
    assert_eq!(
        app.world()
            .get::<A11yNode>(bar_pod)
            .and_then(|a| a.value.as_deref()),
        Some("420 M")
    );

    // Zero mutations across idle frames.
    app.world_mut()
        .resource_mut::<FrameMutationCounters>()
        .tracking = true;
    step_app(&mut app, 15);
    {
        let c = app.world().resource::<FrameMutationCounters>();
        assert_eq!(
            (c.changed_nodes, c.changed_ui_transforms, c.changed_contours),
            (0, 0, 0),
            "Settled TelemetryHud pods must incur zero ECS layout/contour mutations"
        );
    }

    // Reactive signal update drives both text and accessible meter range cleanly with 0 Node churn.
    vut::signals::SignalCommandsExt::set_signal(
        &mut app.world_mut().commands(),
        speed_sig,
        164.7_f32,
    );
    app.world_mut().flush();
    step_app(&mut app, 2);

    let st = app
        .world()
        .get::<TelemetryHudState>(dial_pod)
        .expect("telemetry state");
    assert!((st.display_value - 164.7).abs() < 1.0e-3);
    assert_eq!(
        app.world()
            .get::<A11yNode>(dial_pod)
            .and_then(|a| a.value.as_deref()),
        Some("164.7 KM/H")
    );
    assert_eq!(
        app.world()
            .resource::<FrameMutationCounters>()
            .changed_nodes,
        0,
        "Dial-mode TelemetryHud value changes must trigger 0 Node layout mutations"
    );

    // Clicking the RadialMenu page pill cycles pages and emits RadialMenuPageChanged.
    let mut radial = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        radial = RadialMenu::new(vec![
            RadialPage::new("Tools", vec![RadialItem::new("a", "Alpha")]),
            RadialPage::new("Presets", vec![RadialItem::new("b", "Beta")]),
        ])
        .start_open(true)
        .spawn(p, &env);
    });
    step_app(&mut app, 2);
    let mut strip_q = app
        .world_mut()
        .query_filtered::<(Entity, &RadialPageStripNode), ()>();
    let pill = strip_q
        .iter(app.world())
        .find_map(|(e, s)| (s.0 == radial).then_some(e))
        .expect("page pill entity");
    app.world_mut()
        .commands()
        .trigger(bevy_picking::events::PointerClick {
            entity: pill,
            pointer: bevy_picking::events::Pointer::new(
                bevy_picking::pointer::PointerId::Mouse,
                bevy_picking::pointer::Location {
                    target: bevy::camera::NormalizedRenderTarget::None {
                        width: 1280,
                        height: 720,
                    },
                    position: Vec2::new(640.0, 32.0),
                },
            ),
            button: bevy_picking::pointer::PointerButton::Primary,
            hit: bevy_picking::backend::HitData::new(pill, 0.0, None, None),
            duration: Duration::from_millis(40),
            count: 1,
        });
    app.world_mut().flush();
    step_app(&mut app, 1);
    assert_eq!(
        app.world()
            .get::<RadialMenuState>(radial)
            .expect("radial")
            .active_page,
        1
    );
    assert_eq!(
        app.world()
            .resource::<Messages<RadialMenuPageChanged>>()
            .len(),
        1
    );
}

#[test]
fn css_like_bg_api_interns_static_ramps_and_pauses_hidden_animated_shaders() {
    let mut app = App::new();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME_DT))
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .init_resource::<Assets<StyledContourMaterial>>()
        .add_plugins((MinimalPlugins, VutPlugin));

    let env = VutEnvironment::new();
    let root = app
        .world_mut()
        .spawn((Node::default(), Visibility::Visible))
        .id();

    let c0 = Color::srgb(0.10, 0.45, 0.90);
    let c1 = Color::srgb(0.05, 0.12, 0.28);
    let mut ramp_a = Entity::PLACEHOLDER;
    let mut ramp_b = Entity::PLACEHOLDER;
    let mut shader_card = Entity::PLACEHOLDER;
    let mut glass_ramp_card = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        ramp_a = vut! {
            Surface { bg: Bg::to_opaque(90.0, c0, 0.18..=0.96), corner_radius: 14.0, pad: 12.0 } [
                Heading("Static Ramp A")
            ]
        }
        .spawn(p, &env);
        ramp_b = vut! {
            Surface { bg: Bg::to_opaque(90.0, c0, 0.18..=0.96), corner_radius: 14.0, pad: 12.0 } [
                Heading("Static Ramp B")
            ]
        }
        .spawn(p, &env);
        shader_card = vut! {
            Panel { bg: Bg::aurora([c0, c1]).speed(1.2), corner_radius: 16.0, pad: 16.0 } [
                Heading("Aurora Shader")
            ]
        }
        .spawn(p, &env);
        glass_ramp_card = vut! {
            Surface { bg: Bg::glass(3).glass_to_opaque(0.0, 0.28..=0.94), pad: 12.0 } [
                Heading("Glass To Opaque")
            ]
        }
        .spawn(p, &env);
    });

    step_app(&mut app, SETTLE_FRAMES);

    // Identical static CSS opacity-ramp cards share 1 interned StyledContourMaterial handle.
    let id_a = app
        .world()
        .get::<MaterialNode<StyledContourMaterial>>(ramp_a)
        .expect("ramp_a mat")
        .0
        .id();
    let id_b = app
        .world()
        .get::<MaterialNode<StyledContourMaterial>>(ramp_b)
        .expect("ramp_b mat")
        .0
        .id();
    assert_eq!(id_a, id_b);

    // Glass ramp card carries GlassSurface with Linear opacity ramp.
    let glass_surf = app
        .world()
        .get::<GlassSurface>(glass_ramp_card)
        .expect("glass surface");
    assert_eq!(
        glass_surf.opacity_ramp,
        vut_core::GlassOpacityRamp::linear(0.0, 0.28, 0.94)
    );

    // Visible animated Aurora shader advances phase_secs cleanly.
    let phase_t0 = app
        .world()
        .get::<ContourSurface>(shader_card)
        .expect("shader contour")
        .phase_secs;
    step_app(&mut app, 6);
    let phase_t1 = app
        .world()
        .get::<ContourSurface>(shader_card)
        .expect("shader contour")
        .phase_secs;
    assert!(
        phase_t1 > phase_t0 + 0.05,
        "Visible Bg::aurora must advance shader phase ({phase_t0} -> {phase_t1})"
    );

    // Hiding the animated shader freezes phase_secs at 0 CPU/GPU cost.
    *app.world_mut()
        .get_mut::<Visibility>(shader_card)
        .expect("vis") = Visibility::Hidden;
    step_app(&mut app, 2);
    let phase_hidden_0 = app
        .world()
        .get::<ContourSurface>(shader_card)
        .expect("shader contour")
        .phase_secs;
    step_app(&mut app, 15);
    let phase_hidden_1 = app
        .world()
        .get::<ContourSurface>(shader_card)
        .expect("shader contour")
        .phase_secs;
    assert_eq!(
        phase_hidden_0.to_bits(),
        phase_hidden_1.to_bits(),
        "Hidden animated shader background must incur zero phase mutations"
    );
}
