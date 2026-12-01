#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]
//! `LadderFilterNode` audio-rate drive modulation and deterministic `reset()` regression suite.
//!
//! Covers:
//! - `R55-F01`: `LadderFilterNode` audio-rate `drive` modulation via `ModMap` + `Lfo` without
//!   double-counting static `self.drive`, live `get_parameter("drive")` telemetry updates across
//!   audio-modulated blocks, `reset()` static parameter preservation + `0.0`-ULP deterministic
//!   replay with `0` RT heap allocations, `FilterSelectionNode` / `LadderFilterNode` direct audio
//!   `drive` (`0.0` vs `9.0`), and `size_of::<LadderFilterNode>() <= 1_024`.
//! - `R55-F02`: `SamplerNode::reset()` `0.0`-ULP bit-identical determinism across multi-zone
//!   `RoundRobinMode` (`Cycle`, `Random`, `RandomNoRepeat`) + active `filter_env` + `CC 71` /
//!   `CC 65` / `CC 5` sequences with `0` RT heap allocations during `reset()`.
//! - `R56-F04`: `SamplerNode::handle_message(GraphMessage::TriggerNote)` before `process_buffer()`
//!   followed by `reset()` resets `rr_counter`, `last_rr_idx`, and `voice_rng_state` across all 3
//!   `RoundRobinMode` modes (`Cycle`, `Random`, `RandomNoRepeat`) for `0.0`-ULP parity with a
//!   fresh `SamplerNode` and `0` RT heap allocations, while preserving custom pre-trigger RNG seed.
//! - `R58-F04`: `ReverbNode` cold-start smoother initialization and `reset()` `0.0`-ULP
//!   determinism across `44.1 / 48 / 96 kHz` and all 3 `ReverbMode`s (`Fdn`, `Spring`, `Shimmer`)
//!   with non-default `mix`/`decay`/`damping`/`width`/`send_level`, click-free mid-stream ramps,
//!   `NaN`/`±Inf` recovery, `0` RT heap allocations, and `size_of::<ReverbNode>() <= 1_024`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, LoopMode, ProcessContext},
    modules::{
        drum_machine::sample_articulation::RoundRobinMode,
        filter_selection::FilterSelectionNode,
        ladder_filter::LadderFilterNode,
        lfo::LfoNode,
        mod_map::{
            ModMapCurve, ModMapNode, PARAM_CENTER, PARAM_CURVE, PARAM_LOWER, PARAM_SCALE,
            PARAM_UPPER,
        },
        reverb::{
            PARAM_DAMPING, PARAM_DECAY, PARAM_MIX, PARAM_MODE, PARAM_PRE_DELAY, PARAM_SEND_LEVEL,
            PARAM_SHIMMER, PARAM_TENSION, PARAM_WIDTH, ReverbMode, ReverbNode,
        },
        sampler::{SampleData, SampleZone, SampleZoneArticulation, SamplerNode},
    },
};

const MAX_INLINE_NODE_BYTES: usize = 1_024;
const SAMPLE_RATE_48K: f32 = 48_000.0;
const SAMPLE_RATE_48K_F64: f64 = 48_000.0;
const SAMPLE_RATE_44K1: f32 = 44_100.0;
const SAMPLE_RATE_44K1_F64: f64 = 44_100.0;
const MONO_CHANNELS: usize = 1;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;
const POOL_PREWARM_BUFFERS: usize = 64;

const PARAM_CUTOFF: &str = "cutoff";
const PARAM_RES: &str = "res";
const PARAM_DRIVE: &str = "drive";
const PARAM_OVERSAMPLE: &str = "oversample";
const PARAM_RATE: &str = "rate";

const LADDER_CUTOFF_HZ: f32 = 900.0;
const LADDER_RES: f32 = 1.0;
const BASE_DRIVE_1_8: f32 = 1.8;
const DOUBLE_OFFSET_DRIVE_3_6: f32 = 3.6;
const MOD_SCALE_1_0: f32 = 1.0;
const DRIVE_MIN_0_0: f32 = 0.0;
const DRIVE_MAX_10_0: f32 = 10.0;
const DIRECT_HIGH_DRIVE_9_0: f32 = 9.0;
const DIRECT_CUTOFF_16K_HZ: f32 = 16_000.0;
const LFO_RATE_3_HZ: f32 = 3.0;
const INPUT_SINE_220_HZ: f32 = 220.0;
const INPUT_SINE_440_HZ: f32 = 440.0;
const INPUT_SINE_AMP_0_65: f32 = 0.65;
const INPUT_SINE_AMP_0_70: f32 = 0.70;
const MOD_SWEEP_BLOCKS: usize = 32;
const DIRECT_DRIVE_BLOCKS: usize = 4;

const MAX_SINGLE_OFFSET_DIFF_RMS: f32 = 1.0e-5;
const MIN_DOUBLE_OFFSET_DIFF_RMS: f32 = 1.0e-3;
const MIN_LIVE_DRIVE_EXCURSION: f32 = 0.25;
const MAX_PARAM_READBACK_TOL: f32 = 1.0e-5;
const MIN_DIRECT_DRIVE_DIFF_RMS: f32 = 0.05;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;

const SAMPLER_VOICES_4: usize = 4;
const SAMPLER_CUTOFF_NORM: f32 = 0.22;
const SAMPLER_BASE_RES: f32 = 0.12;
const SAMPLER_FILTER_ATTACK_S: f32 = 0.04;
const SAMPLER_FILTER_DECAY_S: f32 = 0.15;
const SAMPLER_FILTER_SUSTAIN: f32 = 0.20;
const SAMPLER_FILTER_RELEASE_S: f32 = 0.20;
const SAMPLER_FILTER_ENV_ST: f32 = 36.0;
const SAMPLER_ZONE_FRAMES: usize = 4_096;
const SAMPLER_SAW_AMP: f32 = 0.50;
const ZONE_ROOT_C4: u8 = 60;
const NOTE_C4: u8 = 60;
const NOTE_C5: u8 = 72;
const NOTE_E4: u8 = 64;
const MIDI_NOTE_MIN: u8 = 0;
const MIDI_NOTE_MAX: u8 = 127;
const VELOCITY_0_9: f32 = 0.90;
const VELOCITY_0_75: f32 = 0.75;
const CC_PORTAMENTO_TIME: u8 = 5;
const CC_PORTAMENTO_SWITCH: u8 = 65;
const CC_RESONANCE: u8 = 71;
const CC71_HIGH_RES: f32 = 0.88;
const CC65_ON: f32 = 1.0;
const CC5_GLIDE_TIME: f32 = 0.14;
const RR_SEQ_LEN_3: u8 = 3;
const ZONE_FREQS_HZ: [f32; 3] = [220.0, 440.0, 880.0];
const BLOCKS_PER_NOTE_STEP: usize = 3;

struct ThreadTrackingAllocator;

static THREAD_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static SUITE_SERIAL_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static TRACK_THREAD: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn record_thread_alloc() {
    if matches!(TRACK_THREAD.try_with(Cell::get), Ok(true)) {
        THREAD_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: Delegates every allocation call directly to `std::alloc::System` while incrementing
// `THREAD_ALLOC_COUNT` when thread-local tracking is enabled.
unsafe impl GlobalAlloc for ThreadTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_thread_alloc();
        // SAFETY: Forwards exact `layout` to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_thread_alloc();
        // SAFETY: Forwards exact `layout` to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_thread_alloc();
        // SAFETY: Forwards exact arguments to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwards exact `ptr` and `layout` to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadTrackingAllocator = ThreadTrackingAllocator;

fn measure_thread_allocs<T>(f: impl FnOnce() -> T) -> (T, usize) {
    THREAD_ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_THREAD.with(|flag| flag.set(true));
    let out = f();
    TRACK_THREAD.with(|flag| flag.set(false));
    (out, THREAD_ALLOC_COUNT.load(Ordering::SeqCst))
}

#[must_use]
fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn diff_rms(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "slice length mismatch in diff_rms");
    let sum_sq: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum();
    (sum_sq / (a.len().max(1) as f64)).sqrt() as f32
}

fn configure_mod_map(center: f32, scale: f32) -> ModMapNode {
    let mut mm = ModMapNode::default();
    mm.activate(SAMPLE_RATE_48K_F64, BLOCK_FRAMES);
    mm.set_parameter(PARAM_CENTER, DataValue::Control(center));
    mm.set_parameter(PARAM_SCALE, DataValue::Control(scale));
    mm.set_parameter(PARAM_LOWER, DataValue::Control(DRIVE_MIN_0_0));
    mm.set_parameter(PARAM_UPPER, DataValue::Control(DRIVE_MAX_10_0));
    mm.set_parameter(
        PARAM_CURVE,
        DataValue::Control(ModMapCurve::Linear.to_f32()),
    );
    mm
}

fn configure_ladder(initial_drive: f32, oversample: f32) -> LadderFilterNode {
    let mut node = LadderFilterNode::default();
    node.activate(SAMPLE_RATE_48K_F64, BLOCK_FRAMES);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(LADDER_CUTOFF_HZ));
    node.set_parameter(PARAM_RES, DataValue::Control(LADDER_RES));
    node.set_parameter(PARAM_DRIVE, DataValue::Control(initial_drive));
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(oversample));
    node
}

fn run_modulated_ladder_pass(
    ladder: &mut LadderFilterNode,
    lfo: &mut LfoNode,
    mod_map: &mut ModMapNode,
    pool: &mut AudioBufferPool,
) -> (Vec<f32>, f32, f32) {
    let ctx_mono = ProcessContext::new(SAMPLE_RATE_48K, MONO_CHANNELS, 0);
    let ctx_stereo = ProcessContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS, 0);
    let mut rendered = Vec::with_capacity(MOD_SWEEP_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    let mut drv_min = f32::INFINITY;
    let mut drv_max = f32::NEG_INFINITY;

    for blk in 0..MOD_SWEEP_BLOCKS {
        let lfo_out = lfo.process_buffer(DataBatch::default(), BLOCK_FRAMES, pool, &ctx_mono);
        let Some(lfo_audio) = lfo_out[0].as_audio().cloned() else {
            panic!("expected LFO audio output");
        };
        lfo_out.return_to_pool(pool);

        let mut mm_in = pool.get_data_batch(1);
        mm_in.truncate(0);
        mm_in.push(DataValue::Audio(lfo_audio));
        let mm_out = mod_map.process_buffer(mm_in, BLOCK_FRAMES, pool, &ctx_mono);
        let Some(drv_audio) = mm_out[0].as_audio().cloned() else {
            panic!("expected ModMap audio output");
        };
        mm_out.return_to_pool(pool);

        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
        let raw_in = in_buf.as_raw_mut();
        for f in 0..BLOCK_FRAMES {
            let t = ((blk * BLOCK_FRAMES + f) as f32) / SAMPLE_RATE_48K;
            let s = INPUT_SINE_AMP_0_65 * (core::f32::consts::TAU * INPUT_SINE_220_HZ * t).sin();
            raw_in[f * STEREO_CHANNELS] = s;
            raw_in[f * STEREO_CHANNELS + 1] = -s;
        }

        let mut batch = pool.get_data_batch(LadderFilterNode::INPUT_COUNT);
        batch.truncate(0);
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::None);
        batch.push(DataValue::None);
        batch.push(DataValue::None);
        batch.push(DataValue::Audio(drv_audio));
        batch.push(DataValue::None);
        batch.push(DataValue::None);

        let out = ladder.process_buffer(batch, BLOCK_FRAMES, pool, &ctx_stereo);
        let Some(out_audio) = out[0].as_audio() else {
            panic!("expected LadderFilterNode audio output");
        };
        rendered.extend_from_slice(out_audio.as_raw());
        out.return_to_pool(pool);

        let Some(DataValue::Control(live_drv)) = ladder.get_parameter(PARAM_DRIVE) else {
            panic!("expected Control readback on LadderFilter.drive");
        };
        drv_min = drv_min.min(live_drv);
        drv_max = drv_max.max(live_drv);
    }

    (rendered, drv_min, drv_max)
}

#[test]
fn test_r55_f01_ladder_filter_audio_rate_drive_single_offset_live_readback_reset_and_size() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(
        core::mem::size_of::<LadderFilterNode>() <= MAX_INLINE_NODE_BYTES,
        "LadderFilterNode exceeded inline size budget: {} > {MAX_INLINE_NODE_BYTES}",
        core::mem::size_of::<LadderFilterNode>()
    );

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_PREWARM_BUFFERS);

    for oversample in [0.0_f32, 1.0_f32] {
        let mut dut = configure_ladder(BASE_DRIVE_1_8, oversample);
        let mut ref_single = configure_ladder(DRIVE_MIN_0_0, oversample);
        let mut ref_double = configure_ladder(DRIVE_MIN_0_0, oversample);

        let mut lfo_dut = LfoNode::default();
        lfo_dut.activate(SAMPLE_RATE_48K_F64, BLOCK_FRAMES);
        lfo_dut.set_parameter(PARAM_RATE, DataValue::Control(LFO_RATE_3_HZ));
        let mut lfo_single = lfo_dut.clone();
        let mut lfo_double = lfo_dut.clone();

        let mut mm_dut = configure_mod_map(BASE_DRIVE_1_8, MOD_SCALE_1_0);
        let mut mm_single = configure_mod_map(BASE_DRIVE_1_8, MOD_SCALE_1_0);
        let mut mm_double = configure_mod_map(DOUBLE_OFFSET_DRIVE_3_6, MOD_SCALE_1_0);

        let (dut_pcm, drv_min, drv_max) =
            run_modulated_ladder_pass(&mut dut, &mut lfo_dut, &mut mm_dut, &mut pool);
        let (single_pcm, _, _) =
            run_modulated_ladder_pass(&mut ref_single, &mut lfo_single, &mut mm_single, &mut pool);
        let (double_pcm, _, _) =
            run_modulated_ladder_pass(&mut ref_double, &mut lfo_double, &mut mm_double, &mut pool);

        let err_vs_single = diff_rms(&dut_pcm, &single_pcm);
        let err_vs_double = diff_rms(&dut_pcm, &double_pcm);
        assert!(
            err_vs_single < MAX_SINGLE_OFFSET_DIFF_RMS,
            "oversample={oversample}: LadderFilter audio drive double-counted static self.drive! \
             diff_vs_single={err_vs_single:.6e} (diff_vs_double={err_vs_double:.6e})"
        );
        assert!(
            err_vs_double > MIN_DOUBLE_OFFSET_DIFF_RMS,
            "oversample={oversample}: single-offset output failed to separate from 3.6 double-offset ({err_vs_double:.6e})"
        );
        assert!(
            drv_max - drv_min > MIN_LIVE_DRIVE_EXCURSION,
            "oversample={oversample}: LadderFilter.get_parameter(\"drive\") stayed frozen across LFO modulation: ({drv_min:.4}..{drv_max:.4})"
        );

        let ((), reset_allocs) = measure_thread_allocs(|| dut.reset());
        assert_eq!(
            reset_allocs, 0,
            "LadderFilterNode::reset() allocated on the audio thread ({reset_allocs} allocs)"
        );
        let Some(DataValue::Control(restored_drive)) = dut.get_parameter(PARAM_DRIVE) else {
            panic!("expected Control readback after LadderFilterNode::reset()");
        };
        assert!(
            (restored_drive - BASE_DRIVE_1_8).abs() <= MAX_PARAM_READBACK_TOL,
            "oversample={oversample}: reset() failed to preserve static self.drive={BASE_DRIVE_1_8}, got {restored_drive}"
        );

        lfo_dut.reset();
        mm_dut.reset();
        let (replay_pcm, _, _) =
            run_modulated_ladder_pass(&mut dut, &mut lfo_dut, &mut mm_dut, &mut pool);
        assert_eq!(dut_pcm.len(), replay_pcm.len());
        let bit_mismatch = dut_pcm
            .iter()
            .zip(&replay_pcm)
            .position(|(a, b)| a.to_bits() != b.to_bits());
        assert!(
            bit_mismatch.is_none(),
            "oversample={oversample}: LadderFilterNode::reset() violated 0.0-ULP replay at sample {bit_mismatch:?}"
        );
    }

    // (c) Direct audio drive (0.0 vs 9.0 with default drive = 0.0) on FilterSelectionNode
    let mut sel_clean = FilterSelectionNode::default();
    sel_clean.activate_impl(SAMPLE_RATE_44K1_F64, BLOCK_FRAMES);
    sel_clean.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(DRIVE_MIN_0_0));
    let mut sel_driven = FilterSelectionNode::default();
    sel_driven.activate_impl(SAMPLE_RATE_44K1_F64, BLOCK_FRAMES);
    sel_driven.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(DRIVE_MIN_0_0));

    let ctx_44k = ProcessContext::new(SAMPLE_RATE_44K1, MONO_CHANNELS, 0);
    let mut clean_tail = Vec::new();
    let mut driven_tail = Vec::new();
    for blk in 0..DIRECT_DRIVE_BLOCKS {
        let mut in_clean = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        let mut in_driven = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        for f in 0..BLOCK_FRAMES {
            let t = ((blk * BLOCK_FRAMES + f) as f32) / SAMPLE_RATE_44K1;
            let s = INPUT_SINE_AMP_0_70 * (core::f32::consts::TAU * INPUT_SINE_440_HZ * t).sin();
            in_clean.as_raw_mut()[f] = s;
            in_driven.as_raw_mut()[f] = s;
        }
        let mut drv_zero = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        drv_zero.as_raw_mut().fill(DRIVE_MIN_0_0);
        let mut drv_high = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        drv_high.as_raw_mut().fill(DIRECT_HIGH_DRIVE_9_0);

        let out_c = sel_clean.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_clean),
                DataValue::Control(DRIVE_MIN_0_0),
                DataValue::Control(DIRECT_CUTOFF_16K_HZ),
                DataValue::Control(DRIVE_MIN_0_0),
                DataValue::Audio(drv_zero),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_44k,
        );
        let Some(clean_ab) = out_c[0].as_audio() else {
            panic!("expected clean FilterSelectionNode audio");
        };
        clean_tail.clear();
        clean_tail.extend_from_slice(clean_ab.as_raw());
        out_c.return_to_pool(&mut pool);

        let out_d = sel_driven.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_driven),
                DataValue::Control(DRIVE_MIN_0_0),
                DataValue::Control(DIRECT_CUTOFF_16K_HZ),
                DataValue::Control(DRIVE_MIN_0_0),
                DataValue::Audio(drv_high),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_44k,
        );
        let Some(driven_ab) = out_d[0].as_audio() else {
            panic!("expected driven FilterSelectionNode audio");
        };
        driven_tail.clear();
        driven_tail.extend_from_slice(driven_ab.as_raw());
        out_d.return_to_pool(&mut pool);
    }

    let direct_diff = diff_rms(&clean_tail, &driven_tail);
    assert!(
        direct_diff > MIN_DIRECT_DRIVE_DIFF_RMS,
        "FilterSelectionNode direct audio drive (9.0 vs 0.0) diff_rms={direct_diff} <= {MIN_DIRECT_DRIVE_DIFF_RMS}"
    );
}

fn build_articulated_sampler(mode: RoundRobinMode) -> SamplerNode {
    let mut smp = SamplerNode::new(SAMPLER_VOICES_4);
    smp.activate(SAMPLE_RATE_44K1_F64, BLOCK_FRAMES);
    smp.cutoff = SAMPLER_CUTOFF_NORM;
    smp.resonance = SAMPLER_BASE_RES;
    smp.filter_attack = SAMPLER_FILTER_ATTACK_S;
    smp.filter_decay = SAMPLER_FILTER_DECAY_S;
    smp.filter_sustain = SAMPLER_FILTER_SUSTAIN;
    smp.filter_release = SAMPLER_FILTER_RELEASE_S;
    smp.filter_env_amount = SAMPLER_FILTER_ENV_ST;
    smp.set_round_robin_mode(mode);

    for (pos, &hz) in ZONE_FREQS_HZ.iter().enumerate() {
        let pcm: Vec<f32> = (0..SAMPLER_ZONE_FRAMES)
            .map(|i| (2.0 * ((i as f32) * hz / SAMPLE_RATE_44K1).fract() - 1.0) * SAMPLER_SAW_AMP)
            .collect();
        smp.push_zone_with_articulation(
            SampleZone {
                data: SampleData::Ram(Arc::new(pcm)),
                sample_rate: SAMPLE_RATE_44K1,
                channels: 1,
                root_note: ZONE_ROOT_C4,
                note_range: (MIDI_NOTE_MIN, MIDI_NOTE_MAX),
                velocity_range: (0.0, 1.0),
                loop_mode: LoopMode::Forward,
                ..SampleZone::default()
            },
            SampleZoneArticulation {
                rr_group: 0,
                seq_position: pos as u8,
                seq_length: RR_SEQ_LEN_3,
                ..SampleZoneArticulation::default()
            },
        );
    }
    smp
}

fn run_sampler_articulation_sequence(
    node: &mut SamplerNode,
    pool: &mut AudioBufferPool,
    with_midi_ccs: bool,
) -> Vec<f32> {
    let ctx = ProcessContext::new(SAMPLE_RATE_44K1, STEREO_CHANNELS, 0);
    let mut out = Vec::with_capacity(3 * BLOCKS_PER_NOTE_STEP * BLOCK_FRAMES * STEREO_CHANNELS);

    if with_midi_ccs {
        for ev in [
            MidiEvent::ControlChange {
                channel: 0,
                controller: CC_RESONANCE,
                value: CC71_HIGH_RES,
            },
            MidiEvent::ControlChange {
                channel: 0,
                controller: CC_PORTAMENTO_SWITCH,
                value: CC65_ON,
            },
            MidiEvent::ControlChange {
                channel: 0,
                controller: CC_PORTAMENTO_TIME,
                value: CC5_GLIDE_TIME,
            },
        ] {
            node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: ev,
            });
        }
    }

    for (note, vel) in [
        (NOTE_C4, VELOCITY_0_9),
        (NOTE_C5, VELOCITY_0_9),
        (NOTE_E4, VELOCITY_0_75),
    ] {
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: vel,
            },
        });
        for _ in 0..BLOCKS_PER_NOTE_STEP {
            let batch = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, pool, &ctx);
            let Some(audio) = batch[0].as_audio() else {
                panic!("expected SamplerNode stereo audio output");
            };
            out.extend_from_slice(audio.as_raw());
            batch.return_to_pool(pool);
        }
    }

    out
}

#[test]
fn test_r55_f02_sampler_reset_zero_ulp_determinism_across_rr_random_filter_env_and_midi_ccs() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_PREWARM_BUFFERS);

    for mode in [
        RoundRobinMode::Cycle,
        RoundRobinMode::Random,
        RoundRobinMode::RandomNoRepeat,
    ] {
        let mut smp = build_articulated_sampler(mode);
        let take1 = run_sampler_articulation_sequence(&mut smp, &mut pool, true);
        assert!(
            compute_rms(&take1) > MIN_AUDIBLE_RMS,
            "SamplerNode ({mode:?}) rendered near-silence"
        );

        pool.set_expansion_policy(false);
        set_allow_pool_expansion(false);
        let ((), reset_allocs) = measure_thread_allocs(|| smp.reset());
        set_allow_pool_expansion(true);
        pool.set_expansion_policy(true);
        assert_eq!(
            reset_allocs, 0,
            "SamplerNode::reset() ({mode:?}) allocated on the RT thread ({reset_allocs} allocs)"
        );
        assert_eq!(
            smp.zones.len(),
            ZONE_FREQS_HZ.len(),
            "SamplerNode::reset() must preserve loaded sample zones"
        );
        assert!(
            (smp.cutoff - SAMPLER_CUTOFF_NORM).abs() <= MAX_PARAM_READBACK_TOL
                && (smp.filter_env_amount - SAMPLER_FILTER_ENV_ST).abs() <= MAX_PARAM_READBACK_TOL,
            "SamplerNode::reset() mutated user filter parameters"
        );

        let take2 = run_sampler_articulation_sequence(&mut smp, &mut pool, true);
        assert_eq!(take1.len(), take2.len());
        if let Some(idx) = take1
            .iter()
            .zip(&take2)
            .position(|(a, b)| a.to_bits() != b.to_bits())
        {
            let max_diff = take1
                .iter()
                .zip(&take2)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            panic!(
                "SamplerNode::reset() ({mode:?}) violated 0.0-ULP determinism at sample {idx}: \
                 take1={} (0x{:08x}) vs take2={} (0x{:08x}), max_diff={max_diff:.6e}",
                take1[idx],
                take1[idx].to_bits(),
                take2[idx],
                take2[idx].to_bits()
            );
        }

        // Also verify CC 71 / CC 65 / CC 5 overrides do not leak into an un-CC'd replay after reset()
        let ((), reset_allocs_2) = measure_thread_allocs(|| smp.reset());
        assert_eq!(reset_allocs_2, 0);
        let after_cc_reset = run_sampler_articulation_sequence(&mut smp, &mut pool, false);

        let mut fresh_smp = build_articulated_sampler(mode);
        let fresh_clean = run_sampler_articulation_sequence(&mut fresh_smp, &mut pool, false);
        assert_eq!(after_cc_reset.len(), fresh_clean.len());
        let cc_leak = after_cc_reset
            .iter()
            .zip(&fresh_clean)
            .position(|(a, b)| a.to_bits() != b.to_bits());
        assert!(
            cc_leak.is_none(),
            "SamplerNode::reset() ({mode:?}) leaked prior CC 71/65/5 or voice state vs fresh instance at sample {cc_leak:?}"
        );
    }
}

fn assert_zero_ulp_stereo_eq(actual: &[f32], expected: &[f32], label: &str) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{label}: buffer length mismatch"
    );
    if let Some(idx) = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a.to_bits() != b.to_bits())
    {
        let max_diff = actual
            .iter()
            .zip(expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        panic!(
            "{label} violated 0.0-ULP parity at sample {idx}: \
             actual={} (0x{:08x}) vs expected={} (0x{:08x}), max_diff={max_diff:.6e}",
            actual[idx],
            actual[idx].to_bits(),
            expected[idx],
            expected[idx].to_bits()
        );
    }
}

#[test]
fn test_r56_f04_sampler_trigger_note_message_before_process_resets_rr_and_rng_zero_ulp() {
    const CUSTOM_PRE_TRIGGER_RNG_SEED: u32 = 0x1357_9BDF;
    const TRIGGER_PAD_0: usize = 0;

    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(
        core::mem::size_of::<SamplerNode>() <= MAX_INLINE_NODE_BYTES,
        "SamplerNode inline size {} B > {MAX_INLINE_NODE_BYTES} B",
        core::mem::size_of::<SamplerNode>()
    );
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_PREWARM_BUFFERS);

    let mut unplayed_seeded = build_articulated_sampler(RoundRobinMode::Random);
    unplayed_seeded.voice_rng_state = CUSTOM_PRE_TRIGGER_RNG_SEED;
    unplayed_seeded.reset();
    assert_eq!(
        unplayed_seeded.voice_rng_state, CUSTOM_PRE_TRIGGER_RNG_SEED,
        "SamplerNode::reset() must preserve custom pre-trigger voice_rng_state when zero voices triggered"
    );

    for mode in [
        RoundRobinMode::Cycle,
        RoundRobinMode::Random,
        RoundRobinMode::RandomNoRepeat,
    ] {
        let mut fresh_smp = build_articulated_sampler(mode);
        let fresh_out = run_sampler_articulation_sequence(&mut fresh_smp, &mut pool, false);
        assert!(
            compute_rms(&fresh_out) > MIN_AUDIBLE_RMS,
            "Fresh SamplerNode ({mode:?}) rendered near-silence"
        );

        let mut msg_smp = build_articulated_sampler(mode);
        msg_smp.handle_message(GraphMessage::TriggerNote {
            note: NOTE_C4,
            velocity: VELOCITY_0_9,
        });
        pool.set_expansion_policy(false);
        set_allow_pool_expansion(false);
        let ((), reset_allocs) = measure_thread_allocs(|| msg_smp.reset());
        set_allow_pool_expansion(true);
        pool.set_expansion_policy(true);
        assert_eq!(
            reset_allocs, 0,
            "SamplerNode::reset() ({mode:?}) after TriggerNote allocated {reset_allocs} times on RT thread"
        );

        let after_msg_reset = run_sampler_articulation_sequence(&mut msg_smp, &mut pool, false);
        assert_zero_ulp_stereo_eq(
            &after_msg_reset,
            &fresh_out,
            &format!("SamplerNode ({mode:?}) GraphMessage::TriggerNote before process() + reset()"),
        );

        let mut pad_smp = build_articulated_sampler(mode);
        pad_smp.handle_message(GraphMessage::TriggerPad(TRIGGER_PAD_0));
        pool.set_expansion_policy(false);
        set_allow_pool_expansion(false);
        let ((), pad_reset_allocs) = measure_thread_allocs(|| pad_smp.reset());
        set_allow_pool_expansion(true);
        pool.set_expansion_policy(true);
        assert_eq!(pad_reset_allocs, 0);
        let after_pad_reset = run_sampler_articulation_sequence(&mut pad_smp, &mut pool, false);
        assert_zero_ulp_stereo_eq(
            &after_pad_reset,
            &fresh_out,
            &format!("SamplerNode ({mode:?}) GraphMessage::TriggerPad before process() + reset()"),
        );

        let mut direct_pad_smp = build_articulated_sampler(mode);
        direct_pad_smp.handle_trigger_pad(TRIGGER_PAD_0);
        let ((), direct_pad_allocs) = measure_thread_allocs(|| direct_pad_smp.reset());
        assert_eq!(direct_pad_allocs, 0);
        let direct_pad_smp_out =
            run_sampler_articulation_sequence(&mut direct_pad_smp, &mut pool, false);
        assert_zero_ulp_stereo_eq(
            &direct_pad_smp_out,
            &fresh_out,
            &format!("SamplerNode ({mode:?}) handle_trigger_pad before process() + reset()"),
        );
    }
}

const SAMPLE_RATE_96K: f32 = 96_000.0;
const SAMPLE_RATE_96K_F64: f64 = 96_000.0;
const REVERB_TEST_BLOCKS: usize = 4;
const REVERB_SINGLE_BLOCK: usize = 1;
const REVERB_POOL_WARM_128: usize = 128;
const REVERB_MIX_NONDEFAULT: f32 = 0.80;
const REVERB_DECAY_NONDEFAULT: f32 = 0.72;
const REVERB_DAMPING_NONDEFAULT: f32 = 0.28;
const REVERB_WIDTH_NONDEFAULT: f32 = 1.35;
const REVERB_SEND_NONDEFAULT: f32 = 0.85;
const REVERB_PREDELAY_MS: f32 = 12.0;
const REVERB_TENSION_NONDEFAULT: f32 = 0.70;
const REVERB_SHIMMER_NONDEFAULT: f32 = 0.75;
const REVERB_IN_AMP_L: f32 = 0.40;
const REVERB_IN_AMP_R: f32 = 0.20;
const REVERB_MIDSTREAM_MIX: f32 = 0.15;
const REVERB_DC_TEST_LEVEL: f32 = 0.50;
const REVERB_MAX_SMOOTH_STEP: f32 = 0.08;

fn configure_reverb_nondefault(sr_f64: f64, mode: ReverbMode) -> ReverbNode {
    let mode_f32 = match mode {
        ReverbMode::Fdn => 0.0,
        ReverbMode::Spring => 1.0,
        ReverbMode::Shimmer => 2.0,
        ReverbMode::Plate => 3.0,
        ReverbMode::Gated => 4.0,
    };
    let mut rev = ReverbNode::default();
    rev.activate(sr_f64, BLOCK_FRAMES);
    rev.set_parameter(PARAM_MODE, DataValue::Control(mode_f32));
    rev.set_parameter(PARAM_MIX, DataValue::Control(REVERB_MIX_NONDEFAULT));
    rev.set_parameter(PARAM_DECAY, DataValue::Control(REVERB_DECAY_NONDEFAULT));
    rev.set_parameter(PARAM_DAMPING, DataValue::Control(REVERB_DAMPING_NONDEFAULT));
    rev.set_parameter(PARAM_WIDTH, DataValue::Control(REVERB_WIDTH_NONDEFAULT));
    rev.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(REVERB_SEND_NONDEFAULT));
    rev.set_parameter(PARAM_PRE_DELAY, DataValue::Control(REVERB_PREDELAY_MS));
    rev.set_parameter(PARAM_TENSION, DataValue::Control(REVERB_TENSION_NONDEFAULT));
    rev.set_parameter(PARAM_SHIMMER, DataValue::Control(REVERB_SHIMMER_NONDEFAULT));
    rev
}

fn render_reverb_stereo_blocks(
    node: &mut ReverbNode,
    pool: &mut AudioBufferPool,
    sr: f32,
    blocks: usize,
) -> Vec<f32> {
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES * STEREO_CHANNELS);
    for blk in 0..blocks {
        let mut ib = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
        let raw = ib.as_raw_mut();
        for f in 0..BLOCK_FRAMES {
            let t = ((blk * BLOCK_FRAMES + f) as f32) / sr;
            raw[f * STEREO_CHANNELS] =
                REVERB_IN_AMP_L * (core::f32::consts::TAU * INPUT_SINE_440_HZ * t).sin();
            raw[f * STEREO_CHANNELS + 1] =
                REVERB_IN_AMP_R * (core::f32::consts::TAU * INPUT_SINE_220_HZ * t).cos();
        }
        let mut batch = pool.get_data_batch(1);
        batch.truncate(0);
        batch.push(DataValue::Audio(ib));
        let rendered = node.process_buffer(batch, BLOCK_FRAMES, pool, &ctx);
        let Some(audio) = rendered[0].as_audio() else {
            panic!("expected stereo Audio output from ReverbNode");
        };
        out.extend_from_slice(audio.as_raw());
        rendered.return_to_pool(pool);
    }
    out
}

fn assert_reverb_nan_recovery_and_midstream_smoothing(
    node: &mut ReverbNode,
    pool: &mut AudioBufferPool,
    sr: f32,
    sr_f64: f64,
    mode: ReverbMode,
    run1_ref: &[f32],
) {
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut nan_ib = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    nan_ib.as_raw_mut().fill(f32::NAN);
    nan_ib.as_raw_mut()[0] = f32::INFINITY;
    nan_ib.as_raw_mut()[1] = f32::NEG_INFINITY;
    let nan_out = node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(nan_ib),
            DataValue::Control(f32::NAN),
            DataValue::Control(f32::INFINITY),
            DataValue::Control(f32::NEG_INFINITY),
        ]),
        BLOCK_FRAMES,
        pool,
        &ctx,
    );
    let Some(nan_ab) = nan_out[0].as_audio() else {
        panic!("expected Audio output from ReverbNode on NaN/Inf input");
    };
    assert!(
        nan_ab.as_raw().iter().all(|x| x.is_finite()),
        "ReverbNode@{sr}Hz ({mode:?}) emitted non-finite output on immediate NaN/Inf block"
    );
    nan_out.return_to_pool(pool);

    let post_nan = render_reverb_stereo_blocks(node, pool, sr, REVERB_TEST_BLOCKS);
    assert!(
        post_nan.iter().all(|x| x.is_finite()) && compute_rms(&post_nan) > MIN_AUDIBLE_RMS,
        "ReverbNode@{sr}Hz ({mode:?}) failed tank recovery after NaN/Inf block"
    );

    node.reset();
    let run3 = render_reverb_stereo_blocks(node, pool, sr, REVERB_TEST_BLOCKS);
    assert_zero_ulp_stereo_eq(
        &run3,
        run1_ref,
        &format!("ReverbNode@{sr}Hz ({mode:?}) post-NaN reset() Run 3 vs Run 1"),
    );

    let mut ramp_node = configure_reverb_nondefault(sr_f64, mode);
    let mut dc_in_a = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    dc_in_a.as_raw_mut().fill(REVERB_DC_TEST_LEVEL);
    let out_a = ramp_node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(dc_in_a)]),
        BLOCK_FRAMES,
        pool,
        &ctx,
    );
    let Some(ab_a) = out_a[0].as_audio() else {
        panic!("expected Audio output on pre-ramp block");
    };
    let prev_last_l = ab_a.as_raw()[(BLOCK_FRAMES - 1) * STEREO_CHANNELS];
    out_a.return_to_pool(pool);

    ramp_node.set_parameter(PARAM_MIX, DataValue::Control(REVERB_MIDSTREAM_MIX));
    let mut dc_in_b = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    dc_in_b.as_raw_mut().fill(REVERB_DC_TEST_LEVEL);
    let out_b = ramp_node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(dc_in_b)]),
        BLOCK_FRAMES,
        pool,
        &ctx,
    );
    let Some(ab_b) = out_b[0].as_audio() else {
        panic!("expected Audio output on mid-stream ramp block");
    };
    let next_first_l = ab_b.as_raw()[0];
    out_b.return_to_pool(pool);
    assert!(
        (next_first_l - prev_last_l).abs() < REVERB_MAX_SMOOTH_STEP,
        "ReverbNode@{sr}Hz ({mode:?}) mid-stream mix change stepped discontinuously: {prev_last_l} -> {next_first_l}"
    );
}

#[test]
fn test_r58_f04_reverb_cold_start_and_reset_zero_ulp_determinism_across_44k1_48k_96k_and_modes() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(
        core::mem::size_of::<ReverbNode>() <= MAX_INLINE_NODE_BYTES,
        "ReverbNode inline size {} B > {MAX_INLINE_NODE_BYTES} B",
        core::mem::size_of::<ReverbNode>()
    );

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(REVERB_POOL_WARM_128);

    for (sr, sr_f64) in [
        (SAMPLE_RATE_44K1, SAMPLE_RATE_44K1_F64),
        (SAMPLE_RATE_48K, SAMPLE_RATE_48K_F64),
        (SAMPLE_RATE_96K, SAMPLE_RATE_96K_F64),
    ] {
        for mode in [ReverbMode::Fdn, ReverbMode::Spring, ReverbMode::Shimmer] {
            let mut rev = configure_reverb_nondefault(sr_f64, mode);
            let run1 = render_reverb_stereo_blocks(&mut rev, &mut pool, sr, REVERB_TEST_BLOCKS);
            assert!(
                compute_rms(&run1) > MIN_AUDIBLE_RMS,
                "ReverbNode@{sr}Hz ({mode:?}) rendered near-silence"
            );

            rev.reset();
            let run2 = render_reverb_stereo_blocks(&mut rev, &mut pool, sr, REVERB_TEST_BLOCKS);
            assert_zero_ulp_stereo_eq(
                &run2,
                &run1,
                &format!("ReverbNode@{sr}Hz ({mode:?}) post-reset() Run 2 vs cold-start Run 1"),
            );

            let hot_ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
            pool.set_expansion_policy(false);
            set_allow_pool_expansion(false);
            let ((), rt_allocs) = measure_thread_allocs(|| {
                rev.reset();
                let mut ib = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
                ib.as_raw_mut().fill(REVERB_IN_AMP_R);
                let mut batch = pool.get_data_batch(REVERB_SINGLE_BLOCK);
                batch.truncate(0);
                batch.push(DataValue::Audio(ib));
                let out = rev.process_buffer(batch, BLOCK_FRAMES, &mut pool, &hot_ctx);
                out.return_to_pool(&mut pool);
            });
            set_allow_pool_expansion(true);
            pool.set_expansion_policy(true);
            assert_eq!(
                rt_allocs, 0,
                "ReverbNode@{sr}Hz ({mode:?}) allocated {rt_allocs} times during reset() + hot block"
            );

            rev.reset();
            let _rewarm = render_reverb_stereo_blocks(&mut rev, &mut pool, sr, REVERB_TEST_BLOCKS);
            assert_reverb_nan_recovery_and_midstream_smoothing(
                &mut rev, &mut pool, sr, sr_f64, mode, &run1,
            );
        }
    }
}
