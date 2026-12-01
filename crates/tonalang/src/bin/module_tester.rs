//! Module Diagnostic and Correctness Suite
//!
//! Usage:
//!   module-tester            # Renders every generated instrument and device script
//!   module-tester --help     # Prints usage and exits
//!
//! Every waveform, drum voice, and registered filter / dynamics / effect module is compiled from
//! a canonical `SPEC.md` script, rendered offline, and checked for silence, runaway level, DC
//! offset, NaN/Inf samples, and discontinuities.

use std::{env, process::ExitCode};

use tonalang::{
    analysis::AudioAnalyzer, audio_engine_bridge::module_registry, compile, runtime::AudioRuntime,
};

const TEST_SAMPLE_RATE_HZ: f32 = 44_100.0;
const TEST_RENDER_SECS: f32 = 2.0;
const TEST_BPM: f64 = 120.0;
const SILENT_PEAK_FLOOR_DB: f32 = -70.0;
const RUNAWAY_PEAK_CEILING_DB: f32 = 6.0;
const MAX_DC_OFFSET: f32 = 0.05;
const MAX_DISCONTINUITIES: usize = 5;

const SCRIPT_HEADER: &str = "bpm: 120\n\n";
const SYNTH_TRACK: &str = "synth_node";
const DRUM_TRACK: &str = "drum_node";
const SYNTH_SECTION: &str = "\n\n#a 2bars {\n    synth_node [A3:2bars]\n}\n";
const DRUM_SECTION: &str =
    "\n\n#a 2bars {\n    drum_node [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n";

const SYNTH_WAVEFORMS: &[&str] = &[
    "saw", "sine", "square", "triangle", "pulse", "piano", "pluck", "pad",
];
/// `Noise(#color)` is its own source (`SPEC.md` §8.1), not a `PolySynth` waveform.
const NOISE_COLORS: &[&str] = &["white", "pink", "brown"];
const DRUM_TYPES: &[&str] = &[
    "kick",
    "snare",
    "clap",
    "hat_closed",
    "hat_open",
    "ride",
    "crash",
    "perc",
];

const SUSTAINED_SOURCE_WAVEFORM: &str = "saw";
const PLUCKED_SOURCE_WAVEFORM: &str = "pluck";

const REGISTRY_CATEGORY_FILTER: &str = "filter";
const REGISTRY_CATEGORY_DYNAMICS: &str = "dynamics";
const REGISTRY_CATEGORY_EFFECT: &str = "effect";
const REGISTRY_CATEGORY_DISTORTION: &str = "distortion";

const BANNER_RULE: &str =
    "=========================================================================";
const HELP_TEXT: &str = "module-tester - Tona module health and sound diagnostics

USAGE:
    module-tester [OPTIONS]

Compiles and renders one generated script per synth waveform, drum voice, and registered
filter / dynamics / effect module, then checks the audio for silence, runaway level, DC
offset, NaN/Inf samples, and discontinuities.

OPTIONS:
    -h, --help    Print this help message and exit

EXIT CODES:
    0             Every module rendered healthy audio
    1             One or more modules failed
    2             Command-line usage error";

const EXIT_CODE_USAGE_ERROR: u8 = 2;

/// Processor families exercised through a one-device chain on a `PolySynth` source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessorCategory {
    Filter,
    Dynamics,
    Effect,
}

impl ProcessorCategory {
    /// Maps a registry category string to a tested processor family.
    fn from_registry_category(category: &str) -> Option<Self> {
        match category {
            REGISTRY_CATEGORY_FILTER => Some(Self::Filter),
            REGISTRY_CATEGORY_DYNAMICS => Some(Self::Dynamics),
            REGISTRY_CATEGORY_EFFECT | REGISTRY_CATEGORY_DISTORTION => Some(Self::Effect),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Filter => "Filter",
            Self::Dynamics => "Dynamics",
            Self::Effect => "Effect",
        }
    }

    /// Sustained saw for tone-shaping devices, plucked source for time-based effects.
    const fn source_waveform(self) -> &'static str {
        match self {
            Self::Filter | Self::Dynamics => SUSTAINED_SOURCE_WAVEFORM,
            Self::Effect => PLUCKED_SOURCE_WAVEFORM,
        }
    }
}

/// One generated diagnostic: display name plus its canonical Tona script.
struct ModuleTest {
    name: String,
    script: String,
}

fn poly_synth_constructor(waveform: &str) -> String {
    format!("PolySynth(waveform: #{waveform})")
}

/// Builds a pitched-source script, optionally followed by one default-argument device.
fn synth_script(constructor: &str, device: Option<&str>) -> String {
    let chain = device.map_or_else(String::new, |device_name| format!(".{device_name}()"));
    format!("{SCRIPT_HEADER}{SYNTH_TRACK} = {constructor}{chain}{SYNTH_SECTION}")
}

fn drum_script(drum_type: &str) -> String {
    format!("{SCRIPT_HEADER}{DRUM_TRACK} = Drum(#{drum_type}){DRUM_SECTION}")
}

/// Compiles and renders `script`, returning the pass summary or the failure reason.
fn test_module(script: &str) -> Result<String, String> {
    let compile_res = compile(script);
    let Some(graph) = compile_res.graph else {
        let errs: Vec<String> = compile_res
            .diagnostics
            .iter()
            .map(|d| d.message.to_string())
            .collect();
        return Err(format!("Compilation failed: {}", errs.join("; ")));
    };

    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(TEST_RENDER_SECS);

    let analyzer = AudioAnalyzer::new(TEST_SAMPLE_RATE_HZ);
    let report = analyzer.analyze(&left, &right, TEST_BPM);

    let max_peak = report.peak_db_l.max(report.peak_db_r);
    let rms = f32::midpoint(report.rms_db_l, report.rms_db_r);

    let mut issues = Vec::new();
    if report.nan_inf_count > 0 {
        issues.push(format!(
            "NaN/Inf count: {count}",
            count = report.nan_inf_count
        ));
    }
    if max_peak < SILENT_PEAK_FLOOR_DB {
        issues.push(format!("Silent/Unresponsive: Peak {max_peak:.1} dBFS"));
    }
    if max_peak > RUNAWAY_PEAK_CEILING_DB {
        issues.push(format!("Runaway signal/Clipping: Peak {max_peak:.1} dBFS"));
    }
    if report.dc_offset_l.abs() > MAX_DC_OFFSET || report.dc_offset_r.abs() > MAX_DC_OFFSET {
        issues.push(format!(
            "High DC offset: L={l:.4}, R={r:.4}",
            l = report.dc_offset_l,
            r = report.dc_offset_r
        ));
    }
    if report.discontinuities_count > MAX_DISCONTINUITIES {
        issues.push(format!(
            "Discontinuities/Clicks: {c}",
            c = report.discontinuities_count
        ));
    }

    if issues.is_empty() {
        Ok(format!(
            "PASS (Peak: {max_peak:.1} dBFS, RMS: {rms:.1} dBFS, Centroid: {sc:.0} Hz, Width: {sw:.2})",
            sc = report.spectral_centroid_hz,
            sw = report.stereo_width
        ))
    } else {
        Err(format!("FAIL: {}", issues.join(", ")))
    }
}

fn generate_dynamic_tests() -> Vec<ModuleTest> {
    let mut tests = Vec::new();

    for waveform in SYNTH_WAVEFORMS {
        tests.push(ModuleTest {
            name: format!("PolySynth ({waveform})"),
            script: synth_script(&poly_synth_constructor(waveform), None),
        });
    }

    for color in NOISE_COLORS {
        tests.push(ModuleTest {
            name: format!("Noise ({color})"),
            script: synth_script(&format!("Noise(#{color})"), None),
        });
    }

    for drum_type in DRUM_TYPES {
        tests.push(ModuleTest {
            name: format!("DrumMachine ({drum_type})"),
            script: drum_script(drum_type),
        });
    }

    for desc in module_registry().get_registered_modules() {
        let Some(category) = ProcessorCategory::from_registry_category(desc.category) else {
            continue;
        };
        tests.push(ModuleTest {
            name: format!(
                "{name} ({label})",
                name = desc.name,
                label = category.label()
            ),
            script: synth_script(
                &poly_synth_constructor(category.source_waveform()),
                Some(&desc.snake_case_name()),
            ),
        });
    }

    tests
}

fn run_all_tests() -> ExitCode {
    println!("{BANNER_RULE}");
    println!("🔍 TONALANG & AUDIO ENGINE DYNAMIC HEALTH & SOUND DIAGNOSTICS");
    println!("{BANNER_RULE}\n");

    let tests = generate_dynamic_tests();
    let total_count = tests.len();

    let mut failed_count = 0_usize;
    for test in &tests {
        print!("  Testing {name:<36} ... ", name = test.name);
        match test_module(&test.script) {
            Ok(detail) => println!("✅ {detail}"),
            Err(detail) => {
                println!("❌ {detail}");
                failed_count += 1;
            }
        }
    }

    println!("\n{BANNER_RULE}");
    if failed_count == 0 {
        println!("🎉 ALL {total_count} DYNAMIC MODULES & INSTRUMENT ENGINES HEALTHY!");
    } else {
        println!(
            "⚠️ {failed_count} OF {total_count} MODULES FAILED VERIFICATION (SEE DETAILS ABOVE)"
        );
    }
    println!("{BANNER_RULE}\n");

    if failed_count == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        None => run_all_tests(),
        Some("-h" | "--help") => {
            println!("{HELP_TEXT}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("Error: unknown argument '{other}'\n\n{HELP_TEXT}");
            ExitCode::from(EXIT_CODE_USAGE_ERROR)
        }
    }
}

#[cfg(test)]
mod tests {
    use tonalang::compile;

    use super::{ProcessorCategory, generate_dynamic_tests, test_module};

    #[test]
    fn every_generated_module_script_compiles_to_a_graph() {
        let tests = generate_dynamic_tests();
        assert!(!tests.is_empty(), "generator must produce module scripts");
        let failures: Vec<&str> = tests
            .iter()
            .filter(|test| compile(&test.script).graph.is_none())
            .map(|test| test.name.as_str())
            .collect();
        assert!(
            failures.is_empty(),
            "{} of {} generated scripts failed to compile: {failures:?}",
            failures.len(),
            tests.len()
        );
    }

    #[test]
    fn saw_polysynth_script_renders_healthy_audible_audio() {
        let tests = generate_dynamic_tests();
        let saw = tests
            .iter()
            .find(|test| test.name == "PolySynth (saw)")
            .expect("generator must include the saw PolySynth script");
        let outcome = test_module(&saw.script);
        assert!(
            outcome.is_ok(),
            "saw PolySynth must render healthy audio: {outcome:?}"
        );
    }

    #[test]
    fn registry_categories_map_to_processor_families() {
        assert_eq!(
            ProcessorCategory::from_registry_category("filter"),
            Some(ProcessorCategory::Filter)
        );
        assert_eq!(
            ProcessorCategory::from_registry_category("distortion"),
            Some(ProcessorCategory::Effect)
        );
        assert_eq!(ProcessorCategory::from_registry_category("synth"), None);
    }
}
