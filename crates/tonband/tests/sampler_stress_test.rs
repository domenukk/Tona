#![cfg(test)]
#![cfg(feature = "super-nodes")]
mod tests {
    use std::{sync::Arc, thread};

    use rtrb::RingBuffer;
    use tonband::modules::sampler::{
        backend::{DiskStreamerBackend, StreamCommand},
        types::{SyncConsumer, SyncProducer},
    };

    #[test]
    fn test_sampler_backend_lock_free_stress() {
        // Create a dummy storage using a struct implementing Storage
        struct DummyStorage;
        impl tonband::data_model::storage::Storage for DummyStorage {
            fn read(&self, _offset: usize, _buf: &mut [u8]) -> usize {
                0
            }
            fn read_at(&self, _offset: u64, _buf: &mut [u8]) -> usize {
                0
            }
            fn write(&mut self, _offset: usize, _data: &[u8]) -> usize {
                0
            }
            fn write_u8(&mut self, _offset: usize, _val: u8) {}
            fn write_u16(&mut self, _offset: usize, _val: u16) {}
            fn write_u32(&mut self, _offset: usize, _val: u32) {}
            fn size(&self) -> usize {
                0
            }
        }

        let (command_tx, command_rx) = RingBuffer::<StreamCommand>::new(1024);
        let (_record_tx, record_rx) = RingBuffer::<i16>::new(1024);

        let mut voice_producers = Vec::new();
        let mut voice_consumers = Vec::new();

        for _ in 0..16 {
            let (tx, rx) = RingBuffer::<i16>::new(1024);
            voice_producers.push(tonband::graph::SendProducer(tx));
            voice_consumers.push(Some(SyncConsumer(rx)));
        }

        let storage = Arc::new(spin::Mutex::new(DummyStorage));

        let mut backend = DiskStreamerBackend {
            storage,
            command_rx: tonband::graph::SendConsumer(command_rx),
            voice_tx: voice_producers,
            record_rx: tonband::graph::SendConsumer(record_rx),
            samples: [tonband::data_model::EMPTY_SAMPLE_INFO; 128],
            active_voices: [(false, 0, 0, 0); 16],
            recording_active: false,
            recording_sample_index: 0,
            recording_pos_samples: 0,
        };

        let mut sync_command_tx = SyncProducer(command_tx);

        let backend_thread = thread::spawn(move || {
            for _ in 0..1000 {
                backend.tick();
            }
        });

        // Simulate audio thread sending commands without locks
        let audio_thread = thread::spawn(move || {
            for i in 0..500 {
                sync_command_tx
                    .0
                    .push(StreamCommand::PlayVoice {
                        voice_idx: i % 16,
                        sample_index: 0,
                        start_frame: 0,
                    })
                    .unwrap();

                // pop from consumers
                for consumer in voice_consumers.iter_mut().flatten() {
                    while consumer.0.pop().is_ok() {}
                }
            }
        });

        let backend_result = backend_thread.join();
        assert!(
            backend_result.is_ok(),
            "Backend thread panicked during lock-free stress test"
        );
        let audio_result = audio_thread.join();
        assert!(
            audio_result.is_ok(),
            "Audio thread panicked during lock-free stress test"
        );
    }
}
