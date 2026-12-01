//! An instrument keeps its own filter settings unless the script changes them.
//!
//! Regressions covered:
//! - every `NoteOn` re-sent invented step-lock baselines (cutoff 2000 Hz, resonance 0.1) to any
//!   instrument whose script omitted them, darkening `Fm` and `PolySynth` voices per note;
//! - a step lock now restores the instrument's configured value on the next unlocked step;
//! - `cutoff:` on an instrument with its own filter inserted a second, static `LadderFilter`
//!   at the same cutoff, which clamped the instrument's filter envelope. Generators without a
//!   native filter (and the explicit `lpf:` argument) still get the auto ladder.

use tonalang::{compile, runtime::AudioRuntime, types::CompiledGraph};

const SAMPLE_RATE: f32 = 44_100.0;
/// One 4/4 bar at 60 bpm.
const RENDER_SECONDS: f32 = 4.0;
const C4_HZ: f32 = 261.625_56;
/// Partial used to judge brightness: the 10th harmonic of C4 (about 2.6 kHz).
const BRIGHTNESS_PARTIAL: f32 = 10.0;
/// Analysis window of the first (or only) note.
const FIRST_NOTE_WINDOW_SECONDS: (f32, f32) = (0.3, 1.3);
/// Analysis window of the second note of a two-note bar.
const SECOND_NOTE_WINDOW_SECONDS: (f32, f32) = (2.3, 3.3);
/// Two equal-level additive partials must stay within this many dB of each other.
const MAX_FLAT_PARTIAL_DEVIATION_DB: f32 = 3.0;
/// A sawtooth's 10th harmonic sits about 20 dB under the fundamental; an open filter must keep
/// it above this level (a static 500 Hz ladder pushes it below -70 dB).
const MIN_OPEN_SAW_PARTIAL_DB: f32 = -28.0;
/// A 300 Hz cutoff lock must push the saw's 10th harmonic below this level.
const MAX_LOCKED_SAW_PARTIAL_DB: f32 = -45.0;

const DRY_HEADER: &str = "mastering: #raw\nautomix: off\nbpm: 60\n";
/// One sustained C4 per bar.
const SINGLE_NOTE_SECTION: &str = "#probe 1bar {\n    inst [C4:2beats@0.9 _:2beats].gate(1.0)\n}\n";
/// Additive `Fm` probe: algorithm 6 makes every operator a carrier; op1 sits on the fundamental
/// and op2 on the 10th partial at the same level. No `cutoff:`/`res:` is given.
const FM_ADDITIVE_PROBE: &str = "Fm(algo: 6, feedback: 0.0, op1_ratio: 1.0, op1_level: 0.5, \
     op1_attack: 0.002, op1_decay: 4.0, op1_sustain: 0.0, op1_release: 2.0, op2_ratio: 10.0, \
     op2_level: 0.5, op2_attack: 0.002, op2_decay: 4.0, op2_sustain: 0.0, op2_release: 2.0, \
     op3_level: 0.0, op4_level: 0.0)";
/// Saw `PolySynth` whose own filter starts at 500 Hz and is opened four octaves by its envelope.
const ENVELOPE_OPENED_SAW: &str = "PolySynth(voices: 4, waveform: #saw, cutoff: 500hz, \
     filter_env_amount: 48semitones, filter_attack: 1ms, filter_decay: 10s, filter_sustain: 1.0, \
     attack: 2ms, decay: 10s, sustain: 1.0, release: 200ms)";
/// Bright saw `PolySynth` with an explicit, fully open cutoff.
const OPEN_SAW: &str = "PolySynth(voices: 4, waveform: #saw, cutoff: 18khz, attack: 2ms, \
     decay: 10s, sustain: 1.0, release: 50ms)";

fn compile_graph(script: &str) -> CompiledGraph {
    let result = compile(script);
    assert!(
        result.diagnostics.is_empty(),
        "probe script produced diagnostics:\n{script}\n{:?}",
        result.diagnostics
    );
    result
        .graph
        .unwrap_or_else(|| panic!("probe script produced no graph:\n{script}"))
}

fn render_left(script: &str) -> Vec<f32> {
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(compile_graph(script), false);
    runtime.render_offline(RENDER_SECONDS).0
}

fn single_note_script(instrument: &str) -> String {
    format!("{DRY_HEADER}inst = {instrument}\n{SINGLE_NOTE_SECTION}")
}

/// Goertzel magnitude of `freq` in `samples` under a Hann window.
fn hann_goertzel_magnitude(samples: &[f32], freq: f32) -> f32 {
    let len = samples.len() as f32;
    let coeff = 2.0 * (std::f32::consts::TAU * freq / SAMPLE_RATE).cos();
    let (mut s_prev, mut s_prev2) = (0.0f32, 0.0f32);
    for (index, &sample) in samples.iter().enumerate() {
        let hann = 0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / len).cos();
        let s = sample * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2)
        .max(0.0)
        .sqrt()
}

/// Level of C4's 10th partial relative to its fundamental (dB) inside `window` seconds.
fn brightness_db(signal: &[f32], window: (f32, f32)) -> f32 {
    let start = (window.0 * SAMPLE_RATE) as usize;
    let end = ((window.1 * SAMPLE_RATE) as usize).min(signal.len());
    let segment = &signal[start..end];
    let fundamental = hann_goertzel_magnitude(segment, C4_HZ);
    assert!(fundamental > 0.0, "the probe note must sound in {window:?}");
    20.0 * (hann_goertzel_magnitude(segment, C4_HZ * BRIGHTNESS_PARTIAL) / fundamental).log10()
}

fn has_auto_filter(graph: &CompiledGraph) -> bool {
    graph.nodes.contains_key("inst_filter")
}

#[test]
fn fm_without_filter_arguments_keeps_upper_partials() {
    let left = render_left(&single_note_script(FM_ADDITIVE_PROBE));
    let deviation = brightness_db(&left, FIRST_NOTE_WINDOW_SECONDS);
    assert!(
        deviation.abs() < MAX_FLAT_PARTIAL_DEVIATION_DB,
        "an Fm voice with no cutoff/resonance must keep its 10th partial level with the \
         fundamental, got {deviation:.1} dB"
    );
}

#[test]
fn instrument_cutoff_drives_its_own_filter_without_auto_ladder() {
    let script = single_note_script(ENVELOPE_OPENED_SAW);
    assert!(
        !has_auto_filter(&compile_graph(&script)),
        "a PolySynth `cutoff:` must configure its own filter, not insert a LadderFilter"
    );
    let brightness = brightness_db(&render_left(&script), FIRST_NOTE_WINDOW_SECONDS);
    assert!(
        brightness > MIN_OPEN_SAW_PARTIAL_DB,
        "the PolySynth filter envelope must open the saw, got {brightness:.1} dB at the 10th partial"
    );
}

#[test]
fn explicit_lpf_and_filterless_generators_keep_the_auto_ladder() {
    let explicit_lpf = single_note_script("PolySynth(waveform: #saw, lpf: 800hz)");
    assert!(
        has_auto_filter(&compile_graph(&explicit_lpf)),
        "`lpf:` explicitly asks for an auto LadderFilter"
    );
    let filterless = single_note_script("Additive(cutoff: 800hz)");
    assert!(
        has_auto_filter(&compile_graph(&filterless)),
        "an Additive has no filter of its own, so `cutoff:` must insert a LadderFilter"
    );
}

#[test]
fn step_lock_restores_the_configured_cutoff_on_the_next_step() {
    let script = format!(
        "{DRY_HEADER}inst = {OPEN_SAW}\n#probe 1bar {{\n    inst [C4:2beats(cutoff: 300hz) C4:2beats]\n}}\n"
    );
    let left = render_left(&script);
    let locked = brightness_db(&left, FIRST_NOTE_WINDOW_SECONDS);
    let restored = brightness_db(&left, SECOND_NOTE_WINDOW_SECONDS);
    assert!(
        locked < MAX_LOCKED_SAW_PARTIAL_DB,
        "the `cutoff: 300` step lock must darken its note, got {locked:.1} dB"
    );
    assert!(
        restored > MIN_OPEN_SAW_PARTIAL_DB,
        "the next unlocked step must restore the configured 18 kHz cutoff, got {restored:.1} dB"
    );
}
