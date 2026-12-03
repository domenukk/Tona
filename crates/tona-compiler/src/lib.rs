//! Ahead-of-Time (`AOT`) patch compiler translating `SerializedGraph` JSON into Cranelift native
//! object files or C99 source (`c-fallback` / 32-bit ARM).
//!
//! ## Example
//!
//! ```rust
//! use tona_compiler::{c_backend::emit_c, parse_graph, toposort};
//!
//! let json = r#"{
//!     "nodes": {
//!         "00000000-0000-0000-0000-000000000001": {
//!             "id": "00000000-0000-0000-0000-000000000001",
//!             "module_type": "OscillatorNode",
//!             "parameters": {"frequency": 440.0},
//!             "position": [0.0, 0.0]
//!         }
//!     },
//!     "wires": []
//! }"#;
//! let graph = parse_graph(json).expect("valid patch JSON");
//! let order = toposort(&graph).expect("topological order");
//! let c_source = emit_c(&graph, &order).expect("C99 emission");
//! assert!(c_source.contains("aot_process_oscillatornode"));
//! ```

pub mod c_backend;

use std::collections::{HashMap, VecDeque};

use audio_engine::{
    buffer_pool::MAX_FRAMES,
    graph::NodeId,
    persistence::{SerializedGraph, SerializedNode},
};
pub use c_backend::emit_c;
use cranelift::prelude::*;
use cranelift_module::{DataDescription, DataId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

/// Number of interleaved audio channels (stereo).
pub const CHANNELS: usize = 2;

/// Maximum number of audio samples (floats) per processing block.
pub const MAX_SAMPLES: usize = MAX_FRAMES * CHANNELS;

/// Byte size of a single `f32` audio sample.
const F32_SAMPLE_BYTES: usize = std::mem::size_of::<f32>();

/// Byte stride of a single interleaved stereo frame (`2 * sizeof(f32) = 8`).
const STEREO_FRAME_BYTES: i64 = (CHANNELS * F32_SAMPLE_BYTES) as i64;

/// Byte offset of the right channel (`ch1`) within an interleaved stereo frame.
const RIGHT_CHANNEL_BYTE_OFFSET: i32 = F32_SAMPLE_BYTES as i32;

/// SIMD-friendly 16-byte alignment applied to emitted Cranelift static data sections.
const DATA_SECTION_ALIGNMENT: u64 = 16;

/// Intermediate representation of a parsed and validated patch graph, ready for compilation.
#[derive(Debug, Clone)]
pub struct PatchGraph {
    /// Deserialized patch graph with nodes and wires.
    pub graph: SerializedGraph,
    /// Deterministically sorted `(NodeId, SerializedNode)` pairs.
    pub sorted_nodes: Vec<(NodeId, SerializedNode)>,
    /// Mapping from `NodeId` to index in `sorted_nodes` and emitted `node_states`.
    pub node_to_index: HashMap<NodeId, usize>,
}

/// Source or target port channel selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortChannelMode {
    /// Interleaved stereo pair (`L` and `R`).
    Stereo,
    /// Left channel only (`ch0`).
    LeftOnly,
    /// Right channel only (`ch1`).
    RightOnly,
}

/// Classifies a port name into [`PortChannelMode`].
#[must_use]
pub fn classify_port_channel(port: &str) -> PortChannelMode {
    match port.trim().to_ascii_lowercase().as_str() {
        "out_l" | "left" | "l" | "in_l" | "ch0" => PortChannelMode::LeftOnly,
        "out_r" | "right" | "r" | "in_r" | "ch1" => PortChannelMode::RightOnly,
        _ => PortChannelMode::Stereo,
    }
}

/// Returns `true` when `port` denotes an audio-rate input port rather than a modulation parameter.
#[must_use]
pub fn is_audio_input_port(port: &str) -> bool {
    let lower = port.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "in" | "input"
            | "audio"
            | "audio_in"
            | "in_a"
            | "in_b"
            | "in_l"
            | "in_r"
            | "left"
            | "right"
            | "main"
            | "sidechain"
            | "carrier"
            | "modulator"
    ) || lower.starts_with("in_")
        || lower.starts_with("ch")
        || lower.starts_with("audio")
}

/// Validates that `module_type` is a non-empty strict ASCII `[A-Za-z0-9_]+` identifier and returns
/// its canonical lowercase symbol suffix.
pub(crate) fn validate_module_type_ident(
    module_type: &str,
    node_id: NodeId,
) -> Result<String, String> {
    if module_type.is_empty()
        || !module_type
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(format!(
            "Invalid module_type '{module_type}' on node {node_id:?}: expected strict ASCII [A-Za-z0-9_]+"
        ));
    }
    Ok(module_type.to_ascii_lowercase())
}

/// Returns deterministically sorted `(param_name, value)` pairs for `node`, rejecting any
/// non-finite (`NaN`, `+Inf`, `-Inf`) float parameter value.
pub(crate) fn sorted_validated_node_parameters(
    node_id: NodeId,
    node: &SerializedNode,
) -> Result<Vec<(&str, f32)>, String> {
    let mut params: Vec<(&str, f32)> = Vec::with_capacity(node.parameters.len());
    for (name, &val) in &node.parameters {
        if name.is_empty() {
            return Err(format!("Empty parameter name on node {node_id:?}"));
        }
        if !val.is_finite() {
            return Err(format!(
                "Non-finite float value ({val}) for parameter '{name}' on node {node_id:?}"
            ));
        }
        params.push((name.as_str(), val));
    }
    params.sort_by_key(|(k, _)| *k);
    Ok(params)
}

pub(crate) fn lookup_node_index(
    graph: &PatchGraph,
    node_id: NodeId,
    context: &str,
) -> Result<usize, String> {
    graph
        .node_to_index
        .get(&node_id)
        .copied()
        .ok_or_else(|| format!("{context} references unknown node {node_id:?}"))
}

/// Validates all node identifiers, parameter finiteness, non-empty ports, and wire endpoints.
pub(crate) fn validate_graph_invariants(graph: &PatchGraph) -> Result<(), String> {
    for (node_id, node) in &graph.sorted_nodes {
        validate_module_type_ident(&node.module_type, *node_id)?;
        sorted_validated_node_parameters(*node_id, node)?;
    }
    for (node_id, node) in &graph.graph.nodes {
        validate_module_type_ident(&node.module_type, *node_id)?;
        sorted_validated_node_parameters(*node_id, node)?;
        lookup_node_index(graph, *node_id, "graph.nodes")?;
    }
    for wire in &graph.graph.wires {
        if wire.source_port.trim().is_empty() {
            return Err(format!(
                "Wire from {:?} to {:?} has empty source_port",
                wire.source_node, wire.target_node
            ));
        }
        if wire.target_port.trim().is_empty() {
            return Err(format!(
                "Wire from {:?} to {:?} has empty target_port",
                wire.source_node, wire.target_node
            ));
        }
        lookup_node_index(graph, wire.source_node, "Wire source_node")?;
        lookup_node_index(graph, wire.target_node, "Wire target_node")?;
    }
    Ok(())
}

/// Parses JSON into a validated [`PatchGraph`] with sorted nodes and index mapping.
///
/// # Errors
///
/// Returns an error if `json` is malformed or violates module identifier, finite parameter, or
/// wire endpoint invariants.
pub fn parse_graph(json: &str) -> Result<PatchGraph, String> {
    let graph: SerializedGraph = serde_json::from_str(json).map_err(|e| e.to_string())?;

    let mut sorted_nodes: Vec<_> = graph
        .nodes
        .iter()
        .map(|(id, node)| (*id, node.clone()))
        .collect();
    sorted_nodes.sort_by_key(|(id, _)| *id);

    let mut node_to_index = HashMap::with_capacity(sorted_nodes.len());
    for (i, (id, _)) in sorted_nodes.iter().enumerate() {
        node_to_index.insert(*id, i);
    }

    let patch_graph = PatchGraph {
        graph,
        sorted_nodes,
        node_to_index,
    };
    validate_graph_invariants(&patch_graph)?;
    Ok(patch_graph)
}

/// Performs deterministic topological sort with cycle fallback on the validated patch graph.
///
/// # Errors
///
/// Returns an error if `graph` violates graph invariants or contains wires pointing to unknown
/// nodes.
pub fn toposort(graph: &PatchGraph) -> Result<Vec<NodeId>, String> {
    validate_graph_invariants(graph)?;
    let mut in_degrees: HashMap<NodeId, usize> =
        graph.sorted_nodes.iter().map(|(id, _)| (*id, 0)).collect();
    let mut adj: HashMap<NodeId, Vec<NodeId>> = graph
        .sorted_nodes
        .iter()
        .map(|(id, _)| (*id, Vec::new()))
        .collect();
    for wire in &graph.graph.wires {
        adj.get_mut(&wire.source_node)
            .ok_or_else(|| format!("Wire references unknown source node {:?}", wire.source_node))?
            .push(wire.target_node);
        *in_degrees.get_mut(&wire.target_node).ok_or_else(|| {
            format!("Wire references unknown target node {:?}", wire.target_node)
        })? += 1;
    }
    let mut initial_ready: Vec<NodeId> = in_degrees
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(id, _)| *id)
        .collect();
    initial_ready.sort();
    let mut queue: VecDeque<NodeId> = initial_ready.into_iter().collect();
    let mut topo_order = Vec::with_capacity(graph.sorted_nodes.len());
    while let Some(id) = queue.pop_front() {
        topo_order.push(id);
        if let Some(neighbors) = adj.get(&id) {
            for &neighbor in neighbors {
                if let Some(d) = in_degrees.get_mut(&neighbor) {
                    *d -= 1;
                    if *d == 0 {
                        queue.push_back(neighbor);
                    }
                }
            }
        }
    }
    if topo_order.len() != graph.sorted_nodes.len() {
        for (id, _) in &graph.sorted_nodes {
            if !topo_order.contains(id) {
                topo_order.push(*id);
            }
        }
    }
    Ok(topo_order)
}

fn usize_to_i64(val: usize, label: &str) -> Result<i64, String> {
    i64::try_from(val).map_err(|err| format!("{label} ({val}) overflows i64: {err}"))
}

fn usize_to_i32(val: usize, label: &str) -> Result<i32, String> {
    i32::try_from(val).map_err(|err| format!("{label} ({val}) overflows i32: {err}"))
}

/// Emits an inline Cranelift per-frame loop filling `tmp_in_ptr[0 .. 2*frames]` with the exact
/// `classify_port_channel` semantics of [`emit_c`] (`Stereo`, `LeftOnly`, `RightOnly`).
fn emit_cranelift_channel_mix_loop(
    builder: &mut FunctionBuilder<'_>,
    ptr_type: Type,
    frames: Value,
    tmp_in_ptr: Value,
    routed_wires: &[(Value, PortChannelMode, PortChannelMode)],
) {
    let loop_header = builder.create_block();
    builder.append_block_param(loop_header, ptr_type);
    let loop_body = builder.create_block();
    let loop_exit = builder.create_block();

    let zero_idx = builder.ins().iconst(ptr_type, 0);
    builder
        .ins()
        .jump(loop_header, &[codegen::ir::BlockArg::Value(zero_idx)]);

    builder.switch_to_block(loop_header);
    let frame_idx = builder.block_params(loop_header)[0];
    let has_more = builder
        .ins()
        .icmp(IntCC::UnsignedLessThan, frame_idx, frames);
    builder.ins().brif(has_more, loop_body, &[], loop_exit, &[]);

    builder.switch_to_block(loop_body);
    builder.seal_block(loop_body);
    let frame_stride = builder.ins().iconst(ptr_type, STEREO_FRAME_BYTES);
    let byte_off = builder.ins().imul(frame_idx, frame_stride);

    let mut acc_l = builder.ins().f32const(0.0);
    let mut acc_r = builder.ins().f32const(0.0);
    for &(src_base, src_mode, tgt_mode) in routed_wires {
        let src_frame_ptr = builder.ins().iadd(src_base, byte_off);
        let (src_l, src_r) = match src_mode {
            PortChannelMode::Stereo => {
                let l = builder
                    .ins()
                    .load(types::F32, MemFlagsData::new(), src_frame_ptr, 0);
                let r = builder.ins().load(
                    types::F32,
                    MemFlagsData::new(),
                    src_frame_ptr,
                    RIGHT_CHANNEL_BYTE_OFFSET,
                );
                (l, r)
            }
            PortChannelMode::LeftOnly => {
                let l = builder
                    .ins()
                    .load(types::F32, MemFlagsData::new(), src_frame_ptr, 0);
                (l, l)
            }
            PortChannelMode::RightOnly => {
                let r = builder.ins().load(
                    types::F32,
                    MemFlagsData::new(),
                    src_frame_ptr,
                    RIGHT_CHANNEL_BYTE_OFFSET,
                );
                (r, r)
            }
        };
        match tgt_mode {
            PortChannelMode::Stereo => {
                acc_l = builder.ins().fadd(acc_l, src_l);
                acc_r = builder.ins().fadd(acc_r, src_r);
            }
            PortChannelMode::LeftOnly => {
                acc_l = builder.ins().fadd(acc_l, src_l);
            }
            PortChannelMode::RightOnly => {
                acc_r = builder.ins().fadd(acc_r, src_r);
            }
        }
    }

    let dst_frame_ptr = builder.ins().iadd(tmp_in_ptr, byte_off);
    builder
        .ins()
        .store(MemFlagsData::new(), acc_l, dst_frame_ptr, 0);
    builder.ins().store(
        MemFlagsData::new(),
        acc_r,
        dst_frame_ptr,
        RIGHT_CHANNEL_BYTE_OFFSET,
    );

    let one = builder.ins().iconst(ptr_type, 1);
    let next_frame = builder.ins().iadd(frame_idx, one);
    builder
        .ins()
        .jump(loop_header, &[codegen::ir::BlockArg::Value(next_frame)]);
    builder.seal_block(loop_header);

    builder.switch_to_block(loop_exit);
    builder.seal_block(loop_exit);
}

/// Emits Cranelift IR and compiles to a 16-byte-aligned native object file for `target`.
///
/// # Errors
///
/// Returns an error if `target` is unsupported by Cranelift, if `graph` fails validation, or if
/// Cranelift object generation fails.
pub fn emit_cranelift(
    graph: &PatchGraph,
    order: &[NodeId],
    target: &str,
) -> Result<Vec<u8>, String> {
    validate_graph_invariants(graph)?;

    let triple =
        std::str::FromStr::from_str(target).map_err(|e| format!("Invalid target: {e:?}"))?;

    let mut flag_builder = settings::builder();
    flag_builder
        .set("is_pic", "true")
        .map_err(|e| format!("Failed to set cranelift flag: {e}"))?;
    let isa_builder = cranelift::codegen::isa::lookup(triple).map_err(|e| e.to_string())?;
    let isa = isa_builder
        .finish(settings::Flags::new(flag_builder))
        .map_err(|e| e.to_string())?;

    let builder = ObjectBuilder::new(isa.clone(), "tonband_patch", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);

    let mut ctx = module.make_context();
    let mut func_ctx = FunctionBuilderContext::new();

    let ptr_type = isa.pointer_type();
    let ptr_bytes = ptr_type.bytes() as usize;
    let node_count = graph.sorted_nodes.len().max(1);

    let data_id = module
        .declare_data("node_states", Linkage::Export, true, false)
        .map_err(|e| e.to_string())?;
    let mut data_ctx = DataDescription::new();
    let state_bytes = node_count
        .checked_mul(ptr_bytes)
        .ok_or_else(|| String::from("node_states allocation overflows usize"))?;
    data_ctx.define(vec![0_u8; state_bytes].into_boxed_slice());
    data_ctx.set_align(DATA_SECTION_ALIGNMENT);
    module
        .define_data(data_id, &data_ctx)
        .map_err(|e| e.to_string())?;

    let buf_bytes = MAX_SAMPLES * F32_SAMPLE_BYTES;
    let mut node_out_data_ids = Vec::with_capacity(node_count);
    for idx in 0..node_count {
        let sym_name = format!("node_out_{idx}");
        let out_id = module
            .declare_data(&sym_name, Linkage::Local, true, false)
            .map_err(|e| e.to_string())?;
        let mut out_desc = DataDescription::new();
        out_desc.define_zeroinit(buf_bytes);
        out_desc.set_align(DATA_SECTION_ALIGNMENT);
        module
            .define_data(out_id, &out_desc)
            .map_err(|e| e.to_string())?;
        node_out_data_ids.push(out_id);
    }
    let tmp_in_data_id = module
        .declare_data("tmp_in_buf", Linkage::Local, true, false)
        .map_err(|e| e.to_string())?;
    let mut tmp_in_desc = DataDescription::new();
    tmp_in_desc.define_zeroinit(buf_bytes);
    tmp_in_desc.set_align(DATA_SECTION_ALIGNMENT);
    module
        .define_data(tmp_in_data_id, &tmp_in_desc)
        .map_err(|e| e.to_string())?;

    let mut param_str_data_ids: HashMap<String, DataId> = HashMap::new();
    let mut all_param_names: Vec<String> = Vec::new();
    for (node_id, node) in &graph.sorted_nodes {
        for (param_name, _) in sorted_validated_node_parameters(*node_id, node)? {
            if !all_param_names.iter().any(|p| p == param_name) {
                all_param_names.push(param_name.to_string());
            }
        }
    }
    for wire in &graph.graph.wires {
        if !is_audio_input_port(&wire.target_port)
            && !all_param_names.iter().any(|p| p == &wire.target_port)
        {
            all_param_names.push(wire.target_port.clone());
        }
    }
    for (str_idx, param_name) in all_param_names.iter().enumerate() {
        let sym = format!("param_str_{str_idx}");
        let str_id = module
            .declare_data(&sym, Linkage::Local, false, false)
            .map_err(|e| e.to_string())?;
        let mut str_desc = DataDescription::new();
        str_desc.define(param_name.as_bytes().to_vec().into_boxed_slice());
        module
            .define_data(str_id, &str_desc)
            .map_err(|e| e.to_string())?;
        param_str_data_ids.insert(param_name.clone(), str_id);
    }

    let mut sig_set_param = module.make_signature();
    sig_set_param.params.push(AbiParam::new(ptr_type));
    sig_set_param.params.push(AbiParam::new(ptr_type));
    sig_set_param.params.push(AbiParam::new(ptr_type));
    sig_set_param.params.push(AbiParam::new(types::F32));

    let mut sig_set = module.make_signature();
    sig_set.params.push(AbiParam::new(ptr_type));
    sig_set.params.push(AbiParam::new(ptr_type));
    let func_set_id = module
        .declare_function("aot_set_node_ptrs", Linkage::Export, &sig_set)
        .map_err(|e| e.to_string())?;
    ctx.func.signature = sig_set;
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
    let block = builder.create_block();
    builder.append_block_params_for_function_params(block);
    builder.switch_to_block(block);
    builder.seal_block(block);
    let ptrs = builder.block_params(block)[0];
    let count = builder.block_params(block)[1];
    let data_ref = module.declare_data_in_func(data_id, builder.func);
    let node_states_addr = builder.ins().symbol_value(ptr_type, data_ref);
    for i in 0..node_count {
        let i_val = builder
            .ins()
            .iconst(ptr_type, usize_to_i64(i, "node index")?);
        let in_bounds = builder.ins().icmp(IntCC::UnsignedLessThan, i_val, count);
        let load_block = builder.create_block();
        let next_block = builder.create_block();
        builder
            .ins()
            .brif(in_bounds, load_block, &[], next_block, &[]);

        builder.switch_to_block(load_block);
        builder.seal_block(load_block);
        let raw_off = i
            .checked_mul(ptr_bytes)
            .ok_or_else(|| String::from("node_states byte offset overflows usize"))?;
        let offset = usize_to_i32(raw_off, "node_states byte offset")?;
        let val = builder
            .ins()
            .load(ptr_type, MemFlagsData::new(), ptrs, offset);
        builder
            .ins()
            .store(MemFlagsData::new(), val, node_states_addr, offset);

        if let Some((node_id, node)) = graph.sorted_nodes.get(i) {
            let params = sorted_validated_node_parameters(*node_id, node)?;
            if !params.is_empty() {
                let mod_lower = validate_module_type_ident(&node.module_type, *node_id)?;
                let set_param_name = format!("aot_set_param_{mod_lower}");
                let func_sp_id = module
                    .declare_function(&set_param_name, Linkage::Import, &sig_set_param)
                    .map_err(|e| e.to_string())?;
                let func_sp_ref = module.declare_func_in_func(func_sp_id, builder.func);
                for (param_name, param_val) in params {
                    let str_id = param_str_data_ids
                        .get(param_name)
                        .copied()
                        .ok_or_else(|| format!("Missing interned parameter name '{param_name}'"))?;
                    let str_ref = module.declare_data_in_func(str_id, builder.func);
                    let str_ptr = builder.ins().symbol_value(ptr_type, str_ref);
                    let str_len = builder
                        .ins()
                        .iconst(ptr_type, usize_to_i64(param_name.len(), "param_name.len")?);
                    let fval = builder.ins().f32const(param_val);
                    builder
                        .ins()
                        .call(func_sp_ref, &[val, str_ptr, str_len, fval]);
                }
            }
        }

        builder.ins().jump(next_block, &[]);
        builder.switch_to_block(next_block);
        builder.seal_block(next_block);
    }
    builder.ins().return_(&[]);
    builder.finalize(module.target_config());
    module
        .define_function(func_set_id, &mut ctx)
        .map_err(|e| e.to_string())?;
    module.clear_context(&mut ctx);

    let mut sig = module.make_signature();
    for _ in 0..5 {
        sig.params.push(AbiParam::new(ptr_type));
    }

    let func_id = module
        .declare_function("process_patch", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    ctx.func.signature = sig;

    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
    let entry_block = builder.create_block();
    builder.append_block_params_for_function_params(entry_block);
    builder.switch_to_block(entry_block);
    builder.seal_block(entry_block);

    let inputs_ptr = builder.block_params(entry_block)[0];
    let outputs_ptr = builder.block_params(entry_block)[1];
    let frames = builder.block_params(entry_block)[2];
    let pool_ptr = builder.block_params(entry_block)[3];
    let ctx_ptr = builder.block_params(entry_block)[4];

    let max_frames_val = builder
        .ins()
        .iconst(ptr_type, usize_to_i64(MAX_FRAMES, "MAX_FRAMES")?);
    let too_large = builder
        .ins()
        .icmp(IntCC::UnsignedGreaterThan, frames, max_frames_val);
    let overflow_ret_block = builder.create_block();
    let main_process_block = builder.create_block();
    builder
        .ins()
        .brif(too_large, overflow_ret_block, &[], main_process_block, &[]);
    builder.switch_to_block(overflow_ret_block);
    builder.seal_block(overflow_ret_block);
    builder.ins().return_(&[]);
    builder.switch_to_block(main_process_block);
    builder.seal_block(main_process_block);

    let data_ref = module.declare_data_in_func(data_id, builder.func);
    let node_states_addr = builder.ins().symbol_value(ptr_type, data_ref);

    let mut sig_buf_op = module.make_signature();
    sig_buf_op.params.push(AbiParam::new(ptr_type));
    sig_buf_op.params.push(AbiParam::new(ptr_type));
    sig_buf_op.params.push(AbiParam::new(ptr_type));
    let func_add_id = module
        .declare_function("aot_add_buffers", Linkage::Import, &sig_buf_op)
        .map_err(|e| e.to_string())?;
    let func_add_ref = module.declare_func_in_func(func_add_id, builder.func);
    let func_copy_id = module
        .declare_function("aot_copy_buffers", Linkage::Import, &sig_buf_op)
        .map_err(|e| e.to_string())?;
    let func_copy_ref = module.declare_func_in_func(func_copy_id, builder.func);

    let mut node_out_ptrs = Vec::with_capacity(node_count);
    for &out_data_id in &node_out_data_ids {
        let out_ref = module.declare_data_in_func(out_data_id, builder.func);
        node_out_ptrs.push(builder.ins().symbol_value(ptr_type, out_ref));
    }
    let tmp_in_ref = module.declare_data_in_func(tmp_in_data_id, builder.func);
    let tmp_in_ptr = builder.ins().symbol_value(ptr_type, tmp_in_ref);

    let channels_val = builder
        .ins()
        .iconst(ptr_type, usize_to_i64(CHANNELS, "CHANNELS")?);
    let sample_count = builder.ins().imul(frames, channels_val);

    let mut sig_wrap = module.make_signature();
    for _ in 0..6 {
        sig_wrap.params.push(AbiParam::new(ptr_type));
    }

    for (i, &id) in order.iter().enumerate() {
        let idx = lookup_node_index(graph, id, "Cranelift topo order")?;
        let (_, node) = graph
            .sorted_nodes
            .get(idx)
            .ok_or_else(|| format!("Node index {idx} out of bounds for {id:?}"))?;
        let mod_lower = validate_module_type_ident(&node.module_type, id)?;

        let state_off_usize = idx
            .checked_mul(ptr_bytes)
            .ok_or_else(|| String::from("state offset overflows usize"))?;
        let state_off = usize_to_i32(state_off_usize, "state offset")?;
        let state_ptr =
            builder
                .ins()
                .load(ptr_type, MemFlagsData::new(), node_states_addr, state_off);

        let is_last = i + 1 == order.len();
        let out_ptr = node_out_ptrs
            .get(idx)
            .copied()
            .ok_or_else(|| format!("Output buffer index {idx} out of bounds"))?;

        let mod_wires: Vec<_> = graph
            .graph
            .wires
            .iter()
            .filter(|w| w.target_node == id && !is_audio_input_port(&w.target_port))
            .collect();
        if !mod_wires.is_empty() {
            let set_param_name = format!("aot_set_param_{mod_lower}");
            let func_sp_id = module
                .declare_function(&set_param_name, Linkage::Import, &sig_set_param)
                .map_err(|e| e.to_string())?;
            let func_sp_ref = module.declare_func_in_func(func_sp_id, builder.func);
            for wire in mod_wires {
                let src_idx = lookup_node_index(graph, wire.source_node, "modulation wire source")?;
                let src_ptr = node_out_ptrs
                    .get(src_idx)
                    .copied()
                    .ok_or_else(|| format!("Source buffer index {src_idx} out of bounds"))?;
                let byte_offset =
                    if classify_port_channel(&wire.source_port) == PortChannelMode::RightOnly {
                        RIGHT_CHANNEL_BYTE_OFFSET
                    } else {
                        0_i32
                    };
                let mod_val =
                    builder
                        .ins()
                        .load(types::F32, MemFlagsData::new(), src_ptr, byte_offset);
                let str_id = param_str_data_ids
                    .get(&wire.target_port)
                    .copied()
                    .ok_or_else(|| {
                        format!("Missing interned target_port '{}'", wire.target_port)
                    })?;
                let str_ref = module.declare_data_in_func(str_id, builder.func);
                let str_ptr = builder.ins().symbol_value(ptr_type, str_ref);
                let str_len = builder.ins().iconst(
                    ptr_type,
                    usize_to_i64(wire.target_port.len(), "target_port.len")?,
                );
                builder
                    .ins()
                    .call(func_sp_ref, &[state_ptr, str_ptr, str_len, mod_val]);
            }
        }

        let inputs_for_node: Vec<_> = graph
            .graph
            .wires
            .iter()
            .filter(|w| w.target_node == id && is_audio_input_port(&w.target_port))
            .collect();
        let all_stereo = inputs_for_node.iter().all(|w| {
            classify_port_channel(&w.source_port) == PortChannelMode::Stereo
                && classify_port_channel(&w.target_port) == PortChannelMode::Stereo
        });

        let in_ptr = if inputs_for_node.is_empty() {
            inputs_ptr
        } else if inputs_for_node.len() == 1 && all_stereo {
            let src_idx =
                lookup_node_index(graph, inputs_for_node[0].source_node, "audio wire source")?;
            node_out_ptrs
                .get(src_idx)
                .copied()
                .ok_or_else(|| format!("Source buffer index {src_idx} out of bounds"))?
        } else if all_stereo {
            let first_src_idx =
                lookup_node_index(graph, inputs_for_node[0].source_node, "first audio wire")?;
            let first_src_ptr = node_out_ptrs
                .get(first_src_idx)
                .copied()
                .ok_or_else(|| format!("Source buffer index {first_src_idx} out of bounds"))?;
            builder
                .ins()
                .call(func_copy_ref, &[tmp_in_ptr, first_src_ptr, sample_count]);
            for wire in inputs_for_node.iter().skip(1) {
                let src_idx = lookup_node_index(graph, wire.source_node, "summed audio wire")?;
                let src_ptr = node_out_ptrs
                    .get(src_idx)
                    .copied()
                    .ok_or_else(|| format!("Source buffer index {src_idx} out of bounds"))?;
                builder
                    .ins()
                    .call(func_add_ref, &[tmp_in_ptr, src_ptr, sample_count]);
            }
            tmp_in_ptr
        } else {
            let mut routed = Vec::with_capacity(inputs_for_node.len());
            for wire in &inputs_for_node {
                let src_idx = lookup_node_index(graph, wire.source_node, "channel-routed wire")?;
                let src_ptr = node_out_ptrs
                    .get(src_idx)
                    .copied()
                    .ok_or_else(|| format!("Source buffer index {src_idx} out of bounds"))?;
                routed.push((
                    src_ptr,
                    classify_port_channel(&wire.source_port),
                    classify_port_channel(&wire.target_port),
                ));
            }
            emit_cranelift_channel_mix_loop(&mut builder, ptr_type, frames, tmp_in_ptr, &routed);
            tmp_in_ptr
        };

        let wrap_name = format!("aot_process_{mod_lower}");
        let func_wrap_id = module
            .declare_function(&wrap_name, Linkage::Import, &sig_wrap)
            .map_err(|e| e.to_string())?;
        let func_wrap_ref = module.declare_func_in_func(func_wrap_id, builder.func);
        builder.ins().call(
            func_wrap_ref,
            &[state_ptr, in_ptr, out_ptr, frames, pool_ptr, ctx_ptr],
        );

        if is_last {
            builder
                .ins()
                .call(func_copy_ref, &[outputs_ptr, out_ptr, sample_count]);
        }
    }

    builder.ins().return_(&[]);
    builder.finalize(module.target_config());

    module
        .define_function(func_id, &mut ctx)
        .map_err(|e| e.to_string())?;
    module.clear_context(&mut ctx);

    module.finish().emit().map_err(|e| e.to_string())
}

/// Parses `json_str`, selects the Cranelift or C99 backend for `target`, and writes the artifact
/// to `output_path`.
///
/// # Errors
///
/// Returns an error if `json_str` is invalid, code generation fails, or writing `output_path`
/// fails.
pub fn compile_patch(json_str: &str, output_path: &str, target: &str) -> Result<(), String> {
    let graph = parse_graph(json_str)?;
    let order = toposort(&graph)?;

    if (target.starts_with("arm") && !target.contains("aarch64"))
        || target.starts_with("thumb")
        || target == "c-fallback"
    {
        let c_code = emit_c(&graph, &order)?;
        std::fs::write(output_path, c_code).map_err(|e| e.to_string())?;
    } else {
        let object_bytes = emit_cranelift(&graph, &order, target)?;
        std::fs::write(output_path, object_bytes).map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests;
