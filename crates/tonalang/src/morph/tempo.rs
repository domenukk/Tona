//! Tempo map of a morph window: both sections are laid onto one shared beat grid whose tempo
//! glides from the outgoing section's tempo to the incoming one, so their beats coincide instead
//! of flamming against each other.
//!
//! Tempo is expressed as a section time scale (section beats per song beat). Inside the window a
//! musical position `m` (section beats since the window start) occurs `∫₀ᵐ dμ / s(μ)` song beats
//! after the window start, where `s` glides along the morph curve.

use alloc::vec::Vec;

use super::{MorphError, MorphSpec, Side};

/// Sub-intervals of the precomputed elapsed-time table (Simpson integration per interval).
const TEMPO_TABLE_STEPS: usize = 256;
/// Weight of the midpoint in Simpson's rule.
const SIMPSON_MIDPOINT_WEIGHT: f64 = 4.0;
/// Divisor of Simpson's rule.
const SIMPSON_DIVISOR: f64 = 6.0;

/// A morph ready to apply: its spec plus the tempo map it implies.
#[derive(Debug, Clone, PartialEq)]
pub struct MorphPlan {
    spec: MorphSpec,
    /// Song beats from the window start to each table position (`TEMPO_TABLE_STEPS + 1` values).
    elapsed: Vec<f64>,
}

impl MorphPlan {
    /// Builds the tempo map of `spec`.
    ///
    /// # Errors
    ///
    /// Returns [`MorphError`] when the window length or either tempo is not positive.
    pub fn new(spec: MorphSpec) -> Result<Self, MorphError> {
        let length = spec.window.length_beats;
        if length.is_nan() || length <= 0.0 {
            return Err(MorphError::InvalidDuration(length));
        }
        for scale in [spec.tempo.outgoing, spec.tempo.incoming] {
            if scale.is_nan() || scale <= 0.0 {
                return Err(MorphError::InvalidTempo(scale));
            }
        }
        let mut plan = Self {
            spec,
            elapsed: Vec::with_capacity(TEMPO_TABLE_STEPS + 1),
        };
        let step = length / TEMPO_TABLE_STEPS as f64;
        let mut total = 0.0;
        plan.elapsed.push(total);
        for index in 0..TEMPO_TABLE_STEPS {
            let from = index as f64 * step;
            total += plan.song_beats_between(from, from + step);
            plan.elapsed.push(total);
        }
        Ok(plan)
    }

    /// The morph's spec.
    #[must_use]
    pub const fn spec(&self) -> &MorphSpec {
        &self.spec
    }

    /// Song beat the window starts.
    #[must_use]
    pub const fn start_beat(&self) -> f64 {
        self.spec.window.start_beat
    }

    /// Song beat the window ends (after the tempo glide).
    #[must_use]
    pub fn end_beat(&self) -> f64 {
        self.start_beat() + self.elapsed[TEMPO_TABLE_STEPS]
    }

    /// Tempo (section beats per song beat) at musical position `position` of the window.
    #[must_use]
    pub fn time_scale_at(&self, position: f64) -> f64 {
        let tempo = self.spec.tempo;
        let shaped = self
            .spec
            .curve
            .shape(position / self.spec.window.length_beats);
        tempo.outgoing + (tempo.incoming - tempo.outgoing) * shaped
    }

    /// Where an event of the incoming section, originally at song beat `beat`, lands.
    #[must_use]
    pub fn warp_incoming(&self, beat: f64) -> f64 {
        self.warp(Side::Incoming, beat)
    }

    /// Song beat at which the outgoing section's part of the window originally ended.
    #[must_use]
    pub fn outgoing_window_end(&self) -> f64 {
        self.original_beat(Side::Outgoing, self.spec.window.length_beats)
    }

    /// Song beat at which the incoming section's part of the window originally ended.
    pub(super) fn incoming_window_end(&self) -> f64 {
        self.original_beat(Side::Incoming, self.spec.window.length_beats)
    }

    pub(super) const fn scale(&self, side: Side) -> f64 {
        match side {
            Side::Outgoing => self.spec.tempo.outgoing,
            Side::Incoming => self.spec.tempo.incoming,
        }
    }

    /// Musical position (section beats since the window start) of an event of `side`.
    pub(super) fn position(&self, side: Side, beat: f64) -> f64 {
        (beat - self.start_beat()) * self.scale(side)
    }

    /// Original song beat of musical position `position` on `side`.
    pub(super) fn original_beat(&self, side: Side, position: f64) -> f64 {
        self.start_beat() + position / self.scale(side)
    }

    /// New song beat of an event of `side` originally at `beat`. Events before the window keep
    /// their exact beat; events after it keep their spacing behind the glided window.
    pub(super) fn warp(&self, side: Side, beat: f64) -> f64 {
        if beat <= self.start_beat() {
            return beat;
        }
        let position = self.position(side, beat);
        let length = self.spec.window.length_beats;
        if position <= length {
            self.start_beat() + self.elapsed_at(position)
        } else {
            self.end_beat() + (position - length) / self.scale(side)
        }
    }

    /// Song beats from the window start to musical position `position` (`0..=length`).
    fn elapsed_at(&self, position: f64) -> f64 {
        let step = self.spec.window.length_beats / TEMPO_TABLE_STEPS as f64;
        let index = ((position / step) as usize).min(TEMPO_TABLE_STEPS - 1);
        let from = index as f64 * step;
        self.elapsed[index] + self.song_beats_between(from, position)
    }

    /// Simpson estimate of `∫ dμ / s(μ)` over `[from, to]` (exact for a steady tempo).
    fn song_beats_between(&self, from: f64, to: f64) -> f64 {
        let inverse = |position: f64| 1.0 / self.time_scale_at(position);
        let middle = f64::midpoint(from, to);
        (to - from) * (inverse(from) + SIMPSON_MIDPOINT_WEIGHT * inverse(middle) + inverse(to))
            / SIMPSON_DIVISOR
    }
}
