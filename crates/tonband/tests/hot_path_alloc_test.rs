#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};

struct TrackingAllocator;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static DEALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static PRINTED_BACKTRACES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static IS_AUDIO_THREAD: Cell<bool> = const { Cell::new(false) };
    static SUPPRESS_TRACKING: Cell<bool> = const { Cell::new(false) };
}

fn tls_flag(key: &'static std::thread::LocalKey<Cell<bool>>) -> bool {
    matches!(key.try_with(Cell::get), Ok(true))
}

// SAFETY: All allocation/deallocation is delegated to `System` which is a
// valid GlobalAlloc implementation. The tracking counter is atomic.
unsafe impl GlobalAlloc for TrackingAllocator {
    // SAFETY: Delegates to the system allocator which upholds GlobalAlloc's contract.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !tls_flag(&SUPPRESS_TRACKING) {
            let is_audio = tls_flag(&IS_AUDIO_THREAD);
            let is_rt = tonband::safety::is_in_real_time_context();
            if is_audio || is_rt {
                let count = ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
                SUPPRESS_TRACKING
                    .try_with(|c| {
                        c.set(true);
                        let printed = PRINTED_BACKTRACES.load(Ordering::SeqCst);
                        if printed < 10 {
                            PRINTED_BACKTRACES.fetch_add(1, Ordering::SeqCst);
                            let bt = std::backtrace::Backtrace::force_capture();
                            let bt_str = std::format!(
                                "ALLOC #{} (size={}):\n{:#?}\n",
                                count + 1,
                                layout.size(),
                                bt
                            );
                            // SAFETY: Writing to stderr (fd 2) with a valid pointer
                            // and length from `bt_str`. `libc::write` is signal-safe.
                            unsafe {
                                #[cfg(windows)]
                                let n = bt_str.len().min(u32::MAX as usize) as libc::c_uint;
                                #[cfg(not(windows))]
                                let n = bt_str.len();
                                libc::write(2, bt_str.as_ptr().cast(), n);
                            }
                        } else {
                            let msg = "ALLOC: audio only (suppressed bt)\n";
                            // SAFETY: Writing to stderr (fd 2) with a valid pointer
                            // and length from a string literal. `libc::write` is signal-safe.
                            unsafe {
                                #[cfg(windows)]
                                let n = msg.len().min(u32::MAX as usize) as libc::c_uint;
                                #[cfg(not(windows))]
                                let n = msg.len();
                                libc::write(2, msg.as_ptr().cast(), n);
                            }
                        }
                        c.set(false);
                    })
                    .expect("SUPPRESS_TRACKING thread-local access failed");
            }
        }
        // SAFETY: Delegating allocation directly to the global `System` allocator conforming to `GlobalAlloc`.
        unsafe { System.alloc(layout) }
    }

    /// # Safety
    ///
    /// * `ptr` must denote a block of memory currently allocated via this allocator.
    /// * `layout` must be the same layout that was used to allocate that block of memory.
    // SAFETY: Deallocation contract delegated to `System`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !tls_flag(&SUPPRESS_TRACKING) {
            let is_audio = tls_flag(&IS_AUDIO_THREAD);
            let is_rt = tonband::safety::is_in_real_time_context();
            if is_audio || is_rt {
                DEALLOCATIONS.fetch_add(1, Ordering::SeqCst);
            }
        }
        // SAFETY: Delegating deallocation directly to the global `System` allocator conforming to `GlobalAlloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: TrackingAllocator = TrackingAllocator;

static TEST_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

use tonband::{
    commands::AudioCommand,
    data_model::ParameterId,
    graph::NodeId,
    modules::{
        arranger::{ArrangerState, AutomationCurve, AutomationPoint, CurveType},
        oscillator::OscillatorNode,
    },
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_no_allocs_on_hot_path() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;
    let sender = context.command_sender();

    let mut nodes = Vec::new();
    for _ in 0..4 {
        let id = NodeId::new();
        sender
            .send(AudioCommand::SpawnNode(
                id,
                Box::new(OscillatorNode::default()),
            ))
            .unwrap();
        nodes.push(id);
    }

    let mut curves = Vec::new();
    for i in 0..2 {
        let curve = AutomationCurve {
            node_target: nodes[i % nodes.len()],
            target_param: ParameterId::Custom("gain".into()),
            lane: tonband::data_model::AutomationLane {
                points: vec![
                    AutomationPoint {
                        position_beats: 0.0,
                        value: 200.0,
                        curve: CurveType::Linear,
                    },
                    AutomationPoint {
                        position_beats: 4.0,
                        value: 4000.0,
                        curve: CurveType::Linear,
                    },
                ],
                loop_start_idx: None,
                loop_end_idx: None,
            },
        };
        curves.push(curve);
    }

    sender
        .send(AudioCommand::UpdateArranger(Box::new(ArrangerState {
            automation_curves: curves,
            ..Default::default()
        })))
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(nodes[0])))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.render(0.1, |_| {});

    context.render(0.1, |_| {});

    let _pool_guard = PoolExpansionGuard::disable();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    context.render(1.0, |_progress| {
        // Enable tracking AFTER the first block finishes
        // to ignore the initial output buffer allocations in `render()`.
        IS_AUDIO_THREAD.with(|c| c.set(true));
    });

    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    DEALLOCATIONS.load(Ordering::SeqCst);

    assert_eq!(allocs, 0, "Found {allocs} allocations on the hot path!");
}

#[test]
fn test_update_arranger_no_allocs_on_hot_path() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;

    // Initialize arranger GC queue
    let gc_queue = std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(128));
    context.state.arranger_gc_queue = Some(gc_queue.clone());

    let id = NodeId::new();
    context.state.handle_command(AudioCommand::SpawnNode(
        id,
        Box::new(OscillatorNode::default()),
    ));
    context
        .state
        .handle_command(AudioCommand::SetMasterOutput(Some(id)));
    context.state.handle_command(AudioCommand::ForceRebuild);

    context.render(0.1, |_| {});

    // Clear any initial setup allocations
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    // Call handle_command directly in tracked audio thread mode
    let cmd = AudioCommand::UpdateArranger(Box::default());

    IS_AUDIO_THREAD.with(|c| c.set(true));
    context.state.handle_command(cmd);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    let deallocs = DEALLOCATIONS.load(Ordering::SeqCst);

    assert_eq!(allocs, 0, "Found {allocs} allocations on the hot path!");
    assert_eq!(
        deallocs, 0,
        "Found {deallocs} deallocations on the hot path!"
    );

    // Verify that the old ArrangerStates were successfully pushed to the GC queue
    assert!(
        !gc_queue.is_empty(),
        "Expected arranger GC queue to contain deallocated states"
    );

    // Drain it
    while let Some(old_state) = gc_queue.pop() {
        drop(old_state);
    }
}

#[test]
fn test_no_allocs_with_midi_events() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;
    let sender = context.command_sender();

    let id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            id,
            Box::new(tonband::modules::sampler::SamplerNode::new(4)),
        ))
        .unwrap();

    // Load sample into sampler
    let sample_data = std::sync::Arc::new(vec![0.0; 48_000]);
    sender
        .send(AudioCommand::LoadSample {
            node_id: id,
            note: 60,
            data: sample_data,
            sample_rate: Some(48_000.0),
            channels: Some(1),
            base_bpm: None,
            layer: 0,
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.render(0.1, |_| {});
    context.render(0.1, |_| {});

    let _pool_guard = PoolExpansionGuard::disable();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    let mut midi_injected = false;
    let sender_clone = sender;
    context.render(0.1, move |_progress| {
        if !midi_injected {
            midi_injected = true;
            sender_clone
                .send(AudioCommand::InjectMidi(
                    id,
                    vec![tonband::events::TimedMidiEvent {
                        timing: 0,
                        event: tonband::events::MidiEvent::NoteOn {
                            channel: 0,
                            note: 60,
                            velocity: 1.0,
                        },
                    }],
                ))
                .unwrap();
            IS_AUDIO_THREAD.with(|c| c.set(true));
        }
    });

    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Found {allocs} allocations on the MIDI hot path!"
    );
}

#[test]
fn test_no_allocs_pool_get_with_scan() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let _pool_guard = PoolExpansionGuard::disable();

    // Prewarm populates power-of-two buckets.
    // Requesting non-power-of-two sizes tests the exact-matching pop logic.
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    IS_AUDIO_THREAD.with(|c| c.set(true));
    let buf1 = pool.get_audio_buffer(1025, 1);
    let buf2 = pool.get_midi_buffer_with_capacity(33);
    let buf3 = pool.get_data_value_vec(17);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    drop(buf1);
    drop(buf2);
    drop(buf3);

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Found {allocs} allocations during pool get scan!"
    );
}

#[test]
fn test_no_allocs_full_patch() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;
    let sender = context.command_sender();

    let sampler_id = NodeId::new();
    let reverb_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(tonband::modules::sampler::SamplerNode::new(4)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            reverb_id,
            Box::new(tonband::modules::reverb::ReverbNode::default()),
        ))
        .unwrap();

    // Wire Sampler -> Reverb
    sender
        .send(AudioCommand::UpdateTopology {
            wires: vec![tonband::commands::RenderWire {
                source: sampler_id,
                source_port: 0,
                target: reverb_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![tonband::graph::ExecutionUnit::Node(sampler_id)],
                vec![tonband::graph::ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.render(0.1, |_| {});
    context.render(0.1, |_| {});

    let _pool_guard = PoolExpansionGuard::disable();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    sender
        .send(AudioCommand::InjectMidi(
            sampler_id,
            vec![tonband::events::TimedMidiEvent {
                timing: 0,
                event: tonband::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 36,
                    velocity: 1.0,
                },
            }],
        ))
        .unwrap();

    context.render(0.5, |_progress| {
        IS_AUDIO_THREAD.with(|c| c.set(true));
    });

    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Found {allocs} allocations on full patch hot path!"
    );
}

#[test]
fn test_no_allocs_sequencer_plocks_comping_clip_launcher_and_looper() {
    use tonband::{
        data_model::{CompLane, CompZone, NoteEvent, SequencerData, TakeRegion},
        graph::GraphMessage,
        modules::{
            clip_launcher::ClipLauncherNode, live_looper::LiveLooperNode, sequencer::SequencerNode,
        },
        queues::StatusQueue,
    };

    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;
    context.state.realtime_safety_checks = true;
    context.state.subsystem_mask = tonband::graph::RenderSubsystemMask::LIVE_ALL;
    let status_queue = std::sync::Arc::new(StatusQueue::with_capacity(16));
    context.state.status_queue = Some(std::sync::Arc::clone(&status_queue));

    let clip_id = NodeId::new();
    let seq_id = NodeId::new();
    let osc_id = NodeId::new();
    let looper_id = NodeId::new();

    let mut seq_node = SequencerNode::default();
    let mut seq_data = SequencerData::default();
    for step_idx in 0..4usize {
        seq_data.tracks[0].patterns[0].notes.push(NoteEvent {
            step: step_idx as f32,
            trigger: true,
            note: 60 + (step_idx as u8),
            velocity: 0.9,
            duration: 0.5,
            parameter_locks: vec![
                (std::borrow::Cow::Owned(String::from("cutoff")), 0.75),
                (std::borrow::Cow::Owned(String::from("sample_start")), 0.25),
                (std::borrow::Cow::Owned(String::from("preset")), 0.1),
            ],
            ..Default::default()
        });
    }
    seq_data.tracks[1].comping.lanes.push(CompLane {
        name: "Take 1".into(),
        regions: vec![TakeRegion {
            id: "take_0".into(),
            start_beat: 0.0,
            length_beats: 4.0,
            media_offset_beats: 0.0,
            notes: vec![],
        }],
    });
    seq_data.tracks[1].comping.active_zones.push(CompZone {
        start_beat: 0.0,
        length_beats: 4.0,
        take_id: "take_0".into(),
        fade_in_beats: 0.25,
        fade_out_beats: 0.25,
        ..Default::default()
    });
    seq_node.handle_message_impl(GraphMessage::UpdateSequencer(Box::new(seq_data)));

    let looper_empty_id = NodeId::new();
    let mut recorded_looper = LiveLooperNode::new();
    // Buffers are sized in ctivate_impl, which must run before a loop length is set.
    recorded_looper.activate_impl(48_000.0, 256);
    recorded_looper.loop_length = 2_400;
    recorded_looper.is_playing = true;
    recorded_looper.base_buffer[..4_800].fill(0.35);

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            clip_id,
            Box::new(ClipLauncherNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(seq_id, Box::new(seq_node)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            looper_empty_id,
            Box::new(LiveLooperNode::new()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            looper_id,
            Box::new(recorded_looper),
        ))
        .unwrap();

    let mut wires = Vec::new();
    for track_idx in 0..16usize {
        wires.push(tonband::commands::RenderWire {
            source: clip_id,
            source_port: track_idx,
            target: seq_id,
            target_port: 27 + track_idx,
            feedback: false,
        });
        wires.push(tonband::commands::RenderWire {
            source: clip_id,
            source_port: 32 + track_idx,
            target: seq_id,
            target_port: 11 + track_idx,
            feedback: false,
        });
    }
    wires.push(tonband::commands::RenderWire {
        source: osc_id,
        source_port: 0,
        target: looper_id,
        target_port: 0,
        feedback: false,
    });

    sender
        .send(AudioCommand::UpdateTopology {
            wires,
            execution_order: vec![
                vec![tonband::graph::ExecutionUnit::Node(clip_id)],
                vec![tonband::graph::ExecutionUnit::Node(seq_id)],
                vec![
                    tonband::graph::ExecutionUnit::Node(osc_id),
                    tonband::graph::ExecutionUnit::Node(looper_empty_id),
                ],
                vec![tonband::graph::ExecutionUnit::Node(looper_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(looper_id)))
        .unwrap();
    sender
        .send(AudioCommand::SetTransportPlaying(true))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    let receiver = sender.receiver();
    let mut block_buf = [0.0_f32; 256 * 2];
    let hw_input = [0.05_f32; 256 * 2];
    for _ in 0..16 {
        context
            .state
            .process(&mut block_buf, Some(&hw_input), &receiver);
    }
    while status_queue.try_receive().is_some() {}

    let _pool_guard = PoolExpansionGuard::disable();
    context.state.pool.sync_expansion_policy_from_global();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    // Deliberately exceed StatusQueue + garbage_queue capacity (16 + 16) across 200 RT callbacks
    // so evicted/overflowed StatusUpdate::LooperWaveform and LooperLayers items drop on RT too.
    IS_AUDIO_THREAD.with(|c| c.set(true));
    for _ in 0..200 {
        context
            .state
            .process(&mut block_buf, Some(&hw_input), &receiver);
    }
    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    let deallocs = DEALLOCATIONS.load(Ordering::SeqCst);

    while status_queue.try_receive().is_some() {}

    assert_eq!(
        allocs, 0,
        "Expected 0 RT heap allocations across P-locks + comping + ClipLauncher + LiveLooper, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "Expected 0 RT heap deallocations across P-locks + comping + ClipLauncher + LiveLooper, got {deallocs}"
    );
}

#[test]
fn test_embedded_modular_graph_steady_state_zero_allocs() {
    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut graph = tonband::embedded_graph::EmbeddedModularGraph::new(48_000.0);
    assert_eq!(graph.spawn_node(1, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(2, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(3, "MasterBus"), Ok(true));
    assert_eq!(graph.connect_nodes(1, "out", 2, "in"), Ok(true));
    assert_eq!(graph.connect_nodes(2, "out", 3, "in"), Ok(true));
    assert!(graph.set_master_output(3));

    let cutoff_u32 = graph.param_index(2, "cutoff").expect("cutoff index");
    let res_u32 = graph.param_index(2, "resonance").expect("resonance index");

    assert!(graph.note_on(1, 0, 60, 0.85, 0));
    assert_eq!(graph.render_planar_in_place(128), 128);

    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);
    PRINTED_BACKTRACES.store(0, Ordering::SeqCst);

    IS_AUDIO_THREAD.with(|c| c.set(true));
    let mut max_peak = 0.0_f32;
    for step in 0..64_u32 {
        let fc = 400.0 + (step as f32) * 55.0;
        assert!(graph.set_node_parameter_fast(2, cutoff_u32, fc));
        assert!(graph.set_node_parameter_fast(2, res_u32, 0.30));
        if step % 8 == 0 {
            let note = 60 + ((step / 8) as u8 % 7);
            assert!(graph.note_on(1, 0, note, 0.82, 4));
            assert!(graph.control_change(1, 0, 1, 0.35, 8));
            assert!(graph.pitch_bend(1, 0, 0.12, 12));
        } else if step % 8 == 6 {
            let note = 60 + ((step / 8) as u8 % 7);
            assert!(graph.note_off(1, 0, note, 16));
        }
        let n = graph.render_planar_in_place(128);
        assert_eq!(n, 128);
        for &s in graph.planar_left_slice(n) {
            max_peak = max_peak.max(s.abs());
        }
    }
    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    let deallocs = DEALLOCATIONS.load(Ordering::SeqCst);
    assert!(max_peak > 0.02, "expected audible output, got {max_peak}");
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "EmbeddedModularGraph steady-state hot path must perform 0 allocs and 0 deallocs, got ({allocs}, {deallocs})"
    );
}

#[test]
fn test_live_sequencer_slices_and_pdc_zero_rt_allocs_and_deallocs() {
    use tonband::{
        data_model::{NoteEvent, SequencerData},
        events::{MidiEvent, TimedMidiEvent},
        graph::{ExecutionUnit, GraphMessage},
        modules::{
            ladder_filter::LadderFilterNode, mixer::MixerNode, sampler::SamplerNode,
            sequencer::SequencerNode,
        },
    };

    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;
    let sender = context.command_sender();

    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();
    let filter_a_id = NodeId::new();
    let filter_b_id = NodeId::new();
    let mixer_id = NodeId::new();

    let sampler = SamplerNode::new(4);
    let pcm = std::sync::Arc::new(vec![0.35_f32; 8_192]);

    let mut filter_a = LadderFilterNode::default();
    filter_a.oversample = 1.0;

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .unwrap();
    sender
        .send(AudioCommand::LoadSample {
            node_id: sampler_id,
            note: 36,
            data: pcm,
            sample_rate: Some(48_000.0),
            channels: Some(1),
            base_bpm: None,
            layer: 0,
        })
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(filter_a_id, Box::new(filter_a)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            filter_b_id,
            Box::new(LadderFilterNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            mixer_id,
            Box::new(MixerNode::default()),
        ))
        .unwrap();

    let wires = vec![
        tonband::commands::RenderWire {
            source: seq_id,
            source_port: 0,
            target: sampler_id,
            target_port: 0,
            feedback: false,
        },
        tonband::commands::RenderWire {
            source: sampler_id,
            source_port: 0,
            target: filter_a_id,
            target_port: 0,
            feedback: false,
        },
        tonband::commands::RenderWire {
            source: sampler_id,
            source_port: 0,
            target: filter_b_id,
            target_port: 0,
            feedback: false,
        },
        tonband::commands::RenderWire {
            source: filter_a_id,
            source_port: 0,
            target: mixer_id,
            target_port: 3,
            feedback: false,
        },
        tonband::commands::RenderWire {
            source: filter_b_id,
            source_port: 0,
            target: mixer_id,
            target_port: 4,
            feedback: false,
        },
        tonband::commands::RenderWire {
            source: mixer_id,
            source_port: 0,
            target: filter_b_id,
            target_port: 1,
            feedback: true,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![
                    ExecutionUnit::Node(filter_a_id),
                    ExecutionUnit::Node(filter_b_id),
                ],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: Vec::new(),
            modulations: Vec::new(),
        })
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .unwrap();
    sender
        .send(AudioCommand::SetTransportPlaying(true))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    let mut deferred_gc = context
        .state
        .take_deferred_drop_consumer()
        .expect("AudioThreadState must expose a single DeferredDropConsumer");
    assert!(
        context.state.take_deferred_drop_consumer().is_none(),
        "Second take_deferred_drop_consumer() call must return None"
    );

    let receiver = sender.receiver();
    let mut block_buf = [0.0_f32; 256 * 2];
    for _ in 0..8 {
        context.state.process(&mut block_buf, None, &receiver);
    }
    assert!(deferred_gc.drain() < usize::MAX);

    // Prepare boxed SequencerData and 64-slice payloads OFF the audio thread (on Core 0 / UI).
    let mut seq_data = SequencerData::default();
    seq_data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note_index: 36,
        velocity: 0.9,
        duration: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    let boxed_seq = Box::new(seq_data);
    let slices_64: Vec<(f32, f32)> = (0..64)
        .map(|idx| (idx as f32 / 64.0, (idx + 1) as f32 / 64.0))
        .collect();
    let slices_64_boxed: Box<[(f32, f32)]> = slices_64.clone().into_boxed_slice();
    let mut slices_64_inline = [(0.0_f32, 0.0_f32); 64];
    for (idx, slot) in slices_64_inline.iter_mut().enumerate() {
        *slot = (idx as f32 / 64.0, (idx + 1) as f32 / 64.0);
    }
    let heap_midi_vec = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 0.85,
        },
    }];

    sender
        .send(AudioCommand::SendNodeMessage(
            seq_id,
            GraphMessage::UpdateSequencer(boxed_seq),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetSlices { slices: slices_64 },
        ))
        .unwrap();
    sender
        .send(AudioCommand::set_slice_regions_boxed(
            sampler_id,
            slices_64_boxed,
        ))
        .unwrap();
    for cmd in AudioCommand::set_slice_regions_inline_batches(sampler_id, &slices_64_inline) {
        sender.send(cmd).unwrap();
    }
    sender
        .send(AudioCommand::update_param_static(
            filter_a_id,
            "oversample",
            0.0,
        ))
        .unwrap();
    sender
        .send(AudioCommand::InjectMidi(sampler_id, heap_midi_vec))
        .unwrap();
    sender
        .send(AudioCommand::inject_midi_single(
            sampler_id,
            TimedMidiEvent {
                timing: 8,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 37,
                    velocity: 0.80,
                },
            },
        ))
        .unwrap();
    sender
        .send(AudioCommand::inject_midi_inline(
            sampler_id,
            &[TimedMidiEvent {
                timing: 32,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 37,
                    velocity: 0.0,
                },
            }],
        ))
        .unwrap();

    let _pool_guard = PoolExpansionGuard::disable();
    context.state.pool.sync_expansion_policy_from_global();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    IS_AUDIO_THREAD.with(|c| c.set(true));
    context.state.process(&mut block_buf, None, &receiver);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    // Toggle oversample back to 1.0 via Cow::Borrowed to exercise runtime PDC both ways.
    sender
        .send(AudioCommand::UpdateParam(
            filter_a_id,
            std::borrow::Cow::Borrowed("oversample"),
            1.0,
        ))
        .unwrap();

    IS_AUDIO_THREAD.with(|c| c.set(true));
    context.state.process(&mut block_buf, None, &receiver);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    let deallocs = DEALLOCATIONS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Expected 0 RT allocations across UpdateSequencer + 64-slice + InjectMidiInline + PDC toggle, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "Expected 0 RT deallocations across UpdateSequencer + 64-slice + InjectMidiInline + PDC toggle, got {deallocs}"
    );
    assert!(
        deferred_gc.pending_len() >= 4,
        "Expected >= 4 retired heap allocations queued in DeferredDropRing, got {}",
        deferred_gc.pending_len()
    );

    // Verify off-RT collector drains and actually frees the retired heap allocations.
    IS_AUDIO_THREAD.with(|c| c.set(true));
    DEALLOCATIONS.store(0, Ordering::SeqCst);
    let drained_items = deferred_gc.drain();
    let collector_deallocs = DEALLOCATIONS.load(Ordering::SeqCst);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    assert!(
        drained_items >= 4,
        "Expected collector to drain >= 4 retired items, got {drained_items}"
    );
    assert!(
        collector_deallocs >= 4,
        "Expected collector drain() to free >= 4 heap blocks off-RT, got {collector_deallocs}"
    );
    assert!(deferred_gc.is_empty());
}

#[test]
fn test_set_tempo_map_and_update_transport_no_rt_allocs_or_deallocs() {
    use tonband::graph::{TempoMap, TempoPoint, Transport};

    let _guard = TEST_MUTEX.lock().unwrap();
    tonband::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    context.state.parallel_enabled = false;

    let mut deferred_gc = context
        .state
        .take_deferred_drop_consumer()
        .expect("AudioThreadState must expose a single DeferredDropConsumer");

    let initial_map = TempoMap::new(vec![
        TempoPoint {
            beat: 0.0,
            bpm: 118.0,
        },
        TempoPoint {
            beat: 4.0,
            bpm: 136.0,
        },
    ]);
    assert!(
        !context
            .state
            .handle_command(AudioCommand::SetTempoMap(Some(initial_map)))
    );
    assert!(deferred_gc.drain() < usize::MAX);

    let replacement_map = TempoMap::new(vec![
        TempoPoint {
            beat: 0.0,
            bpm: 126.0,
        },
        TempoPoint {
            beat: 8.0,
            bpm: 150.0,
        },
    ]);
    let replacement_transport = Transport {
        playing: false,
        bpm: 132.0,
        position: 2.0,
        tempo_map: Some(TempoMap::new(vec![
            TempoPoint {
                beat: 0.0,
                bpm: 128.0,
            },
            TempoPoint {
                beat: 4.0,
                bpm: 144.0,
            },
        ])),
        time_sig_map: std::sync::Arc::new(vec![(0.0, 3, 4), (12.0, 7, 8)]),
        ..Transport::default()
    };

    let _pool_guard = PoolExpansionGuard::disable();
    ALLOCATIONS.store(0, Ordering::SeqCst);
    DEALLOCATIONS.store(0, Ordering::SeqCst);

    IS_AUDIO_THREAD.with(|c| c.set(true));
    assert!(
        !context
            .state
            .handle_command(AudioCommand::SetTempoMap(Some(replacement_map)))
    );
    assert!(
        !context
            .state
            .handle_command(AudioCommand::UpdateTransport(replacement_transport))
    );
    assert!(
        !context
            .state
            .handle_command(AudioCommand::SetTempoMap(None))
    );
    IS_AUDIO_THREAD.with(|c| c.set(false));

    let allocs = ALLOCATIONS.load(Ordering::SeqCst);
    let deallocs = DEALLOCATIONS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Expected 0 RT allocations in SetTempoMap + UpdateTransport, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "Expected 0 RT deallocations in SetTempoMap + UpdateTransport, got {deallocs}"
    );
    assert_eq!(context.state.transport.tempo_map, None);
    assert!((context.state.transport.bpm - 128.0).abs() < 1e-4);
    assert_eq!(
        context.state.transport.time_sig_map.as_slice(),
        &[(0.0, 3, 4), (12.0, 7, 8)]
    );
    assert_eq!(
        deferred_gc.pending_len(),
        4,
        "Expected 4 retired Arcs queued in DeferredDropRing, got {}",
        deferred_gc.pending_len()
    );

    IS_AUDIO_THREAD.with(|c| c.set(true));
    DEALLOCATIONS.store(0, Ordering::SeqCst);
    let drained_items = deferred_gc.drain();
    let collector_deallocs = DEALLOCATIONS.load(Ordering::SeqCst);
    IS_AUDIO_THREAD.with(|c| c.set(false));

    assert_eq!(drained_items, 4);
    assert!(
        collector_deallocs >= 8,
        "Expected collector drain() to free >= 8 heap blocks off-RT (4 ArcInner + 4 Vec buffers), got {collector_deallocs}"
    );
    assert!(deferred_gc.is_empty());
}
