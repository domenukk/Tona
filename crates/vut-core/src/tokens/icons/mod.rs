//! Strongly-typed resolution-independent vector icon glyphs (`#![no_std]`).

use serde::{Deserialize, Serialize};

/// Canonical resolution-independent vector icon glyphs rendered via analytical SDF.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum IconGlyph {
    /// Crisp angled checkmark (checked `Checkbox`, completed steps, verified badges).
    #[default]
    Check = 0,
    /// Horizontal rounded dash (indeterminate `Checkbox`, zoom-out, collapse).
    Minus = 1,
    /// Centered rounded crosshair (add, create, zoom-in).
    Plus = 2,
    /// Diagonal `×` cross (close dialog/sheet, dismiss toast, clear tag).
    Close = 3,
    /// Downward 90-degree chevron (expanded `Accordion`/`TreeView`, dropdown caret).
    ChevronDown = 4,
    /// Rightward 90-degree chevron (collapsed `TreeView`, forward step, breadcrumb separator).
    ChevronRight = 5,
    /// Leftward 90-degree chevron (back navigation, previous page).
    ChevronLeft = 6,
    /// Upward 90-degree chevron (collapse panel, sort ascending).
    ChevronUp = 7,
    /// Magnifying glass ring with angled handle (search input, filter bar).
    Search = 8,
    /// Geometric house silhouette (Home navigation destination).
    Home = 9,
    /// Two-by-two rounded tile grid (Gallery / Overview navigation destination).
    Grid = 10,
    /// Three horizontal tracks with staggered knobs (Settings / Optics destination).
    Sliders = 11,
    /// Solar disc with radial rays (Light / Daylight theme, brightness).
    Sun = 12,
    /// Crescent silhouette (Dark / Night theme).
    Moon = 13,
    /// Stacked diamond layers (Surfaces / Layers inspector).
    Layers = 14,
    /// Crisp filled circle indicator (tree leaf node, active status dot).
    Dot = 15,
}

impl IconGlyph {
    /// Stable integer code passed to the GPU analytical SDF shader (`icon.wesl`).
    #[inline]
    #[must_use]
    pub const fn shader_id(self) -> u32 {
        self as u32
    }

    /// Stable `u16` shader code for lossless `f32::from(...)` uniform packing.
    #[inline]
    #[must_use]
    pub const fn shader_id_u16(self) -> u16 {
        match self {
            Self::Check => 0,
            Self::Minus => 1,
            Self::Plus => 2,
            Self::Close => 3,
            Self::ChevronDown => 4,
            Self::ChevronRight => 5,
            Self::ChevronLeft => 6,
            Self::ChevronUp => 7,
            Self::Search => 8,
            Self::Home => 9,
            Self::Grid => 10,
            Self::Sliders => 11,
            Self::Sun => 12,
            Self::Moon => 13,
            Self::Layers => 14,
            Self::Dot => 15,
        }
    }

    /// Returns `true` when this icon expresses horizontal reading direction and should mirror in RTL.
    #[inline]
    #[must_use]
    pub const fn is_directional(self) -> bool {
        matches!(self, Self::ChevronRight | Self::ChevronLeft)
    }

    /// Returns the horizontally mirrored counterpart for RTL layouts.
    #[inline]
    #[must_use]
    pub const fn rtl_mirrored(self) -> Self {
        match self {
            Self::ChevronRight => Self::ChevronLeft,
            Self::ChevronLeft => Self::ChevronRight,
            other => other,
        }
    }

    /// Default concise accessible name used when an interactive icon lacks a custom label.
    #[inline]
    #[must_use]
    pub const fn default_label(self) -> &'static str {
        match self {
            Self::Check => "Checked",
            Self::Minus => "Mixed",
            Self::Plus => "Add",
            Self::Close => "Close",
            Self::ChevronDown => "Expand",
            Self::ChevronRight => "Next",
            Self::ChevronLeft => "Previous",
            Self::ChevronUp => "Collapse",
            Self::Search => "Search",
            Self::Home => "Home",
            Self::Grid => "Gallery",
            Self::Sliders => "Settings",
            Self::Sun => "Daylight",
            Self::Moon => "Night",
            Self::Layers => "Layers",
            Self::Dot => "Item",
        }
    }
}
