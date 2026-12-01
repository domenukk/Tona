#![doc = include_str!("../README.md")]

extern crate alloc;
#[doc(hidden)]
pub extern crate self as tona_lang;
#[cfg(any(target_arch = "wasm32", not(feature = "video")))]
extern crate self as tona_video;
pub extern crate self as tonalang;

/// Minimal `VideoPreset` shim for `wasm32`, `no_std`, or pure-audio builds (`--no-default-features --features std`)
/// where the native `tona_video` GPU export crate is not linked.
#[cfg(any(target_arch = "wasm32", not(feature = "video")))]
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPreset {
    CyberpunkSpectrum,
    StudioMeters,
    LissajousOscilloscope,
    NeonTunnel,
    FractalMandala,
    PlasmaAurora,
    RadialHarmonics,
    ChladniCymatics,
    SynthwaveCanyon,
    VoronoiCaustics,
    QuantumAttractor,
    BlackholeGravitational,
    CyberCityRain,
    CrystalCavern,
    SolarEclipse,
    LotusZenGarden,
    CelestialMagnetosphere,
    MinimalSpline,
    CustomShader,
}

#[cfg(any(target_arch = "wasm32", not(feature = "video")))]
impl VideoPreset {
    pub const ALL: [Self; 18] = [
        Self::CyberpunkSpectrum,
        Self::StudioMeters,
        Self::LissajousOscilloscope,
        Self::NeonTunnel,
        Self::FractalMandala,
        Self::PlasmaAurora,
        Self::RadialHarmonics,
        Self::ChladniCymatics,
        Self::SynthwaveCanyon,
        Self::VoronoiCaustics,
        Self::QuantumAttractor,
        Self::BlackholeGravitational,
        Self::CyberCityRain,
        Self::CrystalCavern,
        Self::SolarEclipse,
        Self::LotusZenGarden,
        Self::CelestialMagnetosphere,
        Self::MinimalSpline,
    ];

    #[must_use]
    pub const fn preset_id(self) -> u32 {
        self as u32
    }

    #[must_use]
    pub const fn from_id(id: u32) -> Self {
        match id {
            1 => Self::StudioMeters,
            2 => Self::LissajousOscilloscope,
            3 => Self::NeonTunnel,
            4 => Self::FractalMandala,
            5 => Self::PlasmaAurora,
            6 => Self::RadialHarmonics,
            7 => Self::ChladniCymatics,
            8 => Self::SynthwaveCanyon,
            9 => Self::VoronoiCaustics,
            10 => Self::QuantumAttractor,
            11 => Self::BlackholeGravitational,
            12 => Self::CyberCityRain,
            13 => Self::CrystalCavern,
            14 => Self::SolarEclipse,
            15 => Self::LotusZenGarden,
            16 => Self::CelestialMagnetosphere,
            17 => Self::MinimalSpline,
            18 => Self::CustomShader,
            _ => Self::CyberpunkSpectrum,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CyberpunkSpectrum => "cyberpunk_spectrum",
            Self::StudioMeters => "studio_meters",
            Self::LissajousOscilloscope => "lissajous_oscilloscope",
            Self::NeonTunnel => "neon_tunnel",
            Self::FractalMandala => "fractal_mandala",
            Self::PlasmaAurora => "plasma_aurora",
            Self::RadialHarmonics => "radial_harmonics",
            Self::ChladniCymatics => "chladni_cymatics",
            Self::SynthwaveCanyon => "synthwave_canyon",
            Self::VoronoiCaustics => "voronoi_caustics",
            Self::QuantumAttractor => "quantum_attractor",
            Self::BlackholeGravitational => "blackhole_gravitational",
            Self::CyberCityRain => "cyber_city_rain",
            Self::CrystalCavern => "crystal_cavern",
            Self::SolarEclipse => "solar_eclipse",
            Self::LotusZenGarden => "lotus_zen_garden",
            Self::CelestialMagnetosphere => "celestial_magnetosphere",
            Self::MinimalSpline => "minimal_spline",
            Self::CustomShader => "custom_shader",
        }
    }
}

pub mod agent_bootstrap;
#[cfg(feature = "server")]
pub mod agent_tools;
pub mod analysis;
pub mod ast;
pub use ast::*;
pub mod asset_resolver;
pub mod audio_engine_bridge;
pub mod automation_shape;
#[cfg(feature = "server")]
pub mod collab;
pub mod completion;
pub mod embed;
pub mod evaluator;
#[cfg(feature = "server")]
pub mod ffi;
pub mod ffi_clip_derivation;
#[cfg(feature = "server")]
pub mod ffi_extended_commands;
#[cfg(all(
    feature = "native-midi",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
pub mod ffi_midi;
pub mod ffi_offline_render;
#[cfg(feature = "server")]
pub mod ffi_studio_events;
#[cfg(feature = "server")]
pub mod ffi_studio_state;
#[cfg(feature = "server")]
pub mod ffi_video;
#[cfg(feature = "server")]
pub mod ffi_workspace_ext;
pub mod formatter;
pub mod lens;
pub mod lexer;
pub mod morph;
pub mod optimizer;
pub mod parser;
pub mod prelude;
pub mod presets;
#[cfg(feature = "server")]
pub mod prompts;
pub mod remote_vst;
#[cfg(all(feature = "std", feature = "native-codecs"))]
pub mod render_output;
pub mod runtime;
#[cfg(feature = "server")]
pub mod server_hardening;
pub mod stdlib;
pub mod stem_export;
pub mod studio_preferences;
pub mod test_runner;
pub mod theory;
pub mod types;
pub mod video_timeline {
    pub use crate::evaluator::declarations_and_pipes::video_timeline::*;
}
pub mod visual_shader;
pub mod visual_vocabulary;
pub mod wasm;
pub mod workspace;

mod default_starter;
pub use agent_bootstrap::{AgentBootstrapper, BootstrapConfig, GenreArchetype, StyleMutation};
pub use analysis::{
    AudioAnalysisReport, AudioAnalyzer, FrequencyBandAnalysis, MixLintCode, MixLintFinding,
    MixLintWarning,
};
#[cfg(feature = "std")]
pub use asset_resolver::resolve_relative_sample_path;
pub use asset_resolver::resolve_sample_uri;
pub use audio_engine_bridge::{
    compile_to_serialized_graph, is_known_audio_module, is_valid_module_parameter, module_registry,
    resolve_canonical_module,
};
pub use completion::{get_all_completions, get_completions};
pub use default_starter::DEFAULT_INITIAL_SCRIPT;
pub use embed::{
    DEFAULT_SEAMLESS_LOOP_CROSSFADE_SECS, DEFAULT_SOFT_LIMIT_CEILING_LINEAR,
    MAX_SEAMLESS_LOOP_SECS, MIN_SEAMLESS_LOOP_SECS, RenderedAudio, ScriptError, SeamlessLoopConfig,
    apply_equal_power_loop_crossfade, render_script, render_script_flac16, render_script_wav16,
    render_seamless_loop, render_seamless_loop_wav16, resolve_seamless_loop_frames,
};
use evaluator::Evaluator;
pub use formatter::format_script;
pub use lens::values::{ValueScrubError, apply_value_scrub_checked};
use lexer::Lexer;
pub use optimizer::{fold_expression_constants, optimize_program};
use parser::Parser;
pub use parser::parse_script;
pub use runtime::AudioRuntime;
pub use test_runner::{
    AudioAssertCriteria, TestCaseResult, TestFileReport, TestRunner, TestRunnerConfig,
};
pub use types::{CompileResult, Diagnostic, DiagnosticCode};
pub use visual_shader::{
    CompiledUserScene, CustomStages, UserSceneHooks, compile_tonalang_user_scene,
    compile_tonalang_visual_shader, compile_tonalang_visual_shader_for_dialect,
    compile_tonalang_visual_shader_hooks, compile_tonalang_visual_shader_template,
};
pub use workspace::{ProjectManifest, TonaWorkspace};

#[must_use]
pub fn compile(source: &str) -> CompileResult {
    compile_internal(source, None)
}

/// Compiles a `Tona` source string with an explicit base directory for resolving
/// relative `import` / `use` file paths.
#[cfg(feature = "std")]
#[must_use]
pub fn compile_with_base_dir(source: &str, base_dir: &std::path::Path) -> CompileResult {
    if let Some(ws_result) = try_compile_lane_workspace(source, base_dir) {
        return ws_result;
    }
    compile_internal(source, Some(base_dir))
}

#[cfg(feature = "std")]
fn try_compile_lane_workspace(source: &str, base_dir: &std::path::Path) -> Option<CompileResult> {
    const TRACKS_PREFIX: &str = "tracks/";
    const DOT_TRACKS_PREFIX: &str = "./";
    const TONA_SUFFIX: &str = ".tona";
    const LEGACY_VS_SUFFIX: &str = ".vs";

    let Ok(tokens) = Lexer::new(source).tokenize() else {
        return None;
    };
    let ast = Parser::new(tokens).parse();
    let mut lane_paths = alloc::vec::Vec::new();
    for stmt in &ast.body {
        if let types::Statement::Use {
            source: types::Expression::StringLiteral { value, .. },
            items: None,
            loc,
            ..
        } = stmt
        {
            let rel = value
                .trim()
                .strip_prefix(DOT_TRACKS_PREFIX)
                .unwrap_or_else(|| value.trim());
            if rel.starts_with(TRACKS_PREFIX)
                && (rel.ends_with(TONA_SUFFIX) || rel.ends_with(LEGACY_VS_SUFFIX))
            {
                lane_paths.push((alloc::string::String::from(rel), loc.line, loc.column));
            }
        }
    }
    if lane_paths.is_empty() {
        return None;
    }
    let mut track_files = alloc::collections::BTreeMap::new();
    for (rel, line, col) in lane_paths {
        let clean_rel = match workspace::validate_relative_tree_path(&rel) {
            Ok(valid) => valid,
            Err(err) => {
                return Some(CompileResult {
                    ast: None,
                    graph: None,
                    diagnostics: alloc::vec![Diagnostic::new(
                        err,
                        line,
                        col,
                        types::constants::SEVERITY_ERROR,
                    )],
                });
            }
        };
        let disk_path = base_dir.join(&clean_rel);
        if !disk_path.is_file() {
            return Some(CompileResult {
                ast: None,
                graph: None,
                diagnostics: alloc::vec![Diagnostic::new(
                    alloc::format!(
                        "Missing imported track file '{clean_rel}' (expected at '{}')",
                        disk_path.display()
                    ),
                    line,
                    col,
                    types::constants::SEVERITY_ERROR,
                )],
            });
        }
        let track_src = match std::fs::read_to_string(&disk_path) {
            Ok(src) => src,
            Err(err) => {
                return Some(CompileResult {
                    ast: None,
                    graph: None,
                    diagnostics: alloc::vec![Diagnostic::new(
                        alloc::format!("Failed to read imported track file '{clean_rel}': {err}"),
                        line,
                        col,
                        types::constants::SEVERITY_ERROR,
                    )],
                });
            }
        };
        track_files.insert(clean_rel, track_src);
    }
    let ws = TonaWorkspace::from_bare_sources(alloc::string::String::from(source), track_files);
    Some(ws.compile_full_workspace_with_base_dir(Some(base_dir)))
}

/// Reads and compiles a `.tona` script file from disk, seeding the relative import resolver
/// with the file's parent directory.
#[cfg(feature = "std")]
#[must_use]
pub fn compile_file(path: &std::path::Path) -> CompileResult {
    match std::fs::read_to_string(path) {
        Ok(source) => {
            let base_dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
            compile_with_base_dir(&source, base_dir)
        }
        Err(err) => CompileResult {
            ast: None,
            graph: None,
            diagnostics: alloc::vec![Diagnostic::new(
                alloc::format!("Failed to read '{}': {err}", path.display()),
                1,
                1,
                types::constants::SEVERITY_ERROR,
            )],
        },
    }
}

/// Executes a JSON-encoded [`ffi::StudioBridgeRequest`] against a shared in-process
/// [`ffi::TonaNativeStudioInstance`] and returns the serialized JSON response.
#[cfg(feature = "server")]
#[must_use]
pub fn execute_studio_command_json(request_json: &str) -> alloc::string::String {
    use std::sync::OnceLock;
    const SHARED_INSTANCE_SAMPLE_RATE: f32 = 44_100.0;
    #[derive(serde::Serialize)]
    struct SharedStudioInitError<'a> {
        status: &'static str,
        #[serde(rename = "type")]
        kind: &'static str,
        message: &'a str,
    }
    static INSTANCE: OnceLock<Result<ffi::TonaNativeStudioInstance, alloc::string::String>> =
        OnceLock::new();
    let inst_res = INSTANCE.get_or_init(|| {
        let base_dir = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
            || std::path::PathBuf::from("target"),
            std::path::PathBuf::from,
        );
        let dir = base_dir.join(alloc::format!(
            "tona_shared_studio_instance_{}",
            std::process::id()
        ));
        ffi::TonaNativeStudioInstance::new(SHARED_INSTANCE_SAMPLE_RATE, dir)
    });

    let inst = match inst_res {
        Ok(i) => i,
        Err(err) => {
            return serde_json::to_string(&SharedStudioInitError {
                status: "error",
                kind: "error",
                message: err,
            })
            .unwrap_or_else(|ser_err| {
                tracing::warn!(error = %ser_err, "Failed serializing SharedStudioInitError");
                alloc::string::String::from("{\"status\":\"error\",\"type\":\"error\"}")
            });
        }
    };
    let resp = match serde_json::from_str::<ffi::StudioBridgeRequest>(request_json) {
        Ok(req) => inst.execute_command(req),
        Err(err) => ffi::StudioBridgeResponse::Error {
            message: alloc::format!("Failed to parse StudioBridgeRequest JSON: {err}"),
        },
    };
    let mut val = serde_json::to_value(&resp).unwrap_or(serde_json::Value::Null);
    if let Some(obj) = val.as_object_mut()
        && let Some(status) = obj.get("status").cloned()
    {
        obj.entry("type").or_insert(status);
    }
    val.to_string()
}

fn resolve_sampler_bounds_node_key(
    graph: &types::CompiledGraph,
    target_id: &str,
) -> Option<alloc::string::String> {
    let clean = target_id.trim();
    if clean.is_empty() {
        return None;
    }
    let slug = lens::workspace::sanitize_track_ident(clean);
    let ns_suffix = alloc::format!("__{slug}");
    let is_sampler_cfg = |cfg: &types::AudioNodeConfig| {
        resolve_canonical_module(&cfg.module_type) == types::constants::MODULE_SAMPLER
            || cfg.module_type.eq_ignore_ascii_case("sample")
    };

    let matched_key = graph
        .nodes
        .keys()
        .find(|k| {
            k.eq_ignore_ascii_case(clean)
                || k.eq_ignore_ascii_case(&slug)
                || k.to_ascii_lowercase().ends_with(&ns_suffix)
        })
        .cloned();

    if let Some(ref key) = matched_key
        && graph.nodes.get(key).is_some_and(is_sampler_cfg)
    {
        return Some(key.clone());
    }

    let lookup_seed = matched_key.as_deref().unwrap_or(clean);
    let root_id = evaluator::routing_graph::find_root_generator(
        lookup_seed,
        &graph.nodes,
        &graph.connections,
    );
    if graph.nodes.get(&root_id).is_some_and(is_sampler_cfg) {
        return Some(root_id);
    }
    None
}

fn apply_sampler_bounds_directives(source: &str, graph: &mut types::CompiledGraph) {
    const MIN_START_RATIO: f64 = 0.0;
    const MAX_START_RATIO: f64 = 0.99;
    const MIN_SPAN_RATIO: f64 = 0.01;
    const MAX_END_RATIO: f64 = 1.0;

    let directives = lens::workspace::parse_sampler_bounds_directives(source);
    if directives.is_empty() {
        return;
    }
    for (target_id, bounds) in directives {
        let Some(sampler_key) = resolve_sampler_bounds_node_key(graph, &target_id) else {
            continue;
        };
        let Some(cfg) = graph.nodes.get_mut(&sampler_key) else {
            continue;
        };
        let loop_start = bounds.loop_start.clamp(MIN_START_RATIO, MAX_START_RATIO);
        let loop_end = bounds.loop_end.clamp(
            (loop_start + MIN_SPAN_RATIO).min(MAX_END_RATIO),
            MAX_END_RATIO,
        );
        let fade_in = bounds.fade_in.max(0.0);
        let fade_out = bounds.fade_out.max(0.0);

        if !cfg.params.contains_key("sample_start") && !cfg.params.contains_key("start") {
            cfg.params.insert(
                alloc::string::String::from("sample_start"),
                serde_json::Value::from(loop_start),
            );
        }
        if !cfg.params.contains_key("sample_end") && !cfg.params.contains_key("end") {
            cfg.params.insert(
                alloc::string::String::from("sample_end"),
                serde_json::Value::from(loop_end),
            );
        }
        if !cfg.params.contains_key("loop_start") {
            cfg.params.insert(
                alloc::string::String::from("loop_start"),
                serde_json::Value::from(loop_start),
            );
        }
        if !cfg.params.contains_key("loop_end") {
            cfg.params.insert(
                alloc::string::String::from("loop_end"),
                serde_json::Value::from(loop_end),
            );
        }
        let is_sliced = cfg.params.contains_key("slice_count") || cfg.params.contains_key("slices");
        if is_sliced {
            if !cfg.params.contains_key("start_ratio") && !cfg.params.contains_key("start") {
                cfg.params.insert(
                    alloc::string::String::from("start_ratio"),
                    serde_json::Value::from(loop_start),
                );
            }
            if !cfg.params.contains_key("end_ratio") && !cfg.params.contains_key("end") {
                cfg.params.insert(
                    alloc::string::String::from("end_ratio"),
                    serde_json::Value::from(loop_end),
                );
            }
        }
        if fade_in > 0.0 && !cfg.params.contains_key("attack") {
            cfg.params.insert(
                alloc::string::String::from("attack"),
                serde_json::Value::from(fade_in),
            );
        }
        if fade_out > 0.0 && !cfg.params.contains_key("release") {
            cfg.params.insert(
                alloc::string::String::from("release"),
                serde_json::Value::from(fade_out),
            );
        }
    }
}

fn compile_internal(
    source: &str,
    #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
    #[cfg(not(feature = "std"))] _base_dir: Option<()>,
) -> CompileResult {
    let mut lexer = Lexer::new(source);
    let tokens = match lexer.tokenize() {
        Ok(t) => t,
        Err(err_msg) => {
            return CompileResult {
                ast: None,
                graph: None,
                diagnostics: alloc::vec![Diagnostic::new(
                    err_msg,
                    1,
                    1,
                    types::constants::SEVERITY_ERROR,
                )],
            };
        }
    };

    let mut parser = Parser::new(tokens);
    let mut ast = parser.parse();
    optimizer::optimize_program(&mut ast);

    let mut evaluator = Evaluator::new();
    #[cfg(feature = "std")]
    if let Some(dir) = base_dir {
        evaluator.source_dir_stack.push(dir.to_path_buf());
    }
    let mut graph = evaluator.compile_with_source(&ast, Some(source));
    apply_sampler_bounds_directives(source, &mut graph);
    evaluator::declarations_and_pipes::video_timeline::finalize_compiled_video_schedules(
        &ast, &evaluator, &mut graph,
    );
    evaluator::event_source_spans::attach_event_source_spans(source, &ast, &mut graph);

    let mut diagnostics = lexer.diagnostics;
    diagnostics.extend(parser.diagnostics);
    diagnostics.extend(evaluator.diagnostics);

    let has_errors = diagnostics
        .iter()
        .any(|d| d.severity == types::constants::SEVERITY_ERROR);

    if has_errors {
        CompileResult {
            ast: Some(ast),
            graph: None,
            diagnostics,
        }
    } else {
        CompileResult {
            ast: Some(ast),
            graph: Some(graph),
            diagnostics,
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use presets::get_presets;
    use runtime::AudioRuntime;

    use super::*;

    #[test]
    fn test_lexer_and_parser_basic() {
        let code = r"
        bpm: 140
        root: D3
        scale: #dorian
        lead = PolySynth(waveform: #saw)
        lead > master
        #main 1bar {
            lead [D3 _ D3 _  D3 _ D3 _  _ _ _ _  _ _ _ _].vel(0.8)
        }
        ";

        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("Expected compiled graph");
        assert_eq!(graph.bpm, 140.0);
        assert_eq!(graph.root, "D3");
        assert!(
            graph.connections.iter().any(|c| {
                !c.is_modulation && c.source_id == "lead" && c.target_id == "__automix"
            }),
            "lead should feed the default auto-mixer (__automix): {:?}",
            graph.connections
        );
        assert!(
            graph.connections.iter().any(|c| {
                !c.is_modulation && c.source_id == "__automix" && c.target_id == "out"
            }),
            "auto-mixer should feed master via the default dry path: {:?}",
            graph.connections
        );
        assert_eq!(graph.events.len(), 4);
    }

    #[test]
    fn test_music_theory_conversions() {
        let n1 = theory::parse_note("A4").expect("Note A4");
        assert_eq!(n1.midi, 69.0);
        assert!((n1.freq - 440.0).abs() < 0.001);

        let n2 = theory::parse_note("C3").expect("Note C3");
        assert_eq!(n2.midi, 48.0);

        let chord = theory::resolve_chord_notes("I", "C3", "major");
        assert_eq!(chord, alloc::vec![48.0, 52.0, 55.0]);

        let euclid = theory::generate_euclidean_rhythm(3, 8);
        assert_eq!(
            euclid,
            alloc::vec![true, false, false, true, false, false, true, false]
        );
    }

    #[test]
    fn test_user_defined_functions_and_shorthand() {
        let code = r"
        bpm: 128
        kick = Drum(#kick)
        hat = Drum(#hat_closed)

        fn build_section(bars) {
            kick.four_on_floor(dur: bars)
            hat [x@0.8 x@0.8 x@0.8 x@0.8  x@0.8 x@0.8 x@0.8 x@0.8]
        }

        #main 4bars {
            build_section(16beats)
        }
        ";

        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("Expected compiled graph");
        assert!(graph.events.len() >= 16);
    }

    #[test]
    fn test_autocompletions() {
        let completions = get_completions("dr");
        assert!(completions.iter().any(|c| c.label == "DrumSynth"));

        let synth_comp = get_completions("syn");
        assert!(synth_comp.iter().any(|c| c.label == "synth"));
    }

    #[test]
    fn test_all_presets_compile_and_render() {
        let presets = get_presets();
        assert_eq!(presets.len(), 13);

        for p in presets {
            let res = compile(&p.code);
            let errors: alloc::vec::Vec<_> = res
                .diagnostics
                .iter()
                .filter(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
                .collect();

            assert!(
                errors.is_empty(),
                "Preset '{}' had errors: {:?}",
                p.name,
                errors
            );

            let graph = res.graph.expect("Expected graph for preset");
            let mut rt = AudioRuntime::new(44100.0);
            rt.load_graph(graph, false);

            let (left, right) = rt.render_offline(0.5);
            assert_ne!(left.len(), 0);
            assert_eq!(left.len(), right.len());
            for sample in left {
                assert!(!sample.is_nan());
                assert!(!sample.is_infinite());
            }
        }
    }

    #[test]
    fn test_unquoted_chords_and_notes() {
        let code = r"
        bpm: 132
        root: Eb1
        scale: #minor

        dark_stab = [Ebm9:1bar Gbmaj7:1bar Db9:1bar Bbm7:1bar]
        pad = PolySynth()
        bass = Saw()
        #main 4bars {
            pad dark_stab
            bass [Eb1 Eb1 Gb1 Bb1]
        }
        ";
        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("Expected graph");
        assert_ne!(graph.events.len(), 0);
    }

    #[test]
    fn test_sect_keyword_functions_and_focus_sections() {
        let code = r#"
        bpm: 128
        root: C2
        scale: #minor
        piano = PolySynth()
        acid = Saw()

        fn groove(vol_amt) {
          kick.four()
          snare.on(2, 4)
          hats.every(1/16, vol: vol_amt)
        }

        #intro 16bars {
          groove(0.3)
          at(8bars) {
            piano [Cm9:4bars Fm9:4bars]
          }
        }

        #verse 16bars {
          groove(0.5)
          piano [Cm9:4bars Fm9:4bars G7alt:4bars Cm9:4bars]
        }

        #drop 16bars {
          groove(0.8)
          acid [C2 C2 Eb2 G2]
        }

        #outro 8bars {
          kick.hit(1)
          piano [C69:8bars]
        }
        "#;

        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("Expected graph");
        assert!(graph.sections.contains_key("intro"));
        assert!(graph.sections.contains_key("verse"));
        assert!(graph.sections.contains_key("drop"));
        assert!(graph.sections.contains_key("outro"));
        assert_eq!(graph.sections.len(), 4);

        // Test live loop section focus filtering
        let focus_code = r"
        bpm: 128
        acid = Saw()

        #intro 16bars {
          kick.hit(1)
        }

        #drop 16bars {
          acid [C2 C2 Eb2 G2]
        }

        song {
          #drop
        }
        ";
        let focus_res = compile(focus_code);
        assert_eq!(
            focus_res.diagnostics.len(),
            0,
            "{:?}",
            focus_res.diagnostics
        );
        let focus_graph = focus_res.graph.expect("Expected focused graph");
        assert_eq!(focus_graph.loop_length_beats, 64.0); // 16 bars = 64 beats
        assert!(focus_graph.events.iter().all(|e| e.target_id == "acid"));
    }

    const SAMPLE_RATE: usize = 44100;
    const AUDIBLE_THRESHOLD_DB: f64 = -40.0;

    /// Compile and render a .tona snippet, returning (left, right) sample buffers.
    fn render_vs(code: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
        let res = compile(code);
        let errors: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
            .collect();
        assert!(errors.is_empty(), "Compilation errors: {errors:?}");

        let graph = res.graph.expect("Expected graph");
        let mut rt = AudioRuntime::new(SAMPLE_RATE as f32);
        rt.load_graph(graph, false);
        rt.render_offline(duration_secs)
    }

    /// Compute RMS level in dBFS. Returns -100.0 for silence.
    fn rms_db(samples: &[f32]) -> f64 {
        let sum_sq: f64 = samples.iter().map(|s| (*s as f64) * (*s as f64)).sum();
        let rms = (sum_sq / samples.len() as f64).sqrt();
        if rms > 1e-10 {
            20.0 * rms.log10()
        } else {
            -100.0
        }
    }

    /// Assert that rendered audio is audible (above `AUDIBLE_THRESHOLD_DB`).
    fn assert_audible(samples: &[f32], context: &str) {
        let db = rms_db(samples);
        assert!(
            db > AUDIBLE_THRESHOLD_DB,
            "{context}: expected audible audio (>{AUDIBLE_THRESHOLD_DB:.0}dB), got {db:.1}dB",
        );
    }

    #[test]
    fn test_notes_through_effect_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            lead_s = Saw(voices: 1, decay: 200ms)
                .lpf(cutoff: 4khz, res: 0.5, type: #ladder)
                .reverb(room: 0.3, mix: 0.2)
            #test 4bars { lead_s [D3:4 D3:4 D3:4 D3:4] }
        ",
            2.0,
        );
        assert_audible(&left, ".notes through Saw→ladder→reverb");
    }

    #[test]
    fn test_chords_through_effect_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            pad = Saw(voices: 6, mode: #poly, attack: 50ms, release: 200ms)
                .chorus(rate: 0.5hz, depth: 0.4, mix: 0.3)
                .reverb(room: 0.5, mix: 0.3)
            #test 4bars { pad [D3 F3 A3 C4:4 D3 F3 A3 C4:4] }
        ",
            2.0,
        );
        assert_audible(&left, ".chords through Saw→chorus→reverb");
    }

    #[test]
    fn test_play_through_effect_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            kit: #techno
            kick = Drum(#kick, punch: 0.8, decay: 400ms)
                .tape(0.1)
            #test 4bars { kick [x _:3] * 4 }
        ",
            2.0,
        );
        assert_audible(&left, ".play through Drum→tape");
    }

    #[test]
    fn test_arp_through_effect_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            arp = Saw(voices: 1, decay: 100ms, release: 60ms)
                .lpf(cutoff: 5khz, res: 0.5, type: #ladder)
                .ping_pong(time: 375ms, feedback: 0.3, mix: 0.2)
            #test 4bars { arp [D3 A3 D4 A3] }
        ",
            2.0,
        );
        assert_audible(&left, ".arp through Saw→ladder→ping_pong");
    }

    #[test]
    fn test_euclid_through_effect_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            kit: #techno
            hat = Drum(#hat_closed, brightness: 8khz)
                .reverb(room: 0.2, mix: 0.1)
            #test 4bars { hat [x(5, 8)] }
        ",
            2.0,
        );
        assert_audible(&left, ".euclid through Drum→reverb");
    }

    #[test]
    fn test_single_note_through_chain() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            lead_s = Saw(voices: 1, decay: 500ms)
                .lpf(cutoff: 3khz, res: 0.4, type: #ladder)
                .reverb(room: 0.4, mix: 0.2)
            #test 4bars { lead_s [D3] }
        ",
            2.0,
        );
        assert_audible(&left, ".note through Saw→ladder→reverb");
    }

    #[test]
    fn test_drum_type_kick_vs_hat() {
        const SPARSE_HAT_AUDIBLE_THRESHOLD_DB: f64 = -45.0;
        let (kick_l, _) = render_vs(
            r"
            bpm: 133
            root: D1
            kit: #techno
            k = Drum(#kick, punch: 0.8, decay: 400ms)
            k > master
            #test 2bars { k [x _:3] * 2 }
        ",
            1.0,
        );

        let (hat_l, _) = render_vs(
            r"
            bpm: 133
            root: D1
            kit: #techno
            h = Drum(#hat_closed)
            h > master
            #test 2bars { h [x _:3] * 2 }
        ",
            1.0,
        );

        assert_audible(&kick_l, "Kick");
        let hat_db = rms_db(&hat_l);
        let hat_peak = hat_l.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(
            hat_db > SPARSE_HAT_AUDIBLE_THRESHOLD_DB && hat_peak > 0.05,
            "Hat: expected audible sparse closed-hat hit (>{SPARSE_HAT_AUDIBLE_THRESHOLD_DB:.0}dB, peak>0.05), got {hat_db:.1}dB (peak={hat_peak:.3})",
        );

        let difference: f64 = kick_l
            .iter()
            .zip(hat_l.iter())
            .map(|(a, b)| ((*a - *b) as f64).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!(
            difference > 0.1,
            "Kick and hat should sound different, sample diff={difference:.4}",
        );
    }

    #[test]
    fn test_filter_close_produces_audible_output() {
        let (close_l, _) = render_vs(
            r"
            bpm: 133
            root: D1
            lead_s = Saw(voices: 1, decay: 200ms)
                .lpf(cutoff: 8khz, res: 0.6, type: #ladder)
                .reverb(room: 0.3, mix: 0.2)
            #test 4bars {
                lead_s [D3]
                lead_s.lpf.cutoff 8khz -> 200hz over 2bars
            }
        ",
            2.0,
        );
        assert_audible(&close_l, ".close() through Saw→ladder→reverb");
    }

    #[test]
    fn test_filter_dive_produces_audible_output() {
        let (dive_l, _) = render_vs(
            r"
            bpm: 133
            root: D1
            lead_s = Saw(voices: 1, decay: 200ms)
                .lpf(cutoff: 8khz, res: 0.6, type: #ladder)
                .reverb(room: 0.3, mix: 0.2)
            #test 4bars {
                lead_s [D3]
                lead_s.lpf.cutoff 8khz -> 200hz over 2bars #exp
            }
        ",
            2.0,
        );
        assert_audible(&dive_l, ".dive() through Saw→ladder→reverb");
    }

    #[test]
    fn test_schwarze_sonne_renders_correctly() {
        let example_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/schwarze_sonne.tona");
        let code = std::fs::read_to_string(&example_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", example_path.display()));
        let (left, right) = render_vs(&code, 10.0);

        assert_audible(&left, "Schwarze Sonne left channel (first 10s)");
        assert_audible(&right, "Schwarze Sonne right channel (first 10s)");

        let peak: f64 = left
            .iter()
            .chain(right.iter())
            .map(|s| s.abs() as f64)
            .fold(0.0, f64::max);
        let peak_db = if peak > 1e-10 {
            20.0 * peak.log10()
        } else {
            -100.0
        };
        assert!(peak_db <= 0.0, "Track should not clip, peak={peak_db:.1}dB");

        for s in left.iter().chain(right.iter()) {
            assert!(!s.is_nan(), "Audio contains NaN");
            assert!(!s.is_infinite(), "Audio contains Infinity");
        }
    }

    #[test]
    fn test_bare_synth_produces_sound() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            lead_s = Saw(voices: 1, decay: 200ms)
            lead_s > master
            #test 4bars { lead_s [D3:4 D3:4 D3:4 D3:4] }
        ",
            2.0,
        );
        assert_audible(&left, "Bare Saw→master");
    }

    #[test]
    fn test_bare_drum_produces_sound() {
        let (left, _) = render_vs(
            r"
            bpm: 133
            root: D1
            kit: #techno
            kick = Drum(#kick, punch: 0.8, decay: 400ms)
            kick > master
            #test 4bars { kick [x _:3] * 4 }
        ",
            2.0,
        );
        assert_audible(&left, "Bare Drum(#kick)→master");
    }

    #[test]
    fn test_palindrome_linger_jux_and_unknown_array_method_error() {
        let res = compile(
            r"
            lead = PolySynth()
            p = [C3 D3].palindrome()
            l = [C3 D3 E3 F3].linger(0.25)
            j = [C3 D3].jux(#reverse)
            #main 4bars {
                lead p
                lead l
                lead j
            }
        ",
        );
        assert!(
            res.diagnostics.is_empty(),
            "Valid palindrome/linger/jux should have zero diagnostics: {:?}",
            res.diagnostics
        );

        let bad = compile(
            r"
            x = [C3, D3].nonexistent_array_method()
        ",
        );
        assert!(
            bad.diagnostics
                .iter()
                .any(|d| d.message.contains("Unknown array method")),
            "Calling unknown array method must emit an explicit error diagnostic"
        );
    }

    #[test]
    fn test_strum_array_and_groove_templates() {
        let res = compile(
            r"
            bpm: 86
            root: F#3
            scale: #dorian
            groove: #laidback

            gtr = Synth(#guitar, sustain: 0.7, release: 420ms)
            pad = Synth(#tine_piano, sustain: 0.75, release: 520ms)
            gtr > master
            pad > master

            #verse 4bars {
                gtr ([F#m9:1bar Bm9:1bar Dmaj9:1bar C#m7:1bar].strum(18ms))
                pad ([<F#3 A3 C#4 E4>:2bars <B2 D3 F#3 A3>:2bars].strum(22ms))
            }
        ",
        );
        assert!(
            res.diagnostics.is_empty(),
            "Strummed chord arrays and #laidback groove should compile cleanly: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("Expected compiled graph");
        let note_ons: alloc::vec::Vec<_> = graph
            .events
            .iter()
            .filter(|e| e.event_type.eq_ignore_ascii_case("note_on"))
            .collect();
        // 4 chords x 4 notes + 2 clusters x 4 notes = 24 note-ons with staggered times
        assert!(
            note_ons.len() >= 16,
            "Expected staggered chord NoteOn events, got {}",
            note_ons.len()
        );
        // Verify strumming staggers the note-on times within the first chord
        let gtr_notes: alloc::vec::Vec<_> = note_ons
            .iter()
            .filter(|e| e.target_id == "gtr" && e.time_in_beats < 1.0)
            .collect();
        assert!(gtr_notes.len() >= 3);
        assert!(
            gtr_notes[1].time_in_beats > gtr_notes[0].time_in_beats,
            "Strummed chord notes must have strictly increasing start times: {gtr_notes:?}"
        );
    }
}
