//! Pre-Loaded Production Toolkits, Producer Kits, and Shareable Preset Bundles.
//!
//! Provides zero-boilerplate, sound-designed default instruments, send effects,
//! and genre-specific production kits:
//! - `#techno` / `#punchy_dance`: Punchy dance drums + acid drive + industrial space
//! - `#trap` / `#sub_boom`: Booming sub kick + snappy snare + ratchet hats
//! - `#lofi` (a.k.a. lo-fi hip-hop / boom-bap): now defined in the embedded standard library (`stdlib/`)
//!   (see `stdlib/kits/genres.tona`) as a block-`macro` kit rather than here in Rust.
//! - `#cyber_electro` / `#cyber`: Punchy electro drums + saw lead + stereo echo
//! - `#house` / `#deep_house`: 909 house kick + offbeat open hats + M1 organ stabs
//! - `#dnb` / `#jungle`: Fast punch drums + reese bass + high-shelf air shimmer
//! - `#synthwave` / `#retrowave`: 80s gated reverb snare + analog synth brass
//! - `#ambient` / `#cinematic`: Shimmer reverb + tape delay + soft felt pads

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::constants::{
        MODULE_DELAY, MODULE_DISTORTION, MODULE_DRUM_MACHINE, MODULE_MASTER_BUS, MODULE_POLY_SYNTH,
        MODULE_REVERB, NODE_ACID, NODE_ARP, NODE_BASS, NODE_BRASS, NODE_CLAP, NODE_DIST, NODE_ECHO,
        NODE_GUITAR, NODE_HATS, NODE_HATS_O, NODE_HORNS, NODE_KEYS, NODE_KICK, NODE_LEAD,
        NODE_MASTER, NODE_PAD, NODE_PERC, NODE_PIANO, NODE_PLUCK, NODE_REESE, NODE_SAX, NODE_SNARE,
        NODE_SPACE, NODE_STRINGS, NODE_SUB, NODE_TINE_PIANO, NODE_UPRIGHT, NODE_VIBES,
        PARAM_ATTACK, PARAM_BRIGHTNESS, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE, PARAM_FEEDBACK,
        PARAM_GAIN, PARAM_LIMITER, PARAM_MIX, PARAM_PUNCH, PARAM_RELEASE, PARAM_RESONANCE,
        PARAM_ROOM, PARAM_SNAP, PARAM_SUSTAIN, PARAM_TIME, PARAM_TONE, PARAM_TYPE,
        PARAM_TYPE_HAT_CLOSED, PARAM_TYPE_HAT_OPEN, PARAM_TYPE_RIDE, PARAM_VOICES, PARAM_VOLUME,
        PARAM_WAVEFORM, WAVE_SAW, WAVE_SINE, WAVE_SQUARE, WAVE_TRIANGLE,
    },
    types::{AudioConnection, AudioNodeConfig},
};

// ---------------------------------------------------------------------------
// Data-driven preset types
// ---------------------------------------------------------------------------

/// Send-effect bus configuration (reverb / delay / distortion).
#[derive(Debug, Clone, Copy)]
pub struct SendEffects {
    pub(crate) space: &'static [(&'static str, f64)],
    pub(crate) echo: &'static [(&'static str, f64)],
    pub(crate) dist: &'static [(&'static str, f64)],
}

/// A single instrument node: its ID, module type, and parameter key-value pairs.
///
/// Parameters use `ParamValue` to support both numeric and string values without
/// wrapping every literal in `serde_json::json!()`.
#[derive(Debug, Clone, Copy)]
pub struct InstrumentDef {
    pub(crate) id: &'static str,
    pub(crate) module_type: &'static str,
    pub(crate) params: &'static [(&'static str, ParamValue)],
}

/// Parameter value — avoids `serde_json::json!()` noise in the preset tables.
#[derive(Debug, Clone, Copy)]
pub enum ParamValue {
    F(f64),
    I(i64),
    S(&'static str),
}

impl From<ParamValue> for serde_json::Value {
    fn from(pv: ParamValue) -> Self {
        match pv {
            ParamValue::F(f) => Self::from(f),
            ParamValue::I(i) => Self::from(i),
            ParamValue::S(s) => Self::from(s),
        }
    }
}

/// Complete kit preset: send effects + instruments.
#[derive(Debug, Clone, Copy)]
pub struct KitPreset {
    pub(crate) sends: SendEffects,
    pub(crate) instruments: &'static [InstrumentDef],
}

// Shorthand aliases to keep the preset tables compact.
use ParamValue::{F, I, S};

const NODE_HAT_C: &str = "hat_c";
const NODE_HAT_O: &str = "hat_o";
const NODE_CRASH: &str = "crash";
const NODE_TOM_LO: &str = "tom_lo";
const NODE_TOM_HI: &str = "tom_hi";
const PARAM_TYPE_CRASH: &str = "crash";
const PARAM_TYPE_TOM: &str = "tom";
const PARAM_PITCH_KEY: &str = "pitch";

pub(crate) const VOICE_HAT_C_BRIGHT: InstrumentDef = InstrumentDef {
    id: NODE_HAT_C,
    module_type: MODULE_DRUM_MACHINE,
    params: &[
        (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
        (PARAM_BRIGHTNESS, F(11000.0)),
        (PARAM_DECAY, F(50.0)),
    ],
};

pub(crate) const VOICE_HAT_O_STD: InstrumentDef = InstrumentDef {
    id: NODE_HAT_O,
    module_type: MODULE_DRUM_MACHINE,
    params: &[
        (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
        (PARAM_DECAY, F(340.0)),
    ],
};

pub(crate) const VOICE_RIDE_STD: InstrumentDef = InstrumentDef {
    id: PARAM_TYPE_RIDE,
    module_type: MODULE_DRUM_MACHINE,
    params: &[
        (PARAM_TYPE, S(PARAM_TYPE_RIDE)),
        (PARAM_BRIGHTNESS, F(9200.0)),
        (PARAM_DECAY, F(750.0)),
    ],
};

pub(crate) const VOICE_CRASH_STD: InstrumentDef = InstrumentDef {
    id: NODE_CRASH,
    module_type: MODULE_DRUM_MACHINE,
    params: &[(PARAM_TYPE, S(PARAM_TYPE_CRASH)), (PARAM_DECAY, F(1400.0))],
};

pub(crate) const VOICE_TOM_LO_STD: InstrumentDef = InstrumentDef {
    id: NODE_TOM_LO,
    module_type: MODULE_DRUM_MACHINE,
    params: &[
        (PARAM_TYPE, S(PARAM_TYPE_TOM)),
        (PARAM_PITCH_KEY, F(0.30)),
        (PARAM_DECAY, F(300.0)),
    ],
};

pub(crate) const VOICE_TOM_HI_STD: InstrumentDef = InstrumentDef {
    id: NODE_TOM_HI,
    module_type: MODULE_DRUM_MACHINE,
    params: &[
        (PARAM_TYPE, S(PARAM_TYPE_TOM)),
        (PARAM_PITCH_KEY, F(0.65)),
        (PARAM_DECAY, F(230.0)),
    ],
};

pub(crate) const VOICE_PERC_STD: InstrumentDef = InstrumentDef {
    id: NODE_PERC,
    module_type: MODULE_DRUM_MACHINE,
    params: &[(PARAM_TYPE, S(NODE_PERC)), (PARAM_DECAY, F(120.0))],
};

pub(crate) const VOICE_CLAP_STD: InstrumentDef = InstrumentDef {
    id: NODE_CLAP,
    module_type: MODULE_DRUM_MACHINE,
    params: &[(PARAM_TYPE, S(NODE_CLAP)), (PARAM_DECAY, F(180.0))],
};

// ---------------------------------------------------------------------------
// Kit preset definitions (data-only, zero logic)
// ---------------------------------------------------------------------------

pub(crate) const TECHNO_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_DECAY, 0.88), (PARAM_MIX, 0.35)],
        echo: &[
            (PARAM_TIME, 0.1875),
            (PARAM_FEEDBACK, 0.48),
            (PARAM_MIX, 0.28),
        ],
        dist: &[(PARAM_DRIVE, 0.55), (PARAM_MIX, 0.60)],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.98)),
                (PARAM_DECAY, F(420.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.92)),
                (PARAM_DECAY, F(240.0)),
            ],
        },
        VOICE_CLAP_STD,
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(11000.0)),
                (PARAM_DECAY, F(50.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(350.0)),
            ],
        },
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SINE)),
                (PARAM_CUTOFF, F(160.0)),
                (PARAM_GAIN, F(0.95)),
            ],
        },
        InstrumentDef {
            id: NODE_BASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2400.0)),
                (PARAM_RESONANCE, F(0.88)),
            ],
        },
        InstrumentDef {
            id: NODE_ACID,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2600.0)),
                (PARAM_RESONANCE, F(0.92)),
            ],
        },
        InstrumentDef {
            id: NODE_LEAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(3600.0)),
                (PARAM_RESONANCE, F(0.65)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1200.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PLUCK,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_TRIANGLE)),
                (PARAM_CUTOFF, F(4500.0)),
                (PARAM_DECAY, F(250.0)),
            ],
        },
    ],
};

pub(crate) const TRAP_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_ROOM, 0.75), (PARAM_MIX, 0.25)],
        echo: &[
            (PARAM_TIME, 0.125),
            (PARAM_FEEDBACK, 0.40),
            (PARAM_MIX, 0.22),
        ],
        dist: &[(PARAM_DRIVE, 0.40), (PARAM_MIX, 0.45)],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.95)),
                (PARAM_DECAY, F(350.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.96)),
                (PARAM_DECAY, F(280.0)),
            ],
        },
        InstrumentDef {
            id: NODE_CLAP,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_CLAP)), (PARAM_DECAY, F(200.0))],
        },
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(12500.0)),
                (PARAM_DECAY, F(40.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(250.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SINE)),
                (PARAM_CUTOFF, F(180.0)),
                (PARAM_DECAY, F(850.0)),
            ],
        },
        InstrumentDef {
            id: NODE_LEAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_TRIANGLE)),
                (PARAM_CUTOFF, F(3200.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_SINE)),
                (PARAM_CUTOFF, F(1600.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PLUCK,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_TRIANGLE)),
                (PARAM_CUTOFF, F(5000.0)),
            ],
        },
    ],
};

pub(crate) const CYBER_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_ROOM, 0.82), (PARAM_MIX, 0.30)],
        echo: &[
            (PARAM_TIME, 0.1875),
            (PARAM_FEEDBACK, 0.45),
            (PARAM_MIX, 0.28),
        ],
        dist: &[(PARAM_DRIVE, 0.48), (PARAM_MIX, 0.50)],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.96)),
                (PARAM_DECAY, F(380.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.90)),
                (PARAM_DECAY, F(220.0)),
            ],
        },
        InstrumentDef {
            id: NODE_CLAP,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_CLAP)), (PARAM_DECAY, F(160.0))],
        },
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(10500.0)),
                (PARAM_DECAY, F(50.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(320.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SINE)), (PARAM_CUTOFF, F(150.0))],
        },
        InstrumentDef {
            id: NODE_BASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2200.0)),
                (PARAM_RESONANCE, F(0.85)),
            ],
        },
        InstrumentDef {
            id: NODE_LEAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(3200.0)),
                (PARAM_RESONANCE, F(0.65)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1400.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PLUCK,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_TRIANGLE)),
                (PARAM_CUTOFF, F(4500.0)),
            ],
        },
    ],
};

pub(crate) const HOUSE_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_ROOM, 0.78), (PARAM_MIX, 0.28)],
        echo: &[
            (PARAM_TIME, 0.1875),
            (PARAM_FEEDBACK, 0.40),
            (PARAM_MIX, 0.25),
        ],
        dist: &[],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.94)),
                (PARAM_DECAY, F(400.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.88)),
                (PARAM_DECAY, F(230.0)),
            ],
        },
        InstrumentDef {
            id: NODE_CLAP,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_CLAP)), (PARAM_DECAY, F(190.0))],
        },
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(9800.0)),
                (PARAM_DECAY, F(55.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(380.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SINE)), (PARAM_CUTOFF, F(150.0))],
        },
        InstrumentDef {
            id: NODE_BASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SQUARE)), (PARAM_CUTOFF, F(1200.0))],
        },
        InstrumentDef {
            id: NODE_KEYS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2800.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1500.0)),
            ],
        },
    ],
};

pub(crate) const DNB_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_ROOM, 0.85), (PARAM_MIX, 0.30)],
        echo: &[
            (PARAM_TIME, 0.125),
            (PARAM_FEEDBACK, 0.42),
            (PARAM_MIX, 0.25),
        ],
        dist: &[],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.98)),
                (PARAM_DECAY, F(300.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.98)),
                (PARAM_DECAY, F(200.0)),
            ],
        },
        VOICE_CLAP_STD,
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(12000.0)),
                (PARAM_DECAY, F(45.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(220.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SINE)), (PARAM_CUTOFF, F(140.0))],
        },
        InstrumentDef {
            id: NODE_REESE,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(2)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1800.0)),
                (PARAM_RESONANCE, F(0.65)),
            ],
        },
        InstrumentDef {
            id: NODE_LEAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(3400.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1300.0)),
            ],
        },
    ],
};

pub(crate) const SYNTHWAVE_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_DECAY, 0.92), (PARAM_MIX, 0.38)],
        echo: &[
            (PARAM_TIME, 0.25),
            (PARAM_FEEDBACK, 0.45),
            (PARAM_MIX, 0.30),
        ],
        dist: &[],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.94)),
                (PARAM_DECAY, F(420.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.94)),
                (PARAM_DECAY, F(320.0)),
            ],
        },
        VOICE_CLAP_STD,
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(9500.0)),
                (PARAM_DECAY, F(60.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        VOICE_RIDE_STD,
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        VOICE_PERC_STD,
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SINE)), (PARAM_CUTOFF, F(160.0))],
        },
        InstrumentDef {
            id: NODE_BASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SAW)), (PARAM_CUTOFF, F(1600.0))],
        },
        InstrumentDef {
            id: NODE_BRASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2600.0)),
                (PARAM_ATTACK, F(0.04)),
            ],
        },
        InstrumentDef {
            id: NODE_LEAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(3800.0)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(1400.0)),
            ],
        },
    ],
};

pub(crate) const JAZZ_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        space: &[(PARAM_DECAY, 0.68), (PARAM_MIX, 0.24)],
        echo: &[
            (PARAM_TIME, 0.25),
            (PARAM_FEEDBACK, 0.30),
            (PARAM_MIX, 0.18),
        ],
        dist: &[(PARAM_DRIVE, 0.15), (PARAM_MIX, 0.20)],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.72)),
                (PARAM_DECAY, F(240.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.68)),
                (PARAM_TONE, F(0.55)),
                (PARAM_DECAY, F(190.0)),
            ],
        },
        VOICE_CLAP_STD,
        InstrumentDef {
            id: NODE_HATS,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_CLOSED)),
                (PARAM_BRIGHTNESS, F(7800.0)),
                (PARAM_DECAY, F(45.0)),
            ],
        },
        InstrumentDef {
            id: NODE_HATS_O,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_HAT_OPEN)),
                (PARAM_DECAY, F(260.0)),
            ],
        },
        VOICE_HAT_C_BRIGHT,
        VOICE_HAT_O_STD,
        InstrumentDef {
            id: PARAM_TYPE_RIDE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_RIDE)),
                (PARAM_BRIGHTNESS, F(8800.0)),
                (PARAM_DECAY, F(650.0)),
            ],
        },
        VOICE_CRASH_STD,
        VOICE_TOM_LO_STD,
        VOICE_TOM_HI_STD,
        InstrumentDef {
            id: NODE_PERC,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_PERC)), (PARAM_DECAY, F(110.0))],
        },
        InstrumentDef {
            id: NODE_UPRIGHT,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(NODE_UPRIGHT)),
                (PARAM_CUTOFF, F(240.0)),
                (PARAM_ATTACK, F(0.015)),
                (PARAM_DECAY, F(0.45)),
                (PARAM_SUSTAIN, F(0.10)),
                (PARAM_RELEASE, F(0.15)),
                (PARAM_GAIN, F(0.45)),
            ],
        },
        InstrumentDef {
            id: NODE_SUB,
            module_type: MODULE_POLY_SYNTH,
            params: &[(PARAM_WAVEFORM, S(WAVE_SINE)), (PARAM_CUTOFF, F(120.0))],
        },
        InstrumentDef {
            id: NODE_BASS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(NODE_UPRIGHT)),
                (PARAM_CUTOFF, F(260.0)),
                (PARAM_ATTACK, F(0.015)),
                (PARAM_DECAY, F(0.45)),
                (PARAM_SUSTAIN, F(0.10)),
                (PARAM_RELEASE, F(0.15)),
            ],
        },
        InstrumentDef {
            id: NODE_PIANO,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(NODE_PIANO)),
                (PARAM_CUTOFF, F(1600.0)),
                (PARAM_ATTACK, F(0.006)),
                (PARAM_DECAY, F(0.60)),
                (PARAM_SUSTAIN, F(0.15)),
                (PARAM_RELEASE, F(0.20)),
                (PARAM_GAIN, F(0.35)),
            ],
        },
        InstrumentDef {
            id: NODE_KEYS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(NODE_TINE_PIANO)),
                (PARAM_CUTOFF, F(1800.0)),
                (PARAM_ATTACK, F(0.008)),
                (PARAM_DECAY, F(0.65)),
                (PARAM_SUSTAIN, F(0.15)),
                (PARAM_RELEASE, F(0.25)),
                (PARAM_GAIN, F(0.32)),
            ],
        },
        InstrumentDef {
            id: NODE_GUITAR,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(NODE_GUITAR)),
                (PARAM_CUTOFF, F(1400.0)),
                (PARAM_ATTACK, F(0.010)),
                (PARAM_DECAY, F(0.35)),
                (PARAM_SUSTAIN, F(0.10)),
                (PARAM_RELEASE, F(0.15)),
                (PARAM_GAIN, F(0.30)),
            ],
        },
        InstrumentDef {
            id: NODE_VIBES,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(NODE_VIBES)),
                (PARAM_CUTOFF, F(1800.0)),
                (PARAM_ATTACK, F(0.004)),
                (PARAM_DECAY, F(0.70)),
                (PARAM_SUSTAIN, F(0.10)),
                (PARAM_RELEASE, F(0.25)),
                (PARAM_GAIN, F(0.28)),
            ],
        },
        InstrumentDef {
            id: NODE_HORNS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(4)),
                (PARAM_WAVEFORM, S(NODE_HORNS)),
                (PARAM_CUTOFF, F(1200.0)),
                (PARAM_ATTACK, F(0.030)),
                (PARAM_DECAY, F(0.35)),
                (PARAM_SUSTAIN, F(0.20)),
                (PARAM_RELEASE, F(0.20)),
                (PARAM_GAIN, F(0.25)),
            ],
        },
        InstrumentDef {
            id: NODE_STRINGS,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(NODE_STRINGS)),
                (PARAM_CUTOFF, F(1500.0)),
                (PARAM_ATTACK, F(0.15)),
                (PARAM_DECAY, F(0.80)),
                (PARAM_SUSTAIN, F(0.40)),
                (PARAM_RELEASE, F(0.35)),
                (PARAM_GAIN, F(0.25)),
            ],
        },
        InstrumentDef {
            id: NODE_PAD,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(6)),
                (PARAM_WAVEFORM, S(NODE_STRINGS)),
                (PARAM_CUTOFF, F(1200.0)),
                (PARAM_ATTACK, F(0.20)),
                (PARAM_RELEASE, F(0.60)),
                (PARAM_GAIN, F(0.22)),
            ],
        },
    ],
};

pub(crate) mod presets;
pub use self::presets::{
    INSTRUMENT_ROUTING, KIT_ALIASES, MASTER_TONAL_NEUTRAL_PARAMS, RAW_COMP_MAKEUP_DB,
    RAW_COMP_RATIO, RAW_EQ_GAIN_DB, RAW_LIMITER_CEILING_DBTP, SendBusSpec, apply_instruments,
    apply_kit_preset, apply_send_effects, build_send_params, ensure_connection, ensure_master_bus,
    load_default_toolkit, lookup_preset, neutralize_master_tonal,
};

#[cfg(test)]
mod tests;
