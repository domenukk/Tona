//! High-fidelity Standard MIDI File (`.mid` SMF Format 0/1) parser and non-destructive
//! multi-track `Tona` importer (`M40.4`).
//!
//! Preserves `FF 58` meter, `FF 59` key signature (`root:` + `scale:`), `FF 51` tempo map
//! (initial `bpm:` + mid-song tempo automation), CC64 sustain pedal duration extension,
//! pitch-bend (`0xE0`) & CC1 modulation wheel (`0xB0`) automation envelopes, GM Channel 10
//! (`channel == 9`) drum kit mapping (`Drum(#kick)`/`#snare`/`#hat_closed`/`#hat_open`/`#clap`/
//! `#tom`/`#ride`/`#crash`), triplet (`/8t`, `/16t`) and sub-step `(nudge: ...)` fractional beat
//! timing, multi-bar sections, and both new-project replacement and non-destructive track append.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

mod lowering;

pub use lowering::{
    append_midi_smf_to_source, import_midi_smf_to_source, import_midi_smf_to_workspace,
};

use super::{
    GM_DRUM_MIDI_CHANNEL, MAX_MIDI_BPM, MICROSECONDS_PER_MINUTE, MIDI_MTRK_HEADER_LEN,
    MIDI_SMF_HEADER_LEN, MIDI_SMPTE_DIVISION_FLAG, MIN_MIDI_BPM, midi_smf::read_midi_vlq,
};

const MIDI_CHANNEL_COUNT: usize = 16;
const MIDI_CC_MOD_WHEEL: u8 = 1;
const MIDI_CC_SUSTAIN_PEDAL: u8 = 64;
const MIDI_SUSTAIN_THRESHOLD: u8 = 64;
const MIDI_PITCH_BEND_CENTER: i32 = 8_192;
const MIDI_PITCH_BEND_RANGE_ST: f64 = 2.0;
const MAX_ENVELOPE_POINTS: usize = 128;

/// Import mode when loading a `.mid` SMF into an active studio session (`M40.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiImportMode {
    /// Creates a fresh workspace/script from the MIDI file.
    #[default]
    ReplaceProject,
    /// Non-destructively appends imported MIDI tracks into the active `.tona` script.
    AppendTracks,
}

impl MidiImportMode {
    /// Resolves import mode from explicit `append` flag and/or `mode` string slug.
    #[must_use]
    pub fn resolve(append: Option<bool>, mode: Option<&str>) -> Self {
        if append == Some(true) {
            return Self::AppendTracks;
        }
        if append == Some(false) {
            return Self::ReplaceProject;
        }
        match mode.map(|m| m.trim().to_ascii_lowercase()).as_deref() {
            Some("append" | "append_tracks" | "merge" | "non_destructive") => Self::AppendTracks,
            _ => Self::ReplaceProject,
        }
    }
}

/// Canonical General MIDI Channel 10 percussion kit voice tags (`SPEC.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GmDrumVoice {
    Kick,
    Snare,
    HatClosed,
    HatOpen,
    Clap,
    Tom,
    Ride,
    Crash,
    Rim,
    Cowbell,
    Perc,
}

impl GmDrumVoice {
    #[must_use]
    pub(super) const fn from_midi_note(note: u8) -> Self {
        match note {
            35 | 36 => Self::Kick,
            37 => Self::Rim,
            38 | 40 => Self::Snare,
            39 => Self::Clap,
            42 | 44 => Self::HatClosed,
            46 => Self::HatOpen,
            41 | 43 | 45 | 47 | 48 | 50 => Self::Tom,
            49 | 52 | 55 | 57 => Self::Crash,
            51 | 53 | 59 => Self::Ride,
            56 => Self::Cowbell,
            _ => Self::Perc,
        }
    }

    #[must_use]
    pub(super) const fn tag(self) -> &'static str {
        match self {
            Self::Kick => "kick",
            Self::Snare => "snare",
            Self::HatClosed => "hat_closed",
            Self::HatOpen => "hat_open",
            Self::Clap => "clap",
            Self::Tom => "tom",
            Self::Ride => "ride",
            Self::Crash => "crash",
            Self::Rim => "rim",
            Self::Cowbell => "cowbell",
            Self::Perc => "perc",
        }
    }
}

/// Decodes a MIDI `FF 59 02 sf mi` Key Signature meta event into canonical `(root, scale)`.
#[must_use]
fn decode_midi_key_signature(sharps_flats: i8, is_minor: u8) -> (&'static str, &'static str) {
    const MAJOR_ROOTS: [&str; 15] = [
        "B3", "F#3", "C#3", "Ab3", "Eb3", "Bb3", "F3", "C3", "G3", "D3", "A3", "E3", "B3", "F#3",
        "C#3",
    ];
    const MINOR_ROOTS: [&str; 15] = [
        "Ab3", "Eb3", "Bb3", "F3", "C3", "G3", "D3", "A3", "E3", "B3", "F#3", "C#3", "Ab3", "Eb3",
        "Bb3",
    ];
    let clamped = i32::from(sharps_flats).clamp(-7, 7);
    let idx = (clamped + 7) as usize;
    if is_minor != 0 {
        (MINOR_ROOTS[idx], "minor")
    } else {
        (MAJOR_ROOTS[idx], "major")
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RawMidiNoteSpan {
    pub on_tick: u32,
    pub dur_ticks: u32,
    pub note: u8,
    pub velocity: u8,
}

#[derive(Debug, Clone)]
pub(super) struct ParsedMidiTrack {
    pub name: String,
    pub is_drum: bool,
    pub notes: Vec<RawMidiNoteSpan>,
    pub pitch_bend_points: Vec<(u32, f64)>,
    pub cc1_mod_points: Vec<(u32, f64)>,
}

#[derive(Debug, Clone)]
pub(super) struct ParsedSmfDocument {
    pub ppqn: u16,
    pub initial_bpm: f64,
    pub tempo_map: Vec<(u32, f64)>,
    pub meter: Option<(u8, u8)>,
    pub meter_map: Vec<(u32, (u8, u8))>,
    pub key_signature: Option<(&'static str, &'static str)>,
    pub tracks: Vec<ParsedMidiTrack>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MelodicGridKind {
    Straight16th,
    Triplet8th,
    Triplet16th,
}

impl MelodicGridKind {
    pub(super) const fn step_beats(self) -> f64 {
        match self {
            Self::Straight16th => 0.25,
            Self::Triplet8th => 1.0 / 3.0,
            Self::Triplet16th => 1.0 / 6.0,
        }
    }

    pub(super) const fn suffix(self) -> &'static str {
        match self {
            Self::Straight16th => "",
            Self::Triplet8th => "/8t",
            Self::Triplet16th => "/16t",
        }
    }

    pub(super) const fn steps_per_quarter(self) -> usize {
        match self {
            Self::Straight16th => 4,
            Self::Triplet8th => 3,
            Self::Triplet16th => 6,
        }
    }
}

fn push_coalesced_point(out: &mut Vec<(u32, f64)>, tick: u32, value: f64, eps: f64) {
    if let Some(last) = out.last_mut() {
        if last.0 == tick {
            last.1 = value;
            return;
        }
        if (last.1 - value).abs() <= eps {
            return;
        }
    }
    if out.len() < MAX_ENVELOPE_POINTS {
        out.push((tick, value));
    }
}

fn release_channel_note(
    ch: u8,
    note: u8,
    abs_tick: u32,
    on_tick: u32,
    on_vel: u8,
    drum_notes: &mut Vec<RawMidiNoteSpan>,
    melodic_notes: &mut Vec<RawMidiNoteSpan>,
) {
    let span = RawMidiNoteSpan {
        on_tick,
        dur_ticks: abs_tick.saturating_sub(on_tick).max(1),
        note,
        velocity: on_vel,
    };
    if ch == GM_DRUM_MIDI_CHANNEL {
        drum_notes.push(span);
    } else {
        melodic_notes.push(span);
    }
}

pub(super) fn parse_smf_document(smf_bytes: &[u8]) -> Result<ParsedSmfDocument, String> {
    if smf_bytes.len() < MIDI_SMF_HEADER_LEN || &smf_bytes[0..4] != b"MThd" {
        return Err(String::from("Invalid MIDI SMF header (expected MThd)"));
    }
    let raw_division = u16::from_be_bytes([smf_bytes[12], smf_bytes[13]]);
    if (raw_division & MIDI_SMPTE_DIVISION_FLAG) != 0 {
        return Err(String::from(
            "Unsupported SMPTE negative timecode division in MIDI SMF header (expected metrical PPQN)",
        ));
    }
    if raw_division == 0 {
        return Err(String::from(
            "Invalid zero PPQN time division in MIDI SMF header",
        ));
    }
    let ppqn = raw_division;
    let default_note_ticks = (u32::from(ppqn) / 4).max(1);
    let mut pos = MIDI_SMF_HEADER_LEN;
    let mut raw_tempos: Vec<(u32, f64)> = Vec::new();
    let mut raw_meters: Vec<(u32, (u8, u8))> = Vec::new();
    let mut initial_key: Option<(u32, (&'static str, &'static str))> = None;
    let mut tracks: Vec<ParsedMidiTrack> = Vec::new();
    let mut trk_counter = 0usize;

    while let Some(hdr_end) = pos.checked_add(MIDI_MTRK_HEADER_LEN) {
        if hdr_end > smf_bytes.len() {
            break;
        }
        if &smf_bytes[pos..pos + 4] != b"MTrk" {
            return Err(format!("Expected MTrk chunk header at byte {pos}"));
        }
        let chunk_len = u32::from_be_bytes([
            smf_bytes[pos + 4],
            smf_bytes[pos + 5],
            smf_bytes[pos + 6],
            smf_bytes[pos + 7],
        ]) as usize;
        pos = hdr_end;
        let chunk_end = pos
            .checked_add(chunk_len)
            .ok_or_else(|| format!("MIDI MTrk chunk length overflow at byte {pos}"))?
            .min(smf_bytes.len());

        let mut cur = pos;
        let mut abs_tick = 0_u32;
        let mut running_status = 0_u8;
        let mut trk_name = format!("track_{trk_counter:02}");
        let mut active_notes: BTreeMap<(u8, u8), (u32, u8)> = BTreeMap::new();
        let mut sustained_notes: BTreeMap<(u8, u8), (u32, u8)> = BTreeMap::new();
        let mut sustain_down = [false; MIDI_CHANNEL_COUNT];
        let mut melodic_notes: Vec<RawMidiNoteSpan> = Vec::new();
        let mut drum_notes: Vec<RawMidiNoteSpan> = Vec::new();
        let mut pitch_bend_points: Vec<(u32, f64)> = Vec::new();
        let mut cc1_mod_points: Vec<(u32, f64)> = Vec::new();

        while cur < chunk_end {
            let delta = read_midi_vlq(smf_bytes, &mut cur, chunk_end)?;
            abs_tick = abs_tick
                .checked_add(delta)
                .ok_or_else(|| String::from("MIDI cumulative tick counter overflow"))?;
            if cur >= chunk_end {
                break;
            }
            let first = smf_bytes[cur];
            let status = if (first & 0x80) != 0 {
                cur = cur
                    .checked_add(1)
                    .ok_or_else(|| String::from("MIDI cursor overflow"))?;
                if first < 0xF0 {
                    running_status = first;
                }
                first
            } else {
                running_status
            };

            if status == 0xFF {
                if cur >= chunk_end {
                    break;
                }
                let meta_type = smf_bytes[cur];
                cur = cur
                    .checked_add(1)
                    .ok_or_else(|| String::from("MIDI meta cursor overflow"))?;
                let meta_len = read_midi_vlq(smf_bytes, &mut cur, chunk_end)? as usize;
                let meta_end = cur
                    .checked_add(meta_len)
                    .ok_or_else(|| String::from("MIDI meta event length overflow"))?;
                if meta_end > chunk_end {
                    return Err(String::from(
                        "Truncated MIDI meta event exceeds MTrk bounds",
                    ));
                }
                match (meta_type, meta_len) {
                    (0x51, 3) => {
                        let us_per_qn = (u32::from(smf_bytes[cur]) << 16)
                            | (u32::from(smf_bytes[cur + 1]) << 8)
                            | u32::from(smf_bytes[cur + 2]);
                        if us_per_qn > 0 {
                            let raw_bpm =
                                ((MICROSECONDS_PER_MINUTE / f64::from(us_per_qn)) * 100.0).round()
                                    / 100.0;
                            if raw_bpm.is_finite() {
                                raw_tempos
                                    .push((abs_tick, raw_bpm.clamp(MIN_MIDI_BPM, MAX_MIDI_BPM)));
                            }
                        }
                    }
                    (0x58, 4) => {
                        let nn = smf_bytes[cur];
                        let dd_pow = smf_bytes[cur + 1];
                        if nn >= 1 && dd_pow <= 5 {
                            raw_meters.push((abs_tick, (nn, 1_u8 << dd_pow)));
                        }
                    }
                    (0x59, 2) => {
                        let sf = smf_bytes[cur] as i8;
                        let mi = smf_bytes[cur + 1];
                        if (-7..=7).contains(&sf)
                            && mi <= 1
                            && initial_key.is_none_or(|(best_tick, _)| abs_tick <= best_tick)
                        {
                            initial_key = Some((abs_tick, decode_midi_key_signature(sf, mi)));
                        }
                    }
                    (0x03, _) if cur < meta_end => {
                        let decoded = String::from_utf8_lossy(&smf_bytes[cur..meta_end]);
                        let clean = decoded.trim();
                        if !clean.is_empty() {
                            trk_name = String::from(clean);
                        }
                    }
                    (0x2F, _) => break,
                    _ => {}
                }
                cur = meta_end;
            } else if status == 0xF0 || status == 0xF7 {
                let sysex_len = read_midi_vlq(smf_bytes, &mut cur, chunk_end)? as usize;
                let sysex_end = cur
                    .checked_add(sysex_len)
                    .ok_or_else(|| String::from("MIDI SysEx event length overflow"))?;
                if sysex_end > chunk_end {
                    return Err(String::from(
                        "Truncated MIDI SysEx event exceeds MTrk bounds",
                    ));
                }
                cur = sysex_end;
            } else {
                let hi = status & 0xF0;
                let ch = status & 0x0F;
                match hi {
                    0x90 => {
                        let next_cur = cur
                            .checked_add(2)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated MIDI NoteOn event"))?;
                        let note = smf_bytes[cur] & 0x7F;
                        let vel = smf_bytes[cur + 1] & 0x7F;
                        cur = next_cur;
                        if vel > 0 {
                            if let Some((sus_on, sus_vel)) = sustained_notes.remove(&(ch, note)) {
                                release_channel_note(
                                    ch,
                                    note,
                                    abs_tick,
                                    sus_on,
                                    sus_vel,
                                    &mut drum_notes,
                                    &mut melodic_notes,
                                );
                            }
                            if let Some((prev_on, prev_vel)) =
                                active_notes.insert((ch, note), (abs_tick, vel))
                            {
                                release_channel_note(
                                    ch,
                                    note,
                                    abs_tick,
                                    prev_on,
                                    prev_vel,
                                    &mut drum_notes,
                                    &mut melodic_notes,
                                );
                            }
                        } else if let Some((on_tick, on_vel)) = active_notes.remove(&(ch, note)) {
                            if ch != GM_DRUM_MIDI_CHANNEL && sustain_down[usize::from(ch)] {
                                sustained_notes.insert((ch, note), (on_tick, on_vel));
                            } else {
                                release_channel_note(
                                    ch,
                                    note,
                                    abs_tick,
                                    on_tick,
                                    on_vel,
                                    &mut drum_notes,
                                    &mut melodic_notes,
                                );
                            }
                        }
                    }
                    0x80 => {
                        let next_cur = cur
                            .checked_add(2)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated MIDI NoteOff event"))?;
                        let note = smf_bytes[cur] & 0x7F;
                        cur = next_cur;
                        if let Some((on_tick, on_vel)) = active_notes.remove(&(ch, note)) {
                            if ch != GM_DRUM_MIDI_CHANNEL && sustain_down[usize::from(ch)] {
                                sustained_notes.insert((ch, note), (on_tick, on_vel));
                            } else {
                                release_channel_note(
                                    ch,
                                    note,
                                    abs_tick,
                                    on_tick,
                                    on_vel,
                                    &mut drum_notes,
                                    &mut melodic_notes,
                                );
                            }
                        }
                    }
                    0xB0 => {
                        let next_cur = cur
                            .checked_add(2)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated MIDI ControlChange event"))?;
                        let cc = smf_bytes[cur] & 0x7F;
                        let val = smf_bytes[cur + 1] & 0x7F;
                        cur = next_cur;
                        if cc == MIDI_CC_SUSTAIN_PEDAL && ch != GM_DRUM_MIDI_CHANNEL {
                            let was_down = sustain_down[usize::from(ch)];
                            let now_down = val >= MIDI_SUSTAIN_THRESHOLD;
                            sustain_down[usize::from(ch)] = now_down;
                            if was_down && !now_down {
                                let released_keys: Vec<u8> = sustained_notes
                                    .keys()
                                    .filter_map(|&(c, n)| (c == ch).then_some(n))
                                    .collect();
                                for note in released_keys {
                                    if let Some((on_tick, on_vel)) =
                                        sustained_notes.remove(&(ch, note))
                                    {
                                        release_channel_note(
                                            ch,
                                            note,
                                            abs_tick,
                                            on_tick,
                                            on_vel,
                                            &mut drum_notes,
                                            &mut melodic_notes,
                                        );
                                    }
                                }
                            }
                        } else if cc == MIDI_CC_MOD_WHEEL && ch != GM_DRUM_MIDI_CHANNEL {
                            let norm = ((f64::from(val) / 127.0) * 1000.0).round() / 1000.0;
                            push_coalesced_point(&mut cc1_mod_points, abs_tick, norm, 0.005);
                        }
                    }
                    0xE0 => {
                        let next_cur = cur
                            .checked_add(2)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated MIDI PitchBend event"))?;
                        let lsb = i32::from(smf_bytes[cur] & 0x7F);
                        let msb = i32::from(smf_bytes[cur + 1] & 0x7F);
                        cur = next_cur;
                        if ch != GM_DRUM_MIDI_CHANNEL {
                            let raw14 = lsb | (msb << 7);
                            let norm = f64::from(raw14 - MIDI_PITCH_BEND_CENTER)
                                / f64::from(MIDI_PITCH_BEND_CENTER);
                            let semitones = ((norm * MIDI_PITCH_BEND_RANGE_ST)
                                .clamp(-MIDI_PITCH_BEND_RANGE_ST, MIDI_PITCH_BEND_RANGE_ST)
                                * 1000.0)
                                .round()
                                / 1000.0;
                            push_coalesced_point(
                                &mut pitch_bend_points,
                                abs_tick,
                                semitones,
                                0.005,
                            );
                        }
                    }
                    0xA0 => {
                        cur = cur
                            .checked_add(2)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated MIDI PolyPressure event"))?;
                    }
                    0xC0 | 0xD0 => {
                        cur = cur
                            .checked_add(1)
                            .filter(|&end| end <= chunk_end)
                            .ok_or_else(|| String::from("Truncated 1-byte MIDI channel event"))?;
                    }
                    _ => break,
                }
            }
        }

        for ((ch, note), (on_tick, on_vel)) in active_notes.into_iter().chain(sustained_notes) {
            let dur = abs_tick.saturating_sub(on_tick).max(default_note_ticks);
            let span = RawMidiNoteSpan {
                on_tick,
                dur_ticks: dur,
                note,
                velocity: on_vel,
            };
            if ch == GM_DRUM_MIDI_CHANNEL {
                drum_notes.push(span);
            } else {
                melodic_notes.push(span);
            }
        }
        melodic_notes.sort_by(|a, b| a.on_tick.cmp(&b.on_tick).then_with(|| a.note.cmp(&b.note)));
        drum_notes.sort_by(|a, b| a.on_tick.cmp(&b.on_tick).then_with(|| a.note.cmp(&b.note)));

        let has_both = !drum_notes.is_empty() && !melodic_notes.is_empty();
        if !drum_notes.is_empty() {
            tracks.push(ParsedMidiTrack {
                name: if has_both {
                    format!("{trk_name}_drums")
                } else {
                    trk_name.clone()
                },
                is_drum: true,
                notes: drum_notes,
                pitch_bend_points: Vec::new(),
                cc1_mod_points: Vec::new(),
            });
        }
        if !melodic_notes.is_empty() {
            tracks.push(ParsedMidiTrack {
                name: trk_name,
                is_drum: false,
                notes: melodic_notes,
                pitch_bend_points,
                cc1_mod_points,
            });
        }
        trk_counter += 1;
        pos = chunk_end;
    }

    raw_tempos.sort_by_key(|&(t, _)| t);
    let mut tempo_map: Vec<(u32, f64)> = Vec::new();
    for (tick, bpm) in raw_tempos {
        push_coalesced_point(&mut tempo_map, tick, bpm, 0.005);
    }
    raw_meters.sort_by_key(|&(t, _)| t);
    let mut meter_map: Vec<(u32, (u8, u8))> = Vec::new();
    for (tick, m) in raw_meters {
        if let Some(last) = meter_map.last_mut() {
            if last.0 == tick {
                last.1 = m;
                continue;
            }
            if last.1 == m {
                continue;
            }
        }
        meter_map.push((tick, m));
    }

    let initial_bpm = tempo_map
        .first()
        .map_or(120.0, |&(_, b)| b)
        .clamp(MIN_MIDI_BPM, MAX_MIDI_BPM);
    let meter = meter_map.first().map(|&(_, m)| m);

    Ok(ParsedSmfDocument {
        ppqn,
        initial_bpm,
        tempo_map,
        meter,
        meter_map,
        key_signature: initial_key.map(|(_, ks)| ks),
        tracks,
    })
}
