//! VST3 `IEventList` COM input and output event lists backed by pre-allocated vectors.

use audio_engine::modules::plugin_host_common::{MIDI_OUT_RING_CAPACITY, ShmMidiEvent};
use vst3::Steinberg::{
    TUID,
    Vst::{
        Event, Event_::EventTypes_, Event__type0, IEventList, NoteOffEvent, NoteOnEvent,
        PolyPressureEvent,
    },
    tresult,
};

const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MIDI_STATUS_POLY_PRESSURE: u8 = 0xA0;
const MIDI_STATUS_CONTROL_CHANGE: u8 = 0xB0;

#[repr(C)]
pub struct IEventListVtbl {
    pub query_interface: unsafe extern "system" fn(
        *mut IEventListRaw,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> tresult,
    pub add_ref: unsafe extern "system" fn(*mut IEventListRaw) -> u32,
    pub release: unsafe extern "system" fn(*mut IEventListRaw) -> u32,
    pub get_event_count: unsafe extern "system" fn(*mut IEventListRaw) -> i32,
    pub get_event: unsafe extern "system" fn(*mut IEventListRaw, i32, *mut Event) -> tresult,
    pub add_event: unsafe extern "system" fn(*mut IEventListRaw, *mut Event) -> tresult,
}

impl std::fmt::Debug for IEventListVtbl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IEventListVtbl").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IEventListRaw {
    pub vtbl: *const IEventListVtbl,
    pub events: *const Event,
    pub event_count: i32,
    /// Optional pre-allocated destination vector when acting as `output_events`.
    pub out_midi: *mut Vec<ShmMidiEvent>,
}

impl IEventListRaw {
    /// Returns a typed COM `*mut IEventList` pointer backed by this layout-compatible object.
    #[must_use]
    pub const fn as_vst_ptr(&mut self) -> *mut IEventList {
        (&raw mut *self).cast::<IEventList>()
    }
}

impl std::fmt::Debug for IEventListRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IEventListRaw")
            .field("event_count", &self.event_count)
            .finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM vtable callback — `this` and `obj` are valid per COM contract.
unsafe extern "system" fn event_list_query_interface(
    this: *mut IEventListRaw,
    _iid: *const TUID,
    obj: *mut *mut std::ffi::c_void,
) -> tresult {
    if obj.is_null() {
        return 1;
    }
    // SAFETY: `obj` verified non-null.
    unsafe { *obj = this.cast() };
    0
}

// SAFETY: VST3 COM vtable callback — host-owned event list uses no-op refcount.
const unsafe extern "system" fn event_list_add_ref(_this: *mut IEventListRaw) -> u32 {
    1
}

// SAFETY: VST3 COM vtable callback — host-owned event list uses no-op refcount.
const unsafe extern "system" fn event_list_release(_this: *mut IEventListRaw) -> u32 {
    1
}

// SAFETY: VST3 COM vtable callback — `this` verified non-null.
unsafe extern "system" fn event_list_get_event_count(this: *mut IEventListRaw) -> i32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` checked non-null.
    unsafe { (*this).event_count }
}

// SAFETY: VST3 COM vtable callback — validates pointers and index bounds.
unsafe extern "system" fn event_list_get_event(
    this: *mut IEventListRaw,
    index: i32,
    event: *mut Event,
) -> tresult {
    if this.is_null() || event.is_null() {
        return 1;
    }
    // SAFETY: Pointers checked non-null and index bounds verified.
    unsafe {
        if index >= 0 && index < (*this).event_count && !(*this).events.is_null() {
            *event = *(*this).events.add(index as usize);
            0
        } else {
            1
        }
    }
}

// SAFETY: VST3 COM vtable callback — captures plugin-emitted VST3 events into pre-allocated `out_midi`.
unsafe extern "system" fn event_list_add_event(
    this: *mut IEventListRaw,
    event: *mut Event,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || event.is_null() {
            return 1;
        }
        // SAFETY: `this` checked non-null.
        let out_ptr = unsafe { (*this).out_midi };
        if out_ptr.is_null() {
            return 1;
        }
        // SAFETY: `out_ptr` points to our uniquely borrowed pre-allocated `Vec<ShmMidiEvent>`.
        let out_vec = unsafe { &mut *out_ptr };
        if out_vec.len() >= out_vec.capacity().min(MIDI_OUT_RING_CAPACITY) {
            return 1;
        }
        // SAFETY: `event` checked non-null; reading discriminant before union arm access.
        let ev = unsafe { *event };
        let offset = ev.sampleOffset.max(0) as u32;
        let port = ev.busIndex.max(0) as u8;
        let converted = if ev.r#type == EventTypes_::kNoteOnEvent as u16 {
            // SAFETY: `ev.type` matches `noteOn` union variant.
            let n = unsafe { ev.__field0.noteOn };
            Some(ShmMidiEvent {
                sample_offset: offset,
                status: MIDI_STATUS_NOTE_ON | ((n.channel.max(0) as u8) & 0x0F),
                data1: (n.pitch.max(0) as u8) & 0x7F,
                data2: (n.velocity.clamp(0.0, 1.0) * 127.0) as u8,
                port,
                note_id: n.noteId,
                expression_value: 0.0,
            })
        } else if ev.r#type == EventTypes_::kNoteOffEvent as u16 {
            // SAFETY: `ev.type` matches `noteOff` union variant.
            let n = unsafe { ev.__field0.noteOff };
            Some(ShmMidiEvent {
                sample_offset: offset,
                status: MIDI_STATUS_NOTE_OFF | ((n.channel.max(0) as u8) & 0x0F),
                data1: (n.pitch.max(0) as u8) & 0x7F,
                data2: (n.velocity.clamp(0.0, 1.0) * 127.0) as u8,
                port,
                note_id: n.noteId,
                expression_value: 0.0,
            })
        } else if ev.r#type == EventTypes_::kPolyPressureEvent as u16 {
            // SAFETY: `ev.type` matches `polyPressure` union variant.
            let p = unsafe { ev.__field0.polyPressure };
            Some(ShmMidiEvent {
                sample_offset: offset,
                status: MIDI_STATUS_POLY_PRESSURE | ((p.channel.max(0) as u8) & 0x0F),
                data1: (p.pitch.max(0) as u8) & 0x7F,
                data2: (p.pressure.clamp(0.0, 1.0) * 127.0) as u8,
                port,
                note_id: p.noteId,
                expression_value: 0.0,
            })
        } else if ev.r#type == EventTypes_::kLegacyMIDICCOutEvent as u16 {
            // SAFETY: `ev.type` matches `midiCCOut` union variant.
            let cc = unsafe { ev.__field0.midiCCOut };
            Some(ShmMidiEvent {
                sample_offset: offset,
                status: MIDI_STATUS_CONTROL_CHANGE | ((cc.channel.max(0) as u8) & 0x0F),
                data1: cc.controlNumber & 0x7F,
                data2: (cc.value.max(0) as u8) & 0x7F,
                port,
                note_id: -1,
                expression_value: 0.0,
            })
        } else {
            None
        };
        if let Some(midi_ev) = converted {
            out_vec.push(midi_ev);
        }
        0
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in event_list_add_event");
            1
        }
    }
}

pub static EVENT_LIST_VTBL: IEventListVtbl = IEventListVtbl {
    query_interface: event_list_query_interface,
    add_ref: event_list_add_ref,
    release: event_list_release,
    get_event_count: event_list_get_event_count,
    get_event: event_list_get_event,
    add_event: event_list_add_event,
};

/// Builds a VST3 `Event` for a MIDI Note On.
#[must_use]
pub fn make_note_on_event(timing: u32, channel: u8, note: u8, velocity: f32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: timing as i32,
        ppqPosition: 0.0,
        flags: 0,
        r#type: EventTypes_::kNoteOnEvent as u16,
        __field0: Event__type0 {
            noteOn: NoteOnEvent {
                channel: i16::from(channel),
                pitch: i16::from(note),
                tuning: 0.0,
                velocity,
                length: 0,
                noteId: -1,
            },
        },
    }
}

/// Builds a VST3 `Event` for a MIDI Note Off.
#[must_use]
pub fn make_note_off_event(timing: u32, channel: u8, note: u8, velocity: f32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: timing as i32,
        ppqPosition: 0.0,
        flags: 0,
        r#type: EventTypes_::kNoteOffEvent as u16,
        __field0: Event__type0 {
            noteOff: NoteOffEvent {
                channel: i16::from(channel),
                pitch: i16::from(note),
                velocity,
                noteId: -1,
                tuning: 0.0,
            },
        },
    }
}

/// Builds a VST3 `Event` for a MIDI Poly Pressure event.
#[must_use]
pub fn make_poly_pressure_event(timing: u32, channel: u8, note: u8, pressure: f32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: timing as i32,
        ppqPosition: 0.0,
        flags: 0,
        r#type: EventTypes_::kPolyPressureEvent as u16,
        __field0: Event__type0 {
            polyPressure: PolyPressureEvent {
                channel: i16::from(channel),
                pitch: i16::from(note),
                pressure,
                noteId: -1,
            },
        },
    }
}
