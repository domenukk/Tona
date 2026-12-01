//! Strongly-typed error types for [`super::EmbeddedModularGraph`] topology and catalog helpers.

use alloc::string::String;
use core::fmt;

/// Strongly-typed `no_std`-compatible error returned by ergonomic [`super::EmbeddedModularGraph`]
/// patching helpers such as [`super::EmbeddedModularGraph::chain`].
///
/// # Examples
///
/// ```
/// use tonband::{EmbeddedGraphError, EmbeddedModularGraph};
///
/// let mut graph = EmbeddedModularGraph::new(48_000.0);
/// assert_eq!(graph.chain(&[]), Err(EmbeddedGraphError::EmptyChain));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbeddedGraphError {
    /// No stages were supplied to [`super::EmbeddedModularGraph::chain`].
    EmptyChain,
    /// A `node_id` already exists in the graph or appeared multiple times in a chain.
    DuplicateNodeId {
        /// Conflicting caller-assigned node identifier.
        node_id: u32,
    },
    /// A module type name was empty or contained only whitespace.
    EmptyModuleType {
        /// Node identifier associated with the empty module type string.
        node_id: u32,
    },
    /// The requested module name (or alias) is not registered in [`crate::modules::ModuleRegistry`].
    UnknownModule {
        /// Node identifier for which instantiation failed.
        node_id: u32,
        /// Trimmed module name supplied by the caller.
        module_type: String,
    },
    /// A referenced `node_id` has not been spawned in the graph.
    NodeNotFound {
        /// Missing node identifier.
        node_id: u32,
    },
    /// An input or output port could not be resolved on `node_id`.
    InvalidPort {
        /// Node identifier whose port lookup failed.
        node_id: u32,
        /// Requested port identifier.
        port: String,
        /// Detailed diagnostic describing why port resolution failed.
        message: String,
    },
    /// Compiling the updated graph topology failed.
    Topology {
        /// Detailed topology compiler error message.
        message: String,
    },
}

impl fmt::Display for EmbeddedGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChain => {
                f.write_str("EmbeddedModularGraph::chain requires at least one stage")
            }
            Self::DuplicateNodeId { node_id } => {
                write!(f, "Duplicate node ID {node_id} in EmbeddedModularGraph")
            }
            Self::EmptyModuleType { node_id } => {
                write!(f, "Module type must not be empty for node {node_id}")
            }
            Self::UnknownModule {
                node_id,
                module_type,
            } => write!(
                f,
                "Unknown tonband module '{module_type}' for node {node_id}"
            ),
            Self::NodeNotFound { node_id } => write!(f, "Node {node_id} has not been spawned"),
            Self::InvalidPort { message, .. } | Self::Topology { message } => f.write_str(message),
        }
    }
}

impl core::error::Error for EmbeddedGraphError {}
