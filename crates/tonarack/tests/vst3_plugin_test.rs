//! Integration tests for `TonaRack`'s first-party permissive VST3 COM exporter (`vst3 = "0.3"`).
#![cfg(feature = "vst3-export")]

use std::{ffi::c_void, sync::Mutex};

use tonarack::vst3_plugin::{
    GetPluginFactory, MAIN_INPUT_CHANNELS, MAIN_OUTPUT_CHANNELS, PARAM_COUNT, PluginBufferConfig,
    PluginNoteEvent, TonaRackParamId, TonaRackVst3Plugin, VST3_CLASS_ID, VST3_NAME, VST3_VENDOR,
    vst3_i32, vst3_u16, vst3_u32,
};
use vst3::{
    Class, ComPtr, ComWrapper,
    Steinberg::{
        IBStream, IBStreamTrait, IPluginBaseTrait, IPluginFactory, IPluginFactory2Trait,
        IPluginFactory3, IPluginFactory3Trait, IPluginFactoryTrait, PClassInfo, PClassInfo2,
        PClassInfoW, PFactoryInfo, ViewRect,
        Vst::{
            AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, Event, Event_, Event__type0,
            IAudioProcessor, IAudioProcessorTrait, IComponent, IComponent_iid, IComponentTrait,
            IEditController, IEditControllerTrait, IEventList, IEventListTrait, MediaTypes_,
            NoteOnEvent, ParameterInfo, ProcessData, ProcessModes_, ProcessSetup,
            SymbolicSampleSizes_,
        },
        int32, int64, kResultOk, tresult,
    },
};

struct MemoryStream {
    data: Mutex<(Vec<u8>, usize)>,
}

impl MemoryStream {
    const fn new() -> Self {
        Self {
            data: Mutex::new((Vec::new(), 0)),
        }
    }

    fn rewind(&self) {
        self.data.lock().expect("lock stream").1 = 0;
    }
}

impl Class for MemoryStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemoryStream {
    // SAFETY: Test VST3 `IBStream` COM mock; caller provides valid `buffer` and optional `num_bytes_read`.
    unsafe fn read(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_bytes_read: *mut int32,
    ) -> tresult {
        let mut guard = self.data.lock().expect("lock stream");
        let pos = guard.1;
        let avail = guard.0.len().saturating_sub(pos);
        let to_read = (num_bytes.max(0) as usize).min(avail);
        // SAFETY: Test caller passes a writable buffer of at least `to_read` bytes.
        unsafe {
            core::ptr::copy_nonoverlapping(guard.0.as_ptr().add(pos), buffer.cast::<u8>(), to_read);
        }
        guard.1 = pos + to_read;
        drop(guard);
        if !num_bytes_read.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *num_bytes_read = to_read as int32;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; caller provides readable `buffer` and optional `num_bytes_written`.
    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_bytes_written: *mut int32,
    ) -> tresult {
        let len = num_bytes.max(0) as usize;
        // SAFETY: Test caller passes a readable buffer of `len` bytes.
        let slice = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), len) };
        let mut guard = self.data.lock().expect("lock stream");
        let pos = guard.1;
        if pos + len > guard.0.len() {
            guard.0.resize(pos + len, 0);
        }
        guard.0[pos..pos + len].copy_from_slice(slice);
        guard.1 = pos + len;
        drop(guard);
        if !num_bytes_written.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *num_bytes_written = len as int32;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; null-checks `result` before writing cursor position.
    unsafe fn seek(&self, pos: int64, _mode: int32, result: *mut int64) -> tresult {
        let mut guard = self.data.lock().expect("lock stream");
        guard.1 = pos.max(0) as usize;
        if !result.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *result = guard.1 as int64;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; null-checks `pos` before writing cursor position.
    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        let guard = self.data.lock().expect("lock stream");
        if !pos.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *pos = guard.1 as int64;
            }
        }
        kResultOk
    }
}

struct TestEventList {
    events: Vec<Event>,
}

impl Class for TestEventList {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for TestEventList {
    // SAFETY: Test VST3 `IEventList` COM mock; pure length read with no raw pointers.
    unsafe fn getEventCount(&self) -> int32 {
        self.events.len() as int32
    }

    // SAFETY: Test VST3 `IEventList` COM mock; bounds-checks `index` and caller provides writable `e`.
    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        let Ok(i) = usize::try_from(index) else {
            return vst3::Steinberg::kInvalidArgument;
        };
        let Some(ev) = self.events.get(i) else {
            return vst3::Steinberg::kInvalidArgument;
        };
        // SAFETY: Test caller passes a valid writable `Event` pointer.
        unsafe {
            *e = *ev;
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IEventList` COM mock; ignores `_e` without dereferencing it.
    unsafe fn addEvent(&self, _e: *mut Event) -> tresult {
        vst3::Steinberg::kNotImplemented
    }
}

fn c8_to_str(buf: &[vst3::Steinberg::char8]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn test_vst3_plugin_metadata_and_params() {
    assert_eq!(VST3_NAME, "TonaRack");
    assert_eq!(VST3_VENDOR, "Tona");
    assert_eq!(MAIN_INPUT_CHANNELS, 2);
    assert_eq!(MAIN_OUTPUT_CHANNELS, 2);

    let descriptors = TonaRackVst3Plugin::param_descriptors();
    assert_eq!(descriptors.len(), PARAM_COUNT);
    let keys: Vec<&str> = descriptors.iter().map(|d| d.key).collect();
    for expected in [
        "cutoff", "res", "detune", "drive", "attack", "release", "mix", "gain",
    ] {
        assert!(
            keys.contains(&expected),
            "Expected TonaRackVst3Plugin parameter '{expected}' in {keys:?}"
        );
    }
}

#[test]
fn test_vst3_plugin_headless_audio_process_loop() {
    // SAFETY: Setting headless test environment variables before instantiation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();
    assert!(plugin.initialize(PluginBufferConfig {
        sample_rate: 44_100.0,
        max_buffer_size: 512,
    }));

    let frames = 128;
    let in_l = vec![0.25_f32; frames];
    let in_r = vec![0.25_f32; frames];
    let mut out_l = vec![0.0_f32; frames];
    let mut out_r = vec![0.0_f32; frames];
    plugin.process_planar(&[&in_l, &in_r], &mut [&mut out_l, &mut out_r], &[]);

    for (i, (&l, &r)) in out_l.iter().zip(out_r.iter()).enumerate() {
        assert!(l.is_finite() && r.is_finite(), "non-finite sample at {i}");
    }
}

#[test]
fn test_vst3_plugin_samplerate_reconfiguration() {
    // SAFETY: Setting headless test environment variables before instantiation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();
    for &sr in &[44_100.0_f32, 48_000.0, 96_000.0] {
        assert!(
            plugin.initialize(PluginBufferConfig {
                sample_rate: sr,
                max_buffer_size: 256,
            }),
            "Re-initialization at {sr} Hz should succeed"
        );
        let frames = 64;
        let in_l = vec![0.1_f32; frames];
        let in_r = vec![0.1_f32; frames];
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];
        plugin.process_planar(&[&in_l, &in_r], &mut [&mut out_l, &mut out_r], &[]);
        assert!(out_l.iter().chain(&out_r).all(|s| s.is_finite()));
    }
}

#[test]
fn test_vst3_plugin_polyphonic_midi_note_synthesis() {
    // SAFETY: Setting headless test environment variables before instantiation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();
    assert!(plugin.initialize(PluginBufferConfig {
        sample_rate: 48_000.0,
        max_buffer_size: 512,
    }));

    let frames = 512;
    let in_l = vec![0.0_f32; frames];
    let in_r = vec![0.0_f32; frames];
    let mut out_l = vec![0.0_f32; frames];
    let mut out_r = vec![0.0_f32; frames];
    let events = [60_u8, 64, 67].map(|note| PluginNoteEvent::NoteOn {
        note,
        velocity: 0.9,
    });
    plugin.process_planar(&[&in_l, &in_r], &mut [&mut out_l, &mut out_r], &events);

    let peak = out_l
        .iter()
        .chain(&out_r)
        .inspect(|s| assert!(s.is_finite()))
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.01,
        "Expected non-silent polyphonic audio from TonaRackVst3Plugin on NoteOn triad, got peak={peak}"
    );
}

#[test]
fn test_vst3_com_factory_state_and_audio_roundtrip() {
    // SAFETY: Setting headless test environment variables before COM instantiation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let raw_factory = GetPluginFactory();
    assert!(!raw_factory.is_null(), "GetPluginFactory returned null");
    // SAFETY: `GetPluginFactory` transfers one COM reference to `IPluginFactory`.
    let factory = unsafe { ComPtr::<IPluginFactory>::from_raw(raw_factory.cast()) }
        .expect("valid IPluginFactory ComPtr");

    // SAFETY: Valid COM calls on `factory`.
    unsafe {
        assert_eq!(factory.countClasses(), 1);
        let mut finfo: PFactoryInfo = core::mem::zeroed();
        assert_eq!(factory.getFactoryInfo(&raw mut finfo), kResultOk);
        assert_eq!(c8_to_str(&finfo.vendor), "Tona");

        let mut cinfo: PClassInfo = core::mem::zeroed();
        assert_eq!(factory.getClassInfo(0, &raw mut cinfo), kResultOk);
        assert_eq!(c8_to_str(&cinfo.name), "TonaRack");
        assert_eq!(c8_to_str(&cinfo.category), "Audio Module Class");

        let factory3 = factory
            .cast::<IPluginFactory3>()
            .expect("factory implements IPluginFactory3");
        let mut cinfo2: PClassInfo2 = core::mem::zeroed();
        assert_eq!(factory3.getClassInfo2(0, &raw mut cinfo2), kResultOk);
        assert_eq!(c8_to_str(&cinfo2.subCategories), "Instrument|Synth");
        let mut cinfow: PClassInfoW = core::mem::zeroed();
        assert_eq!(factory3.getClassInfoUnicode(0, &raw mut cinfow), kResultOk);

        let mut raw_comp: *mut c_void = core::ptr::null_mut();
        let rc = factory.createInstance(
            VST3_CLASS_ID.as_ptr().cast(),
            IComponent_iid.as_ptr().cast(),
            &raw mut raw_comp,
        );
        assert_eq!(rc, kResultOk);
        let comp = ComPtr::<IComponent>::from_raw(raw_comp.cast()).expect("valid IComponent");
        assert_eq!(comp.initialize(core::ptr::null_mut()), kResultOk);
        assert_eq!(
            comp.getBusCount(
                vst3_i32(MediaTypes_::kAudio),
                vst3_i32(BusDirections_::kOutput)
            ),
            1
        );
        assert_eq!(
            comp.getBusCount(
                vst3_i32(MediaTypes_::kEvent),
                vst3_i32(BusDirections_::kInput)
            ),
            1
        );

        let ctrl = comp
            .cast::<IEditController>()
            .expect("single-component implements IEditController");
        assert_eq!(ctrl.getParameterCount(), PARAM_COUNT as i32);
        let mut pinfo: ParameterInfo = core::mem::zeroed();
        assert_eq!(ctrl.getParameterInfo(0, &raw mut pinfo), kResultOk);
        assert_eq!(pinfo.id, TonaRackParamId::Cutoff as u32);

        // Mutate cutoff and verify binary IBStream state round-trip.
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Cutoff as u32, 0.75),
            kResultOk
        );
        let stream = ComWrapper::new(MemoryStream::new());
        let stream_ptr = stream.to_com_ptr::<IBStream>().expect("IBStream");
        assert_eq!(comp.getState(stream_ptr.as_ptr()), kResultOk);
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Cutoff as u32, 0.1),
            kResultOk
        );
        stream.rewind();
        assert_eq!(comp.setState(stream_ptr.as_ptr()), kResultOk);
        assert!((ctrl.getParamNormalized(TonaRackParamId::Cutoff as u32) - 0.75).abs() < 1e-9);

        // Verify IPlugView creation and dimensions without attaching an OS window.
        let raw_view = ctrl.createView(c"editor".as_ptr());
        assert!(!raw_view.is_null());
        let view = ComPtr::from_raw(raw_view).expect("IPlugView");
        let mut rect: ViewRect = core::mem::zeroed();
        assert_eq!(
            vst3::Steinberg::IPlugViewTrait::getSize(&view, &raw mut rect),
            kResultOk
        );
        assert_eq!((rect.right, rect.bottom), (1280, 800));

        // Drive IAudioProcessor with a NoteOn triad and verify non-silent stereo output.
        let proc = comp
            .cast::<IAudioProcessor>()
            .expect("component implements IAudioProcessor");
        let mut setup = ProcessSetup {
            processMode: vst3_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 512,
            sampleRate: 48_000.0,
        };
        assert_eq!(proc.setupProcessing(&raw mut setup), kResultOk);
        assert_eq!(comp.setActive(1), kResultOk);
        assert_eq!(proc.setProcessing(1), kResultOk);

        let frames = 512usize;
        let mut in_l = vec![0.0_f32; frames];
        let mut in_r = vec![0.0_f32; frames];
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];
        let mut in_ptrs = [in_l.as_mut_ptr(), in_r.as_mut_ptr()];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];
        let mut in_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: in_ptrs.as_mut_ptr(),
            },
        };
        let mut out_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: out_ptrs.as_mut_ptr(),
            },
        };
        let event_list = ComWrapper::new(TestEventList {
            events: [60_i16, 64, 67]
                .into_iter()
                .map(|pitch| Event {
                    busIndex: 0,
                    sampleOffset: 0,
                    ppqPosition: 0.0,
                    flags: 0,
                    r#type: vst3_u16(Event_::EventTypes_::kNoteOnEvent),
                    __field0: Event__type0 {
                        noteOn: NoteOnEvent {
                            channel: 0,
                            pitch,
                            tuning: 0.0,
                            velocity: 0.9,
                            length: 0,
                            noteId: i32::from(pitch),
                        },
                    },
                })
                .collect(),
        });
        let ev_ptr = event_list.to_com_ptr::<IEventList>().expect("IEventList");
        let mut pdata = ProcessData {
            processMode: vst3_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
            numSamples: frames as int32,
            numInputs: 1,
            numOutputs: 1,
            inputs: &raw mut in_bus,
            outputs: &raw mut out_bus,
            inputParameterChanges: core::ptr::null_mut(),
            outputParameterChanges: core::ptr::null_mut(),
            inputEvents: ev_ptr.as_ptr(),
            outputEvents: core::ptr::null_mut(),
            processContext: core::ptr::null_mut(),
        };
        assert_eq!(proc.process(&raw mut pdata), kResultOk);
        let peak = out_l
            .iter()
            .chain(&out_r)
            .inspect(|s| assert!(s.is_finite()))
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak > 0.01,
            "expected non-silent COM VST3 audio, peak={peak}"
        );
        assert_eq!(comp.terminate(), kResultOk);
    }
}

struct ChunkedStream {
    max_chunk: usize,
    data: Mutex<(Vec<u8>, usize)>,
}

impl ChunkedStream {
    const fn new(max_chunk: usize, initial: Vec<u8>) -> Self {
        Self {
            max_chunk,
            data: Mutex::new((initial, 0)),
        }
    }

    fn rewind(&self) {
        self.data.lock().expect("lock chunked stream").1 = 0;
    }
}

impl Class for ChunkedStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for ChunkedStream {
    // SAFETY: Test VST3 `IBStream` COM mock; caller provides valid `buffer` and optional `num_bytes_read`.
    unsafe fn read(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_bytes_read: *mut int32,
    ) -> tresult {
        let mut guard = self.data.lock().expect("lock chunked stream");
        let pos = guard.1;
        let avail = guard.0.len().saturating_sub(pos);
        let to_read = (num_bytes.max(0) as usize).min(avail).min(self.max_chunk);
        // SAFETY: Test caller passes a writable buffer of at least `to_read` bytes.
        unsafe {
            core::ptr::copy_nonoverlapping(guard.0.as_ptr().add(pos), buffer.cast::<u8>(), to_read);
        }
        guard.1 = pos + to_read;
        drop(guard);
        if !num_bytes_read.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *num_bytes_read = to_read as int32;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; caller provides readable `buffer` and optional `num_bytes_written`.
    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_bytes_written: *mut int32,
    ) -> tresult {
        let len = (num_bytes.max(0) as usize).min(self.max_chunk);
        // SAFETY: Test caller passes a readable buffer of `len` bytes.
        let slice = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), len) };
        let mut guard = self.data.lock().expect("lock chunked stream");
        let pos = guard.1;
        if pos + len > guard.0.len() {
            guard.0.resize(pos + len, 0);
        }
        guard.0[pos..pos + len].copy_from_slice(slice);
        guard.1 = pos + len;
        drop(guard);
        if !num_bytes_written.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *num_bytes_written = len as int32;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; null-checks `result` before writing cursor position.
    unsafe fn seek(&self, pos: int64, _mode: int32, result: *mut int64) -> tresult {
        let mut guard = self.data.lock().expect("lock chunked stream");
        guard.1 = pos.max(0) as usize;
        let new_pos = guard.1 as int64;
        drop(guard);
        if !result.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *result = new_pos;
            }
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IBStream` COM mock; null-checks `pos` before writing cursor position.
    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        let cur = self.data.lock().expect("lock chunked stream").1 as int64;
        if !pos.is_null() {
            // SAFETY: Valid out pointer.
            unsafe {
                *pos = cur;
            }
        }
        kResultOk
    }
}

struct SingleParamQueue {
    param_id: u32,
    value: f64,
}

impl Class for SingleParamQueue {
    type Interfaces = (vst3::Steinberg::Vst::IParamValueQueue,);
}

impl vst3::Steinberg::Vst::IParamValueQueueTrait for SingleParamQueue {
    // SAFETY: Test VST3 `IParamValueQueue` COM mock; pure field read.
    unsafe fn getParameterId(&self) -> vst3::Steinberg::Vst::ParamID {
        self.param_id
    }

    // SAFETY: Test VST3 `IParamValueQueue` COM mock; pure constant return.
    unsafe fn getPointCount(&self) -> int32 {
        1
    }

    // SAFETY: Test VST3 `IParamValueQueue` COM mock; caller provides writable `sample_offset` and `value`.
    unsafe fn getPoint(
        &self,
        index: int32,
        sample_offset: *mut int32,
        value: *mut vst3::Steinberg::Vst::ParamValue,
    ) -> tresult {
        if index != 0 {
            return vst3::Steinberg::kInvalidArgument;
        }
        // SAFETY: Valid host out-pointers.
        unsafe {
            *sample_offset = 0;
            *value = self.value;
        }
        kResultOk
    }

    // SAFETY: Test VST3 `IParamValueQueue` COM mock; ignores `_index` without dereferencing it.
    unsafe fn addPoint(
        &self,
        _sample_offset: int32,
        _value: vst3::Steinberg::Vst::ParamValue,
        _index: *mut int32,
    ) -> tresult {
        vst3::Steinberg::kNotImplemented
    }
}

struct SingleParamChanges {
    queue: ComPtr<vst3::Steinberg::Vst::IParamValueQueue>,
}

impl Class for SingleParamChanges {
    type Interfaces = (vst3::Steinberg::Vst::IParameterChanges,);
}

impl vst3::Steinberg::Vst::IParameterChangesTrait for SingleParamChanges {
    // SAFETY: Test VST3 `IParameterChanges` COM mock; pure constant return.
    unsafe fn getParameterCount(&self) -> int32 {
        1
    }

    // SAFETY: Test VST3 `IParameterChanges` COM mock; returns borrowed COM pointer alive for `&self`.
    unsafe fn getParameterData(&self, index: int32) -> *mut vst3::Steinberg::Vst::IParamValueQueue {
        if index == 0 {
            self.queue.as_ptr()
        } else {
            core::ptr::null_mut()
        }
    }

    // SAFETY: Test VST3 `IParameterChanges` COM mock; ignores pointers and returns null.
    unsafe fn addParameterData(
        &self,
        _id: *const vst3::Steinberg::Vst::ParamID,
        _index: *mut int32,
    ) -> *mut vst3::Steinberg::Vst::IParamValueQueue {
        core::ptr::null_mut()
    }
}

fn to_utf16_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

#[test]
fn test_vst3_com_chunked_stream_corrupt_state_and_param_text_edge_cases() {
    use vst3::Steinberg::{
        IPlugViewTrait,
        Vst::{NoteOffEvent, SpeakerArr, String128},
        kInvalidArgument, kNoInterface, kPlatformTypeHWND, kPlatformTypeNSView,
        kPlatformTypeX11EmbedWindowID, kResultFalse, kResultTrue,
    };

    // SAFETY: Setting headless test environment variables before COM instantiation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let raw_factory = GetPluginFactory();
    // SAFETY: Valid COM pointer returned by `GetPluginFactory`.
    let factory = unsafe { ComPtr::<IPluginFactory>::from_raw(raw_factory.cast()) }
        .expect("valid IPluginFactory");

    // SAFETY: Valid COM invocations on `factory` and created instances.
    unsafe {
        // Invalid class ID must fail with kNoInterface and keep out-pointer null.
        let mut bogus_obj: *mut c_void = core::ptr::null_mut();
        let bogus_cid = *b"InvalidClassID00";
        assert_eq!(
            factory.createInstance(
                bogus_cid.as_ptr().cast(),
                IComponent_iid.as_ptr().cast(),
                &raw mut bogus_obj,
            ),
            kNoInterface
        );
        assert!(bogus_obj.is_null());

        let mut raw_comp: *mut c_void = core::ptr::null_mut();
        assert_eq!(
            factory.createInstance(
                VST3_CLASS_ID.as_ptr().cast(),
                IComponent_iid.as_ptr().cast(),
                &raw mut raw_comp,
            ),
            kResultOk
        );
        let comp = ComPtr::<IComponent>::from_raw(raw_comp.cast()).expect("IComponent");
        assert_eq!(comp.initialize(core::ptr::null_mut()), kResultOk);
        let ctrl = comp.cast::<IEditController>().expect("IEditController");
        let proc = comp.cast::<IAudioProcessor>().expect("IAudioProcessor");

        // Bus arrangement and sample size negotiation.
        let mut stereo = SpeakerArr::kStereo;
        let mut mono = SpeakerArr::kMono;
        let mut unsupported = SpeakerArr::kStereoSurround;
        assert_eq!(
            proc.setBusArrangements(&raw mut stereo, 1, &raw mut stereo, 1),
            kResultOk
        );
        assert_eq!(
            proc.setBusArrangements(&raw mut mono, 1, &raw mut stereo, 1),
            kResultOk
        );
        assert_eq!(
            proc.setBusArrangements(&raw mut unsupported, 1, &raw mut stereo, 1),
            kResultFalse
        );
        assert_eq!(
            proc.canProcessSampleSize(vst3_i32(SymbolicSampleSizes_::kSample32)),
            kResultTrue
        );
        assert_eq!(
            proc.canProcessSampleSize(vst3_i32(SymbolicSampleSizes_::kSample64)),
            kResultFalse
        );

        // Chunked IBStream (max 7 bytes per read/write call) round-trip.
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Resonance as u32, 0.625),
            kResultOk
        );
        let chunked = ComWrapper::new(ChunkedStream::new(7, Vec::new()));
        let chunked_ptr = chunked.to_com_ptr::<IBStream>().expect("IBStream");
        assert_eq!(comp.getState(chunked_ptr.as_ptr()), kResultOk);
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Resonance as u32, 0.125),
            kResultOk
        );
        chunked.rewind();
        assert_eq!(comp.setState(chunked_ptr.as_ptr()), kResultOk);
        assert!((ctrl.getParamNormalized(TonaRackParamId::Resonance as u32) - 0.625).abs() < 1e-12);

        // Corrupt magic, truncated stream, and NaN parameter bytes must fail without clobbering.
        let mut nan_blob = Vec::with_capacity(4 + PARAM_COUNT * 8);
        nan_blob.extend_from_slice(b"TRV1");
        for _ in 0..PARAM_COUNT {
            nan_blob.extend_from_slice(&f64::NAN.to_le_bytes());
        }
        for bad_bytes in [vec![b'N', b'O', b'P', b'E'], vec![0u8; 20], nan_blob] {
            let bad = ComWrapper::new(ChunkedStream::new(64, bad_bytes));
            let bad_ptr = bad.to_com_ptr::<IBStream>().expect("IBStream");
            assert_eq!(comp.setState(bad_ptr.as_ptr()), kResultFalse);
            assert!(
                (ctrl.getParamNormalized(TonaRackParamId::Resonance as u32) - 0.625).abs() < 1e-12,
                "rejected setState must preserve existing parameter values"
            );
        }

        // getParamStringByValue / getParamValueByString round-trip, unit suffixes, and non-finite rejection.
        let mut out_str: String128 = [0; 128];
        assert_eq!(
            ctrl.getParamStringByValue(TonaRackParamId::Cutoff as u32, 0.5, &raw mut out_str),
            kResultOk
        );
        let mut parsed = 0.0_f64;
        assert_eq!(
            ctrl.getParamValueByString(
                TonaRackParamId::Cutoff as u32,
                out_str.as_mut_ptr(),
                &raw mut parsed,
            ),
            kResultOk
        );
        assert!((parsed - 0.5).abs() < 1e-4);

        let mut hz_str = to_utf16_nul("10010 Hz");
        assert_eq!(
            ctrl.getParamValueByString(
                TonaRackParamId::Cutoff as u32,
                hz_str.as_mut_ptr(),
                &raw mut parsed,
            ),
            kResultOk
        );
        assert!((parsed - 0.5).abs() < 1e-4);

        let mut sec_str = to_utf16_nul("0.35 s");
        assert_eq!(
            ctrl.getParamValueByString(
                TonaRackParamId::Release as u32,
                sec_str.as_mut_ptr(),
                &raw mut parsed,
            ),
            kResultOk
        );
        assert!((parsed - 0.35).abs() < 1e-6);

        for invalid_text in ["NaN", "inf", "-inf", "not-a-number"] {
            let mut bad_utf16 = to_utf16_nul(invalid_text);
            assert_eq!(
                ctrl.getParamValueByString(
                    TonaRackParamId::Cutoff as u32,
                    bad_utf16.as_mut_ptr(),
                    &raw mut parsed,
                ),
                kResultFalse,
                "must reject invalid parameter string `{invalid_text}`"
            );
        }
        assert_eq!(
            ctrl.getParamValueByString(999, hz_str.as_mut_ptr(), &raw mut parsed),
            kInvalidArgument
        );

        // IPlugView platform support checks.
        let view = ComPtr::from_raw(ctrl.createView(c"editor".as_ptr())).expect("IPlugView");
        for plat in [
            kPlatformTypeX11EmbedWindowID,
            kPlatformTypeNSView,
            kPlatformTypeHWND,
        ] {
            assert_eq!(view.isPlatformTypeSupported(plat), kResultTrue);
        }
        assert_eq!(
            view.isPlatformTypeSupported(c"BogusPlatform".as_ptr()),
            kResultFalse
        );
        assert_eq!(
            view.isPlatformTypeSupported(core::ptr::null()),
            kInvalidArgument
        );

        // Host inputParameterChanges automation + NoteOffEvent release decay in process().
        let mut setup = ProcessSetup {
            processMode: vst3_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 512,
            sampleRate: 48_000.0,
        };
        assert_eq!(proc.setupProcessing(&raw mut setup), kResultOk);
        assert_eq!(comp.setActive(1), kResultOk);
        assert_eq!(proc.setProcessing(1), kResultOk);

        let frames = 512usize;
        let mut in_l = vec![0.0_f32; frames];
        let mut in_r = vec![0.0_f32; frames];
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];
        let mut in_ptrs = [in_l.as_mut_ptr(), in_r.as_mut_ptr()];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];
        let mut in_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: in_ptrs.as_mut_ptr(),
            },
        };
        let mut out_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: out_ptrs.as_mut_ptr(),
            },
        };
        let note_on = ComWrapper::new(TestEventList {
            events: vec![Event {
                busIndex: 0,
                sampleOffset: 0,
                ppqPosition: 0.0,
                flags: 0,
                r#type: vst3_u16(Event_::EventTypes_::kNoteOnEvent),
                __field0: Event__type0 {
                    noteOn: NoteOnEvent {
                        channel: 0,
                        pitch: 60,
                        tuning: 0.0,
                        velocity: 0.9,
                        length: 0,
                        noteId: 60,
                    },
                },
            }],
        });
        let q_mute = ComWrapper::new(SingleParamQueue {
            param_id: TonaRackParamId::Gain as u32,
            value: 0.0,
        });
        let changes_mute = ComWrapper::new(SingleParamChanges {
            queue: q_mute
                .to_com_ptr::<vst3::Steinberg::Vst::IParamValueQueue>()
                .expect("queue"),
        });
        let changes_ptr = changes_mute
            .to_com_ptr::<vst3::Steinberg::Vst::IParameterChanges>()
            .expect("changes");
        let note_on_ptr = note_on.to_com_ptr::<IEventList>().expect("events");
        let mut pdata = ProcessData {
            processMode: vst3_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
            numSamples: frames as int32,
            numInputs: 1,
            numOutputs: 1,
            inputs: &raw mut in_bus,
            outputs: &raw mut out_bus,
            inputParameterChanges: changes_ptr.as_ptr(),
            outputParameterChanges: core::ptr::null_mut(),
            inputEvents: note_on_ptr.as_ptr(),
            outputEvents: core::ptr::null_mut(),
            processContext: core::ptr::null_mut(),
        };
        assert_eq!(proc.process(&raw mut pdata), kResultOk);
        assert!(
            out_l.iter().chain(&out_r).all(|&s| s == 0.0),
            "Gain=0.0 via inputParameterChanges must silence output"
        );
        assert!(ctrl.getParamNormalized(TonaRackParamId::Gain as u32).abs() < 1e-12);

        // Restore Gain=1.0 + shorten Release=0.01s, then trigger NoteOff and confirm decay to silence.
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Gain as u32, 1.0),
            kResultOk
        );
        assert_eq!(
            ctrl.setParamNormalized(TonaRackParamId::Release as u32, 0.01),
            kResultOk
        );
        let note_off = ComWrapper::new(TestEventList {
            events: vec![Event {
                busIndex: 0,
                sampleOffset: 0,
                ppqPosition: 0.0,
                flags: 0,
                r#type: vst3_u16(Event_::EventTypes_::kNoteOffEvent),
                __field0: Event__type0 {
                    noteOff: NoteOffEvent {
                        channel: 0,
                        pitch: 60,
                        velocity: 0.0,
                        noteId: 60,
                        tuning: 0.0,
                    },
                },
            }],
        });
        let note_off_ptr = note_off.to_com_ptr::<IEventList>().expect("note_off");
        pdata.inputParameterChanges = core::ptr::null_mut();
        pdata.inputEvents = note_off_ptr.as_ptr();
        assert_eq!(proc.process(&raw mut pdata), kResultOk);
        let release_peak = out_l
            .iter()
            .chain(&out_r)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(release_peak > 0.01, "expected decaying audio after NoteOff");

        pdata.inputEvents = core::ptr::null_mut();
        for _ in 0..4 {
            assert_eq!(proc.process(&raw mut pdata), kResultOk);
        }
        let tail_peak = out_l
            .iter()
            .chain(&out_r)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            tail_peak < 1e-5,
            "voice must finish releasing to silence, got tail_peak={tail_peak}"
        );
        assert_eq!(comp.terminate(), kResultOk);
    }
}

#[test]
fn test_vst3_enum_width_helpers_preserve_i32_and_u32_constants() {
    // Windows bindgen emits C++ enum constants as `i32`; Unix bindgen emits `u32`.
    assert_eq!(vst3_i32(0x8000_0000_u32), i32::MIN);
    assert_eq!(vst3_i32(i32::MIN), i32::MIN);
    assert_eq!(vst3_u32(-1_i32), u32::MAX);
    assert_eq!(vst3_u32(7_u32), 7_u32);
    assert_eq!(vst3_u16(0x0001_0002_i32), 2_u16);
    assert_eq!(vst3_u16(0x0001_0003_u32), 3_u16);
}
