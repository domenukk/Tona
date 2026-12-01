#[cfg(test)]
mod tests {

    use audio_engine::graph::ExecutionUnit;
    use bevy::prelude::*;
    use tonarack::audio::{
        backend::AudioCommand,
        graph::{GraphNode, NodeDefinition, NodeId, PortDefinition},
        offline_renderer::OfflineRenderContext,
    };

    // Simple DC Node
    #[derive(Debug, Clone)]
    struct DcNode(f32);
    impl GraphNode for DcNode {
        audio_engine::impl_graph_node_as_any!();
        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: "OfflineRenderingTest".into(),
                inputs: vec![],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![tonarack::audio::graph::DataType::Audio],
                    tonarack::audio::graph::PortType::Optional,
                    "Output",
                )],
            }
        }
        fn is_generator(&self) -> bool {
            true
        }
        fn process_buffer(
            &mut self,
            mut inputs: tonarack::audio::graph::DataBatch,
            frames: usize,
            pool: &mut tonarack::audio::graph::AudioBufferPool,
            context: &tonarack::audio::graph::ProcessContext,
        ) -> tonarack::audio::graph::DataBatch {
            use tonarack::audio::graph::DataValue;
            inputs.clear(pool);
            let buf = vec![self.0; frames * context.channels];
            let audio_buf =
                tonarack::audio::graph::AudioBufferPool::audio_from(buf, context.channels);
            inputs.push(DataValue::Audio(audio_buf));
            inputs
        }
    }

    #[test]
    fn test_offline_render_dc() {
        let mut renderer = OfflineRenderContext::new(44100.0, 2);
        let sender = renderer.command_sender();

        let node_id = NodeId::default();
        let dc_node_processor = DcNode(0.5);
        sender
            .send(AudioCommand::SpawnNode(
                node_id.into(),
                Box::new(dc_node_processor.clone()),
            ))
            .unwrap();

        sender
            .send(AudioCommand::SetMasterOutput(Some(node_id.into())))
            .unwrap();

        let definitions = vec![(node_id.into(), dc_node_processor.definition())];

        // Single node layer
        sender
            .send(AudioCommand::UpdateTopology {
                wires: vec![],
                execution_order: vec![vec![ExecutionUnit::Node(node_id.into())]],
                definitions,
                modulations: vec![],
            })
            .unwrap();

        // Render 0.1 seconds
        let output = renderer.render(0.1, |_| {});

        // Check length: 44100 * 0.1 * 2 = 8820 samples
        let expected_samples = (44100.0 * 0.1 * 2.0) as usize;
        // The renderer might ceil frames, so it could be slightly more?
        // 4410 frames * 2 = 8820.

        assert!(
            output.len() >= expected_samples,
            "Output too short: {}",
            output.len()
        );

        let mut non_zero = 0;
        for &sample in &output {
            if sample.abs() > 0.0001 {
                non_zero += 1;
            }
        }

        assert!(non_zero > 0, "Output is all silence!");

        // Check middle sample
        let mid = output.len() / 2;
        // Master soft-clipping only activates above 0.98; at 0.5 the DC output is unclipped at 0.5.
        let expected = 0.5;
        assert!(
            (output[mid] - expected).abs() < 1e-4,
            "Expected {}, got {}",
            expected,
            output[mid]
        );
    }

    #[test]
    fn test_render_to_file() {
        let temp_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("test_offline_export_{}.wav", uuid::Uuid::new_v4()))
            .to_string_lossy()
            .into_owned();
        // Clean up previous run
        if let Err(e) = std::fs::remove_file(&temp_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("Failed to remove file: {e:?}");
        }

        let mut renderer = OfflineRenderContext::new(44100.0, 2);
        let sender = renderer.command_sender();
        let node_id = NodeId::default();
        let dc_node_processor = DcNode(0.5);
        sender
            .send(AudioCommand::SpawnNode(
                node_id.into(),
                Box::new(dc_node_processor.clone()),
            ))
            .unwrap();
        sender
            .send(AudioCommand::SetMasterOutput(Some(node_id.into())))
            .unwrap();

        let definitions = vec![(node_id.into(), dc_node_processor.definition())];

        sender
            .send(AudioCommand::UpdateTopology {
                wires: vec![],
                execution_order: vec![vec![ExecutionUnit::Node(node_id.into())]],
                definitions,
                modulations: vec![],
            })
            .unwrap();

        renderer
            .render_to_file(&temp_path, 0.1, audio_engine::io::ExportOptions::default())
            .unwrap();

        // Verify file content using WavReader
        let reader = audio_engine::io::WavReader::open(&temp_path).unwrap();
        assert_eq!(reader.channels, 2);
        assert_eq!(reader.sample_rate, 44100);

        let samples = reader.read_samples();
        assert!(samples.len() > 8000, "Should have samples");

        // Count non-zero samples (DC offset should be present)
        let mut non_zero = 0;
        for &s in &samples {
            if s.abs() > 0.01 {
                non_zero += 1;
            }
        }
        assert!(non_zero > 0, "Read samples are all silence");

        let mid = samples.len() / 2;
        // Master soft-clipping only activates above 0.98; at 0.5 the DC output is unclipped at 0.5.
        let expected = 0.5;
        assert!(
            (samples[mid] - expected).abs() < 0.01,
            "Expected {}, got {}",
            expected,
            samples[mid]
        );

        // Cleanup
        std::fs::remove_file(&temp_path).unwrap();
    }
}
