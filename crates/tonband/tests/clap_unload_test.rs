#![cfg(all(feature = "std", feature = "all_modules"))]

use std::path::PathBuf;

use tonband::modules::clap_host::ClapNode;

fn ensure_built() {
    if get_test_plugin_path().is_some() {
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
        let target_dir = manifest_dir.join("target");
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
            .args(args2)
            .status()
            .expect("Failed to run cargo build tonband-clap-host");
        assert!(status2.success(), "cargo build tonband-clap-host failed");
    }
}

fn get_test_plugin_path() -> Option<String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut current = manifest_dir.as_path();

    // Extensions differ by platform
    #[cfg(target_os = "windows")]
    let lib_names = ["dummy_clap.dll", "tonarack.dll"];
    #[cfg(target_os = "macos")]
    let lib_names = ["libdummy_clap.dylib", "libtonarack.dylib"];
    #[cfg(target_os = "linux")]
    let lib_names = ["libdummy_clap.so", "libtonarack.so"];

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    // Honor CARGO_TARGET_DIR (out-of-tree / CI builds) BEFORE the manifest-relative walk.
    // `ensure_built` runs `cargo build -p dummy_clap` with no `--target-dir`, so the artifact
    // lands under `$CARGO_TARGET_DIR/<profile>/deps` when the env var is set.
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for lib_name in &lib_names {
            let deps = base.join(profile).join("deps").join(lib_name);
            if deps.exists() {
                return Some(deps.to_string_lossy().to_string());
            }
            let flat = base.join(profile).join(lib_name);
            if flat.exists() {
                return Some(flat.to_string_lossy().to_string());
            }
        }
    }

    loop {
        for lib_name in &lib_names {
            // Try debug/deps first
            let target_path = current
                .join("target")
                .join(profile)
                .join("deps")
                .join(lib_name);
            if target_path.exists() {
                return Some(target_path.to_string_lossy().to_string());
            }

            // Try just target debug
            let debug_path = current.join("target").join(profile).join(lib_name);
            if debug_path.exists() {
                return Some(debug_path.to_string_lossy().to_string());
            }
        }

        if let Some(parent) = current.parent() {
            current = parent;
        } else {
            break;
        }
    }
    None
}

#[test]
fn test_safe_plugin_unloading_and_reloading() {
    ensure_built();
    let path = get_test_plugin_path().expect("Could not find test plugin binary for testing");

    let mut successful_cycles = 0;
    for i in 0..5 {
        println!("Loading plugin iter {i}...");
        let node = ClapNode::new(&path);

        // At this point the plugin is loaded and initialized.
        // We explicitly drop it.
        println!("Unloading plugin iter {i}...");
        drop(node);

        // If the drop implementation is correct, it will call destroy, and then libloading drops the dll.
        // If there's a memory leak or hanging thread, the test might hang or segfault here or on reload.
        successful_cycles += 1;
    }
    assert_eq!(
        successful_cycles, 5,
        "Expected 5 successful load/unload cycles"
    );
}
