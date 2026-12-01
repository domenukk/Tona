//! Out-of-process CLAP plugin host daemon speaking binary SHM v2 + dual `KernelEventPair`
//! and isolated `--scan --format clap <plugin_path>` metadata probing.

mod binary_ipc;
mod clap_backend;
mod clap_events;
mod json_encode;
mod loopback;
mod scan;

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
            eprintln!("Usage: tonband-clap-host --scan --format clap <plugin_path>");
            std::process::exit(2);
        };
        std::process::exit(scan::run_scan(&plugin_path));
    }

    if args.iter().any(|a| a == CLI_ARG_IPC_V2) {
        std::process::exit(binary_ipc::run_binary_ipc(&args));
    }

    eprintln!(
        "Usage:\n  tonband-clap-host --ipc-v2 --format clap --shm <id> --plugin <path> ...\n  tonband-clap-host --scan --format clap <plugin_path>"
    );
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use audio_engine::modules::plugin_host_common::DEFAULT_AUDIO_RATE_MOD_STRIDE;

    use crate::clap_events::{ClapInEvents, clap_in_events_get, clap_in_events_size};

    #[test]
    fn test_clap_events_chronological_sorting() {
        let note = clap_sys::events::clap_event_note {
            header: clap_sys::events::clap_event_header {
                size: std::mem::size_of::<clap_sys::events::clap_event_note>() as u32,
                time: 32,
                space_id: clap_sys::events::CLAP_CORE_EVENT_SPACE_ID,
                type_: clap_sys::events::CLAP_EVENT_NOTE_ON,
                flags: 0,
            },
            note_id: -1,
            port_index: 0,
            channel: 0,
            key: 60,
            velocity: 1.0,
        };

        let param = clap_sys::events::clap_event_param_value {
            header: clap_sys::events::clap_event_header {
                size: std::mem::size_of::<clap_sys::events::clap_event_param_value>() as u32,
                time: 16,
                space_id: clap_sys::events::CLAP_CORE_EVENT_SPACE_ID,
                type_: clap_sys::events::CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id: 1,
            cookie: std::ptr::null_mut(),
            note_id: -1,
            port_index: 0,
            channel: -1,
            key: -1,
            value: 0.5,
        };

        let mut events = ClapInEvents::with_preallocated_capacity();
        events.note_events.push(note);
        events.param_value_events.push(param);
        events.rebuild_sorted_headers();

        let in_events = clap_sys::events::clap_input_events {
            ctx: (&raw const events).cast_mut().cast(),
            size: Some(clap_in_events_size),
            get: Some(clap_in_events_get),
        };

        // SAFETY: Calling CLAP C ABI callbacks with valid initialized `in_events`.
        unsafe {
            assert_eq!(in_events.size.expect("size fn")(&raw const in_events), 2);
            let first = in_events.get.expect("get fn")(&raw const in_events, 0);
            assert_eq!((*first).time, 16);
            let second = in_events.get.expect("get fn")(&raw const in_events, 1);
            assert_eq!((*second).time, 32);
        }
    }

    #[test]
    fn test_clap_subblock_param_value_generation() {
        let stride = DEFAULT_AUDIO_RATE_MOD_STRIDE as usize;
        let ramp = [0.0f32, 0.25, 0.5, 0.75, 1.0];
        let frames = 32usize;
        let point_count = frames.div_ceil(stride).max(1);
        assert_eq!(point_count, 2);

        let mut param_events = Vec::new();
        for step in 0..point_count {
            let sample_offset = (step * stride).min(frames.saturating_sub(1));
            let val = f64::from(ramp[sample_offset.min(ramp.len() - 1)]);
            param_events.push(clap_sys::events::clap_event_param_value {
                header: clap_sys::events::clap_event_header {
                    size: std::mem::size_of::<clap_sys::events::clap_event_param_value>() as u32,
                    time: sample_offset as u32,
                    space_id: clap_sys::events::CLAP_CORE_EVENT_SPACE_ID,
                    type_: clap_sys::events::CLAP_EVENT_PARAM_VALUE,
                    flags: 0,
                },
                param_id: 10,
                cookie: std::ptr::null_mut(),
                note_id: -1,
                port_index: 0,
                channel: -1,
                key: -1,
                value: val,
            });
        }

        assert_eq!(param_events.len(), 2);
        assert_eq!(param_events[0].header.time, 0);
        assert_eq!(param_events[1].header.time, 16);
    }
}
