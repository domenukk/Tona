//! Track template save/load system for Tona DAW.
//!
//! Provides data structures and functions to capture, serialize, and restore
//! complete track configurations including module chains, send routing, and
//! main I/O routing. Ships with built-in templates for common track types.

use serde::{Deserialize, Serialize};

/// Represents a single module in a track's signal chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplateModule {
    /// Module type name (e.g., "Synth", "Compressor", "EQ").
    pub module_type: String,
    /// Serialized parameter values as key-value pairs.
    pub parameters: serde_json::Value,
    /// Whether this module is bypassed.
    pub bypassed: bool,
}

/// Represents a send/aux routing from a track.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TemplateSend {
    /// Target bus name (e.g., "Reverb Bus", "Delay Bus").
    pub target: String,
    /// Send level (0.0 to 1.0).
    pub level: f32,
    /// Whether this send is pre-fader.
    pub pre_fader: bool,
}

/// Routing configuration for a track template.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplateRouting {
    /// Input source description.
    pub input: String,
    /// Output destination description.
    pub output: String,
    /// Sidechain source, if any.
    pub sidechain: Option<String>,
}

/// A complete track template that captures a track's configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackTemplate {
    /// Template name.
    pub name: String,
    /// Template category for organization.
    pub category: String,
    /// Human-readable description.
    pub description: String,
    /// The ordered chain of modules (instruments + effects).
    pub modules: Vec<TemplateModule>,
    /// Send/aux routing.
    pub sends: Vec<TemplateSend>,
    /// Main routing configuration.
    pub routing: TemplateRouting,
}

/// Serializes a track template to a pretty-printed JSON string.
/// # Errors
///
/// Returns an error if serialization fails.
pub fn save_template(template: &TrackTemplate) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(template)
}

/// Deserializes a track template from a JSON string.
/// # Errors
///
/// Returns an error if deserialization fails.
pub fn load_template(json: &str) -> Result<TrackTemplate, serde_json::Error> {
    serde_json::from_str(json)
}

/// Returns the list of built-in template definitions.
///
/// Includes templates for common track types: Basic Synth, Drum Bus,
/// Vocal Chain, DJ Deck, and Mastering.
#[must_use]
pub fn builtin_templates() -> Vec<TrackTemplate> {
    vec![
        basic_synth_template(),
        drum_bus_template(),
        vocal_chain_template(),
        dj_deck_template(),
        mastering_template(),
    ]
}

#[derive(Debug, Clone, Serialize)]
struct SynthTemplateParams {
    waveform: &'static str,
    filter_cutoff: f64,
    filter_resonance: f64,
    attack: f64,
    decay: f64,
    sustain: f64,
    release: f64,
}

#[derive(Debug, Clone, Serialize)]
struct EqTemplateParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    high_pass_freq: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    high_pass_enabled: Option<bool>,
    low_gain: f64,
    mid_gain: f64,
    high_gain: f64,
    low_freq: f64,
    mid_freq: f64,
    high_freq: f64,
}

#[derive(Debug, Clone, Serialize)]
struct CompressorTemplateParams {
    threshold: f64,
    ratio: f64,
    attack_ms: f64,
    release_ms: f64,
    makeup_gain: f64,
}

#[derive(Debug, Clone, Serialize)]
struct LimiterTemplateParams {
    ceiling: f64,
    release_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    lookahead_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
struct DeEsserTemplateParams {
    frequency: f64,
    threshold: f64,
    range: f64,
    bandwidth: f64,
}

#[derive(Debug, Clone, Serialize)]
struct DjDeckTemplateParams {
    pitch: f64,
    tempo_sync: bool,
    loop_length: u32,
    cue_point: f64,
    playback_speed: f64,
}

#[derive(Debug, Clone, Serialize)]
struct DjEqTemplateParams {
    low: f64,
    mid: f64,
    high: f64,
    low_kill: bool,
    mid_kill: bool,
    high_kill: bool,
}

#[derive(Debug, Clone, Serialize)]
struct DjFxTemplateParams {
    effect_type: &'static str,
    wet_dry: f64,
    param1: f64,
    param2: f64,
    beat_sync: bool,
}

#[derive(Debug, Clone, Serialize)]
struct MultibandBandTemplateParams {
    freq: f64,
    threshold: f64,
    ratio: f64,
    attack_ms: f64,
    release_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
struct MultibandCompressorTemplateParams {
    bands: [MultibandBandTemplateParams; 3],
    crossover_slopes: u32,
}

#[derive(Debug, Clone, Serialize)]
struct StereoImagerTemplateParams {
    width: f64,
    low_width: f64,
    mid_width: f64,
    high_width: f64,
    crossover_freq: f64,
}

fn encode_template_params<T: Serialize>(params: &T) -> serde_json::Value {
    match serde_json::to_value(params) {
        Ok(value) => value,
        Err(err) => {
            bevy::log::error!("Failed to serialize built-in track template parameters: {err}");
            serde_json::Value::Object(serde_json::Map::new())
        }
    }
}

/// Creates the Basic Synth template: Synth → EQ → Compressor → Reverb send.
fn basic_synth_template() -> TrackTemplate {
    TrackTemplate {
        name: "Basic Synth".to_string(),
        category: "Instruments".to_string(),
        description: "A simple synth patch with EQ, compression, and reverb send.".to_string(),
        modules: vec![
            TemplateModule {
                module_type: "Synth".to_string(),
                parameters: encode_template_params(&SynthTemplateParams {
                    waveform: "saw",
                    filter_cutoff: 0.75,
                    filter_resonance: 0.3,
                    attack: 0.01,
                    decay: 0.2,
                    sustain: 0.7,
                    release: 0.4,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "EQ".to_string(),
                parameters: encode_template_params(&EqTemplateParams {
                    high_pass_freq: None,
                    high_pass_enabled: None,
                    low_gain: -1.5,
                    mid_gain: 0.0,
                    high_gain: 2.0,
                    low_freq: 200.0,
                    mid_freq: 1000.0,
                    high_freq: 5000.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Compressor".to_string(),
                parameters: encode_template_params(&CompressorTemplateParams {
                    threshold: -18.0,
                    ratio: 3.0,
                    attack_ms: 10.0,
                    release_ms: 100.0,
                    makeup_gain: 2.0,
                }),
                bypassed: false,
            },
        ],
        sends: vec![TemplateSend {
            target: "Reverb Bus".to_string(),
            level: 0.3,
            pre_fader: false,
        }],
        routing: TemplateRouting {
            input: "MIDI".to_string(),
            output: "Master".to_string(),
            sidechain: None,
        },
    }
}

/// Creates the Drum Bus template: Mixer input → aggressive Compressor → EQ → Limiter.
fn drum_bus_template() -> TrackTemplate {
    TrackTemplate {
        name: "Drum Bus".to_string(),
        category: "Drums".to_string(),
        description: "Drum bus with aggressive compression, EQ shaping, and limiting.".to_string(),
        modules: vec![
            TemplateModule {
                module_type: "Compressor".to_string(),
                parameters: encode_template_params(&CompressorTemplateParams {
                    threshold: -24.0,
                    ratio: 8.0,
                    attack_ms: 1.0,
                    release_ms: 50.0,
                    makeup_gain: 6.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "EQ".to_string(),
                parameters: encode_template_params(&EqTemplateParams {
                    high_pass_freq: None,
                    high_pass_enabled: None,
                    low_gain: 3.0,
                    mid_gain: -2.0,
                    high_gain: 1.5,
                    low_freq: 80.0,
                    mid_freq: 800.0,
                    high_freq: 10000.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Limiter".to_string(),
                parameters: encode_template_params(&LimiterTemplateParams {
                    ceiling: -0.3,
                    release_ms: 30.0,
                    lookahead_ms: None,
                }),
                bypassed: false,
            },
        ],
        sends: vec![],
        routing: TemplateRouting {
            input: "Mixer".to_string(),
            output: "Master".to_string(),
            sidechain: None,
        },
    }
}

/// Creates the Vocal Chain template: Audio input → EQ (high-pass) → Compressor → De-Esser → Reverb send.
fn vocal_chain_template() -> TrackTemplate {
    TrackTemplate {
        name: "Vocal Chain".to_string(),
        category: "Vocals".to_string(),
        description:
            "Vocal processing chain with high-pass EQ, compression, de-essing, and reverb."
                .to_string(),
        modules: vec![
            TemplateModule {
                module_type: "EQ".to_string(),
                parameters: encode_template_params(&EqTemplateParams {
                    high_pass_freq: Some(80.0),
                    high_pass_enabled: Some(true),
                    low_gain: -6.0,
                    mid_gain: 2.0,
                    high_gain: 1.0,
                    low_freq: 250.0,
                    mid_freq: 3000.0,
                    high_freq: 8000.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Compressor".to_string(),
                parameters: encode_template_params(&CompressorTemplateParams {
                    threshold: -20.0,
                    ratio: 4.0,
                    attack_ms: 5.0,
                    release_ms: 80.0,
                    makeup_gain: 3.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "De-Esser".to_string(),
                parameters: encode_template_params(&DeEsserTemplateParams {
                    frequency: 6500.0,
                    threshold: -15.0,
                    range: -8.0,
                    bandwidth: 0.5,
                }),
                bypassed: false,
            },
        ],
        sends: vec![TemplateSend {
            target: "Reverb Bus".to_string(),
            level: 0.25,
            pre_fader: false,
        }],
        routing: TemplateRouting {
            input: "Audio".to_string(),
            output: "Master".to_string(),
            sidechain: None,
        },
    }
}

/// Creates the DJ Deck template: DJ Deck module → DJ EQ → DJ FX → Mixer.
fn dj_deck_template() -> TrackTemplate {
    TrackTemplate {
        name: "DJ Deck".to_string(),
        category: "DJ".to_string(),
        description: "DJ deck setup with EQ and effects for live mixing.".to_string(),
        modules: vec![
            TemplateModule {
                module_type: "DJ Deck".to_string(),
                parameters: encode_template_params(&DjDeckTemplateParams {
                    pitch: 0.0,
                    tempo_sync: true,
                    loop_length: 4,
                    cue_point: 0.0,
                    playback_speed: 1.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "DJ EQ".to_string(),
                parameters: encode_template_params(&DjEqTemplateParams {
                    low: 0.0,
                    mid: 0.0,
                    high: 0.0,
                    low_kill: false,
                    mid_kill: false,
                    high_kill: false,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "DJ FX".to_string(),
                parameters: encode_template_params(&DjFxTemplateParams {
                    effect_type: "filter",
                    wet_dry: 0.0,
                    param1: 0.5,
                    param2: 0.5,
                    beat_sync: true,
                }),
                bypassed: false,
            },
        ],
        sends: vec![],
        routing: TemplateRouting {
            input: "Deck".to_string(),
            output: "Mixer".to_string(),
            sidechain: None,
        },
    }
}

/// Creates the Mastering template: Mixer input → EQ → Multiband Compressor → Limiter → Stereo Imager.
fn mastering_template() -> TrackTemplate {
    TrackTemplate {
        name: "Mastering".to_string(),
        category: "Mastering".to_string(),
        description:
            "Mastering chain with EQ, multiband compression, limiting, and stereo imaging."
                .to_string(),
        modules: vec![
            TemplateModule {
                module_type: "EQ".to_string(),
                parameters: encode_template_params(&EqTemplateParams {
                    high_pass_freq: Some(30.0),
                    high_pass_enabled: Some(true),
                    low_gain: 0.5,
                    mid_gain: 0.0,
                    high_gain: 0.5,
                    low_freq: 60.0,
                    mid_freq: 1000.0,
                    high_freq: 12000.0,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Multiband Compressor".to_string(),
                parameters: encode_template_params(&MultibandCompressorTemplateParams {
                    bands: [
                        MultibandBandTemplateParams {
                            freq: 200.0,
                            threshold: -16.0,
                            ratio: 2.5,
                            attack_ms: 15.0,
                            release_ms: 120.0,
                        },
                        MultibandBandTemplateParams {
                            freq: 2000.0,
                            threshold: -14.0,
                            ratio: 2.0,
                            attack_ms: 10.0,
                            release_ms: 100.0,
                        },
                        MultibandBandTemplateParams {
                            freq: 8000.0,
                            threshold: -12.0,
                            ratio: 1.8,
                            attack_ms: 8.0,
                            release_ms: 80.0,
                        },
                    ],
                    crossover_slopes: 24,
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Limiter".to_string(),
                parameters: encode_template_params(&LimiterTemplateParams {
                    ceiling: -0.1,
                    release_ms: 50.0,
                    lookahead_ms: Some(5.0),
                }),
                bypassed: false,
            },
            TemplateModule {
                module_type: "Stereo Imager".to_string(),
                parameters: encode_template_params(&StereoImagerTemplateParams {
                    width: 1.1,
                    low_width: 0.8,
                    mid_width: 1.0,
                    high_width: 1.3,
                    crossover_freq: 300.0,
                }),
                bypassed: false,
            },
        ],
        sends: vec![],
        routing: TemplateRouting {
            input: "Mixer".to_string(),
            output: "Main Out".to_string(),
            sidechain: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct GainTestParams {
        gain: f64,
    }

    #[test]
    fn test_save_load_roundtrip() {
        let template = basic_synth_template();
        let json = save_template(&template).expect("serialization should succeed");
        let loaded = load_template(&json).expect("deserialization should succeed");
        assert_eq!(template, loaded);
    }

    #[test]
    fn test_builtin_templates_valid_and_match_asset_files() {
        let templates = builtin_templates();
        assert_eq!(templates.len(), 5);

        for template in &templates {
            let json = save_template(template)
                .unwrap_or_else(|e| panic!("failed to serialize '{}': {e}", template.name));
            let roundtripped = load_template(&json)
                .unwrap_or_else(|e| panic!("failed to deserialize '{}': {e}", template.name));
            assert_eq!(*template, roundtripped);
        }

        let asset_pairs = [
            (
                &templates[0],
                include_str!("../../../assets/templates/basic_synth.json"),
            ),
            (
                &templates[1],
                include_str!("../../../assets/templates/drum_bus.json"),
            ),
            (
                &templates[2],
                include_str!("../../../assets/templates/vocal_chain.json"),
            ),
            (
                &templates[3],
                include_str!("../../../assets/templates/dj_deck.json"),
            ),
            (
                &templates[4],
                include_str!("../../../assets/templates/mastering.json"),
            ),
        ];
        for (expected, asset_json) in asset_pairs {
            let parsed = load_template(asset_json)
                .unwrap_or_else(|e| panic!("failed to parse asset '{}': {e}", expected.name));
            assert_eq!(
                *expected, parsed,
                "Built-in template '{}' diverged from assets/templates JSON",
                expected.name
            );
        }
    }

    #[test]
    fn test_load_from_json_file() {
        let json = include_str!("../../../assets/templates/basic_synth.json");
        let template = load_template(json).expect("built-in JSON file should parse");
        assert_eq!(template.name, "Basic Synth");
        assert_eq!(template.modules.len(), 3);
        assert_eq!(template.sends.len(), 1);
    }

    #[test]
    fn test_empty_template() {
        let template = TrackTemplate {
            name: "Empty".to_string(),
            category: "Test".to_string(),
            description: "A minimal template with no modules.".to_string(),
            modules: vec![],
            sends: vec![],
            routing: TemplateRouting {
                input: "None".to_string(),
                output: "None".to_string(),
                sidechain: None,
            },
        };

        let json = save_template(&template).expect("serialization should succeed");
        let loaded = load_template(&json).expect("deserialization should succeed");
        assert_eq!(template, loaded);
        assert_eq!(loaded.modules.len(), 0);
        assert_eq!(loaded.sends.len(), 0);
    }

    #[test]
    fn test_template_with_sends() {
        let template = TrackTemplate {
            name: "Send Test".to_string(),
            category: "Test".to_string(),
            description: "Template to verify send round-tripping.".to_string(),
            modules: vec![TemplateModule {
                module_type: "Gain".to_string(),
                parameters: encode_template_params(&GainTestParams { gain: 0.0 }),
                bypassed: false,
            }],
            sends: vec![
                TemplateSend {
                    target: "Reverb Bus".to_string(),
                    level: 0.5,
                    pre_fader: false,
                },
                TemplateSend {
                    target: "Delay Bus".to_string(),
                    level: 0.25,
                    pre_fader: true,
                },
            ],
            routing: TemplateRouting {
                input: "Audio".to_string(),
                output: "Master".to_string(),
                sidechain: Some("Kick".to_string()),
            },
        };

        let json = save_template(&template).expect("serialization should succeed");
        let loaded = load_template(&json).expect("deserialization should succeed");
        assert_eq!(template, loaded);
        assert_eq!(loaded.sends.len(), 2);
        assert_eq!(loaded.sends[0].target, "Reverb Bus");
        assert_eq!(loaded.sends[1].target, "Delay Bus");
        assert!(loaded.sends[1].pre_fader);
        assert_eq!(loaded.routing.sidechain, Some("Kick".to_string()));
    }
}
