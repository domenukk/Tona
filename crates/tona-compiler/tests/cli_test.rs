use std::{fs, process::Command};

use tempfile::tempdir_in;

#[test]
fn test_tona_compiler_cli() {
    let target_tmp = env!("CARGO_TARGET_TMPDIR");
    fs::create_dir_all(target_tmp).expect("create CARGO_TARGET_TMPDIR");
    let dir = tempdir_in(target_tmp).expect("create tempdir in CARGO_TARGET_TMPDIR");
    let input_path = dir.path().join("test_patch.json");
    let output_path = dir.path().join("output.o");

    let json_content = r#"{ "nodes": {}, "wires": [] }"#;
    fs::write(&input_path, json_content).unwrap();

    let bin_path = env!("CARGO_BIN_EXE_tona-compiler");
    let status = Command::new(bin_path)
        .args([
            input_path.to_str().unwrap(),
            output_path.to_str().unwrap(),
            "x86_64-unknown-linux-gnu",
        ])
        .status()
        .expect("Failed to execute tona-compiler");

    assert!(status.success());
    assert!(output_path.exists());
}
