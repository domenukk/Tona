//! Core AST, Token, and Audio Graph data types for `Tona`.

use alloc::{boxed::Box, format, string::String, vec::Vec};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

pub mod compact_ident;
pub use compact_ident::*;

/// Central constants for the `Tona` language and audio graph system.
///
/// Organized into logical sub-modules for maintainability, with all symbols
/// re-exported at the `constants` level for backward compatibility.
pub mod constants {

    // Grammar Keywords — SSOT in lexer::constants, re-exported here
    // Re-export everything from sub-modules for backward compatibility
    pub use self::{
        audio::*, diagnostics::*, events::*, modules::*, nodes::*, params::*, ports::*, samples::*,
    };
    pub use crate::lexer::constants::*;

    /// Tona-specific synth presets, plugin hosts, and module aliases.
    pub mod modules {
        // Re-export all canonical module constants from audio_engine — single source of truth.
        pub use audio_engine::modules::names::{
            MODULE_ADDITIVE, MODULE_AMBISONICS_ENCODE, MODULE_AMPLIFIER, MODULE_ARPEGGIATOR,
            MODULE_ARRANGER, MODULE_ATMOS, MODULE_AUDIO_CLIP, MODULE_AUDIO_IN, MODULE_AUTO_PAN,
            MODULE_BITCRUSHER, MODULE_CHORD_RESONATOR, MODULE_CHORDIFIER, MODULE_CHORUS,
            MODULE_CLAP, MODULE_CLAP_SYNTH, MODULE_CLIP_LAUNCHER, MODULE_CODEC_LOSS,
            MODULE_COMPING, MODULE_COMPRESSOR, MODULE_CONVOLUTION, MODULE_CUE_MIX, MODULE_CV_GATE,
            MODULE_CV_OUT, MODULE_DE_ESSER, MODULE_DELAY, MODULE_DISTORTION, MODULE_DJ_DECK,
            MODULE_DJ_EQ, MODULE_DJ_ERA_MATCH, MODULE_DJ_FILTER, MODULE_DJ_FREEZE, MODULE_DJ_FX,
            MODULE_DJ_MIXER, MODULE_DJ_REMIX_DECK, MODULE_DJ_STEMS, MODULE_DJ_STEMS_AUTO,
            MODULE_DJ_TIMECODE, MODULE_DRUM_MACHINE, MODULE_DYNAMIC_EQ, MODULE_ENVELOPE,
            MODULE_ENVELOPE_FOLLOWER, MODULE_EQ, MODULE_EUCLIDEAN, MODULE_EXCITER,
            MODULE_EXPRESSION_MAP, MODULE_FILTER_SELECTION, MODULE_FLANGER, MODULE_FM,
            MODULE_FREQUENCY_SHIFTER, MODULE_GRAIN_DELAY, MODULE_GRANULAR, MODULE_GROOVE,
            MODULE_HIGH_PASS, MODULE_HIHAT_SYNTH, MODULE_HOWLER, MODULE_KICK_SYNTH,
            MODULE_LADDER_FILTER, MODULE_LFO, MODULE_LIMITER, MODULE_LINEAR_PHASE_EQ,
            MODULE_LIVE_LOOPER, MODULE_LOFI_DECK, MODULE_LOOPER, MODULE_LOW_PASS,
            MODULE_LUFS_METER, MODULE_MASTER_BUS, MODULE_MID_SIDE, MODULE_MIDI_CC,
            MODULE_MIDI_OUTPUT, MODULE_MIXER, MODULE_MODAL_SYNTH, MODULE_MONO_MAKER, MODULE_MULT,
            MODULE_MULTIBAND_COMP, MODULE_MULTIBAND_COMPRESSOR, MODULE_MULTITAP_DELAY,
            MODULE_NEURAL_AMP, MODULE_NITRO, MODULE_NOISE, MODULE_NOISE_GATE, MODULE_OSCILLATOR,
            MODULE_OVERDRIVE, MODULE_PHASE_DISTORTION, MODULE_PHASER, MODULE_PING_PONG_DELAY,
            MODULE_PITCH_LOCK, MODULE_PITCH_SHIFTER, MODULE_POLY_SYNTH, MODULE_PUNCH,
            MODULE_RANDOM, MODULE_RESONATOR, MODULE_REVERB, MODULE_RING_MODULATOR, MODULE_SAMPLER,
            MODULE_SAMPLING_RECORDER, MODULE_SATURATION, MODULE_SHIMMER, MODULE_SNARE_SYNTH,
            MODULE_SOFT_CLIPPER, MODULE_SPECTRAL_BALANCER, MODULE_SPECTRAL_DEMASK, MODULE_SPRING,
            MODULE_SPRING_REVERB, MODULE_STEREO_IMAGER, MODULE_SUBHARMONIC, MODULE_SYNTH,
            MODULE_TAPE_EFFECT, MODULE_TIMELINE, MODULE_TRACK_BUS, MODULE_TRANSIENT_SHAPER,
            MODULE_TREMOLO, MODULE_TUNING, MODULE_VECTOR_SYNTH, MODULE_VISUALIZER, MODULE_VOCODER,
            MODULE_VST3, MODULE_WARP, MODULE_WAVEFOLDER, MODULE_WAVEGUIDE, MODULE_WAVETABLE,
            MODULE_WFS, MODULE_ZDF_FILTER,
        };

        // Tona-only synthetic module constants (not in audio_engine):
        /// Drum rack multi-sampler instrument module.
        pub const MODULE_DRUM_RACK: &str = "DrumRack";
        /// Monophonic analog-modeled synthesizer module.
        pub const MODULE_ANALOG_MONO: &str = "AnalogMono";
        /// Expressive singing lead synthesizer module.
        pub const MODULE_SINGING_LEAD: &str = "SingingLead";
        // Plugin hosting (Tona-level, not audio_engine DSP):
        /// Generic external plugin constructor alias.
        pub const MODULE_PLUGIN: &str = "Plugin";
        /// Audio Unit plugin host module.
        pub const MODULE_AU: &str = "Au";
        /// LV2 plugin host module.
        pub const MODULE_LV2: &str = "Lv2";
    }

    /// Standard node identifiers for instruments, effects, and mix bus routing.
    pub mod nodes {
        // Top-level Node Names
        /// Master output bus node name.
        pub const NODE_MASTER: &str = "out";
        /// Default audio output node name.
        pub const NODE_OUT: &str = "out";
        /// Auto-inserted default mix-master summing node identifier.
        pub const NODE_AUTOMIX: &str = "__automix";
        /// Legacy auto-mixer summing node identifier.
        pub const NODE_AUTO_MIXER: &str = "__auto_mixer";
        /// Alias prefix used when a custom `master`/`out` node is wrapped ahead of the safety limiter.
        pub const NODE_USER_MASTER_PREFIX: &str = "__user_master";
        /// Alias prefix used for interposed `mix { master ... }` gain faders.
        pub const NODE_MASTER_FADER_PREFIX: &str = "__master_fader";

        /// Returns true if the node name represents a terminal audio output sink.
        #[must_use]
        pub fn is_terminal_node(name: &str) -> bool {
            let lower = name.trim().to_ascii_lowercase();
            matches!(lower.as_str(), "out" | "master" | "main" | "dac" | "output")
        }

        /// Returns true if `name` is a master/mixer audio sink node.
        ///
        /// Matches terminal sinks, auto-mixers, wrapped custom masters (`__user_master*`), and
        /// interposed master faders (`__master_fader*`).
        #[must_use]
        pub fn is_master_sink_node(name: &str) -> bool {
            let lower = name.trim().to_ascii_lowercase();
            is_terminal_node(&lower)
                || matches!(lower.as_str(), NODE_AUTOMIX | NODE_AUTO_MIXER)
                || lower == NODE_USER_MASTER_PREFIX
                || lower.starts_with("__user_master_")
                || lower == NODE_MASTER_FADER_PREFIX
                || lower.starts_with("__master_fader_")
        }

        // Standard drum and instrument node IDs
        /// Kick drum node identifier.
        pub const NODE_KICK: &str = "kick";
        /// Snare drum node identifier.
        pub const NODE_SNARE: &str = "snare";
        /// Clap percussion node identifier.
        pub const NODE_CLAP: &str = "clap";
        /// Hi-hat (generic) node identifier.
        pub const NODE_HATS: &str = "hats";
        /// Closed hi-hat node identifier.
        pub const NODE_HATS_C: &str = "hats_c";
        /// Open hi-hat node identifier.
        pub const NODE_HATS_O: &str = "hats_o";
        /// Percussion node identifier.
        pub const NODE_PERC: &str = "perc";
        /// Tom drum node identifier.
        pub const NODE_TOM: &str = "tom";
        /// Ride cymbal node identifier.
        pub const NODE_RIDE: &str = "ride";
        /// Crash cymbal node identifier.
        pub const NODE_CRASH: &str = "crash";
        /// Cowbell percussion node identifier.
        pub const NODE_COWBELL: &str = "cowbell";
        /// Sub-bass synthesizer node identifier.
        pub const NODE_SUB: &str = "sub";
        /// Bass synthesizer node identifier.
        pub const NODE_BASS: &str = "bass";
        /// Acid bass (303-style) node identifier.
        pub const NODE_ACID: &str = "acid";
        /// Lead synthesizer node identifier.
        pub const NODE_LEAD: &str = "lead";
        /// Pad synthesizer node identifier.
        pub const NODE_PAD: &str = "pad";
        /// Pluck synthesizer node identifier.
        pub const NODE_PLUCK: &str = "pluck";
        /// Arpeggiator node identifier.
        pub const NODE_ARP: &str = "arp";
        /// Keys / keyboard instrument node identifier.
        pub const NODE_KEYS: &str = "keys";
        /// Spatial / reverb send bus node identifier.
        pub const NODE_SPACE: &str = "space";
        /// Echo / delay send bus node identifier.
        pub const NODE_ECHO: &str = "echo";
        /// Distortion effect node identifier.
        pub const NODE_DIST: &str = "dist";

        // Extended instrument node names
        /// Piano instrument node identifier.
        pub const NODE_PIANO: &str = "piano";
        /// Tine electric piano patch/node identifier.
        pub const NODE_TINE_PIANO: &str = "tine_piano";
        /// Guitar instrument node identifier.
        pub const NODE_GUITAR: &str = "guitar";
        /// Upright bass node identifier.
        pub const NODE_UPRIGHT: &str = "upright";
        /// String ensemble node identifier.
        pub const NODE_STRINGS: &str = "strings";
        /// Saxophone instrument node identifier.
        pub const NODE_SAX: &str = "sax";
        /// Horn section node identifier.
        pub const NODE_HORNS: &str = "horns";
        /// Brass section node identifier.
        pub const NODE_BRASS: &str = "brass";
        /// Vibraphone instrument node identifier.
        pub const NODE_VIBES: &str = "vibes";
        /// Reese bass synthesizer node identifier.
        pub const NODE_REESE: &str = "reese";
    }

    /// Audio and CV port name constants for graph node connections.
    pub mod ports {
        /// Default audio input port.
        pub const PORT_IN: &str = "in";
        /// Default audio output port.
        pub const PORT_OUT: &str = "out";
        /// Signal processing input port.
        pub const PORT_IN_SIGNAL: &str = "in_signal";
        /// Generic input port (aliased).
        pub const PORT_INPUT: &str = "input";
        /// Sidechain input port for dynamics processors.
        pub const PORT_SIDECHAIN: &str = "sidechain";
        /// Explicit audio input port.
        pub const PORT_AUDIO_IN: &str = "audio_in";
        /// Explicit audio output port.
        pub const PORT_AUDIO_OUT: &str = "audio_out";
        /// Left channel port.
        pub const PORT_LEFT: &str = "left";
        /// Right channel port.
        pub const PORT_RIGHT: &str = "right";
        /// Left channel output port.
        pub const PORT_LEFT_OUT: &str = "left_out";
        /// Right channel output port.
        pub const PORT_RIGHT_OUT: &str = "right_out";
        /// Vocoder carrier input port.
        pub const PORT_CARRIER: &str = "carrier";
        /// Vocoder modulator input port.
        pub const PORT_MODULATOR: &str = "modulator";
        /// Send bus routing port.
        pub const PORT_SEND: &str = "send";
        /// Control voltage input port.
        pub const PORT_CV_IN: &str = "cv_in";
        /// Control voltage output port.
        pub const PORT_CV_OUT: &str = "cv_out";
        /// Gate output port for envelope triggers.
        pub const PORT_GATE_OUT: &str = "gate_out";
        /// MIDI output port.
        pub const PORT_MIDI_OUT: &str = "midi_out";
        /// Stem separation: vocals output port.
        pub const PORT_VOCALS: &str = "vocals";
        /// Stem separation: drums output port.
        pub const PORT_DRUMS: &str = "drums";
        /// Stem separation: bass output port.
        pub const PORT_BASS: &str = "bass";
        /// Stem separation: melody output port.
        pub const PORT_MELODY: &str = "melody";
        /// VST3/CLAP host input that routes modulation onto a named plugin parameter.
        pub const PORT_PARAM_MOD_IN: &str = "param_mod_in";
    }

    /// Scheduled event type identifiers for the audio graph runtime.
    pub mod events {
        /// MIDI note-on event type.
        pub const EVENT_NOTE_ON: &str = "note_on";
        /// MIDI note-off event type.
        pub const EVENT_NOTE_OFF: &str = "note_off";
        /// Chord release event type generated by chord note expansion.
        pub const EVENT_CHORD_OFF: &str = "chord_off";
        /// Parameter automation sweep event type.
        pub const EVENT_AUTOMATE: &str = "automate";
        /// Sidechain ducking trigger event type.
        pub const EVENT_SIDECHAIN: &str = "sidechain";
        /// Single-voice monophonic/MPE pitch-bend glide event type.
        pub const EVENT_NOTE_GLIDE: &str = "note_glide";
    }

    /// DSP node parameter name constants used for audio graph configuration.
    pub mod params {
        /// Common Scale & Musical Defaults
        /// Default minor scale name.
        pub const DEFAULT_SCALE_MINOR: &str = "minor";
        /// Default root note (C3 = MIDI 60).
        pub const DEFAULT_ROOT_NOTE: &str = "C3";
        /// Default tempo in beats per minute.
        pub const DEFAULT_BPM: f64 = 120.0;

        // Core note/event parameters
        /// MIDI note name or number parameter.
        pub const PARAM_NOTE: &str = "note";
        /// Note velocity (0.0–1.0) parameter.
        pub const PARAM_VELOCITY: &str = "velocity";
        /// Note duration in beats parameter.
        pub const PARAM_DURATION_BEATS: &str = "duration_beats";
        /// Short alias for duration parameter.
        pub const PARAM_DUR: &str = "dur";
        /// Duration parameter (seconds or beats).
        pub const PARAM_DURATION: &str = "duration";

        // Filter parameters
        /// Filter cutoff frequency parameter.
        pub const PARAM_CUTOFF: &str = "cutoff";
        /// Short alias for cutoff.
        pub const PARAM_CUT: &str = "cut";
        /// Filter resonance parameter (0.0–1.0).
        pub const PARAM_RESONANCE: &str = "resonance";
        /// Short alias for resonance.
        pub const PARAM_RES: &str = "res";
        /// Generator argument that inserts an auto `LadderFilter` at this cutoff (`lpf: 800`).
        pub const PARAM_LPF: &str = "lpf";
        /// High-pass filter cutoff parameter.
        pub const PARAM_HPF_CUTOFF: &str = "hpf_cutoff";

        // Automation and routing parameters
        /// Target node ID for automation events.
        pub const PARAM_TARGET_ID: &str = "target_id";
        /// Modulation or sidechain depth parameter.
        pub const PARAM_DEPTH: &str = "depth";
        /// Automation start value parameter.
        pub const PARAM_FROM: &str = "from";
        /// Automation end value parameter.
        pub const PARAM_TO: &str = "to";
        /// Automation start beat parameter.
        pub const PARAM_START_BEAT: &str = "start_beat";
        /// Automation end beat parameter.
        pub const PARAM_END_BEAT: &str = "end_beat";
        /// Target parameter name for automation.
        pub const PARAM_PARAMETER: &str = "parameter";
        /// External plugin binary path parameter.
        pub const PARAM_PLUGIN_PATH: &str = "plugin_path";
        /// Applied missing-capability resolution policy (`"ignore"` or `"replace"`).
        pub const PARAM_MISSING_POLICY: &str = "missing_policy";
        /// External plugin parameter modulation ID.
        pub const PARAM_PARAM_MOD_ID: &str = "param_mod_id";

        // Effect mix and feedback
        /// Dry/wet mix parameter (0.0 = dry, 1.0 = wet).
        pub const PARAM_MIX: &str = "mix";
        /// Delay/reverb feedback parameter.
        pub const PARAM_FEEDBACK: &str = "feedback";
        /// Delay time parameter.
        pub const PARAM_TIME: &str = "time";
        /// Delay time alias.
        pub const PARAM_DELAY: &str = "delay";
        /// FX output/send level (0.0-1.0); 1.0 = unity/neutral.
        pub const PARAM_SEND_LEVEL: &str = "send_level";

        // ADSR envelope parameters
        /// Amplitude envelope decay parameter.
        pub const PARAM_DECAY: &str = "decay";
        /// Short alias for decay.
        pub const PARAM_DEC: &str = "dec";
        /// Amplitude envelope attack parameter.
        pub const PARAM_ATTACK: &str = "attack";
        /// Short alias for attack.
        pub const PARAM_ATT: &str = "att";
        /// Amplitude envelope sustain parameter.
        pub const PARAM_SUSTAIN: &str = "sustain";
        /// Short alias for sustain.
        pub const PARAM_SUS: &str = "sus";
        /// Amplitude envelope release parameter.
        pub const PARAM_RELEASE: &str = "release";
        /// Short alias for release.
        pub const PARAM_REL: &str = "rel";

        // Distortion and gain
        /// Distortion/saturation drive parameter.
        pub const PARAM_DRIVE: &str = "drive";
        /// Tone/tilt EQ parameter.
        pub const PARAM_TONE: &str = "tone";
        /// Output gain parameter (dB).
        pub const PARAM_GAIN: &str = "gain";
        /// Stereo panning parameter (-1.0 to 1.0).
        pub const PARAM_PAN: &str = "pan";
        /// Short alias for volume.
        pub const PARAM_VOL: &str = "vol";
        /// Volume parameter.
        pub const PARAM_VOLUME: &str = "volume";

        // Frequency and pitch
        /// Frequency in Hz parameter.
        pub const PARAM_HZ: &str = "hz";
        /// MIDI note number parameter.
        pub const PARAM_MIDI: &str = "midi";
        /// Sample file/slot parameter.
        pub const PARAM_SAMPLE: &str = "sample";
        /// Number of equal-length slices a loaded sample is chopped into
        /// (`.slice(n)` / `.chop(n)`). Consumed by the runtime after the sample is
        /// decoded to emit absolute-frame slice boundaries via `SetSlices`.
        pub const PARAM_SLICE_COUNT: &str = "slice_count";

        // Oscillator parameters
        /// Generic oscillator parameter.
        pub const PARAM_OSC: &str = "osc";
        /// Oscillator 1 parameter group.
        pub const PARAM_OSC1: &str = "osc1";
        /// Oscillator 2 parameter group.
        pub const PARAM_OSC2: &str = "osc2";
        /// Oscillator 3 parameter group.
        pub const PARAM_OSC3: &str = "osc3";
        /// Sub-oscillator parameter.
        pub const PARAM_SUB: &str = "sub";
        /// Oscillator 1 waveform selector.
        pub const PARAM_OSC1_WAVEFORM: &str = "osc1_waveform";
        /// Oscillator 2 waveform selector.
        pub const PARAM_OSC2_WAVEFORM: &str = "osc2_waveform";
        /// Oscillator 3 waveform selector.
        pub const PARAM_OSC3_WAVEFORM: &str = "osc3_waveform";
        /// Generic waveform selector.
        pub const PARAM_WAVE: &str = "wave";
        /// Waveform shape / waveshaping amount.
        pub const PARAM_SHAPE: &str = "shape";

        // Modulation and LFO
        /// Modulation rate parameter.
        pub const PARAM_RATE: &str = "rate";
        /// Modulation amount parameter.
        pub const PARAM_AMOUNT: &str = "amount";
        /// Generic value parameter.
        pub const PARAM_VALUE: &str = "value";
        /// Compression/expansion ratio.
        pub const PARAM_RATIO: &str = "ratio";

        // Reverb parameters
        /// Reverb room size parameter.
        pub const PARAM_ROOM: &str = "room";
        /// Reverb room size (alias).
        pub const PARAM_ROOM_SIZE: &str = "room_size";
        /// Chorus effect intensity.
        pub const PARAM_CHORUS: &str = "chorus";

        // Bitcrusher parameters
        /// Bit depth reduction parameter.
        pub const PARAM_BITS: &str = "bits";
        /// Sample rate reduction parameter.
        pub const PARAM_DOWNSAMPLE: &str = "downsample";

        // Compressor parameters
        /// Compressor threshold (dB).
        pub const PARAM_THRESHOLD: &str = "threshold";
        /// Compressor makeup gain (dB).
        pub const PARAM_MAKEUP: &str = "makeup";
        /// Compressor knee width (dB).
        pub const PARAM_KNEE: &str = "knee";
        /// Compressor lookahead time.
        pub const PARAM_LOOKAHEAD: &str = "lookahead";
        /// Limiter ceiling (dB).
        pub const PARAM_CEILING: &str = "ceiling";
        /// Auto-makeup gain enable flag.
        pub const PARAM_AUTO_MAKEUP: &str = "auto_makeup";

        // Synthesizer parameters
        /// Timbral color parameter.
        pub const PARAM_COLOR: &str = "color";
        /// Wavetable morph position.
        pub const PARAM_MORPH: &str = "morph";
        /// Reverb/filter damping parameter.
        pub const PARAM_DAMPING: &str = "damping";
        /// Short alias for damping.
        pub const PARAM_DAMP: &str = "damp";
        /// Pitch in semitones parameter.
        pub const PARAM_PITCH: &str = "pitch";
        /// Pitch shift in semitones.
        pub const PARAM_PITCH_SHIFT: &str = "pitch_shift";
        /// Transposition in semitones (pitch alias).
        pub const PARAM_TRANSPOSE: &str = "transpose";
        /// Reverse playback flag.
        pub const PARAM_REVERSE: &str = "reverse";
        /// Module type selector parameter (e.g., drum type).
        pub const PARAM_TYPE: &str = "type";
        /// Drum transient snap parameter.
        pub const PARAM_SNAP: &str = "snap";
        /// Drum transient punch parameter.
        pub const PARAM_PUNCH: &str = "punch";
        /// Short alias for threshold.
        pub const PARAM_THRESH: &str = "thresh";

        // Tape effect parameters
        /// Tape wow depth parameter.
        pub const PARAM_WOW: &str = "wow";
        /// Saturation amount parameter.
        pub const PARAM_SATURATION: &str = "saturation";
        /// Playback speed parameter.
        pub const PARAM_SPEED: &str = "speed";
        /// Tape/vinyl wear amount.
        pub const PARAM_WEAR: &str = "wear";
        /// Noise floor level parameter.
        pub const PARAM_NOISE: &str = "noise";
        /// Tape hiss level parameter.
        pub const PARAM_HISS: &str = "hiss";

        // Wavefolder / multiband parameters
        /// Generic size parameter.
        pub const PARAM_SIZE: &str = "size";
        /// Wavefolder fold count.
        pub const PARAM_FOLDS: &str = "folds";
        /// Wavefolder symmetry parameter.
        pub const PARAM_SYMMETRY: &str = "symmetry";
        /// Multiband processing band count.
        pub const PARAM_BANDS: &str = "bands";
        /// Multiband crossover frequency.
        pub const PARAM_CROSSOVER: &str = "crossover";

        // Voice and unison parameters
        /// High-frequency brightness parameter.
        pub const PARAM_BRIGHTNESS: &str = "brightness";
        /// Polyphony voice count.
        pub const PARAM_VOICES: &str = "voices";
        /// Waveform selector parameter.
        pub const PARAM_WAVEFORM: &str = "waveform";
        /// Output limiter enable/amount.
        pub const PARAM_LIMITER: &str = "limiter";
        /// Stereo spread parameter.
        pub const PARAM_SPREAD: &str = "spread";
        /// Unison voice count.
        pub const PARAM_UNISON: &str = "unison";
        /// Unison detune amount (cents).
        pub const PARAM_DETUNE: &str = "detune";
        /// Frequency parameter (Hz).
        pub const PARAM_FREQ: &str = "freq";
        /// Frequency parameter (alias).
        pub const PARAM_FREQUENCY: &str = "frequency";
        /// Reverb pre-delay parameter.
        pub const PARAM_PRE_DELAY: &str = "pre_delay";
        /// Stereo width parameter.
        pub const PARAM_WIDTH: &str = "width";
        /// Reverb shimmer amount.
        pub const PARAM_SHIMMER: &str = "shimmer";
        /// Physical modeling tension parameter.
        pub const PARAM_TENSION: &str = "tension";
        /// Tape bias parameter.
        pub const PARAM_BIAS: &str = "bias";
        /// Timbral quality parameter.
        pub const PARAM_TIMBRE: &str = "timbre";
        /// Envelope modulation depth.
        pub const PARAM_ENV_MOD: &str = "env_mod";
        /// Operating mode selector.
        pub const PARAM_MODE: &str = "mode";
        /// Automation curve type (linear, exponential, etc.).
        pub const PARAM_CURVE: &str = "curve";
        /// Generic index parameter.
        pub const PARAM_INDEX: &str = "index";
        /// FM synthesis modulation index.
        pub const PARAM_MOD_INDEX: &str = "mod_index";
        /// Sample slice start position.
        pub const PARAM_SLICE_START: &str = "slice_start";
        /// Sample slice length.
        pub const PARAM_SLICE_LEN: &str = "slice_len";
        /// Choke group assignment.
        pub const PARAM_CHOKE: &str = "choke";
        /// Portamento / slide parameter.
        pub const PARAM_SLIDE: &str = "slide";
        /// Accent velocity boost.
        pub const PARAM_ACCENT: &str = "accent";
        /// LFO rate parameter.
        pub const PARAM_LFO_RATE: &str = "lfo_rate";
        /// LFO depth parameter.
        pub const PARAM_LFO_DEPTH: &str = "lfo_depth";
        /// LFO waveform shape.
        pub const PARAM_LFO_SHAPE: &str = "lfo_shape";
        /// Compression amount parameter.
        pub const PARAM_COMP: &str = "comp";
        /// Compressor sidechain detector highpass filter cutoff parameter.
        pub const PARAM_SC_HPF: &str = "sc_hpf";
        /// Compressor sidechain detector highpass filter cutoff parameter (long name).
        pub const PARAM_SIDECHAIN_HPF: &str = "sidechain_hpf";
        /// Module bypass state parameter.
        pub const PARAM_BYPASS: &str = "bypass";
        /// Module mute state parameter.
        pub const PARAM_MUTE: &str = "mute";
        /// Muted boolean parameter.
        pub const PARAM_MUTED: &str = "muted";
        /// Module solo state parameter.
        pub const PARAM_SOLO: &str = "solo";
        /// Soloed boolean parameter.
        pub const PARAM_SOLOED: &str = "soloed";
        /// Mastering preset selector parameter.
        pub const PARAM_PRESET: &str = "preset";
        /// Mastering style selector parameter.
        pub const PARAM_STYLE: &str = "style";
        /// Sub-bass mono crossover frequency parameter.
        pub const PARAM_MONO_CROSSOVER: &str = "mono_crossover";
        /// Sub-bass mono amount parameter.
        pub const PARAM_MONO_AMOUNT: &str = "mono_amount";
        /// Sub-bass mono stereo width parameter.
        pub const PARAM_MONO_WIDTH: &str = "mono_width";
        /// Sub-bass mono bypass parameter.
        pub const PARAM_MONO_OFF: &str = "mono_off";
        /// Fine-tune parameter (cents).
        pub const PARAM_FINE: &str = "fine";
        /// Tuning parameter (alias routed to a pitch/detune port).
        pub const PARAM_TUNE: &str = "tune";
        /// Detune-in-cents parameter (alias routed to a pitch/detune port).
        pub const PARAM_CENTS: &str = "cents";
        /// Synthesis model selector.
        pub const PARAM_MODEL: &str = "model";

        // Filter envelope parameters
        /// Filter envelope attack time.
        pub const PARAM_FILTER_ATTACK: &str = "filter_attack";
        /// Filter envelope decay time.
        pub const PARAM_FILTER_DECAY: &str = "filter_decay";
        /// Filter envelope sustain level.
        pub const PARAM_FILTER_SUSTAIN: &str = "filter_sustain";
        /// Filter envelope release time.
        pub const PARAM_FILTER_RELEASE: &str = "filter_release";
        /// Filter envelope modulation amount.
        pub const PARAM_FILTER_ENV_AMOUNT: &str = "filter_env_amount";

        // Pitch envelope parameters
        /// Pitch envelope attack time.
        pub const PARAM_PITCH_ATTACK: &str = "pitch_attack";
        /// Pitch envelope decay time.
        pub const PARAM_PITCH_DECAY: &str = "pitch_decay";
        /// Pitch envelope sustain level.
        pub const PARAM_PITCH_SUSTAIN: &str = "pitch_sustain";
        /// Pitch envelope release time.
        pub const PARAM_PITCH_RELEASE: &str = "pitch_release";
        /// Pitch envelope modulation amount.
        pub const PARAM_PITCH_ENV_AMOUNT: &str = "pitch_env_amount";

        // Multi-oscillator parameters
        /// Secondary oscillator waveform selector.
        pub const PARAM_WAVEFORM_SECONDARY: &str = "waveform_secondary";
        /// Oscillator mix balance.
        pub const PARAM_OSC_MIX: &str = "osc_mix";
        /// Oscillator detune amount.
        pub const PARAM_OSC_DETUNE: &str = "osc_detune";
        /// Ping-pong delay enable flag.
        pub const PARAM_PING_PONG: &str = "ping_pong";
        /// Portamento glide time.
        pub const PARAM_GLIDE: &str = "glide";
        /// Global master tuning offset (cents).
        pub const PARAM_MASTER_TUNE: &str = "master_tune";

        // Drum type parameters
        /// Kick drum type identifier.
        pub const PARAM_TYPE_KICK: &str = "kick";
        /// Snare drum type identifier.
        pub const PARAM_TYPE_SNARE: &str = "snare";
        /// Clap percussion type identifier.
        pub const PARAM_TYPE_CLAP: &str = "clap";
        /// Closed hi-hat type identifier.
        pub const PARAM_TYPE_HAT_CLOSED: &str = "hat_closed";
        /// Open hi-hat type identifier.
        pub const PARAM_TYPE_HAT_OPEN: &str = "hat_open";
        /// Generic percussion type identifier.
        pub const PARAM_TYPE_PERC: &str = "perc";
        /// Tom drum type identifier.
        pub const PARAM_TYPE_TOM: &str = "tom";
        /// Ride cymbal type identifier.
        pub const PARAM_TYPE_RIDE: &str = "ride";
        /// Crash cymbal type identifier.
        pub const PARAM_TYPE_CRASH: &str = "crash";
        /// Cowbell type identifier.
        pub const PARAM_TYPE_COWBELL: &str = "cowbell";

        // Extended Instrument & MPE Parameters (Tracks F.1 & F.6)
        /// Filter topology selector (`#lp`, `#hp`, `#bp`, `#notch`).
        pub const PARAM_FILTER_TYPE: &str = "filter_type";
        /// Filter pole slope in dB/oct (`12` or `24`).
        pub const PARAM_FILTER_SLOPE: &str = "filter_slope";
        /// Sub-oscillator mix level (`0.0..=1.0`).
        pub const PARAM_SUB_LEVEL: &str = "sub_level";
        /// Sub-oscillator octave offset (`-1` or `-2`).
        pub const PARAM_SUB_OCTAVE: &str = "sub_octave";
        /// Pulse-width modulation LFO rate in Hz.
        pub const PARAM_PWM_RATE: &str = "pwm_rate";
        /// Pulse-width modulation depth (`0.0..=0.45`).
        pub const PARAM_PWM_DEPTH: &str = "pwm_depth";
        /// Monophonic legato envelope mode flag (`true`/`false` or `1.0`/`0.0`).
        pub const PARAM_LEGATO: &str = "legato";
        /// Normalized sampler loop start point (`0.0..=1.0`).
        pub const PARAM_LOOP_START: &str = "loop_start";
        /// Normalized sampler loop end point (`0.0..=1.0`).
        pub const PARAM_LOOP_END: &str = "loop_end";
        /// Equal-power loop boundary crossfade duration.
        pub const PARAM_CROSS_FADE: &str = "cross_fade";
        /// Granular synthesis grain duration in milliseconds.
        pub const PARAM_GRAIN_SIZE_MS: &str = "grain_size_ms";
        /// Granular synthesis overlapping grains per second.
        pub const PARAM_GRAIN_DENSITY: &str = "grain_density";
        /// Granular synthesis playback head randomization (`0.0..=1.0`).
        pub const PARAM_POS_JITTER: &str = "pos_jitter";
        /// Granular synthesis per-grain random pitch detune in cents.
        pub const PARAM_PITCH_SPREAD: &str = "pitch_spread";
        /// Sampler round-robin mode alias.
        pub const PARAM_ROUND_ROBIN: &str = "round_robin";
        /// Sampler round-robin mode (`#sequential`, `#random`, `#true_random`).
        pub const PARAM_RR_MODE: &str = "rr_mode";
        /// Normalized sample playback start offset (`0.0..=1.0`).
        pub const PARAM_SAMPLE_OFFSET: &str = "sample_offset";
        /// Waveguide/modal nonlinear feedback tension (`0.0..=1.0`).
        pub const PARAM_FEEDBACK_TENSION: &str = "feedback_tension";
        /// Per-note MPE channel pressure / aftertouch (`0.0..=1.0`).
        pub const PARAM_PRESSURE: &str = "pressure";
        /// Per-note MPE pitch bend offset in semitones.
        pub const PARAM_BEND: &str = "bend";
        /// Per-step gate length multiplier (`0.0..=4.0`).
        pub const PARAM_GATE: &str = "gate";
        /// 1V/octave keyboard filter cutoff tracking (`0.0..=1.0`).
        pub const PARAM_FILTER_KEYTRACK: &str = "filter_keytrack";
        /// Depth of the pitch-tracked keyboard stereo image (`0.0` centred solo voice ..= `1.0` piano).
        pub const PARAM_KEYBOARD_PAN: &str = "keyboard_pan";
        /// Attack stage slope tension (`-1.0..=1.0`).
        pub const PARAM_ATTACK_CURVE: &str = "attack_curve";
        /// Decay stage slope tension (`-1.0..=1.0`).
        pub const PARAM_DECAY_CURVE: &str = "decay_curve";
        /// Release stage slope tension (`-1.0..=1.0`).
        pub const PARAM_RELEASE_CURVE: &str = "release_curve";
        /// Filter envelope attack stage slope tension (`-1.0..=1.0`).
        pub const PARAM_FILTER_ATTACK_CURVE: &str = "filter_attack_curve";
        /// Filter envelope decay stage slope tension (`-1.0..=1.0`).
        pub const PARAM_FILTER_DECAY_CURVE: &str = "filter_decay_curve";
        /// Filter envelope release stage slope tension (`-1.0..=1.0`).
        pub const PARAM_FILTER_RELEASE_CURVE: &str = "filter_release_curve";
        /// Velocity sensitivity of VCA amplitude (`0.0..=1.0`).
        pub const PARAM_VEL_TO_AMP: &str = "vel_to_amp";
        /// Velocity modulation of filter cutoff (`-60.0..=60.0` or `-1.0..=1.0`).
        pub const PARAM_VEL_TO_CUTOFF: &str = "vel_to_cutoff";
        /// Velocity scaling of filter envelope depth (`-1.0..=1.0`).
        pub const PARAM_VEL_TO_FILTER_ENV: &str = "vel_to_filter_env";
        /// Velocity scaling of envelope attack speed (`-1.0..=1.0`).
        pub const PARAM_VEL_TO_ATTACK: &str = "vel_to_attack";
        /// Concave / Linear / Convex velocity response curve (`-1.0..=1.0`).
        pub const PARAM_VEL_CURVE: &str = "vel_curve";
        /// Casio CZ Phase Distortion wave distortion index (`0.0..=1.0`).
        pub const PARAM_DCW: &str = "dcw";
        /// Internal decay envelope depth (`-1.0..=1.0`).
        pub const PARAM_ENV_DEPTH: &str = "env_depth";
        /// Internal decay envelope rate in Hz (`0.01..=50.0`).
        pub const PARAM_ENV_RATE: &str = "env_rate";
        /// Vector synth horizontal X coordinate (`-1.0..=1.0`).
        pub const PARAM_POS_X: &str = "pos_x";
        /// Vector synth vertical Y coordinate (`-1.0..=1.0`).
        pub const PARAM_POS_Y: &str = "pos_y";
        /// Vector synth orbital LFO shape selector (`0=manual..=5=random_walk`).
        pub const PARAM_ORBIT_SHAPE: &str = "orbit_shape";
        /// Vector synth orbital LFO speed in Hz (`0.01..=50.0`).
        pub const PARAM_ORBIT_SPEED: &str = "orbit_speed";
        /// Vector synth orbital LFO radius/depth (`0.0..=1.0`).
        pub const PARAM_ORBIT_RADIUS: &str = "orbit_radius";
        /// Subharmonic master oscillator 1 frequency.
        pub const PARAM_FREQ1: &str = "freq1";
        /// Subharmonic master oscillator 2 frequency.
        pub const PARAM_FREQ2: &str = "freq2";
        /// Subharmonic oscillator 1 waveform selector.
        pub const PARAM_WAVE1: &str = "wave1";
        /// Subharmonic oscillator 2 waveform selector.
        pub const PARAM_WAVE2: &str = "wave2";
        /// Subharmonic sub-divider 1.1 integer ratio (1..16).
        pub const PARAM_DIV1_1: &str = "div1_1";
        /// Subharmonic sub-divider 1.2 integer ratio (1..16).
        pub const PARAM_DIV1_2: &str = "div1_2";
        /// Subharmonic sub-divider 2.1 integer ratio (1..16).
        pub const PARAM_DIV2_1: &str = "div2_1";
        /// Subharmonic sub-divider 2.2 integer ratio (1..16).
        pub const PARAM_DIV2_2: &str = "div2_2";
        /// Subharmonic master oscillator 1 mix level.
        pub const PARAM_MIX_OSC1: &str = "mix_osc1";
        /// Subharmonic master oscillator 2 mix level.
        pub const PARAM_MIX_OSC2: &str = "mix_osc2";
        /// Subharmonic sub-oscillator 1.1 mix level.
        pub const PARAM_MIX_SUB1_1: &str = "mix_sub1_1";
        /// Subharmonic sub-oscillator 1.2 mix level.
        pub const PARAM_MIX_SUB1_2: &str = "mix_sub1_2";
        /// Subharmonic sub-oscillator 2.1 mix level.
        pub const PARAM_MIX_SUB2_1: &str = "mix_sub2_1";
        /// Subharmonic sub-oscillator 2.2 mix level.
        pub const PARAM_MIX_SUB2_2: &str = "mix_sub2_2";
        /// Trigger input pulse parameter (`0.0..=1.0`).
        pub const PARAM_TRIGGER: &str = "trigger";
        /// Drum circuit pitch dive depth in Hz (`0.0..=500.0`).
        pub const PARAM_PITCH_DEPTH: &str = "pitch_depth";
        /// Drum circuit pitch dive decay time in seconds (`0.005..=0.5`).
        pub const PARAM_PITCH_DECAY_S: &str = "pitch_decay";
        /// Snare wire snappy noise amount (`0.0..=1.0`).
        pub const PARAM_SNAPPY: &str = "snappy";
        /// Snare wire noise decay time in seconds (`0.02..=2.0`).
        pub const PARAM_NOISE_DECAY: &str = "noise_decay";
        /// Beater click transient level (`0.0..=1.0`).
        pub const PARAM_CLICK: &str = "click";
        /// 55 Hz head-bump low-end resonance boost (`0.0..=1.0`).
        pub const PARAM_HEAD_BUMP: &str = "head_bump";
        /// Tape head azimuth alignment phase lag (`0.0..=1.0`).
        pub const PARAM_AZIMUTH: &str = "azimuth";
        /// Tape oxide dropout probability rate (`0.0..=1.0`).
        pub const PARAM_DROPOUTS: &str = "dropouts";
        /// Vinyl surface crackle and hiss level (`0.0..=1.0`).
        pub const PARAM_CRACKLE: &str = "crackle";
        /// Vinyl dust pops and impulse click rate (`0.0..=1.0`).
        pub const PARAM_POPS: &str = "pops";
        /// Codec target bitrate in kbps (`8.0..=320.0`).
        pub const PARAM_BITRATE: &str = "bitrate";
        /// Psychoacoustic masking threshold intensity (`0.0..=1.0`).
        pub const PARAM_MASKING: &str = "masking";
        /// Stochastic packet frame drop probability (`0.0..=1.0`).
        pub const PARAM_PACKET_LOSS: &str = "packet_loss";
        /// Codec high-frequency bandwidth cutoff scale (`0.1..=1.0`).
        pub const PARAM_BANDWIDTH: &str = "bandwidth";
    }

    /// Automation curve types, waveform names, and effect mode identifiers.
    pub mod audio {
        /// Default sample rate (Hz) for offline renders, exports, measurements, and new studio
        /// device configs. The engine's own `DEFAULT_SAMPLE_RATE` is only the pre-hardware fallback.
        pub const DEFAULT_RENDER_SAMPLE_RATE_HZ: u32 = 48_000;

        // Automation curves
        /// Linear interpolation curve.
        pub const CURVE_LINEAR: &str = "linear";
        /// Exponential interpolation curve (good for frequencies).
        pub const CURVE_EXPONENTIAL: &str = "exponential";
        /// S-curve / sigmoid interpolation.
        pub const CURVE_SCURVE: &str = "scurve";
        /// Instant step: holds `from` until the end, then jumps to `to` (used for `=` snaps).
        pub const CURVE_STEP: &str = "step";

        // Waveform names
        /// Sine waveform.
        pub const WAVE_SINE: &str = "sine";
        /// Sawtooth waveform.
        pub const WAVE_SAW: &str = "saw";
        /// Triangle waveform.
        pub const WAVE_TRIANGLE: &str = "triangle";
        /// Square waveform.
        pub const WAVE_SQUARE: &str = "square";
        /// Pulse waveform (variable duty cycle).
        pub const WAVE_PULSE: &str = "pulse";
        /// White noise waveform.
        pub const WAVE_NOISE: &str = "noise";

        // Distortion modes
        /// Overdrive distortion mode.
        pub const MODE_OVERDRIVE: &str = "overdrive";
        /// Fuzz distortion mode.
        pub const MODE_FUZZ: &str = "fuzz";
        /// Tube saturation distortion mode.
        pub const MODE_TUBE: &str = "tube";
        /// Tape saturation distortion mode.
        pub const MODE_TAPE: &str = "tape";
    }

    /// Diagnostic severity level identifiers.
    pub mod diagnostics {
        /// Error severity — compilation fails.
        pub const SEVERITY_ERROR: &str = "error";
        /// Warning severity — compilation succeeds with caution.
        pub const SEVERITY_WARNING: &str = "warning";
        /// Info severity — informational message only.
        pub const SEVERITY_INFO: &str = "info";
        /// W011: Plugin binary not found on disk fallback warning code.
        pub const DIAG_PLUGIN_BINARY_NOT_FOUND: &str = "W011";
        /// W011 warning message template.
        pub const WARN_PLUGIN_BINARY_NOT_FOUND: &str =
            "W011: Plugin binary not found at path, using pass-through mock";
    }

    /// Common drum sample asset name constants.
    pub mod samples {
        /// 909-style analog kick sample.
        pub const SAMPLE_ANALOG_KICK_909: &str = "analog_kick_909";
        /// 808-style crisp snare sample.
        pub const SAMPLE_CRISP_SNARE_808: &str = "crisp_snare_808";
        /// 909-style open hi-hat sample.
        pub const SAMPLE_OPEN_HAT_909: &str = "open_hat_909";
        /// Closed hi-hat sample.
        pub const SAMPLE_HAT_CLOSED: &str = "hat_closed";
        /// Analog clap sample.
        pub const SAMPLE_CLAP_ANALOG: &str = "clap_analog";
        /// Generic percussion sample.
        pub const SAMPLE_PERC: &str = "perc";
        /// Tom drum sample.
        pub const SAMPLE_TOM: &str = "tom";
    }
}

/// Source code position tracking for AST nodes and diagnostics.
///
/// Line and column are 1-indexed for user-facing display.
/// Offset is 0-indexed byte offset into the source string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceLocation {
    /// 1-indexed line number in the source file.
    pub line: usize,
    /// 1-indexed column number in the source line.
    pub column: usize,
    /// 0-indexed byte offset from the start of the source string.
    pub offset: usize,
}

impl Default for SourceLocation {
    fn default() -> Self {
        Self {
            line: 1,
            column: 1,
            offset: 0,
        }
    }
}

impl core::fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "line {}, col {}", self.line, self.column)
    }
}

/// Classification of lexer tokens produced by the `Tona` scanner.
///
/// Each variant represents a distinct syntactic element — keywords, literals,
/// operators, and punctuation used during parsing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenType {
    /// Numeric literal (integer or float, possibly with unit suffix).
    Number,
    /// String literal (double-quoted).
    String,
    /// Identifier (variable name, module name, etc.).
    Ident,
    /// Musical note literal (e.g., `C4`, `Eb3`).
    Note,
    /// Roman numeral chord degree (e.g., `IV`, `vi`).
    RomanNum,
    /// Symbol tag literal prefixed with `#` (e.g., `#kick`, `#minor`).
    SymbolTag,
    /// `bpm` global setting keyword.
    Bpm,
    /// `root` global setting keyword.
    Root,
    /// `scale` global setting keyword.
    Scale,
    /// `synth` declaration keyword.
    Synth,
    /// `filter` declaration keyword.
    Filter,
    /// `effect` declaration keyword.
    Effect,
    /// `sample` declaration keyword.
    Sample,
    /// `plugin` declaration keyword.
    Plugin,
    /// `section` arrangement keyword.
    Section,
    /// `seq` sequencing keyword.
    Seq,
    /// `mod` modulator declaration keyword.
    Mod,
    /// `fn` function definition keyword.
    Fn,
    /// `return` keyword.
    Return,
    /// `let` variable declaration keyword.
    Let,
    /// `const` constant declaration keyword.
    Const,
    /// `loop` statement keyword.
    Loop,
    /// `every` recurring event keyword.
    Every,
    /// `module` definition keyword.
    Module,
    /// `use` import keyword.
    Use,
    /// `alias` enum/symbol synonym keyword.
    Alias,
    /// `from` contextual import source keyword.
    From,
    /// `as` contextual rename/alias keyword.
    As,
    /// `sample_pack` registration keyword.
    SamplePack,
    /// `test` test block keyword.
    Test,
    /// `assert` assertion keyword.
    Assert,
    /// Pipe operator `>` for signal routing.
    Pipe, // >
    /// Reverse pipe operator `<`.
    PipeRev, // <
    /// Greater-than-or-equal comparison `>=`.
    GreaterEqual, // >=
    /// Less-than-or-equal comparison `<=`.
    LessEqual, // <=
    /// Equality comparison `==`.
    EqualEqual, // ==
    /// Inequality comparison `!=`.
    NotEqual, // !=
    /// Sum-pipe operator `<+>` for parallel signal mixing.
    SumPipe, // <+>
    /// Arrow operator `->` for directed connections.
    Arrow, // ->
    /// Fat-arrow operator `=>` for lambdas (`x => body`).
    FatArrow, // =>
    /// Assignment operator `=`.
    Assign, // =
    /// Colon `:` separator.
    Colon, // :
    /// Semicolon `;` statement terminator.
    Semicolon, // ;
    /// Comma `,` element separator.
    Comma, // ,
    /// Dot `.` member access or unit suffix.
    Dot, // .
    /// Double-dot `..` range operator for pattern slicing (`[a..b]`).
    DotDot, // ..
    /// Plus `+` arithmetic operator.
    Plus, // +
    /// Minus `-` arithmetic operator.
    Minus, // -
    /// Star `*` multiplication operator.
    Star, // *
    /// Slash `/` division operator.
    Slash, // /
    /// Percent `%` modulus operator.
    Percent, // %
    /// Left parenthesis `(`.
    LParen, // (
    /// Right parenthesis `)`.
    RParen, // )
    /// Left brace `{`.
    LBrace, // {
    /// Right brace `}`.
    RBrace, // }
    /// Left bracket `[`.
    LBracket, // [
    /// Right bracket `]`.
    RBracket, // ]
    /// Question mark `?` for probabilistic expressions.
    Question, // ?
    /// Exclamation mark `!`.
    Exclamation, // !
    /// Pipe character `|`.
    PipeChar, // |
    /// Bar line `|` inside pattern brackets `[...]`.
    BarLine,
    /// Ampersand `&`.
    Ampersand, // &
    /// Short-circuit logical AND `&&`.
    LogicalAnd, // &&
    /// Short-circuit logical OR `||`.
    LogicalOr, // ||
    /// Caret `^` for pitch shift notation.
    Hat, // ^
    /// Tilde `~` operator.
    Tilde, // ~
    /// At-sign `@` for velocity annotation.
    At, // @
    /// End-of-file sentinel token.
    Eof,
}

/// A single lexical token produced by the `Tona` lexer.
///
/// Contains the token classification, raw text value, optional parsed
/// numeric value and unit, plus source location span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Token {
    /// The classified type of this token.
    pub token_type: TokenType,
    /// The raw string value of the token as it appeared in source.
    pub value: CompactIdent,
    /// Pre-parsed numeric value for `Number` tokens; `None` for non-numeric tokens.
    pub num_value: Option<f64>,
    /// Optional unit suffix (e.g., `"hz"`, `"ms"`, `"beats"`) for number literals.
    pub unit: Option<CompactIdent>,
    /// Source location of the first character of this token.
    pub start: SourceLocation,
    /// Source location one past the last character of this token.
    pub end: SourceLocation,
}

impl Default for Token {
    fn default() -> Self {
        Self {
            token_type: TokenType::Eof,
            value: CompactIdent::empty(),
            num_value: None,
            unit: None,
            start: SourceLocation::default(),
            end: SourceLocation::default(),
        }
    }
}

/// Identifier alias for AST graph nodes, using [`CompactIdent`] for zero heap allocations.
pub type NodeId = CompactIdent;

pub mod ast;
pub mod diagnostics;
pub mod graph;

pub use self::{ast::*, diagnostics::*, graph::*};
pub use crate::runtime::SampleBuffer;
