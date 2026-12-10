//! Generator and validator for `Tona` reference documentation catalogs.
//!
//! Generates and verifies:
//! - `docs/reference/modules.md` (DSP module constructors, aliases, parameters, defaults, and units)
//! - `docs/reference/diagnostics.md` (compiler `DiagnosticCode` variants, trigger examples, and remediations)
//! - `docs/reference/shader_builtins.md` (WGSL shader builtins, bindings, stem properties, and theme tags)
//! - `docs/reference/undocumented_names.md` (triaged catalog of the 199 AST/evaluator symbols)
//!
//! Usage:
//!   `cargo run -p tonalang --bin gen_reference_docs` (writes files)
//!   `cargo run -p tonalang --bin gen_reference_docs -- --check` (validates freshness)
//!   `cargo run -p tonalang --bin gen_reference_docs -- --help` (prints usage, writes nothing)

use std::{
    collections::BTreeMap,
    fmt::{self, Write},
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use audio_engine::modules::ModuleRegistry;
use tonalang::{
    DiagnosticCode, MixLintCode,
    audio_engine_bridge::module_registry,
    lens::{ModuleCatalogEntry, get_module_library_catalog},
    visual_vocabulary::VisualTheme,
};

const FLAG_CHECK: &str = "--check";
const FLAG_HELP_SHORT: &str = "-h";
const FLAG_HELP_LONG: &str = "--help";
const CRLF: &str = "\r\n";
const LF: &str = "\n";
const EXIT_CODE_USAGE_ERROR: u8 = 2;
const HELP_TEXT: &str = "gen_reference_docs - Tona reference documentation generator

USAGE:
    gen_reference_docs [OPTIONS]

With no options, regenerates docs/reference/*.md in place (files whose content is already
current are left untouched, and rewritten files keep their existing line endings).

OPTIONS:
    --check       Verify the files on disk are current without writing (exit 1 when stale)
    -h, --help    Print this help message and exit

EXIT CODES:
    0             Files written, or already current with --check
    1             Generation failed, or files are stale with --check
    2             Command-line usage error";

struct DocFile {
    relative_path: &'static str,
    content: String,
}

/// What a `gen_reference_docs` run does to the files on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunMode {
    /// Regenerate the reference docs on disk.
    Write,
    /// Verify the reference docs on disk are current.
    Check,
}

/// A parsed `gen_reference_docs` command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliRequest {
    /// Print usage and exit without touching the filesystem.
    Help,
    /// Generate the docs and write or check them.
    Run(RunMode),
}

/// Parses command-line arguments (excluding the program name).
///
/// Unknown arguments are an error so that a mistyped flag can never fall through to `Write`.
fn parse_cli_request<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<CliRequest, String> {
    let mut mode = RunMode::Write;
    for arg in args {
        match arg {
            FLAG_HELP_SHORT | FLAG_HELP_LONG => return Ok(CliRequest::Help),
            FLAG_CHECK => mode = RunMode::Check,
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(CliRequest::Run(mode))
}

/// Returns `true` when `on_disk` and `generated` are identical apart from `CRLF` vs `LF`.
fn is_same_ignoring_line_endings(on_disk: &str, generated: &str) -> bool {
    on_disk.replace(CRLF, LF) == generated.replace(CRLF, LF)
}

fn find_repo_root() -> Result<PathBuf, String> {
    match std::env::current_dir() {
        Ok(cwd) if cwd.join("docs").is_dir() && cwd.join("Cargo.toml").is_file() => {
            return Ok(cwd);
        }
        Ok(_) => {}
        Err(err) => {
            eprintln!(
                "[gen_reference_docs] Note: current_dir unavailable ({err}); scanning CARGO_MANIFEST_DIR ancestors"
            );
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("docs").is_dir() && ancestor.join("Cargo.toml").is_file() {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Could not locate repository root containing docs/ and Cargo.toml".to_string())
}

fn format_param_summary(
    entry: &ModuleCatalogEntry,
    reg: &ModuleRegistry,
) -> Result<String, fmt::Error> {
    if entry.parameters.is_empty() {
        return Ok("*(none)*".to_string());
    }
    let param_aliases = reg.get_parameter_aliases(&entry.canonical_name);
    let mut parts = Vec::new();
    for p in &entry.parameters {
        let mut s = String::new();
        write!(s, "`{}` (def: {}", p.name, p.default_value)?;
        if !p.unit.is_empty() {
            s.push(' ');
            s.push_str(&p.unit);
        }
        if p.min_value != 0.0 || p.max_value != 1.0 {
            write!(s, ", {}..{}", p.min_value, p.max_value)?;
        }
        for &(alias, target) in param_aliases {
            if target == p.name {
                write!(s, ", alias: `{alias}`")?;
                break;
            }
        }
        match (entry.canonical_name.as_str(), p.name.as_str()) {
            ("Formant", "vowel") => {
                write!(s, ", symbols: `#a`|`#aah`, `#e`, `#i`, `#o`, `#u`|`#ooh`")?;
            }
            ("Compressor", "detection_mode") => {
                write!(s, ", symbols: `#peak`, `#rms`")?;
            }
            ("Noise", "color") => {
                write!(
                    s,
                    ", symbols: `#brown`, `#pink`, `#white`, `#blue`, `#violet`, `#crackle`"
                )?;
            }
            _ => {}
        }
        s.push(')');
        parts.push(s);
    }
    Ok(parts.join("; "))
}

/// The module's positional argument order (SPEC §8.2), straight from the registry.
fn format_positional_order(canonical_name: &str, reg: &ModuleRegistry) -> String {
    let order = reg.get_positional_parameters(canonical_name);
    if order.is_empty() {
        return "—".to_string();
    }
    order
        .iter()
        .map(|param| format!("`{param}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn clean_description(desc: &str) -> String {
    let mut lines = Vec::new();
    for line in desc.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with("```") || trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed);
        if lines.len() >= 2 {
            break;
        }
    }
    let summary = if lines.is_empty() {
        desc.trim().replace('\n', " ")
    } else {
        lines.join(" ")
    };
    summary.replace('|', "\\|")
}

fn append_category_section(
    out: &mut String,
    cat_title: &str,
    modules: &[&ModuleCatalogEntry],
    reg: &ModuleRegistry,
) -> fmt::Result {
    writeln!(out, "## {cat_title} ({})\n", modules.len())?;
    writeln!(
        out,
        "| Module | Aliases | Positional order | Parameters (Default, Unit, Range, Aliases) | Description |"
    )?;
    writeln!(out, "|:---|:---|:---|:---|:---|")?;
    for m in modules {
        let aliases_str = if m.aliases.is_empty() {
            "—".to_string()
        } else {
            m.aliases
                .iter()
                .take(6)
                .map(|a| format!("`{a}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let positional_str = format_positional_order(&m.canonical_name, reg);
        let param_str = format_param_summary(m, reg)?;
        let desc_str = clean_description(&m.description);
        writeln!(
            out,
            "| **`{}`** | {} | {} | {} | {} |",
            m.canonical_name, aliases_str, positional_str, param_str, desc_str
        )?;
    }
    writeln!(out)?;
    Ok(())
}

fn append_methods_section(out: &mut String) {
    out.push_str(
        r"## Universal Module & Voice Methods

Every instrument or modular voice declared in Tona supports canonical pattern, ornament, routing, and chain methods (SPEC §§5–14):

### Ornaments, Harmony & Fills
- `track [steps]`: Canonical step pattern dispatch for drum hits (`X x o _`), notes (`C3`), chords (`Fm9`), scale degrees (`1 b3 5`), and slices (`0..N`).
- `.arp(pattern, rate, mode:, octaves:)`: Arpeggiator scheduler (`#up`, `#down`, `#updown`, `#random`, `#converge`, `#diverge`).
- `.strum(notes, spread:)`: Strummed chord articulation across voices.
- `.grace(from, to, dur:)` / `.trill(a, b, rate:, dur:)`: Leading grace-note and trill ornaments.
- `.roll(subdiv, dur:)` / `.stutter(rate, dur:)` / `.tape_stop(dur:)`: Fill and live performance articulations.
- `.follow(harmony, pattern)`: Follows the active `harmony [...]` chord timeline.
- `.four()` / `.backbeat()` / `.eighths()` / `.offbeat()`: Canonical library drum patterns.

### Pattern Transforms & Feel
- `.fast(n)` / `.slow(n)` / `.reverse()` / `.rotate(n)` / `.palindrome()` / `.invert()`: Time-scale and order transforms.
- `.every(n, replacement)` / `.mask(bits)` / `.filter(pred)` / `.interleave(other)`: Structural pattern combinators.
- `.quantize(#scale)` / `.voice_lead()`: Pitch quantization and minimal-motion chord voice leading.
- `.vel(scale_or_ramp)` / `.dynamics(min, max)` / `.accent(every:, boost:)` / `.gate(fraction_or_list)`: Velocity and gate shaping.
- `.swing(amount)` / `.nudge(offset)` / `.humanize(timing:, vel:)`: Micro-timing and groove feel.
- `.drunk(step:)` / `.mutate(prob:)` / `.map_velocity(fn)`: Generative pattern transforms.

### Routing & Ducking
- `.duck(targets..., amount:, release:)`: Sidechain compression keyed by the source track.
- `.env(attack:, release:)`: Envelope follower signal source for modulation cables (`kick.env(release: 90ms) * -1.8khz -> bass.cutoff`).
- `.gain(db)` / `.width(amount)` / `.mono_maker(freq)`: Inline utility gain and stereo imaging stages.

### Chain Devices
Every effect module is also a chain device, written in snake_case: `Reverb` is `.reverb(...)`,
`LadderFilter` is `.ladder_filter(...)`. Its aliases work the same way (`.lpf(...)`).
Positional arguments bind in the module's **Positional order** above; the rest are named
(SPEC §8.2): `.reverb(0.3, decay: 2.5)` sets `mix` to 0.3.

### Sampler Methods
- `.slice(n)` / `.slice(#transients)` / `.slice([times])`: Divides a `Sample(...)` buffer into equal, transient-detected, or explicit time slices (SPEC §14.1).
- `.from_sample(path, size:, window:, morph:)`: Wavetable generation from audio samples.

### Deprecated Appendix B Methods (Rewritten by `tona-fmt --fix`)
The following older method spellings are deprecated per SPEC Appendix B and are not used in canonical `.tona` code:
- Sequencing: `.play(...)`, `.step(...)`, `.notes(...)`, `.melody(...)`, `.degrees(...)`, `.chords(...)`, `.progression(...)`, `.riff(...)`, `.stab(...)` → use `track [pattern]`.
- Slicing & clips: `.chop(...)`, `.slices(...)` → use `.slice(#transients)` / `.slice([...])`; `.clip(...)`, `.clip_gain(...)`, `.clip_fade(...)`, `.clip_mute(...)`, `.clip_slip(...)` → use `song { }` track rows and clip properties.
- Mixing & audition: `.mute()`, `.solo()`, `.send(...)`, `.pan(...)`, `.vol(...)` → use `mix { }` table rows (`solo` is session-local live audition state, never saved in files).
",
    );
}

fn generate_modules_markdown(
    catalog: &[ModuleCatalogEntry],
    reg: &ModuleRegistry,
) -> Result<String, fmt::Error> {
    let mut out = String::new();
    out.push_str("# Tona Audio Engine DSP Modules Catalog\n\n");
    out.push_str(
        "> **Normative Reference**: Generated from `tonband::modules::registry::ModuleRegistry`\n\n",
    );
    writeln!(
        out,
        "This catalog documents all **{}** modular DSP nodes registered in the audio engine,\n\
         including their canonical constructors, accepted shorthand aliases, parameter bounds, defaults, and units.\n",
        catalog.len()
    )?;

    let mut by_cat: BTreeMap<&str, Vec<&ModuleCatalogEntry>> = BTreeMap::new();
    for entry in catalog {
        by_cat
            .entry(entry.category.as_str())
            .or_default()
            .push(entry);
    }

    let cat_order = [
        ("Synth", "Synthesizers & Sound Generators"),
        ("Drum", "Drum Machines & Percussion"),
        ("Filter", "Filters & Equalizers"),
        ("Dynamics", "Dynamics & Gain Controllers"),
        ("Effect", "Time-Domain, Spatial & Modulation Effects"),
        ("Modulator", "Modulators & Control Signal Generators"),
        ("Mastering", "Mastering, Metering & Sinks"),
    ];

    for (cat_key, cat_title) in cat_order {
        if let Some(entries) = by_cat.get(cat_key) {
            append_category_section(&mut out, cat_title, entries, reg)?;
        }
    }

    for (cat_key, entries) in &by_cat {
        if !cat_order.iter().any(|(k, _)| k == cat_key) {
            append_category_section(&mut out, cat_key, entries, reg)?;
        }
    }

    append_methods_section(&mut out);
    Ok(out)
}

/// Trigger example and remediation text for one diagnostic code (exhaustive: a new
/// [`DiagnosticCode`] fails to build until it is documented here).
const fn diagnostic_example(code: DiagnosticCode) -> (&'static str, &'static str) {
    match code {
        DiagnosticCode::MissingSampleFile => (
            r#"
// Non-existent sample file:
brk = Sample("nonexistent_breakbeat.wav").slice(16)
"#,
            "Verify that the sample file exists at the specified relative path. Tona resolves relative paths against:
1. `<project_dir>/` and `<project_dir>/audio/`
2. `<project_dir>/.tona/samples/`
3. Workspace bundled assets at `assets/samples/`",
        ),
        DiagnosticCode::SoloInMixBlock => (
            r"
kick = Drum(#kick)
mix {
    kick -3db solo  // Rejected: solo cannot be persisted in shared mix blocks
}
",
            "`solo` is session-local live audition state and is never persisted into shared `.tona` files.
To silence tracks in a shared mix, use `mute`. To audition soloed tracks during live performance,
use the live transport audition bus or runtime solo controls.",
        ),
        DiagnosticCode::DuplicateSectionLength => (
            r"
// In main.tona:
#verse 4bars { }

// In tracks/bass.tona:
#verse 4bars {  // Rejected: section length was already declared in main.tona
    bass [C2 _ _ _]
}
",
            "Declare each `#section` duration once in `main.tona` (e.g. `#verse 4bars { }`) and write
length-less `#verse { ... }` part blocks in secondary lane files (`tracks/<track>.tona`).",
        ),
        DiagnosticCode::DuplicateTrackBinding => (
            r"
// In drums.tona:
kick = Drum(#kick)

// In bonus_drums.tona:
kick = Saw(cutoff: 80hz)  // Collision: track name 'kick' already declared
",
            "Rename one of the track declarations to a unique name (e.g. `kick_sub`) or import the existing
voice definition using the `use` declaration.",
        ),
        DiagnosticCode::SongRowOutsideOwningFile => (
            r"
// In tracks/bass.tona:
bass = Saw(cutoff: 320hz)

// In main.tona:
song {
    bass  5  #drop  // Rejected: bass rows live in tracks/bass.tona
}
",
            "Move the row into the `song { }` block of the file that declares the track
(`tracks/bass.tona`). Each lane file owns its own clips and lanes.",
        ),
        DiagnosticCode::SongStructureOutsideMain => (
            r#"
// In tracks/bass.tona:
song {
    #drop x2          // Rejected: section rows live in main.tona
    marker 5 "Drop"   // Rejected: markers live in main.tona
}
"#,
            "Write section rows, markers, the loop region and `bpm` / `meter` lanes in the `song { }` block of
`main.tona`. Lane files only hold rows and lanes for their own track.",
        ),
        DiagnosticCode::DuplicateMixRow => (
            r"
// In tracks/bass.tona:
mix {
    bass  -4db
}

// In main.tona:
mix {
    bass  -6db  // Rejected: bass already has a mix row
}
",
            "Keep exactly one `mix` row per channel. A lane's row belongs in its own file
(`tracks/bass.tona`); buses, returns and `master` belong in `main.tona`.",
        ),
        DiagnosticCode::BarLineMisplaced => (
            r"
#verse 2bars {
    lead [C4 _ D4 _ | E4 _ _ _]  // Error: first bar has only 4 16th-steps (1 beat), not 1 bar (4 beats)
}
",
            "Ensure the pattern steps between `|` bar lines sum to complete bars according to the active meter (e.g. 16 16th-steps per 4/4 bar).",
        ),
        DiagnosticCode::ProgressionLoopsInSection => (
            r"
#chorus 8bars {
    pad [Fm:1bar Db:1bar]  // Error: 2-chord progression (2 bars) loops implicitly in an 8-bar section
}
",
            "When a multi-chord progression is shorter than its section, make the repetition explicit with `* n` (e.g. `pad [Fm:1bar Db:1bar] * 4`).",
        ),
        DiagnosticCode::HarmonyLengthMismatch => (
            r"
#chorus 8bars {
    harmony [Fm:1bar Db:1bar Ab:1bar]  // Error: 3-bar harmony does not divide 8-bar section
}
",
            "Ensure the `harmony` timeline length equals the section length or divides it with an explicit repetition multiplier `* n`.",
        ),
        DiagnosticCode::HarmonyIsNotATrack => (
            r"
mix {
    harmony 0db  // Error: harmony is a chord timeline, not an audio track
}
",
            "`harmony` is a symbolic chord timeline for harmonizers and pitch locks. It cannot be mixed, routed, or given device chains like an instrument.",
        ),
        DiagnosticCode::HarmonicRhythmMismatch => (
            r"
#verse 4bars {
    bass [F1:1bar Db1:1bar]
    lead [F4:2beats C5:2beats Db5:4beats]  // Warning: changes chord root on a different grid
}
",
            "Align harmonic root changes to a common grid across pitched tracks, or follow `harmony` via `.follow(harmony, [...])` to ensure coherent progression.",
        ),
        DiagnosticCode::LyricCountMismatch => (
            r#"
lead = Voice()
#verse 1bar {
    lead [C4 D4 E4 G4]
        "Hel-lo beau-ti-ful"  // Error: 5 syllables for 4 note onsets
}
"#,
            "Ensure the syllable count in each bar matches the number of note onsets (excluding rests `_` and ties `~`). Split multi-syllable words with `-` and use `_` in lyrics for melisma notes.",
        ),
        DiagnosticCode::LyricWithoutVoice => (
            r#"
synth = Saw()
#verse 1bar {
    synth [C4 D4 E4 G4]
        "Hel-lo world"  // Error: lyric line following non-Voice track
}
"#,
            "Lyric lines can only follow pattern statements on tracks instantiated with `Voice(...)`.",
        ),
        DiagnosticCode::ModelNotInstalled => (
            r"
singer = Voice(model: #flm)          // Error when #flm / #pocket_tts / #flm_rvq weights are absent
lead   = Voice(model: #edge0)        // Error when TechSinger/RVQ checkpoint is not installed
",
            "Download pinned model weights via `tona-render --pull-models` (or set `$FLM_MODEL_DIR` / `$FLM_VOICE_MODEL`), cache verified weights in browser OPFS, embed frozen stems (`--freeze`), or specify an explicit `Voice(model: #flm, fallback: #formant)`.",
        ),
        DiagnosticCode::RemovedSpelling => (
            r"
singer = Voice(model: #tts)  // Rejected: removed Appendix B spelling
",
            "Run 'tona-fmt --fix' or replace the removed spelling with its canonical SPEC.md equivalent.",
        ),
        DiagnosticCode::AudioFeedbackLoop => (
            r"
lead = PolySynth(waveform: #saw)
lead -> lead  // Error: direct self-loop audio routing
",
            "Remove the cyclic `->` pipe or use a built-in feedback effect (such as `Delay(feedback: ...)`) instead of wiring a node back into itself.",
        ),
        DiagnosticCode::ClampedParameter => (
            r"
sub  = SubBass(pitch: -12)            // Warning: pitch is a frequency ratio; -12 clamps to 0.0001
keys = Saw(attack: -5ms)              // Warning: a time cannot be negative
lead = Saw().chorus(mix: 9)           // Warning: mix is a 0..1 amount
",
            "Write a value inside the reported range. For a transposition use an interval (`pitch: -12semitones`) or a ratio (`pitch: 0.5` is one octave down). On/off switches such as `oversample` take `0` or `1`.",
        ),
        DiagnosticCode::UnreadTransformArgument => (
            r"
riff = [C3 _ Eb3 G3]
a = riff.vel(banana: 3)        // Error: unknown named argument
b = riff.vel()                 // Error: nothing to apply
c = riff.fast(2, 3, 4)         // Error: only the first argument is read
d = riff.transpose(semitones: 7)  // Error: takes its value positionally
e = riff[6..2]                 // Error: lower bound above upper bound
",
            "Pass exactly the arguments the transform reads (`SPEC.md` §6): `riff.vel(0.8)`, `riff.vel([1 0.5 0.7 0.5])`, `riff.fast(2)`, `riff + 7semitones`, `riff[2..6]`.",
        ),
        DiagnosticCode::UnusedModulator => (
            r"
bass = Saw(cutoff: 400hz)
wub  = Lfo(rate: 1/8)          // Warning: no cable, so nothing moves
",
            "Connect the modulator with a cable (`wub * 300hz -> bass.cutoff`) or use it inline (`Saw(cutoff: 400hz + wub * 300hz)`). Remove it, or prefix the name with `_`, when it is intentionally idle.",
        ),
        DiagnosticCode::HostCapabilityUnavailable => (
            r#"
synth = Vst3("MissingPlugin.vst3")                    // error by default; W011 with frozen stem or --missing=ignore|replace
lead  = Voice(model: #pocket_tts, fallback: #formant) // W011: primary model missing, using explicit fallback
osc   = OscOut(target: "127.0.0.1:9000", path: "/x")  // W011 on browser/sandboxed runtimes without socket I/O
"#,
            "Install the referenced plugin, download/cache the neural model (`tona-render --pull-models` on CLI or browser OPFS in web builds), freeze the track inside a `.tona` v3 bundle (`--freeze`), pass `--missing=ignore` (silent) or `--missing=replace` (best effort), or pass `--strict` to require live resolution only.",
        ),
    }
}

fn append_diag_entry(out: &mut String, code: DiagnosticCode) -> fmt::Result {
    let meta = code.metadata();
    let (trigger_code, remediation) = diagnostic_example(code);
    writeln!(out, "### `{}`\n", meta.name)?;
    writeln!(out, "- **Category:** {}", meta.category.label())?;
    writeln!(out, "- **Severity:** `{}`", meta.severity)?;
    writeln!(out, "- **Summary:** {}\n", meta.summary)?;
    writeln!(out, "#### Example Trigger\n\n```tona")?;
    writeln!(out, "{}", trigger_code.trim())?;
    writeln!(out, "```\n\n#### Remediation\n")?;
    writeln!(out, "{}\n\n---\n", remediation.trim())?;
    Ok(())
}

fn append_diagnostic_entries(out: &mut String) -> fmt::Result {
    for code in DiagnosticCode::ALL {
        append_diag_entry(out, code)?;
    }
    Ok(())
}

fn append_diagnostic_severity_table(out: &mut String) {
    out.push_str(
        r"## Diagnostic Severity Levels

Tona diagnostics use standard severity classifications:

| Severity | Identifier | Compiler Behavior |
|:---|:---|:---|
| **Error** | `error` / `SEVERITY_ERROR` | Compilation fails; in live mode playback keeps the last valid graph (`SPEC.md` §20.1). |
| **Warning** | `warning` / `SEVERITY_WARNING` | Compilation succeeds; non-fatal semantic or mix/harmony issue reported. |
| **Info** | `info` / `SEVERITY_INFO` | Diagnostic note or suggestion for editor tooling and the studio UI. |
",
    );
}

fn append_mix_lint_entries(out: &mut String) -> fmt::Result {
    out.push_str(
        "\n## Mix Topology & Processing-Budget Lint Codes (`W008`–`W010`, `W012`–`W015`)\n\n",
    );
    out.push_str(
        "Static graph inspection (`AudioAnalyzer::lint_graph` and `AudioAnalyzer::lint_processing_budget`; \
         `W011` is reserved for compiler [`HostCapabilityUnavailable`](#hostcapabilityunavailable) above) \
         flags routing and processing-budget anti-patterns on compiled `CompiledGraph` topologies:\n\n",
    );
    for lint in MixLintCode::ALL {
        let meta = lint.metadata();
        writeln!(out, "### `{}` (`{}`)\n", meta.code, meta.identifier)?;
        writeln!(out, "- **Severity:** `{}`", meta.severity)?;
        writeln!(out, "- **Summary:** {}\n", meta.summary)?;
        writeln!(out, "#### Example Trigger\n\n```tona")?;
        writeln!(out, "{}", meta.trigger_example.trim())?;
        writeln!(out, "```\n\n#### Remediation\n")?;
        writeln!(out, "{}\n\n---\n", meta.remediation.trim())?;
    }
    Ok(())
}

fn generate_diagnostics_markdown() -> Result<String, fmt::Error> {
    let mut out = String::new();
    out.push_str("# Tona Compiler Diagnostics Reference\n\n");
    out.push_str(
        "> **Normative Reference**: Strongly-typed `DiagnosticCode` enum in `crates/tonalang/src/types/diagnostics.rs`\n\n",
    );
    out.push_str(
        "Tona uses machine-readable diagnostic codes for all structural, semantic, and asset errors.\n\
         Diagnostics carry 1-based source positions, severity levels, actionable error messages, and stable codes.\n\n",
    );

    append_diagnostic_entries(&mut out)?;
    append_mix_lint_entries(&mut out)?;
    append_diagnostic_severity_table(&mut out);
    Ok(out)
}

mod shader;
mod undocumented_names;
use shader::generate_shader_builtins_markdown;
use undocumented_names::generate_undocumented_names_markdown;

fn collect_docs() -> Result<Vec<DocFile>, fmt::Error> {
    let catalog = get_module_library_catalog();
    let reg = module_registry();

    Ok(vec![
        DocFile {
            relative_path: "docs/reference/modules.md",
            content: generate_modules_markdown(&catalog, reg)?,
        },
        DocFile {
            relative_path: "docs/reference/diagnostics.md",
            content: generate_diagnostics_markdown()?,
        },
        DocFile {
            relative_path: "docs/reference/shader_builtins.md",
            content: generate_shader_builtins_markdown()?,
        },
        DocFile {
            relative_path: "docs/reference/undocumented_names.md",
            content: generate_undocumented_names_markdown()?,
        },
    ])
}

fn run_write(repo_root: &Path, docs: &[DocFile]) -> Result<(), String> {
    let ref_dir = repo_root.join("docs").join("reference");
    fs::create_dir_all(&ref_dir).map_err(|e| format!("Failed to create docs/reference/: {e}"))?;

    for doc in docs {
        let path = repo_root.join(doc.relative_path);
        let existing = if path.exists() {
            Some(
                fs::read_to_string(&path)
                    .map_err(|e| format!("Failed to read {}: {e}", doc.relative_path))?,
            )
        } else {
            None
        };
        if existing
            .as_deref()
            .is_some_and(|on_disk| is_same_ignoring_line_endings(on_disk, &doc.content))
        {
            println!("Unchanged {}", doc.relative_path);
            continue;
        }
        // Keep the line endings of the checkout (`core.autocrlf` working trees use `CRLF`).
        let keeps_crlf = existing
            .as_deref()
            .is_some_and(|on_disk| on_disk.contains(CRLF));
        let output = if keeps_crlf {
            doc.content.replace(CRLF, LF).replace(LF, CRLF)
        } else {
            doc.content.clone()
        };
        fs::write(&path, &output)
            .map_err(|e| format!("Failed to write {}: {e}", doc.relative_path))?;
        println!(
            "Wrote {} ({} bytes, {} lines)",
            doc.relative_path,
            output.len(),
            doc.content.lines().count()
        );
    }
    Ok(())
}

fn run_check(repo_root: &Path, docs: &[DocFile]) -> Result<(), String> {
    let mut stale = false;

    for doc in docs {
        let path = repo_root.join(doc.relative_path);
        if !path.exists() {
            eprintln!("Missing reference doc: {}", doc.relative_path);
            stale = true;
            continue;
        }

        let on_disk = fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {e}", doc.relative_path))?;

        if is_same_ignoring_line_endings(&on_disk, &doc.content) {
            println!(
                "✓ {} is up to date ({} lines)",
                doc.relative_path,
                on_disk.lines().count()
            );
        } else {
            eprintln!(
                "Stale reference doc: {} (on-disk != generated content)",
                doc.relative_path
            );
            stale = true;
        }
    }

    if stale {
        Err("Reference docs are stale or missing. Run `cargo run -p tonalang --bin gen_reference_docs` to update.".to_string())
    } else {
        Ok(())
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match parse_cli_request(args.iter().map(String::as_str)) {
        Ok(CliRequest::Help) => {
            println!("{HELP_TEXT}");
            return ExitCode::SUCCESS;
        }
        Ok(CliRequest::Run(mode)) => mode,
        Err(err) => {
            eprintln!("Error: {err}\n\n{HELP_TEXT}");
            return ExitCode::from(EXIT_CODE_USAGE_ERROR);
        }
    };

    let repo_root = match find_repo_root() {
        Ok(root) => root,
        Err(err) => {
            eprintln!("Error locating repository root: {err}");
            return ExitCode::FAILURE;
        }
    };

    let docs = match collect_docs() {
        Ok(d) => d,
        Err(err) => {
            eprintln!("Error generating doc contents: {err}");
            return ExitCode::FAILURE;
        }
    };

    match mode {
        RunMode::Check => match run_check(&repo_root, &docs) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
        RunMode::Write => match run_write(&repo_root, &docs) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Failed to generate reference docs: {err}");
                ExitCode::FAILURE
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{CliRequest, RunMode, is_same_ignoring_line_endings, parse_cli_request};

    #[test]
    fn no_arguments_selects_write_and_check_flag_selects_check() {
        assert_eq!(parse_cli_request([]), Ok(CliRequest::Run(RunMode::Write)));
        assert_eq!(
            parse_cli_request(["--check"]),
            Ok(CliRequest::Run(RunMode::Check))
        );
    }

    #[test]
    fn help_flags_never_select_write() {
        assert_eq!(parse_cli_request(["--help"]), Ok(CliRequest::Help));
        assert_eq!(parse_cli_request(["-h"]), Ok(CliRequest::Help));
        assert_eq!(
            parse_cli_request(["--check", "--help"]),
            Ok(CliRequest::Help)
        );
    }

    #[test]
    fn unknown_arguments_are_rejected_instead_of_writing() {
        assert!(parse_cli_request(["--chekc"]).is_err());
        assert!(parse_cli_request(["docs"]).is_err());
    }

    #[test]
    fn crlf_checkout_of_current_content_counts_as_unchanged() {
        assert!(is_same_ignoring_line_endings("a\r\nb\r\n", "a\nb\n"));
        assert!(!is_same_ignoring_line_endings("a\r\nb\r\n", "a\nc\n"));
    }
}
