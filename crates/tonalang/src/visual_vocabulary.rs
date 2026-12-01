//! Canonical `VideoOut` visual vocabulary shared by every `Tona` path that names a color
//! theme or an audio stem slot.
//!
//! This module is deliberately feature-independent: the `VideoOut` parameter bridge
//! (`audio_engine_bridge`, `server` feature), the `.stem()` method, and the user-codable GPU
//! shader transpiler (`visual_shader`) all resolve names through these tables, so a `#theme`
//! tag or a `stem` alias can never mean two different things in two places.

/// Strips the optional `#` / `:` tag prefix and lowercases a raw tag or name.
fn normalize_tag(raw: &str) -> alloc::string::String {
    raw.trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase()
}

/// Modular color grading theme (`VideoOut { color_theme: #... }`, shader `palette(t, #...)`).
///
/// Discriminants are the GPU theme IDs and match `tona_video::VisualColorTheme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VisualTheme {
    /// Scene-native palette.
    Auto = 0,
    /// Neon magenta / cyan.
    Cyberpunk = 1,
    /// Green phosphor CRT.
    EmeraldCrt = 2,
    /// Solar gold / amber.
    SolarGold = 3,
    /// Glacial blue / ice cyan.
    ArcticIce = 4,
    /// Ultraviolet indigo / neon pink.
    Ultraviolet = 5,
    /// Silver monochrome noir.
    Monochrome = 6,
    /// Thermal crimson / magma.
    Infrared = 7,
}

impl VisualTheme {
    /// All themes in canonical ID order.
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Cyberpunk,
        Self::EmeraldCrt,
        Self::SolarGold,
        Self::ArcticIce,
        Self::Ultraviolet,
        Self::Monochrome,
        Self::Infrared,
    ];

    /// GPU theme ID.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` tag name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cyberpunk => "cyberpunk",
            Self::EmeraldCrt => "emerald_crt",
            Self::SolarGold => "solar_gold",
            Self::ArcticIce => "arctic_ice",
            Self::Ultraviolet => "ultraviolet",
            Self::Monochrome => "monochrome",
            Self::Infrared => "infrared",
        }
    }

    /// Accepted aliases (canonical name first, numeric ID last).
    #[must_use]
    pub const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Auto => &["auto", "default", "0"],
            Self::Cyberpunk => &[
                "cyberpunk",
                "magenta_cyan",
                "outrun",
                "neon",
                "synthwave",
                "1",
            ],
            Self::EmeraldCrt => &[
                "emerald_crt",
                "emerald",
                "crt",
                "matrix",
                "phosphor",
                "green",
                "2",
            ],
            Self::SolarGold => &["solar_gold", "solar", "gold", "amber", "sun", "fire", "3"],
            Self::ArcticIce => &[
                "arctic_ice",
                "arctic",
                "ice",
                "cryo",
                "glacier",
                "glacial",
                "cyan",
                "4",
            ],
            Self::Ultraviolet => &[
                "ultraviolet",
                "uv",
                "violet",
                "vaporwave",
                "purple",
                "indigo",
                "5",
            ],
            Self::Monochrome => &["monochrome", "mono", "noir", "bw", "silver", "6"],
            Self::Infrared => &["infrared", "thermal", "crimson", "blood_moon", "magma", "7"],
        }
    }

    /// Resolves a `#theme` tag, name, or numeric ID. Returns `None` for unknown names.
    #[must_use]
    pub fn from_tag(raw: &str) -> Option<Self> {
        let clean = normalize_tag(raw);
        Self::ALL
            .into_iter()
            .find(|theme| theme.aliases().contains(&clean.as_str()))
    }
}

/// One of the eight per-stem audio analysis slots fed to `VideoOut` (`stem_<name>` ports).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoStemSlot {
    /// Slot 0 (`stem_kick`).
    Kick = 0,
    /// Slot 1 (`stem_snare`).
    Snare = 1,
    /// Slot 2 (`stem_hat`).
    Hat = 2,
    /// Slot 3 (`stem_bass`).
    Bass = 3,
    /// Slot 4 (`stem_lead`).
    Lead = 4,
    /// Slot 5 (`stem_pad`).
    Pad = 5,
    /// Slot 6 (`stem_vocal`).
    Vocal = 6,
    /// Slot 7 (`stem_fx`).
    Fx = 7,
}

impl VideoStemSlot {
    /// All slots in GPU array order.
    pub const ALL: [Self; 8] = [
        Self::Kick,
        Self::Snare,
        Self::Hat,
        Self::Bass,
        Self::Lead,
        Self::Pad,
        Self::Vocal,
        Self::Fx,
    ];

    /// Zero-based GPU slot index (`u.stems[i]`).
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// One-based user-facing stem number (`stem1` .. `stem8`, `.stem(1)` .. `.stem(8)`).
    #[must_use]
    pub const fn number(self) -> usize {
        self as usize + 1
    }

    /// `VideoOut` input port name.
    #[must_use]
    pub const fn port_name(self) -> &'static str {
        match self {
            Self::Kick => "stem_kick",
            Self::Snare => "stem_snare",
            Self::Hat => "stem_hat",
            Self::Bass => "stem_bass",
            Self::Lead => "stem_lead",
            Self::Pad => "stem_pad",
            Self::Vocal => "stem_vocal",
            Self::Fx => "stem_fx",
        }
    }

    /// Accepted role names (canonical first). Port names and numbers are accepted separately.
    #[must_use]
    pub const fn role_aliases(self) -> &'static [&'static str] {
        match self {
            Self::Kick => &["kick", "bd"],
            Self::Snare => &["snare", "sd", "clap"],
            Self::Hat => &["hat", "hats", "hh"],
            Self::Bass => &["bass", "sub"],
            Self::Lead => &["lead", "arp", "synth"],
            Self::Pad => &["pad", "chords"],
            Self::Vocal => &["vocal", "vox", "perc"],
            Self::Fx => &["fx", "sfx"],
        }
    }

    /// Resolves a one-based stem number (`1..=8`).
    #[must_use]
    pub fn from_number(number: usize) -> Option<Self> {
        number
            .checked_sub(1)
            .and_then(|index| Self::ALL.get(index).copied())
    }

    /// Resolves a stem by role alias (`arp`), port name (`stem_lead`), or number (`5`).
    #[must_use]
    pub fn from_name(raw: &str) -> Option<Self> {
        let clean = normalize_tag(raw);
        if !clean.is_empty() && clean.bytes().all(|b| b.is_ascii_digit()) {
            return match clean.parse::<usize>() {
                Ok(number) => Self::from_number(number),
                Err(_overflow) => None,
            };
        }
        let role = clean.strip_prefix("stem_").unwrap_or(&clean);
        Self::ALL
            .into_iter()
            .find(|slot| slot.role_aliases().contains(&role))
    }

    /// Resolves a shader stem identifier: `stem1` / `stem_1` / `kick_stem` / `arp_stem`.
    #[must_use]
    pub fn from_shader_ident(raw: &str) -> Option<Self> {
        let clean = normalize_tag(raw);
        if let Some(role) = clean.strip_suffix("_stem") {
            return Self::ALL
                .into_iter()
                .find(|slot| slot.role_aliases().contains(&role));
        }
        let digits = clean.strip_prefix("stem")?.trim_start_matches('_');
        match digits.parse::<usize>() {
            Ok(number) => Self::from_number(number),
            Err(_invalid) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_aliases_are_unique_and_ids_match_order() {
        let mut seen = alloc::vec::Vec::new();
        for (expected_id, theme) in VisualTheme::ALL.into_iter().enumerate() {
            assert_eq!(theme.id() as usize, expected_id);
            assert_eq!(theme.aliases()[0], theme.as_str());
            for alias in theme.aliases() {
                assert!(!seen.contains(alias), "duplicate theme alias `{alias}`");
                seen.push(alias);
                assert_eq!(VisualTheme::from_tag(alias), Some(theme));
            }
        }
        assert_eq!(
            VisualTheme::from_tag("#ULTRAVIOLET"),
            Some(VisualTheme::Ultraviolet)
        );
        assert_eq!(VisualTheme::from_tag("not_a_theme"), None);
    }

    #[test]
    fn stem_slots_resolve_every_spelling_to_the_same_slot() {
        for slot in VideoStemSlot::ALL {
            let number = slot.number();
            assert_eq!(VideoStemSlot::from_number(number), Some(slot));
            assert_eq!(VideoStemSlot::from_name(slot.port_name()), Some(slot));
            assert_eq!(
                VideoStemSlot::from_shader_ident(&alloc::format!("stem{number}")),
                Some(slot)
            );
            assert_eq!(
                VideoStemSlot::from_shader_ident(&alloc::format!("stem_{number}")),
                Some(slot)
            );
            for role in slot.role_aliases() {
                assert_eq!(VideoStemSlot::from_name(role), Some(slot));
                assert_eq!(
                    VideoStemSlot::from_shader_ident(&alloc::format!("{role}_stem")),
                    Some(slot)
                );
            }
        }
        assert_eq!(
            VideoStemSlot::from_shader_ident("arp_stem"),
            Some(VideoStemSlot::Lead)
        );
        assert_eq!(VideoStemSlot::from_number(0), None);
        assert_eq!(VideoStemSlot::from_number(9), None);
        assert_eq!(VideoStemSlot::from_name("tuba"), None);
        assert_eq!(VideoStemSlot::from_shader_ident("stemx"), None);
    }

    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    #[test]
    fn theme_table_matches_tona_video() {
        for theme in VisualTheme::ALL {
            for alias in theme.aliases() {
                let video = tona_video::VisualColorTheme::from_name(alias).unwrap_or_else(|err| {
                    panic!("tona_video rejects theme alias `{alias}`: {err}")
                });
                assert_eq!(video.id(), theme.id(), "theme alias `{alias}` disagrees");
            }
            assert_eq!(
                tona_video::VisualColorTheme::ALL[theme.id() as usize].as_str(),
                theme.as_str()
            );
        }
    }
}
