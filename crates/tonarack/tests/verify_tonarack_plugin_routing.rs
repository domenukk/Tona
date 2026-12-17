//! Verifies multi-bus audio port declarations (`Main Input` + `Sidechain`, `Main Output` + `Aux Output`)
//! and planar multi-bus processing on `TonaRack`'s raw `clap-sys` C-ABI plugin exporter.

use core::ffi::{c_char, c_void};

use clap_sys::{
    audio_buffer::clap_audio_buffer,
    events::{clap_event_header, clap_input_events, clap_output_events},
    ext::audio_ports::{CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_plugin_audio_ports},
    factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory},
    host::clap_host,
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
    name: c"Tona Routing Test Host".as_ptr(),
    vendor: c"Tona".as_ptr(),
    url: c"https://tona.studio".as_ptr(),
    version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast(),
    get_extension: Some(noop_get_extension),
    request_restart: Some(noop_host_cb),
    request_process: Some(noop_host_cb),
    request_callback: Some(noop_host_cb),
};

// SAFETY: Test CLAP input-events `size` callback; returns 0 without dereferencing `list`.
const unsafe extern "C" fn empty_in_size(_: *const clap_input_events) -> u32 {
    0
}

// SAFETY: Test CLAP input-events `get` callback; returns null without dereferencing `list`.
const unsafe extern "C" fn empty_in_get(
    _: *const clap_input_events,
    _: u32,
) -> *const clap_event_header {
    core::ptr::null()
}

// SAFETY: Test CLAP output-events `try_push` callback; performs no pointer dereference.
const unsafe extern "C" fn empty_out_push(
    _: *const clap_output_events,
    _: *const clap_event_header,
) -> bool {
    true
}

#[test]
fn test_tona_plugin_multibus_routing() {
    // SAFETY: Exercising our raw `clap_entry` multi-bus audio-ports table and 2-in / 2-out process call.
    unsafe {
        if let Some(init_fn) = clap_entry.0.init {
            assert!(init_fn(c"/virtual/tonarack.clap".as_ptr()));
        }
        let get_factory = clap_entry.0.get_factory.expect("get_factory");
        let factory = &*get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr()).cast::<clap_plugin_factory>();
        let plugin = factory.create_plugin.expect("create")(
            factory,
            &raw const TEST_HOST,
            TONARACK_CLAP_ID.as_ptr(),
        );
        assert!(!plugin.is_null());
        assert!((*plugin).init.expect("init")(plugin));

        let ports_ptr =
            (*plugin).get_extension.expect("get_ext")(plugin, CLAP_EXT_AUDIO_PORTS.as_ptr());
        assert!(!ports_ptr.is_null());
        let ports = &*ports_ptr.cast::<clap_plugin_audio_ports>();
        assert_eq!(ports.count.expect("in count")(plugin, true), 2);
        assert_eq!(ports.count.expect("out count")(plugin, false), 2);

        let mut in0: clap_audio_port_info = core::mem::zeroed();
        let mut in1: clap_audio_port_info = core::mem::zeroed();
        let mut out0: clap_audio_port_info = core::mem::zeroed();
        let mut out1: clap_audio_port_info = core::mem::zeroed();
        assert!(ports.get.expect("get in0")(plugin, 0, true, &raw mut in0));
        assert!(ports.get.expect("get in1")(plugin, 1, true, &raw mut in1));
        assert!(ports.get.expect("get out0")(
            plugin,
            0,
            false,
            &raw mut out0
        ));
        assert!(ports.get.expect("get out1")(
            plugin,
            1,
            false,
            &raw mut out1
        ));
        assert_eq!((in0.channel_count, in1.channel_count), (2, 1));
        assert_eq!((out0.channel_count, out1.channel_count), (2, 2));

        assert!((*plugin).activate.expect("activate")(
            plugin, 44_100.0, 32, 128
        ));
        assert!((*plugin).start_processing.expect("start")(plugin));

        let frames = 64usize;
        let mut main_in_l = vec![0.5_f32; frames];
        let mut main_in_r = vec![0.5_f32; frames];
        let mut sc_in = vec![0.25_f32; frames];
        let mut main_out_l = vec![1.0_f32; frames];
        let mut main_out_r = vec![1.0_f32; frames];
        let mut aux_out_l = vec![1.0_f32; frames];
        let mut aux_out_r = vec![1.0_f32; frames];

        let mut main_in_ptrs = [main_in_l.as_mut_ptr(), main_in_r.as_mut_ptr()];
        let mut sc_in_ptrs = [sc_in.as_mut_ptr()];
        let mut main_out_ptrs = [main_out_l.as_mut_ptr(), main_out_r.as_mut_ptr()];
        let mut aux_out_ptrs = [aux_out_l.as_mut_ptr(), aux_out_r.as_mut_ptr()];

        let in_buses = [
            clap_audio_buffer {
                data32: main_in_ptrs.as_mut_ptr(),
                data64: core::ptr::null_mut(),
                channel_count: 2,
                latency: 0,
                constant_mask: 0,
            },
            clap_audio_buffer {
                data32: sc_in_ptrs.as_mut_ptr(),
                data64: core::ptr::null_mut(),
                channel_count: 1,
                latency: 0,
                constant_mask: 0,
            },
        ];
        let mut out_buses = [
            clap_audio_buffer {
                data32: main_out_ptrs.as_mut_ptr(),
                data64: core::ptr::null_mut(),
                channel_count: 2,
                latency: 0,
                constant_mask: 0,
            },
            clap_audio_buffer {
                data32: aux_out_ptrs.as_mut_ptr(),
                data64: core::ptr::null_mut(),
                channel_count: 2,
                latency: 0,
                constant_mask: 0,
            },
        ];
        let in_events = clap_input_events {
            ctx: core::ptr::null_mut(),
            size: Some(empty_in_size),
            get: Some(empty_in_get),
        };
        let out_events = clap_output_events {
            ctx: core::ptr::null_mut(),
            try_push: Some(empty_out_push),
        };
        let proc_data = clap_process {
            steady_time: -1,
            frames_count: frames as u32,
            transport: core::ptr::null(),
            audio_inputs: in_buses.as_ptr(),
            audio_outputs: out_buses.as_mut_ptr(),
            audio_inputs_count: 2,
            audio_outputs_count: 2,
            in_events: &raw const in_events,
            out_events: &raw const out_events,
        };
        assert_eq!(
            (*plugin).process.expect("process")(plugin, &raw const proc_data),
            CLAP_PROCESS_CONTINUE
        );
        assert!(
            main_out_l
                .iter()
                .chain(main_out_r.iter())
                .all(|s| s.is_finite())
        );
        assert!(aux_out_l.iter().chain(aux_out_r.iter()).all(|&s| s == 0.0));

        (*plugin).stop_processing.expect("stop")(plugin);
        (*plugin).deactivate.expect("deactivate")(plugin);
        (*plugin).destroy.expect("destroy")(plugin);
    }
}
