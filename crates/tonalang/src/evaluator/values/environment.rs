//! Persistent lexical scope chain for [`Environment`] (`M21.13` / `F8.8`).

use alloc::{
    rc::Rc,
    string::{String, ToString},
    vec::Vec,
};
use core::cell::{OnceCell, RefCell};

use hashbrown::{HashMap, HashSet};

use super::RuntimeValue;

const DEFAULT_CONTINUATION_CAPACITY: usize = 4;
const MAX_ALIAS_DEPTH: usize = 16;

#[cfg(feature = "std")]
std::thread_local! {
    static PERF_COUNTERS: core::cell::Cell<(usize, usize)> = const { core::cell::Cell::new((0, 0)) };
}

#[cfg(not(feature = "std"))]
static CLONED_BINDING_ENTRIES: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
#[cfg(not(feature = "std"))]
static READ_BINDING_STRING_ALLOCS: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

#[inline]
fn record_env_binding_clones(count: usize) {
    if count == 0 {
        return;
    }
    #[cfg(feature = "std")]
    PERF_COUNTERS.with(|c| {
        let (clones, allocs) = c.get();
        c.set((clones.saturating_add(count), allocs));
    });
    #[cfg(not(feature = "std"))]
    CLONED_BINDING_ENTRIES.fetch_add(count, core::sync::atomic::Ordering::Relaxed);
}

#[inline]
fn record_read_binding_string_alloc() {
    #[cfg(feature = "std")]
    PERF_COUNTERS.with(|c| {
        let (clones, allocs) = c.get();
        c.set((clones, allocs.saturating_add(1)));
    });
    #[cfg(not(feature = "std"))]
    READ_BINDING_STRING_ALLOCS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloneAccounting {
    TrackBindings,
    Untracked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AliasMatch {
    Exact,
    CaseInsensitive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    RootOrContinuation,
    LexicalChild,
}

#[derive(Debug, Default, PartialEq)]
struct TrackedValuesMap(HashMap<String, RuntimeValue>);

impl Clone for TrackedValuesMap {
    fn clone(&self) -> Self {
        record_env_binding_clones(self.0.len());
        Self(self.0.clone())
    }
}

use crate::parser::scoped_kits::{ScopedKitMap, ScopedKitVoices};

#[derive(Debug, Clone)]
struct ScopeFrame {
    kind: ScopeKind,
    parent: Option<Rc<Self>>,
    values: Rc<TrackedValuesMap>,
    symbol_aliases: Rc<HashMap<String, String>>,
    sample_packs: Rc<HashMap<String, String>>,
    scoped_kits: Rc<ScopedKitMap>,
    read_bindings: Rc<RefCell<HashSet<String>>>,
}

impl ScopeFrame {
    fn empty(
        kind: ScopeKind,
        parent: Option<Rc<Self>>,
        capacity: usize,
        read_bindings: Rc<RefCell<HashSet<String>>>,
    ) -> Self {
        Self {
            kind,
            parent,
            values: Rc::new(TrackedValuesMap(HashMap::with_capacity(capacity))),
            symbol_aliases: Rc::new(HashMap::new()),
            sample_packs: Rc::new(HashMap::new()),
            scoped_kits: Rc::new(HashMap::new()),
            read_bindings,
        }
    }
}

impl Drop for ScopeFrame {
    fn drop(&mut self) {
        let mut next = self.parent.take();
        while let Some(mut rc) = next {
            if let Some(frame) = Rc::get_mut(&mut rc) {
                next = frame.parent.take();
            } else {
                break;
            }
        }
    }
}

/// Persistent lexical scope chain for `Tona` evaluation (`M21.13` / `F8.8`).
///
/// Capturing a scope (`capture_scope` / `Clone`) or pushing a parameter frame (`child_scope`)
/// is $O(1)$ without cloning outer bindings, while propagating `ML.27` binding reads directly
/// to the defining scope frame.
#[derive(Debug)]
pub struct Environment {
    frame: Rc<ScopeFrame>,
    flattened_values_cache: OnceCell<Rc<HashMap<String, RuntimeValue>>>,
    flattened_aliases_cache: OnceCell<Rc<HashMap<String, String>>>,
    flattened_packs_cache: OnceCell<Rc<HashMap<String, String>>>,
    flattened_kits_cache: OnceCell<Rc<ScopedKitMap>>,
}

impl Clone for Environment {
    fn clone(&self) -> Self {
        Self::from_rc(Rc::clone(&self.frame))
    }
}

impl PartialEq for Environment {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.frame, &other.frame)
            || (self.values() == other.values()
                && self.aliases() == other.aliases()
                && self.sample_packs() == other.sample_packs()
                && self.scoped_kits() == other.scoped_kits())
    }
}

impl Environment {
    /// Resets per-thread observable `Environment` binding-clone and `read_bindings` counters.
    pub fn reset_perf_counters() {
        #[cfg(feature = "std")]
        PERF_COUNTERS.with(|c| c.set((0, 0)));
        #[cfg(not(feature = "std"))]
        {
            CLONED_BINDING_ENTRIES.store(0, core::sync::atomic::Ordering::Relaxed);
            READ_BINDING_STRING_ALLOCS.store(0, core::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Returns `(String, RuntimeValue)` entries deep-cloned on this thread since reset.
    #[must_use]
    pub fn cloned_binding_entries() -> usize {
        #[cfg(feature = "std")]
        {
            PERF_COUNTERS.with(|c| c.get().0)
        }
        #[cfg(not(feature = "std"))]
        {
            CLONED_BINDING_ENTRIES.load(core::sync::atomic::Ordering::Relaxed)
        }
    }

    /// Returns `String` allocations performed by `read_bindings` tracking since reset.
    #[must_use]
    pub fn read_binding_insert_allocs() -> usize {
        #[cfg(feature = "std")]
        {
            PERF_COUNTERS.with(|c| c.get().1)
        }
        #[cfg(not(feature = "std"))]
        {
            READ_BINDING_STRING_ALLOCS.load(core::sync::atomic::Ordering::Relaxed)
        }
    }

    const fn from_rc(frame: Rc<ScopeFrame>) -> Self {
        Self {
            frame,
            flattened_values_cache: OnceCell::new(),
            flattened_aliases_cache: OnceCell::new(),
            flattened_packs_cache: OnceCell::new(),
            flattened_kits_cache: OnceCell::new(),
        }
    }

    #[inline]
    fn frames(&self) -> impl Iterator<Item = &ScopeFrame> {
        core::iter::successors(Some(self.frame.as_ref()), |f| f.parent.as_deref())
    }

    #[must_use]
    pub fn new() -> Self {
        Self::from_rc(Rc::new(ScopeFrame::empty(
            ScopeKind::RootOrContinuation,
            None,
            0,
            Rc::new(RefCell::new(HashSet::new())),
        )))
    }

    /// Captures the current lexical scope in $O(1)$ without cloning any bindings (`M21.13`).
    #[must_use]
    pub fn capture_scope(&self) -> Self {
        self.clone()
    }

    /// Pushes an empty $O(1)$ lexical child scope whose parent is `self` (`M21.13`).
    #[must_use]
    pub fn child_scope(&self) -> Self {
        self.child_scope_with_capacity(0)
    }

    /// Pushes an $O(1)$ lexical child scope pre-sized for `capacity` local parameter bindings.
    #[must_use]
    pub fn child_scope_with_capacity(&self, capacity: usize) -> Self {
        Self::from_rc(Rc::new(ScopeFrame::empty(
            ScopeKind::LexicalChild,
            Some(Rc::clone(&self.frame)),
            capacity,
            Rc::new(RefCell::new(HashSet::new())),
        )))
    }

    /// Resets `self` as a clean lexical child of `parent_env`, reusing the local parameter map
    /// allocation when `self` has not been captured by an escaping inner closure (`M21.13`).
    pub fn reset_child_scope(&mut self, parent_env: &Self, capacity: usize) {
        self.clear_flattened_caches();
        let can_reuse = Rc::strong_count(&self.frame) == 1
            && self.frame.kind == ScopeKind::LexicalChild
            && self
                .frame
                .parent
                .as_ref()
                .is_some_and(|p| Rc::ptr_eq(p, &parent_env.frame))
            && Rc::strong_count(&self.frame.values) == 1
            && Rc::strong_count(&self.frame.symbol_aliases) == 1
            && Rc::strong_count(&self.frame.sample_packs) == 1;
        if can_reuse {
            let frame = Rc::make_mut(&mut self.frame);
            Rc::make_mut(&mut frame.values).0.clear();
            Rc::make_mut(&mut frame.symbol_aliases).clear();
            Rc::make_mut(&mut frame.sample_packs).clear();
            Rc::make_mut(&mut frame.scoped_kits).clear();
            frame.read_bindings.borrow_mut().clear();
        } else {
            *self = parent_env.child_scope_with_capacity(capacity);
        }
    }

    #[inline]
    fn clear_flattened_caches(&mut self) {
        self.flattened_values_cache.take();
        self.flattened_aliases_cache.take();
        self.flattened_packs_cache.take();
        self.flattened_kits_cache.take();
    }

    fn ensure_writable_frame(&mut self) -> &mut ScopeFrame {
        self.clear_flattened_caches();
        if Rc::strong_count(&self.frame) > 1 {
            let shared_reads = Rc::clone(&self.frame.read_bindings);
            self.frame = Rc::new(ScopeFrame::empty(
                ScopeKind::RootOrContinuation,
                Some(Rc::clone(&self.frame)),
                DEFAULT_CONTINUATION_CAPACITY,
                shared_reads,
            ));
        }
        Rc::make_mut(&mut self.frame)
    }

    #[inline]
    fn record_read_in_set(read_set: &RefCell<HashSet<String>>, name: &str) {
        let already_read = read_set.borrow().contains(name);
        if !already_read {
            record_read_binding_string_alloc();
            read_set.borrow_mut().insert(name.to_string());
        }
    }

    pub(crate) fn peek_without_read(&self, name: &str) -> Option<&RuntimeValue> {
        self.frames().find_map(|f| f.values.0.get(name))
    }

    pub(crate) fn peek_case_insensitive(&self, name: &str) -> Option<&RuntimeValue> {
        if let Some(v) = self.peek_without_read(name) {
            return Some(v);
        }
        self.frames().find_map(|f| {
            f.values
                .0
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v)
        })
    }

    pub(crate) fn has_ancestor_frame(&self, other: &Self) -> bool {
        self.frames()
            .any(|f| core::ptr::eq(f, other.frame.as_ref()))
    }

    pub(crate) fn enclosing_root_scope(&self) -> Self {
        for f in self.frames() {
            if f.kind == ScopeKind::RootOrContinuation {
                if core::ptr::eq(f, self.frame.as_ref()) {
                    return self.clone();
                }
                let mut cur = self.frame.parent.as_ref();
                while let Some(rc_f) = cur {
                    if core::ptr::eq(rc_f.as_ref(), f) {
                        return Self::from_rc(Rc::clone(rc_f));
                    }
                    cur = rc_f.parent.as_ref();
                }
            }
        }
        self.clone()
    }

    pub(crate) fn local_frame_entries(&self) -> impl Iterator<Item = (&str, &RuntimeValue)> {
        self.frame.values.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub(crate) fn frame_entries(&self) -> impl Iterator<Item = (&str, &RuntimeValue)> {
        self.frames()
            .flat_map(|f| f.values.0.iter().map(|(k, v)| (k.as_str(), v)))
    }

    fn merge_chain_maps<V: Clone>(
        &self,
        accounting: CloneAccounting,
        select: fn(&ScopeFrame) -> &HashMap<String, V>,
    ) -> HashMap<String, V> {
        let chain: Vec<&ScopeFrame> = self.frames().collect();
        let mut merged = HashMap::new();
        for frame in chain.into_iter().rev() {
            let map = select(frame);
            if accounting == CloneAccounting::TrackBindings {
                record_env_binding_clones(map.len());
            }
            for (k, v) in map {
                merged.insert(k.clone(), v.clone());
            }
        }
        merged
    }

    fn flatten_in_place(&mut self) {
        self.clear_flattened_caches();
        if self.frame.parent.is_none() {
            return;
        }
        let merged_values = self.merge_chain_maps(CloneAccounting::TrackBindings, |f| &f.values.0);
        let merged_aliases =
            self.merge_chain_maps(CloneAccounting::Untracked, |f| f.symbol_aliases.as_ref());
        let merged_packs =
            self.merge_chain_maps(CloneAccounting::Untracked, |f| f.sample_packs.as_ref());
        let merged_kits =
            self.merge_chain_maps(CloneAccounting::Untracked, |f| f.scoped_kits.as_ref());
        let merged_reads: HashSet<String> = merged_values
            .keys()
            .filter(|k| self.is_binding_read(k))
            .cloned()
            .collect();
        self.frame = Rc::new(ScopeFrame {
            kind: ScopeKind::RootOrContinuation,
            parent: None,
            values: Rc::new(TrackedValuesMap(merged_values)),
            symbol_aliases: Rc::new(merged_aliases),
            sample_packs: Rc::new(merged_packs),
            scoped_kits: Rc::new(merged_kits),
            read_bindings: Rc::new(RefCell::new(merged_reads)),
        });
    }

    pub fn set(&mut self, name: String, val: RuntimeValue) {
        let frame = self.ensure_writable_frame();
        Rc::make_mut(&mut frame.values).0.insert(name, val);
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&RuntimeValue> {
        let (frame, val) = self
            .frames()
            .find_map(|f| f.values.0.get(name).map(|v| (f, v)))?;
        Self::record_read_in_set(&frame.read_bindings, name);
        Some(val)
    }

    #[must_use]
    pub fn get_case_insensitive(&self, name: &str) -> Option<&RuntimeValue> {
        if let Some(v) = self.get(name) {
            return Some(v);
        }
        let (frame, key, val) = self.frames().find_map(|f| {
            f.values
                .0
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(k, v)| (f, k.as_str(), v))
        })?;
        Self::record_read_in_set(&frame.read_bindings, key);
        Some(val)
    }

    /// Marks `name` as having been read in this environment (`ML.27`).
    pub fn mark_binding_read(&self, name: &str) {
        let target = self
            .frames()
            .find(|f| f.values.0.contains_key(name))
            .unwrap_or(&self.frame);
        Self::record_read_in_set(&target.read_bindings, name);
    }

    /// Clears recorded binding reads (used after loading stdlib before user statements).
    pub fn clear_read_bindings(&self) {
        for frame in self.frames() {
            frame.read_bindings.borrow_mut().clear();
        }
    }

    /// Returns `true` if `name` was read at least once in this environment (`ML.27`).
    #[must_use]
    pub fn is_binding_read(&self, name: &str) -> bool {
        for frame in self.frames() {
            if frame.read_bindings.borrow().contains(name) {
                return true;
            }
            if frame.kind == ScopeKind::LexicalChild && frame.values.0.contains_key(name) {
                return false;
            }
        }
        false
    }

    #[must_use]
    pub fn get_mut(&mut self, name: &str) -> Option<&mut RuntimeValue> {
        self.clear_flattened_caches();
        if !self.contains(name) {
            return None;
        }
        if Rc::strong_count(&self.frame) == 1
            && Rc::strong_count(&self.frame.values) == 1
            && self.frame.values.0.contains_key(name)
        {
            let frame = Rc::make_mut(&mut self.frame);
            return Rc::make_mut(&mut frame.values).0.get_mut(name);
        }
        let cloned_val = self.peek_without_read(name)?.clone();
        let frame = self.ensure_writable_frame();
        let map = &mut Rc::make_mut(&mut frame.values).0;
        map.insert(name.to_string(), cloned_val);
        map.get_mut(name)
    }

    pub fn remove(&mut self, name: &str) -> Option<RuntimeValue> {
        self.clear_flattened_caches();
        if !self.contains(name) {
            return None;
        }
        if self.frame.parent.is_some() {
            self.flatten_in_place();
        }
        let frame = Rc::make_mut(&mut self.frame);
        Rc::make_mut(&mut frame.values).0.remove(name)
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.peek_without_read(name).is_some()
    }

    #[must_use]
    pub fn values(&self) -> &HashMap<String, RuntimeValue> {
        if self.frame.parent.is_none() {
            return &self.frame.values.0;
        }
        self.flattened_values_cache
            .get_or_init(|| {
                Rc::new(self.merge_chain_maps(CloneAccounting::TrackBindings, |f| &f.values.0))
            })
            .as_ref()
    }

    pub fn values_mut(&mut self) -> &mut HashMap<String, RuntimeValue> {
        self.clear_flattened_caches();
        if self.frame.parent.is_some() {
            self.flatten_in_place();
        }
        let frame = Rc::make_mut(&mut self.frame);
        &mut Rc::make_mut(&mut frame.values).0
    }

    /// Registers a single alias mapping `alias_symbol` -> `canonical_symbol`.
    /// Symbols are normalized by trimming `#` and `:` prefixes.
    pub fn set_alias(&mut self, canonical: &str, alias: &str) {
        let clean_canonical = canonical
            .trim_start_matches('#')
            .trim_start_matches(':')
            .to_string();
        let clean_alias = alias
            .trim_start_matches('#')
            .trim_start_matches(':')
            .to_string();
        let frame = self.ensure_writable_frame();
        Rc::make_mut(&mut frame.symbol_aliases).insert(clean_alias, clean_canonical);
    }

    fn lookup_alias<'a>(&'a self, key: &str, mode: AliasMatch) -> Option<&'a str> {
        self.frames().find_map(|frame| match mode {
            AliasMatch::Exact => frame.symbol_aliases.get(key).map(String::as_str),
            AliasMatch::CaseInsensitive => frame
                .symbol_aliases
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str()),
        })
    }

    /// Transitively resolves a symbol tag or name to its canonical identifier.
    /// Traverses chained aliases with cycle detection (max depth 16).
    #[must_use]
    pub fn resolve_symbol<'a>(&'a self, symbol: &'a str) -> &'a str {
        let clean = symbol.trim_start_matches('#').trim_start_matches(':');
        let mut current = clean;
        for _ in 0..MAX_ALIAS_DEPTH {
            if let Some(target) = self
                .lookup_alias(current, AliasMatch::Exact)
                .or_else(|| self.lookup_alias(current, AliasMatch::CaseInsensitive))
            {
                current = target;
            } else {
                break;
            }
        }
        current
    }

    fn map_fast_or_cached<'a, V: Clone>(
        &'a self,
        cache: &'a OnceCell<Rc<HashMap<String, V>>>,
        select: fn(&ScopeFrame) -> &HashMap<String, V>,
    ) -> &'a HashMap<String, V> {
        let non_empty = self.frames().find(|f| !select(f).is_empty());
        let Some(first) = non_empty else {
            return select(&self.frame);
        };
        if first.parent.is_none()
            || core::iter::successors(first.parent.as_deref(), |f| f.parent.as_deref())
                .all(|f| select(f).is_empty())
        {
            return select(first);
        }
        cache
            .get_or_init(|| Rc::new(self.merge_chain_maps(CloneAccounting::Untracked, select)))
            .as_ref()
    }

    #[must_use]
    pub fn aliases(&self) -> &HashMap<String, String> {
        self.map_fast_or_cached(&self.flattened_aliases_cache, |f| f.symbol_aliases.as_ref())
    }

    pub fn register_symbol_alias(&mut self, alias: String, canonical: String) {
        let frame = self.ensure_writable_frame();
        Rc::make_mut(&mut frame.symbol_aliases).insert(alias, canonical);
    }

    pub fn register_sample_pack(&mut self, name: String, source: String) {
        let frame = self.ensure_writable_frame();
        Rc::make_mut(&mut frame.sample_packs).insert(name, source);
    }

    #[must_use]
    pub fn sample_packs(&self) -> &HashMap<String, String> {
        self.map_fast_or_cached(&self.flattened_packs_cache, |f| f.sample_packs.as_ref())
    }

    pub(crate) fn register_scoped_kit(&mut self, name: String, voices: ScopedKitVoices) {
        let frame = self.ensure_writable_frame();
        Rc::make_mut(&mut frame.scoped_kits).insert(name, voices);
    }

    pub(crate) fn register_scoped_kits(&mut self, kits: ScopedKitMap) {
        if kits.is_empty() {
            return;
        }
        let frame = self.ensure_writable_frame();
        let dst = Rc::make_mut(&mut frame.scoped_kits);
        for (name, voices) in kits {
            dst.insert(name, voices);
        }
    }

    pub(crate) fn prefix_new_scoped_kit_nodes<V>(
        &mut self,
        prefix: &str,
        pre_nodes: &HashMap<String, V>,
    ) {
        if self.scoped_kits().is_empty() {
            return;
        }
        let mut new_node_refs = Vec::new();
        let prefixed: ScopedKitMap = self
            .scoped_kits()
            .iter()
            .map(|(kit, voices)| {
                let mapped = voices
                    .iter()
                    .map(|(voice, node_id)| {
                        let new_id = if pre_nodes.contains_key(node_id) {
                            node_id.clone()
                        } else {
                            let id = alloc::format!("{prefix}__{node_id}");
                            new_node_refs.push(id.clone());
                            id
                        };
                        (voice.clone(), new_id)
                    })
                    .collect();
                (kit.clone(), mapped)
            })
            .collect();
        for id in new_node_refs {
            self.set(id.clone(), RuntimeValue::NodeRef(id));
        }
        self.register_scoped_kits(prefixed);
    }

    #[must_use]
    pub(crate) fn scoped_kits(&self) -> &ScopedKitMap {
        self.map_fast_or_cached(&self.flattened_kits_cache, |f| f.scoped_kits.as_ref())
    }

    /// Imports all bindings, symbol aliases, sample packs, and scoped kits from `other` into
    /// `self`.
    pub fn import_all(&mut self, other: &Self) {
        for (k, v) in other.values() {
            self.set(k.clone(), v.clone());
        }
        let frame_aliases: Vec<(String, String)> = other
            .aliases()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !frame_aliases.is_empty() {
            let frame = self.ensure_writable_frame();
            let dst = Rc::make_mut(&mut frame.symbol_aliases);
            for (k, v) in frame_aliases {
                dst.insert(k, v);
            }
        }
        for (k, v) in other.sample_packs() {
            self.register_sample_pack(k.clone(), v.clone());
        }
        if !other.scoped_kits().is_empty() {
            self.register_scoped_kits(other.scoped_kits().clone());
        }
    }

    /// Returns a snapshot of all binding names marked as read across the scope chain (`M40.8`).
    #[must_use]
    pub(crate) fn snapshot_read_bindings(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for f in self.frames() {
            for name in f.read_bindings.borrow().iter() {
                out.insert(name.clone());
            }
        }
        out
    }

    /// Restores binding read markers onto the current root frame (`M40.8`).
    pub(crate) fn restore_read_bindings(&self, names: &HashSet<String>) {
        let mut set = self.frame.read_bindings.borrow_mut();
        for name in names {
            set.insert(name.clone());
        }
    }

    /// Imports selected named bindings (and backing voice tracks of selected scoped kits) from
    /// `other` with optional renaming.
    pub fn import_selected(&mut self, other: &Self, items: &[crate::types::UseItem]) {
        let other_kits = other.scoped_kits();
        for item in items {
            if let Some(val) = other.get(&item.name) {
                let target_name = item.alias.as_deref().unwrap_or(&item.name);
                self.set(target_name.to_string(), val.clone());
                if let Some(voices) = other_kits.get(&item.name) {
                    for voice_node_id in voices.values() {
                        if let Some(voice_val) = other.get(voice_node_id) {
                            self.set(voice_node_id.clone(), voice_val.clone());
                        }
                    }
                    self.register_scoped_kit(target_name.to_string(), voices.clone());
                }
            }
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}
