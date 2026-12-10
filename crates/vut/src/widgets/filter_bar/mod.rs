//! Borderless category [`FilterBar`] strip with live locked-width tabular badge counts,
//! pointer click, keyboard arrow/home/end, gamepad `LB`/`RB` bumper cycling, and `Signal<usize>` binding.
//!
//! Built for world map atlases (`ALL 42 · QUESTS 8 · SAFEHOUSES 5 · SHOPS 9`), boutique/inventory
//! category rails, smartphone tabs, and preset/module browsers.

#[cfg(test)]
mod tests;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, ui::FocusPolicy};
use bevy_picking::prelude::PointerClick;

use crate::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{
        ActiveFocusScope, FocusBumperStep, FocusManager, FocusScope, next_auto_tab_index,
        reveal_focus_visible, set_focus_from_pointer,
    },
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, tabular_text_font},
    widget::Widget,
};

const FILTER_BAR_GAP_X_PX: f32 = 6.0;
const FILTER_BAR_GAP_Y_PX: f32 = 5.0;
const FILTER_CHIP_PAD_X_PX: f32 = 11.0;
const FILTER_CHIP_PAD_Y_PX: f32 = 5.0;
const FILTER_CHIP_INNER_GAP_PX: f32 = 5.0;

/// Single category item inside a [`FilterBar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterItem {
    /// Category display label (e.g., `"SAFEHOUSES"`).
    pub label: String,
    /// Optional live item count rendered in tabular figures (e.g., `Some(5)`).
    pub count: Option<u32>,
}

impl FilterItem {
    /// Creates a filter category without a count badge.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            count: None,
        }
    }

    /// Creates a filter category displaying a live tabular `count`.
    #[must_use]
    pub fn with_count(label: impl Into<String>, count: u32) -> Self {
        Self {
            label: label.into(),
            count: Some(count),
        }
    }
}

/// Authoritative runtime state component for a [`FilterBar`].
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct FilterBarState {
    /// Ordered filter categories and their live badge counts.
    pub items: Vec<FilterItem>,
    /// Currently selected category index.
    pub active_index: usize,
    /// When `true`, gamepad `LB`/`RB` ([`FocusBumperStep`]) cycles categories whenever this
    /// filter bar belongs to the current [`ActiveFocusScope`].
    pub cycle_on_bumpers: bool,
}

impl FilterBarState {
    /// Updates the live badge count on category `index` if it differs, returning `true` when changed.
    pub fn set_count(&mut self, index: usize, count: Option<u32>) -> bool {
        let Some(item) = self.items.get_mut(index) else {
            return false;
        };
        if item.count == count {
            return false;
        }
        item.count = count;
        true
    }

    /// Steps [`Self::active_index`] with wrap-around by signed `delta`, returning the new index if changed.
    pub fn step_wrapped(&mut self, delta: i32) -> Option<usize> {
        let len = self.items.len();
        if len <= 1 || delta == 0 {
            return None;
        }
        let Ok(abs_delta) = usize::try_from(delta.unsigned_abs()) else {
            return None;
        };
        let mag = abs_delta % len;
        let shift = if delta >= 0 { mag } else { (len - mag) % len };
        let next = (self.active_index % len + shift) % len;
        if next == self.active_index {
            return None;
        }
        self.active_index = next;
        Some(next)
    }
}

/// Bound `Signal<usize>` entity attached to a [`FilterBar`].
#[derive(Component, Debug, Clone, Copy)]
pub struct FilterBarBindSignal(pub Entity);

/// Marker component for an individual category chip inside a [`FilterBar`].
#[derive(Component, Debug, Clone, Copy)]
pub struct FilterChipNode {
    /// Owning [`FilterBar`] entity.
    pub bar: Entity,
    /// Zero-based category index.
    pub index: usize,
}

/// Marker component for the label text inside a [`FilterChipNode`].
#[derive(Component, Debug, Clone, Copy)]
pub struct FilterChipLabelText {
    /// Owning [`FilterBar`] entity.
    pub bar: Entity,
    /// Zero-based category index.
    pub index: usize,
}

/// Marker component for the tabular badge count text inside a [`FilterChipNode`].
#[derive(Component, Debug, Clone, Copy)]
pub struct FilterChipCountText {
    /// Owning [`FilterBar`] entity.
    pub bar: Entity,
    /// Zero-based category index.
    pub index: usize,
}

/// Declarative builder for a borderless category [`FilterBar`].
#[derive(Debug)]
pub struct FilterBar {
    /// Category items rendered left-to-right (wrapping cleanly on narrow screens).
    pub items: Vec<FilterItem>,
    /// Initially active category index.
    pub start_index: usize,
    /// Whether `LB`/`RB` bumper messages cycle categories within the active focus scope.
    pub cycle_on_bumpers: bool,
    /// Optional `Signal<usize>` receiving selection changes.
    pub bind: Option<Entity>,
    /// Root container layout modifier.
    pub modifier: Modifier,
}

impl FilterBar {
    /// Creates a new [`FilterBar`] from category items.
    #[must_use]
    pub const fn new(items: Vec<FilterItem>) -> Self {
        Self {
            items,
            start_index: 0,
            cycle_on_bumpers: true,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets the initially active category index.
    #[must_use]
    pub const fn start_index(mut self, index: usize) -> Self {
        self.start_index = index;
        self
    }

    /// Configures whether shoulder bumpers (`LB`/`RB`) cycle this bar when in scope.
    #[must_use]
    pub const fn cycle_on_bumpers(mut self, enabled: bool) -> Self {
        self.cycle_on_bumpers = enabled;
        self
    }

    /// Binds this bar to a reactive `Signal<usize>` entity.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for FilterBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn spawn_filter_chip_node(
    row: &mut ChildSpawnerCommands<'_>,
    bar_entity: Entity,
    index: usize,
    item: &FilterItem,
    is_active: bool,
    theme: &ThemeTokens,
) -> Entity {
    let radius = BorderRadius::all(Val::Px(theme.radius_full.min(18.0)));
    // Keep unselected filter chips clean & borderless; tint only active selection.
    let bg_col = if is_active {
        theme.primary
    } else {
        Color::NONE
    };
    let label_col = if is_active {
        theme.on_primary
    } else {
        theme.on_surface
    };
    let count_col = if is_active {
        theme.on_primary
    } else {
        theme.on_surface_variant
    };
    let count_disp = if item.count.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    let count_str = item.count.map_or_else(String::new, |n| n.to_string());

    row.spawn((
        FilterChipNode {
            bar: bar_entity,
            index,
        },
        Button,
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(36.0, 26.0),
            touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
        },
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Tab)
            .label(item.label.clone())
            .selected(is_active),
        Interaction::default(),
        FocusPolicy::Block,
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            column_gap: Val::Px(FILTER_CHIP_INNER_GAP_PX),
            padding: UiRect::axes(Val::Px(FILTER_CHIP_PAD_X_PX), Val::Px(FILTER_CHIP_PAD_Y_PX)),
            border: UiRect::ZERO,
            border_radius: radius,
            ..default()
        },
        BackgroundColor(bg_col),
    ))
    .with_children(|chip| {
        chip.spawn((
            FilterChipLabelText {
                bar: bar_entity,
                index,
            },
            Text::new(item.label.clone()),
            tabular_text_font(theme.font_size_xs),
            TextColor(label_col),
            Pickable::IGNORE,
        ));
        chip.spawn((
            FilterChipCountText {
                bar: bar_entity,
                index,
            },
            Node {
                display: count_disp,
                ..default()
            },
            Text::new(count_str),
            tabular_text_font(theme.font_size_xs),
            TextColor(count_col),
            Pickable::IGNORE,
        ));
    })
    .id()
}

fn attach_filter_chip_click_observer(
    cmd: &mut EntityCommands<'_>,
    bar_entity: Entity,
    index: usize,
    bind_signal: Option<Entity>,
) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              mut bars: Query<'_, '_, &mut FilterBarState>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary {
                return;
            }
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, bar_entity);
            }
            if let Ok(mut st) = bars.get_mut(bar_entity)
                && index < st.as_ref().items.len()
                && st.as_ref().active_index != index
            {
                st.active_index = index;
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, index);
                }
            }
        },
    );
}

impl Widget for FilterBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let theme = env
            .get::<ThemeTokens>()
            .cloned()
            .unwrap_or_else(ThemeTokens::default);
        let active = self.start_index.min(self.items.len().saturating_sub(1));
        let items_snapshot = self.items.clone();

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(FILTER_BAR_GAP_X_PX),
                row_gap: Val::Px(FILTER_BAR_GAP_Y_PX),
                ..default()
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::TabList)
                .label("Filters"),
            FilterBarState {
                items: self.items,
                active_index: active,
                cycle_on_bumpers: self.cycle_on_bumpers,
            },
            next_auto_tab_index(),
            Name::new("FilterBar"),
        ));
        if let Some(sig) = self.bind {
            cmd.insert(FilterBarBindSignal(sig));
        }
        self.modifier.apply(&mut cmd);

        let bar_entity = cmd.id();
        let bind_signal = self.bind;

        cmd.with_children(|row| {
            for (index, item) in items_snapshot.iter().enumerate() {
                let chip_id =
                    spawn_filter_chip_node(row, bar_entity, index, item, index == active, &theme);
                let mut chip_commands = row.commands();
                let mut chip_entity_cmd = chip_commands.entity(chip_id);
                attach_filter_chip_click_observer(
                    &mut chip_entity_cmd,
                    bar_entity,
                    index,
                    bind_signal,
                );
            }
        });

        if let Some(sig) = bind_signal {
            cmd.commands().observe_signal_scoped(
                sig,
                bar_entity,
                move |trigger: On<'_, '_, OnChange<usize>>,
                      mut bars: Query<'_, '_, &mut FilterBarState>| {
                    if let Ok(mut st) = bars.get_mut(bar_entity)
                        && trigger.new_value < st.as_ref().items.len()
                        && st.as_ref().active_index != trigger.new_value
                    {
                        st.active_index = trigger.new_value;
                    }
                },
            );
        }

        bar_entity
    }
}

type FilterBarNavQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut FilterBarState,
        Option<&'static FocusScope>,
        Option<&'static FilterBarBindSignal>,
        Option<&'static Node>,
        Option<&'static Visibility>,
    ),
>;

/// Bundled text queries synchronized by [`sync_filter_bar_visuals`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct FilterBarTextParams<'w, 's> {
    labels: Query<
        'w,
        's,
        (
            &'static FilterChipLabelText,
            &'static mut Text,
            &'static mut TextColor,
        ),
    >,
    counts: Query<
        'w,
        's,
        (
            &'static FilterChipCountText,
            &'static mut Node,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<FilterChipLabelText>,
    >,
}

impl core::fmt::Debug for FilterBarTextParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FilterBarTextParams")
            .finish_non_exhaustive()
    }
}

/// Handles keyboard `ArrowLeft`/`ArrowRight`/`Home`/`End` and gamepad [`FocusBumperStep`]
/// selection across [`FilterBar`] widgets.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_filter_bar_navigation(
    mut focus_manager: Option<ResMut<'_, FocusManager>>,
    active_scope: Option<Res<'_, ActiveFocusScope>>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut bumpers: MessageReader<'_, '_, FocusBumperStep>,
    mut bars: FilterBarNavQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let mut bumper_delta: i32 = 0;
    for ev in bumpers.read() {
        bumper_delta = bumper_delta.saturating_add(ev.delta);
    }

    if bumper_delta != 0 {
        let scope_filter = active_scope
            .as_deref()
            .copied()
            .unwrap_or_else(ActiveFocusScope::default);
        for (_, mut st, scope, bind, node, vis) in &mut bars {
            if !st.as_ref().cycle_on_bumpers
                || !scope_filter.matches(scope)
                || !crate::focus::is_focusable_visible(node, vis, None)
            {
                continue;
            }
            if let Some(next) = st.step_wrapped(bumper_delta.signum())
                && let Some(sig) = bind
            {
                commands.set_signal(sig.0, next);
            }
            break;
        }
    }

    let Some(kb) = keyboard.as_deref() else {
        return;
    };
    let Some(focused) = focus_manager.as_deref().and_then(|fm| fm.focused_entity) else {
        return;
    };
    let Ok((_, mut st, _, bind, _, _)) = bars.get_mut(focused) else {
        return;
    };
    let len = st.as_ref().items.len();
    if len == 0 {
        return;
    }
    let next_opt = if kb.just_pressed(KeyCode::Home) {
        Some(0)
    } else if kb.just_pressed(KeyCode::End) {
        Some(len - 1)
    } else if kb.just_pressed(KeyCode::ArrowLeft) {
        st.step_wrapped(-1)
    } else if kb.just_pressed(KeyCode::ArrowRight) {
        st.step_wrapped(1)
    } else {
        None
    };
    if let Some(next) = next_opt {
        if let Some(fm) = focus_manager.as_deref_mut() {
            reveal_focus_visible(fm);
        }
        if st.as_ref().active_index != next {
            st.active_index = next;
        }
        if let Some(sig) = bind {
            commands.set_signal(sig.0, next);
        }
    }
}

/// Synchronizes chip fills, labels, and tabular badge counts strictly when [`FilterBarState`] changes.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_filter_bar_visuals(
    theme: Option<Res<'_, ThemeTokens>>,
    changed_bars: Query<'_, '_, Entity, Changed<FilterBarState>>,
    all_bars: Query<'_, '_, &FilterBarState>,
    mut chips: Query<
        '_,
        '_,
        (
            &FilterChipNode,
            &mut BackgroundColor,
            Option<&mut crate::accessibility::A11yNode>,
        ),
    >,
    mut texts: FilterBarTextParams<'_, '_>,
) {
    let theme_changed = theme.as_ref().is_some_and(DetectChanges::is_changed);
    if changed_bars.is_empty() && !theme_changed {
        return;
    }
    let fallback = ThemeTokens::coastal_golden_hour();
    let tok = theme.as_deref().unwrap_or(&fallback);

    for (chip, mut bg, a11y_opt) in &mut chips {
        if !theme_changed && !changed_bars.contains(chip.bar) {
            continue;
        }
        if let Ok(state) = all_bars.get(chip.bar) {
            let active = chip.index == state.active_index;
            let target = if active { tok.primary } else { Color::NONE };
            if bg.as_ref().0 != target {
                bg.0 = target;
            }
            if let Some(mut a11y) = a11y_opt
                && a11y.as_ref().is_selected != active
            {
                a11y.is_selected = active;
            }
        }
    }

    for (lbl, mut text, mut color) in &mut texts.labels {
        if !theme_changed && !changed_bars.contains(lbl.bar) {
            continue;
        }
        if let Ok(state) = all_bars.get(lbl.bar)
            && let Some(item) = state.items.get(lbl.index)
        {
            if text.as_ref().0 != item.label {
                text.0.clone_from(&item.label);
            }
            let target_col = if lbl.index == state.active_index {
                tok.on_primary
            } else {
                tok.on_surface
            };
            if color.as_ref().0 != target_col {
                color.0 = target_col;
            }
        }
    }

    for (cnt, mut node, mut text, mut color) in &mut texts.counts {
        if !theme_changed && !changed_bars.contains(cnt.bar) {
            continue;
        }
        if let Ok(state) = all_bars.get(cnt.bar)
            && let Some(item) = state.items.get(cnt.index)
        {
            match item.count {
                Some(n) => {
                    let s = n.to_string();
                    if node.as_ref().display != Display::Flex {
                        node.display = Display::Flex;
                    }
                    if text.as_ref().0 != s {
                        text.0 = s;
                    }
                }
                None => {
                    if node.as_ref().display != Display::None {
                        node.display = Display::None;
                    }
                }
            }
            let target_col = if cnt.index == state.active_index {
                tok.on_primary
            } else {
                tok.on_surface_variant
            };
            if color.as_ref().0 != target_col {
                color.0 = target_col;
            }
        }
    }
}
