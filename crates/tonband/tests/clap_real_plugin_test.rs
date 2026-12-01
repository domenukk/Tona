#![cfg(all(feature = "std", feature = "all_modules"))]

mod harness;

use std::{env, path::PathBuf};

use harness::TestHarness;
use tonband::modules::clap_host::ClapNode;

const FRAMES: usize = 512;

fn get_dummy_clap_path() -> Option<String> {
    let mut manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.pop();
    manifest_dir.pop();

    #[cfg(target_os = "linux")]
    let lib_name = "libdummy_clap.so";
    #[cfg(target_os = "macos")]
    let lib_name = "libdummy_clap.dylib";
    #[cfg(target_os = "windows")]
    let lib_name = "dummy_clap.dll";

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let target_dir = env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".to_string());

    let profile_path = manifest_dir.join(&target_dir).join(profile).join(lib_name);
    if profile_path.exists() {
        return Some(profile_path.to_string_lossy().to_string());
    }

    let deps_path = manifest_dir
        .join(&target_dir)
        .join(profile)
        .join("deps")
        .join(lib_name);
    if deps_path.exists() {
        return Some(deps_path.to_string_lossy().to_string());
    }

    // Fallback to searching upwards
    let mut current = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        let dp = current.join("target").join(profile).join(lib_name);
        if dp.exists() {
            return Some(dp.to_string_lossy().to_string());
        }
        let dep_p = current
            .join("target")
            .join(profile)
            .join("deps")
            .join(lib_name);
        if dep_p.exists() {
            return Some(dep_p.to_string_lossy().to_string());
        }
        if let Some(parent) = current.parent() {
            current = parent.to_path_buf();
        } else {
            break;
        }
    }

    None
}

fn ensure_built() {
    static BUILD_ONCE: std::sync::Once = std::sync::Once::new();
    BUILD_ONCE.call_once(|| {
        let mut manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        manifest_dir.pop();
        manifest_dir.pop();

        if get_dummy_clap_path().is_none() {
            let mut args1 = vec!["build", "-p", "dummy_clap"];
            if !cfg!(debug_assertions) {
                args1.push("--release");
            }
            let status1 = std::process::Command::new("cargo")
                .current_dir(&manifest_dir)
                .args(args1)
                .status()
                .expect("Failed to run cargo build dummy_clap");
            assert!(status1.success(), "cargo build dummy_clap failed");
        }

        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let target_dir = env::var_os("CARGO_TARGET_DIR")
            .map_or_else(|| manifest_dir.join("target"), PathBuf::from);
        let daemon_bin = target_dir.join(profile).join("tonband-clap-host");
        let clap_host_manifest = manifest_dir.join("crates/tonband-clap-host/Cargo.toml");

        if !daemon_bin.is_file() && clap_host_manifest.exists() {
            let manifest_str = clap_host_manifest.to_string_lossy().to_string();
            let target_dir_str = target_dir.to_string_lossy().to_string();
            let mut args2 = vec![
                "build",
                "--manifest-path",
                &manifest_str,
                "--target-dir",
                &target_dir_str,
            ];
            if !cfg!(debug_assertions) {
                args2.push("--release");
            }
            let status2 = std::process::Command::new("cargo")
                .current_dir(&manifest_dir)
                .args(args2)
                .status()
                .expect("Failed to run cargo build tonband-clap-host");
            assert!(status2.success(), "cargo build tonband-clap-host failed");
        }
    });
}

#[test]
fn test_clap_produces_audio() {
    ensure_built();
    let Some(path) = get_dummy_clap_path() else {
        eprintln!(
            "Skipping: libdummy_clap not found at {:?}",
            get_dummy_clap_path()
        );
        return;
    };

    let mut node = ClapNode::new(&path);
    node.activate_impl(44_100.0, FRAMES);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let input_data = vec![0.0_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), FRAMES, "Output must have correct frame count");
    let has_signal = data.iter().any(|&x| x.abs() > 0.001);
    assert!(has_signal, "dummy_clap should produce non-silent audio");
}

#[test]
fn test_clap_various_buffer_sizes() {
    ensure_built();
    let Some(path) = get_dummy_clap_path() else {
        eprintln!("Skipping: libdummy_clap not found");
        return;
    };

    let mut node = ClapNode::new(&path);
    node.activate_impl(44_100.0, 2048);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let buffer_sizes = [32, 64, 128, 256, 512, 1024, 2048];
    for &size in &buffer_sizes {
        let input_data = vec![0.0_f32; size];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], size);
        let data = TestHarness::get_audio_data(&outputs[0]);
        let has_signal = data.iter().any(|&x| x.abs() > 0.001);
        assert!(
            has_signal,
            "dummy_clap should produce audio for buffer size {size}"
        );
    }
}

#[test]
fn test_clap_sandboxed_midi_note_triggering() {
    ensure_built();
    let Some(path) = get_dummy_clap_path() else {
        eprintln!("Skipping: libdummy_clap not found");
        return;
    };

    let mut node = ClapNode::new(&path);
    node.activate_impl(44_100.0, FRAMES);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    // 1. Send NoteOn for A4 (note 69)
    let note_on = tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 0.9,
        },
    };
    node.handle_midi_event_impl(note_on);

    let input_data = vec![0.0_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), FRAMES);
    assert!(data.iter().all(|x| x.is_finite()));
    let has_signal = data.iter().any(|&x| x.abs() > 0.001);
    assert!(has_signal, "CLAP should produce non-silent audio on NoteOn");

    // 2. Send NoteOff
    let note_off = tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOff {
            channel: 0,
            note: 69,
            velocity: 0.0,
        },
    };
    node.handle_midi_event_impl(note_off);

    let input_data2 = vec![0.0_f32; FRAMES];
    let input_buf2 = harness.create_audio(&input_data2, 1);
    let outputs2 = harness.process(&mut node, vec![input_buf2], FRAMES);
    let data2 = TestHarness::get_audio_data(&outputs2[0]);

    assert_eq!(data2.len(), FRAMES);
    assert!(data2.iter().all(|x| x.is_finite()));
    let is_silent = data2.iter().all(|&x| x.abs() < 1e-4);
    assert!(is_silent, "CLAP should be silent after NoteOff");
}
