//! 3D Spatial Acoustics, Orbit Dynamics, and Doppler Processing for Tona.
//!
//! Provides zero-allocation real-time DSP models for:
//! - 3D Distance attenuation (air absorption lowpass filter curve, distance scaling)
//! - Near-field proximity bass boost (low-shelf pressure coupling)
//! - Azimuthal & orbital spatial orientation with constant-power panning
//! - Rotational Doppler pitch modulation and stator/rotor whoosh synthesis

use core::f32::consts::PI;

/// Binaural HRTF, 1st/3rd-order ACN-SN3D Ambisonics, IMU quaternion rotation, and surround beds.
pub mod spatial_binaural_ambisonics;
pub use spatial_binaural_ambisonics::*;
/// SIMD 3D game-audio acoustics (ISO 9613-1 air absorption, occlusion/cabin LPF, 343 m/s delay).
pub mod game_spatial;
pub use game_spatial::*;

/// Normalizes an angle in radians into the range `[0.0, 2.0 * PI)`.
#[must_use]
pub fn normalize_angle(angle: f32) -> f32 {
    let two_pi = 2.0 * PI;
    let wrapped = angle % two_pi;
    if wrapped < 0.0 {
        wrapped + two_pi
    } else {
        wrapped
    }
}

/// Calculates the shortest angular distance in radians between two angles on a circle.
/// Result is always in `[0.0, PI]`.
#[must_use]
pub fn shortest_angular_distance(a: f32, b: f32) -> f32 {
    let two_pi = 2.0 * PI;
    let diff = (normalize_angle(a) - normalize_angle(b)).abs();
    if diff > PI { two_pi - diff } else { diff }
}

/// Calculates the signed angular distance from `from_angle` to `to_angle`.
/// Result is in `(-PI, PI]`. Positive means counter-clockwise.
#[must_use]
pub fn signed_angular_distance(from_angle: f32, to_angle: f32) -> f32 {
    let two_pi = 2.0 * PI;
    let mut diff = (normalize_angle(to_angle) - normalize_angle(from_angle)) % two_pi;
    if diff > PI {
        diff -= two_pi;
    } else if diff < -PI {
        diff += two_pi;
    }
    diff
}

/// Computes constant-power stereo panning gains from a normalized pan position in `[-1.0, 1.0]`.
/// Preserves perceived energy according to $L^2 + R^2 \equiv 1.0$.
#[must_use]
pub fn equal_power_pan(pan: f32) -> (f32, f32) {
    let clamped_pan = pan.clamp(-1.0, 1.0);
    // Transform from [-1.0, 1.0] to [0.0, PI / 2.0]
    let angle = (clamped_pan + 1.0) * (PI * 0.25);
    (libm::cosf(angle), libm::sinf(angle))
}

/// Distance attenuation model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceModel {
    /// Natural inverse distance falloff: $1 / (1 + d)$.
    Inverse,
    /// Atmospheric exponential absorption roll-off.
    Exponential,
    /// Linear clamping between minimum and maximum distances.
    Linear,
}

/// 3D Spatial Position in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialPosition3D {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl SpatialPosition3D {
    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[must_use]
    pub fn length(&self) -> f32 {
        libm::sqrtf(self.x * self.x + self.y * self.y + self.z * self.z)
    }

    #[must_use]
    pub fn distance_to(&self, other: &Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        libm::sqrtf(dx * dx + dy * dy + dz * dz)
    }

    /// Converts Cartesian position to spherical azimuth and elevation relative to origin.
    #[must_use]
    pub fn to_spherical(&self) -> (f32, f32, f32) {
        let r = self.length();
        if r < 1e-6 {
            return (0.0, 0.0, 0.0);
        }
        let azimuth = libm::atan2f(self.x, self.z);
        let elevation = libm::acosf((self.y / r).clamp(-1.0, 1.0));
        (azimuth, elevation, r)
    }
}

/// Configuration settings for 3D Orbit & Zoom acoustic processing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitAcousticsConfig {
    pub min_distance: f32,
    pub max_distance: f32,
    pub min_filter_cutoff_hz: f32,
    pub max_filter_cutoff_hz: f32,
    pub nominal_rotation_speed: f32,
    pub max_proximity_bass_boost_db: f32,
}

impl Default for OrbitAcousticsConfig {
    fn default() -> Self {
        Self {
            min_distance: 3.5,
            max_distance: 22.0,
            min_filter_cutoff_hz: 750.0,
            max_filter_cutoff_hz: 12500.0,
            nominal_rotation_speed: 0.18,
            max_proximity_bass_boost_db: 6.8,
        }
    }
}

/// Resulting acoustic parameters derived from camera zoom distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomAcousticsResult {
    pub clamped_distance: f32,
    pub proximity: f32,
    pub filter_cutoff_hz: f32,
    pub bass_boost_db: f32,
    pub reverb_wet: f32,
    pub core_hum_gain: f32,
    pub distance_attenuation: f32,
}

/// Definition of an orbiting audio source or slice stem.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSource3D {
    pub center_angle: f32,
    pub arc_span: f32,
    pub base_frequency_hz: f32,
    pub nominal_gain: f32,
}

impl OrbitSource3D {
    #[must_use]
    pub const fn new(
        center_angle: f32,
        arc_span: f32,
        base_frequency_hz: f32,
        nominal_gain: f32,
    ) -> Self {
        Self {
            center_angle,
            arc_span,
            base_frequency_hz,
            nominal_gain,
        }
    }
}

/// Per-stem spatial and Doppler acoustic state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitStemAcoustics {
    pub weight: f32,
    pub pan: f32,
    pub pan_left: f32,
    pub pan_right: f32,
    pub doppler_factor: f32,
    pub effective_frequency_hz: f32,
}

/// Resulting rotary acoustics for the entire orbiting scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotationAcousticsResult {
    pub relative_angle: f32,
    pub angular_delta: f32,
    pub angular_speed: f32,
    pub whoosh_gain: f32,
    pub whoosh_freq_hz: f32,
    pub tempo_multiplier: f32,
}

/// Real-time 3D Orbit and Zoom Acoustics Processor.
#[derive(Debug, Clone, Copy)]
pub struct OrbitAcousticsProcessor {
    pub config: OrbitAcousticsConfig,
    pub prev_relative_angle: Option<f32>,
    pub smoothed_angular_speed: f32,
}

impl OrbitAcousticsProcessor {
    #[must_use]
    pub const fn new(config: OrbitAcousticsConfig) -> Self {
        Self {
            config,
            prev_relative_angle: None,
            smoothed_angular_speed: config.nominal_rotation_speed,
        }
    }

    /// Evaluates camera distance and computes dynamic lowpass cutoff, bass boost, and reverb mix.
    #[must_use]
    pub fn process_zoom(&self, distance: f32) -> ZoomAcousticsResult {
        let valid_dist = if distance.is_finite() { distance } else { 8.0 };
        let clamped = valid_dist.clamp(self.config.min_distance, self.config.max_distance);
        let proximity = (self.config.max_distance - clamped)
            / (self.config.max_distance - self.config.min_distance);

        // Exponential lowpass cutoff sweep
        let cutoff_ratio = self.config.max_filter_cutoff_hz / self.config.min_filter_cutoff_hz;
        let filter_cutoff_hz =
            self.config.min_filter_cutoff_hz * libm::powf(cutoff_ratio, proximity);

        // Near-field bass boost
        let bass_boost_db = if proximity > 0.15 {
            (proximity - 0.15) * self.config.max_proximity_bass_boost_db
        } else {
            0.0
        };

        // Reverb wet mix: expansive diffusion when far, dry and visceral when near
        let reverb_wet = (0.10 + (1.0 - proximity) * 0.48).clamp(0.08, 0.65);

        // Resonant core drone hum: active within near proximity
        let core_hum_gain = if proximity > 0.38 {
            libm::powf((proximity - 0.38) / 0.62, 1.6) * 0.26
        } else {
            0.0
        };

        // Natural distance rolloff
        let distance_attenuation = (0.42 + proximity * 0.58).clamp(0.42, 1.0);

        ZoomAcousticsResult {
            clamped_distance: clamped,
            proximity,
            filter_cutoff_hz,
            bass_boost_db,
            reverb_wet,
            core_hum_gain,
            distance_attenuation,
        }
    }

    /// Evaluates donut rotation and camera azimuth to produce rotary dynamics and per-stem acoustics.
    pub fn process_rotation(
        &mut self,
        camera_phi: f32,
        donut_rotation_y: f32,
        delta_time: f32,
        sources: &[OrbitSource3D],
        out_stems: &mut [OrbitStemAcoustics],
    ) -> RotationAcousticsResult {
        let relative_angle = normalize_angle(camera_phi - donut_rotation_y);

        let dt = delta_time.max(0.001);
        let angular_delta = match self.prev_relative_angle {
            Some(prev) => signed_angular_distance(prev, relative_angle),
            None => 0.0,
        };
        self.prev_relative_angle = Some(relative_angle);

        let angular_speed = angular_delta.abs() / dt;
        self.smoothed_angular_speed = self.smoothed_angular_speed_filter(angular_speed);

        // Process each source stem
        for (i, source) in sources.iter().enumerate() {
            if i >= out_stems.len() {
                break;
            }
            let dist_angle = shortest_angular_distance(relative_angle, source.center_angle);
            let falloff = source.arc_span * 0.85;

            let raw_weight: f32 = if dist_angle < falloff {
                f32::midpoint(1.0, libm::cosf((PI * dist_angle) / falloff))
            } else {
                0.0
            };
            let weight = raw_weight.clamp(0.08, 1.0);

            // Spatial panning
            let rel_offset = signed_angular_distance(relative_angle, source.center_angle);
            let pan = libm::sinf(rel_offset).clamp(-0.85, 0.85);
            let (pan_left, pan_right) = equal_power_pan(pan);

            // Doppler frequency shift
            let tangential_motion = -libm::sinf(rel_offset) * angular_delta;
            let doppler_factor = 1.0 + (tangential_motion * 0.20).clamp(-0.035, 0.035);
            let effective_frequency_hz = source.base_frequency_hz * doppler_factor;

            out_stems[i] = OrbitStemAcoustics {
                weight,
                pan,
                pan_left,
                pan_right,
                doppler_factor,
                effective_frequency_hz,
            };
        }

        // Rotary whoosh and tempo scaling
        let whoosh_gain = ((angular_speed / 4.0) * 0.24).clamp(0.0, 0.24);
        let whoosh_freq_hz = (320.0 + angular_speed * 420.0).clamp(280.0, 2600.0);
        let tempo_multiplier =
            (0.75 + (angular_speed / self.config.nominal_rotation_speed) * 0.25).clamp(0.70, 2.40);

        RotationAcousticsResult {
            relative_angle,
            angular_delta,
            angular_speed,
            whoosh_gain,
            whoosh_freq_hz,
            tempo_multiplier,
        }
    }

    fn smoothed_angular_speed_filter(&self, current: f32) -> f32 {
        self.smoothed_angular_speed * 0.90 + current * 0.10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_angle_normalization() {
        assert_eq!(normalize_angle(0.0), 0.0);
        assert!((normalize_angle(PI) - PI).abs() < 1e-6);
        assert!((normalize_angle(PI * 2.5) - PI * 0.5).abs() < 1e-6);
        assert!((normalize_angle(-PI * 0.5) - PI * 1.5).abs() < 1e-6);
    }

    #[test]
    fn test_shortest_angular_distance() {
        assert!((shortest_angular_distance(0.1, 0.2) - 0.1).abs() < 1e-6);
        // Across the 0 / 2*PI seam
        assert!((shortest_angular_distance(0.1, PI * 2.0 - 0.1) - 0.2).abs() < 1e-6);
        assert!((shortest_angular_distance(0.0, PI) - PI).abs() < 1e-6);
    }

    #[test]
    fn test_equal_power_panning_law() {
        let test_pans = [-1.0, -0.75, -0.5, 0.0, 0.5, 0.75, 1.0];
        for pan in test_pans {
            let (l, r) = equal_power_pan(pan);
            let energy = l * l + r * r;
            assert!(
                (energy - 1.0).abs() < 1e-4,
                "Equal power law violated for pan {pan}: {energy}"
            );
        }
    }

    #[test]
    fn test_zoom_acoustics_monotonicity() {
        let processor = OrbitAcousticsProcessor::new(OrbitAcousticsConfig::default());
        let close = processor.process_zoom(3.5);
        let mid = processor.process_zoom(10.0);
        let far = processor.process_zoom(22.0);

        assert!(close.filter_cutoff_hz > mid.filter_cutoff_hz);
        assert!(mid.filter_cutoff_hz > far.filter_cutoff_hz);
        assert!(close.bass_boost_db > far.bass_boost_db);
        assert!(close.reverb_wet < far.reverb_wet);
    }

    #[test]
    fn test_rotation_acoustics_sources() {
        let mut processor = OrbitAcousticsProcessor::new(OrbitAcousticsConfig::default());
        let sources = [
            OrbitSource3D::new(0.51 * PI, 0.26 * PI, 440.0, 0.24), // NTK
            OrbitSource3D::new(1.31 * PI, 1.34 * PI, 55.0, 0.32),  // Team
        ];
        let mut stems = [
            OrbitStemAcoustics {
                weight: 0.0,
                pan: 0.0,
                pan_left: 0.0,
                pan_right: 0.0,
                doppler_factor: 1.0,
                effective_frequency_hz: 440.0,
            },
            OrbitStemAcoustics {
                weight: 0.0,
                pan: 0.0,
                pan_left: 0.0,
                pan_right: 0.0,
                doppler_factor: 1.0,
                effective_frequency_hz: 55.0,
            },
        ];

        // Facing NTK
        let rot = processor.process_rotation(0.51 * PI, 0.0, 0.016, &sources, &mut stems);
        assert_eq!(rot.relative_angle, 0.51 * PI);
        assert!(
            stems[0].weight > stems[1].weight,
            "Facing NTK must make stem 0 dominant"
        );
        assert!(stems[0].pan.abs() < 0.1, "Facing slice should be centered");
    }

    #[test]
    fn test_binaural_hrtf_and_head_tracking_quaternion_rotation() {
        let sr = 48_000.0_f32;
        let frames = 2_048usize;
        let mut decoder_center = BinauralHrtfDecoder::new(sr);
        let q_identity = Quaternion3D::from_yaw_pitch_roll(0.0, 0.0, 0.0);
        for n in 0..frames {
            let t = (n as f32) / sr;
            let sig =
                0.5 * libm::sinf(2.0 * PI * 440.0 * t) + 0.5 * libm::sinf(2.0 * PI * 4_000.0 * t);
            let foa = FoaEncoder::encode_mono(sig, 0.0, 0.0);
            let rotated = rotate_ambisonic_field_by_head_quaternion(foa, q_identity);
            let (l, r) = decoder_center.decode_sample(rotated);
            assert!(
                (l - r).abs() < 1e-5,
                "At 0 deg yaw, L ({l}) and R ({r}) must match"
            );
        }
        let hoa16 = HoaOrder3Encoder::encode_mono(1.0, PI * 0.25, PI / 6.0);
        assert_eq!(hoa16.len(), 16);
        assert!((hoa16[0] - 1.0).abs() < 1e-6);

        let q_yaw_right_45 = Quaternion3D::from_yaw_pitch_roll(PI * 0.25, 0.0, 0.0);
        let mut decoder_rot = BinauralHrtfDecoder::new(sr);
        let (mut out_l, mut out_r) = ([0.0_f32; 2_048], [0.0_f32; 2_048]);
        let (mut hf_energy_l, mut hf_energy_r) = (0.0_f32, 0.0_f32);
        for n in 0..frames {
            let t = (n as f32) / sr;
            let sig =
                0.5 * libm::sinf(2.0 * PI * 440.0 * t) + 0.5 * libm::sinf(2.0 * PI * 4_000.0 * t);
            let foa = FoaEncoder::encode_mono(sig, 0.0, 0.0);
            let (l, r) = decoder_rot.decode_sample(rotate_ambisonic_field_by_head_quaternion(
                foa,
                q_yaw_right_45,
            ));
            out_l[n] = l;
            out_r[n] = r;
            if n >= 256 {
                let (dl, dr) = (out_l[n] - out_l[n - 1], out_r[n] - out_r[n - 1]);
                hf_energy_l += dl * dl;
                hf_energy_r += dr * dr;
            }
        }
        let (mut best_lag, mut best_corr) = (0usize, f32::NEG_INFINITY);
        for lag in 0..48 {
            let mut corr = 0.0_f32;
            for i in 256..(frames - 64) {
                corr += out_l[i] * out_r[i + lag];
            }
            if corr > best_corr {
                best_corr = corr;
                best_lag = lag;
            }
        }
        assert!(best_lag >= 14, "Expected lag >= 14 samples, got {best_lag}");
        let hf_rms_l = libm::sqrtf(hf_energy_l / ((frames - 256) as f32));
        let hf_rms_r = libm::sqrtf(hf_energy_r / ((frames - 256) as f32));
        let ild_db = 20.0 * libm::log10f(hf_rms_l / hf_rms_r.max(1e-9));
        assert!(ild_db > 3.5, "Expected > 3.5 dB ILD, got {ild_db} dB");

        for layout in [
            SpeakerBedLayout::Surround5_1,
            SpeakerBedLayout::Surround7_1,
            SpeakerBedLayout::Atmos7_1_4,
        ] {
            let mut bed = SpeakerBedDecoder::new(layout, sr);
            let ch_count = layout.channel_count();
            let (mut frame_out, mut lfe_energy) = ([0.0_f32; 12], 0.0_f32);
            for n in 0..512 {
                let sub_80hz = libm::sinf(2.0 * PI * 80.0 * (n as f32) / sr);
                let foa = FoaEncoder::encode_mono(sub_80hz, PI * 0.25, PI / 6.0);
                bed.decode_frame(foa, &mut frame_out[..ch_count]);
                lfe_energy += frame_out[3] * frame_out[3];
            }
            assert!(
                lfe_energy > 1.0,
                "Layout {layout:?} must have non-zero LFE energy"
            );
        }
    }
}
