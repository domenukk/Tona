//! Raw `clap-sys` extension vtables (`audio-ports`, `note-ports`, `params`, `state`, `gui`)
//! and `ExportGraphData` state-stream persistence for [`super::TonaRackClapPlugin`].

use core::ffi::{CStr, c_char, c_void};

use clap_sys::{
    events::{clap_input_events, clap_output_events},
    ext::{
        audio_ports::{
            CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, CLAP_PORT_MONO, CLAP_PORT_STEREO,
            clap_audio_port_info, clap_plugin_audio_ports,
        },
        gui::{CLAP_EXT_GUI, clap_gui_resize_hints, clap_plugin_gui, clap_window},
        note_ports::{
            CLAP_EXT_NOTE_PORTS, CLAP_NOTE_DIALECT_CLAP, CLAP_NOTE_DIALECT_MIDI,
            clap_note_port_info, clap_plugin_note_ports,
        },
        params::{
            CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE, CLAP_PARAM_IS_MODULATABLE, clap_param_info,
            clap_plugin_params,
        },
        state::{CLAP_EXT_STATE, clap_plugin_state},
    },
    id::{CLAP_INVALID_ID, clap_id},
    plugin::clap_plugin,
    stream::{clap_istream, clap_ostream},
};

use super::{TONARACK_CLAP_PARAM_SPECS, TonaRackClapInstance, copy_c_bytes};

/// Default width for the plugin GUI window in pixels.
const DEFAULT_GUI_WIDTH: u32 = 800;
/// Default height for the plugin GUI window in pixels.
const DEFAULT_GUI_HEIGHT: u32 = 600;
/// Number of audio input and output buses (`Main` + `Sidechain` / `Aux`).
const DEFAULT_AUDIO_PORT_COUNT: u32 = 2;
/// Read chunk size when streaming CLAP `clap_istream` state payloads.
const STATE_STREAM_CHUNK_BYTES: usize = 4096;
/// Hard cap (`32 MiB`) on incoming CLAP state streams to match `TonaRack` patch validation.
const MAX_STATE_STREAM_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn serialize_export_state(
    export_data: &crate::audio::persistence::ExportGraphData,
) -> Result<Vec<u8>, String> {
    serde_json::to_vec(export_data).map_err(|err| format!("Failed serializing plugin state: {err}"))
}

pub(super) fn deserialize_state_bytes(
    bytes: &[u8],
) -> Result<crate::audio::persistence::ExportGraphData, String> {
    serde_json::from_slice(bytes).map_err(|err| format!("Failed parsing plugin state JSON: {err}"))
}

pub(super) fn write_all_clap_ostream(stream: *const clap_ostream, bytes: &[u8]) -> bool {
    if stream.is_null() {
        return false;
    }
    // SAFETY: `stream` is verified non-null for the duration of `clap.state.save`.
    let Some(write_fn) = (unsafe { (*stream).write }) else {
        return false;
    };
    let mut offset = 0usize;
    while offset < bytes.len() {
        let remaining = &bytes[offset..];
        // SAFETY: Passing readable slice pointer and exact remaining length to host `ostream.write`.
        let written = unsafe {
            write_fn(
                stream,
                remaining.as_ptr().cast::<c_void>(),
                remaining.len() as u64,
            )
        };
        if written <= 0 {
            return false;
        }
        offset = offset.saturating_add(written as usize);
    }
    true
}

pub(super) fn read_all_clap_istream(stream: *const clap_istream) -> Result<Vec<u8>, String> {
    if stream.is_null() {
        return Err("CLAP input stream pointer is null".to_string());
    }
    // SAFETY: `stream` is verified non-null for the duration of `clap.state.load`.
    let Some(read_fn) = (unsafe { (*stream).read }) else {
        return Err("CLAP input stream missing read callback".to_string());
    };
    let mut out = Vec::new();
    let mut chunk = [0_u8; STATE_STREAM_CHUNK_BYTES];
    loop {
        // SAFETY: Passing writable stack buffer `chunk` and its exact capacity to host `istream.read`.
        let got = unsafe {
            read_fn(
                stream,
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as u64,
            )
        };
        if got < 0 {
            return Err("CLAP input stream read returned error".to_string());
        }
        if got == 0 {
            break;
        }
        let n = (got as usize).min(chunk.len());
        if out.len().saturating_add(n) > MAX_STATE_STREAM_BYTES {
            return Err("CLAP input stream exceeds 32 MiB patch limit".to_string());
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

fn spawn_export_nodes(
    export_data: &crate::audio::persistence::ExportGraphData,
    registry: &crate::core::module::ModuleRegistry,
    rx: &audio_engine::queues::CommandQueue,
) -> (
    Vec<(
        audio_engine::graph::NodeId,
        audio_engine::graph::NodeDefinition,
    )>,
    Vec<audio_engine::graph::NodeId>,
    Option<audio_engine::graph::NodeId>,
) {
    let mut definitions = Vec::new();
    let mut all_nodes = Vec::new();
    let mut master_node = None;

    for node in &export_data.nodes {
        if node.module_name == "Output" {
            master_node = Some(audio_engine::graph::NodeId(node.uuid));
        }
        if let Some(mut graph_node) = registry.spawn_audio_node(&node.module_name) {
            let def = graph_node.definition();
            definitions.push((audio_engine::graph::NodeId(node.uuid), def));
            all_nodes.push(audio_engine::graph::NodeId(node.uuid));

            for (name, value) in &node.parameters {
                graph_node.set_parameter(name, audio_engine::graph::DataValue::Control(*value));
            }

            if let Err(err) = rx.send(audio_engine::commands::AudioCommand::SpawnNode(
                audio_engine::graph::NodeId(node.uuid),
                graph_node,
            )) {
                bevy::log::error!("TonaRack CLAP: Failed to send SpawnNode command: {err:?}");
            }
        }
    }

    (definitions, all_nodes, master_node)
}

fn compile_and_send_topology(
    all_nodes: &[audio_engine::graph::NodeId],
    export_data: &crate::audio::persistence::ExportGraphData,
    definitions: &[(
        audio_engine::graph::NodeId,
        audio_engine::graph::NodeDefinition,
    )],
    rx: &audio_engine::queues::CommandQueue,
) -> Result<(), String> {
    let serialized_wires: Vec<audio_engine::persistence::SerializedWire> = export_data
        .wires
        .iter()
        .map(|w| audio_engine::persistence::SerializedWire {
            source_node: audio_engine::graph::NodeId(w.source_node),
            source_port: w.source_port.clone(),
            target_node: audio_engine::graph::NodeId(w.dest_node),
            target_port: w.dest_port.clone(),
        })
        .collect();

    let (wires, layers) =
        audio_engine::persistence::compile_topology(all_nodes, &serialized_wires, definitions)
            .map_err(|err| format!("Failed to compile topology: {err:?}"))?;

    if let Err(err) = rx.send(audio_engine::commands::AudioCommand::UpdateTopology {
        wires,
        execution_order: layers,
        definitions: definitions.to_vec(),
        modulations: Vec::new(),
    }) {
        bevy::log::error!("TonaRack CLAP: Failed to send UpdateTopology command: {err:?}");
    }

    Ok(())
}

// SAFETY: CLAP C ABI `audio_ports.count` callback; returns constant port count without dereferencing pointers.
const unsafe extern "C" fn audio_ports_count(_: *const clap_plugin, _: bool) -> u32 {
    DEFAULT_AUDIO_PORT_COUNT
}

// SAFETY: CLAP C ABI `audio_ports.get` callback; validates `info` non-null and `index` bounds before writing `clap_audio_port_info`.
unsafe extern "C" fn audio_ports_get(
    _: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    if info.is_null() || index >= DEFAULT_AUDIO_PORT_COUNT {
        return false;
    }
    // SAFETY: `info` is verified non-null and writable per CLAP `audio_ports.get` contract.
    let out = unsafe { &mut *info };
    out.in_place_pair = CLAP_INVALID_ID;
    match (is_input, index) {
        (true, 0) => {
            out.id = 0;
            copy_c_bytes(&mut out.name, b"Main Input");
            out.flags = CLAP_AUDIO_PORT_IS_MAIN;
            out.channel_count = 2;
            out.port_type = CLAP_PORT_STEREO.as_ptr();
            true
        }
        (true, 1) => {
            out.id = 1;
            copy_c_bytes(&mut out.name, b"Sidechain");
            out.flags = 0;
            out.channel_count = 1;
            out.port_type = CLAP_PORT_MONO.as_ptr();
            true
        }
        (false, 0) => {
            out.id = 2;
            copy_c_bytes(&mut out.name, b"Main Output");
            out.flags = CLAP_AUDIO_PORT_IS_MAIN;
            out.channel_count = 2;
            out.port_type = CLAP_PORT_STEREO.as_ptr();
            true
        }
        (false, 1) => {
            out.id = 3;
            copy_c_bytes(&mut out.name, b"Aux Output");
            out.flags = 0;
            out.channel_count = 2;
            out.port_type = CLAP_PORT_STEREO.as_ptr();
            true
        }
        _ => false,
    }
}

static AUDIO_PORTS_EXT: clap_plugin_audio_ports = clap_plugin_audio_ports {
    count: Some(audio_ports_count),
    get: Some(audio_ports_get),
};

// SAFETY: CLAP C ABI `note_ports.count` callback; validates `plugin` non-null before reading `TonaRackClapInstance`.
unsafe extern "C" fn note_ports_count(plugin: *const clap_plugin, is_input: bool) -> u32 {
    if !is_input || plugin.is_null() {
        return 0;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance`.
    let inst = unsafe { &*(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    if inst.midi_ports.is_empty() {
        1
    } else {
        inst.midi_ports.len() as u32
    }
}

// SAFETY: CLAP C ABI `note_ports.get` callback; validates `plugin` and `info` non-null before writing `clap_note_port_info`.
unsafe extern "C" fn note_ports_get(
    plugin: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_note_port_info,
) -> bool {
    if !is_input || plugin.is_null() || info.is_null() {
        return false;
    }
    // SAFETY: `plugin` and `info` are verified non-null.
    let (inst, out) = unsafe {
        (
            &*(*plugin).plugin_data.cast::<TonaRackClapInstance>(),
            &mut *info,
        )
    };
    out.supported_dialects = CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
    out.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    if inst.midi_ports.is_empty() {
        if index != 0 {
            return false;
        }
        out.id = 0;
        copy_c_bytes(&mut out.name, b"Omni MIDI");
        true
    } else if (index as usize) < inst.midi_ports.len() {
        out.id = index;
        let formatted = format!("MIDI Input {}", index + 1);
        copy_c_bytes(&mut out.name, formatted.as_bytes());
        true
    } else {
        false
    }
}

static NOTE_PORTS_EXT: clap_plugin_note_ports = clap_plugin_note_ports {
    count: Some(note_ports_count),
    get: Some(note_ports_get),
};

// SAFETY: CLAP C ABI `params.count` callback; returns static parameter count without dereferencing pointers.
const unsafe extern "C" fn params_count(_: *const clap_plugin) -> u32 {
    TONARACK_CLAP_PARAM_SPECS.len() as u32
}

// SAFETY: CLAP C ABI `params.get_info` callback; validates `param_info` non-null and `param_index` bounds before writing.
unsafe extern "C" fn params_get_info(
    _: *const clap_plugin,
    param_index: u32,
    param_info: *mut clap_param_info,
) -> bool {
    if param_info.is_null() {
        return false;
    }
    let Some(spec) = TONARACK_CLAP_PARAM_SPECS.get(param_index as usize) else {
        return false;
    };
    // SAFETY: `param_info` is verified non-null and writable per CLAP `params.get_info` contract.
    let out = unsafe { &mut *param_info };
    out.id = spec.id;
    out.flags = CLAP_PARAM_IS_AUTOMATABLE | CLAP_PARAM_IS_MODULATABLE;
    out.cookie = core::ptr::null_mut();
    copy_c_bytes(&mut out.name, spec.name);
    copy_c_bytes(&mut out.module, b"Synth");
    out.min_value = spec.min_value;
    out.max_value = spec.max_value;
    out.default_value = spec.default_value;
    true
}

// SAFETY: CLAP C ABI `params.get_value` callback; validates `plugin` and `out_value` non-null before writing `f64`.
unsafe extern "C" fn params_get_value(
    plugin: *const clap_plugin,
    param_id: clap_id,
    out_value: *mut f64,
) -> bool {
    if plugin.is_null() || out_value.is_null() {
        return false;
    }
    // SAFETY: `plugin` and `out_value` are verified non-null.
    let inst = unsafe { &*(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    let Some(&val) = inst.param_values.get(param_id as usize) else {
        return false;
    };
    // SAFETY: Writing queried `f64` value to host-provided `out_value` pointer.
    unsafe { *out_value = val };
    true
}

// SAFETY: CLAP C ABI `params.value_to_text` callback; validates `out_buffer` non-null and non-zero capacity before writing NUL-terminated text.
unsafe extern "C" fn params_value_to_text(
    _: *const clap_plugin,
    param_id: clap_id,
    value: f64,
    out_buffer: *mut c_char,
    out_buffer_capacity: u32,
) -> bool {
    if out_buffer.is_null() || out_buffer_capacity == 0 {
        return false;
    }
    if TONARACK_CLAP_PARAM_SPECS.get(param_id as usize).is_none() {
        return false;
    }
    let formatted = format!("{value:.3}");
    // SAFETY: `out_buffer` is verified non-null with capacity `out_buffer_capacity >= 1`.
    let dst = unsafe { core::slice::from_raw_parts_mut(out_buffer, out_buffer_capacity as usize) };
    copy_c_bytes(dst, formatted.as_bytes());
    true
}

// SAFETY: CLAP C ABI `params.text_to_value` callback; validates `param_value_text` and `out_value` non-null before parsing and writing `f64`.
unsafe extern "C" fn params_text_to_value(
    _: *const clap_plugin,
    param_id: clap_id,
    param_value_text: *const c_char,
    out_value: *mut f64,
) -> bool {
    if param_value_text.is_null() || out_value.is_null() {
        return false;
    }
    let Some(spec) = TONARACK_CLAP_PARAM_SPECS.get(param_id as usize) else {
        return false;
    };
    // SAFETY: `param_value_text` is verified non-null and NUL-terminated per CLAP ABI.
    let Ok(text) = (unsafe { CStr::from_ptr(param_value_text) }).to_str() else {
        return false;
    };
    let Ok(parsed) = text.trim().parse::<f64>() else {
        return false;
    };
    // SAFETY: `out_value` is verified non-null.
    unsafe { *out_value = parsed.clamp(spec.min_value, spec.max_value) };
    true
}

// SAFETY: CLAP C ABI `params.flush` callback; validates `plugin` non-null before ingesting `in_events`.
unsafe extern "C" fn params_flush(
    plugin: *const clap_plugin,
    in_events: *const clap_input_events,
    _: *const clap_output_events,
) {
    if plugin.is_null() {
        return;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance`.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    inst.ingest_input_events(in_events);
}

static PARAMS_EXT: clap_plugin_params = clap_plugin_params {
    count: Some(params_count),
    get_info: Some(params_get_info),
    get_value: Some(params_get_value),
    value_to_text: Some(params_value_to_text),
    text_to_value: Some(params_text_to_value),
    flush: Some(params_flush),
};

// SAFETY: CLAP C ABI `state.save` callback; validates `plugin` and `stream` non-null on the main thread.
unsafe extern "C" fn state_save(plugin: *const clap_plugin, stream: *const clap_ostream) -> bool {
    if plugin.is_null() || stream.is_null() {
        return false;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance` on the main thread.
    let inst = unsafe { &*(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    let default_state;
    let target = if let Some(existing) = &inst.loaded_state {
        existing
    } else {
        default_state = crate::audio::persistence::ExportGraphData::default();
        &default_state
    };
    match serialize_export_state(target) {
        Ok(bytes) => write_all_clap_ostream(stream, &bytes),
        Err(err) => {
            bevy::log::error!("TonaRack CLAP: {err}");
            false
        }
    }
}

// SAFETY: CLAP C ABI `state.load` callback; validates `plugin` and `stream` non-null on the main thread.
unsafe extern "C" fn state_load(plugin: *const clap_plugin, stream: *const clap_istream) -> bool {
    if plugin.is_null() || stream.is_null() {
        return false;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance` on the main thread.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    let bytes = match read_all_clap_istream(stream) {
        Ok(b) => b,
        Err(err) => {
            bevy::log::error!("TonaRack CLAP: {err}");
            return false;
        }
    };
    let export_data = match deserialize_state_bytes(&bytes) {
        Ok(data) => data,
        Err(err) => {
            bevy::log::error!("TonaRack CLAP: {err}");
            return false;
        }
    };

    let mut registry = crate::core::module::ModuleRegistry::default();
    crate::register_default_modules(&mut registry);

    let (definitions, all_nodes, master_node) =
        spawn_export_nodes(&export_data, &registry, &inst.rx);
    if let Err(err) = compile_and_send_topology(&all_nodes, &export_data, &definitions, &inst.rx) {
        bevy::log::error!("TonaRack CLAP: {err}");
        return false;
    }
    if let Some(master) = master_node
        && let Err(err) = inst
            .rx
            .send(audio_engine::commands::AudioCommand::SetMasterOutput(Some(
                master,
            )))
    {
        bevy::log::error!("TonaRack CLAP: Failed to send SetMasterOutput command: {err:?}");
    }

    inst.loaded_state = Some(export_data);
    true
}

static STATE_EXT: clap_plugin_state = clap_plugin_state {
    save: Some(state_save),
    load: Some(state_load),
};

// SAFETY: CLAP C ABI `gui.is_api_supported` callback; performs no pointer dereference.
unsafe extern "C" fn gui_is_api_supported(
    _: *const clap_plugin,
    _: *const c_char,
    is_floating: bool,
) -> bool {
    if std::env::var("TONARACK_TEST_FLOATING_GUI").is_ok() {
        is_floating
    } else {
        true
    }
}

// SAFETY: CLAP C ABI `gui.get_preferred_api` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_get_preferred_api(
    _: *const clap_plugin,
    _: *mut *const c_char,
    _: *mut bool,
) -> bool {
    false
}

// SAFETY: CLAP C ABI `gui.create` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_create(_: *const clap_plugin, _: *const c_char, _: bool) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.destroy` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_destroy(_: *const clap_plugin) {}

// SAFETY: CLAP C ABI `gui.set_scale` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_set_scale(_: *const clap_plugin, _: f64) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.get_size` callback; validates `width` and `height` non-null before writing dimensions.
unsafe extern "C" fn gui_get_size(
    _: *const clap_plugin,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    if width.is_null() || height.is_null() {
        return false;
    }
    // SAFETY: `width` and `height` are verified non-null writable pointers.
    unsafe {
        *width = DEFAULT_GUI_WIDTH;
        *height = DEFAULT_GUI_HEIGHT;
    }
    true
}

// SAFETY: CLAP C ABI `gui.can_resize` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_can_resize(_: *const clap_plugin) -> bool {
    false
}

// SAFETY: CLAP C ABI `gui.get_resize_hints` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_get_resize_hints(
    _: *const clap_plugin,
    _: *mut clap_gui_resize_hints,
) -> bool {
    false
}

// SAFETY: CLAP C ABI `gui.adjust_size` callback; checks non-null without dereferencing pointers.
const unsafe extern "C" fn gui_adjust_size(
    _: *const clap_plugin,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    !width.is_null() && !height.is_null()
}

// SAFETY: CLAP C ABI `gui.set_size` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_set_size(_: *const clap_plugin, _: u32, _: u32) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.set_parent` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_set_parent(_: *const clap_plugin, _: *const clap_window) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.set_transient` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_set_transient(_: *const clap_plugin, _: *const clap_window) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.suggest_title` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_suggest_title(_: *const clap_plugin, _: *const c_char) {}

// SAFETY: CLAP C ABI `gui.show` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_show(_: *const clap_plugin) -> bool {
    true
}

// SAFETY: CLAP C ABI `gui.hide` callback; performs no pointer dereference.
const unsafe extern "C" fn gui_hide(_: *const clap_plugin) -> bool {
    true
}

static GUI_EXT: clap_plugin_gui = clap_plugin_gui {
    is_api_supported: Some(gui_is_api_supported),
    get_preferred_api: Some(gui_get_preferred_api),
    create: Some(gui_create),
    destroy: Some(gui_destroy),
    set_scale: Some(gui_set_scale),
    get_size: Some(gui_get_size),
    can_resize: Some(gui_can_resize),
    get_resize_hints: Some(gui_get_resize_hints),
    adjust_size: Some(gui_adjust_size),
    set_size: Some(gui_set_size),
    set_parent: Some(gui_set_parent),
    set_transient: Some(gui_set_transient),
    suggest_title: Some(gui_suggest_title),
    show: Some(gui_show),
    hide: Some(gui_hide),
};

// SAFETY: CLAP C ABI `get_extension` callback; validates `id` non-null and NUL-terminated before comparing extension identifiers.
pub(super) unsafe extern "C" fn plugin_get_extension(
    _: *const clap_plugin,
    id: *const c_char,
) -> *const c_void {
    if id.is_null() {
        return core::ptr::null();
    }
    // SAFETY: Host supplies a valid NUL-terminated extension identifier string.
    let ext_id = unsafe { CStr::from_ptr(id) };
    if ext_id == CLAP_EXT_AUDIO_PORTS {
        (&raw const AUDIO_PORTS_EXT).cast::<c_void>()
    } else if ext_id == CLAP_EXT_NOTE_PORTS {
        (&raw const NOTE_PORTS_EXT).cast::<c_void>()
    } else if ext_id == CLAP_EXT_PARAMS {
        (&raw const PARAMS_EXT).cast::<c_void>()
    } else if ext_id == CLAP_EXT_STATE {
        (&raw const STATE_EXT).cast::<c_void>()
    } else if ext_id == CLAP_EXT_GUI {
        (&raw const GUI_EXT).cast::<c_void>()
    } else {
        core::ptr::null()
    }
}
