//! First-class W3C SVG, Animated Vector Graphics (SMIL, Lottie, timelines), and everyday
//! non-retro theme showcase (`16_svg_and_vectors.png` & `video_07_svg_and_vectors.mp4`).

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    AnimatedVectorView, BodyText, ButtonShape, Column, HasModifier, Heading, InkRole, RadialItem,
    RadialMenu, RadialPage, Row, Signal, SignalCommandsExt, Surface, Svg, SvgIcon, UiButton,
    VutCommandsExt, VutEnvironment, Widget, vector_animations, vector_icons,
};

/// Multi-layer W3C SVG analytics sparkline card with `<linearGradient>`, `<clipPath>`, and dashed grid.
const ANALYTICS_CHART_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 148">
  <title>Weekly throughput</title>
  <defs>
    <linearGradient id="area_fill" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#2563eb" stop-opacity="0.30"/>
      <stop offset="100%" stop-color="#2563eb" stop-opacity="0.01"/>
    </linearGradient>
    <clipPath id="plot_clip">
      <rect x="8" y="8" width="344" height="132" rx="10"/>
    </clipPath>
  </defs>
  <g clip-path="url(#plot_clip)">
    <line x1="12" y1="38" x2="348" y2="38" stroke="currentColor" stroke-opacity="0.10" stroke-dasharray="4 4"/>
    <line x1="12" y1="74" x2="348" y2="74" stroke="currentColor" stroke-opacity="0.10" stroke-dasharray="4 4"/>
    <line x1="12" y1="110" x2="348" y2="110" stroke="currentColor" stroke-opacity="0.10" stroke-dasharray="4 4"/>
    <path d="M12 114 C56 108, 76 78, 118 82 C160 86, 186 48, 228 52 C270 56, 302 26, 348 22 L348 140 L12 140 Z" fill="url(#area_fill)"/>
    <path d="M12 114 C56 108, 76 78, 118 82 C160 86, 186 48, 228 52 C270 56, 302 26, 348 22" fill="none" stroke="#2563eb" stroke-width="2.8" stroke-linecap="round"/>
    <circle cx="118" cy="82" r="4.2" fill="#ffffff" stroke="#2563eb" stroke-width="2.4"/>
    <circle cx="228" cy="52" r="4.2" fill="#ffffff" stroke="#2563eb" stroke-width="2.4"/>
    <circle cx="348" cy="22" r="4.8" fill="#2563eb"/>
  </g>
</svg>"##;

/// Multi-layer W3C SVG weather illustration using `<radialGradient>`, `<linearGradient>`, and `<feGaussianBlur>`.
const DAYLIGHT_WEATHER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 92">
  <title>Partly sunny</title>
  <defs>
    <radialGradient id="sun_grad" cx="50%" cy="50%" r="50%">
      <stop offset="0%" stop-color="#fde047"/>
      <stop offset="100%" stop-color="#f59e0b"/>
    </radialGradient>
    <linearGradient id="cloud_grad" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#ffffff"/>
      <stop offset="100%" stop-color="#e2e8f0"/>
    </linearGradient>
    <filter id="sun_glow" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="3.5"/>
    </filter>
  </defs>
  <circle cx="74" cy="34" r="20" fill="#fbbf24" fill-opacity="0.38" filter="url(#sun_glow)"/>
  <circle cx="74" cy="34" r="16" fill="url(#sun_grad)"/>
  <path d="M30 74 H84 C93 74 100 67 100 58 C100 50 94 43 86 42 C83 31 73 24 61 24 C47 24 36 34 35 48 C26 49 20 55 20 62 C20 69 25 74 30 74 Z" fill="url(#cloud_grad)" stroke="#cbd5e1" stroke-width="1.4"/>
</svg>"##;

/// W3C SMIL animated compass needle using `<animateTransform type="rotate">`.
const SMIL_COMPASS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
  <title>Live compass</title>
  <circle cx="24" cy="24" r="20" fill="none" stroke="currentColor" stroke-width="2" stroke-opacity="0.22"/>
  <path d="M24 6V10M24 38V42M6 24H10M38 24H42" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-opacity="0.45"/>
  <g>
    <polygon points="24,11 28,24 24,22 20,24" fill="#ef4444"/>
    <polygon points="24,37 28,24 24,26 20,24" fill="currentColor" fill-opacity="0.55"/>
    <animateTransform attributeName="transform" type="rotate" values="-18 24 24; 26 24 24; -18 24 24" keyTimes="0; 0.5; 1" calcMode="spline" keySplines="0.4 0 0.2 1; 0.4 0 0.2 1" dur="2.4s" repeatCount="indefinite"/>
  </g>
  <circle cx="24" cy="24" r="2.4" fill="currentColor"/>
</svg>"##;

/// Bodymovin / Lottie JSON sweeping progress ring animation.
const LOTTIE_SWEEP_JSON: &str = r#"{
  "v": "5.7.4",
  "fr": 60,
  "ip": 0,
  "op": 90,
  "w": 64,
  "h": 64,
  "nm": "LottieSweep",
  "layers": [{
    "ty": 4,
    "ks": {
      "o": {"a": 0, "k": 100},
      "r": {"a": 1, "k": [{"t": 0, "s": [0]}, {"t": 90, "s": [360]}]},
      "p": {"a": 0, "k": [32, 32]},
      "a": {"a": 0, "k": [32, 32]},
      "s": {"a": 0, "k": [100, 100]}
    },
    "shapes": [{
      "ty": "gr",
      "it": [
        {"ty": "el", "p": {"a": 0, "k": [32, 32]}, "s": {"a": 0, "k": [48, 48]}},
        {"ty": "st", "c": {"a": 0, "k": [0.08, 0.58, 0.52, 1]}, "o": {"a": 0, "k": 100}, "w": {"a": 0, "k": 5.2}, "lc": 2, "lj": 2},
        {"ty": "tm",
         "s": {"a": 0, "k": 0},
         "e": {"a": 1, "k": [{"t": 0, "s": [24]}, {"t": 45, "s": [76]}, {"t": 90, "s": [24]}]},
         "o": {"a": 0, "k": 0}},
        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}}
      ]
    }]
  }]
}"#;

/// Reactive driver handles for `--mode video-vectors`.
#[derive(Resource, Default, Debug)]
pub struct VectorVideoActors {
    pub toggle_sig: Option<Entity>,
    pub progress_sig: Option<Entity>,
    pub wheel_entity: Option<Entity>,
}

fn spawn_anim_tile(
    parent: &mut ChildSpawnerCommands<'_>,
    env: &VutEnvironment,
    label: &'static str,
    view: AnimatedVectorView,
) {
    Column::center()
        .w(Val::Px(96.0))
        .row_gap(Val::Px(8.0))
        .pad(10.0)
        .children((view, BodyText::caption(label).ink(InkRole::OnSurfaceMuted)))
        .spawn(parent, env);
}

/// Spawns the clean `editorial_light` + `warm_daylight` + `obsidian_dark` SVG & Animated Vector showcase.
pub fn spawn_svg_and_vectors_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let toggle_sig = commands.spawn(Signal::new(false)).id();
    let progress_sig = commands.spawn(Signal::new(0.72_f32)).id();
    let mut wheel_entity = None;

    let root = commands.spawn_ui(camera, Column::new().fill().pad(24.0).row_gap(18.0));

    commands.entity(root).with_children(|page| {
        // Clean editorial header bar with gliding theme SegmentedControl
        Surface::card(1)
            .fill_width()
            .padding(UiRect::axes(Val::Px(22.0), Val::Px(12.0)))
            .children((Row::between().fill_width().align_center().children((
                Heading::title("Vector Graphics & Everyday Themes"),
                vut::SegmentedControl::new(&["Editorial Light", "Warm Daylight", "Obsidian Dark"])
                    .initial(0)
                    .w(410.0),
            )),))
            .spawn(page, &env);

        // 3-column calm modern layout
        page.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(18.0),
            align_items: AlignItems::Stretch,
            ..default()
        })
        .with_children(|cols| {
            // Column 1: Rich W3C SVGs (gradients, clips, filters) + warm_daylight weather card
            cols.spawn(Node {
                width: Val::Px(432.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(16.0),
                ..default()
            })
            .with_children(|c1| {
                Surface::card(2)
                    .fill_width()
                    .pad(20.0)
                    .row_gap(Val::Px(12.0))
                    .children((
                        Row::between().fill_width().children((
                            Heading::title("Throughput"),
                            BodyText::caption("+18.4%").ink(InkRole::Accent),
                        )),
                        Svg::parse(ANALYTICS_CHART_SVG).px_size(390.0, 152.0),
                    ))
                    .spawn(c1, &env);

                // Warm Daylight scoped card
                Surface::card(2)
                    .theme_scope("warm_daylight")
                    .fill_width()
                    .pad(20.0)
                    .row_gap(Val::Px(10.0))
                    .children((Row::between().fill_width().children((
                        Column::new().row_gap(Val::Px(4.0)).children((
                            Heading::title("Zurich"),
                            BodyText::muted("22 °C · Partly sunny"),
                            BodyText::caption("Warm Daylight preset").ink(InkRole::OnSurfaceMuted),
                        )),
                        Svg::parse(DAYLIGHT_WEATHER_SVG).px_size(120.0, 92.0),
                    )),))
                    .spawn(c1, &env);

                // Scoped Obsidian Dark icon & animated-vector bar (proves live `currentColor` swap)
                Surface::card(2)
                    .theme_scope("obsidian_dark")
                    .fill_width()
                    .pad(20.0)
                    .row_gap(Val::Px(16.0))
                    .children((
                        Row::between().fill_width().children((
                            Heading::title("Obsidian Dark"),
                            AnimatedVectorView::new(vector_animations::audio_equalizer())
                                .square(24.0)
                                .ink(InkRole::Accent),
                        )),
                        Row::between().fill_width().children((
                            SvgIcon::new(vector_icons::COMPASS, 24.0),
                            SvgIcon::new(vector_icons::LAYERS, 24.0),
                            SvgIcon::new(vector_icons::SLIDERS, 24.0),
                            SvgIcon::new(vector_icons::SEARCH, 24.0),
                            SvgIcon::new(vector_icons::SHIELD, 24.0),
                            SvgIcon::new(vector_icons::FOLDER, 24.0),
                            SvgIcon::new(vector_icons::BELL, 24.0),
                            SvgIcon::new(vector_icons::BOLT, 24.0),
                        )),
                        Row::center().col_gap(Val::Px(10.0)).children((
                            UiButton::solid("Sync").shape(ButtonShape::Pill),
                            UiButton::outline("Inspect").shape(ButtonShape::Pill),
                        )),
                    ))
                    .spawn(c1, &env);
            });

            // Column 2: Clean everyday Editorial Light pie-wedge RadialMenu with SVG icons
            Surface::card(2)
                .flex_grow(1.0)
                .pad(22.0)
                .row_gap(Val::Px(12.0))
                .align_center()
                .children((Row::between().fill_width().children((
                    Heading::title("Studio Wheel"),
                    BodyText::caption("Light theme").ink(InkRole::OnSurfaceMuted),
                )),))
                .spawn(cols, &env);

            // Column 3: Animated Vector Graphics gallery (timelines, morph, trim, SMIL, Lottie)
            let c3 = Surface::card(2)
                .w(Val::Px(432.0))
                .pad(22.0)
                .row_gap(Val::Px(16.0))
                .spawn(cols, &env);
            cols.commands().entity(c3).with_children(|panel| {
                Heading::title("Animated Vectors").spawn(panel, &env);

                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|r1| {
                        let mut chk = vector_animations::checkmark_draw();
                        chk.playback = vut::VectorPlayback::Loop;
                        chk.duration_secs = 1.2;
                        spawn_anim_tile(
                            r1,
                            &env,
                            "Trim Draw",
                            AnimatedVectorView::new(chk)
                                .square(42.0)
                                .ink(InkRole::Success),
                        );
                        spawn_anim_tile(
                            r1,
                            &env,
                            "Spinner",
                            AnimatedVectorView::new(vector_animations::spinner_arc())
                                .square(42.0)
                                .ink(InkRole::Accent),
                        );
                        spawn_anim_tile(
                            r1,
                            &env,
                            "Play / Pause",
                            AnimatedVectorView::new(vector_animations::play_pause_morph())
                                .square(42.0)
                                .bind_toggle(toggle_sig),
                        );
                        spawn_anim_tile(
                            r1,
                            &env,
                            "Menu / Close",
                            AnimatedVectorView::new(vector_animations::menu_close_morph())
                                .square(42.0)
                                .bind_toggle(toggle_sig),
                        );
                    });

                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|r2| {
                        spawn_anim_tile(
                            r2,
                            &env,
                            "Progress",
                            AnimatedVectorView::new(vector_animations::progress_ring())
                                .square(42.0)
                                .ink(InkRole::Accent)
                                .bind_progress(progress_sig),
                        );
                        spawn_anim_tile(
                            r2,
                            &env,
                            "Equalizer",
                            AnimatedVectorView::new(vector_animations::audio_equalizer())
                                .square(42.0),
                        );
                        match AnimatedVectorView::try_from_svg(SMIL_COMPASS_SVG) {
                            Ok(smil) => spawn_anim_tile(r2, &env, "SMIL", smil.square(44.0)),
                            Err(err) => {
                                tracing::warn!("Failed to parse showcase SMIL compass SVG: {err}");
                            }
                        }
                        match AnimatedVectorView::try_from_lottie_json(LOTTIE_SWEEP_JSON) {
                            Ok(lottie) => spawn_anim_tile(r2, &env, "Lottie", lottie.square(44.0)),
                            Err(err) => {
                                tracing::warn!(
                                    "Failed to parse showcase Lottie sweep animation: {err}"
                                );
                            }
                        }
                    });

                // Clean monochrome SVG icon + pure-GPU zero-raster `sync_arrows` strip
                Heading::new("Monochrome & GPU Icons").spawn(panel, &env);
                Row::between()
                    .fill_width()
                    .align_center()
                    .children((
                        AnimatedVectorView::new(vector_animations::sync_arrows())
                            .square(22.0)
                            .ink(InkRole::Accent),
                        SvgIcon::new(vector_icons::CHECK, 22.0),
                        SvgIcon::new(vector_icons::SEARCH, 22.0),
                        SvgIcon::new(vector_icons::SLIDERS, 22.0),
                        SvgIcon::new(vector_icons::LAYERS, 22.0),
                        SvgIcon::new(vector_icons::COMPASS, 22.0),
                        SvgIcon::new(vector_icons::SHIELD, 22.0),
                        SvgIcon::new(vector_icons::BELL, 22.0),
                    ))
                    .spawn(panel, &env);

                // Clean subtle motion info card
                Surface::sunken()
                    .fill_width()
                    .pad(16.0)
                    .row_gap(Val::Px(6.0))
                    .children((
                        Heading::new("Reduced Motion Ready"),
                        BodyText::muted(
                            "Looping icons pause automatically when reduced motion is enabled.",
                        ),
                    ))
                    .spawn(panel, &env);
            });
        });

        // Overlay the clean light-theme radial pie wheel centered in Column 2
        page.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(512.0),
                top: Val::Px(220.0),
                width: Val::Px(416.0),
                height: Val::Px(440.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|wb| {
            wheel_entity = Some(
                RadialMenu::new(vec![RadialPage::new(
                    "Canvas",
                    vec![
                        RadialItem::new("select", "Navigate")
                            .meta("V")
                            .detail("Pan & zoom")
                            .svg(vector_icons::COMPASS),
                        RadialItem::new("layers", "Layers")
                            .meta("L")
                            .detail("6 groups")
                            .svg(vector_icons::LAYERS)
                            .active(true),
                        RadialItem::new("tune", "Adjust")
                            .meta("A")
                            .detail("Color & tone")
                            .svg(vector_icons::SLIDERS),
                        RadialItem::new("find", "Search")
                            .meta("/")
                            .detail("Symbols")
                            .svg(vector_icons::SEARCH),
                        RadialItem::new("assets", "Files")
                            .meta("O")
                            .detail("Library")
                            .svg(vector_icons::FOLDER),
                        RadialItem::new("export", "Verify")
                            .meta("E")
                            .detail("Contrast AA")
                            .svg(vector_icons::SHIELD),
                    ],
                )])
                .pie_wedges(true)
                .wedge_inner_ratio(0.42)
                .wedge_gap_px(5.0)
                .start_open(true)
                .highlighted(1)
                .spawn(wb, &env),
            );
        });
    });

    commands.insert_resource(VectorVideoActors {
        toggle_sig: Some(toggle_sig),
        progress_sig: Some(progress_sig),
        wheel_entity,
    });
}

/// Drives 60 FPS toggle morphing, progress ring sweep, GPU rotor, and radial pie spring glides.
pub fn drive_vector_video(
    frame: u32,
    actors: Option<Res<'_, VectorVideoActors>>,
    mut menus: Query<'_, '_, &mut vut::RadialMenuState>,
    mut segs: Query<'_, '_, &mut vut::SegmentedControlState>,
    mut blender: ResMut<'_, vut::ThemeBlenderRes>,
    mut commands: Commands<'_, '_>,
) {
    let Some(act) = actors else {
        return;
    };
    if let Some(tog) = act.toggle_sig {
        if matches!(frame, 42 | 168) {
            commands.set_signal(tog, true);
        } else if matches!(frame, 108 | 234) {
            commands.set_signal(tog, false);
        }
    }
    if let Some(prog) = act.progress_sig {
        let phase = ((frame as f32) / 150.0) * core::f32::consts::TAU;
        let pct = (0.52 + 0.42 * phase.sin()).clamp(0.08, 0.96);
        commands.set_signal(prog, pct);
    }
    if frame.is_multiple_of(48)
        && frame > 0
        && let Some(wheel) = act.wheel_entity
        && let Ok(mut st) = menus.get_mut(wheel)
    {
        let next = ((frame / 48) as usize + 1) % 6;
        st.highlighted_index = Some(next);
    }
    // Smoothly glide the header SegmentedControl + ThemeBlender between Editorial Light & Warm Daylight!
    if frame == 110 {
        for mut seg in &mut segs {
            seg.active = 1;
        }
    } else if frame == 220 {
        for mut seg in &mut segs {
            seg.active = 0;
        }
    }
    if (110..=145).contains(&frame) {
        let u = ((frame - 110) as f32 / 35.0).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        blender.0 = vut_core::ThemeBlender::two_way(
            vut_core::tokens::presets::editorial_light(),
            vut_core::tokens::presets::warm_daylight(),
            s,
        );
    } else if (220..=255).contains(&frame) {
        let u = ((frame - 220) as f32 / 35.0).clamp(0.0, 1.0);
        let s = 1.0 - u * u * (3.0 - 2.0 * u);
        blender.0 = vut_core::ThemeBlender::two_way(
            vut_core::tokens::presets::editorial_light(),
            vut_core::tokens::presets::warm_daylight(),
            s,
        );
    }
}

fn spawn_keycap(row: &mut ChildSpawnerCommands, label: &'static str, grow: f32, special: bool) {
    row.spawn((
        Node {
            flex_grow: grow,
            flex_basis: Val::Px(0.0),
            height: Val::Px(34.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        vut::ThemedStyle {
            surface: Some(if special {
                vut::SurfaceRole::ContainerLow
            } else {
                vut::SurfaceRole::ContainerHigh
            }),
            radius: Some(vut::RadiusRole::Sm),
            force_borderless: true,
            ..default()
        },
    ))
    .with_children(|k| {
        k.spawn((
            Text::new(label),
            vut::ThemedStyle::text(vut_core::TextRole::Label, InkRole::OnSurface),
        ));
    });
}

fn spawn_icon_keycap(
    row: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    svg: &'static str,
    width_px: f32,
) {
    row.spawn((
        Node {
            width: Val::Px(width_px),
            height: Val::Px(34.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        vut::ThemedStyle {
            surface: Some(vut::SurfaceRole::ContainerLow),
            radius: Some(vut::RadiusRole::Sm),
            force_borderless: true,
            ..default()
        },
    ))
    .with_children(|k| {
        SvgIcon::new(svg, 16.0).spawn(k, env);
    });
}

/// Spawns a realistic four-row mobile soft keyboard with SVG shift and backspace keycaps.
pub fn spawn_mobile_soft_keyboard(screen: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    screen
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(180.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect {
                    left: Val::Px(6.0),
                    right: Val::Px(6.0),
                    top: Val::Px(8.0),
                    bottom: Val::Px(12.0),
                },
                row_gap: Val::Px(6.0),
                ..default()
            },
            vut::ThemedStyle {
                surface: Some(vut::SurfaceRole::Glass),
                corner_edges: vut::CornerEdges::Top,
                radius: Some(vut::RadiusRole::Lg),
                force_borderless: true,
                ..default()
            },
            vut::GlassSurface::frosted(3),
        ))
        .with_children(|kb| {
            kb.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|r1| {
                for ch in ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"] {
                    spawn_keycap(r1, ch, 1.0, false);
                }
            });

            kb.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                padding: UiRect::horizontal(Val::Px(16.0)),
                column_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|r2| {
                for ch in ["A", "S", "D", "F", "G", "H", "J", "K", "L"] {
                    spawn_keycap(r2, ch, 1.0, false);
                }
            });

            kb.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|r3| {
                spawn_icon_keycap(r3, env, vector_icons::SHIFT, 38.0);
                for ch in ["Z", "X", "C", "V", "B", "N", "M"] {
                    spawn_keycap(r3, ch, 1.0, false);
                }
                spawn_icon_keycap(r3, env, vector_icons::BACKSPACE, 38.0);
            });

            kb.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(5.0),
                ..default()
            })
            .with_children(|r4| {
                spawn_keycap(r4, "123", 1.15, true);
                spawn_keycap(r4, "space", 3.4, false);
                spawn_keycap(r4, "Done", 1.25, true);
            });
        });
}
