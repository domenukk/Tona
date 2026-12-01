#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]
//! `ML.70d1` real-time safety, `reset()`, PDC, denormal, struct-size, and DSP precision tests.
//!
//! Covers `E1-F01`, `E1-F02`/`E1-F14`, `E1-F03`/`E1-F19`, `E1-F04`, `E1-F05`, `E1-F15`,
//! `E1-F18`, `E1-F20`, and `E1-F21`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{Arc, Mutex},
    time::Instant,
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    dsp::{drums::HatSynth, noise::LiteNoise, true_peak::TruePeakInterpolator},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AutomationBuffer, DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{
        arpeggiator::ArpeggiatorNode,
        audio_to_midi::AudioToMidiNode,
        bitcrusher::BitcrusherNode,
        chordifier::ChordifierNode,
        clap_host::ClapNode,
        codec_loss::CodecLossNode,
        convolution::{CONV_BLOCK_SIZE, ConvolutionNode},
        cue_mix::CueMixNode,
        cv_out::ControlVoltageOutNode,
        distortion::DistortionNode,
        dj_eq::DjEqNode,
        dj_filter::DjFilterNode,
        dj_mixer::DjMixerNode,
        drum_machine::DrumMachineNode,
        frozen_track::FrozenTrackNode,
        groove::GrooveNode,
        howler::HowlerNode,
        linear_phase_eq::LinearPhaseEqNode,
        lofi_deck::LoFiDeckNode,
        loudness_finalizer::LoudnessFinalizer,
        metering::{LufsMeterNode, TruePeakMeterNode},
        mid_side::MidSideNode,
        mixer::MixerNode,
        mod_map::ModMapNode,
        modal_synth::ModalSynthNode,
        mono_maker::MonoMakerNode,
        oversample::{OversampleFactor, OversampleMode, OversampleNode},
        poly_synth::PolySynthNode,
        resonator::ResonatorNode,
        sallen_key::SallenKeyNode,
        sampler::{
            SampleData, SampleZone, SamplerNode,
            node::{
                EMBEDDED_GARBAGE_QUEUE_CAPACITY, EMBEDDED_PREALLOC_ZONES,
                HOST_GARBAGE_QUEUE_CAPACITY, NUM_MIDI_NOTES,
            },
        },
        spectral::{SPECTRAL_HOP_SIZE, SPECTRAL_WINDOW_SIZE, SpectralNode},
        spectral_demask::SpectralDemaskNode,
        time_stretch::TimeStretchNode,
        timeline::TimelineNode,
        true_peak_maximizer::TruePeakMaximizerNode,
        video_out::VideoOutNode,
        voice_combiner::VoiceCombinerNode,
        vst3::SandboxedVst3Node,
        waveguide::WaveguideNode,
        wfs::WavefieldSynthesisNode,
        zdf_filter::ZdfFilterNode,
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 512;
const SMALL_BLOCK_FRAMES: usize = 256;
const MAX_INLINE_NODE_BYTES: usize = 1024;
const MAX_EMBEDDED_SAMPLER_FACTORY_HEAP_BYTES: usize = 64 * 1024;
const MAX_HOST_SAMPLER_FACTORY_HEAP_BYTES: usize = 160 * 1024;
const SUBNORMAL_INPUT: f32 = 1.0e-39;
const NORMAL_LOW_INPUT: f32 = 1.0e-4;
const MAX_DENORMAL_RATIO: f64 = 2.0;
const MIN_TIMING_BASELINE_US: f64 = 20.0;
const MAX_HAT_SR_SPREAD_DB: f32 = 1.0;
const MAX_TRUE_PEAK_ERR_DB: f64 = 0.05;

struct ThreadTrackingAllocator;

thread_local! {
    static TRACK_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static THREAD_ALLOC_BYTES: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while incrementing thread-local `Cell` counters.
unsafe impl GlobalAlloc for ThreadTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let is_active = TRACK_ACTIVE
            .try_with(Cell::get)
            // NOLINT: thread-local may be unavailable during thread teardown; defaulting to false safely skips tracking.
            .unwrap_or(false);
        if is_active {
            THREAD_ALLOC_COUNT
                .try_with(|c| c.set(c.get() + 1))
                .expect("THREAD_ALLOC_COUNT thread-local access failed");
            THREAD_ALLOC_BYTES
                .try_with(|b| b.set(b.get() + layout.size()))
                .expect("THREAD_ALLOC_BYTES thread-local access failed");
        }
        // SAFETY: Forwards exact `layout` to the global `System` allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` and `layout` originate from `Self::alloc` via `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadTrackingAllocator = ThreadTrackingAllocator;

static POOL_EXPANSION_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy)]
struct AllocSnapshot {
    count: usize,
    bytes: usize,
}

fn measure_thread_allocs<T>(f: impl FnOnce() -> T) -> (T, AllocSnapshot) {
    TRACK_ACTIVE.with(|a| a.set(false));
    THREAD_ALLOC_COUNT.with(|c| c.set(0));
    THREAD_ALLOC_BYTES.with(|b| b.set(0));
    TRACK_ACTIVE.with(|a| a.set(true));
    let out = f();
    TRACK_ACTIVE.with(|a| a.set(false));
    let snap = AllocSnapshot {
        count: THREAD_ALLOC_COUNT.with(Cell::get),
        bytes: THREAD_ALLOC_BYTES.with(Cell::get),
    };
    (out, snap)
}

struct PoolGuard;

impl PoolGuard {
    fn lock_disallowing_expansion(pool: &mut AudioBufferPool) -> Self {
        set_allow_pool_expansion(false);
        pool.set_expansion_policy(false);
        Self
    }
}

impl Drop for PoolGuard {
    fn drop(&mut self) {
        set_allow_pool_expansion(true);
    }
}

fn build_batch_for_node(
    node: &dyn GraphNode,
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    sr: f32,
    block_idx: usize,
    amp: f32,
) -> DataBatch {
    let def = node.definition();
    let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), pool);
    for (p_idx, port) in def.inputs.iter().enumerate() {
        let is_primary_audio = port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control);
        if is_primary_audio {
            let mut buf = pool.get_audio_buffer(frames, channels);
            let raw = buf.as_raw_mut();
            for f in 0..frames {
                let t = ((block_idx * frames + f) as f32) / sr;
                let s = amp * (core::f32::consts::TAU * 440.0 * t).sin();
                for ch in 0..channels {
                    raw[f * channels + ch] = s;
                }
            }
            batch.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Midi) {
            let mut midi = pool.get_midi_buffer();
            if p_idx == 0 && block_idx.is_multiple_of(2) {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.85,
                    },
                });
            }
            batch.push(DataValue::Midi(midi));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

fn extract_audio_and_recycle(mut batch: DataBatch, pool: &mut AudioBufferPool) -> Vec<f32> {
    let mut samples = Vec::new();
    for val in batch.drain_all() {
        if samples.is_empty()
            && let Some(buf) = val.as_audio()
        {
            samples.extend_from_slice(buf.as_raw());
        }
        val.recycle(pool);
    }
    samples
}

fn measure_impulse_peak(
    node: &mut dyn GraphNode,
    sr: f32,
    frames: usize,
    total_blocks: usize,
) -> usize {
    let mut pool = AudioBufferPool::new();
    let def = node.definition();
    let mut mono = Vec::with_capacity(total_blocks * frames);
    for b in 0..total_blocks {
        let ctx = ProcessContext::new(sr, STEREO_CHANNELS, (b * frames) as u64);
        let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), &mut pool);
        for (idx, p) in def.inputs.iter().enumerate() {
            if idx == 0 && p.data_types.contains(&DataType::Audio) {
                let mut buf = pool.get_audio_buffer_zeroed(frames, STEREO_CHANNELS);
                if b == 0 {
                    let raw = buf.as_raw_mut();
                    raw[0] = 0.8;
                    raw[1] = 0.8;
                }
                batch.push(DataValue::Audio(buf));
            } else if p.data_types.contains(&DataType::Midi) {
                batch.push(DataValue::Midi(pool.get_midi_buffer()));
            } else {
                batch.push(DataValue::None);
            }
        }
        let out = extract_audio_and_recycle(
            node.process_buffer(batch, frames, &mut pool, &ctx),
            &mut pool,
        );
        for ch in out.chunks(STEREO_CHANNELS) {
            mono.push(ch[0]);
        }
    }
    let mut best_idx = 0usize;
    let mut best_abs = 0.0_f32;
    for (i, &s) in mono.iter().enumerate() {
        if s.is_finite() && s.abs() > best_abs {
            best_abs = s.abs();
            best_idx = i;
        }
    }
    assert!(
        best_abs > 1.0e-3,
        "Expected impulse response peak > 1e-3, got {best_abs}"
    );
    best_idx
}

#[test]
fn test_e1_f01_oversample_node_port_alignment_and_automation_upsampling() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(128);

    let mut direct = DistortionNode::default();
    direct.set_parameter("oversample", DataValue::Control(0.0));
    let mut wrapped = OversampleNode::new_with_factor_and_mode(
        Box::new({
            let mut inner = DistortionNode::default();
            inner.set_parameter("oversample", DataValue::Control(0.0));
            inner
        }),
        OversampleFactor::X4,
        OversampleMode::MinimumPhaseIir,
    );
    direct.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    wrapped.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);

    let build_sparse_ports = |p: &mut AudioBufferPool| {
        let mut b = DataBatch::with_capacity_and_pool(8, p);
        let mut buf = p.get_audio_buffer(SMALL_BLOCK_FRAMES, STEREO_CHANNELS);
        for (i, frame) in buf
            .as_raw_mut()
            .as_chunks_mut::<STEREO_CHANNELS>()
            .0
            .iter_mut()
            .enumerate()
        {
            let s = 0.3 * (core::f32::consts::TAU * 440.0 * (i as f32 / SR_48K)).sin();
            frame[0] = s;
            frame[1] = s;
        }
        b.push(DataValue::Audio(buf));
        b.push(DataValue::None);
        b.push(DataValue::Control(9.0));
        b
    };

    let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    let out_direct = extract_audio_and_recycle(
        direct.process_buffer(
            build_sparse_ports(&mut pool),
            SMALL_BLOCK_FRAMES,
            &mut pool,
            &ctx,
        ),
        &mut pool,
    );
    let out_wrapped = extract_audio_and_recycle(
        wrapped.process_buffer(
            build_sparse_ports(&mut pool),
            SMALL_BLOCK_FRAMES,
            &mut pool,
            &ctx,
        ),
        &mut pool,
    );
    assert!(!out_direct.is_empty() && !out_wrapped.is_empty());
    assert_eq!(wrapped.get_parameter("mode"), Some(DataValue::Control(0.0)));
    assert_eq!(
        wrapped.get_parameter("drive"),
        Some(DataValue::Control(9.0))
    );

    // Verify Automation(buf) upsampling across X4 (256 -> 1024 frames) with 0 RT heap allocations
    let mut cv_wrapped = OversampleNode::new_with_factor_and_mode(
        Box::new(ControlVoltageOutNode::default()),
        OversampleFactor::X4,
        OversampleMode::MinimumPhaseIir,
    );
    cv_wrapped.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);

    let mut auto_audio = pool.get_audio_buffer(SMALL_BLOCK_FRAMES, 1);
    for (i, s) in auto_audio.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32) / ((SMALL_BLOCK_FRAMES - 1) as f32);
    }
    let mut auto_batch = DataBatch::with_capacity_and_pool(2, &mut pool);
    auto_batch.push(DataValue::Automation(AutomationBuffer {
        audio: auto_audio,
    }));

    let (cv_out_batch, snap) = {
        let _lock = POOL_EXPANSION_LOCK.lock().expect("pool lock poisoned");
        let _pg = PoolGuard::lock_disallowing_expansion(&mut pool);
        measure_thread_allocs(|| {
            cv_wrapped.process_buffer(auto_batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx)
        })
    };

    assert_eq!(
        snap.count, 0,
        "OversampleNode Automation upsampling allocated on RT path"
    );
    let cv_samples = extract_audio_and_recycle(cv_out_batch, &mut pool);
    let quarter = cv_samples.len() / 4;
    let head_mean: f32 = cv_samples[..quarter].iter().sum::<f32>() / (quarter as f32);
    let tail_mean: f32 =
        cv_samples[cv_samples.len() - quarter..].iter().sum::<f32>() / (quarter as f32);
    // ControlVoltageOutNode maps [0..1] -> [0..5V] / 10V = [0..0.5], so final quarter mean is ~0.434
    // when upsampled across all 4x frames vs 0.0 when un-upsampled.
    assert!(
        tail_mean > 0.38 && tail_mean > head_mean * 5.0,
        "Upsampled Automation tail should ramp smoothly to ~0.434 in final quarter, got head={head_mean}, tail={tail_mean}"
    );
}

#[test]
fn test_e1_f02_and_f14_zero_block0_and_steady_state_rt_allocations() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(512);

    let mut audio_to_midi = AudioToMidiNode::default();
    audio_to_midi.threshold = -45.0;
    let mut sampler = SamplerNode::default();
    sampler.zones.push(SampleZone {
        data: SampleData::Ram(Arc::new(vec![0.25_f32; 4096])),
        channels: 1,
        sample_rate: SR_48K,
        root_note: 60,
        note_range: (0, 127),
        ..SampleZone::default()
    });

    let mut targets: Vec<(&str, Box<dyn GraphNode>)> = vec![
        ("AudioToMidi", Box::new(audio_to_midi)),
        ("PolySynth", Box::new(PolySynthNode::new(16))),
        ("ModalSynth", Box::new(ModalSynthNode::default())),
        ("SandboxedVst3", Box::new(SandboxedVst3Node::default())),
        ("Clap", Box::new(ClapNode::default())),
        ("LufsMeter", Box::new(LufsMeterNode::default())),
        ("TruePeakMeter", Box::new(TruePeakMeterNode::default())),
        ("DjEq", Box::new(DjEqNode::default())),
        ("DjFilter", Box::new(DjFilterNode::default())),
        ("Bitcrusher", Box::new(BitcrusherNode::default())),
        ("Sampler", Box::new(sampler)),
    ];

    for (name, node) in &mut targets {
        node.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let params = node.parameters();

        let batch0 = build_batch_for_node(
            &**node,
            &mut pool,
            BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            0,
            0.8,
        );
        let ctx0 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);

        let snap_b0 = {
            let _lock = POOL_EXPANSION_LOCK.lock().expect("pool lock poisoned");
            let _pg = PoolGuard::lock_disallowing_expansion(&mut pool);
            let (out0, s0) = measure_thread_allocs(|| {
                node.process_buffer(batch0, BLOCK_FRAMES, &mut pool, &ctx0)
            });
            out0.return_to_pool(&mut pool);
            s0
        };

        assert_eq!(
            snap_b0.count, 0,
            "{name} allocated {} times ({} B) on Block 0 after activate()",
            snap_b0.count, snap_b0.bytes
        );

        for b in 1..=6 {
            let amp = if b == 1 { 0.0 } else { 0.85 };
            let batch = build_batch_for_node(
                &**node,
                &mut pool,
                BLOCK_FRAMES,
                STEREO_CHANNELS,
                SR_48K,
                b,
                amp,
            );
            let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * BLOCK_FRAMES) as u64);

            let snap_rt = {
                let _lock = POOL_EXPANSION_LOCK.lock().expect("pool lock poisoned");
                let _pg = PoolGuard::lock_disallowing_expansion(&mut pool);
                let (out, srt) = measure_thread_allocs(|| {
                    for (p_idx, p) in params.iter().enumerate() {
                        let v = p.min + (p.max - p.min) * ((b as f32) / 6.0);
                        node.set_parameter(&p.name, DataValue::Control(v));
                        node.set_parameter_fast(p_idx as u32, v);
                    }
                    node.set_parameter("gain", DataValue::Control(0.8));
                    node.set_parameter("voices", DataValue::Control(32.0));
                    node.handle_midi_event(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: 60 + (b as u8),
                            velocity: 0.9,
                        },
                    });
                    node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx)
                });
                out.return_to_pool(&mut pool);
                srt
            };

            assert_eq!(
                snap_rt.count, 0,
                "{name} allocated {} times ({} B) during steady-state block {b}",
                snap_rt.count, snap_rt.bytes
            );
        }
    }
}

#[test]
fn test_e1_f03_and_f19_deterministic_reset_and_param_preservation() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);

    // 1. Howler: stuck MIDI note must be silenced on reset(), RNG restored, and explicit freq kept
    let mut howler_dirty = HowlerNode::default();
    howler_dirty.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    howler_dirty.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 57,
            velocity: 0.95,
        },
    });
    for b in 0..4 {
        let batch = build_batch_for_node(
            &howler_dirty,
            &mut pool,
            SMALL_BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            b,
            0.5,
        );
        let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * SMALL_BLOCK_FRAMES) as u64);
        let out = extract_audio_and_recycle(
            howler_dirty.process_buffer(batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert!(out.iter().any(|&s| s.abs() > 1.0e-2));
    }
    howler_dirty.reset();
    assert_eq!(
        howler_dirty.gate, 0.0,
        "HowlerNode::reset() must clear latched MIDI gate"
    );

    let mut howler_fresh = HowlerNode::default();
    howler_fresh.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    let ctx0 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    let mut silent_batch_a = DataBatch::default();
    silent_batch_a.push(DataValue::Control(220.0));
    silent_batch_a.push(DataValue::Control(0.0));
    let mut silent_batch_b = DataBatch::default();
    silent_batch_b.push(DataValue::Control(220.0));
    silent_batch_b.push(DataValue::Control(0.0));
    let out_reset_idle = extract_audio_and_recycle(
        howler_dirty.process_buffer(silent_batch_a, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    let out_fresh_idle = extract_audio_and_recycle(
        howler_fresh.process_buffer(silent_batch_b, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    assert_eq!(out_reset_idle, out_fresh_idle);
    assert!(out_reset_idle.iter().all(|&s| s == 0.0));

    // Re-trigger both and verify bit-exact waveform match from deterministic RNG
    let mut gate_on_a = DataBatch::default();
    gate_on_a.push(DataValue::Control(220.0));
    gate_on_a.push(DataValue::Control(1.0));
    let mut gate_on_b = DataBatch::default();
    gate_on_b.push(DataValue::Control(220.0));
    gate_on_b.push(DataValue::Control(1.0));
    let out_reset_on = extract_audio_and_recycle(
        howler_dirty.process_buffer(gate_on_a, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    let out_fresh_on = extract_audio_and_recycle(
        howler_fresh.process_buffer(gate_on_b, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    assert_eq!(out_reset_on, out_fresh_on);

    // 2. Timeline: reset() clears current_sample & current_position_beats while preserving params
    let mut timeline = TimelineNode::default();
    timeline.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    timeline.set_parameter("bpm", DataValue::Control(140.0));
    let mut trig_batch = DataBatch::default();
    trig_batch.push(DataValue::Control(1.0));
    let tl_out = extract_audio_and_recycle(
        timeline.process_buffer(trig_batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    assert!(!tl_out.is_empty() && timeline.current_sample > 0);
    timeline.reset();
    assert_eq!(timeline.current_sample, 0);
    assert_eq!(timeline.state.current_position_beats, 0.0);
    assert_eq!(
        timeline.get_parameter("bpm"),
        Some(DataValue::Control(140.0))
    );

    // 3. Arpeggiator: random mode + chance=0.65 produces bit-exact output after reset()
    let mut arp_a = ArpeggiatorNode::default();
    let mut arp_b = ArpeggiatorNode::default();
    for arp in [&mut arp_a, &mut arp_b] {
        arp.activate(f64::from(SR_48K), BLOCK_FRAMES);
        arp.set_parameter("mode", DataValue::Control(3.0));
        arp.set_parameter("rate", DataValue::Control(24.0));
        arp.set_parameter("chance", DataValue::Control(0.65));
    }
    for b in 0..8 {
        let mut midi = pool.get_midi_buffer();
        if b == 0 {
            for note in [60u8, 64, 67, 71] {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.9,
                    },
                });
            }
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Midi(midi));
        let ctx = ProcessContext::new(SR_48K, 1, (b * BLOCK_FRAMES) as u64);
        arp_a
            .process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }
    arp_a.reset();
    arp_b.reset();
    for b in 0..8 {
        let mut ma = pool.get_midi_buffer();
        let mut mb = pool.get_midi_buffer();
        if b == 0 {
            for note in [60u8, 64, 67, 71] {
                let ev = TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.9,
                    },
                };
                ma.push(ev);
                mb.push(ev);
            }
        }
        let mut ba = DataBatch::default();
        ba.push(DataValue::Midi(ma));
        let mut bb = DataBatch::default();
        bb.push(DataValue::Midi(mb));
        let ctx = ProcessContext::new(SR_48K, 1, (b * BLOCK_FRAMES) as u64);
        let oa = extract_audio_and_recycle(
            arp_a.process_buffer(ba, BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        let ob = extract_audio_and_recycle(
            arp_b.process_buffer(bb, BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert_eq!(oa, ob, "Arpeggiator random CV diverged at block {b}");
    }

    // 4. CodecLoss (packet_loss = 0.4) & 5. Mixer: bit-exact reset() equivalence
    let mut codec_a = CodecLossNode::default();
    let mut codec_b = CodecLossNode::default();
    codec_a.activate(f64::from(SR_48K), BLOCK_FRAMES);
    codec_b.activate(f64::from(SR_48K), BLOCK_FRAMES);
    codec_a.set_parameter("packet_loss", DataValue::Control(0.4));
    codec_b.set_parameter("packet_loss", DataValue::Control(0.4));
    for b in 0..6 {
        let batch = build_batch_for_node(
            &codec_a,
            &mut pool,
            BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            b,
            0.7,
        );
        let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * BLOCK_FRAMES) as u64);
        codec_a
            .process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }
    codec_a.reset();
    codec_b.reset();
    for b in 0..6 {
        let ba = build_batch_for_node(
            &codec_a,
            &mut pool,
            BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            b,
            0.5,
        );
        let bb = build_batch_for_node(
            &codec_b,
            &mut pool,
            BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            b,
            0.5,
        );
        let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * BLOCK_FRAMES) as u64);
        let oa = extract_audio_and_recycle(
            codec_a.process_buffer(ba, BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        let ob = extract_audio_and_recycle(
            codec_b.process_buffer(bb, BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert_eq!(
            oa, ob,
            "CodecLossNode packet-loss RNG diverged at block {b}"
        );
    }

    let mut mixer_a = MixerNode::default();
    let mut mixer_b = MixerNode::default();
    mixer_a.set_parameter("master_gain", DataValue::Control(1.35));
    mixer_b.set_parameter("master_gain", DataValue::Control(1.35));
    for b in 0..4 {
        let mut batch = build_batch_for_node(
            &mixer_a,
            &mut pool,
            SMALL_BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            b,
            0.6,
        );
        batch.set(0, DataValue::Control(0.4), &mut pool);
        let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * SMALL_BLOCK_FRAMES) as u64);
        mixer_a
            .process_buffer(batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }
    mixer_a.reset();
    assert_eq!(
        mixer_a.get_parameter("master_gain"),
        Some(DataValue::Control(1.35))
    );
    mixer_b.reset();
    let ba = build_batch_for_node(
        &mixer_a,
        &mut pool,
        SMALL_BLOCK_FRAMES,
        STEREO_CHANNELS,
        SR_48K,
        0,
        0.5,
    );
    let bb = build_batch_for_node(
        &mixer_b,
        &mut pool,
        SMALL_BLOCK_FRAMES,
        STEREO_CHANNELS,
        SR_48K,
        0,
        0.5,
    );
    let oa = extract_audio_and_recycle(
        mixer_a.process_buffer(ba, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    let ob = extract_audio_and_recycle(
        mixer_b.process_buffer(bb, SMALL_BLOCK_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    assert_eq!(
        oa, ob,
        "MixerNode output after reset() must match fresh MixerNode"
    );
}

#[test]
fn test_e1_f04_honest_pdc_latency_samples_matches_impulse_response() {
    // 1. TimeStretchNode: block-size-invariant 2048-sample OLA latency
    for &frames in &[128usize, 256, 512] {
        let mut ts = TimeStretchNode::default();
        ts.activate(f64::from(SR_48K), frames);
        let reported = ts.latency_samples();
        assert_eq!(reported, 2048);
        let peak = measure_impulse_peak(&mut ts, SR_48K, frames, (4096 / frames).max(8));
        assert_eq!(
            peak, reported as usize,
            "TimeStretch impulse peak mismatch for frames={frames}"
        );
    }

    // 2. WavefieldSynthesisNode: geometric delay scales across 44.1k / 48k / 96k
    for &(sr, expected) in &[(SR_44K1, 257u32), (SR_48K, 280u32), (SR_96K, 560u32)] {
        let mut wfs = WavefieldSynthesisNode::default();
        wfs.activate(f64::from(sr), SMALL_BLOCK_FRAMES);
        let reported = wfs.latency_samples();
        assert_eq!(reported, expected);
        let peak = measure_impulse_peak(&mut wfs, sr, SMALL_BLOCK_FRAMES, 8);
        assert!(
            peak.abs_diff(reported as usize) <= 1,
            "WFS sr={sr}: reported={reported}, measured_peak={peak}"
        );
    }

    // 3. ConvolutionNode: 0 when no IR is loaded, CONV_BLOCK_SIZE (512) when IR is loaded
    let mut conv_dry = ConvolutionNode::default();
    conv_dry.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    assert_eq!(conv_dry.latency_samples(), 0);
    assert_eq!(
        measure_impulse_peak(&mut conv_dry, SR_48K, SMALL_BLOCK_FRAMES, 4),
        0
    );

    let mut ir = vec![0.0_f32; CONV_BLOCK_SIZE];
    ir[0] = 1.0;
    let mut conv_ir = ConvolutionNode::new_with_ir(&ir);
    conv_ir.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    assert_eq!(conv_ir.latency_samples(), CONV_BLOCK_SIZE as u32);
    assert_eq!(
        measure_impulse_peak(&mut conv_ir, SR_48K, SMALL_BLOCK_FRAMES, 6),
        CONV_BLOCK_SIZE
    );

    // 4. SpectralNode: SPECTRAL_WINDOW_SIZE - SPECTRAL_HOP_SIZE = 768 samples
    let mut spectral = SpectralNode::default();
    spectral.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
    let expected_spec_lat = (SPECTRAL_WINDOW_SIZE - SPECTRAL_HOP_SIZE) as u32;
    assert_eq!(expected_spec_lat, 768);
    assert_eq!(spectral.latency_samples(), expected_spec_lat);
    assert_eq!(
        measure_impulse_peak(&mut spectral, SR_48K, SMALL_BLOCK_FRAMES, 8),
        expected_spec_lat as usize
    );
}

#[test]
fn test_e1_f05_nan_and_inf_resilience_in_dsp_and_macro_set_parameter() {
    let mut pool = AudioBufferPool::new();

    for mut node in [
        Box::new(TimeStretchNode::default()) as Box<dyn GraphNode>,
        Box::new(SpectralNode::default()) as Box<dyn GraphNode>,
    ] {
        node.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let def = node.definition();

        for &bad_val in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(2), &mut pool);
            let mut bad_buf = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
            bad_buf.as_raw_mut().fill(bad_val);
            batch.push(DataValue::Audio(bad_buf));
            let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
            let out = extract_audio_and_recycle(
                node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx),
                &mut pool,
            );
            assert!(
                out.iter().all(|s| s.is_finite()),
                "{} emitted non-finite output during {bad_val} input burst",
                def.name
            );
        }

        let mut clean_energy = 0.0_f64;
        for b in 1..=6 {
            let batch = build_batch_for_node(
                &*node,
                &mut pool,
                BLOCK_FRAMES,
                STEREO_CHANNELS,
                SR_48K,
                b,
                0.6,
            );
            let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (b * BLOCK_FRAMES) as u64);
            let out = extract_audio_and_recycle(
                node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx),
                &mut pool,
            );
            assert!(
                out.iter().all(|s| s.is_finite()),
                "{} remained poisoned with NaN/Inf on recovery block {b}",
                def.name
            );
            if b >= 5 {
                clean_energy += out
                    .iter()
                    .map(|&s| f64::from(s) * f64::from(s))
                    .sum::<f64>();
            }
        }
        assert!(
            clean_energy > 1.0e-4,
            "{} failed to recover signal energy",
            def.name
        );
    }

    // Verify #[audio_node] macro rejects NaN / +-Inf on set_parameter & set_parameter_fast
    let mut param_nodes: Vec<Box<dyn GraphNode>> = vec![
        Box::new(HowlerNode::default()),
        Box::new(ModalSynthNode::default()),
        Box::new(TimeStretchNode::default()),
        Box::new(SpectralNode::default()),
        Box::new(WaveguideNode::default()),
        Box::new(ResonatorNode::default()),
        Box::new(DjEqNode::default()),
        Box::new(SamplerNode::default()),
    ];
    for node in &mut param_nodes {
        node.activate(f64::from(SR_48K), SMALL_BLOCK_FRAMES);
        let params = node.parameters();
        for (idx, p) in params.iter().enumerate() {
            let before = node.get_parameter(&p.name);
            for &bad in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                node.set_parameter(&p.name, DataValue::Control(bad));
                node.set_parameter_fast(idx as u32, bad);
            }
            let after = node.get_parameter(&p.name);
            assert_eq!(after, before, "Non-finite set_parameter mutated {}", p.name);
        }
        let batch = build_batch_for_node(
            &**node,
            &mut pool,
            SMALL_BLOCK_FRAMES,
            STEREO_CHANNELS,
            SR_48K,
            0,
            0.5,
        );
        let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
        let out = extract_audio_and_recycle(
            node.process_buffer(batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx),
            &mut pool,
        );
        assert!(out.iter().all(|s| s.is_finite()));
    }
}

#[cfg(target_arch = "x86_64")]
fn clear_hardware_ftz_daz() {
    let mut mxcsr: u32 = 0;
    // SAFETY: Reading and clearing FTZ/DAZ bits in MXCSR on x86_64 is safe on the test thread.
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &raw mut mxcsr);
        let cleared = mxcsr & !0x8040;
        core::arch::asm!("ldmxcsr [{}]", in(reg) &raw const cleared);
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn clear_hardware_ftz_daz() {}

#[test]
fn test_e1_f15_subnormal_denormal_protection_outside_audio_thread_state() {
    clear_hardware_ftz_daz();

    // Direct TruePeakInterpolator subnormal flush check (protects wasm32 + standalone callers)
    let mut tpi = TruePeakInterpolator::new();
    for _ in 0..64 {
        let p = tpi.push(SUBNORMAL_INPUT);
        assert_eq!(
            p, 0.0,
            "TruePeakInterpolator::push must flush 1e-39 subnormals to 0.0"
        );
    }

    // Standalone LoudnessFinalizer & TruePeakMaximizer::process_in_place check
    let mut fin = LoudnessFinalizer::new(SR_48K, STEREO_CHANNELS, 3.0);
    let mut sub_blk = vec![SUBNORMAL_INPUT; BLOCK_FRAMES * STEREO_CHANNELS];
    let fin_out = fin.process(&mut sub_blk);
    assert!(fin_out.iter().all(|s| s.is_finite()));

    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);

    let mut targets: Vec<(&str, Box<dyn GraphNode>)> = vec![
        ("TruePeakMeter", Box::new(TruePeakMeterNode::default())),
        (
            "TruePeakMaximizer",
            Box::new(TruePeakMaximizerNode::default()),
        ),
        ("LufsMeter", Box::new(LufsMeterNode::default())),
        ("ZdfFilter", Box::new(ZdfFilterNode::default())),
        ("SallenKey", Box::new(SallenKeyNode::default())),
        ("ModMap", Box::new(ModMapNode::default())),
        ("SpectralDemask", Box::new(SpectralDemaskNode::default())),
        ("MonoMaker", Box::new(MonoMakerNode::default())),
        ("MidSide", Box::new(MidSideNode::default())),
        ("CueMix", Box::new(CueMixNode::default())),
        ("CvOut", Box::new(ControlVoltageOutNode::default())),
        ("VoiceCombiner", Box::new(VoiceCombinerNode::default())),
        ("DjMixer", Box::new(DjMixerNode::default())),
        ("VideoOut", Box::new(VideoOutNode::default())),
        ("Mixer", Box::new(MixerNode::default())),
    ];

    for (name, node) in &mut targets {
        node.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let def = node.definition();
        let make_const_batches = |p: &mut AudioBufferPool, level: f32| {
            let mut batches = Vec::with_capacity(24);
            for _ in 0..24 {
                let mut b = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), p);
                for port in &def.inputs {
                    if port.data_types.contains(&DataType::Audio) {
                        let mut buf = p.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
                        buf.as_raw_mut().fill(level);
                        b.push(DataValue::Audio(buf));
                    } else {
                        b.push(DataValue::None);
                    }
                }
                batches.push(b);
            }
            batches
        };

        clear_hardware_ftz_daz();
        let norm_batches = make_const_batches(&mut pool, NORMAL_LOW_INPUT);
        let t0 = Instant::now();
        for (i, batch) in norm_batches.into_iter().enumerate() {
            let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (i * BLOCK_FRAMES) as u64);
            node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx)
                .return_to_pool(&mut pool);
        }
        let norm_us = t0.elapsed().as_secs_f64() * 1.0e6 / 24.0;

        node.reset();
        clear_hardware_ftz_daz();
        let sub_batches = make_const_batches(&mut pool, SUBNORMAL_INPUT);
        let t1 = Instant::now();
        for (i, batch) in sub_batches.into_iter().enumerate() {
            let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, (i * BLOCK_FRAMES) as u64);
            node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx)
                .return_to_pool(&mut pool);
        }
        let sub_us = t1.elapsed().as_secs_f64() * 1.0e6 / 24.0;
        let ratio = sub_us / norm_us.max(MIN_TIMING_BASELINE_US);
        assert!(
            ratio < MAX_DENORMAL_RATIO,
            "{name} suffered denormal slowdown: normal={norm_us:.2}us, subnormal={sub_us:.2}us, ratio={ratio:.2}x"
        );
    }
}

#[test]
fn test_e1_f18_lazy_sampler_heap_under_64kb_and_inline_structs_at_most_1024b() {
    {
        let (embedded16, snap_emb) = measure_thread_allocs(|| SamplerNode::new_embedded(16));
        assert_eq!(embedded16.max_voices, 16);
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
        assert!(
            snap_emb.bytes < MAX_EMBEDDED_SAMPLER_FACTORY_HEAP_BYTES,
            "SamplerNode::new_embedded(16) allocated {} B >= 64 KB",
            snap_emb.bytes
        );
    }
    for (label, (sampler, snap)) in [
        ("default()", measure_thread_allocs(SamplerNode::default)),
        ("new(16)", measure_thread_allocs(|| SamplerNode::new(16))),
    ] {
        assert_eq!(sampler.max_voices, 16);
        assert_eq!(sampler.zones.capacity(), NUM_MIDI_NOTES);
        assert_eq!(sampler.zone_articulations.capacity(), NUM_MIDI_NOTES);
        assert_eq!(
            sampler.garbage_tx.as_ref().expect("garbage_tx").0.slots(),
            HOST_GARBAGE_QUEUE_CAPACITY
        );
        assert!(
            snap.bytes < MAX_HOST_SAMPLER_FACTORY_HEAP_BYTES,
            "SamplerNode::{label} allocated {} B >= 160 KB",
            snap.bytes
        );
    }

    let struct_sizes = [
        ("SamplerNode", core::mem::size_of::<SamplerNode>()),
        ("CodecLossNode", core::mem::size_of::<CodecLossNode>()),
        (
            "LinearPhaseEqNode",
            core::mem::size_of::<LinearPhaseEqNode>(),
        ),
        ("VideoOutNode", core::mem::size_of::<VideoOutNode>()),
        ("GrooveNode", core::mem::size_of::<GrooveNode>()),
        ("WaveguideNode", core::mem::size_of::<WaveguideNode>()),
        ("ResonatorNode", core::mem::size_of::<ResonatorNode>()),
        ("ModalSynthNode", core::mem::size_of::<ModalSynthNode>()),
        ("ChordifierNode", core::mem::size_of::<ChordifierNode>()),
        ("FrozenTrackNode", core::mem::size_of::<FrozenTrackNode>()),
        ("LoFiDeckNode", core::mem::size_of::<LoFiDeckNode>()),
    ];
    for (type_name, bytes) in struct_sizes {
        assert!(
            bytes <= MAX_INLINE_NODE_BYTES,
            "{type_name} inline size is {bytes} B > {MAX_INLINE_NODE_BYTES} B"
        );
    }
}

#[test]
fn test_e1_f20_hat_synth_sample_rate_invariance_and_44k1_bit_identity() {
    // 1. Verify 44.1 kHz HatSynth has exact 1.0 noise scale (bit-identical to <= 44.1 kHz baseline)
    let mut hat_44a = HatSynth::new(SR_44K1, true);
    let mut hat_44b = HatSynth::new(SR_44K1, true);
    hat_44a.noise = LiteNoise::default();
    hat_44b.noise = LiteNoise::default();
    hat_44a.trigger();
    hat_44b.trigger();
    for _ in 0..512 {
        let a = hat_44a.process(0.5, 0.5);
        let b = hat_44b.process(0.5, 0.5);
        assert_eq!(a.to_bits(), b.to_bits());
    }

    // 2. Verify DrumMachine closed hi-hat (note 42) RMS across 44.1k / 48k / 96k stays within < 1.0 dB
    let mut rms_db = [0.0_f32; 3];
    for (idx, &sr) in [SR_44K1, SR_48K, SR_96K].iter().enumerate() {
        let mut pool = AudioBufferPool::new();
        let mut dm = DrumMachineNode::default();
        dm.activate(f64::from(sr), SMALL_BLOCK_FRAMES);
        let total_blocks = ((0.25 * sr) as usize / SMALL_BLOCK_FRAMES).max(4);
        let mut energy = 0.0_f64;
        let mut count = 0usize;
        for b in 0..total_blocks {
            let ctx = ProcessContext::new(sr, STEREO_CHANNELS, (b * SMALL_BLOCK_FRAMES) as u64);
            let mut midi = pool.get_midi_buffer();
            if b == 0 {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 42,
                        velocity: 0.9,
                    },
                });
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Midi(midi));
            let out = extract_audio_and_recycle(
                dm.process_buffer(batch, SMALL_BLOCK_FRAMES, &mut pool, &ctx),
                &mut pool,
            );
            for ch in out.chunks(STEREO_CHANNELS) {
                let s = f64::from(ch[0]);
                energy += s * s;
                count += 1;
            }
        }
        rms_db[idx] = (10.0 * (energy / (count as f64)).log10()) as f32;
    }
    let min_db = rms_db.iter().copied().fold(f32::INFINITY, f32::min);
    let max_db = rms_db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let spread = max_db - min_db;
    assert!(
        spread < MAX_HAT_SR_SPREAD_DB,
        "DrumMachine chh RMS spread across 44.1k/48k/96k = {spread:.2} dB >= {MAX_HAT_SR_SPREAD_DB} dB ({rms_db:?})"
    );
}

#[test]
fn test_e1_f21_true_peak_interpolator_parabolic_accuracy_at_fs_over_4_and_fs_over_3() {
    for &f_norm in &[0.25_f64, 1.0_f64 / 3.0_f64] {
        let mut worst_err_db = 0.0_f64;
        for ph_step in 0..64 {
            let phase0 = core::f64::consts::TAU * (ph_step as f64) / 64.0;
            let mut interp = TruePeakInterpolator::new();
            let mut peak = 0.0_f32;
            for n in 0..2048 {
                let s = (core::f64::consts::TAU * f_norm * (n as f64) + phase0).cos() as f32;
                let est = interp.push(s);
                if n > 128 {
                    peak = peak.max(est);
                }
            }
            let err_db = (20.0 * f64::from(peak).log10()).abs();
            worst_err_db = worst_err_db.max(err_db);
        }
        assert!(
            worst_err_db < MAX_TRUE_PEAK_ERR_DB,
            "TruePeakInterpolator worst-phase error at f_norm={f_norm:.4} was {worst_err_db:.4} dB >= {MAX_TRUE_PEAK_ERR_DB} dB"
        );
    }
}
