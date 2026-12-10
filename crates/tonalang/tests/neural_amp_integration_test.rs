//! End-to-end integration tests for `NeuralAmp` / `.nam(...)` across `tonalang` evaluation,
//! inline FX chain syntax, standalone constructors, in-memory workspace hydration (WASM parity),
//! disk resolution, and `.tona` v3 bundle round-tripping.

use std::collections::BTreeMap;

use tonalang::{
    compile,
    lens::{is_workspace_nam_model_key, resolve_compiled_graph_patches_in_memory},
    runtime::AudioRuntime,
    workspace::{
        ProjectManifest,
        project_tree::{
            ProjectTreeSnapshot, package_project_tree_zip, read_project_tree_from_dir,
            unpack_project_tree_zip, write_project_tree_to_dir,
        },
    },
};

const GAIN_LINEAR_NAM: &str = r#"{
    "version": "0.5.4",
    "sample_rate": 48000,
    "metadata": {
        "name": "Clean Half-Gain Capture",
        "loudness": -18.0
    },
    "architecture": "Linear",
    "config": { "receptive_field": 1, "bias": false },
    "weights": [0.5]
}"#;

#[test]
fn inline_nam_chain_and_standalone_constructor_render_from_workspace_and_disk() {
    let script = r#"
bpm: 120
guitar = PolySynth(waveform: #saw, cutoff: 4khz, gain: 0.6)
    .nam("models/clean_half.nam", input_gain: 0db, bass: 1.5db, oversample: #2x, dc_block: 0)

mix {
    guitar 0db
}

#loop 1bar {
    guitar [C3:1/4 E3:1/4 G3:1/4 B3:1/4]
}

song { #loop }
"#;

    let compiled = compile(script);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "unexpected diagnostics: {errors:?}");
    let mut graph = compiled.graph.expect("compiled graph");

    let mut ws = BTreeMap::new();
    ws.insert(
        String::from("models/clean_half.nam"),
        String::from(GAIN_LINEAR_NAM),
    );
    resolve_compiled_graph_patches_in_memory(&mut graph, &ws);

    let nam_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "NeuralAmp")
        .expect("expected NeuralAmp node in compiled graph");
    assert_eq!(
        nam_node.params.get("model_path").and_then(|v| v.as_str()),
        Some("models/clean_half.nam")
    );
    assert!(
        nam_node
            .params
            .get("nam_json")
            .and_then(|v| v.as_str())
            .is_some(),
        "expected nam_json hydrated for zero-I/O WASM AudioWorklet"
    );

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.set_workspace_patch_file(
        String::from("models/clean_half.nam"),
        String::from(GAIN_LINEAR_NAM),
    );
    runtime.load_graph(graph, false);
    runtime.play();
    let mut buf = vec![0.0_f32; 4096 * 2];
    runtime.render_interleaved_into(&mut buf);
    let peak = buf.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.01 && peak.is_finite(),
        "expected audible finite NeuralAmp output, got peak={peak}"
    );

    // Confirm `GAIN_LINEAR_NAM` (weight 0.5) actually attenuates vs dry `mix: 0`.
    let dry_script = script.replace("dc_block: 0)", "dc_block: 0, mix: 0)");
    let mut rt_dry = AudioRuntime::from_script(&dry_script, 48_000.0).expect("dry from_script");
    rt_dry.play();
    let mut buf_dry = vec![0.0_f32; 4096 * 2];
    rt_dry.render_interleaved_into(&mut buf_dry);
    let dry_peak = buf_dry.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        dry_peak > peak * 1.3,
        "expected 0.5x .nam capture to attenuate signal vs dry (wet_peak={peak}, dry_peak={dry_peak})"
    );

    // Also verify standalone constructor + disk path resolution.
    let tmp = tempfile::tempdir().expect("tempdir");
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).expect("mkdir models");
    let nam_disk = models_dir.join("disk_capture.nam");
    std::fs::write(&nam_disk, GAIN_LINEAR_NAM).expect("write .nam");

    let standalone_script = format!(
        r#"
bpm: 120
src = PolySynth(waveform: #saw, gain: 0.5)
amp = NeuralAmp("{}")
src -> amp -> out
#bar 1bar {{
    src [A2:1/2 E3:1/2]
}}
song {{ #bar }}
"#,
        nam_disk.to_string_lossy().replace('\\', "/")
    );
    let mut rt_disk = AudioRuntime::from_script(&standalone_script, 48_000.0).expect("from_script");
    rt_disk.play();
    let mut buf_disk = vec![0.0_f32; 2048 * 2];
    rt_disk.render_interleaved_into(&mut buf_disk);
    assert!(buf_disk.iter().any(|&s| s.abs() > 0.005));
}

#[test]
fn nam_model_key_validation_and_v3_bundle_roundtrip() {
    assert!(is_workspace_nam_model_key("models/clean_combo.nam"));
    assert!(is_workspace_nam_model_key("amps/crunch.NAM"));
    assert!(!is_workspace_nam_model_key("../escape.nam"));
    assert!(!is_workspace_nam_model_key("/abs/model.nam"));
    assert!(!is_workspace_nam_model_key("models/foo.wav"));

    let mut patch_files = BTreeMap::new();
    patch_files.insert(
        String::from("models/clean_half.nam"),
        String::from(GAIN_LINEAR_NAM),
    );
    let snapshot = ProjectTreeSnapshot {
        root_dir_name: String::from("nam_test"),
        manifest_json: serde_json::to_string(&ProjectManifest::new_starter("NAM Test", 120.0))
            .expect("manifest"),
        main_source: String::from("bpm: 120\n"),
        track_files: BTreeMap::new(),
        patch_files,
        samples: BTreeMap::new(),
    };
    let zip_bytes = package_project_tree_zip(&snapshot).expect("pack zip");
    let unpacked = unpack_project_tree_zip(&zip_bytes).expect("unpack zip");
    assert_eq!(
        unpacked
            .patch_files
            .get("models/clean_half.nam")
            .map(String::as_str),
        Some(GAIN_LINEAR_NAM)
    );
    let tmp = tempfile::tempdir().expect("tempdir");
    write_project_tree_to_dir(&snapshot, tmp.path()).expect("write dir");
    let from_dir = read_project_tree_from_dir(tmp.path()).expect("read dir");
    assert_eq!(
        from_dir
            .patch_files
            .get("models/clean_half.nam")
            .map(String::as_str),
        Some(GAIN_LINEAR_NAM)
    );
}

#[test]
fn bundled_assets_models_resolve_and_render_via_tonalang() {
    let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();
    for file_name in [
        "studio_cab_lowpass.nam",
        "warm_tube_clean.nam",
        "smooth_overdrive_lstm.nam",
        "adaptive_crunch_slimmable.nam",
    ] {
        let resolved =
            tonalang::asset_resolver::resolve_relative_model_path(file_name, Some(&repo_root))
                .unwrap_or_else(|searched| {
                    panic!("could not resolve bundled {file_name}: {searched:?}")
                })
                .replace('\\', "/");
        let script = format!(
            r#"
bpm: 120
guitar = PolySynth(waveform: #saw, cutoff: 3khz, gain: 0.6)
    .nam("{resolved}", drive: 2db, oversample: #1x)
mix {{ guitar 0db }}
#bar 1bar {{ guitar [A2:1/4 E3:1/4 A3:1/4 C#4:1/4] }}
song {{ #bar }}
"#
        );
        let mut rt = AudioRuntime::from_script(&script, 48_000.0)
            .unwrap_or_else(|errs| panic!("failed compiling {file_name}: {errs:?}"));
        rt.play();
        let mut buf = vec![0.0_f32; 2048 * 2];
        rt.render_interleaved_into(&mut buf);
        let peak = buf.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak.is_finite() && peak > 0.01,
            "bundled {file_name} produced invalid peak={peak}"
        );
    }
}

#[cfg(feature = "server")]
#[test]
fn nested_models_subdir_nam_persists_and_reloads_across_studio_restart() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let nested_key = "models/amps/sub_clean.nam";
    let script = r#"
bpm: 120
guitar = PolySynth(waveform: #saw, gain: 0.6).nam("models/amps/sub_clean.nam", dc_block: 0)
mix { guitar 0db }
#bar 1bar { guitar [C3:1/4 E3:1/4 G3:1/4 B3:1/4] }
song { #bar }
"#;
    let mut ws_files = BTreeMap::new();
    ws_files.insert(String::from(nested_key), String::from(GAIN_LINEAR_NAM));

    let instance = tonalang::ffi::TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf())
        .expect("open studio instance");
    let resp = instance.execute_command(tonalang::ffi::StudioBridgeRequest::LoadScriptWithFiles {
        code: String::from(script),
        quantized: false,
        workspace_files: ws_files,
        is_project_switch: true,
    });
    assert!(matches!(
        resp,
        tonalang::ffi::StudioBridgeResponse::DocumentUpdated { .. }
    ));
    assert!(
        tmp.path().join("workspace").join(nested_key).is_file(),
        "expected nested .nam sidecar written under workspace/models/amps/"
    );
    drop(instance);

    // Reload fresh studio instance over the same storage directory and verify the nested .nam
    // sidecar is reloaded and actively attenuates audio vs dry mix: 0.
    let reloaded = tonalang::ffi::TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf())
        .expect("reload studio instance");
    let (_, wet_l, _) = reloaded
        .render_source_with_session_samples(None, 0.25)
        .expect("wet render after reload");
    let dry_script = script.replace("dc_block: 0)", "dc_block: 0, mix: 0)");
    let (_, dry_l, _) = reloaded
        .render_source_with_session_samples(Some(&dry_script), 0.25)
        .expect("dry render after reload");
    let wet_peak = wet_l.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
    let dry_peak = dry_l.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
    assert!(
        wet_peak > 0.01 && dry_peak > wet_peak * 1.3,
        "expected reloaded nested .nam (0.5x) to attenuate audio (wet={wet_peak}, dry={dry_peak})"
    );
}
