//! Hermetic Integration Test Suite for Tona Skills Library
//!
//! Validates:
//! 1. All skills in `skills/` contain `SKILL.md` and `README.md`.
//! 2. Frontmatter in `SKILL.md` matches directory name and has valid description.
//! 3. All files are strictly below 1200 lines.
//! 4. Every `Tona` code snippet in every skill parses and compiles with zero errors and
//!    zero warnings, and is in canonical `tona-fmt` form (`format_script(s) == s`).
//! 5. Flagship compositions across `skills/` render clean Studio-Grade audio.

use std::{fs, path::PathBuf};

use tonalang::{
    analysis::AudioAnalyzer,
    compile,
    formatter::format_script,
    runtime::AudioRuntime,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_PREVIEW_SECONDS: f32 = 4.0;
const MIN_SKILL_COUNT: usize = 11;
const MIN_VERIFIED_SNIPPETS: usize = 50;
const MIN_STANDALONE_COMPOSITIONS: usize = 4;
const MIN_STUDIO_GRADE_TEMPLATES: usize = 3;
const STUDIO_GRADE_MIN_NODES: usize = 10;
const MIN_PHASE_CORRELATION: f32 = 0.5;
const MIN_STEREO_WIDTH: f32 = 0.25;
const LIMITER_PROBE_BEATS: f64 = 16.0;
const MAX_SKILL_LIMITER_LOAD_DB: f64 = 3.0;
const MAX_LINES_LIMIT: usize = 1200;
const BANNED_BUZZWORDS: &[&str] = &[
    "revolutionary",
    "cutting-edge",
    "game-changing",
    "next-generation",
    "unprecedented",
    "state-of-the-art",
    "seamlessly",
    "unleash",
];

fn get_skills_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // crates/tonalang -> ../../skills
    manifest_dir.join("../../skills")
}

#[test]
fn test_all_skills_have_required_structure_and_limits() {
    let skills_dir = get_skills_dir();
    assert!(
        skills_dir.is_dir(),
        "Skills directory does not exist: {skills_dir:?}"
    );

    let entries = fs::read_dir(&skills_dir).expect("Cannot read skills dir");
    let mut skill_count = 0;

    for entry in entries {
        let entry = entry.expect("Dir entry error");
        let path = entry.path();
        if !path.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }

        let skill_name = path.file_name().unwrap().to_string_lossy().to_string();
        let skill_md_path = path.join("SKILL.md");
        let readme_md_path = path.join("README.md");

        assert!(skill_md_path.is_file(), "Missing SKILL.md in {path:?}");
        assert!(readme_md_path.is_file(), "Missing README.md in {path:?}");

        // Check line counts
        let skill_content = fs::read_to_string(&skill_md_path).expect("Read SKILL.md");
        let skill_lines = skill_content.lines().count();
        assert!(
            skill_lines < MAX_LINES_LIMIT,
            "{skill_md_path:?} exceeds limit of {MAX_LINES_LIMIT} lines: {skill_lines}"
        );

        let readme_content = fs::read_to_string(&readme_md_path).expect("Read README.md");
        let readme_lines = readme_content.lines().count();
        assert!(
            readme_lines < MAX_LINES_LIMIT,
            "{readme_md_path:?} exceeds limit of {MAX_LINES_LIMIT} lines: {readme_lines}"
        );

        let refs_dir = path.join("references");
        if refs_dir.is_dir() {
            for ref_entry in fs::read_dir(&refs_dir).expect("Read references dir") {
                let ref_path = ref_entry.expect("Ref entry error").path();
                if ref_path.extension().and_then(|e| e.to_str()) == Some("md") {
                    let ref_content = fs::read_to_string(&ref_path).expect("Read reference md");
                    let ref_lines = ref_content.lines().count();
                    assert!(
                        ref_lines < MAX_LINES_LIMIT,
                        "{ref_path:?} exceeds limit of {MAX_LINES_LIMIT} lines: {ref_lines}"
                    );
                }
            }
        }

        // Check frontmatter in SKILL.md (normalize CRLF for Windows core.autocrlf checkouts).
        let normalized_skill = skill_content.replace("\r\n", "\n");
        assert!(
            normalized_skill.starts_with("---\n"),
            "{skill_md_path:?} must start with YAML frontmatter"
        );
        let end_idx = normalized_skill[4..]
            .find("\n---\n")
            .expect("Closing frontmatter delimiter");
        let frontmatter = &normalized_skill[4..4 + end_idx];

        let mut has_name = false;
        let mut has_desc = false;
        for line in frontmatter.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if key == "name" {
                    assert_eq!(
                        val, skill_name,
                        "Frontmatter name '{val}' must match dir '{skill_name}' in {skill_md_path:?}"
                    );
                    has_name = true;
                } else if key == "description" {
                    assert!(
                        !val.is_empty(),
                        "Description cannot be empty in {skill_md_path:?}"
                    );
                    has_desc = true;
                }
            }
        }
        assert!(
            has_name,
            "Missing 'name:' in frontmatter of {skill_md_path:?}"
        );
        assert!(
            has_desc,
            "Missing 'description:' in frontmatter of {skill_md_path:?}"
        );

        // Check for marketing buzzwords in README.md
        let lower_readme = readme_content.to_lowercase();
        for &buzzword in BANNED_BUZZWORDS {
            assert!(
                !lower_readme.contains(buzzword),
                "README {readme_md_path:?} contains forbidden buzzword '{buzzword}'"
            );
        }

        skill_count += 1;
    }

    assert!(
        skill_count >= MIN_SKILL_COUNT,
        "Expected at least {MIN_SKILL_COUNT} skills, found {skill_count}"
    );
}

fn read_sorted_skill_dirs() -> Vec<std::fs::DirEntry> {
    let skills_dir = get_skills_dir();
    let dir_iter = fs::read_dir(&skills_dir)
        .unwrap_or_else(|err| panic!("Cannot read skills dir {}: {err}", skills_dir.display()));
    let mut entries = Vec::new();
    for entry_res in dir_iter {
        let entry = entry_res.unwrap_or_else(|err| {
            panic!("Directory entry error in {}: {err}", skills_dir.display())
        });
        entries.push(entry);
    }
    entries.sort_by_key(std::fs::DirEntry::file_name);
    entries
}

fn extract_tona_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut in_block = false;
    let mut current = String::new();

    for line in markdown.lines() {
        let fence = line.trim_end();
        if fence == "```tona" || fence == "```tonalang" {
            in_block = true;
            current.clear();
        } else if in_block && line.starts_with("```") {
            in_block = false;
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                blocks.push(trimmed.to_string());
            }
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    blocks
}

fn is_disallowed_snippet_diagnostic(d: &tonalang::types::Diagnostic) -> bool {
    (d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        && d.code != Some(tonalang::types::DiagnosticCode::MissingSampleFile)
}

const STANDALONE_HARNESS_PREAMBLE: &str = "\
bpm: 128
root: C3
scale: #minor

kick           = Drum(#kick)
snare          = Drum(#snare)
clap           = Drum(#clap)
hat_c          = Drum(#hat_closed, choke: 1)
hat_o          = Drum(#hat_open, choke: 1)
hats           = Drum(#hat_closed)
hat_open       = Drum(#hat_open)
shaker         = Drum(#shaker)
rim            = Drum(#rim)
perc           = Drum(#tom)
bell           = Drum(#ride)
bass           = Saw()
lead           = Saw()
lead_filter    = LadderFilter(cutoff: 2khz)
filter         = LadderFilter(cutoff: 2khz)
lfo            = Lfo(rate: 1/4, shape: #sine, depth: 0.5)
lfo -> filter.cutoff
synth          = Saw()
acid           = Saw()
pad            = PolySynth(waveform: #pad)
chords         = PolySynth(waveform: #pad)
riser          = Saw()
lead_eq        = Eq()
lead_delay     = PingPongDelay(time: 3/16, mix: 0.25)
pad_filter     = LadderFilter(cutoff: 1.8khz)
pad_reverb     = Reverb(mix: 0.3)
drum_bus       = Bus()
synth_bus      = Bus()
bass_bus       = Bus()
sub_bus        = Bus()
master_bus     = Bus()
master_chain   = Bus()
mix_bus        = Bus()
master_comp    = Compressor(thresh: -12db)
master_limiter = Limiter(ceiling: -1db)
";

const SECTION_HARNESS_PREAMBLE: &str = "\
bpm: 128
root: C3
scale: #minor

kick       = Drum(#kick)
snare      = Drum(#snare)
clap       = Drum(#clap)
hat_c      = Drum(#hat_closed, choke: 1)
hat_o      = Drum(#hat_open, choke: 1)
hats       = Drum(#hat_closed)
hat_open   = Drum(#hat_open)
shaker     = Drum(#shaker)
rim        = Drum(#rim)
perc       = Drum(#tom)
bell       = Drum(#ride)
bass       = Saw()
lead       = Saw()
synth      = Saw()
acid       = Saw()
pad        = PolySynth(waveform: #pad)
chords     = PolySynth(waveform: #pad)
breakbeat  = Sample(\"drum_break_120bpm.wav\").slice(16)
chop       = Sample(\"vocal_chop.wav\")
sample_hit = Sample(\"stab.wav\")
vocal      = Sample(\"vocal_chop_1.wav\")
k1         = Sample(\"kick_punch.wav\")
s1         = Sample(\"snare_acoustic.wav\")
h1         = Sample(\"hat_closed.wav\")
c1         = Sample(\"clap_stereo.wav\")
";

fn assert_snippet_canonical_format(snippet: &str) -> Result<(), String> {
    let formatted = format_script(snippet);
    let formatted_trimmed = formatted.trim_end_matches('\n');
    if formatted_trimmed != snippet {
        return Err(format!(
            "Snippet is not in canonical `tona-fmt` form:\n--- expected (tona-fmt) ---\n{formatted_trimmed}\n--- actual ---\n{snippet}"
        ));
    }
    let reformatted = format_script(&formatted);
    if reformatted != formatted {
        return Err(format!(
            "Snippet failed `tona-fmt` idempotency:\n{formatted}"
        ));
    }
    Ok(())
}

fn check_processing_budget(
    graph: Option<&tonalang::types::CompiledGraph>,
    snippet: &str,
) -> Result<(), String> {
    if let Some(compiled_graph) = graph {
        let budget_warnings = AudioAnalyzer::lint_processing_budget(compiled_graph);
        if !budget_warnings.is_empty() {
            return Err(format!(
                "Skill snippet emitted processing-budget lint warning(s) (W012-W015): {budget_warnings:?}\nSnippet code:\n{snippet}"
            ));
        }
    }
    Ok(())
}

fn compile_snippet(snippet: &str) -> Result<(), String> {
    assert_snippet_canonical_format(snippet)?;

    // 1. Direct self-contained script compilation (0 errors, 0 warnings, 0 W012-W015).
    let res = compile(snippet);
    let direct_diags: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| is_disallowed_snippet_diagnostic(d))
        .collect();
    if direct_diags.is_empty() {
        return check_processing_budget(res.graph.as_ref(), snippet);
    }
    if snippet
        .lines()
        .any(|line| line.trim_start().starts_with("bpm:"))
    {
        return Err(format!(
            "Standalone skill script emitted diagnostics: {direct_diags:?}\nSnippet code:\n{snippet}"
        ));
    }

    // 2. Top-level fragment wrapped with pre-declared canonical tracks/buses.
    let harness = format!("{STANDALONE_HARNESS_PREAMBLE}\n{snippet}\n");
    let wrapped_res = compile(&harness);
    let wrapped_diags: Vec<_> = wrapped_res
        .diagnostics
        .iter()
        .filter(|d| is_disallowed_snippet_diagnostic(d))
        .collect();
    if wrapped_diags.is_empty() {
        return check_processing_budget(wrapped_res.graph.as_ref(), snippet);
    }

    // 3. Section-body fragment wrapped inside a canonical `#test 4bars` + `song { #test }`.
    let indented: String = snippet
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("    {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let section_harness = format!(
        r#"{SECTION_HARNESS_PREAMBLE}
#test 4bars {{
{indented}
}}

song {{
    #test
}}
"#
    );
    let sec_res = compile(&section_harness);
    let sec_diags: Vec<_> = sec_res
        .diagnostics
        .iter()
        .filter(|d| is_disallowed_snippet_diagnostic(d))
        .collect();
    if sec_diags.is_empty() {
        return check_processing_budget(sec_res.graph.as_ref(), snippet);
    }

    Err(format!(
        "Snippet emitted errors or warnings:\nDirect: {direct_diags:?}\nWrapped: {wrapped_diags:?}\nSection: {sec_diags:?}\nSnippet code:\n{snippet}"
    ))
}

fn collect_skill_markdown_files(skill_dir: &std::path::Path, include_readme: bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let skill_md = skill_dir.join("SKILL.md");
    if skill_md.is_file() {
        files.push(skill_md);
    }
    if include_readme {
        let readme_md = skill_dir.join("README.md");
        if readme_md.is_file() {
            files.push(readme_md);
        }
    }
    let refs_dir = skill_dir.join("references");
    if refs_dir.is_dir() {
        let mut ref_files: Vec<PathBuf> = fs::read_dir(&refs_dir)
            .expect("Read references dir")
            .map(|e| e.expect("Ref entry error").path())
            .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md"))
            .collect();
        ref_files.sort();
        files.extend(ref_files);
    }
    files
}

#[test]
fn test_all_tona_snippets_in_skills_compile() {
    let entries = read_sorted_skill_dirs();
    let mut verified_snippets = 0;
    let mut failures = Vec::new();

    for entry in entries {
        let path = entry.path();
        if !path.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }

        for doc_path in collect_skill_markdown_files(&path, true) {
            let content = fs::read_to_string(&doc_path).expect("Read skill markdown");
            let snippets = extract_tona_blocks(&content);

            for (i, snippet) in snippets.iter().enumerate() {
                if let Err(err) = compile_snippet(snippet) {
                    failures.push(format!(
                        "=== {} snippet #{} ===\n{err}",
                        doc_path.display(),
                        i + 1
                    ));
                }
                verified_snippets += 1;
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {verified_snippets} skill snippets failed zero-warning canonical check:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );

    assert!(
        verified_snippets >= MIN_VERIFIED_SNIPPETS,
        "Expected at least {MIN_VERIFIED_SNIPPETS} verified snippets, found {verified_snippets}"
    );
}

#[test]
fn test_flagship_composition_from_skill_renders_clean_audio() {
    let entries = read_sorted_skill_dirs();

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE_HZ);
    let mut standalone_compositions = 0;
    let mut studio_grade_templates = 0;

    for entry in entries {
        let path = entry.path();
        if !path.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let skill_name = entry.file_name().to_string_lossy().to_string();
        for doc_path in collect_skill_markdown_files(&path, false) {
            let doc_label = doc_path
                .strip_prefix(&path)
                .unwrap_or(&doc_path)
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&doc_path).expect("Read skill markdown");
            let blocks = extract_tona_blocks(&content);

            for (idx, snippet) in blocks.iter().enumerate() {
                if !snippet
                    .lines()
                    .any(|line| line.trim_start().starts_with("bpm:"))
                {
                    continue;
                }

                let label = format!("{skill_name}/{doc_label}#snippet_{}", idx + 1);
                assert_snippet_canonical_format(snippet)
                    .unwrap_or_else(|err| panic!("{label}: {err}"));

                let compiled = compile(snippet);
                let bad_diags: Vec<_> = compiled
                    .diagnostics
                    .iter()
                    .filter(|d| is_disallowed_snippet_diagnostic(d))
                    .collect();
                assert!(
                    bad_diags.is_empty(),
                    "{label} emitted diagnostics: {bad_diags:?}"
                );
                let Some(graph) = compiled.graph else {
                    continue;
                };
                if graph.events.is_empty() {
                    continue;
                }

                let budget_warnings = AudioAnalyzer::lint_processing_budget(&graph);
                assert!(
                    budget_warnings.is_empty(),
                    "{label} emitted processing-budget warning(s) (W012-W015): {budget_warnings:?}"
                );
                let limiter_load_db = AudioAnalyzer::measure_limiter_load_db(
                    &graph,
                    LIMITER_PROBE_BEATS,
                    SAMPLE_RATE_HZ,
                );
                assert!(
                    limiter_load_db < MAX_SKILL_LIMITER_LOAD_DB,
                    "{label} limiter load {limiter_load_db:.2} dB >= {MAX_SKILL_LIMITER_LOAD_DB:.1} dB budget"
                );
                let bpm = graph.bpm;
                let node_count = graph.nodes.len();

                let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
                runtime.load_graph(graph, false);
                let (left, right) = runtime.render_offline(RENDER_PREVIEW_SECONDS);

                assert_eq!(left.len(), right.len());
                assert!(!left.is_empty(), "expected non-empty");

                let report = analyzer.analyze(&left, &right, bpm);
                assert!(
                    report.true_peak_db_l <= 0.0 && report.true_peak_db_r <= 0.0,
                    "{label} clipping: L={} R={}",
                    report.true_peak_db_l,
                    report.true_peak_db_r
                );
                assert_eq!(
                    report.discontinuities_count, 0,
                    "{label} clicks detected: {}",
                    report.discontinuities_count
                );
                assert!(
                    report.phase_correlation > MIN_PHASE_CORRELATION,
                    "{label} phase cancellation: {}",
                    report.phase_correlation
                );
                standalone_compositions += 1;

                if node_count >= STUDIO_GRADE_MIN_NODES {
                    assert!(
                        report.all_checks_passed && report.tonal.passed(),
                        "{label} failed Studio Grade analysis ({}): tonal={:?}, diags={:?}",
                        report.verdict(),
                        report.tonal.issues,
                        report.diagnostics
                    );
                    assert!(
                        report.stereo_width >= MIN_STEREO_WIDTH,
                        "{label} stereo width too narrow: {}",
                        report.stereo_width
                    );
                    studio_grade_templates += 1;
                }
            }
        }
    }

    assert!(
        standalone_compositions >= MIN_STANDALONE_COMPOSITIONS,
        "Expected at least {MIN_STANDALONE_COMPOSITIONS} standalone compositions across skills, found {standalone_compositions}"
    );
    assert!(
        studio_grade_templates >= MIN_STUDIO_GRADE_TEMPLATES,
        "Expected at least {MIN_STUDIO_GRADE_TEMPLATES} studio-grade reference compositions across skills, found {studio_grade_templates}"
    );
}
