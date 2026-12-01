//! `ML.70c` Round-8 Gate R regression tests covering `R8-F01` through `R8-F03`
//! plus `R8-P2-01` and `R8-P2-02`:
//! - `R8-F01`: Target-only `#section` ramps (`x.cutoff -> 1500hz over 1bar`) resolve omitted
//!   `from` values against the placed `song { }` timeline rather than file-declaration order,
//!   preventing unplayed-section pollution and jumping on multi-revisit arrangements while
//!   preserving sequential no-`song` continuity.
//! - `R8-F02`: `Parser::parse_sweep_tail` enforces a same-line boundary so over-less ramps do
//!   not swallow next-line `over [...]` track patterns and curve-less ramps do not consume
//!   next-line `#section` / `#smooth` headers.
//! - `R8-F03`: Multi-pad `Drum()` sub-pad `#section` assignments (`drums.cowbell.pitch = +6st`)
//!   and `#section` ramps (`drums.cowbell.pitch -8st -> +8st`, with and without `over`) target
//!   only the addressed pad without bleeding onto sibling pads (`drums.kick`).
//! - `R8-P2-01` & `R8-P2-02`: `GraphParameterSmoother`, hybrid `as_option_slice()` DSP callers
//!   (`Wavetable`, `KickSynth`, `SnareSynth`, `ClapSynth`, `Random`), and `DjStems` sanitize
//!   `NaN`/`±Inf` inputs, `Synth(pitch: +2st)` + `C4(pitch: +7st)` adds `base_pitch + val = +9st`
//!   (`440 Hz`), and runtime `Fm.algo = #additive` enables `op2..op4` drawbars.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        DataBatch, DataType, DataValue, GraphNode, ProcessContext,
        parameter::GraphParameterSmoother,
    },
    modules::ModuleRegistry,
};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const STEREO_CHANNELS: usize = 2;
const MONO_CHANNELS: usize = 1;
const RECOVERY_BLOCKS: usize = 64;
const LAST_RECOVERY_BLOCK: usize = RECOVERY_BLOCKS - 1;
const SMOOTHER_RECOVERY_STEPS: usize = 256;
const SMOOTHER_INIT_VAL: f32 = 0.5;
const SMOOTHER_TOLERANCE: f32 = 0.05;
const SINE_PHASE_STEP: f32 = 0.13;
const SINE_AMP: f32 = 0.45;
const SUBNORMAL_BITS: u32 = 1;
const POISON_CYCLE: usize = 4;
const MIDI_CHANNEL_ZERO: u8 = 0;
const MIDI_MIDDLE_C: u8 = 60;
const MIDI_TEST_VELOCITY: f32 = 0.85;
const MIDI_SAMPLE_ZERO: u32 = 0;

const ONE_BAR_SECS: f32 = 2.0;
const TWO_BAR_SECS: f32 = 4.0;
const FOUR_BAR_SECS: f32 = 8.0;
const HALF_SEC: f32 = 0.5;
const SHORT_NOTE_SECS: f32 = 0.38;
const FM_RENDER_SECS: f32 = 2.5;
const FM_CMP_WIN_SECS: f32 = 0.35;

const BEAT_EPSILON: f64 = 1.0e-6;
const TWO_BAR_BEATS: f64 = 8.0;
const BAR4_START_BEAT: f64 = 12.0;
const CUTOFF_LOW_HZ: f64 = 200.0;
const CUTOFF_HIGH_HZ: f64 = 8_000.0;
const GAIN_QUIET_DB: f64 = -24.0;

const EARLY_WIN_START_SECS: f32 = 0.03;
const EARLY_WIN_END_SECS: f32 = 0.25;
const LATE_WIN_START_SECS: f32 = 1.70;
const LATE_WIN_END_SECS: f32 = 1.92;
const BAR2_EARLY_START_SECS: f32 = 2.03;
const BAR2_EARLY_END_SECS: f32 = 2.25;
const BAR2_LATE_START_SECS: f32 = 3.70;
const BAR2_LATE_END_SECS: f32 = 3.92;
const BAR4_EARLY_START_SECS: f32 = 6.03;
const BAR4_EARLY_END_SECS: f32 = 6.25;
const BAR4_LATE_START_SECS: f32 = 7.70;
const BAR4_LATE_END_SECS: f32 = 7.92;

const COWBELL_WIN_START_SECS: f32 = 0.0;
const COWBELL_WIN_END_SECS: f32 = 0.35;
const COWBELL_HIT1_START_SECS: f32 = 0.13;
const COWBELL_HIT1_END_SECS: f32 = 0.35;
const COWBELL_HIT2_START_SECS: f32 = 1.13;
const COWBELL_HIT2_END_SECS: f32 = 1.35;
const KICK_ISOLATION_START_SECS: f32 = 1.52;
const KICK_ISOLATION_END_SECS: f32 = 1.85;

const EXACT_WAV_TOLERANCE: f32 = 1.0e-4;
const ZERO_BLEED_TOLERANCE: f32 = 1.0e-5;
const COMBINED_TAIL_TOLERANCE: f32 = 0.005;
const SYNTH_PARITY_TOLERANCE: f32 = 1.0e-3;
const FM_PARITY_TOLERANCE: f32 = 0.02;
const AUDIBLE_DIFF_MIN: f32 = 0.05;

const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;
const CENTROID_BIN_STEP_HZ: f64 = 12.5;
const CENTROID_MIN_BIN: usize = 2;
const CENTROID_MAX_BIN: usize = 640;
const CENTROID_MIN_RISE_HZ: f64 = 90.0;
const CENTROID_MIN_FALL_HZ: f64 = 50.0;
const COWBELL_MIN_SHIFT_HZ: f64 = 30.0;
const COWBELL_RAMP_RISE_HZ: f64 = 40.0;
const PEAK_SCAN_MIN_HZ: usize = 350;
const PEAK_SCAN_MAX_HZ: usize = 500;
const CONCERT_A4_HZ: f64 = 440.0;
const PEAK_FREQ_TOLERANCE_HZ: f64 = 3.0;
const NOTE_ANALYSIS_START_SECS: f32 = 0.03;
const NOTE_ANALYSIS_END_SECS: f32 = 0.32;

const EVENT_AUTOMATE: &str = "automate";
const EVENT_NOTE_ON: &str = "note_on";
const KEY_FROM: &str = "from";
const KEY_END_BEAT: &str = "end_beat";
const KEY_PARAMETER: &str = "parameter";
const EXPECTED_COWBELL_PITCH_PARAM: &str = "cowbell.pitch";

#[must_use]
fn compile_clean_and_render(script: &str, duration_secs: f32) -> (Vec<f32>, CompiledGraph) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "Expected 0 errors/warnings, got: {bad:?}\nScript:\n{script}"
    );
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, _right) = runtime.render_offline(duration_secs);
    (left, graph)
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn window_slice(samples: &[f32], start_secs: f32, end_secs: f32) -> &[f32] {
    let start_idx = ((start_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let end_idx = ((end_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    &samples[start_idx..end_idx]
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64) -> f64 {
    let n = signal.len().max(STEREO_CHANNELS) as f64;
    let sr = f64::from(TEST_SAMPLE_RATE);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in signal.iter().enumerate() {
        let w = HANN_HALF * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (idx as f64) / sr;
        re += f64::from(sample) * w * ang.cos();
        im -= f64::from(sample) * w * ang.sin();
    }
    (re.hypot(im) / (n * GOERTZEL_NORM_SCALE)).max(DENOM_FLOOR)
}

#[must_use]
fn dense_centroid_hz(signal: &[f32], start_secs: f32, end_secs: f32) -> f64 {
    let win = window_slice(signal, start_secs, end_secs);
    let mut num = 0.0_f64;
    let mut den = DENOM_FLOOR;
    for bin in CENTROID_MIN_BIN..=CENTROID_MAX_BIN {
        let hz = (bin as f64) * CENTROID_BIN_STEP_HZ;
        let mag = goertzel_mag(win, hz);
        let power = mag * mag;
        num += hz * power;
        den += power;
    }
    num / den
}

#[must_use]
fn fundamental_peak_hz(
    signal: &[f32],
    start_secs: f32,
    end_secs: f32,
    min_hz: usize,
    max_hz: usize,
) -> f64 {
    let win = window_slice(signal, start_secs, end_secs);
    let mut best_hz = min_hz as f64;
    let mut best_mag = 0.0_f64;
    for hz_int in min_hz..=max_hz {
        let hz = hz_int as f64;
        let mag = goertzel_mag(win, hz);
        if mag > best_mag {
            best_mag = mag;
            best_hz = hz;
        }
    }
    best_hz
}

#[must_use]
fn automate_from_at_beat(graph: &CompiledGraph, target: &str, beat: f64) -> Option<f64> {
    graph
        .events
        .iter()
        .find(|e| {
            e.event_type == EVENT_AUTOMATE
                && e.target_id == target
                && (e.time_in_beats - beat).abs() < BEAT_EPSILON
        })
        .and_then(|e| e.params.get(KEY_FROM))
        .and_then(serde_json::Value::as_f64)
}

#[test]
fn r8_f01_target_only_section_ramps_resolve_from_against_song_timeline() {
    let unplayed_s1 = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
        #s1 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff = 8000hz\n}\n\
        #s2 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff -> 1500hz over 1bar\n}\n\
        song {\n    #s2\n}\n";
    let clean_s2 = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
        #s2 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff -> 1500hz over 1bar\n}\n\
        song {\n    #s2\n}\n";
    let (pol_pcm, pol_g) = compile_clean_and_render(unplayed_s1, ONE_BAR_SECS);
    let (cln_pcm, cln_g) = compile_clean_and_render(clean_s2, ONE_BAR_SECS);
    assert_eq!(automate_from_at_beat(&pol_g, "x", 0.0), Some(CUTOFF_LOW_HZ));
    assert_eq!(automate_from_at_beat(&cln_g, "x", 0.0), Some(CUTOFF_LOW_HZ));
    let wav_diff = max_abs_diff(&pol_pcm, &cln_pcm);
    assert!(
        wav_diff < EXACT_WAV_TOLERANCE,
        "Unplayed #s1 polluted song {{ #s2 }} target-only ramp: maxDiff={wav_diff}"
    );
    let early_c = dense_centroid_hz(&pol_pcm, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let late_c = dense_centroid_hz(&pol_pcm, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        late_c > early_c + CENTROID_MIN_RISE_HZ,
        "Expected upward sweep centroid rise > {CENTROID_MIN_RISE_HZ}: early={early_c:.1} Hz, late={late_c:.1} Hz"
    );

    let revisit = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
        #s1 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff = 8000hz\n}\n\
        #s2 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff -> 1500hz over 1bar\n}\n\
        #s3 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff = 200hz\n}\n\
        song {\n    #s1\n    #s2\n    #s3\n    #s2\n}\n";
    let (rev_pcm, rev_g) = compile_clean_and_render(revisit, FOUR_BAR_SECS);
    assert_eq!(
        automate_from_at_beat(&rev_g, "x", BAR4_START_BEAT),
        Some(CUTOFF_LOW_HZ)
    );
    let b4_early = dense_centroid_hz(&rev_pcm, BAR4_EARLY_START_SECS, BAR4_EARLY_END_SECS);
    let b4_late = dense_centroid_hz(&rev_pcm, BAR4_LATE_START_SECS, BAR4_LATE_END_SECS);
    assert!(
        b4_late > b4_early + CENTROID_MIN_RISE_HZ,
        "Bar 4 revisit of #s2 failed to ramp UP from 200 Hz: {b4_early:.1} -> {b4_late:.1} Hz"
    );

    assert_sequential_and_db_target_only_ramps();
}

fn assert_sequential_and_db_target_only_ramps() {
    let seq = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
        #s1 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff = 8000hz\n}\n\
        #s2 1bar {\n    x [C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3]\n    x.cutoff -> 1500hz over 1bar\n}\n";
    let (seq_pcm, seq_g) = compile_clean_and_render(seq, TWO_BAR_SECS);
    assert_eq!(
        automate_from_at_beat(&seq_g, "x", TWO_BAR_BEATS * HANN_HALF),
        Some(CUTOFF_HIGH_HZ)
    );
    let s2_early = dense_centroid_hz(&seq_pcm, BAR2_EARLY_START_SECS, BAR2_EARLY_END_SECS);
    let s2_late = dense_centroid_hz(&seq_pcm, BAR2_LATE_START_SECS, BAR2_LATE_END_SECS);
    assert!(s2_early > s2_late + CENTROID_MIN_FALL_HZ);

    let db_song = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Saw(gain: -24db)\n\
        #s1 1bar {\n    x [C3:16]\n    x.gain = 0db\n}\n\
        #s2 1bar {\n    x [C3:16]\n    x.gain -> -6db over 1bar\n}\n\
        song {\n    #s2\n}\n";
    let (_db_pcm, db_g) = compile_clean_and_render(db_song, ONE_BAR_SECS);
    let db_from = automate_from_at_beat(&db_g, "x", 0.0).unwrap_or(0.0);
    assert!((db_from - GAIN_QUIET_DB).abs() < 1.0e-3);
}

#[test]
fn r8_f02_parse_sweep_tail_does_not_cross_newlines_into_next_statement_or_section() {
    let over_track_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
        over = Saw()\n\
        x = Saw()\n\
        #s1 2bars {\n\
            x [C3 _ E3 _]\n\
            x.gain -24db -> 0db\n\
            over [G3 _ B3 _]\n\
        }\n";
    let res_over = compile(over_track_src);
    assert!(
        res_over.diagnostics.is_empty(),
        "Expected 0 diagnostics on newline `over [...]` track, got: {:?}",
        res_over.diagnostics
    );
    let Some(g_over) = res_over.graph else {
        panic!("Expected graph for newline `over [...]` track");
    };
    let over_notes = g_over
        .events
        .iter()
        .filter(|e| e.target_id == "over" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert!(
        over_notes > 0,
        "Expected `note_on` events on `over`, got 0!"
    );
    let ramp_end = g_over
        .events
        .iter()
        .find(|e| e.target_id == "x" && e.event_type == EVENT_AUTOMATE)
        .and_then(|e| e.params.get(KEY_END_BEAT))
        .and_then(serde_json::Value::as_f64);
    assert_eq!(ramp_end, Some(TWO_BAR_BEATS));

    for sec_hdr in ["#s1", "#smooth"] {
        let sec_after_ramp = format!(
            "bpm: 120\nkick = Drum(#kick)\nbpm -> 140 over 4bars\n\n{sec_hdr} 4bars {{\n    kick [X _ _ _]\n}}\n"
        );
        let res = compile(&sec_after_ramp);
        assert!(
            res.diagnostics.is_empty(),
            "Expected 0 diagnostics when `{sec_hdr}` follows `bpm -> 140 over 4bars`, got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn r8_f03_multipad_drum_subpad_section_assignments_and_ramps_target_single_pad() {
    let subpad_p6 = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n    drums.cowbell [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n    drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n    drums.cowbell.pitch = +6st\n}\n";
    let subpad_m6 = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n    drums.cowbell [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n    drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n    drums.cowbell.pitch = -6st\n}\n";
    let (sp_l, _) = compile_clean_and_render(subpad_p6, ONE_BAR_SECS);
    let (sm_l, _) = compile_clean_and_render(subpad_m6, ONE_BAR_SECS);
    let cb_diff = max_abs_diff(
        window_slice(&sp_l, COWBELL_WIN_START_SECS, COWBELL_WIN_END_SECS),
        window_slice(&sm_l, COWBELL_WIN_START_SECS, COWBELL_WIN_END_SECS),
    );
    let cp = dense_centroid_hz(&sp_l, COWBELL_WIN_START_SECS, COWBELL_WIN_END_SECS);
    let cm = dense_centroid_hz(&sm_l, COWBELL_WIN_START_SECS, COWBELL_WIN_END_SECS);
    assert!(cb_diff > AUDIBLE_DIFF_MIN && cp > cm + COWBELL_MIN_SHIFT_HZ);
    let kick_assign_bleed = max_abs_diff(
        window_slice(&sp_l, KICK_ISOLATION_START_SECS, KICK_ISOLATION_END_SECS),
        window_slice(&sm_l, KICK_ISOLATION_START_SECS, KICK_ISOLATION_END_SECS),
    );
    assert!(
        kick_assign_bleed < ZERO_BLEED_TOLERANCE,
        "drums.cowbell.pitch = +/-6st bled onto drums.kick: {kick_assign_bleed}"
    );

    let kick_ref_src = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n    drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n}\n";
    let (kick_ref, _) = compile_clean_and_render(kick_ref_src, ONE_BAR_SECS);

    for ramp_stmt in [
        "drums.cowbell.pitch -8st -> +8st",
        "drums.cowbell.pitch -8st -> +8st over 1bar",
        "drums.cowbell.pitch -> +8st over 1bar",
    ] {
        let solo_kick_with_cb_ramp = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
             drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
             {ramp_stmt}\n}}\n"
        );
        let (solo_pcm, _) = compile_clean_and_render(&solo_kick_with_cb_ramp, ONE_BAR_SECS);
        let solo_bleed = max_abs_diff(&solo_pcm, &kick_ref);
        assert!(
            solo_bleed < ZERO_BLEED_TOLERANCE,
            "`{ramp_stmt}` bled onto solo drums.kick: {solo_bleed}"
        );

        let ramp_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
             drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
             drums.cowbell [_ X _ _  _ _ _ _  _ X _ _  _ _ _ _]\n\
             {ramp_stmt}\n}}\n"
        );
        let (srl, srg) = compile_clean_and_render(&ramp_src, ONE_BAR_SECS);
        let param = srg
            .events
            .iter()
            .find(|e| e.event_type == EVENT_AUTOMATE)
            .and_then(|e| e.params.get(KEY_PARAMETER))
            .and_then(serde_json::Value::as_str);
        assert_eq!(param, Some(EXPECTED_COWBELL_PITCH_PARAM));
        let cb1 = dense_centroid_hz(&srl, COWBELL_HIT1_START_SECS, COWBELL_HIT1_END_SECS);
        let cb2 = dense_centroid_hz(&srl, COWBELL_HIT2_START_SECS, COWBELL_HIT2_END_SECS);
        assert!(cb2 > cb1 + COWBELL_RAMP_RISE_HZ * HANN_HALF);
        let kick_bleed = max_abs_diff(
            window_slice(&srl, KICK_ISOLATION_START_SECS, KICK_ISOLATION_END_SECS),
            window_slice(
                &kick_ref,
                KICK_ISOLATION_START_SECS,
                KICK_ISOLATION_END_SECS,
            ),
        );
        assert!(
            kick_bleed < COMBINED_TAIL_TOLERANCE,
            "`{ramp_stmt}` bled onto drums.kick: {kick_bleed}"
        );
    }
}

#[test]
fn r8_p2_smoother_hybrid_nan_guards_and_synth_step_lock_baseline_pitch() {
    let mut gps = GraphParameterSmoother::new(SMOOTHER_INIT_VAL);
    gps.set_target(f32::NAN);
    assert!(gps.next_value().is_finite());
    gps.set_target(SMOOTHER_INIT_VAL);
    let mut settled = 0.0_f32;
    for _ in 0..SMOOTHER_RECOVERY_STEPS {
        settled = gps.next_value();
    }
    assert!(settled.is_finite() && (settled - SMOOTHER_INIT_VAL).abs() < SMOOTHER_TOLERANCE);

    for mod_name in [
        "Wavetable",
        "KickSynth",
        "SnareSynth",
        "ClapSynth",
        "Random",
        "DjStems",
    ] {
        assert_module_recovers_from_hybrid_nan(mod_name);
    }

    let synth_lock = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Synth(detune: 0.0, sub_level: 0.0, osc1_waveform: #sine, osc2_waveform: #sine, osc3_waveform: #sine, pitch: +2st)\n\
        x [C4(pitch: +7st) _ _ _]\n";
    let synth_ref = "bpm: 120\nmastering: #raw\nautomix: false\n\
        x = Synth(detune: 0.0, sub_level: 0.0, osc1_waveform: #sine, osc2_waveform: #sine, osc3_waveform: #sine, pitch: +9st)\n\
        x [C4 _ _ _]\n";
    let (sl_pcm, _) = compile_clean_and_render(synth_lock, SHORT_NOTE_SECS);
    let (sr_pcm, _) = compile_clean_and_render(synth_ref, SHORT_NOTE_SECS);
    let pk = fundamental_peak_hz(
        &sl_pcm,
        NOTE_ANALYSIS_START_SECS,
        NOTE_ANALYSIS_END_SECS,
        PEAK_SCAN_MIN_HZ,
        PEAK_SCAN_MAX_HZ,
    );
    assert!(
        (pk - CONCERT_A4_HZ).abs() <= PEAK_FREQ_TOLERANCE_HZ,
        "Expected Synth(pitch: +2st) + C4(pitch: +7st) = 440 Hz, got {pk:.1} Hz"
    );
    assert!(max_abs_diff(&sl_pcm, &sr_pcm) < SYNTH_PARITY_TOLERANCE);

    let fm_ctor = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: #additive, index: 3.0)\n#s1 1bar {\n    f [C3 _ _ _]\n}\n";
    let fm_sec = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: #cascade, index: 3.0)\n#s1 1bar {\n    f [C3 _ _ _]\n}\n#s2 1bar {\n    f [C3 _ _ _]\n    f.algo = #additive\n}\nsong {\n    #s1\n    #s2\n}\n";
    let (fca, _) = compile_clean_and_render(fm_ctor, HALF_SEC);
    let (fsa, _) = compile_clean_and_render(fm_sec, FM_RENDER_SECS);
    let fm_diff = max_abs_diff(
        window_slice(&fca, 0.0, FM_CMP_WIN_SECS),
        window_slice(&fsa, ONE_BAR_SECS, ONE_BAR_SECS + FM_CMP_WIN_SECS),
    );
    assert!(
        fm_diff < FM_PARITY_TOLERANCE,
        "Fm #additive drawbar diff={fm_diff}"
    );
}

fn assert_module_recovers_from_hybrid_nan(mod_name: &str) {
    set_allow_pool_expansion(true);
    let reg = ModuleRegistry::default();
    let Some(mut node) = reg.create_node(mod_name) else {
        panic!("Missing module {mod_name}");
    };
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;
    node.activate(f64::from(TEST_SAMPLE_RATE), BLOCK_FRAMES);
    node.reset();

    for p_name in reg.get_valid_parameters(mod_name) {
        node.set_parameter(&p_name, DataValue::Control(f32::NAN));
        if let Some(def) = reg.get_parameter_definition(mod_name, &p_name) {
            node.set_parameter(&p_name, DataValue::Control(def.default));
        }
    }

    let midi_on = [TimedMidiEvent {
        timing: MIDI_SAMPLE_ZERO,
        event: MidiEvent::NoteOn {
            channel: MIDI_CHANNEL_ZERO,
            note: MIDI_MIDDLE_C,
            velocity: MIDI_TEST_VELOCITY,
        },
    }];
    let mut poison = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    for (idx, slot) in poison.iter_mut().enumerate() {
        *slot = match idx % POISON_CYCLE {
            0 => f32::NAN,
            1 => f32::INFINITY,
            STEREO_CHANNELS => f32::NEG_INFINITY,
            _ => f32::from_bits(SUBNORMAL_BITS),
        };
    }
    let pb = build_module_batch(node.as_ref(), &poison, &midi_on, true, &mut pool);
    let pout = node.process_buffer(pb, BLOCK_FRAMES, &mut pool, &ctx);
    pool.return_data_batch(pout);

    let mut non_finite = 0_usize;
    for blk in 0..RECOVERY_BLOCKS {
        let mut clean = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for (idx, slot) in clean.iter_mut().enumerate() {
            *slot = (((blk * BLOCK_FRAMES + idx) as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
        }
        let cb = build_module_batch(
            node.as_ref(),
            &clean,
            if blk == 0 { &midi_on } else { &[] },
            false,
            &mut pool,
        );
        let mut cout = node.process_buffer(cb, BLOCK_FRAMES, &mut pool, &ctx);
        if blk == LAST_RECOVERY_BLOCK {
            for (idx, p) in node.definition().outputs.iter().enumerate() {
                if (p.data_types.contains(&DataType::Audio)
                    || p.data_types.contains(&DataType::Control))
                    && let Some(buf) = cout.take_audio(idx, &mut pool)
                {
                    non_finite += buf.as_raw().iter().filter(|x| !x.is_finite()).count();
                    pool.return_audio_buffer(buf);
                }
            }
        }
        pool.return_data_batch(cout);
    }
    assert_eq!(
        non_finite, 0,
        "{mod_name} emitted {non_finite} non-finite samples!"
    );
}

fn build_module_batch(
    node: &dyn GraphNode,
    samples: &[f32],
    midi_events: &[TimedMidiEvent],
    poison_hybrid: bool,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let mut batch = DataBatch::default();
    for port in &node.definition().inputs {
        let is_stream = port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control)
                || port.name == "in"
                || port.name.starts_with("in_")
                || port.name == "sidechain"
                || port.name == "carrier"
                || port.name == "modulator");
        if is_stream || (poison_hybrid && port.data_types.contains(&DataType::Audio)) {
            let ch = if is_stream {
                STEREO_CHANNELS
            } else {
                MONO_CHANNELS
            };
            let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, ch);
            for (idx, slot) in buf.as_raw_mut().iter_mut().enumerate() {
                *slot = samples[idx % samples.len()];
            }
            batch.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Midi) && !midi_events.is_empty() {
            let mut mb = pool.get_midi_buffer();
            mb.as_vec_mut().extend_from_slice(midi_events);
            batch.push(DataValue::Midi(mb));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}
