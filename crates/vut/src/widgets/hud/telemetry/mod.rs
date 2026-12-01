//! Stylized, zero-churn game and cockpit [`TelemetryHud`] readout pod.
//!
//! Pairs a cut-corner frosted-glass silhouette with an analytical GPU [`ArcGauge`] dial (or compact
//! linear fill strip), locked-width split integer/fraction tabular typography, separated accent unit
//! badge, and `AccessKit` [`A11yRole::Meter`] semantics.

use alloc::borrow::Cow;
use core::{
    f32::consts::{FRAC_PI_6, PI, TAU},
    fmt::Write as _,
};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, text::LineHeight};
use vut_core::{A11yRole, RgbaColor, ShapeContour, TextRole};

use super::{ArcGauge, ArcGaugeState, is_hud_node_hidden};
use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    signals::OnChange,
    style::{HasModifier, Modifier},
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const DEFAULT_CUT_TR_PX: f32 = 16.0;
const DEFAULT_CUT_BL_PX: f32 = 10.0;
const DEFAULT_DIAL_DIAMETER_PX: f32 = 58.0;
const DIAL_INNER_RATIO: f32 = 0.78;
/// 240-degree speedometer/tachometer arc starting at 8 o'clock (`5 * pi / 6`) clockwise.
const DIAL_START_RAD: f32 = 5.0 * FRAC_PI_6;
const DIAL_SWEEP_RAD: f32 = 4.0 * PI / 3.0;
const DIAL_TRACK_TINT: RgbaColor = RgbaColor::new(0.84, 0.91, 0.98, 0.16);
const LINEAR_TRACK_TINT: Color = Color::srgba(0.84, 0.91, 0.98, 0.15);
const LINEAR_BAR_HEIGHT_PX: f32 = 3.0;
const ACCENT_EDGE_WIDTH_PX: f32 = 3.0;
const ACCENT_EDGE_HEIGHT_PX: f32 = 38.0;
const READOUT_MIN_WIDTH_PX: f32 = 128.0;
const TELEMETRY_GLASS_ELEVATION: u8 = 3;
const MAX_DECIMALS: u8 = 4;
const TELEMETRY_LERP_RATE: f32 = 14.0;
const CONVERGE_EPS: f32 = 1.0e-3;
const BAR_PERCENT_QUANT_STEPS: f32 = 10.0;
const BAR_PERCENT_FULL: f32 = 100.0;
const HERO_SHADOW_ALPHA: f32 = 0.42;

/// Default asymmetric cut-corner contour for [`TelemetryHud`] pods.
#[must_use]
pub const fn default_telemetry_contour() -> ShapeContour {
    ShapeContour::AsymmetricCutCard {
        cut_tl_px: 0.0,
        cut_tr_px: DEFAULT_CUT_TR_PX,
        cut_br_px: 0.0,
        cut_bl_px: DEFAULT_CUT_BL_PX,
    }
}

/// Live runtime state for a [`TelemetryHud`] readout pod.
#[derive(Component, Debug, Clone)]
pub struct TelemetryHudState {
    /// Target value in engineering units (e.g. `118.4`).
    pub value: f32,
    /// Smoothed displayed value approaching [`Self::value`].
    pub display_value: f32,
    /// Optional full-scale ceiling driving the gauge/bar ratio (`None` hides ratio indicators).
    pub max: Option<f32>,
    /// Decimal digits rendered in the subordinate fractional lane (`0..=4`).
    pub decimals: u8,
    /// Uppercase/compact unit suffix rendered beside the figure (e.g. `"KM/H"`, `"FPS"`).
    pub unit: Cow<'static, str>,
    /// Optional center-dial or status tag (e.g. `"G5"`, `"S+"`, `"DRS"`).
    pub badge: Cow<'static, str>,
    /// Optional compact secondary readout on the eyebrow line (e.g. `"6,400 RPM"`).
    pub meta: Cow<'static, str>,
    /// Smoothly interpolates value changes when `true`.
    pub smooth: bool,
}

impl TelemetryHudState {
    /// Normalized display ratio in `0.0..=1.0` when [`Self::max`] is configured.
    #[must_use]
    pub fn display_ratio(&self) -> Option<f32> {
        let ceil = self.max?;
        if !ceil.is_finite() || ceil <= f32::EPSILON || !self.display_value.is_finite() {
            return Some(0.0);
        }
        Some((self.display_value / ceil).clamp(0.0, 1.0))
    }
}

/// Child entity handles linking a [`TelemetryHud`] root to its text lanes and optional gauge/bar.
#[derive(Component, Debug, Clone, Copy)]
pub struct TelemetryHudParts {
    whole_text: Entity,
    frac_text: Option<Entity>,
    unit_text: Option<Entity>,
    badge_text: Option<Entity>,
    meta_text: Option<Entity>,
    arc_gauge: Option<Entity>,
    linear_fill: Option<Entity>,
}

/// Declarative game and 3D-overlay HUD telemetry pod with split tabular typography and optional
/// analytical GPU [`ArcGauge`] dial.
///
/// Separates the primary integer figure, subordinate decimal fraction, and accent unit label for
/// fast peripheral scanning with zero digit-width jitter and zero steady-state ECS churn.
#[derive(Debug, Clone)]
pub struct TelemetryHud {
    /// Short eyebrow label (e.g. `"SPEED"`, `"ALTITUDE"`, `"THRUST"`).
    pub label: Cow<'static, str>,
    /// Initial numeric value.
    pub value: f32,
    /// Compact unit label displayed beside the value (e.g. `"KM/H"`, `"M"`, `"%"`).
    pub unit: Cow<'static, str>,
    /// Optional full-scale ceiling enabling the analog arc dial or linear strip.
    pub max: Option<f32>,
    /// Decimal places (`0..=4`, default `0`).
    pub decimals: u8,
    /// Optional short gear/mode badge rendered inside the dial (e.g. `"G5"`, `"S+"`).
    pub badge: Cow<'static, str>,
    /// Optional secondary caption on the eyebrow line (e.g. `"6,400 RPM"`).
    pub meta: Cow<'static, str>,
    /// Show the leading GPU [`ArcGauge`] dial when `max` is set (`true` by default; `false` renders
    /// a compact leading accent bar and slim horizontal fill strip instead).
    pub show_dial: bool,
    /// Outer diameter of the leading [`ArcGauge`] dial in logical pixels.
    pub dial_diameter_px: f32,
    /// Panel silhouette (`AsymmetricCutCard` by default).
    pub contour: ShapeContour,
    /// Optional directional/radial glass-to-opaque solidification ramp (`0.38..=0.94` by default).
    pub glass_ramp: vut_core::GlassOpacityRamp,
    /// Smoothly interpolate value changes (`true` by default).
    pub smooth: bool,
    /// Optional reactive `Signal<f32>` entity updating [`TelemetryHudState::value`].
    pub bind: Option<Entity>,
    /// Layout & style modifier.
    pub modifier: Modifier,
}

impl TelemetryHud {
    /// Creates a [`TelemetryHud`] pod displaying `label`, initial `value`, and `unit`.
    #[must_use]
    pub fn new(
        label: impl Into<Cow<'static, str>>,
        value: f32,
        unit: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            label: label.into(),
            value: if value.is_finite() { value } else { 0.0 },
            unit: unit.into(),
            max: None,
            decimals: 0,
            badge: Cow::Borrowed(""),
            meta: Cow::Borrowed(""),
            show_dial: true,
            dial_diameter_px: DEFAULT_DIAL_DIAMETER_PX,
            contour: default_telemetry_contour(),
            glass_ramp: vut_core::GlassOpacityRamp::linear(0.0, 0.36, 0.94),
            smooth: true,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets the full-scale ceiling for the analog gauge / velocity bar.
    #[must_use]
    pub const fn max(mut self, max_value: f32) -> Self {
        if max_value.is_finite() && max_value > 0.0 {
            self.max = Some(max_value);
        }
        self
    }

    /// Sets the number of decimal digits rendered in the fractional lane (`0..=4`).
    #[must_use]
    pub const fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = if decimals > MAX_DECIMALS {
            MAX_DECIMALS
        } else {
            decimals
        };
        self
    }

    /// Sets a short gear, tier, or mode tag centered inside the arc dial (e.g. `"G5"`).
    #[must_use]
    pub fn badge(mut self, badge: impl Into<Cow<'static, str>>) -> Self {
        self.badge = badge.into();
        self
    }

    /// Sets a compact secondary readout on the header row (e.g. `"6,400 RPM"`).
    #[must_use]
    pub fn meta(mut self, meta: impl Into<Cow<'static, str>>) -> Self {
        self.meta = meta.into();
        self
    }

    /// Chooses between the leading circular [`ArcGauge`] dial (`true`) and a compact linear bar (`false`).
    #[must_use]
    pub const fn dial(mut self, show_dial: bool) -> Self {
        self.show_dial = show_dial;
        self
    }

    /// Overrides the leading [`ArcGauge`] diameter in logical pixels (`>= 40 px`).
    #[must_use]
    pub const fn dial_diameter(mut self, px: f32) -> Self {
        self.dial_diameter_px = px.max(40.0);
        self
    }

    /// Overrides the analytical [`ShapeContour`] silhouette of the frosted HUD pod.
    #[must_use]
    pub const fn contour(mut self, contour: ShapeContour) -> Self {
        self.contour = contour;
        self
    }

    /// Configures the frosted glass-to-opaque solidification ramp across the pod.
    #[must_use]
    pub const fn glass_ramp(mut self, ramp: vut_core::GlassOpacityRamp) -> Self {
        self.glass_ramp = ramp;
        self
    }

    /// Enables or disables smooth exponential value interpolation.
    #[must_use]
    pub const fn smooth(mut self, smooth: bool) -> Self {
        self.smooth = smooth;
        self
    }

    /// Binds a `Signal<f32>` entity to drive [`TelemetryHudState::value`] reactively.
    #[must_use]
    pub fn bind(mut self, signal: impl Into<Entity>) -> Self {
        self.bind = Some(signal.into());
        self
    }
}

impl HasModifier for TelemetryHud {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn write_split_number(value: f32, decimals: u8, whole_out: &mut String, frac_out: &mut String) {
    whole_out.clear();
    frac_out.clear();
    let safe = if value.is_finite() { value } else { 0.0 };
    let prec = usize::from(decimals.min(MAX_DECIMALS));
    if prec == 0 {
        if let Err(err) = write!(whole_out, "{safe:.0}") {
            tracing::warn!("TelemetryHud integer formatting failed: {err}");
        }
        return;
    }
    if let Err(err) = write!(whole_out, "{safe:.prec$}") {
        tracing::warn!("TelemetryHud decimal formatting failed: {err}");
        return;
    }
    if let Some(dot_idx) = whole_out.find('.') {
        frac_out.push_str(&whole_out[dot_idx..]);
        whole_out.truncate(dot_idx);
    }
}

fn write_a11y_value(out: &mut String, whole: &str, frac: &str, unit: &str) {
    out.clear();
    out.push_str(whole);
    out.push_str(frac);
    let trimmed = unit.trim();
    if !trimmed.is_empty() {
        out.push(' ');
        out.push_str(trimmed);
    }
}

#[inline]
fn quantize_percent(ratio: f32) -> f32 {
    let pct = ratio.clamp(0.0, 1.0) * BAR_PERCENT_FULL;
    if pct <= 0.0 {
        0.0
    } else if pct >= BAR_PERCENT_FULL {
        BAR_PERCENT_FULL
    } else {
        (pct * BAR_PERCENT_QUANT_STEPS).round() / BAR_PERCENT_QUANT_STEPS
    }
}

fn spawn_dial_cluster(
    row: &mut ChildSpawnerCommands<'_>,
    env: &VutEnvironment,
    value: f32,
    max_val: f32,
    diameter_px: f32,
    badge: &str,
    smooth: bool,
) -> (Entity, Option<Entity>) {
    let mut arc_ent = Entity::PLACEHOLDER;
    let mut badge_ent = None;
    row.spawn((
        Node {
            width: Val::Px(diameter_px),
            height: Val::Px(diameter_px),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|slot| {
        arc_ent = ArcGauge::new(value.max(0.0), max_val)
            .diameter(diameter_px)
            .inner_radius_ratio(DIAL_INNER_RATIO)
            .angles(DIAL_START_RAD.rem_euclid(TAU), DIAL_SWEEP_RAD)
            .rounded_caps(true)
            .track_color(DIAL_TRACK_TINT)
            .smooth(smooth)
            .spawn(slot, env);
        if !badge.is_empty() {
            badge_ent = Some(
                slot.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        margin: UiRect::bottom(Val::Px(2.0)),
                        ..default()
                    },
                    Text::new(badge.to_owned()),
                    TextLayout::no_wrap(),
                    LineHeight::RelativeToFont(1.0),
                    ThemedStyle::text(TextRole::Label, InkRole::Accent),
                    Pickable::IGNORE,
                ))
                .id(),
            );
        }
    });
    (arc_ent, badge_ent)
}

impl Widget for TelemetryHud {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let clamped_val = self.max.map_or(self.value, |m| self.value.clamp(0.0, m));
        let mut whole_init = String::with_capacity(12);
        let mut frac_init = String::with_capacity(6);
        let mut a11y_init = String::with_capacity(24);
        write_split_number(clamped_val, self.decimals, &mut whole_init, &mut frac_init);
        write_a11y_value(&mut a11y_init, &whole_init, &frac_init, &self.unit);

        let use_dial = self.show_dial && self.max.is_some();
        let use_linear = !self.show_dial && self.max.is_some();
        let label_str = self.label.into_owned();

        let mut a11y = A11yNode::new(A11yRole::Meter)
            .label(label_str.clone())
            .value(a11y_init);
        if let Some(max_val) = self.max {
            a11y = a11y.range(0.0, max_val, clamped_val);
        }

        let state = TelemetryHudState {
            value: clamped_val,
            display_value: clamped_val,
            max: self.max,
            decimals: self.decimals,
            unit: self.unit.clone(),
            badge: self.badge.clone(),
            meta: self.meta.clone(),
            smooth: self.smooth,
        };
        let init_ratio = state.display_ratio().unwrap_or(0.0);

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                padding: UiRect {
                    left: Val::Px(16.0),
                    right: Val::Px(20.0),
                    top: Val::Px(13.0),
                    bottom: Val::Px(13.0),
                },
                ..default()
            },
            ThemedStyle::glass(TELEMETRY_GLASS_ELEVATION),
            state,
            a11y,
            Name::new("TelemetryHud"),
        ));
        #[cfg(feature = "glass")]
        {
            let mut glass = crate::surfaces::GlassSurface::frosted(TELEMETRY_GLASS_ELEVATION);
            glass.opacity_ramp = self.glass_ramp;
            if !matches!(self.contour, ShapeContour::Rect) {
                glass.contour = Some(self.contour);
            }
            cmd.insert(glass);
        }

        self.modifier.apply(&mut cmd);
        let root = cmd.id();

        let mut whole_ent = Entity::PLACEHOLDER;
        let mut frac_ent = None;
        let mut unit_ent = None;
        let mut badge_ent = None;
        let mut meta_ent = None;
        let mut arc_ent = None;
        let mut linear_ent = None;

        cmd.with_children(|row| {
            if use_dial && let Some(max_val) = self.max {
                let (arc, b) = spawn_dial_cluster(
                    row,
                    env,
                    clamped_val,
                    max_val,
                    self.dial_diameter_px,
                    &self.badge,
                    self.smooth,
                );
                arc_ent = Some(arc);
                badge_ent = b;
            } else {
                // Crisp luminous leading edge bar anchoring compact non-dial readouts.
                row.spawn((
                    Node {
                        width: Val::Px(ACCENT_EDGE_WIDTH_PX),
                        height: Val::Px(ACCENT_EDGE_HEIGHT_PX),
                        border_radius: BorderRadius::MAX,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }

            row.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    min_width: Val::Px(READOUT_MIN_WIDTH_PX),
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|col| {
                col.spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        column_gap: Val::Px(12.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new(label_str),
                        TextLayout::no_wrap(),
                        LineHeight::RelativeToFont(1.0),
                        ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                        Pickable::IGNORE,
                    ));
                    if !self.meta.is_empty() {
                        meta_ent = Some(
                            hdr.spawn((
                                Text::new(self.meta.into_owned()),
                                TextLayout::no_wrap(),
                                LineHeight::RelativeToFont(1.0),
                                ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                                Pickable::IGNORE,
                            ))
                            .id(),
                        );
                    } else if !use_dial && !self.badge.is_empty() {
                        badge_ent = Some(
                            hdr.spawn((
                                Text::new(self.badge.into_owned()),
                                TextLayout::no_wrap(),
                                LineHeight::RelativeToFont(1.0),
                                ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                                Pickable::IGNORE,
                            ))
                            .id(),
                        );
                    }
                });

                col.spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::FlexEnd,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|val_row| {
                    let shadow = TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: Color::srgba(0.0, 0.0, 0.0, HERO_SHADOW_ALPHA),
                    };
                    whole_ent = val_row
                        .spawn((
                            Text::new(whole_init),
                            TextLayout::no_wrap(),
                            LineHeight::RelativeToFont(1.0),
                            ThemedStyle::text(TextRole::NumericLg, InkRole::OnSurface),
                            shadow,
                            Pickable::IGNORE,
                        ))
                        .id();
                    if self.decimals > 0 {
                        frac_ent = Some(
                            val_row
                                .spawn((
                                    Node {
                                        margin: UiRect::bottom(Val::Px(2.0)),
                                        ..default()
                                    },
                                    Text::new(frac_init),
                                    TextLayout::no_wrap(),
                                    LineHeight::RelativeToFont(1.0),
                                    ThemedStyle::text(TextRole::Title, InkRole::OnSurfaceMuted),
                                    Pickable::IGNORE,
                                ))
                                .id(),
                        );
                    }
                    let trimmed_unit = self.unit.trim();
                    if !trimmed_unit.is_empty() {
                        unit_ent = Some(
                            val_row
                                .spawn((
                                    Node {
                                        margin: UiRect {
                                            left: Val::Px(6.0),
                                            bottom: Val::Px(3.0),
                                            ..default()
                                        },
                                        ..default()
                                    },
                                    Text::new(trimmed_unit.to_owned()),
                                    TextLayout::no_wrap(),
                                    LineHeight::RelativeToFont(1.0),
                                    ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                                    Pickable::IGNORE,
                                ))
                                .id(),
                        );
                    }
                });

                if use_linear {
                    col.spawn((
                        Node {
                            width: Val::Percent(BAR_PERCENT_FULL),
                            height: Val::Px(LINEAR_BAR_HEIGHT_PX),
                            margin: UiRect::top(Val::Px(2.0)),
                            border_radius: BorderRadius::MAX,
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(LINEAR_TRACK_TINT),
                        Pickable::IGNORE,
                    ))
                    .with_children(|track| {
                        linear_ent = Some(
                            track
                                .spawn((
                                    Node {
                                        width: Val::Percent(quantize_percent(init_ratio)),
                                        height: Val::Percent(BAR_PERCENT_FULL),
                                        border_radius: BorderRadius::MAX,
                                        ..default()
                                    },
                                    ThemedStyle {
                                        surface: Some(SurfaceRole::Primary),
                                        radius: Some(RadiusRole::Full),
                                        force_borderless: true,
                                        ..default()
                                    },
                                    Pickable::IGNORE,
                                ))
                                .id(),
                        );
                    });
                }
            });
        });

        cmd.insert(TelemetryHudParts {
            whole_text: whole_ent,
            frac_text: frac_ent,
            unit_text: unit_ent,
            badge_text: badge_ent,
            meta_text: meta_ent,
            arc_gauge: arc_ent,
            linear_fill: linear_ent,
        });

        if let Some(sig) = self.bind {
            crate::signals::SignalCommandsExt::observe_signal_scoped(
                &mut parent.commands(),
                sig,
                root,
                move |trigger: On<'_, '_, OnChange<f32>>,
                      mut q: Query<'_, '_, &mut TelemetryHudState>| {
                    if let Ok(mut st) = q.get_mut(root)
                        && trigger.new_value.is_finite()
                    {
                        let next = st.max.map_or(trigger.new_value, |m| {
                            trigger.new_value.clamp(0.0, m.max(f32::EPSILON))
                        });
                        if (st.as_ref().value - next).abs() > f32::EPSILON {
                            st.value = next;
                        }
                    }
                },
            );
        }

        root
    }
}

type TelemetryHudQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut TelemetryHudState,
        &'static Node,
        Option<&'static Visibility>,
        Option<Ref<'static, InheritedVisibility>>,
        &'static TelemetryHudParts,
        &'static mut A11yNode,
    ),
>;

type TelemetryFillNodeQuery<'w, 's> = Query<'w, 's, &'static mut Node, Without<TelemetryHudState>>;

#[inline]
fn set_text_if_changed(texts: &mut Query<'_, '_, &mut Text>, entity: Entity, desired: &str) {
    if let Ok(mut t) = texts.get_mut(entity)
        && t.as_ref().0 != desired
    {
        desired.clone_into(&mut t.0);
    }
}

/// Synchronizes active [`TelemetryHudState`] values into their split tabular labels and gauges.
///
/// Executes zero ECS mutations on steady frames and skips hidden subtrees automatically.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_telemetry_huds(
    time: Option<Res<'_, Time>>,
    mut huds: TelemetryHudQuery<'_, '_>,
    mut texts: Query<'_, '_, &mut Text>,
    mut arcs: Query<'_, '_, &mut ArcGaugeState>,
    mut fill_nodes: TelemetryFillNodeQuery<'_, '_>,
    mut scratch: Local<'_, (String, String, String)>,
) {
    let dt = time
        .as_deref()
        .map_or(1.0 / 60.0, |t| t.delta_secs().clamp(0.0, 0.1));
    let (whole_buf, frac_buf, a11y_buf) = &mut *scratch;

    for (mut st, node, vis_self, vis_opt, parts, mut a11y) in &mut huds {
        let external_changed = st.is_changed();
        let vis_changed = vis_opt.as_ref().is_some_and(DetectChanges::is_changed);
        let raw_target = if st.as_ref().value.is_finite() {
            st.as_ref().value
        } else {
            0.0
        };
        let target = st
            .as_ref()
            .max
            .map_or(raw_target, |m| raw_target.clamp(0.0, m.max(f32::EPSILON)));
        let diff = target - st.as_ref().display_value;
        let moving = diff.abs() > CONVERGE_EPS;
        if moving {
            if st.as_ref().smooth && dt > 0.0 {
                let alpha = 1.0 - (-TELEMETRY_LERP_RATE * dt).exp();
                let next = st.as_ref().display_value + diff * alpha;
                st.display_value = if (target - next).abs() <= CONVERGE_EPS {
                    target
                } else {
                    next
                };
            } else {
                st.display_value = target;
            }
        }
        if !moving && !external_changed && !vis_changed {
            continue;
        }
        if is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }

        let s = st.as_ref();
        write_split_number(s.display_value, s.decimals, whole_buf, frac_buf);
        set_text_if_changed(&mut texts, parts.whole_text, whole_buf);
        if let Some(fe) = parts.frac_text {
            set_text_if_changed(&mut texts, fe, frac_buf);
        }
        if external_changed || vis_changed {
            if let Some(ue) = parts.unit_text {
                set_text_if_changed(&mut texts, ue, s.unit.trim());
            }
            if let Some(be) = parts.badge_text {
                set_text_if_changed(&mut texts, be, &s.badge);
            }
            if let Some(me) = parts.meta_text {
                set_text_if_changed(&mut texts, me, &s.meta);
            }
        }
        if let (Some(arc_ent), Some(max_val)) = (parts.arc_gauge, s.max)
            && let Ok(mut arc_st) = arcs.get_mut(arc_ent)
            && ((arc_st.as_ref().value - target).abs() > CONVERGE_EPS
                || (arc_st.as_ref().max - max_val).abs() > CONVERGE_EPS)
        {
            arc_st.max = max_val;
            arc_st.value = target;
        }
        if let (Some(fill_ent), Some(ratio)) = (parts.linear_fill, s.display_ratio()) {
            let next_w = Val::Percent(quantize_percent(ratio));
            if let Ok(mut fill_node) = fill_nodes.get_mut(fill_ent)
                && fill_node.as_ref().width != next_w
            {
                fill_node.width = next_w;
            }
        }

        write_a11y_value(a11y_buf, whole_buf, frac_buf, &s.unit);
        if a11y.as_ref().value.as_deref() != Some(a11y_buf.as_str())
            || a11y.as_ref().value_now != Some(s.display_value)
            || a11y.as_ref().value_max != s.max
        {
            a11y.value = Some(a11y_buf.clone());
            a11y.value_now = Some(s.display_value);
            a11y.value_max = s.max;
        }
    }
}
