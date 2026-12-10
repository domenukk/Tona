//! Feature-gated DSP module registrations for `ModuleRegistry`.

#[cfg(feature = "convolution-ir")]
use super::MODULE_CONVOLUTION;
#[cfg(feature = "super-nodes")]
use super::MODULE_MASTER_BUS;
#[cfg(any(
    feature = "all_modules",
    feature = "synth-fx",
    feature = "convolution-ir",
    feature = "spatial-3d",
    feature = "super-nodes"
))]
use super::{Box, ModuleDescriptor, ModuleRegistry};
#[cfg(feature = "spatial-3d")]
use super::{MODULE_AMBISONICS_ENCODE, MODULE_ATMOS, MODULE_SPATIAL_3D};
#[cfg(feature = "all_modules")]
use super::{
    MODULE_AUDIO_IN, MODULE_COMPING, MODULE_DJ_FILTER, MODULE_DJ_MIXER, MODULE_DJ_STEMS,
    MODULE_DJ_STEMS_AUTO, MODULE_EXPRESSION_MAP, MODULE_GROOVE, MODULE_MIDI_CC, MODULE_PITCH_LOCK,
    MODULE_SAMPLING_RECORDER, MODULE_TIMELINE, MODULE_TUNING, MODULE_VISUALIZER, MODULE_VOCODER,
    MODULE_WFS,
};
#[cfg(feature = "synth-fx")]
use super::{
    MODULE_DE_ESSER, MODULE_MODAL_SYNTH, MODULE_MULT, MODULE_NITRO, MODULE_PITCH_SHIFTER,
    MODULE_PUNCH, MODULE_SPRING_REVERB, MODULE_TRACK_BUS,
};

#[cfg(any(
    feature = "all_modules",
    feature = "synth-fx",
    feature = "convolution-ir",
    feature = "spatial-3d",
    feature = "super-nodes"
))]
impl ModuleRegistry {
    pub(super) fn register_feature_gated(reg: &mut Self) {
        #[cfg(feature = "all_modules")]
        {
            reg.register(ModuleDescriptor {
                name: MODULE_GROOVE,
                category: "sequencer",
                aliases: &["swing", "shuffle"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Swing, shuffle, and groove template processing.",
                factory: || Box::new(crate::modules::groove::GrooveNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_TUNING,
                category: "utility",
                aliases: &["tuner", "microtonal"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Micro-tonal tuning and scale mapping.",
                factory: || Box::new(crate::modules::tuning_node::TuningNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DJ_MIXER,
                category: "utility",
                aliases: &[],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "DJ mixer with crossfader, EQ, and cue routing.",
                factory: || Box::new(crate::modules::dj_mixer::DjMixerNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_PITCH_LOCK,
                category: "effect",
                aliases: &[
                    "tune",
                    "pitch_correct",
                    "vocal_tune",
                    "harmonizer_lock",
                ],
                parameter_aliases: &[
                    ("retune", "speed"),
                    ("key", "root"),
                    ("formant", "formant_shift"),
                    ("transpose", "pitch_shift"),
                    ("shift", "pitch_shift"),
                    ("width", "spread"),
                ],
                macro_parameters: &[],
                description: "Real-time vocal pitch correction, MIDI melody lock, and polyphonic chord harmonizer.",
                factory: || Box::new(crate::modules::pitch_lock::PitchLockNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_VOCODER,
                category: "effect",
                aliases: &["voice_synth"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Channel vocoder (carrier/modulator spectral transfer).",
                factory: || Box::new(crate::modules::vocoder::VocoderNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_SAMPLING_RECORDER,
                category: "utility",
                aliases: &["recorder"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Record audio samples from input for one-shot/loop playback.",
                factory: || {
                    let (prod, _cons) = rtrb::RingBuffer::new(44100 * 10);
                    Box::new(crate::modules::sampling_recorder::SamplingRecorderNode::new(prod))
                },
            });

            reg.register(ModuleDescriptor {
                name: MODULE_COMPING,
                category: "utility",
                aliases: &["comp_lanes"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Multi-take comping and take-lane management.",
                factory: || Box::new(crate::modules::comping::CompingNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_AUDIO_IN,
                category: "synth",
                aliases: &["mic", "input"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Live audio input capture node.",
                factory: || Box::new(crate::modules::audio_in::AudioInNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DJ_FILTER,
                category: "filter",
                aliases: &[],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "DJ resonant filter with high-pass/low-pass sweep.",
                factory: || Box::new(crate::modules::dj_filter::DjFilterNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DJ_STEMS,
                category: "utility",
                aliases: &["stems"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "AI-based stem separation for DJ workflows.",
                factory: || Box::new(crate::modules::dj_stems::DjStemsNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DJ_STEMS_AUTO,
                category: "utility",
                aliases: &["autostems"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Automatic stem separation for DJ decks.",
                factory: || Box::new(crate::modules::dj_stems_auto::DjStemsAutoNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_EXPRESSION_MAP,
                category: "utility",
                aliases: &["articulation"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "MIDI articulation mapping for orchestral and expression patches.",
                factory: || {
                    Box::new(crate::modules::expression_map_node::ExpressionMapNode::default())
                },
            });

            reg.register(ModuleDescriptor {
                name: MODULE_MIDI_CC,
                category: "utility",
                aliases: &["cc"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "MIDI CC message generator and router.",
                factory: || Box::new(crate::modules::midi_cc::MidiCCNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_TIMELINE,
                category: "utility",
                aliases: &[],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Linear timeline playback for arrangement view.",
                factory: || Box::new(crate::modules::timeline::TimelineNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_VISUALIZER,
                category: "utility",
                aliases: &["viz", "scope"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Waveform and spectrum visualization for UI display.",
                factory: || Box::new(crate::modules::visualizer::VisualizerNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_WFS,
                category: "spatial",
                aliases: &["wfs", "wavefield"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Wave field synthesis for spatial audio rendering.",
                factory: || Box::new(crate::modules::wfs::WavefieldSynthesisNode::default()),
            });
        }

        #[cfg(feature = "synth-fx")]
        {
            reg.register(ModuleDescriptor {
                name: MODULE_SPRING_REVERB,
                category: "effect",
                aliases: &[],
                parameter_aliases: &[
                    ("decay", "feedback"),
                    ("room", "feedback"),
                    ("time", "tension"),
                    ("tone", "tension"),
                    ("damp", "damping"),
                    ("sat", "drive"),
                    ("saturation", "drive"),
                    ("springs", "spring_count"),
                    ("num_springs", "spring_count"),
                    ("count", "spring_count"),
                ],
                macro_parameters: &[],
                description: "Physical spring reverb model with dispersive delay lines.",
                factory: || Box::new(crate::modules::spring_reverb::SpringReverbNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_PITCH_SHIFTER,
                category: "effect",
                aliases: &["pitchshift", "harmonizer"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Real-time pitch shifting with formant preservation.",
                factory: || Box::new(crate::modules::pitch_shifter::PitchShifterNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DE_ESSER,
                category: "dynamics",
                aliases: &["sibilance"],
                parameter_aliases: &[("thresh", "threshold")],
                macro_parameters: &[],
                description: "Sibilance-targeted dynamic EQ (de-esser).",
                factory: || Box::new(crate::modules::de_esser::DeEsserNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_NITRO,
                category: "filter",
                aliases: &["nitro_synth"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Dual state-variable filter with cross-modulation.",
                factory: || Box::new(crate::modules::nitro::NitroNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_PUNCH,
                category: "dynamics",
                aliases: &["impact"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Transient punch enhancement effect.",
                factory: || Box::new(crate::modules::punch::PunchNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_MODAL_SYNTH,
                category: "synth",
                aliases: &["modal"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Physical-modeling modal synthesis via parallel resonant filters.",
                factory: || Box::new(crate::modules::modal_synth::ModalSynthNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_MULT,
                category: "utility",
                aliases: &["signal_mult", "splitter"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Signal multiplier / splitter utility.",
                factory: || Box::new(crate::modules::mult::MultNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_TRACK_BUS,
                category: "utility",
                aliases: &["bus", "group"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Track-level bus for grouping and submix routing.",
                factory: || Box::new(crate::modules::track_bus::TrackBusNode::default()),
            });
        }

        #[cfg(feature = "convolution-ir")]
        reg.register(ModuleDescriptor {
            name: MODULE_CONVOLUTION,
            category: "effect",
            aliases: &["convo", "cab", "ir"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Partitioned zero-alloc FFT convolution reverb with runtime IR swaps.",
            factory: || Box::new(crate::modules::convolution::ConvolutionNode::default()),
        });

        #[cfg(feature = "spatial-3d")]
        {
            reg.register(ModuleDescriptor {
                name: MODULE_AMBISONICS_ENCODE,
                category: "spatial",
                aliases: &["ambisonics", "ambi"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Ambisonics spatial audio encoder.",
                factory: || Box::new(crate::modules::spatial::AmbisonicsEncodeNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_ATMOS,
                category: "spatial",
                aliases: &["dolby_atmos"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "Dolby Atmos spatial audio renderer.",
                factory: || Box::new(crate::modules::spatial::AtmosNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_SPATIAL_3D,
                category: "spatial",
                aliases: &["spatial3d", "binaural3d", "emitter3d"],
                parameter_aliases: &[
                    ("dist", "distance"),
                    ("az", "azimuth"),
                    ("el", "elevation"),
                    ("occl", "occlusion"),
                    ("cabin", "cabin_seal"),
                    ("temp", "temperature_c"),
                    ("hum", "humidity_pct"),
                ],
                macro_parameters: &["distance", "azimuth", "elevation", "occlusion", "cabin_seal"],
                description: "Zero-alloc 3D binaural emitter with ISO 9613-1 air absorption, occlusion/cabin-seal LPF, 343 m/s fractional delay, and HRTF decoding.",
                factory: || Box::new(crate::modules::spatial_3d::Spatial3dNode::default()),
            });
        }

        #[cfg(feature = "super-nodes")]
        reg.register(ModuleDescriptor {
            name: MODULE_MASTER_BUS,
            category: "utility",
            aliases: &["master", "out"],
            parameter_aliases: &[
                ("style", "preset"),
                ("mono_cutoff", "mono_crossover"),
                ("mono_freq", "mono_crossover"),
                ("mono_bypass", "mono_off"),
                ("exciter_bypass", "exciter_off"),
                ("balance_bypass", "balance_off"),
                ("loudness_bypass", "loudness_off"),
                ("sc_hpf", "comp_sc_hpf"),
                ("sidechain_hpf", "comp_sc_hpf"),
                ("comp_sidechain_hpf", "comp_sc_hpf"),
                ("exciter", "exciter_mix"),
                ("air", "exciter_mix"),
            ],
            macro_parameters: &[],
            description: "Master bus with EQ, compressor, true-peak ceiling, metering, and presets (Default, Club, Warm, Dynamic, Cinematic, Transparent).",
            factory: || Box::new(crate::modules::master_bus::MasterBusNode::default()),
        });
    }
}
