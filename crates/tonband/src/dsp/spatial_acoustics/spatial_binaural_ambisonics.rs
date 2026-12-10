use core::f32::consts::{FRAC_1_SQRT_2, PI};

use super::SpatialPosition3D;

/// Average human spherical head radius in meters ($8.75\text{ cm}$) for Woodworth ITD model.
pub const WOODWORTH_HEAD_RADIUS_M: f32 = 0.0875;
/// Speed of sound in dry air at $20\,^\circ\text{C}$ in meters per second.
pub const SPEED_OF_SOUND_MPS: f32 = 343.0;
/// Spherical head-shadow ILD high-shelf transition frequency in Hz ($1.8\text{ kHz}$).
pub const HEAD_SHADOW_SHELF_HZ: f32 = 1_800.0;
/// Subwoofer LFE 2nd-order Linkwitz-Riley lowpass crossover frequency in Hz ($120\text{ Hz}$).
pub const LFE_LOWPASS_CUTOFF_HZ: f32 = 120.0;
/// Fixed circular delay buffer length in samples per ear (power of two for bitmask indexing).
pub const BINAURAL_DELAY_RING_LEN: usize = 128;

const BINAURAL_DELAY_RING_MASK: usize = BINAURAL_DELAY_RING_LEN - 1;

/// First-Order Ambisonic (FOA) 4-channel B-format sample in ACN-SN3D order `(W, Y, Z, X)`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FoaSample {
    /// ACN 0: Omnidirectional pressure component ($W = s$).
    pub w: f32,
    /// ACN 1: Left-Right dipole component ($Y = s \sin\theta \cos\phi$, where $\theta > 0$ is Left).
    pub y: f32,
    /// ACN 2: Up-Down dipole component ($Z = s \sin\phi$, where $\phi > 0$ is Up).
    pub z: f32,
    /// ACN 3: Front-Back dipole component ($X = s \cos\theta \cos\phi$, where $\theta = 0$ is Front).
    pub x: f32,
}

/// 16-channel Third-Order Ambisonic (HOA3) sample array in ACN-SN3D order (`0..16`).
pub type Hoa3ChannelSample = [f32; 16];

/// First-Order Ambisonic (FOA) ACN-SN3D encoder.
#[derive(Debug, Clone, Copy, Default)]
pub struct FoaEncoder;

impl FoaEncoder {
    /// Encodes a mono sample at spherical `(azimuth_rad, elevation_rad)` into ACN-SN3D FOA.
    #[inline]
    #[must_use]
    pub fn encode_mono(sample: f32, azimuth_rad: f32, elevation_rad: f32) -> FoaSample {
        let cos_el = libm::cosf(elevation_rad);
        FoaSample {
            w: sample,
            y: sample * libm::sinf(azimuth_rad) * cos_el,
            z: sample * libm::sinf(elevation_rad),
            x: sample * libm::cosf(azimuth_rad) * cos_el,
        }
    }

    /// Encodes a mono sample positioned at 3D Cartesian coordinates `(x_front, y_left, z_up)`.
    #[inline]
    #[must_use]
    pub fn encode_cartesian(sample: f32, pos: SpatialPosition3D) -> FoaSample {
        let r = pos.length();
        if r < 1e-6 {
            return FoaSample {
                w: sample,
                y: 0.0,
                z: 0.0,
                x: sample,
            };
        }
        let inv_r = 1.0 / r;
        FoaSample {
            w: sample,
            y: sample * pos.y * inv_r,
            z: sample * pos.z * inv_r,
            x: sample * pos.x * inv_r,
        }
    }
}

/// Third-Order Ambisonic (HOA Order 3, 16 channels) ACN-SN3D encoder.
#[derive(Debug, Clone, Copy, Default)]
pub struct HoaOrder3Encoder;

impl HoaOrder3Encoder {
    /// Encodes a mono sample at `(azimuth_rad, elevation_rad)` into 16 ACN-SN3D channels.
    #[must_use]
    pub fn encode_mono(sample: f32, azimuth_rad: f32, elevation_rad: f32) -> Hoa3ChannelSample {
        let (cos_el, sin_el) = (libm::cosf(elevation_rad), libm::sinf(elevation_rad));
        let (cos_el2, sin_el2) = (cos_el * cos_el, sin_el * sin_el);
        let cos_el3 = cos_el2 * cos_el;
        let (sin_az, cos_az) = (libm::sinf(azimuth_rad), libm::cosf(azimuth_rad));
        let (sin_2az, cos_2az) = (2.0 * sin_az * cos_az, cos_az * cos_az - sin_az * sin_az);
        let sin_3az = sin_az * (3.0 * cos_az * cos_az - sin_az * sin_az);
        let cos_3az = cos_az * (cos_az * cos_az - 3.0 * sin_az * sin_az);
        let (p3_1, sin_2el) = (5.0 * sin_el2 - 1.0, 2.0 * sin_el * cos_el);
        [
            sample,
            sample * sin_az * cos_el,
            sample * sin_el,
            sample * cos_az * cos_el,
            sample * 0.866_025_4 * sin_2az * cos_el2,
            sample * 0.866_025_4 * sin_az * sin_2el,
            sample * 0.5 * (3.0 * sin_el2 - 1.0),
            sample * 0.866_025_4 * cos_az * sin_2el,
            sample * 0.866_025_4 * cos_2az * cos_el2,
            sample * 0.790_569_4 * sin_3az * cos_el3,
            sample * 1.936_491_7 * sin_2az * sin_el * cos_el2,
            sample * 0.612_372_4 * sin_az * cos_el * p3_1,
            sample * 0.5 * sin_el * (5.0 * sin_el2 - 3.0),
            sample * 0.612_372_4 * cos_az * cos_el * p3_1,
            sample * 1.936_491_7 * cos_2az * sin_el * cos_el2,
            sample * 0.790_569_4 * cos_3az * cos_el3,
        ]
    }
}

/// Unit 3D rotation quaternion $(w, x, y, z)$ for IMU head-tracking orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quaternion3D {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Default for Quaternion3D {
    #[inline]
    fn default() -> Self {
        Self::identity()
    }
}

impl Quaternion3D {
    /// Returns the identity unit quaternion $(1, 0, 0, 0)$.
    #[inline]
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            w: 1.0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }

    /// Constructs a normalized head orientation quaternion from listener Euler angles.
    #[must_use]
    pub fn from_yaw_pitch_roll(yaw_right_rad: f32, pitch_up_rad: f32, roll_cw_rad: f32) -> Self {
        let (cy, sy) = (
            libm::cosf(-0.5 * yaw_right_rad),
            libm::sinf(-0.5 * yaw_right_rad),
        );
        let (cp, sp) = (
            libm::cosf(-0.5 * pitch_up_rad),
            libm::sinf(-0.5 * pitch_up_rad),
        );
        let (cr, sr) = (libm::cosf(0.5 * roll_cw_rad), libm::sinf(0.5 * roll_cw_rad));
        Self {
            w: cr * cp * cy + sr * sp * sy,
            x: sr * cp * cy - cr * sp * sy,
            y: cr * sp * cy + sr * cp * sy,
            z: cr * cp * sy - sr * sp * cy,
        }
        .normalized()
    }

    /// Returns the normalized unit quaternion.
    #[inline]
    #[must_use]
    pub fn normalized(self) -> Self {
        let norm_sq = self.w * self.w + self.x * self.x + self.y * self.y + self.z * self.z;
        if norm_sq <= 1e-12 {
            return Self::identity();
        }
        let inv = 1.0 / libm::sqrtf(norm_sq);
        Self {
            w: self.w * inv,
            x: self.x * inv,
            y: self.y * inv,
            z: self.z * inv,
        }
    }

    /// Returns the inverse (conjugate) unit quaternion $q^{-1} = (w, -x, -y, -z)$.
    #[inline]
    #[must_use]
    pub fn inverse(&self) -> Self {
        let q = self.normalized();
        Self {
            w: q.w,
            x: -q.x,
            y: -q.y,
            z: -q.z,
        }
    }

    /// Rotates a 3D directional vector `(x_front, y_left, z_up)` by `q * v * q^-1`.
    #[inline]
    #[must_use]
    pub const fn rotate_direction(&self, x_front: f32, y_left: f32, z_up: f32) -> (f32, f32, f32) {
        let tx = 2.0 * (self.y * z_up - self.z * y_left);
        let ty = 2.0 * (self.z * x_front - self.x * z_up);
        let tz = 2.0 * (self.x * y_left - self.y * x_front);
        (
            x_front + self.w * tx + (self.y * tz - self.z * ty),
            y_left + self.w * ty + (self.z * tx - self.x * tz),
            z_up + self.w * tz + (self.x * ty - self.y * tx),
        )
    }
}

/// Rotates a world-space [`FoaSample`] into the listener's head-local coordinate frame
/// by applying the inverse head-tracking quaternion $q_{\text{head}}^{-1}$.
#[inline]
#[must_use]
pub fn rotate_ambisonic_field_by_head_quaternion(
    foa: FoaSample,
    q_head: Quaternion3D,
) -> FoaSample {
    let (x_rot, y_rot, z_rot) = q_head.inverse().rotate_direction(foa.x, foa.y, foa.z);
    FoaSample {
        w: foa.w,
        y: y_rot,
        z: z_rot,
        x: x_rot,
    }
}

/// Precomputed per-direction HRTF coefficients for zero-transcendental per-sample binaural decode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinauralPanCoeffs {
    pub delay_l: f32,
    pub delay_r: f32,
    pub shelf_alpha: f32,
    pub low_l: f32,
    pub low_r: f32,
    pub hf_l: f32,
    pub hf_r: f32,
    pub pinna_blend: f32,
    pub pinna_b1: f32,
    pub pinna_b2: f32,
}

/// Pure-Rust zero-allocation Binaural HRTF decoder converting head-rotated FOA into stereo `(L, R)`.
#[derive(Debug, Clone)]
pub struct BinauralHrtfDecoder {
    pub sample_rate: f32,
    pub delay_buf_l: [f32; BINAURAL_DELAY_RING_LEN],
    pub delay_buf_r: [f32; BINAURAL_DELAY_RING_LEN],
    pub write_pos: usize,
    lp_state_l: f32,
    lp_state_r: f32,
    pinna_z1_l: f32,
    pinna_z2_l: f32,
    pinna_z1_r: f32,
    pinna_z2_r: f32,
    last_azimuth_rad: f32,
    last_elevation_rad: f32,
}

impl BinauralHrtfDecoder {
    /// Creates a new zero-allocation [`BinauralHrtfDecoder`] for `sample_rate`.
    #[must_use]
    pub const fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000.0),
            delay_buf_l: [0.0; BINAURAL_DELAY_RING_LEN],
            delay_buf_r: [0.0; BINAURAL_DELAY_RING_LEN],
            write_pos: 0,
            lp_state_l: 0.0,
            lp_state_r: 0.0,
            pinna_z1_l: 0.0,
            pinna_z2_l: 0.0,
            pinna_z1_r: 0.0,
            pinna_z2_r: 0.0,
            last_azimuth_rad: 0.0,
            last_elevation_rad: 0.0,
        }
    }

    /// Clears all internal delay lines and filter states without allocating.
    pub const fn reset(&mut self) {
        *self = Self::new(self.sample_rate);
    }

    /// Updates the operating sample rate and clears filter state with zero allocations.
    pub const fn set_sample_rate(&mut self, sample_rate: f32) {
        *self = Self::new(sample_rate);
    }

    /// Precomputes Woodworth ITD, head-shadow ILD shelf, and pinna elevation notch coefficients.
    #[inline]
    #[must_use]
    pub fn compute_pan_coeffs(&self, azimuth_rad: f32, elevation_rad: f32) -> BinauralPanCoeffs {
        let az = if azimuth_rad.is_finite() {
            azimuth_rad
        } else {
            0.0
        };
        let el = if elevation_rad.is_finite() {
            elevation_rad
        } else {
            0.0
        };
        let itd_samples = (Self::woodworth_itd_seconds(az) * self.sample_rate).clamp(0.0, 120.0);
        let (delay_l, delay_r) = if az >= 0.0 {
            (0.0, itd_samples)
        } else {
            (itd_samples, 0.0)
        };
        let omega = (2.0 * PI * HEAD_SHADOW_SHELF_HZ) / self.sample_rate;
        let shelf_alpha = omega / (1.0 + omega);
        let sin_el = libm::sinf(el);
        let lateral = libm::sinf(az) * libm::cosf(el);
        let low_l = (1.0 + 0.14 * lateral).clamp(0.5, 1.4);
        let low_r = (1.0 - 0.14 * lateral).clamp(0.5, 1.4);
        let hf_l = (1.0 + 0.68 * lateral).clamp(0.18, 1.85);
        let hf_r = (1.0 - 0.68 * lateral).clamp(0.18, 1.85);
        let el_mix = sin_el.abs().clamp(0.0, 1.0);
        let (pinna_blend, pinna_b1, pinna_b2) = if el_mix > 1e-4 {
            let notch_hz = (8_000.0 + 2_500.0 * sin_el).clamp(5_000.0, 11_000.0);
            let cos_w0 = libm::cosf((2.0 * PI * notch_hz) / self.sample_rate);
            let r_p = 0.88_f32;
            (0.25 * el_mix, 2.0 * (r_p - 1.0) * cos_w0, 1.0 - r_p * r_p)
        } else {
            (0.0, 0.0, 0.0)
        };
        BinauralPanCoeffs {
            delay_l,
            delay_r,
            shelf_alpha,
            low_l,
            low_r,
            hf_l,
            hf_r,
            pinna_blend,
            pinna_b1,
            pinna_b2,
        }
    }

    /// Decodes a single mono sample into binaural `(left, right)` using precomputed [`BinauralPanCoeffs`]
    /// with zero per-sample transcendental calls or heap allocations.
    #[inline]
    pub fn decode_mono_with_coeffs(&mut self, mono: f32, coeffs: &BinauralPanCoeffs) -> (f32, f32) {
        let wp = self.write_pos & BINAURAL_DELAY_RING_MASK;
        self.delay_buf_l[wp] = mono;
        self.delay_buf_r[wp] = mono;
        let delayed_l = Self::read_fractional_delay(&self.delay_buf_l, wp, coeffs.delay_l);
        let delayed_r = Self::read_fractional_delay(&self.delay_buf_r, wp, coeffs.delay_r);
        self.write_pos = (wp + 1) & BINAURAL_DELAY_RING_MASK;

        self.lp_state_l += coeffs.shelf_alpha * (delayed_l - self.lp_state_l);
        self.lp_state_r += coeffs.shelf_alpha * (delayed_r - self.lp_state_r);

        let mut out_l =
            coeffs.low_l * self.lp_state_l + coeffs.hf_l * (delayed_l - self.lp_state_l);
        let mut out_r =
            coeffs.low_r * self.lp_state_r + coeffs.hf_r * (delayed_r - self.lp_state_r);

        if coeffs.pinna_blend > 0.0 {
            let nl = out_l + coeffs.pinna_b1 * self.pinna_z1_l + coeffs.pinna_b2 * self.pinna_z2_l;
            self.pinna_z2_l = self.pinna_z1_l;
            self.pinna_z1_l = out_l;
            let nr = out_r + coeffs.pinna_b1 * self.pinna_z1_r + coeffs.pinna_b2 * self.pinna_z2_r;
            self.pinna_z2_r = self.pinna_z1_r;
            self.pinna_z1_r = out_r;
            let blend = coeffs.pinna_blend;
            out_l += (nl - out_l) * blend;
            out_r += (nr - out_r) * blend;
        }
        (out_l, out_r)
    }

    /// Computes Woodworth spherical-head Interaural Time Difference in seconds.
    #[inline]
    #[must_use]
    pub fn woodworth_itd_seconds(azimuth_rad: f32) -> f32 {
        let abs_az = azimuth_rad.abs().min(PI);
        let lat_theta = if abs_az > 0.5 * PI {
            PI - abs_az
        } else {
            abs_az
        };
        (WOODWORTH_HEAD_RADIUS_M / SPEED_OF_SOUND_MPS) * (lat_theta + libm::sinf(lat_theta))
    }

    /// Decodes a single [`FoaSample`] into binaural headphone `(left, right)` samples with 0 allocations.
    #[inline]
    pub fn decode_sample(&mut self, foa: FoaSample) -> (f32, f32) {
        let (ix, iy, iz) = (foa.w * foa.x, foa.w * foa.y, foa.w * foa.z);
        let (azimuth, elevation) = if ix * ix + iy * iy + iz * iz > 1e-16 {
            let az = libm::atan2f(iy, ix);
            let el = libm::atan2f(iz, libm::sqrtf(ix * ix + iy * iy));
            self.last_azimuth_rad = az;
            self.last_elevation_rad = el;
            (az, el)
        } else {
            (self.last_azimuth_rad, self.last_elevation_rad)
        };

        let wp = self.write_pos & BINAURAL_DELAY_RING_MASK;
        self.delay_buf_l[wp] = foa.w;
        self.delay_buf_r[wp] = foa.w;
        let itd_samples =
            (Self::woodworth_itd_seconds(azimuth) * self.sample_rate).clamp(0.0, 120.0);
        let (delay_l, delay_r) = if azimuth >= 0.0 {
            (0.0, itd_samples)
        } else {
            (itd_samples, 0.0)
        };
        let delayed_l = Self::read_fractional_delay(&self.delay_buf_l, wp, delay_l);
        let delayed_r = Self::read_fractional_delay(&self.delay_buf_r, wp, delay_r);
        self.write_pos = (wp + 1) & BINAURAL_DELAY_RING_MASK;

        let omega = (2.0 * PI * HEAD_SHADOW_SHELF_HZ) / self.sample_rate;
        let alpha = omega / (1.0 + omega);
        self.lp_state_l += alpha * (delayed_l - self.lp_state_l);
        self.lp_state_r += alpha * (delayed_r - self.lp_state_r);

        let lateral = libm::sinf(azimuth) * libm::cosf(elevation);
        let low_l = (1.0 + 0.14 * lateral).clamp(0.5, 1.4);
        let low_r = (1.0 - 0.14 * lateral).clamp(0.5, 1.4);
        let hf_l = (1.0 + 0.68 * lateral).clamp(0.18, 1.85);
        let hf_r = (1.0 - 0.68 * lateral).clamp(0.18, 1.85);
        let mut out_l = low_l * self.lp_state_l + hf_l * (delayed_l - self.lp_state_l);
        let mut out_r = low_r * self.lp_state_r + hf_r * (delayed_r - self.lp_state_r);

        let el_mix = libm::sinf(elevation).abs().clamp(0.0, 1.0);
        if el_mix > 1e-4 {
            let notch_hz = (8_000.0 + 2_500.0 * libm::sinf(elevation)).clamp(5_000.0, 11_000.0);
            let cos_w0 = libm::cosf((2.0 * PI * notch_hz) / self.sample_rate);
            let r_p = 0.88_f32;
            let nl = out_l - 2.0 * cos_w0 * self.pinna_z1_l
                + self.pinna_z2_l
                + 2.0 * r_p * cos_w0 * self.pinna_z1_l
                - r_p * r_p * self.pinna_z2_l;
            self.pinna_z2_l = self.pinna_z1_l;
            self.pinna_z1_l = out_l;
            let nr = out_r - 2.0 * cos_w0 * self.pinna_z1_r
                + self.pinna_z2_r
                + 2.0 * r_p * cos_w0 * self.pinna_z1_r
                - r_p * r_p * self.pinna_z2_r;
            self.pinna_z2_r = self.pinna_z1_r;
            self.pinna_z1_r = out_r;
            let blend = 0.25 * el_mix;
            out_l = out_l * (1.0 - blend) + nl * blend;
            out_r = out_r * (1.0 - blend) + nr * blend;
        }
        (out_l, out_r)
    }

    /// Decodes a block of [`FoaSample`]s into `out_l` and `out_r` with zero heap allocations.
    pub fn decode_block(&mut self, foa_block: &[FoaSample], out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = foa_block.len().min(out_l.len()).min(out_r.len());
        for i in 0..frames {
            let (l, r) = self.decode_sample(foa_block[i]);
            out_l[i] = l;
            out_r[i] = r;
        }
    }

    #[inline]
    const fn read_fractional_delay(
        ring: &[f32; BINAURAL_DELAY_RING_LEN],
        write_pos: usize,
        delay_samples: f32,
    ) -> f32 {
        if delay_samples <= 1e-6 {
            return ring[write_pos & BINAURAL_DELAY_RING_MASK];
        }
        let d_int = delay_samples as usize;
        let frac = delay_samples - (d_int as f32);
        let idx0 = (write_pos + BINAURAL_DELAY_RING_LEN - d_int) & BINAURAL_DELAY_RING_MASK;
        let idx1 = (write_pos + BINAURAL_DELAY_RING_LEN - d_int - 1) & BINAURAL_DELAY_RING_MASK;
        ring[idx0] * (1.0 - frac) + ring[idx1] * frac
    }
}

/// Multi-speaker surround / immersive bed layout configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeakerBedLayout {
    Surround5_1,
    Surround7_1,
    Atmos7_1_4,
}

impl SpeakerBedLayout {
    /// Returns the total discrete hardware speaker channel count (`6`, `8`, or `12`).
    #[inline]
    #[must_use]
    pub const fn channel_count(self) -> usize {
        match self {
            Self::Surround5_1 => 6,
            Self::Surround7_1 => 8,
            Self::Atmos7_1_4 => 12,
        }
    }
}

/// Zero-allocation Ambisonic / VBAP multi-speaker bed decoder with 2nd-order `120 Hz` LFE lowpass.
#[derive(Debug, Clone)]
pub struct SpeakerBedDecoder {
    pub layout: SpeakerBedLayout,
    pub sample_rate: f32,
    lfe_lp1: f32,
    lfe_lp2: f32,
}

impl SpeakerBedDecoder {
    /// Creates a new [`SpeakerBedDecoder`] for `layout` at `sample_rate`.
    #[must_use]
    pub const fn new(layout: SpeakerBedLayout, sample_rate: f32) -> Self {
        Self {
            layout,
            sample_rate: sample_rate.max(8_000.0),
            lfe_lp1: 0.0,
            lfe_lp2: 0.0,
        }
    }

    /// Decodes a single [`FoaSample`] into `out_channels` (`L, R, C, LFE, Ls, Rs[, Lrs, Rrs[, Ltf, Rtf, Ltr, Rtr]]`).
    pub fn decode_frame(&mut self, foa: FoaSample, out_channels: &mut [f32]) {
        const DIRS: [(f32, f32, f32); 12] = [
            (0.866_025_4, 0.5, 0.0),
            (0.866_025_4, -0.5, 0.0),
            (1.0, 0.0, 0.0),
            (0.0, 0.0, 0.0),
            (-0.342_020_15, 0.939_692_6, 0.0),
            (-0.342_020_15, -0.939_692_6, 0.0),
            (-0.866_025_4, 0.5, 0.0),
            (-0.866_025_4, -0.5, 0.0),
            (0.5, 0.5, FRAC_1_SQRT_2),
            (0.5, -0.5, FRAC_1_SQRT_2),
            (-0.5, 0.5, FRAC_1_SQRT_2),
            (-0.5, -0.5, FRAC_1_SQRT_2),
        ];
        let omega_lfe = (2.0 * PI * LFE_LOWPASS_CUTOFF_HZ) / self.sample_rate;
        let alpha_lfe = omega_lfe / (1.0 + omega_lfe);
        self.lfe_lp1 += alpha_lfe * (foa.w - self.lfe_lp1);
        self.lfe_lp2 += alpha_lfe * (self.lfe_lp1 - self.lfe_lp2);

        let count = self.layout.channel_count().min(out_channels.len());
        for (ch, out) in out_channels.iter_mut().enumerate().take(count) {
            if ch == 3 {
                *out = self.lfe_lp2 * FRAC_1_SQRT_2;
            } else {
                let (ux, uy, uz) = DIRS[ch];
                *out = 0.5 * (foa.w + ux * foa.x + uy * foa.y + uz * foa.z);
            }
        }
    }
}
