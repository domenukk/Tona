//! Strongly-typed Abstract Syntax Tree (AST) definitions for `Tona`.
//!
//! Includes the authoritative [`SongBlock`] timeline specification (SPEC §13, §14, §15)
//! and re-exports core statement and expression types.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

use crate::types::SourceLocation;

/// 1-based bar and bar.beat timeline position (SPEC §13.1, §13.2).
///
/// Supported representations:
/// - `1` -> bar 1, downbeat
/// - `17` -> bar 17, downbeat
/// - `17.3` -> bar 17, beat 3
/// - `17 + 2.beats` -> bar 17 downbeat plus a 2-beat offset
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongTimePos {
    /// 1-based bar index (1, 2, ..., 17, 49).
    pub bar: u32,
    /// Optional 1-based beat index within the bar (e.g. 3 for `17.3`).
    pub beat: Option<u32>,
    /// Optional relative duration offset (e.g. `+ 2.beats` or `+ 1.bar`).
    pub offset: Option<SongTimeOffset>,
    /// Exact byte span `(start_offset, end_offset)` in the source document.
    pub span: Option<(usize, usize)>,
}

impl SongTimePos {
    /// Creates a bar-only position (e.g. bar 17).
    #[must_use]
    pub const fn bar(bar: u32) -> Self {
        Self {
            bar,
            beat: None,
            offset: None,
            span: None,
        }
    }

    /// Creates a bar.beat position (e.g. bar 17, beat 3).
    #[must_use]
    pub const fn bar_beat(bar: u32, beat: u32) -> Self {
        Self {
            bar,
            beat: Some(beat),
            offset: None,
            span: None,
        }
    }

    /// Attaches an offset (e.g. `+ 2.beats`).
    #[must_use]
    pub fn with_offset(mut self, offset: SongTimeOffset) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Attaches a source byte span.
    #[must_use]
    pub const fn with_span(mut self, start: usize, end: usize) -> Self {
        self.span = Some((start, end));
        self
    }

    /// Converts this 1-based timeline position to elapsed beats from timeline start (0-based).
    ///
    /// In 4/4 meter (`beats_per_bar = 4.0`):
    /// - Bar 1 -> 0.0 beats
    /// - Bar 17 -> 64.0 beats (16 completed bars * 4)
    /// - Bar 17.3 -> 66.0 beats (64.0 + 2 completed beats in bar 17)
    /// - Bar 17 + 2.beats -> 66.0 beats
    #[must_use]
    pub fn to_beats(&self, beats_per_bar: f64) -> f64 {
        let bpb = if beats_per_bar <= 0.0 {
            4.0
        } else {
            beats_per_bar
        };
        let bar_idx = self.bar.saturating_sub(1) as f64;
        let bar_beats = bar_idx * bpb;
        let beat_beats = match self.beat {
            Some(b) => b.saturating_sub(1) as f64,
            None => 0.0,
        };
        let offset_beats = match &self.offset {
            Some(off) => off.to_beats(bpb),
            None => 0.0,
        };
        bar_beats + beat_beats + offset_beats
    }

    /// Converts this position to a 1-based fractional bar index.
    ///
    /// E.g. bar 17 beat 3 in 4/4 is bar 17.5.
    #[must_use]
    pub fn to_bar_f64(&self, beats_per_bar: f64) -> f64 {
        let bpb = if beats_per_bar <= 0.0 {
            4.0
        } else {
            beats_per_bar
        };
        1.0 + (self.to_beats(bpb) / bpb)
    }
}

impl fmt::Display for SongTimePos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(beat) = self.beat {
            write!(f, "{}.{}", self.bar, beat)?;
        } else {
            write!(f, "{}", self.bar)?;
        }
        if let Some(ref off) = self.offset {
            write!(f, " + {off}")?;
        }
        Ok(())
    }
}

/// Relative duration offset appended to a position (e.g. `+ 2.beats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongTimeOffset {
    pub value: f64,
    pub unit: String,
    pub span: Option<(usize, usize)>,
}

impl SongTimeOffset {
    #[must_use]
    pub const fn new(value: f64, unit: String) -> Self {
        Self {
            value,
            unit,
            span: None,
        }
    }

    #[must_use]
    pub fn to_beats(&self, beats_per_bar: f64) -> f64 {
        match self.unit.as_str() {
            "bars" | "bar" => self.value * beats_per_bar,
            "ms" => self.value * 0.001, // fallback
            _ => self.value,
        }
    }
}

impl fmt::Display for SongTimeOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let raw_unit = self.unit.trim_start_matches('.');
        let unit = if (self.value - 1.0).abs() < 1e-6 {
            match raw_unit {
                "bars" => "bar",
                "beats" => "beat",
                other => other,
            }
        } else {
            raw_unit
        };
        write!(f, "{}{unit}", self.value)
    }
}

/// Strongly-typed duration with unit (e.g. `8bars`, `1beat`, `10ms`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongDuration {
    pub value: f64,
    pub unit: String,
    pub span: Option<(usize, usize)>,
}

impl SongDuration {
    #[must_use]
    pub const fn new(value: f64, unit: String) -> Self {
        Self {
            value,
            unit,
            span: None,
        }
    }

    #[must_use]
    pub fn to_beats(&self, beats_per_bar: f64) -> f64 {
        match self.unit.trim_start_matches('.') {
            "bars" | "bar" => self.value * beats_per_bar,
            _ => self.value,
        }
    }

    #[must_use]
    pub fn to_beats_with_bpm(&self, beats_per_bar: f64, bpm: f64) -> f64 {
        let safe_bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm
        } else {
            120.0
        };
        match self.unit.trim_start_matches('.') {
            "bars" | "bar" => self.value * beats_per_bar,
            "ms" => (self.value / 1_000.0) * (safe_bpm / 60.0),
            "s" | "sec" | "secs" => self.value * (safe_bpm / 60.0),
            _ => self.value,
        }
    }

    #[must_use]
    pub fn to_bars(&self, beats_per_bar: f64) -> f64 {
        let bpb = if beats_per_bar <= 0.0 {
            4.0
        } else {
            beats_per_bar
        };
        match self.unit.trim_start_matches('.') {
            "bars" | "bar" => self.value,
            _ => self.value / bpb,
        }
    }
}

impl fmt::Display for SongDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let raw_unit = self.unit.trim_start_matches('.');
        let unit = if (self.value - 1.0).abs() < 1e-6 {
            match raw_unit {
                "bars" => "bar",
                "beats" => "beat",
                other => other,
            }
        } else {
            raw_unit
        };
        write!(f, "{}{unit}", self.value)
    }
}

/// Clip content descriptor for track rows (`SPEC.md` §13.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SongClipContent {
    /// Section part reference (e.g. `#verse`, `#chorus`).
    SectionRef(String),
    /// Pattern identifier or shader function name (e.g. `riff`, `rings`).
    PatternOrFn(String),
    /// Audio sample or video file path (e.g. `"file.wav"`, `"vox_take3.wav"`).
    AudioFile(String),
    /// Video scene tag (e.g. `#neon_tunnel`, `#minimal_spline`).
    SceneTag(String),
    /// Rest placeholder glyph (`_`).
    Rest,
}

impl SongClipContent {
    #[must_use]
    pub fn display_str(&self) -> String {
        match self {
            Self::SectionRef(s) | Self::SceneTag(s) => {
                if s.starts_with('#') {
                    s.clone()
                } else {
                    format!("#{s}")
                }
            }
            Self::PatternOrFn(s) => s.clone(),
            Self::AudioFile(s) => format!("\"{s}\""),
            Self::Rest => String::from("_"),
        }
    }
}

/// Clip property setting (`SPEC.md` §13.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SongClipProp {
    /// Slip offset into the content (`from: 2.beats`).
    From(SongDuration),
    /// Clip length (`dur: 8.bars`).
    Dur(SongDuration),
    /// Internal loop length (`loop: 1.bar`).
    Loop(SongDuration),
    /// Clip gain in dB (`gain: -2.db`).
    GainDb(f64),
    /// Fade-in envelope (`fade_in: 10.ms [#curve]`).
    FadeIn {
        dur: SongDuration,
        curve: Option<String>,
    },
    /// Fade-out envelope (`fade_out: 1.beat [#curve]`).
    FadeOut {
        dur: SongDuration,
        curve: Option<String>,
    },
    /// Clip mute flag (`mute`).
    Mute,
    /// Custom clip label (`name: "Hook B"`).
    Name(String),
    /// Clip color tag (`color: #teal`).
    Color(String),
    /// Warp mode (`warp: #complex`).
    Warp(String),
    /// Source BPM hint (`bpm: 92`).
    Bpm(f64),
    /// Pitch shift (`pitch: +2.semitones`).
    Pitch(String),
    /// Play backwards flag (`reverse`).
    Reverse,
    /// Section morph duration (`morph: 2.bars`).
    Morph(SongDuration),
    /// Arbitrary named property key/value pair.
    Custom { key: String, val: String },
}

impl SongClipProp {
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::From(_) => "from",
            Self::Dur(_) => "dur",
            Self::Loop(_) => "loop",
            Self::GainDb(_) => "gain",
            Self::FadeIn { .. } => "fade_in",
            Self::FadeOut { .. } => "fade_out",
            Self::Mute => "mute",
            Self::Name(_) => "name",
            Self::Color(_) => "color",
            Self::Warp(_) => "warp",
            Self::Bpm(_) => "bpm",
            Self::Pitch(_) => "pitch",
            Self::Reverse => "reverse",
            Self::Morph(_) => "morph",
            Self::Custom { .. } => "custom",
        }
    }
}

/// Wrapped clip property with exact AST byte span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongClipPropEntry {
    pub prop: SongClipProp,
    pub span: Option<(usize, usize)>,
}

/// Section placement row on the song timeline (`SPEC.md` §13.1).
///
/// Syntax: `[pos] #section [xN] [dur: D] [morph: D]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongSectionRow {
    pub pos: Option<SongTimePos>,
    pub section_name: String,
    pub repeats: u32,
    pub dur: Option<SongDuration>,
    pub morph: Option<SongDuration>,
    pub props: Vec<SongClipPropEntry>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

impl SongSectionRow {
    #[must_use]
    pub fn from_offset(&self) -> Option<&SongDuration> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::From(d) => Some(d),
            _ => None,
        })
    }

    #[must_use]
    pub fn loop_dur(&self) -> Option<&SongDuration> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Loop(d) => Some(d),
            _ => None,
        })
    }

    #[must_use]
    pub fn gain_db(&self) -> Option<f64> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::GainDb(g) => Some(*g),
            _ => None,
        })
    }

    #[must_use]
    pub fn fade_in(&self) -> Option<(&SongDuration, Option<&str>)> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::FadeIn { dur, curve } => Some((dur, curve.as_deref())),
            _ => None,
        })
    }

    #[must_use]
    pub fn fade_out(&self) -> Option<(&SongDuration, Option<&str>)> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::FadeOut { dur, curve } => Some((dur, curve.as_deref())),
            _ => None,
        })
    }

    #[must_use]
    pub fn is_muted(&self) -> bool {
        self.props
            .iter()
            .any(|p| matches!(&p.prop, SongClipProp::Mute))
    }

    #[must_use]
    pub fn color(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Color(c) => Some(c.as_str()),
            _ => None,
        })
    }
}

/// Per-track clip placement row on the song timeline (`SPEC.md` §13.2).
///
/// Syntax: `<track> <pos> (<#section> | <pattern> | "file.wav" | #scene | shader_fn) [props...]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongTrackRow {
    pub track: String,
    pub pos: SongTimePos,
    pub content: SongClipContent,
    pub props: Vec<SongClipPropEntry>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

impl SongTrackRow {
    #[must_use]
    pub fn dur(&self) -> Option<&SongDuration> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Dur(d) => Some(d),
            _ => None,
        })
    }

    #[must_use]
    pub fn from_offset(&self) -> Option<&SongDuration> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::From(d) => Some(d),
            _ => None,
        })
    }

    #[must_use]
    pub fn loop_dur(&self) -> Option<&SongDuration> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Loop(d) => Some(d),
            _ => None,
        })
    }

    #[must_use]
    pub fn gain_db(&self) -> Option<f64> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::GainDb(g) => Some(*g),
            _ => None,
        })
    }

    #[must_use]
    pub fn fade_in(&self) -> Option<(&SongDuration, Option<&str>)> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::FadeIn { dur, curve } => Some((dur, curve.as_deref())),
            _ => None,
        })
    }

    #[must_use]
    pub fn fade_out(&self) -> Option<(&SongDuration, Option<&str>)> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::FadeOut { dur, curve } => Some((dur, curve.as_deref())),
            _ => None,
        })
    }

    #[must_use]
    pub fn is_muted(&self) -> bool {
        self.props
            .iter()
            .any(|p| matches!(&p.prop, SongClipProp::Mute))
    }

    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Name(n) => Some(n.as_str()),
            _ => None,
        })
    }

    #[must_use]
    pub fn color(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Color(c) => Some(c.as_str()),
            _ => None,
        })
    }

    #[must_use]
    pub fn warp(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Warp(w) => Some(w.as_str()),
            _ => None,
        })
    }

    #[must_use]
    pub fn bpm(&self) -> Option<f64> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Bpm(b) => Some(*b),
            _ => None,
        })
    }

    #[must_use]
    pub fn pitch(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match &p.prop {
            SongClipProp::Pitch(p) => Some(p.as_str()),
            _ => None,
        })
    }

    #[must_use]
    pub fn is_reversed(&self) -> bool {
        self.props
            .iter()
            .any(|p| matches!(&p.prop, SongClipProp::Reverse))
    }
}

/// Track silence / rest row (`SPEC.md` §13.2).
///
/// Syntax: `<track> <pos> _ [dur: D]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongRestRow {
    pub track: String,
    pub pos: SongTimePos,
    pub dur: Option<SongDuration>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

/// Timeline cue marker row (`SPEC.md` §13.4).
///
/// Syntax: `marker <pos> "Label"`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongMarkerRow {
    pub pos: SongTimePos,
    pub label: String,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

/// Transport loop region brace row (`SPEC.md` §13.4).
///
/// Syntax: `loop <start_pos>..<end_pos> [off]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongLoopRow {
    pub start: SongTimePos,
    pub end: SongTimePos,
    pub enabled: bool,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

/// Song-time breakpoint automation value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongAutomationValue {
    pub raw: String,
    pub num: Option<f64>,
    pub unit: Option<String>,
    pub fraction: Option<(u32, u32)>,
    pub span: Option<(usize, usize)>,
}

/// Breakpoint automation point `<pos>: <val> [#curve]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongAutomationPoint {
    pub pos: SongTimePos,
    pub value: SongAutomationValue,
    pub curve: Option<String>,
    pub span: Option<(usize, usize)>,
}

/// Song-time breakpoint automation lane row (`SPEC.md` §13.4).
///
/// Syntax: `<target.path> <pos>: <val> [#curve] ...`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongAutomationLaneRow {
    pub target: String,
    pub points: Vec<SongAutomationPoint>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

/// A single row within a `song { }` timeline block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SongRow {
    Section(SongSectionRow),
    Track(SongTrackRow),
    Rest(SongRestRow),
    Marker(SongMarkerRow),
    Loop(SongLoopRow),
    Automation(SongAutomationLaneRow),
}

impl SongRow {
    #[must_use]
    pub const fn span(&self) -> Option<(usize, usize)> {
        match self {
            Self::Section(r) => r.span,
            Self::Track(r) => r.span,
            Self::Rest(r) => r.span,
            Self::Marker(r) => r.span,
            Self::Loop(r) => r.span,
            Self::Automation(r) => r.span,
        }
    }

    #[must_use]
    pub fn loc(&self) -> SourceLocation {
        match self {
            Self::Section(r) => r.loc.clone(),
            Self::Track(r) => r.loc.clone(),
            Self::Rest(r) => r.loc.clone(),
            Self::Marker(r) => r.loc.clone(),
            Self::Loop(r) => r.loc.clone(),
            Self::Automation(r) => r.loc.clone(),
        }
    }
}

/// Authoritative `song { }` timeline arrangement block AST node (`SPEC.md` §13).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongBlock {
    pub rows: Vec<SongRow>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

impl SongBlock {
    #[must_use]
    pub const fn new(
        rows: Vec<SongRow>,
        loc: SourceLocation,
        span: Option<(usize, usize)>,
    ) -> Self {
        Self { rows, loc, span }
    }

    pub fn section_rows(&self) -> impl Iterator<Item = &SongSectionRow> {
        self.rows.iter().filter_map(|r| match r {
            SongRow::Section(s) => Some(s),
            _ => None,
        })
    }

    pub fn track_rows(&self) -> impl Iterator<Item = &SongTrackRow> {
        self.rows.iter().filter_map(|r| match r {
            SongRow::Track(t) => Some(t),
            _ => None,
        })
    }

    pub fn rest_rows(&self) -> impl Iterator<Item = &SongRestRow> {
        self.rows.iter().filter_map(|r| match r {
            SongRow::Rest(rt) => Some(rt),
            _ => None,
        })
    }

    pub fn marker_rows(&self) -> impl Iterator<Item = &SongMarkerRow> {
        self.rows.iter().filter_map(|r| match r {
            SongRow::Marker(m) => Some(m),
            _ => None,
        })
    }

    #[must_use]
    pub fn loop_row(&self) -> Option<&SongLoopRow> {
        self.rows.iter().find_map(|r| match r {
            SongRow::Loop(l) => Some(l),
            _ => None,
        })
    }

    pub fn automation_lane_rows(&self) -> impl Iterator<Item = &SongAutomationLaneRow> {
        self.rows.iter().filter_map(|r| match r {
            SongRow::Automation(a) => Some(a),
            _ => None,
        })
    }
}

/// A return bus send specification inside a `mix { }` row (`SPEC.md` §10).
///
/// Syntax: `<return_bus>: <send_gain>` (e.g. `space: -10.db`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixSend {
    /// Return bus identifier (e.g. "space", "reverb").
    pub bus: String,
    /// Send level in dB.
    pub gain_db: f64,
    /// Byte span in source.
    pub span: Option<(usize, usize)>,
}

/// Optional channel strip property inside a `mix { }` row (`SPEC.md` §10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MixProp {
    /// Stereo pan position (-1.0 to 1.0).
    Pan {
        value: f64,
        span: Option<(usize, usize)>,
    },
    /// Channel mute flag.
    Mute { span: Option<(usize, usize)> },
    /// UI channel color tag (e.g. "amber", "magenta").
    Color {
        tag: String,
        span: Option<(usize, usize)>,
    },
    /// Post-fader send to a return bus.
    Send(MixSend),
}

/// A single row within a `mix { }` mixer block (`SPEC.md` §10).
///
/// Syntax: `<track_or_bus_or_master> [<gain_db>] [pan: -1.0..1.0] [<return>: <gain> ...] [mute] [color: #tag]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixRow {
    /// Target channel identifier (track name, bus name, or `"master"`).
    pub target: String,
    /// Optional fader gain level in dB (e.g. `-1.5`).
    pub gain_db: Option<f64>,
    /// Source byte span for the gain value.
    pub gain_span: Option<(usize, usize)>,
    /// Channel strip properties (pan, sends, mute, color).
    pub props: Vec<MixProp>,
    /// Source location of the row target.
    pub loc: SourceLocation,
    /// Byte span of the full row.
    pub span: Option<(usize, usize)>,
}

impl MixRow {
    #[must_use]
    pub fn pan(&self) -> Option<f64> {
        self.props.iter().find_map(|p| match p {
            MixProp::Pan { value, .. } => Some(*value),
            _ => None,
        })
    }

    #[must_use]
    pub fn is_muted(&self) -> bool {
        self.props.iter().any(|p| matches!(p, MixProp::Mute { .. }))
    }

    #[must_use]
    pub fn color(&self) -> Option<&str> {
        self.props.iter().find_map(|p| match p {
            MixProp::Color { tag, .. } => Some(tag.as_str()),
            _ => None,
        })
    }

    pub fn sends(&self) -> impl Iterator<Item = &MixSend> {
        self.props.iter().filter_map(|p| match p {
            MixProp::Send(s) => Some(s),
            _ => None,
        })
    }

    #[must_use]
    pub fn is_master(&self) -> bool {
        self.target.eq_ignore_ascii_case("master")
    }
}

/// Authoritative `mix { }` mixer block AST node (`SPEC.md` §10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixBlock {
    pub rows: Vec<MixRow>,
    pub loc: SourceLocation,
    pub span: Option<(usize, usize)>,
}

impl MixBlock {
    #[must_use]
    pub const fn new(rows: Vec<MixRow>, loc: SourceLocation, span: Option<(usize, usize)>) -> Self {
        Self { rows, loc, span }
    }

    #[must_use]
    pub fn rows(&self) -> &[MixRow] {
        &self.rows
    }

    #[must_use]
    pub fn find_row(&self, target: &str) -> Option<&MixRow> {
        self.rows
            .iter()
            .find(|r| r.target.eq_ignore_ascii_case(target))
    }

    #[must_use]
    pub fn master_row(&self) -> Option<&MixRow> {
        self.rows.iter().find(|r| r.is_master())
    }
}

/// Target destination for a live section follow action (`SPEC.md` §16.1, Appendix A).
///
/// Follow actions specify what happens after a section finishes its repetitions:
/// - `Section(name)`: transition to another section tag (`#verse`, `#drop`, `#break`)
/// - `Next`: transition to next section in file declaration order
/// - `Stop`: stop playback after repetitions complete
/// - `Back`: transition back to song timeline arrangement playback
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FollowTarget {
    Section(String),
    Next,
    Stop,
    Back,
}

impl fmt::Display for FollowTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Section(s) => write!(f, "#{s}"),
            Self::Next => write!(f, "next"),
            Self::Stop => write!(f, "stop"),
            Self::Back => write!(f, "back"),
        }
    }
}

/// A single section follow row inside a `live { }` block (`SPEC.md` §16.1).
///
/// Syntax: `<#section> [xN] then (<#target> | next | stop | back)`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRow {
    /// Section name without `#` prefix (e.g. `"intro"`, `"build"`).
    pub section: String,
    /// Number of repetitions before follow action triggers (default 1).
    pub repeats: u32,
    /// Follow action target when repetitions finish.
    pub then: FollowTarget,
    /// Source location of the row.
    pub loc: SourceLocation,
    /// Byte span in source document.
    pub span: Option<(usize, usize)>,
}

impl LiveRow {
    #[must_use]
    pub const fn new(
        section: String,
        repeats: u32,
        then: FollowTarget,
        loc: SourceLocation,
        span: Option<(usize, usize)>,
    ) -> Self {
        Self {
            section,
            repeats,
            then,
            loc,
            span,
        }
    }
}

/// Authoritative `live { }` live performance block AST node (`SPEC.md` §16.1).
///
/// Supports `perform { }` as a deprecated alias.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveBlock {
    /// Launch quantization setting (e.g. `1.bar`, `4.bars`, `1.beat`, `0`).
    /// Defaults to `1.bar` if omitted.
    pub launch_quantization: Option<SongDuration>,
    /// Follow action rows for sections.
    pub rows: Vec<LiveRow>,
    /// Flag indicating whether the block was declared with the deprecated `perform { }` alias.
    pub is_legacy_perform: bool,
    /// Source location of the block.
    pub loc: SourceLocation,
    /// Byte span in source document.
    pub span: Option<(usize, usize)>,
}

impl LiveBlock {
    #[must_use]
    pub const fn new(
        launch_quantization: Option<SongDuration>,
        rows: Vec<LiveRow>,
        is_legacy_perform: bool,
        loc: SourceLocation,
        span: Option<(usize, usize)>,
    ) -> Self {
        Self {
            launch_quantization,
            rows,
            is_legacy_perform,
            loc,
            span,
        }
    }

    #[must_use]
    pub fn rows(&self) -> &[LiveRow] {
        &self.rows
    }

    #[must_use]
    pub fn find_row(&self, section: &str) -> Option<&LiveRow> {
        let clean = section.trim_start_matches('#');
        self.rows
            .iter()
            .find(|r| r.section.eq_ignore_ascii_case(clean))
    }

    /// Evaluates the launch quantization in beats for a given meter (`beats_per_bar`).
    /// Defaults to `1.bar` (`beats_per_bar` beats) if omitted.
    #[must_use]
    pub fn launch_quantization_beats(&self, beats_per_bar: f64) -> f64 {
        let bpb = if beats_per_bar <= 0.0 {
            4.0
        } else {
            beats_per_bar
        };
        match &self.launch_quantization {
            None => bpb,
            Some(d) => {
                if d.value == 0.0 {
                    0.0
                } else if d.unit.eq_ignore_ascii_case("bar") || d.unit.eq_ignore_ascii_case("bars")
                {
                    d.value * bpb
                } else if d.unit.eq_ignore_ascii_case("beat")
                    || d.unit.eq_ignore_ascii_case("beats")
                {
                    d.value
                } else {
                    d.to_beats(bpb)
                }
            }
        }
    }
}

/// A target parameter mapped by a performance macro (`SPEC.md` §11, `ML.14`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroTarget {
    /// Dot-separated target parameter path (e.g. `"lead.lpf.cutoff"` or `"space.reverb.mix"`).
    pub path: String,
    /// Minimum parameter value expression when macro knob is 0.0.
    pub min: Expression,
    /// Maximum parameter value expression when macro knob is 1.0.
    pub max: Expression,
}

/// Authoritative performance macro knob definition (`SPEC.md` §11, `ML.14`).
///
/// Maps a normalized control value `V in [0.0, 1.0]` across one or more target parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroDef {
    /// Name of the macro knob (e.g. `"energy"`).
    pub name: String,
    /// Initial knob value expression (e.g. `0.5`).
    pub initial_value: Expression,
    /// List of target parameters and their output ranges.
    pub targets: Vec<MacroTarget>,
    /// Source location of the `macro` keyword.
    pub loc: SourceLocation,
    /// Optional byte span `(start_offset, end_offset)` in the source document.
    pub span: Option<(usize, usize)>,
}

impl MacroDef {
    /// Creates a new `MacroDef`.
    #[must_use]
    pub const fn new(
        name: String,
        initial_value: Expression,
        targets: Vec<MacroTarget>,
        loc: SourceLocation,
        span: Option<(usize, usize)>,
    ) -> Self {
        Self {
            name,
            initial_value,
            targets,
            loc,
            span,
        }
    }
}

// Re-export common AST types for backwards compatibility
pub use crate::types::ast::*;
