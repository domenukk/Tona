//! Modern interactive controls: [`Checkbox`], [`SegmentedControl`] (with FLIP indicator),
//! and interactive dual-thumb [`RangeSlider`].

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, ui::RelativeCursorPosition};
use bevy_picking::prelude::{PointerClick, PointerDrag};
use vut_core::{A11yToggled, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    animations::{SlidingIndicator, SlidingIndicatorItem, bindings::spawn_sliding_pill_child},
    environment::VutEnvironment,
    focus::{
        ActiveFocusScope, FocusActivate, FocusBumperStep, FocusManager, FocusScope,
        next_auto_tab_index, set_focus,
    },
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

/// Tri-state checkbox component (`false`, `true`, or `indeterminate`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckboxState {
    /// Checked flag.
    pub checked: bool,
    /// Indeterminate / mixed flag.
    pub indeterminate: bool,
    /// Optional bound `Signal<bool>`.
    pub bind: Option<Entity>,
}

/// Marker linking a checkbox box visual to its owning [`CheckboxState`] entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct CheckboxBoxMarker(pub Entity);

/// Marker linking a checkbox checkmark text to its owning [`CheckboxState`] entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct CheckboxMarkText(pub Entity);

/// Accessible tri-state [`Checkbox`] widget with `48 dp` touch target and `Signal<bool>` binding.
#[derive(Debug)]
pub struct Checkbox {
    /// Label text.
    pub label: String,
    /// Initial checked value.
    pub checked: bool,
    /// Initial indeterminate flag.
    pub indeterminate: bool,
    /// Optional `Signal<bool>` entity.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Checkbox {
    /// Creates an unchecked checkbox with `label`.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            checked: false,
            indeterminate: false,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets initial checked state.
    #[must_use]
    pub const fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Sets indeterminate/mixed state.
    #[must_use]
    pub const fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    /// Binds to a `Signal<bool>`.
    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }
}

impl HasModifier for Checkbox {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn toggle_checkbox(
    entity: Entity,
    q: &mut Query<'_, '_, (&mut CheckboxState, &mut A11yNode)>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok((mut st, mut a11y)) = q.get_mut(entity) {
        st.indeterminate = false;
        st.checked = !st.checked;
        a11y.toggled = Some(if st.checked {
            A11yToggled::True
        } else {
            A11yToggled::False
        });
        if let Some(sig) = st.bind {
            commands.set_signal(sig, st.checked);
        }
    }
}

fn spawn_checkbox_children(
    p: &mut ChildSpawnerCommands<'_>,
    entity: Entity,
    state: CheckboxState,
    label: String,
) {
    p.spawn((
        Node {
            width: Val::Px(20.0),
            height: Val::Px(20.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        CheckboxBoxMarker(entity),
        ThemedStyle {
            surface: Some(if state.checked || state.indeterminate {
                SurfaceRole::Primary
            } else {
                SurfaceRole::Sunken
            }),
            border: Some(BorderRole::Outline),
            radius: Some(RadiusRole::Sm),
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|b| {
        let initial_glyph = if state.indeterminate {
            Some(vut_core::IconGlyph::Minus)
        } else if state.checked {
            Some(vut_core::IconGlyph::Check)
        } else {
            None
        };
        b.spawn((
            Node {
                width: Val::Px(13.0),
                height: Val::Px(13.0),
                ..default()
            },
            CheckboxMarkText(entity),
            crate::surfaces::VutIconSurface {
                glyph: initial_glyph,
                ink: InkRole::OnPrimary,
                color_override: None,
                stroke: 0.145,
                mirror_in_rtl: false,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
    });
    p.spawn((
        Text::new(label),
        ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
        Pickable::IGNORE,
    ));
}

fn attach_checkbox_observers(cmd: &mut EntityCommands<'_>, entity: Entity, bind: Option<Entity>) {
    cmd.observe(
        move |_: On<'_, '_, PointerClick>,
              mut q: Query<'_, '_, (&mut CheckboxState, &mut A11yNode)>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if let Some(mut fm) = focus_mgr {
                set_focus(&mut fm, &mut commands, entity);
            }
            toggle_checkbox(entity, &mut q, &mut commands);
        },
    );
    cmd.observe(
        move |_: On<'_, '_, FocusActivate>,
              mut q: Query<'_, '_, (&mut CheckboxState, &mut A11yNode)>,
              mut commands: Commands<'_, '_>| {
            toggle_checkbox(entity, &mut q, &mut commands);
        },
    );

    if let Some(sig) = bind {
        cmd.commands().observe_signal_scoped(
            sig,
            entity,
            move |trigger: On<'_, '_, OnChange<bool>>,
                  mut q: Query<'_, '_, (&mut CheckboxState, &mut A11yNode)>| {
                if let Ok((mut st, mut a11y)) = q.get_mut(entity)
                    && (st.as_ref().checked != trigger.new_value || st.as_ref().indeterminate)
                {
                    st.checked = trigger.new_value;
                    st.indeterminate = false;
                    a11y.toggled = Some(if trigger.new_value {
                        A11yToggled::True
                    } else {
                        A11yToggled::False
                    });
                }
            },
        );
    }
}

impl Widget for Checkbox {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let init_toggled = if self.indeterminate {
            A11yToggled::Mixed
        } else if self.checked {
            A11yToggled::True
        } else {
            A11yToggled::False
        };
        let state = CheckboxState {
            checked: self.checked,
            indeterminate: self.indeterminate,
            bind: self.bind,
        };
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Rem(0.55),
                min_height: Val::Px(32.0),
                ..default()
            },
            Button,
            Interaction::None,
            state,
            TouchTargetMinimum {
                pointer_min: Vec2::new(32.0, 32.0),
                touch_min: Vec2::new(48.0, 48.0),
            },
            A11yNode::new(A11yRole::Checkbox)
                .label(self.label.clone())
                .toggled(init_toggled),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let entity = cmd.id();

        cmd.with_children(|p| {
            spawn_checkbox_children(p, entity, state, self.label);
        });
        attach_checkbox_observers(&mut cmd, entity, self.bind);

        entity
    }
}

/// Syncs checkbox visual indicators strictly on state changes.
pub fn sync_checkbox_visuals(
    changed: Query<'_, '_, Entity, Changed<CheckboxState>>,
    states: Query<'_, '_, &CheckboxState>,
    mut boxes: Query<'_, '_, (&CheckboxBoxMarker, &mut ThemedStyle)>,
    mut marks: Query<'_, '_, (&CheckboxMarkText, &mut crate::surfaces::VutIconSurface)>,
) {
    if changed.is_empty() {
        return;
    }
    for (marker, mut style) in &mut boxes {
        if changed.contains(marker.0)
            && let Ok(st) = states.get(marker.0)
        {
            let desired = Some(if st.checked || st.indeterminate {
                SurfaceRole::Primary
            } else {
                SurfaceRole::Sunken
            });
            if style.as_ref().surface != desired {
                style.surface = desired;
            }
        }
    }
    for (marker, mut icon) in &mut marks {
        if changed.contains(marker.0)
            && let Ok(st) = states.get(marker.0)
        {
            let desired = if st.indeterminate {
                Some(vut_core::IconGlyph::Minus)
            } else if st.checked {
                Some(vut_core::IconGlyph::Check)
            } else {
                None
            };
            if icon.as_ref().glyph != desired {
                icon.glyph = desired;
            }
        }
    }
}

/// State component for [`SegmentedControl`].
#[derive(Component, Debug, Clone)]
pub struct SegmentedControlState {
    /// Active segment index.
    pub active: usize,
    /// Total number of segments.
    pub count: usize,
    /// Optional bound `Signal<usize>`.
    pub bind: Option<Entity>,
}

/// Marker linking a segment item button to its owning [`SegmentedControlState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SegmentItemMarker {
    /// Owning segmented control entity.
    pub owner: Entity,
    /// Segment index.
    pub index: usize,
}

/// Marker linking a segment label text to its owning [`SegmentedControlState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SegmentLabelMarker {
    /// Owning segmented control entity.
    pub owner: Entity,
    /// Segment index.
    pub index: usize,
}

/// Modern segmented pill control with FLIP layout glide, monochrome inactive segments,
/// roving keyboard/bumper cycling, and `Signal<usize>` binding.
#[derive(Debug)]
pub struct SegmentedControl {
    /// Segment labels.
    pub labels: Vec<String>,
    /// Initial active index.
    pub initial: usize,
    /// Optional `Signal<usize>` binding.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl SegmentedControl {
    /// Creates a segmented control from `labels`.
    #[must_use]
    pub fn new(labels: &[&str]) -> Self {
        Self {
            labels: labels.iter().map(|s| (*s).to_owned()).collect(),
            initial: 0,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets initial selected index.
    #[must_use]
    pub const fn initial(mut self, idx: usize) -> Self {
        self.initial = idx;
        self
    }

    /// Binds to a `Signal<usize>`.
    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }
}

impl HasModifier for SegmentedControl {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn activate_segment(
    owner: Entity,
    idx: usize,
    q: &mut Query<'_, '_, &mut SegmentedControlState>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(mut st) = q.get_mut(owner)
        && st.active != idx
    {
        st.active = idx;
        if let Some(sig) = st.bind {
            commands.set_signal(sig, idx);
        }
    }
}

fn spawn_segment_item(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    idx: usize,
    count: usize,
    active: bool,
    lbl: String,
) {
    p.spawn((
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(32.0),
            padding: UiRect::axes(Val::Rem(0.75), Val::Rem(0.3)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        ZIndex(1),
        Button,
        Interaction::None,
        SegmentItemMarker { owner, index: idx },
        SlidingIndicatorItem { owner, index: idx },
        TouchTargetMinimum {
            pointer_min: Vec2::new(40.0, 32.0),
            touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::Transparent),
            radius: Some(RadiusRole::Sm),
            interactive_state_layer: !active,
            force_borderless: true,
            ..default()
        },
        A11yNode::new(A11yRole::Tab)
            .label(lbl.clone())
            .selected(active)
            .set_position(idx + 1, count),
        next_auto_tab_index(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new(lbl),
            SegmentLabelMarker { owner, index: idx },
            ThemedStyle::text(
                TextRole::Label,
                if active {
                    InkRole::OnPrimary
                } else {
                    InkRole::OnSurfaceMuted
                },
            ),
            Pickable::IGNORE,
        ));
    })
    .observe(
        move |_: On<'_, '_, PointerClick>,
              mut q: Query<'_, '_, &mut SegmentedControlState>,
              mut commands: Commands<'_, '_>| {
            activate_segment(owner, idx, &mut q, &mut commands);
        },
    )
    .observe(
        move |_: On<'_, '_, FocusActivate>,
              mut q: Query<'_, '_, &mut SegmentedControlState>,
              mut commands: Commands<'_, '_>| {
            activate_segment(owner, idx, &mut q, &mut commands);
        },
    );
}

impl Widget for SegmentedControl {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let count = self.labels.len();
        let start = self.initial.min(count.saturating_sub(1));
        let bind_sig = self.bind;
        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Relative,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(4.0)),
                ..default()
            },
            SegmentedControlState {
                active: start,
                count,
                bind: bind_sig,
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                radius: Some(RadiusRole::Md),
                force_borderless: true,
                ..default()
            },
            A11yNode::new(A11yRole::TabList).label("Segmented Control"),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();

        cmd.with_children(|p| {
            if count > 0 {
                spawn_sliding_pill_child(p, owner, start, SurfaceRole::Primary, RadiusRole::Sm);
            }
            for (idx, lbl) in self.labels.into_iter().enumerate() {
                spawn_segment_item(p, owner, idx, count, idx == start, lbl);
            }
        });

        if let Some(sig) = bind_sig {
            parent.commands().observe_signal_scoped(
                sig,
                owner,
                move |trigger: On<'_, '_, OnChange<usize>>,
                      mut q: Query<'_, '_, &mut SegmentedControlState>| {
                    if let Ok(mut st) = q.get_mut(owner)
                        && trigger.new_value < st.count
                        && st.as_ref().active != trigger.new_value
                    {
                        st.active = trigger.new_value;
                    }
                },
            );
        }

        owner
    }
}

/// Handles keyboard arrows and scoped `LB`/`RB` bumper stepping on [`SegmentedControl`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_segmented_control_navigation(
    mut bumpers: MessageReader<'_, '_, FocusBumperStep>,
    active_scope: Option<Res<'_, ActiveFocusScope>>,
    mut q: Query<'_, '_, (&mut SegmentedControlState, Option<&FocusScope>)>,
    mut commands: Commands<'_, '_>,
) {
    let mut delta = 0_i32;
    for b in bumpers.read() {
        delta = delta.saturating_add(b.delta);
    }
    if delta == 0 {
        return;
    }
    let scope = active_scope
        .as_deref()
        .copied()
        .unwrap_or_else(ActiveFocusScope::default);
    for (mut st, fs) in &mut q {
        if st.count == 0 || !scope.matches(fs) {
            continue;
        }
        let next = if delta > 0 {
            (st.active + 1) % st.count
        } else {
            (st.active + st.count - 1) % st.count
        };
        if next != st.active {
            st.active = next;
            if let Some(sig) = st.bind {
                commands.set_signal(sig, next);
            }
        }
        break;
    }
}

/// Syncs segment active index into its GPU [`SlidingIndicator`] and updates `AccessKit` selection.
pub fn sync_segmented_control_visuals(
    changed: Query<'_, '_, Entity, Changed<SegmentedControlState>>,
    states: Query<'_, '_, &SegmentedControlState>,
    mut indicators: Query<'_, '_, &mut SlidingIndicator>,
    mut items: Query<'_, '_, (&SegmentItemMarker, &mut ThemedStyle, &mut A11yNode)>,
) {
    if changed.is_empty() {
        return;
    }
    for mut ind in &mut indicators {
        if changed.contains(ind.owner)
            && let Ok(st) = states.get(ind.owner)
            && ind.as_ref().active_index != st.active
        {
            ind.active_index = st.active;
        }
    }
    for (m, mut style, mut a11y) in &mut items {
        if changed.contains(m.owner)
            && let Ok(st) = states.get(m.owner)
        {
            let active = st.active == m.index;
            if style.as_ref().interactive_state_layer == active {
                style.interactive_state_layer = !active;
            }
            if a11y.as_ref().is_selected != active {
                a11y.is_selected = active;
            }
        }
    }
}

type SegLabelQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SegmentLabelMarker,
        &'static mut ThemedStyle,
        &'static mut TextColor,
    ),
>;

/// Post-layout overlap contrast solver for [`SegmentedControl`] labels.
///
/// Runs right after [`crate::animations::update_sliding_indicators`] and assigns
/// `InkRole::OnPrimary` strictly while the gliding pill physically covers a segment's center —
/// guaranteeing zero 1-frame low-contrast flashes on selection changes or mid-glide frames.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_segmented_control_label_ink(
    active_theme: Option<Res<'_, crate::theme::ActiveTheme>>,
    states: Query<'_, '_, &SegmentedControlState>,
    indicators: Query<'_, '_, Ref<'_, SlidingIndicator>>,
    geom_q: Query<'_, '_, (&ComputedNode, &UiGlobalTransform)>,
    items_q: Query<'_, '_, (Entity, &SegmentItemMarker)>,
    mut labels: SegLabelQuery<'_, '_>,
) {
    let theme_dirty = active_theme.as_ref().is_some_and(DetectChanges::is_changed);
    let ind_dirty = indicators
        .iter()
        .any(|i| i.is_changed() || (i.initialized && !i.is_settled()));
    if !theme_dirty && !ind_dirty {
        return;
    }
    for (m, mut style, mut tc) in &mut labels {
        let Ok(st) = states.get(m.owner) else {
            continue;
        };
        let pill_covers = indicators.iter().find(|ind| ind.owner == m.owner).map_or(
            st.active == m.index,
            |ind| {
                if !ind.initialized {
                    return st.active == m.index;
                }
                let Ok((ow_cn, ow_gt)) = geom_q.get(m.owner) else {
                    return st.active == m.index;
                };
                let inv = ow_cn.inverse_scale_factor().max(1.0e-4);
                let ow_left = (ow_gt.translation.x - ow_cn.size().x * 0.5) * inv;
                let pill_l = ind.rect_spring.value.x;
                let pill_r = pill_l + ind.rect_spring.value.z;
                let Some((ie, _)) = items_q
                    .iter()
                    .find(|(_, im)| im.owner == m.owner && im.index == m.index)
                else {
                    return st.active == m.index;
                };
                let Ok((ic, ig)) = geom_q.get(ie) else {
                    return st.active == m.index;
                };
                let iw = (ic.size().x * inv).max(1.0);
                let il = ig.translation.x * inv - iw * 0.5 - ow_left;
                let ir = il + iw;
                let overlap = (ir.min(pill_r) - il.max(pill_l)).max(0.0);
                overlap >= iw * 0.46
            },
        );
        let role = if pill_covers {
            InkRole::OnPrimary
        } else if st.active == m.index {
            InkRole::OnSurface
        } else {
            InkRole::OnSurfaceMuted
        };
        if style.as_ref().ink != Some(role) {
            style.ink = Some(role);
            if let Some(theme) = active_theme.as_deref() {
                let c = crate::theme::rgba_to_bevy(ThemedStyle::resolve_ink(role, theme.spec()));
                if tc.as_ref().0 != c {
                    tc.0 = c;
                }
            }
        }
    }
}

/// Dual-thumb `[low, high]` range slider state.
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeSliderState {
    /// Minimum range bound.
    pub min: f32,
    /// Maximum range bound.
    pub max: f32,
    /// Lower selected bound.
    pub low: f32,
    /// Upper selected bound.
    pub high: f32,
}

/// Marker linking a range slider fill bar to its owning [`RangeSliderState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeFillMarker(pub Entity);

/// Marker linking a range slider tabular readout to its owning [`RangeSliderState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeReadoutMarker(pub Entity);

/// Dual-thumb `[low, high]` range slider with tabular numeric range display.
#[derive(Debug)]
pub struct RangeSlider {
    /// Label text.
    pub label: String,
    /// Minimum bound.
    pub min: f32,
    /// Maximum bound.
    pub max: f32,
    /// Initial lower value.
    pub low: f32,
    /// Initial upper value.
    pub high: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl RangeSlider {
    /// Creates a dual-thumb range slider.
    #[must_use]
    pub fn new(label: impl Into<String>, min: f32, max: f32, low: f32, high: f32) -> Self {
        let (lo_b, hi_b) = if min <= max { (min, max) } else { (max, min) };
        let l = low.clamp(lo_b, hi_b);
        let h = high.clamp(l, hi_b);
        Self {
            label: label.into(),
            min: lo_b,
            max: hi_b,
            low: l,
            high: h,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for RangeSlider {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Marker linking a range-slider thumb handle (`is_high = false` low, `true` high) to its owner.
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeThumbMarker {
    /// Owning [`RangeSlider`] entity.
    pub owner: Entity,
    /// `false` = lower bound thumb, `true` = upper bound thumb.
    pub is_high: bool,
}

fn update_range_from_cursor(
    rel_opt: Option<&RelativeCursorPosition>,
    st: &mut RangeSliderState,
    a11y_opt: Option<&mut A11yNode>,
) {
    let Some(norm) = rel_opt.and_then(|r| r.normalized) else {
        return;
    };
    let t = (norm.x + 0.5).clamp(0.0, 1.0);
    let val = st.min + t * (st.max - st.min);
    if (val - st.low).abs() <= (val - st.high).abs() {
        st.low = val.min(st.high);
    } else {
        st.high = val.max(st.low);
    }
    if let Some(a11y) = a11y_opt {
        a11y.value_now = Some(st.low);
        a11y.value = Some(format!("{:.0} - {:.0}", st.low, st.high));
    }
}

fn handle_range_track_input(
    owner: Entity,
    track_ent: Entity,
    rel_q: &Query<'_, '_, &RelativeCursorPosition>,
    st_q: &mut Query<'_, '_, (&mut RangeSliderState, Option<&mut A11yNode>)>,
) {
    if let Ok((mut st, mut a11y)) = st_q.get_mut(owner) {
        let rel = match rel_q.get(track_ent) {
            Ok(r) => Some(r),
            Err(err) => {
                tracing::debug!("RangeSlider track missing RelativeCursorPosition: {err}");
                None
            }
        };
        update_range_from_cursor(rel, &mut st, a11y.as_deref_mut());
    }
}

const RANGE_HIT_HEIGHT_PX: f32 = 24.0;
const RANGE_TRACK_HEIGHT_PX: f32 = 5.0;
const RANGE_THUMB_DIAMETER_PX: f32 = 14.0;
const RANGE_THUMB_HALF_PX: f32 = RANGE_THUMB_DIAMETER_PX * 0.5;

fn spawn_range_thumb(
    rail: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    left_pct: f32,
    is_high: bool,
) {
    rail.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left_pct),
            top: Val::Percent(50.0),
            width: Val::Px(RANGE_THUMB_DIAMETER_PX),
            height: Val::Px(RANGE_THUMB_DIAMETER_PX),
            margin: UiRect {
                left: Val::Px(-RANGE_THUMB_HALF_PX),
                top: Val::Px(-RANGE_THUMB_HALF_PX),
                ..UiRect::ZERO
            },
            ..default()
        },
        RangeThumbMarker { owner, is_high },
        ThemedStyle {
            surface: Some(SurfaceRole::Primary),
            radius: Some(RadiusRole::Full),
            elevation: Some(1),
            force_borderless: true,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

fn spawn_range_track(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    start_pct: f32,
    end_pct: f32,
    width_pct: f32,
) {
    // Invisible hit wrapper absorbs pointer/touch TouchTargetMinimum height (24 dp / 48 dp)
    // while keeping the visual rail strictly 5 px tall and thumbs centered on the rail.
    let track_ent = p
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(RANGE_HIT_HEIGHT_PX),
                align_items: AlignItems::Center,
                position_type: PositionType::Relative,
                ..default()
            },
            RelativeCursorPosition::default(),
            TouchTargetMinimum {
                pointer_min: Vec2::new(120.0, RANGE_HIT_HEIGHT_PX),
                touch_min: Vec2::new(120.0, 48.0),
            },
        ))
        .with_children(|hit| {
            hit.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(RANGE_TRACK_HEIGHT_PX),
                    position_type: PositionType::Relative,
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Sunken),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|rail| {
                rail.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(start_pct),
                        top: Val::Px(0.0),
                        width: Val::Percent(width_pct),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    RangeFillMarker(owner),
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
                spawn_range_thumb(rail, owner, start_pct, false);
                spawn_range_thumb(rail, owner, end_pct, true);
            });
        })
        .id();

    p.commands().entity(track_ent).observe(
        move |_: On<'_, '_, PointerClick>,
              rel_q: Query<'_, '_, &RelativeCursorPosition>,
              mut st_q: Query<'_, '_, (&mut RangeSliderState, Option<&mut A11yNode>)>| {
            handle_range_track_input(owner, track_ent, &rel_q, &mut st_q);
        },
    );
    p.commands().entity(track_ent).observe(
        move |_: On<'_, '_, PointerDrag>,
              rel_q: Query<'_, '_, &RelativeCursorPosition>,
              mut st_q: Query<'_, '_, (&mut RangeSliderState, Option<&mut A11yNode>)>| {
            handle_range_track_input(owner, track_ent, &rel_q, &mut st_q);
        },
    );
}

impl Widget for RangeSlider {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let span = (self.max - self.min).max(f32::EPSILON);
        let start_pct = ((self.low - self.min) / span * 100.0).clamp(0.0, 100.0);
        let end_pct = ((self.high - self.min) / span * 100.0).clamp(start_pct, 100.0);
        let width_pct = (end_pct - start_pct).max(0.0);
        let init_text = format!("{:.0} - {:.0}", self.low, self.high);
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Rem(0.35),
                ..default()
            },
            RangeSliderState {
                min: self.min,
                max: self.max,
                low: self.low,
                high: self.high,
            },
            A11yNode::new(A11yRole::Slider)
                .label(self.label.clone())
                .value(init_text.clone())
                .range(self.min, self.max, self.low),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();

        cmd.with_children(|p| {
            p.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                width: Val::Percent(100.0),
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(self.label),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                ));
                hdr.spawn((
                    Text::new(init_text),
                    RangeReadoutMarker(owner),
                    ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                ));
            });

            spawn_range_track(p, owner, start_pct, end_pct, width_pct);
        });

        owner
    }
}

/// Syncs [`RangeSlider`] fill bars, dual thumbs, and tabular readouts when bounds mutate.
pub fn sync_range_slider_visuals(
    changed: Query<'_, '_, Entity, Changed<RangeSliderState>>,
    states: Query<'_, '_, &RangeSliderState>,
    mut fills: Query<'_, '_, (&RangeFillMarker, &mut Node), Without<RangeThumbMarker>>,
    mut thumbs: Query<'_, '_, (&RangeThumbMarker, &mut Node), Without<RangeFillMarker>>,
    mut readouts: Query<'_, '_, (&RangeReadoutMarker, &mut Text)>,
) {
    if changed.is_empty() {
        return;
    }
    for (m, mut node) in &mut fills {
        if changed.contains(m.0)
            && let Ok(st) = states.get(m.0)
        {
            let span = (st.max - st.min).max(f32::EPSILON);
            let start_pct = ((st.low - st.min) / span * 100.0).clamp(0.0, 100.0);
            let width_pct = ((st.high - st.low) / span * 100.0).clamp(0.0, 100.0 - start_pct);
            node.left = Val::Percent(start_pct);
            node.width = Val::Percent(width_pct);
        }
    }
    for (thumb, mut node) in &mut thumbs {
        if changed.contains(thumb.owner)
            && let Ok(st) = states.get(thumb.owner)
        {
            let span = (st.max - st.min).max(f32::EPSILON);
            let val = if thumb.is_high { st.high } else { st.low };
            let pct = ((val - st.min) / span * 100.0).clamp(0.0, 100.0);
            node.left = Val::Percent(pct);
        }
    }
    for (m, mut txt) in &mut readouts {
        if changed.contains(m.0)
            && let Ok(st) = states.get(m.0)
        {
            txt.0 = format!("{:.0} - {:.0}", st.low, st.high);
        }
    }
}
