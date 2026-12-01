use audio_engine::data_model::NodeState;
use serde::{Deserialize, Serialize};

use crate::core::state::NodeMetadata;

/// Represents a saved preset for a plugin or node.
#[derive(Debug, Serialize, Deserialize)]
pub struct PluginPreset {
    /// The name of the preset.
    pub name: String,
    /// The type of the plugin this preset belongs to.
    pub plugin_type: String,
    /// The state of the plugin.
    pub state: Box<dyn NodeState>,
    /// The metadata associated with the node.
    pub metadata: NodeMetadata,
}

impl PluginPreset {
    /// Creates a new `PluginPreset`.
    #[must_use]
    pub fn new(
        name: String,
        plugin_type: String,
        state: Box<dyn NodeState>,
        metadata: NodeMetadata,
    ) -> Self {
        Self {
            name,
            plugin_type,
            state,
            metadata,
        }
    }
}

impl PluginPreset {
    /// # Errors
    /// Returns an error if serialization fails or the file cannot be written.
    pub fn save_to_file<P: AsRef<std::path::Path>>(
        &self,
        path: P,
    ) -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let json = serde_json::to_string_pretty(self)?;
        let mut file = std::fs::File::create(path)?;
        file.write_all(json.as_bytes())?;
        Ok(())
    }

    /// # Errors
    /// Returns an error if the file cannot be read or deserialization fails.
    pub fn load_from_file<P: AsRef<std::path::Path>>(
        path: P,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        use std::io::Read;
        let mut file = std::fs::File::open(path)?;
        let mut json = String::new();
        file.read_to_string(&mut json)?;
        let preset = serde_json::from_str(&json)?;
        Ok(preset)
    }
}
