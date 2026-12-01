//! Voice implementations for the polyphonic synthesizer.
//!
//! Each voice type (oscillator, sample, loading placeholder)
//! implements per-note audio generation with its own ADSR envelope.

pub mod loading_voice;
pub mod oscillator_voice;
pub mod sample_voice;

pub use loading_voice::LoadingVoice;
pub use oscillator_voice::{OscillatorVoice, PolySynthFilterType};
pub use sample_voice::SampleVoice;

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;

    use super::*;

    #[test]
    fn test_voices_reexports_accessible() {
        // Verify LoadingVoice is re-exported
        let loading = LoadingVoice::new(crate::modules::poly_synth::PolySynthPatch::Sine);
        assert!(
            std::mem::size_of_val(&loading) > 0,
            "LoadingVoice should have non-zero size"
        );

        // Verify SampleVoice is re-exported
        let sample = SampleVoice::new(Arc::new(alloc::vec![]));
        assert!(
            std::mem::size_of_val(&sample) > 0,
            "SampleVoice should have non-zero size"
        );

        // Verify OscillatorVoice is re-exported
        let osc = OscillatorVoice::new(
            crate::modules::poly_synth::PolySynthPatch::Saw,
            440.0,
            1.0,
            44100.0,
        );
        assert!(
            std::mem::size_of_val(&osc) > 0,
            "OscillatorVoice should have non-zero size"
        );
    }
}
