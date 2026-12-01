//! Standalone benchmark for `SamplerNode` scenarios based on UX.md requirements.
//! Only available on native targets (uses `std::time::Instant` and `TEST_MUTEX`).

#[cfg(any(target_arch = "wasm32", not(feature = "std")))]
fn main() {
    #[cfg(feature = "std")]
    eprintln!("sampler_profile requires a native target (std::time::Instant).");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "std"))]
mod inner {
    use std::{sync::Arc, time::Instant};

    use tonband::{
        buffer_pool::AudioBufferPool,
        events::{MidiEvent, TimedMidiEvent},
        graph::{DataValue, GraphNode, LoopMode, ProcessContext},
        modules::sampler::{SampleData, SampleZone, SamplerNode},
    };

    pub fn run() {
        println!("--- SamplerNode Scenario Benchmarking ---");

        // Create dummy sample data in RAM (10 seconds at 44.1kHz)
        let sample_rate = 44100.0;
        let total_frames = (sample_rate * 10.0) as usize;
        let mut dummy_pcm = Vec::with_capacity(total_frames);
        for i in 0..total_frames {
            // Simple sine wave for testing
            dummy_pcm.push((i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin());
        }
        let sample_arc = Arc::new(dummy_pcm);

        benchmark_scenario_a(&sample_arc, sample_rate);
        benchmark_scenario_b(&sample_arc, sample_rate);
        benchmark_scenario_c(&sample_arc, sample_rate);
    }

    /// Scenario A: Repitch mode (Baseline)
    /// - Single layer
    /// - Time-stretch OFF
    /// - 8 voices polyphony
    fn benchmark_scenario_a(sample: &Arc<Vec<f32>>, sample_rate: f32) {
        println!("\nRunning Scenario A: Repitch mode (8 voices)...");
        let mut sampler = SamplerNode {
            time_stretch: 0.0,
            ..SamplerNode::new(8)
        };

        // Setup 1 zone covering all notes
        sampler.zones.push(SampleZone {
            ampeg_attack: Some(0.01),
            ampeg_decay: Some(0.1),
            ampeg_sustain: Some(0.8),
            ampeg_release: Some(0.3),
            data: SampleData::Ram(Arc::clone(sample)),
            channels: 1,
            sample_rate,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            base_bpm: None,
            layer: 0,
            pan: 0.0,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            loop_crossfade_samples: 0,
        });

        run_benchmark(sampler, 8, 1000);
    }

    /// Scenario B: Time-stretch mode
    /// - Single layer
    /// - Time-stretch ON
    /// - 4 voices polyphony (heavier DSP)
    fn benchmark_scenario_b(sample: &Arc<Vec<f32>>, sample_rate: f32) {
        println!("\nRunning Scenario B: Time-stretch mode (4 voices)...");
        let mut sampler = SamplerNode {
            time_stretch: 1.0,
            ..SamplerNode::new(8)
        };

        sampler.zones.push(SampleZone {
            ampeg_attack: Some(0.01),
            ampeg_decay: Some(0.1),
            ampeg_sustain: Some(0.8),
            ampeg_release: Some(0.3),
            data: SampleData::Ram(Arc::clone(sample)),
            channels: 1,
            sample_rate,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            base_bpm: Some(120.0),
            layer: 0,
            pan: 0.0,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            loop_crossfade_samples: 0,
        });

        run_benchmark(sampler, 4, 200); // Fewer iterations as it's heavy
    }

    /// Scenario C: Dual layer mode
    /// - Two layers (Layer A + Layer B)
    /// - Time-stretch OFF
    /// - 8 notes triggered (effectively 16 voices in global pool context, but 8 here as independent notes)
    fn benchmark_scenario_c(sample: &Arc<Vec<f32>>, sample_rate: f32) {
        println!("\nRunning Scenario C: Dual layer mode (8 notes)...");
        let mut sampler = SamplerNode {
            time_stretch: 0.0,
            ..SamplerNode::new(8)
        };
        sampler.layer_mix.fill(0.5);

        // Layer A
        sampler.zones.push(SampleZone {
            ampeg_attack: Some(0.01),
            ampeg_decay: Some(0.1),
            ampeg_sustain: Some(0.8),
            ampeg_release: Some(0.3),
            data: SampleData::Ram(Arc::clone(sample)),
            channels: 1,
            sample_rate,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            base_bpm: None,
            layer: 0,
            pan: -0.5, // Pan left
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            loop_crossfade_samples: 0,
        });

        // Layer B
        sampler.zones.push(SampleZone {
            ampeg_attack: Some(0.05),
            ampeg_decay: Some(0.2),
            ampeg_sustain: Some(0.5),
            ampeg_release: Some(0.5),
            data: SampleData::Ram(Arc::clone(sample)),
            channels: 1,
            sample_rate,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            base_bpm: None,
            layer: 1,
            pan: 0.5, // Pan right
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.1, // Slightly offset
            end: 1.0,
            tune_cents: 50, // Detuned
            attenuation_db: -3.0,
            loop_crossfade_samples: 0,
        });

        run_benchmark(sampler, 8, 1000);
    }

    fn run_benchmark(mut sampler: SamplerNode, polyphony: u8, iterations: usize) {
        let mut pool = AudioBufferPool::new();
        let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
        tonband::buffer_pool::set_allow_pool_expansion(true);

        // Trigger notes
        let mut event_vec = Vec::new();
        for i in 0..polyphony {
            event_vec.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60 + i,
                    velocity: 0.8,
                },
            });
        }

        let mut inputs = pool.get_data_batch(1);
        inputs
            .0
            .as_vec_mut()
            .push(DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(
                event_vec,
            )));

        let ctx = ProcessContext::new(44100.0, 2, 10000);

        // Pre-warm/process once
        sampler.process_buffer(inputs, 256, &mut pool, &ctx);

        // Benchmark loop
        let start = Instant::now();
        for _ in 0..iterations {
            // Clear MIDI inputs for subsequent blocks so notes sustain/release naturally
            let mut empty_inputs = pool.get_data_batch(1);
            empty_inputs
                .0
                .as_vec_mut()
                .push(DataValue::Midi(pool.get_midi_buffer()));

            let outputs = sampler.process_buffer(empty_inputs, 256, &mut pool, &ctx);

            // Black box to prevent optimization
            core::hint::black_box(outputs.0.as_vec().len());
        }
        let duration = start.elapsed();

        println!("Processed {iterations} blocks of 256 frames in {duration:?}");
        println!("Time per block: {:?}", duration / iterations as u32);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "std"))]
fn main() {
    inner::run();
}
