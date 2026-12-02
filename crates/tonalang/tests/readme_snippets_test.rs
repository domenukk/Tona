//! Verifies every code snippet in root `README.md`:
//! - zero inline `\n`-escaped single-line strings inside fenced blocks across READMEs;
//! - every `tona` block compiles cleanly and renders audible, finite stereo audio;
//! - both `rust` embedding blocks match verbatim and produce audible, finite audio;
//! - `.tona` examples referenced in `bash` blocks render audible audio and pass `tona-fmt`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use audio_engine::prelude::*;
use tonalang::prelude::*;

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const MIN_AUDIBLE_PEAK: f32 = 0.02;
const MIN_AUDIBLE_RMS: f32 = 0.005;
const EXPECTED_TONA_BLOCKS: usize = 2;
const EXPECTED_RUST_BLOCKS: usize = 2;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

struct FencedBlock {
    lang: String,
    start_line: usize,
    body: String,
}

fn extract_fenced_blocks(markdown: &str) -> Vec<FencedBlock> {
    let mut blocks = Vec::new();
    let mut open: Option<(String, usize, Vec<&str>)> = None;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if let Some((lang, start_line, lines)) = open.take() {
                blocks.push(FencedBlock {
                    lang,
                    start_line,
                    body: lines.join("\n"),
                });
            } else {
                open = Some((rest.trim().to_owned(), idx + 1, Vec::new()));
            }
        } else if let Some((_, _, ref mut lines)) = open {
            lines.push(line);
        }
    }
    assert!(open.is_none(), "unclosed fenced code block in Markdown");
    blocks
}

fn peak_and_rms(samples: &[f32]) -> (f32, f32) {
    assert!(!samples.is_empty(), "audio slice must not be empty");
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    for &s in samples {
        assert!(s.is_finite(), "non-finite audio sample detected: {s}");
        peak = peak.max(s.abs());
        sum_sq += f64::from(s) * f64::from(s);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    (peak, rms)
}

fn assert_audible(label: &str, samples: &[f32], min_peak: f32, min_rms: f32) -> (f32, f32) {
    let (peak, rms) = peak_and_rms(samples);
    let peak_db = if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        f32::NEG_INFINITY
    };
    let rms_db = if rms > 0.0 {
        20.0 * rms.log10()
    } else {
        f32::NEG_INFINITY
    };
    eprintln!(
        "[readme-audio] {label}: samples={} peak={peak:.4} ({peak_db:.1} dBFS) rms={rms:.4} ({rms_db:.1} dBFS)",
        samples.len()
    );
    assert!(
        peak >= min_peak && rms >= min_rms,
        "{label} is not audible (peak={peak:.6} < {min_peak} or rms={rms:.6} < {min_rms})"
    );
    (peak, rms)
}

#[test]
fn readmes_use_multiline_strings_not_escaped_newline_literals() {
    let root = workspace_root();
    let mut readmes = vec![root.join("README.md")];
    for entry in fs::read_dir(root.join("crates")).expect("read crates dir") {
        let entry = entry.expect("read crates dir entry");
        let candidate = entry.path().join("README.md");
        if candidate.is_file() {
            readmes.push(candidate);
        }
    }
    for path in readmes {
        let text = fs::read_to_string(&path).expect("read README.md");
        for block in extract_fenced_blocks(&text) {
            assert!(
                !block.body.contains(r"\n"),
                "{}:{} [{}] contains inline escaped `\\n` literal; use a multiline string:\n{}",
                path.display(),
                block.start_line,
                block.lang,
                block.body
            );
        }
    }
}

#[test]
fn root_readme_tona_blocks_compile_and_render_audible_audio() {
    let readme = fs::read_to_string(workspace_root().join("README.md")).expect("read README.md");
    let tona_blocks: Vec<FencedBlock> = extract_fenced_blocks(&readme)
        .into_iter()
        .filter(|b| b.lang == "tona")
        .collect();
    assert_eq!(tona_blocks.len(), EXPECTED_TONA_BLOCKS);

    for (idx, block) in tona_blocks.iter().enumerate() {
        let audio = render_script(&block.body, SAMPLE_RATE_HZ, None)
            .unwrap_or_else(|err| panic!("README tona block #{idx} failed to render: {err}"));
        assert!(
            audio.warnings.is_empty(),
            "README tona block #{idx} emitted warnings: {:?}",
            audio.warnings
        );
        assert_eq!(audio.channels, 2);
        assert!(
            audio.frames() >= SAMPLE_RATE_HZ as usize * 4,
            "README tona block #{idx} rendered unexpectedly short audio ({} frames)",
            audio.frames()
        );
        let left: Vec<f32> = audio.samples.iter().copied().step_by(2).collect();
        let right: Vec<f32> = audio.samples.iter().copied().skip(1).step_by(2).collect();
        let mid = left.len() / 2;
        assert_audible(
            &format!("tona#{idx} left(first_half)"),
            &left[..mid],
            MIN_AUDIBLE_PEAK,
            MIN_AUDIBLE_RMS,
        );
        assert_audible(
            &format!("tona#{idx} left(second_half)"),
            &left[mid..],
            MIN_AUDIBLE_PEAK,
            MIN_AUDIBLE_RMS,
        );
        assert_audible(
            &format!("tona#{idx} right(full)"),
            &right,
            MIN_AUDIBLE_PEAK,
            MIN_AUDIBLE_RMS,
        );
    }
}

#[test]
fn root_readme_rust_embedding_blocks_match_verbatim_and_produce_audible_audio() {
    let readme = fs::read_to_string(workspace_root().join("README.md")).expect("read README.md");
    let rust_blocks: Vec<FencedBlock> = extract_fenced_blocks(&readme)
        .into_iter()
        .filter(|b| b.lang == "rust")
        .collect();
    assert_eq!(rust_blocks.len(), EXPECTED_RUST_BLOCKS);

    let expected_tonband_block = r#"use tonband::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = EmbeddedModularGraph::new(48_000.0);
    graph.chain(&[
        (1, "PolySynth"),
        (2, "LadderFilter"),
        (3, "Reverb"),
        (4, "MasterBus"),
    ])?;

    if let Some(cutoff) = graph.param_index(2, "cutoff") {
        graph.set_node_parameter_fast(2, cutoff, 2_200.0);
    }
    graph.note_on(1, 0, 60, 0.85, 0);

    let mut callback = [0.0_f32; 512]; // 256 stereo frames, 0 heap allocations
    graph.render_interleaved_into(&mut callback);
    Ok(())
}"#;
    assert_eq!(
        rust_blocks[0].body.trim(),
        expected_tonband_block,
        "tonband README Rust snippet drifted from test"
    );

    let mut graph = EmbeddedModularGraph::new(48_000.0);
    graph
        .chain(&[
            (1, "PolySynth"),
            (2, "LadderFilter"),
            (3, "Reverb"),
            (4, "MasterBus"),
        ])
        .expect("chain graph");
    if let Some(cutoff) = graph.param_index(2, "cutoff") {
        graph.set_node_parameter_fast(2, cutoff, 2_200.0);
    }
    graph.note_on(1, 0, 60, 0.85, 0);
    let mut callback = [0.0_f32; 512];
    graph.render_interleaved_into(&mut callback);
    let (first_peak, first_rms) = peak_and_rms(&callback);
    eprintln!(
        "[readme-audio] rust#0 EmbeddedModularGraph first-256-frame callback: peak={first_peak:.6} rms={first_rms:.6}"
    );
    let mut sustained = Vec::with_capacity(512 * 16);
    sustained.extend_from_slice(&callback);
    for _ in 1..16 {
        graph.render_interleaved_into(&mut callback);
        sustained.extend_from_slice(&callback);
    }
    assert_audible(
        "rust#0 EmbeddedModularGraph (16x256 frames)",
        &sustained,
        MIN_AUDIBLE_PEAK,
        MIN_AUDIBLE_RMS,
    );

    let expected_tonalang_block = r##"use tonalang::prelude::*;

fn main() -> Result<(), ScriptError> {
    let script = r#"
bpm: 124
lead = PolySynth(waveform: #saw)
#loop 2bars {
    lead [C4 Eb4 G4 Bb4]
}
song {
    #loop
}
"#;

    let audio = render_script(script, 48_000.0, None)?;
    let _wav = audio.to_wav16_bytes()?;

    let mut runtime = AudioRuntime::from_script(script, 48_000.0)?;
    runtime.update_parameter_live("lead", "cutoff", 2_800.0);
    let mut callback = [0.0_f32; 512];
    runtime.render_interleaved_into(&mut callback);
    runtime.hot_reload_script(script)?;
    Ok(())
}"##;
    assert_eq!(
        rust_blocks[1].body.trim(),
        expected_tonalang_block,
        "tonalang README Rust snippet drifted from test"
    );

    let script = r#"
bpm: 124
lead = PolySynth(waveform: #saw)
#loop 2bars {
    lead [C4 Eb4 G4 Bb4]
}
song {
    #loop
}
"#;
    let audio = render_script(script, 48_000.0, None).expect("render README script");
    assert_eq!(audio.channels, 2);
    let left: Vec<f32> = audio.samples.iter().copied().step_by(2).collect();
    let right: Vec<f32> = audio.samples.iter().copied().skip(1).step_by(2).collect();
    assert_audible(
        "rust#1 render_script left",
        &left,
        MIN_AUDIBLE_PEAK,
        MIN_AUDIBLE_RMS,
    );
    assert_audible(
        "rust#1 render_script right",
        &right,
        MIN_AUDIBLE_PEAK,
        MIN_AUDIBLE_RMS,
    );
    let wav = audio.to_wav16_bytes().expect("encode wav16");
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert!(
        wav[44..].iter().any(|&b| b != 0),
        "WAV PCM payload is all zeros"
    );

    let mut runtime = AudioRuntime::from_script(script, 48_000.0).expect("runtime from script");
    runtime.update_parameter_live("lead", "cutoff", 2_800.0);
    let mut rt_cb = [0.0_f32; 512];
    runtime.render_interleaved_into(&mut rt_cb);
    let (rt_first_peak, rt_first_rms) = peak_and_rms(&rt_cb);
    eprintln!(
        "[readme-audio] rust#1 AudioRuntime first-256-frame callback: peak={rt_first_peak:.6} rms={rt_first_rms:.6}"
    );
    let mut rt_sustained = Vec::with_capacity(512 * 16);
    rt_sustained.extend_from_slice(&rt_cb);
    for _ in 1..16 {
        runtime.render_interleaved_into(&mut rt_cb);
        rt_sustained.extend_from_slice(&rt_cb);
    }
    assert_audible(
        "rust#1 AudioRuntime (16x256 frames)",
        &rt_sustained,
        MIN_AUDIBLE_PEAK,
        MIN_AUDIBLE_RMS,
    );
    runtime.hot_reload_script(script).expect("hot reload");
}

#[test]
fn root_readme_bash_referenced_examples_render_audible_audio_and_format_cleanly() {
    let root = workspace_root();
    for rel in [
        "examples/deep_house_sunset.tona",
        "examples/visuals/18_user_codable_tona_shader.tona",
    ] {
        let src = fs::read_to_string(root.join(rel)).expect("read README referenced example");
        let audio = render_script(&src, SAMPLE_RATE_HZ, Some(4.0))
            .unwrap_or_else(|err| panic!("failed rendering {rel}: {err}"));
        assert_audible(rel, &audio.samples, MIN_AUDIBLE_PEAK, MIN_AUDIBLE_RMS);
    }

    let fmt_bin = env!("CARGO_BIN_EXE_tona-fmt");
    let out = Command::new(fmt_bin)
        .arg(root.join("examples/deep_house_sunset.tona"))
        .output()
        .expect("run tona-fmt on README example");
    assert!(
        out.status.success(),
        "tona-fmt failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty(), "tona-fmt produced empty stdout");
}
