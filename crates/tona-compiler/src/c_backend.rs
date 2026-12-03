//! Hardened C99 fallback emitter for `tona-compiler` (`ML.89`).
//!
//! Validates module identifiers, rejects non-finite float parameters, escapes all C string
//! literals with exact byte lengths, sanitizes C block comments against `*/` break-out, and
//! checks every node/wire index lookup via `Result` with zero panics or `.unwrap()`.

use std::fmt::Write as _;

use audio_engine::{buffer_pool::MAX_FRAMES, graph::NodeId};

use crate::{
    CHANNELS, MAX_SAMPLES, PatchGraph, PortChannelMode, classify_port_channel, is_audio_input_port,
    lookup_node_index, sorted_validated_node_parameters, validate_graph_invariants,
    validate_module_type_ident,
};

/// Escapes an arbitrary UTF-8 string into a safe C99 string literal body (without surrounding
/// quotes) whose runtime byte count equals `raw.len()`.
///
/// Uses fixed 3-digit octal escapes (`\ooo`) for control and non-ASCII bytes so subsequent hex
/// digits (`a-f`) never merge into an oversized escape sequence.
#[must_use]
pub fn escape_c_string_literal(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'\\' => escaped.push_str("\\\\"),
            b'"' => escaped.push_str("\\\""),
            b'\n' => escaped.push_str("\\n"),
            b'\r' => escaped.push_str("\\r"),
            b'\t' => escaped.push_str("\\t"),
            0x20..=0x7E => escaped.push(byte as char),
            other => {
                escaped.push('\\');
                escaped.push(char::from(b'0' + ((other >> 6) & 0x07)));
                escaped.push(char::from(b'0' + ((other >> 3) & 0x07)));
                escaped.push(char::from(b'0' + (other & 0x07)));
            }
        }
    }
    escaped
}

/// Sanitizes arbitrary text before embedding inside a C `/* ... */` comment so comment terminators
/// (`*/`), nested openers (`/*`), and control/newline characters can never inject C source code.
#[must_use]
pub fn sanitize_c_comment(raw: &str) -> String {
    let mut cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    while cleaned.contains("*/") || cleaned.contains("/*") {
        cleaned = cleaned.replace("*/", "* /").replace("/*", "/ *");
    }
    cleaned
}

fn c_writeln(buf: &mut String, args: core::fmt::Arguments<'_>) -> Result<(), String> {
    buf.write_fmt(args)
        .and_then(|()| buf.write_char('\n'))
        .map_err(|err| format!("Failed formatting C code output: {err}"))
}

/// Emits C source code for the given validated graph in topological order.
///
/// # Errors
///
/// Returns an error if any node identifier, parameter name/value, or wire endpoint fails
/// validation, or if formatting into the output buffer fails.
pub fn emit_c(graph: &PatchGraph, order: &[NodeId]) -> Result<String, String> {
    validate_graph_invariants(graph)?;

    let mut c_code = String::new();
    c_code.push_str("#include <stddef.h>\n\n");
    let node_count = graph.sorted_nodes.len().max(1);
    c_writeln(
        &mut c_code,
        format_args!("static void* node_states[{node_count}];\n"),
    )?;

    for (node_id, node) in &graph.sorted_nodes {
        let mod_lower = validate_module_type_ident(&node.module_type, *node_id)?;
        c_writeln(
            &mut c_code,
            format_args!(
                "extern void aot_process_{mod_lower}(void*, const float*, float*, size_t, void*, const void*);"
            ),
        )?;
        let has_mod_wires = graph.graph.wires.iter().any(|w| {
            graph.graph.nodes.get(&w.target_node).is_some_and(|n| {
                n.module_type.eq_ignore_ascii_case(&node.module_type)
                    && !is_audio_input_port(&w.target_port)
            })
        });
        if !node.parameters.is_empty() || has_mod_wires {
            c_writeln(
                &mut c_code,
                format_args!(
                    "extern void aot_set_param_{mod_lower}(void*, const char*, size_t, float);"
                ),
            )?;
        }
    }
    c_code.push('\n');

    c_code.push_str("void aot_set_node_ptrs(void** ptrs, size_t count) {\n");
    c_writeln(
        &mut c_code,
        format_args!("  for (size_t i = 0; i < count && i < {node_count}; i++) {{"),
    )?;
    c_code.push_str("    node_states[i] = ptrs[i];\n");
    c_code.push_str("  }\n");
    for (idx, (node_id, node)) in graph.sorted_nodes.iter().enumerate() {
        let params = sorted_validated_node_parameters(*node_id, node)?;
        if !params.is_empty() {
            let mod_lower = validate_module_type_ident(&node.module_type, *node_id)?;
            c_writeln(
                &mut c_code,
                format_args!("  if (count > {idx} && node_states[{idx}]) {{"),
            )?;
            for (param_name, param_val) in params {
                let escaped_param = escape_c_string_literal(param_name);
                c_writeln(
                    &mut c_code,
                    format_args!(
                        "    aot_set_param_{mod_lower}(node_states[{idx}], \"{escaped_param}\", {}, {param_val:.6}f);",
                        param_name.len()
                    ),
                )?;
            }
            c_code.push_str("  }\n");
        }
    }
    c_code.push_str("}\n\n");

    c_code.push_str(
        "void process_patch(const float* inputs, float* outputs, size_t frames, void* pool, const void* ctx) {\n",
    );
    c_writeln(
        &mut c_code,
        format_args!("  if (frames > {MAX_FRAMES}) return;"),
    )?;
    c_writeln(
        &mut c_code,
        format_args!("  size_t samples = frames * {CHANNELS};"),
    )?;

    c_code.push('\n');
    for &id in order {
        let idx = lookup_node_index(graph, id, "topological order")?;
        c_writeln(
            &mut c_code,
            format_args!("  static _Alignas(16) float node_out_{idx}[{MAX_SAMPLES}] = {{0}};"),
        )?;
    }
    let needs_tmp_in = order.iter().any(|&id| {
        let audio_wires: Vec<_> = graph
            .graph
            .wires
            .iter()
            .filter(|w| w.target_node == id && is_audio_input_port(&w.target_port))
            .collect();
        audio_wires.len() > 1
            || audio_wires.iter().any(|w| {
                classify_port_channel(&w.source_port) != PortChannelMode::Stereo
                    || classify_port_channel(&w.target_port) != PortChannelMode::Stereo
            })
    });
    if needs_tmp_in {
        c_writeln(
            &mut c_code,
            format_args!("  static _Alignas(16) float tmp_in[{MAX_SAMPLES}] = {{0}};"),
        )?;
    }
    c_code.push('\n');

    for (i, &id) in order.iter().enumerate() {
        let idx = lookup_node_index(graph, id, "process_patch")?;
        let (_, node) = graph
            .sorted_nodes
            .get(idx)
            .ok_or_else(|| format!("Node index {idx} out of bounds for {id:?}"))?;
        let mod_lower = validate_module_type_ident(&node.module_type, id)?;

        let is_last = i + 1 == order.len();
        let out_ptr = format!("node_out_{idx}");

        for wire in graph
            .graph
            .wires
            .iter()
            .filter(|w| w.target_node == id && !is_audio_input_port(&w.target_port))
        {
            let src_idx = lookup_node_index(graph, wire.source_node, "modulation wire source")?;
            let ch_offset =
                usize::from(classify_port_channel(&wire.source_port) == PortChannelMode::RightOnly);
            let safe_src_comment = sanitize_c_comment(&wire.source_port);
            let safe_tgt_comment = sanitize_c_comment(&wire.target_port);
            let escaped_tgt = escape_c_string_literal(&wire.target_port);
            c_writeln(
                &mut c_code,
                format_args!(
                    "  /* wire {}:{safe_src_comment} -> {}:{safe_tgt_comment} */ aot_set_param_{mod_lower}(node_states[{idx}], \"{escaped_tgt}\", {}, node_out_{src_idx}[{ch_offset}]);",
                    wire.source_node.0,
                    wire.target_node.0,
                    wire.target_port.len()
                ),
            )?;
        }

        let audio_wires: Vec<_> = graph
            .graph
            .wires
            .iter()
            .filter(|w| w.target_node == id && is_audio_input_port(&w.target_port))
            .collect();
        let single_stereo_wire = audio_wires.len() == 1
            && classify_port_channel(&audio_wires[0].source_port) == PortChannelMode::Stereo
            && classify_port_channel(&audio_wires[0].target_port) == PortChannelMode::Stereo;

        if audio_wires.is_empty() {
            c_writeln(
                &mut c_code,
                format_args!(
                    "  aot_process_{mod_lower}(node_states[{idx}], inputs, {out_ptr}, frames, pool, ctx);"
                ),
            )?;
        } else if single_stereo_wire {
            let wire = audio_wires[0];
            let src_idx = lookup_node_index(graph, wire.source_node, "audio wire source")?;
            let safe_src = sanitize_c_comment(&wire.source_port);
            let safe_tgt = sanitize_c_comment(&wire.target_port);
            c_writeln(
                &mut c_code,
                format_args!(
                    "  /* port {safe_src} -> {safe_tgt} */ aot_process_{mod_lower}(node_states[{idx}], node_out_{src_idx}, {out_ptr}, frames, pool, ctx);"
                ),
            )?;
        } else {
            c_code.push_str("  for (size_t k = 0; k < samples; k++) {\n");
            c_code.push_str("    tmp_in[k] = 0.0f;\n");
            for wire in audio_wires {
                let src_idx =
                    lookup_node_index(graph, wire.source_node, "mixed audio wire source")?;
                let src_mode = classify_port_channel(&wire.source_port);
                let tgt_mode = classify_port_channel(&wire.target_port);
                let safe_src = sanitize_c_comment(&wire.source_port);
                let safe_tgt = sanitize_c_comment(&wire.target_port);
                let src_expr = match src_mode {
                    PortChannelMode::Stereo => format!("node_out_{src_idx}[k]"),
                    PortChannelMode::LeftOnly => format!("node_out_{src_idx}[(k & ~1u)]"),
                    PortChannelMode::RightOnly => format!("node_out_{src_idx}[(k & ~1u) + 1u]"),
                };
                match tgt_mode {
                    PortChannelMode::Stereo => c_writeln(
                        &mut c_code,
                        format_args!("    /* {safe_src} -> {safe_tgt} */ tmp_in[k] += {src_expr};"),
                    )?,
                    PortChannelMode::LeftOnly => c_writeln(
                        &mut c_code,
                        format_args!(
                            "    /* {safe_src} -> {safe_tgt} */ if ((k & 1u) == 0u) tmp_in[k] += {src_expr};"
                        ),
                    )?,
                    PortChannelMode::RightOnly => c_writeln(
                        &mut c_code,
                        format_args!(
                            "    /* {safe_src} -> {safe_tgt} */ if ((k & 1u) == 1u) tmp_in[k] += {src_expr};"
                        ),
                    )?,
                }
            }
            c_code.push_str("  }\n");
            c_writeln(
                &mut c_code,
                format_args!(
                    "  aot_process_{mod_lower}(node_states[{idx}], tmp_in, {out_ptr}, frames, pool, ctx);"
                ),
            )?;
        }

        if is_last {
            c_code.push_str("  for (size_t k = 0; k < samples; k++) {\n");
            c_writeln(&mut c_code, format_args!("    outputs[k] = {out_ptr}[k];"))?;
            c_code.push_str("  }\n");
        }
    }
    c_code.push_str("}\n");

    Ok(c_code)
}
