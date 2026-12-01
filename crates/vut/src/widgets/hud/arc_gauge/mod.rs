//! Concentric analytical [`ShapeContour::AnnularSector`] progress gauge ([`ArcGauge`]).
//!
//! Designed for curved outer Health / Armor / Boost rings wrapping circular minimaps or
//! standalone radial HUD readouts, powered by [`ContourSurface`] + [`MaterialInternCache`](crate::surfaces::MaterialInternCache).

use core::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    A11yRole, ContourRimSpec, GradientFillSpec, OffsetInkShadowSpec, RgbaColor, ShapeContour,
    StylizedSurfaceSpec,
};

use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    signals::OnChange,
    style::{HasModifier, Modifier},
    surfaces::{ContourSurface, DynamicContourMaterial},
    theme::{ActiveTheme, SurfaceRole},
    widget::Widget,
};

const DEFAULT_DIAMETER_PX: f32 = 188.0;
const DEFAULT_INNER_RATIO: f32 = 0.84;
const DEFAULT_START_RAD: f32 = -FRAC_PI_2;
const DEFAULT_SWEEP_RAD: f32 = PI;
const MIN_ARC_SWEEP_RAD: f32 = 0.002;
const ARC_LERP_RATE: f32 = 14.0;

/// Runtime state driving an [`ArcGauge`] annular-sector progress meter.
#[derive(Component, Debug, Clone)]
pub struct ArcGaugeState {
    /// Current target value (`0.0..=max`).
    pub value: f32,
    /// Maximum scale value (`> 0.0`).
    pub max: f32,
    /// Smoothed displayed value approaching [`Self::value`].
    pub display_value: f32,
    /// Inner cutout radius as a fraction of outer radius (`0.1..=0.96`).
    pub inner_r_ratio: f32,
    /// Arc starting angle in radians (`-FRAC_PI_2` = 12 o'clock, clockwise on screen).
    pub start_rad: f32,
    /// Maximum full-scale sweep angle in radians (`0.0..=TAU`).
    pub sweep_rad: f32,
    /// Linear gap clearance in logical pixels.
    pub gap_px: f32,
    /// When `true`, renders smooth semicircular pill end-caps (`ShapeContour::RoundedArc`).
    pub rounded_caps: bool,
    /// Optional explicit track color (`None` uses theme `SurfaceRole::Sunken`).
    pub track_color: Option<RgbaColor>,
    /// Optional explicit active fill color (`None` uses theme `primary.solid`).
    pub fill_color: Option<RgbaColor>,
    /// Optional 3-stop perceptual `OKLab` gradient for the active fill arc.
    pub fill_gradient: GradientFillSpec,
    /// Optional contour rim / neon glow applied to the active arc.
    pub rim: ContourRimSpec,
    /// Optional drawn offset ink drop-shadow on the track.
    pub ink_shadow: OffsetInkShadowSpec,
    /// When `true`, interpolates `display_value` smoothly toward `value`; when `false`, snaps immediately.
    pub smooth: bool,
}

impl ArcGaugeState {
    /// Returns the normalized fill ratio `display_value / max` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn display_ratio(&self) -> f32 {
        if !self.max.is_finite() || self.max <= f32::EPSILON || !self.display_value.is_finite() {
            return 0.0;
        }
        (self.display_value / self.max).clamp(0.0, 1.0)
    }

    /// Returns the normalized target ratio `value / max` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn target_ratio(&self) -> f32 {
        if !self.max.is_finite() || self.max <= f32::EPSILON || !self.value.is_finite() {
            return 0.0;
        }
        (self.value / self.max).clamp(0.0, 1.0)
    }
}

/// Child entity handles linking an [`ArcGauge`] root to its track and fill [`ContourSurface`] arcs.
#[derive(Component, Debug, Clone, Copy)]
pub struct ArcGaugeParts {
    /// Background track annular-sector entity.
    pub track: Entity,
    /// Active foreground fill annular-sector entity.
    pub fill: Entity,
}

/// Declarative concentric annular-sector progress gauge widget.
#[derive(Debug, Clone)]
pub struct ArcGauge {
    /// Initial current value.
    pub value: f32,
    /// Maximum value.
    pub max: f32,
    /// Outer diameter in logical pixels.
    pub diameter_px: f32,
    /// Inner radius fraction (`0.1..=0.96`).
    pub inner_r_ratio: f32,
    /// Starting angle in radians (`-FRAC_PI_2` = 12 o'clock).
    pub start_rad: f32,
    /// Maximum angular sweep in radians (`0.0..=TAU`).
    pub sweep_rad: f32,
    /// Linear gap clearance in logical pixels.
    pub gap_px: f32,
    /// Render smooth semicircular pill end-caps (`ShapeContour::RoundedArc`).
    pub rounded_caps: bool,
    /// Optional explicit track color.
    pub track_color: Option<RgbaColor>,
    /// Optional explicit fill color.
    pub fill_color: Option<RgbaColor>,
    /// Optional 3-stop perceptual `OKLab` gradient for the active arc.
    pub fill_gradient: GradientFillSpec,
    /// Optional stroke / neon rim glow on the active arc.
    pub rim: ContourRimSpec,
    /// Optional offset ink shadow on the track.
    pub ink_shadow: OffsetInkShadowSpec,
    /// Optional `Signal<f32>` entity updating `value` reactively.
    pub bind: Option<Entity>,
    /// Smoothly interpolate value changes (`true` by default).
    pub smooth: bool,
    /// Accessibility label.
    pub label: String,
    /// Layout & style modifier.
    pub modifier: Modifier,
}

impl ArcGauge {
    /// Creates an [`ArcGauge`] with `(value, max)` using a 180-degree ring starting at 12 o'clock.
    #[must_use]
    pub fn new(value: f32, max: f32) -> Self {
        Self {
            value,
            max: max.max(1.0),
            diameter_px: DEFAULT_DIAMETER_PX,
            inner_r_ratio: DEFAULT_INNER_RATIO,
            start_rad: DEFAULT_START_RAD,
            sweep_rad: DEFAULT_SWEEP_RAD,
            gap_px: 2.0,
            rounded_caps: false,
            track_color: None,
            fill_color: None,
            fill_gradient: GradientFillSpec::default(),
            rim: ContourRimSpec::default(),
            ink_shadow: OffsetInkShadowSpec::default(),
            bind: None,
            smooth: true,
            label: String::from("Arc Gauge"),
            modifier: Modifier::new(),
        }
    }

    /// Sets outer diameter in logical pixels.
    #[must_use]
    pub const fn diameter(mut self, px: f32) -> Self {
        self.diameter_px = px.max(24.0);
        self
    }

    /// Sets inner cutout radius ratio (`0.1..=0.96`).
    #[must_use]
    pub const fn inner_radius_ratio(mut self, ratio: f32) -> Self {
        self.inner_r_ratio = ratio.clamp(0.1, 0.96);
        self
    }

    /// Sets starting angle and maximum sweep angle in radians (`+X` = `0`, clockwise).
    #[must_use]
    pub const fn angles(mut self, start_rad: f32, sweep_rad: f32) -> Self {
        self.start_rad = start_rad;
        self.sweep_rad = sweep_rad.clamp(0.0, TAU);
        self
    }

    /// Sets linear gap clearance in logical pixels.
    #[must_use]
    pub const fn gap_px(mut self, gap_px: f32) -> Self {
        self.gap_px = gap_px.max(0.0);
        self
    }

    /// Enables smooth semicircular pill end-caps (`ShapeContour::RoundedArc`).
    #[must_use]
    pub const fn rounded_caps(mut self, rounded: bool) -> Self {
        self.rounded_caps = rounded;
        self
    }

    /// Sets explicit background track color.
    #[must_use]
    pub const fn track_color(mut self, color: RgbaColor) -> Self {
        self.track_color = Some(color);
        self
    }

    /// Sets explicit active fill color.
    #[must_use]
    pub const fn fill_color(mut self, color: RgbaColor) -> Self {
        self.fill_color = Some(color);
        self
    }

    /// Sets a 3-stop perceptual `OKLab` gradient for the active arc fill.
    #[must_use]
    pub const fn fill_gradient(mut self, gradient: GradientFillSpec) -> Self {
        self.fill_gradient = gradient;
        self
    }

    /// Sets stroke / neon rim glow parameters for the active arc.
    #[must_use]
    pub const fn rim(mut self, rim: ContourRimSpec) -> Self {
        self.rim = rim;
        self
    }

    /// Sets drawn offset ink drop-shadow for the track.
    #[must_use]
    pub const fn ink_shadow(mut self, shadow: OffsetInkShadowSpec) -> Self {
        self.ink_shadow = shadow;
        self
    }

    /// Binds a `Signal<f32>` entity to update [`ArcGaugeState::value`].
    #[must_use]
    pub fn bind(mut self, signal: impl Into<Entity>) -> Self {
        self.bind = Some(signal.into());
        self
    }

    /// Enables or disables smooth exponential interpolation on value changes.
    #[must_use]
    pub const fn smooth(mut self, smooth: bool) -> Self {
        self.smooth = smooth;
        self
    }

    /// Sets the `AccessKit` accessibility label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

impl HasModifier for ArcGauge {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

const fn arc_contour(state: &ArcGaugeState, sweep_rad: f32) -> ShapeContour {
    if state.rounded_caps {
        ShapeContour::RoundedArc {
            inner_r_ratio: state.inner_r_ratio,
            start_rad: state.start_rad,
            sweep_rad,
        }
    } else {
        ShapeContour::AnnularSector {
            inner_r_ratio: state.inner_r_ratio,
            start_rad: state.start_rad,
            sweep_rad,
            gap_px: state.gap_px,
        }
    }
}

fn build_track_surface(state: &ArcGaugeState) -> ContourSurface {
    let contour = arc_contour(state, state.sweep_rad);
    // Reserve identical `outer_halo_px` inset on the track (with transparent neon color) so
    // `track` and `fill` always share bit-exact concentric radii and center coordinates.
    let track_rim = ContourRimSpec {
        outer_halo_px: state.rim.outer_halo_px,
        ..ContourRimSpec::default()
    };
    let mut spec = StylizedSurfaceSpec::from_contour(contour)
        .with_ink_shadow(state.ink_shadow)
        .with_rim(track_rim);
    spec.fill = state.track_color;
    ContourSurface::new(spec).with_surface_role(SurfaceRole::Sunken)
}

fn build_fill_surface(
    state: &ArcGaugeState,
    theme: Option<&ActiveTheme>,
    quantize_intermediate: bool,
) -> ContourSurface {
    /// Sub-pixel angular step (`~0.11°`) used strictly during in-flight smooth interpolation so
    /// asymptotic exponential tail ticks do not churn GPU uniform buffers; settled values stay exact.
    const ARC_SMOOTH_QUANT_RAD: f32 = 0.002;

    let ratio = state.display_ratio();
    let raw_sweep = (state.sweep_rad * ratio).clamp(0.0, TAU);
    let active_sweep = if raw_sweep <= MIN_ARC_SWEEP_RAD {
        0.0
    } else if quantize_intermediate && (state.sweep_rad - raw_sweep).abs() > ARC_SMOOTH_QUANT_RAD {
        (raw_sweep / ARC_SMOOTH_QUANT_RAD).round() * ARC_SMOOTH_QUANT_RAD
    } else {
        raw_sweep
    };
    let contour = arc_contour(state, active_sweep);
    let mut spec = StylizedSurfaceSpec::from_contour(contour)
        .with_gradient(state.fill_gradient)
        .with_rim(state.rim);
    spec.fill = state
        .fill_color
        .or_else(|| theme.map(|t| t.spec().colors.primary.solid));
    let mut surf = ContourSurface::new(spec).with_surface_role(SurfaceRole::Primary);
    surf.opacity = if active_sweep > MIN_ARC_SWEEP_RAD {
        1.0
    } else {
        0.0
    };
    surf
}

impl Widget for ArcGauge {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let clamped_val = if self.value.is_finite() {
            self.value.clamp(0.0, self.max)
        } else {
            0.0
        };
        let state = ArcGaugeState {
            value: clamped_val,
            max: self.max,
            display_value: clamped_val,
            inner_r_ratio: self.inner_r_ratio,
            start_rad: self.start_rad,
            sweep_rad: self.sweep_rad,
            gap_px: self.gap_px,
            rounded_caps: self.rounded_caps,
            track_color: self.track_color,
            fill_color: self.fill_color,
            fill_gradient: self.fill_gradient,
            rim: self.rim,
            ink_shadow: self.ink_shadow,
            smooth: self.smooth,
        };
        let track_surf = build_track_surface(&state);
        let fill_surf = build_fill_surface(&state, None, false);

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Px(self.diameter_px),
                height: Val::Px(self.diameter_px),
                ..default()
            },
            state,
            A11yNode::new(A11yRole::ProgressBar)
                .label(self.label)
                .range(0.0, self.max, clamped_val),
            Pickable::IGNORE,
            Name::new("ArcGauge"),
        ));
        self.modifier.apply(&mut cmd);
        let root = cmd.id();

        let mut track_ent = Entity::PLACEHOLDER;
        let mut fill_ent = Entity::PLACEHOLDER;
        cmd.with_children(|p| {
            track_ent = p
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    track_surf,
                    Pickable::IGNORE,
                    Name::new("ArcGaugeTrack"),
                ))
                .id();
            fill_ent = p
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    fill_surf,
                    DynamicContourMaterial,
                    Pickable::IGNORE,
                    Name::new("ArcGaugeFill"),
                ))
                .id();
        });
        cmd.insert(ArcGaugeParts {
            track: track_ent,
            fill: fill_ent,
        });

        if let Some(sig) = self.bind {
            crate::signals::SignalCommandsExt::observe_signal_scoped(
                &mut parent.commands(),
                sig,
                root,
                move |trigger: On<'_, '_, OnChange<f32>>,
                      mut q: Query<'_, '_, &mut ArcGaugeState>| {
                    if let Ok(mut st) = q.get_mut(root) {
                        let next = trigger.new_value;
                        if next.is_finite() {
                            st.value = next.clamp(0.0, st.max);
                        }
                    }
                },
            );
        }

        root
    }
}

type ArcGaugeSyncQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ArcGaugeState,
        &'static ArcGaugeParts,
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<Ref<'static, InheritedVisibility>>,
        Option<&'static crate::surfaces::SubtreeOpacity>,
        Option<&'static mut A11yNode>,
    ),
>;

/// Synchronizes [`ArcGaugeState`] smooth interpolation and child [`ContourSurface`] arcs.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_arc_gauges(
    time: Option<Res<'_, Time>>,
    theme: Option<Res<'_, ActiveTheme>>,
    mut gauges: ArcGaugeSyncQuery<'_, '_>,
    mut contours: Query<'_, '_, &mut ContourSurface>,
) {
    let dt = time
        .as_deref()
        .map_or(1.0 / 60.0, |t| t.delta_secs().clamp(0.0, 0.1));
    let theme_changed = theme.as_ref().is_some_and(DetectChanges::is_changed);

    for (mut st, parts, node_opt, vis_self, vis_opt, subtree_opacity, mut a11y_opt) in &mut gauges {
        let external_changed = st.is_changed();
        let vis_changed = vis_opt.as_ref().is_some_and(DetectChanges::is_changed);
        let target = if st.as_ref().value.is_finite() {
            st.as_ref()
                .value
                .clamp(0.0, st.as_ref().max.max(f32::EPSILON))
        } else {
            0.0
        };
        let diff = target - st.as_ref().display_value;
        let moving = diff.abs() > 1e-4;
        if moving {
            if st.as_ref().smooth && dt > 0.0 {
                let alpha = 1.0 - (-ARC_LERP_RATE * dt).exp();
                let next = st.as_ref().display_value + diff * alpha;
                st.display_value = if (target - next).abs() <= 1e-3 {
                    target
                } else {
                    next
                };
            } else {
                st.display_value = target;
            }
        }
        if !moving && !external_changed && !theme_changed && !vis_changed {
            continue;
        }
        if crate::widgets::hud::is_hud_node_hidden(node_opt, vis_self, vis_opt.as_ref()) {
            continue;
        }
        let state_ref = st.as_ref();
        if external_changed || theme_changed || vis_changed {
            let mut next_track = build_track_surface(state_ref);
            if let Ok(mut track_surf) = contours.get_mut(parts.track) {
                // Preserve any propagated `SubtreeOpacity` / `HudAutoFade` alpha on the track.
                next_track.opacity = track_surf.as_ref().opacity;
                if *track_surf.as_ref() != next_track {
                    *track_surf = next_track;
                }
            }
        }
        let still_interpolating =
            state_ref.smooth && (target - state_ref.display_value).abs() > 1e-4;
        let mut next_fill = build_fill_surface(state_ref, theme.as_deref(), still_interpolating);
        if let Ok(mut fill_surf) = contours.get_mut(parts.fill) {
            if next_fill.opacity > 0.0 {
                let cur_opacity = fill_surf.as_ref().opacity;
                next_fill.opacity = if cur_opacity > 0.0 {
                    cur_opacity
                } else {
                    subtree_opacity.map_or(1.0, |o| o.0.clamp(0.0, 1.0))
                };
            }
            if *fill_surf.as_ref() != next_fill {
                *fill_surf = next_fill;
            }
        }
        if let Some(ref mut a11y) = a11y_opt {
            let next_now = Some(state_ref.display_value);
            let next_max = Some(state_ref.max);
            if a11y.as_ref().value_now != next_now || a11y.as_ref().value_max != next_max {
                a11y.value_now = next_now;
                a11y.value_max = next_max;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::StyledContourMaterial;

    #[test]
    fn arc_gauge_tracks_value_and_updates_annular_sector_sweep() {
        let mut app = App::new();
        app.init_resource::<Assets<StyledContourMaterial>>()
            .add_plugins((
                crate::theme::VutThemePlugin,
                crate::surfaces::VutContourPlugin,
                crate::widgets::hud::VutHudWidgetsPlugin,
            ));

        let env = VutEnvironment::new();
        let root = app.world_mut().spawn(Node::default()).id();
        let mut gauge_ent = Entity::PLACEHOLDER;
        app.world_mut().commands().entity(root).with_children(|p| {
            gauge_ent = ArcGauge::new(50.0, 100.0)
                .diameter(200.0)
                .angles(-FRAC_PI_2, PI)
                .smooth(false)
                .spawn(p, &env);
        });
        app.update();

        let parts = *app
            .world()
            .get::<ArcGaugeParts>(gauge_ent)
            .expect("ArcGaugeParts");
        let fill_contour = app
            .world()
            .get::<ContourSurface>(parts.fill)
            .expect("fill ContourSurface")
            .spec
            .contour;
        match fill_contour {
            ShapeContour::AnnularSector { sweep_rad, .. } => {
                assert!((sweep_rad - FRAC_PI_2).abs() < 1e-3);
            }
            other => panic!("expected AnnularSector, got {other:?}"),
        }

        app.world_mut()
            .get_mut::<ArcGaugeState>(gauge_ent)
            .expect("state")
            .value = 100.0;
        app.update();

        let updated_contour = app
            .world()
            .get::<ContourSurface>(parts.fill)
            .expect("updated fill")
            .spec
            .contour;
        match updated_contour {
            ShapeContour::AnnularSector { sweep_rad, .. } => {
                assert!((sweep_rad - PI).abs() < 1e-3);
            }
            other => panic!("expected AnnularSector, got {other:?}"),
        }
    }
}
