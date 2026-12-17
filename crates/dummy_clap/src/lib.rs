//! Minimal raw C-ABI CLAP plugin fixture (`com.example.dummy_clap`) built directly on `clap-sys`.
//!
//! Synthesizes a pitch-tracked sine wave and implements the CLAP entry, factory, audio-ports,
//! and note-ports tables exercised by `tonband-clap-host` and engine integration tests.

use std::ffi::{CStr, c_char, c_void};

use clap_sys::{
    entry::clap_plugin_entry,
    events::{
        CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
        clap_event_midi, clap_event_note,
    },
    ext::{
        audio_ports::{
            CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, CLAP_PORT_MONO, clap_audio_port_info,
            clap_plugin_audio_ports,
        },
        note_ports::{
            CLAP_EXT_NOTE_PORTS, CLAP_NOTE_DIALECT_CLAP, CLAP_NOTE_DIALECT_MIDI,
            clap_note_port_info, clap_plugin_note_ports,
        },
    },
    factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory},
    host::clap_host,
    id::CLAP_INVALID_ID,
    plugin::{clap_plugin, clap_plugin_descriptor},
    plugin_features::{
        CLAP_PLUGIN_FEATURE_INSTRUMENT, CLAP_PLUGIN_FEATURE_MONO, CLAP_PLUGIN_FEATURE_SYNTHESIZER,
    },
    process::{CLAP_PROCESS_CONTINUE, CLAP_PROCESS_ERROR, clap_process, clap_process_status},
    version::CLAP_VERSION,
};

const DEFAULT_SAMPLE_RATE_HZ: f32 = 44_100.0;
const DEFAULT_FREQUENCY_HZ: f32 = 440.0;
const MIDI_A4_NOTE: f32 = 69.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
const MIDI_STATUS_MASK: u8 = 0xF0;
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;

const PLUGIN_ID: &CStr = c"com.example.dummy_clap";

#[repr(transparent)]
#[derive(Debug)]
struct SyncDescriptor(clap_plugin_descriptor);

// SAFETY: Every pointer inside `DUMMY_DESCRIPTOR` references immutable `'static` C strings/arrays.
unsafe impl Sync for SyncDescriptor {}

#[repr(transparent)]
#[derive(Debug)]
struct SyncFeatures([*const c_char; 4]);

// SAFETY: Every element in `DUMMY_FEATURES` is either a `'static` C string literal or null.
unsafe impl Sync for SyncFeatures {}

#[repr(transparent)]
#[derive(Debug)]
pub struct SyncEntry(pub clap_plugin_entry);

// SAFETY: `clap_plugin_entry` contains only immutable `'static` function pointers and version fields.
unsafe impl Sync for SyncEntry {}

static DUMMY_FEATURES: SyncFeatures = SyncFeatures([
    CLAP_PLUGIN_FEATURE_INSTRUMENT.as_ptr(),
    CLAP_PLUGIN_FEATURE_SYNTHESIZER.as_ptr(),
    CLAP_PLUGIN_FEATURE_MONO.as_ptr(),
    core::ptr::null(),
]);

static DUMMY_DESCRIPTOR: SyncDescriptor = SyncDescriptor(clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: PLUGIN_ID.as_ptr(),
    name: c"Dummy CLAP".as_ptr(),
    vendor: c"Tona".as_ptr(),
    url: c"https://tona.studio".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast(),
    description: c"Minimal raw clap-sys sine test plugin".as_ptr(),
    features: DUMMY_FEATURES.0.as_ptr(),
});

/// Per-instance state stored inside `clap_plugin.plugin_data`.
#[derive(Debug)]
struct DummyPluginInstance {
    raw: clap_plugin,
    phase: f32,
    frequency: f32,
    sample_rate: f32,
    active: bool,
}

impl DummyPluginInstance {
    fn midi_note_to_hz(note: u8) -> f32 {
        DEFAULT_FREQUENCY_HZ * 2.0_f32.powf((f32::from(note) - MIDI_A4_NOTE) / SEMITONES_PER_OCTAVE)
    }

    fn copy_c_name(dst: &mut [c_char], src: &[u8]) {
        dst.fill(0);
        let copy_len = src.len().min(dst.len().saturating_sub(1));
        for (slot, &byte) in dst.iter_mut().take(copy_len).zip(src.iter()) {
            *slot = byte as c_char;
        }
    }
}

// SAFETY: CLAP C ABI callback; performs no pointer dereference.
const unsafe extern "C" fn plugin_init(_: *const clap_plugin) -> bool {
    true
}

// SAFETY: CLAP C ABI callback; validates `plugin` and `plugin_data` non-null before reclaiming the `Box::into_raw` instance once.
unsafe extern "C" fn plugin_destroy(plugin: *const clap_plugin) {
    if plugin.is_null() {
        return;
    }
    // SAFETY: `plugin_data` was allocated via `Box::into_raw` in `factory_create_plugin` and is destroyed once.
    let data = unsafe { (*plugin).plugin_data.cast::<DummyPluginInstance>() };
    if !data.is_null() {
        // SAFETY: Reclaiming uniquely owned `DummyPluginInstance` heap allocation on CLAP `destroy`.
        drop(unsafe { Box::from_raw(data) });
    }
}

// SAFETY: CLAP C ABI main-thread callback; validates `plugin` non-null before initializing `DummyPluginInstance`.
unsafe extern "C" fn plugin_activate(
    plugin: *const clap_plugin,
    sample_rate: f64,
    _: u32,
    _: u32,
) -> bool {
    if plugin.is_null() {
        return false;
    }
    // SAFETY: `plugin_data` points to a valid `DummyPluginInstance` on the main thread during `activate`.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<DummyPluginInstance>() };
    if sample_rate.is_finite() && sample_rate > 0.0 {
        inst.sample_rate = sample_rate as f32;
    }
    inst.phase = 0.0;
    inst.frequency = DEFAULT_FREQUENCY_HZ;
    inst.active = true;
    true
}

// SAFETY: CLAP C ABI callback; performs no pointer dereference.
const unsafe extern "C" fn plugin_deactivate(_: *const clap_plugin) {}

// SAFETY: CLAP C ABI callback; performs no pointer dereference.
const unsafe extern "C" fn plugin_start_processing(_: *const clap_plugin) -> bool {
    true
}

// SAFETY: CLAP C ABI callback; performs no pointer dereference.
const unsafe extern "C" fn plugin_stop_processing(_: *const clap_plugin) {}

// SAFETY: CLAP C ABI audio-thread callback; validates `plugin` non-null before resetting oscillator phase.
unsafe extern "C" fn plugin_reset(plugin: *const clap_plugin) {
    if plugin.is_null() {
        return;
    }
    // SAFETY: `plugin_data` points to our active `DummyPluginInstance`.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<DummyPluginInstance>() };
    inst.phase = 0.0;
}

// SAFETY: CLAP C ABI audio-thread callback; validates `plugin`, `process`, and host bus/event pointers per CLAP `process` contract.
unsafe extern "C" fn plugin_process(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    if plugin.is_null() || process.is_null() {
        return CLAP_PROCESS_ERROR;
    }
    // SAFETY: `plugin` and `process` are non-null and exclusively borrowed on the audio thread during `process`.
    let (inst, proc_ref) = unsafe {
        (
            &mut *(*plugin).plugin_data.cast::<DummyPluginInstance>(),
            &*process,
        )
    };

    if !proc_ref.in_events.is_null() {
        // SAFETY: `in_events` is verified non-null for this `process` block.
        let in_events = unsafe { &*proc_ref.in_events };
        if let (Some(size_fn), Some(get_fn)) = (in_events.size, in_events.get) {
            // SAFETY: Querying CLAP input event count via valid `in_events` table.
            let count = unsafe { size_fn(proc_ref.in_events) };
            for idx in 0..count {
                // SAFETY: `idx < count` returned by `in_events.size`.
                let hdr_ptr = unsafe { get_fn(proc_ref.in_events, idx) };
                if hdr_ptr.is_null() {
                    continue;
                }
                // SAFETY: `hdr_ptr` is non-null per CLAP `in_events.get`.
                let hdr = unsafe { *hdr_ptr };
                if hdr.space_id != CLAP_CORE_EVENT_SPACE_ID {
                    continue;
                }
                match hdr.type_ {
                    CLAP_EVENT_NOTE_ON
                        if (hdr.size as usize) >= core::mem::size_of::<clap_event_note>() =>
                    {
                        // SAFETY: Header type and byte size validate `clap_event_note`.
                        let ev =
                            unsafe { core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_note>()) };
                        if (0..=127).contains(&ev.key) {
                            inst.frequency = DummyPluginInstance::midi_note_to_hz(ev.key as u8);
                            inst.active = true;
                        }
                    }
                    CLAP_EVENT_NOTE_OFF
                        if (hdr.size as usize) >= core::mem::size_of::<clap_event_note>() =>
                    {
                        inst.active = false;
                    }
                    CLAP_EVENT_MIDI
                        if (hdr.size as usize) >= core::mem::size_of::<clap_event_midi>() =>
                    {
                        // SAFETY: Header type and byte size validate `clap_event_midi`.
                        let ev =
                            unsafe { core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_midi>()) };
                        let status = ev.data[0] & MIDI_STATUS_MASK;
                        if status == MIDI_STATUS_NOTE_ON && ev.data[2] > 0 {
                            inst.frequency =
                                DummyPluginInstance::midi_note_to_hz(ev.data[1] & 0x7F);
                            inst.active = true;
                        } else if status == MIDI_STATUS_NOTE_OFF
                            || (status == MIDI_STATUS_NOTE_ON && ev.data[2] == 0)
                        {
                            inst.active = false;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let frames = proc_ref.frames_count as usize;
    if proc_ref.audio_outputs_count > 0 && !proc_ref.audio_outputs.is_null() && frames > 0 {
        // SAFETY: `audio_outputs_count > 0` and `audio_outputs` is non-null.
        let out_bus = unsafe { &mut *proc_ref.audio_outputs };
        let ch_count = out_bus.channel_count as usize;
        if !out_bus.data32.is_null() && ch_count > 0 {
            let phase_inc = inst.frequency / inst.sample_rate.max(1.0);
            for frame_idx in 0..frames {
                let sample = if inst.active {
                    let s = (inst.phase * core::f32::consts::TAU).sin();
                    inst.phase += phase_inc;
                    if inst.phase >= 1.0 {
                        inst.phase -= 1.0;
                    }
                    s
                } else {
                    0.0
                };
                for ch in 0..ch_count {
                    // SAFETY: `ch < ch_count` on `out_bus.data32`.
                    let ch_ptr = unsafe { *out_bus.data32.add(ch) };
                    if !ch_ptr.is_null() {
                        // SAFETY: Each channel buffer holds `frames` writable `f32` samples.
                        unsafe { *ch_ptr.add(frame_idx) = sample };
                    }
                }
            }
        }
    }

    CLAP_PROCESS_CONTINUE
}

// SAFETY: CLAP C ABI `audio_ports.count` callback; returns constant port count without dereferencing pointers.
const unsafe extern "C" fn audio_ports_count(_: *const clap_plugin, _: bool) -> u32 {
    1
}

// SAFETY: CLAP C ABI `audio_ports.get` callback; validates `index == 0` and `info` non-null before writing `clap_audio_port_info`.
unsafe extern "C" fn audio_ports_get(
    _: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    if index != 0 || info.is_null() {
        return false;
    }
    // SAFETY: `info` is verified non-null and writable per CLAP `audio_ports.get` contract.
    let out = unsafe { &mut *info };
    out.id = if is_input { 1 } else { 2 };
    DummyPluginInstance::copy_c_name(&mut out.name, if is_input { b"in" } else { b"out" });
    out.flags = CLAP_AUDIO_PORT_IS_MAIN;
    out.channel_count = 1;
    out.port_type = CLAP_PORT_MONO.as_ptr();
    out.in_place_pair = CLAP_INVALID_ID;
    true
}

static AUDIO_PORTS_EXT: clap_plugin_audio_ports = clap_plugin_audio_ports {
    count: Some(audio_ports_count),
    get: Some(audio_ports_get),
};

// SAFETY: CLAP C ABI `note_ports.count` callback; performs no pointer dereference.
const unsafe extern "C" fn note_ports_count(_: *const clap_plugin, is_input: bool) -> u32 {
    if is_input { 1 } else { 0 }
}

// SAFETY: CLAP C ABI `note_ports.get` callback; validates `is_input`, `index == 0`, and `info` non-null before writing `clap_note_port_info`.
unsafe extern "C" fn note_ports_get(
    _: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_note_port_info,
) -> bool {
    if !is_input || index != 0 || info.is_null() {
        return false;
    }
    // SAFETY: `info` is verified non-null and writable per CLAP `note_ports.get` contract.
    let out = unsafe { &mut *info };
    out.id = 0;
    out.supported_dialects = CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
    out.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    DummyPluginInstance::copy_c_name(&mut out.name, b"MIDI In");
    true
}

static NOTE_PORTS_EXT: clap_plugin_note_ports = clap_plugin_note_ports {
    count: Some(note_ports_count),
    get: Some(note_ports_get),
};

// SAFETY: CLAP C ABI `get_extension` callback; validates `id` non-null and NUL-terminated before comparing extension identifiers.
unsafe extern "C" fn plugin_get_extension(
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
    } else {
        core::ptr::null()
    }
}

// SAFETY: CLAP C ABI callback; performs no pointer dereference.
const unsafe extern "C" fn plugin_on_main_thread(_: *const clap_plugin) {}

// SAFETY: CLAP C ABI factory callback; returns constant plugin count without dereferencing pointers.
const unsafe extern "C" fn factory_get_plugin_count(_: *const clap_plugin_factory) -> u32 {
    1
}

// SAFETY: CLAP C ABI factory callback; returns static descriptor pointer when `index == 0` without dereferencing `factory`.
unsafe extern "C" fn factory_get_plugin_descriptor(
    _: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    if index == 0 {
        &raw const DUMMY_DESCRIPTOR.0
    } else {
        core::ptr::null()
    }
}

// SAFETY: CLAP C ABI factory callback; validates `plugin_id` non-null and NUL-terminated before allocating `DummyPluginInstance`.
unsafe extern "C" fn factory_create_plugin(
    _: *const clap_plugin_factory,
    _: *const clap_host,
    plugin_id: *const c_char,
) -> *const clap_plugin {
    if plugin_id.is_null() {
        return core::ptr::null();
    }
    // SAFETY: `plugin_id` is verified non-null and NUL-terminated per CLAP factory contract.
    let requested = unsafe { CStr::from_ptr(plugin_id) };
    if requested != PLUGIN_ID {
        return core::ptr::null();
    }

    let mut boxed = Box::new(DummyPluginInstance {
        raw: clap_plugin {
            desc: &raw const DUMMY_DESCRIPTOR.0,
            plugin_data: core::ptr::null_mut(),
            init: Some(plugin_init),
            destroy: Some(plugin_destroy),
            activate: Some(plugin_activate),
            deactivate: Some(plugin_deactivate),
            start_processing: Some(plugin_start_processing),
            stop_processing: Some(plugin_stop_processing),
            reset: Some(plugin_reset),
            process: Some(plugin_process),
            get_extension: Some(plugin_get_extension),
            on_main_thread: Some(plugin_on_main_thread),
        },
        phase: 0.0,
        frequency: DEFAULT_FREQUENCY_HZ,
        sample_rate: DEFAULT_SAMPLE_RATE_HZ,
        active: true,
    });
    let raw_self = (&raw mut *boxed).cast::<c_void>();
    boxed.raw.plugin_data = raw_self;
    let leaked = Box::into_raw(boxed);
    // SAFETY: `leaked` is freshly allocated and stays valid until `plugin_destroy` reclaims it.
    unsafe { &raw const (*leaked).raw }
}

static DUMMY_FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(factory_get_plugin_count),
    get_plugin_descriptor: Some(factory_get_plugin_descriptor),
    create_plugin: Some(factory_create_plugin),
};

// SAFETY: CLAP C ABI entry init callback; performs no pointer dereference.
const unsafe extern "C" fn entry_init(_: *const c_char) -> bool {
    true
}

// SAFETY: CLAP C ABI entry deinit callback; performs no pointer dereference.
const unsafe extern "C" fn entry_deinit() {}

// SAFETY: CLAP C ABI entry factory lookup; validates `factory_id` non-null and NUL-terminated per CLAP `get_factory` ABI.
unsafe extern "C" fn entry_get_factory(factory_id: *const c_char) -> *const c_void {
    if factory_id.is_null() {
        return core::ptr::null();
    }
    // SAFETY: `factory_id` is verified non-null and NUL-terminated per CLAP `get_factory` ABI.
    let requested = unsafe { CStr::from_ptr(factory_id) };
    if requested == CLAP_PLUGIN_FACTORY_ID {
        (&raw const DUMMY_FACTORY).cast::<c_void>()
    } else {
        core::ptr::null()
    }
}

/// Exported CLAP plugin entry table (`clap_entry`).
// SAFETY: Exported CLAP C ABI symbol required by CLAP hosts; unique in this cdylib.
#[unsafe(no_mangle)]
pub static clap_entry: SyncEntry = SyncEntry(clap_plugin_entry {
    clap_version: CLAP_VERSION,
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
});
