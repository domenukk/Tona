//! Modern navigation, overlay sheets, and structured data views:
//! [`BottomSheet`], [`Drawer`], [`NavigationBar`], [`NavigationRail`], [`DataTable`], and [`TreeView`].

mod data;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
pub(in crate::widgets::modern) use data::sync_data_table_visuals;
pub use data::{
    DataTable, DataTableColumn, DataTableSelectionChanged, DataTableSelectionMode,
    DataTableSortDirection, DataTableState, TreeBranchTargets, TreeItemSpec, TreeView,
    handle_tree_a11y_expand,
};
use vut_core::TextRole;

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    animations::{InteractionSpring, Presence, SlidingIndicator, SlidingIndicatorItem},
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{SwipeDismissible, TouchTargetMinimum},
    widget::{Widget, WidgetTuple},
};

/// State component for [`BottomSheet`].
#[derive(Component, Debug, Clone, Copy)]
pub struct BottomSheetState {
    /// Whether the sheet is open.
    pub open: bool,
}

/// Inset margin (`px`) around floating [`BottomSheet`]s so corners stay clean off screen edges.
const BOTTOM_SHEET_INSET_PX: f32 = 14.0;

/// Mobile-ergonomic safe-area bottom sheet with drag pill, [`Presence`] slide, and swipe-to-dismiss.
#[derive(Debug)]
pub struct BottomSheet<C: WidgetTuple = ()> {
    /// Optional sheet title.
    pub title: Option<String>,
    /// Initial visibility.
    pub open: bool,
    /// Enables frosted glass backdrop.
    pub frosted: bool,
    /// When `true`, spans flush edge-to-edge along the bottom; when `false` (default), floats
    /// cleanly with rounded corners on all four sides and balanced viewport margin.
    pub edge_to_edge: bool,
    /// Sheet content children.
    pub children: C,
    /// Style modifier.
    pub modifier: Modifier,
}

impl BottomSheet<()> {
    /// Creates a new bottom sheet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            title: None,
            open: false,
            frosted: true,
            edge_to_edge: false,
            children: (),
            modifier: Modifier::new(),
        }
    }
}

impl Default for BottomSheet<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: WidgetTuple> BottomSheet<C> {
    /// Sets sheet title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets initial open state.
    #[must_use]
    pub const fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Toggles frosted glass material.
    #[must_use]
    pub const fn frosted(mut self, frosted: bool) -> Self {
        self.frosted = frosted;
        self
    }

    /// Configures flush edge-to-edge docking (`true`) vs floating inset card (`false`, default).
    #[must_use]
    pub const fn edge_to_edge(mut self, edge_to_edge: bool) -> Self {
        self.edge_to_edge = edge_to_edge;
        self
    }

    /// Sets content children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> BottomSheet<C2> {
        BottomSheet {
            title: self.title,
            open: self.open,
            frosted: self.frosted,
            edge_to_edge: self.edge_to_edge,
            children,
            modifier: self.modifier,
        }
    }
}

impl<C: WidgetTuple> HasModifier for BottomSheet<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for BottomSheet<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let contoured = self.modifier.has_non_rect_contour();
        #[cfg(feature = "glass")]
        let has_skin = self.modifier.skin_spec().is_some();
        #[cfg(feature = "glass")]
        let eff_contour = self.modifier.effective_contour();
        let inset = if self.edge_to_edge {
            0.0
        } else {
            BOTTOM_SHEET_INSET_PX
        };
        let corners = if self.edge_to_edge {
            vut_core::CornerEdges::Top
        } else {
            vut_core::CornerEdges::All
        };
        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(inset),
                right: Val::Px(inset),
                bottom: Val::Px(inset),
                flex_direction: FlexDirection::Column,
                padding: UiRect {
                    left: Val::Px(18.0),
                    right: Val::Px(18.0),
                    top: Val::Px(10.0),
                    bottom: Val::Px(16.0),
                },
                row_gap: Val::Px(10.0),
                display: if self.open {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            ZIndex(crate::portal::Z_MODAL),
            BottomSheetState { open: self.open },
            Presence::slide(self.open, Vec2::new(0.0, 220.0)),
            SwipeDismissible::bottom_sheet(220.0),
            if contoured {
                ThemedStyle {
                    force_borderless: true,
                    ..default()
                }
            } else {
                ThemedStyle {
                    surface: Some(if self.frosted {
                        SurfaceRole::Glass
                    } else {
                        SurfaceRole::ContainerHigh
                    }),
                    border: Some(if self.frosted {
                        BorderRole::SpecularRim
                    } else {
                        BorderRole::OutlineSubtle
                    }),
                    radius: Some(RadiusRole::Xl),
                    corner_edges: corners,
                    elevation: Some(4),
                    ..default()
                }
            },
            A11yNode::new(A11yRole::Dialog)
                .label(self.title.clone().unwrap_or_else(|| String::from("Sheet")))
                .modal(true),
        ));
        self.modifier.apply(&mut cmd);
        #[cfg(feature = "glass")]
        if self.frosted && !has_skin {
            let mut glass = crate::surfaces::GlassSurface::frosted(4);
            glass.contour = eff_contour.filter(|c| !matches!(c, vut_core::ShapeContour::Rect));
            if let Some(c) = glass.contour {
                cmd.remove::<crate::surfaces::ContourSurface>();
                cmd.insert(crate::surfaces::ContourHitMask::new(c));
            }
            cmd.insert(glass);
        }
        cmd.with_children(|p| {
            // Compact centered drag handle pill
            p.spawn((
                Node {
                    width: Val::Px(36.0),
                    height: Val::Px(4.0),
                    align_self: AlignSelf::Center,
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::SurfaceBright),
                    radius: Some(RadiusRole::Full),
                    ..default()
                },
                Pickable::IGNORE,
            ));
            if let Some(title) = self.title {
                p.spawn((
                    Text::new(title),
                    ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                ));
            }
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Edge from which a [`Drawer`] slides in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawerSide {
    /// Inline start (left in LTR).
    #[default]
    Start,
    /// Inline end (right in LTR).
    End,
}

/// State component for [`Drawer`].
#[derive(Component, Debug, Clone, Copy)]
pub struct DrawerState {
    /// Whether the drawer is open.
    pub open: bool,
    /// Docking side.
    pub side: DrawerSide,
}

/// Slide-over side navigation or inspector drawer with [`Presence`] slide and frosted glass.
#[derive(Debug)]
pub struct Drawer<C: WidgetTuple = ()> {
    /// Docking side.
    pub side: DrawerSide,
    /// Width in logical px.
    pub width_px: f32,
    /// Initial visibility.
    pub open: bool,
    /// Children.
    pub children: C,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Drawer<()> {
    /// Creates a slide-over drawer.
    #[must_use]
    pub const fn new(side: DrawerSide) -> Self {
        Self {
            side,
            width_px: 300.0,
            open: false,
            children: (),
            modifier: Modifier::new(),
        }
    }
}

impl<C: WidgetTuple> Drawer<C> {
    /// Sets drawer width in logical px.
    #[must_use]
    pub const fn width_px(mut self, px: f32) -> Self {
        self.width_px = px;
        self
    }

    /// Sets initial open state.
    #[must_use]
    pub const fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Attaches child content.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Drawer<C2> {
        Drawer {
            side: self.side,
            width_px: self.width_px,
            open: self.open,
            children,
            modifier: self.modifier,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Drawer<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Drawer<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let contoured = self.modifier.has_non_rect_contour();
        #[cfg(feature = "glass")]
        let has_skin = self.modifier.skin_spec().is_some();
        #[cfg(feature = "glass")]
        let eff_contour = self.modifier.effective_contour();
        let mut node = Node {
            position_type: PositionType::Absolute,
            top: Val::Px(0.0),
            bottom: Val::Px(0.0),
            width: Val::Px(self.width_px),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Rem(1.0)),
            row_gap: Val::Rem(0.6),
            display: if self.open {
                Display::Flex
            } else {
                Display::None
            },
            ..default()
        };
        let hidden_x = match self.side {
            DrawerSide::Start => {
                node.left = Val::Px(0.0);
                -self.width_px
            }
            DrawerSide::End => {
                node.right = Val::Px(0.0);
                self.width_px
            }
        };
        let mut cmd = parent.spawn((
            node,
            ZIndex(crate::portal::Z_MODAL),
            DrawerState {
                open: self.open,
                side: self.side,
            },
            Presence::slide(self.open, Vec2::new(hidden_x, 0.0)),
            SwipeDismissible::horizontal(self.width_px),
            if contoured {
                ThemedStyle {
                    force_borderless: true,
                    ..default()
                }
            } else {
                ThemedStyle {
                    corner_edges: match self.side {
                        DrawerSide::Start => vut_core::CornerEdges::Right,
                        DrawerSide::End => vut_core::CornerEdges::Left,
                    },
                    ..ThemedStyle::glass(4)
                }
            },
            A11yNode::new(A11yRole::Navigation).label("Drawer"),
        ));
        self.modifier.apply(&mut cmd);
        #[cfg(feature = "glass")]
        if !has_skin {
            let mut glass = crate::surfaces::GlassSurface::frosted(4);
            glass.contour = eff_contour.filter(|c| !matches!(c, vut_core::ShapeContour::Rect));
            if let Some(c) = glass.contour {
                cmd.remove::<crate::surfaces::ContourSurface>();
                cmd.insert(crate::surfaces::ContourHitMask::new(c));
            }
            cmd.insert(glass);
        }
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Destination entry for [`NavigationBar`] and [`NavigationRail`].
#[derive(Debug, Clone)]
pub struct NavItem {
    /// Optional strongly-typed analytical SDF vector glyph (preferred).
    pub vector_icon: Option<vut_core::IconGlyph>,
    /// Fallback short icon text string when `vector_icon` is `None`.
    pub icon: String,
    /// Human-readable destination label.
    pub label: String,
}

impl NavItem {
    /// Creates a navigation destination entry (automatically upgrading common single-letter codes
    /// such as `"H"`, `"G"`, `"S"`, `"L"`, `"?"` to crisp analytical SDF vector icons).
    #[must_use]
    pub fn new(icon: impl Into<String>, label: impl Into<String>) -> Self {
        let icon_str = icon.into();
        let auto_glyph = match icon_str.trim() {
            "H" | "home" => Some(vut_core::IconGlyph::Home),
            "G" | "C" | "T" | "grid" | "gallery" => Some(vut_core::IconGlyph::Grid),
            "S" | "settings" | "sliders" => Some(vut_core::IconGlyph::Sliders),
            "L" | "M" | "layers" | "map" => Some(vut_core::IconGlyph::Layers),
            "?" | "E" | "search" | "explore" => Some(vut_core::IconGlyph::Search),
            "+" | "add" => Some(vut_core::IconGlyph::Plus),
            "sun" => Some(vut_core::IconGlyph::Sun),
            "moon" => Some(vut_core::IconGlyph::Moon),
            _ => None,
        };
        Self {
            vector_icon: auto_glyph,
            icon: icon_str,
            label: label.into(),
        }
    }

    /// Creates a navigation destination entry with an explicit resolution-independent [`vut_core::IconGlyph`].
    #[must_use]
    pub fn vector(glyph: vut_core::IconGlyph, label: impl Into<String>) -> Self {
        Self {
            vector_icon: Some(glyph),
            icon: String::new(),
            label: label.into(),
        }
    }
}

/// Active destination state shared by [`NavigationBar`] and [`NavigationRail`].
#[derive(Component, Debug, Clone, Copy)]
pub struct NavigationState {
    /// Active destination index.
    pub active: usize,
    /// Optional bound `Signal<usize>`.
    pub bind: Option<Entity>,
}

/// Message emitted when a user taps or activates the already-selected destination of a
/// [`NavigationBar`] or [`NavigationRail`] (used by multi-tab [`Navigator`](crate::Navigator)s to pop to root).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationItemReselected {
    /// Owning [`NavigationBar`] or [`NavigationRail`] entity.
    pub owner: Entity,
    /// Reselected active destination index.
    pub index: usize,
    /// Bound `Signal<usize>` entity, if configured.
    pub bind: Option<Entity>,
}

/// Mobile thumb-zone bottom navigation bar (monochrome inactive icons, accented active item).
#[derive(Debug)]
pub struct NavigationBar {
    /// Navigation destinations.
    pub items: Vec<NavItem>,
    /// Initial selected index.
    pub active: usize,
    /// Optional `Signal<usize>`.
    pub bind: Option<Entity>,
    /// Edge-to-edge docked bar (`true` = square `0 px` flush corners, `false` = floating rounded).
    pub flush: bool,
    /// Enable frosted glass surface (`false` = flat solid native OS tab bar).
    pub frosted: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl NavigationBar {
    /// Creates a bottom navigation bar from `items`.
    #[must_use]
    pub const fn new(items: Vec<NavItem>) -> Self {
        Self {
            items,
            active: 0,
            bind: None,
            flush: false,
            frosted: true,
            modifier: Modifier::new(),
        }
    }

    /// Sets initial active destination.
    #[must_use]
    pub const fn active(mut self, idx: usize) -> Self {
        self.active = idx;
        self
    }

    /// Binds to a `Signal<usize>`.
    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }

    /// Docks edge-to-edge with crisp square corners (`CornerEdges::None`) and optional flat surface.
    #[must_use]
    pub const fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    /// Toggles frosted glass (`true`) vs. flat solid native surface (`false`).
    #[must_use]
    pub const fn frosted(mut self, frosted: bool) -> Self {
        self.frosted = frosted;
        self
    }
}

impl HasModifier for NavigationBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for NavigationBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        spawn_nav_container(
            parent,
            NavContainerSpec {
                layout: NavItemLayout::BottomBar,
                items: self.items,
                active: self.active,
                bind: self.bind,
                flush: self.flush,
                frosted: self.frosted,
                modifier: &self.modifier,
            },
        )
    }
}

/// Tablet & desktop vertical navigation rail (compact icon+label rail or expanded desktop sidebar).
#[derive(Debug)]
pub struct NavigationRail {
    /// Navigation destinations.
    pub items: Vec<NavItem>,
    /// Initial selected index.
    pub active: usize,
    /// Optional `Signal<usize>`.
    pub bind: Option<Entity>,
    /// When `true`, omits outer floating margin/radius for docked adaptive scaffolds.
    pub flush: bool,
    /// When `true`, backs the rail with a frosted glass surface; when `false`, clean tonal surface.
    pub frosted: bool,
    /// When `true`, renders crisp horizontal `[icon  Label]` desktop sidebar rows.
    pub expanded: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl NavigationRail {
    /// Creates a vertical navigation rail from `items`.
    #[must_use]
    pub const fn new(items: Vec<NavItem>) -> Self {
        Self {
            items,
            active: 0,
            bind: None,
            flush: false,
            frosted: true,
            expanded: false,
            modifier: Modifier::new(),
        }
    }

    /// Sets initial active destination.
    #[must_use]
    pub const fn active(mut self, idx: usize) -> Self {
        self.active = idx;
        self
    }

    /// Binds to a `Signal<usize>`.
    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }

    /// Enables or disables edge-to-edge flush rail geometry (no floating corner radius).
    #[must_use]
    pub const fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    /// Enables or disables frosted glass backing on the rail.
    #[must_use]
    pub const fn frosted(mut self, frosted: bool) -> Self {
        self.frosted = frosted;
        self
    }

    /// Switches between compact icon-over-label rail (`false`) and horizontal desktop sidebar rows (`true`).
    #[must_use]
    pub const fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }
}

impl HasModifier for NavigationRail {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for NavigationRail {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        spawn_nav_container(
            parent,
            NavContainerSpec {
                layout: if self.expanded {
                    NavItemLayout::ExpandedSidebar
                } else {
                    NavItemLayout::CompactRail
                },
                items: self.items,
                active: self.active,
                bind: self.bind,
                flush: self.flush,
                frosted: self.frosted,
                modifier: &self.modifier,
            },
        )
    }
}

/// Marker linking a [`NavigationBar`] / [`NavigationRail`] item button to its owner.
#[derive(Component, Debug, Clone, Copy)]
pub struct NavItemButtonMarker {
    /// Owning navigation container entity.
    pub owner: Entity,
    /// Item index.
    pub index: usize,
}

/// Marker linking a navigation item's icon/label text to its owner.
#[derive(Component, Debug, Clone, Copy)]
pub struct NavItemLabelMarker {
    /// Owning navigation container entity.
    pub owner: Entity,
    /// Item index.
    pub index: usize,
}

/// Syncs [`NavigationBar`] and [`NavigationRail`] GPU gliding pills, inks, and `AccessKit` state.
pub fn sync_navigation_visuals(
    changed: Query<'_, '_, Entity, Changed<NavigationState>>,
    states: Query<'_, '_, &NavigationState>,
    mut indicators: Query<'_, '_, &mut SlidingIndicator>,
    mut buttons: Query<'_, '_, (&NavItemButtonMarker, &mut ThemedStyle, &mut A11yNode)>,
    mut labels: Query<
        '_,
        '_,
        (&NavItemLabelMarker, &mut ThemedStyle),
        Without<NavItemButtonMarker>,
    >,
    mut icons: Query<'_, '_, (&NavItemLabelMarker, &mut crate::surfaces::VutIconSurface)>,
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
    for (marker, mut style, mut a11y) in &mut buttons {
        if changed.contains(marker.owner)
            && let Ok(st) = states.get(marker.owner)
        {
            let active = marker.index == st.active;
            if style.as_ref().interactive_state_layer == active {
                style.interactive_state_layer = !active;
            }
            if a11y.as_ref().is_selected != active {
                a11y.is_selected = active;
            }
        }
    }
    for (marker, mut style) in &mut labels {
        if changed.contains(marker.owner)
            && let Ok(st) = states.get(marker.owner)
        {
            let next_ink = Some(if marker.index == st.active {
                InkRole::OnPrimarySoft
            } else {
                InkRole::OnSurfaceMuted
            });
            if style.as_ref().ink != next_ink {
                style.ink = next_ink;
            }
        }
    }
    for (marker, mut icon) in &mut icons {
        if changed.contains(marker.owner)
            && let Ok(st) = states.get(marker.owner)
        {
            let next_ink = if marker.index == st.active {
                InkRole::OnPrimarySoft
            } else {
                InkRole::OnSurfaceMuted
            };
            if icon.as_ref().ink != next_ink {
                icon.ink = next_ink;
            }
        }
    }
}

type DrawerOpenSyncQuery<'w, 's> = Query<
    'w,
    's,
    (&'static DrawerState, &'static mut Presence),
    (Changed<DrawerState>, Without<BottomSheetState>),
>;

/// Synchronizes [`BottomSheetState::open`] and [`DrawerState::open`] into [`Presence::visible`].
pub fn sync_sheet_and_drawer_open_state(
    mut sheets: Query<'_, '_, (&BottomSheetState, &mut Presence), Changed<BottomSheetState>>,
    mut drawers: DrawerOpenSyncQuery<'_, '_>,
) {
    for (st, mut pres) in &mut sheets {
        if pres.as_ref().visible != st.open {
            pres.visible = st.open;
        }
    }
    for (st, mut pres) in &mut drawers {
        if pres.as_ref().visible != st.open {
            pres.visible = st.open;
        }
    }
}

fn select_nav_item(
    owner: Entity,
    idx: usize,
    q: &mut Query<'_, '_, &mut NavigationState>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(mut st) = q.get_mut(owner) {
        if st.active == idx {
            let bind = st.bind;
            commands.write_message(NavigationItemReselected {
                owner,
                index: idx,
                bind,
            });
        } else {
            st.active = idx;
            if let Some(sig) = st.bind {
                commands.set_signal(sig, idx);
            }
        }
    }
}

/// Width (`dp`) of the gliding stadium icon capsule on [`NavigationBar`].
pub(in crate::widgets::modern) const NAV_BAR_PILL_W_DP: f32 = 56.0;
/// Height (`dp`) of the gliding stadium icon capsule on [`NavigationBar`].
pub(in crate::widgets::modern) const NAV_BAR_PILL_H_DP: f32 = 30.0;
/// Width (`dp`) of the gliding stadium icon capsule on compact [`NavigationRail`].
pub(in crate::widgets::modern) const NAV_RAIL_PILL_W_DP: f32 = 50.0;
/// Height (`dp`) of the gliding stadium icon capsule on compact [`NavigationRail`].
pub(in crate::widgets::modern) const NAV_RAIL_PILL_H_DP: f32 = 28.0;
/// Vertical top inset (`dp`) of the stadium icon capsule inside a stacked nav item.
pub(in crate::widgets::modern) const NAV_ICON_PILL_TOP_DP: f32 = 2.0;
/// Base bottom padding (`dp`) on [`NavigationBar`] (before optional OS gesture safe-area inset).
pub(in crate::widgets::modern) const NAV_BAR_BASE_PAD_BOTTOM_DP: f32 = 8.0;

/// Marker on each item's fixed-height icon cradle inside [`NavigationBar`] / [`NavigationRail`].
#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::modern) struct NavItemIconSlotMarker {
    /// Owning navigation container entity.
    pub owner: Entity,
}

fn spawn_nav_item(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    idx: usize,
    count: usize,
    is_active: bool,
    layout: NavItemLayout,
    item: NavItem,
) {
    let ink = if is_active {
        InkRole::OnPrimarySoft
    } else {
        InkRole::OnSurfaceMuted
    };
    let label_marker = NavItemLabelMarker { owner, index: idx };
    let node = match layout {
        NavItemLayout::BottomBar => Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(56.0),
            min_height: Val::Px(50.0),
            padding: UiRect::vertical(Val::Px(NAV_ICON_PILL_TOP_DP)),
            row_gap: Val::Px(3.0),
            ..default()
        },
        NavItemLayout::CompactRail => Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            width: Val::Percent(100.0),
            min_width: Val::Px(54.0),
            min_height: Val::Px(48.0),
            padding: UiRect::vertical(Val::Px(NAV_ICON_PILL_TOP_DP)),
            row_gap: Val::Px(3.0),
            ..default()
        },
        NavItemLayout::ExpandedSidebar => Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::FlexStart,
            width: Val::Percent(100.0),
            min_height: Val::Px(38.0),
            padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
            column_gap: Val::Px(10.0),
            ..default()
        },
    };
    let cradle_h = match layout {
        NavItemLayout::BottomBar => NAV_BAR_PILL_H_DP,
        NavItemLayout::CompactRail => NAV_RAIL_PILL_H_DP,
        NavItemLayout::ExpandedSidebar => 22.0,
    };
    let cradle_w = match layout {
        NavItemLayout::BottomBar => NAV_BAR_PILL_W_DP,
        NavItemLayout::CompactRail => NAV_RAIL_PILL_W_DP,
        NavItemLayout::ExpandedSidebar => 22.0,
    };
    let label_role = match layout {
        NavItemLayout::ExpandedSidebar => TextRole::Label,
        NavItemLayout::BottomBar | NavItemLayout::CompactRail => TextRole::Caption,
    };

    p.spawn((
        node,
        ZIndex(1),
        NavItemButtonMarker { owner, index: idx },
        SlidingIndicatorItem { owner, index: idx },
        UiTransform::IDENTITY,
        InteractionSpring::subtle(),
        Button,
        Interaction::None,
        TouchTargetMinimum {
            pointer_min: Vec2::new(54.0, 38.0),
            touch_min: Vec2::new(56.0, 48.0),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::Transparent),
            radius: Some(RadiusRole::Full),
            interactive_state_layer: !is_active,
            force_borderless: true,
            ..default()
        },
        A11yNode::new(A11yRole::Button)
            .label(item.label.clone())
            .selected(is_active)
            .set_position(idx + 1, count),
        next_auto_tab_index(),
    ))
    .with_children(|btn| {
        // Dedicated centered icon cradle guaranteeing exact 1:1 geometric registration with the
        // gliding stadium `SlidingIndicatorKind::IconPill` behind it.
        btn.spawn((
            Node {
                width: Val::Px(cradle_w),
                height: Val::Px(cradle_h),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            NavItemIconSlotMarker { owner },
            Pickable::IGNORE,
        ))
        .with_children(|slot| {
            if let Some(glyph) = item.vector_icon {
                slot.spawn((
                    Node {
                        width: Val::Px(18.0),
                        height: Val::Px(18.0),
                        ..default()
                    },
                    label_marker,
                    crate::surfaces::VutIconSurface {
                        glyph: Some(glyph),
                        ink,
                        color_override: None,
                        stroke: 0.125,
                        mirror_in_rtl: true,
                        opacity: 1.0,
                    },
                    Pickable::IGNORE,
                ));
            } else {
                slot.spawn((
                    Text::new(item.icon),
                    TextLayout::no_wrap(),
                    label_marker,
                    ThemedStyle::text(TextRole::Label, ink),
                    Pickable::IGNORE,
                ));
            }
        });
        btn.spawn((
            Text::new(item.label),
            TextLayout::no_wrap(),
            label_marker,
            ThemedStyle::text(label_role, ink),
            Pickable::IGNORE,
        ));
    })
    .observe(
        move |trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut q: Query<'_, '_, &mut NavigationState>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            select_nav_item(owner, idx, &mut q, &mut commands);
        },
    )
    .observe(
        move |_: On<'_, '_, FocusActivate>,
              mut q: Query<'_, '_, &mut NavigationState>,
              mut commands: Commands<'_, '_>| {
            select_nav_item(owner, idx, &mut q, &mut commands);
        },
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavItemLayout {
    BottomBar,
    CompactRail,
    ExpandedSidebar,
}

struct NavContainerSpec<'a> {
    layout: NavItemLayout,
    items: Vec<NavItem>,
    active: usize,
    bind: Option<Entity>,
    flush: bool,
    frosted: bool,
    modifier: &'a Modifier,
}

fn spawn_nav_indicator(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    initial_active: usize,
    layout: NavItemLayout,
) {
    let indicator = match layout {
        NavItemLayout::BottomBar => SlidingIndicator::icon_pill(
            owner,
            initial_active,
            NAV_BAR_PILL_W_DP,
            NAV_BAR_PILL_H_DP,
            NAV_ICON_PILL_TOP_DP,
        ),
        NavItemLayout::CompactRail => SlidingIndicator::icon_pill(
            owner,
            initial_active,
            NAV_RAIL_PILL_W_DP,
            NAV_RAIL_PILL_H_DP,
            NAV_ICON_PILL_TOP_DP,
        ),
        NavItemLayout::ExpandedSidebar => SlidingIndicator::pill(owner, initial_active),
    };
    let (init_w, init_h) = match layout {
        NavItemLayout::BottomBar => (NAV_BAR_PILL_W_DP, NAV_BAR_PILL_H_DP),
        NavItemLayout::CompactRail => (NAV_RAIL_PILL_W_DP, NAV_RAIL_PILL_H_DP),
        NavItemLayout::ExpandedSidebar => (
            crate::animations::SLIDING_INDICATOR_REF_PX,
            crate::animations::SLIDING_INDICATOR_REF_PX,
        ),
    };
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(init_w),
            height: Val::Px(init_h),
            ..default()
        },
        ZIndex(0),
        Visibility::Hidden,
        UiTransform::IDENTITY,
        indicator,
        ThemedStyle {
            surface: Some(SurfaceRole::PrimarySoft),
            radius: Some(RadiusRole::Full),
            force_borderless: true,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

fn spawn_nav_container(
    parent: &mut ChildSpawnerCommands<'_>,
    spec: NavContainerSpec<'_>,
) -> Entity {
    let is_row = matches!(spec.layout, NavItemLayout::BottomBar);
    let corner_edges = if spec.flush {
        vut_core::CornerEdges::None
    } else {
        vut_core::CornerEdges::All
    };
    let styled = if spec.frosted {
        ThemedStyle {
            corner_edges,
            ..ThemedStyle::glass(2)
        }
    } else {
        // Subtle warm borderless tonal step separates docked navigation bars & rails naturally
        // from page content with zero harsh border boxes.
        ThemedStyle {
            surface: Some(SurfaceRole::ContainerLow),
            radius: Some(RadiusRole::Xl),
            corner_edges,
            force_borderless: true,
            ..default()
        }
    };
    let padding = if is_row {
        UiRect::new(
            Val::Px(8.0),
            Val::Px(8.0),
            Val::Px(7.0),
            Val::Px(NAV_BAR_BASE_PAD_BOTTOM_DP),
        )
    } else if matches!(spec.layout, NavItemLayout::ExpandedSidebar) {
        UiRect::axes(Val::Px(10.0), Val::Px(12.0))
    } else {
        UiRect::axes(Val::Px(6.0), Val::Px(12.0))
    };
    let mut cmd = parent.spawn((
        Node {
            position_type: PositionType::Relative,
            flex_direction: if is_row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            justify_content: if is_row {
                JustifyContent::SpaceEvenly
            } else {
                JustifyContent::FlexStart
            },
            align_items: if matches!(spec.layout, NavItemLayout::ExpandedSidebar) {
                AlignItems::Stretch
            } else {
                AlignItems::Center
            },
            width: match spec.layout {
                NavItemLayout::BottomBar => Val::Percent(100.0),
                NavItemLayout::CompactRail => Val::Px(78.0),
                NavItemLayout::ExpandedSidebar => Val::Px(160.0),
            },
            padding,
            row_gap: Val::Px(if matches!(spec.layout, NavItemLayout::ExpandedSidebar) {
                4.0
            } else {
                8.0
            }),
            column_gap: Val::Px(4.0),
            ..default()
        },
        NavigationState {
            active: spec.active,
            bind: spec.bind,
        },
        styled,
        A11yNode::new(A11yRole::Navigation).label("Primary Navigation"),
    ));
    #[cfg(feature = "glass")]
    if spec.frosted {
        cmd.insert(crate::surfaces::GlassSurface::frosted(2));
    }
    spec.modifier.apply(&mut cmd);
    let owner = cmd.id();

    let count = spec.items.len();
    let initial_active = spec.active.min(count.saturating_sub(1));
    cmd.with_children(|p| {
        if count > 0 {
            spawn_nav_indicator(p, owner, initial_active, spec.layout);
        }
        for (idx, item) in spec.items.into_iter().enumerate() {
            spawn_nav_item(
                p,
                owner,
                idx,
                count,
                idx == initial_active,
                spec.layout,
                item,
            );
        }
    });

    if let Some(sig) = spec.bind {
        parent.commands().queue(move |world: &mut World| {
            let maybe_val = world
                .get::<crate::signals::Signal<usize>>(sig)
                .map(|s| s.value);
            if let Some(val) = maybe_val
                && val < count
                && let Some(mut st) = world.get_mut::<NavigationState>(owner)
                && st.as_ref().active != val
            {
                st.active = val;
            }
        });
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            sig,
            owner,
            move |trigger: On<'_, '_, crate::signals::OnChange<usize>>,
                  mut states: Query<'_, '_, &mut NavigationState>| {
                if let Ok(mut st) = states.get_mut(owner)
                    && trigger.new_value < count
                    && st.as_ref().active != trigger.new_value
                {
                    st.active = trigger.new_value;
                }
            },
        );
    }

    owner
}
