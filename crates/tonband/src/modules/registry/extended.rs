//! Extended DSP module registrations for `ModuleRegistry`.

#[cfg(feature = "all_modules")]
use super::MODULE_DJ_REMIX_DECK;
use super::{
    Box, MODULE_ADDITIVE, MODULE_ARPEGGIATOR, MODULE_ARRANGER, MODULE_AUDIO_CLIP,
    MODULE_CHORD_RESONATOR, MODULE_CHORDIFIER, MODULE_CLAP_SYNTH, MODULE_CLIP_LAUNCHER,
    MODULE_CODEC_LOSS, MODULE_CUE_MIX, MODULE_CV_GATE, MODULE_DJ_DECK, MODULE_DJ_EQ,
    MODULE_DJ_ERA_MATCH, MODULE_DJ_FREEZE, MODULE_DJ_FX, MODULE_DJ_TIMECODE, MODULE_DYNAMIC_EQ,
    MODULE_ENVELOPE_FOLLOWER, MODULE_FILTER_SELECTION, MODULE_FREQUENCY_SHIFTER,
    MODULE_GRAIN_DELAY, MODULE_GRANULAR, MODULE_HIHAT_SYNTH, MODULE_HOWLER, MODULE_KICK_SYNTH,
    MODULE_LINEAR_PHASE_EQ, MODULE_LIVE_LOOPER, MODULE_LOFI_DECK, MODULE_LOOPER,
    MODULE_MULTIBAND_COMP, MODULE_MULTIBAND_COMPRESSOR, MODULE_MULTIBAND_TRANSIENT,
    MODULE_MULTITAP_DELAY, MODULE_NEURAL_AMP, MODULE_NOISE_GATE, MODULE_OSCILLATOR,
    MODULE_OVERDRIVE, MODULE_PHASE_DISTORTION, MODULE_RANDOM, MODULE_RESONATOR, MODULE_SNARE_SYNTH,
    MODULE_SOFT_CLIPPER, MODULE_SPECTRAL_BALANCER, MODULE_SPECTRAL_DEMASK, MODULE_SPRING,
    MODULE_SUBHARMONIC, MODULE_TURING_MACHINE, MODULE_UPWARD_COMPRESSOR, MODULE_VECTOR_SYNTH,
    MODULE_WARP, MODULE_WAVEGUIDE, MODULE_WAVETABLE, MODULE_ZDF_FILTER, ModuleDescriptor,
    ModuleRegistry,
};
use crate::modules::names::{MODULE_LOGIC_GATE, MODULE_MARKOV_SEQUENCER};

impl ModuleRegistry {
    pub(super) fn register_extended(reg: &mut Self) {
        reg.register(ModuleDescriptor {
            name: MODULE_ZDF_FILTER,
            category: "filter",
            aliases: &[
                "zdf", "zerodelayfilter", "svf", "svf_filter", "state_variable",
                "state_variable_filter",
            ],
            parameter_aliases: &[
                ("freq", "cutoff"), ("res", "resonance"), ("q", "resonance"),
                ("type", "filter_type"), ("mode", "filter_type"),
            ],
            macro_parameters: &[],
            description: "Zero-delay feedback multi-topology filter (SVF, Transistor Ladder, Sallen-Key, Diode Ladder, Morph).",
            factory: || Box::new(crate::modules::zdf_filter::ZdfFilterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_WARP,
            category: "sampler",
            aliases: &["audio_warp", "time_warp"],
            parameter_aliases: &[
                ("mode", "warp_mode"),
                ("grain", "grain_size"),
                ("loop_mode", "transient_loop_mode"),
            ],
            macro_parameters: &[],
            description: "Studio-grade multi-mode audio time-warping and pitch-shifting processor (Beats, Tones, Texture, Complex).",
            factory: || Box::new(crate::modules::warp::WarpNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MULTIBAND_COMPRESSOR,
            category: "dynamics",
            aliases: &["multiband", "ott"],
            parameter_aliases: &[
                ("comp", "m_ratio"),
                ("ratio", "m_ratio"),
                ("thresh", "m_thresh"),
                ("threshold", "m_thresh"),
                ("f1", "crossover1"),
                ("f2", "crossover2"),
                ("low_thresh", "l_thresh"),
                ("mid_thresh", "m_thresh"),
                ("high_thresh", "h_thresh"),
                ("low_ratio", "l_ratio"),
                ("mid_ratio", "m_ratio"),
                ("high_ratio", "h_ratio"),
            ],
            macro_parameters: &[],
            description: "3-band multi-band dynamic compressor and upward limiter.",
            factory: || {
                Box::new(crate::modules::multiband_compressor::MultibandCompressorNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CV_GATE,
            category: "utility",
            aliases: &["hardware_cv"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "CV/Gate output for hardware modular synthesizer integration.",
            factory: || Box::new(crate::modules::cv_gate::CvGateNode::default()),
        });

        // --- Always-available modules (not feature-gated) ---

        reg.register(ModuleDescriptor {
            name: MODULE_DYNAMIC_EQ,
            category: "filter",
            aliases: &["dyn_eq", "dynamic_filter"],
            parameter_aliases: &[
                ("cutoff", "freq"),
                ("frequency", "freq"),
                ("thresh", "threshold"),
                ("mud_freq", "b3_freq"),
                ("mud_gain", "b3_gain"),
                ("mud_thresh", "b3_thresh"),
                ("mud_ratio", "b3_ratio"),
                ("mud_q", "b3_q"),
                ("air_freq", "b8_freq"),
                ("air_gain", "b8_gain"),
                ("air_thresh", "b8_thresh"),
                ("air_ratio", "b8_ratio"),
                ("air_q", "b8_q"),
                ("low_freq", "b1_freq"),
                ("low_gain", "b1_gain"),
                ("low_thresh", "b1_thresh"),
                ("low_ratio", "b1_ratio"),
                ("b1_threshold", "b1_thresh"),
                ("b2_threshold", "b2_thresh"),
                ("b3_threshold", "b3_thresh"),
                ("b4_threshold", "b4_thresh"),
                ("b5_threshold", "b5_thresh"),
                ("b6_threshold", "b6_thresh"),
                ("b7_threshold", "b7_thresh"),
                ("b8_threshold", "b8_thresh"),
            ],
            macro_parameters: &[],
            description: "Precision multi-band dynamic parametric EQ with 8 bands and external sidechain.",
            factory: || Box::new(crate::modules::dynamic_eq::DynamicEqNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MULTIBAND_COMP,
            category: "dynamics",
            aliases: &["studio_multiband", "ott_comp", "multiband_dynamics"],
            parameter_aliases: &[
                ("f1", "crossover_f1"),
                ("f2", "crossover_f2"),
                ("f3", "crossover_f3"),
                ("crossover1", "crossover_f1"),
                ("crossover2", "crossover_f2"),
                ("crossover3", "crossover_f3"),
                ("low_threshold", "low_thresh"),
                ("mid_threshold", "mid_thresh"),
                ("high_mid_threshold", "high_mid_thresh"),
                ("high_threshold", "high_thresh"),
                ("l_thresh", "low_thresh"),
                ("m_thresh", "mid_thresh"),
                ("hm_thresh", "high_mid_thresh"),
                ("h_thresh", "high_thresh"),
                ("l_ratio", "low_ratio"),
                ("m_ratio", "mid_ratio"),
                ("hm_ratio", "high_mid_ratio"),
                ("h_ratio", "high_ratio"),
                ("l_makeup", "low_makeup"),
                ("m_makeup", "mid_makeup"),
                ("hm_makeup", "high_mid_makeup"),
                ("h_makeup", "high_makeup"),
                ("thresh", "threshold"),
                ("vol", "makeup"),
                ("gain", "makeup"),
            ],
            macro_parameters: &[],
            description: "4-band phase-compensated upward/downward Linkwitz-Riley multiband dynamics processor (OTT).",
            factory: || Box::new(crate::modules::multiband_comp::MultibandCompNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SPECTRAL_BALANCER,
            category: "filter",
            aliases: &["demud", "smart_eq", "tonal_balance", "spectral_balance"],
            parameter_aliases: &[
                ("mud", "mud_max"),
                ("mud_ceiling", "mud_max"),
                ("air", "high_min"),
                ("air_floor", "high_min"),
                ("low", "low_max"),
                ("low_ceiling", "low_max"),
                ("low_cut", "max_low_cut_db"),
                ("mud_cut", "max_mud_cut_db"),
                ("air_boost", "max_high_boost_db"),
                ("high_boost", "max_high_boost_db"),
            ],
            macro_parameters: &[],
            description: "4-band relative phase-coherent automatic tonal balancer and de-mudding EQ.",
            factory: || Box::new(crate::modules::spectral_balancer::SpectralBalancerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SPECTRAL_DEMASK,
            category: "dynamics",
            aliases: &["demask", "spectral_duck", "smart_duck", "unmask"],
            parameter_aliases: &[
                ("depth", "amount"),
                ("mix", "amount"),
                ("wet", "amount"),
            ],
            macro_parameters: &[],
            description: "Multi-band sidechain dynamic spectral de-masking node for transparent frequency unmasking.",
            factory: || Box::new(crate::modules::spectral_demask::SpectralDemaskNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_WAVETABLE,
            category: "synth",
            aliases: &["wt", "wt_synth"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Wavetable synthesis with morphing and modulation.",
            factory: || Box::new(crate::modules::wavetable::WavetableNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_PHASE_DISTORTION,
            category: "synth",
            aliases: &["cz", "cz_synth", "pd_synth"],
            parameter_aliases: &[
                ("frequency", "freq"),
                ("res", "resonance"),
                ("wave", "waveform"),
                ("shape", "waveform"),
            ],
            macro_parameters: &[],
            description: module_doc!("phase_distortion.md"),
            factory: || Box::new(crate::modules::phase_distortion::PhaseDistortionNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_VECTOR_SYNTH,
            category: "synth",
            aliases: &["vector", "vector_morph", "planar_morph"],
            parameter_aliases: &[
                ("x", "pos_x"),
                ("y", "pos_y"),
                ("speed", "orbit_speed"),
                ("radius", "orbit_radius"),
                ("shape", "orbit_shape"),
            ],
            macro_parameters: &[],
            description: module_doc!("vector_synth.md"),
            factory: || Box::new(crate::modules::vector_synth::VectorSynthNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SUBHARMONIC,
            category: "synth",
            aliases: &["subharmonicon", "trautonium", "sub_div"],
            parameter_aliases: &[
                ("frequency1", "freq1"),
                ("frequency2", "freq2"),
                ("f1", "freq1"),
                ("f2", "freq2"),
                ("pw", "pulse_width"),
            ],
            macro_parameters: &[],
            description: module_doc!("subharmonic.md"),
            factory: || Box::new(crate::modules::subharmonic::SubharmonicNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_KICK_SYNTH,
            category: "synth",
            aliases: &["analog_kick", "analog_kick_synth"],
            parameter_aliases: &[
                ("pitch", "tune"),
                ("freq", "tune"),
                ("frequency", "tune"),
                ("trig", "trigger"),
                ("drift", "analog_drift"),
            ],
            macro_parameters: &[],
            description: module_doc!("kick_synth.md"),
            factory: || {
                Box::new(crate::modules::drum_circuits::kick_synth::KickSynthNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SNARE_SYNTH,
            category: "synth",
            aliases: &["analog_snare", "analog_snare_synth"],
            parameter_aliases: &[
                ("pitch", "tune"),
                ("freq", "tune"),
                ("noise", "snappy"),
                ("snap", "snappy"),
                ("trig", "trigger"),
                ("drift", "analog_drift"),
            ],
            macro_parameters: &[],
            description: module_doc!("snare_synth.md"),
            factory: || {
                Box::new(crate::modules::drum_circuits::snare_synth::SnareSynthNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_HIHAT_SYNTH,
            category: "synth",
            aliases: &["analog_hihat", "analog_hihat_synth"],
            parameter_aliases: &[
                ("freq", "tone"),
                ("cutoff", "tone"),
                ("trig", "trigger"),
                ("drift", "analog_drift"),
            ],
            macro_parameters: &[],
            description: module_doc!("hihat_synth.md"),
            factory: || {
                Box::new(crate::modules::drum_circuits::hihat_synth::HiHatSynthNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CLAP_SYNTH,
            category: "synth",
            aliases: &["analog_clap", "analog_clap_synth"],
            parameter_aliases: &[
                ("freq", "tone"),
                ("cutoff", "tone"),
                ("flam", "spread"),
                ("trig", "trigger"),
                ("drift", "analog_drift"),
            ],
            macro_parameters: &[],
            description: module_doc!("clap_synth.md"),
            factory: || {
                Box::new(crate::modules::drum_circuits::clap_synth::ClapSynthNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LOFI_DECK,
            category: "effect",
            aliases: &["lofi", "cassette", "vinyl", "vinyl_deck", "tape_lofi"],
            parameter_aliases: &[
                ("bass", "head_bump"),
                ("bump", "head_bump"),
                ("noise", "crackle"),
                ("dust", "pops"),
                ("click", "pops"),
                ("hiss", "crackle"),
                ("rolloff", "wear"),
                ("age", "wear"),
            ],
            macro_parameters: &[],
            description: module_doc!("lofi_deck.md"),
            factory: || Box::new(crate::modules::lofi_deck::LoFiDeckNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CODEC_LOSS,
            category: "effect",
            aliases: &["codec", "mp3", "aac", "lossy", "gsm", "streaming_loss"],
            parameter_aliases: &[
                ("rate", "bitrate"),
                ("kbps", "bitrate"),
                ("depth", "masking"),
                ("drop", "packet_loss"),
                ("drops", "packet_loss"),
                ("bw", "bandwidth"),
                ("cutoff", "bandwidth"),
            ],
            macro_parameters: &[],
            description: module_doc!("codec_loss.md"),
            factory: || Box::new(crate::modules::codec_loss::CodecLossNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MULTITAP_DELAY,
            category: "effect",
            aliases: &["multitap", "tap_delay", "rhythmic_delay"],
            parameter_aliases: &[
                ("delay", "time"),
                ("fb", "feedback"),
                ("damp", "damping"),
                ("width", "spread"),
                ("preset", "pattern"),
            ],
            macro_parameters: &[],
            description: module_doc!("multitap_delay.md"),
            factory: || Box::new(crate::modules::multitap_delay::MultiTapDelayNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CHORD_RESONATOR,
            category: "effect",
            aliases: &[
                "chord_reson",
                "chord_bank",
                "comb_chord",
                "chord_comb",
                "resonator_bank",
            ],
            parameter_aliases: &[
                ("note", "root"),
                ("pitch", "root"),
                ("key", "root"),
                ("voicing", "chord"),
                ("rt60", "decay"),
                ("time", "decay"),
                ("damp", "damping"),
                ("width", "spread"),
            ],
            macro_parameters: &[],
            description: module_doc!("chord_resonator.md"),
            factory: || Box::new(crate::modules::chord_resonator::ChordResonatorNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SOFT_CLIPPER,
            category: "dynamics",
            aliases: &["soft_clip", "clipper", "analog_clipper", "master_clipper"],
            parameter_aliases: &[
                ("gain", "post_gain"),
                ("makeup", "post_gain"),
                ("ceiling", "threshold"),
                ("thresh", "threshold"),
                ("os", "oversample"),
            ],
            macro_parameters: &[],
            description: module_doc!("soft_clipper.md"),
            factory: || Box::new(crate::modules::soft_clipper::SoftClipperNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MULTIBAND_TRANSIENT,
            category: "dynamics",
            aliases: &["mb_transient", "multiband_transient_shaper"],
            parameter_aliases: &[
                ("low_att", "low_attack"),
                ("low_sus", "low_sustain"),
                ("mid_att", "mid_attack"),
                ("mid_sus", "mid_sustain"),
                ("high_att", "high_attack"),
                ("high_sus", "high_sustain"),
                ("x_low", "crossover_low"),
                ("x_high", "crossover_high"),
                ("cross_low", "crossover_low"),
                ("cross_high", "crossover_high"),
            ],
            macro_parameters: &[],
            description: module_doc!("multiband_transient.md"),
            factory: || {
                Box::new(crate::modules::multiband_transient::MultibandTransientNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_UPWARD_COMPRESSOR,
            category: "dynamics",
            aliases: &["upward_comp", "detail_booster", "low_level_compressor"],
            parameter_aliases: &[
                ("thresh", "threshold"),
                ("comp", "ratio"),
                ("att", "attack"),
                ("rel", "release"),
                ("boost", "max_boost_db"),
                ("max_boost", "max_boost_db"),
                ("makeup", "gain"),
            ],
            macro_parameters: &[],
            description: module_doc!("upward_compressor.md"),
            factory: || {
                Box::new(crate::modules::upward_compressor::UpwardCompressorNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_ARPEGGIATOR,
            category: "sequencer",
            aliases: &["arp", "arpeggio"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Pattern-based arpeggiator with multiple play modes.",
            factory: || Box::new(crate::modules::arpeggiator::ArpeggiatorNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TURING_MACHINE,
            category: "sequencer",
            aliases: &[
                "turing",
                "shift_register",
                "probabilistic_sequencer",
                "turing_sequencer",
            ],
            parameter_aliases: &[
                ("prob", "slip"),
                ("probability", "slip"),
                ("len", "length"),
                ("oct", "octaves"),
            ],
            macro_parameters: &[],
            description: module_doc!("turing_machine.md"),
            factory: || Box::new(crate::modules::turing_machine::TuringMachineNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MARKOV_SEQUENCER,
            category: "sequencer",
            aliases: &[
                "markov",
                "markov_chain",
                "generative_melody",
                "markov_melody",
            ],
            parameter_aliases: &[
                ("preset", "matrix"),
                ("table", "matrix"),
                ("temp", "randomness"),
                ("temperature", "randomness"),
                ("oct", "octaves"),
            ],
            macro_parameters: &[],
            description: module_doc!("markov_sequencer.md"),
            factory: || Box::new(crate::modules::markov_sequencer::MarkovSequencerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LOGIC_GATE,
            category: "utility",
            aliases: &[
                "logic",
                "gate_logic",
                "ratchet",
                "ratchet_generator",
                "boolean_logic",
            ],
            parameter_aliases: &[
                ("type", "mode"),
                ("op", "mode"),
                ("burst", "ratchet_count"),
                ("count", "ratchet_count"),
                ("dur", "ratchet_duration"),
                ("shape", "ratchet_curve"),
                ("curve", "ratchet_curve"),
            ],
            macro_parameters: &[],
            description: module_doc!("logic_gate.md"),
            factory: || Box::new(crate::modules::logic_gate::LogicGateNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_FREQUENCY_SHIFTER,
            category: "effect",
            aliases: &["freq_shift"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Frequency shifting (single-sideband modulation) effect.",
            factory: || {
                Box::new(crate::modules::frequency_shifter::FrequencyShifterNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_GRAIN_DELAY,
            category: "effect",
            aliases: &["granular_delay"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Granular delay with pitch, density, and spray control.",
            factory: || Box::new(crate::modules::grain_delay::GrainDelayNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_GRANULAR,
            category: "synth",
            aliases: &["granular_synth"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Granular synthesis with real-time grain manipulation.",
            factory: || Box::new(crate::modules::granular::GranularNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_ADDITIVE,
            category: "synth",
            aliases: &["additive_synth", "harmonics"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Additive synthesis with harmonic series control.",
            factory: || Box::new(crate::modules::additive::AdditiveNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_OVERDRIVE,
            category: "distortion",
            aliases: &["tube", "tube_screamer"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Tube-style overdrive saturation effect.",
            factory: || Box::new(crate::modules::overdrive::OverdriveNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_NEURAL_AMP,
            category: "distortion",
            aliases: &["nam", "amp_sim", "amp_modeler", "guitar_amp"],
            parameter_aliases: &[
                ("drive", "input_gain"),
                ("in_gain", "input_gain"),
                ("gain", "output_gain"),
                ("out_gain", "output_gain"),
                ("level", "output_gain"),
                ("threshold", "gate"),
                ("noise_gate", "gate"),
                ("low", "bass"),
                ("high", "treble"),
                ("slim", "quality"),
                ("slimmable", "quality"),
                ("dual_mono", "stereo_mode"),
                ("calibration", "calibrate"),
                ("loudness", "target_loudness"),
                ("model_path", "model"),
                ("path", "model"),
            ],
            macro_parameters: &[],
            description: "Pure-Rust Neural Amp Modeler (.nam) amplifier, pedal, and studio gear modeler.",
            factory: || Box::new(crate::modules::neural_amp::NeuralAmpNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SPRING,
            category: "effect",
            aliases: &["spring_reverb_simple"],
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
            description: "Physical spring reverb emulation with dispersive delay lines.",
            factory: || Box::new(crate::modules::spring_reverb::SpringReverbNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_RESONATOR,
            category: "synth",
            aliases: &["resonant_body"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Resonant body / sympathetic string physical model.",
            factory: || Box::new(crate::modules::resonator::ResonatorNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_WAVEGUIDE,
            category: "synth",
            aliases: &[
                "waveguide_synth",
                "physical_model",
                "karplus_strong",
                "karplus",
            ],
            parameter_aliases: &[("brightness", "tone"), ("decay", "feedback")],
            macro_parameters: &[],
            description: "Karplus-Strong and waveguide physical modeling synthesis.",
            factory: || Box::new(crate::modules::waveguide::WaveguideNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LINEAR_PHASE_EQ,
            category: "filter",
            aliases: &["lpq"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Linear-phase FIR parametric EQ for mastering.",
            factory: || Box::new(crate::modules::linear_phase_eq::LinearPhaseEqNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_FILTER_SELECTION,
            category: "filter",
            aliases: &["filter_select", "multimode_filter"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Switchable filter types (low-pass, high-pass, band-pass, notch).",
            factory: || Box::new(crate::modules::filter_selection::FilterSelectionNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_NOISE_GATE,
            category: "dynamics",
            aliases: &["gate"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Dynamics noise gate with threshold and hysteresis.",
            factory: || Box::new(crate::modules::noise_gate::NoiseGateNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_HOWLER,
            category: "synth",
            aliases: &["howler_synth"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Howler feedback synthesizer.",
            factory: || Box::new(crate::modules::howler::HowlerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LIVE_LOOPER,
            category: "utility",
            aliases: &[],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Multi-layer looper with overdub, undo, and transport sync.",
            factory: || Box::new(crate::modules::live_looper::LiveLooperNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LOOPER,
            category: "utility",
            aliases: &["loop_recorder"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Synchronized audio buffer looper with overdub and feedback.",
            factory: || Box::new(crate::modules::looper::LooperNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_AUDIO_CLIP,
            category: "utility",
            aliases: &["clip", "audio"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Audio clip playback with time-stretching and looping.",
            factory: || Box::new(crate::modules::audio_clip::AudioClipNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_ARRANGER,
            category: "utility",
            aliases: &["arrangement", "song"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Song arrangement and section management.",
            factory: || Box::new(crate::modules::arranger::ArrangerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CHORDIFIER,
            category: "utility",
            aliases: &["chord_gen"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Chord generation from single notes using scale and voicing rules.",
            factory: || Box::new(crate::modules::chordifier::ChordifierNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CUE_MIX,
            category: "utility",
            aliases: &["cue", "headphone"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Cue/headphone mix routing.",
            factory: || Box::new(crate::modules::cue_mix::CueMixNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_ENVELOPE_FOLLOWER,
            category: "modulator",
            aliases: &["env_follower", "follower"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Amplitude envelope follower for sidechain and dynamics.",
            factory: || {
                Box::new(crate::modules::envelope_follower::EnvelopeFollowerNode::default())
            },
        });

        reg.register(ModuleDescriptor {
            name: MODULE_RANDOM,
            category: "modulator",
            aliases: &["rand", "random_mod"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Random value and trigger generator for modulation.",
            factory: || Box::new(crate::modules::random::RandomNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CLIP_LAUNCHER,
            category: "utility",
            aliases: &["launchpad"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Scene-based clip triggering for live performance.",
            factory: || Box::new(crate::modules::clip_launcher::ClipLauncherNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_DECK,
            category: "utility",
            aliases: &["deck"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "DJ deck with beatmatching, cueing, and transport controls.",
            factory: || Box::new(crate::modules::dj_deck::DjDeckNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_EQ,
            category: "filter",
            aliases: &[],
            parameter_aliases: &[
                ("low_gain", "low"),
                ("mid_gain", "mid"),
                ("high_gain", "high"),
            ],
            macro_parameters: &[],
            description: "3-band DJ isolator EQ with kill switches.",
            factory: || Box::new(crate::modules::dj_eq::DjEqNode::default()),
        });

        #[cfg(feature = "all_modules")]
        reg.register(ModuleDescriptor {
            name: MODULE_DJ_REMIX_DECK,
            category: "utility",
            aliases: &["dj_remix", "remixdeck"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "DJ remix deck for triggering one-shot samples and loops.",
            factory: || Box::new(crate::modules::dj_remix_deck::DjRemixDeckNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_FX,
            category: "effect",
            aliases: &[],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "DJ performance effects (echo, gate, filter sweep).",
            factory: || Box::new(crate::modules::dj_fx::DjFxNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_FREEZE,
            category: "effect",
            aliases: &["freeze"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "DJ freeze effect (beat-repeat / stutter).",
            factory: || Box::new(crate::modules::dj_freeze::DjFreezeNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_ERA_MATCH,
            category: "effect",
            aliases: &["era_match"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "DJ era-matching vintage tone effect.",
            factory: || Box::new(crate::modules::dj_era_match::DjEraMatchNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_DJ_TIMECODE,
            category: "utility",
            aliases: &["timecode"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: "Vinyl timecode decoder for DVS turntable control.",
            factory: || Box::new(crate::modules::dj_timecode::DjTimecodeNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_OSCILLATOR,
            category: "synth",
            aliases: &["osc"],
            parameter_aliases: &[
                ("frequency", "freq"),
                ("pitch", "freq"),
                ("wave", "waveform"),
                ("shape", "waveform"),
                ("type", "waveform"),
                ("pulse_width", "pw"),
                ("duty", "pw"),
            ],
            macro_parameters: &[],
            description: "Basic waveform oscillator (sine, saw, square, triangle).",
            factory: || Box::new(crate::modules::oscillator::OscillatorNode::default()),
        });

        #[cfg(any(
            feature = "all_modules",
            feature = "synth-fx",
            feature = "convolution-ir",
            feature = "spatial-3d",
            feature = "super-nodes"
        ))]
        Self::register_feature_gated(reg);
    }
}
