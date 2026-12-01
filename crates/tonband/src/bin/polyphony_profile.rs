//! Standalone benchmark for Polyphony on RP2350 based on UX.md requirements.

#[cfg(all(feature = "std", feature = "all_modules"))]
mod imp {
    use std::time::Instant;

    use tonband::{
        buffer_pool::AudioBufferPool,
        events::{MidiEvent, TimedMidiEvent},
        graph::{DataValue, GraphNode, ProcessContext},
        modules::{
            additive::AdditiveNode, fm::FmSynthNode, granular::GranularNode, synth::SynthNode,
        },
    };

    pub fn main() {
        println!("--- Polyphony Scenario Benchmarking ---");

        benchmark_synth(8);
        benchmark_synth(12);
        benchmark_synth(16);

        benchmark_fm(8);
        benchmark_fm(12);
        benchmark_fm(16);

        benchmark_granular(8);
        benchmark_granular(12);
        benchmark_granular(16);

        benchmark_additive(8);
        benchmark_additive(12);
        benchmark_additive(16);
    }

    fn benchmark_synth(voices: usize) {
        println!("\nRunning BasicSynth mode ({voices} voices)...");
        let synth = SynthNode::new(voices);
        run_benchmark(synth, voices as u8, 1000);
    }

    fn benchmark_fm(voices: usize) {
        println!("\nRunning FM mode ({voices} voices)...");
        let fm = FmSynthNode::new(voices);
        run_benchmark(fm, voices as u8, 1000);
    }

    fn benchmark_granular(voices: usize) {
        println!("\nRunning Granular mode ({voices} grains)...");
        let mut granular = GranularNode::default();
        let dummy = std::sync::Arc::new(vec![0.5_f32; 44100]);
        granular.samples.insert(60, dummy);
        granular.gate = 1.0;
        granular.density = 100.0;
        granular.max_grains = voices;
        run_benchmark(granular, voices as u8, 1000);
    }

    fn benchmark_additive(_voices: usize) {
        // Additive might not be natively polyphonic, we just test the node directly.
        println!("\nRunning Additive mode (1 voice)...");
        let additive = AdditiveNode::default();
        run_benchmark(additive, 1, 1000);
    }

    fn run_benchmark<T: GraphNode>(mut node: T, polyphony: u8, iterations: usize) {
        let mut pool = AudioBufferPool::new();
        let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
        tonband::buffer_pool::set_allow_pool_expansion(true);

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

        node.process_buffer(inputs, 256, &mut pool, &ctx);

        let start = Instant::now();
        for _ in 0..iterations {
            let mut empty_inputs = pool.get_data_batch(1);
            empty_inputs
                .0
                .as_vec_mut()
                .push(DataValue::Midi(pool.get_midi_buffer()));

            let outputs = node.process_buffer(empty_inputs, 256, &mut pool, &ctx);
            core::hint::black_box(outputs.0.as_vec().len());
        }
        let duration = start.elapsed();

        println!("Processed {iterations} blocks of 256 frames in {duration:?}");
        println!("Time per block: {:?}", duration / iterations as u32);
    }
}

#[cfg(all(feature = "std", feature = "all_modules"))]
pub use imp::main;

#[cfg(not(all(feature = "std", feature = "all_modules")))]
fn main() {
    #[cfg(feature = "std")]
    eprintln!("polyphony_profile requires the `all_modules` feature.");
}
