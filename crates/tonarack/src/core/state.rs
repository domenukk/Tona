use std::collections::HashMap;

pub use audio_engine::data_model::NodeState;
use bevy::prelude::*;
use fast_rands::StdRand;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Wrapper around `SerdeAnyMap` to enforce Send + Sync.
#[derive(Debug, Default)]
#[cfg_attr(feature = "std", derive(Serialize, Deserialize))]
pub struct NodeMetadata(pub serde_anymap::serdeany::SerdeAnyMap);

// SAFETY: NodeMetadata wraps SerdeAnyMap which is only accessed from the main Bevy thread.
// We guarantee single-threaded access through Bevy's ECS scheduling, and the insert method
// only allows types that are Send + Sync.
#[expect(
    clippy::non_send_fields_in_send_ty,
    reason = "SAFETY above: SerdeAnyMap is only accessed from the main Bevy thread and insert() requires Send + Sync values"
)]
// SAFETY: SerdeAnyMap is only accessed from the main Bevy thread (single-threaded
// via ECS scheduling) and insert() only accepts Send + Sync values.
unsafe impl Send for NodeMetadata {}
// SAFETY: NodeMetadata is only accessed through Bevy's synchronized resource system,
// and all contained types are required to be Send + Sync via the insert method.
unsafe impl Sync for NodeMetadata {}

impl NodeMetadata {
    /// Creates a new empty metadata map.
    #[must_use]
    pub fn new() -> Self {
        Self(serde_anymap::serdeany::SerdeAnyMap::new())
    }

    /// Inserts a value into the map.
    pub fn insert<T: serde_anymap::serdeany::SerdeAny + Send + Sync>(&mut self, value: T) {
        self.0.insert(value);
    }

    /// Retrieves a reference to a value by type.
    #[must_use]
    pub fn get<T: serde_anymap::serdeany::SerdeAny + Send + Sync>(&self) -> Option<&T> {
        self.0.get::<T>()
    }

    /// Returns true if the map is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Removes a value from the map by type.
    pub fn remove<T: serde_anymap::serdeany::SerdeAny + Send + Sync>(&mut self) -> Option<T> {
        self.0.remove::<T>().map(|b| *b)
    }
}

// Custom insert/get methods ensure Send + Sync types are used.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct XYPadDef {
    pub name: String,
    pub x_macro: String,
    pub y_macro: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MacroDef {
    pub target_node: Uuid,
    pub target_param: String,
    pub min: f32,
    pub max: f32,
}

/// Persistent metadata for a user-created visual/logical module cluster (`NodeData::group_id`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeGroupDef {
    /// Stable group identifier referenced by member [`NodeData::group_id`] entries.
    pub id: Uuid,
    /// Human-readable group header title (for example `"Group 1"`).
    pub name: String,
    /// Accent color swatch index (`0..4`).
    #[serde(default)]
    pub accent_index: u8,
}

/// Main application state resource using persistent data models.
#[derive(Resource, Debug)]
#[cfg_attr(feature = "std", derive(Serialize, Deserialize))]
pub struct TonaRackState {
    /// Map of global settings/states by module/category name.
    /// Key: "`GlobalSettings`", "`MixerState`", etc.
    /// Value: `Box<dyn NodeState>` (Any)
    pub globals: HashMap<String, Box<dyn NodeState>>,
    /// Global random number generator for deterministic behavior.
    #[cfg_attr(feature = "std", serde(skip, default = "default_rng"))]
    pub rng: StdRand,

    /// Dynamic graph nodes.
    pub nodes: HashMap<Uuid, NodeData>,

    /// Connections between nodes.
    pub wires: Vec<WireData>,

    /// View state (pan/zoom of the editor world).
    #[cfg_attr(feature = "std", serde(default))]
    pub view: ViewData,

    /// Explicitly defined XY pads.
    #[cfg_attr(feature = "std", serde(default))]
    pub xy_pads: Vec<XYPadDef>,

    /// Macro definitions.
    #[cfg_attr(feature = "std", serde(default))]
    pub macros: HashMap<String, MacroDef>,

    /// Named multi-node visual/logical clusters referenced by [`NodeData::group_id`].
    #[cfg_attr(
        feature = "std",
        serde(default, skip_serializing_if = "HashMap::is_empty")
    )]
    pub groups: HashMap<Uuid, NodeGroupDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
/// Data representing the visual state of the editor (pan and zoom).
pub struct ViewData {
    /// The translation of the editor content.
    pub translation: Vec3,
    /// The scale (zoom) of the editor content.
    pub scale: Vec3,
}

impl Default for ViewData {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

#[derive(Debug)]
#[cfg_attr(feature = "std", derive(Serialize, Deserialize))]
/// Data structure for persisting a node, including its functional state and UI position.
pub struct NodeData {
    /// The inner functional state of the node.
    pub state: Box<dyn NodeState>,
    /// The name of the node, primarily used for macros and dynamic UI discovery.
    #[cfg_attr(
        feature = "std",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub name: Option<String>,
    /// The visual position on the canvas.
    #[cfg_attr(feature = "std", serde(default))]
    pub position: Vec2,
    /// Generic metadata for typed node state (e.g. plugin paths, knob values).
    #[cfg_attr(
        feature = "std",
        serde(default, skip_serializing_if = "NodeMetadata::is_empty")
    )]
    pub metadata: NodeMetadata,
    /// An optional group UUID identifying if this node belongs to a Visual Cluster.
    #[cfg_attr(
        feature = "std",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub group_id: Option<Uuid>,
    // Future: size, optional metadata?
}

impl NodeData {
    /// Deserializes a `NodeData` JSON payload via `ModuleRegistry` without `typetag`/`inventory`.
    ///
    /// # Errors
    /// Returns an error if the JSON is malformed or the module type is unknown/invalid.
    pub fn from_json_with_registry(
        json: &str,
        registry: &crate::core::module::ModuleRegistry,
    ) -> Result<Self, String> {
        crate::core::state_serde::node_data_from_json_with_registry(json, registry)
    }
}

fn default_rng() -> StdRand {
    StdRand::new()
}

impl Default for TonaRackState {
    fn default() -> Self {
        Self::new_default()
    }
}

impl TonaRackState {
    /// Deserializes a `TonaRackState` JSON payload via `ModuleRegistry` without `typetag`/`inventory`.
    ///
    /// # Errors
    /// Returns an error if the JSON is malformed or any global or node state fails deserialization.
    pub fn from_json_with_registry(
        json: &str,
        registry: &crate::core::module::ModuleRegistry,
    ) -> Result<Self, String> {
        crate::core::state_serde::tonarack_state_from_json_with_registry(json, registry)
    }

    /// Retrieves a global state component by type.
    #[must_use]
    pub fn get_global<T: NodeState + Default + 'static>(&self) -> Option<&T> {
        // Module names are accessed via an instance of the type (T: Default).
        let temp = T::default();
        let name = temp.module_name();
        self.globals
            .get(name)
            .and_then(|boxed| boxed.as_any().downcast_ref::<T>())
    }

    /// Retrieves a mutable global state component by type.
    pub fn get_global_mut<T: NodeState + Default + 'static>(&mut self) -> Option<&mut T> {
        let temp = T::default();
        let name = temp.module_name();
        self.globals
            .get_mut(name)
            .and_then(|boxed| boxed.as_any_mut().downcast_mut::<T>())
    }

    /// Inserts a global state component
    pub fn insert_global(&mut self, state: Box<dyn NodeState>) {
        self.globals.insert(state.module_name().to_string(), state);
    }
}

// We need to implement Default manually or provide a setup method because standard Default for AnyMap is empty.
// But we want a "Default Project".
impl TonaRackState {
    /// Creates a new default project state with standard globals.
    #[must_use]
    pub fn new_default() -> Self {
        bevy::log::debug!("TonaRackState::new_default() START");
        let mut globals = HashMap::new();

        // Helper to insert global
        let mut insert_global = |state: Box<dyn NodeState>| {
            globals.insert(state.module_name().to_string(), state);
        };

        insert_global(Box::<crate::core::data_model::GlobalSettings>::default());
        insert_global(Box::<crate::core::data_model::SequencerState>::default());
        insert_global(Box::<crate::core::data_model::SynthState>::default());
        insert_global(Box::<audio_engine::data_model::arranger::ArrangerState>::default());
        #[cfg(feature = "all_nodes")]
        insert_global(Box::<audio_engine::modules::timeline::TimelineState>::default());

        bevy::log::debug!("TonaRackState::new_default() END");
        Self {
            globals,
            rng: StdRand::new(),
            nodes: HashMap::new(),
            wires: Vec::new(),
            view: ViewData::default(),
            xy_pads: Vec::new(),
            macros: HashMap::new(),
            groups: HashMap::new(),
        }
    }
}

/// Global project state wrapping application state with metadata.
#[derive(Resource, Debug)]
#[cfg_attr(feature = "std", derive(Serialize, Deserialize))]
pub struct ProjectState {
    /// Project name.
    pub name: String,
    /// Project version.
    pub version: String,
    /// Inner application state.
    pub data: TonaRackState,
}

impl ProjectState {
    /// Deserializes a `ProjectState` JSON payload via `ModuleRegistry` without `typetag`/`inventory`.
    ///
    /// # Errors
    /// Returns an error if the JSON is malformed or inner `TonaRackState` deserialization fails.
    pub fn from_json_with_registry(
        json: &str,
        registry: &crate::core::module::ModuleRegistry,
    ) -> Result<Self, String> {
        crate::core::state_serde::project_state_from_json_with_registry(json, registry)
    }
}

impl Default for ProjectState {
    fn default() -> Self {
        Self {
            name: "New Project".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            data: TonaRackState::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
/// Data representing a wire connection between nodes.
pub struct WireData {
    /// source node UUID.
    pub source_node: Uuid,
    /// Source port name.
    pub source_port: String,
    /// Destination node UUID.
    pub dest_node: Uuid,
    /// Destination port name.
    pub dest_port: String,
    /// Wire color.
    #[serde(default = "default_wire_color")]
    pub color: LinearRgba,
}

const fn default_wire_color() -> LinearRgba {
    LinearRgba::WHITE
}

impl ProjectState {
    /// Dependency Graph Crawler: Scans the entire project graph to identify all external assets.
    #[must_use]
    pub fn crawl_external_assets(&self) -> std::vec::Vec<String> {
        let mut assets = std::collections::HashSet::new();
        for state in self.data.globals.values() {
            for asset in state.get_external_assets() {
                assets.insert(asset);
            }
        }
        for node in self.data.nodes.values() {
            for asset in node.state.get_external_assets() {
                assets.insert(asset);
            }
        }
        assets.into_iter().collect()
    }

    /// "Collect All and Save" Feature: copies all identified external assets into a unified folder.
    ///
    /// # Errors
    /// Returns an error if directory creation, file copy, or I/O operations fail.
    pub fn collect_all_and_save(&mut self, target_dir: &std::path::Path) -> std::io::Result<()> {
        let assets = self.crawl_external_assets();
        let assets_dir = target_dir.join("Assets");
        if !assets_dir.exists() {
            std::fs::create_dir_all(&assets_dir)?;
        }

        for path_str in assets {
            let path = std::path::Path::new(&path_str);
            if path.exists()
                && path.is_file()
                && let Some(file_name) = path.file_name()
            {
                let dest_path = assets_dir.join(file_name);
                std::fs::copy(path, &dest_path)?;

                let dest_str = dest_path.to_string_lossy().to_string();
                for state in self.data.globals.values_mut() {
                    state.set_external_asset(&path_str, &dest_str);
                }
                for node in self.data.nodes.values_mut() {
                    node.state.set_external_asset(&path_str, &dest_str);
                }
            }
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "all_nodes"))]
mod tests {
    use audio_engine::{
        data_model::arranger::{ArrangerState, Clip, ClipData, WarpMode},
        modules::convolution::ConvolutionState,
    };

    use super::*;

    #[test]
    fn test_crawl_external_assets() {
        let mut project = ProjectState::default();

        let mut arranger = ArrangerState::default();
        arranger.clips.push(Clip {
            start_beat: 0.0,
            length_beats: 1.0,
            start_bar: 0,
            length_bars: 1,
            track_target: 0,
            data: ClipData::String("test_audio.wav".to_string()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::default(),
            warp_markers: vec![],
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: vec![],
        });
        project.data.insert_global(Box::new(arranger));

        let conv = ConvolutionState {
            ir_path: Some("test_ir.wav".to_string()),
            ..Default::default()
        };

        let node_id = Uuid::new_v4();
        project.data.nodes.insert(
            node_id,
            NodeData {
                state: Box::new(conv),
                position: Vec2::ZERO,
                metadata: NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        let assets = project.crawl_external_assets();
        assert_eq!(assets.len(), 2);
        assert!(assets.contains(&"test_audio.wav".to_string()));
        assert!(assets.contains(&"test_ir.wav".to_string()));
    }

    #[test]
    fn test_collect_all_and_save() {
        let temp_dir = tempfile::tempdir().unwrap();
        let source_audio = temp_dir.path().join("test_audio.wav");
        let source_ir = temp_dir.path().join("test_ir.wav");
        std::fs::write(&source_audio, "dummy").unwrap();
        std::fs::write(&source_ir, "dummy").unwrap();

        let mut project = ProjectState::default();

        let mut arranger = ArrangerState::default();
        arranger.clips.push(Clip {
            start_beat: 0.0,
            length_beats: 1.0,
            start_bar: 0,
            length_bars: 1,
            track_target: 0,
            data: ClipData::String(source_audio.to_string_lossy().to_string()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::default(),
            warp_markers: vec![],
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: vec![],
        });
        project.data.insert_global(Box::new(arranger));

        let conv = ConvolutionState {
            ir_path: Some(source_ir.to_string_lossy().to_string()),
            ..Default::default()
        };

        let node_id = Uuid::new_v4();
        project.data.nodes.insert(
            node_id,
            NodeData {
                state: Box::new(conv),
                position: Vec2::ZERO,
                metadata: NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        let target_dir = temp_dir.path().join("SavedProject");
        project.collect_all_and_save(&target_dir).unwrap();

        let assets_dir = target_dir.join("Assets");
        assert!(assets_dir.exists());
        assert!(assets_dir.join("test_audio.wav").exists());
        assert!(assets_dir.join("test_ir.wav").exists());

        let crawled = project.crawl_external_assets();
        for asset in crawled {
            assert!(
                asset.contains("Assets/test_audio.wav")
                    || asset.contains("Assets/test_ir.wav")
                    || asset.contains("Assets\\test_audio.wav")
                    || asset.contains("Assets\\test_ir.wav")
            );
        }
    }
}
