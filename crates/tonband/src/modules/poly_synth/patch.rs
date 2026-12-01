use serde::{Deserialize, Serialize};

use crate::fast_math::FastMathExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[repr(u8)]
/// Available synthesis patches for the Poly Synth.
pub enum PolySynthPatch {
    /// Sawtooth wave.
    Saw = 0,
    /// Pulse (Square) wave.
    Pulse = 1,
    /// Triangle wave.
    Triangle = 2,
    /// Basic Sine wave.
    Sine = 3,
    /// Karplus-Strong Pluck sound.
    Pluck = 4,
    /// Ambient Pad sound.
    Pad = 5,
    /// Acoustic Grand Piano physical modeling.
    Piano = 6,
    /// Bowed String Ensemble / Chamber Strings physical modeling.
    Strings = 7,
    /// Electric piano cantilevered steel-tine physical modeling.
    TinePiano = 8,
    /// Plucked Acoustic Double Bass / Upright Bass modeling.
    UprightBass = 9,
    /// Hollow-body Archtop Jazz Guitar modeling.
    Guitar = 10,
    /// Concert Vibraphone / Mallet modeling.
    Vibes = 11,
    /// Muted Jazz Trumpet / Brass modeling.
    Horns = 12,
    /// Single-reed saxophone: mode-locked harmonics with breath-driven reed edge.
    Sax = 13,
    /// Procedural FIRE sound.
    Fire = 14,
    /// Jump SFX.
    Jump = 15,
    /// Place Sand SFX.
    PlaceSand = 16,
    /// Place Water SFX.
    PlaceWater = 17,
    /// Place Fire SFX.
    PlaceFire = 18,
    /// Place Wall SFX.
    PlaceWall = 19,
    /// Goal Reached SFX.
    Goal = 20,
    /// Three-reed musette accordion: wet-tuned free reeds with bellows shimmer.
    Accordion = 21,
    /// Wide 7-voice festival supersaw stack with balanced side-voice power.
    Supersaw = 22,
}

/// Static array of all `PolySynthPatch` variants in canonical index order.
pub const ALL_PATCHES: [PolySynthPatch; 23] = [
    PolySynthPatch::Saw,
    PolySynthPatch::Pulse,
    PolySynthPatch::Triangle,
    PolySynthPatch::Sine,
    PolySynthPatch::Pluck,
    PolySynthPatch::Pad,
    PolySynthPatch::Piano,
    PolySynthPatch::Strings,
    PolySynthPatch::TinePiano,
    PolySynthPatch::UprightBass,
    PolySynthPatch::Guitar,
    PolySynthPatch::Vibes,
    PolySynthPatch::Horns,
    PolySynthPatch::Sax,
    PolySynthPatch::Fire,
    PolySynthPatch::Jump,
    PolySynthPatch::PlaceSand,
    PolySynthPatch::PlaceWater,
    PolySynthPatch::PlaceFire,
    PolySynthPatch::PlaceWall,
    PolySynthPatch::Goal,
    PolySynthPatch::Accordion,
    PolySynthPatch::Supersaw,
];

impl PolySynthPatch {
    /// Returns true if this patch supports voice pooling (frequency updates).
    #[must_use]
    pub const fn supports_pooling(&self) -> bool {
        matches!(
            self,
            Self::Sine
                | Self::Triangle
                | Self::Pulse
                | Self::Saw
                | Self::Supersaw
                | Self::Pluck
                | Self::Piano
                | Self::Strings
                | Self::TinePiano
                | Self::UprightBass
                | Self::Guitar
                | Self::Vibes
                | Self::Horns
                | Self::Sax
                | Self::Accordion
        )
    }

    /// Returns the float identifier for this patch.
    #[must_use]
    #[inline]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }

    /// Returns the integer index for this patch.
    #[must_use]
    #[inline]
    pub const fn to_index(self) -> usize {
        self as usize
    }

    /// Resolves patch from float value.
    #[must_use]
    pub fn from_f32(v: f32) -> Option<Self> {
        if v.is_finite() && v >= 0.0 {
            Self::from_index(v.fast_round() as usize)
        } else {
            None
        }
    }

    /// Resolves patch from integer index.
    #[must_use]
    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < ALL_PATCHES.len() {
            Some(ALL_PATCHES[idx])
        } else {
            match idx {
                23 => Some(Self::TinePiano),
                24 => Some(Self::Accordion),
                25 => Some(Self::Horns),
                _ => None,
            }
        }
    }

    /// Resolves patch from canonical or alias string name.
    #[must_use]
    pub fn from_name(s: &str) -> Option<Self> {
        let clean = s.trim_start_matches('#').trim();
        Self::from_synth_or_pad_name(clean)
            .or_else(|| Self::from_keyboard_or_string_name(clean))
            .or_else(|| Self::from_mallet_wind_or_sfx_name(clean))
    }

    #[must_use]
    const fn from_synth_or_pad_name(clean: &str) -> Option<Self> {
        if clean.eq_ignore_ascii_case("supersaw") || clean.eq_ignore_ascii_case("hypersaw") {
            Some(Self::Supersaw)
        } else if clean.eq_ignore_ascii_case("saw")
            || clean.eq_ignore_ascii_case("sawtooth")
            || clean.eq_ignore_ascii_case("acid")
            || clean.eq_ignore_ascii_case("stab")
            || clean.eq_ignore_ascii_case("chord")
            || clean.eq_ignore_ascii_case("lead")
            || clean.eq_ignore_ascii_case("rave")
            || clean.eq_ignore_ascii_case("reese")
            || clean.eq_ignore_ascii_case("bass")
            || clean.eq_ignore_ascii_case("synth_brass")
            || clean.eq_ignore_ascii_case("analog_brass")
            || clean.eq_ignore_ascii_case("poly_brass")
            || clean.eq_ignore_ascii_case("synthwave_lead")
            || clean.eq_ignore_ascii_case("analog_lead")
            || clean.eq_ignore_ascii_case("chorus_pad")
        {
            Some(Self::Saw)
        } else if clean.eq_ignore_ascii_case("square")
            || clean.eq_ignore_ascii_case("pulse")
            || clean.eq_ignore_ascii_case("sq")
            || clean.eq_ignore_ascii_case("pulse_sync")
        {
            Some(Self::Pulse)
        } else if clean.eq_ignore_ascii_case("tri") || clean.eq_ignore_ascii_case("triangle") {
            Some(Self::Triangle)
        } else if clean.eq_ignore_ascii_case("sin")
            || clean.eq_ignore_ascii_case("sine")
            || clean.eq_ignore_ascii_case("sub_sine")
        {
            Some(Self::Sine)
        } else if clean.eq_ignore_ascii_case("pluck") || clean.eq_ignore_ascii_case("karplus") {
            Some(Self::Pluck)
        } else if clean.eq_ignore_ascii_case("pad")
            || clean.eq_ignore_ascii_case("ambient_pad")
            || clean.eq_ignore_ascii_case("vocal")
            || clean.eq_ignore_ascii_case("choir")
            || clean.eq_ignore_ascii_case("vocoder")
        {
            Some(Self::Pad)
        } else {
            None
        }
    }

    #[must_use]
    const fn from_keyboard_or_string_name(clean: &str) -> Option<Self> {
        if clean.eq_ignore_ascii_case("piano")
            || clean.eq_ignore_ascii_case("grand_piano")
            || clean.eq_ignore_ascii_case("acoustic_piano")
        {
            Some(Self::Piano)
        } else if clean.eq_ignore_ascii_case("strings")
            || clean.eq_ignore_ascii_case("ensemble")
            || clean.eq_ignore_ascii_case("string_ensemble")
            || clean.eq_ignore_ascii_case("orchestra")
            || clean.eq_ignore_ascii_case("chamber_strings")
        {
            Some(Self::Strings)
        } else if clean.eq_ignore_ascii_case("tine_piano")
            || clean.eq_ignore_ascii_case("keys")
            || clean.eq_ignore_ascii_case("epiano")
            || clean.eq_ignore_ascii_case("electric_piano")
            || clean.eq_ignore_ascii_case("reed_piano")
            || clean.eq_ignore_ascii_case("tine")
            || clean.eq_ignore_ascii_case("fm_epiano")
        {
            Some(Self::TinePiano)
        } else if clean.eq_ignore_ascii_case("upright")
            || clean.eq_ignore_ascii_case("upright_bass")
            || clean.eq_ignore_ascii_case("double_bass")
            || clean.eq_ignore_ascii_case("acoustic_bass")
            || clean.eq_ignore_ascii_case("contrabajo")
        {
            Some(Self::UprightBass)
        } else if clean.eq_ignore_ascii_case("guitar")
            || clean.eq_ignore_ascii_case("jazz_guitar")
            || clean.eq_ignore_ascii_case("archtop")
        {
            Some(Self::Guitar)
        } else {
            None
        }
    }

    #[must_use]
    const fn from_mallet_wind_or_sfx_name(clean: &str) -> Option<Self> {
        if clean.eq_ignore_ascii_case("vibes")
            || clean.eq_ignore_ascii_case("vibraphone")
            || clean.eq_ignore_ascii_case("marimba")
            || clean.eq_ignore_ascii_case("chonta")
        {
            Some(Self::Vibes)
        } else if clean.eq_ignore_ascii_case("horns")
            || clean.eq_ignore_ascii_case("trumpet")
            || clean.eq_ignore_ascii_case("brass")
            || clean.eq_ignore_ascii_case("jazz_horns")
        {
            Some(Self::Horns)
        } else if clean.eq_ignore_ascii_case("sax")
            || clean.eq_ignore_ascii_case("saxophone")
            || clean.eq_ignore_ascii_case("tenor_sax")
            || clean.eq_ignore_ascii_case("alto_sax")
            || clean.eq_ignore_ascii_case("reed")
        {
            Some(Self::Sax)
        } else if clean.eq_ignore_ascii_case("accordion")
            || clean.eq_ignore_ascii_case("organ")
            || clean.eq_ignore_ascii_case("acordeon")
            || clean.eq_ignore_ascii_case("bandoneon")
            || clean.eq_ignore_ascii_case("musette")
            || clean.eq_ignore_ascii_case("harmonika")
            || clean.eq_ignore_ascii_case("steirische")
        {
            Some(Self::Accordion)
        } else if clean.eq_ignore_ascii_case("fire") {
            Some(Self::Fire)
        } else if clean.eq_ignore_ascii_case("jump") {
            Some(Self::Jump)
        } else if clean.eq_ignore_ascii_case("place_sand") || clean.eq_ignore_ascii_case("sand") {
            Some(Self::PlaceSand)
        } else if clean.eq_ignore_ascii_case("place_water") || clean.eq_ignore_ascii_case("water") {
            Some(Self::PlaceWater)
        } else if clean.eq_ignore_ascii_case("place_fire") {
            Some(Self::PlaceFire)
        } else if clean.eq_ignore_ascii_case("place_wall") || clean.eq_ignore_ascii_case("wall") {
            Some(Self::PlaceWall)
        } else if clean.eq_ignore_ascii_case("goal") {
            Some(Self::Goal)
        } else {
            None
        }
    }

    /// Returns the canonical lowercase string identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Saw => "saw",
            Self::Pulse => "pulse",
            Self::Triangle => "triangle",
            Self::Sine => "sine",
            Self::Pluck => "pluck",
            Self::Pad => "pad",
            Self::Piano => "piano",
            Self::Strings => "strings",
            Self::TinePiano => "tine_piano",
            Self::UprightBass => "upright_bass",
            Self::Guitar => "guitar",
            Self::Vibes => "vibes",
            Self::Horns => "horns",
            Self::Sax => "sax",
            Self::Fire => "fire",
            Self::Jump => "jump",
            Self::PlaceSand => "place_sand",
            Self::PlaceWater => "place_water",
            Self::PlaceFire => "place_fire",
            Self::PlaceWall => "place_wall",
            Self::Goal => "goal",
            Self::Accordion => "accordion",
            Self::Supersaw => "supersaw",
        }
    }

    /// Returns the acoustic cutoff frequency limit for this patch.
    #[must_use]
    pub const fn default_acoustic_cutoff(&self) -> f32 {
        match self {
            Self::Piano => 3200.0,
            Self::Strings => 2400.0,
            Self::TinePiano | Self::Guitar | Self::Sax | Self::Accordion => 2200.0,
            Self::UprightBass => 800.0,
            Self::Vibes => 3500.0,
            Self::Horns => 2800.0,
            Self::Fire => 4200.0,
            Self::Jump => 6500.0,
            Self::PlaceSand => 5200.0,
            Self::PlaceWater => 1800.0,
            Self::PlaceFire => 4800.0,
            Self::PlaceWall => 1200.0,
            Self::Goal => 8000.0,
            Self::Supersaw => 20000.0,
            _ => 10000.0,
        }
    }

    /// Returns the default ADSR attack time in seconds for this patch.
    #[must_use]
    pub const fn default_attack(&self) -> f32 {
        match self {
            Self::Pluck | Self::PlaceSand | Self::PlaceWall => 0.001,
            Self::Piano | Self::Vibes | Self::Jump => 0.002,
            Self::TinePiano | Self::PlaceWater | Self::PlaceFire => 0.003,
            Self::Guitar => 0.004,
            Self::Goal => 0.008,
            Self::Horns | Self::Fire => 0.015,
            Self::Sax | Self::Accordion => 0.020,
            Self::Strings => 0.060,
            Self::Pad => 0.400,
            _ => 0.005,
        }
    }

    /// Returns the default ADSR decay time in seconds for this patch.
    #[must_use]
    pub const fn default_decay(&self) -> f32 {
        match self {
            Self::PlaceSand => 0.08,
            Self::PlaceWall => 0.12,
            Self::PlaceWater => 0.18,
            Self::Jump => 0.22,
            Self::PlaceFire => 0.28,
            Self::Pluck => 0.35,
            Self::Fire => 0.50,
            Self::Goal => 0.65,
            Self::UprightBass => 0.85,
            Self::Guitar | Self::TinePiano => 1.10,
            Self::Piano | Self::Pad | Self::Vibes => 1.20,
            Self::Strings => 0.45,
            _ => 0.25,
        }
    }

    /// Returns the default ADSR sustain level (0.0 to 1.0) for this patch.
    #[must_use]
    pub const fn default_sustain(&self) -> f32 {
        match self {
            Self::Pluck
            | Self::Jump
            | Self::PlaceSand
            | Self::PlaceWater
            | Self::PlaceFire
            | Self::PlaceWall => 0.0,
            Self::UprightBass => 0.15,
            Self::Guitar => 0.20,
            Self::Vibes => 0.25,
            Self::Piano => 0.35,
            Self::TinePiano => 0.30,
            Self::Goal => 0.45,
            Self::Fire => 0.55,
            Self::Sax | Self::Accordion => 0.75,
            Self::Horns | Self::Pad => 0.80,
            Self::Strings => 0.85,
            _ => 0.60,
        }
    }

    /// Returns the default ADSR release time in seconds for this patch.
    #[must_use]
    pub const fn default_release(&self) -> f32 {
        match self {
            Self::Pluck | Self::PlaceSand => 0.05,
            Self::PlaceWall => 0.08,
            Self::PlaceWater | Self::Jump => 0.12,
            Self::UprightBass | Self::Sax | Self::Accordion | Self::Horns | Self::PlaceFire => 0.15,
            Self::Piano | Self::Fire => 0.30,
            Self::TinePiano => 0.25,
            Self::Vibes => 0.40,
            Self::Strings => 0.45,
            Self::Goal => 0.55,
            Self::Pad => 1.00,
            _ => 0.20,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_supports_pooling_for_basic_waveforms() {
        assert!(PolySynthPatch::Sine.supports_pooling());
        assert!(PolySynthPatch::Triangle.supports_pooling());
        assert!(PolySynthPatch::Pulse.supports_pooling());
        assert!(PolySynthPatch::Saw.supports_pooling());
    }

    #[test]
    fn test_does_not_support_pooling_for_sfx() {
        assert!(PolySynthPatch::Pluck.supports_pooling());
        assert!(!PolySynthPatch::Pad.supports_pooling());
        assert!(!PolySynthPatch::Fire.supports_pooling());
        assert!(!PolySynthPatch::Jump.supports_pooling());
        assert!(!PolySynthPatch::Goal.supports_pooling());
    }

    #[test]
    fn test_patch_clone_and_eq() {
        let a = PolySynthPatch::PlaceSand;
        let b = a;
        assert_eq!(a, b);
    }

    #[test]
    fn test_patch_debug_format() {
        let patch = PolySynthPatch::Saw;
        let debug = alloc::format!("{patch:?}");
        assert!(debug.contains("Saw"));
    }

    #[test]
    fn test_patch_single_source_of_truth_bidirectional_indexing() {
        for (i, &patch) in ALL_PATCHES.iter().enumerate() {
            assert_eq!(
                patch.to_index(),
                i,
                "Patch to_index must match its array position"
            );
            assert_eq!(patch.to_f32(), i as f32);
            assert_eq!(PolySynthPatch::from_index(i), Some(patch));
            assert_eq!(PolySynthPatch::from_f32(i as f32), Some(patch));
            assert_eq!(PolySynthPatch::from_name(patch.as_str()), Some(patch));
        }
        assert_eq!(
            PolySynthPatch::from_index(22),
            Some(PolySynthPatch::Supersaw)
        );
        assert_eq!(
            PolySynthPatch::from_index(23),
            Some(PolySynthPatch::TinePiano)
        );
        assert_eq!(
            PolySynthPatch::from_index(24),
            Some(PolySynthPatch::Accordion)
        );
        assert_eq!(PolySynthPatch::from_index(25), Some(PolySynthPatch::Horns));
        assert_eq!(PolySynthPatch::from_index(26), None);
        assert_eq!(PolySynthPatch::from_f32(999.0), None);
        assert_eq!(PolySynthPatch::from_f32(-1.0), None);
    }

    #[test]
    fn test_patch_default_acoustic_properties() {
        for &patch in &ALL_PATCHES {
            assert!(patch.default_attack() > 0.0);
            assert!(patch.default_decay() > 0.0);
            assert!(patch.default_sustain() >= 0.0 && patch.default_sustain() <= 1.0);
            assert!(patch.default_release() > 0.0);
            assert!(patch.default_acoustic_cutoff() > 0.0);
        }
    }
}
