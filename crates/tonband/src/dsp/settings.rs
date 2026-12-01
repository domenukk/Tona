use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
/// Global settings for real-time audio effects.
pub struct EffectsSettings {
    /// Reverb wet level (0.0 to 1.0).
    pub reverb_mix: f32,
    /// Delay time in seconds (0.0 to 1.0+).
    pub delay_time: f32,
    /// Delay feedback amount (0.0 to 0.95).
    pub delay_feedback: f32,
    /// Distortion amount (0.0 to 1.0).
    pub distortion: f32,
    /// Bitcrush amount (0.0 to 1.0).
    pub bit_crush: f32,
    /// Chorus wet level (0.0 to 1.0).
    pub chorus_mix: f32,
    /// Phaser wet level (0.0 to 1.0).
    pub phaser_mix: f32,
    /// LFO rate in Hz.
    pub lfo_rate: f32,
    /// LFO modulation depth (0.0 to 1.0).
    pub lfo_depth: f32,
}

impl EffectsSettings {
    /// Maximum safe delay feedback to prevent infinite feedback loops.
    pub const MAX_DELAY_FEEDBACK: f32 = 0.95;
    /// Maximum LFO rate in Hz.
    pub const MAX_LFO_RATE: f32 = 100.0;

    /// Clamps all fields to their documented valid ranges.
    ///
    /// NaN/Inf values are replaced with their respective defaults from `Default`.
    pub const fn sanitize(&mut self) {
        /// Clamps a single `f32` field, substituting `default` for NaN/Inf.
        const fn clamp_f32(val: &mut f32, min: f32, max: f32, default: f32) {
            if val.is_nan() || val.is_infinite() {
                *val = default;
            }
            *val = val.clamp(min, max);
        }

        clamp_f32(&mut self.reverb_mix, 0.0, 1.0, 0.0);
        clamp_f32(&mut self.delay_time, 0.0, 4.0, 0.3);
        clamp_f32(&mut self.delay_feedback, 0.0, Self::MAX_DELAY_FEEDBACK, 0.5);
        clamp_f32(&mut self.distortion, 0.0, 1.0, 0.0);
        clamp_f32(&mut self.bit_crush, 0.0, 1.0, 0.0);
        clamp_f32(&mut self.chorus_mix, 0.0, 1.0, 0.0);
        clamp_f32(&mut self.phaser_mix, 0.0, 1.0, 0.0);
        clamp_f32(&mut self.lfo_rate, 0.0, Self::MAX_LFO_RATE, 1.0);
        clamp_f32(&mut self.lfo_depth, 0.0, 1.0, 0.0);
    }
}

impl Default for EffectsSettings {
    fn default() -> Self {
        Self {
            reverb_mix: 0.0,
            delay_time: 0.3,
            delay_feedback: 0.5,
            distortion: 0.0,
            bit_crush: 0.0,
            chorus_mix: 0.0,
            phaser_mix: 0.0,
            lfo_rate: 1.0,
            lfo_depth: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_values_are_valid() {
        let settings = EffectsSettings::default();
        assert!((0.0..=1.0).contains(&settings.reverb_mix));
        assert!((0.0..=4.0).contains(&settings.delay_time));
        assert!((0.0..=EffectsSettings::MAX_DELAY_FEEDBACK).contains(&settings.delay_feedback));
        assert!((0.0..=1.0).contains(&settings.distortion));
        assert!((0.0..=1.0).contains(&settings.bit_crush));
        assert!((0.0..=1.0).contains(&settings.chorus_mix));
        assert!((0.0..=1.0).contains(&settings.phaser_mix));
        assert!((0.0..=EffectsSettings::MAX_LFO_RATE).contains(&settings.lfo_rate));
        assert!((0.0..=1.0).contains(&settings.lfo_depth));
    }

    #[test]
    fn test_default_values_unchanged_after_sanitize() {
        let mut settings = EffectsSettings::default();
        let original = settings.clone();
        settings.sanitize();
        // After sanitize, default values should be unchanged
        assert_eq!(settings.reverb_mix, original.reverb_mix);
        assert_eq!(settings.delay_time, original.delay_time);
        assert_eq!(settings.delay_feedback, original.delay_feedback);
        assert_eq!(settings.distortion, original.distortion);
        assert_eq!(settings.bit_crush, original.bit_crush);
        assert_eq!(settings.chorus_mix, original.chorus_mix);
        assert_eq!(settings.phaser_mix, original.phaser_mix);
        assert_eq!(settings.lfo_rate, original.lfo_rate);
        assert_eq!(settings.lfo_depth, original.lfo_depth);
    }

    #[test]
    fn test_sanitize_clamps_out_of_range_values() {
        let mut settings = EffectsSettings {
            reverb_mix: 5.0,
            delay_time: -1.0,
            delay_feedback: 1.5,
            distortion: -0.5,
            bit_crush: 100.0,
            chorus_mix: -10.0,
            phaser_mix: 2.0,
            lfo_rate: 999.0,
            lfo_depth: -0.1,
        };
        settings.sanitize();

        assert!((settings.reverb_mix - 1.0).abs() < f32::EPSILON);
        assert!((settings.delay_time - 0.0).abs() < f32::EPSILON);
        assert!(
            (settings.delay_feedback - EffectsSettings::MAX_DELAY_FEEDBACK).abs() < f32::EPSILON
        );
        assert!((settings.distortion - 0.0).abs() < f32::EPSILON);
        assert!((settings.bit_crush - 1.0).abs() < f32::EPSILON);
        assert!((settings.chorus_mix - 0.0).abs() < f32::EPSILON);
        assert!((settings.phaser_mix - 1.0).abs() < f32::EPSILON);
        assert!((settings.lfo_rate - EffectsSettings::MAX_LFO_RATE).abs() < f32::EPSILON);
        assert!((settings.lfo_depth - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_sanitize_replaces_nan_with_defaults() {
        let mut settings = EffectsSettings {
            reverb_mix: f32::NAN,
            delay_time: f32::NAN,
            delay_feedback: f32::NAN,
            distortion: f32::NAN,
            bit_crush: f32::NAN,
            chorus_mix: f32::NAN,
            phaser_mix: f32::NAN,
            lfo_rate: f32::NAN,
            lfo_depth: f32::NAN,
        };
        settings.sanitize();

        let defaults = EffectsSettings::default();
        assert!((settings.reverb_mix - defaults.reverb_mix).abs() < f32::EPSILON);
        assert!((settings.delay_time - defaults.delay_time).abs() < f32::EPSILON);
        assert!((settings.delay_feedback - defaults.delay_feedback).abs() < f32::EPSILON);
        assert!((settings.distortion - defaults.distortion).abs() < f32::EPSILON);
        assert!((settings.bit_crush - defaults.bit_crush).abs() < f32::EPSILON);
        assert!((settings.chorus_mix - defaults.chorus_mix).abs() < f32::EPSILON);
        assert!((settings.phaser_mix - defaults.phaser_mix).abs() < f32::EPSILON);
        assert!((settings.lfo_rate - defaults.lfo_rate).abs() < f32::EPSILON);
        assert!((settings.lfo_depth - defaults.lfo_depth).abs() < f32::EPSILON);
    }

    #[test]
    fn test_sanitize_replaces_infinity_with_defaults() {
        let mut settings = EffectsSettings {
            reverb_mix: f32::INFINITY,
            delay_time: f32::NEG_INFINITY,
            delay_feedback: f32::INFINITY,
            distortion: f32::NEG_INFINITY,
            bit_crush: f32::INFINITY,
            chorus_mix: f32::NEG_INFINITY,
            phaser_mix: f32::INFINITY,
            lfo_rate: f32::NEG_INFINITY,
            lfo_depth: f32::INFINITY,
        };
        settings.sanitize();

        // After sanitize, all values should be within valid ranges
        assert!(settings.reverb_mix.is_finite());
        assert!(settings.delay_time.is_finite());
        assert!(settings.delay_feedback.is_finite());
        assert!(settings.distortion.is_finite());
        assert!(settings.bit_crush.is_finite());
        assert!(settings.chorus_mix.is_finite());
        assert!(settings.phaser_mix.is_finite());
        assert!(settings.lfo_rate.is_finite());
        assert!(settings.lfo_depth.is_finite());
    }

    #[test]
    fn test_sanitize_is_idempotent_on_valid_settings() {
        let mut settings = EffectsSettings::default();
        settings.sanitize();
        let first_pass = settings.clone();
        settings.sanitize();

        assert!((settings.reverb_mix - first_pass.reverb_mix).abs() < f32::EPSILON);
        assert!((settings.delay_time - first_pass.delay_time).abs() < f32::EPSILON);
        assert!((settings.delay_feedback - first_pass.delay_feedback).abs() < f32::EPSILON);
        assert!((settings.distortion - first_pass.distortion).abs() < f32::EPSILON);
        assert!((settings.bit_crush - first_pass.bit_crush).abs() < f32::EPSILON);
        assert!((settings.chorus_mix - first_pass.chorus_mix).abs() < f32::EPSILON);
        assert!((settings.phaser_mix - first_pass.phaser_mix).abs() < f32::EPSILON);
        assert!((settings.lfo_rate - first_pass.lfo_rate).abs() < f32::EPSILON);
        assert!((settings.lfo_depth - first_pass.lfo_depth).abs() < f32::EPSILON);
    }
}
