//! Filter frequency response (Bode plot) and ADSR envelope AST lenses & surgical mutators.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{
    ByteSpan, TrackDeclSite, format_dimensionless, format_frequency_hz, format_time_ms,
    locate_track_declaration, rebuild_call_arguments, resolve_freq_hz, resolve_time_ms,
    tokenize_for_curve_lens,
};
use crate::{
    lens::{SurgicalEditResult, apply_surgical_replacement},
    lexer::Lexer,
};

/// Direct-AST projection of a track's filter frequency response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackFilterLens {
    /// Owning track identifier.
    pub track_id: String,
    /// Canonical filter method (`"lpf"`, `"hpf"`, `"bpf"`, `"notch"`, `"ladder"`, `"filter"`).
    pub filter_type: String,
    /// Filter cutoff frequency in Hz.
    pub cutoff_hz: f64,
    /// Filter resonance / Q factor (`0.0..1.0` or Q value).
    pub resonance: f64,
    /// Byte span of the cutoff argument if explicitly present.
    pub cutoff_span: Option<ByteSpan>,
    /// Byte span of the resonance argument if explicitly present.
    pub resonance_span: Option<ByteSpan>,
    /// Byte span of the filter method call if present.
    pub call_span: Option<ByteSpan>,
    /// Whether an explicit filter call exists on the track.
    pub exists: bool,
}

/// Direct-AST projection of a track's ADSR envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackAdsrLens {
    /// Owning track identifier.
    pub track_id: String,
    /// Attack duration in milliseconds.
    pub attack_ms: f64,
    /// Decay duration in milliseconds.
    pub decay_ms: f64,
    /// Sustain level (`0.0` to `1.0`).
    pub sustain: f64,
    /// Release duration in milliseconds.
    pub release_ms: f64,
    /// Byte span of the attack argument if explicitly present.
    pub attack_span: Option<ByteSpan>,
    /// Byte span of the decay argument if explicitly present.
    pub decay_span: Option<ByteSpan>,
    /// Byte span of the sustain argument if explicitly present.
    pub sustain_span: Option<ByteSpan>,
    /// Byte span of the release argument if explicitly present.
    pub release_span: Option<ByteSpan>,
    /// Byte span of the enclosing synth constructor or `.adsr(...)` call.
    pub call_span: Option<ByteSpan>,
    /// Whether explicit ADSR parameters exist on the track.
    pub exists: bool,
}

/// Extracts [`TrackFilterLens`] from `.tona` source for `track_id`.
#[must_use]
pub fn extract_track_filter_lens(source: &str, track_id: &str) -> Option<TrackFilterLens> {
    let tokens = tokenize_for_curve_lens(source)?;
    let decl = locate_track_declaration(source, &tokens, track_id)?;
    Some(build_track_filter_lens_from_decl(&decl, track_id))
}

pub(super) fn build_track_filter_lens_from_decl(
    decl: &TrackDeclSite,
    track_id: &str,
) -> TrackFilterLens {
    let filter_call = decl.chained_calls.iter().find(|c| {
        matches!(
            c.name.to_ascii_lowercase().as_str(),
            "lpf" | "hpf" | "bpf" | "notch" | "ladder" | "filter" | "zdf" | "svf"
        )
    });

    let mut filter_type = String::from("lpf");
    let mut cutoff_hz = 1200.0f64;
    let mut resonance = 0.5f64;
    let mut cutoff_span = None;
    let mut resonance_span = None;

    if let Some(call) = filter_call {
        filter_type = call.name.to_ascii_lowercase();
        for (idx, arg) in call.args.iter().enumerate() {
            let name = arg.name.as_deref().unwrap_or("");
            if name.eq_ignore_ascii_case("cutoff") || (name.is_empty() && idx == 0) {
                if let Some(f) = resolve_freq_hz(arg) {
                    cutoff_hz = f;
                    cutoff_span = Some(arg.value_span.clone());
                }
            } else if (name.eq_ignore_ascii_case("resonance")
                || name.eq_ignore_ascii_case("res")
                || (name.is_empty() && idx == 1))
                && let Some(r) = arg.num_value
            {
                resonance = r;
                resonance_span = Some(arg.value_span.clone());
            }
        }
    } else if let Some(ref ctor) = decl.constructor_call {
        for arg in &ctor.args {
            let name = arg.name.as_deref().unwrap_or("");
            if name.eq_ignore_ascii_case("cutoff") {
                if let Some(f) = resolve_freq_hz(arg) {
                    cutoff_hz = f;
                    cutoff_span = Some(arg.value_span.clone());
                }
            } else if (name.eq_ignore_ascii_case("resonance") || name.eq_ignore_ascii_case("res"))
                && let Some(r) = arg.num_value
            {
                resonance = r;
                resonance_span = Some(arg.value_span.clone());
            }
        }
    }

    TrackFilterLens {
        track_id: track_id.to_string(),
        filter_type,
        cutoff_hz,
        resonance,
        cutoff_span,
        resonance_span,
        call_span: filter_call.map(|c| c.call_span.clone()),
        exists: filter_call.is_some(),
    }
}

/// Extracts [`TrackAdsrLens`] from `.tona` source for `track_id`.
#[must_use]
pub fn extract_track_adsr_lens(source: &str, track_id: &str) -> Option<TrackAdsrLens> {
    let tokens = tokenize_for_curve_lens(source)?;
    let decl = locate_track_declaration(source, &tokens, track_id)?;
    Some(build_track_adsr_lens_from_decl(&decl, track_id))
}

pub(super) fn build_track_adsr_lens_from_decl(
    decl: &TrackDeclSite,
    track_id: &str,
) -> TrackAdsrLens {
    let adsr_call = decl
        .chained_calls
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("adsr"))
        .or(decl.constructor_call.as_ref());

    let mut attack_ms = 10.0f64;
    let mut decay_ms = 200.0f64;
    let mut sustain = 0.7f64;
    let mut release_ms = 300.0f64;
    let mut attack_span = None;
    let mut decay_span = None;
    let mut sustain_span = None;
    let mut release_span = None;

    if let Some(call) = adsr_call {
        for arg in &call.args {
            let name = arg.name.as_deref().unwrap_or("");
            if name.eq_ignore_ascii_case("attack") || name.eq_ignore_ascii_case("att") {
                if let Some(ms) = resolve_time_ms(arg) {
                    attack_ms = ms;
                    attack_span = Some(arg.value_span.clone());
                }
            } else if name.eq_ignore_ascii_case("decay") || name.eq_ignore_ascii_case("dec") {
                if let Some(ms) = resolve_time_ms(arg) {
                    decay_ms = ms;
                    decay_span = Some(arg.value_span.clone());
                }
            } else if name.eq_ignore_ascii_case("sustain") || name.eq_ignore_ascii_case("sus") {
                if let Some(s) = arg.num_value {
                    sustain = s;
                    sustain_span = Some(arg.value_span.clone());
                }
            } else if (name.eq_ignore_ascii_case("release") || name.eq_ignore_ascii_case("rel"))
                && let Some(ms) = resolve_time_ms(arg)
            {
                release_ms = ms;
                release_span = Some(arg.value_span.clone());
            }
        }
    }

    TrackAdsrLens {
        track_id: track_id.to_string(),
        attack_ms,
        decay_ms,
        sustain,
        release_ms,
        attack_span,
        decay_span,
        sustain_span,
        release_span,
        call_span: adsr_call.map(|c| c.call_span.clone()),
        exists: adsr_call.is_some(),
    }
}

/// Surgically updates the filter response parameters (`cutoff`, `resonance`) on `track_id` in place.
///
/// Mutates arguments on `.lpf(...)` (or other filter method), or inserts `.lpf(...)` if not present.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn update_track_filter(
    source: &str,
    track_id: &str,
    cutoff_hz: Option<f64>,
    resonance: Option<f64>,
) -> Result<SurgicalEditResult, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let decl = locate_track_declaration(source, &tokens, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not declared in script"))?;

    let mut updates = Vec::new();
    if let Some(c) = cutoff_hz {
        updates.push(("cutoff", format_frequency_hz(c)));
    }
    if let Some(r) = resonance {
        updates.push(("res", format_dimensionless(r)));
    }

    if let Some(filter_call) = decl.chained_calls.iter().find(|c| {
        matches!(
            c.name.to_ascii_lowercase().as_str(),
            "lpf" | "hpf" | "bpf" | "notch" | "ladder" | "filter" | "zdf" | "svf"
        )
    }) {
        let (start, end, replacement) = rebuild_call_arguments(filter_call, &updates);
        apply_surgical_replacement(source, start, end, replacement)
    } else {
        let mut call_str = String::from(".lpf(");
        let mut first = true;
        for (k, val) in updates {
            if !first {
                call_str.push_str(", ");
            }
            call_str.push_str(k);
            call_str.push_str(": ");
            call_str.push_str(&val);
            first = false;
        }
        call_str.push(')');

        let insert_pos = decl.decl_end_offset;
        apply_surgical_replacement(source, insert_pos, insert_pos, call_str)
    }
}

/// Surgically updates ADSR envelope parameters on `track_id` in place.
///
/// Mutates arguments on the synth constructor or `.adsr(...)` method call.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn update_track_adsr(
    source: &str,
    track_id: &str,
    attack_ms: Option<f64>,
    decay_ms: Option<f64>,
    sustain: Option<f64>,
    release_ms: Option<f64>,
) -> Result<SurgicalEditResult, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let decl = locate_track_declaration(source, &tokens, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not declared in script"))?;

    let mut updates = Vec::new();
    if let Some(a) = attack_ms {
        updates.push(("attack", format_time_ms(a)));
    }
    if let Some(d) = decay_ms {
        updates.push(("decay", format_time_ms(d)));
    }
    if let Some(s) = sustain {
        updates.push(("sustain", format_dimensionless(s)));
    }
    if let Some(r) = release_ms {
        updates.push(("release", format_time_ms(r)));
    }

    if let Some(adsr_call) = decl
        .chained_calls
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("adsr"))
    {
        let (start, end, replacement) = rebuild_call_arguments(adsr_call, &updates);
        apply_surgical_replacement(source, start, end, replacement)
    } else if let Some(ref ctor) = decl.constructor_call {
        let (start, end, replacement) = rebuild_call_arguments(ctor, &updates);
        apply_surgical_replacement(source, start, end, replacement)
    } else {
        Err(format!(
            "Track '{track_id}' has no constructor or adsr call to update"
        ))
    }
}
