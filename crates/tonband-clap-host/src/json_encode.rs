//! Zero-dependency RFC-8259 typed JSON encoders for `tonband-clap-host` control RPC
//! parameter catalogs and `--scan` plugin metadata envelopes.

use std::fmt::Write as _;

use audio_engine::modules::plugin_host_common::{
    PluginParamDescriptor, PluginScanDiagnostic, PluginScanEnvelope, ScannedParamInfo,
    ScannedPluginMetadata,
};

fn push_json_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                if let Err(err) = write!(out, "\\u{:04x}", c as u32) {
                    eprintln!("json_encode: failed to escape control char: {err}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_opt_str(out: &mut String, opt: Option<&str>) {
    match opt {
        Some(val) => push_json_escaped_str(out, val),
        None => out.push_str("null"),
    }
}

fn push_json_f64(out: &mut String, val: f64) {
    let finite = if val.is_finite() { val } else { 0.0 };
    if let Err(err) = write!(out, "{finite}") {
        eprintln!("json_encode: failed to write float: {err}");
    }
}

fn push_diagnostic(out: &mut String, diag: &PluginScanDiagnostic) {
    out.push_str("{\"message\":");
    push_json_escaped_str(out, &diag.message);
    out.push_str(",\"plugin_id\":");
    push_json_opt_str(out, diag.plugin_id.as_deref());
    out.push_str(",\"plugin_name\":");
    push_json_opt_str(out, diag.plugin_name.as_deref());
    out.push_str(",\"bundle_path\":");
    push_json_opt_str(out, diag.bundle_path.as_deref());
    out.push('}');
}

fn push_diagnostics_array(out: &mut String, items: &[PluginScanDiagnostic]) {
    out.push('[');
    for (idx, diag) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_diagnostic(out, diag);
    }
    out.push(']');
}

fn push_scanned_param(out: &mut String, p: &ScannedParamInfo) {
    out.push_str("{\"id\":");
    if let Err(err) = write!(out, "{}", p.id) {
        eprintln!("json_encode: failed to write param id: {err}");
    }
    out.push_str(",\"name\":");
    push_json_escaped_str(out, &p.name);
    out.push_str(",\"module\":");
    push_json_escaped_str(out, &p.module);
    out.push_str(",\"min\":");
    push_json_f64(out, p.min);
    out.push_str(",\"max\":");
    push_json_f64(out, p.max);
    out.push_str(",\"default_value\":");
    push_json_f64(out, p.default_value);
    out.push_str(",\"step_count\":");
    if let Err(err) = write!(out, "{}", p.step_count) {
        eprintln!("json_encode: failed to write step_count: {err}");
    }
    out.push_str(",\"automatable\":");
    out.push_str(if p.automatable { "true" } else { "false" });
    out.push('}');
}

fn push_metadata(out: &mut String, meta: &ScannedPluginMetadata) {
    out.push_str("{\"format\":");
    push_json_escaped_str(out, meta.format.as_cli_str());
    out.push_str(",\"id\":");
    push_json_escaped_str(out, &meta.id);
    out.push_str(",\"name\":");
    push_json_escaped_str(out, &meta.name);
    out.push_str(",\"vendor\":");
    push_json_escaped_str(out, &meta.vendor);
    out.push_str(",\"version\":");
    push_json_escaped_str(out, &meta.version);
    out.push_str(",\"category\":");
    push_json_escaped_str(out, &meta.category);
    out.push_str(",\"path\":");
    push_json_escaped_str(out, &meta.path);
    if let Err(err) = write!(
        out,
        ",\"audio_inputs\":{},\"audio_outputs\":{},\"aux_out_buses\":{},\"sidechain_inputs\":{},\"has_midi_input\":{},\"has_midi_output\":{},\"has_gui\":{},\"latency_samples\":{}",
        meta.audio_inputs,
        meta.audio_outputs,
        meta.aux_out_buses,
        meta.sidechain_inputs,
        meta.has_midi_input,
        meta.has_midi_output,
        meta.has_gui,
        meta.latency_samples,
    ) {
        eprintln!("json_encode: failed to write metadata numeric fields: {err}");
    }
    out.push_str(",\"parameters\":[");
    for (idx, p) in meta.parameters.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_scanned_param(out, p);
    }
    out.push_str("],\"errors\":");
    push_diagnostics_array(out, &meta.errors);
    out.push_str(",\"warnings\":");
    push_diagnostics_array(out, &meta.warnings);
    out.push('}');
}

/// Encodes parameter descriptors as `{"parameters":[...]}` for `PluginControlRequest::QueryParams`.
#[must_use]
pub fn encode_param_descriptors_json(params: &[PluginParamDescriptor]) -> String {
    let mut out = String::with_capacity(64 + params.len() * 80);
    out.push_str("{\"parameters\":[");
    for (idx, p) in params.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        if let Err(err) = write!(out, "{}", p.id) {
            eprintln!("json_encode: failed to write descriptor id: {err}");
        }
        out.push_str(",\"name\":");
        push_json_escaped_str(&mut out, &p.name);
        out.push_str(",\"min\":");
        push_json_f64(&mut out, p.min);
        out.push_str(",\"max\":");
        push_json_f64(&mut out, p.max);
        out.push_str(",\"default_value\":");
        push_json_f64(&mut out, p.default_value);
        out.push('}');
    }
    out.push_str("]}");
    out
}

/// Encodes a [`PluginScanEnvelope`] matching `audio_engine::modules::plugin_host_common::scanner`.
#[must_use]
pub fn encode_scan_envelope_json(envelope: &PluginScanEnvelope) -> String {
    let mut out = String::with_capacity(512 + envelope.data.parameters.len() * 96);
    out.push_str("{\"data\":");
    push_metadata(&mut out, &envelope.data);
    out.push_str(",\"errors\":");
    push_diagnostics_array(&mut out, &envelope.errors);
    out.push_str(",\"warnings\":");
    push_diagnostics_array(&mut out, &envelope.warnings);
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use audio_engine::modules::plugin_host_common::PluginFormat;

    use super::*;

    #[test]
    fn encodes_escaped_strings_and_non_finite_floats() {
        let params = vec![PluginParamDescriptor::new(
            0,
            "Cut\"off\\Freq\nHz",
            f64::NAN,
            20_000.0,
            1_000.0,
        )];
        let json = encode_param_descriptors_json(&params);
        assert!(json.contains("\"Cut\\\"off\\\\Freq\\nHz\""));
        assert!(json.contains("\"min\":0"));
    }

    #[test]
    fn encodes_scan_envelope_structure() {
        let env = PluginScanEnvelope {
            data: ScannedPluginMetadata {
                format: PluginFormat::Clap,
                id: "dev.tona.tonband.test".to_string(),
                name: "Test".to_string(),
                vendor: "Tona".to_string(),
                version: "0.1.0".to_string(),
                category: "Fx".to_string(),
                path: "test.clap".to_string(),
                audio_inputs: 2,
                audio_outputs: 2,
                aux_out_buses: 1,
                sidechain_inputs: 0,
                has_midi_input: true,
                has_midi_output: true,
                has_gui: false,
                latency_samples: 32,
                parameters: Vec::new(),
                errors: Vec::new(),
                warnings: Vec::new(),
            },
            errors: Vec::new(),
            warnings: Vec::new(),
        };
        let json = encode_scan_envelope_json(&env);
        assert!(json.starts_with("{\"data\":{\"format\":\"clap\""));
        assert!(json.contains("\"latency_samples\":32"));
    }
}
