//! 60 FPS animation fluidity and hardware Vulkan performance showcase scenes for `vut_showcase`.
//!
//! Covers three live 60 FPS video captures and matching zero-readback `--bench-frames` workloads:
//! - `video-animations` (`video_03_animations_and_springs.mp4`): 48 analytical spring/meter tiles,
//!   `Presence` spring cards, `AnimatedNumber` tabular counters, `Spinner`s, segmented `ResourceBar`
//!   damage trail, `ToastQueue`, and live OKLCH `ThemeBlender` cross-fades.
//! - `video-docking` (`video_04_docking_and_motion.mp4`): 60 FPS floating `SubWindow` drag over
//!   live `DockArea` drop-zone highlights, `SplitPane` live column reflow, window resize, and
//!   frosted-glass to flat `mobile_native_light`/`mobile_native_dark` theme transitions over 3D PBR.
//! - `video-hud` (`video_05_hud_combat_60fps.mp4`): orbiting `Camera3d` driving `CompassBar`,
//!   `MinimapFrame`, 3D-to-2D `WorldSpaceMarker`s, discrete-segment `ResourceBar` damage trails &
//!   shield recharge, `CooldownIcon` sweeps, `VirtualJoystick` thumb orbit, and `SubtitleBox`.

use std::time::Instant;

use bevy::prelude::*;
use vut::{
    AnimatedNumber, AppBar, GlassSurface, InkRole, Presence, RadiusRole, SpringTransform,
    SurfaceRole, ThemeBlenderRes, ThemedStyle, ToastHost, ToastQueue, ToastRequest, ToastSeverity,
    VutEnvironment, Widget,
    docking::{manager::DockAreaState, window::SubWindowState},
    widgets::{
        hud::{
            CompassBarState, CooldownIconState, MinimapFrameState, ResourceBar, ResourceBarState,
            ResourceBarTone, SubtitleEntry, SubtitleQueue,
        },
        mobile::Spinner,
        progress::{ProgressBar, ProgressBarState},
    },
};
use vut_core::{SpringSpec, TextRole, ThemeBlender, tokens::presets};

/// Target frame rate for the 60 FPS animation showcase videos.
pub const PERF_VIDEO_FPS: u32 = 60;
/// Total encoded frames per 60 FPS animation showcase video (`6.0 s`).
pub const PERF_VIDEO_FRAMES: u32 = 360;
/// Warmup frames skipped before wall-clock timing starts in `--bench-frames` mode.
pub const BENCH_WARMUP_FRAMES: u32 = 30;

const SPRING_GRID_COLS: usize = 8;
const SPRING_GRID_ROWS: usize = 6;
const SPRING_TILE_COUNT: usize = SPRING_GRID_COLS * SPRING_GRID_ROWS;
const PHASE_TWO_PI: f32 = core::f32::consts::TAU;
const ROW0_SETTLE_LIFT_PX: f32 = -4.0;
const POINTER_RADIUS_PX: f32 = 16.0;
const EMA_ALPHA: f64 = 0.12;
const MS_PER_SEC: f64 = 1_000.0;

/// Marker for one of the 48 animated spring tiles in `video-animations`.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfSpringTile {
    /// Grid column index (`0..8`).
    pub col: usize,
    /// Grid row index (`0..6`).
    pub row: usize,
}

/// Marker for a progress bar inside the 48-tile spring wave grid.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfTileProgress {
    /// Linear tile index (`0..48`).
    pub index: usize,
}

/// Marker for the animated `Presence` showcase card in `video-animations`.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfPresenceCard;

/// Marker for the live phase status text inside the top telemetry bar.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfPhaseText;

/// Marker for the live wall-clock frame-time telemetry text inside the top bar.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfTelemetryText;

/// Marker for the animated pointer indicator in `video-docking`.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfPointerDot;

/// Marker for the animated throughput `AnimatedNumber` readout.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfThroughputCounter;

/// Marker for the animated secondary load `AnimatedNumber` readout.
#[derive(Component, Debug, Clone, Copy)]
pub struct PerfSpringLoadCounter;

/// Wall-clock frame timer collecting real Vulkan + ECS timing statistics.
#[derive(Resource, Debug)]
pub struct PerfBenchmarkTracker {
    /// When `Some(n)`, benchmark `n` post-warmup frames with zero GPU readback.
    pub target_frames: Option<u32>,
    /// Scene mode label printed in the `[PERF]` summary line.
    pub mode_label: String,
    /// Timestamp recorded at the previous frame boundary.
    pub last_tick: Option<Instant>,
    /// Exponential moving average of wall-clock frame duration in milliseconds.
    pub ema_ms: f64,
    /// Collected post-warmup frame durations in milliseconds.
    pub samples_ms: Vec<f64>,
    /// Total frames ticked since startup (including warmup).
    pub ticks: u32,
}

impl PerfBenchmarkTracker {
    /// Creates a new tracker (`target_frames = None` for live video telemetry overlay).
    #[must_use]
    pub fn new(target_frames: Option<u32>, mode_label: impl Into<String>) -> Self {
        let cap = target_frames.map_or(0, |n| n as usize);
        Self {
            target_frames,
            mode_label: mode_label.into(),
            last_tick: None,
            ema_ms: 0.0,
            samples_ms: Vec::with_capacity(cap),
            ticks: 0,
        }
    }

    /// Records the elapsed wall-clock time since the previous frame and returns the latest ms.
    pub fn record_frame(&mut self) -> Option<f64> {
        let now = Instant::now();
        self.ticks = self.ticks.saturating_add(1);
        let prev = self.last_tick.replace(now)?;
        let dt_ms = prev.elapsed().as_secs_f64() * MS_PER_SEC;
        if self.ema_ms <= 0.0 {
            self.ema_ms = dt_ms;
        } else {
            self.ema_ms = self.ema_ms * (1.0 - EMA_ALPHA) + dt_ms * EMA_ALPHA;
        }
        if self.ticks > BENCH_WARMUP_FRAMES {
            self.samples_ms.push(dt_ms);
        }
        Some(dt_ms)
    }

    /// Returns `true` when benchmark mode has captured all requested post-warmup frames.
    #[must_use]
    pub fn is_bench_complete(&self) -> bool {
        self.target_frames
            .is_some_and(|goal| self.samples_ms.len() >= goal as usize)
    }

    /// Computes summary percentiles and prints a structured `[PERF]` report line.
    pub fn print_report(&self, ui_nodes: usize, animated_widgets: usize) {
        if self.samples_ms.is_empty() {
            return;
        }
        let mut sorted = self.samples_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let sum: f64 = sorted.iter().sum();
        let mean = sum / (n as f64);
        let min = sorted[0];
        let p50 = sorted[n / 2];
        let p95 = sorted[(n * 95 / 100).min(n - 1)];
        let p99 = sorted[(n * 99 / 100).min(n - 1)];
        let max = sorted[n - 1];
        let fps = if mean > 1e-6 { MS_PER_SEC / mean } else { 0.0 };
        let p95_fps = if p95 > 1e-6 { MS_PER_SEC / p95 } else { 0.0 };
        println!(
            "[PERF] mode={} frames={} ui_nodes={} animated={} min={min:.3}ms p50={p50:.3}ms mean={mean:.3}ms p95={p95:.3}ms p99={p99:.3}ms max={max:.3}ms avg_fps={fps:.1} p95_fps={p95_fps:.1}",
            self.mode_label, n, ui_nodes, animated_widgets,
        );
    }
}

/// Spawns the `video-animations` 60 FPS spring, meter, presence, and OKLCH blend stress scene.
pub fn spawn_animations_perf_scene(
    commands: &mut Commands,
    camera: Entity,
    toast_queue: &mut ToastQueue,
) {
    let env = VutEnvironment::default();
    toast_queue.push(
        ToastRequest::info(
            "anim_start",
            "60 FPS analytical springs — calm sequential motion",
        )
        .severity(ToastSeverity::Info),
    );

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(14.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|col| {
        spawn_perf_top_bar(
            col,
            "VUT 60 FPS Animation & Spring Stress Showcase",
            "48 Spring Tiles + Presence + Spinners + Damage Trail + OKLCH ThemeBlender",
        );

        col.spawn(Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            column_gap: Val::Px(12.0),
            ..default()
        })
        .with_children(|body| {
            spawn_spring_wave_grid(body, &env);
            spawn_motion_inspector_column(body, &env);
        });

        ToastHost::new().spawn(col, &env);
    });
}

fn spawn_perf_top_bar(parent: &mut ChildSpawnerCommands, title: &str, subtitle: &str) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                column_gap: Val::Px(12.0),
                ..default()
            },
            ThemedStyle::glass(3),
            GlassSurface::frosted(3),
        ))
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|left| {
                left.spawn((
                    Text::new(title),
                    ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                ));
                left.spawn((
                    Text::new(subtitle),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                    PerfPhaseText,
                ));
            });

            bar.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    min_width: Val::Px(280.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
            ))
            .with_children(|pill| {
                pill.spawn((
                    Text::new("60 Hz Vulkan | warming up..."),
                    ThemedStyle::text(TextRole::Code, InkRole::Accent),
                    PerfTelemetryText,
                ));
            });
        });
}

fn spawn_spring_wave_grid(parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.55,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
            ThemedStyle::glass(2),
            GlassSurface::frosted(2),
        ))
        .with_children(|panel| {
            panel
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new(format!(
                            "{SPRING_TILE_COUNT} Analytical Spring + Meter Matrix (Zero Allocation)"
                        )),
                        ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    ));
                    hdr.spawn((
                        Text::new("SpringSpec::SNAPPY"),
                        ThemedStyle::text(TextRole::Code, InkRole::Accent),
                    ));
                });

            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|rows| {
                    for row in 0..SPRING_GRID_ROWS {
                        rows.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            column_gap: Val::Px(8.0),
                            ..default()
                        })
                        .with_children(|r| {
                            for col in 0..SPRING_GRID_COLS {
                                let idx = row * SPRING_GRID_COLS + col;
                                spawn_single_spring_tile(r, env, col, row, idx);
                            }
                        });
                    }
                });
        });
}

fn spawn_single_spring_tile(
    parent: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    col: usize,
    row: usize,
    idx: usize,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(7.0)),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(vut::BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            SpringTransform::settled(SpringSpec::SNAPPY),
            PerfSpringTile { col, row },
        ))
        .with_children(|tile| {
            tile.spawn((
                Text::new(format!("S{:02}", idx + 1)),
                ThemedStyle::text(TextRole::Code, InkRole::OnSurfaceMuted),
            ));
            let bar = ProgressBar::new(0.45).bar_height(6.0).spawn(tile, env);
            tile.commands()
                .entity(bar)
                .insert(PerfTileProgress { index: idx });
        });
}

fn spawn_motion_inspector_column(parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            height: Val::Percent(100.0),
            row_gap: Val::Px(10.0),
            ..default()
        })
        .with_children(|right| {
            spawn_counters_and_spinners_card(right, env);
            spawn_resource_and_presence_card(right, env);
        });
}

fn spawn_counters_and_spinners_card(parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
            ThemedStyle::glass(2),
            GlassSurface::frosted(2),
        ))
        .with_children(|card| {
            card.spawn((
                Text::new("Tabular AnimatedNumber & Indeterminate Loaders"),
                ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
            ));

            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|row| {
                let mut ops = AnimatedNumber::new(1240.0);
                ops.suffix = String::from(" ops/s");
                row.spawn((
                    Node {
                        min_width: Val::Px(150.0),
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Container),
                        radius: Some(RadiusRole::Md),
                        force_borderless: true,
                        ..default()
                    },
                ))
                .with_children(|box_n| {
                    box_n.spawn((
                        Text::new("1240 ops/s"),
                        ThemedStyle::text(TextRole::Title, InkRole::Accent),
                        ops,
                        PerfThroughputCounter,
                    ));
                });

                let mut load = AnimatedNumber::new(24.0);
                load.suffix = String::from("%");
                load.decimals = 1;
                row.spawn((
                    Node {
                        min_width: Val::Px(96.0),
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Container),
                        radius: Some(RadiusRole::Md),
                        force_borderless: true,
                        ..default()
                    },
                ))
                .with_children(|box_n| {
                    box_n.spawn((
                        Text::new("24.0%"),
                        ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                        load,
                        PerfSpringLoadCounter,
                    ));
                });

                Spinner::circular().label("GPU Sync").spawn(row, env);
            });

            Spinner::linear().label("Pipeline Stream").spawn(card, env);
        });
}

fn spawn_resource_and_presence_card(parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::all(Val::Px(14.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
            ThemedStyle::glass(2),
            GlassSurface::frosted(2),
        ))
        .with_children(|card| {
            card.spawn((
                Text::new("Segmented Damage Trail + Presence Spring Modal"),
                ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
            ));

            ResourceBar::new("Reactor Integrity", 96.0, 100.0)
                .tone(ResourceBarTone::Health)
                .segments(5)
                .shield(0.42)
                .initial_trail(0.96)
                .spawn(card, env);

            ResourceBar::new("Thermal Headroom", 82.0, 100.0)
                .tone(ResourceBarTone::Energy)
                .spawn(card, env);

            card.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(12.0)),
                    row_gap: Val::Px(4.0),
                    margin: UiRect::top(Val::Px(6.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::PrimarySoft),
                    border: Some(vut::BorderRole::Primary),
                    radius: Some(RadiusRole::Md),
                    ..default()
                },
                Presence::modal(true),
                PerfPresenceCard,
            ))
            .with_children(|pop| {
                pop.spawn((
                    Text::new("Presence::modal Velocity-Preserving Spring"),
                    ThemedStyle::text(TextRole::Label, InkRole::OnPrimarySoft),
                ));
                pop.spawn((
                    Text::new("Smooth enter/exit + scale + SubtreeOpacity fade at 60 FPS."),
                    ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                ));
            });

            let bar_ent = AppBar::new("Perceptual Theme Blend")
                .subtitle("Smooth token transitions with FLIP sibling glide")
                .frosted(false)
                .spawn(card, env);
            card.commands()
                .entity(bar_ent)
                .insert(vut::FlipLayout::new());
            let sk_ent = vut::Skeleton::line(Val::Percent(100.0)).spawn(card, env);
            card.commands()
                .entity(sk_ent)
                .insert(vut::FlipLayout::new());
        });
}

/// Screen anchor placement for the live telemetry pill overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfOverlayAnchor {
    /// Bottom-right corner (clear of docking panels).
    BottomRight,
    /// Top-left corner in clear sky (clear of bottom-left vitals & top-center compass).
    TopLeft,
}

/// Spawns a compact live telemetry pill and animated cursor dot over an existing scene
/// (used by `video-docking` and `video-hud` without altering static golden scenes).
pub fn spawn_perf_overlay_hud(
    commands: &mut Commands,
    camera: Entity,
    with_pointer: bool,
    anchor: PerfOverlayAnchor,
) {
    let overlay = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiTargetCamera(camera),
            ZIndex(200),
            Pickable::IGNORE,
        ))
        .id();

    commands.entity(overlay).with_children(|layer| {
        let pill_holder_node = match anchor {
            PerfOverlayAnchor::BottomRight => Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(10.0),
                right: Val::Px(14.0),
                ..default()
            },
            PerfOverlayAnchor::TopLeft => Node {
                position_type: PositionType::Absolute,
                top: Val::Px(18.0),
                left: Val::Px(24.0),
                ..default()
            },
        };
        layer
            .spawn((pill_holder_node, Pickable::IGNORE))
            .with_children(|holder| {
                holder
                    .spawn((
                        Node {
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                            ..default()
                        },
                        ThemedStyle {
                            surface: Some(SurfaceRole::ContainerHigh),
                            radius: Some(RadiusRole::Full),
                            force_borderless: true,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|pill| {
                        pill.spawn((
                            Text::new("60 FPS Vulkan"),
                            ThemedStyle::text(TextRole::Code, InkRole::Accent),
                            PerfTelemetryText,
                            Pickable::IGNORE,
                        ));
                    });
            });

        if with_pointer {
            layer.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-80.0),
                    top: Val::Px(-80.0),
                    width: Val::Px(POINTER_RADIUS_PX * 2.0),
                    height: Val::Px(POINTER_RADIUS_PX * 2.0),
                    border: UiRect::all(Val::Px(2.5)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.24, 0.78, 0.98, 0.28)),
                BorderColor::all(Color::srgba(0.38, 0.88, 1.0, 0.95)),
                PerfPointerDot,
                Pickable::IGNORE,
            ));
        }
    });
}

type PerfWindowsQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut SubWindowState),
    (Without<DockAreaState>, Without<PerfPointerDot>),
>;

type PerfDocksQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        Option<&'static vut::persistence::StateKey>,
    ),
    (
        With<DockAreaState>,
        Without<SubWindowState>,
        Without<PerfPointerDot>,
    ),
>;

type PerfPointerQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<PerfPointerDot>,
        Without<SubWindowState>,
        Without<DockAreaState>,
    ),
>;

type PerfCapacitorTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<crate::mobile_and_hud_scenes::HudCapacitorReadout>,
        Without<PerfTelemetryText>,
        Without<PerfPhaseText>,
    ),
>;
type PerfPhaseTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<PerfPhaseText>,
        Without<PerfTelemetryText>,
        Without<crate::mobile_and_hud_scenes::HudCapacitorReadout>,
    ),
>;
type PerfTelemetryTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<PerfTelemetryText>,
        Without<PerfPhaseText>,
        Without<crate::mobile_and_hud_scenes::HudCapacitorReadout>,
    ),
>;

/// System parameter bundle driving the 60 FPS animation/docking/HUD showcases.
#[derive(bevy::ecs::system::SystemParam)]
pub struct PerfVideoDriver<'w, 's> {
    /// Theme cross-fader.
    pub blender: ResMut<'w, ThemeBlenderRes>,
    /// Toast queue for animation alerts.
    pub toast_queue: ResMut<'w, ToastQueue>,
    /// Subtitle queue for HUD dialogue.
    pub subtitle_queue: ResMut<'w, SubtitleQueue>,
    /// 48 spring wave tiles.
    pub tiles: Query<'w, 's, (&'static PerfSpringTile, &'static mut SpringTransform)>,
    /// 48 tile progress bars.
    pub tile_bars: Query<'w, 's, (&'static PerfTileProgress, &'static mut ProgressBarState)>,
    /// Presence modal card.
    pub presence_cards: Query<'w, 's, &'static mut Presence, With<PerfPresenceCard>>,
    /// Animated numeric counters.
    pub counters: Query<
        'w,
        's,
        (
            Option<&'static PerfThroughputCounter>,
            Option<&'static PerfSpringLoadCounter>,
            &'static mut AnimatedNumber,
        ),
    >,
    /// Resource bars (vitals & damage trails).
    pub resource_bars: Query<'w, 's, &'static mut ResourceBarState>,
    /// Compass bar.
    pub compass: Query<'w, 's, &'static mut CompassBarState>,
    /// Minimap frame.
    pub minimap: Query<'w, 's, &'static mut MinimapFrameState>,
    /// Ability cooldown slots.
    pub cooldowns: Query<'w, 's, &'static mut CooldownIconState>,
    /// Concentric HUD capacitor arc gauges.
    pub arc_gauges: Query<'w, 's, &'static mut vut::ArcGaugeState>,
    /// Live percentage readout centered inside the HUD capacitor `ArcGauge`.
    pub capacitor_text: PerfCapacitorTextQuery<'w, 's>,
    /// Floating & docked sub-windows.
    pub windows: PerfWindowsQuery<'w, 's>,
    /// Dock areas inside `SplitPane`.
    pub docks: PerfDocksQuery<'w, 's>,
    /// Animated pointer dot.
    pub pointer: PerfPointerQuery<'w, 's>,
    /// 3D camera transform.
    pub cam3d: Query<'w, 's, &'static mut Transform, With<Camera3d>>,
    /// Live phase text.
    pub phase_text: PerfPhaseTextQuery<'w, 's>,
    /// Live telemetry pill text.
    pub telemetry_text: PerfTelemetryTextQuery<'w, 's>,
}

/// Updates the telemetry overlay text with smoothed frame time and effective FPS.
pub fn update_telemetry_label(
    driver: &mut PerfVideoDriver<'_, '_>,
    tracker: &PerfBenchmarkTracker,
    frame_idx: u32,
) {
    let ema = tracker.ema_ms;
    let fps = if ema > 1e-4 { MS_PER_SEC / ema } else { 0.0 };
    let msg = if tracker.target_frames.is_some() {
        format!("Vulkan: {ema:.2} ms ({fps:.0} FPS)")
    } else {
        format!("60Hz MP4 | f{frame_idx:03}/360 | {ema:.1}ms w/x264")
    };
    for mut txt in &mut driver.telemetry_text {
        txt.0.clone_from(&msg);
    }
}

/// Advances one 60 FPS frame of `video-animations` with calm, sequential, one-focus-at-a-time UI motion.
pub fn step_video_animations(frame: u32, driver: &mut PerfVideoDriver<'_, '_>) {
    let cycle = frame.min(PERF_VIDEO_FRAMES + 40);

    // Keep a single calm, steady dark studio surface (zero background rainbow cycling).
    if frame == 0 {
        driver.blender.0 =
            ThemeBlender::two_way(presets::frosted_dark(), presets::frosted_dark(), 0.0);
        driver.blender.0.enabled = false;

        // Seed calm resting progress levels across tiles and hide the Presence card until Beat 3.
        for (bar, mut state) in &mut driver.tile_bars {
            let seeded = 0.24 + ((bar.index % 7) as f32) * 0.08;
            state.value = seeded.clamp(0.18, 0.82);
        }
        for mut pr in &mut driver.presence_cards {
            pr.visible = false;
        }
        for mut bar in &mut driver.resource_bars {
            if bar.label == "Reactor Integrity" {
                bar.set_value(92.0);
                bar.set_shield_fraction(0.32);
            } else {
                bar.set_value(64.0);
            }
        }
    }

    // Beat 1 (frames 12..105): Subtle staggered settle on ONLY the top row (row 0, -4 px -> 0 px, zero scale bounce),
    // while rows 1..5 and the right inspector remain 100% still.
    for (tile, mut spring) in &mut driver.tiles {
        let target_y = if tile.row == 0 {
            let start_f = 12 + (tile.col as u32) * 5;
            if cycle >= start_f && cycle < start_f + 22 {
                ROW0_SETTLE_LIFT_PX
            } else {
                0.0
            }
        } else {
            0.0
        };
        spring.retarget_offset(Vec2::new(0.0, target_y));
        spring.retarget_scale(1.0);
    }

    // Beat 2 (frames 125..225): Left grid stays completely still while tabular counters and Reactor Integrity
    // smoothly transition once and settle.
    if cycle == 125 {
        for (is_ops, is_load, mut num) in &mut driver.counters {
            if is_ops.is_some() {
                num.set_target(2420.0);
            } else if is_load.is_some() {
                num.set_target(48.5);
            }
        }
        for mut bar in &mut driver.resource_bars {
            if bar.label == "Reactor Integrity" {
                bar.set_value(68.0);
                bar.set_shield_fraction(0.18);
            }
        }
    }

    // Beat 3 (frames 240..360): Counters & grid stay completely still while Presence card springs open once.
    if cycle == 240 {
        for mut pr in &mut driver.presence_cards {
            pr.visible = true;
        }
    } else if cycle == 290 {
        driver.toast_queue.push(
            ToastRequest::info(
                "presence_settled",
                "Critically damped spring settled at 60 FPS",
            )
            .severity(ToastSeverity::Success),
        );
    }

    let phase_msg = match cycle {
        0..=119 => "Step 1/3: Subtle Staggered Row Settle (Surrounding UI Stationary)",
        120..=234 => "Step 2/3: Tabular Counter & Segmented Meter Transition",
        _ => "Step 3/3: Critically Damped Presence Card Entrance",
    };
    for mut txt in &mut driver.phase_text {
        if txt.0 != phase_msg {
            txt.0 = String::from(phase_msg);
        }
    }
}

/// Advances one 60 FPS frame of `video-docking` (floating window drag, dock highlight, split reflow, theme swap).
pub fn step_video_docking(frame: u32, driver: &mut PerfVideoDriver<'_, '_>) {
    let cycle = frame.min(PERF_VIDEO_FRAMES + 40);
    let t = (cycle as f32) / (PERF_VIDEO_FPS as f32);

    // Gentle 3D camera orbit behind the glass workspace.
    if let Ok(mut cam) = driver.cam3d.single_mut() {
        let angle = (t * 0.35).sin() * 0.28;
        let radius = 8.8_f32;
        cam.translation = Vec3::new(
            angle.sin() * radius,
            2.8 + (t * 0.7).sin() * 0.25,
            angle.cos() * radius,
        );
        cam.look_at(Vec3::new(0.0, 1.0, -2.5), Vec3::Y);
    }

    // Phase 1 (0..135): Drag floating SubWindow over left dock, then right dock, then center.
    let (float_x, float_y, float_w, is_dragging, cursor_pos) = match cycle {
        0..=135 => {
            let k = cycle as f32 / 135.0;
            let x = if k < 0.35 {
                let u = smoothstep(k / 0.35);
                lerp(445.0, 62.0, u)
            } else if k < 0.72 {
                let u = smoothstep((k - 0.35) / 0.37);
                lerp(62.0, 820.0, u)
            } else {
                let u = smoothstep((k - 0.72) / 0.28);
                lerp(820.0, 445.0, u)
            };
            let y = 435.0 - (k * PHASE_TWO_PI).sin().abs() * 175.0;
            (x, y, 370.0, true, Some(Vec2::new(x + 165.0, y + 18.0)))
        }
        136..=255 => {
            // Phase 2: Resize SplitPane docks dynamically while floating window rests centered.
            let k = (cycle - 136) as f32 / 119.0;
            let wave = (k * PHASE_TWO_PI).sin();
            let left_w = 250.0 + wave * 68.0;
            (
                445.0 + wave * 28.0,
                420.0,
                370.0,
                false,
                Some(Vec2::new(left_w + 18.0, 360.0)),
            )
        }
        _ => {
            // Phase 3: Resize floating SubWindow width while hot-swapping themes (Glass <-> Flat Mobile).
            let k = (cycle - 256) as f32 / 104.0;
            let w = 370.0 + (k * PHASE_TWO_PI).sin() * 75.0;
            let x = 445.0 - (w - 370.0) * 0.5;
            (x, 420.0, w, false, Some(Vec2::new(x + w - 4.0, 560.0)))
        }
    };

    for (mut node, mut st) in &mut driver.windows {
        if node.position_type == PositionType::Absolute {
            node.left = Val::Px(float_x);
            node.top = Val::Px(float_y);
            node.width = Val::Px(float_w);
            st.is_dragging = is_dragging;
        }
    }

    // Animate SplitPane dock widths smoothly during Phase 2.
    if (136..=255).contains(&cycle) {
        let k = (cycle - 136) as f32 / 119.0;
        let wave = (k * PHASE_TWO_PI).sin();
        let left_w = 250.0 + wave * 68.0;
        let right_w = 310.0 - wave * 56.0;
        for (mut node, key_opt) in &mut driver.docks {
            match key_opt.map(|k| k.0.as_str()) {
                Some("dock_left") => node.width = Val::Px(left_w),
                Some("dock_right") => node.width = Val::Px(right_w),
                _ => {}
            }
        }
    }

    // Smoothly cross-fade themes via OKLCH ThemeBlender in Phase 3 (zero single-frame flash!).
    if (262..=292).contains(&cycle) {
        let u = smoothstep((cycle - 262) as f32 / 30.0);
        driver.blender.0 =
            ThemeBlender::two_way(presets::frosted_dark(), presets::editorial_light(), u);
    } else if (302..=330).contains(&cycle) {
        let u = smoothstep((cycle - 302) as f32 / 28.0);
        driver.blender.0 =
            ThemeBlender::two_way(presets::editorial_light(), presets::obsidian_dark(), u);
    } else if (336..=364).contains(&cycle) {
        let u = smoothstep(((cycle - 336) as f32 / 28.0).clamp(0.0, 1.0));
        driver.blender.0 =
            ThemeBlender::two_way(presets::obsidian_dark(), presets::frosted_dark(), u);
    }

    for mut ptr in &mut driver.pointer {
        if let Some(p) = cursor_pos {
            ptr.left = Val::Px(p.x - POINTER_RADIUS_PX);
            ptr.top = Val::Px(p.y - POINTER_RADIUS_PX);
        } else {
            ptr.left = Val::Px(-80.0);
            ptr.top = Val::Px(-80.0);
        }
    }
}

/// Advances one 60 FPS frame of `video-hud` (live 3D orbit + compass + world markers + damage trail + cooldowns).
pub fn step_video_hud(frame: u32, driver: &mut PerfVideoDriver<'_, '_>) {
    let cycle = frame.min(PERF_VIDEO_FRAMES + 40);
    let t = (cycle as f32) / (PERF_VIDEO_FPS as f32);

    // Smooth camera orbit driving WorldSpaceMarkers, CompassBar, and MinimapFrame heading in lockstep.
    let heading_deg = (34.0 + t * 52.0).rem_euclid(360.0);
    if let Ok(mut cam) = driver.cam3d.single_mut() {
        let yaw = (t * 0.65).sin() * 0.58;
        let radius = 8.6_f32;
        cam.translation = Vec3::new(
            yaw.sin() * radius,
            2.7 + (t * 0.9).sin() * 0.35,
            yaw.cos() * radius,
        );
        cam.look_at(Vec3::new(0.0, 1.1, -2.5), Vec3::Y);
    }

    for mut comp in &mut driver.compass {
        comp.heading_deg = heading_deg;
    }
    for mut mm in &mut driver.minimap {
        mm.heading_deg = heading_deg;
    }

    // Combat damage bursts + nano-repair recovery on segmented Hull bar.
    for mut bar in &mut driver.resource_bars {
        if bar.tone == vut::ResourceBarTone::Health {
            match cycle {
                35 => {
                    bar.set_value(54.0);
                    bar.set_shield_fraction(0.20);
                }
                115 => {
                    bar.set_value(28.0);
                    bar.set_shield_fraction(0.0);
                }
                215 => {
                    bar.set_value(16.0);
                    bar.set_shield_fraction(0.0);
                }
                275 => {
                    bar.set_value(84.0);
                    bar.set_shield_fraction(0.45);
                }
                _ => {}
            }
        } else {
            let energy = 45.0 + 48.0 * (t * PHASE_TWO_PI * 0.55).cos();
            bar.set_value(energy);
        }
    }

    // Trigger ability cooldowns mid-fight so countdown sweeps & ready flashes animate cleanly.
    if cycle == 60 || cycle == 240 {
        for mut cd in &mut driver.cooldowns {
            if cd.ability_id == "pulse" {
                cd.cooldown.trigger();
            }
        }
    }

    // Smooth capacitor charge pulse on weapon ArcGauge + synced numeric readout.
    let capacitor_pct = 68.0 + 26.0 * (t * PHASE_TWO_PI * 0.45).cos();
    for mut gauge in &mut driver.arc_gauges {
        gauge.value = capacitor_pct;
        let shown = format!("{:.0}%", gauge.display_value.clamp(0.0, 100.0));
        for mut txt in &mut driver.capacitor_text {
            if txt.as_ref().0 != shown {
                txt.0.clone_from(&shown);
            }
        }
    }

    match cycle {
        95 => {
            driver.subtitle_queue.push(SubtitleEntry::new(
                "TACTICAL AI",
                "Hull breach — sector 4 impact.",
                2.6,
            ));
        }
        255 => {
            driver.subtitle_queue.push(SubtitleEntry::new(
                "SOLAR PULSE",
                "Nano-repair online — shields restoring.",
                2.8,
            ));
        }
        _ => {}
    }
}

fn smoothstep(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
