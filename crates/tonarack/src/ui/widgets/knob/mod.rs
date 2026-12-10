use std::fmt::Write;

use bevy::{prelude::*, ui::FocusPolicy};
use vut::widget::Widget;

use crate::{
    audio::graph::NodeId,
    ui::{
        theme::Theme,
        widgets::{blocks_lens::NodeBypassed, node::NodeViewport},
    },
};

/// Fixed width of each knob parameter column container.
pub const KNOB_ITEM_WIDTH_PX: f32 = 56.0;
/// Outer margin around each knob parameter column container.
pub const KNOB_CONTAINER_MARGIN_PX: f32 = 1.5;
/// Vertical gap between the rotary dial and parameter label.
pub const KNOB_ITEM_ROW_GAP_PX: f32 = 2.0;
/// Total outer horizontal footprint of a single knob cell (`width + 2 * margin`).
pub const KNOB_CELL_OUTER_WIDTH_PX: f32 = KNOB_ITEM_WIDTH_PX + 2.0 * KNOB_CONTAINER_MARGIN_PX;
/// Font size for short (1–3 char) numeric value readouts inside the rotary dial cap.
const KNOB_VALUE_FONT_SIZE_SHORT: f32 = 13.0;
/// Font size for standard 4-char numeric value readouts (`0.02`, `1.00`, `12.0`).
const KNOB_VALUE_FONT_SIZE: f32 = 12.2;
/// Font size for compact 5+ char numeric readouts (`440Hz`, `-22.0`, `12.0k`).
const KNOB_VALUE_FONT_SIZE_LONG: f32 = 10.6;
/// Font size for the parameter name label below the rotary dial.
const KNOB_LABEL_FONT_SIZE: f32 = 11.2;
/// Refined technical secondary ink for parameter labels beneath rotary dials.
const KNOB_LABEL_COLOR: Color = Theme::INK_SECONDARY;
/// Maximum time window (seconds) between two taps/clicks to reset a knob to `default_value`.
const KNOB_DOUBLE_TAP_RESET_SECS: f32 = 0.32;
/// Maximum number of characters displayed in a knob label.
const KNOB_LABEL_MAX_CHARS: usize = 10;
/// Frequency threshold (Hz) above which values are formatted in kHz.
const KHZ_FORMAT_THRESHOLD: f32 = 1000.0;
/// Value threshold at or above which integer formatting is used.
const INTEGER_FORMAT_THRESHOLD: f32 = 100.0;
/// Value threshold at or above which single-decimal formatting is used.
const SINGLE_DECIMAL_FORMAT_THRESHOLD: f32 = 10.0;
/// Percentage scale for `[0, 1]` percent parameters.
const PERCENT_FORMAT_SCALE: f32 = 100.0;
/// Minimum knob range span used when normalizing modified-from-default detection.
const MIN_KNOB_SPAN: f32 = 1e-4;
/// Normalized deviation from `default_value` above which a knob highlights as modified.
const KNOB_MODIFIED_NORM_THRESHOLD: f32 = 0.005;
/// Tolerance when matching `Knob::value` against backend/animated parameter values.
const BACKEND_SYNC_MATCH_EPSILON: f32 = 1e-5;
/// Maximum parent hierarchy depth when locating owning `NodeViewport` or `NodeId`.
const MAX_ANCESTOR_DEPTH: usize = 10;

/// Machined gunmetal collar color for knobs at their default value.
pub const KNOB_RING_DEFAULT: Color = Color::srgb(0.30, 0.33, 0.39);
/// Subtly highlighted brushed-steel collar for modified knobs (keeps dial calm without an orange rim).
pub const KNOB_RING_MODIFIED: Color = Color::srgb(0.42, 0.46, 0.54);
/// Crisp white position indicator tick color for knobs at their default value.
pub const KNOB_NEEDLE_DEFAULT: Color = Color::srgb(0.97, 0.98, 1.0);
/// Crisp pure-white readout color centered inside the recessed OLED cap at default value.
pub const KNOB_VALUE_DEFAULT: Color = Color::srgb(0.99, 0.995, 1.0);
/// Active / modified parameter indicator tick color (International Signal Orange).
pub const KNOB_ACTIVE_ACCENT: Color = Theme::ACCENT_PRIMARY;
/// Ultra-high-contrast warm ivory readout color inside the recessed OLED cap when modified.
pub const KNOB_VALUE_ACTIVE: Color = Color::srgb(1.0, 0.92, 0.74);
const KNOB_BYPASSED_RING: Color = Color::srgba(0.24, 0.23, 0.21, 0.65);
const KNOB_BYPASSED_NEEDLE: Color = Color::srgb(0.42, 0.40, 0.37);
const KNOB_BYPASSED_VALUE: Color = Color::srgb(0.49, 0.46, 0.43);

/// Precomputed display unit classification for zero-allocation knob value formatting.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
#[reflect(Component)]
pub enum KnobValueUnit {
    /// Frequency parameter formatted in `Hz` / `k` (`cutoff`, `freq`, etc.).
    Hertz,
    /// Level/threshold parameter in decibels (`_db`, `lufs`, `true_peak`).
    Decibels,
    /// Duration parameter in milliseconds (`_ms`, `lookahead_ms`).
    Milliseconds,
    /// Percentage parameter (`_pct`, `percent`).
    Percent,
    /// Discrete integer count parameter (`voices`, `unison`, `output_count`, `steps`, etc.).
    Integer,
    /// Continuous dimensionless parameter.
    #[default]
    Float,
}

/// Zero-allocation ASCII case-insensitive substring check.
#[must_use]
fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|win| win.eq_ignore_ascii_case(needle))
}

/// Zero-allocation ASCII case-insensitive suffix check.
#[must_use]
fn ends_with_ascii_ci(haystack: &str, suffix: &[u8]) -> bool {
    let bytes = haystack.as_bytes();
    bytes.len() >= suffix.len() && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Zero-allocation ASCII case-insensitive `_{unit}` suffix check.
#[must_use]
fn has_underscored_unit_suffix(haystack: &str, unit: &[u8]) -> bool {
    let bytes = haystack.as_bytes();
    bytes.len() > unit.len()
        && bytes[bytes.len() - unit.len() - 1] == b'_'
        && bytes[bytes.len() - unit.len()..].eq_ignore_ascii_case(unit)
}

impl KnobValueUnit {
    /// Classifies a parameter identifier into a strongly-typed [`Self`] with zero heap allocations.
    #[must_use]
    pub fn from_param_name(param_name: &str) -> Self {
        let trimmed = param_name.trim();
        if (contains_ascii_ci(trimmed, b"freq") || contains_ascii_ci(trimmed, b"cutoff"))
            && !contains_ascii_ci(trimmed, b"vel_to_")
            && !contains_ascii_ci(trimmed, b"mpe_")
            && !contains_ascii_ci(trimmed, b"env")
        {
            Self::Hertz
        } else if has_underscored_unit_suffix(trimmed, b"db")
            || contains_ascii_ci(trimmed, b"lufs")
            || trimmed.eq_ignore_ascii_case("true_peak")
            || trimmed.eq_ignore_ascii_case("ceiling_db")
        {
            Self::Decibels
        } else if has_underscored_unit_suffix(trimmed, b"ms")
            || trimmed.eq_ignore_ascii_case("lookahead_ms")
        {
            Self::Milliseconds
        } else if has_underscored_unit_suffix(trimmed, b"pct")
            || has_underscored_unit_suffix(trimmed, b"percent")
        {
            Self::Percent
        } else if has_underscored_unit_suffix(trimmed, b"count")
            || ends_with_ascii_ci(trimmed, b"table_size")
            || trimmed.eq_ignore_ascii_case("voices")
            || trimmed.eq_ignore_ascii_case("octaves")
            || trimmed.eq_ignore_ascii_case("stages")
            || trimmed.eq_ignore_ascii_case("steps")
            || trimmed.eq_ignore_ascii_case("bars")
            || trimmed.eq_ignore_ascii_case("program")
            || trimmed.eq_ignore_ascii_case("recursion")
            || trimmed.eq_ignore_ascii_case("oversample")
            || trimmed.eq_ignore_ascii_case("oversample_mode")
        {
            Self::Integer
        } else {
            Self::Float
        }
    }

    /// Writes a concisely formatted representation of `value` into `buf` without extra heap allocations.
    pub fn write_to(self, buf: &mut String, value: f32) {
        buf.clear();
        if !value.is_finite() {
            buf.push_str("--");
            return;
        }
        let res = match self {
            Self::Hertz => {
                if value.abs() >= KHZ_FORMAT_THRESHOLD {
                    write!(buf, "{:.1}k", value / KHZ_FORMAT_THRESHOLD)
                } else {
                    write!(buf, "{value:.0}Hz")
                }
            }
            Self::Decibels => {
                if value.abs() >= SINGLE_DECIMAL_FORMAT_THRESHOLD {
                    write!(buf, "{value:.0}dB")
                } else {
                    write!(buf, "{value:.1}dB")
                }
            }
            Self::Milliseconds => {
                if value.abs() >= SINGLE_DECIMAL_FORMAT_THRESHOLD {
                    write!(buf, "{value:.0}ms")
                } else {
                    write!(buf, "{value:.1}ms")
                }
            }
            Self::Percent => {
                let scaled = if value.abs() <= 1.0 {
                    value * PERCENT_FORMAT_SCALE
                } else {
                    value
                };
                write!(buf, "{scaled:.0}%")
            }
            Self::Integer => write!(buf, "{:.0}", value.round()),
            Self::Float => {
                if value.abs() >= INTEGER_FORMAT_THRESHOLD {
                    write!(buf, "{value:.0}")
                } else if value.abs() >= SINGLE_DECIMAL_FORMAT_THRESHOLD {
                    write!(buf, "{value:.1}")
                } else {
                    write!(buf, "{value:.2}")
                }
            }
        };
        if let Err(err) = res {
            debug!("Failed to format knob value {value}: {err}");
        }
    }

    /// Formats `value` according to this precomputed [`Self`].
    #[must_use]
    pub fn format(self, value: f32) -> String {
        let mut out = String::new();
        self.write_to(&mut out, value);
        out
    }
}

/// Marker component linking a knob's numeric value text to its `Knob` entity and precomputed unit.
#[derive(Component, Debug)]
pub struct KnobValueText {
    /// The entity carrying the `Knob` component.
    pub knob_entity: Entity,
    /// Precomputed formatting unit avoiding per-update string case conversion.
    pub unit: KnobValueUnit,
    /// Cached ancestor `NodeViewport` entity for O(1) bypass lookups.
    pub cached_viewport: Option<Entity>,
}

/// Marker component for a knob's static parameter label text.
#[derive(Component, Debug)]
pub struct KnobLabelText;

/// A knob widget for controlling float parameters.
#[derive(Component, Debug)]
pub struct Knob {
    /// The display label.
    pub label: String,
    /// The parameter ID this knob controls.
    pub param_name: String,
    /// The current value (0..1 usually, or range mapped).
    pub value: f32,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// The effective value (visual feedback).
    pub effective_value: f32,
    /// The default value of this parameter.
    pub default_value: f32,
}

/// Returns `true` when `value` deviates from `default_value` beyond [`KNOB_MODIFIED_NORM_THRESHOLD`].
#[must_use]
fn is_knob_modified(value: f32, default_value: f32, min: f32, max: f32) -> bool {
    let span = (max - min).abs().max(MIN_KNOB_SPAN);
    ((value - default_value).abs() / span) > KNOB_MODIFIED_NORM_THRESHOLD
}

/// Formats a knob's float value concisely without heap-allocating a lowercase parameter string.
#[must_use]
pub fn format_knob_value(param_name: &str, value: f32) -> String {
    KnobValueUnit::from_param_name(param_name).format(value)
}

/// Maps known long DSP parameter identifiers to crisp, non-truncating studio labels (`<= 10` chars).
fn lookup_exact_knob_label(lower: &str) -> Option<&'static str> {
    const EXACT_LABELS: &[(&str, &str)] = &[
        ("attack curve", "Atk Crv"),
        ("attack ms", "Attack"),
        ("attack time", "Attack"),
        ("base frequency", "Base Hz"),
        ("bit depth", "Bits"),
        ("brake duration", "Brake"),
        ("crossfade", "X-Fade"),
        ("custom table", "Table"),
        ("custom table size", "Table Sz"),
        ("decay curve", "Dec Crv"),
        ("decay time", "Decay"),
        ("delay time", "Dly Time"),
        ("downsample", "Smp Rate"),
        ("dry level", "Dry"),
        ("dry mix", "Dry"),
        ("factor param", "Factor"),
        ("fade in", "Fade In"),
        ("fade in beats", "Fade In"),
        ("fade out", "Fade Out"),
        ("fade out beats", "Fade Out"),
        ("feedback", "Feedbk"),
        ("filter attack", "Flt Atk"),
        ("filter decay", "Flt Dec"),
        ("filter env", "Flt Env"),
        ("filter env amount", "Flt Env"),
        ("filter keytrack", "Keytrack"),
        ("filter mode", "Flt Mode"),
        ("filter release", "Flt Rel"),
        ("filter sustain", "Flt Sus"),
        ("filter type", "Flt Type"),
        ("flutter depth", "Flutter"),
        ("flutter rate", "Flut Rt"),
        ("fm depth", "FM Depth"),
        ("fm ratio", "FM Ratio"),
        ("freq width", "BW"),
        ("glide time", "Glide"),
        ("grain density", "Density"),
        ("grain size", "Grain Sz"),
        ("high freq", "Hi Freq"),
        ("high frequency", "Hi Freq"),
        ("high mid freq", "Hi Mid"),
        ("high mid frequency", "Hi Mid"),
        ("high mid gain", "HM Gain"),
        ("hold time", "Hold"),
        ("hysteresis", "Hyst"),
        ("hz per volt scale", "Hz/Volt"),
        ("inharmonicity", "Inharm"),
        ("input count", "Inputs"),
        ("interface max voltage", "Max V"),
        ("keyboard pan", "Key Pan"),
        ("length beats", "Length"),
        ("lookahead", "Lookahd"),
        ("lookahead ms", "Lookahd"),
        ("loop active", "Loop"),
        ("loop enabled", "Loop"),
        ("loop end", "Lp End"),
        ("loop end beats", "Lp End"),
        ("loop length", "Length"),
        ("loop start", "Lp Start"),
        ("loop start beats", "Lp Start"),
        ("low freq", "Low Freq"),
        ("low frequency", "Low Freq"),
        ("low mid freq", "Low Mid"),
        ("low mid frequency", "Low Mid"),
        ("low mid gain", "LM Gain"),
        ("makeup gain", "Makeup"),
        ("master gain", "Master"),
        ("master tune", "Tune"),
        ("master volume", "Volume"),
        ("max voltage", "Max V"),
        ("midi controlled", "MIDI Ctrl"),
        ("min voltage", "Min V"),
        ("mod depth", "Mod Dpth"),
        ("mod rate", "Mod Rate"),
        ("modulation", "Mod Dpth"),
        ("modulation rate", "Mod Rate"),
        ("mpe p cutoff", "Prs Cut"),
        ("mpe t cutoff", "Tmb Cut"),
        ("output count", "Outputs"),
        ("oversample", "Oversmp"),
        ("oversample mode", "Oversmp"),
        ("partials count", "Partials"),
        ("pitch bend range", "Bend Rng"),
        ("pitch cents", "Cents"),
        ("pitch offset", "Pitch"),
        ("pitch offset semitones", "Pitch"),
        ("playback speed", "Speed"),
        ("portamento", "Glide"),
        ("pre delay", "Pre Dly"),
        ("predelay", "Pre Dly"),
        ("pressure -> cutoff", "Prs Cut"),
        ("release curve", "Rel Crv"),
        ("release ms", "Release"),
        ("release time", "Release"),
        ("release vel to release", "RVel Rel"),
        ("resonance", "Res"),
        ("room size", "Room"),
        ("sample end", "End"),
        ("sample rate", "Smp Rate"),
        ("sample start", "Start"),
        ("saturation", "Saturate"),
        ("scratch active", "Scratch"),
        ("scratch delta", "Scr Dlt"),
        ("scrub beats", "Scrub"),
        ("selected type", "Type"),
        ("sidechain", "Sidech"),
        ("source bpm", "Src BPM"),
        ("spectral morph", "Spec"),
        ("spectral tilt", "Tilt"),
        ("spin up duration", "Spin Up"),
        ("stereo spread", "Spread"),
        ("stereo width", "Width"),
        ("sync phase active", "Sync Phs"),
        ("sync quantize", "Quantize"),
        ("table size", "Table Sz"),
        ("target bpm", "Tgt BPM"),
        ("target downbeat", "Downbeat"),
        ("threshold", "Thresh"),
        ("timbre -> cutoff", "Tmb Cut"),
        ("time stretch", "Stretch"),
        ("time stretch ratio", "Stretch"),
        ("tremolo depth", "Trem Dp"),
        ("tremolo rate", "Trem Rt"),
        ("unison detune", "Uni Det"),
        ("vel curve", "Vel Crv"),
        ("vel to amp", "Vel Amp"),
        ("vel to attack", "Vel Atk"),
        ("vel to cutoff", "Vel Cut"),
        ("vel to cutoff st", "Vel Cut"),
        ("vel to filter env", "Vel FEnv"),
        ("vel to sample offset", "Vel Ofs"),
        ("velocity curve", "Vel Crv"),
        ("vibrato delay", "Vib Dly"),
        ("vibrato depth", "Vib Dpth"),
        ("vibrato rate", "Vib Rate"),
        ("wet level", "Wet"),
        ("wet mix", "Wet"),
    ];
    EXACT_LABELS
        .binary_search_by_key(&lower, |&(k, _)| k)
        .map_or(None, |idx| Some(EXACT_LABELS[idx].1))
}

/// Abbreviates multi-word parameter labels to `<= 10` characters without `".."` ellipsis suffixes.
fn abbreviate_word_tokens(cleaned: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for word in cleaned.split_whitespace() {
        let lower_word = word.to_ascii_lowercase();
        if matches!(
            lower_word.as_str(),
            "custom" | "active" | "enabled" | "beats" | "param" | "smoothed"
        ) {
            continue;
        }
        parts.push(match lower_word.as_str() {
            "frequency" => "Freq",
            "resonance" => "Res",
            "threshold" => "Thr",
            "feedback" => "FB",
            "sidechain" => "SC",
            "envelope" => "Env",
            "filter" => "Flt",
            "attack" => "Atk",
            "decay" => "Dec",
            "sustain" => "Sus",
            "release" => "Rel",
            "modulation" => "Mod",
            "amount" => "Amt",
            "depth" => "Dpt",
            "duration" => "Dur",
            "length" => "Len",
            "offset" => "Ofs",
            "velocity" => "Vel",
            "oscillator" => "Osc",
            "harmonic" | "harmonics" => "Harm",
            "spectral" => "Spec",
            "saturation" => "Sat",
            "compressor" => "Comp",
            "hysteresis" => "Hyst",
            _ => word,
        });
    }
    let joined = parts.join(" ");
    if joined.chars().count() <= KNOB_LABEL_MAX_CHARS {
        return joined;
    }
    if let [first, .., last] = parts.as_slice() {
        let compact = format!("{first} {last}");
        if compact.chars().count() <= KNOB_LABEL_MAX_CHARS {
            return compact;
        }
    }
    joined.chars().take(KNOB_LABEL_MAX_CHARS).collect()
}

/// Formats a parameter label cleanly so zero labels truncate with `".."` beneath a knob or toggle.
#[must_use]
pub fn format_knob_label(label: &str) -> String {
    let cleaned = label.trim().replace('_', " ");
    let lower = cleaned.to_ascii_lowercase();
    if let Some(exact) = lookup_exact_knob_label(&lower) {
        return exact.to_string();
    }
    if let Some(rest) = lower.strip_prefix("sidechain ") {
        let orig_rest = &cleaned["sidechain ".len()..];
        let candidate = if rest == "gain" {
            "SC Gain".to_string()
        } else {
            format!("SC {orig_rest}")
        };
        if candidate.chars().count() <= KNOB_LABEL_MAX_CHARS {
            return candidate;
        }
        return abbreviate_word_tokens(&candidate);
    }
    if lower.starts_with("custom ") {
        let stripped = &cleaned["custom ".len()..];
        if stripped.chars().count() <= KNOB_LABEL_MAX_CHARS {
            return stripped.to_string();
        }
        return abbreviate_word_tokens(stripped);
    }
    if cleaned.chars().count() <= KNOB_LABEL_MAX_CHARS {
        cleaned
    } else {
        abbreviate_word_tokens(&cleaned)
    }
}

/// Computes a length-adaptive font size so 1–4 character values render large and effortless
/// to read at patch overview while 5+ character values (`440Hz`, `-22.0`) fit cleanly inside the cap.
#[must_use]
const fn knob_value_font_size_for_len(char_count: usize) -> f32 {
    if char_count <= 3 {
        KNOB_VALUE_FONT_SIZE_SHORT
    } else if char_count == 4 {
        KNOB_VALUE_FONT_SIZE
    } else {
        KNOB_VALUE_FONT_SIZE_LONG
    }
}

/// Returns `(ring_color, needle_color, value_text_color)` for resting vs modified/active knobs.
#[must_use]
pub const fn knob_semantic_colors(is_modified_or_active: bool) -> (Color, Color, Color) {
    if is_modified_or_active {
        (KNOB_RING_MODIFIED, KNOB_ACTIVE_ACCENT, KNOB_VALUE_ACTIVE)
    } else {
        (KNOB_RING_DEFAULT, KNOB_NEEDLE_DEFAULT, KNOB_VALUE_DEFAULT)
    }
}

#[derive(Component, Debug, Default)]
struct KnobResetClickStamp {
    last_click_secs: Option<f32>,
}

/// Spawns a touch-friendly `48x48` rotary knob with its live value centered inside the dial cap,
/// double-tap/double-click reset to `default_value`, and a centered non-truncating label below.
pub fn spawn_knob(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    param_name: &str,
    range: (f32, f32),
    value: (f32, f32),
) -> Entity {
    let (min, max) = range;
    let (initial, default_value) = value;
    let unit = KnobValueUnit::from_param_name(param_name);
    let value_str = unit.format(initial);
    let label_str = format_knob_label(label);
    let is_modified = is_knob_modified(initial, default_value, min, max);
    let (_, needle_color, value_color) = knob_semantic_colors(is_modified);

    let mut widget_entity = Entity::PLACEHOLDER;
    commands.entity(parent).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(KNOB_ITEM_WIDTH_PX),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(KNOB_ITEM_ROW_GAP_PX),
                margin: UiRect::all(Val::Px(KNOB_CONTAINER_MARGIN_PX)),
                overflow: bevy::ui::Overflow::clip(),
                ..default()
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            crate::ui::widgets::expansion::ParameterItem {
                param_name: param_name.to_string(),
                expanded_height: 0.0,
            },
        ))
        .with_children(|col| {
            let encoder = vut::widgets::encoder::Encoder::new(label)
                .min(min)
                .max(max)
                .initial_value(initial)
                .accent_color(needle_color)
                .show_label(false);

            widget_entity = encoder.spawn(col, &vut::environment::VutEnvironment::default());

            col.spawn((
                Text::new(label_str),
                TextFont {
                    font_size: bevy::text::FontSize::Px(KNOB_LABEL_FONT_SIZE),
                    ..default()
                },
                TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                TextColor(KNOB_LABEL_COLOR),
                Node {
                    width: Val::Auto,
                    flex_shrink: 0.0,
                    ..default()
                },
                Pickable::IGNORE,
                FocusPolicy::Pass,
                KnobLabelText,
            ));
        });
    });

    commands
        .entity(widget_entity)
        .insert((
            Knob {
                label: label.to_string(),
                param_name: param_name.to_string(),
                min,
                max,
                value: initial,
                effective_value: initial,
                default_value,
            },
            KnobResetClickStamp::default(),
        ))
        .with_children(|dial| {
            dial.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                ZIndex(2),
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .with_children(|center_overlay| {
                let init_font_px = knob_value_font_size_for_len(value_str.chars().count());
                center_overlay.spawn((
                    Text::new(value_str),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(init_font_px),
                        ..default()
                    },
                    TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                    TextColor(value_color),
                    Node {
                        width: Val::Auto,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                    crate::ui::theme::FixedThemeSurface,
                    KnobValueText {
                        knob_entity: widget_entity,
                        unit,
                        cached_viewport: None,
                    },
                ));
            });
        })
        .observe(
            move |trigger: On<PointerClick>,
                  time: Res<Time>,
                  mut q_knob: Query<(
                &mut Knob,
                &mut vut::widgets::encoder::EncoderState,
                &mut vut::widgets::encoder::EncoderMomentum,
                &mut KnobResetClickStamp,
                Option<&mut vut::widgets::input_control::DirectNumericEntry>,
            )>,
                  mut pending: Option<ResMut<PendingEncoderSyncs>>| {
                if trigger.button != PointerButton::Primary {
                    return;
                }
                let now = time.elapsed_secs();
                if !now.is_finite() {
                    return;
                }
                let Ok((mut knob, mut enc_state, mut momentum, mut stamp, direct_entry)) =
                    q_knob.get_mut(widget_entity)
                else {
                    return;
                };
                if stamp.last_click_secs.is_some_and(|prev| {
                    (now - prev) >= 0.0 && (now - prev) <= KNOB_DOUBLE_TAP_RESET_SECS
                }) {
                    let reset_val = knob.default_value.clamp(knob.min, knob.max);
                    knob.value = reset_val;
                    knob.effective_value = reset_val;
                    enc_state.current = reset_val;
                    momentum.velocity = 0.0;
                    stamp.last_click_secs = None;
                    if let Some(mut entry) = direct_entry
                        && entry.as_ref().active
                    {
                        entry.active = false;
                        entry.buffer.clear();
                    }
                    if let Some(ref mut p) = pending {
                        p.0.insert(widget_entity);
                    }
                } else {
                    stamp.last_click_secs = Some(now);
                }
            },
        );

    widget_entity
}

type AddedKnobTextFilter = Or<(Added<KnobValueText>, Added<KnobLabelText>)>;

/// Attaches the bold high-legibility font (`Theme::font_main()`, `FiraSans-Bold.ttf`) once to
/// newly spawned `KnobValueText` and `KnobLabelText` entities.
fn hydrate_knob_value_mono_font(
    asset_server: Option<Res<AssetServer>>,
    mut added_q: Query<&mut TextFont, AddedKnobTextFilter>,
) {
    if added_q.is_empty() {
        return;
    }
    let Some(asset_server) = asset_server else {
        return;
    };
    let bold_font = asset_server.load(Theme::font_main());
    for mut tf in &mut added_q {
        tf.font = bevy::text::FontSource::Handle(bold_font.clone());
    }
}

/// Restores knob values from persisted `NodeState` in `TonaRackState`.
pub fn restore_knob_values(
    mut knobs: Query<
        (
            &mut Knob,
            &mut vut::widgets::encoder::EncoderState,
            &ChildOf,
        ),
        Added<Knob>,
    >,
    parents: Query<&ChildOf>,
    node_id_query: Query<&NodeId>,
    tonarack_state: Res<crate::core::state::TonaRackState>,
) {
    if knobs.is_empty() {
        return;
    }
    for (mut knob, mut state, parent) in &mut knobs {
        if let Some(node_id) = find_ancestor_node_id(parent.0, &parents, &node_id_query)
            && let Some(node_data) = tonarack_state.nodes.get(&node_id.0)
            && let Some(audio_engine::graph::DataValue::Control(val)) =
                node_data.state.get_parameter(&knob.param_name)
        {
            knob.value = val;
            knob.effective_value = val;
            state.current = val;
        }
    }
}

/// Tracks knob entities updated from `EncoderState` on the current frame.
///
/// Ensures [`handle_knob_parameter_updates`] never drops non-drag resets or final momentum settles.
#[derive(Resource, Default, Debug)]
pub struct PendingEncoderSyncs(pub std::collections::HashSet<Entity>);

/// Syncs `EncoderState` to `Knob` value when the user drags, resets, or coasts the encoder.
pub fn sync_encoder_to_knob(
    mut query: Query<
        (Entity, &mut Knob, &vut::widgets::encoder::EncoderState),
        Changed<vut::widgets::encoder::EncoderState>,
    >,
    mut pending: Option<ResMut<PendingEncoderSyncs>>,
) {
    for (entity, mut knob, state) in &mut query {
        if (knob.value - state.current).abs() > f32::EPSILON {
            knob.value = state.current;
            if let Some(ref mut pending_emits) = pending {
                pending_emits.0.insert(entity);
            }
        }
    }
}

/// Syncs `Knob` value to `EncoderState` when backend changes the value.
pub fn sync_knob_to_encoder(
    mut query: Query<
        (
            &Knob,
            &mut vut::widgets::encoder::EncoderState,
            Option<&vut::widgets::UserManipulating>,
        ),
        Changed<Knob>,
    >,
) {
    for (knob, mut state, user_manip) in &mut query {
        if user_manip.is_some() {
            continue;
        }
        if (state.current - knob.value).abs() > f32::EPSILON {
            state.current = knob.value;
        }
    }
}

fn find_owning_viewport(
    start: Entity,
    q_parents: &Query<&ChildOf>,
    q_viewports: &Query<Has<NodeBypassed>, With<NodeViewport>>,
) -> Option<(Entity, bool)> {
    let mut curr = start;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok(byp) = q_viewports.get(curr) {
            return Some((curr, byp));
        }
        let Ok(p) = q_parents.get(curr) else {
            break;
        };
        curr = p.0;
    }
    None
}

type ChangedKnobFilter = Or<(Added<Knob>, Changed<Knob>)>;
type KnobVisualQueries<'w, 's> = (
    Query<'w, 's, &'static mut BorderColor, With<vut::widgets::encoder::EncoderRing>>,
    Query<'w, 's, &'static mut BackgroundColor, With<vut::widgets::encoder::EncoderFill>>,
);
type BypassEdgeQueries<'w, 's> = (
    Query<'w, 's, (), Added<NodeBypassed>>,
    RemovedComponents<'w, 's, NodeBypassed>,
);

type KnobValueTextUpdateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut KnobValueText,
        &'static mut Text,
        &'static mut TextFont,
        &'static mut TextColor,
    ),
>;

/// Updates formatted numeric value text and semantic ring/needle colors on `Knob` or bypass edges.
///
/// Performs zero string allocations across all knobs on steady and active-tweak frames.
pub fn update_knob_value_text(
    knobs: Query<(&Knob, Option<&Children>)>,
    dirty_knobs: Query<(), ChangedKnobFilter>,
    (added_bypass, mut removed_bypass): BypassEdgeQueries,
    (mut value_texts, mut format_scratch): (KnobValueTextUpdateQuery, Local<String>),
    (mut rings, mut fills): KnobVisualQueries,
    q_parents: Query<&ChildOf>,
    q_viewports: Query<Has<NodeBypassed>, With<NodeViewport>>,
) {
    let bypass_changed = !added_bypass.is_empty() || removed_bypass.read().count() > 0;
    let knobs_clean = dirty_knobs.is_empty();

    for (mut value_text, mut text, mut text_font, mut text_color) in &mut value_texts {
        let is_new = value_text.is_added();
        if !bypass_changed && knobs_clean && !is_new {
            continue;
        }
        let knob_entity = value_text.knob_entity;
        let knob_dirty = is_new || (!knobs_clean && dirty_knobs.contains(knob_entity));
        if !knob_dirty && !bypass_changed {
            continue;
        }

        let Ok((knob, children_opt)) = knobs.get(knob_entity) else {
            continue;
        };

        if knob_dirty {
            value_text.unit.write_to(&mut format_scratch, knob.value);
            if text.0 != *format_scratch {
                text.0.clone_from(&format_scratch);
            }
            let target_sz = bevy::text::FontSize::Px(knob_value_font_size_for_len(
                format_scratch.chars().count(),
            ));
            if text_font.font_size != target_sz {
                text_font.font_size = target_sz;
            }
        }

        let is_bypassed = if let Some(vp) = value_text.cached_viewport
            && let Ok(byp) = q_viewports.get(vp)
        {
            byp
        } else if let Some((vp, byp)) = find_owning_viewport(knob_entity, &q_parents, &q_viewports)
        {
            if value_text.cached_viewport != Some(vp) {
                value_text.cached_viewport = Some(vp);
            }
            byp
        } else {
            false
        };

        let is_modified = is_knob_modified(knob.value, knob.default_value, knob.min, knob.max);
        let (ring_color, needle_color, val_color) = if is_bypassed {
            (
                KNOB_BYPASSED_RING,
                KNOB_BYPASSED_NEEDLE,
                KNOB_BYPASSED_VALUE,
            )
        } else {
            knob_semantic_colors(is_modified)
        };
        if text_color.0 != val_color {
            text_color.0 = val_color;
        }
        if let Some(children) = children_opt {
            for &child in children {
                if let Ok(mut border) = rings.get_mut(child) {
                    let expected = BorderColor::all(ring_color);
                    if *border != expected {
                        *border = expected;
                    }
                }
                if let Ok(mut bg) = fills.get_mut(child)
                    && bg.0 != needle_color
                {
                    bg.0 = needle_color;
                }
            }
        }
    }
}

type UserKnobQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Knob>,
        &'static ChildOf,
        Option<&'static crate::ui::sync::CachedNodeId>,
        Option<&'static vut::widgets::UserManipulating>,
        Option<Ref<'static, vut::widgets::encoder::EncoderMomentum>>,
    ),
    Changed<Knob>,
>;

/// System parameters for resolving parent `NodeId` and preventing backend-sync echo loops.
#[derive(bevy::ecs::system::SystemParam)]
pub struct KnobParameterSyncParams<'w, 's> {
    parent_query: Query<'w, 's, &'static ChildOf>,
    node_id_query: Query<'w, 's, &'static NodeId>,
    tonarack_state: Option<Res<'w, crate::core::state::TonaRackState>>,
    animated_values: Option<Res<'w, crate::ui::sync::AnimatedParameterValues>>,
    pending_syncs: Option<ResMut<'w, PendingEncoderSyncs>>,
}

impl std::fmt::Debug for KnobParameterSyncParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KnobParameterSyncParams")
            .finish_non_exhaustive()
    }
}

#[must_use]
fn find_ancestor_node_id(
    mut current: Entity,
    parent_query: &Query<&ChildOf>,
    node_id_query: &Query<&NodeId>,
) -> Option<NodeId> {
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok(node_id) = node_id_query.get(current) {
            return Some(*node_id);
        }
        if let Ok(parent) = parent_query.get(current) {
            current = parent.0;
        } else {
            return None;
        }
    }
    None
}

#[must_use]
fn knob_matches_backend_state(
    node_uuid: uuid::Uuid,
    knob: &Knob,
    tonarack_state: Option<&crate::core::state::TonaRackState>,
    animated_values: Option<&crate::ui::sync::AnimatedParameterValues>,
) -> bool {
    if let Some(anim) = animated_values
        && let Some(anim_val) = anim.get_value(node_uuid, &knob.param_name)
        && (knob.value - anim_val).abs() <= BACKEND_SYNC_MATCH_EPSILON
    {
        return true;
    }
    if let Some(state) = tonarack_state
        && let Some(node_data) = state.nodes.get(&node_uuid)
        && let Some(audio_engine::graph::DataValue::Control(state_val)) =
            node_data.state.get_parameter(&knob.param_name)
        && (knob.value - state_val).abs() <= BACKEND_SYNC_MATCH_EPSILON
    {
        return true;
    }
    false
}

/// Dispatches `AppEvent::ParameterChange` for user, momentum, or reset knob updates.
///
/// Suppresses feedback echoes when `Knob::value` already matches backend or animated state.
pub fn handle_knob_parameter_updates(
    knobs: UserKnobQuery,
    mut sync_params: KnobParameterSyncParams,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
) {
    for (entity, knob, parent, cached_node_id, user_manip, momentum) in &knobs {
        let from_encoder = sync_params
            .pending_syncs
            .as_deref_mut()
            .is_some_and(|pending| pending.0.remove(&entity));
        if knob.is_added() {
            continue;
        }
        let Some(node_uuid) = cached_node_id.map(|c| c.0).or_else(|| {
            find_ancestor_node_id(
                parent.0,
                &sync_params.parent_query,
                &sync_params.node_id_query,
            )
            .map(|id| id.0)
        }) else {
            continue;
        };
        let is_user_or_momentum = user_manip.is_some()
            || from_encoder
            || momentum.is_some_and(|m| m.velocity.abs() > 0.0 || m.is_changed());
        let matches_backend = !is_user_or_momentum
            && knob_matches_backend_state(
                node_uuid,
                &knob,
                sync_params.tonarack_state.as_deref(),
                sync_params.animated_values.as_deref(),
            );
        if matches_backend {
            continue;
        }
        app_events.write(crate::core::events::AppEvent::ParameterChange {
            node_id: node_uuid,
            param_name: knob.param_name.clone(),
            value: knob.value,
        });
    }
    if let Some(ref mut pending) = sync_params.pending_syncs {
        pending.0.clear();
    }
}

/// Plugin for the `Knob` widget.
#[derive(Debug)]
pub struct KnobPlugin;

impl Plugin for KnobPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<KnobValueUnit>()
            .init_resource::<PendingEncoderSyncs>()
            .add_message::<bevy::input::keyboard::KeyboardInput>()
            .add_message::<bevy::input::mouse::MouseWheel>();
        if !app.is_plugin_added::<vut::widgets::VutWidgetsPlugin>() {
            app.add_systems(
                Update,
                (
                    vut::widgets::input_control::handle_fader_and_encoder_keyboard_and_direct_entry,
                    vut::widgets::input_control::sync_direct_entry_badges,
                    vut::widgets::input_control::handle_fader_and_encoder_mouse_wheel,
                    vut::widgets::encoder::update_encoder_momentum,
                    vut::widgets::encoder::update_encoder_animations,
                    vut::widgets::encoder::sync_encoder_visual_rotation,
                )
                    .chain(),
            );
        }
        app.add_systems(
            Update,
            (
                hydrate_knob_value_mono_font,
                restore_knob_values,
                sync_encoder_to_knob
                    .after(vut::widgets::input_control::handle_fader_and_encoder_keyboard_and_direct_entry)
                    .after(vut::widgets::input_control::handle_fader_and_encoder_mouse_wheel)
                    .after(vut::widgets::encoder::update_encoder_animations),
                sync_knob_to_encoder,
                update_knob_value_text,
                handle_knob_parameter_updates
                    .after(vut::widgets::encoder::sync_encoder_visual_rotation),
            )
                .chain(),
        );
    }
}

#[cfg(test)]
mod tests;
