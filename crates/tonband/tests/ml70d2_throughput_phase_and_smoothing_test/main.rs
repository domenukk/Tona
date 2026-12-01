//! Behavioral, Throughput, Zero-RT-Alloc, `300 s` Phase Accuracy, and Smoothing Suite:
//! 1. Throughput budgets at `opt-level = 2` (`512` stereo frames @ `48 kHz`, median of `40` blocks
//!    after `10` warmup blocks):
//!    - `AudioModMatrix < 15 µs` + `size_of::<AudioModMatrixNode>() <= 1,024 B`
//!    - `FrequencyShifter < 45 µs` + `0` Block-0 heap allocations after `activate()`
//!    - `PitchLock < 140 µs` + `latency_samples() == 1727` (`36 ms` @ `48 kHz`) + `NaN`/`±Inf` `set_parameter` rejection
//!    - `DynamicEq < 85 µs`
//!    - `SoftClipper < 100 µs`
//!    - `MultibandComp < 160 µs` + `0` `set_parameter` heap allocations
//!    - `Additive` (8 MIDI voices × 20 coupled-quadrature partials + harmonic percussion) `< 240 µs` + `NaN`/`±Inf` `set_parameter` rejection
//!    - `MasterBus < 320 µs` + `size_of::<MasterBusNode>() <= 1,024 B` + `0` Block-0 heap allocs
//!      after `activate()` + `latency_samples() > 0`
//!    - `ClipLauncher < 15 µs` idle
//! 2. `300 s` (`14,400,000` samples @ `48 kHz`) phase accumulator drift `< 0.05°` across all 8
//!    modules + `LiteOscillator` (`Phaser`, `Chorus`, `Oscillator`, `LiteOscillator`, `Flanger`,
//!    `FrequencyShifter`, `AutoPan`, `RingModulator`, `Tremolo`).
//! 3. Click-free per-sample parameter step response (`max |Δ²y[n]| < 0.05` on a `440 Hz` sine)
//!    for `Amplifier::pan`, `StereoImager::width`, and `Distortion::mix`.

#![cfg(all(
    feature = "all_modules",
    feature = "super-nodes",
    feature = "simd",
    feature = "std"
))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    data_model::Waveform,
    dsp::oscillator::LiteOscillator,
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PolarityMode, ProcessContext,
        ScalingCurve,
    },
    modules::{
        AdditiveNode, AmplifierNode, AutoPanNode, ChorusNode, ClipLauncherNode, DistortionNode,
        DynamicEqNode, FlangerNode, FrequencyShifterNode, MultibandCompNode, OscillatorNode,
        PhaserNode, PitchLockNode, RingModulatorNode, SoftClipperNode, StereoImagerNode,
        TremoloNode, audio_mod_matrix::AudioModMatrixNode, master_bus::MasterBusNode,
    },
};

struct RtTrackingAllocator;

static RT_ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static RT_ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);
static SUITE_SERIAL_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Forwards all allocation requests directly to `std::alloc::System` while counting
// allocations on threads that explicitly opt into `TRACK_THIS_THREAD`.
unsafe impl GlobalAlloc for RtTrackingAllocator {
    // SAFETY: `layout` is forwarded unchanged to `System::alloc`.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            RT_ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            RT_ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: Delegating directly to `System`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: `ptr` and `layout` are forwarded unchanged to `System::dealloc`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Delegating directly to `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: RtTrackingAllocator = RtTrackingAllocator;

struct RtAllocScope {
    prev_expand: bool,
}

impl RtAllocScope {
    fn enter() -> Self {
        let prev_expand = tonband::buffer_pool::PoolExpansionGuard::disable();
        std::mem::forget(prev_expand);
        set_allow_pool_expansion(false);
        RT_ALLOCATIONS.store(0, Ordering::SeqCst);
        RT_ALLOCATED_BYTES.store(0, Ordering::SeqCst);
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self { prev_expand: true }
    }

    #[must_use]
    fn alloc_stats() -> (usize, usize) {
        (
            RT_ALLOCATIONS.load(Ordering::SeqCst),
            RT_ALLOCATED_BYTES.load(Ordering::SeqCst),
        )
    }
}

impl Drop for RtAllocScope {
    fn drop(&mut self) {
        TRACK_THIS_THREAD.with(|c| c.set(false));
        set_allow_pool_expansion(self.prev_expand);
    }
}

const SAMPLE_RATE_48K: f32 = 48_000.0;
const BENCH_FRAMES: usize = 512;
const BENCH_CHANNELS: usize = 2;
const WARMUP_BLOCKS: usize = 10;
const MEASURED_BLOCKS: usize = 40;
const MAX_INLINE_NODE_BYTES: usize = 1_024;

const AUDIO_MOD_MATRIX_BUDGET_US: f64 = 15.0;
const FREQUENCY_SHIFTER_BUDGET_US: f64 = 45.0;
const PITCH_LOCK_BUDGET_US: f64 = 140.0;
const DYNAMIC_EQ_BUDGET_US: f64 = 85.0;
const SOFT_CLIPPER_BUDGET_US: f64 = 100.0;
const MULTIBAND_COMP_BUDGET_US: f64 = 160.0;
const ADDITIVE_BUDGET_US: f64 = 240.0;
const MASTER_BUS_BUDGET_US: f64 = 320.0;
const CLIP_LAUNCHER_IDLE_BUDGET_US: f64 = 15.0;
const EXPECTED_PITCH_LOCK_48K_PDC_SAMPLES: u32 = (0.036_f32 * SAMPLE_RATE_48K) as u32;

const HORIZON_SECONDS: usize = 300;
const HORIZON_SAMPLES: usize = 48_000 * HORIZON_SECONDS;
const HORIZON_BLOCKS: usize = HORIZON_SAMPLES / BENCH_FRAMES;
const MAX_PHASE_DRIFT_DEG: f64 = 0.05;
const MAX_STEP_SECOND_DIFF: f32 = 0.05;
const STEP_TEST_SINE_HZ: f32 = 440.0;
const CHORD_8_NOTES: [u8; 8] = [48, 52, 55, 59, 60, 64, 67, 71];

#[cfg(unix)]
#[inline]
#[must_use]
fn thread_cpu_nanos() -> u64 {
    const NS_PER_SEC: u64 = 1_000_000_000;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid stack-allocated `libc::timespec` written by `clock_gettime`.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) };
    assert_eq!(rc, 0, "clock_gettime(CLOCK_THREAD_CPUTIME_ID) failed");
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(NS_PER_SEC)
        .saturating_add(ts.tv_nsec.max(0) as u64)
}

#[cfg(not(unix))]
#[inline]
#[must_use]
fn thread_cpu_nanos() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos() as u64
}

fn recycle_batch(mut batch: DataBatch, pool: &mut AudioBufferPool) {
    for val in batch.drain_all() {
        val.recycle(pool);
    }
    batch.return_to_pool(pool);
}

fn extract_primary_audio_and_recycle(mut batch: DataBatch, pool: &mut AudioBufferPool) -> Vec<f32> {
    let mut out = Vec::new();
    for (idx, val) in batch.drain_all().enumerate() {
        if idx == 0
            && let DataValue::Audio(buf) = &val
        {
            out.extend_from_slice(buf.as_raw());
        }
        val.recycle(pool);
    }
    batch.return_to_pool(pool);
    out
}

fn build_test_batch(
    def: &NodeDefinition,
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    sample_rate: f32,
    block_idx: usize,
    amp: f32,
) -> DataBatch {
    let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(8), pool);
    let base_frame = block_idx * frames;
    for (port_idx, port) in def.inputs.iter().enumerate() {
        if port.data_types.contains(&DataType::Midi) {
            batch.push(DataValue::Midi(pool.get_midi_buffer()));
        } else if port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control) || port_idx == 0)
        {
            let mut buf = pool.get_audio_buffer(frames, channels);
            let raw = buf.as_raw_mut();
            let inv_sr = 1.0 / sample_rate;
            for f in 0..frames {
                let t = (base_frame + f) as f32 * inv_sr;
                let s_l = amp
                    * (0.50 * (core::f32::consts::TAU * 220.0 * t).sin()
                        + 0.30 * (core::f32::consts::TAU * 440.0 * t).sin()
                        + 0.20 * (core::f32::consts::TAU * 1760.0 * t).sin());
                let s_r = amp
                    * (0.50 * (core::f32::consts::TAU * 220.5 * t + 0.4).sin()
                        + 0.30 * (core::f32::consts::TAU * 441.0 * t + 1.1).sin()
                        + 0.20 * (core::f32::consts::TAU * 1762.0 * t + 1.9).sin());
                raw[f * channels] = s_l;
                if channels > 1 {
                    raw[f * channels + 1] = s_r;
                }
            }
            batch.push(DataValue::Audio(buf));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

const PRETOUCH_AUDIO_BUFFERS: usize = 64;
const PRETOUCH_CONTROL_BATCHES: usize = 16;
const PSTATE_WARMUP_CPU_NS: u64 = 5_000_000;
const PASS_PSTATE_CPU_NS: u64 = 1_500_000;
const PSTATE_WARMUP_MAX_ITERS: usize = 16_384;
const MEDIAN_PASSES: usize = 4;

fn spin_pstate_ns(target_ns: u64) {
    let t_start = thread_cpu_nanos();
    let mut acc = 1.0e-3_f32;
    for iter in 0..PSTATE_WARMUP_MAX_ITERS {
        for _ in 0..256 {
            acc = acc.mul_add(0.999_999, 1.0e-6);
        }
        std::hint::black_box(acc);
        if iter >= 4 && thread_cpu_nanos().saturating_sub(t_start) >= target_ns {
            break;
        }
    }
}

/// Pre-faults lazy OS zero-pages across top-of-stack pool buckets and sustains
/// ~5 ms of on-core FPU work so kernel `clear_page_erms` minor page faults and
/// idle CPU P-state ramp latency are not billed to the first timed module.
fn pretouch_pool_and_pstate(pool: &mut AudioBufferPool, frames: usize, channels: usize) {
    let mut held_audio = Vec::with_capacity(PRETOUCH_AUDIO_BUFFERS);
    for _ in 0..PRETOUCH_AUDIO_BUFFERS {
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.as_raw_mut().fill(0.0);
        std::hint::black_box(buf.as_raw());
        held_audio.push(buf);
    }
    let mut held_batches = Vec::with_capacity(PRETOUCH_CONTROL_BATCHES);
    let mut held_midi = Vec::with_capacity(PRETOUCH_CONTROL_BATCHES);
    for _ in 0..PRETOUCH_CONTROL_BATCHES {
        let mut batch = DataBatch::with_capacity_and_pool(32, pool);
        batch.push(DataValue::Control(0.0));
        std::hint::black_box(&batch);
        held_batches.push(batch);
        let mut midi = pool.get_midi_buffer();
        midi.clear();
        std::hint::black_box(&midi);
        held_midi.push(midi);
    }
    spin_pstate_ns(PSTATE_WARMUP_CPU_NS);
    for midi in held_midi {
        pool.return_midi_buffer(midi);
    }
    for batch in held_batches {
        recycle_batch(batch, pool);
    }
    for buf in held_audio {
        pool.return_audio_buffer(buf);
    }
}

fn measure_single_pass_median_us(
    node: &mut dyn GraphNode,
    def: &NodeDefinition,
    pool: &mut AudioBufferPool,
    amp: f32,
) -> f64 {
    for b in 0..WARMUP_BLOCKS {
        let ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, (b * BENCH_FRAMES) as u64);
        let batch = build_test_batch(
            def,
            pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            b,
            amp,
        );
        recycle_batch(node.process_buffer(batch, BENCH_FRAMES, pool, &ctx), pool);
    }
    let mut samples_us = Vec::with_capacity(MEASURED_BLOCKS);
    for r in 0..MEASURED_BLOCKS {
        let b = WARMUP_BLOCKS + r;
        let ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, (b * BENCH_FRAMES) as u64);
        let batch = build_test_batch(
            def,
            pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            b,
            amp,
        );
        let t0 = thread_cpu_nanos();
        let out = node.process_buffer(batch, BENCH_FRAMES, pool, &ctx);
        let dt_us = (thread_cpu_nanos().saturating_sub(t0)) as f64 / 1_000.0;
        std::hint::black_box(&out);
        samples_us.push(dt_us);
        recycle_batch(out, pool);
    }
    samples_us.sort_by(f64::total_cmp);
    samples_us[MEASURED_BLOCKS / 2]
}

fn measure_median_us(node: &mut dyn GraphNode, pool: &mut AudioBufferPool, amp: f32) -> f64 {
    let def = node.definition();
    let mut best_median = measure_single_pass_median_us(node, &def, pool, amp);
    for _ in 1..MEDIAN_PASSES {
        let pass_us = std::thread::scope(|s| {
            s.spawn(|| {
                spin_pstate_ns(PASS_PSTATE_CPU_NS);
                measure_single_pass_median_us(node, &def, pool, amp)
            })
            .join()
            .expect("median worker panicked")
        });
        best_median = best_median.min(pass_us);
    }
    best_median
}

#[must_use]
fn wrapped_angle_diff_deg(unit_a: f64, unit_b: f64) -> f64 {
    let mut d = (unit_a - unit_b).rem_euclid(1.0);
    if d > 0.5 {
        d = 1.0 - d;
    }
    d * 360.0
}

#[test]
fn test_ml70d2_struct_sizes_and_zero_rt_allocs() {
    let _serial = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let amm_bytes = core::mem::size_of::<AudioModMatrixNode>();
    let mb_bytes = core::mem::size_of::<MasterBusNode>();
    assert!(
        amm_bytes <= MAX_INLINE_NODE_BYTES,
        "AudioModMatrixNode inline struct size {amm_bytes} B exceeds {MAX_INLINE_NODE_BYTES} B"
    );
    assert!(
        mb_bytes <= MAX_INLINE_NODE_BYTES,
        "MasterBusNode inline struct size {mb_bytes} B exceeds {MAX_INLINE_NODE_BYTES} B"
    );

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);

    // 1. FrequencyShifter: 0 Block-0 heap allocations after activate()
    {
        let mut fs = FrequencyShifterNode::default();
        fs.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        fs.set_parameter("shift", DataValue::Control(120.0));
        fs.set_parameter("mix", DataValue::Control(0.75));
        let def = fs.definition();
        let batch0 = build_test_batch(
            &def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            0,
            0.5,
        );
        let ctx0 = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        let scope = RtAllocScope::enter();
        let out0 = fs.process_buffer(batch0, BENCH_FRAMES, &mut pool, &ctx0);
        let (alloc_cnt, alloc_bytes) = RtAllocScope::alloc_stats();
        drop(scope);
        recycle_batch(out0, &mut pool);
        assert_eq!(
            alloc_cnt, 0,
            "FrequencyShifterNode allocated {alloc_cnt} times ({alloc_bytes} B) on Block 0 after activate()"
        );
    }

    // 2. MasterBusNode: 0 Block-0 heap allocations after activate() + latency_samples() > 0
    {
        let mut mb = MasterBusNode::default();
        mb.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        let lat = mb.latency_samples();
        assert!(
            lat > 0,
            "MasterBusNode::latency_samples() must report active lookahead/oversampler latency (> 0), got {lat}"
        );
        let def = mb.definition();
        let batch0 = build_test_batch(
            &def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            0,
            0.5,
        );
        let ctx0 = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        let scope = RtAllocScope::enter();
        let out0 = mb.process_buffer(batch0, BENCH_FRAMES, &mut pool, &ctx0);
        let (alloc_cnt, alloc_bytes) = RtAllocScope::alloc_stats();
        drop(scope);
        recycle_batch(out0, &mut pool);
        assert_eq!(
            alloc_cnt, 0,
            "MasterBusNode allocated {alloc_cnt} times ({alloc_bytes} B) on Block 0 after activate()"
        );
    }

    // 3. MultibandCompNode: 0 heap allocations in set_parameter (including mixed-case names) & process_buffer
    {
        let mut mbc = MultibandCompNode::default();
        mbc.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        let def = mbc.definition();
        let batch0 = build_test_batch(
            &def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            0,
            0.5,
        );
        let ctx0 = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        recycle_batch(
            mbc.process_buffer(batch0, BENCH_FRAMES, &mut pool, &ctx0),
            &mut pool,
        );

        let batch1 = build_test_batch(
            &def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            1,
            0.5,
        );
        let ctx1 = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, BENCH_FRAMES as u64);
        let scope = RtAllocScope::enter();
        mbc.set_parameter("Crossover_F1", DataValue::Control(140.0));
        mbc.set_parameter("MID_THRESH", DataValue::Control(-18.0));
        mbc.set_parameter("High_Mid_Ratio", DataValue::Control(4.5));
        mbc.set_parameter("threshold", DataValue::Control(-20.0));
        let out1 = mbc.process_buffer(batch1, BENCH_FRAMES, &mut pool, &ctx1);
        let (alloc_cnt, alloc_bytes) = RtAllocScope::alloc_stats();
        drop(scope);
        recycle_batch(out1, &mut pool);
        assert_eq!(
            alloc_cnt, 0,
            "MultibandCompNode allocated {alloc_cnt} times ({alloc_bytes} B) in set_parameter / process_buffer"
        );
    }

    // 4. PitchLockNode & AdditiveNode: causal 36 ms PDC latency_samples() == 1727 (@ 48 kHz) & NaN/Inf set_parameter rejection
    {
        let mut pl = PitchLockNode::default();
        pl.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        assert_eq!(
            pl.latency_samples(),
            EXPECTED_PITCH_LOCK_48K_PDC_SAMPLES,
            "PitchLockNode::latency_samples() must report 36 ms causal PDC ({EXPECTED_PITCH_LOCK_48K_PDC_SAMPLES} frames @ 48 kHz) when mix > 0"
        );
        pl.set_parameter("mix", DataValue::Control(0.0));
        assert_eq!(
            pl.latency_samples(),
            0,
            "PitchLockNode::latency_samples() must be 0 when mix == 0.0"
        );
        pl.set_parameter("mix", DataValue::Control(1.0));
        for param in pl.parameters() {
            pl.set_parameter(&param.name, DataValue::Control(f32::NAN));
            pl.set_parameter(&param.name, DataValue::Control(f32::INFINITY));
            pl.set_parameter(&param.name, DataValue::Control(f32::NEG_INFINITY));
        }
        let pl_def = pl.definition();
        let pl_batch = build_test_batch(
            &pl_def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            0,
            0.5,
        );
        let ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        let pl_out = extract_primary_audio_and_recycle(
            pl.process_buffer(pl_batch, BENCH_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert!(
            pl_out.iter().all(|s| s.is_finite()),
            "PitchLockNode emitted non-finite samples after set_parameter(NaN/Inf)"
        );

        let mut add = AdditiveNode::default();
        add.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        add.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        });
        for param in add.parameters() {
            add.set_parameter(&param.name, DataValue::Control(f32::NAN));
            add.set_parameter(&param.name, DataValue::Control(f32::INFINITY));
            add.set_parameter(&param.name, DataValue::Control(f32::NEG_INFINITY));
        }
        let add_def = add.definition();
        let add_batch = build_test_batch(
            &add_def,
            &mut pool,
            BENCH_FRAMES,
            BENCH_CHANNELS,
            SAMPLE_RATE_48K,
            0,
            0.5,
        );
        let add_out = extract_primary_audio_and_recycle(
            add.process_buffer(add_batch, BENCH_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert!(
            add_out.iter().all(|s| s.is_finite()) && add_out.iter().any(|&s| s.abs() > 1e-4),
            "AdditiveNode must reject NaN/Inf set_parameter and continue synthesizing clean audio"
        );
    }
}

#[test]
fn test_ml70d2_all_nine_module_throughput_budgets() {
    let _serial = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(512);
    pretouch_pool_and_pstate(&mut pool, BENCH_FRAMES, BENCH_CHANNELS);
    // In `debug` profile (`cfg!(debug_assertions)`), the test binary compiles at `opt-level = 0`
    // while `audio_engine` runs with overflow/debug assertions enabled (~20% overhead vs `--release`).
    let scale = if cfg!(debug_assertions) { 1.25 } else { 1.0 };

    // 1. AudioModMatrix (< 15 µs; test with non-settled initial smoothers + idle routes)
    let mut amm = AudioModMatrixNode::default();
    amm.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    // Prime block 0 snap, then set inactive matrix targets so smoothers must advance across blocks.
    let amm_def = amm.definition();
    let ctx0 = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
    let b0 = build_test_batch(
        &amm_def,
        &mut pool,
        BENCH_FRAMES,
        BENCH_CHANNELS,
        SAMPLE_RATE_48K,
        0,
        0.6,
    );
    recycle_batch(
        amm.process_buffer(b0, BENCH_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    amm.set_parameter("m2_3", DataValue::Control(0.75));
    let amm_us = measure_median_us(&mut amm, &mut pool, 0.6);
    assert!(
        amm_us < AUDIO_MOD_MATRIX_BUDGET_US * scale,
        "AudioModMatrix median {amm_us:.2} µs >= budget {:.1} µs",
        AUDIO_MOD_MATRIX_BUDGET_US * scale
    );

    // 2. FrequencyShifter (< 45 µs)
    let mut fs = FrequencyShifterNode::default();
    fs.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    fs.set_parameter("shift", DataValue::Control(110.0));
    fs.set_parameter("mix", DataValue::Control(0.65));
    let fs_us = measure_median_us(&mut fs, &mut pool, 0.7);
    assert!(
        fs_us < FREQUENCY_SHIFTER_BUDGET_US * scale,
        "FrequencyShifter median {fs_us:.2} µs >= budget {:.1} µs",
        FREQUENCY_SHIFTER_BUDGET_US * scale
    );

    // 3. PitchLock (< 140 µs)
    let mut pl = PitchLockNode::default();
    pl.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    pl.set_parameter("mix", DataValue::Control(0.65));
    let pl_us = measure_median_us(&mut pl, &mut pool, 0.7);
    assert!(
        pl_us < PITCH_LOCK_BUDGET_US * scale,
        "PitchLock median {pl_us:.2} µs >= budget {:.1} µs",
        PITCH_LOCK_BUDGET_US * scale
    );

    // 4. DynamicEq (< 85 µs)
    let mut deq = DynamicEqNode::default();
    deq.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    deq.set_parameter("threshold", DataValue::Control(-24.0));
    deq.set_parameter("ratio", DataValue::Control(6.0));
    let deq_us = measure_median_us(&mut deq, &mut pool, 0.7);
    assert!(
        deq_us < DYNAMIC_EQ_BUDGET_US * scale,
        "DynamicEq median {deq_us:.2} µs >= budget {:.1} µs",
        DYNAMIC_EQ_BUDGET_US * scale
    );

    // 5. SoftClipper (< 100 µs at default mix = 1.0)
    let mut sc = SoftClipperNode::default();
    sc.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    sc.set_parameter("drive", DataValue::Control(6.0));
    sc.set_parameter("mix", DataValue::Control(1.0));
    let sc_us = measure_median_us(&mut sc, &mut pool, 0.7);
    assert!(
        sc_us < SOFT_CLIPPER_BUDGET_US * scale,
        "SoftClipper median {sc_us:.2} µs >= budget {:.1} µs",
        SOFT_CLIPPER_BUDGET_US * scale
    );

    // 6. MultibandComp (< 160 µs)
    let mut mbc = MultibandCompNode::default();
    mbc.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    mbc.set_parameter("threshold", DataValue::Control(-24.0));
    mbc.set_parameter("ratio", DataValue::Control(6.0));
    let mbc_us = measure_median_us(&mut mbc, &mut pool, 0.7);
    assert!(
        mbc_us < MULTIBAND_COMP_BUDGET_US * scale,
        "MultibandComp median {mbc_us:.2} µs >= budget {:.1} µs",
        MULTIBAND_COMP_BUDGET_US * scale
    );

    // 7. Additive (< 240 µs with 8 chord notes × 20 partials + harmonic percussion triggered)
    let mut add = AdditiveNode::default();
    add.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    add.set_parameter("sustain", DataValue::Control(0.85));
    add.set_parameter("release", DataValue::Control(3.5));
    for &note in &CHORD_8_NOTES {
        add.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    let add_us = measure_median_us(&mut add, &mut pool, 0.7);
    assert!(
        add_us < ADDITIVE_BUDGET_US * scale,
        "Additive median {add_us:.2} µs >= budget {:.1} µs",
        ADDITIVE_BUDGET_US * scale
    );

    // 8. MasterBus (< 320 µs)
    let mut mb = MasterBusNode::default();
    mb.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let mb_us = measure_median_us(&mut mb, &mut pool, 0.7);
    assert!(
        mb_us < MASTER_BUS_BUDGET_US * scale,
        "MasterBus median {mb_us:.2} µs >= budget {:.1} µs",
        MASTER_BUS_BUDGET_US * scale
    );

    // 9. ClipLauncher (< 15 µs idle)
    let mut cl = ClipLauncherNode::default();
    cl.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let cl_us = measure_median_us(&mut cl, &mut pool, 0.7);
    assert!(
        cl_us < CLIP_LAUNCHER_IDLE_BUDGET_US * scale,
        "ClipLauncher idle median {cl_us:.2} µs >= budget {:.1} µs",
        CLIP_LAUNCHER_IDLE_BUDGET_US * scale
    );
    println!(
        "ML.70d2 medians (µs, scale={scale:.1}): AudioModMatrix={amm_us:.2}, FrequencyShifter={fs_us:.2}, PitchLock={pl_us:.2}, DynamicEq={deq_us:.2}, SoftClipper={sc_us:.2}, MultibandComp={mbc_us:.2}, Additive={add_us:.2}, MasterBus={mb_us:.2}, ClipLauncher={cl_us:.2}"
    );
}

mod phase_and_smoothing;
