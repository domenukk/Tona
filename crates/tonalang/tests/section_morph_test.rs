//! Section morphing end to end: compile-time `morph:` on sections and live
//! `AudioRuntime::morph_to_section`, which must plan identical timelines.

use tonalang::{
    compile,
    evaluator::constants::EVENT_PLAY_CHORD,
    morph::{LiveMorphRequest, MorphCurve, splice_live_morph},
    runtime::{AudioRuntime, LIVE_BEATS_PER_BAR, LiveMorphOptions},
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{EVENT_NOTE_ON, PARAM_VELOCITY, SEVERITY_ERROR},
    },
};

const SAMPLE_RATE: f32 = 44_100.0;
const SONG_BPM: f64 = 120.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const RENDER_BLOCK_FRAMES: usize = 512;
const INTRO_BEATS: f64 = 32.0;
const MORPH_BARS: f64 = 2.0;
const MORPH_BEATS: f64 = MORPH_BARS * LIVE_BEATS_PER_BAR;
const PAD: &str = "pad";
const BELL: &str = "bell";
const BASS: &str = "bass";
const DROP: &str = "drop";
const INTRO: &str = "intro";
const BEAT_TOLERANCE: f64 = 1e-9;
const AUDIBLE_PEAK: f32 = 0.001;
/// Playhead beat (inside the intro's second bar) at which the live morph is requested.
const PLAYHEAD_BEFORE_MORPH: f64 = 5.0;

/// Two 32-beat (8-bar) sections: `pad` only in the intro, `bell` only in the drop, `bass` in both.
fn script(drop_args: &str) -> String {
    format!(
        r"
bpm: {SONG_BPM}
root: C2
scale: #minor
pad = PolySynth(waveform: #saw, cutoff: 900hz)
bell = PolySynth(waveform: #sine)
bass = Synth(waveform: #saw, cutoff: 600hz)
pad -> out
bell -> out
bass -> out
#intro 8bars {{
    pad [C4:2beats Eb4:2beats G4:2beats Bb4:2beats]
    bass [C2:1beat G2:1beat C2:1beat G2:1beat]
}}
#drop 8bars{drop_args} {{
    bell [C5:1beat Eb5:1beat G5:1beat Bb5:1beat]
    bass [F2:1beat C3:1beat F2:1beat C3:1beat]
}}
"
    )
}

/// Render blocks that take the playhead of `runtime` to at least `target_beat`.
fn blocks_until(runtime: &AudioRuntime, target_beat: f64) -> usize {
    let frames_per_beat = f64::from(SAMPLE_RATE) * SECONDS_PER_MINUTE / SONG_BPM;
    let remaining_frames = (target_beat - runtime.current_beat).max(0.0) * frames_per_beat;
    (remaining_frames / RENDER_BLOCK_FRAMES as f64).ceil() as usize
}

fn compile_graph(source: &str) -> CompiledGraph {
    let result = compile(source);
    assert!(
        result
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "script must compile: {:?}",
        result.diagnostics
    );
    result.graph.expect("compiled graph")
}

fn onsets<'a>(graph: &'a CompiledGraph, target: &str) -> Vec<&'a ScheduledEvent> {
    graph
        .events
        .iter()
        .filter(|ev| {
            ev.target_id == target
                && (ev.event_type == EVENT_NOTE_ON || ev.event_type == EVENT_PLAY_CHORD)
        })
        .collect()
}

fn velocity(event: &ScheduledEvent) -> f64 {
    event
        .params
        .get(PARAM_VELOCITY)
        .and_then(serde_json::Value::as_f64)
        .expect("note velocity")
}

/// Order-independent fingerprint of a timeline, with numbers rounded to the beat tolerance.
fn fingerprint(events: &[ScheduledEvent]) -> Vec<String> {
    let rounded = |value: &serde_json::Value| match value.as_f64() {
        Some(number) if value.is_f64() => format!("{number:.9}"),
        _ => value.to_string(),
    };
    let mut keys: Vec<String> = events
        .iter()
        .map(|ev| {
            let mut params: Vec<String> = ev
                .params
                .iter()
                .map(|(k, v)| format!("{k}={}", rounded(v)))
                .collect();
            params.sort_unstable();
            format!(
                "{:.9}|{}|{}|{}",
                ev.time_in_beats,
                ev.target_id,
                ev.event_type,
                params.join(",")
            )
        })
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn compiled_morph_overlaps_and_cross_fades_the_sections() {
    let plain = compile_graph(&script(""));
    let morphed = compile_graph(&script(", morph: 2bars, morph_curve: #linear"));
    let window_start = INTRO_BEATS - MORPH_BEATS;

    assert_eq!(morphed.sections.get(DROP), Some(&(window_start, 32.0)));
    assert_eq!(morphed.sections.get(INTRO), Some(&(0.0, INTRO_BEATS)));

    // The outgoing pad fades inside the window and is gone after it.
    let plain_pad = onsets(&plain, PAD);
    for ev in onsets(&morphed, PAD) {
        assert!(ev.time_in_beats < INTRO_BEATS);
        let original = plain_pad
            .iter()
            .find(|p| (p.time_in_beats - ev.time_in_beats).abs() < BEAT_TOLERANCE)
            .expect("pad note comes from the intro");
        if ev.time_in_beats > window_start + BEAT_TOLERANCE {
            assert!(
                velocity(ev) < velocity(original),
                "pad fades out in the window"
            );
        }
    }
    // The incoming bell fades in inside the window and plays at full level after it.
    let bell = onsets(&morphed, BELL);
    assert!(
        bell.iter().any(|ev| ev.time_in_beats < INTRO_BEATS),
        "bell enters early"
    );
    let full = velocity(onsets(&plain, BELL)[0]);
    for ev in &bell {
        if ev.time_in_beats < INTRO_BEATS {
            assert!(velocity(ev) < full);
        } else {
            assert!((velocity(ev) - full).abs() < BEAT_TOLERANCE);
        }
    }
    // The shared bass hands over once: never two onsets on one beat.
    let mut bass_beats: Vec<f64> = onsets(&morphed, BASS)
        .iter()
        .map(|ev| ev.time_in_beats)
        .collect();
    let count = bass_beats.len();
    bass_beats.dedup_by(|a, b| (*a - *b).abs() < BEAT_TOLERANCE);
    assert_eq!(bass_beats.len(), count, "no doubled bass onsets");
}

#[test]
fn morph_errors_fail_loudly() {
    let first_section = r"
bpm: 120
pad = PolySynth(waveform: #saw)
pad -> out
#intro 4bars, morph: 1bar { pad [Cm7:4bars] }
";
    assert!(
        compile(first_section)
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("preceding section"))
    );

    let bad_curve = compile(&script(", morph: 2bars, morph_curve: #wobble"));
    assert!(
        bad_curve
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("wobble"))
    );

    let too_long = compile(&script(", morph: 16bars"));
    assert!(
        too_long
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("longer than"))
    );
}

#[test]
fn live_morph_plans_the_same_timeline_as_a_compiled_morph() {
    let plain = compile_graph(&script(""));
    let compiled = compile_graph(&script(", morph: 2bars"));
    let live = splice_live_morph(
        &plain,
        &LiveMorphRequest {
            target_section: DROP,
            start_beat: INTRO_BEATS - MORPH_BEATS,
            length_beats: MORPH_BEATS,
            curve: MorphCurve::default(),
            bar_beats: LIVE_BEATS_PER_BAR,
        },
    )
    .expect("live morph");

    assert_eq!(fingerprint(&live.events), fingerprint(&compiled.events));
    assert_eq!(live.sections, compiled.sections);
}

#[test]
fn runtime_morph_keeps_playing_into_the_target_section() {
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(compile_graph(&script("")), false);
    runtime.play();
    for _ in 0..blocks_until(&runtime, PLAYHEAD_BEFORE_MORPH) {
        runtime.render_live_block(RENDER_BLOCK_FRAMES);
    }
    let span = runtime
        .morph_to_section(
            "#drop",
            LiveMorphOptions {
                morph_bars: MORPH_BARS,
                curve: MorphCurve::SCurve,
                quantize_beats: LIVE_BEATS_PER_BAR,
            },
        )
        .expect("morph");
    assert!(
        (span.start_beat - 8.0).abs() < BEAT_TOLERANCE,
        "starts on the next bar"
    );
    assert!((span.end_beat - 16.0).abs() < BEAT_TOLERANCE);

    let graph = runtime.current_graph.as_ref().expect("graph");
    assert_eq!(graph.sections.get(DROP), Some(&(8.0, 32.0)));
    assert!(
        onsets(graph, PAD)
            .iter()
            .all(|ev| ev.time_in_beats < span.end_beat)
    );

    let upcoming = &runtime.sorted_events;
    assert!(
        upcoming
            .windows(2)
            .all(|w| w[0].time_in_beats <= w[1].time_in_beats)
    );
    let mut bass: Vec<f64> = upcoming
        .iter()
        .filter(|ev| ev.target_id == BASS && ev.event_type == EVENT_NOTE_ON)
        .map(|ev| ev.time_in_beats)
        .collect();
    let count = bass.len();
    bass.dedup_by(|a, b| (*a - *b).abs() < BEAT_TOLERANCE);
    assert_eq!(bass.len(), count, "no doubled bass onsets after the splice");

    let mut peak = 0.0_f32;
    for _ in 0..blocks_until(&runtime, span.end_beat + LIVE_BEATS_PER_BAR) {
        let (left, right) = runtime.render_live_block(RENDER_BLOCK_FRAMES);
        if runtime.current_beat > span.end_beat {
            peak = left.iter().chain(&right).fold(peak, |m, s| m.max(s.abs()));
        }
    }
    assert!(
        peak > AUDIBLE_PEAK,
        "target section is audible after the morph"
    );
}

/// Drop at 140 BPM in a 120 BPM song: the morph glides the tempo on one shared beat grid.
const FAST_DROP_ARGS: &str = ", local_bars: 8, bpm: 140, morph: 2bars";
const FAST_DROP_TIME_SCALE: f64 = 140.0 / 120.0;

fn fast_drop_script() -> String {
    script(FAST_DROP_ARGS)
}

fn onset_beats(graph: &CompiledGraph, target: &str) -> Vec<f64> {
    onsets(graph, target)
        .iter()
        .map(|ev| ev.time_in_beats)
        .collect()
}

#[test]
fn tempo_morph_lays_both_sections_on_one_gliding_grid() {
    let morphed = compile_graph(&fast_drop_script());
    let window_start = INTRO_BEATS - MORPH_BEATS;
    let &(drop_start, _) = morphed.sections.get(DROP).expect("drop section");
    let &(_, window_end) = morphed.sections.get(INTRO).expect("intro section");
    assert!((drop_start - window_start).abs() < BEAT_TOLERANCE);
    // The tempo rises through the window, so it is shorter than at the slow tempo and longer
    // than at the fast one.
    assert!(window_end - window_start < MORPH_BEATS);
    assert!(window_end - window_start > MORPH_BEATS / FAST_DROP_TIME_SCALE);

    // The shared bass is played by the intro before the hand-over and by the drop after it, so
    // its onsets trace the gliding grid; the intro-only pad and the drop-only bell sit on it.
    let grid = onset_beats(&morphed, BASS);
    let inside = |beat: &&f64| {
        **beat > window_start + BEAT_TOLERANCE && **beat < window_end - BEAT_TOLERANCE
    };
    for target in [PAD, BELL] {
        let in_window: Vec<f64> = onset_beats(&morphed, target)
            .iter()
            .filter(inside)
            .copied()
            .collect();
        assert!(!in_window.is_empty(), "{target} plays inside the window");
        for beat in in_window {
            assert!(
                grid.iter().any(|g| (g - beat).abs() < BEAT_TOLERANCE),
                "{target} onset at {beat} lands on the shared grid"
            );
        }
    }
    // The grid's beats get closer together while the tempo glides up, then stay at 140 BPM.
    let gaps: Vec<f64> = grid.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        gaps.windows(2).all(|g| g[1] <= g[0] + BEAT_TOLERANCE),
        "tempo only rises"
    );
    let steady_gap = 1.0 / FAST_DROP_TIME_SCALE;
    assert!(
        (gaps[0] - 1.0).abs() < BEAT_TOLERANCE,
        "intro plays at the song tempo"
    );
    assert!((gaps.last().expect("bass gaps") - steady_gap).abs() < BEAT_TOLERANCE);
    assert!(
        gaps.iter()
            .any(|gap| *gap < 1.0 - BEAT_TOLERANCE && *gap > steady_gap + BEAT_TOLERANCE)
    );
}

#[test]
fn live_tempo_morph_plans_the_same_timeline_as_a_compiled_one() {
    let plain = compile_graph(&fast_drop_script().replace(", morph: 2bars", ""));
    let compiled = compile_graph(&fast_drop_script());
    let live = splice_live_morph(
        &plain,
        &LiveMorphRequest {
            target_section: DROP,
            start_beat: INTRO_BEATS - MORPH_BEATS,
            length_beats: MORPH_BEATS,
            curve: MorphCurve::default(),
            bar_beats: LIVE_BEATS_PER_BAR,
        },
    )
    .expect("live morph");

    assert_eq!(fingerprint(&live.events), fingerprint(&compiled.events));
    let mut live_sections: Vec<_> = live.sections.iter().collect();
    let mut compiled_sections: Vec<_> = compiled.sections.iter().collect();
    live_sections.sort_by(|a, b| a.0.cmp(b.0));
    compiled_sections.sort_by(|a, b| a.0.cmp(b.0));
    for ((live_name, live_span), (name, span)) in live_sections.iter().zip(&compiled_sections) {
        assert_eq!(live_name, name);
        assert!(
            (live_span.0 - span.0).abs() < BEAT_TOLERANCE,
            "{name} start"
        );
        assert!(
            (live_span.1 - span.1).abs() < BEAT_TOLERANCE,
            "{name} length"
        );
    }
    assert_eq!(live_sections.len(), compiled_sections.len());
}
