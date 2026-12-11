//! Engine-agnostic physics-manifold continuous scrape & roll Foley kinematics, persistent pair
//! tracking, and seamless procedural loop synthesis (`#![no_std]` + `alloc`, zero RT allocations).
//!
//! Decomposes rigid-body contact manifolds into tangential linear slip speed (`m/s`) vs rolling
//! angular speed (`rad/s`), classifies each pair into [`ContactMotionKind`], tracks persistent
//! pairs with a fixed-capacity zero-alloc hysteretic hold tracker ([`ContactFoleyTracker`]), and
//! synthesizes peak-normalized seamless stereo friction/rumble textures using `fast_rands::StdRand`
//! and [`crate::dsp::filter::LiteSvf`].

use alloc::{vec, vec::Vec};
use core::f32::consts::FRAC_PI_2;

use fast_rands::{Rand, StdRand};

use crate::{
    dsp::{
        filter::{BUTTERWORTH_Q, FilterType, LiteSvf},
        spatial_acoustics::SpatialPosition3D,
    },
    fast_math::{fast_exp, sincos_exact_f32},
};

/// Maximum number of persistent contact pairs tracked simultaneously (`0` heap allocs).
pub const MAX_TRACKED_CONTACT_PAIRS: usize = 4;

/// Minimum normal impulse (`N*s`) required before a contact manifold excites scrape/roll Foley.
pub const CONTACT_MIN_NORMAL_IMPULSE_NS: f32 = 0.5;

/// Minimum tangential slip speed (`m/s`) classified as active scraping.
pub const SCRAPE_MIN_SLIP_MPS: f32 = 0.65;

/// Tangential slip speed (`m/s`) where scrape intensity saturates to `1.0`.
const SCRAPE_SATURATION_SLIP_MPS: f32 = 12.0;

/// Minimum tangential angular speed (`rad/s`) classified as active rolling.
pub const ROLL_MIN_ANG_VEL_RAD_S: f32 = 1.25;

/// Tangential angular speed (`rad/s`) where rolling intensity saturates to `1.0`.
const ROLL_SATURATION_ANG_VEL_RAD_S: f32 = 18.0;

/// Hysteresis hold window (`s`) keeping a contact pair alive across brief physics solver gaps.
pub const CONTACT_RELEASE_HOLD_SECS: f32 = 0.14;

/// Exponential attack smoothing time constant (`s`) for rising scrape/roll excitation.
const CONTACT_ATTACK_TAU_SECS: f32 = 0.03;

/// Exponential release smoothing time constant (`s`) when a contact pair detaches or stops.
const CONTACT_RELEASE_TAU_SECS: f32 = 0.08;

/// Minimum normalized per-channel motion intensity required to activate scraping or rolling.
const CONTACT_ACTIVE_MOTION_THRESHOLD: f32 = 0.02;

/// Minimum energy floor below which expired contact slots are reclaimed.
const CONTACT_RECLAIM_EPS: f32 = 1.0e-4;

/// Clear (unoccluded) low-pass cutoff ceiling in Hz (`18 kHz`).
pub const CONTACT_CLEAR_LOWPASS_HZ: f32 = 18_000.0;

/// Lower low-pass cutoff floor for muffled/heavy rolling contacts (`1,200 Hz`).
pub const CONTACT_MIN_LOWPASS_HZ: f32 = 1_200.0;

/// Target peak linear amplitude for synthesized seamless contact Foley texture loops.
pub const CONTACT_LOOP_TARGET_PEAK: f32 = 0.22;

const UNIT_24BIT_SCALE: f32 = 1.0 / 16_777_216.0;
const LOOP_SVF_WARMUP_FRAMES: usize = 256;
const SCRAPE_LOOP_SEED: u64 = 0x5011_5BA7_5C8A_0001;
const ROLL_LOOP_SEED: u64 = 0x5011_5BA7_8011_0001;

#[inline]
#[must_use]
const fn vec3_is_finite(v: SpatialPosition3D) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

#[inline]
#[must_use]
fn vec3_dot(a: SpatialPosition3D, b: SpatialPosition3D) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

#[inline]
#[must_use]
fn vec3_len_sq(v: SpatialPosition3D) -> f32 {
    vec3_dot(v, v)
}

#[inline]
#[must_use]
const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
#[must_use]
fn fast_exp_neg(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 1.0;
    }
    if x >= 87.0 {
        return 0.0;
    }
    fast_exp(-x).clamp(0.0, 1.0)
}

/// Canonical order-independent rigid-body contact pair key invariant to `(A, B)` ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContactPairKey {
    /// Lower body identifier.
    pub low: u64,
    /// Higher body identifier.
    pub high: u64,
}

impl ContactPairKey {
    /// Constructs an order-independent pair key from two `u64` body identifiers.
    #[inline]
    #[must_use]
    pub const fn new(id_a: u64, id_b: u64) -> Self {
        if id_a <= id_b {
            Self {
                low: id_a,
                high: id_b,
            }
        } else {
            Self {
                low: id_b,
                high: id_a,
            }
        }
    }
}

/// Physical sliding/rolling classification for one active contact manifold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ContactMotionKind {
    /// Resting or sub-threshold contact generating zero continuous friction sound.
    #[default]
    Silent,
    /// Tangential sliding scrape (e.g., guardrail grind, dragging crate).
    Scraping,
    /// Low-slip rolling contact (e.g., tumbling barrel, rolling wheel/prop).
    Rolling,
    /// Combined sliding and rolling (e.g., skidding heavy debris).
    ScrapeAndRoll,
}

/// Procedural texture loop family synthesized by [`synthesize_contact_texture_loop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactTextureKind {
    /// Band-shaped friction grit / metallic-stone scrape loop.
    Scrape,
    /// Warm low-mid surface rolling rumble loop.
    Roll,
}

/// Surface timbre shaping multipliers decoupled from any game-specific material enum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactSurfaceProfile {
    /// Pitch/speed multiplier applied to friction playback rate (e.g., `1.0` stone, `1.25` metal).
    pub pitch_mul: f32,
    /// Linear scrape gain multiplier in `[0.1, 2.0]`.
    pub gain_mul: f32,
    /// Maximum surface brightness low-pass cutoff in Hz (`[1_200, 18_000]`).
    pub lowpass_hz: f32,
}

impl Default for ContactSurfaceProfile {
    fn default() -> Self {
        Self {
            pitch_mul: 1.0,
            gain_mul: 1.0,
            lowpass_hz: 6_400.0,
        }
    }
}

/// Instantaneous contact kinematics extracted from one solved physics manifold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactManifoldInput {
    /// Order-independent contact pair key.
    pub pair_key: ContactPairKey,
    /// Representative world-space contact witness point (`m`).
    pub position: SpatialPosition3D,
    /// Contact normal pointing from body A toward body B.
    pub normal: SpatialPosition3D,
    /// Relative linear velocity at the contact point (`v_b - v_a`, `m/s`).
    pub rel_lin_vel: SpatialPosition3D,
    /// Relative angular velocity (`w_b - w_a`, `rad/s`).
    pub rel_ang_vel: SpatialPosition3D,
    /// Effective contact lever arm length (`m`, typically body radius/half-extent).
    pub lever_arm_m: f32,
    /// Summed manifold normal impulse (`N*s`).
    pub normal_impulse_ns: f32,
    /// Acoustic surface profile shaping timbre & brightness.
    pub surface: ContactSurfaceProfile,
}

/// Classified instantaneous friction and rolling intensities derived from one contact manifold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactFoleyMotion {
    /// Classified motion regime.
    pub kind: ContactMotionKind,
    /// Normalized scraping intensity in `[0.0, 1.0]`.
    pub scrape_01: f32,
    /// Normalized rolling intensity in `[0.0, 1.0]`.
    pub roll_01: f32,
    /// Decomposed tangential slip speed (`m/s`).
    pub slip_speed_mps: f32,
    /// Decomposed tangential rolling angular speed (`rad/s`).
    pub roll_speed_rad_s: f32,
    /// Target playback speed / pitch multiplier (`0.68..=1.55`).
    pub pitch_scale: f32,
    /// Surface- and speed-shaped low-pass cutoff (`Hz`).
    pub lowpass_cutoff_hz: f32,
}

impl ContactFoleyMotion {
    /// Silent sub-threshold motion outcome.
    pub const SILENT: Self = Self {
        kind: ContactMotionKind::Silent,
        scrape_01: 0.0,
        roll_01: 0.0,
        slip_speed_mps: 0.0,
        roll_speed_rad_s: 0.0,
        pitch_scale: 1.0,
        lowpass_cutoff_hz: CONTACT_CLEAR_LOWPASS_HZ,
    };
}

/// Resolved live summary of active continuous contact scrape/roll Foley.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactFoleySnapshot {
    /// Number of currently active persistent contact pairs (`0..=4`).
    pub active_pair_count: u8,
    /// Dominant active contact motion classification.
    pub dominant_kind: ContactMotionKind,
    /// Smoothed dominant scraping intensity in `[0.0, 1.0]`.
    pub scrape_intensity: f32,
    /// Smoothed dominant rolling intensity in `[0.0, 1.0]`.
    pub roll_intensity: f32,
    /// Playback speed / pitch scale for the dominant contact pair.
    pub pitch_scale: f32,
    /// Effective low-pass cutoff in Hz for the dominant contact pair.
    pub lowpass_cutoff_hz: f32,
    /// World-space contact witness point of the dominant contact pair (`m`).
    pub position: SpatialPosition3D,
}

impl Default for ContactFoleySnapshot {
    fn default() -> Self {
        Self::SILENT
    }
}

impl ContactFoleySnapshot {
    /// Silent idle snapshot with zero active contacts.
    pub const SILENT: Self = Self {
        active_pair_count: 0,
        dominant_kind: ContactMotionKind::Silent,
        scrape_intensity: 0.0,
        roll_intensity: 0.0,
        pitch_scale: 1.0,
        lowpass_cutoff_hz: CONTACT_CLEAR_LOWPASS_HZ,
        position: SpatialPosition3D::new(0.0, 0.0, 0.0),
    };
}

/// Classifies continuous scraping and rolling friction intensity, pitch, and low-pass cutoff from
/// one rigid-body contact manifold (`0` allocations).
#[must_use]
pub fn classify_contact_motion(input: ContactManifoldInput) -> ContactFoleyMotion {
    if !vec3_is_finite(input.position)
        || !vec3_is_finite(input.normal)
        || !vec3_is_finite(input.rel_lin_vel)
        || !vec3_is_finite(input.rel_ang_vel)
        || !input.normal_impulse_ns.is_finite()
        || input.normal_impulse_ns < CONTACT_MIN_NORMAL_IMPULSE_NS
    {
        return ContactFoleyMotion::SILENT;
    }
    let n_len_sq = vec3_len_sq(input.normal);
    if !n_len_sq.is_finite() || n_len_sq <= 1.0e-8 {
        return ContactFoleyMotion::SILENT;
    }
    let inv_n = libm::sqrtf(n_len_sq).recip();
    let n = SpatialPosition3D::new(
        input.normal.x * inv_n,
        input.normal.y * inv_n,
        input.normal.z * inv_n,
    );
    let v_dot = vec3_dot(input.rel_lin_vel, n);
    let v_tangent = SpatialPosition3D::new(
        input.rel_lin_vel.x - n.x * v_dot,
        input.rel_lin_vel.y - n.y * v_dot,
        input.rel_lin_vel.z - n.z * v_dot,
    );
    let slip_speed_mps = libm::sqrtf(vec3_len_sq(v_tangent));

    let w_dot = vec3_dot(input.rel_ang_vel, n);
    let w_tangent = SpatialPosition3D::new(
        input.rel_ang_vel.x - n.x * w_dot,
        input.rel_ang_vel.y - n.y * w_dot,
        input.rel_ang_vel.z - n.z * w_dot,
    );
    let roll_speed_rad_s = libm::sqrtf(vec3_len_sq(w_tangent));
    if !slip_speed_mps.is_finite() || !roll_speed_rad_s.is_finite() {
        return ContactFoleyMotion::SILENT;
    }

    let load_scale = libm::sqrtf(input.normal_impulse_ns / 18.0).clamp(0.20, 1.0);
    let raw_scrape = if slip_speed_mps >= SCRAPE_MIN_SLIP_MPS {
        ((slip_speed_mps - SCRAPE_MIN_SLIP_MPS)
            / (SCRAPE_SATURATION_SLIP_MPS - SCRAPE_MIN_SLIP_MPS))
            .clamp(0.0, 1.0)
            * load_scale
    } else {
        0.0
    };
    let lever = sanitize_clamp(input.lever_arm_m, 0.35, 0.08, 4.0);
    let roll_lin_equiv = roll_speed_rad_s * lever;
    let raw_roll = if roll_speed_rad_s >= ROLL_MIN_ANG_VEL_RAD_S && roll_lin_equiv >= 0.15 {
        ((roll_speed_rad_s - ROLL_MIN_ANG_VEL_RAD_S)
            / (ROLL_SATURATION_ANG_VEL_RAD_S - ROLL_MIN_ANG_VEL_RAD_S))
            .clamp(0.0, 1.0)
            * load_scale
    } else {
        0.0
    };

    let scrape_active = raw_scrape > CONTACT_ACTIVE_MOTION_THRESHOLD;
    let roll_active = raw_roll > CONTACT_ACTIVE_MOTION_THRESHOLD;
    let kind = match (scrape_active, roll_active) {
        (false, false) => return ContactFoleyMotion::SILENT,
        (true, false) => ContactMotionKind::Scraping,
        (false, true) => ContactMotionKind::Rolling,
        (true, true) => ContactMotionKind::ScrapeAndRoll,
    };

    let pitch_mul = sanitize_clamp(input.surface.pitch_mul, 1.0, 0.5, 2.0);
    let gain_mul = sanitize_clamp(input.surface.gain_mul, 1.0, 0.1, 2.0);
    let surf_lpf = sanitize_clamp(
        input.surface.lowpass_hz,
        6_400.0,
        CONTACT_MIN_LOWPASS_HZ,
        CONTACT_CLEAR_LOWPASS_HZ,
    );
    let speed_norm = (slip_speed_mps / SCRAPE_SATURATION_SLIP_MPS)
        .max(roll_speed_rad_s / ROLL_SATURATION_ANG_VEL_RAD_S)
        .clamp(0.0, 1.0);
    let pitch_scale = (pitch_mul * (0.78 + 0.62 * speed_norm)).clamp(0.68, 1.55);
    let base_lpf = if kind == ContactMotionKind::Rolling {
        (CONTACT_MIN_LOWPASS_HZ + 1_120.0 * speed_norm).min(surf_lpf)
    } else {
        surf_lpf * (0.58 + 0.42 * speed_norm)
    };
    ContactFoleyMotion {
        kind,
        scrape_01: if scrape_active {
            (raw_scrape * gain_mul).clamp(0.0, 1.0)
        } else {
            0.0
        },
        roll_01: if roll_active {
            raw_roll.clamp(0.0, 1.0)
        } else {
            0.0
        },
        slip_speed_mps,
        roll_speed_rad_s,
        pitch_scale,
        lowpass_cutoff_hz: base_lpf.clamp(CONTACT_MIN_LOWPASS_HZ, CONTACT_CLEAR_LOWPASS_HZ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackedContactPair {
    key: ContactPairKey,
    position: SpatialPosition3D,
    scrape_env: f32,
    roll_env: f32,
    target_scrape: f32,
    target_roll: f32,
    pitch_scale: f32,
    lowpass_cutoff_hz: f32,
    hold_remaining_secs: f32,
    touched_this_tick: bool,
}

impl TrackedContactPair {
    #[inline]
    #[must_use]
    const fn energy(&self) -> f32 {
        self.scrape_env.max(self.roll_env)
    }

    #[inline]
    #[must_use]
    const fn priority_energy(&self) -> f32 {
        self.energy().max(self.target_scrape).max(self.target_roll)
    }
}

/// Zero-allocation persistent rigid-body scrape/roll tracker with hysteretic solver-gap hold and
/// asymmetric attack/release envelope smoothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactFoleyTracker {
    slots: [Option<TrackedContactPair>; MAX_TRACKED_CONTACT_PAIRS],
    snapshot: ContactFoleySnapshot,
}

impl Default for ContactFoleyTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ContactFoleyTracker {
    /// Creates an empty idle contact Foley tracker (`0` allocations).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [None; MAX_TRACKED_CONTACT_PAIRS],
            snapshot: ContactFoleySnapshot::SILENT,
        }
    }

    /// Resets all tracked pairs and snapshot immediately to silence.
    pub const fn reset(&mut self) {
        self.slots = [None; MAX_TRACKED_CONTACT_PAIRS];
        self.snapshot = ContactFoleySnapshot::SILENT;
    }

    /// Returns `true` when zero contact pairs are tracked and output is silent.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.snapshot.active_pair_count == 0 && self.slots.iter().all(Option::is_none)
    }

    /// Returns the most recently evaluated [`ContactFoleySnapshot`].
    #[inline]
    #[must_use]
    pub const fn snapshot(&self) -> ContactFoleySnapshot {
        self.snapshot
    }

    /// Subtracts floating-origin rebase `delta` from all tracked witness coordinates.
    pub fn shift_origin(&mut self, delta: SpatialPosition3D) {
        if !vec3_is_finite(delta) || vec3_len_sq(delta) <= 0.0 {
            return;
        }
        for pair in self.slots.iter_mut().flatten() {
            pair.position.x -= delta.x;
            pair.position.y -= delta.y;
            pair.position.z -= delta.z;
        }
        if self.snapshot.active_pair_count > 0 {
            self.snapshot.position.x -= delta.x;
            self.snapshot.position.y -= delta.y;
            self.snapshot.position.z -= delta.z;
        }
    }

    /// Marks the start of a simulation tick before ingesting live contact manifolds.
    pub fn begin_tick(&mut self) {
        for pair in self.slots.iter_mut().flatten() {
            pair.touched_this_tick = false;
        }
    }

    /// Classifies and ingests one contact manifold into the fixed-capacity pair table.
    pub fn ingest(&mut self, input: ContactManifoldInput) -> ContactFoleyMotion {
        let motion = classify_contact_motion(input);
        if motion.kind == ContactMotionKind::Silent {
            return motion;
        }
        let incoming_peak = motion.scrape_01.max(motion.roll_01);
        for pair in self.slots.iter_mut().flatten() {
            if pair.key == input.pair_key {
                pair.position = input.position;
                pair.target_scrape = motion.scrape_01;
                pair.target_roll = motion.roll_01;
                pair.pitch_scale = motion.pitch_scale;
                pair.lowpass_cutoff_hz = motion.lowpass_cutoff_hz;
                pair.hold_remaining_secs = CONTACT_RELEASE_HOLD_SECS;
                pair.touched_this_tick = true;
                return motion;
            }
        }
        let mut target_idx: Option<usize> = None;
        let mut weakest_energy = incoming_peak;
        for (idx, slot) in self.slots.iter().enumerate() {
            match slot {
                None => {
                    target_idx = Some(idx);
                    break;
                }
                Some(existing) if existing.priority_energy() < weakest_energy => {
                    weakest_energy = existing.priority_energy();
                    target_idx = Some(idx);
                }
                Some(_) => {}
            }
        }
        if let Some(idx) = target_idx
            && let Some(slot) = self.slots.get_mut(idx)
        {
            *slot = Some(TrackedContactPair {
                key: input.pair_key,
                position: input.position,
                scrape_env: 0.0,
                roll_env: 0.0,
                target_scrape: motion.scrape_01,
                target_roll: motion.roll_01,
                pitch_scale: motion.pitch_scale,
                lowpass_cutoff_hz: motion.lowpass_cutoff_hz,
                hold_remaining_secs: CONTACT_RELEASE_HOLD_SECS,
                touched_this_tick: true,
            });
        }
        motion
    }

    /// Advances all tracked envelopes and hysteresis timers by `dt_secs` and returns the updated
    /// dominant [`ContactFoleySnapshot`].
    pub fn advance(&mut self, dt_secs: f32) -> ContactFoleySnapshot {
        let dt = sanitize_clamp(dt_secs, 0.0, 0.0, 0.5);
        let atk_alpha = if dt > 0.0 {
            1.0 - fast_exp_neg(dt / CONTACT_ATTACK_TAU_SECS)
        } else {
            0.0
        };
        let rel_alpha = if dt > 0.0 {
            1.0 - fast_exp_neg(dt / CONTACT_RELEASE_TAU_SECS)
        } else {
            0.0
        };
        let mut count: u8 = 0;
        let mut dominant: Option<TrackedContactPair> = None;
        let mut best_energy = 0.0_f32;
        for slot in &mut self.slots {
            let Some(pair) = slot.as_mut() else {
                continue;
            };
            if !pair.touched_this_tick {
                pair.hold_remaining_secs = (pair.hold_remaining_secs - dt).max(0.0);
                if pair.hold_remaining_secs <= 0.0 {
                    pair.target_scrape = 0.0;
                    pair.target_roll = 0.0;
                }
            }
            let s_alpha = if pair.target_scrape >= pair.scrape_env {
                atk_alpha
            } else {
                rel_alpha
            };
            let r_alpha = if pair.target_roll >= pair.roll_env {
                atk_alpha
            } else {
                rel_alpha
            };
            pair.scrape_env = (pair.scrape_env + (pair.target_scrape - pair.scrape_env) * s_alpha)
                .clamp(0.0, 1.0);
            pair.roll_env =
                (pair.roll_env + (pair.target_roll - pair.roll_env) * r_alpha).clamp(0.0, 1.0);
            let e = pair.energy();
            if e <= CONTACT_RECLAIM_EPS && pair.hold_remaining_secs <= 0.0 {
                *slot = None;
                continue;
            }
            count = count.saturating_add(1);
            if e >= best_energy {
                best_energy = e;
                dominant = Some(*pair);
            }
        }
        self.snapshot = match dominant {
            Some(dom) => {
                let s_on = dom.scrape_env > CONTACT_RECLAIM_EPS;
                let r_on = dom.roll_env > CONTACT_RECLAIM_EPS;
                let dominant_kind = match (s_on, r_on) {
                    (true, true) => ContactMotionKind::ScrapeAndRoll,
                    (true, false) => ContactMotionKind::Scraping,
                    (false, true) => ContactMotionKind::Rolling,
                    (false, false) => ContactMotionKind::Silent,
                };
                ContactFoleySnapshot {
                    active_pair_count: count,
                    dominant_kind,
                    scrape_intensity: dom.scrape_env,
                    roll_intensity: dom.roll_env,
                    pitch_scale: dom.pitch_scale,
                    lowpass_cutoff_hz: dom.lowpass_cutoff_hz,
                    position: dom.position,
                }
            }
            None => ContactFoleySnapshot::SILENT,
        };
        self.snapshot
    }
}

#[inline]
fn next_bipolar(rng: &mut StdRand) -> f32 {
    let raw = rng.next() >> 40;
    ((raw as f32) * UNIT_24BIT_SCALE) * 2.0 - 1.0
}

/// Synthesizes a deterministic, equal-power crossfaded, peak-normalized seamless interleaved stereo
/// scrape or roll Foley texture loop off the audio thread (`0` external assets).
#[must_use]
pub fn synthesize_contact_texture_loop(
    kind: ContactTextureKind,
    sample_rate_hz: f32,
    loop_frames: usize,
) -> Vec<f32> {
    let sr = sanitize_clamp(sample_rate_hz, 48_000.0, 8_000.0, 192_000.0);
    let frames = loop_frames.max(256);
    let xfade = (frames / 16).clamp(32, 2_048);
    let total_frames = frames + xfade;
    let mut pcm = vec![0.0_f32; total_frames * 2];

    let seed = match kind {
        ContactTextureKind::Scrape => SCRAPE_LOOP_SEED,
        ContactTextureKind::Roll => ROLL_LOOP_SEED,
    };
    let mut rng_l = StdRand::with_seed(seed);
    let mut rng_r = StdRand::with_seed(seed ^ 0xA5A5_5A5A_1357_2468);
    let (hp_hz, lp_hz, bp_hz, bp_q, mod_tau_secs) = match kind {
        ContactTextureKind::Scrape => (420.0, 5_600.0, 1_850.0, 2.2, 1.0 / (0.008 * 48_000.0)),
        ContactTextureKind::Roll => (55.0, 620.0, 165.0, 1.4, 1.0 / (0.0025 * 48_000.0)),
    };
    let mod_step = (1.0 - fast_exp_neg(1.0 / (mod_tau_secs * sr))).clamp(1.0e-5, 0.25);
    let (mut hp_l, mut hp_r) = (LiteSvf::default(), LiteSvf::default());
    let (mut lp_l, mut lp_r) = (LiteSvf::default(), LiteSvf::default());
    let (mut bp_l, mut bp_r) = (LiteSvf::default(), LiteSvf::default());
    hp_l.set_svf_q(hp_hz, BUTTERWORTH_Q, FilterType::Highpass, sr);
    hp_r.set_svf_q(hp_hz, BUTTERWORTH_Q, FilterType::Highpass, sr);
    lp_l.set_svf_q(lp_hz, BUTTERWORTH_Q, FilterType::Lowpass, sr);
    lp_r.set_svf_q(lp_hz, BUTTERWORTH_Q, FilterType::Lowpass, sr);
    bp_l.set_svf_q(bp_hz, bp_q, FilterType::Bandpass, sr);
    bp_r.set_svf_q(bp_hz, bp_q, FilterType::Bandpass, sr);
    let bp_norm = 1.0 / bp_q;

    let mut env_mod = 0.7_f32;
    for frame in 0..(LOOP_SVF_WARMUP_FRAMES + total_frames) {
        let base = next_bipolar(&mut rng_l);
        let side = next_bipolar(&mut rng_r);
        env_mod = (env_mod + (0.65 + 0.35 * side.abs() - env_mod) * mod_step).clamp(0.35, 1.15);
        let in_l = (base * 0.80 + side * 0.20) * env_mod;
        let in_r = (base * 0.80 - side * 0.20) * env_mod;
        let hp_out_l = hp_l.process_highpass(in_l, hp_l.a1, hp_l.a2, hp_l.a3);
        let hp_out_r = hp_r.process_highpass(in_r, hp_r.a1, hp_r.a2, hp_r.a3);
        let broad_l = lp_l.process_lowpass(hp_out_l, lp_l.a1, lp_l.a2, lp_l.a3);
        let broad_r = lp_r.process_lowpass(hp_out_r, lp_r.a1, lp_r.a2, lp_r.a3);
        let res_l = bp_l.process_bandpass(in_l, bp_l.a1, bp_l.a2, bp_l.a3) * bp_norm * 0.45;
        let res_r = bp_r.process_bandpass(in_r, bp_r.a1, bp_r.a2, bp_r.a3) * bp_norm * 0.45;
        if let Some(dst_frame) = frame.checked_sub(LOOP_SVF_WARMUP_FRAMES)
            && let Some(pair) = pcm.as_chunks_mut::<2>().0.get_mut(dst_frame)
        {
            pair[0] = broad_l + res_l;
            pair[1] = broad_r + res_r;
        }
    }

    for i in 0..xfade {
        let t = (i as f32) / (xfade as f32);
        let (fade_in, fade_out) = sincos_exact_f32(t * FRAC_PI_2);
        let head_idx = i * 2;
        let tail_idx = (frames + i) * 2;
        if let (Some(&hl), Some(&hr), Some(&tl), Some(&tr)) = (
            pcm.get(head_idx),
            pcm.get(head_idx + 1),
            pcm.get(tail_idx),
            pcm.get(tail_idx + 1),
        ) {
            pcm[head_idx] = hl * fade_in + tl * fade_out;
            pcm[head_idx + 1] = hr * fade_in + tr * fade_out;
        }
    }
    pcm.truncate(frames * 2);

    let peak = pcm.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    if peak > 1.0e-6 {
        let scale = CONTACT_LOOP_TARGET_PEAK / peak;
        for s in &mut pcm {
            *s *= scale;
        }
    }
    pcm
}
