//! Deterministic heap/PSRAM footprint and zero-allocation regression tests for the
//! 16-track embedded Groovebox topology (`embedded-dsp`) and deferred garbage collection.

#![cfg(all(
    feature = "embedded-dsp",
    feature = "fundsp-drums",
    feature = "super-nodes"
))]

extern crate alloc;
extern crate std;

use alloc::{borrow::Cow, boxed::Box, sync::Arc, vec, vec::Vec};
use core::{
    alloc::{GlobalAlloc, Layout},
    sync::atomic::{AtomicIsize, AtomicUsize, Ordering},
};
use std::alloc::System;

use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{ExecutionUnit, GraphNode, NodeId},
    modules::{
        additive::AdditiveNode,
        arpeggiator::ArpeggiatorNode,
        chordifier::ChordifierNode,
        clip_launcher::ClipLauncherNode,
        delay::DelayNode,
        distortion::DistortionNode,
        dj_freeze::DjFreezeNode,
        dj_remix_deck::DjRemixDeckNode,
        drum_machine::DrumMachineNode,
        eq::EqNode,
        filter_selection::FilterSelectionNode,
        fm::FmSynthNode,
        granular::GranularNode,
        high_pass::{HighPassNode, LowPassNode},
        howler::HowlerNode,
        ladder_filter::LadderFilterNode,
        limiter::LimiterNode,
        live_looper::LiveLooperNode,
        metering::{LufsMeterNode, TruePeakMeterNode},
        mixer::MixerNode,
        multiband_compressor::MultibandCompressorNode,
        noise_gate::NoiseGateNode,
        performance_fx::PerformanceFxNode,
        poly_synth::PolySynthNode,
        random::RandomNode,
        resonator::ResonatorNode,
        sampler::SamplerNode,
        sequencer::SequencerNode,
        synth::SynthNode,
        tape_effect::TapeEffectNode,
        timeline::TimelineNode,
        transient_shaper::TransientShaperNode,
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
    queues::CommandQueue,
};

struct ByteTrackingAllocator;

static NET_LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);
static PEAK_LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);
static RT_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static RT_TRACKING_ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn update_peak(current: isize) {
    let mut prev = PEAK_LIVE_BYTES.load(Ordering::Relaxed);
    while current > prev {
        match PEAK_LIVE_BYTES.compare_exchange_weak(
            prev,
            current,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => prev = actual,
        }
    }
}

// SAFETY: Delegates all allocations and deallocations directly to `std::alloc::System`
// while maintaining lock-free atomic byte and real-time operation counters.
unsafe impl GlobalAlloc for ByteTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Forwarded directly to `System::alloc` with unchanged `layout`.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let delta = isize::try_from(layout.size()).expect("allocation fits in isize");
            let cur = NET_LIVE_BYTES.fetch_add(delta, Ordering::SeqCst) + delta;
            update_peak(cur);
            if RT_TRACKING_ACTIVE.load(Ordering::SeqCst) != 0 {
                RT_ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
            }
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Forwarded directly to `System::alloc_zeroed` with unchanged `layout`.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            let delta = isize::try_from(layout.size()).expect("allocation fits in isize");
            let cur = NET_LIVE_BYTES.fetch_add(delta, Ordering::SeqCst) + delta;
            update_peak(cur);
            if RT_TRACKING_ACTIVE.load(Ordering::SeqCst) != 0 {
                RT_ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
            }
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let delta = isize::try_from(layout.size()).expect("deallocation fits in isize");
        NET_LIVE_BYTES.fetch_sub(delta, Ordering::SeqCst);
        if RT_TRACKING_ACTIVE.load(Ordering::SeqCst) != 0 {
            RT_DEALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        // SAFETY: Forwarded directly to `System::dealloc` with matching `ptr` and `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: Forwarded directly to `System::realloc` with matching `ptr`, `layout`, and `new_size`.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let old_s = isize::try_from(layout.size()).expect("old layout fits in isize");
            let new_s = isize::try_from(new_size).expect("new_size fits in isize");
            let diff = new_s - old_s;
            let cur = NET_LIVE_BYTES.fetch_add(diff, Ordering::SeqCst) + diff;
            update_peak(cur);
            if RT_TRACKING_ACTIVE.load(Ordering::SeqCst) != 0 {
                RT_ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
                RT_DEALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static GLOBAL_BYTE_TRACKER: ByteTrackingAllocator = ByteTrackingAllocator;

static SUITE_LOCK: spin::Mutex<()> = spin::Mutex::new(());

/// Maximum allowed cold-boot heap footprint for `AudioThreadState` + all 16-track Groovebox
/// DSP engines and master/perform FX under `no_std` `embedded-dsp` (`<= 3.24 MiB` on 64-bit host /
/// `~2.90 MiB` on 32-bit ARM RP2350 including 1.35 MiB `LiveLooper` + 0.34 MiB `PerformanceFx`,
/// leaving `> 3.5 MiB` PSRAM free out of 8 MiB on RP2350).
#[cfg(all(feature = "embedded-dsp", not(feature = "std")))]
const MAX_EMBEDDED_GROOVEBOX_ENGINE_BYTES: isize = 3_400_000;
/// Host `std` + `embedded-dsp` budget accounting for `AudioThreadPool` worker threads and `ArrangerNode`.
#[cfg(all(feature = "embedded-dsp", feature = "std"))]
const MAX_EMBEDDED_GROOVEBOX_ENGINE_BYTES: isize = 5_250_000;

fn spawn_groovebox_16_track_nodes(
    cmd_q: &CommandQueue,
) -> (NodeId, NodeId, NodeId, NodeId, NodeId, NodeId, Vec<NodeId>) {
    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();
    let mixer_id = NodeId::new();
    let distortion_id = NodeId::new();
    let delay_id = NodeId::new();
    let limiter_id = NodeId::new();

    let mut nodes: Vec<(&'static str, NodeId, Box<dyn GraphNode>)> = Vec::with_capacity(56);
    let mut push_measured = |label: &'static str, id: NodeId, make: fn() -> Box<dyn GraphNode>| {
        let b0 = NET_LIVE_BYTES.load(Ordering::SeqCst);
        let node = make();
        let delta = NET_LIVE_BYTES.load(Ordering::SeqCst) - b0;
        if delta >= 16_384 {
            std::println!(
                "[NODE-BYTES] {:<26} = {:>9} B ({:>6.1} KiB)",
                label,
                delta,
                delta as f64 / 1024.0
            );
        }
        nodes.push((label, id, node));
    };

    push_measured("Sampler(8)", sampler_id, || {
        let mut sampler = SamplerNode::new_embedded(8);
        for v in &mut sampler.voices {
            v.rolling_cache = Vec::new();
            v.block_buf = Vec::new();
            v.byte_buf = Vec::new();
        }
        Box::new(sampler)
    });
    push_measured("StreamingSampler(4)", NodeId::new(), || {
        let mut streaming_sampler = SamplerNode::new_embedded(4);
        streaming_sampler.use_thread = false;
        Box::new(streaming_sampler)
    });
    push_measured("Sequencer", seq_id, || Box::new(SequencerNode::default()));
    push_measured("Mixer(main)", mixer_id, || Box::new(MixerNode::default()));
    push_measured("Mixer(looper_bus)", NodeId::new(), || {
        Box::new(MixerNode::default())
    });
    push_measured("Limiter", limiter_id, || Box::new(LimiterNode::default()));
    push_measured("Synth(1)", NodeId::new(), || Box::new(SynthNode::new(1)));
    push_measured("PolySynth(4)", NodeId::new(), || {
        Box::new(PolySynthNode::new(4))
    });
    push_measured("DrumMachine", NodeId::new(), || {
        Box::new(DrumMachineNode::default())
    });
    push_measured("Wavetable", NodeId::new(), || {
        Box::new(WavetableNode::default())
    });
    push_measured("NoiseGate", NodeId::new(), || {
        Box::new(NoiseGateNode::default())
    });
    push_measured("Distortion", distortion_id, || {
        Box::new(DistortionNode::default())
    });
    push_measured("Howler", NodeId::new(), || Box::new(HowlerNode::default()));
    push_measured("DjFreeze", NodeId::new(), || {
        Box::new(DjFreezeNode::default())
    });
    push_measured("DjRemixDeck", NodeId::new(), || {
        Box::new(DjRemixDeckNode::default())
    });
    push_measured("HighPass", NodeId::new(), || {
        Box::new(HighPassNode::default())
    });
    push_measured(
        "LowPass",
        NodeId::new(),
        || Box::new(LowPassNode::default()),
    );
    push_measured("TapeEffect", NodeId::new(), || {
        Box::new(TapeEffectNode {
            mix: 0.0,
            is_bypassed: true,
            ..Default::default()
        })
    });
    push_measured("Granular", NodeId::new(), || {
        Box::new(GranularNode::default())
    });
    push_measured("Resonator", NodeId::new(), || {
        Box::new(ResonatorNode::default())
    });
    push_measured("Waveguide", NodeId::new(), || {
        Box::new(WaveguideNode::default())
    });
    push_measured("Additive", NodeId::new(), || {
        Box::new(AdditiveNode::default())
    });
    push_measured("FmSynth(1)", NodeId::new(), || {
        Box::new(FmSynthNode::new(1))
    });
    push_measured("Random", NodeId::new(), || Box::new(RandomNode::default()));
    push_measured("ClipLauncher", NodeId::new(), || {
        Box::new(ClipLauncherNode::default())
    });
    push_measured("Timeline", NodeId::new(), || {
        Box::new(TimelineNode::default())
    });
    push_measured("TransientShaper", NodeId::new(), || {
        Box::new(TransientShaperNode::default())
    });
    push_measured("Delay", delay_id, || Box::new(DelayNode::default()));
    push_measured("Arpeggiator", NodeId::new(), || {
        Box::new(ArpeggiatorNode::default())
    });
    push_measured("Chordifier", NodeId::new(), || {
        Box::new(ChordifierNode::default())
    });
    push_measured("LiveLooper", NodeId::new(), || {
        Box::new(LiveLooperNode::default())
    });
    push_measured("FilterSelection", NodeId::new(), || {
        Box::new(FilterSelectionNode::default())
    });
    push_measured("Eq", NodeId::new(), || Box::new(EqNode::default()));
    push_measured("MultibandComp", NodeId::new(), || {
        Box::new(MultibandCompressorNode::new_low_latency())
    });
    push_measured("LufsMeter", NodeId::new(), || {
        Box::new(LufsMeterNode::default())
    });
    push_measured("TruePeakMeter", NodeId::new(), || {
        Box::new(TruePeakMeterNode::default())
    });
    push_measured("PerformanceFx", NodeId::new(), || {
        Box::new(PerformanceFxNode::default())
    });

    let mut track_filters = Vec::with_capacity(16);
    for _ in 0..16 {
        let tf_id = NodeId::new();
        track_filters.push(tf_id);
        nodes.push(("TrackFilter", tf_id, Box::new(LadderFilterNode::default())));
    }

    for (_label, id, node) in nodes {
        cmd_q
            .push(AudioCommand::SpawnNode(id, node))
            .expect("spawn groovebox node");
    }

    (
        seq_id,
        sampler_id,
        mixer_id,
        distortion_id,
        delay_id,
        limiter_id,
        track_filters,
    )
}

#[test]
#[cfg(feature = "embedded-dsp")]
fn test_embedded_16_track_groovebox_psram_footprint_and_zero_rt_unbypass_allocs() {
    let _guard = SUITE_LOCK.lock();
    tonband::buffer_pool::clear_global_pool();

    let baseline_bytes = NET_LIVE_BYTES.load(Ordering::SeqCst);
    PEAK_LIVE_BYTES.store(baseline_bytes, Ordering::SeqCst);

    let mut state = AudioThreadState::new(2, 44_100.0);
    state.parallel_enabled = false;
    let mut deferred_gc = state
        .take_deferred_drop_consumer()
        .expect("embedded AudioThreadState must expose DeferredDropConsumer");
    let state_only_bytes = NET_LIVE_BYTES.load(Ordering::SeqCst) - baseline_bytes;

    let cmd_q = CommandQueue::with_capacity(256);
    let (seq_id, sampler_id, mixer_id, distortion_id, delay_id, limiter_id, track_filters) =
        spawn_groovebox_16_track_nodes(&cmd_q);

    let sample_pcm = Arc::new(vec![0.25_f32; 4_096]);
    cmd_q
        .push(AudioCommand::LoadSample {
            node_id: sampler_id,
            note: 36,
            data: sample_pcm,
            sample_rate: Some(44_100.0),
            channels: Some(1),
            base_bpm: None,
            layer: 0,
        })
        .expect("load sample");

    let wires = vec![
        RenderWire {
            source: seq_id,
            source_port: 0,
            target: sampler_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: sampler_id,
            source_port: 0,
            target: track_filters[0],
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: track_filters[0],
            source_port: 0,
            target: distortion_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: distortion_id,
            source_port: 0,
            target: delay_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: delay_id,
            source_port: 0,
            target: mixer_id,
            target_port: 3,
            feedback: false,
        },
        RenderWire {
            source: mixer_id,
            source_port: 0,
            target: limiter_id,
            target_port: 0,
            feedback: false,
        },
    ];
    let exec_order = vec![
        vec![ExecutionUnit::Node(seq_id)],
        vec![ExecutionUnit::Node(sampler_id)],
        vec![ExecutionUnit::Node(track_filters[0])],
        vec![ExecutionUnit::Node(distortion_id)],
        vec![ExecutionUnit::Node(delay_id)],
        vec![ExecutionUnit::Node(mixer_id)],
        vec![ExecutionUnit::Node(limiter_id)],
    ];
    cmd_q
        .push(AudioCommand::UpdateTopology {
            wires,
            execution_order: exec_order,
            definitions: Vec::new(),
            modulations: Vec::new(),
        })
        .expect("update topology");
    cmd_q
        .push(AudioCommand::SetMasterOutput(Some(limiter_id)))
        .expect("set master");
    cmd_q
        .push(AudioCommand::SetTransportPlaying(true))
        .expect("play");

    let mut out_buf = [0.0_f32; 256 * 2];
    for _ in 0..8 {
        state.process(&mut out_buf, None, &cmd_q);
    }
    assert!(deferred_gc.drain() < usize::MAX);

    let boot_net_bytes = NET_LIVE_BYTES.load(Ordering::SeqCst) - baseline_bytes;
    std::println!(
        "[EMBEDDED-PSRAM] AudioThreadState::new = {} B ({:.1} KiB), Full 16-Track Groovebox Boot = {} B ({:.2} MiB)",
        state_only_bytes,
        state_only_bytes as f64 / 1024.0,
        boot_net_bytes,
        boot_net_bytes as f64 / (1024.0 * 1024.0),
    );

    assert!(
        boot_net_bytes <= MAX_EMBEDDED_GROOVEBOX_ENGINE_BYTES,
        "Embedded 16-track Groovebox engine heap footprint ({boot_net_bytes} B = {:.2} MiB) exceeded cap ({MAX_EMBEDDED_GROOVEBOX_ENGINE_BYTES} B)",
        boot_net_bytes as f64 / (1024.0 * 1024.0),
    );

    // Prepare boxed SequencerData and boxed 64-slice payload off-RT before locking RT tracking.
    let boxed_seq = Box::new(tonband::data_model::SequencerData::default());
    let boxed_slices: Box<[(f32, f32)]> = (0..64)
        .map(|idx| (idx as f32 / 64.0, (idx + 1) as f32 / 64.0))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let mut inline_slices = [(0.0_f32, 0.0_f32); 64];
    for (idx, slot) in inline_slices.iter_mut().enumerate() {
        *slot = (idx as f32 / 64.0, (idx + 1) as f32 / 64.0);
    }

    // Verify 0 RT allocations and 0 RT deallocations across active playback, oversample toggle,
    // bypass toggle, DelayNode shared-buffer mode switches, inline MIDI/param/slices, and deferred drops.
    tonband::buffer_pool::set_allow_pool_expansion(false);
    state.pool.sync_expansion_policy_from_global();

    cmd_q
        .push(AudioCommand::SetNodeBypass(distortion_id, true))
        .expect("bypass distortion");
    cmd_q
        .push(AudioCommand::SetNodeBypass(distortion_id, false))
        .expect("unbypass distortion");
    cmd_q
        .push(AudioCommand::UpdateParam(
            distortion_id,
            Cow::Borrowed("oversample"),
            1.0,
        ))
        .expect("enable distortion oversample");
    cmd_q
        .push(AudioCommand::update_param_static(delay_id, "mode", 1.0))
        .expect("delay ping-pong mode");
    cmd_q
        .push(AudioCommand::inject_midi_single(
            sampler_id,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 36,
                    velocity: 0.85,
                },
            },
        ))
        .expect("inject inline midi");
    for batch_cmd in AudioCommand::set_slice_regions_inline_batches(sampler_id, &inline_slices) {
        cmd_q.push(batch_cmd).expect("push inline slice batch");
    }
    cmd_q
        .push(AudioCommand::SendNodeMessage(
            seq_id,
            tonband::graph::GraphMessage::UpdateSequencer(boxed_seq),
        ))
        .expect("update sequencer");
    cmd_q
        .push(AudioCommand::set_slice_regions_boxed(
            sampler_id,
            boxed_slices,
        ))
        .expect("set boxed slices");

    RT_ALLOC_COUNT.store(0, Ordering::SeqCst);
    RT_DEALLOC_COUNT.store(0, Ordering::SeqCst);
    RT_TRACKING_ACTIVE.store(1, Ordering::SeqCst);
    for step in 0..16usize {
        if step == 4 {
            cmd_q
                .push(AudioCommand::update_param_static(delay_id, "mode", 2.0))
                .expect("delay granular mode");
        } else if step == 8 {
            cmd_q
                .push(AudioCommand::update_param_static(delay_id, "mode", 3.0))
                .expect("delay spring mode");
        } else if step == 12 {
            cmd_q
                .push(AudioCommand::update_param_static(delay_id, "mode", 0.0))
                .expect("delay normal mode");
        }
        state.process(&mut out_buf, None, &cmd_q);
    }
    RT_TRACKING_ACTIVE.store(0, Ordering::SeqCst);
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let rt_allocs = RT_ALLOC_COUNT.load(Ordering::SeqCst);
    let rt_deallocs = RT_DEALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(
        rt_allocs, 0,
        "Expected 0 RT heap allocs on embedded Groovebox live ops, got {rt_allocs}"
    );
    assert_eq!(
        rt_deallocs, 0,
        "Expected 0 RT heap deallocs on embedded Groovebox live ops, got {rt_deallocs}"
    );
    assert!(
        deferred_gc.pending_len() >= 2,
        "Expected retired SequencerData + boxed slices queued in DeferredDropRing, got {}",
        deferred_gc.pending_len()
    );
    let drained_count = deferred_gc.drain();
    assert!(drained_count >= 2);
    assert!(deferred_gc.is_empty());

    // Verify 48 kHz sample-rate hot-swap stays within the embedded PSRAM budget.
    state.hot_swap_sample_rate_and_channels(48_000.0, 2);
    state.process(&mut out_buf, None, &cmd_q);
    let post_swap_bytes = NET_LIVE_BYTES.load(Ordering::SeqCst) - baseline_bytes;
    assert!(
        post_swap_bytes <= MAX_EMBEDDED_GROOVEBOX_ENGINE_BYTES + 131_072,
        "Post-48kHz swap heap footprint ({post_swap_bytes} B) exceeded budget",
    );
}
