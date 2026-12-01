//! `tona-measure`: Multi-track stem metering, mastering file quality gate, reference comparator,
//! and lexer conciseness profiler for Tona.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::ExitCode,
    str::FromStr,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use audio_engine::stem_separation::{
    BEATS_PER_BAR, DEFAULT_COMPARE_BPM, DEFAULT_MAX_SXS_WINDOWS, DEFAULT_SXS_WINDOW_BARS,
};
use serde::Serialize;
use tonalang::{
    analysis::{
        AudioAnalysisReport, AudioAnalyzer, DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS, DeliveryTarget,
        FileAnalysisOptions, PlaybackDevice, ReferenceAlignMode, ReferenceCompareRequest,
        analyze_audio_file, compare_audio_files, compare_rendered_to_reference_file,
        export_simulated_device_wav, format_file_quality_report,
        format_reference_comparison_markdown,
    },
    audio_engine_bridge::{create_audio_module, module_registry, resolve_canonical_module},
    compile_with_base_dir,
    lexer::Lexer,
    runtime::{AudioRuntime, subsystems_and_video::MasterTempoMap},
    types::{CompiledGraph, TokenType, constants::DEFAULT_RENDER_SAMPLE_RATE_HZ},
};

const DIAGNOSTIC_SEVERITY_ERROR: &str = "error";

const EXIT_OK: u8 = 0;
const EXIT_DEFECTS: u8 = 1;
const EXIT_IO_OR_USAGE: u8 = 2;
const DEFAULT_FALLBACK_DURATION_SECS: f32 = 320.0;
const MIN_SAMPLE_RATE_HZ: u32 = 8000;
const MAX_SAMPLE_RATE_HZ: u32 = 192_000;
/// Hard ceiling on total parallel render workers (`1` master + up to `3` stem workers = `4`).
const MAX_STEM_POOL_WORKERS: usize = 3;
const BIN_NAME: &str = "tona-measure";
const BIN_VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP_TEXT: &str = "\
tona-measure — Tona stem metering, audio mastering gate, reference comparison & token profiler

USAGE:
  tona-measure <INPUT.tona> [-d <SECS>] [-s <SAMPLE_RATE>]
  tona-measure --tokens <FILE.tona> [FILE.tona ...]
  tona-measure --analyze-audio <AUDIO> [--device-check] [--target <TARGET>]
               [--simulate-device <DEVICE> [-o <OUT.wav>]] [--json <PATH>]
  tona-measure --reference <REF_AUDIO> <CANDIDATE.tona_or_audio> [--bpm <BPM>]
               [--beats-per-bar <BPB>] [--reference-offset <SECS> | --auto-align]
               [--max-align-search <SECS>] [--candidate-offset <SECS>]
               [-d <SECS>] [-s <SAMPLE_RATE>] [--target <TARGET>] [--json <PATH>]
  tona-measure -h | --help | -V | --version

EXIT CODES (--analyze-audio):
  0  Clean (advisories do not fail the run)
  1  Hard technical defect detected (clipping, true peak > 0 dBTP, DC, clicks, zipper, phase, silent)
  2  I/O, decode, compilation, or command-line usage error

TARGETS: auto, club, streaming, mobile, ambient, deep_house, dub_techno, lofi, boom_bap
DEVICES: studio, laptop, phone, earbuds, mono";

#[derive(Debug, Clone)]
struct ConcisenessMetrics {
    tokens: usize,
    honest_lines: usize,
    raw_lines: usize,
}

#[derive(Debug, Clone)]
struct AnalyzeAudioArgs {
    audio_path: PathBuf,
    device_check: bool,
    target: DeliveryTarget,
    simulate_device: Option<PlaybackDevice>,
    sim_out: Option<PathBuf>,
    json_out: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct ReferenceArgs {
    ref_path: PathBuf,
    candidate_path: PathBuf,
    bpm: Option<f64>,
    beats_per_bar: Option<f64>,
    ref_offset: Option<f64>,
    auto_align: bool,
    max_align_search: f64,
    candidate_offset: f64,
    sxs_window_bars: usize,
    max_sxs_windows: usize,
    duration_secs: Option<f32>,
    sample_rate: u32,
    target: DeliveryTarget,
    json_out: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct StemMeasureArgs {
    input_path: PathBuf,
    duration_secs: Option<f32>,
    sample_rate: u32,
}

#[derive(Debug, Clone)]
struct StemMetric {
    name: String,
    node_type: String,
    event_count: usize,
    first_beat: f64,
    last_beat: f64,
    report: AudioAnalysisReport,
}

fn next_flag_value<'a>(args: &'a [String], idx: &mut usize, flag: &str) -> Result<&'a str, String> {
    *idx += 1;
    args.get(*idx)
        .map(String::as_str)
        .ok_or_else(|| format!("missing value after '{flag}'"))
}

fn parse_positive_f64(raw: &str, flag: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|e| format!("invalid number '{raw}' for '{flag}': {e}"))?;
    if !v.is_finite() || v <= 0.0 {
        return Err(format!("'{flag}' must be finite and > 0 (got '{raw}')"));
    }
    Ok(v)
}

fn parse_nonneg_f64(raw: &str, flag: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|e| format!("invalid number '{raw}' for '{flag}': {e}"))?;
    if !v.is_finite() || v < 0.0 {
        return Err(format!("'{flag}' must be finite and >= 0 (got '{raw}')"));
    }
    Ok(v)
}

fn parse_sample_rate(raw: &str, flag: &str) -> Result<u32, String> {
    let v = parse_positive_f64(raw, flag)?;
    let sr = v.round() as u32;
    if !(MIN_SAMPLE_RATE_HZ..=MAX_SAMPLE_RATE_HZ).contains(&sr) {
        return Err(format!(
            "'{flag}' must be within {MIN_SAMPLE_RATE_HZ}..={MAX_SAMPLE_RATE_HZ} Hz (got {sr})"
        ));
    }
    Ok(sr)
}

fn write_json_file<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut payload =
        serde_json::to_string_pretty(value).map_err(|e| format!("JSON serialize failed: {e}"))?;
    payload.push('\n');
    std::fs::write(path, payload)
        .map_err(|e| format!("could not write JSON report '{}': {e}", path.display()))
}

fn compile_tona_file(path: &Path) -> Result<CompiledGraph, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    let base_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let res = compile_with_base_dir(&source, base_dir);
    let errors: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == DIAGNOSTIC_SEVERITY_ERROR)
        .map(|d| format!("line {}: {}", d.line, d.message))
        .collect();
    if !errors.is_empty() {
        return Err(format!(
            "compilation errors in '{}':\n  {}",
            path.display(),
            errors.join("\n  ")
        ));
    }
    res.graph.ok_or_else(|| {
        format!(
            "compilation of '{}' produced no audio graph",
            path.display()
        )
    })
}

fn compute_graph_duration_secs(graph: &CompiledGraph, override_secs: Option<f32>) -> f32 {
    if let Some(d) = override_secs {
        return d;
    }
    if graph.loop_length_beats > 0.0 && graph.bpm > 0.0 {
        let tempo_map = MasterTempoMap::from_graph(graph);
        let dur = tempo_map.duration_secs_between(0.0, graph.loop_length_beats);
        if dur.is_finite() && dur > 0.0 {
            return dur as f32;
        }
    }
    DEFAULT_FALLBACK_DURATION_SECS
}

fn count_non_trivia_tokens(source: &str) -> Result<usize, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    Ok(tokens
        .iter()
        .filter(|t| t.token_type != TokenType::Eof)
        .count())
}

fn measure_file(path: &Path) -> Result<ConcisenessMetrics, String> {
    let source =
        std::fs::read_to_string(path).map_err(|e| format!("reading '{}': {e}", path.display()))?;
    let tokens = count_non_trivia_tokens(&source)?;
    let raw_lines = source.lines().count();
    let honest_lines = source
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with("//")
        })
        .count();
    Ok(ConcisenessMetrics {
        tokens,
        honest_lines,
        raw_lines,
    })
}

fn run_token_mode(files: &[String]) -> ExitCode {
    if files.is_empty() {
        eprintln!("Usage: {BIN_NAME} --tokens <FILE.tona> [FILE.tona ...]");
        return ExitCode::FAILURE;
    }
    println!("| File | Non-trivia tokens | Honest lines | Raw lines |");
    println!("| :--- | ---: | ---: | ---: |");
    let mut had_error = false;
    for file in files {
        let path = PathBuf::from(file);
        match measure_file(&path) {
            Ok(m) => println!(
                "| `{}` | {} | {} | {} |",
                path.display(),
                m.tokens,
                m.honest_lines,
                m.raw_lines
            ),
            Err(e) => {
                eprintln!("Error measuring '{}': {e}", path.display());
                had_error = true;
            }
        }
    }
    if had_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn parse_analyze_audio_args(tail: &[String]) -> Result<AnalyzeAudioArgs, String> {
    let mut audio_path: Option<PathBuf> = None;
    let mut device_check = false;
    let mut target = DeliveryTarget::Auto;
    let mut simulate_device: Option<PlaybackDevice> = None;
    let mut sim_out: Option<PathBuf> = None;
    let mut json_out: Option<PathBuf> = None;

    let mut i = 0_usize;
    while i < tail.len() {
        match tail[i].as_str() {
            "--device-check" => device_check = true,
            "--target" => {
                target = DeliveryTarget::from_str(next_flag_value(tail, &mut i, "--target")?)?;
            }
            "--simulate-device" => {
                simulate_device = Some(PlaybackDevice::from_str(next_flag_value(
                    tail,
                    &mut i,
                    "--simulate-device",
                )?)?);
            }
            "-o" | "--output" | "--sim-out" => {
                let flag = tail[i].as_str();
                sim_out = Some(PathBuf::from(next_flag_value(tail, &mut i, flag)?));
            }
            "--json" | "--out" => {
                let flag = tail[i].as_str();
                json_out = Some(PathBuf::from(next_flag_value(tail, &mut i, flag)?));
            }
            arg if arg.starts_with('-') => {
                return Err(format!("unknown option '{arg}' for --analyze-audio"));
            }
            positional if audio_path.is_none() => audio_path = Some(PathBuf::from(positional)),
            extra => {
                return Err(format!(
                    "unexpected extra argument '{extra}' for --analyze-audio"
                ));
            }
        }
        i += 1;
    }
    let path = audio_path.ok_or("missing <AUDIO> path after --analyze-audio")?;
    Ok(AnalyzeAudioArgs {
        audio_path: path,
        device_check,
        target,
        simulate_device,
        sim_out,
        json_out,
    })
}

fn default_simulated_wav_path(input: &Path, device: PlaybackDevice) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audio");
    let filename = format!("{stem}_{device}.wav");
    input
        .parent()
        .map_or_else(|| PathBuf::from(&filename), |p| p.join(&filename))
}

fn run_analyze_audio_mode(tail: &[String]) -> ExitCode {
    let cfg = match parse_analyze_audio_args(tail) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_IO_OR_USAGE);
        }
    };
    if let Some(device) = cfg.simulate_device {
        let out_path = cfg
            .sim_out
            .unwrap_or_else(|| default_simulated_wav_path(&cfg.audio_path, device));
        return match export_simulated_device_wav(&cfg.audio_path, device, &out_path) {
            Ok(()) => {
                println!(
                    "Simulated {device} audio exported to: {}",
                    out_path.display()
                );
                ExitCode::from(EXIT_OK)
            }
            Err(e) => {
                eprintln!("device simulation failed: {e}");
                ExitCode::from(EXIT_IO_OR_USAGE)
            }
        };
    }

    let opts = FileAnalysisOptions::default()
        .with_device_check(cfg.device_check)
        .with_target(cfg.target);
    let report = match analyze_audio_file(&cfg.audio_path, opts) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("analysis failed: {e}");
            return ExitCode::from(EXIT_IO_OR_USAGE);
        }
    };
    print!("{}", format_file_quality_report(&report));
    if let Some(ref json_path) = cfg.json_out
        && let Err(e) = write_json_file(json_path, &report)
    {
        eprintln!("{e}");
        return ExitCode::from(EXIT_IO_OR_USAGE);
    }
    if report.ok {
        ExitCode::from(EXIT_OK)
    } else {
        ExitCode::from(EXIT_DEFECTS)
    }
}

fn parse_reference_args(tail: &[String]) -> Result<ReferenceArgs, String> {
    let mut ref_path: Option<PathBuf> = None;
    let mut candidate_path: Option<PathBuf> = None;
    let mut bpm: Option<f64> = None;
    let mut beats_per_bar: Option<f64> = None;
    let mut ref_offset: Option<f64> = None;
    let mut auto_align = false;
    let mut max_align_search = DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS;
    let mut candidate_offset = 0.0_f64;
    let mut sxs_window_bars = DEFAULT_SXS_WINDOW_BARS;
    let mut max_sxs_windows = DEFAULT_MAX_SXS_WINDOWS;
    let mut duration_secs: Option<f32> = None;
    let mut sample_rate = DEFAULT_RENDER_SAMPLE_RATE_HZ;
    let mut target = DeliveryTarget::Auto;
    let mut json_out: Option<PathBuf> = None;

    let mut i = 0_usize;
    while i < tail.len() {
        let arg = tail[i].as_str();
        match arg {
            "--bpm" => {
                bpm = Some(parse_positive_f64(
                    next_flag_value(tail, &mut i, arg)?,
                    arg,
                )?);
            }
            "--beats-per-bar" => {
                beats_per_bar = Some(parse_positive_f64(
                    next_flag_value(tail, &mut i, arg)?,
                    arg,
                )?);
            }
            "--reference-offset" => {
                ref_offset = Some(parse_nonneg_f64(next_flag_value(tail, &mut i, arg)?, arg)?);
            }
            "--auto-align" => auto_align = true,
            "--max-align-search" => {
                max_align_search = parse_positive_f64(next_flag_value(tail, &mut i, arg)?, arg)?;
            }
            "--candidate-offset" => {
                candidate_offset = parse_nonneg_f64(next_flag_value(tail, &mut i, arg)?, arg)?;
            }
            "--sxs-bars" => {
                let raw = next_flag_value(tail, &mut i, arg)?;
                sxs_window_bars = raw.parse().map_err(|e| format!("invalid '{arg}': {e}"))?;
            }
            "--sxs-windows" => {
                let raw = next_flag_value(tail, &mut i, arg)?;
                max_sxs_windows = raw.parse().map_err(|e| format!("invalid '{arg}': {e}"))?;
            }
            "-d" | "--duration" => {
                duration_secs =
                    Some(parse_positive_f64(next_flag_value(tail, &mut i, arg)?, arg)? as f32);
            }
            "-s" | "--sample-rate" => {
                sample_rate = parse_sample_rate(next_flag_value(tail, &mut i, arg)?, arg)?;
            }
            "--target" => {
                target = DeliveryTarget::from_str(next_flag_value(tail, &mut i, arg)?)?;
            }
            "--json" => json_out = Some(PathBuf::from(next_flag_value(tail, &mut i, arg)?)),
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option '{flag}' for --reference"));
            }
            pos if ref_path.is_none() => ref_path = Some(PathBuf::from(pos)),
            pos if candidate_path.is_none() => candidate_path = Some(PathBuf::from(pos)),
            extra => {
                return Err(format!(
                    "unexpected extra argument '{extra}' for --reference"
                ));
            }
        }
        i += 1;
    }
    if auto_align && ref_offset.is_some() {
        return Err("cannot combine --reference-offset with --auto-align".into());
    }
    Ok(ReferenceArgs {
        ref_path: ref_path.ok_or("missing <REF_AUDIO> path after --reference")?,
        candidate_path: candidate_path.ok_or("missing <CANDIDATE.tona_or_audio> path")?,
        bpm,
        beats_per_bar,
        ref_offset,
        auto_align,
        max_align_search,
        candidate_offset,
        sxs_window_bars,
        max_sxs_windows,
        duration_secs,
        sample_rate,
        target,
        json_out,
    })
}

fn is_tona_script_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tona") || e.eq_ignore_ascii_case("vs"))
}

fn run_reference_mode(tail: &[String]) -> ExitCode {
    let cfg = match parse_reference_args(tail) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_IO_OR_USAGE);
        }
    };
    let align_mode = if cfg.auto_align {
        ReferenceAlignMode::AutoOnset {
            max_search_secs: cfg.max_align_search,
        }
    } else {
        ReferenceAlignMode::ExactOffsetSecs(cfg.ref_offset.unwrap_or(0.0))
    };

    let report_res = if is_tona_script_path(&cfg.candidate_path) {
        match compile_tona_file(&cfg.candidate_path) {
            Ok(graph) => {
                let dur = compute_graph_duration_secs(&graph, cfg.duration_secs);
                let mut rt = AudioRuntime::new(cfg.sample_rate as f32);
                rt.load_graph(graph.clone(), false);
                let (left, right) = rt.render_offline(dur);
                let req = ReferenceCompareRequest::new(cfg.bpm.unwrap_or(graph.bpm))
                    .with_beats_per_bar(cfg.beats_per_bar.unwrap_or_else(|| graph.beats_per_bar()))
                    .with_align_mode(align_mode)
                    .with_candidate_offset_secs(cfg.candidate_offset)
                    .with_sxs_window_bars(cfg.sxs_window_bars)
                    .with_max_sxs_windows(cfg.max_sxs_windows)
                    .with_target(cfg.target);
                compare_rendered_to_reference_file(
                    &cfg.ref_path,
                    &left,
                    &right,
                    cfg.sample_rate,
                    &req,
                    Some(&graph),
                )
            }
            Err(e) => Err(e),
        }
    } else {
        let req = ReferenceCompareRequest::new(cfg.bpm.unwrap_or(DEFAULT_COMPARE_BPM))
            .with_beats_per_bar(cfg.beats_per_bar.unwrap_or(BEATS_PER_BAR))
            .with_align_mode(align_mode)
            .with_candidate_offset_secs(cfg.candidate_offset)
            .with_sxs_window_bars(cfg.sxs_window_bars)
            .with_max_sxs_windows(cfg.max_sxs_windows)
            .with_target(cfg.target);
        compare_audio_files(&cfg.ref_path, &cfg.candidate_path, &req)
    };

    let report = match report_res {
        Ok(r) => r,
        Err(e) => {
            eprintln!("reference comparison failed: {e}");
            return ExitCode::from(EXIT_IO_OR_USAGE);
        }
    };
    print!("{}", format_reference_comparison_markdown(&report));
    if let Some(ref json_path) = cfg.json_out
        && let Err(e) = write_json_file(json_path, &report)
    {
        eprintln!("{e}");
        return ExitCode::from(EXIT_IO_OR_USAGE);
    }
    ExitCode::from(EXIT_OK)
}

fn parse_stem_measure_args(tail: &[String]) -> Result<StemMeasureArgs, String> {
    let mut input_path: Option<PathBuf> = None;
    let mut duration_secs: Option<f32> = None;
    let mut sample_rate = DEFAULT_RENDER_SAMPLE_RATE_HZ;
    let mut i = 0_usize;
    while i < tail.len() {
        let arg = tail[i].as_str();
        match arg {
            "-d" | "--duration" => {
                duration_secs =
                    Some(parse_positive_f64(next_flag_value(tail, &mut i, arg)?, arg)? as f32);
            }
            "-s" | "--sample-rate" => {
                sample_rate = parse_sample_rate(next_flag_value(tail, &mut i, arg)?, arg)?;
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option '{flag}'")),
            pos if input_path.is_none() => input_path = Some(PathBuf::from(pos)),
            extra => return Err(format!("unexpected extra argument '{extra}'")),
        }
        i += 1;
    }
    Ok(StemMeasureArgs {
        input_path: input_path.ok_or("missing <INPUT.tona> path")?,
        duration_secs,
        sample_rate,
    })
}

fn is_sound_generator(module_type: &str) -> bool {
    let canonical = resolve_canonical_module(module_type);
    if module_registry()
        .get_registered_modules()
        .iter()
        .any(|m| m.name == canonical && (m.category == "synth" || m.category == "rhythm"))
    {
        return true;
    }
    let node = create_audio_module(&canonical);
    let def = node.definition();
    let has_out = def
        .outputs
        .iter()
        .any(|p| p.data_types.contains(&audio_engine::graph::DataType::Audio));
    let needs_in = def.inputs.iter().any(|p| {
        p.data_types.contains(&audio_engine::graph::DataType::Audio) && p.required.is_mandatory()
    });
    has_out && !needs_in
}

fn collect_instrument_targets(graph: &CompiledGraph) -> Vec<String> {
    let mut targets = BTreeSet::new();
    for ev in &graph.events {
        if !ev.target_id.is_empty()
            && graph
                .nodes
                .get(&ev.target_id)
                .is_some_and(|cfg| is_sound_generator(&cfg.module_type))
        {
            targets.insert(ev.target_id.clone());
        }
    }
    targets.into_iter().collect()
}

fn get_downstream_nodes(graph: &CompiledGraph, target_id: &str) -> BTreeSet<String> {
    let mut reachable = BTreeSet::new();
    let mut queue = vec![target_id.to_string()];
    reachable.insert(target_id.to_string());
    while let Some(curr) = queue.pop() {
        for conn in &graph.connections {
            if conn.source_id == curr && reachable.insert(conn.target_id.clone()) {
                queue.push(conn.target_id.clone());
            }
        }
    }
    reachable
}

fn measure_single_stem(graph: &CompiledGraph, target_id: &str, dur: f32, sr: f32) -> StemMetric {
    let node_type = graph
        .nodes
        .get(target_id)
        .map_or("Unknown", |n| n.module_type.as_str());
    let mut event_count = 0_usize;
    let mut first_beat = f64::INFINITY;
    let mut last_beat = 0.0_f64;
    for ev in graph.events.iter().filter(|e| e.target_id == target_id) {
        event_count += 1;
        first_beat = first_beat.min(ev.time_in_beats);
        last_beat = last_beat.max(ev.time_in_beats);
    }
    let downstream = get_downstream_nodes(graph, target_id);
    let mut stem_graph = graph.clone();
    stem_graph
        .events
        .retain(|ev| downstream.contains(&ev.target_id));
    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(stem_graph, false);
    let (left, right) = runtime.render_offline(dur);
    let report = AudioAnalyzer::new(sr).analyze(&left, &right, graph.bpm);
    println!(
        "  [Stem] {target_id:<18} done. (Peak: {:.1} dBFS | LUFS: {:.1})",
        report.peak_db_l.max(report.peak_db_r),
        report.integrated_lufs
    );
    StemMetric {
        name: target_id.to_string(),
        node_type: node_type.to_string(),
        event_count,
        first_beat: if first_beat.is_infinite() {
            0.0
        } else {
            first_beat
        },
        last_beat,
        report,
    }
}

fn print_stem_reports(stems: &[StemMetric], mix: &AudioAnalysisReport, beats_per_bar: f64) {
    let bpb = beats_per_bar.max(0.5);
    println!("### Comprehensive Per-Track & Instrument Metering\n");
    println!(
        "| Instrument / Stem | Node Type | Events | Active Bars | Peak (dBFS) | True Peak (dBTP) | RMS (dBFS) | Integrated LUFS | Crest (dB) | Phase | Stereo Width | Centroid |"
    );
    println!(
        "| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |"
    );
    for st in stems {
        let r = &st.report;
        println!(
            "| **{}** | `{}` | {} | Bars {}-{} | {:.2} dB | {:.2} dBTP | {:.2} dB | **{:.2} LUFS** | {:.2} dB | {:.3} | {:.2} | {:.0} Hz |",
            st.name,
            st.node_type,
            st.event_count,
            (st.first_beat / bpb).floor() as usize,
            (st.last_beat / bpb).ceil() as usize,
            r.peak_db_l.max(r.peak_db_r),
            r.true_peak_db_l.max(r.true_peak_db_r),
            f32::midpoint(r.rms_db_l, r.rms_db_r),
            r.integrated_lufs,
            r.crest_factor_db,
            r.phase_correlation,
            r.stereo_width,
            r.spectral_centroid_hz,
        );
    }
    println!(
        "| **FULL MASTER MIX** | `Master Sum` | ALL | Full Track | **{:.2} dB** | **{:.2} dBTP** | **{:.2} dB** | **{:.2} LUFS** | **{:.2} dB** | **{:.3}** | **{:.2}** | **{:.0} Hz** |\n",
        mix.peak_db_l.max(mix.peak_db_r),
        mix.true_peak_db_l.max(mix.true_peak_db_r),
        f32::midpoint(mix.rms_db_l, mix.rms_db_r),
        mix.integrated_lufs,
        mix.crest_factor_db,
        mix.phase_correlation,
        mix.stereo_width,
        mix.spectral_centroid_hz,
    );

    println!("### Multi-Band Spectral Energy Distribution Matrix\n");
    println!(
        "| Instrument / Stem | Sub (20-60 Hz) | Low (60-250 Hz) | Low-Mid (250-1k Hz) | High-Mid (1k-4k Hz) | High (4k-10k Hz) | Air (10k-20k Hz) | Spectral Focus |"
    );
    println!("| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |");
    for st in stems {
        let s = &st.report.spectral;
        let sub_p = s.sub_pct * 100.0;
        let low_p = s.low_pct * 100.0;
        let mid_p = s.mid_pct * 100.0;
        let hi_p = s.high_pct * 100.0;
        let air_p = s.air_pct * 100.0;
        let focus = if sub_p + low_p > 60.0 {
            "Bass Foundation"
        } else if mid_p > 40.0 {
            "Harmonic Body"
        } else if hi_p + air_p > 40.0 {
            "Top-End Sizzle"
        } else {
            "Full-Range Lead"
        };
        println!(
            "| **{}** | {:.1} dB ({sub_p:.1}%) | {:.1} dB ({low_p:.1}%) | {:.1} dB | {:.1} dB | {:.1} dB ({hi_p:.1}%) | {:.1} dB ({air_p:.1}%) | *{focus}* |",
            st.name, s.sub_db, s.low_db, s.low_mid_db, s.high_mid_db, s.high_db, s.air_db,
        );
    }

    println!("\n### Dynamic Acoustic Headroom & Spectral Masking Audit\n");
    let mut clusters: BTreeMap<&str, Vec<&StemMetric>> = BTreeMap::new();
    for st in stems {
        let (s, c) = (&st.report.spectral, st.report.spectral_centroid_hz);
        let bucket = if s.sub_pct > 0.35 || c < 120.0 {
            "Sub-Bass (20-60 Hz)"
        } else if s.low_pct > 0.40 || c < 300.0 {
            "Low-End & Punch (60-250 Hz)"
        } else if s.mid_pct > 0.40 || (300.0..2500.0).contains(&c) {
            "Mid-Range Core (250-2.5k Hz)"
        } else {
            "Highs & Air (>2.5k Hz)"
        };
        clusters.entry(bucket).or_default().push(st);
    }
    for (band_name, cluster) in &clusters {
        println!("- **{band_name}** ({} active tracks):", cluster.len());
        for st in cluster {
            println!(
                "   - **{}** (`{}`): Peak {:.1} dBFS | Centroid {:.0} Hz | Phase: {:.2} | Width: {:.2}",
                st.name,
                st.node_type,
                st.report.peak_db_l.max(st.report.peak_db_r),
                st.report.spectral_centroid_hz,
                st.report.phase_correlation,
                st.report.stereo_width,
            );
        }
        println!();
    }
}

fn run_stem_measure_mode(tail: &[String]) -> ExitCode {
    let cfg = match parse_stem_measure_args(tail) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_IO_OR_USAGE);
        }
    };
    println!(
        "Compiling '{}' for track & stem measurement...",
        cfg.input_path.display()
    );
    let graph = match compile_tona_file(&cfg.input_path) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let sr = cfg.sample_rate as f32;
    let total_secs = compute_graph_duration_secs(&graph, cfg.duration_secs);
    let target_ids = collect_instrument_targets(&graph);
    let pool_size = target_ids.len().min(MAX_STEM_POOL_WORKERS);
    println!(
        "Rendering master mix and {} stems ({} bounded workers) across {:.1}s ({:.1} BPM, {} Hz)...",
        target_ids.len(),
        pool_size + 1,
        total_secs,
        graph.bpm,
        cfg.sample_rate
    );

    let next_idx = AtomicUsize::new(0);
    let collected: Mutex<Vec<StemMetric>> = Mutex::new(Vec::with_capacity(target_ids.len()));

    let full_mix = thread::scope(|s| {
        let master_handle = s.spawn(|| {
            let mut rt = AudioRuntime::new(sr);
            rt.load_graph(graph.clone(), false);
            let (ml, mr) = rt.render_offline(total_secs);
            let rep = AudioAnalyzer::new(sr).analyze(&ml, &mr, graph.bpm);
            println!(
                "  [Master Mix] Render & Analysis complete! (Peak: {:.1} dBFS | LUFS: {:.1})",
                rep.peak_db_l.max(rep.peak_db_r),
                rep.integrated_lufs
            );
            rep
        });

        let mut workers = Vec::with_capacity(pool_size);
        for _ in 0..pool_size {
            workers.push(s.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    let Some(tid) = target_ids.get(idx) else {
                        break;
                    };
                    let metric = measure_single_stem(&graph, tid, total_secs, sr);
                    match collected.lock() {
                        Ok(mut guard) => guard.push(metric),
                        Err(poisoned) => poisoned.into_inner().push(metric),
                    }
                }
            }));
        }

        for w in workers {
            if let Err(_panic) = w.join() {
                eprintln!("stem render worker panicked");
                std::process::exit(1);
            }
        }
        match master_handle.join() {
            Ok(rep) => rep,
            Err(_panic) => {
                eprintln!("master render worker panicked");
                std::process::exit(1);
            }
        }
    });

    let mut stem_metrics = match collected.into_inner() {
        Ok(v) => v,
        Err(poisoned) => poisoned.into_inner(),
    };
    stem_metrics.sort_by(|a, b| a.name.cmp(&b.name));

    println!("\n=========================================================================");
    println!("COMPLETE MULTI-TRACK STEM & INSTRUMENT MEASUREMENT REPORT");
    println!("=========================================================================");
    println!("File: {}", cfg.input_path.display());
    println!(
        "Duration: {total_secs:.1}s ({:.0} samples @ {} Hz)\n",
        total_secs * sr,
        cfg.sample_rate
    );
    print_stem_reports(&stem_metrics, &full_mix, graph.beats_per_bar());
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(first) = args.get(1).map(String::as_str) else {
        eprintln!("{HELP_TEXT}");
        return ExitCode::from(EXIT_IO_OR_USAGE);
    };
    match first {
        "-h" | "--help" => {
            println!("{HELP_TEXT}");
            ExitCode::from(EXIT_OK)
        }
        "-V" | "--version" => {
            println!("{BIN_NAME} {BIN_VERSION}");
            ExitCode::from(EXIT_OK)
        }
        "--tokens" => run_token_mode(&args[2..]),
        "--analyze-audio" => run_analyze_audio_mode(&args[2..]),
        "--reference" => run_reference_mode(&args[2..]),
        _ => run_stem_measure_mode(&args[1..]),
    }
}
