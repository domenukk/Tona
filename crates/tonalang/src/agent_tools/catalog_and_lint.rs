//! Scale note expansion, mix-topology linting, and dynamic DSP module catalog queries for AI Co-Producer tools.

use super::{
    AudioAnalyzer, DspModuleDynamicEntry, MixTopologyFinding, compile, get_scale_intervals,
    module_registry,
};

const DEFAULT_ROOT_INDEX_C: usize = 0;
const DEFAULT_TOPOLOGY_LINT_SAMPLE_RATE_HZ: f32 = 48_000.0;

#[must_use]
pub fn compute_scale_notes_vec(root: &str, scale: &str, octave: i32) -> Vec<String> {
    let clean_root = root.trim().trim_end_matches(|ch: char| ch.is_ascii_digit());
    let chromatic = [
        "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    let root_idx = chromatic
        .iter()
        .position(|&n| n.eq_ignore_ascii_case(clean_root))
        .unwrap_or_else(|| {
            tracing::debug!(root = %root, "Unrecognized scale root note; defaulting to C");
            DEFAULT_ROOT_INDEX_C
        });
    let mut intervals: Vec<usize> = get_scale_intervals(scale)
        .iter()
        .filter_map(|&s| (s >= 0).then_some(s as usize))
        .collect();
    if intervals.last().copied() != Some(12) {
        intervals.push(12);
    }
    intervals
        .into_iter()
        .map(|s| {
            format!(
                "{}{}",
                chromatic[(root_idx + s) % 12],
                octave + ((root_idx + s) / 12) as i32
            )
        })
        .collect()
}

fn push_finding(
    out: &mut Vec<MixTopologyFinding>,
    code: &str,
    level: &str,
    title: &str,
    message: &str,
    auto_fix: &str,
) {
    out.push(MixTopologyFinding {
        code: code.to_string(),
        level: level.to_string(),
        title: title.to_string(),
        message: message.to_string(),
        recommendation: None,
        auto_fix: auto_fix.to_string(),
    });
}

#[must_use]
pub fn lint_mix_topology_findings(code: &str) -> Vec<MixTopologyFinding> {
    let mut findings = Vec::new();
    let lower = code.to_lowercase();
    let has_sub_audible_lpf_cutoff = [
        "cutoff: 20.hz",
        "cutoff: 30.hz",
        "cutoff: 40.hz",
        "cutoff: 20hz",
        "cutoff: 30hz",
        "cutoff: 40hz",
        ".lpf(20hz",
        ".lpf(30hz",
        ".lpf(40hz",
    ]
    .iter()
    .any(|pat| lower.contains(pat));
    if (lower.contains("ladderfilter") || lower.contains("lowpass") || lower.contains(".lpf("))
        && has_sub_audible_lpf_cutoff
    {
        push_finding(
            &mut findings,
            "W001",
            "warning",
            "Sub-Audible Lowpass Cutoff Trap",
            "A low-pass filter (`.lpf` / `LowPass` / `LadderFilter`) has cutoff <= 40hz, which mutes audible signal. Use `.hpf(...)` for sub-bass rumble carving or raise cutoff above 250hz.",
            "convert_to_highpass_or_raise_cutoff",
        );
    }
    let unkeyed_sc = [
        "kick > comp",
        "drums > comp",
        "kick -> comp",
        "drums -> comp",
    ]
    .iter()
    .any(|pat| lower.contains(pat));
    if (lower.contains("compressor") || lower.contains(".compress("))
        && unkeyed_sc
        && !lower.contains(".sidechain")
        && !lower.contains(":sidechain")
    {
        push_finding(
            &mut findings,
            "W002",
            "warning",
            "Unkeyed Sidechain Compression",
            "Kick is routed directly into compressor audio input instead of key input. Use `kick.duck(target, amount: 0.8)` or `kick -> comp.sidechain` to trigger ducking.",
            "add_sidechain_key",
        );
    }
    if [
        "master > master",
        "out > out",
        "master -> master",
        "out -> out",
    ]
    .iter()
    .any(|pat| code.contains(pat))
    {
        push_finding(
            &mut findings,
            "E001",
            "error",
            "Master Output Feedback Loop",
            "Output bus is routed into itself, creating an illegal feedback loop.",
            "remove_master_loop",
        );
    }
    if code.contains("let ")
        && (code.contains("Synth") || code.contains("Sample"))
        && !["-> out", "> out", "-> master", "> master", "mix {"]
            .iter()
            .any(|pat| code.contains(pat))
    {
        push_finding(
            &mut findings,
            "W003",
            "info",
            "Unrouted Instrument Node",
            "Instruments are declared with legacy `let` and never routed. Use top-level `track = Synth(...)` with `mix { ... }` or `track -> out`.",
            "route_to_out",
        );
    }
    if let Some(ref graph) = compile(code).graph {
        for w in AudioAnalyzer::new(DEFAULT_TOPOLOGY_LINT_SAMPLE_RATE_HZ).lint_graph(graph) {
            findings.push(MixTopologyFinding {
                code: w.code.to_string(),
                level: "warning".to_string(),
                title: "Mix Graph Topology Warning".to_string(),
                message: w.message,
                recommendation: Some(w.recommendation),
                auto_fix: "inspect_graph_routing".to_string(),
            });
        }
        for w in AudioAnalyzer::lint_processing_budget(graph) {
            findings.push(MixTopologyFinding {
                code: w.code,
                level: "warning".to_string(),
                title: "Mix Processing-Budget Warning".to_string(),
                message: w.message,
                recommendation: Some(w.recommendation),
                auto_fix: "inspect_processing_budget".to_string(),
            });
        }
    }
    findings
}

#[must_use]
pub fn query_dsp_modules_typed(query: &str) -> Vec<DspModuleDynamicEntry> {
    let q = query.trim().to_lowercase();
    let mut results = Vec::new();
    for desc in module_registry().get_registered_modules() {
        let def = (desc.factory)().definition();
        let inputs: Vec<String> = def.inputs.iter().map(|i| i.name.clone()).collect();
        let outputs: Vec<String> = def.outputs.iter().map(|o| o.name.clone()).collect();
        let aliases: Vec<String> = desc.aliases.iter().map(|a| (*a).to_string()).collect();
        let parameter_aliases: Vec<String> = desc
            .parameter_aliases
            .iter()
            .map(|(a, t)| format!("{a}->{t}"))
            .collect();
        if q.is_empty()
            || q == "all"
            || q == "*"
            || desc.name.to_lowercase().contains(&q)
            || desc.category.to_lowercase().contains(&q)
            || desc.description.to_lowercase().contains(&q)
            || aliases.iter().any(|a| a.to_lowercase().contains(&q))
            || inputs.iter().any(|p| p.to_lowercase().contains(&q))
        {
            results.push(DspModuleDynamicEntry {
                name: desc.name.to_string(),
                category: desc.category.to_string(),
                aliases,
                description: desc.description.to_string(),
                inputs,
                outputs,
                parameter_aliases,
            });
        }
    }
    results
}

#[must_use]
pub fn query_dsp_modules_dynamic(query: &str) -> Vec<serde_json::Value> {
    query_dsp_modules_typed(query)
        .into_iter()
        .filter_map(|entry| match serde_json::to_value(&entry) {
            Ok(val) => Some(val),
            Err(err) => {
                tracing::warn!(
                    module = %entry.name,
                    error = %err,
                    "Failed to serialize DspModuleDynamicEntry"
                );
                None
            }
        })
        .collect()
}
