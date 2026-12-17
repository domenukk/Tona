//! Unified CLAP plugin host module (`ClapHostModule`) delegating directly to
//! `tonband`'s raw `clap-sys` out-of-process sandboxed
//! [`ClapNode`](audio_engine::modules::clap_host::ClapNode) (`tonband-clap-host`).

use std::sync::{Arc, atomic::AtomicU32};

pub use audio_engine::modules::clap_host::{ClapNode, ClapState};
use bevy::prelude::*;

use crate::{
    core::{module::TonaRackModule, state::NodeState},
    impl_node_state,
};

const ICON_SVG_PATH: &str =
    "M6 7 H18 V17 H6 Z M9 7 V4 M15 7 V4 M9 17 V20 M15 17 V20 M10 12 L12 10 L14 12 L12 14 Z";

/// Supported external binary audio plugin formats recognized by file browser and plugin manager flows.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, Default, PartialEq, Eq)]
pub enum PluginFormat {
    #[default]
    CLAP,
    VST3,
    AU,
    AAX,
}

impl PluginFormat {
    /// Infers the [`PluginFormat`] from a file path extension.
    #[must_use]
    pub fn from_path(path: &std::path::Path) -> Self {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("vst3") => Self::VST3,
            Some(ext)
                if ext.eq_ignore_ascii_case("component") || ext.eq_ignore_ascii_case("au") =>
            {
                Self::AU
            }
            Some(ext)
                if ext.eq_ignore_ascii_case("aax") || ext.eq_ignore_ascii_case("aaxplugin") =>
            {
                Self::AAX
            }
            _ => Self::CLAP,
        }
    }
}

/// Persisted Bevy node state for `"CLAP Host"` nodes in `TonaRack` patches and presets.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, Component)]
pub struct ClapHostState {
    pub plugin_path: Option<String>,
    pub plugin_state: Option<Vec<u8>>,
    #[serde(default)]
    pub plugin_format: PluginFormat,
    #[serde(default)]
    pub param_mod_id: f32,
}

impl_node_state!(ClapHostState, "CLAP Host");

/// Atomic f32-bits CPU usage readout attached to active hosted plugin nodes.
#[derive(Component, Debug, Clone)]
pub struct ClapCpuUsage(pub Arc<AtomicU32>);

/// `TonaRack` module wrapper around `tonband`'s sandboxed out-of-process [`ClapNode`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ClapHostModule;

impl TonaRackModule for ClapHostModule {
    fn name(&self) -> &'static str {
        "CLAP Host"
    }

    fn category(&self) -> &'static str {
        "Plugins"
    }

    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn default_state(&self) -> Box<dyn NodeState> {
        Box::new(ClapHostState::default())
    }

    fn deserialize_state_json(&self, raw_json: &str) -> Result<Box<dyn NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<ClapHostState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(ClapNode::default())
    }

    fn spawn_audio_node_with_state(
        &self,
        node_data: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn audio_engine::graph::GraphNode> {
        let Some(data) = node_data else {
            return self.spawn_audio_node();
        };

        let typed_state = data.state.as_any().downcast_ref::<ClapHostState>();
        let resolved_path = data
            .metadata
            .get::<crate::core::metadata::FilePath>()
            .map(|fp| fp.0.to_string_lossy().to_string())
            .or_else(|| typed_state.and_then(|st| st.plugin_path.clone()));

        let mut node = match resolved_path.as_deref() {
            Some(path) if !path.is_empty() => ClapNode::new(path),
            _ => ClapNode::default(),
        };

        if let Some(st) = typed_state {
            node.param_mod_id = st.param_mod_id;
        }

        let persisted_bytes = data
            .metadata
            .get::<crate::core::metadata::PluginState>()
            .map(|ps| ps.0.as_slice())
            .or_else(|| typed_state.and_then(|st| st.plugin_state.as_deref()));
        if let Some(bytes) = persisted_bytes
            && !bytes.is_empty()
            && let Err(err) = node.load_state(bytes)
        {
            bevy::log::warn!("CLAP Host failed to restore persisted plugin state: {err}");
        }

        Box::new(node)
    }

    fn setup_node_entity(&self, commands: &mut Commands, entity: Entity) {
        commands.entity(entity).insert(ClapHostState::default());
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state_meta) = node_data
            .metadata
            .get::<crate::core::metadata::PluginState>()
        {
            let path_meta = node_data.metadata.get::<crate::core::metadata::FilePath>();
            let format = path_meta
                .as_ref()
                .map_or(PluginFormat::CLAP, |p| PluginFormat::from_path(&p.0));
            commands.entity(entity).insert(ClapHostState {
                plugin_path: path_meta.map(|p| p.0.to_string_lossy().to_string()),
                plugin_state: Some(state_meta.0.clone()),
                plugin_format: format,
                param_mod_id: 0.0,
            });
        } else if let Some(path_meta) = node_data.metadata.get::<crate::core::metadata::FilePath>()
        {
            commands.entity(entity).insert(ClapHostState {
                plugin_path: Some(path_meta.0.to_string_lossy().to_string()),
                plugin_state: None,
                plugin_format: PluginFormat::from_path(&path_meta.0),
                param_mod_id: 0.0,
            });
        } else if let Some(state) = node_data.state.as_any().downcast_ref::<ClapHostState>() {
            commands.entity(entity).insert(state.clone());
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn register_metadata(&self) {
        use serde_anymap::serdeany::RegistryBuilder;
        // SAFETY: Registering metadata types into `serde_anymap` during single-threaded module setup.
        unsafe {
            RegistryBuilder::register::<crate::core::metadata::FilePath>();
            RegistryBuilder::register::<crate::core::metadata::PluginState>();
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(ClapNode::NODE_DOC, self.name())
    }
}
