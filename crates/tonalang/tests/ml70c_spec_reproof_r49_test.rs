//! `ML.70c` Round-49 Gate R regression suite covering `R49-F01` .. `R49-F05`:
//! - `R49-F01`: `Parser::parse_arrow_tail` restricts lowercase `Expression::Identifier` note-glide
//!   matching (`theory::parse_note`) to `self.in_pattern`, so top-level canonical `->` routing
//!   (`a -> b -> out`, `b1 -> fx`, `c -> lead.cutoff`, `x_osc -> b -> out`) parses as
//!   `Statement::PipeStatement` while `[c4 -> g4]` inside patterns and `C4 -> G4` note literals
//!   remain pitch glides.
//! - `R49-F02`: External modulator pipes onto inline or standalone filter stages (`w * 120hz -> t.lpf`,
//!   `w -> t.lpf`, `env * 400hz -> t.hpf`, `w * 200hz -> t.bpf`, `w * 150hz -> t.notch`) wire to
//!   the filter's `cutoff` modulation port (`cutoff_mod = 1, in_audio = 0`), whereas audio sources
//!   (`saw_osc -> standalone_lpf`) still connect audio (`in_audio = 1, cutoff_mod = 0`).
//! - `R49-F03`: `tona_fmt_fix` (`rewrite_device_pipes`) rewrites `|> Device(...)` constructor hops
//!   to `.device(...)` while rewriting named-node / member `|>` hops (`a |> b |> out`,
//!   `s_osc |> dist_fx |> out`, `w |> lead.cutoff`) to canonical ` -> `.
//! - `R49-F04`: `tona_fmt` / `format_script` keeps spaces around top-level `a -> b` routing
//!   (requiring uppercase note syntax with an octave digit in `is_note_or_locked_note`) and
//!   classifies top-level `->` routing into `CanonicalGroup::Routing` above `song {}` idempotently.
//! - `R49-F05`: `LaneWorkspace` accepts `"mod"` and `"plugin"` track identifiers across `explode`,
//!   `join`, `add_lane`, `rename_lane`, `delete_lane`, and `reorder_lanes`, and preserves exact
//!   `join_lane_files(&explode_into_lane_files(&orig)) == orig` round-trip on `" > "` pipes.

use std::path::{Path, PathBuf};

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, compile_file, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, Statement,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        LaneWorkspace, LaneWorkspaceError, add_lane, delete_lane, explode_into_lane_files,
        join_lane_files, rename_lane, reorder_lanes,
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const FRAMES_TWO_BEATS_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_48K: usize = 96_000;

const MAX_DFS_DEPTH: usize = 16;

const WAV_TONE_LOW_HZ: f32 = 120.0;
const WAV_TONE_MID_HZ: f32 = 1_000.0;
const WAV_TONE_HIGH_HZ: f32 = 4_000.0;
const WAV_MULTITONE_AMP_I16: f32 = 2_000.0;
const WAV_RIFF_EXTRA_BYTES: u32 = 36;
const WAV_FMT_PCM_CHUNK: u32 = 16;
const WAV_PCM_FORMAT: u16 = 1;
const WAV_STEREO_CHANNELS: u16 = 2;
const WAV_BLOCK_ALIGN_STEREO_I16: u16 = 4;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_HEADER_BYTES: usize = 44;

const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const HALF_F32: f32 = 0.5;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r49_{}_{sub}", std::process::id()));
        if path.exists()
            && let Err(err) = std::fs::remove_dir_all(&path)
        {
            panic!("Failed to clean temp dir `{}`: {err}", path.display());
        }
        if let Err(err) = std::fs::create_dir_all(&path) {
            panic!("Failed to create temp dir `{}`: {err}", path.display());
        }
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.path.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.path)
        {
            eprintln!("TempDirGuard cleanup `{}`: {err}", self.path.display());
        }
    }
}

fn write_stereo_multitone_wav(path: &Path, frames: usize) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to mkdir `{}`: {err}", parent.display());
    }
    let data_bytes = (frames * usize::from(WAV_BLOCK_ALIGN_STEREO_I16)) as u32;
    let mut bytes = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(WAV_RIFF_EXTRA_BYTES + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&WAV_FMT_PCM_CHUNK.to_le_bytes());
    bytes.extend_from_slice(&WAV_PCM_FORMAT.to_le_bytes());
    bytes.extend_from_slice(&WAV_STEREO_CHANNELS.to_le_bytes());
    bytes.extend_from_slice(&WAV_SR_48K.to_le_bytes());
    bytes.extend_from_slice(&(WAV_SR_48K * u32::from(WAV_BLOCK_ALIGN_STEREO_I16)).to_le_bytes());
    bytes.extend_from_slice(&WAV_BLOCK_ALIGN_STEREO_I16.to_le_bytes());
    bytes.extend_from_slice(&WAV_BITS_PER_SAMPLE_16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for idx in 0..frames {
        let t = (idx as f32) * core::f32::consts::TAU / SR_48K;
        let sample = (((t * WAV_TONE_LOW_HZ).sin()
            + (t * WAV_TONE_MID_HZ).sin()
            + (t * WAV_TONE_HIGH_HZ).sin())
            * WAV_MULTITONE_AMP_I16) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    if let Err(err) = std::fs::write(path, bytes) {
        panic!("Failed to write WAV `{}`: {err}", path.display());
    }
}

fn write_vs(path: &Path, src: &str) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to mkdir `{}`: {err}", parent.display());
    }
    if let Err(err) = std::fs::write(path, src) {
        panic!("Failed to write `{}`: {err}", path.display());
    }
}

fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean compilation, got diagnostics: {issues:?}\nSource:\n{src}"
    );
    match res.graph {
        Some(g) => g,
        None => panic!("Expected CompiledGraph for:\n{src}"),
    }
}

fn compile_clean_file(path: &Path) -> CompiledGraph {
    let res = compile_file(path);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean file compilation for `{}`, got: {issues:?}",
        path.display()
    );
    match res.graph {
        Some(g) => g,
        None => panic!("Expected CompiledGraph for `{}`", path.display()),
    }
}

fn render_stereo(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()),
        "Non-finite audio sample rendered"
    );
    stereo
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn max_stereo_diff(a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)) -> f32 {
    assert_eq!(a.0.len(), b.0.len());
    assert_eq!(a.1.len(), b.1.len());
    a.0.iter()
        .zip(&b.0)
        .chain(a.1.iter().zip(&b.1))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

#[must_use]
fn count_upstream_paths_dfs(sg: &SerializedGraph, src: NodeId, cur: NodeId, depth: usize) -> usize {
    if depth > MAX_DFS_DEPTH {
        return 0;
    }
    if cur == src {
        return 1;
    }
    sg.wires
        .iter()
        .filter(|w| w.target_node == cur)
        .map(|w| count_upstream_paths_dfs(sg, src, w.source_node, depth + 1))
        .sum()
}

#[must_use]
fn count_paths_to_port(sg: &SerializedGraph, src: NodeId, tgt: NodeId, port: &str) -> usize {
    sg.wires
        .iter()
        .filter(|w| w.target_node == tgt && w.target_port == port)
        .map(|w| count_upstream_paths_dfs(sg, src, w.source_node, 0))
        .sum()
}

#[must_use]
fn next_audio_stage_name(graph: &CompiledGraph, src: &str) -> Option<String> {
    graph
        .connections
        .iter()
        .find(|c| {
            c.source_id == src
                && !c.is_modulation
                && c.target_param.is_none()
                && !matches!(c.target_id.as_str(), "out" | "master")
        })
        .map(|c| c.target_id.clone())
}

fn write_and_compile_workspace(dir: &Path, ws: &LaneWorkspace) -> CompiledGraph {
    let tracks_dir = dir.join("tracks");
    if tracks_dir.exists()
        && let Err(err) = std::fs::remove_dir_all(&tracks_dir)
    {
        panic!(
            "Failed to clean tracks dir `{}`: {err}",
            tracks_dir.display()
        );
    }
    write_vs(&dir.join("main.tona"), &ws.main_source);
    for lane in &ws.lanes {
        write_vs(&dir.join(&lane.path), &lane.source);
    }
    compile_clean_file(&dir.join("main.tona"))
}

#[test]
fn r49_f01_top_level_arrow_routing_with_note_letter_identifiers_and_pattern_glides() {
    let pipe_src = "a -> b -> out\nb1 -> fx\nc -> lead.cutoff\nx_osc -> b -> out\n";
    let tokens = match Lexer::new(pipe_src).tokenize() {
        Ok(toks) => toks,
        Err(err) => panic!("Lexer failed on pipe_src: {err}"),
    };
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "Expected 0 parser diagnostics, got {:?}",
        parser.diagnostics
    );
    assert_eq!(program.body.len(), 4, "Expected 4 top-level PipeStatements");
    for (idx, stmt) in program.body.iter().enumerate() {
        assert!(
            matches!(stmt, Statement::PipeStatement { .. }),
            "Statement #{idx} was misparsed as non-PipeStatement: {stmt:?}"
        );
    }

    let ref_gt = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "c = Lfo(3hz, shape: #sine)\n",
        "a = Saw(cutoff: 1200hz, gain: -9db)\n",
        "b = Distortion(drv: 4.0, mix: 0.35)\n",
        "c * 0.4 -> b.drive\n",
        "a > b\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let arrow_chain = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "c = Lfo(3hz, shape: #sine)\n",
        "a = Saw(cutoff: 1200hz, gain: -9db)\n",
        "b = Distortion(drv: 4.0, mix: 0.35)\n",
        "c * 0.4 -> b.drive\n",
        "a -> b -> out\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let pcm_ref = render_stereo(compile_clean_str(ref_gt), DETERMINISM_FRAMES_2048);
    let pcm_arrow = render_stereo(compile_clean_str(arrow_chain), DETERMINISM_FRAMES_2048);
    assert!(
        stereo_rms(&pcm_arrow) > MIN_AUDIBLE_RMS,
        "Expected audible PCM on `a -> b -> out`"
    );
    let diff = max_stereo_diff(&pcm_ref, &pcm_arrow);
    assert!(
        diff <= PCM_EQUIV_TOL,
        "`a -> b -> out` PCM diverged from `a > b`: max_diff={diff:.6e}"
    );

    // Lowercase & uppercase glides inside `[...]` patterns and uppercase `C4 -> G4` must still work.
    let glide_src = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\n",
        "lead = MonoSynth(glide: 80ms, gain: -8db)\n",
        "#m 1bar {\n",
        "    lead [c3 -> g3  C4 -> G4  c3(cutoff: 1200hz) -> eb3  d3@1 -> a3]\n",
        "}\nsong {\n    #m\n}\n",
    );
    let pcm_glide = render_stereo(compile_clean_str(glide_src), FRAMES_TWO_BEATS_48K);
    assert!(
        stereo_rms(&pcm_glide) > MIN_AUDIBLE_RMS,
        "Expected audible glide pattern output"
    );
}

#[test]
fn r49_f02_external_modulator_pipes_onto_inline_and_standalone_filter_stages() {
    let dir = TempDirGuard::new("f02_mod_pipes");
    write_stereo_multitone_wav(&dir.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);
    write_stereo_multitone_wav(&dir.path.join("audio/loop.wav"), FRAMES_FOUR_BEATS_48K);

    let vs_path = dir.path.join("f02.tona");
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "w = Lfo(3hz, shape: #sine)\n",
        "env = EnvelopeFollower(attack: 10ms, release: 80ms)\n",
        "s_lpf_scaled = Sample(\"hit.wav\", gain: -7db).lpf(cutoff: 800hz, res: 0.3).chorus(0.15)\n",
        "w * 120hz -> s_lpf_scaled.lpf\n",
        "s_lpf_direct = Sample(\"hit.wav\", gain: -7db).lpf(cutoff: 800hz, res: 0.3).chorus(0.15)\n",
        "w -> s_lpf_direct.lpf\n",
        "a_lpf_scaled = Audio(\"loop.wav\", gain: -7db).lpf(cutoff: 800hz, res: 0.3).chorus(0.15)\n",
        "w * 120hz -> a_lpf_scaled.lpf\n",
        "s_hpf_env = Sample(\"hit.wav\", gain: -7db).hpf(cutoff: 220hz, res: 0.3).reverb(mix: 0.1)\n",
        "env * 400hz -> s_hpf_env.hpf\n",
        "saw_hpf_env = Saw(gain: -8db).hpf(cutoff: 220hz, res: 0.3).chorus(0.12)\n",
        "env * 400hz -> saw_hpf_env.hpf\n",
        "s_bpf_mod = Sample(\"hit.wav\", gain: -7db).bpf(cutoff: 1.2khz, res: 0.4).chorus(0.15)\n",
        "w * 200hz -> s_bpf_mod.bpf\n",
        "s_notch_mod = Sample(\"hit.wav\", gain: -7db).notch(cutoff: 1khz, res: 0.3).reverb(mix: 0.1)\n",
        "w * 150hz -> s_notch_mod.notch\n",
        "saw_osc = Saw(gain: -8db)\n",
        "standalone_lpf = LowPass(cutoff: 900hz, res: 0.3)\n",
        "saw_osc -> standalone_lpf -> out\n",
        "saw_osc -> env\n",
        "#s 1bar {\n",
        "    s_lpf_scaled [C4:1bar] ; s_lpf_direct [C4:1bar]\n",
        "    a_lpf_scaled \"loop.wav\"\n",
        "    s_hpf_env [C4:1bar] ; saw_hpf_env [C3:1bar]\n",
        "    s_bpf_mod [C4:1bar] ; s_notch_mod [C4:1bar]\n",
        "    saw_osc [C3:1bar]\n",
        "}\nsong {\n    #s\n}\n",
    );
    write_vs(&vs_path, src);
    let graph = compile_clean_file(&vs_path);
    let (sg, ids) = compile_to_serialized_graph(&graph);

    let Some(&w_id) = ids.get("w") else {
        panic!("Missing node `w`");
    };
    let Some(&env_id) = ids.get("env") else {
        panic!("Missing node `env`");
    };
    let Some(&saw_id) = ids.get("saw_osc") else {
        panic!("Missing node `saw_osc`");
    };
    let Some(&standalone_id) = ids.get("standalone_lpf") else {
        panic!("Missing node `standalone_lpf`");
    };

    for (stem, mod_src_id) in [
        ("s_lpf_scaled", w_id),
        ("s_lpf_direct", w_id),
        ("a_lpf_scaled", w_id),
        ("s_hpf_env", env_id),
        ("saw_hpf_env", env_id),
        ("s_bpf_mod", w_id),
        ("s_notch_mod", w_id),
    ] {
        let Some(stage_name) = next_audio_stage_name(&graph, stem) else {
            panic!("Missing inline filter stage on `{stem}`");
        };
        let Some(&stage_id) = ids.get(&stage_name) else {
            panic!("Missing serialized NodeId for `{stage_name}`");
        };
        let cutoff_mod = count_paths_to_port(&sg, mod_src_id, stage_id, "cutoff");
        let in_audio = count_paths_to_port(&sg, mod_src_id, stage_id, "in");
        assert_eq!(
            (cutoff_mod, in_audio),
            (1, 0),
            "`{stem}` stage `{stage_name}` expected (cutoff_mod=1, in_audio=0), got ({cutoff_mod}, {in_audio})"
        );
    }

    let saw_in = count_paths_to_port(&sg, saw_id, standalone_id, "in");
    let saw_cutoff = count_paths_to_port(&sg, saw_id, standalone_id, "cutoff");
    assert_eq!(
        (saw_in, saw_cutoff),
        (1, 0),
        "`saw_osc -> standalone_lpf` expected (in_audio=1, cutoff_mod=0), got ({saw_in}, {saw_cutoff})"
    );

    let rendered = render_stereo(graph, FRAMES_TWO_BEATS_48K);
    assert!(
        stereo_rms(&rendered) > MIN_AUDIBLE_RMS,
        "Expected audible rendered output"
    );

    // DrumMachine without an inline filter stage must still reject bare `.lpf` / `.bpf`.
    let bad_drum =
        compile("bpm: 120\nw = Lfo(2hz)\ndrums = Drum(kit: #sub_boom)\nw * 120hz -> drums.lpf\n");
    assert!(
        bad_drum
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Expected error diagnostic on bare `drums.lpf` without inline filter stage"
    );
}

#[test]
fn r49_f03_tona_fmt_fix_named_node_bar_pipes_vs_inline_device_constructors() {
    let ref_via_b = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "w = Lfo(3hz, shape: #sine)\n",
        "a = Saw(gain: -9db)\n",
        "b = Distortion(drv: 4.0, mix: 0.35)\n",
        "w * 0.4 -> b.drive\n",
        "a > b\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let pcm_ref = render_stereo(compile_clean_str(ref_via_b), DETERMINISM_FRAMES_2048);

    let raw_bar = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "w = Lfo(3hz, shape: #sine)\n",
        "a = Saw(gain: -9db)\n",
        "b = Distortion(drv: 4.0, mix: 0.35)\n",
        "w * 0.4 |> b.drive\n",
        "a |> b |> out\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_bar = tona_fmt_fix(raw_bar);
    assert!(
        !fixed_bar.lines().any(|ln| ln.trim() == "a.b"),
        "`tona_fmt_fix` corrupted `a |> b |> out` into `a.b`:\n{fixed_bar}"
    );
    assert!(
        fixed_bar.lines().any(|ln| ln.trim() == "a -> b"),
        "Expected `a -> b` after `tona_fmt_fix`, got:\n{fixed_bar}"
    );
    assert!(
        fixed_bar
            .lines()
            .any(|ln| ln.trim() == "w * 0.4 -> b.drive"),
        "Expected `w * 0.4 -> b.drive` after `tona_fmt_fix`, got:\n{fixed_bar}"
    );
    assert_eq!(format_script(&fixed_bar), fixed_bar);
    let pcm_fixed = render_stereo(compile_clean_str(&fixed_bar), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_ref, &pcm_fixed) <= PCM_EQUIV_TOL,
        "`a |> b |> out` PCM diverged after `tona_fmt_fix`"
    );

    let non_note = tona_fmt_fix(concat!(
        "bpm: 120\n",
        "s_osc = Saw(gain: -9db) |> Chorus(0.15) |> out\n",
        "dist_fx = Distortion(drv: 4.0, mix: 0.35)\n",
        "s_osc |> dist_fx |> out\n",
        "#m 1bar {\n    s_osc [C3:1bar]\n}\nsong {\n    #m\n}\n",
    ));
    assert!(
        !non_note.lines().any(|ln| ln.trim() == "s_osc.dist_fx"),
        "`tona_fmt_fix` corrupted `s_osc |> dist_fx |> out` into `s_osc.dist_fx`:\n{non_note}"
    );
    assert!(
        non_note.contains(".chorus(0.15)")
            && non_note.lines().any(|ln| ln.trim() == "s_osc -> dist_fx"),
        "Expected inline `.chorus(0.15)` and named `s_osc -> dist_fx`, got:\n{non_note}"
    );
    assert!(!compile_clean_str(&non_note).nodes.is_empty());
}

#[test]
fn r49_f04_tona_fmt_and_canonical_order_preserve_top_level_note_letter_routing() {
    let unformatted = concat!(
        "bpm: 120\n",
        "a = Saw(gain: -9db)\n",
        "b = Distortion(drv: 4.0, mix: 0.35)\n",
        "b1 = Reverb(mix: 0.2)\n",
        "#m 1bar {\n    a [C4->G4  c3->g3]\n    a.note C4 -> G4\n}\n",
        "song {\n    #m\n}\n",
        "a->b  // master bus\n",
        "b -> b1\n",
    );
    let pass1 = format_script(unformatted);
    let pass2 = format_script(&pass1);
    assert_eq!(
        pass1, pass2,
        "`format_script` was not idempotent on note-letter `->` routing:\n--- pass1 ---\n{pass1}\n--- pass2 ---\n{pass2}"
    );
    assert!(
        pass1.lines().any(|ln| ln.trim() == "a -> b  // master bus"),
        "Expected spaced `a -> b  // master bus`, got:\n{pass1}"
    );
    assert!(
        pass1.lines().any(|ln| ln.trim() == "b -> b1"),
        "Expected spaced `b -> b1`, got:\n{pass1}"
    );
    let Some(pos_route) = pass1.find("a -> b") else {
        panic!("Missing `a -> b` in formatted output:\n{pass1}");
    };
    let Some(pos_song) = pass1.find("song {") else {
        panic!("Missing `song {{` in formatted output:\n{pass1}");
    };
    assert!(
        pos_route < pos_song,
        "Expected `a -> b` in CanonicalGroup::Routing above `song {{}}`, got:\n{pass1}"
    );
    assert!(
        pass1.lines().any(|ln| ln.trim() == "a.note C4->G4"),
        "Expected uppercase `C4 -> G4` outside brackets to format as compact `C4->G4`:\n{pass1}"
    );

    let multiline_chain = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "a = Saw(gain: -9db)\nfx = Distortion(drv: 4.0, mix: 0.35)\n",
        "a\n    .chorus(0.2)\n    .reverb(mix: 0.15)\n",
        "a -> fx -> out\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fmt_chain = format_script(multiline_chain);
    assert_eq!(format_script(&fmt_chain), fmt_chain);
    let pcm_raw = render_stereo(compile_clean_str(multiline_chain), DETERMINISM_FRAMES_2048);
    let pcm_fmt = render_stereo(compile_clean_str(&fmt_chain), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_raw, &pcm_fmt) <= PCM_EQUIV_TOL,
        "Multiline FX chain + `a -> fx -> out` PCM diverged after `format_script`:\n{fmt_chain}"
    );
}

#[test]
fn r49_f05_lane_workspace_mod_and_plugin_tracks_and_gt_pipe_roundtrip() {
    let dir = TempDirGuard::new("f05_lanes");
    write_stereo_multitone_wav(&dir.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);

    let orig = tona_fmt(concat!(
        "bpm: 122\nseed: 49\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\n",
        "macro energy = 0.5 { syn.drv: 1.0..6.0 }\n\n",
        "smp = Sample(\"hit.wav\", lpf: 1400hz, res: 0.25, drv: 2.5, gain: -6db)\n",
        "syn = Bass(cutoff: 380hz, res: 0.3, drv: 2.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
        "eff = Lead(cutoff: 1200hz, res: 0.2, drv: 1.5, gain: -9db)\n",
        "fx_sat = Saturation(drv: 0.4, mix: 0.35)\nfx_rev = Reverb(mix: 0.15)\n\n",
        "smp -> fx_sat -> fx_rev -> out\neff > fx_rev\n\n",
        "mix {\n    smp -4db\n    syn -3db\n    eff -6db\n}\n\n",
        "#intro 1bar {\n    smp [C4:1bar]\n    syn [C2:1bar]\n    eff [G3:1bar]\n}\n\n",
        "song {\n    #intro\n}\n",
    ));
    let ws0 = match explode_into_lane_files(&orig) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed on `orig`: {err}"),
    };
    let rejoined = join_lane_files(&ws0);
    assert_eq!(
        rejoined, orig,
        "Expected `join_lane_files(&explode_into_lane_files(&orig)) == orig`"
    );
    let g_ws0 = write_and_compile_workspace(&dir.path, &ws0);
    assert!(stereo_rms(&render_stereo(g_ws0, DETERMINISM_FRAMES_2048)) > MIN_AUDIBLE_RMS);

    let mod_plug_src = tona_fmt(concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\n",
        "mod = Saw(cutoff: 900hz, gain: -9db)\n",
        "plugin = Pluck(cutoff: 1400hz, gain: -9db)\n\n",
        "mix {\n    mod -4db\n    plugin -5db\n}\n\n",
        "#s 1bar {\n    mod [C3:1bar]\n    plugin [E4:1bar]\n}\n\n",
        "song {\n    #s\n}\n",
    ));
    let ws_mp = match explode_into_lane_files(&mod_plug_src) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed on `mod`/`plugin`: {err}"),
    };
    assert_eq!(join_lane_files(&ws_mp), mod_plug_src);

    for bad_kw in ["bpm", "loop"] {
        assert!(matches!(
            add_lane(&ws_mp, bad_kw, "Saw()"),
            Err(LaneWorkspaceError::InvalidTrackName(_))
        ));
    }

    let mutated = rename_lane(&ws_mp, "mod", "mod_lead")
        .and_then(|w| delete_lane(&w, "plugin"))
        .and_then(|w| add_lane(&w, "mod", "Sine(gain: -9db)"))
        .and_then(|w| add_lane(&w, "plugin", "Lead(cutoff: 1100hz, gain: -9db)"))
        .and_then(|w| {
            let rev: Vec<String> = w.lanes.iter().rev().map(|l| l.track.clone()).collect();
            reorder_lanes(&w, &rev)
        });
    let ws_done = match mutated {
        Ok(ws) => ws,
        Err(err) => panic!("`mod`/`plugin` LaneWorkspace mutations failed: {err}"),
    };
    let g_mp = write_and_compile_workspace(&dir.path, &ws_done);
    assert!(stereo_rms(&render_stereo(g_mp, DETERMINISM_FRAMES_2048)) > MIN_AUDIBLE_RMS);
    let joined_done = join_lane_files(&ws_done);
    assert_eq!(format_script(&joined_done), joined_done);
    assert!(!compile_clean_str(&joined_done).nodes.is_empty());
}
