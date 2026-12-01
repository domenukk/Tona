use alloc::{string::ToString, vec, vec::Vec};

use hashbrown::HashMap;

use super::*;
use crate::{
    automation_shape::{AutomationSegment, AutomationShape},
    types::{
        CompiledGraph,
        constants::{
            CURVE_LINEAR, PARAM_CURVE, PARAM_END_BEAT, PARAM_FROM, PARAM_PARAMETER,
            PARAM_START_BEAT, PARAM_TO,
        },
    },
};

const BAR: f64 = 4.0;
const PAD: &str = "pad";
const BELL: &str = "bell";
const BASS: &str = "bass";
const FILTER: &str = "filter";
const TOLERANCE: f64 = 1e-9;

fn note(target: &str, beat: f64, duration: f64, velocity: f64) -> ScheduledEvent {
    let mut params = HashMap::new();
    params.insert(
        PARAM_DURATION_BEATS.to_string(),
        serde_json::json!(duration),
    );
    params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
    ScheduledEvent {
        time_in_beats: beat,
        target_id: target.to_string(),
        event_type: EVENT_NOTE_ON.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    }
}

fn ramp(target: &str, start: f64, end: f64, from: f64, to: f64) -> ScheduledEvent {
    let mut params = HashMap::new();
    params.insert(PARAM_PARAMETER.to_string(), serde_json::json!(PARAM_CUTOFF));
    params.insert(PARAM_FROM.to_string(), serde_json::json!(from));
    params.insert(PARAM_TO.to_string(), serde_json::json!(to));
    params.insert(PARAM_START_BEAT.to_string(), serde_json::json!(start));
    params.insert(PARAM_END_BEAT.to_string(), serde_json::json!(end));
    params.insert(PARAM_CURVE.to_string(), serde_json::json!(CURVE_LINEAR));
    ScheduledEvent {
        time_in_beats: start,
        target_id: target.to_string(),
        event_type: EVENT_AUTOMATE.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    }
}

fn spec(start: f64, length: f64, curve: MorphCurve) -> MorphSpec {
    MorphSpec {
        window: MorphWindow {
            start_beat: start,
            length_beats: length,
            bar_beats: BAR,
        },
        curve,
        tempo: MorphTempo::SONG_TEMPO,
    }
}

fn plan(spec: MorphSpec) -> MorphPlan {
    MorphPlan::new(spec).expect("valid morph")
}

fn param(event: &ScheduledEvent, key: &str) -> f64 {
    event
        .params
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .expect("numeric parameter")
}

fn onsets<'a>(events: &'a [ScheduledEvent], target: &str) -> Vec<&'a ScheduledEvent> {
    events
        .iter()
        .filter(|ev| ev.target_id == target && ev.event_type == EVENT_NOTE_ON)
        .collect()
}

/// One note per beat on `target` over `[start, end)`.
fn pulse(target: &str, start: f64, end: f64, duration: f64) -> Vec<ScheduledEvent> {
    let beats = (end - start) as usize;
    (0..beats)
        .map(|i| note(target, start + i as f64, duration, DEFAULT_NOTE_VELOCITY))
        .collect()
}

#[test]
fn curve_names_round_trip() {
    for curve in [MorphCurve::Linear, MorphCurve::SCurve] {
        assert_eq!(MorphCurve::parse(curve.name()), Some(curve));
    }
    assert_eq!(MorphCurve::parse("#SCurve"), Some(MorphCurve::SCurve));
    assert_eq!(MorphCurve::parse("wobble"), None);
    assert_eq!(MorphCurve::default(), MorphCurve::SCurve);
}

#[test]
fn crossfade_is_equal_power_and_monotonic() {
    let spec = spec(0.0, 16.0, MorphCurve::SCurve);
    let mut previous_in = -1.0;
    for step in 0..=16 {
        let (out_gain, in_gain) = spec.crossfade_gains(f64::from(step));
        assert!((out_gain * out_gain + in_gain * in_gain - 1.0).abs() < TOLERANCE);
        assert!(in_gain >= previous_in);
        previous_in = in_gain;
    }
    assert_eq!(spec.crossfade_gains(0.0), (1.0, 0.0));
    let (out_end, in_end) = spec.crossfade_gains(16.0);
    assert!(out_end.abs() < TOLERANCE && (in_end - 1.0).abs() < TOLERANCE);
}

#[test]
fn handoff_lands_on_bar_line_nearest_middle() {
    let window = |length| MorphWindow {
        start_beat: 8.0,
        length_beats: length,
        bar_beats: BAR,
    };
    assert_eq!(window(16.0).handoff_position(), 8.0);
    assert_eq!(window(12.0).handoff_position(), 8.0);
    assert_eq!(window(4.0).handoff_position(), 4.0);
    assert_eq!(window(2.0).handoff_position(), 1.0);
}

#[test]
fn exclusive_instruments_cross_fade_their_velocities() {
    let spec = spec(16.0, 16.0, MorphCurve::Linear);
    let outgoing = pulse(PAD, 0.0, 32.0, 1.0);
    let incoming = pulse(BELL, 16.0, 48.0, 1.0);
    let merged = morph_events(outgoing, incoming, &plan(spec));
    let gains = |beat: f64| spec.crossfade_gains(beat - spec.window.start_beat);
    let window_end = spec.window.start_beat + spec.window.length_beats;

    let pad = onsets(&merged, PAD);
    assert!(pad.iter().all(|ev| ev.time_in_beats < window_end));
    for ev in &pad {
        let expected = DEFAULT_NOTE_VELOCITY * gains(ev.time_in_beats).0;
        assert!((param(ev, PARAM_VELOCITY) - expected).abs() < TOLERANCE);
    }
    let bell = onsets(&merged, BELL);
    for ev in &bell {
        let expected = DEFAULT_NOTE_VELOCITY * gains(ev.time_in_beats).1;
        assert!((param(ev, PARAM_VELOCITY) - expected).abs() < TOLERANCE);
        assert!(gains(ev.time_in_beats).1 >= MIN_AUDIBLE_FADE_GAIN);
    }
    // The very first incoming note (gain 0) is inaudible and therefore dropped.
    assert!(
        bell.iter()
            .all(|ev| ev.time_in_beats > spec.window.start_beat)
    );
    // Bell notes after the window keep their written velocity.
    let after = bell.iter().filter(|ev| ev.time_in_beats >= 32.0).count();
    assert_eq!(after, 16);
    assert!(
        merged
            .windows(2)
            .all(|w| w[0].time_in_beats <= w[1].time_in_beats)
    );
}

#[test]
fn shared_instruments_hand_over_once_at_the_bar_line() {
    let spec = spec(16.0, 16.0, MorphCurve::SCurve);
    let handoff = spec.window.start_beat + spec.window.handoff_position();
    let outgoing = pulse(BASS, 0.0, 32.0, 3.0);
    let incoming = pulse(BASS, 16.0, 48.0, 1.0);
    let merged = morph_events(outgoing, incoming, &plan(spec));

    let bass = onsets(&merged, BASS);
    let mut beats: Vec<f64> = bass.iter().map(|ev| ev.time_in_beats).collect();
    beats.dedup();
    assert_eq!(
        beats.len(),
        bass.len(),
        "no doubled onsets on a shared part"
    );
    assert_eq!(beats.len(), 48, "no dropped beats on a shared part");
    for ev in &bass {
        // Shared parts are handed over, never faded.
        assert!((param(ev, PARAM_VELOCITY) - DEFAULT_NOTE_VELOCITY).abs() < TOLERANCE);
        if ev.time_in_beats < handoff {
            let release = ev.time_in_beats + param(ev, PARAM_DURATION_BEATS);
            assert!(
                release <= handoff + TOLERANCE,
                "outgoing note rings past hand-over"
            );
        }
    }
}

#[test]
fn shared_automation_glides_from_outgoing_to_incoming_value() {
    let spec = spec(16.0, 8.0, MorphCurve::Linear);
    let outgoing = vec![ramp(FILTER, 0.0, 32.0, 400.0, 3600.0)];
    let incoming = vec![ramp(FILTER, 16.0, 40.0, 1000.0, 7000.0)];
    let merged = morph_events(outgoing, incoming, &plan(spec));

    let segments: Vec<AutomationSegment> = merged
        .iter()
        .filter_map(AutomationSegment::from_event)
        .collect();
    let glide = segments
        .iter()
        .find(|seg| (seg.start_beat - 16.0).abs() < TOLERANCE)
        .expect("glide starts at the window start");
    // Linear cutoff ramps sweep evenly per octave: halfway through 400 -> 3600 Hz is 1200 Hz.
    let outgoing_at_start = (400.0_f64 * 3600.0).sqrt();
    let incoming_at_end = 1000.0 * 7.0_f64.cbrt();
    assert!(
        (f64::from(glide.from) - outgoing_at_start).abs() < 0.1,
        "outgoing value at start"
    );
    assert!(
        (f64::from(glide.to) - incoming_at_end).abs() < 0.1,
        "incoming value at end"
    );
    assert!((glide.end_beat - 24.0).abs() < TOLERANCE);
    assert_eq!(glide.shape, AutomationShape::Exponential);

    let continuation = segments
        .iter()
        .find(|seg| (seg.start_beat - 24.0).abs() < TOLERANCE)
        .expect("incoming ramp continues after the window");
    assert!((f64::from(continuation.from) - incoming_at_end).abs() < 0.1);
    assert!((continuation.end_beat - 40.0).abs() < TOLERANCE);
    assert!((f64::from(continuation.to) - 7000.0).abs() < 0.1);
    // The original outgoing ramp started before the window and is superseded at runtime;
    // the incoming ramp starting inside the window is replaced.
    assert_eq!(segments.len(), 3);
}

fn two_section_graph() -> CompiledGraph {
    let mut events = pulse(PAD, 0.0, 32.0, 1.0);
    events.extend(pulse(BELL, 32.0, 64.0, 1.0));
    events.push(ramp(FILTER, 32.0, 48.0, 500.0, 5000.0));
    let mut sections = HashMap::new();
    sections.insert("intro".to_string(), (0.0, 32.0));
    sections.insert("drop".to_string(), (32.0, 32.0));
    CompiledGraph {
        bpm: 120.0,
        root: "C2".to_string(),
        scale: "minor".to_string(),
        nodes: HashMap::new(),
        connections: Vec::new(),
        events,
        loop_length_beats: 64.0,
        loop_region_beats: None,
        loop_enabled: true,
        entry_beat: 0.0,
        markers: Vec::new(),
        sections,
        section_time_scales: [("intro".to_string(), 1.0), ("drop".to_string(), 1.0)]
            .into_iter()
            .collect(),
        sample_buffers: HashMap::new(),
    }
}

fn request(target: &str, start: f64, length: f64) -> LiveMorphRequest<'_> {
    LiveMorphRequest {
        target_section: target,
        start_beat: start,
        length_beats: length,
        curve: MorphCurve::SCurve,
        bar_beats: BAR,
    }
}

#[test]
fn live_morph_rejects_unknown_sections_and_bad_lengths() {
    let graph = two_section_graph();
    let err = splice_live_morph(&graph, &request("#bridge", 8.0, 8.0)).unwrap_err();
    assert_eq!(
        err,
        MorphError::UnknownSection {
            name: "bridge".to_string(),
            available: vec!["drop".to_string(), "intro".to_string()],
        }
    );
    let err = splice_live_morph(&graph, &request("drop", 8.0, 0.0)).unwrap_err();
    assert_eq!(err, MorphError::InvalidDuration(0.0));
}

#[test]
fn live_morph_shifts_target_section_to_the_playhead() {
    let graph = two_section_graph();
    let timeline = splice_live_morph(&graph, &request("#drop", 8.0, 8.0)).expect("morph");
    let shift = 8.0 - 32.0;

    assert_eq!(timeline.sections.get("drop"), Some(&(8.0, 32.0)));
    assert!((timeline.loop_length_beats - 40.0).abs() < TOLERANCE);
    assert_eq!(timeline.span.end_beat, 16.0);

    let pad = onsets(&timeline.events, PAD);
    assert!(pad.iter().all(|ev| ev.time_in_beats < 16.0));
    let bell = onsets(&timeline.events, BELL);
    assert_eq!(bell.last().map(|ev| ev.time_in_beats), Some(63.0 + shift));

    let filter = timeline
        .events
        .iter()
        .find_map(AutomationSegment::from_event)
        .expect("automation survives the splice");
    assert!((filter.start_beat - (32.0 + shift)).abs() < TOLERANCE);
    assert!((filter.end_beat - (48.0 + shift)).abs() < TOLERANCE);
}

#[test]
fn live_morph_window_is_capped_at_target_length() {
    let graph = two_section_graph();
    let timeline = splice_live_morph(&graph, &request("drop", 4.0, 100.0)).expect("morph");
    assert!((timeline.span.end_beat - timeline.span.start_beat - 32.0).abs() < TOLERANCE);
}

#[test]
fn section_names_are_normalised() {
    assert_eq!(clean_section_name(" #drop "), "drop");
    assert_eq!(clean_section_name(":drop"), "drop");
    assert_eq!(clean_section_name("\"drop\""), "drop");
}

fn tempo_spec(outgoing: f64, incoming: f64, curve: MorphCurve) -> MorphSpec {
    MorphSpec {
        tempo: MorphTempo { outgoing, incoming },
        ..spec(16.0, 8.0, curve)
    }
}

#[test]
fn steady_tempo_leaves_the_timeline_untouched() {
    let plan = plan(tempo_spec(1.25, 1.25, MorphCurve::SCurve));
    assert!((plan.end_beat() - (16.0 + 8.0 / 1.25)).abs() < TOLERANCE);
    for beat in [3.0, 16.0, 18.5, 22.0, 40.0] {
        assert!((plan.warp(Side::Incoming, beat) - beat).abs() < TOLERANCE);
    }
}

#[test]
fn linear_tempo_glide_matches_the_closed_form() {
    let (from, to, length) = (1.0, 1.5, 8.0);
    let plan = plan(tempo_spec(from, to, MorphCurve::Linear));
    // ∫ dm / (from + k m) over the window = ln(to / from) / k.
    let slope = (to - from) / length;
    let expected = (to / from).ln() / slope;
    assert!((plan.end_beat() - 16.0 - expected).abs() < 1e-9);
    assert!((plan.time_scale_at(0.0) - from).abs() < TOLERANCE);
    assert!((plan.time_scale_at(length) - to).abs() < TOLERANCE);
}

#[test]
fn both_sections_share_one_beat_grid_while_the_tempo_glides() {
    let (out_scale, in_scale) = (1.0, 1.4);
    let plan = plan(tempo_spec(out_scale, in_scale, MorphCurve::SCurve));
    // Beat n of each section inside the window lands on the same song beat: no flams.
    for beat in 0..8 {
        let position = f64::from(beat);
        let outgoing = plan.warp(Side::Outgoing, 16.0 + position / out_scale);
        let incoming = plan.warp(Side::Incoming, 16.0 + position / in_scale);
        assert!((outgoing - incoming).abs() < 1e-9, "beat {beat} flams");
    }
    // After the window the incoming section keeps its own spacing behind the glide.
    let after = 16.0 + 12.0 / in_scale;
    let expected = plan.end_beat() + 4.0 / in_scale;
    assert!((plan.warp_incoming(after) - expected).abs() < 1e-9);
}

#[test]
fn notes_follow_the_tempo_glide() {
    let (out_scale, in_scale) = (1.0, 2.0);
    let plan = plan(tempo_spec(out_scale, in_scale, MorphCurve::Linear));
    let incoming = vec![note(BELL, 16.0 + 2.0 / in_scale, 1.0 / in_scale, 1.0)];
    let merged = morph_events(Vec::new(), incoming, &plan);
    let bell = onsets(&merged, BELL);
    let onset = plan.warp(Side::Incoming, 16.0 + 2.0 / in_scale);
    let release = plan.warp(Side::Incoming, 16.0 + 3.0 / in_scale);
    assert!((bell[0].time_in_beats - onset).abs() < TOLERANCE);
    assert!((param(bell[0], PARAM_DURATION_BEATS) - (release - onset)).abs() < TOLERANCE);
}

#[test]
fn invalid_tempi_are_rejected() {
    assert_eq!(
        MorphPlan::new(tempo_spec(0.0, 1.0, MorphCurve::Linear)),
        Err(MorphError::InvalidTempo(0.0))
    );
}

#[test]
fn live_morph_into_a_faster_section_moves_it_behind_the_glide() {
    let mut graph = two_section_graph();
    graph.section_time_scales.insert("drop".to_string(), 1.5);
    let timeline = splice_live_morph(&graph, &request("drop", 8.0, 8.0)).expect("morph");
    let (start, dur) = timeline.sections["drop"];
    assert_eq!(start, 8.0);
    let plan = plan(MorphSpec {
        tempo: MorphTempo {
            outgoing: 1.0,
            incoming: 1.5,
        },
        curve: MorphCurve::SCurve,
        ..spec(8.0, 8.0, MorphCurve::SCurve)
    });
    assert!((timeline.span.end_beat - plan.end_beat()).abs() < TOLERANCE);
    assert!((start + dur - plan.warp_incoming(8.0 + 32.0)).abs() < TOLERANCE);
}

#[test]
fn local_grid_quantises_on_the_playing_sections_bars() {
    let mut graph = two_section_graph();
    graph.section_time_scales.insert("drop".to_string(), 2.0);
    let grid = local_grid_at(&graph, 33.0).expect("grid");
    assert_eq!(grid.origin_beat, 32.0);
    // Bars of the 2x section last 2 song beats.
    assert!((grid.next_boundary(33.0, BAR) - 34.0).abs() < TOLERANCE);
    assert!((grid.next_boundary(34.0, BAR) - 34.0).abs() < TOLERANCE);
    assert_eq!(grid.next_boundary(33.3, 0.0), 33.3);
}
