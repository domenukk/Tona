//! Master loudness reporting, deep audio analysis with 4-device translation summary, JSON report
//! export, and bar-aligned reference audio comparison for `tona-render`.

use std::path::Path;

use serde::Serialize;
use tonalang::{
    analysis::{
        AudioAnalyzer, DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS, DeliveryTarget,
        MultiDeviceTranslationReport, ReferenceAlignMode, ReferenceCompareRequest,
        compare_rendered_to_reference_file, device_translation::MAX_TRANSLATION_SCORE,
        format_reference_comparison_markdown, streaming::StreamingMeterReport,
    },
    render_output::RetainedMaster,
    types::CompiledGraph,
};

const LIMITER_PROBE_MAX_BEATS: f64 = 32.0;
const DEFAULT_REFERENCE_OFFSET_SECS: f64 = 0.0;

/// CLI parameters controlling bar-aligned reference audio comparison.
#[derive(Debug, Clone, Copy)]
pub struct ReferenceCompareCliConfig<'a> {
    pub reference_path: &'a Path,
    pub reference_offset_secs: Option<f64>,
    pub auto_align: bool,
    pub compare_json_path: Option<&'a Path>,
    /// Explicit `--target` gate profile; `None` defers to the script's `mastering:` directive.
    pub target_override: Option<DeliveryTarget>,
}

/// Prints the constant-memory master meter summary of a render.
pub fn print_master_levels(levels: &StreamingMeterReport) {
    println!(
        "Master: {:.2} s | {:.1} LUFS integrated | LRA {:.1} LU | max short-term {:.1} LUFS | true peak {:.2} dBTP | sample peak {:.2} dBFS | crest {:.1} dB | correlation {:+.2} | DC {:+.5} | clipped samples {} | max step {:.3}",
        levels.duration_secs,
        levels.integrated_lufs,
        levels.loudness_range_lu,
        levels.max_short_term_lufs,
        levels.true_peak_dbtp,
        levels.sample_peak_dbfs,
        levels.crest_factor_db,
        levels.stereo_correlation,
        levels.dc_offset,
        levels.clipped_samples,
        levels.max_sample_step,
    );
}

/// Serializes `value` as pretty-printed JSON to `path`, creating parent directories if needed.
pub fn write_pretty_json_file<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create directory '{}': {err}", parent.display()))?;
    }
    let mut payload = serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to serialize JSON for '{}': {err}", path.display()))?;
    payload.push('\n');
    std::fs::write(path, payload)
        .map_err(|err| format!("failed to write JSON '{}': {err}", path.display()))
}

/// Formats a concise 4-device playback translation summary table for terminal output.
#[must_use]
pub fn format_device_translation_summary(dt: &MultiDeviceTranslationReport) -> String {
    let mut parts = vec![format!(
        "### Multi-Device Playback Translation (advisory, target {})\n\
         - **Translation Score**: {}/{MAX_TRANSLATION_SCORE} (informational) | **Mono Loss**: {:.2} dB (phase {:.3}) | **Fundamental Ratio**: {:.3} [{}] | **Laptop Harshness**: {:.2}\n\n\
         | Device | LUFS | Loss (dB) | Crest (dB) | Harshness | Verdict |\n\
         | :--- | ---: | ---: | ---: | ---: | :--- |\n",
        dt.target_profile.upper_str(),
        dt.translation_score,
        dt.mono_compatibility_loss_db,
        dt.phase_correlation,
        dt.missing_fundamental_ratio,
        dt.missing_fundamental_status,
        dt.laptop_harshness_index,
    )];
    for dev in &dt.devices {
        parts.push(format!(
            "| {} | {:.1} | {:.1} | {:.1} | {:.2} | {} |\n",
            dev.display_name,
            dev.approx_lufs,
            dev.level_loss_db,
            dev.crest_factor_db,
            dev.harshness_index,
            dev.verdict,
        ));
    }
    if !dt.recommendations.is_empty() {
        parts.push(String::from("\n**Translation Notes**:\n"));
        for rec in &dt.recommendations {
            parts.push(format!("- {rec}\n"));
        }
    }
    parts.concat()
}

/// Resolves the gate profile: an explicit `--target` wins, then the script's `mastering:`
/// directive (`CompiledGraph::mastering_target`), then `auto`.
#[must_use]
pub fn resolve_delivery_target(
    graph: &CompiledGraph,
    target_override: Option<DeliveryTarget>,
) -> DeliveryTarget {
    target_override.unwrap_or_else(|| graph.delivery_target())
}

/// Prints topology lint findings, the full mastering analysis report, the 4-device playback
/// translation summary, and optionally writes `AudioAnalysisReport` JSON to `analyze_json_path`.
pub fn print_full_analysis(
    sample_rate: f32,
    graph: &CompiledGraph,
    master: &RetainedMaster,
    analyze_json_path: Option<&Path>,
    target_override: Option<DeliveryTarget>,
) -> Result<(), String> {
    let target = resolve_delivery_target(graph, target_override);
    println!(
        "\nRunning deep audio mastering analysis (target: {})...",
        target.upper_str()
    );
    let analyzer = AudioAnalyzer::new(sample_rate);
    let lint_findings = analyzer.lint_graph(graph);
    if !lint_findings.is_empty() {
        println!(
            "\n### Mix Topology & Routing Diagnostics ({} findings):",
            lint_findings.len()
        );
        for finding in &lint_findings {
            println!("  * [{}] {}", finding.code, finding.message);
            println!("    Recommendation: {}", finding.recommendation);
        }
    }
    let mut report = analyzer.analyze_for_target(&master.left, &master.right, graph.bpm, target);
    report.processing_budget_warnings = AudioAnalyzer::lint_processing_budget(graph);
    report.limiter_load_db = Some(AudioAnalyzer::measure_limiter_load_db(
        graph,
        LIMITER_PROBE_MAX_BEATS,
        sample_rate,
    ) as f32);
    let markdown = analyzer.format_markdown_report(&report);
    println!("\n{markdown}");
    if let Some(ref device_translation) = report.device_translation {
        println!("{}", format_device_translation_summary(device_translation));
    }
    if let Some(json_path) = analyze_json_path {
        write_pretty_json_file(json_path, &report)?;
        println!("Exported analysis JSON to: {}", json_path.display());
    }
    Ok(())
}

/// Resolves the [`ReferenceAlignMode`] from `--auto-align` and `--reference-offset`.
#[must_use]
pub fn resolve_reference_align_mode(
    auto_align: bool,
    reference_offset_secs: Option<f64>,
) -> ReferenceAlignMode {
    if auto_align {
        ReferenceAlignMode::AutoOnset {
            max_search_secs: DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS,
        }
    } else {
        let offset = reference_offset_secs.unwrap_or(DEFAULT_REFERENCE_OFFSET_SECS);
        ReferenceAlignMode::ExactOffsetSecs(offset)
    }
}

/// Compares the retained stereo master against `config.reference_path`, prints the Markdown
/// comparison report, and optionally writes `ReferenceComparisonReport` JSON.
pub fn run_reference_comparison(
    sample_rate: f32,
    graph: &CompiledGraph,
    master: &RetainedMaster,
    config: &ReferenceCompareCliConfig<'_>,
) -> Result<(), String> {
    let align_mode = resolve_reference_align_mode(config.auto_align, config.reference_offset_secs);
    let target = resolve_delivery_target(graph, config.target_override);
    let compare_request = ReferenceCompareRequest::new(graph.bpm)
        .with_beats_per_bar(graph.beats_per_bar())
        .with_align_mode(align_mode)
        .with_target(target);
    let sample_rate_u32 = sample_rate.max(0.0).round() as u32;
    let cmp_report = compare_rendered_to_reference_file(
        config.reference_path,
        &master.left,
        &master.right,
        sample_rate_u32,
        &compare_request,
        Some(graph),
    )?;
    let markdown = format_reference_comparison_markdown(&cmp_report);
    println!("\n{markdown}");
    if let Some(json_path) = config.compare_json_path {
        write_pretty_json_file(json_path, &cmp_report)?;
        println!(
            "Exported reference comparison JSON to: {}",
            json_path.display()
        );
    }
    Ok(())
}
