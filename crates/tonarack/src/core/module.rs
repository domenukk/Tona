use audio_engine::graph::GraphNode;
use bevy::prelude::*;

/// Trait defining a Tona module's capabilities.
pub trait TonaRackModule: Send + Sync + std::fmt::Debug + 'static {
    /// Returns the module's unique name.
    fn name(&self) -> &'static str;
    /// Returns the module's category for UI organization.
    fn category(&self) -> &'static str;
    /// Returns a standard SVG path (`d="..."` in a `0 0 24 24` viewBox) depicting this module
    /// for high-resolution display in the module browser list and minimap.
    fn icon_svg_path(&self) -> &'static str;
    /// Spawns a new audio processor node for this module.
    fn spawn_audio_node(&self) -> Box<dyn GraphNode>;
    /// Applies persisted state from `node_data` onto an existing audio processor node.
    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
    }
    fn spawn_audio_node_with_state(
        &self,
        node_data: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn GraphNode> {
        let mut node = self.spawn_audio_node();
        if let Some(data) = node_data {
            self.apply_state_to_audio_node(node.as_mut(), data);
        }
        node
    }
    /// Returns the default state for a new instance of this module node.
    fn default_state(&self) -> Box<dyn crate::core::state::NodeState>;
    /// Deserializes this module's concrete `NodeState` from a JSON object string
    /// without relying on `typetag`/`inventory` linker constructors.
    ///
    /// # Errors
    /// Returns an error message when `raw_json` cannot be deserialized into this module's state.
    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_unit_node_state(raw_json, self.default_state())
    }
    /// Use this to build the specific UI for this module.
    /// The parent entity is the content container of the node.
    fn build_ui(&self, commands: &mut Commands, parent: Entity);
    /// Optional hook to attach module-specific components (e.g., visualization
    /// streams, `PendingProcessor`, or custom buffers) to the root node entity
    /// when the node is spawned.
    fn setup_node_entity(&self, _: &mut Commands, _: Entity) {}
    /// Optional hook to restore/hydrate node state from persisted data.
    fn hydrate_node(&self, _: &mut Commands, _: Entity, _: &crate::core::state::NodeData) {}
    /// Registers any custom metadata types used by this module for persistence.
    /// This is called once at application startup to ensure Serde knows about these types.
    /// Default implementation does nothing.
    fn register_metadata(&self) {}
    /// Returns the help text (documentation) for this module.
    /// Typically implemented using `include_str!`.
    fn documentation(&self) -> &'static str;
    /// Optional hook to register Bevy systems for this module.
    fn plugin(&self, _: &mut App) {}
    /// Optional hook called when a wire is connected to this node.
    fn on_wire_added(
        &self,
        _: &mut Commands,
        _: Entity,
        _: crate::audio::graph::NodeId,
        _: &audio_engine::graph::NodeDefinition,
        _: &crate::audio::graph::Wire,
    ) {
    }
    /// Optional hook called when a wire is disconnected from this node.
    fn on_wire_removed(
        &self,
        _: &mut Commands,
        _: Entity,
        _: crate::audio::graph::NodeId,
        _: &audio_engine::graph::NodeDefinition,
        _: &crate::audio::graph::Wire,
    ) {
    }
}

/// Generates a simple `TonaRackModule` implementation with no custom logic.
///
/// This macro eliminates boilerplate for modules that use the standard
/// `build_automatic_ui` builder and whose audio node and state both implement
/// `Default`.
///
/// # Arguments
///
/// * `$module`   – Name of the Bevy-side module struct (e.g. `DelayModule`).
/// * `$node`     – Audio-engine node type (must implement `Default` + `GraphNode`).
/// * `$state`    – Audio-engine state type (must implement `Default` + `NodeState`).
/// * `$name`     – Human-readable UI name (string literal, e.g. `"Delay"`).
/// * `$category` – Category for the module browser (string literal, e.g. `"Effect"`).
/// * `$doc`      – Documentation expression: either `$Node::NODE_DOC` or a string literal.
/// * `$icon_svg` – High-resolution `0 0 24 24` SVG path (`d="..."`) expression for the module icon.
///
/// # Example
///
/// ```text
/// define_simple_module!(DelayModule, DelayNode, DelayState, "Delay", "Effect", DelayNode::NODE_DOC, ICON_SVG_PATH);
/// ```
#[macro_export]
macro_rules! define_simple_module {
    (
        $module:ident,
        $node:ty,
        $state:ty,
        $name:literal,
        $category:literal,
        $doc:expr,
        $icon_svg:expr $(,)?
    ) => {
        #[derive(Debug, Default)]
        pub struct $module;

        impl $crate::core::module::TonaRackModule for $module {
            fn name(&self) -> &'static str {
                $name
            }

            fn category(&self) -> &'static str {
                $category
            }

            fn icon_svg_path(&self) -> &'static str {
                $icon_svg
            }

            fn default_state(&self) -> Box<dyn $crate::core::state::NodeState> {
                Box::new(<$state>::default())
            }

            fn deserialize_state_json(
                &self,
                raw_json: &str,
            ) -> Result<Box<dyn $crate::core::state::NodeState>, String> {
                $crate::core::state_serde::deserialize_typed_node_state::<$state>($name, raw_json)
            }

            fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
                Box::new(<$node>::default())
            }

            fn documentation(&self) -> &'static str {
                $crate::resolve_embedded_module_doc($doc, $name)
            }

            fn build_ui(
                &self,
                commands: &mut bevy::prelude::Commands,
                parent: bevy::prelude::Entity,
            ) {
                $crate::ui::auto_builder::build_automatic_ui(
                    commands,
                    parent,
                    self.spawn_audio_node().as_ref(),
                );
            }
        }
    };
}

#[derive(Resource, Default, Debug)]
/// Registry of all available modules.
pub struct ModuleRegistry {
    /// Map of module names to module instances.
    pub modules: std::collections::HashMap<String, Box<dyn TonaRackModule>>,
    /// Maps alternative names (e.g. serde/engine names) to their canonical UI name.
    aliases: std::collections::HashMap<String, String>,
}

impl ModuleRegistry {
    /// Registers a module type using its default constructor.
    ///
    /// The module is stored under its UI name (`TonaRackModule::name()`).
    /// If the engine/serde name (`default_state().module_name()`) or `typetag` tag differs,
    /// an alias is also registered so lookups work with any canonical or serialized name.
    pub fn register<T: TonaRackModule + Default>(&mut self) {
        self.register_instance(T::default());
    }

    /// Registers an alias for a module name.
    pub fn register_alias(&mut self, alias: &str, canonical: &str) {
        self.aliases
            .insert(alias.to_string(), canonical.to_string());
    }

    /// Registers a specific instance of a module.
    ///
    /// Also registers the serde/engine name and `typetag` tag name as aliases if they differ.
    pub fn register_instance<T: TonaRackModule>(&mut self, instance: T) {
        let ui_name = instance.name().to_string();
        let default_state = instance.default_state();
        let serde_name = default_state.module_name().to_string();
        if serde_name != ui_name {
            self.aliases.insert(serde_name, ui_name.clone());
        }
        #[cfg(feature = "std")]
        {
            let tag_name = default_state.typetag_name().to_string();
            if tag_name != ui_name {
                self.aliases.insert(tag_name, ui_name.clone());
            }
        }
        self.modules.insert(ui_name, Box::new(instance));
    }

    /// Retrieves a module by name (UI name, serde/engine alias, or compact alphanumeric match).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&dyn TonaRackModule> {
        if let Some(exact) = self.modules.get(name).or_else(|| {
            self.aliases
                .get(name)
                .and_then(|canonical| self.modules.get(canonical))
        }) {
            return Some(exact.as_ref());
        }
        let target_compact: String = name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if target_compact.is_empty() {
            return None;
        }
        self.modules
            .iter()
            .find(|(key, _)| {
                key.chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_lowercase())
                    .eq(target_compact.chars())
            })
            .map(|(_, module)| module.as_ref())
    }

    /// Spawns an audio node by module name.
    #[must_use]
    pub fn spawn_audio_node(&self, name: &str) -> Option<Box<dyn GraphNode>> {
        self.get(name).map(TonaRackModule::spawn_audio_node)
    }

    /// Spawns default state by module name.
    #[must_use]
    pub fn spawn_default_state(
        &self,
        name: &str,
    ) -> Option<Box<dyn crate::core::state::NodeState>> {
        self.get(name).map(TonaRackModule::default_state)
    }

    /// Deserializes a concrete `NodeState` for `name` from `raw_json` without `typetag`/`inventory`.
    ///
    /// # Errors
    /// Returns an error if `name` is not registered in this `ModuleRegistry` or if `raw_json`
    /// fails typed state deserialization for that module.
    pub fn deserialize_state_json(
        &self,
        name: &str,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        let module = self.get(name).ok_or_else(|| {
            format!("Unknown module type '{name}' (not registered in ModuleRegistry)")
        })?;
        module.deserialize_state_json(raw_json)
    }
}

#[derive(Component, Debug, Clone)]
/// Component identifying the module type of a node.
pub struct ModuleTypeComponent(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    // Lightweight mock module for registry testing.
    #[derive(Debug, Default)]
    struct MockModule;

    impl TonaRackModule for MockModule {
        fn name(&self) -> &'static str {
            "MockModule"
        }
        fn category(&self) -> &'static str {
            "Test"
        }
        fn icon_svg_path(&self) -> &'static str {
            "M4 12 L12 4 L20 12 L12 20 Z"
        }
        fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
            Box::new(MockGraphNode)
        }
        fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
            // Use EmptyNodeState whose module_name() returns "Empty",
            // which differs from the UI name "MockModule" — exercises alias logic.
            Box::new(crate::core::empty_state::EmptyNodeState)
        }
        fn build_ui(&self, _: &mut Commands, _: Entity) {}
        fn documentation(&self) -> &'static str {
            "Mock module for tests"
        }
    }

    #[derive(Debug, Clone)]
    struct MockGraphNode;

    impl GraphNode for MockGraphNode {
        audio_engine::impl_graph_node_as_any!();
        fn definition(&self) -> audio_engine::graph::NodeDefinition {
            audio_engine::graph::NodeDefinition {
                name: "MockGraphNode".into(),
                inputs: vec![],
                outputs: vec![],
            }
        }
        fn process_buffer(
            &mut self,
            _: audio_engine::graph::DataBatch,
            _: usize,
            _: &mut audio_engine::graph::AudioBufferPool,
            _: &audio_engine::graph::ProcessContext,
        ) -> audio_engine::graph::DataBatch {
            audio_engine::graph::DataBatch::new(Vec::new())
        }
    }

    #[test]
    fn test_registry_register_and_get() {
        let mut registry = ModuleRegistry::default();
        registry.register::<MockModule>();
        let module = registry.get("MockModule");
        assert!(module.is_some(), "should find module by UI name");
        assert_eq!(module.unwrap().name(), "MockModule");
    }

    #[test]
    fn test_registry_alias_lookup() {
        let mut registry = ModuleRegistry::default();
        registry.register::<MockModule>();
        // MockModule's default_state().module_name() returns "Empty",
        // which is registered as an alias for "MockModule".
        let module = registry.get("Empty");
        assert!(module.is_some(), "should find module by alias (serde name)");
        assert_eq!(module.unwrap().name(), "MockModule");
    }

    #[test]
    fn test_registry_get_nonexistent_returns_none() {
        let registry = ModuleRegistry::default();
        assert!(registry.get("NonExistent").is_none());
    }

    #[test]
    fn test_registry_spawn_audio_node() {
        let mut registry = ModuleRegistry::default();
        registry.register::<MockModule>();
        let node = registry.spawn_audio_node("MockModule");
        assert!(node.is_some(), "should spawn audio node");
        assert_eq!(node.unwrap().definition().name, "MockGraphNode");
    }

    #[test]
    fn test_registry_spawn_default_state() {
        let mut registry = ModuleRegistry::default();
        registry.register::<MockModule>();
        let state = registry.spawn_default_state("MockModule");
        assert!(state.is_some(), "should spawn default state");
        assert_eq!(state.unwrap().module_name(), "Empty");
    }

    #[test]
    fn test_registry_register_instance() {
        let mut registry = ModuleRegistry::default();
        registry.register_instance(MockModule);
        assert!(registry.get("MockModule").is_some());
    }

    #[test]
    fn test_module_type_component_debug() {
        let comp = ModuleTypeComponent("Oscillator".to_string());
        let debug = format!("{comp:?}");
        assert!(debug.contains("Oscillator"));
    }

    #[test]
    fn test_registry_category() {
        let mut registry = ModuleRegistry::default();
        registry.register::<MockModule>();
        let module = registry.get("MockModule").unwrap();
        assert_eq!(module.category(), "Test");
    }
}
