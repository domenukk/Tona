//! Instrument-role classification and kick-referenced default mix gains.
//!
//! This module provides a small, reusable, allocation-free helper for turning an
//! instrument *name* (e.g. `"kick"`, `"lead"`, `"hh"`) into an
//! [`InstrumentRole`], and for looking up a sensible *default fader gain* for
//! each role. The gain table is **kick-referenced** (kick = unity) and tuned so
//! a default mix is balanced — leads clearly present, low end controlled and not
//! bass-buried — before any user override is applied.
//!
//! It is a first-class `#![no_std]` engine citizen: pure functions over `&str`,
//! no allocation (case-insensitivity uses [`str::eq_ignore_ascii_case`], never
//! `to_ascii_lowercase`), no I/O. It is deliberately independent of
//! `tonalang` so it can be reused by the tona app, live playback, and any
//! other consumer of the engine.
//!
//! The recognized alias set is a strict *superset* of the name inference used by
//! `tonalang`'s routing graph, so downstream code can migrate onto this single
//! source of truth without losing any currently-recognized names.

/// The mix role an instrument plays in a track, used to pick a sensible default
/// fader gain so a default mix is balanced (leads present, not bass-buried)
/// before any user override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstrumentRole {
    /// Kick drum — the loudness/foundation reference (unity gain).
    Kick,
    /// Sub-bass — sits just below the kick to avoid low-end masking.
    Sub,
    /// Bass / bassline (incl. acid mono) — under the leads.
    Bass,
    /// Snare / clap backbeat — clear presence on beats 2 & 4.
    Snare,
    /// Lead / melodic synth — clearly present, never buried.
    Lead,
    /// Arpeggio — supportive, below leads.
    Arp,
    /// Pad / chords — bed layer, leaves headroom.
    Pad,
    /// Hats / cymbals — bright but low-energy.
    Hats,
    /// Percussion / toms / rims — color.
    Perc,
    /// Unknown / unmatched name — neutral default.
    #[default]
    Other,
}

/// Default linear fader gain for a [`InstrumentRole::Kick`] — the loudness
/// reference (unity).
pub const GAIN_KICK: f32 = 1.00;
/// Default linear fader gain for a [`InstrumentRole::Sub`].
///
/// Well below the kick so the low end is controlled, not bass-buried (R2). Tamed from 0.90: on the
/// electronic corpus the sub is the dominant masking source, so a lower default
/// keeps `<250 Hz` power under the balance ceiling while the master AGC restores
/// overall loudness.
pub const GAIN_SUB: f32 = 0.60;
/// Default linear fader gain for a [`InstrumentRole::Bass`] — under the leads and
/// below the sub. Tamed from 0.80 for the same balance reason as [`GAIN_SUB`].
pub const GAIN_BASS: f32 = 0.55;
/// Default linear fader gain for a [`InstrumentRole::Snare`] — backbeat presence.
pub const GAIN_SNARE: f32 = 0.85;
/// Default linear fader gain for a [`InstrumentRole::Lead`] — clearly present,
/// never buried under the low end (R2 "leads/melodic content clearly present").
/// Lifted from 0.85.
pub const GAIN_LEAD: f32 = 0.92;
/// Default linear fader gain for a [`InstrumentRole::Arp`] — supportive, just
/// under the lead. Lifted from 0.72 in step with the lead.
pub const GAIN_ARP: f32 = 0.75;
/// Default linear fader gain for a [`InstrumentRole::Pad`] — chord/pad bed sits
/// back to leave room for leads. Tamed from 0.60.
pub const GAIN_PAD: f32 = 0.52;
/// Default linear fader gain for a [`InstrumentRole::Hats`].
///
/// Bright top-end presence. Lifted from 0.50: hats/cymbals are the main carrier of HF-extension
/// energy, so a higher default keeps the top end open (R2 "warm/hi-fi", HF
/// extension) instead of a dull, rolled-off master.
pub const GAIN_HATS: f32 = 0.85;
/// Default linear fader gain for a [`InstrumentRole::Perc`] — tom/rim color.
pub const GAIN_PERC: f32 = 0.62;
/// Default linear fader gain for a [`InstrumentRole::Other`] — neutral default.
pub const GAIN_DEFAULT: f32 = 0.75;

/// Alias → role lookup table (single source of truth for name classification).
///
/// Matched case-insensitively via [`str::eq_ignore_ascii_case`] against the
/// trimmed instrument name (leading `#` and surrounding whitespace ignored).
/// Every alias recognized by `tonalang`'s routing-graph name inference is a
/// member of this table, so this helper is a strict superset. Adding an alias is
/// a one-line edit here.
///
/// Note: for *gain* purposes `clap` folds into [`InstrumentRole::Snare`] and
/// `acid` into [`InstrumentRole::Bass`] (they share the same default gain); this
/// does not change sample-selection concerns handled elsewhere.
const ROLE_ALIASES: &[(&str, InstrumentRole)] = &[
    // Kick
    ("kick", InstrumentRole::Kick),
    ("bd", InstrumentRole::Kick),
    // Sub
    ("sub", InstrumentRole::Sub),
    ("subbass", InstrumentRole::Sub),
    ("sub_bass", InstrumentRole::Sub),
    // Bass
    ("bass", InstrumentRole::Bass),
    ("acid", InstrumentRole::Bass),
    ("bassline", InstrumentRole::Bass),
    ("reese", InstrumentRole::Bass),
    // Snare / clap backbeat
    ("snare", InstrumentRole::Snare),
    ("sd", InstrumentRole::Snare),
    ("clap", InstrumentRole::Snare),
    ("cp", InstrumentRole::Snare),
    // Lead
    ("lead", InstrumentRole::Lead),
    ("synth", InstrumentRole::Lead),
    ("melody", InstrumentRole::Lead),
    ("pluck", InstrumentRole::Lead),
    // Arp
    ("arp", InstrumentRole::Arp),
    ("arpeggio", InstrumentRole::Arp),
    // Pad / chords
    ("pad", InstrumentRole::Pad),
    ("dub", InstrumentRole::Pad),
    ("chords", InstrumentRole::Pad),
    ("poly", InstrumentRole::Pad),
    ("chord", InstrumentRole::Pad),
    ("pads", InstrumentRole::Pad),
    ("keys", InstrumentRole::Pad),
    // Hats / cymbals
    ("hats", InstrumentRole::Hats),
    ("hat", InstrumentRole::Hats),
    ("hh", InstrumentRole::Hats),
    ("hihat", InstrumentRole::Hats),
    ("oh", InstrumentRole::Hats),
    ("ch", InstrumentRole::Hats),
    ("shaker", InstrumentRole::Hats),
    ("closed_hat", InstrumentRole::Hats),
    ("open_hat", InstrumentRole::Hats),
    // Percussion
    ("perc", InstrumentRole::Perc),
    ("rim", InstrumentRole::Perc),
    ("tom", InstrumentRole::Perc),
    ("conga", InstrumentRole::Perc),
    ("bongo", InstrumentRole::Perc),
    ("cowbell", InstrumentRole::Perc),
    ("tamb", InstrumentRole::Perc),
    ("tambourine", InstrumentRole::Perc),
    ("ride", InstrumentRole::Perc),
    ("crash", InstrumentRole::Perc),
    ("cymbal", InstrumentRole::Perc),
];

/// Classifies an instrument name into an [`InstrumentRole`] (case-insensitive,
/// ASCII).
///
/// Leading `#` characters and surrounding whitespace are ignored before
/// matching. Classification proceeds in two stages:
///
/// 1. **Exact match** — the whole trimmed name equals an alias (ignoring ASCII
///    case). This preserves the historical exact-match parity, so e.g. `"kick1"`
///    and `"sub808"` (single tokens with no separator) map to
///    [`InstrumentRole::Other`], and `"subbass"` maps to [`InstrumentRole::Sub`].
/// 2. **Token match** — for descriptive compound names the trimmed name is split
///    on ASCII *separator* characters (anything that is not an ASCII letter or
///    digit, e.g. `_`, `-`, `.`, space). Each token is matched, left-to-right,
///    against the alias table and the FIRST matching token wins. This lets real
///    corpus names classify correctly (`"sub_bass"` → [`InstrumentRole::Sub`],
///    `"mid_bass"` → [`InstrumentRole::Bass`], `"club_lead"` →
///    [`InstrumentRole::Lead`], `"hats_c"` → [`InstrumentRole::Hats`],
///    `"pad_warm"` → [`InstrumentRole::Pad`]) instead of silently falling back to
///    the neutral default and defeating role-aware gain staging.
///
/// Splitting deliberately does NOT break on digit boundaries, so a bare
/// `"kick1"`/`"sub808"` remains a single unmatched token (exact-match parity is
/// retained). Unknown or empty names map to [`InstrumentRole::Other`].
///
/// This is allocation-free: it uses [`str::eq_ignore_ascii_case`] over borrowed
/// sub-slices rather than allocating a lowercased `String`.
#[must_use]
pub fn role_from_name(name: &str) -> InstrumentRole {
    let clean = name.trim().trim_start_matches('#').trim();

    // Stage 1: exact whole-name match (historical parity).
    for &(alias, role) in ROLE_ALIASES {
        if clean.eq_ignore_ascii_case(alias) {
            return role;
        }
    }

    // Stage 2: token match for compound names. Split on separators only (not
    // digits) so `kick1`/`sub808` stay single unmatched tokens.
    for token in clean.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        for &(alias, role) in ROLE_ALIASES {
            if token.eq_ignore_ascii_case(alias) {
                return role;
            }
        }
    }

    InstrumentRole::Other
}

/// Returns the default linear fader gain for a role (kick = 1.0 reference).
///
/// All values are in the range `(0.0, 1.0]` and are intended as *relative*
/// starting levels; final loudness is realized by the master chain (comp +
/// limiter), which is why the maximum is unity (no positive gain, leaving master
/// headroom). Every value is overridable downstream.
#[must_use]
pub const fn role_default_gain(role: InstrumentRole) -> f32 {
    match role {
        InstrumentRole::Kick => GAIN_KICK,
        InstrumentRole::Sub => GAIN_SUB,
        InstrumentRole::Bass => GAIN_BASS,
        InstrumentRole::Snare => GAIN_SNARE,
        InstrumentRole::Lead => GAIN_LEAD,
        InstrumentRole::Arp => GAIN_ARP,
        InstrumentRole::Pad => GAIN_PAD,
        InstrumentRole::Hats => GAIN_HATS,
        InstrumentRole::Perc => GAIN_PERC,
        InstrumentRole::Other => GAIN_DEFAULT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All roles in canonical order, used by range/invariant tests.
    const ALL_ROLES: [InstrumentRole; 10] = [
        InstrumentRole::Kick,
        InstrumentRole::Sub,
        InstrumentRole::Bass,
        InstrumentRole::Snare,
        InstrumentRole::Lead,
        InstrumentRole::Arp,
        InstrumentRole::Pad,
        InstrumentRole::Hats,
        InstrumentRole::Perc,
        InstrumentRole::Other,
    ];

    #[test]
    fn role_from_name_maps_every_routing_graph_alias() {
        // Every alias currently recognized by routing_graph.rs must be a superset member.
        assert_eq!(role_from_name("kick"), InstrumentRole::Kick);
        assert_eq!(role_from_name("bd"), InstrumentRole::Kick);
        assert_eq!(role_from_name("snare"), InstrumentRole::Snare);
        assert_eq!(role_from_name("sd"), InstrumentRole::Snare);
        assert_eq!(role_from_name("clap"), InstrumentRole::Snare);
        assert_eq!(role_from_name("cp"), InstrumentRole::Snare);
        assert_eq!(role_from_name("hat"), InstrumentRole::Hats);
        assert_eq!(role_from_name("hats"), InstrumentRole::Hats);
        assert_eq!(role_from_name("hh"), InstrumentRole::Hats);
        assert_eq!(role_from_name("hihat"), InstrumentRole::Hats);
        assert_eq!(role_from_name("oh"), InstrumentRole::Hats);
        assert_eq!(role_from_name("ch"), InstrumentRole::Hats);
        assert_eq!(role_from_name("shaker"), InstrumentRole::Hats);
        assert_eq!(role_from_name("perc"), InstrumentRole::Perc);
        assert_eq!(role_from_name("rim"), InstrumentRole::Perc);
        assert_eq!(role_from_name("tom"), InstrumentRole::Perc);
        assert_eq!(role_from_name("sub"), InstrumentRole::Sub);
        assert_eq!(role_from_name("subbass"), InstrumentRole::Sub);
        assert_eq!(role_from_name("bass"), InstrumentRole::Bass);
        assert_eq!(role_from_name("acid"), InstrumentRole::Bass);
        assert_eq!(role_from_name("lead"), InstrumentRole::Lead);
        assert_eq!(role_from_name("arp"), InstrumentRole::Arp);
        assert_eq!(role_from_name("synth"), InstrumentRole::Lead);
        assert_eq!(role_from_name("pad"), InstrumentRole::Pad);
        assert_eq!(role_from_name("dub"), InstrumentRole::Pad);
        assert_eq!(role_from_name("chords"), InstrumentRole::Pad);
        assert_eq!(role_from_name("poly"), InstrumentRole::Pad);
    }

    #[test]
    fn role_from_name_is_case_insensitive() {
        assert_eq!(role_from_name("KICK"), InstrumentRole::Kick);
        assert_eq!(role_from_name("Hh"), InstrumentRole::Hats);
        assert_eq!(role_from_name("SubBass"), InstrumentRole::Sub);
        assert_eq!(role_from_name("Lead"), InstrumentRole::Lead);
        assert_eq!(role_from_name("SNARE"), InstrumentRole::Snare);
    }

    #[test]
    fn role_from_name_normalizes_whitespace_and_hash() {
        assert_eq!(role_from_name("  kick "), InstrumentRole::Kick);
        assert_eq!(role_from_name("#lead"), InstrumentRole::Lead);
        assert_eq!(role_from_name("  #pad  "), InstrumentRole::Pad);
    }

    #[test]
    fn role_from_name_unknown_maps_to_other() {
        assert_eq!(role_from_name("wobble"), InstrumentRole::Other);
        assert_eq!(role_from_name(""), InstrumentRole::Other);
        // Exact-match parity with routing_graph: "kick1" is NOT a kick.
        assert_eq!(role_from_name("kick1"), InstrumentRole::Other);
    }

    #[test]
    fn role_default_gain_matches_named_consts() {
        assert_eq!(role_default_gain(InstrumentRole::Kick), GAIN_KICK);
        assert_eq!(role_default_gain(InstrumentRole::Sub), GAIN_SUB);
        assert_eq!(role_default_gain(InstrumentRole::Bass), GAIN_BASS);
        assert_eq!(role_default_gain(InstrumentRole::Snare), GAIN_SNARE);
        assert_eq!(role_default_gain(InstrumentRole::Lead), GAIN_LEAD);
        assert_eq!(role_default_gain(InstrumentRole::Arp), GAIN_ARP);
        assert_eq!(role_default_gain(InstrumentRole::Pad), GAIN_PAD);
        assert_eq!(role_default_gain(InstrumentRole::Hats), GAIN_HATS);
        assert_eq!(role_default_gain(InstrumentRole::Perc), GAIN_PERC);
        assert_eq!(role_default_gain(InstrumentRole::Other), GAIN_DEFAULT);
    }

    #[test]
    fn kick_is_reference_and_highest_low_end() {
        assert_eq!(role_default_gain(InstrumentRole::Kick), 1.0);
        assert!(role_default_gain(InstrumentRole::Kick) >= role_default_gain(InstrumentRole::Sub));
        assert!(role_default_gain(InstrumentRole::Sub) >= role_default_gain(InstrumentRole::Bass));
    }

    #[test]
    fn leads_present_not_below_pads() {
        assert!(role_default_gain(InstrumentRole::Lead) > role_default_gain(InstrumentRole::Pad));
        assert!(role_default_gain(InstrumentRole::Lead) >= role_default_gain(InstrumentRole::Arp));
        assert!(role_default_gain(InstrumentRole::Arp) > role_default_gain(InstrumentRole::Pad));
    }

    #[test]
    fn all_gains_in_open_unit_range() {
        for role in ALL_ROLES {
            let g = role_default_gain(role);
            assert!(g > 0.0 && g <= 1.0, "gain {g} for {role:?} out of (0,1]");
        }
    }

    #[test]
    fn default_role_is_other() {
        assert_eq!(InstrumentRole::default(), InstrumentRole::Other);
        assert_eq!(role_default_gain(InstrumentRole::default()), GAIN_DEFAULT);
    }

    #[test]
    fn name_to_gain_end_to_end() {
        assert_eq!(role_default_gain(role_from_name("lead")), 0.92);
        assert_eq!(role_default_gain(role_from_name("kick")), 1.0);
        assert_eq!(role_default_gain(role_from_name("hh")), 0.85);
        assert_eq!(role_default_gain(role_from_name("unknown_thing")), 0.75);
    }

    #[test]
    fn role_from_name_classifies_compound_names_by_token() {
        // Descriptive corpus names (separator-delimited) classify by their first
        // matching token rather than falling back to `Other`.
        assert_eq!(role_from_name("sub_bass"), InstrumentRole::Sub);
        assert_eq!(role_from_name("mid_bass"), InstrumentRole::Bass);
        assert_eq!(role_from_name("bass_warm"), InstrumentRole::Bass);
        assert_eq!(role_from_name("club_lead"), InstrumentRole::Lead);
        assert_eq!(role_from_name("synth_lead"), InstrumentRole::Lead);
        assert_eq!(role_from_name("pad_warm"), InstrumentRole::Pad);
        assert_eq!(role_from_name("dub_stab"), InstrumentRole::Pad);
        assert_eq!(role_from_name("acid_303"), InstrumentRole::Bass);
        assert_eq!(role_from_name("hats_c"), InstrumentRole::Hats);
        assert_eq!(role_from_name("hat_o"), InstrumentRole::Hats);
        // First matching token wins (left-to-right).
        assert_eq!(role_from_name("sub-bass-warm"), InstrumentRole::Sub);
    }

    #[test]
    fn role_from_name_token_match_preserves_exact_parity() {
        // Single tokens with no separator keep exact-match parity: a trailing
        // digit does NOT split, so these stay `Other` (not Kick/Sub).
        assert_eq!(role_from_name("kick1"), InstrumentRole::Other);
        assert_eq!(role_from_name("sub808"), InstrumentRole::Other);
        // A whole-name exact alias still wins in stage 1.
        assert_eq!(role_from_name("subbass"), InstrumentRole::Sub);
    }
}
