use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};

use rtrb::RingBuffer;
use tonband::{
    MAX_VISUAL_STEMS, NodeSubsystemRole, VideoOutNode, VisualFrameUniforms,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
};

struct VideoTestAllocator;

static RT_ALLOCS: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACK_RT: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations on tracked threads.
unsafe impl GlobalAlloc for VideoTestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_RT.try_with(Cell::get).is_ok_and(|tracked| tracked) {
            RT_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards directly to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACK_RT.try_with(Cell::get).is_ok_and(|tracked| tracked) {
            RT_DEALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards directly to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: VideoTestAllocator = VideoTestAllocator;

#[test]
fn test_video_out_node_zero_heap_allocations_under_tracking_allocator() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(128);

    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(64);
    let mut node = VideoOutNode::new(Some(prod));
    assert_eq!(node.subsystem_role(), NodeSubsystemRole::VideoSink);

    let frames = 128;
    let channels = 2;
    let sample_rate = 48_000.0;
    let transport = Transport {
        bpm: 128.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate,
        channels,
        transport: &transport,
        delta_time: frames as f32 / sample_rate as f32,
        ..ProcessContext::default()
    };

    // Pre-warm one block so the pool has buffers of exact size (128 * 2) ready in its free list.
    {
        let mut warm_inputs = pool.get_data_batch(18);
        let mut master_buf = pool.get_audio_buffer(frames, channels);
        for (i, s) in master_buf.as_raw_mut().iter_mut().enumerate() {
            *s = ((i as f32) * 0.05).sin() * 0.5;
        }
        warm_inputs.push(DataValue::Audio(master_buf));
        for stem_idx in 0..MAX_VISUAL_STEMS {
            let mut stem_buf = pool.get_audio_buffer(frames, channels);
            for (i, s) in stem_buf.as_raw_mut().iter_mut().enumerate() {
                *s = ((i as f32) * 0.02 * ((stem_idx + 1) as f32)).cos() * 0.4;
            }
            warm_inputs.push(DataValue::Audio(stem_buf));
        }
        // 9 control inputs: fps, width, height, bloom, kaleidoscope, reactivity, palette, camera_shake, zoom, rotation
        warm_inputs.push(DataValue::Control(60.0));
        warm_inputs.push(DataValue::Control(1920.0));
        warm_inputs.push(DataValue::Control(1080.0));
        warm_inputs.push(DataValue::Control(0.9));
        warm_inputs.push(DataValue::Control(6.0));
        warm_inputs.push(DataValue::Control(1.5));
        warm_inputs.push(DataValue::Control(2.0));
        warm_inputs.push(DataValue::Control(0.35));
        warm_inputs.push(DataValue::Control(1.2));
        warm_inputs.push(DataValue::Control(0.5));

        let out = node.process_buffer(warm_inputs, frames, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
        while cons.pop().is_ok() {}
    }

    // Pre-populate source template buffers outside the allocation-tracked loop?
    // Even better: allocate from `pool` inside the tracked region and recycle back to `pool` every block!
    RT_ALLOCS.store(0, Ordering::SeqCst);
    RT_DEALLOCS.store(0, Ordering::SeqCst);
    let mut received_packets = 0usize;
    let mut last_packet = VisualFrameUniforms::default();

    TRACK_RT.with(|c| c.set(true));
    for block_idx in 0..10_000usize {
        let mut inputs: DataBatch = pool.get_data_batch(19);
        let mut master_buf = pool.get_audio_buffer(frames, channels);
        let phase_base = (block_idx * frames) as f32 * 0.05;
        for f in 0..frames {
            let l = libm::sinf(phase_base + f as f32 * 0.05) * 0.75;
            let r = libm::cosf(phase_base + f as f32 * 0.05) * 0.75;
            let raw = master_buf.as_raw_mut();
            raw[f * 2] = l;
            raw[f * 2 + 1] = r;
        }
        inputs.push(DataValue::Audio(master_buf));

        for stem_idx in 0..MAX_VISUAL_STEMS {
            let mut stem_buf = pool.get_audio_buffer(frames, channels);
            let amp = 0.1 * ((stem_idx + 1) as f32);
            stem_buf.as_raw_mut().fill(amp);
            inputs.push(DataValue::Audio(stem_buf));
        }

        inputs.push(DataValue::Control(60.0));
        inputs.push(DataValue::Control(1920.0));
        inputs.push(DataValue::Control(1080.0));
        inputs.push(DataValue::Control(1.1));
        inputs.push(DataValue::Control(8.0));
        inputs.push(DataValue::Control(1.75));
        inputs.push(DataValue::Control(3.0));
        inputs.push(DataValue::Control(0.4));
        inputs.push(DataValue::Control(1.25));
        inputs.push(DataValue::Control(0.75));

        let out_batch = node.process_buffer(inputs, frames, &mut pool, &ctx);
        out_batch.return_to_pool(&mut pool);

        while let Ok(pkt) = cons.pop() {
            received_packets += 1;
            last_packet = pkt;
        }
    }
    TRACK_RT.with(|c| c.set(false));

    let allocs = RT_ALLOCS.load(Ordering::SeqCst);
    let deallocs = RT_DEALLOCS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "VideoOutNode must perform 0 heap allocations across 10,000 blocks, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "VideoOutNode must perform 0 heap deallocations across 10,000 blocks, got {deallocs}"
    );
    assert!(
        received_packets >= 1599,
        "Expected ~1600 video frames across 10,000 blocks at 48kHz/60fps, got {received_packets}"
    );

    // Verify extracted features are populated and non-zero
    assert_eq!(last_packet.resolution, [1920, 1080]);
    assert!((last_packet.fps - 60.0).abs() < 1e-5);
    assert_eq!(last_packet.palette_id, 3);
    assert!(last_packet.master_rms[0] > 0.4 && last_packet.master_rms[1] > 0.4);
    assert!(last_packet.master_peak[0] > 0.7 && last_packet.master_peak[1] > 0.7);
    assert!(last_packet.spectral_centroid_hz > 50.0);
    assert!((last_packet.shader_params[0] - 1.1).abs() < 1e-5);
    assert!((last_packet.shader_params[1] - 8.0).abs() < 1e-5);
    assert!((last_packet.shader_params[2] - 1.75).abs() < 1e-5);
    for (stem_idx, stem) in last_packet.stems.iter().enumerate() {
        let expected_amp = 0.1 * ((stem_idx + 1) as f32);
        assert!(
            (stem.rms - expected_amp).abs() < 0.02,
            "Stem {stem_idx} RMS mismatch: expected ~{expected_amp}, got {}",
            stem.rms
        );
    }
    assert!(
        last_packet.spectrum_bins.iter().any(|&b| b > 0.1),
        "Expected non-zero FFT spectrum bins"
    );
    assert!(
        last_packet
            .scope_xy
            .iter()
            .any(|xy| xy[0].abs() > 0.1 || xy[1].abs() > 0.1),
        "Expected non-zero stereo XY scope samples"
    );
}

#[test]
fn test_video_out_fractional_frame_cadence_zero_drift() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(32);

    let cases: &[(f64, f32, u32)] = &[
        (44_100.0, 60.0, 216_000),
        (48_000.0, 60.0, 216_000),
        (48_000.0, 59.94, 215_784),
    ];

    let block_frames = 4096usize;
    let channels = 2usize;

    for &(sample_rate, fps, expected_frames) in cases {
        let mut node = VideoOutNode::new(None);
        let transport = Transport {
            bpm: 120.0,
            playing: true,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            sample_rate,
            channels,
            transport: &transport,
            delta_time: block_frames as f32 / sample_rate as f32,
            ..ProcessContext::default()
        };

        let total_samples = (sample_rate * 3600.0) as usize;
        let mut processed = 0usize;
        let mut reusable_buf = Some(pool.get_audio_buffer_zeroed(block_frames, channels));

        while processed < total_samples {
            let chunk = block_frames.min(total_samples - processed);
            let mut inputs = pool.get_data_batch(10);
            let silent_buf = if chunk == block_frames {
                reusable_buf
                    .take()
                    .unwrap_or_else(|| pool.get_audio_buffer_zeroed(chunk, channels))
            } else {
                pool.get_audio_buffer_zeroed(chunk, channels)
            };
            inputs.push(DataValue::Audio(silent_buf));
            for _ in 0..MAX_VISUAL_STEMS {
                inputs.push(DataValue::None);
            }
            inputs.push(DataValue::Control(fps));

            let mut out = node.process_buffer(inputs, chunk, &mut pool, &ctx);
            if chunk == block_frames
                && let Some(DataValue::Audio(buf)) = out.pop()
            {
                reusable_buf = Some(buf);
            }
            out.return_to_pool(&mut pool);
            processed += chunk;
        }
        if let Some(buf) = reusable_buf {
            buf.recycle(&mut pool);
        }

        assert_eq!(
            node.emitted_frames(),
            expected_frames,
            "1-hour cadence mismatch at sr={sample_rate}, fps={fps}: expected {expected_frames}, got {}",
            node.emitted_frames()
        );
    }
}

#[test]
fn test_video_out_all_sixteen_shader_params_and_smoothed_fft_envelope_invariants() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(32);

    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(64);
    let mut node = VideoOutNode::new(Some(prod));

    let frames = 800usize; // 1 frame @ 48kHz / 60fps
    let channels = 2usize;
    let sample_rate = 48_000.0;
    let transport = Transport {
        bpm: 120.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate,
        channels,
        transport: &transport,
        delta_time: frames as f32 / sample_rate as f32,
        ..ProcessContext::default()
    };

    // Push 3 loud blocks followed by 4 silent blocks to verify smooth exponential attack/decay
    // on both `smoothed_bins` (0.42/0.14) and `StemFollowerState` (0.70*fast + 0.30*slow).
    let mut emitted = Vec::new();
    for step in 0..7usize {
        let is_loud = step < 3;
        let mut inputs = pool.get_data_batch(28);
        let mut master_buf = pool.get_audio_buffer_zeroed(frames, channels);
        if is_loud {
            for f in 0..frames {
                let s = libm::sinf((f as f32) * 0.12) * 0.85;
                master_buf.as_raw_mut()[f * 2] = s;
                master_buf.as_raw_mut()[f * 2 + 1] = s;
            }
        }
        inputs.push(DataValue::Audio(master_buf));

        // 8 stems: kick loud during steps 0..3, silent during steps 3..7
        for stem_idx in 0..MAX_VISUAL_STEMS {
            if stem_idx == 0 && is_loud {
                let mut kick_buf = pool.get_audio_buffer_zeroed(frames, channels);
                kick_buf.as_raw_mut().fill(0.9);
                inputs.push(DataValue::Audio(kick_buf));
            } else {
                inputs.push(DataValue::None);
            }
        }

        // Control ports: fps, width, height + 20 shader_params (including palette)
        inputs.push(DataValue::Control(60.0)); // fps
        inputs.push(DataValue::Control(1280.0)); // width
        inputs.push(DataValue::Control(720.0)); // height
        inputs.push(DataValue::Control(1.45)); // [0] bloom
        inputs.push(DataValue::Control(12.0)); // [1] kaleidoscope
        inputs.push(DataValue::Control(2.25)); // [2] reactivity
        inputs.push(DataValue::Control(14.0)); // palette (SolarEclipse)
        inputs.push(DataValue::Control(0.65)); // [3] camera_shake
        inputs.push(DataValue::Control(1.85)); // [4] zoom
        inputs.push(DataValue::Control(-0.42)); // [5] rotation
        inputs.push(DataValue::Control(6.0)); // [6] spectrum_mode (BottomFlame)
        inputs.push(DataValue::Control(5.0)); // [7] scope_mode (CircularHalo)
        inputs.push(DataValue::Control(3.0)); // [8] color_theme (SolarGold)
        inputs.push(DataValue::Control(-0.35)); // [9] hue_shift
        inputs.push(DataValue::Control(0.75)); // [10] aberration
        inputs.push(DataValue::Control(0.80)); // [11] vignette
        inputs.push(DataValue::Control(3.0)); // [12] mirror_mode (Quad)
        inputs.push(DataValue::Control(0.70)); // [13] speed
        inputs.push(DataValue::Control(1.30)); // [14] contrast
        inputs.push(DataValue::Control(0.25)); // [15] strobe
        inputs.push(DataValue::Control(0.60)); // [16] morph
        inputs.push(DataValue::Control(15.0)); // [17] target_scene (LotusZenGarden)
        inputs.push(DataValue::Control(0.40)); // [18] scene_mix
        inputs.push(DataValue::Control(3.0)); // [19] transition_mode (Vortex)

        let out = node.process_buffer(inputs, frames, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
        while let Ok(pkt) = cons.pop() {
            emitted.push(pkt);
        }
    }

    assert_eq!(
        emitted.len(),
        7,
        "Expected 1 frame emitted per 800-sample block at 48kHz/60fps"
    );
    let loud_pkt = &emitted[2];
    assert_eq!(loud_pkt.palette_id, 14);
    let expected_shader_params: [f32; 20] = [
        1.45, 12.0, 2.25, 0.65, 1.85, -0.42, 6.0, 5.0, 3.0, -0.35, 0.75, 0.80, 3.0, 0.70, 1.30,
        0.25, 0.60, 15.0, 0.40, 3.0,
    ];
    for (idx, (&actual, &expected)) in loud_pkt
        .shader_params
        .iter()
        .zip(&expected_shader_params)
        .enumerate()
    {
        assert!(
            (actual - expected).abs() < 1e-5,
            "shader_params[{idx}] mismatch: expected {expected}, got {actual}"
        );
    }

    // Verify smooth, non-abrupt stem envelope and FFT spectrum bin release across silent steps 3..7
    let env_peak = emitted[2].stems[0].envelope;
    let env_decay_1 = emitted[3].stems[0].envelope;
    let env_decay_2 = emitted[4].stems[0].envelope;
    let env_decay_3 = emitted[5].stems[0].envelope;
    assert!(
        env_peak > env_decay_1 && env_decay_1 > env_decay_2 && env_decay_2 > env_decay_3,
        "Stem envelope must decay smoothly and monotonically after note release: {env_peak:.4} -> {env_decay_1:.4} -> {env_decay_2:.4} -> {env_decay_3:.4}"
    );
    assert!(
        env_decay_2 > 0.05,
        "Dual-stage stem envelope (0.70*fast + 0.30*slow) must retain musical sustain rather than dropping to 0 immediately: {env_decay_2:.4}"
    );

    let bin_max_loud = emitted[2]
        .spectrum_bins
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    let bin_max_decay = emitted[3]
        .spectrum_bins
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    assert!(
        bin_max_loud > bin_max_decay && bin_max_decay > 0.05,
        "Smoothed FFT spectrum bins must decay smoothly without abrupt 1-frame dropouts: {bin_max_loud:.4} -> {bin_max_decay:.4}"
    );
}

#[test]
fn test_video_out_automatic_step_scene_transition_slewing() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(32);

    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(32);
    let mut node = VideoOutNode::new(Some(prod));
    let sample_rate = 48_000.0;
    let frames = 800usize; // 1 frame per block at 60 FPS (120 BPM => 0.03333 beats per frame, so let's use BPM 900.0 => 0.25 beats per frame)
    let channels = 2usize;
    let transport = Transport {
        bpm: 900.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate,
        channels,
        transport: &transport,
        delta_time: frames as f32 / sample_rate as f32,
        ..ProcessContext::default()
    };

    let mut emitted = Vec::new();
    for step in 0..8usize {
        let mut inputs = pool.get_data_batch(32);
        let master_buf = pool.get_audio_buffer_zeroed(frames, channels);
        inputs.push(DataValue::Audio(master_buf));
        for _ in 0..MAX_VISUAL_STEMS {
            inputs.push(DataValue::None);
        }
        inputs.push(DataValue::Control(60.0)); // fps
        inputs.push(DataValue::Control(1280.0)); // width
        inputs.push(DataValue::Control(720.0)); // height
        inputs.push(DataValue::Control(0.45)); // [0] bloom
        inputs.push(DataValue::Control(1.0)); // [1] kaleidoscope
        inputs.push(DataValue::Control(1.0)); // [2] reactivity
        // Step palette from 8 (SynthwaveCanyon) to 14 (SolarEclipse) at step 1
        let palette = if step == 0 { 8.0 } else { 14.0 };
        inputs.push(DataValue::Control(palette));

        let out = node.process_buffer(inputs, frames, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
        while let Ok(pkt) = cons.pop() {
            emitted.push(pkt);
        }
    }

    assert_eq!(emitted.len(), 8);
    // Frame 0: steady state on scene 8
    assert_eq!(emitted[0].palette_id, 8);
    assert!(emitted[0].shader_params[18].abs() < 1e-5);

    // Frames 1..6: automatic quintic-smoothstep transition from scene 8 -> target_scene 14
    for pkt in &emitted[1..6] {
        assert_eq!(
            pkt.palette_id, 8,
            "During auto-slew, source palette_id remains 8 while target_scene is 14"
        );
        assert_eq!(pkt.shader_params[17].round() as u32, 14);
        assert!(
            pkt.shader_params[18] > 0.0 && pkt.shader_params[18] < 1.0,
            "Expected intermediate scene_mix in (0, 1), got {}",
            pkt.shader_params[18]
        );
    }
    assert!(
        emitted[1].shader_params[18] < emitted[3].shader_params[18]
            && emitted[3].shader_params[18] < emitted[5].shader_params[18],
        "Auto-slew scene_mix must increase monotonically"
    );

    // Frames 6..8 (after 1.5 beats have elapsed): transition completes and promotes palette_id to 14
    assert_eq!(emitted[6].palette_id, 14);
    assert!(emitted[6].shader_params[18].abs() < 1e-5);
    assert_eq!(emitted[7].palette_id, 14);
    assert!(emitted[7].shader_params[18].abs() < 1e-5);
}
