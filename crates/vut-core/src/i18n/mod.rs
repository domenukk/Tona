//! Pure `#![no_std]` internationalization, BiDi/RTL logical layout mirroring,
//! and pluggable localized UI chrome strings.

use alloc::string::String;

use serde::{Deserialize, Serialize};

/// Inline text and layout reading direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextDirection {
    /// Left-to-right (Latin, Cyrillic, CJK, etc.).
    #[default]
    Ltr,
    /// Right-to-left (Arabic, Hebrew, Persian, Urdu, etc.).
    Rtl,
}

impl TextDirection {
    /// Returns `true` for RTL layouts.
    #[must_use]
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }

    /// Returns `+1.0` for LTR and `-1.0` for RTL inline-axis motion.
    #[must_use]
    pub const fn inline_sign(self) -> f32 {
        match self {
            Self::Ltr => 1.0,
            Self::Rtl => -1.0,
        }
    }
}

/// Direction-agnostic logical edges (mapped to physical left/right via [`TextDirection`]).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct LogicalEdges {
    /// Inline start edge (left in LTR, right in RTL).
    pub inline_start: f32,
    /// Inline end edge (right in LTR, left in RTL).
    pub inline_end: f32,
    /// Block start edge (top).
    pub block_start: f32,
    /// Block end edge (bottom).
    pub block_end: f32,
}

/// Resolved physical edges `[left, right, top, bottom]`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PhysicalEdges {
    /// Physical left edge.
    pub left: f32,
    /// Physical right edge.
    pub right: f32,
    /// Physical top edge.
    pub top: f32,
    /// Physical bottom edge.
    pub bottom: f32,
}

impl LogicalEdges {
    /// Equal padding/margin on all 4 edges.
    #[must_use]
    pub const fn all(v: f32) -> Self {
        Self {
            inline_start: v,
            inline_end: v,
            block_start: v,
            block_end: v,
        }
    }

    /// Separate inline (horizontal) and block (vertical) axes.
    #[must_use]
    pub const fn axes(inline: f32, block: f32) -> Self {
        Self {
            inline_start: inline,
            inline_end: inline,
            block_start: block,
            block_end: block,
        }
    }

    /// Resolves logical edges to physical screen coordinates under `dir`.
    #[must_use]
    pub const fn resolve(self, dir: TextDirection) -> PhysicalEdges {
        match dir {
            TextDirection::Ltr => PhysicalEdges {
                left: self.inline_start,
                right: self.inline_end,
                top: self.block_start,
                bottom: self.block_end,
            },
            TextDirection::Rtl => PhysicalEdges {
                left: self.inline_end,
                right: self.inline_start,
                top: self.block_start,
                bottom: self.block_end,
            },
        }
    }
}

/// Direction-agnostic inline alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LogicalAlign {
    /// Align to inline start.
    #[default]
    Start,
    /// Center along inline axis.
    Center,
    /// Align to inline end.
    End,
}

/// Pluggable localized chrome strings for built-in VUT widgets (zero hardcoded English lock-in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VutStrings {
    /// Close dialog/toast/drawer accessible label.
    pub close: String,
    /// Cancel action label.
    pub cancel: String,
    /// Confirm action label.
    pub confirm: String,
    /// Clear input button accessible label.
    pub clear: String,
    /// Default search placeholder.
    pub search_placeholder: String,
    /// Default empty-state label.
    pub empty_results: String,
    /// Loading indicator accessible label.
    pub loading: String,
    /// Toggle switch "on" accessible state text.
    pub state_on: String,
    /// Toggle switch "off" accessible state text.
    pub state_off: String,
    /// Checkbox "mixed" accessible state text.
    pub state_mixed: String,
}

impl Default for VutStrings {
    fn default() -> Self {
        Self {
            close: String::from("Close"),
            cancel: String::from("Cancel"),
            confirm: String::from("Confirm"),
            clear: String::from("Clear"),
            search_placeholder: String::from("Search..."),
            empty_results: String::from("No matching items"),
            loading: String::from("Loading"),
            state_on: String::from("On"),
            state_off: String::from("Off"),
            state_mixed: String::from("Mixed"),
        }
    }
}
