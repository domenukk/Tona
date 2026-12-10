//! Musical scales, brackets, probabilities, and relative step completions.

use super::{CompletionItem, ToString, Vec, format};
use crate::theory::{get_scale_notes, midi_to_note_name};

#[must_use]
pub fn get_probability_completions() -> Vec<CompletionItem> {
    let probs = [
        ("?0.25", "25% execution probability (1 in 4 hits)"),
        ("?0.5", "50% execution probability (coin flip)"),
        ("?0.75", "75% execution probability (frequent trigger)"),
        ("?0.9", "90% execution probability (almost always)"),
        ("?0.1", "10% execution probability (rare ghost trigger)"),
        ("?0.3", "30% execution probability"),
    ];
    probs
        .into_iter()
        .map(|(l, d)| CompletionItem {
            label: l.to_string(),
            kind: "probability".to_string(),
            detail: Some(d.to_string()),
        })
        .collect()
}

#[must_use]
pub fn get_polyrhythm_completions() -> Vec<CompletionItem> {
    let poly = [
        ("/4", "Quarter-note grid division (1 beat per step)"),
        ("/8", "Eighth-note grid division (0.5 beats per step)"),
        ("/8t", "Eighth-note triplet grid division"),
        ("/16", "Sixteenth-note grid division (0.25 beats per step)"),
        ("/16t", "Sixteenth-note triplet grid division"),
        ("/32", "Thirty-second-note grid division"),
    ];
    poly.into_iter()
        .map(|(l, d)| CompletionItem {
            label: l.to_string(),
            kind: "polyrhythm".to_string(),
            detail: Some(d.to_string()),
        })
        .collect()
}

fn prefers_flat_spelling(root_pitch_class: &str, scale: &str) -> bool {
    if root_pitch_class.contains('b') {
        return true;
    }
    if root_pitch_class.contains('#') {
        return false;
    }
    let scale_lower = scale.to_ascii_lowercase();
    let is_minor_family = scale_lower.contains("minor")
        || scale_lower == "aeolian"
        || scale_lower == "dorian"
        || scale_lower == "phrygian"
        || scale_lower == "locrian"
        || scale_lower == "blues";
    match root_pitch_class.to_ascii_uppercase().as_str() {
        "F" => true,
        "C" | "D" | "G" => is_minor_family,
        _ => false,
    }
}

fn spell_enharmonic_note(sharp_name: &str, use_flats: bool) -> String {
    if !use_flats {
        return sharp_name.to_string();
    }
    for (sharp, flat) in [
        ("C#", "Db"),
        ("D#", "Eb"),
        ("F#", "Gb"),
        ("G#", "Ab"),
        ("A#", "Bb"),
    ] {
        if let Some(rest) = sharp_name.strip_prefix(sharp) {
            return format!("{flat}{rest}");
        }
    }
    sharp_name.to_string()
}

#[must_use]
pub fn get_pitch_scale_completions(root: &str, scale: &str) -> Vec<CompletionItem> {
    let root_pitch_class = root.trim_end_matches(|c: char| c.is_ascii_digit());
    let display_root = if root_pitch_class.is_empty() {
        root
    } else {
        root_pitch_class
    };
    let use_flats = prefers_flat_spelling(display_root, scale);
    let mut items = Vec::new();
    // Order musical mid-register octaves first (3, 4, 2, 5, 1) for immediate melodic editing.
    for oct in [3, 4, 2, 5, 1] {
        let midi_notes = get_scale_notes(root, scale, oct, 7);
        for m in midi_notes {
            let note_name = spell_enharmonic_note(&midi_to_note_name(m), use_flats);
            items.push(CompletionItem {
                label: note_name.clone(),
                kind: "pitch".to_string(),
                detail: Some(format!(
                    "In-scale pitch {note_name} (MIDI {m:.0}) in {display_root} {scale}"
                )),
            });
        }
    }
    items
}

#[must_use]
pub fn get_drum_bracket_completions() -> Vec<CompletionItem> {
    [
        ("x", "glyph", "Normal drum hit (velocity 0.80)"),
        ("X", "glyph", "Accented drum hit (velocity 1.00)"),
        ("o", "glyph", "Ghost drum hit (velocity 0.35)"),
        ("_", "glyph", "Rest step (16th-note silence)"),
        ("~", "glyph", "Tie / sustain previous step"),
        ("x*2", "subdivision", "Double-hit 32nd roll in 1 step"),
        ("x*4", "subdivision", "Quad-hit ratchet burst in 1 step"),
        (
            "x(3, 8)",
            "euclid",
            "Euclidean 3 hits over 8 steps (tresillo)",
        ),
        (
            "x(5, 8)",
            "euclid",
            "Euclidean 5 hits over 8 steps (cinquillo)",
        ),
        (
            "x(5, 16)",
            "euclid",
            "Euclidean 5 hits over 16 steps (bossa)",
        ),
        ("[x x]", "subdivision", "Subdivide 1 step into 2 equal hits"),
    ]
    .into_iter()
    .map(|(l, k, d)| CompletionItem {
        label: l.to_string(),
        kind: k.to_string(),
        detail: Some(d.to_string()),
    })
    .collect()
}

#[must_use]
pub fn get_sample_bracket_completions() -> Vec<CompletionItem> {
    [
        ("0", "slice", "Trigger sample slice 0 (downbeat)"),
        ("1", "slice", "Trigger sample slice 1"),
        ("2", "slice", "Trigger sample slice 2"),
        ("3", "slice", "Trigger sample slice 3"),
        ("4", "slice", "Trigger sample slice 4"),
        ("7.rev", "slice", "Trigger slice 7 reversed"),
        ("_", "glyph", "Rest step (silence)"),
        ("~", "glyph", "Sustain current sample slice"),
    ]
    .into_iter()
    .map(|(l, k, d)| CompletionItem {
        label: l.to_string(),
        kind: k.to_string(),
        detail: Some(d.to_string()),
    })
    .collect()
}

#[must_use]
pub fn get_scale_degree_and_roman_completions() -> Vec<CompletionItem> {
    [
        ("1", "degree", "Root scale degree (tonic)"),
        ("b3", "degree", "Minor third scale degree"),
        ("3", "degree", "Third scale degree"),
        ("4", "degree", "Fourth scale degree (subdominant)"),
        ("5", "degree", "Fifth scale degree (dominant)"),
        ("b7", "degree", "Subtonic seventh scale degree"),
        ("i", "chord", "Tonic minor triad/seventh in active key"),
        ("iv", "chord", "Subdominant minor chord in active key"),
        ("v", "chord", "Dominant minor chord in active key"),
        ("VI", "chord", "Submediant major chord in active key"),
        ("VII", "chord", "Subtonic major chord in active key"),
    ]
    .into_iter()
    .map(|(l, k, d)| CompletionItem {
        label: l.to_string(),
        kind: k.to_string(),
        detail: Some(d.to_string()),
    })
    .collect()
}

#[must_use]
pub fn get_melodic_bracket_utility_completions() -> Vec<CompletionItem> {
    let items = [
        ("_", "glyph", "Rest step (silence)"),
        ("~", "glyph", "Tie / sustain previous note by one step"),
        ("+1", "relative_step", "Step up 1 scale degree"),
        ("-1", "relative_step", "Step down 1 scale degree"),
        (
            "+2",
            "relative_step",
            "Step up 2 scale degrees (skip a step)",
        ),
        ("-2", "relative_step", "Step down 2 scale degrees"),
        ("+3", "relative_step", "Step up 3 scale degrees"),
        ("-3", "relative_step", "Step down 3 scale degrees"),
        ("+4", "relative_step", "Step up 4 scale degrees (fourth)"),
        ("+5", "relative_step", "Step up 5 scale degrees (fifth)"),
        (
            "+7",
            "relative_step",
            "Step up 7 scale degrees (octave in diatonic)",
        ),
        (
            "+12",
            "relative_step",
            "Step up 12 chromatic semitones (1 octave)",
        ),
        (
            "+1octave",
            "relative_step",
            "Step up 1 octave (+12 semitones)",
        ),
        (
            "-1octave",
            "relative_step",
            "Step down 1 octave (-12 semitones)",
        ),
        (
            "+7semitones",
            "relative_step",
            "Step up 7 chromatic semitones (fifth)",
        ),
    ];

    items
        .into_iter()
        .map(|(l, k, d)| CompletionItem {
            label: l.to_string(),
            kind: k.to_string(),
            detail: Some(d.to_string()),
        })
        .collect()
}

#[must_use]
pub fn get_bracket_utility_completions() -> Vec<CompletionItem> {
    let items = [
        ("+1", "relative_step", "Step up 1 scale degree"),
        ("-1", "relative_step", "Step down 1 scale degree"),
        (
            "+2",
            "relative_step",
            "Step up 2 scale degrees (skip a step)",
        ),
        ("-2", "relative_step", "Step down 2 scale degrees"),
        ("+3", "relative_step", "Step up 3 scale degrees"),
        ("-3", "relative_step", "Step down 3 scale degrees"),
        ("+4", "relative_step", "Step up 4 scale degrees (fourth)"),
        ("+5", "relative_step", "Step up 5 scale degrees (fifth)"),
        (
            "+7",
            "relative_step",
            "Step up 7 scale degrees (octave in diatonic)",
        ),
        (
            "+12",
            "relative_step",
            "Step up 12 chromatic semitones (1 octave)",
        ),
        (
            "+1octave",
            "relative_step",
            "Step up 1 octave (+12 semitones)",
        ),
        (
            "-1octave",
            "relative_step",
            "Step down 1 octave (-12 semitones)",
        ),
        (
            "+7semitones",
            "relative_step",
            "Step up 7 chromatic semitones (fifth)",
        ),
        ("x", "glyph", "Standard drum hit glyph (velocity 0.8)"),
        ("X", "glyph", "Accented drum hit glyph (velocity 1.0)"),
        ("o", "glyph", "Ghost drum note glyph (velocity 0.35)"),
        ("_", "glyph", "Rest step (silence)"),
        ("~", "glyph", "Tie / sustain previous note by one step"),
        ("x*2", "subdivision", "Two hits in 1 step"),
        ("x*4", "subdivision", "Four hits in 1 step (16th roll)"),
        ("x*8", "subdivision", "Eight hits in 1 step (32nd roll)"),
        ("x*16", "subdivision", "Sixteen hits in 1 step"),
    ];

    items
        .into_iter()
        .map(|(l, k, d)| CompletionItem {
            label: l.to_string(),
            kind: k.to_string(),
            detail: Some(d.to_string()),
        })
        .collect()
}

#[must_use]
pub fn extract_ident_after_prefix<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(prefix)?;
    let name = rest
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()?;
    if name.is_empty() { None } else { Some(name) }
}
