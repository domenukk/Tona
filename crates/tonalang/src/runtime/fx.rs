//! Spatial audio effects, algorithmic reverb tank, delay line, and mastering limiter.

use alloc::{vec, vec::Vec};

#[derive(Debug, Clone)]
pub struct CombFilter {
    pub buffer: Vec<f32>,
    pub index: usize,
    pub filter_state: f32,
    pub feedback: f32,
    pub damping: f32,
}

impl CombFilter {
    #[must_use]
    pub fn new(delay_samples: usize, feedback: f32, damping: f32) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
            filter_state: 0.0,
            feedback,
            damping,
        }
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let output = self.buffer[self.index];
        self.filter_state = output * (1.0 - self.damping) + self.filter_state * self.damping;
        self.buffer[self.index] = input + self.filter_state * self.feedback;
        self.index = (self.index + 1) % self.buffer.len();
        output
    }
}

#[derive(Debug, Clone)]
pub struct AllPassFilter {
    pub buffer: Vec<f32>,
    pub index: usize,
    pub feedback: f32,
}

impl AllPassFilter {
    #[must_use]
    pub fn new(delay_samples: usize, feedback: f32) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
            feedback,
        }
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buffer[self.index];
        let output = -input + buf_out;
        self.buffer[self.index] = input + buf_out * self.feedback;
        self.index = (self.index + 1) % self.buffer.len();
        output
    }
}

pub fn compute_spectrum(spectrum_buffer: &mut [f32], samples: &[f32]) {
    audio_engine::dsp::microfft_wrapper::compute_real_spectrum(samples, spectrum_buffer);
}
