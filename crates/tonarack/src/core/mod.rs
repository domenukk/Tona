//! Core application types: data models, events, and state management.

/// Data models and state structures.
pub mod data_model;
/// Empty state type for modules that don't require persistence.
pub mod empty_state;
/// Application events.
pub mod events;
/// Event handlers.
pub mod handlers;

/// Metadata types for nodes.
pub mod metadata;
/// Trait definitions for modules.
pub mod module;
/// Plugin preset management.
#[cfg(feature = "std")]
pub mod preset;
/// Resource loading and management.
pub mod resources;
/// Global application state.
pub mod state;
/// Registry-driven `wasm32`-safe state deserialization.
pub mod state_serde;
