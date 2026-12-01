//! UI interaction handlers for nodes, ports, and wires.
//!
//! Manages drag, click, hover, and selection interactions
//! within the node graph editor.

/// Node interaction logic (drag, click, physics).
pub mod node;
/// Port interaction logic (hover, connect).
pub mod port;
/// Wire interaction logic (click, select).
pub mod wire;

// Re-export common types
pub use crate::ui::interaction::{GraphInteractions, InteractionMode, InteractionState};
