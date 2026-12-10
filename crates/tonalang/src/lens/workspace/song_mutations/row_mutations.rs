//! Per-row AST mutations, empty-lane clip creation, and multi-section consolidation for `song { }`.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use super::{
    super::song_track_overlap::row_dur_bars,
    LensMeterMap, SongClipMutation, TonaDocumentLens,
    audio_clip_ops::{
        apply_clip_properties_patch_to_row, extract_clip_properties_patch, is_audio_file_literal,
    },
    bar_f64_to_song_time_pos, canonicalize_tona_color_name,
};
#[cfg(feature = "server")]
use super::{ClipPropertiesPatch, apply_song_clip_mutation_to_source};

/// Canonical relative path used when creating a silent clip on an empty `Audio()` lane (`[P0-9]`).
pub const SILENCE_CLIP_WAV_REL_PATH: &str = "audio/silence_clip.wav";
pub(super) const METADATA_BEATS_PER_BAR: f64 = 4.0;
pub(super) const WHOLE_EPS: f64 = 1e-4;

/// Synthesizes valid 16-bit stereo PCM WAV bytes containing 1 bar of digital silence.
#[must_use]
pub fn encode_silent_clip_wav_bytes(sample_rate: u32, bpm: f64, beats_per_bar: f64) -> Vec<u8> {
    let sr = sample_rate.max(8_000);
    let safe_bpm = bpm.clamp(20.0, 300.0);
    let safe_bpb = beats_per_bar.clamp(0.25, 32.0);
    let frames =
        (((60.0 / safe_bpm) * safe_bpb * f64::from(sr)).round() as usize).clamp(256, 192_000);
    let stereo_silence = vec![0.0_f32; frames * 2];
    let (wav_bytes, _) = audio_engine::engine::input_capture::encode_wav_bytes(
        &stereo_silence,
        2,
        sr,
        audio_engine::engine::input_capture::WavEncodingFormat::Pcm16,
    );
    wav_bytes
}

pub(super) fn dur_entry(val: f64, singular: &str, plural: &str) -> crate::ast::SongClipPropEntry {
    let u = if (val - 1.0).abs() < WHOLE_EPS {
        singular
    } else {
        plural
    };
    crate::ast::SongClipPropEntry {
        prop: crate::ast::SongClipProp::Dur(crate::ast::SongDuration::new(val, u.to_string())),
        span: None,
    }
}

pub(super) fn from_entry(val: f64) -> crate::ast::SongClipPropEntry {
    let u = if (val - 1.0).abs() < WHOLE_EPS {
        "beat"
    } else {
        "beats"
    };
    crate::ast::SongClipPropEntry {
        prop: crate::ast::SongClipProp::From(crate::ast::SongDuration::new(val, u.to_string())),
        span: None,
    }
}

pub(super) const fn name_entry(name: String) -> crate::ast::SongClipPropEntry {
    crate::ast::SongClipPropEntry {
        prop: crate::ast::SongClipProp::Name(name),
        span: None,
    }
}

fn first_free_bar_for_track(
    rows: &[crate::ast::SongRow],
    track_ident: &str,
    min_start_bar: f64,
    dur_bars: f64,
    lens: &TonaDocumentLens,
    safe_bpb: f64,
) -> f64 {
    const BAR_OVERLAP_EPS: f64 = 1e-6;
    let mut intervals: Vec<(f64, f64)> = rows
        .iter()
        .filter_map(|row| match row {
            crate::ast::SongRow::Track(trk)
                if trk.track.eq_ignore_ascii_case(track_ident)
                    && !matches!(trk.content, crate::ast::SongClipContent::Rest) =>
            {
                let start = trk.pos.to_bar_f64(safe_bpb);
                let len = row_dur_bars(trk, lens, safe_bpb).max(0.0);
                Some((start, start + len))
            }
            _ => None,
        })
        .collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut candidate = min_start_bar;
    for (s, e) in intervals {
        if candidate + dur_bars <= s + BAR_OVERLAP_EPS {
            break;
        }
        if e > candidate + BAR_OVERLAP_EPS {
            candidate = e;
        }
    }
    candidate
}

/// Applies a canonical arrangement timeline clip mutation directly to `source`'s `song { }` block.
///
/// # Errors
/// Returns an error if the event is unsupported or the song block is invalid.
#[cfg(feature = "server")]
pub fn apply_timeline_clip_mutation_to_source(
    source: &str,
    event: &crate::ffi_studio_state::StudioDomainEvent,
    lens: &TonaDocumentLens,
) -> Result<(String, String), String> {
    use crate::ffi_studio_state::StudioDomainEvent as E;
    let (track_id, clip_id, mutation) = match event {
        E::MoveArrangementClip {
            track_id,
            clip_id,
            new_start_bar,
            target_track_id,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Move {
                new_start_bar: *new_start_bar,
                target_track_id: target_track_id
                    .as_deref()
                    .map(|t| crate::ffi_workspace_ext::resolve_script_track_ident(t, lens)),
            },
        ),
        E::PasteArrangementClip(input) => (
            input.track_id.as_str(),
            input.clip_id.as_str(),
            SongClipMutation::Paste {
                new_start_bar: input.new_start_bar,
                target_track_id: input
                    .target_track_id
                    .as_deref()
                    .map(|t| crate::ffi_workspace_ext::resolve_script_track_ident(t, lens)),
            },
        ),
        E::RenameArrangementClip(input) => (
            input.track_id.as_str(),
            input.clip_id.as_str(),
            SongClipMutation::Rename {
                new_name: input.new_name.clone(),
            },
        ),
        E::SetClipColor(input) => (
            input.track_id.as_str(),
            input.clip_id.as_str(),
            SongClipMutation::Color {
                color_tag: input.color_hex.clone(),
            },
        ),
        E::TrimArrangementClip {
            track_id,
            clip_id,
            new_start_bar,
            new_length_bars,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Trim {
                new_start_bar: *new_start_bar,
                new_length_bars: *new_length_bars,
            },
        ),
        E::SlipArrangementClip {
            track_id,
            clip_id,
            new_slip_offset_beats,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Slip {
                new_slip_offset_beats: *new_slip_offset_beats,
            },
        ),
        E::UpdateClipFade {
            track_id,
            clip_id,
            fade_in_beats,
            fade_out_beats,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Fade {
                fade_in_beats: *fade_in_beats,
                fade_out_beats: *fade_out_beats,
            },
        ),
        E::UpdateClipGainAndTension {
            track_id,
            clip_id,
            gain_db,
            ..
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Gain { gain_db: *gain_db },
        ),
        E::SetClipMuted {
            track_id,
            clip_id,
            muted,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Mute { muted: *muted },
        ),
        E::SplitArrangementClip {
            track_id,
            clip_id,
            split_bar,
        } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Split {
                split_bar: *split_bar,
            },
        ),
        E::DuplicateArrangementClip { track_id, clip_id } => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::Duplicate,
        ),
        E::UpdateClipProperties(
            crate::ffi_studio_state::domain_events::UpdateClipPropertiesEventPayload {
                track_id,
                clip_id,
                clip_label,
                start_beat,
                gain_db,
                fade_in_beats,
                fade_out_beats,
                fade_curve,
                fade_in_curve,
                fade_out_curve,
                loop_enabled,
                loop_length_beats,
                warp_enabled,
                source_bpm,
                color_tag,
            },
        ) => (
            track_id.as_str(),
            clip_id.as_str(),
            SongClipMutation::UpdateClipPropertiesExt(ClipPropertiesPatch {
                gain_db: *gain_db,
                fade_in_beats: *fade_in_beats,
                fade_out_beats: *fade_out_beats,
                fade_curve: fade_curve.clone(),
                fade_in_curve: fade_in_curve.clone(),
                fade_out_curve: fade_out_curve.clone(),
                loop_enabled: *loop_enabled,
                loop_length_beats: *loop_length_beats,
                warp_enabled: *warp_enabled,
                source_bpm: *source_bpm,
                color_tag: color_tag.clone(),
                start_beat: *start_beat,
                clip_label: clip_label.clone(),
                ..ClipPropertiesPatch::default()
            }),
        ),
        _ => return Err(String::from("Unsupported timeline event")),
    };

    apply_song_clip_mutation_to_source(source, track_id, clip_id, &mutation, lens)
}

pub(in crate::lens::workspace) fn mutate_song_track_row_by_spec(
    rows: &mut Vec<crate::ast::SongRow>,
    target_idx: usize,
    clip_id: &str,
    mutation: &SongClipMutation,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
    keep_auto_name: bool,
) -> Result<String, String> {
    let safe_bpb = meter_map.default_bpb().max(0.25);
    if matches!(mutation, SongClipMutation::Duplicate) {
        let crate::ast::SongRow::Track(ref orig_trk) = rows[target_idx] else {
            return Err(String::from("Target row is not a track row"));
        };
        let mut dup_trk = orig_trk.clone();
        let orig_len = row_dur_bars(&dup_trk, lens, safe_bpb);
        let orig_end = dup_trk.pos.to_bar_f64(safe_bpb) + orig_len;
        let dup_bar =
            first_free_bar_for_track(rows, &dup_trk.track, orig_end, orig_len, lens, safe_bpb);
        dup_trk.pos = bar_f64_to_song_time_pos(dup_bar, safe_bpb);
        dup_trk
            .props
            .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Name(_)));
        dup_trk.props.push(name_entry(format!("{clip_id}_dup")));
        rows.insert(target_idx + 1, crate::ast::SongRow::Track(dup_trk));
        return Ok(format!("Duplicate clip {clip_id}"));
    }
    let crate::ast::SongRow::Track(ref mut trk) = rows[target_idx] else {
        return Err(String::from("Target row is not a track row"));
    };

    match mutation {
        SongClipMutation::Move {
            new_start_bar,
            target_track_id,
        } => {
            trk.pos = bar_f64_to_song_time_pos(*new_start_bar, safe_bpb);
            if let Some(dest) = target_track_id
                .as_ref()
                .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&trk.track))
            {
                let old_track = core::mem::replace(&mut trk.track, dest.clone());
                return Ok(format!(
                    "Move clip {clip_id} from {old_track} to {dest} at bar {new_start_bar:.2}"
                ));
            }
            Ok(format!("Move clip {clip_id} to bar {new_start_bar:.2}"))
        }
        SongClipMutation::Trim {
            new_start_bar,
            new_length_bars,
        } => {
            let old_start = trk.pos.to_bar_f64(safe_bpb);
            if (*new_start_bar - old_start).abs() > WHOLE_EPS {
                let delta_beats = (*new_start_bar - old_start) * safe_bpb;
                trk.pos = bar_f64_to_song_time_pos(*new_start_bar, safe_bpb);
                let cur_from = trk.from_offset().map_or(0.0, |d| d.to_beats(safe_bpb));
                let new_from = (((cur_from + delta_beats).max(0.0)) * 10_000.0).round() / 10_000.0;
                trk.props
                    .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::From(_)));
                if new_from > WHOLE_EPS {
                    trk.props.push(from_entry(new_from));
                }
            }
            let rounded_len = ((*new_length_bars).max(0.015_625) * 10_000.0).round() / 10_000.0;
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Dur(_)));
            trk.props.push(dur_entry(rounded_len, "bar", "bars"));
            Ok(format!("Trim clip {clip_id}"))
        }
        SongClipMutation::Slip {
            new_slip_offset_beats,
        } => {
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::From(_)));
            let rounded_slip = ((new_slip_offset_beats.max(0.0)) * 10_000.0).round() / 10_000.0;
            if rounded_slip > 0.001 {
                trk.props.push(from_entry(rounded_slip));
            }
            Ok(format!("Slip clip {clip_id}"))
        }
        SongClipMutation::Fade {
            fade_in_beats,
            fade_out_beats,
        } => {
            trk.props.retain(|p| {
                !matches!(
                    p.prop,
                    crate::ast::SongClipProp::FadeIn { .. }
                        | crate::ast::SongClipProp::FadeOut { .. }
                )
            });
            let mk_beat_dur = |v: f64| {
                let rounded = (v * 10_000.0).round() / 10_000.0;
                let u = if (rounded - 1.0).abs() < WHOLE_EPS {
                    "beat"
                } else {
                    "beats"
                };
                crate::ast::SongDuration::new(rounded, u.to_string())
            };
            if *fade_in_beats > 0.001 {
                let prop = crate::ast::SongClipProp::FadeIn {
                    dur: mk_beat_dur(*fade_in_beats),
                    curve: None,
                };
                trk.props
                    .push(crate::ast::SongClipPropEntry { prop, span: None });
            }
            if *fade_out_beats > 0.001 {
                let prop = crate::ast::SongClipProp::FadeOut {
                    dur: mk_beat_dur(*fade_out_beats),
                    curve: None,
                };
                trk.props
                    .push(crate::ast::SongClipPropEntry { prop, span: None });
            }
            prune_orphaned_crossfade_prop(&mut trk.props);
            Ok(format!("Fade clip {clip_id}"))
        }
        SongClipMutation::Gain { gain_db } => {
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::GainDb(_)));
            if gain_db.abs() >= WHOLE_EPS {
                let prop = crate::ast::SongClipProp::GainDb(*gain_db);
                trk.props
                    .push(crate::ast::SongClipPropEntry { prop, span: None });
            }
            Ok(format!("Clip gain {clip_id}"))
        }
        SongClipMutation::Mute { muted } => {
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Mute));
            if *muted {
                let prop = crate::ast::SongClipProp::Mute;
                trk.props
                    .push(crate::ast::SongClipPropEntry { prop, span: None });
            }
            Ok(format!("Clip mute {clip_id}={muted}"))
        }
        SongClipMutation::Split { split_bar } => {
            let orig = trk.clone();
            let orig_start = orig.pos.to_bar_f64(safe_bpb);
            let orig_len = row_dur_bars(&orig, lens, safe_bpb);
            let min_margin = 0.015_625;
            let max_split = (orig_start + orig_len - min_margin).max(orig_start + min_margin);
            let clamped = split_bar.clamp(orig_start + min_margin, max_split);
            let l_len = ((clamped - orig_start) * 10_000.0).round() / 10_000.0;
            let r_len = (((orig_start + orig_len) - clamped) * 10_000.0).round() / 10_000.0;
            let orig_from = orig.from_offset().map_or(0.0, |d| d.to_beats(safe_bpb));
            let r_from = ((orig_from + l_len * safe_bpb) * 10_000.0).round() / 10_000.0;

            trk.props.retain(|p| {
                !matches!(
                    p.prop,
                    crate::ast::SongClipProp::Dur(_)
                        | crate::ast::SongClipProp::Name(_)
                        | crate::ast::SongClipProp::FadeOut { .. }
                )
            });
            prune_orphaned_crossfade_prop(&mut trk.props);
            trk.props.push(dur_entry(l_len, "bar", "bars"));
            trk.props.push(name_entry(format!("{clip_id}_L")));

            let mut right_trk = orig;
            right_trk.pos = bar_f64_to_song_time_pos(clamped, safe_bpb);
            right_trk.props.retain(|p| {
                !matches!(
                    p.prop,
                    crate::ast::SongClipProp::Dur(_)
                        | crate::ast::SongClipProp::From(_)
                        | crate::ast::SongClipProp::Name(_)
                        | crate::ast::SongClipProp::FadeIn { .. }
                )
            });
            prune_orphaned_crossfade_prop(&mut right_trk.props);
            right_trk.props.push(dur_entry(r_len, "bar", "bars"));
            if r_from.abs() > WHOLE_EPS {
                right_trk.props.push(from_entry(r_from));
            }
            right_trk.props.push(name_entry(format!("{clip_id}_R")));
            rows.insert(target_idx + 1, crate::ast::SongRow::Track(right_trk));
            Ok(format!("Split clip {clip_id} at bar {clamped:.3}"))
        }
        SongClipMutation::Duplicate => unreachable!("handled before mutable row borrow"),
        SongClipMutation::Delete => {
            rows.remove(target_idx);
            Ok(format!("Delete clip {clip_id}"))
        }
        SongClipMutation::Paste {
            new_start_bar,
            target_track_id,
        } => {
            let mut pasted_trk = trk.clone();
            if let Some(dest) = target_track_id
                .as_ref()
                .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&pasted_trk.track))
            {
                pasted_trk.track.clone_from(dest);
            }
            let orig_len = row_dur_bars(&pasted_trk, lens, safe_bpb);
            let orig_end = pasted_trk.pos.to_bar_f64(safe_bpb) + orig_len;
            let target_bar = new_start_bar.unwrap_or(orig_end).max(1.0);
            pasted_trk.pos = bar_f64_to_song_time_pos(target_bar, safe_bpb);
            pasted_trk
                .props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Name(_)));
            pasted_trk
                .props
                .push(name_entry(format!("{clip_id}_paste")));
            rows.insert(target_idx + 1, crate::ast::SongRow::Track(pasted_trk));
            Ok(format!("Paste clip {clip_id} at bar {target_bar:.2}"))
        }
        SongClipMutation::Rename { new_name } => {
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Name(_)));
            trk.props.push(name_entry(new_name.clone()));
            Ok(format!("Rename clip {clip_id} to {new_name}"))
        }
        SongClipMutation::Color { color_tag } => {
            trk.props
                .retain(|p| !matches!(p.prop, crate::ast::SongClipProp::Color(_)));
            let clean = canonicalize_tona_color_name(color_tag);
            let prop = crate::ast::SongClipProp::Color(clean.clone());
            trk.props
                .push(crate::ast::SongClipPropEntry { prop, span: None });
            Ok(format!("Color clip {clip_id} #{clean}"))
        }
        SongClipMutation::UpdateProperties { .. }
        | SongClipMutation::UpdateAudioProperties { .. }
        | SongClipMutation::UpdateClipPropertiesExt(_) => {
            if let Some(patch) = extract_clip_properties_patch(mutation) {
                apply_clip_properties_patch_to_row(trk, &patch, safe_bpb, keep_auto_name);
            }
            Ok(format!("Update clip {clip_id}"))
        }
    }
}

fn prune_orphaned_crossfade_prop(props: &mut Vec<crate::ast::SongClipPropEntry>) {
    let has_fade = props.iter().any(|entry| {
        matches!(
            entry.prop,
            crate::ast::SongClipProp::FadeIn { .. } | crate::ast::SongClipProp::FadeOut { .. }
        )
    });
    if !has_fade {
        props.retain(|entry| {
            !matches!(
                &entry.prop,
                crate::ast::SongClipProp::Custom { key, .. }
                    if key.eq_ignore_ascii_case("crossfade") || key.eq_ignore_ascii_case("xfade")
            )
        });
    }
}

fn format_starter_section_bars(bars: f64) -> String {
    let clamped = bars.max(1.0);
    let rounded = clamped.round();
    if (clamped - rounded).abs() < WHOLE_EPS {
        let whole = rounded as u32;
        if whole == 1 {
            String::from("1bar")
        } else {
            format!("{whole}bars")
        }
    } else {
        format!("{clamped:.2}bars")
    }
}

fn is_audio_track_in_source(source: &str, ident: &str, lens: &TonaDocumentLens) -> bool {
    if lens.instruments.iter().any(|i| {
        i.instrument_id.eq_ignore_ascii_case(ident)
            && (i.module_type.eq_ignore_ascii_case("Audio")
                || i.module_type.eq_ignore_ascii_case("AudioIn"))
    }) {
        return true;
    }
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            return false;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        body.split_once('=').is_some_and(|(lhs, rhs)| {
            lhs.trim().eq_ignore_ascii_case(ident)
                && (rhs.trim_start().starts_with("Audio(")
                    || rhs.trim_start().starts_with("AudioIn("))
        })
    })
}

fn find_existing_audio_path_for_track(source: &str, ident: &str) -> Option<String> {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        if !trimmed
            .split([' ', '\t', '=', '('])
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case(ident))
        {
            continue;
        }
        let mut rest = trimmed;
        while let Some(q1) = rest.find('"') {
            let after = &rest[q1 + 1..];
            let Some(q2) = after.find('"') else {
                break;
            };
            let cand = &after[..q2];
            if is_audio_file_literal(cand) {
                return Some(String::from(cand));
            }
            rest = &after[q2 + 1..];
        }
    }
    None
}

fn is_drum_track_in_source(source: &str, ident: &str, lens: &TonaDocumentLens) -> bool {
    if lens.instruments.iter().any(|i| {
        i.instrument_id.eq_ignore_ascii_case(ident)
            && i.module_type.to_ascii_lowercase().contains("drum")
    }) {
        return true;
    }
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            return false;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        body.split_once('=').is_some_and(|(lhs, rhs)| {
            lhs.trim().eq_ignore_ascii_case(ident)
                && (rhs.trim_start().starts_with("Drum(")
                    || rhs.trim_start().starts_with("DrumRack("))
        })
    })
}

pub(super) fn unique_starter_section_name(
    lens: &TonaDocumentLens,
    ident: &str,
    suffix_tag: &str,
) -> String {
    let base = format!("{ident}_{suffix_tag}");
    let mut candidate = base.clone();
    let mut suffix = 2usize;
    while lens.sections.iter().any(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(&candidate)
    }) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

fn unique_song_clip_name(source: &str, ident: &str, bar_num: u32) -> String {
    let base = format!("{ident}_bar{bar_num}");
    let mut candidate = base.clone();
    let mut suffix = 2usize;
    while source.contains(&format!("name: \"{candidate}\"")) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

/// Persists a newly created clip on an empty timeline lane directly into `source`'s `song { }` block.
///
/// # Errors
/// Returns an error if `track_id` is empty/unknown or the script cannot be parsed/updated.
pub fn create_empty_lane_clip_in_source(
    source: &str,
    track_id: &str,
    start_beat: f64,
    duration_beats: f64,
    lens: &TonaDocumentLens,
) -> Result<(String, String), String> {
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(track_id, lens);
    let clean_ident = ident.trim();
    if clean_ident.is_empty() {
        return Err(String::from("Track identifier must not be empty"));
    }
    let known_track = lens
        .instruments
        .iter()
        .any(|i| i.instrument_id.eq_ignore_ascii_case(clean_ident))
        || source.lines().any(|line| {
            let trimmed = line.trim_start();
            !trimmed.starts_with("//")
                && trimmed
                    .strip_prefix("let ")
                    .map_or(trimmed, str::trim_start)
                    .split_once('=')
                    .is_some_and(|(lhs, _)| lhs.trim().eq_ignore_ascii_case(clean_ident))
        });
    if !known_track {
        return Err(format!("Track '{track_id}' not found in script"));
    }

    let bpb = super::extract_source_beats_per_bar(source).max(0.25);
    let safe_start = start_beat.max(0.0);
    let safe_dur = duration_beats.max(0.25);
    let bar_num = (safe_start / bpb).floor() as u32 + 1;

    if is_audio_track_in_source(source, clean_ident, lens) {
        let wav_path = find_existing_audio_path_for_track(source, clean_ident)
            .unwrap_or_else(|| String::from(SILENCE_CLIP_WAV_REL_PATH));
        let (updated, _) = super::place_audio_clip_on_timeline_in_source(
            source,
            Some(clean_ident),
            safe_start,
            &wav_path,
            Some(safe_dur),
            None,
        )?;
        return Ok((
            crate::formatter::format_script(&updated),
            format!("{clean_ident}_bar{bar_num}"),
        ));
    }

    let mut working = String::from(source);
    let had_song = super::find_song_block_span(&working).is_some();
    if !had_song && !lens.sections.is_empty() {
        working = super::materialize_default_song_block(&working, lens);
    }

    let sec_name = {
        let created = unique_starter_section_name(lens, clean_ident, "clip");
        let dur_label = format_starter_section_bars((safe_dur / bpb).max(1.0));
        let pattern_line = if is_drum_track_in_source(&working, clean_ident, lens) {
            format!("{clean_ident} [x _ _ _  x _ _ _  x _ _ _  x _ _ _]")
        } else {
            format!("{clean_ident} [C4:4 E4:4 G4:4 B4:4]")
        };
        let sec_block = format!(
            r#"#{created} {dur_label} {{
    {pattern_line}
}}

"#
        );
        if let Some((song_start, _)) = super::find_song_block_span(&working) {
            working.insert_str(song_start, &sec_block);
        } else {
            if !working.ends_with('\n') {
                working.push('\n');
            }
            working.push('\n');
            working.push_str(&sec_block);
        }
        created
    };

    let clip_name = unique_song_clip_name(&working, clean_ident, bar_num);
    let updated_lens = crate::lens::extract_document_lens(&working);
    if super::find_song_block_span(&working).is_none() {
        if !working.ends_with('\n') {
            working.push('\n');
        }
        working.push_str(
            r#"song {
}
"#,
        );
    }
    let row = crate::ast::SongTrackRow {
        track: clean_ident.to_string(),
        pos: crate::ast::SongTimePos::bar(bar_num),
        content: crate::ast::SongClipContent::SectionRef(sec_name),
        props: vec![name_entry(clip_name.clone())],
        loc: crate::types::SourceLocation::default(),
        span: None,
    };
    let final_src = crate::lens::workspace::song_track_overlap::place_track_row_last_wins(
        &working,
        &updated_lens,
        row,
        (safe_start, safe_dur),
    )?;
    Ok((crate::formatter::format_script(&final_src), clip_name))
}
