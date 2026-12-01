//! Integration and regression verification tests covering:
//! - F2.4: `SoftClipperNode` `SoftKnee` C1 continuity and low-distortion knee transition
//! - F2.5: `SaturationNode`, `SoftClipperNode`, `OverdriveNode`, and `WavefolderNode` dry/wet
//!   oversampler phase/latency alignment and `latency_samples()` reporting
//! - F2.7: `SaturationNode` oversampled path per-sample parameter smoothing (drive, mix, tone)
//! - F2.11: `TapeEffectNode` constant latency (`256`/`258`) and delay-line continuity when `mix == 0`
//! - F4.5: `ConvolutionNode` `512`-sample reported latency and dry/wet sample alignment
//! - F4.6: `ConvolutionNode::set_ir` and `GraphMessage::LoadSample` zero audio-thread heap allocations
//! - F4.10: `PitchShifterNode` `window_samples / 2` reported latency and dry/wet alignment

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    f32::consts::TAU,
    sync::Arc,
};

use tonband::{
    AudioCommand, AudioThreadState, CommandQueue,
    buffer_pool::AudioBufferPool,
    graph::{
        AudioBuffer, DataBatch, DataValue, GraphNode, NodeId, ProcessContext, RenderSubsystemMask,
        Transport,
        context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
    },
    modules::{
        convolution::{CONV_BLOCK_SIZE, ConvolutionNode},
        overdrive::OverdriveNode,
        pitch_shifter::PitchShifterNode,
        saturation::SaturationNode,
        soft_clipper::{SoftClipperMode, SoftClipperNode, clip_sample},
        tape_effect::TapeEffectNode,
        wavefolder::WavefolderNode,
    },
};

struct CountingAllocator;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while incrementing thread-local counters when enabled.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                ALLOC_COUNT.with(|c| c.set(c.get() + 1));
            }
        });
        // SAFETY: Forwards exact `layout` to the standard system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                DEALLOC_COUNT.with(|c| c.set(c.get() + 1));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout)` to the standard system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAllocator = CountingAllocator;

fn measure_thread_allocs<F: FnOnce()>(f: F) -> (usize, usize) {
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|t| t.set(true));
    f();
    TRACK_ALLOCS.with(|t| t.set(false));
    let allocs = ALLOC_COUNT.with(Cell::get);
    let deallocs = DEALLOC_COUNT.with(Cell::get);
    (allocs, deallocs)
}

#[test]
fn test_f2_4_soft_clipper_soft_knee_c1_continuity_and_thd() {
    for &k in &[0.0_f32, 0.3, 0.6, 0.9] {
        let eps = 1e-4_f32;
        let y_below = clip_sample(k - eps, SoftClipperMode::SoftKnee, k);
        let y_at = clip_sample(k, SoftClipperMode::SoftKnee, k);
        let y_above = clip_sample(k + eps, SoftClipperMode::SoftKnee, k);

        let step_gap = (y_above - y_below).abs();
        assert!(
            step_gap < 3e-4,
            "SoftKnee at k={k} must be C0-continuous across knee: y(k-eps)={y_below}, y(k+eps)={y_above}, gap={step_gap}"
        );

        let slope_left = (y_at - y_below) / eps;
        let slope_right = (y_above - y_at) / eps;
        let slope_diff = (slope_right - slope_left).abs();
        assert!(
            slope_diff < 0.01,
            "SoftKnee at k={k} must be C1-continuous across knee: slope_left={slope_left}, slope_right={slope_right}, diff={slope_diff}"
        );

        let neg_below = clip_sample(-(k - eps), SoftClipperMode::SoftKnee, k);
        let neg_above = clip_sample(-(k + eps), SoftClipperMode::SoftKnee, k);
        assert!(
            (neg_above - neg_below).abs() < 3e-4,
            "SoftKnee negative knee at -{k} must be continuous"
        );
    }

    // Render a 0.62-amplitude 1 kHz sine (just above default knee k = 0.6) with 1x oversampling
    let sr = 48_000.0_f32;
    let frames = 4096usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);
    let mut node = SoftClipperNode {
        sample_rate: sr,
        oversample: 0.0,
        ..SoftClipperNode::default()
    };

    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        let t = i as f32 / sr;
        *s = (TAU * 1000.0 * t).sin() * 0.62;
    }
    let inputs = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0), // drive
        DataValue::Control(0.6), // knee
        DataValue::Control(1.0), // threshold
        DataValue::Control(0.0), // mode = SoftKnee
        DataValue::Control(0.0), // oversample = None (1x)
        DataValue::Control(1.0), // post_gain
        DataValue::Control(1.0), // mix
    ]);
    let out = node.process_buffer(inputs, frames, &mut pool, &ctx);
    let out_audio = out[0].as_audio().expect("expected audio");
    let out_ch = out_audio.channels();
    let out_raw = out_audio.as_raw();
    let steady_frames = frames - 512;
    let n = steady_frames as f32;

    let goertzel_mag = |freq_hz: f32| -> f32 {
        let w = TAU * freq_hz / sr;
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for i in 0..steady_frames {
            let s = out_raw[(512 + i) * out_ch];
            let phi = f64::from(w) * (i as f64);
            re += f64::from(s) * phi.cos();
            im += f64::from(s) * phi.sin();
        }
        (2.0 * re.hypot(im) / f64::from(n)) as f32
    };

    let fund = goertzel_mag(1000.0);
    let mut harm_sq = 0.0_f32;
    for h in 2..=15 {
        let mag = goertzel_mag(1000.0 * h as f32);
        harm_sq += mag * mag;
    }
    let thd_db = 20.0 * (harm_sq.sqrt() / fund.max(1e-12)).max(1e-12).log10();
    assert!(
        thd_db < -40.0,
        "SoftKnee at amplitude 0.62 (k=0.6) must have THD < -40 dB, got {thd_db:.2} dB"
    );
}

#[test]
fn test_f2_5_nonlinear_fx_reported_latency_and_half_mix_no_comb_notch() {
    // 1. Check reported latency across oversample settings
    let mut sat = SaturationNode::default();
    assert_eq!(sat.latency_samples(), 2);
    sat.oversample = 0.0;
    assert_eq!(sat.latency_samples(), 0);

    let mut clip = SoftClipperNode::default();
    assert_eq!(clip.latency_samples(), 3); // default oversample = 2.0 (4x)
    clip.oversample = 0.0;
    assert_eq!(clip.latency_samples(), 0);
    clip.oversample = 1.0;
    assert_eq!(clip.latency_samples(), 2);
    clip.oversample = 3.0;
    assert_eq!(clip.latency_samples(), 4);

    let mut od = OverdriveNode::default();
    assert_eq!(od.latency_samples(), 0);
    od.oversample = 1.0;
    assert_eq!(od.latency_samples(), 2);

    let mut wf = WavefolderNode::default();
    assert_eq!(wf.latency_samples(), 2); // default oversample = 1.0 (2x)
    wf.oversample = 0.0;
    assert_eq!(wf.latency_samples(), 0);
    wf.oversample = 1.0;
    assert_eq!(wf.latency_samples(), 2);
    wf.oversample = 2.0;
    assert_eq!(wf.latency_samples(), 3);

    // 2. Measure frequency response at 1, 5, 8, 11, 12, 15 kHz for mix=0.5 vs mix=0.0 and mix=1.0
    let sr = 48_000.0_f32;
    let frames = 2048usize;
    let warmup = 512usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);

    let measure_rms = |buf: &AudioBuffer| -> f32 {
        let raw = buf.as_raw();
        let slice = &raw[warmup * 2..frames * 2];
        let sum_sq: f32 = slice.iter().step_by(2).map(|s| s * s).sum();
        (sum_sq / ((frames - warmup) as f32)).sqrt()
    };

    for &freq in &[1000.0_f32, 5000.0, 8000.0, 11000.0, 12000.0, 15000.0] {
        let make_stereo_in = |pool: &mut AudioBufferPool| -> AudioBuffer {
            let mut b = pool.get_audio_buffer(frames, 2);
            let raw = b.as_raw_mut();
            for i in 0..frames {
                let s = (TAU * freq * (i as f32) / sr).sin() * 0.1;
                raw[i * 2] = s;
                raw[i * 2 + 1] = s;
            }
            b
        };

        // SaturationNode (drive=0.0, tone=0.5, oversample=1.0)
        let mut sat_rms = [0.0_f32; 3];
        for (idx, &mix) in [0.0_f32, 0.5, 1.0].iter().enumerate() {
            let mut node = SaturationNode::default();
            let batch = DataBatch::new(vec![
                DataValue::Audio(make_stereo_in(&mut pool)),
                DataValue::Control(0.0), // drive
                DataValue::Control(mix),
                DataValue::Control(0.0), // model
                DataValue::Control(0.5), // tone
                DataValue::Control(1.0), // oversample 2x
            ]);
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            sat_rms[idx] = measure_rms(out[0].as_audio().expect("audio"));
        }
        let sat_expected = f32::midpoint(sat_rms[0], sat_rms[2]);
        let sat_diff_db = 20.0 * (sat_rms[1] / sat_expected.max(1e-12)).log10();
        assert!(
            sat_diff_db.abs() <= 1.0,
            "SaturationNode at {freq} Hz mix=0.5 comb-filtered: diff={sat_diff_db:.2} dB (rms0={}, rms05={}, rms1={})",
            sat_rms[0],
            sat_rms[1],
            sat_rms[2]
        );

        // SoftClipperNode (drive=1.0, knee=0.6, oversample=2.0 (4x))
        let mut clip_rms = [0.0_f32; 3];
        for (idx, &mix) in [0.0_f32, 0.5, 1.0].iter().enumerate() {
            let mut node = SoftClipperNode::default();
            let batch = DataBatch::new(vec![
                DataValue::Audio(make_stereo_in(&mut pool)),
                DataValue::Control(1.0), // drive
                DataValue::Control(0.6), // knee
                DataValue::Control(1.0), // threshold
                DataValue::Control(0.0), // mode
                DataValue::Control(2.0), // oversample 4x
                DataValue::Control(1.0), // post_gain
                DataValue::Control(mix),
            ]);
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            clip_rms[idx] = measure_rms(out[0].as_audio().expect("audio"));
        }
        let clip_expected = f32::midpoint(clip_rms[0], clip_rms[2]);
        let clip_diff_db = 20.0 * (clip_rms[1] / clip_expected.max(1e-12)).log10();
        assert!(
            clip_diff_db.abs() <= 1.0,
            "SoftClipperNode at {freq} Hz mix=0.5 comb-filtered: diff={clip_diff_db:.2} dB"
        );

        // OverdriveNode (drive=1.0, tone=1.0, oversample=1.0)
        let mut od_rms = [0.0_f32; 3];
        for (idx, &mix) in [0.0_f32, 0.5, 1.0].iter().enumerate() {
            let mut node = OverdriveNode::default();
            let batch = DataBatch::new(vec![
                DataValue::Audio(make_stereo_in(&mut pool)),
                DataValue::Control(1.0), // drive
                DataValue::Control(1.0), // tone
                DataValue::Control(mix),
                DataValue::Control(1.0), // oversample 2x
            ]);
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            od_rms[idx] = measure_rms(out[0].as_audio().expect("audio"));
        }
        let od_expected = f32::midpoint(od_rms[0], od_rms[2]);
        let od_diff_db = 20.0 * (od_rms[1] / od_expected.max(1e-12)).log10();
        assert!(
            od_diff_db.abs() <= 1.0,
            "OverdriveNode at {freq} Hz mix=0.5 comb-filtered: diff={od_diff_db:.2} dB"
        );

        // WavefolderNode (folds=1.0, symmetry=0.0, oversample=1.0)
        let mut wf_rms = [0.0_f32; 3];
        for (idx, &mix) in [0.0_f32, 0.5, 1.0].iter().enumerate() {
            let mut node = WavefolderNode::default();
            let batch = DataBatch::new(vec![
                DataValue::Audio(make_stereo_in(&mut pool)),
                DataValue::Control(1.0), // folds
                DataValue::Control(0.0), // symmetry
                DataValue::Control(mix),
                DataValue::Control(1.0), // oversample 2x
            ]);
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            wf_rms[idx] = measure_rms(out[0].as_audio().expect("audio"));
        }
        let wf_expected = f32::midpoint(wf_rms[0], wf_rms[2]);
        let wf_diff_db = 20.0 * (wf_rms[1] / wf_expected.max(1e-12)).log10();
        assert!(
            wf_diff_db.abs() <= 1.0,
            "WavefolderNode at {freq} Hz mix=0.5 comb-filtered: diff={wf_diff_db:.2} dB"
        );
    }
}

#[test]
fn test_f2_7_saturation_oversampled_per_sample_parameter_smoothing() {
    let sr = 48_000.0_f32;
    let block_size = 512usize;
    let num_blocks = 8usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);

    for param_to_step in ["drive", "mix", "tone"] {
        let mut node = SaturationNode::default();
        let mut out_l = Vec::with_capacity(block_size * num_blocks);

        for b in 0..num_blocks {
            let stepped = b >= 4;
            let drive = if param_to_step == "drive" {
                if stepped { 1.0 } else { 0.0 }
            } else {
                0.6
            };
            let mix = if param_to_step == "mix" {
                if stepped { 1.0 } else { 0.0 }
            } else {
                1.0
            };
            let tone = if param_to_step == "tone" {
                if stepped { 1.0 } else { 0.0 }
            } else {
                0.5
            };

            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            for i in 0..block_size {
                let sample_idx = b * block_size + i;
                let s = (TAU * 1000.0 * (sample_idx as f32) / sr).sin() * 0.5;
                raw[i * 2] = s;
                raw[i * 2 + 1] = s;
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(drive),
                DataValue::Control(mix),
                DataValue::Control(0.0), // Tape model
                DataValue::Control(tone),
                DataValue::Control(1.0), // Oversample ON (2x)
            ]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            let out_raw = out[0].as_audio().expect("audio").as_raw();
            for i in 0..block_size {
                out_l.push(out_raw[i * 2]);
            }
        }

        let boundary = 4 * block_size;
        let max_d2 = |start: usize, end: usize| -> f32 {
            let mut m = 0.0_f32;
            for i in start..end {
                let d2 = (out_l[i + 1] - 2.0 * out_l[i] + out_l[i - 1]).abs();
                m = m.max(d2);
            }
            m
        };

        let steady_d2 = max_d2(boundary + 256, boundary + 480);
        let boundary_d2 = max_d2(boundary - 64, boundary + 64);
        assert!(
            boundary_d2 <= steady_d2 * 1.5,
            "SaturationNode oversampled {param_to_step} step at block boundary caused zipper jump: boundary_d2={boundary_d2:.5}, steady_d2={steady_d2:.5}"
        );
    }
}

#[test]
fn test_f2_11_tape_effect_constant_latency_and_delay_line_continuity_across_zero_mix() {
    let mut node = TapeEffectNode {
        oversample: 0.0,
        wow_depth: 0.0,
        flutter_depth: 0.0,
        crackle: 0.0,
        ..TapeEffectNode::default()
    };
    node.mix = 0.0;
    assert_eq!(
        node.latency_samples(),
        256,
        "TapeEffectNode with oversample=0 must report 256 latency even when mix == 0.0"
    );
    node.oversample = 1.0;
    assert_eq!(
        node.latency_samples(),
        258,
        "TapeEffectNode with oversample=1 must report 258 latency even when mix == 0.0"
    );

    // Impulse train every 1000 samples across 3 blocks of 1000 frames with mix: 1.0 -> 0.0 -> 1.0
    node.oversample = 0.0;
    node.reset();
    let expected_latency = node.latency_samples() as usize;
    assert_eq!(expected_latency, 256);

    let sr = 48_000.0_f32;
    let block_frames = 1000usize;
    let mut pool = AudioBufferPool::new();
    let mut all_out_l = Vec::with_capacity(block_frames * 3);

    for (b, &mix_val) in [1.0_f32, 0.0, 1.0].iter().enumerate() {
        node.mix = mix_val;
        let mix_slice = [mix_val; 1000];
        let mut param_slices: [Option<&[f32]>; 32] = [None; 32];
        param_slices[TapeEffectNode::PARAM_IDX_MIX as usize] = Some(&mix_slice);

        let mut ctx = ProcessContext::new(sr, 2, b as u64 * block_frames as u64);
        ctx.param_slices = &param_slices;

        let mut in_buf = pool.get_audio_buffer_zeroed(block_frames, 2);
        // Impulse at frame 100 of each 1000-frame block (global samples 100, 1100, 2100)
        in_buf.as_raw_mut()[100 * 2] = 0.8;
        in_buf.as_raw_mut()[100 * 2 + 1] = 0.8;

        let batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);
        let out = node.process_buffer(batch, block_frames, &mut pool, &ctx);
        let out_raw = out[0].as_audio().expect("audio").as_raw();
        for i in 0..block_frames {
            all_out_l.push(out_raw[i * 2]);
        }
    }

    for (b, &input_impulse_idx) in [100usize, 1100, 2100].iter().enumerate() {
        let win_start = input_impulse_idx + 200;
        let win_end = input_impulse_idx + 320;
        let mut peak_idx = win_start;
        let mut peak_val = 0.0_f32;
        for (i, &v) in all_out_l[win_start..win_end].iter().enumerate() {
            if v.abs() > peak_val {
                peak_val = v.abs();
                peak_idx = win_start + i;
            }
        }
        assert!(
            peak_val > 0.2,
            "Block {b} impulse must be present in output, got peak {peak_val}"
        );
        let measured_offset = peak_idx as isize - input_impulse_idx as isize;
        assert!(
            (measured_offset - expected_latency as isize).abs() <= 1,
            "Block {b} impulse offset ({measured_offset}) must equal latency_samples ({expected_latency}) ± 1"
        );
        // Verify zero premature undelayed impulse at input_impulse_idx
        let step_at_input = (all_out_l[input_impulse_idx] - all_out_l[input_impulse_idx - 1]).abs();
        assert!(
            step_at_input < 1e-3,
            "Block {b} must not leak undelayed impulse at sample {input_impulse_idx}, got step {step_at_input}"
        );
    }
}

#[test]
fn test_f4_5_convolution_wet_dry_alignment_and_reported_latency() {
    let mut ir = vec![0.0_f32; CONV_BLOCK_SIZE];
    ir[0] = 1.0;

    let mut node = ConvolutionNode::new_with_ir(&ir);
    assert_eq!(node.latency_samples(), CONV_BLOCK_SIZE as u32);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 1, 0);
    let block_size = CONV_BLOCK_SIZE;
    let total_blocks = 4usize;
    let impulse_sample = 1000usize;

    let mut all_out = Vec::with_capacity(block_size * total_blocks);
    for b in 0..total_blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(block_size, 1);
        for i in 0..block_size {
            if b * block_size + i == impulse_sample {
                in_buf.as_raw_mut()[i] = 1.0;
            }
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5), // mix = 0.5
        ]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        all_out.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
    }

    let expected_peak_idx = impulse_sample + node.latency_samples() as usize;
    assert!(
        all_out[impulse_sample].abs() < 1e-6,
        "ConvolutionNode at mix=0.5 must not emit undelayed dry peak at sample {impulse_sample}, got {}",
        all_out[impulse_sample]
    );
    assert!(
        (all_out[expected_peak_idx] - 1.0).abs() < 1e-3,
        "ConvolutionNode at mix=0.5 with unit impulse IR must emit a single aligned 1.0 peak at {expected_peak_idx}, got {}",
        all_out[expected_peak_idx]
    );
}

#[test]
fn test_f4_6_convolution_set_ir_and_load_sample_zero_audio_thread_allocations() {
    let mut node = ConvolutionNode::default();
    node.activate(48_000.0, 512);

    let ir_1s: Vec<f32> = (0..48_000)
        .map(|i| (-4.0 * (i as f32) / 48_000.0).exp() * 0.25)
        .collect();

    let (allocs_set_ir, deallocs_set_ir) = measure_thread_allocs(|| {
        node.set_ir(&ir_1s);
    });
    assert_eq!(
        allocs_set_ir, 0,
        "ConvolutionNode::set_ir on 1s IR must perform 0 heap allocations, got {allocs_set_ir}"
    );
    assert_eq!(
        deallocs_set_ir, 0,
        "ConvolutionNode::set_ir on 1s IR must perform 0 heap deallocations, got {deallocs_set_ir}"
    );

    // Also test through AudioThreadState::process draining CommandQueue::push(AudioCommand::LoadSample)
    let mut engine_state = AudioThreadState::new(2, 48_000.0);
    engine_state.parallel_enabled = false;
    let cmd_queue = CommandQueue::new();
    let conv_id = NodeId::new();
    let mut conv_node = ConvolutionNode::default();
    conv_node.activate(48_000.0, 256);
    cmd_queue
        .push(AudioCommand::SpawnNode(conv_id, Box::new(conv_node)))
        .expect("push SpawnNode");
    cmd_queue
        .push(AudioCommand::SetMasterOutput(Some(conv_id)))
        .expect("push SetMasterOutput");
    let mut out_buf = vec![0.0_f32; 256 * 2];
    engine_state.process(&mut out_buf, None, &cmd_queue);

    let ir_arc = Arc::new(ir_1s);
    cmd_queue
        .push(AudioCommand::LoadSample {
            node_id: conv_id,
            note: 60,
            data: ir_arc,
            sample_rate: Some(48_000.0),
            channels: Some(1),
            base_bpm: None,
            layer: 0,
        })
        .expect("push LoadSample");

    let (rt_allocs, rt_deallocs) = measure_thread_allocs(|| {
        engine_state.process(&mut out_buf, None, &cmd_queue);
    });
    assert_eq!(
        rt_allocs, 0,
        "AudioThreadState::handle_command(LoadSample 1s IR) must perform 0 allocations, got {rt_allocs}"
    );
    assert_eq!(
        rt_deallocs, 0,
        "AudioThreadState::handle_command(LoadSample 1s IR) must perform 0 deallocations, got {rt_deallocs}"
    );
}

#[test]
fn test_f4_10_pitch_shifter_reported_latency_and_dry_wet_alignment() {
    let mut ps = PitchShifterNode::new();
    // Default: 44_100 Hz, 50 ms window -> 1102 samples
    assert_eq!(ps.latency_samples(), 1102);

    ps.activate(48_000.0, 512);
    // 48_000 Hz, 50 ms window -> 1200 samples
    assert_eq!(ps.latency_samples(), 1200);

    let sr = 48_000.0_f32;
    let frames = 4096usize;
    let impulse_idx = 200usize;
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let ctx = ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: ProcessingPrecision::F32,
        sample_rate: f64::from(sr),
        transport: &transport,
        delta_time: 1.0 / sr,
        channels: 1,
        node_id: NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: RenderSubsystemMask::LIVE_ALL,
    };

    for &mix in &[0.0_f32, 0.5, 1.0] {
        let mut node = PitchShifterNode::new();
        node.activate(f64::from(sr), frames);

        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
        in_buf.as_raw_mut()[impulse_idx] = 1.0;

        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),  // pitch = 0 semitones
            DataValue::Control(0.0),  // key_shift = 0
            DataValue::Control(50.0), // window_size = 50 ms
            DataValue::Control(mix),
            DataValue::Control(0.0), // formant_preserve = off
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();

        let expected_idx = impulse_idx + node.latency_samples() as usize;
        assert!(
            raw[impulse_idx].abs() < 1e-6,
            "PitchShifterNode at mix={mix} must not emit undelayed dry impulse at {impulse_idx}, got {}",
            raw[impulse_idx]
        );
        let mut peak_idx = 0usize;
        let mut peak_val = 0.0_f32;
        for (i, &s) in raw.iter().enumerate() {
            if s.abs() > peak_val {
                peak_val = s.abs();
                peak_idx = i;
            }
        }
        assert!(
            (peak_idx as isize - expected_idx as isize).abs() <= 2,
            "PitchShifterNode at mix={mix} impulse lag ({peak_idx}) must match impulse_idx + latency_samples ({expected_idx}) within ±2 samples"
        );
        assert!(
            (peak_val - 1.0).abs() < 1e-3,
            "PitchShifterNode at mix={mix}, pitch=0 must preserve aligned impulse amplitude 1.0, got {peak_val}"
        );
    }
}
