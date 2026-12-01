#[cfg(test)]
mod tests {
    use fast_rands::{Rand, StdRand};
    use tonband::{
        data_model::{NoteEvent, Pattern, SequencerData, TrigCondition},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
        modules::sequencer::SequencerNode,
    };

    fn create_context(transport: &Transport) -> ProcessContext<'_> {
        ProcessContext {
            active_take: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            parameters: &[],
            hardware_input: None,
            sample_rate: 44_100.0,
            channels: 2,
            transport,
            delta_time: 0.0,
            auto_bypass_active: false,
            budget_start_time: None,
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            budget_micros: 0,
            parameter_registry: &[],
            node_id: tonband::graph::NodeId::new(),
            status_queue: None,
            ipc_status_queue: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        }
    }

    // Helper functions for random generation since fast_rands is minimal
    fn rand_range(rng: &mut StdRand, min: i32, max: i32) -> i32 {
        if min >= max {
            return min;
        }
        let range = (max - min) as u64;
        min + (rng.next() % range) as i32
    }

    fn rand_range_f32(rng: &mut StdRand, min: f32, max: f32) -> f32 {
        if min >= max {
            return min;
        }
        let t = (rng.next() as f64) / (u64::MAX as f64);
        min + (t as f32) * (max - min)
    }

    fn rand_bool(rng: &mut StdRand, prob: f64) -> bool {
        let t = (rng.next() as f64) / (u64::MAX as f64);
        t < prob
    }

    #[test]
    fn test_sequencer_stress_random_jumping() {
        let mut rng = StdRand::with_seed(42);
        let mut sequencer = SequencerNode {
            track_count: 4,
            default_steps: 32,
            ..SequencerNode::default()
        };

        // Setup random patterns
        let mut data = SequencerData::default();
        data.tracks
            .resize(4, tonband::data_model::TrackData::default());
        for track in data.tracks.iter_mut().take(4) {
            track.patterns.clear();
            for _ in 0..8 {
                // 8 patterns
                let mut p = Pattern {
                    length: 32,
                    ..Default::default()
                };
                // Add random notes
                let note_count = rand_range(&mut rng, 0, 10);
                for _ in 0..note_count {
                    p.add_note(NoteEvent {
                        condition: TrigCondition::default(),
                        step: rand_range_f32(&mut rng, 0.0, 32.0),
                        note: rand_range(&mut rng, 40, 80) as u8,
                        note_index: 0,
                        duration: rand_range_f32(&mut rng, 0.2, 4.0),
                        velocity: rand_range_f32(&mut rng, 0.5, 1.0),
                        probability: 1.0,
                        nudge: 0.0,
                        ratchet: 1,
                        ..Default::default()
                    });
                }
                track.patterns.push(p);
            }
        }
        sequencer.sequence_data = data;

        let mut pool = AudioBufferPool::new();
        // Simulation loop
        let mut total_samples = 0;
        let block_size = 512;
        let mut note_on_count = 0;
        let mut note_off_count = 0;

        for _ in 0..1000 {
            // Run for ~11 seconds
            // Randomly change state occasionally
            if rand_bool(&mut rng, 0.05) {
                sequencer.current_pattern_index = rand_range(&mut rng, 0, 8) as usize;
            }
            if rand_bool(&mut rng, 0.01) {
                sequencer.sequence_data.tracks[0].patterns[0].swing =
                    rand_range_f32(&mut rng, 0.0, 0.7);
            }

            let bpm = 120.0 + rand_range_f32(&mut rng, -10.0, 10.0);
            let time_in_sec = total_samples as f64 / 44_100.0;
            let transport = Transport {
                playing: true,
                bpm,
                position: time_in_sec,
                position_samples: (time_in_sec * 44_100.0) as i64,
                ..Transport::default()
            };
            let context = create_context(&transport);

            let inputs = DataBatch::new(Vec::default());
            let outputs = sequencer.process_buffer(inputs, block_size, &mut pool, &context);

            for val in outputs.into_inner() {
                if let DataValue::Midi(events) = val {
                    for event in events.iter() {
                        match event.event {
                            tonband::events::MidiEvent::NoteOn { .. } => note_on_count += 1,
                            tonband::events::MidiEvent::NoteOff { .. } => note_off_count += 1,
                            _ => {}
                        }
                    }
                }
            }
            total_samples += block_size as i64;
        }

        println!("Stress Test Stats: NoteOn={note_on_count}, NoteOff={note_off_count}");

        // Mute all
        for track in &mut sequencer.sequence_data.tracks {
            track.muted = true;
        }

        for _ in 0..300 {
            let time_in_sec = total_samples as f64 / 44_100.0;
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position: time_in_sec,
                position_samples: (time_in_sec * 44_100.0) as i64,
                ..Transport::default()
            };
            let context = create_context(&transport);
            let inputs = DataBatch::new(Vec::default());
            let outputs = sequencer.process_buffer(inputs, block_size, &mut pool, &context);

            for val in outputs.into_inner() {
                if let DataValue::Midi(events) = val {
                    for event in events.iter() {
                        match event.event {
                            tonband::events::MidiEvent::NoteOn { .. } => note_on_count += 1, // Should be 0
                            tonband::events::MidiEvent::NoteOff { .. } => note_off_count += 1,
                            _ => {}
                        }
                    }
                }
            }
            total_samples += block_size as i64;
        }

        println!("Final Stats: NoteOn={note_on_count}, NoteOff={note_off_count}");
        assert!(
            (i64::from(note_on_count) - i64::from(note_off_count)).abs() <= 10,
            "Most notes should be off after mute/settle period. Difference: {}",
            i64::from(note_on_count) - i64::from(note_off_count)
        );
    }
}
