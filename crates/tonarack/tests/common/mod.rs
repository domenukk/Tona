//! Shared test utilities for Tona integration tests.

use tonarack::{
    audio::graph::{AudioBufferPool, DataValue, ProcessContext, Transport},
    core::data_model::TimedMidiEvent,
};

#[derive(Debug)]
pub struct TestContextBuilder {
    sample_rate: f64,
    channels: usize,
    bpm: f32,
    playing: bool,
}

impl Default for TestContextBuilder {
    fn default() -> Self {
        Self {
            sample_rate: 44100.0,
            channels: 2,
            bpm: 120.0,
            playing: true,
        }
    }
}

impl TestContextBuilder {
    #[must_use]
    pub fn build(&self) -> (AudioBufferPool, ProcessContext<'static>) {
        let pool = AudioBufferPool::new();
        // SAFETY: Transport has private fields.
        let transport = Transport {
            playing: self.playing,
            ..Default::default()
        };
        let mut transport = transport;
        transport.bpm = self.bpm;
        transport.time_sig_map = vec![(0.0f64, 4u16, 4u16)].into();
        // position_samples is private but 0 is default from zeroed()
        let context = ProcessContext {
            hardware_input: None,
            sample_rate: self.sample_rate,
            transport: Box::leak(Box::new(transport)),
            delta_time: 1.0 / self.sample_rate as f32,
            channels: self.channels,
            budget_start_time: None,
            budget_micros: 0,
            parameters: &[],
            ..Default::default()
        };
        (pool, context)
    }
}

#[must_use]
pub fn create_audio_input(
    frames: usize,
    channels: usize,
    value: f32,
) -> tonarack::audio::graph::DataValue {
    let buf = vec![value; frames * channels];
    let buffer = tonarack::audio::graph::AudioBufferPool::audio_from(buf, channels);
    tonarack::audio::graph::DataValue::Audio(buffer)
}

#[must_use]
pub const fn create_control_input(value: f32) -> DataValue {
    DataValue::Control(value)
}

/// Extracts audio data from the output at the given index.
///
/// # Panics
///
/// Panics if the output at `index` is not an `Audio` variant, or if
/// the buffer frame/channel counts don't match expectations.
#[must_use]
pub fn expect_audio_output(
    outputs: &[DataValue],
    index: usize,
    frames: usize,
    channels: usize,
) -> Vec<f32> {
    if let Some(DataValue::Audio(buf)) = outputs.get(index) {
        assert_eq!(buf.frames(), frames, "Audio buffer frame count mismatch");
        assert_eq!(
            buf.channels(),
            channels,
            "Audio buffer channel count mismatch"
        );
        // Apply gain manually for test verification since we can't bake existing immutable buffer
        let raw = buf.as_raw();
        let gain = buf.gain;
        if (gain - 1.0).abs() < f32::EPSILON {
            return raw.to_vec();
        }
        return raw.iter().map(|&x| x * gain).collect();
    }
    panic!("Expected audio output at index {index}");
}

/// Extracts MIDI events from the output at the given index.
///
/// # Panics
///
/// Panics if the output at `index` is not a `Midi` variant.
#[must_use]
pub fn expect_midi_output(outputs: &[DataValue], index: usize) -> &[TimedMidiEvent] {
    if let Some(DataValue::Midi(events)) = outputs.get(index) {
        return events;
    }
    panic!("Expected MIDI output at index {index}");
}
