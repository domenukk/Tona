//! Two-way `AccessKit` screen-reader bridge and accessibility preferences for VUT.
//!
//! Synchronizes widget semantics, `prefers-reduced-motion`, `prefers-reduced-transparency`,
//! `high_contrast`, `text_scale`, and live-region announcements.

use bevy::{
    a11y::{AccessibilityNode, ActionRequest},
    prelude::*,
};
pub use vut_core::{
    A11yAnnouncement, A11yAnnouncementQueue, A11yLivePriority, A11yNodeData, A11yNodeFlags,
    A11yPreferences, A11yRole, A11yToggled, ColorVisionMode,
};

use crate::{
    animations::MotionSettings,
    focus::{FocusActivate, FocusManager, FocusStepValue, set_focus},
    scroll::ScrollState,
    widget::{InsertBundle, Widget, WidgetExt},
    widgets::{slider::SliderState, text_input::TextInputState},
};

/// Global user/OS accessibility preferences resource (`reduced_motion`, `reduced_transparency`,
/// `high_contrast`, `text_scale`, `focus_ring_visibility`).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct A11yPreferencesRes(pub A11yPreferences);

/// Live-region screen-reader announcement queue resource (`Polite` and `Assertive`).
#[derive(Resource, Debug, Clone, Default)]
pub struct A11yAnnouncer(pub A11yAnnouncementQueue);

/// Marker for the hidden live-region entity announcing [`A11yAnnouncer`] messages to `AccessKit`.
#[derive(Component, Debug)]
pub struct A11yLiveRegionNode;

/// Accessibility metadata component synced live to `bevy_a11y::AccessibilityNode` (`AccessKit`).
#[derive(Component, Debug, Clone)]
pub struct A11yNode {
    /// Semantic role.
    pub role: A11yRole,
    /// Accessible label (`aria-label`).
    pub label: Option<String>,
    /// Human-readable value text (`aria-valuetext`).
    pub value: Option<String>,
    /// Secondary hint or validation description (`aria-description`).
    pub hint: Option<String>,
    /// Marks item selected (`aria-selected`).
    pub is_selected: bool,
    /// Compact accessibility boolean flags (`HIDDEN`, `DISABLED`, `MODAL`, `INVALID`).
    pub flags: A11yNodeFlags,
    /// Tri-state toggle value (`Checkbox`, `Switch`, `ToggleButton`).
    pub toggled: Option<A11yToggled>,
    /// Disclosure / combobox / tree expanded state.
    pub is_expanded: Option<bool>,
    /// Minimum numeric range bound.
    pub value_min: Option<f32>,
    /// Maximum numeric range bound.
    pub value_max: Option<f32>,
    /// Current numeric value.
    pub value_now: Option<f32>,
    /// Step increment for screen-reader `Increment`/`Decrement`.
    pub value_step: Option<f32>,
    /// 1-based position inside virtualized lists/tables/tabs (`aria-posinset`).
    pub position_in_set: Option<usize>,
    /// Total count inside virtualized lists/tables/tabs (`aria-setsize`).
    pub size_of_set: Option<usize>,
    /// Live-region politeness priority.
    pub live: A11yLivePriority,
}

impl A11yNode {
    /// Creates an empty [`A11yNode`] with `role`.
    #[must_use]
    pub const fn new(role: A11yRole) -> Self {
        Self {
            role,
            label: None,
            value: None,
            hint: None,
            is_selected: false,
            flags: A11yNodeFlags::NONE,
            toggled: None,
            is_expanded: None,
            value_min: None,
            value_max: None,
            value_now: None,
            value_step: None,
            position_in_set: None,
            size_of_set: None,
            live: A11yLivePriority::Off,
        }
    }

    /// Sets accessible label (`aria-label`).
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets accessible value text.
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets secondary description/hint.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Sets numeric range `(min, max, current)`.
    #[must_use]
    pub const fn range(mut self, min: f32, max: f32, current: f32) -> Self {
        self.value_min = Some(min);
        self.value_max = Some(max);
        self.value_now = Some(current);
        self
    }

    /// Sets selected state.
    #[must_use]
    pub const fn selected(mut self, selected: bool) -> Self {
        self.is_selected = selected;
        self
    }

    /// Sets disabled state.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.flags.set(A11yNodeFlags::DISABLED, disabled);
        self
    }

    /// Sets hidden state (`aria-hidden`).
    #[must_use]
    pub const fn hidden(mut self, hidden: bool) -> Self {
        self.flags.set(A11yNodeFlags::HIDDEN, hidden);
        self
    }

    /// Sets expanded state (`aria-expanded`).
    #[must_use]
    pub const fn expanded(mut self, expanded: bool) -> Self {
        self.is_expanded = Some(expanded);
        self
    }

    /// Sets modal dialog flag (`aria-modal`).
    #[must_use]
    pub const fn modal(mut self, modal: bool) -> Self {
        self.flags.set(A11yNodeFlags::MODAL, modal);
        self
    }

    /// Sets invalid form input flag (`aria-invalid`).
    #[must_use]
    pub const fn invalid(mut self, invalid: bool) -> Self {
        self.flags.set(A11yNodeFlags::INVALID, invalid);
        self
    }

    /// Returns whether this node is hidden from assistive technology (`aria-hidden`).
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        self.flags.contains(A11yNodeFlags::HIDDEN)
    }

    /// Returns whether this control is disabled (`aria-disabled`).
    #[must_use]
    pub const fn is_disabled(&self) -> bool {
        self.flags.contains(A11yNodeFlags::DISABLED)
    }

    /// Returns whether this node is a modal dialog/sheet (`aria-modal`).
    #[must_use]
    pub const fn is_modal(&self) -> bool {
        self.flags.contains(A11yNodeFlags::MODAL)
    }

    /// Returns whether this form input is marked invalid (`aria-invalid`).
    #[must_use]
    pub const fn is_invalid(&self) -> bool {
        self.flags.contains(A11yNodeFlags::INVALID)
    }

    /// Sets tri-state toggle state.
    #[must_use]
    pub const fn toggled(mut self, state: A11yToggled) -> Self {
        self.toggled = Some(state);
        self
    }

    /// Sets live-region announcement priority.
    #[must_use]
    pub const fn live(mut self, live: A11yLivePriority) -> Self {
        self.live = live;
        self
    }

    /// Sets virtualized list/table `(position_in_set, size_of_set)`.
    #[must_use]
    pub const fn set_position(mut self, position: usize, total: usize) -> Self {
        self.position_in_set = Some(position);
        self.size_of_set = Some(total);
        self
    }

    /// Converts into pure `#![no_std]` [`vut_core::A11yNodeRef`] and projects directly to
    /// `accesskit::Node` without intermediate string clones.
    #[must_use]
    pub fn to_accesskit_node(&self) -> accesskit::Node {
        vut_core::A11yNodeRef {
            role: self.role,
            label: self.label.as_deref(),
            value: self.value.as_deref(),
            hint: self.hint.as_deref(),
            flags: self.flags.with(A11yNodeFlags::SELECTED, self.is_selected),
            toggled: self.toggled,
            is_expanded: self.is_expanded,
            value_min: self.value_min,
            value_max: self.value_max,
            value_now: self.value_now,
            value_step: self.value_step,
            position_in_set: self.position_in_set,
            size_of_set: self.size_of_set,
            live: self.live,
        }
        .to_accesskit_node()
    }
}

/// Creates an [`A11yNode`] pre-configured for a slider widget.
#[must_use]
pub fn a11y_slider(label: &str, min: f32, max: f32, current: f32) -> A11yNode {
    A11yNode::new(A11yRole::Slider)
        .label(label)
        .range(min, max, current)
        .value(format!("{current:.1}"))
}

/// Creates an [`A11yNode`] pre-configured for a button.
#[must_use]
pub fn a11y_button(label: &str) -> A11yNode {
    A11yNode::new(A11yRole::Button).label(label)
}

/// Creates an [`A11yNode`] pre-configured for a toggle button.
#[must_use]
pub fn a11y_toggle(label: &str, is_on: bool) -> A11yNode {
    A11yNode::new(A11yRole::ToggleButton)
        .label(label)
        .toggled(if is_on {
            A11yToggled::True
        } else {
            A11yToggled::False
        })
        .value(if is_on { "on" } else { "off" })
}

/// Creates an [`A11yNode`] pre-configured for a text field.
#[must_use]
pub fn a11y_text_field(label: &str, value: &str) -> A11yNode {
    A11yNode::new(A11yRole::TextField).label(label).value(value)
}

/// Extension trait adding accessibility helpers to any [`Widget`].
pub trait WidgetA11yExt: Widget + Sized {
    /// Adds an accessibility label (`aria-label`).
    fn a11y_label(self, label: impl Into<String>) -> InsertBundle<Self, A11yNode> {
        self.insert(A11yNode::new(A11yRole::None).label(label))
    }

    /// Adds a full accessibility node with role and label.
    fn a11y(self, role: A11yRole, label: impl Into<String>) -> InsertBundle<Self, A11yNode> {
        self.insert(A11yNode::new(role).label(label))
    }

    /// Hides this widget from the accessibility tree (`aria-hidden`).
    fn a11y_hidden(self) -> InsertBundle<Self, A11yNode> {
        self.insert(A11yNode::new(A11yRole::None).hidden(true))
    }
}

impl<W: Widget> WidgetA11yExt for W {}

/// Message emitted when assistive technology requests opening a widget's context menu.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VutContextMenuRequested {
    /// Target widget entity.
    pub target: Entity,
}

/// Message emitted when assistive technology invokes `Expand` or `Collapse` on a disclosure widget.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VutA11yToggleExpand {
    /// Target disclosure widget entity (`Accordion`, `TreeView` row, `Select` / `Combobox`).
    pub target: Entity,
    /// `true` for `Expand`, `false` for `Collapse`.
    pub expand: bool,
}

/// Plugin wiring two-way `AccessKit` synchronization, live-region announcements, and preference sync.
#[derive(Debug, Default)]
pub struct VutA11yPlugin;

impl Plugin for VutA11yPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<A11yPreferencesRes>()
            .init_resource::<A11yAnnouncer>()
            .add_message::<ActionRequest>()
            .add_message::<VutContextMenuRequested>()
            .add_message::<VutA11yToggleExpand>()
            .add_systems(Startup, spawn_live_region_node)
            .add_systems(
                Update,
                (
                    sync_a11y_preferences.run_if(resource_changed::<A11yPreferencesRes>),
                    handle_accesskit_action_requests,
                    flush_a11y_announcements.run_if(has_pending_a11y_announcements),
                ),
            )
            .add_systems(
                PostUpdate,
                sync_vut_a11y_to_accesskit.run_if(any_with_component::<A11yNode>),
            );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn has_pending_a11y_announcements(announcer: Res<'_, A11yAnnouncer>) -> bool {
    !announcer.0.is_empty()
}

fn spawn_live_region_node(mut commands: Commands<'_, '_>) {
    let mut ak = accesskit::Node::new(accesskit::Role::Alert);
    ak.set_live(accesskit::Live::Polite);
    commands.spawn((
        A11yLiveRegionNode,
        AccessibilityNode(ak),
        Name::new("VutA11yLiveRegion"),
    ));
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_a11y_preferences(
    prefs: Res<'_, A11yPreferencesRes>,
    mut motion: Option<ResMut<'_, MotionSettings>>,
    #[cfg(feature = "glass")] mut glass: Option<ResMut<'_, crate::surfaces::GlassConfig>>,
) {
    if !prefs.is_changed() {
        return;
    }
    if let Some(ref mut m) = motion {
        if prefs.0.reduced_motion {
            if m.as_ref().policy == vut_core::MotionPolicy::Full {
                m.policy = vut_core::MotionPolicy::Reduced;
            }
        } else if m.as_ref().policy == vut_core::MotionPolicy::Reduced {
            m.policy = vut_core::MotionPolicy::Full;
        }
    }
    #[cfg(feature = "glass")]
    if let Some(ref mut g) = glass
        && g.as_ref().reduced_transparency != prefs.0.reduced_transparency
    {
        g.reduced_transparency = prefs.0.reduced_transparency;
    }
}

type ChangedA11yNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static A11yNode,
        Option<&'static mut AccessibilityNode>,
    ),
    Or<(Added<A11yNode>, Changed<A11yNode>)>,
>;

/// Synchronizes changed [`A11yNode`] components onto Bevy's native `AccessibilityNode` (`AccessKit`).
pub fn sync_vut_a11y_to_accesskit(
    changed_q: ChangedA11yNodeQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, a11y, ak_opt) in changed_q {
        if a11y.is_hidden() {
            if ak_opt.is_some() {
                commands.entity(entity).remove::<AccessibilityNode>();
            }
            continue;
        }
        let next = a11y.to_accesskit_node();
        if let Some(mut ak) = ak_opt {
            ak.0 = next;
        } else {
            commands.entity(entity).insert(AccessibilityNode(next));
        }
    }
}

/// Drains [`A11yAnnouncer`] live-region messages into [`A11yLiveRegionNode`] for screen readers.
pub fn flush_a11y_announcements(
    mut announcer: ResMut<'_, A11yAnnouncer>,
    mut region_q: Query<'_, '_, &mut AccessibilityNode, With<A11yLiveRegionNode>>,
) {
    let Some(msg) = announcer.0.pop() else {
        return;
    };
    if let Ok(mut node) = region_q.single_mut() {
        node.0.set_live(msg.priority.to_accesskit());
        node.0.set_value(msg.text);
    }
}

type AccessKitSliderQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SliderState,
        Option<&'static crate::widgets::slider::SliderBindSignal>,
        Option<&'static crate::persistence::StateKey>,
    ),
>;

type AccessKitTextInputQuery<'w, 's> =
    Query<'w, 's, (&'static mut TextInputState, Option<&'static Children>)>;

/// Bundled widget queries for [`handle_accesskit_action_requests`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct AccessKitWidgetTargets<'w, 's> {
    sliders: AccessKitSliderQuery<'w, 's>,
    range_sliders: Query<'w, 's, &'static mut crate::widgets::modern::RangeSliderState>,
    encoders: Query<'w, 's, &'static mut crate::widgets::encoder::EncoderState>,
    faders: Query<'w, 's, &'static mut crate::widgets::fader::FaderState>,
    steppers: Query<'w, 's, &'static mut crate::widgets::mobile::StepperState>,
    text_inputs: AccessKitTextInputQuery<'w, 's>,
    a11y_nodes: Query<'w, 's, &'static mut A11yNode>,
    ti_texts:
        Query<'w, 's, &'static mut Text, With<crate::widgets::text_input::TextInputTextMarker>>,
    ti_placeholders: Query<
        'w,
        's,
        &'static mut Visibility,
        With<crate::widgets::text_input::TextInputPlaceholderMarker>,
    >,
    scroll_views: Query<'w, 's, &'static mut ScrollState>,
    widget_scroll_views: Query<'w, 's, &'static mut crate::widgets::scroll_view::ScrollState>,
}

impl core::fmt::Debug for AccessKitWidgetTargets<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AccessKitWidgetTargets")
            .finish_non_exhaustive()
    }
}

fn sync_text_input_after_a11y_edit(
    ti: &TextInputState,
    children_opt: Option<&Children>,
    a11y_opt: Option<&mut A11yNode>,
    targets_texts: &mut Query<
        '_,
        '_,
        &'static mut Text,
        With<crate::widgets::text_input::TextInputTextMarker>,
    >,
    targets_placeholders: &mut Query<
        '_,
        '_,
        &'static mut Visibility,
        With<crate::widgets::text_input::TextInputPlaceholderMarker>,
    >,
    commands: &mut Commands<'_, '_>,
) {
    use crate::signals::SignalCommandsExt;

    let display = ti.display_value();
    let is_empty = ti.value.is_empty();
    if let Some(sig) = ti.bind {
        commands.set_signal(sig, ti.value.clone());
    }
    if let Some(a11y) = a11y_opt {
        a11y.value = Some(display.clone());
    }
    if let Some(children) = children_opt {
        for child in children {
            if let Ok(mut txt) = targets_texts.get_mut(*child) {
                (**txt).clone_from(&display);
            }
            if let Ok(mut vis) = targets_placeholders.get_mut(*child) {
                *vis = if is_empty {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
        }
    }
}

fn apply_accesskit_numeric_value(
    target: Entity,
    next_val: f32,
    targets: &mut AccessKitWidgetTargets<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    if !next_val.is_finite() {
        return;
    }
    let mut a11y_opt = match targets.a11y_nodes.get_mut(target) {
        Ok(node) => Some(node),
        Err(err) => {
            tracing::trace!(?target, ?err, "AccessKit target has no A11yNode component");
            None
        }
    };
    if let Ok((mut sl, bind_opt, key_opt)) = targets.sliders.get_mut(target) {
        if !crate::widgets::slider::commit_slider_value(
            target,
            next_val,
            &mut sl,
            a11y_opt.as_mut(),
            bind_opt,
            key_opt,
            commands,
        ) {
            tracing::trace!(?target, next_val, "AccessKit slider SetValue unchanged");
        }
        return;
    }
    if let Ok(mut rs) = targets.range_sliders.get_mut(target) {
        let clamped = next_val.clamp(rs.min, rs.max);
        if (clamped - rs.low).abs() <= (clamped - rs.high).abs() {
            rs.low = clamped.min(rs.high);
        } else {
            rs.high = clamped.max(rs.low);
        }
        if let Some(ref mut a11y) = a11y_opt {
            a11y.value_now = Some(rs.low);
            a11y.value = Some(format!("{:.1}..{:.1}", rs.low, rs.high));
        }
        return;
    }
    if let Ok(mut enc) = targets.encoders.get_mut(target) {
        let clamped = next_val.clamp(enc.min, enc.max);
        enc.current = clamped;
        if let Some(ref mut a11y) = a11y_opt {
            a11y.value_now = Some(clamped);
            a11y.value = Some(format!("{clamped:.2}"));
        }
        return;
    }
    if let Ok(mut fad) = targets.faders.get_mut(target) {
        let clamped = next_val.clamp(fad.min, fad.max);
        fad.current = clamped;
        if let Some(ref mut a11y) = a11y_opt {
            a11y.value_now = Some(clamped);
            a11y.value = Some(format!("{clamped:.2}"));
        }
        return;
    }
    if let Ok(mut stp) = targets.steppers.get_mut(target) {
        let clamped = next_val.clamp(stp.min, stp.max);
        stp.value = clamped;
        if let Some(ref mut a11y) = a11y_opt {
            a11y.value_now = Some(clamped);
            a11y.value = Some(stp.format_value());
        }
    }
}

fn apply_accesskit_set_value(
    target: Entity,
    data: Option<&accesskit::ActionData>,
    targets: &mut AccessKitWidgetTargets<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    match data {
        Some(accesskit::ActionData::NumericValue(v)) => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "AccessKit NumericValue is f64 while widget states store f32"
            )]
            let next_val = *v as f32;
            apply_accesskit_numeric_value(target, next_val, targets, commands);
        }
        Some(accesskit::ActionData::Value(text)) => {
            let mut a11y_opt = match targets.a11y_nodes.get_mut(target) {
                Ok(node) => Some(node),
                Err(err) => {
                    tracing::trace!(?target, ?err, "AccessKit target has no A11yNode component");
                    None
                }
            };
            if let Ok((mut ti, children_opt)) = targets.text_inputs.get_mut(target) {
                let candidate = text.to_string();
                if ti.validation.accepts(&candidate) {
                    ti.value = candidate;
                    ti.ime_preedit.clear();
                    ti.cursor_byte_index = ti.value.len();
                    ti.selection_byte_index = None;
                    sync_text_input_after_a11y_edit(
                        &ti,
                        children_opt,
                        a11y_opt.as_deref_mut(),
                        &mut targets.ti_texts,
                        &mut targets.ti_placeholders,
                        commands,
                    );
                }
            }
        }
        _ => {}
    }
}

fn floor_char_boundary_msrv(s: &str, mut index: usize) -> usize {
    index = index.min(s.len());
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn apply_accesskit_replace_selected_text(
    target: Entity,
    data: Option<&accesskit::ActionData>,
    targets: &mut AccessKitWidgetTargets<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Some(accesskit::ActionData::Value(replacement)) = data else {
        return;
    };
    let mut a11y_opt = match targets.a11y_nodes.get_mut(target) {
        Ok(node) => Some(node),
        Err(err) => {
            tracing::trace!(?target, ?err, "AccessKit target has no A11yNode component");
            None
        }
    };
    if let Ok((mut ti, children_opt)) = targets.text_inputs.get_mut(target) {
        let mut candidate = ti.value.clone();
        let cur = ti.cursor_byte_index.min(candidate.len());
        let (start, end) = match ti.selection_byte_index {
            Some(sel) => {
                let s = sel.min(candidate.len());
                (s.min(cur), s.max(cur))
            }
            None => (cur, cur),
        };
        let safe_start = floor_char_boundary_msrv(&candidate, start);
        let safe_end = floor_char_boundary_msrv(&candidate, end);
        candidate.replace_range(safe_start..safe_end, replacement);
        if ti.validation.accepts(&candidate) {
            ti.value = candidate;
            ti.ime_preedit.clear();
            ti.cursor_byte_index = safe_start + replacement.len();
            ti.selection_byte_index = None;
            sync_text_input_after_a11y_edit(
                &ti,
                children_opt,
                a11y_opt.as_deref_mut(),
                &mut targets.ti_texts,
                &mut targets.ti_placeholders,
                commands,
            );
        }
    }
}

fn apply_accesskit_set_text_selection(
    target: Entity,
    data: Option<&accesskit::ActionData>,
    targets: &mut AccessKitWidgetTargets<'_, '_>,
) {
    let Some(accesskit::ActionData::SetTextSelection(sel)) = data else {
        return;
    };
    if let Ok((mut ti, _)) = targets.text_inputs.get_mut(target) {
        let len = ti.value.len();
        let anchor = floor_char_boundary_msrv(&ti.value, sel.anchor.character_index.min(len));
        let focus = floor_char_boundary_msrv(&ti.value, sel.focus.character_index.min(len));
        ti.cursor_byte_index = focus;
        ti.selection_byte_index = (anchor != focus).then_some(anchor);
    }
}

/// Bundled outbound messages emitted by [`handle_accesskit_action_requests`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct AccessKitActionWriters<'w> {
    step: MessageWriter<'w, FocusStepValue>,
    context_menu: MessageWriter<'w, VutContextMenuRequested>,
    toggle_expand: MessageWriter<'w, VutA11yToggleExpand>,
}

impl core::fmt::Debug for AccessKitActionWriters<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AccessKitActionWriters")
            .finish_non_exhaustive()
    }
}

/// Executes inbound screen-reader / switch-control `AccessKit` [`ActionRequest`]s on VUT widgets.
pub fn handle_accesskit_action_requests(
    mut requests: MessageReader<'_, '_, ActionRequest>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut writers: AccessKitActionWriters<'_>,
    mut targets: AccessKitWidgetTargets<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    for req in requests.read() {
        let Some(target) = Entity::try_from_bits(req.target_node.0) else {
            tracing::debug!(
                node_id = req.target_node.0,
                "Ignoring AccessKit ActionRequest with non-entity NodeId"
            );
            continue;
        };
        match req.action {
            accesskit::Action::Focus => {
                if let Some(ref mut fm) = focus_mgr {
                    set_focus(fm, &mut commands, target);
                }
            }
            accesskit::Action::Click => match commands.get_entity(target) {
                Ok(mut ecmd) => {
                    ecmd.trigger(|t| FocusActivate { target: t });
                }
                Err(err) => {
                    tracing::debug!("AccessKit Click target {target:?} unavailable: {err}");
                }
            },
            accesskit::Action::Increment => {
                writers.step.write(FocusStepValue {
                    target,
                    delta: 1.0,
                    fine: false,
                });
            }
            accesskit::Action::Decrement => {
                writers.step.write(FocusStepValue {
                    target,
                    delta: -1.0,
                    fine: false,
                });
            }
            accesskit::Action::SetValue => {
                apply_accesskit_set_value(target, req.data.as_ref(), &mut targets, &mut commands);
            }
            accesskit::Action::ReplaceSelectedText => {
                apply_accesskit_replace_selected_text(
                    target,
                    req.data.as_ref(),
                    &mut targets,
                    &mut commands,
                );
            }
            accesskit::Action::SetTextSelection => {
                apply_accesskit_set_text_selection(target, req.data.as_ref(), &mut targets);
            }
            accesskit::Action::Expand => {
                writers.toggle_expand.write(VutA11yToggleExpand {
                    target,
                    expand: true,
                });
            }
            accesskit::Action::Collapse => {
                writers.toggle_expand.write(VutA11yToggleExpand {
                    target,
                    expand: false,
                });
            }
            accesskit::Action::ShowContextMenu => {
                writers
                    .context_menu
                    .write(VutContextMenuRequested { target });
            }
            accesskit::Action::ScrollDown => {
                if let Ok(mut sc) = targets.scroll_views.get_mut(target) {
                    sc.offset_y += 96.0;
                } else if let Ok(mut ws) = targets.widget_scroll_views.get_mut(target) {
                    ws.offset.y -= 96.0;
                }
            }
            accesskit::Action::ScrollUp => {
                if let Ok(mut sc) = targets.scroll_views.get_mut(target) {
                    sc.offset_y = (sc.offset_y - 96.0).max(0.0);
                } else if let Ok(mut ws) = targets.widget_scroll_views.get_mut(target) {
                    ws.offset.y = (ws.offset.y + 96.0).min(0.0);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a11y_node_builder() {
        let node = A11yNode::new(A11yRole::Slider)
            .label("Cutoff")
            .value("1000 Hz")
            .hint("Controls filter cutoff frequency")
            .range(20.0, 20000.0, 1000.0)
            .selected(true)
            .disabled(false)
            .expanded(true);

        assert_eq!(node.role, A11yRole::Slider);
        assert_eq!(node.label.as_deref(), Some("Cutoff"));
        assert_eq!(node.value.as_deref(), Some("1000 Hz"));
        assert_eq!(node.value_min, Some(20.0));
        assert_eq!(node.value_max, Some(20000.0));
        assert_eq!(node.value_now, Some(1000.0));
        assert!(node.is_selected);
        assert!(!node.is_disabled());
        assert_eq!(node.is_expanded, Some(true));
    }

    #[test]
    fn a11y_convenience_constructors() {
        let slider = a11y_slider("Gain", 0.0, 1.0, 0.5);
        assert_eq!(slider.role, A11yRole::Slider);
        assert_eq!(slider.value_now, Some(0.5));

        let btn = a11y_button("Play");
        assert_eq!(btn.role, A11yRole::Button);

        let toggle = a11y_toggle("Mute", true);
        assert_eq!(toggle.role, A11yRole::ToggleButton);
        assert_eq!(toggle.toggled, Some(A11yToggled::True));

        let field = a11y_text_field("Track Name", "Lead Synth");
        assert_eq!(field.role, A11yRole::TextField);
    }

    #[test]
    fn a11y_node_hidden() {
        let node = A11yNode::new(A11yRole::None).hidden(true);
        assert!(node.is_hidden());
    }

    #[test]
    fn two_way_accesskit_sync_and_action_request_dispatch() {
        let mut app = App::new();
        app.add_message::<FocusStepValue>()
            .init_resource::<FocusManager>()
            .add_plugins(VutA11yPlugin);

        let slider = app
            .world_mut()
            .spawn((
                a11y_slider("Exposure", -2.0, 2.0, 0.0),
                SliderState {
                    min: -2.0,
                    max: 2.0,
                    current: 0.0,
                    default_value: 0.0,
                    bipolar_origin: 0.0,
                    orientation: crate::SliderOrientation::Horizontal,
                    fill_mode: crate::SliderFillMode::Bipolar,
                    decimals: 2,
                    show_plus_sign: true,
                },
            ))
            .id();

        app.update();
        let ak = app
            .world()
            .get::<AccessibilityNode>(slider)
            .expect("synced AccessKit node");
        assert_eq!(ak.0.role(), accesskit::Role::Slider);
        assert_eq!(ak.0.label(), Some("Exposure"));

        // Screen reader sets value directly via ActionRequest::SetValue
        app.world_mut()
            .write_message(ActionRequest(accesskit::ActionRequest {
                action: accesskit::Action::SetValue,
                target_tree: accesskit::TreeId::ROOT,
                target_node: accesskit::NodeId(slider.to_bits()),
                data: Some(accesskit::ActionData::NumericValue(1.25)),
            }));
        app.update();
        assert!((app.world().get::<SliderState>(slider).unwrap().current - 1.25).abs() < 1e-4);

        // Live-region announcement flows cleanly to A11yLiveRegionNode
        app.world_mut()
            .resource_mut::<A11yAnnouncer>()
            .0
            .polite("Exposure set to +1.25");
        app.update();
        let mut region_q = app
            .world_mut()
            .query_filtered::<&AccessibilityNode, With<A11yLiveRegionNode>>();
        assert_eq!(
            region_q.single(app.world()).unwrap().0.value(),
            Some("Exposure set to +1.25")
        );
    }
}
