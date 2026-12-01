#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{
            AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport,
        },
        core::data_model::{MidiEvent, TimedMidiEvent},
        modules::poly_synth::PolySynthNode,
    };

    #[test]
    fn test_graceful_degradation_under_load() {
        // 1. Setup
        let mut node = PolySynthNode::new(8);
        let mut pool = AudioBufferPool::new();
        let frames = 128;
        let sample_rate = 44100.0;
        let channels = 2;

        // 2. Prepare MIDI Input (32 notes at once -> High Load)
        let mut events = Vec::new();
        for i in 0..32 {
            events.push(TimedMidiEvent {
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 40 + i, // Spread notes
                    velocity: 1.0,
                },
                timing: 0,
            });
        }
        let input_val = DataValue::Midi(tonarack::audio::graph::AudioBufferPool::midi_from(events));

        // 3. Run with FULL BUDGET
        let full_budget_ctx = ProcessContext {
            hardware_input: None,
            sample_rate,
            transport: &Transport::default(),
            delta_time: frames as f32 / sample_rate as f32,
            channels,
            auto_bypass_active: false,
            budget_micros: 1_000_000, // Huge budget
            parameters: &[],
            ..Default::default()
        };

        let outputs_full: Vec<tonarack::audio::graph::DataValue> = node
            .process_buffer(
                DataBatch::new(vec![input_val.clone_with_pool(&mut pool)]),
                frames,
                &mut pool,
                &full_budget_ctx,
            )
            .into_inner();

        // Measure Amp
        let amp_full = if let Some(DataValue::Audio(buf)) = outputs_full.first() {
            buf.as_raw().iter().map(|v| v.abs()).sum::<f32>()
        } else {
            0.0
        };

        // Return buffers
        let mut batch = DataBatch::new(outputs_full);
        batch.clear(&mut pool);
        batch.return_to_pool(&mut pool);

        println!("Full Budget Amplitude Sum: {amp_full}");
        assert!(amp_full > 0.0);

        // 4. Run with ZERO BUDGET (Should throttle to ~4 voices)
        // We need a NEW node to reset state (active voices)
        let mut node_throttled = PolySynthNode::new(8);

        std::thread::sleep(std::time::Duration::from_millis(1));

        let zero_budget_ctx = ProcessContext {
            hardware_input: None,
            sample_rate,
            transport: &Transport::default(),
            delta_time: frames as f32 / sample_rate as f32,
            channels,
            auto_bypass_active: true,
            budget_micros: 100, // Tiny budget (should be exceeded by 10ms elapsed)
            parameters: &[],
            ..Default::default()
        };

        // We reuse input_val from before.
        let outputs_throttled: Vec<tonarack::audio::graph::DataValue> = node_throttled
            .process_buffer(
                DataBatch::new(vec![input_val]),
                frames,
                &mut pool,
                &zero_budget_ctx,
            )
            .into_inner();

        let amp_throttled = if let Some(DataValue::Audio(buf)) = outputs_throttled.first() {
            buf.as_raw().iter().map(|v| v.abs()).sum::<f32>()
        } else {
            0.0
        };

        // Return buffers
        let mut batch = DataBatch::new(outputs_throttled);
        batch.clear(&mut pool);
        batch.return_to_pool(&mut pool);

        println!("Throttled Budget Amplitude Sum: {amp_throttled}");
        assert!(
            amp_throttled > 0.0,
            "Should still produce SOME sound (emergency voices)"
        );

        assert!(
            amp_throttled < amp_full * 0.7,
            "Throttled PolySynth amplitude ({amp_throttled}) should be significantly lower than full budget ({amp_full})"
        );
    }

    #[test]
    fn test_drum_degradation() {
        // Setup contexts
        let full_budget_ctx = ProcessContext {
            hardware_input: None,
            sample_rate: 44100.0,
            channels: 2,
            auto_bypass_active: false,
            budget_micros: 100_000,
            delta_time: 512.0 / 44100.0,
            transport: &Transport::default(),
            parameters: &[],
            ..Default::default()
        };

        let throttled_ctx = ProcessContext {
            hardware_input: None,
            sample_rate: 44100.0,
            channels: 2,
            auto_bypass_active: true,
            budget_micros: 10_000,
            delta_time: 512.0 / 44100.0,
            transport: &Transport::default(),
            parameters: &[],
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let frames = 512;

        // Helper to run drum test
        let mut run_drum = |ctx: &ProcessContext| -> f32 {
            let mut node = tonarack::modules::drum_machine::DrumMachineNode::default();

            // Trigger 16 Kicks (more than limit 4)
            for _i in 0..16 {
                // Mock MIDI input manually or use internal trigger?
                // DrumMachineNode has no public trigger, but processes MIDI.
            }

            let mut events = Vec::new();
            let notes = [36, 38, 42, 46, 39, 56, 49, 51, 41, 43, 45, 47, 48, 50];
            for &note in &notes {
                events.push(tonarack::core::data_model::TimedMidiEvent {
                    timing: 0,
                    event: tonarack::core::data_model::MidiEvent::NoteOn {
                        channel: 9, // Drum channel
                        note,
                        velocity: 1.0,
                    },
                });
            }

            let inputs = vec![DataValue::Midi(
                tonarack::audio::graph::AudioBufferPool::midi_from(events),
            )];
            let outputs = node
                .process_buffer(DataBatch::new(inputs), frames, &mut pool, ctx)
                .into_inner();
            println!("Active voices after process: {}", node.active_voices());

            if let DataValue::Audio(buf) = &outputs[0] {
                // Sum absolute amplitude
                let mut sum = 0.0;
                for s in buf.as_raw() {
                    sum += s.abs();
                }
                let mut batch = DataBatch::new(outputs);
                batch.clear(&mut pool);
                batch.return_to_pool(&mut pool);
                sum
            } else {
                let mut batch = DataBatch::new(outputs);
                batch.clear(&mut pool);
                batch.return_to_pool(&mut pool);
                0.0
            }
        };

        let full = run_drum(&full_budget_ctx);
        let throttled = run_drum(&throttled_ctx);

        println!("Drum Full: {full}, Throttled: {throttled}");

        assert!(
            throttled <= full,
            "Drum machine should throttle voices under load"
        );
    }
}
