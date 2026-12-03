//! Generic GPU `UiMaterial` interning cache for draw-call and bind-group batching.
//!
//! Identical static [`UiMaterial`] uniforms share a
//! single [`AssetId`] / [`Handle`] so Bevy's UI renderer collapses `N` identical icons, badges,
//! inset wells, static glass panels, and stylized contour surfaces into shared GPU bind groups.

use core::hash::Hash;

use bevy::{
    asset::{Asset, AssetId, Assets, Handle},
    ecs::{change_detection::Mut, entity::Entity, resource::Resource, system::Commands},
    math::Vec4,
    platform::collections::{HashMap, HashSet},
    ui_render::ui_material::{MaterialNode, UiMaterial},
};

/// Upper bound on cached static material keys before evicting stale entries (e.g., after diurnal
/// crossfades). Live entities keep their strong [`Handle`]s intact until updated or despawned.
const MAX_INTERNED_ENTRIES: usize = 4096;

/// Returns `true` when `opacity` lies strictly inside an intermediate fade (`0.002..0.998`).
///
/// Signals that a surface should mutate a private GPU handle in place rather than interning
/// transient animation frames into [`MaterialInternCache`].
#[inline]
#[must_use]
pub const fn is_mid_fade_opacity(opacity: f32) -> bool {
    opacity > 0.002 && opacity < 0.998
}

/// Canonicalizes a `f32` to a hashable bit pattern (`-0.0` and non-finite values map to `0`).
#[inline]
#[must_use]
pub const fn quantize_f32_bits(value: f32) -> u32 {
    if !value.is_finite() || value == 0.0 {
        0
    } else {
        value.to_bits()
    }
}

/// Canonicalizes a [`Vec4`] to bit-exact hashable `u32` lanes.
#[inline]
#[must_use]
pub const fn quantize_vec4_bits(v: Vec4) -> [u32; 4] {
    let [x, y, z, w] = v.to_array();
    [
        quantize_f32_bits(x),
        quantize_f32_bits(y),
        quantize_f32_bits(z),
        quantize_f32_bits(w),
    ]
}

/// Bit-exact GPU material deduplication cache mapping quantized uniform keys to shared [`Handle`]s.
///
/// Tracks interned [`AssetId`]s in an `O(1)` set so callers never mutate a shared asset in place
/// when an entity transitions to a unique or per-frame animated uniform (such as an active
/// [`GlassVibe`](super::GlassVibe)).
#[derive(Resource, Debug)]
pub struct MaterialInternCache<K: Eq + Hash, M: Asset> {
    entries: HashMap<K, Handle<M>>,
    interned_ids: HashSet<AssetId<M>>,
}

impl<K: Eq + Hash, M: Asset> Default for MaterialInternCache<K, M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash, M: Asset> MaterialInternCache<K, M> {
    /// Creates an empty material interning cache.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::default(),
            interned_ids: HashSet::default(),
        }
    }

    /// Returns an existing shared [`Handle`] for `key`, or inserts a newly created asset from
    /// `build` into `assets` and interns its handle.
    pub fn get_or_insert<F: FnOnce() -> M>(
        &mut self,
        key: K,
        assets: &mut Assets<M>,
        build: F,
    ) -> Handle<M> {
        if let Some(existing) = self.entries.get(&key)
            && assets.contains(existing.id())
        {
            return existing.clone();
        }
        if self.entries.len() >= MAX_INTERNED_ENTRIES {
            // Drop cached strong handles so unreferenced GPU assets are reclaimed by Bevy,
            // while preserving `interned_ids` for any shared assets still held by live entities
            // so callers never accidentally mutate a still-shared asset in place.
            self.entries.clear();
            self.interned_ids.retain(|id| assets.contains(*id));
        }
        let handle = assets.add(build());
        let id = handle.id();
        self.interned_ids.insert(id);
        self.entries.insert(key, handle.clone());
        handle
    }

    /// Synchronizes an entity's [`MaterialNode<M>`] using either:
    /// - a private handle mutated in place when `target.1` (`dynamic_private`) is `true`, or
    /// - a shared interned handle deduplicated across all identical static peers when `false`.
    pub fn sync_material_handle<FBuild, FNeedsUpdate, FApply>(
        &mut self,
        target: (Entity, bool, K),
        existing_node: Option<Mut<'_, MaterialNode<M>>>,
        assets: &mut Assets<M>,
        ops: (FBuild, FNeedsUpdate, FApply),
        commands: &mut Commands<'_, '_>,
    ) where
        M: UiMaterial,
        FBuild: FnOnce() -> M,
        FNeedsUpdate: FnOnce(&M) -> bool,
        FApply: FnOnce(&mut M),
    {
        let (entity, dynamic_private, key) = target;
        let (build, needs_update, apply) = ops;
        if dynamic_private {
            if let Some(mut existing) = existing_node {
                let existing_id = existing.as_ref().0.id();
                if self.is_interned(existing_id) {
                    let private_handle = assets.add(build());
                    existing.0 = private_handle;
                } else if assets.get(&existing.as_ref().0).is_none_or(needs_update)
                    && let Some(mut mat) = assets.get_mut(&existing.as_ref().0)
                {
                    apply(&mut mat);
                }
            } else {
                let private_handle = assets.add(build());
                commands.entity(entity).insert(MaterialNode(private_handle));
            }
        } else {
            let handle = self.get_or_insert(key, assets, build);
            if let Some(mut existing) = existing_node {
                let prev_id = existing.as_ref().0.id();
                if prev_id != handle.id() {
                    let was_private = !self.is_interned(prev_id);
                    existing.0 = handle;
                    if was_private {
                        drop(assets.remove(prev_id));
                    }
                }
            } else {
                commands.entity(entity).insert(MaterialNode(handle));
            }
        }
    }

    /// Returns `true` when `id` belongs to a shared interned material managed by this cache.
    #[inline]
    #[must_use]
    pub fn is_interned(&self, id: AssetId<M>) -> bool {
        self.interned_ids.contains(&id)
    }

    /// Returns the number of cached unique keys.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no keys are currently cached.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drops all cached strong handles without disturbing live entities that already hold clones.
    ///
    /// Preserves `interned_ids` so any still-live shared handle is never misclassified as private
    /// and mutated in place; use [`Self::clear_and_prune`] when an [`Assets<M>`] reference is
    /// available to also drop dead IDs.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drops all cached strong handles and prunes `interned_ids` for assets no longer in `assets`.
    pub fn clear_and_prune(&mut self, assets: &Assets<M>) {
        self.entries.clear();
        self.interned_ids.retain(|id| assets.contains(*id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::{IconUiMaterial, IconUniform};

    #[test]
    fn quantize_f32_normalizes_negative_zero_and_non_finite() {
        assert_eq!(quantize_f32_bits(0.0), quantize_f32_bits(-0.0));
        assert_eq!(quantize_f32_bits(f32::NAN), 0);
        assert_eq!(quantize_f32_bits(f32::INFINITY), 0);
        assert_ne!(quantize_f32_bits(1.0), quantize_f32_bits(-1.0));
    }

    #[test]
    fn intern_cache_deduplicates_identical_keys_and_tracks_ids() {
        let mut assets = Assets::<IconUiMaterial>::default();
        let mut cache = MaterialInternCache::<u32, IconUiMaterial>::new();
        let uniform = IconUniform {
            color: Vec4::ONE,
            params: Vec4::new(1.0, 0.115, 1.0, 0.0),
        };

        let first = cache.get_or_insert(42, &mut assets, || IconUiMaterial { uniform });
        let second = cache.get_or_insert(42, &mut assets, || IconUiMaterial { uniform });
        let other = cache.get_or_insert(99, &mut assets, || IconUiMaterial { uniform });

        assert_eq!(first.id(), second.id());
        assert_ne!(first.id(), other.id());
        assert!(cache.is_interned(first.id()));
        assert_eq!(cache.len(), 2);
        assert_eq!(assets.len(), 2);
    }

    #[test]
    fn intern_cache_eviction_preserves_live_shared_id_tracking() {
        let mut assets = Assets::<IconUiMaterial>::default();
        let mut cache = MaterialInternCache::<u32, IconUiMaterial>::new();
        let uniform = IconUniform {
            color: Vec4::ONE,
            params: Vec4::new(1.0, 0.115, 1.0, 0.0),
        };

        let live_shared = cache.get_or_insert(0, &mut assets, || IconUiMaterial { uniform });
        assert!(cache.is_interned(live_shared.id()));

        // Fill past MAX_INTERNED_ENTRIES so cache evicts old entries.
        for key in 1..=(u32::try_from(MAX_INTERNED_ENTRIES).unwrap_or(4096) + 2) {
            let _transient = cache.get_or_insert(key, &mut assets, || IconUiMaterial { uniform });
        }

        assert!(
            cache.len() <= 4,
            "Cache must evict stale entries once MAX_INTERNED_ENTRIES is exceeded"
        );
        assert!(
            cache.is_interned(live_shared.id()),
            "Eviction must retain interned_ids tracking for still-live shared assets"
        );
    }
}
