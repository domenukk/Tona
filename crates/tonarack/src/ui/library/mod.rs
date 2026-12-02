//! Factory preset catalog, graph loading lifecycle, layout solving, and validation.

pub mod layout;
pub mod validation;

use audio_engine::events::{MidiEvent, TimedMidiEvent};
use bevy::{ecs::system::SystemParam, prelude::*};
pub use layout::{
    calculate_graph_bounds, estimated_node_dimensions, estimated_node_dimensions_for_state,
    frame_graph_to_viewport, handle_window_resized_reframe, reframe_settled_graph_to_viewport,
    resolve_preset_node_overlaps,
};
use uuid::Uuid;
pub use validation::{sanitize_connections, validate_preset_state};

use crate::{
    audio::backend::{AudioBackend, AudioCommand},
    core::{data_model::GlobalSettings, module::ModuleRegistry},
};

/// Fallback tempo (BPM) applied when a preset omits or specifies an invalid `GlobalSettings::bpm`.
const DEFAULT_PRESET_BPM: f32 = 120.0;

/// Query selecting graph `AudioNode` entities while preserving `FileBrowser`'s hidden `PreviewAudioNode`.
pub type GraphAudioNodesQuery<'w, 's> = Query<
    'w,
    's,
    Entity,
    (
        With<crate::audio::graph::AudioNode>,
        Without<crate::ui::file_browser::PreviewAudioNode>,
    ),
>;

/// Parameters for constructing the default graph, bundling common system resources.
#[derive(SystemParam, Debug)]
pub struct DefaultGraphParams<'w, 's> {
    pub asset_server: Res<'w, AssetServer>,
    pub audio_graph: ResMut<'w, crate::audio::graph::AudioGraph>,
    pub state: ResMut<'w, crate::core::state::TonaRackState>,
    pub registry: Res<'w, ModuleRegistry>,
    pub world_res: Option<Res<'w, crate::ui::editor::GraphWorldEntity>>,
    pub world_query: Query<'w, 's, Entity, With<crate::ui::editor::GraphEditorWorld>>,
    pub world_style_query:
        Query<'w, 's, &'static mut Node, With<crate::ui::editor::GraphEditorWorld>>,
    pub nodes_query: GraphAudioNodesQuery<'w, 's>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub window_query:
        Query<'w, 's, &'static bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    pub interaction_state: Option<ResMut<'w, crate::ui::interaction::InteractionState>>,
    pub animated_values: Option<ResMut<'w, crate::ui::sync::AnimatedParameterValues>>,
    pub keyboard_midi_map:
        Option<ResMut<'w, crate::modules::keyboard_input::logic::KeyboardMidiMap>>,
}

/// Pre-defined factory preset configurations available in the library.
#[derive(Event, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    EurorackVibes,
    BassFace,
    GenerativeDream,
    DuophonicLead,
    DroneScape,
    TechnoRumble,
    GlitchGarden,
    EtherealPad,
    LeadScreamer,
    NoiseIndustrial,
    CyberpunkBass,
    HeavenlyChords,
    KitchenSink,
    ModuleShowcaseNew,
    PolysynthShowcase,
    CaveSoundscape,
    AdditiveShowcase,
    AuditShowcase,
    TonbandTapeSaturated,
    Benchmarking,
    BenchmarkingParallel,
    BundledInstruments,
    PremiumInstruments,
    SynthesisShowcase,
    AllModulesShowcase,
    DeepCavern,
    LightRain,
    Thunderstorm,
    ChordCathedral,
    EuclideanPolyrhythm,
    HowlingWinds,
    LivePerformance,
    PhysicalResonance,
    RingModMayhem,
    RobotVoice,
    SpectralShimmer,
    EffectsExtended,
    UtilityShowcase,
    IoMidiShowcase,
    SequencerClipShowcase,
    ExperimentalShowcase,
    PluginHostsShowcase,
    FmCueShowcase,
    /// Initializes an empty patch graph.
    Empty,
}

/// Event triggered to load a specific `Preset` into the audio graph.
#[derive(Event, Clone, Copy, Debug)]
pub struct LoadPresetEvent(pub Preset);
impl bevy::ecs::message::Message for LoadPresetEvent {}

impl Preset {
    /// All 44 factory preset configurations.
    pub const ALL_PRESETS: &'static [Self] = &[
        Self::EurorackVibes,
        Self::BassFace,
        Self::GenerativeDream,
        Self::DuophonicLead,
        Self::DroneScape,
        Self::TechnoRumble,
        Self::GlitchGarden,
        Self::EtherealPad,
        Self::LeadScreamer,
        Self::NoiseIndustrial,
        Self::CyberpunkBass,
        Self::HeavenlyChords,
        Self::CaveSoundscape,
        Self::KitchenSink,
        Self::ModuleShowcaseNew,
        Self::PolysynthShowcase,
        Self::AdditiveShowcase,
        Self::AuditShowcase,
        Self::TonbandTapeSaturated,
        Self::BundledInstruments,
        Self::PremiumInstruments,
        Self::SynthesisShowcase,
        Self::AllModulesShowcase,
        Self::DeepCavern,
        Self::LightRain,
        Self::Thunderstorm,
        Self::ChordCathedral,
        Self::EuclideanPolyrhythm,
        Self::HowlingWinds,
        Self::LivePerformance,
        Self::PhysicalResonance,
        Self::RingModMayhem,
        Self::RobotVoice,
        Self::SpectralShimmer,
        Self::EffectsExtended,
        Self::UtilityShowcase,
        Self::IoMidiShowcase,
        Self::SequencerClipShowcase,
        Self::ExperimentalShowcase,
        Self::PluginHostsShowcase,
        Self::FmCueShowcase,
        Self::Benchmarking,
        Self::BenchmarkingParallel,
        Self::Empty,
    ];

    /// Returns the human-readable brand-free display title for the preset.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::EurorackVibes => "Eurorack Vibes",
            Self::BassFace => "Bass Face",
            Self::GenerativeDream => "Generative Dream",
            Self::DuophonicLead => "Duophonic Lead",
            Self::DroneScape => "Drone Scape",
            Self::TechnoRumble => "Techno Rumble",
            Self::GlitchGarden => "Glitch Garden",
            Self::EtherealPad => "Ethereal Pad",
            Self::LeadScreamer => "Lead Screamer",
            Self::NoiseIndustrial => "Noise Industrial",
            Self::CyberpunkBass => "Cyberpunk Bass",
            Self::HeavenlyChords => "Heavenly Chords",
            Self::KitchenSink => "Kitchen Sink",
            Self::ModuleShowcaseNew => "Module Showcase New",
            Self::PolysynthShowcase => "Polysynth Showcase",
            Self::CaveSoundscape => "Cave Soundscape",
            Self::AdditiveShowcase => "Additive Showcase",
            Self::AuditShowcase => "Audit Showcase",
            Self::TonbandTapeSaturated => "Tonband Tape Saturated",
            Self::Benchmarking => "Benchmarking",
            Self::BenchmarkingParallel => "Benchmarking Parallel",
            Self::BundledInstruments => "Bundled Instruments",
            Self::PremiumInstruments => "Premium Instruments",
            Self::SynthesisShowcase => "Synthesis Showcase",
            Self::AllModulesShowcase => "All Modules Showcase",
            Self::DeepCavern => "Deep Cavern",
            Self::LightRain => "Light Rain",
            Self::Thunderstorm => "Thunderstorm",
            Self::ChordCathedral => "Chord Cathedral",
            Self::EuclideanPolyrhythm => "Euclidean Polyrhythm",
            Self::HowlingWinds => "Howling Winds",
            Self::LivePerformance => "Live Performance",
            Self::PhysicalResonance => "Physical Resonance",
            Self::RingModMayhem => "Ring Mod Mayhem",
            Self::RobotVoice => "Robot Voice",
            Self::SpectralShimmer => "Spectral Shimmer",
            Self::EffectsExtended => "Effects Extended",
            Self::UtilityShowcase => "Utility Showcase",
            Self::IoMidiShowcase => "IO MIDI Showcase",
            Self::SequencerClipShowcase => "Sequencer Clip Showcase",
            Self::ExperimentalShowcase => "Experimental Showcase",
            Self::PluginHostsShowcase => "Plugin Hosts Showcase",
            Self::FmCueShowcase => "FM Cue Showcase",
            Self::Empty => "Empty",
        }
    }

    /// Resolves a `Preset` from a variant identifier (`"PhysicalResonance"`),
    /// human-readable title (`"Physical Resonance"`), or case-insensitive slug (`"physical_resonance"`).
    #[must_use]
    pub fn from_query(query: &str) -> Option<Self> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        let normalize = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect()
        };
        let target_norm = normalize(trimmed);
        if target_norm.is_empty() {
            return None;
        }
        Self::ALL_PRESETS.iter().copied().find(|candidate| {
            let variant_str = format!("{candidate:?}");
            variant_str.eq_ignore_ascii_case(trimmed)
                || candidate.name().eq_ignore_ascii_case(trimmed)
                || normalize(&variant_str) == target_norm
                || normalize(candidate.name()) == target_norm
        })
    }

    /// Returns the descriptive category tag for the preset.
    #[must_use]
    pub const fn category(&self) -> &'static str {
        match self {
            Self::EurorackVibes => "Modular System",
            Self::BassFace => "Bass / Lead",
            Self::GenerativeDream => "Generative / Ambient",
            Self::DuophonicLead => "Duophonic Synth / Lead",
            Self::DroneScape => "Drone / Atmosphere",
            Self::TechnoRumble => "Techno / Drums",
            Self::GlitchGarden => "IDM / Experimental",
            Self::EtherealPad => "Atmospheric Pad",
            Self::LeadScreamer => "Hard Lead / Distortion",
            Self::NoiseIndustrial => "Industrial / FX",
            Self::CyberpunkBass => "Cyberpunk / Bass",
            Self::HeavenlyChords => "Chords / Poly",
            Self::KitchenSink => "Full Production",
            Self::ModuleShowcaseNew => "System Showcase",
            Self::PolysynthShowcase => "Polysynth",
            Self::CaveSoundscape => "Soundscape / Foley",
            Self::AdditiveShowcase => "Additive Synth",
            Self::AuditShowcase => "Diagnostics",
            Self::TonbandTapeSaturated => "Tape / Saturation",
            Self::Benchmarking => "Performance Test",
            Self::BenchmarkingParallel => "Multi-Thread Test",
            Self::BundledInstruments => "Multi-Instrument",
            Self::PremiumInstruments => "Studio Instruments",
            Self::SynthesisShowcase => "Synthesis Suite",
            Self::AllModulesShowcase => "Full Suite",
            Self::DeepCavern => "Reverb / Ambient",
            Self::LightRain => "Generative Nature",
            Self::Thunderstorm => "FX / Soundscape",
            Self::ChordCathedral => "Choral / Pad",
            Self::EuclideanPolyrhythm => "Euclidean Rhythm",
            Self::HowlingWinds => "Noise / Foley",
            Self::LivePerformance => "Live Rig",
            Self::PhysicalResonance => "Physical Modeling",
            Self::RingModMayhem => "Ring Modulator",
            Self::RobotVoice => "Vocoder / Speech",
            Self::SpectralShimmer => "Spectral / Shimmer",
            Self::EffectsExtended => "FX Chain",
            Self::UtilityShowcase => "Utilities",
            Self::IoMidiShowcase => "MIDI / Routing",
            Self::SequencerClipShowcase => "Clips / Sequencing",
            Self::ExperimentalShowcase => "Experimental",
            Self::PluginHostsShowcase => "CLAP / VST3 Host",
            Self::FmCueShowcase => "FM Synthesis",
            Self::Empty => "Initialize Empty Graph",
        }
    }

    /// Returns the JSON filename under `assets/presets/` for this preset, or `None` for `Empty`.
    #[must_use]
    pub const fn asset_filename(&self) -> Option<&'static str> {
        match self {
            Self::EurorackVibes => Some("eurorack_vibes.json"),
            Self::BassFace => Some("bass_face.json"),
            Self::EtherealPad => Some("ethereal_pad.json"),
            Self::HeavenlyChords => Some("heavenly_chords.json"),
            Self::KitchenSink => Some("kitchen_sink.json"),
            Self::GenerativeDream => Some("generative_dream.json"),
            Self::DuophonicLead => Some("duophonic_lead.json"),
            Self::DroneScape => Some("drone_scape.json"),
            Self::NoiseIndustrial => Some("noise_industrial.json"),
            Self::TechnoRumble => Some("techno_rumble.json"),
            Self::GlitchGarden => Some("glitch_garden.json"),
            Self::LeadScreamer => Some("lead_screamer.json"),
            Self::CyberpunkBass => Some("cyberpunk_bass.json"),
            Self::ModuleShowcaseNew => Some("module_showcase_new.json"),
            Self::PolysynthShowcase => Some("polysynth_showcase.json"),
            Self::CaveSoundscape => Some("cave_soundscape.json"),
            Self::AdditiveShowcase => Some("additive_showcase.json"),
            Self::AuditShowcase => Some("audit_showcase.json"),
            Self::TonbandTapeSaturated => Some("tonband_tape_saturated.json"),
            Self::Benchmarking => Some("benchmarking.json"),
            Self::BenchmarkingParallel => Some("benchmarking_parallel.json"),
            Self::BundledInstruments => Some("bundled_instruments.json"),
            Self::PremiumInstruments => Some("premium_instruments.json"),
            Self::SynthesisShowcase => Some("synthesis_showcase.json"),
            Self::AllModulesShowcase => Some("all_modules_showcase.json"),
            Self::DeepCavern => Some("deep_cavern.json"),
            Self::LightRain => Some("light_rain.json"),
            Self::Thunderstorm => Some("thunderstorm.json"),
            Self::ChordCathedral => Some("chord_cathedral.json"),
            Self::EuclideanPolyrhythm => Some("euclidean_polyrhythm.json"),
            Self::HowlingWinds => Some("howling_winds.json"),
            Self::LivePerformance => Some("live_performance.json"),
            Self::PhysicalResonance => Some("physical_resonance.json"),
            Self::RingModMayhem => Some("ring_mod_mayhem.json"),
            Self::RobotVoice => Some("robot_voice.json"),
            Self::SpectralShimmer => Some("spectral_shimmer.json"),
            Self::EffectsExtended => Some("effects_extended.json"),
            Self::UtilityShowcase => Some("utility_showcase.json"),
            Self::IoMidiShowcase => Some("io_midi_showcase.json"),
            Self::SequencerClipShowcase => Some("sequencer_clip_showcase.json"),
            Self::ExperimentalShowcase => Some("experimental_showcase.json"),
            Self::PluginHostsShowcase => Some("plugin_hosts_showcase.json"),
            Self::FmCueShowcase => Some("fm_cue_showcase.json"),
            Self::Empty => None,
        }
    }

    /// Returns the JSON string content of the preset.
    #[must_use]
    pub const fn get_json(&self) -> &'static str {
        match self {
            Self::EurorackVibes => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/eurorack_vibes.json"
                ))
            }
            Self::BassFace => {
                include_str!(concat!(env!("OUT_DIR"), "/minified_presets/bass_face.json"))
            }
            Self::EtherealPad => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/ethereal_pad.json"
                ))
            }
            Self::HeavenlyChords => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/heavenly_chords.json"
                ))
            }
            Self::KitchenSink => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/kitchen_sink.json"
                ))
            }
            Self::GenerativeDream => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/generative_dream.json"
                ))
            }
            Self::DuophonicLead => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/duophonic_lead.json"
                ))
            }
            Self::DroneScape => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/drone_scape.json"
                ))
            }
            Self::NoiseIndustrial => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/noise_industrial.json"
                ))
            }
            Self::TechnoRumble => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/techno_rumble.json"
                ))
            }
            Self::GlitchGarden => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/glitch_garden.json"
                ))
            }
            Self::LeadScreamer => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/lead_screamer.json"
                ))
            }
            Self::CyberpunkBass => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/cyberpunk_bass.json"
                ))
            }
            Self::ModuleShowcaseNew => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/module_showcase_new.json"
            )),
            Self::PolysynthShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/polysynth_showcase.json"
            )),
            Self::CaveSoundscape => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/cave_soundscape.json"
                ))
            }
            Self::AdditiveShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/additive_showcase.json"
            )),
            Self::AuditShowcase => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/audit_showcase.json"
                ))
            }
            Self::TonbandTapeSaturated => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/tonband_tape_saturated.json"
            )),
            Self::Benchmarking => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/benchmarking.json"
                ))
            }
            Self::BenchmarkingParallel => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/benchmarking_parallel.json"
            )),
            Self::BundledInstruments => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/bundled_instruments.json"
            )),
            Self::PremiumInstruments => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/premium_instruments.json"
            )),
            Self::SynthesisShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/synthesis_showcase.json"
            )),
            Self::AllModulesShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/all_modules_showcase.json"
            )),
            Self::DeepCavern => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/deep_cavern.json"
                ))
            }
            Self::LightRain => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/light_rain.json"
                ))
            }
            Self::Thunderstorm => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/thunderstorm.json"
                ))
            }
            Self::ChordCathedral => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/chord_cathedral.json"
                ))
            }
            Self::EuclideanPolyrhythm => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/euclidean_polyrhythm.json"
            )),
            Self::HowlingWinds => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/howling_winds.json"
                ))
            }
            Self::LivePerformance => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/live_performance.json"
                ))
            }
            Self::PhysicalResonance => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/physical_resonance.json"
            )),
            Self::RingModMayhem => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/ring_mod_mayhem.json"
                ))
            }
            Self::RobotVoice => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/robot_voice.json"
                ))
            }
            Self::SpectralShimmer => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/spectral_shimmer.json"
                ))
            }
            Self::EffectsExtended => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/effects_extended.json"
                ))
            }
            Self::UtilityShowcase => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/utility_showcase.json"
                ))
            }
            Self::IoMidiShowcase => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/io_midi_showcase.json"
                ))
            }
            Self::SequencerClipShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/sequencer_clip_showcase.json"
            )),
            Self::ExperimentalShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/experimental_showcase.json"
            )),
            Self::PluginHostsShowcase => include_str!(concat!(
                env!("OUT_DIR"),
                "/minified_presets/plugin_hosts_showcase.json"
            )),
            Self::FmCueShowcase => {
                include_str!(concat!(
                    env!("OUT_DIR"),
                    "/minified_presets/fm_cue_showcase.json"
                ))
            }
            Self::Empty => "{}",
        }
    }

    /// Builds the `TonaRackState` for this preset.
    #[must_use]
    pub fn build_state(&self, registry: &ModuleRegistry) -> crate::core::state::TonaRackState {
        if matches!(self, Self::Empty) {
            return crate::core::state::TonaRackState::new_default();
        }

        let preset_json = self.get_json();

        match crate::core::state::TonaRackState::from_json_with_registry(preset_json, registry) {
            Ok(state) => state,
            Err(e) => {
                error!("Failed to load preset '{}': {}", self.name(), e);
                crate::core::state::TonaRackState::new_default()
            }
        }
    }
}

/// Recursively despawns `entity` and all descendants using `Commands`.
pub fn commands_despawn_recursive(
    entity: Entity,
    commands: &mut Commands,
    children_query: &Query<&Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            commands_despawn_recursive(child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

/// Resets sync state to prepare for a new preset load.
fn reset_sync_state(sync_state: &mut crate::audio::backend::SyncState) {
    sync_state.spawned_nodes.clear();
    sync_state.last_wire_count = 0;
    sync_state.last_node_count = 0;
    sync_state.last_port_sum = 0;
    sync_state.last_master_node = None;
    sync_state.has_dropped_wires = false;
    sync_state.loading_preset = true;
}

/// Sends despawn commands for all existing nodes in the audio backend.
fn clear_backend_graph(
    node_keys: impl Iterator<Item = Uuid>,
    sender: &audio_engine::queues::CommandQueue,
) {
    for uuid in node_keys {
        let node_id = crate::audio::graph::NodeId(uuid);
        if let Err(e) = sender.send(AudioCommand::DespawnNode(node_id.into())) {
            error!("Failed to send DespawnNode command in library: {:?}", e);
        }
    }
}

/// Releases any latched or actively held virtual keyboard notes prior to clearing the old graph.
fn release_active_keyboard_notes(
    map: &mut crate::modules::keyboard_input::logic::KeyboardMidiMap,
    state: &crate::core::state::TonaRackState,
    backend: &AudioBackend,
) {
    crate::modules::keyboard_input::logic::release_latched_keyboard_notes(
        map,
        Some(state),
        Some(backend),
    );
    if !map.active_key_notes.is_empty() {
        let events: Vec<TimedMidiEvent> = map
            .active_key_notes
            .drain()
            .flat_map(|(_, notes)| notes)
            .map(|note| TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                },
            })
            .collect();
        if !events.is_empty() {
            for (&uuid, data) in &state.nodes {
                if matches!(
                    data.state.module_name(),
                    "Poly Synth"
                        | "Synth"
                        | "Note to Freq"
                        | "Wavetable"
                        | "Sampler"
                        | "Drum Machine"
                        | "Keyboard Input"
                ) && let Err(e) = backend.command_sender.send(AudioCommand::SendNodeMessage(
                    audio_engine::NodeId(uuid),
                    audio_engine::graph::GraphMessage::MidiEvent(events.clone()),
                )) {
                    warn!(
                        "Failed to release held keyboard note on preset change ({uuid:?}): {e:?}"
                    );
                }
            }
        }
    }
    map.last_active_note = None;
}

/// Extracts a valid preset tempo from `GlobalSettings`, defaulting to `120.0` only when unset or out of range.
fn resolve_preset_bpm(state: &mut crate::core::state::TonaRackState) -> f32 {
    if let Some(settings) = state.get_global_mut::<GlobalSettings>() {
        let valid = settings.bpm.is_finite()
            && (GlobalSettings::MIN_BPM..=GlobalSettings::MAX_BPM).contains(&settings.bpm);
        if valid {
            return settings.bpm;
        }
        settings.bpm = DEFAULT_PRESET_BPM;
        return DEFAULT_PRESET_BPM;
    }
    DEFAULT_PRESET_BPM
}

/// Scans loaded nodes to populate default voice/routing node IDs.
pub(crate) fn scan_default_voice_ids(
    state: &crate::core::state::TonaRackState,
) -> crate::core::data_model::DefaultVoiceNodeIds {
    let mut ids = crate::core::data_model::DefaultVoiceNodeIds::default();
    let mut found_poly = false;
    let mut found_midi = false;
    let mut found_n2f = false;

    for (uuid, node) in &state.nodes {
        let name = node.state.module_name();
        let id = crate::audio::graph::NodeId(*uuid);

        match name {
            "Midi Input" => {
                ids.midi = id.into();
                found_midi = true;
            }
            "Poly Synth" if !found_poly => {
                ids.keyboard = id.into();
                found_poly = true;
            }
            "Note to Freq" => {
                if !found_poly && !found_midi {
                    ids.keyboard = id.into();
                    found_n2f = true;
                }
                ids.note_to_freq = id.into();
            }
            "Oscillator" => ids.osc = id.into(),
            "Envelope" => ids.env = id.into(),
            "Amplifier" => ids.gain = id.into(),
            "Output" => ids.output = id.into(),
            "Reverb" => ids.reverb = id.into(),
            "Filter" | "Ladder Filter" => ids.filter = id.into(),
            "Mixer" => ids.mixer = id.into(),
            "Universal Sequencer" => ids.sequencer = id.into(),
            "Keyboard Input" => {
                ids.keyboard = id.into();
                if !found_midi {
                    ids.midi = id.into();
                }
            }
            _ => {}
        }
    }

    if !found_poly {
        if found_midi {
            ids.keyboard = ids.midi;
        } else if found_n2f {
            ids.keyboard = ids.note_to_freq;
        }
    }

    ids
}

/// Returns whether a preset load should auto-start transport playback.
///
/// Web browsers suspend Web Audio until the first user gesture, so the initial startup preset
/// boots paused on `wasm32` (leaving the Play button ready for a single tap), while native
/// desktop and subsequent user-initiated preset loads auto-play immediately.
#[must_use]
pub const fn should_autoplay_preset_for_target(is_wasm: bool, is_initial_load: bool) -> bool {
    !(is_wasm && is_initial_load)
}

/// System that reads `LoadPresetEvent`s and orchestrates loading the new graph state.
pub fn handle_load_preset(
    mut events: MessageReader<LoadPresetEvent>,
    mut commands: Commands,
    mut params: DefaultGraphParams,
    backend: Res<AudioBackend>,
    mut sync_state: ResMut<crate::audio::backend::SyncState>,
    mut undo_stack: Option<ResMut<crate::ui::undo::UndoStack>>,
    mut has_loaded_initial: Local<bool>,
) {
    let Some(event) = events.read().last() else {
        return;
    };
    info!("Loading Preset: {}", event.0.name());

    let is_embedded_initial =
        !*has_loaded_initial && crate::audio::embed_bridge::is_embedded_plugin_mode();
    let mut new_state = if is_embedded_initial {
        info!("Embedded plugin mode active: loading warm MIDI-playable default patch");
        let spec = tona_studio_protocol::tonarack_patch::default_embedded_plugin_patch_spec();
        crate::audio::embed_bridge::patch_spec_to_tonarack_state(&spec, &params.registry)
    } else {
        event.0.build_state(&params.registry)
    };
    sanitize_connections(&mut new_state);
    resolve_preset_node_overlaps(&mut new_state);

    if !is_embedded_initial
        && !new_state.wires.is_empty()
        && let Err(e) = validate_preset_state(&new_state, &params.registry)
    {
        error!("Preset validation failed for '{}': {}", event.0.name(), e);
        return;
    }

    if let Some(ref mut kb_map) = params.keyboard_midi_map {
        release_active_keyboard_notes(kb_map, &params.state, &backend);
    }
    if let Some(ref mut anim) = params.animated_values
        && !anim.0.is_empty()
    {
        anim.0.clear();
    }

    for entity in params.nodes_query.iter() {
        commands_despawn_recursive(entity, &mut commands, &params.children_query);
    }

    clear_backend_graph(params.state.nodes.keys().copied(), &backend.command_sender);
    reset_sync_state(&mut sync_state);

    params.audio_graph.wires.clear();
    params.state.wires.clear();
    params.state.nodes.clear();
    if let Some(ref mut stack) = undo_stack {
        stack.clear();
    }

    let bounds = calculate_graph_bounds(&new_state);

    let mut parent = params.world_res.as_ref().map(|r| r.0);
    if parent.is_none()
        && let Some(e) = params.world_query.iter().next()
    {
        parent = Some(e);
    }

    crate::ui::ui_actions::apply_state_to_world(
        &mut commands,
        &params.asset_server,
        &params.registry,
        &mut params.audio_graph,
        &mut params.state,
        new_state,
        parent,
    );

    let is_initial_load = !*has_loaded_initial;
    *has_loaded_initial = true;
    let transport_is_playing =
        should_autoplay_preset_for_target(cfg!(target_arch = "wasm32"), is_initial_load);
    let preset_bpm = resolve_preset_bpm(&mut params.state);
    commands.insert_resource(crate::audio::music::Transport {
        is_playing: transport_is_playing,
        bpm: preset_bpm,
        ..Default::default()
    });
    if let Some(timeline) = params
        .state
        .get_global_mut::<audio_engine::modules::timeline::TimelineState>()
    {
        timeline.playing = transport_is_playing;
    } else {
        params
            .state
            .insert_global(Box::new(audio_engine::modules::timeline::TimelineState {
                playing: transport_is_playing,
                ..Default::default()
            }));
    }

    commands.insert_resource(scan_default_voice_ids(&params.state));
    #[cfg(feature = "std")]
    commands.insert_resource(crate::audio::persistence::ActivePatchTitle(
        event.0.name().to_string(),
    ));

    if let Some(b) = bounds
        && let Some(window) = params.window_query.iter().next()
    {
        frame_graph_to_viewport(
            b,
            window,
            &mut params.interaction_state,
            &mut params.world_style_query,
        );
    }
}

/// System to trigger loading the initial preset on startup.
pub fn load_initial_preset(mut commands: Commands) {
    info!("Triggering Initial Preset Load");
    let preset = match std::env::var("TONARACK_INITIAL_PRESET") {
        Ok(preset_str) => Preset::from_query(&preset_str).unwrap_or_else(|| {
            warn!(
                "Unknown preset specified in TONARACK_INITIAL_PRESET: {}. Defaulting to EurorackVibes.",
                preset_str
            );
            Preset::EurorackVibes
        }),
        Err(std::env::VarError::NotPresent) => Preset::EurorackVibes,
        Err(std::env::VarError::NotUnicode(_)) => {
            warn!("TONARACK_INITIAL_PRESET contains invalid UTF-8; defaulting to EurorackVibes.");
            Preset::EurorackVibes
        }
    };
    commands.write_message(LoadPresetEvent(preset));
}

#[cfg(test)]
mod tests;
