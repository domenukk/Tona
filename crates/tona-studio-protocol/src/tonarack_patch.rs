//! Canonical strongly-typed `TonaRack` inline patch schema and same-origin iframe `postMessage`
//! protocol shared across `tonalang`, `tonarack`, `tona-studio-wasm`, and generated Dart bindings.

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Canonical `.tona` named keyword argument storing either a workspace-relative sidecar patch
/// path (default written by Tondaw: `patches/<track>.tonarack.json`) or an inline JSON patch spec.
///
/// Example:
/// ```tona
/// rack = Clap("TonaRack.clap", patch: "patches/rack.tonarack.json")
/// ```
pub const PARAM_PATCH: &str = "patch";

/// Workspace directory prefix storing pretty-printed sidecar `TonaRack` patch JSON files.
pub const TONARACK_PATCH_DIR_PREFIX: &str = "patches/";
/// Canonical filename suffix for sidecar `TonaRack` patch JSON files.
pub const TONARACK_PATCH_FILE_SUFFIX: &str = ".tonarack.json";
/// Bridge command name reading a track's resolved `TonaRack` patch JSON and sidecar path.
pub const CMD_GET_TONARACK_PATCH: &str = "get_tonarack_patch";
/// Bridge command name validating and saving a track's `TonaRack` patch to `patches/<track>.tonarack.json`.
pub const CMD_SAVE_TONARACK_PATCH: &str = "save_tonarack_patch";
/// Query parameter passing initial host theme (`dark` | `light`) to embedded `modular_synth.html`.
pub const TONARACK_EMBED_THEME_QUERY_PARAM: &str = "theme";
/// Canonical dark theme token shared between URL query strings and `localStorage`.
pub const TONARACK_THEME_DARK: &str = "dark";
/// Canonical light theme token shared between URL query strings and `localStorage`.
pub const TONARACK_THEME_LIGHT: &str = "light";
/// Initial matte obsidian CSS backdrop hex eliminating bright white flash before WebGL2 init.
pub const TONARACK_DARK_BACKDROP_HEX: &str = "#171614";
/// Wire `type` tag mirroring host theme changes (`is_dark`) into an embedded `TonaRack` iframe.
pub const MSG_TYPE_THEME: &str = "theme";
/// JSON field name carrying boolean dark-mode state inside [`TonaRackEmbedPayload::Theme`].
pub const MSG_FIELD_IS_DARK: &str = "is_dark";
/// Bridge response JSON field carrying resolved `TonaRack` patch JSON.
pub const RESP_FIELD_PATCH_JSON: &str = "patch_json";
/// Bridge response JSON field carrying the workspace-relative sidecar patch path.
pub const RESP_FIELD_PATCH_PATH: &str = "patch_path";
/// Bridge request JSON field carrying the target `.tona` track identifier.
pub const REQ_FIELD_TRACK_NAME: &str = "track_name";

/// Current schema version for [`TonaRackPatchSpec`].
pub const TONARACK_PATCH_SCHEMA_VERSION: u32 = 1;

/// Strict channel discriminator carried by every `window.postMessage` envelope between Tondaw and
/// an embedded `TonaRack` iframe so unrelated cross-window traffic is ignored.
pub const TONARACK_EMBED_MESSAGE_CHANNEL: &str = "tonarack_embed_v1";

/// Maximum serialized `TonaRack` patch JSON byte size accepted on inline `.tona` load or `postMessage`
/// (`4 MiB`).
pub const MAX_TONARACK_PATCH_JSON_BYTES: usize = 4 * 1024 * 1024;

/// JSON field name for the envelope discriminator.
pub const MSG_FIELD_CHANNEL: &str = "channel";
/// JSON field name for the hosted plugin device ID.
pub const MSG_FIELD_PLUGIN_ID: &str = "plugin_id";
/// JSON field name for the tagged payload variant.
pub const MSG_FIELD_TYPE: &str = "type";
/// JSON field name for serialized [`TonaRackPatchSpec`] JSON payloads.
pub const MSG_FIELD_PATCH_JSON: &str = "patch_json";
/// JSON field name for automated/live parameter names.
pub const MSG_FIELD_PARAM: &str = "param";
/// JSON field name for automated/live numeric parameter values.
pub const MSG_FIELD_VALUE: &str = "value";
/// JSON field name for transport playback state.
pub const MSG_FIELD_PLAYING: &str = "playing";
/// JSON field name for transport tempo (BPM).
pub const MSG_FIELD_BPM: &str = "bpm";
/// JSON field name for transport song position in beats.
pub const MSG_FIELD_BEAT: &str = "beat";
/// JSON field name for MIDI note numbers (`0..=127`).
pub const MSG_FIELD_NOTE: &str = "note";
/// JSON field name for normalized MIDI note velocity (`0.0..=1.0`).
pub const MSG_FIELD_VELOCITY: &str = "velocity";
/// JSON field name distinguishing MIDI `NoteOn` (`true`) vs. `NoteOff` (`false`).
pub const MSG_FIELD_IS_NOTE_ON: &str = "is_note_on";

/// Wire `type` tag emitted by the embedded `TonaRack` iframe once its Bevy canvas is initialized.
pub const MSG_TYPE_READY: &str = "ready";
/// Wire `type` tag sent from Tondaw host -> `TonaRack` iframe to hydrate an inline patch spec.
pub const MSG_TYPE_LOAD_PATCH: &str = "load_patch";
/// Wire `type` tag emitted by `TonaRack` iframe -> Tondaw host when knobs/cables/modules change.
pub const MSG_TYPE_PATCH_CHANGED: &str = "patch_changed";
/// Wire `type` tag mirroring live/automated parameter mutations between host and embedded `TonaRack`.
pub const MSG_TYPE_SET_PARAM: &str = "set_param";
/// Wire `type` tag mirroring Tondaw transport (`playing`, `bpm`, `beat`) into the embedded iframe.
pub const MSG_TYPE_TRANSPORT: &str = "transport";
/// Wire `type` tag mirroring live MIDI note activity into the embedded iframe for visual feedback.
pub const MSG_TYPE_NOTE_EVENT: &str = "note_event";

/// Separator permitting direct inner-node automation inside `.tona` identifiers
/// (for example `rack.filter1__cutoff.ramp(300hz, 4khz, 4bars)`).
pub const TONARACK_NODE_PARAM_DOUBLE_UNDERSCORE: &str = "__";

/// Single target inside a [`TonaRackPatchSpec`] controlled by a named macro or `.tona` parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TonaRackMacroTargetSpec {
    /// Inner node `id` (or case-insensitive `module` name) in [`TonaRackPatchSpec::nodes`].
    pub node: String,
    /// Parameter name on the target module (for example `"cutoff"` or `"resonance"`).
    pub param: String,
}

/// One module node inside an inline [`TonaRackPatchSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaRackPatchNodeSpec {
    /// Stable node identifier (UUID string or readable slug such as `"osc1"` / `"filter1"`).
    pub id: String,
    /// Canonical `TonaRack` / `tonband` module name (for example `"PolySynth"`, `"Ladder Filter"`, `"Output"`).
    pub module: String,
    /// Initial numeric control parameters keyed by parameter name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, f32>,
    /// Optional sample path for sampler / granular nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_path: Option<String>,
    /// Optional `[x, y]` canvas layout coordinates preserved across `.tona` round-trips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
}

/// One patch cable inside an inline [`TonaRackPatchSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TonaRackPatchWireSpec {
    /// Source node [`TonaRackPatchNodeSpec::id`].
    pub from_node: String,
    /// Source output port name (for example `"out"`, `"midi_out_0"`).
    pub from_port: String,
    /// Destination node [`TonaRackPatchNodeSpec::id`].
    pub to_node: String,
    /// Destination input port name (for example `"in"`, `"cutoff"`, `"midi"`).
    pub to_port: String,
}

const fn default_patch_schema_version() -> u32 {
    TONARACK_PATCH_SCHEMA_VERSION
}

/// Portable, strongly-typed `TonaRack` modular patch specification stored inline in `.tona` scripts
/// (`patch: "..."`) and exchanged over same-origin `postMessage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaRackPatchSpec {
    /// Schema version (currently [`TONARACK_PATCH_SCHEMA_VERSION`] = `1`).
    #[serde(default = "default_patch_schema_version")]
    pub version: u32,
    /// Ordered module nodes composing the modular rack.
    #[serde(default)]
    pub nodes: Vec<TonaRackPatchNodeSpec>,
    /// Patch cables connecting output ports to input ports.
    #[serde(default)]
    pub wires: Vec<TonaRackPatchWireSpec>,
    /// Optional named macro/automation bindings mapping `.tona` parameter names (for example
    /// `rack.cutoff` or `rack.macro_1`) to one or more inner `(node, param)` targets.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub macros: BTreeMap<String, Vec<TonaRackMacroTargetSpec>>,
}

impl Default for TonaRackPatchSpec {
    fn default() -> Self {
        Self {
            version: TONARACK_PATCH_SCHEMA_VERSION,
            nodes: Vec::new(),
            wires: Vec::new(),
            macros: BTreeMap::new(),
        }
    }
}

/// Payload variants exchanged between the Tondaw host and an embedded `TonaRack` iframe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TonaRackEmbedPayload {
    /// Emitted once by the embedded `TonaRack` iframe when ready to accept `LoadPatch`.
    Ready,
    /// Hydrates the embedded `TonaRack` canvas from a canonical [`TonaRackPatchSpec`] JSON string.
    LoadPatch {
        /// Serialized [`TonaRackPatchSpec`] JSON string.
        patch_json: String,
    },
    /// Emitted by the embedded `TonaRack` iframe whenever nodes, cables, or parameters mutate.
    PatchChanged {
        /// Serialized [`TonaRackPatchSpec`] JSON string.
        patch_json: String,
    },
    /// Mirrors a live or automated parameter change without replacing the full graph.
    SetParam {
        /// Parameter name, macro name, or `<node>__<param>` / `<node>.<param>` path.
        param: String,
        /// Target numeric parameter value.
        value: f32,
    },
    /// Mirrors host DAW transport state into the embedded `TonaRack` canvas.
    Transport {
        /// Whether host playback is running.
        playing: bool,
        /// Host tempo in beats per minute.
        bpm: f32,
        /// Current song position in quarter-note beats.
        beat: f64,
    },
    /// Mirrors live MIDI note triggers into the embedded `TonaRack` canvas.
    NoteEvent {
        /// MIDI note number (`0..=127`).
        note: u8,
        /// Normalized velocity (`0.0..=1.0`).
        velocity: f32,
        /// `true` for `NoteOn`, `false` for `NoteOff`.
        is_note_on: bool,
    },
    /// Mirrors Tondaw's active theme mode (`dark` / `light`) into the embedded `TonaRack` canvas.
    Theme {
        /// `true` for matte obsidian dark mode, `false` for silver-aluminum light mode.
        is_dark: bool,
    },
}

/// Strongly-typed same-origin `window.postMessage` envelope for embedded `TonaRack` plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaRackEmbedEnvelope {
    /// Must equal [`TONARACK_EMBED_MESSAGE_CHANNEL`].
    pub channel: String,
    /// Hosted plugin device identifier matching the `?plugin=<id>` query parameter.
    pub plugin_id: String,
    /// Strongly-typed message payload.
    #[serde(flatten)]
    pub payload: TonaRackEmbedPayload,
}

impl TonaRackEmbedEnvelope {
    /// Wraps `payload` for `plugin_id` on the canonical [`TONARACK_EMBED_MESSAGE_CHANNEL`].
    #[must_use]
    pub fn new(plugin_id: String, payload: TonaRackEmbedPayload) -> Self {
        Self {
            channel: String::from(TONARACK_EMBED_MESSAGE_CHANNEL),
            plugin_id,
            payload,
        }
    }

    /// Returns `true` when this envelope matches the canonical channel and optional `expected_plugin_id`.
    #[must_use]
    pub fn matches_target(&self, expected_plugin_id: Option<&str>) -> bool {
        self.channel == TONARACK_EMBED_MESSAGE_CHANNEL
            && expected_plugin_id.is_none_or(|id| self.plugin_id == id)
    }
}

/// Splits a direct inner-node automation parameter name (`"filter1.cutoff"` or `"filter1__cutoff"`)
/// into `(node_selector, param_name)`.
#[must_use]
pub fn split_tonarack_node_param(raw_param: &str) -> Option<(&str, &str)> {
    let trimmed = raw_param.trim();
    if let Some((node, param)) = trimmed.split_once('.')
        && !node.is_empty()
        && !param.is_empty()
    {
        return Some((node, param));
    }
    if let Some((node, param)) = trimmed.split_once(TONARACK_NODE_PARAM_DOUBLE_UNDERSCORE)
        && !node.is_empty()
        && !param.is_empty()
    {
        return Some((node, param));
    }
    None
}

/// Returns `true` when `raw` looks like an inline JSON object patch specification (`{...}`).
#[must_use]
pub fn is_inline_json_patch(raw: &str) -> bool {
    raw.trim_start().starts_with('{')
}

/// Returns `true` when `raw` is a clean workspace-relative sidecar patch path without traversal,
/// backslashes, drive prefixes, control characters, or absolute roots.
#[must_use]
pub fn is_safe_workspace_patch_path(raw: &str) -> bool {
    const JSON_EXT: &[u8] = b".json";
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7F)
    {
        return false;
    }
    if trimmed.len() <= JSON_EXT.len()
        || !trimmed.as_bytes()[trimmed.len() - JSON_EXT.len()..].eq_ignore_ascii_case(JSON_EXT)
    {
        return false;
    }
    let mut segment_count = 0usize;
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        segment_count += 1;
    }
    segment_count >= 1
}

/// Derives the canonical workspace-relative sidecar path (`patches/<slug>.tonarack.json`) for
/// `track_name`.
#[must_use]
pub fn default_tonarack_patch_rel_path(track_name: &str) -> String {
    let mut slug = String::new();
    let mut prev_underscore = false;
    for ch in track_name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !slug.is_empty() && !prev_underscore {
            slug.push('_');
            prev_underscore = true;
        }
    }
    while slug.ends_with('_') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("tonarack");
    }
    alloc::format!("{TONARACK_PATCH_DIR_PREFIX}{slug}{TONARACK_PATCH_FILE_SUFFIX}")
}

/// Canonical, warm, stereo, MIDI-playable starter patch shared between embedded `TonaRack`
/// (`?embed=1`) and `TonaRackSubgraphNode` when a track has no saved `patch:` yet.
///
/// Signal chain: `Poly Synth` -> `Ladder Filter` -> `Chorus` (Ensemble BBD) -> `Reverb` -> `Output`,
/// with no self-playing internal sequencers or drum machines and balanced `-6..-3 dBFS` headroom.
#[must_use]
pub fn default_embedded_plugin_patch_spec() -> TonaRackPatchSpec {
    let mut synth_params = BTreeMap::new();
    synth_params.insert(String::from("waveform"), 0.0);
    synth_params.insert(String::from("osc_mix"), 0.35);
    synth_params.insert(String::from("detune"), 0.11);
    synth_params.insert(String::from("unison"), 0.45);
    synth_params.insert(String::from("spread"), 0.78);
    synth_params.insert(String::from("slop"), 0.18);
    synth_params.insert(String::from("attack"), 0.008);
    synth_params.insert(String::from("decay"), 0.38);
    synth_params.insert(String::from("sustain"), 0.64);
    synth_params.insert(String::from("release"), 0.40);
    synth_params.insert(String::from("filter_cutoff"), 1_350.0);
    synth_params.insert(String::from("filter_resonance"), 0.16);
    synth_params.insert(String::from("filter_env_amount"), 26.0);
    synth_params.insert(String::from("filter_attack"), 0.006);
    synth_params.insert(String::from("filter_decay"), 0.42);
    synth_params.insert(String::from("filter_sustain"), 0.38);
    synth_params.insert(String::from("filter_release"), 0.36);
    synth_params.insert(String::from("filter_keytrack"), 0.55);
    synth_params.insert(String::from("vel_to_amp"), 0.72);
    synth_params.insert(String::from("vel_to_cutoff"), 18.0);
    synth_params.insert(String::from("vel_to_filter_env"), 0.35);

    let mut filter_params = BTreeMap::new();
    filter_params.insert(String::from("cutoff"), 3_200.0);
    filter_params.insert(String::from("res"), 0.58);
    filter_params.insert(String::from("drive"), 1.05);
    filter_params.insert(String::from("oversample"), 1.0);

    let mut chorus_params = BTreeMap::new();
    chorus_params.insert(String::from("rate"), 0.38);
    chorus_params.insert(String::from("depth"), 0.30);
    chorus_params.insert(String::from("mix"), 0.24);
    chorus_params.insert(String::from("filter_type"), 1.0);
    chorus_params.insert(String::from("warmth"), 0.55);

    let mut reverb_params = BTreeMap::new();
    reverb_params.insert(String::from("mode"), 3.0);
    reverb_params.insert(String::from("mix"), 0.18);
    reverb_params.insert(String::from("decay"), 0.46);
    reverb_params.insert(String::from("damping"), 0.62);
    reverb_params.insert(String::from("high_damping_hz"), 5_200.0);
    reverb_params.insert(String::from("low_rt60_mult"), 0.72);
    reverb_params.insert(String::from("pre_delay"), 16.0);
    reverb_params.insert(String::from("er_level"), 0.20);
    reverb_params.insert(String::from("width"), 1.15);

    let mut out_params = BTreeMap::new();
    out_params.insert(String::from("gain"), 0.72);
    out_params.insert(String::from("pan"), 0.0);

    let mut macros = BTreeMap::new();
    macros.insert(
        String::from("cutoff"),
        alloc::vec![TonaRackMacroTargetSpec {
            node: String::from("filter"),
            param: String::from("cutoff"),
        }],
    );
    macros.insert(
        String::from("resonance"),
        alloc::vec![TonaRackMacroTargetSpec {
            node: String::from("filter"),
            param: String::from("res"),
        }],
    );
    macros.insert(
        String::from("drive"),
        alloc::vec![TonaRackMacroTargetSpec {
            node: String::from("filter"),
            param: String::from("drive"),
        }],
    );
    macros.insert(
        String::from("chorus"),
        alloc::vec![TonaRackMacroTargetSpec {
            node: String::from("chorus"),
            param: String::from("mix"),
        }],
    );
    macros.insert(
        String::from("space"),
        alloc::vec![TonaRackMacroTargetSpec {
            node: String::from("reverb"),
            param: String::from("mix"),
        }],
    );

    TonaRackPatchSpec {
        version: TONARACK_PATCH_SCHEMA_VERSION,
        nodes: alloc::vec![
            TonaRackPatchNodeSpec {
                id: String::from("synth"),
                module: String::from("Poly Synth"),
                params: synth_params,
                sample_path: None,
                position: Some([60.0, 140.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("filter"),
                module: String::from("Ladder Filter"),
                params: filter_params,
                sample_path: None,
                position: Some([410.0, 140.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("chorus"),
                module: String::from("Chorus"),
                params: chorus_params,
                sample_path: None,
                position: Some([740.0, 140.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("reverb"),
                module: String::from("Reverb"),
                params: reverb_params,
                sample_path: None,
                position: Some([1070.0, 140.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("out"),
                module: String::from("Output"),
                params: out_params,
                sample_path: None,
                position: Some([1400.0, 140.0]),
            },
        ],
        wires: alloc::vec![
            TonaRackPatchWireSpec {
                from_node: String::from("synth"),
                from_port: String::from("out"),
                to_node: String::from("filter"),
                to_port: String::from("in"),
            },
            TonaRackPatchWireSpec {
                from_node: String::from("filter"),
                from_port: String::from("out"),
                to_node: String::from("chorus"),
                to_port: String::from("input"),
            },
            TonaRackPatchWireSpec {
                from_node: String::from("chorus"),
                from_port: String::from("out"),
                to_node: String::from("reverb"),
                to_port: String::from("in"),
            },
            TonaRackPatchWireSpec {
                from_node: String::from("reverb"),
                from_port: String::from("out"),
                to_node: String::from("out"),
                to_port: String::from("in"),
            },
        ],
        macros,
    }
}

/// Complete list of `(dartConstName, value)` iframe bridge constants emitted into `StudioEmbeddedPluginKeys`.
pub const STUDIO_TONARACK_BRIDGE_CONSTANTS: &[(&str, &str)] = &[
    ("paramPatch", PARAM_PATCH),
    ("patchDirPrefix", TONARACK_PATCH_DIR_PREFIX),
    ("patchFileSuffix", TONARACK_PATCH_FILE_SUFFIX),
    ("cmdGetTonaRackPatch", CMD_GET_TONARACK_PATCH),
    ("cmdSaveTonaRackPatch", CMD_SAVE_TONARACK_PATCH),
    ("embedThemeQueryParam", TONARACK_EMBED_THEME_QUERY_PARAM),
    ("themeDark", TONARACK_THEME_DARK),
    ("themeLight", TONARACK_THEME_LIGHT),
    ("darkBackdropHex", TONARACK_DARK_BACKDROP_HEX),
    ("respFieldPatchJson", RESP_FIELD_PATCH_JSON),
    ("respFieldPatchPath", RESP_FIELD_PATCH_PATH),
    ("reqFieldTrackName", REQ_FIELD_TRACK_NAME),
    ("embedChannel", TONARACK_EMBED_MESSAGE_CHANNEL),
    ("msgFieldChannel", MSG_FIELD_CHANNEL),
    ("msgFieldPluginId", MSG_FIELD_PLUGIN_ID),
    ("msgFieldType", MSG_FIELD_TYPE),
    ("msgFieldPatchJson", MSG_FIELD_PATCH_JSON),
    ("msgFieldParam", MSG_FIELD_PARAM),
    ("msgFieldValue", MSG_FIELD_VALUE),
    ("msgFieldPlaying", MSG_FIELD_PLAYING),
    ("msgFieldBpm", MSG_FIELD_BPM),
    ("msgFieldBeat", MSG_FIELD_BEAT),
    ("msgFieldNote", MSG_FIELD_NOTE),
    ("msgFieldVelocity", MSG_FIELD_VELOCITY),
    ("msgFieldIsNoteOn", MSG_FIELD_IS_NOTE_ON),
    ("msgFieldIsDark", MSG_FIELD_IS_DARK),
    ("msgTypeReady", MSG_TYPE_READY),
    ("msgTypeLoadPatch", MSG_TYPE_LOAD_PATCH),
    ("msgTypePatchChanged", MSG_TYPE_PATCH_CHANGED),
    ("msgTypeSetParam", MSG_TYPE_SET_PARAM),
    ("msgTypeTransport", MSG_TYPE_TRANSPORT),
    ("msgTypeNoteEvent", MSG_TYPE_NOTE_EVENT),
    ("msgTypeTheme", MSG_TYPE_THEME),
    (
        "nodeParamDoubleUnderscore",
        TONARACK_NODE_PARAM_DOUBLE_UNDERSCORE,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_spec_and_embed_envelope_roundtrip_json() {
        let mut params = BTreeMap::new();
        params.insert(String::from("cutoff"), 1800.0);
        let mut macros = BTreeMap::new();
        macros.insert(
            String::from("wobble"),
            alloc::vec![TonaRackMacroTargetSpec {
                node: String::from("filt"),
                param: String::from("cutoff"),
            }],
        );
        let spec = TonaRackPatchSpec {
            version: TONARACK_PATCH_SCHEMA_VERSION,
            nodes: alloc::vec![
                TonaRackPatchNodeSpec {
                    id: String::from("synth"),
                    module: String::from("PolySynth"),
                    params: BTreeMap::new(),
                    sample_path: None,
                    position: Some([40.0, 80.0]),
                },
                TonaRackPatchNodeSpec {
                    id: String::from("filt"),
                    module: String::from("Ladder Filter"),
                    params,
                    sample_path: None,
                    position: Some([340.0, 80.0]),
                },
            ],
            wires: alloc::vec![TonaRackPatchWireSpec {
                from_node: String::from("synth"),
                from_port: String::from("out"),
                to_node: String::from("filt"),
                to_port: String::from("in"),
            }],
            macros,
        };
        let patch_json = serde_json::to_string(&spec).expect("serialize spec");
        let parsed: TonaRackPatchSpec =
            serde_json::from_str(&patch_json).expect("deserialize spec");
        assert_eq!(parsed, spec);

        let env = TonaRackEmbedEnvelope::new(
            String::from("701"),
            TonaRackEmbedPayload::PatchChanged { patch_json },
        );
        assert!(env.matches_target(Some("701")));
        assert!(!env.matches_target(Some("702")));
        let env_json = serde_json::to_string(&env).expect("serialize envelope");
        let env_parsed: TonaRackEmbedEnvelope =
            serde_json::from_str(&env_json).expect("deserialize envelope");
        assert_eq!(env_parsed, env);

        assert_eq!(
            split_tonarack_node_param("filt__cutoff"),
            Some(("filt", "cutoff"))
        );
        assert_eq!(
            split_tonarack_node_param("filt.cutoff"),
            Some(("filt", "cutoff"))
        );
        assert_eq!(split_tonarack_node_param("cutoff"), None);

        assert_eq!(
            default_tonarack_patch_rel_path("tona_rack_modular"),
            "patches/tona_rack_modular.tonarack.json"
        );
        assert_eq!(
            default_tonarack_patch_rel_path("Lead Synth #1!"),
            "patches/lead_synth_1.tonarack.json"
        );
        assert!(is_safe_workspace_patch_path(
            "patches/tona_rack_modular.tonarack.json"
        ));
        assert!(!is_safe_workspace_patch_path("../etc/passwd.json"));
        assert!(!is_safe_workspace_patch_path("/abs/patch.json"));
        assert!(!is_safe_workspace_patch_path("patches\\win.json"));
        assert!(!is_safe_workspace_patch_path("patches/not_json.txt"));
        assert!(is_inline_json_patch("  {\"version\":1}"));
        assert!(!is_inline_json_patch("patches/rack.tonarack.json"));

        let default_spec = default_embedded_plugin_patch_spec();
        assert_eq!(default_spec.nodes.len(), 5);
        assert_eq!(default_spec.wires.len(), 4);
        assert!(default_spec.macros.contains_key("cutoff"));

        let theme_env = TonaRackEmbedEnvelope::new(
            String::from("701"),
            TonaRackEmbedPayload::Theme { is_dark: true },
        );
        let theme_json = serde_json::to_string(&theme_env).expect("serialize theme envelope");
        let theme_parsed: TonaRackEmbedEnvelope =
            serde_json::from_str(&theme_json).expect("deserialize theme envelope");
        assert_eq!(theme_parsed, theme_env);
    }
}
