//! Surgical Parameter, Device, Envelope, and Scale Mutators for Track Stems (`Track S.2` / `M9.6` / `M13.4`).

use alloc::{format, string::String, vec::Vec};

use super::{StatementMergeKey, extract_document_lens, parse_scoped_statements_and_sections};
use crate::lens::{
    device_args::{ArgValue, format_arg_value, list_device_calls, set_device_arg},
    module_params::ParamValueUnit,
};

pub(super) fn unwrap_surgical_or_source(
    res: Result<super::super::SurgicalEditResult, String>,
    source: &str,
) -> String {
    match res {
        Ok(r) => r.new_source,
        Err(_err) => String::from(source),
    }
}

fn format_unit_num(value: f64, unit: ParamValueUnit, fallback: &str) -> String {
    match format_arg_value(&ArgValue::Number { value, unit }) {
        Ok(s) => s,
        Err(_err) => String::from(fallback),
    }
}

pub(super) fn format_plain(value: f64) -> String {
    format_unit_num(
        (value * 10000.0).round() / 10000.0,
        ParamValueUnit::Plain,
        "0",
    )
}

pub(super) fn format_hz(value: f64) -> String {
    format_unit_num(value.round(), ParamValueUnit::Hertz, "440hz")
}

pub(super) fn format_ms(value: f64) -> String {
    format_unit_num(
        (value * 100.0).round() / 100.0,
        ParamValueUnit::Milliseconds,
        "0ms",
    )
}

fn format_sec(value: f64) -> String {
    format!("{}s", format_plain((value * 100.0).round() / 100.0))
}

fn format_db(value: f64) -> String {
    format_unit_num(
        (value * 10.0).round() / 10.0,
        ParamValueUnit::Decibels,
        "0db",
    )
}

fn find_top_level_routing_or_post_decl_byte(source: &str) -> Option<usize> {
    let mut scan = super::super::mix::TopLevelScanState::default();
    let mut offset = 0usize;
    for raw_line in source.split_inclusive('\n') {
        if scan.is_top_level() {
            if super::super::mix::TopLevelScanState::is_top_level_routing_or_block_line(
                raw_line, true,
            ) {
                return Some(offset);
            }
            // Standalone top-level `<ident>.<method>(...)` statements belong to CanonicalGroup::Other
            // (after TracksBusesReturns), so insert declarations before them too.
            let (code_raw, _) = crate::formatter::split_code_and_comment(raw_line.trim());
            let code = code_raw.trim();
            if !code.is_empty()
                && !code.starts_with('.')
                && !code.contains('=')
                && let Some((lhs, rest)) = code.split_once('.')
                && !lhs.is_empty()
                && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && rest.contains('(')
            {
                return Some(offset);
            }
        }
        scan.advance_line(raw_line);
        offset += raw_line.len();
    }
    None
}

pub(crate) fn insert_top_level_declaration_before_blocks(source: &str, decl_line: &str) -> String {
    let was_canonical = crate::formatter::tona_fmt(source) == source;
    let routing_or_block_start = find_top_level_routing_or_post_decl_byte(source);
    let mix_start = super::super::mix::find_mix_block_span(source).map(|(s, _)| s);
    let (_, sections) = parse_scoped_statements_and_sections(source);
    let sec_start = sections.first().map(|s| s.header_start_byte);
    let song_start = super::super::workspace::find_song_block_span(source).map(|(s, _)| s);
    let inserted = if let Some(pos) = [routing_or_block_start, mix_start, sec_start, song_start]
        .into_iter()
        .flatten()
        .min()
    {
        let prefix = &source[..pos];
        let leading = if prefix.ends_with("\n\n") || prefix.is_empty() {
            ""
        } else if prefix.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let replacement = format!("{leading}{decl_line}\n\n");
        unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(source, pos, pos, replacement),
            source,
        )
    } else {
        let trimmed = source.trim_end_matches('\n');
        if trimmed.is_empty() {
            format!("{decl_line}\n")
        } else {
            format!("{trimmed}\n\n{decl_line}\n")
        }
    };
    if was_canonical {
        crate::formatter::tona_fmt(&inserted)
    } else {
        inserted
    }
}

fn has_track_method_call(source: &str, clean_track: &str, clean_method: &str) -> bool {
    let (stmts, _) = parse_scoped_statements_and_sections(source);
    let call_prefix = format!("{clean_track}.{clean_method}(");
    stmts.iter().any(|s| {
        matches!(
            &s.key,
            StatementMergeKey::MethodCall { target, method, .. }
                if (target == clean_track && method == clean_method)
                    || (clean_track == format!("{target}.{method}")
                        && s.raw_text.trim_start().starts_with(&call_prefix))
        )
    })
}

fn apply_device_args_at_slot(
    source: &str,
    track: &str,
    slot: usize,
    updates: &[(&str, ArgValue)],
) -> Option<String> {
    let mut working = String::from(source);
    for (param, val) in updates {
        let Ok(edit) = set_device_arg(&working, track, slot, param, val) else {
            return None;
        };
        working = edit.new_source;
    }
    Some(working)
}

/// Surgically updates `root: <root>` and `scale: #<scale>` in `source` using [`crate::lexer::Lexer`] token spans.
#[must_use]
pub fn update_scale_in_source(source: &str, root: &str, scale: &str) -> String {
    let clean_root = root.trim().trim_start_matches('#');
    let clean_scale = scale.trim().trim_start_matches('#');
    let new_root_stmt = format!("root: {clean_root}");
    let new_scale_stmt = format!("scale: #{clean_scale}");

    let (stmts, _) = parse_scoped_statements_and_sections(source);
    let root_span = stmts.iter().find_map(|s| match &s.key {
        StatementMergeKey::Header { name } if name == "root" => Some(s.span.clone()),
        _ => None,
    });
    let scale_span = stmts.iter().find_map(|s| match &s.key {
        StatementMergeKey::Header { name } if name == "scale" => Some(s.span.clone()),
        _ => None,
    });

    let mut working = String::from(source);
    let mut edits = Vec::new();
    if let Some(ref span) = root_span {
        edits.push((span.start_byte, span.end_byte, new_root_stmt.clone()));
    }
    if let Some(ref span) = scale_span {
        edits.push((span.start_byte, span.end_byte, new_scale_stmt.clone()));
    }
    edits.sort_by_key(|a| core::cmp::Reverse(a.0));
    for (start, end, replacement) in edits {
        if start <= end
            && end <= working.len()
            && working.is_char_boundary(start)
            && working.is_char_boundary(end)
        {
            working.replace_range(start..end, &replacement);
        }
    }

    let mut prefix_lines = Vec::new();
    if root_span.is_none() {
        prefix_lines.push(new_root_stmt);
    }
    if scale_span.is_none() {
        prefix_lines.push(new_scale_stmt);
    }
    if !prefix_lines.is_empty() {
        let prefix = format!("{}\n", prefix_lines.join("\n"));
        working.insert_str(0, &prefix);
    }
    working
}

pub(super) fn upsert_track_method_line(
    source: &str,
    track_id: &str,
    method_name: &str,
    args_text: &str,
) -> String {
    let (clean_track, clean_method, clean_args) =
        (track_id.trim(), method_name.trim(), args_text.trim());
    if clean_track.is_empty() || clean_method.is_empty() {
        return String::from(source);
    }
    let target_line = if clean_method == "macro_rack" {
        format!("{clean_track}_rack = MacroRack({clean_args})")
    } else {
        format!("{clean_track}.{clean_method}({clean_args})")
    };
    let (stmts, _) = parse_scoped_statements_and_sections(source);
    let matched = if clean_method == "macro_rack" {
        let rack_ident = format!("{clean_track}_rack");
        stmts.iter().rfind(|s| {
            matches!(&s.key, StatementMergeKey::Declaration { ident, .. } if ident == &rack_ident)
        })
    } else {
        let call_prefix = format!("{clean_track}.{clean_method}(");
        stmts.iter().rfind(|s| {
            matches!(
                &s.key,
                StatementMergeKey::MethodCall { target, method, .. }
                    if (target == clean_track && method == clean_method)
                        || (clean_track == format!("{target}.{method}")
                            && s.raw_text.trim_start().starts_with(&call_prefix))
            )
        })
    };
    if let Some(stmt) = matched {
        let replaced = unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(
                source,
                stmt.span.start_byte,
                stmt.span.end_byte,
                target_line,
            ),
            source,
        );
        return crate::formatter::tona_fmt(&replaced);
    }
    if clean_method == "macro_rack" {
        return insert_top_level_declaration_before_blocks(source, &target_line);
    }
    // SPEC §18 / §19.1: the studio formats every statement it writes, so the appended statement
    // lands in the canonical block layout (`tona_fmt(out) == out`) rather than as a raw EOF line.
    let trimmed = source.trim_end_matches('\n');
    let appended = if trimmed.is_empty() {
        format!("{target_line}\n")
    } else {
        format!("{trimmed}\n{target_line}\n")
    };
    crate::formatter::tona_fmt(&appended)
}

const fn num_arg(value: f64, unit: ParamValueUnit) -> ArgValue {
    ArgValue::Number { value, unit }
}

/// Surgically updates ADSR parameters on `track_id` in `source`.
#[must_use]
pub fn set_track_adsr_in_source(
    source: &str,
    track_id: &str,
    attack_ms: u32,
    decay_ms: u32,
    sustain: f64,
    release_ms: u32,
) -> String {
    let clean_track = track_id.trim();
    let sustain_rounded = (sustain * 100.0).round() / 100.0;
    if !clean_track.is_empty() && !has_track_method_call(source, clean_track, "adsr") {
        let updates = [
            (
                "attack",
                num_arg(f64::from(attack_ms), ParamValueUnit::Milliseconds),
            ),
            (
                "decay",
                num_arg(f64::from(decay_ms), ParamValueUnit::Milliseconds),
            ),
            ("sustain", num_arg(sustain_rounded, ParamValueUnit::Plain)),
            (
                "release",
                num_arg(f64::from(release_ms), ParamValueUnit::Milliseconds),
            ),
        ];
        if let Some(updated) = apply_device_args_at_slot(source, clean_track, 0, &updates) {
            return updated;
        }
    }
    let args = format!(
        "attack: {}, decay: {}, sustain: {}, release: {}",
        format_ms(f64::from(attack_ms)),
        format_ms(f64::from(decay_ms)),
        format_plain(sustain_rounded),
        format_ms(f64::from(release_ms)),
    );
    upsert_track_method_line(source, track_id, "adsr", &args)
}

fn try_update_fx_slot_args(
    source: &str,
    clean_track: &str,
    method: &str,
    predicate: impl Fn(&crate::lens::device_args::DeviceCall) -> bool,
    updates: &[(&str, ArgValue)],
) -> Option<String> {
    if clean_track.is_empty() || has_track_method_call(source, clean_track, method) {
        return None;
    }
    match list_device_calls(source, clean_track) {
        Ok(calls) => calls
            .iter()
            .find(|c| c.slot > 0 && predicate(c))
            .and_then(|call| apply_device_args_at_slot(source, clean_track, call.slot, updates)),
        Err(err) => {
            tracing::debug!(
                track_id = clean_track,
                method,
                error = %err,
                "Device chain lookup skipped"
            );
            None
        }
    }
}

/// Surgically updates `low_freq` and `low_gain` on `track_id`'s `.eq(...)` device slot when present,
/// or updates/appends `<track_id>.eq(low_freq: <freq>, low_gain: <gain>.db)`.
#[must_use]
pub fn set_track_eq_low_shelf_in_source(
    source: &str,
    track_id: &str,
    freq_hz: f64,
    gain_db: f64,
) -> String {
    let clean_track = track_id.trim();
    let freq_rounded = freq_hz.round();
    let gain_rounded = (gain_db * 10.0).round() / 10.0;
    let updates = [
        ("low_freq", num_arg(freq_rounded, ParamValueUnit::Hertz)),
        ("low_gain", num_arg(gain_rounded, ParamValueUnit::Decibels)),
    ];
    if let Some(updated) = try_update_fx_slot_args(
        source,
        clean_track,
        "eq",
        |c| c.callee.eq_ignore_ascii_case("eq") || c.canonical_module.eq_ignore_ascii_case("Eq"),
        &updates,
    ) {
        return updated;
    }
    let args = format!(
        "low_freq: {}, low_gain: {}",
        format_hz(freq_rounded),
        format_db(gain_rounded),
    );
    upsert_track_method_line(source, track_id, "eq", &args)
}

/// Surgically updates `cutoff` and `resonance` on `track_id`'s filter device slot when present,
/// or updates/appends `<track_id>.lpf(cutoff: <cutoff>, resonance: <resonance>)`.
#[must_use]
pub fn set_track_filter_cutoff_resonance_in_source(
    source: &str,
    track_id: &str,
    cutoff_hz: f64,
    resonance: f64,
) -> String {
    let clean_track = track_id.trim();
    let cutoff_rounded = cutoff_hz.round();
    let res_rounded = (resonance * 100.0).round() / 100.0;
    let updates = [
        ("cutoff", num_arg(cutoff_rounded, ParamValueUnit::Hertz)),
        ("resonance", num_arg(res_rounded, ParamValueUnit::Plain)),
    ];
    if let Some(updated) = try_update_fx_slot_args(
        source,
        clean_track,
        "lpf",
        |c| {
            matches!(
                c.callee.to_ascii_lowercase().as_str(),
                "lpf" | "hpf" | "bpf" | "filter" | "ladder"
            ) || matches!(
                c.canonical_module.as_str(),
                "LowPass" | "HighPass" | "BandPass" | "LadderFilter" | "ZdfFilter"
            )
        },
        &updates,
    ) {
        return updated;
    }
    let args = format!(
        "cutoff: {}, res: {}",
        format_hz(cutoff_rounded),
        format_plain(res_rounded),
    );
    upsert_track_method_line(source, track_id, "lpf", &args)
}

/// Surgically updates or appends `<track_id>.wavetable(morph: <morph>, drive: <drive>)`.
#[must_use]
pub fn set_track_wavetable_2d_in_source(
    source: &str,
    track_id: &str,
    morph: f64,
    drive: f64,
) -> String {
    let morph_rounded = (morph * 100.0).round() / 100.0;
    let drive_rounded = (drive * 100.0).round() / 100.0;
    upsert_track_method_line(
        source,
        track_id,
        "wavetable",
        &format!(
            "morph: {}, drive: {}",
            format_plain(morph_rounded),
            format_plain(drive_rounded)
        ),
    )
}

/// Surgically updates or appends `<track_id>.drive(<drive>)` for tracks whose
/// generator block declares no `drive:` value of its own.
#[must_use]
pub fn set_track_drive_in_source(source: &str, track_id: &str, drive: f64) -> String {
    const TRACK_DRIVE_MIN: f64 = 0.0;
    const TRACK_DRIVE_MAX: f64 = 10.0;
    const HUNDREDTHS_ROUND_SCALE: f64 = 100.0;

    let clamped = (drive.clamp(TRACK_DRIVE_MIN, TRACK_DRIVE_MAX) * HUNDREDTHS_ROUND_SCALE).round()
        / HUNDREDTHS_ROUND_SCALE;
    upsert_track_method_line(source, track_id, "drive", &format_plain(clamped))
}

/// Surgically updates `mix` and `decay` on `track_id`'s `.reverb` slot when present,
/// or updates/appends `<track_id>.reverb(mix: <mix>, decay: <decay>.s)`.
#[must_use]
pub fn set_track_reverb_2d_in_source(
    source: &str,
    track_id: &str,
    mix: f64,
    decay_sec: f64,
) -> String {
    let clean_track = track_id.trim();
    let mix_rounded = (mix * 100.0).round() / 100.0;
    let decay_rounded = (decay_sec * 100.0).round() / 100.0;
    let updates = [
        ("mix", num_arg(mix_rounded, ParamValueUnit::Plain)),
        ("decay", num_arg(decay_rounded, ParamValueUnit::Seconds)),
    ];
    if let Some(updated) = try_update_fx_slot_args(
        source,
        clean_track,
        "reverb",
        |c| {
            c.callee.eq_ignore_ascii_case("reverb")
                || c.canonical_module.eq_ignore_ascii_case("Reverb")
        },
        &updates,
    ) {
        return updated;
    }
    upsert_track_method_line(
        source,
        track_id,
        "reverb",
        &format!(
            "mix: {}, decay: {}",
            format_plain(mix_rounded),
            format_sec(decay_rounded)
        ),
    )
}

/// Surgically updates or appends `<track_id>.reverse()`.
#[must_use]
pub fn set_track_sample_reverse_in_source(source: &str, track_id: &str, reversed: bool) -> String {
    upsert_track_method_line(
        source,
        track_id,
        "reverse",
        if reversed { "" } else { "false" },
    )
}

/// Surgically updates or appends `<track_id>_rack = MacroRack(...)` for the selected routing mode.
#[must_use]
pub fn set_track_macro_rack_mode_in_source(source: &str, track_id: &str, mode: &str) -> String {
    let clean_mode = mode.trim().trim_start_matches('#');
    let args = match clean_mode {
        "ParallelSum" => String::from("chain_selector: 0"),
        "MidSideSplit" => String::from("chain_selector: 0.33"),
        "Multiband3WaySplit" => format!(
            "low_crossover: {}, high_crossover: {}, chain_selector: 0.67",
            format_hz(120.0),
            format_hz(2500.0)
        ),
        "ChainSelectorMorph" => String::from("chain_selector: 1"),
        _ => format!("mode: #{clean_mode}"),
    };
    upsert_track_method_line(source, track_id, "macro_rack", &args)
}

/// Structured breakpoint specification for canonical `song { <target> ... }` automation lanes.
#[derive(Debug, Clone, PartialEq)]
pub struct SongAutomationPointSpec {
    /// Timeline beat position (`0.0` = bar 1, beat 1).
    pub beat: f64,
    /// Domain value (Hz for frequency params, dB for gain/EQ params, BPM for `bpm`, scalar otherwise).
    pub value: f64,
    /// Optional explicit curve tag (`"#smooth"`, `"#lin"`, `"#exp"`, `"#step"`).
    pub curve_tag: Option<String>,
}

/// Extracts the active song meter's beats-per-bar from `source` (`meter: N/D`, defaulting to `4.0`).
#[must_use]
pub fn extract_meter_beats_per_bar(source: &str) -> f64 {
    for line in source.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("meter:")
            .or_else(|| trimmed.strip_prefix("time_signature:"));
        if let Some(raw) = rest {
            let token = raw.split_whitespace().next().unwrap_or("");
            if let Some((num_s, den_s)) = token.split_once('/')
                && let (Ok(num), Ok(den)) =
                    (num_s.trim().parse::<f64>(), den_s.trim().parse::<f64>())
                && num.is_finite()
                && den.is_finite()
                && num > 0.0
                && den > 0.0
            {
                return num * (4.0 / den);
            }
        }
    }
    4.0
}

/// Canonicalizes an automation target path (`"master.bpm"` / `"tempo"` -> `"bpm"`).
#[must_use]
pub fn canonical_automation_target(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("bpm")
        || trimmed.eq_ignore_ascii_case("tempo")
        || trimmed.eq_ignore_ascii_case("master.bpm")
        || trimmed.eq_ignore_ascii_case("master.tempo")
    {
        return String::from("bpm");
    }
    String::from(trimmed)
}

/// Normalizes an automation curve identifier into a canonical `Tona` curve tag.
#[must_use]
pub fn normalize_automation_curve_tag(raw: &str) -> &'static str {
    let clean = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    match clean.as_str() {
        "lin" | "linear" => "#lin",
        "exp" | "exponential" => "#exp",
        "step" | "hold" | "instant" => "#step",
        _ => "#smooth",
    }
}

fn format_song_automation_pos(
    beat: f64,
    meter_map: &super::super::workspace::LensMeterMap,
) -> String {
    let clamped = beat.max(0.0);
    let mut bar = meter_map.beats_to_song_time_pos(clamped).bar.max(1);
    while bar > 1 {
        let start = meter_map.pos_to_beats(&crate::ast::SongTimePos::bar(bar));
        if start <= clamped + 1.0e-4 {
            break;
        }
        bar -= 1;
    }
    let bar_start = meter_map.pos_to_beats(&crate::ast::SongTimePos::bar(bar));
    let safe_bpb = meter_map.bpb_at_beat(bar_start).max(0.25);
    let rem = (clamped - bar_start).max(0.0);
    let mut beat_zero = rem.floor() as u32;
    let mut frac = rem - f64::from(beat_zero);
    if frac >= 0.95 {
        beat_zero += 1;
        frac = 0.0;
        if f64::from(beat_zero) >= safe_bpb - 1e-4 {
            bar += 1;
            beat_zero = 0;
        }
    } else if f64::from(beat_zero) >= safe_bpb - 1e-4 {
        bar += 1;
        beat_zero = 0;
        frac = 0.0;
    }
    let beat_in_bar = beat_zero + 1;
    if frac <= 0.05 {
        if beat_in_bar == 1 {
            format!("{bar}")
        } else {
            format!("{bar}.{beat_in_bar}")
        }
    } else {
        format!(
            "{bar}.{beat_in_bar}+{}",
            format_plain((frac * 100.0).round() / 100.0)
        )
    }
}

fn format_hz_precise(val: f64) -> String {
    let clamped = val.clamp(20.0, 20_000.0);
    let rounded_2 = (clamped * 100.0).round() / 100.0;
    if (rounded_2 - rounded_2.round()).abs() < 1e-4 {
        format!("{}hz", rounded_2.round() as i64)
    } else {
        let s = format!("{rounded_2:.2}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}hz")
    }
}

fn format_automation_point_value(target_or_param: &str, val: f64) -> String {
    let leaf = target_or_param
        .trim()
        .rsplit('.')
        .next()
        .unwrap_or(target_or_param)
        .to_ascii_lowercase();
    match leaf.as_str() {
        "bpm" | "tempo" => {
            let clamped = val.clamp(20.0, 300.0);
            let rounded = (clamped * 10.0).round() / 10.0;
            if (rounded - rounded.round()).abs() < 1e-4 {
                format!("{}", rounded.round() as i64)
            } else {
                format!("{rounded:.1}")
            }
        }
        "cutoff" | "freq" | "low_freq" | "mid_freq" | "high_freq" => format_hz_precise(val),
        "volume" | "low_gain" | "mid_gain" | "high_gain" | "threshold" | "send_a_db"
        | "send_b_db" => format_db(val),
        "gain" => {
            if val < 0.0 || val > 1.0 {
                format_db(val)
            } else {
                format_plain((val * 100.0).round() / 100.0)
            }
        }
        "pan" => format_plain((val.clamp(-1.0, 1.0) * 100.0).round() / 100.0),
        _ => format_plain((val * 100.0).round() / 100.0),
    }
}

fn sync_top_level_bpm_header(source: &str, bpm: f64) -> String {
    let bpm_lit = format_automation_point_value("bpm", bpm);
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if !replaced && trimmed.starts_with("bpm:") {
            let indent = &line[..line.len() - trimmed.len()];
            lines.push(format!("{indent}bpm: {bpm_lit}"));
            replaced = true;
        } else {
            lines.push(String::from(line));
        }
    }
    if !replaced {
        return String::from(source);
    }
    let mut out = lines.join("\n");
    if source.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone)]
struct ParsedLanePoint {
    pos_text: String,
    beat: f64,
    value_raw: String,
    curve_tag: Option<String>,
}

fn format_song_time_pos_ast(pos: &crate::ast::SongTimePos) -> String {
    let mut out = match pos.beat {
        Some(b) => format!("{}.{b}", pos.bar),
        None => format!("{}", pos.bar),
    };
    if let Some(ref off) = pos.offset {
        let num = format_plain((off.value * 100.0).round() / 100.0);
        out.push('+');
        out.push_str(&num);
        if !off.unit.is_empty() && !off.unit.eq_ignore_ascii_case("beats") {
            out.push_str(&off.unit);
        }
    }
    out
}

fn extract_song_lane_points_from_ast(
    source: &str,
    target: &str,
    default_bpb: f64,
) -> (super::super::workspace::LensMeterMap, Vec<ParsedLanePoint>) {
    let program = match crate::parse_script(source) {
        Ok(prog) => prog,
        Err(err) => {
            tracing::debug!(error = %err, "Failed to parse script for song automation lane lookup");
            return (
                super::super::workspace::LensMeterMap::from_source_and_song(source, None),
                Vec::new(),
            );
        }
    };
    for stmt in &program.body {
        if let crate::ast::Statement::Song(sb) = stmt {
            let meter_map = super::super::workspace::LensMeterMap::from_rows(&sb.rows, default_bpb);
            for row in &sb.rows {
                if let crate::ast::SongRow::Automation(lane) = row
                    && lane.target.eq_ignore_ascii_case(target)
                {
                    let points = lane
                        .points
                        .iter()
                        .map(|p| ParsedLanePoint {
                            pos_text: format_song_time_pos_ast(&p.pos),
                            beat: meter_map.pos_to_beats(&p.pos),
                            value_raw: p.value.raw.clone(),
                            curve_tag: p
                                .curve
                                .as_ref()
                                .map(|c| String::from(normalize_automation_curve_tag(c))),
                        })
                        .collect();
                    return (meter_map, points);
                }
            }
            return (meter_map, Vec::new());
        }
    }
    (
        super::super::workspace::LensMeterMap::constant(default_bpb),
        Vec::new(),
    )
}

fn format_parsed_lane_row(target: &str, points: &[ParsedLanePoint]) -> String {
    let pts_str = points
        .iter()
        .map(|p| match &p.curve_tag {
            Some(c) if !c.is_empty() => format!("{}: {} {c}", p.pos_text, p.value_raw),
            _ => format!("{}: {}", p.pos_text, p.value_raw),
        })
        .collect::<Vec<_>>()
        .join("  ");
    format!("    {target}  {pts_str}")
}

fn replace_or_insert_song_lane_row(source: &str, target: &str, lane_line: Option<&str>) -> String {
    let working_src = if super::super::workspace::find_song_block_span(source).is_some() {
        String::from(source)
    } else if lane_line.is_some() {
        let lens = extract_document_lens(source);
        super::super::workspace::materialize_default_song_block(source, &lens)
    } else {
        return String::from(source);
    };

    let Some((song_start, song_end)) = super::super::workspace::find_song_block_span(&working_src)
    else {
        return working_src;
    };
    let Some(song_slice) = working_src.get(song_start..song_end) else {
        return working_src;
    };
    let (Some(open_b), Some(close_b)) = (song_slice.find('{'), song_slice.rfind('}')) else {
        return working_src;
    };
    if open_b >= close_b {
        return working_src;
    }

    let body = &song_slice[open_b + 1..close_b];
    let mut matched = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in body.lines() {
        let first_word = line.split_whitespace().next().unwrap_or("");
        if !matched && first_word.eq_ignore_ascii_case(target) && line.contains(':') {
            matched = true;
            if let Some(new_row) = lane_line {
                out_lines.push(String::from(new_row));
            }
        } else {
            out_lines.push(String::from(line));
        }
    }

    let new_song = if matched {
        let joined = out_lines.join("\n");
        if joined.ends_with('\n') {
            format!("song {{{joined}}}")
        } else {
            format!(
                r#"song {{{joined}
}}"#
            )
        }
    } else if let Some(new_row) = lane_line {
        let body_trimmed = body.trim_end_matches([' ', '\t', '\n']);
        if body_trimmed.is_empty() {
            format!(
                r#"song {{
{new_row}
}}"#
            )
        } else {
            format!(
                r#"song {{{body_trimmed}
{new_row}
}}"#
            )
        }
    } else {
        return working_src;
    };

    let mut result = working_src;
    result.replace_range(song_start..song_end, &new_song);
    result
}

/// Inserts or updates a breakpoint on an exact `song { <target> ... }` automation lane.
///
/// Honors the song's actual meter `beats_per_bar` and preserves existing unit suffixes
/// (`hz`/`db`) and curve tags (`#smooth`/`#lin`/`#exp`/`#step`).
#[must_use]
pub fn upsert_song_automation_point_by_target(
    source: &str,
    target: &str,
    point_index: Option<usize>,
    beat: f64,
    value: f64,
    curve_tag: Option<&str>,
) -> String {
    let canonical = canonical_automation_target(target);
    if canonical.is_empty() {
        return String::from(source);
    }
    let default_bpb = extract_meter_beats_per_bar(source);
    let (meter_map, mut points) =
        extract_song_lane_points_from_ast(source, &canonical, default_bpb);
    let safe_beat = beat.max(0.0);
    let pos_text = format_song_automation_pos(safe_beat, &meter_map);
    let value_raw = format_automation_point_value(&canonical, value);
    let normalized_curve = curve_tag.map(|c| String::from(normalize_automation_curve_tag(c)));

    if let Some(idx) = point_index
        && idx < points.len()
    {
        points[idx].pos_text = pos_text;
        points[idx].beat = safe_beat;
        points[idx].value_raw = value_raw;
        if let Some(c) = normalized_curve {
            points[idx].curve_tag = Some(c);
        }
    } else if let Some(existing) = points
        .iter_mut()
        .find(|p| (p.beat - safe_beat).abs() < 0.05)
    {
        existing.pos_text = pos_text;
        existing.beat = safe_beat;
        existing.value_raw = value_raw;
        if let Some(c) = normalized_curve {
            existing.curve_tag = Some(c);
        }
    } else {
        points.push(ParsedLanePoint {
            pos_text,
            beat: safe_beat,
            value_raw,
            curve_tag: normalized_curve,
        });
    }
    points.sort_by(|a, b| a.beat.total_cmp(&b.beat));

    let row = format_parsed_lane_row(&canonical, &points);
    let mut updated = replace_or_insert_song_lane_row(source, &canonical, Some(&row));
    if canonical == "bpm" && safe_beat < 1e-4 {
        updated = sync_top_level_bpm_header(&updated, value);
    }
    updated
}

/// Updates the curve tag on segment `segment_index` of an exact `song { <target> ... }` lane
/// without modifying any point positions, values, or unit suffixes (never resetting bar 1).
#[must_use]
pub fn set_song_automation_curve_by_target(
    source: &str,
    target: &str,
    segment_index: usize,
    curve_tag: &str,
) -> String {
    let canonical = canonical_automation_target(target);
    if canonical.is_empty() {
        return String::from(source);
    }
    let default_bpb = extract_meter_beats_per_bar(source);
    let (_, mut points) = extract_song_lane_points_from_ast(source, &canonical, default_bpb);
    if segment_index >= points.len() {
        return String::from(source);
    }
    points[segment_index].curve_tag = Some(String::from(normalize_automation_curve_tag(curve_tag)));
    let row = format_parsed_lane_row(&canonical, &points);
    replace_or_insert_song_lane_row(source, &canonical, Some(&row))
}

/// Deletes breakpoint `point_index` strictly from the exact `song { <target> ... }` lane.
///
/// Leaves all other automation lanes untouched and preserves remaining units and curve tags.
#[must_use]
pub fn delete_song_automation_point_by_target(
    source: &str,
    target: &str,
    point_index: usize,
) -> String {
    let canonical = canonical_automation_target(target);
    if canonical.is_empty() {
        return String::from(source);
    }
    let default_bpb = extract_meter_beats_per_bar(source);
    let (_, mut points) = extract_song_lane_points_from_ast(source, &canonical, default_bpb);
    if point_index >= points.len() {
        return String::from(source);
    }
    points.remove(point_index);
    let updated = if points.is_empty() {
        replace_or_insert_song_lane_row(source, &canonical, None)
    } else {
        let row = format_parsed_lane_row(&canonical, &points);
        replace_or_insert_song_lane_row(source, &canonical, Some(&row))
    };
    crate::formatter::tona_fmt(&updated)
}

/// Writes or updates a canonical `song { <target> ... }` automation lane with explicit curve tags
/// and unit suffixes, honoring actual meter `beats_per_bar`.
#[must_use]
pub fn commit_touch_automation_envelope_with_curves_in_source(
    source: &str,
    target: &str,
    points: &[SongAutomationPointSpec],
) -> String {
    let canonical = canonical_automation_target(target);
    if canonical.is_empty() || points.is_empty() {
        return String::from(source);
    }
    let meter_map = super::super::workspace::LensMeterMap::from_source_and_song(source, None);
    let mut parsed_pts: Vec<ParsedLanePoint> = Vec::with_capacity(points.len());
    let mut prev_pos: Option<String> = None;
    for spec in points {
        let mut beat = spec.beat.max(0.0);
        let mut pos_text = format_song_automation_pos(beat, &meter_map);
        if prev_pos.as_deref() == Some(pos_text.as_str()) {
            beat += 1.0;
            pos_text = format_song_automation_pos(beat, &meter_map);
        }
        prev_pos = Some(pos_text.clone());
        parsed_pts.push(ParsedLanePoint {
            pos_text,
            beat,
            value_raw: format_automation_point_value(&canonical, spec.value),
            curve_tag: spec
                .curve_tag
                .as_deref()
                .map(|c| String::from(normalize_automation_curve_tag(c))),
        });
    }
    let row = format_parsed_lane_row(&canonical, &parsed_pts);
    let mut updated = replace_or_insert_song_lane_row(source, &canonical, Some(&row));
    if canonical == "bpm"
        && let Some(first) = points.first()
        && first.beat < 1e-4
    {
        updated = sync_top_level_bpm_header(&updated, first.value);
    }
    crate::formatter::tona_fmt(&updated)
}

/// Writes or updates a canonical `song { ... }` automation lane in `source`.
#[must_use]
pub fn commit_touch_automation_envelope_in_source(
    source: &str,
    track_id: &str,
    param_name: &str,
    points: &[(f64, f64)],
) -> String {
    let clean_track = track_id.trim();
    if clean_track.is_empty() || points.is_empty() {
        return String::from(source);
    }
    let clean_param = if param_name.trim().is_empty() {
        "cutoff"
    } else {
        param_name.trim()
    };
    let is_bpm = clean_param.eq_ignore_ascii_case("bpm")
        || clean_param.eq_ignore_ascii_case("tempo")
        || clean_track.eq_ignore_ascii_case("bpm")
        || clean_track.eq_ignore_ascii_case("tempo");
    if is_bpm {
        let specs: Vec<SongAutomationPointSpec> = points
            .iter()
            .map(|&(beat, value)| SongAutomationPointSpec {
                beat,
                value,
                curve_tag: None,
            })
            .collect();
        return commit_touch_automation_envelope_with_curves_in_source(source, "bpm", &specs);
    }
    let target = format!("{clean_track}.{clean_param}");
    let (stmts, _) = parse_scoped_statements_and_sections(source);
    let track_declared = stmts.iter().any(
        |s| matches!(&s.key, StatementMergeKey::Declaration { ident, .. } if ident == clean_track),
    );
    let has_legacy_envelope = has_track_method_call(source, &target, "envelope");

    if track_declared && !has_legacy_envelope {
        let specs: Vec<SongAutomationPointSpec> = points
            .iter()
            .map(|&(beat, value)| SongAutomationPointSpec {
                beat,
                value,
                curve_tag: None,
            })
            .collect();
        return commit_touch_automation_envelope_with_curves_in_source(source, &target, &specs);
    }

    let unit = match clean_param.to_ascii_lowercase().as_str() {
        "cutoff" | "freq" | "low_freq" => "hz",
        "gain" | "volume" | "low_gain" => "db",
        _ => "",
    };
    let len = points.len();
    let pts = points
        .iter()
        .enumerate()
        .map(|(idx, (beat, val))| {
            let curve = if len >= 3 && idx + 1 == len {
                "#s_curve"
            } else if len >= 3 && idx == 1 {
                "#exp(0.65)"
            } else {
                "#linear"
            };
            format!("{beat:.2}beats -> {val:.1}{unit} {curve}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    upsert_track_method_line(source, &target, "envelope", &format!("[{pts}]"))
}

pub use super::params_synth::{
    commit_xy_morph_pad_in_source, set_piano_roll_step_lock_in_source, set_track_waveform_in_source,
};
