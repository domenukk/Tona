//! Pure `#![no_std]` serializable UI persistence state model (`VutStateData`).

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Pure serializable UI persistence model shared across embedded, desktop, web, and mobile targets.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct VutStateData {
    /// Floating/docked window geometries keyed by persistent window key.
    pub windows: BTreeMap<String, SerializedWindow>,
    /// Widget values keyed by persistent control key.
    pub values: BTreeMap<String, SerializedValue>,
    /// Split-pane divider ratios keyed by persistent pane key.
    pub split_panes: BTreeMap<String, SerializedSplitPane>,
}

/// Serialized floating/docked window geometry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SerializedWindow {
    /// Whether the window is currently visible.
    pub is_open: bool,
    /// Minimum width in logical px.
    pub min_width: f32,
    /// Minimum height in logical px.
    pub min_height: f32,
    /// Optional dock slot identifier.
    pub dock_target: Option<String>,
    /// Floating X coordinate in logical px.
    pub pos_x: Option<f32>,
    /// Floating Y coordinate in logical px.
    pub pos_y: Option<f32>,
}

/// Serialized split-pane flex weights.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SerializedSplitPane {
    /// Flex grow factor per pane segment.
    pub segment_flex_grows: Vec<f32>,
}

/// Typed persistent widget value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SerializedValue {
    /// Continuous numeric value (`Slider`, `Fader`, `Encoder`).
    Float(f32),
    /// Boolean value (`Checkbox`, `ToggleSwitch`).
    Bool(bool),
    /// Selected index (`Tabs`, `RadioGroup`, `FilterBar`, `Select`).
    Usize(usize),
    /// Textual value (`TextInput`, `TextArea`, active theme ID).
    String(String),
}
