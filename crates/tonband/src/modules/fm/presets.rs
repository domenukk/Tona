//! Canonical, brand-free factory preset bank for [`super::FmSynthNode`].
//!
//! Provides strongly-typed, categorized 4-operator FM presets inspired by classic
//! hardware frequency-modulation synthesis (tine electric pianos, glassy bells,
//! solid and slap basses, crystalline plucks, chord and brass stabs, lush evolving
//! pads, and expressive melodic leads). Shared as a single source of truth across
//! `TonaRack` and Tondaw.

use alloc::{format, string::String};

use super::{FmAlgorithm, FmLfoDest, FmLfoShape, FmSynthNode};

/// Number of `(param_name, value)` entries emitted by [`FmFactoryPreset::parameter_values`].
pub const FM_PRESET_PARAM_COUNT: usize = 60;

/// Musical category for [`FmFactoryPreset`] browsing and filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FmPresetCategory {
    /// Lush sustained harmonic and evolving atmospheric textures.
    Pad = 0,
    /// Short, crisp percussive melodic attacks.
    Pluck = 1,
    /// Punchy polyphonic chord hits and bright brass stabs.
    Stab = 2,
    /// Solo melodic leads and expressive lyrical voices.
    Melody = 3,
    /// Classic electric tine pianos and shimmering keyboard voices.
    Keys = 4,
    /// Solid, slap, and hollow low-end FM bass patches.
    Bass = 5,
    /// Tubular chimes, glassy bells, and resonant mallets.
    Bell = 6,
    /// Warm ensemble horn sections and sweeping brass voices.
    Brass = 7,
}

impl FmPresetCategory {
    /// All FM preset categories in canonical display order.
    pub const ALL: [Self; 8] = [
        Self::Pad,
        Self::Pluck,
        Self::Stab,
        Self::Melody,
        Self::Keys,
        Self::Bass,
        Self::Bell,
        Self::Brass,
    ];

    /// Short human-readable category label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pad => "Pad",
            Self::Pluck => "Pluck",
            Self::Stab => "Stab",
            Self::Melody => "Melody",
            Self::Keys => "Keys",
            Self::Bass => "Bass",
            Self::Bell => "Bell",
            Self::Brass => "Brass",
        }
    }
}

/// Operator configuration inside an [`FmFactoryPreset`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmOperatorPreset {
    /// Frequency ratio relative to note fundamental (`0.0..=32.0`).
    pub ratio: f32,
    /// Output level (`0.0..=1.0`).
    pub level: f32,
    /// Envelope attack time in seconds.
    pub attack: f32,
    /// Envelope decay time in seconds.
    pub decay: f32,
    /// Envelope sustain level (`0.0..=1.0`).
    pub sustain: f32,
    /// Envelope release time in seconds.
    pub release: f32,
}

impl FmOperatorPreset {
    /// Constructs a compact operator preset descriptor.
    #[must_use]
    pub const fn new(
        ratio: f32,
        level: f32,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
    ) -> Self {
        Self {
            ratio,
            level,
            attack,
            decay,
            sustain,
            release,
        }
    }
}

/// Complete, brand-free 4-operator FM synthesis factory preset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmFactoryPreset {
    /// Stable `snake_case` identifier.
    pub id: &'static str,
    /// Human-readable brand-free display name.
    pub name: &'static str,
    /// Musical preset category.
    pub category: FmPresetCategory,
    /// Concise musical description.
    pub description: &'static str,
    /// 4-operator routing algorithm.
    pub algo: FmAlgorithm,
    /// Per-operator ratio, level, and ADSR settings (`[op1, op2, op3, op4]`).
    pub ops: [FmOperatorPreset; 4],
    /// Global FM phase modulation depth (`0.0..=10.0`).
    pub fm_depth: f32,
    /// Operator 4 self-feedback amount (`0.0..=10.0`).
    pub feedback: f32,
    /// Master SVF cutoff in Hz.
    pub cutoff: f32,
    /// Master SVF resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Output gain multiplier.
    pub gain: f32,
    /// Global LFO rate in Hz.
    pub lfo_rate: f32,
    /// Global LFO depth (`0.0..=1.0`).
    pub lfo_depth: f32,
    /// Global LFO waveform.
    pub lfo_shape: FmLfoShape,
    /// Global LFO destination.
    pub lfo_dest: FmLfoDest,
    /// Stereo spread amount (`0.0..=1.0`).
    pub stereo_spread: f32,
    /// Portamento glide time in seconds.
    pub glide: f32,
    /// Modulator envelope scaling (`0.0..=1.0`).
    pub mod_env_amount: f32,
    /// Carrier mix weights (`[c1, c2, c3, c4]`, `0.0..=1.0`).
    pub carriers: [f32; 4],
}

impl FmFactoryPreset {
    /// Looks up a factory preset by stable `id` or case-insensitive display `name`.
    #[must_use]
    pub fn find(key: &str) -> Option<&'static Self> {
        let trimmed = key.trim();
        FM_FACTORY_PRESETS
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(trimmed) || p.name.eq_ignore_ascii_case(trimmed))
    }

    /// Returns the complete deterministic `(param_name, value)` list covering all 4 operators,
    /// routing algorithm, carrier weights, modulation matrix reset, LFO, filter, and performance
    /// controls so loading any preset cleanly resets prior state.
    #[must_use]
    pub const fn parameter_values(&self) -> [(&'static str, f32); FM_PRESET_PARAM_COUNT] {
        let [o1, o2, o3, o4] = self.ops;
        let [c1, c2, c3, c4] = self.carriers;
        [
            ("algo", self.algo as u8 as f32),
            ("fm_depth", self.fm_depth),
            ("feedback", self.feedback),
            ("cutoff", self.cutoff),
            ("resonance", self.resonance),
            ("gain", self.gain),
            ("stereo_spread", self.stereo_spread),
            ("glide", self.glide),
            ("pitch", 0.0),
            ("cross_mod_depth", 0.0),
            ("mod_env_amount", self.mod_env_amount),
            ("lfo_rate", self.lfo_rate),
            ("lfo_depth", self.lfo_depth),
            ("lfo_shape", self.lfo_shape as u8 as f32),
            ("lfo_dest", self.lfo_dest as u8 as f32),
            ("lfo_sync", 0.0),
            ("carrier_1", c1),
            ("carrier_2", c2),
            ("carrier_3", c3),
            ("carrier_4", c4),
            ("op1_ratio", o1.ratio),
            ("op1_level", o1.level),
            ("op1_attack", o1.attack),
            ("op1_decay", o1.decay),
            ("op1_sustain", o1.sustain),
            ("op1_release", o1.release),
            ("op2_ratio", o2.ratio),
            ("op2_level", o2.level),
            ("op2_attack", o2.attack),
            ("op2_decay", o2.decay),
            ("op2_sustain", o2.sustain),
            ("op2_release", o2.release),
            ("op3_ratio", o3.ratio),
            ("op3_level", o3.level),
            ("op3_attack", o3.attack),
            ("op3_decay", o3.decay),
            ("op3_sustain", o3.sustain),
            ("op3_release", o3.release),
            ("op4_ratio", o4.ratio),
            ("op4_level", o4.level),
            ("op4_attack", o4.attack),
            ("op4_decay", o4.decay),
            ("op4_sustain", o4.sustain),
            ("op4_release", o4.release),
            ("m0_0", 0.0),
            ("m0_1", 0.0),
            ("m0_2", 0.0),
            ("m0_3", 0.0),
            ("m1_0", 0.0),
            ("m1_1", 0.0),
            ("m1_2", 0.0),
            ("m1_3", 0.0),
            ("m2_0", 0.0),
            ("m2_1", 0.0),
            ("m2_2", 0.0),
            ("m2_3", 0.0),
            ("m3_0", 0.0),
            ("m3_1", 0.0),
            ("m3_2", 0.0),
            ("m3_3", 0.0),
        ]
    }

    /// Applies this preset directly to an [`FmSynthNode`] instance.
    pub fn apply_to_node(&self, node: &mut FmSynthNode) {
        use crate::graph::{DataValue, GraphNode};
        for (name, value) in self.parameter_values() {
            node.set_parameter(name, DataValue::Control(value));
        }
    }

    /// Formats a clean, canonical `TonaLang` `Fm(...)` argument string for Tondaw presets.
    #[must_use]
    pub fn to_tonalang_args(&self) -> String {
        const TONALANG_ARGS_CAPACITY: usize = 512;
        const MIN_EMITTED_GLIDE_SECS: f32 = 0.0005;
        const MIN_EMITTED_LFO_DEPTH: f32 = 0.001;
        const OP_PREFIXES: [&str; 4] = ["op1_", "op2_", "op3_", "op4_"];

        let [o1, o2, o3, o4] = self.ops;
        let algo_tag = match self.algo {
            FmAlgorithm::Cascade => "#cascade",
            FmAlgorithm::Bell => "#bell",
            FmAlgorithm::Split => "#split",
            FmAlgorithm::DualPair => "#dual_pair",
            FmAlgorithm::StackPlusSub => "#stack_plus_sub",
            FmAlgorithm::PairPlusTwo => "#pair_plus_two",
            FmAlgorithm::Additive => "#additive",
            FmAlgorithm::Fanout => "#fanout",
        };
        let mut out = String::with_capacity(TONALANG_ARGS_CAPACITY);
        out.push_str("algo: ");
        out.push_str(algo_tag);
        append_param(&mut out, "", "fm_depth", self.fm_depth, "");
        append_param(&mut out, "", "feedback", self.feedback, "");
        append_param(&mut out, "", "cutoff", self.cutoff, "hz");
        append_param(&mut out, "", "res", self.resonance, "");
        append_param(&mut out, "", "gain", self.gain, "");
        append_param(&mut out, "", "spread", self.stereo_spread, "");
        if self.glide > MIN_EMITTED_GLIDE_SECS {
            append_param(&mut out, "", "glide", self.glide, "s");
        }
        if self.lfo_depth > MIN_EMITTED_LFO_DEPTH {
            append_param(&mut out, "", "lfo_rate", self.lfo_rate, "hz");
            append_param(&mut out, "", "lfo_depth", self.lfo_depth, "");
        }
        for (prefix, op) in OP_PREFIXES.into_iter().zip([o1, o2, o3, o4]) {
            append_param(&mut out, prefix, "ratio", op.ratio, "");
            append_param(&mut out, prefix, "level", op.level, "");
            append_param(&mut out, prefix, "attack", op.attack, "s");
            append_param(&mut out, prefix, "decay", op.decay, "s");
            append_param(&mut out, prefix, "sustain", op.sustain, "");
            append_param(&mut out, prefix, "release", op.release, "s");
        }
        out
    }
}

fn append_param(out: &mut String, prefix: &str, name: &str, value: f32, suffix: &str) {
    out.push_str(", ");
    out.push_str(prefix);
    out.push_str(name);
    out.push_str(": ");
    out.push_str(&fmt_num(value));
    out.push_str(suffix);
}

fn fmt_num(v: f32) -> String {
    let rounded = libm::roundf(v * 1000.0) / 1000.0;
    let s = format!("{rounded:.3}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        String::from("0")
    } else {
        String::from(trimmed)
    }
}

/// Curated 20-patch brand-free classic 4-operator FM factory preset library.
pub const FM_FACTORY_PRESETS: &[FmFactoryPreset] = &[
    // --- KEYS (classic dual-pair & glass tine electric pianos) ---
    FmFactoryPreset {
        id: "glass_tine_keys",
        name: "Glass Tine Keys",
        category: FmPresetCategory::Keys,
        description: "Silky electric tine piano with sparkling harmonic bell attack",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.88, 0.004, 1.45, 0.22, 0.48),
            FmOperatorPreset::new(1.0, 0.34, 0.002, 0.65, 0.06, 0.25),
            FmOperatorPreset::new(1.0, 0.42, 0.002, 0.55, 0.0, 0.22),
            FmOperatorPreset::new(14.0, 0.22, 0.001, 0.14, 0.0, 0.08),
        ],
        fm_depth: 0.72,
        feedback: 0.25,
        cutoff: 12_500.0,
        resonance: 0.05,
        gain: 0.90,
        lfo_rate: 4.2,
        lfo_depth: 0.04,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.38,
        glide: 0.0,
        mod_env_amount: 0.35,
        carriers: [1.0, 0.0, 0.55, 0.0],
    },
    FmFactoryPreset {
        id: "warm_ballad_ep",
        name: "Warm Ballad EP",
        category: FmPresetCategory::Keys,
        description: "Velvety mellow electric keys with rounded woody overtones",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.92, 0.008, 1.80, 0.30, 0.65),
            FmOperatorPreset::new(2.0, 0.22, 0.006, 0.80, 0.05, 0.30),
            FmOperatorPreset::new(1.0, 0.38, 0.010, 1.10, 0.15, 0.50),
            FmOperatorPreset::new(3.0, 0.14, 0.003, 0.28, 0.0, 0.15),
        ],
        fm_depth: 0.48,
        feedback: 0.12,
        cutoff: 6_800.0,
        resonance: 0.06,
        gain: 0.92,
        lfo_rate: 3.6,
        lfo_depth: 0.08,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Amp,
        stereo_spread: 0.45,
        glide: 0.0,
        mod_env_amount: 0.20,
        carriers: [1.0, 0.0, 0.50, 0.0],
    },
    FmFactoryPreset {
        id: "crystal_clav",
        name: "Crystal Clav",
        category: FmPresetCategory::Keys,
        description: "Crisp rhythmic keyboard with funky bright upper partials",
        algo: FmAlgorithm::StackPlusSub,
        ops: [
            FmOperatorPreset::new(1.0, 0.72, 0.002, 0.55, 0.18, 0.12),
            FmOperatorPreset::new(2.0, 0.78, 0.002, 0.42, 0.12, 0.10),
            FmOperatorPreset::new(3.0, 0.58, 0.001, 0.24, 0.08, 0.08),
            FmOperatorPreset::new(6.0, 0.36, 0.001, 0.12, 0.0, 0.06),
        ],
        fm_depth: 0.95,
        feedback: 0.55,
        cutoff: 9_800.0,
        resonance: 0.14,
        gain: 0.85,
        lfo_rate: 5.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.22,
        glide: 0.0,
        mod_env_amount: 0.45,
        carriers: [0.85, 0.85, 0.0, 0.0],
    },
    // --- PAD (lush atmospheric & evolving FM pads) ---
    FmFactoryPreset {
        id: "shimmer_glass_pad",
        name: "Shimmer Glass Pad",
        category: FmPresetCategory::Pad,
        description: "Airy crystalline harmonic pad with gentle stereo drift",
        algo: FmAlgorithm::Fanout,
        ops: [
            FmOperatorPreset::new(1.0, 0.78, 0.55, 1.40, 0.78, 1.85),
            FmOperatorPreset::new(2.0, 0.50, 0.72, 1.60, 0.62, 2.10),
            FmOperatorPreset::new(3.0, 0.28, 0.90, 1.80, 0.45, 2.30),
            FmOperatorPreset::new(1.0, 0.28, 0.65, 2.20, 0.42, 1.90),
        ],
        fm_depth: 0.52,
        feedback: 0.22,
        cutoff: 7_400.0,
        resonance: 0.10,
        gain: 0.78,
        lfo_rate: 0.42,
        lfo_depth: 0.14,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Filter,
        stereo_spread: 0.72,
        glide: 0.0,
        mod_env_amount: 0.18,
        carriers: [1.0, 0.68, 0.42, 0.0],
    },
    FmFactoryPreset {
        id: "warm_fifth_horizon",
        name: "Warm Fifth Horizon",
        category: FmPresetCategory::Pad,
        description: "Lush wide pad layered with a soft fifth harmonic bloom",
        algo: FmAlgorithm::PairPlusTwo,
        ops: [
            FmOperatorPreset::new(1.0, 0.84, 0.48, 1.20, 0.82, 1.75),
            FmOperatorPreset::new(1.5, 0.46, 0.68, 1.50, 0.64, 1.95),
            FmOperatorPreset::new(2.0, 0.48, 0.60, 1.40, 0.58, 1.80),
            FmOperatorPreset::new(1.0, 0.26, 0.80, 1.80, 0.40, 1.60),
        ],
        fm_depth: 0.44,
        feedback: 0.18,
        cutoff: 5_200.0,
        resonance: 0.08,
        gain: 0.80,
        lfo_rate: 0.32,
        lfo_depth: 0.10,
        lfo_shape: FmLfoShape::Triangle,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.78,
        glide: 0.0,
        mod_env_amount: 0.15,
        carriers: [1.0, 0.62, 0.58, 0.0],
    },
    FmFactoryPreset {
        id: "velvet_choir_pad",
        name: "Velvet Choir Pad",
        category: FmPresetCategory::Pad,
        description: "Breathy resonant vocal-like swell with slow filter motion",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.82, 0.62, 1.10, 0.80, 1.60),
            FmOperatorPreset::new(2.0, 0.34, 0.50, 1.30, 0.52, 1.40),
            FmOperatorPreset::new(2.0, 0.56, 0.78, 1.40, 0.68, 1.85),
            FmOperatorPreset::new(3.0, 0.24, 0.92, 1.60, 0.42, 1.55),
        ],
        fm_depth: 0.56,
        feedback: 0.38,
        cutoff: 4_400.0,
        resonance: 0.22,
        gain: 0.82,
        lfo_rate: 0.65,
        lfo_depth: 0.18,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Filter,
        stereo_spread: 0.68,
        glide: 0.0,
        mod_env_amount: 0.25,
        carriers: [1.0, 0.0, 0.72, 0.0],
    },
    // --- PLUCK (percussive melodic plucks & mallets) ---
    FmFactoryPreset {
        id: "ice_crystal_pluck",
        name: "Ice Crystal Pluck",
        category: FmPresetCategory::Pluck,
        description: "Crisp glittering harmonic pluck with fast metallic snap",
        algo: FmAlgorithm::Split,
        ops: [
            FmOperatorPreset::new(1.0, 0.90, 0.002, 0.38, 0.0, 0.24),
            FmOperatorPreset::new(2.0, 0.56, 0.001, 0.16, 0.0, 0.12),
            FmOperatorPreset::new(4.0, 0.44, 0.001, 0.10, 0.0, 0.09),
            FmOperatorPreset::new(7.0, 0.28, 0.001, 0.06, 0.0, 0.05),
        ],
        fm_depth: 0.92,
        feedback: 0.20,
        cutoff: 13_500.0,
        resonance: 0.08,
        gain: 0.88,
        lfo_rate: 4.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.36,
        glide: 0.0,
        mod_env_amount: 0.55,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "hollow_marimba_pluck",
        name: "Hollow Marimba",
        category: FmPresetCategory::Pluck,
        description: "Warm woody mallet pluck with crisp fourth-harmonic knock",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.94, 0.002, 0.42, 0.0, 0.22),
            FmOperatorPreset::new(4.0, 0.34, 0.001, 0.07, 0.0, 0.05),
            FmOperatorPreset::new(3.0, 0.32, 0.002, 0.18, 0.0, 0.12),
            FmOperatorPreset::new(1.0, 0.16, 0.001, 0.05, 0.0, 0.04),
        ],
        fm_depth: 0.62,
        feedback: 0.10,
        cutoff: 6_200.0,
        resonance: 0.06,
        gain: 0.92,
        lfo_rate: 3.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.28,
        glide: 0.0,
        mod_env_amount: 0.40,
        carriers: [1.0, 0.0, 0.42, 0.0],
    },
    FmFactoryPreset {
        id: "harp_harmonic_pluck",
        name: "Harp Harmonic",
        category: FmPresetCategory::Pluck,
        description: "Delicate plucked string chime for fast arpeggios",
        algo: FmAlgorithm::PairPlusTwo,
        ops: [
            FmOperatorPreset::new(1.0, 0.86, 0.003, 0.68, 0.0, 0.42),
            FmOperatorPreset::new(2.0, 0.42, 0.002, 0.34, 0.0, 0.24),
            FmOperatorPreset::new(1.0, 0.48, 0.002, 0.48, 0.0, 0.30),
            FmOperatorPreset::new(3.0, 0.38, 0.001, 0.12, 0.0, 0.08),
        ],
        fm_depth: 0.58,
        feedback: 0.15,
        cutoff: 11_000.0,
        resonance: 0.04,
        gain: 0.86,
        lfo_rate: 3.2,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.44,
        glide: 0.0,
        mod_env_amount: 0.30,
        carriers: [1.0, 0.48, 0.55, 0.0],
    },
    // --- STAB (punchy chord hits & retro brassy stabs) ---
    FmFactoryPreset {
        id: "late_night_chord_stab",
        name: "Night Chord Stab",
        category: FmPresetCategory::Stab,
        description: "Tight classic house and garage polyphonic FM chord stab",
        algo: FmAlgorithm::StackPlusSub,
        ops: [
            FmOperatorPreset::new(1.0, 0.86, 0.004, 0.34, 0.14, 0.20),
            FmOperatorPreset::new(1.0, 0.82, 0.003, 0.28, 0.10, 0.18),
            FmOperatorPreset::new(2.0, 0.68, 0.002, 0.16, 0.04, 0.12),
            FmOperatorPreset::new(4.0, 0.45, 0.002, 0.09, 0.0, 0.08),
        ],
        fm_depth: 1.35,
        feedback: 0.85,
        cutoff: 8_600.0,
        resonance: 0.18,
        gain: 0.86,
        lfo_rate: 4.5,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.48,
        glide: 0.0,
        mod_env_amount: 0.60,
        carriers: [0.95, 0.90, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "bright_brass_stab",
        name: "Bright Brass Stab",
        category: FmPresetCategory::Stab,
        description: "Snappy retro polysynth horn hit with biting harmonic edge",
        algo: FmAlgorithm::Cascade,
        ops: [
            FmOperatorPreset::new(1.0, 0.92, 0.008, 0.32, 0.24, 0.18),
            FmOperatorPreset::new(1.0, 0.72, 0.006, 0.20, 0.18, 0.14),
            FmOperatorPreset::new(2.0, 0.56, 0.005, 0.15, 0.10, 0.12),
            FmOperatorPreset::new(3.0, 0.48, 0.004, 0.11, 0.06, 0.10),
        ],
        fm_depth: 1.25,
        feedback: 1.20,
        cutoff: 10_200.0,
        resonance: 0.12,
        gain: 0.88,
        lfo_rate: 5.2,
        lfo_depth: 0.03,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.42,
        glide: 0.0,
        mod_env_amount: 0.52,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "metallic_dub_stab",
        name: "Metallic Dub Stab",
        category: FmPresetCategory::Stab,
        description: "Hollow rhythmic fifth-tinted stab built for delay trails",
        algo: FmAlgorithm::Bell,
        ops: [
            FmOperatorPreset::new(1.0, 0.88, 0.004, 0.38, 0.05, 0.26),
            FmOperatorPreset::new(1.5, 0.62, 0.003, 0.22, 0.0, 0.16),
            FmOperatorPreset::new(3.0, 0.42, 0.002, 0.14, 0.0, 0.10),
            FmOperatorPreset::new(5.0, 0.34, 0.002, 0.09, 0.0, 0.08),
        ],
        fm_depth: 1.05,
        feedback: 0.65,
        cutoff: 7_200.0,
        resonance: 0.24,
        gain: 0.85,
        lfo_rate: 3.8,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.55,
        glide: 0.0,
        mod_env_amount: 0.50,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    // --- MELODY (expressive solo leads & lyrical voices) ---
    FmFactoryPreset {
        id: "silky_flute_lead",
        name: "Silky Flute Lead",
        category: FmPresetCategory::Melody,
        description: "Pure airy woodwind melody voice with subtle breath vibrato",
        algo: FmAlgorithm::Cascade,
        ops: [
            FmOperatorPreset::new(1.0, 0.90, 0.045, 0.28, 0.78, 0.24),
            FmOperatorPreset::new(1.0, 0.36, 0.060, 0.35, 0.42, 0.22),
            FmOperatorPreset::new(2.0, 0.16, 0.015, 0.12, 0.08, 0.14),
            FmOperatorPreset::new(3.0, 0.10, 0.008, 0.08, 0.02, 0.10),
        ],
        fm_depth: 0.55,
        feedback: 0.45,
        cutoff: 8_200.0,
        resonance: 0.06,
        gain: 0.90,
        lfo_rate: 5.1,
        lfo_depth: 0.09,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.24,
        glide: 0.035,
        mod_env_amount: 0.22,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "singing_fm_lead",
        name: "Singing FM Lead",
        category: FmPresetCategory::Melody,
        description: "Expressive cutting solo lead with harmonic sustain and glide",
        algo: FmAlgorithm::Split,
        ops: [
            FmOperatorPreset::new(1.0, 0.92, 0.012, 0.25, 0.72, 0.22),
            FmOperatorPreset::new(1.0, 0.58, 0.018, 0.30, 0.54, 0.20),
            FmOperatorPreset::new(2.0, 0.44, 0.010, 0.22, 0.34, 0.18),
            FmOperatorPreset::new(1.0, 0.38, 0.024, 0.40, 0.30, 0.20),
        ],
        fm_depth: 1.15,
        feedback: 1.05,
        cutoff: 11_400.0,
        resonance: 0.16,
        gain: 0.86,
        lfo_rate: 5.6,
        lfo_depth: 0.11,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.30,
        glide: 0.055,
        mod_env_amount: 0.42,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "retro_whistle_melody",
        name: "Retro Hook Lead",
        category: FmPresetCategory::Melody,
        description: "Clean glowing octave-stacked melody tone for bright hooks",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.86, 0.010, 0.30, 0.68, 0.26),
            FmOperatorPreset::new(2.0, 0.32, 0.008, 0.24, 0.26, 0.20),
            FmOperatorPreset::new(2.0, 0.46, 0.014, 0.28, 0.52, 0.24),
            FmOperatorPreset::new(4.0, 0.20, 0.006, 0.18, 0.12, 0.14),
        ],
        fm_depth: 0.68,
        feedback: 0.30,
        cutoff: 10_500.0,
        resonance: 0.08,
        gain: 0.86,
        lfo_rate: 4.8,
        lfo_depth: 0.06,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.36,
        glide: 0.025,
        mod_env_amount: 0.28,
        carriers: [1.0, 0.0, 0.56, 0.0],
    },
    // --- BASS (solid, slap, and rubbery FM basses) ---
    FmFactoryPreset {
        id: "solid_punch_bass",
        name: "Solid Punch Bass",
        category: FmPresetCategory::Bass,
        description: "Classic tight 4-op FM bass with weighty sub and snappy bite",
        algo: FmAlgorithm::StackPlusSub,
        ops: [
            FmOperatorPreset::new(1.0, 0.96, 0.002, 0.48, 0.48, 0.12),
            FmOperatorPreset::new(1.0, 0.78, 0.002, 0.30, 0.18, 0.10),
            FmOperatorPreset::new(2.0, 0.62, 0.001, 0.16, 0.05, 0.08),
            FmOperatorPreset::new(4.0, 0.42, 0.001, 0.08, 0.0, 0.05),
        ],
        fm_depth: 1.45,
        feedback: 0.95,
        cutoff: 5_400.0,
        resonance: 0.12,
        gain: 0.96,
        lfo_rate: 3.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.06,
        glide: 0.0,
        mod_env_amount: 0.65,
        carriers: [1.0, 0.82, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "slap_thumb_bass",
        name: "Slap Thumb Bass",
        category: FmPresetCategory::Bass,
        description: "Percussive funk FM bass with sharp metallic transient pop",
        algo: FmAlgorithm::Cascade,
        ops: [
            FmOperatorPreset::new(1.0, 0.95, 0.001, 0.36, 0.28, 0.10),
            FmOperatorPreset::new(1.0, 0.76, 0.001, 0.18, 0.10, 0.08),
            FmOperatorPreset::new(3.0, 0.58, 0.001, 0.09, 0.0, 0.05),
            FmOperatorPreset::new(5.0, 0.46, 0.001, 0.05, 0.0, 0.04),
        ],
        fm_depth: 1.65,
        feedback: 1.35,
        cutoff: 7_800.0,
        resonance: 0.14,
        gain: 0.94,
        lfo_rate: 3.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.08,
        glide: 0.0,
        mod_env_amount: 0.72,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "rubber_sub_bass",
        name: "Rubber Sub Bass",
        category: FmPresetCategory::Bass,
        description: "Deep rounded club bass with smooth hollow harmonic knock",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(0.5, 0.96, 0.003, 0.55, 0.58, 0.14),
            FmOperatorPreset::new(1.0, 0.44, 0.002, 0.22, 0.08, 0.10),
            FmOperatorPreset::new(1.0, 0.62, 0.003, 0.34, 0.16, 0.12),
            FmOperatorPreset::new(2.0, 0.38, 0.001, 0.11, 0.0, 0.06),
        ],
        fm_depth: 0.98,
        feedback: 0.35,
        cutoff: 3_400.0,
        resonance: 0.10,
        gain: 0.96,
        lfo_rate: 3.0,
        lfo_depth: 0.0,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.05,
        glide: 0.015,
        mod_env_amount: 0.50,
        carriers: [1.0, 0.0, 0.62, 0.0],
    },
    // --- BELL (tubular chimes, glassy bells, vibraphone) ---
    FmFactoryPreset {
        id: "tubular_chime_bell",
        name: "Tubular Chime",
        category: FmPresetCategory::Bell,
        description: "Resonant inharmonic bell chime with long shimmering decay",
        algo: FmAlgorithm::Bell,
        ops: [
            FmOperatorPreset::new(1.0, 0.88, 0.002, 2.80, 0.0, 1.40),
            FmOperatorPreset::new(2.0, 0.56, 0.002, 1.65, 0.0, 0.85),
            FmOperatorPreset::new(3.5, 0.42, 0.001, 0.95, 0.0, 0.55),
            FmOperatorPreset::new(5.2, 0.30, 0.001, 0.52, 0.0, 0.32),
        ],
        fm_depth: 0.84,
        feedback: 0.30,
        cutoff: 15_000.0,
        resonance: 0.04,
        gain: 0.82,
        lfo_rate: 2.8,
        lfo_depth: 0.04,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Amp,
        stereo_spread: 0.58,
        glide: 0.0,
        mod_env_amount: 0.40,
        carriers: [1.0, 0.0, 0.0, 0.0],
    },
    FmFactoryPreset {
        id: "celestial_music_box",
        name: "Celestial Bell",
        category: FmPresetCategory::Bell,
        description: "Pure glassy high-register bell with delicate overtone ring",
        algo: FmAlgorithm::DualPair,
        ops: [
            FmOperatorPreset::new(1.0, 0.86, 0.002, 1.90, 0.0, 0.95),
            FmOperatorPreset::new(3.0, 0.32, 0.001, 0.68, 0.0, 0.35),
            FmOperatorPreset::new(2.0, 0.44, 0.002, 1.25, 0.0, 0.65),
            FmOperatorPreset::new(7.0, 0.24, 0.001, 0.30, 0.0, 0.18),
        ],
        fm_depth: 0.66,
        feedback: 0.12,
        cutoff: 16_500.0,
        resonance: 0.02,
        gain: 0.84,
        lfo_rate: 3.4,
        lfo_depth: 0.03,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.62,
        glide: 0.0,
        mod_env_amount: 0.32,
        carriers: [1.0, 0.0, 0.52, 0.0],
    },
    // --- BRASS (ensemble horns & warm FM brass swells) ---
    FmFactoryPreset {
        id: "ensemble_fm_brass",
        name: "Ensemble Horns",
        category: FmPresetCategory::Brass,
        description: "Warm polyphonic FM brass swell with rich harmonic bloom",
        algo: FmAlgorithm::Fanout,
        ops: [
            FmOperatorPreset::new(1.0, 0.88, 0.075, 0.42, 0.72, 0.28),
            FmOperatorPreset::new(1.0, 0.64, 0.088, 0.46, 0.66, 0.30),
            FmOperatorPreset::new(2.0, 0.42, 0.095, 0.38, 0.50, 0.26),
            FmOperatorPreset::new(1.0, 0.68, 0.085, 0.36, 0.58, 0.24),
        ],
        fm_depth: 1.18,
        feedback: 0.92,
        cutoff: 7_600.0,
        resonance: 0.10,
        gain: 0.84,
        lfo_rate: 4.6,
        lfo_depth: 0.06,
        lfo_shape: FmLfoShape::Sine,
        lfo_dest: FmLfoDest::Pitch,
        stereo_spread: 0.56,
        glide: 0.0,
        mod_env_amount: 0.55,
        carriers: [1.0, 0.74, 0.50, 0.0],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fm_presets_have_unique_ids_and_valid_ranges() {
        assert!(FM_FACTORY_PRESETS.len() >= 18);
        for (i, p) in FM_FACTORY_PRESETS.iter().enumerate() {
            assert_ne!(p.id, "");
            assert_ne!(p.name, "");
            assert_ne!(p.description, "");
            for other in FM_FACTORY_PRESETS.iter().skip(i + 1) {
                assert_ne!(p.id, other.id, "duplicate FM preset id");
                assert_ne!(p.name, other.name, "duplicate FM preset name");
            }
            assert!(p.fm_depth >= 0.0 && p.fm_depth <= 10.0);
            assert!(p.feedback >= 0.0 && p.feedback <= 10.0);
            assert!(p.cutoff >= 20.0 && p.cutoff <= 20_000.0);
            assert!(p.resonance >= 0.0 && p.resonance <= 1.0);
            assert!(p.gain > 0.0 && p.gain <= 16.0);
            assert!(p.stereo_spread >= 0.0 && p.stereo_spread <= 1.0);
            assert!(
                p.carriers.iter().any(|&c| c > 0.0),
                "preset {} has no carrier",
                p.id
            );
            let mut node = FmSynthNode::new(4);
            p.apply_to_node(&mut node);
            assert!((node.algo - (p.algo as u8 as f32)).abs() < 1e-4);
            assert_ne!(p.to_tonalang_args(), "");
        }
        for cat in FmPresetCategory::ALL {
            assert!(
                FM_FACTORY_PRESETS.iter().any(|p| p.category == cat),
                "category {:?} has no presets",
                cat
            );
        }
    }
}
