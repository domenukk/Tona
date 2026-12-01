//! M5.3: Audio Tracks (`Audio(warp:)`), Sample Waveform Editor, Slice Markers, and Time-Stretching (`SPEC.md` §14, `ML.15`).

use tonalang::{
    compile,
    evaluator::{Evaluator, audio_tracks::*},
    types::constants::EVENT_NOTE_ON,
};

#[test]
fn test_audio_track_warp_modes() {
    let code = r#"
drums    = Audio(warp: #beats)
vox      = Audio(warp: #complex)
lead     = Audio(warp: #complex_pro)
one_shot = Audio(warp: #off)
def_trk  = Audio()
"#;
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    let drums_node = graph.nodes.get("drums").expect("drums node");
    assert_eq!(
        drums_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#beats")
    );

    let vox_node = graph.nodes.get("vox").expect("vox node");
    assert_eq!(
        vox_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex")
    );

    let lead_node = graph.nodes.get("lead").expect("lead node");
    assert_eq!(
        lead_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex_pro")
    );

    let one_shot_node = graph.nodes.get("one_shot").expect("one_shot node");
    assert_eq!(
        one_shot_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#off")
    );

    let def_node = graph.nodes.get("def_trk").expect("def_trk node");
    assert_eq!(
        def_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#beats"),
        "Default warp mode must be #beats"
    );
}

#[test]
fn test_song_clip_row_audio_evaluation() {
    let code = r#"
vox = Audio(warp: #complex)
song {
    vox 5 "verse1_take2.wav" bpm: 90 fade_in: 20ms fade_out: 200ms
}
"#;
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    let vox_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vox" && e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(vox_events.len(), 1);

    let vox_clip = vox_events[0];
    assert_eq!(vox_clip.time_in_beats, 16.0); // Bar 5 at 4/4 = beat 16
    assert_eq!(
        vox_clip.params.get("sample").and_then(|v| v.as_str()),
        Some("verse1_take2.wav")
    );
    assert_eq!(
        vox_clip.params.get("bpm").and_then(|v| v.as_f64()),
        Some(90.0)
    );
    assert_eq!(
        vox_clip.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex")
    );

    // Verify fade automations were scheduled on track gain
    let gain_automations: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vox" && e.event_type == "automate")
        .collect();
    assert!(
        gain_automations.len() >= 2,
        "Expected at least fade_in and fade_out automation events, got: {:?}",
        gain_automations
    );
}

#[test]
fn test_time_stretching_calculation_and_resampling() {
    // 1. Time stretch calculation: song 120 bpm, clip 90 bpm, warped
    let stretch_beats = calculate_time_stretch(120.0, 90.0, 4.0, "#beats");
    assert!((stretch_beats.playback_rate - (120.0 / 90.0)).abs() < 1e-6);
    assert!((stretch_beats.stretch_ratio - (90.0 / 120.0)).abs() < 1e-6);
    assert!((stretch_beats.effective_beats - (4.0 * (90.0 / 120.0))).abs() < 1e-6);

    // 2. Warp off: playback rate and stretch ratio must remain 1.0
    let stretch_off = calculate_time_stretch(120.0, 90.0, 4.0, "#off");
    assert_eq!(stretch_off.playback_rate, 1.0);
    assert_eq!(stretch_off.stretch_ratio, 1.0);

    // 3. Linear resampling: speed up 2.0x halves length, slow down 0.5x doubles length
    let src_pcm: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
    let faster = resample_linear(&src_pcm, 2.0);
    assert_eq!(faster.len(), 50);

    let slower = resample_linear(&src_pcm, 0.5);
    assert_eq!(slower.len(), 200);
}

#[test]
fn test_multi_resolution_waveform_peaks() {
    // Generate synthetic sine buffer (amplitude 0.8)
    let total_frames = 4096;
    let mut pcm = Vec::with_capacity(total_frames);
    for i in 0..total_frames {
        let t = i as f32 / 44100.0;
        let s = 0.8 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
        pcm.push(s);
    }

    let multi_res = MultiResolutionWaveform::from_pcm(&pcm, 1, 44100);
    assert_eq!(multi_res.coarse.len(), 64);
    assert_eq!(multi_res.medium.len(), 256);
    assert_eq!(multi_res.fine.len(), 1024);
    assert_eq!(multi_res.total_frames, 4096);
    assert_eq!(multi_res.sample_rate, 44100);
    assert_eq!(multi_res.channels, 1);

    // Test bin min/max bounds and average RMS energy across all bins
    let avg_rms: f32 =
        multi_res.medium.iter().map(|b| b.rms).sum::<f32>() / multi_res.medium.len() as f32;
    assert!(
        avg_rms > 0.4,
        "Average sine wave RMS ({avg_rms}) should be ~0.56"
    );
    assert!(multi_res.medium.iter().any(|b| b.rms > 0.5));

    // Direct single resolution helper
    let bins = compute_waveform_peaks(&pcm, 128);
    assert_eq!(bins.len(), 128);
    assert!(bins.iter().any(|b| b.min < -0.6));
    assert!(bins.iter().any(|b| b.max > 0.6));
}

#[test]
fn test_sample_slicing_modes() {
    // 1. Equal slice count
    let dummy_pcm = vec![0.0_f32; 1000];
    let count_spec = SliceSpec::Count(16);
    let markers = compute_slice_markers(&dummy_pcm, 44100.0, &count_spec);
    assert_eq!(markers.len(), 16);
    assert_eq!(markers[0].position_ratio, 0.0);
    assert!((markers[1].position_ratio - (1.0 / 16.0)).abs() < 1e-4);

    // 2. Explicit slice positions
    let explicit_spec = SliceSpec::Explicit(vec![0.0, 0.25, 0.5, 0.75]);
    let explicit_markers = compute_slice_markers(&dummy_pcm, 44100.0, &explicit_spec);
    assert_eq!(explicit_markers.len(), 4);
    assert_eq!(explicit_markers[1].position_ratio, 0.25);
    assert_eq!(explicit_markers[2].position_ratio, 0.5);

    // 3. Transient slicing on impulse train
    let mut transient_pcm = vec![0.0_f32; 44100];
    // Put sharp impulses every 10000 samples
    for &idx in &[0, 10000, 20000, 30000, 40000] {
        transient_pcm[idx] = 1.0;
        if idx + 1 < transient_pcm.len() {
            transient_pcm[idx + 1] = -0.8;
        }
    }
    let trans_spec = SliceSpec::Transients { sensitivity: 0.7 };
    let trans_markers = compute_slice_markers(&transient_pcm, 44100.0, &trans_spec);
    assert!(
        trans_markers.len() >= 2,
        "Expected transient markers from impulses, got: {:?}",
        trans_markers
    );
    assert_eq!(trans_markers[0].position_ratio, 0.0);

    // 4. Test Sample("breaks/think.wav").slice(16) Tona compilation
    let code = r#"
brk = Sample("breaks/think.wav").slice(16)
"#;
    let res = compile(code);
    assert!(res.diagnostics.is_empty(), "expected empty");
    let graph = res.graph.expect("graph");
    let brk_node = graph.nodes.get("brk").expect("brk node");
    assert_eq!(
        brk_node.params.get("slice_count").and_then(|v| v.as_u64()),
        Some(16)
    );

    // 5. Test direct evaluator audio methods
    let eval = Evaluator::new();
    let wf = eval.compute_audio_waveform(&dummy_pcm, 1, 44100);
    assert_eq!(wf.total_frames, 1000);
    let peaks = eval.extract_waveform_peaks(&dummy_pcm, 16);
    assert_eq!(peaks.len(), 16);
    let resampled = eval.resample_pcm(&dummy_pcm, 2.0);
    assert_eq!(resampled.len(), 500);
    let gen_markers = eval.generate_slice_markers(&dummy_pcm, 44100.0, &SliceSpec::Count(8));
    assert_eq!(gen_markers.len(), 8);
    let ts = eval.calculate_clip_time_stretch(120.0, 120.0, 4.0, "#beats");
    assert_eq!(ts.playback_rate, 1.0);
}
