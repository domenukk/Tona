#[derive(Debug, Clone)]
pub struct CapturedMidiEvent {
    pub raw: [u8; 3],
    pub system_timestamp_micros: u64,
    pub known_transport_beat: f64, // Used to align the clip later
    pub bpm_at_time: f32,
}

#[derive(Debug)]
pub struct RetrospectiveMidiBuffer {
    pub events: alloc::sync::Arc<crossbeam_queue::ArrayQueue<CapturedMidiEvent>>,
    pub max_duration_seconds: f64,
}

/// Maximum number of retrospective MIDI events to store.
const RETRO_EVENT_CAPACITY: usize = 100_000;

/// Maximum lookback duration in seconds.
const RETRO_MAX_DURATION_SECONDS: f64 = 300.0;

static GLOBAL_RETRO_DATA: spin::Once<alloc::sync::Arc<RetrospectiveMidiBuffer>> = spin::Once::new();

/// Returns the global retrospective MIDI buffer, lazily initializing it on first call.
pub fn get_retro_midi_buffer() -> alloc::sync::Arc<RetrospectiveMidiBuffer> {
    GLOBAL_RETRO_DATA
        .call_once(|| {
            alloc::sync::Arc::new(RetrospectiveMidiBuffer {
                events: alloc::sync::Arc::new(crossbeam_queue::ArrayQueue::new(
                    RETRO_EVENT_CAPACITY,
                )),
                max_duration_seconds: RETRO_MAX_DURATION_SECONDS,
            })
        })
        .clone()
}
