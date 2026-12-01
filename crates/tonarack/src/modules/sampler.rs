//! Unified `Sampler` module for sample playback, slicing, multi-zone, and time-stretching.

pub use audio_engine::modules::sampler::SamplerNode;
use audio_engine::{graph::GraphNode, modules::sampler::SamplerState as EngineState};
use bevy::{ecs::relationship::Relationship, prelude::*};
use serde::{Deserialize, Serialize};
use vut::{Button, Interaction};

use crate::{core::module::TonaRackModule, ui::auto_builder::build_automatic_ui};

const SAMPLER_DEFAULT_VOICES: usize = 8;
const SAMPLER_WAVEFORM_HEIGHT_PX: f32 = 56.0;
const SAMPLER_WAVEFORM_MARGIN_TOP_PX: f32 = 4.0;
const SAMPLER_WAVEFORM_PAD_X_PX: f32 = 3.0;
const SAMPLER_WAVEFORM_BORDER_PX: f32 = 1.0;
const SAMPLER_WAVEFORM_RADIUS_PX: f32 = 4.0;
const SAMPLER_WAVEFORM_GAP_PX: f32 = 1.0;
const SAMPLER_LOAD_PAD_X_PX: f32 = 10.0;
const SAMPLER_LOAD_PAD_Y_PX: f32 = 5.0;
const SAMPLER_LOAD_MARGIN_TOP_PX: f32 = 4.0;
const SAMPLER_LOAD_BORDER_PX: f32 = 1.0;
const SAMPLER_LOAD_RADIUS_PX: f32 = 3.5;
const SAMPLER_LOAD_FONT_SIZE_PX: f32 = 10.5;

/// The unified `Sampler` module with slicing, high-quality interpolation, multi-zone, and time-stretching (Warp).
#[derive(Debug)]
pub struct SamplerModule {
    pub max_voices: usize,
}

impl Default for SamplerModule {
    fn default() -> Self {
        Self {
            max_voices: SAMPLER_DEFAULT_VOICES,
        }
    }
}

const ICON_SVG_PATH: &str = "M3 12 L5.5 8 L8 16 L11 6 L14 17 L17 9 L21 12 M7 4 V20 M16 4 V20";

impl TonaRackModule for SamplerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Sampler"
    }

    fn documentation(&self) -> &'static str {
        "A full-featured sampler with slicing, high-quality interpolation, multi-zone support, and time-stretching (Warp)."
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(SamplerModuleState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_wrapped_or_engine_node_state(
            self.name(),
            raw_json,
            |engine_state: EngineState| SamplerModuleState {
                sample_path: None,
                engine_state,
            },
        )
    }

    fn category(&self) -> &'static str {
        "Instruments"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(SamplerNode::new(self.max_voices))
    }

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
        if let Some(state) = node_data
            .state
            .as_any()
            .downcast_ref::<SamplerModuleState>()
            && let Some(sampler_node) = node.as_any_mut().downcast_mut::<SamplerNode>()
        {
            sampler_node.apply_state(&state.engine_state);
            #[cfg(not(target_arch = "wasm32"))]
            {
                let sample_path = state
                    .sample_path
                    .as_deref()
                    .unwrap_or("assets/audio/test_beep.wav");
                match crate::audio::decoder::decode_audio_file(std::path::Path::new(sample_path)) {
                    Ok(decoded) => {
                        let bpm = audio_engine::dsp::bpm::estimate_bpm(
                            &decoded.samples,
                            decoded.sample_rate as f32,
                        );
                        sampler_node.handle_message(
                            audio_engine::graph::GraphMessage::LoadSample {
                                note: PREVIEW_NOTE,
                                data: std::sync::Arc::new(decoded.samples),
                                sample_rate: Some(decoded.sample_rate as f32),
                                channels: Some(decoded.channels as usize),
                                note_range: Some((0, 127)),
                                velocity_range: None,
                                base_bpm: bpm,
                                layer: 0,
                            },
                        );
                        sampler_node.handle_message(
                            audio_engine::graph::GraphMessage::SetZoneRange {
                                note: PREVIEW_NOTE,
                                note_range: (0, 127),
                            },
                        );
                    }
                    Err(err) => {
                        bevy::log::warn!("SamplerModule failed to decode '{sample_path}': {err}");
                    }
                }
            }
        }
    }

    fn spawn_audio_node_with_state(
        &self,
        node_data: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn GraphNode> {
        let mut node = SamplerNode::new(self.max_voices);
        if let Some(data) = node_data {
            self.apply_state_to_audio_node(&mut node, data);
        }
        Box::new(node)
    }

    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        commands
            .entity(node_entity)
            .insert_if_new(SamplerWaveformCache::default());
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        commands
            .entity(entity)
            .insert_if_new(SamplerWaveformCache::default());

        if let Some(state) = node_data
            .state
            .as_any()
            .downcast_ref::<SamplerModuleState>()
            && let Some(path) = &state.sample_path
        {
            let path_clone = path.clone();
            commands.queue(move |world: &mut World| {
                if let Some(node_id) = world.get::<crate::audio::graph::NodeId>(entity) {
                    world.write_message(LoadSampleFromPath {
                        node_id: *node_id,
                        path: path_clone,
                        trigger_preview: false,
                    });
                }
            });
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        let default_node = SamplerNode::new(SAMPLER_DEFAULT_VOICES);
        build_automatic_ui(commands, parent, &default_node);

        // Recessed jet-black OLED waveform display bay (shown when expanded/selected)
        commands.entity(parent).with_children(|p| {
            p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(SAMPLER_WAVEFORM_HEIGHT_PX),
                    margin: UiRect::top(Val::Px(SAMPLER_WAVEFORM_MARGIN_TOP_PX)),
                    padding: UiRect::horizontal(Val::Px(SAMPLER_WAVEFORM_PAD_X_PX)),
                    border: UiRect::all(Val::Px(SAMPLER_WAVEFORM_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(SAMPLER_WAVEFORM_RADIUS_PX)),
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(SAMPLER_WAVEFORM_GAP_PX),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(crate::ui::theme::Theme::OLED_BG),
                BorderColor::from(crate::ui::theme::Theme::OLED_BORDER),
                crate::ui::widgets::expansion::ParameterItem {
                    param_name: "sampler_waveform".to_string(),
                    expanded_height: 0.0,
                },
                SamplerWaveformView,
                Transform::default(),
                GlobalTransform::default(),
            ));
        });

        spawn_sample_load_button(commands, parent, "Load Sample", "sample_path");
    }
}

/// Spawns a tactile keycap button requesting an audio file upload/selection for `param_name`.
pub fn spawn_sample_load_button(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    param_name: &'static str,
) {
    commands.entity(parent).with_children(|p| {
        p.spawn((
            Button,
            Node {
                padding: UiRect::axes(
                    Val::Px(SAMPLER_LOAD_PAD_X_PX),
                    Val::Px(SAMPLER_LOAD_PAD_Y_PX),
                ),
                margin: UiRect::top(Val::Px(SAMPLER_LOAD_MARGIN_TOP_PX)),
                border: UiRect::all(Val::Px(SAMPLER_LOAD_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(SAMPLER_LOAD_RADIUS_PX)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BorderColor::from(crate::ui::theme::Theme::CHASSIS_BORDER),
            BackgroundColor(crate::ui::theme::Theme::CHASSIS_KEYCAP),
            crate::ui::widgets::expansion::ParameterItem {
                param_name: "sampler_load".to_string(),
                expanded_height: 0.0,
            },
            SamplerLoadButton,
            SampleLoadParam(param_name),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(SAMPLER_LOAD_FONT_SIZE_PX),
                    ..default()
                },
                TextColor(crate::ui::theme::Theme::INK_PRIMARY),
            ));
        });
    });
}

/// Target string parameter name (`"sample_path"` or `"ir_path"`) set by [`SamplerLoadButton`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SampleLoadParam(pub &'static str);

/// Marker component for the "Load Sample" button on a Sampler node.
#[derive(Component, Debug)]
pub struct SamplerLoadButton;

/// Marker component for the waveform display container on a Sampler node.
#[derive(Component, Debug)]
pub struct SamplerWaveformView;

/// Marker component for individual amplitude bars rendered inside [`SamplerWaveformView`].
#[derive(Component, Debug)]
pub struct SamplerWaveformBar;

#[derive(Component, Default, Debug)]
pub struct SamplerWaveformCache {
    /// Downsampled display points for the waveform view.
    pub display_points: Vec<f32>,
    /// Number of audio channels.
    pub channels: usize,
    /// Texture handle for GPU rendering.
    pub texture: Option<Handle<Image>>,
    /// Material handle for GPU rendering.
    pub material: Option<Handle<crate::ui::materials::WaveformMaterial>>,
}

/// Persistent state for the Sampler module (wraps the engine state with a file path).
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "state is plain serializable data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SamplerModuleState {
    /// Path to the loaded sample file on disk.
    pub sample_path: Option<String>,
    /// Engine-level sampler state (ADSR, filter, loop mode, etc.).
    pub engine_state: EngineState,
}

serde_anymap::impl_serdeany!(SamplerModuleState);

#[cfg_attr(feature = "std", typetag::serde)]
impl crate::core::state::NodeState for SamplerModuleState {
    fn module_name(&self) -> &'static str {
        "Sampler"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn clone_box(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(self.clone())
    }
    fn as_raw(&self) -> *const std::ffi::c_void {
        core::ptr::from_ref::<Self>(self).cast::<std::ffi::c_void>()
    }
    fn as_raw_mut(&mut self) -> *mut std::ffi::c_void {
        core::ptr::from_mut::<Self>(self).cast::<std::ffi::c_void>()
    }

    fn parameter_index(&self, name: &str) -> Option<u32> {
        self.engine_state.parameter_index(name)
    }

    fn set_parameter(&mut self, name: &str, value: audio_engine::graph::DataValue) {
        self.engine_state.set_parameter(name, value);
    }

    fn get_parameter(&self, name: &str) -> Option<audio_engine::graph::DataValue> {
        self.engine_state.get_parameter(name)
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        self.engine_state.set_parameter_fast(idx, value);
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.engine_state.get_parameter_fast(idx)
    }

    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == "sample_path" {
            self.sample_path = Some(value.to_string());
        }
    }

    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name == "sample_path" {
            self.sample_path.clone()
        } else {
            None
        }
    }
}

/// Event to trigger loading a sample from a file path.
#[derive(Event, Debug, Clone)]
pub struct LoadSampleFromPath {
    /// The node ID to load the sample into.
    pub node_id: crate::audio::graph::NodeId,
    /// The file path to load.
    pub path: String,
    /// Whether to trigger a preview after loading.
    pub trigger_preview: bool,
}
impl Message for LoadSampleFromPath {}

pub type DecodedAudioResult = Result<
    (
        crate::audio::decoder::DecodedAudio,
        Option<f32>,
        Vec<f32>,
        f32,
    ),
    String,
>;

#[derive(Component)]
struct LoadSampleTask {
    #[cfg(not(target_arch = "wasm32"))]
    task: bevy::tasks::Task<DecodedAudioResult>,
    #[cfg(target_arch = "wasm32")]
    receiver: crossbeam_channel::Receiver<(Option<(String, Vec<u8>)>, DecodedAudioResult)>,
    trigger_preview: bool,
}

/// Computes BPM, waveform display peaks, and LUFS loudness from a decoded sample buffer.
#[must_use]
pub fn analyze_decoded_sample(
    decoded: crate::audio::decoder::DecodedAudio,
) -> (
    crate::audio::decoder::DecodedAudio,
    Option<f32>,
    Vec<f32>,
    f32,
) {
    let bpm = audio_engine::dsp::bpm::estimate_bpm(&decoded.samples, decoded.sample_rate as f32);
    let waveform_peaks = audio_engine::dsp::analysis::compute_waveform_peaks(
        &decoded.samples,
        decoded.channels,
        WAVEFORM_WIDTH,
    );
    let mut peaks = Vec::with_capacity(WAVEFORM_WIDTH);
    for (min, max) in waveform_peaks {
        peaks.push(max.max(min.abs()));
    }
    let loudness = audio_engine::dsp::analysis::compute_lufs(&decoded.samples, decoded.channels);
    (decoded, bpm, peaks, loudness)
}

/// Decodes raw audio bytes (`.wav`, `.mp3`, `.flac`, `.ogg`) and computes waveform metadata.
///
/// # Errors
/// Returns an error string if Symphonia cannot decode the provided byte slice.
pub fn decode_and_analyze_sample_bytes(data: &[u8], ext_hint: Option<&str>) -> DecodedAudioResult {
    let decoded =
        crate::audio::decoder::decode_audio_bytes(data, ext_hint).map_err(|e| e.to_string())?;
    Ok(analyze_decoded_sample(decoded))
}

#[cfg(target_arch = "wasm32")]
const MEM_SAMPLE_PREFIX: &str = "mem://";

fn load_sample_system(
    mut commands: Commands,
    mut events: MessageReader<LoadSampleFromPath>,
    q_nodes: Query<(Entity, &crate::audio::graph::NodeId)>,
    mut tonarack_state: Option<ResMut<crate::core::state::TonaRackState>>,
    #[cfg(target_arch = "wasm32")] web_store: Option<Res<crate::ui::file_dialog_web::WebFileStore>>,
) {
    for event in events.read() {
        let path = event.path.clone();
        let target_node_id = event.node_id;

        if let Some(state) = tonarack_state.as_deref_mut()
            && let Some(node_data) = state.nodes.get_mut(&target_node_id.0)
        {
            node_data.state.set_string_parameter("sample_path", &path);
            node_data.state.set_string_parameter("ir_path", &path);
        }

        let target_entity = q_nodes
            .iter()
            .find_map(|(entity, node_id)| (*node_id == target_node_id).then_some(entity));

        let Some(entity) = target_entity else {
            warn!("Could not find entity for node_id {:?}", target_node_id);
            continue;
        };

        let trigger_preview = event.trigger_preview;

        #[cfg(not(target_arch = "wasm32"))]
        {
            let thread_pool = bevy::tasks::AsyncComputeTaskPool::get();
            let path_for_task = path.clone();
            let task = thread_pool.spawn(async move {
                let decoded =
                    crate::audio::decoder::decode_audio_file(std::path::Path::new(&path_for_task))
                        .map_err(|e| e.to_string())?;
                Ok(analyze_decoded_sample(decoded))
            });
            commands
                .entity(entity)
                .insert_if_new(SamplerWaveformCache::default())
                .insert(LoadSampleTask {
                    task,
                    trigger_preview,
                });
        }

        #[cfg(target_arch = "wasm32")]
        {
            let (tx, rx) = crossbeam_channel::bounded(1);
            if let Some(uuid) = path.strip_prefix(MEM_SAMPLE_PREFIX) {
                let res = match web_store.as_deref().and_then(|s| {
                    s.files
                        .get(uuid)
                        .map(|bytes| (bytes.as_slice(), s.extension_hint(uuid)))
                }) {
                    Some((bytes, ext)) => decode_and_analyze_sample_bytes(bytes, ext),
                    None => Err(format!("In-memory audio sample '{path}' not found")),
                };
                if let Err(err) = tx.send((None, res)) {
                    warn!("Failed delivering mem sample decode for '{path}': {err}");
                }
            } else if let Some(cached) = web_store.as_deref().and_then(|s| s.asset_cache.get(&path))
            {
                let ext = std::path::Path::new(&path)
                    .extension()
                    .and_then(|e| e.to_str());
                let res = decode_and_analyze_sample_bytes(cached, ext);
                if let Err(err) = tx.send((None, res)) {
                    warn!("Failed delivering cached web sample '{path}': {err}");
                }
            } else {
                let fetch_path = path.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let ext = std::path::Path::new(&fetch_path)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_string);
                    let outcome = match crate::ui::file_dialog_web::fetch_web_asset_bytes(
                        &fetch_path,
                    )
                    .await
                    {
                        Ok(bytes) => {
                            match decode_and_analyze_sample_bytes(&bytes, ext.as_deref()) {
                                Ok(val) => (Some((fetch_path.clone(), bytes)), Ok(val)),
                                Err(err) => (None, Err(err)),
                            }
                        }
                        Err(err) => (None, Err(err)),
                    };
                    if let Err(err) = tx.send(outcome) {
                        warn!("Failed sending fetched web sample '{fetch_path}': {err}");
                    }
                });
            }
            commands
                .entity(entity)
                .insert_if_new(SamplerWaveformCache::default())
                .insert(LoadSampleTask {
                    receiver: rx,
                    trigger_preview,
                });
        }

        info!("Queued sample load: {}", path);
    }
}

const WAVEFORM_WIDTH: usize = 200;
const PREVIEW_NOTE: u8 = 60;
/// Normalized MIDI note-on velocity (`0.0..=1.0` scale expected by `audio_engine::events::MidiEvent`).
const PREVIEW_VELOCITY: f32 = 100.0 / 127.0;

fn poll_load_sample_system(
    mut commands: Commands,
    backend: Res<crate::audio::backend::AudioBackend>,
    #[cfg(not(target_arch = "wasm32"))] mut q_tasks: Query<(
        Entity,
        &crate::audio::graph::NodeId,
        Option<&crate::core::module::ModuleTypeComponent>,
        &mut LoadSampleTask,
        &mut SamplerWaveformCache,
    )>,
    #[cfg(target_arch = "wasm32")] mut q_tasks: Query<(
        Entity,
        &crate::audio::graph::NodeId,
        Option<&crate::core::module::ModuleTypeComponent>,
        &LoadSampleTask,
        &mut SamplerWaveformCache,
    )>,
    mut images: ResMut<Assets<Image>>,
    mut waveform_materials: Option<ResMut<Assets<crate::ui::materials::WaveformMaterial>>>,
    #[cfg(target_arch = "wasm32")] mut web_store: Option<
        ResMut<crate::ui::file_dialog_web::WebFileStore>,
    >,
) {
    for (entity, node_id, module_type, task, mut cache) in &mut q_tasks {
        #[cfg(not(target_arch = "wasm32"))]
        let mut task = task;
        #[cfg(not(target_arch = "wasm32"))]
        let polled =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task.task));
        #[cfg(target_arch = "wasm32")]
        let polled = match task.receiver.try_recv() {
            Ok((cache_opt, res)) => {
                if let (Some((k, bytes)), Some(store)) = (cache_opt, web_store.as_deref_mut()) {
                    store.asset_cache.insert(k, bytes);
                }
                Some(res)
            }
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Some(Err("Web sample fetch task cancelled".to_string()))
            }
        };
        if let Some(res) = polled {
            let trigger_preview = task.trigger_preview;
            let is_zone_sampler = module_type.is_none_or(|mt| mt.0 == "Sampler");
            commands.entity(entity).remove::<LoadSampleTask>();
            match res {
                Ok((decoded, bpm, peaks, loudness)) => {
                    info!(
                        "Successfully loaded sample for node {:?}, loudness: {:.2} LUFS",
                        node_id, loudness
                    );
                    let channels = decoded.channels as usize;
                    send_sample_to_engine(&backend, *node_id, decoded, bpm, is_zone_sampler);

                    if trigger_preview {
                        trigger_sample_preview(&backend, *node_id);
                    }

                    update_waveform_cache(
                        &mut cache,
                        &peaks,
                        channels,
                        &mut images,
                        waveform_materials.as_deref_mut(),
                    );
                }
                Err(e) => {
                    error!("Failed to load sample for node {:?}: {}", node_id, e);
                }
            }
        }
    }
}

fn send_sample_to_engine(
    backend: &crate::audio::backend::AudioBackend,
    node_id: crate::audio::graph::NodeId,
    decoded: crate::audio::decoder::DecodedAudio,
    bpm: Option<f32>,
    is_zone_sampler: bool,
) {
    let crate::audio::decoder::DecodedAudio {
        samples,
        sample_rate,
        channels,
    } = decoded;
    if let Err(e) = backend
        .command_sender
        .send(crate::audio::backend::AudioCommand::LoadSample {
            node_id: node_id.into(),
            note: PREVIEW_NOTE,
            data: std::sync::Arc::new(samples),
            sample_rate: Some(sample_rate as f32),
            channels: Some(channels as usize),
            base_bpm: bpm,
            layer: 0,
        })
    {
        error!("Failed to send LoadSample command: {:?}", e);
    }
    if is_zone_sampler
        && let Err(e) =
            backend
                .command_sender
                .send(crate::audio::backend::AudioCommand::SendNodeMessage(
                    node_id.into(),
                    audio_engine::graph::GraphMessage::SetZoneRange {
                        note: PREVIEW_NOTE,
                        note_range: (0, 127),
                    },
                ))
    {
        error!("Failed to send SetZoneRange command: {:?}", e);
    }
}

fn trigger_sample_preview(
    backend: &crate::audio::backend::AudioBackend,
    node_id: crate::audio::graph::NodeId,
) {
    let midi_event = audio_engine::events::MidiEvent::NoteOn {
        channel: 0,
        note: PREVIEW_NOTE,
        velocity: PREVIEW_VELOCITY,
    };
    let timed_event = audio_engine::events::TimedMidiEvent {
        timing: 0,
        event: midi_event,
    };
    if let Err(e) = backend
        .command_sender
        .send(crate::audio::backend::AudioCommand::InjectMidi(
            node_id.into(),
            vec![timed_event],
        ))
    {
        error!("Failed to send InjectMidi command: {:?}", e);
    }
}

fn update_waveform_cache(
    cache: &mut SamplerWaveformCache,
    peaks: &[f32],
    channels: usize,
    images: &mut Assets<Image>,
    waveform_materials: Option<&mut Assets<crate::ui::materials::WaveformMaterial>>,
) {
    cache.display_points = peaks.to_vec();
    cache.channels = channels;

    let mut data = vec![0u8; WAVEFORM_WIDTH];
    for (dst, &peak) in data.iter_mut().zip(peaks.iter()) {
        *dst = (peak.clamp(0.0, 1.0) * 255.0) as u8;
    }

    let mut image = Image::new_fill(
        bevy::render::render_resource::Extent3d {
            width: WAVEFORM_WIDTH as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        &[0],
        bevy::render::render_resource::TextureFormat::R8Unorm,
        bevy::asset::RenderAssetUsages::default(),
    );
    if let Some(d) = image.data.as_mut() {
        d.copy_from_slice(&data);
    }
    let image_handle = images.add(image);
    cache.texture = Some(image_handle.clone());

    if let Some(materials) = waveform_materials {
        let material = materials.add(crate::ui::materials::WaveformMaterial {
            color: bevy::color::LinearRgba::from(crate::ui::theme::Theme::ACCENT_PRIMARY),
            texture: image_handle,
        });
        cache.material = Some(material);
    }
}

type SamplerLoadQueryData = (
    Entity,
    &'static Interaction,
    Option<&'static SampleLoadParam>,
);
type SamplerLoadQueryFilter = (Changed<Interaction>, With<SamplerLoadButton>);
type SamplerLoadQuery<'w, 's> = Query<'w, 's, SamplerLoadQueryData, SamplerLoadQueryFilter>;

const WAVEFORM_BAR_COUNT: usize = 64;

fn handle_sampler_load_button(
    mut load_requests: MessageWriter<crate::ui::widgets::file_selector::LoadFileRequest>,
    query: SamplerLoadQuery,
    node_query: Query<&crate::audio::graph::NodeId>,
    parent_query: Query<&ChildOf>,
) {
    use crate::ui::widgets::file_selector::LoadFileRequest;
    for (entity, interaction, param_opt) in &query {
        if *interaction == Interaction::Pressed {
            let mut current_entity = entity;
            let mut node_entity = None;
            for _ in 0..10 {
                if node_query.get(current_entity).is_ok() {
                    node_entity = Some(current_entity);
                    break;
                }
                if let Ok(parent) = parent_query.get(current_entity) {
                    current_entity = parent.get();
                } else {
                    break;
                }
            }
            if let Some(requester) = node_entity {
                let param_key = param_opt.map_or("sample_path", |p| p.0);
                load_requests.write(LoadFileRequest {
                    requester,
                    param_name: Some(param_key.to_string()),
                    initial_directory: None,
                    extensions: vec!["wav".into(), "mp3".into(), "flac".into(), "ogg".into()],
                });
            }
        }
    }
}

fn update_sampler_waveform_visuals(
    mut commands: Commands,
    view_query: Query<(Entity, &ChildOf, Option<&Children>), With<SamplerWaveformView>>,
    parent_query: Query<&ChildOf>,
    cache_query: Query<&SamplerWaveformCache, Changed<SamplerWaveformCache>>,
) {
    for (view_entity, parent, children_opt) in &view_query {
        let mut current = parent.get();
        let mut cache_opt = None;
        for _ in 0..5 {
            if let Ok(cache) = cache_query.get(current) {
                cache_opt = Some(cache);
                break;
            }
            if let Ok(p) = parent_query.get(current) {
                current = p.get();
            } else {
                break;
            }
        }

        let Some(cache) = cache_opt else {
            continue;
        };
        if cache.display_points.is_empty() {
            continue;
        }

        if let Some(material_handle) = &cache.material {
            commands
                .entity(view_entity)
                .insert(MaterialNode(material_handle.clone()));
        }

        // Despawn old waveform bars if any
        if let Some(children) = children_opt {
            for child in children {
                commands.entity(*child).try_despawn();
            }
        }

        // Spawn crisp flexbox waveform bars so the waveform is visible in all UI setups
        let max_peak = cache
            .display_points
            .iter()
            .copied()
            .fold(0.001_f32, f32::max);
        let points_len = cache.display_points.len();
        let bars = WAVEFORM_BAR_COUNT.min(points_len);
        commands.entity(view_entity).with_children(|parent_view| {
            for i in 0..bars {
                let start = i * points_len / bars;
                let end = ((i + 1) * points_len / bars).max(start + 1);
                let bucket_peak = cache.display_points[start..end]
                    .iter()
                    .copied()
                    .fold(0.0_f32, f32::max);
                let norm = (bucket_peak / max_peak).clamp(0.04, 1.0);
                let bar_height = (norm * 50.0).clamp(2.0, 52.0);
                parent_view.spawn((
                    Node {
                        width: Val::Px(2.0),
                        height: Val::Px(bar_height),
                        flex_grow: 1.0,
                        ..default()
                    },
                    BackgroundColor(
                        crate::ui::theme::Theme::ACCENT_PRIMARY.with_alpha(0.35 + 0.65 * norm),
                    ),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    SamplerWaveformBar,
                ));
            }
        });
    }
}

/// Plugin to register systems needed by the Sampler module.
#[derive(Debug)]
pub struct SamplerPlugin;
impl Plugin for SamplerPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LoadSampleFromPath>()
            .add_message::<crate::ui::widgets::file_selector::LoadFileRequest>()
            .add_systems(
                Update,
                (
                    load_sample_system,
                    poll_load_sample_system,
                    handle_sampler_load_button,
                    update_sampler_waveform_visuals,
                    handle_sampler_file_drop,
                ),
            );
    }
}

/// Supported audio file extensions for sampler drag-and-drop.
const SAMPLER_AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg", "aiff"];
/// Module names accepting dragged audio files.
const SAMPLER_DROP_TARGETS: &[&str] = &["Sampler", "Granular Sampler"];

/// Returns `true` if the path has a supported audio file extension (case-insensitive).
fn is_sampler_audio_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            SAMPLER_AUDIO_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

/// Handles audio files dropped onto the window by loading them into
/// the nearest sampler node under the cursor position.
fn handle_sampler_file_drop(
    drop_events: Option<MessageReader<bevy::window::FileDragAndDrop>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    camera_query: Query<(&Camera, &GlobalTransform), With<crate::ui::editor::GraphCamera>>,
    node_query: Query<(
        &crate::audio::graph::NodeId,
        &crate::core::module::ModuleTypeComponent,
        &GlobalTransform,
    )>,
    mut load_events: MessageWriter<LoadSampleFromPath>,
) {
    // Generous threshold: sampler nodes are ~200px wide, allow dropping
    // anywhere within reasonable proximity.
    const DROP_THRESHOLD: f32 = 200.0;

    let Some(mut drop_events) = drop_events else {
        return;
    };
    for event in drop_events.read() {
        let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = event else {
            continue;
        };
        if !is_sampler_audio_file(path_buf) {
            continue;
        }

        let cursor_pos = windows
            .iter()
            .next()
            .and_then(bevy::window::Window::cursor_position);
        let Some(cursor_screen) = cursor_pos else {
            continue;
        };

        let Some((camera, camera_gt)) = camera_query.iter().next() else {
            continue;
        };

        // Find the nearest sampler node under the cursor
        let mut best: Option<(crate::audio::graph::NodeId, f32)> = None;
        for (node_id, module_type, gt) in &node_query {
            if !SAMPLER_DROP_TARGETS.contains(&module_type.0.as_str()) {
                continue;
            }
            let Ok(node_screen_pos) = camera.world_to_viewport(camera_gt, gt.translation()) else {
                continue;
            };
            let dist = node_screen_pos.distance(cursor_screen);
            if dist < best.as_ref().map_or(f32::MAX, |b| b.1) {
                best = Some((*node_id, dist));
            }
        }

        if let Some((node_id, dist)) = best
            && dist < DROP_THRESHOLD
        {
            let path_str = path_buf.to_string_lossy().to_string();
            info!(
                "Loading dropped audio file into sampler {:?}: {}",
                node_id, path_str
            );
            load_events.write(LoadSampleFromPath {
                node_id,
                path: path_str,
                trigger_preview: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_sampler_audio_file() {
        assert!(is_sampler_audio_file(std::path::Path::new("sample.wav")));
        assert!(is_sampler_audio_file(std::path::Path::new("SAMPLE.WAV")));
        assert!(is_sampler_audio_file(std::path::Path::new("sample.mp3")));
        assert!(is_sampler_audio_file(std::path::Path::new("sample.FlAc")));
        assert!(is_sampler_audio_file(std::path::Path::new("sample.ogg")));
        assert!(is_sampler_audio_file(std::path::Path::new("sample.AIFF")));
        assert!(!is_sampler_audio_file(std::path::Path::new("readme.txt")));
        assert!(!is_sampler_audio_file(std::path::Path::new("noext")));
    }

    #[test]
    fn test_preview_velocity_is_normalized_unit_range() {
        const { assert!(PREVIEW_VELOCITY > 0.0 && PREVIEW_VELOCITY <= 1.0) };
        assert!(SAMPLER_DROP_TARGETS.contains(&"Sampler"));
        assert!(SAMPLER_DROP_TARGETS.contains(&"Granular Sampler"));
    }
}
