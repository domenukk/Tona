//! Pre-allocated CLAP input/output event queues and state stream C-ABI callbacks.

use std::{ffi::c_void, io::Cursor};

use audio_engine::modules::plugin_host_common::{
    MAX_MOD_SLOTS, MIDI_IN_RING_CAPACITY, MIDI_OUT_RING_CAPACITY, PARAM_ECHO_FLAG_GESTURE_BEGIN,
    PARAM_ECHO_FLAG_GESTURE_END, PARAM_ECHO_RING_CAPACITY, PARAM_IN_RING_CAPACITY,
    SHM_MIDI_STATUS_NOTE_EXPRESSION, ShmMidiEvent, ShmParamEcho,
};
use clap_sys::{
    events::{
        CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_EXPRESSION, CLAP_EVENT_NOTE_OFF,
        CLAP_EVENT_NOTE_ON, CLAP_EVENT_PARAM_GESTURE_BEGIN, CLAP_EVENT_PARAM_GESTURE_END,
        CLAP_EVENT_PARAM_VALUE, clap_event_header, clap_event_midi, clap_event_note,
        clap_event_note_expression, clap_event_param_gesture, clap_event_param_value,
        clap_input_events, clap_output_events,
    },
    stream::{clap_istream, clap_ostream},
};

const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MAX_MOD_EVENTS_CAP: usize = MAX_MOD_SLOTS * 512;

/// Pre-allocated input event queue storage passed to CLAP `process()`.
#[derive(Debug)]
pub struct ClapInEvents {
    pub note_events: Vec<clap_event_note>,
    pub note_expr_events: Vec<clap_event_note_expression>,
    pub midi_events: Vec<clap_event_midi>,
    pub param_value_events: Vec<clap_event_param_value>,
    pub headers: Vec<*const clap_event_header>,
}

// SAFETY: `headers` is populated only during `process_shm_block` with pointers into `self`'s own
// buffers and cleared before the struct moves across threads; `ClapInEvents` is exclusively owned.
unsafe impl Send for ClapInEvents {}

impl ClapInEvents {
    #[must_use]
    pub fn with_preallocated_capacity() -> Self {
        Self {
            note_events: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
            note_expr_events: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
            midi_events: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
            param_value_events: Vec::with_capacity(PARAM_IN_RING_CAPACITY + MAX_MOD_EVENTS_CAP),
            headers: Vec::with_capacity(
                MIDI_IN_RING_CAPACITY * 2 + PARAM_IN_RING_CAPACITY + MAX_MOD_EVENTS_CAP,
            ),
        }
    }

    pub fn clear(&mut self) {
        self.note_events.clear();
        self.note_expr_events.clear();
        self.midi_events.clear();
        self.param_value_events.clear();
        self.headers.clear();
    }

    pub fn rebuild_sorted_headers(&mut self) {
        self.headers.clear();
        for ev in &self.note_events {
            self.headers.push(&raw const ev.header);
        }
        for ev in &self.note_expr_events {
            self.headers.push(&raw const ev.header);
        }
        for ev in &self.midi_events {
            self.headers.push(&raw const ev.header);
        }
        for ev in &self.param_value_events {
            self.headers.push(&raw const ev.header);
        }
        // SAFETY: Every pointer in `self.headers` targets an element inside `self`'s stable vectors.
        self.headers.sort_by_key(|h| unsafe { (**h).time });
    }
}

/// Pre-allocated output event capture storage populated by CLAP `out_events.try_push`.
#[derive(Debug)]
pub struct ClapOutEvents {
    pub param_echoes: Vec<ShmParamEcho>,
    pub midi_out: Vec<ShmMidiEvent>,
}

impl ClapOutEvents {
    #[must_use]
    pub fn with_preallocated_capacity() -> Self {
        Self {
            param_echoes: Vec::with_capacity(PARAM_ECHO_RING_CAPACITY),
            midi_out: Vec::with_capacity(MIDI_OUT_RING_CAPACITY),
        }
    }

    pub fn clear(&mut self) {
        self.param_echoes.clear();
        self.midi_out.clear();
    }
}

// SAFETY: Implements CLAP C ABI `clap_input_events.size` over valid `ClapInEvents` context.
pub unsafe extern "C" fn clap_in_events_size(list: *const clap_input_events) -> u32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if list.is_null() {
            return 0;
        }
        // SAFETY: `list` is non-null per CLAP ABI.
        let ctx = unsafe { (*list).ctx };
        if ctx.is_null() {
            return 0;
        }
        // SAFETY: `ctx` points to a valid `ClapInEvents` alive for the `process()` call.
        let storage = unsafe { &*ctx.cast::<ClapInEvents>() };
        storage.headers.len() as u32
    })) {
        Ok(count) => count,
        Err(_panic_payload) => {
            eprintln!("tonband-clap-host: panic caught in clap_in_events_size");
            0
        }
    }
}

// SAFETY: Implements CLAP C ABI `clap_input_events.get` over valid `ClapInEvents` context.
pub unsafe extern "C" fn clap_in_events_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if list.is_null() {
            return std::ptr::null();
        }
        // SAFETY: `list` is non-null per CLAP ABI.
        let ctx = unsafe { (*list).ctx };
        if ctx.is_null() {
            return std::ptr::null();
        }
        // SAFETY: `ctx` points to a valid `ClapInEvents` alive for the `process()` call.
        let storage = unsafe { &*ctx.cast::<ClapInEvents>() };
        storage
            .headers
            .get(index as usize)
            .copied()
            .unwrap_or(std::ptr::null())
    })) {
        Ok(ptr) => ptr,
        Err(_panic_payload) => {
            eprintln!("tonband-clap-host: panic caught in clap_in_events_get");
            std::ptr::null()
        }
    }
}

// SAFETY: Implements CLAP C ABI `clap_output_events.try_push`, writing into pre-allocated `ClapOutEvents`.
pub unsafe extern "C" fn clap_out_events_try_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if list.is_null() || event.is_null() {
            return false;
        }
        // SAFETY: `list` and `event` are verified non-null per CLAP ABI.
        let (ctx, hdr) = unsafe { ((*list).ctx, *event) };
        if ctx.is_null() || hdr.space_id != CLAP_CORE_EVENT_SPACE_ID {
            return true;
        }
        // SAFETY: `ctx` points to our uniquely borrowed `ClapOutEvents` for the current `process()`.
        let out = unsafe { &mut *ctx.cast::<ClapOutEvents>() };
        match hdr.type_ {
            CLAP_EVENT_PARAM_VALUE
                if (hdr.size as usize) >= std::mem::size_of::<clap_event_param_value>() =>
            {
                // SAFETY: `hdr.type_` and `hdr.size` confirm `clap_event_param_value`; `read_unaligned` avoids alignment UB.
                let ev =
                    unsafe { std::ptr::read_unaligned(event.cast::<clap_event_param_value>()) };
                if out.param_echoes.len() < out.param_echoes.capacity() {
                    out.param_echoes.push(ShmParamEcho {
                        param_id: ev.param_id,
                        flags: 0,
                        value: ev.value,
                    });
                }
            }
            CLAP_EVENT_PARAM_GESTURE_BEGIN | CLAP_EVENT_PARAM_GESTURE_END
                if (hdr.size as usize) >= std::mem::size_of::<clap_event_param_gesture>() =>
            {
                // SAFETY: `hdr.type_` and `hdr.size` confirm `clap_event_param_gesture`; `read_unaligned` avoids alignment UB.
                let ev =
                    unsafe { std::ptr::read_unaligned(event.cast::<clap_event_param_gesture>()) };
                let flags = if hdr.type_ == CLAP_EVENT_PARAM_GESTURE_BEGIN {
                    PARAM_ECHO_FLAG_GESTURE_BEGIN
                } else {
                    PARAM_ECHO_FLAG_GESTURE_END
                };
                if out.param_echoes.len() < out.param_echoes.capacity() {
                    out.param_echoes.push(ShmParamEcho {
                        param_id: ev.param_id,
                        flags,
                        value: 0.0,
                    });
                }
            }
            CLAP_EVENT_NOTE_ON | CLAP_EVENT_NOTE_OFF
                if (hdr.size as usize) >= std::mem::size_of::<clap_event_note>() =>
            {
                // SAFETY: `hdr.type_` and `hdr.size` confirm `clap_event_note`; `read_unaligned` avoids alignment UB.
                let ev = unsafe { std::ptr::read_unaligned(event.cast::<clap_event_note>()) };
                let ch = (ev.channel.max(0) as u8) & 0x0F;
                let status = if hdr.type_ == CLAP_EVENT_NOTE_ON {
                    MIDI_STATUS_NOTE_ON | ch
                } else {
                    MIDI_STATUS_NOTE_OFF | ch
                };
                let vel = (ev.velocity.clamp(0.0, 1.0) * 127.0) as u8;
                if out.midi_out.len() < out.midi_out.capacity() {
                    out.midi_out.push(ShmMidiEvent {
                        sample_offset: hdr.time,
                        status,
                        data1: (ev.key.max(0) as u8) & 0x7F,
                        data2: vel,
                        port: ev.port_index.max(0) as u8,
                        note_id: ev.note_id,
                        expression_value: 0.0,
                    });
                }
            }
            CLAP_EVENT_MIDI if (hdr.size as usize) >= std::mem::size_of::<clap_event_midi>() => {
                // SAFETY: `hdr.type_` and `hdr.size` confirm `clap_event_midi`; `read_unaligned` avoids alignment UB.
                let ev = unsafe { std::ptr::read_unaligned(event.cast::<clap_event_midi>()) };
                if out.midi_out.len() < out.midi_out.capacity() {
                    out.midi_out.push(ShmMidiEvent {
                        sample_offset: hdr.time,
                        status: ev.data[0],
                        data1: ev.data[1],
                        data2: ev.data[2],
                        port: ev.port_index as u8,
                        note_id: -1,
                        expression_value: 0.0,
                    });
                }
            }
            CLAP_EVENT_NOTE_EXPRESSION
                if (hdr.size as usize) >= std::mem::size_of::<clap_event_note_expression>() =>
            {
                // SAFETY: `hdr.type_` and `hdr.size` confirm `clap_event_note_expression`; `read_unaligned` avoids alignment UB.
                let ev =
                    unsafe { std::ptr::read_unaligned(event.cast::<clap_event_note_expression>()) };
                if out.midi_out.len() < out.midi_out.capacity() {
                    out.midi_out.push(ShmMidiEvent {
                        sample_offset: hdr.time,
                        status: SHM_MIDI_STATUS_NOTE_EXPRESSION,
                        data1: (ev.channel.max(0) as u8) & 0x0F,
                        data2: (ev.key.max(0) as u8) & 0x7F,
                        port: ev.port_index.max(0) as u8,
                        note_id: ev.expression_id,
                        expression_value: ev.value as f32,
                    });
                }
            }
            _ => {}
        }
        true
    })) {
        Ok(accepted) => accepted,
        Err(_panic_payload) => {
            eprintln!("tonband-clap-host: panic caught in clap_out_events_try_push");
            false
        }
    }
}

pub extern "C" fn state_read_fn(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if stream.is_null() || buffer.is_null() {
            return -1;
        }
        // SAFETY: `stream.ctx` is a valid `&mut Cursor<&[u8]>` and `buffer` holds `size` bytes.
        let (cursor, slice) = unsafe {
            let cursor = &mut *(*stream).ctx.cast::<Cursor<&[u8]>>();
            let slice = std::slice::from_raw_parts_mut(buffer.cast::<u8>(), size as usize);
            (cursor, slice)
        };
        match std::io::Read::read(cursor, slice) {
            Ok(n) => n as i64,
            Err(err) => {
                eprintln!("tonband-clap-host: state_read_fn error: {err}");
                -1
            }
        }
    })) {
        Ok(bytes) => bytes,
        Err(_panic_payload) => {
            eprintln!("tonband-clap-host: panic caught in state_read_fn");
            -1
        }
    }
}

pub extern "C" fn state_write_fn(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if stream.is_null() || buffer.is_null() {
            return -1;
        }
        // SAFETY: `stream.ctx` is a valid `&mut Vec<u8>` and `buffer` holds `size` readable bytes.
        let (vec_out, slice) = unsafe {
            let vec_out = &mut *(*stream).ctx.cast::<Vec<u8>>();
            let slice = std::slice::from_raw_parts(buffer.cast::<u8>(), size as usize);
            (vec_out, slice)
        };
        vec_out.extend_from_slice(slice);
        slice.len() as i64
    })) {
        Ok(bytes) => bytes,
        Err(_panic_payload) => {
            eprintln!("tonband-clap-host: panic caught in state_write_fn");
            -1
        }
    }
}
