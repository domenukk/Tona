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
const PORT_NAME_PARAM_MOD_IN: &str = "param_mod_in";
const PORT_NAME_EVENTS: &str = "events";
const PORT_NAME_MIDI_OUT: &str = "midi_out";
const PORT_NAME_MIDI_OUT_ZERO: &str = "midi_out_0";
const PARAM_MOD_ID_KEY: &str = "param_mod_id";

const PORT_IDX_IN: usize = 0;

const EXTRA_PLUGIN_MOD_PORTS: &[&str] = &["res", "drive", "detune", "mix", "volume", "frequency"];

const NODE_DISPLAY_NAME: &str = "TonaRack";

/// Minimum clamped cutoff/frequency in Hz when applying modulation.
const MIN_MOD_CUTOFF_HZ: f32 = 20.0;
/// Maximum clamped cutoff/frequency in Hz when applying modulation.
const MAX_MOD_CUTOFF_HZ: f32 = 20_000.0;
/// Default base cutoff in Hz when a patch omits an explicit `cutoff` / `frequency` parameter.
const DEFAULT_MOD_BASE_CUTOFF_HZ: f32 = 1_800.0;
/// Octave sweep per unit normalized `[-1.0, +1.0]` cutoff modulation (matches `PolySynthNode`).
const NORMALIZED_FREQ_MOD_OCTAVES: f32 = 3.0;
/// Magnitude ceiling for normalized `[-1.0, +1.0]` bipolar modulation; any block exceeding this
/// latches additive-Hz modulation (`base + delta_hz`) so Hz LFO zero-crossings never jump modes.
const NORMALIZED_FREQ_MOD_CEILING: f32 = 1.05;

#[derive(Debug, Clone, Copy)]
struct ModBlockSample {
    value: f32,
    block_peak: f32,
}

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
    input_ports: Vec<PortDefinition>,
    active_patch_json: String,
    spec: Option<TonaRackPatchSpec>,
    inner_state: Option<spin::Mutex<AudioThreadState>>,
    inner_queue: CommandQueue,
    inner_nodes: Vec<InnerNodeMeta>,
    pending_params: BTreeMap<String, f32>,
    pending_mod_updates: Vec<(usize, ModBlockSample)>,
    freq_mod_hz_latched: bool,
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
        let fallback = PolySynthNode::new(DEFAULT_FALLBACK_POLY_VOICES);
        let input_ports = build_subgraph_input_ports(&fallback, None);
        let initial_mod_cap = input_ports.len();
        let mut node = Self {
            fallback,
            input_ports,
            active_patch_json: String::new(),
            spec: None,
            inner_state: None,
            inner_queue: CommandQueue::with_capacity(INNER_COMMAND_QUEUE_CAPACITY),
            inner_nodes: Vec::new(),
            pending_params: BTreeMap::new(),
            pending_mod_updates: Vec::with_capacity(initial_mod_cap),
            freq_mod_hz_latched: false,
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
            self.input_ports = build_subgraph_input_ports(&self.fallback, None);
            self.sync_mod_scratch_capacity();
            self.freq_mod_hz_latched = false;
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
            self.input_ports = build_subgraph_input_ports(&self.fallback, Some(&parsed));
            self.sync_mod_scratch_capacity();
            self.freq_mod_hz_latched = false;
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
        self.input_ports = build_subgraph_input_ports(&self.fallback, Some(&spec));
        self.sync_mod_scratch_capacity();
        self.freq_mod_hz_latched = false;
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

    fn base_param_for(&self, param_name: &str) -> Option<f32> {
        if let Some(&v) = self.pending_params.get(param_name) {
            return Some(v);
        }
        for (k, &v) in &self.pending_params {
            if k.eq_ignore_ascii_case(param_name) {
                return Some(v);
            }
        }
        let spec = self.spec.as_ref()?;
        if let Some(targets) = spec.macros.get(param_name)
            && let Some(first) = targets.first()
        {
            for n in &spec.nodes {
                if (n.id.eq_ignore_ascii_case(&first.node)
                    || n.module.eq_ignore_ascii_case(&first.node))
                    && let Some(&v) = n.params.get(&first.param)
                {
                    return Some(v);
                }
            }
        }
        for n in &spec.nodes {
            for (k, &v) in &n.params {
                if k.eq_ignore_ascii_case(param_name) {
                    return Some(v);
                }
            }
        }
        None
    }

    fn sync_mod_scratch_capacity(&mut self) {
        if self.pending_mod_updates.capacity() < self.input_ports.len() {
            let additional = self
                .input_ports
                .len()
                .saturating_sub(self.pending_mod_updates.len());
            self.pending_mod_updates.reserve(additional);
        }
    }

    fn resolve_relative_mod_value(&mut self, param_name: &str, sample: ModBlockSample) -> f32 {
        let is_freq = param_name.eq_ignore_ascii_case("cutoff")
            || param_name.eq_ignore_ascii_case("frequency");
        let base = self.base_param_for(param_name).unwrap_or(if is_freq {
            DEFAULT_MOD_BASE_CUTOFF_HZ
        } else {
            0.0
        });
        if is_freq {
            if sample.block_peak > NORMALIZED_FREQ_MOD_CEILING {
                self.freq_mod_hz_latched = true;
            }
            if self.freq_mod_hz_latched {
                (base + sample.value).clamp(MIN_MOD_CUTOFF_HZ, MAX_MOD_CUTOFF_HZ)
            } else {
                (base.max(MIN_MOD_CUTOFF_HZ)
                    * libm::exp2f(sample.value * NORMALIZED_FREQ_MOD_OCTAVES))
                .clamp(MIN_MOD_CUTOFF_HZ, MAX_MOD_CUTOFF_HZ)
            }
        } else {
            base + sample.value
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

fn build_subgraph_input_ports(
    fallback: &PolySynthNode,
    spec: Option<&TonaRackPatchSpec>,
) -> Vec<PortDefinition> {
    let fallback_def = fallback.definition();
    let mut ports =
        Vec::with_capacity(fallback_def.inputs.len() + EXTRA_PLUGIN_MOD_PORTS.len() + 6);
    ports.push(PortDefinition::new(
        PORT_NAME_IN,
        vec![DataType::Midi, DataType::Audio],
        PortType::Optional,
        "MIDI / Stereo Audio Input",
    ));
    for p in fallback_def.inputs.into_iter().skip(1) {
        ports.push(PortDefinition::new(
            &p.name,
            vec![DataType::Audio, DataType::Control],
            PortType::Optional,
            &p.documentation,
        ));
    }
    ports.push(PortDefinition::new(
        PORT_NAME_MIDI,
        vec![DataType::Midi],
        PortType::Optional,
        "MIDI Event Input",
    ));
    ports.push(PortDefinition::new(
        PORT_NAME_PARAM_MOD_IN,
        vec![DataType::Audio, DataType::Control],
        PortType::Optional,
        "Plugin Parameter Modulation Input",
    ));
    for &extra in EXTRA_PLUGIN_MOD_PORTS {
        if !ports.iter().any(|p| p.name.eq_ignore_ascii_case(extra)) {
            ports.push(PortDefinition::new(
                extra,
                vec![DataType::Audio, DataType::Control],
                PortType::Optional,
                "Modulation Input",
            ));
        }
    }
    if let Some(patch_spec) = spec {
        for macro_name in patch_spec.macros.keys() {
            if !ports
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(macro_name))
            {
                ports.push(PortDefinition::new(
                    macro_name,
                    vec![DataType::Audio, DataType::Control],
                    PortType::Optional,
                    "Macro Modulation Input",
                ));
            }
        }
    }
    ports
}

const fn plugin_param_name_for_mod_id(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("gain"),
        1 => Some("cutoff"),
        2 => Some("resonance"),
        3 => Some("pan"),
        4 => Some("attack"),
        5 => Some("frequency"),
        6 => Some("volume"),
        7 => Some("release"),
        8 => Some("detune"),
        9 => Some("drive"),
        10 => Some("mix"),
        _ => None,
    }
}

fn extract_modulation_sample(val: DataValue, pool: &mut AudioBufferPool) -> Option<ModBlockSample> {
    match val {
        DataValue::Control(v) => v.is_finite().then_some(ModBlockSample {
            value: v,
            block_peak: v.abs(),
        }),
        DataValue::Audio(buf) => {
            let raw = buf.as_raw();
            let first = raw.first().copied().filter(|v| v.is_finite());
            let mut block_peak = 0.0_f32;
            for &s in raw {
                if s.is_finite() {
                    block_peak = block_peak.max(s.abs());
                }
            }
            buf.recycle(pool);
            first.map(|value| ModBlockSample { value, block_peak })
        }
        other => {
            other.recycle(pool);
            None
        }
    }
}

impl GraphNode for TonaRackSubgraphNode {
    impl_graph_node_as_any!(TonaRackSubgraphNode);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(NODE_DISPLAY_NAME),
            inputs: self.input_ports.clone(),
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
            let fallback_port_count = self.fallback.definition().inputs.len();
            if inputs.len() > fallback_port_count {
                let mut trimmed = pool.get_data_batch(fallback_port_count);
                for (idx, val) in inputs.drain_all().enumerate() {
                    if idx < fallback_port_count {
                        trimmed.push(val);
                    } else {
                        val.recycle(pool);
                    }
                }
                inputs.return_to_pool(pool);
                return self.fallback.process_buffer(trimmed, frames, pool, ctx);
            }
            return self.fallback.process_buffer(inputs, frames, pool, ctx);
        }

        let mut audio_in = None;
        self.pending_mod_updates.clear();
        for (port_idx, val) in inputs.drain_all().enumerate() {
            let port_name = self
                .input_ports
                .get(port_idx)
                .map_or("", |p| p.name.as_str());
            if port_idx == PORT_IDX_IN {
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
            } else if port_name == PORT_NAME_MIDI {
                match val {
                    DataValue::Midi(events) => {
                        for &ev in &*events {
                            self.dispatch_midi_to_inner(ev);
                        }
                        DataValue::Midi(events).recycle(pool);
                    }
                    other => other.recycle(pool),
                }
            } else if port_idx < self.pending_mod_updates.capacity() {
                if let Some(mod_sample) = extract_modulation_sample(val, pool) {
                    self.pending_mod_updates.push((port_idx, mod_sample));
                }
            } else {
                val.recycle(pool);
            }
        }
        inputs.truncate(0);

        let update_count = self.pending_mod_updates.len();
        for idx in 0..update_count {
            let (port_idx, mod_sample) = self.pending_mod_updates[idx];
            let Some(port) = self.input_ports.get(port_idx) else {
                continue;
            };
            if port.name == PORT_NAME_PARAM_MOD_IN {
                if let Some(&raw_id) = self.pending_params.get(PARAM_MOD_ID_KEY)
                    && raw_id >= 0.0
                    && let Some(mapped) = plugin_param_name_for_mod_id(raw_id.round() as u32)
                {
                    let eff = self.resolve_relative_mod_value(mapped, mod_sample);
                    self.dispatch_param_to_inner(mapped, eff);
                }
            } else if port.name.eq_ignore_ascii_case("cutoff") {
                let eff = self.resolve_relative_mod_value("cutoff", mod_sample);
                self.dispatch_param_to_inner("cutoff", eff);
            } else if port.name.eq_ignore_ascii_case("frequency") {
                let eff = self.resolve_relative_mod_value("frequency", mod_sample);
                self.dispatch_param_to_inner("frequency", eff);
            } else if !port.name.is_empty() {
                self.dispatch_param_to_inner(&port.name, mod_sample.value);
            }
        }
        self.pending_mod_updates.clear();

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
mod tests;
