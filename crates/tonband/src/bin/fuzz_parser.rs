#[cfg(feature = "fuzz")]
mod fuzz {
    use std::{num::NonZeroUsize, path::PathBuf};

    use libafl::{
        corpus::{InMemoryCorpus, OnDiskCorpus},
        events::SimpleEventManager,
        executors::{ExitKind, inprocess::InProcessExecutor},
        feedbacks::{CrashFeedback, MaxMapFeedback},
        fuzzer::{Fuzzer, StdFuzzer},
        generators::RandPrintablesGenerator,
        inputs::{BytesInput, HasTargetBytes},
        mutators::{HavocScheduledMutator, havoc_mutations},
        observers::StdMapObserver,
        schedulers::QueueScheduler,
        stages::mutational::StdMutationalStage,
        state::StdState,
    };
    use libafl_bolts::{current_nanos, rands::StdRand, tuples::tuple_list};
    use tonband::{io::WavReader, sfz::SfzParser};

    /// Maximum byte length for initial printable corpus inputs.
    const MAX_PRINTABLE_BYTES: NonZeroUsize = NonZeroUsize::MIN.saturating_add(31);

    /// Coverage map with explicit assignments due to the lack of instrumentation
    static mut SIGNALS: [u8; 16] = [0; 16];

    /// Assign a signal to the signals map
    fn signals_set(idx: usize) {
        // SAFETY: Fuzzer runs single-threaded in this harness.
        unsafe {
            SIGNALS[idx] = 1;
        }
    }

    pub fn main() {
        // The closure that we want to fuzz
        let mut harness = |input: &BytesInput| {
            let target = input.target_bytes();
            let buf: &[u8] = &target;

            if buf.is_empty() {
                return ExitKind::Ok;
            }

            let choice = buf[0];
            let data = &buf[1..];

            if choice.is_multiple_of(2) {
                // Test SFZ parser
                signals_set(1);
                match core::str::from_utf8(data) {
                    Ok(s) => {
                        signals_set(2);
                        let regions = SfzParser::parse(s);
                        if !regions.is_empty() {
                            signals_set(4);
                        }
                    }
                    Err(_non_utf8) => signals_set(5),
                }
            } else {
                // Test WavReader
                signals_set(3);
                drop(std::hint::black_box(WavReader::from_bytes(data)));
            }

            ExitKind::Ok
        };

        // Create an observation channel using the signals map
        // SAFETY: SIGNALS is a static array that lives forever.
        let observer = unsafe {
            let slice = core::slice::from_raw_parts_mut((&raw mut SIGNALS).cast::<u8>(), 16);
            StdMapObserver::new("signals", slice)
        };

        // Feedback to rate the interestingness of an input
        let mut feedback = MaxMapFeedback::new(&observer);

        // A feedback to choose if an input is a solution or not
        let mut objective = CrashFeedback::new();

        let on_disk_corpus = match OnDiskCorpus::new(PathBuf::from("./crashes")) {
            Ok(c) => c,
            Err(e) => {
                println!("Corpus error: {e:?}");
                return;
            }
        };

        // create a State from scratch
        let mut state = match StdState::new(
            // RNG
            StdRand::with_seed(current_nanos()),
            // Corpus that will be evolved, we keep it in memory for performance
            InMemoryCorpus::new(),
            // Corpus in which we store solutions (crashes in this example),
            // on disk so the user can get them after stopping the fuzzer
            on_disk_corpus,
            // States of the feedbacks.
            // The feedbacks can report the data that should persist in the State.
            &mut feedback,
            // Same for objective feedbacks
            &mut objective,
        ) {
            Ok(s) => s,
            Err(e) => {
                println!("State error: {e:?}");
                return;
            }
        };

        // Manually add metadata for the "signals" observer
        {
            use libafl::HasNamedMetadata;
            state.add_named_metadata(
                "signals",
                libafl::feedbacks::map::MapFeedbackMetadata::<u8>::default(),
            );
        }

        // The Monitor trait define how the fuzzer stats are displayed to the user
        let mon = libafl::monitors::SimpleMonitor::new(|s| println!("{s}"));

        // The event manager handle the various events generated during the fuzzing loop
        // such as the notification of the addition of a new item to the corpus
        let mut mgr = SimpleEventManager::new(mon);

        // A queue policy to get testcasess from the corpus
        let scheduler = QueueScheduler::new();

        // A fuzzer with feedbacks and a corpus scheduler
        let mut fuzzer = StdFuzzer::new(scheduler, feedback, objective);

        // Create the executor for an in-process function with just one observer
        let mut executor = match InProcessExecutor::builder()
            .harness(&mut harness)
            .observers(tuple_list!(observer))
            .fuzzer(&mut fuzzer)
            .state(&mut state)
            .event_mgr(&mut mgr)
            .build()
        {
            Ok(e) => e,
            Err(e) => {
                println!("Executor error: {e:?}");
                return;
            }
        };

        // Generator of printable bytearrays of max size 32
        let mut generator = RandPrintablesGenerator::new(MAX_PRINTABLE_BYTES);

        // Generate 8 initial inputs
        if let Err(e) =
            state.generate_initial_inputs(&mut fuzzer, &mut executor, &mut generator, &mut mgr, 8)
        {
            println!("Initial input generation error: {e:?}");
            return;
        }

        // Setup a mutational stage with a basic bytes mutator
        let mutator = HavocScheduledMutator::new(havoc_mutations());
        let mut stages = tuple_list!(StdMutationalStage::new(mutator));

        println!("Starting fuzzing loop...");
        if let Err(e) = fuzzer.fuzz_loop(&mut stages, &mut executor, &mut state, &mut mgr) {
            println!("Fuzzing loop error: {e:?}");
        }
    }
} // mod fuzz

#[cfg(feature = "fuzz")]
pub fn main() {
    fuzz::main();
}

#[cfg(not(feature = "fuzz"))]
pub fn main() {
    println!("Fuzzing is not enabled. Enable with --features fuzz");
}
