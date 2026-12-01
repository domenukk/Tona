//! Non-empty `#![no_std]` route and multi-tab history stacks.
//!
//! Provides bounded forward/redo history, per-entry restoration metadata, and `MultiTabStacks`.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    DEFAULT_MAX_STACK_DEPTH, MIN_MAX_DEPTH, NavigationActionKind, PageTransitionSpec, RouteCodec,
};

/// Lightweight per-entry UI state preserved across lazy unmount/remount cycles.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedRouteMetadata {
    /// Primary vertical `ScrollView` offset (logical px) captured before unmounting.
    pub scroll_offset_y: f32,
    /// Zero-based ordinal among focusable descendants that held focus before leaving this screen.
    pub focused_child_ordinal: Option<u32>,
}

/// Single history entry inside a [`RouteStack`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteEntry<R> {
    /// Monotonically increasing unique entry identifier within the [`RouteStack`].
    pub id: u64,
    /// Strongly-typed route value.
    pub route: R,
    /// Optional per-entry transition override (replayed in reverse on pop and forward on redo).
    pub transition_override: Option<PageTransitionSpec>,
    /// Saved scroll and focus restoration metadata for lazy remounts.
    pub saved: SavedRouteMetadata,
}

/// Outcome of a mutating navigation operation on [`RouteStack`] or [`MultiTabStacks`].
#[derive(Debug, Clone, PartialEq)]
pub struct StackTransition<R> {
    /// Kind of navigation action executed.
    pub action: NavigationActionKind,
    /// Newly active entry at the top of the active stack.
    pub active: RouteEntry<R>,
    /// Entry ID that was active prior to this mutation.
    pub previous_active_id: u64,
    /// Optional per-entry transition override governing this transition.
    pub transition_override: Option<PageTransitionSpec>,
}

/// Non-empty, `#![no_std]` history stack for lazy screen navigation with bounded forward/redo history.
///
/// Stores the root entry inline (`zero` heap allocation while on the root screen) and
/// bounds pushed and forward history to `max_depth`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteStack<R> {
    root: RouteEntry<R>,
    pushed: Vec<RouteEntry<R>>,
    forward: Vec<RouteEntry<R>>,
    next_entry_id: u64,
    max_depth: usize,
}

impl<R: Clone> RouteStack<R> {
    /// Creates a new [`RouteStack`] anchored at `root` (`id == 1`, zero initial heap allocation).
    #[must_use]
    pub const fn new(root: R) -> Self {
        Self {
            root: RouteEntry {
                id: 1,
                route: root,
                transition_override: None,
                saved: SavedRouteMetadata {
                    scroll_offset_y: 0.0,
                    focused_child_ordinal: None,
                },
            },
            pushed: Vec::new(),
            forward: Vec::new(),
            next_entry_id: 2,
            max_depth: DEFAULT_MAX_STACK_DEPTH,
        }
    }

    /// Hydrates a [`RouteStack`] from a `root` route followed by ordered `pushed` routes (e.g., from a deep link).
    #[must_use]
    pub fn from_routes(root: R, pushed: impl IntoIterator<Item = R>) -> Self {
        let mut stack = Self::new(root);
        for route in pushed {
            stack.push(route);
        }
        stack
    }

    /// Configures the maximum stack depth (clamped to `>= 2`).
    #[must_use]
    pub const fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = if max_depth >= MIN_MAX_DEPTH {
            max_depth
        } else {
            MIN_MAX_DEPTH
        };
        self
    }

    /// Total number of entries currently on the back-stack (`>= 1`).
    #[must_use]
    pub const fn depth(&self) -> usize {
        1 + self.pushed.len()
    }

    /// Returns `true` when at least one route has been pushed above the root screen.
    #[must_use]
    pub const fn can_pop(&self) -> bool {
        !self.pushed.is_empty()
    }

    /// Returns `true` when at least one popped entry is available for [`Self::go_forward`].
    #[must_use]
    pub const fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Number of entries currently in the forward/redo stack.
    #[must_use]
    pub const fn forward_len(&self) -> usize {
        self.forward.len()
    }

    /// Returns a reference to the root [`RouteEntry`] at the bottom of the stack.
    #[must_use]
    pub const fn root_entry(&self) -> &RouteEntry<R> {
        &self.root
    }

    /// Returns a mutable reference to the root [`RouteEntry`] (used by `SplitNavigator` master pane).
    pub const fn root_entry_mut(&mut self) -> &mut RouteEntry<R> {
        &mut self.root
    }

    /// Returns a reference to the active top [`RouteEntry`].
    #[must_use]
    pub fn current(&self) -> &RouteEntry<R> {
        self.pushed.last().unwrap_or(&self.root)
    }

    /// Returns a mutable reference to the active top [`RouteEntry`] (used to record [`SavedRouteMetadata`]).
    pub fn current_mut(&mut self) -> &mut RouteEntry<R> {
        self.pushed.last_mut().unwrap_or(&mut self.root)
    }

    /// Returns a reference to the active top route value.
    #[must_use]
    pub fn current_route(&self) -> &R {
        &self.current().route
    }

    /// Returns the next route that [`Self::go_forward`] would restore, if any.
    #[must_use]
    pub fn forward_route(&self) -> Option<&R> {
        self.forward.last().map(|e| &e.route)
    }

    /// Returns the entry immediately beneath the active top entry, if `can_pop()` is `true`.
    #[must_use]
    pub fn previous(&self) -> Option<&RouteEntry<R>> {
        let len = self.pushed.len();
        if len >= 2 {
            self.pushed.get(len - 2)
        } else if len == 1 {
            Some(&self.root)
        } else {
            None
        }
    }

    /// Returns the route immediately beneath the active top route, if `can_pop()` is `true`.
    #[must_use]
    pub fn previous_route(&self) -> Option<&R> {
        self.previous().map(|e| &e.route)
    }

    /// Iterates all entries from bottom (root) to top (active).
    pub fn iter(&self) -> impl Iterator<Item = &RouteEntry<R>> {
        core::iter::once(&self.root).chain(self.pushed.iter())
    }

    const fn alloc_id(&mut self) -> u64 {
        let id = self.next_entry_id;
        self.next_entry_id = self.next_entry_id.saturating_add(1);
        id
    }

    fn push_forward_bounded(&mut self, entry: RouteEntry<R>) {
        let cap = self.max_depth.saturating_sub(1).max(1);
        if self.forward.len() >= cap {
            self.forward.remove(0);
        }
        self.forward.push(entry);
    }

    /// Pushes `route` onto the top of the stack (clearing any stale forward/redo branch).
    pub fn push(&mut self, route: R) -> StackTransition<R> {
        self.push_inner(route, None)
    }

    /// Pushes `route` with an explicit [`PageTransitionSpec`] override (replayed in reverse on pop).
    pub fn push_with_transition(
        &mut self,
        route: R,
        spec: PageTransitionSpec,
    ) -> StackTransition<R> {
        self.push_inner(route, Some(spec))
    }

    fn push_inner(
        &mut self,
        route: R,
        transition_override: Option<PageTransitionSpec>,
    ) -> StackTransition<R> {
        self.forward.clear();
        let previous_active_id = self.current().id;
        let max_pushed = self.max_depth.saturating_sub(1).max(1);
        if self.pushed.len() >= max_pushed {
            self.pushed.remove(0);
        }
        let id = self.alloc_id();
        let entry = RouteEntry {
            id,
            route,
            transition_override,
            saved: SavedRouteMetadata::default(),
        };
        self.pushed.push(entry.clone());
        StackTransition {
            action: NavigationActionKind::Push,
            active: entry,
            previous_active_id,
            transition_override,
        }
    }

    /// Pushes `route` only if it differs from `current_route()`, preventing duplicate double-tap pushes.
    pub fn push_dedup(&mut self, route: R) -> Option<StackTransition<R>>
    where
        R: PartialEq,
    {
        if *self.current_route() == route {
            None
        } else {
            Some(self.push(route))
        }
    }

    /// Pops the top route off the stack onto the forward/redo stack, returning `None` if at root.
    pub fn pop(&mut self) -> Option<StackTransition<R>> {
        let popped = self.pushed.pop()?;
        let popped_id = popped.id;
        let popped_override = popped.transition_override;
        self.push_forward_bounded(popped);
        let active = self.current().clone();
        Some(StackTransition {
            action: NavigationActionKind::Pop,
            active,
            previous_active_id: popped_id,
            transition_override: popped_override,
        })
    }

    /// Advances forward onto the most recently popped [`RouteEntry`], preserving its saved scroll & focus state.
    pub fn go_forward(&mut self) -> Option<StackTransition<R>> {
        let next = self.forward.pop()?;
        let previous_active_id = self.current().id;
        let transition_override = next.transition_override;
        let max_pushed = self.max_depth.saturating_sub(1).max(1);
        if self.pushed.len() >= max_pushed {
            self.pushed.remove(0);
        }
        self.pushed.push(next.clone());
        Some(StackTransition {
            action: NavigationActionKind::Forward,
            active: next,
            previous_active_id,
            transition_override,
        })
    }

    /// Pops all pushed entries directly back to the root screen in a single transition,
    /// recording popped entries onto the forward stack so [`Self::go_forward`] walks forward step-by-step.
    pub fn pop_to_root(&mut self) -> Option<StackTransition<R>> {
        let top = self.pushed.pop()?;
        let top_id = top.id;
        let top_override = top.transition_override;
        self.push_forward_bounded(top);
        while let Some(older) = self.pushed.pop() {
            self.push_forward_bounded(older);
        }
        Some(StackTransition {
            action: NavigationActionKind::Pop,
            active: self.root.clone(),
            previous_active_id: top_id,
            transition_override: top_override,
        })
    }

    /// Pops entries down to `target_depth` (`>= 1`, where `1` is the root screen) in a single
    /// transition while preserving all popped entries on the forward/redo stack.
    pub fn pop_to_depth(&mut self, target_depth: usize) -> Option<StackTransition<R>> {
        let clamped_depth = target_depth.max(1);
        if self.depth() <= clamped_depth {
            return None;
        }
        let target_pushed_len = clamped_depth - 1;
        let top = self.pushed.pop()?;
        let top_id = top.id;
        let top_override = top.transition_override;
        self.push_forward_bounded(top);
        while self.pushed.len() > target_pushed_len {
            if let Some(older) = self.pushed.pop() {
                self.push_forward_bounded(older);
            }
        }
        let active = self.current().clone();
        Some(StackTransition {
            action: NavigationActionKind::Pop,
            active,
            previous_active_id: top_id,
            transition_override: top_override,
        })
    }

    /// Pops entries until `predicate(route)` matches (stopping at the root screen if none above match).
    pub fn pop_until<F: FnMut(&R) -> bool>(
        &mut self,
        mut predicate: F,
    ) -> Option<StackTransition<R>> {
        if self.pushed.is_empty() || predicate(self.current_route()) {
            return None;
        }
        let top = self.pushed.pop()?;
        let top_id = top.id;
        let top_override = top.transition_override;
        self.push_forward_bounded(top);
        while let Some(candidate) = self.pushed.last() {
            if predicate(&candidate.route) {
                break;
            }
            if let Some(removed) = self.pushed.pop() {
                self.push_forward_bounded(removed);
            }
        }
        let active = self.current().clone();
        Some(StackTransition {
            action: NavigationActionKind::Pop,
            active,
            previous_active_id: top_id,
            transition_override: top_override,
        })
    }

    /// Replaces the current top entry in place without growing stack depth (clearing forward redo history).
    pub fn replace(&mut self, route: R) -> StackTransition<R> {
        self.forward.clear();
        let previous_active_id = self.current().id;
        let id = self.alloc_id();
        let next = RouteEntry {
            id,
            route,
            transition_override: None,
            saved: SavedRouteMetadata::default(),
        };
        if let Some(last) = self.pushed.last_mut() {
            *last = next.clone();
        } else {
            self.root = next.clone();
        }
        StackTransition {
            action: NavigationActionKind::Replace,
            active: next,
            previous_active_id,
            transition_override: None,
        }
    }

    /// Clears both back and forward stacks and resets the root screen to `root`.
    pub fn reset(&mut self, root: R) -> StackTransition<R> {
        let previous_active_id = self.current().id;
        self.pushed.clear();
        self.forward.clear();
        let id = self.alloc_id();
        let next = RouteEntry {
            id,
            route: root,
            transition_override: None,
            saved: SavedRouteMetadata::default(),
        };
        self.root = next.clone();
        StackTransition {
            action: NavigationActionKind::Reset,
            active: next,
            previous_active_id,
            transition_override: None,
        }
    }

    /// Encodes the full back-stack from root to active into a slash-delimited URI path (`/seg0/seg1/...`).
    #[must_use]
    pub fn encode_uri_path(&self) -> String
    where
        R: RouteCodec,
    {
        let mut out = String::with_capacity(self.depth().saturating_mul(12));
        for entry in self.iter() {
            out.push('/');
            let mark = out.len();
            entry.route.write_route_segment(&mut out);
            // Strip any accidental leading/trailing slashes written by custom `write_route_segment` impls.
            while out.len() > mark && out.ends_with('/') {
                out.pop();
            }
            while out.get(mark..).is_some_and(|s| s.starts_with('/')) {
                out.remove(mark);
            }
        }
        if out.is_empty() {
            out.push('/');
        }
        out
    }

    /// Decodes a slash-delimited URI path (`/seg0/seg1/...`) into a non-empty [`RouteStack`] in a single pass.
    #[must_use]
    pub fn decode_uri_path(path: &str) -> Option<Self>
    where
        R: RouteCodec,
    {
        let mut stack: Option<Self> = None;
        for raw_seg in path.split('/') {
            let seg = raw_seg.trim();
            if seg.is_empty() {
                continue;
            }
            let route = R::from_route_segment(seg)?;
            if let Some(ref mut st) = stack {
                st.push(route);
            } else {
                stack = Some(Self::new(route));
            }
        }
        stack
    }
}

/// Multi-tab stack coordinator preserving an independent [`RouteStack`] per top-level destination
/// (`NavigationBar` / `NavigationRail`) while allowing the UI runtime to mount strictly one screen at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiTabStacks<R> {
    primary: RouteStack<R>,
    extra: Vec<RouteStack<R>>,
    active_tab: usize,
}

impl<R: Clone> MultiTabStacks<R> {
    /// Creates a multi-tab stack group with `primary_root` as tab `0` followed by `extra_roots`.
    #[must_use]
    pub fn new(primary_root: R, extra_roots: impl IntoIterator<Item = R>) -> Self {
        Self {
            primary: RouteStack::new(primary_root),
            extra: extra_roots.into_iter().map(RouteStack::new).collect(),
            active_tab: 0,
        }
    }

    /// Creates a single-tab coordinator wrapping an existing [`RouteStack`].
    #[must_use]
    pub const fn single(stack: RouteStack<R>) -> Self {
        Self {
            primary: stack,
            extra: Vec::new(),
            active_tab: 0,
        }
    }

    /// Applies `max_depth` across every tab's [`RouteStack`].
    #[must_use]
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.primary = self.primary.with_max_depth(max_depth);
        self.extra = self
            .extra
            .into_iter()
            .map(|s| s.with_max_depth(max_depth))
            .collect();
        self
    }

    /// Total number of top-level tabs (`>= 1`).
    #[must_use]
    pub const fn tab_count(&self) -> usize {
        1 + self.extra.len()
    }

    /// Zero-based index of the currently active tab.
    #[must_use]
    pub const fn active_tab(&self) -> usize {
        self.active_tab
    }

    /// Reference to the active tab's [`RouteStack`].
    #[must_use]
    pub fn active_stack(&self) -> &RouteStack<R> {
        if self.active_tab == 0 {
            &self.primary
        } else {
            self.extra.get(self.active_tab - 1).unwrap_or(&self.primary)
        }
    }

    /// Mutable reference to the active tab's [`RouteStack`].
    pub fn active_stack_mut(&mut self) -> &mut RouteStack<R> {
        if self.active_tab == 0 {
            &mut self.primary
        } else {
            self.extra
                .get_mut(self.active_tab - 1)
                .unwrap_or(&mut self.primary)
        }
    }

    /// Reference to a specific tab's [`RouteStack`] by zero-based index.
    #[must_use]
    pub fn tab_stack(&self, index: usize) -> Option<&RouteStack<R>> {
        if index == 0 {
            Some(&self.primary)
        } else {
            self.extra.get(index - 1)
        }
    }

    /// Mutable reference to a specific tab's [`RouteStack`] by zero-based index.
    pub fn tab_stack_mut(&mut self, index: usize) -> Option<&mut RouteStack<R>> {
        if index == 0 {
            Some(&mut self.primary)
        } else {
            self.extra.get_mut(index - 1)
        }
    }

    /// Iterates every tab's [`RouteStack`] in zero-based order (`0..tab_count()`).
    pub fn iter_tabs(&self) -> impl Iterator<Item = &RouteStack<R>> {
        core::iter::once(&self.primary).chain(self.extra.iter())
    }

    /// Overlays decoded tab stacks and `active_tab` onto `defaults`, preserving `defaults.tab_count()`
    /// when app versions add or remove tabs.
    #[must_use]
    pub fn merge_into_defaults(self, mut defaults: Self) -> Self {
        defaults.primary = self.primary;
        for (dst, src) in defaults.extra.iter_mut().zip(self.extra) {
            *dst = src;
        }
        defaults.active_tab = if self.active_tab < defaults.tab_count() {
            self.active_tab
        } else {
            0
        };
        defaults
    }

    /// Encodes all tab stacks and `active_tab` into a compact URI state string.
    ///
    /// - Single-tab (`tab_count() == 1`): emits plain `"/seg0/seg1"` (identical to [`RouteStack::encode_uri_path`]).
    /// - Multi-tab (`tab_count() > 1`): emits `"@{active_tab}|/tab0...|/tab1..."`.
    #[must_use]
    pub fn encode_uri_state(&self) -> String
    where
        R: RouteCodec,
    {
        if self.extra.is_empty() {
            return self.primary.encode_uri_path();
        }
        let mut out = alloc::format!("@{}", self.active_tab);
        for tab in self.iter_tabs() {
            out.push('|');
            out.push_str(&tab.encode_uri_path());
        }
        out
    }

    /// Decodes a multi-tab `"@{active_tab}|/tab0...|/tab1..."` or single-tab `"/seg0/seg1"` URI state string.
    #[must_use]
    pub fn decode_uri_state(raw: &str) -> Option<Self>
    where
        R: RouteCodec,
    {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(rest) = trimmed.strip_prefix('@') {
            let mut parts = rest.split('|');
            let head = parts.next()?.trim();
            let Ok(active_tab) = head.parse::<usize>() else {
                return None;
            };
            let primary_raw = parts.next()?;
            let primary = RouteStack::decode_uri_path(primary_raw)?;
            let mut extra = Vec::new();
            for tab_raw in parts {
                extra.push(RouteStack::decode_uri_path(tab_raw)?);
            }
            if active_tab > extra.len() {
                return None;
            }
            Some(Self {
                primary,
                extra,
                active_tab,
            })
        } else {
            RouteStack::decode_uri_path(trimmed).map(Self::single)
        }
    }

    /// Switches to `index` (crossfading to that tab's preserved top route), or if `index` is already
    /// active and `reselect_pops_to_root` is `true`, pops that tab's stack back to its root screen.
    pub fn select_tab(
        &mut self,
        index: usize,
        reselect_pops_to_root: bool,
    ) -> Option<StackTransition<R>> {
        if index >= self.tab_count() {
            return None;
        }
        if index == self.active_tab {
            return if reselect_pops_to_root {
                self.active_stack_mut().pop_to_root()
            } else {
                None
            };
        }
        let previous_active_id = self.active_stack().current().id;
        self.active_tab = index;
        let active = self.active_stack().current().clone();
        Some(StackTransition {
            action: NavigationActionKind::TabSwitch,
            active,
            previous_active_id,
            transition_override: None,
        })
    }
}
