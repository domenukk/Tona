//! Out-of-process macOS `CoreAudio` `AudioUnit` (`AU`) host daemon speaking binary SHM v2 +
//! dual `KernelEventPair` and isolated `--scan --format au <plugin_path>` metadata probing.

mod au_backend;
mod binary_ipc;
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
            eprintln!("Usage: tonband-au-host --scan --format au <plugin_path>");
            std::process::exit(2);
        };
        std::process::exit(scan::run_scan(&plugin_path));
    }

    if args.iter().any(|a| a == CLI_ARG_IPC_V2) {
        std::process::exit(binary_ipc::run_binary_ipc(&args));
    }

    eprintln!(
        "Usage:\n  tonband-au-host --ipc-v2 --format au --shm <id> --plugin <spec> ...\n  tonband-au-host --scan --format au <plugin_path>"
    );
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use audio_engine::shm::ShmRingBuffer;
    use tonband_daemon_common::MAX_CHANNELS;

    use crate::au_backend::{
        K_AUDIO_UNIT_PROPERTY_CLASS_INFO, audio_buffer_list_u64_words, parse_component_spec,
        shared_shm_header, take_and_advance_sample_time,
    };

    #[test]
    fn class_info_selector_matches_apple_coreaudio_zero() {
        assert_eq!(K_AUDIO_UNIT_PROPERTY_CLASS_INFO, 0);
    }

    #[test]
    fn abl_u64_backing_is_8_byte_aligned_and_covers_all_channels() {
        let abl_hdr = 24_usize;
        let audio_buf = 16_usize;
        for ch in 1..=MAX_CHANNELS {
            let words = audio_buffer_list_u64_words(abl_hdr, audio_buf, ch);
            let backing = vec![0_u64; words];
            assert_eq!(
                backing.as_ptr().align_offset(std::mem::align_of::<u64>()),
                0
            );
            let required = abl_hdr + (ch - 1) * audio_buf;
            assert!(backing.len() * std::mem::size_of::<u64>() >= required);
        }
    }

    #[test]
    fn sample_time_advances_monotonically_per_block() {
        let mut st = 0.0_f64;
        assert_eq!(take_and_advance_sample_time(&mut st, 256), 0.0);
        assert_eq!(take_and_advance_sample_time(&mut st, 256), 256.0);
        assert_eq!(take_and_advance_sample_time(&mut st, 512), 512.0);
        assert_eq!(st, 1024.0);
    }

    #[test]
    fn shared_shm_header_updates_tail_atomically_without_mut_alias() {
        let mmap =
            ShmRingBuffer::create("tona_au_test", 64 * 1024).expect("create test SHM buffer");
        // SAFETY: Newly created SHM mapping is >= SHM_HEADER_SIZE and page-aligned.
        let header = unsafe { shared_shm_header(&mmap) };
        header.head.store(0, Ordering::Relaxed);
        header.tail.store(512, Ordering::Release);
        assert_eq!(header.tail.load(Ordering::Acquire), 512);
    }

    #[test]
    fn component_spec_parses_fourcc_and_decimal() {
        let parsed_fourcc = parse_component_spec("aufx:dely:appl").expect("fourcc spec");
        assert_eq!(parsed_fourcc.0, u32::from_be_bytes(*b"aufx"));
        assert_eq!(parsed_fourcc.1, u32::from_be_bytes(*b"dely"));
        assert_eq!(parsed_fourcc.2, u32::from_be_bytes(*b"appl"));
        let parsed_dec = parse_component_spec("1:2:3").expect("decimal spec");
        assert_eq!(parsed_dec, (1, 2, 3));
        assert!(parse_component_spec("invalid").is_err());
    }
}
