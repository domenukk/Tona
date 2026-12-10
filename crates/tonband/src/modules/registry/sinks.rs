//! Registration of visual and external signal sink modules for `ModuleRegistry`.

use alloc::boxed::Box;

use super::{ModuleDescriptor, ModuleRegistry};
#[cfg(all(feature = "std", feature = "all_modules"))]
use crate::modules::names::MODULE_NET_DSP;
#[cfg(feature = "all_modules")]
use crate::modules::names::{
    MODULE_ARRANGER_CLOCK, MODULE_AUDIO_TO_MIDI, MODULE_DJ_STEM_MIXER, MODULE_EXTERNAL_HARDWARE_FX,
    MODULE_FROZEN_TRACK, MODULE_HARDWARE_PING, MODULE_NOTE_TO_FREQUENCY,
};
use crate::modules::names::{
    MODULE_AUDIO_MOD_MATRIX, MODULE_CORRELATION_METER, MODULE_CV_OUT, MODULE_DMX_OUT,
    MODULE_LOUDNESS_NORMALIZER, MODULE_LUFS_METER, MODULE_MACRO_RACK, MODULE_MID_SIDE,
    MODULE_MIDI_OUTPUT, MODULE_MIXER, MODULE_MONO_MAKER, MODULE_OSC_OUT, MODULE_PERFORMANCE_FX,
    MODULE_SATURATION, MODULE_SEQUENCER, MODULE_SHIMMER, MODULE_SHM_OUT, MODULE_SPECTRUM_ANALYZER,
    MODULE_TAPE_EFFECT, MODULE_TAPE_LOOP, MODULE_TIME_STRETCH, MODULE_TRANSIENT_SHAPER,
    MODULE_TRUE_PEAK_MAXIMIZER, MODULE_TRUE_PEAK_METER, MODULE_VIDEO_OUT, MODULE_VU_METER,
    MODULE_WAVEFOLDER,
};
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
use crate::modules::names::{MODULE_CLAP, MODULE_VST3};
#[cfg(feature = "synth-fx")]
use crate::modules::names::{
    MODULE_EFFECTS_PROCESSOR, MODULE_MOD_EFFECT, MODULE_SPECTRAL, MODULE_VOICE_COMBINER,
};

impl ModuleRegistry {
    /// Registers visual and external signal sink modules into the registry.
    pub(crate) fn register_sinks(reg: &mut Self) {
        reg.register(ModuleDescriptor {
            name: MODULE_VIDEO_OUT,
            category: "utility",
            aliases: &["video", "gpu_video"],
            parameter_aliases: &[
                ("preset", "palette"),
                ("preset_id", "palette"),
                ("style", "palette"),
                ("scene", "palette"),
                ("spectrum", "spectrum_mode"),
                ("scope", "scope_mode"),
                ("theme", "color_theme"),
                ("hue", "hue_shift"),
                ("mirror", "mirror_mode"),
                ("bloom_intensity", "bloom"),
                ("glow", "bloom"),
                ("shake", "camera_shake"),
                ("kaleido", "kaleidoscope"),
                ("shape_morph", "morph"),
                ("geometry_morph", "morph"),
                ("scene_b", "target_scene"),
                ("morph_target", "target_scene"),
                ("next_scene", "target_scene"),
                ("blend_scene", "target_scene"),
                ("crossfade", "scene_mix"),
                ("scene_blend", "scene_mix"),
                ("morph_mix", "scene_mix"),
                ("transition", "transition_mode"),
                ("morph_style", "transition_mode"),
                ("blend_mode", "transition_mode"),
                ("stem_0", "stem_kick"),
                ("stem_1", "stem_snare"),
                ("stem_2", "stem_hat"),
                ("stem_3", "stem_bass"),
                ("stem_4", "stem_lead"),
                ("stem_5", "stem_pad"),
                ("stem_6", "stem_vocal"),
                ("stem_7", "stem_fx"),
                ("stem_perc", "stem_vocal"),
                ("kick", "stem_kick"),
                ("snare", "stem_snare"),
                ("hat", "stem_hat"),
                ("bass", "stem_bass"),
                ("lead", "stem_lead"),
                ("pad", "stem_pad"),
                ("vocal", "stem_vocal"),
                ("perc", "stem_vocal"),
                ("fx", "stem_fx"),
            ],
            macro_parameters: &[],
            description: module_doc!("video_out.md"),
            factory: || Box::new(crate::modules::video_out::VideoOutNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_OSC_OUT,
            category: "utility",
            aliases: &["osc_sink", "osc_sender"],
            parameter_aliases: &[
                ("input", "in"),
                ("audio", "in"),
                ("sig", "in"),
                ("value", "in"),
                ("val", "in"),
                ("v", "in"),
                ("arg0", "in"),
                ("arg1", "in"),
                ("fps", "rate"),
                ("rate_hz", "rate"),
                ("hz", "rate"),
            ],
            macro_parameters: &[],
            description: module_doc!("osc_out.md"),
            factory: || Box::new(crate::modules::osc_out::OscOutNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DMX_OUT,
            category: "utility",
            aliases: &["dmx", "artnet", "sacn"],
            parameter_aliases: &[
                ("input", "in"),
                ("audio", "in"),
                ("dimmer", "in"),
                ("dim", "in"),
                ("intensity", "in"),
                ("brightness", "in"),
                ("r", "in"),
                ("red", "in"),
                ("g", "ch2"),
                ("green", "ch2"),
                ("b", "ch3"),
                ("blue", "ch3"),
                ("w", "ch4"),
                ("white", "ch4"),
                ("strobe", "ch4"),
                ("uni", "universe"),
                ("subnet", "universe"),
                ("start_channel", "channel"),
                ("ch", "channel"),
                ("dmx_channel", "channel"),
                ("start_ch", "channel"),
                ("slots", "slot_count"),
                ("count", "slot_count"),
                ("fps", "rate"),
                ("rate_hz", "rate"),
            ],
            macro_parameters: &[],
            description: module_doc!("dmx_out.md"),
            factory: || Box::new(crate::modules::dmx_out::DmxOutNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SHM_OUT,
            category: "utility",
            aliases: &["shm_sink", "shm"],
            parameter_aliases: &[
                ("input", "in"),
                ("audio", "in"),
                ("cv0", "in"),
                ("cv_0", "in"),
                ("cv1", "aux1"),
                ("cv_1", "aux1"),
                ("cv2", "aux2"),
                ("cv_2", "aux2"),
                ("fps", "rate"),
                ("rate_hz", "rate"),
            ],
            macro_parameters: &[],
            description: module_doc!("shm_out.md"),
            factory: || Box::new(crate::modules::shm_sink::ShmSinkNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MIDI_OUTPUT,
            category: "utility",
            aliases: &["midi_out", "midi_sink"],
            parameter_aliases: &[
                ("in", "midi_in"),
                ("midi", "midi_in"),
                ("notes", "midi_in"),
                ("value", "midi_in"),
                ("val", "midi_in"),
                ("cc_val", "midi_in"),
                ("ch", "channel"),
                ("midi_channel", "channel"),
                ("cc", "cc_number"),
                ("cc_num", "cc_number"),
                ("controller", "cc_number"),
            ],
            macro_parameters: &[],
            description: module_doc!("midi_output.md"),
            factory: || Box::new(crate::modules::midi_output::MidiOutputNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CV_OUT,
            category: "utility",
            aliases: &["control_voltage", "cv"],
            parameter_aliases: &[
                ("input", "in"),
                ("cv", "in"),
                ("audio", "in"),
                ("signal", "in"),
                ("min", "min_voltage"),
                ("max", "max_voltage"),
                ("ch", "channel"),
                ("hw_channel", "channel"),
                ("output_channel", "channel"),
            ],
            macro_parameters: &[],
            description: module_doc!("cv_out.md"),
            factory: || Box::new(crate::modules::cv_out::ControlVoltageOutNode::default()),
        });

        #[cfg(all(feature = "std", feature = "all_modules"))]
        reg.register(ModuleDescriptor {
            name: MODULE_NET_DSP,
            category: "utility",
            aliases: &["network_dsp"],
            parameter_aliases: &[
                ("in", "audio_in"),
                ("input", "audio_in"),
                ("audio", "audio_in"),
            ],
            macro_parameters: &[],
            description: module_doc!("net_dsp.md"),
            factory: || Box::new(crate::modules::net_dsp::NetworkDspNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MONO_MAKER,
            category: "utility",
            aliases: &["mono"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Mono bass maker (collapses low frequencies to centre).",
            factory: || Box::new(crate::modules::mono_maker::MonoMakerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MID_SIDE,
            category: "utility",
            aliases: &["ms"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Mid/side encoder and decoder for stereo manipulation.",
            factory: || Box::new(crate::modules::mid_side::MidSideNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MIXER,
            category: "utility",
            aliases: &["summing", "layer", "rack"],
            parameter_aliases: &[("vol", "gain"), ("volume", "gain")],
            macro_parameters: &[],
            description: "Multi-channel summing mixer bus with per-channel gain and pan.",
            factory: || Box::new(crate::modules::mixer::MixerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LUFS_METER,
            category: "utility",
            aliases: &["meter", "lufs"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "EBU R128 loudness and peak audio metering.",
            factory: || Box::new(crate::modules::metering::LufsMeterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TRUE_PEAK_METER,
            category: "utility",
            aliases: &["tpmeter", "dbtp_meter"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "BS.1770 4x inter-sample true-peak meter with a running dBTP output.",
            factory: || Box::new(crate::modules::metering::TruePeakMeterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LOUDNESS_NORMALIZER,
            category: "dynamics",
            aliases: &["normalizer", "loudness_agc"],
            parameter_aliases: &[
                ("target", "target_lufs"),
                ("max_makeup", "max_makeup_db"),
                ("min_makeup", "min_makeup_db"),
            ],
            macro_parameters: &[],
            description: "Slow programme-loudness normalizer driving makeup gain toward a LUFS target.",
            factory: || {
                Box::new(crate::modules::loudness_normalizer::LoudnessNormalizerNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TRUE_PEAK_MAXIMIZER,
            category: "dynamics",
            aliases: &["tp_maximizer", "tplimiter"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Look-ahead true-peak limiter holding the output under a dBTP ceiling.",
            factory: || {
                Box::new(crate::modules::true_peak_maximizer::TruePeakMaximizerNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TAPE_EFFECT,
            category: "effect",
            aliases: &["tape", "tonband", "tapewarmth", "tapesaturator", "tapex"],
            parameter_aliases: &[
                ("sat", "drive"),
                ("warmth", "drive"),
                ("saturation", "drive"),
                ("flutter", "flutter_depth"),
                ("wow", "wow_depth"),
                ("bump", "head_bump"),
            ],
            macro_parameters: &[],
            description: "Analog tape saturation, wow/flutter, and warmth effect.",
            factory: || Box::new(crate::modules::tape_effect::TapeEffectNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TRANSIENT_SHAPER,
            category: "dynamics",
            aliases: &["transient", "punch_shaper", "snap"],
            parameter_aliases: &[("snap", "attack"), ("punch", "attack"), ("body", "sustain")],
            macro_parameters: &[],
            description: "Transient attack punch and sustain body dynamics shaper.",
            factory: || Box::new(crate::modules::transient_shaper::TransientShaperNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SATURATION,
            category: "dynamics",
            aliases: &["saturate", "saturator", "warmth", "warmth_drive"],
            parameter_aliases: &[("sat", "drive"), ("gain", "drive"), ("color", "tone")],
            macro_parameters: &[],
            description: "Non-linear analog harmonic saturation and warmth.",
            factory: || Box::new(crate::modules::saturation::SaturationNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_WAVEFOLDER,
            category: "distortion",
            aliases: &["folder", "wavefold"],
            parameter_aliases: &[("drive", "folds"), ("fold", "folds")],
            macro_parameters: &[],
            description: "West-coast style harmonic wavefolder distortion.",
            factory: || Box::new(crate::modules::wavefolder::WavefolderNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SHIMMER,
            category: "effect",
            aliases: &["shimmer_reverb"],
            parameter_aliases: &[
                ("room", "size"),
                ("decay", "size"),
                ("shimmer_mix", "shimmer"),
                ("pitch", "shimmer"),
            ],
            macro_parameters: &[],
            description: "Pitch-shifting octave shimmer algorithmic reverb.",
            factory: || Box::new(crate::modules::shimmer::ShimmerNode::default()),
        });

        #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
        reg.register(ModuleDescriptor {
            name: MODULE_VST3,
            category: "synth",
            aliases: &["vst3", "vst", "vst3_plugin"],
            parameter_aliases: &[("param_id", "param_mod_id")],
            macro_parameters: &[],
            description: module_doc!("vst3.md"),
            factory: || Box::new(crate::modules::vst3::SandboxedVst3Node::default()),
        });

        #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
        reg.register(ModuleDescriptor {
            name: MODULE_CLAP,
            category: "synth",
            aliases: &["clap_plugin", "clap_host"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("clap_host.md"),
            factory: || Box::new(crate::modules::clap_host::ClapNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TAPE_LOOP,
            category: "effect",
            aliases: &["tape_delay", "reel_loop"],
            parameter_aliases: &[],
            macro_parameters: &["length", "speed", "pitch", "mix"],
            description: module_doc!("tape_loop.md"),
            factory: || Box::new(crate::modules::tape_loop::TapeLoopNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_PERFORMANCE_FX,
            category: "effect",
            aliases: &["perf_fx", "punch_in_fx", "stutter_fx"],
            parameter_aliases: &[],
            macro_parameters: &["stutter", "tape_stop", "filter_sweep", "mix"],
            description: module_doc!("performance_fx.md"),
            factory: || Box::new(crate::modules::performance_fx::PerformanceFxNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TIME_STRETCH,
            category: "effect",
            aliases: &["elastique", "phase_vocoder", "stretch"],
            parameter_aliases: &[],
            macro_parameters: &["time_ratio", "pitch", "mode", "grain_size"],
            description: "Real-time phase-vocoder and WSOLA time-stretching and pitch-shifting processor.",
            factory: || Box::new(crate::modules::time_stretch::TimeStretchNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_AUDIO_MOD_MATRIX,
            category: "modulator",
            aliases: &["mod_matrix", "matrix_router"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "16x16 audio-rate modulation routing matrix with per-route smoothing, curves, and polarity.",
            factory: || Box::new(crate::modules::audio_mod_matrix::AudioModMatrixNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MACRO_RACK,
            category: "effect",
            aliases: &["macro_processor", "parallel_rack"],
            parameter_aliases: &[],
            macro_parameters: &["low_crossover", "high_crossover", "chain_selector"],
            description: "16-Macro multi-target rack processor with parallel Mid/Side, 3-band Linkwitz-Riley split, and chain morphing.",
            factory: || Box::new(crate::modules::macro_rack::MacroRackNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SEQUENCER,
            category: "sequencer",
            aliases: &["step_sequencer", "universal_sequencer"],
            parameter_aliases: &[],
            macro_parameters: &["pattern", "groove_amount", "quantize"],
            description: module_doc!("universal_sequencer.md"),
            factory: || Box::new(crate::modules::sequencer::SequencerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CORRELATION_METER,
            category: "utility",
            aliases: &["phase_meter", "corr_meter"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Stereo phase correlation meter (-1.0 out-of-phase to +1.0 mono).",
            factory: || Box::new(crate::modules::metering::CorrelationMeterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SPECTRUM_ANALYZER,
            category: "utility",
            aliases: &["spectrum_meter", "fft_analyzer"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "32-band real-time FFT spectrum analyzer.",
            factory: || Box::new(crate::modules::metering::SpectrumAnalyzerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_VU_METER,
            category: "utility",
            aliases: &["vu", "rms_meter"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "High-resolution RMS and peak VU level meter.",
            factory: || Box::new(crate::modules::metering::VuMeterNode::default()),
        });

        #[cfg(feature = "synth-fx")]
        {
            reg.register(ModuleDescriptor {
                name: MODULE_MOD_EFFECT,
                category: "effect",
                aliases: &["modulation_effect", "multi_mod"],
                parameter_aliases: &[],
                macro_parameters: &["mode", "time", "depth", "rate", "mix"],
                description: module_doc!("mod_effect.md"),
                factory: || Box::new(crate::modules::mod_effect::ModEffectNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_EFFECTS_PROCESSOR,
                category: "effect",
                aliases: &["multi_fx", "fx_chain", "effects_rack"],
                parameter_aliases: &[],
                macro_parameters: &["drive", "crush", "lofi", "trem", "chorus", "rate"],
                description: module_doc!("effects.md"),
                factory: || Box::new(crate::modules::effects_processor::EffectsNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_SPECTRAL,
                category: "effect",
                aliases: &["spectral_freeze", "spectral_blur", "fft_fx"],
                parameter_aliases: &[],
                macro_parameters: &["mix", "freeze", "blur", "gate_threshold"],
                description: module_doc!("spectral.md"),
                factory: || Box::new(crate::modules::spectral::SpectralNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_VOICE_COMBINER,
                category: "utility",
                aliases: &["poly_combiner", "unison_combiner"],
                parameter_aliases: &[],
                macro_parameters: &["input_count", "stereo_width"],
                description: module_doc!("voice_combiner.md"),
                factory: || Box::new(crate::modules::voice_combiner::VoiceCombinerNode::default()),
            });
        }

        #[cfg(feature = "all_modules")]
        {
            reg.register(ModuleDescriptor {
                name: MODULE_AUDIO_TO_MIDI,
                category: "utility",
                aliases: &["pitch_to_midi", "audio2midi"],
                parameter_aliases: &[],
                macro_parameters: &["threshold", "min_freq", "max_freq"],
                description: module_doc!("audio_to_midi.md"),
                factory: || Box::new(crate::modules::audio_to_midi::AudioToMidiNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_NOTE_TO_FREQUENCY,
                category: "utility",
                aliases: &["note_to_freq", "mtof", "midi_to_hz"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: module_doc!("midi_utilities.md"),
                factory: || {
                    Box::new(crate::modules::midi_utilities::NoteToFrequencyNode::default())
                },
            });

            reg.register(ModuleDescriptor {
                name: MODULE_ARRANGER_CLOCK,
                category: "utility",
                aliases: &["clock_source", "transport_clock"],
                parameter_aliases: &[],
                macro_parameters: &["rate"],
                description: "Central transport clock generator emitting fractional beat phase and absolute beat position.",
                factory: || Box::new(crate::modules::arranger_clock::ArrangerClockNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_HARDWARE_PING,
                category: "utility",
                aliases: &["latency_ping", "hw_ping"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: module_doc!("hardware_ping.md"),
                factory: || Box::new(crate::modules::hardware_ping::HardwarePingNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_FROZEN_TRACK,
                category: "synth",
                aliases: &["bounced_track", "freeze_track"],
                parameter_aliases: &[],
                macro_parameters: &["gain"],
                description: module_doc!("frozen_track.md"),
                factory: || Box::new(crate::modules::frozen_track::FrozenTrackNode::default()),
            });

            reg.register(ModuleDescriptor {
                name: MODULE_EXTERNAL_HARDWARE_FX,
                category: "utility",
                aliases: &["hw_insert", "external_fx"],
                parameter_aliases: &[],
                macro_parameters: &[],
                description: "External hardware insert effect processor with automatic round-trip latency compensation.",
                factory: || {
                    Box::new(
                        crate::modules::external_hardware_fx::ExternalHardwareFxNode::default(),
                    )
                },
            });

            reg.register(ModuleDescriptor {
                name: MODULE_DJ_STEM_MIXER,
                category: "utility",
                aliases: &["stem_mixer", "dj_4stem_mixer"],
                parameter_aliases: &[],
                macro_parameters: &["gain_vocals", "gain_drums", "gain_bass", "gain_melody"],
                description: "4-stem DJ mixer combining isolated Vocals, Drums, Bass, and Melody channels with smoothed stem faders.",
                factory: || Box::new(crate::modules::dj_mixer::DjStemMixerNode::default()),
            });
        }
    }
}
