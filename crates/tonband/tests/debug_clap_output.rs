// Quick test: verify the ClapNode process path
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
    let target_dir = env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".to_string());
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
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
    if get_dummy_clap_path().is_some() {
        return;
    }
    let mut manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.pop();
    manifest_dir.pop();
    let clap_host_manifest = manifest_dir.join("crates/tonband-clap-host/Cargo.toml");

    let mut args1 = vec!["build", "-p", "dummy_clap"];
    if !cfg!(debug_assertions) {
        args1.push("--release");
    }
    let status1 = std::process::Command::new("cargo")
        .args(args1)
        .status()
        .expect("Failed to run cargo build dummy_clap");
    assert!(status1.success(), "cargo build dummy_clap failed");

    if clap_host_manifest.exists() {
        let manifest_str = clap_host_manifest.to_string_lossy().to_string();
        let mut args2 = vec!["build", "--manifest-path", &manifest_str];
        if !cfg!(debug_assertions) {
            args2.push("--release");
        }
        let status2 = std::process::Command::new("cargo")
            .args(args2)
            .status()
            .expect("Failed to run cargo build tonband-clap-host");
        assert!(status2.success(), "cargo build tonband-clap-host failed");
    }
}

#[test]
fn debug_clap_output() {
    ensure_built();
    let Some(path) = get_dummy_clap_path() else {
        eprintln!("Skipping: libdummy_clap not found");
        return;
    };

    let mut node = ClapNode::new(&path);
    eprintln!(
        "ClapNode: pid={}, shm={}, has_rpc={}, has_mmap={}",
        node.daemon_pid,
        node.shm_name,
        node.rpc_tx.is_some(),
        node.mmap.is_some()
    );

    // Wait for activate response to be consumed
    node.activate_impl(44_100.0, FRAMES);
    std::thread::sleep(std::time::Duration::from_millis(200));

    // Drain the activate response from the channel
    if let Some(rx) = &node.rpc_rx {
        while let Ok(msg) = rx.try_recv() {
            eprintln!("Drained message: {msg:?}");
        }
    }

    // Now try to read SHM directly after process
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let input_data = vec![0.5_f32; FRAMES]; // non-zero input to see if passthrough works
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);

    eprintln!("Outputs count: {}", outputs.len());
    for (i, out) in outputs.iter().enumerate() {
        match out {
            tonband::graph::DataValue::Audio(buf) => {
                let raw = buf.as_raw();
                let first_5: Vec<f32> = raw.iter().take(5).copied().collect();
                let has_signal = raw.iter().any(|&x| x.abs() > 0.001);
                eprintln!(
                    "output[{}]: Audio, len={}, channels={}, silent={}, gain={}, has_signal={}, first_5={:?}",
                    i,
                    raw.len(),
                    buf.channels(),
                    buf.is_silent(),
                    buf.gain,
                    has_signal,
                    first_5
                );
            }
            other => eprintln!("output[{i}]: {other:?}"),
        }
    }

    // Also check if mmap has data
    if let Some(mmap) = &node.mmap {
        let _ptr = mmap.as_ptr();
        let shm_data: Vec<f32> = (0..5)
            .map(|i| {
                let offset = 16 + i * 4;
                let bytes = [
                    mmap[offset],
                    mmap[offset + 1],
                    mmap[offset + 2],
                    mmap[offset + 3],
                ];
                f32::from_ne_bytes(bytes)
            })
            .collect();
        eprintln!("SHM first 5 f32 values after process: {shm_data:?}");
    }

    // Direct assertion
    let data = TestHarness::get_audio_data(&outputs[0]);
    let has_signal = data.iter().any(|&x| x.abs() > 0.001);
    eprintln!("Final check: has_signal = {has_signal}");
    // Don't assert, just report
}
