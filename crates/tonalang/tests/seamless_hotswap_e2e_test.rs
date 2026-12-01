//! End-to-end integration test verifying continuous live-coding hot-reloading,
//! sample-continuous transitions without clicks/pops, and transport persistence.

use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_continuous_live_hotswap_no_clicks_e2e() {
    let script_a = r"
        bpm: 125
        kick = Drum(#kick)
        kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _] * 4
        kick -> out
    ";

    let script_b = r"
        bpm: 125
        acid = PolySynth(waveform: #saw, cutoff: 1.2khz, res: 0.7)
        acid [C2 C3 Eb2 G2] * 4
        acid -> out
    ";

    let script_c = r"
        bpm: 125
        pad = PolySynth(waveform: #triangle, cutoff: 800hz, attack: 100ms, release: 500ms)
        pad [<C3 Eb3 G3 Bb3>:1bar]
        pad -> out
    ";

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    let block_size = 64; // Low-latency audio block size

    // Compile scripts
    let graph_a = compile(script_a).graph.expect("Graph A");
    let graph_b = compile(script_b).graph.expect("Graph B");
    let graph_c = compile(script_c).graph.expect("Graph C");

    let mut stream_left = Vec::new();
    let mut stream_right = Vec::new();

    // 1. Play Script A for 20 blocks (~29ms)
    runtime.load_graph(graph_a, false);
    for _ in 0..20 {
        let (l, r) = runtime.render_offline(block_size as f32 / sample_rate);
        stream_left.extend_from_slice(&l);
        stream_right.extend_from_slice(&r);
    }

    let swap_point_1 = stream_left.len();

    // 2. Hot-swap to Script B (preserve_transport = true)
    runtime.load_graph(graph_b, true);
    for _ in 0..20 {
        let (l, r) = runtime.render_offline(block_size as f32 / sample_rate);
        stream_left.extend_from_slice(&l);
        stream_right.extend_from_slice(&r);
    }

    let swap_point_2 = stream_left.len();

    // 3. Hot-swap to Script C (preserve_transport = true)
    runtime.load_graph(graph_c, true);
    for _ in 0..20 {
        let (l, r) = runtime.render_offline(block_size as f32 / sample_rate);
        stream_left.extend_from_slice(&l);
        stream_right.extend_from_slice(&r);
    }

    // Verify continuous stream properties
    assert_eq!(stream_left.len(), 60 * block_size);
    assert_eq!(stream_right.len(), 60 * block_size);

    // Verify zero NaNs or Infs throughout entire stream
    assert!(stream_left.iter().all(|s| s.is_finite()));
    assert!(stream_right.iter().all(|s| s.is_finite()));

    // Verify click-free transition at swap point 1
    if swap_point_1 > 0 && swap_point_1 < stream_left.len() {
        let delta_l = (stream_left[swap_point_1] - stream_left[swap_point_1 - 1]).abs();
        let delta_r = (stream_right[swap_point_1] - stream_right[swap_point_1 - 1]).abs();
        assert!(
            delta_l < 0.35,
            "Click detected at swap point 1 (Left channel delta: {delta_l})"
        );
        assert!(
            delta_r < 0.35,
            "Click detected at swap point 1 (Right channel delta: {delta_r})"
        );
    }

    // Verify click-free transition at swap point 2
    if swap_point_2 > 0 && swap_point_2 < stream_left.len() {
        let delta_l = (stream_left[swap_point_2] - stream_left[swap_point_2 - 1]).abs();
        let delta_r = (stream_right[swap_point_2] - stream_right[swap_point_2 - 1]).abs();
        assert!(
            delta_l < 0.35,
            "Click detected at swap point 2 (Left channel delta: {delta_l})"
        );
        assert!(
            delta_r < 0.35,
            "Click detected at swap point 2 (Right channel delta: {delta_r})"
        );
    }

    // Verify overall stream produced actual audible signal
    let peak = stream_left
        .iter()
        .chain(stream_right.iter())
        .fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        peak > 0.01,
        "Continuous live stream was silent, peak={peak}"
    );
}
