//! Self-contained parity, resampling, oversampling, and strict zero-RT-allocation tests
//! for [`tonband::modules::neural_amp::NeuralAmpNode`].

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use tonband::{
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
    modules::neural_amp::{NamDspModel, NamLoadedMessage, NeuralAmpNode},
};

struct CountingAlloc;

static TRACKING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to `std::alloc::System` with relaxed atomic counters.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards exact layout to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACKING.load(Ordering::Relaxed) {
            DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards exact ptr and layout to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

const MINI_WAVENET_NAM: &str = r#"{
    "version": "0.7.0",
    "sample_rate": 48000,
    "metadata": {
        "name": "Synthetic Clean Amp",
        "gear_type": "amp",
        "tone_type": "clean",
        "loudness": -18.0,
        "input_level_dbu": 12.0,
        "output_level_dbu": 12.0
    },
    "architecture": "WaveNet",
    "config": {
        "head_scale": 1.0,
        "layers": [
            {
                "input_size": 1,
                "condition_size": 1,
                "channels": 2,
                "bottleneck": 2,
                "kernel_size": 2,
                "dilations": [1, 2],
                "activation": "Tanh",
                "gating_mode": "gated",
                "secondary_activation": "Sigmoid",
                "head": {
                    "out_channels": 1,
                    "kernel_size": 1,
                    "bias": true
                }
            }
        ]
    },
    "weights": [
        0.8, -0.5,
        0.3, 0.4, -0.2, 0.5, 0.25, -0.35, 0.4, 0.15,
        -0.1, 0.2, 0.3, -0.25, 0.2, 0.1, -0.15, 0.35,
        0.01, -0.02, 0.03, 0.0,
        0.5, -0.3, 0.2, 0.4,
        0.4, -0.2, 0.1, 0.3,
        0.0, 0.01,
        0.2, -0.15, 0.35, 0.1, -0.25, 0.3, 0.15, -0.2,
        0.3, 0.25, -0.1, 0.4, -0.2, 0.15, 0.25, 0.1,
        0.02, -0.01, 0.0, 0.01,
        0.3, 0.2, -0.15, 0.25,
        0.25, 0.1, -0.2, 0.35,
        -0.01, 0.02,
        0.6, -0.4, 0.0,
        0.5
    ]
}"#;

#[test]
fn neural_amp_zero_rt_alloc_across_oversampling_dual_mono_and_resampling() {
    for &(host_sr, os_step, stereo_mode) in &[
        (48_000.0, 0.0, 0.0),
        (48_000.0, 1.0, 0.0),
        (48_000.0, 2.0, 1.0),
        (44_100.0, 0.0, 1.0),
        (96_000.0, 1.0, 0.0),
    ] {
        let mut node = NeuralAmpNode::default();
        node.activate(host_sr, 128);
        let msg = NamLoadedMessage::compile_from_json(
            Some(String::from("models/clean.nam")),
            MINI_WAVENET_NAM,
            host_sr,
            128,
        )
        .expect("compile mini wavenet");
        let swap_msg = NamLoadedMessage::compile_from_json(
            Some(String::from("models/clean_v2.nam")),
            MINI_WAVENET_NAM,
            host_sr,
            128,
        )
        .expect("compile swap mini wavenet");
        node.handle_message(GraphMessage::Custom(msg));
        node.set_parameter("oversample", DataValue::Control(os_step));
        node.set_parameter("stereo_mode", DataValue::Control(stereo_mode));
        node.set_parameter("bass", DataValue::Control(2.0));
        node.set_parameter("mid", DataValue::Control(-1.5));
        node.set_parameter("treble", DataValue::Control(1.0));
        node.set_parameter("gate", DataValue::Control(-65.0));

        let mut pool = AudioBufferPool::new();
        let transport = Transport::default();
        let mut ctx = ProcessContext::new(host_sr as f32, 2, 0);
        ctx.transport = &transport;

        // Warm pool buffers outside RT tracking.
        let warm = pool.get_audio_buffer_zeroed(128, 2);
        pool.return_audio_buffer(warm);
        let warm2 = pool.get_audio_buffer_zeroed(128, 2);
        pool.return_audio_buffer(warm2);

        let mut in_buf = pool.get_audio_buffer_zeroed(128, 2);
        for i in 0..128 {
            let phase = (i as f32) * 0.08;
            in_buf.as_raw_mut()[i * 2] = 0.4 * phase.sin();
            in_buf.as_raw_mut()[i * 2 + 1] = -0.35 * phase.cos();
        }
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);

        ALLOC_COUNT.store(0, Ordering::SeqCst);
        DEALLOC_COUNT.store(0, Ordering::SeqCst);
        TRACKING.store(true, Ordering::SeqCst);

        let out_batch = node.process_buffer(batch, 128, &mut pool, &ctx);
        node.handle_message(GraphMessage::Custom(swap_msg));

        TRACKING.store(false, Ordering::SeqCst);
        let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
        let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);
        assert_eq!(
            (allocs, deallocs),
            (0, 0),
            "RT heap activity detected at sr={host_sr}, os={os_step}, stereo={stereo_mode}"
        );

        let mut items = out_batch.into_inner();
        let Some(DataValue::Audio(out_audio)) = items.pop() else {
            panic!("expected audio output");
        };
        assert!(
            out_audio.as_raw().iter().all(|s| s.is_finite()),
            "non-finite output at sr={host_sr}"
        );
        if (host_sr - 48_000.0).abs() < 0.1 {
            assert_eq!(node.latency_samples(), 0);
            assert!(
                out_audio.as_raw().iter().any(|s| s.abs() > 1.0e-4),
                "expected non-silent output at 48 kHz"
            );
        } else {
            assert!(node.latency_samples() > 0);
        }
        pool.return_audio_buffer(out_audio);
    }
}

#[test]
fn linear_model_arbitrary_sample_rate_resampling_preserves_dc_gain() {
    let json = r#"{
        "version": "0.5.4",
        "sample_rate": 48000,
        "architecture": "Linear",
        "config": { "receptive_field": 4, "bias": false },
        "weights": [0.25, 0.25, 0.25, 0.25]
    }"#;
    let mut model = NamDspModel::from_json_str(json, 64).expect("parse linear");
    assert!(model.supports_arbitrary_sample_rate());
    model.prepare_and_prewarm(96_000.0, 64);

    let input = [1.0_f32; 64];
    let mut output = [0.0_f32; 64];
    model.process_mono(&input, &mut output);
    assert!(
        (output[63] - 1.0).abs() < 0.05,
        "resampled unity FIR DC gain should remain ~1.0, got {}",
        output[63]
    );
}
