use alloc::{sync::Arc, vec::Vec};

use super::*;
use crate::{
    data_model::{SampleInfo, Storage},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBufferPool, DataBatch, DataValue, DebugStorage, GraphMessage, GraphNode, LoopMode,
    },
};

struct VecStorage {
    data: Vec<u8>,
}

impl Storage for VecStorage {
    fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
        if offset >= self.data.len() {
            return 0;
        }
        let n = buf.len().min(self.data.len() - offset);
        buf[..n].copy_from_slice(&self.data[offset..offset + n]);
        n
    }

    fn write(&mut self, offset: usize, buf: &[u8]) -> usize {
        if offset >= self.data.len() {
            return 0;
        }
        let n = buf.len().min(self.data.len() - offset);
        self.data[offset..offset + n].copy_from_slice(&buf[..n]);
        n
    }

    fn size(&self) -> usize {
        self.data.len()
    }
}

fn build_pcm_storage(
    frames: usize,
    channels: u8,
    sr: u32,
    freq_hz: f32,
) -> (Arc<spin::Mutex<dyn Storage>>, SampleInfo) {
    let mut raw = Vec::with_capacity(frames * usize::from(channels) * 2);
    for f in 0..frames {
        let phase = core::f32::consts::TAU * freq_hz * (f as f32) / (sr as f32);
        let sample = (libm::sinf(phase) * 20_000.0) as i16;
        for _ in 0..channels {
            raw.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let info = SampleInfo {
        data_offset: 0,
        data_length: raw.len() as u32,
        sample_rate: sr,
        num_samples: frames as u32,
        channels,
        bit_depth: 16,
        flags: 0,
    };
    let storage: Arc<spin::Mutex<dyn Storage>> =
        Arc::new(spin::Mutex::new(VecStorage { data: raw }));
    (storage, info)
}

fn goertzel_power(signal: &[f32], freq_hz: f32, sr: f32) -> f64 {
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sr);
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for (i, &x) in signal.iter().enumerate() {
        let w =
            0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) / (signal.len().max(1) as f64)).cos();
        let s = f64::from(x) * w + coeff * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(1e-30)
}

fn make_ram_zone(root_note: u8, note_range: (u8, u8), val: f32, frames: usize) -> SampleZone {
    SampleZone {
        data: SampleData::Ram(Arc::new(alloc::vec![val; frames])),
        channels: 1,
        sample_rate: 44_100.0,
        root_note,
        note_range,
        ..SampleZone::default()
    }
}

#[test]
fn test_disk_stream_small_2048_queue_no_dropout() {
    const SR: u32 = 44_100;
    const TOTAL_FRAMES: usize = 24_000;
    const BLOCK_FRAMES: usize = 256;
    const SMALL_QUEUE_SAMPLES: usize = 2_048;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let (storage, info) = build_pcm_storage(TOTAL_FRAMES, 2, SR, 440.0);
    let mut node = SamplerNode::new(4);
    node.use_thread = false;
    node.attack = 0.0;
    node.release = 0.05;
    node.activate_impl(f64::from(SR), BLOCK_FRAMES);
    node.handle_message_impl(GraphMessage::SetStorage(DebugStorage(storage)));
    node.handle_message_impl(GraphMessage::LoadStreamingSample { note: 36, info });
    // Shrink AFTER LoadStreamingSample (whose ensure_streaming_buffers expands to VOICE_QUEUE_CAPACITY)
    // to match RP2350 no_std 2,048-sample ring/cache size.
    if let Some(backend) = node.backend.as_mut() {
        for i in 0..crate::modules::sampler::constants::MAX_STREAM_VOICES {
            let (tx, rx) = rtrb::RingBuffer::new(SMALL_QUEUE_SAMPLES);
            backend.voice_tx[i] = crate::graph::SendProducer(tx);
            node.voice_rxs[i] = Some(crate::modules::sampler::types::SyncConsumer(rx));
        }
    }
    for v in &mut node.voices {
        v.rolling_cache = alloc::vec![0.0; SMALL_QUEUE_SAMPLES];
    }

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR as f32, 2, 0);

    let mut midi = pool.get_midi_buffer();
    midi.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 1.0,
        },
    });
    let mut silent_blocks = 0usize;
    let total_blocks = (TOTAL_FRAMES / BLOCK_FRAMES) - 4;
    for b in 0..total_blocks {
        let mut batch = DataBatch::default();
        if b == 0 {
            batch.push(DataValue::Midi(midi.clone()));
            pool.return_midi_buffer(midi.clone());
        }
        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();
        let rms = (raw
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / raw.len() as f64)
            .sqrt() as f32;
        if b >= 2 && rms < 0.05 {
            silent_blocks += 1;
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert_eq!(
        silent_blocks, 0,
        "2048-sample rolling cache dropped out on {silent_blocks}/{total_blocks} blocks"
    );
}

#[test]
fn test_disk_stream_mono_440hz_plays_at_440hz() {
    const SR: u32 = 44_100;
    const TOTAL_FRAMES: usize = 8_192;
    const BLOCK_FRAMES: usize = 256;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let (storage, info) = build_pcm_storage(TOTAL_FRAMES, 1, SR, 440.0);
    let mut node = SamplerNode::new(4);
    node.use_thread = false;
    node.attack = 0.0;
    node.activate_impl(f64::from(SR), BLOCK_FRAMES);
    node.handle_message_impl(GraphMessage::SetStorage(DebugStorage(storage)));
    node.handle_message_impl(GraphMessage::LoadStreamingSample { note: 60, info });
    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 60,
        velocity: 1.0,
    });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR as f32, 1, 0);
    let mut captured = Vec::new();
    for _ in 0..16 {
        let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        captured.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    let steady = &captured[512..];
    let p440 = goertzel_power(steady, 440.0, SR as f32);
    let p220 = goertzel_power(steady, 220.0, SR as f32);
    assert!(
        p440 > p220 * 20.0,
        "mono streamed 440 Hz sine must peak at 440 Hz (not half-speed 220 Hz): p440={p440:.2}, p220={p220:.2}"
    );
}

#[test]
fn test_disk_stream_hard_stop_releases_stream_and_retriggers_cleanly() {
    const SR: u32 = 44_100;
    const TOTAL_FRAMES: usize = 16_384;
    const BLOCK_FRAMES: usize = 256;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let (storage, info) = build_pcm_storage(TOTAL_FRAMES, 2, SR, 440.0);
    let mut node = SamplerNode::new(4);
    node.use_thread = false;
    node.attack = 0.0;
    node.activate_impl(f64::from(SR), BLOCK_FRAMES);
    node.handle_message_impl(GraphMessage::SetStorage(DebugStorage(storage)));
    node.handle_message_impl(GraphMessage::LoadStreamingSample { note: 36, info });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR as f32, 2, 0);
    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 36,
        velocity: 1.0,
    });
    for _ in 0..4 {
        let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }
    node.handle_message_impl(GraphMessage::HardStop);
    assert!(
        node.voices.iter().all(|v| v.stream_idx.is_none()),
        "HardStop must clear stream_idx on all voices"
    );
    if let Some(backend) = node.backend.as_mut() {
        backend.tick();
        assert!(
            backend.active_voices.iter().all(|v| !v.0),
            "HardStop must send StreamCommand::StopVoice to clear DiskStreamerBackend::active_voices"
        );
    }

    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 36,
        velocity: 1.0,
    });
    let mut retrigger_peak = 0.0_f32;
    for _ in 0..4 {
        let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        for &s in out[0].as_audio().expect("audio").as_raw() {
            retrigger_peak = retrigger_peak.max(s.abs());
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert!(
        retrigger_peak > 0.2,
        "Retrigger after HardStop must produce audible audio, got peak={retrigger_peak}"
    );
}

#[test]
fn test_mpe_channel_aware_note_off_preserves_overlapping_ratchet() {
    let mut node = SamplerNode::new(8);
    node.attack = 0.0;
    node.release = 0.01;
    node.zones.push(make_ram_zone(60, (60, 60), 0.5, 44_100));

    let events_1 = [TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 60,
            velocity: 1.0,
        },
    }];
    node.handle_midi_events_block(&events_1);
    assert_eq!(node.active_voices_impl(), 1);

    // Same-sample ratchet handoff: NoteOn on channel 2, NoteOff on channel 1 at timing=0.
    let handoff = [
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 2,
                note: 60,
                velocity: 1.0,
            },
        },
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 1,
                note: 60,
                velocity: 0.0,
            },
        },
    ];
    node.handle_midi_events_block(&handoff);
    let non_released_count = node
        .voices
        .iter()
        .filter(|v| v.playing && v.env.state != crate::dsp::EnvelopeState::Release)
        .count();
    assert_eq!(
        non_released_count, 1,
        "NoteOff(ch=1, note=60) must only release channel 1, keeping channel 2 ratchet voice active"
    );
}

#[test]
fn test_cc74_cutoff_override_persists_across_blocks() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.cutoff = 1.0;
    node.zones.push(make_ram_zone(60, (60, 60), 0.5, 44_100));
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);

    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 74,
            value: 0.08,
        },
    });
    for _ in 0..4 {
        let out = node.process_buffer(DataBatch::default(), 256, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }
    assert!(
        (node.cutoff_smoother.target - 0.08).abs() < 1e-4,
        "CC 74 cutoff target must persist across subsequent blocks, got {}",
        node.cutoff_smoother.target
    );

    node.set_parameter("cutoff", DataValue::Control(1.0));
    let out = node.process_buffer(DataBatch::default(), 256, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    assert!(
        (node.cutoff_smoother.target - 1.0).abs() < 1e-4,
        "explicit set_parameter(\"cutoff\", 1.0) must clear CC 74 override, got {}",
        node.cutoff_smoother.target
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}
#[test]
fn test_toggle_reverse_maps_gm_drum_pad_indices() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_ram_zone(36, (36, 36), 0.1, 100)); // pad 0: Kick
    node.zones.push(make_ram_zone(38, (38, 38), 0.2, 100)); // pad 1: Snare
    node.zones.push(make_ram_zone(42, (42, 42), 0.3, 100)); // pad 2: Closed Hat

    node.handle_message_impl(GraphMessage::ToggleReverse(2));
    assert_eq!(
        node.zones[1].loop_mode,
        LoopMode::Off,
        "ToggleReverse(2) must NOT reverse pad 1 (note 38)"
    );
    assert_eq!(
        node.zones[2].loop_mode,
        LoopMode::Reverse,
        "ToggleReverse(2) MUST reverse pad 2 (GM note 42)"
    );
}

#[test]
fn test_sampler_tuning_a4_432_hz_shifts_root_pitch() {
    let mut node = SamplerNode::new(4);
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    let kbm_432 = "12\n0\n127\n60\n69\n432.0\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";
    node.handle_message_impl(GraphMessage::LoadScl {
        data: scl.as_bytes().to_vec(),
    });
    node.handle_message_impl(GraphMessage::LoadKbm {
        data: kbm_432.as_bytes().to_vec(),
    });
    node.zones.push(make_ram_zone(60, (0, 127), 0.5, 1000));
    node.trigger_voice(60, 1.0, 0);

    let vocoder_done = [false; 64];
    let mut factors = [1.0_f32; 64];
    node.calculate_voice_pitch_factors(0.0, &vocoder_done, &mut factors);
    let expected = 432.0_f32 / 440.0_f32;
    let voice_idx = node.last_triggered_voice_idx.expect("voice triggered");
    assert!(
        (factors[voice_idx] - expected).abs() < 0.002,
        "A4=432 Hz tuning on root_note=60 must yield ratio {expected:.6} (-31.77 ct), got {:.6}",
        factors[voice_idx]
    );
}

#[test]
fn test_sampler_slice_root_note_targets_specific_pad_and_clear_restores_zones() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.zones.push(make_ram_zone(36, (36, 36), 0.2, 4_096));
    node.zones.push(make_ram_zone(42, (42, 42), 0.8, 4_096));
    assert!(node.set_parameter_impl("slice_root_note", DataValue::Control(42.0)));
    assert_eq!(node.state.slice_root_note, Some(42));
    assert_eq!(
        node.get_parameter_impl("slice_root_note"),
        Some(DataValue::Control(42.0))
    );
    node.handle_message_impl(GraphMessage::SetSlices {
        slices: alloc::vec![(0.0, 0.5), (0.5, 1.0)],
    });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    node.trigger_voice(36, 1.0, 0);
    let voice_idx = node.last_triggered_voice_idx.expect("slice voice active");
    assert_eq!(
        node.voices[voice_idx].zone.as_ref().map(|z| z.root_note),
        Some(42),
        "slice_root_note=42 must route slice trigger 36 to pad 42, not pad 36"
    );
    let out = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
    out.return_to_pool(&mut pool);

    node.handle_message_impl(GraphMessage::ClearSlices);
    node.handle_message_impl(GraphMessage::HardStop);
    node.trigger_voice(36, 1.0, 0);
    let post_idx = node.last_triggered_voice_idx.expect("normal pad 36 voice");
    assert_eq!(
        node.voices[post_idx].zone.as_ref().map(|z| z.root_note),
        Some(36),
        "ClearSlices must restore normal multi-pad zone 36 trigger"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}
#[test]
fn test_toggle_reverse_empty_pad_2_does_not_affect_pad_1() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_ram_zone(36, (36, 36), 0.1, 100)); // pad 0: Kick (36)
    node.zones.push(make_ram_zone(38, (38, 38), 0.2, 100)); // pad 1: Snare (38)
    // Pad 2 (GM note 42) intentionally NOT loaded.
    node.handle_message_impl(GraphMessage::ToggleReverse(2));
    assert_eq!(
        node.zones[1].loop_mode,
        LoopMode::Off,
        "ToggleReverse(2) with empty pad 2 must NOT toggle pad 1 (note 38)"
    );
}

#[test]
fn test_mpe_4x_same_sample_ratchet_keeps_all_hits_audible() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(8);
    node.zones.push(make_ram_zone(60, (0, 127), 0.5, 44_100));
    node.release = 0.001;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);

    // 4x overlapping ratchets cycling round-robin MPE channels 1..=4, each NoteOff releasing
    // the previous channel at the exact same sample where the next channel starts.
    node.trigger_voice_on_channel(1, 60, 1.0, 0);
    for step in 1u8..4 {
        let prev_ch = step;
        let next_ch = step + 1;
        node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: next_ch,
                note: 60,
                velocity: 1.0,
            },
        });
        node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOff {
                channel: prev_ch,
                note: 60,
                velocity: 0.0,
            },
        });
        let out = node.process_buffer(DataBatch::default(), 128, &mut pool, &ctx);
        let peak = out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .iter()
            .fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.1, "ratchet hit {step} dropped out (peak={peak})");
        let sustaining_next = node
            .voices
            .iter()
            .filter(|v| {
                v.playing
                    && v.channel == next_ch
                    && v.env.state != crate::dsp::EnvelopeState::Release
            })
            .count();
        assert_eq!(
            sustaining_next, 1,
            "channel {next_ch} ratchet voice must remain sustaining after channel {prev_ch} NoteOff"
        );
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}
#[test]
fn test_sfz_group_off_by_chokes_open_hat_voice() {
    use crate::modules::sampler::types::SampleZoneArticulation;

    let mut node = SamplerNode::new(4);
    let open_hat = make_ram_zone(46, (46, 46), 0.7, 4_096);
    let closed_hat = make_ram_zone(42, (42, 42), 0.7, 4_096);
    node.push_zone_with_articulation(
        open_hat,
        SampleZoneArticulation {
            exclusive_group: Some(1),
            off_by: Some(2),
            ..SampleZoneArticulation::default()
        },
    );
    node.push_zone_with_articulation(
        closed_hat,
        SampleZoneArticulation {
            exclusive_group: Some(2),
            off_by: None,
            ..SampleZoneArticulation::default()
        },
    );

    node.trigger_voice(46, 1.0, 0);
    let open_idx = node.last_triggered_voice_idx.expect("open hat triggered");
    assert_eq!(node.voices[open_idx].off_by, Some(2));
    assert_ne!(
        node.voices[open_idx].env.state,
        crate::dsp::EnvelopeState::Release
    );

    // Closed hat in group 2 must choke open hat (`off_by == Some(2)`).
    node.trigger_voice(42, 1.0, 0);
    assert_eq!(
        node.voices[open_idx].env.state,
        crate::dsp::EnvelopeState::Release,
        "group 2 trigger must choke sustaining voice with off_by=Some(2)"
    );
}

#[test]
fn test_disk_stream_long_stereo_exceeding_std_queue_capacity_no_dropout() {
    use crate::modules::sampler::constants::VOICE_QUEUE_CAPACITY;
    // 280,144 stereo frames = 560,288 interleaved samples (> std 524,288-sample VOICE_QUEUE_CAPACITY).
    const SR: u32 = 44_100;
    const BLOCK_FRAMES: usize = 1024;
    const LONG_FRAMES: usize = (VOICE_QUEUE_CAPACITY / 2) + 18_000;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let (storage, info) = build_pcm_storage(LONG_FRAMES, 2, SR, 440.0);
    let mut node = SamplerNode::new(4);
    node.use_thread = false;
    node.attack = 0.0;
    node.release = 0.05;
    node.activate_impl(f64::from(SR), BLOCK_FRAMES);
    node.handle_message_impl(GraphMessage::SetStorage(DebugStorage(storage)));
    node.handle_message_impl(GraphMessage::LoadStreamingSample { note: 60, info });
    node.trigger_voice(60, 1.0, 0);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR as f32, 2, 0);
    let blocks_to_run = (LONG_FRAMES - 2_048) / BLOCK_FRAMES;
    let mut silent_blocks = 0usize;
    for _ in 0..blocks_to_run {
        let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        let peak = out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .iter()
            .fold(0.0_f32, |m, &s| m.max(s.abs()));
        if peak < 0.05 {
            silent_blocks += 1;
        }
        out.return_to_pool(&mut pool);
    }
    assert_eq!(
        silent_blocks, 0,
        "long stereo stream ({LONG_FRAMES} frames > VOICE_QUEUE_CAPACITY/2) dropped out on {silent_blocks}/{blocks_to_run} blocks"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_toggle_reverse_chromatic_16_pad_kit_maps_sequentially() {
    const CHROMATIC_BASE: u8 = 36;
    const PAD_COUNT: usize = 16;

    let mut node = SamplerNode::new(4);
    for pad in 0..PAD_COUNT {
        let note = CHROMATIC_BASE + (pad as u8);
        node.zones
            .push(make_ram_zone(note, (note, note), 0.25, 128));
    }

    // Pad 1 MUST reverse note 37 (NOT GM_DRUM_NOTES[1] = 38 / pad 2), and every other pad
    // `0..16` must map strictly to `36 + pad` without cross-pad collisions.
    for pad in 0..PAD_COUNT {
        node.handle_message_impl(GraphMessage::ToggleReverse(pad));
        for (idx, zone) in node.zones.iter().enumerate() {
            let expected = if idx == pad {
                LoopMode::Reverse
            } else {
                LoopMode::Off
            };
            assert_eq!(
                zone.loop_mode, expected,
                "chromatic kit ToggleReverse({pad}): expected zone {idx} (note {}) to be {expected:?}",
                zone.root_note
            );
        }
        node.handle_message_impl(GraphMessage::ToggleReverse(pad));
        assert_eq!(
            node.zones[pad].loop_mode,
            LoopMode::Off,
            "chromatic kit second ToggleReverse({pad}) must restore LoopMode::Off"
        );
    }
}

#[test]
fn test_toggle_reverse_full_gm_drum_kit_maps_gm_notes() {
    use crate::modules::sampler::constants::GM_DRUM_NOTES;

    let mut node = SamplerNode::new(4);
    for &note in &GM_DRUM_NOTES {
        node.zones
            .push(make_ram_zone(note, (note, note), 0.25, 128));
    }

    for (pad, &expected_note) in GM_DRUM_NOTES.iter().enumerate() {
        node.handle_message_impl(GraphMessage::ToggleReverse(pad));
        for (idx, zone) in node.zones.iter().enumerate() {
            let expected = if idx == pad {
                LoopMode::Reverse
            } else {
                LoopMode::Off
            };
            assert_eq!(
                zone.loop_mode, expected,
                "GM kit ToggleReverse({pad}) (note {expected_note}): zone {idx} (note {}) mismatch",
                zone.root_note
            );
        }
        node.handle_message_impl(GraphMessage::ToggleReverse(pad));
        assert_eq!(
            node.zones[pad].loop_mode,
            LoopMode::Off,
            "GM kit second ToggleReverse({pad}) must restore LoopMode::Off"
        );
    }
}

#[test]
fn test_toggle_reverse_sparse_chromatic_kit_missing_pad_is_noop() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_ram_zone(36, (36, 36), 0.1, 100)); // pad 0
    node.zones.push(make_ram_zone(37, (37, 37), 0.2, 100)); // pad 1 (chromatic non-GM)
    node.zones.push(make_ram_zone(39, (39, 39), 0.3, 100)); // pad 3

    // Pad 2 (`36 + 2 = 38`) is absent; must leave every loaded zone untouched.
    node.handle_message_impl(GraphMessage::ToggleReverse(2));
    for zone in &node.zones {
        assert_eq!(
            zone.loop_mode,
            LoopMode::Off,
            "missing chromatic pad 2 must leave note {} untouched",
            zone.root_note
        );
    }
}
