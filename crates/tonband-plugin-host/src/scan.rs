//! Isolated `--scan --format vst3 <plugin_path>` metadata scanner for `tonband-plugin-host`.

use std::path::Path;

use audio_engine::modules::plugin_host_common::{
    PluginFormat, PluginScanDiagnostic, PluginScanEnvelope, ScannedPluginMetadata,
};

use crate::{
    json_encode::encode_scan_envelope_json,
    loopback::{build_loopback_scan_envelope, is_loopback_spec},
    vst3_backend::Vst3Backend,
};

fn build_error_envelope(plugin_path: &str, message: String) -> PluginScanEnvelope {
    let fallback_name = Path::new(plugin_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(plugin_path)
        .to_string();
    let diag = PluginScanDiagnostic {
        message,
        plugin_id: None,
        plugin_name: Some(fallback_name.clone()),
        bundle_path: Some(plugin_path.to_string()),
    };
    PluginScanEnvelope {
        data: ScannedPluginMetadata {
            format: PluginFormat::Vst3,
            id: String::new(),
            name: fallback_name,
            vendor: String::new(),
            version: String::new(),
            category: String::new(),
            path: plugin_path.to_string(),
            audio_inputs: 0,
            audio_outputs: 0,
            aux_out_buses: 0,
            sidechain_inputs: 0,
            has_midi_input: false,
            has_midi_output: false,
            has_gui: false,
            latency_samples: 0,
            parameters: Vec::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
        },
        errors: vec![diag],
        warnings: Vec::new(),
    }
}

/// Executes `--scan --format vst3 <plugin_path>` and prints a [`PluginScanEnvelope`] JSON object.
pub fn run_scan(plugin_path: &str) -> i32 {
    let envelope = if is_loopback_spec(plugin_path) {
        build_loopback_scan_envelope(PluginFormat::Vst3, plugin_path)
    } else if !Path::new(plugin_path).exists() {
        build_error_envelope(
            plugin_path,
            format!("VST3 plugin path does not exist: {plugin_path}"),
        )
    } else {
        match Vst3Backend::open(plugin_path, 48_000.0, 512) {
            Ok(backend) => {
                let meta = backend.class_meta().clone();
                let (
                    audio_inputs,
                    audio_outputs,
                    aux_out_buses,
                    sidechain_inputs,
                    has_midi_input,
                    has_midi_output,
                ) = backend.query_bus_summary();
                let parameters = backend.scan_params();
                PluginScanEnvelope {
                    data: ScannedPluginMetadata {
                        format: PluginFormat::Vst3,
                        id: meta.id,
                        name: meta.name,
                        vendor: String::new(),
                        version: String::new(),
                        category: meta.category,
                        path: plugin_path.to_string(),
                        audio_inputs,
                        audio_outputs,
                        aux_out_buses,
                        sidechain_inputs,
                        has_midi_input,
                        has_midi_output,
                        has_gui: backend.has_gui(),
                        latency_samples: backend.latency_samples(),
                        parameters,
                        errors: Vec::new(),
                        warnings: Vec::new(),
                    },
                    errors: Vec::new(),
                    warnings: Vec::new(),
                }
            }
            Err(err) => build_error_envelope(plugin_path, err),
        }
    };

    println!("{}", encode_scan_envelope_json(&envelope));
    0
}
