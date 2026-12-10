//! Tests for wrapping pattern rows wider than 100 columns (`SPEC.md` §18 rule 3).
//!
//! Every case asserts the exact formatted text, that formatting is idempotent, and that the raw
//! and the formatted source compile to the same events.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
};

use tonalang::{compile, compile_with_base_dir, formatter::tona_fmt};

/// Canonical maximum line width in columns.
const MAX_LINE_WIDTH: usize = 100;
/// Extension of Tona source files.
const TONA_EXTENSION: &str = "tona";
/// Corpus directories, relative to the workspace root, whose files must format losslessly.
const CORPUS_DIRS: [&str; 3] = [
    "examples",
    "crates/tonalang/examples",
    "crates/tonalang/stdlib",
];
/// Lower bound on corpus files so an empty walk fails the corpus test.
const MIN_CORPUS_FILES: usize = 100;
/// Worker threads compiling corpus files.
const CORPUS_WORKERS: usize = 4;

/// One compiled event in a directly comparable form: beat time bits, target, type, sorted params.
type ComparableEvent = (u64, String, String, Vec<(String, String)>);

fn comparable_events(source: &str, base_dir: Option<&Path>) -> Option<Vec<ComparableEvent>> {
    let compiled = match base_dir {
        Some(dir) => compile_with_base_dir(source, dir),
        None => compile(source),
    };
    let graph = compiled.graph?;
    let mut events: Vec<ComparableEvent> = graph
        .events
        .iter()
        .map(|event| {
            let mut params: Vec<(String, String)> = event
                .params
                .iter()
                .map(|(key, value)| (key.clone(), value.to_string()))
                .collect();
            params.sort();
            (
                event.time_in_beats.to_bits(),
                event.target_id.clone(),
                event.event_type.clone(),
                params,
            )
        })
        .collect();
    // Simultaneous morph automation events iterate a hash map, so sort for deterministic equality.
    events.sort();
    Some(events)
}

/// Asserts that `raw` formats to exactly `expected`, that `expected` is a fixed point, and that
/// both compile to the same non-empty event list.
fn assert_formats_to(raw: &str, expected: &str) {
    let formatted = tona_fmt(raw);
    assert_eq!(formatted, expected, "formatted text differs:\n{formatted}");
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "formatting must be idempotent"
    );
    let raw_events = comparable_events(raw, None).expect("raw source must compile");
    let formatted_events =
        comparable_events(&formatted, None).expect("formatted source must compile");
    assert!(!raw_events.is_empty(), "the case must schedule events");
    assert_eq!(
        raw_events, formatted_events,
        "formatting must not change compiled events"
    );
}

fn assert_no_line_wider_than_limit(formatted: &str) {
    for line in formatted.lines() {
        assert!(
            line.chars().count() <= MAX_LINE_WIDTH,
            "line wider than {MAX_LINE_WIDTH} columns: {line}"
        );
    }
}

/// Asserts that `raw` wraps to `<= 100` columns, stays idempotent, and preserves compiled events.
fn assert_wraps_losslessly(raw: &str) -> String {
    let formatted = tona_fmt(raw);
    assert_no_line_wider_than_limit(&formatted);
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "formatting must be idempotent:\n{formatted}"
    );
    let raw_events = comparable_events(raw, None).expect("raw source must compile");
    let formatted_events =
        comparable_events(&formatted, None).expect("formatted source must compile");
    assert!(!raw_events.is_empty(), "the case must schedule events");
    assert_eq!(
        raw_events, formatted_events,
        "formatting must not change compiled events\n--- formatted ---\n{formatted}"
    );
    formatted
}

#[test]
fn narrow_patterns_and_hand_wrapped_narrow_blocks_stay_unchanged() {
    let narrow = "\
bpm: 120

lead = Saw(cutoff: 1.5khz)

#a 1bar {
    lead [C4 _ E4 _  G4 _ E4 _  F4 _ A4 _  G4 _ _ _]
}

song {
    #a
}
";
    assert_formats_to(narrow, narrow);

    let hand_wrapped = "\
bpm: 120

riff = [
        C4 _ E4 _  G4 _ E4 _
        F4 _ A4 _  G4 _ _ _
        ]

lead = Saw(cutoff: 1.5khz)

#a 1bar {
    lead riff
}

song {
    #a
}
";
    assert_formats_to(hand_wrapped, hand_wrapped);
}

#[test]
fn wide_multibar_pattern_wraps_into_aligned_halves() {
    let raw = "\
bpm: 110

lead = Saw(cutoff: 2khz)

#a 2bars {
    lead [ E5@0.86 ~ G5@0.8 A5@0.82  B5@0.9 ~ A5@0.78 G5@0.76  E5@0.84 ~ D5@0.74 E5@0.78  G5@0.88 ~ ~ _
         | F#5@0.86 E5@0.76 C#5@0.76 B4@0.72  A4@0.8 ~ B4@0.74 C#5@0.78  E5@0.86 ~ ~ F#5@0.8  G5@0.9 ~ E5@0.76 _ ]
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    let bar_lines = formatted
        .lines()
        .filter(|l| l.contains("E5@0.86") || l.contains("E5@0.84") || l.contains("F#5@0.86"))
        .count();
    assert_eq!(bar_lines, 4, "expected 2 lines per bar:\n{formatted}");
    let open_col = formatted
        .lines()
        .find(|l| l.contains("lead [ "))
        .and_then(|l| l.find('['))
        .expect("opening bracket");
    let pipe_col = formatted
        .lines()
        .find(|l| l.trim_start().starts_with("| "))
        .and_then(|l| l.find('|'))
        .expect("bar line pipe");
    assert_eq!(
        open_col, pipe_col,
        "pipe must align under '[':\n{formatted}"
    );
}

#[test]
fn very_wide_single_row_wraps_to_one_beat_per_line_and_keeps_suffix() {
    let raw = "\
bpm: 120

peak_buzz_2bar = [<A2 A3 A4>@0.98 _ <A3 A4 A5>@0.94 <A2 A3 A4>@0.9  _ <A3 A4 A5>@0.92 _ <A2 A3 A4>@0.9  <A2 A3 A4>@0.98 _ <A3 A4 A5>@0.94 <A2 A3 A4>@0.9  _ <E3 E4 E5>@0.94 _ <G3 G4 G5>@0.96]

bass = Saw(cutoff: 1.5khz)

#a 2bars {
    bass peak_buzz_2bar.vel([1 0.6 0.8 0.6]) * 2
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    let riff_lines = formatted
        .lines()
        .filter(|l| {
            l.contains("<A2 A3 A4>") || l.contains("<A3 A4 A5>") || l.contains("<E3 E4 E5>")
        })
        .count();
    assert_eq!(riff_lines, 4, "expected 4 beat lines:\n{formatted}");
}

#[test]
fn wide_unit_length_single_space_pattern_wraps_at_token_boundaries() {
    let raw = "\
bpm: 100

chords_a = [<F3 A3 C4 E4 B4>:2bars <G3 B3 D4 E4 A4>:2bars <A3 C4 E4 G4 B4>:2bars <G3 B3 D4 E4 A4>:2bars]

pad = Saw(voices: 6, cutoff: 1.6khz)

#a 8bars {
    pad chords_a
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    assert!(
        formatted.contains("chords_a = [ <F3 A3 C4 E4 B4>:2bars"),
        "expected wrapped spaced bracket:\n{formatted}"
    );
}

#[test]
fn wide_concatenated_pattern_operands_stay_attached_and_idempotent() {
    let raw = "\
bpm: 130

octave_bass_2bar = [A2@0.98 _ A3@0.94 A2@0.9  _ A3@0.92 _ A2@0.9  A2@0.98 _ A3@0.94 A2@0.9  _ E3@0.94 _ G3@0.96]
                 + [A2@0.98 _ A3@0.94 A2@0.9  _ A3@0.92 _ A2@0.9  C3@1 _ C4@0.96 C3@0.92  _ B2@0.94 _ G2@0.96]

bass = Saw(cutoff: 1.2khz)

#a 2bars {
    bass octave_bass_2bar
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    let plus_pos = formatted.find("+ [").expect("concat operand kept");
    let song_pos = formatted.find("song {").expect("song block");
    assert!(
        plus_pos < song_pos,
        "concatenation continuation must stay attached above song {{}}:\n{formatted}"
    );
}

#[test]
fn wide_hand_wrapped_block_reflows_and_stays_idempotent() {
    let raw = "\
bpm: 120

riff = [
        E5@0.86 ~ G5@0.82 A5@0.82  B5@0.92 ~ A5@0.78 G5@0.76  E5@0.84 ~ D5@0.74 E5@0.78  G5@0.88 F#5@0.72 E5@0.74 _
        ]

lead = Saw(cutoff: 2khz)

#a 1bar {
    lead riff
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    assert!(
        formatted.contains("riff = [ E5@0.86"),
        "wide hand-wrapped block should re-flow:\n{formatted}"
    );
}

#[test]
fn wide_single_row_with_inline_suffix_keeps_suffix_on_closing_line() {
    let raw = "\
bpm: 120

lead = Saw(cutoff: 2khz)

#a 2bars {
    lead [E5@0.86 ~ G5@0.8 A5@0.82  B5@0.9 ~ A5@0.78 G5@0.76  E5@0.84 ~ D5@0.74 E5@0.78  G5@0.88 ~ ~ _] * 2
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    assert!(
        formatted.contains(" ] * 2"),
        "closing bracket suffix must stay on last line:\n{formatted}"
    );
}

#[test]
fn wide_voice_pattern_keeps_lyric_line_and_events() {
    let raw = "\
bpm: 108

vox = Voice(gain: 0.8)

#a 1bar {
    vox [C4@0.82 _ D4@0.76 _  E4@0.84 _ G4@0.88 _  A4@0.9 _ G4@0.82 _  E4@0.78 _ D4@0.74 C4@0.8]
        \"la la la la la la la la la\"
}

song {
    #a
}
";
    let formatted = assert_wraps_losslessly(raw);
    assert!(
        formatted.contains("\"la la la la la la la la la\""),
        "lyric line must stay intact:\n{formatted}"
    );
}

#[test]
fn corpus_formats_idempotently_with_identical_events() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let mut files: Vec<PathBuf> = Vec::new();
    for rel in CORPUS_DIRS {
        collect_tona_files(&root.join(rel), &mut files);
    }
    files.sort();
    assert!(
        files.len() >= MIN_CORPUS_FILES,
        "expected >= {MIN_CORPUS_FILES} corpus files, got {}",
        files.len()
    );
    let chunk_size = files.len().div_ceil(CORPUS_WORKERS);
    let mut failures: Vec<String> = Vec::new();
    thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut local = Vec::new();
                    for path in chunk {
                        let raw = fs::read_to_string(path).expect("read .tona");
                        let formatted = tona_fmt(&raw);
                        if tona_fmt(&formatted) != formatted {
                            local.push(format!("{}: not idempotent", path.display()));
                            continue;
                        }
                        if formatted != raw {
                            let before = comparable_events(&raw, path.parent());
                            let after = comparable_events(&formatted, path.parent());
                            if before != after {
                                let detail = match (&before, &after) {
                                    (Some(b), Some(a)) => {
                                        let diff = b
                                            .iter()
                                            .zip(a.iter())
                                            .enumerate()
                                            .find(|(_, (x, y))| x != y)
                                            .map(|(i, (x, y))| format!("idx {i}: {x:?} vs {y:?}"));
                                        format!(
                                            "len {} vs {}, first={}",
                                            b.len(),
                                            a.len(),
                                            diff.unwrap_or_else(|| "tail".to_string())
                                        )
                                    }
                                    (b, a) => format!("some {} vs {}", b.is_some(), a.is_some()),
                                };
                                local.push(format!(
                                    "{}: compiled events changed ({detail})",
                                    path.display()
                                ));
                            }
                        }
                    }
                    local
                })
            })
            .collect();
        for handle in handles {
            failures.extend(handle.join().expect("worker panicked"));
        }
    });
    assert!(
        failures.is_empty(),
        "corpus formatting regressions ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn collect_tona_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed reading corpus dir {}: {err}", dir.display()));
    for entry_res in entries {
        let entry = entry_res
            .unwrap_or_else(|err| panic!("failed reading entry in {}: {err}", dir.display()));
        let path = entry.path();
        if path.is_dir() {
            collect_tona_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(TONA_EXTENSION) {
            out.push(path);
        }
    }
}
