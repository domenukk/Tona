//! Integration and Gate R verification tests for M21.15:
//! - Every `.tona` file across `examples/*.tona`, `examples/prometheus_lattice/**/*.tona`,
//!   `examples/visuals/*.tona`, and `crates/tonalang/stdlib/**/*.tona` compiles with
//!   **zero errors AND zero warnings** (`res.diagnostics.is_empty()`).
//! - `examples/bamboo_cipher_lofi_boombap.tona` compiles with zero diagnostics and renders
//!   punchy, click-free stereo audio in its main hook section (`#bamboo_cipher_hook_1`).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use tonalang::{compile_file, runtime::AudioRuntime};

const VS_EXTENSION: &str = "tona";
const EXAMPLES_DIR: &str = "examples";
const PROMETHEUS_SUBDIR: &str = "prometheus_lattice";
const VISUALS_SUBDIR: &str = "visuals";
const STDLIB_DIR: &str = "stdlib";
const BAMBOO_CIPHER_REL_PATH: &str = "examples/bamboo_cipher_lofi_boombap.tona";
const VOICE_CACHE_SUBDIR: &str = "flm_voice_cache";
const SEED_WAV_FILENAME: &str = "flm_pocket_conformance_seed.wav";
const SEED_SAMPLE_REL_PATH: &str = "assets/samples/vocal_chop_1.wav";
const ENV_FLM_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";

const MIN_TOP_LEVEL_EXAMPLES: usize = 46;
const MIN_PROMETHEUS_FILES: usize = 14;
const MIN_VISUALS_FILES: usize = 23;
const MIN_STDLIB_FILES: usize = 12;
const COMPILE_WORKER_THREADS: usize = 4;

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const BLOCK_FRAMES: usize = 256;
const HOOK_START_BEAT: f64 = 16.0;
const WARM_PREROLL_BEATS: f64 = 1.0;
const RENDER_DURATION_SECS: f32 = 2.0;
const MIN_HOOK_RMS_DBFS: f64 = -18.5;
const MAX_HOOK_RMS_DBFS: f64 = -9.5;
const MIN_HOOK_PEAK_LINEAR: f32 = 0.25;
const MAX_HOOK_PEAK_LINEAR: f32 = 0.92;
const MAX_SECOND_DIFF_STEP: f32 = 0.85;
const DBFS_FLOOR: f64 = 1e-12;

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn ensure_flm_voice_cache() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        if audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available() {
            return;
        }
        let cache_dir = std::env::temp_dir().join(VOICE_CACHE_SUBDIR);
        if let Err(err) = fs::create_dir_all(&cache_dir) {
            panic!(
                "Failed to create voice cache dir {}: {err}",
                cache_dir.display()
            );
        }
        let seed_wav = cache_dir.join(SEED_WAV_FILENAME);
        if !seed_wav.exists() {
            let sample_src = workspace_root().join(SEED_SAMPLE_REL_PATH);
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
fn test_all_examples_and_stdlib_compile_with_zero_diagnostics() {
    ensure_flm_voice_cache();
    let root = workspace_root();
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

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

    let mut stdlib_files = Vec::new();
    collect_vs_files_recursive(&manifest_dir.join(STDLIB_DIR), &mut stdlib_files);
    assert!(
        stdlib_files.len() >= MIN_STDLIB_FILES,
        "Expected >= {MIN_STDLIB_FILES} stdlib/**/*.tona files, found {}",
        stdlib_files.len()
    );

    let mut all_files = all_example_files;
    all_files.extend(stdlib_files);

    let total_files = all_files.len();
    let next_idx = AtomicUsize::new(0);
    let failures: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

    thread::scope(|scope| {
        for _ in 0..COMPILE_WORKER_THREADS {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = all_files.get(idx) else {
                        break;
                    };
                    let res = compile_file(path);
                    if !res.diagnostics.is_empty() || res.graph.is_none() {
                        let rel = path
                            .strip_prefix(&root)
                            .unwrap_or(path)
                            .display()
                            .to_string();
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
                        let mut guard = failures.lock().expect("lock failures");
                        guard.push((rel, formatted_diags));
                    }
                }
            });
        }
    });

    let mut files_with_diagnostics = failures.into_inner().expect("unwrap failures");
    files_with_diagnostics.sort_by(|a, b| a.0.cmp(&b.0));

    assert!(
        files_with_diagnostics.is_empty(),
        "{} of {} .tona files emitted diagnostics (errors or warnings):\n{files_with_diagnostics:#?}",
        files_with_diagnostics.len(),
        total_files
    );
}

#[test]
fn test_bamboo_cipher_lofi_boombap_renders_punchy_click_free_audio() {
    ensure_flm_voice_cache();
    let path = workspace_root().join(BAMBOO_CIPHER_REL_PATH);
    let res = compile_file(&path);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 errors and 0 warnings on {BAMBOO_CIPHER_REL_PATH}, got: {:?}",
        res.diagnostics
    );
    let graph = res
        .graph
        .expect("compiled graph for bamboo_cipher_lofi_boombap.tona");

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.enable_spectrum = false;
    runtime.load_graph(graph, false);
    runtime.seek_to_beat_warm(HOOK_START_BEAT, WARM_PREROLL_BEATS);
    runtime.play();

    let total_frames = (SAMPLE_RATE_HZ * RENDER_DURATION_SECS) as usize;
    let mut left = Vec::with_capacity(total_frames);
    let mut right = Vec::with_capacity(total_frames);
    let mut buf_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut buf_r = vec![0.0_f32; BLOCK_FRAMES];

    while left.len() < total_frames {
        let frames = (total_frames - left.len()).min(BLOCK_FRAMES);
        buf_l[..frames].fill(0.0);
        buf_r[..frames].fill(0.0);
        runtime.process(&mut buf_l[..frames], &mut buf_r[..frames]);
        left.extend_from_slice(&buf_l[..frames]);
        right.extend_from_slice(&buf_r[..frames]);
    }

    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for (&l, &r) in left.iter().zip(&right) {
        assert!(
            l.is_finite() && r.is_finite(),
            "Non-finite PCM sample in bamboo_cipher_lofi_boombap.tona: ({l}, {r})"
        );
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += f64::midpoint(f64::from(l) * f64::from(l), f64::from(r) * f64::from(r));
    }
    let rms = (sum_sq / (total_frames as f64)).sqrt();
    let rms_dbfs = 20.0 * rms.max(DBFS_FLOOR).log10();

    let max_d2_l = left
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    let max_d2_r = right
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    let max_d2 = max_d2_l.max(max_d2_r);

    assert!(
        (MIN_HOOK_PEAK_LINEAR..=MAX_HOOK_PEAK_LINEAR).contains(&peak),
        "Expected hook sample peak in {MIN_HOOK_PEAK_LINEAR}..={MAX_HOOK_PEAK_LINEAR}, got {peak:.4}"
    );
    assert!(
        (MIN_HOOK_RMS_DBFS..=MAX_HOOK_RMS_DBFS).contains(&rms_dbfs),
        "Expected hook RMS in {MIN_HOOK_RMS_DBFS}..={MAX_HOOK_RMS_DBFS} dBFS, got {rms_dbfs:.2} dBFS"
    );
    assert!(
        max_d2 < MAX_SECOND_DIFF_STEP,
        "Expected max second difference < {MAX_SECOND_DIFF_STEP}, got {max_d2:.4}"
    );
}
