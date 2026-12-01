use bevy::prelude::*;

use crate::impl_node_state;

#[derive(Debug, Clone, Default)]
pub struct ClapHostModule;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, Default, PartialEq, Eq)]
pub enum PluginFormat {
    #[default]
    CLAP,
    VST3,
    AU,
    AAX,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, Component)]
pub struct ClapHostState {
    pub plugin_path: Option<String>,
    pub plugin_state: Option<Vec<u8>>,
    pub plugin_format: PluginFormat,
}

#[derive(Debug, Clone, Component)]
pub struct ClapParam {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub value: f64,
}

#[derive(Component, Debug)]
pub struct ClapParamSlider {
    pub param_entity: Entity,
}

impl_node_state!(ClapHostState, "CLAP Host");

#[derive(Component, Debug)]
pub struct ClapParamsUiContainer;

#[derive(Resource, Clone, Debug)]
pub struct ClapParamUpdateSender(pub crossbeam_channel::Sender<(u64, u32, f64)>);

#[derive(Resource, Debug)]
pub struct ClapParamUpdateReceiver(pub crossbeam_channel::Receiver<(u64, u32, f64)>);

#[derive(Component, Debug)]
pub struct ParamFillBar(pub Entity);

#[derive(Component, Debug)]
pub struct ParamValueLabel(pub Entity);

#[derive(Component, Debug)]
pub struct LoadPluginButton;

#[derive(Component, Debug)]
pub struct LoadPluginLabel;

#[derive(Component, Debug)]
pub struct PluginStatusLabel;

#[derive(Component, Debug)]
pub struct OpenEditorButton;

#[derive(Component, Debug)]
pub struct ClapABToggleButton;

#[derive(Component, Debug)]
pub struct ClapPresetAState(pub Vec<u8>);

impl std::ops::Deref for ClapPresetAState {
    type Target = Vec<u8>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ClapPresetAState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<Vec<u8>> for ClapPresetAState {
    fn from(v: Vec<u8>) -> Self {
        Self(v)
    }
}

#[derive(Component, Debug)]
pub struct ClapPresetBState(pub Vec<u8>);

impl std::ops::Deref for ClapPresetBState {
    type Target = Vec<u8>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ClapPresetBState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<Vec<u8>> for ClapPresetBState {
    fn from(v: Vec<u8>) -> Self {
        Self(v)
    }
}

#[derive(Component, Debug)]
pub struct ClapActivePreset(pub bool); // true = A, false = B

#[derive(Component, Debug)]
pub struct ClapSavePresetButton;

#[derive(Component, Debug)]
pub struct ClapLoadPresetButton;

#[derive(Component, Debug)]
pub struct ClapBrowsePresetsButton;

#[derive(Component, Debug)]
pub struct PluginHasGui;

#[derive(Component, Debug, Clone)]
pub struct ClapCpuUsage(pub std::sync::Arc<std::sync::atomic::AtomicU32>);

#[derive(Component, Debug, Clone)]
pub struct PluginEditorWindow {
    pub plugin_entity: Entity,
}

#[cfg(not(target_arch = "wasm32"))]
pub struct ClapInstanceData {
    pub instance: clack_host::prelude::PluginInstance<super::audio_logic::TonaRackHost>,
    pub gui_wrapper: Option<super::gui_helpers::PluginGuiWrapper>,
    pub bundle: std::sync::Arc<clack_host::bundle::PluginBundle>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct ClapInstances {
    pub map: std::collections::HashMap<Entity, ClapInstanceData>,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for ClapInstanceData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapInstanceData").finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for ClapInstances {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapInstances")
            .field("count", &self.map.len())
            .finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug)]
pub struct ClapGuiEventSender(pub crossbeam_channel::Sender<clack_host_node::HostGuiEvent>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug)]
pub struct ClapGuiEventReceiver(pub crossbeam_channel::Receiver<clack_host_node::HostGuiEvent>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug, Clone)]
pub struct ClapDestructionSender(
    pub  crossbeam_channel::Sender<(
        u64,
        clack_host::process::StoppedPluginAudioProcessor<super::audio_logic::TonaRackHost>,
    )>,
);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug)]
pub struct ClapDestructionReceiver(
    pub  crossbeam_channel::Receiver<(
        u64,
        clack_host::process::StoppedPluginAudioProcessor<super::audio_logic::TonaRackHost>,
    )>,
);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug, Clone)]
pub struct ClapHostParamEventSender(pub crossbeam_channel::Sender<clack_host_node::HostParamEvent>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource, Debug)]
pub struct ClapHostParamEventReceiver(
    pub crossbeam_channel::Receiver<clack_host_node::HostParamEvent>,
);
