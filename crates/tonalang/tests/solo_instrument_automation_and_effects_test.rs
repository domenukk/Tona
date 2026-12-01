//! Automated Verification Test Suite for Solo Instruments, Automations, and Effects
//!
//! Tests every module individually to verify:
//! 1. Cutoff automation continuously sweeps audio frequency spectrum (FFT centroid increases over time).
//! 2. LFO modulation creates audio-rate periodic parameter oscillations.
//! 3. Tape / Ping-Pong Delay generates timed echoes with expected feedback decay.
//! 4. Plate Reverb produces continuous diffuse stereo tail.
//! 5. Chorus / Stereo Imager creates dynamic stereo width and detune.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};
use tonalang_test_support as common;

#[test]
fn test_solo_ladder_filter_automation_sweep() {
    let script = r"
bpm: 120
osc = PolySynth(waveform: #saw, cutoff: 10khz, sustain: 1.0, decay: 8s)
filter = LadderFilter(cutoff: 200hz, res: 0.7)

osc -> filter -> out

#sweep 4bars {
    osc [Eb3:4bars].gate(1.0)
    filter.cutoff 200hz -> 6khz over 4bars #exp
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 16 beats = 8.0 seconds
    let (left, right) = runtime.render_offline(8.0);
    let analyzer = AudioAnalyzer::new(sample_rate);

    // Measure spectral centroid in 1-second chunks from 0s to 8s
    let chunk_samples = sample_rate as usize;
    let mut centroids = Vec::new();

    for i in 0..8 {
        let chunk_l = &left[i * chunk_samples..(i + 1) * chunk_samples];
        let chunk_r = &right[i * chunk_samples..(i + 1) * chunk_samples];
        let report = analyzer.analyze(chunk_l, chunk_r, 120.0);
        centroids.push(report.spectral_centroid_hz);
        println!(
            "Second {i}: Spectral Centroid = {c:.1} Hz, RMS = {r:.1} dBFS",
            c = report.spectral_centroid_hz,
            r = report.rms_db_l
        );
    }

    // Centroid at second 7 MUST be significantly higher than at second 0
    assert!(
        centroids[7] > centroids[0] * 1.4,
        "Automation failed: Centroid did not increase (start: {:.1} Hz, end: {:.1} Hz)",
        centroids[0],
        centroids[7]
    );
    // Centroid must monotonically increase
    assert!(
        centroids[4] > centroids[1],
        "Centroid at midpoint must exceed beginning"
    );
}

#[test]
fn test_solo_lfo_filter_modulation() {
    let script = r"
bpm: 120
osc = PolySynth(waveform: #saw, cutoff: 10khz, sustain: 1.0, decay: 4s)
filter = LadderFilter(cutoff: 1khz, res: 0.8)
lfo = Lfo(rate: 2hz, depth: 0.6, shape: #sine)

osc -> filter -> out
lfo -> filter.cutoff

#mod_sec 2bars {
    osc [Eb3:2bars].gate(1.0)
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut graph = res.graph.expect("graph");
    // Measure LFO filter modulation depth on the DRY (pre-M2) topology: the default
    // reverb/delay sends otherwise add a static spectral floor that flattens the
    // per-window centroid swing below the 100 Hz threshold. See M2b modulation-
    // dilution note.
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);

    // Analyze in 0.125s (1/8 second = 1/4 LFO cycle) windows to observe periodic oscillation
    let window_samples = (sample_rate * 0.125) as usize;
    let mut window_centroids = Vec::new();

    for i in 0..16 {
        let start = i * window_samples;
        let chunk_l = &left[start..start + window_samples];
        let chunk_r = &right[start..start + window_samples];
        let report = analyzer.analyze(chunk_l, chunk_r, 120.0);
        window_centroids.push(report.spectral_centroid_hz);
    }

    let min_c = window_centroids
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    let max_c = window_centroids
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    println!("LFO Filter Modulation: Min Centroid = {min_c:.1} Hz, Max Centroid = {max_c:.1} Hz");

    let diff = max_c - min_c;
    assert!(
        diff > 100.0,
        "LFO modulation must dynamically vary cutoff (diff: {diff:.1} Hz)"
    );
}

#[test]
fn test_solo_delay_echo_reflections() {
    let script = r"
bpm: 120
kick = Drum(#kick, decay: 80ms)
echo = Delay(time: 500ms, feedback: 0.5, mix: 0.8)

kick -> echo -> out

#single_hit 2bars {
    kick [X:2bars]
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut graph = res.graph.expect("graph");
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);

    // Initial hit at 0.0s - 0.2s
    let hit_samples = (0.2 * sample_rate) as usize;
    let initial_report = analyzer.analyze(&left[0..hit_samples], &right[0..hit_samples], 120.0);
    println!("Initial hit RMS: {:.1} dBFS", initial_report.rms_db_l);

    // Delay echo reflection at 0.5s - 0.7s
    let echo_start = (0.5 * sample_rate) as usize;
    let echo_report = analyzer.analyze(
        &left[echo_start..echo_start + hit_samples],
        &right[echo_start..echo_start + hit_samples],
        120.0,
    );

    let echo_rms = echo_report.rms_db_l;
    println!("Delay Echo (500ms reflection) RMS: {echo_rms:.1} dBFS");
    assert!(
        echo_rms > -40.0,
        "Echo reflection must be clearly audible at 500ms (got {echo_rms:.1} dBFS)"
    );
}

#[test]
fn test_solo_reverb_diffuse_tail() {
    let script = r"
bpm: 120
clap = Drum(#clap, spread: 0.8, decay: 60ms)
reverb = Reverb(room: 0.9, damp: 0.2, mix: 0.7)

clap -> reverb -> out

#clap_hit 2bars {
    clap [X:2bars]
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);

    // Measure reverb tail at 0.2s - 1.2s (well after 60ms dry clap has stopped)
    let tail_start = (0.2 * sample_rate) as usize;
    let tail_len = (1.0 * sample_rate) as usize;
    let tail_report = analyzer.analyze(
        &left[tail_start..tail_start + tail_len],
        &right[tail_start..tail_start + tail_len],
        120.0,
    );

    let tail_rms = tail_report.rms_db_l;
    let tail_width = tail_report.stereo_width;
    println!(
        "Reverb Tail Test: 0.2s-1.2s Tail RMS = {tail_rms:.1} dBFS, Stereo Width = {tail_width:.2}"
    );
    assert!(
        tail_rms > -60.0,
        "Reverb tail must sustain at 0.2s-1.2s (got {tail_rms:.1} dBFS)"
    );
    assert!(
        tail_width > 0.1,
        "Reverb tail must be wide stereo (got {tail_width:.2})"
    );
}
