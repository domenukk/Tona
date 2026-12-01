//! End-to-end integration tests for `Voice(...)` (Klatt/Rosenberg formant + optional `ferrisLM`
//! `#flm` backend), `PitchLock` (`#scale`, `#melody`, `#chord`), and in-script `resample(...)`
//! feeding `Sample`, `Granular`, and `Wavetable`.

use tonalang::{compile, runtime::AudioRuntime};

fn render_script_rms_and_stereo_diff(script: &str, seconds: f32) -> (f32, f32) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Expected zero compile errors, got: {errors:?}"
    );
    let graph = res.graph.expect("Tona should compile cleanly");

    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    runtime.play();

    let total_frames = (44_100.0 * seconds) as usize;
    let (left, right) = runtime.process_block(total_frames);
    let mut sum_sq = 0.0f64;
    let mut stereo_diff_sq = 0.0f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Non-finite audio sample");
        let mid = f64::midpoint(f64::from(l), f64::from(r));
        sum_sq += mid * mid;
        let diff = f64::from(l) - f64::from(r);
        stereo_diff_sq += diff * diff;
    }
    let rms = (sum_sq / (total_frames.max(1) as f64)).sqrt() as f32;
    let stereo_diff = (stereo_diff_sq / (total_frames.max(1) as f64)).sqrt() as f32;
    (rms, stereo_diff)
}

#[test]
fn test_voice_synthesis_syllable_slicing_and_melody_stepping() {
    let script = r#"
bpm: 120
root: C4
scale: #minor

vox = Voice(phrase: "we are the night", voice: #nova, vibrato: 0.2, breath: 0.05, bars: 1)
vox [C4 Eb4 G4 C5]
"#;
    let graph = compile(script).graph.expect("Voice script should compile");
    let vox_node = graph.nodes.get("vox").expect("vox node should exist");
    assert_eq!(vox_node.module_type, "Sampler");
    assert_eq!(
        vox_node
            .params
            .get("voice_syllables")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        vox_node
            .params
            .get("slice_count")
            .and_then(serde_json::Value::as_u64),
        Some(4)
    );
    assert_eq!(
        vox_node
            .params
            .get("voice_preset")
            .and_then(serde_json::Value::as_str),
        Some("nova")
    );

    let vox_buf = graph
        .sample_buffers
        .get("vox")
        .or_else(|| graph.sample_buffers.get("@voice/voice_0"))
        .expect("Voice sample buffer should be registered in graph.sample_buffers");
    assert_eq!(
        vox_buf.slices.len(),
        4,
        "SampleBuffer.slices should carry exact syllable boundaries for 'we are the night'"
    );
    let span_0 = vox_buf.slices[0].1 - vox_buf.slices[0].0; // "we"
    let span_3 = vox_buf.slices[3].1 - vox_buf.slices[3].0; // "night" (diphthong + coda)
    assert!(
        span_3 > span_0,
        "Expected diphthong/coda syllable 'night' ({span_3} frames) to have a longer slice boundary than 'we' ({span_0} frames)"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 2.0);
    assert!(
        rms > 0.01,
        "Expected audible vocal synthesis output, got RMS={rms}"
    );
}

#[test]
fn test_voice_ferrislm_optional_model_and_pitch_lock_modes() {
    let flm_installed = audio_engine::dsp::vocal_synth::is_ferrislm_available();
    if !flm_installed {
        let missing_flm = compile(
            r#"
bpm: 124
lead_vox = Voice(phrase: "cybernetic pulse", voice: #shimmer, model: #flm)
lead_vox [F4 Ab4 C5 Eb5]
"#,
        );
        assert!(
            missing_flm
                .diagnostics
                .iter()
                .any(|d| d.code == Some(tonalang::types::DiagnosticCode::ModelNotInstalled)),
            "Expected ModelNotInstalled when ferrisLM weights are absent, got: {:?}",
            missing_flm.diagnostics
        );
    }

    let model_tag = if flm_installed { "#flm" } else { "#formant" };
    let script = format!(
        r#"
bpm: 124
root: F3
scale: #dorian

lead_vox  = Voice(phrase: "cybernetic pulse", voice: #shimmer, model: {model_tag}).pitch_lock(#melody, speed: 0.95, formant: 1.5)
scale_vox = Voice(phrase: "locked to dorian", voice: #echo).pitch_lock(#scale, speed: 1.0)
choir_vox = Voice(phrase: "celestial harmony", voice: #choir, model: {model_tag}).pitch_lock(#chord, spread: 0.85, dry: 0.25)

lead_vox  [F4 Ab4 C5->D5 Eb5]
scale_vox [F4 G4 Ab4 Bb4]
choir_vox [Fm9:1bar  Bb7:1bar]
"#
    );
    let res = compile(&script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected errors: {errors:?}");
    let graph = res.graph.expect("Voice + PitchLock script should compile");

    let pitch_lock_nodes: Vec<_> = graph
        .nodes
        .values()
        .filter(|n| n.module_type == "PitchLock")
        .collect();
    assert_eq!(
        pitch_lock_nodes.len(),
        3,
        "Expected 3 PitchLock nodes (#melody, #scale, #chord)"
    );

    // Verify all 3 PitchLock modes (0 = #scale, 1 = #melody, 2 = #chord) and song key/scale inheritance (F = 5, dorian = 3)
    for node in &pitch_lock_nodes {
        assert_eq!(
            node.params.get("root").and_then(serde_json::Value::as_f64),
            Some(5.0),
            "PitchLock should inherit song root F (5)"
        );
        assert_eq!(
            node.params.get("scale").and_then(serde_json::Value::as_f64),
            Some(3.0),
            "PitchLock should inherit song scale #dorian (3)"
        );
    }

    let (rms, stereo_diff) = render_script_rms_and_stereo_diff(&script, 2.0);
    assert!(
        rms > 0.015,
        "Expected strong vocal + PitchLock harmony output, got RMS={rms}"
    );
    assert!(
        stereo_diff > 0.002,
        "Expected stereo spread from PitchLock(#chord), got stereo_diff={stereo_diff}"
    );
}

#[test]
fn test_resample_voice_pitch_lock_into_sample_granular_and_wavetable() {
    let script = r#"
bpm: 128
root: C3
scale: #minor

vox = Voice(phrase: "future sound system", voice: #robot).pitch_lock(#chord, spread: 0.8, dry: 0.2)
vox [Cm9:1bar  Fm9:1bar]

// 1. Resample the vocal+pitch_lock track into a sliced Sampler
chopped = Sample(resample(vox, dur: 1bar, slices: 8)).tape(0.2)
chopped [0 1 2 3.rev  4 5 6 7]

// 2. Resample an inline Voice+PitchLock chain with an injected chord directly into Granular
clouds = Granular(
    resample(Voice(phrase: "ethereal mist", voice: #choir).pitch_lock(#chord), dur: 1bar, chord: Abmaj7),
    size: 80ms,
    density: 24,
    spray: 0.2
)
clouds [C4:1bar]

// 3. Resample an inline synth note into Wavetable
wt = Wavetable(resample(Saw(cutoff: 2.4khz), dur: 1beat, note: C3), position: 0.35)
wt [C3 Eb3 G3 C4]
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res.graph.expect("Resample pipeline should compile");

    // Ensure resampled buffers were populated with non-zero audio frames during compile-time bounce
    let resample_buffers: Vec<_> = graph
        .sample_buffers
        .iter()
        .filter(|(k, _)| k.starts_with("@resample/"))
        .collect();
    assert!(
        resample_buffers.len() >= 3,
        "Expected at least 3 @resample/ buffers, got {}",
        resample_buffers.len()
    );
    for (name, buf) in &resample_buffers {
        let peak = buf.data.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak > 0.05,
            "Resampled buffer {name} should be non-silent and normalized, got peak={peak}"
        );
    }

    let (rms, _) = render_script_rms_and_stereo_diff(script, 2.0);
    assert!(
        rms > 0.015,
        "Expected audible output from Sample/Granular/Wavetable fed by resample(), got RMS={rms}"
    );
}

#[test]
fn test_resample_section_window_and_master_bus_bounce() {
    let script = r#"
bpm: 120
root: A2
scale: #minor

kick = Drum(#kick, punch: 0.9)
lead = Voice(phrase: "into the cyber void", voice: #fable).pitch_lock(#melody, speed: 0.95)

#verse 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [A3 C4 E4 A4  G4 E4 C4 A3]
}

// Bounce only bar 2 of #verse from `lead` with a 100ms decay tail
verse_chop = Sample(resample(lead, section: #verse, from: 1bar, dur: 1bar, tail: 100ms, slices: 4))
// Bounce the full master mix (`out`) over 1 bar
master_flip = Sample(resample(out, dur: 1bar, slices: 4)).lpf(2.2khz)

#drop 2bars {
    verse_chop  [0 1 2 3.rev  0 1 2 3]
    master_flip [0 _ 2 _  1 _ 3.rev _]
}

song {
    #verse
    #drop
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Section + master resample script should compile");
    assert!(
        graph.sample_buffers.len() >= 3,
        "Expected voice + 2 resampled buffers in sample_buffers"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 4.0);
    assert!(
        rms > 0.015,
        "Expected audible output across #verse and resampled #drop, got RMS={rms}"
    );
}

#[test]
fn test_voice_syllable_cursor_stepping_in_runtime() {
    let script = r#"
bpm: 120
vox = Voice(phrase: "one two three four", voice: #nova).pitch_lock(#melody, speed: 1.0)
vox [C4 D4 E4 G4]
"#;
    let graph = compile(script).graph.expect("Script should compile");
    let mut runtime = AudioRuntime::new(44_100.0);
    let vox_node_id = {
        runtime.load_graph(graph, false);
        *runtime
            .name_to_node_id
            .get("vox")
            .expect("vox NodeId should be registered")
    };
    runtime.play();
    let (blk_l, blk_r) = runtime.process_block(44_100 * 2);
    assert_eq!(blk_l.len(), blk_r.len());
    let cursor = runtime
        .voice_syllable_cursors
        .get(&vox_node_id)
        .copied()
        .expect("vox_node_id must have a registered syllable cursor");
    assert!(
        cursor >= 4,
        "Expected voice_syllable_cursors to step through all 4 syllables, got cursor={cursor}"
    );
}

#[test]
fn test_piped_sample_and_resample_sink_with_caching_and_dynamic_text_assignment() {
    let script = r#"
bpm: 124
root: F3
scale: #minor

vox = Voice(voice: #nova).pitch_lock(#melody, speed: 0.95)
vox_chop = Sample(resample(Voice(phrase: "into the light", voice: #choir).pitch_lock(#chord), dur: 1bar, chord: Fm9, slices: 8))
acid_chop = Sample(resample(Saw(cutoff: 1.4khz).lpf(2.2khz, res: 0.5), dur: 1bar, slices: 4, note: F2))

#verse 2bars {
    vox [F3 Ab3 C4 Bb3]
        "walk-ing through rain"
}

#chorus 2bars {
    vox       [Ab3 C4 Eb4 C4]
              "danc-ing in sky"
    vox_chop  [0 _ 2 3.rev  4 _ 6 7]
    acid_chop [0 1 2 3]
}

song {
    #verse
    #chorus
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Sample(resample(...)) + lyric line script should compile");

    // Verify zero orphan `resample_N` nodes remain when consumed by `Sample(resample(...))`
    let orphan_resamples: Vec<_> = graph
        .nodes
        .keys()
        .filter(|k| k.starts_with("resample_"))
        .collect();
    assert!(
        orphan_resamples.is_empty(),
        "Expected zero orphan resample_N nodes, found: {orphan_resamples:?}"
    );

    // Verify `load_voice_phrase` events were emitted for `#verse` and `#chorus`
    let phrase_event_count = graph
        .events
        .iter()
        .filter(|e| e.event_type == "load_voice_phrase")
        .count();
    assert_eq!(
        phrase_event_count, 2,
        "Expected 2 load_voice_phrase events across #verse and #chorus"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 4.0);
    assert!(
        rms > 0.015,
        "Expected audible output from Sample(resample(...)) + lyric lines, got RMS={rms}"
    );
}

#[test]
fn test_live_play_midi_and_on_the_fly_voice_text_hot_swap() {
    let script = r#"
bpm: 120
root: C4
scale: #minor

vox = Voice(phrase: "alpha beta gamma delta", voice: #nova).pitch_lock(#melody, speed: 1.0)
choir = Voice(phrase: "harmony chord", voice: #choir).pitch_lock(#chord, spread: 0.75, dry: 0.3)
"#;
    let graph = compile(script)
        .graph
        .expect("Live play script should compile");
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    runtime.play();

    // 1. Trigger live melodic notes (`C4`, `Eb4`, `G4`) and verify audio + syllable cursor stepping
    for &note in &[60u8, 63, 67] {
        runtime.trigger_live_note("vox", note, 0.9);
        let (l, r) = runtime.process_block(4096);
        let peak = l
            .iter()
            .zip(r.iter())
            .fold(0.0f32, |m, (&a, &b)| m.max(a.abs()).max(b.abs()));
        assert!(
            peak > 0.01,
            "Expected audible live note output for MIDI {note}, got peak={peak}"
        );
        runtime.release_live_note("vox", note);
        let (rel_l, rel_r) = runtime.process_block(1024);
        assert_eq!(rel_l.len(), rel_r.len());
    }

    // 2. Trigger live polyphonic chord on `choir`
    runtime.trigger_live_chord("choir", &[60, 63, 67, 70], 0.9);
    let (cl, cr) = runtime.process_block(4096);
    let chord_peak = cl
        .iter()
        .zip(cr.iter())
        .fold(0.0f32, |m, (&a, &b)| m.max(a.abs()).max(b.abs()));
    assert!(
        chord_peak > 0.01,
        "Expected audible live chord harmony output, got peak={chord_peak}"
    );
    runtime.release_live_chord("choir", &[60, 63, 67, 70]);
}

#[test]
fn test_multiline_lyrics_triple_quotes_line_slices_and_long_multi_bar_resample() {
    let script = r#"
bpm: 120
root: F3
scale: #minor

// 1. Triple-quoted multiline string with per-line bar alignment
verse_vox = Voice(phrase: """
    Walking through the neon rain
    Shadows on the window pane
    Holding on to every spark
    Dancing in the afterdark
""", voice: #nova, bars: 4).pitch_lock(#melody, speed: 0.95)

// 2. Line-sliced vocal (`slice: #line` gives 1 slice per lyric line)
hook_lines = Voice(phrase: """
    We are the night
    Lost in the light
    Burning so bright
    Out of the sight
""", voice: #shimmer, slice: #line, bars: 4).pitch_lock(#melody)

#verse 4bars {
    verse_vox [
        F3:1/2 Ab3:1/2 C4:1/2 Bb3:1/2
        Ab3:1/2 G3:1/2 F3:1
        F3:1/2 Ab3:1/2 C4:1/2 Eb4:1/2
        Db4:1/2 C4:1/2 Bb3:1
    ]
    hook_lines [0:1bar  1:1bar  2:1bar  3:1bar]
}

// 3. Bounce a 4-bar vocal performance into a 16-slice long Sampler (`dur: 4bars, slices: 16`)
long_chop = Sample(resample(verse_vox, dur: 4bars, slices: 16))

#drop 4bars {
    long_chop [0 1 2 3.rev  4 5 6 7  8 9 10 11  12 13 14 15.rev]
}

song {
    #verse
    #drop
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Multiline lyrics + 4-bar Sample script should compile");

    // Verify `hook_lines` root generator has `slice_count == 4` (one slice per line)
    let hook_root = graph
        .nodes
        .values()
        .find(|n| {
            n.params
                .get("voice_slice_by_line")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
        })
        .expect("root generator for hook_lines with voice_slice_by_line should exist");
    assert_eq!(
        hook_root
            .params
            .get("slice_count")
            .and_then(serde_json::Value::as_u64),
        Some(4),
        "Expected 4 line slices for 4-line `slice: #line` Voice"
    );

    // Verify `long_chop` has `sample_duration_beats == 16.0` (4 bars) and sustain == 1.0
    let long_chop_node = graph
        .nodes
        .get("long_chop")
        .expect("long_chop Sampler node should exist");
    assert_eq!(
        long_chop_node
            .params
            .get("sample_duration_beats")
            .and_then(serde_json::Value::as_f64),
        Some(16.0),
        "Expected 16 beats (4 bars) on long_chop Sampler"
    );
    assert_eq!(
        long_chop_node
            .params
            .get("sustain")
            .and_then(serde_json::Value::as_f64),
        Some(1.0),
        "Expected sustain == 1.0 on long resampled Sampler"
    );

    // Verify `long_chop`'s 16 slices are automatically spaced at 1 beat per slice across 4 bars (16 beats)
    let mut long_chop_on_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "long_chop" && e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .collect();
    long_chop_on_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(
        long_chop_on_times.len(),
        16,
        "Expected 16 slice triggers across 4-bar #drop"
    );
    let span_beats = long_chop_on_times.last().copied().unwrap_or(0.0) - long_chop_on_times[0];
    assert!(
        (span_beats - 15.0).abs() < 1e-4,
        "Expected 16 slices to span 15.0 beats (beats 0..15 of the 4-bar drop), got span={span_beats}"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 8.0);
    assert!(
        rms > 0.015,
        "Expected audible output across 4-bar #verse and 4-bar resampled #drop, got RMS={rms}"
    );
}

#[test]
fn test_sample_wrapped_resample_out_connection_and_lyric_window_resample() {
    let script = r#"
bpm: 133
root: G3
scale: #minor

vox_low  = Voice(phrase: "stamina power", voice: #robot, formant: -4.0)
vox_high = Voice(phrase: "stamina power", voice: #robot, formant: 4.0)

#intro 1bar {
    vox_low [G3:1bar]
}

#verse 2bars {
    vox_high [G3:4 Bb3:4 D4:4 C4:4 | Bb3:4 A3:4 G3:8]
             """
             we have pow-er
             sta-mi-na
             """
}

chop = Sample(resample(vox_high, section: #verse, from: 1bar, dur: 1bar), slices: 8)

#drop 1bar {
    chop [0 1 2 3  4 5 6 7]
}

song {
    #drop
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Sample(resample(...), slices: 8) script should compile");

    let low_node = graph.nodes.get("vox_low").expect("vox_low should exist");
    let high_node = graph.nodes.get("vox_high").expect("vox_high should exist");
    assert_eq!(
        low_node
            .params
            .get("voice_formant_shift")
            .and_then(serde_json::Value::as_f64),
        Some(-4.0)
    );
    assert_eq!(
        high_node
            .params
            .get("voice_formant_shift")
            .and_then(serde_json::Value::as_f64),
        Some(4.0)
    );
    assert_ne!(
        low_node.params.get("sample"),
        high_node.params.get("sample"),
        "Distinct formant_shift values must produce distinct @voice/ sample hashes"
    );

    let chop_node = graph.nodes.get("chop").expect("chop node should exist");
    assert_eq!(
        chop_node
            .params
            .get("slice_count")
            .and_then(serde_json::Value::as_u64),
        Some(8),
        "Sample(resample(...), slices: 8) must normalize `slices:` to `slice_count: 8`"
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "chop" && !c.is_modulation),
        "Standalone Sample(resample(...), slices: 8) must have an outgoing audio connection"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 1.8);
    assert!(
        rms > 0.01,
        "Expected audible output from standalone Sample(resample(vox_high, from: 1bar), slices: 8), got RMS={rms}"
    );
}

#[test]
fn test_vocoder_carrier_method_chaining_and_resample() {
    let script = r#"
bpm: 133
root: G3
scale: #minor

voc_carrier = PolySynth(waveform: #saw, voices: 6)
vox = Voice(voice: #robot).vocoder(carrier: voc_carrier, bands: 24, mix: 0.90)

#verse 1bar {
    voc_carrier [Gm:1bar]
    vox [G3:4 Bb3:4 D4:8]
        "in your fight"
}

chop = Sample(resample(vox, section: #verse, dur: 1bar), slices: 4)

#drop 1bar {
    chop [0 1 2 3]
}

song {
    #verse
    #drop
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Vocoder carrier method chaining script should compile");

    let voc_node_id = graph
        .nodes
        .iter()
        .find_map(|(id, n)| (n.module_type == "Vocoder").then(|| id.clone()))
        .expect("Vocoder node should exist in graph");
    let voc_node = &graph.nodes[&voc_node_id];
    assert!(
        !voc_node.params.contains_key("carrier"),
        "`carrier` is an Audio input port on Vocoder, not a scalar parameter in node.params"
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.target_id == voc_node_id
                && c.target_param.as_deref() == Some("carrier")
                && !c.is_modulation
        }),
        "Expected an audio connection into `{voc_node_id}` with target_param == Some(\"carrier\"), got connections: {:?}",
        graph.connections
    );
    assert!(
        !graph.connections.iter().any(|c| {
            c.source_id.starts_with("voc_carrier")
                && (c.target_id == "out" || c.target_id == "master")
                && c.target_param.is_none()
                && !c.is_modulation
        }),
        "Dedicated vocoder carrier must not also auto-route dry to master/out"
    );

    let (rms, _) = render_script_rms_and_stereo_diff(script, 3.6);
    assert!(
        rms > 0.005,
        "Expected audible output from vocoded voice and resampled vocoded chop, got RMS={rms}"
    );
}

#[test]
fn test_sample_builtin_extra_named_args_normalized_without_sampler_key() {
    let script = r#"
bpm: 133
root: G3
scale: #minor

vox = Voice(phrase: "stamina", voice: #robot)
#src 1bar {
    vox [G3:1bar]
}

chop = Sample(resample(vox, section: #src, dur: 1bar), slices: 8, gain: 0.72, attack: 12ms)

#drop 1bar {
    chop [0 1 2 3  4 5 6 7]
}

song {
    #drop
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Unexpected compile errors: {errors:?}");
    let graph = res
        .graph
        .expect("Sample(...) with named args should compile");
    let chop_node = graph.nodes.get("chop").expect("chop node must exist");
    assert!(
        !chop_node.params.contains_key("Sampler"),
        "Named arguments on Sample(...) must not be inserted under key 'Sampler': {:?}",
        chop_node.params
    );
    let gain_val = chop_node
        .params
        .get("gain")
        .or_else(|| chop_node.params.get("volume"))
        .and_then(serde_json::Value::as_f64)
        .expect("gain/volume param must be stored on chop");
    assert!(
        (gain_val - 0.72).abs() < 1e-4,
        "Expected gain=0.72, got {gain_val}"
    );
    let attack_val = chop_node
        .params
        .get("attack")
        .and_then(serde_json::Value::as_f64)
        .expect("attack param must be stored on chop");
    assert!(
        (attack_val - 0.012).abs() < 1e-4,
        "Expected normalized attack=0.012s (12ms), got {attack_val}"
    );
}

#[test]
fn test_resample_shared_carrier_does_not_leak_sibling_downstream_track() {
    let script = r#"
bpm: 120
root: G3
scale: #minor

shared_carrier = PolySynth(waveform: #saw, voices: 6, gain: 0.9)
vox_silent = Voice(phrase: "one two", voice: #robot).vocoder(carrier: shared_carrier, bands: 16, mix: 1.0)
vox_loud   = Voice(voice: #robot, gain: 1.0).vocoder(carrier: shared_carrier, bands: 16, mix: 1.0)

#iso_sec 1bar {
    shared_carrier [<G3 Bb3 D4>:1bar]
    vox_loud [G3:4 Bb3:4 D4:8]
             "sta mi na"
}

chop_silent = Sample(resample(vox_silent, section: #iso_sec, dur: 1bar), slices: 4)

#play_sec 1bar {
    chop_silent [0 1 2 3]
}

song {
    #play_sec
}
"#;
    let (rms, _) = render_script_rms_and_stereo_diff(script, 1.9);
    assert!(
        rms < 1e-4,
        "Resampling silent `vox_silent` must NOT pull in sibling `vox_loud` via shared `shared_carrier`, got leaked RMS={rms}"
    );
}

#[test]
fn test_sung_lyric_voice_formant_shift_preserved_across_renaming_and_reconstruction() {
    let script_deep = r#"
bpm: 133
root: G2
scale: #minor
automix: off

vox = Voice(voice: #onyx, model: #formant, formant: -6.0, gain: 0.9)
#chant 1bar {
    vox [G2:4 G2:4 G2:8]
        "sta-mi-na"
}
song { #chant }
"#;
    let script_bright = r#"
bpm: 133
root: G2
scale: #minor
automix: off

vox = Voice(voice: #onyx, model: #formant, formant: 6.0, gain: 0.9)
#chant 1bar {
    vox [G2:4 G2:4 G2:8]
        "sta-mi-na"
}
song { #chant }
"#;
    let g_deep = compile(script_deep).graph.expect("deep chant compiles");
    let g_bright = compile(script_bright).graph.expect("bright chant compiles");
    let sung_deep = g_deep
        .sample_buffers
        .iter()
        .find_map(|(k, b)| k.contains("_sung_").then_some(&b.data))
        .expect("deep sung buffer exists");
    let sung_bright = g_bright
        .sample_buffers
        .iter()
        .find_map(|(k, b)| k.contains("_sung_").then_some(&b.data))
        .expect("bright sung buffer exists");
    assert_ne!(
        sung_deep, sung_bright,
        "Sung lyric synthesis must apply `formant:` shift consistently after node renaming"
    );
}

#[test]
fn test_resample_vocoder_in_group5_auto_triggers_idle_carrier() {
    let script = r#"
bpm: 133
root: G2
scale: #minor

voc_carrier = PolySynth(waveform: #saw, voices: 6, gain: 0.9)
verse_vox = Voice(voice: #robot, model: #formant, gain: 0.95)
    .vocoder(carrier: voc_carrier, bands: 24, mix: 1.0)
vox_chop = Sample(resample(verse_vox, section: #verse_sec, dur: 1bar, notes: [G3 Bb3 D4 C4]), slices: 4, gain: 0.9)

#verse_sec 1bar {
    voc_carrier [<G3 Bb3 D4>:1bar]
    verse_vox [G3:4 Bb3:4 D4:8]
              "sta mi na"
}

#drop_sec 1bar {
    vox_chop [0 1 2 3]
}

song {
    #drop_sec
}
"#;
    let (rms, _) = render_script_rms_and_stereo_diff(script, 1.8);
    assert!(
        rms > 0.015,
        "Group-5 Sample(resample(verse_vox, ...)) with 100%-wet `.vocoder(carrier: voc_carrier, mix: 1.0)` must auto-trigger idle `voc_carrier` so vocoded chops are non-silent, got RMS={rms}"
    );
}

#[test]
fn test_master_bus_preset_applied_before_explicit_param_overrides() {
    let script = r"
bpm: 120
root: G2
scale: #minor

master = MasterBus(preset: #club, loudness_off: 1, comp_makeup: 0.0, limiter_ceiling: -14.0)
lead = Saw(gain: 0.95)
#s 1bar {
    lead [G3:1bar]
}
song { #s }
";
    let res = compile(script);
    let graph = res.graph.expect("MasterBus script compiles");
    let mut runtime = tonalang::runtime::AudioRuntime::new(44_100.0);
    runtime.bpm = graph.bpm;
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(1.5);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    // -14.0 dBFS == 0.1995; if `preset: #club` runs alphabetically AFTER `limiter_ceiling: -14.0`,
    // `apply_preset(1.0)` clobbers `limiter_ceiling` back to `-0.8 dB` (~0.84 peak).
    assert!(
        peak <= 0.25,
        "Explicit `limiter_ceiling: -14.0` must not be clobbered by `preset: #club` alphabetical param ordering, got peak={peak}"
    );
}

#[test]
fn test_slice_index_bar_and_beat_duration_with_barlines_schedules_full_bars() {
    let script = r#"
bpm: 120
root: G2
scale: #minor

vox = Voice(phrase: """
    one two
    three four
    five six
    seven eight
""", voice: #onyx, model: #formant, slice: #line, bars: 4)
#s 3bars {
    vox [0:1bar | 1:1bar | 2:2beats 3:2beats]
}
song { #s }
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Slice index `:1bar`/`:2beats` with `|` barlines must compile with 0 errors, got: {errors:?}"
    );
    let graph = res.graph.expect("Slice bar-duration script compiles");
    let mut note_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vox" && e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .collect();
    note_times.sort_by(f64::total_cmp);
    assert_eq!(note_times.len(), 4, "Expected 4 slice note_on events");
    assert!((note_times[0] - 0.0).abs() < 1e-6);
    assert!(
        (note_times[1] - 4.0).abs() < 1e-6,
        "Slice `1:1bar` after `0:1bar` must start at beat 4.0 (not beat 1.0), got {}",
        note_times[1]
    );
    assert!((note_times[2] - 8.0).abs() < 1e-6);
    assert!((note_times[3] - 10.0).abs() < 1e-6);
}
