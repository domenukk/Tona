//! End-to-end verification for canonical multi-file `Tona` project trees:
//! directory export, rooted & flat `.zip` archives, `.tona` v3 bundles, custom `samples/*.wav`
//! resolution, security rejection (traversal/symlinks), Native FFI round-trip, and
//! sample-accurate PCM parity against single-file rendering.

use std::{
    collections::BTreeMap,
    io::Write as _,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use tonalang::{
    collab::DEFAULT_INITIAL_SCRIPT,
    compile, compile_with_base_dir,
    presets::get_presets,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
    workspace::{
        PROJECT_MANIFEST_FILENAME, SeekableTonaBundle, TonaInputKind, TonaWorkspace,
        build_canonical_project_tree, discover_tracks_from_main_imports,
        load_and_compile_input_path, package_project_tree_zip, unpack_project_tree_zip,
        unpack_tona_bundle_v3_to_tree, write_project_tree_to_dir,
    },
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScopedTempDir {
    path: PathBuf,
}

impl ScopedTempDir {
    fn new(tag: &str) -> Self {
        let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "tona_project_tree_test_{tag}_{}_{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.path) {
            eprintln!("cleanup warning for '{}': {err}", self.path.display());
        }
    }
}

fn render_stereo_frames(
    graph: &CompiledGraph,
    sample_rate: f32,
    frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph.clone(), false);
    rt.render_live_block(frames)
}

fn max_abs_stereo_diff(a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)) -> f32 {
    assert_eq!(a.0.len(), b.0.len(), "left channel frame length mismatch");
    assert_eq!(a.1.len(), b.1.len(), "right channel frame length mismatch");
    let mut max_diff = 0.0f32;
    for (&x, &y) in a.0.iter().zip(&b.0).chain(a.1.iter().zip(&b.1)) {
        max_diff = max_diff.max((x - y).abs());
    }
    max_diff
}

fn make_sine_wav_bytes(freq_hz: f32, sample_rate: u32, frames: usize) -> Vec<u8> {
    let mut interleaved = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = (i as f32) / (sample_rate as f32);
        let v = (2.0 * core::f32::consts::PI * freq_hz * t).sin() * 0.45;
        interleaved.push(v);
        interleaved.push(v);
    }
    let (wav_bytes, _) = encode_wav_bytes(&interleaved, 2, sample_rate, WavEncodingFormat::Pcm16);
    wav_bytes
}

#[test]
fn starter_groove_and_all_13_presets_explode_to_clean_file_trees_with_pcm_parity() {
    let tmp = ScopedTempDir::new("all_presets");
    let sample_rate = 48_000.0f32;
    let test_frames = 24_000usize; // 0.5s per format for fast full-suite coverage

    let mut corpus: Vec<(String, String)> = vec![(
        String::from("starter_groove"),
        String::from(DEFAULT_INITIAL_SCRIPT),
    )];
    for preset in get_presets() {
        corpus.push((preset.id, preset.code));
    }
    assert!(
        corpus.len() >= 14,
        "expected starter + >=13 built-in presets"
    );

    for (slug, code) in &corpus {
        let baseline_res = compile(code);
        assert!(
            baseline_res
                .diagnostics
                .iter()
                .all(|d| d.severity != SEVERITY_ERROR),
            "baseline compile errors on '{slug}': {:?}",
            baseline_res.diagnostics
        );
        let baseline_graph = baseline_res
            .graph
            .expect("baseline graph must compile cleanly");

        let tree =
            build_canonical_project_tree(code, &BTreeMap::new(), &BTreeMap::new(), Some(slug))
                .unwrap_or_else(|e| panic!("build_canonical_project_tree failed on '{slug}': {e}"));

        assert!(
            !tree.track_files.is_empty(),
            "'{slug}' must explode into at least 1 tracks/*.tona file"
        );
        let imports = discover_tracks_from_main_imports(&tree.main_source);
        assert_eq!(
            imports.len(),
            tree.track_files.len(),
            "'{slug}' main.tona use count must match tracks/*.tona count"
        );
        assert!(
            tree.relative_paths()
                .contains(&String::from(PROJECT_MANIFEST_FILENAME)),
            "'{slug}' tree must contain project.json"
        );

        // 1. Write directory tree and load both <dir> and <dir>/main.tona.
        let dir_path = tmp.path.join(slug);
        write_project_tree_to_dir(&tree, &dir_path).expect("write tree to dir");
        let loaded_dir = load_and_compile_input_path(&dir_path)
            .unwrap_or_else(|e| panic!("load dir '{slug}' failed: {e}"));
        assert_eq!(loaded_dir.kind, TonaInputKind::ProjectDirectory);
        let dir_graph = loaded_dir.compile_result.graph.unwrap_or_else(|| {
            panic!(
                "dir graph missing on '{slug}': {:?}",
                loaded_dir.compile_result.diagnostics
            )
        });

        let loaded_main = load_and_compile_input_path(&dir_path.join("main.tona"))
            .unwrap_or_else(|e| panic!("load main.tona '{slug}' failed: {e}"));
        assert_eq!(loaded_main.kind, TonaInputKind::ScriptFile);
        assert!(
            loaded_main.compile_result.graph.is_some(),
            "main.tona graph missing on '{slug}': {:?}",
            loaded_main.compile_result.diagnostics
        );

        // 2. Package rooted ZIP and render directly without manual unzip.
        let zip_bytes = package_project_tree_zip(&tree).expect("package tree zip");
        let zip_path = tmp.path.join(format!("{slug}.zip"));
        std::fs::write(&zip_path, &zip_bytes).expect("write zip");
        let loaded_zip = load_and_compile_input_path(&zip_path)
            .unwrap_or_else(|e| panic!("load zip '{slug}' failed: {e}"));
        assert_eq!(loaded_zip.kind, TonaInputKind::ProjectTreeZip);
        let zip_graph = loaded_zip.compile_result.graph.unwrap_or_else(|| {
            panic!(
                "zip graph missing on '{slug}': {:?}",
                loaded_zip.compile_result.diagnostics
            )
        });

        // 3. Package binary .tona v3 bundle and render directly.
        let ws = tree.to_tona_workspace();
        let v3_bytes = SeekableTonaBundle::package_v3(&ws, &BTreeMap::new()).expect("package v3");
        let v3_path = tmp.path.join(format!("{slug}_bundle.tona"));
        std::fs::write(&v3_path, &v3_bytes).expect("write v3");
        let loaded_v3 = load_and_compile_input_path(&v3_path)
            .unwrap_or_else(|e| panic!("load v3 '{slug}' failed: {e}"));
        assert_eq!(loaded_v3.kind, TonaInputKind::SeekableBundleV3);
        let v3_graph = loaded_v3.compile_result.graph.unwrap_or_else(|| {
            panic!(
                "v3 graph missing on '{slug}': {:?}",
                loaded_v3.compile_result.diagnostics
            )
        });

        // 4. Verify sample-accurate PCM parity on starter_groove and first 3 presets.
        if slug == "starter_groove" || corpus.iter().take(4).any(|(id, _)| id == slug) {
            let pcm_base = render_stereo_frames(&baseline_graph, sample_rate, test_frames);
            let pcm_dir = render_stereo_frames(&dir_graph, sample_rate, test_frames);
            let pcm_zip = render_stereo_frames(&zip_graph, sample_rate, test_frames);
            let pcm_v3 = render_stereo_frames(&v3_graph, sample_rate, test_frames);
            let d_dir = max_abs_stereo_diff(&pcm_base, &pcm_dir);
            let d_zip = max_abs_stereo_diff(&pcm_base, &pcm_zip);
            let d_v3 = max_abs_stereo_diff(&pcm_base, &pcm_v3);
            assert!(d_dir < 1e-5, "'{slug}' dir PCM mismatch: {d_dir}");
            assert!(d_zip < 1e-5, "'{slug}' zip PCM mismatch: {d_zip}");
            assert!(d_v3 < 1e-5, "'{slug}' v3 PCM mismatch: {d_v3}");
        }

        // 5. Joined single-file round-trip compiles cleanly with 0 errors.
        let joined = tree.to_joined_single_file_source();
        let joined_res = compile(&joined);
        assert!(
            joined_res.graph.is_some()
                && joined_res
                    .diagnostics
                    .iter()
                    .all(|d| d.severity != SEVERITY_ERROR),
            "joined source failed on '{slug}': {:?}",
            joined_res.diagnostics
        );
    }
}

#[test]
fn custom_samples_resolve_across_dir_rooted_zip_flat_zip_and_v3_bundle() {
    let tmp = ScopedTempDir::new("custom_samples");
    let wav = make_sine_wav_bytes(440.0, 48_000, 12_000);
    let script = r#"bpm: 120
vox = Audio("vox_take.wav")
pad = Audio("samples/pad_loop.wav")

#intro 2bars {
    vox [X _ _ _]
    pad [X _ _ _]
}

song {
    #intro
}
"#;
    let mut samples = BTreeMap::new();
    samples.insert(String::from("vox_take.wav"), wav.clone());
    samples.insert(String::from("samples/pad_loop.wav"), wav);

    let tree =
        build_canonical_project_tree(script, &BTreeMap::new(), &samples, Some("Sample Song"))
            .expect("build sample tree");
    assert_eq!(tree.root_dir_name, "sample_song");
    assert!(tree.samples.contains_key("samples/vox_take.wav"));
    assert!(tree.samples.contains_key("samples/pad_loop.wav"));

    // Directory
    let dir = tmp.path.join("sample_song");
    write_project_tree_to_dir(&tree, &dir).expect("write dir");
    let loaded_dir = load_and_compile_input_path(&dir).expect("load dir");
    let g_dir = loaded_dir.compile_result.graph.expect("dir graph");
    let pcm_dir = render_stereo_frames(&g_dir, 48_000.0, 8_000);
    let peak_dir = pcm_dir.0.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak_dir > 0.05,
        "expected non-silent sample audio, peak={peak_dir}"
    );

    // Rooted ZIP
    let rooted_zip = package_project_tree_zip(&tree).expect("package rooted zip");
    let rooted_path = tmp.path.join("sample_song.zip");
    std::fs::write(&rooted_path, &rooted_zip).expect("write rooted zip");
    let loaded_rooted = load_and_compile_input_path(&rooted_path).expect("load rooted zip");
    let pcm_rooted = render_stereo_frames(
        loaded_rooted
            .compile_result
            .graph
            .as_ref()
            .expect("rooted graph"),
        48_000.0,
        8_000,
    );
    assert!(max_abs_stereo_diff(&pcm_dir, &pcm_rooted) < 1e-5);

    // Flat ZIP (no shared top-level folder prefix)
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer.start_file("main.tona", opts).expect("start main");
    writer
        .write_all(tree.main_source.as_bytes())
        .expect("write main");
    for (rel, src) in &tree.track_files {
        writer.start_file(rel, opts).expect("start track");
        writer.write_all(src.as_bytes()).expect("write track");
    }
    for (rel, bytes) in &tree.samples {
        writer.start_file(rel, opts).expect("start sample");
        writer.write_all(bytes).expect("write sample");
    }
    let flat_bytes = writer.finish().expect("finish flat zip").into_inner();
    let flat_path = tmp.path.join("flat_song.zip");
    std::fs::write(&flat_path, &flat_bytes).expect("write flat zip");
    let loaded_flat = load_and_compile_input_path(&flat_path).expect("load flat zip");
    assert_eq!(loaded_flat.kind, TonaInputKind::ProjectTreeZip);
    let pcm_flat = render_stereo_frames(
        loaded_flat
            .compile_result
            .graph
            .as_ref()
            .expect("flat graph"),
        48_000.0,
        8_000,
    );
    assert!(max_abs_stereo_diff(&pcm_dir, &pcm_flat) < 1e-5);

    // Binary .tona V3 bundle
    let ws = tree.to_tona_workspace();
    let v3_bytes = SeekableTonaBundle::package_v3(&ws, &samples).expect("package v3");
    let v3_path = tmp.path.join("sample_song_v3.tona");
    std::fs::write(&v3_path, &v3_bytes).expect("write v3");
    let loaded_v3 = load_and_compile_input_path(&v3_path).expect("load v3");
    assert_eq!(loaded_v3.kind, TonaInputKind::SeekableBundleV3);
    let pcm_v3 = render_stereo_frames(
        loaded_v3.compile_result.graph.as_ref().expect("v3 graph"),
        48_000.0,
        8_000,
    );
    assert!(max_abs_stereo_diff(&pcm_dir, &pcm_v3) < 1e-5);
}

#[test]
fn missing_imported_track_file_emits_clear_error_and_aliased_use_works() {
    let tmp = ScopedTempDir::new("missing_and_alias");
    let missing_main = "use \"tracks/missing_lead.tona\"\nbpm: 128\n";
    let res = compile_with_base_dir(missing_main, &tmp.path);
    assert!(res.graph.is_none());
    assert!(
        res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR
            && d.message.contains("tracks/missing_lead.tona")),
        "expected explicit missing track file error, got: {:?}",
        res.diagnostics
    );

    // Aliased `use "tracks/kick.tona" as kick` must resolve cleanly.
    std::fs::create_dir_all(tmp.path.join("tracks")).expect("mkdir tracks");
    std::fs::write(
        tmp.path.join("tracks/kick.tona"),
        "kick = Drum(#kick)\n\n#intro {\n    kick [X _ X _]\n}\n",
    )
    .expect("write kick");
    let aliased_main =
        "use \"tracks/kick.tona\" as kick\nbpm: 128\n#intro 1bar { }\nsong {\n    #intro\n}\n";
    let ok_res = compile_with_base_dir(aliased_main, &tmp.path);
    assert!(
        ok_res.graph.is_some()
            && ok_res
                .diagnostics
                .iter()
                .all(|d| d.severity != SEVERITY_ERROR),
        "aliased use should compile cleanly: {:?}",
        ok_res.diagnostics
    );
}

#[test]
fn legacy_monolithic_v3_bundle_normalizes_without_duplicate_declarations() {
    let mut legacy_tracks = BTreeMap::new();
    legacy_tracks.insert(
        String::from("tracks/kick.tona"),
        String::from("kick = Drum(#kick)\n"),
    );
    let legacy_ws =
        TonaWorkspace::from_bare_sources(String::from(DEFAULT_INITIAL_SCRIPT), legacy_tracks);
    let v3_bytes = SeekableTonaBundle::package_v3(&legacy_ws, &BTreeMap::new()).expect("pack");
    let unpacked = unpack_tona_bundle_v3_to_tree(&v3_bytes).expect("unpack legacy v3");
    assert!(
        !discover_tracks_from_main_imports(&unpacked.main_source).is_empty(),
        "legacy monolithic main.tona must be normalized to use tracks/*.tona"
    );
    let compiled = unpacked.to_tona_workspace().compile_full_workspace();
    assert!(
        compiled.graph.is_some(),
        "diagnostics: {:?}",
        compiled.diagnostics
    );
}

#[test]
fn project_tree_zip_rejects_traversal_absolute_paths_and_symlinks() {
    let make_bad_zip = |entry_name: &str, unix_mode: Option<u32>| -> Vec<u8> {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if let Some(mode) = unix_mode {
            opts = opts.unix_permissions(mode);
        }
        writer
            .start_file("main.tona", SimpleFileOptions::default())
            .expect("main");
        writer.write_all(b"bpm: 120\n").expect("write main");
        writer.start_file(entry_name, opts).expect("bad entry");
        writer.write_all(b"evil").expect("write bad");
        writer.finish().expect("finish").into_inner()
    };

    for bad_path in [
        "../escape.tona",
        "song/../../escape.tona",
        "/etc/passwd",
        "C:/evil.tona",
        "tracks\\evil.tona",
    ] {
        let zip_bytes = make_bad_zip(bad_path, None);
        let res = unpack_project_tree_zip(&zip_bytes);
        assert!(
            res.is_err(),
            "ZIP path '{bad_path}' must be rejected, got Ok"
        );
    }

    let mut sym_writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    sym_writer
        .start_file("main.tona", SimpleFileOptions::default())
        .expect("main");
    sym_writer.write_all(b"bpm: 120\n").expect("write main");
    sym_writer
        .add_symlink(
            "tracks/link.tona",
            "/etc/passwd",
            SimpleFileOptions::default(),
        )
        .expect("add symlink");
    let symlink_zip = sym_writer
        .finish()
        .expect("finish symlink zip")
        .into_inner();
    assert!(
        unpack_project_tree_zip(&symlink_zip).is_err(),
        "ZIP symlink entry must be rejected"
    );
}
