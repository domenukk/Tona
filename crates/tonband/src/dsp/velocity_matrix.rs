use crate::{dsp::envelope_dahdsr::eval_tension_curve, fast_math::fast_exp2};

/// Default velocity-to-amplitude sensitivity for pitched synthesizers.
pub const DEFAULT_SYNTH_VEL_TO_AMP: f32 = 0.70;
/// Default velocity-to-amplitude sensitivity for samplers and drum machines.
pub const DEFAULT_SAMPLER_VEL_TO_AMP: f32 = 0.85;
/// Maximum cutoff modulation depth from velocity in semitones ($\pm 5$ octaves).
pub const MAX_VEL_TO_CUTOFF_ST: f32 = 60.0;
/// Exponent scaling factor for velocity-to-attack-time modulation (`2^(-3 * v_s * depth)`).
const VEL_TO_ATTACK_OCTAVES: f32 = 3.0;
/// Exponent scaling factor for release-velocity-to-release-time modulation.
const RELEASE_VEL_OCTAVES: f32 = 2.0;

/// Evaluated per-note modulation scalars produced by [`VelocityMatrix`].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct EvaluatedVelocityMod {
    /// Velocity in `[0.0, 1.0]` after rational tension curve shaping.
    pub shaped_velocity: f32,
    /// Linear amplitude VCA multiplier in `[0.0, 1.0]`.
    pub amp_gain: f32,
    /// Additive filter cutoff offset in semitones (`[-60.0, +60.0]`).
    pub cutoff_offset_st: f32,
    /// Multiplicative scale factor for filter envelope modulation depth (`[0.0, 1.0]`).
    pub filter_env_scale: f32,
    /// Multiplicative scale factor for envelope attack time (`attack_s * attack_mult`).
    pub attack_mult: f32,
    /// Normalized sample start offset in `[0.0, 1.0]` (deeper into sample on soft hits).
    pub sample_start_offset: f32,
    /// Multiplicative scale factor for envelope release time (`release_s * release_mult`).
    pub release_mult: f32,
}

impl Default for EvaluatedVelocityMod {
    #[inline]
    fn default() -> Self {
        Self {
            shaped_velocity: 1.0,
            amp_gain: 1.0,
            cutoff_offset_st: 0.0,
            filter_env_scale: 1.0,
            attack_mult: 1.0,
            sample_start_offset: 0.0,
            release_mult: 1.0,
        }
    }
}

/// Shared velocity modulation matrix mapping incoming MIDI `NoteOn` / `NoteOff` velocities
/// to amplitude, filter cutoff, filter envelope depth, attack time, sample start offset,
/// and release time.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct VelocityMatrix {
    /// Slope tension curve `[-1.0, 1.0]` applied to normalized velocity (`< 0` concave, `0` linear, `> 0` convex).
    pub vel_curve: f32,
    /// Velocity-to-amplitude depth `[0.0, 1.0]` (`0.0` = unity gain at all velocities, `1.0` = full quadratic range).
    pub vel_to_amp: f32,
    /// Velocity-to-filter-cutoff modulation in semitones `[-60.0, 60.0]`.
    pub vel_to_cutoff_st: f32,
    /// Velocity-to-filter-envelope-amount scaling `[-1.0, 1.0]`.
    pub vel_to_filter_env: f32,
    /// Velocity-to-attack-time scaling `[-1.0, 1.0]` (`> 0` shortens attack on hard hits).
    pub vel_to_attack: f32,
    /// Velocity-to-sample-start offset `[0.0, 1.0]` (skips transient on soft hits).
    pub vel_to_sample_offset: f32,
    /// `NoteOff` velocity-to-release-time scaling `[-1.0, 1.0]`.
    pub release_vel_to_release: f32,
}

impl Default for VelocityMatrix {
    #[inline]
    fn default() -> Self {
        Self::default_synth()
    }
}

impl VelocityMatrix {
    /// Canonical default velocity matrix for pitched synthesizers (`vel_to_amp = 0.70`).
    #[inline]
    #[must_use]
    pub const fn default_synth() -> Self {
        Self {
            vel_curve: 0.0,
            vel_to_amp: DEFAULT_SYNTH_VEL_TO_AMP,
            vel_to_cutoff_st: 0.0,
            vel_to_filter_env: 0.0,
            vel_to_attack: 0.0,
            vel_to_sample_offset: 0.0,
            release_vel_to_release: 0.0,
        }
    }

    /// Canonical default velocity matrix for samplers and drum machines (`vel_to_amp = 0.85`).
    #[inline]
    #[must_use]
    pub const fn default_sampler_or_drum() -> Self {
        Self {
            vel_curve: 0.0,
            vel_to_amp: DEFAULT_SAMPLER_VEL_TO_AMP,
            vel_to_cutoff_st: 0.0,
            vel_to_filter_env: 0.0,
            vel_to_attack: 0.0,
            vel_to_sample_offset: 0.0,
            release_vel_to_release: 0.0,
        }
    }

    /// Normalizes a MIDI velocity scalar that may be expressed either in `[0.0, 1.0]` (or float gain `(1.0, 2.0]`)
    /// or as a 7-bit integer value in `(2.0, 127.0]`.
    #[inline]
    #[must_use]
    pub fn normalize_midi_velocity(raw_vel: f32) -> f32 {
        if raw_vel > 2.0 {
            (raw_vel * (1.0 / 127.0)).clamp(0.0, 1.0)
        } else {
            raw_vel.clamp(0.0, 1.0)
        }
    }

    /// Evaluates the velocity matrix for a 7-bit MIDI `NoteOn` velocity (`0..=127`).
    #[inline]
    #[must_use]
    pub fn evaluate(&self, velocity: u8) -> EvaluatedVelocityMod {
        let vel_norm = f32::from(velocity.min(127)) * (1.0 / 127.0);
        self.evaluate_normalized(vel_norm, 0.5)
    }

    /// Evaluates the velocity matrix for an `f32` MIDI `NoteOn` velocity (either `0.0..=1.0` or `0.0..=127.0`).
    #[inline]
    #[must_use]
    pub fn evaluate_midi_velocity(&self, velocity: f32) -> EvaluatedVelocityMod {
        let vel_norm = Self::normalize_midi_velocity(velocity);
        self.evaluate_normalized(vel_norm, 0.5)
    }

    /// Evaluates the velocity matrix for normalized `NoteOn` velocity (`[0.0, 1.0]`) and
    /// normalized `NoteOff` release velocity (`[0.0, 1.0]`).
    #[inline]
    #[must_use]
    pub fn evaluate_normalized(
        &self,
        vel_norm: f32,
        release_vel_norm: f32,
    ) -> EvaluatedVelocityMod {
        let v_clamped = vel_norm.clamp(0.0, 1.0);
        let v_s = eval_tension_curve(v_clamped, self.vel_curve);

        let vel_to_amp = self.vel_to_amp.clamp(0.0, 1.0);
        let amp_gain = (1.0 - vel_to_amp) + vel_to_amp * (v_s * v_s);

        let cutoff_offset_st = v_s
            * self
                .vel_to_cutoff_st
                .clamp(-MAX_VEL_TO_CUTOFF_ST, MAX_VEL_TO_CUTOFF_ST);

        let f_env_depth = self.vel_to_filter_env.clamp(-1.0, 1.0);
        let filter_env_scale = if f_env_depth >= 0.0 {
            (1.0 - f_env_depth) + f_env_depth * v_s
        } else {
            let abs_d = -f_env_depth;
            (1.0 - abs_d) + abs_d * (1.0 - v_s)
        };

        let atk_depth = self.vel_to_attack.clamp(-1.0, 1.0);
        let attack_mult = if atk_depth.abs() < 1e-6 {
            1.0
        } else {
            fast_exp2(-v_s * atk_depth * VEL_TO_ATTACK_OCTAVES)
        };

        let sample_start_offset = (1.0 - v_s) * self.vel_to_sample_offset.clamp(0.0, 1.0);
        let release_mult = self.evaluate_release_normalized(release_vel_norm);

        EvaluatedVelocityMod {
            shaped_velocity: v_s,
            amp_gain,
            cutoff_offset_st,
            filter_env_scale,
            attack_mult,
            sample_start_offset,
            release_mult,
        }
    }

    /// Evaluates the release time multiplier for a 7-bit MIDI `NoteOff` velocity (`0..=127`).
    #[inline]
    #[must_use]
    pub fn evaluate_release(&self, release_velocity: u8) -> f32 {
        let rel_norm = f32::from(release_velocity.min(127)) * (1.0 / 127.0);
        self.evaluate_release_normalized(rel_norm)
    }

    /// Evaluates the release time multiplier for a normalized `NoteOff` velocity in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn evaluate_release_normalized(&self, release_vel_norm: f32) -> f32 {
        let rel_depth = self.release_vel_to_release.clamp(-1.0, 1.0);
        if rel_depth.abs() < 1e-6 {
            1.0
        } else {
            let r_clamped = release_vel_norm.clamp(0.0, 1.0);
            fast_exp2(-r_clamped * rel_depth * RELEASE_VEL_OCTAVES)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_velocity_matrix_unity_amp_when_vel_to_amp_is_zero() {
        let matrix = VelocityMatrix {
            vel_curve: 0.0,
            vel_to_amp: 0.0,
            vel_to_cutoff_st: 36.0,
            vel_to_filter_env: 0.5,
            vel_to_attack: 0.8,
            vel_to_sample_offset: 0.25,
            release_vel_to_release: 0.5,
        };

        let low = matrix.evaluate(20);
        let high = matrix.evaluate(127);

        assert!((low.amp_gain - 1.0).abs() < 1e-6);
        assert!((high.amp_gain - 1.0).abs() < 1e-6);
        assert!(high.cutoff_offset_st > low.cutoff_offset_st + 25.0);
        assert!(
            low.attack_mult / high.attack_mult >= 3.5,
            "Expected >= 3.5x faster attack multiplier at vel=127 vs vel=20, got {} / {}",
            low.attack_mult,
            high.attack_mult
        );
        assert!(low.sample_start_offset > 0.15);
        assert!(high.sample_start_offset.abs() < 1e-6);
    }

    #[test]
    fn test_velocity_matrix_quadratic_amp_dynamic_range() {
        let matrix = VelocityMatrix {
            vel_to_amp: 1.0,
            ..VelocityMatrix::default_synth()
        };
        let zero = matrix.evaluate(0);
        let mid = matrix.evaluate(64);
        let max = matrix.evaluate(127);

        assert!(zero.amp_gain.abs() < 1e-6);
        assert!((mid.amp_gain - (64.0_f32 / 127.0).powi(2)).abs() < 1e-4);
        assert!((max.amp_gain - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_velocity_matrix_amp_cutoff_and_attack_scaling() {
        let matrix = VelocityMatrix {
            vel_to_amp: 1.0,
            vel_to_cutoff_st: 24.0,
            vel_to_attack: 0.8,
            ..VelocityMatrix::default_synth()
        };
        let soft = matrix.evaluate(20);
        let loud = matrix.evaluate(127);

        let amp_ratio_db = 20.0 * libm::log10f(loud.amp_gain / soft.amp_gain.max(1e-6));
        assert!(
            amp_ratio_db > 15.0,
            "Loud vs soft velocity amp gain difference must exceed 15 dB, got {amp_ratio_db}"
        );
        assert!(
            loud.cutoff_offset_st - soft.cutoff_offset_st > 18.0,
            "Loud vs soft cutoff offset must differ by > 18 semitones"
        );
        assert!(
            loud.attack_mult < soft.attack_mult * 0.65,
            "Loud velocity must have significantly faster attack multiplier than soft velocity"
        );
    }
}
