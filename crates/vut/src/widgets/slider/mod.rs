//! Generalized horizontal/vertical, unipolar/bipolar, borderless-first [`Slider`] widget.
//!
//! Designed for both precision game overlays (e.g., 24 symmetric `[-1.0, +1.0]` avatar RBF sliders,
//! Photo Mode `EV`/DoF/FOV controls, 6-tab Options menus) and studio control panels. Supports
//! click-to-jump, drag scrubbing (`Shift` fine precision), mouse wheel, keyboard/gamepad stepping,
//! double-click/double-tap reset to default, inline [`DirectNumericEntry`], locked-width tabular
//! value readouts, state persistence, accessibility metadata, and two-way [`crate::signals::Signal`] binding.

mod systems;
#[cfg(test)]
mod tests;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    ui::{FocusPolicy, RelativeCursorPosition},
};
use bevy_picking::pointer::PointerId;
pub use systems::{
    handle_slider_focus_step_values, handle_slider_keyboard_and_wheel, handle_slider_touch_capture,
    sync_slider_visuals,
};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    environment::VutEnvironment,
    focus::{FocusAxisCapture, FocusManager, OnBlur, next_auto_tab_index, set_focus_from_pointer},
    persistence::{PushStateKey, SaveStateKey, SerializedValue, StateKey},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor, tabular_text_font},
    widget::Widget,
    widgets::{
        UserManipulating,
        input_control::{DirectNumericEntry, spawn_direct_entry_badge},
    },
};

const SLIDER_DEFAULT_H_WIDTH_PX: f32 = 160.0;
const SLIDER_DEFAULT_H_HEIGHT_PX: f32 = 24.0;
const SLIDER_DEFAULT_V_WIDTH_PX: f32 = 24.0;
const SLIDER_DEFAULT_V_HEIGHT_PX: f32 = 132.0;
const SLIDER_TRACK_THICKNESS_PX: f32 = 5.0;
const SLIDER_THUMB_DIAMETER_PX: f32 = 12.0;
const SLIDER_THUMB_HALF_PX: f32 = SLIDER_THUMB_DIAMETER_PX * 0.5;
const SLIDER_READOUT_WIDTH_PX: f32 = 46.0;
const SLIDER_ROW_GAP_PX: f32 = 8.0;
const SLIDER_FINE_DRAG_SCALE: f32 = 0.125;
const SLIDER_DOUBLE_TAP_SECS: f32 = 0.30;
const SLIDER_VALUE_EPSILON: f32 = 1.0e-6;
const SLIDER_SIGNED_ZERO_EPSILON: f32 = 0.005;
const SLIDER_DEFAULT_PRECISION: u8 = 2;
const SLIDER_MAX_PRECISION: u8 = 4;
const PERCENT_SCALE: f32 = 100.0;
const HALF_PERCENT: f32 = 50.0;
const SHIFT_KEYS: [KeyCode; 2] = [KeyCode::ShiftLeft, KeyCode::ShiftRight];

/// Primary layout and drag axis of a [`Slider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum SliderOrientation {
    /// Left-to-right slider track (`min` left, `max` right).
    #[default]
    Horizontal,
    /// Bottom-to-top slider track (`min` bottom, `max` top).
    Vertical,
}

/// Fill-bar rendering mode of a [`Slider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum SliderFillMode {
    /// Fill bar spans from `min` up to `current` (`[0, 100]` volume, FOV, distance).
    #[default]
    Unipolar,
    /// Fill bar spans outward from `origin` (typically `0.0` in `[-1.0, +1.0]` RBF/EV/pan sliders).
    Bipolar,
}

/// Authoritative runtime value and range component for a [`Slider`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Component)]
pub struct SliderState {
    /// Minimum value (`<= max`).
    pub min: f32,
    /// Maximum value (`>= min`).
    pub max: f32,
    /// Current clamped value in `[min, max]`.
    pub current: f32,
    /// Default value restored on double-click / double-tap reset.
    pub default_value: f32,
    /// Reference origin used by [`SliderFillMode::Bipolar`] (typically `0.0`).
    pub bipolar_origin: f32,
    /// Layout and interaction orientation.
    pub orientation: SliderOrientation,
    /// Unipolar vs. center-origin bipolar fill rendering.
    pub fill_mode: SliderFillMode,
    /// Decimal precision used by optional inline tabular value text (`0..=4`).
    pub decimals: u8,
    /// When `true`, prefixes non-negative bipolar readouts with `'+'` (e.g., `+0.25`, `+0.00`).
    pub show_plus_sign: bool,
}

impl SliderState {
    /// Normalizes a raw `value` into `[0.0, 1.0]` within `[min, max]`.
    #[must_use]
    pub fn normalized_of(&self, value: f32) -> f32 {
        let (lo, hi) = ordered_bounds(self.min, self.max);
        let span = hi - lo;
        if span <= f32::EPSILON || !value.is_finite() {
            return 0.0;
        }
        ((value.clamp(lo, hi) - lo) / span).clamp(0.0, 1.0)
    }

    /// Returns the normalized position of [`Self::current`] in `[0.0, 1.0]`.
    #[must_use]
    pub fn normalized(&self) -> f32 {
        self.normalized_of(self.current)
    }

    /// Computes `(start_percent, extent_percent)` in `[0.0, 100.0]` for the fill segment.
    #[must_use]
    pub fn fill_span_percent(&self) -> (f32, f32) {
        let cur = self.normalized() * PERCENT_SCALE;
        match self.fill_mode {
            SliderFillMode::Unipolar => (0.0, cur),
            SliderFillMode::Bipolar => {
                let org = self.normalized_of(self.bipolar_origin) * PERCENT_SCALE;
                let lo = cur.min(org);
                let hi = cur.max(org);
                (lo, (hi - lo).max(0.0))
            }
        }
    }

    /// Writes [`Self::current`] with zero negative-zero artifacts into `out` without allocating.
    pub(crate) fn write_value_into<W: core::fmt::Write>(&self, out: &mut W) -> core::fmt::Result {
        let prec = usize::from(self.decimals.min(SLIDER_MAX_PRECISION));
        let raw = if self.current.is_finite() {
            self.current
        } else {
            0.0
        };
        let clean = if (prec == 2 && raw.abs() < SLIDER_SIGNED_ZERO_EPSILON) || raw == 0.0 {
            0.0
        } else {
            raw
        };
        if self.show_plus_sign && clean >= 0.0 {
            write!(out, "+{clean:.prec$}")
        } else {
            write!(out, "{clean:.prec$}")
        }
    }

    /// Formats [`Self::current`] with zero negative-zero artifacts (`"-0.00"` -> `"+0.00"` / `"0.00"`).
    #[must_use]
    pub fn format_value(&self) -> String {
        let mut out = String::with_capacity(12);
        if let Err(err) = self.write_value_into(&mut out) {
            tracing::warn!("SliderState::format_value failed: {err}");
        }
        out
    }
}

/// Bound `Signal<f32>` entity attached to a [`Slider`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderBindSignal(pub Entity);

/// Marker component for the interactive slider track slot carrying [`RelativeCursorPosition`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderTrack {
    /// Owning root [`Slider`] entity.
    pub slider_entity: Entity,
}

/// Marker component for the colored fill bar inside a [`SliderTrack`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderFill {
    /// Owning root [`Slider`] entity.
    pub slider_entity: Entity,
}

/// Marker component for the circular thumb indicator along a [`SliderTrack`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderThumb {
    /// Owning root [`Slider`] entity.
    pub slider_entity: Entity,
}

/// Marker component for the optional locked-width tabular readout text of a [`Slider`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderValueText {
    /// Owning root [`Slider`] entity.
    pub slider_entity: Entity,
}

/// Cached direct child handles for `O(1)` visual synchronization on [`SliderState`] changes.
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderParts {
    /// Child entity rendering the slider fill bar.
    pub fill: Entity,
    /// Child entity rendering the slider thumb indicator.
    pub thumb: Entity,
    /// Optional child entity rendering the tabular readout text.
    pub readout: Option<Entity>,
}

/// Last-tap timestamp tracked on a [`Slider`] entity for double-tap reset detection.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SliderLastTap {
    pub(crate) last_secs: Option<f32>,
}

/// Entity reference linking a [`Slider`] root to its interactive [`SliderTrack`] geometry.
#[derive(Component, Debug, Clone, Copy)]
pub struct SliderTrackRef(pub(crate) Entity);

/// Per-slider multi-touch pointer capture state used by [`handle_slider_touch_capture`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SliderTouchCapture {
    pub(crate) pending: Option<(vut_core::PointerIdKey, Vec2)>,
    pub(crate) captured: Option<vut_core::PointerIdKey>,
}

#[inline]
pub(crate) fn crossed_bipolar_origin(state: &SliderState, prev: f32, next: f32) -> bool {
    if state.fill_mode != SliderFillMode::Bipolar {
        return false;
    }
    let origin = state.bipolar_origin;
    (prev < origin && next >= origin) || (prev > origin && next <= origin)
}

/// Declarative builder for a horizontal/vertical, unipolar/bipolar [`Slider`].
#[derive(Debug)]
pub struct Slider {
    /// Optional inline label shown before the track (used for accessibility even when hidden).
    pub label: String,
    /// Whether to spawn a visible text label alongside the track.
    pub show_label: bool,
    /// Whether to spawn a locked-width tabular numeric value readout alongside the track.
    pub show_value: bool,
    /// Minimum range bound.
    pub min: f32,
    /// Maximum range bound.
    pub max: f32,
    /// Initial value (defaults to `min` for unipolar or `0.0` clamped for bipolar).
    pub initial: Option<f32>,
    /// Reset target on double-click/double-tap (defaults to resolved initial value).
    pub default_value: Option<f32>,
    /// Layout orientation.
    pub orientation: SliderOrientation,
    /// Unipolar vs. bipolar center-origin fill mode.
    pub fill_mode: SliderFillMode,
    /// Bipolar origin value (defaults to `0.0`).
    pub bipolar_origin: f32,
    /// Decimal readout places (`0..=4`).
    pub decimals: u8,
    /// Force strictly zero-border track regardless of active theme.
    pub force_borderless: bool,
    /// Optional custom fill/thumb accent color overriding `theme.primary`.
    pub accent_color: Option<Color>,
    /// Optional `Signal<f32>` entity for reactive two-way binding.
    pub bind: Option<Entity>,
    /// Optional key for automatic state persistence.
    pub state_key: Option<String>,
    /// Layout/style modifier applied to the root slider container.
    pub modifier: Modifier,
}

impl Slider {
    /// Creates a new horizontal unipolar `[0.0, 1.0]` slider with accessibility metadata.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        let label_str: String = label.into();
        let modifier = Modifier::new()
            .a11y_role(A11yRole::Slider)
            .a11y_label(label_str.clone());
        Self {
            label: label_str,
            show_label: false,
            show_value: false,
            min: 0.0,
            max: 1.0,
            initial: None,
            default_value: None,
            orientation: SliderOrientation::Horizontal,
            fill_mode: SliderFillMode::Unipolar,
            bipolar_origin: 0.0,
            decimals: SLIDER_DEFAULT_PRECISION,
            force_borderless: false,
            accent_color: None,
            bind: None,
            state_key: None,
            modifier,
        }
    }

    /// Convenience constructor for a symmetric `[-1.0, +1.0]` center-origin bipolar slider
    /// (ideal for semantic avatar morph sliders, exposure `EV`, or stereo pan) defaulting to `0.0`.
    #[must_use]
    pub fn bipolar(label: impl Into<String>) -> Self {
        Self::new(label)
            .min(-1.0)
            .max(1.0)
            .initial_value(0.0)
            .default_value(0.0)
            .fill_mode(SliderFillMode::Bipolar)
            .borderless()
    }

    /// Sets the minimum bound.
    #[must_use]
    pub const fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    /// Sets the maximum bound.
    #[must_use]
    pub const fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    /// Sets the initial value.
    #[must_use]
    pub const fn initial_value(mut self, value: f32) -> Self {
        self.initial = Some(value);
        self
    }

    /// Sets the default value restored on double-click / double-tap.
    #[must_use]
    pub const fn default_value(mut self, value: f32) -> Self {
        self.default_value = Some(value);
        self
    }

    /// Sets horizontal or vertical orientation.
    #[must_use]
    pub const fn orientation(mut self, orientation: SliderOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Sets unipolar or bipolar fill rendering.
    #[must_use]
    pub const fn fill_mode(mut self, mode: SliderFillMode) -> Self {
        self.fill_mode = mode;
        self
    }

    /// Sets the center reference value for [`SliderFillMode::Bipolar`].
    #[must_use]
    pub const fn bipolar_origin(mut self, origin: f32) -> Self {
        self.bipolar_origin = origin;
        self
    }

    /// Toggles an inline text label before the slider track.
    #[must_use]
    pub const fn with_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    /// Toggles a locked-width tabular value readout after the slider track.
    #[must_use]
    pub const fn with_value_readout(mut self, show: bool) -> Self {
        self.show_value = show;
        self
    }

    /// Configures the decimal places shown in the inline value readout (`0..=4`).
    #[must_use]
    pub const fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = decimals;
        self
    }

    /// Enforces strictly borderless (`UiRect::ZERO`) styling regardless of the active theme.
    #[must_use]
    pub const fn borderless(mut self) -> Self {
        self.force_borderless = true;
        self
    }

    /// Overrides the fill bar and thumb color with a custom accent.
    #[must_use]
    pub const fn accent_color(mut self, color: Color) -> Self {
        self.accent_color = Some(color);
        self
    }

    /// Binds this slider to a reactive `Signal<f32>` entity.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }

    /// Assigns a persistence key for automatic save/restore.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }
}

impl HasModifier for Slider {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
pub(crate) const fn ordered_bounds(min: f32, max: f32) -> (f32, f32) {
    let a = if min.is_finite() { min } else { 0.0 };
    let b = if max.is_finite() { max } else { 1.0 };
    if a <= b { (a, b) } else { (b, a) }
}

pub(crate) fn commit_slider_value(
    widget_entity: Entity,
    raw_next: f32,
    state: &mut Mut<'_, SliderState>,
    a11y: Option<&mut Mut<'_, A11yNode>>,
    bind: Option<&SliderBindSignal>,
    state_key: Option<&StateKey>,
    commands: &mut Commands<'_, '_>,
) -> bool {
    if !raw_next.is_finite() {
        return false;
    }
    let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
    let clamped = raw_next.clamp(lo, hi) + 0.0;
    if state.as_ref().current.is_finite()
        && (clamped - state.as_ref().current).abs() <= SLIDER_VALUE_EPSILON
    {
        return false;
    }
    state.current = clamped;
    if let Some(node) = a11y {
        systems::sync_slider_a11y(state.as_ref(), node, Some(clamped));
    }
    if let Some(sig) = bind {
        commands.set_signal(sig.0, clamped);
    }
    if let Some(key) = state_key {
        commands.trigger(SaveStateKey {
            key: key.0.clone(),
            value: SerializedValue::Float(clamped),
        });
    }
    tracing::trace!("Slider {widget_entity:?} updated to {clamped}");
    true
}

pub(crate) fn fill_and_thumb_nodes(state: &SliderState) -> (Node, Node) {
    let (start_pct, span_pct) = state.fill_span_percent();
    let thumb_pct = state.normalized() * PERCENT_SCALE;
    let radius = BorderRadius::all(Val::Px(SLIDER_TRACK_THICKNESS_PX * 0.5));
    match state.orientation {
        SliderOrientation::Horizontal => (
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(start_pct),
                top: Val::Px(0.0),
                width: Val::Percent(span_pct),
                height: Val::Percent(PERCENT_SCALE),
                border_radius: radius,
                ..default()
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(thumb_pct),
                top: Val::Percent(HALF_PERCENT),
                width: Val::Px(SLIDER_THUMB_DIAMETER_PX),
                height: Val::Px(SLIDER_THUMB_DIAMETER_PX),
                margin: UiRect {
                    left: Val::Px(-SLIDER_THUMB_HALF_PX),
                    top: Val::Px(-SLIDER_THUMB_HALF_PX),
                    ..UiRect::ZERO
                },
                border_radius: BorderRadius::MAX,
                ..default()
            },
        ),
        SliderOrientation::Vertical => (
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Percent(start_pct),
                left: Val::Px(0.0),
                width: Val::Percent(PERCENT_SCALE),
                height: Val::Percent(span_pct),
                border_radius: radius,
                ..default()
            },
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Percent(thumb_pct),
                left: Val::Percent(HALF_PERCENT),
                width: Val::Px(SLIDER_THUMB_DIAMETER_PX),
                height: Val::Px(SLIDER_THUMB_DIAMETER_PX),
                margin: UiRect {
                    left: Val::Px(-SLIDER_THUMB_HALF_PX),
                    bottom: Val::Px(-SLIDER_THUMB_HALF_PX),
                    ..UiRect::ZERO
                },
                border_radius: BorderRadius::MAX,
                ..default()
            },
        ),
    }
}

#[derive(Clone, Copy)]
struct SliderTrackStyle {
    orientation: SliderOrientation,
    borderless: bool,
    custom_accent: bool,
    fill_color: Color,
}

impl Slider {
    fn build_initial_state(&self) -> SliderState {
        let (lo, hi) = ordered_bounds(self.min, self.max);
        let fallback_init = match self.fill_mode {
            SliderFillMode::Unipolar => lo,
            SliderFillMode::Bipolar => self.bipolar_origin.clamp(lo, hi),
        };
        let initial = self
            .initial
            .filter(|v| v.is_finite())
            .unwrap_or(fallback_init)
            .clamp(lo, hi)
            + 0.0;
        let reset_val = self
            .default_value
            .filter(|v| v.is_finite())
            .unwrap_or(initial)
            .clamp(lo, hi)
            + 0.0;
        let origin = if self.bipolar_origin.is_finite() {
            self.bipolar_origin.clamp(lo, hi)
        } else {
            lo
        };

        SliderState {
            min: lo,
            max: hi,
            current: initial,
            default_value: reset_val,
            bipolar_origin: origin,
            orientation: self.orientation,
            fill_mode: self.fill_mode,
            decimals: self.decimals.min(SLIDER_MAX_PRECISION),
            show_plus_sign: self.fill_mode == SliderFillMode::Bipolar && lo < 0.0,
        }
    }
}

fn slider_root_node(is_horizontal: bool) -> Node {
    if is_horizontal {
        Node {
            width: Val::Percent(PERCENT_SCALE),
            min_width: Val::Px(SLIDER_DEFAULT_H_WIDTH_PX),
            min_height: Val::Px(SLIDER_DEFAULT_H_HEIGHT_PX),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(SLIDER_ROW_GAP_PX),
            ..default()
        }
    } else {
        Node {
            width: Val::Px(SLIDER_DEFAULT_V_WIDTH_PX),
            height: Val::Px(SLIDER_DEFAULT_V_HEIGHT_PX),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(SLIDER_ROW_GAP_PX * 0.5),
            ..default()
        }
    }
}

fn spawn_slider_track(
    root: &mut ChildSpawnerCommands<'_>,
    slider_entity: Entity,
    state: &SliderState,
    style: SliderTrackStyle,
    theme: &ThemeTokens,
) -> (Entity, Entity, Entity) {
    let is_horizontal = style.orientation == SliderOrientation::Horizontal;
    let (fill_node, thumb_node) = fill_and_thumb_nodes(state);
    let track_slot_node = if is_horizontal {
        Node {
            flex_grow: 1.0,
            min_height: Val::Px(SLIDER_DEFAULT_H_HEIGHT_PX),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        }
    } else {
        Node {
            flex_grow: 1.0,
            min_width: Val::Px(SLIDER_DEFAULT_V_WIDTH_PX),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        }
    };
    let track_touch_min = if is_horizontal {
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(0.0, SLIDER_DEFAULT_H_HEIGHT_PX),
            touch_min: Vec2::new(0.0, vut_core::MIN_TOUCH_TARGET_PX),
        }
    } else {
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(SLIDER_DEFAULT_V_WIDTH_PX, 0.0),
            touch_min: Vec2::new(vut_core::MIN_TOUCH_TARGET_PX, 0.0),
        }
    };
    let track_cursor = bevy::window::CursorIcon::System(if is_horizontal {
        bevy::window::SystemCursorIcon::EwResize
    } else {
        bevy::window::SystemCursorIcon::NsResize
    });

    let border = if style.borderless {
        UiRect::ZERO
    } else {
        theme.border_rect()
    };
    let bar_radius = BorderRadius::all(Val::Px(SLIDER_TRACK_THICKNESS_PX * 0.5));
    let bar_node = if is_horizontal {
        Node {
            width: Val::Percent(PERCENT_SCALE),
            height: Val::Px(SLIDER_TRACK_THICKNESS_PX),
            border,
            border_radius: bar_radius,
            ..default()
        }
    } else {
        Node {
            width: Val::Px(SLIDER_TRACK_THICKNESS_PX),
            height: Val::Percent(PERCENT_SCALE),
            border,
            border_radius: bar_radius,
            ..default()
        }
    };

    let mut fill_entity = Entity::PLACEHOLDER;
    let mut thumb_entity = Entity::PLACEHOLDER;
    let track_entity = root
        .spawn((
            SliderTrack { slider_entity },
            track_slot_node,
            track_touch_min,
            track_cursor,
            RelativeCursorPosition::default(),
            FocusPolicy::Block,
        ))
        .with_children(|slot| {
            let mut bar_cmd = slot.spawn((
                bar_node,
                BackgroundColor(theme.surface_container),
                ThemedColor::BackgroundSurfaceContainer,
                Pickable::IGNORE,
            ));
            if !style.borderless {
                bar_cmd.insert((BorderColor::all(theme.outline), ThemedColor::BorderOutline));
            }
            bar_cmd.with_children(|bar| {
                let mut fc = bar.spawn((
                    SliderFill { slider_entity },
                    fill_node,
                    BackgroundColor(style.fill_color),
                    Pickable::IGNORE,
                ));
                if !style.custom_accent {
                    fc.insert(ThemedColor::BackgroundPrimary);
                }
                fill_entity = fc.id();
            });

            let mut thumb_cmd = slot.spawn((
                SliderThumb { slider_entity },
                thumb_node,
                UiTransform::IDENTITY,
                BackgroundColor(style.fill_color),
                Pickable::IGNORE,
            ));
            if !style.custom_accent {
                thumb_cmd.insert(ThemedColor::BackgroundPrimary);
            }
            thumb_entity = thumb_cmd.id();
        })
        .id();

    (track_entity, fill_entity, thumb_entity)
}

fn spawn_slider_readout(
    root: &mut ChildSpawnerCommands<'_>,
    slider_entity: Entity,
    initial_text: String,
    theme: &ThemeTokens,
) -> Entity {
    let mut readout = Entity::PLACEHOLDER;
    root.spawn((
        Node {
            width: Val::Px(SLIDER_READOUT_WIDTH_PX),
            justify_content: JustifyContent::FlexEnd,
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|val_box| {
        readout = val_box
            .spawn((
                SliderValueText { slider_entity },
                Text::new(initial_text),
                tabular_text_font(theme.font_size_xs),
                TextColor(theme.on_surface_variant),
                ThemedColor::TextOnSurfaceVariant,
                Pickable::IGNORE,
            ))
            .id();
    });
    readout
}

struct SliderChildrenSpec<'a> {
    label: &'a str,
    show_label: bool,
    show_value: bool,
    track_style: SliderTrackStyle,
}

fn spawn_slider_children(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    slider_state: &SliderState,
    spec: &SliderChildrenSpec<'_>,
    theme: &ThemeTokens,
) -> Entity {
    let initial_text = slider_state.format_value();
    let mut track_entity_slot = Entity::PLACEHOLDER;
    let mut fill_entity_slot = Entity::PLACEHOLDER;
    let mut thumb_entity_slot = Entity::PLACEHOLDER;
    let mut readout_entity_slot: Option<Entity> = None;
    cmd.with_children(|root| {
        if spec.show_label && !spec.label.is_empty() {
            root.spawn((
                Text::new(spec.label.to_owned()),
                tabular_text_font(theme.font_size_sm),
                TextColor(theme.on_surface),
                ThemedColor::TextOnSurface,
                Pickable::IGNORE,
            ));
        }
        let (track, fill, thumb) =
            spawn_slider_track(root, slider_entity, slider_state, spec.track_style, theme);
        track_entity_slot = track;
        fill_entity_slot = fill;
        thumb_entity_slot = thumb;

        if spec.show_value {
            readout_entity_slot = Some(spawn_slider_readout(
                root,
                slider_entity,
                initial_text,
                theme,
            ));
        }
        spawn_direct_entry_badge(root);
    });
    cmd.insert((
        SliderParts {
            fill: fill_entity_slot,
            thumb: thumb_entity_slot,
            readout: readout_entity_slot,
        },
        SliderTrackRef(track_entity_slot),
    ));
    track_entity_slot
}

impl Widget for Slider {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let theme = env
            .get::<ThemeTokens>()
            .cloned()
            .unwrap_or_else(ThemeTokens::default);
        let slider_state = self.build_initial_state();
        let is_horizontal = self.orientation == SliderOrientation::Horizontal;
        let axis_capture = if is_horizontal {
            FocusAxisCapture::Horizontal
        } else {
            FocusAxisCapture::Vertical
        };

        let mut cmd = parent.spawn((
            slider_root_node(is_horizontal),
            Button,
            Interaction::default(),
            FocusPolicy::Block,
            slider_state,
            SliderLastTap::default(),
            SliderTouchCapture::default(),
            DirectNumericEntry::default(),
            axis_capture,
            next_auto_tab_index(),
            Name::new(format!("Slider({})", self.label)),
        ));
        if let Some(sig) = self.bind {
            cmd.insert(SliderBindSignal(sig));
        }
        if let Some(key) = self.state_key.as_ref() {
            cmd.insert(StateKey(key.clone()));
        }
        self.modifier.apply(&mut cmd);
        let root_touch_min = if is_horizontal {
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(SLIDER_DEFAULT_H_WIDTH_PX, SLIDER_DEFAULT_H_HEIGHT_PX),
                touch_min: Vec2::new(SLIDER_DEFAULT_H_WIDTH_PX, vut_core::MIN_TOUCH_TARGET_PX),
            }
        } else {
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(SLIDER_DEFAULT_V_WIDTH_PX, SLIDER_DEFAULT_V_HEIGHT_PX),
                touch_min: Vec2::new(vut_core::MIN_TOUCH_TARGET_PX, SLIDER_DEFAULT_V_HEIGHT_PX),
            }
        };
        cmd.insert((
            root_touch_min,
            A11yNode::new(A11yRole::Slider)
                .label(self.label.clone())
                .value(slider_state.format_value())
                .range(slider_state.min, slider_state.max, slider_state.current),
        ));

        let slider_entity = cmd.id();
        let children_spec = SliderChildrenSpec {
            label: &self.label,
            show_label: self.show_label,
            show_value: self.show_value,
            track_style: SliderTrackStyle {
                orientation: self.orientation,
                borderless: self.force_borderless || theme.is_borderless(),
                custom_accent: self.accent_color.is_some(),
                fill_color: self.accent_color.unwrap_or(theme.primary),
            },
        };
        let track_entity = spawn_slider_children(
            &mut cmd,
            slider_entity,
            &slider_state,
            &children_spec,
            &theme,
        );

        attach_slider_observers(
            &mut cmd,
            slider_entity,
            track_entity,
            self.bind,
            self.state_key,
        );
        slider_entity
    }
}

type SliderPressQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SliderState,
        &'static mut SliderLastTap,
        Option<&'static mut A11yNode>,
        Option<&'static SliderBindSignal>,
        Option<&'static StateKey>,
    ),
>;

pub(crate) type SliderMutQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SliderState,
        Option<&'static mut A11yNode>,
        Option<&'static SliderBindSignal>,
        Option<&'static StateKey>,
    ),
>;

fn attach_slider_track_press_observer(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
) {
    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              time: Option<Res<'_, Time>>,
              track_q: Query<'_, '_, &RelativeCursorPosition, With<SliderTrack>>,
              mut slider_q: SliderPressQuery<'_, '_>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary {
                return;
            }
            trigger.propagate(false);
            // Touch presses defer to `handle_slider_touch_capture` + `TouchGestureArena` so vertical
            // panel scrolling over a horizontal slider never scrambles its value on finger down.
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, slider_entity);
            }
            let Ok((mut state, mut tap, mut a11y, bind, key)) = slider_q.get_mut(slider_entity)
            else {
                return;
            };
            if let Some(now) = time
                .as_deref()
                .map(Time::elapsed_secs)
                .filter(|t| t.is_finite())
            {
                if tap.as_ref().last_secs.is_some_and(|prev| {
                    (now - prev) >= 0.0 && (now - prev) < SLIDER_DOUBLE_TAP_SECS
                }) {
                    tap.last_secs = None;
                    let reset = state.as_ref().default_value;
                    if commit_slider_value(
                        slider_entity,
                        reset,
                        &mut state,
                        a11y.as_mut(),
                        bind,
                        key,
                        &mut commands,
                    ) && let Some(ref mut hw) = haptics
                    {
                        hw.write(crate::touch::HapticRequest(
                            vut_core::HapticEvent::DetentSnap,
                        ));
                    }
                    return;
                }
                tap.last_secs = Some(now);
            }

            // Bevy 0.20 RelativeCursorPosition::normalized is center-origin [-0.5, +0.5].
            if let Ok(rcp) = track_q.get(track_entity)
                && let Some(norm_centered) = rcp.normalized
                && norm_centered.x.is_finite()
                && norm_centered.y.is_finite()
            {
                let uv = (norm_centered + Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::ONE);
                let frac = match state.as_ref().orientation {
                    SliderOrientation::Horizontal => uv.x,
                    SliderOrientation::Vertical => 1.0 - uv.y,
                };
                let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
                let prev = state.as_ref().current;
                let target = lo + frac * (hi - lo);
                if commit_slider_value(
                    slider_entity,
                    target,
                    &mut state,
                    a11y.as_mut(),
                    bind,
                    key,
                    &mut commands,
                ) && crossed_bipolar_origin(state.as_ref(), prev, state.as_ref().current)
                    && let Some(ref mut hw) = haptics
                {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::DetentSnap,
                    ));
                }
            }
        },
    );
}

fn attach_slider_track_drag_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
) {
    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDragStart>, mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            commands.entity(slider_entity).try_insert(UserManipulating);
        },
    );

    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDragEnd>, mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            commands
                .entity(slider_entity)
                .try_remove::<UserManipulating>();
        },
    );

    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
              track_q: Query<'_, '_, &ComputedNode, With<SliderTrack>>,
              mut slider_q: SliderMutQuery<'_, '_>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            let Ok((mut state, mut a11y, bind, key)) = slider_q.get_mut(slider_entity) else {
                return;
            };
            let span_px = match track_q.get(track_entity) {
                Ok(comp) => {
                    let inv = comp.inverse_scale_factor();
                    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
                        inv
                    } else {
                        1.0
                    };
                    let axis_px = match state.as_ref().orientation {
                        SliderOrientation::Horizontal => comp.size().x,
                        SliderOrientation::Vertical => comp.size().y,
                    } * safe_inv;
                    if axis_px.is_finite() && axis_px > 4.0 {
                        axis_px
                    } else {
                        SLIDER_DEFAULT_H_WIDTH_PX
                    }
                }
                Err(err) => {
                    tracing::trace!("Slider track {track_entity:?} ComputedNode fallback: {err}");
                    SLIDER_DEFAULT_H_WIDTH_PX
                }
            };
            let axis_delta = match state.as_ref().orientation {
                SliderOrientation::Horizontal => trigger.delta.x,
                SliderOrientation::Vertical => -trigger.delta.y,
            };
            if !axis_delta.is_finite() {
                return;
            }
            let fine = keyboard
                .as_deref()
                .is_some_and(|kb| kb.any_pressed(SHIFT_KEYS));
            let scale = if fine { SLIDER_FINE_DRAG_SCALE } else { 1.0 };
            let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
            let prev = state.as_ref().current;
            let next = prev + (axis_delta / span_px) * (hi - lo) * scale;
            if commit_slider_value(
                slider_entity,
                next,
                &mut state,
                a11y.as_mut(),
                bind,
                key,
                &mut commands,
            ) && crossed_bipolar_origin(state.as_ref(), prev, state.as_ref().current)
                && let Some(ref mut hw) = haptics
            {
                hw.write(crate::touch::HapticRequest(
                    vut_core::HapticEvent::DetentSnap,
                ));
            }
        },
    );
}

fn attach_slider_state_and_signal_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    if let Some(key) = state_key {
        cmd.observe(
            move |trigger: On<'_, '_, PushStateKey>,
                  mut query: Query<
                '_,
                '_,
                (
                    &mut SliderState,
                    Option<&mut A11yNode>,
                    Option<&SliderBindSignal>,
                ),
            >,
                  mut commands: Commands<'_, '_>| {
                if trigger.key != key {
                    return;
                }
                if let SerializedValue::Float(val) = trigger.value
                    && let Ok((mut state, mut a11y, bind)) = query.get_mut(slider_entity)
                {
                    commit_slider_value(
                        slider_entity,
                        val,
                        &mut state,
                        a11y.as_mut(),
                        bind,
                        None,
                        &mut commands,
                    );
                }
            },
        );
    }

    if let Some(sig) = bind_signal {
        cmd.commands().observe_signal_scoped(
            sig,
            slider_entity,
            move |trigger: On<'_, '_, OnChange<f32>>,
                  mut query: Query<'_, '_, (&mut SliderState, Option<&mut A11yNode>)>| {
                if !trigger.new_value.is_finite() {
                    return;
                }
                if let Ok((mut state, a11y)) = query.get_mut(slider_entity) {
                    let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
                    let clamped = trigger.new_value.clamp(lo, hi) + 0.0;
                    if (state.as_ref().current - clamped).abs() > SLIDER_VALUE_EPSILON {
                        state.current = clamped;
                        if let Some(mut node) = a11y {
                            systems::sync_slider_a11y(state.as_ref(), &mut node, None);
                        }
                    }
                }
            },
        );
    }
}

fn attach_slider_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    attach_slider_track_press_observer(cmd, slider_entity, track_entity);
    attach_slider_track_drag_observers(cmd, slider_entity, track_entity);

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, slider_entity);
            }
        },
    );

    cmd.observe(
        move |_: On<'_, '_, OnBlur>, mut entries: Query<'_, '_, &mut DirectNumericEntry>| {
            if let Ok(mut entry) = entries.get_mut(slider_entity)
                && entry.as_ref().active
            {
                entry.active = false;
                entry.buffer.clear();
            }
        },
    );

    attach_slider_state_and_signal_observers(cmd, slider_entity, bind_signal, state_key);
}
