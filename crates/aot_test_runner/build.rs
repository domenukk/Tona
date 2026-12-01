use std::{env, path::PathBuf, process::Command};

fn main() {
    let out_dir = env::var("OUT_DIR").unwrap();
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();

    let input_json = PathBuf::from(&manifest_dir).join("test_patch.json");
    let output_c = PathBuf::from(&out_dir).join("patch.c");

    env::var("TARGET").unwrap();

    // We need to run tona-compiler. Since it's a binary in our workspace,
    // we can invoke `cargo run --bin tona-compiler -- input output target`
    let tona_compiler_manifest = PathBuf::from(&manifest_dir).join("../tona-compiler/Cargo.toml");
    let target_dir = PathBuf::from(&out_dir).join("tona_compiler_target");
    let mut cmd = Command::new("cargo");
    cmd.env("CARGO_TARGET_DIR", target_dir);
    cmd.env_remove("OUT_DIR");
    cmd.env_remove("TARGET");
    for (key, _) in std::env::vars() {
        if (key.starts_with("CARGO_TARGET_") && key != "CARGO_TARGET_DIR")
            || key == "RUSTFLAGS"
            || key == "CARGO_ENCODED_RUSTFLAGS"
            || key == "RUSTC_WRAPPER"
            || key == "RUSTC_WORKSPACE_WRAPPER"
        {
            cmd.env_remove(&key);
        }
    }
    let status = cmd
        .args([
            "run",
            "--manifest-path",
            tona_compiler_manifest.to_str().unwrap(),
            "--bin",
            "tona-compiler",
            "--",
            input_json.to_str().unwrap(),
            output_c.to_str().unwrap(),
            "c-fallback",
        ])
        .status()
        .expect("Failed to run tona-compiler");

    assert!(status.success(), "tona-compiler failed");

    cc::Build::new().file(&output_c).compile("patch");

    println!("cargo:rerun-if-changed=test_patch.json");
    println!("cargo:rerun-if-changed=../tona-compiler/src/main.rs");
}
