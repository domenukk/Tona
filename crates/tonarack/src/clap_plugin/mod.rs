//! First-party `TonaRack` CLAP plugin core and raw `clap-sys = "0.5"` C-ABI exporter
//! (`MIT OR Apache-2.0`, zero external plugin framework dependencies).

mod extensions;
#[cfg(test)]
mod tests;

use core::ffi::{CStr, c_char, c_void};

use clap_sys::{
    entry::clap_plugin_entry,
    events::{
        CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
        CLAP_EVENT_PARAM_VALUE, CLAP_TRANSPORT_HAS_BEATS_TIMELINE, CLAP_TRANSPORT_HAS_TEMPO,
        CLAP_TRANSPORT_IS_LOOP_ACTIVE, CLAP_TRANSPORT_IS_PLAYING, CLAP_TRANSPORT_IS_RECORDING,
        clap_event_header, clap_event_midi, clap_event_note, clap_event_param_value,
        clap_event_transport, clap_input_events,
    },
    factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory},
    fixedpoint::CLAP_BEATTIME_FACTOR,
    host::clap_host,
    plugin::{clap_plugin, clap_plugin_descriptor},
    plugin_features::{
        CLAP_PLUGIN_FEATURE_INSTRUMENT, CLAP_PLUGIN_FEATURE_STEREO, CLAP_PLUGIN_FEATURE_SYNTHESIZER,
    },
    process::{CLAP_PROCESS_CONTINUE, CLAP_PROCESS_ERROR, clap_process, clap_process_status},
    version::CLAP_VERSION,
};
use extensions::plugin_get_extension;

use crate::{
    audio::{
        backend::AudioThreadState,
        graph::NodeId,
        plugin_synth::{
            MAX_PLUGIN_VOICES, PluginSynthPatch, PluginSynthVoice, note_off_all,
            note_off_polyphonic, note_on_polyphonic, render_voices_if_silent,
        },
    },
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::midi_input::MidiInputNode,
};

/// Canonical CLAP plugin identifier exported by [`clap_entry`].
pub const TONARACK_CLAP_ID: &CStr = c"dev.tona.tonarack";

/// Default capacity for the lock-free audio command queue.
const DEFAULT_COMMAND_QUEUE_CAPACITY: usize = 4096;
/// Default stereo channel count.
const DEFAULT_STEREO_CHANNELS: usize = 2;
/// Default sample rate prior to host `activate(...)`.
const DEFAULT_SAMPLE_RATE_HZ: f64 = 44_100.0;
/// MIDI status nibble mask.
const MIDI_STATUS_MASK: u8 = 0xF0;
/// MIDI channel nibble mask.
const MIDI_CHANNEL_MASK: u8 = 0x0F;
/// MIDI Note-Off status nibble.
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
/// MIDI Note-On status nibble.
const MIDI_STATUS_NOTE_ON: u8 = 0x90;

#[derive(Debug, Clone, Copy)]
pub(super) struct ClapParamSpec {
    pub(super) id: u32,
    pub(super) name: &'static [u8],
    pub(super) min_value: f64,
    pub(super) max_value: f64,
    pub(super) default_value: f64,
}

impl ClapParamSpec {
    pub(super) const fn new(
        id: u32,
        name: &'static [u8],
        min_value: f64,
        max_value: f64,
        default_value: f64,
    ) -> Self {
        Self {
            id,
            name,
            min_value,
            max_value,
            default_value,
        }
    }
}

pub(super) const TONARACK_CLAP_PARAM_SPECS: [ClapParamSpec; 11] = [
    ClapParamSpec::new(0, b"Gain", 0.0, 4.0, 1.0),
    ClapParamSpec::new(1, b"Cutoff", 20.0, 20_000.0, 2_200.0),
    ClapParamSpec::new(2, b"Resonance", 0.0, 0.95, 0.35),
    ClapParamSpec::new(3, b"Pan", -1.0, 1.0, 0.0),
    ClapParamSpec::new(4, b"Attack", 0.001, 4.0, 0.008),
    ClapParamSpec::new(5, b"Frequency", 20.0, 20_000.0, 440.0),
    ClapParamSpec::new(6, b"Volume", 0.0, 4.0, 1.0),
    ClapParamSpec::new(7, b"Release", 0.005, 8.0, 0.25),
    ClapParamSpec::new(8, b"Detune", 0.0, 1.0, 0.18),
    ClapParamSpec::new(9, b"Drive", 0.0, 1.0, 0.20),
    ClapParamSpec::new(10, b"Mix", 0.0, 1.0, 1.0),
];

#[repr(transparent)]
#[derive(Debug)]
struct SyncFeatures([*const c_char; 4]);

// SAFETY: Every pointer in `TONARACK_CLAP_FEATURES` is an immutable `'static` C string or null.
unsafe impl Sync for SyncFeatures {}

#[repr(transparent)]
#[derive(Debug)]
struct SyncDescriptor(clap_plugin_descriptor);

// SAFETY: Every pointer in `TONARACK_CLAP_DESCRIPTOR` targets immutable `'static` C strings/arrays.
unsafe impl Sync for SyncDescriptor {}

/// Thread-safe wrapper around `clap_plugin_entry` for the `#[unsafe(no_mangle)]` `clap_entry` symbol.
#[repr(transparent)]
#[derive(Debug)]
pub struct ClapEntryExport(pub clap_plugin_entry);

// SAFETY: `clap_plugin_entry` contains only immutable `'static` C function pointers and version fields.
unsafe impl Sync for ClapEntryExport {}

static TONARACK_CLAP_FEATURES: SyncFeatures = SyncFeatures([
    CLAP_PLUGIN_FEATURE_INSTRUMENT.as_ptr(),
    CLAP_PLUGIN_FEATURE_SYNTHESIZER.as_ptr(),
    CLAP_PLUGIN_FEATURE_STEREO.as_ptr(),
    core::ptr::null(),
]);

static TONARACK_CLAP_DESCRIPTOR: SyncDescriptor = SyncDescriptor(clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: TONARACK_CLAP_ID.as_ptr(),
    name: c"TonaRack".as_ptr(),
    vendor: c"Tona".as_ptr(),
    url: c"https://tona.studio".as_ptr(),
    manual_url: c"https://tona.studio/manual".as_ptr(),
    support_url: c"https://tona.studio/support".as_ptr(),
    version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast(),
    description: c"Modular synthesizer and audio plugin".as_ptr(),
    features: TONARACK_CLAP_FEATURES.0.as_ptr(),
});

/// Marker type for `TonaRack`'s first-party CLAP plugin exporter.
#[derive(Debug, Clone, Copy)]
pub struct TonaRackClapPlugin;

impl TonaRackClapPlugin {
    /// Returns the static raw CLAP plugin descriptor exported by `dev.tona.tonarack`.
    #[must_use]
    pub const fn raw_descriptor() -> &'static clap_plugin_descriptor {
        &TONARACK_CLAP_DESCRIPTOR.0
    }
}

/// Per-instance state owned by a hosted `TonaRack` CLAP plugin (`clap_plugin.plugin_data`).
#[derive(Debug)]
pub(super) struct TonaRackClapInstance {
    pub(super) raw: clap_plugin,
    pub(super) state: AudioThreadState,
    pub(super) rx: audio_engine::queues::CommandQueue,
    pub(super) midi_ports: Vec<NodeId>,
    pub(super) loaded_state: Option<crate::audio::persistence::ExportGraphData>,
    pub(super) interleaved_buffer: Vec<f32>,
    pub(super) input_interleaved_buffer: Vec<f32>,
    pub(super) midi_targets: Vec<audio_engine::graph::NodeId>,
    pub(super) midi_scratch: Vec<TimedMidiEvent>,
    pub(super) voices: [PluginSynthVoice; MAX_PLUGIN_VOICES],
    pub(super) patch: PluginSynthPatch,
    pub(super) param_values: [f64; TONARACK_CLAP_PARAM_SPECS.len()],
}

impl TonaRackClapInstance {
    fn new_boxed() -> Box<Self> {
        let rx = audio_engine::queues::CommandQueue::with_capacity(DEFAULT_COMMAND_QUEUE_CAPACITY);
        let mut state = AudioThreadState::new(DEFAULT_STEREO_CHANNELS, DEFAULT_SAMPLE_RATE_HZ);
        state.status_queue = Some(std::sync::Arc::new(audio_engine::queues::StatusQueue::new()));
        state.undo_queue = Some(std::sync::Arc::new(audio_engine::queues::UndoQueue::new()));
        state.arranger_gc_queue = Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
        state.custom_msg_gc_queue =
            Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
        state.node_gc_queue = Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));

        let mut param_values = [0.0_f64; TONARACK_CLAP_PARAM_SPECS.len()];
        for (slot, spec) in param_values
            .iter_mut()
            .zip(TONARACK_CLAP_PARAM_SPECS.iter())
        {
            *slot = spec.default_value;
        }

        let prealloc = 2048 * DEFAULT_STEREO_CHANNELS;
        let mut boxed = Box::new(Self {
            raw: clap_plugin {
                desc: &raw const TONARACK_CLAP_DESCRIPTOR.0,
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
            state,
            rx,
            midi_ports: Vec::new(),
            loaded_state: None,
            interleaved_buffer: vec![0.0; prealloc],
            input_interleaved_buffer: vec![0.0; prealloc],
            midi_targets: Vec::with_capacity(32),
            midi_scratch: Vec::with_capacity(64),
            voices: [PluginSynthVoice::default(); MAX_PLUGIN_VOICES],
            patch: PluginSynthPatch::clap_default(),
            param_values,
        });
        let self_ptr = (&raw mut *boxed).cast::<c_void>();
        boxed.raw.plugin_data = self_ptr;
        boxed
    }

    pub(super) fn apply_param_value(&mut self, param_id: u32, value: f64) {
        if let Some(slot) = self.param_values.get_mut(param_id as usize) {
            *slot = value;
        }
        let val = value as f32;
        match param_id {
            0 | 6 => self.patch.gain = val.clamp(0.0, 4.0),
            1 | 5 => {
                self.patch.cutoff_hz = if val <= 1.0 {
                    40.0 + val.clamp(0.0, 1.0) * 16_000.0
                } else {
                    val.clamp(20.0, 20_000.0)
                };
            }
            2 => self.patch.resonance = val.clamp(0.0, 0.95),
            4 => self.patch.attack_sec = val.clamp(0.001, 4.0),
            7 => self.patch.release_sec = val.clamp(0.005, 8.0),
            8 | 3 => self.patch.detune = val.clamp(0.0, 1.0),
            9 => self.patch.drive = val.clamp(0.0, 1.0),
            10 => self.patch.mix = val.clamp(0.0, 1.0),
            _ => {}
        }
    }

    pub(super) fn ingest_input_events(&mut self, in_events_ptr: *const clap_input_events) {
        self.midi_scratch.clear();
        if in_events_ptr.is_null() {
            return;
        }
        // SAFETY: `in_events_ptr` is verified non-null for the active CLAP event block.
        let in_events = unsafe { &*in_events_ptr };
        let (Some(size_fn), Some(get_fn)) = (in_events.size, in_events.get) else {
            return;
        };
        // SAFETY: Querying event count via host-supplied `clap_input_events` table.
        let count = unsafe { size_fn(in_events_ptr) };
        for idx in 0..count {
            // SAFETY: `idx < count` returned by `in_events.size`.
            let hdr_ptr = unsafe { get_fn(in_events_ptr, idx) };
            if hdr_ptr.is_null() {
                continue;
            }
            // SAFETY: `hdr_ptr` is non-null per CLAP `in_events.get`.
            let hdr: clap_event_header = unsafe { *hdr_ptr };
            if hdr.space_id != CLAP_CORE_EVENT_SPACE_ID {
                continue;
            }
            match hdr.type_ {
                CLAP_EVENT_NOTE_ON
                    if (hdr.size as usize) >= core::mem::size_of::<clap_event_note>() =>
                {
                    // SAFETY: Header type and size confirm `clap_event_note`.
                    let ev =
                        unsafe { core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_note>()) };
                    if (0..=127).contains(&ev.key) {
                        let key = ev.key as u8;
                        let ch = if (0..=15).contains(&ev.channel) {
                            ev.channel as u8
                        } else {
                            0
                        };
                        let vel = (ev.velocity as f32).clamp(0.0, 1.0);
                        note_on_polyphonic(&mut self.voices, key, vel);
                        self.midi_scratch.push(TimedMidiEvent {
                            timing: hdr.time,
                            event: MidiEvent::NoteOn {
                                channel: ch,
                                note: key,
                                velocity: vel,
                            },
                        });
                    }
                }
                CLAP_EVENT_NOTE_OFF
                    if (hdr.size as usize) >= core::mem::size_of::<clap_event_note>() =>
                {
                    // SAFETY: Header type and size confirm `clap_event_note`.
                    let ev =
                        unsafe { core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_note>()) };
                    if ev.key < 0 {
                        note_off_all(&mut self.voices);
                    } else if (0..=127).contains(&ev.key) {
                        let key = ev.key as u8;
                        let ch = if (0..=15).contains(&ev.channel) {
                            ev.channel as u8
                        } else {
                            0
                        };
                        note_off_polyphonic(&mut self.voices, key);
                        self.midi_scratch.push(TimedMidiEvent {
                            timing: hdr.time,
                            event: MidiEvent::NoteOff {
                                channel: ch,
                                note: key,
                                velocity: 0.0,
                            },
                        });
                    }
                }
                CLAP_EVENT_MIDI
                    if (hdr.size as usize) >= core::mem::size_of::<clap_event_midi>() =>
                {
                    // SAFETY: Header type and size confirm `clap_event_midi`.
                    let ev =
                        unsafe { core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_midi>()) };
                    let status = ev.data[0] & MIDI_STATUS_MASK;
                    let ch = ev.data[0] & MIDI_CHANNEL_MASK;
                    let note = ev.data[1] & 0x7F;
                    let raw_vel = ev.data[2] & 0x7F;
                    if status == MIDI_STATUS_NOTE_ON && raw_vel > 0 {
                        let vel = f32::from(raw_vel) / 127.0;
                        note_on_polyphonic(&mut self.voices, note, vel);
                        self.midi_scratch.push(TimedMidiEvent {
                            timing: hdr.time,
                            event: MidiEvent::NoteOn {
                                channel: ch,
                                note,
                                velocity: vel,
                            },
                        });
                    } else if status == MIDI_STATUS_NOTE_OFF
                        || (status == MIDI_STATUS_NOTE_ON && raw_vel == 0)
                    {
                        note_off_polyphonic(&mut self.voices, note);
                        self.midi_scratch.push(TimedMidiEvent {
                            timing: hdr.time,
                            event: MidiEvent::NoteOff {
                                channel: ch,
                                note,
                                velocity: 0.0,
                            },
                        });
                    }
                }
                CLAP_EVENT_PARAM_VALUE
                    if (hdr.size as usize) >= core::mem::size_of::<clap_event_param_value>() =>
                {
                    // SAFETY: Header type and size confirm `clap_event_param_value`.
                    let ev = unsafe {
                        core::ptr::read_unaligned(hdr_ptr.cast::<clap_event_param_value>())
                    };
                    self.apply_param_value(ev.param_id, ev.value);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn copy_c_bytes(dst: &mut [c_char], src: &[u8]) {
    dst.fill(0);
    let copy_len = src.len().min(dst.len().saturating_sub(1));
    for (slot, &byte) in dst.iter_mut().take(copy_len).zip(src.iter()) {
        *slot = byte as c_char;
    }
}

fn ensure_buffer_size(buffer: &mut Vec<f32>, needed_size: usize) {
    if buffer.len() < needed_size {
        buffer.resize(needed_size, 0.0);
    }
}

fn input_slice(buffer: &[f32], needed_size: usize) -> Option<&[f32]> {
    if buffer.is_empty() {
        None
    } else {
        Some(&buffer[..needed_size])
    }
}

fn update_transport(state: &mut AudioThreadState, transport: &clap_event_transport) {
    state.transport.playing = (transport.flags & CLAP_TRANSPORT_IS_PLAYING) != 0;
    state.transport.recording = (transport.flags & CLAP_TRANSPORT_IS_RECORDING) != 0;
    state.transport.loop_enabled = (transport.flags & CLAP_TRANSPORT_IS_LOOP_ACTIVE) != 0;
    if (transport.flags & CLAP_TRANSPORT_HAS_TEMPO) != 0 && transport.tempo > 0.0 {
        state.transport.bpm = transport.tempo as f32;
    }
    if (transport.flags & CLAP_TRANSPORT_HAS_BEATS_TIMELINE) != 0 {
        state.transport.position = transport.song_pos_beats as f64 / CLAP_BEATTIME_FACTOR as f64;
    }
}

fn collect_midi_targets(state: &AudioThreadState, targets: &mut Vec<audio_engine::graph::NodeId>) {
    targets.clear();
    for (dense_id, node_opt) in state.nodes.iter().enumerate() {
        if let Some(node) = node_opt
            && node.as_any().is::<MidiInputNode>()
            && dense_id < state.dense_to_id.len()
        {
            targets.push(state.dense_to_id[dense_id]);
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
    // SAFETY: `plugin_data` was allocated via `Box::into_raw` in `factory_create_plugin`.
    let data = unsafe { (*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    if !data.is_null() {
        // SAFETY: Reclaiming uniquely owned `TonaRackClapInstance` allocation on CLAP `destroy`.
        drop(unsafe { Box::from_raw(data) });
    }
}

// SAFETY: CLAP C ABI main-thread callback; validates `plugin` non-null before mutating `TonaRackClapInstance`.
unsafe extern "C" fn plugin_activate(
    plugin: *const clap_plugin,
    sample_rate: f64,
    _: u32,
    max_frames_count: u32,
) -> bool {
    if plugin.is_null() {
        return false;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance` on the main thread.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    if sample_rate.is_finite() && sample_rate > 0.0 {
        let channels = inst.state.hardware_channels.max(DEFAULT_STEREO_CHANNELS);
        inst.state
            .hot_swap_sample_rate_and_channels(sample_rate as f32, channels);
    }
    let prealloc = (max_frames_count as usize)
        .max(2048)
        .saturating_mul(DEFAULT_STEREO_CHANNELS);
    ensure_buffer_size(&mut inst.interleaved_buffer, prealloc);
    ensure_buffer_size(&mut inst.input_interleaved_buffer, prealloc);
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

// SAFETY: CLAP C ABI audio-thread callback; validates `plugin` non-null before resetting active voices.
unsafe extern "C" fn plugin_reset(plugin: *const clap_plugin) {
    if plugin.is_null() {
        return;
    }
    // SAFETY: `plugin_data` points to our valid `TonaRackClapInstance`.
    let inst = unsafe { &mut *(*plugin).plugin_data.cast::<TonaRackClapInstance>() };
    note_off_all(&mut inst.voices);
}

// SAFETY: CLAP C ABI audio-thread callback; validates `plugin`, `process`, and host bus/event pointers per CLAP `process` contract.
unsafe extern "C" fn plugin_process(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    if plugin.is_null() || process.is_null() {
        return CLAP_PROCESS_ERROR;
    }
    // SAFETY: `plugin` and `process` are non-null and uniquely accessed on the audio thread.
    let (inst, proc_ref) = unsafe {
        (
            &mut *(*plugin).plugin_data.cast::<TonaRackClapInstance>(),
            &*process,
        )
    };

    let frames = proc_ref.frames_count as usize;
    inst.ingest_input_events(proc_ref.in_events);

    if !proc_ref.transport.is_null() {
        // SAFETY: `proc_ref.transport` is verified non-null for this process call.
        let transport = unsafe { &*proc_ref.transport };
        update_transport(&mut inst.state, transport);
    }

    collect_midi_targets(&inst.state, &mut inst.midi_targets);
    if !inst.midi_scratch.is_empty() && !inst.midi_targets.is_empty() {
        for &target_id in &inst.midi_targets {
            if let Some((_, existing)) = inst
                .state
                .command_scratch
                .iter_mut()
                .find(|(id, _)| *id == target_id)
            {
                existing.extend_from_slice(&inst.midi_scratch);
            } else {
                inst.state
                    .command_scratch
                    .push((target_id, inst.midi_scratch.clone()));
            }
        }
    }

    let mut input_channels = DEFAULT_STEREO_CHANNELS;
    let mut has_input_audio = false;
    if proc_ref.audio_inputs_count > 0 && !proc_ref.audio_inputs.is_null() && frames > 0 {
        // SAFETY: `audio_inputs_count > 0` and `audio_inputs` is non-null.
        let in_bus = unsafe { &*proc_ref.audio_inputs };
        let ch_count = in_bus.channel_count as usize;
        if ch_count > 0 && !in_bus.data32.is_null() {
            input_channels = ch_count;
            let needed_in = frames * ch_count;
            ensure_buffer_size(&mut inst.input_interleaved_buffer, needed_in);
            for ch in 0..ch_count {
                // SAFETY: `ch < ch_count` on `in_bus.data32`.
                let ch_ptr = unsafe { (*in_bus.data32.add(ch)).cast_const() };
                if ch_ptr.is_null() {
                    for f in 0..frames {
                        inst.input_interleaved_buffer[f * ch_count + ch] = 0.0;
                    }
                } else {
                    for f in 0..frames {
                        // SAFETY: Host guarantees `frames` readable `f32` samples per input channel.
                        inst.input_interleaved_buffer[f * ch_count + ch] =
                            unsafe { *ch_ptr.add(f) };
                    }
                }
            }
            has_input_audio = true;
        }
    }

    let out_channels = if proc_ref.audio_outputs_count > 0 && !proc_ref.audio_outputs.is_null() {
        // SAFETY: `audio_outputs_count > 0` and `audio_outputs` is non-null.
        let main_out = unsafe { &*proc_ref.audio_outputs };
        (main_out.channel_count as usize).max(1)
    } else {
        input_channels.max(DEFAULT_STEREO_CHANNELS)
    };

    let needed_out = frames * out_channels;
    ensure_buffer_size(&mut inst.interleaved_buffer, needed_out);
    inst.state.hardware_channels = out_channels;
    let in_opt = if has_input_audio && input_channels == out_channels {
        input_slice(&inst.input_interleaved_buffer, needed_out)
    } else {
        None
    };

    if needed_out > 0 {
        inst.state
            .process(&mut inst.interleaved_buffer[..needed_out], in_opt, &inst.rx);
        let sr = inst.state.sample_rate as f32;
        render_voices_if_silent(
            &mut inst.voices,
            &inst.patch,
            &mut inst.interleaved_buffer[..needed_out],
            frames,
            out_channels,
            sr,
        );
    }

    if proc_ref.audio_outputs_count > 0 && !proc_ref.audio_outputs.is_null() && frames > 0 {
        for bus_idx in 0..(proc_ref.audio_outputs_count as usize) {
            // SAFETY: `bus_idx < audio_outputs_count` on non-null `audio_outputs`.
            let out_bus = unsafe { &mut *proc_ref.audio_outputs.add(bus_idx) };
            let bus_ch = out_bus.channel_count as usize;
            if out_bus.data32.is_null() || bus_ch == 0 {
                continue;
            }
            for ch in 0..bus_ch {
                // SAFETY: `ch < bus_ch` on `out_bus.data32`.
                let dst_ptr = unsafe { *out_bus.data32.add(ch) };
                if dst_ptr.is_null() {
                    continue;
                }
                if bus_idx == 0 && ch < out_channels {
                    for f in 0..frames {
                        // SAFETY: Host guarantees `frames` writable `f32` samples per output channel.
                        unsafe { *dst_ptr.add(f) = inst.interleaved_buffer[f * out_channels + ch] };
                    }
                } else {
                    // SAFETY: Zeroing auxiliary output channel buffer of length `frames`.
                    let aux_slice = unsafe { core::slice::from_raw_parts_mut(dst_ptr, frames) };
                    aux_slice.fill(0.0);
                }
            }
        }
    }

    CLAP_PROCESS_CONTINUE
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
        &raw const TONARACK_CLAP_DESCRIPTOR.0
    } else {
        core::ptr::null()
    }
}

// SAFETY: CLAP C ABI factory callback; validates `plugin_id` non-null and NUL-terminated before allocating `TonaRackClapInstance`.
unsafe extern "C" fn factory_create_plugin(
    _: *const clap_plugin_factory,
    _: *const clap_host,
    plugin_id: *const c_char,
) -> *const clap_plugin {
    if plugin_id.is_null() {
        return core::ptr::null();
    }
    // SAFETY: `plugin_id` is verified non-null and NUL-terminated per CLAP factory ABI.
    let requested = unsafe { CStr::from_ptr(plugin_id) };
    if requested != TONARACK_CLAP_ID {
        return core::ptr::null();
    }
    let leaked = Box::into_raw(TonaRackClapInstance::new_boxed());
    // SAFETY: `leaked` is freshly allocated and lives until `plugin_destroy` reclaims it.
    unsafe { &raw const (*leaked).raw }
}

static TONARACK_CLAP_FACTORY: clap_plugin_factory = clap_plugin_factory {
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
        (&raw const TONARACK_CLAP_FACTORY).cast::<c_void>()
    } else {
        core::ptr::null()
    }
}

/// Exported CLAP plugin entry table (`clap_entry`).
// SAFETY: Exported CLAP C ABI symbol required by CLAP hosts; unique in this cdylib.
#[unsafe(no_mangle)]
pub static clap_entry: ClapEntryExport = ClapEntryExport(clap_plugin_entry {
    clap_version: CLAP_VERSION,
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
});
