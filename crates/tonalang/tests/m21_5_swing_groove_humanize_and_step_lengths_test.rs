//! Gate R (Red-before-Green) integration & PCM audio timing suite for Milestone `M21.5`:
//! - **F8.2**: Swing and groove index by musical grid position (`step_base / grid_step_dur` and
//!   16th-note table slot), not raw array element index `i` (including relative walks).
//! - **F8.3**: `:n` step-length modifiers widen steps unconditionally (`n * grid_step_dur`),
//!   matching `SPEC.md` §5.2–§5.3 and `Parser::expr_step_beats` (`BarLineMisplaced`).
//! - **F6.3**: Explicit `swing` (global or local, including `0.0`) overrides a `groove:`
//!   template's built-in swing instead of summing with it, while keeping groove velocity accents
//!   and non-swing micro-timing across bare patterns, `.arp(...)`, and Euclidean schedulers.
//! - **F6.4**: Both inline `humanize` and canonical `SPEC.md` §6 `.humanize(...)` pattern/track
//!   transforms clamp step 0 to the active floor (`>= 0.0` at song start, `>= section_start`
//!   inside sections) so downbeats are never dropped by the runtime.
//! - **F6.5**: Groove templates obey `swing_offset` step-size rules (full triplet shuffle on
//!   `1/8`, zero timing shift on `1/4` / `step_dur > 0.5`, and 16th-slot table indexing).

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{CompiledGraph, ScheduledEvent},
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const BPM_120: f64 = 120.0;
const SAMPLES_PER_BEAT_AT_120: f64 = (SAMPLE_RATE_HZ as f64) * 60.0 / BPM_120;
const SIXTEENTH_BEATS: f64 = 0.25;
const EIGHTH_BEATS: f64 = 0.50;
const QUARTER_BEATS: f64 = 1.00;
const BAR_BEATS_4_4: f64 = 4.00;
const DEFAULT_MELODY_GATE: f64 = 0.88;
const SWING_TRIPLET_RATIO: f64 = 2.0 / 3.0;
const BEAT_TOLERANCE: f64 = 1e-9;
const DURATION_TOLERANCE: f64 = 1e-6;
const VELOCITY_TOLERANCE: f64 = 1e-4;
const ONSET_SAMPLE_TOLERANCE: isize = 24;
const MAX_MASTER_LOOKAHEAD_AND_RISE_SAMPLES: usize = 560;
const ONSET_ENVELOPE_THRESHOLD: f32 = 0.04;
const ONSET_RELEASE_FLOOR: f32 = 0.008;
const ONSET_PEAK_WINDOW_SAMPLES: usize = 128;
const ONSET_REFRACTORY_SAMPLES: usize = 2_400;
const MIN_HUMANIZED_DOWNBEAT_RMS_DBFS: f64 = -35.0;
const SILENCE_FLOOR_DBFS: f64 = -120.0;

fn compile_clean(script: &str) -> CompiledGraph {
    let result = compile(script);
    assert!(
        result.diagnostics.is_empty(),
        "Expected clean canonical SPEC.md compilation with zero diagnostics of any severity, got: {:?}\nScript:\n{script}",
        result.diagnostics
    );
    match result.graph {
        Some(graph) => graph,
        None => panic!("Expected CompiledGraph for valid script:\n{script}"),
    }
}

fn note_on_events_for<'a>(graph: &'a CompiledGraph, target_id: &str) -> Vec<&'a ScheduledEvent> {
    let mut events: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == target_id && ev.event_type == "note_on")
        .collect();
    events.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    events
}

fn chord_or_note_events_for<'a>(
    graph: &'a CompiledGraph,
    target_id: &str,
) -> Vec<&'a ScheduledEvent> {
    let mut events: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|ev| {
            ev.target_id == target_id
                && (ev.event_type == "note_on" || ev.event_type == "play_chord")
        })
        .collect();
    events.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    events
}

fn event_velocity(ev: &ScheduledEvent) -> f64 {
    match ev
        .params
        .get("velocity")
        .and_then(serde_json::Value::as_f64)
    {
        Some(v) => v,
        None => panic!("Expected numeric velocity parameter on event: {ev:?}"),
    }
}

fn event_midi_note(ev: &ScheduledEvent) -> f64 {
    match ev.params.get("note").and_then(serde_json::Value::as_f64) {
        Some(n) => n,
        None => panic!("Expected numeric note parameter on event: {ev:?}"),
    }
}

fn event_duration_beats(ev: &ScheduledEvent) -> f64 {
    match ev
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
    {
        Some(d) => d,
        None => panic!("Expected numeric duration_beats parameter on event: {ev:?}"),
    }
}

fn render_mono_pcm(graph: CompiledGraph, duration_secs: f32) -> Vec<f32> {
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(duration_secs);
    assert_eq!(left.len(), right.len(), "Stereo render channels must match");
    assert!(!left.is_empty(), "Rendered PCM buffer must be non-empty");
    left.iter()
        .zip(right.iter())
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect()
}

fn detect_rising_onsets(samples: &[f32], threshold: f32, refractory_samples: usize) -> Vec<usize> {
    let mut onsets = Vec::new();
    let mut armed = true;
    let mut next_allowed = 0usize;
    for (idx, &sample) in samples.iter().enumerate() {
        if !armed && idx >= next_allowed {
            let win_end = (idx + ONSET_PEAK_WINDOW_SAMPLES).min(samples.len());
            let local_peak = samples[idx..win_end]
                .iter()
                .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
            if local_peak <= ONSET_RELEASE_FLOOR {
                armed = true;
            }
        }
        if armed && idx >= next_allowed && sample.abs() >= threshold {
            onsets.push(idx);
            armed = false;
            next_allowed = idx + refractory_samples;
        }
    }
    onsets
}

fn rms_dbfs(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return SILENCE_FLOOR_DBFS;
    }
    let mean_sq: f64 = samples
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / (samples.len() as f64);
    if mean_sq <= 1e-12 {
        SILENCE_FLOOR_DBFS
    } else {
        10.0 * mean_sq.log10()
    }
}

fn assert_onset_spacing_from_downbeat(
    onsets: &[usize],
    idx: usize,
    expected_beat: f64,
    label: &str,
) {
    assert!(
        onsets[0] <= MAX_MASTER_LOOKAHEAD_AND_RISE_SAMPLES,
        "{label}: downbeat onset[0] = {} exceeded MasterBus lookahead + 1ms rise bound ({MAX_MASTER_LOOKAHEAD_AND_RISE_SAMPLES})",
        onsets[0]
    );
    let actual_delta = onsets[idx] as isize - onsets[0] as isize;
    let expected_delta = (expected_beat * SAMPLES_PER_BEAT_AT_120).round() as isize;
    let diff = (actual_delta - expected_delta).abs();
    assert!(
        diff <= ONSET_SAMPLE_TOLERANCE,
        "{label}[{idx}]: expected PCM onset spacing {expected_delta} samples ({expected_beat:.6} beats from downbeat), \
         got {actual_delta} samples (onset[0]={}, onset[{idx}]={}, diff={diff})",
        onsets[0],
        onsets[idx]
    );
}

#[test]
fn test_f8_2_swing_and_groove_index_by_grid_position_not_element_index() {
    let swing_amount = 0.30;
    let script = "\
bpm: 120
swing: 0.30
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4:0.5beats D4:0.25beats E4:0.25beats F4:0.25beats _:2.75beats]
}
";
    let graph = compile_clean(script);
    let events = note_on_events_for(&graph, "lead");
    assert_eq!(
        events.len(),
        4,
        "Expected 4 note_on events in 1-bar pattern"
    );

    // C4 at 0.00 (16th slot 0, even) -> unswung (0.00)
    // D4 at 0.50 (16th slot 2, even!) -> unswung (0.50)
    // E4 at 0.75 (16th slot 3, odd!)  -> swung by 0.30 * (2/3) * 0.25 = +0.05 -> 0.80
    // F4 at 1.00 (16th slot 4, even!) -> unswung (1.00)
    let expected_e4_beat = 0.75 + swing_amount * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
    let expected_beats = [0.00, 0.50, expected_e4_beat, 1.00];
    for (idx, (&ev, &want)) in events.iter().zip(expected_beats.iter()).enumerate() {
        assert!(
            (ev.time_in_beats - want).abs() < BEAT_TOLERANCE,
            "F8.2 event {idx}: expected beat {want:.6}, got {:.6}",
            ev.time_in_beats
        );
    }

    let pcm = render_mono_pcm(graph, 1.0);
    let onsets = detect_rising_onsets(&pcm, ONSET_ENVELOPE_THRESHOLD, ONSET_REFRACTORY_SAMPLES);
    assert!(
        onsets.len() >= 4,
        "Expected >= 4 detected PCM onsets for F8.2, got {onsets:?}"
    );
    for (idx, &want_beat) in expected_beats.iter().enumerate() {
        assert_onset_spacing_from_downbeat(&onsets, idx, want_beat, "F8.2 PCM onset");
    }

    // Canonical unitless `:2` notation `[C4:2 D4 E4 F4 _:11]` under `swing: 0.30`.
    let colon_swing_script = "\
bpm: 120
swing: 0.30
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4:2 D4 E4 F4 _:11]
}
";
    let colon_graph = compile_clean(colon_swing_script);
    let colon_events = note_on_events_for(&colon_graph, "lead");
    assert_eq!(colon_events.len(), 4);
    for (idx, (&ev, &want)) in colon_events.iter().zip(expected_beats.iter()).enumerate() {
        assert!(
            (ev.time_in_beats - want).abs() < BEAT_TOLERANCE,
            "F8.2 `:2` event {idx}: expected beat {want:.6}, got {:.6}",
            ev.time_in_beats
        );
    }

    // Groove velocity/timing indexing on `#mpc60` after a 2-step note:
    // D4 sits at 16th slot 2 (MPC60_VEL[2] = 0.90), E4 sits at 16th slot 3 (MPC60_VEL[3] = 0.84).
    let groove_script = "\
bpm: 120
groove: #vintage_swing
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4:2 D4 E4 _:12]
}
";
    let groove_graph = compile_clean(groove_script);
    let gr_events = note_on_events_for(&groove_graph, "lead");
    assert_eq!(gr_events.len(), 3);
    assert!(
        (gr_events[1].time_in_beats - 0.50).abs() < BEAT_TOLERANCE,
        "F8.2 groove D4 on even 16th slot 2 must stay on-grid at 0.50, got {}",
        gr_events[1].time_in_beats
    );
    let expected_mpc60_e4 = 0.75 + 0.16 * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
    assert!(
        (gr_events[2].time_in_beats - expected_mpc60_e4).abs() < BEAT_TOLERANCE,
        "F8.2 groove E4 on odd 16th slot 3 must receive #mpc60 swing ({expected_mpc60_e4:.6}), got {}",
        gr_events[2].time_in_beats
    );
    let expected_vel_ratio = 0.90 / 0.84;
    let actual_vel_ratio = event_velocity(gr_events[1]) / event_velocity(gr_events[2]);
    assert!(
        (actual_vel_ratio - expected_vel_ratio).abs() < VELOCITY_TOLERANCE,
        "F8.2 groove velocity ratio D4/E4 must match MPC60_VEL[2]/MPC60_VEL[3] ({expected_vel_ratio:.5}), got {actual_vel_ratio:.5}"
    );
}

#[test]
fn test_f8_2_and_f8_3_relative_walk_colon_step_lengths_and_grid_swing_pcm() {
    let swing_amount = 0.30;
    // Canonical relative walk `[C4:2 +2 -1 F4]` (5 sixteenth steps = 1.25 beats per cycle):
    // - C4:2 -> MIDI 60 at beat 0.00 (even 16th slot 0, duration = 0.50 * 0.85 = 0.425 beats)
    // - +2   -> MIDI 64 (E4) at beat 0.50 (even 16th slot 2, unswung!)
    // - -1   -> MIDI 62 (D4) at beat 0.75 + 0.30*(2/3)*0.25 = 0.80 (odd 16th slot 3, swung!)
    // - F4   -> MIDI 65 (F4) at beat 1.00 (even 16th slot 4, unswung!)
    // - Pass 1 repeats at beat 1.25 (odd 16th slot 5 relative to section, or pattern-local 0.00).
    let walk_script = "\
bpm: 120
root: C4
scale: #major
swing: 0.30
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4:2 +2 -1 F4]
}
";
    let graph = compile_clean(walk_script);
    let events = note_on_events_for(&graph, "lead");
    assert!(
        events.len() >= 5,
        "Expected >= 5 events in 1-bar loop of 5-step relative-walk pattern, got {}",
        events.len()
    );

    let expected_d4_beat = 0.75 + swing_amount * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
    let expected_first_five = [0.00, 0.50, expected_d4_beat, 1.00, 1.25];
    let expected_midis = [60.0, 64.0, 62.0, 65.0, 60.0];
    for idx in 0..5 {
        assert!(
            (events[idx].time_in_beats - expected_first_five[idx]).abs() < BEAT_TOLERANCE,
            "Relative-walk event {idx}: expected beat {:.6}, got {:.6}",
            expected_first_five[idx],
            events[idx].time_in_beats
        );
        assert!(
            (event_midi_note(events[idx]) - expected_midis[idx]).abs() < DURATION_TOLERANCE,
            "Relative-walk event {idx}: expected MIDI {}, got {}",
            expected_midis[idx],
            event_midi_note(events[idx])
        );
    }
    let expected_c4_dur = 2.0 * SIXTEENTH_BEATS * DEFAULT_MELODY_GATE;
    assert!(
        (event_duration_beats(events[0]) - expected_c4_dur).abs() < DURATION_TOLERANCE,
        "C4:2 duration must resolve via StepLengthSpec (expected {expected_c4_dur:.4} beats, got {:.4})",
        event_duration_beats(events[0])
    );

    let pcm = render_mono_pcm(graph, 1.0);
    let onsets = detect_rising_onsets(&pcm, ONSET_ENVELOPE_THRESHOLD, ONSET_REFRACTORY_SAMPLES);
    assert!(
        onsets.len() >= 5,
        "Expected >= 5 PCM onsets for `lead [C4:2 +2 -1 F4]`, got {onsets:?}"
    );
    for (idx, &want_beat) in expected_first_five.iter().enumerate() {
        assert_onset_spacing_from_downbeat(&onsets, idx, want_beat, "F8.2+F8.3 relative-walk PCM");
    }

    // Also verify `ParamLocked`-wrapped `RelativeStep` (`+2:2`) routes cleanly to melody walk:
    // `[C4 +2:2 -1 F4 _:11]` -> C4 at 0.00, E4 (+2:2) at 0.25 + swing (0.30), D4 (-1) at 0.75 + swing (0.80), F4 at 1.00.
    let locked_rel_script = "\
bpm: 120
root: C4
scale: #major
swing: 0.30
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4 +2:2 -1 F4 _:11]
}
";
    let locked_rel_graph = compile_clean(locked_rel_script);
    let locked_rel_events = note_on_events_for(&locked_rel_graph, "lead");
    assert_eq!(
        locked_rel_events.len(),
        4,
        "Expected 4 notes when `+2:2` wraps RelativeStep in ParamLocked, got {}",
        locked_rel_events.len()
    );
    let sw_16th = swing_amount * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
    let want_locked_beats = [0.00, 0.25 + sw_16th, 0.75 + sw_16th, 1.00];
    let want_locked_midis = [60.0, 64.0, 62.0, 65.0];
    for idx in 0..4 {
        assert!(
            (locked_rel_events[idx].time_in_beats - want_locked_beats[idx]).abs() < BEAT_TOLERANCE,
            "`+2:2` event {idx}: expected beat {:.6}, got {:.6}",
            want_locked_beats[idx],
            locked_rel_events[idx].time_in_beats
        );
        assert!(
            (event_midi_note(locked_rel_events[idx]) - want_locked_midis[idx]).abs()
                < DURATION_TOLERANCE,
            "`+2:2` event {idx}: expected MIDI {}, got {}",
            want_locked_midis[idx],
            event_midi_note(locked_rel_events[idx])
        );
    }
}

#[test]
fn test_f8_3_colon_step_length_widens_mixed_steps_and_matches_bar_lines() {
    let mixed_script = "\
bpm: 120
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#a 1bar {
    lead [C4:2 D4 E4 F4]
}
";
    let graph = compile_clean(mixed_script);
    let events = note_on_events_for(&graph, "lead");
    assert!(
        events.len() >= 5,
        "Expected >= 5 events across 1-bar loop of 5-step pattern, got {}",
        events.len()
    );
    let expected_first_five = [0.00, 0.50, 0.75, 1.00, 1.25];
    for (idx, &want) in expected_first_five.iter().enumerate() {
        assert!(
            (events[idx].time_in_beats - want).abs() < BEAT_TOLERANCE,
            "F8.3 mixed step {idx}: expected beat {want:.6}, got {:.6}",
            events[idx].time_in_beats
        );
    }

    let pcm = render_mono_pcm(graph, 1.0);
    let onsets = detect_rising_onsets(&pcm, ONSET_ENVELOPE_THRESHOLD, ONSET_REFRACTORY_SAMPLES);
    assert!(
        onsets.len() >= 5,
        "Expected >= 5 PCM onsets in first 2 beats of 5-step loop, got {onsets:?}"
    );
    for (idx, &want_beat) in expected_first_five.iter().enumerate() {
        assert_onset_spacing_from_downbeat(&onsets, idx, want_beat, "F8.3 mixed-step PCM onset");
    }

    // Multi-bar bar-line consistency check: 2 + 1 + 1 + 1 + 11 = 16 steps = 1 bar before `|`.
    let barline_script = "\
bpm: 120
mastering: #raw

lead = Sine(attack: 1ms, decay: 45ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    lead 0db
}

#two_bars 2bars {
    lead [C4:2 D4 E4 F4  _ _ _  _ _ _ _  _ _ _ _
        | G4:16]
}
";
    let bar_graph = compile_clean(barline_script);
    let bar_events = note_on_events_for(&bar_graph, "lead");
    assert_eq!(
        bar_events.len(),
        5,
        "Expected 4 notes in bar 1 + 1 note in bar 2"
    );
    assert!(
        (bar_events[4].time_in_beats - BAR_BEATS_4_4).abs() < BEAT_TOLERANCE,
        "F8.3 bar 2 G4:16 must start at exact beat 4.00, got {:.6}",
        bar_events[4].time_in_beats
    );
}

#[test]
fn test_f6_3_explicit_swing_overrides_groove_swing_including_zero_on_arp_and_euclid_pcm() {
    let explicit_swing = 0.15;
    let script = "\
bpm: 120
groove: #vintage_swing
swing: 0.15
mastering: #raw

hat = Sine(attack: 1ms, decay: 30ms, sustain: 0.0, release: 5ms, gain: 0.85)

mix {
    hat 0db
}

#a 1beat {
    hat [C5 C5 C5 C5]
}
";
    let graph = compile_clean(script);
    let events = note_on_events_for(&graph, "hat");
    assert_eq!(events.len(), 4);

    let expected_off_16th =
        SIXTEENTH_BEATS + explicit_swing * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
    assert!(
        (events[0].time_in_beats - 0.00).abs() < BEAT_TOLERANCE,
        "Step 0 must sit at 0.00, got {}",
        events[0].time_in_beats
    );
    assert!(
        (events[1].time_in_beats - expected_off_16th).abs() < BEAT_TOLERANCE,
        "F6.3: swing: 0.15 must override #mpc60 swing (expected {expected_off_16th:.6}, got {:.6})",
        events[1].time_in_beats
    );
    let vel_ratio = event_velocity(events[0]) / event_velocity(events[1]);
    let expected_mpc60_ratio = 1.04 / 0.80;
    assert!(
        (vel_ratio - expected_mpc60_ratio).abs() < 1e-2,
        "Expected #mpc60 velocity accent ratio ~{expected_mpc60_ratio:.4}, got {vel_ratio:.4}"
    );

    let pcm = render_mono_pcm(graph, 0.6);
    let onsets = detect_rising_onsets(&pcm, ONSET_ENVELOPE_THRESHOLD, ONSET_REFRACTORY_SAMPLES);
    assert!(
        onsets.len() >= 2,
        "Expected >= 2 PCM onsets for F6.3, got {onsets:?}"
    );
    assert_onset_spacing_from_downbeat(&onsets, 0, 0.00, "F6.3 onset");
    assert_onset_spacing_from_downbeat(&onsets, 1, expected_off_16th, "F6.3 overridden swing");

    // Critical Blocker 2 test: `groove: #vintage_swing` + global `swing: 0.0` (and local `swing: 0.0`)
    // on `.arp(...)` and `euclid` must override `#mpc60`'s `0.16` swing to straight 16ths (`0.25`)!
    let arp_zero_global_script = "\
bpm: 120
groove: #vintage_swing
swing: 0.0
mastering: #raw

arps = Sine(attack: 1ms, decay: 30ms, sustain: 0.0, release: 5ms, gain: 0.85)

mix {
    arps 0db
}

#a 1beat {
    arps.arp(Cm, 1/16, dur: 1beat)
}
";
    let arp_zero_global = compile_clean(arp_zero_global_script);
    let arp_evs = note_on_events_for(&arp_zero_global, "arps");
    assert_eq!(arp_evs.len(), 4);
    for (idx, ev) in arp_evs.iter().enumerate() {
        let want = (idx as f64) * SIXTEENTH_BEATS;
        assert!(
            (ev.time_in_beats - want).abs() < BEAT_TOLERANCE,
            "F6.3 global `swing: 0.0` on `.arp(...)` step {idx}: expected straight {want:.6}, got {:.6}",
            ev.time_in_beats
        );
    }
    let arp_pcm = render_mono_pcm(arp_zero_global, 0.6);
    let arp_onsets =
        detect_rising_onsets(&arp_pcm, ONSET_ENVELOPE_THRESHOLD, ONSET_REFRACTORY_SAMPLES);
    assert!(
        arp_onsets.len() >= 4,
        "Expected 4 straight PCM onsets for `.arp(...)` with `swing: 0.0`, got {arp_onsets:?}"
    );
    for idx in 0..4 {
        assert_onset_spacing_from_downbeat(
            &arp_onsets,
            idx,
            (idx as f64) * SIXTEENTH_BEATS,
            "F6.3 arp global swing: 0.0 PCM",
        );
    }

    // Local `swing: 0.0` on `.arp(..., swing: 0.0)` with global `groove: #vintage_swing` (and no global `swing:`):
    let arp_zero_local_script = "\
bpm: 120
groove: #vintage_swing
mastering: #raw

arps = Sine(attack: 1ms, decay: 30ms, sustain: 0.0, release: 5ms, gain: 0.85)

mix {
    arps 0db
}

#a 1beat {
    arps.arp(Cm, 1/16, dur: 1beat, swing: 0.0)
}
";
    let arp_zero_local = compile_clean(arp_zero_local_script);
    let arp_local_evs = note_on_events_for(&arp_zero_local, "arps");
    assert_eq!(arp_local_evs.len(), 4);
    assert!(
        (arp_local_evs[1].time_in_beats - SIXTEENTH_BEATS).abs() < BEAT_TOLERANCE,
        "F6.3 local `swing: 0.0` on `.arp(...)` must cancel `#mpc60` swing to straight 0.25, got {:.6}",
        arp_local_evs[1].time_in_beats
    );

    // Verify canonical relative-walk melody, chord pattern, and `.arp(...)` schedulers honor
    // `swing: 0.15` override over `#mpc60`.
    let multi_script = "\
bpm: 120
root: C4
scale: #minor
groove: #vintage_swing
swing: 0.15
mastering: #raw

mel  = Saw()
chd  = Saw()
arps = Saw()

mix {
    mel  -6db
    chd  -6db
    arps -6db
}

#a 1bar {
    mel  [C4 +1 +1 +1] * 4
    chd  [Cm:1 Fm:1 Gm:1 Cm:1] * 4
    arps.arp(Cm, 1/16, dur: 1bar)
}
";
    let multi_graph = compile_clean(multi_script);
    for target in ["mel", "chd", "arps"] {
        let evs = chord_or_note_events_for(&multi_graph, target);
        assert!(evs.len() >= 2, "Expected >= 2 events on {target}");
        assert!(
            (evs[1].time_in_beats - expected_off_16th).abs() < BEAT_TOLERANCE,
            "F6.3 {target} step 1 must equal {expected_off_16th:.6}, got {:.6}",
            evs[1].time_in_beats
        );
    }

    // Canonical Euclidean (`[C5(4, 4)]` and `euclid(4, 4)`) under `groove: #vintage_swing` + `swing: 0.0`:
    let euclid_zero_script = "\
bpm: 120
groove: #vintage_swing
swing: 0.0
mastering: #raw

euc_inline = Sine(attack: 1ms, decay: 30ms, sustain: 0.0, release: 5ms, gain: 0.85)
euc_fn     = Drum(#kick, punch: 0.8, decay: 45ms, gain: 0.85)

mix {
    euc_inline 0db
    euc_fn     -40db
}

#a 1beat {
    euc_inline [C5(4, 4)]
    euc_fn [x(4, 4)]
}
";
    let euclid_zero = compile_clean(euclid_zero_script);
    for target in ["euc_inline", "euc_fn"] {
        let evs = note_on_events_for(&euclid_zero, target);
        assert_eq!(evs.len(), 4, "Expected 4 Euclidean hits on {target}");
        for (idx, ev) in evs.iter().enumerate() {
            let want = (idx as f64) * SIXTEENTH_BEATS;
            assert!(
                (ev.time_in_beats - want).abs() < BEAT_TOLERANCE,
                "F6.3 Euclidean {target} step {idx}: expected straight {want:.6}, got {:.6}",
                ev.time_in_beats
            );
        }
    }
    let euclid_pcm = render_mono_pcm(euclid_zero, 0.6);
    let euclid_onsets = detect_rising_onsets(
        &euclid_pcm,
        ONSET_ENVELOPE_THRESHOLD,
        ONSET_REFRACTORY_SAMPLES,
    );
    assert!(
        euclid_onsets.len() >= 4,
        "Expected 4 straight PCM onsets for Euclidean `swing: 0.0`, got {euclid_onsets:?}"
    );
    for idx in 0..4 {
        assert_onset_spacing_from_downbeat(
            &euclid_onsets,
            idx,
            (idx as f64) * SIXTEENTH_BEATS,
            "F6.3 Euclidean swing: 0.0 PCM",
        );
    }

    // Also verify `schedule_euclidean` (`EuclidParams`) directly with `groove: Some("mpc60")`
    // and `swing: Some(0.0)` overriding `#mpc60`'s `0.16` swing to straight 16ths in PCM!
    let mut direct_euclid_graph = compile_clean(
        "\
bpm: 120
mastering: #raw

euc_sched = Sine(attack: 1ms, decay: 30ms, sustain: 0.0, release: 5ms, gain: 0.85)

mix {
    euc_sched 0db
}

#a 1beat {
    euc_sched [_ _ _ _]
}
",
    );
    direct_euclid_graph.events.clear();
    let mut euclid_max_dur = 0.0;
    tonalang::evaluator::theory_melody::schedule_euclidean(
        "euc_sched",
        tonalang::evaluator::theory_melody::EuclidParams {
            hits: 4,
            steps: 4,
            rotation: 0,
            raw_step: 1.0 / 16.0,
            groove: Some("vintage_swing"),
            swing: Some(0.0),
            note: 72.0,
            velocity: 0.85,
            duration_beats: 1.0,
            loop_offset: 0.0,
            time_scale: 1.0,
        },
        &mut direct_euclid_graph.events,
        &mut euclid_max_dur,
    );
    let direct_euclid_evs = note_on_events_for(&direct_euclid_graph, "euc_sched");
    assert_eq!(direct_euclid_evs.len(), 4);
    for (idx, ev) in direct_euclid_evs.iter().enumerate() {
        let want = (idx as f64) * SIXTEENTH_BEATS;
        assert!(
            (ev.time_in_beats - want).abs() < BEAT_TOLERANCE,
            "F6.3 `schedule_euclidean` `swing: Some(0.0)` step {idx}: expected straight {want:.6}, got {:.6}",
            ev.time_in_beats
        );
    }
    let direct_euclid_pcm = render_mono_pcm(direct_euclid_graph, 0.6);
    let direct_euclid_onsets = detect_rising_onsets(
        &direct_euclid_pcm,
        ONSET_ENVELOPE_THRESHOLD,
        ONSET_REFRACTORY_SAMPLES,
    );
    assert!(
        direct_euclid_onsets.len() >= 4,
        "Expected 4 straight PCM onsets for `schedule_euclidean`, got {direct_euclid_onsets:?}"
    );
    for idx in 0..4 {
        assert_onset_spacing_from_downbeat(
            &direct_euclid_onsets,
            idx,
            (idx as f64) * SIXTEENTH_BEATS,
            "F6.3 schedule_euclidean swing: Some(0.0) PCM",
        );
    }

    // Verify `#funk` + `swing: 0.15` overrides `#funk`'s odd-step swing base while preserving
    // `#funk`'s even-step pocket micro-timing (`FUNK_TIMING[2] = +0.02` of a 16th at beat 0.50).
    let funk_script = "\
bpm: 120
groove: #funk
swing: 0.15
mastering: #raw

clav = Saw()

mix {
    clav 0db
}

#a 1beat {
    clav [C4 C4 C4 C4]
}
";
    let funk_graph = compile_clean(funk_script);
    let funk_evs = note_on_events_for(&funk_graph, "clav");
    assert_eq!(funk_evs.len(), 4);
    let expected_funk_step2 = 0.50 + 0.02 * SIXTEENTH_BEATS;
    assert!(
        (funk_evs[2].time_in_beats - expected_funk_step2).abs() < BEAT_TOLERANCE,
        "F6.3: #funk even-step micro-timing must remain {expected_funk_step2:.6}, got {:.6}",
        funk_evs[2].time_in_beats
    );
}

#[test]
fn test_f6_4_canonical_humanize_clamps_downbeats_at_song_and_section_boundaries_pcm() {
    let quarter_window_samples = (SIXTEENTH_BEATS * SAMPLES_PER_BEAT_AT_120).round() as usize;
    let sec2_start_sample = (2.0 * SAMPLES_PER_BEAT_AT_120).round() as usize;
    let max_onset_offset =
        MAX_MASTER_LOOKAHEAD_AND_RISE_SAMPLES + (0.04 * SAMPLES_PER_BEAT_AT_120).round() as usize;

    // 1a. Canonical SPEC §6 pattern transform on step scheduler:
    //     `lead ([C4 E4 G4 C5].humanize(timing: 15ms, vel: 0.08).rotate(rot)) * 2`
    //     across all 4 rotations so negative `"nudge"` locks are guaranteed to hit step 0
    //     at BOTH song start (0.0) and section #s2 start (2.0 beats).
    for rot in 0_usize..4_usize {
        let script = format!(
            "\
bpm: 120
root: C4
scale: #major
mastering: #raw

lead = Sine(attack: 1ms, decay: 80ms, sustain: 0.25, release: 15ms, gain: 0.85)

mix {{
    lead 0db
}}

#s1 2beats {{
    lead ([C4 E4 G4 C5].humanize(timing: 15ms, vel: 0.08).rotate({rot})) * 2
}}

#s2 2beats {{
    lead ([G4 E4 C4 G3].humanize(timing: 15ms, vel: 0.08).rotate({rot})) * 2
}}

song {{
    #s1
    #s2
}}
"
        );
        let graph = compile_clean(&script);
        let lead_events = note_on_events_for(&graph, "lead");
        assert_eq!(
            lead_events.len(),
            16,
            "rot {rot}: expected 16 lead events across #s1+#s2"
        );
        assert!(
            lead_events[0].time_in_beats >= 0.0,
            "F6.4 rot {rot}: lead #s1 downbeat had negative time_in_beats = {:.6}",
            lead_events[0].time_in_beats
        );
        assert!(
            lead_events[8].time_in_beats >= 2.0,
            "F6.4 rot {rot}: lead #s2 downbeat fell before section boundary 2.0: {:.6}",
            lead_events[8].time_in_beats
        );

        let pcm = render_mono_pcm(graph, 2.0);
        let s1_window = &pcm[..quarter_window_samples.min(pcm.len())];
        let s1_rms = rms_dbfs(s1_window);
        assert!(
            s1_rms > MIN_HUMANIZED_DOWNBEAT_RMS_DBFS,
            "F6.4 rot {rot}: song-start downbeat dropped! First 16th RMS = {s1_rms:.2} dBFS"
        );
        let s1_onsets = detect_rising_onsets(
            s1_window,
            ONSET_ENVELOPE_THRESHOLD,
            ONSET_REFRACTORY_SAMPLES,
        );
        assert!(
            !s1_onsets.is_empty() && s1_onsets[0] <= max_onset_offset,
            "F6.4 rot {rot}: expected song-start PCM onset <= {max_onset_offset}, got {s1_onsets:?}"
        );

        let s2_end = (sec2_start_sample + quarter_window_samples).min(pcm.len());
        let s2_window = &pcm[sec2_start_sample..s2_end];
        let s2_rms = rms_dbfs(s2_window);
        assert!(
            s2_rms > MIN_HUMANIZED_DOWNBEAT_RMS_DBFS,
            "F6.4 rot {rot}: section #s2 downbeat dropped! First 16th RMS = {s2_rms:.2} dBFS"
        );
    }

    // 1b. Relative-walk `.humanize(timing: 15ms, vel: 0.08)` (`melody_scheduler.rs` path):
    for rot in 0_usize..4_usize {
        let script = format!(
            "\
bpm: 120
root: C4
scale: #major
mastering: #raw

walk = Sine(attack: 1ms, decay: 80ms, sustain: 0.25, release: 15ms, gain: 0.85)

mix {{
    walk 0db
}}

#s1 2beats {{
    walk ([C4 +2 -1 F4].humanize(timing: 15ms, vel: 0.08).rotate({rot})) * 2
}}

#s2 2beats {{
    walk ([G4 -1 +2 C4].humanize(timing: 15ms, vel: 0.08).rotate({rot})) * 2
}}

song {{
    #s1
    #s2
}}
"
        );
        let graph = compile_clean(&script);
        let walk_events = note_on_events_for(&graph, "walk");
        assert_eq!(
            walk_events.len(),
            16,
            "rot {rot}: expected 16 walk events across #s1+#s2"
        );
        assert!(
            walk_events[0].time_in_beats >= 0.0,
            "F6.4 rot {rot}: walk #s1 downbeat had negative time_in_beats = {:.6}",
            walk_events[0].time_in_beats
        );
        assert!(
            walk_events[8].time_in_beats >= 2.0,
            "F6.4 rot {rot}: walk #s2 downbeat fell before section boundary 2.0: {:.6}",
            walk_events[8].time_in_beats
        );
    }

    // 2. Also verify direct unrotated `lead [C4 E4 G4 C5].humanize(timing: 15ms, vel: 0.08)` AND
    //    track-level `.humanize(timing: 15ms, vel: 0.08)` across 12 distinct track seeds at both
    //    song start (0.0) and section #s2 start (2.0).
    for idx in 1_u32..=12_u32 {
        let track = format!("lead_{idx}");
        let script = format!(
            "\
bpm: 120
seed: {idx}
mastering: #raw

{track} = Sine(attack: 1ms, decay: 80ms, sustain: 0.25, release: 15ms, gain: 0.85)
pat     = Sine(attack: 1ms, decay: 80ms, sustain: 0.25, release: 15ms, gain: 0.65)

mix {{
    {track} 0db
    pat     -40db
}}

#s1 2beats {{
    {track} [C4 E4 G4 C5]/8
    {track}.humanize(timing: 15ms, vel: 0.08)
    pat [C4 E4 G4 C5].humanize(timing: 15ms, vel: 0.08) * 2
}}

#s2 2beats {{
    {track} [G4 E4 C4 G3]/8
    {track}.humanize(timing: 15ms, vel: 0.08)
    pat [G4 E4 C4 G3].humanize(timing: 15ms, vel: 0.08) * 2
}}

song {{
    #s1
    #s2
}}
"
        );
        let graph = compile_clean(&script);
        let trk_evs = note_on_events_for(&graph, &track);
        let pat_evs = note_on_events_for(&graph, "pat");
        assert_eq!(trk_evs.len(), 8);
        assert_eq!(pat_evs.len(), 16);
        assert!(
            trk_evs[0].time_in_beats >= 0.0 && pat_evs[0].time_in_beats >= 0.0,
            "F6.4 track {track}: #s1 downbeat < 0.0 ({:.6}, {:.6})",
            trk_evs[0].time_in_beats,
            pat_evs[0].time_in_beats
        );
        assert!(
            trk_evs[4].time_in_beats >= 2.0 && pat_evs[8].time_in_beats >= 2.0,
            "F6.4 track {track}: #s2 downbeat < 2.0 ({:.6}, {:.6})",
            trk_evs[4].time_in_beats,
            pat_evs[8].time_in_beats
        );
    }
}

#[test]
fn test_f6_5_groove_templates_respect_eighth_and_quarter_step_size_rules() {
    // 1. On `/8` patterns (`step_dur = 0.50`), `#mpc66` (50% triplet shuffle) must delay off-8ths
    //    by `0.50 * (2/3) * 0.50 = 1/6` beat (matching `swing: 0.50`), NOT half-strength `1/12` beat.
    let eighth_groove_script = "\
bpm: 120
groove: #shuffle
mastering: #raw

hat = Sine(attack: 1ms, decay: 40ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    hat 0db
}

#a 1bar {
    hat [C5 C5 C5 C5  C5 C5 C5 C5]/8
}
";
    let eighth_swing_script = "\
bpm: 120
swing: 0.50
mastering: #raw

hat = Sine(attack: 1ms, decay: 40ms, sustain: 0.0, release: 8ms, gain: 0.85)

mix {
    hat 0db
}

#a 1bar {
    hat [C5 C5 C5 C5  C5 C5 C5 C5]/8
}
";
    let g_eighth = compile_clean(eighth_groove_script);
    let s_eighth = compile_clean(eighth_swing_script);
    let g_evs = note_on_events_for(&g_eighth, "hat");
    let s_evs = note_on_events_for(&s_eighth, "hat");
    assert_eq!(g_evs.len(), 8);
    assert_eq!(s_evs.len(), 8);

    let expected_off_eighth = EIGHTH_BEATS + 0.50 * SWING_TRIPLET_RATIO * EIGHTH_BEATS;
    assert!(
        (g_evs[1].time_in_beats - expected_off_eighth).abs() < BEAT_TOLERANCE,
        "F6.5: #mpc66 on `/8` must place off-8th at triplet {expected_off_eighth:.6}, got {:.6}",
        g_evs[1].time_in_beats
    );
    for idx in 0..8 {
        assert!(
            (g_evs[idx].time_in_beats - s_evs[idx].time_in_beats).abs() < BEAT_TOLERANCE,
            "F6.5 step {idx}: #mpc66 timing ({:.6}) must match swing: 0.50 ({:.6})",
            g_evs[idx].time_in_beats,
            s_evs[idx].time_in_beats
        );
    }
    let expected_eighth_vel_ratio = 1.08 / 1.04;
    let actual_eighth_vel_ratio = event_velocity(g_evs[0]) / event_velocity(g_evs[2]);
    assert!(
        (actual_eighth_vel_ratio - expected_eighth_vel_ratio).abs() < 1e-2,
        "F6.5: 1/8 groove velocity table must index by 16th slot (expected step0/step2 = {expected_eighth_vel_ratio:.4}, got {actual_eighth_vel_ratio:.4})"
    );

    let pcm_eighth = render_mono_pcm(g_eighth, 0.8);
    let onsets_eighth = detect_rising_onsets(
        &pcm_eighth,
        ONSET_ENVELOPE_THRESHOLD,
        ONSET_REFRACTORY_SAMPLES,
    );
    assert!(
        onsets_eighth.len() >= 2,
        "Expected >= 2 PCM onsets for `/8` #mpc66 render, got {onsets_eighth:?}"
    );
    assert_onset_spacing_from_downbeat(&onsets_eighth, 0, 0.00, "F6.5 1/8 onset");
    assert_onset_spacing_from_downbeat(
        &onsets_eighth,
        1,
        expected_off_eighth,
        "F6.5 1/8 triplet onset",
    );

    // 2. On `/4` patterns (`step_dur = 1.00 > 0.50`), groove timing shift must be 0.0 so all
    //    quarter notes sit strictly on the beat grid.
    let quarter_script = "\
bpm: 120
groove: #shuffle
mastering: #raw

kick = Sine(attack: 1ms, decay: 60ms, sustain: 0.0, release: 10ms, gain: 0.85)

mix {
    kick 0db
}

#a 1bar {
    kick [C3 C3 C3 C3]/4
}
";
    let g_quarter = compile_clean(quarter_script);
    let q_evs = note_on_events_for(&g_quarter, "kick");
    assert_eq!(q_evs.len(), 4);
    for (idx, ev) in q_evs.iter().enumerate() {
        let want_beat = (idx as f64) * QUARTER_BEATS;
        assert!(
            (ev.time_in_beats - want_beat).abs() < BEAT_TOLERANCE,
            "F6.5: #mpc66 on `/4` must keep beat {idx} on-grid at {want_beat:.6}, got {:.6}",
            ev.time_in_beats
        );
    }

    let pcm_quarter = render_mono_pcm(g_quarter, 2.0);
    let onsets_quarter = detect_rising_onsets(
        &pcm_quarter,
        ONSET_ENVELOPE_THRESHOLD,
        ONSET_REFRACTORY_SAMPLES,
    );
    assert_eq!(
        onsets_quarter.len(),
        4,
        "Expected 4 quarter-note PCM onsets"
    );
    for idx in 0..onsets_quarter.len() {
        assert_onset_spacing_from_downbeat(
            &onsets_quarter,
            idx,
            (idx as f64) * QUARTER_BEATS,
            "F6.5 1/4 grid onset",
        );
    }
}
