#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]
//! `SamplerNode`, `LiveLooperNode`, and `HowlerNode` memory-budget and DSP invariants.
//!
//! - `SamplerNode`: `< 64 KB` factory heap (`default()` & `new(16)`), `<= 1,024 B` inline struct,
//!   `zones.capacity() >= 16`, `new_embedded(8)` `EMBEDDED_PREALLOC_ZONES` (`32`) + `0` RT allocs,
//!   CC 71 resonance + CC 65 / CC 5 portamento glide, `volume_smoother` / `pan_smoother` click-free
//!   parameter steps, and `LoadSampleZones` loop-mode inheritance + GC retirement.
//! - `LiveLooperNode`: `< 1,024 B` inline struct, `speed = 2.0x` & `reverse = 1.0` varispeed
//!   multi-frame overdub without skipped frames, and `NaN` / `+-Inf` audio & modulation sanitization.
//! - `HowlerNode`: `0.0`-ULP deterministic `reset()` (`HOWLER_DEFAULT_RNG_SEED`) restoring latched
//!   MIDI overrides, `MIDI_IN_PORT` (`10`) pitch wire + `"pitch"` offset, and 4 distinct models.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    AudioCommand, AudioThreadState, CommandQueue,
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AutomationBuffer, DataBatch, DataValue, ExecutionUnit, GraphMessage, GraphNode, LoopMode,
        NodeId, ProcessContext,
    },
    modules::{
        howler::{HOWLER_DEFAULT_RNG_SEED, HowlerNode},
        live_looper::{LiveLooperCommand, LiveLooperNode},
        sampler::{
            SampleData, SampleZone, SamplerNode,
            node::{
                EMBEDDED_GARBAGE_QUEUE_CAPACITY, EMBEDDED_PREALLOC_ZONES,
                HOST_GARBAGE_QUEUE_CAPACITY, MipMapPolicy, NUM_MIDI_NOTES,
            },
        },
        sequencer::SequencerNode,
    },
    status::StatusUpdate,
};

const MAX_INLINE_NODE_BYTES: usize = 1_024;
const MAX_EMBEDDED_SAMPLER_FACTORY_HEAP_BYTES: usize = 64 * 1_024;
const MAX_HOST_SAMPLER_FACTORY_HEAP_BYTES: usize = 160 * 1_024;
const MIN_DEFAULT_SAMPLER_ZONE_CAP: usize = 16;
const DEFAULT_SAMPLER_VOICES: usize = 16;
const EMBEDDED_TEST_VOICES: usize = 8;
const SMALL_SAMPLER_VOICES: usize = 4;
const SAMPLE_RATE_44K_F64: f64 = 44_100.0;
const SAMPLE_RATE_44K: f32 = 44_100.0;
const MONO_CHANNELS: usize = 1;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;
const HALF_BLOCK_FRAMES: usize = 128;
const STOP_FRAMES: usize = 4;
const BASE_DRUM_NOTE: u8 = 36;
const PAD_COUNT: u8 = 16;
const A4_NOTE: u8 = 69;
const A5_NOTE: u8 = 81;
const A3_NOTE: u8 = 57;
const A4_HZ: f32 = 440.0;
const CUTOFF_PEAK_HZ: f32 = 1_320.0;
const NORMALIZED_CUTOFF_SCALE_HZ: f32 = 18_000.0;
const CC_PORTAMENTO_TIME: u8 = 5;
const CC_PORTAMENTO_SWITCH: u8 = 65;
const CC_RESONANCE: u8 = 71;
const CC_CUTOFF: u8 = 74;
const MAX_SMOOTH_STEP_DELTA: f32 = 0.08;

struct ThreadTrackingAllocator;

static THREAD_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static THREAD_ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static TEST_SERIAL_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static TRACK_THREAD: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn record_thread_alloc(bytes: usize) {
    if matches!(TRACK_THREAD.try_with(Cell::get), Ok(true)) {
        THREAD_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        THREAD_ALLOC_BYTES.fetch_add(bytes, Ordering::Relaxed);
    }
}

// SAFETY: Delegates every allocation directly to `std::alloc::System` while counting thread-local
// allocations inside `measure_thread_allocs`.
unsafe impl GlobalAlloc for ThreadTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_thread_alloc(layout.size());
        // SAFETY: Forwards exact `layout` to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_thread_alloc(layout.size());
        // SAFETY: Forwards exact `layout` to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_thread_alloc(new_size);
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

fn measure_thread_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    THREAD_ALLOC_COUNT.store(0, Ordering::SeqCst);
    THREAD_ALLOC_BYTES.store(0, Ordering::SeqCst);
    TRACK_THREAD.with(|flag| flag.set(true));
    let out = f();
    TRACK_THREAD.with(|flag| flag.set(false));
    (
        out,
        THREAD_ALLOC_COUNT.load(Ordering::SeqCst),
        THREAD_ALLOC_BYTES.load(Ordering::SeqCst),
    )
}

#[must_use]
fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f32 = samples.iter().map(|s| s * s).sum();
    (energy / (samples.len() as f32)).sqrt()
}

#[must_use]
fn goertzel_power(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    if signal.is_empty() {
        return 0.0;
    }
    let n = signal.len() as f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
    for (i, &x) in signal.iter().enumerate() {
        let hann = 0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) / n).cos();
        let s = f64::from(x) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2
}

#[must_use]
fn rising_zero_crossings(samples: &[f32]) -> Vec<f32> {
    let mut out = Vec::new();
    for idx in 1..samples.len() {
        let prev = samples[idx - 1];
        let curr = samples[idx];
        if prev <= 0.0 && curr > 0.0 {
            let denom = (curr - prev).max(1.0e-9);
            out.push(((idx - 1) as f32) + (-prev / denom));
        }
    }
    out
}

#[must_use]
fn looper_combined_sample(looper: &LiveLooperNode, sample_idx: usize) -> f32 {
    let base = looper.base_buffer.get(sample_idx).copied().unwrap_or(0.0);
    let mut sum = base;
    for logical in 0..looper.active_layers {
        if !looper.layer_mutes[logical] {
            let phys = (looper.oldest_layer_idx + logical) % looper.layers.len();
            if let Some(&val) = looper.layers[phys].get(sample_idx) {
                sum += val;
            }
        }
    }
    sum
}

#[test]
fn test_m37_0_sampler_heap_budget_and_embedded_zero_rt_alloc() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(core::mem::size_of::<SamplerNode>() <= MAX_INLINE_NODE_BYTES);

    let (embedded16, _, emb16_bytes) =
        measure_thread_allocs(|| SamplerNode::new_embedded(DEFAULT_SAMPLER_VOICES));
    assert_eq!(embedded16.max_voices, DEFAULT_SAMPLER_VOICES);
    assert_eq!(embedded16.zones.capacity(), EMBEDDED_PREALLOC_ZONES);
    assert_eq!(
        embedded16.zone_articulations.capacity(),
        EMBEDDED_PREALLOC_ZONES
    );
    assert_eq!(
        embedded16
            .garbage_tx
            .as_ref()
            .expect("garbage_tx")
            .0
            .slots(),
        EMBEDDED_GARBAGE_QUEUE_CAPACITY
    );
    assert!(emb16_bytes < MAX_EMBEDDED_SAMPLER_FACTORY_HEAP_BYTES);

    for (host_sampler, _, host_bytes) in [
        measure_thread_allocs(SamplerNode::default),
        measure_thread_allocs(|| SamplerNode::new(DEFAULT_SAMPLER_VOICES)),
    ] {
        assert_eq!(host_sampler.max_voices, DEFAULT_SAMPLER_VOICES);
        assert_eq!(host_sampler.zones.capacity(), NUM_MIDI_NOTES);
        assert_eq!(host_sampler.zone_articulations.capacity(), NUM_MIDI_NOTES);
        assert_eq!(
            host_sampler
                .garbage_tx
                .as_ref()
                .expect("garbage_tx")
                .0
                .slots(),
            HOST_GARBAGE_QUEUE_CAPACITY
        );
        assert!(host_bytes < MAX_HOST_SAMPLER_FACTORY_HEAP_BYTES);
    }

    let host8 = SamplerNode::new(EMBEDDED_TEST_VOICES);
    assert!(host8.zones.capacity() >= MIN_DEFAULT_SAMPLER_ZONE_CAP);
    assert!(host8.zone_articulations.capacity() >= MIN_DEFAULT_SAMPLER_ZONE_CAP);

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(64);
    let mut embedded = SamplerNode::new_embedded(EMBEDDED_TEST_VOICES);
    assert_eq!(embedded.mip_map_policy, MipMapPolicy::ZeroAllocDirect);
    embedded.activate(SAMPLE_RATE_44K_F64, BLOCK_FRAMES);
    assert_eq!(embedded.zones.capacity(), EMBEDDED_PREALLOC_ZONES);
    assert_eq!(
        embedded.zone_articulations.capacity(),
        EMBEDDED_PREALLOC_ZONES
    );

    let pad_arcs: [Arc<Vec<f32>>; PAD_COUNT as usize] =
        core::array::from_fn(|p| Arc::new(vec![0.25 * (f32::from(p as u8 + 1) / 16.0); 512]));
    let ctx = ProcessContext::new(SAMPLE_RATE_44K, STEREO_CHANNELS, 0);

    pool.set_expansion_policy(false);
    set_allow_pool_expansion(false);
    let ((), rt_alloc_count, rt_alloc_bytes) = measure_thread_allocs(|| {
        for (pad_idx, arc) in pad_arcs.iter().enumerate() {
            embedded.handle_message(GraphMessage::LoadSample {
                note: BASE_DRUM_NOTE + (pad_idx as u8),
                data: Arc::clone(arc),
                sample_rate: Some(SAMPLE_RATE_44K),
                channels: Some(STEREO_CHANNELS),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            });
        }
        embedded.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: BASE_DRUM_NOTE,
                velocity: 0.9,
            },
        });
        let out = embedded.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    });
    pool.set_expansion_policy(true);
    set_allow_pool_expansion(true);
    assert_eq!(
        rt_alloc_count, 0,
        "Embedded SamplerNode allocated {rt_alloc_count} times ({rt_alloc_bytes} B) on RT path"
    );
}

#[test]
fn test_m37_0_sampler_zone_loop_inheritance_and_volume_pan_smoothers() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut zone_node = SamplerNode::new(SMALL_SAMPLER_VOICES);
    zone_node.handle_message(GraphMessage::SetLoopMode(LoopMode::Forward));
    zone_node.handle_message(GraphMessage::LoadSampleZones {
        zones: vec![SampleZone {
            data: SampleData::Ram(Arc::new(vec![0.5_f32; 256])),
            loop_mode: LoopMode::Off,
            ..SampleZone::default()
        }],
    });
    assert_eq!(zone_node.zones[0].loop_mode, LoopMode::Forward);
    zone_node.handle_message(GraphMessage::LoadSampleZones {
        zones: vec![SampleZone {
            data: SampleData::Ram(Arc::new(vec![0.3_f32; 256])),
            loop_mode: LoopMode::Off,
            ..SampleZone::default()
        }],
    });
    assert!(matches!(
        zone_node.poll_status(),
        Some(StatusUpdate::GarbageCollection { .. })
    ));

    let mut smooth_node = SamplerNode::new(SMALL_SAMPLER_VOICES);
    smooth_node.attack = 0.0;
    smooth_node.vel_to_cutoff = 0.0;
    smooth_node.vel_to_cutoff_st = 0.0;
    smooth_node.zones.push(SampleZone {
        data: SampleData::Ram(Arc::new(vec![0.8_f32; 4_096])),
        sample_rate: SAMPLE_RATE_44K,
        root_note: A4_NOTE,
        loop_mode: LoopMode::Forward,
        ..SampleZone::default()
    });
    let st_ctx = ProcessContext::new(SAMPLE_RATE_44K, STEREO_CHANNELS, 0);
    let mut trig = pool.get_midi_buffer();
    trig.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: A4_NOTE,
            velocity: 1.0,
        },
    });
    let warm_out = smooth_node.process_buffer(
        DataBatch::new(vec![
            DataValue::Midi(trig),
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(-1.0),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &st_ctx,
    );
    let Some(warm_audio) = warm_out[0].as_audio() else {
        panic!("Expected warm stereo audio");
    };
    let prev_last_l = warm_audio.as_raw()[(BLOCK_FRAMES - 1) * STEREO_CHANNELS];
    warm_out.return_to_pool(&mut pool);

    let step_out = smooth_node.process_buffer(
        DataBatch::new(vec![
            DataValue::Midi(pool.get_midi_buffer()),
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &st_ctx,
    );
    let Some(step_audio) = step_out[0].as_audio() else {
        panic!("Expected stepped stereo audio");
    };
    let boundary_jump = (step_audio.as_raw()[0] - prev_last_l).abs();
    assert!(
        boundary_jump < MAX_SMOOTH_STEP_DELTA,
        "volume_smoother/pan_smoother must prevent single-sample zipper step (jump={boundary_jump})"
    );
    step_out.return_to_pool(&mut pool);
}

#[test]
fn test_m37_0_sampler_cc71_resonance_and_cc65_cc5_portamento_glide() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let saw_pcm: Arc<Vec<f32>> = Arc::new(
        (0..22_050)
            .map(|i| (2.0 * (((i as f32) * A4_HZ / SAMPLE_RATE_44K).fract()) - 1.0) * 0.6)
            .collect(),
    );
    let mut render_cc71 = |cc71: f32| -> f64 {
        let mut node = SamplerNode::new(SMALL_SAMPLER_VOICES);
        node.cutoff = CUTOFF_PEAK_HZ / NORMALIZED_CUTOFF_SCALE_HZ;
        node.resonance = 0.0;
        node.vel_to_cutoff = 0.0;
        node.vel_to_cutoff_st = 0.0;
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::clone(&saw_pcm)),
            sample_rate: SAMPLE_RATE_44K,
            root_note: A4_NOTE,
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });
        let ctx = ProcessContext::new(SAMPLE_RATE_44K, MONO_CHANNELS, 0);
        let mut out_samples = Vec::new();
        for blk in 0..6 {
            let mut midi = pool.get_midi_buffer();
            if blk == 0 {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: A4_NOTE,
                        velocity: 1.0,
                    },
                });
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller: CC_RESONANCE,
                        value: cc71,
                    },
                });
            }
            let out = node.process_buffer(
                DataBatch::new(vec![DataValue::Midi(midi)]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let Some(audio) = out[0].as_audio() else {
                panic!("Expected audio from SamplerNode");
            };
            out_samples.extend_from_slice(audio.as_raw());
            out.return_to_pool(&mut pool);
        }
        goertzel_power(&out_samples[512..], CUTOFF_PEAK_HZ, SAMPLE_RATE_44K)
    };
    assert!(render_cc71(0.92) > render_cc71(0.0) * 3.0);

    let mut glide = SamplerNode::new(SMALL_SAMPLER_VOICES);
    let sine_pcm: Vec<f32> = (0..44_100)
        .map(|i| (core::f32::consts::TAU * A4_HZ * (i as f32) / SAMPLE_RATE_44K).sin())
        .collect();
    glide.zones.push(SampleZone {
        data: SampleData::Ram(Arc::new(sine_pcm)),
        sample_rate: SAMPLE_RATE_44K,
        root_note: A4_NOTE,
        loop_mode: LoopMode::Forward,
        ..SampleZone::default()
    });
    let mono_ctx = ProcessContext::new(SAMPLE_RATE_44K, MONO_CHANNELS, 0);
    let mut m0 = pool.get_midi_buffer();
    m0.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: A4_NOTE,
            velocity: 1.0,
        },
    });
    glide
        .process_buffer(
            DataBatch::new(vec![DataValue::Midi(m0)]),
            BLOCK_FRAMES,
            &mut pool,
            &mono_ctx,
        )
        .return_to_pool(&mut pool);

    let mut glided = Vec::new();
    for blk in 0..18 {
        let mut midi = pool.get_midi_buffer();
        if blk == 0 {
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: A5_NOTE,
                    velocity: 1.0,
                },
            });
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: CC_PORTAMENTO_SWITCH,
                    value: 1.0,
                },
            });
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: CC_PORTAMENTO_TIME,
                    value: 0.35,
                },
            });
        }
        let out = glide.process_buffer(
            DataBatch::new(vec![DataValue::Midi(midi)]),
            BLOCK_FRAMES,
            &mut pool,
            &mono_ctx,
        );
        let Some(audio) = out[0].as_audio() else {
            panic!("Expected glide audio");
        };
        glided.extend_from_slice(audio.as_raw());
        out.return_to_pool(&mut pool);
    }
    let zc_early = rising_zero_crossings(&glided[..512]);
    let zc_late = rising_zero_crossings(&glided[3072..4608]);
    let hz_early = SAMPLE_RATE_44K * (zc_early.len().saturating_sub(1) as f32)
        / (zc_early.last().copied().unwrap_or(1.0) - zc_early.first().copied().unwrap_or(0.0))
            .max(1.0);
    let hz_late = SAMPLE_RATE_44K * (zc_late.len().saturating_sub(1) as f32)
        / (zc_late.last().copied().unwrap_or(1.0) - zc_late.first().copied().unwrap_or(0.0))
            .max(1.0);
    assert!(hz_early < 650.0 && hz_late > hz_early + 130.0);
}

#[test]
fn test_m37_0_live_looper_varispeed_reverse_overdub_and_nan_inf_sanitization() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(core::mem::size_of::<LiveLooperNode>() < MAX_INLINE_NODE_BYTES);

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut looper = LiveLooperNode::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K, STEREO_CHANNELS, 0);

    let mut rec_buf = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    rec_buf.as_raw_mut().fill(0.8);
    looper
        .process_buffer(
            DataBatch::new(vec![DataValue::Audio(rec_buf), DataValue::Control(1.0)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        )
        .return_to_pool(&mut pool);

    let stop_buf = pool.get_audio_buffer_zeroed(STOP_FRAMES, STEREO_CHANNELS);
    looper
        .process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(stop_buf),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
            ]),
            STOP_FRAMES,
            &mut pool,
            &ctx,
        )
        .return_to_pool(&mut pool);
    looper.read_cursor = 0.0;

    let mut dub_buf = pool.get_audio_buffer(HALF_BLOCK_FRAMES, STEREO_CHANNELS);
    for f in 0..HALF_BLOCK_FRAMES {
        let v = 0.2 + 0.6 * ((f as f32) / ((HALF_BLOCK_FRAMES - 1) as f32));
        dub_buf.as_raw_mut()[f * STEREO_CHANNELS] = v;
        dub_buf.as_raw_mut()[f * STEREO_CHANNELS + 1] = v;
    }
    looper
        .process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(dub_buf),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(0.5),
                DataValue::Control(2.0),
            ]),
            HALF_BLOCK_FRAMES,
            &mut pool,
            &ctx,
        )
        .return_to_pool(&mut pool);

    for f in 0..BLOCK_FRAMES {
        let base_l = looper.base_buffer[f * STEREO_CHANNELS];
        assert!((base_l - 0.4).abs() < 1.0e-4);
        assert!(looper_combined_sample(&looper, f * STEREO_CHANNELS) - base_l >= 0.19);
    }

    let mut bad_audio = pool.get_audio_buffer(HALF_BLOCK_FRAMES, STEREO_CHANNELS);
    for (idx, s) in bad_audio.as_raw_mut().iter_mut().enumerate() {
        *s = if idx % 3 == 0 {
            f32::NAN
        } else if idx % 3 == 1 {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
    }
    let mut nan_auto = pool.get_audio_buffer(HALF_BLOCK_FRAMES, MONO_CHANNELS);
    nan_auto.as_raw_mut().fill(f32::NAN);
    let adv_out = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(bad_audio),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Automation(AutomationBuffer { audio: nan_auto }),
            DataValue::Control(0.0),
            DataValue::Control(f32::NEG_INFINITY),
            DataValue::Control(f32::NAN),
            DataValue::Control(f32::INFINITY),
            DataValue::Control(2.0),
        ]),
        HALF_BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    let Some(adv_audio) = adv_out[0].as_audio() else {
        panic!("Expected LiveLooper output audio");
    };
    assert!(adv_audio.as_raw().iter().all(|s| s.is_finite()));
    adv_out.return_to_pool(&mut pool);
    assert!(
        looper.base_buffer[..BLOCK_FRAMES * STEREO_CHANNELS]
            .iter()
            .all(|s| s.is_finite())
    );
    for layer in &looper.layers {
        assert!(
            layer[..BLOCK_FRAMES * STEREO_CHANNELS]
                .iter()
                .all(|s| s.is_finite())
        );
    }
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::ClearLoop)));
    assert_eq!(looper.loop_length, 0);
}

#[test]
fn test_m37_0_howler_zero_ulp_deterministic_reset_and_param_restoration() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(HOWLER_DEFAULT_RNG_SEED, 0x484F_574C_4552_5344);
    assert_eq!(HowlerNode::MIDI_IN_PORT, 10);

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K, STEREO_CHANNELS, 0);

    let mut dirty = HowlerNode::default();
    dirty.set_parameter("freq", DataValue::Control(330.0));
    dirty.set_parameter("cutoff", DataValue::Control(5_200.0));
    dirty.set_parameter("resonance", DataValue::Control(0.65));
    dirty.set_parameter("pitch", DataValue::Control(5.0));
    dirty.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: A3_NOTE,
            velocity: 0.95,
        },
    });
    dirty.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: CC_CUTOFF,
            value: 0.3,
        },
    });
    dirty.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: CC_RESONANCE,
            value: 0.8,
        },
    });
    dirty
        .process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx)
        .return_to_pool(&mut pool);
    dirty.reset();
    assert_eq!(dirty.gate, 0.0);
    assert_eq!(dirty.freq.to_bits(), 330.0_f32.to_bits());
    assert_eq!(dirty.cutoff.to_bits(), 5_200.0_f32.to_bits());
    assert_eq!(dirty.resonance.to_bits(), 0.65_f32.to_bits());
    assert_eq!(dirty.pitch.to_bits(), 5.0_f32.to_bits());

    let mut fresh = HowlerNode::default();
    fresh.set_parameter("freq", DataValue::Control(330.0));
    fresh.set_parameter("cutoff", DataValue::Control(5_200.0));
    fresh.set_parameter("resonance", DataValue::Control(0.65));
    fresh.set_parameter("pitch", DataValue::Control(5.0));
    fresh.reset();

    let trig_a = DataBatch::new(vec![DataValue::Control(330.0), DataValue::Control(1.0)]);
    let trig_b = DataBatch::new(vec![DataValue::Control(330.0), DataValue::Control(1.0)]);
    let out_a = dirty.process_buffer(trig_a, BLOCK_FRAMES, &mut pool, &ctx);
    let out_b = fresh.process_buffer(trig_b, BLOCK_FRAMES, &mut pool, &ctx);
    let (Some(raw_a), Some(raw_b)) = (out_a[0].as_audio(), out_b[0].as_audio()) else {
        panic!("Expected Howler audio");
    };
    for (idx, (&sa, &sb)) in raw_a.as_raw().iter().zip(raw_b.as_raw()).enumerate() {
        assert_eq!(
            sa.to_bits(),
            sb.to_bits(),
            "Howler reset() diverged by > 0 ULP at sample {idx}: {sa} vs {sb}"
        );
    }
    out_a.return_to_pool(&mut pool);
    out_b.return_to_pool(&mut pool);
}

#[test]
fn test_m37_0_howler_midi_wire_pitch_and_four_distinct_models() {
    let _serial = TEST_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let render_wired = |pitch_st: f32| -> Vec<f32> {
        let mut engine = AudioThreadState::new(STEREO_CHANNELS, SAMPLE_RATE_44K_F64);
        let q = CommandQueue::with_capacity(32);
        let (seq_id, howler_id) = (NodeId::new(), NodeId::new());
        let mut seq = SequencerNode::default();
        let mut seq_data = SequencerData::default();
        seq_data.tracks[0].patterns[0].length = 4;
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note: A3_NOTE,
            duration: 4.0,
            velocity: 1.0,
            ..NoteEvent::default()
        });
        seq.handle_message(GraphMessage::UpdateSequencer(Box::new(seq_data)));
        let seq_def = seq.definition();

        let mut howler = HowlerNode::default();
        for (k, v) in [
            ("model", 3.0),
            ("timbre", 0.0),
            ("color", 0.0),
            ("attack", 0.001),
            ("decay", 1.0),
            ("pitch", pitch_st),
        ] {
            howler.set_parameter(k, DataValue::Control(v));
        }
        let howler_def = howler.definition();
        q.push(AudioCommand::SpawnNode(seq_id, Box::new(seq)))
            .expect("spawn seq");
        q.push(AudioCommand::SpawnNode(howler_id, Box::new(howler)))
            .expect("spawn howler");
        q.push(AudioCommand::SetMasterOutput(Some(howler_id)))
            .expect("master out");
        q.push(AudioCommand::UpdateTopology {
            wires: vec![RenderWire {
                source: seq_id,
                source_port: 0,
                target: howler_id,
                target_port: HowlerNode::MIDI_IN_PORT,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(howler_id)],
            ],
            definitions: vec![(seq_id, seq_def), (howler_id, howler_def)],
            modulations: Vec::new(),
        })
        .expect("topology");
        engine.transport.playing = true;
        engine.transport.bpm = 120.0;
        let mut rendered = vec![0.0_f32; 2_048 * STEREO_CHANNELS];
        engine.process(&mut rendered, None, &q);
        rendered
            .as_chunks::<STEREO_CHANNELS>()
            .0
            .iter()
            .map(|f| f[0])
            .collect()
    };
    let (w0, w12) = (render_wired(0.0), render_wired(12.0));
    assert!(compute_rms(&w0[256..]) > 0.05);
    let zc0 = rising_zero_crossings(&w0[256..1792]).len() as f32;
    let zc12 = rising_zero_crossings(&w12[256..1792]).len() as f32;
    assert!(((zc12 / zc0.max(1.0)) - 2.0).abs() < 0.15);

    let mono_ctx = ProcessContext::new(SAMPLE_RATE_44K, MONO_CHANNELS, 0);
    let mut render_model = |model: f32| -> Vec<f32> {
        let mut node = HowlerNode::default();
        let mut samples = Vec::new();
        for _ in 0..3 {
            let out = node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Control(220.0),
                    DataValue::Control(1.0),
                    DataValue::Control(model),
                    DataValue::Control(0.001),
                    DataValue::Control(0.5),
                    DataValue::Control(0.25),
                    DataValue::Control(0.4),
                    DataValue::Control(16_000.0),
                    DataValue::Control(0.0),
                    DataValue::Control(1.0),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &mono_ctx,
            );
            let Some(audio) = out[0].as_audio() else {
                panic!("Expected model audio");
            };
            samples.extend_from_slice(audio.as_raw());
            out.return_to_pool(&mut pool);
        }
        samples
    };
    let models = [
        render_model(0.0),
        render_model(1.0),
        render_model(2.0),
        render_model(3.0),
    ];
    for i in 0..models.len() {
        for j in (i + 1)..models.len() {
            let diff: Vec<f32> = models[i][256..]
                .iter()
                .zip(&models[j][256..])
                .map(|(a, b)| a - b)
                .collect();
            assert!(compute_rms(&diff) > 0.04);
        }
    }
}
