//! Open-air edge-faded tactical [`CompassBar`] with graduated ticks, diamond POIs, and bearing readout.

use core::fmt::Write as _;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    A11yRole, EdgeFadeSpec, RgbaColor, ShapeContour, StylizedSurfaceSpec, TextRole, cardinal_label,
    compass_offset_px, normalize_degrees,
};

use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::ContourSurface,
    theme::{InkRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const COMPASS_DEFAULT_FOV_DEG: f32 = 140.0;
const COMPASS_DEFAULT_WIDTH_PX: f32 = 420.0;
const COMPASS_MIN_WIDTH_PX: f32 = 180.0;
const COMPASS_STRIP_HEIGHT_PX: f32 = 30.0;
const COMPASS_EDGE_FADE_RATIO: f32 = 0.24;
const COMPASS_TICK_STEP_DEG: u16 = 15;
const COMPASS_MAJOR_TICK_H_PX: f32 = 7.0;
const COMPASS_MINOR_TICK_H_PX: f32 = 4.0;
const COMPASS_CARDINAL_HALF_W_PX: f32 = 14.0;
const COMPASS_POI_HALF_W_PX: f32 = 18.0;
const COMPASS_RIBBON_SCRIM: RgbaColor = RgbaColor::new(0.03, 0.04, 0.065, 0.56);
const COMPASS_BASELINE_TINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.22);
const COMPASS_MAJOR_TICK_TINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.55);
const COMPASS_MINOR_TICK_TINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.24);
const COMPASS_READOUT_SCRIM: RgbaColor = RgbaColor::new(0.035, 0.045, 0.072, 0.80);

/// Point-of-interest blip plotted on a [`CompassBar`].
#[derive(Debug, Clone)]
pub struct CompassPoi {
    /// Short 1–3 char tag (e.g., `"A"`, `"HQ"`, `"!"`).
    pub tag: String,
    /// Bearing in degrees (`0` = North, `90` = East).
    pub bearing_deg: f32,
    /// Distance in meters (scales visual prominence).
    pub distance_meters: f32,
}

/// Live state for [`CompassBar`].
#[derive(Component, Debug, Clone)]
pub struct CompassBarState {
    /// Player / camera heading in degrees (`0..360`, `0` = North).
    pub heading_deg: f32,
    /// Visible horizontal field of view in degrees (`140` default).
    pub fov_deg: f32,
    /// Strip logical width in pixels (`420` default).
    pub width_px: f32,
    /// Active POI markers.
    pub pois: Vec<CompassPoi>,
}

const COMPASS_CARDINALS: [(&str, f32); 8] = [
    ("N", 0.0),
    ("NE", 45.0),
    ("E", 90.0),
    ("SE", 135.0),
    ("S", 180.0),
    ("SW", 225.0),
    ("W", 270.0),
    ("NW", 315.0),
];

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct CompassTickMarker;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct CompassPoiMarker;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct CompassHeadingText;

/// Scrolling game HUD compass bar (`N/NE/E/SE/S/SW/W/NW`, `15°` horizon ticks, and diamond POIs).
#[derive(Debug)]
pub struct CompassBar {
    /// Initial heading in degrees.
    pub heading_deg: f32,
    /// Visible angular field of view in degrees (`140` default).
    pub fov_deg: f32,
    /// Logical strip width in px (`420` default).
    pub width_px: f32,
    /// Initial POI blips.
    pub pois: Vec<CompassPoi>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Default for CompassBar {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl CompassBar {
    /// Creates a new compass strip facing `heading_deg`.
    #[must_use]
    pub fn new(heading_deg: f32) -> Self {
        Self {
            heading_deg: normalize_degrees(heading_deg),
            fov_deg: COMPASS_DEFAULT_FOV_DEG,
            width_px: COMPASS_DEFAULT_WIDTH_PX,
            pois: Vec::new(),
            modifier: Modifier::new(),
        }
    }

    /// Adds POI blips to the compass strip.
    #[must_use]
    pub fn pois(mut self, pois: Vec<CompassPoi>) -> Self {
        self.pois = pois;
        self
    }

    /// Sets logical strip width in px.
    #[must_use]
    pub const fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px.max(COMPASS_MIN_WIDTH_PX);
        self
    }
}

impl HasModifier for CompassBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Component, Debug, Clone)]
pub(in crate::widgets::hud) struct CompassBarParts {
    heading_text: Entity,
    ticks: Vec<(Entity, f32, f32)>,
    pois: Vec<(Entity, usize)>,
}

type CompassStripParts = (Vec<(Entity, f32, f32)>, Vec<(Entity, usize)>);

fn spawn_compass_strip_contents(
    strip: &mut ChildSpawnerCommands<'_>,
    pois: &[CompassPoi],
) -> CompassStripParts {
    // Crisp horizon baseline sitting near the bottom of the scrolling tape.
    strip.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(2.0),
            height: Val::Px(1.0),
            ..default()
        },
        BackgroundColor(COMPASS_BASELINE_TINT),
        Pickable::IGNORE,
    ));

    let mut tick_ents = Vec::with_capacity(COMPASS_CARDINALS.len() + 24);
    // Graduated 15-degree tactical ruler ticks along the horizon baseline.
    for step in 0..(360 / COMPASS_TICK_STEP_DEG) {
        let deg_u16 = step * COMPASS_TICK_STEP_DEG;
        let is_cardinal = deg_u16.is_multiple_of(45);
        let h = if is_cardinal {
            COMPASS_MAJOR_TICK_H_PX
        } else {
            COMPASS_MINOR_TICK_H_PX
        };
        let ent = strip
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    bottom: Val::Px(2.0),
                    left: Val::Px(0.0),
                    width: Val::Px(1.0),
                    height: Val::Px(h),
                    ..default()
                },
                UiTransform::IDENTITY,
                Visibility::Inherited,
                BackgroundColor(if is_cardinal {
                    COMPASS_MAJOR_TICK_TINT
                } else {
                    COMPASS_MINOR_TICK_TINT
                }),
                CompassTickMarker,
                Pickable::IGNORE,
            ))
            .id();
        tick_ents.push((ent, f32::from(deg_u16), 0.5));
    }

    for (label, deg) in COMPASS_CARDINALS {
        let is_north = label == "N";
        let is_major = label.len() == 1;
        let ent = strip
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(1.0),
                    left: Val::Px(0.0),
                    width: Val::Px(COMPASS_CARDINAL_HALF_W_PX * 2.0),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                UiTransform::IDENTITY,
                Visibility::Inherited,
                CompassTickMarker,
                Pickable::IGNORE,
            ))
            .with_children(|slot| {
                slot.spawn((
                    Text::new(label),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(
                        if is_major {
                            TextRole::Label
                        } else {
                            TextRole::Caption
                        },
                        if is_north {
                            InkRole::Accent
                        } else if is_major {
                            InkRole::OnSurface
                        } else {
                            InkRole::OnSurfaceMuted
                        },
                    ),
                    Pickable::IGNORE,
                ));
            })
            .id();
        tick_ents.push((ent, deg, COMPASS_CARDINAL_HALF_W_PX));
    }

    let mut poi_ents = Vec::with_capacity(pois.len());
    for (idx, poi) in pois.iter().enumerate() {
        let ent = strip
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(2.0),
                    left: Val::Px(0.0),
                    width: Val::Px(COMPASS_POI_HALF_W_PX * 2.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(4.0),
                    ..default()
                },
                UiTransform::IDENTITY,
                Visibility::Inherited,
                CompassPoiMarker,
                Pickable::IGNORE,
            ))
            .with_children(|p| {
                p.spawn((
                    Node {
                        width: Val::Px(6.0),
                        height: Val::Px(6.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        force_borderless: true,
                        ..default()
                    },
                    UiTransform::from_rotation(Rot2::radians(core::f32::consts::FRAC_PI_4)),
                    Pickable::IGNORE,
                ));
                p.spawn((
                    Text::new(poi.tag.clone()),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                    Pickable::IGNORE,
                ));
            })
            .id();
        poi_ents.push((ent, idx));
    }
    (tick_ents, poi_ents)
}

impl Widget for CompassBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let heading = normalize_degrees(self.heading_deg);
        let width_px = self.width_px;
        let fov_deg = self.fov_deg;
        let pois = self.pois;

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Px(width_px),
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                ..default()
            },
            CompassBarState {
                heading_deg: heading,
                fov_deg,
                width_px,
                pois: pois.clone(),
            },
            A11yNode::new(A11yRole::Status)
                .label("Compass")
                .value(format!("{} {:03.0}°", cardinal_label(heading), heading)),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let compass = cmd.id();

        let ribbon_spec = StylizedSurfaceSpec::from_contour(ShapeContour::Rect)
            .with_fill(COMPASS_RIBBON_SCRIM)
            .with_edge_fade(EdgeFadeSpec::symmetric_x(COMPASS_EDGE_FADE_RATIO));
        let readout_spec = StylizedSurfaceSpec::from_contour(ShapeContour::AsymmetricCutCard {
            cut_tl_px: 0.0,
            cut_tr_px: 5.0,
            cut_br_px: 0.0,
            cut_bl_px: 5.0,
        })
        .with_fill(COMPASS_READOUT_SCRIM);

        let mut parts_opt = None;
        cmd.with_children(|root| {
            let mut ticks_and_pois = (Vec::new(), Vec::new());
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(COMPASS_STRIP_HEIGHT_PX),
                    overflow: Overflow::clip(),
                    ..default()
                },
                ContourSurface::new(ribbon_spec),
                Pickable::IGNORE,
            ))
            .with_children(|strip| {
                ticks_and_pois = spawn_compass_strip_contents(strip, &pois);
                // Crisp centered reticle tick locking the exact current bearing.
                strip.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(width_px * 0.5 - 1.0),
                        bottom: Val::Px(0.0),
                        width: Val::Px(2.0),
                        height: Val::Px(9.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            });

            let mut heading_text = Entity::PLACEHOLDER;
            root.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(2.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                ContourSurface::new(readout_spec),
                Pickable::IGNORE,
            ))
            .with_children(|chip| {
                heading_text = chip
                    .spawn((
                        Text::new(format!("{} {:03.0}°", cardinal_label(heading), heading)),
                        TextLayout::no_wrap(),
                        ThemedStyle::text(TextRole::Numeric, InkRole::Accent),
                        CompassHeadingText,
                        Pickable::IGNORE,
                    ))
                    .id();
            });
            parts_opt = Some(CompassBarParts {
                heading_text,
                ticks: ticks_and_pois.0,
                pois: ticks_and_pois.1,
            });
        });
        if let Some(parts) = parts_opt {
            cmd.insert(parts);
        }

        compass
    }
}

type CompassChangedQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static CompassBarState,
        &'static Node,
        Option<&'static Visibility>,
        &'static mut A11yNode,
        Option<Ref<'static, InheritedVisibility>>,
        Option<&'static CompassBarParts>,
    ),
    Or<(
        Added<CompassBarState>,
        Changed<CompassBarState>,
        Changed<InheritedVisibility>,
    )>,
>;

type CompassItemTransformQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut UiTransform, &'static mut Visibility),
    (
        Or<(With<CompassTickMarker>, With<CompassPoiMarker>)>,
        Without<CompassBarState>,
    ),
>;

#[inline]
fn place_compass_item(
    item: &mut (Mut<'_, UiTransform>, Mut<'_, Visibility>),
    left_px: Option<f32>,
) {
    let (ui_tf, vis) = item;
    if let Some(px) = left_px {
        let next_tr = Val2::px(px.round(), 0.0);
        if ui_tf.as_ref().translation != next_tr {
            ui_tf.translation = next_tr;
        }
        if *vis.as_ref() != Visibility::Inherited {
            **vis = Visibility::Inherited;
        }
    } else if *vis.as_ref() != Visibility::Hidden {
        **vis = Visibility::Hidden;
    }
}

pub(in crate::widgets::hud) fn sync_compass_bars(
    mut compasses: CompassChangedQuery<'_, '_>,
    mut part_items: CompassItemTransformQuery<'_, '_>,
    mut headings: Query<'_, '_, &mut Text, With<CompassHeadingText>>,
    mut readout_buf: Local<'_, String>,
) {
    for (st, node, vis_self, mut a11y, vis_opt, parts_opt) in &mut compasses {
        if crate::widgets::hud::is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }
        let heading = normalize_degrees(st.heading_deg);
        let center_x = st.width_px * 0.5;
        readout_buf.clear();
        if let Err(err) = write!(
            &mut *readout_buf,
            "{} {:03.0}°",
            cardinal_label(heading),
            heading
        ) {
            tracing::warn!("CompassBar readout formatting failed: {err}");
        }
        if a11y.as_ref().value.as_deref() != Some(readout_buf.as_str()) {
            a11y.value = Some(readout_buf.clone());
        }

        let Some(parts) = parts_opt else {
            continue;
        };
        for &(ent, bearing_deg, half_w) in &parts.ticks {
            if let Ok(mut item) = part_items.get_mut(ent) {
                let left_px = compass_offset_px(heading, bearing_deg, st.width_px, st.fov_deg)
                    .map(|off| center_x + off - half_w);
                place_compass_item(&mut item, left_px);
            }
        }
        for &(ent, poi_idx) in &parts.pois {
            if let Ok(mut item) = part_items.get_mut(ent) {
                let left_px = st
                    .pois
                    .get(poi_idx)
                    .and_then(|poi| {
                        compass_offset_px(heading, poi.bearing_deg, st.width_px, st.fov_deg)
                    })
                    .map(|off| center_x + off - COMPASS_POI_HALF_W_PX);
                place_compass_item(&mut item, left_px);
            }
        }
        if let Ok(mut t) = headings.get_mut(parts.heading_text)
            && t.as_ref().0 != *readout_buf
        {
            t.0.clone_from(&readout_buf);
        }
    }
}
