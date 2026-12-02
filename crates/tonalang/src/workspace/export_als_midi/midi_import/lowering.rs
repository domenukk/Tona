//! Quantization, triplet/nudge grid lowering, GM Channel 10 drum mapping, and non-destructive
//! `.tona` track append for Standard MIDI File imports (`M40.4`).

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec::Vec,
};

use super::{GmDrumVoice, MelodicGridKind, ParsedSmfDocument, RawMidiNoteSpan, parse_smf_document};
use crate::workspace::{
    TonaWorkspace,
    export_als_midi::{
        MAX_MIDI_IMPORT_STEPS, STEPS_PER_BAR_4_4, format_quantized_step_grid_with_nudges,
    },
};

const MIN_NUDGE_THRESHOLD_BEATS: f64 = 0.012;
const MAX_NUDGE_ABS_BEATS: f64 = 0.125;
const TRIPLET_RESIDUAL_TOL_BEATS: f64 = 0.025;

fn select_melodic_grid(
    notes: &[RawMidiNoteSpan],
    ppqn: u16,
    meter_num: u8,
    meter_den: u8,
) -> MelodicGridKind {
    if notes.is_empty() {
        return MelodicGridKind::Straight16th;
    }
    // Check whether meter accommodates integer triplet bar lengths (denominators 1, 2, 4).
    if !matches!(meter_den, 1 | 2 | 4) || meter_num == 0 {
        return MelodicGridKind::Straight16th;
    }
    let ppqn_f = f64::from(ppqn.max(1));
    let residual_stats = |step_beats: f64| -> (f64, f64) {
        let mut sum = 0.0_f64;
        let mut max_r = 0.0_f64;
        for n in notes {
            let beat = f64::from(n.on_tick) / ppqn_f;
            let nearest = (beat / step_beats).round() * step_beats;
            let err = (beat - nearest).abs();
            sum += err;
            max_r = max_r.max(err);
        }
        (sum / (notes.len() as f64), max_r)
    };
    let (mean_16, max_16) = residual_stats(MelodicGridKind::Straight16th.step_beats());
    if max_16 <= TRIPLET_RESIDUAL_TOL_BEATS {
        return MelodicGridKind::Straight16th;
    }
    let (mean_8t, max_8t) = residual_stats(MelodicGridKind::Triplet8th.step_beats());
    if max_8t <= TRIPLET_RESIDUAL_TOL_BEATS && mean_8t < mean_16 * 0.45 {
        return MelodicGridKind::Triplet8th;
    }
    let (mean_16t, max_16t) = residual_stats(MelodicGridKind::Triplet16th.step_beats());
    if max_16t <= TRIPLET_RESIDUAL_TOL_BEATS && mean_16t < mean_16 * 0.45 {
        return MelodicGridKind::Triplet16th;
    }
    MelodicGridKind::Straight16th
}

fn quantize_tick_to_step(tick: u32, ticks_per_step: f64) -> Result<(usize, f64), String> {
    let exact_steps = f64::from(tick) / ticks_per_step;
    let rounded = exact_steps.round();
    if !rounded.is_finite() || rounded < 0.0 || rounded > (MAX_MIDI_IMPORT_STEPS as f64) {
        return Err(format!(
            "MIDI event position exceeds maximum supported import length of {MAX_MIDI_IMPORT_STEPS} steps"
        ));
    }
    Ok((rounded as usize, exact_steps - rounded))
}

fn format_quantized_drum_step_grid(
    events: &[(usize, u8, f64)],
    total_steps: usize,
    steps_per_bar: usize,
) -> String {
    let capped = total_steps.min(MAX_MIDI_IMPORT_STEPS);
    let bar_len = steps_per_bar.max(1);
    let mut step_hit: BTreeMap<usize, (u8, f64)> = BTreeMap::new();
    for &(start_step, vel_u8, nudge_beats) in events {
        if start_step < capped {
            let entry = step_hit.entry(start_step).or_insert((0, 0.0));
            if vel_u8 >= entry.0 {
                *entry = (vel_u8, nudge_beats);
            }
        }
    }
    let mut tokens: Vec<String> = Vec::with_capacity(capped.min(1024));
    for step in 0..capped {
        if step > 0 && step.is_multiple_of(bar_len) {
            tokens.push(String::from("|"));
        }
        if let Some(&(vel_u8, nudge_beats)) = step_hit.get(&step) {
            let vel_norm = (f64::from(vel_u8) / 127.0).clamp(0.05, 1.0);
            let mut tok = if vel_u8 >= 115 {
                String::from("X")
            } else if vel_u8 <= 50 {
                String::from("o")
            } else if (vel_norm - 0.80).abs() <= 0.04 {
                String::from("x")
            } else {
                format!("x@{vel_norm:.2}")
            };
            if nudge_beats.abs() >= MIN_NUDGE_THRESHOLD_BEATS {
                let clamped = nudge_beats.clamp(-MAX_NUDGE_ABS_BEATS, MAX_NUDGE_ABS_BEATS);
                let rounded = (clamped * 1000.0).round() / 1000.0;
                crate::workspace::export_als_midi::push_fmt(
                    &mut tok,
                    format_args!("(nudge: {rounded})"),
                );
            }
            tokens.push(tok);
        } else {
            tokens.push(String::from("_"));
        }
    }
    tokens.join(" ")
}

fn format_clean_float(val: f64) -> String {
    if (val - val.round()).abs() < 1.0e-3 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.3}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            String::from("0")
        } else {
            String::from(trimmed)
        }
    }
}

fn format_beat_as_song_pos(beat: f64, beats_per_bar: f64) -> String {
    let bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let safe_beat = beat.max(0.0);
    let bar_idx = ((safe_beat + 1.0e-6) / bpb).floor() as usize;
    let bar_num = bar_idx + 1;
    let rem = (safe_beat - (bar_idx as f64) * bpb).max(0.0);
    if rem < 1.0e-3 {
        format!("{bar_num}")
    } else if (rem - rem.round()).abs() < 1.0e-3 {
        let beat_1based = (rem.round() as usize) + 1;
        format!("{bar_num}.{beat_1based}")
    } else {
        let clean_rem = format_clean_float(rem);
        let unit = if (rem - 1.0).abs() < 1.0e-3 {
            "beat"
        } else {
            "beats"
        };
        format!("{bar_num} + {clean_rem}{unit}")
    }
}

fn allocate_unique_ident(base: &str, used: &mut BTreeSet<String>) -> String {
    let sanitized = crate::ffi_offline_render::sanitize_track_identifier(base);
    let root = if sanitized.is_empty() {
        String::from("midi_track")
    } else {
        sanitized
    };
    if used.insert(root.clone()) {
        return root;
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{root}_{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

struct LoweredVoiceStatement {
    var_ident: String,
    declaration: String,
    pattern_stmt: String,
}

struct LoweredMidiTrack {
    track_id: String,
    display_name: String,
    voices: Vec<LoweredVoiceStatement>,
    automation_rows: Vec<String>,
}

struct LoweredSmfBundle {
    bpm: f64,
    meter: (u8, u8),
    has_explicit_meter: bool,
    root_key: &'static str,
    scale: &'static str,
    global_bars: usize,
    tempo_lane_full: Option<String>,
    tempo_lane_append: Option<String>,
    meter_lane: Option<String>,
    tracks: Vec<LoweredMidiTrack>,
}

fn format_automation_lane(
    target: &str,
    points: &[(u32, f64)],
    ppqn: u16,
    beats_per_bar: f64,
    curve_suffix: &str,
) -> Option<String> {
    if points.is_empty() {
        return None;
    }
    let ppqn_f = f64::from(ppqn.max(1));
    let mut formatted_pts: Vec<String> = Vec::with_capacity(points.len());
    let mut seen_positions: BTreeSet<String> = BTreeSet::new();
    for &(tick, val) in points {
        let beat = f64::from(tick) / ppqn_f;
        let pos = format_beat_as_song_pos(beat, beats_per_bar);
        let val_s = format_clean_float(val);
        let entry = if curve_suffix.is_empty() {
            format!("{pos}: {val_s}")
        } else {
            format!("{pos}: {val_s} {curve_suffix}")
        };
        if seen_positions.insert(pos.clone()) {
            formatted_pts.push(entry);
        } else if let Some(slot) = formatted_pts
            .iter_mut()
            .rfind(|s| s.starts_with(&format!("{pos}:")))
        {
            *slot = entry;
        }
    }
    if formatted_pts.is_empty() {
        None
    } else {
        Some(format!("{target} {}", formatted_pts.join("  ")))
    }
}

fn lower_smf_document(
    doc: &ParsedSmfDocument,
    reserved_idents: &BTreeSet<String>,
    host_meter_override: Option<(u8, u8)>,
) -> Result<LoweredSmfBundle, String> {
    let (meter_num, meter_den) = host_meter_override.or(doc.meter).unwrap_or((4_u8, 4_u8));
    let beats_per_bar =
        (f64::from(meter_num.max(1)) * (4.0 / f64::from(meter_den.max(1)))).max(0.25);
    let steps_per_bar_16 =
        ((usize::from(meter_num) * STEPS_PER_BAR_4_4) / usize::from(meter_den.max(1))).max(1);
    let ticks_per_16th = (f64::from(doc.ppqn) * 0.25).max(0.25);

    // First pass: verify bounds and discover full multi-bar span across notes & tempo events.
    let mut global_bars = 1usize;
    let mut track_grids: Vec<MelodicGridKind> = Vec::with_capacity(doc.tracks.len());
    for trk in &doc.tracks {
        let grid = if trk.is_drum {
            MelodicGridKind::Straight16th
        } else {
            select_melodic_grid(&trk.notes, doc.ppqn, meter_num, meter_den)
        };
        let step_beats = grid.step_beats();
        let ticks_per_step = (f64::from(doc.ppqn) * step_beats).max(0.25);
        let spb = ((usize::from(meter_num) * 4 * grid.steps_per_quarter())
            / usize::from(meter_den.max(1)))
        .max(1);
        for n in &trk.notes {
            let (st, _) = quantize_tick_to_step(n.on_tick, ticks_per_step)?;
            let raw_dur = f64::from(n.dur_ticks) / ticks_per_step;
            if !raw_dur.is_finite() || raw_dur > (MAX_MIDI_IMPORT_STEPS as f64) {
                return Err(format!(
                    "MIDI note duration exceeds maximum supported import length of {MAX_MIDI_IMPORT_STEPS} steps"
                ));
            }
            let dur_steps = if trk.is_drum {
                1
            } else {
                (raw_dur.round() as usize).max(1)
            };
            let end_step = st
                .checked_add(dur_steps)
                .filter(|&end| end <= MAX_MIDI_IMPORT_STEPS)
                .ok_or_else(|| {
                    format!(
                        "MIDI track span exceeds maximum supported import length of {MAX_MIDI_IMPORT_STEPS} steps"
                    )
                })?;
            global_bars = global_bars.max(end_step.div_ceil(spb));
        }
        track_grids.push(grid);
    }

    let total_steps_16 = global_bars
        .checked_mul(steps_per_bar_16)
        .filter(|&steps| steps <= MAX_MIDI_IMPORT_STEPS)
        .ok_or_else(|| {
            format!(
                "Quantized MIDI arrangement exceeds maximum supported import length of {MAX_MIDI_IMPORT_STEPS} steps"
            )
        })?;

    let mut used = reserved_idents.clone();
    let mut lowered_tracks: Vec<LoweredMidiTrack> = Vec::with_capacity(doc.tracks.len());

    for (idx, (trk, grid)) in doc.tracks.iter().zip(track_grids).enumerate() {
        let raw_base = if trk.name.trim().is_empty() {
            format!("inst_{idx}")
        } else {
            trk.name.clone()
        };
        let track_id = allocate_unique_ident(&raw_base, &mut used);

        if trk.is_drum {
            let mut by_voice: BTreeMap<GmDrumVoice, Vec<(usize, u8, f64)>> = BTreeMap::new();
            for n in &trk.notes {
                let (st, frac_steps) = quantize_tick_to_step(n.on_tick, ticks_per_16th)?;
                let nudge_beats = frac_steps * 0.25;
                by_voice
                    .entry(GmDrumVoice::from_midi_note(n.note))
                    .or_default()
                    .push((st, n.velocity, nudge_beats));
            }
            let multi_voice = by_voice.len() > 1;
            let mut voices: Vec<LoweredVoiceStatement> = Vec::with_capacity(by_voice.len());
            for (voice, hits) in by_voice {
                let tag = voice.tag();
                let voice_ident = if multi_voice {
                    let preferred = format!("{track_id}_{tag}");
                    allocate_unique_ident(&preferred, &mut used)
                } else {
                    track_id.clone()
                };
                let grid_str =
                    format_quantized_drum_step_grid(&hits, total_steps_16, steps_per_bar_16);
                voices.push(LoweredVoiceStatement {
                    declaration: format!("{voice_ident} = Drum(#{tag})"),
                    pattern_stmt: format!("{voice_ident} [{grid_str}]"),
                    var_ident: voice_ident,
                });
            }
            lowered_tracks.push(LoweredMidiTrack {
                track_id,
                display_name: trk.name.clone(),
                voices,
                automation_rows: Vec::new(),
            });
        } else {
            let step_beats = grid.step_beats();
            let ticks_per_step = (f64::from(doc.ppqn) * step_beats).max(0.25);
            let spb = ((usize::from(meter_num) * 4 * grid.steps_per_quarter())
                / usize::from(meter_den.max(1)))
            .max(1);
            let total_grid_steps = global_bars
                .checked_mul(spb)
                .filter(|&s| s <= MAX_MIDI_IMPORT_STEPS)
                .ok_or_else(|| {
                    format!(
                        "Quantized MIDI triplet grid exceeds maximum supported length of {MAX_MIDI_IMPORT_STEPS} steps"
                    )
                })?;
            let mut q_events: Vec<(usize, usize, u8, u8, f64)> =
                Vec::with_capacity(trk.notes.len());
            for (i, n) in trk.notes.iter().enumerate() {
                let (start_step, frac_steps) = quantize_tick_to_step(n.on_tick, ticks_per_step)?;
                let nudge_beats = frac_steps * step_beats;
                let raw_steps = f64::from(n.dur_ticks) / ticks_per_step;
                let bar_end = ((start_step / spb) + 1) * spb;
                let mut next_start = None;
                for next_n in &trk.notes[i + 1..] {
                    let (ns, _) = quantize_tick_to_step(next_n.on_tick, ticks_per_step)?;
                    if ns > start_step {
                        next_start = Some(ns);
                        break;
                    }
                }
                let slot_steps = next_start.unwrap_or(bar_end).saturating_sub(start_step);
                let dur_steps = if slot_steps >= 4
                    && (raw_steps - raw_steps.round()).abs() > 0.05
                    && (0.84..=0.96).contains(&(raw_steps / (slot_steps as f64)))
                {
                    slot_steps
                } else {
                    (raw_steps.round() as usize).max(1)
                };
                let eff_nudge = if nudge_beats.abs() >= MIN_NUDGE_THRESHOLD_BEATS {
                    nudge_beats.clamp(-MAX_NUDGE_ABS_BEATS, MAX_NUDGE_ABS_BEATS)
                } else {
                    0.0
                };
                q_events.push((start_step, dur_steps, n.note, n.velocity, eff_nudge));
            }
            let step_grid =
                format_quantized_step_grid_with_nudges(&q_events, total_grid_steps, spb);
            let suffix = grid.suffix();
            let mut automation_rows = Vec::new();
            let has_nonzero_bend = trk.pitch_bend_points.iter().any(|&(_, v)| v.abs() > 0.01);
            if has_nonzero_bend
                && let Some(row) = format_automation_lane(
                    &format!("{track_id}.mpe_bend"),
                    &trk.pitch_bend_points,
                    doc.ppqn,
                    beats_per_bar,
                    "",
                )
            {
                automation_rows.push(row);
            }
            let has_nonzero_mod = trk.cc1_mod_points.iter().any(|&(_, v)| v > 0.01);
            if has_nonzero_mod
                && let Some(row) = format_automation_lane(
                    &format!("{track_id}.vibrato_depth"),
                    &trk.cc1_mod_points,
                    doc.ppqn,
                    beats_per_bar,
                    "",
                )
            {
                automation_rows.push(row);
            }
            lowered_tracks.push(LoweredMidiTrack {
                display_name: trk.name.clone(),
                voices: alloc::vec![LoweredVoiceStatement {
                    var_ident: track_id.clone(),
                    declaration: format!("{track_id} = PolySynth(waveform: #saw)"),
                    pattern_stmt: format!("{track_id} [{step_grid}]{suffix}"),
                }],
                track_id,
                automation_rows,
            });
        }
    }

    let mid_song_tempos: Vec<(u32, f64)> = doc
        .tempo_map
        .iter()
        .copied()
        .filter(|&(tick, _)| tick > 0)
        .collect();
    let tempo_lane_full = if mid_song_tempos.is_empty() {
        None
    } else {
        let mut pts = alloc::vec![(0_u32, doc.initial_bpm)];
        pts.extend(mid_song_tempos.iter().copied());
        format_automation_lane("bpm", &pts, doc.ppqn, beats_per_bar, "#step")
    };
    let tempo_lane_append = if mid_song_tempos.is_empty() {
        None
    } else {
        format_automation_lane("bpm", &mid_song_tempos, doc.ppqn, beats_per_bar, "#step")
    };

    let meter_lane = if doc.meter_map.len() >= 2 {
        let ppqn_f = f64::from(doc.ppqn.max(1));
        let mut parts = Vec::new();
        for &(tick, (nn, dd)) in &doc.meter_map {
            let beat = f64::from(tick) / ppqn_f;
            let pos = format_beat_as_song_pos(beat, beats_per_bar);
            parts.push(format!("{pos}: {nn}/{dd}"));
        }
        Some(format!("meter {}", parts.join("  ")))
    } else {
        None
    };

    let (root_key, scale) = doc.key_signature.unwrap_or(("C3", "minor"));
    Ok(LoweredSmfBundle {
        bpm: doc.initial_bpm,
        meter: (meter_num, meter_den),
        has_explicit_meter: doc.meter.is_some(),
        root_key,
        scale,
        global_bars: global_bars.max(1),
        tempo_lane_full,
        tempo_lane_append,
        meter_lane,
        tracks: lowered_tracks,
    })
}

/// Imports a standard Type-1 or Type-0 `.mid` (SMF) byte slice into a [`TonaWorkspace`] (`M40.4`).
///
/// # Errors
///
/// Returns an error string if the `MThd` header, time division, VLQs, or `MTrk` chunks are invalid
/// or exceed resource caps.
pub fn import_midi_smf_to_workspace(smf_bytes: &[u8]) -> Result<TonaWorkspace, String> {
    let doc = parse_smf_document(smf_bytes)?;
    let empty_reserved = BTreeSet::new();
    let bundle = lower_smf_document(&doc, &empty_reserved, None)?;

    let bar_unit = if bundle.global_bars == 1 {
        "bar"
    } else {
        "bars"
    };
    let bpm_fmt = format_clean_float(bundle.bpm);
    let meter_header = if bundle.has_explicit_meter {
        format!("meter: {}/{}\n", bundle.meter.0, bundle.meter.1)
    } else {
        String::new()
    };

    let mut song_lines = alloc::vec![String::from("    #main")];
    if let Some(ref ml) = bundle.meter_lane {
        song_lines.push(format!("    {ml}"));
    }
    if let Some(ref tl) = bundle.tempo_lane_full {
        song_lines.push(format!("    {tl}"));
    }

    let mut ws = TonaWorkspace::new_starter("Imported MIDI Session", bundle.bpm);
    ws.manifest.metadata.root_key = String::from(bundle.root_key);
    ws.manifest.metadata.scale = String::from(bundle.scale);
    ws.manifest.metadata.time_signature = bundle.meter;
    ws.master_source = crate::formatter::format_script(&format!(
        r#"bpm: {bpm_fmt}
{meter_header}root: {}
scale: #{}

#main {}{bar_unit} {{ }}

song {{
{}
}}
"#,
        bundle.root_key,
        bundle.scale,
        bundle.global_bars,
        song_lines.join("\n"),
    ));

    for trk in bundle.tracks {
        let decls: Vec<&str> = trk.voices.iter().map(|v| v.declaration.as_str()).collect();
        let pats: Vec<String> = trk
            .voices
            .iter()
            .map(|v| format!("    {}", v.pattern_stmt))
            .collect();
        let auto_block = if trk.automation_rows.is_empty() {
            String::new()
        } else {
            let rows: Vec<String> = trk
                .automation_rows
                .iter()
                .map(|r| format!("    {r}"))
                .collect();
            format!(
                r#"
song {{
{}
}}
"#,
                rows.join("\n")
            )
        };
        let raw_track = format!(
            r#"{}

#main {{
{}
}}
{auto_block}"#,
            decls.join("\n"),
            pats.join("\n"),
        );
        let formatted = crate::formatter::format_script(&raw_track);
        ws.upsert_track(&trk.track_id, &trk.display_name, "#00E5FF", &formatted);
    }

    Ok(ws)
}

/// Imports a `.mid` SMF into a single cleanly formatted `Tona` document (`M40.4`).
///
/// # Errors
///
/// Returns an error string if the SMF payload is invalid or exceeds safety bounds.
pub fn import_midi_smf_to_source(smf_bytes: &[u8]) -> Result<String, String> {
    let doc = parse_smf_document(smf_bytes)?;
    let bundle = lower_smf_document(&doc, &BTreeSet::new(), None)?;
    let bar_unit = if bundle.global_bars == 1 {
        "bar"
    } else {
        "bars"
    };
    let bpm_fmt = format_clean_float(bundle.bpm);
    let meter_header = if bundle.has_explicit_meter {
        format!("meter: {}/{}\n", bundle.meter.0, bundle.meter.1)
    } else {
        String::new()
    };

    let mut decls = Vec::new();
    let mut mix_rows = Vec::new();
    let mut pat_rows = Vec::new();
    let mut auto_rows = Vec::new();
    for trk in &bundle.tracks {
        for v in &trk.voices {
            decls.push(v.declaration.clone());
            mix_rows.push(format!("    {} 0db", v.var_ident));
            pat_rows.push(format!("    {}", v.pattern_stmt));
        }
        for ar in &trk.automation_rows {
            auto_rows.push(format!("    {ar}"));
        }
    }

    let mut song_rows = alloc::vec![String::from("    #main")];
    if let Some(ref ml) = bundle.meter_lane {
        song_rows.push(format!("    {ml}"));
    }
    if let Some(ref tl) = bundle.tempo_lane_full {
        song_rows.push(format!("    {tl}"));
    }
    song_rows.extend(auto_rows);

    let decl_block = if decls.is_empty() {
        String::new()
    } else {
        format!(
            r#"{}

mix {{
{}
}}

"#,
            decls.join("\n"),
            mix_rows.join("\n")
        )
    };
    let pat_body = if pat_rows.is_empty() {
        String::from(" ")
    } else {
        format!("\n{}\n", pat_rows.join("\n"))
    };
    let raw = format!(
        r#"bpm: {bpm_fmt}
{meter_header}root: {}
scale: #{}

{decl_block}#main {}{bar_unit} {{{pat_body}}}

song {{
{}
}}
"#,
        bundle.root_key,
        bundle.scale,
        bundle.global_bars,
        song_rows.join("\n"),
    );
    Ok(crate::formatter::format_script(&raw))
}

fn collect_existing_identifiers_and_sections(source: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut idents = BTreeSet::new();
    let mut sections = BTreeSet::new();
    let lens = crate::lens::extract_document_lens(source);
    for inst in &lens.instruments {
        idents.insert(inst.instrument_id.to_ascii_lowercase());
        idents.insert(inst.instrument_id.clone());
    }
    for sec in &lens.sections {
        let clean = sec.name.trim_start_matches('#').to_string();
        sections.insert(clean.to_ascii_lowercase());
        sections.insert(clean);
    }
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if let Some((lhs, rhs)) = code.split_once('=')
            && !rhs.starts_with('=')
        {
            let name = lhs.trim().trim_start_matches("let ").trim();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                idents.insert(name.to_ascii_lowercase());
                idents.insert(String::from(name));
            }
        } else if let Some(after_hash) = code.strip_prefix('#') {
            let sec_name: String = after_hash
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !sec_name.is_empty() {
                sections.insert(sec_name.to_ascii_lowercase());
                sections.insert(sec_name);
            }
        }
    }
    (idents, sections)
}

fn find_block_closing_brace(source: &str, keyword: &str) -> Option<usize> {
    let prog = crate::parser::parse_script_lenient(source);
    let mut last_close = None;
    for stmt in &prog.body {
        let span = match (keyword, stmt) {
            ("song", crate::ast::Statement::Song(sb)) => sb.span,
            ("mix", crate::ast::Statement::Mix(mb)) => mb.span,
            _ => None,
        };
        if let Some((start, end)) = span
            && end <= source.len()
            && start < end
            && let Some(rel) = source[start..end].rfind('}')
        {
            last_close = Some(start + rel);
        }
    }
    last_close
}

fn has_existing_song_bpm_lane(source: &str) -> bool {
    let prog = crate::parser::parse_script_lenient(source);
    for stmt in &prog.body {
        if let crate::ast::Statement::Song(sb) = stmt {
            for row in &sb.rows {
                if let crate::ast::SongRow::Automation(lane) = row
                    && matches!(
                        lane.target.trim().to_ascii_lowercase().as_str(),
                        "bpm" | "master.bpm"
                    )
                {
                    return true;
                }
            }
        }
    }
    false
}

fn parse_ascii_u8_bounded(raw: &str) -> Option<u8> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0_u16;
    for b in s.bytes() {
        acc = acc.checked_mul(10)?.checked_add(u16::from(b - b'0'))?;
        if acc > 64 {
            return None;
        }
    }
    if acc == 0 { None } else { Some(acc as u8) }
}

fn extract_host_meter(source: &str) -> (u8, u8) {
    for raw_line in source.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        let rest = line
            .strip_prefix("meter:")
            .or_else(|| line.strip_prefix("time_signature:"));
        if let Some(val) = rest
            && let Some((n_str, d_str)) = val.trim().split_once('/')
            && let (Some(nn), Some(dd)) =
                (parse_ascii_u8_bounded(n_str), parse_ascii_u8_bounded(d_str))
            && dd.is_power_of_two()
        {
            return (nn, dd);
        }
    }
    (4, 4)
}

/// Non-destructively appends all tracks from `smf_bytes` into `existing_source` (`M40.4`).
///
/// Uniquifies track and section identifiers while preserving existing tracks, routing, `mix {}`
/// balances, and `song {}` arrangement rows, formatting appended barlines and `song {}` tempo /
/// modulation lanes in the host script's active meter.
///
/// # Errors
///
/// Returns an error string if `smf_bytes` is malformed or exceeds resource limits.
pub fn append_midi_smf_to_source(
    existing_source: &str,
    smf_bytes: &[u8],
) -> Result<String, String> {
    if existing_source.trim().is_empty() {
        return import_midi_smf_to_source(smf_bytes);
    }
    let doc = parse_smf_document(smf_bytes)?;
    let (existing_idents, mut existing_secs) =
        collect_existing_identifiers_and_sections(existing_source);
    let host_meter = extract_host_meter(existing_source);
    let bundle = lower_smf_document(&doc, &existing_idents, Some(host_meter))?;
    if bundle.tracks.is_empty() {
        return Ok(crate::formatter::format_script(existing_source));
    }

    let sec_name = allocate_unique_ident("midi_import", &mut existing_secs);
    let bar_unit = if bundle.global_bars == 1 {
        "bar"
    } else {
        "bars"
    };

    let mut new_decls = Vec::new();
    let mut new_mix_rows = Vec::new();
    let mut new_pat_rows = Vec::new();
    let mut new_song_rows = Vec::new();

    for trk in &bundle.tracks {
        for v in &trk.voices {
            new_decls.push(v.declaration.clone());
            new_mix_rows.push(format!("    {} 0db", v.var_ident));
            new_pat_rows.push(format!("    {}", v.pattern_stmt));
            new_song_rows.push(format!("    {} 1 #{sec_name}", v.var_ident));
        }
        for ar in &trk.automation_rows {
            new_song_rows.push(format!("    {ar}"));
        }
    }
    if !has_existing_song_bpm_lane(existing_source)
        && let Some(ref append_bpm) = bundle.tempo_lane_append
    {
        new_song_rows.push(format!("    {append_bpm}"));
    }

    let mut updated = String::from(existing_source);

    // 1. If existing script has a `mix {}` block, append 0db entries for newly added MIDI tracks.
    if let Some(mix_close) = find_block_closing_brace(&updated, "mix") {
        let insertion = format!("{}\n", new_mix_rows.join("\n"));
        updated.insert_str(mix_close, &insertion);
    }

    // 2. Build the new declarations + dedicated `#midi_import` section block.
    let section_block = format!(
        "\n{}\n\n#{sec_name} {}{bar_unit} {{\n{}\n}}\n",
        new_decls.join("\n"),
        bundle.global_bars,
        new_pat_rows.join("\n"),
    );

    // 3. Inject declarations + section before `song {}` and append non-destructive track rows inside `song {}`.
    if let Some(song_close) = find_block_closing_brace(&updated, "song") {
        let song_insertion = format!("{}\n", new_song_rows.join("\n"));
        updated.insert_str(song_close, &song_insertion);
        let prog = crate::parser::parse_script_lenient(&updated);
        let song_start = prog.body.iter().find_map(|st| {
            if let crate::ast::Statement::Song(sb) = st {
                sb.span.map(|(s, _)| s)
            } else {
                None
            }
        });
        if let Some(s_pos) = song_start.filter(|&p| p <= updated.len()) {
            updated.insert_str(s_pos, &format!("{section_block}\n"));
        } else {
            updated.push_str(&section_block);
        }
    } else {
        // Existing script used implicit section order without `song {}` — build explicit `song {}`
        // preserving every existing section in order plus the parallel appended MIDI tracks.
        let lens = crate::lens::extract_document_lens(&updated);
        let mut all_song_rows: Vec<String> = lens
            .sections
            .iter()
            .map(|s| format!("    #{}", s.name.trim_start_matches('#')))
            .collect();
        all_song_rows.extend(new_song_rows);
        updated.push_str(&section_block);
        crate::workspace::export_als_midi::push_fmt(
            &mut updated,
            format_args!(
                r#"
song {{
{}
}}
"#,
                all_song_rows.join("\n")
            ),
        );
    }

    Ok(crate::formatter::format_script(&updated))
}
