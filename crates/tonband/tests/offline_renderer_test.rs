#![cfg(all(feature = "std", feature = "all_modules"))]

use std::{cell::RefCell, rc::Rc};

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId},
    io::{AudioIoError, AudioSeek, AudioWrite, SeekFrom},
    modules::{audio_clip::AudioClipNode, oscillator::OscillatorNode},
    offline_renderer::{OfflineRenderContext, OfflineRenderMode},
};

#[test]
fn test_offline_renderer_init() {
    let context = OfflineRenderContext::new(44_100.0, 2);
    assert!((context.state.sample_rate - 44_100.0).abs() < f64::EPSILON);
    assert_eq!(context.state.hardware_channels, 2);
    assert_eq!(context.render_mode, OfflineRenderMode::Normal);
}

#[test]
fn test_offline_render_basic() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let mut progress_called = false;
    let samples = context.render(0.1, |progress| {
        progress_called = true;
        assert!((0.0..=1.0).contains(&progress));
    });

    // 0.1 seconds at 44100Hz = 4410 samples
    // 2 channels = 8820 floats
    assert_eq!(samples.len(), 8820);
    assert!(progress_called);
}

#[test]
fn test_offline_command_sender() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let osc_id = NodeId::new();

    let sender = context.command_sender();
    let out_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            out_id,
            Box::new(tonband::modules::output::OutputNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: osc_id,
                source_port: 0,
                target: out_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(out_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Render a small block
    let samples = context.render(0.01, |_| {});

    // Verify we got some non-zero samples, meaning the commands were processed
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_sample > 0.0,
        "Audio should be generated after spawning oscillator via command"
    );
}

#[test]
fn test_offline_render_bounce_in_place() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let osc1 = NodeId::new();
    let osc2 = NodeId::new();
    let out_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            osc1,
            Box::new(tonband::modules::oscillator::OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc2,
            Box::new(tonband::modules::oscillator::OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            out_id,
            Box::new(tonband::modules::output::OutputNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: osc1,
                    source_port: 0,
                    target: osc2,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: osc2,
                    source_port: 0,
                    target: out_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc1)],
                vec![ExecutionUnit::Node(osc2)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(out_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Render a bit to ensure it's running
    context.render(0.01, |_| {});

    // Now switch to bounce mode for osc1
    let mut bounce_context = context.with_bounce_mode(osc1);

    assert_eq!(
        bounce_context.render_mode,
        OfflineRenderMode::BounceInPlace(osc1)
    );

    let samples = bounce_context.render(0.01, |_| {});

    // Verify we got some non-zero samples
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_sample > 0.0,
        "Bounce render should have non-zero samples from DC node"
    );
}

struct TestWriter {
    data: Rc<RefCell<Vec<u8>>>,
    pos: u64,
}

impl AudioWrite for TestWriter {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        let mut data = self.data.borrow_mut();
        let pos = usize::try_from(self.pos).unwrap();
        if pos < data.len() {
            let available = data.len() - pos;
            let to_write = buf.len().min(available);
            data[pos..pos + to_write].copy_from_slice(&buf[..to_write]);
            self.pos += to_write as u64;
            if to_write < buf.len() {
                data.extend_from_slice(&buf[to_write..]);
                self.pos += (buf.len() - to_write) as u64;
            }
        } else {
            data.extend_from_slice(buf);
            self.pos += buf.len() as u64;
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> Result<(), AudioIoError> {
        Ok(())
    }
}

impl AudioSeek for TestWriter {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        let data = self.data.borrow();
        let new_pos = match pos {
            SeekFrom::Start(p) => i64::try_from(p).expect("seek offset fits in i64"),
            SeekFrom::End(p) => i64::try_from(data.len())
                .expect("buffer length fits in i64")
                .saturating_add(p),
            SeekFrom::Current(p) => i64::try_from(self.pos)
                .expect("cursor position fits in i64")
                .saturating_add(p),
        };
        if new_pos < 0 {
            return Err(tonband::io::AudioIoError::Custom("Negative seek position"));
        }
        // NOLINT: `new_pos` is guaranteed non-negative by the check above, so the conversion never fails; 0 is a safe fallback.
        self.pos = u64::try_from(new_pos).unwrap_or(0);
        Ok(self.pos)
    }
}

#[test]
fn test_offline_render_to_writer() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let data = Rc::new(RefCell::new(Vec::new()));
    let writer = TestWriter {
        data: data.clone(),
        pos: 0,
    };

    let result = context.render_to_writer_with_progress(
        writer,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Wav,
            bit_depth: tonband::io::BitDepth::Pcm16,
            dither_type: tonband::io::DitherType::Tpdf,
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());

    let inner_vec = data.borrow();
    assert_eq!(inner_vec.len(), 17_684);

    // Check RIFF header
    assert_eq!(&inner_vec[0..4], b"RIFF");
    assert_eq!(&inner_vec[8..12], b"WAVE");
}

#[test]
fn test_offline_render_formats() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);

    // Test FLAC
    let data_flac = Rc::new(RefCell::new(Vec::new()));
    let writer_flac = TestWriter {
        data: data_flac.clone(),
        pos: 0,
    };
    let result = context.render_to_writer_with_progress(
        writer_flac,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Flac,
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());
    assert_ne!(data_flac.borrow().len(), 0);
    assert_eq!(&data_flac.borrow()[0..4], b"fLaC");

    // Test OGG
    let data_ogg = Rc::new(RefCell::new(Vec::new()));
    let writer_ogg = TestWriter {
        data: data_ogg.clone(),
        pos: 0,
    };
    let result = context.render_to_writer_with_progress(
        writer_ogg,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Ogg,
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());
    assert_ne!(data_ogg.borrow().len(), 0);
    assert_eq!(&data_ogg.borrow()[0..4], b"OggS");
}

#[test]
#[cfg(feature = "mp3-lame")]
fn test_offline_render_mp3() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let data_mp3 = Rc::new(RefCell::new(Vec::new()));
    let writer_mp3 = TestWriter {
        data: data_mp3.clone(),
        pos: 0,
    };
    let result = context.render_to_writer_with_progress(
        writer_mp3,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Mp3,
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());
    assert_ne!(data_mp3.borrow().len(), 0);
    // Basic sanity check, mp3 frames often start with 0xFF 0xFB or ID3
    // but here we just check it wrote *something*.
}

#[test]
fn test_offline_render_sample_rate_conversion() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let data = Rc::new(RefCell::new(Vec::new()));
    let writer = TestWriter {
        data: data.clone(),
        pos: 0,
    };

    let result = context.render_to_writer_with_progress(
        writer,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Wav,
            sample_rate: Some(48_000), // convert 44.1 to 48k
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());

    let inner_vec = data.borrow();
    // Resampled to 48k should produce more data than the 44.1k version
    assert!(inner_vec.len() > 17_684);
    assert_eq!(&inner_vec[0..4], b"RIFF");
}

#[test]
fn test_offline_render_selection() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let data = Rc::new(RefCell::new(Vec::new()));
    let writer = TestWriter { data, pos: 0 };

    context.state.transport.playing = true;
    let result = context.render_to_writer_with_progress(
        writer,
        0.1,
        tonband::io::ExportOptions {
            format: tonband::io::ExportFormat::Wav,
            start_seconds: 1.0,
            ..Default::default()
        },
        |_| {},
    );
    assert!(result.is_ok());

    // Verify transport position was updated (44_100 + 4410 = 48_510).
    assert_eq!(context.state.transport.position_samples, 48_510);
}

#[test]
fn test_offline_render_isolation() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let osc1 = NodeId::new();
    let osc2 = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            osc1,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc2,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: osc1,
                source_port: 0,
                target: osc2,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc1)],
                vec![ExecutionUnit::Node(osc2)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Render a bit to ensure it's running and topology is updated
    context.render(0.01, |_| {});

    // Now switch to bounce mode for osc1
    let mut bounce_context = context.with_bounce_mode(osc1);

    // Render to trigger active nodes calculation
    bounce_context.render(0.01, |_| {});

    // Verify active nodes
    let active_nodes = bounce_context.state.active_nodes.as_ref().unwrap();
    let dense_osc1 = bounce_context.state.node_id_to_dense.get(&osc1).unwrap();
    let dense_osc2 = bounce_context.state.node_id_to_dense.get(&osc2).unwrap();

    assert!(active_nodes[*dense_osc1]);
    assert!(
        !active_nodes[*dense_osc2],
        "osc2 should not be active when bouncing osc1"
    );
}

#[test]
fn test_smart_freezing_prototype() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let osc_id = NodeId::new();

    let sender = context.command_sender();
    let out_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            out_id,
            Box::new(tonband::modules::output::OutputNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: osc_id,
                source_port: 0,
                target: out_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(out_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Render 1 second of audio
    let rendered_samples = context.render(1.0, |_| {});

    // Now we simulate freezing by creating an AudioClipNode with the rendered samples
    let mut clip_node = AudioClipNode {
        sample_data: Some(std::sync::Arc::new(rendered_samples.clone())),
        channels: 2,
        sample_rate: 44_100.0,
        length_beats: 4.0,
        ..AudioClipNode::default()
    };
    clip_node.activate_impl(44_100.0, 128);

    let mut clip_ctx = OfflineRenderContext::new(44_100.0, 2);
    let clip_id = NodeId::new();
    let timeline_id = NodeId::new();

    let clip_sender = clip_ctx.command_sender();

    // Spawn Timeline
    let timeline = tonband::modules::timeline::TimelineNode {
        playing: 1.0,
        bpm: 120.0,
        ..Default::default()
    };

    clip_sender
        .send(AudioCommand::SpawnNode(timeline_id, Box::new(timeline)))
        .unwrap();

    // Spawn Clip
    clip_sender
        .send(AudioCommand::SpawnNode(clip_id, Box::new(clip_node)))
        .unwrap();

    let clip_out_id = NodeId::new();
    clip_sender
        .send(AudioCommand::SpawnNode(
            clip_out_id,
            Box::new(tonband::modules::output::OutputNode::default()),
        ))
        .unwrap();

    // Wire Timeline to Clip, and Clip to Output
    clip_sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: timeline_id,
                    source_port: 0, // position_out
                    target: clip_id,
                    target_port: 0, // position_in
                    feedback: false,
                },
                RenderWire {
                    source: clip_id,
                    source_port: 0, // audio_out
                    target: clip_out_id,
                    target_port: 0, // audio_in
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(timeline_id)],
                vec![ExecutionUnit::Node(clip_id)],
                vec![ExecutionUnit::Node(clip_out_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    clip_sender
        .send(AudioCommand::SetMasterOutput(Some(clip_out_id)))
        .unwrap();
    clip_sender.send(AudioCommand::ForceRebuild).unwrap();

    // Enable transport playback so the timeline node advances
    clip_ctx.state.transport.playing = true;

    let clip_samples = clip_ctx.render(1.0, |_| {});

    // Verify we got some non-zero samples from the clip node
    let max_sample = clip_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_sample > 0.0,
        "AudioClipNode should generate audio from frozen samples when driven by timeline"
    );

    assert_eq!(clip_samples.len(), rendered_samples.len());
}
