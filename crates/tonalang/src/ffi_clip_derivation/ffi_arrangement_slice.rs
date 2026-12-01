use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    Program, SongClipContent, SongClipProp, SongClipPropEntry, SongRow, extract_document_lens,
    is_track_honestly_active_in_section, song_block_has_timeline_placements,
    waveform_pyramid::{CompactClipWaveformPyramid, lookup_sample_buffer, parse_pitch_semitones},
};
use crate::{
    lens::{
        TonaDocumentLens,
        workspace::song_mutations::{
            LensMeterMap, audio_sample_basename,
            clip_resolution::{
                SongClipOrigin, SongTrackRef, resolve_song_track_clips_with_meter_and_audio,
            },
            extract_source_beats_per_bar,
        },
    },
    runtime::SampleBuffer,
};

/// Strongly-typed bounds and timing for an arrangement timeline clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArrangementClipBounds {
    pub start_bar: f64,
    pub start_beat: f64,
    pub length_bars: f64,
    pub length_beats: f64,
}

/// A derived timeline clip item from a track row or section fallback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementClipItem {
    pub clip_id: String,
    pub track_id: String,
    pub label: String,
    pub content: SongClipContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_display_name: Option<String>,
    pub start_bar: f64,
    pub start_beat: f64,
    pub length_bars: f64,
    pub length_beats: f64,
    pub slip_offset_beats: f64,
    pub loop_length_bars: f64,
    #[serde(default)]
    pub loop_enabled: bool,
    pub is_rest: bool,
    pub is_muted: bool,
    pub gain_db: f64,
    pub fade_in_beats: f64,
    pub fade_in_curve: Option<String>,
    pub fade_out_beats: f64,
    pub fade_out_curve: Option<String>,
    pub color: Option<String>,
    pub warp: Option<String>,
    pub bpm: Option<f64>,
    pub pitch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_semitones: Option<f64>,
    pub reverse: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_pyramid: Option<CompactClipWaveformPyramid>,
    pub row_span: Option<(usize, usize)>,
    pub props: Vec<SongClipPropEntry>,
}

impl ArrangementClipItem {
    #[must_use]
    pub const fn new(
        clip_id: String,
        track_id: String,
        label: String,
        content: SongClipContent,
        bounds: ArrangementClipBounds,
    ) -> Self {
        let loop_enabled = !matches!(content, SongClipContent::AudioFile(_));
        Self {
            clip_id,
            track_id,
            label,
            content,
            sample_path: None,
            sample_display_name: None,
            start_bar: bounds.start_bar,
            start_beat: bounds.start_beat,
            length_bars: bounds.length_bars,
            length_beats: bounds.length_beats,
            slip_offset_beats: 0.0,
            loop_length_bars: bounds.length_bars,
            loop_enabled,
            is_rest: false,
            is_muted: false,
            gain_db: 0.0,
            fade_in_beats: 0.0,
            fade_in_curve: None,
            fade_out_beats: 0.0,
            fade_out_curve: None,
            color: None,
            warp: None,
            bpm: None,
            pitch: None,
            pitch_semitones: None,
            reverse: false,
            waveform_pyramid: None,
            row_span: None,
            props: Vec::new(),
        }
    }
}

/// A derived arrangement section item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementSectionItem {
    pub section_name: String,
    pub start_bar: f64,
    pub start_beat: f64,
    pub length_bars: f64,
    pub length_beats: f64,
    pub repeats: u32,
    pub morph_bars: Option<f64>,
    pub morph_beats: Option<f64>,
    pub row_span: Option<(usize, usize)>,
    pub props: Vec<SongClipPropEntry>,
}

/// A timeline cue marker item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementMarkerItem {
    pub label: String,
    pub start_bar: f64,
    pub start_beat: f64,
    pub row_span: Option<(usize, usize)>,
}

/// A transport loop region brace item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementLoopBrace {
    pub start_bar: f64,
    pub start_beat: f64,
    pub end_bar: f64,
    pub end_beat: f64,
    pub enabled: bool,
    pub row_span: Option<(usize, usize)>,
}

/// A breakpoint automation lane point item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementLanePoint {
    pub pos_bar: f64,
    pub pos_beat: f64,
    pub value_raw: String,
    pub value_num: Option<f64>,
    pub curve: Option<String>,
    pub point_span: Option<(usize, usize)>,
}

/// A song-time breakpoint automation lane item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementAutomationLane {
    pub target: String,
    pub points: Vec<ArrangementLanePoint>,
    pub row_span: Option<(usize, usize)>,
}

/// Pure-AST projection of the song timeline arrangement (`SPEC.md` §13, §14).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementSlice {
    pub clips: Vec<ArrangementClipItem>,
    pub sections: Vec<ArrangementSectionItem>,
    pub markers: Vec<ArrangementMarkerItem>,
    pub loop_brace: Option<ArrangementLoopBrace>,
    pub automation_lanes: Vec<ArrangementAutomationLane>,
    pub has_song_block: bool,
    pub block_span: Option<(usize, usize)>,
}

/// Derives an [`ArrangementSlice`] directly from the `SongBlock` AST in `ast`
/// or falls back to sequential document sections when `song { }` is omitted (`SPEC.md` §13).
#[must_use]
pub fn derive_arrangement_slice(source: &str, ast: &Program) -> ArrangementSlice {
    derive_arrangement_slice_with_sample_lookup(source, ast, |_| None)
}

/// Derives an [`ArrangementSlice`] delegating per-track clip resolution to [`resolve_song_track_clips_with_meter_and_audio`].
///
/// Ensures section expansion, rest subtraction, `clip_id` assignment, and decoded audio waveform
/// pyramids match `extract_clips_from_source_for_track` (`[P0-4]`).
#[must_use]
pub fn derive_arrangement_slice_with_sample_lookup<'a, F>(
    source: &str,
    ast: &Program,
    mut sample_lookup: F,
) -> ArrangementSlice
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let default_bpb = extract_source_beats_per_bar(source).max(0.25);
    let lens = extract_document_lens(source);

    let maybe_song_block = ast.body.iter().find_map(|stmt| match stmt {
        crate::types::ast::Statement::Song(sb) => Some(sb),
        _ => None,
    });

    let mut sections = Vec::new();
    let mut clips = Vec::new();

    if let Some(sb) = maybe_song_block {
        let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
        let mut markers = Vec::new();
        let mut loop_brace = None;
        let mut automation_lanes = Vec::new();
        let mut cursor_beat = 0.0_f64;

        for row in &sb.rows {
            match row {
                SongRow::Section(sec) => {
                    let start_beat = sec
                        .pos
                        .as_ref()
                        .map_or(cursor_beat, |p| meter_map.pos_to_beats(p));
                    let local_bpb = meter_map.bpb_at_beat(start_beat).max(0.25);
                    let start_bar =
                        meter_map.pos_to_bar_f64(&meter_map.beats_to_song_time_pos(start_beat));
                    let len_beats = if let Some(d) = &sec.dur {
                        meter_map.duration_at_beat(d, start_beat)
                    } else if let Some(sl) = lens.sections.iter().find(|s| {
                        s.name
                            .trim_start_matches('#')
                            .eq_ignore_ascii_case(sec.section_name.trim_start_matches('#'))
                    }) {
                        sl.duration_beats
                    } else {
                        8.0 * local_bpb
                    };
                    let len_bars = len_beats / local_bpb;
                    let repeats = sec.repeats.max(1);
                    sections.push(ArrangementSectionItem {
                        section_name: sec.section_name.clone(),
                        start_bar,
                        start_beat,
                        length_bars: len_bars,
                        length_beats: len_beats,
                        repeats,
                        morph_bars: sec.morph.as_ref().map(|m| m.to_bars(local_bpb)),
                        morph_beats: sec
                            .morph
                            .as_ref()
                            .map(|m| meter_map.duration_at_beat(m, start_beat)),
                        row_span: sec.span,
                        props: sec.props.clone(),
                    });
                    cursor_beat = start_beat + (len_beats * f64::from(repeats));
                }
                SongRow::Marker(m) => {
                    markers.push(ArrangementMarkerItem {
                        label: m.label.clone(),
                        start_bar: meter_map.pos_to_bar_f64(&m.pos),
                        start_beat: meter_map.pos_to_beats(&m.pos),
                        row_span: m.span,
                    });
                }
                SongRow::Loop(l) => {
                    loop_brace = Some(ArrangementLoopBrace {
                        start_bar: meter_map.pos_to_bar_f64(&l.start),
                        start_beat: meter_map.pos_to_beats(&l.start),
                        end_bar: meter_map.pos_to_bar_f64(&l.end),
                        end_beat: meter_map.pos_to_beats(&l.end),
                        enabled: l.enabled,
                        row_span: l.span,
                    });
                }
                SongRow::Automation(a) => {
                    let points = a
                        .points
                        .iter()
                        .map(|p| ArrangementLanePoint {
                            pos_bar: meter_map.pos_to_bar_f64(&p.pos),
                            pos_beat: meter_map.pos_to_beats(&p.pos),
                            value_raw: p.value.raw.clone(),
                            value_num: p.value.num,
                            curve: p.curve.clone(),
                            point_span: p.span,
                        })
                        .collect();
                    automation_lanes.push(ArrangementAutomationLane {
                        target: a.target.clone(),
                        points,
                        row_span: a.span,
                    });
                }
                SongRow::Track(_) | SongRow::Rest(_) => {}
            }
        }

        let mut track_ids: Vec<String> = lens
            .instruments
            .iter()
            .map(|i| i.instrument_id.clone())
            .collect();
        for row in &sb.rows {
            if let SongRow::Track(trk) = row
                && !matches!(trk.content, SongClipContent::Rest)
                && !track_ids.iter().any(|t| t.eq_ignore_ascii_case(&trk.track))
            {
                track_ids.push(trk.track.clone());
            }
        }

        let song_bpm = lens.bpm.clamp(20.0, 300.0);
        for tid in &track_ids {
            let track_ref = SongTrackRef {
                track_id: tid,
                ident: tid,
            };
            let resolved_clips = resolve_song_track_clips_with_meter_and_audio(
                &sb.rows,
                track_ref,
                &lens,
                &meter_map,
                |path, from_beats, _row_bpb| {
                    let buf = lookup_sample_buffer(path, &mut sample_lookup)?;
                    let sr = f64::from(buf.sample_rate.max(1.0));
                    let frames = buf.data.len() / buf.channels.max(1);
                    let secs = (frames as f64) / sr;
                    let raw_beats = secs * (song_bpm / 60.0) - from_beats;
                    (raw_beats > 0.0625).then_some(raw_beats)
                },
            );
            for resolved in resolved_clips {
                if let SongClipOrigin::SectionRow { ref section, .. } = resolved.origin
                    && !is_track_honestly_active_in_section(&lens, source, section, track_ref)
                {
                    continue;
                }
                let local_bpb = meter_map.bpb_at_beat(resolved.start_beat).max(0.25);
                let len_beats = resolved.length_beats();
                let len_bars = len_beats / local_bpb;
                let start_bar = meter_map
                    .pos_to_bar_f64(&meter_map.beats_to_song_time_pos(resolved.start_beat));
                let bounds = ArrangementClipBounds {
                    start_bar,
                    start_beat: resolved.start_beat,
                    length_bars: len_bars,
                    length_beats: len_beats,
                };

                let row_opt = match resolved.origin {
                    SongClipOrigin::TrackRow { row_idx } => match sb.rows.get(row_idx) {
                        Some(SongRow::Track(trk)) => Some(trk),
                        _ => None,
                    },
                    _ => None,
                };
                let sec_opt = match resolved.origin {
                    SongClipOrigin::SectionRow { row_idx, .. } => match sb.rows.get(row_idx) {
                        Some(SongRow::Section(s)) => Some(s),
                        _ => None,
                    },
                    _ => None,
                };

                let content = match (&resolved.origin, row_opt) {
                    (SongClipOrigin::SectionRow { section, .. }, _) => {
                        SongClipContent::SectionRef(format!("#{section}"))
                    }
                    (_, Some(trk)) => trk.content.clone(),
                    _ => SongClipContent::SectionRef(String::from("#main")),
                };
                let (sample_path, sample_display_name) = match &content {
                    SongClipContent::AudioFile(path) => (
                        Some(path.clone()),
                        Some(String::from(audio_sample_basename(path))),
                    ),
                    _ => (None, None),
                };
                let custom_name = row_opt.and_then(|trk| {
                    trk.name()
                        .filter(|n| *n != resolved.default_derived_id.as_str())
                });
                let label = if let Some(user_lbl) = custom_name {
                    String::from(user_lbl)
                } else if let Some(ref disp) = sample_display_name {
                    disp.clone()
                } else {
                    match &content {
                        SongClipContent::SectionRef(sec) => {
                            format!("#{} · {tid}", sec.trim_start_matches('#'))
                        }
                        other => other.display_str(),
                    }
                };

                let mut item = ArrangementClipItem::new(
                    resolved.clip_id.clone(),
                    tid.clone(),
                    label,
                    content.clone(),
                    bounds,
                );
                item.sample_path.clone_from(&sample_path);
                item.sample_display_name = sample_display_name;
                item.slip_offset_beats = resolved.from_beats;
                let dur_beats_at = |d: &crate::ast::SongDuration| {
                    meter_map.duration_at_beat(d, resolved.start_beat)
                };
                item.loop_enabled = match &content {
                    SongClipContent::AudioFile(_) => {
                        row_opt.is_some_and(|t| t.loop_dur().is_some())
                    }
                    _ => true,
                };
                item.loop_length_bars = row_opt
                    .and_then(|t| t.loop_dur())
                    .or_else(|| sec_opt.and_then(|s| s.loop_dur()))
                    .map_or(len_bars, |l| dur_beats_at(l) / local_bpb);
                item.gain_db = row_opt
                    .and_then(crate::ast::SongTrackRow::gain_db)
                    .or_else(|| sec_opt.and_then(crate::ast::SongSectionRow::gain_db))
                    .unwrap_or(0.0);
                item.fade_in_beats = row_opt
                    .and_then(|t| t.fade_in().map(|(d, _)| dur_beats_at(d)))
                    .or_else(|| sec_opt.and_then(|s| s.fade_in().map(|(d, _)| dur_beats_at(d))))
                    .unwrap_or(0.0);
                item.fade_in_curve = row_opt
                    .and_then(|t| t.fade_in().and_then(|(_, c)| c.map(String::from)))
                    .or_else(|| {
                        sec_opt.and_then(|s| s.fade_in().and_then(|(_, c)| c.map(String::from)))
                    });
                item.fade_out_beats = row_opt
                    .and_then(|t| t.fade_out().map(|(d, _)| dur_beats_at(d)))
                    .or_else(|| sec_opt.and_then(|s| s.fade_out().map(|(d, _)| dur_beats_at(d))))
                    .unwrap_or(0.0);
                item.fade_out_curve = row_opt
                    .and_then(|t| t.fade_out().and_then(|(_, c)| c.map(String::from)))
                    .or_else(|| {
                        sec_opt.and_then(|s| s.fade_out().and_then(|(_, c)| c.map(String::from)))
                    });
                item.is_muted = row_opt.map_or_else(
                    || sec_opt.is_some_and(crate::ast::SongSectionRow::is_muted),
                    crate::ast::SongTrackRow::is_muted,
                );
                item.color = row_opt
                    .and_then(crate::ast::SongTrackRow::color)
                    .or_else(|| sec_opt.and_then(crate::ast::SongSectionRow::color))
                    .map(String::from);
                item.is_rest = false;
                if let Some(trk) = row_opt {
                    item.warp = trk.props.iter().find_map(|p| match &p.prop {
                        SongClipProp::Warp(w) => Some(w.clone()),
                        _ => None,
                    });
                    item.bpm = trk.props.iter().find_map(|p| match &p.prop {
                        SongClipProp::Bpm(b) => Some(*b),
                        _ => None,
                    });
                    item.pitch = trk.props.iter().find_map(|p| match &p.prop {
                        SongClipProp::Pitch(pi) => Some(
                            pi.trim_end_matches("semitones")
                                .trim_end_matches("semitone")
                                .trim_end_matches('.')
                                .to_string(),
                        ),
                        _ => None,
                    });
                    item.pitch_semitones = item.pitch.as_deref().and_then(parse_pitch_semitones);
                    item.reverse = trk.is_reversed();
                    item.row_span = trk.span;
                    item.props.clone_from(&trk.props);
                } else if let Some(sec) = sec_opt {
                    item.row_span = sec.span;
                    item.props.clone_from(&sec.props);
                }
                if let Some(ref sp) = sample_path
                    && let Some(buf) = lookup_sample_buffer(sp, &mut sample_lookup)
                {
                    item.waveform_pyramid =
                        Some(CompactClipWaveformPyramid::from_sample_buffer(buf));
                }
                clips.push(item);
            }
        }

        for (r_idx, row) in sb.rows.iter().enumerate() {
            let (rst_track, rst_pos, rst_dur, rst_span) = match row {
                SongRow::Rest(rst) => (&rst.track, &rst.pos, rst.dur.as_ref(), rst.span),
                SongRow::Track(trk) if matches!(trk.content, SongClipContent::Rest) => {
                    (&trk.track, &trk.pos, trk.dur(), trk.span)
                }
                _ => continue,
            };
            let start_beat = meter_map.pos_to_beats(rst_pos);
            let start_bar = meter_map.pos_to_bar_f64(rst_pos);
            let local_bpb = meter_map.bpb_at_beat(start_beat).max(0.25);
            let len_beats = rst_dur.map_or(4.0 * local_bpb, |d| {
                meter_map.duration_at_beat(d, start_beat)
            });
            let bounds = ArrangementClipBounds {
                start_bar,
                start_beat,
                length_bars: len_beats / local_bpb,
                length_beats: len_beats,
            };
            let mut rest_item = ArrangementClipItem::new(
                format!("{rst_track}_rest_{r_idx}"),
                rst_track.clone(),
                String::from("_"),
                SongClipContent::Rest,
                bounds,
            );
            rest_item.is_rest = true;
            rest_item.loop_enabled = false;
            rest_item.row_span = rst_span;
            clips.push(rest_item);
        }

        if !song_block_has_timeline_placements(sb) {
            populate_sections_fallback(source, &lens, default_bpb, &mut sections, &mut clips);
        }

        ArrangementSlice {
            clips,
            sections,
            markers,
            loop_brace,
            automation_lanes,
            has_song_block: true,
            block_span: sb.span,
        }
    } else {
        populate_sections_fallback(source, &lens, default_bpb, &mut sections, &mut clips);

        ArrangementSlice {
            clips,
            sections,
            markers: Vec::new(),
            loop_brace: None,
            automation_lanes: Vec::new(),
            has_song_block: false,
            block_span: None,
        }
    }
}

fn populate_sections_fallback(
    source: &str,
    lens: &TonaDocumentLens,
    default_bpb: f64,
    sections: &mut Vec<ArrangementSectionItem>,
    clips: &mut Vec<ArrangementClipItem>,
) {
    let mut cursor_bar = 1.0_f64;
    let mut cursor_beat = 0.0_f64;
    for sec in &lens.sections {
        let len_bars = sec.duration_beats / default_bpb;
        let len_beats = sec.duration_beats;
        sections.push(ArrangementSectionItem {
            section_name: sec.name.clone(),
            start_bar: cursor_bar,
            start_beat: cursor_beat,
            length_bars: len_bars,
            length_beats: len_beats,
            repeats: 1,
            morph_bars: None,
            morph_beats: None,
            row_span: Some((sec.statement_span.start_byte, sec.statement_span.end_byte)),
            props: Vec::new(),
        });

        for inst in &lens.instruments {
            let track_ref = SongTrackRef {
                track_id: &inst.instrument_id,
                ident: &inst.instrument_id,
            };
            if !is_track_honestly_active_in_section(lens, source, &sec.name, track_ref) {
                continue;
            }
            let bounds = ArrangementClipBounds {
                start_bar: cursor_bar,
                start_beat: cursor_beat,
                length_bars: len_bars,
                length_beats: len_beats,
            };
            let mut clip = ArrangementClipItem::new(
                format!("{}_{}", inst.instrument_id, sec.name.to_ascii_lowercase()),
                inst.instrument_id.clone(),
                format!(
                    "#{sec_name} · {id}",
                    sec_name = sec.name,
                    id = inst.instrument_id
                ),
                SongClipContent::SectionRef(sec.name.clone()),
                bounds,
            );
            clip.row_span = Some((sec.statement_span.start_byte, sec.statement_span.end_byte));
            clips.push(clip);
        }

        cursor_bar += len_bars;
        cursor_beat += len_beats;
    }
}
