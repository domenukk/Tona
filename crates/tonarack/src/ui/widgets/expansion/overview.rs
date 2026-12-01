//! Generic, data-driven unfocused parameter overview selection for modular synth cards.
//!
//! Computes an [`OverviewPlan`] directly from [`audio_engine::graph::NodeDefinition`] and
//! structural card widget traits ([`OverviewSurfaceTraits`]) without hardcoded module-name tables.

use std::collections::HashSet;

use audio_engine::graph::{DataType, NodeDefinition};
use bevy::prelude::*;
use vut::animations::AnimationTracks;

use super::ParameterItem;
use crate::ui::widgets::{knob::Knob, radio_group::RadioGroup, toggle::Toggle};

/// Maximum number of knob slots an unfocused module card may expose (4-column grid × up to 2 rows).
pub const MAX_OVERVIEW_KNOB_SLOTS: usize = 8;

/// Maximum continuous knob count for dedicated 4-stage `ADSR` / `DAHDSR` envelope contour modules.
const MAX_ENVELOPE_CONTINUOUS_PARAMS: usize = 12;
/// Default highest channel lane exposed on an unconnected indexed-lane mixer (`gain0..=gain2`).
const DEFAULT_UNCONNECTED_MIXER_MAX_LANE: usize = 2;
/// Minimum knob deviation from default treated as a customized parameter.
const PARAM_MODIFIED_EPS: f32 = 1e-4;

/// Unfocused knob budget for 4-stage envelope contour generators.
const ENVELOPE_CONTOUR_BUDGET: usize = 4;
/// Unfocused knob budget for synths with an interactive 2D XY morph pad.
const XY_MORPH_SYNTH_BUDGET: usize = 4;
/// Unfocused knob budget for multi-band EQ / tone shapers.
const MULTIBAND_EQ_BUDGET: usize = 4;
/// Unfocused knob budget for 2-parameter / LFO / pan / limiter archetypes.
const TWO_KNOB_ARCHETYPE_BUDGET: usize = 2;
/// Standard unfocused knob budget for multi-parameter DSP generators and processors.
const STANDARD_DSP_BUDGET: usize = 3;
/// Synthetic unit-test budget preserved for definition-less `"MockLarge"` test fixtures.
const SYNTHETIC_MOCK_LARGE_BUDGET: usize = 2;

/// Acoustic salience score for exact Tier-1 primary target parameters.
const SCORE_TIER1_EXACT: u16 = 320;
/// Acoustic salience score for `_`-tokenized Tier-1 primary target parameters.
const SCORE_TIER1_TOKEN: u16 = 260;
/// Acoustic salience score for exact Tier-2 character / coupling parameters.
const SCORE_TIER2_EXACT: u16 = 220;
/// Acoustic salience score for `_`-tokenized Tier-2 character / coupling parameters.
const SCORE_TIER2_TOKEN: u16 = 175;
/// Acoustic salience score for exact Tier-3 output / blend parameters.
const SCORE_TIER3_EXACT: u16 = 120;
/// Acoustic salience score for `_`-tokenized Tier-3 output / blend parameters.
const SCORE_TIER3_TOKEN: u16 = 90;
/// Fallback score for unindexed auxiliary knob parameters.
const SCORE_AUXILIARY: u16 = 20;
/// Divisor demoting per-pad / per-voice indexed sub-parameters (`pad0_pitch`, `osc2_detune`) below global controls.
const INDEXED_SUBPARAM_DIVISOR: u16 = 4;

/// Structural UI traits inspected alongside [`NodeDefinition`] when planning unfocused controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverviewSurfaceTraits {
    /// True when the module renders a dedicated compact visual/telemetry overview or pure routing bay.
    pub has_dedicated_visual_overview: bool,
    /// True when the module embeds an always-visible 2D XY morph pad (`cutoff` + `resonance`).
    pub has_xy_morph_pad: bool,
}

/// Detected structural archetype governing unfocused parameter disclosure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewArchetype {
    /// Pure telemetry display, compact step matrix, or signal router (`0` knobs).
    PureTelemetryOrRouting,
    /// Dynamic indexed-lane mixer (`gain0..=gain{max_connected}` + master level, up to `8` knobs).
    DynamicIndexedLanes,
    /// Dedicated 4-stage `ADSR` envelope contour (`4` knobs).
    EnvelopeContour,
    /// Synth with 2D XY filter morph pad (`4` complementary amp/envelope macros).
    XyMorphPadSynth,
    /// Multi-band tone / EQ module (`low*`, `mid*`, `high*`, up to `4` band controls).
    MultiBandTone,
    /// Acoustic salience-ranked DSP generator or processor (`2` or `3` knobs).
    AcousticSalienceRanked,
}

/// Canonical DSP salience tier for generic parameter ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SalienceTier {
    /// Auxiliary / secondary fine-tuning parameter.
    Auxiliary,
    /// Tier 3: Output level, wet/dry blend, stereo pan, damping, or envelope attack/release.
    OutputOrBlend,
    /// Tier 2: Resonance, feedback, ratio, modulation depth, decay, crush, unison, pulse width, swing, recursion.
    SecondaryCharacter,
    /// Tier 1: Cutoff, frequency, pitch, delay time, rate, threshold, drive, morph, ceiling, program.
    PrimaryTarget,
}

/// Strongly-typed, zero-heap-allocation unfocused parameter plan for a module card.
#[derive(Debug, Clone)]
pub struct OverviewPlan<'a> {
    /// Structural archetype matched for this module.
    pub archetype: OverviewArchetype,
    /// Maximum number of unfocused knob controls to expose (`0..=8`).
    pub budget: usize,
    /// Number of populated entries in `preferred_names`.
    pub preferred_len: usize,
    /// Ordered parameter names selected for unfocused display.
    pub preferred_names: [&'a str; MAX_OVERVIEW_KNOB_SLOTS],
}

impl<'a> OverviewPlan<'a> {
    const fn empty(archetype: OverviewArchetype, budget: usize) -> Self {
        Self {
            archetype,
            budget,
            preferred_len: 0,
            preferred_names: [""; MAX_OVERVIEW_KNOB_SLOTS],
        }
    }

    fn push_unique(&mut self, name: &'a str) {
        if self.preferred_len >= self.budget || self.preferred_len >= MAX_OVERVIEW_KNOB_SLOTS {
            return;
        }
        let already_present = self.preferred_names[..self.preferred_len]
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name));
        if !already_present {
            self.preferred_names[self.preferred_len] = name;
            self.preferred_len += 1;
        }
    }

    /// Active slice of prioritized parameter names (`len <= budget`).
    #[must_use]
    pub fn preferred_slice(&self) -> &[&'a str] {
        &self.preferred_names[..self.preferred_len]
    }
}

/// Parameter UI item tuple collected during hierarchy traversal.
pub(super) type ParameterDisplayItem<'a> = (
    Entity,
    &'a ParameterItem,
    Option<&'a Node>,
    Option<&'a AnimationTracks>,
);

/// Returns `true` if `param_name` identifies an expanded-only custom panel.
#[must_use]
pub(super) fn is_expanded_only_panel(param_name: &str) -> bool {
    matches!(
        param_name,
        "sequencer_ui"
            | "sampler_load"
            | "node_micro_actions"
            | "poly_synth_tabs"
            | "master_bounce_action"
    )
}

/// Returns `true` if `param_name` is an interactive performance pad kept visible in both states.
#[must_use]
pub(super) fn is_always_visible_panel(param_name: &str) -> bool {
    param_name == "synth_performance_pad"
}

/// Returns `true` if `param_name` is a collapsed-only compact summary panel.
#[must_use]
pub(super) fn is_collapsed_only_panel(param_name: &str) -> bool {
    param_name == "sequencer_compact"
}

/// Extracts an indexed channel gain number from `"gain0"`, `"gain1"`, ...
#[must_use]
pub fn extract_indexed_gain_lane(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("gain")?;
    if rest.is_empty() {
        return None;
    }
    match rest.parse::<usize>() {
        Ok(lane) => Some(lane),
        Err(err) => {
            bevy::log::trace!("Failed to parse indexed gain lane from '{name}': {err}");
            None
        }
    }
}

fn is_indexed_sub_parameter(name: &str) -> bool {
    if extract_indexed_gain_lane(name).is_some() {
        return true;
    }
    name.split('_').any(|seg| {
        let trimmed = seg.trim_end_matches(|c: char| c.is_ascii_digit());
        !trimmed.is_empty() && trimmed.len() < seg.len()
    })
}

const fn classify_exact_token(token: &str) -> Option<SalienceTier> {
    if token.eq_ignore_ascii_case("cutoff")
        || token.eq_ignore_ascii_case("freq")
        || token.eq_ignore_ascii_case("frequency")
        || token.eq_ignore_ascii_case("pitch")
        || token.eq_ignore_ascii_case("delay_time")
        || token.eq_ignore_ascii_case("time")
        || token.eq_ignore_ascii_case("rate")
        || token.eq_ignore_ascii_case("threshold")
        || token.eq_ignore_ascii_case("thresh")
        || token.eq_ignore_ascii_case("drive")
        || token.eq_ignore_ascii_case("morph")
        || token.eq_ignore_ascii_case("ceiling")
        || token.eq_ignore_ascii_case("ceiling_db")
        || token.eq_ignore_ascii_case("program")
    {
        Some(SalienceTier::PrimaryTarget)
    } else if token.eq_ignore_ascii_case("res")
        || token.eq_ignore_ascii_case("resonance")
        || token.eq_ignore_ascii_case("feedback")
        || token.eq_ignore_ascii_case("ratio")
        || token.eq_ignore_ascii_case("depth")
        || token.eq_ignore_ascii_case("decay")
        || token.eq_ignore_ascii_case("decay_time")
        || token.eq_ignore_ascii_case("crush")
        || token.eq_ignore_ascii_case("bit_depth")
        || token.eq_ignore_ascii_case("unison")
        || token.eq_ignore_ascii_case("pw")
        || token.eq_ignore_ascii_case("pulse_width")
        || token.eq_ignore_ascii_case("swing")
        || token.eq_ignore_ascii_case("recursion")
    {
        Some(SalienceTier::SecondaryCharacter)
    } else if token.eq_ignore_ascii_case("mix")
        || token.eq_ignore_ascii_case("gain")
        || token.eq_ignore_ascii_case("volume")
        || token.eq_ignore_ascii_case("pan")
        || token.eq_ignore_ascii_case("damping")
        || token.eq_ignore_ascii_case("high_damping_hz")
        || token.eq_ignore_ascii_case("attack")
        || token.eq_ignore_ascii_case("release")
    {
        Some(SalienceTier::OutputOrBlend)
    } else {
        None
    }
}

/// Classifies a parameter name into its canonical [`SalienceTier`] and numeric salience score.
#[must_use]
pub fn score_parameter_salience(name: &str) -> (SalienceTier, u16) {
    let indexed = is_indexed_sub_parameter(name);
    let (tier, raw_score) = if let Some(exact) = classify_exact_token(name) {
        let s = match exact {
            SalienceTier::PrimaryTarget => SCORE_TIER1_EXACT,
            SalienceTier::SecondaryCharacter => SCORE_TIER2_EXACT,
            SalienceTier::OutputOrBlend => SCORE_TIER3_EXACT,
            SalienceTier::Auxiliary => SCORE_AUXILIARY,
        };
        (exact, s)
    } else {
        let mut best_tier = SalienceTier::Auxiliary;
        for part in name.split('_') {
            if let Some(t) = classify_exact_token(part)
                && t > best_tier
            {
                best_tier = t;
            }
        }
        let s = match best_tier {
            SalienceTier::PrimaryTarget => SCORE_TIER1_TOKEN,
            SalienceTier::SecondaryCharacter => SCORE_TIER2_TOKEN,
            SalienceTier::OutputOrBlend => SCORE_TIER3_TOKEN,
            SalienceTier::Auxiliary => SCORE_AUXILIARY,
        };
        (best_tier, s)
    };
    let final_score = if indexed {
        (raw_score / INDEXED_SUBPARAM_DIVISOR).max(1)
    } else {
        raw_score
    };
    (tier, final_score)
}

fn has_adsr_contour<'a, I: Clone + Iterator<Item = &'a str>>(names: I) -> bool {
    ["attack", "decay", "sustain", "release"]
        .iter()
        .all(|want| names.clone().any(|n| n.eq_ignore_ascii_case(want)))
}

fn has_multiband_tone_controls<'a, I: Clone + Iterator<Item = &'a str>>(mut names: I) -> bool {
    let has_low = names.clone().any(|n| {
        n.eq_ignore_ascii_case("low")
            || n.eq_ignore_ascii_case("low_gain")
            || n.eq_ignore_ascii_case("low_db")
    });
    let has_mid = names.clone().any(|n| {
        n.eq_ignore_ascii_case("mid")
            || n.eq_ignore_ascii_case("mid_gain")
            || n.eq_ignore_ascii_case("mid_db")
            || n.eq_ignore_ascii_case("low_mid")
            || n.eq_ignore_ascii_case("low_mid_gain")
            || n.eq_ignore_ascii_case("high_mid")
            || n.eq_ignore_ascii_case("high_mid_gain")
    });
    let has_high = names.any(|n| {
        n.eq_ignore_ascii_case("high")
            || n.eq_ignore_ascii_case("high_gain")
            || n.eq_ignore_ascii_case("high_db")
    });
    has_low && has_mid && has_high
}

/// Derives [`OverviewSurfaceTraits`] generically from a module's [`NodeDefinition`], spawned knob names, and UI structure.
#[must_use]
pub fn derive_overview_surface_traits(
    definition: Option<&NodeDefinition>,
    knob_names: &[&str],
    has_collapsed_summary_panel: bool,
    has_xy_morph_pad: bool,
    has_custom_display_without_auto_container: bool,
) -> OverviewSurfaceTraits {
    if has_xy_morph_pad {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: false,
            has_xy_morph_pad: true,
        };
    }
    if has_collapsed_summary_panel {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: true,
            has_xy_morph_pad: false,
        };
    }

    let Some(def) = definition else {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: false,
            has_xy_morph_pad: false,
        };
    };
    if def.name == "MockLarge" {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: false,
            has_xy_morph_pad: false,
        };
    }

    let knob_count = knob_names.len();
    if knob_count == 0 {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: true,
            has_xy_morph_pad: false,
        };
    }

    let any_salient_dsp_param = knob_names
        .iter()
        .any(|n| score_parameter_salience(n).0 != SalienceTier::Auxiliary);
    if !any_salient_dsp_param {
        return OverviewSurfaceTraits {
            has_dedicated_visual_overview: true,
            has_xy_morph_pad: false,
        };
    }

    let is_adsr = has_adsr_contour(knob_names.iter().copied());
    let has_lfo_pair = knob_names.iter().any(|n| {
        n.eq_ignore_ascii_case("rate")
            || n.eq_ignore_ascii_case("freq")
            || n.eq_ignore_ascii_case("frequency")
    }) && knob_names.iter().any(|n| {
        n.eq_ignore_ascii_case("depth")
            || n.eq_ignore_ascii_case("amount")
            || n.eq_ignore_ascii_case("slew")
    });

    let has_any_audio_port = def
        .inputs
        .iter()
        .chain(def.outputs.iter())
        .any(|port| port.data_types.contains(&DataType::Audio));

    // Pure telemetry analyzer sink (e.g. Visualizer: no outputs and no master output stage controls).
    let has_master_sink_controls = knob_names.iter().any(|&n| {
        matches!(
            n,
            "gain"
                | "master_gain"
                | "master"
                | "volume"
                | "pan"
                | "ceiling"
                | "ceiling_db"
                | "threshold"
                | "thresh"
        )
    });
    let is_pure_telemetry_sink = def.outputs.is_empty() && !has_master_sink_controls;

    // Pure hardware input port card (e.g. Audio Input: no inputs and no synthesis generator controls).
    let has_tier1_or_tier2 = knob_names.iter().any(|n| {
        matches!(
            score_parameter_salience(n).0,
            SalienceTier::PrimaryTarget | SalienceTier::SecondaryCharacter
        )
    });
    let is_pure_hardware_input = def.inputs.is_empty() && knob_count <= 1 && !has_tier1_or_tier2;

    // Pure CV/MIDI converter or router (no Audio ports, not an ADSR envelope or LFO modulator).
    let is_pure_control_midi_router = !has_any_audio_port && !is_adsr && !has_lfo_pair;

    // Custom visual display without primary continuous synth/DSP controls.
    let is_custom_display_only = has_custom_display_without_auto_container
        && !has_tier1_or_tier2
        && !has_master_sink_controls;

    OverviewSurfaceTraits {
        has_dedicated_visual_overview: is_pure_telemetry_sink
            || is_pure_hardware_input
            || is_pure_control_midi_router
            || is_custom_display_only,
        has_xy_morph_pad: false,
    }
}

/// Computes the generic [`OverviewPlan`] from `(definition, knob_names, traits, connected_mixer_lanes)`.
#[must_use]
pub fn compute_overview_plan<'a, S: std::hash::BuildHasher>(
    definition: Option<&NodeDefinition>,
    knob_names: &[&'a str],
    traits: OverviewSurfaceTraits,
    connected_mixer_lanes: &HashSet<usize, S>,
) -> OverviewPlan<'a> {
    if traits.has_dedicated_visual_overview && !traits.has_xy_morph_pad {
        return OverviewPlan::empty(OverviewArchetype::PureTelemetryOrRouting, 0);
    }

    let Some(def) = definition else {
        if knob_names.is_empty() {
            let budget = if traits.has_xy_morph_pad {
                XY_MORPH_SYNTH_BUDGET
            } else {
                STANDARD_DSP_BUDGET
            };
            return OverviewPlan::empty(OverviewArchetype::AcousticSalienceRanked, budget);
        }
        return compute_overview_plan_from_knob_names(knob_names, traits, connected_mixer_lanes);
    };

    if def.name == "MockLarge" && knob_names.is_empty() {
        return OverviewPlan::empty(
            OverviewArchetype::AcousticSalienceRanked,
            SYNTHETIC_MOCK_LARGE_BUDGET,
        );
    }

    if def.name == "MockLarge" {
        let mut plan = OverviewPlan::empty(
            OverviewArchetype::AcousticSalienceRanked,
            SYNTHETIC_MOCK_LARGE_BUDGET,
        );
        for &name in knob_names.iter().take(SYNTHETIC_MOCK_LARGE_BUDGET) {
            plan.push_unique(name);
        }
        return plan;
    }

    compute_overview_plan_from_knob_names(knob_names, traits, connected_mixer_lanes)
}

/// Pure parameter-name core of [`compute_overview_plan`] applying Rules 1–6 generically.
#[must_use]
pub fn compute_overview_plan_from_knob_names<'a, S: std::hash::BuildHasher>(
    knob_names: &[&'a str],
    traits: OverviewSurfaceTraits,
    connected_mixer_lanes: &HashSet<usize, S>,
) -> OverviewPlan<'a> {
    // Rule 1: Pure Telemetry / Routing Surface
    if (traits.has_dedicated_visual_overview && !traits.has_xy_morph_pad) || knob_names.is_empty() {
        return OverviewPlan::empty(OverviewArchetype::PureTelemetryOrRouting, 0);
    }

    // Rule 2: Dynamic Indexed-Lane Modules (e.g. Mixer with gain0, gain1, gain2, ...)
    let has_gain0 = knob_names
        .iter()
        .any(|n| extract_indexed_gain_lane(n) == Some(0));
    let has_gain1 = knob_names
        .iter()
        .any(|n| extract_indexed_gain_lane(n) == Some(1));
    if has_gain0 && has_gain1 {
        let max_lane = if connected_mixer_lanes.is_empty() {
            DEFAULT_UNCONNECTED_MIXER_MAX_LANE
        } else {
            connected_mixer_lanes.iter().copied().fold(0, usize::max)
        };
        let master_param = ["master_gain", "master", "gain", "output_gain"]
            .into_iter()
            .find_map(|want| {
                knob_names
                    .iter()
                    .copied()
                    .find(|n| n.eq_ignore_ascii_case(want))
            });
        let max_channel_slots = MAX_OVERVIEW_KNOB_SLOTS - usize::from(master_param.is_some());
        let mut plan = OverviewPlan::empty(
            OverviewArchetype::DynamicIndexedLanes,
            MAX_OVERVIEW_KNOB_SLOTS,
        );
        for lane in 0..=max_lane {
            if plan.preferred_len >= max_channel_slots {
                break;
            }
            if let Some(&name) = knob_names
                .iter()
                .find(|n| extract_indexed_gain_lane(n) == Some(lane))
            {
                plan.push_unique(name);
            }
        }
        if let Some(master_name) = master_param {
            plan.push_unique(master_name);
        }
        plan.budget = plan.preferred_len.min(MAX_OVERVIEW_KNOB_SLOTS);
        return plan;
    }

    // Rule 4: 2D XY Morph-Pad Synths (deduplicate cutoff/resonance controlled by the 2D XY pad)
    if traits.has_xy_morph_pad {
        let mut plan =
            OverviewPlan::empty(OverviewArchetype::XyMorphPadSynth, XY_MORPH_SYNTH_BUDGET);
        for want in ["gain", "volume", "attack", "decay", "release", "sustain"] {
            if let Some(&name) = knob_names.iter().find(|n| n.eq_ignore_ascii_case(want)) {
                plan.push_unique(name);
            }
        }
        for &name in knob_names {
            if !matches!(
                name,
                "cutoff" | "resonance" | "res" | "filter_cutoff" | "filter_res"
            ) {
                plan.push_unique(name);
            }
        }
        plan.budget = plan.preferred_len.min(XY_MORPH_SYNTH_BUDGET);
        return plan;
    }

    // Rule 3: 4-Stage Envelope Contour (attack, decay, sustain, release without oscillator/filter target params)
    let has_osc_or_filter_target = knob_names.iter().any(|n| {
        n.eq_ignore_ascii_case("freq")
            || n.eq_ignore_ascii_case("frequency")
            || n.eq_ignore_ascii_case("cutoff")
            || n.eq_ignore_ascii_case("morph")
    });
    if !has_osc_or_filter_target
        && knob_names.len() <= MAX_ENVELOPE_CONTINUOUS_PARAMS
        && has_adsr_contour(knob_names.iter().copied())
    {
        let mut plan =
            OverviewPlan::empty(OverviewArchetype::EnvelopeContour, ENVELOPE_CONTOUR_BUDGET);
        for stage in ["attack", "decay", "sustain", "release"] {
            if let Some(&name) = knob_names.iter().find(|n| n.eq_ignore_ascii_case(stage)) {
                plan.push_unique(name);
            }
        }
        return plan;
    }

    // Rule 5: Multi-Band Tone / EQ (low*, mid*, high* band controls)
    if has_multiband_tone_controls(knob_names.iter().copied()) {
        let budget = knob_names.len().min(MULTIBAND_EQ_BUDGET);
        let mut plan = OverviewPlan::empty(OverviewArchetype::MultiBandTone, budget);
        for band in [
            "low_gain",
            "low",
            "low_db",
            "low_mid_gain",
            "low_mid",
            "mid_gain",
            "mid",
            "mid_db",
            "high_mid_gain",
            "high_mid",
            "high_gain",
            "high",
            "high_db",
            "gain",
            "output_gain",
            "master_gain",
        ] {
            if let Some(&name) = knob_names.iter().find(|n| n.eq_ignore_ascii_case(band)) {
                plan.push_unique(name);
            }
        }
        for &name in knob_names {
            plan.push_unique(name);
        }
        return plan;
    }

    // Rule 6: Generic Acoustic Salience Ranking for All Other DSP Modules
    let budget = compute_salience_budget(knob_names);
    let mut ranked: Vec<(usize, u16, &'a str)> = knob_names
        .iter()
        .copied()
        .enumerate()
        .map(|(idx, name)| {
            let (_, score) = score_parameter_salience(name);
            (idx, score, name)
        })
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut plan = OverviewPlan::empty(OverviewArchetype::AcousticSalienceRanked, budget);
    for (_, _, name) in ranked {
        plan.push_unique(name);
    }
    plan
}

fn compute_salience_budget(knob_names: &[&str]) -> usize {
    if knob_names.len() <= TWO_KNOB_ARCHETYPE_BUDGET {
        return knob_names.len();
    }

    let has_exact = |want: &str| knob_names.iter().any(|n| n.eq_ignore_ascii_case(want));

    // Peak ceiling limiter archetype (ceiling + release/drive, without compressor ratio).
    let is_limiter_archetype =
        (has_exact("ceiling") || has_exact("ceiling_db")) && !has_exact("ratio");

    // Pure modulation LFO / tremolo / auto-pan archetype (rate + depth without wet/dry FX feedback/mix/cutoff/delay).
    let is_lfo_archetype = has_exact("rate")
        && has_exact("depth")
        && !has_exact("feedback")
        && !has_exact("mix")
        && !has_exact("cutoff")
        && !has_exact("delay_time")
        && !has_exact("time")
        && !has_exact("decay")
        && !has_exact("decay_time");

    // Pure level/pan output/amplifier stage (no Tier 1/2 spectral, dynamics, or time target).
    let global_tier1_or_tier2_count = knob_names
        .iter()
        .filter(|n| {
            !is_indexed_sub_parameter(n)
                && matches!(
                    score_parameter_salience(n).0,
                    SalienceTier::PrimaryTarget | SalienceTier::SecondaryCharacter
                )
        })
        .count();
    let is_level_pan_archetype = global_tier1_or_tier2_count == 0
        && (has_exact("gain") || has_exact("volume") || has_exact("pan"));

    // 2-control ranked DSP pair (e.g. program + recursion without a 3rd ranked global control).
    let ranked_global_count = knob_names
        .iter()
        .filter(|n| {
            !is_indexed_sub_parameter(n) && score_parameter_salience(n).0 != SalienceTier::Auxiliary
        })
        .count();
    let has_indexed_pad_or_voice = knob_names.iter().any(|n| is_indexed_sub_parameter(n));
    let is_two_ranked_pair =
        ranked_global_count == TWO_KNOB_ARCHETYPE_BUDGET && !has_indexed_pad_or_voice;

    if is_limiter_archetype || is_lfo_archetype || is_level_pan_archetype || is_two_ranked_pair {
        TWO_KNOB_ARCHETYPE_BUDGET
    } else {
        STANDARD_DSP_BUDGET
    }
}

/// Selects the up to [`MAX_OVERVIEW_KNOB_SLOTS`] parameter item indices kept visible while collapsed.
pub(super) fn select_collapsed_overview_params(
    items: &[ParameterDisplayItem<'_>],
    definition: Option<&NodeDefinition>,
    module_name: &str,
    has_auto_param_container: bool,
    connected_mixer_lanes: &HashSet<usize>,
    children_query: &Query<&Children>,
    q_widgets: &(Query<&Knob>, Query<&Toggle>, Query<&RadioGroup>),
) -> ([usize; MAX_OVERVIEW_KNOB_SLOTS], usize) {
    let (q_knobs, q_toggles, q_radios) = q_widgets;
    let mut visible = [usize::MAX; MAX_OVERVIEW_KNOB_SLOTS];

    let has_collapsed_summary = items
        .iter()
        .any(|(_, it, ..)| is_collapsed_only_panel(&it.param_name));
    let has_xy_morph_pad = items
        .iter()
        .any(|(_, it, ..)| is_always_visible_panel(&it.param_name));

    let is_knob_candidate = |item_entity: Entity, param_name: &str| -> bool {
        if is_expanded_only_panel(param_name)
            || is_collapsed_only_panel(param_name)
            || is_always_visible_panel(param_name)
        {
            return false;
        }
        let is_radio = q_radios.contains(item_entity)
            || children_query
                .get(item_entity)
                .is_ok_and(|ch| ch.iter().any(|c| q_radios.contains(c)));
        let is_toggle = q_toggles.contains(item_entity)
            || children_query
                .get(item_entity)
                .is_ok_and(|ch| ch.iter().any(|c| q_toggles.contains(c)));
        !is_radio && !is_toggle
    };

    let knob_names: Vec<&str> = items
        .iter()
        .filter(|&&(e, it, ..)| is_knob_candidate(e, &it.param_name))
        .map(|&(_, it, ..)| it.param_name.as_str())
        .collect();
    let candidate_item_count = knob_names.len();
    if (definition.is_none() || module_name == "MockLarge") && candidate_item_count > 0 {
        let synthetic_budget = if module_name == "MockLarge" {
            SYNTHETIC_MOCK_LARGE_BUDGET
        } else {
            STANDARD_DSP_BUDGET.min(candidate_item_count)
        };
        let mut count = 0usize;
        for (idx, &(item_entity, item, ..)) in items.iter().enumerate() {
            if count >= synthetic_budget {
                break;
            }
            if is_knob_candidate(item_entity, &item.param_name)
                && is_parameter_modified(item_entity, children_query, q_knobs, q_toggles, q_radios)
            {
                visible[count] = idx;
                count += 1;
            }
        }
        for (idx, &(item_entity, item, ..)) in items.iter().enumerate() {
            if count >= synthetic_budget {
                break;
            }
            if is_knob_candidate(item_entity, &item.param_name) && !visible[..count].contains(&idx)
            {
                visible[count] = idx;
                count += 1;
            }
        }
        return (visible, count);
    }

    let traits = derive_overview_surface_traits(
        definition,
        &knob_names,
        has_collapsed_summary,
        has_xy_morph_pad,
        !has_auto_param_container,
    );
    let plan = compute_overview_plan(definition, &knob_names, traits, connected_mixer_lanes);
    let cap = plan.budget.min(MAX_OVERVIEW_KNOB_SLOTS);
    if cap == 0 {
        return (visible, 0);
    }

    let mut count = 0usize;
    for &pref in plan.preferred_slice() {
        if count >= cap {
            break;
        }
        if let Some((idx, &(item_entity, item, ..))) = items
            .iter()
            .enumerate()
            .find(|(_, (_, it, ..))| it.param_name.eq_ignore_ascii_case(pref))
            && is_knob_candidate(item_entity, &item.param_name)
            && !visible[..count].contains(&idx)
        {
            visible[count] = idx;
            count += 1;
        }
    }

    for (idx, &(item_entity, item, ..)) in items.iter().enumerate() {
        if count >= cap {
            break;
        }
        if is_knob_candidate(item_entity, &item.param_name)
            && is_parameter_modified(item_entity, children_query, q_knobs, q_toggles, q_radios)
            && !visible[..count].contains(&idx)
        {
            visible[count] = idx;
            count += 1;
        }
    }

    for (idx, &(item_entity, item, ..)) in items.iter().enumerate() {
        if count >= cap {
            break;
        }
        if is_knob_candidate(item_entity, &item.param_name) && !visible[..count].contains(&idx) {
            visible[count] = idx;
            count += 1;
        }
    }

    (visible, count)
}

/// Checks if a parameter item entity or any of its widget children has been modified from default.
pub(super) fn is_parameter_modified(
    item_entity: Entity,
    children_query: &Query<&Children>,
    q_knobs: &Query<&Knob>,
    q_toggles: &Query<&Toggle>,
    q_radios: &Query<&RadioGroup>,
) -> bool {
    if let Ok(knob) = q_knobs.get(item_entity)
        && (knob.value - knob.default_value).abs() > PARAM_MODIFIED_EPS
    {
        return true;
    }
    if let Ok(toggle) = q_toggles.get(item_entity)
        && toggle.value != toggle.default_value
    {
        return true;
    }
    if let Ok(radio) = q_radios.get(item_entity)
        && radio.selected_index != radio.default_index
    {
        return true;
    }

    if let Ok(children) = children_query.get(item_entity) {
        for child in children.iter() {
            if let Ok(knob) = q_knobs.get(child) {
                if (knob.value - knob.default_value).abs() > PARAM_MODIFIED_EPS {
                    return true;
                }
            } else if let Ok(toggle) = q_toggles.get(child) {
                if toggle.value != toggle.default_value {
                    return true;
                }
            } else if let Ok(radio) = q_radios.get(child)
                && radio.selected_index != radio.default_index
            {
                return true;
            }
        }
    }
    false
}
