//! Live 12 `.als` XML/Gzip and Standard MIDI File (`.mid` SMF Format 0/1) export & import (`M40.4`).

#[cfg(not(feature = "std"))]
extern crate std;

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use std::io::{Read as _, Write as _};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};

use super::{ABLETON_ALS_GZIP_MAGIC, TonaWorkspace};

mod als_clips;
mod als_devices;
mod als_schema;
mod midi_import;
mod midi_smf;

pub use als_schema::export_workspace_to_ableton_als_xml;
pub use midi_import::{
    MidiImportMode, append_midi_smf_to_source, import_midi_smf_to_source,
    import_midi_smf_to_workspace,
};
pub use midi_smf::export_workspace_to_midi_smf;

/// Maximum decompressed UTF-8 XML byte size accepted when reading a Gzip `.als` archive (`32 MiB`).
pub const MAX_ALS_XML_BYTES: usize = 32 * 1024 * 1024;

/// Maximum grid length accepted when importing a MIDI SMF file (`65,536` steps = `4,096` bars).
pub const MAX_MIDI_IMPORT_STEPS: usize = 65_536;

/// Minimum allowed tempo (BPM) when importing or exporting MIDI/Live Set projects.
pub const MIN_MIDI_BPM: f64 = 20.0;

/// Maximum allowed tempo (BPM) when importing MIDI projects.
pub const MAX_MIDI_BPM: f64 = 300.0;

/// General MIDI percussion channel index (0-based channel `9` = GM Channel `10`).
pub const GM_DRUM_MIDI_CHANNEL: u8 = 9;

/// Melodic MIDI channel pool skipping General MIDI percussion channel `9`.
const MELODIC_MIDI_CHANNELS: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15];

const MIDI_EXPORT_PPQN: u16 = 480;
const MIDI_SMF_HEADER_LEN: usize = 14;
const MIDI_MTRK_HEADER_LEN: usize = 8;
const MIDI_SMPTE_DIVISION_FLAG: u16 = 0x8000;
const MIDI_MAX_VLQ_BYTES: usize = 4;
const MIDI_DEFAULT_OFF_VELOCITY: u8 = 64;
const MIDI_CLOCKS_PER_QUARTER: u8 = 24;
const MIDI_CLOCKS_PER_DOTTED_QUARTER: u8 = 36;
const MIDI_CLOCKS_PER_EIGHTH: u8 = 12;
const MIDI_32NDS_PER_QUARTER: u8 = 8;
const MICROSECONDS_PER_MINUTE: f64 = 60_000_000.0;
const MAX_TEMPO_MICROSECONDS: u32 = 0x00FF_FFFF;
const STEPS_PER_BAR_4_4: usize = 16;
const EVENT_PLAY_CHORD: &str = "play_chord";
const EVENT_CHORDS: &str = "chords";
const PARAM_NOTES: &str = "notes";
const HARMONY_EXPORT_PROBE_ID: &str = "__tona_export_harmony_probe";
const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];

pub(super) fn push_fmt(buf: &mut String, args: core::fmt::Arguments<'_>) {
    if let Err(err) = core::fmt::write(buf, args) {
        tracing::debug!(error = %err, "Unexpected String format failure during export");
    }
}

pub(super) fn push_u32_str(buf: &mut String, val: usize) {
    push_fmt(buf, format_args!("{val}"));
}

pub(super) fn push_f64_fixed(buf: &mut String, val: f64, decimals: usize) {
    push_fmt(buf, format_args!("{val:.decimals$}"));
}

/// Appends `raw` to `buf` with all 5 XML predefined entities (`&`, `<`, `>`, `"`, `'`) escaped.
pub(super) fn push_xml_escaped(buf: &mut String, raw: &str) {
    for ch in raw.chars() {
        match ch {
            '&' => buf.push_str("&amp;"),
            '<' => buf.push_str("&lt;"),
            '>' => buf.push_str("&gt;"),
            '"' => buf.push_str("&quot;"),
            '\'' => buf.push_str("&apos;"),
            _ => buf.push(ch),
        }
    }
}

/// Strips `//` line comments, `/* ... */` block comments, and quoted string contents so source
/// heuristics never misclassify comments or string literals as DSP declarations.
pub(super) fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'/' && bytes.get(idx + 1) == Some(&b'/') {
            idx += 2;
            while idx < bytes.len() && bytes[idx] != b'\n' {
                idx += 1;
            }
        } else if bytes[idx] == b'/' && bytes.get(idx + 1) == Some(&b'*') {
            idx += 2;
            while idx < bytes.len() {
                if bytes[idx] == b'*' && bytes.get(idx + 1) == Some(&b'/') {
                    idx += 2;
                    break;
                }
                idx += 1;
            }
            out.push(' ');
        } else if bytes[idx] == b'"' {
            out.push('"');
            idx += 1;
            while idx < bytes.len() {
                if bytes[idx] == b'\\' {
                    idx = idx.saturating_add(2);
                    continue;
                }
                if bytes[idx] == b'"' {
                    idx += 1;
                    break;
                }
                idx += 1;
            }
            out.push('"');
        } else {
            let tail = &source[idx..];
            if let Some(ch) = tail.chars().next() {
                out.push(ch);
                idx += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    out
}

pub(super) fn contains_ident_call(code: &str, callee: &str) -> bool {
    let mut rest = code;
    while let Some(pos) = rest.find(callee) {
        let prev_ok = pos == 0 || {
            let prev = rest.as_bytes()[pos - 1];
            !prev.is_ascii_alphanumeric() && prev != b'_'
        };
        let after = rest[pos + callee.len()..].trim_start();
        if prev_ok && after.starts_with('(') {
            return true;
        }
        rest = &rest[pos + callee.len()..];
    }
    false
}

pub(super) fn db_to_als_linear_volume(volume_db: f32) -> f64 {
    if !volume_db.is_finite() || volume_db <= -96.0 {
        0.0
    } else {
        10.0_f64.powf(f64::from(volume_db) / 20.0).clamp(0.0, 2.0)
    }
}

fn extract_explicit_meter_from_source(source: &str) -> Option<(u8, u8)> {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let rest = trimmed
            .strip_prefix("meter:")
            .or_else(|| trimmed.strip_prefix("meter ="))
            .or_else(|| trimmed.strip_prefix("time_signature:"))
            .or_else(|| trimmed.strip_prefix("time_sig:"));
        if let Some(after) = rest {
            let code = after.split("//").next().unwrap_or(after).trim();
            if let Some((n_raw, d_raw)) = code.split_once('/') {
                let n_opt = match n_raw.trim().parse::<u8>() {
                    Ok(v) if v >= 1 => Some(v),
                    _ => None,
                };
                let d_clean = d_raw
                    .trim()
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap_or("");
                let d_opt = match d_clean.parse::<u8>() {
                    Ok(v) if v >= 1 => Some(v),
                    _ => None,
                };
                if let (Some(n), Some(d)) = (n_opt, d_opt) {
                    return Some((n, d));
                }
            }
        }
    }
    None
}

pub(super) fn resolve_workspace_time_signature(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
) -> (u8, u8) {
    if let Some((n, d)) = extract_explicit_meter_from_source(&workspace.master_source) {
        return (n.max(1), d.max(1));
    }
    let manifest_ts = workspace.manifest.metadata.time_signature;
    match full_graph.map(crate::types::CompiledGraph::meter) {
        Some((g_num, g_den)) if (g_num, g_den) != (4, 4) => (g_num.max(1), g_den.max(1)),
        _ if manifest_ts.0 >= 1 && manifest_ts.1 >= 1 => manifest_ts,
        Some((g_num, g_den)) => (g_num.max(1), g_den.max(1)),
        None => (4, 4),
    }
}

pub(super) fn find_mix_row_in_source(source: &str, channel: &str) -> Option<crate::ast::MixRow> {
    if !source.contains("mix") {
        return None;
    }
    let prog = crate::parser::parse_script_lenient(source);
    let mut matched = None;
    for stmt in prog.body {
        if let crate::ast::Statement::Mix(mb) = stmt {
            for row in mb.rows {
                if row.target.eq_ignore_ascii_case(channel) {
                    matched = Some(row);
                }
            }
        }
    }
    matched
}

pub(super) fn resolve_track_als_mix_state(
    workspace: &TonaWorkspace,
    track: &crate::workspace::manifest::TrackManifestEntry,
    track_src: &str,
) -> (f32, f32, bool, bool) {
    let mix_row = find_mix_row_in_source(track_src, &track.id)
        .or_else(|| find_mix_row_in_source(&workspace.master_source, &track.id));
    let Some(row) = mix_row else {
        return (track.volume_db, track.pan, track.is_muted, track.is_soloed);
    };
    let vol_db = match row.gain_db {
        Some(db) if track.volume_db.abs() > 1.0e-4 && db.abs() <= 1.0e-4 => track.volume_db,
        Some(db) => db as f32,
        None => track.volume_db,
    };
    let pan = match row.pan() {
        Some(p) if track.pan.abs() > 1.0e-4 && p.abs() <= 1.0e-4 => track.pan,
        Some(p) => p as f32,
        None => track.pan,
    };
    let is_muted = track.is_muted || row.is_muted();
    (vol_db, pan, is_muted, track.is_soloed)
}

pub(super) fn gm_drum_note_for_voice(target_id: &str) -> Option<u8> {
    let bare = target_id
        .rsplit_once("__")
        .map_or(target_id, |(_, suffix)| suffix)
        .to_ascii_lowercase();
    match bare.as_str() {
        "kick" | "bd" | "bass_drum" => Some(36),
        "rim" | "rimshot" => Some(37),
        "snare" | "sd" | "snare_drum" => Some(38),
        "clap" | "cp" | "handclap" => Some(39),
        "hihat" | "hat" | "hh" | "ch" | "closed_hat" | "hat_closed" | "hihat_closed" => Some(42),
        "tom" | "low_tom" | "lt" | "tom_lo" => Some(45),
        "open_hat" | "openhat" | "oh" | "hat_open" | "hihat_open" => Some(46),
        "mid_tom" | "mt" | "tom_mid" => Some(47),
        "crash" | "cymbal" => Some(49),
        "high_tom" | "ht" | "tom_hi" => Some(50),
        "ride" | "ride_cymbal" => Some(51),
        "cowbell" | "cb" => Some(56),
        "perc" | "shaker" | "maraca" | "maracas" => Some(70),
        _ => None,
    }
}

fn parse_chord_note_value(val: &serde_json::Value) -> Option<u8> {
    if let Some(num) = val.as_f64()
        && num.is_finite()
    {
        return Some(num.round().clamp(0.0, 127.0) as u8);
    }
    let text = val.as_str()?;
    crate::theory::parse_note(text).map(|parsed| parsed.midi.round().clamp(0.0, 127.0) as u8)
}

fn append_notes_from_scheduled_events(
    evs: &[crate::types::ScheduledEvent],
    track_filter: Option<(&str, &str)>,
    out: &mut Vec<(f64, f64, u8, u8)>,
) {
    for ev in evs {
        if let Some((track_id, ns_prefix)) = track_filter
            && ev.target_id != track_id
            && !ev.target_id.starts_with(ns_prefix)
        {
            continue;
        }
        let start_beat = if ev.time_in_beats.is_finite() {
            ev.time_in_beats.max(0.0)
        } else {
            continue;
        };
        let vel_norm = ev
            .params
            .get(crate::types::constants::PARAM_VELOCITY)
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.8);
        let vel_u8 = (vel_norm * 127.0).round().clamp(1.0, 127.0) as u8;

        if ev.event_type == crate::types::constants::EVENT_NOTE_ON {
            let dur_beats = ev
                .params
                .get(crate::types::constants::PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .filter(|d| d.is_finite())
                .unwrap_or(0.25)
                .max(0.0625);
            let midi_note = ev
                .params
                .get(crate::types::constants::PARAM_NOTE)
                .and_then(parse_chord_note_value)
                .or_else(|| gm_drum_note_for_voice(&ev.target_id))
                .unwrap_or(60);
            out.push((start_beat, dur_beats, midi_note, vel_u8));
        } else if ev.event_type == EVENT_PLAY_CHORD || ev.event_type == EVENT_CHORDS {
            let dur_beats = ev
                .params
                .get(crate::types::constants::PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .filter(|d| d.is_finite())
                .unwrap_or(1.0)
                .max(0.0625);
            if let Some(arr) = ev
                .params
                .get(PARAM_NOTES)
                .and_then(serde_json::Value::as_array)
            {
                for item in arr {
                    if let Some(midi_note) = parse_chord_note_value(item) {
                        out.push((start_beat, dur_beats, midi_note, vel_u8));
                    }
                }
            }
        }
    }
}

fn collect_standalone_harmony_track_notes(
    workspace: &TonaWorkspace,
    track_src: &str,
) -> Vec<(f64, f64, u8, u8)> {
    let stripped = strip_comments_and_strings(track_src);
    if !stripped.contains("harmony") {
        return Vec::new();
    }
    let master_lens = crate::lens::extract_document_lens(&workspace.master_source);
    let mut probe_src = format!(
        "{}\n{track_src}\n{HARMONY_EXPORT_PROBE_ID} = PolySynth()\n",
        workspace.master_source
    );
    if master_lens.sections.is_empty() {
        push_fmt(
            &mut probe_src,
            format_args!("{HARMONY_EXPORT_PROBE_ID} harmony\n"),
        );
    } else {
        for sec in &master_lens.sections {
            push_fmt(
                &mut probe_src,
                format_args!(
                    "#{} {{\n    {HARMONY_EXPORT_PROBE_ID} harmony\n}}\n",
                    sec.name
                ),
            );
        }
    }
    let mut out = Vec::new();
    if let Some(graph) = crate::compile(&probe_src).graph {
        let probe_prefix = format!("{HARMONY_EXPORT_PROBE_ID}__");
        append_notes_from_scheduled_events(
            &graph.events,
            Some((HARMONY_EXPORT_PROBE_ID, &probe_prefix)),
            &mut out,
        );
    }
    out
}

/// Collects `(start_beat, dur_beats, midi_note, vel_u8)` events for `track_id` from the compiled
/// workspace graph, isolated track compile, harmony timeline, or document melodic-sequence lens.
pub(super) fn collect_track_scheduled_notes(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
    track_id: &str,
) -> Vec<(f64, f64, u8, u8)> {
    let mut notes = Vec::new();
    let ns_prefix = format!("{track_id}__");

    if let Some(graph) = full_graph {
        append_notes_from_scheduled_events(&graph.events, Some((track_id, &ns_prefix)), &mut notes);
    }
    if notes.is_empty() {
        match workspace.compile_isolated_track(track_id) {
            Ok(graph) => append_notes_from_scheduled_events(&graph.events, None, &mut notes),
            Err(err) => {
                tracing::debug!(
                    track_id,
                    diagnostic_count = err.len(),
                    "Isolated track compile failed during MIDI/ALS note extraction; falling back to lens"
                );
            }
        }
    }
    if notes.is_empty()
        && let Some(src) = workspace.track_sources.get(track_id)
    {
        notes = collect_standalone_harmony_track_notes(workspace, src);
    }
    if notes.is_empty()
        && let Some(src) = workspace.track_sources.get(track_id)
    {
        let lens = crate::lens::extract_document_lens(src);
        for seq in &lens.melodic_sequences {
            for step in &seq.steps {
                for pitch in &step.pitches {
                    let start_beat = (step.step_index as f64) * seq.step_duration_beats
                        + f64::from(pitch.effective_nudge(step.nudge_beats));
                    let dur_beats = (f64::from(pitch.effective_duration(step.duration_steps))
                        * seq.step_duration_beats)
                        .max(0.125);
                    let vel_u8 = (f64::from(pitch.effective_velocity(step.velocity)) * 127.0)
                        .round()
                        .clamp(1.0, 127.0) as u8;
                    notes.push((start_beat.max(0.0), dur_beats, pitch.midi, vel_u8));
                }
            }
        }
    }
    notes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    notes
}

fn is_drum_module_type(module_type: &str) -> bool {
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(module_type);
    canonical.eq_ignore_ascii_case(crate::types::constants::MODULE_DRUM_MACHINE)
        || crate::lens::devices::classify_module_category(&canonical) == "Drum"
}

pub(super) fn is_drum_workspace_track(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
    track_id: &str,
) -> bool {
    let ns_prefix = format!("{track_id}__");
    if let Some(graph) = full_graph {
        if let Some(primary) = graph.nodes.get(track_id) {
            return is_drum_module_type(&primary.module_type);
        }
        let mut saw_drum = false;
        let mut saw_melodic = false;
        for (node_name, node_cfg) in &graph.nodes {
            if !node_name.starts_with(&ns_prefix) {
                continue;
            }
            if is_drum_module_type(&node_cfg.module_type)
                || gm_drum_note_for_voice(node_name).is_some()
            {
                saw_drum = true;
            } else {
                let cat = crate::lens::devices::classify_module_category(&node_cfg.module_type);
                if matches!(cat, "Synth" | "Sampler" | "Keys" | "Strings" | "Vocal") {
                    saw_melodic = true;
                }
            }
        }
        if saw_drum && !saw_melodic {
            return true;
        }
        if saw_melodic {
            return false;
        }
    }
    if gm_drum_note_for_voice(track_id).is_some() {
        return true;
    }
    if let Some(src) = workspace.track_sources.get(track_id) {
        let code = strip_comments_and_strings(src);
        if contains_ident_call(&code, "Drum")
            || contains_ident_call(&code, "DrumMachine")
            || contains_ident_call(&code, "DrumSynth")
            || contains_ident_call(&code, "DrumKit")
            || contains_ident_call(&code, "Kit")
        {
            return true;
        }
        let lens = crate::lens::extract_document_lens(src);
        if !lens.drum_patterns.is_empty() && lens.melodic_sequences.is_empty() {
            return true;
        }
    }
    false
}

fn format_nudge_suffix(nudge_beats: f64) -> String {
    let rounded = (nudge_beats * 1000.0).round() / 1000.0;
    if rounded.abs() < 0.005 {
        return String::new();
    }
    let raw = format!("{rounded:.3}");
    let clean = raw.trim_end_matches('0').trim_end_matches('.');
    format!("(nudge: {clean})")
}

/// Formats quantized `(start_step, dur_steps, midi_note, vel_u8)` events onto a canonical
/// `SPEC.md` 16th-note step grid (`_` rests, `:N` multi-step durations, `<...>` chord clusters).
#[must_use]
pub(crate) fn format_quantized_16th_step_grid(
    events: &[(usize, usize, u8, u8)],
    total_steps: usize,
) -> String {
    let with_nudges: Vec<(usize, usize, u8, u8, f64)> = events
        .iter()
        .map(|&(s, d, n, v)| (s, d, n, v, 0.0))
        .collect();
    format_quantized_step_grid_with_nudges(&with_nudges, total_steps, STEPS_PER_BAR_4_4)
}

pub(super) fn format_quantized_step_grid_with_nudges(
    events: &[(usize, usize, u8, u8, f64)],
    total_steps: usize,
    steps_per_bar: usize,
) -> String {
    let bar_len = steps_per_bar.max(1);
    let capped_steps = total_steps.min(MAX_MIDI_IMPORT_STEPS);
    let mut by_step: BTreeMap<usize, Vec<(u8, u8, usize, f64)>> = BTreeMap::new();
    for &(start_step, dur_steps, midi_note, vel_u8, nudge_beats) in events {
        if start_step >= capped_steps {
            continue;
        }
        let group = by_step.entry(start_step).or_default();
        if let Some(existing) = group.iter_mut().find(|g| g.0 == midi_note) {
            existing.1 = existing.1.max(vel_u8);
            existing.2 = existing.2.max(dur_steps.max(1));
        } else {
            group.push((midi_note, vel_u8, dur_steps.max(1), nudge_beats));
        }
    }
    for group in by_step.values_mut() {
        group.sort_by_key(|g| g.0);
    }

    let mut tokens: Vec<String> = Vec::with_capacity(capped_steps.min(1024));
    let mut cursor = 0usize;
    while cursor < capped_steps {
        if cursor > 0 && cursor.is_multiple_of(bar_len) {
            tokens.push(String::from("|"));
        }
        let bar_end = ((cursor / bar_len) + 1) * bar_len;
        if let Some(group) = by_step.get(&cursor) {
            let next_onset = by_step
                .range((cursor + 1)..)
                .next()
                .map_or(capped_steps, |(&s, _)| s);
            let max_dur = group.iter().map(|g| g.2).max().unwrap_or(1);
            let max_non_overlapping = next_onset
                .saturating_sub(cursor)
                .min(capped_steps.saturating_sub(cursor))
                .max(1);
            let step_advance = max_dur
                .min(max_non_overlapping)
                .min(bar_end.saturating_sub(cursor))
                .max(1);
            let has_distinct_poly_durs = group.len() > 1 && group.iter().any(|g| g.2 != group[0].2);
            if group.len() == 1 {
                let (midi_note, vel_u8, raw_dur, nudge) = group[0];
                let pc = (midi_note % 12) as usize;
                let oct = i32::from(midi_note / 12) - 1;
                let vel_norm = (f64::from(vel_u8) / 127.0).clamp(0.05, 1.0);
                let nudge_s = format_nudge_suffix(nudge);
                // Preserve full cross-bar (e.g. CC64 sustain) note durations up to `next_onset`.
                let eff_dur = raw_dur.min(max_non_overlapping).max(1);
                if eff_dur > 1 {
                    tokens.push(format!(
                        "{}{}:{eff_dur}@{vel_norm:.2}{nudge_s}",
                        NOTE_NAMES[pc], oct
                    ));
                } else {
                    tokens.push(format!("{}{}@{vel_norm:.2}{nudge_s}", NOTE_NAMES[pc], oct));
                }
                cursor += eff_dur;
            } else {
                let chord_dur = max_dur.min(max_non_overlapping).max(1);
                let members: Vec<String> = group
                    .iter()
                    .map(|&(midi_note, vel_u8, note_dur, nudge)| {
                        let pc = (midi_note % 12) as usize;
                        let oct = i32::from(midi_note / 12) - 1;
                        let vel_norm = (f64::from(vel_u8) / 127.0).clamp(0.05, 1.0);
                        let nudge_s = format_nudge_suffix(nudge);
                        if has_distinct_poly_durs && note_dur > 1 {
                            format!(
                                "{}{}:{note_dur}@{vel_norm:.2}{nudge_s}",
                                NOTE_NAMES[pc], oct
                            )
                        } else {
                            format!("{}{}@{vel_norm:.2}{nudge_s}", NOTE_NAMES[pc], oct)
                        }
                    })
                    .collect();
                if !has_distinct_poly_durs && chord_dur > 1 {
                    tokens.push(format!("<{}>:{chord_dur}", members.join(" ")));
                } else if !has_distinct_poly_durs && step_advance > 1 {
                    tokens.push(format!("<{}>:{step_advance}", members.join(" ")));
                } else {
                    tokens.push(format!("<{}>", members.join(" ")));
                }
                cursor += if has_distinct_poly_durs { 1 } else { chord_dur };
            }
        } else {
            tokens.push(String::from("_"));
            cursor += 1;
        }
    }
    tokens.join(" ")
}

/// Exports a [`TonaWorkspace`] to a Gzip-compressed Live 12 `.als` container (`[0x1F, 0x8B, ...]`).
#[must_use]
pub fn export_workspace_to_ableton_als_bytes(workspace: &TonaWorkspace) -> Vec<u8> {
    let xml = export_workspace_to_ableton_als_xml(workspace);
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    if let Err(err) = encoder.write_all(xml.as_bytes()) {
        audio_engine::logging::warn!("Failed to write .als XML to GzEncoder: {err}");
    }
    match encoder.finish() {
        Ok(bytes) => bytes,
        Err(err) => {
            audio_engine::logging::warn!("Failed to finish GzEncoder for .als export: {err}");
            Vec::new()
        }
    }
}

/// Decompresses a Gzip-compressed Live `.als` byte slice back into UTF-8 XML, enforcing
/// [`MAX_ALS_XML_BYTES`] against decompression bombs.
///
/// # Errors
///
/// Returns an error string if the Gzip magic header is missing, decompression fails, the XML
/// exceeds [`MAX_ALS_XML_BYTES`], or the payload is invalid UTF-8.
pub fn decompress_ableton_als_bytes(als_bytes: &[u8]) -> Result<String, String> {
    if als_bytes.len() < 2 || als_bytes[0..2] != ABLETON_ALS_GZIP_MAGIC {
        return Err(String::from(
            "Invalid Ableton .als Gzip magic header (expected [0x1F, 0x8B])",
        ));
    }
    let decoder = GzDecoder::new(als_bytes);
    let cap_limit = (MAX_ALS_XML_BYTES as u64).saturating_add(1);
    let mut raw = Vec::new();
    decoder
        .take(cap_limit)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed to decompress Ableton .als Gzip stream: {e}"))?;
    if raw.len() > MAX_ALS_XML_BYTES {
        return Err(format!(
            "Decompressed Ableton .als XML exceeds maximum allowed size of {MAX_ALS_XML_BYTES} bytes"
        ));
    }
    String::from_utf8(raw).map_err(|e| format!("Invalid UTF-8 in Ableton .als XML: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{midi_smf::beat_to_midi_tick, *};
    use crate::workspace::render_workspace_stems_parallel;

    #[test]
    fn test_midi_smf_export_and_import_preserves_actual_track_notes_and_velocities() {
        let mut ws = TonaWorkspace::new_starter("MIDI Fidelity Test", 128.0);
        ws.master_source = String::from(
            "bpm: 128\nroot: C3\nscale: #minor\n\n#main 1bar { }\n\nsong {\n    #main\n}\n",
        );
        ws.upsert_track_with_path(
            "lead",
            "Lead",
            "#00E5FF",
            "tracks/lead.tona",
            "lead = PolySynth(waveform: #saw)\n\nmix {\n    lead  0db\n}\n\n#main {\n    lead [F3:4@0.9 Ab3:4@0.75 C4:4@1 Eb4:4@0.8]\n}\n",
        );
        ws.upsert_track_with_path(
            "bass",
            "Bass",
            "#7C4DFF",
            "tracks/bass.tona",
            "bass = Synth(waveform: #saw)\n\nmix {\n    bass  0db\n}\n\n#main {\n    bass [F1:8@0.95 C2:8@0.85]\n}\n",
        );

        let smf_bytes = export_workspace_to_midi_smf(&ws);
        assert_eq!(&smf_bytes[0..4], b"MThd");

        let imported =
            import_midi_smf_to_workspace(&smf_bytes).expect("Round-trip import .mid bytes");
        assert!((imported.manifest.metadata.bpm - 128.0).abs() < 0.2);
        assert_eq!(imported.manifest.tracks.len(), 2);

        let compiled = imported.compile_full_workspace();
        assert!(
            compiled.diagnostics.is_empty(),
            "Imported MIDI workspace must compile with 0 diagnostics, got: {:?}",
            compiled.diagnostics
        );

        let lead_src = imported
            .get_track_source("lead")
            .expect("Imported lead track");
        assert!(
            lead_src.contains("F3:4@0.9")
                && lead_src.contains("Ab3:4@0.75")
                && lead_src.contains("Eb4:4@0.8"),
            "Expected quantized 16th-step notes in imported lead track, got: {lead_src}"
        );
        let bass_src = imported
            .get_track_source("bass")
            .expect("Imported bass track");
        assert!(
            bass_src.contains("F1:8@") && bass_src.contains("C2:8@") && !bass_src.contains("C4"),
            "Non-C4 bass track must preserve quantized F1:8/C2:8: {bass_src}"
        );
    }

    #[test]
    fn test_ableton_als_export_reflects_real_workspace_sections_and_audio_clip_warp_markers() {
        let mut ws = TonaWorkspace::new_starter("ALS Fidelity Test", 125.0);
        ws.master_source = String::from(
            "bpm: 125\nroot: C3\nscale: #minor\n\n#verse 8bars { }\n#chorus 8bars { }\n\nsong {\n    #verse\n    #chorus\n}\n",
        );
        ws.upsert_track_with_path(
            "vox_audio",
            "Vocal Clip",
            "#FF007F",
            "tracks/vox_audio.tona",
            "// markers: [(0.0: 0.0), (0.920: 2.0), (1.920: 4.0)]\nvox_audio = Audio(warp: #complex)\n\nmix {\n    vox_audio  0db\n}\n\nsong {\n    vox_audio  1  \"vox.wav\"  dur: 2bars\n}\n",
        );

        let als_bytes = export_workspace_to_ableton_als_bytes(&ws);
        let xml = decompress_ableton_als_bytes(&als_bytes).expect("Decompress .als");
        assert!(
            xml.contains("<Name Value=\"verse\" />") && xml.contains("<Name Value=\"chorus\" />")
        );
        assert!(!xml.contains("<Name Value=\"Intro\" />"));
        assert!(
            xml.contains("<AudioTrack Id=\"0\">")
                && xml.contains("SecTime=\"0.920\" BeatTime=\"2.000\"")
                && xml.contains("SecTime=\"1.920\" BeatTime=\"4.000\"")
        );
    }

    #[test]
    fn test_parallel_stem_bouncer_genuine_engine_pre_master_null_test_with_return_busses() {
        let mut ws = TonaWorkspace::new_starter("Genuine Pre-Master Null Test", 128.0);
        ws.master_source = String::from(
            "bpm: 128\nroot: C3\nscale: #minor\n\nshared_reverb = Reverb(room: 0.85, decay: 2.2s, mix: 1)\nshared_reverb -> out\n\n#main 2bars { }\n\nsong {\n    #main\n}\n",
        );
        ws.upsert_track_with_path(
            "drums",
            "Drums",
            "#F43F5E",
            "tracks/drums.tona",
            "drums = Synth(waveform: #sine, gain: 0.85, attack: 1ms, decay: 160ms, sustain: 0, release: 40ms)\n\nmix {\n    drums  0db\n}\n\n#main {\n    drums [C1:2beats C1:2beats | C1:2beats C1:2beats]\n}\n",
        );
        ws.upsert_track_with_path(
            "bass",
            "Bass",
            "#2DD4BF",
            "tracks/bass.tona",
            "bass = Synth(waveform: #saw, gain: 0.65, attack: 2ms, sustain: 0.9)\ncomp = Compressor(thresh: -28db, ratio: 10, attack: 1ms, release: 80ms)\n\ndrums -> comp.sidechain\nbass -> comp -> out\n\nmix {\n    comp  0db  shared_reverb: 0db\n}\n\n#main {\n    bass [C2:2beats Eb2:2beats | G2:2beats Bb2:2beats]\n}\n",
        );

        let (stems, (pre_master_l, pre_master_r)) =
            render_workspace_stems_parallel(&ws, 0.25, 44_100.0)
                .expect("Parallel stem render with return bus");

        assert!(
            stems.contains_key("drums")
                && stems.contains_key("bass")
                && stems.contains_key("shared_reverb")
        );

        let mut max_err = 0.0_f32;
        let mut max_sig = 0.0_f32;
        for i in 0..pre_master_l.len() {
            let sum_l: f32 = stems.values().map(|(l, _)| l[i]).sum();
            let sum_r: f32 = stems.values().map(|(_, r)| r[i]).sum();
            max_err = max_err
                .max((sum_l - pre_master_l[i]).abs())
                .max((sum_r - pre_master_r[i]).abs());
            max_sig = max_sig
                .max(pre_master_l[i].abs())
                .max(pre_master_r[i].abs());
        }
        assert!(max_sig > 1e-3);
        let err_db = 20.0 * f64::from(max_err.max(1e-12)).log10();
        assert!(err_db < -90.0, "got {err_db:.2} dBFS (max_err={max_err})");
    }

    #[test]
    fn beat_to_midi_tick_saturates_without_overflow() {
        let on_tick = beat_to_midi_tick(f64::from(u32::MAX));
        assert_eq!(on_tick, u32::MAX);
        assert_eq!(on_tick.saturating_add(1), u32::MAX);
    }
}
