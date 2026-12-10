//! Integration tests for `CompiledGraphPool` (zero-alloc pooled `.tona` one-shots) and
//! `AdaptiveMusicController` (wait-free beat/bar-quantized crossfades + live param ramps).

use std::sync::Arc;

use audio_engine::game_audio::{
    AdaptiveCommand, ParamAutomationCommand, QuantizeGrid, RampCurve, StemTransitionCommand,
};
use tonalang::{
    compile,
    runtime::{AdaptiveMusicController, CompiledGraphPool},
};

const SFX_SCRIPT: &str = r#"bpm: 120
hit = ModalSynth(material: #metal, damping: 0.25, brightness: 0.85, mix: 1.0).hpf(400hz).lpf(8khz)
kick = Drum(#kick, pitch: 0.5, decay: 60ms, punch: 0.9)

#oneshot 1bar {
    hit  [C5 _ _ _]
    kick [X _ _ _]
}

song {
    #oneshot
}
"#;

const STEM_CALM: &str = r#"bpm: 120
pad = PolySynth(voices: 4, waveform: #sine, cutoff: 700hz, attack: 5ms, release: 120ms)

#loop 1bar {
    pad [C4:1bar]
}

song {
    #loop
}
"#;

const STEM_COMBAT: &str = r#"bpm: 120
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 1800hz, attack: 5ms, release: 120ms)

#loop 1bar {
    lead [G4:1bar]
}

song {
    #loop
}
"#;

#[test]
fn compiled_graph_pool_triggers_steals_expires_and_renders_finite_audio() {
    let compiled = Arc::new(
        compile(SFX_SCRIPT)
            .graph
            .expect("compile SFX .tona under game-audio"),
    );
    let mut pool = CompiledGraphPool::prewarm(compiled, 2, 48_000.0, 256);
    assert_eq!(pool.capacity(), 2);
    assert_eq!(pool.active_count(), 0);

    let t1 = pool
        .trigger_oneshot(0.8, Some(0.02))
        .expect("first pooled slot");
    let t2 = pool
        .trigger_oneshot(0.6, Some(0.5))
        .expect("second pooled slot");
    assert!(pool.trigger_oneshot(1.0, None).is_none(), "pool is full");

    let (t3, stolen) = pool.trigger_or_steal_oldest(0.9, Some(0.015));
    assert_eq!(stolen, Some(t1));
    assert!(!pool.is_active(t1));
    assert!(pool.is_active(t2));
    assert!(pool.is_active(t3));

    let mut buf = [0.0_f32; 512]; // 256 stereo frames
    let mut peak = 0.0_f32;
    for _ in 0..4 {
        let frames = pool.render_mix_interleaved_into(&mut buf);
        assert_eq!(frames, 256);
        for &s in &buf {
            assert!(s.is_finite());
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak > 1e-4,
        "expected audible pooled one-shot output, got {peak}"
    );
    // 1024 samples at 48 kHz > 0.015 s (720 samples) -> t3 auto-expired, t2 remains active.
    assert!(!pool.is_active(t3));
    assert!(pool.is_active(t2));
    assert!(pool.release(t2));
    assert_eq!(pool.active_count(), 0);
}

#[test]
fn adaptive_music_controller_quantizes_stems_and_live_param_ramps() {
    let g_calm = Arc::new(compile(STEM_CALM).graph.expect("compile calm stem"));
    let g_combat = Arc::new(compile(STEM_COMBAT).graph.expect("compile combat stem"));
    let (mut ctrl, mut tx) = AdaptiveMusicController::<4, 8, 16>::from_graphs(
        &[g_calm, g_combat],
        48_000.0,
        120.0,
        4,
        256,
        16,
    );
    ctrl.set_stem_gain_immediate(0, 1.0);
    ctrl.set_stem_gain_immediate(1, 0.0);

    let cutoff_id = ctrl
        .register_param(0, "pad", "cutoff", 700.0)
        .expect("resolve live cutoff handle");

    let mut out_l = [0.0_f32; 512];
    let mut out_r = [0.0_f32; 512];
    ctrl.render_planar_into(&mut out_l, &mut out_r);

    // Queue beat-quantized stem 1 fade-in and cutoff sweep via wait-free SPSC ring.
    tx.push(AdaptiveCommand::StemTransition(StemTransitionCommand {
        stem_index: 1,
        target_gain: 1.0,
        fade_samples: 512,
        quantize: QuantizeGrid::Beat,
        curve: RampCurve::EqualPower,
        state_id: 7,
    }))
    .expect("enqueue stem transition");
    tx.push(AdaptiveCommand::ParamRamp(ParamAutomationCommand {
        handle_id: cutoff_id,
        target_value: 2_800.0,
        ramp_samples: 512,
        quantize: QuantizeGrid::Beat,
        curve: RampCurve::Exponential,
    }))
    .expect("enqueue param ramp");

    // Advance past beat 1 (24_000 samples at 48 kHz / 120 BPM).
    let mut energy = 0.0_f32;
    for _ in 0..50 {
        ctrl.render_planar_into(&mut out_l, &mut out_r);
        for (&l, &r) in out_l.iter().zip(out_r.iter()) {
            assert!(l.is_finite() && r.is_finite());
            energy += l * l + r * r;
        }
    }
    assert!(energy > 1e-3, "expected audible adaptive stem mix");
    assert_eq!(ctrl.bus().active_state_id(), 7);
    assert!((ctrl.bus().stem_gain(1) - 1.0).abs() < 1e-4);
}
