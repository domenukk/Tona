//! Default studio toolkit definition, genre kit lookup, and master bus helpers.

use super::{
    AudioConnection, AudioNodeConfig, CYBER_PRESET, DNB_PRESET, F, HOUSE_PRESET, HashMap, I,
    InstrumentDef, JAZZ_PRESET, KitPreset, MODULE_DELAY, MODULE_DISTORTION, MODULE_DRUM_MACHINE,
    MODULE_MASTER_BUS, MODULE_POLY_SYNTH, MODULE_REVERB, NODE_ACID, NODE_ARP, NODE_BASS,
    NODE_BRASS, NODE_CLAP, NODE_DIST, NODE_ECHO, NODE_GUITAR, NODE_HATS, NODE_HATS_O, NODE_HORNS,
    NODE_KEYS, NODE_KICK, NODE_LEAD, NODE_MASTER, NODE_PAD, NODE_PERC, NODE_PIANO, NODE_PLUCK,
    NODE_REESE, NODE_SAX, NODE_SNARE, NODE_SPACE, NODE_STRINGS, NODE_SUB, NODE_TINE_PIANO,
    NODE_UPRIGHT, NODE_VIBES, PARAM_ATTACK, PARAM_BRIGHTNESS, PARAM_CUTOFF, PARAM_DECAY,
    PARAM_DRIVE, PARAM_FEEDBACK, PARAM_GAIN, PARAM_LIMITER, PARAM_MIX, PARAM_PUNCH, PARAM_RELEASE,
    PARAM_RESONANCE, PARAM_SNAP, PARAM_SUSTAIN, PARAM_TIME, PARAM_TYPE, PARAM_TYPE_HAT_CLOSED,
    PARAM_TYPE_HAT_OPEN, PARAM_TYPE_RIDE, PARAM_VOICES, PARAM_VOLUME, PARAM_WAVEFORM, S,
    SYNTHWAVE_PRESET, SendEffects, String, TECHNO_PRESET, TRAP_PRESET, ToString, Vec, WAVE_SAW,
    WAVE_SINE, WAVE_TRIANGLE,
};

pub const DEFAULT_PRESET: KitPreset = KitPreset {
    sends: SendEffects {
        // Single canonical in-range reverb decay (0..0.999); see TECHNO_PRESET.
        space: &[(PARAM_DECAY, 0.85), (PARAM_MIX, 0.32)],
        echo: &[
            (PARAM_TIME, 0.1875),
            (PARAM_FEEDBACK, 0.45),
            (PARAM_MIX, 0.28),
        ],
        dist: &[(PARAM_DRIVE, 0.40), (PARAM_MIX, 0.50)],
    },
    instruments: &[
        InstrumentDef {
            id: NODE_KICK,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_KICK)),
                (PARAM_PUNCH, F(0.95)),
                (PARAM_DECAY, F(380.0)),
            ],
        },
        InstrumentDef {
            id: NODE_SNARE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(NODE_SNARE)),
                (PARAM_SNAP, F(0.90)),
                (PARAM_DECAY, F(240.0)),
            ],
        },
        InstrumentDef {
            id: NODE_CLAP,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_CLAP)), (PARAM_DECAY, F(180.0))],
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
        super::VOICE_HAT_C_BRIGHT,
        super::VOICE_HAT_O_STD,
        InstrumentDef {
            id: PARAM_TYPE_RIDE,
            module_type: MODULE_DRUM_MACHINE,
            params: &[
                (PARAM_TYPE, S(PARAM_TYPE_RIDE)),
                (PARAM_BRIGHTNESS, F(8800.0)),
                (PARAM_DECAY, F(650.0)),
            ],
        },
        super::VOICE_CRASH_STD,
        super::VOICE_TOM_LO_STD,
        super::VOICE_TOM_HI_STD,
        InstrumentDef {
            id: NODE_PERC,
            module_type: MODULE_DRUM_MACHINE,
            params: &[(PARAM_TYPE, S(NODE_PERC)), (PARAM_DECAY, F(120.0))],
        },
        InstrumentDef {
            id: "brk",
            module_type: "Sampler",
            params: &[("slice_count", I(8))],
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
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SINE)),
                (PARAM_CUTOFF, F(150.0)),
                (PARAM_GAIN, F(0.90)),
            ],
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
            id: NODE_ACID,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_WAVEFORM, S(WAVE_SAW)),
                (PARAM_CUTOFF, F(2400.0)),
                (PARAM_RESONANCE, F(0.90)),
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
            id: NODE_SAX,
            module_type: MODULE_POLY_SYNTH,
            params: &[
                (PARAM_VOICES, I(2)),
                (PARAM_WAVEFORM, S(NODE_SAX)),
                (PARAM_CUTOFF, F(1100.0)),
                (PARAM_ATTACK, F(0.035)),
                (PARAM_DECAY, F(0.40)),
                (PARAM_SUSTAIN, F(0.25)),
                (PARAM_RELEASE, F(0.20)),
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

// ---------------------------------------------------------------------------
// Kit name → preset lookup
// ---------------------------------------------------------------------------

/// Kit name aliases mapped to their preset data.
pub const KIT_ALIASES: &[(&[&str], &KitPreset)] = &[
    (
        &[
            "techno",
            "club_techno",
            "warehouse",
            "peak_time",
            "punchy_dance",
            "berghain",
        ],
        &TECHNO_PRESET,
    ),
    (
        &["trap", "sub_trap", "hiphop_trap", "sub_boom"],
        &TRAP_PRESET,
    ),
    (&["cyber_electro", "cyber", "electro"], &CYBER_PRESET),
    (&["house", "deep_house"], &HOUSE_PRESET),
    (&["dnb", "jungle", "drum_and_bass"], &DNB_PRESET),
    (&["synthwave", "retrowave", "80s"], &SYNTHWAVE_PRESET),
    (
        &["jazz", "jazz_quartet", "smooth_jazz", "bop", "cool_jazz"],
        &JAZZ_PRESET,
    ),
];

#[must_use]
pub fn lookup_preset(name: &str) -> &'static KitPreset {
    for &(aliases, preset) in KIT_ALIASES {
        if aliases.contains(&name) {
            return preset;
        }
    }
    &DEFAULT_PRESET
}

// ---------------------------------------------------------------------------
// Standard routing table: instrument → send bus
// ---------------------------------------------------------------------------

/// Each instrument routes to a specific send bus (space, echo, dist, or master).
pub const INSTRUMENT_ROUTING: &[(&str, &str)] = &[
    (NODE_KICK, NODE_MASTER),
    (NODE_SNARE, NODE_SPACE),
    (NODE_CLAP, NODE_MASTER),
    ("hat_c", NODE_MASTER),
    ("hat_o", NODE_ECHO),
    (NODE_HATS, NODE_MASTER),
    (NODE_HATS_O, NODE_ECHO),
    (PARAM_TYPE_RIDE, NODE_SPACE),
    ("crash", NODE_SPACE),
    ("tom_lo", NODE_MASTER),
    ("tom_hi", NODE_MASTER),
    (NODE_PERC, NODE_ECHO),
    ("brk", NODE_MASTER),
    (NODE_SUB, NODE_MASTER),
    (NODE_UPRIGHT, NODE_MASTER),
    (NODE_BASS, NODE_MASTER),
    (NODE_PIANO, NODE_SPACE),
    (NODE_GUITAR, NODE_SPACE),
    (NODE_VIBES, NODE_ECHO),
    (NODE_SAX, NODE_SPACE),
    (NODE_HORNS, NODE_SPACE),
    (NODE_STRINGS, NODE_SPACE),
    (NODE_ACID, NODE_DIST),
    (NODE_LEAD, NODE_ECHO),
    (NODE_PAD, NODE_SPACE),
    (NODE_PLUCK, NODE_ECHO),
    (NODE_KEYS, NODE_SPACE),
    (NODE_BRASS, NODE_SPACE),
    (NODE_REESE, NODE_DIST),
    (NODE_ARP, NODE_MASTER),
];

// ---------------------------------------------------------------------------
// Public API (signatures unchanged)
// ---------------------------------------------------------------------------

/// Pre-loads the standard, master-grade production toolkit with instruments and send effects.
pub fn load_default_toolkit(
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
) {
    apply_kit_preset("default", nodes, connections);
}

/// Applies a genre-specific producer kit preset, setting up sound design, saturation,
/// send effects, and routing bus connections.
pub fn apply_kit_preset(
    kit_name: &str,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
) {
    let clean = kit_name
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();

    // 1. Ensure master bus exists
    ensure_master_bus(nodes);

    // 2. Resolve preset and apply
    let preset = lookup_preset(&clean);
    apply_send_effects(&preset.sends, nodes);
    apply_instruments(preset.instruments, nodes);

    // 3. Setup linear bus routing connections
    ensure_connection(NODE_SPACE, NODE_MASTER, connections);
    ensure_connection(NODE_ECHO, NODE_SPACE, connections);
    ensure_connection(NODE_DIST, NODE_MASTER, connections);

    // 4. Route instruments that exist in the node graph
    for &(src, dst) in INSTRUMENT_ROUTING {
        if nodes.contains_key(src) {
            ensure_connection(src, dst, connections);
        }
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

pub fn ensure_master_bus(nodes: &mut HashMap<String, AudioNodeConfig>) {
    if !nodes.contains_key(NODE_MASTER) {
        let mut params = HashMap::new();
        params.insert(PARAM_VOLUME.to_string(), serde_json::json!(0.92));
        params.insert(PARAM_LIMITER.to_string(), serde_json::json!(true));
        nodes.insert(
            NODE_MASTER.to_string(),
            AudioNodeConfig {
                id: NODE_MASTER.to_string(),
                module_type: MODULE_MASTER_BUS.to_string(),
                params,
            },
        );
    }
}

// --- `mastering: raw` / `automix: off` neutralization params ---
//
// These are the `MasterBus` parameter keys (with the engine's `eq_`/`comp_`/`limiter_`/
// `balance_`/`exciter_`/`mono_`/`loudness_` prefixes; see
// `audio_engine/src/modules/master_bus.rs::set_parameter`) and the values that make each
// coloring or ADAPTIVE mastering stage transparent: the tonal EQ, the glue compressor, the
// tonal limiter, the spectral auto-EQ balancer, the harmonic exciter, the sub-bass mono
// maker and the slow loudness-target auto-makeup (which would otherwise pump quiet intros
// and breakdowns up by as much as +30 dB and flatten the arrangement's dynamics). They are
// applied as node params (never by removing graph nodes), so the `MasterBusNode`'s embedded
// DC-blocker and the FINAL true-peak safety maximizer — which are not disabled by any of
// these keys — stay live in the single compiled graph. That is what keeps `mastering: raw` /
// `automix: off` behaving identically live and offline (R4 live == render): the opt-out is
// realised in the graph build, not as a CLI post-pass.
//
// DESIGN DECISION (DC-block / true-peak safety under raw): DC-offset removal and the final
// true-peak brickwall are signal HYGIENE/SAFETY, not mastering. Leaving DC in or letting
// peaks pass > 0 dBFS would be a footgun (asymmetric clipping, wasted headroom, speaker/DAC
// damage), not "honest raw", so both are KEPT active under `mastering: raw` (and
// `automix: off`). Everything that colors or re-levels the mix is neutralized.
//
/// Neutral EQ shelf/peak gain (dB) — flat response.
pub const RAW_EQ_GAIN_DB: f64 = 0.0;
/// Neutral compressor ratio — 1:1 (no gain reduction).
pub const RAW_COMP_RATIO: f64 = 1.0;
/// Neutral compressor makeup gain (dB) — no loudness push.
pub const RAW_COMP_MAKEUP_DB: f64 = 0.0;
/// Neutral tonal-limiter ceiling (`0.0` dBTP) so the tonal limiter does not color the signal.
///
/// The separate final true-peak maximizer (fixed `-1.5` dBTP, not settable here)
/// still guarantees the safety ceiling.
pub const RAW_LIMITER_CEILING_DBTP: f64 = 0.0;
/// Value of a `MasterBus` `*_off` bypass switch that disables its stage (any non-zero value).
pub const RAW_STAGE_BYPASSED: f64 = 1.0;

/// The (`MasterBus` param key, neutral value) pairs that make the mastering chain transparent
/// while preserving DC-safety + the final true-peak clamp.
pub const MASTER_TONAL_NEUTRAL_PARAMS: &[(&str, f64)] = &[
    ("eq_low_gain", RAW_EQ_GAIN_DB),
    ("eq_peak1_gain", RAW_EQ_GAIN_DB),
    ("eq_peak2_gain", RAW_EQ_GAIN_DB),
    ("eq_high_gain", RAW_EQ_GAIN_DB),
    ("comp_ratio", RAW_COMP_RATIO),
    ("comp_makeup", RAW_COMP_MAKEUP_DB),
    ("limiter_ceiling", RAW_LIMITER_CEILING_DBTP),
    ("balance_off", RAW_STAGE_BYPASSED),
    ("exciter_off", RAW_STAGE_BYPASSED),
    ("mono_off", RAW_STAGE_BYPASSED),
    ("loudness_off", RAW_STAGE_BYPASSED),
];

/// Neutralize the mastering on the `master` `MasterBus`.
///
/// Disables EQ / compressor / tonal limiter / spectral balancer / exciter /
/// mono maker / loudness auto-makeup on the `MasterBus`, realizing the
/// `mastering: raw` and `automix: off` opt-outs.
///
/// A bare `MasterBus` master node is created when none was declared, so the neutral params
/// always reach the terminal bus (otherwise the bridge would provision a fully-mastered
/// default terminal sink for `out`).
///
/// PRECEDENCE (M4 ruling): an explicit user `master = MasterBus(...)` param WINS over
/// the opt-out. Only params the user did NOT set are neutralized (the same user-set guard
/// pattern used for role-default gain): `entry(..).or_insert(..)` leaves any user value
/// intact. The default zero-config mastering values (spectrally flat `0 dB` EQ, `120 Hz`
/// sub-mono, `1.5:1` glue, `-1.2 dBTP` ceiling, exciter/balancer/loudness off) live in
/// `MasterBusNode::default()` rather than the node config, so absence of a key here means
/// the user did not override it and it is safe to neutralize.
///
/// DC-blocking and the final true-peak safety maximizer are intentionally left untouched —
/// no neutral param disables them (see the DESIGN DECISION note above).
pub fn neutralize_master_tonal(nodes: &mut HashMap<String, AudioNodeConfig>) {
    let master = nodes
        .entry(NODE_MASTER.to_string())
        .or_insert_with(|| AudioNodeConfig {
            id: NODE_MASTER.to_string(),
            module_type: MODULE_MASTER_BUS.to_string(),
            params: HashMap::new(),
        });
    for &(key, neutral) in MASTER_TONAL_NEUTRAL_PARAMS {
        master
            .params
            .entry(key.to_string())
            .or_insert_with(|| serde_json::json!(neutral));
    }
}

/// Builds a `HashMap` of params from `(&str, f64)` tuples, converting values to JSON.
#[must_use]
pub fn build_send_params(entries: &[(&str, f64)]) -> HashMap<String, serde_json::Value> {
    let mut map = HashMap::with_capacity(entries.len());
    for &(key, val) in entries {
        map.insert(key.to_string(), serde_json::Value::from(val));
    }
    map
}

/// A send-bus specification: (node id, module type, default parameter list).
pub type SendBusSpec<'a> = (&'a str, &'a str, &'a [(&'a str, f64)]);

pub fn apply_send_effects(sends: &SendEffects, nodes: &mut HashMap<String, AudioNodeConfig>) {
    let buses: &[SendBusSpec] = &[
        (NODE_SPACE, MODULE_REVERB, sends.space),
        (NODE_ECHO, MODULE_DELAY, sends.echo),
        (NODE_DIST, MODULE_DISTORTION, sends.dist),
    ];
    for &(id, module, params) in buses {
        nodes.insert(
            id.to_string(),
            AudioNodeConfig {
                id: id.to_string(),
                module_type: module.to_string(),
                params: build_send_params(params),
            },
        );
    }
}

pub fn apply_instruments(
    instruments: &[InstrumentDef],
    nodes: &mut HashMap<String, AudioNodeConfig>,
) {
    for inst in instruments {
        let mut map = HashMap::with_capacity(inst.params.len());
        for &(key, val) in inst.params {
            map.insert(key.to_string(), serde_json::Value::from(val));
        }
        nodes.insert(
            inst.id.to_string(),
            AudioNodeConfig {
                id: inst.id.to_string(),
                module_type: inst.module_type.to_string(),
                params: map,
            },
        );
    }
}

#[inline]
pub fn ensure_connection(src: &str, dst: &str, connections: &mut Vec<AudioConnection>) {
    if !connections
        .iter()
        .any(|c| c.source_id == src && c.target_id == dst)
    {
        connections.push(AudioConnection {
            source_id: src.to_string(),
            source_port: None,
            target_id: dst.to_string(),
            is_modulation: false,
            target_param: None,
            mod_amount: None,
            mod_offset: None,
            mod_via: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_default_toolkit_and_genre_kit_presets() {
        let mut nodes = HashMap::new();
        let mut conns = Vec::new();
        load_default_toolkit(&mut nodes, &mut conns);
        assert!(nodes.contains_key(NODE_KICK));
        assert!(nodes.contains_key(NODE_MASTER));

        apply_kit_preset("#punchy_dance", &mut nodes, &mut conns);
        assert!(nodes.contains_key(NODE_ACID));
    }
}
