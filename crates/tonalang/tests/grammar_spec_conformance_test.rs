//! Executable conformance test suite verifying `SPEC.md` and `GRAMMAR.md` (Track M.5).
//!
//! Asserts that:
//! 1. All grammar keywords documented in `GRAMMAR.md` are recognized by `tonalang::lexer`.
//! 2. All executable code blocks in `GRAMMAR.md` and `SPEC.md` parse and compile without fatal syntax errors.

use std::{collections::BTreeSet, fs, path::PathBuf};

use tonalang::{
    analysis::AudioAnalyzer, compile, formatter::format_script, lexer::Lexer,
    runtime::AudioRuntime, types::constants::SEVERITY_ERROR,
};

fn get_spec_and_grammar_paths() -> (PathBuf, PathBuf) {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let spec_path = manifest_dir.join("SPEC.md");
    let grammar_path = manifest_dir.join("GRAMMAR.md");
    (spec_path, grammar_path)
}

fn ensure_flm_voice_cache_for_conformance_tests() {
    static INIT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        if audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available() {
            return;
        }
        let cache_dir = std::env::temp_dir().join("flm_voice_cache");
        if let Err(err) = fs::create_dir_all(&cache_dir) {
            panic!(
                "Failed to create test voice cache dir {}: {err}",
                cache_dir.display()
            );
        }
        let seed_wav = cache_dir.join("flm_pocket_conformance_seed.wav");
        if !seed_wav.exists() {
            let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let sample_src = manifest_dir
                .parent()
                .and_then(|p| p.parent())
                .expect("workspace root")
                .join("assets/samples/vocal_chop_1.wav");
            if let Err(err) = fs::copy(&sample_src, &seed_wav) {
                panic!(
                    "Failed to seed {} from {}: {err}",
                    seed_wav.display(),
                    sample_src.display()
                );
            }
        }
        // SAFETY: Synchronized via `OnceLock::get_or_init` so `FLM_VOICE_CACHE_DIR` is initialized
        // at most once before `model: #flm` snippets compile.
        unsafe {
            std::env::set_var("FLM_VOICE_CACHE_DIR", &cache_dir);
        }
    });
}

fn extract_ebnf_block(markdown: &str) -> String {
    let mut in_block = false;
    let mut current = String::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed == "```ebnf" {
            in_block = true;
            current.clear();
        } else if in_block && trimmed == "```" {
            return current;
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    panic!("Expected a ```ebnf fenced block");
}

fn strip_ebnf_comments_and_strings(ebnf: &str) -> String {
    let bytes = ebnf.as_bytes();
    let mut out = String::with_capacity(ebnf.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'(' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b')') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            i = (i + 1).min(bytes.len());
            out.push(' ');
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn parse_ebnf_nonterminals(ebnf: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let cleaned = strip_ebnf_comments_and_strings(ebnf);
    let mut defined = BTreeSet::new();
    let mut referenced = BTreeSet::new();
    for rule in cleaned.split(';') {
        let Some((lhs, rhs)) = rule.split_once("::=") else {
            continue;
        };
        let name = lhs.trim();
        if !name.is_empty() {
            defined.insert(name.to_string());
        }
        let mut cur = String::new();
        for ch in rhs.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                cur.push(ch);
            } else {
                if cur.starts_with(|c: char| c.is_ascii_uppercase()) {
                    referenced.insert(cur.clone());
                }
                cur.clear();
            }
        }
        if cur.starts_with(|c: char| c.is_ascii_uppercase()) {
            referenced.insert(cur);
        }
    }
    (defined, referenced)
}

fn assert_canonical_format(doc_name: &str, start_line: usize, snippet: &str) {
    let formatted = format_script(snippet);
    let formatted_trimmed = formatted.trim_end_matches('\n');
    assert_eq!(
        formatted_trimmed, snippet,
        "{doc_name} snippet starting at line {start_line} is not in canonical `tona-fmt` form:\n--- expected (tona-fmt) ---\n{formatted_trimmed}\n--- actual ({doc_name}:{start_line}) ---\n{snippet}"
    );
    let reformatted = format_script(&formatted);
    assert_eq!(
        reformatted, formatted,
        "{doc_name} snippet starting at line {start_line} failed `tona-fmt` idempotency"
    );
}

fn extract_code_blocks(markdown: &str) -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let mut in_block = false;
    let mut block_start_line = 0;
    let mut current = String::new();

    for (line_idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        let is_fence_start = trimmed.starts_with("```tonalang")
            || trimmed.starts_with("```tona")
            || trimmed.starts_with("```planned-tona")
            || trimmed.starts_with("```vs");

        if is_fence_start {
            in_block = true;
            block_start_line = line_idx + 1;
            current.clear();
        } else if in_block && trimmed.starts_with("```") {
            in_block = false;
            let code = current.trim();
            if !code.is_empty() {
                blocks.push((block_start_line, code.to_string()));
            }
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    blocks
}

#[test]
fn test_ebnf_grammar_has_zero_undefined_nonterminals_and_matches_spec_appendix_a() {
    let (spec_path, grammar_path) = get_spec_and_grammar_paths();
    let grammar_md = fs::read_to_string(&grammar_path).expect("read GRAMMAR.md");
    let spec_md = fs::read_to_string(&spec_path).expect("read SPEC.md");

    let grammar_ebnf = extract_ebnf_block(&grammar_md);
    let (defined, referenced) = parse_ebnf_nonterminals(&grammar_ebnf);
    let undefined: Vec<_> = referenced.difference(&defined).collect();
    assert!(
        undefined.is_empty(),
        "GRAMMAR.md §1 EBNF has undefined nonterminals: {undefined:?}"
    );
    assert!(
        defined.contains("LiveCommand"),
        "GRAMMAR.md §1 EBNF must define `LiveCommand` matching SPEC.md Appendix A"
    );

    let spec_ebnf = extract_ebnf_block(&spec_md);
    let (spec_defined, spec_referenced) = parse_ebnf_nonterminals(&spec_ebnf);
    let missing_in_grammar: Vec<_> = spec_defined
        .union(&spec_referenced)
        .filter(|nt| !defined.contains(*nt))
        .collect();
    assert!(
        missing_in_grammar.is_empty(),
        "SPEC.md Appendix A uses nonterminals not defined in GRAMMAR.md §1: {missing_in_grammar:?}"
    );
}

#[test]
fn test_grammar_keywords_lex_recognized() {
    let (_spec_path, grammar_path) = get_spec_and_grammar_paths();
    assert!(
        grammar_path.is_file(),
        "GRAMMAR.md must exist at {grammar_path:?}"
    );

    let documented_keywords = [
        "bpm",
        "tempo",
        "meter",
        "root",
        "scale",
        "swing",
        "groove",
        "tuning",
        "seed",
        "kit",
        "focus",
        "active",
        "automix",
        "mastering",
        "preset",
        "macro",
        "drums",
        "drumkit",
        "synth",
        "fn",
        "let",
        "const",
        "effect",
        "filter",
        "sample",
        "mod",
        "plugin",
        "fx",
        "inst",
        "instrument",
        "section",
        "sec",
        "arrange",
        "loop",
        "test",
        "assert",
        "assert_audio",
    ];

    for &kw in &documented_keywords {
        let tokens = Lexer::new(kw).tokenize().expect("lex documented keyword");
        assert_eq!(tokens[0].value.to_lowercase(), kw.to_lowercase());
    }
}

#[test]
fn test_grammar_code_snippets_parse_cleanly() {
    ensure_flm_voice_cache_for_conformance_tests();
    let (_spec_path, grammar_path) = get_spec_and_grammar_paths();
    let content = fs::read_to_string(&grammar_path)
        .unwrap_or_else(|e| panic!("Failed to read {grammar_path:?}: {e}"));
    let blocks = extract_code_blocks(&content);

    assert!(
        blocks.len() >= 10,
        "Expected at least 10 Tona snippets in GRAMMAR.md, got {}",
        blocks.len()
    );

    for (start_line, snippet) in &blocks {
        assert_canonical_format("GRAMMAR.md", *start_line, snippet);
        let res = compile(snippet);
        let non_plugin_diags: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| !d.message.contains("pass-through mock"))
            .collect();

        assert!(
            non_plugin_diags.is_empty(),
            "GRAMMAR.md snippet starting at line {start_line} emitted diagnostics:\n{snippet}\nDiagnostics: {non_plugin_diags:?}"
        );
    }
}

struct BlockExpectations {
    min_events: Option<usize>,
    expected_bars: Option<f64>,
    audible: bool,
}

fn parse_block_expectations(code: &str) -> BlockExpectations {
    let mut min_events = None;
    let mut expected_bars = None;
    let mut audible = false;

    for line in code.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("// expect:") {
            let spec = rest.trim();
            if spec == "audible" {
                audible = true;
            } else if let Some(ev_str) = spec.strip_suffix("events") {
                match ev_str.trim().parse::<usize>() {
                    Ok(n) => min_events = Some(n),
                    Err(err) => panic!("Invalid integer in '// expect: {spec}': {err}"),
                }
            } else if let Some(bars_str) = spec
                .strip_suffix("bars")
                .or_else(|| spec.strip_suffix("bar"))
                && let Ok(b) = bars_str.trim().parse::<f64>()
            {
                expected_bars = Some(b);
            }
        }
    }

    BlockExpectations {
        min_events,
        expected_bars,
        audible,
    }
}

fn determine_beats_per_bar(code: &str) -> f64 {
    for line in code.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("meter:")
            && let Some((n, d)) = rest.trim().split_once('/')
            && let (Ok(num), Ok(den)) = (n.trim().parse::<f64>(), d.trim().parse::<f64>())
            && den > 0.0
        {
            return num * (4.0 / den);
        }
    }
    4.0
}

#[test]
fn test_spec_code_snippets_parse_cleanly() {
    ensure_flm_voice_cache_for_conformance_tests();
    let (spec_path, _grammar_path) = get_spec_and_grammar_paths();
    let content = fs::read_to_string(&spec_path)
        .unwrap_or_else(|e| panic!("Failed to read {spec_path:?}: {e}"));

    let blocks = extract_code_blocks(&content);

    assert!(
        !blocks.is_empty(),
        "Expected at least one Tona snippet in SPEC.md"
    );

    let mut tested_count = 0;
    for (start_line, snippet) in &blocks {
        assert_canonical_format("SPEC.md", *start_line, snippet);
        let res = compile(snippet);
        assert!(
            res.diagnostics.is_empty(),
            "SPEC.md snippet starting at line {start_line} emitted diagnostics:\n{snippet}\nDiagnostics: {:?}",
            res.diagnostics
        );

        let expectations = parse_block_expectations(snippet);
        let graph = res.graph.expect("clean compile must produce graph");

        if let Some(min_events) = expectations.min_events {
            assert!(
                graph.events.len() >= min_events,
                "SPEC.md snippet at line {start_line} expected >= {min_events} events, got {}",
                graph.events.len()
            );
        }

        if let Some(exp_bars) = expectations.expected_bars {
            let bpb = determine_beats_per_bar(snippet);
            let actual_bars = graph.loop_length_beats / bpb;
            assert!(
                (actual_bars - exp_bars).abs() < 1e-4,
                "SPEC.md snippet at line {start_line} expected {exp_bars} bars, got {actual_bars}"
            );
        }

        if expectations.audible {
            let sr = 48_000.0;
            let mut runtime = AudioRuntime::new(sr);
            runtime.load_graph(graph, false);
            let (left, right) = runtime.render_offline(4.0);
            let max_peak = left
                .iter()
                .zip(right.iter())
                .fold(0.0f32, |acc, (&l, &r)| acc.max(l.abs()).max(r.abs()));
            assert!(
                max_peak > 1e-4,
                "SPEC.md snippet at line {start_line} expected audible output, got max_peak = {max_peak}"
            );
        }

        tested_count += 1;
    }
    assert!(
        tested_count >= 20,
        "Expected >= 20 verified snippets in SPEC.md, verified: {tested_count}"
    );
}

#[test]
fn test_spec_section_17_complete_songs_compile_and_render_audible() {
    let (spec_path, _) = get_spec_and_grammar_paths();
    let content = fs::read_to_string(&spec_path).expect("read SPEC.md");
    let blocks = extract_code_blocks(&content);

    // Find the 3 examples from Part III:
    // Ex 1 (Night Drive): contains "Night Drive"
    // Ex 2 (Dust and Vinyl): contains "Dust and Vinyl"
    // Ex 3 (Pulse Field): contains "Pulse Field"
    let ex1 = blocks
        .iter()
        .find(|(_, code)| code.contains("Night Drive"))
        .expect("Example 1 in SPEC.md");
    let ex2 = blocks
        .iter()
        .find(|(_, code)| code.contains("Dust and Vinyl"))
        .expect("Example 2 in SPEC.md");
    let ex3 = blocks
        .iter()
        .find(|(_, code)| code.contains("Pulse Field"))
        .expect("Example 3 in SPEC.md");

    for (name, (start_line, code)) in [
        ("Example 1 (Night Drive)", ex1),
        ("Example 2 (Dust and Vinyl)", ex2),
        ("Example 3 (Pulse Field)", ex3),
    ] {
        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "{name} at line {start_line} emitted diagnostics (expected 0 errors and 0 warnings):\n{:?}",
            res.diagnostics
        );

        let graph = res.graph.expect("compiled graph");
        let song_bpm = graph.bpm;
        assert!(
            !graph.events.is_empty(),
            "{name} must produce scheduled events"
        );

        let sr = 48_000.0;
        let mut runtime = AudioRuntime::new(sr);
        runtime.load_graph(graph, false);
        // Render 8.0 seconds to cover intro and early grooves
        let (left, right) = runtime.render_offline(8.0);
        assert!(!left.is_empty(), "{name} rendered empty buffer");

        let max_peak = left
            .iter()
            .zip(right.iter())
            .fold(0.0f32, |acc, (&l, &r)| acc.max(l.abs()).max(r.abs()));
        println!("{name}: bpm = {song_bpm}, max linear peak = {max_peak}");

        let analyzer = AudioAnalyzer::new(sr);
        let report = analyzer.analyze(&left, &right, song_bpm);
        let peak_dbfs = report.peak_db_l.max(report.peak_db_r);
        println!(
            "{name}: integrated_lufs = {}, peak_dbfs = {}",
            report.integrated_lufs, peak_dbfs
        );

        assert!(
            max_peak > 1e-4,
            "{name} rendered silent audio: max_peak = {max_peak}"
        );
        assert!(
            report.integrated_lufs > -24.0 || max_peak > 0.05,
            "{name} LUFS too quiet: {} (max_peak: {})",
            report.integrated_lufs,
            max_peak
        );
        assert!(
            peak_dbfs.is_finite() && peak_dbfs <= 0.0,
            "{name} peak_dbfs clipped or non-finite: {peak_dbfs}"
        );
    }
}

#[test]
fn test_concise_tona_language_features_end_to_end() {
    // 1. Bare track [pattern], inline Euclidean [x(3, 8)], polyrhythmic [[x x, o o o]],
    //    inline parameter modulation (cutoff: 1000hz + Lfo(4hz) * 400hz),
    //    slash chords (Cmaj7/E), caret inversions (Dm9^1), and relative tempo tweaks.
    let script = r"
bpm: 120
bpm = bpm * 2
bpm = bpm / 2
bpm = bpm * 1.05
root: C3
scale: #minor

lead = Saw(cutoff: 1000hz + Lfo(4hz) * 400hz)
pad  = PolySynth(waveform: #pad)
kick = Drum(#kick)
perc = Drum(#perc)

kick [x(3, 8)]
perc [[x x, o o o]]
lead [C4:1bar _:2bars Eb4 G4]
pad  [Dm9^1  G7.inv(2)  Cmaj7/E  Am7].voice_lead()
";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compilation errors on concise features, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");
    assert!(
        (graph.bpm - 126.0).abs() < 0.01,
        "Expected 120 * 2 / 2 * 1.05 = 126.0 BPM, got {}",
        graph.bpm
    );
    // Verify inline modulation wired LFO to lead.cutoff with mod_amount 400.0
    assert!(
        graph.connections.iter().any(|c| {
            c.target_id == "lead"
                && c.is_modulation
                && c.target_param.as_deref() == Some("cutoff")
                && c.mod_amount == Some(400.0)
        }),
        "Expected inline LFO modulation connection on lead.cutoff, connections: {:?}",
        graph.connections
    );
    // Verify inline Euclidean [x(3, 8)] scheduled 3 hits per 8-step bar on kick
    let kick_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == "note_on")
        .collect();
    assert!(
        kick_events.len() >= 3,
        "Expected >= 3 Euclidean kick events, got {}",
        kick_events.len()
    );
    assert!((kick_events[0].time_in_beats - 0.0).abs() < 1e-4);
    assert!((kick_events[1].time_in_beats - 0.75).abs() < 1e-4);
    assert!((kick_events[2].time_in_beats - 1.50).abs() < 1e-4);

    // Verify polyrhythmic [[x x, o o o]] scheduled 2 + 3 = 5 hits on perc in step 0
    let perc_event_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "perc" && e.event_type == "note_on" && e.time_in_beats < 0.25)
        .count();
    assert_eq!(
        perc_event_count, 5,
        "Expected 5 polyrhythmic subdivision hits (2 + 3) in first step window"
    );
}

#[test]
fn test_ideal_human_centric_tona_concepts() {
    // Verifies:
    // 1. Zero-keyword bindings (`kick = Drum(#kick)`, `bass = Saw(...)`, `pad = PolySynth(...)`)
    // 2. Tag-first sections (`#intro 4bars { ... }`, `#drop 8bars { ... }`)
    // 3. Universal `track [steps]` across scale degrees (`bass [1 _ 1 b3  4 _ 5 b7]`) and Roman numerals (`pad [i:2bars iv:2bars]`)
    // 4. Unified `:dur` sigil on rests (`_:4`, `_:2`, `_:1bar`)
    let script = r"
bpm: 132
root: F#1
scale: #phrygian

kick = Drum(#kick).tape(0.25)
bass = Saw(cutoff: 450hz, res: 0.7)
pad  = PolySynth(waveform: #pad, cutoff: 1.8khz)

#intro 4bars {
    kick [x _ _ _] * 4
    bass [1 _ 1 b3  4 _:2 5 b7]
}

#drop 8bars {
    kick.four()
    bass [F#1:2 _:2 F#1 G1 _:1bar]
    pad  [i:2bars iv:2bars v:2bars i:2bars]
}
";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors on human-centric Tona, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");
    assert!(
        graph.nodes.contains_key("kick"),
        "Zero-keyword `kick = Drum(#kick)` must bind root generator as 'kick'"
    );
    assert!(
        graph.nodes.contains_key("bass"),
        "Zero-keyword `bass = Saw(...)` must bind root generator as 'bass'"
    );
    assert!(
        graph.nodes.contains_key("pad"),
        "Zero-keyword `pad = PolySynth(...)` must bind root generator as 'pad'"
    );
    assert_eq!(
        graph.sections.len(),
        2,
        "Expected 2 sections (#intro, #drop)"
    );
    assert!(graph.sections.contains_key("intro"));
    assert!(graph.sections.contains_key("drop"));

    // Verify bare scale degrees `bass [1 _ 1 b3 4 _:2 5 b7]` scheduled pitched notes on `bass`
    let bass_notes: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.event_type == "note_on" && e.time_in_beats < 4.0)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect();
    assert!(
        bass_notes.contains(&30.0) && bass_notes.contains(&33.0) && bass_notes.contains(&35.0),
        "Expected F#1 (30), A1 (33 = b3), and B1 (35 = 4) in bass scale-degree notes, got: {bass_notes:?}"
    );
}

#[test]
fn test_unified_bus_and_layer_constructors_and_fanout() {
    let script = r"
bpm: 128
root: F2
scale: #dorian

kick  = Drum(#kick).tape(0.25)
snare = Drum(#snare).reverb(0.20)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats).compress(ratio: 4.0, thresh: -16db).tape(0.18)

reese = Layer(Saw(cutoff: 620hz), Sine(cutoff: 120hz)).tape(0.22)

kick  [X _ _ _  _ _ x _  X _ _ _  _ _ o _]
snare [_ _ _ _  X _ _ o  _ _ _ _  X _ _ _]
hats  [x o x o  x o x o  x o x o  x o x o]
reese [F1 ~ ~ _  F1 ~ _ _  C2 ~ ~ ~  Eb2 ~ ~ ~]
";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors on Bus(...) and Layer(...), got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");
    assert!(
        graph.nodes.contains_key("drums"),
        "Bus(kick, snare, hats) must create 'drums' mixer node"
    );
    assert!(
        graph.nodes.contains_key("reese"),
        "Layer(Saw(...), Sine(...)) must create 'reese' mixer node"
    );
    // Verify that sequencing `reese [...]` fanned out note_on events to both child generators
    let reese_members = graph.nodes["reese"]
        .params
        .get("bus_members")
        .and_then(serde_json::Value::as_array)
        .expect("reese bus_members array");
    assert_eq!(
        reese_members.len(),
        2,
        "Expected 2 child generators in Layer"
    );
    for member in reese_members {
        let member_id = member.as_str().expect("member id string");
        let count = graph
            .events
            .iter()
            .filter(|e| e.target_id == member_id && e.event_type == "note_on")
            .count();
        // Top-level 1-bar pattern with 4 notes loops across the 4-bar song => 16 notes per layer member (SPEC §5.3).
        assert_eq!(
            count, 16,
            "Expected 16 fanned-out note_on events across 4 bars on Layer member {member_id}, got {count}"
        );
    }
}

#[test]
fn test_inline_fx_stage_addressing_multi_duck_section_inheritance_and_last_pickup() {
    let script = r"
bpm: 126
root: F2
scale: #dorian

kick  = Drum(#kick, decay: 220ms).tape(0.28)
snare = Drum(#snare).reverb(0.18)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats).tape(0.22).compress(ratio: 3.5, thresh: -14db)

bass  = Saw(cutoff: 420hz, res: 0.55).tape(0.25)
keys  = Saw(voices: 6).lpf(1.6khz, res: 0.25, type: #ladder).chorus(0.45hz).reverb(0.42)

#drop 4bars {
    // Inline FX stage addressing and chain-aware parameter mutation
    kick.decay = 120ms
    drums.compress.thresh = -18db

    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats  [x o x o  x o x o  x o x o  x o x o]
    bass  [F1 _ F1 C2  Eb2 _ C2 _] * 2
    keys  [Fm9:1bar  Bb7:1bar  Eb6:1bar  Abmaj7:1bar]

    // Multi-target sidechain ducking with named amount
    kick.duck(bass, keys, amount: 0.85, release: 80ms)

    // Both shorthand and explicit stage addressing target the LadderFilter stage
    keys.cutoff 1.2khz -> 3.2khz over 4bars
    keys.lpf.res 0.25 -> 0.65 over 4bars

    // End-relative turnaround sub-block
    last(1bar) {
        snare.roll(16).vel(0.3 -> 1.0)
    }
}

#drop_b 4bars < #drop {
    hats [_ _ _ _]
}
";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compilation errors, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");

    verify_inline_fx_stage_addressing(&graph);
    verify_ducking_turnaround_and_inheritance(&graph);

    // 7. Verify unassigned named parameter filtering in autocomplete
    let comp_items = tonalang::completion::get_completions_at("lead = Saw(cutoff: 800hz, )", 1, 26);
    assert!(
        !comp_items.iter().any(|c| c.label == "cutoff:"),
        "Already-supplied `cutoff:` parameter should be filtered out of call completions"
    );
    assert!(
        comp_items.iter().any(|c| c.label == "res:"),
        "Unassigned `res:` parameter should still be suggested"
    );
}

fn verify_inline_fx_stage_addressing(graph: &tonalang::types::CompiledGraph) {
    // 1. Verify `kick.decay = 120.ms` updated the root DrumMachine node ("kick"), not the TapeEffect tail
    let kick_decay = graph.nodes["kick"]
        .params
        .get("decay")
        .and_then(serde_json::Value::as_f64);
    assert_eq!(
        kick_decay,
        Some(0.12),
        "Expected kick.decay = 120.ms (0.12s) on root DrumMachine node, got {kick_decay:?}"
    );

    // 2. Verify `drums.compress.thresh = -18.db` updated the Compressor stage node in drums'
    // chain (the ducking compressors created by `kick.duck(...)` are other Compressor nodes).
    let comp_node =
        chain_stage_of(graph, "drums", "Compressor").expect("Compressor stage node in drums chain");
    assert_eq!(
        comp_node
            .params
            .get("thresh")
            .or_else(|| comp_node.params.get("threshold"))
            .and_then(serde_json::Value::as_f64),
        Some(-18.0),
        "Expected drums.compress.thresh = -18db to set thresh = -18.0 on Compressor stage"
    );

    // 3. Verify `keys.cutoff` and `keys.ladder.res` both automated the LadderFilter stage node
    let ladder_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "LadderFilter")
        .expect("LadderFilter stage node in keys chain");
    let ladder_cutoff_auto = graph.events.iter().any(|e| {
        (e.target_id == ladder_node.id || e.target_id == "keys")
            && e.event_type == "automate"
            && e.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("cutoff")
    });
    let ladder_res_auto = graph.events.iter().any(|e| {
        e.target_id == ladder_node.id
            && e.event_type == "automate"
            && e.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("resonance")
    });
    assert!(
        ladder_cutoff_auto && ladder_res_auto,
        "Expected both keys.cutoff and keys.ladder.res to automate cutoff and resonance for keys"
    );
}

/// Upper bound on audio hops walked downstream from a track to find one of its chain stages.
const MAX_CHAIN_HOPS: usize = 16;
/// `amount: 0.85` duck compressor ratio: `2 + 8 * amount`.
const DUCK_RATIO_AT_AMOUNT: f64 = 8.8;
/// `amount: 0.85` duck compressor threshold: `-8 dB - 20 dB * amount`.
const DUCK_THRESH_DB_AT_AMOUNT: f64 = -25.0;
/// `release: 80.ms` in seconds.
const DUCK_RELEASE_S: f64 = 0.08;

/// The nearest `module_type` node downstream of `track_id`, searching every audio branch
/// breadth-first (a chain can fan out into sends and parallel inserts).
fn chain_stage_of<'g>(
    graph: &'g tonalang::types::CompiledGraph,
    track_id: &str,
    module_type: &str,
) -> Option<&'g tonalang::types::AudioNodeConfig> {
    let mut visited = std::collections::HashSet::from([track_id.to_string()]);
    let mut frontier = vec![track_id.to_string()];
    for _ in 0..MAX_CHAIN_HOPS {
        let mut next_frontier = Vec::new();
        for current in &frontier {
            for connection in graph
                .connections
                .iter()
                .filter(|c| c.source_id == *current && !c.is_modulation)
            {
                if !visited.insert(connection.target_id.clone()) {
                    continue;
                }
                if let Some(node) = graph.nodes.get(&connection.target_id)
                    && node.module_type == module_type
                {
                    return Some(node);
                }
                next_frontier.push(connection.target_id.clone());
            }
        }
        if next_frontier.is_empty() {
            return None;
        }
        frontier = next_frontier;
    }
    None
}

fn verify_ducking_turnaround_and_inheritance(graph: &tonalang::types::CompiledGraph) {
    // 4. Verify `kick.duck(bass, keys, amount: 0.85, release: 80.ms)` keyed a sidechain
    // compressor onto each target, shaped by amount 0.85 (not 0.0) and release 80 ms.
    for target in ["bass", "keys"] {
        let duck = chain_stage_of(graph, target, "Compressor")
            .unwrap_or_else(|| panic!("sidechain duck compressor in `{target}` chain"));
        let param = |name: &str| duck.params.get(name).and_then(serde_json::Value::as_f64);
        assert_eq!(
            param("ratio"),
            Some(DUCK_RATIO_AT_AMOUNT),
            "duck ratio on `{target}`: {:?}",
            duck.params
        );
        assert_eq!(
            param("thresh"),
            Some(DUCK_THRESH_DB_AT_AMOUNT),
            "duck threshold on `{target}`: {:?}",
            duck.params
        );
        assert_eq!(
            param("release"),
            Some(DUCK_RELEASE_S),
            "duck release on `{target}`: {:?}",
            duck.params
        );
    }

    let has_note_in = |target: &str, start: f64, end: f64| {
        graph.events.iter().any(|e| {
            e.target_id == target
                && e.event_type == "note_on"
                && e.time_in_beats >= start
                && e.time_in_beats < end
        })
    };
    assert!(
        has_note_in("snare", 12.0, 16.0),
        "Expected last(1.bar) inside 4-bar #drop to schedule snare roll in beats 12..16"
    );
    assert!(
        has_note_in("kick", 16.0, 32.0),
        "Expected #drop_b < #drop to inherit kick events"
    );
    assert!(
        has_note_in("hats", 0.0, 16.0),
        "Expected hats in #drop (beats 0..16) to remain intact"
    );
    assert!(
        !has_note_in("hats", 16.0, 32.0),
        "Expected hats.mute() in #drop_b (beats 16..32) to mute hats in #drop_b"
    );
}

#[test]
fn test_stage_indexing_and_path_targeted_lfo_modulation() {
    let script = "bpm: 126\nroot: C3\nscale: #minor\nkeys = Saw(voices: 6).eq(low: -2db).eq(high: 1db).lpf(1.4khz, res: 0.25, type: #ladder).reverb(0.35)\nlfo1 = Lfo(rate: 0.5hz)\nlfo1 * 600hz -> keys.cutoff\nlfo2 = Lfo(2hz)\nlfo2 * 0.3 -> keys.lpf.res\n#main 4bars {\n    keys.eq#1.low = -5db\n    keys.eq#2.high = 4db\n    keys [Cm9:1bar  Fm9:1bar  Abmaj7:1bar  G7:1bar]\n}\n";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors on stage indexing & path-targeted LFO, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");

    // Verify eq#1 and eq#2 updated distinct Eq nodes
    let mut eq_nodes: Vec<_> = graph
        .nodes
        .values()
        .filter(|n| n.module_type == "Eq")
        .collect();
    eq_nodes.sort_by_key(|n| n.id.clone());
    assert_eq!(eq_nodes.len(), 2, "Expected 2 Eq stage nodes in keys chain");
    assert_eq!(
        eq_nodes[0]
            .params
            .get("low_gain")
            .or_else(|| eq_nodes[0].params.get("low"))
            .and_then(serde_json::Value::as_f64),
        Some(-5.0),
        "Expected keys.eq#1.low = -5db on first Eq stage"
    );
    assert_eq!(
        eq_nodes[1]
            .params
            .get("high_gain")
            .or_else(|| eq_nodes[1].params.get("high"))
            .and_then(serde_json::Value::as_f64),
        Some(4.0),
        "Expected keys.eq#2.high = 4db on second Eq stage"
    );

    // Verify lfo1 -> keys.cutoff and lfo2 -> keys.lpf.res both wired modulation to the LadderFilter stage
    let ladder_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "LadderFilter")
        .expect("LadderFilter node");
    let has_lfo = |param: &str, amount: f64| {
        graph.connections.iter().any(|c| {
            (c.target_id == ladder_node.id || c.target_id == "keys")
                && c.is_modulation
                && (c.target_param.as_deref() == Some(param)
                    || (param == "resonance" && c.target_param.as_deref() == Some("res")))
                && c.mod_amount == Some(amount)
        })
    };
    assert!(
        has_lfo("cutoff", 600.0) && has_lfo("resonance", 0.3),
        "Expected both keys.cutoff and keys.lpf.res LFO cables to modulate cutoff and resonance, connections: {:?}",
        graph.connections
    );
}

#[test]
fn test_ml55_canonical_midnight_signal_and_zero_next_tona_fences() {
    ensure_flm_voice_cache_for_conformance_tests();
    let (spec_path, grammar_path) = get_spec_and_grammar_paths();
    let spec_content = fs::read_to_string(&spec_path).expect("read SPEC.md");
    let grammar_content = fs::read_to_string(&grammar_path).expect("read GRAMMAR.md");

    assert!(
        !spec_content.contains("next-tona"),
        "SPEC.md must contain 0 `next-tona` fences after ML.55"
    );
    assert!(
        !grammar_content.contains("next-tona"),
        "GRAMMAR.md must contain 0 `next-tona` fences after ML.55"
    );
    assert!(
        !spec_content.contains("Appendix D"),
        "SPEC.md Appendix D must be resolved and removed after ML.55"
    );

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let midnight_path = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("examples/midnight_signal_vocal_anthem.tona");
    let midnight_source = fs::read_to_string(&midnight_path)
        .expect("read examples/midnight_signal_vocal_anthem.tona");

    for required_token in [
        "harmony [i:1bar bVI:1bar bIII:1bar bVII:1bar]",
        "| ",
        ".follow(harmony,",
        ".arp(\n        harmony,\n        1/16,\n        mode: #up,\n        octaves: 2,\n    )",
        "choir_vox harmony",
        "Sample(\n    resample(\n        choir_vox,\n        dur: 2bars,\n        slices: 8,\n        chord: Fm,\n    ),",
        "Voice(\n    voice: #nova,\n    model: #flm,",
        "Walk-ing through the rain",
        "Hold the mid-night light",
    ] {
        assert!(
            midnight_source.contains(required_token),
            "examples/midnight_signal_vocal_anthem.tona must contain canonical token `{required_token}`"
        );
    }

    let compiled = compile(&midnight_source);
    assert!(
        compiled.diagnostics.is_empty(),
        "examples/midnight_signal_vocal_anthem.tona must compile with 0 diagnostics, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled
        .graph
        .expect("midnight_signal_vocal_anthem.tona must produce a CompiledGraph");
    assert!(
        !graph.nodes.contains_key("harmony"),
        "Non-sounding `harmony` timeline must not create a graph node"
    );

    let parts = tonalang::analysis::listening::notes::extract_parts(&graph);
    let total_bars =
        (graph.loop_length_beats / tonalang::stem_export::BEATS_PER_BAR).round() as usize;
    let mix = tonalang::analysis::listening::meter::silent_track(0, total_bars.max(1));
    let rests = vec![None; parts.len()];
    let report = tonalang::analysis::listening::report::build_listening_report(
        &tonalang::analysis::listening::ListeningInputs {
            graph: &graph,
            parts: &parts,
            mix: &mix,
            rests: &rests,
            solos: &[],
        },
    );
    assert_eq!(
        report.sections.len(),
        7,
        "Expected 7 sections in midnight_signal_vocal_anthem.tona"
    );
    for section in &report.sections {
        let key_name = section.key.as_ref().map_or("", |k| k.name.as_str());
        if matches!(section.span.name.as_str(), "outro" | "breakdown") {
            // In `#outro`, `sub_deg.vel(0.76)` attenuates the F-minor sub-bass under pure
            // `i - bVI - bIII - bVII` harmony, so Krumhansl-Kessler may pick F minor or its
            // diatonically identical relative major Ab (`G# major`, 0% out-of-key).
            assert!(
                matches!(key_name, "F minor" | "G# major"),
                "Section 'outro' must resolve to F minor or relative Ab/G# major, got {:?}",
                section.key
            );
            let out_of_key = section.key.as_ref().map_or(1.0, |k| k.out_of_key_share);
            assert!(
                out_of_key <= 1.0e-6,
                "Section 'outro' must stay 100% diatonic to F minor, got out_of_key={out_of_key}"
            );
        } else {
            assert_eq!(
                key_name, "F minor",
                "Section '{}' must resolve to key 'F minor', got {:?}",
                section.span.name, section.key
            );
        }
    }
    let harmony_warnings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                tonalang::analysis::listening::findings::FindingKind::HarmonicRhythmMismatch
                    | tonalang::analysis::listening::findings::FindingKind::HarmonicClash
            )
        })
        .collect();
    assert!(
        harmony_warnings.is_empty(),
        "Expected 0 harmonic rhythm mismatch or clash findings on midnight_signal_vocal_anthem.tona, got: {harmony_warnings:?}"
    );
}

#[test]
fn test_spectral_demask_rejects_dead_kwargs_and_accepts_amount() {
    for dead_kwarg in ["crossover: 115hz", "speed: 0.88"] {
        let bad = format!(
            "bpm: 128\nkick = Drum(#kick)\nbass = Saw()\ndemask = SpectralDemask({dead_kwarg})\nkick -> demask.sidechain\nkick -> out\nbass -> demask -> out\n#a 1bar {{\n    kick [X _ _ _]\n    bass [C2 _ _ _]\n}}\n"
        );
        let res = compile(&bad);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
            "Expected SpectralDemask({dead_kwarg}) to emit SEVERITY_ERROR, got {:?}",
            res.diagnostics
        );
    }

    let good = "bpm: 128\nkick = Drum(#kick)\nbass = Saw()\ndemask = SpectralDemask(amount: 0.65)\nkick -> demask.sidechain\nkick -> out\nbass -> demask -> out\n#a 1bar {\n    kick [X _ _ _]\n    bass [C2 _ _ _]\n}\n";
    let ok_res = compile(good);
    assert!(
        ok_res.diagnostics.is_empty(),
        "Expected SpectralDemask(amount: 0.65) to compile with 0 diagnostics, got {:?}",
        ok_res.diagnostics
    );
}
