//! Integration and real-time zero-allocation tests for `tonband::prelude::*` and
//! `EmbeddedModularGraph` ergonomic Rust embedding APIs.

#![cfg(feature = "std")]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use tonband::{
    embedded_graph::{MAX_WORKLET_PLANAR_FRAMES, constants::EMBEDDED_COMMAND_QUEUE_CAPACITY},
    engine::CommandReceiver,
    prelude::*,
};

struct CountingAllocator;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Every method delegates directly to `std::alloc::System`, preserving all layout,
// alignment, and pointer validity invariants of `GlobalAlloc` while updating thread-local
// `Cell` counters without performing any heap allocation.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Caller guarantees `layout` has non-zero size and valid alignment.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Caller guarantees `layout` has non-zero size and valid alignment.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                DEALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Caller guarantees `ptr` was allocated by `System` with matching `layout`.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        TRACK_ALLOCS.with(|tracking| {
            if tracking.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
                DEALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Caller guarantees `ptr`, `layout`, and `new_size` uphold `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

struct AllocGuard;

impl Drop for AllocGuard {
    fn drop(&mut self) {
        TRACK_ALLOCS.with(|tracking| tracking.set(false));
    }
}

fn measure_allocs<R>(op: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|tracking| tracking.set(true));
    let guard = AllocGuard;
    let output = op();
    drop(guard);
    let allocs = ALLOC_COUNT.with(Cell::get);
    let deallocs = DEALLOC_COUNT.with(Cell::get);
    (output, allocs, deallocs)
}

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const NODE_SYNTH: u32 = 1;
const NODE_FILTER: u32 = 2;
const NODE_REVERB: u32 = 3;
const NODE_MASTER: u32 = 4;
const MIDI_CH: u8 = 0;
const MIDI_CC_MOD_WHEEL: u8 = 1;
const SENTINEL_SAMPLE: f32 = 77.5;

const fn assert_param_enum_in_prelude<T: ParamEnum>() -> &'static [&'static str] {
    T::CANONICAL_TAGS
}

#[test]
fn prelude_surface_and_typed_module_catalog() {
    // Confirm root re-export and `core::error::Error` implementation.
    let root_err: tonband::EmbeddedGraphError = EmbeddedGraphError::EmptyChain;
    let dyn_err: &dyn core::error::Error = &root_err;
    assert_ne!(dyn_err.to_string(), "");

    // Confirm core authoring and registry types are in scope via `prelude::*`.
    assert_ne!(NodeId::new(), NodeId::new());
    assert_eq!(DataValue::Control(0.5).as_control(), Some(0.5));
    assert_eq!(DataType::Audio, DataType::Audio);
    let midi = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH,
            note: 60,
            velocity: 0.8,
        },
    };
    assert_eq!(midi.timing, 0);
    let cmd = AudioCommand::SetTransportPlaying(true);
    assert!(matches!(cmd, AudioCommand::SetTransportPlaying(true)));
    assert!(core::mem::size_of::<DataBatch>() > 0);
    assert!(core::mem::size_of::<(NodeDefinition, PortDefinition, ModuleRegistry)>() > 0);
    assert!(core::mem::size_of::<Option<&dyn GraphNode>>() > 0);
    assert_ne!(
        assert_param_enum_in_prelude::<tonband::modules::oversample::OversampleFactor>().len(),
        0
    );
    assert!(core::mem::size_of::<ProcessContext<'_>>() > 0);
    #[cfg(feature = "realtime-cpal")]
    {
        assert!(core::mem::size_of::<RealtimeAudioDriver>() > 0);
    }

    let summaries: Vec<EmbeddedModuleSummary> = EmbeddedModularGraph::available_modules();
    assert!(
        summaries.len() >= 20,
        "expected rich module catalog, found {}",
        summaries.len()
    );
    assert!(
        summaries
            .iter()
            .any(|m| m.name == "PolySynth" && m.is_generator)
    );

    let poly: EmbeddedModuleDescriptor = EmbeddedModularGraph::find_module_descriptor("PolySynth")
        .expect("PolySynth descriptor must resolve");
    assert_eq!(poly.name, "PolySynth");
    assert_eq!(poly.snake_name, "poly_synth");
    assert!(poly.is_generator);
    assert_ne!(poly.outputs.len(), 0);
    assert_ne!(poly.parameters.len(), 0);

    let graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.sample_rate(), SAMPLE_RATE_HZ);
    assert_eq!(graph.module_descriptor("poly_synth"), Some(poly));
    assert!(EmbeddedModularGraph::find_module_descriptor("").is_none());
    assert!(EmbeddedModularGraph::find_module_descriptor("NoSuchModuleXyz").is_none());
}

#[test]
fn chain_happy_path_and_atomic_error_handling() {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.master_output_node(), None);
    assert!(!graph.has_node(NODE_SYNTH));

    // Empty slice fails cleanly.
    assert_eq!(graph.chain(&[]), Err(EmbeddedGraphError::EmptyChain));
    assert_eq!(graph.node_count(), 0);

    // Empty module type fails without leaking earlier stages.
    assert_eq!(
        graph.chain(&[(NODE_SYNTH, "PolySynth"), (NODE_FILTER, "   ")]),
        Err(EmbeddedGraphError::EmptyModuleType {
            node_id: NODE_FILTER
        })
    );
    assert_eq!(graph.node_count(), 0);
    assert!(!graph.has_node(NODE_SYNTH));

    // Unknown module fails without leaking earlier stages.
    let invalid_err = graph
        .chain(&[(NODE_SYNTH, "PolySynth"), (NODE_FILTER, "BogusModule999")])
        .expect_err("unknown module must fail");
    assert_eq!(
        invalid_err,
        EmbeddedGraphError::UnknownModule {
            node_id: NODE_FILTER,
            module_type: String::from("BogusModule999"),
        }
    );
    assert!(invalid_err.to_string().contains("BogusModule999"));
    assert_eq!(graph.node_count(), 0);

    // Duplicate node ID inside the same chain slice fails cleanly.
    assert_eq!(
        graph.chain(&[(NODE_SYNTH, "PolySynth"), (NODE_SYNTH, "ZdfFilter")]),
        Err(EmbeddedGraphError::DuplicateNodeId {
            node_id: NODE_SYNTH
        })
    );
    assert_eq!(graph.node_count(), 0);

    // Happy-path 4-stage chain: PolySynth -> filter -> Reverb -> MasterBus.
    let filter_name = if EmbeddedModularGraph::find_module_descriptor("LadderFilter").is_some() {
        "LadderFilter"
    } else {
        "ZdfFilter"
    };
    graph
        .chain(&[
            (NODE_SYNTH, "PolySynth"),
            (NODE_FILTER, filter_name),
            (NODE_REVERB, "Reverb"),
            (NODE_MASTER, "MasterBus"),
        ])
        .expect("valid 4-stage chain must succeed");

    for id in [NODE_SYNTH, NODE_FILTER, NODE_REVERB, NODE_MASTER] {
        assert!(graph.has_node(id), "expected node {id} to exist");
    }
    assert!(!graph.has_node(99));
    assert_eq!(graph.node_count(), 4);
    assert_eq!(graph.master_output_node(), Some(NODE_MASTER));

    // Duplicate node ID against an already-spawned node preserves existing graph untouched.
    assert_eq!(
        graph.chain(&[(10, "PolySynth"), (NODE_FILTER, "Reverb")]),
        Err(EmbeddedGraphError::DuplicateNodeId {
            node_id: NODE_FILTER
        })
    );
    assert!(!graph.has_node(10));
    assert_eq!(graph.node_count(), 4);
    assert_eq!(graph.master_output_node(), Some(NODE_MASTER));

    // Invalid port transition rolls back inserted nodes and preserves prior master output.
    if let Some(zero_input_mod) =
        EmbeddedModularGraph::available_modules()
            .into_iter()
            .find(|summary| {
                EmbeddedModularGraph::find_module_descriptor(&summary.name)
                    .is_some_and(|d| d.inputs.is_empty() && !d.outputs.is_empty())
            })
    {
        let port_err = graph
            .chain(&[(20, "PolySynth"), (21, &zero_input_mod.name)])
            .expect_err("wiring audio into a zero-input node must fail");
        assert!(
            matches!(
                port_err,
                EmbeddedGraphError::InvalidPort { node_id: 21, .. }
            ),
            "expected InvalidPort on node 21, got {port_err:?}"
        );
        assert!(!graph.has_node(20));
        assert!(!graph.has_node(21));
        assert_eq!(graph.node_count(), 4);
        assert_eq!(graph.master_output_node(), Some(NODE_MASTER));
    }

    // Verify the surviving 4-stage chain renders audible finite audio.
    assert!(graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.85, 0));
    let mut out = [0.0_f32; 1_024];
    assert_eq!(graph.render_interleaved_into(&mut out), 512);
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(
        graph.peak_left() > 1.0e-3 && graph.peak_right() > 1.0e-3,
        "expected audible stereo signal from chained graph (L={}, R={})",
        graph.peak_left(),
        graph.peak_right()
    );
}

fn build_identical_test_graph() -> EmbeddedModularGraph {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph
        .chain(&[
            (NODE_SYNTH, "PolySynth"),
            (NODE_FILTER, "ZdfFilter"),
            (NODE_REVERB, "Reverb"),
            (NODE_MASTER, "MasterBus"),
        ])
        .expect("chain test graph");
    assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", 1_900.0));
    assert!(graph.set_node_parameter(NODE_FILTER, "resonance", 0.32));
    assert!(graph.set_node_parameter(NODE_REVERB, "mix", 0.25));
    assert!(graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.82, 0));
    assert!(graph.note_on(NODE_SYNTH, MIDI_CH, 64, 0.78, 7));
    assert!(graph.note_on(NODE_SYNTH, MIDI_CH, 67, 0.75, 19));
    graph
}

#[test]
fn render_interleaved_into_bit_parity_across_odd_and_multichunk_buffers() {
    let mut graph_interleaved = build_identical_test_graph();
    let mut graph_planar = build_identical_test_graph();

    // Empty and 1-sample odd buffers render 0 frames and zero any trailing element.
    assert_eq!(graph_interleaved.render_interleaved_into(&mut []), 0);
    assert_eq!(graph_interleaved.peak_left(), 0.0);

    let mut single_odd = [SENTINEL_SAMPLE];
    assert_eq!(
        graph_interleaved.render_interleaved_into(&mut single_odd),
        0
    );
    assert_eq!(single_odd[0], 0.0);

    // Exercise odd sample counts, prime frame counts, exact boundary, and > 4096 multi-chunk runs.
    let sample_lengths = [
        17_usize,                                  // 8 frames + 1 odd trailing sample
        258_usize,                                 // 129 prime frames
        515_usize,                                 // 257 frames + 1 odd trailing sample
        MAX_WORKLET_PLANAR_FRAMES * 2,             // exact 4096-frame boundary
        (MAX_WORKLET_PLANAR_FRAMES + 907) * 2 + 1, // 5003 frames (multi-chunk) + 1 trailing sample
    ];

    for sample_len in sample_lengths {
        let expected_frames = sample_len / 2;
        let mut interleaved = vec![SENTINEL_SAMPLE; sample_len];
        let mut left = vec![SENTINEL_SAMPLE; expected_frames];
        let mut right = vec![SENTINEL_SAMPLE; expected_frames];

        let got_frames = graph_interleaved.render_interleaved_into(&mut interleaved);
        let ref_frames = graph_planar.render_planar_block(&mut left, &mut right);
        assert_eq!(got_frames, expected_frames);
        assert_eq!(ref_frames, expected_frames);

        for frame in 0..expected_frames {
            let got_l = interleaved[frame * 2];
            let got_r = interleaved[frame * 2 + 1];
            assert_eq!(
                got_l.to_bits(),
                left[frame].to_bits(),
                "left sample mismatch at frame {frame} for sample_len={sample_len}"
            );
            assert_eq!(
                got_r.to_bits(),
                right[frame].to_bits(),
                "right sample mismatch at frame {frame} for sample_len={sample_len}"
            );
        }
        if sample_len % 2 == 1 {
            assert_eq!(
                interleaved[sample_len - 1],
                0.0,
                "trailing odd sample must be zeroed for sample_len={sample_len}"
            );
        }
        assert_eq!(
            graph_interleaved.peak_left().to_bits(),
            graph_planar.peak_left().to_bits(),
            "peak_left mismatch for sample_len={sample_len}"
        );
        assert_eq!(
            graph_interleaved.peak_right().to_bits(),
            graph_planar.peak_right().to_bits(),
            "peak_right mismatch for sample_len={sample_len}"
        );
        assert_eq!(
            graph_interleaved.rms_level().to_bits(),
            graph_planar.rms_level().to_bits(),
            "rms_level mismatch for sample_len={sample_len}"
        );
    }
}

#[test]
fn real_time_callback_operations_perform_zero_heap_allocations() {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph
        .chain(&[
            (NODE_SYNTH, "PolySynth"),
            (NODE_FILTER, "ZdfFilter"),
            (NODE_REVERB, "Reverb"),
            (NODE_MASTER, "MasterBus"),
        ])
        .expect("chain rt graph");

    let cutoff_idx = graph
        .param_index(NODE_FILTER, "cutoff")
        .expect("ZdfFilter cutoff index");
    let mut callback_buf = vec![0.0_f32; 512];
    let mut large_callback_buf = vec![0.0_f32; (MAX_WORKLET_PLANAR_FRAMES + 1_024) * 2];

    // Warm up one block after topology construction, matching real-time callback activation.
    assert_eq!(graph.render_interleaved_into(&mut callback_buf), 256);

    let (ok_on, on_allocs, on_deallocs) =
        measure_allocs(|| graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.85, 0));
    assert!(ok_on);
    assert_eq!((on_allocs, on_deallocs), (0, 0), "note_on allocated");

    let (ok_param, p_allocs, p_deallocs) =
        measure_allocs(|| graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, 2_400.0));
    assert!(ok_param);
    assert_eq!(
        (p_allocs, p_deallocs),
        (0, 0),
        "set_node_parameter_fast allocated"
    );

    let (ok_cc, cc_allocs, cc_deallocs) =
        measure_allocs(|| graph.control_change(NODE_SYNTH, MIDI_CH, MIDI_CC_MOD_WHEEL, 0.5, 16));
    assert!(ok_cc);
    assert_eq!((cc_allocs, cc_deallocs), (0, 0), "control_change allocated");

    let (ok_pb, pb_allocs, pb_deallocs) =
        measure_allocs(|| graph.pitch_bend(NODE_SYNTH, MIDI_CH, 0.25, 32));
    assert!(ok_pb);
    assert_eq!((pb_allocs, pb_deallocs), (0, 0), "pitch_bend allocated");

    let (frames_short, r_allocs, r_deallocs) =
        measure_allocs(|| graph.render_interleaved_into(&mut callback_buf));
    assert_eq!(frames_short, 256);
    assert_eq!(
        (r_allocs, r_deallocs),
        (0, 0),
        "render_interleaved_into (256 frames) allocated"
    );

    let (ok_off, off_allocs, off_deallocs) =
        measure_allocs(|| graph.note_off(NODE_SYNTH, MIDI_CH, 60, 64));
    assert!(ok_off);
    assert_eq!((off_allocs, off_deallocs), (0, 0), "note_off allocated");

    let (frames_large, lg_allocs, lg_deallocs) =
        measure_allocs(|| graph.render_interleaved_into(&mut large_callback_buf));
    assert_eq!(frames_large, MAX_WORKLET_PLANAR_FRAMES + 1_024);
    assert_eq!(
        (lg_allocs, lg_deallocs),
        (0, 0),
        "render_interleaved_into (> 4096 multi-chunk) allocated"
    );

    // Sustained 32-callback mixed MIDI + modulation + interleaved render stress test.
    let (max_peak, loop_allocs, loop_deallocs) = measure_allocs(|| {
        let mut peak = 0.0_f32;
        for block in 0..32_u32 {
            let note = 48 + ((block % 12) as u8);
            assert!(graph.note_on(NODE_SYNTH, MIDI_CH, note, 0.8, 0));
            assert!(graph.set_node_parameter_fast(
                NODE_FILTER,
                cutoff_idx,
                600.0 + (block as f32) * 80.0,
            ));
            assert!(graph.control_change(NODE_SYNTH, MIDI_CH, MIDI_CC_MOD_WHEEL, 0.35, 8));
            assert!(graph.pitch_bend(NODE_SYNTH, MIDI_CH, -0.1, 16));
            assert_eq!(graph.render_interleaved_into(&mut callback_buf), 256);
            assert!(graph.note_off(NODE_SYNTH, MIDI_CH, note, 0));
            peak = peak.max(graph.peak_left()).max(graph.peak_right());
        }
        assert!(graph.all_notes_off(NODE_SYNTH));
        assert_eq!(graph.render_interleaved_into(&mut callback_buf), 256);
        peak
    });
    assert_eq!(
        (loop_allocs, loop_deallocs),
        (0, 0),
        "sustained 32-block real-time loop allocated"
    );
    assert!(
        max_peak > 1.0e-3,
        "expected audible output in zero-alloc loop"
    );
}

#[test]
fn detached_midi_and_param_injection_perform_zero_heap_allocations() {
    const CALLBACK_SAMPLES: usize = 1_024;
    const DETACHED_CUTOFF_HZ: f32 = 3_100.0;

    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph
        .chain(&[
            (NODE_SYNTH, "PolySynth"),
            (NODE_FILTER, "ZdfFilter"),
            (NODE_MASTER, "MasterBus"),
        ])
        .expect("chain detached graph");
    let cutoff_idx = graph
        .param_index(NODE_FILTER, "cutoff")
        .expect("ZdfFilter cutoff index");

    // Warm one block so pool/scratch buffers settle before detaching.
    let mut callback_buf = vec![0.0_f32; CALLBACK_SAMPLES];
    graph.process(&mut callback_buf);

    let (mut state, rx) = graph
        .detach_audio_thread()
        .expect("first detach must return state and receiver");
    assert!(
        graph.detach_audio_thread().is_none(),
        "second detach must return None"
    );

    let (ok_on, on_a, on_d) = measure_allocs(|| graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.9, 0));
    assert!(ok_on);
    assert_eq!((on_a, on_d), (0, 0), "detached note_on allocated");

    let (ok_on2, on2_a, on2_d) = measure_allocs(|| graph.note_on(NODE_SYNTH, MIDI_CH, 67, 0.85, 8));
    assert!(ok_on2);
    assert_eq!((on2_a, on2_d), (0, 0), "second detached note_on allocated");

    let (ok_cc, cc_a, cc_d) =
        measure_allocs(|| graph.control_change(NODE_SYNTH, MIDI_CH, MIDI_CC_MOD_WHEEL, 0.6, 12));
    assert!(ok_cc);
    assert_eq!((cc_a, cc_d), (0, 0), "detached control_change allocated");

    let (ok_pb, pb_a, pb_d) = measure_allocs(|| graph.pitch_bend(NODE_SYNTH, MIDI_CH, 0.2, 16));
    assert!(ok_pb);
    assert_eq!((pb_a, pb_d), (0, 0), "detached pitch_bend allocated");

    let (ok_param, p_a, p_d) = measure_allocs(|| {
        graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, DETACHED_CUTOFF_HZ)
    });
    assert!(ok_param);
    assert_eq!(
        (p_a, p_d),
        (0, 0),
        "detached set_node_parameter_fast allocated"
    );

    let (ok_off, off_a, off_d) = measure_allocs(|| graph.note_off(NODE_SYNTH, MIDI_CH, 60, 32));
    assert!(ok_off);
    assert_eq!((off_a, off_d), (0, 0), "detached note_off allocated");

    state.process(&mut callback_buf, None, &rx);
    let peak = callback_buf
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 1.0e-3,
        "detached InjectMidiEvent must trigger audible synth signal, got peak={peak}"
    );

    // Note 67 is still tracked as active; `all_notes_off` must also be zero-alloc.
    let (ok_all_off, all_a, all_d) = measure_allocs(|| graph.all_notes_off(NODE_SYNTH));
    assert!(ok_all_off);
    assert_eq!((all_a, all_d), (0, 0), "detached all_notes_off allocated");

    // Repeated `all_notes_off` with zero tracked notes sweeps 128 notes with zero heap allocs.
    let (ok_sweep, sw_a, sw_d) = measure_allocs(|| graph.all_notes_off(NODE_SYNTH));
    assert!(ok_sweep);
    assert_eq!(
        (sw_a, sw_d),
        (0, 0),
        "detached full-sweep all_notes_off allocated"
    );

    state.process(&mut callback_buf, None, &rx);
    assert!(rx.try_receive().is_none());
}

#[test]
fn detached_mixed_midi_and_param_saturation_never_underflows_or_locks_up() {
    const CALLBACK_SAMPLES: usize = 256;
    const CONCURRENT_ITERS: usize = 8_192;
    const BASE_CUTOFF_HZ: f32 = 800.0;
    const RECOVERY_CUTOFF_HZ: f32 = 1_650.0;

    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph
        .chain(&[
            (NODE_SYNTH, "PolySynth"),
            (NODE_FILTER, "ZdfFilter"),
            (NODE_MASTER, "MasterBus"),
        ])
        .expect("chain saturation test graph");
    let cutoff_idx = graph
        .param_index(NODE_FILTER, "cutoff")
        .expect("ZdfFilter cutoff index");

    let (mut state, rx) = graph.detach_audio_thread().expect("detach audio thread");

    // 1. Saturate all EMBEDDED_COMMAND_QUEUE_CAPACITY slots with mixed MIDI + fast param updates
    //    using zero heap allocations, then confirm clean backpressure and full recovery after drain.
    let ((), sat_allocs, sat_deallocs) = measure_allocs(|| {
        for slot in 0..EMBEDDED_COMMAND_QUEUE_CAPACITY {
            let ok = match slot % 5 {
                0 => graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.7, 0),
                1 => graph.control_change(NODE_SYNTH, MIDI_CH, MIDI_CC_MOD_WHEEL, 0.4, 0),
                2 => graph.pitch_bend(NODE_SYNTH, MIDI_CH, -0.15, 0),
                3 => graph.note_off(NODE_SYNTH, MIDI_CH, 60, 0),
                _ => graph.set_node_parameter_fast(
                    NODE_FILTER,
                    cutoff_idx,
                    BASE_CUTOFF_HZ + (slot % 64) as f32,
                ),
            };
            assert!(ok, "slot {slot} below capacity must succeed");
        }
        assert!(
            !graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, RECOVERY_CUTOFF_HZ),
            "full queue must apply backpressure to set_node_parameter_fast"
        );
        assert!(
            !graph.note_on(NODE_SYNTH, MIDI_CH, 64, 0.8, 0),
            "full queue must apply backpressure to detached note_on"
        );
    });
    assert_eq!(
        (sat_allocs, sat_deallocs),
        (0, 0),
        "mixed queue saturation and backpressure allocated"
    );

    let mut callback_buf = vec![0.0_f32; CALLBACK_SAMPLES];
    state.process(&mut callback_buf, None, &rx);
    assert!(rx.try_receive().is_none());

    assert!(
        graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, RECOVERY_CUTOFF_HZ),
        "set_node_parameter_fast must recover immediately after mixed queue drain"
    );
    assert!(
        graph.note_on(NODE_SYNTH, MIDI_CH, 64, 0.8, 0),
        "note_on must recover immediately after mixed queue drain"
    );
    state.process(&mut callback_buf, None, &rx);

    // 2. Concurrent producer/consumer hammer mixing dispatch_command, MIDI, and fast param updates
    //    to verify `queued_commands` never underflows to `usize::MAX`.
    let rx_consumer = rx.clone();
    std::thread::scope(|scope| {
        let consumer = scope.spawn(move || {
            let mut drained = 0usize;
            for _ in 0..(CONCURRENT_ITERS * 4) {
                while rx_consumer.try_receive().is_some() {
                    drained += 1;
                }
                std::thread::yield_now();
            }
            drained
        });

        for i in 0..CONCURRENT_ITERS {
            match i % 4 {
                0 => {
                    let _accepted = graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.5, 0);
                }
                1 => {
                    let _accepted = graph.note_off(NODE_SYNTH, MIDI_CH, 60, 0);
                }
                2 => {
                    let _accepted =
                        graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, BASE_CUTOFF_HZ);
                }
                _ => {
                    graph.set_tempo(124.0);
                }
            }
        }
        let _consumer_count = consumer.join().expect("consumer thread panicked");
    });

    while rx.try_receive().is_some() {}
    assert!(
        graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, RECOVERY_CUTOFF_HZ),
        "set_node_parameter_fast locked up after concurrent mixed MIDI/tempo/param traffic"
    );
    assert!(
        graph.note_on(NODE_SYNTH, MIDI_CH, 60, 0.75, 0),
        "note_on locked up after concurrent mixed MIDI/tempo/param traffic"
    );
    while rx.try_receive().is_some() {}
}

#[test]
fn process_zeroes_trailing_unaligned_samples_and_load_sample_rejects_unaligned_pcm() {
    const QUAD_CHANNELS: usize = 4;
    const NODE_SAMPLER: u32 = 10;
    const ROOT_NOTE_C4: u8 = 60;

    // 1. Stereo `process()` with odd buffer lengths (including 1-sample and multi-chunk odd).
    let mut stereo_graph = build_identical_test_graph();
    for odd_len in [1_usize, 17_usize, 1_025_usize] {
        let mut buf = vec![SENTINEL_SAMPLE; odd_len];
        stereo_graph.process(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite()));
        assert_eq!(
            buf[odd_len - 1],
            0.0,
            "trailing odd sample must be zeroed in stereo process() for len={odd_len}"
        );
    }

    // 2. Quad (4-channel) `process()` with remainder elements.
    let mut quad_graph =
        EmbeddedModularGraph::with_channels(QUAD_CHANNELS, f64::from(SAMPLE_RATE_HZ));
    quad_graph
        .chain(&[(NODE_SYNTH, "PolySynth"), (NODE_MASTER, "MasterBus")])
        .expect("chain quad graph");
    assert!(quad_graph.note_on(NODE_SYNTH, MIDI_CH, ROOT_NOTE_C4, 0.8, 0));
    for unaligned_len in [3_usize, 19_usize] {
        let aligned = (unaligned_len / QUAD_CHANNELS) * QUAD_CHANNELS;
        let mut buf = vec![SENTINEL_SAMPLE; unaligned_len];
        quad_graph.process(&mut buf);
        assert_eq!(
            &buf[aligned..],
            &vec![0.0_f32; unaligned_len - aligned][..],
            "trailing remainder samples must be zeroed for 4ch len={unaligned_len}"
        );
    }

    // 3. `load_sample_pcm` rejects interleaved buffers whose length is not a multiple of `channels`.
    let mut sampler_graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(sampler_graph.spawn_node(NODE_SAMPLER, "Sampler"), Ok(true));

    let unaligned_stereo = [0.1_f32, -0.1, 0.2];
    let stereo_err = sampler_graph
        .load_sample_pcm(
            NODE_SAMPLER,
            ROOT_NOTE_C4,
            &unaligned_stereo,
            SAMPLE_RATE_HZ,
            2,
        )
        .expect_err("3 samples with 2 channels must be rejected");
    assert!(
        stereo_err.contains("multiple of channels"),
        "unexpected error for unaligned stereo PCM: {stereo_err}"
    );

    let unaligned_quad = [0.1_f32; 6];
    let quad_err = sampler_graph
        .load_sample_pcm(
            NODE_SAMPLER,
            ROOT_NOTE_C4,
            &unaligned_quad,
            SAMPLE_RATE_HZ,
            QUAD_CHANNELS,
        )
        .expect_err("6 samples with 4 channels must be rejected");
    assert!(
        quad_err.contains("multiple of channels"),
        "unexpected error for unaligned quad PCM: {quad_err}"
    );

    let aligned_stereo = [0.25_f32, -0.25, 0.5, -0.5];
    assert_eq!(
        sampler_graph.load_sample_pcm(
            NODE_SAMPLER,
            ROOT_NOTE_C4,
            &aligned_stereo,
            SAMPLE_RATE_HZ,
            2
        ),
        Ok(true)
    );
}
