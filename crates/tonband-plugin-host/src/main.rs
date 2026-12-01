//! Out-of-process VST3 plugin host daemon speaking binary SHM v2 + dual `KernelEventPair`
//! and isolated `--scan --format vst3 <plugin_path>` metadata probing.

mod binary_ipc;
mod bstream;
mod com_factory;
mod event_list;
mod host_app;
mod json_encode;
mod loopback;
mod param_changes;
mod scan;
mod vst3_backend;

use audio_engine::modules::plugin_host_common::{
    scanner::{CLI_ARG_SCAN, CLI_ARG_SCAN_FORMAT},
    transport::CLI_ARG_IPC_V2,
};

fn extract_scan_plugin_path(args: &[String]) -> Option<String> {
    let mut idx = 1usize;
    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == CLI_ARG_SCAN {
            idx += 1;
            continue;
        }
        if arg == CLI_ARG_SCAN_FORMAT {
            idx += 2;
            continue;
        }
        if arg.starts_with("--") {
            idx += 1;
            continue;
        }
        return Some(arg.to_string());
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == CLI_ARG_SCAN) {
        let Some(plugin_path) = extract_scan_plugin_path(&args) else {
            eprintln!("Usage: tonband-plugin-host --scan --format vst3 <plugin_path>");
            std::process::exit(2);
        };
        std::process::exit(scan::run_scan(&plugin_path));
    }

    if args.iter().any(|a| a == CLI_ARG_IPC_V2) {
        std::process::exit(binary_ipc::run_binary_ipc(&args));
    }

    eprintln!(
        "Usage:\n  tonband-plugin-host --ipc-v2 --format vst3 --shm <id> --plugin <path> ...\n  tonband-plugin-host --scan --format vst3 <plugin_path>"
    );
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use vst3::Steinberg::Vst::{
        AudioBusBuffers, AudioBusBuffers__type0, Event, Event_::EventTypes_, ProcessData,
    };

    use crate::{
        event_list::{EVENT_LIST_VTBL, IEventListRaw},
        param_changes::{
            HostParamChangesPool, IParamValueQueueRaw, IParameterChangesRaw, OUTPUT_PARAM_CHANGES,
            PARAM_CHANGES_VTBL, PARAM_QUEUE_VTBL,
        },
    };

    #[test]
    fn test_ipc_modulation_bottleneck_zero_copy() {
        let audio_rate_mod = [0.0f32, 0.5f32, 1.0f32];
        let mut param_queue = IParamValueQueueRaw {
            vtbl: &raw const PARAM_QUEUE_VTBL,
            ref_count: AtomicU32::new(1),
            param_id: 42,
            point_count: audio_rate_mod.len() as i32,
            points: audio_rate_mod.as_ptr(),
            stride: 1,
            max_frames: audio_rate_mod.len() as i32,
        };

        let mut sample_offset = -1;
        let mut value = -1.0;

        // SAFETY: Valid `IParamValueQueueRaw` pointer initialized with valid vtable and data.
        unsafe {
            let res = ((*param_queue.vtbl).get_point)(
                &raw mut param_queue,
                1,
                &raw mut sample_offset,
                &raw mut value,
            );
            assert_eq!(res, 0);
            assert_eq!(sample_offset, 1);
            assert_eq!(value, 0.5);

            let res2 = ((*param_queue.vtbl).get_point)(
                &raw mut param_queue,
                2,
                &raw mut sample_offset,
                &raw mut value,
            );
            assert_eq!(res2, 0);
            assert_eq!(sample_offset, 2);
            assert_eq!(value, 1.0);
        }
    }

    #[test]
    fn test_ipc_event_list() {
        // SAFETY: `Event` is a POD C-ABI struct.
        let mut event = unsafe { std::mem::zeroed::<Event>() };
        event.r#type = EventTypes_::kNoteOnEvent as u16;

        let events_arr = [event];
        let mut event_list = IEventListRaw {
            vtbl: &raw const EVENT_LIST_VTBL,
            events: events_arr.as_ptr(),
            event_count: 1,
            out_midi: std::ptr::null_mut(),
        };

        // SAFETY: `event_list` is valid with valid vtable pointer.
        unsafe {
            assert_eq!(((*event_list.vtbl).get_event_count)(&raw mut event_list), 1);
            let mut out_event = std::mem::zeroed();
            let res = ((*event_list.vtbl).get_event)(&raw mut event_list, 0, &raw mut out_event);
            assert_eq!(res, 0);
            assert_eq!(out_event.r#type, EventTypes_::kNoteOnEvent as u16);
        }
    }

    #[test]
    fn test_ipc_param_automation_output() {
        OUTPUT_PARAM_CHANGES.with(|c| c.borrow_mut().clear());

        let mut param_changes = IParameterChangesRaw {
            vtbl: &raw const PARAM_CHANGES_VTBL,
            ref_count: AtomicU32::new(1),
            queues: Vec::new(),
            pool_base: std::ptr::null_mut(),
            pool_capacity: 0,
            pool_used: 0,
        };

        let param_id = 99u32;
        let mut index = 0;

        // SAFETY: `param_changes` is valid with valid vtable.
        unsafe {
            let queue_ptr = ((*param_changes.vtbl).add_parameter_data)(
                &raw mut param_changes,
                &raw const param_id,
                &raw mut index,
            );
            assert!(!queue_ptr.is_null());

            let res = ((*(*queue_ptr).vtbl).add_point)(queue_ptr, 10, 0.75, &raw mut index);
            assert_eq!(res, 0);
            // Ownership of `queue_ptr` stays in `param_changes.queues` and is released on Drop.
        }

        OUTPUT_PARAM_CHANGES.with(|c| {
            let changes = c.borrow();
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0], (99, 10, 0.75));
        });
    }

    #[test]
    fn test_preallocated_param_pool_zero_alloc_roundtrip() {
        let mut pool = HostParamChangesPool::new();
        pool.begin_block();
        pool.push_single_point(7, 0.42);
        let mut echoes = Vec::with_capacity(8);
        HostParamChangesPool::drain_output_echoes(&mut echoes);
        assert_eq!(echoes.len(), 0);
    }

    #[test]
    fn test_dynamic_bus_allocation() {
        let num_inputs = 2;
        let num_outputs = 4;
        let channels = 2;

        let mut channel_ptrs: Vec<*mut f32> = vec![std::ptr::null_mut(); channels];

        let mut input_buses: Vec<_> = (0..num_inputs)
            .map(|_| AudioBusBuffers {
                numChannels: 0,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: std::ptr::null_mut(),
                },
            })
            .collect();
        let mut output_buses: Vec<_> = (0..num_outputs)
            .map(|_| AudioBusBuffers {
                numChannels: 0,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: std::ptr::null_mut(),
                },
            })
            .collect();

        input_buses[0] = AudioBusBuffers {
            numChannels: channels as i32,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: channel_ptrs.as_mut_ptr(),
            },
        };
        output_buses[0] = AudioBusBuffers {
            numChannels: channels as i32,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: channel_ptrs.as_mut_ptr(),
            },
        };

        // SAFETY: `ProcessData` is standard C-ABI POD struct.
        let mut process_data: ProcessData = unsafe { std::mem::zeroed() };
        process_data.numInputs = num_inputs;
        process_data.inputs = input_buses.as_mut_ptr();
        process_data.numOutputs = num_outputs;
        process_data.outputs = output_buses.as_mut_ptr();

        assert_eq!(process_data.numInputs, 2);
        assert_eq!(process_data.numOutputs, 4);
        assert_eq!(input_buses[0].numChannels, 2);
        assert_eq!(output_buses[0].numChannels, 2);
        assert_eq!(input_buses[1].numChannels, 0);
        assert_eq!(output_buses[3].numChannels, 0);
    }

    #[test]
    fn test_subblock_sample_accurate_modulation() {
        let ramp = [
            0.0f32, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6,
            1.7,
        ];
        let mut param_queue = IParamValueQueueRaw {
            vtbl: &raw const PARAM_QUEUE_VTBL,
            ref_count: AtomicU32::new(1),
            param_id: 10,
            point_count: 2,
            points: ramp.as_ptr(),
            stride: 16,
            max_frames: ramp.len() as i32,
        };
        let mut sample_offset = -1;
        let mut value = -1.0;
        // SAFETY: `param_queue` is valid with valid vtable pointer.
        unsafe {
            let res0 = ((*param_queue.vtbl).get_point)(
                &raw mut param_queue,
                0,
                &raw mut sample_offset,
                &raw mut value,
            );
            assert_eq!(res0, 0);
            assert_eq!(sample_offset, 0);
            assert!((value - 0.0).abs() < 1e-5);

            let res1 = ((*param_queue.vtbl).get_point)(
                &raw mut param_queue,
                1,
                &raw mut sample_offset,
                &raw mut value,
            );
            assert_eq!(res1, 0);
            assert_eq!(sample_offset, 16);
            assert!((value - 1.6).abs() < 1e-5);
        }
    }
}
