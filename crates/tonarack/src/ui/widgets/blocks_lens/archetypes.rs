//! TEMBRO "Blocks"-inspired physics and geometry lens archetypes.

use bevy::prelude::{Color, Component};

use crate::ui::widgets::node::has_word;

/// Number of animated columns in each `BlocksLensStrip`.
pub const BLOCKS_LENS_BAR_COUNT: usize = 12;

/// Archetype physics/geometry lens categories inspired by TEMBRO Audio's "Blocks".
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlocksLensArchetype {
    /// Coiled harmonic spring + 12-band comb tooth resonator (`Comb`, `Flanger`, `Formant`, `Resonator`, `Spring Reverb`, `Waveguide`).
    SpringComb,
    /// Interlocking `2:1` mechanical gear clock divider (`Phaser`, `Chorus`, `Ring Modulator`, `Phase Distortion`, `Tremolo`).
    GearClock,
    /// Dual parabolic gravity-bounce spheres on a 4-pad trigger floor (`Drum Machine`, `Kick Synth`, `Snare Synth`, `HiHat Synth`, `Clap Synth`, `Punch`, `Transient Shaper`).
    GravityBounce,
    /// Rotating N-gon polygon over a 12-key mini keyboard strip (`Arpeggiator`, `Chordifier`, `Euclidean Sequencer`, `Markov Sequencer`, `Turing Machine`, `Groove`).
    PolygonArp,
}

impl BlocksLensArchetype {
    /// Resolves the TEMBRO Blocks archetype lens for a given module name or `NodeDefinition::name`.
    #[must_use]
    pub fn from_module_name(name: &str) -> Option<Self> {
        let norm = name.to_ascii_lowercase();
        if norm.contains("clap host")
            || norm.contains("claphost")
            || norm.contains("voice combiner")
            || norm.contains("voicecombiner")
            || norm.contains("metering")
        {
            return None;
        }
        if norm.contains("ring modulator") || norm.contains("ringmod") || has_word(name, "ring") {
            return Some(Self::GearClock);
        }
        if has_word(name, "comb")
            || norm.contains("flange")
            || norm.contains("formant")
            || norm.contains("resonat")
            || norm.contains("spring")
            || norm.contains("waveguide")
            || norm.contains("modal")
        {
            Some(Self::SpringComb)
        } else if norm.contains("phas") || norm.contains("chorus") || norm.contains("tremolo") {
            Some(Self::GearClock)
        } else if norm.contains("drum")
            || norm.contains("kick")
            || norm.contains("snare")
            || norm.contains("hihat")
            || has_word(name, "hat")
            || has_word(name, "clap")
            || norm.contains("punch")
            || norm.contains("transient")
        {
            Some(Self::GravityBounce)
        } else if has_word(name, "arp")
            || norm.contains("arpegg")
            || norm.contains("chord")
            || norm.contains("euclid")
            || norm.contains("markov")
            || norm.contains("turing")
            || norm.contains("groove")
        {
            Some(Self::PolygonArp)
        } else {
            None
        }
    }

    /// Returns the semantic active accent color for this archetype.
    #[must_use]
    pub const fn accent_color(self) -> Color {
        match self {
            Self::SpringComb => Color::srgb(1.0, 0.25, 0.51), // Hot Magenta
            Self::GearClock => Color::srgb(0.0, 0.90, 1.0),   // Electric Cyan
            Self::GravityBounce => Color::srgb(0.83, 1.0, 0.0), // Acid Lime
            Self::PolygonArp => Color::srgb(1.0, 0.76, 0.03), // Warm Gold
        }
    }

    /// Computes the normalized bar height `[0.0, 1.0]` for column `index` (`0..BLOCKS_LENS_BAR_COUNT`)
    /// given `(primary_norm, secondary_norm, phase_rad, is_frozen)`.
    #[must_use]
    pub fn compute_bar_height_norm(
        self,
        index: usize,
        primary_norm: f32,
        secondary_norm: f32,
        phase_rad: f32,
        is_frozen: bool,
    ) -> f32 {
        let eff_phase = if is_frozen { 0.0 } else { phase_rad };
        let t = index as f32 / (BLOCKS_LENS_BAR_COUNT.saturating_sub(1).max(1) as f32);
        let p = primary_norm.clamp(0.0, 1.0);
        let s = secondary_norm.clamp(0.0, 1.0);

        match self {
            Self::SpringComb => {
                let coils = 2.0 + p * 4.0;
                let damping = (-t * (1.6 - s * 1.1)).exp();
                let wave = (t * core::f32::consts::TAU * coils - eff_phase).sin().abs();
                let dist_to_center = (t - p).abs();
                let comb_peak = (-(dist_to_center * dist_to_center) / 0.06).exp();
                (0.18 + 0.52 * wave * damping + 0.30 * comb_peak * s).clamp(0.08, 1.0)
            }
            Self::GearClock => {
                let driver_angle = eff_phase * (0.6 + p * 1.4);
                let driven_angle = -driver_angle * 2.0;
                let gear_wave = if index < BLOCKS_LENS_BAR_COUNT / 2 {
                    ((index as f32 * 0.9) + driver_angle).cos().abs()
                } else {
                    ((index as f32 * 1.4) + driven_angle).sin().abs()
                };
                let contact_spark = if index == 5 || index == 6 {
                    (driver_angle * 6.0).cos().abs() * 0.35
                } else {
                    0.0
                };
                (0.15 + gear_wave * (0.45 + s * 0.40) + contact_spark).clamp(0.08, 1.0)
            }
            Self::GravityBounce => {
                let restitution = 0.35 + s * 0.58;
                let u = ((eff_phase * (0.8 + p * 1.2) / core::f32::consts::PI) + (t * 1.5))
                    .rem_euclid(1.0);
                let parabola = (1.0 - (2.0 * u - 1.0).powi(2)).max(0.0);
                (0.12 + parabola * restitution).clamp(0.08, 1.0)
            }
            Self::PolygonArp => {
                let sides = (3 + ((p * 5.0).round() as usize)).clamp(3, 8);
                let active_slot = if is_frozen {
                    0
                } else {
                    ((eff_phase * 1.8).abs() as usize) % BLOCKS_LENS_BAR_COUNT
                };
                let is_vertex = (index * sides) % BLOCKS_LENS_BAR_COUNT < sides;
                let strike_boost = if index == active_slot { 0.48 } else { 0.0 };
                let vertex_base = if is_vertex { 0.42 + s * 0.25 } else { 0.16 };
                (vertex_base + strike_boost).clamp(0.08, 1.0)
            }
        }
    }
}
