#[derive(Clone, Debug, Default)]
/// Represents a snapshot of audio spectrum analysis.
pub struct SpectrumProfile {
    /// frequency bands (16 bands).
    pub bands: [f32; 16],
    /// RMS volume level.
    pub rms: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_spectrum_is_zeroed() {
        let profile = SpectrumProfile::default();
        for &band in &profile.bands {
            assert!(
                (band - 0.0).abs() < f32::EPSILON,
                "Default band should be 0.0"
            );
        }
        assert!(
            (profile.rms - 0.0).abs() < f32::EPSILON,
            "Default RMS should be 0.0"
        );
    }

    #[test]
    fn test_spectrum_band_count() {
        let profile = SpectrumProfile::default();
        assert_eq!(profile.bands.len(), 16, "Should have 16 frequency bands");
    }

    #[test]
    fn test_spectrum_band_assignment() {
        let mut profile = SpectrumProfile::default();
        profile.bands[0] = 0.5;
        profile.bands[15] = 1.0;
        profile.rms = 0.75;

        assert!((profile.bands[0] - 0.5).abs() < f32::EPSILON);
        assert!((profile.bands[15] - 1.0).abs() < f32::EPSILON);
        assert!((profile.rms - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn test_spectrum_clone_is_independent() {
        let mut original = SpectrumProfile::default();
        original.bands[5] = 0.42;
        original.rms = 0.3;

        let mut cloned = original.clone();
        // Mutating the clone must not affect the original.
        cloned.bands[5] = 0.99;
        cloned.rms = 0.0;

        // Original should be unchanged
        assert!((original.bands[5] - 0.42).abs() < f32::EPSILON);
        assert!((original.rms - 0.3).abs() < f32::EPSILON);

        // Clone should reflect the mutations
        assert!((cloned.bands[5] - 0.99).abs() < f32::EPSILON);
        assert!(cloned.rms.abs() < f32::EPSILON);
    }

    #[test]
    fn test_spectrum_debug_format() {
        let profile = SpectrumProfile::default();
        let debug_str = format!("{profile:?}");
        assert!(
            debug_str.contains("SpectrumProfile"),
            "Debug output should contain type name: {debug_str}"
        );
    }
}
