//! Built-in audio processing modules.
//!
//! Each sub-module implements a specific audio node type (synthesizer,
//! effect, utility) as a `GraphNode` for use in the processing graph.

/// Re-export [`RecordMode`] from the graph layer for convenient access.
pub use crate::graph::RecordMode;

/// Receives MIDI from an external host input port.
pub mod external_midi_source;
/// Receives audio from an external host input port.
pub mod external_source;
/// Shared-memory inter-process audio transport.
pub mod shm;
pub use external_midi_source::ExternalMidiSourceNode;

/// MIDI articulation mapping for orchestral and expression patches.
#[cfg(feature = "all_modules")]
pub mod expression_map_node;
#[cfg(feature = "all_modules")]
pub use expression_map_node::{ExpressionMapNode, ExpressionMapNodeState};

/// Pattern-based arpeggiator with multiple play modes.
pub mod arpeggiator;
pub use arpeggiator::{ArpeggiatorNode, ArpeggiatorState};
/// Live audio input capture node.
#[cfg(feature = "all_modules")]
pub mod audio_in;
#[cfg(feature = "all_modules")]
pub use audio_in::AudioInNode;

/// Volume, pan, and gain staging amplifier.
pub mod amplifier;
pub use amplifier::{AmplifierNode, AmplifierState};
/// Additive synthesis with harmonic series control.
pub mod additive;
pub use additive::{AdditiveNode, AdditiveState};
/// Song arrangement and section management.
pub mod arranger;
pub use arranger::{ArrangerNode, ArrangerState};
/// `auto_pan` module.
pub mod auto_pan;
pub use auto_pan::{AutoPanNode, AutoPanState};
/// Audio clip playback with time-stretching and looping.
pub mod audio_clip;
pub use audio_clip::{AudioClipNode, AudioClipState};
/// Multi-take comping and take-lane management.
#[cfg(feature = "all_modules")]
pub mod comping;
#[cfg(feature = "all_modules")]
pub use comping::CompingNode;
/// Chord generation from single notes using scale and voicing rules.
pub mod chordifier;
pub use chordifier::{ChordifierNode, ChordifierState};
/// Polyphonic tuned resonant comb filter chord bank.
pub mod chord_resonator;
pub use chord_resonator::ChordResonatorNode;
/// Oversampled polynomial soft clipper.
pub mod soft_clipper;
pub use soft_clipper::SoftClipperNode;
/// 3-band Linkwitz-Riley multiband transient designer.
pub mod multiband_transient;
pub use multiband_transient::MultibandTransientNode;
/// Scene-based clip triggering for live performance.
pub mod clip_launcher;
pub use clip_launcher::{ClipLauncherNode, ClipLauncherState};
/// Dynamics compressor with ratio, threshold, and sidechain support.
pub mod compressor;
pub use compressor::{CompressorNode, CompressorState};
/// Upward dynamics compressor / low-level detail booster.
pub mod upward_compressor;
pub use upward_compressor::UpwardCompressorNode;
/// Zero-delay feedback High-Pass and Low-Pass SVF filters.
pub mod high_pass;
pub use high_pass::{HighPassNode, LowPassNode};
/// Convolution reverb using impulse responses.
#[cfg(feature = "convolution-ir")]
pub mod convolution;
#[cfg(feature = "convolution-ir")]
pub use convolution::{ConvolutionNode, ConvolutionState, ConvolutionSwapRequest, PartitionedIr};
/// Streams audio to disk in real time.
#[cfg(feature = "std")]
pub mod disk_writer;
#[cfg(feature = "std")]
pub use disk_writer::DiskWriterNode;
/// Record audio samples from input for one-shot/loop playback.
#[cfg(feature = "all_modules")]
pub mod sampling_recorder;
#[cfg(feature = "all_modules")]
pub use sampling_recorder::SamplingRecorderNode;

/// Stereo delay with tempo sync, ping-pong, and feedback.
pub mod delay;
pub use delay::{DelayNode, DelayState};
/// Waveshaping and saturation distortion with multiple algorithms.
pub mod distortion;
pub use distortion::{DistortionNode, DistortionState};
/// Pure-Rust Neural Amp Modeler (`.nam`) amplifier, pedal, and studio gear modeler.
pub mod neural_amp;
pub use neural_amp::{NamDspModel, NamLoadedMessage, NeuralAmpNode, NeuralAmpState};
/// DJ deck with beatmatching, cueing, and transport controls.
pub mod dj_deck;
pub use dj_deck::{DjDeckNode, DjDeckState};
/// Drum machine with sample loading and pattern sequencing.
#[cfg(feature = "fundsp-drums")]
pub mod drum_machine;
/// 128-pad Drum Rack instrument with choke groups and return busses.
pub mod drum_rack;
pub use drum_rack::{DrumRackNode, DrumRackPadState};
/// 16-Macro multi-target rack processor with parallel Mid/Side, 3-band Linkwitz-Riley split, and chain morphing.
pub mod macro_rack;
pub use macro_rack::{Lr4ThreeBandSplitter, MacroRackNode, MacroRackProcessor, ParallelChainMode};
/// Multi-effect chain processor (tremolo, chorus, phaser, etc.).
#[cfg(feature = "synth-fx")]
pub mod effects_processor;
#[cfg(feature = "synth-fx")]
pub use effects_processor::{EffectsNode, EffectsState};
/// ADSR envelope generator for modulation routing.
pub mod envelope;
pub use envelope::{EnvelopeNode, EnvelopeState};
/// Amplitude envelope follower for sidechain and dynamics.
pub mod envelope_follower;
pub use envelope_follower::{EnvelopeFollowerNode, EnvelopeFollowerState};
/// Parametric equalizer with shelving, peaking, and high/low-pass bands.
pub mod eq;
pub use eq::{EqNode, EqState};
/// High-frequency harmonic exciter / air enhancer.
pub mod exciter;
pub use exciter::ExciterNode;
/// Linear-phase FIR parametric EQ for mastering (zero phase distortion).
pub mod linear_phase_eq;
pub use linear_phase_eq::{LinearPhaseEqNode, LinearPhaseEqState};
/// Switchable filter types (low-pass, high-pass, band-pass, notch).
pub mod filter_selection;
pub use filter_selection::{FilterSelectionNode, FilterSelectionState};
/// Euclidean rhythm generator.
pub mod euclidean;
pub use euclidean::{EuclideanSequencerNode, EuclideanSequencerState};
/// 4-operator FM synthesis with algorithm selection and modulation matrix.
pub mod fm;
/// Multi-sample instrument with velocity layers and round-robin.
///
/// Compiled whenever `super-nodes` is enabled (for the heavy `SamplerNode`) or
/// `all_modules` is enabled (for the shared disk-streamer backend/constants that
/// `frozen_track` reuses). Without `super-nodes`, only the lightweight
/// `backend`/`constants` submodules are built; the `SamplerNode` itself stays
/// gated behind `super-nodes`.
#[cfg(any(feature = "super-nodes", feature = "all_modules"))]
pub mod sampler;
pub use fm::{FmSynthNode, FmSynthState};
/// Granular synthesis with real-time grain manipulation.
pub mod granular;
pub use granular::{GranularNode, GranularState};

/// `bitcrusher` module.
pub mod bitcrusher;
pub use bitcrusher::{BitcrusherNode, BitcrusherState};

/// `grain_delay` module.
pub mod grain_delay;
pub use grain_delay::{GrainDelayNode, GrainDelayState};
/// Multi-tap polyrhythmic delay line with per-tap pitch shifting and reverse playback.
pub mod multitap_delay;
pub use multitap_delay::MultiTapDelayNode;

/// Classic 4-pole resonant transistor ladder filter.
pub mod ladder_filter;
/// Sample-accurate transport clock and metronome click generator.
pub mod metronome;
/// Dedicated dual-transistor 2-pole Sallen-Key filter module.
pub mod sallen_key;
/// Zero-delay feedback filter.
pub mod zdf_filter;
pub use ladder_filter::{LadderFilterNode, LadderFilterState};
pub use zdf_filter::{ZdfFilterNode, ZdfFilterState, ZdfFilterType};
/// Low-frequency oscillator for parameter modulation.
pub mod lfo;
pub use lfo::{LfoNode, LfoState};
/// Brick-wall look-ahead limiter for mix-bus protection.
pub mod limiter;
pub use limiter::{LimiterNode, LimiterState};

/// Multi-layer looper with overdub, undo, and transport sync.
pub mod live_looper;
mod live_looper_mix;
pub use live_looper::{LiveLooperNode, LiveLooperState};
/// Looper module (Looper(bars: N)).
pub mod looper;
pub use looper::{LooperNode, LooperState};
/// True-peak maximizer: final master-bus true-peak-safety + loudness stage.
pub mod true_peak_maximizer;
pub use true_peak_maximizer::TruePeakMaximizerNode;
/// Static programme-loudness finalizer (one gain + true-peak ceiling, latency aligned).
pub mod loudness_finalizer;
/// Programme-loudness normalizer: master-bus loudness-target stage.
pub mod loudness_normalizer;
pub use loudness_normalizer::LoudnessNormalizerNode;
/// Relative three-band tonal balancer: master-bus spectral-balance stage.
pub mod spectral_balancer;
pub use spectral_balancer::SpectralBalancerNode;
/// Multi-band dynamic spectral de-masking node.
pub mod spectral_demask;
pub use spectral_demask::SpectralDemaskNode;
/// Master bus with built-in EQ, compression, and metering.
#[cfg(feature = "super-nodes")]
pub mod master_bus;
/// Routes MIDI events to external hardware or software instruments.
pub mod midi_output;
pub use midi_output::MidiOutputNode;
/// Multi-channel mixer with sends, mutes, and solo.
pub mod mixer;
pub use mixer::{MixerNode, MixerState};
/// Time-based modulation effects (chorus, flanger, phaser).
#[cfg(feature = "synth-fx")]
pub mod mod_effect;
#[cfg(feature = "synth-fx")]
pub use mod_effect::{ModEffectNode, ModEffectState};
/// Audio-rate modulation matrix.
pub mod audio_mod_matrix;
pub use audio_mod_matrix::{AudioModMatrixNode, AudioModMatrixState};
/// Signal multiplier / splitter utility.
#[cfg(feature = "synth-fx")]
pub mod mult;
#[cfg(feature = "synth-fx")]
pub use mult::{MultNode, MultState};
/// Multi-band dynamics compressor with crossover control.
pub mod multiband_compressor;
pub use multiband_compressor::{MultibandCompressorNode, MultibandCompressorState};
/// 4-band dynamics processor (Compressor/Expander + Sidechain + Visual Transfer Curve).
pub mod multiband_comp;
pub use multiband_comp::{DynamicsBand, DynamicsMode, DynamicsTransferCurve, MultibandCompNode};

/// White, pink, and coloured noise generator.
pub mod noise;
pub use noise::{NoiseNode, NoiseState};
/// Dynamics noise gate with threshold and hysteresis.
pub mod noise_gate;
pub use noise_gate::{NoiseGateNode, NoiseGateState};
/// Nitro polysynth engine (experimental).
#[cfg(feature = "synth-fx")]
pub mod nitro;
#[cfg(feature = "synth-fx")]
pub use nitro::{NitroNode, NitroState};
/// Tape saturation, wow/flutter, and lo-fi effect.
pub mod tape_effect;
pub use tape_effect::{TapeEffectNode, TapeEffectState};
/// Analog lo-fi cassette and vinyl degradation suite.
pub mod lofi_deck;
pub use lofi_deck::LoFiDeckNode;
/// Lossy psychoacoustic codec and MDCT masking simulator.
pub mod codec_loss;
pub use codec_loss::CodecLossNode;
/// Tape loop delay with speed, pitch, and mix control.
pub mod tape_loop;
pub use tape_loop::{TapeLoopNode, TapeLoopState};
/// Dedicated tape and tube saturation with tilt EQ and optional oversampling.
pub mod saturation;
pub use saturation::{SaturationNode, SaturationState};

/// Basic waveform oscillator (sine, saw, square, triangle).
pub mod oscillator;
pub use oscillator::{OscillatorNode, OscillatorState};
/// Phase Distortion synthesis engine.
pub mod phase_distortion;
pub use phase_distortion::PhaseDistortionNode;
/// `overdrive` module.
pub mod overdrive;
pub use overdrive::{OverdriveNode, OverdriveState};
/// Tunable comb filter (notches/peaks at multiples of a tuning frequency).
pub mod comb;
pub use comb::{CombNode, CombState};
/// Vowel formant filter (parallel band-pass resonator bank).
pub mod formant;
pub use formant::{FormantNode, FormantState};
/// Final audio output node connected to the hardware DAC.
pub mod output;
pub use output::{OutputNode, OutputState};
/// Oversampling wrapper for anti-aliased processing.
#[cfg(feature = "synth-fx")]
pub mod oversample;
#[cfg(feature = "synth-fx")]
pub use oversample::OversampleNode;
/// Live performance effects (stutter, tape stop, filter sweep).
pub mod performance_fx;
pub use performance_fx::{PerformanceFxNode, PerformanceFxState};
/// All-pass phaser effect with LFO modulation.
pub mod phaser;
pub use phaser::{PhaserNode, PhaserState};
/// `ping_pong_delay` module.
pub mod ping_pong_delay;
pub use ping_pong_delay::{PingPongDelayNode, PingPongDelayState};
/// Real-time pitch shifting with formant preservation.
pub mod pitch_shifter;
pub use pitch_shifter::{PitchShifterNode, PitchShifterState};

/// Polyphonic subtractive synthesizer with per-voice modulation.
pub mod poly_synth;
pub use poly_synth::{PolySynthNode, PolySynthState};
/// Transient punch enhancement effect.
#[cfg(feature = "synth-fx")]
pub mod punch;
#[cfg(feature = "synth-fx")]
pub use punch::{PunchNode, PunchState};
/// Random value and trigger generator for modulation.
pub mod random;
pub use random::{RandomNode, RandomState};
/// Turing Machine probabilistic looping shift register sequencer.
pub mod turing_machine;
pub use turing_machine::TuringMachineNode;
/// Markov Chain scale-compliant melodic generator.
pub mod markov_sequencer;
pub use markov_sequencer::MarkovSequencerNode;
/// Eurorack multi-mode Boolean logic and ratchet generator.
pub mod logic_gate;
pub use logic_gate::LogicGateNode;
/// Resonant body / sympathetic string physical model.
pub mod resonator;
pub use resonator::{ResonatorNode, ResonatorState};
/// Feedback delay network (FDN) algorithmic reverb.
pub mod reverb;
pub use reverb::{FdnReverb, ReverbNode, ReverbState};
/// Step sequencer with pattern editing, MIDI output, and MPE.
pub mod sequencer;
pub use sequencer::SequencerNode;

pub use crate::data_model::SequencerState;
/// `shimmer` module.
pub mod shimmer;
pub use shimmer::{ShimmerNode, ShimmerState};
/// MIDI CC message generator and router.
#[cfg(feature = "all_modules")]
pub mod midi_cc;
/// MIDI utility nodes (transpose, channel filter, velocity curve).
#[cfg(feature = "all_modules")]
pub mod midi_utilities;
/// FFT-based spectral processing (freeze, blur, smear).
#[cfg(feature = "synth-fx")]
pub mod spectral;
#[cfg(feature = "synth-fx")]
pub use spectral::{SpectralNode, SpectralState};
/// Spatial audio (3D panning, ambisonics, multichannel bed/object rendering).
#[cfg(feature = "spatial-3d")]
pub mod spatial;
#[cfg(feature = "spatial-3d")]
pub use spatial::{AmbisonicsEncodeNode, AtmosNode, AtmosState};
/// Zero-alloc 3D binaural emitter node (ISO 9613-1 air absorption, occlusion, 343 m/s delay, HRTF).
#[cfg(feature = "spatial-3d")]
pub mod spatial_3d;
#[cfg(feature = "spatial-3d")]
pub use spatial_3d::{Spatial3dNode, Spatial3dState};
/// Stereo width and mid/side balance adjustment.
pub mod stereo_imager;
#[cfg(feature = "super-nodes")]
pub use sampler::{SamplerNode, SamplerState};
pub use stereo_imager::{StereoImagerNode, StereoImagerState};
/// Classic subtractive synthesizer with oscillator, filter, and envelope.
pub mod synth;
/// 4-corner planar vector morphing synthesizer.
pub mod vector_synth;
pub use vector_synth::{VectorSynthNode, compute_vector_gains};
/// Subharmonic frequency divider oscillator.
pub mod subharmonic;
pub use subharmonic::SubharmonicNode;
/// Dedicated discrete analog drum circuit synthesizers.
pub mod drum_circuits;
pub use drum_circuits::{ClapSynthNode, HiHatSynthNode, KickSynthNode, SnareSynthNode};
/// Time-stretching node.
pub mod time_stretch;
pub use time_stretch::TimeStretchNode;
/// Warp marker alignment node.
pub mod warp;
pub use warp::{WarpNode, WarpState, map_beat_to_sample};

/// Shared helpers for loading Scala (.scl) and keyboard mapping (.kbm) tuning files.
pub(crate) mod tuning_helpers;
/// Shared voice allocation and MIDI dispatch for polyphonic synth nodes.
pub mod voice_manager;
pub use synth::SynthNode;
/// Linear timeline playback for arrangement view.
pub mod timeline;
pub use timeline::{TimelineNode, TimelineState};
/// Transient attack and sustain shaping.
pub mod transient_shaper;
pub use transient_shaper::TransientShaperNode;
/// `tremolo` module.
pub mod tremolo;
pub use tremolo::{TremoloNode, TremoloState};
/// Waveform and spectrum visualization for UI display.
#[cfg(feature = "all_modules")]
pub mod visualizer;
#[cfg(feature = "all_modules")]
pub use visualizer::VisualizerNode;
/// Zero-allocation audio-to-GPU visual feature tap and lock-free frame uniform bridge.
pub mod video_out;
pub use video_out::{
    MAX_VISUAL_STEMS, StemVisualFeatures, VISUAL_SCOPE_SAMPLES, VISUAL_SHADER_PARAMS,
    VISUAL_SPECTRUM_BINS, VideoOutNode, VisualFrameUniforms,
};
/// Persistent state for WASM DSP modules (always compiled for preset deserialization).
pub mod wasm_dsp_state;
pub use wasm_dsp_state::WasmDspState;
/// User-defined DSP via WASM module loading.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "wasmtime",
    feature = "all_modules"
))]
pub mod wasm_dsp;
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "wasmtime",
    feature = "all_modules"
))]
pub use wasm_dsp::WasmDspNode;
/// Karplus-Strong and waveguide physical modeling synthesis.
pub mod waveguide;
pub use self::waveguide::{WaveguideNode, WaveguideState};
/// `wavefolder` module.
pub mod wavefolder;
pub use wavefolder::{WavefolderNode, WavefolderState};
/// Wavetable oscillator with morphing and modulation.
pub mod wavetable;
pub use wavetable::{WavetableNode, WavetableState};
/// Howler feedback synthesizer.
pub mod howler;
pub use howler::HowlerNode;
/// Wave field synthesis for spatial audio rendering.
#[cfg(feature = "all_modules")]
pub mod wfs;
#[cfg(feature = "all_modules")]
pub use wfs::{WavefieldSynthesisNode, WavefieldSynthesisState};
/// Swing, shuffle, and groove template processing.
#[cfg(feature = "all_modules")]
pub mod groove;
#[cfg(feature = "all_modules")]
pub use groove::{GrooveNode, GrooveState};
/// Micro-tonal tuning and scale mapping.
#[cfg(feature = "all_modules")]
pub mod tuning_node;
#[cfg(feature = "all_modules")]
pub use tuning_node::{TuningNode, TuningState};
/// Real-time vocal pitch correction, MIDI melody lock, and polyphonic chord harmonizer.
#[cfg(feature = "all_modules")]
pub mod pitch_lock;
#[cfg(feature = "all_modules")]
pub use pitch_lock::{PitchLockNode, PitchLockState};
/// Frozen (bounced) track playback for CPU offloading.
#[cfg(feature = "all_modules")]
pub mod frozen_track;
#[cfg(feature = "all_modules")]
pub use frozen_track::FrozenTrackNode;
/// External hardware insert effect with latency compensation.
#[cfg(feature = "all_modules")]
pub mod external_hardware_fx;
#[cfg(feature = "all_modules")]
pub use external_hardware_fx::ExternalHardwareFxNode;

/// Track-level bus for grouping and submix routing.
#[cfg(feature = "synth-fx")]
pub mod track_bus;
#[cfg(feature = "synth-fx")]
pub use track_bus::TrackBusNode;
/// LUFS loudness metering (EBU R128).
pub mod metering;
pub use metering::LufsMeterNode;
/// Clock source for arranger section playback.
#[cfg(feature = "all_modules")]
pub mod arranger_clock;
/// VST3 plugin hosting bridge.
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod vst3;
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub use vst3::SandboxedVst3Node;
#[cfg(all(feature = "vst3", feature = "all_modules", not(target_arch = "wasm32")))]
pub use vst3::Vst3Node;
/// Combines multiple voice outputs into a single stream.
#[cfg(feature = "synth-fx")]
pub mod voice_combiner;
#[cfg(feature = "synth-fx")]
pub use voice_combiner::{VoiceCombinerNode, VoiceCombinerState};
/// Control voltage output for analog/modular hardware.
pub mod cv_out;
pub use cv_out::ControlVoltageOutNode;

/// Lock-free Open Sound Control (OSC) external signal sink.
pub mod osc_out;
pub use osc_out::OscOutNode;

/// Lock-free Art-Net / sACN DMX512 lighting fixture external signal sink.
pub mod dmx_out;
pub use dmx_out::DmxOutNode;

/// Lock-free POSIX shared-memory (`ShmRingBuffer`) external IPC sink.
pub mod shm_sink;
pub use shm_sink::ShmSinkNode;

/// Audio-to-MIDI pitch detection and note conversion.
#[cfg(feature = "all_modules")]
pub mod audio_to_midi;
#[cfg(feature = "all_modules")]
pub use audio_to_midi::AudioToMidiNode;

/// ARA (Audio Random Access) plugin integration.
#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
pub mod ara;
#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
pub use ara::AraAccessible;
#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
pub mod ara_plugin;
#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
pub use ara_plugin::AraPluginNode;

/// Network-based DSP remote processing.
#[cfg(all(feature = "std", feature = "all_modules"))]
pub mod net_dsp;
#[cfg(all(feature = "std", feature = "all_modules"))]
pub use net_dsp::NetworkDspNode;

/// Shared infrastructure for sandboxed plugin hosts (VST3, CLAP, AU).
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod plugin_host_common;

/// Pure parameter-name resolution helpers for `wasm32` / `no_std` builds where out-of-process
/// SHM plugin hosting (`plugin_host_common.rs`) is unavailable.
#[cfg(not(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32"))))]
pub mod plugin_host_common {
    use alloc::{
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };

    /// Descriptor for an external plugin parameter (VST3, CLAP).
    #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
    pub struct PluginParamDescriptor {
        pub id: u32,
        pub name: String,
        pub min: f64,
        pub max: f64,
        pub default_value: f64,
    }

    impl PluginParamDescriptor {
        #[must_use]
        pub fn new(
            id: u32,
            name: impl Into<String>,
            min: f64,
            max: f64,
            default_value: f64,
        ) -> Self {
            Self {
                id,
                name: name.into(),
                min,
                max,
                default_value,
            }
        }

        #[must_use]
        pub fn normalized_name(&self) -> String {
            to_snake_case(&self.name)
        }
    }

    /// Converts an arbitrary parameter display name into a normalized `snake_case` identifier.
    #[must_use]
    pub fn to_snake_case(s: &str) -> String {
        let mut result = String::with_capacity(s.len());
        let mut prev_is_sep = true;
        for c in s.trim().chars() {
            if c.is_alphanumeric() {
                if c.is_uppercase() {
                    if !prev_is_sep && !result.ends_with('_') {
                        result.push('_');
                    }
                    result.push(c.to_ascii_lowercase());
                } else {
                    result.push(c);
                }
                prev_is_sep = false;
            } else if !prev_is_sep && !result.ends_with('_') {
                result.push('_');
                prev_is_sep = true;
            }
        }
        result.trim_end_matches('_').to_string()
    }

    /// Standard default parameter descriptors used for mock, fallback, and dummy plugins.
    #[must_use]
    pub fn default_mock_plugin_descriptors() -> Vec<PluginParamDescriptor> {
        vec![
            PluginParamDescriptor::new(0, "gain", 0.0, 1.0, 1.0),
            PluginParamDescriptor::new(1, "cutoff", 20.0, 20000.0, 1000.0),
            PluginParamDescriptor::new(2, "resonance", 0.0, 1.0, 0.0),
            PluginParamDescriptor::new(3, "pan", -1.0, 1.0, 0.0),
            PluginParamDescriptor::new(4, "volume", 0.0, 1.0, 1.0),
            PluginParamDescriptor::new(5, "frequency", 20.0, 20000.0, 440.0),
            PluginParamDescriptor::new(12, "param_12", 0.0, 1.0, 0.5),
            PluginParamDescriptor::new(15, "param_15", 0.0, 1.0, 0.5),
        ]
    }

    /// Builds a case-insensitive, `snake_case` name-to-ID lookup map from parameter descriptors.
    #[must_use]
    pub fn build_param_name_map(
        descriptors: &[PluginParamDescriptor],
    ) -> hashbrown::HashMap<String, u32> {
        let mut map = hashbrown::HashMap::new();
        for desc in descriptors {
            map.insert(desc.name.to_ascii_lowercase(), desc.id);
            let snake = desc.normalized_name();
            if !snake.is_empty() {
                map.insert(snake, desc.id);
            }
            map.insert(format!("p{}", desc.id), desc.id);
            map.insert(format!("param_{}", desc.id), desc.id);
        }
        map
    }

    /// Resolves a parameter name string (`"gain"`, `"cutoff"`, `"p12"`, `"param_15"`)
    /// against `name_to_id` map or standard canonical parameter aliases.
    #[must_use]
    pub fn resolve_plugin_param_name(
        name_to_id: &hashbrown::HashMap<String, u32>,
        name: &str,
    ) -> Option<u32> {
        let trimmed = name.trim();
        if let Some(digits) = trimmed
            .strip_prefix("param_")
            .or_else(|| trimmed.strip_prefix('p'))
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return match digits.parse::<u32>() {
                Ok(id) => Some(id),
                Err(err) => {
                    crate::logging::debug!("Plugin param id overflow in '{trimmed}': {err}");
                    None
                }
            };
        }
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            return match trimmed.parse::<u32>() {
                Ok(id) => Some(id),
                Err(err) => {
                    crate::logging::debug!("Plugin param id overflow in '{trimmed}': {err}");
                    None
                }
            };
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(&id) = name_to_id.get(&lower) {
            return Some(id);
        }
        let snake = to_snake_case(trimmed);
        if let Some(&id) = name_to_id.get(&snake) {
            return Some(id);
        }
        match lower.as_str() {
            "gain" | "vol" | "volume" | "level" => name_to_id.get("gain").copied(),
            "cutoff" | "cut" | "frequency" | "freq" => name_to_id.get("cutoff").copied(),
            "resonance" | "res" | "q" => name_to_id.get("resonance").copied(),
            "pan" => name_to_id.get("pan").copied(),
            "attack" | "att" => name_to_id.get("attack").copied(),
            "decay" | "dec" => name_to_id.get("decay").copied(),
            "sustain" | "sus" => name_to_id.get("sustain").copied(),
            "release" | "rel" => name_to_id.get("release").copied(),
            "detune" | "spread" => name_to_id.get("detune").copied(),
            "drive" | "saturation" | "distortion" => name_to_id.get("drive").copied(),
            "mix" => name_to_id.get("mix").copied(),
            _ => None,
        }
    }

    /// Resolves a parameter name string against [`default_mock_plugin_descriptors`] for compile-time
    /// script bindings before a live plugin instance is spawned.
    #[must_use]
    pub fn resolve_default_plugin_param_name(name: &str) -> Option<u32> {
        let default_map = build_param_name_map(&default_mock_plugin_descriptors());
        resolve_plugin_param_name(&default_map, name)
    }

    /// Stub for `wasm32` / `no_std` builds where filesystem plugin binaries do not exist.
    #[must_use]
    pub const fn resolve_plugin_path(_plugin_path: &str) -> Option<String> {
        None
    }
}

/// CLAP plugin hosting bridge.
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod clap_host;
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub use clap_host::ClapNode;
/// Cue/headphone mix routing.
pub mod cue_mix;
pub use cue_mix::{CueMixNode, CueMixState};

/// Audio Units plugin hosting bridge (macOS).
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod au;
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub use au::AuNode;

/// LV2 plugin hosting bridge (Linux).
#[cfg(all(feature = "std", feature = "all_modules"))]
pub mod lv2;
#[cfg(all(feature = "std", feature = "all_modules"))]
pub use lv2::Lv2Node;
/// Hardware round-trip latency measurement.
#[cfg(feature = "all_modules")]
pub mod hardware_ping;
#[cfg(feature = "all_modules")]
pub use hardware_ping::HardwarePingNode;

/// Stereo chorus effect with Classic, 3-phase Ensemble, and Dimension BBD modulation.
pub mod chorus;
pub use chorus::{ChorusMode, ChorusNode, ChorusState};

/// Comb-filter flanging effect with feedback.
pub mod flanger;
pub use flanger::{FlangerNode, FlangerState};

/// Channel vocoder (carrier/modulator spectral transfer).
#[cfg(feature = "all_modules")]
pub mod vocoder;
#[cfg(feature = "all_modules")]
pub use vocoder::{VocoderNode, VocoderState};

/// Sibilance-targeted dynamic EQ (de-esser).
#[cfg(feature = "synth-fx")]
pub mod de_esser;
#[cfg(feature = "synth-fx")]
pub use de_esser::{DeEsserNode, DeEsserState};

/// Maps raw bipolar modulation onto a parameter range around its base value.
pub mod mod_map;
pub use mod_map::{ModMapCurve, ModMapNode, ModMapState};
/// Ring modulation / amplitude modulation effect.
pub mod ring_modulator;
pub use ring_modulator::{RingModulatorNode, RingModulatorState};

/// AI-based stem separation for DJ workflows.
#[cfg(feature = "all_modules")]
pub mod dj_stems;
#[cfg(feature = "all_modules")]
pub use dj_stems::DjStemsNode;

/// Automatic stem separation for DJ decks.
#[cfg(feature = "all_modules")]
pub mod dj_stems_auto;
#[cfg(feature = "all_modules")]
pub use dj_stems_auto::{DjStemsAutoNode, DjStemsAutoState};

/// 3-band DJ isolator EQ (kill switches).
pub mod dj_eq;
pub use dj_eq::{DjEqNode, DjEqState};

/// DJ mixer with crossfader, EQ, and cue routing.
#[cfg(feature = "all_modules")]
pub mod dj_mixer;
#[cfg(feature = "all_modules")]
pub use dj_mixer::{DjMixerNode, DjMixerState, DjStemMixerNode, DjStemMixerState};

/// DJ performance effects (echo, gate, filter sweep).
pub mod dj_fx;
pub use dj_fx::{DjFxNode, DjFxState};

/// DJ remix deck for triggering one-shot samples and loops.
#[cfg(feature = "all_modules")]
pub mod dj_remix_deck;
#[cfg(feature = "all_modules")]
pub use dj_remix_deck::{DjRemixDeckNode, DjRemixDeckState};

/// DJ freeze effect (beat-repeat / stutter).
pub mod dj_freeze;
pub use dj_freeze::{DjFreezeNode, DjFreezeState};

/// DJ era-matching vintage tone effect.
pub mod dj_era_match;
pub use dj_era_match::{DjEraMatchNode, DjEraMatchState};

/// DJ resonant filter with high-pass/low-pass sweep.
#[cfg(feature = "all_modules")]
pub mod dj_filter;
#[cfg(feature = "all_modules")]
pub use dj_filter::{DjFilterNode, DjFilterState};

/// Vinyl timecode decoder for DVS turntable control.
pub mod dj_timecode;
pub use dj_timecode::{DjTimecodeNode, DjTimecodeState};

/// Mono bass maker (collapses low frequencies to centre).
pub mod mono_maker;
pub use mono_maker::{MonoMakerNode, MonoMakerState};

/// Frequency shifting (single-sideband modulation) effect.
pub mod frequency_shifter;
pub use frequency_shifter::{FrequencyShifterNode, FrequencyShifterState};

/// `dynamic_eq` module — precision multi-band dynamic parametric EQ with 8 bands.
pub mod dynamic_eq;
pub use dynamic_eq::{DynamicEqNode, DynamicEqState};

/// Mid/side encoder and decoder for stereo manipulation.
pub mod mid_side;
pub use mid_side::{MidSideNode, MidSideState};

/// `cv_gate` module — CV/Gate output for hardware synthesizer integration.
pub mod cv_gate;
pub use cv_gate::CvGateNode;

/// Physical-modeling modal synthesis via parallel resonant filters.
#[cfg(feature = "synth-fx")]
pub mod modal_synth;
#[cfg(feature = "synth-fx")]
pub use modal_synth::{Material, ModalSynthNode};

/// Physical spring reverb model with dispersive delay lines.
pub mod spring_reverb;
pub use spring_reverb::SpringReverbNode;

/// Recursive embedded `Tona` sub-session module ("we have to go deeper").
pub mod tonalang;
pub use tonalang::TonalangNode;

/// Dynamic module registry for feature-aware node instantiation and introspection.
pub mod registry;
pub use registry::{ModuleDescriptor, ModuleRegistry};

/// Canonical module name constants for all `audio_engine` DSP nodes.
pub mod names {
    pub const MODULE_POLY_SYNTH: &str = "PolySynth";
    pub const MODULE_DRUM_MACHINE: &str = "DrumMachine";
    pub const MODULE_DRUM_RACK: &str = "DrumRack";
    pub const MODULE_FM: &str = "Fm";
    pub const MODULE_SAMPLER: &str = "Sampler";
    pub const MODULE_WAVETABLE: &str = "Wavetable";
    pub const MODULE_MODAL_SYNTH: &str = "ModalSynth";
    pub const MODULE_GRANULAR: &str = "Granular";
    pub const MODULE_ADDITIVE: &str = "Additive";
    pub const MODULE_NOISE: &str = "Noise";
    pub const MODULE_OSCILLATOR: &str = "Oscillator";
    pub const MODULE_SYNTH: &str = "Synth";
    pub const MODULE_PHASE_DISTORTION: &str = "PhaseDistortion";
    pub const MODULE_VECTOR_SYNTH: &str = "VectorSynth";
    pub const MODULE_TONALANG: &str = "Tona";
    pub const MODULE_SUBHARMONIC: &str = "Subharmonic";
    pub const MODULE_KICK_SYNTH: &str = "KickSynth";
    pub const MODULE_SNARE_SYNTH: &str = "SnareSynth";
    pub const MODULE_HIHAT_SYNTH: &str = "HiHatSynth";
    pub const MODULE_CLAP_SYNTH: &str = "ClapSynth";
    pub const MODULE_LOFI_DECK: &str = "LoFiDeck";
    pub const MODULE_CODEC_LOSS: &str = "CodecLoss";
    pub const MODULE_WAVEGUIDE: &str = "Waveguide";
    pub const MODULE_LIVE_LOOPER: &str = "LiveLooper";
    pub const MODULE_LOOPER: &str = "Looper";
    pub const MODULE_SAMPLING_RECORDER: &str = "SamplingRecorder";
    pub const MODULE_AUDIO_CLIP: &str = "AudioClip";
    pub const MODULE_COMPING: &str = "Comping";
    pub const MODULE_WARP: &str = "Warp";

    pub const MODULE_LADDER_FILTER: &str = "LadderFilter";
    pub const MODULE_ZDF_FILTER: &str = "ZdfFilter";
    pub const MODULE_HIGH_PASS: &str = "HighPass";
    pub const MODULE_LOW_PASS: &str = "LowPass";
    pub const MODULE_DYNAMIC_EQ: &str = "DynamicEq";
    pub const MODULE_LINEAR_PHASE_EQ: &str = "LinearPhaseEq";
    pub const MODULE_EQ: &str = "Eq";
    pub const MODULE_SPECTRAL_BALANCER: &str = "SpectralBalancer";
    pub const MODULE_SPECTRAL_DEMASK: &str = "SpectralDemask";
    pub const MODULE_EXCITER: &str = "Exciter";
    pub const MODULE_FILTER_SELECTION: &str = "FilterSelection";
    pub const MODULE_DJ_FILTER: &str = "DjFilter";
    pub const MODULE_DJ_EQ: &str = "DjEq";
    pub const MODULE_COMB: &str = "Comb";
    pub const MODULE_FORMANT: &str = "Formant";

    pub const MODULE_REVERB: &str = "Reverb";
    pub const MODULE_DELAY: &str = "Delay";
    pub const MODULE_PING_PONG_DELAY: &str = "PingPongDelay";
    pub const MODULE_MULTITAP_DELAY: &str = "MultiTapDelay";
    pub const MODULE_SHIMMER: &str = "Shimmer";
    pub const MODULE_SPRING_REVERB: &str = "SpringReverb";
    pub const MODULE_SPRING: &str = "Spring";
    pub const MODULE_CONVOLUTION: &str = "Convolution";
    pub const MODULE_GRAIN_DELAY: &str = "GrainDelay";
    pub const MODULE_AMBISONICS_ENCODE: &str = "AmbisonicsEncode";
    pub const MODULE_ATMOS: &str = "Atmos";
    pub const MODULE_SPATIAL_3D: &str = "Spatial3d";
    pub const MODULE_WFS: &str = "WavefieldSynthesis";

    pub const MODULE_CHORUS: &str = "Chorus";
    pub const MODULE_FLANGER: &str = "Flanger";
    pub const MODULE_PHASER: &str = "Phaser";
    pub const MODULE_TREMOLO: &str = "Tremolo";
    pub const MODULE_AUTO_PAN: &str = "AutoPan";
    pub const MODULE_RING_MODULATOR: &str = "RingModulator";
    pub const MODULE_FREQUENCY_SHIFTER: &str = "FrequencyShifter";
    pub const MODULE_PITCH_SHIFTER: &str = "PitchShifter";
    pub const MODULE_PITCH_LOCK: &str = "PitchLock";
    pub const MODULE_VOCODER: &str = "Vocoder";
    pub const MODULE_RESONATOR: &str = "Resonator";
    pub const MODULE_CHORD_RESONATOR: &str = "ChordResonator";

    pub const MODULE_COMPRESSOR: &str = "Compressor";
    pub const MODULE_UPWARD_COMPRESSOR: &str = "UpwardCompressor";
    pub const MODULE_MULTIBAND_COMPRESSOR: &str = "MultibandCompressor";
    pub const MODULE_MULTIBAND_COMP: &str = "MultibandComp";
    pub const MODULE_LIMITER: &str = "Limiter";
    pub const MODULE_DE_ESSER: &str = "DeEsser";
    pub const MODULE_NOISE_GATE: &str = "NoiseGate";
    pub const MODULE_TRANSIENT_SHAPER: &str = "TransientShaper";
    pub const MODULE_MULTIBAND_TRANSIENT: &str = "MultibandTransient";
    pub const MODULE_TAPE_EFFECT: &str = "TapeEffect";
    pub const MODULE_ENVELOPE_FOLLOWER: &str = "EnvelopeFollower";

    pub const MODULE_DISTORTION: &str = "Distortion";
    pub const MODULE_SOFT_CLIPPER: &str = "SoftClipper";
    pub const MODULE_OVERDRIVE: &str = "Overdrive";
    pub const MODULE_SATURATION: &str = "Saturation";
    pub const MODULE_BITCRUSHER: &str = "Bitcrusher";
    pub const MODULE_WAVEFOLDER: &str = "Wavefolder";
    pub const MODULE_PUNCH: &str = "Punch";
    pub const MODULE_NITRO: &str = "Nitro";
    pub const MODULE_HOWLER: &str = "Howler";
    pub const MODULE_NEURAL_AMP: &str = "NeuralAmp";

    pub const MODULE_ARPEGGIATOR: &str = "Arpeggiator";
    pub const MODULE_TURING_MACHINE: &str = "TuringMachine";
    pub const MODULE_MARKOV_SEQUENCER: &str = "MarkovSequencer";
    pub const MODULE_LOGIC_GATE: &str = "LogicGate";
    pub const MODULE_ARRANGER: &str = "Arranger";
    pub const MODULE_CHORDIFIER: &str = "Chordifier";
    pub const MODULE_EUCLIDEAN: &str = "Euclidean";
    pub const MODULE_MASTER_BUS: &str = "MasterBus";
    pub const MODULE_AMPLIFIER: &str = "Amplifier";
    pub const MODULE_MID_SIDE: &str = "MidSide";
    pub const MODULE_MONO_MAKER: &str = "MonoMaker";
    pub const MODULE_STEREO_IMAGER: &str = "StereoImager";
    pub const MODULE_MIXER: &str = "Mixer";
    pub const MODULE_TRACK_BUS: &str = "TrackBus";
    pub const MODULE_CUE_MIX: &str = "CueMix";
    pub const MODULE_MULT: &str = "Mult";
    pub const MODULE_VISUALIZER: &str = "Visualizer";
    pub const MODULE_VIDEO_OUT: &str = "VideoOut";
    pub const MODULE_OSC_OUT: &str = "OscOut";
    pub const MODULE_DMX_OUT: &str = "DmxOut";
    pub const MODULE_SHM_OUT: &str = "ShmOut";
    pub const MODULE_NET_DSP: &str = "NetDsp";
    pub const MODULE_LUFS_METER: &str = "LufsMeter";
    pub const MODULE_TRUE_PEAK_METER: &str = "TruePeakMeter";
    pub const MODULE_LOUDNESS_NORMALIZER: &str = "LoudnessNormalizer";
    pub const MODULE_TRUE_PEAK_MAXIMIZER: &str = "TruePeakMaximizer";
    pub const MODULE_LFO: &str = "Lfo";
    pub const MODULE_ENVELOPE: &str = "Envelope";
    pub const MODULE_MOD_MAP: &str = "ModMap";
    pub const MODULE_RANDOM: &str = "Random";
    pub const MODULE_CV_GATE: &str = "CvGate";
    pub const MODULE_CV_OUT: &str = "CvOut";
    pub const MODULE_MIDI_OUTPUT: &str = "MidiOutput";
    pub const MODULE_MIDI_CC: &str = "MidiCC";
    pub const MODULE_TUNING: &str = "Tuning";
    pub const MODULE_GROOVE: &str = "Groove";
    pub const MODULE_CLIP_LAUNCHER: &str = "ClipLauncher";
    pub const MODULE_TIMELINE: &str = "Timeline";
    pub const MODULE_AUDIO_IN: &str = "AudioIn";
    pub const MODULE_EXPRESSION_MAP: &str = "ExpressionMap";

    pub const MODULE_DJ_DECK: &str = "DjDeck";
    pub const MODULE_DJ_MIXER: &str = "DjMixer";
    pub const MODULE_DJ_REMIX_DECK: &str = "DjRemixDeck";
    pub const MODULE_DJ_FX: &str = "DjFx";
    pub const MODULE_DJ_FREEZE: &str = "DjFreeze";
    pub const MODULE_DJ_STEMS: &str = "DjStems";
    pub const MODULE_DJ_STEMS_AUTO: &str = "DjStemsAuto";
    pub const MODULE_DJ_ERA_MATCH: &str = "DjEraMatch";
    pub const MODULE_DJ_TIMECODE: &str = "DjTimecode";
    pub const MODULE_VST3: &str = "SandboxedVst3";
    pub const MODULE_CLAP: &str = "Clap";
    pub const MODULE_TAPE_LOOP: &str = "TapeLoop";
    pub const MODULE_PERFORMANCE_FX: &str = "PerformanceFx";
    pub const MODULE_TIME_STRETCH: &str = "TimeStretch";
    pub const MODULE_MOD_EFFECT: &str = "ModEffect";
    pub const MODULE_EFFECTS_PROCESSOR: &str = "EffectsProcessor";
    pub const MODULE_SPECTRAL: &str = "Spectral";
    pub const MODULE_AUDIO_TO_MIDI: &str = "AudioToMidi";
    pub const MODULE_VOICE_COMBINER: &str = "VoiceCombiner";
    pub const MODULE_NOTE_TO_FREQUENCY: &str = "NoteToFrequency";
    pub const MODULE_AUDIO_MOD_MATRIX: &str = "AudioModMatrix";
    pub const MODULE_MACRO_RACK: &str = "MacroRack";
    pub const MODULE_SEQUENCER: &str = "Sequencer";
    pub const MODULE_ARRANGER_CLOCK: &str = "ArrangerClock";
    pub const MODULE_HARDWARE_PING: &str = "HardwarePing";
    pub const MODULE_FROZEN_TRACK: &str = "FrozenTrack";
    pub const MODULE_EXTERNAL_HARDWARE_FX: &str = "ExternalHardwareFx";
    pub const MODULE_DJ_STEM_MIXER: &str = "DjStemMixer";
    pub const MODULE_CORRELATION_METER: &str = "CorrelationMeter";
    pub const MODULE_SPECTRUM_ANALYZER: &str = "SpectrumAnalyzer";
    pub const MODULE_VU_METER: &str = "VuMeter";

    // Canonical Parameter Constants
    pub const PARAM_CUTOFF: &str = "cutoff";
    pub const PARAM_RESONANCE: &str = "resonance";
    pub const PARAM_ATTACK: &str = "attack";
    pub const PARAM_DECAY: &str = "decay";
    pub const PARAM_SUSTAIN: &str = "sustain";
    pub const PARAM_RELEASE: &str = "release";
    pub const PARAM_DRIVE: &str = "drive";
    pub const PARAM_MIX: &str = "mix";
    pub const PARAM_GAIN: &str = "gain";
    pub const PARAM_VOLUME: &str = "volume";
    pub const PARAM_LEVEL: &str = "level";
    pub const PARAM_PAN: &str = "pan";
    pub const PARAM_RATE: &str = "rate";
    pub const PARAM_DEPTH: &str = "depth";
    pub const PARAM_FEEDBACK: &str = "feedback";
    pub const PARAM_TIME: &str = "time";
    pub const PARAM_DAMPING: &str = "damping";
    pub const PARAM_PRE_DELAY: &str = "pre_delay";
    pub const PARAM_THRESHOLD: &str = "threshold";
    pub const PARAM_RATIO: &str = "ratio";
    pub const PARAM_DETUNE: &str = "detune";
    pub const PARAM_VOICES: &str = "voices";
    pub const PARAM_WAVEFORM: &str = "waveform";
    pub const PARAM_WAVE: &str = "wave";
    pub const PARAM_SAMPLE: &str = "sample";
    pub const PARAM_TYPE: &str = "type";
    pub const PARAM_SNAP: &str = "snap";
    pub const PARAM_PITCH: &str = "pitch";
    pub const PARAM_TONE: &str = "tone";
    pub const PARAM_PUNCH: &str = "punch";
    pub const PARAM_SPREAD: &str = "spread";
    pub const PARAM_BRIGHTNESS: &str = "brightness";
    pub const PARAM_TUNING: &str = "tuning";
    pub const PARAM_FLUTTER: &str = "flutter";
    pub const PARAM_WOW: &str = "wow";
    pub const PARAM_SATURATION: &str = "saturation";
    pub const PARAM_SPEED: &str = "speed";
    pub const PARAM_WEAR: &str = "wear";
    pub const PARAM_NOISE: &str = "noise";
    pub const PARAM_HISS: &str = "hiss";
    pub const PARAM_KNEE: &str = "knee";
    pub const PARAM_MAKEUP: &str = "makeup";
    pub const PARAM_LOOKAHEAD: &str = "lookahead";
    pub const PARAM_AUTO_MAKEUP: &str = "auto_makeup";
    pub const PARAM_THRESH: &str = "thresh";
    pub const PARAM_ROOM: &str = "room";
    pub const PARAM_ROOM_SIZE: &str = "room_size";
    pub const PARAM_WIDTH: &str = "width";
    pub const PARAM_SHIMMER: &str = "shimmer";
    pub const PARAM_TENSION: &str = "tension";
    pub const PARAM_BITS: &str = "bits";
    pub const PARAM_FREQUENCY: &str = "frequency";
    pub const PARAM_FREQ: &str = "freq";
    pub const PARAM_RES: &str = "res";
    pub const PARAM_SHAPE: &str = "shape";
    pub const PARAM_OSC: &str = "osc";
    pub const PARAM_ENV_MOD: &str = "env_mod";
    pub const PARAM_TIMBRE: &str = "timbre";
    pub const PARAM_UNISON: &str = "unison";
    pub const PARAM_CHORUS: &str = "chorus";
    pub const PARAM_BIAS: &str = "bias";
    pub const PARAM_STAGES: &str = "stages";
    pub const PARAM_POSITION: &str = "position";
    pub const PARAM_MORPH: &str = "morph";
    pub const PARAM_VOWEL: &str = "vowel";
    pub const PARAM_DENSITY: &str = "density";
    pub const PARAM_SPRAY: &str = "spray";
    pub const PARAM_JITTER: &str = "jitter";
    pub const PARAM_START: &str = "start";
    pub const PARAM_LENGTH: &str = "length";
    pub const PARAM_LOOP: &str = "loop";
    pub const PARAM_LOW: &str = "low";
    pub const PARAM_MID: &str = "mid";
    pub const PARAM_HIGH: &str = "high";
    pub const PARAM_Q: &str = "q";
    pub const PARAM_DIVISION: &str = "division";
    pub const PARAM_PHASE: &str = "phase";

    /// Centralized parameter alias mapping for user-facing shorthand and music-theory names.
    pub const PARAM_ALIASES: &[(&str, &str)] = &[
        ("freq", PARAM_CUTOFF),
        ("frequency", PARAM_CUTOFF),
        ("filter_cutoff", PARAM_CUTOFF),
        ("cut", PARAM_CUTOFF),
        ("res", PARAM_RESONANCE),
        ("filter_resonance", PARAM_RESONANCE),
        ("filter_res", PARAM_RESONANCE),
        ("filter_type", "type"),
        ("dec", PARAM_DECAY),
        ("decay", PARAM_DECAY),
        ("att", PARAM_ATTACK),
        ("attack", PARAM_ATTACK),
        ("sus", PARAM_SUSTAIN),
        ("sustain", PARAM_SUSTAIN),
        ("rel", PARAM_RELEASE),
        ("release", PARAM_RELEASE),
        ("room", PARAM_DECAY),
        ("room_size", PARAM_DECAY),
        ("size", PARAM_DECAY),
        ("damp", PARAM_DAMPING),
        ("damping", PARAM_DAMPING),
        ("predelay", PARAM_PRE_DELAY),
        ("sample", PARAM_TYPE),
        ("sound", PARAM_TYPE),
        ("kit", PARAM_TYPE),
        ("wave", PARAM_WAVEFORM),
        ("shape", PARAM_WAVEFORM),
        ("osc", PARAM_WAVEFORM),
        ("osc1", PARAM_WAVEFORM),
        ("osc2", PARAM_WAVEFORM),
        ("osc3", PARAM_WAVEFORM),
        ("snappy", PARAM_SNAP),
        ("delay", PARAM_TIME),
        ("sync", PARAM_TIME),
        ("ping_pong", "ping_pong"),
        ("pingpong", "ping_pong"),
        ("thresh", PARAM_THRESHOLD),
        ("volume", PARAM_GAIN),
        ("vol", PARAM_GAIN),
        ("level", PARAM_GAIN),
        ("lfo", "lfo_depth"),
        ("ratio", "op2_ratio"),
        ("tone", PARAM_CUTOFF),
        ("sc_hpf", "sidechain_hpf"),
        ("sc", "sidechain"),
        ("mono_cutoff", "mono_crossover"),
        ("mono_freq", "mono_crossover"),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::GraphNode;

    #[test]
    fn test_core_module_reexports_accessible() {
        // Verify core audio node types are correctly re-exported and have valid definitions
        let amp = AmplifierNode::default();
        let noise = NoiseNode::default();
        assert_eq!(amp.definition().name, "Amplifier");
        assert_eq!(noise.definition().name, "Noise");
    }

    #[test]
    fn test_effect_module_reexports_accessible() {
        let delay = DelayNode::new();
        let comp = CompressorNode::default();
        let eq = EqNode::default();
        assert_eq!(delay.definition().name, "Delay");
        assert_eq!(comp.definition().name, "Compressor");
        assert_eq!(eq.definition().name, "Eq");
    }

    #[test]
    fn test_synth_module_reexports_accessible() {
        let fm = FmSynthNode::new(8);
        let poly = PolySynthNode::new(8);
        assert_eq!(fm.definition().name, "FM");
        assert_ne!(poly.definition().name.len(), 0);
    }

    #[test]
    fn test_utility_module_reexports_accessible() {
        let limiter = LimiterNode::default();
        let stereo = StereoImagerNode::default();
        assert_eq!(limiter.definition().name, "Limiter");
        assert_eq!(stereo.definition().name, "StereoImager");
    }
}
