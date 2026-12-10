//! Adaptive Master–Detail [`SplitNavigator`] for responsive mobile and desktop layouts.
//!
//! Collapses seamlessly between a single lazy stack on narrow viewports (`SplitLayoutMode::Stacked`)
//! and a resizable two-pane `[Master | Detail]` layout on wide viewports (`SplitLayoutMode::SideBySide`).

mod reconcile;

use alloc::{string::String, sync::Arc};
use core::sync::atomic::{AtomicU8, Ordering};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerDrag;
pub(crate) use reconcile::sync_split_navigator_breakpoints;
use reconcile::{
    reconcile_split_mode, refresh_side_by_side_master_on_tab_switch, spawn_master_slot_child,
};
use vut_core::{
    DEFAULT_SPLIT_BREAKPOINT_PX, MultiTabStacks, NavigationActionKind, PageTransitionSpec,
    RouteCodec, RouteStack, SavedRouteMetadata, SplitBreakpointState, SplitLayoutMode,
    TextDirection,
};

use super::{
    NavRoute, Navigated, NavigatorBuilder, NavigatorConfig, NavigatorState, RouteContext, Screen,
    SharedRouteBuilder, SharedRouteEncoder, decode_persisted_stack_or_root,
    decode_persisted_tabs_or_roots, spawn_settled_route_slot, systems,
};
use crate::{
    bounds::CachedLogicalBounds,
    environment::VutEnvironment,
    persistence::{SaveRouteState, VutState},
    responsive::TextDirectionRes,
    style::{HasModifier, Modifier},
    theme::{BorderRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const DEFAULT_MASTER_WIDTH_PX: f32 = 300.0;
const MIN_MASTER_WIDTH_PX: f32 = 160.0;
const DEFAULT_MAX_MASTER_WIDTH_PX: f32 = 540.0;
const MIN_DETAIL_PANE_WIDTH_PX: f32 = 200.0;
const RESIZE_HANDLE_WIDTH_PX: f32 = 6.0;
const RESIZE_HANDLE_Z_INDEX: i32 = 25;
const MODE_STACKED_U8: u8 = 0;
const MODE_SIDE_BY_SIDE_U8: u8 = 1;

const fn mode_to_u8(mode: SplitLayoutMode) -> u8 {
    match mode {
        SplitLayoutMode::Stacked => MODE_STACKED_U8,
        SplitLayoutMode::SideBySide => MODE_SIDE_BY_SIDE_U8,
    }
}

const fn u8_to_mode(raw: u8) -> SplitLayoutMode {
    if raw == MODE_SIDE_BY_SIDE_U8 {
        SplitLayoutMode::SideBySide
    } else {
        SplitLayoutMode::Stacked
    }
}

const fn min_swipe_depth_for_mode(mode: SplitLayoutMode) -> usize {
    match mode {
        SplitLayoutMode::Stacked => 1,
        SplitLayoutMode::SideBySide => 2,
    }
}

pub(crate) type SharedMasterBuilder = Arc<dyn Fn(RouteContext) -> Screen + Send + Sync>;

#[derive(Component, Clone)]
pub(crate) struct SplitNavigatorBuilders<R: NavRoute> {
    pub(crate) master: SharedMasterBuilder,
    pub(crate) detail: SharedRouteBuilder<R>,
    pub(crate) env: VutEnvironment,
    pub(crate) mode_flag: Arc<AtomicU8>,
}

impl<R: NavRoute> core::fmt::Debug for SplitNavigatorBuilders<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SplitNavigatorBuilders")
            .finish_non_exhaustive()
    }
}

/// Interactive drag handle on the inline-end edge of the [`SplitNavigator`] Master column.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitMasterResizeHandle {
    /// Owning [`SplitNavigator`] entity.
    pub navigator: Entity,
}

/// Runtime state component attached to every [`SplitNavigator`] entity.
#[derive(Component, Debug, Clone)]
pub struct SplitNavigatorHost {
    /// Hysteresis-stabilized width breakpoint state (`Stacked` vs `SideBySide`).
    pub breakpoint: SplitBreakpointState,
    /// Current width of the inline-start Master column in `SideBySide` mode (`logical px`).
    pub master_width_px: f32,
    /// Minimum draggable Master column width (`logical px`).
    pub min_master_width_px: f32,
    /// Maximum draggable Master column width (`logical px`).
    pub max_master_width_px: f32,
    /// Whether dragging [`SplitMasterResizeHandle`] adjusts `master_width_px`.
    pub resizable_master: bool,
    /// Persistent flex child holding the Master column (`Display::None` when `Stacked`).
    pub master_pane: Entity,
    /// Mounted Master screen entity (`Some` strictly in `SideBySide` mode; despawned in `Stacked`).
    pub master_slot: Option<Entity>,
    /// Zero-based tab index currently represented by `master_slot` in `SideBySide` mode.
    pub mounted_master_tab: usize,
    /// Per-tab Master pane scroll/focus metadata (`SideBySide` mode), isolated from `root_entry().saved`.
    pub master_saved_by_tab: Vec<SavedRouteMetadata>,
    /// Persistent flex child hosting active/exiting [`RouteSlot`](super::RouteSlot)s.
    pub detail_pane: Entity,
}

/// Entity event emitted on a [`SplitNavigator`] whenever live container resizing switches
/// between [`SplitLayoutMode::Stacked`] and [`SplitLayoutMode::SideBySide`].
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitModeChanged {
    /// [`SplitNavigator`] entity whose layout mode changed.
    #[event_target]
    pub navigator: Entity,
    /// Newly active [`SplitLayoutMode`].
    pub mode: SplitLayoutMode,
}

#[derive(EntityEvent, Debug, Clone, Copy)]
pub(crate) struct SplitModeReconcile {
    #[event_target]
    pub(crate) navigator: Entity,
    pub(crate) next_mode: SplitLayoutMode,
}

/// Adaptive Master–Detail navigator widget sharing single-stack or multi-tab [`RouteStack`]s
/// across mobile and desktop viewports.
///
/// - **Narrow (`< breakpoint_px`, `SplitLayoutMode::Stacked`)**: behaves as a single-pane lazy
///   [`Navigator`](super::Navigator) — pushing a detail route animates over and **despawns** the Master list.
/// - **Wide (`>= breakpoint_px`, `SplitLayoutMode::SideBySide`)**: mounts `master_builder` in an
///   inline-start column alongside `detail_builder` in the inline-end detail pane.
pub struct SplitNavigator<
    R: NavRoute,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> {
    tabs: MultiTabStacks<R>,
    master_builder: FM,
    detail_builder: FD,
    breakpoint_px: f32,
    master_width_px: f32,
    min_master_width_px: f32,
    max_master_width_px: f32,
    resizable_master: bool,
    initial_mode_hint: Option<SplitLayoutMode>,
    /// Shared behavioral & signal-binding configuration.
    pub config: NavigatorConfig,
    transition_resolver: Option<super::SharedTransitionResolver<R>>,
    persist: Option<(String, SharedRouteEncoder<R>)>,
    /// Container layout & style modifier.
    pub modifier: Modifier,
}

impl<
    R: NavRoute,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> core::fmt::Debug for SplitNavigator<R, FM, FD>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SplitNavigator")
            .field("tabs", &self.tabs)
            .field("breakpoint_px", &self.breakpoint_px)
            .field("master_width_px", &self.master_width_px)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl<
    R: NavRoute,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> SplitNavigator<R, FM, FD>
{
    /// Creates an adaptive Master–Detail navigator anchored at `root_route`.
    #[must_use]
    pub const fn new(root_route: R, master_builder: FM, detail_builder: FD) -> Self {
        Self::from_multi_tabs(
            MultiTabStacks::single(RouteStack::new(root_route)),
            master_builder,
            detail_builder,
        )
    }

    /// Hydrates a [`SplitNavigator`] from an existing [`RouteStack`] (e.g. from a deep link).
    #[must_use]
    pub const fn from_stack(stack: RouteStack<R>, master_builder: FM, detail_builder: FD) -> Self {
        Self::from_multi_tabs(
            MultiTabStacks::single(stack),
            master_builder,
            detail_builder,
        )
    }

    /// Creates a multi-tab adaptive Master–Detail navigator with an independent [`RouteStack`] per tab.
    #[must_use]
    pub fn with_tabs(
        primary_root: R,
        extra_roots: impl IntoIterator<Item = R>,
        master_builder: FM,
        detail_builder: FD,
    ) -> Self {
        Self::from_multi_tabs(
            MultiTabStacks::new(primary_root, extra_roots),
            master_builder,
            detail_builder,
        )
    }

    const fn from_multi_tabs(
        tabs: MultiTabStacks<R>,
        master_builder: FM,
        detail_builder: FD,
    ) -> Self {
        Self {
            tabs,
            master_builder,
            detail_builder,
            breakpoint_px: DEFAULT_SPLIT_BREAKPOINT_PX,
            master_width_px: DEFAULT_MASTER_WIDTH_PX,
            min_master_width_px: MIN_MASTER_WIDTH_PX,
            max_master_width_px: DEFAULT_MAX_MASTER_WIDTH_PX,
            resizable_master: true,
            initial_mode_hint: None,
            config: NavigatorConfig::new(),
            transition_resolver: None,
            persist: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets the logical container width (`px`) at which layout expands to `SideBySide` (`720 px` default).
    #[must_use]
    pub const fn breakpoint_px(mut self, px: f32) -> Self {
        self.breakpoint_px = px;
        self
    }

    /// Sets the initial Master column width (`px`) in `SideBySide` mode (`300 px` default).
    #[must_use]
    pub const fn master_width_px(mut self, px: f32) -> Self {
        self.master_width_px = if px.is_finite() && px >= MIN_MASTER_WIDTH_PX {
            px
        } else {
            MIN_MASTER_WIDTH_PX
        };
        self
    }

    /// Enables or disables interactive Master column drag-resizing (`true` by default).
    #[must_use]
    pub const fn resizable_master(mut self, enabled: bool) -> Self {
        self.resizable_master = enabled;
        self
    }

    /// Sets `[min_px, max_px]` clamp bounds for dragging [`SplitMasterResizeHandle`].
    #[must_use]
    pub const fn master_width_bounds(mut self, min_px: f32, max_px: f32) -> Self {
        let clean_min = if min_px.is_finite() && min_px >= MIN_MASTER_WIDTH_PX {
            min_px
        } else {
            MIN_MASTER_WIDTH_PX
        };
        let clean_max = if max_px.is_finite() && max_px >= clean_min {
            max_px
        } else {
            clean_min
        };
        self.min_master_width_px = clean_min;
        self.max_master_width_px = clean_max;
        self
    }

    /// Overrides the initial [`SplitLayoutMode`] before the first layout bounds pass runs.
    #[must_use]
    pub const fn initial_mode(mut self, mode: SplitLayoutMode) -> Self {
        self.initial_mode_hint = Some(mode);
        self
    }

    /// Configures the default [`PageTransitionSpec`] used in the detail / stacked viewport.
    #[must_use]
    pub const fn transition(mut self, spec: PageTransitionSpec) -> Self {
        self.config.default_transition = spec;
        self
    }

    /// Configures the [`PageTransitionSpec`] used when switching top-level tabs.
    #[must_use]
    pub const fn tab_transition(mut self, spec: PageTransitionSpec) -> Self {
        self.config.tab_transition = spec;
        self
    }

    /// Registers a declarative rule resolving custom transitions per `(from, to, action)` pair.
    #[must_use]
    pub fn transition_for(
        mut self,
        resolver: impl Fn(&R, &R, vut_core::NavigationActionKind) -> Option<PageTransitionSpec>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.transition_resolver = Some(alloc::sync::Arc::new(resolver));
        self
    }

    /// Configures the maximum back-stack depth (`>= 2`).
    #[must_use]
    pub const fn max_depth(mut self, max_depth: usize) -> Self {
        self.config.max_depth = max_depth;
        self
    }

    /// Enables or disables automatic back navigation on `Escape` / `FocusCancel`.
    #[must_use]
    pub const fn back_on_escape(mut self, enabled: bool) -> Self {
        self.config.back_on_escape = enabled;
        self
    }

    /// Enables or disables `MouseButton::Back`/`Forward` and `Alt+Left`/`Right` navigation.
    #[must_use]
    pub const fn mouse_back_forward(mut self, enabled: bool) -> Self {
        self.config.mouse_back_forward = enabled;
        self
    }

    /// Enables or disables interactive inline-start touch edge-swipe back gestures.
    #[must_use]
    pub const fn edge_swipe_back(mut self, enabled: bool) -> Self {
        self.config.edge_swipe_back = enabled;
        self
    }

    /// Enables or disables automatic back navigation when a descendant `AppBar` back button is pressed.
    #[must_use]
    pub const fn app_bar_back(mut self, enabled: bool) -> Self {
        self.config.app_bar_back = enabled;
        self
    }

    /// Configures whether re-selecting the active tab pops that tab's stack to its root route.
    #[must_use]
    pub const fn reselect_pops_to_root(mut self, enabled: bool) -> Self {
        self.config.reselect_pops_to_root = enabled;
        self
    }

    /// Enables or disables automatic polite `AccessKit` live-region announcements on route transitions.
    #[must_use]
    pub const fn announce_route_changes(mut self, enabled: bool) -> Self {
        self.config.announce_route_changes = enabled;
        self
    }

    /// Binds a `Signal<usize>` entity tracking current stack depth.
    #[must_use]
    pub const fn bind_depth(mut self, signal: Entity) -> Self {
        self.config.bind_depth = Some(signal);
        self
    }

    /// Binds a `Signal<usize>` entity to drive and reflect active tab selection.
    #[must_use]
    pub const fn bind_tab(mut self, signal: Entity) -> Self {
        self.config.bind_tab = Some(signal);
        self
    }

    /// Binds a `Signal<bool>` entity updated whenever `can_pop` changes.
    #[must_use]
    pub const fn bind_can_pop(mut self, signal: Entity) -> Self {
        self.config.bind_can_pop = Some(signal);
        self
    }

    /// Binds a `Signal<bool>` entity updated whenever `can_go_forward` changes.
    #[must_use]
    pub const fn bind_can_forward(mut self, signal: Entity) -> Self {
        self.config.bind_can_forward = Some(signal);
        self
    }

    /// Binds a strongly-typed [`SignalId<usize>`](crate::signals::SignalId) tracking current stack depth.
    #[must_use]
    pub const fn bind_depth_id(self, signal: crate::signals::SignalId<usize>) -> Self {
        self.bind_depth(signal.entity())
    }

    /// Binds a strongly-typed [`SignalId<usize>`](crate::signals::SignalId) to drive and reflect active tab selection.
    #[must_use]
    pub const fn bind_tab_id(self, signal: crate::signals::SignalId<usize>) -> Self {
        self.bind_tab(signal.entity())
    }

    /// Binds a strongly-typed [`SignalId<bool>`](crate::signals::SignalId) updated whenever `can_pop` changes.
    #[must_use]
    pub const fn bind_can_pop_id(self, signal: crate::signals::SignalId<bool>) -> Self {
        self.bind_can_pop(signal.entity())
    }

    /// Binds a strongly-typed [`SignalId<bool>`](crate::signals::SignalId) updated whenever `can_go_forward` changes.
    #[must_use]
    pub const fn bind_can_forward_id(self, signal: crate::signals::SignalId<bool>) -> Self {
        self.bind_can_forward(signal.entity())
    }
}

impl<
    R: NavRoute + RouteCodec,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> SplitNavigator<R, FM, FD>
{
    /// Hydrates a [`SplitNavigator`] from [`VutState::routes`] under `key` (or `fallback_root`)
    /// and keeps [`VutState::routes`] synced on every route transition.
    #[must_use]
    pub fn from_persisted_or(
        state: &VutState,
        key: impl Into<String>,
        fallback_root: R,
        master_builder: FM,
        detail_builder: FD,
    ) -> Self {
        let key_str = key.into();
        let stack = decode_persisted_stack_or_root(state, &key_str, fallback_root);
        Self::from_stack(stack, master_builder, detail_builder).persist_routes(key_str)
    }

    /// Hydrates a multi-tab [`SplitNavigator`] from [`VutState::routes`] under `key` (preserving all
    /// tab stacks and `active_tab`, falling back to `primary_root` + `extra_roots` when absent)
    /// and continuously persists multi-tab URI state on every route or tab transition.
    #[must_use]
    pub fn with_tabs_persisted_or(
        state: &VutState,
        key: impl Into<String>,
        primary_root: R,
        extra_roots: impl IntoIterator<Item = R>,
        master_builder: FM,
        detail_builder: FD,
    ) -> Self {
        let key_str = key.into();
        let tabs = decode_persisted_tabs_or_roots(state, &key_str, primary_root, extra_roots);
        Self::from_multi_tabs(tabs, master_builder, detail_builder).persist_routes(key_str)
    }

    /// Continuously serializes all tab [`RouteStack`]s and `active_tab` into [`VutState::routes`] under `key`.
    #[must_use]
    pub fn persist_routes(mut self, key: impl Into<String>) -> Self {
        let encoder: SharedRouteEncoder<R> = Arc::new(MultiTabStacks::encode_uri_state);
        self.persist = Some((key.into(), encoder));
        self
    }
}

impl<
    R: NavRoute,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> HasModifier for SplitNavigator<R, FM, FD>
{
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<
    R: NavRoute,
    FM: Fn(RouteContext) -> Screen + Send + Sync + 'static,
    FD: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static,
> Widget for SplitNavigator<R, FM, FD>
{
    fn spawn(mut self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let cfg = self.config;
        self.tabs = self.tabs.with_max_depth(cfg.max_depth);

        let mut bp = SplitBreakpointState::new(self.breakpoint_px);
        if let Some(hint) = self.initial_mode_hint {
            bp.mode = hint;
        }
        let mode_flag = Arc::new(AtomicU8::new(mode_to_u8(bp.mode)));

        let master_arc: SharedMasterBuilder = Arc::new(self.master_builder);
        let detail_arc: SharedRouteBuilder<R> = Arc::new(self.detail_builder);

        let master_for_unified = Arc::clone(&master_arc);
        let detail_for_unified = Arc::clone(&detail_arc);
        let flag_for_unified = Arc::clone(&mode_flag);

        let unified_builder: SharedRouteBuilder<R> = Arc::new(move |route, ctx| {
            let mode = u8_to_mode(flag_for_unified.load(Ordering::Relaxed));
            match mode {
                SplitLayoutMode::Stacked => {
                    if ctx.depth() <= 1 {
                        (master_for_unified)(ctx)
                    } else {
                        (detail_for_unified)(route, ctx)
                    }
                }
                SplitLayoutMode::SideBySide => {
                    let adjusted_ctx = RouteContext::new(
                        ctx.navigator(),
                        ctx.entry_id(),
                        ctx.depth(),
                        ctx.active_tab(),
                        ctx.depth() > 2,
                        ctx.can_go_forward(),
                    );
                    (detail_for_unified)(route, adjusted_ctx)
                }
            }
        });

        let mut root_cmd = parent.spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                overflow: Overflow::clip(),
                ..default()
            },
            CachedLogicalBounds::default(),
            Name::new("SplitNavigator"),
        ));
        self.modifier.apply(&mut root_cmd);
        let nav_entity = root_cmd.id();

        let active_stack = self.tabs.active_stack();
        let initial_entry = active_stack.current().clone();
        let initial_depth = active_stack.depth();
        let initial_can_pop = active_stack.can_pop();
        let initial_can_fwd = active_stack.can_go_forward();
        let initial_tab = self.tabs.active_tab();
        let root_entry = active_stack.root_entry().clone();
        let master_saved_by_tab: Vec<SavedRouteMetadata> = self
            .tabs
            .iter_tabs()
            .map(|st| st.root_entry().saved)
            .collect();
        let initial_persisted = self
            .persist
            .as_ref()
            .map(|(k, enc)| (k.clone(), (enc)(&self.tabs)));

        let is_side_by_side = bp.mode == SplitLayoutMode::SideBySide;
        let master_w = self
            .master_width_px
            .clamp(self.min_master_width_px, self.max_master_width_px);
        let resizable = self.resizable_master;

        let mut master_pane = Entity::PLACEHOLDER;
        let mut master_slot: Option<Entity> = None;
        let mut detail_pane = Entity::PLACEHOLDER;
        let mut initial_detail_slot = Entity::PLACEHOLDER;

        let detail_ctx = RouteContext::new(
            nav_entity,
            initial_entry.id,
            initial_depth,
            initial_tab,
            initial_can_pop,
            initial_can_fwd,
        );
        let detail_screen = (unified_builder)(&initial_entry.route, detail_ctx);
        let detail_env = env.clone().set(detail_ctx);

        let maybe_master_screen = if is_side_by_side {
            let m_ctx = RouteContext::new(
                nav_entity,
                root_entry.id,
                1,
                initial_tab,
                false,
                initial_can_fwd,
            );
            let m_saved = master_saved_by_tab
                .get(initial_tab)
                .copied()
                .unwrap_or_else(SavedRouteMetadata::default);
            Some(((master_arc)(m_ctx), env.clone().set(m_ctx), m_saved))
        } else {
            None
        };

        root_cmd.with_children(|p| {
            let mut mp_cmd = p.spawn((
                Node {
                    position_type: PositionType::Relative,
                    width: Val::Px(master_w),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.0,
                    border: UiRect::right(Val::Px(1.0)),
                    overflow: Overflow::clip(),
                    display: if is_side_by_side {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerLow),
                    border: Some(BorderRole::OutlineSubtle),
                    radius: Some(crate::theme::RadiusRole::Lg),
                    corner_edges: vut_core::CornerEdges::Left,
                    ..default()
                },
                Name::new("SplitNavigatorMasterPane"),
            ));
            master_pane = mp_cmd.id();
            mp_cmd.with_children(|mp| {
                if let Some((m_screen, m_env, m_saved)) = maybe_master_screen {
                    master_slot = Some(spawn_master_slot_child(mp, m_screen, &m_env, m_saved));
                }
                if resizable {
                    mp.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            top: Val::Px(0.0),
                            bottom: Val::Px(0.0),
                            right: Val::Px(0.0),
                            width: Val::Px(RESIZE_HANDLE_WIDTH_PX),
                            ..default()
                        },
                        ZIndex(RESIZE_HANDLE_Z_INDEX),
                        bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::ColResize),
                        crate::accessibility::A11yNode::new(
                            crate::accessibility::A11yRole::Separator,
                        )
                        .label("Resize navigation pane"),
                        SplitMasterResizeHandle {
                            navigator: nav_entity,
                        },
                        Name::new("SplitMasterResizeHandle"),
                    ))
                    .observe(on_master_resize_drag_start)
                    .observe(on_master_resize_drag)
                    .observe(on_master_resize_drag_end);
                }
            });

            let mut dp_cmd = p.spawn((
                Node {
                    position_type: PositionType::Relative,
                    flex_grow: 1.0,
                    height: Val::Percent(100.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                CachedLogicalBounds::default(),
                Name::new("SplitNavigatorDetailPane"),
            ));
            detail_pane = dp_cmd.id();
            dp_cmd.with_children(|dp| {
                initial_detail_slot = spawn_settled_route_slot(
                    dp,
                    nav_entity,
                    initial_entry.id,
                    cfg.default_transition.spring,
                    initial_entry.saved,
                    detail_screen,
                    &detail_env,
                );
            });
        });

        let host = cfg.build_host(
            detail_pane,
            initial_detail_slot,
            min_swipe_depth_for_mode(bp.mode),
            detail_ctx,
        );

        root_cmd.insert((
            NavigatorState { tabs: self.tabs },
            NavigatorBuilder {
                build: unified_builder,
                transition_resolver: self.transition_resolver,
                env: env.clone(),
                persist: self.persist,
            },
            SplitNavigatorBuilders {
                master: master_arc,
                detail: detail_arc,
                env: env.clone(),
                mode_flag,
            },
            SplitNavigatorHost {
                breakpoint: bp,
                master_width_px: master_w,
                min_master_width_px: self.min_master_width_px,
                max_master_width_px: self.max_master_width_px,
                resizable_master: resizable,
                master_pane,
                master_slot,
                mounted_master_tab: initial_tab,
                master_saved_by_tab,
                detail_pane,
            },
            host,
        ));

        systems::attach_navigator_observers::<R>(&mut parent.commands(), nav_entity, cfg.bind_tab);
        parent
            .commands()
            .entity(nav_entity)
            .observe(
                move |trigger: On<'_, '_, SplitModeReconcile>, mut cmds: Commands<'_, '_>| {
                    let target = trigger.navigator;
                    let next_mode = trigger.next_mode;
                    cmds.queue(move |world: &mut World| {
                        reconcile_split_mode::<R>(world, target, next_mode);
                    });
                },
            )
            .observe(
                move |trigger: On<'_, '_, Navigated<R>>, mut cmds: Commands<'_, '_>| {
                    if trigger.action == NavigationActionKind::TabSwitch {
                        let target = trigger.navigator;
                        cmds.queue(move |world: &mut World| {
                            refresh_side_by_side_master_on_tab_switch::<R>(world, target);
                        });
                    }
                },
            );

        systems::sync_bound_signals_initial(&mut parent.commands(), cfg, detail_ctx);
        if let Some((key, uri_path)) = initial_persisted {
            parent.commands().trigger(SaveRouteState { key, uri_path });
        }

        nav_entity
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct MasterResizeEnv<'w> {
    ui_scale: Option<Res<'w, UiScale>>,
    direction_res: Option<Res<'w, TextDirectionRes>>,
    arena: Option<ResMut<'w, crate::touch::TouchGestureArena>>,
}

fn on_master_resize_drag_start(
    mut trigger: On<'_, '_, PointerDragStart>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    trigger.propagate(false);
}

fn on_master_resize_drag_end(
    trigger: On<'_, '_, PointerDragEnd>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if let Some(a) = arena.as_deref_mut() {
        a.release_owner(trigger.entity);
    }
}

fn on_master_resize_drag(
    mut trigger: On<'_, '_, PointerDrag>,
    handles: Query<'_, '_, &SplitMasterResizeHandle>,
    mut env: MasterResizeEnv<'_>,
    bounds_q: Query<'_, '_, &CachedLogicalBounds>,
    mut splits: Query<'_, '_, &mut SplitNavigatorHost>,
    mut nodes: Query<'_, '_, &mut Node>,
    #[cfg(feature = "throttler")] mut throttler: Option<
        ResMut<'_, crate::throttler::VutAppThrottler>,
    >,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, env.arena.as_deref_mut())
    {
        return;
    }
    trigger.propagate(false);
    let Ok(handle) = handles.get(trigger.entity) else {
        return;
    };
    let Ok(mut split_host) = splits.get_mut(handle.navigator) else {
        return;
    };
    if !split_host.resizable_master || split_host.breakpoint.mode != SplitLayoutMode::SideBySide {
        return;
    }
    let scale = env.ui_scale.map_or(1.0, |s| {
        if s.0.is_finite() && s.0 > 0.01 {
            s.0
        } else {
            1.0
        }
    });
    let dx = trigger.delta.x / scale;
    if !dx.is_finite() {
        return;
    }
    let sign = env
        .direction_res
        .as_deref()
        .map_or(TextDirection::Ltr, |d| d.0)
        .inline_sign();
    let max_by_container = if let Ok(b) = bounds_q.get(handle.navigator)
        && b.valid
        && b.size.x > MIN_DETAIL_PANE_WIDTH_PX
    {
        split_host
            .max_master_width_px
            .min((b.size.x - MIN_DETAIL_PANE_WIDTH_PX).max(split_host.min_master_width_px))
    } else {
        split_host.max_master_width_px
    };
    let next_w = (split_host.master_width_px + dx * sign)
        .clamp(split_host.min_master_width_px, max_by_container);
    if (next_w - split_host.master_width_px).abs() > f32::EPSILON {
        split_host.master_width_px = next_w;
        if let Ok(mut mp_node) = nodes.get_mut(split_host.master_pane) {
            mp_node.width = Val::Px(next_w);
        }
        #[cfg(feature = "throttler")]
        if let Some(ref mut t) = throttler {
            t.wake_up();
        }
    }
}
