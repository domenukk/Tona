//! Modern interactive controls: [`Checkbox`], [`SegmentedControl`] (with pill or analytical
//! non-pill [`vut_core::StylizedSurfaceSpec`] sliding indicator), and dual-thumb [`RangeSlider`].

mod range_slider;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{
        ButtonState,
        keyboard::{KeyCode, KeyboardInput},
    },
    prelude::*,
};
use bevy_picking::prelude::PointerClick;
pub use range_slider::{
    RangeFillMarker, RangeReadoutMarker, RangeSlider, RangeSliderRuntime, RangeSliderState,
    RangeThumbMarker, RangeTrackMarker, handle_range_slider_keyboard,
    handle_range_slider_touch_capture, sync_range_slider_visuals,
};
use vut_core::{A11yToggled, StylizedSurfaceSpec, TextDirection, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    animations::{
        SlidingIndicator, SlidingIndicatorItem,
        bindings::{spawn_sliding_contour_child, spawn_sliding_pill_child},
    },
    environment::VutEnvironment,
    focus::{
        ActiveFocusScope, FocusActivate, FocusAxisCapture, FocusBumperStep, FocusManager,
        FocusScope, FocusStepValue, next_auto_tab_index, reveal_focus_visible,
        set_focus_from_pointer,
    },
    responsive::TextDirectionRes,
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
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut q: Query<'_, '_, (&mut CheckboxState, &mut A11yNode)>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_mgr {
                set_focus_from_pointer(&mut fm, &mut commands, entity);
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

/// Modern segmented control with GPU sliding indicator and `Signal<usize>` binding.
///
/// Defaults to a rounded pill indicator, or renders any analytical non-pill
/// [`StylizedSurfaceSpec`] via [`Self::indicator_contour`] with RTL-aware keyboard/gamepad stepping.
#[derive(Debug)]
pub struct SegmentedControl {
    /// Segment labels.
    pub labels: Vec<String>,
    /// Initial active index.
    pub initial: usize,
    /// Optional `Signal<usize>` binding.
    pub bind: Option<Entity>,
    /// Optional non-pill analytical contour for the sliding selection indicator.
    pub indicator_contour: Option<Box<StylizedSurfaceSpec>>,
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
            indicator_contour: None,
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

    /// Replaces the default rounded indicator with an analytical non-pill [`StylizedSurfaceSpec`]
    /// (e.g., chamfered octagon, slanted parallelogram, asymmetric cut card, or ziggurat).
    #[must_use]
    pub fn indicator_contour(mut self, spec: StylizedSurfaceSpec) -> Self {
        self.indicator_contour = Some(Box::new(spec));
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
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut q: Query<'_, '_, &mut SegmentedControlState>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_mgr {
                set_focus_from_pointer(&mut fm, &mut commands, owner);
            }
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
        let indicator_contour = self.indicator_contour;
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
            FocusAxisCapture::Horizontal,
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
                if let Some(spec) = indicator_contour {
                    spawn_sliding_contour_child(p, owner, start, *spec, SurfaceRole::Primary);
                } else {
                    spawn_sliding_pill_child(p, owner, start, SurfaceRole::Primary, RadiusRole::Sm);
                }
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

/// Bundled navigation message streams consumed by [`handle_segmented_control_navigation`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SegmentedNavMessages<'w, 's> {
    bumpers: MessageReader<'w, 's, FocusBumperStep>,
    steps: MessageReader<'w, 's, FocusStepValue>,
    keys: MessageReader<'w, 's, KeyboardInput>,
    dir: Option<Res<'w, TextDirectionRes>>,
}

impl core::fmt::Debug for SegmentedNavMessages<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SegmentedNavMessages")
            .finish_non_exhaustive()
    }
}

fn resolve_segment_owner(
    entity: Entity,
    states: &Query<'_, '_, (&mut SegmentedControlState, Option<&FocusScope>)>,
    items: &Query<'_, '_, &SegmentItemMarker>,
) -> Option<Entity> {
    if states.contains(entity) {
        Some(entity)
    } else {
        items.get(entity).map_or(None, |m| Some(m.owner))
    }
}

/// Handles RTL-aware keyboard `ArrowLeft`/`ArrowRight`/`Home`/`End`, gamepad [`FocusStepValue`],
/// and scoped `LB`/`RB` bumper stepping on [`SegmentedControl`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_segmented_control_navigation(
    mut msgs: SegmentedNavMessages<'_, '_>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    active_scope: Option<Res<'_, ActiveFocusScope>>,
    items: Query<'_, '_, &SegmentItemMarker>,
    mut q: Query<'_, '_, (&mut SegmentedControlState, Option<&FocusScope>)>,
    mut commands: Commands<'_, '_>,
) {
    let is_rtl = msgs
        .dir
        .as_deref()
        .is_some_and(|d| d.0 == TextDirection::Rtl);
    let mut bumper_delta = 0_i32;
    for b in msgs.bumpers.read() {
        bumper_delta = bumper_delta.saturating_add(b.delta);
    }
    if bumper_delta != 0 {
        let scope = active_scope
            .as_deref()
            .copied()
            .unwrap_or_else(ActiveFocusScope::default);
        for (mut st, fs) in &mut q {
            if st.count == 0 || !scope.matches(fs) {
                continue;
            }
            let next = if bumper_delta > 0 {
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

    for step in msgs.steps.read() {
        if let Some(owner) = resolve_segment_owner(step.target, &q, &items)
            && let Ok((mut st, _)) = q.get_mut(owner)
            && st.count > 0
            && step.delta.abs() > f32::EPSILON
        {
            if let Some(fm) = focus_mgr.as_deref_mut() {
                reveal_focus_visible(fm);
            }
            let forward = (step.delta > 0.0) ^ is_rtl;
            let next = if forward {
                (st.active + 1).min(st.count - 1)
            } else {
                st.active.saturating_sub(1)
            };
            if next != st.active {
                st.active = next;
                if let Some(sig) = st.bind {
                    commands.set_signal(sig, next);
                }
            }
        }
    }

    let focused_owner = focus_mgr
        .as_deref()
        .and_then(|fm| fm.focused_entity)
        .and_then(|e| resolve_segment_owner(e, &q, &items));
    let Some(owner) = focused_owner else {
        msgs.keys.clear();
        return;
    };
    let Ok((mut st, _)) = q.get_mut(owner) else {
        msgs.keys.clear();
        return;
    };
    if st.count == 0 {
        msgs.keys.clear();
        return;
    }

    for ev in msgs.keys.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        let target = match ev.key_code {
            KeyCode::ArrowRight => Some(if is_rtl {
                st.active.saturating_sub(1)
            } else {
                (st.active + 1).min(st.count - 1)
            }),
            KeyCode::ArrowLeft => Some(if is_rtl {
                (st.active + 1).min(st.count - 1)
            } else {
                st.active.saturating_sub(1)
            }),
            KeyCode::Home => Some(0),
            KeyCode::End => Some(st.count - 1),
            _ => None,
        };
        if let Some(next) = target {
            if let Some(fm) = focus_mgr.as_deref_mut() {
                reveal_focus_visible(fm);
            }
            if next != st.active {
                st.active = next;
                if let Some(sig) = st.bind {
                    commands.set_signal(sig, next);
                }
            }
        }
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
    if labels.is_empty() {
        return;
    }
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
        let owner_ind = indicators.iter().find(|ind| ind.owner == m.owner);
        if !theme_dirty
            && owner_ind
                .as_ref()
                .is_some_and(|i| !i.is_changed() && (!i.initialized || i.is_settled()))
        {
            continue;
        }
        let pill_covers = owner_ind.map_or(st.active == m.index, |ind| {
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
        });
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
