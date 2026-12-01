use std::{
    fs::File,
    io::{Seek, Write},
};

use audio_engine::graph::ExecutionUnit;
use rtrb::RingBuffer;
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeId},
    },
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::{
        amplifier::AmplifierNode, midi_input::MidiInputNode, midi_utilities::NoteToFrequencyNode,
        oscillator::OscillatorNode, output::OutputNode,
    },
};

struct SimpleWavWriter {
    file: File,
    data_len: u32,
    sample_rate: u32,
    channels: u16,
}

impl SimpleWavWriter {
    fn new(path: &str, sample_rate: u32, channels: u16) -> std::io::Result<Self> {
        let mut file = File::create(path)?;
        // Write placeholder header
        let header = [0u8; 44];
        file.write_all(&header)?;
        Ok(Self {
            file,
            data_len: 0,
            sample_rate,
            channels,
        })
    }

    fn write_samples(&mut self, samples: &[f32]) -> std::io::Result<()> {
        for &sample in samples {
            // Clip
            let s = sample.clamp(-1.0, 1.0);
            let val = (s * f32::from(i16::MAX)) as i16;
            self.file.write_all(&val.to_le_bytes())?;
            self.data_len += 2;
        }
        Ok(())
    }

    fn finalize(&mut self) -> std::io::Result<()> {
        self.file.seek(std::io::SeekFrom::Start(0))?;

        let file_len = 36 + self.data_len;
        let byte_rate = self.sample_rate * u32::from(self.channels) * 2;
        let block_align = self.channels * 2;

        // RIFF header
        self.file.write_all(b"RIFF")?;
        self.file.write_all(&file_len.to_le_bytes())?;
        self.file.write_all(b"WAVE")?;

        // fmt chunk
        self.file.write_all(b"fmt ")?;
        self.file.write_all(&16u32.to_le_bytes())?; // Chunk size
        self.file.write_all(&1u16.to_le_bytes())?; // PCM
        self.file.write_all(&self.channels.to_le_bytes())?;
        self.file.write_all(&self.sample_rate.to_le_bytes())?;
        self.file.write_all(&byte_rate.to_le_bytes())?;
        self.file.write_all(&block_align.to_le_bytes())?;
        self.file.write_all(&16u16.to_le_bytes())?; // Bits per sample

        // data chunk
        self.file.write_all(b"data")?;
        self.file.write_all(&self.data_len.to_le_bytes())?;

        Ok(())
    }
}

#[test]
fn test_audio_pipeline_and_capture() {
    // 1. Setup Backend
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    let (tx, rx) = crossbeam_channel::unbounded();

    let id_midi = NodeId(uuid::Uuid::new_v4());
    let id_n2f = NodeId(uuid::Uuid::new_v4());
    let id_osc = NodeId(uuid::Uuid::new_v4());
    let id_gain = NodeId(uuid::Uuid::new_v4());
    let id_out = NodeId(uuid::Uuid::new_v4());
    let id_vis = NodeId(uuid::Uuid::new_v4());

    // 2. Setup Nodes and Definitions
    let node_midi = MidiInputNode::default();
    let node_n2f = NoteToFrequencyNode::default();
    let node_osc = OscillatorNode::default();
    let node_gain = AmplifierNode::default();
    let (vis_tx, mut vis_rx) = RingBuffer::new(2048);
    let node_vis = tonarack::modules::visualizer::VisualizerNode::new(Some(vis_tx));
    let node_out = OutputNode::default();

    let definitions = vec![
        (id_midi.into(), node_midi.definition()),
        (id_n2f.into(), node_n2f.definition()),
        (id_osc.into(), node_osc.definition()),
        (id_gain.into(), node_gain.definition()),
        (id_vis.into(), node_vis.definition()),
        (id_out.into(), node_out.definition()),
    ];

    // 2b. Spawn Nodes
    tx.send(AudioCommand::SpawnNode(id_midi.into(), Box::new(node_midi)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_n2f.into(), Box::new(node_n2f)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_osc.into(), Box::new(node_osc)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_gain.into(), Box::new(node_gain)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_vis.into(), Box::new(node_vis)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_out.into(), Box::new(node_out)))
        .unwrap();
    // Force set frequency to 440.0 to ensure sound production
    tx.send(AudioCommand::UpdateParam(
        id_osc.into(),
        "freq".to_string().into(),
        440.0,
    ))
    .unwrap();

    // 3. Connect: Midi -> N2F -> Osc -> Gain -> Vis -> Out
    let wires = vec![
        RenderWire {
            source: id_midi.into(),
            source_port: 1,
            target: id_n2f.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_n2f.into(),
            source_port: 0,
            target: id_osc.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_osc.into(),
            source_port: 0,
            target: id_gain.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_gain.into(),
            source_port: 0,
            target: id_vis.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_vis.into(),
            source_port: 0,
            target: id_out.into(),
            target_port: 0,
            feedback: false,
        },
    ];
    let execution_order = vec![
        ExecutionUnit::Node(id_midi.into()),
        ExecutionUnit::Node(id_n2f.into()),
        ExecutionUnit::Node(id_osc.into()),
        ExecutionUnit::Node(id_gain.into()),
        ExecutionUnit::Node(id_vis.into()),
        ExecutionUnit::Node(id_out.into()),
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![execution_order],
        definitions,
        modulations: std::vec::Vec::new(),
    })
    .unwrap();
    // Set Master Output to Output Node
    tx.send(AudioCommand::SetMasterOutput(Some(id_out.into())))
        .unwrap();

    // 4. Inject MIDI Note
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        }, // C4
    };
    tx.send(AudioCommand::SendNodeMessage(
        id_midi.into(),
        tonarack::audio::graph::GraphMessage::MidiEvent(vec![note_on]),
    ))
    .unwrap();

    // 5. Run Process Loop & Capture in an isolated temporary directory (never pollute repo CWD)
    let tmp_dir = tempfile::tempdir().expect("create tempdir for verify_audio_output");
    let wav_path = tmp_dir.path().join("test_output.wav");
    let mut writer =
        SimpleWavWriter::new(wav_path.to_str().expect("utf-8 temp path"), 44100, 1).unwrap();
    let mut output_buf = vec![0.0; 256];
    let mut max_amp = 0.0f32;
    let mut vis_data_received = false;

    for _ in 0..200 {
        // ~1.1 seconds
        state.process(&mut output_buf, None, &rx);

        // Check amp
        for s in &output_buf {
            max_amp = max_amp.max(s.abs());
        }

        // Check vis
        // Check vis
        while vis_rx.pop().is_ok() {
            vis_data_received = true;
        }

        writer.write_samples(&output_buf).unwrap();
    }

    writer.finalize().unwrap();

    println!("Max Amplitude: {max_amp}");
    assert!(
        max_amp > 0.01,
        "Audio output should be audible (simulated MIDI C4 saw wave)"
    );
    assert!(vis_data_received, "Visualizer should have sent data frame");
    println!("Test Passed. Wrote test_output.wav");
}
