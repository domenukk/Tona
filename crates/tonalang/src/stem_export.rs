//! First-Class Symbolic Melody Transcription, Track Classification & Isolated Stem/Instrument Exporter (`ML.21`).

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use crate::{
    audio_engine_bridge::resolve_canonical_module,
    theory::midi_to_note_name,
    types::{
        CompiledGraph,
        constants::{
            EVENT_AUTOMATE, EVENT_CHORD_OFF, EVENT_NOTE_GLIDE, EVENT_NOTE_OFF, EVENT_NOTE_ON,
            MODULE_DRUM_MACHINE, PARAM_DURATION_BEATS, PARAM_GAIN, PARAM_MUTED, PARAM_NOTE,
            PARAM_TARGET_ID, PARAM_VELOCITY, is_master_sink_node,
        },
    },
};

/// Beats per 4/4 bar used for 16th-note symbolic melody transcription.
pub const BEATS_PER_BAR: f64 = 4.0;
/// Duration of one 16th-note step in beats (`4.0 / 16 = 0.25`).
pub const STEP_16TH_BEATS: f64 = 0.25;
/// Number of 16th-note steps per bar.
pub const STEPS_PER_BAR: usize = 16;
const STEPS_PER_BEAT: usize = 4;
const STEP_TIE_TOKEN: &str = "~";
const AUTO_FX_NODE_IDS: [&str; 3] = ["__auto_reverb", "__auto_delay", "__auto_delay_hp"];
const BASS_MEDIAN_MIDI_CEILING: u8 = 52;
const PAD_MIN_MEAN_DURATION_BEATS: f64 = 1.5;
const MIN_VALID_MIDI: f64 = 0.0;
const MAX_VALID_MIDI: f64 = 127.0;
/// Velocity assumed for note events that carry none.
pub(crate) const FALLBACK_EVENT_VELOCITY: f64 = 0.8;
/// Length (beats) assumed for note events that carry no duration.
pub(crate) const FALLBACK_EVENT_DURATION_BEATS: f64 = 0.25;

/// Canonical 4-stem functional category for mix analysis and stem export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StemCategory {
    Drums,
    Bass,
    Melody,
    Pads,
}

impl StemCategory {
    /// All four functional stem categories in canonical report order.
    pub const ALL: [Self; 4] = [Self::Melody, Self::Bass, Self::Pads, Self::Drums];

    /// Returns the canonical lowercase identifier for this stem category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Drums => "drums",
            Self::Bass => "bass",
            Self::Melody => "melody",
            Self::Pads => "pads",
        }
    }
}

/// Summary descriptor for a single generator instrument track in a [`CompiledGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackExportDescriptor {
    pub track_id: String,
    pub module_type: String,
    pub category: StemCategory,
    pub note_event_count: usize,
    pub min_midi: Option<u8>,
    pub max_midi: Option<u8>,
    pub min_note_name: Option<String>,
    pub max_note_name: Option<String>,
}

/// Quantized 16th-note symbolic transcription of a single 4/4 bar on a melodic track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarMelodyLine {
    pub bar: usize,
    pub start_beat: f64,
    pub steps_16th: [String; STEPS_PER_BAR],
    pub formatted_grid: String,
    pub note_count: usize,
}

/// Complete bar-by-bar symbolic transcription and statistics for one melodic track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackMelodyTranscription {
    pub track_id: String,
    pub category: StemCategory,
    pub total_notes: usize,
    pub min_note: String,
    pub max_note: String,
    pub mean_velocity: f64,
    pub mean_gate_beats: f64,
    pub bars: Vec<BarMelodyLine>,
}

/// Symbolic melody transcription report across all selected tracks in a composition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolicMelodyReport {
    pub bpm: f64,
    pub total_bars: usize,
    pub tracks: Vec<TrackMelodyTranscription>,
}

/// Acoustic telemetry summary for one exported WAV file (singular instrument or stem).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedAudioTelemetry {
    pub name: String,
    pub category: String,
    pub file_path: String,
    pub note_event_count: usize,
    pub integrated_lufs: f32,
    pub sample_peak_dbfs: f32,
    pub true_peak_dbtp: f32,
    pub crest_factor_db: f32,
}

/// Full JSON report written to `<DIR>/instruments_report.json` by `--export-instruments`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstrumentsExportReport {
    pub bpm: f64,
    pub loop_length_beats: f64,
    pub instruments: Vec<ExportedAudioTelemetry>,
    pub stems: Vec<ExportedAudioTelemetry>,
    pub melody_score: SymbolicMelodyReport,
}

const GENERATOR_MODULES: &[&str] = &[
    "DrumMachine",
    "PolySynth",
    "Synth",
    "Fm",
    "Wavetable",
    "Additive",
    "Sampler",
    "AudioClip",
    "Noise",
    "Oscillator",
    "KarplusStrong",
    "VocalFormant",
    "ModalResonator",
    "BowedString",
    "BrassModel",
    "ReedModel",
    "FluteModel",
    "Granular",
    "Organ",
];
const DRUM_KEYWORDS: &[&str] = &[
    "kick", "snare", "hat", "clap", "tom", "perc", "rim", "cymbal", "drum", "shaker", "ride",
    "crash", "cowbell", "conga", "bongo", "tamb",
];
const PRIMARY_MELODY_KEYWORDS: &[&str] = &[
    "lead", "melody", "pluck", "fanfare", "horn", "brass", "theme", "hook", "motif", "riff",
    "solo", "marimba", "flute",
];
const SECONDARY_MELODY_KEYWORDS: &[&str] = &["arp", "counter", "harmonic", "piano", "keys", "bell"];
const PAD_KEYWORDS: &[&str] = &[
    "pad", "string", "choir", "wind", "drone", "atmos", "wash", "organ", "vcs3", "swarm", "shimmer",
];

fn contains_any(lower: &str, kws: &[&str]) -> bool {
    kws.iter().any(|kw| lower.contains(kw))
}

/// True for events that start one or more notes (`note_on`, chord events).
pub(crate) fn is_note_trigger_event(ev_type: &str) -> bool {
    ev_type == EVENT_NOTE_ON || ev_type == "play_chord" || ev_type == "chords"
}

/// MIDI notes started by a note or chord event (empty for events without valid notes).
pub(crate) fn extract_event_midis(ev: &crate::types::ScheduledEvent) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(n) = ev
        .params
        .get(PARAM_NOTE)
        .and_then(serde_json::Value::as_f64)
        && (MIN_VALID_MIDI..=MAX_VALID_MIDI).contains(&n)
    {
        out.push(n.round() as u8);
    }
    if let Some(arr) = ev.params.get("notes").and_then(serde_json::Value::as_array) {
        for item in arr {
            if let Some(n) = item.as_f64()
                && (MIN_VALID_MIDI..=MAX_VALID_MIDI).contains(&n)
            {
                out.push(n.round() as u8);
            }
        }
    }
    out
}

/// Identifies and classifies all generator instrument tracks in `graph` sorted by `track_id`.
#[must_use]
pub fn classify_generator_tracks(graph: &CompiledGraph) -> Vec<TrackExportDescriptor> {
    let mut descriptors = Vec::new();
    let mut sorted_names: Vec<&String> = graph.nodes.keys().collect();
    sorted_names.sort();

    for track_id in sorted_names {
        let Some(node_cfg) = graph.nodes.get(track_id) else {
            continue;
        };
        if node_cfg.params.contains_key("bus_members") {
            continue;
        }
        let canonical = resolve_canonical_module(&node_cfg.module_type);
        if !GENERATOR_MODULES.contains(&canonical.as_str()) {
            continue;
        }
        let note_events: Vec<&crate::types::ScheduledEvent> = graph
            .events
            .iter()
            .filter(|ev| ev.target_id == *track_id && is_note_trigger_event(&ev.event_type))
            .collect();
        let has_audio_out = graph
            .connections
            .iter()
            .any(|c| c.source_id == *track_id && !c.is_modulation);
        if note_events.is_empty() && !has_audio_out {
            continue;
        }

        let mut midis: Vec<u8> = Vec::new();
        let mut total_dur = 0.0_f64;
        let mut has_poly_chord = false;
        for ev in &note_events {
            let ev_midis = extract_event_midis(ev);
            if ev_midis.len() > 1 || ev.event_type != EVENT_NOTE_ON {
                has_poly_chord = true;
            }
            midis.extend(ev_midis);
            total_dur += ev
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(FALLBACK_EVENT_DURATION_BEATS);
        }
        midis.sort_unstable();

        let (min_midi, max_midi) = (midis.first().copied(), midis.last().copied());
        let median_midi = (!midis.is_empty()).then(|| midis[midis.len() / 2]);
        let mean_dur = total_dur / (note_events.len().max(1) as f64);
        let lower = track_id.to_ascii_lowercase();
        let is_mel = contains_any(&lower, PRIMARY_MELODY_KEYWORDS)
            || contains_any(&lower, SECONDARY_MELODY_KEYWORDS);
        let is_pad = contains_any(&lower, PAD_KEYWORDS);
        let category = if canonical == MODULE_DRUM_MACHINE || contains_any(&lower, DRUM_KEYWORDS) {
            StemCategory::Drums
        } else if lower.contains("bass")
            || lower.contains("sub")
            || (!is_mel && !is_pad && median_midi.is_some_and(|m| m < BASS_MEDIAN_MIDI_CEILING))
        {
            StemCategory::Bass
        } else if is_pad
            || canonical == "Noise"
            || (!is_mel && has_poly_chord && mean_dur >= PAD_MIN_MEAN_DURATION_BEATS)
        {
            StemCategory::Pads
        } else {
            StemCategory::Melody
        };

        descriptors.push(TrackExportDescriptor {
            track_id: track_id.clone(),
            module_type: canonical,
            category,
            note_event_count: note_events.len(),
            min_midi,
            max_midi,
            min_note_name: min_midi.map(|m| midi_to_note_name(f64::from(m))),
            max_note_name: max_midi.map(|m| midi_to_note_name(f64::from(m))),
        });
    }
    descriptors
}

/// Level aliases a generator may carry besides `gain`; removed when it is silenced.
const LEVEL_ALIASES: [&str; 3] = ["vol", "volume", "level"];

/// Mutes a generator node: `muted`, zero gain, and no level alias that could override it.
fn silence_generator(node_cfg: &mut crate::types::AudioNodeConfig) {
    node_cfg
        .params
        .insert(PARAM_MUTED.to_string(), serde_json::Value::Bool(true));
    node_cfg
        .params
        .insert(PARAM_GAIN.to_string(), serde_json::Value::from(0.0_f64));
    for alias in LEVEL_ALIASES {
        node_cfg.params.remove(alias);
    }
}

/// True for events that start, stop or bend notes on a generator.
fn is_note_event(ev_type: &str) -> bool {
    is_note_trigger_event(ev_type)
        || matches!(ev_type, EVENT_NOTE_OFF | EVENT_NOTE_GLIDE | EVENT_CHORD_OFF)
}

/// Builds a cloned [`CompiledGraph`] that mutes a single generator track (`muted_track`).
///
/// The generator is silenced and its note events are dropped, while every bus, send, sidechain
/// and automation stays in place so rendering it next to the full mix shows what the track adds.
#[must_use]
pub fn build_muted_track_graph(graph: &CompiledGraph, muted_track: &str) -> CompiledGraph {
    let mut muted = graph.clone();
    if let Some(node_cfg) = muted.nodes.get_mut(muted_track) {
        silence_generator(node_cfg);
    }
    muted
        .events
        .retain(|ev| !(ev.target_id == muted_track && is_note_event(&ev.event_type)));
    muted
}

/// Builds a cloned [`CompiledGraph`] where only `active_tracks` are audible and all other
/// generator tracks (including continuous generators like `Noise`) are muted and disconnected.
#[must_use]
pub fn build_isolated_track_graph(
    graph: &CompiledGraph,
    active_tracks: &[String],
) -> CompiledGraph {
    let active_set: BTreeSet<&str> = active_tracks.iter().map(String::as_str).collect();
    let inactive_generators: BTreeSet<String> = classify_generator_tracks(graph)
        .into_iter()
        .filter(|d| !active_set.contains(d.track_id.as_str()))
        .map(|d| d.track_id)
        .collect();

    let mut isolated = graph.clone();
    for auto_send in ["__auto_reverb", "__auto_delay", "__auto_delay_hp"] {
        isolated.nodes.remove(auto_send);
    }
    for (node_id, node_cfg) in &mut isolated.nodes {
        if inactive_generators.contains(node_id) {
            silence_generator(node_cfg);
        }
    }

    let direct_routed_active: BTreeSet<String> = isolated
        .connections
        .iter()
        .filter(|c| {
            !c.is_modulation
                && active_set.contains(c.source_id.as_str())
                && is_master_sink_node(&c.target_id)
        })
        .map(|c| c.source_id.clone())
        .collect();

    let is_auto_fx = |s: &str| matches!(s, "__auto_reverb" | "__auto_delay" | "__auto_delay_hp");
    isolated.connections.retain(|conn| {
        let is_stale_kit_send = !conn.is_modulation
            && direct_routed_active.contains(&conn.source_id)
            && matches!(conn.target_id.as_str(), "echo" | "space" | "dist");
        !is_auto_fx(&conn.source_id)
            && !is_auto_fx(&conn.target_id)
            && !is_stale_kit_send
            && (conn.is_modulation || !inactive_generators.contains(&conn.source_id))
    });

    for kit_bus in ["echo", "space", "dist"] {
        if !isolated
            .connections
            .iter()
            .any(|c| !c.is_modulation && c.target_id == kit_bus)
        {
            isolated.nodes.remove(kit_bus);
            isolated
                .connections
                .retain(|c| c.source_id != kit_bus && c.target_id != kit_bus);
        }
    }

    isolated.events.retain(|ev| {
        if ev.event_type == EVENT_AUTOMATE {
            let p_tgt = ev
                .params
                .get(PARAM_TARGET_ID)
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&ev.target_id);
            !inactive_generators.contains(&ev.target_id) && !inactive_generators.contains(p_tgt)
        } else if is_note_event(&ev.event_type) {
            active_set.contains(ev.target_id.as_str())
        } else {
            !inactive_generators.contains(&ev.target_id)
        }
    });
    isolated
}

/// Formats a 16-step bar array with 2 spaces between 4-step beat groups (`SPEC.md` §5.1).
#[must_use]
pub fn format_16th_steps_grid(steps: &[String; STEPS_PER_BAR]) -> String {
    format!(
        "{}  {}  {}  {}",
        steps[0..STEPS_PER_BEAT].join(" "),
        steps[STEPS_PER_BEAT..STEPS_PER_BEAT * 2].join(" "),
        steps[STEPS_PER_BEAT * 2..STEPS_PER_BEAT * 3].join(" "),
        steps[STEPS_PER_BEAT * 3..STEPS_PER_BAR].join(" ")
    )
}

/// Extracts a bar-by-bar 16th-note [`SymbolicMelodyReport`] for all `Melody` tracks (or `filter_tracks` when `Some`).
#[must_use]
pub fn extract_symbolic_melody_report(
    graph: &CompiledGraph,
    filter_tracks: Option<&[String]>,
) -> SymbolicMelodyReport {
    let descriptors = classify_generator_tracks(graph);
    let selected: Vec<&TrackExportDescriptor> = if let Some(filter) = filter_tracks {
        let filter_set: BTreeSet<&str> = filter.iter().map(String::as_str).collect();
        descriptors
            .iter()
            .filter(|d| filter_set.contains(d.track_id.as_str()))
            .collect()
    } else {
        let mel: Vec<_> = descriptors
            .iter()
            .filter(|d| d.category == StemCategory::Melody && d.note_event_count > 0)
            .collect();
        let primary_mel: Vec<_> = mel
            .iter()
            .copied()
            .filter(|d| contains_any(&d.track_id.to_ascii_lowercase(), PRIMARY_MELODY_KEYWORDS))
            .collect();
        if !primary_mel.is_empty() {
            primary_mel
        } else if !mel.is_empty() {
            mel
        } else {
            descriptors
                .iter()
                .filter(|d| d.category != StemCategory::Drums && d.note_event_count > 0)
                .collect()
        }
    };

    let max_event_beat = graph.events.iter().fold(0.0_f64, |acc, ev| {
        let dur = ev
            .params
            .get(PARAM_DURATION_BEATS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        acc.max(ev.time_in_beats + dur)
    });
    let total_beats = graph
        .loop_length_beats
        .max(max_event_beat)
        .max(BEATS_PER_BAR);
    let total_bars = ((total_beats / BEATS_PER_BAR).ceil() as usize).max(1);
    let tracks = selected
        .into_iter()
        .map(|desc| transcribe_single_track(graph, desc, total_bars))
        .collect();
    SymbolicMelodyReport {
        bpm: graph.bpm,
        total_bars,
        tracks,
    }
}

fn transcribe_single_track(
    graph: &CompiledGraph,
    desc: &TrackExportDescriptor,
    total_bars: usize,
) -> TrackMelodyTranscription {
    let mut events: Vec<_> = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == desc.track_id && is_note_trigger_event(&ev.event_type))
        .collect();
    events.sort_by(|a, b| {
        a.time_in_beats
            .partial_cmp(&b.time_in_beats)
            .unwrap_or(core::cmp::Ordering::Equal)
    });

    let mut bars: Vec<BarMelodyLine> = (0..total_bars)
        .map(|idx| BarMelodyLine {
            bar: idx + 1,
            start_beat: (idx as f64) * BEATS_PER_BAR,
            steps_16th: core::array::from_fn(|_| "_".to_string()),
            formatted_grid: String::new(),
            note_count: 0,
        })
        .collect();

    let total_steps = total_bars * STEPS_PER_BAR;
    let mut onset_at_step = vec![false; total_steps];
    let (mut vel_sum, mut dur_sum, mut note_count) = (0.0_f64, 0.0_f64, 0usize);

    for ev in &events {
        let Some(&top_midi) = extract_event_midis(ev).iter().max() else {
            continue;
        };
        let vel = ev
            .params
            .get(PARAM_VELOCITY)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(FALLBACK_EVENT_VELOCITY);
        let dur = ev
            .params
            .get(PARAM_DURATION_BEATS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(FALLBACK_EVENT_DURATION_BEATS);
        vel_sum += vel;
        dur_sum += dur;
        note_count += 1;

        let step_signed = (ev.time_in_beats / STEP_16TH_BEATS).round() as isize;
        if step_signed < 0 || (step_signed as usize) >= total_steps {
            continue;
        }
        let step_idx = step_signed as usize;
        let (bar_idx, in_bar) = (step_idx / STEPS_PER_BAR, step_idx % STEPS_PER_BAR);
        bars[bar_idx].steps_16th[in_bar] = midi_to_note_name(f64::from(top_midi));
        if !onset_at_step[step_idx] {
            onset_at_step[step_idx] = true;
            bars[bar_idx].note_count += 1;
        }
        let span_steps = (dur / STEP_16TH_BEATS).round() as usize;
        for hold_offset in 1..span_steps {
            let hold_step = step_idx + hold_offset;
            if hold_step >= total_steps || onset_at_step[hold_step] {
                break;
            }
            let (h_bar, h_in_bar) = (hold_step / STEPS_PER_BAR, hold_step % STEPS_PER_BAR);
            if bars[h_bar].steps_16th[h_in_bar] == "_" {
                bars[h_bar].steps_16th[h_in_bar] = STEP_TIE_TOKEN.to_string();
            }
        }
    }

    for bar in &mut bars {
        bar.formatted_grid = format_16th_steps_grid(&bar.steps_16th);
    }
    let denom = (note_count.max(1)) as f64;
    TrackMelodyTranscription {
        track_id: desc.track_id.clone(),
        category: desc.category,
        total_notes: note_count,
        min_note: desc
            .min_note_name
            .clone()
            .unwrap_or_else(|| "-".to_string()),
        max_note: desc
            .max_note_name
            .clone()
            .unwrap_or_else(|| "-".to_string()),
        mean_velocity: if note_count > 0 { vel_sum / denom } else { 0.0 },
        mean_gate_beats: if note_count > 0 { dur_sum / denom } else { 0.0 },
        bars,
    }
}

/// Formats a [`SymbolicMelodyReport`] as a clean, human-readable bar-by-bar text score.
#[must_use]
pub fn format_symbolic_melody_text(report: &SymbolicMelodyReport) -> String {
    let mut lines = vec![
        format!(
            "# Symbolic Melody Transcription (BPM: {:.1}, Total Bars: {})",
            report.bpm, report.total_bars
        ),
        String::new(),
    ];
    for track in &report.tracks {
        lines.push(format!(
            "## Track: {} [{}] — {} notes | range: {}..{} | mean vel: {:.2} | mean gate: {:.3} beats",
            track.track_id, track.category.as_str(), track.total_notes, track.min_note, track.max_note, track.mean_velocity, track.mean_gate_beats
        ));
        for bar in &track.bars {
            if bar.note_count > 0 || bar.steps_16th.iter().any(|s| s != "_") {
                lines.push(format!(
                    "  Bar {:>3} (beat {:>6.1}): [{}] ({} notes)",
                    bar.bar, bar.start_beat, bar.formatted_grid, bar.note_count
                ));
            }
        }
        lines.push(String::new());
    }
    format!("{}\n", lines.join("\n"))
}

/// Descriptor for a single mixer channel stem feeding the master mix bus (`F-08`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixerChannelStem {
    /// Canonical user-facing mixer channel name (`drums`, `bass`, `lead`, `space`, etc.).
    pub channel_id: String,
    /// Tail node IDs feeding directly into the master mix bus (`__automix` / `master` / `out`).
    pub tail_node_ids: Vec<String>,
}

fn is_inline_stage_suffix(node_id: &str) -> bool {
    node_id.ends_with("_strip")
        || node_id.ends_with("_mix_ext")
        || node_id.ends_with("_filter")
        || node_id.ends_with("_dc")
        || node_id.rsplit_once('_').is_some_and(|(_, suffix)| {
            !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
        })
}

fn resolve_mixer_channel_name(graph: &CompiledGraph, tail_id: &str) -> String {
    if let Some(base) = tail_id.strip_suffix("_strip")
        && !base.is_empty()
    {
        return base.to_string();
    }
    let mut cur = tail_id;
    let mut visited = BTreeSet::new();
    while visited.insert(cur) {
        if graph
            .nodes
            .get(cur)
            .is_some_and(|n| n.params.contains_key("bus_members"))
        {
            return cur.to_string();
        }
        if !is_inline_stage_suffix(cur) {
            return cur.to_string();
        }
        let mut incoming = graph.connections.iter().filter(|c| {
            c.target_id == cur
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.source_id.contains("_send_")
                && !c.source_id.starts_with("send_")
        });
        let Some(first) = incoming.next() else {
            break;
        };
        if incoming.next().is_some() {
            break;
        }
        cur = first.source_id.as_str();
    }
    cur.to_string()
}

fn tail_has_audible_upstream(graph: &CompiledGraph, tail_id: &str) -> bool {
    let mut stack = vec![tail_id];
    let mut visited = BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if graph
            .events
            .iter()
            .any(|ev| ev.target_id == cur && is_note_trigger_event(&ev.event_type))
        {
            return true;
        }
        if let Some(cfg) = graph.nodes.get(cur) {
            let canon = resolve_canonical_module(&cfg.module_type);
            if matches!(
                canon.as_str(),
                "Noise" | "AudioClip" | "Looper" | "AudioIn" | "Oscillator"
            ) {
                return true;
            }
        }
        for conn in &graph.connections {
            if conn.target_id == cur && !conn.is_modulation && conn.target_param.is_none() {
                stack.push(conn.source_id.as_str());
            }
        }
    }
    false
}

fn collect_master_chain_nodes(graph: &CompiledGraph) -> BTreeSet<&str> {
    let mut chain: BTreeSet<&str> = BTreeSet::new();
    for id in graph.nodes.keys() {
        if is_master_sink_node(id.as_str()) {
            chain.insert(id.as_str());
        }
    }
    let mut grew = true;
    while grew {
        grew = false;
        for conn in &graph.connections {
            if !conn.is_modulation
                && conn.target_param.is_none()
                && chain.contains(conn.source_id.as_str())
                && chain.insert(conn.target_id.as_str())
            {
                grew = true;
            }
        }
    }
    chain
}

/// Identifies every active mixer channel feeding the master mix bus (`--stems <DIR>`, `F-08`).
#[must_use]
pub fn classify_mixer_channel_stems(graph: &CompiledGraph) -> Vec<MixerChannelStem> {
    let master_chain = collect_master_chain_nodes(graph);
    let mut by_channel: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for conn in &graph.connections {
        let target_is_master = is_master_sink_node(conn.target_id.as_str())
            || master_chain.contains(conn.target_id.as_str());
        let source_is_master = is_master_sink_node(conn.source_id.as_str())
            || master_chain.contains(conn.source_id.as_str());
        if conn.is_modulation
            || conn.target_param.is_some()
            || !target_is_master
            || source_is_master
            || conn.source_id.starts_with("__")
        {
            continue;
        }
        if !tail_has_audible_upstream(graph, &conn.source_id) {
            continue;
        }
        let channel_id = resolve_mixer_channel_name(graph, &conn.source_id);
        by_channel
            .entry(channel_id)
            .or_default()
            .insert(conn.source_id.clone());
    }
    by_channel
        .into_iter()
        .map(|(channel_id, tails)| MixerChannelStem {
            channel_id,
            tail_node_ids: tails.into_iter().collect(),
        })
        .collect()
}

/// Builds a cloned [`CompiledGraph`] routing only `channel` into the master mix bus (`F-08`),
/// preserving sub-bus compression, post-fader return sends, and sidechain triggers.
#[must_use]
pub fn build_isolated_mixer_channel_graph(
    graph: &CompiledGraph,
    channel: &MixerChannelStem,
) -> CompiledGraph {
    let master_chain = collect_master_chain_nodes(graph);
    let tail_set: BTreeSet<&str> = channel.tail_node_ids.iter().map(String::as_str).collect();
    let mut isolated = graph.clone();
    for auto_fx in AUTO_FX_NODE_IDS {
        isolated.nodes.remove(auto_fx);
    }
    isolated.connections.retain(|conn| {
        if AUTO_FX_NODE_IDS.contains(&conn.source_id.as_str())
            || AUTO_FX_NODE_IDS.contains(&conn.target_id.as_str())
        {
            return false;
        }
        let target_is_master = is_master_sink_node(conn.target_id.as_str())
            || master_chain.contains(conn.target_id.as_str());
        let source_is_master = is_master_sink_node(conn.source_id.as_str())
            || master_chain.contains(conn.source_id.as_str());
        if !conn.is_modulation
            && conn.target_param.is_none()
            && target_is_master
            && !source_is_master
        {
            return tail_set.contains(conn.source_id.as_str());
        }
        true
    });
    isolated
}

/// Sanitizes a logical mixer channel identifier into a safe basename component for `<name>.wav`.
#[cfg(all(feature = "std", feature = "native-codecs"))]
fn sanitize_stem_file_stem(channel_id: &str) -> String {
    let sanitized: String = channel_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('_');
    if trimmed.is_empty() {
        String::from("stem")
    } else {
        String::from(trimmed)
    }
}

/// Exports every active mixer channel feeding the master mix bus into `<out_dir>/<channel>.wav`
/// in a **single full-graph pass** and **O(1) constant chunk RAM** (`ML.106b`).
///
/// Preserves live cross-track sidechain compression, sub-bus processing, shared post-fader return
/// buses, per-track `mix {}` gain/pan/polarity/width, variable-BPM [`crate::runtime::subsystems_and_video::MasterTempoMap`]
/// curves, and optional `beat_window` (`Some((start_beat, end_beat, warm_tail_beats))`) pre-roll.
///
/// # Errors
///
/// Returns a descriptive error string if creating `out_dir`, initializing any WAV encoder,
/// streaming audio chunks, or finalizing headers fails.
#[cfg(all(feature = "std", feature = "native-codecs"))]
pub fn export_mixer_stems_single_pass(
    graph: &CompiledGraph,
    out_dir: &std::path::Path,
    duration_secs: f32,
    sample_rate: f32,
    bit_depth: audio_engine::io::BitDepth,
    beat_window: Option<(f64, f64, f64)>,
) -> Result<
    Vec<(
        String,
        std::path::PathBuf,
        crate::analysis::streaming::StreamingMeterReport,
    )>,
    String,
> {
    use crate::{
        render_output::{EncodedAudioSink, MasterWriter},
        runtime::{AudioRuntime, subsystems_and_video::MasterTempoMap},
    };

    const MIN_EXPORT_SAMPLE_RATE_HZ: f32 = 8_000.0;

    std::fs::create_dir_all(out_dir)
        .map_err(|err| format!("failed to create '{}': {err}", out_dir.display()))?;

    let channels = classify_mixer_channel_stems(graph);
    if channels.is_empty() {
        return Ok(Vec::new());
    }

    let safe_sr = if sample_rate.is_finite() && sample_rate >= MIN_EXPORT_SAMPLE_RATE_HZ {
        sample_rate
    } else {
        crate::types::constants::DEFAULT_RENDER_SAMPLE_RATE_HZ as f32
    };
    let sr_u32 = safe_sr.round() as u32;
    let total_secs = if let Some((start_beat, end_beat, _warm_tail)) = beat_window {
        MasterTempoMap::from_graph(graph).duration_secs_between(start_beat, end_beat) as f32
    } else {
        duration_secs.max(0.0)
    };

    let mut targets: Vec<(String, std::path::PathBuf, MasterWriter<EncodedAudioSink>)> =
        Vec::with_capacity(channels.len());
    let mut used_stems: BTreeSet<String> = BTreeSet::new();
    for ch in &channels {
        let base = sanitize_stem_file_stem(&ch.channel_id);
        let unique_stem = if used_stems.insert(base.clone()) {
            base
        } else {
            let mut suffix = 2_usize;
            loop {
                let candidate = format!("{base}_{suffix}");
                if used_stems.insert(candidate.clone()) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        let wav_path = out_dir.join(format!("{unique_stem}.wav"));
        let sink = EncodedAudioSink::create_with_bit_depth(&wav_path, sr_u32, bit_depth)
            .map_err(|err| format!("creating stem '{}' failed: {err}", wav_path.display()))?;
        let writer = MasterWriter::new(sink, safe_sr, total_secs, false);
        targets.push((ch.channel_id.clone(), wav_path, writer));
    }

    let mut runtime = AudioRuntime::new(safe_sr);
    runtime.load_graph(graph.clone(), false);
    runtime.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);

    runtime.render_mixer_stems_single_pass(
        &channels,
        duration_secs,
        beat_window,
        |ch_idx, left, right| targets[ch_idx].2.push(left, right),
        None,
    )?;

    let mut reports = Vec::with_capacity(targets.len());
    for (channel_id, wav_path, writer) in targets {
        let outcome = writer
            .finish_outcome()
            .map_err(|err| format!("finalizing stem '{}' failed: {err}", wav_path.display()))?;
        reports.push((channel_id, wav_path, outcome.levels));
    }
    Ok(reports)
}
