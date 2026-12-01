//! DSP engine regression verification suite for `audio_engine`:
//! Covers `LiveLooper` seam crossfade, capacity clamping, and layer undo/redo/mute,
//! `CC 120`/`123` voice silencing with zero RT allocations, `Arpeggiator` stop-edge flush,
//! monotonic `TapeEffect` drive gain, wide-open `LadderFilter` passthrough, and self-clocked `RandomNode`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

struct CountingAllocator;

static RT_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static RT_COUNT_MUTEX: Mutex<()> = Mutex::new(());

thread_local! {
    static COUNT_RT_ON_THREAD: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations and
// deallocations strictly on the thread holding `COUNT_RT_ON_THREAD == true`.
unsafe impl GlobalAlloc for CountingAllocator {
    // SAFETY: Caller upholds the `GlobalAlloc::alloc` layout contract.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(COUNT_RT_ON_THREAD.try_with(Cell::get), Ok(true)) {
            let prev = RT_ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
            assert!(prev < usize::MAX);
        }
        // SAFETY: Delegates directly to the system allocator.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: Caller upholds the `GlobalAlloc::dealloc` pointer and layout contract.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if matches!(COUNT_RT_ON_THREAD.try_with(Cell::get), Ok(true)) {
            let prev = RT_DEALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
            assert!(prev < usize::MAX);
        }
        // SAFETY: Delegates directly to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static TEST_ALLOCATOR: CountingAllocator = CountingAllocator;

struct RtAllocScope;

impl RtAllocScope {
    fn enter() -> Self {
        RT_ALLOC_COUNT.store(0, Ordering::SeqCst);
        RT_DEALLOC_COUNT.store(0, Ordering::SeqCst);
        COUNT_RT_ON_THREAD.with(|flag| flag.set(true));
        Self
    }
}

impl Drop for RtAllocScope {
    fn drop(&mut self) {
        COUNT_RT_ON_THREAD.with(|flag| flag.set(false));
    }
}

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    commands::AudioCommand,
    dsp::sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
    engine::{AudioThreadState, CommandReceiver},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport},
    modules::{
        additive::AdditiveNode,
        arpeggiator::ArpeggiatorNode,
        filter_selection::FilterSelectionNode,
        fm::FmSynthNode,
        ladder_filter::LadderFilterNode,
        live_looper::{LiveLooperCommand, LiveLooperNode},
        poly_synth::{LoadingVoice, PolySynthNode, PolySynthPatch, PolyVoice, SampleVoice, Voice},
        random::RandomNode,
        resonator::ResonatorNode,
        synth::SynthNode,
        tape_effect::TapeEffectNode,
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

struct NoopCmdRx;

impl CommandReceiver for NoopCmdRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

const fn note_on(timing: u32, channel: u8, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        },
    }
}

const fn cc(timing: u32, channel: u8, controller: u8, value: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::ControlChange {
            channel,
            controller,
            value,
        },
    }
}

fn rms_of(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn make_ctx(sr: f32, channels: usize, transport: &Transport) -> ProcessContext<'_> {
    ProcessContext {
        sample_rate: f64::from(sr),
        channels,
        delta_time: 1.0 / sr,
        transport,
        ..Default::default()
    }
}

fn make_midi_in_batch(
    mut batch: DataBatch,
    pool: &mut AudioBufferPool,
    port: usize,
    events: Vec<TimedMidiEvent>,
) -> DataBatch {
    batch.set(port, DataValue::Midi(PooledBuffer::new(events)), pool);
    batch
}

// ---------------------------------------------------------------------------
// LiveLooper seam crossfade, capacity clamping, undo/redo, clear, and layer mute
// ---------------------------------------------------------------------------

#[test]
fn test_live_looper_periodic_sine_seam_step_is_smooth_and_dc_step_crossfades() {
    let mut looper = LiveLooperNode::new();
    looper.activate(48_000.0, 256);
    let loop_frames = 1024usize;
    let cycles = 7.0_f32;
    let omega = core::f32::consts::TAU * cycles / (loop_frames as f32);
    let ideal_dx = omega * 0.8;
    looper.loop_length = loop_frames;
    for f in 0..loop_frames {
        let s = 0.8 * libm::sinf(omega * (f as f32));
        looper.base_buffer[f * 2] = s;
        looper.base_buffer[f * 2 + 1] = s;
    }
    looper.is_playing = true;
    looper.mix = 1.0;
    looper.read_cursor = (loop_frames - 64) as f32;

    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(48_000.0, 2, &t);
    let frames = 256usize;
    let mut batch = looper.create_input_batch(&mut pool);
    batch.set(
        0,
        DataValue::Audio(pool.get_audio_buffer_zeroed(frames, 2)),
        &mut pool,
    );
    let out = looper.process_buffer(batch, frames, &mut pool, &ctx);
    let left: Vec<f32> = out
        .get(0)
        .and_then(DataValue::as_audio)
        .unwrap()
        .as_raw()
        .iter()
        .step_by(2)
        .copied()
        .collect();
    out.return_to_pool(&mut pool);

    let max_dx = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_dx < ideal_dx * 2.0,
        "Periodic sine seam clicked! max_dx={max_dx:.5} vs ideal_dx={ideal_dx:.5}"
    );

    // Reverse seam wrap must ALSO be smooth!
    looper.reverse = 1.0;
    looper.read_cursor = 64.0;
    let mut batch_r = looper.create_input_batch(&mut pool);
    batch_r.set(
        0,
        DataValue::Audio(pool.get_audio_buffer_zeroed(frames, 2)),
        &mut pool,
    );
    let out_r = looper.process_buffer(batch_r, frames, &mut pool, &ctx);
    let left_r: Vec<f32> = out_r
        .get(0)
        .and_then(DataValue::as_audio)
        .unwrap()
        .as_raw()
        .iter()
        .step_by(2)
        .copied()
        .collect();
    out_r.return_to_pool(&mut pool);
    let max_dx_r = left_r
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_dx_r < ideal_dx * 2.0,
        "Reverse periodic sine seam clicked! max_dx={max_dx_r:.5} vs ideal_dx={ideal_dx:.5}"
    );

    // Hard DC jump (+0.7 at end -> -0.7 at start) must smoothly crossfade across the seam!
    let mut dc = LiveLooperNode::new();
    dc.activate(48_000.0, 256);
    dc.loop_length = loop_frames;
    for f in 0..loop_frames {
        let s = if f < loop_frames / 2 { -0.7 } else { 0.7 };
        dc.base_buffer[f * 2] = s;
        dc.base_buffer[f * 2 + 1] = s;
    }
    dc.is_playing = true;
    dc.mix = 1.0;
    dc.read_cursor = (loop_frames - 16) as f32;
    let mut b_dc = dc.create_input_batch(&mut pool);
    b_dc.set(
        0,
        DataValue::Audio(pool.get_audio_buffer_zeroed(256, 2)),
        &mut pool,
    );
    let o_dc = dc.process_buffer(b_dc, 256, &mut pool, &ctx);
    let ld: Vec<f32> = o_dc
        .get(0)
        .and_then(DataValue::as_audio)
        .unwrap()
        .as_raw()
        .iter()
        .step_by(2)
        .copied()
        .collect();
    o_dc.return_to_pool(&mut pool);
    let max_dc_dx = ld
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_dc_dx < 0.08,
        "Hard DC seam (+0.7 -> -0.7) must crossfade smoothly, max_dx={max_dc_dx:.4}"
    );
}

#[test]
fn test_live_looper_capacity_clamps_to_playing_without_wrapping() {
    let mut looper = LiveLooperNode::new();
    let max_frames = 64usize;
    looper.base_buffer = vec![0.0; max_frames * 2];
    looper.record = 1.0;
    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(48_000.0, 2, &t);

    let mut in_buf = pool.get_audio_buffer_zeroed(100, 2);
    for f in 0..100 {
        let v = (f + 1) as f32 / 100.0;
        in_buf.as_raw_mut()[f * 2] = v;
        in_buf.as_raw_mut()[f * 2 + 1] = v;
    }
    let mut batch = looper.create_input_batch(&mut pool);
    batch.set(0, DataValue::Audio(in_buf), &mut pool);
    let o = looper.process_buffer(batch, 100, &mut pool, &ctx);
    o.return_to_pool(&mut pool);

    assert_eq!(looper.loop_length, max_frames);
    assert!(!looper.is_recording, "must auto-stop recording at capacity");
    assert!(looper.is_playing, "must auto-transition to playing");
    assert!(
        (looper.base_buffer[0] - 0.01).abs() < 1e-5,
        "frame 0 must NOT be overwritten by wraparound! got {}",
        looper.base_buffer[0]
    );
}

#[test]
fn test_live_looper_undo_single_redo_clear_and_layer_mute() {
    let mut looper = LiveLooperNode::new();
    looper.activate(48_000.0, 256);
    looper.loop_length = 64;
    looper.base_buffer[..128].fill(0.25);
    looper.layers[0][..128].fill(0.5);
    looper.layers[1][..128].fill(0.125);
    looper.active_layers = 2;

    let sample_val = |looper: &mut LiveLooperNode| -> f32 {
        let mut pool = AudioBufferPool::new();
        let t = Transport::default();
        let ctx = make_ctx(48_000.0, 2, &t);
        looper.is_playing = true;
        looper.mix = 1.0;
        looper.read_cursor = 32.0;
        let mut batch = looper.create_input_batch(&mut pool);
        batch.set(
            0,
            DataValue::Audio(pool.get_audio_buffer_zeroed(4, 2)),
            &mut pool,
        );
        let out = looper.process_buffer(batch, 4, &mut pool, &ctx);
        let v = out.get(0).and_then(DataValue::as_audio).unwrap().as_raw()[0];
        out.return_to_pool(&mut pool);
        v
    };

    // Layer mute separation: 0 = base_buffer, 1 = layers[0] (first overdub)
    assert!((sample_val(&mut looper) - 0.875).abs() < 1e-4);
    looper.handle_message(GraphMessage::Custom(Arc::new(
        LiveLooperCommand::ToggleLayerMute(0),
    )));
    let after_mute_base = sample_val(&mut looper);
    assert!(
        (after_mute_base - 0.625).abs() < 1e-4,
        "ToggleLayerMute(0) must mute ONLY base_buffer, got {after_mute_base}"
    );
    looper.handle_message(GraphMessage::Custom(Arc::new(
        LiveLooperCommand::ToggleLayerMute(0),
    )));
    looper.handle_message(GraphMessage::Custom(Arc::new(
        LiveLooperCommand::ToggleLayerMute(1),
    )));
    let after_mute_ov1 = sample_val(&mut looper);
    assert!(
        (after_mute_ov1 - 0.375).abs() < 1e-4,
        "ToggleLayerMute(1) must mute ONLY first overdub layers[0], got {after_mute_ov1}"
    );

    // Undo layer 1 -> active_layers == 1
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::UndoLayer)));
    assert_eq!(looper.active_layers, 1);

    // Single Redo restores layer 1; SECOND Redo MUST BE NO-OP (no cloning!)
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::RedoLayer)));
    assert_eq!(looper.active_layers, 2);
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::RedoLayer)));
    assert_eq!(
        looper.active_layers, 2,
        "Double RedoLayer must NOT clone layer into slot 3!"
    );

    // Undo, then ClearLoop: ClearLoop clears redo_buffer AND layer_mutes; Redo MUST NOT resurrect audio!
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::UndoLayer)));
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::ClearLoop)));
    assert_eq!(looper.layer_mutes, [false; 8]);
    assert!(looper.redo_buffer[..128].iter().all(|&s| s == 0.0));
    looper.handle_message(GraphMessage::Custom(Arc::new(LiveLooperCommand::RedoLayer)));
    assert_eq!(looper.active_layers, 1);
    assert!(looper.layers[0][..128].iter().all(|&s| s == 0.0));
}

// ---------------------------------------------------------------------------
// Part 4: CC 120/123 (all 7 engines), Arp, TapeEffect, LadderFilter
// ---------------------------------------------------------------------------

#[test]
fn test_cc120_and_cc123_silence_and_release_all_7_engines() {
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let t = Transport::default();
    let ctx = make_ctx(sr, 2, &t);

    // 1. SynthNode (VoiceManager)
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut s = SynthNode::new(4);
        s.activate(f64::from(sr), 256);
        s.set_parameter("release", DataValue::Control(0.01));
        s.handle_midi_event(note_on(0, 1, 60, 0.9));
        let o = s.process_buffer(s.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        o.return_to_pool(&mut pool);
        assert!(s.active_voices() > 0, "SynthNode should be active");
        s.handle_midi_event(cc(0, 0, cc_num, 0.0));
        let blocks = if cc_num == MIDI_CC_ALL_SOUND_OFF {
            1
        } else {
            12
        };
        let mut last_rms = 1.0_f32;
        for _ in 0..blocks {
            let o = s.process_buffer(s.create_input_batch(&mut pool), 256, &mut pool, &ctx);
            last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
            o.return_to_pool(&mut pool);
        }
        assert!(
            last_rms < 0.01,
            "SynthNode failed CC {cc_num}: rms={last_rms}"
        );
    }

    // 2. PolySynthNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut p = PolySynthNode::new(4);
        p.activate(f64::from(sr), 256);
        p.set_parameter("release", DataValue::Control(0.01));
        let b = make_midi_in_batch(
            p.create_input_batch(&mut pool),
            &mut pool,
            0,
            vec![note_on(0, 1, 60, 0.9)],
        );
        p.process_buffer(b, 256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        assert!(p.active_voices() > 0, "PolySynth should be active");
        let b2 = make_midi_in_batch(
            p.create_input_batch(&mut pool),
            &mut pool,
            0,
            vec![cc(0, 0, cc_num, 0.0)],
        );
        let o = p.process_buffer(b2, 256, &mut pool, &ctx);
        let mut last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o.return_to_pool(&mut pool);
        if cc_num == MIDI_CC_ALL_NOTES_OFF {
            for _ in 0..16 {
                let o = p.process_buffer(p.create_input_batch(&mut pool), 256, &mut pool, &ctx);
                last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
                o.return_to_pool(&mut pool);
            }
        }
        assert!(
            last_rms < 0.01,
            "PolySynthNode failed CC {cc_num}: rms={last_rms}"
        );
    }

    // 3. FmSynthNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut fm = FmSynthNode::new(4);
        fm.activate(f64::from(sr), 256);
        fm.op1_release = 0.01;
        fm.op2_release = 0.01;
        fm.op3_release = 0.01;
        fm.op4_release = 0.01;
        fm.handle_midi_event(note_on(0, 1, 60, 0.9));
        fm.process_buffer(fm.create_input_batch(&mut pool), 256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        fm.handle_midi_event(cc(0, 0, cc_num, 0.0));
        let blocks = if cc_num == MIDI_CC_ALL_SOUND_OFF {
            1
        } else {
            16
        };
        let mut last_rms = 1.0_f32;
        for _ in 0..blocks {
            let o = fm.process_buffer(fm.create_input_batch(&mut pool), 256, &mut pool, &ctx);
            last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
            o.return_to_pool(&mut pool);
        }
        assert!(
            last_rms < 0.01,
            "FmSynthNode failed CC {cc_num}: rms={last_rms}"
        );
    }

    // 4. WavetableNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut wt = WavetableNode::default();
        wt.activate(f64::from(sr), 256);
        wt.release = 0.01;
        let wt_midi_idx = wt
            .definition()
            .inputs
            .iter()
            .position(|p| p.name == "midi")
            .expect("WavetableNode midi port");
        let b = make_midi_in_batch(
            wt.create_input_batch(&mut pool),
            &mut pool,
            wt_midi_idx,
            vec![note_on(0, 1, 60, 0.9)],
        );
        wt.process_buffer(b, 256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        let b2 = make_midi_in_batch(
            wt.create_input_batch(&mut pool),
            &mut pool,
            wt_midi_idx,
            vec![cc(0, 0, cc_num, 0.0)],
        );
        let o = wt.process_buffer(b2, 256, &mut pool, &ctx);
        let mut last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o.return_to_pool(&mut pool);
        if cc_num == MIDI_CC_ALL_NOTES_OFF {
            for _ in 0..16 {
                let o = wt.process_buffer(wt.create_input_batch(&mut pool), 256, &mut pool, &ctx);
                last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
                o.return_to_pool(&mut pool);
            }
        }
        assert!(
            last_rms < 0.01,
            "WavetableNode failed CC {cc_num}: rms={last_rms}"
        );
    }

    // 5. AdditiveNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut add = AdditiveNode::default();
        add.activate(f64::from(sr), 256);
        add.release = 0.01;
        add.handle_midi_event(note_on(0, 1, 60, 0.9));
        add.process_buffer(add.create_input_batch(&mut pool), 256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        add.handle_midi_event(cc(0, 0, cc_num, 0.0));
        let blocks = if cc_num == MIDI_CC_ALL_SOUND_OFF {
            1
        } else {
            16
        };
        let mut last_rms = 1.0_f32;
        for _ in 0..blocks {
            let o = add.process_buffer(add.create_input_batch(&mut pool), 256, &mut pool, &ctx);
            last_rms = rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
            o.return_to_pool(&mut pool);
        }
        assert!(
            last_rms < 0.01,
            "AdditiveNode failed CC {cc_num}: rms={last_rms}"
        );
    }

    // 6. ResonatorNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut res = ResonatorNode::default();
        res.activate(f64::from(sr), 256);
        res.handle_midi_event(note_on(0, 0, 60, 0.9));
        let o = res.process_buffer(res.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        assert!(rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw()) > 1e-4);
        o.return_to_pool(&mut pool);
        res.handle_midi_event(cc(0, 0, cc_num, 0.0));
        let o2 = res.process_buffer(res.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        let rms_after = rms_of(o2.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o2.return_to_pool(&mut pool);
        assert!(
            rms_after < 1e-4,
            "ResonatorNode failed CC {cc_num}: rms={rms_after}"
        );
    }

    // 7. WaveguideNode
    for cc_num in [MIDI_CC_ALL_SOUND_OFF, MIDI_CC_ALL_NOTES_OFF] {
        let mut wg = WaveguideNode::default();
        wg.activate(f64::from(sr), 256);
        wg.handle_midi_event(note_on(0, 0, 60, 0.9));
        let o = wg.process_buffer(wg.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        assert!(rms_of(o.get(0).and_then(DataValue::as_audio).unwrap().as_raw()) > 1e-4);
        o.return_to_pool(&mut pool);
        wg.handle_midi_event(cc(0, 0, cc_num, 0.0));
        let o2 = wg.process_buffer(wg.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        let rms_after = rms_of(o2.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o2.return_to_pool(&mut pool);
        assert!(
            rms_after < 1e-4,
            "WaveguideNode failed CC {cc_num}: rms={rms_after}"
        );
    }
}

#[test]
fn test_arpeggiator_flushes_on_stop_hard_stop_and_dedups_note_on() {
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let mut arp = ArpeggiatorNode::default();
    arp.hold = 1.0;
    arp.rate = 10.0;
    arp.gate = 0.9;

    // Duplicate NoteOn for note 60 MUST NOT increment keys_held twice!
    let t_play = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let in1 = make_midi_in_batch(
        arp.create_input_batch(&mut pool),
        &mut pool,
        0,
        vec![note_on(0, 0, 60, 0.9), note_on(1, 0, 60, 0.9)],
    );
    let o1 = arp.process_buffer(in1, 256, &mut pool, &make_ctx(sr, 2, &t_play));
    o1.return_to_pool(&mut pool);
    assert_eq!(arp.keys_held, 1, "duplicate NoteOn must keep keys_held=1");
    assert!(
        !arp.playing_notes.is_empty(),
        "arp must have started note 60"
    );

    // Transition transport.playing true -> false must emit NoteOff AND stay silent across
    // 10+ consecutive post-stop blocks for BOTH paused (`position_samples = 256`) and
    // rewound (`position_samples = 0`) transports.
    for (mode_label, stopped_pos) in [("paused_256", 256_i64), ("rewound_0", 0_i64)] {
        let mut stop_arp = ArpeggiatorNode::default();
        stop_arp.hold = 1.0;
        stop_arp.rate = 16.0;
        stop_arp.gate = 0.9;
        let start_in = make_midi_in_batch(
            stop_arp.create_input_batch(&mut pool),
            &mut pool,
            0,
            vec![
                note_on(0, 0, 60, 0.9),
                TimedMidiEvent {
                    timing: 16,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: 60,
                        velocity: 0.0,
                    },
                },
            ],
        );
        let o_start = stop_arp.process_buffer(start_in, 256, &mut pool, &make_ctx(sr, 2, &t_play));
        o_start.return_to_pool(&mut pool);
        assert!(
            !stop_arp.held_notes.is_empty() && !stop_arp.playing_notes.is_empty(),
            "{mode_label}: latched chord must be active before stop"
        );

        let t_stop = Transport {
            playing: false,
            bpm: 120.0,
            position_samples: stopped_pos,
            ..Default::default()
        };
        let o_stop = stop_arp.process_buffer(
            stop_arp.create_input_batch(&mut pool),
            256,
            &mut pool,
            &make_ctx(sr, 2, &t_stop),
        );
        let emitted_off = o_stop.get(0).and_then(DataValue::as_midi).is_some_and(|m| {
            m.iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOff { note: 60, .. }))
        });
        o_stop.return_to_pool(&mut pool);
        assert!(
            emitted_off,
            "{mode_label}: Arpeggiator must emit NoteOff on transport stop"
        );
        assert!(
            stop_arp.playing_notes.is_empty(),
            "{mode_label}: playing_notes must be empty after transport stop flush"
        );
        assert!(
            stop_arp.held_notes.is_empty(),
            "{mode_label}: held_notes must be cleared on transport stop edge"
        );
        assert_eq!(stop_arp.keys_held, 0, "{mode_label}: keys_held must be 0");
        assert_eq!(
            stop_arp.physically_held, [0; 2],
            "{mode_label}: physically_held bitmask must be cleared"
        );

        for blk in 0..10usize {
            let o_post = stop_arp.process_buffer(
                stop_arp.create_input_batch(&mut pool),
                512,
                &mut pool,
                &make_ctx(sr, 2, &t_stop),
            );
            let spurious_note_on = o_post.get(0).and_then(DataValue::as_midi).is_some_and(|m| {
                m.iter().any(|e| {
                    matches!(
                        e.event,
                        MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                    )
                })
            });
            o_post.return_to_pool(&mut pool);
            assert!(
                !spurious_note_on,
                "{mode_label}: post-stop block {blk} must emit ZERO NoteOn events"
            );
        }
    }

    // HardStop must clear a live latched chord (`!held_notes.is_empty()`) even with hold=1.0.
    assert!(
        !arp.held_notes.is_empty(),
        "precondition: latched note 60 must still be present before HardStop"
    );
    arp.handle_message(GraphMessage::HardStop);
    assert!(
        arp.held_notes.is_empty(),
        "HardStop must clear latched hold notes"
    );
    assert_eq!(arp.keys_held, 0);
    assert_eq!(arp.physically_held, [0; 2]);
}

#[test]
fn test_poly_synth_cc120_zero_rt_allocs_and_deallocs() {
    const SR: f32 = 48_000.0;
    const FRAMES: usize = 256;
    const SAMPLE_BUF_LEN: usize = 512;

    let Ok(_lock) = RT_COUNT_MUTEX.lock() else {
        panic!("RT_COUNT_MUTEX poisoned");
    };

    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(SR, 2, &t);

    let mut poly = PolySynthNode::new(4);
    poly.activate(f64::from(SR), FRAMES);

    // Warm up voice & buffer pools before tracking RT allocations/deallocations.
    let note_batch = make_midi_in_batch(
        poly.create_input_batch(&mut pool),
        &mut pool,
        0,
        vec![note_on(0, 1, 60, 0.9), note_on(0, 2, 64, 0.85)],
    );
    let warm_out = poly.process_buffer(note_batch, FRAMES, &mut pool, &ctx);
    warm_out.return_to_pool(&mut pool);
    assert!(poly.active_voices() >= 2, "expected 2 active voices");

    // Populate slots with a `SampleVoice` and loaded `LoadingVoice` holding unique `Arc<Vec<f32>>`s
    // so any `self.voices[j] = None` teardown would drop heap memory inside the RT block.
    let sample_arc = Arc::new(vec![0.4_f32; SAMPLE_BUF_LEN]);
    let sample_weak = Arc::downgrade(&sample_arc);
    poly.voices[2] = Some(PolyVoice::Sample(SampleVoice::new(sample_arc)));
    poly.voice_to_channel[2] = 1;
    poly.voice_to_note[2] = Some((1, 67));

    let loaded_arc = Arc::new(vec![0.3_f32; SAMPLE_BUF_LEN]);
    let loaded_weak = Arc::downgrade(&loaded_arc);
    let mut loading = LoadingVoice::new(PolySynthPatch::Jump);
    loading.receive_sample(PolySynthPatch::Jump, loaded_arc);
    poly.voices[3] = Some(PolyVoice::Loading(loading));
    poly.voice_to_channel[3] = 2;
    poly.voice_to_note[3] = Some((2, 71));

    // Pre-build the CC 120 input batch outside the RT window using pooled MIDI buffer.
    let mut cc_midi = pool.get_midi_buffer();
    cc_midi
        .as_vec_mut()
        .push(cc(0, 0, MIDI_CC_ALL_SOUND_OFF, 0.0));
    let mut cc_batch = poly.create_input_batch(&mut pool);
    cc_batch.set(0, DataValue::Midi(cc_midi), &mut pool);
    let pre_warm_audio = pool.get_audio_buffer_zeroed(FRAMES, 2);
    pool.return_audio_buffer(pre_warm_audio);
    let slot_count_before = poly.voices.len();

    let (allocs, deallocs, cc_rms) = {
        let _rt = RtAllocScope::enter();
        let out = poly.process_buffer(cc_batch, FRAMES, &mut pool, &ctx);
        let rms = out
            .get(0)
            .and_then(DataValue::as_audio)
            .map_or(1.0, |a| rms_of(a.as_raw()));
        out.return_to_pool(&mut pool);
        let a = RT_ALLOC_COUNT.load(Ordering::SeqCst);
        let d = RT_DEALLOC_COUNT.load(Ordering::SeqCst);
        (a, d, rms)
    };

    assert_eq!(
        allocs, 0,
        "PolySynthNode CC 120 must perform 0 RT heap allocations, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "PolySynthNode CC 120 must perform 0 RT heap deallocations, got {deallocs}"
    );
    assert!(
        cc_rms < 1.0e-6,
        "PolySynthNode CC 120 must immediately silence output, got rms={cc_rms}"
    );
    assert_eq!(poly.voices.len(), slot_count_before);
    assert!(
        poly.voices.iter().all(Option::is_some),
        "CC 120 must silence voice slots in place without replacing them with `None`"
    );
    assert_eq!(
        sample_weak.strong_count(),
        1,
        "SampleVoice Arc must stay alive (not dropped on RT thread)"
    );
    assert_eq!(
        loaded_weak.strong_count(),
        1,
        "LoadingVoice inner SampleVoice Arc must stay alive (not dropped on RT thread)"
    );
    assert_eq!(
        poly.active_voices(),
        0,
        "All voices must report finished after global CC 120"
    );
}

#[test]
fn test_tape_effect_drive_is_smooth_and_non_decreasing_at_unity_and_ten() {
    let sr = 48_000.0_f32;
    let measure = |drive: f32| -> (f32, f32) {
        let mut pool = AudioBufferPool::new();
        let mut node = TapeEffectNode {
            drive,
            mix: 1.0,
            wow_depth: 0.0,
            flutter_depth: 0.0,
            tone: 20_000.0,
            oversample: 1.0,
            ..Default::default()
        };
        let t = Transport::default();
        let ctx = make_ctx(sr, 1, &t);
        let frames = 1024usize;
        let mut last = Vec::new();
        for blk in 0..6 {
            let mut buf = pool.get_audio_buffer_zeroed(frames, 1);
            for i in 0..frames {
                let sample_idx = blk * frames + i;
                buf.as_raw_mut()[i] =
                    0.177 * libm::sinf(core::f32::consts::TAU * 440.0 * (sample_idx as f32) / sr);
            }
            let mut b = DataBatch::default();
            b.push(DataValue::Audio(buf));
            let out = node.process_buffer(b, frames, &mut pool, &ctx);
            last = out
                .get(0)
                .and_then(DataValue::as_audio)
                .unwrap()
                .as_raw()
                .to_vec();
            out.return_to_pool(&mut pool);
        }
        let n = last.len() as f64;
        let omega = core::f64::consts::TAU * 440.0 / f64::from(sr);
        let goertzel = |harmonic: usize| -> f64 {
            let w = omega * (harmonic as f64);
            let mut re = 0.0_f64;
            let mut im = 0.0_f64;
            for (i, &s) in last.iter().enumerate() {
                let win = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / n).cos());
                let x = f64::from(s) * win;
                let phi = w * (i as f64);
                re += x * phi.cos();
                im -= x * phi.sin();
            }
            2.0 * re.hypot(im) / n
        };
        let fund = goertzel(1).max(1e-12);
        let harm_sq: f64 = (2..=9).map(|h| goertzel(h).powi(2)).sum();
        let thd = (harm_sq.sqrt() / fund) as f32;
        (rms_of(&last), thd)
    };

    let drives = [0.0_f32, 0.5, 0.99, 1.0, 1.01, 2.0, 3.0, 5.0, 10.0];
    let metrics: Vec<(f32, f32)> = drives.iter().map(|&d| measure(d)).collect();
    let rms_vals: Vec<f32> = metrics.iter().map(|&(r, _)| r).collect();
    let thd_vals: Vec<f32> = metrics.iter().map(|&(_, t)| t).collect();

    // Zero cliff around drive=1.0
    let db_drop_low = 20.0 * (rms_vals[3] / rms_vals[2]).log10();
    let db_drop_high = 20.0 * (rms_vals[4] / rms_vals[3]).log10();
    assert!(
        db_drop_low.abs() < 0.5 && db_drop_high.abs() < 0.5,
        "Cliff at drive=1.0! rms={rms_vals:?}, dB={db_drop_low:.3}/{db_drop_high:.3}"
    );
    // Harmonic saturation (THD) monotonically non-decreasing across full 0..10 range
    for w in thd_vals.windows(2) {
        assert!(
            w[1] >= w[0] * 0.98,
            "TapeEffect drive THD dipped! thd={thd_vals:?}"
        );
    }
    assert!(
        thd_vals[8] > thd_vals[0] * 4.0,
        "TapeEffect at drive=10.0 must add substantial harmonic saturation: thd={thd_vals:?}"
    );
    // -18 dBFS nominal auto-gain keeps loudness stable without collapsing at drive=10.0
    for (idx, &r) in rms_vals.iter().enumerate() {
        assert!(
            (0.08..=0.22).contains(&r),
            "TapeEffect auto-gain RMS out of nominal -18 dBFS band at drive={}: rms={r:.4} ({rms_vals:?})",
            drives[idx]
        );
    }
}

#[test]
fn test_ladder_filter_wide_open_oversample_on_is_flat_and_sweep_click_free() {
    let sr = 48_000.0_f32;
    let frames = 512usize;
    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(sr, 2, &t);

    for freq_hz in [8_000.0_f32, 12_000.0_f32] {
        let mut ladder = LadderFilterNode::default();
        ladder.activate(f64::from(sr), frames);
        ladder.cutoff = 20_000.0;
        ladder.res = 0.0;
        ladder.drive = 0.0;
        ladder.oversample = 1.0;

        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        for i in 0..frames {
            let s = 0.5 * libm::sinf(core::f32::consts::TAU * freq_hz * (i as f32) / sr);
            in_buf.as_raw_mut()[i * 2] = s;
            in_buf.as_raw_mut()[i * 2 + 1] = s;
        }
        let in_rms = rms_of(in_buf.as_raw());
        let mut batch = ladder.create_input_batch(&mut pool);
        batch.set(0, DataValue::Audio(in_buf), &mut pool);
        batch.set(2, DataValue::Control(20_000.0), &mut pool);
        batch.set(3, DataValue::Control(0.0), &mut pool);
        batch.set(4, DataValue::Control(0.0), &mut pool);
        batch.set(5, DataValue::Control(1.0), &mut pool);
        let out = ladder.process_buffer(batch, frames, &mut pool, &ctx);
        let out_rms = rms_of(out.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        out.return_to_pool(&mut pool);
        let loss_db = 20.0 * (out_rms / in_rms).log10();
        assert!(
            loss_db.abs() < 0.05,
            "Wide-open oversampled LadderFilter lost {loss_db:.2} dB at {freq_hz} Hz!"
        );
    }

    // FilterSelectionNode oversample=1.0 sweep 20 kHz -> 180 Hz must be click-free!
    let mut fs = FilterSelectionNode::default();
    fs.activate(f64::from(sr), frames);
    fs.set_parameter("oversample", DataValue::Control(1.0));
    fs.set_parameter("cutoff", DataValue::Control(20_000.0));
    let mut phase = 0.0_f32;
    let inc = core::f32::consts::TAU * 220.0 / sr;
    let mut prev = 0.0_f32;
    for _ in 0..4 {
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        for f in in_buf.frames_iter_mut() {
            let s = 0.7 * libm::cosf(phase);
            f[0] = s;
            f[1] = -s;
            phase += inc;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(20_000.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = fs.process_buffer(batch, frames, &mut pool, &ctx);
        prev = out.get(0).and_then(DataValue::as_audio).unwrap().as_raw()[(frames - 1) * 2];
        out.return_to_pool(&mut pool);
    }
    fs.set_parameter("cutoff", DataValue::Control(180.0));
    let mut max_step = 0.0_f32;
    for _ in 0..6 {
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        for f in in_buf.frames_iter_mut() {
            let s = 0.7 * libm::cosf(phase);
            f[0] = s;
            f[1] = -s;
            phase += inc;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(180.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = fs.process_buffer(batch, frames, &mut pool, &ctx);
        for frame in out
            .get(0)
            .and_then(DataValue::as_audio)
            .unwrap()
            .frames_iter()
        {
            max_step = max_step.max((frame[0] - prev).abs());
            prev = frame[0];
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        max_step < 0.08,
        "Wide-open oversampled 20k->180 Hz sweep clicked! max_step={max_step:.4}"
    );
}

// ---------------------------------------------------------------------------
// RandomNode self-clocked modes 0 and 1 when trigger input is unwired
// ---------------------------------------------------------------------------

#[test]
fn test_random_node_self_clocks_when_trig_unwired_in_modes_0_and_1() {
    let sr = 48_000.0_f32;
    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(sr, 1, &t);

    for mode in [0.0_f32, 1.0_f32] {
        let mut node = RandomNode {
            mode,
            rate: 20.0,
            prob: 0.5,
            ..RandomNode::default()
        };
        let mut samples = Vec::with_capacity(24_000);
        for _ in 0..48 {
            let batch = DataBatch::new(vec![
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::None,
            ]);
            let out = node.process_buffer(batch, 500, &mut pool, &ctx);
            samples.extend_from_slice(out.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
            out.return_to_pool(&mut pool);
        }
        let mean = samples.iter().copied().sum::<f32>() / samples.len() as f32;
        let var = samples
            .iter()
            .map(|&s| (s - mean) * (s - mean))
            .sum::<f32>()
            / samples.len() as f32;
        let std_dev = var.sqrt();
        assert!(
            std_dev > 0.01,
            "RandomNode mode={mode} with unwired trig was frozen DC! std={std_dev:.6}"
        );
    }

    // Confirm AudioThreadState processes cleanly with NoopCmdRx.
    let mut eng = AudioThreadState::new(2, f64::from(sr));
    let mut dummy_out = [0.0_f32; 64];
    eng.process(&mut dummy_out, None, &NoopCmdRx);
    assert!(dummy_out.iter().all(|s| s.is_finite()));
}
