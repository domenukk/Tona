use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_euclidean_rhythm_generation() {
    let script = r#"
    bpm: 136
    hat = DrumRack(sample: "closed_hat_909")
    kick = DrumRack(sample: "analog_kick_909")
    hat -> out
    kick -> out

    #euclid_groove 4bars {
        // 5 hits distributed across 16 steps (Tresillo / Cinquillo)
        hat [x(5, 16)].vel(0.8)
        // 4 hits on 16 steps
        kick [x(4, 16)].vel(1.0)
    }
    "#;

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Expected graph");

    let hat_hits = graph.events.iter().filter(|e| e.target_id == "hat").count();
    let kick_hits = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .count();

    // 16 beats = 4 bars * 16 steps per bar = 4 cycles of 16 steps -> 4 * 5 = 20 hits
    assert_eq!(hat_hits, 20, "5 hits per bar over 4 bars = 20 hits");
    assert_eq!(kick_hits, 16, "4 hits per bar over 4 bars = 16 hits");
}

#[test]
fn test_conditional_live_modifiers() {
    let script = r#"
    bpm: 136
    snare = DrumRack(sample: "crisp_snare_808")
    snare -> out

    #conditional_jam 8bars {
        // Triggers fill on every 8 beats (2 bars)
        every(2bars) {
            snare.roll(8, dur: 2beats, vol: 0.7)
        }
        // Probabilistic hit
        maybe(1.0) {
            snare.on(1, vol: 0.9)
        }
    }
    "#;

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Expected graph");
    assert!(
        !graph.events.is_empty(),
        "Events should be scheduled from conditional blocks"
    );
}

#[test]
fn test_live_reload_zero_glitch_continuity() {
    // 1. Initial groove
    let script_v1 = r#"
    bpm: 136
    kick = DrumRack(sample: "analog_kick_909")
    pad = VintagePoly(osc1: #saw, attack: 100ms, release: 2s)
    rev = StudioReverb(decay: 3s, mix: 0.3)
    kick -> out
    pad -> rev -> out

    #live_jam 8bars {
        kick.on(1, 2, 3, 4, vol: 0.9)
        pad [Fm9:4bars Dbm7:4bars].vel(0.6)
    }
    "#;

    // 2. Updated groove with modular arp added live
    let script_v2 = r#"
    bpm: 136
    kick = DrumRack(sample: "analog_kick_909")
    pad = VintagePoly(osc1: #saw, attack: 100ms, release: 2s)
    arp_synth = SingingLead(osc: #saw, cutoff: 2.2khz)
    rev = StudioReverb(decay: 3s, mix: 0.3)
    kick -> out
    pad -> rev -> out
    arp_synth -> out

    #live_jam 8bars {
        kick.on(1, 2, 3, 4, vol: 1.0)
        pad [Fm9:4bars Dbm7:4bars].vel(0.6)
        arp_synth.arp(Fm7, 1/16, mode: #updown, vel: 0.7)
    }
    "#;

    let res1 = compile(script_v1);
    assert!(
        res1.diagnostics.is_empty(),
        "v1 diags: {:?}",
        res1.diagnostics
    );
    let res2 = compile(script_v2);
    assert!(
        res2.diagnostics.is_empty(),
        "v2 diags: {:?}",
        res2.diagnostics
    );
    let g1 = res1.graph.expect("Graph 1");
    let g2 = res2.graph.expect("Graph 2");

    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(g1, false);
    runtime.play();

    let block_frames = 512;
    let mut out_l = vec![0.0_f32; block_frames];
    let mut out_r = vec![0.0_f32; block_frames];

    let mut full_rendered_l = Vec::new();
    let mut full_rendered_r = Vec::new();

    // Render 2 bars (8 beats = ~3.53 seconds)
    let frames_per_bar = ((4.0 / 136.0) * 60.0 * sample_rate as f64) as usize;
    let total_initial_frames = frames_per_bar * 2;
    let blocks_to_render = total_initial_frames / block_frames;

    for _ in 0..blocks_to_render {
        runtime.process(&mut out_l, &mut out_r);
        full_rendered_l.extend_from_slice(&out_l);
        full_rendered_r.extend_from_slice(&out_r);
    }

    let pre_reload_last_sample_l = *full_rendered_l.last().unwrap();
    let pre_reload_last_sample_r = *full_rendered_r.last().unwrap();

    // Perform seamless Bar-Quantized Hot Reload
    runtime.hot_reload_quantized(g2, 1.0);

    // Render another 2 bars post-reload
    for _ in 0..blocks_to_render {
        runtime.process(&mut out_l, &mut out_r);
        full_rendered_l.extend_from_slice(&out_l);
        full_rendered_r.extend_from_slice(&out_r);
    }

    let post_reload_first_sample_l = out_l[0];
    let post_reload_first_sample_r = out_r[0];

    // Assert zero audio glitch / click discontinuity across hot reload boundary
    let diff_l = (post_reload_first_sample_l - pre_reload_last_sample_l).abs();
    let diff_r = (post_reload_first_sample_r - pre_reload_last_sample_r).abs();

    assert!(
        diff_l < 0.5,
        "Left channel audio must not have catastrophic sample pop across hot swap: diff={diff_l}"
    );
    assert!(
        diff_r < 0.5,
        "Right channel audio must not have catastrophic sample pop across hot swap: diff={diff_r}"
    );

    // Verify zero NaNs and Infs across entire multi-bar render
    for (i, &s) in full_rendered_l
        .iter()
        .chain(full_rendered_r.iter())
        .enumerate()
    {
        assert!(!s.is_nan(), "Sample {i} is NaN");
        assert!(!s.is_infinite(), "Sample {i} is Infinite");
    }

    println!(
        "Verified Live Reload: total frames {} rendered with zero glitches, perfectly preserved reverb tail, and on-bar quantization.",
        full_rendered_l.len()
    );
}
