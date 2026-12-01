#![cfg(feature = "std")]
#![cfg(feature = "super-nodes")]

use std::{sync::Arc, vec::Vec};

use spin::Mutex;
use tonband::{
    commands::AudioCommand,
    data_model::{SampleInfo, storage::Storage},
    graph::{DebugStorage, ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::sampler::SamplerNode,
    offline_renderer::OfflineRenderContext,
};

#[derive(Debug)]
pub struct MemStore {
    buffer: Vec<u8>,
}

impl Storage for MemStore {
    fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
        let end = (offset + buf.len()).min(self.buffer.len());
        println!(
            "DEBUG: MemStore::read offset={}, len={}, buffer_len={}",
            offset,
            buf.len(),
            self.buffer.len()
        );
        if offset < end {
            let limit = end - offset;
            buf[..limit].copy_from_slice(&self.buffer[offset..end]);
            println!(
                "DEBUG: MemStore::read read {} bytes: {:?}",
                limit,
                &buf[..limit.min(8)]
            );
            limit
        } else {
            println!("DEBUG: MemStore::read read 0 bytes (offset >= end)");
            0
        }
    }

    fn write(&mut self, offset: usize, buf: &[u8]) -> usize {
        let end = offset + buf.len();
        if end > self.buffer.len() {
            self.buffer.resize(end, 0);
        }
        self.buffer[offset..end].copy_from_slice(buf);
        buf.len()
    }

    fn size(&self) -> usize {
        self.buffer.len()
    }
}

#[test]
#[cfg(feature = "time-stretch")]
fn test_unified_sampler_streaming_with_time_stretch() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    let sampler_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            std::boxed::Box::new({
                SamplerNode {
                    time_stretch: 1.0,
                    use_thread: false,
                    ..SamplerNode::new(8)
                }
            }),
        ))
        .unwrap();

    let mut storage = MemStore { buffer: Vec::new() };

    // Write fake header and sample info
    storage.write_u32(0, 0);
    let num_samples = 44_100 * 2; // 2 seconds
    let info = SampleInfo {
        data_offset: 1024,
        data_length: u32::try_from(num_samples * 4).unwrap(),
        sample_rate: 44_100,
        num_samples: u32::try_from(num_samples).unwrap(),
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    // Fill audio data with a 440Hz sine wave
    for i in 0..info.num_samples {
        let offset = info.data_offset as usize + i as usize * 4;
        let val = (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 16_384.0;
        let val_i16 = val as i16;
        storage.write(offset, &val_i16.to_le_bytes()); // L
        storage.write(offset + 2, &val_i16.to_le_bytes()); // R
    }

    let debug_storage = DebugStorage(Arc::new(Mutex::new(storage)));

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Node(sampler_id)]],
            definitions: Vec::new(),
        })
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .unwrap();

    // 1. Enable time stretch & set storage
    sender
        .send(AudioCommand::UpdateNodeParameter(
            sampler_id,
            "time_stretch".into(),
            tonband::graph::DataValue::Control(1.0),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetStorage(debug_storage),
        ))
        .unwrap();

    // 2. Load streaming sample to pad 12 (note 60)
    // We send LoadStreamingSample to verify the new unified streaming path
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadStreamingSample { note: 60, info },
        ))
        .unwrap();

    // Render 1 frame to flush commands and start background thread
    ctx.render(1.0 / 44_100.0, |_| {});

    // Send a trigger note
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::TriggerPad(12),
        ))
        .unwrap();

    // Render enough audio to see the output, splitting to allow background thread to work
    let mut buf = Vec::new();
    for _ in 0..10 {
        let chunk = ctx.render(4410.0 / 44_100.0, |_| {});
        buf.extend(chunk);
    }

    let mut non_zero = 0;
    for &sample in &buf {
        if sample.abs() > 0.001 {
            non_zero += 1;
        }
    }

    println!("First few samples: {:?}", &buf[0..64]);
    println!("Non-zero samples: {non_zero}");
    assert!(
        non_zero > 0,
        "Unified Sampler failed to stream with time stretch enabled!"
    );
}

#[test]
fn test_unified_sampler_streaming_starts_recording() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    let sampler_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            std::boxed::Box::new({
                SamplerNode {
                    time_stretch: 1.0,
                    use_thread: false,
                    ..SamplerNode::new(8)
                }
            }),
        ))
        .unwrap();

    let storage = MemStore { buffer: Vec::new() };
    let debug_storage = DebugStorage(Arc::new(Mutex::new(storage)));

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Node(sampler_id)]],
            definitions: Vec::new(),
        })
        .unwrap();

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetStorage(debug_storage),
        ))
        .unwrap();

    // Trigger recording to Pad 12
    sender
        .send(AudioCommand::StartRecording { pad: 12 })
        .unwrap();

    ctx.render(512.0 / 44_100.0, |_| {});

    // Test passes if it didn't panic and processed the command
}

#[test]
fn test_sampler_disk_direct_read() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    let sampler_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            std::boxed::Box::new(SamplerNode {
                use_thread: false,
                ..SamplerNode::new(8)
            }),
        ))
        .unwrap();

    let mut storage = MemStore { buffer: Vec::new() };
    storage.write_u32(0, 0);
    let num_samples = 1024;
    let info = SampleInfo {
        data_offset: 1024,
        data_length: u32::try_from(num_samples * 4).unwrap(),
        sample_rate: 44_100,
        num_samples: u32::try_from(num_samples).unwrap(),
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    for i in 0..info.num_samples {
        let offset = info.data_offset as usize + i as usize * 4;
        storage.write(offset, &32767i16.to_le_bytes()); // L
        storage.write(offset + 2, &32767i16.to_le_bytes()); // R
    }

    let debug_storage = DebugStorage(Arc::new(Mutex::new(storage)));

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Node(sampler_id)]],
            definitions: Vec::new(),
        })
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .unwrap();

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetStorage(debug_storage),
        ))
        .unwrap();

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadStreamingSample { note: 60, info },
        ))
        .unwrap();

    // Render 1 frame to flush commands and start background thread
    ctx.render(1.0 / 44_100.0, |_| {});

    // Wait for the background DiskStreamer thread to spool up
    std::thread::sleep(std::time::Duration::from_secs(5));

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::TriggerPad(12),
        ))
        .unwrap();

    let buf = ctx.render(512.0 / 44_100.0, |_| {});

    let mut non_zero = 0;
    for &sample in &buf {
        if sample.abs() > 0.5 {
            non_zero += 1;
        }
    }

    assert!(non_zero > 0, "Direct read failed to produce audio!");
}

#[test]
fn test_sampler_streaming_cache_hit() {
    let mut node = SamplerNode {
        use_thread: false,
        ..SamplerNode::new(8)
    };
    let mut pool = tonband::graph::AudioBufferPool::new();
    let context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);

    let info = SampleInfo {
        data_offset: 0,
        data_length: 1024 * 4,
        sample_rate: 44_100,
        num_samples: 1024,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    node.handle_message(GraphMessage::LoadStreamingSample { note: 60, info });

    let voice = &mut node.voices[0];
    voice.playing = true;
    voice.note = 60;
    voice.stream_idx = Some(0);
    voice.rolling_cache.resize(1024, 0.0);
    voice.cache_write_pos = 100;
    voice.attack = Some(0.0);

    voice.rolling_cache[..100].fill(1.0);

    voice.pos = 10.0;

    voice.zone = Some(tonband::modules::sampler::SampleZone {
        layer: 0,
        data: tonband::modules::sampler::SampleData::Disk(info),
        channels: 2,
        sample_rate: 44_100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: tonband::graph::LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    });
    voice.velocity = 1.0;
    voice.layer_gain = 1.0;
    voice.slice_gain = 1.0;
    voice.env.trigger();
    voice.env.current_level = 1.0;
    voice.env.state = tonband::dsp::EnvelopeState::Sustain;

    let inputs = tonband::graph::DataBatch::new(Vec::default());
    let mut outputs = node.process_buffer(inputs, 10, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    let out_val = outputs.get_mut(0).unwrap();
    if let tonband::graph::DataValue::Audio(buf) = out_val {
        let raw = buf.as_raw();
        let mut has_sound = false;
        for val in raw {
            if val.abs() > 0.1 {
                has_sound = true;
                break;
            }
        }
        assert!(has_sound, "Cache hit should produce sound");
    }
}

#[test]
fn test_sampler_loop_modes_disk() {
    let mut node = SamplerNode {
        use_thread: false,
        ..SamplerNode::new(8)
    };
    let mut pool = tonband::graph::AudioBufferPool::new();
    let context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);

    let info = SampleInfo {
        data_offset: 0,
        data_length: 1000 * 4,
        sample_rate: 44_100,
        num_samples: 1000,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    node.handle_message(GraphMessage::LoadStreamingSample { note: 60, info });

    let voice = &mut node.voices[0];
    voice.playing = true;
    voice.note = 60;
    voice.stream_idx = None;

    voice.zone = Some(tonband::modules::sampler::SampleZone {
        layer: 0,
        data: tonband::modules::sampler::SampleData::Disk(info),
        channels: 2,
        sample_rate: 44_100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: tonband::graph::LoopMode::Forward,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    });
    voice.velocity = 1.0;
    voice.layer_gain = 1.0;
    voice.env.trigger();
    voice.env.current_level = 1.0;
    voice.env.state = tonband::dsp::EnvelopeState::Sustain;
    voice.pos = 990.0;

    let mut storage = MemStore { buffer: Vec::new() };
    storage.write(0, &[0; 4000]); // Ensure buffer is big enough
    let debug_storage = DebugStorage(Arc::new(Mutex::new(storage)));
    node.storage = tonband::modules::sampler::StorageWrapper(Some(debug_storage.0.clone()));

    let inputs = tonband::graph::DataBatch::new(Vec::default());
    node.process_buffer(inputs, 20, &mut pool, &context);

    let v = &node.voices[0];
    println!("Loop pos: {}", v.pos);
    assert!(v.pos < 20.0, "Position should have wrapped around");
}

#[test]
fn test_sampler_ladder_filter_drive() {
    let mut node = SamplerNode {
        use_thread: false,
        ..SamplerNode::new(8)
    };
    let mut pool = tonband::graph::AudioBufferPool::new();
    let context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);

    // Set filter to Ladder
    node.filter_type = 4.0;
    node.cutoff = 0.5; // Hz
    node.resonance = 0.707;
    node.drive = 0.0;

    // Setup a voice playing a sine wave or just DC to make it simple
    let voice = &mut node.voices[0];
    voice.playing = true;
    voice.note = 60;
    voice.velocity = 1.0;
    voice.layer_gain = 1.0;
    voice.slice_gain = 1.0;
    voice.env.trigger();
    voice.env.current_level = 1.0;
    voice.env.state = tonband::dsp::EnvelopeState::Sustain;
    voice.stream_idx = Some(0);

    // Fill rolling cache with full amplitude signal to trigger saturation
    voice.rolling_cache.resize(1024, 0.0);
    voice.rolling_cache[..1024].fill(1.0); // DC signal at max amplitude
    voice.cache_write_pos = 1024;
    voice.pos = 0.0;

    // We need a zone to avoid falling back to silence
    let info = tonband::data_model::SampleInfo {
        data_offset: 0,
        data_length: 1024 * 4,
        sample_rate: 44_100,
        num_samples: 1024,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };
    voice.zone = Some(tonband::modules::sampler::SampleZone {
        layer: 0,
        data: tonband::modules::sampler::SampleData::Disk(info),
        channels: 2,
        sample_rate: 44_100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: tonband::graph::LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    });

    let inputs = tonband::graph::DataBatch::new(Vec::default());

    // Process with drive = 0.0
    let mut outputs_no_drive = node.process_buffer(inputs, 100, &mut pool, &context);

    // Reset voice position for fair comparison
    let voice = &mut node.voices[0];
    voice.pos = 0.0;
    voice.env.trigger();
    voice.env.current_level = 1.0;
    voice.env.state = tonband::dsp::EnvelopeState::Sustain;

    // Process with drive = 1.0
    node.drive = 1.0;
    let inputs = tonband::graph::DataBatch::new(Vec::default());
    let mut outputs_drive = node.process_buffer(inputs, 100, &mut pool, &context);

    // Get output buffers
    let out_no_drive = outputs_no_drive.remove(0);
    let out_drive = outputs_drive.remove(0);

    if let (
        tonband::graph::DataValue::Audio(buf_no_drive),
        tonband::graph::DataValue::Audio(buf_drive),
    ) = (out_no_drive, out_drive)
    {
        let raw_no_drive = buf_no_drive.as_raw();
        let raw_drive = buf_drive.as_raw();

        println!("No drive first samples: {:?}", &raw_no_drive[0..10]);
        println!("Drive first samples: {:?}", &raw_drive[0..10]);

        // Verify that they are different
        let mut different = false;
        for i in 0..raw_no_drive.len() {
            if (raw_no_drive[i] - raw_drive[i]).abs() > 0.001 {
                different = true;
                break;
            }
        }
        assert!(different, "Drive should change the output signal!");
    } else {
        panic!("Output is not audio!");
    }
}
