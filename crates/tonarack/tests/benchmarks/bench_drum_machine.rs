#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        core::data_model::{MidiEvent, TimedMidiEvent},
        modules::drum_machine::DrumMachineNode,
    };

    #[test]
    fn bench_drum_machine_load() {
        let mut drum_machine = DrumMachineNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // 1 second sample
        let sample_data = vec![0.5; 44100]; // 1 second sample
        drum_machine.handle_message(tonarack::audio::graph::GraphMessage::LoadSample {
            note: 36, // Kick
            data: sample_data.into(),
            sample_rate: None,
            channels: None,
            note_range: Some((0, 127)),
            velocity_range: Some((0, 127)),
            base_bpm: None,
            layer: 0,
        });

        // Trigger many notes to build up polyphony
        for _ in 0..100 {
            let mut inputs_vec = Vec::new();
            let mut midi_buf = pool.get_midi_buffer();
            midi_buf.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 9,
                    note: 36,
                    velocity: 1.0,
                },
            });
            inputs_vec.push(DataValue::Midi(midi_buf));
            let inputs = DataBatch::new(inputs_vec);

            // Process 1 frame to trigger
            let out = drum_machine.process_buffer(inputs, 128, &mut pool, &context);
            // Return output
            if let Some(DataValue::Audio(b)) = out.into_inner().pop() {
                pool.return_audio_buffer(b);
            }
        }

        // Now benchmark mixing 100 active samples
        let start = std::time::Instant::now();
        let frames = 256;
        let loops = 1000;

        for _ in 0..loops {
            let inputs = pool.get_data_batch(1); // Use pool instead of default
            let out = drum_machine.process_buffer(inputs, frames, &mut pool, &context);
            if let Some(DataValue::Audio(b)) = out.into_inner().pop() {
                pool.return_audio_buffer(b);
            }
        }

        let elapsed = start.elapsed();
        println!(
            "Processed {} blocks of {} frames with ~100 voices in {:?}. {:?} per block.",
            loops,
            frames,
            elapsed,
            elapsed / loops
        );

        // Verify benchmark completed in reasonable time
        assert!(
            elapsed.as_secs() < 30,
            "Drum machine benchmark took too long: {elapsed:?}"
        );

        // Verify per-block time is under 10ms (sanity check for regression)
        let avg_per_block_ms = elapsed.as_secs_f64() * 1000.0 / f64::from(loops);
        assert!(
            avg_per_block_ms < 10.0,
            "Average per-block time {avg_per_block_ms:.2}ms exceeds 10ms threshold"
        );
    }
}
