//! Ableton Live Set (`.als`) XML / gzip importer into canonical `Tona` source (`M5`, `SPEC.md`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[cfg(feature = "server")]
use crate::ffi::{StudioBridgeResponse, StudioInnerState};

const RESERVED_KEYWORDS: &[&str] = &[
    "intro", "verse", "chorus", "bridge", "drop", "outro", "song", "mix", "live", "at", "section",
    "loop", "bpm", "root", "scale", "out", "master", "let", "mut", "fn", "for", "if", "else",
    "return", "true", "false", "null", "audio", "track", "bus", "main",
];

const ALS_ROOT_PITCH_CLASSES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const ALS_DRUM_DEVICE_MARKERS: &[&str] = &["<DrumGroupDevice", "<DrumBranch", "<Impulse"];
const ALS_DRUM_NAME_TOKENS: &[&str] = &[
    "drum", "kick", "snare", "hihat", "hat", "clap", "perc", "kit", "tom", "cymbal", "808", "909",
    "ride", "crash", "rim",
];
const MIN_ALS_BPM: f64 = 20.0;
const MAX_ALS_BPM: f64 = 300.0;
const DEFAULT_ALS_BPM: f64 = 120.0;
const MAX_ALS_BEATS: f64 = 4_096.0;
const MAX_ALS_STEPS: usize = 16_384;
const MIN_ALS_NOTE_DURATION_BEATS: f64 = 0.0625;
const DEFAULT_ALS_NOTE_DURATION_BEATS: f64 = 0.25;
const MAX_XML_ENTITY_BYTES: usize = 12;

/// Sanitizes an Ableton track name so it is a valid, non-reserved `Tona` identifier.
pub fn sanitize_track_identifier(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    let candidate = if trimmed.is_empty() {
        String::from("inst")
    } else if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("trk_{trimmed}")
    } else {
        trimmed.to_string()
    };

    if RESERVED_KEYWORDS.contains(&candidate.as_str()) {
        format!("trk_{candidate}")
    } else {
        candidate
    }
}

fn find_xml_tag_close(raw: &str) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut quote: Option<u8> = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(idx);
        }
    }
    None
}

fn extract_xml_attr<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let name_bytes = attr_name.as_bytes();
    if name_bytes.is_empty() || bytes.len() <= name_bytes.len() {
        return None;
    }
    let mut idx = 0usize;
    let mut quote: Option<u8> = None;
    while idx < bytes.len() {
        let b = bytes[idx];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            idx += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            idx += 1;
            continue;
        }
        if idx > 0 && bytes[idx - 1].is_ascii_whitespace() && bytes[idx..].starts_with(name_bytes) {
            let mut pos = idx + name_bytes.len();
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos < bytes.len() && bytes[pos] == b'=' {
                pos += 1;
                while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                if pos < bytes.len() && (bytes[pos] == b'"' || bytes[pos] == b'\'') {
                    let delim = bytes[pos];
                    let val_start = pos + 1;
                    let rel_end = bytes[val_start..].iter().position(|&c| c == delim)?;
                    return tag.get(val_start..val_start + rel_end);
                }
            }
        }
        idx += 1;
    }
    None
}

fn extract_child_value_attr<'a>(block: &'a str, elem_name: &str) -> Option<&'a str> {
    let needle = format!("<{elem_name}");
    let mut rest = block;
    while let Some(idx) = rest.find(&needle) {
        let after_name = &rest[idx + needle.len()..];
        if after_name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
            && let Some(tag_end) = find_xml_tag_close(after_name)
        {
            let tag_slice = &after_name[..tag_end];
            if let Some(val) = extract_xml_attr(tag_slice, "Value") {
                return Some(val);
            }
        }
        rest = &rest[idx + needle.len()..];
    }
    None
}

fn find_xml_element_block<'a>(xml: &'a str, tag_name: &str) -> Option<&'a str> {
    let prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    let mut rest = xml;
    while let Some(idx) = rest.find(&prefix) {
        let after = &rest[idx + prefix.len()..];
        if after
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c == '/' || c.is_ascii_whitespace())
            && let Some(open_end) = find_xml_tag_close(after)
        {
            let open_tag = &after[..open_end];
            if open_tag.trim_end().ends_with('/') {
                let end = idx + prefix.len() + open_end + 1;
                return Some(&rest[idx..end]);
            }
            let body_start = open_end + 1;
            let end = after[body_start..]
                .find(&close_tag)
                .map_or(rest.len(), |rel| {
                    idx + prefix.len() + body_start + rel + close_tag.len()
                });
            return Some(&rest[idx..end]);
        }
        rest = after;
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlsTrackKind {
    Audio,
    Drum(tona_studio_protocol::params::DrumVoiceKind),
    Synth,
}

fn unescape_xml_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after = &rest[amp_idx..];
        let mut semi_opt = None;
        for (offset, b) in after[1..].bytes().enumerate().take(MAX_XML_ENTITY_BYTES) {
            if b == b';' {
                semi_opt = Some(offset + 1);
                break;
            }
            if b == b'&' || b.is_ascii_whitespace() || b == b'<' || b == b'>' {
                break;
            }
        }
        let Some(semi_idx) = semi_opt else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..semi_idx];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let parsed = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .map(|h| (h, 16))
                    .or_else(|| entity.strip_prefix('#').map(|d| (d, 10)));
                parsed.and_then(|(digits, radix)| match u32::from_str_radix(digits, radix) {
                    Ok(cp) => char::from_u32(cp),
                    Err(err) => {
                        tracing::debug!(
                            entity,
                            error = %err,
                            "Ignoring invalid numeric XML char reference"
                        );
                        None
                    }
                })
            }
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi_idx + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn escape_tona_string_literal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn parse_als_valid_bpm(raw: &str, attr_name: &str) -> Option<f64> {
    let val = parse_als_f64_attr(raw, attr_name)?;
    if val > 0.0 {
        Some(val.clamp(MIN_ALS_BPM, MAX_ALS_BPM))
    } else {
        tracing::debug!(
            attr_name,
            value = val,
            "Ignoring non-positive ALS Tempo value"
        );
        None
    }
}

fn parse_als_non_negative_beat(raw: &str, attr_name: &str) -> Option<f64> {
    let val = parse_als_f64_attr(raw, attr_name)?;
    if val < 0.0 {
        tracing::debug!(
            attr_name,
            value = val,
            "Ignoring negative ALS beat attribute"
        );
        None
    } else {
        Some(val.min(MAX_ALS_BEATS))
    }
}

fn parse_als_positive_duration(raw: &str, attr_name: &str) -> Option<f64> {
    let val = parse_als_f64_attr(raw, attr_name)?;
    if val <= 0.0 {
        tracing::debug!(
            attr_name,
            value = val,
            "Ignoring non-positive ALS duration attribute"
        );
        None
    } else {
        Some(val.clamp(MIN_ALS_NOTE_DURATION_BEATS, MAX_ALS_BEATS))
    }
}

fn beat_to_capped_step(beat: f64) -> usize {
    if !beat.is_finite() || beat <= 0.0 {
        return 0;
    }
    ((beat.min(MAX_ALS_BEATS) * 4.0).round() as usize).min(MAX_ALS_STEPS)
}

fn extract_als_bpm(xml_str: &str) -> f64 {
    let master_scope = find_xml_element_block(xml_str, "MasterTrack")
        .or_else(|| find_xml_element_block(xml_str, "MainTrack"))
        .unwrap_or(xml_str);
    let tempo_scope = find_xml_element_block(master_scope, "Tempo")
        .or_else(|| find_xml_element_block(xml_str, "Tempo"));
    if let Some(snippet) = tempo_scope
        && let Some(val) = extract_child_value_attr(snippet, "Manual")
            .or_else(|| extract_xml_attr(snippet, "Value"))
            .and_then(|s| parse_als_valid_bpm(s, "Tempo.Manual"))
    {
        return val;
    }
    if let Some(val) =
        extract_child_value_attr(xml_str, "Manual").and_then(|s| parse_als_valid_bpm(s, "Manual"))
    {
        return val;
    }
    DEFAULT_ALS_BPM
}

fn extract_als_meter(xml_str: &str) -> Option<(u8, u8)> {
    let scope = xml_str
        .find("<RemoteableTimeSignature")
        .or_else(|| xml_str.find("<TimeSignature"))
        .map_or(xml_str, |idx| &xml_str[idx..]);
    let num_raw = extract_child_value_attr(scope, "Numerator")
        .or_else(|| extract_child_value_attr(xml_str, "TimeSignatureNumerator"))?;
    let den_raw = extract_child_value_attr(scope, "Denominator")
        .or_else(|| extract_child_value_attr(xml_str, "TimeSignatureDenominator"))?;
    let num = parse_als_f64_attr(num_raw, "TimeSignature.Numerator")?
        .round()
        .clamp(1.0, 64.0) as u8;
    let den = parse_als_f64_attr(den_raw, "TimeSignature.Denominator")?
        .round()
        .clamp(1.0, 64.0) as u8;
    Some((num, den))
}

fn xml_section_slice<'a>(xml: &'a str, open_prefix: &str, close_tag: &str) -> &'a str {
    xml.find(open_prefix).map_or(xml, |s| {
        let end = xml[s..].find(close_tag).map_or(xml.len(), |e| s + e);
        &xml[s..end]
    })
}

/// Validates a non-numeric `<RootNote>` / `<RootKey>` string (`A..G` + optional `#`/`b` + optional octave `0..=8`).
fn validate_als_root_note_name(raw: &str) -> Option<String> {
    let clean = unescape_xml_entities(raw);
    let trimmed = clean.trim();
    let mut chars = trimmed.chars();
    let letter = chars.next()?;
    if !matches!(letter, 'A'..='G' | 'a'..='g') {
        return None;
    }
    let upper_letter = letter.to_ascii_uppercase();
    let rest = chars.as_str();
    let (accidental, octave_str) = if let Some(after) = rest.strip_prefix('#') {
        ("#", after)
    } else if let Some(after) = rest.strip_prefix('b') {
        ("b", after)
    } else {
        ("", rest)
    };
    if octave_str.is_empty() {
        return Some(format!("{upper_letter}{accidental}3"));
    }
    match octave_str.parse::<i8>() {
        Ok(oct) if (0..=8).contains(&oct) => Some(format!("{upper_letter}{accidental}{oct}")),
        Ok(oct) => {
            tracing::debug!(
                raw,
                oct,
                "Ignoring out-of-range ALS RootNote/RootKey octave"
            );
            None
        }
        Err(err) => {
            tracing::debug!(raw, error = %err, "Ignoring invalid non-numeric ALS RootNote/RootKey");
            None
        }
    }
}

fn extract_als_key_and_scale(xml_str: &str) -> (String, String) {
    let scope = xml_section_slice(xml_str, "<ScaleInformation", "</ScaleInformation>");
    let raw_root = extract_child_value_attr(scope, "RootNote")
        .or_else(|| extract_child_value_attr(xml_str, "RootKey"));
    let root = match raw_root.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => parse_als_f64_attr(r, "ScaleInformation.RootNote").map_or_else(
            || validate_als_root_note_name(r).unwrap_or_else(|| String::from("C3")),
            |num| {
                format!(
                    "{}3",
                    ALS_ROOT_PITCH_CLASSES[((num.round() as i64).rem_euclid(12)) as usize]
                )
            },
        ),
        None => String::from("C3"),
    };
    let raw_scale = extract_child_value_attr(scope, "Name")
        .filter(|_| xml_str.contains("<ScaleInformation"))
        .or_else(|| extract_child_value_attr(xml_str, "Scale"))
        .map(unescape_xml_entities)
        .map(|s| s.trim().trim_start_matches('#').to_ascii_lowercase());
    let scale = match raw_scale.as_deref() {
        Some("major" | "ionian") => "major",
        Some("dorian") => "dorian",
        Some("phrygian") => "phrygian",
        Some("lydian") => "lydian",
        Some("mixolydian") => "mixolydian",
        Some("locrian") => "locrian",
        Some("harmonic minor" | "harmonic_minor") => "harmonic_minor",
        Some("melodic minor" | "melodic_minor") => "melodic_minor",
        Some("pentatonic minor" | "minor pentatonic" | "pentatonic_minor") => "pentatonic_minor",
        Some("pentatonic major" | "major pentatonic" | "pentatonic_major") => "pentatonic_major",
        _ => "minor",
    };
    (root, String::from(scale))
}

fn classify_als_track_kind(is_audio_tag: bool, block: &str, unescaped_name: &str) -> AlsTrackKind {
    if is_audio_tag {
        return AlsTrackKind::Audio;
    }
    let is_drum = ALS_DRUM_DEVICE_MARKERS.iter().any(|m| block.contains(m))
        || ALS_DRUM_NAME_TOKENS.iter().any(|tok| {
            tona_studio_protocol::params::contains_ascii_ignore_case(unescaped_name, tok)
        });
    if is_drum {
        AlsTrackKind::Drum(tona_studio_protocol::params::DrumVoiceKind::classify(
            unescaped_name,
        ))
    } else {
        AlsTrackKind::Synth
    }
}

fn extract_als_locators(xml_str: &str) -> Vec<(f64, String)> {
    let mut locators = Vec::new();
    let mut rest = xml_section_slice(xml_str, "<Locators", "</Locators>");
    while let Some(idx) = rest.find("<Locator") {
        let after_kw = &rest[idx + "<Locator".len()..];
        if !after_kw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
        {
            rest = after_kw;
            continue;
        }
        let Some(open_end) = find_xml_tag_close(after_kw) else {
            break;
        };
        let open_tag = &after_kw[..open_end];
        let (body, next_rest) = if open_tag.trim_end().ends_with('/') {
            ("", &after_kw[open_end + 1..])
        } else if let Some(ci) = after_kw[open_end + 1..].find("</Locator>") {
            (
                &after_kw[open_end + 1..open_end + 1 + ci],
                &after_kw[open_end + 1 + ci + 10..],
            )
        } else {
            ("", &after_kw[open_end + 1..])
        };
        let time_opt = extract_xml_attr(open_tag, "Time")
            .or_else(|| extract_child_value_attr(body, "Time"))
            .and_then(|s| parse_als_non_negative_beat(s, "Locator.Time"));
        let name_opt = extract_xml_attr(open_tag, "Name")
            .or_else(|| extract_child_value_attr(body, "Name"))
            .map(|raw| unescape_xml_entities(raw).trim().to_string())
            .filter(|s| !s.is_empty());
        if let (Some(beat_time), Some(name)) = (time_opt, name_opt) {
            locators.push((beat_time, escape_tona_string_literal(&name)));
        }
        rest = next_rest;
    }
    locators.sort_by(|a, b| a.0.total_cmp(&b.0));
    locators
}

fn parse_als_f64_attr(raw: &str, attr_name: &str) -> Option<f64> {
    match raw.trim().parse::<f64>() {
        Ok(val) if val.is_finite() => Some(val),
        Ok(non_finite) => {
            tracing::debug!(attr_name, value = %non_finite, "Ignoring non-finite ALS numeric attribute");
            None
        }
        Err(err) => {
            tracing::debug!(attr_name, raw, error = %err, "Failed to parse ALS numeric attribute");
            None
        }
    }
}

fn parse_midi_note_events_in_scope(
    scope: &str,
    clip_offset_beats: f64,
    inherited_key: Option<u8>,
    out: &mut Vec<(usize, usize, u8, u8)>,
) {
    let mut rest = scope;
    while let Some(idx) = rest.find("<MidiNoteEvent") {
        let after_kw = &rest[idx + "<MidiNoteEvent".len()..];
        let Some(tag_end) = find_xml_tag_close(after_kw) else {
            break;
        };
        let tag = &after_kw[..tag_end];
        let enabled = extract_xml_attr(tag, "IsEnabled")
            .is_none_or(|v| !v.eq_ignore_ascii_case("false") && v != "0");
        if enabled {
            let rel_beat_opt = match extract_xml_attr(tag, "Time") {
                Some(raw) => parse_als_non_negative_beat(raw, "MidiNoteEvent.Time"),
                None => Some(0.0),
            };
            let dur_beats = extract_xml_attr(tag, "Duration")
                .and_then(|s| parse_als_positive_duration(s, "MidiNoteEvent.Duration"))
                .unwrap_or(DEFAULT_ALS_NOTE_DURATION_BEATS);
            let vel_u8 = extract_xml_attr(tag, "Velocity")
                .and_then(|s| parse_als_f64_attr(s, "MidiNoteEvent.Velocity"))
                .map_or(100_u8, |v| v.round().clamp(1.0, 127.0) as u8);
            let pitch_opt = extract_xml_attr(tag, "MidiKey")
                .or_else(|| extract_xml_attr(tag, "Key"))
                .or_else(|| extract_xml_attr(tag, "KeyTrack"))
                .and_then(|s| parse_als_f64_attr(s, "MidiNoteEvent.Key"))
                .map(|p| p.round().clamp(0.0, 127.0) as u8)
                .or(inherited_key)
                .or_else(|| {
                    extract_xml_attr(tag, "NoteId")
                        .and_then(|s| parse_als_f64_attr(s, "MidiNoteEvent.NoteId"))
                        .map(|p| p.round().clamp(0.0, 127.0) as u8)
                });
            if let (Some(rel_beat), Some(midi_pitch)) = (rel_beat_opt, pitch_opt) {
                let abs_beat = (clip_offset_beats.clamp(0.0, MAX_ALS_BEATS) + rel_beat)
                    .clamp(0.0, MAX_ALS_BEATS);
                let start_step = beat_to_capped_step(abs_beat);
                let raw_dur_steps = ((dur_beats * 4.0).round() as usize).clamp(1, MAX_ALS_STEPS);
                let max_remaining = MAX_ALS_STEPS.saturating_sub(start_step).max(1);
                let dur_steps = raw_dur_steps.min(max_remaining);
                out.push((start_step, dur_steps, midi_pitch, vel_u8));
            }
        }
        rest = &after_kw[tag_end + 1..];
    }
}

fn for_each_xml_block(
    scope: &str,
    open_prefix: &str,
    close_tag: &str,
    mut f: impl FnMut(&str, &str),
) {
    let mut rest = scope;
    while let Some(idx) = rest.find(open_prefix) {
        let after_kw = &rest[idx + open_prefix.len()..];
        if !after_kw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
        {
            rest = after_kw;
            continue;
        }
        let Some(open_end) = find_xml_tag_close(after_kw) else {
            break;
        };
        let open_tag = &after_kw[..open_end];
        if open_tag.trim_end().ends_with('/') {
            let clean_tag = open_tag.trim_end().trim_end_matches('/');
            f(clean_tag, "");
            rest = &after_kw[open_end + 1..];
            continue;
        }
        let Some(close_rel) = after_kw[open_end + 1..].find(close_tag) else {
            break;
        };
        let body = &after_kw[open_end + 1..open_end + 1 + close_rel];
        f(open_tag, body);
        rest = &after_kw[open_end + 1 + close_rel + close_tag.len()..];
    }
}

fn extract_als_clip_or_track_notes(
    clip_scope: &str,
    clip_offset_beats: f64,
) -> Vec<(usize, usize, u8, u8)> {
    let mut notes = Vec::new();
    if clip_scope.contains("<KeyTrack") {
        for_each_xml_block(
            clip_scope,
            "<KeyTrack",
            "</KeyTrack>",
            |open_tag, kt_body| {
                let key_midi = extract_child_value_attr(kt_body, "MidiKey")
                    .or_else(|| extract_xml_attr(open_tag, "MidiKey"))
                    .or_else(|| extract_xml_attr(open_tag, "Key"))
                    .and_then(|s| parse_als_f64_attr(s, "KeyTrack.MidiKey"))
                    .map(|v| v.round().clamp(0.0, 127.0) as u8);
                parse_midi_note_events_in_scope(kt_body, clip_offset_beats, key_midi, &mut notes);
            },
        );
    } else {
        parse_midi_note_events_in_scope(clip_scope, clip_offset_beats, None, &mut notes);
    }
    notes
}

fn extract_als_track_notes(track_xml: &str) -> Vec<(usize, usize, u8, u8)> {
    let mut all_notes = Vec::new();
    if track_xml.contains("<MidiClip") {
        for_each_xml_block(
            track_xml,
            "<MidiClip",
            "</MidiClip>",
            |open_tag, clip_body| {
                let clip_time = extract_xml_attr(open_tag, "Time")
                    .or_else(|| extract_child_value_attr(clip_body, "CurrentStart"))
                    .and_then(|s| parse_als_non_negative_beat(s, "MidiClip.Time"))
                    .unwrap_or(0.0);
                all_notes.extend(extract_als_clip_or_track_notes(clip_body, clip_time));
            },
        );
    } else {
        all_notes.extend(extract_als_clip_or_track_notes(track_xml, 0.0));
    }
    all_notes
}

type AlsAudioClip = (f64, Option<f64>, String);

fn extract_als_audio_clips(track_xml: &str) -> Vec<AlsAudioClip> {
    let mut clips = Vec::new();
    for_each_xml_block(
        track_xml,
        "<AudioClip",
        "</AudioClip>",
        |open_tag, clip_body| {
            let start_beat = extract_xml_attr(open_tag, "Time")
                .or_else(|| extract_child_value_attr(clip_body, "CurrentStart"))
                .and_then(|s| parse_als_non_negative_beat(s, "AudioClip.Time"))
                .unwrap_or(0.0);
            let end_beat = extract_child_value_attr(clip_body, "CurrentEnd")
                .and_then(|s| parse_als_non_negative_beat(s, "AudioClip.CurrentEnd"))
                .filter(|&eb| eb > start_beat);
            let sample_ref = find_xml_element_block(clip_body, "SampleRef").unwrap_or(clip_body);
            let file_ref = find_xml_element_block(sample_ref, "FileRef").unwrap_or(sample_ref);
            let raw_path = extract_child_value_attr(file_ref, "RelativePath")
                .or_else(|| extract_child_value_attr(file_ref, "Path"))
                .or_else(|| extract_child_value_attr(file_ref, "Name"))
                .or_else(|| extract_child_value_attr(clip_body, "Name"))
                .map(unescape_xml_entities)
                .map(|s| s.trim().replace('\\', "/"))
                .filter(|s| !s.is_empty());
            if let Some(path) = raw_path {
                clips.push((start_beat, end_beat, escape_tona_string_literal(&path)));
            }
        },
    );
    clips.sort_by(|a, b| a.0.total_cmp(&b.0));
    clips
}

type QuantizedAlsNote = (usize, usize, u8, u8);
type QuantizedAlsTrack = (
    String,
    AlsTrackKind,
    Vec<QuantizedAlsNote>,
    Vec<AlsAudioClip>,
);

fn format_als_drum_step_grid(
    notes: &[QuantizedAlsNote],
    total_steps: usize,
    steps_per_bar: usize,
) -> String {
    const DRUM_VEL_ACCENT: u8 = 110;
    const DRUM_VEL_NORMAL: u8 = 70;
    let count = total_steps.max(1);
    let mut hits = vec!['_'; count];
    for &(step, _, _, vel) in notes {
        if let Some(slot) = hits.get_mut(step) {
            let g = if vel >= DRUM_VEL_ACCENT {
                'X'
            } else if vel >= DRUM_VEL_NORMAL {
                'x'
            } else {
                'o'
            };
            if *slot == '_' || g == 'X' {
                *slot = g;
            }
        }
    }
    let bar_len = steps_per_bar.max(1);
    hits.chunks(bar_len)
        .map(|bar| {
            bar.iter()
                .map(char::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn format_song_bar_position(beat_time: f64, bpb_int: usize) -> String {
    let total_q = beat_time.clamp(0.0, MAX_ALS_BEATS).round() as usize;
    let bar_1based = (total_q / bpb_int) + 1;
    let beat_rem = total_q % bpb_int;
    if beat_rem == 0 {
        format!("{bar_1based}")
    } else {
        format!("{bar_1based}.{}", beat_rem + 1)
    }
}

/// Parses an Ableton Live Set (`.als`) XML string or gzip-compressed byte payload into
/// a canonical `Tona` source string (`SPEC.md`).
///
/// # Errors
///
/// Returns an error string if the `.als` XML or gzip payload is malformed or contains no tracks.
pub fn parse_ableton_als_to_source(
    als_xml: Option<String>,
    als_bytes: Option<Vec<u8>>,
) -> Result<String, String> {
    let xml_str = if let Some(s) = als_xml {
        s
    } else if let Some(b) = als_bytes {
        if b.starts_with(&[0x1f, 0x8b]) {
            crate::workspace::export_als_midi::decompress_ableton_als_bytes(&b)
                .map_err(|e| format!("Failed to parse Ableton Live Set: {e}"))?
        } else {
            core::str::from_utf8(&b)
                .map(str::to_string)
                .map_err(|e| format!("Failed to parse Ableton Live Set: UTF-8 decode error: {e}"))?
        }
    } else {
        return Err("Failed to parse Ableton Live Set: missing XML or file bytes".to_string());
    };

    if !xml_str.contains("<Ableton") && !xml_str.contains("<LiveSet") {
        return Err(
            "Failed to parse Ableton Live Set: missing <Ableton> or <LiveSet> element".to_string(),
        );
    }

    let bpm = extract_als_bpm(&xml_str);
    let meter_opt = extract_als_meter(&xml_str);
    let (meter_num, meter_den) = meter_opt.unwrap_or((4, 4));
    let beats_per_bar = (4.0 * f64::from(meter_num.max(1)) / f64::from(meter_den.max(1))).max(0.25);
    let steps_per_bar =
        ((usize::from(meter_num.max(1)) * 16) / usize::from(meter_den.max(1))).max(1);
    let (root_key, scale_tag) = extract_als_key_and_scale(&xml_str);

    let search_tracks = xml_section_slice(&xml_str, "<Tracks", "</Tracks>");

    let mut parsed_tracks: Vec<QuantizedAlsTrack> = Vec::new();
    let mut cursor = search_tracks;
    while !cursor.is_empty() {
        let next_midi = cursor
            .find("<MidiTrack")
            .map(|i| (i, "</MidiTrack>", false));
        let next_audio = cursor
            .find("<AudioTrack")
            .map(|i| (i, "</AudioTrack>", true));
        let next_block = [next_midi, next_audio]
            .into_iter()
            .flatten()
            .min_by_key(|&(i, _, _)| i);
        if let Some((start_idx, close_tag, is_audio)) = next_block
            && let Some(end_rel) = cursor[start_idx..].find(close_tag)
        {
            let block = &cursor[start_idx..start_idx + end_rel + close_tag.len()];
            let name = extract_child_value_attr(block, "EffectiveName")
                .or_else(|| extract_child_value_attr(block, "UserName"))
                .or_else(|| extract_child_value_attr(block, "Name"))
                .map(unescape_xml_entities)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("track_{}", parsed_tracks.len() + 1));
            let kind = classify_als_track_kind(is_audio, block, &name);
            let notes = if is_audio {
                Vec::new()
            } else {
                extract_als_track_notes(block)
            };
            let audio_clips = if is_audio {
                extract_als_audio_clips(block)
            } else {
                Vec::new()
            };
            parsed_tracks.push((name, kind, notes, audio_clips));
            cursor = &cursor[start_idx + end_rel + close_tag.len()..];
            continue;
        }
        break;
    }

    if parsed_tracks.is_empty() {
        let mut fallback_cursor = search_tracks;
        while !fallback_cursor.is_empty() {
            let candidate = [
                fallback_cursor
                    .find("<EffectiveName Value=\"")
                    .map(|i| (i, 22)),
                fallback_cursor.find("<UserName Value=\"").map(|i| (i, 17)),
                fallback_cursor.find("<Name Value=\"").map(|i| (i, 13)),
            ]
            .into_iter()
            .flatten()
            .min_by_key(|&(i, _)| i);
            let Some((idx, prefix_len)) = candidate else {
                break;
            };
            let after = &fallback_cursor[idx + prefix_len..];
            let Some(end) = after.find('"') else { break };
            let name = unescape_xml_entities(after[..end].trim());
            if !name.is_empty() && !parsed_tracks.iter().any(|(n, _, _, _)| n == &name) {
                let kind = classify_als_track_kind(false, "", &name);
                parsed_tracks.push((name, kind, Vec::new(), Vec::new()));
            }
            fallback_cursor = &after[end + 1..];
        }
    }

    if parsed_tracks.is_empty() {
        return Err("Failed to parse Ableton Live Set: no tracks found".to_string());
    }

    let locators = extract_als_locators(&xml_str);
    let bpm_fmt = if (bpm - bpm.round()).abs() < 1e-3 {
        format!("{}", bpm.round() as u32)
    } else {
        format!("{bpm:.2}")
    };

    let mut used_idents: Vec<String> = Vec::with_capacity(parsed_tracks.len());
    let mut track_entries: Vec<QuantizedAlsTrack> = Vec::with_capacity(parsed_tracks.len());
    let mut max_step = steps_per_bar;
    for (raw_name, kind, notes, audio_clips) in parsed_tracks {
        let base_ident = sanitize_track_identifier(&raw_name);
        let mut ident = base_ident.clone();
        let mut suffix = 2usize;
        while used_idents.contains(&ident) {
            ident = format!("{base_ident}_{suffix}");
            suffix += 1;
        }
        used_idents.push(ident.clone());
        for &(st, dur, _, _) in &notes {
            max_step = max_step.max(st.saturating_add(dur)).min(MAX_ALS_STEPS);
        }
        for &(start_beat, end_beat, _) in &audio_clips {
            let end_b = end_beat
                .unwrap_or_else(|| (start_beat + beats_per_bar).min(MAX_ALS_BEATS))
                .min(MAX_ALS_BEATS);
            max_step = max_step.max(beat_to_capped_step(end_b)).min(MAX_ALS_STEPS);
        }
        track_entries.push((ident, kind, notes, audio_clips));
    }
    for &(loc_beat, _) in &locators {
        max_step = max_step
            .max(beat_to_capped_step(loc_beat).saturating_add(4))
            .min(MAX_ALS_STEPS);
    }

    let has_any_notes = track_entries
        .iter()
        .any(|(_, _, notes, _)| !notes.is_empty());
    let has_any_audio_clips = track_entries
        .iter()
        .any(|(_, _, _, clips)| !clips.is_empty());
    let meter_line = meter_opt.map_or_else(String::new, |(n, d)| format!("meter: {n}/{d}\n"));
    let mut lines: Vec<String> = alloc::vec![format!(
        "bpm: {bpm_fmt}\n{meter_line}root: {root_key}\nscale: #{scale_tag}\n"
    )];
    for (ident, kind, _, _) in &track_entries {
        let ctor = match kind {
            AlsTrackKind::Audio => String::from("Audio()"),
            AlsTrackKind::Drum(voice) => format!("Drum(#{})", voice.tag()),
            AlsTrackKind::Synth => String::from("PolySynth(waveform: #saw)"),
        };
        lines.push(format!("{ident} = {ctor}"));
    }

    if has_any_notes || !locators.is_empty() || has_any_audio_clips {
        let max_bars = MAX_ALS_STEPS.div_ceil(steps_per_bar).max(1);
        let bars = max_step.div_ceil(steps_per_bar).clamp(1, max_bars);
        let total_steps = bars.saturating_mul(steps_per_bar).min(MAX_ALS_STEPS);
        let bar_unit = if bars == 1 { "bar" } else { "bars" };
        if has_any_notes || !locators.is_empty() {
            lines.push(format!("\n#main {bars}{bar_unit} {{"));
            if has_any_notes {
                for (ident, kind, notes, _) in &track_entries {
                    if !notes.is_empty() {
                        let grid = if matches!(kind, AlsTrackKind::Drum(_)) {
                            format_als_drum_step_grid(notes, total_steps, steps_per_bar)
                        } else {
                            crate::workspace::export_als_midi::format_quantized_16th_step_grid(
                                notes,
                                total_steps,
                            )
                        };
                        lines.push(format!("    {ident} [{grid}]"));
                    }
                }
            } else if let Some((first_ident, _, _, _)) = track_entries.first() {
                lines.push(format!("    {first_ident} [_:{bars}{bar_unit}]"));
            }
            lines.push(String::from("}"));
        }
        lines.push(String::from("\nsong {"));
        let bpb_int = beats_per_bar.round().max(1.0) as usize;
        for (beat_time, label) in &locators {
            let pos = format_song_bar_position(*beat_time, bpb_int);
            lines.push(format!("    marker {pos} \"{label}\""));
        }
        if has_any_notes || !locators.is_empty() {
            lines.push(String::from("    #main"));
        }
        for (ident, _, _, audio_clips) in &track_entries {
            for (start_beat, end_beat, escaped_path) in audio_clips {
                let pos = format_song_bar_position(*start_beat, bpb_int);
                if let Some(eb) = end_beat {
                    let dur_beats = (eb - start_beat).max(0.25);
                    let dur_fmt = if (dur_beats - dur_beats.round()).abs() < 1e-3 {
                        format!("{}", dur_beats.round() as usize)
                    } else {
                        format!("{dur_beats:.2}")
                    };
                    let unit = if (dur_beats - 1.0).abs() < 1e-3 {
                        "beat"
                    } else {
                        "beats"
                    };
                    lines.push(format!(
                        "    {ident} {pos} \"{escaped_path}\" dur: {dur_fmt}{unit}"
                    ));
                } else {
                    lines.push(format!("    {ident} {pos} \"{escaped_path}\""));
                }
            }
        }
        lines.push(String::from("}\n"));
    }

    Ok(crate::formatter::format_script(&lines.join("\n")))
}

/// Imports an Ableton Live Set (.als) XML or gzip-compressed file into the studio workspace.
#[cfg(feature = "server")]
pub fn handle_import_als_xml(
    state: &mut StudioInnerState,
    als_xml: Option<String>,
    als_bytes: Option<Vec<u8>>,
) -> StudioBridgeResponse {
    match parse_ableton_als_to_source(als_xml, als_bytes) {
        Ok(new_src) => crate::ffi_studio_state::apply_ui_intent_source_and_persist(
            state,
            new_src,
            true,
            "Import Ableton ALS",
        ),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_track_identifier() {
        assert_eq!(sanitize_track_identifier("lead"), "lead");
        assert_eq!(sanitize_track_identifier("intro"), "trk_intro");
        assert_eq!(sanitize_track_identifier("drop"), "trk_drop");
        assert_eq!(sanitize_track_identifier("12_drums"), "trk_12_drums");
        assert_eq!(sanitize_track_identifier("Synth Lead 1"), "synth_lead_1");
        assert_eq!(sanitize_track_identifier(""), "inst");
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_generates_valid_source() {
        let als_xml = "<Ableton><LiveSet><Tracks><MidiTrack><Name><EffectiveName Value=\"Lead\" /></Name></MidiTrack></Tracks></LiveSet></Ableton>".to_string();
        let sample_source =
            parse_ableton_als_to_source(Some(als_xml), None).expect("ALS XML must parse");
        let validation =
            crate::ffi_workspace_ext::validate_ui_intent_candidate_source(&sample_source);
        assert!(
            validation.is_ok(),
            "Validation failed: {:?}\nSource:\n{sample_source}",
            validation.err()
        );
    }

    #[cfg(feature = "server")]
    fn run_als_import_cmd(
        als_xml: Option<&str>,
        als_bytes: Option<Vec<u8>>,
    ) -> StudioBridgeResponse {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let instance =
            crate::ffi::TonaNativeStudioInstance::new(44100.0, temp_dir.path().to_path_buf())
                .expect("native studio");
        instance.execute_command(crate::ffi::StudioBridgeRequest::ImportAlsXml {
            als_xml: als_xml.map(String::from),
            als_bytes,
        })
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_corrupt_fails_with_error() {
        let resp = run_als_import_cmd(None, Some(vec![0x1f, 0x8b, 0x00, 0x12, 0x34]));
        assert!(
            matches!(&resp, StudioBridgeResponse::Error { message } if message.contains("Failed to parse Ableton Live Set")),
            "Expected ALS parse error, got: {resp:?}"
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_empty_tracks_fails_with_error() {
        let empty_als =
            r#"<?xml version="1.0"?><Ableton><LiveSet><Tracks></Tracks></LiveSet></Ableton>"#;
        let resp = run_als_import_cmd(Some(empty_als), None);
        assert!(
            matches!(&resp, StudioBridgeResponse::Error { message } if message.contains("Failed to parse Ableton Live Set")),
            "Expected ALS parse error, got: {resp:?}"
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_effective_name_tracks() {
        let als_xml = r#"<?xml version="1.0"?><Ableton><LiveSet><Tracks><MidiTrack><Name><EffectiveName Value="ImportedSynth"/></Name></MidiTrack></Tracks></LiveSet></Ableton>"#;
        let resp = run_als_import_cmd(Some(als_xml), None);
        assert!(
            matches!(&resp, StudioBridgeResponse::DocumentUpdated { code, .. } if code.contains("importedsynth = PolySynth")),
            "Expected DocumentUpdated with importedsynth = PolySynth, got: {resp:?}"
        );
    }

    #[test]
    fn gate_r_m5_als_attributed_tempo_audio_clip_and_root_validation() {
        let xml_valid = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?><Ableton MajorVersion="5" MinorVersion="12.0"><LiveSet><Tracks>"#,
            r#"<AudioTrack Id="0"><Name><EffectiveName Value="Vox Lead" /></Name>"#,
            r#"<DeviceChain><MainSequencer><Sample><ArrangerAutomation><Events>"#,
            r#"<AudioClip Id="1" Time="0"><CurrentStart Value="0" /><CurrentEnd Value="4" />"#,
            r#"<SampleRef><FileRef><RelativePath Value="Samples/Recorded/vox_hook.wav" /></FileRef></SampleRef></AudioClip>"#,
            r#"<AudioClip Id="2" Time="4"><CurrentStart Value="4" /><CurrentEnd Value="8" />"#,
            r#"<SampleRef><FileRef><RelativePath Value="Samples/Recorded/vox_verse.wav" /></FileRef></SampleRef></AudioClip>"#,
            r#"</Events></ArrangerAutomation></Sample></MainSequencer></DeviceChain></AudioTrack></Tracks>"#,
            r#"<MasterTrack><DeviceChain><Mixer><Tempo Id="42"><Manual Value="138" /></Tempo></Mixer></DeviceChain></MasterTrack>"#,
            r#"<ScaleInformation><RootNote Value="invalid_root!!" /><Name Value="Minor" /></ScaleInformation>"#,
            r#"</LiveSet></Ableton>"#,
        );
        let imported = parse_ableton_als_to_source(Some(String::from(xml_valid)), None)
            .expect("ALS with attributed Tempo, AudioClips, and invalid RootNote must parse");
        assert!(
            imported.contains("bpm: 138"),
            "Expected <Tempo Id=...> to parse bpm: 138:\n{imported}"
        );
        assert!(
            imported.contains("root: C3"),
            "Invalid non-numeric RootNote must fall back to C3:\n{imported}"
        );
        assert!(
            imported.contains("\"Samples/Recorded/vox_hook.wav\"")
                && imported.contains("\"Samples/Recorded/vox_verse.wav\""),
            "Missing AudioClip sample paths in song block:\n{imported}"
        );
        let ast = crate::parse_script(&imported).expect("parse imported ALS");
        let audio_rows: Vec<(usize, String)> = ast
            .body
            .iter()
            .filter_map(|stmt| match stmt {
                crate::ast::Statement::Song(sb) => Some(&sb.rows),
                _ => None,
            })
            .flatten()
            .filter_map(|row| match row {
                crate::ast::SongRow::Track(tr) if tr.track == "vox_lead" => match &tr.content {
                    crate::ast::SongClipContent::AudioFile(path) => {
                        Some((tr.pos.bar as usize, path.clone()))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            audio_rows,
            alloc::vec![
                (1, String::from("Samples/Recorded/vox_hook.wav")),
                (2, String::from("Samples/Recorded/vox_verse.wav")),
            ],
            "Expected parsed song AudioFile placements at bars 1 and 2:\n{imported}"
        );
        let errs: Vec<_> = crate::compile(&imported)
            .diagnostics
            .into_iter()
            .filter(|d| d.severity == "error")
            .collect();
        assert!(
            errs.is_empty(),
            "Imported ALS with AudioClips must compile cleanly: {errs:?}\n{imported}"
        );

        let xml_named_root = concat!(
            r#"<Ableton><LiveSet><Tracks><MidiTrack Id="0"><Name><EffectiveName Value="Pad"/></Name></MidiTrack></Tracks>"#,
            r#"<ScaleInformation><RootNote Value="f#" /><Name Value="Dorian" /></ScaleInformation></LiveSet></Ableton>"#,
        );
        let named_out = parse_ableton_als_to_source(Some(String::from(xml_named_root)), None)
            .expect("valid named RootNote must parse");
        assert!(
            named_out.contains("root: F#3"),
            "Expected valid RootNote 'f#' -> 'root: F#3':\n{named_out}"
        );
    }
}
