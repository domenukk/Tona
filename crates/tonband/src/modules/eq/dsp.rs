//! Multi-band biquad shape definitions and zero-allocation filter processing for [`super::EqNode`].

use crate::dsp::biquad::{BiquadCoeffs, BiquadFilterType, Df2tBiquadState};

/// Butterworth shelf Q factor (`1 / √2`).
pub(super) const SHELF_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;

/// Lowest band centre/cutoff frequency (Hz) accepted before clamping.
pub(super) const MIN_FREQ_HZ: f32 = 1.0;

/// Highest fraction of the sample rate a band frequency may reach (`< 0.5` Nyquist).
pub(super) const MAX_FREQ_NYQUIST_FRACTION: f32 = 0.49;

/// Band gain threshold (dB) below which a gain-dependent EQ band is unity/inactive (`±0.0001 dB`).
pub(super) const FLAT_GAIN_DB_EPSILON: f32 = 1.0e-4;

/// State register magnitude below which a DF2T biquad section is considered settled silent.
#[cfg(not(target_os = "none"))]
const BIQUAD_SETTLED_EPSILON: f64 = 1.0e-9;
/// State register magnitude below which a DF2T biquad section is considered settled silent.
#[cfg(target_os = "none")]
const BIQUAD_SETTLED_EPSILON: f32 = 1.0e-9;

/// Minimum allowed band Q factor avoiding degenerate resonance poles.
const MIN_EQ_Q: f32 = 0.05;

/// Maximum allowed band Q factor keeping 2nd-order sections numerically well-conditioned.
const MAX_EQ_Q: f32 = 24.0;

/// Minimum clamped gain in dB (`-48 dB`).
const MIN_GAIN_DB: f32 = -48.0;

/// Maximum clamped gain in dB (`+48 dB`).
const MAX_GAIN_DB: f32 = 48.0;

/// Selectable 2nd-order filter shape for each band of [`super::EqNode`] (`M40.5`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, audio_engine_macros::ParamEnum)]
pub enum EqBandShape {
    /// 2nd-order resonant high-pass / low-cut filter (`#hpf`).
    #[param_enum(
        tag = "hpf",
        aliases = ["high_pass", "highpass", "low_cut", "lowcut", "hp"]
    )]
    HighPass = 0,
    /// 2nd-order low-shelf filter (`#low_shelf`).
    #[param_enum(tag = "low_shelf", aliases = ["lowshelf", "ls", "shelf_low"])]
    LowShelf = 1,
    /// 2nd-order parametric peaking bell filter (`#bell`).
    #[default]
    #[param_enum(tag = "bell", aliases = ["peak", "peaking", "parametric", "pk"])]
    Bell = 2,
    /// 2nd-order band-reject notch filter (`#notch`).
    #[param_enum(
        tag = "notch",
        aliases = ["band_stop", "bandstop", "band_reject", "nt"]
    )]
    Notch = 3,
    /// 2nd-order high-shelf filter (`#high_shelf`).
    #[param_enum(tag = "high_shelf", aliases = ["highshelf", "hs", "shelf_high"])]
    HighShelf = 4,
    /// 2nd-order resonant low-pass / high-cut filter (`#lpf`).
    #[param_enum(
        tag = "lpf",
        aliases = ["low_pass", "lowpass", "high_cut", "highcut", "lp"]
    )]
    LowPass = 5,
}

impl EqBandShape {
    /// Maps this parametric EQ band shape to its [`BiquadFilterType`] transfer-function design.
    #[inline]
    #[must_use]
    pub const fn to_biquad_filter_type(self) -> BiquadFilterType {
        match self {
            Self::HighPass => BiquadFilterType::Highpass,
            Self::LowShelf => BiquadFilterType::LowShelf,
            Self::Bell => BiquadFilterType::Peaking,
            Self::Notch => BiquadFilterType::Notch,
            Self::HighShelf => BiquadFilterType::HighShelf,
            Self::LowPass => BiquadFilterType::Lowpass,
        }
    }

    /// Returns `true` when `gain_db == 0` yields an identity passthrough (`LowShelf`, `Bell`, `HighShelf`).
    ///
    /// Cut/reject shapes (`HighPass`, `Notch`, `LowPass`) attenuate their stopband even at `0 dB` gain.
    #[inline]
    #[must_use]
    pub const fn is_gain_dependent(self) -> bool {
        matches!(self, Self::LowShelf | Self::Bell | Self::HighShelf)
    }
}

/// Precomputed per-band biquad coefficients paired with an active bypass flag.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ActiveBandCoeffs {
    pub coeffs: BiquadCoeffs,
    pub active: bool,
}

/// Computes stable, NaN-safe 2nd-order [`BiquadCoeffs`] for a single EQ band (`0` RT allocations).
#[inline]
#[must_use]
pub(super) fn calc_band_coeffs(
    freq: f32,
    gain_db: f32,
    q: f32,
    shape: EqBandShape,
    sample_rate: f32,
) -> ActiveBandCoeffs {
    if shape.is_gain_dependent() && (!gain_db.is_finite() || gain_db.abs() <= FLAT_GAIN_DB_EPSILON)
    {
        return ActiveBandCoeffs {
            coeffs: BiquadCoeffs::default(),
            active: false,
        };
    }

    let safe_sr = if sample_rate.is_finite() && sample_rate >= MIN_FREQ_HZ {
        sample_rate
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    let max_freq = (MAX_FREQ_NYQUIST_FRACTION * safe_sr).max(MIN_FREQ_HZ);
    let clean_freq = if freq.is_finite() {
        freq.clamp(MIN_FREQ_HZ, max_freq)
    } else {
        max_freq
    };
    let clean_q = if q.is_finite() {
        q.clamp(MIN_EQ_Q, MAX_EQ_Q)
    } else {
        SHELF_Q
    };
    let clean_gain_db = if gain_db.is_finite() {
        gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB)
    } else {
        0.0
    };

    let coeffs = BiquadCoeffs::from_params(
        shape.to_biquad_filter_type(),
        safe_sr,
        clean_freq,
        clean_q,
        clean_gain_db,
    );
    ActiveBandCoeffs {
        coeffs,
        active: true,
    }
}

/// Returns `true` when both DF2T state registers of `state` have decayed below [`BIQUAD_SETTLED_EPSILON`].
#[inline]
#[must_use]
pub(super) fn is_biquad_state_settled(state: &Df2tBiquadState) -> bool {
    state.s1.abs() < BIQUAD_SETTLED_EPSILON && state.s2.abs() < BIQUAD_SETTLED_EPSILON
}

/// Processes a stereo `(l, r)` frame pair through an active band's left and right DF2T biquad states.
#[inline(always)]
pub(super) fn step_band_stereo(
    l: f32,
    r: f32,
    st_l: &mut Df2tBiquadState,
    st_r: &mut Df2tBiquadState,
    band: &ActiveBandCoeffs,
) -> (f32, f32) {
    (st_l.process(l, &band.coeffs), st_r.process(r, &band.coeffs))
}
