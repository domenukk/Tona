//! Gate R adversarial regression tests for SVS (`vocoder_nsf`, `reflow_f0`, `acoustic`, `ops`)
//! and `PitchLockNode` exact constant-latency PDC alignment (`H1`, `H4`, `L1`, `L7`).

#![cfg(feature = "all_modules")]

use tonband::{
    dsp::vocal_synth::{SungSyllableNote, resample_cubic_to_length, warp_svs_formants_48k},
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphNode,
    modules::pitch_lock::{
        PITCH_LOCK_MODE_CHORD, PITCH_LOCK_MODE_MELODY, PitchLockNode, SCALE_INTERVALS,
    },
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
    theory::get_scale_intervals,
};

mod harness;
use harness::TestHarness;

const BLOCK_FRAMES: usize = 256;

fn run_pitch_lock_mono(node: &mut PitchLockNode, input: &[f32], sample_rate: f32) -> Vec<f32> {
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(BLOCK_FRAMES) {
        let mut blk = vec![0.0_f32; BLOCK_FRAMES];
        blk[..chunk.len()].copy_from_slice(chunk);
        let batch = tonband::graph::DataBatch::new(vec![harness.create_audio(&blk, 1)]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: 1,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: true,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        let res = GraphNode::process_buffer(node, batch, BLOCK_FRAMES, &mut harness.pool, &ctx)
            .into_inner();
        let data = TestHarness::get_audio_data(&res[0]);
        out.extend_from_slice(&data[..chunk.len()]);
    }
    out
}

#[test]
fn test_h1_resample_cubic_shortfall_never_extrapolates_burst() {
    let src_len = 4_680_usize;
    let src: Vec<f32> = (0..src_len)
        .map(|i| 0.30 * ((i as f32) * core::f32::consts::TAU * 220.0 / 48_000.0).sin())
        .collect();
    let out = resample_cubic_to_length(&src, 48_000.0, 44_100.0, 4_410);
    assert_eq!(out.len(), 4_410);
    let max_abs = out.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
    assert!(
        out.iter().all(|s| s.is_finite()) && max_abs <= 0.35,
        "resample_cubic_to_length extrapolated tail burst on short source: max_abs={max_abs:.4} > 0.35"
    );
}

#[test]
fn test_l7_warp_svs_formants_rejects_non_finite_shift_without_nan() {
    let n = 4_800_usize;
    let pcm: Vec<f32> = (0..n)
        .map(|i| 0.25 * ((i as f32) * core::f32::consts::TAU * 261.63 / 48_000.0).sin())
        .collect();
    let notes = vec![SungSyllableNote {
        text: String::from("aah"),
        midi_note: 60,
        start_sec: 0.0,
        duration_sec: 0.10,
        velocity: 0.9,
    }];
    for bad_shift in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let out = warp_svs_formants_48k(&pcm, &notes, bad_shift);
        assert_eq!(out.len(), n);
        assert!(
            out.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
            "warp_svs_formants_48k produced non-finite or clipped samples on shift={bad_shift}"
        );
    }
}

#[test]
fn test_l1_theory_and_pitch_lock_all_21_scales_match_1_for_1() {
    let canonical_names = [
        "chromatic",
        "major",
        "minor",
        "dorian",
        "phrygian",
        "lydian",
        "mixolydian",
        "locrian",
        "harmonic_minor",
        "melodic_minor",
        "pent_major",
        "pent_minor",
        "blues",
        "phrygian_dominant",
        "hungarian_minor",
        "whole_tone",
        "arabic",
        "japanese_inzen",
        "hirajoshi",
        "slendro",
        "pelog",
    ];
    assert_eq!(canonical_names.len(), SCALE_INTERVALS.len());
    for (idx, &name) in canonical_names.iter().enumerate() {
        let th: Vec<u8> = get_scale_intervals(name)
            .iter()
            .map(|&semi| u8::try_from(semi).expect("non-negative semitone"))
            .collect();
        assert_eq!(
            th.as_slice(),
            SCALE_INTERVALS[idx],
            "Scale index {idx} ({name}) diverged between theory::get_scale_intervals and PitchLock::SCALE_INTERVALS"
        );
    }
}

#[test]
fn test_h4_pitch_lock_pdc_impulse_and_burst_alignment_across_srs_pitches_and_modes() {
    for &sr in &[44_100.0_f32, 48_000.0, 96_000.0] {
        for &preserve in &[1.0_f32, 0.0_f32] {
            let harness = TestHarness::new().with_sample_rate(sr);
            let mut node = PitchLockNode::default();
            node.activate(f64::from(sr), BLOCK_FRAMES);
            node.set_parameter("mix", harness.create_control(1.0));
            node.set_parameter("formant_preserve", harness.create_control(preserve));

            let reported_pdc = node.latency_samples() as usize;
            assert!(
                reported_pdc >= 512,
                "Expected positive PDC latency at sr={sr}, got {reported_pdc}"
            );

            let total_len = reported_pdc + 2_048;
            let click_center = 512_usize;
            let mut impulse = vec![0.0_f32; total_len];
            for off in -4_isize..=4 {
                let idx = (click_center as isize + off) as usize;
                let w = f32::midpoint(1.0, ((off as f32) * core::f32::consts::PI / 5.0).cos());
                let sign = if off % 2 == 0 { 1.0 } else { -0.85 };
                impulse[idx] = 0.80 * w * sign;
            }
            let out = run_pitch_lock_mono(&mut node, &impulse, sr);
            let (peak_idx, peak_val) = out
                .iter()
                .copied()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
                .expect("non-empty output");
            assert!(
                peak_val.abs() > 0.35,
                "Transient impulse attenuated unexpectedly at sr={sr}, preserve={preserve}: peak={peak_val:.4}"
            );
            let err_samples = peak_idx.abs_diff(click_center + reported_pdc);
            assert!(
                err_samples <= 2,
                "PitchLock PDC impulse mismatch at sr={sr}, preserve={preserve}: peak_idx={peak_idx} vs expected={} (reported_pdc={reported_pdc}, err={err_samples} samples)",
                click_center + reported_pdc
            );
        }
    }

    let sr = 48_000.0_f32;
    for &(f0_hz, target_midi) in &[
        (110.0_f32, 45_u8),
        (220.0_f32, 57_u8),
        (440.0_f32, 69_u8),
        (880.0_f32, 69_u8),
    ] {
        let harness = TestHarness::new().with_sample_rate(sr);
        let mut node = PitchLockNode::default();
        node.activate(f64::from(sr), BLOCK_FRAMES);
        node.set_parameter(
            "mode",
            harness.create_control(f32::from(PITCH_LOCK_MODE_MELODY)),
        );
        node.set_parameter("speed", harness.create_control(1.0));
        node.set_parameter("amount", harness.create_control(1.0));
        node.set_parameter("mix", harness.create_control(1.0));
        node.set_parameter("formant_preserve", harness.create_control(1.0));
        node.set_parameter("reference_pitch", harness.create_control(f0_hz));
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 1,
                note: target_midi,
                velocity: 0.9,
            },
        });

        let reported_pdc = node.latency_samples() as usize;
        let total_len = 16_384_usize;
        let burst_center = 6_000_usize;
        let burst_half = 1_800_usize;
        let mut input = vec![0.0_f32; total_len];
        for (i, sample) in input
            .iter_mut()
            .enumerate()
            .take(burst_center + burst_half + 1)
            .skip(burst_center - burst_half)
        {
            let rel = ((i as isize - burst_center as isize) as f32) / (burst_half as f32);
            let env = f32::midpoint(1.0, (rel * core::f32::consts::PI).cos());
            let ph = (i as f32) * core::f32::consts::TAU * f0_hz / sr;
            *sample = env * (0.55 * ph.sin() + 0.25 * (2.0 * ph).sin() + 0.12 * (3.0 * ph).sin());
        }
        let out = run_pitch_lock_mono(&mut node, &input, sr);
        let mut num = 0.0_f64;
        let mut den = 0.0_f64;
        for (idx, &s) in out.iter().enumerate() {
            let e = f64::from(s) * f64::from(s);
            num += (idx as f64) * e;
            den += e;
        }
        assert!(den > 1.0, "Tone burst output energy too low at f0={f0_hz}");
        let out_centroid = num / den;
        let expected_centroid = (burst_center + reported_pdc) as f64;
        let max_tol = f64::from(sr / f0_hz) + 32.0;
        let centroid_err = (out_centroid - expected_centroid).abs();
        assert!(
            centroid_err <= max_tol,
            "PitchLock pitched envelope delay mismatch at f0={f0_hz} Hz (target_midi={target_midi}): centroid={out_centroid:.1} vs expected={expected_centroid:.1} (err={centroid_err:.1} > tol={max_tol:.1})"
        );
    }

    // 3. Round 2 R3 + N2 + N3:
    //    (a) `#chord` + `formant_preserve = 0.0` harmony voices must align with `reported_pdc` (zero 30ms flam).
    let harness_ch = TestHarness::new().with_sample_rate(44_100.0);
    let mut chord_node = PitchLockNode::default();
    chord_node.activate(44_100.0, BLOCK_FRAMES);
    chord_node.set_parameter(
        "mode",
        harness_ch.create_control(f32::from(PITCH_LOCK_MODE_CHORD)),
    );
    chord_node.set_parameter("formant_preserve", harness_ch.create_control(0.0));
    chord_node.set_parameter("mix", harness_ch.create_control(1.0));
    chord_node.set_parameter("dry", harness_ch.create_control(0.35));
    chord_node.set_parameter("reference_pitch", harness_ch.create_control(220.0));
    chord_node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 64,
            velocity: 0.9,
        },
    });
    let pdc_44 = chord_node.latency_samples() as usize;
    let burst_c = 6_000_usize;
    let burst_h = 1_500_usize;
    let mut chord_in = vec![0.0_f32; 16_384];
    for (i, sample) in chord_in
        .iter_mut()
        .enumerate()
        .take(burst_c + burst_h + 1)
        .skip(burst_c - burst_h)
    {
        let rel = ((i as isize - burst_c as isize) as f32) / (burst_h as f32);
        let env = f32::midpoint(1.0, (rel * core::f32::consts::PI).cos());
        *sample = env * ((i as f32) * core::f32::consts::TAU * 220.0 / 44_100.0).sin();
    }
    let chord_out = run_pitch_lock_mono(&mut chord_node, &chord_in, 44_100.0);
    let pre_pdc_energy: f64 = chord_out[..burst_c - burst_h + pdc_44 - 128]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    assert!(
        pre_pdc_energy < 1.0e-5,
        "#chord + formant_preserve=0 leaked early un-padded harmony flam before PDC delay: pre_pdc_energy={pre_pdc_energy:.6}"
    );

    //    (b) N2: 82.41 Hz (E2) shifted down -24 st (or 110 Hz shifted down -12 st = 55 Hz) must track exact target pitch without clamping!
    let mut low_node = PitchLockNode::default();
    low_node.activate(44_100.0, BLOCK_FRAMES);
    low_node.set_parameter("formant_preserve", harness_ch.create_control(1.0));
    low_node.set_parameter("pitch_shift", harness_ch.create_control(-12.0));
    low_node.set_parameter("amount", harness_ch.create_control(1.0));
    low_node.set_parameter("speed", harness_ch.create_control(1.0));
    low_node.set_parameter("reference_pitch", harness_ch.create_control(110.0));
    let low_in: Vec<f32> = (0..44_100)
        .map(|i| {
            let ph = (i as f32) * core::f32::consts::TAU * 110.0 / 44_100.0;
            0.5 * ph.sin() + 0.25 * (2.0 * ph).sin() + 0.15 * (3.0 * ph).sin()
        })
        .collect();
    let low_out = run_pitch_lock_mono(&mut low_node, &low_in, 44_100.0);
    let det_55 = detect_pitch_yin(
        &low_out[12_000..36_000],
        44_100.0,
        40.0,
        90.0,
        DEFAULT_YIN_THRESHOLD,
    )
    .expect("detect 55 Hz output");
    let cents_55 = (1_200.0 * (det_55 / 55.0).log2()).abs();
    assert!(
        cents_55 <= 15.0,
        "Downward -12 st shift to 55 Hz clamped prematurely: got {det_55:.2} Hz ({cents_55:.2}c)"
    );

    //    (c) N3: 16-channel multichannel processing must not wrap `delay_buffer` under the 86 ms PDC delay!
    let mut harness_16 = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(16);
    let mut node_16 = PitchLockNode::default();
    node_16.activate(44_100.0, BLOCK_FRAMES);
    node_16.set_parameter("mix", harness_16.create_control(1.0));
    let pdc_16 = node_16.latency_samples() as usize;
    let frames_16 = pdc_16 + 1_024;
    let mut ch0_out = Vec::with_capacity(frames_16);
    let click_at = 256_usize;
    for b_start in (0..frames_16).step_by(BLOCK_FRAMES) {
        let mut interleaved = vec![0.0_f32; BLOCK_FRAMES * 16];
        for f in 0..BLOCK_FRAMES {
            if b_start + f == click_at {
                for c in 0..16 {
                    interleaved[f * 16 + c] = 0.75;
                }
            }
        }
        let batch = tonband::graph::DataBatch::new(vec![harness_16.create_audio(&interleaved, 16)]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness_16.sample_rate,
            transport: &harness_16.transport,
            delta_time: harness_16.delta_time,
            channels: 16,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: true,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        let res = GraphNode::process_buffer(
            &mut node_16,
            batch,
            BLOCK_FRAMES,
            &mut harness_16.pool,
            &ctx,
        )
        .into_inner();
        let data = TestHarness::get_audio_data(&res[0]);
        for f in 0..BLOCK_FRAMES.min(frames_16 - b_start) {
            ch0_out.push(data[f * 16]);
        }
    }
    let (pk16_idx, pk16_val) = ch0_out
        .iter()
        .copied()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
        .expect("16-ch output");
    assert!(
        pk16_val > 0.5 && pk16_idx.abs_diff(click_at + pdc_16) <= 2,
        "16-channel PitchLock delay ring wrapped before PDC delay: peak_idx={pk16_idx} (val={pk16_val:.3}) vs expected {}",
        click_at + pdc_16
    );
}
