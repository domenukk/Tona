use alloc::{sync::Arc, vec::Vec};
use core::any::{Any, TypeId};

/// A dynamic, strongly-typed map that cascades down the `vut!` UI tree.
///
/// Uses immutable `Arc<[_]>` storage so cloning down every child widget
/// in a `vut!` tree is a single atomic reference-count increment (zero heap allocations)
/// and lookups scan 1–6 `TypeId` entries within a single cache line.
#[derive(Default)]
pub struct VutEnvironment {
    entries: Arc<[(TypeId, Arc<dyn Any + Send + Sync>)]>,
}

impl Clone for VutEnvironment {
    fn clone(&self) -> Self {
        Self {
            entries: Arc::clone(&self.entries),
        }
    }
}

impl VutEnvironment {
    /// Creates a new empty environment.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Gets a reference to an environment value if it exists in the current scope.
    #[must_use]
    pub fn get<T: 'static + Send + Sync>(&self) -> Option<&T> {
        let tid = TypeId::of::<T>();
        self.entries
            .iter()
            .find(|(id, _)| *id == tid)
            .and_then(|(_, arc)| arc.downcast_ref::<T>())
    }

    /// Explicitly overwrites or adds a type to the current environment scope, returning `Self` for chaining.
    #[must_use]
    pub fn set<T: 'static + Send + Sync>(mut self, value: T) -> Self {
        let tid = TypeId::of::<T>();
        let boxed: Arc<dyn Any + Send + Sync> = Arc::new(value);
        let mut list: Vec<(TypeId, Arc<dyn Any + Send + Sync>)> = self
            .entries
            .iter()
            .map(|(id, arc)| (*id, Arc::clone(arc)))
            .collect();
        if let Some((_, slot)) = list.iter_mut().find(|(id, _)| *id == tid) {
            *slot = boxed;
        } else {
            list.push((tid, boxed));
        }
        self.entries = Arc::from(list);
        self
    }

    /// Returns the [`ThemeTokens`](crate::theme::tokens::ThemeTokens) stored in
    /// this environment, falling back to
    /// [`ThemeTokens::default()`](crate::theme::tokens::ThemeTokens::default) if none has
    /// been injected.
    ///
    /// This is a convenience shorthand to eliminate the ubiquitous
    /// `ThemeTokens::default()` calls scattered across widget implementations.
    #[must_use]
    pub fn theme(&self) -> crate::theme::tokens::ThemeTokens {
        self.get::<crate::theme::tokens::ThemeTokens>()
            .cloned()
            .unwrap_or_else(crate::theme::tokens::ThemeTokens::default)
    }
}

impl core::fmt::Debug for VutEnvironment {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VutEnvironment")
            .field("items", &self.entries.len())
            .finish()
    }
}
