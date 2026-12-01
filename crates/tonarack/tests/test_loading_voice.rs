#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use audio_engine::modules::poly_synth::{LoadingVoice, PolySynthPatch, Voice};

    #[test]
    fn test_loading_voice_latency_compensation() {
        let patch = PolySynthPatch::PlaceSand;
        let mut voice = LoadingVoice::new(patch);

        let mut buffer = [0.0; 128];
        let context = audio_engine::graph::ProcessContext {
            sample_rate: 44100.0,
            transport: &audio_engine::graph::Transport::default(),
            delta_time: 1.0 / 44100.0,
            channels: 2,
            budget_start_time: None,
            budget_micros: 3000,
            hardware_input: None,
            parameters: &[],
            ..Default::default()
        };

        // Process a few blocks of silence (simulating delay)
        voice.process(&mut buffer, 0, &context, 0); // 0..128
        voice.process(&mut buffer, 128, &context, 0); // 128..256

        // Output should be silence
        assert_eq!(buffer[0], 0.0);

        // Inject sample
        let sample_data = vec![1.0; 512]; // Dummy sample
        let arc_data = Arc::new(sample_data);

        voice.receive_sample(patch, arc_data);

        // Next process should output sample starting from offset 256
        voice.process(&mut buffer, 0, &context, 0);

        assert_eq!(buffer[0], 1.0);

        let ramp: Vec<f32> = (0..512).map(|x| x as f32).collect();
        let arc_ramp = Arc::new(ramp);

        let mut ramp_voice = LoadingVoice::new(patch);
        ramp_voice.process(&mut [0.0; 10], 0, &context, 0); // Offset 10
        // Inject the sample data so it can actually play
        ramp_voice.receive_sample(patch, arc_ramp);
        let mut out = [0.0; 5];
        ramp_voice.process(&mut out, 0, &context, 0);

        // Should start at 10
        assert_eq!(out[0], 10.0);
        assert_eq!(out[1], 11.0);
        assert_eq!(out[2], 12.0);
    }
}
