//! VUT v3 hardware-Vulkan showcase scene demonstrating all analytical 2D `SDF`
//! [`ShapeContour`] silhouettes, 80s coastal sunset / Art Deco [`StylizedSurfaceSpec`] skins,
//! contoured frosted/liquid glass, [`ArcGauge`] concentric rings, arched [`MinimapFrame`], and
//! [`RadialMenu`] `AnnularSector` pie wedges with `VutIcon` glyphs.

use core::f32::consts::{FRAC_PI_4, PI};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, text::LineHeight};
use vut::{
    ArcGauge, BodyText, ButtonShape, Column, ContourRimSpec, ContourSurface, GradientFillSpec,
    HasModifier, Heading, IconGlyph, InkRole, MinimapBlip, MinimapFrame, MinimapOrientation,
    OffsetInkShadowSpec, RadialItem, RadialMenu, RadialPage, Row, ShapeContour,
    StylizedSurfaceSpec, Surface, SurfacePatternSpec, ThemedStyle, UiButton, VutCommandsExt,
    VutEnvironment, Widget,
};
use vut_core::{RgbaColor, TextRole};

/// Deep midnight-indigo architectural card spec for retro/neon SDF showcases (rich indigo-ink
/// backdrop with zero milky gray and a subtle indigo hairline rim).
fn retro_studio_panel_spec(contour: ShapeContour) -> StylizedSurfaceSpec {
    StylizedSurfaceSpec::from_contour(contour)
        .with_gradient(GradientFillSpec::linear(
            135.0,
            RgbaColor::new(0.026, 0.036, 0.088, 0.92),
            RgbaColor::new(0.018, 0.026, 0.064, 0.93),
            RgbaColor::new(0.032, 0.024, 0.076, 0.93),
        ))
        .with_ink_shadow(OffsetInkShadowSpec {
            offset_px: [0.0, 4.0],
            blur_px: 0.0,
            color: RgbaColor::new(0.005, 0.008, 0.025, 0.85),
        })
        .with_rim(ContourRimSpec {
            stroke_color: RgbaColor::new(0.28, 0.46, 0.78, 0.42),
            stroke_width_px: 1.0,
            ..ContourRimSpec::default()
        })
}

const fn coastal_sunset_gradient(angle_deg: f32) -> GradientFillSpec {
    GradientFillSpec::linear(
        angle_deg,
        RgbaColor::new(0.76, 0.08, 0.38, 1.0),
        RgbaColor::new(0.78, 0.24, 0.08, 1.0),
        RgbaColor::new(0.68, 0.36, 0.04, 1.0),
    )
    .with_mid_stop(0.52)
}

const fn nitro_sunset_gradient(angle_deg: f32) -> GradientFillSpec {
    GradientFillSpec::linear(
        angle_deg,
        RgbaColor::new(0.98, 0.32, 0.46, 1.0),
        RgbaColor::new(1.0, 0.60, 0.20, 1.0),
        RgbaColor::new(1.0, 0.86, 0.32, 1.0),
    )
    .with_mid_stop(0.52)
}

const fn tropical_dusk_gradient(angle_deg: f32) -> GradientFillSpec {
    GradientFillSpec::linear(
        angle_deg,
        RgbaColor::new(0.10, 0.16, 0.34, 0.96),
        RgbaColor::new(0.36, 0.14, 0.44, 0.96),
        RgbaColor::new(0.78, 0.18, 0.44, 0.96),
    )
    .with_mid_stop(0.55)
}

fn spawn_contour_tile(
    parent: &mut ChildSpawnerCommands<'_>,
    label: &'static str,
    subtitle: &'static str,
    spec: StylizedSurfaceSpec,
) {
    let [cl, cr, ct, cb] = spec.contour.safe_content_padding(96.0);
    let [sl, sr, st, sb] = spec.ink_shadow.raw_inset_lrtb(spec.rim.outer_halo_px);
    let (ink_rgba, needs_shadow) = spec.contrasting_ink(RgbaColor::new(0.10, 0.12, 0.18, 1.0), 4.8);
    let text_color = Color::srgba(ink_rgba.r, ink_rgba.g, ink_rgba.b, ink_rgba.a);
    let is_light = vut_core::color::relative_luminance(ink_rgba) > 0.4;
    let shadow_col = if is_light {
        Color::srgba(0.0, 0.0, 0.0, 0.55)
    } else {
        Color::srgba(1.0, 1.0, 1.0, 0.30)
    };

    parent
        .spawn((
            Node {
                width: Val::Px(206.0),
                height: Val::Px(96.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(3.0),
                padding: UiRect {
                    left: Val::Px(10.0 + cl.min(14.0) + sl),
                    right: Val::Px(10.0 + cr.min(14.0) + sr),
                    top: Val::Px(8.0 + ct + st),
                    bottom: Val::Px(8.0 + cb + sb),
                },
                ..default()
            },
            ContourSurface::new(spec.clone()),
        ))
        .with_children(|tile| {
            let add_shadow = needs_shadow || spec.gradient.enabled;
            let mut title_cmd = tile.spawn((
                Text::new(label),
                LineHeight::RelativeToFont(1.15),
                ThemedStyle {
                    text_role: Some(TextRole::Label),
                    ..default()
                },
                TextColor(text_color),
            ));
            if add_shadow {
                title_cmd.insert(TextShadow {
                    offset: Vec2::new(0.0, 1.0),
                    color: shadow_col,
                });
            }
            let mut sub_cmd = tile.spawn((
                Text::new(subtitle),
                LineHeight::RelativeToFont(1.15),
                ThemedStyle {
                    text_role: Some(TextRole::Caption),
                    ..default()
                },
                TextColor(text_color.with_alpha(0.94)),
            ));
            if add_shadow {
                sub_cmd.insert(TextShadow {
                    offset: Vec2::new(0.0, 1.0),
                    color: shadow_col,
                });
            }
        });
}

fn spawn_left_contour_grid(parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) {
    parent
        .spawn((
            Node {
                width: Val::Px(468.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                padding: UiRect {
                    left: Val::Px(24.0),
                    right: Val::Px(24.0),
                    top: Val::Px(22.0),
                    bottom: Val::Px(32.0),
                },
                ..default()
            },
            ContourSurface::new(retro_studio_panel_spec(ShapeContour::ChamferedOctagon {
                chamfer_px: 14.0,
            })),
        ))
        .with_children(|col| {
            col.spawn(Node {
                margin: UiRect::bottom(Val::Px(2.0)),
                ..default()
            })
            .with_children(|hdr| {
                Heading::title("Contours & Skins").spawn(hdr, env);
            });

            // Row 1: SlantedParallelogram + SteppedDecoZiggurat
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|r| {
                spawn_contour_tile(
                    r,
                    "PARALLELOGRAM",
                    "Scanlines",
                    StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
                        skew_tan: 0.24,
                        radius_px: 6.0,
                    })
                    .with_gradient(coastal_sunset_gradient(20.0))
                    .with_pattern(SurfacePatternSpec {
                        scanline_opacity: 0.22,
                        scanline_pitch_px: 3.0,
                        ..default()
                    })
                    .with_ink_shadow(OffsetInkShadowSpec {
                        offset_px: [5.0, 5.0],
                        blur_px: 0.0,
                        color: RgbaColor::new(0.06, 0.03, 0.14, 0.90),
                    })
                    .with_rim(ContourRimSpec {
                        stroke_color: RgbaColor::new(1.0, 0.90, 0.72, 0.95),
                        stroke_width_px: 1.5,
                        neon_glow_color: RgbaColor::new(1.0, 0.30, 0.68, 0.55),
                        neon_glow_px: 5.0,
                        ..default()
                    }),
                );

                spawn_contour_tile(
                    r,
                    "DECO ZIGGURAT",
                    "Gold Double-Pinstripe",
                    StylizedSurfaceSpec::from_contour(ShapeContour::stepped_ziggurat(3, 12.0))
                        .with_fill(RgbaColor::new(0.08, 0.16, 0.24, 0.96))
                        .with_ink_shadow(OffsetInkShadowSpec {
                            offset_px: [4.0, 4.0],
                            blur_px: 2.0,
                            color: RgbaColor::new(0.02, 0.04, 0.08, 0.85),
                        })
                        .with_rim(ContourRimSpec {
                            stroke_color: RgbaColor::new(0.95, 0.78, 0.36, 1.0),
                            stroke_width_px: 2.0,
                            pinstripe_color: RgbaColor::new(0.30, 0.92, 0.96, 0.92),
                            pinstripe_width_px: 1.25,
                            pinstripe_inset_px: 5.0,
                            ..default()
                        }),
                );
            });

            // Row 2: ChamferedOctagon + SunburstArch
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|r| {
                spawn_contour_tile(
                    r,
                    "CHAMFER OCTAGON",
                    "Halftone",
                    StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon {
                        chamfer_px: 14.0,
                    })
                    .with_fill(RgbaColor::new(0.09, 0.11, 0.24, 0.96))
                    .with_pattern(SurfacePatternSpec {
                        halftone_opacity: 0.24,
                        halftone_pitch_px: 5.5,
                        tint: RgbaColor::new(0.24, 0.92, 1.0, 1.0),
                        ..default()
                    })
                    .with_rim(ContourRimSpec {
                        stroke_color: RgbaColor::new(0.22, 0.94, 1.0, 0.98),
                        stroke_width_px: 1.8,
                        neon_glow_color: RgbaColor::new(0.22, 0.94, 1.0, 0.75),
                        neon_glow_px: 7.0,
                        outer_halo_px: 4.0,
                        ..default()
                    }),
                );

                spawn_contour_tile(
                    r,
                    "SUNBURST ARCH",
                    "Coastal Twilight Gradient",
                    StylizedSurfaceSpec::from_contour(ShapeContour::SunburstArch {
                        arch_height_ratio: 0.34,
                        radius_px: 8.0,
                    })
                    .with_gradient(tropical_dusk_gradient(90.0))
                    .with_rim(ContourRimSpec {
                        stroke_color: RgbaColor::new(1.0, 0.80, 0.42, 0.96),
                        stroke_width_px: 1.8,
                        pinstripe_color: RgbaColor::new(1.0, 0.42, 0.70, 0.85),
                        pinstripe_width_px: 1.0,
                        pinstripe_inset_px: 4.5,
                        ..default()
                    }),
                );
            });

            // Row 3: TicketNotch + HandDrawnRibbon
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|r| {
                spawn_contour_tile(
                    r,
                    "TICKET NOTCH",
                    "Cutouts",
                    StylizedSurfaceSpec::from_contour(ShapeContour::TicketNotch {
                        notch_radius_px: 10.0,
                        radius_px: 10.0,
                    })
                    .with_gradient(
                        GradientFillSpec::linear(
                            15.0,
                            RgbaColor::new(0.99, 0.92, 0.74, 1.0),
                            RgbaColor::new(0.98, 0.78, 0.48, 1.0),
                            RgbaColor::new(0.96, 0.62, 0.46, 1.0),
                        )
                        .with_mid_stop(0.55),
                    )
                    .with_pattern(SurfacePatternSpec {
                        halftone_opacity: 0.10,
                        halftone_pitch_px: 5.0,
                        tint: RgbaColor::new(0.25, 0.10, 0.18, 1.0),
                        ..default()
                    })
                    .with_ink_shadow(OffsetInkShadowSpec {
                        offset_px: [5.0, 5.0],
                        blur_px: 0.0,
                        color: RgbaColor::new(0.08, 0.04, 0.12, 0.88),
                    })
                    .with_rim(ContourRimSpec {
                        stroke_color: RgbaColor::new(0.16, 0.08, 0.18, 0.90),
                        stroke_width_px: 1.5,
                        ..default()
                    }),
                );

                spawn_contour_tile(
                    r,
                    "BRUSH RIBBON",
                    "Harmonic Tapered Banner",
                    StylizedSurfaceSpec::from_contour(ShapeContour::HandDrawnRibbon {
                        taper: 0.24,
                        wave_amp_px: 3.5,
                    })
                    .with_gradient(GradientFillSpec::linear(
                        0.0,
                        RgbaColor::new(0.76, 0.10, 0.36, 1.0),
                        RgbaColor::new(0.64, 0.10, 0.54, 1.0),
                        RgbaColor::new(0.32, 0.16, 0.74, 1.0),
                    ))
                    .with_ink_shadow(OffsetInkShadowSpec {
                        offset_px: [4.0, 5.0],
                        blur_px: 0.0,
                        color: RgbaColor::new(0.05, 0.02, 0.10, 0.92),
                    }),
                );
            });

            // Row 4: RegularStar + Liquid Glass Squircle
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|r| {
                // Star tile inside compact frame
                r.spawn(Node {
                    width: Val::Px(206.0),
                    height: Val::Px(96.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceEvenly,
                    ..default()
                })
                .with_children(|star_row| {
                    for active in [true, true, true, false] {
                        let fill = if active {
                            RgbaColor::new(1.0, 0.82, 0.24, 1.0)
                        } else {
                            RgbaColor::new(0.24, 0.28, 0.38, 0.72)
                        };
                        star_row.spawn((
                            Node {
                                width: Val::Px(42.0),
                                height: Val::Px(42.0),
                                ..default()
                            },
                            ContourSurface::new(
                                StylizedSurfaceSpec::from_contour(ShapeContour::RegularStar {
                                    points: 5,
                                    inner_ratio: 0.44,
                                    radius_px: 1.5,
                                })
                                .with_fill(fill)
                                .with_ink_shadow(OffsetInkShadowSpec {
                                    offset_px: [2.5, 2.5],
                                    blur_px: 0.0,
                                    color: RgbaColor::new(0.04, 0.02, 0.10, 0.90),
                                })
                                .with_rim(ContourRimSpec {
                                    stroke_color: RgbaColor::new(1.0, 0.96, 0.72, 0.95),
                                    stroke_width_px: 1.2,
                                    ..default()
                                }),
                            ),
                        ));
                    }
                });

                // Contoured velvet-blur Liquid Glass Squircle refracting the saturated 3D scene
                Surface::liquid(26.0, 0.24)
                    .contour(ShapeContour::squircle(18.0))
                    .w(Val::Px(206.0))
                    .h(Val::Px(96.0))
                    .align_center()
                    .justify_center()
                    .children((
                        Heading::title("SQUIRCLE"),
                        BodyText::caption("Frosted Glass").ink(InkRole::OnSurface),
                    ))
                    .spawn(r, env);
            });

            // Row 5: Stylized Contour Buttons via HasModifier::skin & ButtonShape::Contour
            Row::center()
                .col_gap(Val::Px(12.0))
                .children((
                    UiButton::solid("BOOST")
                        .shape(ButtonShape::Contour(ShapeContour::SlantedParallelogram {
                            skew_tan: 0.24,
                            radius_px: 5.0,
                        }))
                        .skin(
                            StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
                                skew_tan: 0.24,
                                radius_px: 5.0,
                            })
                            .with_gradient(coastal_sunset_gradient(10.0))
                            .with_ink_shadow(OffsetInkShadowSpec {
                                offset_px: [3.0, 3.0],
                                blur_px: 0.0,
                                color: RgbaColor::new(0.06, 0.03, 0.12, 0.88),
                            }),
                        )
                        .w(Val::Px(134.0))
                        .h(Val::Px(42.0)),
                    UiButton::solid("OCTAGON")
                        .shape(ButtonShape::Contour(ShapeContour::ChamferedOctagon {
                            chamfer_px: 10.0,
                        }))
                        .skin(
                            StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon {
                                chamfer_px: 10.0,
                            })
                            .with_gradient(GradientFillSpec::linear(
                                25.0,
                                RgbaColor::new(0.07, 0.18, 0.36, 0.98),
                                RgbaColor::new(0.12, 0.26, 0.52, 0.98),
                                RgbaColor::new(0.24, 0.16, 0.56, 0.98),
                            ))
                            .with_rim(ContourRimSpec {
                                stroke_color: RgbaColor::new(0.32, 0.88, 1.0, 0.92),
                                stroke_width_px: 1.5,
                                ..default()
                            }),
                        )
                        .w(Val::Px(134.0))
                        .h(Val::Px(42.0)),
                    UiButton::solid("PILL")
                        .pill()
                        .w(Val::Px(116.0))
                        .h(Val::Px(42.0)),
                ))
                .spawn(col, env);
        });
}

fn spawn_center_pie_radial(parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) {
    parent
        .spawn((Node {
            flex_grow: 1.0,
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            row_gap: Val::Px(12.0),
            ..default()
        },))
        .with_children(|center| {
            // Live open pie-wedge RadialMenu with crisp SVG loadout icons over the 3D canyon vista.
            center
                .spawn(Node {
                    width: Val::Px(460.0),
                    flex_grow: 1.0,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                })
                .with_children(|wheel_box| {
                    RadialMenu::new(vec![RadialPage::new(
                        "Loadout",
                        vec![
                            RadialItem::new("pistol", "Sidearm")
                                .meta("15 / 90")
                                .detail("9 mm")
                                .svg(vut_core::vector_icons::SIDEARM)
                                .glyph(IconGlyph::Dot)
                                .accent(Color::srgb(0.24, 0.92, 0.86)),
                            RadialItem::new("smg", "Micro SMG")
                                .meta("30 / 180")
                                .detail("630 RPM")
                                .svg(vut_core::vector_icons::SMG)
                                .glyph(IconGlyph::Sliders)
                                .accent(Color::srgb(1.0, 0.30, 0.62))
                                .active(true),
                            RadialItem::new("rifle", "Carbine")
                                .meta("30 / 120")
                                .detail("Optic")
                                .svg(vut_core::vector_icons::CARBINE)
                                .glyph(IconGlyph::Search)
                                .accent(Color::srgb(1.0, 0.72, 0.24)),
                            RadialItem::new("shotgun", "Breacher")
                                .meta("08 / 32")
                                .detail("Close")
                                .svg(vut_core::vector_icons::BREACHER)
                                .glyph(IconGlyph::Layers)
                                .accent(Color::srgb(0.98, 0.42, 0.28)),
                            RadialItem::new("med", "Medkit")
                                .meta("x3")
                                .detail("+60 HP")
                                .svg(vut_core::vector_icons::MEDKIT)
                                .glyph(IconGlyph::Plus)
                                .accent(Color::srgb(0.30, 0.90, 0.56)),
                            RadialItem::new("flare", "Flare")
                                .meta("x2")
                                .detail("Signal")
                                .svg(vut_core::vector_icons::FLARE)
                                .glyph(IconGlyph::Sun)
                                .accent(Color::srgb(0.68, 0.46, 1.0)),
                        ],
                    )])
                    .pie_wedges(true)
                    .wedge_inner_ratio(0.42)
                    .wedge_gap_px(5.0)
                    .start_open(true)
                    .highlighted(1)
                    .spawn(wheel_box, env);
                });
        });
}

fn spawn_right_hud_gauges(parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) {
    parent
        .spawn((Node {
            width: Val::Px(396.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(14.0),
            ..default()
        },))
        .with_children(|right| {
            // Card 1: Circular MinimapFrame wrapped by 3 concentric ArcGauges
            right
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(10.0),
                        padding: UiRect {
                            left: Val::Px(20.0),
                            right: Val::Px(20.0),
                            top: Val::Px(20.0),
                            bottom: Val::Px(24.0),
                        },
                        ..default()
                    },
                    ContourSurface::new(retro_studio_panel_spec(ShapeContour::ChamferedOctagon {
                        chamfer_px: 12.0,
                    })),
                ))
                .with_children(|card| {
                    Heading::title("Gauges & Radar").spawn(card, env);

                    card.spawn(Node {
                        width: Val::Px(236.0),
                        height: Val::Px(236.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    })
                    .with_children(|stack| {
                        // True concentric 270-deg cockpit gauges (7:30 clockwise to 4:30)
                        // with rounded pill end-caps and uniform radial breathing room.
                        let ring_start = 3.0 * FRAC_PI_4;
                        let ring_sweep = 1.5 * PI;
                        let ring_track = RgbaColor::new(0.04, 0.06, 0.10, 0.86);

                        // Outer Nitro Ring (d = 232 px, thickness ~9 px)
                        ArcGauge::new(78.0, 100.0)
                            .diameter(232.0)
                            .inner_radius_ratio(0.922)
                            .angles(ring_start, ring_sweep)
                            .rounded_caps(true)
                            .track_color(ring_track)
                            .fill_gradient(nitro_sunset_gradient(0.0))
                            .rim(ContourRimSpec {
                                neon_glow_color: RgbaColor::new(1.0, 0.50, 0.28, 0.55),
                                neon_glow_px: 3.5,
                                ..default()
                            })
                            .smooth(false)
                            .absolute()
                            .left(Val::Px(2.0))
                            .top(Val::Px(2.0))
                            .spawn(stack, env);

                        // Middle Armor Ring (d = 204 px, 5 px radial clearance inside Nitro)
                        ArcGauge::new(64.0, 100.0)
                            .diameter(204.0)
                            .inner_radius_ratio(0.912)
                            .angles(ring_start, ring_sweep)
                            .rounded_caps(true)
                            .track_color(ring_track)
                            .fill_gradient(GradientFillSpec::linear(
                                0.0,
                                RgbaColor::new(0.18, 0.82, 1.0, 1.0),
                                RgbaColor::new(0.48, 0.52, 1.0, 1.0),
                                RgbaColor::new(0.96, 0.34, 0.78, 1.0),
                            ))
                            .smooth(false)
                            .absolute()
                            .left(Val::Px(16.0))
                            .top(Val::Px(16.0))
                            .spawn(stack, env);

                        // Inner Health Ring (d = 176 px, 5 px radial clearance inside Armor)
                        ArcGauge::new(86.0, 100.0)
                            .diameter(176.0)
                            .inner_radius_ratio(0.898)
                            .angles(ring_start, ring_sweep)
                            .rounded_caps(true)
                            .track_color(ring_track)
                            .fill_gradient(GradientFillSpec::linear(
                                0.0,
                                RgbaColor::new(0.14, 0.88, 0.54, 1.0),
                                RgbaColor::new(0.18, 0.94, 0.76, 1.0),
                                RgbaColor::new(0.48, 1.0, 0.72, 1.0),
                            ))
                            .smooth(false)
                            .absolute()
                            .left(Val::Px(30.0))
                            .top(Val::Px(30.0))
                            .spawn(stack, env);

                        // Center Circular MinimapFrame (d = 144 px, 7 px clearance inside Health)
                        MinimapFrame::new(144.0)
                            .orientation(MinimapOrientation::NorthLock)
                            .heading(38.0)
                            .blips(vec![
                                MinimapBlip {
                                    offset: Vec2::new(0.42, 0.30),
                                    hostile: true,
                                },
                                MinimapBlip {
                                    offset: Vec2::new(-0.35, 0.48),
                                    hostile: false,
                                },
                                MinimapBlip {
                                    offset: Vec2::new(0.12, -0.45),
                                    hostile: false,
                                },
                            ])
                            .spawn(stack, env);
                    });
                });

            // Card 2: SunburstArch Art Deco MinimapFrame + Telemetry Badges
            right
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(10.0),
                        padding: UiRect {
                            left: Val::Px(20.0),
                            right: Val::Px(20.0),
                            top: Val::Px(20.0),
                            bottom: Val::Px(24.0),
                        },
                        ..default()
                    },
                    ContourSurface::new(retro_studio_panel_spec(ShapeContour::ChamferedOctagon {
                        chamfer_px: 12.0,
                    })),
                ))
                .with_children(|card| {
                    Heading::title("Arched Radar").spawn(card, env);
                    Row::center()
                        .col_gap(Val::Px(18.0))
                        .children((
                            MinimapFrame::new(166.0)
                                .sunburst_arch(0.32, 10.0)
                                .orientation(MinimapOrientation::PlayerRotating)
                                .heading(112.0)
                                .blips(vec![
                                    MinimapBlip {
                                        offset: Vec2::new(-0.25, 0.38),
                                        hostile: true,
                                    },
                                    MinimapBlip {
                                        offset: Vec2::new(0.32, -0.22),
                                        hostile: false,
                                    },
                                ]),
                            Column::new().row_gap(Val::Px(8.0)).children((
                                BodyText::new("Heading 112°"),
                                BodyText::caption("Range 1.4 km").ink(InkRole::OnSurfaceMuted),
                                BodyText::caption("2 Contacts").ink(InkRole::OnSurfaceMuted),
                            )),
                        ))
                        .spawn(card, env);
                });
        });
}

/// Spawns the VUT v3 Contours, Skins, `ArcGauge`, `MinimapFrame`, and Pie-Wedge `RadialMenu` showcase.
pub fn spawn_contours_and_skins_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let root = commands.spawn_ui(camera, Column::new().fill().pad(20.0).row_gap(16.0));

    commands.entity(root).with_children(|root| {
        // Top header bar (cohesive matte Art Deco bar matching retro/neon foregrounds)
        root.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect {
                    left: Val::Px(26.0),
                    right: Val::Px(26.0),
                    top: Val::Px(14.0),
                    bottom: Val::Px(18.0),
                },
                ..default()
            },
            ContourSurface::new(retro_studio_panel_spec(ShapeContour::ChamferedOctagon {
                chamfer_px: 10.0,
            })),
        ))
        .with_children(|header| {
            header.spawn((
                Text::new("Stylized Contours & Game HUD"),
                ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
            ));

            header
                .spawn((
                    Node {
                        padding: UiRect {
                            left: Val::Px(18.0),
                            right: Val::Px(20.0),
                            top: Val::Px(7.0),
                            bottom: Val::Px(10.0),
                        },
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    ContourSurface::new(
                        StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
                            skew_tan: 0.24,
                            radius_px: 5.0,
                        })
                        .with_gradient(coastal_sunset_gradient(12.0))
                        .with_ink_shadow(OffsetInkShadowSpec {
                            offset_px: [3.0, 3.0],
                            blur_px: 0.0,
                            color: RgbaColor::new(0.05, 0.02, 0.10, 0.90),
                        })
                        .with_rim(ContourRimSpec {
                            stroke_color: RgbaColor::new(1.0, 0.88, 0.72, 0.85),
                            stroke_width_px: 1.2,
                            ..default()
                        }),
                    ),
                ))
                .with_children(|badge| {
                    badge.spawn((
                        Text::new("SKIN DEMO"),
                        LineHeight::RelativeToFont(1.1),
                        ThemedStyle {
                            text_role: Some(TextRole::Label),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                        TextShadow {
                            offset: Vec2::new(0.0, 1.0),
                            color: Color::srgba(0.0, 0.0, 0.0, 0.50),
                        },
                    ));
                });
        });

        // 3-column body (content-hugging cards so left/right panels carry zero dead tail space)
        root.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(18.0),
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|body| {
            spawn_left_contour_grid(body, &env);
            spawn_center_pie_radial(body, &env);
            spawn_right_hud_gauges(body, &env);
        });
    });
}
