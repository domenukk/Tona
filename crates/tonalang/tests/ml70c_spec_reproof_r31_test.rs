//! `ML.70c` Round-31 Gate R regression suite covering `R31-F01` .. `R31-F07`:
//! - `R31-F01`: Drum-pad step locks (`kick(decay: choose(...))`, `snare(gain: rand(-6db, 0db))`,
//!   `snare(gain: choose([0db, 0db], ...))`) re-roll per trigger, never mutate standalone track
//!   nodes in-place, and convert `0db` / dB endpoints to unity/linear gain instead of `0.0` silence.
//! - `R31-F02`: `.follow(harmony, ...)` degree step locks re-roll `rand(...)` and `choose(...)` per
//!   scheduled trigger (inline and variable patterns) and accept `_` rests in pattern variables.
//! - `R31-F03`: Postfix array indexing/slicing and lambdas accept Roman-numeral parameter names
//!   (`(arr, i) => arr[i + 1] * 2`), and `tona_fmt` preserves glued inline subdivisions (`x[X _ X]`)
//!   without splitting across beat spaces or bar pipes.
//! - `R31-F04`: `VideoOut` tracks classify as `ItemKind::Track`, extracting `tracks/<name>.tona` on
//!   `explode_into_lane_files` and round-tripping byte-identically through `join_lane_files`.
//! - `R31-F05`: `Sample("...")` and `Audio` relative paths resolve `<project_dir>/audio/<rel_path>`
//!   per `SPEC.md` §14.1 & §14.2.
//! - `R31-F06`: Step-sequenced parameter automation schedules inline `[...]` subdivisions, `:dur`
//!   spans, and `/n` grid divisions accurately while enforcing strict unit/range/#tag diagnostics.
//! - `R31-F07`: `song_overlap` matches multi-stage FX targets (`lead.lpf#1` vs `lead.lpf#2`) by
//!   exact stage node identity without false overlap warnings or erasing non-overlapping stages.

use std::{collections::BTreeSet, path::Path};

use tonalang::{
    compile, compile_file, format_script,
    formatter::tona_fmt,
    resolve_relative_sample_path,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{explode_into_lane_files, join_lane_files},
};

const SR_48K: f32 = 48_000.0;
const FRAMES_QUARTER_BAR_120BPM: usize = 24_000;
const FRAMES_HALF_BAR_120BPM: usize = 48_000;

const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const GAIN_PARITY_REL_TOL: f32 = 0.05;
const FREQ_TOL_HZ: f32 = 1.5;
const PARAM_TOL_F64: f64 = 1.0e-3;
const MIDI_TOL: f64 = 1.0e-3;
const QUANTIZE_MILLI_SCALE: f64 = 1_000.0;
const MIN_DISTINCT_RAND_TRIGGERS: usize = 2;

const MIDI_KICK_DRUM: f64 = 36.0;
const MIDI_SNARE_DRUM: f64 = 38.0;
const DECAY_100MS_SEC: f64 = 0.1;
const DECAY_250MS_SEC: f64 = 0.25;
const DECAY_400MS_SEC: f64 = 0.4;
const CUTOFF_400HZ_F64: f64 = 400.0;
const CUTOFF_2000HZ_F64: f64 = 2_000.0;
const CUTOFF_400HZ_F32: f32 = 400.0;
const CUTOFF_1600HZ_F32: f32 = 1_600.0;
const CUTOFF_2000HZ_F32: f32 = 2_000.0;
const MIN_GAIN_MINUS_6DB_LINEAR: f64 = 0.49;
const MAX_GAIN_0DB_LINEAR: f64 = 1.01;
const MAX_FX_CHAIN_HOPS: usize = 12;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    let rms_ch = |samples: &[f32]| -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / (samples.len() as f64)).sqrt() as f32
    };
    rms_ch(&stereo.0).max(rms_ch(&stereo.1))
}

#[must_use]
fn collect_filter_stages(graph: &CompiledGraph, track_root: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut cur = track_root.to_string();
    for _ in 0..MAX_FX_CHAIN_HOPS {
        let next_opt = graph
            .connections
            .iter()
            .find(|c| {
                c.source_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !matches!(c.target_id.as_str(), "out" | "master" | "master_limiter")
                    && !c.target_id.ends_with("_filter")
            })
            .map(|c| c.target_id.clone());
        let Some(next) = next_opt else {
            break;
        };
        if let Some(cfg) = graph.nodes.get(&next) {
            let mt = cfg.module_type.to_ascii_lowercase();
            if mt.contains("pass") || mt.contains("svf") || mt.contains("zdf") {
                found.push(next.clone());
            }
        }
        cur = next;
    }
    found
}

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> Option<f32> {
    let id = *rt.name_to_node_id.get(node_name)?;
    let dense = *rt.context.state.node_id_to_dense.get(&id)?;
    let node = rt.context.state.nodes.get(dense)?.as_ref()?;
    node.get_parameter(param).and_then(|v| v.as_control())
}

fn write_minimal_wav(path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent dir");
    }
    let sample_rate: u32 = 48_000;
    let num_samples: u32 = 4_800;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let block_align: u16 = channels * (bits_per_sample / 8);
    let byte_rate: u32 = sample_rate * u32::from(block_align);
    let data_bytes: u32 = num_samples * u32::from(block_align);
    let riff_size: u32 = 36 + data_bytes;

    let mut bytes = Vec::with_capacity((44 + data_bytes) as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&bits_per_sample.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for idx in 0..num_samples {
        let phase = (idx as f32) * 220.0 * core::f32::consts::TAU / (sample_rate as f32);
        let sample = (phase.sin() * 12_000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write minimal wav");
}

fn write_workspace_files(root: &Path, main_src: &str, files: &[(&str, &str)]) {
    std::fs::create_dir_all(root.join("tracks")).expect("create tracks dir");
    std::fs::write(root.join("main.tona"), main_src).expect("write main.tona");
    for (rel_path, content) in files {
        let full = root.join(rel_path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(full, content).expect("write workspace file");
    }
}

#[test]
fn r31_f01_drum_pad_step_locks_reroll_choose_rand_preserve_nodes_and_unity_0db_gain() {
    let src = "bpm: 120\nseed: 29\nmastering: #raw\nautomix: off\n\
        kick = Drum(#kick, decay: 250ms)\n\
        d = Drum(#kick, decay: 200ms)\n\
        #s 16bars {\n\
            kick [X _ _ _]\n\
            d [kick(decay: choose([100ms, 400ms], [0.5, 0.5])) _ snare(gain: rand(-6db, 0db)) _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    let kick_decay = graph
        .nodes
        .get("kick")
        .and_then(|n| n.params.get("decay"))
        .and_then(serde_json::Value::as_f64)
        .expect("standalone kick decay param");
    assert!(
        (kick_decay - DECAY_250MS_SEC).abs() <= PARAM_TOL_F64,
        "Standalone `kick` node decay must remain 0.25s, got {kick_decay}"
    );

    let d_kick_decays: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "d" && e.event_type == "note_on")
        .filter(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|n| (n - MIDI_KICK_DRUM).abs() < MIDI_TOL)
        })
        .filter_map(|e| e.params.get("decay").and_then(serde_json::Value::as_f64))
        .collect();
    let count_100 = d_kick_decays
        .iter()
        .filter(|&&v| (v - DECAY_100MS_SEC).abs() < PARAM_TOL_F64)
        .count();
    let count_400 = d_kick_decays
        .iter()
        .filter(|&&v| (v - DECAY_400MS_SEC).abs() < PARAM_TOL_F64)
        .count();
    assert!(
        count_100 > 0 && count_400 > 0,
        "Drum-pad choose lock must re-roll per trigger: 100ms={count_100}, 400ms={count_400}"
    );

    let d_snare_gains: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "d" && e.event_type == "note_on")
        .filter(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|n| (n - MIDI_SNARE_DRUM).abs() < MIDI_TOL)
        })
        .filter_map(|e| e.params.get("gain").and_then(serde_json::Value::as_f64))
        .collect();
    let distinct_gains: BTreeSet<i64> = d_snare_gains
        .iter()
        .map(|&g| (g * QUANTIZE_MILLI_SCALE).round() as i64)
        .collect();
    assert!(
        distinct_gains.len() >= MIN_DISTINCT_RAND_TRIGGERS
            && d_snare_gains
                .iter()
                .all(|&g| (MIN_GAIN_MINUS_6DB_LINEAR..=MAX_GAIN_0DB_LINEAR).contains(&g)),
        "Drum-pad `snare(gain: rand(-6db, 0db))` must re-roll in linear ~0.501..=1.0: {d_snare_gains:?}"
    );

    let lit_0db = "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n\
        d = Drum(#snare)\n#s 1bar {\n    d [snare(gain: 0db) _ snare(gain: 0db) _]\n}\nsong {\n    #s\n}\n";
    let stoch_0db = "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n\
        d = Drum(#snare)\n#s 1bar {\n    d [snare(gain: choose([0db, 0db], [0.5, 0.5])) _ snare(gain: choose([0db, 0db], [0.5, 0.5])) _]\n}\nsong {\n    #s\n}\n";
    let mut rt_lit = AudioRuntime::new(SR_48K);
    rt_lit.load_graph(compile_clean_graph(lit_0db), false);
    rt_lit.play();
    let rms_lit = stereo_rms(&rt_lit.process_block(FRAMES_HALF_BAR_120BPM));

    let mut rt_stoch = AudioRuntime::new(SR_48K);
    rt_stoch.load_graph(compile_clean_graph(stoch_0db), false);
    rt_stoch.play();
    let rms_stoch = stereo_rms(&rt_stoch.process_block(FRAMES_HALF_BAR_120BPM));

    assert!(
        rms_lit > MIN_AUDIBLE_RMS && ((rms_stoch - rms_lit) / rms_lit).abs() <= GAIN_PARITY_REL_TOL,
        "`0db` inside choose step lock must equal unity gain (rms_stoch={rms_stoch}, rms_lit={rms_lit})"
    );
}

#[test]
fn r31_f02_follow_harmony_degree_step_locks_reroll_and_variable_rests_compile() {
    let src = "bpm: 120\nseed: 31\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\
        harmony [i:1bar  bVI:1bar] * 8\n\
        deg_pat = [1(cutoff: rand(400hz, 2khz)) _ 5(cutoff: choose([400hz, 2khz], [0.5, 0.5])) _]\n\
        lead_inline = Saw(cutoff: 900hz)\n\
        lead_var = Saw(cutoff: 900hz)\n\
        #s 16bars {\n\
            lead_inline.follow(harmony, [1(cutoff: rand(400hz, 2khz)) _ 5(cutoff: choose([400hz, 2khz], [0.5, 0.5])) _])\n\
            lead_var.follow(harmony, deg_pat)\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    for target in ["lead_inline", "lead_var"] {
        let evs: Vec<_> = graph
            .events
            .iter()
            .filter(|e| e.target_id == target && e.event_type == "note_on")
            .collect();
        let mut deg1_cuts = Vec::new();
        let mut deg5_cuts = Vec::new();
        for (idx, ev) in evs.iter().enumerate() {
            let cut = ev
                .params
                .get("cutoff")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or_else(|| panic!("{target} event #{idx} missing numeric cutoff"));
            if idx % 2 == 0 {
                deg1_cuts.push(cut);
            } else {
                deg5_cuts.push(cut);
            }
        }
        let distinct_rand: BTreeSet<i64> = deg1_cuts
            .iter()
            .map(|&c| (c * QUANTIZE_MILLI_SCALE).round() as i64)
            .collect();
        assert!(
            distinct_rand.len() >= MIN_DISTINCT_RAND_TRIGGERS
                && deg1_cuts
                    .iter()
                    .all(|&c| (CUTOFF_400HZ_F64..=CUTOFF_2000HZ_F64).contains(&c)),
            "{target} degree-1 rand cutoff failed per-trigger re-roll: {deg1_cuts:?}"
        );
        let c_400 = deg5_cuts
            .iter()
            .filter(|&&c| (c - CUTOFF_400HZ_F64).abs() < PARAM_TOL_F64)
            .count();
        let c_2k = deg5_cuts
            .iter()
            .filter(|&&c| (c - CUTOFF_2000HZ_F64).abs() < PARAM_TOL_F64)
            .count();
        assert!(
            c_400 > 0 && c_2k > 0,
            "{target} degree-5 choose cutoff failed per-trigger re-roll: 400Hz={c_400}, 2kHz={c_2k}"
        );
    }

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(FRAMES_QUARTER_BAR_120BPM);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite())
            && stereo_rms(&stereo) > MIN_AUDIBLE_RMS
    );
}

#[test]
fn r31_f03_roman_numeral_lambda_params_index_arrays_and_tona_fmt_preserves_subdivisions() {
    let src = "bpm: 120\n\n\
        f = (arr, i) => arr[i + 1] * 2\n\
        slice_head = (xs, i, v) => (xs[i..v])[0]\n\
        fv = f([10, 20, 30], 1)\n\
        sh = slice_head([10, 20, 30, 40], 1, 3)\n\
        assert_eq(fv, 60)\n\
        assert_eq(sh, 20)\n\n\
        hats = Drum(#hat_closed, decay: 55ms)\n\
        hats2 = Drum(#hat_closed, decay: 55ms)\n\n\
        #s 2bars {\n\
            hats [x[XX] _ x[X _ X] _]\n\
            hats2 [x _ x _  x _ x _  x _ x _  x _ x[X _ X]]\n\
        }\n\n\
        song {\n    #s\n}\n";

    assert!(!compile_clean_graph(src).nodes.is_empty());

    let fmt1 = format_script(src);
    let fmt2 = format_script(&fmt1);
    assert_eq!(fmt1, fmt2, "format_script must be idempotent:\n{fmt1}");
    assert!(fmt1.contains("arr[i + 1] * 2"), "formatted:\n{fmt1}");
    assert!(fmt1.contains("x[XX]"), "formatted:\n{fmt1}");
    assert!(fmt1.contains("x[X _ X]"), "formatted:\n{fmt1}");
    assert!(
        !fmt1.contains("[X _  X]") && !fmt1.contains("| X]]"),
        "format_script must not split inline subdivision `x[X _ X]`:\n{fmt1}"
    );
    assert!(!compile_clean_graph(&fmt1).nodes.is_empty());
}

#[test]
fn r31_f04_video_out_track_explodes_to_lane_file_and_roundtrips_canonically() {
    let raw = "// Round-31 VideoOut Archetype Roundtrip\n\
        bpm: 124\n\
        root: C3\n\
        scale: #minor\n\
        harmony [i:1bar  bVI:1bar]\n\n\
        preset WarmPad = PolySynth(waveform: #pad, voices: 6).chorus(mix: 0.25)\n\n\
        kick = Drum(#kick, decay: 200ms)\n\
        pad = WarmPad { cutoff: 1.5khz }\n\
        visuals = VideoOut(theme: #cyberpunk, bloom: 0.6)\n\
        space = Bus().reverb(room: 0.85)\n\n\
        mix {\n\
            kick   -2db\n\
            pad    -7db   space: -8db\n\
            space  -6db\n\
        }\n\n\
        #intro 2bars {\n\
            pad harmony\n\
            visuals #plasma_aurora\n\
        }\n\n\
        #drop 2bars {\n\
            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            pad harmony\n\
            visuals #neon_tunnel\n\
        }\n\n\
        song {\n\
            #intro\n\
            #drop\n\
        }\n";

    let canon = tona_fmt(raw);
    assert_eq!(tona_fmt(&canon), canon);
    let single_graph = compile_clean_graph(&canon);

    let exploded = explode_into_lane_files(&canon).expect("explode_into_lane_files");
    assert!(
        exploded
            .lanes
            .iter()
            .any(|l| l.path == "tracks/visuals.tona"),
        "Expected `tracks/visuals.tona` lane, got {:?}",
        exploded.lanes.iter().map(|l| &l.path).collect::<Vec<_>>()
    );
    assert!(
        exploded
            .to_tona_workspace()
            .ownership_diagnostics()
            .is_empty(),
        "Expected 0 ownership diagnostics on VideoOut workspace"
    );

    let tmp = tempfile::tempdir().expect("create tempdir");
    let ws_dir = tmp.path().join("video_ws");
    let lane_pairs: Vec<(&str, &str)> = exploded
        .lanes
        .iter()
        .map(|l| (l.path.as_str(), l.source.as_str()))
        .collect();
    write_workspace_files(&ws_dir, &exploded.main_source, &lane_pairs);
    let disk_res = compile_file(&ws_dir.join("main.tona"));
    let issues: Vec<String> = disk_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(issues.is_empty(), "Exploded disk issues: {issues:?}");
    assert_eq!(
        single_graph.nodes.contains_key("visuals"),
        disk_res
            .graph
            .expect("disk graph")
            .nodes
            .contains_key("visuals")
    );

    let joined = join_lane_files(&exploded);
    assert_eq!(joined, canon);
}

#[test]
fn r31_f05_sample_and_audio_paths_resolve_project_audio_subdirectory() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let ws_dir = tmp.path().join("sample_project");
    let audio_wav = ws_dir.join("audio/breaks/think_test.wav");
    write_minimal_wav(&audio_wav);

    let resolved = resolve_relative_sample_path("breaks/think_test.wav", Some(&ws_dir))
        .expect("resolve `<project>/audio/breaks/think_test.wav`");
    assert!(
        Path::new(&resolved).is_file(),
        "Resolved path `{resolved}` must exist on disk"
    );

    let main_src = "bpm: 120\n\
        brk = Sample(\"breaks/think_test.wav\").slice(4)\n\
        #s 1bar {\n    brk [0 1 2 3]\n}\n\
        song {\n    #s\n}\n";
    std::fs::write(ws_dir.join("main.tona"), main_src).expect("write main.tona");
    let res = compile_file(&ws_dir.join("main.tona"));
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Sample(\"breaks/think_test.wav\") in `<project>/audio/` failed: {issues:?}"
    );
}

#[test]
fn r31_f06_step_seq_param_automation_schedules_subdivisions_and_validates_spans_and_divisions() {
    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw(cutoff: 2.2khz).lpf(cutoff: 800hz).lpf(cutoff: 2khz)\n\
        #s 1bar {\n\
            lead.cutoff [500hz 900hz 1.4khz 1.9khz]/4\n\
            lead.lpf#1.cutoff [400hz:2 1.6khz:2]\n\
            lead.lpf#2.cutoff [[2khz 2khz] * 2]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(valid_src);
    let stages = collect_filter_stages(&graph, "lead");
    assert!(stages.len() >= 2, "Expected 2 lpf stages, got {stages:?}");

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let half_a = rt.process_block(FRAMES_HALF_BAR_120BPM);
    let lpf1_early = read_runtime_node_param(&rt, &stages[0], "cutoff").unwrap_or(-1.0);
    let lpf2_early = read_runtime_node_param(&rt, &stages[1], "cutoff").unwrap_or(-1.0);
    let half_b = rt.process_block(FRAMES_HALF_BAR_120BPM);
    let lpf1_late = read_runtime_node_param(&rt, &stages[0], "cutoff").unwrap_or(-1.0);
    let lpf2_late = read_runtime_node_param(&rt, &stages[1], "cutoff").unwrap_or(-1.0);

    assert!(
        (lpf1_early - CUTOFF_400HZ_F32).abs() <= FREQ_TOL_HZ
            && (lpf1_late - CUTOFF_1600HZ_F32).abs() <= FREQ_TOL_HZ,
        "Expected lpf#1 `:2` span cutoffs 400 -> 1600 Hz, got {lpf1_early} -> {lpf1_late}"
    );
    assert!(
        (lpf2_early - CUTOFF_2000HZ_F32).abs() <= FREQ_TOL_HZ
            && (lpf2_late - CUTOFF_2000HZ_F32).abs() <= FREQ_TOL_HZ,
        "Expected lpf#2 subdivision cutoffs 2000 Hz, got {lpf2_early}, {lpf2_late}"
    );
    assert!(stereo_rms(&half_a) > MIN_AUDIBLE_RMS && stereo_rms(&half_b) > MIN_AUDIBLE_RMS);

    let invalid_cases = [
        "lead = Saw()\n#s 1bar {\n    lead.cutoff [400hz:2 999khz:2]\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead.cutoff [400hz:2 50ms:2]\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead.waveform [#saw:2 #bogus_wave:2]\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead.cutoff [400hz 50ms]/8\n    lead [C4]\n}\n",
    ];
    for body in invalid_cases {
        let full = format!("bpm: 120\n{body}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid step-seq automation `{body}` must emit SEVERITY_ERROR"
        );
    }
}

#[test]
fn r31_f07_song_lane_and_section_multi_stage_automation_never_conflate_lpf1_and_lpf2() {
    let src = "bpm: 126\nmastering: #raw\nautomix: off\n\
        macro energy = 0.5 { lead.lpf#2.cutoff: 1.5khz..3.8khz }\n\
        lead = Saw(cutoff: 2.4khz)\n\
            .lpf(900hz, res: 0.3)\n\
            .lpf(2.8khz, res: 0.2)\n\
        #verse 4bars {\n\
            lead [C4 _ Eb4 _  G4 _ C5 _]\n\
            lead.lpf#1.cutoff [500hz * 2 1.8khz * 2]\n\
        }\n\
        song {\n\
            #verse\n\
            energy  1: 0.3  5: 0.85\n\
        }\n";
    let graph = compile_clean_graph(src);
    let stages = collect_filter_stages(&graph, "lead");
    assert!(stages.len() >= 2, "Expected 2 lpf stages, got {stages:?}");

    let lpf1_events = graph
        .events
        .iter()
        .filter(|e| e.target_id == stages[0] && e.event_type == "automate")
        .count();
    let lpf2_events = graph
        .events
        .iter()
        .filter(|e| e.target_id == stages[1] && e.event_type == "automate")
        .count();
    assert!(
        lpf1_events > 0 && lpf2_events > 0,
        "Both lpf#1 ({lpf1_events}) and lpf#2 ({lpf2_events}) automation events must be preserved"
    );
}
