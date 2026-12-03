//! Pre-allocated, zero-RT-allocation macOS `CoreAudio` `AudioUnit` (`AU`) backend
//! and cross-platform buffer-list / timestamp helpers.

#[cfg(not(target_os = "macos"))]
use audio_engine::modules::plugin_host_common::{
    PluginControlStatus, PluginParamDescriptor, PluginShmDaemonView,
};
#[cfg(test)]
use audio_engine::{modules::shm::ShmHeader, shm::ShmRingBuffer};
#[cfg(test)]
use tonband_daemon_common::SHM_HEADER_SIZE;

/// Apple `CoreAudio` `kAudioUnitProperty_ClassInfo` selector (`AudioUnitProperties.h`, value `0`).
#[cfg(any(target_os = "macos", test))]
pub const K_AUDIO_UNIT_PROPERTY_CLASS_INFO: u32 = 0;

/// Computes the number of 8-byte-aligned `u64` words needed to back a variable-length
/// `AudioBufferList` for `channels` non-interleaved buffers.
#[cfg(any(target_os = "macos", test))]
#[must_use]
pub const fn audio_buffer_list_u64_words(
    abl_struct_bytes: usize,
    audio_buffer_bytes: usize,
    channels: usize,
) -> usize {
    let extra_buffers = channels.saturating_sub(1);
    let total_bytes =
        abl_struct_bytes.saturating_add(extra_buffers.saturating_mul(audio_buffer_bytes));
    total_bytes.div_ceil(std::mem::size_of::<u64>())
}

/// Advances the running `AudioTimeStamp::mSampleTime` counter by `frames` and returns the
/// block-start sample timestamp passed to `AudioUnitRender`.
#[must_use]
pub const fn take_and_advance_sample_time(sample_time: &mut f64, frames: usize) -> f64 {
    let current = *sample_time;
    *sample_time = current + (frames as f64);
    current
}

/// Returns a shared `&ShmHeader` reference for atomic updates without creating an
/// exclusive `&mut ShmHeader` over concurrently mapped shared memory.
///
/// # Safety
///
/// `mmap` must contain an initialized `#[repr(C)]` `ShmHeader` in its leading
/// `SHM_HEADER_SIZE` bytes, accessed only via atomic operations across processes.
#[cfg(test)]
pub unsafe fn shared_shm_header(mmap: &ShmRingBuffer) -> &ShmHeader {
    assert!(
        mmap.len() >= SHM_HEADER_SIZE,
        "SHM mapping smaller than ShmHeader"
    );
    let ptr = mmap.as_ptr();
    assert!(
        ptr.align_offset(std::mem::align_of::<ShmHeader>()) == 0,
        "SHM pointer not aligned for ShmHeader"
    );
    let header_ptr: *const ShmHeader = ptr.cast::<()>().cast::<ShmHeader>();
    // SAFETY: Alignment and minimum size are verified above; `ShmHeader` consists solely of
    // `AtomicUsize` fields supporting concurrent shared interior mutability without `&mut` UB.
    unsafe { &*header_ptr }
}

/// Parses an AU component triple `<type>:<subtype>:<manufacturer>` into `(u32, u32, u32)`.
///
/// Each field accepts either an unsigned decimal integer or a 4-character Apple `FourCC` code.
///
/// # Errors
///
/// Returns an error string if the specification does not contain three valid fields.
pub fn parse_component_spec(spec: &str) -> Result<(u32, u32, u32), String> {
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() != 3 {
        return Err(format!(
            "expected '<type>:<subtype>:<manufacturer>' AU component spec, got '{spec}'"
        ));
    }
    let parse_code = |raw: &str| -> Result<u32, String> {
        match raw.parse::<u32>() {
            Ok(val) => Ok(val),
            Err(parse_err) => {
                let bytes = raw.as_bytes();
                if bytes.len() == 4 {
                    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                } else {
                    Err(format!(
                        "invalid AU FourCC/u32 component code '{raw}': {parse_err}"
                    ))
                }
            }
        }
    };
    Ok((
        parse_code(parts[0])?,
        parse_code(parts[1])?,
        parse_code(parts[2])?,
    ))
}

#[cfg(target_os = "macos")]
mod macos_imp {
    use core::ffi::c_void;
    use std::sync::atomic::Ordering;

    use audio_engine::modules::plugin_host_common::{
        MAX_PLANAR_CHANNELS, MAX_PLANAR_FRAMES, MIDI_IN_RING_CAPACITY, PARAM_IN_RING_CAPACITY,
        PluginControlStatus, PluginParamDescriptor, PluginShmDaemonView, ShmMidiEvent,
        ShmParamEvent,
    };
    use tonband_daemon_common::F32_BYTES;

    use super::{
        K_AUDIO_UNIT_PROPERTY_CLASS_INFO, audio_buffer_list_u64_words, parse_component_spec,
        take_and_advance_sample_time,
    };

    const K_AUDIO_TIME_STAMP_SAMPLE_TIME_VALID: u32 = 1;
    const K_AUDIO_UNIT_PROPERTY_PARAMETER_LIST: u32 = 3;
    const K_AUDIO_UNIT_PROPERTY_LATENCY: u32 = 12;
    const K_AUDIO_UNIT_PROPERTY_TAIL_TIME: u32 = 20;
    const MAX_AU_PARAMETERS: usize = 4096;
    const K_CF_PROPERTY_LIST_BINARY_FORMAT_1_0: isize = 200;
    const K_CF_PROPERTY_LIST_IMMUTABLE: isize = 0;

    type CFTypeRef = *const c_void;
    type CFPropertyListRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFErrorRef = *mut c_void;
    type CFIndex = isize;

    #[link(name = "CoreFoundation", kind = "framework")]
    // SAFETY: Apple CoreFoundation C ABI declarations match macOS SDK signatures verbatim.
    unsafe extern "C" {
        fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
        fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
        fn CFDataGetLength(data: CFDataRef) -> CFIndex;
        fn CFPropertyListCreateWithData(
            allocator: CFTypeRef,
            data: CFDataRef,
            options: CFIndex,
            format: *mut CFIndex,
            error: *mut CFErrorRef,
        ) -> CFPropertyListRef;
        fn CFPropertyListCreateData(
            allocator: CFTypeRef,
            property_list: CFPropertyListRef,
            format: CFIndex,
            options: u64,
            error: *mut CFErrorRef,
        ) -> CFDataRef;
        fn CFRelease(cf: CFTypeRef);
    }

    #[derive(Debug)]
    struct AuPlanarInputState {
        planar: Vec<Vec<f32>>,
        channels: usize,
        frames: usize,
    }

    extern "C" fn au_input_callback(
        in_ref_con: *mut c_void,
        _io_action_flags: *mut coreaudio_sys::AudioUnitRenderActionFlags,
        _in_time_stamp: *const coreaudio_sys::AudioTimeStamp,
        _in_bus_number: coreaudio_sys::UInt32,
        in_number_frames: coreaudio_sys::UInt32,
        io_data: *mut coreaudio_sys::AudioBufferList,
    ) -> coreaudio_sys::OSStatus {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if in_ref_con.is_null() || io_data.is_null() {
                return 1;
            }
            // SAFETY: `in_ref_con` is our live `AuPlanarInputState` and `io_data` is supplied by CoreAudio.
            let (input_state, num_buffers, buffers_base) = unsafe {
                let state = &*in_ref_con.cast_const().cast::<AuPlanarInputState>();
                let num_buffers = (*io_data).mNumberBuffers as usize;
                let buffers_base = std::ptr::addr_of_mut!((*io_data).mBuffers)
                    .cast::<coreaudio_sys::AudioBuffer>();
                (state, num_buffers, buffers_base)
            };
            let req_frames = (in_number_frames as usize).min(input_state.frames);
            for ch in 0..num_buffers {
                // SAFETY: `ch < num_buffers` inside CoreAudio's `AudioBufferList`.
                let buffer = unsafe { &mut *buffers_base.add(ch) };
                if buffer.mData.is_null() {
                    continue;
                }
                let cap_samples = (buffer.mDataByteSize as usize) / F32_BYTES;
                let copy_len = req_frames.min(cap_samples);
                // SAFETY: `buffer.mData` is non-null, aligned to `f32`, and sized for `cap_samples`.
                let dst =
                    unsafe { std::slice::from_raw_parts_mut(buffer.mData.cast::<f32>(), copy_len) };
                if ch < input_state.channels && ch < input_state.planar.len() {
                    dst.copy_from_slice(&input_state.planar[ch][..copy_len]);
                } else {
                    dst.fill(0.0);
                }
            }
            0
        }))
        .unwrap_or(1)
    }

    pub struct AuBackend {
        au: coreaudio_sys::AudioUnit,
        input_state: Box<AuPlanarInputState>,
        abl_words: Vec<u64>,
        out_planar: Vec<Vec<f32>>,
        sample_time: f64,
        sample_rate: f64,
        param_scratch: Vec<ShmParamEvent>,
        midi_scratch: Vec<ShmMidiEvent>,
    }

    // SAFETY: Serialized behind a `Mutex` in `binary_ipc.rs`; `AudioUnit` and `input_state` outlive callbacks.
    unsafe impl Send for AuBackend {}

    impl std::fmt::Debug for AuBackend {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("AuBackend")
                .field("sample_rate", &self.sample_rate)
                .field("sample_time", &self.sample_time)
                .finish_non_exhaustive()
        }
    }

    impl Drop for AuBackend {
        fn drop(&mut self) {
            // SAFETY: Uninitializing and disposing our owned `AudioUnit` prior to dropping `input_state`.
            unsafe {
                let u_rc = coreaudio_sys::AudioUnitUninitialize(self.au);
                let d_rc = coreaudio_sys::AudioComponentInstanceDispose(self.au);
                if u_rc != 0 || d_rc != 0 {
                    eprintln!("tonband-au-host: teardown status uninit={u_rc} dispose={d_rc}");
                }
            }
        }
    }

    impl AuBackend {
        pub fn open(spec: &str, sample_rate: f64) -> Result<Self, String> {
            let (ctype, csub, cman) = parse_component_spec(spec)?;
            let desc = coreaudio_sys::AudioComponentDescription {
                componentType: ctype,
                componentSubType: csub,
                componentManufacturer: cman,
                componentFlags: 0,
                componentFlagsMask: 0,
            };
            // SAFETY: Finding matching CoreAudio AudioComponent.
            let component = unsafe {
                coreaudio_sys::AudioComponentFindNext(std::ptr::null_mut(), &raw const desc)
            };
            if component.is_null() {
                return Err(format!("CoreAudio component not found for '{spec}'"));
            }
            let mut au: coreaudio_sys::AudioUnit = std::ptr::null_mut();
            // SAFETY: Instantiating verified non-null `AudioComponent`.
            let inst_rc =
                unsafe { coreaudio_sys::AudioComponentInstanceNew(component, &raw mut au) };
            if inst_rc != 0 || au.is_null() {
                return Err(format!("AudioComponentInstanceNew failed: {inst_rc}"));
            }

            let mut input_state = Box::new(AuPlanarInputState {
                planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
                channels: 2,
                frames: 0,
            });
            let callback_struct = coreaudio_sys::AURenderCallbackStruct {
                inputProc: Some(au_input_callback),
                inputProcRefCon: (&raw mut *input_state).cast::<c_void>(),
            };
            // SAFETY: Registering render input callback on valid `au` with stable boxed `input_state`.
            let cb_rc = unsafe {
                coreaudio_sys::AudioUnitSetProperty(
                    au,
                    coreaudio_sys::kAudioUnitProperty_SetRenderCallback,
                    coreaudio_sys::kAudioUnitScope_Input,
                    0,
                    (&raw const callback_struct).cast::<c_void>(),
                    std::mem::size_of::<coreaudio_sys::AURenderCallbackStruct>() as u32,
                )
            };
            if cb_rc != 0 {
                // SAFETY: Disposing `au` on setup error.
                unsafe {
                    coreaudio_sys::AudioComponentInstanceDispose(au);
                }
                return Err(format!("SetRenderCallback failed: {cb_rc}"));
            }
            // SAFETY: Initializing `AudioUnit`.
            let init_rc = unsafe { coreaudio_sys::AudioUnitInitialize(au) };
            if init_rc != 0 {
                // SAFETY: Disposing `au` on initialize failure.
                unsafe {
                    coreaudio_sys::AudioComponentInstanceDispose(au);
                }
                return Err(format!("AudioUnitInitialize failed: {init_rc}"));
            }

            let abl_words = vec![
                0_u64;
                audio_buffer_list_u64_words(
                    std::mem::size_of::<coreaudio_sys::AudioBufferList>(),
                    std::mem::size_of::<coreaudio_sys::AudioBuffer>(),
                    MAX_PLANAR_CHANNELS,
                )
            ];
            Ok(Self {
                au,
                input_state,
                abl_words,
                out_planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
                sample_time: 0.0,
                sample_rate: if sample_rate.is_finite() && sample_rate > 0.0 {
                    sample_rate
                } else {
                    48_000.0
                },
                param_scratch: Vec::with_capacity(PARAM_IN_RING_CAPACITY),
                midi_scratch: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
            })
        }

        #[must_use]
        pub fn latency_samples(&self) -> u32 {
            let mut latency_sec: f64 = 0.0;
            let mut size = std::mem::size_of::<f64>() as u32;
            // SAFETY: Reading `kAudioUnitProperty_Latency` from valid `self.au`.
            let rc = unsafe {
                coreaudio_sys::AudioUnitGetProperty(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_LATENCY,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    (&raw mut latency_sec).cast::<c_void>(),
                    &raw mut size,
                )
            };
            if rc == 0 && latency_sec.is_finite() && latency_sec > 0.0 {
                (latency_sec * self.sample_rate).round() as u32
            } else {
                0
            }
        }

        #[must_use]
        pub fn tail_samples(&self) -> u32 {
            let mut tail_sec: f64 = 0.0;
            let mut size = std::mem::size_of::<f64>() as u32;
            // SAFETY: Reading `kAudioUnitProperty_TailTime` from valid `self.au`.
            let rc = unsafe {
                coreaudio_sys::AudioUnitGetProperty(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_TAIL_TIME,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    (&raw mut tail_sec).cast::<c_void>(),
                    &raw mut size,
                )
            };
            if rc == 0 && tail_sec.is_finite() && tail_sec > 0.0 {
                (tail_sec * self.sample_rate).round() as u32
            } else {
                0
            }
        }

        #[must_use]
        pub fn query_params(&self) -> Vec<PluginParamDescriptor> {
            let mut byte_size: u32 = 0;
            let mut writable: coreaudio_sys::Boolean = 0;
            // SAFETY: Querying global `kAudioUnitProperty_ParameterList` byte size on valid `self.au`.
            let info_rc = unsafe {
                coreaudio_sys::AudioUnitGetPropertyInfo(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_PARAMETER_LIST,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    &raw mut byte_size,
                    &raw mut writable,
                )
            };
            let id_size = std::mem::size_of::<coreaudio_sys::AudioUnitParameterID>();
            let count = (byte_size as usize / id_size).min(MAX_AU_PARAMETERS);
            if info_rc != 0 || count == 0 {
                return Vec::new();
            }
            let mut param_ids: Vec<coreaudio_sys::AudioUnitParameterID> = vec![0; count];
            let mut fetch_bytes = (count * id_size) as u32;
            // SAFETY: Reading `count` `AudioUnitParameterID`s into pre-allocated `param_ids`.
            let get_rc = unsafe {
                coreaudio_sys::AudioUnitGetProperty(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_PARAMETER_LIST,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    param_ids.as_mut_ptr().cast::<c_void>(),
                    &raw mut fetch_bytes,
                )
            };
            if get_rc != 0 {
                return Vec::new();
            }
            let actual = (fetch_bytes as usize / id_size).min(param_ids.len());
            param_ids
                .into_iter()
                .take(actual)
                .map(|pid| {
                    let mut cur: coreaudio_sys::AudioUnitParameterValue = 0.0;
                    // SAFETY: Reading current value for reported parameter ID `pid`.
                    let val_rc = unsafe {
                        coreaudio_sys::AudioUnitGetParameter(
                            self.au,
                            pid,
                            coreaudio_sys::kAudioUnitScope_Global,
                            0,
                            &raw mut cur,
                        )
                    };
                    let default_val = if val_rc == 0 && cur.is_finite() {
                        f64::from(cur)
                    } else {
                        0.0
                    };
                    let min_val = default_val.min(0.0);
                    let max_val = default_val.max(1.0);
                    PluginParamDescriptor::new(
                        pid,
                        format!("param_{pid}"),
                        min_val,
                        max_val,
                        default_val,
                    )
                })
                .collect()
        }

        pub fn save_state(&self) -> Result<Vec<u8>, PluginControlStatus> {
            let mut plist_ref: CFPropertyListRef = std::ptr::null();
            let mut prop_size = std::mem::size_of::<CFPropertyListRef>() as u32;
            // SAFETY: Querying `kAudioUnitProperty_ClassInfo` on valid `self.au`.
            let status = unsafe {
                coreaudio_sys::AudioUnitGetProperty(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_CLASS_INFO,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    (&raw mut plist_ref).cast::<c_void>(),
                    &raw mut prop_size,
                )
            };
            if status != 0 || plist_ref.is_null() {
                return Err(PluginControlStatus::Err);
            }
            let mut error_ref: CFErrorRef = std::ptr::null_mut();
            // SAFETY: Serializing `plist_ref` to binary `CFDataRef`.
            let binary_data = unsafe {
                CFPropertyListCreateData(
                    std::ptr::null(),
                    plist_ref,
                    K_CF_PROPERTY_LIST_BINARY_FORMAT_1_0,
                    0,
                    &raw mut error_ref,
                )
            };
            // SAFETY: Releasing owned `plist_ref`.
            unsafe { CFRelease(plist_ref) };
            if binary_data.is_null() {
                return Err(PluginControlStatus::Err);
            }
            // SAFETY: Reading bytes from valid `binary_data` before releasing.
            unsafe {
                let len = CFDataGetLength(binary_data);
                let ptr = CFDataGetBytePtr(binary_data);
                let res = if len > 0 && !ptr.is_null() {
                    Ok(std::slice::from_raw_parts(ptr, len as usize).to_vec())
                } else {
                    Err(PluginControlStatus::Err)
                };
                CFRelease(binary_data);
                res
            }
        }

        #[must_use]
        pub fn load_state(&self, data: &[u8]) -> PluginControlStatus {
            let Ok(cf_len) = isize::try_from(data.len()) else {
                return PluginControlStatus::Err;
            };
            // SAFETY: Creating `CFDataRef` copying `data`.
            let data_ref = unsafe { CFDataCreate(std::ptr::null(), data.as_ptr(), cf_len) };
            if data_ref.is_null() {
                return PluginControlStatus::Err;
            }
            let mut error_ref: CFErrorRef = std::ptr::null_mut();
            let mut format_out: CFIndex = 0;
            // SAFETY: Deserializing immutable `CFPropertyListRef`.
            let plist_ref = unsafe {
                CFPropertyListCreateWithData(
                    std::ptr::null(),
                    data_ref,
                    K_CF_PROPERTY_LIST_IMMUTABLE,
                    &raw mut format_out,
                    &raw mut error_ref,
                )
            };
            // SAFETY: Releasing owned `data_ref`.
            unsafe { CFRelease(data_ref) };
            if plist_ref.is_null() {
                return PluginControlStatus::Err;
            }
            // SAFETY: Applying `kAudioUnitProperty_ClassInfo` and releasing `plist_ref`.
            let status = unsafe {
                let rc = coreaudio_sys::AudioUnitSetProperty(
                    self.au,
                    K_AUDIO_UNIT_PROPERTY_CLASS_INFO,
                    coreaudio_sys::kAudioUnitScope_Global,
                    0,
                    (&raw const plist_ref).cast::<c_void>(),
                    std::mem::size_of::<CFPropertyListRef>() as u32,
                );
                CFRelease(plist_ref);
                rc
            };
            if status == 0 {
                PluginControlStatus::Ok
            } else {
                PluginControlStatus::Err
            }
        }

        pub fn process_shm_block(&mut self, view: &mut PluginShmDaemonView<'_>) {
            let header = view.header();
            let frames = (header.block_size.load(Ordering::Acquire) as usize)
                .min(view.layout().max_frames)
                .min(MAX_PLANAR_FRAMES);
            let num_in =
                (header.num_in_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
            let num_out =
                (header.num_out_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
            let sr = f64::from(header.sample_rate());
            if sr.is_finite() && sr > 0.0 {
                self.sample_rate = sr;
            }
            if frames == 0 {
                return;
            }

            self.param_scratch.clear();
            let mut param_rx = view.param_in_consumer();
            while let Some(ev) = param_rx.try_pop() {
                if self.param_scratch.len() < self.param_scratch.capacity() {
                    self.param_scratch.push(ev);
                }
            }
            for &ev in &self.param_scratch {
                // SAFETY: Applying parameter change on valid `AudioUnit`.
                unsafe {
                    let rc = coreaudio_sys::AudioUnitSetParameter(
                        self.au,
                        ev.param_id,
                        coreaudio_sys::kAudioUnitScope_Global,
                        0,
                        ev.value as f32,
                        ev.sample_offset,
                    );
                    if rc != 0 {
                        eprintln!(
                            "tonband-au-host: AudioUnitSetParameter({}) returned {rc}",
                            ev.param_id
                        );
                    }
                }
            }

            self.midi_scratch.clear();
            let mut midi_rx = view.midi_in_consumer();
            while let Some(ev) = midi_rx.try_pop() {
                if self.midi_scratch.len() < self.midi_scratch.capacity() {
                    self.midi_scratch.push(ev);
                }
            }
            for &ev in &self.midi_scratch {
                // SAFETY: Forwarding MIDI message to valid `AudioUnit` (`MusicDeviceMIDIEvent`).
                unsafe {
                    let rc = coreaudio_sys::MusicDeviceMIDIEvent(
                        self.au,
                        u32::from(ev.status),
                        u32::from(ev.data1),
                        u32::from(ev.data2),
                        ev.sample_offset,
                    );
                    if rc != 0 {
                        eprintln!("tonband-au-host: MusicDeviceMIDIEvent returned {rc}");
                    }
                }
            }

            self.input_state.channels = num_in;
            self.input_state.frames = frames;
            for (ch, plane) in self.input_state.planar.iter_mut().enumerate().take(num_in) {
                if let Some(src) = view.audio_in_channel(ch, frames) {
                    plane[..frames].copy_from_slice(src);
                } else {
                    plane[..frames].fill(0.0);
                }
            }
            for plane in self.out_planar.iter_mut().take(num_out) {
                plane[..frames].fill(0.0);
            }

            let block_sample_time = take_and_advance_sample_time(&mut self.sample_time, frames);
            let mut render_flags: coreaudio_sys::AudioUnitRenderActionFlags = 0;
            let time_stamp = coreaudio_sys::AudioTimeStamp {
                mSampleTime: block_sample_time,
                mHostTime: 0,
                mRateScalar: 0.0,
                mWordClockTime: 0,
                // SAFETY: `SMPTETime` is POD C struct.
                mSMPTETime: unsafe { std::mem::zeroed() },
                mFlags: K_AUDIO_TIME_STAMP_SAMPLE_TIME_VALID,
                mReserved: 0,
            };

            let needed_words = audio_buffer_list_u64_words(
                std::mem::size_of::<coreaudio_sys::AudioBufferList>(),
                std::mem::size_of::<coreaudio_sys::AudioBuffer>(),
                num_out,
            );
            self.abl_words[..needed_words].fill(0);
            let abl_ptr = self
                .abl_words
                .as_mut_ptr()
                .cast::<coreaudio_sys::AudioBufferList>();

            // SAFETY: `abl_ptr` is 8-byte aligned and sized for `num_out <= MAX_PLANAR_CHANNELS`.
            let render_rc = unsafe {
                (*abl_ptr).mNumberBuffers = num_out as u32;
                let m_buffers_ptr = std::ptr::addr_of_mut!((*abl_ptr).mBuffers)
                    .cast::<coreaudio_sys::AudioBuffer>();
                for (ch, ch_buf) in self.out_planar.iter_mut().take(num_out).enumerate() {
                    *m_buffers_ptr.add(ch) = coreaudio_sys::AudioBuffer {
                        mNumberChannels: 1,
                        mDataByteSize: (frames * F32_BYTES) as u32,
                        mData: ch_buf.as_mut_ptr().cast::<c_void>(),
                    };
                }
                coreaudio_sys::AudioUnitRender(
                    self.au,
                    &raw mut render_flags,
                    &raw const time_stamp,
                    0,
                    frames as u32,
                    abl_ptr,
                )
            };

            if render_rc == 0 {
                for (ch, plane) in self.out_planar.iter().enumerate().take(num_out) {
                    if let Some(dst) = view.audio_out_channel_mut(ch, frames) {
                        dst.copy_from_slice(&plane[..frames]);
                    }
                }
            } else {
                for ch in 0..num_out {
                    if let Some(dst) = view.audio_out_channel_mut(ch, frames) {
                        dst.fill(0.0);
                    }
                }
            }

            let lat = self.latency_samples();
            let tail = self.tail_samples();
            let hdr = view.header();
            hdr.latency_samples.store(lat, Ordering::Release);
            hdr.tail_samples.store(tail, Ordering::Release);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod non_macos_imp {
    use std::sync::atomic::Ordering;

    use super::{
        PluginControlStatus, PluginParamDescriptor, PluginShmDaemonView, parse_component_spec,
        take_and_advance_sample_time,
    };

    #[derive(Debug)]
    pub struct AuBackend {
        sample_time: f64,
        latency_samples: u32,
        tail_samples: u32,
        params: Vec<PluginParamDescriptor>,
        cached_state: Vec<u8>,
    }

    impl AuBackend {
        /// `AudioUnit` loading requires macOS `CoreAudio`.
        ///
        /// # Errors
        ///
        /// Always validates `spec` and returns an explanatory platform error on non-macOS hosts.
        pub fn open(spec: &str, _sample_rate: f64) -> Result<Self, String> {
            let parsed = parse_component_spec(spec);
            match parsed {
                Ok((ctype, csub, cman)) => Err(format!(
                    "CoreAudio AudioUnit ({ctype:#010x}:{csub:#010x}:{cman:#010x}) requires macOS"
                )),
                Err(err) => Err(format!(
                    "CoreAudio AudioUnit '{spec}' unavailable on non-macOS host ({err})"
                )),
            }
        }

        #[must_use]
        pub const fn latency_samples(&self) -> u32 {
            self.latency_samples
        }

        #[must_use]
        pub const fn tail_samples(&self) -> u32 {
            self.tail_samples
        }

        #[must_use]
        pub fn query_params(&self) -> Vec<PluginParamDescriptor> {
            self.params.clone()
        }

        pub fn save_state(&self) -> Result<Vec<u8>, PluginControlStatus> {
            if self.cached_state.is_empty() {
                Err(PluginControlStatus::Unsupported)
            } else {
                Ok(self.cached_state.clone())
            }
        }

        #[must_use]
        pub fn load_state(&mut self, data: &[u8]) -> PluginControlStatus {
            self.cached_state.clear();
            self.cached_state.extend_from_slice(data);
            PluginControlStatus::Ok
        }

        pub fn process_shm_block(&mut self, view: &mut PluginShmDaemonView<'_>) {
            let frames = (view.header().block_size.load(Ordering::Acquire) as usize)
                .min(view.layout().max_frames);
            let num_out = (view.header().num_out_channels.load(Ordering::Acquire) as usize)
                .min(view.layout().max_channels);
            let _block_time = take_and_advance_sample_time(&mut self.sample_time, frames);
            for ch in 0..num_out {
                if let Some(dst) = view.audio_out_channel_mut(ch, frames) {
                    dst.fill(0.0);
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos_imp::AuBackend;
#[cfg(not(target_os = "macos"))]
pub use non_macos_imp::AuBackend;
