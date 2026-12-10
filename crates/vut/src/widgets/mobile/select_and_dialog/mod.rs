//! Adaptive overlays and mobile/desktop modal controls:
//! [`Select`] (adaptive Combobox/Dropdown/BottomSheet) and [`AlertDialog`].

mod keyboard;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};
use bevy_picking::prelude::PointerClick;
pub(crate) use keyboard::handle_select_keyboard_input;
use vut_core::{
    A11yRole, AdaptiveOverlayMode, CornerEdges, IconGlyph, MIN_TOUCH_TARGET_PX, TextRole,
};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, VutA11yToggleExpand},
    environment::VutEnvironment,
    focus::{
        ActiveFocusScope, FocusActivate, FocusManager, FocusScopeStackRes, next_auto_tab_index,
        pop_focus_trap, push_focus_trap,
    },
    responsive::ViewportMetricsRes,
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{InputModality, TouchTargetMinimum},
    widget::Widget,
};

/// Single option inside a [`Select`] / combobox menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    /// Machine value identifier.
    pub value: String,
    /// User-facing option label.
    pub label: String,
}

impl SelectOption {
    /// Creates a new select option.
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// Message emitted whenever a [`Select`] / combobox selection changes.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct SelectChanged {
    /// Select entity.
    pub select: Entity,
    /// Selected option index.
    pub index: usize,
    /// Selected option value string.
    pub value: String,
}

/// Live state for [`Select`] / combobox.
#[derive(Component, Debug, Clone)]
pub struct SelectState {
    /// Available options.
    pub options: Vec<SelectOption>,
    /// Currently selected option index.
    pub selected: Option<usize>,
    /// Currently open popup state.
    pub open: bool,
    /// Active case-insensitive search filter query (when searchable).
    pub filter_query: String,
    /// Enables type-to-filter combobox search.
    pub searchable: bool,
    /// Optional bound `Signal<Option<usize>>`.
    pub bind: Option<Entity>,
    /// Popup menu container entity.
    pub popup_entity: Entity,
}

impl SelectState {
    /// Returns the currently selected option, if any.
    #[must_use]
    pub fn selected_option(&self) -> Option<&SelectOption> {
        self.selected.and_then(|idx| self.options.get(idx))
    }

    /// Selects option `index` and closes the popup.
    pub fn choose(&mut self, index: usize) -> Option<&SelectOption> {
        if index >= self.options.len() {
            return None;
        }
        self.selected = Some(index);
        self.open = false;
        self.options.get(index)
    }

    /// Returns whether option `index` matches the active filter query.
    #[must_use]
    pub fn matches_filter(&self, index: usize) -> bool {
        if self.filter_query.is_empty() {
            return true;
        }
        let q = self.filter_query.to_ascii_lowercase();
        self.options
            .get(index)
            .is_some_and(|opt| opt.label.to_ascii_lowercase().contains(&q))
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SelectTriggerMarker {
    pub select: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SelectValueText {
    pub select: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SelectPopupNode {
    pub select: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SelectOptionMarker {
    pub select: Entity,
    pub index: usize,
}

/// Adaptive `Select` / `Dropdown` / searchable `Combobox` widget.
///
/// Automatically adapts via [`vut_core::ViewportMetrics::adaptive_overlay_mode`]: renders as an
/// anchored popover on desktop and a bottom-docked sheet on compact mobile viewports.
#[derive(Debug)]
pub struct Select {
    /// Accessible field label.
    pub label: String,
    /// Placeholder shown when no option is selected.
    pub placeholder: String,
    /// Selectable options.
    pub options: Vec<SelectOption>,
    /// Initial selected index.
    pub initial_selected: Option<usize>,
    /// Initial open state (useful for visual verification and menus).
    pub start_open: bool,
    /// Enables searchable combobox filtering.
    pub searchable: bool,
    /// Optional bound `Signal<Option<usize>>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Select {
    /// Creates a new select dropdown / combobox.
    #[must_use]
    pub fn new(label: impl Into<String>, options: Vec<SelectOption>) -> Self {
        Self {
            label: label.into(),
            placeholder: "Choose...".to_owned(),
            options,
            initial_selected: None,
            start_open: false,
            searchable: false,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets the placeholder displayed when no option is selected.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Sets the initial selected option index.
    #[must_use]
    pub const fn selected(mut self, index: Option<usize>) -> Self {
        self.initial_selected = index;
        self
    }

    /// Enables live search filtering (combobox mode).
    #[must_use]
    pub const fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    /// Starts with the options menu expanded.
    #[must_use]
    pub const fn start_open(mut self, open: bool) -> Self {
        self.start_open = open;
        self
    }

    /// Binds selected index to a `Signal<Option<usize>>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for Select {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn on_select_trigger_click(
    mut trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    triggers: Query<'_, '_, &SelectTriggerMarker>,
    mut selects: Query<'_, '_, &mut SelectState>,
    focus_mgr: Option<ResMut<'_, crate::focus::FocusManager>>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    trigger.propagate(false);
    if let Some(mut fm) = focus_mgr {
        crate::focus::set_focus_from_pointer(&mut fm, &mut commands, trigger.entity);
    }
    if let Ok(m) = triggers.get(trigger.entity)
        && let Ok(mut st) = selects.get_mut(m.select)
    {
        st.open = !st.open;
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_select_trigger_activate(
    trigger: On<'_, '_, FocusActivate>,
    triggers: Query<'_, '_, &SelectTriggerMarker>,
    mut selects: Query<'_, '_, &mut SelectState>,
) {
    if let Ok(m) = triggers.get(trigger.target)
        && let Ok(mut st) = selects.get_mut(m.select)
    {
        st.open = !st.open;
    }
}

fn commit_select_option(
    marker: SelectOptionMarker,
    selects: &mut Query<'_, '_, &mut SelectState>,
    out: &mut MessageWriter<'_, SelectChanged>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok(mut st) = selects.get_mut(marker.select) else {
        return;
    };
    let bind = st.bind;
    if let Some(opt) = st.choose(marker.index) {
        let value = opt.value.clone();
        if let Some(sig) = bind {
            commands.set_signal(sig, Some(marker.index));
        }
        out.write(SelectChanged {
            select: marker.select,
            index: marker.index,
            value,
        });
    }
}

fn on_select_option_click(
    mut trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    opts: Query<'_, '_, &SelectOptionMarker>,
    mut selects: Query<'_, '_, &mut SelectState>,
    mut out: MessageWriter<'_, SelectChanged>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    trigger.propagate(false);
    if let Ok(&m) = opts.get(trigger.entity) {
        commit_select_option(m, &mut selects, &mut out, &mut commands);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_select_option_activate(
    trigger: On<'_, '_, FocusActivate>,
    opts: Query<'_, '_, &SelectOptionMarker>,
    mut selects: Query<'_, '_, &mut SelectState>,
    mut out: MessageWriter<'_, SelectChanged>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(&m) = opts.get(trigger.target) {
        commit_select_option(m, &mut selects, &mut out, &mut commands);
    }
}

fn spawn_select_options(
    popup: &mut ChildSpawnerCommands<'_>,
    select_id: Entity,
    options: &[SelectOption],
    selected: Option<usize>,
) {
    for (idx, opt) in options.iter().enumerate() {
        let is_sel = selected == Some(idx);
        popup
            .spawn((
                Button,
                Node {
                    flex_direction: FlexDirection::Row,
                    width: Val::Percent(100.0),
                    min_height: Val::Px(36.0),
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
                TouchTargetMinimum {
                    pointer_min: Vec2::new(100.0, 36.0),
                    touch_min: Vec2::new(100.0, MIN_TOUCH_TARGET_PX),
                },
                Interaction::None,
                ThemedStyle {
                    surface: Some(if is_sel {
                        SurfaceRole::PrimarySoft
                    } else {
                        SurfaceRole::Transparent
                    }),
                    radius: Some(RadiusRole::Sm),
                    interactive_state_layer: true,
                    force_borderless: true,
                    ..default()
                },
                SelectOptionMarker {
                    select: select_id,
                    index: idx,
                },
                A11yNode::new(A11yRole::ListBoxOption)
                    .label(opt.label.clone())
                    .selected(is_sel)
                    .set_position(idx + 1, options.len()),
                next_auto_tab_index(),
            ))
            .with_children(|row| {
                row.spawn((
                    Text::new(opt.label.clone()),
                    ThemedStyle::text(
                        TextRole::BodySm,
                        if is_sel {
                            InkRole::Accent
                        } else {
                            InkRole::OnSurface
                        },
                    ),
                    Pickable::IGNORE,
                ));
            })
            .observe(on_select_option_click)
            .observe(on_select_option_activate);
    }
}

fn spawn_select_trigger(
    col: &mut ChildSpawnerCommands<'_>,
    select_id: Entity,
    label: String,
    selected_label: String,
    start_open: bool,
) {
    col.spawn((
        Button,
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            min_height: Val::Px(40.0),
            padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(8.0),
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::new(120.0, 40.0),
            touch_min: Vec2::new(120.0, MIN_TOUCH_TARGET_PX),
        },
        Interaction::None,
        ThemedStyle {
            surface: Some(SurfaceRole::Container),
            border: Some(BorderRole::Outline),
            radius: Some(RadiusRole::Md),
            interactive_state_layer: true,
            ..default()
        },
        SelectTriggerMarker { select: select_id },
        A11yNode::new(A11yRole::ComboBox)
            .label(label)
            .value(selected_label.clone())
            .expanded(start_open),
        next_auto_tab_index(),
    ))
    .with_children(|trig| {
        trig.spawn((
            Text::new(selected_label),
            ThemedStyle::text(TextRole::BodySm, InkRole::OnSurface),
            SelectValueText { select: select_id },
            Pickable::IGNORE,
        ));
        trig.spawn((
            Node {
                width: Val::Px(14.0),
                height: Val::Px(14.0),
                ..default()
            },
            VutIconSurface {
                glyph: Some(IconGlyph::ChevronDown),
                ink: InkRole::OnSurfaceMuted,
                color_override: None,
                stroke: 0.13,
                mirror_in_rtl: false,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
    })
    .observe(on_select_trigger_click)
    .observe(on_select_trigger_activate);
}

impl Widget for Select {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let selected_label = self
            .initial_selected
            .and_then(|i| self.options.get(i))
            .map_or_else(|| self.placeholder.clone(), |o| o.label.clone());

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(4.0),
                ..default()
            },
            SelectState {
                options: self.options.clone(),
                selected: self.initial_selected,
                open: self.start_open,
                filter_query: String::new(),
                searchable: self.searchable,
                bind: self.bind,
                popup_entity: Entity::PLACEHOLDER,
            },
        ));
        self.modifier.apply(&mut cmd);
        let select_id = cmd.id();
        let mut popup_id = Entity::PLACEHOLDER;

        cmd.with_children(|col| {
            spawn_select_trigger(col, select_id, self.label, selected_label, self.start_open);

            popup_id = col
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        width: Val::Percent(100.0),
                        padding: UiRect::all(Val::Px(6.0)),
                        row_gap: Val::Px(2.0),
                        display: if self.start_open {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::ContainerHigh),
                        border: Some(BorderRole::OutlineSubtle),
                        radius: Some(RadiusRole::Md),
                        elevation: Some(3),
                        ..default()
                    },
                    SelectPopupNode { select: select_id },
                    A11yNode::new(A11yRole::ListBox).label("Options"),
                ))
                .with_children(|popup| {
                    spawn_select_options(popup, select_id, &self.options, self.initial_selected);
                })
                .id();
        });

        parent
            .commands()
            .entity(select_id)
            .entry::<SelectState>()
            .and_modify(move |mut st| {
                st.popup_entity = popup_id;
            });

        select_id
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn sync_select_visuals(
    viewport: Option<Res<'_, ViewportMetricsRes>>,
    modality: Option<Res<'_, InputModality>>,
    selects: Query<'_, '_, (Entity, &SelectState), Changed<SelectState>>,
    mut popups: Query<'_, '_, (&SelectPopupNode, &mut Node, &mut ThemedStyle)>,
    mut labels: Query<'_, '_, (&SelectValueText, &mut Text)>,
    mut options: Query<
        '_,
        '_,
        (
            &SelectOptionMarker,
            &mut Node,
            &mut ThemedStyle,
            &mut A11yNode,
        ),
        Without<SelectPopupNode>,
    >,
) {
    let is_touch = modality.as_deref().is_some_and(|m| m.is_touch());
    let overlay_mode = viewport
        .as_ref()
        .map_or(AdaptiveOverlayMode::AnchoredPopover, |v| {
            v.0.adaptive_overlay_mode(is_touch)
        });
    for (select_id, state) in &selects {
        let popup_disp = if state.open {
            Display::Flex
        } else {
            Display::None
        };
        let popup_edges = match overlay_mode {
            AdaptiveOverlayMode::BottomSheet => CornerEdges::Top,
            AdaptiveOverlayMode::AnchoredPopover => CornerEdges::All,
        };
        for (popup, mut node, mut style) in &mut popups {
            if popup.select != select_id {
                continue;
            }
            if node.as_ref().display != popup_disp {
                node.display = popup_disp;
            }
            if style.as_ref().corner_edges != popup_edges {
                style.corner_edges = popup_edges;
            }
        }
        if let Some(opt) = state.selected_option() {
            for (lbl, mut text) in &mut labels {
                if lbl.select == select_id && text.as_ref().0 != opt.label {
                    text.0.clone_from(&opt.label);
                }
            }
        }
        for (opt_m, mut node, mut style, mut a11y) in &mut options {
            if opt_m.select != select_id {
                continue;
            }
            let visible = state.matches_filter(opt_m.index);
            let next_disp = if visible {
                Display::Flex
            } else {
                Display::None
            };
            if node.as_ref().display != next_disp {
                node.display = next_disp;
            }
            let sel = state.selected == Some(opt_m.index);
            let next_surface = Some(if sel {
                SurfaceRole::PrimarySoft
            } else {
                SurfaceRole::Transparent
            });
            if style.as_ref().surface != next_surface {
                style.surface = next_surface;
            }
            if a11y.as_ref().is_selected != sel {
                a11y.is_selected = sel;
            }
        }
    }
}

pub(crate) fn handle_select_a11y_expand(
    mut events: MessageReader<'_, '_, VutA11yToggleExpand>,
    triggers: Query<'_, '_, &SelectTriggerMarker>,
    mut selects: Query<'_, '_, &mut SelectState>,
) {
    for ev in events.read() {
        if let Ok(m) = triggers.get(ev.target)
            && let Ok(mut st) = selects.get_mut(m.select)
        {
            st.open = ev.expand;
        } else if let Ok(mut st) = selects.get_mut(ev.target) {
            st.open = ev.expand;
        }
    }
}

/// Visual tone for [`AlertDialog`] confirmation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertDialogTone {
    /// Standard primary confirmation button.
    #[default]
    Standard,
    /// Destructive danger confirmation button (e.g., Delete / Reset).
    Destructive,
}

/// Message emitted when an [`AlertDialog`] is confirmed or cancelled.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertDialogResult {
    /// Dialog entity.
    pub dialog: Entity,
    /// `true` when confirmed, `false` when cancelled / dismissed via Escape.
    pub confirmed: bool,
}

/// Live state for [`AlertDialog`].
#[derive(Component, Debug, Clone, Copy)]
pub struct AlertDialogState {
    /// Whether the dialog is open.
    pub open: bool,
    /// Whether a focus trap has been pushed to [`FocusScopeStackRes`].
    pub trap_active: bool,
}

#[derive(Component, Debug, Clone, Copy)]
struct AlertDialogButton {
    dialog: Entity,
    confirm: bool,
}

/// Accessible modal confirmation dialog with focus trapping, Escape dismissal, and opener restore.
#[derive(Debug)]
pub struct AlertDialog {
    /// Dialog heading.
    pub title: String,
    /// Descriptive body message.
    pub body: String,
    /// Primary confirm button label.
    pub confirm_label: String,
    /// Secondary cancel button label.
    pub cancel_label: String,
    /// Confirm button tone (`Standard` or `Destructive`).
    pub tone: AlertDialogTone,
    /// Initial visibility.
    pub open: bool,
    /// Style modifier for the inner dialog card.
    pub modifier: Modifier,
}

impl AlertDialog {
    /// Creates a new modal confirmation dialog.
    #[must_use]
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            confirm_label: "Confirm".to_owned(),
            cancel_label: "Cancel".to_owned(),
            tone: AlertDialogTone::Standard,
            open: true,
            modifier: Modifier::new(),
        }
    }

    /// Sets confirm and cancel button labels.
    #[must_use]
    pub fn labels(mut self, confirm: impl Into<String>, cancel: impl Into<String>) -> Self {
        self.confirm_label = confirm.into();
        self.cancel_label = cancel.into();
        self
    }

    /// Sets the confirm button visual tone.
    #[must_use]
    pub const fn tone(mut self, tone: AlertDialogTone) -> Self {
        self.tone = tone;
        self
    }

    /// Sets initial open visibility.
    #[must_use]
    pub const fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}

impl HasModifier for AlertDialog {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

const ALERT_DIALOG_FOCUS_SCOPE_BASE: u32 = 9000;

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct AlertDialogFocusParams<'w> {
    stack: Option<ResMut<'w, FocusScopeStackRes>>,
    active_scope: Option<ResMut<'w, ActiveFocusScope>>,
    focus_mgr: Option<ResMut<'w, FocusManager>>,
}

fn close_alert_dialog(
    dialog_entity: Entity,
    confirmed: bool,
    dialogs: &mut Query<'_, '_, (&mut AlertDialogState, &mut Node)>,
    out: &mut MessageWriter<'_, AlertDialogResult>,
    focus: &mut AlertDialogFocusParams<'_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((mut st, mut node)) = dialogs.get_mut(dialog_entity) else {
        return;
    };
    st.open = false;
    node.display = Display::None;
    if st.trap_active {
        st.trap_active = false;
        if let (Some(stack), Some(active), Some(fm)) = (
            focus.stack.as_deref_mut(),
            focus.active_scope.as_deref_mut(),
            focus.focus_mgr.as_deref_mut(),
        ) && let Some(opener) = pop_focus_trap(stack, active, fm, commands)
        {
            tracing::trace!(?opener, "Restored focus after AlertDialog close");
        }
    }
    out.write(AlertDialogResult {
        dialog: dialog_entity,
        confirmed,
    });
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_alert_dialog_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &AlertDialogButton>,
    mut dialogs: Query<'_, '_, (&mut AlertDialogState, &mut Node)>,
    mut out: MessageWriter<'_, AlertDialogResult>,
    mut focus: AlertDialogFocusParams<'_>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(btn) = btns.get(trigger.entity) {
        close_alert_dialog(
            btn.dialog,
            btn.confirm,
            &mut dialogs,
            &mut out,
            &mut focus,
            &mut commands,
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_alert_dialog_activate(
    trigger: On<'_, '_, FocusActivate>,
    btns: Query<'_, '_, &AlertDialogButton>,
    mut dialogs: Query<'_, '_, (&mut AlertDialogState, &mut Node)>,
    mut out: MessageWriter<'_, AlertDialogResult>,
    mut focus: AlertDialogFocusParams<'_>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(btn) = btns.get(trigger.target) {
        close_alert_dialog(
            btn.dialog,
            btn.confirm,
            &mut dialogs,
            &mut out,
            &mut focus,
            &mut commands,
        );
    }
}

fn spawn_dialog_action_btn(
    actions: &mut ChildSpawnerCommands<'_>,
    dialog_id: Entity,
    label: String,
    confirm: bool,
    surface: SurfaceRole,
    ink: InkRole,
) {
    actions
        .spawn((
            Button,
            Node {
                min_height: Val::Px(36.0),
                padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::new(72.0, 36.0),
                touch_min: Vec2::new(84.0, MIN_TOUCH_TARGET_PX),
            },
            Interaction::None,
            ThemedStyle {
                surface: Some(surface),
                radius: Some(RadiusRole::Full),
                interactive_state_layer: true,
                force_borderless: true,
                ..default()
            },
            AlertDialogButton {
                dialog: dialog_id,
                confirm,
            },
            A11yNode::new(A11yRole::Button).label(label.clone()),
            next_auto_tab_index(),
        ))
        .with_children(|b| {
            b.spawn((
                Text::new(label),
                ThemedStyle::text(TextRole::Label, ink),
                Pickable::IGNORE,
            ));
        })
        .observe(on_alert_dialog_click)
        .observe(on_alert_dialog_activate);
}

impl Widget for AlertDialog {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: if self.open {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.52)),
            ZIndex(520),
            AlertDialogState {
                open: self.open,
                trap_active: false,
            },
            A11yNode::new(A11yRole::AlertDialog)
                .label(self.title.clone())
                .modal(true),
        ));
        let dialog_id = cmd.id();

        let confirm_surface = match self.tone {
            AlertDialogTone::Standard => SurfaceRole::Primary,
            AlertDialogTone::Destructive => SurfaceRole::Danger,
        };

        cmd.with_children(|scrim| {
            let mut card = scrim.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Px(360.0),
                    max_width: Val::Percent(92.0),
                    padding: UiRect::all(Val::Px(20.0)),
                    row_gap: Val::Px(12.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    border: Some(BorderRole::OutlineSubtle),
                    radius: Some(RadiusRole::Lg),
                    elevation: Some(4),
                    ..default()
                },
                bevy::ui::FocusPolicy::Block,
            ));
            self.modifier.apply(&mut card);
            card.with_children(|body| {
                body.spawn((
                    Text::new(self.title),
                    ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
                body.spawn((
                    Text::new(self.body),
                    ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                    Pickable::IGNORE,
                ));
                body.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::FlexEnd,
                    column_gap: Val::Px(8.0),
                    margin: UiRect::top(Val::Px(6.0)),
                    ..default()
                })
                .with_children(|actions| {
                    spawn_dialog_action_btn(
                        actions,
                        dialog_id,
                        self.cancel_label,
                        false,
                        SurfaceRole::Container,
                        InkRole::OnSurface,
                    );
                    spawn_dialog_action_btn(
                        actions,
                        dialog_id,
                        self.confirm_label,
                        true,
                        confirm_surface,
                        InkRole::OnPrimary,
                    );
                });
            });
        });

        dialog_id
    }
}

pub(crate) fn sync_alert_dialogs(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    mut dialogs: Query<'_, '_, (Entity, &mut AlertDialogState, &mut Node)>,
    mut focus: AlertDialogFocusParams<'_>,
    mut out: MessageWriter<'_, AlertDialogResult>,
    mut commands: Commands<'_, '_>,
) {
    let escape_pressed = key_events
        .read()
        .any(|ev| ev.state == ButtonState::Pressed && ev.key_code == KeyCode::Escape);

    for (entity, mut st, mut node) in &mut dialogs {
        if st.open && !st.trap_active {
            node.display = Display::Flex;
            if let (Some(stack), Some(active), Some(fm)) = (
                focus.stack.as_deref_mut(),
                focus.active_scope.as_deref_mut(),
                focus.focus_mgr.as_deref(),
            ) {
                let scope_id = ALERT_DIALOG_FOCUS_SCOPE_BASE.wrapping_add(entity.index_u32());
                push_focus_trap(scope_id, true, stack, active, fm);
                st.trap_active = true;
            }
        } else if st.open && escape_pressed {
            st.open = false;
            node.display = Display::None;
            if st.trap_active {
                st.trap_active = false;
                if let (Some(stack), Some(active), Some(fm)) = (
                    focus.stack.as_deref_mut(),
                    focus.active_scope.as_deref_mut(),
                    focus.focus_mgr.as_deref_mut(),
                ) && let Some(opener) = pop_focus_trap(stack, active, fm, &mut commands)
                {
                    tracing::trace!(?opener, "Restored focus after AlertDialog Escape");
                }
            }
            out.write(AlertDialogResult {
                dialog: entity,
                confirmed: false,
            });
        } else if !st.open && node.as_ref().display != Display::None {
            node.display = Display::None;
        }
    }
}
