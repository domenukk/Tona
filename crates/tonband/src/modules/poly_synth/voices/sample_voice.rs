use alloc::{sync::Arc, vec::Vec};

use super::super::voice::Voice;
use crate::graph::ProcessContext;

/// A voice playing a static sample buffer.
#[derive(Debug)]
pub struct SampleVoice {
    data: Arc<Vec<f32>>,
    pos: usize,
    finished: bool,
}
impl SampleVoice {
    /// Creates a new `SampleVoice` from shared sample data.
    #[must_use]
    pub const fn new(data: Arc<Vec<f32>>) -> Self {
        Self::new_with_offset(data, 0)
    }
    /// Creates a new `SampleVoice` starting at a specific offset.
    #[must_use]
    pub const fn new_with_offset(data: Arc<Vec<f32>>, start_offset: usize) -> Self {
        Self {
            data,
            pos: start_offset,
            finished: false,
        }
    }
}
impl Voice for SampleVoice {
    fn process(
        &mut self,
        output: &mut [f32],
        _current_abs_sample: i64,
        _context: &ProcessContext<'_>,
        _frame_offset: usize,
    ) {
        if self.finished {
            output.fill(0.0);
            return;
        }
        let len = self.data.len();
        for sample in output.iter_mut() {
            if self.pos < len {
                *sample = self.data[self.pos];
                self.pos += 1;
            } else {
                *sample = 0.0;
                self.finished = true;
            }
        }
    }
    fn is_finished(&self) -> bool {
        self.finished
    }
    fn advance_time(&mut self, frames: usize) {
        if !self.finished {
            self.pos = self.pos.saturating_add(frames);
            if self.pos >= self.data.len() {
                self.finished = true;
            }
        }
    }
    fn set_modulation(
        &mut self,
        _pitch_bend: Option<f32>,
        _pressure: Option<f32>,
        _timbre: Option<f32>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;

    use super::*;

    #[test]
    fn test_sample_voice_construction() {
        let data = Arc::new(alloc::vec![0.1, 0.2, 0.3]);
        let voice = SampleVoice::new(data);
        assert!(!voice.is_finished());
    }

    #[test]
    fn test_sample_voice_with_offset() {
        let data = Arc::new(alloc::vec![0.1, 0.2, 0.3, 0.4]);
        let voice = SampleVoice::new_with_offset(data, 2);
        assert!(!voice.is_finished());
        assert_eq!(voice.pos, 2);
    }

    #[test]
    fn test_sample_voice_advance_time_to_end() {
        let data = Arc::new(alloc::vec![0.1, 0.2, 0.3]);
        let mut voice = SampleVoice::new(data);
        assert!(!voice.is_finished());
        voice.advance_time(10);
        assert!(voice.is_finished());
    }

    #[test]
    fn test_sample_voice_empty_data_finishes_immediately() {
        let data = Arc::new(alloc::vec![]);
        let mut voice = SampleVoice::new(data);
        voice.advance_time(1);
        assert!(voice.is_finished());
    }

    #[test]
    fn test_sample_voice_advance_time_saturates_on_overflow() {
        let data = Arc::new(alloc::vec![0.1, 0.2, 0.3]);
        let mut voice = SampleVoice::new_with_offset(data, 1);
        voice.advance_time(usize::MAX);
        assert!(voice.is_finished());
        assert_eq!(voice.pos, usize::MAX);
    }
}
