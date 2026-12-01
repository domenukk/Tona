//! Declarative responsive & foldable app shell ([`AdaptiveScaffold`]).
//!
//! Morphs primary navigation chrome automatically between bottom thumb-zone [`NavigationBar`]
//! (compact phones & closed foldables), compact vertical [`NavigationRail`] (unfolded book-mode
//! foldables, small tablets, & landscape phones), and wide labeled `Sidebar` (desktops & large
//! tablets) with zero body remounts, zero lost route/scroll/tab state, and zero idle ECS cost.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{AdaptiveNavMode, TextDirection, TextRole};

use super::{
    NavItem, NavigationBar, NavigationRail,
    navigation_and_data::{
        NAV_BAR_BASE_PAD_BOTTOM_DP, NAV_ICON_PILL_TOP_DP, NAV_RAIL_PILL_H_DP, NAV_RAIL_PILL_W_DP,
        NavItemButtonMarker, NavItemIconSlotMarker, NavItemLabelMarker,
    },
};
use crate::{
    animations::{SlidingIndicator, SlidingIndicatorKind},
    environment::VutEnvironment,
    responsive::{DelegateBottomSafeArea, SafeAreaNode, TextDirectionRes, ViewportMetricsRes},
    signals::{Signal, SignalId},
    style::{HasModifier, Modifier},
    theme::ThemedStyle,
    widget::Widget,
};

/// Default width (`dp`) for compact side [`AdaptiveNavMode::Rail`].
const COMPACT_RAIL_WIDTH_DP: f32 = 78.0;
/// Default width (`dp`) for expanded desktop [`AdaptiveNavMode::Sidebar`].
const DEFAULT_SIDEBAR_WIDTH_DP: f32 = 156.0;

/// Live topology state of an [`AdaptiveScaffold`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveScaffoldState {
    /// Currently active primary navigation presentation (`BottomBar`, `Rail`, or `Sidebar`).
    pub mode: AdaptiveNavMode,
    /// Configured width (`dp`) in [`AdaptiveNavMode::Sidebar`] mode.
    pub sidebar_width_dp: f32,
    /// Shared active-tab `Signal<usize>` synchronized across rail and bottom bar.
    pub tab_signal: Entity,
    rail_entity: Entity,
    bottom_entity: Entity,
}

impl AdaptiveScaffoldState {
    /// Returns the active navigation chrome entity (`NavigationRail` or `NavigationBar`).
    #[must_use]
    pub const fn active_nav_entity(&self) -> Entity {
        match self.mode {
            AdaptiveNavMode::BottomBar => self.bottom_entity,
            AdaptiveNavMode::Rail | AdaptiveNavMode::Sidebar => self.rail_entity,
        }
    }

    /// Returns the vertical `NavigationRail` / `Sidebar` entity owned by this scaffold.
    #[must_use]
    pub const fn rail_entity(&self) -> Entity {
        self.rail_entity
    }

    /// Returns the compact horizontal `NavigationBar` entity owned by this scaffold.
    #[must_use]
    pub const fn bottom_entity(&self) -> Entity {
        self.bottom_entity
    }
}

/// Zero-boilerplate adaptive application scaffold wrapping primary navigation + any body widget
/// (such as [`crate::Navigator`], [`crate::SplitNavigator`], or a responsive [`crate::Grid`]).
///
/// Preserves the live body entity tree across every phone ↔ foldable ↔ tablet ↔ desktop and
/// portrait ↔ landscape transition, updating layout strictly when [`ViewportMetricsRes`] or
/// [`TextDirectionRes`] flips mode (`0.0 ns` cost on steady frames).
#[derive(Debug)]
pub struct AdaptiveScaffold<B: Widget> {
    items: Vec<NavItem>,
    initial_tab: usize,
    bind_tab: Option<Entity>,
    frosted: bool,
    apply_safe_area: bool,
    sidebar_width_dp: f32,
    body: B,
    /// Style & layout modifier on the scaffold root.
    pub modifier: Modifier,
}

impl<B: Widget> AdaptiveScaffold<B> {
    /// Creates an adaptive scaffold with primary `items` and `body` content.
    #[must_use]
    pub fn new(items: Vec<NavItem>, body: B) -> Self {
        Self {
            items,
            initial_tab: 0,
            bind_tab: None,
            frosted: false,
            apply_safe_area: true,
            sidebar_width_dp: DEFAULT_SIDEBAR_WIDTH_DP,
            body,
            modifier: Modifier::new().fill(),
        }
    }

    /// Sets the initially active tab index.
    #[must_use]
    pub const fn active(mut self, index: usize) -> Self {
        self.initial_tab = index;
        self
    }

    /// Binds active tab selection two-way to a `Signal<usize>` (shared directly with `Navigator::bind_tab`).
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind_tab = Some(signal);
        self
    }

    /// Binds active tab selection two-way to a typed [`SignalId<usize>`].
    #[must_use]
    pub const fn bind_id(mut self, signal: SignalId<usize>) -> Self {
        self.bind_tab = Some(signal.entity());
        self
    }

    /// Enables or disables frosted glass chrome on the active rail / bottom bar.
    #[must_use]
    pub const fn frosted(mut self, frosted: bool) -> Self {
        self.frosted = frosted;
        self
    }

    /// Enables or disables automatic notch / home-bar / keyboard safe-area padding (`true` default).
    #[must_use]
    pub const fn safe_area(mut self, enabled: bool) -> Self {
        self.apply_safe_area = enabled;
        self
    }

    /// Sets the rail width (`dp`) when expanded into desktop [`AdaptiveNavMode::Sidebar`] mode.
    #[must_use]
    pub const fn sidebar_width(mut self, width_dp: f32) -> Self {
        self.sidebar_width_dp = if width_dp.is_finite() && width_dp >= 84.0 {
            width_dp
        } else {
            DEFAULT_SIDEBAR_WIDTH_DP
        };
        self
    }
}

impl<B: Widget> HasModifier for AdaptiveScaffold<B> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<B: Widget> Widget for AdaptiveScaffold<B> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let start = self.initial_tab.min(self.items.len().saturating_sub(1));
        let tab_sig = self
            .bind_tab
            .unwrap_or_else(|| parent.commands().spawn(Signal::new(start)).id());
        let rail_items = self.items.clone();
        let bar_items = self.items;
        let frosted = self.frosted;
        let sidebar_w = self.sidebar_width_dp;
        let body = self.body;

        let mut cmd = parent.spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            overflow: Overflow::clip(),
            ..default()
        });
        if self.apply_safe_area {
            cmd.insert(SafeAreaNode::default());
        }
        self.modifier.apply(&mut cmd);
        let root = cmd.id();

        let mut rail_entity = Entity::PLACEHOLDER;
        let mut bottom_entity = Entity::PLACEHOLDER;
        cmd.with_children(|shell| {
            rail_entity = NavigationRail::new(rail_items)
                .active(start)
                .bind(tab_sig)
                .frosted(frosted)
                .flush(true)
                .expanded(true)
                .w(sidebar_w)
                .flex_shrink(0.0)
                .spawn(shell, env);

            // Persistent body host — never unmounted across tablet/foldable/phone switches!
            shell
                .spawn(Node {
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    width: Val::Auto,
                    height: Val::Auto,
                    align_self: AlignSelf::Stretch,
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|content| {
                    body.spawn(content, env);
                });

            bottom_entity = NavigationBar::new(bar_items)
                .active(start)
                .bind(tab_sig)
                .frosted(frosted)
                .flush(true)
                .flex_shrink(0.0)
                .spawn(shell, env);
        });

        // Default bottom bar hidden until `sync_adaptive_scaffolds` evaluates exact viewport class.
        cmd.insert(AdaptiveScaffoldState {
            mode: AdaptiveNavMode::Sidebar,
            sidebar_width_dp: sidebar_w,
            tab_signal: tab_sig,
            rail_entity,
            bottom_entity,
        });
        cmd.commands().queue(move |world: &mut World| {
            if let Some(mut bn) = world.get_mut::<Node>(bottom_entity) {
                bn.display = Display::None;
            }
        });

        root
    }
}

#[inline]
fn apply_scaffold_nodes(
    mode: AdaptiveNavMode,
    is_rtl: bool,
    sidebar_w: f32,
    bottom_safe_dp: Option<f32>,
    root_node: &mut Mut<'_, Node>,
    rail_node: Option<&mut Mut<'_, Node>>,
    bar_node: Option<&mut Mut<'_, Node>>,
) {
    let want_dir = match mode {
        AdaptiveNavMode::BottomBar => FlexDirection::Column,
        AdaptiveNavMode::Rail | AdaptiveNavMode::Sidebar => {
            if is_rtl {
                FlexDirection::RowReverse
            } else {
                FlexDirection::Row
            }
        }
    };
    if root_node.as_ref().flex_direction != want_dir {
        root_node.flex_direction = want_dir;
    }

    let is_sidebar = matches!(mode, AdaptiveNavMode::Sidebar);
    let (want_rail_disp, want_rail_w, want_bar_disp) = match mode {
        AdaptiveNavMode::BottomBar => {
            (Display::None, Val::Px(COMPACT_RAIL_WIDTH_DP), Display::Flex)
        }
        AdaptiveNavMode::Rail => (Display::Flex, Val::Px(COMPACT_RAIL_WIDTH_DP), Display::None),
        AdaptiveNavMode::Sidebar => (Display::Flex, Val::Px(sidebar_w), Display::None),
    };

    if let Some(rn) = rail_node {
        if rn.as_ref().display != want_rail_disp {
            rn.display = want_rail_disp;
        }
        if rn.as_ref().width != want_rail_w {
            rn.width = want_rail_w;
        }
        let want_align = if is_sidebar {
            AlignItems::Stretch
        } else {
            AlignItems::Center
        };
        if rn.as_ref().align_items != want_align {
            rn.align_items = want_align;
        }
        let want_pad = if is_sidebar {
            UiRect::axes(Val::Px(10.0), Val::Px(12.0))
        } else {
            UiRect::axes(Val::Px(6.0), Val::Px(12.0))
        };
        if rn.as_ref().padding != want_pad {
            rn.padding = want_pad;
        }
        let want_gap = Val::Px(if is_sidebar { 4.0 } else { 8.0 });
        if rn.as_ref().row_gap != want_gap {
            rn.row_gap = want_gap;
        }
    }
    if let Some(bn) = bar_node {
        if bn.as_ref().display != want_bar_disp {
            bn.display = want_bar_disp;
        }
        // Extend the tonal bottom bar seamlessly into the OS bottom gesture safe area while keeping
        // the root scaffold top/horizontal safe-area clearances untouched.
        if matches!(mode, AdaptiveNavMode::BottomBar)
            && let Some(inset_b) = bottom_safe_dp
            && inset_b > 0.0
        {
            if root_node.as_ref().padding.bottom != Val::Px(0.0) {
                root_node.padding.bottom = Val::Px(0.0);
            }
            let want_b = Val::Px(NAV_BAR_BASE_PAD_BOTTOM_DP + inset_b);
            if bn.as_ref().padding.bottom != want_b {
                bn.padding.bottom = want_b;
            }
        } else if bn.as_ref().padding.bottom != Val::Px(NAV_BAR_BASE_PAD_BOTTOM_DP) {
            bn.padding.bottom = Val::Px(NAV_BAR_BASE_PAD_BOTTOM_DP);
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(in crate::widgets::modern) struct ScaffoldRailChildren<'w, 's> {
    buttons: Query<'w, 's, (Entity, &'static NavItemButtonMarker)>,
    icon_slots: Query<'w, 's, (Entity, &'static NavItemIconSlotMarker)>,
    labels: Query<'w, 's, (&'static NavItemLabelMarker, &'static mut ThemedStyle), With<Text>>,
    indicators: Query<'w, 's, &'static mut SlidingIndicator>,
}

fn morph_rail_items(
    rail_entity: Entity,
    expanded_sidebar: bool,
    is_rtl: bool,
    nodes: &mut Query<'_, '_, &mut Node>,
    kids: &mut ScaffoldRailChildren<'_, '_>,
) {
    let want_kind = if expanded_sidebar {
        SlidingIndicatorKind::Pill
    } else {
        SlidingIndicatorKind::IconPill {
            width_px: NAV_RAIL_PILL_W_DP,
            height_px: NAV_RAIL_PILL_H_DP,
            top_inset_px: NAV_ICON_PILL_TOP_DP,
        }
    };
    for mut ind in &mut kids.indicators {
        if ind.as_ref().owner == rail_entity && ind.as_ref().kind != want_kind {
            ind.kind = want_kind;
        }
    }
    let want_btn_dir = if expanded_sidebar {
        if is_rtl {
            FlexDirection::RowReverse
        } else {
            FlexDirection::Row
        }
    } else {
        FlexDirection::Column
    };
    let (want_pad, want_min_h, want_rg, want_cg) = if expanded_sidebar {
        (UiRect::axes(Val::Px(12.0), Val::Px(7.0)), 38.0, 0.0, 10.0)
    } else {
        (
            UiRect::vertical(Val::Px(NAV_ICON_PILL_TOP_DP)),
            48.0,
            3.0,
            0.0,
        )
    };
    for (btn_e, marker) in &kids.buttons {
        if marker.owner == rail_entity
            && let Ok(mut n) = nodes.get_mut(btn_e)
        {
            if n.as_ref().flex_direction != want_btn_dir {
                n.flex_direction = want_btn_dir;
            }
            if n.as_ref().padding != want_pad {
                n.padding = want_pad;
            }
            if n.as_ref().min_height != Val::Px(want_min_h) {
                n.min_height = Val::Px(want_min_h);
            }
            if n.as_ref().row_gap != Val::Px(want_rg) {
                n.row_gap = Val::Px(want_rg);
            }
            if n.as_ref().column_gap != Val::Px(want_cg) {
                n.column_gap = Val::Px(want_cg);
            }
        }
    }
    let (slot_w, slot_h) = if expanded_sidebar {
        (22.0, 22.0)
    } else {
        (NAV_RAIL_PILL_W_DP, NAV_RAIL_PILL_H_DP)
    };
    for (slot_e, marker) in &kids.icon_slots {
        if marker.owner == rail_entity
            && let Ok(mut n) = nodes.get_mut(slot_e)
            && (n.as_ref().width != Val::Px(slot_w) || n.as_ref().height != Val::Px(slot_h))
        {
            n.width = Val::Px(slot_w);
            n.height = Val::Px(slot_h);
        }
    }
    let want_role = Some(if expanded_sidebar {
        TextRole::Label
    } else {
        TextRole::Caption
    });
    for (marker, mut style) in &mut kids.labels {
        if marker.owner == rail_entity && style.as_ref().text_role != want_role {
            style.text_role = want_role;
        }
    }
}

type ScaffoldRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut AdaptiveScaffoldState,
        Option<&'static SafeAreaNode>,
        Has<DelegateBottomSafeArea>,
    ),
>;

/// Morphs [`AdaptiveScaffold`] navigation topology strictly on viewport, fold, DPI, or RTL changes
/// (`0.0 ns` cost and zero ECS writes on steady frames).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(in crate::widgets::modern) fn sync_adaptive_scaffolds(
    viewport: Option<Res<'_, ViewportMetricsRes>>,
    direction: Option<Res<'_, TextDirectionRes>>,
    mut scaffolds: ScaffoldRootQuery<'_, '_>,
    mut nodes: Query<'_, '_, &mut Node>,
    mut rail_kids: ScaffoldRailChildren<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let vp_dirty = viewport.as_ref().is_some_and(DetectChanges::is_changed);
    let dir_dirty = direction.as_ref().is_some_and(DetectChanges::is_changed);
    let desired_mode = viewport
        .as_deref()
        .map_or(AdaptiveNavMode::Sidebar, |vp| vp.0.adaptive_nav_mode());
    let is_rtl = direction
        .as_deref()
        .is_some_and(|d| d.0 == TextDirection::Rtl);

    for (root_ent, mut st, safe_opt, has_delegate) in &mut scaffolds {
        if !vp_dirty && !dir_dirty && !st.is_added() {
            continue;
        }
        let want_delegate =
            safe_opt.is_some() && matches!(desired_mode, AdaptiveNavMode::BottomBar);
        if want_delegate != has_delegate {
            if want_delegate {
                commands.entity(root_ent).insert(DelegateBottomSafeArea);
            } else {
                commands.entity(root_ent).remove::<DelegateBottomSafeArea>();
            }
        }
        let bottom_safe = safe_opt.and_then(|cfg| {
            viewport.as_deref().map(|vp| {
                let sa_b = vp.0.safe_area.bottom.max(0.0);
                if cfg.avoid_keyboard {
                    sa_b.max(vp.0.keyboard.height_px.max(0.0))
                } else {
                    sa_b
                }
            })
        });
        let mode_changed = st.is_added() || st.as_ref().mode != desired_mode;
        if st.as_ref().mode != desired_mode {
            st.mode = desired_mode;
        }
        let sidebar_w = st.as_ref().sidebar_width_dp;
        let rail_e = st.as_ref().rail_entity;
        let bar_e = st.as_ref().bottom_entity;
        match nodes.get_many_mut([root_ent, rail_e, bar_e]) {
            Ok([mut root_n, mut rail_n, mut bar_n]) => {
                apply_scaffold_nodes(
                    desired_mode,
                    is_rtl,
                    sidebar_w,
                    bottom_safe,
                    &mut root_n,
                    Some(&mut rail_n),
                    Some(&mut bar_n),
                );
            }
            Err(err) => {
                tracing::debug!(
                    ?root_ent,
                    ?rail_e,
                    ?bar_e,
                    ?err,
                    root_entity = ?root_ent,
                    "AdaptiveScaffold sync skipped: scaffold layout nodes unavailable"
                );
            }
        }
        if (mode_changed || dir_dirty) && !matches!(desired_mode, AdaptiveNavMode::BottomBar) {
            morph_rail_items(
                rail_e,
                matches!(desired_mode, AdaptiveNavMode::Sidebar),
                is_rtl,
                &mut nodes,
                &mut rail_kids,
            );
        }
    }
}
