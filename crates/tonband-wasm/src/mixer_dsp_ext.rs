//! Pre-load DSP graph preparation for click-free per-track phase inversion (`Ø`) and parallel
//! pre-fader send taps (`M39.5`, `M40.2`).
//!
//! Injects a zero-allocation, stereo-preserving [`TrackPolarityNode`] (`<track>_phase`) per track
//! with sample-rate-invariant per-sample smoothing on live polarity toggles so individual tracks
//! invert polarity cleanly without clicks or mono downmixing, and wires a parallel pre-fader send
//! `Amplifier` (`<track>_prefader_send_<bus>`) tapped ahead of `<track>_strip`.

use audio_engine::{
    dsp::ParameterSmoother,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
    hashbrown::HashMap,
};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::routing_graph::is_generator_module,
    lens::mix::extract_track_mix_extensions,
    types::{
        AudioConnection, AudioNodeConfig, CompiledGraph,
        constants::{DEFAULT_RENDER_SAMPLE_RATE_HZ, MODULE_AMPLIFIER, NODE_MASTER},
    },
};

use crate::{
    WasmAudioRuntime,
    constants::{
        BOOL_PARAM_THRESHOLD, BUS_MEMBERS_PARAM, FADER_SUFFIX, FX_INFIX, PARAM_GAIN, PHASE_SUFFIX,
        PREFADER_SEND_INFIX, SEND_INFIX, STRIP_SUFFIX,
    },
    telemetry_ext::is_return_bus_name,
};

const PARAM_INVERT_PHASE: &str = "invert_phase";
const PARAM_PHASE_INVERT: &str = "phase_invert";
const POLARITY_NORMAL: f32 = 1.0;
const POLARITY_INVERTED: f32 = -1.0;
const POLARITY_SMOOTH_TIME_SECS: f32 = 0.005;
const SIGN_UNITY_EPSILON: f32 = 1.0e-6;
const SAMPLE_RATE_DIFF_EPS: f64 = 0.5;

/// Zero-allocation, channel-preserving per-track polarity inversion DSP stage (`Ø`) with
/// per-sample one-pole smoothing on live toggles (`+1.0 <-> -1.0`, `M40.2`).
#[derive(Debug)]
struct TrackPolarityNode {
    polarity_smoother: ParameterSmoother,
    last_sample_rate: f64,
    rendered_once: bool,
}

impl TrackPolarityNode {
    fn new(inverted: bool) -> Self {
        let init_sr = f64::from(DEFAULT_RENDER_SAMPLE_RATE_HZ);
        let init_sign = if inverted {
            POLARITY_INVERTED
        } else {
            POLARITY_NORMAL
        };
        Self {
            polarity_smoother: ParameterSmoother::new_with_time_constant(
                init_sign,
                POLARITY_SMOOTH_TIME_SECS,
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
                .set_alpha_from_time_constant(POLARITY_SMOOTH_TIME_SECS, sr);
            self.last_sample_rate = sr;
        }
    }
}

impl GraphNode for TrackPolarityNode {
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
            name: String::from("Amplifier"),
            inputs: vec![
                PortDefinition::new(
                    "in_signal",
                    vec![DataType::Audio, DataType::Midi, DataType::Control],
                    PortType::Mandatory,
                    "Audio input signal.",
                ),
                PortDefinition::new(
                    "gain",
                    vec![DataType::Control, DataType::Audio],
                    PortType::Optional,
                    "Unused compatibility gain port.",
                ),
                PortDefinition::new(
                    "pan",
                    vec![DataType::Control, DataType::Audio],
                    PortType::Optional,
                    "Unused compatibility pan port.",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Polarity-processed stereo audio output.",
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
        let in_sig = inputs.pop();
        let mut buf = match in_sig {
            Some(DataValue::Audio(mut audio)) => {
                if audio.frames() != frames {
                    let ch = audio.channels().max(1);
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
        if self.polarity_smoother.is_settled() {
            let sign = self.polarity_smoother.current;
            if (sign - POLARITY_INVERTED).abs() <= SIGN_UNITY_EPSILON {
                buf.bake_gain();
                for sample in buf.as_raw_mut() {
                    *sample = -*sample;
                }
            } else if (sign - POLARITY_NORMAL).abs() > SIGN_UNITY_EPSILON {
                buf.bake_gain();
                for sample in buf.as_raw_mut() {
                    *sample *= sign;
                }
            }
        } else {
            buf.bake_gain();
            for frame in buf.frames_iter_mut() {
                let sign = self.polarity_smoother.process();
                for sample in frame {
                    *sample *= sign;
                }
            }
        }
        inputs.push(DataValue::Audio(buf));
        inputs
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control()
            && v.is_finite()
            && (name.eq_ignore_ascii_case(PARAM_INVERT_PHASE)
                || name.eq_ignore_ascii_case(PARAM_PHASE_INVERT))
        {
            let target_sign = if v >= BOOL_PARAM_THRESHOLD {
                POLARITY_INVERTED
            } else {
                POLARITY_NORMAL
            };
            if self.rendered_once {
                self.polarity_smoother.set_target(target_sign);
            } else {
                self.polarity_smoother.set_immediate(target_sign);
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name.eq_ignore_ascii_case(PARAM_INVERT_PHASE)
            || name.eq_ignore_ascii_case(PARAM_PHASE_INVERT)
        {
            Some(DataValue::Control(if self.polarity_smoother.target < 0.0 {
                1.0
            } else {
                0.0
            }))
        } else {
            None
        }
    }
}

fn find_track_audio_tail<'a>(graph: &'a CompiledGraph, start_name: &'a str) -> &'a str {
    let mut current = start_name;
    let max_hops = graph.nodes.len().max(1);
    for _ in 0..max_hops {
        let next_edge = graph.connections.iter().find(|c| {
            c.source_id == current
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.target_id.starts_with('_')
                && c.target_id != NODE_MASTER
                && !c.target_id.ends_with(STRIP_SUFFIX)
                && !c.target_id.ends_with(FADER_SUFFIX)
                && !c.target_id.ends_with(PHASE_SUFFIX)
                && !c.target_id.contains(SEND_INFIX)
                && !c.target_id.contains(PREFADER_SEND_INFIX)
                && !is_return_bus_name(&c.target_id)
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
        if let Some(edge) = next_edge {
            current = edge.target_id.as_str();
        } else {
            break;
        }
    }
    current
}

fn is_candidate_mixer_track(graph: &CompiledGraph, name: &str, cfg: &AudioNodeConfig) -> bool {
    if name.starts_with('_')
        || name.eq_ignore_ascii_case(NODE_MASTER)
        || name.eq_ignore_ascii_case("master")
        || name.ends_with(STRIP_SUFFIX)
        || name.ends_with(FADER_SUFFIX)
        || name.ends_with(PHASE_SUFFIX)
        || name.contains(FX_INFIX)
        || name.contains(SEND_INFIX)
        || name.contains(PREFADER_SEND_INFIX)
        || is_return_bus_name(name)
    {
        return false;
    }
    let canon = resolve_canonical_module(&cfg.module_type);
    if is_generator_module(&canon) || cfg.params.contains_key(BUS_MEMBERS_PARAM) {
        return true;
    }
    let strip_key = format!("{name}{STRIP_SUFFIX}");
    let fader_key = format!("{name}{FADER_SUFFIX}");
    graph.nodes.contains_key(&strip_key) || graph.nodes.contains_key(&fader_key)
}

struct PreFaderSendSpec {
    post_send_id: String,
    pre_send_id: String,
    pre_tap_source: String,
    targets: Vec<String>,
    base_gain: f64,
    is_pre_fader: bool,
}

/// Injects per-track polarity placeholders (`<track>_phase`) and parallel pre-fader send taps
/// (`<track>_prefader_send_<bus>`) into `graph` off the RT thread prior to loading.
pub fn prepare_graph_for_mixer_extensions(graph: &mut CompiledGraph, source: &str) {
    let mut track_names: Vec<String> = graph
        .nodes
        .iter()
        .filter(|(name, cfg)| is_candidate_mixer_track(graph, name, cfg))
        .map(|(name, _)| name.clone())
        .collect();
    track_names.sort_unstable();

    for track_name in &track_names {
        let phase_id = format!("{track_name}{PHASE_SUFFIX}");
        if graph.nodes.contains_key(&phase_id) {
            continue;
        }
        let tail_name = find_track_audio_tail(graph, track_name).to_string();
        let mut params = HashMap::new();
        params.insert(String::from(PARAM_GAIN), serde_json::Value::from(1.0_f64));

        graph.nodes.insert(
            phase_id.clone(),
            AudioNodeConfig {
                id: phase_id.clone(),
                module_type: String::from(MODULE_AMPLIFIER),
                params,
            },
        );

        let mut retargeted = false;
        for conn in &mut graph.connections {
            if conn.source_id == tail_name
                && !conn.is_modulation
                && conn.target_param.is_none()
                && conn.target_id != phase_id
            {
                conn.source_id.clone_from(&phase_id);
                retargeted = true;
            }
        }
        graph
            .connections
            .push(AudioConnection::audio(&tail_name, &phase_id));
        if !retargeted && graph.nodes.contains_key(NODE_MASTER) {
            graph
                .connections
                .push(AudioConnection::audio(&phase_id, NODE_MASTER));
        }
    }

    let mut send_specs: Vec<PreFaderSendSpec> = Vec::new();
    for track_name in &track_names {
        let send_prefix = format!("{track_name}{SEND_INFIX}");
        let phase_id = format!("{track_name}{PHASE_SUFFIX}");
        let strip_id = format!("{track_name}{STRIP_SUFFIX}");
        let fader_id = format!("{track_name}{FADER_SUFFIX}");
        let pre_tap_source = if graph.nodes.contains_key(&phase_id) {
            phase_id
        } else {
            graph
                .connections
                .iter()
                .find(|c| {
                    !c.is_modulation
                        && c.target_param.is_none()
                        && (c.target_id == strip_id || c.target_id == fader_id)
                })
                .map_or_else(|| track_name.clone(), |c| c.source_id.clone())
        };
        let ext = extract_track_mix_extensions(source, track_name);
        let mut matching_sends: Vec<String> = graph
            .nodes
            .keys()
            .filter(|k| k.starts_with(&send_prefix) && !k.contains(PREFADER_SEND_INFIX))
            .cloned()
            .collect();
        matching_sends.sort_unstable();

        for send_id in matching_sends {
            let Some(bus_suffix) = send_id.strip_prefix(&send_prefix) else {
                continue;
            };
            let pre_send_id = format!("{track_name}{PREFADER_SEND_INFIX}{bus_suffix}");
            if graph.nodes.contains_key(&pre_send_id) {
                continue;
            }
            let targets: Vec<String> = graph
                .connections
                .iter()
                .filter(|c| c.source_id == send_id && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.target_id.clone())
                .collect();
            if targets.is_empty() {
                continue;
            }
            let base_gain = graph
                .nodes
                .get(&send_id)
                .and_then(|cfg| cfg.params.get(PARAM_GAIN))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            let is_pre_fader = ext
                .pre_fader_sends
                .iter()
                .any(|b| b.eq_ignore_ascii_case(bus_suffix));
            send_specs.push(PreFaderSendSpec {
                post_send_id: send_id,
                pre_send_id,
                pre_tap_source: pre_tap_source.clone(),
                targets,
                base_gain,
                is_pre_fader,
            });
        }
    }

    for spec in send_specs {
        if spec.is_pre_fader
            && let Some(post_cfg) = graph.nodes.get_mut(&spec.post_send_id)
        {
            post_cfg
                .params
                .insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0_f64));
        }
        let mut pre_params = HashMap::new();
        pre_params.insert(
            String::from(PARAM_GAIN),
            serde_json::Value::from(if spec.is_pre_fader {
                spec.base_gain
            } else {
                0.0_f64
            }),
        );
        graph.nodes.insert(
            spec.pre_send_id.clone(),
            AudioNodeConfig {
                id: spec.pre_send_id.clone(),
                module_type: String::from(MODULE_AMPLIFIER),
                params: pre_params,
            },
        );
        graph.connections.push(AudioConnection::audio(
            &spec.pre_tap_source,
            &spec.pre_send_id,
        ));
        for target in spec.targets {
            graph
                .connections
                .push(AudioConnection::audio(&spec.pre_send_id, &target));
        }
    }
}

impl WasmAudioRuntime {
    /// Installs smoothed stereo-preserving [`TrackPolarityNode`] instances into each track's
    /// `<track>_phase` slot off the RT thread immediately after graph loading (reusing existing
    /// instances across smooth hot-reloads so live `invert_phase` toggles ramp click-free).
    pub(crate) fn install_track_polarity_nodes(&mut self, source: &str) {
        let track_count = self.lookup.tracks.len();
        for idx in 0..track_count {
            let Some(phase_id) = self.lookup.tracks[idx].phase_node_id else {
                continue;
            };
            let track_name = self.lookup.tracks[idx].name.as_str();
            let inverted = extract_track_mix_extensions(source, track_name).phase_inverted;
            if let Some(&dense_id) = self.runtime.context.state.node_id_to_dense.get(&phase_id)
                && let Some(slot) = self.runtime.context.state.nodes.get_mut(dense_id)
            {
                let already_installed = slot
                    .as_deref()
                    .is_some_and(|n| n.as_any().is::<TrackPolarityNode>());
                if already_installed {
                    if let Some(node) = slot.as_deref_mut() {
                        node.set_parameter(
                            PARAM_INVERT_PHASE,
                            DataValue::Control(if inverted { 1.0 } else { 0.0 }),
                        );
                    }
                } else {
                    *slot = Some(Box::new(TrackPolarityNode::new(inverted)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_polarity_node_starts_exact_at_frame_zero_and_smooths_live_toggles() {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 2, 10_000);
        let mut inv = TrackPolarityNode::new(true);

        let mut in0 = pool.get_audio_buffer_zeroed(128, 2);
        in0.fill(0.75);
        let batch0 = DataBatch::new(vec![DataValue::Audio(in0)]);
        let mut out0 = inv.process_buffer(batch0, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(buf0)) = out0.pop() else {
            panic!("expected audio output");
        };
        assert!((buf0.as_raw()[0] + 0.75).abs() < 1.0e-6);
        pool.return_audio_buffer(buf0);

        // Live toggle from -1.0 -> +1.0 must ramp smoothly without a full-scale step jump.
        inv.set_parameter(PARAM_INVERT_PHASE, DataValue::Control(0.0));
        let mut prev = -0.75_f32;
        let mut max_step = 0.0_f32;
        let mut last = prev;
        for _ in 0..20 {
            let mut inb = pool.get_audio_buffer_zeroed(128, 2);
            inb.fill(0.75);
            let b = DataBatch::new(vec![DataValue::Audio(inb)]);
            let mut ob = inv.process_buffer(b, 128, &mut pool, &ctx);
            let Some(DataValue::Audio(ab)) = ob.pop() else {
                panic!("expected audio output");
            };
            for f in ab.frames_iter() {
                max_step = max_step.max((f[0] - prev).abs());
                assert!((f[0] - f[1]).abs() < 1.0e-6);
                prev = f[0];
                last = f[0];
            }
            pool.return_audio_buffer(ab);
        }
        assert!(max_step < 0.02, "expected click-free ramp, got {max_step}");
        assert!(
            (last - 0.75).abs() < 1.0e-3,
            "expected settled +0.75, got {last}"
        );
    }
}
