#![cfg(all(feature = "all_modules", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use fast_rands::Rand;
use tonband::{
    AudioBufferPool, AudioCommand, DataBatch, DataValue, GraphNode, NodeId, ProcessContext,
    TripleBufferConsumer,
    commands::RenderWire,
    cycle_trace::{self, CYCLE_RING_SLOTS, TRACE_POINT_COUNT, TracePoint},
    dsp::{
        DelayLine,
        delay::DEFAULT_PDC_CROSSFADE_SAMPLES,
        denormal::ScopedFlushDenormal,
        mtdm::{
            HELPER_AMPLITUDE, Mtdm, MtdmResolveError, MtdmStatus, REFERENCE_AMPLITUDE, TONE_STEP,
        },
    },
    engine::{AudioThreadPool, AudioThreadState, CommandReceiver, ScopedAudioHotLoopGuard},
    graph::{ExecutionUnit, GraphMessage},
    modules::{
        external_hardware_fx::ExternalHardwareFxNode, hardware_ping::HardwarePingNode,
        mixer::MixerNode, oscillator::OscillatorNode,
    },
    triple_buffer,
};

struct PerThreadTrackingAllocator;

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `System` while tracking per-thread allocation counts
// in thread-local `Cell`s (no re-entrant allocations on the tracked path).
unsafe impl GlobalAlloc for PerThreadTrackingAllocator {
    // SAFETY: Upholds `GlobalAlloc::alloc` by delegating straight to `System::alloc`.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            let _recorded = match THREAD_ALLOC_COUNT.try_with(|c| c.set(c.get() + 1)) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Valid delegation to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: Upholds `GlobalAlloc::dealloc` by delegating straight to `System::dealloc`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Valid delegation to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_TRACKER: PerThreadTrackingAllocator = PerThreadTrackingAllocator;

static POOL_AND_TRACE_LOCK: Mutex<()> = Mutex::new(());

struct AllocGuard;

impl AllocGuard {
    fn start() -> Self {
        THREAD_ALLOC_COUNT.with(|c| c.set(0));
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self
    }

    fn count() -> usize {
        THREAD_ALLOC_COUNT.with(Cell::get)
    }
}

impl Drop for AllocGuard {
    fn drop(&mut self) {
        TRACK_THIS_THREAD.with(|c| c.set(false));
    }
}

struct PoolExpansionGuard;

impl PoolExpansionGuard {
    fn disable() -> Self {
        tonband::buffer_pool::set_allow_pool_expansion(false);
        Self
    }
}

impl Drop for PoolExpansionGuard {
    fn drop(&mut self) {
        tonband::buffer_pool::set_allow_pool_expansion(true);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MultiFieldTelemetry {
    seq: u64,
    peak_bits: u32,
    lufs_bits: u32,
    checksum: u64,
}

impl MultiFieldTelemetry {
    const fn from_seq(seq: u64) -> Self {
        let peak_bits = (seq.wrapping_mul(2_654_435_761) & 0xFFFF_FFFF) as u32;
        let lufs_bits = (seq.wrapping_mul(40_503) ^ 0x5A5A_A5A5) as u32;
        let checksum = seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((peak_bits as u64) << 32)
            ^ (lufs_bits as u64);
        Self {
            seq,
            peak_bits,
            lufs_bits,
            checksum,
        }
    }

    const fn is_consistent(&self) -> bool {
        let expected = Self::from_seq(self.seq);
        self.peak_bits == expected.peak_bits
            && self.lufs_bits == expected.lufs_bits
            && self.checksum == expected.checksum
    }
}

fn synthesize_fractional_delayed(total_frames: usize, delay_frames: f64, gain: f32) -> Vec<f32> {
    const PHASE_STEPS: f64 = 65_536.0;
    let mut out = vec![0.0_f32; total_frames];
    for (idx, sample) in out.iter_mut().enumerate() {
        let src = (idx as f64) - delay_frames;
        if src < 0.0 {
            continue;
        }
        let mut sum = 0.0_f64;
        for (tone_idx, &step) in TONE_STEP.iter().enumerate() {
            let turns = (src * f64::from(step)) / PHASE_STEPS;
            let phase = (turns - libm::floor(turns)) * core::f64::consts::TAU;
            let amp = if tone_idx == 0 {
                f64::from(REFERENCE_AMPLITUDE)
            } else {
                f64::from(HELPER_AMPLITUDE)
            };
            sum += amp * -libm::sin(phase);
        }
        *sample = (sum as f32) * gain;
    }
    out
}

struct EmptyCmdReceiver;

impl CommandReceiver for EmptyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_triple_buffer_concurrent_monotonicity_zero_tearing_reuse_and_shared_clone() {
    const TOTAL_WRITES: u64 = 40_000;

    // 1. Concurrent producer / exclusive consumer monotonicity + zero tearing.
    let (mut producer, mut consumer) = triple_buffer(MultiFieldTelemetry::from_seq(0));
    let done = Arc::new(AtomicBool::new(false));
    let done_p = Arc::clone(&done);

    let producer_thread = thread::spawn(move || {
        for seq in 1..=TOTAL_WRITES {
            *producer.write_buffer() = MultiFieldTelemetry::from_seq(seq);
            producer.publish();
        }
        done_p.store(true, Ordering::Release);
    });

    let mut last_seq = 0u64;
    while !done.load(Ordering::Acquire) {
        if consumer.refresh() {
            let snap = consumer.read_buffer();
            assert!(snap.is_consistent(), "Torn snapshot detected: {snap:?}");
            assert!(
                snap.seq >= last_seq,
                "Non-monotonic sequence: {} < {last_seq}",
                snap.seq
            );
            last_seq = snap.seq;
        }
    }
    while consumer.refresh() {
        let snap = consumer.read_buffer();
        assert!(snap.is_consistent(), "Torn snapshot detected: {snap:?}");
        assert!(snap.seq >= last_seq);
        last_seq = snap.seq;
    }
    match producer_thread.join() {
        Ok(()) => {}
        Err(err) => panic!("TripleBuffer producer panicked: {err:?}"),
    }
    assert_eq!(last_seq, TOTAL_WRITES);

    // 2. Concurrent shared readers calling `read_latest_clone` via `Arc<TripleBufferConsumer>`.
    let (mut shared_prod, shared_cons) = triple_buffer(MultiFieldTelemetry::from_seq(0));
    let shared_cons = Arc::new(shared_cons);
    let shared_done = Arc::new(AtomicBool::new(false));

    let reader_a = {
        let cons: Arc<TripleBufferConsumer<MultiFieldTelemetry>> = Arc::clone(&shared_cons);
        let flag = Arc::clone(&shared_done);
        thread::spawn(move || {
            let mut seen = 0usize;
            while !flag.load(Ordering::Acquire) {
                if let Some(snap) = cons.read_latest_clone() {
                    assert!(snap.is_consistent(), "Shared reader A saw tear: {snap:?}");
                    seen += 1;
                }
            }
            seen
        })
    };
    let reader_b = {
        let cons = Arc::clone(&shared_cons);
        let flag = Arc::clone(&shared_done);
        thread::spawn(move || {
            let mut seen = 0usize;
            while !flag.load(Ordering::Acquire) {
                if let Some(snap) = cons.read_latest_clone() {
                    assert!(snap.is_consistent(), "Shared reader B saw tear: {snap:?}");
                    seen += 1;
                }
            }
            seen
        })
    };
    for seq in 1..=10_000u64 {
        *shared_prod.write_buffer() = MultiFieldTelemetry::from_seq(seq);
        shared_prod.publish();
    }
    shared_done.store(true, Ordering::Release);
    let _seen_a = match reader_a.join() {
        Ok(n) => n,
        Err(err) => panic!("Reader A panicked: {err:?}"),
    };
    let _seen_b = match reader_b.join() {
        Ok(n) => n,
        Err(err) => panic!("Reader B panicked: {err:?}"),
    };

    // 3. In-place buffer reuse and zero allocations on publish/refresh hot path.
    // Pre-populate 16 elements so `Vec::clone` preserves backing capacity in all 3 slots.
    let (mut vec_prod, mut vec_cons) = triple_buffer(vec![0u32; 16]);
    let _alloc_guard = AllocGuard::start();
    for step in 0..64u32 {
        let buf = vec_prod.write_buffer();
        buf.clear();
        buf.push(step);
        buf.push(step + 1);
        vec_prod.publish();
        assert!(vec_cons.refresh());
        assert_eq!(vec_cons.read_buffer().as_slice(), &[step, step + 1]);
    }
    assert_eq!(
        AllocGuard::count(),
        0,
        "TripleBuffer publish/refresh must perform 0 heap allocations"
    );
}

#[test]
fn test_cycle_trace_disabled_enabled_plugin_wait_histograms_and_wraparound() {
    let _lock = POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");

    // 1. Disabled zero-cost path.
    cycle_trace::set_enabled_for_test(false);
    cycle_trace::reset();
    assert!(!cycle_trace::enabled());
    {
        let _alloc_guard = AllocGuard::start();
        assert_eq!(cycle_trace::begin_cycle(), 0);
        cycle_trace::mark(TracePoint::CallbackStart);
        let guard = cycle_trace::plugin_wait();
        drop(guard);
        cycle_trace::mark(TracePoint::CallbackEnd);
        assert_eq!(AllocGuard::count(), 0);
    }
    let disabled_snap = cycle_trace::snapshot_histograms();
    assert_eq!(disabled_snap.total_cycles, 0);
    assert_eq!(disabled_snap.total_callback.samples, 0);

    // 2. Enabled path: zero allocations after prewarm + all 8 TracePoints + RAII PluginWaitGuard.
    cycle_trace::set_enabled_for_test(true);
    cycle_trace::reset();

    let seq1 = {
        let _alloc_guard = AllocGuard::start();
        let seq = cycle_trace::begin_cycle();
        cycle_trace::mark(TracePoint::CallbackStart);
        cycle_trace::mark(TracePoint::CmdDrainEnd);
        cycle_trace::mark(TracePoint::TopologySwapEnd);
        cycle_trace::mark(TracePoint::ModulationEnd);
        {
            let _wait = cycle_trace::plugin_wait();
            thread::sleep(Duration::from_micros(150));
        }
        cycle_trace::mark(TracePoint::DspGraphEnd);
        cycle_trace::mark(TracePoint::ParallelWaitEnd);
        cycle_trace::mark(TracePoint::OutputMixEnd);
        cycle_trace::mark(TracePoint::CallbackEnd);
        assert_eq!(
            AllocGuard::count(),
            0,
            "Enabled cycle_trace hot path must allocate 0 bytes"
        );
        seq
    };
    assert_eq!(seq1, 1);

    let slot1 = cycle_trace::slot_snapshot(seq1).expect("cycle 1 slot should exist");
    for idx in 0..TRACE_POINT_COUNT {
        assert!(slot1.points_ns[idx] > 0, "point {idx} must be stamped");
        if idx > 0 {
            assert!(slot1.points_ns[idx] >= slot1.points_ns[idx - 1]);
        }
    }
    assert!(
        slot1.plugin_wait_ns >= 50_000,
        "plugin_wait_ns too small: {}",
        slot1.plugin_wait_ns
    );

    // 3. Ring wraparound (> 1024 cycles) and histogram percentile monotonicity.
    let extra_cycles = (CYCLE_RING_SLOTS as u64) + 50;
    for _ in 0..extra_cycles {
        let seq = cycle_trace::begin_cycle();
        assert!(seq > 1);
        cycle_trace::mark(TracePoint::CallbackStart);
        cycle_trace::mark(TracePoint::ModulationEnd);
        cycle_trace::mark(TracePoint::DspGraphEnd);
        cycle_trace::mark(TracePoint::ParallelWaitEnd);
        cycle_trace::mark(TracePoint::CallbackEnd);
    }
    let total = 1 + extra_cycles;
    assert_eq!(
        cycle_trace::slot_snapshot(1),
        None,
        "Cycle 1 must be overwritten after > 1024 cycles"
    );
    let latest_slot = cycle_trace::slot_snapshot(total).expect("latest cycle slot must exist");
    assert_eq!(latest_slot.seq, total);

    let snap = cycle_trace::snapshot_histograms();
    assert_eq!(snap.total_cycles, total);
    assert_eq!(snap.total_callback.samples, total as usize);
    assert_eq!(snap.dsp_graph.samples, total as usize);
    assert_eq!(snap.parallel_wait.samples, total as usize);
    assert_eq!(snap.plugin_wait.samples, 1);
    assert!(snap.total_callback.min_ns <= snap.total_callback.p50_ns);
    assert!(snap.total_callback.p50_ns <= snap.total_callback.p95_ns);
    assert!(snap.total_callback.p95_ns <= snap.total_callback.max_ns);

    cycle_trace::set_enabled_for_test(false);
    cycle_trace::reset();
}

#[test]
fn test_mtdm_subsample_polarity_attenuation_noise_and_silence() {
    const SR: f32 = 48_000.0;
    const SR_USIZE: usize = 48_000;

    // 1. Sub-sample recovery across the unambiguous range.
    for &delay in &[0.0_f64, 17.3, 512.0, 14_321.75, 50_000.25] {
        let sig = synthesize_fractional_delayed((delay as usize) + SR_USIZE, delay, 1.0);
        let mut mtdm = Mtdm::new(SR);
        mtdm.process(&sig);
        let report = mtdm.make_report();
        assert_eq!(
            report.status,
            MtdmStatus::Resolved,
            "Delay {delay} failed to resolve: {report:?}"
        );
        assert!(!report.inverted);
        assert!(
            (report.delay_frames - delay).abs() < 0.05,
            "Delay {delay}: got {:.4} (err {:.4})",
            report.delay_frames,
            report.error
        );
    }

    // 2. Polarity inversion (-1.0 * x).
    let inv_sig = synthesize_fractional_delayed(SR_USIZE + 2048, 1_337.25, -1.0);
    let mut inv_mtdm = Mtdm::new(SR);
    inv_mtdm.process(&inv_sig);
    let inv_report = inv_mtdm.make_report();
    assert_eq!(inv_report.status, MtdmStatus::Resolved);
    assert!(inv_report.inverted, "Must detect polarity inversion");
    assert!((inv_report.delay_frames - 1_337.25).abs() < 0.05);

    // 3. -24 dB attenuation (0.0625 * x).
    let atten_sig = synthesize_fractional_delayed(SR_USIZE + 2048, 4_091.5, 0.0625);
    let mut atten_mtdm = Mtdm::new(SR);
    atten_mtdm.process(&atten_sig);
    let atten_report = atten_mtdm.make_report();
    assert_eq!(atten_report.status, MtdmStatus::Resolved);
    assert!(!atten_report.inverted);
    assert!((atten_report.delay_frames - 4_091.5).abs() < 0.05);

    // 4. Additive noise injection (SNR stress test).
    let mut noisy_sig = synthesize_fractional_delayed(SR_USIZE + 4096, 2_048.75, 1.0);
    let mut rng = fast_rands::StdRand::with_seed(0xDEAD_BEEF_1234_5678);
    for sample in &mut noisy_sig {
        let unit = ((rng.next() as u32) as f32) / (u32::MAX as f32);
        *sample += (unit * 2.0 - 1.0) * 0.08;
    }
    let mut noisy_mtdm = Mtdm::new(SR);
    noisy_mtdm.process(&noisy_sig);
    let noisy_report = noisy_mtdm.make_report();
    assert_eq!(noisy_report.status, MtdmStatus::Resolved);
    assert!(
        (noisy_report.delay_frames - 2_048.75).abs() < 0.15,
        "Noisy delay mismatch: {:.4}",
        noisy_report.delay_frames
    );

    // 5. Disconnected / silent loopback -> BelowThreshold.
    let mut silent_mtdm = Mtdm::new(SR);
    silent_mtdm.process(&vec![0.0_f32; SR_USIZE / 4]);
    assert_eq!(silent_mtdm.resolve(), Err(MtdmResolveError::BelowThreshold));
    assert_eq!(silent_mtdm.make_report().status, MtdmStatus::BelowThreshold);
}

#[test]
fn test_hardware_ping_and_external_hardware_fx_e2e_pdc_and_zero_alloc() {
    const BLOCK_FRAMES: usize = 128;
    const PING_DELAY: usize = 347;
    const EXT_FX_DELAY: usize = 256;

    let _lock = POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");
    tonband::buffer_pool::clear_global_pool();

    let mut pool = AudioBufferPool::new();
    let ctx_mono = ProcessContext {
        sample_rate: 48_000.0,
        channels: 1,
        ..ProcessContext::default()
    };
    let ctx_stereo = ProcessContext {
        sample_rate: 48_000.0,
        channels: 2,
        ..ProcessContext::default()
    };

    // 1. HardwarePingNode: zero heap allocations + inverted attenuated convergence + no overwrite.
    let mut ping_node = HardwarePingNode::default();
    ping_node.activate(48_000.0, BLOCK_FRAMES);
    let mut ping_ring = vec![0.0_f32; PING_DELAY];
    let mut ping_cursor = 0usize;

    // Warm up pool buffers before disabling pool expansion.
    {
        let b1 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let b2 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let b3 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let b4 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        pool.return_audio_buffer(b1);
        pool.return_audio_buffer(b2);
        pool.return_audio_buffer(b3);
        pool.return_audio_buffer(b4);
        let s1 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 2);
        let s2 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 2);
        let s3 = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 2);
        pool.return_audio_buffer(s1);
        pool.return_audio_buffer(s2);
        pool.return_audio_buffer(s3);
    }

    let pool_guard = PoolExpansionGuard::disable();

    for _ in 0..300 {
        let mut hw_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        for sample in hw_in.as_raw_mut() {
            *sample = -0.125 * ping_ring[ping_cursor];
            ping_cursor = (ping_cursor + 1) % PING_DELAY;
        }
        let in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let mut batch = ping_node.create_input_batch(&mut pool);
        batch.set(0, DataValue::Audio(in_buf), &mut pool);
        batch.set(1, DataValue::Audio(hw_in), &mut pool);

        let alloc_guard = AllocGuard::start();
        let out = ping_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
        assert_eq!(
            AllocGuard::count(),
            0,
            "HardwarePingNode::process_buffer must allocate 0 bytes"
        );
        drop(alloc_guard);

        let hw_out = out
            .get(1)
            .expect("hardware_out missing")
            .as_audio()
            .expect("hardware_out must be audio");
        let mut write_cursor =
            (ping_cursor + PING_DELAY - (BLOCK_FRAMES % PING_DELAY)) % PING_DELAY;
        for &sample in hw_out.as_raw() {
            ping_ring[write_cursor] = sample;
            write_cursor = (write_cursor + 1) % PING_DELAY;
        }
        pool.return_data_batch(out);
        if ping_node.is_locked() {
            break;
        }
    }

    assert!(ping_node.is_locked());
    assert_eq!(ping_node.latency_samples(), PING_DELAY as u32);
    assert!(ping_node.polarity_inverted);
    assert_eq!(ping_node.measurement_status, MtdmStatus::Resolved);

    // 2. ExternalHardwareFxNode: zero heap allocations + noisy inverted -20 dB loop + PDC latency reporting.
    let mut ext_fx = ExternalHardwareFxNode::new();
    ext_fx.activate(48_000.0, BLOCK_FRAMES);
    ext_fx.handle_message(GraphMessage::TriggerLatencyPing);

    let mut fx_ring = vec![0.0_f32; EXT_FX_DELAY];
    let mut fx_cursor = 0usize;
    let mut rng = fast_rands::StdRand::with_seed(0x1337_C0DE_9999_0001);

    for _ in 0..300 {
        let mut ret_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 2);
        for f in 0..BLOCK_FRAMES {
            let unit = ((rng.next() as u32) as f32) / (u32::MAX as f32);
            let noise = (unit * 2.0 - 1.0) * 0.005;
            let sample = -0.1 * fx_ring[fx_cursor] + noise;
            ret_buf.as_raw_mut()[f * 2] = sample;
            ret_buf.as_raw_mut()[f * 2 + 1] = sample;
            fx_cursor = (fx_cursor + 1) % EXT_FX_DELAY;
        }
        let in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 2);
        let mut batch = ext_fx.create_input_batch(&mut pool);
        batch.set(0, DataValue::Audio(in_buf), &mut pool);
        batch.set(1, DataValue::Audio(ret_buf), &mut pool);

        let alloc_guard = AllocGuard::start();
        let out = ext_fx.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_stereo);
        assert_eq!(
            AllocGuard::count(),
            0,
            "ExternalHardwareFxNode::process_buffer must allocate 0 bytes"
        );
        drop(alloc_guard);

        let out_audio = out
            .get(0)
            .expect("ext_fx out missing")
            .as_audio()
            .expect("ext_fx out must be audio");
        let mut write_cursor =
            (fx_cursor + EXT_FX_DELAY - (BLOCK_FRAMES % EXT_FX_DELAY)) % EXT_FX_DELAY;
        for f in 0..BLOCK_FRAMES {
            fx_ring[write_cursor] = out_audio.as_raw()[f * 2];
            write_cursor = (write_cursor + 1) % EXT_FX_DELAY;
        }
        pool.return_data_batch(out);
        if !ext_fx.ping_active {
            break;
        }
    }

    assert!(!ext_fx.ping_active);
    assert_eq!(ext_fx.measured_latency_samples, Some(EXT_FX_DELAY));
    assert_eq!(ext_fx.latency_samples(), EXT_FX_DELAY as u32);
    assert!(ext_fx.polarity_inverted);
    drop(pool_guard);

    // 3. End-to-end AudioThreadState PDC graph verification:
    //    ExternalHardwareFxNode (256 samples) || Dry Oscillator (0 samples) -> MixerNode.
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = false;

    let id_wet = NodeId::new();
    let id_dry = NodeId::new();
    let id_mixer = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(id_wet, Box::new(ext_fx)));
    state.handle_command(AudioCommand::SpawnNode(
        id_dry,
        Box::new(OscillatorNode::default()),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_mixer,
        Box::new(MixerNode::default()),
    ));
    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![
            RenderWire {
                source: id_wet,
                source_port: 0,
                target: id_mixer,
                target_port: 1,
                feedback: false,
            },
            RenderWire {
                source: id_dry,
                source_port: 0,
                target: id_mixer,
                target_port: 2,
                feedback: false,
            },
        ],
        execution_order: vec![
            vec![ExecutionUnit::Node(id_wet), ExecutionUnit::Node(id_dry)],
            vec![ExecutionUnit::Node(id_mixer)],
        ],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(id_mixer)));
    state.handle_command(AudioCommand::ForceRebuild);

    let mut out_audio = vec![0.0_f32; BLOCK_FRAMES * 2];
    let rx = EmptyCmdReceiver;
    state.process(&mut out_audio, None, &rx);

    let dense_mixer = *state
        .node_id_to_dense
        .get(&id_mixer)
        .expect("mixer dense id missing");
    let mixer_delays = state.input_delay_frames[dense_mixer]
        .as_ref()
        .expect("PDC must schedule delay on parallel dry path");
    assert_eq!(
        mixer_delays.get(&2).copied(),
        Some(EXT_FX_DELAY as u32),
        "Engine PDC must compensate dry branch by ExternalHardwareFxNode's measured latency"
    );
}

#[test]
fn test_delay_line_pdc_crossfade_click_free_and_zero_alloc() {
    const SR: f32 = 48_000.0;
    // Period = 96 samples; jumping from delay 24 -> 72 at sample 240 transitions
    // directly from sin(+pi/2) = +1.0 to sin(-pi/2) = -1.0 (exact 2.0 step click).
    const FREQ_HZ: f32 = 500.0;
    const PRE_FRAMES: usize = 240;
    const JUMP_FRAMES: usize = 256;
    const INITIAL_DELAY: f32 = 24.0;
    const NEW_DELAY: f32 = 72.0;

    let signal: Vec<f32> = (0..(PRE_FRAMES + JUMP_FRAMES))
        .map(|i| libm::sinf(core::f32::consts::TAU * FREQ_HZ * (i as f32) / SR))
        .collect();

    // Instantaneous jump baseline (`set_delay`).
    let mut abrupt = DelayLine::new(512);
    abrupt.set_delay(INITIAL_DELAY);
    let mut abrupt_out = signal.clone();
    abrupt.process_block_inplace(&mut abrupt_out[..PRE_FRAMES]);
    abrupt.set_delay(NEW_DELAY);
    abrupt.process_block_inplace(&mut abrupt_out[PRE_FRAMES..]);

    // Click-free dual-tap crossfade (`set_delay_crossfaded`).
    let mut smooth = DelayLine::new(512);
    smooth.set_delay(INITIAL_DELAY);
    let mut smooth_out = signal;
    smooth.process_block_inplace(&mut smooth_out[..PRE_FRAMES]);

    let alloc_guard = AllocGuard::start();
    smooth.set_delay_crossfaded(NEW_DELAY);
    assert!(smooth.is_crossfading());
    smooth.process_block_inplace_crossfaded(&mut smooth_out[PRE_FRAMES..]);
    assert!(!smooth.is_crossfading());
    assert_eq!(
        AllocGuard::count(),
        0,
        "DelayLine crossfade transition must allocate 0 bytes"
    );
    drop(alloc_guard);

    let max_delta = |buf: &[f32]| -> f32 {
        buf.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max)
    };
    let abrupt_click =
        max_delta(&abrupt_out[PRE_FRAMES - 1..PRE_FRAMES + DEFAULT_PDC_CROSSFADE_SAMPLES + 4]);
    let smooth_click =
        max_delta(&smooth_out[PRE_FRAMES - 1..PRE_FRAMES + DEFAULT_PDC_CROSSFADE_SAMPLES + 4]);

    assert!(
        abrupt_click > 1.0,
        "Expected large click on abrupt 180-deg PDC jump, got {abrupt_click}"
    );
    assert!(
        smooth_click < abrupt_click / 10.0,
        "Crossfade must reduce peak discontinuity by >10x (abrupt={abrupt_click}, smooth={smooth_click})"
    );
    assert!(
        smooth_click < 0.12,
        "Crossfaded signal max delta must stay smooth, got {smooth_click}"
    );

    // DC unity preservation across crossfade + smooth transition down to 0.0 delay.
    let mut dc_delay = DelayLine::new(256);
    dc_delay.set_delay(32.0);
    let dc_in = vec![1.0_f32; 256];
    let mut dc_out = vec![0.0_f32; 256];
    dc_delay.process_block(&dc_in, &mut dc_out);
    dc_delay.set_delay_crossfaded_with_len(0.0, 64);
    let mut dc_fade_out = vec![0.0_f32; 128];
    dc_delay.process_block(&dc_in[..128], &mut dc_fade_out);
    for (i, &sample) in dc_fade_out.iter().enumerate() {
        assert!(
            (sample - 1.0).abs() < 1e-5,
            "DC level drifted during crossfade to 0 delay at sample {i}: {sample}"
        );
    }
    assert_eq!(dc_delay.delay(), 0.0);
}

#[derive(Debug)]
struct DenormalProbeNode {
    flushed_on_worker: Arc<AtomicBool>,
    executed: Arc<AtomicBool>,
    ran_on_non_main: Arc<AtomicBool>,
    main_thread_id: thread::ThreadId,
}

impl GraphNode for DenormalProbeNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> tonband::NodeDefinition {
        tonband::NodeDefinition::default()
    }

    fn subsystem_role(&self) -> tonband::NodeSubsystemRole {
        tonband::NodeSubsystemRole::AudioSink
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn is_heavy(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let subnormal = f32::MIN_POSITIVE * 0.5;
        let product = core::hint::black_box(subnormal) * core::hint::black_box(0.5_f32);
        #[cfg(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64")))]
        let is_flushed = product == 0.0;
        #[cfg(not(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64"))))]
        let is_flushed = product.is_finite();
        self.flushed_on_worker.store(is_flushed, Ordering::Release);
        if thread::current().id() != self.main_thread_id {
            self.ran_on_non_main.store(true, Ordering::Release);
        }
        self.executed.store(true, Ordering::Release);
        inputs
    }
}

#[test]
fn test_denormal_guard_deduplication_and_thread_pool_ftz() {
    let subnormal = f32::MIN_POSITIVE * 0.5;
    {
        let _guard_a = ScopedFlushDenormal::new();
        let _guard_b = ScopedAudioHotLoopGuard::new();
        let prod = core::hint::black_box(subnormal) * core::hint::black_box(0.5_f32);
        #[cfg(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64")))]
        assert_eq!(prod, 0.0, "Delegated hot-loop guard must flush subnormals");
        #[cfg(not(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64"))))]
        assert!(prod.is_finite());
    }

    // Exercise AudioThreadPool worker threads executing real parallel DSP nodes with FTZ/DAZ enabled.
    let main_tid = thread::current().id();
    let any_worker_ran = Arc::new(AtomicBool::new(false));
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = true;
    let mut probes = Vec::new();
    let mut exec_layer = Vec::new();
    for _ in 0..8 {
        let id = NodeId::new();
        let flushed = Arc::new(AtomicBool::new(false));
        let executed = Arc::new(AtomicBool::new(false));
        state.handle_command(AudioCommand::SpawnNode(
            id,
            Box::new(DenormalProbeNode {
                flushed_on_worker: Arc::clone(&flushed),
                executed: Arc::clone(&executed),
                ran_on_non_main: Arc::clone(&any_worker_ran),
                main_thread_id: main_tid,
            }),
        ));
        probes.push((flushed, executed));
        exec_layer.push(ExecutionUnit::Node(id));
    }
    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![exec_layer],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::ForceRebuild);

    let mut out_buf = vec![0.0_f32; 128 * 2];
    let rx = EmptyCmdReceiver;
    state.process(&mut out_buf, None, &rx);

    for (idx, (flushed, executed)) in probes.iter().enumerate() {
        assert!(
            executed.load(Ordering::Acquire),
            "Probe node {idx} did not run"
        );
        assert!(
            flushed.load(Ordering::Acquire),
            "Probe node {idx} must observe hardware FTZ/DAZ on audio/worker thread"
        );
    }

    // Direct pool lifecycle smoke check.
    let pool = AudioThreadPool::new(2);
    let ctx = ProcessContext::default();
    let mut empty_tasks = [];
    pool.process(&mut empty_tasks, 64, &ctx);
    drop(pool);
}
