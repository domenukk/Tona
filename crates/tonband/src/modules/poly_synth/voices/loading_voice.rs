use alloc::{sync::Arc, vec::Vec};

use super::{
    super::{patch::PolySynthPatch, voice::Voice},
    sample_voice::SampleVoice,
};
use crate::graph::ProcessContext;

/// A voice that plays silence while waiting for a sample to load.
#[derive(Debug)]
pub struct LoadingVoice {
    patch: PolySynthPatch,
    sample_voice: Option<SampleVoice>,
    frames_elapsed: usize,
}
impl LoadingVoice {
    /// Creates a new `PolySynthNode` with the given patch.
    #[must_use]
    pub const fn new(patch: PolySynthPatch) -> Self {
        Self {
            patch,
            sample_voice: None,
            frames_elapsed: 0,
        }
    }
}
impl Voice for LoadingVoice {
    fn process(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
    ) {
        // If we have a sample voice, delegate
        if let Some(voice) = &mut self.sample_voice {
            voice.process(output, current_abs_sample, context, frame_offset);
            return;
        }
        // Otherwise silence
        output.fill(0.0);
        self.frames_elapsed = self.frames_elapsed.saturating_add(output.len());
    }
    fn is_finished(&self) -> bool {
        if let Some(voice) = &self.sample_voice {
            voice.is_finished()
        } else {
            false // Waiting forever (or until load)
        }
    }
    fn receive_sample(&mut self, patch: PolySynthPatch, data: Arc<Vec<f32>>) {
        if self.patch == patch && self.sample_voice.is_none() {
            // Start playing from the current offset to maintain timing (latency compensation)
            self.sample_voice = Some(SampleVoice::new_with_offset(data, self.frames_elapsed));
        }
    }
    fn advance_time(&mut self, frames: usize) {
        self.frames_elapsed = self.frames_elapsed.saturating_add(frames);
        if let Some(voice) = &mut self.sample_voice {
            voice.advance_time(frames);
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
    use super::*;

    #[test]
    fn test_loading_voice_construction() {
        let voice = LoadingVoice::new(PolySynthPatch::Jump);
        assert!(
            !voice.is_finished(),
            "Loading voice should not be finished initially"
        );
        assert!(voice.sample_voice.is_none());
        assert_eq!(voice.frames_elapsed, 0);
    }

    #[test]
    fn test_loading_voice_advance_time() {
        let mut voice = LoadingVoice::new(PolySynthPatch::Sine);
        voice.advance_time(128);
        assert_eq!(voice.frames_elapsed, 128);
    }

    #[test]
    fn test_loading_voice_advance_time_saturates_on_overflow() {
        let mut voice = LoadingVoice::new(PolySynthPatch::Sine);
        voice.advance_time(usize::MAX);
        voice.advance_time(64);
        assert_eq!(voice.frames_elapsed, usize::MAX);
    }

    #[test]
    fn test_loading_voice_receive_matching_sample() {
        let mut voice = LoadingVoice::new(PolySynthPatch::Jump);
        voice.advance_time(100);
        let data = Arc::new(alloc::vec![0.5; 1000]);
        voice.receive_sample(PolySynthPatch::Jump, data);
        assert!(voice.sample_voice.is_some(), "Should accept matching patch");
    }

    #[test]
    fn test_loading_voice_reject_mismatched_sample() {
        let mut voice = LoadingVoice::new(PolySynthPatch::Jump);
        let data = Arc::new(alloc::vec![0.5; 1000]);
        voice.receive_sample(PolySynthPatch::Fire, data);
        assert!(
            voice.sample_voice.is_none(),
            "Should reject mismatched patch"
        );
    }
}
