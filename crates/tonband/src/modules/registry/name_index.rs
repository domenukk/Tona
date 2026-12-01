//! Lazy `O(1)` canonical module-name and alias lookup index for [`super::ModuleRegistry`].
//!
//! Preserves the exact 4-tier resolution precedence of the linear scan:
//! 1. Case-insensitive canonical [`ModuleDescriptor::name`]
//! 2. Separator-normalized canonical [`ModuleDescriptor::name`] (`_`, `-`, ` ` stripped)
//! 3. Case-insensitive registered [`ModuleDescriptor::aliases`]
//! 4. Separator-normalized registered [`ModuleDescriptor::aliases`]

use alloc::vec::Vec;

use hashbrown::HashMap;

use super::ModuleDescriptor;

/// Stack scratch length for zero-allocation ASCII lowercasing/normalization of identifiers.
const STACK_KEY_CAP: usize = 64;

#[derive(Debug)]
pub(super) struct ModuleNameIndex {
    exact_name: HashMap<&'static str, (&'static str, usize)>,
    name_lower: HashMap<Vec<u8>, (&'static str, usize)>,
    name_norm: HashMap<Vec<u8>, (&'static str, usize)>,
    alias_lower: HashMap<Vec<u8>, (&'static str, usize)>,
    alias_norm: HashMap<Vec<u8>, (&'static str, usize)>,
}

fn lower_bytes(s: &str) -> Vec<u8> {
    s.bytes().map(|c| c.to_ascii_lowercase()).collect()
}

fn normalized_bytes(s: &str) -> Vec<u8> {
    s.bytes()
        .filter(|&c| c != b'_' && c != b'-' && c != b' ')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl ModuleNameIndex {
    /// Builds the 4-tier index preserving first-registered precedence on collisions.
    pub(super) fn build(modules: &[ModuleDescriptor]) -> Self {
        let cap = modules.len();
        let mut idx = Self {
            exact_name: HashMap::with_capacity(cap),
            name_lower: HashMap::with_capacity(cap),
            name_norm: HashMap::with_capacity(cap),
            alias_lower: HashMap::with_capacity(cap * 2),
            alias_norm: HashMap::with_capacity(cap * 2),
        };
        for (pos, m) in modules.iter().enumerate() {
            let entry = (m.name, pos);
            idx.exact_name.entry(m.name).or_insert(entry);
            idx.name_lower.entry(lower_bytes(m.name)).or_insert(entry);
            idx.name_norm
                .entry(normalized_bytes(m.name))
                .or_insert(entry);
            for &alias in m.aliases {
                idx.alias_lower.entry(lower_bytes(alias)).or_insert(entry);
                idx.alias_norm
                    .entry(normalized_bytes(alias))
                    .or_insert(entry);
            }
        }
        idx
    }

    /// Resolves a trimmed, non-empty module name or alias to `(canonical_name, descriptor_index)`
    /// in `O(1)` time without heap allocation for identifiers up to 64 bytes.
    #[inline]
    pub(super) fn resolve(&self, clean: &str) -> Option<(&'static str, usize)> {
        if let Some(&hit) = self.exact_name.get(clean) {
            return Some(hit);
        }
        let bytes = clean.as_bytes();
        if bytes.len() <= STACK_KEY_CAP {
            let mut lower = [0_u8; STACK_KEY_CAP];
            let mut norm = [0_u8; STACK_KEY_CAP];
            let mut norm_len = 0usize;
            for (slot, &b) in lower.iter_mut().zip(bytes.iter()) {
                let lb = b.to_ascii_lowercase();
                *slot = lb;
                if b != b'_' && b != b'-' && b != b' ' {
                    norm[norm_len] = lb;
                    norm_len += 1;
                }
            }
            let ls = &lower[..bytes.len()];
            let ns = &norm[..norm_len];
            return self
                .name_lower
                .get(ls)
                .or_else(|| self.name_norm.get(ns))
                .or_else(|| self.alias_lower.get(ls))
                .or_else(|| self.alias_norm.get(ns))
                .copied();
        }
        let ls = lower_bytes(clean);
        let ns = normalized_bytes(clean);
        self.name_lower
            .get(ls.as_slice())
            .or_else(|| self.name_norm.get(ns.as_slice()))
            .or_else(|| self.alias_lower.get(ls.as_slice()))
            .or_else(|| self.alias_norm.get(ns.as_slice()))
            .copied()
    }
}
