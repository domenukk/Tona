//! Studio-calibrated [`SynthCharacterPreset`] definitions and logarithmic filter response math.

use bevy::prelude::Component;

/// Minimum filter cutoff frequency (Hz) at `norm_x = 0.0` on the XY morph pad.
pub const MORPH_MIN_CUTOFF_HZ: f32 = 80.0;
/// Maximum filter cutoff frequency (Hz) at `norm_x = 1.0` on the XY morph pad.
pub const MORPH_MAX_CUTOFF_HZ: f32 = 16_000.0;
/// Maximum filter resonance at `norm_y = 1.0` on the XY morph pad.
pub const MORPH_MAX_RESONANCE: f32 = 0.88;
/// Maximum timbre level at `norm_y = 1.0` on the XY morph pad.
pub const MORPH_MAX_TIMBRE: f32 = 0.85;
/// Number of vertical frequency-response bars inside `SynthMorphPad`.
pub const MORPH_RESPONSE_BAR_COUNT: usize = 16;

/// Frequency threshold (Hz) above which morph readout labels format in kHz.
const KHZ_READOUT_THRESHOLD_HZ: f32 = 1000.0;

/// Studio-calibrated sound character presets for `Synth` and `Poly Synth`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SynthCharacterPreset {
    /// Classic squelchy acid bass (`Saw`, Diode ladder LP, high resonance & envelope sweep, warm drive).
    Acid,
    /// Wide detuned neuro/dubstep Reese bass (`Saw + Sub`, Dual MS LP, rich detune & stereo spread).
    Reese,
    /// Crisp progressive/melodic pluck (`Fast attack`, Ladder12 LP, short punchy decay, musical filter envelope).
    Pluck,
    /// Lush warm analog poly pad (`Slow attack`, Ladder24 LP, wide stereo spread, gentle lowpass warmth).
    Pad,
    /// Expressive synthwave lead (`Supersaw/Pulse`, Ladder24 LP, resonant filter, vibrato LFO).
    Lead,
}

impl SynthCharacterPreset {
    /// All 5 character presets in display order.
    pub const ALL: [Self; 5] = [Self::Acid, Self::Reese, Self::Pluck, Self::Pad, Self::Lead];

    /// Short touch-pill label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Acid => "Acid",
            Self::Reese => "Reese",
            Self::Pluck => "Pluck",
            Self::Pad => "Pad",
            Self::Lead => "Lead",
        }
    }

    /// Vector icon pairing each sound character with its oscillator/filter contour.
    #[must_use]
    pub const fn icon_kind(self) -> crate::ui::widgets::svg_icons::SvgIconKind {
        use crate::ui::widgets::svg_icons::SvgIconKind;
        match self {
            Self::Acid => SvgIconKind::FilterLowPass,
            Self::Reese => SvgIconKind::WaveSaw,
            Self::Pluck => SvgIconKind::WaveTriangle,
            Self::Pad => SvgIconKind::WaveSine,
            Self::Lead => SvgIconKind::WaveSquare,
        }
    }

    /// Returns the `(param_name, value)` pairs applied to `Synth` and `Poly Synth` when selected.
    ///
    /// Note: `"waveform"` (`PolySynthPatch` index) is listed before `"osc1_waveform"` so that
    /// `PolySynth` receives the rich multi-mode patch index (`Saw`, `Pluck`, `Pad`, `Supersaw`)
    /// while `Synth` (which aliases `"waveform"` to `"osc1_waveform"`) receives its exact `0..3`
    /// oscillator waveform from the subsequent `"osc1_waveform"` entry.
    ///
    /// Filter topologies use `PolySynthFilterType` indices:
    /// `4 = Ladder12`, `5 = Ladder24`, `6 = MS LP`, `8 = Diode`.
    #[must_use]
    pub const fn parameters(self) -> &'static [(&'static str, f32)] {
        match self {
            Self::Acid => &[
                ("waveform", 0.0),
                ("osc1_waveform", 0.0),
                ("osc2_waveform", 0.0),
                ("osc3_waveform", 1.0),
                ("filter_type", 8.0),
                ("cutoff", 1450.0),
                ("resonance", 0.30),
                ("env_mod", 2200.0),
                ("filter_env_amount", 10.5),
                ("attack", 0.008),
                ("decay", 0.28),
                ("sustain", 0.62),
                ("release", 0.16),
                ("filter_attack", 0.006),
                ("filter_decay", 0.24),
                ("filter_sustain", 0.45),
                ("filter_release", 0.14),
                ("drive", 0.22),
                ("detune", 0.014),
                ("spread", 0.48),
                ("timbre", 0.44),
                ("unison", 0.48),
                ("osc_detune", 0.18),
                ("vel_to_cutoff", 4.5),
                ("vel_to_filter_env", 0.30),
            ],
            Self::Reese => &[
                ("waveform", 0.0),
                ("osc1_waveform", 0.0),
                ("osc2_waveform", 0.0),
                ("osc3_waveform", 3.0),
                ("filter_type", 6.0),
                ("cutoff", 2100.0),
                ("resonance", 0.18),
                ("env_mod", 1400.0),
                ("filter_env_amount", 5.5),
                ("attack", 0.015),
                ("decay", 0.45),
                ("sustain", 0.86),
                ("release", 0.22),
                ("drive", 0.22),
                ("detune", 0.024),
                ("spread", 0.78),
                ("timbre", 0.38),
                ("unison", 0.62),
                ("osc_detune", 0.26),
                ("osc_mix", 0.55),
                ("vel_to_cutoff", 3.5),
            ],
            Self::Pluck => &[
                ("waveform", 4.0),
                ("osc1_waveform", 0.0),
                ("osc2_waveform", 1.0),
                ("osc3_waveform", 2.0),
                ("filter_type", 4.0),
                ("cutoff", 2600.0),
                ("resonance", 0.16),
                ("env_mod", 2100.0),
                ("filter_env_amount", 7.0),
                ("attack", 0.008),
                ("decay", 0.34),
                ("sustain", 0.62),
                ("release", 0.20),
                ("filter_attack", 0.006),
                ("filter_decay", 0.28),
                ("filter_sustain", 0.48),
                ("filter_release", 0.18),
                ("drive", 0.16),
                ("detune", 0.016),
                ("spread", 0.68),
                ("timbre", 0.40),
                ("unison", 0.58),
                ("osc_detune", 0.20),
                ("vel_to_cutoff", 3.5),
                ("vel_to_filter_env", 0.28),
            ],
            Self::Pad => &[
                ("waveform", 5.0),
                ("osc1_waveform", 0.0),
                ("osc2_waveform", 0.0),
                ("osc3_waveform", 2.0),
                ("filter_type", 5.0),
                ("cutoff", 3600.0),
                ("resonance", 0.14),
                ("env_mod", 1400.0),
                ("filter_env_amount", 4.0),
                ("attack", 0.16),
                ("decay", 0.70),
                ("sustain", 0.86),
                ("release", 0.26),
                ("drive", 0.10),
                ("detune", 0.020),
                ("spread", 0.85),
                ("timbre", 0.34),
                ("unison", 0.65),
                ("osc_detune", 0.24),
                ("osc_mix", 0.52),
                ("vel_to_cutoff", 2.5),
            ],
            Self::Lead => &[
                ("waveform", 22.0),
                ("osc1_waveform", 0.0),
                ("osc2_waveform", 1.0),
                ("osc3_waveform", 2.0),
                ("filter_type", 5.0),
                ("cutoff", 3800.0),
                ("resonance", 0.18),
                ("env_mod", 1300.0),
                ("filter_env_amount", 3.5),
                ("attack", 0.012),
                ("decay", 0.35),
                ("sustain", 0.78),
                ("release", 0.22),
                ("drive", 0.12),
                ("detune", 0.018),
                ("spread", 0.74),
                ("timbre", 0.34),
                ("unison", 0.58),
                ("osc_detune", 0.22),
                ("osc_mix", 0.48),
                ("gain", 0.88),
                ("lfo_rate", 5.5),
                ("lfo_depth", 0.08),
                ("vibrato_rate", 5.5),
                ("vibrato_depth", 0.15),
                ("vibrato_delay", 0.18),
                ("vel_to_cutoff", 2.0),
            ],
        }
    }
}

/// Converts normalized X `[0.0, 1.0]` to logarithmic filter cutoff frequency in Hz (`80..16,000 Hz`).
#[must_use]
pub fn cutoff_hz_from_norm_x(norm_x: f32) -> f32 {
    let x = norm_x.clamp(0.0, 1.0);
    let ratio = MORPH_MAX_CUTOFF_HZ / MORPH_MIN_CUTOFF_HZ;
    MORPH_MIN_CUTOFF_HZ * ratio.powf(x)
}

/// Converts filter cutoff frequency in Hz (`80..16,000 Hz`) to normalized X `[0.0, 1.0]`.
#[must_use]
pub fn norm_x_from_cutoff_hz(cutoff_hz: f32) -> f32 {
    let clamped = cutoff_hz.clamp(MORPH_MIN_CUTOFF_HZ, MORPH_MAX_CUTOFF_HZ);
    let ratio = MORPH_MAX_CUTOFF_HZ / MORPH_MIN_CUTOFF_HZ;
    ((clamped / MORPH_MIN_CUTOFF_HZ).ln() / ratio.ln()).clamp(0.0, 1.0)
}

/// Returns a concise display label for the active filter topology index (`0..=8`).
#[must_use]
pub const fn filter_topology_short_label(filter_type: u8) -> &'static str {
    match filter_type {
        0 => "SVF LP",
        1 => "SVF HP",
        2 => "SVF BP",
        3 => "Notch",
        4 => "LP12",
        6 => "MS LP",
        7 => "Comb",
        8 => "Diode",
        _ => "LP24",
    }
}

/// Returns the matching vector filter-curve [`SvgIconKind`](crate::ui::widgets::svg_icons::SvgIconKind) for `filter_type`.
#[must_use]
pub const fn filter_topology_icon_kind(
    filter_type: u8,
) -> crate::ui::widgets::svg_icons::SvgIconKind {
    use crate::ui::widgets::svg_icons::SvgIconKind;
    match filter_type {
        1 => SvgIconKind::FilterHighPass,
        2 => SvgIconKind::FilterBandPass,
        3 => SvgIconKind::FilterNotch,
        _ => SvgIconKind::FilterLowPass,
    }
}

/// Formats the XY morph pad status label (`"XY Morph · 2.4 kHz · Q 0.22"`).
#[must_use]
pub fn format_morph_readout(cutoff_hz: f32, resonance: f32) -> String {
    format_morph_readout_with_topology("XY Morph", cutoff_hz, resonance)
}

/// Formats the XY morph pad status label with active filter topology (`"Diode · 1.5 kHz · Q 0.32"`).
#[must_use]
pub fn format_morph_readout_with_topology(
    topology_label: &str,
    cutoff_hz: f32,
    resonance: f32,
) -> String {
    let freq_str = if cutoff_hz >= KHZ_READOUT_THRESHOLD_HZ {
        format!("{:.1} kHz", cutoff_hz / KHZ_READOUT_THRESHOLD_HZ)
    } else {
        format!("{cutoff_hz:.0} Hz")
    };
    format!("{topology_label} · {freq_str} · Q {resonance:.2}")
}

/// Computes the normalized height `[0.08, 0.84]` of a frequency-response bar inside `SynthMorphPad`.
#[must_use]
pub fn compute_morph_response_bar_height(
    bar_index: usize,
    norm_x: f32,
    norm_y: f32,
    filter_type: u8,
) -> f32 {
    let denom = (MORPH_RESPONSE_BAR_COUNT.saturating_sub(1)).max(1) as f32;
    let pos = (bar_index as f32 / denom).clamp(0.0, 1.0);
    let nx = norm_x.clamp(0.0, 1.0);
    let ny = norm_y.clamp(0.0, 1.0);
    let delta = pos - nx;
    let res_bump = ny * 0.36 * (-(delta / 0.11).powi(2)).exp();

    let base = match filter_type {
        1 => {
            // High-pass
            if delta >= 0.0 {
                0.48
            } else {
                0.48 * (delta * 9.0).exp()
            }
        }
        2 | 7 => {
            // Band-pass / Comb
            0.12 + 0.44 * (-(delta / 0.18).powi(2)).exp()
        }
        3 => {
            // Notch
            0.48 * (1.0 - 0.78 * (-(delta / 0.12).powi(2)).exp())
        }
        0 | 4 => {
            // 12 dB/oct 2-pole low-pass
            if delta <= 0.0 {
                0.48
            } else {
                0.48 * (-delta * 6.5).exp()
            }
        }
        _ => {
            // 24 dB/oct 4-pole ladder / MS LP / Diode low-pass
            if delta <= 0.0 {
                0.50
            } else {
                0.50 * (-delta * 10.5).exp()
            }
        }
    };

    (base + res_bump).clamp(0.08, 0.84)
}
