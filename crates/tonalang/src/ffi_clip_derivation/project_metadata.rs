//! Project metadata, tempo map, comment pin, and CAS sample reference derivation (`Track AS.2`).

use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};

use super::{
    automation_points::{denormalize_curve_tag, extract_named_f64_arg, extract_named_symbol_arg},
    extract_clips_from_source_for_track, extract_clips_from_source_for_track_with_song_block,
    track_color_and_kind,
};
use crate::{
    collab::compute_sha256_hex,
    compile,
    ffi_studio_state::{
        StudioCommentPinState, StudioProjectMetadata, StudioTempoNodeState, StudioTrackMixState,
    },
    lens::TonaDocumentLens,
    workspace::TonaWorkspace,
};

fn extract_initial_meter_string(source: &str) -> String {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let uncommented = trimmed.split("//").next().unwrap_or("").trim();
        for prefix in ["meter:", "time_signature:", "time_sig:"] {
            if let Some(rest) = uncommented.strip_prefix(prefix) {
                let val = rest.trim().trim_end_matches(';').trim();
                if val.contains('/') {
                    return String::from(val);
                }
            }
        }
    }
    String::from("4/4")
}

fn extract_tempo_map_from_source(
    source: &str,
    lens: &TonaDocumentLens,
    maybe_song_block: Option<&crate::ast::SongBlock>,
) -> Vec<StudioTempoNodeState> {
    let base_ts = extract_initial_meter_string(source);
    let meter_changes = crate::lens::workspace::extract_song_meter_changes(source);
    let ts_at_bar = |bar_f64: f64| -> String {
        let bar_u32 = bar_f64.floor().max(1.0) as u32;
        meter_changes
            .iter()
            .rev()
            .find(|(b, _, _)| *b <= bar_u32)
            .map_or_else(|| base_ts.clone(), |(_, n, d)| format!("{n}/{d}"))
    };

    let mut nodes = vec![StudioTempoNodeState {
        bar: 1.0,
        bpm: lens.bpm.clamp(20.0, 300.0),
        curve_to_next: String::from("linear"),
        time_signature: ts_at_bar(1.0),
    }];

    if let Some(sb) = maybe_song_block {
        let default_bpb = crate::lens::workspace::extract_source_beats_per_bar(source).max(0.25);
        let meter_map = crate::lens::workspace::LensMeterMap::from_rows(&sb.rows, default_bpb);
        for row in &sb.rows {
            if let crate::ast::SongRow::Automation(lane) = row
                && lane.target.trim().eq_ignore_ascii_case("bpm")
            {
                for pt in &lane.points {
                    let Some(bpm_val) = pt.value.num.or_else(|| match pt.value.raw.trim().parse::<f64>() {
                        Ok(v) if v.is_finite() => Some(v),
                        Ok(_) => None,
                        Err(err) => {
                            tracing::trace!(error = %err, "Skipping non-numeric bpm lane value");
                            None
                        }
                    }) else {
                        continue;
                    };
                    let bar = meter_map.pos_to_bar_f64(&pt.pos).max(1.0);
                    let curve = pt.curve.as_deref().map_or_else(
                        || String::from("sCurve"),
                        |c| denormalize_curve_tag(c.trim_start_matches('#')),
                    );
                    let ts = ts_at_bar(bar);
                    if let Some(existing) = nodes.iter_mut().find(|n| (n.bar - bar).abs() < 0.05) {
                        existing.bpm = bpm_val.clamp(20.0, 300.0);
                        existing.curve_to_next = curve;
                        existing.time_signature = ts;
                    } else {
                        nodes.push(StudioTempoNodeState {
                            bar,
                            bpm: bpm_val.clamp(20.0, 300.0),
                            curve_to_next: curve,
                            time_signature: ts,
                        });
                    }
                }
            }
        }
    }

    for line in source.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("master.tempo_ramp(") {
            continue;
        }
        let Some(bar) = extract_named_f64_arg(trimmed, "bar") else {
            continue;
        };
        let Some(bpm) = extract_named_f64_arg(trimmed, "bpm") else {
            continue;
        };
        let curve = extract_named_symbol_arg(trimmed, "curve")
            .map_or_else(|| String::from("linear"), |c| denormalize_curve_tag(&c));
        let ts =
            extract_named_symbol_arg(trimmed, "time_signature").unwrap_or_else(|| ts_at_bar(bar));
        if let Some(existing) = nodes.iter_mut().find(|n| (n.bar - bar).abs() < 0.1) {
            existing.bpm = bpm;
            existing.curve_to_next = curve;
            existing.time_signature = ts;
        } else {
            nodes.push(StudioTempoNodeState {
                bar,
                bpm,
                curve_to_next: curve,
                time_signature: ts,
            });
        }
    }

    nodes.sort_by(|a, b| a.bar.total_cmp(&b.bar));
    nodes
}

fn extract_comment_pins_from_source(source: &str) -> Vec<StudioCommentPinState> {
    let mut pins = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let Some(after_pin) = trimmed
            .strip_prefix("// @pin ")
            .or_else(|| trimmed.strip_prefix("/// @pin "))
        else {
            continue;
        };
        let (meta_part, summary_part) = after_pin.split_once(':').unwrap_or((after_pin, ""));
        let mut pin_id = format!("pin_{idx}");
        let mut track_id = String::from("master");
        let mut bar_position = 1.0_f64;
        let mut end_bar = 2.0_f64;
        let mut author_name = String::from("Producer");
        let mut author_color_hex = String::from("#5B9BD5");

        for token in meta_part.split_whitespace() {
            if let Some((k, v)) = token.split_once('=') {
                match k {
                    "id" => pin_id = String::from(v),
                    "track" => track_id = String::from(v),
                    "bar" => {
                        if let Some((s, e)) = v.split_once("..") {
                            bar_position = s.parse::<f64>().unwrap_or(1.0);
                            end_bar = e.parse::<f64>().unwrap_or(bar_position + 1.0);
                        } else {
                            bar_position = v.parse::<f64>().unwrap_or(1.0);
                            end_bar = bar_position + 1.0;
                        }
                    }
                    "author" => author_name = String::from(v),
                    "color" => author_color_hex = String::from(v),
                    _ => {}
                }
            }
        }

        pins.push(StudioCommentPinState {
            pin_id,
            track_id,
            bar_position,
            end_bar,
            author_name,
            author_color_hex,
            summary: String::from(summary_part.trim()),
            resolved: false,
            replies: Vec::new(),
        });
    }
    pins
}

fn extract_sample_cas_refs_from_sources(
    master_source: &str,
    workspace: &TonaWorkspace,
) -> BTreeMap<String, String> {
    let mut refs = BTreeMap::new();
    let all_sources =
        core::iter::once(master_source).chain(workspace.track_sources.values().map(String::as_str));

    for src in all_sources {
        let mut rest = src;
        while let Some(q1) = rest.find('"') {
            let after_q1 = &rest[q1 + 1..];
            let Some(q2) = after_q1.find('"') else {
                break;
            };
            let literal = &after_q1[..q2];
            let lower = literal.to_ascii_lowercase();
            let is_audio_asset = lower.starts_with("samples/")
                || std::path::Path::new(literal)
                    .extension()
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("wav")
                            || ext.eq_ignore_ascii_case("flac")
                            || ext.eq_ignore_ascii_case("ogg")
                            || ext.eq_ignore_ascii_case("mp3")
                            || ext.eq_ignore_ascii_case("aiff")
                    });
            if is_audio_asset {
                refs.insert(String::from(literal), compute_sha256_hex(literal));
            }
            rest = &after_q1[q2 + 1..];
        }
    }
    refs
}

/// Derives `StudioProjectMetadata` directly from `master_source` and `workspace` (`Track AS.2`).
#[must_use]
pub fn derive_project_metadata_from_workspace(
    master_source: &str,
    workspace: &TonaWorkspace,
    existing_meta: Option<&StudioProjectMetadata>,
) -> StudioProjectMetadata {
    let compile_res = compile(master_source);
    let master_lens =
        crate::lens::extract_document_lens_with_compile_result(master_source, &compile_res);
    let maybe_song_block = compile_res.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            crate::types::ast::Statement::Song(sb) => Some(sb.clone()),
            _ => None,
        })
    });
    let compiled_master = compile_res.graph;

    let mut track_mix_states = Vec::new();
    let mut arrangement_clips = BTreeMap::new();
    let mut workspace_track_files = vec![String::from("main.tona")];

    for track_entry in &workspace.manifest.tracks {
        if !workspace_track_files.contains(&track_entry.source_file) {
            workspace_track_files.push(track_entry.source_file.clone());
        }
        let existing_strip = existing_meta.and_then(|m| {
            m.track_mix_states
                .iter()
                .find(|t| t.track_id == track_entry.id)
        });
        track_mix_states.push(StudioTrackMixState {
            track_id: track_entry.id.clone(),
            track_name: track_entry.name.clone(),
            color_hex: track_entry.color_hex.clone(),
            volume_db: existing_strip
                .map_or_else(|| f64::from(track_entry.volume_db), |s| s.volume_db),
            pan: existing_strip.map_or_else(|| f64::from(track_entry.pan), |s| s.pan),
            muted: existing_strip.map_or(track_entry.is_muted, |s| s.muted),
            soloed: existing_strip.map_or(track_entry.is_soloed, |s| s.soloed),
            armed: existing_strip.is_some_and(|s| s.armed),
            send_reverb: existing_strip.map_or(0.15, |s| s.send_reverb),
            send_delay: existing_strip.map_or(0.10, |s| s.send_delay),
            output_bus: existing_strip
                .map_or_else(|| String::from("Master"), |s| s.output_bus.clone()),
            file_path: track_entry.source_file.clone(),
        });

        let mut clips = extract_clips_from_source_for_track_with_song_block(
            &track_entry.id,
            master_source,
            &master_lens,
            compiled_master.as_ref(),
            maybe_song_block.as_ref(),
        );
        if clips.is_empty()
            && let Some(track_src) = workspace.track_sources.get(&track_entry.id)
        {
            let track_compile = compile(track_src);
            let track_lens =
                crate::lens::extract_document_lens_with_compile_result(track_src, &track_compile);
            let compiled_track = track_compile.graph;
            clips = if maybe_song_block.is_some() {
                extract_clips_from_source_for_track_with_song_block(
                    &track_entry.id,
                    track_src,
                    &track_lens,
                    compiled_track.as_ref(),
                    maybe_song_block.as_ref(),
                )
            } else {
                extract_clips_from_source_for_track(
                    &track_entry.id,
                    track_src,
                    &track_lens,
                    compiled_track.as_ref(),
                )
            };
        }
        arrangement_clips.insert(track_entry.id.clone(), clips);
    }

    for inst in &master_lens.instruments {
        let per_lane_path = format!("tracks/{}.tona", inst.instrument_id);
        if !workspace_track_files.contains(&per_lane_path) {
            workspace_track_files.push(per_lane_path.clone());
        }
        if !track_mix_states
            .iter()
            .any(|t| t.track_id == inst.instrument_id)
        {
            let (_, color_hex) =
                track_color_and_kind(&inst.instrument_id, &inst.instrument_id, &master_lens);
            let existing_strip = existing_meta.and_then(|m| {
                m.track_mix_states
                    .iter()
                    .find(|t| t.track_id == inst.instrument_id)
            });
            track_mix_states.push(StudioTrackMixState {
                track_id: inst.instrument_id.clone(),
                track_name: inst.instrument_id.clone(),
                color_hex: String::from(color_hex),
                volume_db: existing_strip.map_or(0.0, |s| s.volume_db),
                pan: existing_strip.map_or(0.0, |s| s.pan),
                muted: existing_strip.is_some_and(|s| s.muted),
                soloed: existing_strip.is_some_and(|s| s.soloed),
                armed: existing_strip.is_some_and(|s| s.armed),
                send_reverb: existing_strip.map_or(0.15, |s| s.send_reverb),
                send_delay: existing_strip.map_or(0.10, |s| s.send_delay),
                output_bus: existing_strip
                    .map_or_else(|| String::from("Master"), |s| s.output_bus.clone()),
                file_path: per_lane_path,
            });
        }
        let clips = extract_clips_from_source_for_track_with_song_block(
            &inst.instrument_id,
            master_source,
            &master_lens,
            compiled_master.as_ref(),
            maybe_song_block.as_ref(),
        );
        arrangement_clips.insert(inst.instrument_id.clone(), clips);
    }

    let master_tempo_map =
        extract_tempo_map_from_source(master_source, &master_lens, maybe_song_block.as_ref());
    let mut comment_pins = extract_comment_pins_from_source(master_source);
    if let Some(prev) = existing_meta {
        for pin in &prev.comment_pins {
            if !comment_pins.iter().any(|p| p.pin_id == pin.pin_id) {
                comment_pins.push(pin.clone());
            }
        }
    }

    let mut sample_cas_refs = extract_sample_cas_refs_from_sources(master_source, workspace);
    if let Some(prev) = existing_meta {
        for (k, v) in &prev.sample_cas_refs {
            sample_cas_refs.insert(k.clone(), v.clone());
        }
    }

    let preferences_json =
        existing_meta.map_or_else(|| String::from("{}"), |m| m.preferences_json.clone());

    StudioProjectMetadata {
        track_mix_states,
        arrangement_clips,
        master_tempo_map,
        comment_pins,
        workspace_track_files,
        preferences_json,
        sample_cas_refs,
    }
}
