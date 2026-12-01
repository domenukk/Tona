//! Universal State-Addressing Deep Link Parser & Formatter (`tona://s/<hash>?...`, `Track AO.3` / `Track AT.3`).

use alloc::{format, string::String, vec::Vec};

/// Launch mode encoded in a [`TonaDeepLink`] (`Track AO.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepLinkMode {
    View,
    Fork,
    Embed,
}

/// Universal state-addressing deep link (`tona://s/<hash>?...`, `Track AO.3` / `Track AT.3`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TonaDeepLink {
    pub session_hash: String,
    pub rev: Option<String>,
    pub track: Option<String>,
    pub bar: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_seconds: Option<f64>,
    pub pin: Option<String>,
    pub mode: DeepLinkMode,
}

/// Parses a compact duration string (`"1m12s"`, `"72s"`, `"1:12"`, `"45.5s"`, `"45.5"`) into seconds.
fn parse_non_negative_f64(segment: &str) -> Option<f64> {
    match segment.trim().parse::<f64>() {
        Ok(val) if val.is_finite() && val >= 0.0 => Some(val),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(segment, error = %err, "Invalid duration segment in deep link");
            None
        }
    }
}

#[must_use]
pub fn parse_duration_seconds(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.contains(':') {
        let mut total = 0.0_f64;
        for part in trimmed.split(':') {
            let val = parse_non_negative_f64(part)?;
            total = total * 60.0 + val;
        }
        return Some(total);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains('m') || lower.contains('s') {
        let mut total = 0.0_f64;
        let mut consumed_any = false;
        let rest = if let Some((min_str, after_m)) = lower.split_once('m') {
            let mins = parse_non_negative_f64(min_str)?;
            total += mins * 60.0;
            consumed_any = true;
            after_m.trim()
        } else {
            lower.as_str()
        };

        if !rest.is_empty() {
            let sec_str = rest.strip_suffix('s').unwrap_or(rest).trim();
            if !sec_str.is_empty() {
                let secs = parse_non_negative_f64(sec_str)?;
                total += secs;
                consumed_any = true;
            }
        }

        return if consumed_any { Some(total) } else { None };
    }

    parse_non_negative_f64(trimmed)
}

/// Formats a duration in seconds into a compact human-readable token (`"1m12s"`, `"45s"`, `"45.5s"`).
#[must_use]
pub fn format_duration_compact(seconds: f64) -> String {
    let clamped = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let total_mins = (clamped / 60.0).floor() as u64;
    let rem_secs = clamped - (total_mins as f64) * 60.0;
    let rounded_rem = (rem_secs * 100.0).round() / 100.0;
    if total_mins > 0 {
        if rounded_rem.abs() < 1e-6 {
            format!("{total_mins}m")
        } else if (rounded_rem - rounded_rem.round()).abs() < 1e-6 {
            format!("{total_mins}m{}s", rounded_rem.round() as u64)
        } else {
            format!("{total_mins}m{rounded_rem}s")
        }
    } else if (rounded_rem - rounded_rem.round()).abs() < 1e-6 {
        format!("{}s", rounded_rem.round() as u64)
    } else {
        format!("{rounded_rem}s")
    }
}

impl TonaDeepLink {
    /// Parses a `tona://s/<hash>?...`, `https://.../studio?s=<hash>...`, or `#s=<hash>&t=1m12s...` deep link URI.
    ///
    /// # Errors
    ///
    /// Returns an error string if numeric parameters are malformed or if no session hash or navigation target is present.
    pub fn parse(uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let split_pos = trimmed.find(['?', '#']);
        let (path_part, raw_params) = if let Some(idx) = split_pos {
            (&trimmed[..idx], &trimmed[idx + 1..])
        } else if !trimmed.contains("://") && !trimmed.starts_with('/') && trimmed.contains('=') {
            ("", trimmed)
        } else {
            (trimmed, "")
        };

        let mut session_hash = path_part
            .strip_prefix("tona://s/")
            .or_else(|| path_part.rsplit_once("/s/").map(|(_, s)| s))
            .map_or_else(String::new, |s| String::from(s.trim_matches('/')));

        let normalized_params = raw_params.replace(['?', '#'], "&");
        let (mut rev, mut track, mut bar, mut beat, mut time_seconds, mut pin) =
            (None, None, None, None, None, None);
        let mut mode = DeepLinkMode::View;

        for pair in normalized_params.split('&').filter(|s| !s.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k {
                "s" | "session" if session_hash.is_empty() => session_hash = String::from(v),
                "rev" => rev = Some(String::from(v)),
                "track" => track = Some(String::from(v)),
                "bar" => bar = Some(v.parse::<f64>().map_err(|e| format!("Bad bar: {e}"))?),
                "beat" | "beats" => {
                    beat = Some(v.parse::<f64>().map_err(|e| format!("Bad beat: {e}"))?);
                }
                "t" | "time" | "at" => {
                    let parsed = parse_duration_seconds(v)
                        .ok_or_else(|| format!("Bad time duration: '{v}'"))?;
                    time_seconds = Some(parsed);
                }
                "min" | "minute" | "minutes" => {
                    let mins = v.parse::<f64>().map_err(|e| format!("Bad minutes: {e}"))?;
                    let base = time_seconds.unwrap_or(0.0);
                    time_seconds = Some(base + mins.max(0.0) * 60.0);
                }
                "sec" | "seconds" => {
                    let secs = v.parse::<f64>().map_err(|e| format!("Bad seconds: {e}"))?;
                    let base = time_seconds.unwrap_or(0.0);
                    time_seconds = Some(base + secs.max(0.0));
                }
                "pin" => pin = Some(String::from(v)),
                "mode" if v.eq_ignore_ascii_case("fork") => mode = DeepLinkMode::Fork,
                "mode" if v.eq_ignore_ascii_case("embed") => mode = DeepLinkMode::Embed,
                "fork" if v == "1" || v.eq_ignore_ascii_case("true") => mode = DeepLinkMode::Fork,
                "embed" if v == "1" || v.eq_ignore_ascii_case("true") => mode = DeepLinkMode::Embed,
                _ => {}
            }
        }

        let has_nav_target = rev.is_some()
            || track.is_some()
            || bar.is_some()
            || beat.is_some()
            || time_seconds.is_some()
            || pin.is_some()
            || mode != DeepLinkMode::View;
        if session_hash.is_empty() && has_nav_target {
            session_hash = String::from("local");
        }
        if session_hash.is_empty() {
            return Err(format!("Missing session_hash in deep link URI: '{uri}'"));
        }

        Ok(Self {
            session_hash,
            rev,
            track,
            bar,
            beat,
            time_seconds,
            pin,
            mode,
        })
    }

    /// Resolves the target transport beat position from `beat`, `bar` (4 beats/bar, 1-indexed),
    /// or `time_seconds` at `bpm`.
    #[must_use]
    pub fn resolve_target_beat(&self, bpm: f64) -> Option<f64> {
        if let Some(bt) = self.beat {
            return Some(bt.max(0.0));
        }
        if let Some(bar_val) = self.bar {
            return Some(((bar_val - 1.0) * 4.0).max(0.0));
        }
        if let Some(secs) = self.time_seconds {
            let safe_bpm = if bpm.is_finite() && bpm > 0.0 {
                bpm
            } else {
                120.0
            };
            return Some((secs.max(0.0) * safe_bpm) / 60.0);
        }
        None
    }

    /// Formats this [`TonaDeepLink`] into its canonical `tona://s/<hash>?...` URI.
    #[must_use]
    pub fn to_uri(&self) -> String {
        let mut params = Vec::new();
        for (k, val) in [
            ("rev", self.rev.as_deref()),
            ("track", self.track.as_deref()),
            ("pin", self.pin.as_deref()),
        ] {
            if let Some(v) = val {
                params.push(format!("{k}={v}"));
            }
        }
        if let Some(b) = self.bar {
            params.push(format!("bar={b}"));
        }
        if let Some(bt) = self.beat {
            params.push(format!("beat={bt}"));
        }
        if let Some(secs) = self.time_seconds {
            params.push(format!("t={}", format_duration_compact(secs)));
        }
        let m = match self.mode {
            DeepLinkMode::View => "view",
            DeepLinkMode::Fork => "fork",
            DeepLinkMode::Embed => "embed",
        };
        params.push(format!("mode={m}"));
        format!("tona://s/{}?{}", self.session_hash, params.join("&"))
    }
}
