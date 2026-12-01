use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::graph::DataType;

/// Unique identifier for a port on a node (index-based).
pub type PortId = usize;

/// Dense identifier for a node used internally in the render thread.
pub type DenseNodeId = usize;

/// Type of port (Mandatory or Optional).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum PortType {
    Mandatory,
    Optional,
}

impl PortType {
    #[must_use]
    pub const fn is_mandatory(&self) -> bool {
        matches!(self, Self::Mandatory)
    }
}

impl From<bool> for PortType {
    fn from(b: bool) -> Self {
        if b { Self::Mandatory } else { Self::Optional }
    }
}

impl From<PortType> for bool {
    fn from(p: PortType) -> Self {
        match p {
            PortType::Mandatory => true,
            PortType::Optional => false,
        }
    }
}

/// Definition of a port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct PortDefinition {
    /// Name of the port.
    pub name: String,
    /// Supported data types.
    pub data_types: Vec<DataType>,
    /// Documentation/Tooltip.
    pub documentation: String,
    /// Whether this port MUST be connected.
    pub required: PortType,
    /// The name of the group this port belongs to, if any.
    pub group: Option<String>,
    /// The index within the group, if this port belongs to a group.
    pub group_index: Option<usize>,
}

impl PortDefinition {
    pub fn new(
        name: impl Into<String>,
        data_types: Vec<DataType>,
        required: PortType,
        documentation: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            data_types,
            documentation: documentation.into(),
            required,
            group: None,
            group_index: None,
        }
    }

    #[must_use]
    pub fn with_group(mut self, group: impl Into<String>, index: usize) -> Self {
        self.group = Some(group.into());
        self.group_index = Some(index);
        self
    }
}
