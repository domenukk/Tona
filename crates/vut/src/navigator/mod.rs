//! Lazy, animated, lifecycle-managed screen [`Navigator`] and adaptive [`SplitNavigator`] for `vut`.
//!
//! Features:
//! - Strictly lazy screen mounting: only the active route (and optional side-by-side desktop Master
//!   pane in [`SplitNavigator`]) lives in ECS memory once settled.
//! - Directional `Presence` spring transitions (`HorizontalSlide`, `VerticalSheet`,
//!   `SharedAxisScale`, `Crossfade`, `Instant`) with RTL mirroring, mid-flight reversal,
//!   [`HeroTag`] shared-element FLIP morphing, and automatic `despawn_on_exit`.
//! - Bounded forward/redo history (`NavigateForward`, `MouseButton::Back`/`Forward`, `Alt+Left`/`Right`).
//! - Multi-tab independent history stacks (`Navigator::with_tabs` + `NavigationBar` / `NavigationRail`
//!   binding with active-tab reselect pop-to-root).
//! - Unsaved-changes dismissal guards (`NavigationPopGuard` + `NavigationPopBlocked` + `NavigatePopForced`)
//!   and typed child-to-parent return values ([`RouteResult`]).
//! - Ambient `VutEnvironment` injection (`env.get::<RouteContext>()`), `AccessKit` screen-reader
//!   route announcements, [`VutState`] URI persistence, and automatic
//!   scroll/focus/`StateKey` restoration across unmounts.

pub mod actions;
pub mod hero;
pub mod split;
pub mod systems;

use alloc::{boxed::Box, format, string::String, sync::Arc};

pub use actions::{
    NavigatorCommandsExt, OnNavActionWidget, OnNavResultWidget, OnNavSimpleWidget,
    PopGuardSignalWidget, WidgetNavigatorExt,
};
use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use hero::{HERO_TAG_MAX_BYTES, HeroTag};
pub use split::{SplitMasterResizeHandle, SplitModeChanged, SplitNavigator, SplitNavigatorHost};
pub use systems::VutNavigatorPlugin;
use vut_core::{
    A11yRole, DEFAULT_MAX_STACK_DEPTH, EdgeBackSwipeRecognizer, EdgeSwipeOutcome, MultiTabStacks,
    NavigationActionKind, PageTransitionSpec, RouteCodec, RouteEntry, RouteMotionVectors,
    RouteStack, SavedRouteMetadata, SpringSpec,
};

use crate::{
    accessibility::A11yNode,
    animations::Presence,
    bounds::CachedLogicalBounds,
    environment::VutEnvironment,
    persistence::{SaveRouteState, VutState},
    style::{HasModifier, Modifier},
    surfaces::SubtreeOpacity,
    widget::Widget,
};

pub(crate) const BASE_ROUTE_Z_INDEX: i32 = 10;
pub(crate) const INERT_EXITING_FOCUS_SCOPE: u32 = u32::MAX - 17;

/// Trait bound satisfied automatically by any strongly-typed route enum or struct.
pub trait NavRoute: Clone + PartialEq + core::fmt::Debug + Send + Sync + 'static {}

impl<T: Clone + PartialEq + core::fmt::Debug + Send + Sync + 'static> NavRoute for T {}

type BoxedScreenSpawner = Box<dyn FnOnce(&mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity>;
pub(crate) type SharedRouteEncoder<R> = Arc<dyn Fn(&MultiTabStacks<R>) -> String + Send + Sync>;

/// Type-erased lazy screen widget returned by a [`Navigator`] or [`SplitNavigator`] route builder.
pub struct Screen {
    spawn_fn: BoxedScreenSpawner,
}

impl core::fmt::Debug for Screen {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Screen").finish_non_exhaustive()
    }
}

impl Screen {
    /// Wraps any [`Widget`] into a type-erased [`Screen`].
    #[must_use]
    pub fn new<W: Widget + 'static>(widget: W) -> Self {
        Self {
            spawn_fn: Box::new(move |parent, env| widget.spawn(parent, env)),
        }
    }
}

impl Widget for Screen {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        (self.spawn_fn)(parent, env)
    }
}

/// Extension trait converting any [`Widget`] into a [`Screen`].
pub trait WidgetScreenExt: Widget + Sized + 'static {
    /// Boxes this widget tree as a lazy [`Screen`].
    #[must_use]
    fn into_screen(self) -> Screen {
        Screen::new(self)
    }
}

impl<W: Widget + 'static> WidgetScreenExt for W {}

const MAX_ROUTE_CONTEXT_ORDINAL: u16 = 4_096;

fn clamp_context_ordinal(value: usize) -> u16 {
    let capped = value.min(usize::from(MAX_ROUTE_CONTEXT_ORDINAL));
    match u16::try_from(capped) {
        Ok(v) => v,
        Err(err) => {
            tracing::warn!(value, ?err, "RouteContext ordinal exceeded u16 domain cap");
            MAX_ROUTE_CONTEXT_ORDINAL
        }
    }
}

/// Contextual navigation handle passed to route builders AND injected into [`VutEnvironment`]
/// (`env.get::<RouteContext>()`) for every descendant widget inside a mounted screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteContext {
    navigator: Entity,
    entry_id: u64,
    depth: u16,
    active_tab: u16,
    can_pop: bool,
    can_go_forward: bool,
}

impl RouteContext {
    pub(crate) fn new(
        navigator: Entity,
        entry_id: u64,
        depth: usize,
        active_tab: usize,
        can_pop: bool,
        can_go_forward: bool,
    ) -> Self {
        Self {
            navigator,
            entry_id,
            depth: clamp_context_ordinal(depth),
            active_tab: clamp_context_ordinal(active_tab),
            can_pop,
            can_go_forward,
        }
    }

    /// Entity ID of the owning [`Navigator`] or [`SplitNavigator`].
    #[must_use]
    pub const fn navigator(self) -> Entity {
        self.navigator
    }

    /// Unique monotonically increasing stack-entry ID for this screen instance.
    #[must_use]
    pub const fn entry_id(self) -> u64 {
        self.entry_id
    }

    /// Current stack depth (`1` on the root screen).
    #[must_use]
    pub const fn depth(self) -> usize {
        self.depth as usize
    }

    /// Zero-based active tab index (`0` for single-stack navigators).
    #[must_use]
    pub const fn active_tab(self) -> usize {
        self.active_tab as usize
    }

    /// `true` when popping will navigate back to a previous screen in the current presentation mode.
    #[must_use]
    pub const fn can_pop(self) -> bool {
        self.can_pop
    }

    /// `true` when at least one popped entry can be restored via [`NavigatorCommandsExt::nav_forward`].
    #[must_use]
    pub const fn can_go_forward(self) -> bool {
        self.can_go_forward
    }

    /// Generates a collision-free [`StateKey`](crate::persistence::StateKey) string scoped to this
    /// specific `(navigator, entry_id)` stack instance (ideal when the same route type appears
    /// multiple times in a recursive drill-down stack).
    #[must_use]
    pub fn scoped_state_key(self, field: &str) -> String {
        format!(
            "nav_{}_entry_{}_{field}",
            self.navigator.to_bits(),
            self.entry_id
        )
    }
}

/// Component attached to a screen or form widget to prevent accidental back/dismiss navigation
/// while unsaved edits are present.
///
/// When `blocked` is `true`, standard `Pop`, `PopToRoot`, `PopToDepth`, `AppBar` back, `Escape`,
/// `MouseButton::Back`, and inline-start edge-swipes are intercepted, emitting [`NavigationPopBlocked`]
/// plus `HapticEvent::Warning`. Use [`NavigatorCommandsExt::nav_pop_force`] to confirm discard.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NavigationPopGuard {
    /// Whether non-forced back navigation out of this screen is currently blocked.
    pub blocked: bool,
}

impl NavigationPopGuard {
    /// Creates a pop guard with initial `blocked` state.
    #[must_use]
    pub const fn new(blocked: bool) -> Self {
        Self { blocked }
    }
}

/// Typed ECS component holding the live [`MultiTabStacks`] / [`RouteStack`] on a [`Navigator`] or [`SplitNavigator`].
#[derive(Component, Debug, Clone)]
pub struct NavigatorState<R: NavRoute> {
    pub(crate) tabs: MultiTabStacks<R>,
}

impl<R: NavRoute> NavigatorState<R> {
    /// Active route at the top of the active tab's navigation stack.
    #[must_use]
    pub fn current_route(&self) -> &R {
        self.tabs.active_stack().current_route()
    }

    /// Active [`RouteEntry`] at the top of the active tab's navigation stack.
    #[must_use]
    pub fn current_entry(&self) -> &RouteEntry<R> {
        self.tabs.active_stack().current()
    }

    /// Route immediately underneath the active route, if `can_pop()` is `true`.
    #[must_use]
    pub fn previous_route(&self) -> Option<&R> {
        self.tabs.active_stack().previous_route()
    }

    /// Next route in the forward/redo stack, if `can_go_forward()` is `true`.
    #[must_use]
    pub fn forward_route(&self) -> Option<&R> {
        self.tabs.active_stack().forward_route()
    }

    /// Current stack depth of the active tab (`>= 1`).
    #[must_use]
    pub fn depth(&self) -> usize {
        self.tabs.active_stack().depth()
    }

    /// Zero-based active tab index (`0` for single-stack navigators).
    #[must_use]
    pub const fn active_tab(&self) -> usize {
        self.tabs.active_tab()
    }

    /// Total number of top-level tabs (`>= 1`).
    #[must_use]
    pub const fn tab_count(&self) -> usize {
        self.tabs.tab_count()
    }

    /// `true` when popping will navigate back to a previous route on the active tab.
    #[must_use]
    pub fn can_pop(&self) -> bool {
        self.tabs.active_stack().can_pop()
    }

    /// `true` when [`NavigatorCommandsExt::nav_forward`] can advance to a popped route.
    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        self.tabs.active_stack().can_go_forward()
    }

    /// Read-only access to the active tab's [`RouteStack`].
    #[must_use]
    pub fn stack(&self) -> &RouteStack<R> {
        self.tabs.active_stack()
    }

    /// Read-only access to the full [`MultiTabStacks`] coordinator.
    #[must_use]
    pub const fn multi_tabs(&self) -> &MultiTabStacks<R> {
        &self.tabs
    }
}

pub(crate) type SharedRouteBuilder<R> = Arc<dyn Fn(&R, RouteContext) -> Screen + Send + Sync>;
/// Dynamic route-pair transition rule `(from_route, to_route, action) -> Option<PageTransitionSpec>`.
pub type SharedTransitionResolver<R> =
    Arc<dyn Fn(&R, &R, NavigationActionKind) -> Option<PageTransitionSpec> + Send + Sync>;

#[derive(Component, Clone)]
pub(crate) struct NavigatorBuilder<R: NavRoute> {
    pub(crate) build: SharedRouteBuilder<R>,
    pub(crate) transition_resolver: Option<SharedTransitionResolver<R>>,
    pub(crate) env: VutEnvironment,
    pub(crate) persist: Option<(String, SharedRouteEncoder<R>)>,
}

impl<R: NavRoute> core::fmt::Debug for NavigatorBuilder<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NavigatorBuilder").finish_non_exhaustive()
    }
}

/// Non-generic runtime state component attached to every [`Navigator`] and [`SplitNavigator`].
#[derive(Component, Debug, Clone)]
pub struct NavigatorHost {
    /// Container entity under which active/exiting [`RouteSlot`]s are spawned.
    pub slot_parent: Entity,
    /// Currently active screen [`RouteSlot`] entity.
    pub active_slot: Option<Entity>,
    /// Temporary underneath preview [`RouteSlot`] spawned only during an active edge-swipe gesture.
    pub preview_slot: Option<Entity>,
    /// Dimmed, inert parent [`RouteSlot`] retained beneath a [`PageTransitionSpec::modal_sheet`] route.
    pub underlay_slot: Option<Entity>,
    /// Whether back navigation is currently available.
    pub can_pop: bool,
    /// Whether forward/redo navigation is currently available.
    pub can_go_forward: bool,
    /// Current stack depth (`>= 1`).
    pub depth: usize,
    /// Minimum stack depth above which inline-start touch edge-swipe engages (`1` default, `2` in `SideBySide` split).
    pub min_pop_depth_for_swipe: usize,
    /// Active tab index (`0` when single-tab).
    pub active_tab: usize,
    /// Default page transition choreography when no per-push or `transition_for` override applies.
    pub default_transition: PageTransitionSpec,
    /// Dedicated transition choreography for cross-tab switches (`PageTransitionSpec::fade_through()` default).
    pub tab_transition: PageTransitionSpec,
    /// Pops automatically on `Escape` or gamepad `FocusCancel` when no modal focus trap is active.
    pub back_on_escape: bool,
    /// Enables desktop `MouseButton::Back`/`Forward` and `Alt+ArrowLeft`/`ArrowRight` navigation.
    pub mouse_back_forward: bool,
    /// Enables interactive inline-start touch edge-swipe back gestures.
    pub edge_swipe_back: bool,
    /// Automatically pops when an inner [`AppBar`](crate::AppBar) emits [`AppBarBackPressed`](crate::AppBarBackPressed).
    pub app_bar_back: bool,
    /// Re-selecting the already-active tab pops that tab back to its root route (`true` by default).
    pub reselect_pops_to_root: bool,
    /// Announces newly entered screen titles politely via [`A11yAnnouncer`](crate::A11yAnnouncer) (`true` by default).
    pub announce_route_changes: bool,
    /// Optional bound `Signal<usize>` updated whenever stack depth changes.
    pub bind_depth: Option<Entity>,
    /// Optional bound `Signal<usize>` driving and reflecting multi-tab selection.
    pub bind_tab: Option<Entity>,
    /// Optional bound `Signal<bool>` updated with `can_pop`.
    pub bind_can_pop: Option<Entity>,
    /// Optional bound `Signal<bool>` updated with `can_go_forward`.
    pub bind_can_forward: Option<Entity>,
    /// Edge-swipe gesture state machine.
    pub swipe: EdgeBackSwipeRecognizer,
    /// Motion vectors cached for the active edge-swipe preview.
    pub swipe_vectors: RouteMotionVectors,
}

/// Marker component attached to each mounted screen container child inside a [`Navigator`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteSlot {
    /// Owning [`Navigator`] or [`SplitNavigator`] entity.
    pub navigator: Entity,
    /// Unique [`RouteEntry::id`] mounted inside this slot.
    pub entry_id: u64,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PendingRouteRestore {
    pub(crate) saved: SavedRouteMetadata,
    pub(crate) focus_first_if_unfocused: bool,
    pub(crate) announce_a11y: bool,
}

/// Entity event pushing a new route onto `navigator`.
#[derive(EntityEvent, Debug, Clone)]
pub struct NavigatePush<R: NavRoute> {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
    /// Route to push onto the stack.
    pub route: R,
    /// Optional one-shot [`PageTransitionSpec`] override (replayed in reverse when popped).
    pub transition: Option<PageTransitionSpec>,
    /// When `true`, skips pushing if `route` is already equal to `current_route()`.
    pub dedup: bool,
}

/// Non-generic entity event popping the top route off `navigator` (respecting [`NavigationPopGuard`]).
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigatePop {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
}

/// Non-generic entity event unconditionally popping `navigator`, bypassing any [`NavigationPopGuard`].
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigatePopForced {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
}

/// Non-generic entity event advancing `navigator` onto its most recently popped forward/redo entry.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigateForward {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
}

/// Non-generic entity event popping directly back to the root route of `navigator` (respecting [`NavigationPopGuard`]).
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigatePopToRoot {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
}

/// Non-generic entity event popping `navigator` down to `target_depth` (`>= 1`, respecting [`NavigationPopGuard`]).
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigatePopToDepth {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
    /// Desired stack depth (`1` = root).
    pub target_depth: usize,
}

/// Non-generic entity event selecting top-level tab `index` on a multi-tab `navigator`.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigateSelectTab {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
    /// Zero-based destination tab index.
    pub index: usize,
}

/// Entity event emitted on `navigator` when a pop attempt was intercepted by an active [`NavigationPopGuard`].
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationPopBlocked {
    /// [`Navigator`] entity whose pop was blocked by an unsaved-changes guard.
    #[event_target]
    pub navigator: Entity,
}

/// Strongly-typed child-to-parent return payload emitted on `navigator` after a screen pops via
/// [`NavigatorCommandsExt::nav_pop_with_result`] or [`WidgetNavigatorExt::on_nav_pop_with_result`].
#[derive(EntityEvent, Debug, Clone, PartialEq, Eq)]
pub struct RouteResult<T: Clone + core::fmt::Debug + Send + Sync + 'static> {
    /// [`Navigator`] entity whose popped screen returned `value`.
    #[event_target]
    pub navigator: Entity,
    /// Typed value returned by the popped child screen.
    pub value: T,
}

/// Entity event replacing the current top route of `navigator` in place without increasing depth.
#[derive(EntityEvent, Debug, Clone)]
pub struct NavigateReplace<R: NavRoute> {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
    /// Replacement route for the top of the stack.
    pub route: R,
    /// Optional one-shot [`PageTransitionSpec`] override.
    pub transition: Option<PageTransitionSpec>,
}

/// Entity event clearing the back-stack of `navigator` and resetting to a new root `route`.
#[derive(EntityEvent, Debug, Clone)]
pub struct NavigateReset<R: NavRoute> {
    /// Target [`Navigator`] entity.
    #[event_target]
    pub navigator: Entity,
    /// New root route.
    pub route: R,
    /// Optional one-shot [`PageTransitionSpec`] override.
    pub transition: Option<PageTransitionSpec>,
}

/// Entity event emitted on `navigator` whenever its active route changes.
#[derive(EntityEvent, Debug, Clone, PartialEq, Eq)]
pub struct Navigated<R: NavRoute> {
    /// [`Navigator`] entity whose active route changed.
    #[event_target]
    pub navigator: Entity,
    /// Newly active route.
    pub route: R,
    /// Action kind (`Push`, `Pop`, `Forward`, `Replace`, `Reset`, or `TabSwitch`).
    pub action: NavigationActionKind,
    /// Updated stack depth (`>= 1`).
    pub depth: usize,
    /// Active tab index (`0` when single-tab).
    pub active_tab: usize,
}

#[derive(EntityEvent, Debug, Clone, Copy)]
pub(crate) struct NavigatorSwipePreviewSpawn {
    #[event_target]
    pub(crate) navigator: Entity,
}

#[derive(EntityEvent, Debug, Clone, Copy)]
pub(crate) struct NavigatorSwipeFinish {
    #[event_target]
    pub(crate) navigator: Entity,
    pub(crate) outcome: EdgeSwipeOutcome,
}

/// Shared behavioral and reactive-signal configuration common to [`Navigator`] and [`SplitNavigator`].
#[derive(Debug, Clone, Copy)]
pub struct NavigatorConfig {
    /// Default stack transition (`PageTransitionSpec::horizontal_slide()` by default).
    pub default_transition: PageTransitionSpec,
    /// Default cross-tab transition (`PageTransitionSpec::fade_through()` by default).
    pub tab_transition: PageTransitionSpec,
    /// Maximum history stack depth (`64` by default).
    pub max_depth: usize,
    /// Automatically pops when `Escape` or `FocusCancel` fires outside a modal trap (`true` by default).
    pub back_on_escape: bool,
    /// Enables `MouseButton::Back`/`Forward` and `Alt+ArrowLeft`/`ArrowRight` (`true` by default).
    pub mouse_back_forward: bool,
    /// Enables interactive inline-start touch edge-swipe back (`true` by default).
    pub edge_swipe_back: bool,
    /// Automatically pops when a child [`AppBar`](crate::AppBar) emits [`AppBarBackPressed`](crate::AppBarBackPressed) (`true` by default).
    pub app_bar_back: bool,
    /// Re-selecting the active tab pops that tab to its root screen (`true` by default).
    pub reselect_pops_to_root: bool,
    /// Emits polite `AccessKit` announcements on route transitions (`true` by default).
    pub announce_route_changes: bool,
    /// Optional `Signal<usize>` entity updated with current stack depth.
    pub bind_depth: Option<Entity>,
    /// Optional `Signal<usize>` entity bound two-way to active tab index.
    pub bind_tab: Option<Entity>,
    /// Optional `Signal<bool>` entity updated with `can_pop`.
    pub bind_can_pop: Option<Entity>,
    /// Optional `Signal<bool>` entity updated with `can_go_forward`.
    pub bind_can_forward: Option<Entity>,
}

impl Default for NavigatorConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl NavigatorConfig {
    /// Default [`NavigatorConfig`] enabling standard back/forward, edge-swipe, and `AccessKit` routing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            default_transition: PageTransitionSpec::horizontal_slide(),
            tab_transition: PageTransitionSpec::fade_through(),
            max_depth: DEFAULT_MAX_STACK_DEPTH,
            back_on_escape: true,
            mouse_back_forward: true,
            edge_swipe_back: true,
            app_bar_back: true,
            reselect_pops_to_root: true,
            announce_route_changes: true,
            bind_depth: None,
            bind_tab: None,
            bind_can_pop: None,
            bind_can_forward: None,
        }
    }

    pub(crate) fn build_host(
        self,
        slot_parent: Entity,
        active_slot: Entity,
        min_pop_depth_for_swipe: usize,
        init_ctx: RouteContext,
    ) -> NavigatorHost {
        NavigatorHost {
            slot_parent,
            active_slot: Some(active_slot),
            preview_slot: None,
            underlay_slot: None,
            can_pop: init_ctx.can_pop,
            can_go_forward: init_ctx.can_go_forward,
            depth: init_ctx.depth(),
            min_pop_depth_for_swipe,
            active_tab: init_ctx.active_tab(),
            default_transition: self.default_transition,
            tab_transition: self.tab_transition,
            back_on_escape: self.back_on_escape,
            mouse_back_forward: self.mouse_back_forward,
            edge_swipe_back: self.edge_swipe_back,
            app_bar_back: self.app_bar_back,
            reselect_pops_to_root: self.reselect_pops_to_root,
            announce_route_changes: self.announce_route_changes,
            bind_depth: self.bind_depth,
            bind_tab: self.bind_tab,
            bind_can_pop: self.bind_can_pop,
            bind_can_forward: self.bind_can_forward,
            swipe: EdgeBackSwipeRecognizer::default(),
            swipe_vectors: RouteMotionVectors::IDENTITY,
        }
    }
}

pub(crate) fn decode_persisted_stack_or_root<R: NavRoute + RouteCodec>(
    state: &VutState,
    key: &str,
    fallback_root: R,
) -> RouteStack<R> {
    state
        .routes
        .get(key)
        .and_then(|uri| {
            RouteStack::<R>::decode_uri_path(uri).or_else(|| {
                MultiTabStacks::<R>::decode_uri_state(uri).map(|t| t.active_stack().clone())
            })
        })
        .unwrap_or_else(|| RouteStack::new(fallback_root))
}

pub(crate) fn decode_persisted_tabs_or_roots<R: NavRoute + RouteCodec>(
    state: &VutState,
    key: &str,
    primary_root: R,
    extra_roots: impl IntoIterator<Item = R>,
) -> MultiTabStacks<R> {
    let defaults = MultiTabStacks::new(primary_root, extra_roots);
    if let Some(decoded) = state
        .routes
        .get(key)
        .and_then(|uri| MultiTabStacks::<R>::decode_uri_state(uri))
    {
        decoded.merge_into_defaults(defaults)
    } else {
        defaults
    }
}

pub(crate) fn spawn_settled_route_slot(
    parent: &mut ChildSpawnerCommands<'_>,
    navigator: Entity,
    entry_id: u64,
    spring: SpringSpec,
    saved: SavedRouteMetadata,
    screen: Screen,
    slot_env: &VutEnvironment,
) -> Entity {
    let mut slot_cmd = parent.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        ZIndex(BASE_ROUTE_Z_INDEX),
        RouteSlot {
            navigator,
            entry_id,
        },
        Presence::entered(spring),
        UiTransform::IDENTITY,
        SubtreeOpacity(1.0),
        A11yNode::new(A11yRole::Group),
        Name::new("RouteSlot"),
    ));
    if saved.scroll_offset_y.abs() > f32::EPSILON || saved.focused_child_ordinal.is_some() {
        slot_cmd.insert(PendingRouteRestore {
            saved,
            focus_first_if_unfocused: false,
            announce_a11y: false,
        });
    }
    let id = slot_cmd.id();
    slot_cmd.with_children(|slot_p| {
        screen.spawn(slot_p, slot_env);
    });
    id
}

/// Declarative, lazy, animated screen navigator widget supporting single-stack and multi-tab flows.
pub struct Navigator<R: NavRoute, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static> {
    tabs: MultiTabStacks<R>,
    /// Lazy screen factory invoked whenever a route enters the viewport.
    pub builder: F,
    /// Shared behavioral & signal-binding configuration.
    pub config: NavigatorConfig,
    transition_resolver: Option<SharedTransitionResolver<R>>,
    persist: Option<(String, SharedRouteEncoder<R>)>,
    /// Container layout & visual style modifier.
    pub modifier: Modifier,
}

impl<R: NavRoute, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static> core::fmt::Debug
    for Navigator<R, F>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Navigator")
            .field("tabs", &self.tabs)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl<R: NavRoute, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static> Navigator<R, F> {
    /// Creates a lazy [`Navigator`] starting at `initial_route` with `builder`.
    #[must_use]
    pub const fn new(initial_route: R, builder: F) -> Self {
        Self::from_multi_tabs(
            MultiTabStacks::single(RouteStack::new(initial_route)),
            builder,
        )
    }

    /// Creates a lazy [`Navigator`] hydrated from a pre-existing [`RouteStack`], mounting **only**
    /// the active top route in ECS memory.
    #[must_use]
    pub const fn from_stack(stack: RouteStack<R>, builder: F) -> Self {
        Self::from_multi_tabs(MultiTabStacks::single(stack), builder)
    }

    /// Creates a multi-tab lazy [`Navigator`] with an independent [`RouteStack`] per tab destination.
    #[must_use]
    pub fn with_tabs(
        primary_root: R,
        extra_roots: impl IntoIterator<Item = R>,
        builder: F,
    ) -> Self {
        Self::from_multi_tabs(MultiTabStacks::new(primary_root, extra_roots), builder)
    }

    const fn from_multi_tabs(tabs: MultiTabStacks<R>, builder: F) -> Self {
        Self {
            tabs,
            builder,
            config: NavigatorConfig::new(),
            transition_resolver: None,
            persist: None,
            modifier: Modifier::new(),
        }
    }

    /// Configures the default [`PageTransitionSpec`] used for pushes and pops.
    #[must_use]
    pub const fn transition(mut self, spec: PageTransitionSpec) -> Self {
        self.config.default_transition = spec;
        self
    }

    /// Configures the [`PageTransitionSpec`] used when switching top-level tabs
    /// (`PageTransitionSpec::fade_through()` by default; use `shared_axis_x()` for directional slides).
    #[must_use]
    pub const fn tab_transition(mut self, spec: PageTransitionSpec) -> Self {
        self.config.tab_transition = spec;
        self
    }

    /// Registers a declarative rule resolving custom transitions per `(from, to, action)` pair.
    ///
    /// Any transition returned on a `Push` is automatically remembered on that stack entry and
    /// played in reverse when the route is later popped.
    #[must_use]
    pub fn transition_for(
        mut self,
        resolver: impl Fn(&R, &R, NavigationActionKind) -> Option<PageTransitionSpec>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.transition_resolver = Some(Arc::new(resolver));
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

    /// Binds a `Signal<usize>` entity to track live stack depth (`1..=max_depth`).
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

    /// Binds a strongly-typed [`SignalId<usize>`](crate::signals::SignalId) tracking live stack depth.
    #[must_use]
    pub const fn bind_depth_id(self, signal: crate::signals::SignalId<usize>) -> Self {
        self.bind_depth(signal.entity())
    }

    /// Binds a strongly-typed [`SignalId<usize>`](crate::signals::SignalId) driving and reflecting active tab selection.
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

impl<R: NavRoute + RouteCodec, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static>
    Navigator<R, F>
{
    /// Hydrates a [`Navigator`] from [`VutState::routes`] under `key` (falling back to `fallback_root`
    /// if absent or invalid) AND keeps [`VutState::routes`] continuously updated on every transition.
    #[must_use]
    pub fn from_persisted_or(
        state: &VutState,
        key: impl Into<String>,
        fallback_root: R,
        builder: F,
    ) -> Self {
        let key_str = key.into();
        let stack = decode_persisted_stack_or_root(state, &key_str, fallback_root);
        Self::from_stack(stack, builder).persist_routes(key_str)
    }

    /// Hydrates a multi-tab [`Navigator`] from [`VutState::routes`] under `key` (preserving all
    /// tab stacks and `active_tab`, falling back to `primary_root` + `extra_roots` when absent)
    /// and continuously persists multi-tab URI state on every route or tab transition.
    #[must_use]
    pub fn with_tabs_persisted_or(
        state: &VutState,
        key: impl Into<String>,
        primary_root: R,
        extra_roots: impl IntoIterator<Item = R>,
        builder: F,
    ) -> Self {
        let key_str = key.into();
        let tabs = decode_persisted_tabs_or_roots(state, &key_str, primary_root, extra_roots);
        Self::from_multi_tabs(tabs, builder).persist_routes(key_str)
    }

    /// Continuously serializes all tab [`RouteStack`]s and `active_tab` into [`VutState::routes`] under `key`.
    #[must_use]
    pub fn persist_routes(mut self, key: impl Into<String>) -> Self {
        let encoder: SharedRouteEncoder<R> = Arc::new(MultiTabStacks::encode_uri_state);
        self.persist = Some((key.into(), encoder));
        self
    }
}

impl<R: NavRoute, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static> HasModifier
    for Navigator<R, F>
{
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<R: NavRoute, F: Fn(&R, RouteContext) -> Screen + Send + Sync + 'static> Widget
    for Navigator<R, F>
{
    fn spawn(mut self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let cfg = self.config;
        self.tabs = self.tabs.with_max_depth(cfg.max_depth);

        let initial_entry = self.tabs.active_stack().current().clone();
        let initial_depth = self.tabs.active_stack().depth();
        let initial_can_pop = self.tabs.active_stack().can_pop();
        let initial_can_fwd = self.tabs.active_stack().can_go_forward();
        let initial_tab = self.tabs.active_tab();
        let initial_persisted = self
            .persist
            .as_ref()
            .map(|(k, enc)| (k.clone(), (enc)(&self.tabs)));
        let shared_builder: SharedRouteBuilder<R> = Arc::new(self.builder);

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            CachedLogicalBounds::default(),
            Name::new("Navigator"),
        ));
        self.modifier.apply(&mut cmd);
        let nav_entity = cmd.id();

        let ctx = RouteContext::new(
            nav_entity,
            initial_entry.id,
            initial_depth,
            initial_tab,
            initial_can_pop,
            initial_can_fwd,
        );
        let slot_env = env.clone().set(ctx);
        let initial_screen = (shared_builder)(&initial_entry.route, ctx);
        let mut initial_slot = Entity::PLACEHOLDER;

        cmd.with_children(|p| {
            initial_slot = spawn_settled_route_slot(
                p,
                nav_entity,
                initial_entry.id,
                cfg.default_transition.spring,
                initial_entry.saved,
                initial_screen,
                &slot_env,
            );
        });

        let host = cfg.build_host(nav_entity, initial_slot, 1, ctx);

        cmd.insert((
            NavigatorState { tabs: self.tabs },
            NavigatorBuilder {
                build: shared_builder,
                transition_resolver: self.transition_resolver,
                env: env.clone(),
                persist: self.persist,
            },
            host,
        ));

        systems::attach_navigator_observers::<R>(&mut parent.commands(), nav_entity, cfg.bind_tab);
        systems::sync_bound_signals_initial(&mut parent.commands(), cfg, ctx);
        if let Some((key, uri_path)) = initial_persisted {
            parent.commands().trigger(SaveRouteState { key, uri_path });
        }

        nav_entity
    }
}
