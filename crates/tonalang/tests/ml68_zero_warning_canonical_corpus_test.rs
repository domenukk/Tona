//! Integration and Gate R verification tests for ML.68:
//! - 100% of `.tona` files across `examples/**/*.tona`, `crates/tonalang/examples/*.tona`,
//!   `crates/tonalang/stdlib/**/*.tona`, and workspace-root `*.tona` compile with
//!   **zero errors AND zero warnings** (`res.diagnostics.is_empty()`).
//! - 100% of those `.tona` files satisfy `tonalang::format_script(&src) == src` on disk
//!   (canonical `tona-fmt` formatting and idempotence) and stay strictly `< 1,199` lines.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use tonalang::{compile_file, format_script};

const VS_EXTENSION: &str = "tona";
const EXAMPLES_DIR: &str = "examples";
const PROMETHEUS_SUBDIR: &str = "prometheus_lattice";
const VISUALS_SUBDIR: &str = "visuals";
const STDLIB_DIR: &str = "stdlib";
const TARGET_DIR: &str = "target";
const VOICE_CACHE_SUBDIR: &str = "ml68_flm_voice_cache";
const SEED_WAV_FILENAME: &str = "flm_pocket_conformance_seed.wav";
const SEED_SAMPLE_REL_PATH: &str = "assets/samples/vocal_chop_1.wav";
const ENV_FLM_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";

const MIN_TOP_LEVEL_EXAMPLES: usize = 51;
const MIN_PROMETHEUS_FILES: usize = 14;
const MIN_VISUALS_FILES: usize = 23;
const MIN_CRATE_EXAMPLES: usize = 8;
const MIN_STDLIB_FILES: usize = 13;
const MIN_TOTAL_CORPUS_FILES: usize = 110;
const MAX_ALLOWED_LINES: usize = 1198;
const COMPILE_WORKER_THREADS: usize = 4;

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn ensure_flm_voice_cache_in_target() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        if audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available() {
            return;
        }
        let root = workspace_root();
        let cache_dir = root.join(TARGET_DIR).join(VOICE_CACHE_SUBDIR);
        if let Err(err) = fs::create_dir_all(&cache_dir) {
            panic!(
                "Failed to create target voice cache dir {}: {err}",
                cache_dir.display()
            );
        }
        let seed_wav = cache_dir.join(SEED_WAV_FILENAME);
        if !seed_wav.exists() {
            let sample_src = root.join(SEED_SAMPLE_REL_PATH);
            if let Err(err) = fs::copy(&sample_src, &seed_wav) {
                panic!(
                    "Failed to seed {} from {}: {err}",
                    seed_wav.display(),
                    sample_src.display()
                );
            }
        }
        // SAFETY: Synchronized via `OnceLock::get_or_init` so `FLM_VOICE_CACHE_DIR` is initialized
        // at most once before any `Voice(model: #flm)` compilation inspects it.
        unsafe {
            std::env::set_var(ENV_FLM_VOICE_CACHE_DIR, &cache_dir);
        }
    });
}

fn collect_vs_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|err| panic!("Failed to read {}: {err}", dir.display()));
    let mut paths: Vec<PathBuf> = entries
        .map(|entry| {
            entry
                .unwrap_or_else(|err| panic!("Failed to read entry in {}: {err}", dir.display()))
                .path()
        })
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_vs_files_recursive(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some(VS_EXTENSION) {
            out.push(path);
        }
    }
}

fn collect_vs_files_shallow(dir: &Path) -> Vec<PathBuf> {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|err| panic!("Failed to read {}: {err}", dir.display()));
    let mut files: Vec<PathBuf> = entries
        .map(|entry| {
            entry
                .unwrap_or_else(|err| panic!("Failed to read entry in {}: {err}", dir.display()))
                .path()
        })
        .filter(|p| p.is_file() && p.extension().and_then(|ext| ext.to_str()) == Some(VS_EXTENSION))
        .collect();
    files.sort();
    files
}

#[test]
fn test_entire_113_file_corpus_zero_warnings_and_canonical_tona_fmt() {
    ensure_flm_voice_cache_in_target();
    let root = workspace_root();
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let root_vs_files = collect_vs_files_shallow(&root);

    let examples_dir = root.join(EXAMPLES_DIR);
    let top_examples = collect_vs_files_shallow(&examples_dir);
    assert!(
        top_examples.len() >= MIN_TOP_LEVEL_EXAMPLES,
        "Expected >= {MIN_TOP_LEVEL_EXAMPLES} top-level examples/*.tona files, found {}",
        top_examples.len()
    );

    let mut prometheus_files = Vec::new();
    collect_vs_files_recursive(&examples_dir.join(PROMETHEUS_SUBDIR), &mut prometheus_files);
    assert!(
        prometheus_files.len() >= MIN_PROMETHEUS_FILES,
        "Expected >= {MIN_PROMETHEUS_FILES} prometheus_lattice/**/*.tona files, found {}",
        prometheus_files.len()
    );

    let mut visuals_files = Vec::new();
    collect_vs_files_recursive(&examples_dir.join(VISUALS_SUBDIR), &mut visuals_files);
    assert!(
        visuals_files.len() >= MIN_VISUALS_FILES,
        "Expected >= {MIN_VISUALS_FILES} visuals/**/*.tona files, found {}",
        visuals_files.len()
    );

    let mut all_example_files = Vec::new();
    collect_vs_files_recursive(&examples_dir, &mut all_example_files);

    let crate_example_files = collect_vs_files_shallow(&manifest_dir.join(EXAMPLES_DIR));
    assert!(
        crate_example_files.len() >= MIN_CRATE_EXAMPLES,
        "Expected >= {MIN_CRATE_EXAMPLES} crates/tonalang/examples/*.tona files, found {}",
        crate_example_files.len()
    );

    let mut stdlib_files = Vec::new();
    collect_vs_files_recursive(&manifest_dir.join(STDLIB_DIR), &mut stdlib_files);
    assert!(
        stdlib_files.len() >= MIN_STDLIB_FILES,
        "Expected >= {MIN_STDLIB_FILES} crates/tonalang/stdlib/**/*.tona files, found {}",
        stdlib_files.len()
    );

    let mut all_files = Vec::with_capacity(
        root_vs_files.len()
            + all_example_files.len()
            + crate_example_files.len()
            + stdlib_files.len(),
    );
    all_files.extend(root_vs_files);
    all_files.extend(all_example_files);
    all_files.extend(crate_example_files);
    all_files.extend(stdlib_files);

    let total_files = all_files.len();
    assert!(
        total_files >= MIN_TOTAL_CORPUS_FILES,
        "Expected >= {MIN_TOTAL_CORPUS_FILES} total corpus .tona files, found {total_files}"
    );

    let next_idx = AtomicUsize::new(0);
    let diag_failures: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());
    let fmt_failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let line_failures: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

    thread::scope(|scope| {
        for _ in 0..COMPILE_WORKER_THREADS {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = all_files.get(idx) else {
                        break;
                    };
                    let rel = path
                        .strip_prefix(&root)
                        .unwrap_or(path)
                        .display()
                        .to_string();

                    let src = fs::read_to_string(path)
                        .unwrap_or_else(|err| panic!("Failed to read {}: {err}", path.display()));

                    let line_count = src.bytes().filter(|&b| b == b'\n').count();
                    if line_count > MAX_ALLOWED_LINES {
                        let mut guard = line_failures.lock().expect("lock line_failures");
                        guard.push((rel.clone(), line_count));
                    }

                    let formatted = format_script(&src);
                    let formatted_twice = format_script(&formatted);
                    if formatted != src || formatted_twice != formatted {
                        let mut guard = fmt_failures.lock().expect("lock fmt_failures");
                        guard.push(rel.clone());
                    }

                    let res = compile_file(path);
                    if !res.diagnostics.is_empty() || res.graph.is_none() {
                        let formatted_diags: Vec<String> = res
                            .diagnostics
                            .iter()
                            .map(|d| {
                                format!(
                                    "{}:{}: [{}] {:?} {}",
                                    d.line, d.column, d.severity, d.code, d.message
                                )
                            })
                            .collect();
                        let mut guard = diag_failures.lock().expect("lock diag_failures");
                        guard.push((rel, formatted_diags));
                    }
                }
            });
        }
    });

    let mut over_limit = line_failures.into_inner().expect("unwrap line_failures");
    over_limit.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        over_limit.is_empty(),
        "Files exceeding {MAX_ALLOWED_LINES} lines:\n{over_limit:#?}"
    );

    let mut unformatted = fmt_failures.into_inner().expect("unwrap fmt_failures");
    unformatted.sort();
    assert!(
        unformatted.is_empty(),
        "{} of {total_files} .tona files failed `format_script(src) == src`:\n{unformatted:#?}",
        unformatted.len()
    );

    let mut with_diags = diag_failures.into_inner().expect("unwrap diag_failures");
    with_diags.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        with_diags.is_empty(),
        "{} of {total_files} .tona files emitted diagnostics (errors or warnings):\n{with_diags:#?}",
        with_diags.len()
    );
}

#[test]
fn test_reactive_torus_and_root_migrations_preserve_musical_events() {
    ensure_flm_voice_cache_in_target();
    let root = workspace_root();

    let torus_path = root.join("crates/tonalang/examples/reactive_torus_soundscape.tona");
    let torus_res = compile_file(&torus_path);
    assert!(
        torus_res.diagnostics.is_empty(),
        "Expected 0 diagnostics on reactive_torus_soundscape.tona, got: {:?}",
        torus_res.diagnostics
    );
    let torus_graph = torus_res
        .graph
        .expect("compiled graph for reactive_torus_soundscape.tona");
    for stem in [
        "reactor_core",
        "stator_plucks",
        "ethereal_pad",
        "stator_whoosh",
    ] {
        assert!(
            torus_graph.events.iter().any(|e| e.target_id == stem),
            "Expected scheduled events on '{stem}' in reactive_torus_soundscape.tona"
        );
    }

    for root_song in [
        "horizon_embers_progressive_house.tona",
        "gothic_cathedral_bells_soundscape.tona",
        "hypercore_euphoria_174.tona",
        "crimson_coupe_nightdrive.tona",
        "ladder_runner_dnb.tona",
        "obsidian_reactor.tona",
        "rocket_takeoff_ambient_odyssey.tona",
        "schlager_happy_birthday.tona",
    ] {
        let path = root.join(EXAMPLES_DIR).join(root_song);
        let res = compile_file(&path);
        assert!(
            res.diagnostics.is_empty(),
            "Expected 0 diagnostics on {root_song}, got: {:?}",
            res.diagnostics
        );
        let graph = res
            .graph
            .unwrap_or_else(|| panic!("Expected compiled graph for {root_song}"));
        assert!(
            !graph.events.is_empty(),
            "Expected non-empty scheduled events in {root_song}"
        );
    }
}
