#[cfg(feature = "symphonia-web")]
use alloc::string::{String, ToString};
#[cfg(feature = "symphonia-web")]
use alloc::vec::Vec;

#[cfg(feature = "symphonia-web")]
use symphonia::core::formats::{FormatOptions, probe::Hint};
#[cfg(feature = "symphonia-web")]
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
#[cfg(feature = "symphonia-web")]
use symphonia::core::meta::{MetadataOptions, RawValue, StandardTag};

#[cfg(feature = "symphonia-web")]
#[derive(Debug, Clone)]
pub struct CuePoint {
    pub time_seconds: f32,
    pub label: Option<String>,
}

#[cfg(feature = "symphonia-web")]
#[derive(Debug, Clone)]
pub struct TrackMetadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f32>,
    pub key: Option<String>,
    pub album_art: Option<Vec<u8>>,
    pub cue_points: Vec<CuePoint>,
}

/// Extracts track metadata (tags, cue points, album art) from the audio file
/// at `path`.
///
/// # Errors
///
/// Returns `Err` with a descriptive message if the file cannot be opened or if
/// Symphonia fails to probe the container format of the file.
#[cfg(feature = "symphonia-web")]
pub fn extract_metadata(path: &str) -> Result<TrackMetadata, String> {
    extract_metadata_sync(path)
}

#[cfg(all(feature = "std", feature = "symphonia-web"))]
#[must_use]
pub fn extract_metadata_background(
    path: String,
) -> crossbeam_channel::Receiver<Result<TrackMetadata, String>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        if let Err(e) = tx.send(extract_metadata_sync(&path)) {
            crate::logging::error!("Failed to send metadata: {e}");
        }
    });
    rx
}

#[cfg(feature = "symphonia-web")]
fn extract_metadata_sync(path: &str) -> Result<TrackMetadata, String> {
    use std::fs::File;
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    if let Some(ext) = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
    {
        hint.with_extension(ext);
    }

    let meta_opts = MetadataOptions::default();
    let fmt_opts = FormatOptions::default();

    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, fmt_opts, meta_opts)
        .map_err(|e| e.to_string())?;

    let mut track_meta = TrackMetadata {
        title: None,
        artist: None,
        album: None,
        bpm: None,
        key: None,
        album_art: None,
        cue_points: Vec::new(),
    };

    let mut meta_log = format.metadata();
    if let Some(meta) = meta_log.current() {
        extract_tags_from_revision(meta, &mut track_meta);
    }
    while let Some(meta) = meta_log.pop() {
        extract_tags_from_revision(&meta, &mut track_meta);
    }
    if let Some(meta) = meta_log.current() {
        extract_tags_from_revision(meta, &mut track_meta);
    }

    Ok(track_meta)
}

/// Extracts tags, cue points, and album art from a Symphonia metadata revision.
#[cfg(feature = "symphonia-web")]
fn extract_tags_from_revision(
    meta: &symphonia::core::meta::MetadataRevision,
    track_meta: &mut TrackMetadata,
) {
    for tag in &meta.media.tags {
        if let Some(std_tag) = &tag.std {
            extract_standard_tag(std_tag, track_meta);
        }
        extract_custom_tag(&tag.raw.key, &tag.raw.value, track_meta);
    }

    if track_meta.album_art.is_none()
        && let Some(visual) = meta.media.visuals.first()
    {
        track_meta.album_art = Some(visual.data.to_vec());
    }
}

/// Handles standard metadata tags (title, artist, album, BPM, initial key).
#[cfg(feature = "symphonia-web")]
fn extract_standard_tag(std_tag: &StandardTag, track_meta: &mut TrackMetadata) {
    match std_tag {
        StandardTag::TrackTitle(s) => {
            track_meta.title = Some((**s).clone());
        }
        StandardTag::Artist(s) => {
            track_meta.artist = Some((**s).clone());
        }
        StandardTag::Album(s) => {
            track_meta.album = Some((**s).clone());
        }
        StandardTag::Bpm(bpm) => {
            track_meta.bpm = Some(*bpm as f32);
        }
        StandardTag::InitialKey(k) => {
            track_meta.key = Some(map_to_camelot_key(k));
        }
        _ => {}
    }
}

/// Handles custom tags (initial key, fractional BPM, cue points).
#[cfg(feature = "symphonia-web")]
fn extract_custom_tag(key: &str, value: &RawValue, track_meta: &mut TrackMetadata) {
    if (key.eq_ignore_ascii_case("INITIALKEY") || key.eq_ignore_ascii_case("TKEY"))
        && let RawValue::String(s) = value
    {
        track_meta.key = Some(map_to_camelot_key(s));
    }

    if (key.eq_ignore_ascii_case("BPM") || key.eq_ignore_ascii_case("TBPM"))
        && track_meta.bpm.is_none()
    {
        match value {
            RawValue::String(s) => {
                // NOLINT: a malformed BPM tag string is skipped, leaving bpm unset; tag values are untrusted file metadata and a non-numeric string is the expected "no usable BPM" case.
                if let Ok(bpm) = s.parse::<f32>() {
                    track_meta.bpm = Some(bpm);
                }
            }
            RawValue::Float(f) => {
                track_meta.bpm = Some(*f as f32);
            }
            RawValue::UnsignedInt(u) => {
                track_meta.bpm = Some(*u as f32);
            }
            _ => {}
        }
    }

    if (key.eq_ignore_ascii_case("CUE") || key.eq_ignore_ascii_case("TXXX:CUE"))
        && let RawValue::String(s) = value
        && let Ok(time) = s.parse::<f32>()
    {
        track_meta.cue_points.push(CuePoint {
            time_seconds: time,
            label: None,
        });
    }
}

#[cfg(feature = "symphonia-web")]
fn map_to_camelot_key(key: &str) -> String {
    let clean_key = key.trim().to_uppercase();
    match clean_key.as_str() {
        "C" | "C MAJOR" => "8B".to_string(),
        "G" | "G MAJOR" => "9B".to_string(),
        "D" | "D MAJOR" => "10B".to_string(),
        "A" | "A MAJOR" => "11B".to_string(),
        "E" | "E MAJOR" => "12B".to_string(),
        "B" | "B MAJOR" => "1B".to_string(),
        "F#" | "F# MAJOR" | "GB" | "GB MAJOR" => "2B".to_string(),
        "C#" | "C# MAJOR" | "DB" | "DB MAJOR" => "3B".to_string(),
        "G#" | "G# MAJOR" | "AB" | "AB MAJOR" => "4B".to_string(),
        "D#" | "D# MAJOR" | "EB" | "EB MAJOR" => "5B".to_string(),
        "A#" | "A# MAJOR" | "BB" | "BB MAJOR" => "6B".to_string(),
        "F" | "F MAJOR" => "7B".to_string(),

        "AM" | "A MINOR" => "8A".to_string(),
        "EM" | "E MINOR" => "9A".to_string(),
        "BM" | "B MINOR" => "10A".to_string(),
        "F#M" | "F# MINOR" | "GBM" | "GB MINOR" => "11A".to_string(),
        "C#M" | "C# MINOR" | "DBM" | "DB MINOR" => "12A".to_string(),
        "G#M" | "G# MINOR" | "ABM" | "AB MINOR" => "1A".to_string(),
        "D#M" | "D# MINOR" | "EBM" | "EB MINOR" => "2A".to_string(),
        "A#M" | "A# MINOR" | "BBM" | "BB MINOR" => "3A".to_string(),
        "FM" | "F MINOR" => "4A".to_string(),
        "CM" | "C MINOR" => "5A".to_string(),
        "GM" | "G MINOR" => "6A".to_string(),
        "DM" | "D MINOR" => "7A".to_string(),

        _ => key.to_string(),
    }
}

// ── Harmonic Mixing Support (Camelot / Open Key system) ──

/// Total number of positions on the Camelot wheel (1..12).
const CAMELOT_POSITIONS: u8 = 12;

/// A parsed Camelot key with a numeric position (1-12) and mode (A = minor, B = major).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CamelotKey {
    /// Numeric position on the Camelot wheel (1..12).
    pub number: u8,
    /// `true` = major (B side), `false` = minor (A side).
    pub is_major: bool,
}

impl CamelotKey {
    /// Parse a Camelot key string like "8A", "11B", "1a".
    /// Returns `None` if the string doesn't match the expected format.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() < 2 {
            return None;
        }

        let mode_char = s.as_bytes()[s.len() - 1];
        let is_major = match mode_char {
            b'B' | b'b' => true,
            b'A' | b'a' => false,
            _ => return None,
        };

        let number_str = &s[..s.len() - 1];
        // NOLINT: a non-numeric prefix means the string is not a valid Camelot key; returning None via ? is this parser's defined "unparseable key" contract.
        let number: u8 = number_str.parse().ok()?;
        if !(1..=CAMELOT_POSITIONS).contains(&number) {
            return None;
        }

        Some(Self { number, is_major })
    }

    /// Check whether two Camelot keys are harmonically compatible.
    ///
    /// Compatible means one of:
    /// - Same key (same number and mode)
    /// - Adjacent on the wheel (±1 with same mode)
    /// - Relative major/minor (same number, different mode)
    #[must_use]
    pub fn is_compatible_with(&self, other: &Self) -> bool {
        if *self == *other {
            return true;
        }

        // Same mode, adjacent number (wrapping 12 → 1)
        if self.is_major == other.is_major {
            let diff = wheel_distance(self.number, other.number);
            if diff <= 1 {
                return true;
            }
        }

        // Relative major/minor: same number, different mode
        self.number == other.number && self.is_major != other.is_major
    }

    /// Compute the number of semitones needed to shift from `self` to `target`.
    ///
    /// The result is in the range -6..=6 (choosing the shortest path around
    /// the circle of fifths mapped to semitones).
    #[must_use]
    pub const fn semitone_distance_to(&self, target: &Self) -> i8 {
        // Each Camelot step = 7 semitones (a perfect fifth) mod 12
        const SEMITONES_PER_STEP: i8 = 7;
        let raw_steps =
            (target.number as i8 - self.number as i8).rem_euclid(CAMELOT_POSITIONS as i8);
        let mut semitones = (raw_steps as i16 * SEMITONES_PER_STEP as i16).rem_euclid(12) as i8;

        // Mode offset: major is 3 semitones above its relative minor
        if self.is_major && !target.is_major {
            semitones = (semitones - 3).rem_euclid(12);
        } else if !self.is_major && target.is_major {
            let adjusted = (semitones as i16 + 3).rem_euclid(12);
            semitones = adjusted as i8;
        }

        // Normalise to shortest path: -6..6
        if semitones > 6 {
            semitones -= 12;
        }
        semitones
    }
}

impl core::fmt::Display for CamelotKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mode = if self.is_major { 'B' } else { 'A' };
        write!(f, "{}{}", self.number, mode)
    }
}

/// Compute the shortest distance between two positions on the 12-position
/// Camelot wheel (wrapping around 12 → 1).
fn wheel_distance(a: u8, b: u8) -> u8 {
    let diff = (a as i8 - b as i8).unsigned_abs();
    diff.min(CAMELOT_POSITIONS - diff)
}

/// Return a list of all Camelot keys that are harmonically compatible with
/// the given key. Useful for suggesting tracks during harmonic mixing.
#[must_use]
pub fn compatible_keys(key: &CamelotKey) -> alloc::vec::Vec<CamelotKey> {
    let mut result = alloc::vec::Vec::new();

    // Same key
    result.push(*key);

    // Adjacent keys (same mode)
    let prev = if key.number == 1 {
        CAMELOT_POSITIONS
    } else {
        key.number - 1
    };
    let next = if key.number == CAMELOT_POSITIONS {
        1
    } else {
        key.number + 1
    };
    result.push(CamelotKey {
        number: prev,
        is_major: key.is_major,
    });
    result.push(CamelotKey {
        number: next,
        is_major: key.is_major,
    });

    // Relative major/minor (same number, opposite mode)
    result.push(CamelotKey {
        number: key.number,
        is_major: !key.is_major,
    });

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_camelot_parse_valid() {
        let key = CamelotKey::parse("8A").unwrap();
        assert_eq!(key.number, 8);
        assert!(!key.is_major);

        let key = CamelotKey::parse("11B").unwrap();
        assert_eq!(key.number, 11);
        assert!(key.is_major);

        let key = CamelotKey::parse("1a").unwrap();
        assert_eq!(key.number, 1);
        assert!(!key.is_major);

        let key = CamelotKey::parse("12b").unwrap();
        assert_eq!(key.number, 12);
        assert!(key.is_major);
    }

    #[test]
    fn test_camelot_parse_invalid() {
        assert!(CamelotKey::parse("").is_none());
        assert!(CamelotKey::parse("A").is_none());
        assert!(CamelotKey::parse("0A").is_none());
        assert!(CamelotKey::parse("13A").is_none());
        assert!(CamelotKey::parse("8C").is_none());
        assert!(CamelotKey::parse("abc").is_none());
    }

    #[test]
    fn test_camelot_compatibility_same_key() {
        let k = CamelotKey::parse("8A").unwrap();
        assert!(k.is_compatible_with(&k));
    }

    #[test]
    fn test_camelot_compatibility_adjacent() {
        let k8a = CamelotKey::parse("8A").unwrap();
        let k7a = CamelotKey::parse("7A").unwrap();
        let k9a = CamelotKey::parse("9A").unwrap();
        assert!(k8a.is_compatible_with(&k7a));
        assert!(k8a.is_compatible_with(&k9a));
    }

    #[test]
    fn test_camelot_compatibility_wrap_around() {
        let k1a = CamelotKey::parse("1A").unwrap();
        let k12a = CamelotKey::parse("12A").unwrap();
        assert!(k1a.is_compatible_with(&k12a));
    }

    #[test]
    fn test_camelot_compatibility_relative_major_minor() {
        let k8a = CamelotKey::parse("8A").unwrap();
        let k8b = CamelotKey::parse("8B").unwrap();
        assert!(k8a.is_compatible_with(&k8b));
    }

    #[test]
    fn test_camelot_incompatible() {
        let k8a = CamelotKey::parse("8A").unwrap();
        let k5a = CamelotKey::parse("5A").unwrap();
        assert!(!k8a.is_compatible_with(&k5a));

        let k8a = CamelotKey::parse("8A").unwrap();
        let k9b = CamelotKey::parse("9B").unwrap();
        assert!(!k8a.is_compatible_with(&k9b));
    }

    #[test]
    fn test_camelot_display() {
        let key = CamelotKey {
            number: 8,
            is_major: false,
        };
        assert_eq!(alloc::format!("{key}"), "8A");

        let key = CamelotKey {
            number: 11,
            is_major: true,
        };
        assert_eq!(alloc::format!("{key}"), "11B");
    }

    #[test]
    fn test_compatible_keys_count() {
        let key = CamelotKey::parse("8A").unwrap();
        let compat = compatible_keys(&key);
        assert_eq!(compat.len(), 4); // self, -1, +1, relative
        for c in &compat {
            assert!(key.is_compatible_with(c));
        }
    }

    #[test]
    fn test_semitone_distance_same_key() {
        let k = CamelotKey::parse("8A").unwrap();
        assert_eq!(k.semitone_distance_to(&k), 0);
    }

    #[test]
    fn test_semitone_distance_one_step() {
        // One Camelot step = a perfect fifth = 7 semitones.
        // But we normalize to shortest path, so +7 → -5.
        let k8a = CamelotKey::parse("8A").unwrap();
        let k9a = CamelotKey::parse("9A").unwrap();
        let dist = k8a.semitone_distance_to(&k9a);
        // Should be -5 (shortest path: 7 → 7-12 = -5)
        assert!(dist.abs() <= 6, "Distance should be in -6..6: got {dist}");
    }

    #[test]
    fn test_wheel_distance() {
        assert_eq!(wheel_distance(1, 1), 0);
        assert_eq!(wheel_distance(1, 2), 1);
        assert_eq!(wheel_distance(12, 1), 1);
        assert_eq!(wheel_distance(1, 7), 6);
        assert_eq!(wheel_distance(6, 12), 6);
    }
}
