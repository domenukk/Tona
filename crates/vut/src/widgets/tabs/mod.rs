use alloc::borrow::Cow;

use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, system::SystemParam},
    prelude::*,
};
use bevy_picking::prelude::PointerClick;

use crate::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{
        ActiveFocusScope, FocusAxisCapture, FocusBumperStep, FocusManager, FocusScope,
        FocusStepValue, is_focusable_visible, next_auto_tab_index, set_focus_from_pointer,
    },
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::{Widget, WidgetTuple},
};

/// State component tracking the currently active tab index.
#[derive(Component, Debug)]
pub struct TabsState {
    /// Index of the currently active tab.
    pub active: usize,
}

/// Component storing the bound `Signal<usize>` entity for a [`Tabs`] widget.
#[derive(Component, Debug, Clone, Copy)]
pub struct TabsBindSignal(pub Entity);

/// Component storing the total number of tabs in a [`Tabs`] widget.
#[derive(Component, Debug, Clone, Copy)]
pub struct TabsCount(pub usize);

/// Marker component for individual tab buttons in the tab bar.
#[derive(Component, Debug)]
pub struct TabButton {
    /// The index this button corresponds to.
    pub index: usize,
}

/// Marker component for tab content panels.
#[derive(Component, Debug)]
pub struct TabContent {
    /// The index this content panel corresponds to.
    pub index: usize,
}

/// A tab bar that switches between content panels.
///
/// Renders a row of tab buttons at the top. Clicking a tab shows its corresponding
/// content panel and hides all others using `Display::None` / `Display::Flex`.
/// Optionally binds to a `Signal<usize>` for the active tab index.
///
/// Children are supplied as a `WidgetTuple` — each child becomes the content
/// for the tab at the corresponding index.
///
/// # Example
///
/// ```
/// use vut::widgets::tabs::Tabs;
///
/// let tabs = Tabs::new(&["General", "Audio", "Video"]).start_index(0);
/// ```
#[derive(Debug)]
pub struct Tabs<C: WidgetTuple = ()> {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// Labels for each tab button (borrows static literals with zero per-label heap allocation).
    pub labels: Vec<Cow<'static, str>>,
    /// Optional `Signal<usize>` entity for the active tab index.
    pub bind: Option<Entity>,
    /// The content widgets — one per tab.
    pub children: C,
    /// The initially active tab index.
    pub start_index: usize,
}

impl Tabs<()> {
    /// Creates a new `Tabs` widget with static tab labels (zero per-label `String` allocation).
    #[must_use]
    pub fn new(labels: &[&'static str]) -> Self {
        Self {
            modifier: Modifier::new(),
            labels: labels.iter().copied().map(Cow::Borrowed).collect(),
            bind: None,
            children: (),
            start_index: 0,
        }
    }

    /// Creates a new `Tabs` widget from dynamic or static labels (`Cow<'static, str>`).
    #[must_use]
    pub fn from_labels<I, S>(labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Cow<'static, str>>,
    {
        Self {
            modifier: Modifier::new(),
            labels: labels.into_iter().map(Into::into).collect(),
            bind: None,
            children: (),
            start_index: 0,
        }
    }
}

impl<C: WidgetTuple> Tabs<C> {
    /// Sets the child content panels for each tab.
    /// The number of children should match the number of labels.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Tabs<C2> {
        Tabs {
            modifier: self.modifier,
            labels: self.labels,
            bind: self.bind,
            children,
            start_index: self.start_index,
        }
    }

    /// Binds this tabs widget to a `Signal<usize>` entity for reactive tab switching.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }

    /// Sets which tab is initially active.
    #[must_use]
    pub const fn start_index(mut self, index: usize) -> Self {
        self.start_index = index;
        self
    }
}

impl<C: WidgetTuple> HasModifier for Tabs<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

struct TabButtonSpec<'a> {
    widget_entity: Entity,
    bar_entity: Entity,
    index: usize,
    tab_count: usize,
    label: &'a str,
    is_active: bool,
    bind_signal: Option<Entity>,
}

type TabButtonStyleQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        &'static TabButton,
        Option<&'static mut crate::accessibility::A11yNode>,
    ),
>;

fn attach_tab_button_click_observer(
    btn_cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    index: usize,
    bind_signal: Option<Entity>,
) {
    btn_cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              mut state_q: Query<'_, '_, (&mut TabsState, &Children)>,
              children_q: Query<'_, '_, &Children>,
              mut btn_bg_q: TabButtonStyleQuery<'_, '_>,
              mut text_q: Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<TabButton>>,
              mut content_q: Query<'_, '_, (&mut Node, &TabContent)>,
              theme: Option<Res<'_, ThemeTokens>>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
            if let Ok((mut state, root_children)) = state_q.get_mut(widget_entity) {
                if state.active == index {
                    return;
                }
                let default_theme = ThemeTokens::default();
                let theme_ref = theme.as_deref().unwrap_or(&default_theme);
                if let Some(bar_entity) = root_children.first() {
                    let prev_idx = state.active;
                    state.active = index;
                    update_tab_buttons(
                        *bar_entity,
                        index,
                        &children_q,
                        &mut btn_bg_q,
                        &mut text_q,
                        theme_ref,
                    );
                    let bar = *bar_entity;
                    commands.queue(move |world: &mut World| {
                        sync_tab_bar_indicator_world(world, bar, index);
                    });
                    if let Some(&content_entity) = root_children.get(1) {
                        update_tab_content(content_entity, index, &children_q, &mut content_q);
                        animate_tab_panel_enter(&mut commands, content_entity, prev_idx, index);
                    }
                } else {
                    state.active = index;
                }
                if let Some(ref mut hw) = haptics {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::Selection,
                    ));
                }

                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, index);
                }
            }
        },
    );
}

fn spawn_tab_button(bar: &mut ChildSpawnerCommands<'_>, spec: &TabButtonSpec<'_>) {
    let text_token = if spec.is_active {
        ThemedColor::TextOnSurface
    } else {
        ThemedColor::TextOnSurfaceVariant
    };

    let mut btn_cmd = bar.spawn((
        Node {
            padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        ZIndex(1),
        crate::animations::SlidingIndicatorItem {
            owner: spec.bar_entity,
            index: spec.index,
        },
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Tab)
            .label(spec.label.to_owned())
            .selected(spec.is_active)
            .set_position(spec.index + 1, spec.tab_count),
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
        Button,
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(48.0, 32.0),
            touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
        },
        TabButton { index: spec.index },
        bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Pointer),
        Interaction::default(),
        UiTransform::IDENTITY,
        crate::animations::InteractionSpring::subtle(),
    ));
    attach_tab_button_click_observer(
        &mut btn_cmd,
        spec.widget_entity,
        spec.index,
        spec.bind_signal,
    );
    let label_text = spec.label.to_owned();
    btn_cmd.with_children(|btn| {
        btn.spawn((
            Text::new(label_text),
            TextFont {
                font_size: FontSize::Px(13.0),
                ..default()
            },
            TextColor(ThemeTokens::default().resolve(&text_token)),
            text_token,
        ));
    });
}

fn queue_tab_content_tagging(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    start_index: usize,
) {
    cmd.commands().queue(move |world: &mut World| {
        // Structure: widget_entity -> [tab_bar, content_container]
        let Some(root_children) = world
            .entity(widget_entity)
            .get::<Children>()
            .map(|c| c.to_vec())
        else {
            return;
        };

        let Some(&content_container) = root_children.get(1) else {
            return;
        };
        let Some(content_children) = world
            .entity(content_container)
            .get::<Children>()
            .map(|c| c.to_vec())
        else {
            return;
        };

        for (idx, child) in content_children.iter().enumerate() {
            world.entity_mut(*child).insert(TabContent { index: idx });
            if let Some(mut node) = world.get_mut::<Node>(*child) {
                if idx == start_index {
                    node.display = Display::Flex;
                    node.width = Val::Percent(100.0);
                } else {
                    node.display = Display::None;
                }
            }
        }
    });
}

fn attach_tabs_signal_observer(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Entity,
) {
    cmd.commands().observe_signal_scoped(
        bind_signal,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<usize>>,
              mut state_q: Query<'_, '_, (&mut TabsState, &Children)>,
              children_q: Query<'_, '_, &Children>,
              mut btn_bg_q: TabButtonStyleQuery<'_, '_>,
              mut text_q: Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<TabButton>>,
              mut content_q: Query<'_, '_, (&mut Node, &TabContent)>,
              theme: Option<Res<'_, ThemeTokens>>,
              mut commands: Commands<'_, '_>| {
            if let Ok((mut state, root_children)) = state_q.get_mut(widget_entity) {
                let prev_index = state.as_ref().active;
                let new_index = trigger.new_value;
                if prev_index != new_index {
                    state.active = new_index;
                }
                let default_theme = ThemeTokens::default();
                let theme_ref = theme.as_deref().unwrap_or(&default_theme);

                if let Some(&bar_entity) = root_children.first() {
                    update_tab_buttons(
                        bar_entity,
                        new_index,
                        &children_q,
                        &mut btn_bg_q,
                        &mut text_q,
                        theme_ref,
                    );
                    commands.queue(move |world: &mut World| {
                        sync_tab_bar_indicator_world(world, bar_entity, new_index);
                    });
                }

                if let Some(&content_entity) = root_children.get(1) {
                    update_tab_content(content_entity, new_index, &children_q, &mut content_q);
                    if prev_index != new_index {
                        animate_tab_panel_enter(
                            &mut commands,
                            content_entity,
                            prev_index,
                            new_index,
                        );
                    }
                }
            }
        },
    );
}

impl<C: WidgetTuple> Widget for Tabs<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let num_tabs = self.labels.len();
        let start_index = self.start_index.min(num_tabs.saturating_sub(1));
        let bind_signal = self.bind;

        // Root container: column with tab bar on top, content below
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                ..default()
            },
            TabsState {
                active: start_index,
            },
            TabsCount(num_tabs),
            FocusAxisCapture::Horizontal,
            next_auto_tab_index(),
        ));
        if let Some(sig) = bind_signal {
            cmd.insert(TabsBindSignal(sig));
        }

        self.modifier.apply(&mut cmd);
        let widget_entity = cmd.id();

        cmd.observe(
            move |mut trigger: On<'_, '_, PointerPress>,
                  focus_manager: Option<ResMut<'_, FocusManager>>,
                  mut commands: Commands<'_, '_>| {
                trigger.propagate(false);
                if let Some(mut fm) = focus_manager {
                    set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
                }
            },
        );

        let default_theme = ThemeTokens::default();
        let init_theme = env.get::<ThemeTokens>().unwrap_or(&default_theme);
        let rail_border = UiRect::bottom(Val::Px(init_theme.outline_width.max(1.0)));

        cmd.with_children(|root| {
            // Tab bar row (with GPU spring-gliding bottom indicator bar)
            let mut bar_cmd = root.spawn((
                Node {
                    position_type: PositionType::Relative,
                    flex_direction: FlexDirection::Row,
                    width: Val::Percent(100.0),
                    border: rail_border,
                    ..default()
                },
                BorderColor::all(init_theme.resolve(&ThemedColor::BorderOutlineVariant)),
                ThemedColor::BorderOutlineVariant,
                crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::TabList)
                    .label("Tabs"),
            ));
            let bar_entity = bar_cmd.id();
            bar_cmd.with_children(|bar| {
                let tab_count = self.labels.len();
                if tab_count > 0 {
                    crate::animations::bindings::spawn_sliding_bottom_bar_child(
                        bar,
                        bar_entity,
                        start_index,
                        2.5,
                    );
                }
                for (i, label) in self.labels.iter().enumerate() {
                    let spec = TabButtonSpec {
                        widget_entity,
                        bar_entity,
                        index: i,
                        tab_count,
                        label,
                        is_active: i == start_index,
                        bind_signal,
                    };
                    spawn_tab_button(bar, &spec);
                }
            });

            // Content container: holds all content panels with clean breathing room below indicator rail
            root.spawn((Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::top(Val::Px(10.0)),
                ..default()
            },))
                .with_children(|content_area| {
                    self.children.spawn_all(content_area, env);
                });
        });

        queue_tab_content_tagging(&mut cmd, widget_entity, start_index);

        if let Some(sig) = bind_signal {
            attach_tabs_signal_observer(&mut cmd, widget_entity, sig);
        }

        widget_entity
    }
}

/// Updates the visual state and AccessKit `selected` state of tab buttons.
pub(crate) fn update_tab_buttons(
    bar_entity: Entity,
    active_index: usize,
    children_q: &Query<'_, '_, &Children>,
    btn_bg_q: &mut TabButtonStyleQuery<'_, '_>,
    text_q: &mut Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<TabButton>>,
    theme: &ThemeTokens,
) {
    if let Ok(buttons) = children_q.get(bar_entity) {
        for btn_entity in buttons {
            if let Ok((mut bg, mut bc, tab_btn, a11y_opt)) = btn_bg_q.get_mut(*btn_entity) {
                let is_active = tab_btn.index == active_index;
                if let Some(mut a11y) = a11y_opt
                    && a11y.as_ref().is_selected != is_active
                {
                    a11y.is_selected = is_active;
                }

                if bg.as_ref().0 != Color::NONE {
                    bg.0 = Color::NONE;
                }

                let next_border = BorderColor::all(Color::NONE);
                if *bc.as_ref() != next_border {
                    *bc = next_border;
                }

                // Update text color inside button
                if let Ok(btn_children) = children_q.get(*btn_entity) {
                    for text_ent in btn_children {
                        if let Ok((mut text_color, mut text_token)) = text_q.get_mut(*text_ent) {
                            let new_text_token = if is_active {
                                ThemedColor::TextOnSurface
                            } else {
                                ThemedColor::TextOnSurfaceVariant
                            };
                            let next_text = theme.resolve(&new_text_token);
                            if *text_token.as_ref() != new_text_token {
                                *text_token = new_text_token;
                            }
                            if text_color.as_ref().0 != next_text {
                                text_color.0 = next_text;
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Updates tab content visibility: shows the active panel, hides others.
pub(crate) fn update_tab_content(
    content_container: Entity,
    active_index: usize,
    children_q: &Query<'_, '_, &Children>,
    content_q: &mut Query<'_, '_, (&mut Node, &TabContent)>,
) {
    if let Ok(panels) = children_q.get(content_container) {
        for panel_entity in panels {
            if let Ok((mut node, tab_content)) = content_q.get_mut(*panel_entity) {
                if tab_content.index == active_index {
                    if node.as_ref().display != Display::Flex {
                        node.display = Display::Flex;
                    }
                    if node.as_ref().width != Val::Percent(100.0) {
                        node.width = Val::Percent(100.0);
                    }
                } else if node.as_ref().display != Display::None {
                    node.display = Display::None;
                }
            }
        }
    }
}

type TabsKbStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut TabsState,
        Option<&'static TabsCount>,
        Option<&'static Children>,
        Option<&'static TabsBindSignal>,
    ),
>;

/// System parameters for keyboard navigation of [`Tabs`] widgets.
#[derive(SystemParam)]
pub struct TabsKbParams<'w, 's> {
    states: TabsKbStateQuery<'w, 's>,
    children: Query<'w, 's, &'static Children>,
    buttons: TabButtonStyleQuery<'w, 's>,
    texts: Query<'w, 's, (&'static mut TextColor, &'static mut ThemedColor), Without<TabButton>>,
    contents: Query<'w, 's, (&'static mut Node, &'static TabContent)>,
}

impl core::fmt::Debug for TabsKbParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TabsKbParams").finish_non_exhaustive()
    }
}

impl TabsKbParams<'_, '_> {
    /// Navigates the active tab on `focused` if it is a [`Tabs`] widget, syncing button styles,
    /// content panel visibility, and bound signal.
    pub(crate) fn navigate_focused(
        &mut self,
        focused: Entity,
        select_fn: impl FnOnce(usize, usize) -> Option<usize>,
        theme: &ThemeTokens,
        commands: &mut Commands<'_, '_>,
    ) -> bool {
        let Ok((mut state, count_opt, root_children_opt, bind_sig)) = self.states.get_mut(focused)
        else {
            return false;
        };
        let num_tabs = if let Some(count) = count_opt {
            count.0
        } else if let Some(root_children) = root_children_opt
            && let Some(&bar_entity) = root_children.first()
            && let Ok(bar_children) = self.children.get(bar_entity)
        {
            bar_children.len()
        } else {
            0
        };
        let prev_idx = state.as_ref().active;
        if let Some(next_idx) = select_fn(prev_idx, num_tabs) {
            state.active = next_idx;
            if let Some(root_children) = root_children_opt {
                if let Some(&bar_entity) = root_children.first() {
                    update_tab_buttons(
                        bar_entity,
                        next_idx,
                        &self.children,
                        &mut self.buttons,
                        &mut self.texts,
                        theme,
                    );
                    commands.queue(move |world: &mut World| {
                        sync_tab_bar_indicator_world(world, bar_entity, next_idx);
                    });
                }
                if let Some(&content_entity) = root_children.get(1) {
                    update_tab_content(
                        content_entity,
                        next_idx,
                        &self.children,
                        &mut self.contents,
                    );
                    animate_tab_panel_enter(commands, content_entity, prev_idx, next_idx);
                }
            }
            if let Some(sig) = bind_sig {
                commands.set_signal(sig.0, next_idx);
            }
        }
        true
    }
}

type TabsBumperCandidateQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static FocusScope>,
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<&'static InheritedVisibility>,
    ),
    (With<TabsState>, Without<TabContent>),
>;

/// Cycles the active tab on the focused or active-scope [`Tabs`] widget when a
/// [`FocusBumperStep`] (`LB`/`RB`) or horizontal [`FocusStepValue`] (`D-Pad Left`/`Right`)
/// message is dispatched.
pub fn handle_tabs_bumper_navigation(
    (mut bumper_msgs, mut step_msgs): (
        MessageReader<'_, '_, FocusBumperStep>,
        MessageReader<'_, '_, FocusStepValue>,
    ),
    active_scope: Option<Res<'_, ActiveFocusScope>>,
    focus_manager: Option<Res<'_, FocusManager>>,
    candidates: TabsBumperCandidateQuery<'_, '_>,
    mut tabs_params: TabsKbParams<'_, '_>,
    theme: Option<Res<'_, ThemeTokens>>,
    mut commands: Commands<'_, '_>,
) {
    let default_theme = ThemeTokens::default();
    let theme_ref = theme.as_deref().unwrap_or(&default_theme);

    for step_ev in step_msgs.read() {
        if !step_ev.delta.is_finite() || step_ev.delta == 0.0 {
            continue;
        }
        let dir = if step_ev.delta < 0.0 { -1_i32 } else { 1_i32 };
        tabs_params.navigate_focused(
            step_ev.target,
            |cur, len| {
                if len == 0 {
                    return None;
                }
                let next = if dir < 0 {
                    cur.saturating_sub(1)
                } else {
                    (cur + 1).min(len - 1)
                };
                (next != cur).then_some(next)
            },
            theme_ref,
            &mut commands,
        );
    }

    let mut net_delta: i32 = 0;
    for msg in bumper_msgs.read() {
        net_delta = net_delta.saturating_add(msg.delta);
    }
    if net_delta == 0 {
        return;
    }

    let scope = active_scope
        .as_deref()
        .copied()
        .unwrap_or_else(ActiveFocusScope::default);
    let focused = focus_manager.as_deref().and_then(|fm| fm.focused_entity);

    let target = if let Some(foc) = focused
        && let Ok((entity, fs, node, vis, inh)) = candidates.get(foc)
        && scope.matches(fs)
        && is_focusable_visible(node, vis, inh)
    {
        Some(entity)
    } else if scope.0.is_some() {
        candidates
            .iter()
            .find(|&(_, fs, node, vis, inh)| {
                scope.matches(fs) && is_focusable_visible(node, vis, inh)
            })
            .map(|(entity, ..)| entity)
    } else {
        None
    };

    let Some(target_entity) = target else {
        return;
    };

    let step = net_delta.signum();
    tabs_params.navigate_focused(
        target_entity,
        |cur, len| {
            if len == 0 {
                return None;
            }
            let next = if step < 0 {
                (cur + len - 1) % len
            } else {
                (cur + 1) % len
            };
            (next != cur).then_some(next)
        },
        theme_ref,
        &mut commands,
    );
}

fn sync_tab_bar_indicator_world(world: &mut World, bar_entity: Entity, active_index: usize) {
    let Some(children) = world.get::<Children>(bar_entity).map(|c| c.to_vec()) else {
        return;
    };
    for child in children {
        if let Some(mut ind) = world.get_mut::<crate::animations::SlidingIndicator>(child)
            && ind.as_ref().active_index != active_index
        {
            ind.active_index = active_index;
            break;
        }
    }
}

fn animate_tab_panel_enter(
    commands: &mut Commands<'_, '_>,
    content_container: Entity,
    prev_index: usize,
    new_index: usize,
) {
    let shift = if new_index >= prev_index { 10.0 } else { -10.0 };
    commands.queue(move |world: &mut World| {
        let Some(children) = world.get::<Children>(content_container).map(|c| c.to_vec()) else {
            return;
        };
        for panel in children {
            let is_target = world
                .get::<TabContent>(panel)
                .is_some_and(|tc| tc.index == new_index);
            if is_target {
                match world.get_entity_mut(panel) {
                    Ok(mut e) => {
                        e.insert(crate::animations::EnterMotion(
                            vut_core::MotionPreset::slide_inline(shift)
                                .spring(vut_core::SpringSpec::SNAPPY),
                        ));
                    }
                    Err(err) => {
                        tracing::trace!(?panel, "Tab panel unavailable for enter motion: {err}");
                    }
                }
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{signals::Signal, style::HasModifier, testing::VutTestHarness};

    #[test]
    fn test_empty_tabs_spawns_and_updates_without_panic() {
        let mut harness = VutTestHarness::new();
        let empty_tabs = harness.spawn(Tabs::new(&[]));
        let label_only_tabs = harness.spawn(Tabs::new(&["General", "Audio"]));
        harness.tick(2);
        assert!(harness.has::<TabsState>(empty_tabs));
        assert!(harness.has::<TabsState>(label_only_tabs));
    }

    #[test]
    fn test_tabs_bumper_navigation_cycles_scoped_tabs_and_updates_signal() {
        let mut harness = VutTestHarness::new_full();
        harness
            .app
            .world_mut()
            .insert_resource(ActiveFocusScope(Some(4)));
        let sig = harness.app.world_mut().spawn(Signal::new(0_usize)).id();
        let tabs = harness.spawn(
            Tabs::new(&["Display", "Audio", "Controls"])
                .bind(sig)
                .focus_scope(4),
        );
        harness
            .app
            .world_mut()
            .entity_mut(tabs)
            .insert(InheritedVisibility::VISIBLE);
        let other = harness.spawn(Tabs::new(&["A", "B"]).focus_scope(9));
        harness
            .app
            .world_mut()
            .entity_mut(other)
            .insert(InheritedVisibility::VISIBLE);
        harness.tick(2);

        harness
            .app
            .world_mut()
            .resource_mut::<Messages<FocusBumperStep>>()
            .write(FocusBumperStep { delta: -1 });
        harness.tick(2);

        assert_eq!(harness.get::<TabsState>(tabs).active, 2);
        assert_eq!(harness.get::<Signal<usize>>(sig).value, 2);
        assert_eq!(harness.get::<TabsState>(other).active, 0);
    }

    #[test]
    fn test_tabs_buttons_have_transparent_background_and_spaced_content_panel() {
        let mut harness = VutTestHarness::new();
        let tabs = harness.spawn(Tabs::new(&["General", "Timing", "Output"]));
        harness.tick(2);

        let root_children: Vec<Entity> = harness
            .app
            .world()
            .get::<Children>(tabs)
            .expect("tabs root children")
            .to_vec();
        let bar_entity = root_children[0];
        let content_entity = root_children[1];

        let bar_node = harness
            .app
            .world()
            .get::<Node>(bar_entity)
            .expect("tab bar node");
        assert_ne!(bar_node.border.bottom, Val::Px(0.0));

        let content_node = harness
            .app
            .world()
            .get::<Node>(content_entity)
            .expect("content container node");
        assert_eq!(content_node.padding.top, Val::Px(10.0));

        let bar_children: Vec<Entity> = harness
            .app
            .world()
            .get::<Children>(bar_entity)
            .expect("tab bar children")
            .to_vec();
        let mut checked_buttons = 0;
        for child in bar_children {
            if harness.app.world().get::<TabButton>(child).is_some() {
                let bg = harness
                    .app
                    .world()
                    .get::<BackgroundColor>(child)
                    .expect("tab button background");
                assert_eq!(bg.0, Color::NONE);
                checked_buttons += 1;
            }
        }
        assert_eq!(checked_buttons, 3);
    }
}
