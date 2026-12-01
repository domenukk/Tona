//! Offline and native DSP graph support for extended per-track mixer annotations (`// @mix`).
//!
//! Applies click-free per-sample smoothed stereo polarity inversion (`invert_phase=true`),
//! Mid/Side stereo width (`width=<0..2>`), and pre-fader send taps (`pre_fader:<bus>=true`)
//! to [`AudioRuntime`] and live native `cpal` renders so native, offline WAV/FLAC/MP3/OGG/stem,
//! and live `AudioWorklet` mixing agree across all paths (`M40.2`).

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

use audio_engine::{
    dsp::ParameterSmoother,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
};
use hashbrown::HashMap;

use super::AudioRuntime;
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::routing_graph::is_generator_module,
    lens::mix::{TrackMixExtensions, extract_track_mix_extensions},
    types::{
        AudioConnection, AudioNodeConfig, CompiledGraph,
        constants::{
            DEFAULT_RENDER_SAMPLE_RATE_HZ, MODULE_AMPLIFIER, NODE_MASTER, NODE_OUT, PARAM_GAIN,
            PARAM_MUTED,
        },
    },
};

const STRIP_SUFFIX: &str = "_strip";
const FADER_SUFFIX: &str = "_fader";
const PHASE_SUFFIX: &str = "_phase";
const MIX_EXT_SUFFIX: &str = "_mix_ext";
const SEND_INFIX: &str = "_send_";
const PREFADER_SEND_INFIX: &str = "_prefader_send_";
const FX_INFIX: &str = "_fx_";
const BUS_MEMBERS_PARAM: &str = "bus_members";
/// Control parameter name toggling per-track polarity inversion (`0.0` = `+1`, `1.0` = `-1`).
pub const PARAM_INVERT_PHASE: &str = "invert_phase";
/// Control parameter name setting Mid/Side stereo width (`0.0..=2.0`, `1.0` = unity).
pub const PARAM_STEREO_WIDTH: &str = "stereo_width";
/// Internal graph node metadata flag set by `compile()` when `// @mix <track> invert_phase=true`.
pub(crate) const META_MIX_INVERT_PHASE: &str = "__mix_invert_phase";
/// Internal graph node metadata scalar set by `compile()` when `// @mix <track> width=<0..2>`.
pub(crate) const META_MIX_STEREO_WIDTH: &str = "__mix_stereo_width";
/// Internal graph node metadata array set by `compile()` when `// @mix <track> pre_fader:<bus>=true`.
pub(crate) const META_MIX_PRE_FADER_SENDS: &str = "__mix_pre_fader_sends";
/// Default unity Mid/Side stereo width.
pub const DEFAULT_STEREO_WIDTH: f32 = 1.0;
const MIN_STEREO_WIDTH: f32 = 0.0;
const MAX_STEREO_WIDTH: f32 = 2.0;
const WIDTH_UNITY_EPSILON: f32 = 1.0e-4;
const SIGN_UNITY_EPSILON: f32 = 1.0e-6;
const MID_SIDE_HALF: f32 = 0.5;
const STEREO_CHANNEL_PAIR: usize = 2;
const BOOL_THRESHOLD: f32 = 0.5;
const POLARITY_NORMAL: f32 = 1.0;
const POLARITY_INVERTED: f32 = -1.0;
const MIX_EXT_SMOOTH_TIME_SECS: f32 = 0.005;
const SAMPLE_RATE_DIFF_EPS: f64 = 0.5;

/// Descriptor for a spawned `<track>_mix_ext` stage prepared for offline or native `cpal` graphs.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedMixExtSpec {
    /// Node name injected into [`CompiledGraph::nodes`] (`"<track>_mix_ext"`).
    pub node_name: String,
    /// Initial polarity inversion state (`true` = `-1.0`, `false` = `+1.0`).
    pub inverted: bool,
    /// Initial Mid/Side stereo width (`0.0..=2.0`, `1.0` = unity).
    pub stereo_width: f32,
}

#[derive(Debug, Clone, Copy)]
struct TrackStageSpec {
    inverted: bool,
    stereo_width: f32,
}

/// Zero-allocation channel-preserving polarity (`Ø`) and Mid/Side stereo-width DSP stage with
/// sample-rate-invariant per-sample smoothing on live parameter toggles (`M40.2`).
#[derive(Debug)]
struct TrackMixExtNode {
    polarity_smoother: ParameterSmoother,
    width_smoother: ParameterSmoother,
    last_sample_rate: f64,
    rendered_once: bool,
}

impl TrackMixExtNode {
    fn new(spec: TrackStageSpec) -> Self {
        let init_sr = f64::from(DEFAULT_RENDER_SAMPLE_RATE_HZ);
        let init_sign = if spec.inverted {
            POLARITY_INVERTED
        } else {
            POLARITY_NORMAL
        };
        let init_width = spec.stereo_width.clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
        Self {
            polarity_smoother: ParameterSmoother::new_with_time_constant(
                init_sign,
                MIX_EXT_SMOOTH_TIME_SECS,
                init_sr,
            ),
            width_smoother: ParameterSmoother::new_with_time_constant(
                init_width,
                MIX_EXT_SMOOTH_TIME_SECS,
                init_sr,
            ),
            last_sample_rate: init_sr,
            rendered_once: false,
        }
    }

    #[inline]
    fn sync_sample_rate(&mut self, sr: f64) {
        if sr.is_finite() && sr > 1.0 && (sr - self.last_sample_rate).abs() > SAMPLE_RATE_DIFF_EPS {
            self.polarity_smoother
                .set_alpha_from_time_constant(MIX_EXT_SMOOTH_TIME_SECS, sr);
            self.width_smoother
                .set_alpha_from_time_constant(MIX_EXT_SMOOTH_TIME_SECS, sr);
            self.last_sample_rate = sr;
        }
    }

    #[inline]
    fn is_target_inverted(&self) -> bool {
        self.polarity_smoother.target < 0.0
    }
}

/// Constructs a boxed zero-allocation `TrackMixExtNode` initialized immediately at `inverted`
/// and `stereo_width` (so frame 0 renders exact while subsequent live updates smooth per-sample).
#[must_use]
pub fn create_track_mix_ext_node(inverted: bool, stereo_width: f32) -> Box<dyn GraphNode> {
    Box::new(TrackMixExtNode::new(TrackStageSpec {
        inverted,
        stereo_width,
    }))
}

impl GraphNode for TrackMixExtNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(MODULE_AMPLIFIER),
            inputs: vec![
                PortDefinition::new(
                    "in_signal",
                    vec![DataType::Audio, DataType::Midi, DataType::Control],
                    PortType::Mandatory,
                    "Audio input signal.",
                ),
                PortDefinition::new(
                    PARAM_GAIN,
                    vec![DataType::Control, DataType::Audio],
                    PortType::Optional,
                    "Compatibility gain port.",
                ),
                PortDefinition::new(
                    "pan",
                    vec![DataType::Control, DataType::Audio],
                    PortType::Optional,
                    "Compatibility pan port.",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Polarity- and stereo-width-processed output.",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        self.sync_sample_rate(ctx.sample_rate);
        self.rendered_once = true;
        while inputs.len() > 1 {
            if let Some(extra) = inputs.pop() {
                extra.recycle(pool);
            }
        }
        let mut buf = match inputs.pop() {
            Some(DataValue::Audio(mut audio)) => {
                if audio.frames() != frames {
                    let ch = audio.channels.max(1);
                    audio.resize(frames, ch, 0.0);
                }
                audio
            }
            Some(other) => {
                other.recycle(pool);
                pool.get_audio_buffer_zeroed(frames, ctx.channels.max(1))
            }
            None => pool.get_audio_buffer_zeroed(frames, ctx.channels.max(1)),
        };

        let sign_settled = self.polarity_smoother.is_settled();
        let width_settled = self.width_smoother.is_settled();
        if sign_settled && width_settled {
            let sign = self.polarity_smoother.current;
            let width = self
                .width_smoother
                .current
                .clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
            let needs_width = buf.channels >= STEREO_CHANNEL_PAIR
                && (width - DEFAULT_STEREO_WIDTH).abs() > WIDTH_UNITY_EPSILON;
            let needs_sign = (sign - POLARITY_NORMAL).abs() > SIGN_UNITY_EPSILON;
            if needs_width || needs_sign {
                buf.bake_gain();
                if needs_width {
                    for frame in buf.frames_iter_mut() {
                        if frame.len() >= STEREO_CHANNEL_PAIR {
                            let l = frame[0];
                            let r = frame[1];
                            let mid = MID_SIDE_HALF * (l + r);
                            let side = MID_SIDE_HALF * (l - r) * width;
                            frame[0] = (mid + side) * sign;
                            frame[1] = (mid - side) * sign;
                            for sample in &mut frame[STEREO_CHANNEL_PAIR..] {
                                *sample *= sign;
                            }
                        }
                    }
                } else if (sign - POLARITY_INVERTED).abs() <= SIGN_UNITY_EPSILON {
                    for sample in buf.as_raw_mut() {
                        *sample = -*sample;
                    }
                } else {
                    for sample in buf.as_raw_mut() {
                        *sample *= sign;
                    }
                }
            }
        } else {
            buf.bake_gain();
            let has_stereo = buf.channels >= STEREO_CHANNEL_PAIR;
            for frame in buf.frames_iter_mut() {
                let sign = self.polarity_smoother.process();
                let width = self
                    .width_smoother
                    .process()
                    .clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
                if has_stereo
                    && frame.len() >= STEREO_CHANNEL_PAIR
                    && (width - DEFAULT_STEREO_WIDTH).abs() > WIDTH_UNITY_EPSILON
                {
                    let l = frame[0];
                    let r = frame[1];
                    let mid = MID_SIDE_HALF * (l + r);
                    let side = MID_SIDE_HALF * (l - r) * width;
                    frame[0] = (mid + side) * sign;
                    frame[1] = (mid - side) * sign;
                    for sample in &mut frame[STEREO_CHANNEL_PAIR..] {
                        *sample *= sign;
                    }
                } else {
                    for sample in frame {
                        *sample *= sign;
                    }
                }
            }
        }
        inputs.push(DataValue::Audio(buf));
        inputs
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        if name.eq_ignore_ascii_case(PARAM_INVERT_PHASE)
            || name.eq_ignore_ascii_case("phase_invert")
        {
            let target_sign = if v >= BOOL_THRESHOLD {
                POLARITY_INVERTED
            } else {
                POLARITY_NORMAL
            };
            if self.rendered_once {
                self.polarity_smoother.set_target(target_sign);
            } else {
                self.polarity_smoother.set_immediate(target_sign);
            }
        } else if name.eq_ignore_ascii_case(PARAM_STEREO_WIDTH)
            || name.eq_ignore_ascii_case("width")
        {
            let target_width = v.clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
            if self.rendered_once {
                self.width_smoother.set_target(target_width);
            } else {
                self.width_smoother.set_immediate(target_width);
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name.eq_ignore_ascii_case(PARAM_INVERT_PHASE)
            || name.eq_ignore_ascii_case("phase_invert")
        {
            Some(DataValue::Control(if self.is_target_inverted() {
                1.0
            } else {
                0.0
            }))
        } else if name.eq_ignore_ascii_case(PARAM_STEREO_WIDTH)
            || name.eq_ignore_ascii_case("width")
        {
            Some(DataValue::Control(self.width_smoother.target))
        } else {
            None
        }
    }
}

fn is_return_bus(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "space" | "echo" | "dist" | "reverb" | "delay"
    ) || name.starts_with("send_")
        || name.starts_with("return_")
}

fn is_candidate_track(graph: &CompiledGraph, name: &str, cfg: &AudioNodeConfig) -> bool {
    if name.starts_with('_')
        || name.eq_ignore_ascii_case(NODE_MASTER)
        || name.eq_ignore_ascii_case(NODE_OUT)
        || name.ends_with(STRIP_SUFFIX)
        || name.ends_with(FADER_SUFFIX)
        || name.ends_with(PHASE_SUFFIX)
        || name.ends_with(MIX_EXT_SUFFIX)
        || name.contains(FX_INFIX)
        || name.contains(SEND_INFIX)
        || name.contains(PREFADER_SEND_INFIX)
        || is_return_bus(name)
    {
        return false;
    }
    let canon = resolve_canonical_module(&cfg.module_type);
    if is_generator_module(&canon) || cfg.params.contains_key(BUS_MEMBERS_PARAM) {
        return true;
    }
    graph.nodes.contains_key(&format!("{name}{STRIP_SUFFIX}"))
        || graph.nodes.contains_key(&format!("{name}{FADER_SUFFIX}"))
}

fn find_pre_strip_source(graph: &CompiledGraph, track_name: &str) -> String {
    let strip_id = format!("{track_name}{STRIP_SUFFIX}");
    let fader_id = format!("{track_name}{FADER_SUFFIX}");
    if let Some(edge) = graph.connections.iter().find(|c| {
        !c.is_modulation
            && c.target_param.is_none()
            && (c.target_id == strip_id || c.target_id == fader_id)
    }) {
        return edge.source_id.clone();
    }
    let mut current = String::from(track_name);
    let max_hops = graph.nodes.len().max(1);
    for _ in 0..max_hops {
        let next = graph.connections.iter().find(|c| {
            c.source_id == current
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.target_id.starts_with('_')
                && c.target_id != NODE_MASTER
                && c.target_id != NODE_OUT
                && !c.target_id.ends_with(STRIP_SUFFIX)
                && !c.target_id.ends_with(FADER_SUFFIX)
                && !c.target_id.ends_with(MIX_EXT_SUFFIX)
                && !c.target_id.contains(SEND_INFIX)
                && !c.target_id.contains(PREFADER_SEND_INFIX)
                && !is_return_bus(&c.target_id)
                && graph.nodes.get(&c.target_id).is_some_and(|n| {
                    !n.params.contains_key(BUS_MEMBERS_PARAM)
                        && graph
                            .connections
                            .iter()
                            .filter(|e| {
                                e.target_id == c.target_id
                                    && !e.is_modulation
                                    && e.target_param.is_none()
                            })
                            .count()
                            <= 1
                })
        });
        match next {
            Some(edge) => current.clone_from(&edge.target_id),
            None => break,
        }
    }
    current
}

/// Annotates candidate track nodes in `graph` with `// @mix` polarity (`invert_phase=true`),
/// stereo width (`width=<0..2>`), and pre-fader send (`pre_fader:<bus>=true`) metadata during
/// `tonalang::compile` (`M40.2`).
///
/// Topology rewiring is deferred until [`AudioRuntime::load_graph`] or native `cpal` sync so Web
/// `AudioWorklet` (`tonband_wasm::mixer_dsp_ext`) never double-inverts.
pub fn annotate_graph_with_source_mix_extensions(graph: &mut CompiledGraph, source: &str) {
    if !source.contains("// @mix ") {
        return;
    }
    let mut track_names: Vec<String> = graph
        .nodes
        .iter()
        .filter(|(name, cfg)| is_candidate_track(graph, name, cfg))
        .map(|(name, _)| name.clone())
        .collect();
    track_names.sort_unstable();

    for track_name in track_names {
        let ext: TrackMixExtensions = extract_track_mix_extensions(source, &track_name);
        let non_unity_width = ext.stereo_width.and_then(|w| {
            let clamped = (w as f32).clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
            ((clamped - DEFAULT_STEREO_WIDTH).abs() > WIDTH_UNITY_EPSILON).then_some(clamped)
        });
        if !ext.phase_inverted && non_unity_width.is_none() && ext.pre_fader_sends.is_empty() {
            continue;
        }
        let Some(cfg) = graph.nodes.get_mut(&track_name) else {
            continue;
        };
        if ext.phase_inverted {
            cfg.params.insert(
                String::from(META_MIX_INVERT_PHASE),
                serde_json::Value::Bool(true),
            );
        } else {
            cfg.params.remove(META_MIX_INVERT_PHASE);
        }
        if let Some(width) = non_unity_width {
            cfg.params.insert(
                String::from(META_MIX_STEREO_WIDTH),
                serde_json::Value::from(f64::from(width)),
            );
        } else {
            cfg.params.remove(META_MIX_STEREO_WIDTH);
        }
        if ext.pre_fader_sends.is_empty() {
            cfg.params.remove(META_MIX_PRE_FADER_SENDS);
        } else {
            let arr: Vec<serde_json::Value> = ext
                .pre_fader_sends
                .into_iter()
                .map(serde_json::Value::String)
                .collect();
            cfg.params.insert(
                String::from(META_MIX_PRE_FADER_SENDS),
                serde_json::Value::Array(arr),
            );
        }
    }
}

/// Applies annotated `// @mix` polarity, stereo width, and pre-fader send taps to `graph` (`M40.2`).
///
/// Shared between [`AudioRuntime::load_graph`] and live native `cpal` (`tona_studio_native`), while
/// skipping any track already rewired by `tonband_wasm` (`<track>_phase`).
pub fn prepare_native_graph_mix_extensions(graph: &mut CompiledGraph) -> Vec<PreparedMixExtSpec> {
    let mut specs: Vec<(String, bool, Option<f32>, Vec<String>)> = Vec::new();
    for (name, cfg) in &graph.nodes {
        let inverted = cfg
            .params
            .get(META_MIX_INVERT_PHASE)
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let width_opt = cfg
            .params
            .get(META_MIX_STEREO_WIDTH)
            .and_then(serde_json::Value::as_f64)
            .and_then(|w| {
                let c = (w as f32).clamp(MIN_STEREO_WIDTH, MAX_STEREO_WIDTH);
                ((c - DEFAULT_STEREO_WIDTH).abs() > WIDTH_UNITY_EPSILON).then_some(c)
            });
        let pre_sends: Vec<String> = cfg
            .params
            .get(META_MIX_PRE_FADER_SENDS)
            .and_then(serde_json::Value::as_array)
            .map_or_else(Vec::new, |arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            });
        if inverted || width_opt.is_some() || !pre_sends.is_empty() {
            specs.push((name.clone(), inverted, width_opt, pre_sends));
        }
    }
    if specs.is_empty() {
        return Vec::new();
    }
    specs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut stage_nodes: Vec<PreparedMixExtSpec> = Vec::new();
    for (track_name, phase_inverted, width_opt, pre_fader_sends) in specs {
        let phase_id = format!("{track_name}{PHASE_SUFFIX}");
        let ext_id = format!("{track_name}{MIX_EXT_SUFFIX}");
        let strip_id = format!("{track_name}{STRIP_SUFFIX}");
        let fader_id = format!("{track_name}{FADER_SUFFIX}");
        let wasm_owns_phase = graph.nodes.contains_key(&phase_id);
        let mut pre_tap = if wasm_owns_phase {
            phase_id
        } else if graph.nodes.contains_key(&ext_id) {
            ext_id.clone()
        } else {
            find_pre_strip_source(graph, &track_name)
        };

        let stereo_width = width_opt.unwrap_or(DEFAULT_STEREO_WIDTH);
        let needs_stage = phase_inverted || width_opt.is_some();
        if needs_stage && !wasm_owns_phase {
            if let Some(existing_cfg) = graph.nodes.get_mut(&ext_id) {
                existing_cfg.params.insert(
                    String::from(PARAM_INVERT_PHASE),
                    serde_json::Value::from(if phase_inverted { 1.0_f64 } else { 0.0_f64 }),
                );
                existing_cfg.params.insert(
                    String::from(PARAM_STEREO_WIDTH),
                    serde_json::Value::from(f64::from(stereo_width)),
                );
                stage_nodes.push(PreparedMixExtSpec {
                    node_name: ext_id,
                    inverted: phase_inverted,
                    stereo_width,
                });
            } else {
                let mut params = HashMap::new();
                params.insert(String::from(PARAM_GAIN), serde_json::Value::from(1.0_f64));
                params.insert(
                    String::from(PARAM_INVERT_PHASE),
                    serde_json::Value::from(if phase_inverted { 1.0_f64 } else { 0.0_f64 }),
                );
                params.insert(
                    String::from(PARAM_STEREO_WIDTH),
                    serde_json::Value::from(f64::from(stereo_width)),
                );
                graph.nodes.insert(
                    ext_id.clone(),
                    AudioNodeConfig {
                        id: ext_id.clone(),
                        module_type: String::from(MODULE_AMPLIFIER),
                        params,
                    },
                );
                let mut rewired = false;
                for conn in &mut graph.connections {
                    if conn.source_id == pre_tap
                        && !conn.is_modulation
                        && conn.target_param.is_none()
                        && conn.target_id != ext_id
                        && !conn.target_id.contains(SEND_INFIX)
                        && !conn.target_id.contains(PREFADER_SEND_INFIX)
                        && !is_return_bus(&conn.target_id)
                    {
                        conn.source_id.clone_from(&ext_id);
                        rewired = true;
                    }
                }
                if rewired {
                    graph
                        .connections
                        .push(AudioConnection::audio(&pre_tap, &ext_id));
                    pre_tap.clone_from(&ext_id);
                    stage_nodes.push(PreparedMixExtSpec {
                        node_name: ext_id,
                        inverted: phase_inverted,
                        stereo_width,
                    });
                } else {
                    graph.nodes.remove(&ext_id);
                }
            }
        }

        if !pre_fader_sends.is_empty() {
            let track_muted = graph
                .nodes
                .get(&strip_id)
                .and_then(|n| n.params.get(PARAM_MUTED))
                .and_then(serde_json::Value::as_bool)
                == Some(true);
            let send_prefix = format!("{track_name}{SEND_INFIX}");
            let pre_prefix = format!("{track_name}{PREFADER_SEND_INFIX}");
            let mut matching_send_ids: Vec<String> = Vec::new();
            for bus in &pre_fader_sends {
                let wasm_owns_pre = graph.nodes.keys().any(|k| {
                    k.strip_prefix(&pre_prefix)
                        .is_some_and(|s| s.eq_ignore_ascii_case(bus))
                });
                if wasm_owns_pre {
                    continue;
                }
                for key in graph.nodes.keys() {
                    if let Some(suffix) = key.strip_prefix(&send_prefix)
                        && !key.contains(PREFADER_SEND_INFIX)
                        && suffix.eq_ignore_ascii_case(bus)
                        && !matching_send_ids.contains(key)
                    {
                        matching_send_ids.push(key.clone());
                    }
                }
            }
            for send_id in matching_send_ids {
                if track_muted && let Some(send_cfg) = graph.nodes.get_mut(&send_id) {
                    send_cfg
                        .params
                        .insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0_f64));
                }
                for conn in &mut graph.connections {
                    if conn.target_id == send_id
                        && !conn.is_modulation
                        && conn.target_param.is_none()
                        && (conn.source_id == strip_id || conn.source_id == fader_id)
                    {
                        conn.source_id.clone_from(&pre_tap);
                    }
                }
            }
        }
    }
    stage_nodes
}

fn encode_prepared_stage_token(spec: &PreparedMixExtSpec) -> String {
    let inv_flag = u8::from(spec.inverted);
    format!(
        "{}|{}|{:08x}",
        spec.node_name,
        inv_flag,
        spec.stereo_width.to_bits()
    )
}

fn decode_prepared_stage_token(token: &str) -> (&str, TrackStageSpec) {
    let mut parts = token.splitn(3, '|');
    let name = parts.next().unwrap_or(token);
    let inv = parts.next().is_none_or(|f| f == "1");
    let width = parts
        .next()
        .and_then(|hex| match u32::from_str_radix(hex, 16) {
            Ok(bits) => Some(bits),
            Err(err) => {
                tracing::debug!(hex, error = %err, "Invalid encoded stereo width bits");
                None
            }
        })
        .map(f32::from_bits)
        .filter(|w| w.is_finite())
        .unwrap_or(DEFAULT_STEREO_WIDTH);
    (
        name,
        TrackStageSpec {
            inverted: inv,
            stereo_width: width,
        },
    )
}

/// Applies annotated polarity, stereo width, and pre-fader send taps to `graph` for [`AudioRuntime`].
pub(crate) fn prepare_compiled_graph_mix_extensions(graph: &mut CompiledGraph) -> Vec<String> {
    prepare_native_graph_mix_extensions(graph)
        .iter()
        .map(encode_prepared_stage_token)
        .collect()
}

/// Replaces spawned placeholder `<track>_mix_ext` amplifier nodes with smoothed stereo-preserving
/// [`TrackMixExtNode`] stages inside `state`.
pub(crate) fn install_prepared_mix_ext_nodes(
    state: &mut audio_engine::engine::AudioThreadState,
    name_to_node_id: &HashMap<String, audio_engine::graph::NodeId>,
    stage_tokens: &[String],
) {
    let installed_names: Vec<&str> = stage_tokens
        .iter()
        .map(|tok| decode_prepared_stage_token(tok).0)
        .collect();
    // Smoothly relax any persisted `<track>_mix_ext` node whose annotation was removed on reload.
    for (name, &node_id) in name_to_node_id {
        if name.ends_with(MIX_EXT_SUFFIX)
            && !installed_names.contains(&name.as_str())
            && let Some(&dense_id) = state.node_id_to_dense.get(&node_id)
            && let Some(Some(node)) = state.nodes.get_mut(dense_id)
            && node.as_any().is::<TrackMixExtNode>()
        {
            node.set_parameter(PARAM_INVERT_PHASE, DataValue::Control(0.0));
            node.set_parameter(PARAM_STEREO_WIDTH, DataValue::Control(DEFAULT_STEREO_WIDTH));
        }
    }
    for token in stage_tokens {
        let (node_name, spec) = decode_prepared_stage_token(token);
        let Some(&node_id) = name_to_node_id.get(node_name) else {
            continue;
        };
        let Some(&dense_id) = state.node_id_to_dense.get(&node_id) else {
            continue;
        };
        if let Some(slot) = state.nodes.get_mut(dense_id) {
            let already_installed = slot
                .as_deref()
                .is_some_and(|n| n.as_any().is::<TrackMixExtNode>());
            if already_installed {
                if let Some(node) = slot.as_deref_mut() {
                    node.set_parameter(
                        PARAM_INVERT_PHASE,
                        DataValue::Control(if spec.inverted { 1.0 } else { 0.0 }),
                    );
                    node.set_parameter(PARAM_STEREO_WIDTH, DataValue::Control(spec.stereo_width));
                }
            } else {
                *slot = Some(Box::new(TrackMixExtNode::new(spec)));
            }
        }
    }
}

/// Loads `graph` into `runtime` while honoring any `// @mix` polarity (`invert_phase=true`),
/// stereo width (`width=<0..2>`), and pre-fader send (`pre_fader:<bus>=true`) annotations.
pub fn load_graph_with_source_mix_extensions(
    runtime: &mut AudioRuntime,
    mut graph: CompiledGraph,
    source: &str,
    smooth: bool,
) {
    annotate_graph_with_source_mix_extensions(&mut graph, source);
    runtime.load_graph(graph, smooth);
}
