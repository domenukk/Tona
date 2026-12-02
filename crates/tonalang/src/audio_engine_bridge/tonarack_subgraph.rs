//! In-process `TonaRack` modular subgraph [`GraphNode`] for `wasm32` `AudioWorklet`, native studio
//! tracks, and offline WAV/FLAC rendering.
//!
//! Evaluates a canonical [`TonaRackPatchSpec`] JSON graph synchronously inside `tonband`'s own
//! [`AudioThreadState`], routing incoming MIDI notes, stereo audio input (for insert FX racks),
//! DAW transport, and `.tona` automation (`macros`, `<node>__<param>`, `<node>.<param>`, and
//! standard musical parameter broadcast) directly into inner modules.

use alloc::{
    borrow::Cow,
    collections::BTreeMap,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use audio_engine::{
    buffer_pool::AudioBufferPool,
    commands::AudioCommand,
    engine::AudioThreadState,
    events::TimedMidiEvent,
    graph::{
        DataBatch, DataType, DataValue, GraphMessage, GraphNode, NodeDefinition, NodeId,
        ParameterDefinition, PortDefinition, PortType, ProcessContext, generate_node_id,
    },
    impl_graph_node_as_any,
    modules::poly_synth::PolySynthNode,
    persistence::{SerializedWire, compile_topology},
    queues::CommandQueue,
};
use hashbrown::HashMap;
use tona_studio_protocol::tonarack_patch::{
    MAX_TONARACK_PATCH_JSON_BYTES, PARAM_PATCH, TonaRackPatchSpec,
    default_embedded_plugin_patch_spec, split_tonarack_node_param,
};

const DEFAULT_FALLBACK_POLY_VOICES: usize = 8;
const DEFAULT_SAMPLE_RATE_HZ: f64 = 48_000.0;
const DEFAULT_MAX_FRAMES: usize = 512;
const STEREO_CHANNELS: usize = 2;
const INNER_COMMAND_QUEUE_CAPACITY: usize = 2048;
const OUTPUT_MODULE_NAME: &str = "Output";
const MIXER_MODULE_NAME: &str = "Mixer";
const VISUALIZER_MODULE_NAME: &str = "Visualizer";
const PORT_NAME_IN: &str = "in";
const PORT_NAME_INPUT: &str = "input";
const PORT_NAME_OUT: &str = "out";
const PORT_NAME_MIDI: &str = "midi";
const PORT_NAME_EVENTS: &str = "events";
const PORT_NAME_MIDI_OUT: &str = "midi_out";
const PORT_NAME_MIDI_OUT_ZERO: &str = "midi_out_0";

const NODE_DISPLAY_NAME: &str = "TonaRack";

#[derive(Debug, Clone)]
struct InnerNodeMeta {
    id: String,
    module: String,
    node_id: NodeId,
    accepts_midi: bool,
    param_names: Vec<String>,
}

/// Composite [`GraphNode`] executing an inline [`TonaRackPatchSpec`] modular graph inside the host
/// `tonband` DAG (Web `AudioWorklet`, native real-time, and offline WAV/FLAC export).
#[derive(Debug)]
pub struct TonaRackSubgraphNode {
    fallback: PolySynthNode,
    active_patch_json: String,
    spec: Option<TonaRackPatchSpec>,
    inner_state: Option<spin::Mutex<AudioThreadState>>,
    inner_queue: CommandQueue,
    inner_nodes: Vec<InnerNodeMeta>,
    pending_params: BTreeMap<String, f32>,
    sample_rate: f64,
    max_frames: usize,
    bypassed: bool,
}

impl Default for TonaRackSubgraphNode {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TonaRackSubgraphNode {
    /// Creates a new `TonaRack` subgraph node, optionally hydrating `initial_patch_json`.
    #[must_use]
    pub fn new(initial_patch_json: Option<&str>) -> Self {
        let mut node = Self {
            fallback: PolySynthNode::new(DEFAULT_FALLBACK_POLY_VOICES),
            active_patch_json: String::new(),
            spec: None,
            inner_state: None,
            inner_queue: CommandQueue::with_capacity(INNER_COMMAND_QUEUE_CAPACITY),
            inner_nodes: Vec::new(),
            pending_params: BTreeMap::new(),
            sample_rate: DEFAULT_SAMPLE_RATE_HZ,
            max_frames: DEFAULT_MAX_FRAMES,
            bypassed: false,
        };
        match initial_patch_json.map(str::trim) {
            Some(trimmed) if !trimmed.is_empty() => {
                node.load_patch_json(trimmed);
            }
            Some(_) | None => {
                let default_spec = default_embedded_plugin_patch_spec();
                match serde_json::to_string(&default_spec) {
                    Ok(default_json) => node.rebuild_inner_engine(&default_json, default_spec),
                    Err(err) => {
                        tracing::warn!(error = %err, "Failed serializing default embedded TonaRack patch");
                    }
                }
            }
        }
        node
    }

    /// Returns `true` when an inline [`TonaRackPatchSpec`] graph is actively compiled and running.
    #[must_use]
    pub const fn has_active_patch(&self) -> bool {
        self.inner_state.is_some()
    }

    /// Parses and compiles `patch_json` into the inner synchronous [`AudioThreadState`].
    pub fn load_patch_json(&mut self, patch_json: &str) {
        let trimmed = patch_json.trim();
        if trimmed == self.active_patch_json && self.inner_state.is_some() {
            return;
        }
        if trimmed.is_empty() {
            self.active_patch_json.clear();
            self.spec = None;
            self.inner_state = None;
            self.inner_nodes.clear();
            return;
        }
        if trimmed.len() > MAX_TONARACK_PATCH_JSON_BYTES {
            tracing::warn!(
                bytes = trimmed.len(),
                limit = MAX_TONARACK_PATCH_JSON_BYTES,
                "Rejected oversized inline TonaRack patch JSON"
            );
            return;
        }
        let parsed: TonaRackPatchSpec = match serde_json::from_str(trimmed) {
            Ok(spec) => spec,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to parse inline TonaRack patch JSON");
                return;
            }
        };
        if parsed.nodes.is_empty() {
            self.active_patch_json = trimmed.to_string();
            self.spec = Some(parsed);
            self.inner_state = None;
            self.inner_nodes.clear();
            return;
        }
        self.rebuild_inner_engine(trimmed, parsed);
    }

    fn rebuild_inner_engine(&mut self, raw_json: &str, spec: TonaRackPatchSpec) {
        let queue = CommandQueue::with_capacity(INNER_COMMAND_QUEUE_CAPACITY);
        let mut engine = AudioThreadState::new(STEREO_CHANNELS, self.sample_rate.max(1.0));
        let mut id_map: HashMap<String, NodeId> = HashMap::with_capacity(spec.nodes.len());
        let mut definitions: Vec<(NodeId, NodeDefinition)> = Vec::with_capacity(spec.nodes.len());
        let mut all_ids: Vec<NodeId> = Vec::with_capacity(spec.nodes.len());
        let mut metas: Vec<InnerNodeMeta> = Vec::with_capacity(spec.nodes.len());
        let mut explicit_output: Option<NodeId> = None;
        let mut last_audio_sink: Option<NodeId> = None;

        for node_spec in &spec.nodes {
            let node_id = generate_node_id();
            id_map.insert(node_spec.id.clone(), node_id);
            let mut graph_node: alloc::boxed::Box<dyn GraphNode> =
                if node_spec.module.eq_ignore_ascii_case(OUTPUT_MODULE_NAME) {
                    alloc::boxed::Box::new(audio_engine::modules::output::OutputNode::default())
                } else if node_spec.module.eq_ignore_ascii_case(MIXER_MODULE_NAME) {
                    alloc::boxed::Box::new(audio_engine::modules::mixer::MixerNode::default())
                } else if node_spec
                    .module
                    .eq_ignore_ascii_case(VISUALIZER_MODULE_NAME)
                {
                    super::create_audio_module(crate::types::constants::MODULE_AMPLIFIER)
                } else {
                    let canonical_module = super::resolve_canonical_module(&node_spec.module);
                    super::create_audio_module(&canonical_module)
                };
            graph_node.activate(self.sample_rate.max(1.0), self.max_frames.max(64));

            let mut ordered: Vec<(&str, f32)> = node_spec
                .params
                .iter()
                .map(|(k, &v)| (k.as_str(), v))
                .collect();
            ordered.sort_by_key(|(name, _)| (param_hydration_priority(name), *name));
            for (param_name, val) in ordered {
                if val.is_finite() {
                    graph_node.set_parameter(param_name, DataValue::Control(val));
                }
            }
            if let Some(sample_path) = node_spec.sample_path.as_deref()
                && !sample_path.is_empty()
            {
                graph_node.set_string_parameter("sample_path", sample_path);
            }

            let def = graph_node.definition();
            let accepts_midi = def.inputs.iter().any(|p| {
                p.data_types.contains(&DataType::Midi)
                    || p.name.eq_ignore_ascii_case(PORT_NAME_MIDI)
                    || p.name.eq_ignore_ascii_case(PORT_NAME_EVENTS)
            });
            let produces_audio = def
                .outputs
                .iter()
                .any(|p| p.data_types.contains(&DataType::Audio));
            if node_spec.module.eq_ignore_ascii_case(OUTPUT_MODULE_NAME) {
                explicit_output = Some(node_id);
            } else if produces_audio {
                last_audio_sink = Some(node_id);
            }

            let mut param_names: Vec<String> = graph_node
                .parameters()
                .into_iter()
                .map(|p| p.name)
                .collect();
            for input in &def.inputs {
                if input.data_types.contains(&DataType::Control)
                    && !param_names
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(&input.name))
                {
                    param_names.push(input.name.clone());
                }
            }

            definitions.push((node_id, def));
            all_ids.push(node_id);
            metas.push(InnerNodeMeta {
                id: node_spec.id.clone(),
                module: node_spec.module.clone(),
                node_id,
                accepts_midi,
                param_names,
            });
            if let Err(err) = queue.push(AudioCommand::SpawnNode(node_id, graph_node)) {
                tracing::warn!(error = ?err, node = %node_spec.id, "Failed to enqueue inner TonaRack node");
            }
        }

        let def_map: HashMap<NodeId, &NodeDefinition> =
            definitions.iter().map(|(id, def)| (*id, def)).collect();
        let serialized_wires: Vec<SerializedWire> = spec
            .wires
            .iter()
            .filter_map(|w| {
                let &src_id = id_map.get(&w.from_node)?;
                let &tgt_id = id_map.get(&w.to_node)?;
                let src_def = def_map.get(&src_id)?;
                let tgt_def = def_map.get(&tgt_id)?;
                let source_port = resolve_source_port(src_def, &w.from_port)?;
                let target_port = resolve_target_port(tgt_def, &w.to_port)?;
                Some(SerializedWire {
                    source_node: src_id,
                    source_port,
                    target_node: tgt_id,
                    target_port,
                })
            })
            .collect();
        drop(def_map);

        let (wires, layers) = match compile_topology(&all_ids, &serialized_wires, &definitions) {
            Ok(compiled) => compiled,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to compile inline TonaRack patch topology");
                return;
            }
        };

        let master = explicit_output.or(last_audio_sink);
        if let Err(err) = queue.push(AudioCommand::UpdateTopology {
            wires,
            execution_order: layers,
            definitions,
            modulations: Vec::new(),
        }) {
            tracing::warn!(error = ?err, "Failed to enqueue inner TonaRack UpdateTopology");
        }
        if let Err(err) = queue.push(AudioCommand::SetMasterOutput(master)) {
            tracing::warn!(error = ?err, "Failed to enqueue inner TonaRack SetMasterOutput");
        }
        engine.process_incoming_commands(&queue);

        self.active_patch_json = raw_json.to_string();
        self.spec = Some(spec);
        self.inner_state = Some(spin::Mutex::new(engine));
        self.inner_queue = queue;
        self.inner_nodes = metas;

        let replay: Vec<(String, f32)> = self
            .pending_params
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        for (name, val) in replay {
            self.dispatch_param_to_inner(&name, val);
        }
        if let Some(ref st) = self.inner_state {
            st.lock().process_incoming_commands(&self.inner_queue);
        }
    }

    fn dispatch_param_to_inner(&self, raw_name: &str, value: f32) {
        if self.inner_nodes.is_empty() {
            return;
        }
        let mut matched_any = false;
        if let Some(targets) = self
            .spec
            .as_ref()
            .and_then(|spec| spec.macros.get(raw_name))
        {
            for target in targets {
                for meta in &self.inner_nodes {
                    if meta.id.eq_ignore_ascii_case(&target.node)
                        || meta.module.eq_ignore_ascii_case(&target.node)
                    {
                        self.push_inner_param(meta.node_id, &target.param, value);
                        matched_any = true;
                    }
                }
            }
        }
        if matched_any {
            return;
        }

        if let Some((node_sel, param_sel)) = split_tonarack_node_param(raw_name) {
            for meta in &self.inner_nodes {
                if meta.id.eq_ignore_ascii_case(node_sel)
                    || meta.module.eq_ignore_ascii_case(node_sel)
                {
                    let resolved = resolve_inner_param_name(meta, param_sel)
                        .unwrap_or_else(|| param_sel.to_string());
                    self.push_inner_param(meta.node_id, &resolved, value);
                    matched_any = true;
                }
            }
            if matched_any {
                return;
            }
        }

        for meta in &self.inner_nodes {
            if let Some(resolved) = resolve_inner_param_name(meta, raw_name) {
                self.push_inner_param(meta.node_id, &resolved, value);
            }
        }
    }

    fn push_inner_param(&self, node_id: NodeId, param: &str, value: f32) {
        let key = static_param_cow(param);
        if let Err(err) = self
            .inner_queue
            .push(AudioCommand::UpdateParam(node_id, key, value))
        {
            tracing::debug!(error = ?err, param, "Inner TonaRack command queue full");
        }
    }

    fn dispatch_midi_to_inner(&self, event: TimedMidiEvent) {
        for meta in &self.inner_nodes {
            if meta.accepts_midi
                && let Err(err) = self
                    .inner_queue
                    .push(AudioCommand::InjectMidiEvent(meta.node_id, event))
            {
                tracing::debug!(error = ?err, node = %meta.id, "Inner TonaRack MIDI queue full");
            }
        }
    }
}

fn static_param_cow(param: &str) -> Cow<'static, str> {
    match param {
        "cutoff" => Cow::Borrowed("cutoff"),
        "res" => Cow::Borrowed("res"),
        "resonance" => Cow::Borrowed("resonance"),
        "drive" => Cow::Borrowed("drive"),
        "mix" => Cow::Borrowed("mix"),
        "gain" => Cow::Borrowed("gain"),
        "volume" => Cow::Borrowed("volume"),
        "decay" => Cow::Borrowed("decay"),
        "damping" => Cow::Borrowed("damping"),
        "rate" => Cow::Borrowed("rate"),
        "depth" => Cow::Borrowed("depth"),
        "warmth" => Cow::Borrowed("warmth"),
        "pan" => Cow::Borrowed("pan"),
        "attack" => Cow::Borrowed("attack"),
        "sustain" => Cow::Borrowed("sustain"),
        "release" => Cow::Borrowed("release"),
        "unison" => Cow::Borrowed("unison"),
        "detune" => Cow::Borrowed("detune"),
        "spread" => Cow::Borrowed("spread"),
        "osc_mix" => Cow::Borrowed("osc_mix"),
        "filter_cutoff" => Cow::Borrowed("filter_cutoff"),
        "filter_resonance" => Cow::Borrowed("filter_resonance"),
        "filter_env_amount" => Cow::Borrowed("filter_env_amount"),
        other => Cow::Owned(other.to_string()),
    }
}

const fn param_hydration_priority(name: &str) -> u8 {
    match name.as_bytes() {
        b"preset" | b"style" => 0,
        b"waveform" | b"osc1_waveform" | b"osc1_type" => 1,
        _ => 2,
    }
}

fn resolve_source_port(def: &NodeDefinition, requested: &str) -> Option<String> {
    if def.outputs.iter().any(|p| p.name == requested) {
        return Some(requested.to_string());
    }
    if requested == PORT_NAME_MIDI_OUT {
        if def
            .outputs
            .iter()
            .any(|p| p.name == PORT_NAME_MIDI_OUT_ZERO)
        {
            return Some(PORT_NAME_MIDI_OUT_ZERO.to_string());
        }
        if def.outputs.iter().any(|p| p.name == PORT_NAME_EVENTS) {
            return Some(PORT_NAME_EVENTS.to_string());
        }
    }
    def.outputs
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(requested))
        .map(|p| p.name.clone())
}

fn resolve_target_port(def: &NodeDefinition, requested: &str) -> Option<String> {
    if def.inputs.iter().any(|p| p.name == requested) {
        return Some(requested.to_string());
    }
    if requested == PORT_NAME_IN {
        if def.inputs.iter().any(|p| p.name == PORT_NAME_INPUT) {
            return Some(PORT_NAME_INPUT.to_string());
        }
        if def.inputs.iter().any(|p| p.name == PORT_NAME_EVENTS) {
            return Some(PORT_NAME_EVENTS.to_string());
        }
        if def.inputs.iter().any(|p| p.name == PORT_NAME_MIDI) {
            return Some(PORT_NAME_MIDI.to_string());
        }
    } else if requested == PORT_NAME_INPUT && def.inputs.iter().any(|p| p.name == PORT_NAME_IN) {
        return Some(PORT_NAME_IN.to_string());
    }
    def.inputs
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(requested))
        .map(|p| p.name.clone())
}

fn resolve_inner_param_name(meta: &InnerNodeMeta, candidate: &str) -> Option<String> {
    if let Some(exact) = meta
        .param_names
        .iter()
        .find(|n| n.eq_ignore_ascii_case(candidate))
    {
        return Some(exact.clone());
    }
    let aliases: &[&str] = match candidate.to_ascii_lowercase().as_str() {
        "res" | "q" => &["resonance", "res", "q"],
        "resonance" => &["res", "q"],
        "freq" | "frequency" | "fc" => &["cutoff", "frequency", "freq"],
        "cutoff" => &["frequency", "freq"],
        "drv" => &["drive"],
        "wet" => &["mix"],
        "vol" | "volume" => &["gain", "volume"],
        _ => &[],
    };
    for alias in aliases {
        if let Some(found) = meta
            .param_names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(alias))
        {
            return Some(found.clone());
        }
    }
    None
}

impl GraphNode for TonaRackSubgraphNode {
    impl_graph_node_as_any!(TonaRackSubgraphNode);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(NODE_DISPLAY_NAME),
            inputs: vec![
                PortDefinition::new(
                    PORT_NAME_IN,
                    vec![DataType::Midi, DataType::Audio],
                    PortType::Optional,
                    "MIDI / Stereo Audio Input",
                ),
                PortDefinition::new(
                    PORT_NAME_MIDI,
                    vec![DataType::Midi],
                    PortType::Optional,
                    "MIDI Event Input",
                ),
            ],
            outputs: vec![PortDefinition::new(
                PORT_NAME_OUT,
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo Audio Output",
            )],
        }
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn is_bypassed(&self) -> bool {
        self.bypassed
    }

    fn set_bypass(&mut self, bypass: bool) {
        self.bypassed = bypass;
        self.fallback.set_bypass(bypass);
    }

    fn activate(&mut self, sample_rate: f64, max_frames: usize) {
        self.sample_rate = sample_rate.max(1.0);
        self.max_frames = max_frames.max(64);
        self.fallback.activate(self.sample_rate, self.max_frames);
        if let Some(spec) = self.spec.clone()
            && !self.active_patch_json.is_empty()
        {
            let raw = self.active_patch_json.clone();
            self.rebuild_inner_engine(&raw, spec);
        }
    }

    fn reset(&mut self) {
        self.fallback.reset();
        if let Some(spec) = self.spec.clone()
            && !self.active_patch_json.is_empty()
        {
            let raw = self.active_patch_json.clone();
            self.rebuild_inner_engine(&raw, spec);
        }
    }

    fn parameters(&self) -> Vec<ParameterDefinition> {
        self.fallback.parameters()
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control()
            && v.is_finite()
        {
            self.pending_params.insert(name.to_string(), v);
            self.dispatch_param_to_inner(name, v);
        }
        self.fallback.set_parameter(name, value);
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if let Some(&v) = self.pending_params.get(name) {
            return Some(DataValue::Control(v));
        }
        self.fallback.get_parameter(name)
    }

    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name.eq_ignore_ascii_case(PARAM_PATCH) {
            self.load_patch_json(value);
        }
    }

    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name.eq_ignore_ascii_case(PARAM_PATCH) && !self.active_patch_json.is_empty() {
            return Some(self.active_patch_json.clone());
        }
        None
    }

    fn handle_midi_event(&mut self, event: TimedMidiEvent) {
        if self.inner_state.is_some() {
            self.dispatch_midi_to_inner(event);
        } else {
            self.fallback.handle_midi_event(event);
        }
    }

    fn handle_message(&mut self, message: GraphMessage) {
        if self.inner_state.is_some() {
            match message {
                GraphMessage::SingleMidiEvent(ev) => self.dispatch_midi_to_inner(ev),
                GraphMessage::MidiEvent(events) => {
                    for ev in events {
                        self.dispatch_midi_to_inner(ev);
                    }
                }
                other => {
                    for meta in &self.inner_nodes {
                        if meta.accepts_midi
                            && let Err(err) = self
                                .inner_queue
                                .push(AudioCommand::SendNodeMessage(meta.node_id, other.clone()))
                        {
                            tracing::debug!(error = ?err, "Inner TonaRack message queue full");
                        }
                    }
                }
            }
        } else {
            self.fallback.handle_message(message);
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        if self.inner_state.is_none() {
            return self.fallback.process_buffer(inputs, frames, pool, ctx);
        }

        let mut audio_in = None;
        for val in inputs.drain_all() {
            match val {
                DataValue::Audio(buf) => {
                    if let Some(prev) = audio_in.replace(buf) {
                        prev.recycle(pool);
                    }
                }
                DataValue::Midi(events) => {
                    for &ev in &*events {
                        self.dispatch_midi_to_inner(ev);
                    }
                    DataValue::Midi(events).recycle(pool);
                }
                other => other.recycle(pool),
            }
        }
        inputs.truncate(0);

        if self.bypassed {
            let out = audio_in.unwrap_or_else(|| {
                pool.get_audio_buffer_zeroed(frames, ctx.channels.max(STEREO_CHANNELS))
            });
            inputs.push(DataValue::Audio(out));
            return inputs;
        }

        let channels = ctx.channels.max(STEREO_CHANNELS);
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        if let Some(ref st) = self.inner_state {
            let mut engine = st.lock();
            engine.transport = ctx.transport.clone();
            let in_slice = audio_in
                .as_ref()
                .map(audio_engine::graph::AudioBuffer::as_raw);
            engine.process(out_buf.as_raw_mut(), in_slice, &self.inner_queue);
        }
        if let Some(buf) = audio_in {
            buf.recycle(pool);
        }
        inputs.push(DataValue::Audio(out_buf));
        inputs
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::events::{MidiEvent, TimedMidiEvent};
    use tona_studio_protocol::tonarack_patch::{
        TONARACK_PATCH_SCHEMA_VERSION, TonaRackMacroTargetSpec, TonaRackPatchNodeSpec,
        TonaRackPatchWireSpec,
    };

    use super::*;

    fn sample_synth_filter_patch_json(cutoff_hz: f32) -> String {
        let mut filter_params = BTreeMap::new();
        filter_params.insert(String::from("cutoff"), cutoff_hz);
        filter_params.insert(String::from("resonance"), 0.25);

        let mut macros = BTreeMap::new();
        macros.insert(
            String::from("wobble"),
            vec![TonaRackMacroTargetSpec {
                node: String::from("filt"),
                param: String::from("cutoff"),
            }],
        );

        let spec = TonaRackPatchSpec {
            version: TONARACK_PATCH_SCHEMA_VERSION,
            nodes: vec![
                TonaRackPatchNodeSpec {
                    id: String::from("synth"),
                    module: String::from("PolySynth"),
                    params: BTreeMap::new(),
                    sample_path: None,
                    position: Some([0.0, 0.0]),
                },
                TonaRackPatchNodeSpec {
                    id: String::from("filt"),
                    module: String::from("Ladder Filter"),
                    params: filter_params,
                    sample_path: None,
                    position: Some([280.0, 0.0]),
                },
                TonaRackPatchNodeSpec {
                    id: String::from("out"),
                    module: String::from("Output"),
                    params: BTreeMap::new(),
                    sample_path: None,
                    position: Some([560.0, 0.0]),
                },
            ],
            wires: vec![
                TonaRackPatchWireSpec {
                    from_node: String::from("synth"),
                    from_port: String::from("out"),
                    to_node: String::from("filt"),
                    to_port: String::from("in"),
                },
                TonaRackPatchWireSpec {
                    from_node: String::from("filt"),
                    from_port: String::from("out"),
                    to_node: String::from("out"),
                    to_port: String::from("in"),
                },
            ],
            macros,
        };
        serde_json::to_string(&spec).expect("serialize test patch")
    }

    fn render_rms(node: &mut TonaRackSubgraphNode, blocks: usize) -> f32 {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(DEFAULT_SAMPLE_RATE_HZ as f32, STEREO_CHANNELS, 10_000);
        let mut sum_sq = 0.0_f64;
        let mut count = 0usize;
        for _ in 0..blocks {
            let mut out = node.process_buffer(DataBatch::new(Vec::new()), 128, &mut pool, &ctx);
            for val in out.drain_all() {
                if let DataValue::Audio(buf) = val {
                    for &s in buf.as_raw() {
                        sum_sq += f64::from(s) * f64::from(s);
                        count += 1;
                    }
                    buf.recycle(&mut pool);
                }
            }
        }
        if count == 0 {
            0.0
        } else {
            libm::sqrt(sum_sq / count as f64) as f32
        }
    }

    #[test]
    fn inline_patch_renders_midi_and_responds_to_macro_and_node_automation() {
        let patch = sample_synth_filter_patch_json(180.0);
        let mut dark = TonaRackSubgraphNode::new(Some(&patch));
        dark.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        assert!(dark.has_active_patch());
        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        };
        dark.handle_midi_event(note_on);
        let dark_rms = render_rms(&mut dark, 12);
        assert!(
            dark_rms > 1e-4,
            "inline TonaRack patch must produce audible output on NoteOn, got rms={dark_rms}"
        );

        let mut bright_macro = TonaRackSubgraphNode::new(Some(&patch));
        bright_macro.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        bright_macro.set_parameter("wobble", DataValue::Control(14_000.0));
        bright_macro.handle_midi_event(note_on);
        let macro_rms = render_rms(&mut bright_macro, 12);
        assert!(
            macro_rms > dark_rms * 1.15,
            "macro automation `wobble` must open filter cutoff (dark={dark_rms}, macro={macro_rms})"
        );

        let mut bright_direct = TonaRackSubgraphNode::new(Some(&patch));
        bright_direct.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        bright_direct.set_parameter("filt__cutoff", DataValue::Control(14_000.0));
        bright_direct.handle_midi_event(note_on);
        let direct_rms = render_rms(&mut bright_direct, 12);
        assert!(
            direct_rms > dark_rms * 1.15,
            "direct `<node>__<param>` automation must open filter cutoff (dark={dark_rms}, direct={direct_rms})"
        );
    }

    #[test]
    fn default_embedded_patch_sounds_warm_stereo_and_clean() {
        let mut node = TonaRackSubgraphNode::new(None);
        node.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        assert!(node.has_active_patch());

        // Must stay dead silent before any MIDI notes arrive (no self-playing internal sequencers).
        let idle_rms = render_rms(&mut node, 6);
        assert!(
            idle_rms < 1e-6,
            "default embedded plugin patch must not self-play before NoteOn (rms={idle_rms})"
        );

        // Play a warm C minor 7 chord (C3, G3, Bb3, Eb4) and inspect headroom, DC, and stereo width.
        for midi_note in [48u8, 55, 58, 63] {
            node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: midi_note,
                    velocity: 0.78,
                },
            });
        }
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(DEFAULT_SAMPLE_RATE_HZ as f32, STEREO_CHANNELS, 10_000);
        let mut sum_sq = 0.0_f64;
        let mut sum_l_sq = 0.0_f64;
        let mut sum_r_sq = 0.0_f64;
        let mut sum_lr = 0.0_f64;
        let mut sum_dc = 0.0_f64;
        let mut diff_sq = 0.0_f64;
        let mut peak = 0.0_f32;
        let mut max_step = 0.0_f32;
        let mut prev_l = 0.0_f32;
        let mut prev_r = 0.0_f32;
        let mut frames_total = 0usize;
        for _ in 0..80 {
            let mut out = node.process_buffer(DataBatch::new(Vec::new()), 128, &mut pool, &ctx);
            for val in out.drain_all() {
                if let DataValue::Audio(buf) = val {
                    let raw = buf.as_raw();
                    for &[l, r] in raw.as_chunks::<STEREO_CHANNELS>().0 {
                        assert!(l.is_finite() && r.is_finite(), "non-finite sample rendered");
                        peak = peak.max(l.abs()).max(r.abs());
                        max_step = max_step.max((l - prev_l).abs()).max((r - prev_r).abs());
                        prev_l = l;
                        prev_r = r;
                        sum_sq += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
                        sum_l_sq += f64::from(l) * f64::from(l);
                        sum_r_sq += f64::from(r) * f64::from(r);
                        sum_lr += f64::from(l) * f64::from(r);
                        sum_dc += f64::from(l) + f64::from(r);
                        let d = f64::from(l - r);
                        diff_sq += d * d;
                        frames_total += 1;
                    }
                    buf.recycle(&mut pool);
                }
            }
        }
        let rms = libm::sqrt(sum_sq / (frames_total * STEREO_CHANNELS) as f64) as f32;
        let dc = (sum_dc / (frames_total * STEREO_CHANNELS) as f64).abs() as f32;
        let stereo_diff_rms = libm::sqrt(diff_sq / frames_total as f64) as f32;
        let crest = if rms > 0.0 { peak / rms } else { 0.0 };
        let corr_denom = libm::sqrt((sum_l_sq * sum_r_sq).max(1e-12));
        let lr_corr = (sum_lr / corr_denom) as f32;
        assert!(
            rms > 0.02,
            "default patch chord should have healthy audible RMS, got {rms}"
        );
        assert!(
            peak < 0.92,
            "default patch 4-voice chord must stay below -0.7 dBFS headroom, got peak={peak}"
        );
        assert!(
            crest > 2.0,
            "default patch chord should keep musical transient dynamics (crest={crest})"
        );
        assert!(
            max_step < 0.35,
            "excessive sample discontinuity / click detected: max_step={max_step}"
        );
        assert!(dc < 0.015, "excessive DC offset in default patch: {dc}");
        assert!(
            stereo_diff_rms > 5e-4,
            "Ensemble Chorus + Plate Reverb must create genuine stereo width (L-R rms={stereo_diff_rms})"
        );
        assert!(
            (-0.2..0.995).contains(&lr_corr),
            "stereo L/R correlation must be wide yet mono-compatible (got {lr_corr})"
        );

        let mut soft = TonaRackSubgraphNode::new(None);
        soft.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        soft.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.28,
            },
        });
        let soft_rms = render_rms(&mut soft, 24);
        let mut loud = TonaRackSubgraphNode::new(None);
        loud.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
        loud.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.88,
            },
        });
        let loud_rms = render_rms(&mut loud, 24);
        assert!(
            loud_rms > soft_rms * 1.4,
            "velocity sensitivity must scale dynamics meaningfully (soft={soft_rms}, loud={loud_rms})"
        );

        for midi_note in [48u8, 55, 58, 63] {
            node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: midi_note,
                    velocity: 0.0,
                },
            });
        }
        let release_rms = render_rms(&mut node, 280);
        assert!(release_rms.is_finite(), "non-finite release RMS");
        let tail_rms = render_rms(&mut node, 16);
        assert!(
            tail_rms < rms * 0.25,
            "release tail must decay cleanly after NoteOff (sustain={rms}, tail={tail_rms})"
        );
    }
}
