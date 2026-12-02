//! Pure Rust Semantic Fallback Heuristic Engine for Remote VST/CLAP Plugins.
//!
//! When a thin client (Linux, mobile, or web) does not possess a proprietary commercial
//! plugin binary and no frozen `.vstem` cache is available, this engine semantically maps
//! the plugin declaration to pure Rust DSP modules (`PolySynth`, `LadderFilter`, `Eq`, `Reverb`).

use alloc::{format, string::String, vec::Vec};
use core::fmt::Debug;

/// High-level archetype category of a third-party audio plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginArchetype {
    /// Subtractive or analog-modeled polyphonic synthesizer.
    SubtractiveSynth,
    /// 4-operator / 6-operator frequency modulation synthesizer.
    FmSynth,
    /// Sample-based acoustic / hybrid rompler.
    Rompler,
    /// Multi-band parametric equalizer.
    ParametricEq,
    /// Algorithmic or convolution space reverb.
    Reverb,
    /// Dynamic range compressor or multiband upward/downward compressor.
    Compressor,
    /// Saturation, tape distortion, or wavefolder.
    Distortion,
    /// Generic audio effect / processor fallback.
    GenericFx,
}

/// Fully resolved fallback synthesis and processing plan.
#[derive(Debug, Clone, PartialEq)]
pub struct VstSemanticFallbackPlan {
    /// Original requested plugin name.
    pub original_plugin: String,
    /// Inferred archetype category.
    pub archetype: PluginArchetype,
    /// Primary fallback Rust DSP module name.
    pub primary_module: String,
    /// Secondary series processing module (e.g. `LadderFilter` for synths).
    pub secondary_module: Option<String>,
    /// Translated parameter assignments.
    pub resolved_params: Vec<(String, f32)>,
    /// Equivalent runnable `Tona` DSL snippet.
    pub tona_fallback_code: String,
}

/// Semantic fallback resolver for commercial plugins.
#[derive(Debug, Default, Clone)]
pub struct VstFallbackEngine;

impl VstFallbackEngine {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Resolves a missing plugin name and custom user parameter overrides into a fallback plan.
    #[must_use]
    pub fn resolve(
        &self,
        plugin_name: &str,
        user_params: &[(String, f32)],
    ) -> VstSemanticFallbackPlan {
        let name_lower = plugin_name.to_ascii_lowercase();

        let archetype = if name_lower.contains("serum")
            || name_lower.contains("diva")
            || name_lower.contains("sylenth")
            || name_lower.contains("spire")
            || name_lower.contains("massive")
            || name_lower.contains("vital")
            || name_lower.contains("pigments")
            || name_lower.contains("synth")
        {
            PluginArchetype::SubtractiveSynth
        } else if name_lower.contains("fm8")
            || name_lower.contains("operator")
            || name_lower.contains("dexed")
            || name_lower.contains("digitone")
            || name_lower.contains("fm")
        {
            PluginArchetype::FmSynth
        } else if name_lower.contains("kontakt")
            || name_lower.contains("nexus")
            || name_lower.contains("omnisphere")
            || name_lower.contains("keyscape")
            || name_lower.contains("sampler")
        {
            PluginArchetype::Rompler
        } else if name_lower.contains("pro-q")
            || name_lower.contains("eq")
            || name_lower.contains("equalizer")
            || name_lower.contains("kirchhoff")
        {
            PluginArchetype::ParametricEq
        } else if name_lower.contains("valhalla")
            || name_lower.contains("reverb")
            || name_lower.contains("pro-r")
            || name_lower.contains("blackhole")
            || name_lower.contains("shimmer")
        {
            PluginArchetype::Reverb
        } else if name_lower.contains("1176")
            || name_lower.contains("la-2a")
            || name_lower.contains("pro-c")
            || name_lower.contains("distressor")
            || name_lower.contains("comp")
            || name_lower.contains("ott")
        {
            PluginArchetype::Compressor
        } else if name_lower.contains("saturn")
            || name_lower.contains("trash")
            || name_lower.contains("distort")
            || name_lower.contains("drive")
            || name_lower.contains("overdrive")
        {
            PluginArchetype::Distortion
        } else {
            PluginArchetype::GenericFx
        };

        let mut resolved_params = Vec::new();
        for (k, v) in user_params {
            resolved_params.push((k.clone(), *v));
        }

        match archetype {
            PluginArchetype::SubtractiveSynth => {
                let cutoff = Self::extract_param(user_params, "cutoff").unwrap_or(2400.0);
                let resonance = Self::extract_param(user_params, "resonance").unwrap_or(0.35);
                let unison = Self::extract_param(user_params, "unison").unwrap_or(0.85);
                let cutoff_str = crate::lens::values::format_clean_number(f64::from(cutoff));

                let code = format!(
                    "PolySynth(waveform: #saw, unison: {unison:.2}, detune: 0.20).lpf(cutoff: {cutoff_str}hz, res: {resonance:.2})"
                );

                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("PolySynth"),
                    secondary_module: Some(String::from("LadderFilter")),
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::FmSynth => {
                let code = String::from(
                    "Fm(op1_ratio: 1, op2_ratio: 2, op3_ratio: 3, op4_ratio: 0.5, index: 0.65)",
                );
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Fm"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::Rompler => {
                let code =
                    String::from("ModalSynth(brightness: 0.75, damping: 0.40, structure: 0.50)");
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("ModalSynth"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::ParametricEq => {
                let code = String::from("Eq(low_gain: 0db, peak1_gain: 0db, high_gain: 0db)");
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Eq"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::Reverb => {
                let room_size = Self::extract_param(user_params, "room_size")
                    .or_else(|| Self::extract_param(user_params, "size"))
                    .unwrap_or(0.80);
                let damping = Self::extract_param(user_params, "damping").unwrap_or(0.35);

                let code = format!("Reverb(room: {room_size:.2}, damp: {damping:.2}, mix: 0.35)");
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Reverb"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::Compressor => {
                let threshold = Self::extract_param(user_params, "threshold").unwrap_or(-18.0);
                let ratio = Self::extract_param(user_params, "ratio").unwrap_or(4.0);
                let thresh_str = crate::lens::values::format_clean_number(f64::from(threshold));
                let ratio_str = crate::lens::values::format_clean_number(f64::from(ratio));

                let code = format!(
                    "Compressor(threshold: {thresh_str}db, ratio: {ratio_str}, attack: 15ms, release: 80ms)"
                );
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Compressor"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::Distortion => {
                let drive = Self::extract_param(user_params, "drive").unwrap_or(0.50);
                let code = format!("Distortion(mode: #overdrive, drive: {drive:.2})");
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Distortion"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
            PluginArchetype::GenericFx => {
                let code = String::from("Amplifier(gain: 1)");
                VstSemanticFallbackPlan {
                    original_plugin: String::from(plugin_name),
                    archetype,
                    primary_module: String::from("Amplifier"),
                    secondary_module: None,
                    resolved_params,
                    tona_fallback_code: code,
                }
            }
        }
    }

    fn extract_param(params: &[(String, f32)], key: &str) -> Option<f32> {
        params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pure_rust_vst_fallback_approximation() {
        let engine = VstFallbackEngine::new();

        // 1. Serum synth fallback
        let serum_params = vec![
            (String::from("cutoff"), 1420.0),
            (String::from("resonance"), 0.65),
            (String::from("unison"), 0.90),
        ];
        let plan = engine.resolve("Serum", &serum_params);
        assert_eq!(plan.archetype, PluginArchetype::SubtractiveSynth);
        assert_eq!(plan.primary_module, "PolySynth");
        assert_eq!(plan.secondary_module, Some(String::from("LadderFilter")));
        assert_eq!(
            plan.tona_fallback_code,
            "PolySynth(waveform: #saw, unison: 0.90, detune: 0.20).lpf(cutoff: 1420hz, res: 0.65)"
        );

        // 2. Valhalla Vintage Verb fallback
        let reverb_params = vec![(String::from("size"), 0.92)];
        let reverb_plan = engine.resolve("ValhallaVintageVerb", &reverb_params);
        assert_eq!(reverb_plan.archetype, PluginArchetype::Reverb);
        assert_eq!(reverb_plan.primary_module, "Reverb");
        assert!(reverb_plan.tona_fallback_code.contains("room: 0.92"));

        // 3. FabFilter Pro-Q3 fallback
        let eq_plan = engine.resolve("FabFilter Pro-Q3", &[]);
        assert_eq!(eq_plan.archetype, PluginArchetype::ParametricEq);
        assert_eq!(eq_plan.primary_module, "Eq");

        // Every archetype's generated Tona snippet must compile cleanly with 0 diagnostics.
        for plugin in [
            "Serum",
            "FM8",
            "Kontakt",
            "FabFilter Pro-Q3",
            "ValhallaVintageVerb",
            "UA 1176",
            "FabFilter Saturn",
            "UnknownUtilityPlugin",
        ] {
            let p = engine.resolve(plugin, &serum_params);
            let script = format!(
                r#"bpm: 120
inst = {}
"#,
                p.tona_fallback_code
            );
            let res = crate::compile(&script);
            assert!(
                res.diagnostics.is_empty(),
                "Fallback for '{plugin}' (`{}`) emitted diagnostics: {:?}",
                p.tona_fallback_code,
                res.diagnostics
            );
        }
    }
}
