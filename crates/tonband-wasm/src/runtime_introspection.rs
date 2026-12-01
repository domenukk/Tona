//! Strongly-typed song introspection (`list_tracks_json`, `list_sections_json`, `list_macros_json`)
//! and zero-allocation live macro control (`set_macro_value`, `get_macro_value`) for
//! [`crate::WasmAudioRuntime`].

use serde::{Deserialize, Serialize};
use tonalang::{audio_engine_bridge::resolve_canonical_module, types::MacroScalingKind};
use wasm_bindgen::prelude::*;

use crate::{
    TonbandWasmError, WasmAudioRuntime,
    constants::{DEFAULT_BEATS_PER_BAR, DEFAULT_SECTION_TIME_SCALE},
    telemetry_ext::is_return_bus_name,
};

/// Metadata for a single mixer track or bus in a loaded `Tona` song, serialized by
/// [`WasmAudioRuntime::list_tracks_json`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmTrackSummary {
    /// Track or bus identifier (for example `"lead"`, `"kick"`, `"space"`).
    pub name: String,
    /// Canonical DSP module type on the track root node (for example `"PolySynth"`, `"DrumMachine"`).
    pub module_type: String,
    /// `true` when the track root generates audio/MIDI; `false` for effect or group buses.
    pub is_generator: bool,
    /// `true` when the track acts as a solo-safe send/return bus.
    pub is_return_bus: bool,
    /// Current mute state.
    pub muted: bool,
    /// Current solo state.
    pub soloed: bool,
    /// Current linear fader gain (`0.0..=4.0`).
    pub gain: f32,
    /// Number of insert FX stages attached to this track.
    pub fx_count: usize,
}

/// Metadata for a named `#section` in a loaded `Tona` song, serialized by
/// [`WasmAudioRuntime::list_sections_json`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmSectionSummary {
    /// Zero-based section index in arrangement timeline order.
    pub index: usize,
    /// Section identifier without the leading `#` (for example `"explore"`, `"combat"`).
    pub name: String,
    /// Arrangement start position in quarter-note beats.
    pub start_beat: f64,
    /// Section length in quarter-note beats.
    pub duration_beats: f64,
    /// Section length in bars at the active time signature.
    pub duration_bars: f64,
    /// Relative section tempo scale (`1.0` plays at song BPM).
    pub time_scale: f64,
    /// Ordered track names that play at least one event inside this section.
    pub active_tracks: Vec<String>,
}

/// Interpolation curve applied across a [`WasmMacroTargetSummary`] parameter range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasmMacroScaling {
    /// Linear interpolation across `[min_value, max_value]`.
    Linear,
    /// Per-octave logarithmic frequency interpolation (`Hz`).
    LogHz,
    /// Linear interpolation in decibels (`dB`).
    Decibels,
}

impl From<MacroScalingKind> for WasmMacroScaling {
    fn from(kind: MacroScalingKind) -> Self {
        match kind {
            MacroScalingKind::Linear => Self::Linear,
            MacroScalingKind::LogHz => Self::LogHz,
            MacroScalingKind::Decibels => Self::Decibels,
        }
    }
}

/// Single target parameter binding controlled by a [`WasmMacroSummary`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmMacroTargetSummary {
    /// Target track or DSP node name (for example `"lead"`).
    pub target_node: String,
    /// Target parameter name on `target_node` (for example `"cutoff"`).
    pub target_param: String,
    /// Target parameter value when the macro is at `0.0`.
    pub min_value: f64,
    /// Target parameter value when the macro is at `1.0`.
    pub max_value: f64,
    /// Scaling curve applied between `min_value` and `max_value`.
    pub scaling: WasmMacroScaling,
}

/// Metadata for a performance `macro` declared in a loaded `Tona` song, serialized by
/// [`WasmAudioRuntime::list_macros_json`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmMacroSummary {
    /// Macro identifier (for example `"energy"`, `"intensity"`).
    pub name: String,
    /// Current normalized macro knob position in `[0.0, 1.0]`.
    pub value: f32,
    /// Target parameter ranges driven by this macro.
    pub targets: Vec<WasmMacroTargetSummary>,
}

impl WasmAudioRuntime {
    /// Returns strongly-typed summaries for all tracks and buses in the loaded song.
    #[must_use]
    pub fn list_tracks(&self) -> Vec<WasmTrackSummary> {
        let graph_opt = self.runtime.current_graph.as_ref();
        self.lookup
            .tracks
            .iter()
            .map(|slot| {
                let module_type = graph_opt
                    .and_then(|g| g.nodes.get(&slot.name))
                    .map_or_else(String::new, |cfg| {
                        resolve_canonical_module(&cfg.module_type)
                    });
                let fx_count = self
                    .telemetry_ext
                    .track_meters
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(&slot.name))
                    .map_or(0, |m| m.fx_chain_nodes.len());
                let gain = if slot.is_muted {
                    0.0
                } else if slot.strip_or_fader_id.is_some() {
                    slot.strip_unmuted_gain
                } else {
                    slot.unmuted_gain
                };
                WasmTrackSummary {
                    name: slot.name.clone(),
                    module_type,
                    is_generator: slot.is_generator,
                    is_return_bus: is_return_bus_name(&slot.name),
                    muted: slot.is_muted,
                    soloed: slot.is_soloed,
                    gain,
                    fx_count,
                }
            })
            .collect()
    }

    /// Returns strongly-typed summaries for all named `#section` blocks in timeline order.
    #[must_use]
    pub fn list_sections(&self) -> Vec<WasmSectionSummary> {
        let beats_per_bar = if self.runtime.beats_per_bar > 0.0 {
            self.runtime.beats_per_bar
        } else {
            DEFAULT_BEATS_PER_BAR
        };
        let graph_opt = self.runtime.current_graph.as_ref();
        self.session_launcher
            .sections
            .iter()
            .map(|sec| {
                let time_scale = graph_opt
                    .and_then(|g| g.section_time_scales.get(&sec.name))
                    .copied()
                    .filter(|scale| scale.is_finite() && *scale > 0.0)
                    .unwrap_or(DEFAULT_SECTION_TIME_SCALE);
                let active_tracks = self
                    .session_launcher
                    .tracks
                    .iter()
                    .filter(|track| {
                        track
                            .section_clips
                            .get(sec.index)
                            .is_some_and(|events| !events.is_empty())
                    })
                    .map(|track| track.track_name.clone())
                    .collect();
                WasmSectionSummary {
                    index: sec.index,
                    name: sec.name.clone(),
                    start_beat: sec.start_beat,
                    duration_beats: sec.duration_beats,
                    duration_bars: sec.duration_beats / beats_per_bar,
                    time_scale,
                    active_tracks,
                }
            })
            .collect()
    }

    /// Returns strongly-typed summaries for all performance `macro` controls in the loaded song.
    #[must_use]
    pub fn list_macros(&self) -> Vec<WasmMacroSummary> {
        self.lookup
            .macros
            .iter()
            .map(|slot| WasmMacroSummary {
                name: slot.name.clone(),
                value: slot.current_value,
                targets: slot
                    .targets
                    .iter()
                    .map(|t| WasmMacroTargetSummary {
                        target_node: t.binding.target_node.clone(),
                        target_param: String::from(t.param_name),
                        min_value: t.binding.min_val,
                        max_value: t.binding.max_val,
                        scaling: WasmMacroScaling::from(t.binding.scaling),
                    })
                    .collect(),
            })
            .collect()
    }

    /// Fallible JSON serializer for [`Self::list_tracks`].
    ///
    /// # Errors
    ///
    /// Returns [`TonbandWasmError::Serialization`] if JSON serialization fails.
    pub fn try_list_tracks_json(&self) -> Result<String, TonbandWasmError> {
        serde_json::to_string(&self.list_tracks())
            .map_err(|err| TonbandWasmError::Serialization(err.to_string()))
    }

    /// Fallible JSON serializer for [`Self::list_sections`].
    ///
    /// # Errors
    ///
    /// Returns [`TonbandWasmError::Serialization`] if JSON serialization fails.
    pub fn try_list_sections_json(&self) -> Result<String, TonbandWasmError> {
        serde_json::to_string(&self.list_sections())
            .map_err(|err| TonbandWasmError::Serialization(err.to_string()))
    }

    /// Fallible JSON serializer for [`Self::list_macros`].
    ///
    /// # Errors
    ///
    /// Returns [`TonbandWasmError::Serialization`] if JSON serialization fails.
    pub fn try_list_macros_json(&self) -> Result<String, TonbandWasmError> {
        serde_json::to_string(&self.list_macros())
            .map_err(|err| TonbandWasmError::Serialization(err.to_string()))
    }
}

#[wasm_bindgen]
impl WasmAudioRuntime {
    /// Returns a JSON array describing all mixer tracks and buses in the currently loaded song
    /// (`{ name, module_type, is_generator, is_return_bus, muted, soloed, gain, fx_count }`).
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_tracks_json(&self) -> Result<String, String> {
        self.try_list_tracks_json().map_err(|err| err.to_string())
    }

    /// Returns a JSON array describing all `#section` scenes in timeline order
    /// (`{ index, name, start_beat, duration_beats, duration_bars, time_scale, active_tracks }`).
    ///
    /// Section names can be passed directly to `morph_to_section`, `launch_scene`,
    /// `launch_clip_slot`, and `set_follow_action`.
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_sections_json(&self) -> Result<String, String> {
        self.try_list_sections_json().map_err(|err| err.to_string())
    }

    /// Returns a JSON array describing all performance `macro` knobs in the currently loaded song
    /// (`{ name, value, targets: [{ target_node, target_param, min_value, max_value, scaling }] }`).
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_macros_json(&self) -> Result<String, String> {
        self.try_list_macros_json().map_err(|err| err.to_string())
    }

    /// Sets a declared performance `macro` (`macro_name`) to normalized `value` (clamped to
    /// `0.0..=1.0`) across all bound target parameters with zero heap allocations.
    ///
    /// Returns `false` if `value` is `NaN`/`Infinity` or `macro_name` is not declared in the song.
    pub fn set_macro_value(&mut self, macro_name: &str, value: f32) -> bool {
        self.set_macro_value_internal(macro_name, value)
    }

    /// Returns the current normalized value (`0.0..=1.0`) of `macro_name`, or `undefined` if not
    /// declared in the currently loaded song, with zero heap allocations.
    #[must_use]
    pub fn get_macro_value(&self, macro_name: &str) -> Option<f32> {
        self.find_macro_slot_index(macro_name)
            .map(|idx| self.lookup.macros[idx].current_value)
    }
}
