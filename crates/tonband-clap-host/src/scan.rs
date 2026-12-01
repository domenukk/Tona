//! Isolated `--scan --format clap <plugin_path>` metadata scanner for `tonband-clap-host`.

use std::{ffi::CString, path::Path};

use audio_engine::modules::plugin_host_common::{
    PluginFormat, PluginScanDiagnostic, PluginScanEnvelope, ScannedParamInfo, ScannedPluginMetadata,
};
use clap_sys::ext::params::{
    CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE, CLAP_PARAM_IS_STEPPED, clap_param_info,
    clap_plugin_params,
};
use libloading::{Library, Symbol};

use crate::{
    clap_backend::{ClapBackend, c_char_buf_to_string, c_str_ptr_to_string, get_extension_ptr},
    json_encode::encode_scan_envelope_json,
    loopback::{build_loopback_scan_envelope, is_loopback_spec},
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
            format: PluginFormat::Clap,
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

fn probe_descriptor_fields(path: &str) -> Result<(String, String, String, String, String), String> {
    // SAFETY: Loading user-requested CLAP plugin shared library for isolated metadata probing.
    let lib =
        unsafe { Library::new(path) }.map_err(|err| format!("failed to open binary: {err}"))?;
    // SAFETY: Looking up standard `clap_entry` symbol.
    let entry_sym: Symbol<'_, *const clap_sys::entry::clap_plugin_entry> =
        unsafe { lib.get(b"clap_entry\0") }
            .map_err(|err| format!("missing clap_entry symbol: {err}"))?;
    let entry = *entry_sym;
    if entry.is_null() {
        return Err("clap_entry is null".to_string());
    }
    let path_cstr = CString::new(path).map_err(|err| format!("invalid path NUL: {err}"))?;
    // SAFETY: `entry` is non-null.
    if let Some(init_fn) = unsafe { (*entry).init }
        // SAFETY: Initializing CLAP entry with valid C path string.
        && !unsafe { init_fn(path_cstr.as_ptr()) }
    {
        return Err("clap_entry.init returned false".to_string());
    }
    // SAFETY: `entry` is non-null.
    let get_factory = unsafe { (*entry).get_factory }.ok_or("missing get_factory")?;
    // SAFETY: Calling `get_factory` with standard plugin factory ID.
    let factory_ptr = unsafe {
        get_factory(
            clap_sys::factory::plugin_factory::CLAP_PLUGIN_FACTORY_ID
                .as_ptr()
                .cast(),
        )
    };
    let result = if factory_ptr.is_null() {
        Err("no clap_plugin_factory exported".to_string())
    } else {
        let factory = factory_ptr.cast::<clap_sys::factory::plugin_factory::clap_plugin_factory>();
        // SAFETY: `factory` is verified non-null.
        let count_fn = unsafe { (*factory).get_plugin_count }.ok_or("missing get_plugin_count")?;
        // SAFETY: Querying plugin count from factory.
        if unsafe { count_fn(factory) } == 0 {
            Err("CLAP binary exposes 0 plugins".to_string())
        } else {
            // SAFETY: `factory` is non-null and plugin count > 0.
            let desc_fn = unsafe { (*factory).get_plugin_descriptor }
                .ok_or("missing get_plugin_descriptor")?;
            // SAFETY: Reading descriptor 0.
            let desc = unsafe { desc_fn(factory, 0) };
            if desc.is_null() {
                Err("descriptor 0 is null".to_string())
            } else {
                // SAFETY: `desc` is valid; string fields are NUL-terminated per CLAP ABI.
                unsafe {
                    let id = c_str_ptr_to_string((*desc).id);
                    let name = c_str_ptr_to_string((*desc).name);
                    let vendor = c_str_ptr_to_string((*desc).vendor);
                    let version = c_str_ptr_to_string((*desc).version);
                    let mut features = Vec::new();
                    if !(*desc).features.is_null() {
                        let mut cur = (*desc).features;
                        while !(*cur).is_null() {
                            features.push(c_str_ptr_to_string(*cur));
                            cur = cur.add(1);
                        }
                    }
                    Ok((id, name, vendor, version, features.join("|")))
                }
            }
        }
    };
    // SAFETY: Calling optional `deinit` before dropping library.
    if let Some(deinit_fn) = unsafe { (*entry).deinit } {
        // SAFETY: Balanced with `init` above.
        unsafe { deinit_fn() };
    }
    result
}

fn scan_clap_parameters(plugin: *mut clap_sys::plugin::clap_plugin) -> Vec<ScannedParamInfo> {
    // SAFETY: `plugin` is a valid initialized CLAP plugin handle.
    let Some(ptr) = (unsafe { get_extension_ptr(plugin, CLAP_EXT_PARAMS) }) else {
        return Vec::new();
    };
    // SAFETY: `ptr` is a valid `clap_plugin_params` extension pointer.
    let ext = unsafe { &*ptr.cast::<clap_plugin_params>() };
    let (Some(count_fn), Some(get_info_fn)) = (ext.count, ext.get_info) else {
        return Vec::new();
    };
    // SAFETY: Calling `count` on valid plugin.
    let count = unsafe { count_fn(plugin) };
    let mut params = Vec::with_capacity(count as usize);
    for idx in 0..count {
        // SAFETY: `clap_param_info` is POD and safely zeroed.
        let mut info: clap_param_info = unsafe { std::mem::zeroed() };
        // SAFETY: Calling `get_info` with valid plugin and out pointer.
        if unsafe { get_info_fn(plugin, idx, &raw mut info) } {
            let name = c_char_buf_to_string(&info.name);
            let module = c_char_buf_to_string(&info.module);
            let step_count = if (info.flags & CLAP_PARAM_IS_STEPPED) != 0 {
                (info.max_value - info.min_value).max(0.0) as u32
            } else {
                0
            };
            params.push(ScannedParamInfo {
                id: info.id,
                name: if name.trim().is_empty() {
                    format!("param_{}", info.id)
                } else {
                    name
                },
                module,
                min: info.min_value,
                max: info.max_value,
                default_value: info.default_value,
                step_count,
                automatable: (info.flags & CLAP_PARAM_IS_AUTOMATABLE) != 0,
            });
        }
    }
    params
}

/// Executes `--scan --format clap <plugin_path>` and prints a [`PluginScanEnvelope`] JSON object.
pub fn run_scan(plugin_path: &str) -> i32 {
    let envelope = if is_loopback_spec(plugin_path) {
        build_loopback_scan_envelope(PluginFormat::Clap, plugin_path)
    } else if !Path::new(plugin_path).exists() {
        build_error_envelope(
            plugin_path,
            format!("CLAP plugin path does not exist: {plugin_path}"),
        )
    } else {
        match probe_descriptor_fields(plugin_path) {
            Err(err) => build_error_envelope(plugin_path, err),
            Ok((id, name, vendor, version, category)) => {
                match ClapBackend::open(plugin_path, 48_000.0, 512) {
                    Ok(backend) => {
                        let (audio_inputs, audio_outputs, aux_out_buses, sidechain_inputs) =
                            backend.query_audio_port_summary();
                        let (has_midi_input, has_midi_output) = backend.query_note_port_summary();
                        let has_gui = backend.has_gui();
                        let latency_samples = backend.latency_samples();
                        let parameters = scan_clap_parameters(backend.raw_plugin());
                        PluginScanEnvelope {
                            data: ScannedPluginMetadata {
                                format: PluginFormat::Clap,
                                id,
                                name,
                                vendor,
                                version,
                                category,
                                path: plugin_path.to_string(),
                                audio_inputs,
                                audio_outputs,
                                aux_out_buses,
                                sidechain_inputs,
                                has_midi_input,
                                has_midi_output,
                                has_gui,
                                latency_samples,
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
            }
        }
    };

    println!("{}", encode_scan_envelope_json(&envelope));
    0
}
