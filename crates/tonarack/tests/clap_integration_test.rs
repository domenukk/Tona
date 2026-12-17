//! Integration tests exercising `TonaRack`'s raw `clap-sys` C-ABI plugin exporter (`clap_entry`)
//! and `tonband`'s unified `ClapNode` without any external `clack` wrapper crate.

use core::ffi::{CStr, c_char, c_void};

use clap_sys::{
    audio_buffer::clap_audio_buffer,
    events::{
        CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_NOTE_ON, CLAP_EVENT_TRANSPORT,
        CLAP_TRANSPORT_HAS_BEATS_TIMELINE, CLAP_TRANSPORT_HAS_TEMPO, CLAP_TRANSPORT_IS_LOOP_ACTIVE,
        CLAP_TRANSPORT_IS_PLAYING, CLAP_TRANSPORT_IS_RECORDING, clap_event_header, clap_event_note,
        clap_event_transport, clap_input_events, clap_output_events,
    },
    ext::{
        gui::{CLAP_EXT_GUI, clap_plugin_gui},
        params::{CLAP_EXT_PARAMS, clap_param_info, clap_plugin_params},
    },
    factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory},
    fixedpoint::CLAP_BEATTIME_FACTOR,
    host::clap_host,
    plugin::clap_plugin,
    process::{CLAP_PROCESS_CONTINUE, clap_process},
    version::CLAP_VERSION,
};
use tonarack::clap_plugin::{TONARACK_CLAP_ID, clap_entry};

const extern "C" fn noop_get_extension(
    _host: *const clap_host,
    _ext_id: *const c_char,
) -> *const c_void {
    core::ptr::null()
}

const extern "C" fn noop_host_cb(_host: *const clap_host) {}

static TEST_HOST: clap_host = clap_host {
    clap_version: CLAP_VERSION,
    host_data: core::ptr::null_mut(),
    name: c"Tona Test Host".as_ptr(),
    vendor: c"Tona".as_ptr(),
    url: c"https://tona.studio".as_ptr(),
    version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast(),
    get_extension: Some(noop_get_extension),
    request_restart: Some(noop_host_cb),
    request_process: Some(noop_host_cb),
    request_callback: Some(noop_host_cb),
};

struct RawPluginGuard(*const clap_plugin);

impl Drop for RawPluginGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was created by `factory.create_plugin` and is destroyed once on drop.
            unsafe {
                if let Some(destroy_fn) = (*self.0).destroy {
                    destroy_fn(self.0);
                }
            }
        }
    }
}

fn instantiate_tonarack_clap() -> RawPluginGuard {
    // SAFETY: Calling our in-crate `clap_entry` init and factory functions with valid static C strings.
    unsafe {
        if let Some(init_fn) = clap_entry.0.init {
            assert!(init_fn(c"/virtual/tonarack.clap".as_ptr()));
        }
        let get_factory = clap_entry.0.get_factory.expect("get_factory");
        let factory_ptr = get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr());
        assert!(!factory_ptr.is_null());
        let factory = &*factory_ptr.cast::<clap_plugin_factory>();
        assert_eq!(factory.get_plugin_count.expect("count")(factory), 1);
        let desc = factory.get_plugin_descriptor.expect("desc")(factory, 0);
        assert!(!desc.is_null());
        assert_eq!(CStr::from_ptr((*desc).id), TONARACK_CLAP_ID);

        let plugin =
            factory.create_plugin.expect("create")(factory, &raw const TEST_HOST, (*desc).id);
        assert!(!plugin.is_null());
        assert!((*plugin).init.expect("plugin.init")(plugin));
        RawPluginGuard(plugin)
    }
}

// SAFETY: Test CLAP input-events `size` callback; validates `list` non-null before checking `ctx`.
const unsafe extern "C" fn single_note_size(list: *const clap_input_events) -> u32 {
    if list.is_null() {
        return 0;
    }
    // SAFETY: `ctx` is non-null when a single `clap_event_note` is attached.
    if unsafe { (*list).ctx }.is_null() {
        0
    } else {
        1
    }
}

// SAFETY: Test CLAP input-events `get` callback; validates `list` non-null and `index == 0` before returning `ctx`.
const unsafe extern "C" fn single_note_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    if list.is_null() || index != 0 {
        return core::ptr::null();
    }
    // SAFETY: `ctx` points to a valid `clap_event_note` whose first field is `clap_event_header`.
    unsafe { (*list).ctx.cast::<clap_event_header>() }
}

// SAFETY: Test CLAP output-events `try_push` callback; performs no pointer dereference.
const unsafe extern "C" fn discard_out_push(
    _: *const clap_output_events,
    _: *const clap_event_header,
) -> bool {
    true
}

#[test]
fn test_headless_audio_process_loop() {
    let guard = instantiate_tonarack_clap();
    let plugin = guard.0;

    // SAFETY: Activating and pumping 5 stereo blocks through our initialized `clap_plugin`.
    unsafe {
        assert!((*plugin).activate.expect("activate")(
            plugin, 44_100.0, 32, 128
        ));
        assert!((*plugin).start_processing.expect("start_processing")(
            plugin
        ));

        let frames = 64usize;
        let mut in_l = vec![0.0_f32; frames];
        let mut in_r = vec![0.0_f32; frames];
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];

        let mut in_ptrs = [in_l.as_mut_ptr(), in_r.as_mut_ptr()];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];

        let in_bus = clap_audio_buffer {
            data32: in_ptrs.as_mut_ptr(),
            data64: core::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_bus = clap_audio_buffer {
            data32: out_ptrs.as_mut_ptr(),
            data64: core::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };

        let mut note_on = clap_event_note {
            header: clap_event_header {
                size: core::mem::size_of::<clap_event_note>() as u32,
                time: 0,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: CLAP_EVENT_NOTE_ON,
                flags: 0,
            },
            note_id: -1,
            port_index: 0,
            channel: 0,
            key: 60,
            velocity: 0.85,
        };

        let mut peak = 0.0_f32;
        for block in 0..5 {
            let in_events = clap_input_events {
                ctx: if block == 0 {
                    (&raw mut note_on).cast::<c_void>()
                } else {
                    core::ptr::null_mut()
                },
                size: Some(single_note_size),
                get: Some(single_note_get),
            };
            let out_events = clap_output_events {
                ctx: core::ptr::null_mut(),
                try_push: Some(discard_out_push),
            };
            let proc_data = clap_process {
                steady_time: -1,
                frames_count: frames as u32,
                transport: core::ptr::null(),
                audio_inputs: &raw const in_bus,
                audio_outputs: &raw mut out_bus,
                audio_inputs_count: 1,
                audio_outputs_count: 1,
                in_events: &raw const in_events,
                out_events: &raw const out_events,
            };
            let status = (*plugin).process.expect("process")(plugin, &raw const proc_data);
            assert_eq!(status, CLAP_PROCESS_CONTINUE);
            for &s in out_l.iter().chain(out_r.iter()) {
                assert!(s.is_finite());
                peak = peak.max(s.abs());
            }
        }
        assert!(
            peak > 1e-3,
            "Expected non-silent polyphonic synth output, got {peak}"
        );

        (*plugin).stop_processing.expect("stop_processing")(plugin);
        (*plugin).deactivate.expect("deactivate")(plugin);
    }
}

#[test]
fn test_host_event_synchronization() {
    let guard = instantiate_tonarack_clap();
    let plugin = guard.0;

    let transport = clap_event_transport {
        header: clap_event_header {
            size: core::mem::size_of::<clap_event_transport>() as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_TRANSPORT,
            flags: 0,
        },
        flags: CLAP_TRANSPORT_IS_PLAYING
            | CLAP_TRANSPORT_IS_RECORDING
            | CLAP_TRANSPORT_IS_LOOP_ACTIVE
            | CLAP_TRANSPORT_HAS_TEMPO
            | CLAP_TRANSPORT_HAS_BEATS_TIMELINE,
        song_pos_beats: 4 * CLAP_BEATTIME_FACTOR,
        song_pos_seconds: 0,
        tempo: 128.0,
        tempo_inc: 0.0,
        loop_start_beats: 0,
        loop_end_beats: 8 * CLAP_BEATTIME_FACTOR,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: 0,
        bar_number: 1,
        tsig_num: 4,
        tsig_denom: 4,
    };

    // SAFETY: Pumping one zero-frame transport sync call through activated `clap_plugin`.
    unsafe {
        assert!((*plugin).activate.expect("activate")(
            plugin, 48_000.0, 1, 64
        ));
        assert!((*plugin).start_processing.expect("start")(plugin));
        let in_events = clap_input_events {
            ctx: core::ptr::null_mut(),
            size: Some(single_note_size),
            get: Some(single_note_get),
        };
        let out_events = clap_output_events {
            ctx: core::ptr::null_mut(),
            try_push: Some(discard_out_push),
        };
        let proc_data = clap_process {
            steady_time: 0,
            frames_count: 0,
            transport: &raw const transport,
            audio_inputs: core::ptr::null(),
            audio_outputs: core::ptr::null_mut(),
            audio_inputs_count: 0,
            audio_outputs_count: 0,
            in_events: &raw const in_events,
            out_events: &raw const out_events,
        };
        assert_eq!(
            (*plugin).process.expect("process")(plugin, &raw const proc_data),
            CLAP_PROCESS_CONTINUE
        );
        (*plugin).stop_processing.expect("stop")(plugin);
        (*plugin).deactivate.expect("deactivate")(plugin);
    }
}

#[test]
fn test_gui_embedding_lifecycle() {
    let guard = instantiate_tonarack_clap();
    let plugin = guard.0;

    // SAFETY: Querying `clap.gui` extension table and default window dimensions.
    unsafe {
        let ext_ptr =
            (*plugin).get_extension.expect("get_extension")(plugin, CLAP_EXT_GUI.as_ptr());
        assert!(!ext_ptr.is_null());
        let gui = &*ext_ptr.cast::<clap_plugin_gui>();
        let mut width = 0u32;
        let mut height = 0u32;
        assert!(gui.get_size.expect("get_size")(
            plugin,
            &raw mut width,
            &raw mut height
        ));
        assert_eq!((width, height), (800, 600));
    }
}

#[test]
fn test_automated_parameter_mapping() {
    let guard = instantiate_tonarack_clap();
    let plugin = guard.0;

    // SAFETY: Querying `clap.params` extension table and verifying exposed parameter descriptors.
    unsafe {
        let ext_ptr =
            (*plugin).get_extension.expect("get_extension")(plugin, CLAP_EXT_PARAMS.as_ptr());
        assert!(!ext_ptr.is_null());
        let params = &*ext_ptr.cast::<clap_plugin_params>();
        let count = params.count.expect("count")(plugin);
        assert_eq!(count, 11);
        let mut info: clap_param_info = core::mem::zeroed();
        assert!(params.get_info.expect("get_info")(plugin, 1, &raw mut info));
        assert_eq!(info.id, 1);
        let mut value = 0.0_f64;
        assert!(params.get_value.expect("get_value")(
            plugin,
            1,
            &raw mut value
        ));
        assert!((value - 2_200.0).abs() < 1e-6);
    }
}
