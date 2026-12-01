//! Sequencer timing, sample-rate hot-swap, parameter-lock, and MIDI pool regression suite for `audio_engine`:
//! Covers non-panicking MIDI buffer pool overflow with `NoteOff`/panic preservation,
//! expiring `NoteOff`-before-`NoteOn` ordering, 4x ratchets, live upward BPM ramps,
//! sample-rate hot-swap rescaling, unequal-length song mode, `time_division > 1.0`,
//! parameter-lock restoration, and `CLIP_STOPPED_CV` note flushing.

use std::sync::Arc;

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX, set_allow_pool_expansion},
    data_model::{NoteEvent, SequencerData, SequencerState},
    dsp::sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF, SortedMidiEvents},
    engine::AudioThreadState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, NodeId, ProcessContext, Transport},
    modules::{
        additive::AdditiveNode, clip_launcher::CLIP_STOPPED_CV, howler::HowlerNode,
        live_looper::LiveLooperNode, poly_synth::PolySynthNode, sampler::SamplerNode,
        sequencer::SequencerNode, wavetable::WavetableNode,
    },
};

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

const fn note_off(timing: u32, channel: u8, note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOff {
            channel,
            note,
            velocity: 0.0,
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

fn estimate_freq_hz(mono: &[f32], sr: f32) -> f32 {
    let mut crossings = Vec::new();
    for i in 1..mono.len() {
        if mono[i - 1] <= 0.0 && mono[i] > 0.0 {
            let denom = mono[i] - mono[i - 1];
            let frac = if denom > 1e-12 {
                -mono[i - 1] / denom
            } else {
                0.0
            };
            crossings.push((i - 1) as f64 + f64::from(frac));
        }
    }
    if crossings.len() < 2 {
        return 0.0;
    }
    let span = crossings[crossings.len() - 1] - crossings[0];
    (((crossings.len() - 1) as f64) * f64::from(sr) / span) as f32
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
// Part 1: MIDI buffer pool exhaustion and release-event preservation
// ---------------------------------------------------------------------------

#[test]
fn test_midi_pool_oversized_get_and_clone_never_panic_and_preserve_releases() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.set_expansion_policy(false);

    // Oversized burst (> 256 std / > 64 embedded) containing trailing NoteOffs.
    let mut events = Vec::with_capacity(280);
    for i in 0..270 {
        events.push(cc(i as u32 % 128, 0, 74, 0.5));
    }
    for note in 60u8..70u8 {
        events.push(note_off(120 + u32::from(note - 60), 0, note));
    }
    let src = PooledBuffer::new(events);

    // Must never panic when cloning with expansion disabled!
    let cloned = src.clone_midi_with_pool(&mut pool);
    assert!(
        !cloned.as_vec().is_empty(),
        "cloned MIDI buffer must retain clamped events rather than returning empty"
    );
    for note in 60u8..70u8 {
        let expected = note_off(120 + u32::from(note - 60), 0, note);
        assert!(
            cloned.as_vec().contains(&expected),
            "clamped clone dropped NoteOff for note {note}"
        );
    }

    // Requesting a huge capacity directly must also never panic.
    let direct = pool.get_midi_buffer_with_capacity(512);
    pool.return_midi_buffer(direct);
    pool.return_midi_buffer(cloned);
    set_allow_pool_expansion(true);
}

#[test]
fn test_sorted_midi_events_preserves_36_simultaneous_note_offs() {
    let mut events = Vec::with_capacity(36);
    for i in 0u8..36u8 {
        events.push(note_off(u32::from(i), 0, 36 + i));
    }
    let sorted = SortedMidiEvents::from_slice(&events, 256);
    assert_eq!(
        sorted.len(),
        36,
        "36 simultaneous NoteOffs must ALL survive sub-block slicing"
    );
    for i in 0u8..36u8 {
        assert!(
            sorted
                .as_slice()
                .contains(&note_off(u32::from(i), 0, 36 + i))
        );
    }
}

#[test]
fn test_inject_midi_event_in_place_overflow_preserves_releases() {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.realtime_safety_checks = true;
    let id = NodeId::new();
    let cap = state.single_midi_scratch.capacity();
    for i in 0..cap {
        state.inject_midi_event_in_place(id, cc(i as u32 % 128, 0, 74, 0.25));
    }
    let rel_note_off = note_off(100, 0, 60);
    let rel_zero_vel = note_on(101, 0, 64, 0.0);
    let rel_all_sound = cc(102, 0, MIDI_CC_ALL_SOUND_OFF, 0.0);
    let rel_all_notes = cc(103, 0, MIDI_CC_ALL_NOTES_OFF, 0.0);
    state.inject_midi_event_in_place(id, rel_note_off);
    state.inject_midi_event_in_place(id, rel_zero_vel);
    state.inject_midi_event_in_place(id, rel_all_sound);
    state.inject_midi_event_in_place(id, rel_all_notes);

    assert_eq!(state.single_midi_scratch.len(), cap);
    let held: Vec<TimedMidiEvent> = state.single_midi_scratch.iter().map(|(_, e)| *e).collect();
    assert!(held.contains(&rel_note_off), "dropped NoteOff");
    assert!(held.contains(&rel_zero_vel), "dropped zero-vel NoteOn");
    assert!(held.contains(&rel_all_sound), "dropped CC 120");
    assert!(held.contains(&rel_all_notes), "dropped CC 123");
}

// ---------------------------------------------------------------------------
// Part 2: Sequencer timing, BPM ramp, sample-rate hot-swap, song mode, P-locks, and clip stop
// ---------------------------------------------------------------------------

#[test]
fn test_sequencer_emits_expiring_note_off_before_same_offset_note_on_and_ratchets() {
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let sps = 6_000usize; // 48000 * 60 / 120 / 4 = 6000 exact samples/step
    let block = 512usize; // crosses step boundary 6000 mid-block (11*512=5632..6144)

    let mut data = SequencerData::default();
    let pat = &mut data.tracks[0].patterns[0];
    pat.length = 4;
    // Consecutive dur=1.0 same-pitch notes on steps 0 and 1
    pat.add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 1.0,
        trigger: true,
        ..Default::default()
    });
    pat.add_note(NoteEvent {
        step: 1.0,
        note: 60,
        velocity: 0.9,
        duration: 1.0,
        trigger: true,
        ..Default::default()
    });

    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.sequence_data = data;

    let mut pool = AudioBufferPool::new();
    let mut events_at_step_1 = Vec::new();
    for blk in 0..14 {
        let t = Transport {
            playing: true,
            bpm,
            position_samples: (blk * block) as i64,
            ..Default::default()
        };
        let ctx = make_ctx(sr, 2, &t);
        let out = seq.process_buffer(seq.create_input_batch(&mut pool), block, &mut pool, &ctx);
        if let Some(DataValue::Midi(m)) = out.get(0) {
            for ev in m.as_vec() {
                let abs = blk * block + ev.timing as usize;
                if abs == sps {
                    events_at_step_1.push(ev.event);
                }
            }
        }
        out.return_to_pool(&mut pool);
    }

    let off_pos = events_at_step_1
        .iter()
        .position(|e| matches!(e, MidiEvent::NoteOff { note: 60, .. }))
        .expect("step 0 NoteOff must land at step 1 boundary");
    let on_pos = events_at_step_1
        .iter()
        .position(|e| matches!(e, MidiEvent::NoteOn { note: 60, velocity, .. } if *velocity > 0.0))
        .expect("step 1 NoteOn must land at step 1 boundary");
    assert!(
        off_pos < on_pos,
        "Expiring NoteOff must precede same-sample NoteOn! got {events_at_step_1:?}"
    );
}

#[test]
fn test_wavetable_and_additive_channel_match_ignores_stale_mpe_note_off() {
    let mut pool = AudioBufferPool::new();
    let t = Transport::default();
    let ctx = make_ctx(48_000.0, 2, &t);

    // WavetableNode: NoteOn(ch=1, 60) -> NoteOn(ch=2, 60) -> stale NoteOff(ch=1, 60) must NOT release ch=2!
    let mut wt = WavetableNode::default();
    wt.activate(48_000.0, 256);
    wt.release = 0.005;
    let wt_midi_idx = wt
        .definition()
        .inputs
        .iter()
        .position(|p| p.name == "midi")
        .expect("WavetableNode midi port");
    let batch = make_midi_in_batch(
        wt.create_input_batch(&mut pool),
        &mut pool,
        wt_midi_idx,
        vec![
            note_on(0, 1, 60, 0.9),
            note_on(10, 2, 60, 0.9),
            note_off(20, 1, 60),
        ],
    );
    let out = wt.process_buffer(batch, 256, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    let ch2_held = wt.active_note == Some(60)
        || wt
            .poly_voices
            .iter()
            .any(|v| v.active && v.held && v.note == 60 && v.channel == 2);
    assert!(
        ch2_held,
        "Wavetable stale ch=1 NoteOff must NOT release active ch=2 note!"
    );

    // Render after release duration; note must STILL be sustaining!
    let mut sustain_rms = 0.0_f32;
    for _ in 0..4 {
        let out = wt.process_buffer(wt.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            sustain_rms = rms_of(b.as_raw());
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        sustain_rms > 0.01,
        "Wavetable ch=2 voice must keep sustaining after stale ch=1 NoteOff, rms={sustain_rms}"
    );

    // AdditiveNode: same-pitch MPE channel NoteOff test
    let mut add = AdditiveNode::default();
    add.activate(48_000.0, 256);
    add.release = 0.005;
    add.handle_midi_event(note_on(0, 2, 60, 0.9));
    let out = add.process_buffer(add.create_input_batch(&mut pool), 256, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    // Stale ch=1 NoteOff must NOT release active ch=2 voice!
    add.handle_midi_event(note_off(0, 1, 60));
    let mut add_rms = 0.0_f32;
    for _ in 0..6 {
        let out = add.process_buffer(add.create_input_batch(&mut pool), 256, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            add_rms = rms_of(b.as_raw());
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        add_rms > 0.005,
        "Additive ch=2 voice must keep sustaining after stale ch=1 NoteOff, rms={add_rms}"
    );
}

#[test]
fn test_live_bpm_upward_ramp_does_not_retrigger_or_drop_ratchets() {
    let sr = 48_000.0_f32;
    let block = 256usize;
    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    // Step 0 has a 4x ratchet; step 4 has a single note.
    for s in [0, 4, 8, 12] {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: s as f32,
            note: 60 + s as u8,
            velocity: 0.9,
            duration: 0.5,
            ratchet: if s == 0 { 4 } else { 1 },
            trigger: true,
            ..Default::default()
        });
    }
    seq.sequence_data = data;

    let mut pool = AudioBufferPool::new();
    let mut beat_pos = 0.0_f64;
    let mut note_ons_step0 = 0usize;
    let mut total_note_ons = 0usize;

    // Ramp BPM upward from 120 -> 140 over 60 blocks inside the first ~1.3 beats.
    for blk in 0..80 {
        let bpm = 120.0_f32 + ((blk.min(60)) as f32) * (20.0 / 60.0);
        let spb = f64::from(sr) * 60.0 / f64::from(bpm);
        let pos_samples = (beat_pos * spb).round() as i64;
        let t = Transport {
            playing: true,
            bpm,
            position: beat_pos,
            position_samples: pos_samples,
            ..Default::default()
        };
        let ctx = make_ctx(sr, 2, &t);
        let out = seq.process_buffer(seq.create_input_batch(&mut pool), block, &mut pool, &ctx);
        if let Some(DataValue::Midi(m)) = out.get(0) {
            for ev in m.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    total_note_ons += 1;
                    if note == 60 {
                        note_ons_step0 += 1;
                    }
                }
            }
        }
        out.return_to_pool(&mut pool);
        beat_pos += (block as f64) / spb;
    }

    assert_eq!(
        note_ons_step0, 4,
        "Step 0 4x ratchet must fire EXACTLY 4 NoteOns during 120->140 BPM live ramp (got {note_ons_step0}, total={total_note_ons})"
    );
}

#[test]
fn test_hot_swap_sample_rate_rescales_transport_and_polysynth_and_preserves_looper() {
    let mut state = AudioThreadState::new(2, 44_100.0);
    state.transport.playing = true;
    state.transport.bpm = 120.0;
    // Bar 8 at 120 BPM = beat 32.0 -> 32 * 22,050 = 705,600 samples at 44.1 kHz
    state.transport.position = 32.0;
    state.transport.position_samples = 705_600;

    state.hot_swap_sample_rate_and_channels(48_000.0, 2);
    assert!(
        (state.transport.position_samples - 768_000).abs() <= 2,
        "44.1->48k swap at beat 32 must rescale position_samples to 768000, got {}",
        state.transport.position_samples
    );
    state.hot_swap_sample_rate_and_channels(44_100.0, 2);
    assert!(
        (state.transport.position_samples - 705_600).abs() <= 2,
        "48->44.1k swap at beat 32 must rescale position_samples to 705600, got {}",
        state.transport.position_samples
    );

    // PolySynthNode held voice stays 440 Hz across 44.1 -> 48 kHz swap
    let mut pool = AudioBufferPool::new();
    let mut poly = PolySynthNode::new(4);
    poly.activate(44_100.0, 1024);
    poly.set_parameter("waveform", DataValue::Control(0.0)); // Sine
    poly.set_parameter("attack", DataValue::Control(0.001));
    poly.set_parameter("sustain", DataValue::Control(1.0));
    let t = Transport::default();
    let ctx_44 = make_ctx(44_100.0, 2, &t);
    let in_b = make_midi_in_batch(
        poly.create_input_batch(&mut pool),
        &mut pool,
        0,
        vec![note_on(0, 0, 69, 0.9)],
    );
    let o = poly.process_buffer(in_b, 1024, &mut pool, &ctx_44);
    o.return_to_pool(&mut pool);

    // Hot-swap sample rate while A4 (69, 440 Hz) is held!
    poly.activate(48_000.0, 4096);
    let ctx_48 = make_ctx(48_000.0, 2, &t);
    let mut left = Vec::with_capacity(4096);
    for _ in 0..8 {
        let out = poly.process_buffer(poly.create_input_batch(&mut pool), 512, &mut pool, &ctx_48);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            left.extend(b.as_raw().iter().step_by(2).copied());
        }
        out.return_to_pool(&mut pool);
    }
    let measured_hz = estimate_freq_hz(&left[512..], 48_000.0);
    assert!(
        (measured_hz - 440.0).abs() < 4.0,
        "PolySynth held A4 pitch drifted on 44.1->48 kHz hot-swap: measured {measured_hz:.2} Hz (expected ~440 Hz)"
    );

    // LiveLooper preserves recorded audio across activate() sample-rate hot-swap!
    let mut looper = LiveLooperNode::new();
    looper.activate(48_000.0, 256);
    looper.loop_length = 128;
    looper.base_buffer[..256].fill(0.42);
    looper.layers[0][..256].fill(0.15);
    looper.activate(44_100.0, 256);
    assert!(
        (looper.base_buffer[10] - 0.42).abs() < 1e-6,
        "LiveLooper hot-swap must preserve base_buffer when loop_length > 0, got {}",
        looper.base_buffer[10]
    );
    assert!(
        (looper.layers[0][10] - 0.15).abs() < 1e-6,
        "LiveLooper hot-swap must preserve overdub layer when loop_length > 0, got {}",
        looper.layers[0][10]
    );
}

#[test]
fn test_song_mode_plays_unequal_pattern_lengths_in_sequence() {
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let sps = 6_000usize;
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    for s in 0..16 {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: s as f32,
            note: 60,
            velocity: 0.9,
            duration: 0.25,
            trigger: true,
            ..Default::default()
        });
    }
    data.tracks[0].patterns[1].length = 32;
    for s in 0..32 {
        data.tracks[0].patterns[1].add_note(NoteEvent {
            step: s as f32,
            note: 72,
            velocity: 0.9,
            duration: 0.25,
            trigger: true,
            ..Default::default()
        });
    }

    let mut seq = SequencerNode::default();
    seq.handle_message(GraphMessage::Custom(Arc::new(SequencerState {
        sequencer_data: data,
        song_mode: true,
        song_sequence: vec![0, 1],
        ..Default::default()
    })));
    seq.track_count = 1;

    let mut pool = AudioBufferPool::new();
    let mut played_notes = Vec::new();
    for step in 0..64 {
        let t = Transport {
            playing: true,
            bpm,
            position_samples: (step * sps) as i64,
            ..Default::default()
        };
        let ctx = make_ctx(sr, 2, &t);
        let out = seq.process_buffer(seq.create_input_batch(&mut pool), sps, &mut pool, &ctx);
        if let Some(DataValue::Midi(m)) = out.get(0) {
            for ev in m.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    played_notes.push(note);
                }
            }
        }
        out.return_to_pool(&mut pool);
    }

    assert_eq!(played_notes.len(), 64);
    assert!(
        played_notes[..16].iter().all(|&n| n == 60),
        "First 16 steps must be pattern 0 (60): {:?}",
        &played_notes[..16]
    );
    assert!(
        played_notes[16..48].iter().all(|&n| n == 72),
        "Next 32 steps must be pattern 1 (72): {:?}",
        &played_notes[16..48]
    );
    assert!(
        played_notes[48..64].iter().all(|&n| n == 60),
        "Wrap-around next 16 steps must be pattern 0 (60): {:?}",
        &played_notes[48..64]
    );
}

#[test]
fn test_time_division_above_one_plays_all_16_steps_at_scaled_rate() {
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let sps = 6_000usize;
    let block = 500usize;

    for div in [1.5_f32, 2.0_f32, 4.0_f32] {
        let mut data = SequencerData::default();
        let pat = &mut data.tracks[0].patterns[0];
        pat.length = 16;
        pat.time_division = div;
        for s in 0..16 {
            pat.add_note(NoteEvent {
                step: s as f32,
                note: 48 + s as u8,
                velocity: 0.9,
                duration: 0.25,
                trigger: true,
                ..Default::default()
            });
        }
        let mut seq = SequencerNode::default();
        seq.track_count = 1;
        seq.sequence_data = data;

        let mut pool = AudioBufferPool::new();
        let total_samples = ((16.0 * (sps as f32)) / div).ceil() as usize;
        let blocks = total_samples.div_ceil(block);
        let mut notes = Vec::new();
        for blk in 0..blocks {
            let t = Transport {
                playing: true,
                bpm,
                position_samples: (blk * block) as i64,
                ..Default::default()
            };
            let ctx = make_ctx(sr, 2, &t);
            let out = seq.process_buffer(seq.create_input_batch(&mut pool), block, &mut pool, &ctx);
            if let Some(DataValue::Midi(m)) = out.get(0) {
                for ev in m.as_vec() {
                    if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        notes.push(note);
                    }
                }
            }
            out.return_to_pool(&mut pool);
        }
        let expected: Vec<u8> = (48u8..64u8).collect();
        assert!(
            notes.len() >= 16 && notes[..16] == expected[..],
            "time_division={div} must trigger ALL 16 steps 48..64 without skipping, got {notes:?}"
        );
    }
}

#[test]
fn test_plock_restores_on_unlocked_step_and_preset_integer_index_scales_cleanly() {
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let sps = 6_000usize;
    let mut data = SequencerData::default();
    let pat = &mut data.tracks[0].patterns[0];
    pat.length = 4;

    let mut n0 = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 0.5,
        trigger: true,
        ..Default::default()
    };
    n0.parameter_locks.push(("cutoff".into(), 0.25));
    n0.parameter_locks.push(("resonance".into(), 0.8));
    n0.parameter_locks.push(("preset".into(), 3.0));
    pat.add_note(n0);

    pat.add_note(NoteEvent {
        step: 1.0,
        note: 62,
        velocity: 0.9,
        duration: 0.5,
        trigger: true,
        ..Default::default()
    });

    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.sequence_data = data;
    let mut pool = AudioBufferPool::new();

    let t0 = Transport {
        playing: true,
        bpm,
        position_samples: 0,
        ..Default::default()
    };
    let out0 = seq.process_buffer(
        seq.create_input_batch(&mut pool),
        sps,
        &mut pool,
        &make_ctx(sr, 2, &t0),
    );
    let midi0 = out0.get(0).and_then(DataValue::as_midi).unwrap();
    let pc = midi0
        .iter()
        .find_map(|e| match e.event {
            MidiEvent::ProgramChange { program, .. } => Some(program),
            _ => None,
        })
        .expect("preset lock must emit ProgramChange");
    assert_eq!(pc, 3, "integer preset lock 3.0 must emit ProgramChange(3)");
    out0.return_to_pool(&mut pool);

    let t1 = Transport {
        playing: true,
        bpm,
        position_samples: sps as i64,
        ..Default::default()
    };
    let out1 = seq.process_buffer(
        seq.create_input_batch(&mut pool),
        sps,
        &mut pool,
        &make_ctx(sr, 2, &t1),
    );
    let midi1 = out1.get(0).and_then(DataValue::as_midi).unwrap();
    let restored_cc74 = midi1
        .iter()
        .any(|e| matches!(e.event, MidiEvent::ControlChange { controller: 74, value, .. } if (value - 0.25).abs() > 0.1));
    let restored_cc71 = midi1
        .iter()
        .any(|e| matches!(e.event, MidiEvent::ControlChange { controller: 71, value, .. } if (value - 0.8).abs() > 0.1));
    assert!(
        restored_cc74 && restored_cc71,
        "Unlocked step 1 must restore cutoff (CC74) and resonance (CC71) away from locked values, got {:?}",
        midi1.as_vec()
    );
    out1.return_to_pool(&mut pool);
}

#[test]
fn test_clip_stopped_cv_flushes_active_notes_immediately() {
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 4;
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 8.0, // sustaining for 8 steps
        trigger: true,
        ..Default::default()
    });
    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.sequence_data = data;

    let mut pool = AudioBufferPool::new();
    let t0 = Transport {
        playing: true,
        bpm,
        position_samples: 0,
        ..Default::default()
    };
    let o0 = seq.process_buffer(
        seq.create_input_batch(&mut pool),
        256,
        &mut pool,
        &make_ctx(sr, 2, &t0),
    );
    o0.return_to_pool(&mut pool);
    assert_eq!(seq.engine.active_notes.len(), 1);

    // Send CLIP_STOPPED_CV (-2.0) on track 0 pattern override input (port 11 + track_count)
    let mut batch = DataBatch::with_capacity_and_pool(13, &mut pool);
    for _ in 0..13 {
        batch.push_with_pool(DataValue::None, &mut pool);
    }
    batch.set(
        11 + seq.track_count,
        DataValue::Control(CLIP_STOPPED_CV),
        &mut pool,
    );

    let t1 = Transport {
        playing: true,
        bpm,
        position_samples: 256,
        ..Default::default()
    };
    let o1 = seq.process_buffer(batch, 256, &mut pool, &make_ctx(sr, 2, &t1));
    let has_off = o1.get(0).and_then(DataValue::as_midi).is_some_and(|m| {
        m.iter()
            .any(|e| matches!(e.event, MidiEvent::NoteOff { note: 60, .. }))
    });
    o1.return_to_pool(&mut pool);
    assert!(
        has_off,
        "CLIP_STOPPED_CV must immediately emit NoteOff for active track note"
    );
    assert!(
        seq.engine.active_notes.is_empty(),
        "active_notes must be empty after clip stop flush"
    );
}

#[test]
fn test_ratchet_4x_and_consecutive_same_pitch_sound_all_hits_across_4_engines() {
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let sps = 6_000usize; // 120 BPM @ 48 kHz -> 6000 samples/step
    let block = 512usize;

    // Step 0 has a 4x ratchet on note 60, then steps 1..4 have consecutive dur=1.0 note 60 hits.
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 4;
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 1.0,
        ratchet: 4,
        trigger: true,
        ..Default::default()
    });
    for step in 1..4 {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: step as f32,
            note: 60,
            velocity: 0.9,
            duration: 1.0,
            trigger: true,
            ..Default::default()
        });
    }

    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.sequence_data = data;

    let mut wt = WavetableNode::default();
    wt.activate(f64::from(sr), block);
    wt.attack = 0.001;
    wt.decay = 0.01;
    wt.sustain = 0.8;
    wt.release = 0.004;
    let wt_midi_port = wt
        .definition()
        .inputs
        .iter()
        .position(|p| p.name == "midi")
        .expect("wavetable midi port");

    let mut add = AdditiveNode::default();
    add.activate(f64::from(sr), block);
    add.attack = 0.001;
    add.decay = 0.01;
    add.sustain = 0.8;
    add.release = 0.004;
    let add_midi_port = add
        .definition()
        .inputs
        .iter()
        .position(|p| p.name == "midi")
        .expect("additive midi port");

    let mut sampler = SamplerNode {
        attack: 0.001,
        decay: 0.01,
        sustain: 1.0,
        release: 0.004,
        cutoff: 1.0,
        ..SamplerNode::new(8)
    };
    sampler.activate(f64::from(sr), block);
    let tone: Vec<f32> = (0..12_000)
        .map(|i| 0.7 * libm::sinf(core::f32::consts::TAU * 440.0 * (i as f32) / sr))
        .collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: Arc::new(tone),
        sample_rate: Some(sr),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    let mut howler = HowlerNode::default();
    howler.activate(f64::from(sr), block);
    howler.attack = 0.001;
    howler.decay = 0.05;
    let howler_midi_port = HowlerNode::MIDI_IN_PORT;

    let total_samples = sps * 4;
    let mut wt_audio = Vec::with_capacity(total_samples);
    let mut add_audio = Vec::with_capacity(total_samples);
    let mut smp_audio = Vec::with_capacity(total_samples);
    let mut hwl_audio = Vec::with_capacity(total_samples);
    let mut total_note_ons = 0usize;

    let mut pos = 0usize;
    while pos < total_samples {
        let transport = Transport {
            playing: true,
            bpm,
            position_samples: pos as i64,
            ..Default::default()
        };
        let ctx = make_ctx(sr, 1, &transport);
        let seq_out = seq.process_buffer(seq.create_input_batch(&mut pool), block, &mut pool, &ctx);
        let events: Vec<TimedMidiEvent> = match seq_out.get(0).and_then(DataValue::as_midi) {
            Some(m) => m.as_vec().to_vec(),
            None => Vec::new(),
        };
        seq_out.return_to_pool(&mut pool);
        total_note_ons += events
            .iter()
            .filter(|e| matches!(e.event, MidiEvent::NoteOn { velocity, .. } if velocity > 0.0))
            .count();

        let b_wt = make_midi_in_batch(
            wt.create_input_batch(&mut pool),
            &mut pool,
            wt_midi_port,
            events.clone(),
        );
        let o_wt = wt.process_buffer(b_wt, block, &mut pool, &ctx);
        wt_audio.extend_from_slice(o_wt.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o_wt.return_to_pool(&mut pool);

        let b_add = make_midi_in_batch(
            add.create_input_batch(&mut pool),
            &mut pool,
            add_midi_port,
            events.clone(),
        );
        let o_add = add.process_buffer(b_add, block, &mut pool, &ctx);
        add_audio.extend_from_slice(o_add.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o_add.return_to_pool(&mut pool);

        let b_smp = make_midi_in_batch(
            sampler.create_input_batch(&mut pool),
            &mut pool,
            0,
            events.clone(),
        );
        let o_smp = sampler.process_buffer(b_smp, block, &mut pool, &ctx);
        smp_audio.extend_from_slice(o_smp.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o_smp.return_to_pool(&mut pool);

        let b_hwl = make_midi_in_batch(
            howler.create_input_batch(&mut pool),
            &mut pool,
            howler_midi_port,
            events,
        );
        let o_hwl = howler.process_buffer(b_hwl, block, &mut pool, &ctx);
        hwl_audio.extend_from_slice(o_hwl.get(0).and_then(DataValue::as_audio).unwrap().as_raw());
        o_hwl.return_to_pool(&mut pool);

        pos += block;
    }

    assert!(
        total_note_ons >= 7,
        "4x ratchet + 3 consecutive hits must emit >= 7 NoteOns, got {total_note_ons}"
    );

    // Every ratchet quarter inside step 0 (`1500` samples each) AND steps 1..3 must carry active energy.
    let windows = [
        (300, 1200, "ratchet 0"),
        (1800, 2700, "ratchet 1"),
        (3300, 4200, "ratchet 2"),
        (4800, 5700, "ratchet 3"),
        (6400, 11_000, "step 1"),
        (12_400, 17_000, "step 2"),
        (18_400, 23_000, "step 3"),
    ];
    for (name, buf) in [
        ("Wavetable", &wt_audio),
        ("Additive", &add_audio),
        ("Sampler", &smp_audio),
        ("Howler", &hwl_audio),
    ] {
        for &(lo, hi, label) in &windows {
            let win_rms = rms_of(&buf[lo..hi]);
            assert!(
                win_rms > 0.005,
                "{name} dropped hit on {label} [{lo}..{hi}]: rms={win_rms:.6}"
            );
        }
    }
}
