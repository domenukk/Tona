use std::{
    fs::File,
    io::{Seek, Write},
};

use audio_engine::graph::ExecutionUnit;
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeId},
    },
    modules::{oscillator::OscillatorNode, output::OutputNode},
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

        self.file.write_all(b"RIFF")?;
        self.file.write_all(&file_len.to_le_bytes())?;
        self.file.write_all(b"WAVE")?;
        self.file.write_all(b"fmt ")?;
        self.file.write_all(&16u32.to_le_bytes())?;
        self.file.write_all(&1u16.to_le_bytes())?;
        self.file.write_all(&self.channels.to_le_bytes())?;
        self.file.write_all(&self.sample_rate.to_le_bytes())?;
        self.file.write_all(&byte_rate.to_le_bytes())?;
        self.file.write_all(&block_align.to_le_bytes())?;
        self.file.write_all(&16u16.to_le_bytes())?;
        self.file.write_all(b"data")?;
        self.file.write_all(&self.data_len.to_le_bytes())?;
        Ok(())
    }
}

#[test]
fn test_simple_osc_to_output() {
    // 1. Setup Backend
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    let (tx, rx) = crossbeam_channel::unbounded();

    let id_osc = NodeId(uuid::Uuid::new_v4());
    let id_out = NodeId(uuid::Uuid::new_v4());

    let node_osc = OscillatorNode::default();
    let node_out = OutputNode::default();

    let mut definitions = audio_engine::hashbrown::HashMap::new();
    definitions.insert(id_osc.into(), node_osc.definition());
    definitions.insert(id_out.into(), node_out.definition());

    // 2. Spawn Nodes
    // Unconnected Oscillator should default to 440Hz Sine
    tx.send(AudioCommand::SpawnNode(id_osc.into(), Box::new(node_osc)))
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

    // 3. Connect: Osc -> Out
    let wires = vec![RenderWire {
        source: id_osc.into(),
        source_port: 0,
        target: id_out.into(),
        target_port: 0,
        feedback: false,
    }];
    let execution_order = vec![id_osc, id_out];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![
            execution_order
                .into_iter()
                .map(|id| ExecutionUnit::Node(id.into()))
                .collect(),
        ],
        definitions: definitions.into_iter().collect(),
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(id_out.into())))
        .unwrap();

    // 4. Run Process Loop & Capture in an isolated temporary directory (never pollute repo CWD)
    let tmp_dir = tempfile::tempdir().expect("create tempdir for verify_simple_audio");
    let wav_path = tmp_dir.path().join("test_simple_output.wav");
    let mut writer =
        SimpleWavWriter::new(wav_path.to_str().expect("utf-8 temp path"), 44100, 1).unwrap();
    let mut output_buf = vec![0.0; 256];
    let mut max_amp = 0.0f32;

    for _ in 0..100 {
        // ~0.5s
        state.process(&mut output_buf, None, &rx);
        for s in &output_buf {
            let sample: f32 = *s;
            max_amp = max_amp.max(sample.abs());
        }
        writer.write_samples(&output_buf).unwrap();
    }

    writer.finalize().unwrap();

    println!("Max Amplitude: {max_amp}");

    // 5. Verification
    assert!(
        max_amp > 0.01,
        "Audio output should be audible (Simple Oscillator -> Output). Max amp: {max_amp}"
    );
}
