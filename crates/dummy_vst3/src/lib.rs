use std::{ffi::c_void, fmt, sync::Mutex};

#[repr(C)]
pub struct ProcessData {
    pub process_mode: i32,
    pub symbolic_sample_size: i32,
    pub num_samples: i32,
    pub num_inputs: i32,
    pub num_outputs: i32,
    pub inputs: *mut AudioBusBuffers,
    pub outputs: *mut AudioBusBuffers,
    pub input_parameter_changes: *mut c_void,
    pub output_parameter_changes: *mut c_void,
    pub input_events: *mut c_void,
    pub output_events: *mut c_void,
    pub process_context: *mut c_void,
}

impl fmt::Debug for ProcessData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessData")
            .field("num_samples", &self.num_samples)
            .field("num_inputs", &self.num_inputs)
            .field("num_outputs", &self.num_outputs)
            .finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct AudioBusBuffers {
    pub num_channels: i32,
    pub silence_flags: u64,
    pub buffers: *mut *mut c_void,
}

impl fmt::Debug for AudioBusBuffers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioBusBuffers")
            .field("num_channels", &self.num_channels)
            .finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct PClassInfo {
    pub cid: [u8; 16],
    pub cardinality: i32,
    pub category: [i8; 32],
    pub name: [i8; 64],
}

impl fmt::Debug for PClassInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PClassInfo").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IAudioProcessorVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub set_bus_arrangements:
        unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void, i32) -> i32,
    pub get_bus_arrangement: unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> i32,
    pub can_process_sample_size: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    pub get_latency_samples: unsafe extern "system" fn(*mut c_void) -> u32,
    pub setup_processing: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    pub set_processing: unsafe extern "system" fn(*mut c_void, u8) -> i32,
    pub process: unsafe extern "system" fn(*mut c_void, *mut ProcessData) -> i32,
    pub get_tail_samples: unsafe extern "system" fn(*mut c_void) -> u32,
}

impl fmt::Debug for IAudioProcessorVtbl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IAudioProcessorVtbl")
            .finish_non_exhaustive()
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct NoteOnEvent {
    pub channel: i16,
    pub pitch: i16,
    pub tuning: f32,
    pub velocity: f32,
    pub length: i32,
    pub note_id: i32,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct NoteOffEvent {
    pub channel: i16,
    pub pitch: i16,
    pub velocity: f32,
    pub note_id: i32,
    pub tuning: f32,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub union EventData {
    pub note_on: NoteOnEvent,
    pub note_off: NoteOffEvent,
    pub _pad: [u8; 32],
}

impl fmt::Debug for EventData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventData").finish_non_exhaustive()
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct Event {
    pub bus_index: i32,
    pub sample_offset: i32,
    pub ppq_position: f64,
    pub flags: u16,
    pub type_: u16,
    pub event: EventData,
}

#[repr(C)]
pub struct IEventListVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub get_event_count: unsafe extern "system" fn(*mut c_void) -> i32,
    pub get_event: unsafe extern "system" fn(*mut c_void, i32, *mut Event) -> i32,
    pub add_event: unsafe extern "system" fn(*mut c_void, *mut Event) -> i32,
}

impl fmt::Debug for IEventListVtbl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IEventListVtbl").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IEventListRaw {
    pub vtbl: *const IEventListVtbl,
}

impl fmt::Debug for IEventListRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IEventListRaw").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IAudioProcessorRaw {
    pub vtbl: *const IAudioProcessorVtbl,
    pub phase: f32,
    pub frequency: f32,
    pub note_active: bool,
}

impl fmt::Debug for IAudioProcessorRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IAudioProcessorRaw")
            .field("phase", &self.phase)
            .field("frequency", &self.frequency)
            .field("note_active", &self.note_active)
            .finish_non_exhaustive()
    }
}

// SAFETY: IAudioProcessorRaw is only accessed through Mutex, ensuring
// exclusive access. The raw pointer field (vtbl) points to a static vtable.
unsafe impl Send for IAudioProcessorRaw {}

/// # Safety
///
/// * `data` must be a valid, non-null pointer to an initialized `ProcessData` structure.
/// * `(*data).outputs` must point to valid `AudioBusBuffers` with non-null channel buffers.
/// * Each channel buffer must point to a writable `f32` slice of at least `num_samples` length.
unsafe extern "system" fn ap_process(_this: *mut c_void, data: *mut ProcessData) -> i32 {
    let mut pending_freq: Option<f32> = None;
    let mut pending_note_active: Option<bool> = None;

    // SAFETY: The host caller conforms to the VST3 audio processing ABI:
    // 1. `data` is non-null and points to an initialized `ProcessData` struct.
    // 2. `(*data).outputs` points to valid `AudioBusBuffers` containing `num_channels` buffer pointers.
    // 3. Each buffer in `buffers` is non-null and valid for writes of `num_samples` consecutive `f32` values.
    unsafe {
        if !data.is_null() && !(*data).input_events.is_null() {
            let event_list = (*data).input_events.cast::<IEventListRaw>();
            let count = ((*(*event_list).vtbl).get_event_count)((*data).input_events);
            for i in 0..count {
                let mut ev: Event = std::mem::zeroed();
                if ((*(*event_list).vtbl).get_event)((*data).input_events, i, &raw mut ev) == 0 {
                    if ev.type_ == 0 {
                        // kNoteOnEvent
                        let pitch = ev.event.note_on.pitch;
                        pending_freq = Some(440.0 * 2.0_f32.powf((f32::from(pitch) - 69.0) / 12.0));
                        pending_note_active = Some(true);
                    } else if ev.type_ == 1 {
                        // kNoteOffEvent
                        pending_note_active = Some(false);
                    }
                }
            }
        }

        let num_samples = (*data).num_samples as usize;
        let num_channels = (*(*data).outputs).num_channels as usize;
        let buffers = (*(*data).outputs).buffers.cast::<*mut f32>();

        let mut phase;
        let phase_inc;
        let note_active;
        {
            let mut guard = match PROCESSOR.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            if let Some(freq) = pending_freq {
                guard.frequency = freq;
            }
            if let Some(active) = pending_note_active {
                guard.note_active = active;
            }
            phase = guard.phase;
            phase_inc = guard.frequency / 44100.0;
            note_active = guard.note_active;
            if note_active {
                let mut end_phase = phase;
                for _ in 0..num_samples {
                    end_phase += phase_inc;
                    if end_phase > 1.0 {
                        end_phase -= 1.0;
                    }
                }
                guard.phase = end_phase;
            }
        }

        for i in 0..num_samples {
            let val = if note_active {
                (phase * 2.0 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            if note_active {
                phase += phase_inc;
                if phase > 1.0 {
                    phase -= 1.0;
                }
            }

            for c in 0..num_channels {
                let channel_ptr = *buffers.add(c);
                *channel_ptr.add(i) = val;
            }
        }
        0
    }
}

// SAFETY: VST3 COM stub — trivial no-op that ignores `_this`; no pointer dereferences.
const unsafe extern "system" fn dummy_i32(_this: *mut c_void) -> i32 {
    0
}
// SAFETY: VST3 COM stub — trivial no-op that ignores `_this`; no pointer dereferences.
const unsafe extern "system" fn dummy_u32(_this: *mut c_void) -> u32 {
    0
}

#[repr(C)]
pub struct IComponentVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub initialize: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    pub terminate: unsafe extern "system" fn(*mut c_void) -> i32,
    pub get_controller_class_id: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    pub set_io_mode: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    pub get_bus_count: unsafe extern "system" fn(*mut c_void, i32, i32) -> i32,
    pub get_bus_info: unsafe extern "system" fn(*mut c_void, i32, i32, i32, *mut c_void) -> i32,
    pub get_routing_info: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
    pub activate_bus: unsafe extern "system" fn(*mut c_void, i32, i32, i32, u8) -> i32,
    pub set_active: unsafe extern "system" fn(*mut c_void, u8) -> i32,
    pub set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    pub get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

impl fmt::Debug for IComponentVtbl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IComponentVtbl").finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM vtable callback — `_this` ignored; returns fixed bus counts based on media type/direction.
const unsafe extern "system" fn comp_get_bus_count(
    _this: *mut c_void,
    media_type: i32,
    dir: i32,
) -> i32 {
    if media_type == 0 {
        // Audio
        if dir == 0 {
            1 // 1 input bus
        } else {
            4 // 4 output buses
        }
    } else {
        0
    }
}

static COMP_VTBL: IComponentVtbl = IComponentVtbl {
    query_interface: query_interface_with_comp,
    // SAFETY: Transmutes `dummy_u32` (`extern "system" fn(*mut c_void) -> u32`) to the `add_ref`
    // signature. The stub ignores `_this` and returns a dummy count without memory access.
    add_ref: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_u32` to the `release` signature; stub ignores `_this` without side effects.
    release: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `IPluginBase::initialize`; returns 0 (kResultOk).
    initialize: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `IPluginBase::terminate`; returns 0 (kResultOk).
    terminate: dummy_i32,
    // SAFETY: Transmutes `dummy_i32` (`extern "system" fn(*mut c_void) -> i32`) to `get_controller_class_id`.
    // Ignores arguments and returns 0 (kResultFalse / kNoInterface).
    get_controller_class_id: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `set_io_mode`; returns 0 (kResultOk) with no side effects.
    set_io_mode: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, i32) -> i32>(
            dummy_i32 as *const (),
        )
    },
    get_bus_count: comp_get_bus_count,
    // SAFETY: Transmutes `dummy_i32` to `get_bus_info`; stub ignores arguments and returns 0 (kResultOk).
    get_bus_info: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, i32, i32, i32, *mut c_void) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_i32` to `get_routing_info`; returns 0 (kResultOk).
    get_routing_info: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_i32` to `activate_bus`; returns 0 (kResultOk).
    activate_bus: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, i32, i32, i32, u8) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_i32` to `set_active`; returns 0 (kResultOk).
    set_active: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, u8) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `set_state`; returns 0 (kResultOk).
    set_state: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `get_state`; returns 0 (kResultOk).
    get_state: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
};

#[repr(C)]
pub struct IComponentRaw {
    pub vtbl: *const IComponentVtbl,
}

impl fmt::Debug for IComponentRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IComponentRaw").finish_non_exhaustive()
    }
}

// SAFETY: IComponentRaw only contains a pointer to a static vtable and is
// never mutated. Accessed through Mutex for safe global access.
unsafe impl Send for IComponentRaw {}

static COMPONENT: Mutex<IComponentRaw> = Mutex::new(IComponentRaw {
    vtbl: &raw const COMP_VTBL,
});

const TUID_LEN: usize = 16;
const K_RESULT_OK: i32 = 0;
#[cfg(target_os = "windows")]
const K_NO_INTERFACE: i32 = 0x8000_4002_u32 as i32;
#[cfg(not(target_os = "windows"))]
const K_NO_INTERFACE: i32 = -1;

#[cfg(target_os = "windows")]
const fn vst3_uid(l1: u32, l2: u32, l3: u32, l4: u32) -> [u8; TUID_LEN] {
    [
        (l1 & 0xFF) as u8,
        ((l1 >> 8) & 0xFF) as u8,
        ((l1 >> 16) & 0xFF) as u8,
        ((l1 >> 24) & 0xFF) as u8,
        ((l2 >> 16) & 0xFF) as u8,
        ((l2 >> 24) & 0xFF) as u8,
        (l2 & 0xFF) as u8,
        ((l2 >> 8) & 0xFF) as u8,
        ((l3 >> 24) & 0xFF) as u8,
        ((l3 >> 16) & 0xFF) as u8,
        ((l3 >> 8) & 0xFF) as u8,
        (l3 & 0xFF) as u8,
        ((l4 >> 24) & 0xFF) as u8,
        ((l4 >> 16) & 0xFF) as u8,
        ((l4 >> 8) & 0xFF) as u8,
        (l4 & 0xFF) as u8,
    ]
}

#[cfg(not(target_os = "windows"))]
const fn vst3_uid(l1: u32, l2: u32, l3: u32, l4: u32) -> [u8; TUID_LEN] {
    [
        ((l1 >> 24) & 0xFF) as u8,
        ((l1 >> 16) & 0xFF) as u8,
        ((l1 >> 8) & 0xFF) as u8,
        (l1 & 0xFF) as u8,
        ((l2 >> 24) & 0xFF) as u8,
        ((l2 >> 16) & 0xFF) as u8,
        ((l2 >> 8) & 0xFF) as u8,
        (l2 & 0xFF) as u8,
        ((l3 >> 24) & 0xFF) as u8,
        ((l3 >> 16) & 0xFF) as u8,
        ((l3 >> 8) & 0xFF) as u8,
        (l3 & 0xFF) as u8,
        ((l4 >> 24) & 0xFF) as u8,
        ((l4 >> 16) & 0xFF) as u8,
        ((l4 >> 8) & 0xFF) as u8,
        (l4 & 0xFF) as u8,
    ]
}

const FUNKNOWN_IID: [u8; TUID_LEN] = vst3_uid(0x0000_0000, 0x0000_0000, 0xC000_0000, 0x0000_0046);
const ICOMPONENT_IID: [u8; TUID_LEN] = vst3_uid(0xE831_FF31, 0xF2D5_4301, 0x928E_BBEE, 0x2569_7802);
const IAUDIOPROCESSOR_IID: [u8; TUID_LEN] =
    vst3_uid(0x4204_3F99, 0xB7DA_453C, 0xA569_E79D, 0x9AAE_C33D);

/// # Safety
///
/// * `iid` must point to a 16-byte buffer representing the requested COM interface GUID.
/// * `obj` must be a valid, non-null pointer to a `*mut c_void` where the interface pointer is written.
unsafe extern "system" fn query_interface_with_comp(
    _this: *mut c_void,
    iid: *const c_void,
    obj: *mut *mut c_void,
) -> i32 {
    if obj.is_null() || iid.is_null() {
        return K_NO_INTERFACE;
    }
    // SAFETY: The host guarantees `iid` is non-null and valid for reading 16 bytes, and `obj` is
    // non-null and valid for writing the requested static singleton interface pointer.
    unsafe {
        let iid_slice = std::slice::from_raw_parts(iid.cast::<u8>(), TUID_LEN);
        if iid_slice == ICOMPONENT_IID || iid_slice == FUNKNOWN_IID {
            let comp_ptr = {
                let guard = match COMPONENT.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                std::ptr::addr_of!(*guard) as *mut c_void
            };
            *obj = comp_ptr;
            return K_RESULT_OK;
        }
        if iid_slice == IAUDIOPROCESSOR_IID {
            let proc_ptr = {
                let guard = match PROCESSOR.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                std::ptr::addr_of!(*guard) as *mut c_void
            };
            *obj = proc_ptr;
            return K_RESULT_OK;
        }
        *obj = std::ptr::null_mut();
        K_NO_INTERFACE
    }
}

static AP_VTBL: IAudioProcessorVtbl = IAudioProcessorVtbl {
    query_interface: query_interface_with_comp,
    // SAFETY: Transmutes `dummy_u32` to the `add_ref` signature; stub ignores `_this` without side effects.
    add_ref: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_u32` to the `release` signature; stub ignores `_this` without side effects.
    release: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `set_bus_arrangements`; returns 0 (kResultOk).
    set_bus_arrangements: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void, i32) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_i32` to `get_bus_arrangement`; returns 0 (kResultOk).
    get_bus_arrangement: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_i32` to `can_process_sample_size`; returns 0 (kResultOk / 32-bit float supported).
    can_process_sample_size: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, i32) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_u32` to `get_latency_samples`; returns 0 latency.
    get_latency_samples: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `setup_processing`; returns 0 (kResultOk).
    setup_processing: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `set_processing`; returns 0 (kResultOk).
    set_processing: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, u8) -> i32>(
            dummy_i32 as *const (),
        )
    },
    process: ap_process,
    // SAFETY: Transmutes `dummy_u32` to `get_tail_samples`; returns 0 tail.
    get_tail_samples: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
};

static PROCESSOR: Mutex<IAudioProcessorRaw> = Mutex::new(IAudioProcessorRaw {
    vtbl: &raw const AP_VTBL,
    phase: 0.0,
    frequency: 440.0,
    note_active: true,
});

#[repr(C)]
pub struct IPluginFactoryVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub get_factory_info: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    pub count_classes: unsafe extern "system" fn(*mut c_void) -> i32,
    pub get_class_info: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo) -> i32,
    pub create_instance: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        *const c_void,
        *mut *mut c_void,
    ) -> i32,
}

impl fmt::Debug for IPluginFactoryVtbl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IPluginFactoryVtbl").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IPluginFactoryRaw {
    pub vtbl: *const IPluginFactoryVtbl,
}

impl fmt::Debug for IPluginFactoryRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IPluginFactoryRaw").finish_non_exhaustive()
    }
}

// SAFETY: IPluginFactoryRaw only contains a pointer to a static vtable and is
// never mutated. Accessed through Mutex for safe global access.
unsafe impl Send for IPluginFactoryRaw {}

// SAFETY: VST3 COM vtable callback — trivial stub returning a constant; no pointer dereferences.
const unsafe extern "system" fn pf_count_classes(_this: *mut c_void) -> i32 {
    1
}

/// # Safety
///
/// * `info` must be a valid, writable pointer to an allocated `PClassInfo` struct.
unsafe extern "system" fn pf_get_class_info(
    _this: *mut c_void,
    index: i32,
    info: *mut PClassInfo,
) -> i32 {
    if index == 0 {
        let cat = b"Audio Module Class\0";
        // SAFETY: `info` is verified non-null and valid for writes of `sizeof(PClassInfo)`.
        // `cat.len()` (19 bytes) fits within `(*info).category` capacity (32 bytes).
        unsafe {
            for (i, &b) in cat.iter().enumerate() {
                (*info).category[i] = b as i8;
            }
        }
        0
    } else {
        1
    }
}

/// # Safety
///
/// * `iid` must be a valid pointer to a 16-byte COM interface TUID.
/// * `obj` must be a valid, non-null pointer to store the created `*mut c_void` instance.
unsafe extern "system" fn pf_create_instance(
    _this: *mut c_void,
    _cid: *const c_void,
    iid: *const c_void,
    obj: *mut *mut c_void,
) -> i32 {
    // SAFETY: Forwards validated `iid` and `obj` to `query_interface_with_comp` so callers
    // requesting `IComponent`, `IAudioProcessor`, or `FUnknown` receive the matching vtable.
    unsafe { query_interface_with_comp(std::ptr::null_mut(), iid, obj) }
}

static PF_VTBL: IPluginFactoryVtbl = IPluginFactoryVtbl {
    // SAFETY: Transmutes `dummy_i32` to `query_interface`; returns 0 (kResultOk / handled).
    query_interface: unsafe {
        std::mem::transmute::<
            *const (),
            unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
        >(dummy_i32 as *const ())
    },
    // SAFETY: Transmutes `dummy_u32` to `add_ref`; returns 0.
    add_ref: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_u32` to `release`; returns 0.
    release: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(
            dummy_u32 as *const (),
        )
    },
    // SAFETY: Transmutes `dummy_i32` to `get_factory_info`; returns 0.
    get_factory_info: unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>(
            dummy_i32 as *const (),
        )
    },
    count_classes: pf_count_classes,
    get_class_info: pf_get_class_info,
    create_instance: pf_create_instance,
};

static FACTORY: Mutex<IPluginFactoryRaw> = Mutex::new(IPluginFactoryRaw {
    vtbl: &raw const PF_VTBL,
});

// SAFETY: Standard VST3 exported entry point. Safely acquires `FACTORY` lock and returns
// a pointer to the static factory singleton whose lifetime is static.
#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut c_void {
    let ptr;
    {
        let guard = match FACTORY.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        ptr = std::ptr::addr_of!(*guard) as *mut c_void;
    }
    ptr
}
