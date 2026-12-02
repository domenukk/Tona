//! `tona-render`: Command-line tool to compile, render, analyze, compare against references,
//! and export `Tona` (`.tona`) compositions to WAV/FLAC/MP3/OGG audio, single-pass mixer stems,
//! instrument/melody packs, listening diagnostics, and constant-RAM GPU-computed shader video.

mod analysis_and_ref;
mod cli;
mod exports;

use std::{collections::BTreeMap, path::Path, process::ExitCode, time::Instant};

use tonalang::{
    compile,
    presets::get_presets,
    render_output::EncodedAudioFormat,
    runtime::{AudioRuntime, subsystems_and_video::MasterTempoMap},
    stem_export::build_isolated_track_graph,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
    workspace::{
        LoadedTonaInput, ProjectTreeSnapshot, TonaInputKind, build_canonical_project_tree,
        load_and_compile_input_path, package_project_tree_zip, write_project_tree_to_dir,
    },
};

use crate::{
    analysis_and_ref::{
        ReferenceCompareCliConfig, print_full_analysis, print_master_levels,
        run_reference_comparison,
    },
    cli::{
        CliOptions, CliParseOutcome, DEFAULT_START_BEAT, DEFAULT_WARM_TAIL_BEATS,
        FALLBACK_RENDER_DURATION_SECS, ZERO_WARM_TAIL_BEATS, parse_cli_options,
    },
    exports::{
        ExportTiming, RenderRequest, render_master, run_export_instruments, run_export_melody,
        run_export_mixer_stems, run_listen,
    },
};

fn validate_reference_input_path(path: &Path) -> Result<(), ExitCode> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => {
            eprintln!(
                "Error: Reference audio path '{}' is not a regular file.",
                path.display()
            );
            Err(ExitCode::FAILURE)
        }
        Err(err) => {
            eprintln!(
                "Error: Reference audio file '{}' could not be read: {err}",
                path.display()
            );
            Err(ExitCode::FAILURE)
        }
    }
}

struct CompiledCliSession {
    script_name: String,
    graph: CompiledGraph,
    tree: ProjectTreeSnapshot,
    loaded_input: Option<LoadedTonaInput>,
}

fn load_and_compile_graph(opts: &CliOptions) -> Result<CompiledCliSession, ExitCode> {
    if let Some(ref pid) = opts.preset_id {
        let presets = get_presets();
        let Some(p) = presets
            .iter()
            .find(|p| p.id == *pid || p.name.to_lowercase().contains(&pid.to_lowercase()))
        else {
            eprintln!("Error: Preset '{pid}' not found. Use --list-presets.");
            return Err(ExitCode::FAILURE);
        };
        let script_name = p.name.clone();
        println!("Compiling Tona preset: '{script_name}'...");
        let compile_res = compile(&p.code);
        let graph = extract_compiled_graph_or_report(&script_name, compile_res)?;
        let tree =
            build_canonical_project_tree(&p.code, &BTreeMap::new(), &BTreeMap::new(), Some(&p.id))
                .map_err(|err| {
                    eprintln!("Error building canonical project tree for preset '{pid}': {err}");
                    ExitCode::FAILURE
                })?;
        return Ok(CompiledCliSession {
            script_name,
            graph,
            tree,
            loaded_input: None,
        });
    }

    let Some(ref path) = opts.input_file else {
        eprintln!("Error: No input file or preset specified. Use --help for usage.");
        return Err(ExitCode::FAILURE);
    };

    let mut loaded = load_and_compile_input_path(path).map_err(|err| {
        eprintln!("{err}");
        ExitCode::FAILURE
    })?;
    let script_name = loaded.display_name.clone();
    let track_count = loaded.tree.track_files.len();
    let sample_count = loaded.tree.samples.len();
    match loaded.kind {
        TonaInputKind::ScriptFile => {
            println!("Compiling Tona: '{script_name}'...");
        }
        other => {
            println!(
                "Compiling Tona {}: '{script_name}' ({track_count} track file{}, {sample_count} sample{})...",
                other.display_label(),
                if track_count == 1 { "" } else { "s" },
                if sample_count == 1 { "" } else { "s" },
            );
        }
    }
    let compile_res = std::mem::replace(
        &mut loaded.compile_result,
        tonalang::types::CompileResult {
            ast: None,
            graph: None,
            diagnostics: Vec::new(),
        },
    );
    let graph = extract_compiled_graph_or_report(&script_name, compile_res)?;
    let tree = loaded.tree.clone();
    Ok(CompiledCliSession {
        script_name,
        graph,
        tree,
        loaded_input: Some(loaded),
    })
}

fn extract_compiled_graph_or_report(
    script_name: &str,
    compile_res: tonalang::types::CompileResult,
) -> Result<CompiledGraph, ExitCode> {
    let mut has_errors = false;
    for diag in &compile_res.diagnostics {
        eprintln!(
            "  [{}] {script_name}:{}:{} {}",
            diag.severity, diag.line, diag.column, diag.message
        );
        if diag.severity == SEVERITY_ERROR {
            has_errors = true;
        }
    }
    if has_errors {
        eprintln!("Compilation failed due to errors above.");
        return Err(ExitCode::FAILURE);
    }
    let Some(graph) = compile_res.graph else {
        eprintln!("Error: No audio graph produced.");
        return Err(ExitCode::FAILURE);
    };
    Ok(graph)
}

fn run_optional_exports(
    opts: &CliOptions,
    script_name: &str,
    graph: &CompiledGraph,
    tree: &ProjectTreeSnapshot,
    timing: ExportTiming,
) -> Result<bool, ExitCode> {
    if let Some(ref tree_dir) = opts.export_tree_dir {
        match write_project_tree_to_dir(tree, tree_dir) {
            Ok(written) => {
                println!(
                    "Exported modular project tree to '{}' ({} files: main.tona, project.json, {} track file{}, {} sample{}).",
                    tree_dir.display(),
                    written.len(),
                    tree.track_files.len(),
                    if tree.track_files.len() == 1 { "" } else { "s" },
                    tree.samples.len(),
                    if tree.samples.len() == 1 { "" } else { "s" },
                );
            }
            Err(err) => {
                eprintln!("Error exporting project tree: {err}");
                return Err(ExitCode::FAILURE);
            }
        }
    }
    if let Some(ref zip_path) = opts.export_tree_zip_path {
        let zip_bytes = package_project_tree_zip(tree).map_err(|err| {
            eprintln!("Error packaging project tree ZIP: {err}");
            ExitCode::FAILURE
        })?;
        if let Some(parent) = zip_path.parent().filter(|p| !p.as_os_str().is_empty())
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            eprintln!(
                "Error creating parent directory '{}': {err}",
                parent.display()
            );
            return Err(ExitCode::FAILURE);
        }
        if let Err(err) = std::fs::write(zip_path, &zip_bytes) {
            eprintln!("Error writing '{}': {err}", zip_path.display());
            return Err(ExitCode::FAILURE);
        }
        println!(
            "Exported modular project tree ZIP to '{}' ({} bytes, {} entries).",
            zip_path.display(),
            zip_bytes.len(),
            tree.relative_paths().len(),
        );
    }
    if let Some(ref join_path) = opts.join_script_path {
        let joined = tree.to_joined_single_file_source();
        if let Some(parent) = join_path.parent().filter(|p| !p.as_os_str().is_empty())
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            eprintln!(
                "Error creating parent directory '{}': {err}",
                parent.display()
            );
            return Err(ExitCode::FAILURE);
        }
        if let Err(err) = std::fs::write(join_path, joined.as_bytes()) {
            eprintln!("Error writing '{}': {err}", join_path.display());
            return Err(ExitCode::FAILURE);
        }
        println!(
            "Exported joined single-file script to '{}' ({} bytes).",
            join_path.display(),
            joined.len(),
        );
    }
    if let Some(ref dir) = opts.stems_dir
        && let Err(err) = run_export_mixer_stems(graph, dir, timing)
    {
        eprintln!("Error exporting mixer stems: {err}");
        return Err(ExitCode::FAILURE);
    }
    if let Some(ref melody_path) = opts.export_melody_path
        && let Err(err) = run_export_melody(graph, melody_path, &opts.solo_tracks, timing)
    {
        eprintln!("Error exporting melody: {err}");
        return Err(ExitCode::FAILURE);
    }
    if let Some(ref inst_dir) = opts.export_instruments_dir
        && let Err(err) = run_export_instruments(graph, inst_dir, timing)
    {
        eprintln!("Error exporting instruments: {err}");
        return Err(ExitCode::FAILURE);
    }
    if let Some(ref dir) = opts.listen_dir
        && let Err(err) = run_listen(
            graph,
            script_name,
            dir,
            timing.sample_rate,
            timing.beat_window,
        )
    {
        eprintln!("Error writing listening report: {err}");
        return Err(ExitCode::FAILURE);
    }
    let ran_subexport = opts.export_tree_dir.is_some()
        || opts.export_tree_zip_path.is_some()
        || opts.join_script_path.is_some()
        || opts.stems_dir.is_some()
        || opts.export_melody_path.is_some()
        || opts.export_instruments_dir.is_some()
        || opts.listen_dir.is_some();
    Ok(ran_subexport
        && opts.output_file.is_none()
        && !opts.needs_retained_master()
        && opts.video_file.is_none())
}

#[must_use]
fn compute_export_timing(opts: &CliOptions, graph: &CompiledGraph) -> ExportTiming {
    let beat_window = (opts.start_beat_opt.is_some() || opts.end_beat_opt.is_some()).then(|| {
        let start_beat = opts.start_beat_opt.unwrap_or(DEFAULT_START_BEAT);
        let end_beat = opts
            .end_beat_opt
            .unwrap_or_else(|| graph.loop_length_beats.max(start_beat));
        let warm_tail_beats = opts.warm_tail_beats_opt.unwrap_or(if start_beat > 0.0 {
            DEFAULT_WARM_TAIL_BEATS
        } else {
            ZERO_WARM_TAIL_BEATS
        });
        (start_beat, end_beat, warm_tail_beats)
    });
    let total_secs = opts.duration_secs.unwrap_or_else(|| {
        if let Some((start_beat, end_beat, _)) = beat_window
            && graph.bpm > 0.0
        {
            let tempo_map = MasterTempoMap::from_graph(graph);
            tempo_map.duration_secs_between(start_beat.max(0.0), end_beat.max(start_beat)) as f32
        } else if graph.loop_length_beats > 0.0 && graph.bpm > 0.0 {
            let tempo_map = MasterTempoMap::from_graph(graph);
            tempo_map.duration_secs_between(graph.entry_beat.max(0.0), graph.loop_length_beats)
                as f32
        } else {
            FALLBACK_RENDER_DURATION_SECS
        }
    });
    ExportTiming {
        total_secs,
        sample_rate: opts.sample_rate,
        bit_depth: opts.bit_depth,
        beat_window,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let opts = match parse_cli_options(&args) {
        CliParseOutcome::Options(o) => o,
        CliParseOutcome::EarlyExit(code) => return code,
    };
    for requested in [
        opts.output_file.as_deref(),
        opts.export_melody_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Err(err) = EncodedAudioFormat::from_path(requested).ensure_enabled() {
            eprintln!("Error exporting '{}': {err}", requested.display());
            return ExitCode::FAILURE;
        }
    }
    if let Some(ref ref_path) = opts.compare_reference
        && let Err(code) = validate_reference_input_path(ref_path)
    {
        return code;
    }
    let session = match load_and_compile_graph(&opts) {
        Ok(session) => session,
        Err(code) => return code,
    };
    let script_name = session.script_name;
    let mut graph = session.graph;
    let patch_base_dir = opts
        .input_file
        .as_deref()
        .and_then(|p| if p.is_dir() { Some(p) } else { p.parent() });
    let empty_ws = std::collections::BTreeMap::new();
    tonalang::lens::resolve_compiled_graph_patches(&mut graph, &empty_ws, patch_base_dir);
    let tree = session.tree;
    let loaded_input_guard = session.loaded_input;
    let timing = compute_export_timing(&opts, &graph);
    println!(
        "Graph compiled: {} nodes, {} connections, {} events across {:.1} beats (BPM: {:.1}).",
        graph.nodes.len(),
        graph.connections.len(),
        graph.events.len(),
        graph.loop_length_beats,
        graph.bpm
    );
    match run_optional_exports(&opts, &script_name, &graph, &tree, timing) {
        Ok(true) => return ExitCode::SUCCESS,
        Ok(false) => {}
        Err(code) => return code,
    }
    if !opts.solo_tracks.is_empty() {
        println!("Soloing track(s): {:?}", opts.solo_tracks);
        graph = build_isolated_track_graph(&graph, &opts.solo_tracks);
    }
    println!(
        "Rendering {:.2} seconds ({:.0} frames @ {:.0} Hz)...",
        timing.total_secs,
        timing.total_secs * timing.sample_rate,
        timing.sample_rate
    );
    let out_path = opts.resolve_out_path();
    let request = RenderRequest {
        total_secs: timing.total_secs,
        sample_rate: timing.sample_rate,
        bit_depth: timing.bit_depth,
        out_path: &out_path,
        retain_master: opts.needs_retained_master(),
        video_file: opts.video_file.as_deref(),
        video_resolution: opts.video_resolution,
        video_fps: opts.video_fps,
        video_preset: opts.video_preset,
        enable_external_io: opts.enable_external_io,
        beat_window: timing.beat_window,
        target_lufs: opts.target_lufs,
    };
    let mut runtime = AudioRuntime::new(timing.sample_rate);
    runtime.load_graph(graph.clone(), false);
    let start_instant = Instant::now();
    let outcome = match render_master(&mut runtime, &request) {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("Error rendering '{}': {err}", out_path.display());
            return ExitCode::FAILURE;
        }
    };
    let elapsed = start_instant.elapsed().as_secs_f64();
    let speedup = if elapsed > 0.0 {
        outcome.levels.duration_secs / elapsed
    } else {
        0.0
    };
    println!(
        "Render complete in {elapsed:.2}s ({speedup:.1}x realtime, {} frames, {} engine passes).",
        outcome.frames,
        runtime.engine_pass_count()
    );
    println!("Exported master to: {}", out_path.display());
    print_master_levels(&outcome.levels);

    if let Some(master) = outcome.retained.as_ref() {
        if opts.needs_analysis()
            && let Err(err) = print_full_analysis(
                timing.sample_rate,
                &graph,
                master,
                opts.analyze_json.as_deref(),
            )
        {
            eprintln!("Error during audio analysis: {err}");
            return ExitCode::FAILURE;
        }
        if let Some(ref ref_path) = opts.compare_reference {
            let cmp_cfg = ReferenceCompareCliConfig {
                reference_path: ref_path,
                reference_offset_secs: opts.reference_offset_secs,
                auto_align: opts.auto_align,
                compare_json_path: opts.compare_json.as_deref(),
            };
            if let Err(err) = run_reference_comparison(timing.sample_rate, &graph, master, &cmp_cfg)
            {
                eprintln!(
                    "Error comparing against reference '{}': {err}",
                    ref_path.display()
                );
                return ExitCode::FAILURE;
            }
        }
    }
    drop(loaded_input_guard);
    ExitCode::SUCCESS
}
