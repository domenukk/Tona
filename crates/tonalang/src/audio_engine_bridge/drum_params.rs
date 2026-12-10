//! `DrumMachine` parameter translation: maps high-level `Tona` drum voice settings
//! (`#rim`, `brightness: 2400.hz`, `decay: 72.ms`, ...) onto per-pad engine parameters.
//!
//! ## Canonical `brightness:` vs `pitch:` Disambiguation
//! When only `pitch:` or only `brightness:` is specified on `Drum(...)`, it retains its full
//! single-parameter mapping. When **both** `pitch:` (or `tune:`) and `brightness:` are specified
//! in the same voice/kit scope:
//! - **Metallic / idiophone voices** (`ClosedHat`, `OpenHat`, `Clap`, `Crash`, `Ride`,
//!   `Cowbell`/`Rim`/`Clave`/`Woodblock`, `Shaker`, `Guiro`, `Tambourine`): `brightness:` owns
//!   the voice's pitch/air axis (`pad{N}_pitch` for Hz values `> 1.0`, or `pad{N}_pitch` +
//!   default `pad{N}_tone` for normalized `0.0..=1.0`), and `pitch:` is ignored so a neutral
//!   pad `pitch:` never overwrites an explicit spectral `brightness:`.
//! - **Membrane voices** (`Kick`, `Snare`, `Tom`, `Conga`, `Bongo`): `pitch:` owns `pad{N}_pitch`
//!   (fundamental tuning), while `brightness:` shapes `pad{N}_tone` when `tone:` is omitted and
//!   never overwrites `pad{N}_pitch`.
//! - **Untyped 16-pad kits** (`Drum(pitch: ..., brightness: ...)`): `pitch:` applies to membrane
//!   pads and `brightness:` applies to metallic/idiophone pads.

use alloc::string::{String, ToString};

use audio_engine::dsp::{DEFAULT_PADS, DrumModel};
use hashbrown::HashMap;

use crate::types::constants::{
    PARAM_BRIGHTNESS, PARAM_CHOKE, PARAM_COMP, PARAM_DEC, PARAM_DECAY, PARAM_FINE,
    PARAM_MASTER_TUNE, PARAM_MODEL, PARAM_NOISE, PARAM_PITCH, PARAM_PUNCH, PARAM_SLICE_LEN,
    PARAM_SLICE_START, PARAM_SNAP, PARAM_TONE, PARAM_TUNE, PARAM_TYPE,
};

/// Canonical `DrumMachine` deterministic PRNG seed parameter name (`0.0..=16_777_215.0`).
pub const PARAM_SEED: &str = "seed";

/// Maximum exact integer seed representable in 24-bit IEEE-754 `f32` mantissa (`DrumMachineNode`).
pub const MAX_EXACT_DRUM_SEED_U64: u64 = 16_777_215;

/// Internal config marker for Hz-valued `pitch:` expressions.
const INTERNAL_HZ_PITCH_KEY: &str = "__hz_pitch";

/// Reference Hz ceiling when mapping Hz `brightness:` onto `tone` (`0..=1`) for membrane voices
/// whose `pad{N}_pitch` is already owned by an explicit `pitch:`.
const MEMBRANE_BRIGHTNESS_TONE_REF_HZ: f32 = 8_000.0;

/// Normalizes a 64-bit deterministic song seed into the exact `0.0..=16_777_215.0` `f32` domain.
///
/// Preserves `0..=16_777_215` as exact integers and wraps larger seeds into `1..=16_777_215` for
/// `DrumMachineNode` without saturation collisions.
#[must_use]
pub const fn normalize_drum_seed_u64(raw_seed: u64) -> f32 {
    if raw_seed == 0 {
        0.0
    } else if raw_seed <= MAX_EXACT_DRUM_SEED_U64 {
        raw_seed as f32
    } else {
        (1 + ((raw_seed - 1) % MAX_EXACT_DRUM_SEED_U64)) as f32
    }
}

#[must_use]
fn normalize_drum_seed_f32(raw_val: f32) -> f32 {
    if !raw_val.is_finite() || raw_val <= 0.0 {
        0.0
    } else {
        normalize_drum_seed_u64(raw_val.round() as u64)
    }
}

#[must_use]
const fn is_metallic_drum_model(model: DrumModel) -> bool {
    matches!(
        model,
        DrumModel::ClosedHat
            | DrumModel::OpenHat
            | DrumModel::Clap
            | DrumModel::Crash
            | DrumModel::Ride
            | DrumModel::Cowbell
            | DrumModel::Shaker
            | DrumModel::Guiro
            | DrumModel::Tambourine
    )
}

/// Resolves the drum pad index for a given drum type string (e.g., "kick" -> 0, "cowbell" -> 7).
#[must_use]
pub fn drum_type_to_pad_index(type_str: &str) -> usize {
    use audio_engine::modules::drum_machine::{
        PAD_IDX_CLAP, PAD_IDX_CLOSED_HAT, PAD_IDX_COWBELL, PAD_IDX_CRASH, PAD_IDX_KICK,
        PAD_IDX_OPEN_HAT, PAD_IDX_RIDE, PAD_IDX_SNARE, PAD_IDX_TAMBOURINE, PAD_IDX_TOM_1,
        PAD_IDX_TOM_2, PAD_IDX_TOM_3,
    };
    let lower = type_str.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "snare" | "sd" | "snare_drum" => PAD_IDX_SNARE,
        "hat_closed" | "closed_hat" | "ch" | "hat" | "hats" | "hat_c" | "hats_c"
        | "hihat_closed" | "shaker" | "shaker_closed" | "closed_shaker" | "maracas" | "guiro"
        | "guiro_short" | "guacharaca" | "maracon" | "cabasa" => PAD_IDX_CLOSED_HAT,
        "hat_open" | "open_hat" | "oh" | "hihat_open" | "hat_o" | "hats_o" | "shaker_open"
        | "open_shaker" | "guiro_long" => PAD_IDX_OPEN_HAT,
        "clap" | "cp" | "handclap" => PAD_IDX_CLAP,
        "tambourine" | "tamb" | "pandereta" => PAD_IDX_TAMBOURINE,
        "crash" | "cymbal" => PAD_IDX_CRASH,
        "ride" | "ride_cymbal" => PAD_IDX_RIDE,
        "cowbell" | "cb" | "clave" | "claves" | "agogo" | "rim" | "rimshot" | "woodblock" => {
            PAD_IDX_COWBELL
        }
        "tom_1" | "tom1" | "tom_hi" | "high_tom" | "perc" | "bongo" | "bongo_hi" | "hi_bongo"
        | "bongo_high" | "high_bongo" | "quinto" | "timbale" | "timbale_hi" | "hi_timbale"
        | "llamador" | "tambores" | "tambor" => PAD_IDX_TOM_1,
        "tom_2" | "tom2" | "tom_mid" | "mid_tom" | "conga" | "conga_hi" | "hi_conga"
        | "conga_high" | "high_conga" | "bongo_lo" | "lo_bongo" | "low_bongo" | "timbale_lo"
        | "lo_timbale" | "low_timbale" => PAD_IDX_TOM_2,
        "tom" | "tom_3" | "tom3" | "tom_lo" | "low_tom" | "conga_lo" | "lo_conga" | "low_conga"
        | "tumba" | "alegre" => PAD_IDX_TOM_3,
        _ => PAD_IDX_KICK,
    }
}

/// Clave/cowbell pitch scale: a brightness of this many Hz maps to normalized pitch `1.0`.
const WOOD_CLICK_PITCH_SCALE_HZ: f32 = 1600.0;
/// Default click frequency of a rimshot / side-stick / woodblock when no `brightness:` is given.
const RIM_DEFAULT_CLICK_HZ: f32 = 2400.0;

/// Wooden click voices that use the clave/cowbell model with a bright default pitch.
fn is_wood_click_type(lower_type: &str) -> bool {
    matches!(lower_type, "rim" | "rimshot" | "woodblock")
}

/// Maximum decay time in milliseconds — maps to the 1.0 end of the normalized range.
pub const DRUM_MAX_DECAY_MS: f32 = 2000.0;

/// Normalizes a decay value (in seconds if <= 10.0, or in milliseconds if > 10.0) to 0.0-1.0 range for the `DrumMachine`.
#[must_use]
pub fn normalize_decay_ms(val: f32) -> f32 {
    let ms = if val <= 10.0 { val * 1000.0 } else { val };
    (ms / DRUM_MAX_DECAY_MS).clamp(0.0, 1.0)
}

/// Normalizes a Hz brightness value to a pitch 0.0-1.0 for the `DrumMachine`.
#[must_use]
pub fn normalize_brightness_hz(hz: f32, drum_type: &str) -> f32 {
    let lower = drum_type
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    match lower.as_str() {
        "cowbell" | "cb" | "clave" | "claves" | "agogo" | "rim" | "rimshot" | "woodblock" => {
            (hz / WOOD_CLICK_PITCH_SCALE_HZ).clamp(0.01, 10.0)
        }
        "crash" | "cymbal" => (hz / 4000.0).clamp(0.01, 10.0),
        "ride" | "ride_cymbal" => (hz / 5000.0).clamp(0.01, 10.0),
        "clap" | "cp" | "handclap" => (hz / 2400.0).clamp(0.01, 10.0),
        "kick" | "bd" | "bass_drum" | "sub_kick" | "808" => ((hz - 36.0) / 40.0).clamp(0.0, 1.0),
        "snare" | "sd" | "snare_drum" => ((hz - 100.0) / 200.0).clamp(0.0, 1.0),
        "conga" | "conga_hi" | "hi_conga" | "conga_high" | "high_conga" | "conga_lo"
        | "lo_conga" | "low_conga" | "quinto" | "tumba" | "llamador" | "alegre" | "tambores"
        | "tambor" => ((hz - 170.0) / 210.0).clamp(0.05, 1.0),
        "bongo" | "bongo_hi" | "hi_bongo" | "bongo_high" | "high_bongo" | "bongo_lo"
        | "lo_bongo" | "low_bongo" => ((hz - 220.0) / 240.0).clamp(0.05, 1.0),
        "tom" | "tom_1" | "tom1" | "tom_2" | "tom2" | "tom_3" | "tom3" | "tom_hi" | "tom_mid"
        | "tom_lo" | "high_tom" | "mid_tom" | "low_tom" | "perc" | "timbale" | "timbale_hi"
        | "hi_timbale" | "timbale_lo" | "lo_timbale" | "low_timbale" => {
            ((hz - 80.0) / 100.0).clamp(0.0, 1.0)
        }
        "hat" | "hihat" | "hi_hat" | "hat_closed" | "closed_hat" | "ch" | "hat_open"
        | "open_hat" | "oh" | "pedal_hat" | "hat_pedal" => {
            const HAT_NEUTRAL_HZ: f32 = 6_400.0;
            const HAT_BRIGHT_SPAN_HZ: f32 = 13_600.0;
            if hz <= HAT_NEUTRAL_HZ {
                (hz / (2.0 * HAT_NEUTRAL_HZ)).clamp(0.0, 0.5)
            } else {
                (0.5 + (hz - HAT_NEUTRAL_HZ) / HAT_BRIGHT_SPAN_HZ).clamp(0.5, 1.0)
            }
        }
        _ => (hz / 20000.0).clamp(0.0, 1.0),
    }
}

/// Internal config marker indicating that `pitch` was specified with an explicit Hz/note unit.
pub const DRUM_PITCH_UNIT_HZ_KEY: &str = "__drum_pitch_unit_hz";

struct DrumVoiceTarget<'a> {
    explicit_type: Option<&'a str>,
    type_str: &'a str,
    pad_idx: usize,
    lower_type: String,
    model_val: f32,
    is_tuned_perc: bool,
    is_shaker_type: bool,
    is_subpad_override: bool,
    pitch_is_hz: bool,
    has_both_pitch_and_brightness: bool,
    has_explicit_tone: bool,
    has_explicit_snap: bool,
    has_explicit_comp: bool,
}

#[must_use]
fn is_known_kit_drum_voice(lower: &str) -> bool {
    matches!(
        lower,
        "kick"
            | "bd"
            | "bass_drum"
            | "sub_kick"
            | "808"
            | "snare"
            | "sd"
            | "snare_drum"
            | "hat_closed"
            | "closed_hat"
            | "ch"
            | "hat"
            | "hats"
            | "hat_c"
            | "hats_c"
            | "hihat_closed"
            | "hat_open"
            | "open_hat"
            | "oh"
            | "hihat_open"
            | "hat_o"
            | "hats_o"
            | "clap"
            | "cp"
            | "handclap"
            | "crash"
            | "cymbal"
            | "ride"
            | "ride_cymbal"
            | "tom"
            | "tom_1"
            | "tom1"
            | "tom_hi"
            | "high_tom"
            | "tom_2"
            | "tom2"
            | "tom_mid"
            | "mid_tom"
            | "tom_3"
            | "tom3"
            | "tom_lo"
            | "low_tom"
    )
}

#[must_use]
fn is_known_perc_or_latin_voice(lower: &str) -> bool {
    matches!(
        lower,
        "shaker"
            | "shaker_closed"
            | "closed_shaker"
            | "shaker_open"
            | "open_shaker"
            | "maracas"
            | "guiro"
            | "guiro_short"
            | "guiro_long"
            | "guacharaca"
            | "maracon"
            | "cabasa"
            | "tambourine"
            | "tamb"
            | "pandereta"
            | "cowbell"
            | "cb"
            | "clave"
            | "claves"
            | "agogo"
            | "rim"
            | "rimshot"
            | "woodblock"
            | "perc"
            | "bongo"
            | "bongo_hi"
            | "hi_bongo"
            | "bongo_high"
            | "high_bongo"
            | "bongo_lo"
            | "lo_bongo"
            | "low_bongo"
            | "conga"
            | "conga_hi"
            | "hi_conga"
            | "conga_high"
            | "high_conga"
            | "conga_lo"
            | "lo_conga"
            | "low_conga"
            | "quinto"
            | "tumba"
            | "timbale"
            | "timbale_hi"
            | "hi_timbale"
            | "timbale_lo"
            | "lo_timbale"
            | "low_timbale"
            | "llamador"
            | "tambores"
            | "tambor"
            | "alegre"
    )
}

/// Returns `true` when `type_str` names a recognized `DrumMachine` pad voice (`kick`, `cowbell`, ...).
#[must_use]
pub fn is_known_drum_voice(type_str: &str) -> bool {
    let lower = type_str.trim().trim_start_matches('#').to_ascii_lowercase();
    is_known_kit_drum_voice(&lower) || is_known_perc_or_latin_voice(&lower)
}

fn build_drum_voice_target(
    explicit_type: Option<&str>,
    numeric_type: Option<f32>,
    pitch_is_hz: bool,
) -> DrumVoiceTarget<'_> {
    let type_str = explicit_type.unwrap_or("kick");
    let pad_idx = drum_type_to_pad_index(type_str);
    let lower_type = type_str.trim().trim_start_matches('#').to_ascii_lowercase();

    let model_val = if let Some(num_model) = numeric_type {
        num_model
    } else {
        match lower_type.as_str() {
            "snare" | "sd" | "snare_drum" => 1.0,
            "hat_closed" | "closed_hat" | "ch" | "hat" | "hats" | "hat_c" | "hats_c"
            | "hihat_closed" => 2.0,
            "hat_open" | "open_hat" | "oh" | "hihat_open" | "hat_o" | "hats_o" => 3.0,
            "clap" | "cp" | "handclap" => 4.0,
            "crash" | "cymbal" => 5.0,
            "ride" | "ride_cymbal" => 6.0,
            "cowbell" | "cb" | "clave" | "claves" | "agogo" | "rim" | "rimshot" | "woodblock" => {
                7.0
            }
            "conga" | "conga_hi" | "hi_conga" | "conga_high" | "high_conga" | "conga_lo"
            | "lo_conga" | "low_conga" | "quinto" | "tumba" | "llamador" | "alegre"
            | "tambores" | "tambor" => 9.0,
            "bongo" | "bongo_hi" | "hi_bongo" | "bongo_high" | "high_bongo" | "bongo_lo"
            | "lo_bongo" | "low_bongo" => 10.0,
            "shaker" | "shaker_closed" | "closed_shaker" | "shaker_open" | "open_shaker"
            | "maracas" | "maracon" | "cabasa" => 11.0,
            "guiro" | "guiro_short" | "guiro_long" | "guacharaca" => 12.0,
            "tambourine" | "tamb" | "pandereta" => 13.0,
            "tom" | "tom_1" | "tom1" | "tom_2" | "tom2" | "tom_3" | "tom3" | "tom_hi"
            | "tom_mid" | "tom_lo" | "high_tom" | "mid_tom" | "low_tom" | "perc" | "timbale"
            | "timbale_hi" | "hi_timbale" | "timbale_lo" | "lo_timbale" | "low_timbale" => 8.0,
            _ => 0.0_f32,
        }
    };
    let is_tuned_perc = matches!(model_val as u8, 8..=10);
    let is_shaker_type = matches!(model_val as u8, 11 | 12);
    DrumVoiceTarget {
        explicit_type,
        type_str,
        pad_idx,
        lower_type,
        model_val,
        is_tuned_perc,
        is_shaker_type,
        is_subpad_override: false,
        pitch_is_hz,
        has_both_pitch_and_brightness: false,
        has_explicit_tone: false,
        has_explicit_snap: false,
        has_explicit_comp: false,
    }
}

#[must_use]
fn config_has_pitch_key(config_params: &HashMap<String, serde_json::Value>) -> bool {
    config_params.contains_key(PARAM_PITCH)
        || config_params.contains_key(PARAM_TUNE)
        || config_params.contains_key(INTERNAL_HZ_PITCH_KEY)
}

#[must_use]
fn scoped_voice_has_key(
    config_params: Option<&HashMap<String, serde_json::Value>>,
    voice: &str,
    sub_key: &str,
) -> bool {
    let Some(map) = config_params else {
        return false;
    };
    map.keys().any(|full| {
        full.split_once('.').is_some_and(|(v, s)| {
            v.trim().eq_ignore_ascii_case(voice.trim()) && s.trim().eq_ignore_ascii_case(sub_key)
        })
    })
}

#[must_use]
fn has_explicit_wood_click_pitch(config_params: &HashMap<String, serde_json::Value>) -> bool {
    if config_has_pitch_key(config_params) {
        return true;
    }
    config_params
        .get(PARAM_BRIGHTNESS)
        .and_then(serde_json::Value::as_f64)
        .is_some_and(|v| v > 1.0)
}

fn resolve_drum_voice_target(
    config_params: &HashMap<String, serde_json::Value>,
) -> DrumVoiceTarget<'_> {
    let explicit_type = config_params
        .get(PARAM_TYPE)
        .or_else(|| config_params.get("drum_type"))
        .and_then(serde_json::Value::as_str);
    let numeric_type = config_params
        .get(PARAM_TYPE)
        .or_else(|| config_params.get("drum_type"))
        .and_then(serde_json::Value::as_f64)
        .map(|v| (v as f32).clamp(0.0, 19.0));
    let pitch_is_hz = config_params.contains_key(DRUM_PITCH_UNIT_HZ_KEY);
    let mut target = build_drum_voice_target(explicit_type, numeric_type, pitch_is_hz);
    target.has_both_pitch_and_brightness =
        config_has_pitch_key(config_params) && config_params.contains_key(PARAM_BRIGHTNESS);
    target.has_explicit_tone = config_params.contains_key(PARAM_TONE);
    target.has_explicit_snap =
        config_params.contains_key(PARAM_SNAP) || config_params.contains_key(PARAM_SNAPPY);
    target.has_explicit_comp = config_params.contains_key(PARAM_COMP);
    target
}

fn apply_subpad_gain_or_pan(
    target: &DrumVoiceTarget<'_>,
    k: &str,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) -> bool {
    const MAX_SUBPAD_GAIN: f32 = 4.0;
    const MIN_SUBPAD_PAN: f32 = -1.0;
    const MAX_SUBPAD_PAN: f32 = 1.0;
    if !target.is_subpad_override {
        return false;
    }
    let pad_idx = target.pad_idx;
    if matches!(k, "gain" | "vol" | "volume" | "level" | "amp") {
        out_params.insert(
            alloc::format!("pad{pad_idx}_gain"),
            num_val.clamp(0.0, MAX_SUBPAD_GAIN),
        );
        return true;
    }
    if k == "pan" {
        out_params.insert(
            alloc::format!("pad{pad_idx}_pan"),
            num_val.clamp(MIN_SUBPAD_PAN, MAX_SUBPAD_PAN),
        );
        return true;
    }
    false
}

const PARAM_SNAPPY: &str = "snappy";
const PARAM_RR_MODE: &str = "rr_mode";
const PARAM_ROUND_ROBIN: &str = "round_robin";
const MAX_DRUM_CHOKE_GROUP: f64 = 16.0;

fn apply_drum_hz_brightness_pitch(
    target: &DrumVoiceTarget<'_>,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    const TUNED_MID_RATIO: f32 = 0.78;
    const TUNED_MID_MIN: f32 = 0.08;
    const TUNED_LOW_RATIO: f32 = 0.55;
    const SUBPAD_MIN_PITCH: f32 = 0.05;
    const SHAKER_OPEN_RATIO: f32 = 0.90;

    let normalized = normalize_brightness_hz(num_val, target.type_str);
    let pad_idx = target.pad_idx;
    out_params.insert(alloc::format!("pad{pad_idx}_pitch"), normalized);
    if target.is_tuned_perc {
        out_params.insert("pad8_pitch".to_string(), normalized);
        out_params.insert(
            "pad9_pitch".to_string(),
            (normalized * TUNED_MID_RATIO).clamp(TUNED_MID_MIN, 1.0),
        );
        out_params.insert(
            "pad10_pitch".to_string(),
            (normalized * TUNED_LOW_RATIO).clamp(SUBPAD_MIN_PITCH, 1.0),
        );
    } else if target.is_shaker_type {
        out_params.insert("pad2_pitch".to_string(), normalized);
        if pad_idx != 3 {
            out_params.insert(
                "pad3_pitch".to_string(),
                (normalized * SHAKER_OPEN_RATIO).clamp(SUBPAD_MIN_PITCH, 1.0),
            );
        }
    }
}

fn apply_drum_choke_param(
    target: &DrumVoiceTarget<'_>,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    let clamped = num_val.clamp(0.0, MAX_DRUM_CHOKE_GROUP as f32);
    if target.explicit_type.is_some() {
        out_params.insert(alloc::format!("pad{}_choke", target.pad_idx), clamped);
        if target.is_shaker_type {
            out_params.insert("pad2_choke".to_string(), clamped);
            out_params.insert("pad3_choke".to_string(), clamped);
        }
    } else {
        for idx in 0..PAD_COUNT_MAX {
            out_params.insert(alloc::format!("pad{idx}_choke"), clamped);
        }
    }
}

fn apply_disambiguated_brightness(
    target: &DrumVoiceTarget<'_>,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    if target.explicit_type.is_some() {
        let model = DrumModel::from_f32(target.model_val);
        if is_metallic_drum_model(model) {
            if num_val > 1.0 {
                apply_drum_hz_brightness_pitch(target, num_val, out_params);
            } else {
                let clamped = num_val.clamp(0.0, 1.0);
                out_params.insert(alloc::format!("pad{}_pitch", target.pad_idx), clamped);
                if target.is_shaker_type {
                    out_params.insert("pad2_pitch".to_string(), clamped);
                    if target.pad_idx != 3 {
                        out_params
                            .insert("pad3_pitch".to_string(), (clamped * 0.90).clamp(0.05, 1.0));
                    }
                }
                if !target.has_explicit_tone {
                    apply_drum_tone_or_brightness(target, clamped, out_params);
                }
            }
        } else if !target.has_explicit_tone {
            let tone_val = if num_val > 1.0 {
                (num_val / MEMBRANE_BRIGHTNESS_TONE_REF_HZ).clamp(0.0, 1.0)
            } else {
                num_val.clamp(0.0, 1.0)
            };
            apply_drum_tone_or_brightness(target, tone_val, out_params);
        }
        return;
    }

    for (idx, pad_def) in DEFAULT_PADS.iter().enumerate() {
        if !is_metallic_drum_model(pad_def.model) {
            continue;
        }
        if num_val > 1.0 {
            let normalized = normalize_brightness_hz(num_val, pad_def.model.tag());
            out_params.insert(alloc::format!("pad{idx}_pitch"), normalized);
        } else {
            let clamped = num_val.clamp(0.0, 1.0);
            out_params.insert(alloc::format!("pad{idx}_pitch"), clamped);
            if !target.has_explicit_tone {
                out_params.insert(alloc::format!("pad{idx}_tone"), clamped);
            }
        }
    }
}

fn apply_single_drum_param(
    target: &DrumVoiceTarget<'_>,
    config_params: Option<&HashMap<String, serde_json::Value>>,
    k: &str,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    if let Some((voice, sub_param)) = k.split_once('.')
        && is_known_drum_voice(voice)
    {
        let mut scoped = build_drum_voice_target(Some(voice), None, target.pitch_is_hz);
        scoped.is_subpad_override = true;
        scoped.is_tuned_perc = false;
        scoped.is_shaker_type = false;
        let scoped_has_pitch = scoped_voice_has_key(config_params, voice, PARAM_PITCH)
            || scoped_voice_has_key(config_params, voice, PARAM_TUNE);
        let scoped_has_brightness = scoped_voice_has_key(config_params, voice, PARAM_BRIGHTNESS);
        scoped.has_both_pitch_and_brightness = scoped_has_pitch && scoped_has_brightness;
        scoped.has_explicit_tone = scoped_voice_has_key(config_params, voice, PARAM_TONE);
        scoped.has_explicit_snap = scoped_voice_has_key(config_params, voice, PARAM_SNAP)
            || scoped_voice_has_key(config_params, voice, PARAM_SNAPPY);
        scoped.has_explicit_comp = scoped_voice_has_key(config_params, voice, PARAM_COMP);
        apply_single_drum_param(&scoped, config_params, sub_param, num_val, out_params);
        return;
    }
    if apply_subpad_gain_or_pan(target, k, num_val, out_params) {
        return;
    }
    let pad_idx = target.pad_idx;
    if k == INTERNAL_HZ_PITCH_KEY {
        if target.has_both_pitch_and_brightness
            && target.explicit_type.is_some()
            && is_metallic_drum_model(DrumModel::from_f32(target.model_val))
        {
            return;
        }
        let normalized = normalize_brightness_hz(num_val, target.type_str);
        out_params.insert(alloc::format!("pad{pad_idx}_pitch"), normalized);
    } else if k == PARAM_BRIGHTNESS && target.has_both_pitch_and_brightness {
        apply_disambiguated_brightness(target, num_val, out_params);
    } else if k == PARAM_BRIGHTNESS && num_val > 1.0 {
        apply_drum_hz_brightness_pitch(target, num_val, out_params);
    } else if matches!(
        k,
        PARAM_DECAY | PARAM_DEC | PARAM_PUNCH | PARAM_SNAP | PARAM_SNAPPY
    ) {
        apply_drum_decay_or_snap(target, k, num_val, out_params);
    } else if k == PARAM_TONE || k == PARAM_BRIGHTNESS {
        apply_drum_tone_or_brightness(target, num_val, out_params);
    } else if k == PARAM_NOISE {
        out_params.insert(
            alloc::format!("pad{pad_idx}_noise"),
            num_val.clamp(0.0, 1.0),
        );
    } else if k == PARAM_COMP {
        out_params.insert(alloc::format!("pad{pad_idx}_comp"), num_val.clamp(0.0, 1.0));
    } else if k == PARAM_FINE {
        out_params.insert(alloc::format!("pad{pad_idx}_fine"), num_val.clamp(0.0, 1.0));
    } else if k == PARAM_CHOKE {
        apply_drum_choke_param(target, num_val, out_params);
    } else if k == PARAM_PITCH || k == PARAM_TUNE {
        apply_drum_pitch_param(target, num_val, out_params);
    } else if k == PARAM_MODEL {
        out_params.insert(alloc::format!("pad{pad_idx}_model"), num_val);
    } else if k == PARAM_SLICE_START {
        out_params.insert(
            alloc::format!("pad{pad_idx}_slice_start"),
            num_val.clamp(0.0, 1.0),
        );
    } else if k == PARAM_SLICE_LEN {
        out_params.insert(
            alloc::format!("pad{pad_idx}_slice_len"),
            num_val.clamp(0.0, 1.0),
        );
    } else if k == PARAM_MASTER_TUNE {
        out_params.insert(PARAM_MASTER_TUNE.to_string(), num_val.clamp(0.0, 1.0));
    } else if matches!(k, "analog_drift" | "drift") {
        out_params.insert("analog_drift".to_string(), num_val.clamp(0.0, 1.0));
    } else if k == PARAM_SEED {
        out_params.insert(PARAM_SEED.to_string(), normalize_drum_seed_f32(num_val));
    } else if k == PARAM_ROUND_ROBIN {
        out_params.insert(PARAM_RR_MODE.to_string(), num_val);
    } else if matches!(k, "vol" | "volume" | "level") {
        out_params.insert("gain".to_string(), num_val);
    } else if k != DRUM_PITCH_UNIT_HZ_KEY {
        // Parameters like cutoff, volume, gain are for downstream effects, keep as-is
        out_params.insert(k.to_string(), num_val);
    }
}

fn apply_drum_decay_or_snap(
    target: &DrumVoiceTarget<'_>,
    k: &str,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    let pad_idx = target.pad_idx;
    if k == PARAM_DECAY || k == PARAM_DEC {
        let normalized = normalize_decay_ms(num_val);
        if target.explicit_type.is_some() {
            out_params.insert(alloc::format!("pad{pad_idx}_decay"), normalized);
            if target.is_tuned_perc {
                for idx in [8_usize, 9, 10] {
                    out_params.insert(alloc::format!("pad{idx}_decay"), normalized);
                }
            } else if target.is_shaker_type {
                out_params.insert("pad2_decay".to_string(), normalized);
                if pad_idx != 3 {
                    out_params.insert(
                        "pad3_decay".to_string(),
                        (normalized * 1.35).clamp(0.0, 1.0),
                    );
                }
            }
        } else {
            for idx in 0..16 {
                out_params.insert(alloc::format!("pad{idx}_decay"), normalized);
            }
        }
    } else {
        let clamped = num_val.clamp(0.0, 1.0);
        let route_punch_to_comp = k == PARAM_PUNCH
            && target.has_explicit_snap
            && !target.has_explicit_comp
            && target.explicit_type.is_some()
            && !is_metallic_drum_model(DrumModel::from_f32(target.model_val));
        let suffix = if route_punch_to_comp { "comp" } else { "snap" };
        if target.explicit_type.is_some() {
            out_params.insert(alloc::format!("pad{pad_idx}_{suffix}"), clamped);
            if target.is_tuned_perc {
                for idx in [8_usize, 9, 10] {
                    out_params.insert(alloc::format!("pad{idx}_{suffix}"), clamped);
                }
            } else if target.is_shaker_type {
                out_params.insert(alloc::format!("pad2_{suffix}"), clamped);
                out_params.insert(alloc::format!("pad3_{suffix}"), clamped);
            }
        } else {
            for idx in 0..16 {
                out_params.insert(alloc::format!("pad{idx}_{suffix}"), clamped);
            }
        }
    }
}

fn apply_drum_tone_or_brightness(
    target: &DrumVoiceTarget<'_>,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    let pad_idx = target.pad_idx;
    if num_val > 1.0 {
        let normalized_pitch = normalize_brightness_hz(num_val, target.type_str);
        out_params
            .entry(alloc::format!("pad{pad_idx}_pitch"))
            .or_insert(normalized_pitch);
        let default_tone = if target.is_shaker_type { 0.5 } else { 0.65 };
        out_params.insert(alloc::format!("pad{pad_idx}_tone"), default_tone);
        if target.is_tuned_perc {
            for idx in [8_usize, 9, 10] {
                out_params.insert(alloc::format!("pad{idx}_tone"), 0.65);
            }
        } else if target.is_shaker_type {
            out_params.insert("pad2_tone".to_string(), 0.5);
            out_params.insert("pad3_tone".to_string(), 0.5);
        }
    } else {
        let clamped = num_val.clamp(0.0, 1.0);
        if target.explicit_type.is_some() {
            out_params.insert(alloc::format!("pad{pad_idx}_tone"), clamped);
            if target.is_tuned_perc {
                for idx in [8_usize, 9, 10] {
                    out_params.insert(alloc::format!("pad{idx}_tone"), clamped);
                }
            } else if target.is_shaker_type {
                out_params.insert("pad2_tone".to_string(), clamped);
                out_params.insert("pad3_tone".to_string(), clamped);
            }
        } else {
            for idx in 0..16 {
                out_params.insert(alloc::format!("pad{idx}_tone"), clamped);
            }
        }
    }
}

fn apply_drum_pitch_param(
    target: &DrumVoiceTarget<'_>,
    num_val: f32,
    out_params: &mut HashMap<String, f32>,
) {
    const DRUM_NORMALIZED_PITCH_MAX: f32 = 1.0;
    const DRUM_SEMITONE_MAX: f32 = 16.0;
    const DRUM_SEMITONE_SPAN: f32 = 24.0;
    const DRUM_NEUTRAL_PITCH: f32 = 0.5;
    if target.has_both_pitch_and_brightness
        && target.explicit_type.is_some()
        && is_metallic_drum_model(DrumModel::from_f32(target.model_val))
    {
        return;
    }
    let pad_idx = target.pad_idx;
    let normalized = if target.pitch_is_hz {
        normalize_brightness_hz(num_val, target.type_str)
    } else if (0.0..=DRUM_NORMALIZED_PITCH_MAX).contains(&num_val) {
        num_val
    } else if num_val > DRUM_SEMITONE_MAX {
        normalize_brightness_hz(num_val, target.type_str)
    } else {
        (DRUM_NEUTRAL_PITCH + num_val / DRUM_SEMITONE_SPAN).clamp(0.0, 1.0)
    };
    if target.explicit_type.is_some() {
        out_params.insert(alloc::format!("pad{pad_idx}_pitch"), normalized);
        if target.is_tuned_perc {
            out_params.insert("pad8_pitch".to_string(), normalized);
            out_params.insert(
                "pad9_pitch".to_string(),
                (normalized * 0.78).clamp(0.08, 1.0),
            );
            out_params.insert(
                "pad10_pitch".to_string(),
                (normalized * 0.55).clamp(0.05, 1.0),
            );
        } else if target.is_shaker_type {
            out_params.insert("pad2_pitch".to_string(), normalized);
            out_params.insert(
                "pad3_pitch".to_string(),
                (normalized * 0.90).clamp(0.05, 1.0),
            );
        }
    } else {
        for (idx, pad_def) in DEFAULT_PADS.iter().enumerate() {
            if target.has_both_pitch_and_brightness && is_metallic_drum_model(pad_def.model) {
                continue;
            }
            out_params.insert(alloc::format!("pad{idx}_pitch"), normalized);
        }
    }
}

/// Translates a single runtime `DrumMachine` parameter update into one or more per-pad
/// engine parameters (`pad{N}_{param}`), matching [`translate_drum_params_from_config`] (`F7.6`).
#[must_use]
pub fn translate_runtime_drum_param(
    config_params: &HashMap<String, serde_json::Value>,
    param: &str,
    value: f64,
) -> alloc::vec::Vec<(String, f32)> {
    let mut target = resolve_drum_voice_target(config_params);
    target.pitch_is_hz = false;
    target.has_both_pitch_and_brightness = false;
    let mut out_params = HashMap::new();
    apply_single_drum_param(
        &target,
        Some(config_params),
        param,
        value as f32,
        &mut out_params,
    );
    let mut updates: alloc::vec::Vec<(String, f32)> = out_params.into_iter().collect();
    updates.sort_by(|a, b| a.0.cmp(&b.0));
    updates
}

/// Translates high-level `Tona` `DrumMachine` parameters into the `pad{N}_{param}`
/// format that `DrumMachineNode::set_parameter_impl` expects.
pub fn translate_drum_params_from_config(
    config_params: &HashMap<String, serde_json::Value>,
    out_params: &mut HashMap<String, f32>,
) {
    let target = resolve_drum_voice_target(config_params);
    let pad_idx = target.pad_idx;
    let model_val = target.model_val;
    if target.is_tuned_perc {
        for idx in [8_usize, 9, 10] {
            out_params.insert(alloc::format!("pad{idx}_model"), model_val);
        }
    } else {
        out_params.insert(alloc::format!("pad{pad_idx}_model"), model_val);
    }
    if target.is_shaker_type {
        out_params.insert("pad2_model".to_string(), model_val);
        out_params.insert("pad3_model".to_string(), model_val);
        out_params.insert("pad2_choke".to_string(), 1.0);
        out_params.insert("pad3_choke".to_string(), 1.0);
    } else if is_wood_click_type(&target.lower_type)
        && !has_explicit_wood_click_pitch(config_params)
    {
        out_params.insert(
            alloc::format!("pad{pad_idx}_pitch"),
            RIM_DEFAULT_CLICK_HZ / WOOD_CLICK_PITCH_SCALE_HZ,
        );
    }

    // Apply non-dotted kit-wide parameters BEFORE dotted/per-pad overrides deterministically.
    let mut sorted_params: alloc::vec::Vec<_> = config_params.iter().collect();
    sorted_params.sort_by(|a, b| {
        let a_per_pad = a.0.contains('.') || parse_drum_pad_index_and_kind(a.0).is_some();
        let b_per_pad = b.0.contains('.') || parse_drum_pad_index_and_kind(b.0).is_some();
        (a_per_pad, a.0).cmp(&(b_per_pad, b.0))
    });
    for (key, val) in sorted_params {
        if key == PARAM_TYPE || key == "drum_type" || key == DRUM_PITCH_UNIT_HZ_KEY {
            continue; // Already handled above
        }
        let Some(num_val) = val.as_f64().map(|v| v as f32).or_else(|| {
            matches!(key.as_str(), PARAM_RR_MODE | PARAM_ROUND_ROBIN)
                .then(|| {
                    val.as_str()
                        .and_then(super::instrument_params::encode_round_robin_mode_id)
                })
                .flatten()
        }) else {
            continue;
        };
        apply_single_drum_param(
            &target,
            Some(config_params),
            key.as_str(),
            num_val,
            out_params,
        );
    }
}

const PAD_COUNT_MAX: usize = 16;
const PAD_GAIN_MAX: f32 = 4.0;
const PAD_PAN_MIN: f32 = -1.0;
const PAD_PAN_MAX: f32 = 1.0;
const PAD_PITCH_MAX: f32 = 1.5;
const PAD_NEUTRAL_DEFAULT: f32 = 0.5;
const PAD_CV_KINDS: [&str; 5] = ["gain", "pan", "pitch", "decay", "tone"];

#[must_use]
fn canonical_drum_pad_kind(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gain" | "vol" | "volume" | "level" | "amp" => Some("gain"),
        "pan" => Some("pan"),
        "pitch" | "tune" => Some("pitch"),
        "decay" | "dec" => Some("decay"),
        "tone" | "brightness" => Some("tone"),
        "noise" => Some("noise"),
        "comp" => Some("comp"),
        "snap" | "punch" | "snappy" => Some("snap"),
        "fine" => Some("fine"),
        "choke" => Some("choke"),
        "model" | "type" => Some("model"),
        "slice_start" => Some("slice_start"),
        "slice_len" => Some("slice_len"),
        _ => None,
    }
}

/// Parses `"snare.gain"`, `"pad1_gain"`, or `"pad_gain1"` into `(pad_idx, canonical_kind)`.
#[must_use]
pub fn parse_drum_pad_index_and_kind(param: &str) -> Option<(usize, &'static str)> {
    let trimmed = param.trim();
    if let Some((voice, sub)) = trimmed.split_once('.')
        && is_known_drum_voice(voice)
    {
        let kind = canonical_drum_pad_kind(sub)?;
        return Some((drum_type_to_pad_index(voice), kind));
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(cv_rest) = lower.strip_prefix("pad_") {
        for kind in PAD_CV_KINDS {
            if let Some(idx_str) = cv_rest.strip_prefix(kind)
                && !idx_str.is_empty()
                && let Ok(pad_idx) = idx_str.parse::<usize>()
                && pad_idx < PAD_COUNT_MAX
            {
                return Some((pad_idx, kind));
            }
        }
        return None;
    }
    let rest = lower.strip_prefix("pad")?;
    let underscore_idx = rest.find('_')?;
    let Ok(pad_idx) = rest[..underscore_idx].parse::<usize>() else {
        return None;
    };
    if pad_idx >= PAD_COUNT_MAX {
        return None;
    }
    let kind = canonical_drum_pad_kind(&rest[underscore_idx + 1..])?;
    Some((pad_idx, kind))
}

/// Translates `(voice_name, prop_name)` (e.g. `("snare", "gain")`) into canonical `"pad1_gain"`.
#[must_use]
pub fn resolve_drum_subpad_param(voice_name: &str, prop_name: &str) -> Option<String> {
    if !is_known_drum_voice(voice_name) {
        return None;
    }
    let kind = canonical_drum_pad_kind(prop_name)?;
    let pad_idx = drum_type_to_pad_index(voice_name);
    Some(alloc::format!("pad{pad_idx}_{kind}"))
}

/// Translates any sub-pad selector (`"snare.gain"`, `"pad1_vol"`, `"pad_gain1"`) to `"pad1_gain"`.
#[must_use]
pub fn resolve_drum_subpad_or_pad_param(param: &str) -> Option<String> {
    let (pad_idx, kind) = parse_drum_pad_index_and_kind(param)?;
    Some(alloc::format!("pad{pad_idx}_{kind}"))
}

/// Returns `true` when `param` addresses a specific `DrumMachine` pad parameter.
#[must_use]
pub fn is_drum_subpad_or_pad_param(param: &str) -> bool {
    parse_drum_pad_index_and_kind(param).is_some()
}

/// Returns `true` when `sub_param` is a valid per-pad parameter on `<voice>.<sub_param>`
/// (excluding kit-only/synth keys such as `voices`, `spread`, `master_tune`, `cutoff`, `res`,
/// and Appendix B removed spellings).
#[must_use]
pub fn is_valid_drum_subpad_param(sub_param: &str) -> bool {
    matches!(
        sub_param.trim().to_ascii_lowercase().as_str(),
        "gain"
            | "pan"
            | "pitch"
            | "tune"
            | "decay"
            | "snap"
            | "punch"
            | "snappy"
            | "tone"
            | "brightness"
            | "noise"
            | "comp"
            | "fine"
            | "choke"
            | "model"
            | "slice_start"
            | "slice_len"
    )
}

/// Returns `true` when `param` is a valid `<voice>.<sub_param>` per-pad selector on `DrumMachine`.
#[must_use]
pub fn is_valid_dotted_drum_voice_param(param: &str) -> bool {
    param
        .trim()
        .split_once('.')
        .is_some_and(|(voice, sub)| is_known_drum_voice(voice) && is_valid_drum_subpad_param(sub))
}

/// Maps `"snare.gain"`, `"pad1_gain"`, or `"pad_gain1"` to `DrumMachine`'s CV input port `"pad_gain1"`.
#[must_use]
pub fn drum_pad_cv_port_name(param: &str) -> Option<String> {
    let (pad_idx, kind) = parse_drum_pad_index_and_kind(param)?;
    PAD_CV_KINDS
        .contains(&kind)
        .then(|| alloc::format!("pad_{kind}{pad_idx}"))
}

/// Extracts the leaf parameter name for `DrumMachine` amplitude/unit classification.
#[must_use]
pub fn drum_param_leaf(param: &str) -> &str {
    if let Some((_, kind)) = parse_drum_pad_index_and_kind(param) {
        kind
    } else {
        param.rsplit('.').next().unwrap_or(param)
    }
}

/// Synthesizes a [`audio_engine::graph::ParameterDefinition`] for a `DrumMachine` per-pad CV port
/// without adding 80 extra UI knobs to `DrumMachineNode::extra_parameters_impl`.
#[must_use]
pub fn drum_pad_port_parameter_definition(
    target_module: &str,
    target_port: &str,
) -> Option<(String, audio_engine::graph::ParameterDefinition)> {
    use audio_engine::graph::ParameterDefinition;

    if super::resolve_canonical_module(target_module)
        != crate::types::constants::MODULE_DRUM_MACHINE
    {
        return None;
    }
    let (idx, kind) = parse_drum_pad_index_and_kind(target_port)?;
    let pad_key = alloc::format!("pad{idx}_{kind}");
    let def = match kind {
        "gain" => ParameterDefinition::new(target_port, "Pad Gain", 0.0, PAD_GAIN_MAX, 1.0),
        "pan" => ParameterDefinition::new(target_port, "Pad Pan", PAD_PAN_MIN, PAD_PAN_MAX, 0.0),
        "pitch" => {
            let d = DEFAULT_PADS
                .get(idx)
                .map_or(PAD_NEUTRAL_DEFAULT, |p| p.pitch);
            ParameterDefinition::new(target_port, "Pad Pitch", 0.0, PAD_PITCH_MAX, d)
        }
        "decay" => {
            let d = DEFAULT_PADS
                .get(idx)
                .map_or(PAD_NEUTRAL_DEFAULT, |p| p.decay);
            ParameterDefinition::new(target_port, "Pad Decay", 0.0, 1.0, d)
        }
        "tone" => ParameterDefinition::new(target_port, "Pad Tone", 0.0, 1.0, PAD_NEUTRAL_DEFAULT),
        _ => return None,
    };
    Some((pad_key, def))
}

/// Maps bridge-level parameter aliases (`Fm`: `"algorithm"` -> `"algo"`, `"depth"`/`"index"`/`"mod_index"` -> `"fm_depth"`;
/// `PolySynth`: `"cross_mod"` -> `"fm_amount"`).
#[must_use]
pub fn resolve_fm_param_alias(module_type: &str, param_name: &str) -> Option<&'static str> {
    let canonical = super::resolve_canonical_module(module_type);
    if canonical == crate::types::constants::MODULE_POLY_SYNTH {
        return match param_name.trim().to_ascii_lowercase().as_str() {
            "cross_mod" => Some("fm_amount"),
            _ => None,
        };
    }
    if canonical != crate::types::constants::MODULE_FM {
        return None;
    }
    match param_name.trim().to_ascii_lowercase().as_str() {
        "algorithm" => Some("algo"),
        "depth" | "index" | "mod_index" => Some("fm_depth"),
        _ => None,
    }
}
