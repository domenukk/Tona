//! Demonstration presets and musical compositions in `Tona`.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

mod extended_sketches;
mod genre_sketches;
mod showcase;
mod techno_and_synthwave;

use extended_sketches::extended_sketch_presets;
use genre_sketches::genre_sketch_presets;
use showcase::showcase_presets;
use techno_and_synthwave::techno_and_synthwave_presets;

/// A built-in `Tona` composition preset.
///
/// Each preset provides a complete, runnable `Tona` program demonstrating
/// a particular genre, technique, or production style.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TonaPreset {
    /// Unique machine-readable identifier (e.g. `"concrete_monolith"`).
    pub id: String,
    /// Human-readable display name (e.g. `"Monolith: Warehouse Peak-Time Techno"`).
    pub name: String,
    /// Genre or style category (e.g. `"Full Composition / Industrial Techno"`).
    pub category: String,
    /// Brief description of the preset's musical character and features.
    pub description: String,
    /// The `Tona` source code for the preset composition.
    pub code: String,
}

impl TonaPreset {
    /// Returns the human-readable preset title.
    #[must_use]
    pub const fn title(&self) -> &str {
        self.name.as_str()
    }
}

/// Returns the full library of built-in `Tona` preset compositions.
///
/// Presets are organized into four tiers: techno and synthwave reference compositions,
/// core genre sketch templates, extended sketches, and advanced showcase presets.
#[must_use]
pub fn get_presets() -> Vec<TonaPreset> {
    let mut presets = alloc::vec![TonaPreset {
        id: String::from("neon_arcade_1994_vaporwave"),
        name: String::from("Neon Arcade 1994"),
        category: String::from("Vaporwave"),
        description: String::from(
            "Slowed 4-on-the-floor Eb Minor vaporwave with heavy sidechain pump and VHS pads.",
        ),
        code: String::from(crate::DEFAULT_INITIAL_SCRIPT),
    }];
    presets.extend(techno_and_synthwave_presets());
    presets.extend(genre_sketch_presets());
    presets.extend(extended_sketch_presets());
    presets.extend(showcase_presets());
    presets
}

/// Alias for [`get_presets`] returning all built-in `Tona` preset compositions.
#[must_use]
pub fn builtin_presets() -> Vec<TonaPreset> {
    get_presets()
}
