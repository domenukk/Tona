//! AI-Driven Timbre Generation
//!
//! Generates wavetables or synth patches from text prompts or reference audio.

use crate::data_model::synth::SynthParametersData;

/// Generator for synth patches from text prompts or reference audio.
#[derive(Debug)]
pub struct TimbreGenerator;

impl TimbreGenerator {
    /// Generates a synth patch from a text prompt.
    ///
    /// Uses simple keyword mapping to select appropriate presets.
    #[must_use]
    pub fn generate_from_prompt(prompt: &str) -> SynthParametersData {
        let prompt_lower = prompt.to_lowercase();

        if prompt_lower.contains("bass") {
            SynthParametersData::bass()
        } else if prompt_lower.contains("lead") {
            SynthParametersData::lead()
        } else if prompt_lower.contains("pad") {
            SynthParametersData::pad()
        } else if prompt_lower.contains("pluck") {
            SynthParametersData::pluck()
        } else {
            SynthParametersData::default()
        }
    }

    /// Generates a synth patch based on reference audio analysis.
    ///
    /// Uses loudness as a simple heuristic to select a preset.
    #[must_use]
    pub fn generate_from_reference(samples: &[f32], _sample_rate: u32) -> SynthParametersData {
        // Simple heuristic based on LUFS
        let lufs = crate::dsp::analysis::compute_lufs(samples, 1); // Assume mono for simplicity

        if lufs > -15.0 {
            SynthParametersData::lead() // Loud -> Lead
        } else if lufs > -25.0 {
            SynthParametersData::bass() // Medium -> Bass
        } else {
            SynthParametersData::pad() // Soft -> Pad
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_from_prompt_bass() {
        let params = TimbreGenerator::generate_from_prompt("deep bass sound");
        let default = SynthParametersData::bass();
        assert_eq!(
            params, default,
            "prompt with 'bass' should return bass preset"
        );
    }

    #[test]
    fn test_generate_from_prompt_lead() {
        let params = TimbreGenerator::generate_from_prompt("bright Lead synth");
        let expected = SynthParametersData::lead();
        assert_eq!(params, expected);
    }

    #[test]
    fn test_generate_from_prompt_pad() {
        let params = TimbreGenerator::generate_from_prompt("lush pad");
        let expected = SynthParametersData::pad();
        assert_eq!(params, expected);
    }

    #[test]
    fn test_generate_from_prompt_pluck() {
        let params = TimbreGenerator::generate_from_prompt("pluck guitar");
        let expected = SynthParametersData::pluck();
        assert_eq!(params, expected);
    }

    #[test]
    fn test_generate_from_prompt_default_fallback() {
        let params = TimbreGenerator::generate_from_prompt("something unknown");
        let expected = SynthParametersData::default();
        assert_eq!(
            params, expected,
            "unknown prompt should return default preset"
        );
    }

    #[test]
    fn test_generate_from_prompt_case_insensitive() {
        let params = TimbreGenerator::generate_from_prompt("BASS");
        let expected = SynthParametersData::bass();
        assert_eq!(params, expected, "keyword match should be case-insensitive");
    }
}
