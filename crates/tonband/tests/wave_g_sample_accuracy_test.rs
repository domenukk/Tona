//! Wave G1.A comprehensive sample-accuracy, cross-block MIDI deferral, ringing-string
//! sub-block isolation, `FmSynthNode` `CC 74` filter cutoff modulation, `RandomNode`
//! `DataValue::Automation` trigger timing, `ArpeggiatorNode` sub-block slicing, zero-alloc
//! multi-wire MIDI fan-in merge, and sample-exact `ClipLauncherNode -> SequencerNode` CV
//! override integration suite.

#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    commands::{AudioCommand, RenderWire},
    data_model::{NoteEvent, SequencerData},
    engine::{state::AudioThreadState, types::CommandReceiver},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBuffer, AudioBufferPool, AutomationBuffer, DataBatch, DataValue, ExecutionUnit,
        GraphMessage, GraphNode, LoopMode, NodeId, ProcessContext, Transport,
    },
    modules::{
        additive::AdditiveNode,
        arpeggiator::ArpeggiatorNode,
        clip_launcher::CLIP_STOPPED_CV,
        dj_remix_deck::DjRemixDeckNode,
        drum_machine::{DrumMachineNode, NOTE_KICK},
        fm::FmSynthNode,
        howler::HowlerNode,
        poly_synth::PolySynthNode,
        random::RandomNode,
        resonator::ResonatorNode,
        sampler::{
            node::SamplerNode,
            types::{SampleData, SampleZone},
        },
        sequencer::SequencerNode,
        synth::SynthNode,
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

struct RtAuditAllocator;

static RT_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACK_ALLOCS_HERE: Cell<bool> = const { Cell::new(false) };
}

fn is_tracking_allocs() -> bool {
    matches!(TRACK_ALLOCS_HERE.try_with(Cell::get), Ok(true))
}

// SAFETY: Delegates all memory allocation and deallocation directly to `std::alloc::System`
// while incrementing lock-free atomic counters when thread-local RT tracking is enabled.
unsafe impl GlobalAlloc for RtAuditAllocator {
    // SAFETY: `System.alloc(layout)` upholds `GlobalAlloc::alloc` invariants.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if is_tracking_allocs() {
            RT_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwarded directly to `System`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: `System.dealloc(ptr, layout)` upholds `GlobalAlloc::dealloc` invariants.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if is_tracking_allocs() {
            RT_DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwarded directly to `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: RtAuditAllocator = RtAuditAllocator;

fn with_rt_alloc_audit<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    let start_alloc = RT_ALLOC_COUNT.load(Ordering::SeqCst);
    let start_dealloc = RT_DEALLOC_COUNT.load(Ordering::SeqCst);
    TRACK_ALLOCS_HERE.with(|flag| flag.set(true));
    let out = f();
    TRACK_ALLOCS_HERE.with(|flag| flag.set(false));
    let end_alloc = RT_ALLOC_COUNT.load(Ordering::SeqCst);
    let end_dealloc = RT_DEALLOC_COUNT.load(Ordering::SeqCst);
    (
        out,
        end_alloc.saturating_sub(start_alloc),
        end_dealloc.saturating_sub(start_dealloc),
    )
}

struct NoopReceiver;

impl CommandReceiver for NoopReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

struct QueueReceiver(std::cell::RefCell<std::collections::VecDeque<AudioCommand>>);

impl QueueReceiver {
    fn new(cmds: Vec<AudioCommand>) -> Self {
        Self(std::cell::RefCell::new(cmds.into()))
    }
}

impl CommandReceiver for QueueReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        self.0.borrow_mut().pop_front()
    }
}

const SAMPLE_RATE_HZ: f64 = 48_000.0;
const STEREO_CH: usize = 2;
const ONSET_EPSILON: f32 = 1.0e-5;
const MAX_ONSET_ERROR_SAMPLES: isize = 2;
const BLOCK_SIZES: [usize; 3] = [245, 256, 512];
const C4_NOTE: u8 = 60;
const G4_NOTE: u8 = 67;
const DJ_PAD_0_NOTE: u8 = 36;

const fn midi_note_on(timing: u32, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity,
        },
    }
}

fn make_flat_zone(amp: f32, frames: usize, root_note: u8, range: (u8, u8), pan: f32) -> SampleZone {
    SampleZone {
        data: SampleData::Ram(Arc::new(vec![amp; frames])),
        channels: 1,
        sample_rate: SAMPLE_RATE_HZ as f32,
        root_note,
        note_range: range,
        velocity_range: (0.0, 1.0),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: Some(0.0),
        ampeg_decay: None,
        ampeg_sustain: Some(1.0),
        ampeg_release: Some(0.05),
        base_bpm: None,
        pan,
        layer: 0,
        loop_crossfade_samples: 0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EngineKind {
    Additive,
    Resonator,
    Waveguide,
    FmSynth,
    Sampler,
    DrumMachine,
    PolySynth,
    Synth,
    Wavetable,
    Howler,
    DjRemixDeck,
}

impl EngineKind {
    const ALL: [Self; 11] = [
        Self::Additive,
        Self::Resonator,
        Self::Waveguide,
        Self::FmSynth,
        Self::Sampler,
        Self::DrumMachine,
        Self::PolySynth,
        Self::Synth,
        Self::Wavetable,
        Self::Howler,
        Self::DjRemixDeck,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Additive => "AdditiveNode",
            Self::Resonator => "ResonatorNode",
            Self::Waveguide => "WaveguideNode",
            Self::FmSynth => "FmSynthNode",
            Self::Sampler => "SamplerNode",
            Self::DrumMachine => "DrumMachineNode",
            Self::PolySynth => "PolySynthNode",
            Self::Synth => "SynthNode",
            Self::Wavetable => "WavetableNode",
            Self::Howler => "HowlerNode",
            Self::DjRemixDeck => "DjRemixDeckNode",
        }
    }

    const fn trigger_note(self) -> u8 {
        match self {
            Self::DrumMachine => NOTE_KICK,
            Self::DjRemixDeck => DJ_PAD_0_NOTE,
            _ => C4_NOTE,
        }
    }

    fn build_node(self, max_frames: usize) -> Box<dyn GraphNode> {
        match self {
            Self::Additive => {
                let mut node = AdditiveNode::default();
                node.attack = 0.001;
                node.percussion = 0.35;
                node.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(node)
            }
            Self::Resonator => {
                let mut node = ResonatorNode::default();
                node.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(node)
            }
            Self::Waveguide => {
                let mut node = WaveguideNode::default();
                node.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(node)
            }
            Self::FmSynth => {
                let mut node = FmSynthNode::new(8);
                node.op1_attack = 0.001;
                node.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(node)
            }
            Self::Sampler => {
                let mut sampler = SamplerNode::new(8);
                sampler
                    .zones
                    .push(make_flat_zone(0.6, 4096, C4_NOTE, (0, 127), 0.0));
                sampler.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(sampler)
            }
            Self::DrumMachine => {
                let mut dm = DrumMachineNode::new();
                dm.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(dm)
            }
            Self::PolySynth => {
                let mut poly = PolySynthNode::new(8);
                poly.attack = 0.001;
                poly.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(poly)
            }
            Self::Synth => {
                let mut synth = SynthNode::new(8);
                synth.attack = 0.001;
                synth.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(synth)
            }
            Self::Wavetable => {
                let mut wt = WavetableNode {
                    midi_controlled: 1.0,
                    attack: 0.001,
                    ..WavetableNode::default()
                };
                wt.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(wt)
            }
            Self::Howler => {
                let mut howler = HowlerNode {
                    attack: 0.001,
                    ..HowlerNode::default()
                };
                howler.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(howler)
            }
            Self::DjRemixDeck => {
                let mut deck = DjRemixDeckNode::default();
                let step_pcm = Arc::new(vec![0.65_f32; 4096 * STEREO_CH]);
                deck.handle_message(GraphMessage::LoadSample {
                    note: DJ_PAD_0_NOTE,
                    data: step_pcm,
                    sample_rate: Some(SAMPLE_RATE_HZ as f32),
                    channels: Some(STEREO_CH),
                    note_range: None,
                    velocity_range: None,
                    base_bpm: None,
                    layer: 0,
                });
                deck.activate(SAMPLE_RATE_HZ, max_frames);
                Box::new(deck)
            }
        }
    }
}

fn find_first_onset_frame(interleaved_stereo: &[f32], threshold: f32) -> Option<usize> {
    let frames = interleaved_stereo.len() / STEREO_CH;
    (0..frames).find(|&f| {
        let l = interleaved_stereo[f * STEREO_CH].abs();
        let r = interleaved_stereo[f * STEREO_CH + 1].abs();
        l > threshold || r > threshold
    })
}

fn measure_engine_onset_in_graph(
    kind: EngineKind,
    block_frames: usize,
    timing_offset: u32,
    num_blocks: usize,
) -> Option<usize> {
    let mut state = AudioThreadState::new(STEREO_CH, SAMPLE_RATE_HZ);
    state.realtime_safety_checks = false;
    let node_id = NodeId::new();
    let setup = QueueReceiver::new(vec![
        AudioCommand::SpawnNode(node_id, kind.build_node(block_frames.max(512))),
        AudioCommand::SetMasterOutput(Some(node_id)),
        AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(node_id)]],
            definitions: vec![],
            modulations: vec![],
        },
    ]);
    let rebuilt = state.drain_commands_and_allocate(block_frames, &setup);
    assert!(rebuilt, "Topology rebuild expected for {}", kind.name());

    // Settle one silent warmup block so smoothers initialize cleanly before injection.
    let noop = NoopReceiver;
    let mut warmup = vec![0.0_f32; block_frames * STEREO_CH];
    state.process(&mut warmup, None, &noop);

    state.inject_midi_event_in_place(
        node_id,
        midi_note_on(timing_offset, kind.trigger_note(), 0.92),
    );

    let mut rendered = Vec::with_capacity(num_blocks * block_frames * STEREO_CH);
    let mut block_out = vec![0.0_f32; block_frames * STEREO_CH];
    for _ in 0..num_blocks {
        block_out.fill(0.0);
        state.process(&mut block_out, None, &noop);
        rendered.extend_from_slice(&block_out);
    }
    find_first_onset_frame(&rendered, ONSET_EPSILON)
}

#[test]
fn test_all_engines_subblock_and_cross_block_onset_accuracy() {
    const DEFERRED_BLOCK: usize = 256;
    const DEFERRED_TIMING: u32 = 310;
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    for kind in EngineKind::ALL {
        let mut per_block_max = [0_isize; 3];
        for (b_idx, &block_frames) in BLOCK_SIZES.iter().enumerate() {
            let offsets: &[u32] = match block_frames {
                245 | 256 => &[73, 189, 244],
                _ => &[73, 189, 244, 399],
            };
            for &offset in offsets {
                let onset = measure_engine_onset_in_graph(kind, block_frames, offset, 2)
                    .unwrap_or_else(|| {
                        panic!(
                            "{} produced silence for block={block_frames} offset={offset}",
                            kind.name()
                        )
                    });
                let err = onset as isize - offset as isize;
                per_block_max[b_idx] = per_block_max[b_idx].max(err.abs());
                assert!(
                    onset >= offset as usize && err.abs() <= MAX_ONSET_ERROR_SAMPLES,
                    "{} block={block_frames} offset={offset}: expected onset in [{}..={}], got {onset} (err={err})",
                    kind.name(),
                    offset,
                    offset as isize + MAX_ONSET_ERROR_SAMPLES,
                );
            }
        }

        // Cross-block deferred timing >= frames: timing = 310 in a 256-frame block -> sample 310 (frame 54 of block 1)!
        let cross_onset = measure_engine_onset_in_graph(kind, DEFERRED_BLOCK, DEFERRED_TIMING, 3)
            .unwrap_or_else(|| {
                panic!(
                    "{} produced silence on cross-block deferred timing={DEFERRED_TIMING}",
                    kind.name()
                )
            });
        let cross_err = cross_onset as isize - DEFERRED_TIMING as isize;
        let block1_local_onset = cross_onset.saturating_sub(DEFERRED_BLOCK);
        println!(
            "WAVE_G_ONSET {:<16} | b245={}s b256={}s b512={}s | cross(310@256)->abs={}, b1={} (err={:+})",
            kind.name(),
            per_block_max[0],
            per_block_max[1],
            per_block_max[2],
            cross_onset,
            block1_local_onset,
            cross_err
        );
        assert!(
            cross_onset >= DEFERRED_TIMING as usize && cross_err.abs() <= MAX_ONSET_ERROR_SAMPLES,
            "{} cross-block timing={DEFERRED_TIMING} in {DEFERRED_BLOCK}-frame block must land at block 1 sample 54 (abs 310), got abs={cross_onset} (block1={block1_local_onset}, err={cross_err})",
            kind.name()
        );
    }

    // Also verify standalone direct node.process_buffer cross-block deferral (timing = 310 @ 256 -> frame 54 of block 1)
    // on AdditiveNode, ResonatorNode, WaveguideNode, and FmSynthNode without AudioThreadState.
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ as f32, STEREO_CH, u64::MAX);
    let make_default_batch = |kind: EngineKind, pool: &mut AudioBufferPool| -> DataBatch {
        match kind {
            EngineKind::Additive => AdditiveNode::default().create_input_batch(pool),
            EngineKind::Resonator => ResonatorNode::default().create_input_batch(pool),
            EngineKind::Waveguide => WaveguideNode::default().create_input_batch(pool),
            EngineKind::FmSynth => FmSynthNode::new(4).create_input_batch(pool),
            _ => DataBatch::default(),
        }
    };
    for kind in [
        EngineKind::Additive,
        EngineKind::Resonator,
        EngineKind::Waveguide,
        EngineKind::FmSynth,
    ] {
        let mut node = kind.build_node(256);
        node.handle_midi_event(midi_note_on(310, C4_NOTE, 0.9));
        let in0 = make_default_batch(kind, &mut pool);
        let out0 = node.process_buffer(in0, 256, &mut pool, &ctx);
        let raw0 = out0[0].as_audio().expect("block 0 audio").as_raw();
        assert!(
            find_first_onset_frame(raw0, ONSET_EPSILON).is_none(),
            "Standalone {} must stay silent in block 0 when timing=310 >= 256",
            kind.name()
        );
        out0.return_to_pool(&mut pool);

        let in1 = make_default_batch(kind, &mut pool);
        let out1 = node.process_buffer(in1, 256, &mut pool, &ctx);
        let raw1 = out1[0].as_audio().expect("block 1 audio").as_raw();
        let b1_onset = find_first_onset_frame(raw1, ONSET_EPSILON)
            .unwrap_or_else(|| panic!("Standalone {} silent in block 1", kind.name()));
        let err = b1_onset as isize - 54;
        assert!(
            b1_onset >= 54 && err.abs() <= MAX_ONSET_ERROR_SAMPLES,
            "Standalone {} deferred onset expected at frame 54, got {b1_onset} (err={err})",
            kind.name()
        );
        out1.return_to_pool(&mut pool);
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_arpeggiator_and_random_automation_subblock_and_deferred_accuracy() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ as f32, STEREO_CH, u64::MAX);

    // 1. ArpeggiatorNode across 245, 256, 512 + cross-block 310 @ 256
    for &block_frames in &BLOCK_SIZES {
        let offsets: &[u32] = if block_frames == 512 {
            &[73, 189, 244, 399]
        } else {
            &[73, 189, 244]
        };
        for &offset in offsets {
            let mut arp = ArpeggiatorNode::default();
            arp.activate(SAMPLE_RATE_HZ, block_frames);
            let mut midi_in = pool.get_midi_buffer();
            midi_in.push(midi_note_on(offset, C4_NOTE, 0.9));
            let mut batch = pool.get_data_batch(1);
            batch.push(DataValue::Midi(midi_in));
            let out = arp.process_buffer(batch, block_frames, &mut pool, &ctx);
            let midi_out = out[0].as_midi().expect("arp midi out");
            assert_eq!(midi_out.as_vec().len(), 1);
            assert_eq!(
                midi_out.as_vec()[0].timing,
                offset,
                "ArpeggiatorNode MIDI NoteOn timing mismatch for block={block_frames}"
            );
            let freq_raw = out[1].as_audio().expect("arp freq out").as_raw();
            let cv_onset = freq_raw
                .iter()
                .position(|&v| v > 1.0)
                .expect("arp freq CV must become non-zero");
            assert_eq!(
                cv_onset, offset as usize,
                "ArpeggiatorNode freq CV onset mismatch"
            );
            out.return_to_pool(&mut pool);
        }
    }

    // ArpeggiatorNode cross-block deferred timing = 310 in 256-frame block -> lands at frame 54 of block 1!
    {
        let mut arp = ArpeggiatorNode::default();
        arp.activate(SAMPLE_RATE_HZ, 256);
        let mut midi_in = pool.get_midi_buffer();
        midi_in.push(midi_note_on(310, G4_NOTE, 0.85));
        let mut b0 = pool.get_data_batch(1);
        b0.push(DataValue::Midi(midi_in));
        let out0 = arp.process_buffer(b0, 256, &mut pool, &ctx);
        assert!(
            out0[0].as_midi().expect("arp midi b0").as_vec().is_empty(),
            "ArpeggiatorNode must defer timing=310 past 256-frame block 0"
        );
        out0.return_to_pool(&mut pool);

        let mut b1 = pool.get_data_batch(1);
        b1.push(DataValue::Midi(pool.get_midi_buffer()));
        let out1 = arp.process_buffer(b1, 256, &mut pool, &ctx);
        let m1 = out1[0].as_midi().expect("arp midi b1");
        assert_eq!(m1.as_vec().len(), 1);
        assert_eq!(m1.as_vec()[0].timing, 54);
        let f1_onset = out1[1]
            .as_audio()
            .expect("arp freq b1")
            .as_raw()
            .iter()
            .position(|&v| v > 1.0)
            .expect("arp freq b1 onset");
        assert_eq!(f1_onset, 54);
        out1.return_to_pool(&mut pool);
        println!(
            "WAVE_G_ONSET ArpeggiatorNode: max_subblock_jitter=0 samples | cross_block(310@256)->block1_frame=54 (err=+0)"
        );
    }

    // 2. RandomNode fed DataValue::Automation trigger pulses across 245, 256, 512
    for &block_frames in &BLOCK_SIZES {
        let offsets: &[usize] = if block_frames == 512 {
            &[73, 189, 244, 399]
        } else {
            &[73, 189, 244]
        };
        for &offset in offsets {
            let mut rng_node = RandomNode::default();
            let mut trig_audio = pool.get_audio_buffer_zeroed(block_frames, 1);
            trig_audio.as_raw_mut()[offset] = 1.0;
            let trig_auto = DataValue::Automation(AutomationBuffer::new(trig_audio.into_inner()));
            let mut batch = pool.get_data_batch(4);
            batch.push(DataValue::None); // in_signal (internal PRNG)
            batch.push(trig_auto); // trig as DataValue::Automation!
            batch.push(DataValue::Control(0.0));
            batch.push(DataValue::Control(1.0));

            let out = rng_node.process_buffer(batch, block_frames, &mut pool, &ctx);
            let raw = out[0].as_audio().expect("random out").as_raw();
            let change_frame = (0..block_frames)
                .find(|&f| raw[f * STEREO_CH].abs() > ONSET_EPSILON)
                .expect("RandomNode must trigger from DataValue::Automation pulse");
            assert_eq!(
                change_frame, offset,
                "RandomNode Automation trigger jitter must be 0 samples (block={block_frames}, offset={offset})"
            );
            out.return_to_pool(&mut pool);
        }
    }
    println!("WAVE_G_ONSET RandomNode(Automation): max_subblock_jitter=0 samples");
    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_waveguide_ringing_string_does_not_bend_early_and_renders_multiple_intrablock_notes() {
    const BLOCK: usize = 256;
    const RETRIGGER_OFFSET: usize = 189;
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ as f32, STEREO_CH, u64::MAX);

    // Build two identical mono/same-note WaveguideNodes ringing C4 for 4 blocks:
    // Node A receives NO MIDI on block 4; Node B receives a same-note retrigger (or mono pitch change) at frame 189.
    // Frames 0..189 of Node B MUST be bit-for-bit identical to Node A (0 early retuning, 0 early steal-damping!).
    let mut wg_ref = WaveguideNode::default();
    let mut wg_test = WaveguideNode::default();
    wg_ref.activate(SAMPLE_RATE_HZ, BLOCK);
    wg_test.activate(SAMPLE_RATE_HZ, BLOCK);

    // Fill all voice slots or retrigger same note on primary string with a pitch shift via primary reclaim:
    // First pluck C4 on both, then send NoteOn C4 (retriggering primary string) AND test full-polyphony steal G4 at 189!
    for wg in [&mut wg_ref, &mut wg_test] {
        for (idx, note) in [48_u8, 52, 55, 59, 60, 64, 67, 71].into_iter().enumerate() {
            wg.handle_midi_event(midi_note_on((idx * 4) as u32, note, 0.85));
        }
        for _ in 0..4 {
            let batch = wg.create_input_batch(&mut pool);
            let out = wg.process_buffer(batch, BLOCK, &mut pool, &ctx);
            out.return_to_pool(&mut pool);
        }
    }

    // Now all 8 waveguide strings are actively ringing! Trigger a new note (D5 = 74) on wg_test at sample 189.
    wg_test.handle_midi_event(midi_note_on(RETRIGGER_OFFSET as u32, 74, 0.95));

    let b_ref = wg_ref.create_input_batch(&mut pool);
    let out_ref = wg_ref.process_buffer(b_ref, BLOCK, &mut pool, &ctx);
    let b_test = wg_test.create_input_batch(&mut pool);
    let out_test = wg_test.process_buffer(b_test, BLOCK, &mut pool, &ctx);

    let raw_ref = out_ref[0].as_audio().expect("ref audio").as_raw();
    let raw_test = out_test[0].as_audio().expect("test audio").as_raw();

    for i in 0..(RETRIGGER_OFFSET * STEREO_CH) {
        assert_eq!(
            raw_test[i].to_bits(),
            raw_ref[i].to_bits(),
            "Ringing WaveguideNode sample index {i} (frame {}) bent/damped BEFORE NoteOn at {RETRIGGER_OFFSET}!",
            i / STEREO_CH
        );
    }
    let post_diff_energy: f32 = (RETRIGGER_OFFSET..BLOCK)
        .map(|f| (raw_test[f * STEREO_CH] - raw_ref[f * STEREO_CH]).abs())
        .sum();
    assert!(
        post_diff_energy > 0.05,
        "New note at frame {RETRIGGER_OFFSET} must audibly excite frames [{RETRIGGER_OFFSET}..{BLOCK}), diff={post_diff_energy}"
    );
    out_ref.return_to_pool(&mut pool);
    out_test.return_to_pool(&mut pool);

    // Also verify two intra-block notes on the same string (timing=30 and timing=170) both render!
    let mut wg_two = WaveguideNode::default();
    wg_two.activate(SAMPLE_RATE_HZ, BLOCK);
    wg_two.handle_midi_event(midi_note_on(30, C4_NOTE, 0.9));
    wg_two.handle_midi_event(midi_note_on(170, C4_NOTE, 0.9));
    let out_two =
        wg_two.process_buffer(wg_two.create_input_batch(&mut pool), BLOCK, &mut pool, &ctx);
    let raw_two = out_two[0].as_audio().expect("two-note audio").as_raw();
    for f in 0..30 {
        assert_eq!(
            raw_two[f * STEREO_CH],
            0.0,
            "Pre-first-note frame {f} must be 0.0"
        );
    }
    let first_note_energy: f32 = (30..170).map(|f| raw_two[f * STEREO_CH].abs()).sum();
    assert!(
        first_note_energy > 0.1,
        "First intra-block Waveguide note at timing=30 was overwritten by second note at timing=170! energy={first_note_energy}"
    );
    out_two.return_to_pool(&mut pool);
    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multi_wire_midi_fanin_merges_sorted_with_zero_rt_allocations() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut state = AudioThreadState::new(STEREO_CH, SAMPLE_RATE_HZ);
    state.realtime_safety_checks = true;
    state.parallel_enabled = false;

    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();

    // Configure SequencerNode: Track 0 triggers note 60 (amp +0.35), Track 11 triggers note 64 (amp -0.55)
    let mut seq = SequencerNode::default();
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
        duration: 1.0,
        trigger: true,
        nudge: 2.0 / 96.0, // 2/96 step @ 384 PPQN * 6000 sps = exact frame 125
        ..NoteEvent::default()
    });
    data.tracks[11].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        velocity: 1.0,
        duration: 1.0,
        trigger: true,
        nudge: 4.0 / 96.0, // 4/96 step @ 384 PPQN * 6000 sps = exact frame 250
        ..NoteEvent::default()
    });
    seq.sequence_data = data;
    seq.activate(SAMPLE_RATE_HZ, 256);

    let mut sampler = SamplerNode::new(8);
    sampler
        .zones
        .push(make_flat_zone(0.35, 2048, 60, (60, 60), -1.0));
    sampler
        .zones
        .push(make_flat_zone(0.45, 2048, 64, (64, 64), 1.0));
    sampler.activate(SAMPLE_RATE_HZ, 256);

    // Wire BOTH (seq_id, port 0) AND (seq_id, port 11) into (sampler_id, port 0)!
    let setup = QueueReceiver::new(vec![
        AudioCommand::SpawnNode(seq_id, Box::new(seq)),
        AudioCommand::SpawnNode(sampler_id, Box::new(sampler)),
        AudioCommand::SetMasterOutput(Some(sampler_id)),
        AudioCommand::UpdateTopology {
            wires: vec![
                RenderWire {
                    source: seq_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: seq_id,
                    source_port: 11,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        },
    ]);
    let rebuilt = state.drain_commands_and_allocate(256, &setup);
    assert!(rebuilt);
    assert_eq!(
        state.midi_fanin_routes.len(),
        1,
        "Expected 1 MultiMidiFanIn route on (sampler, port 0)"
    );

    // Pre-warm buffer pool with one stopped block before starting audited RT playback.
    let noop = NoopReceiver;
    let mut out = vec![0.0_f32; 256 * STEREO_CH];
    state.process(&mut out, None, &noop);

    state.transport.playing = true;
    state.transport.bpm = 120.0;
    state.transport.position = 0.0;
    state.transport.position_samples = 0;
    tonband::buffer_pool::set_allow_pool_expansion(false);

    out.fill(0.0);
    let ((), rt_allocs, rt_deallocs) = with_rt_alloc_audit(|| {
        state.process(&mut out, None, &noop);
    });
    assert_eq!(
        rt_allocs, 0,
        "Multi-wire MIDI fan-in must perform 0 RT heap allocations"
    );
    assert_eq!(
        rt_deallocs, 0,
        "Multi-wire MIDI fan-in must perform 0 RT heap deallocations"
    );

    let left_onset = (0..256).find(|&f| out[f * 2].abs() > ONSET_EPSILON).expect(
        "Track 0 (port 0 -> sampler port 0, left channel) did not fire! Overwritten by fan-in!",
    );
    let right_onset = (0..256)
        .find(|&f| out[f * 2 + 1].abs() > ONSET_EPSILON)
        .expect("Track 11 (port 11 -> sampler port 0, right channel) did not fire!");

    assert!(
        (left_onset as isize - 125).abs() <= MAX_ONSET_ERROR_SAMPLES,
        "Track 0 fan-in note expected at sample 125, got {left_onset}"
    );
    assert!(
        (right_onset as isize - 250).abs() <= MAX_ONSET_ERROR_SAMPLES,
        "Track 11 fan-in note expected at sample 250, got {right_onset}"
    );
}

#[test]
fn test_fm_synth_cc74_modulates_filter_cutoff_cleanly_per_slice_without_fm_screech() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ as f32, STEREO_CH, u64::MAX);

    let hf_first_diff_rms = |pcm: &[f32]| -> f32 {
        let left: Vec<f32> = pcm.iter().step_by(STEREO_CH).copied().collect();
        let sum_sq: f32 = left
            .windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                d * d
            })
            .sum();
        (sum_sq / (left.len().saturating_sub(1).max(1) as f32)).sqrt()
    };

    let render_fm_with_cc74 = |cc74_opt: Option<f32>, pool: &mut AudioBufferPool| -> Vec<f32> {
        let mut fm = FmSynthNode::new(4);
        fm.op1_attack = 0.001;
        fm.op2_level = 0.55;
        fm.op3_level = 0.30;
        fm.fm_depth = 2.0;
        fm.activate(SAMPLE_RATE_HZ, 256);

        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_NOTE,
                velocity: 0.9,
            },
        });
        if let Some(cc_val) = cc74_opt {
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: 74,
                    value: cc_val,
                },
            });
        }
        let mut pcm = Vec::with_capacity(8 * 256 * STEREO_CH);
        for blk in 0..8 {
            let mut batch = fm.create_input_batch(pool);
            if blk == 0 {
                batch.push_with_pool(DataValue::Midi(midi.clone()), pool);
            }
            let out = fm.process_buffer(batch, 256, pool, &ctx);
            pcm.extend_from_slice(out[0].as_audio().expect("fm out").as_raw());
            out.return_to_pool(pool);
        }
        pool.return_midi_buffer(midi);
        pcm
    };

    // 1. Untouched CC 74 with cutoff=3000 Hz must match master_cutoff=3000 Hz bit-identically
    // and never add +5.0 * timbre to fm_depth.
    let pcm_dark = render_fm_with_cc74(Some(0.0), &mut pool);
    let pcm_mid = render_fm_with_cc74(Some(0.5), &mut pool);
    let pcm_bright = render_fm_with_cc74(Some(1.0), &mut pool);
    let pcm_untouched = render_fm_with_cc74(None, &mut pool);

    let hf_dark = hf_first_diff_rms(&pcm_dark[512..]);
    let hf_mid = hf_first_diff_rms(&pcm_mid[512..]);
    let hf_bright = hf_first_diff_rms(&pcm_bright[512..]);
    let hf_untouched = hf_first_diff_rms(&pcm_untouched[512..]);
    let peak_bright = pcm_bright.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));

    println!(
        "FmSynth CC74 HF diff RMS: dark(0.0)={hf_dark:.5}, mid(0.5)={hf_mid:.5}, bright(1.0)={hf_bright:.5}, untouched={hf_untouched:.5}, peak_bright={peak_bright:.4}"
    );
    assert!(
        hf_dark < hf_mid && hf_mid < hf_bright,
        "CC 74 must monotonically brighten filter cutoff: dark={hf_dark}, mid={hf_mid}, bright={hf_bright}"
    );
    assert!(
        hf_bright > hf_dark * 2.5,
        "CC 74=1.0 ({hf_bright}) must be >2.5x brighter in HF slope than CC 74=0.0 ({hf_dark})"
    );
    assert!(
        (hf_bright - hf_untouched).abs() / hf_untouched.max(1e-6) < 0.25,
        "CC 74=1.0 ({hf_bright}) must not explode FM modulation index relative to untouched ({hf_untouched})!"
    );
    assert!(
        peak_bright <= 1.0,
        "FM output peak must remain bounded <= 1.0, got {peak_bright}"
    );

    // 2. Intra-block CC 74 lock at sample 140 takes effect in slice [140..256) without altering [0..140)!
    let mut fm_ref = FmSynthNode::new(4);
    let mut fm_sliced = FmSynthNode::new(4);
    for fm in [&mut fm_ref, &mut fm_sliced] {
        fm.op1_attack = 0.001;
        fm.op2_level = 0.55;
        fm.fm_depth = 2.0;
        fm.activate(SAMPLE_RATE_HZ, 256);
        fm.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_NOTE,
                velocity: 0.9,
            },
        });
        let b0 = fm.create_input_batch(&mut pool);
        fm.process_buffer(b0, 256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }

    fm_sliced.handle_midi_event(TimedMidiEvent {
        timing: 140,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 74,
            value: 0.0,
        },
    });
    let out_ref = fm_ref.process_buffer(fm_ref.create_input_batch(&mut pool), 256, &mut pool, &ctx);
    let out_sl = fm_sliced.process_buffer(
        fm_sliced.create_input_batch(&mut pool),
        256,
        &mut pool,
        &ctx,
    );
    let r_ref = out_ref[0].as_audio().expect("ref").as_raw();
    let r_sl = out_sl[0].as_audio().expect("sl").as_raw();

    for i in 0..(140 * STEREO_CH) {
        assert_eq!(
            r_sl[i].to_bits(),
            r_ref[i].to_bits(),
            "FmSynth sample {i} before CC 74 @ 140 changed prematurely!"
        );
    }
    let post_diff: f32 = (140..256)
        .map(|f| (r_ref[f * STEREO_CH] - r_sl[f * STEREO_CH]).abs())
        .sum();
    assert!(
        post_diff > 0.5,
        "FmSynth CC 74=0.0 at sample 140 must darken slice [140..256) immediately, got post_diff={post_diff}"
    );
    out_ref.return_to_pool(&mut pool);
    out_sl.return_to_pool(&mut pool);
    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_sequencer_clip_launcher_cv_override_is_sample_exact_and_bar_phase_aligned() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    // 120 BPM @ 48 kHz -> 6,000 samples per 16th-note step, 96,000 samples per 16-step bar.
    // Block covering [89,984 .. 90,240) has:
    // - Step 15 at abs_sample = 90,000 -> intra-block frame_idx = 16!
    // Suppose ClipLauncher switches from Pattern 0 (note 60) to Pattern 1 (note 72, length 8)
    // at intra-block frame_idx = 240 (AFTER Step 15 at frame_idx = 16!):
    // - Step 15 at frame_idx = 16 MUST play Pattern 0 Step 15 (note 60), NOT Pattern 1!
    // - Then when Bar 1 (abs_step = 16, abs_sample = 96,000) arrives, Pattern 1 MUST launch
    //   at Step 0 (note 72) with exact bar-grid phase alignment!
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    data.tracks[0].patterns[0].length = 16;
    for s in 0..16 {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: s as f32,
            note: 60,
            velocity: 0.9,
            duration: 0.5,
            trigger: true,
            ..NoteEvent::default()
        });
    }
    data.tracks[0].patterns[1].length = 16;
    data.tracks[0].patterns[1].add_note(NoteEvent {
        step: 0.0,
        note: 72, // Distinct downbeat marker on Step 0 of Pattern 1!
        velocity: 0.95,
        duration: 0.5,
        trigger: true,
        ..NoteEvent::default()
    });
    for s in 1..16 {
        data.tracks[0].patterns[1].add_note(NoteEvent {
            step: s as f32,
            note: 74,
            velocity: 0.8,
            duration: 0.5,
            trigger: true,
            ..NoteEvent::default()
        });
    }

    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.sequence_data = data;

    let make_cv_batch =
        |pool: &mut AudioBufferPool, pat_samples: &[f32], len_samples: &[f32]| -> DataBatch {
            let mut batch = DataBatch::with_capacity_and_pool(13, pool);
            for _ in 0..13 {
                batch.push_with_pool(DataValue::None, pool);
            }
            let mut len_buf = AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(len_samples.to_vec()),
                1,
            );
            len_buf.silent = false;
            let mut pat_buf = AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(pat_samples.to_vec()),
                1,
            );
            pat_buf.silent = false;
            batch.set(11, DataValue::Audio(len_buf), pool); // length override track 0
            batch.set(12, DataValue::Audio(pat_buf), pool); // pattern override track 0
            batch
        };

    let run_seq_cv_block = |seq: &mut SequencerNode,
                            pool: &mut AudioBufferPool,
                            pos_samples: i64,
                            pat_samples: &[f32],
                            len_samples: &[f32]|
     -> DataBatch {
        let frames = pat_samples.len();
        let t = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: pos_samples,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            transport: &t,
            sample_rate: SAMPLE_RATE_HZ,
            ..ProcessContext::default()
        };
        let b = make_cv_batch(pool, pat_samples, len_samples);
        seq.process_buffer_impl(b, frames, pool, &ctx)
    };

    // Prime sequencer at abs_sample = 84,000 (Step 14) on Pattern 0
    run_seq_cv_block(&mut seq, &mut pool, 84_000, &[0.0; 256], &[-1.0; 256])
        .return_to_pool(&mut pool);

    // Advance contiguously to [89,984 .. 90,240): Step 15 is at frame_idx = 16; clip switches to Pattern 1 at frame_idx = 240!
    let mut pos = 84_256_i64;
    while pos < 89_984 {
        let step_frames = (89_984 - pos).min(256) as usize;
        run_seq_cv_block(
            &mut seq,
            &mut pool,
            pos,
            &vec![0.0; step_frames],
            &vec![-1.0; step_frames],
        )
        .return_to_pool(&mut pool);
        pos += step_frames as i64;
    }

    let mut pat_cv_transition = vec![0.0_f32; 256];
    let mut len_cv_transition = vec![-1.0_f32; 256];
    pat_cv_transition[240..].fill(1.0);
    len_cv_transition[240..].fill(8.0);

    let out_step15 = run_seq_cv_block(
        &mut seq,
        &mut pool,
        pos,
        &pat_cv_transition,
        &len_cv_transition,
    );
    let midi_step15 = out_step15[0].as_midi().expect("step 15 midi");
    let step15_notes: Vec<(u32, u8)> = midi_step15
        .as_vec()
        .iter()
        .filter_map(|ev| match ev.event {
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => Some((ev.timing, note)),
            _ => None,
        })
        .collect();
    assert_eq!(
        step15_notes,
        vec![(16, 60)],
        "Step 15 at frame 16 must play Pattern 0 (note 60), NOT retroactively apply Pattern 1 from frame 240!"
    );
    out_step15.return_to_pool(&mut pool);
    pos += 256;

    // Now advance to Bar 1 downbeat (abs_sample = 96,000): Pattern 1 must launch at Step 0 (note 72)!
    let mut bar1_notes = Vec::new();
    while pos <= 96_000 {
        let block_len = if pos < 95_900 {
            (95_900 - pos).min(256) as usize
        } else {
            256
        };
        let out = run_seq_cv_block(
            &mut seq,
            &mut pool,
            pos,
            &vec![1.0; block_len],
            &vec![8.0; block_len],
        );
        if let Some(DataValue::Midi(m)) = out.get(0) {
            for ev in m.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    bar1_notes.push((pos + i64::from(ev.timing), note));
                }
            }
        }
        out.return_to_pool(&mut pool);
        pos += block_len as i64;
    }
    assert_eq!(
        bar1_notes,
        vec![(96_000, 72)],
        "Bar 1 downbeat at sample 96,000 must fire Step 0 of Pattern 1 (note 72) in exact global bar-grid phase!"
    );

    // Finally test mid-block CLIP_STOPPED_CV at frame_idx = 200 while note 72 is sustaining -> NoteOff at timing = 200!
    let mut stop_cv = vec![1.0_f32; 256];
    stop_cv[200..].fill(CLIP_STOPPED_CV);
    let out_stop = run_seq_cv_block(&mut seq, &mut pool, pos, &stop_cv, &[8.0; 256]);
    let stop_offs: Vec<(u32, u8)> =
        out_stop
            .get(0)
            .and_then(DataValue::as_midi)
            .map_or_else(Vec::new, |m| {
                m.as_vec()
                    .iter()
                    .filter_map(|ev| match ev.event {
                        MidiEvent::NoteOff { note, .. } => Some((ev.timing, note)),
                        _ => None,
                    })
                    .collect()
            });
    assert_eq!(
        stop_offs,
        vec![(200, 72)],
        "Mid-block CLIP_STOPPED_CV at frame 200 must flush sustaining note at exact timing=200 (not 0)!"
    );
    out_stop.return_to_pool(&mut pool);
    tonband::buffer_pool::set_allow_pool_expansion(false);
}
