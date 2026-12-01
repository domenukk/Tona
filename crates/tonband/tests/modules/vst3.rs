#![cfg(feature = "vst3")]
use tonband::modules::vst3::SandboxedVst3Node;

use crate::harness::TestHarness;

fn find_dummy_vst3() -> Option<std::path::PathBuf> {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    #[cfg(target_os = "linux")]
    let lib_name = "libdummy_vst3.so";
    #[cfg(target_os = "macos")]
    let lib_name = "libdummy_vst3.dylib";
    #[cfg(target_os = "windows")]
    let lib_name = "dummy_vst3.dll";

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let mut current = manifest_dir.as_path();
    loop {
        let p1 = current.join("target").join(profile).join(lib_name);
        if p1.exists() {
            return Some(p1);
        }
        let p2 = current
            .join("target")
            .join(profile)
            .join("deps")
            .join(lib_name);
        if p2.exists() {
            return Some(p2);
        }
        if let Some(parent) = current.parent() {
            current = parent;
        } else {
            break;
        }
    }
    None
}

fn find_daemon(daemon_name: &str) -> Option<std::path::PathBuf> {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target_dir = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".to_string());
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let standalone = manifest_dir
        .join("..")
        .join(daemon_name)
        .join("target")
        .join(profile)
        .join(daemon_name);
    if standalone.is_file() {
        return Some(standalone);
    }

    let mut current = manifest_dir.as_path();
    loop {
        let p1 = current.join(&target_dir).join(profile).join(daemon_name);
        if p1.is_file() {
            return Some(p1);
        }
        let p2 = current.join("target").join(profile).join(daemon_name);
        if p2.is_file() {
            return Some(p2);
        }
        if let Some(parent) = current.parent() {
            current = parent;
        } else {
            break;
        }
    }
    None
}

static BUILD_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ensure_built(with_plugin: bool) {
    let _guard = BUILD_MUTEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let daemon_exists = find_daemon("tonband-plugin-host").is_some();
    let plugin_exists = !with_plugin || find_dummy_vst3().is_some();
    if daemon_exists && plugin_exists {
        return;
    }
    if !daemon_exists {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let manifest_path = manifest_dir.join("../tonband-plugin-host/Cargo.toml");
        let manifest_path_str = manifest_path.to_string_lossy().to_string();
        let mut daemon_args = vec!["build", "--manifest-path", &manifest_path_str];
        if !cfg!(debug_assertions) {
            daemon_args.push("--release");
        }
        let status = std::process::Command::new("cargo")
            .args(daemon_args)
            .status()
            .expect("Failed to run cargo build for tonband-plugin-host");
        assert!(
            status.success(),
            "cargo build for tonband-plugin-host failed"
        );
    }
    if with_plugin && !plugin_exists {
        let mut plugin_args = vec!["build", "-p", "dummy_vst3"];
        if !cfg!(debug_assertions) {
            plugin_args.push("--release");
        }
        let status = std::process::Command::new("cargo")
            .args(plugin_args)
            .status()
            .expect("Failed to run cargo build for dummy_vst3");
        assert!(status.success(), "cargo build for dummy_vst3 failed");
    }
}

#[test]
fn test_vst3_node_sandboxing_memory_mapping() {
    use tonband::modules::plugin_host_common::{PluginFormat, PluginHostSpawnConfig};

    const LOOPBACK_SPEC: &str = "tona-loopback-test";
    const SAMPLE_RATE_HZ: f32 = 44_100.0;
    const MAX_BLOCK_FRAMES: usize = 4_096;
    const LOOPBACK_PARAM_GAIN: u32 = 0;
    const EXPECTED_GAIN: f32 = 0.5;

    ensure_built(false);
    let daemon_path =
        find_daemon("tonband-plugin-host").expect("locate built tonband-plugin-host daemon");

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE_HZ);
    let mut node = SandboxedVst3Node::spawn_with_config(PluginHostSpawnConfig::new(
        PluginFormat::Vst3,
        daemon_path,
        LOOPBACK_SPEC,
        SAMPLE_RATE_HZ,
        MAX_BLOCK_FRAMES,
    ))
    .expect("spawn SandboxedVst3Node over shared memory");
    node.pending_param_values
        .push((LOOPBACK_PARAM_GAIN, f64::from(EXPECTED_GAIN)));

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &sample) in data.iter().enumerate().take(frames) {
        let expected = input_data[i] * EXPECTED_GAIN;
        assert!(
            (sample - expected).abs() < 1e-5,
            "Vst3Node should apply 0.5 gain scaling via Shared Memory daemon. Expected {expected}, got {sample}",
        );
    }
}

#[test]
fn test_vst3_node_actual_plugin() {
    ensure_built(true);

    let plugin_path = find_dummy_vst3().expect("Failed to locate built libdummy_vst3");
    let mut node = SandboxedVst3Node::new(plugin_path.to_string_lossy().to_string());
    let mut harness = TestHarness::new();

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);

    let all_zeros = data.iter().all(|&x| x == 0.0);
    assert!(!all_zeros, "Output should not be silent");

    let non_zero_samples: Vec<(usize, &f32)> = input_data
        .iter()
        .enumerate()
        .filter(|(_, x)| x.abs() > 0.1)
        .collect();
    assert_ne!(non_zero_samples.len(), 0);
    let matches_unscaled_input = non_zero_samples
        .iter()
        .all(|&(i, x)| (data[i] - x).abs() < 1e-5);
    assert!(
        !matches_unscaled_input,
        "Output should be processed (dummy VST3 scales by 0.5), not raw input"
    );
}

#[test]
fn test_vst3_node_ipc_latency_and_stability() {
    ensure_built(false);

    let mut harness = TestHarness::new();
    let mut node = SandboxedVst3Node::default();

    let frames = 512;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();
    let num_iterations = 1000;

    let start = std::time::Instant::now();
    for _ in 0..num_iterations {
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);
        assert_eq!(data.len(), frames);
    }
    let elapsed = start.elapsed();
    let time_per_block = elapsed / num_iterations;

    // Low latency check: Processing a block over IPC should be fast.
    // Allow a few milliseconds max per block to be considered "low latency".
    assert!(
        time_per_block < std::time::Duration::from_millis(5),
        "IPC overhead too high: {time_per_block:?}"
    );
}
