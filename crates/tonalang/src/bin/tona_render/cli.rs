//! Command-line argument parsing, validation, and usage help for `tona-render`.

use std::{path::PathBuf, process::ExitCode};

use audio_engine::io::BitDepth;
use tonalang::{
    presets::get_presets, render_output::parse_render_bit_depth,
    types::constants::DEFAULT_RENDER_SAMPLE_RATE_HZ,
};

pub const DEFAULT_CLI_SAMPLE_RATE_HZ: f32 = DEFAULT_RENDER_SAMPLE_RATE_HZ as f32;
pub const DEFAULT_CLI_BIT_DEPTH: BitDepth = BitDepth::Pcm24;
pub const DEFAULT_VIDEO_RESOLUTION: (u32, u32) = (1280, 720);
pub const DEFAULT_VIDEO_FPS: f32 = 60.0;
pub const DEFAULT_START_BEAT: f64 = 0.0;
pub const DEFAULT_WARM_TAIL_BEATS: f64 = 4.0;
pub const ZERO_WARM_TAIL_BEATS: f64 = 0.0;
pub const FALLBACK_RENDER_DURATION_SECS: f32 = 16.0;

const MIN_VIDEO_WIDTH: u32 = 16;
const MAX_VIDEO_WIDTH: u32 = 7680;
const MIN_VIDEO_HEIGHT: u32 = 16;
const MAX_VIDEO_HEIGHT: u32 = 4320;
const MIN_VIDEO_FPS: f32 = 1.0;
const MAX_VIDEO_FPS: f32 = 240.0;
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MAX_SAMPLE_RATE_HZ: f32 = 192_000.0;
const DEFAULT_OUTPUT_FILENAME: &str = "output.wav";
const DEFAULT_AUDIO_EXTENSION: &str = "wav";

const HELP_TEXT: &str = r"tona-render - Tona Audio & GPU Video Exporter & Analyzer
USAGE:
    tona-render [OPTIONS] <INPUT>
    tona-render --preset <PRESET_ID> [OPTIONS]
    tona-render --list-presets
ARGUMENTS:
    <INPUT>                       .tona script, project directory (<dir>/main.tona), project tree .zip, or .tona v3 bundle
OPTIONS:
    -o, --output <PATH>           Output WAV/FLAC/MP3/OGG file path (default: <input_stem>.wav)
    -d, --duration <SECS>         Render duration in seconds (default: full song loop duration)
    -s, --sample-rate <HZ>        Audio sample rate in Hz (default: 48000)
    -b, --bit-depth <16|24|32f>   Output PCM/float bit depth for WAV/FLAC (default: 24)
    -a, --analyze                 Run loudness, spectral, 4-device translation, and artifact analysis
    --analyze-json <PATH>         Write pretty AudioAnalysisReport JSON to <PATH> (implies --analyze)
    --target <TARGET>             Genre/delivery gate profile for --analyze and --compare-reference
                                  (auto, streaming, club, mobile, ambient, deep_house, dub_techno,
                                  lofi, boom_bap, or a genre alias such as synthwave, vaporwave,
                                  chiptune, hip_hop, cinematic, pop); overrides the script's `mastering:`
    --compare-reference <AUDIO>   Compare rendered master bar-by-bar against a reference audio file
    --reference-offset <SECS>     Exact start offset (seconds) into --compare-reference (default: 0.0)
    --auto-align                  Auto-align --compare-reference onset (mutually exclusive with --reference-offset)
    --compare-json <PATH>         Write ReferenceComparisonReport JSON (consumable by listen_critic.py sxs)
    -p, --preset <ID>             Render a built-in preset song by ID
    -l, --list-presets            List all available built-in presets and exit
    --solo <TRACK[,TRACK...]>     Solo one or more comma-separated generator track IDs
    --stems <DIR>                 Export one stereo WAV stem per mixer channel in a single graph pass
    --export-melody <PATH>        Export isolated melody audio (.wav/.flac/.ogg; .mp3 with --features mp3) + score (.txt/.json)
    --export-instruments <DIR>    Export every singular generator instrument WAV, 4 stems, and JSON report
    --export-stems <DIR>          Alias for --export-instruments <DIR>
    --export-tree <DIR>           Export canonical modular file tree (main.tona, tracks/*.tona, project.json, samples/*)
    --export-tree-zip <PATH.zip>  Export canonical modular file tree as a clean rooted .zip archive
    --export-bundle <PATH.tona>   Export seekable .tona v3 bundle (auto-stamps audio_lock + LosslessFlac24 frozen stems)
    --freeze <TRACK[,TRACK...]>   Freeze selected track instrument output(s) to 24-bit FLAC (frozen/<track>.flac) on export
    --freeze-nonportable          Auto-freeze every external plugin and neural Voice track on export
    --join-script <PATH.tona>     Flatten a multi-file project tree (dir, .zip, or .tona v3) into one .tona script
    --listen <DIR>                Listening report: section arc, part balance (one mute-one
                                  render per part), clashes, repeats, charts and section clips
                                  (.flac by default; .mp3 when built with --features mp3)
    --video <PATH>                Export lock-step GPU-computed video (.y4m, .gif, .png, or .mp4) in constant audio RAM
    --video-resolution <WxH>      Video resolution in pixels (default: 1280x720)
    --video-fps <FPS>             Video frame rate in FPS (default: 60)
    --video-preset <NAME>         Shader preset (0..=18): cyberpunk_spectrum, studio_meters,
                                  lissajous_oscilloscope, neon_tunnel, fractal_mandala, plasma_aurora,
                                  radial_harmonics, chladni_cymatics, synthwave_canyon, voronoi_caustics,
                                  quantum_attractor, blackhole_gravitational, cyber_city_rain,
                                  crystal_cavern, solar_eclipse, lotus_zen_garden,
                                  celestial_magnetosphere, minimal_spline, custom_shader
    --enable-external-io          Enable EXTERNAL_SIGNAL_OUT sinks during offline render
    --list-models                 List neural vocal models, installation status, repo ID, and cache path
    --pull-model <ID>             Download a neural vocal model via flm-get (pocket_tts, techsinger_svs)
    --pull-models                 Auto-download missing neural vocal models required by the script
    --offline                     Disable network model downloads (equivalent to TONA_OFFLINE=1)
    --missing <POLICY>            How to handle missing models/plugins: error (default), ignore (silent), replace (best effort)
    --strict                      Require live resolution (reject frozen stems, fallback:, --missing=ignore|replace, lock drift)
    --capabilities                Print required host capabilities (models, plugins, external I/O) and exit
    --capabilities-json           Print required host capabilities as pretty JSON and exit
    --lock-audio-json <PATH>      Write reproducible AudioLockManifest JSON (engine, DSP, pinned model SHA-256s)
    --check-lock <PATH>           Verify engine, DSP profile, and installed model SHA-256s against an audio lock JSON
    --start-beat <BEAT>           Chapter window start beat (default: 0.0, constant-RAM streaming)
    --end-beat <BEAT>             Chapter window end beat (default: song end)
    --warm-tail-beats <BEATS>     Warm pre-roll tail beats when --start-beat > 0 (default: 4.0)
    --target-lufs <LUFS>          Two-stage static loudness normalisation: spool the master to
                                  disk, meter it, then apply ONE gain to reach <LUFS> integrated
                                  (preserves section dynamics, true-peak limited)
    -h, --help                    Print this help information
    -V, --version                 Print version information

EXAMPLES:
    tona-render examples/foundry_floor_industrial_techno.tona -o /tmp/foundry_floor.wav
    tona-render examples/foundry_floor_industrial_techno.tona --stems /tmp/stems
    tona-render examples/obsidian_reactor.tona -o /tmp/obsidian.wav --analyze --analyze-json /tmp/obsidian_analysis.json
    tona-render examples/obsidian_reactor.tona -o /tmp/obsidian.wav --compare-reference /tmp/ref.wav --auto-align --compare-json /tmp/compare.json
    tona-render examples/foundry_floor_industrial_techno.tona -o /tmp/foundry_floor.wav --video /tmp/foundry_floor.y4m --video-resolution 640x360 --video-fps 30";

/// Parsed command-line options for a `tona-render` invocation.
#[derive(Debug)]
pub struct CliOptions {
    pub input_file: Option<PathBuf>,
    pub output_file: Option<PathBuf>,
    pub preset_id: Option<String>,
    pub duration_secs: Option<f32>,
    pub sample_rate: f32,
    pub bit_depth: BitDepth,
    pub analyze: bool,
    pub analyze_json: Option<PathBuf>,
    /// Explicit `--target` gate profile; `None` defers to the script's `mastering:` directive.
    pub delivery_target: Option<tonalang::analysis::DeliveryTarget>,
    pub compare_reference: Option<PathBuf>,
    pub reference_offset_secs: Option<f64>,
    pub auto_align: bool,
    pub compare_json: Option<PathBuf>,
    pub video_file: Option<PathBuf>,
    pub video_resolution: (u32, u32),
    pub video_fps: f32,
    pub video_preset: Option<tona_video::VideoPreset>,
    pub enable_external_io: bool,
    pub pull_models: bool,
    pub pull_model_ids: Vec<String>,
    pub offline: bool,
    pub missing_policy: tonalang::capabilities::MissingPolicy,
    pub strict: bool,
    pub show_capabilities: bool,
    pub show_capabilities_json: bool,
    pub lock_audio_json: Option<PathBuf>,
    pub check_lock_json: Option<PathBuf>,
    pub export_bundle_path: Option<PathBuf>,
    pub freeze_tracks: Vec<String>,
    pub freeze_nonportable: bool,
    pub start_beat_opt: Option<f64>,
    pub end_beat_opt: Option<f64>,
    pub warm_tail_beats_opt: Option<f64>,
    pub target_lufs: Option<f32>,
    pub solo_tracks: Vec<String>,
    pub stems_dir: Option<PathBuf>,
    pub export_melody_path: Option<PathBuf>,
    pub export_instruments_dir: Option<PathBuf>,
    pub export_tree_dir: Option<PathBuf>,
    pub export_tree_zip_path: Option<PathBuf>,
    pub join_script_path: Option<PathBuf>,
    pub listen_dir: Option<PathBuf>,
}

impl CliOptions {
    /// Returns default CLI options before parsing arguments.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            input_file: None,
            output_file: None,
            preset_id: None,
            duration_secs: None,
            sample_rate: DEFAULT_CLI_SAMPLE_RATE_HZ,
            bit_depth: DEFAULT_CLI_BIT_DEPTH,
            analyze: false,
            analyze_json: None,
            delivery_target: None,
            compare_reference: None,
            reference_offset_secs: None,
            auto_align: false,
            compare_json: None,
            video_file: None,
            video_resolution: DEFAULT_VIDEO_RESOLUTION,
            video_fps: DEFAULT_VIDEO_FPS,
            video_preset: None,
            enable_external_io: false,
            pull_models: false,
            pull_model_ids: Vec::new(),
            offline: false,
            missing_policy: tonalang::capabilities::MissingPolicy::Error,
            strict: false,
            show_capabilities: false,
            show_capabilities_json: false,
            lock_audio_json: None,
            check_lock_json: None,
            export_bundle_path: None,
            freeze_tracks: Vec::new(),
            freeze_nonportable: false,
            start_beat_opt: None,
            end_beat_opt: None,
            warm_tail_beats_opt: None,
            target_lufs: None,
            solo_tracks: Vec::new(),
            stems_dir: None,
            export_melody_path: None,
            export_instruments_dir: None,
            export_tree_dir: None,
            export_tree_zip_path: None,
            join_script_path: None,
            listen_dir: None,
        }
    }

    /// Returns `true` when full mastering analysis was requested via `--analyze` or `--analyze-json`.
    #[must_use]
    pub const fn needs_analysis(&self) -> bool {
        self.analyze || self.analyze_json.is_some()
    }

    /// Returns `true` when the rendered stereo master must be retained in memory after streaming.
    #[must_use]
    pub const fn needs_retained_master(&self) -> bool {
        self.needs_analysis() || self.compare_reference.is_some()
    }

    /// Resolves the output master audio path from `-o`, `<INPUT.tona>`, or `--preset`.
    #[must_use]
    pub fn resolve_out_path(&self) -> PathBuf {
        self.output_file.clone().unwrap_or_else(|| {
            self.input_file.as_ref().map_or_else(
                || {
                    self.preset_id.as_ref().map_or_else(
                        || PathBuf::from(DEFAULT_OUTPUT_FILENAME),
                        |pid| PathBuf::from(format!("{pid}.{DEFAULT_AUDIO_EXTENSION}")),
                    )
                },
                |p| {
                    if p.is_dir() {
                        match p.file_name() {
                            Some(dir_name) => {
                                let file = format!(
                                    "{}.{DEFAULT_AUDIO_EXTENSION}",
                                    dir_name.to_string_lossy()
                                );
                                match p.parent().filter(|parent| !parent.as_os_str().is_empty()) {
                                    Some(parent) => parent.join(file),
                                    None => PathBuf::from(file),
                                }
                            }
                            None => PathBuf::from(DEFAULT_OUTPUT_FILENAME),
                        }
                    } else {
                        p.with_extension(DEFAULT_AUDIO_EXTENSION)
                    }
                },
            )
        })
    }
}

/// Outcome of parsing CLI arguments.
#[derive(Debug)]
pub enum CliParseOutcome {
    Options(Box<CliOptions>),
    EarlyExit(ExitCode),
}

/// Prints the `tona-render` usage message to stdout.
pub fn print_help() {
    println!("{HELP_TEXT}");
}

#[must_use]
fn parse_resolution(spec: &str) -> Option<(u32, u32)> {
    let lower = spec.trim().to_ascii_lowercase();
    let (w_str, h_str) = lower.split_once('x')?;
    let parse_dim = |raw: &str, axis: &str| match raw.trim().parse::<u32>() {
        Ok(v) => Some(v),
        Err(err) => {
            eprintln!("Warning: invalid video {axis} '{raw}' in '{spec}': {err}");
            None
        }
    };
    let (w, h) = (parse_dim(w_str, "width")?, parse_dim(h_str, "height")?);
    ((MIN_VIDEO_WIDTH..=MAX_VIDEO_WIDTH).contains(&w)
        && (MIN_VIDEO_HEIGHT..=MAX_VIDEO_HEIGHT).contains(&h))
    .then_some((w & !1, h & !1))
}

#[must_use]
fn is_signed_numeric_literal(raw: &str) -> bool {
    raw.starts_with('-')
        && raw
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
}

fn take_str_arg<'a>(args: &'a [String], idx: &mut usize, flag: &str) -> Option<&'a str> {
    *idx += 1;
    let Some(val) = args.get(*idx) else {
        eprintln!("Error: Missing argument for {flag}");
        return None;
    };
    if val.starts_with('-') {
        eprintln!("Error: Missing argument for {flag} (unexpected option '{val}')");
        return None;
    }
    Some(val.as_str())
}

fn set_path_arg(args: &[String], idx: &mut usize, flag: &str, slot: &mut Option<PathBuf>) -> bool {
    if let Some(s) = take_str_arg(args, idx, flag) {
        *slot = Some(PathBuf::from(s));
        true
    } else {
        false
    }
}

fn take_parsed_arg<T: core::str::FromStr>(
    args: &[String],
    idx: &mut usize,
    flag: &str,
    valid: impl FnOnce(&T) -> bool,
) -> Option<T>
where
    T::Err: core::fmt::Display,
{
    *idx += 1;
    let Some(val) = args.get(*idx) else {
        eprintln!("Error: Missing argument for {flag}");
        return None;
    };
    let raw = val.as_str();
    if raw.starts_with('-') && !is_signed_numeric_literal(raw) {
        eprintln!("Error: Missing argument for {flag} (unexpected option '{raw}')");
        return None;
    }
    match raw.parse::<T>() {
        Ok(parsed) if valid(&parsed) => Some(parsed),
        Ok(_) => {
            eprintln!("Error: Invalid {flag} '{raw}'");
            None
        }
        Err(err) => {
            eprintln!("Error: Invalid {flag} '{raw}': {err}");
            None
        }
    }
}

fn path_slot_for_flag<'a>(flag: &str, opts: &'a mut CliOptions) -> Option<&'a mut Option<PathBuf>> {
    match flag {
        "-o" | "--output" => Some(&mut opts.output_file),
        "--analyze-json" => Some(&mut opts.analyze_json),
        "--compare-reference" => Some(&mut opts.compare_reference),
        "--compare-json" => Some(&mut opts.compare_json),
        "--stems" => Some(&mut opts.stems_dir),
        "--export-melody" => Some(&mut opts.export_melody_path),
        "--export-instruments" | "--export-stems" => Some(&mut opts.export_instruments_dir),
        "--export-tree" => Some(&mut opts.export_tree_dir),
        "--export-tree-zip" => Some(&mut opts.export_tree_zip_path),
        "--export-bundle" => Some(&mut opts.export_bundle_path),
        "--join-script" => Some(&mut opts.join_script_path),
        "--listen" => Some(&mut opts.listen_dir),
        "--video" => Some(&mut opts.video_file),
        "--lock-audio-json" => Some(&mut opts.lock_audio_json),
        "--check-lock" => Some(&mut opts.check_lock_json),
        _ => None,
    }
}

fn parse_video_window_or_ref_flag(
    flag: &str,
    args: &[String],
    i: &mut usize,
    opts: &mut CliOptions,
) -> Result<bool, ExitCode> {
    match flag {
        "--video-resolution" => {
            let s = take_str_arg(args, i, "--video-resolution").ok_or(ExitCode::FAILURE)?;
            opts.video_resolution = parse_resolution(s).ok_or_else(|| {
                eprintln!("Error: Invalid --video-resolution '{s}' (expected WxH)");
                ExitCode::FAILURE
            })?;
        }
        "--video-fps" => {
            opts.video_fps = take_parsed_arg(args, i, "--video-fps", |&f: &f32| {
                (MIN_VIDEO_FPS..=MAX_VIDEO_FPS).contains(&f)
            })
            .ok_or(ExitCode::FAILURE)?;
        }
        "--video-preset" => {
            let s = take_str_arg(args, i, "--video-preset").ok_or(ExitCode::FAILURE)?;
            opts.video_preset = Some(tona_video::VideoPreset::from_name(s).map_err(|e| {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            })?);
        }
        "--enable-external-io" => opts.enable_external_io = true,
        "--pull-models" => opts.pull_models = true,
        "--offline" => opts.offline = true,
        "--strict" => opts.strict = true,
        "--target" => {
            let s = take_str_arg(args, i, "--target").ok_or(ExitCode::FAILURE)?;
            opts.delivery_target = Some(s.parse().map_err(|e: String| {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            })?);
        }
        other if other.starts_with("--target=") => {
            let raw = &other["--target=".len()..];
            opts.delivery_target = Some(raw.parse().map_err(|e: String| {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            })?);
        }
        "--missing" => {
            let s = take_str_arg(args, i, "--missing").ok_or(ExitCode::FAILURE)?;
            opts.missing_policy = tonalang::capabilities::MissingPolicy::parse(s).map_err(|e| {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            })?;
        }
        other if other.starts_with("--missing=") => {
            let raw = &other["--missing=".len()..];
            opts.missing_policy =
                tonalang::capabilities::MissingPolicy::parse(raw).map_err(|e| {
                    eprintln!("Error: {e}");
                    ExitCode::FAILURE
                })?;
        }
        "--capabilities" => opts.show_capabilities = true,
        "--capabilities-json" => opts.show_capabilities_json = true,
        "--freeze-nonportable" => opts.freeze_nonportable = true,
        "--freeze" => {
            let s = take_str_arg(args, i, "--freeze").ok_or(ExitCode::FAILURE)?;
            opts.freeze_tracks.extend(
                s.split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(ToString::to_string),
            );
        }
        "--pull-model" => {
            let s = take_str_arg(args, i, "--pull-model").ok_or(ExitCode::FAILURE)?;
            opts.pull_model_ids.push(s.to_string());
        }
        "--start-beat" => {
            opts.start_beat_opt = Some(
                take_parsed_arg(args, i, "--start-beat", |&b: &f64| {
                    b >= 0.0 && b.is_finite()
                })
                .ok_or(ExitCode::FAILURE)?,
            );
        }
        "--end-beat" => {
            opts.end_beat_opt = Some(
                take_parsed_arg(args, i, "--end-beat", |&b: &f64| b > 0.0 && b.is_finite())
                    .ok_or(ExitCode::FAILURE)?,
            );
        }
        "--warm-tail-beats" => {
            opts.warm_tail_beats_opt = Some(
                take_parsed_arg(args, i, "--warm-tail-beats", |&b: &f64| {
                    b >= 0.0 && b.is_finite()
                })
                .ok_or(ExitCode::FAILURE)?,
            );
        }
        "--target-lufs" => {
            opts.target_lufs = Some(
                take_parsed_arg(args, i, "--target-lufs", |&l: &f32| {
                    l.is_finite() && l < 0.0
                })
                .ok_or(ExitCode::FAILURE)?,
            );
        }
        "--reference-offset" => {
            opts.reference_offset_secs = Some(
                take_parsed_arg(args, i, "--reference-offset", |&secs: &f64| {
                    secs.is_finite() && secs >= 0.0
                })
                .ok_or(ExitCode::FAILURE)?,
            );
        }
        "--auto-align" => opts.auto_align = true,
        _ => return Ok(false),
    }
    Ok(true)
}

fn validate_cli_options(opts: &CliOptions) -> Result<(), ExitCode> {
    if opts.compare_reference.is_none() {
        let mut orphaned = Vec::new();
        if opts.compare_json.is_some() {
            orphaned.push("--compare-json");
        }
        if opts.reference_offset_secs.is_some() {
            orphaned.push("--reference-offset");
        }
        if opts.auto_align {
            orphaned.push("--auto-align");
        }
        if !orphaned.is_empty() {
            eprintln!(
                "Error: {} requires --compare-reference <AUDIO>.",
                orphaned.join(", ")
            );
            return Err(ExitCode::FAILURE);
        }
    }
    if opts.auto_align && opts.reference_offset_secs.is_some() {
        eprintln!(
            "Error: Cannot combine --auto-align with --reference-offset; choose one alignment mode."
        );
        return Err(ExitCode::FAILURE);
    }
    if opts.strict && opts.missing_policy != tonalang::capabilities::MissingPolicy::Error {
        eprintln!(
            "Error: --strict cannot be combined with --missing={}; strict mode requires live resolution.",
            opts.missing_policy
        );
        return Err(ExitCode::FAILURE);
    }
    if (opts.freeze_nonportable || !opts.freeze_tracks.is_empty())
        && opts.export_tree_dir.is_none()
        && opts.export_tree_zip_path.is_none()
        && opts.export_bundle_path.is_none()
    {
        eprintln!(
            "Error: --freeze / --freeze-nonportable requires --export-tree, --export-tree-zip, or --export-bundle."
        );
        return Err(ExitCode::FAILURE);
    }
    Ok(())
}

/// Parses and validates all `tona-render` CLI arguments.
#[must_use]
pub fn parse_cli_options(args: &[String]) -> CliParseOutcome {
    if args.len() <= 1 {
        print_help();
        return CliParseOutcome::EarlyExit(ExitCode::SUCCESS);
    }
    let mut opts = Box::new(CliOptions::new());
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].as_str();
        match parse_video_window_or_ref_flag(flag, args, &mut i, &mut opts) {
            Ok(true) => {
                i += 1;
                continue;
            }
            Err(code) => return CliParseOutcome::EarlyExit(code),
            Ok(false) => {}
        }
        if let Some(slot) = path_slot_for_flag(flag, &mut opts) {
            let label = if flag == "--export-stems" {
                "--export-instruments"
            } else {
                flag
            };
            if !set_path_arg(args, &mut i, label, slot) {
                return CliParseOutcome::EarlyExit(ExitCode::FAILURE);
            }
            i += 1;
            continue;
        }
        match flag {
            "-h" | "--help" => {
                print_help();
                return CliParseOutcome::EarlyExit(ExitCode::SUCCESS);
            }
            "-V" | "-v" | "--version" => {
                println!("tona-render v{}", env!("CARGO_PKG_VERSION"));
                return CliParseOutcome::EarlyExit(ExitCode::SUCCESS);
            }
            "-l" | "--list-presets" => {
                let presets = get_presets();
                println!("Available Tona Presets ({} total):\n", presets.len());
                for p in &presets {
                    println!("  * {:<30} [{}]\n    {}\n", p.id, p.category, p.description);
                }
                return CliParseOutcome::EarlyExit(ExitCode::SUCCESS);
            }
            "--list-models" => {
                crate::models::print_vocal_models();
                return CliParseOutcome::EarlyExit(ExitCode::SUCCESS);
            }
            "-p" | "--preset" => match take_str_arg(args, &mut i, "--preset") {
                Some(s) => opts.preset_id = Some(s.to_string()),
                None => return CliParseOutcome::EarlyExit(ExitCode::FAILURE),
            },
            "-d" | "--duration" => {
                match take_parsed_arg(args, &mut i, "--duration", |&d: &f32| {
                    d.is_finite() && d > 0.0
                }) {
                    Some(d) => opts.duration_secs = Some(d),
                    None => return CliParseOutcome::EarlyExit(ExitCode::FAILURE),
                }
            }
            "-s" | "--sample-rate" => {
                match take_parsed_arg(args, &mut i, "--sample-rate", |&sr: &f32| {
                    (MIN_SAMPLE_RATE_HZ..=MAX_SAMPLE_RATE_HZ).contains(&sr)
                }) {
                    Some(sr) => opts.sample_rate = sr,
                    None => return CliParseOutcome::EarlyExit(ExitCode::FAILURE),
                }
            }
            "-b" | "--bit-depth" => {
                let Some(raw) = take_str_arg(args, &mut i, "--bit-depth") else {
                    return CliParseOutcome::EarlyExit(ExitCode::FAILURE);
                };
                let Some(bd) = parse_render_bit_depth(raw) else {
                    eprintln!("Error: Invalid --bit-depth '{raw}' (expected 16, 24, or 32f)");
                    return CliParseOutcome::EarlyExit(ExitCode::FAILURE);
                };
                opts.bit_depth = bd;
            }
            "--solo" => match take_str_arg(args, &mut i, "--solo") {
                Some(s) => opts.solo_tracks.extend(
                    s.split(',')
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(ToString::to_string),
                ),
                None => return CliParseOutcome::EarlyExit(ExitCode::FAILURE),
            },
            "-a" | "--analyze" => opts.analyze = true,
            arg if !arg.starts_with('-') => opts.input_file = Some(PathBuf::from(arg)),
            unknown => {
                eprintln!("Error: Unknown argument '{unknown}'. Use --help for usage.");
                return CliParseOutcome::EarlyExit(ExitCode::FAILURE);
            }
        }
        i += 1;
    }
    if let Err(code) = validate_cli_options(&opts) {
        return CliParseOutcome::EarlyExit(code);
    }
    CliParseOutcome::Options(opts)
}
