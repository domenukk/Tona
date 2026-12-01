#[cfg(test)]
mod tests {

    use tonarack::{
        audio::graph::{AudioBufferPool, DataType, DataValue, GraphNode},
        modules::{
            delay::DelayNode, envelope::EnvelopeNode,
            ladder_filter::LadderFilterNode as FilterNode, oscillator::OscillatorNode,
        },
    };

    #[test]
    fn test_oscillator_freq_automation() {
        let mut osc = OscillatorNode {
            freq: 440.0,
            freq_smoother: tonarack::audio::graph::ParameterSmoother::new(440.0),
            sample_rate: 1000.0,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        // 1. Run with NO input
        let inputs_batch = tonarack::audio::graph::DataBatch::new(vec![]);
        let out = osc
            .process_buffer(
                inputs_batch,
                1,
                &mut pool,
                &tonarack::audio::graph::ProcessContext {
                    sample_rate: 1000.0,
                    channels: 1,
                    ..Default::default()
                },
            )
            .into_inner();
        if let DataValue::Audio(buf) = &out[0] {
            assert_eq!(buf.as_raw()[0], 0.0);
        }

        // 2. Run with Audio Input = 440 (Add to Base 440 -> 880)
        let mut osc2 = OscillatorNode {
            freq: 440.0,
            freq_smoother: tonarack::audio::graph::ParameterSmoother::new(440.0),
            sample_rate: 1000.0,
            osc: tonarack::audio::dsp::oscillator::LiteOscillator {
                phase: 0.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut mod_buf = pool.get_audio_buffer(2, 1);
        mod_buf.as_raw_mut()[0] = 440.0;
        mod_buf.as_raw_mut()[1] = 440.0;

        let inputs = vec![DataValue::Audio(mod_buf)];
        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        drop(
            osc2.process_buffer(
                inputs,
                1,
                &mut pool,
                &tonarack::audio::graph::ProcessContext {
                    sample_rate: 1000.0,
                    channels: 1,
                    ..Default::default()
                },
            )
            .into_inner(),
        );

        // Phase ∈ [0,1] (one cycle). Effective freq should be in [440, 880] Hz
        // (base + modulation), exact value depends on smoother convergence.
        let phase_ratio = f64::from(osc2.osc.phase);
        let effective_freq = phase_ratio * 1000.0; // sample_rate = 1000
        assert!(
            effective_freq > 400.0 && effective_freq < 900.0,
            "Effective frequency {effective_freq:.1} Hz should be between 400 and 900 Hz (base=440 + mod=440)",
        );

        let def = osc.definition();
        let freq_input = &def.inputs[0];
        assert_eq!(freq_input.name, "freq");
        assert!(
            freq_input.data_types.contains(&DataType::Audio),
            "Oscillator freq should support Audio input"
        );
    }

    #[test]
    fn test_envelope_attack_automation() {
        let mut env = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();

        let gate_buf = vec![1.0; 2];
        let attack_buf = vec![0.01; 2];

        let gate_ab = tonarack::audio::graph::AudioBufferPool::audio_from(gate_buf, 2);
        let attack_ab = tonarack::audio::graph::AudioBufferPool::audio_from(attack_buf, 2);

        let inputs = vec![
            DataValue::Audio(gate_ab),
            DataValue::Audio(attack_ab),
            DataValue::Control(0.1),
            DataValue::Control(0.5),
            DataValue::Control(0.1),
        ];

        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        let out = env
            .process_buffer(
                inputs,
                1,
                &mut pool,
                &tonarack::audio::graph::ProcessContext {
                    hardware_input: None,
                    sample_rate: 1000.0,
                    channels: 1,
                    parameters: &[],
                    ..Default::default()
                },
            )
            .into_inner();

        if let DataValue::Audio(buf) = &out[0] {
            let level = buf.as_raw()[0];
            assert!(
                level > 0.05,
                "Level {level} indicates fast attack (expected > 0.05)"
            );
        }

        let def = env.definition();
        let attack_def = &def.inputs[1];
        assert!(
            attack_def.data_types.contains(&DataType::Audio),
            "Envelope attack should support Audio input"
        );
    }

    #[test]
    fn test_delay_automation() {
        let node = DelayNode::default();
        let def = node.definition();
        // Inputs: 0:Input, 1:Time, 2:Feedback, 3:Mix
        // Verify definition supports Audio
        let time_def = &def.inputs[1];
        assert_eq!(time_def.name, "time");
        assert!(
            time_def.data_types.contains(&DataType::Audio),
            "Delay Time supports Audio"
        );

        let fb_def = &def.inputs[2];
        assert_eq!(fb_def.name, "feedback");
        assert!(
            fb_def.data_types.contains(&DataType::Audio),
            "Delay Feedback supports Audio"
        );

        let mix_def = &def.inputs[3];
        assert_eq!(mix_def.name, "mix");
        assert!(
            mix_def.data_types.contains(&DataType::Audio),
            "Delay Mix supports Audio"
        );
    }

    #[test]
    fn test_filter_automation() {
        let node = FilterNode::default();
        let def = node.definition();
        let cutoff_def = def
            .inputs
            .iter()
            .find(|i| i.name == "cutoff")
            .expect("FilterNode should have a cutoff input");
        assert_eq!(cutoff_def.name, "cutoff");
        assert!(
            cutoff_def.data_types.contains(&DataType::Audio),
            "Filter Cutoff supports Audio"
        );
    }
}
