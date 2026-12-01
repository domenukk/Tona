//! Standard MIDI File (`.mid` SMF Format 1) exporter and shared VLQ primitives (`M40.4`, `M41`).
//!
//! Emits Track 0 initial + mid-song time-signature (`0xFF 0x58`), key-signature (`0xFF 0x59`),
//! and tempo (`0xFF 0x51`) meta events, and per-track notes alongside CC1 modulation wheel
//! (`0xB0 0x01`), CC64 sustain pedal (`0xB0 0x40`), and 14-bit pitch-bend (`0xE0`) messages.

use alloc::{format, string::String, vec::Vec};

use super::{
    GM_DRUM_MIDI_CHANNEL, MAX_MIDI_BPM, MAX_TEMPO_MICROSECONDS, MELODIC_MIDI_CHANNELS,
    MICROSECONDS_PER_MINUTE, MIDI_32NDS_PER_QUARTER, MIDI_CLOCKS_PER_DOTTED_QUARTER,
    MIDI_CLOCKS_PER_EIGHTH, MIDI_CLOCKS_PER_QUARTER, MIDI_DEFAULT_OFF_VELOCITY, MIDI_EXPORT_PPQN,
    MIDI_MAX_VLQ_BYTES, MIN_MIDI_BPM, TonaWorkspace, collect_track_scheduled_notes,
    is_drum_workspace_track, resolve_workspace_time_signature,
};
use crate::ast::{SongAutomationLaneRow, SongRow, SongTimePos, Statement};

const MAX_SMF_TRACK_COUNT: usize = u16::MAX as usize;
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MIDI_STATUS_CONTROL_CHANGE: u8 = 0xB0;
const MIDI_STATUS_PITCH_BEND: u8 = 0xE0;
const MIDI_META_PREFIX: u8 = 0xFF;
const MIDI_META_TRACK_NAME: u8 = 0x03;
const MIDI_META_END_OF_TRACK: u8 = 0x2F;
const MIDI_META_SET_TEMPO: u8 = 0x51;
const MIDI_META_TIME_SIGNATURE: u8 = 0x58;
const MIDI_META_KEY_SIGNATURE: u8 = 0x59;
const MIDI_CC_MOD_WHEEL: u8 = 1;
const MIDI_CC_SUSTAIN_PEDAL: u8 = 64;
const MIDI_CC_MAX_VAL: u8 = 127;
const MIDI_PITCH_BEND_CENTER: f64 = 8_192.0;
const MIDI_PITCH_BEND_MAX: f64 = 16_383.0;
const MIDI_PITCH_BEND_RANGE_ST: f64 = 2.0;
const MAX_RAMP_SUBDIVISIONS: usize = 32;
const RAMP_STEP_BEATS: f64 = 0.25;
const QUARTERS_PER_WHOLE: f64 = 4.0;
const MIN_BEATS_PER_BAR: f64 = 0.25;
const TEMPO_DIFF_EPS: f64 = 0.01;
const CURVE_TAG_STEP: &str = "step";
const PARAM_START_BEAT_KEY: &str = "start_beat";
const PARAM_END_BEAT_KEY: &str = "end_beat";
const PARAM_NUMERATOR_KEY: &str = "numerator";
const PARAM_DENOMINATOR_KEY: &str = "denominator";
const TARGET_METER_ALIASES: &[&str] = &["meter", "time_sig", "time_signature"];
const TARGET_BPM_ALIASES: &[&str] = &["bpm", "master.bpm", "tempo", "master.tempo"];
const PARAM_CC1_ALIASES: &[&str] = &["vibrato_depth", "mod_wheel", "cc1", "modulation"];
const PARAM_CC64_ALIASES: &[&str] = &["sustain_pedal", "cc64", "hold_pedal", "damper", "sustain"];
const PARAM_PITCH_BEND_ALIASES: &[&str] = &["mpe_bend", "pitch_bend", "bend"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmfChannelEventKind {
    NoteOff { note: u8, velocity: u8 },
    ControlChange { controller: u8, value: u8 },
    PitchBend { lsb: u8, msb: u8 },
    NoteOn { note: u8, velocity: u8 },
}

impl SmfChannelEventKind {
    const fn sort_rank(self) -> u8 {
        match self {
            Self::NoteOff { .. } => 0,
            Self::ControlChange { .. } => 1,
            Self::PitchBend { .. } => 2,
            Self::NoteOn { .. } => 3,
        }
    }

    const fn sort_key_byte(self) -> u8 {
        match self {
            Self::NoteOff { note, .. } | Self::NoteOn { note, .. } => note,
            Self::ControlChange { controller, .. } => controller,
            Self::PitchBend { msb, .. } => msb,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawMidiTickEvent {
    tick: u32,
    channel: u8,
    kind: SmfChannelEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConductorMetaEventKind {
    TimeSignature([u8; 4]),
    KeySignature([u8; 2]),
    SetTempo(u32),
}

impl ConductorMetaEventKind {
    const fn sort_rank(self) -> u8 {
        match self {
            Self::TimeSignature(_) => 0,
            Self::KeySignature(_) => 1,
            Self::SetTempo(_) => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConductorMetaEvent {
    tick: u32,
    kind: ConductorMetaEventKind,
}

#[derive(Debug, Clone, Copy)]
struct ExportMeterSegment {
    start_bar: u32,
    start_beat: f64,
    num: u8,
    den: u8,
    beats_per_bar: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackControllerLaneKind {
    Cc1ModWheel,
    Cc64Sustain,
    PitchBend,
}

fn write_midi_vlq(out: &mut Vec<u8>, mut value: u32) {
    let mut bytes = [0_u8; 5];
    let mut count = 1usize;
    bytes[0] = (value & 0x7F) as u8;
    value >>= 7;
    while value > 0 && count < 5 {
        bytes[count] = ((value & 0x7F) as u8) | 0x80;
        value >>= 7;
        count += 1;
    }
    for idx in (0..count).rev() {
        out.push(bytes[idx]);
    }
}

pub(super) fn read_midi_vlq(bytes: &[u8], pos: &mut usize, limit: usize) -> Result<u32, String> {
    let mut value = 0_u32;
    for byte_idx in 0..MIDI_MAX_VLQ_BYTES {
        if *pos >= limit {
            return Err(String::from("Unexpected EOF while reading MIDI VLQ"));
        }
        let Some(&b) = bytes.get(*pos) else {
            return Err(String::from("Unexpected EOF while reading MIDI VLQ"));
        };
        *pos += 1;
        value = (value << 7) | u32::from(b & 0x7F);
        if (b & 0x80) == 0 {
            return Ok(value);
        }
        if byte_idx + 1 == MIDI_MAX_VLQ_BYTES {
            return Err(String::from(
                "Invalid MIDI VLQ: exceeds maximum 4-byte (28-bit) encoding",
            ));
        }
    }
    Err(String::from("Invalid MIDI VLQ"))
}

pub(super) fn beat_to_midi_tick(beat: f64) -> u32 {
    if !beat.is_finite() || beat <= 0.0 {
        return 0;
    }
    let scaled = (beat * f64::from(MIDI_EXPORT_PPQN)).round();
    if scaled >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        scaled as u32
    }
}

fn encode_time_signature_bytes(raw_num: u8, raw_den: u8) -> [u8; 4] {
    let num = raw_num.clamp(1, 64);
    let den_clamped = raw_den.clamp(1, 64);
    let den_pow2 = u32::from(den_clamped).next_power_of_two().trailing_zeros() as u8;
    let clocks_per_click = if den_pow2 == 3 && num >= 6 && num.is_multiple_of(3) {
        MIDI_CLOCKS_PER_DOTTED_QUARTER
    } else if den_pow2 == 3 {
        MIDI_CLOCKS_PER_EIGHTH
    } else {
        MIDI_CLOCKS_PER_QUARTER
    };
    [num, den_pow2, clocks_per_click, MIDI_32NDS_PER_QUARTER]
}

fn bpm_to_tempo_microseconds(bpm: f64) -> u32 {
    let safe_bpm = if bpm.is_finite() {
        bpm.clamp(MIN_MIDI_BPM, MAX_MIDI_BPM)
    } else {
        120.0
    };
    ((MICROSECONDS_PER_MINUTE / safe_bpm).round() as u32).clamp(1, MAX_TEMPO_MICROSECONDS)
}

fn encode_smf_key_signature(workspace: &TonaWorkspace) -> Option<[u8; 2]> {
    let root_raw = workspace.manifest.metadata.root_key.trim();
    let pitch_class: String = root_raw
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '#')
        .collect();
    let scale_low = workspace
        .manifest
        .metadata
        .scale
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    let is_minor = matches!(
        scale_low.as_str(),
        "minor" | "natural_minor" | "aeolian" | "harmonic_minor" | "melodic_minor" | "dorian"
    );
    let sf: i8 = if is_minor {
        match pitch_class.as_str() {
            "A" => 0,
            "E" => 1,
            "B" => 2,
            "F#" | "Gb" => 3,
            "C#" | "Db" => 4,
            "G#" => 5,
            "D#" | "Eb" => -6,
            "A#" | "Bb" => -5,
            "F" => -4,
            "C" => -3,
            "G" => -2,
            "D" => -1,
            "Ab" => -7,
            _ => return None,
        }
    } else {
        match pitch_class.as_str() {
            "C" => 0,
            "G" => 1,
            "D" => 2,
            "A" => 3,
            "E" => 4,
            "B" => 5,
            "F#" => 6,
            "Gb" => -6,
            "C#" => 7,
            "Db" => -5,
            "Ab" | "G#" => -4,
            "Eb" | "D#" => -3,
            "Bb" | "A#" => -2,
            "F" => -1,
            _ => return None,
        }
    };
    Some([sf as u8, u8::from(is_minor)])
}

fn parse_meter_value(val: &crate::ast::SongAutomationValue) -> Option<(u8, u8)> {
    if let Some((num, den)) = val.fraction
        && num >= 1
        && den >= 1
    {
        return Some((num.min(64) as u8, den.min(64) as u8));
    }
    let (n_str, d_str) = val.raw.trim().split_once('/')?;
    let num = match n_str.trim().parse::<u8>() {
        Ok(0) => return None,
        Ok(v) => v.min(64),
        Err(err) => {
            tracing::debug!(raw = %val.raw, error = %err, "Ignoring non-numeric meter numerator during SMF export");
            return None;
        }
    };
    let den = match d_str.trim().parse::<u8>() {
        Ok(0) => return None,
        Ok(v) => v.min(64),
        Err(err) => {
            tracing::debug!(raw = %val.raw, error = %err, "Ignoring non-numeric meter denominator during SMF export");
            return None;
        }
    };
    Some((num, den))
}

fn beats_per_bar_for_meter(num: u8, den: u8) -> f64 {
    (QUARTERS_PER_WHOLE * f64::from(num.max(1)) / f64::from(den.max(1))).max(MIN_BEATS_PER_BAR)
}

fn build_export_meter_segments(
    workspace: &TonaWorkspace,
    initial_meter: (u8, u8),
) -> Vec<ExportMeterSegment> {
    let mut raw: Vec<(u32, u8, u8)> = Vec::new();
    let prog = crate::parser::parse_script_lenient(&workspace.master_source);
    for stmt in &prog.body {
        let Statement::Song(sb) = stmt else { continue };
        for row in &sb.rows {
            let SongRow::Automation(lane) = row else {
                continue;
            };
            let target_low = lane.target.trim().to_ascii_lowercase();
            if !TARGET_METER_ALIASES.contains(&target_low.as_str()) {
                continue;
            }
            for pt in &lane.points {
                if let Some((num, den)) = parse_meter_value(&pt.value) {
                    let bar = pt.pos.bar.max(1);
                    if let Some(existing) = raw.iter_mut().find(|item| item.0 == bar) {
                        *existing = (bar, num, den);
                    } else {
                        raw.push((bar, num, den));
                    }
                }
            }
        }
    }
    raw.sort_by_key(|item| item.0);
    let mut segs: Vec<ExportMeterSegment> = Vec::with_capacity(raw.len() + 1);
    if raw.first().is_none_or(|first| first.0 > 1) {
        segs.push(ExportMeterSegment {
            start_bar: 1,
            start_beat: 0.0,
            num: initial_meter.0.max(1),
            den: initial_meter.1.max(1),
            beats_per_bar: beats_per_bar_for_meter(initial_meter.0, initial_meter.1),
        });
    }
    for (bar, num, den) in raw {
        let start_beat = segs.last().map_or(0.0, |prev| {
            prev.start_beat + f64::from(bar.saturating_sub(prev.start_bar)) * prev.beats_per_bar
        });
        segs.push(ExportMeterSegment {
            start_bar: bar,
            start_beat,
            num,
            den,
            beats_per_bar: beats_per_bar_for_meter(num, den),
        });
    }
    segs
}

fn song_pos_to_beats_with_meter(pos: &SongTimePos, meter_segs: &[ExportMeterSegment]) -> f64 {
    let bar = pos.bar.max(1);
    let mut active = meter_segs[0];
    for &seg in &meter_segs[1..] {
        if seg.start_bar <= bar {
            active = seg;
        } else {
            break;
        }
    }
    let bar_beats =
        active.start_beat + f64::from(bar.saturating_sub(active.start_bar)) * active.beats_per_bar;
    let beat_off = f64::from(pos.beat.unwrap_or(1).saturating_sub(1));
    let rel_off = pos
        .offset
        .as_ref()
        .map_or(0.0, |off| off.to_beats(active.beats_per_bar));
    (bar_beats + beat_off + rel_off).max(0.0)
}

fn is_step_curve(curve: Option<&str>) -> bool {
    curve
        .map(|c| c.trim().trim_start_matches('#').to_ascii_lowercase())
        .is_some_and(|c| c == CURVE_TAG_STEP)
}

fn collect_lane_sampled_points(
    lane: &SongAutomationLaneRow,
    meter_segs: &[ExportMeterSegment],
    default_step_hold: bool,
) -> Vec<(u32, f64)> {
    let mut raw: Vec<(f64, f64, bool)> = Vec::new();
    for pt in &lane.points {
        if let Some(val) = pt.value.num
            && val.is_finite()
        {
            let beat = song_pos_to_beats_with_meter(&pt.pos, meter_segs);
            let step = pt
                .curve
                .as_deref()
                .map_or(default_step_hold, |c| is_step_curve(Some(c)));
            raw.push((beat, val, step));
        }
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(u32, f64)> = Vec::new();
    for (idx, &(beat, val, _)) in raw.iter().enumerate() {
        out.push((beat_to_midi_tick(beat), val));
        if let Some(&(next_beat, next_val, next_is_step)) = raw.get(idx + 1)
            && !next_is_step
            && next_beat > beat + RAMP_STEP_BEATS
            && (next_val - val).abs() > TEMPO_DIFF_EPS
        {
            let span = next_beat - beat;
            let subdivs =
                ((span / RAMP_STEP_BEATS).floor() as usize).clamp(1, MAX_RAMP_SUBDIVISIONS);
            for step_i in 1..subdivs {
                let frac = (step_i as f64) / (subdivs as f64);
                let sample_beat = beat + span * frac;
                let sample_val = val + (next_val - val) * frac;
                out.push((beat_to_midi_tick(sample_beat), sample_val));
            }
        }
    }
    out
}

fn collect_conductor_meta_events(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
    initial_bpm: f64,
    meter_segs: &[ExportMeterSegment],
) -> Vec<ConductorMetaEvent> {
    let mut meta: Vec<ConductorMetaEvent> = Vec::new();

    for seg in meter_segs {
        let tick = beat_to_midi_tick(seg.start_beat);
        let bytes = encode_time_signature_bytes(seg.num, seg.den);
        if !meta.iter().any(|ev| {
            ev.tick == tick && matches!(ev.kind, ConductorMetaEventKind::TimeSignature(_))
        }) {
            meta.push(ConductorMetaEvent {
                tick,
                kind: ConductorMetaEventKind::TimeSignature(bytes),
            });
        }
    }

    if let Some(key_bytes) = encode_smf_key_signature(workspace) {
        meta.push(ConductorMetaEvent {
            tick: 0,
            kind: ConductorMetaEventKind::KeySignature(key_bytes),
        });
    }

    let initial_us = bpm_to_tempo_microseconds(initial_bpm);
    meta.push(ConductorMetaEvent {
        tick: 0,
        kind: ConductorMetaEventKind::SetTempo(initial_us),
    });

    let mut tempo_points: Vec<(u32, u32)> = Vec::new();
    let mut seen_ast_bpm_lane = false;
    let prog = crate::parser::parse_script_lenient(&workspace.master_source);
    for stmt in &prog.body {
        let Statement::Song(sb) = stmt else { continue };
        for row in &sb.rows {
            let SongRow::Automation(lane) = row else {
                continue;
            };
            let target_low = lane.target.trim().to_ascii_lowercase();
            if TARGET_BPM_ALIASES.contains(&target_low.as_str()) {
                let sampled = collect_lane_sampled_points(lane, meter_segs, false);
                if !sampled.is_empty() {
                    seen_ast_bpm_lane = true;
                }
                for (tick, bpm_val) in sampled {
                    tempo_points.push((tick, bpm_to_tempo_microseconds(bpm_val)));
                }
            }
        }
    }

    if let Some(graph) = full_graph {
        for ev in &graph.events {
            if ev.event_type != crate::types::constants::EVENT_AUTOMATE {
                continue;
            }
            let Some(param) = ev
                .params
                .get(crate::types::constants::PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            if !seen_ast_bpm_lane && param.eq_ignore_ascii_case("bpm") {
                let start_beat = ev
                    .params
                    .get(PARAM_START_BEAT_KEY)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(ev.time_in_beats);
                let end_beat = ev
                    .params
                    .get(PARAM_END_BEAT_KEY)
                    .and_then(serde_json::Value::as_f64)
                    .or_else(|| {
                        ev.params
                            .get(crate::types::constants::PARAM_DURATION_BEATS)
                            .and_then(serde_json::Value::as_f64)
                            .map(|d| start_beat + d.max(0.0))
                    })
                    .unwrap_or(start_beat);
                let from_opt = ev
                    .params
                    .get(crate::types::constants::PARAM_FROM)
                    .and_then(serde_json::Value::as_f64);
                if let Some(from_val) = from_opt {
                    tempo_points.push((
                        beat_to_midi_tick(start_beat),
                        bpm_to_tempo_microseconds(from_val),
                    ));
                }
                if let Some(to_val) = ev
                    .params
                    .get(crate::types::constants::PARAM_TO)
                    .and_then(serde_json::Value::as_f64)
                    && (end_beat > start_beat || from_opt.is_none())
                {
                    tempo_points.push((
                        beat_to_midi_tick(end_beat),
                        bpm_to_tempo_microseconds(to_val),
                    ));
                }
            } else if param.eq_ignore_ascii_case("meter")
                && let (Some(n), Some(d)) = (
                    ev.params
                        .get(PARAM_NUMERATOR_KEY)
                        .and_then(serde_json::Value::as_u64),
                    ev.params
                        .get(PARAM_DENOMINATOR_KEY)
                        .and_then(serde_json::Value::as_u64),
                )
            {
                let tick = beat_to_midi_tick(ev.time_in_beats);
                let bytes = encode_time_signature_bytes(n.min(64) as u8, d.min(64) as u8);
                if !meta.iter().any(|m| {
                    m.tick == tick && matches!(m.kind, ConductorMetaEventKind::TimeSignature(_))
                }) {
                    meta.push(ConductorMetaEvent {
                        tick,
                        kind: ConductorMetaEventKind::TimeSignature(bytes),
                    });
                }
            }
        }
    }

    tempo_points.sort_by_key(|&(tick, _)| tick);
    let mut last_emitted_us = initial_us;
    for (tick, us_per_qn) in tempo_points {
        if tick == 0 {
            if let Some(t0) = meta
                .iter_mut()
                .find(|ev| ev.tick == 0 && matches!(ev.kind, ConductorMetaEventKind::SetTempo(_)))
            {
                t0.kind = ConductorMetaEventKind::SetTempo(us_per_qn);
                last_emitted_us = us_per_qn;
            }
            continue;
        }
        if us_per_qn != last_emitted_us {
            meta.push(ConductorMetaEvent {
                tick,
                kind: ConductorMetaEventKind::SetTempo(us_per_qn),
            });
            last_emitted_us = us_per_qn;
        }
    }

    meta.sort_by(|a, b| {
        a.tick
            .cmp(&b.tick)
            .then_with(|| a.kind.sort_rank().cmp(&b.kind.sort_rank()))
    });
    meta
}

fn classify_track_controller_param(param_name: &str) -> Option<TrackControllerLaneKind> {
    let low = param_name.trim().to_ascii_lowercase();
    if PARAM_CC1_ALIASES.contains(&low.as_str()) {
        Some(TrackControllerLaneKind::Cc1ModWheel)
    } else if PARAM_CC64_ALIASES.contains(&low.as_str()) {
        Some(TrackControllerLaneKind::Cc64Sustain)
    } else if PARAM_PITCH_BEND_ALIASES.contains(&low.as_str()) {
        Some(TrackControllerLaneKind::PitchBend)
    } else {
        None
    }
}

fn encode_controller_event(
    kind: TrackControllerLaneKind,
    tick: u32,
    channel: u8,
    value: f64,
) -> RawMidiTickEvent {
    let event_kind = match kind {
        TrackControllerLaneKind::Cc1ModWheel => {
            let v7 = if value <= 1.0 {
                (value.clamp(0.0, 1.0) * f64::from(MIDI_CC_MAX_VAL)).round() as u8
            } else {
                value.round().clamp(0.0, f64::from(MIDI_CC_MAX_VAL)) as u8
            };
            SmfChannelEventKind::ControlChange {
                controller: MIDI_CC_MOD_WHEEL,
                value: v7 & 0x7F,
            }
        }
        TrackControllerLaneKind::Cc64Sustain => {
            let v7 = if value <= 1.0 {
                if value >= 0.5 { MIDI_CC_MAX_VAL } else { 0 }
            } else {
                value.round().clamp(0.0, f64::from(MIDI_CC_MAX_VAL)) as u8
            };
            SmfChannelEventKind::ControlChange {
                controller: MIDI_CC_SUSTAIN_PEDAL,
                value: v7 & 0x7F,
            }
        }
        TrackControllerLaneKind::PitchBend => {
            let norm = (value / MIDI_PITCH_BEND_RANGE_ST).clamp(-1.0, 1.0);
            let raw_14 = (MIDI_PITCH_BEND_CENTER + norm * MIDI_PITCH_BEND_CENTER)
                .round()
                .clamp(0.0, MIDI_PITCH_BEND_MAX) as u16;
            SmfChannelEventKind::PitchBend {
                lsb: (raw_14 & 0x7F) as u8,
                msb: ((raw_14 >> 7) & 0x7F) as u8,
            }
        }
    };
    RawMidiTickEvent {
        tick,
        channel,
        kind: event_kind,
    }
}

fn collect_track_controller_events(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
    track_id: &str,
    channel: u8,
    meter_segs: &[ExportMeterSegment],
    out: &mut Vec<RawMidiTickEvent>,
) {
    let prefix = format!("{}.", track_id.to_ascii_lowercase());
    let track_src = workspace
        .track_sources
        .get(track_id)
        .map_or("", String::as_str);
    let mut seen_ast_lanes = false;

    for source in [workspace.master_source.as_str(), track_src] {
        if source.trim().is_empty() {
            continue;
        }
        let prog = crate::parser::parse_script_lenient(source);
        for stmt in &prog.body {
            let Statement::Song(sb) = stmt else { continue };
            for row in &sb.rows {
                let SongRow::Automation(lane) = row else {
                    continue;
                };
                let target_low = lane.target.trim().to_ascii_lowercase();
                let Some(param_tail) = target_low.strip_prefix(&prefix) else {
                    continue;
                };
                let leaf = param_tail.rsplit('.').next().unwrap_or(param_tail);
                let Some(ctrl_kind) = classify_track_controller_param(leaf) else {
                    continue;
                };
                seen_ast_lanes = true;
                let default_step = matches!(ctrl_kind, TrackControllerLaneKind::Cc64Sustain);
                for (tick, val) in collect_lane_sampled_points(lane, meter_segs, default_step) {
                    out.push(encode_controller_event(ctrl_kind, tick, channel, val));
                }
            }
        }
    }

    if !seen_ast_lanes && let Some(graph) = full_graph {
        let ns_prefix = format!("{track_id}__");
        for ev in &graph.events {
            if ev.event_type != crate::types::constants::EVENT_AUTOMATE {
                continue;
            }
            if ev.target_id != track_id && !ev.target_id.starts_with(&ns_prefix) {
                continue;
            }
            let Some(param) = ev
                .params
                .get(crate::types::constants::PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            let Some(ctrl_kind) = classify_track_controller_param(param) else {
                continue;
            };
            let start_beat = ev
                .params
                .get(PARAM_START_BEAT_KEY)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            let end_beat = ev
                .params
                .get(PARAM_END_BEAT_KEY)
                .and_then(serde_json::Value::as_f64)
                .or_else(|| {
                    ev.params
                        .get(crate::types::constants::PARAM_DURATION_BEATS)
                        .and_then(serde_json::Value::as_f64)
                        .map(|d| start_beat + d.max(0.0))
                })
                .unwrap_or(start_beat);
            let from_opt = ev
                .params
                .get(crate::types::constants::PARAM_FROM)
                .and_then(serde_json::Value::as_f64);
            if let Some(from_val) = from_opt {
                out.push(encode_controller_event(
                    ctrl_kind,
                    beat_to_midi_tick(start_beat),
                    channel,
                    from_val,
                ));
            }
            if let Some(to_val) = ev
                .params
                .get(crate::types::constants::PARAM_TO)
                .and_then(serde_json::Value::as_f64)
                && (end_beat > start_beat || from_opt.is_none())
            {
                out.push(encode_controller_event(
                    ctrl_kind,
                    beat_to_midi_tick(end_beat),
                    channel,
                    to_val,
                ));
            }
        }
    }
}

/// Exports a [`TonaWorkspace`] to a standard Type-1 MIDI file (`.mid`, `480 PPQN`, `M40.4`, `M41`).
///
/// Emits Track 0 initial and mid-song time-signature (`FF 58`), key-signature (`FF 59`), and tempo
/// (`FF 51`) meta events, routes drum tracks to GM Channel 10 (`channel = 9`) while keeping melodic
/// tracks on `0..=8, 10..=15`, and preserves polyphonic notes, CC1 mod wheel (`0xB0`), CC64 sustain
/// (`0xB0`), and 14-bit pitch-bend (`0xE0`).
#[must_use]
pub fn export_workspace_to_midi_smf(workspace: &TonaWorkspace) -> Vec<u8> {
    let full_graph = workspace
        .compile_full_workspace()
        .graph
        .or_else(|| crate::compile(&workspace.master_source).graph);

    let track_count = workspace
        .manifest
        .tracks
        .len()
        .saturating_add(1)
        .min(MAX_SMF_TRACK_COUNT) as u16;
    let mut smf = Vec::with_capacity(512);
    smf.extend_from_slice(b"MThd");
    smf.extend_from_slice(&6_u32.to_be_bytes());
    smf.extend_from_slice(&1_u16.to_be_bytes());
    smf.extend_from_slice(&track_count.to_be_bytes());
    smf.extend_from_slice(&MIDI_EXPORT_PPQN.to_be_bytes());

    let effective_bpm = if workspace.manifest.metadata.bpm.is_finite() {
        workspace.manifest.metadata.bpm.max(MIN_MIDI_BPM)
    } else {
        120.0
    };
    let initial_meter = resolve_workspace_time_signature(workspace, full_graph.as_ref());
    let meter_segs = build_export_meter_segments(workspace, initial_meter);
    let conductor_events =
        collect_conductor_meta_events(workspace, full_graph.as_ref(), effective_bpm, &meter_segs);

    let mut trk0_payload = Vec::with_capacity(conductor_events.len().saturating_mul(10) + 16);
    let mut prev_meta_tick = 0_u32;
    for ev in conductor_events {
        let delta = ev.tick.saturating_sub(prev_meta_tick);
        write_midi_vlq(&mut trk0_payload, delta);
        match ev.kind {
            ConductorMetaEventKind::TimeSignature(ts) => {
                trk0_payload.extend_from_slice(&[
                    MIDI_META_PREFIX,
                    MIDI_META_TIME_SIGNATURE,
                    0x04,
                    ts[0],
                    ts[1],
                    ts[2],
                    ts[3],
                ]);
            }
            ConductorMetaEventKind::KeySignature([sf, mi]) => {
                trk0_payload.extend_from_slice(&[
                    MIDI_META_PREFIX,
                    MIDI_META_KEY_SIGNATURE,
                    0x02,
                    sf,
                    mi,
                ]);
            }
            ConductorMetaEventKind::SetTempo(us_per_qn) => {
                let b = us_per_qn.to_be_bytes();
                trk0_payload.extend_from_slice(&[
                    MIDI_META_PREFIX,
                    MIDI_META_SET_TEMPO,
                    0x03,
                    b[1],
                    b[2],
                    b[3],
                ]);
            }
        }
        prev_meta_tick = ev.tick;
    }
    trk0_payload.extend_from_slice(&[0x00, MIDI_META_PREFIX, MIDI_META_END_OF_TRACK, 0x00]);

    smf.extend_from_slice(b"MTrk");
    smf.extend_from_slice(&(trk0_payload.len() as u32).to_be_bytes());
    smf.extend_from_slice(&trk0_payload);

    let mut melodic_idx = 0usize;
    for track in &workspace.manifest.tracks {
        let ch = if is_drum_workspace_track(workspace, full_graph.as_ref(), &track.id) {
            GM_DRUM_MIDI_CHANNEL
        } else {
            let assigned = MELODIC_MIDI_CHANNELS[melodic_idx % MELODIC_MIDI_CHANNELS.len()];
            melodic_idx += 1;
            assigned
        };
        let scheduled = collect_track_scheduled_notes(workspace, full_graph.as_ref(), &track.id);
        let mut events: Vec<RawMidiTickEvent> =
            Vec::with_capacity(scheduled.len().saturating_mul(2).saturating_add(16));
        for (start_beat, dur_beats, midi_note, vel_u8) in scheduled {
            let on_tick = beat_to_midi_tick(start_beat);
            let min_off_tick = on_tick.saturating_add(1);
            let off_tick = beat_to_midi_tick(start_beat + dur_beats).max(min_off_tick);
            events.push(RawMidiTickEvent {
                tick: on_tick,
                channel: ch,
                kind: SmfChannelEventKind::NoteOn {
                    note: midi_note,
                    velocity: vel_u8,
                },
            });
            events.push(RawMidiTickEvent {
                tick: off_tick,
                channel: ch,
                kind: SmfChannelEventKind::NoteOff {
                    note: midi_note,
                    velocity: MIDI_DEFAULT_OFF_VELOCITY,
                },
            });
        }
        collect_track_controller_events(
            workspace,
            full_graph.as_ref(),
            &track.id,
            ch,
            &meter_segs,
            &mut events,
        );

        events.sort_by(|a, b| {
            a.tick
                .cmp(&b.tick)
                .then_with(|| a.kind.sort_rank().cmp(&b.kind.sort_rank()))
                .then_with(|| a.kind.sort_key_byte().cmp(&b.kind.sort_key_byte()))
        });

        let mut trk_buf = Vec::with_capacity(events.len().saturating_mul(5).saturating_add(32));
        let name_bytes = track.id.as_bytes();
        trk_buf.push(0x00);
        trk_buf.push(MIDI_META_PREFIX);
        trk_buf.push(MIDI_META_TRACK_NAME);
        write_midi_vlq(&mut trk_buf, name_bytes.len() as u32);
        trk_buf.extend_from_slice(name_bytes);

        let mut prev_tick = 0_u32;
        for ev in events {
            let delta = ev.tick.saturating_sub(prev_tick);
            write_midi_vlq(&mut trk_buf, delta);
            let ch_nibble = ev.channel & 0x0F;
            match ev.kind {
                SmfChannelEventKind::NoteOn { note, velocity } => {
                    trk_buf.push(MIDI_STATUS_NOTE_ON | ch_nibble);
                    trk_buf.push(note & 0x7F);
                    trk_buf.push(velocity & 0x7F);
                }
                SmfChannelEventKind::NoteOff { note, velocity } => {
                    trk_buf.push(MIDI_STATUS_NOTE_OFF | ch_nibble);
                    trk_buf.push(note & 0x7F);
                    trk_buf.push(velocity & 0x7F);
                }
                SmfChannelEventKind::ControlChange { controller, value } => {
                    trk_buf.push(MIDI_STATUS_CONTROL_CHANGE | ch_nibble);
                    trk_buf.push(controller & 0x7F);
                    trk_buf.push(value & 0x7F);
                }
                SmfChannelEventKind::PitchBend { lsb, msb } => {
                    trk_buf.push(MIDI_STATUS_PITCH_BEND | ch_nibble);
                    trk_buf.push(lsb & 0x7F);
                    trk_buf.push(msb & 0x7F);
                }
            }
            prev_tick = ev.tick;
        }
        trk_buf.extend_from_slice(&[0x00, MIDI_META_PREFIX, MIDI_META_END_OF_TRACK, 0x00]);

        smf.extend_from_slice(b"MTrk");
        smf.extend_from_slice(&(trk_buf.len() as u32).to_be_bytes());
        smf.extend_from_slice(&trk_buf);
    }

    smf
}
