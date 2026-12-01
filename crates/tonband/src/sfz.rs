use alloc::{string::String, vec::Vec};

#[cfg(feature = "super-nodes")]
use crate::modules::sampler::{SampleZone, SampleZoneArticulation};

/// SFZ `pan` (`-100..=+100`) and `ampeg_sustain` (`0..=100`) percentage denominator.
const SFZ_PERCENT_SCALE: f32 = 100.0;
const SFZ_MIN_PAN_NORM: f32 = -1.0;
const SFZ_MAX_PAN_NORM: f32 = 1.0;
const SFZ_MIN_SUSTAIN_NORM: f32 = 0.0;
const SFZ_MAX_SUSTAIN_NORM: f32 = 1.0;
/// Default round-robin sequence length (`1` = single variation, no round-robin cycling).
#[cfg(feature = "super-nodes")]
const SFZ_DEFAULT_SEQ_LENGTH: u8 = 1;
/// Minimum 1-indexed SFZ `seq_position` value (converted to 0-indexed `SampleZoneArticulation`).
#[cfg(feature = "super-nodes")]
const SFZ_MIN_SEQ_POSITION: u8 = 1;
/// Maximum nested `#include` depth to prevent infinite recursion on cyclic SFZ includes.
const MAX_SFZ_INCLUDE_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParserContext {
    None,
    Global,
    Group,
    Region,
    Control,
}

struct SfzParserState<'a> {
    regions: Vec<SfzRegion>,
    current_global: SfzRegion,
    current_group: SfzRegion,
    has_active_group: bool,
    current_region: SfzRegion,
    in_region: bool,
    context: ParserContext,
    default_path_str: String,
    include_depth: usize,
    resolver: &'a mut dyn FnMut(&str) -> Option<String>,
}

impl SfzParserState<'_> {
    /// Flushes a pending region to the output list.
    fn flush_pending_region(&mut self) {
        if self.in_region {
            self.regions.push(self.current_region.clone());
            self.in_region = false;
        }
    }

    fn process_line(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            return;
        }

        if line.starts_with("#include") {
            if self.include_depth >= MAX_SFZ_INCLUDE_DEPTH {
                return;
            }
            let rest = line.strip_prefix("#include").unwrap_or("").trim();
            let path = rest.trim_matches('"').trim_matches('\'');
            if let Some(included_text) = (self.resolver)(path) {
                self.include_depth += 1;
                for included_line in included_text.lines() {
                    self.process_line(included_line);
                }
                self.include_depth -= 1;
            }
            return;
        }

        if let Some(rest) = self.try_process_header(line) {
            if !rest.is_empty() {
                self.apply_to_current_context(rest);
            }
        } else {
            self.apply_to_current_context(line);
        }
    }

    /// Processes a header tag (e.g. `<control>`, `<global>`, `<group>`, `<region>`).
    /// Returns `Some(rest_of_line)` if a header was found, None otherwise.
    fn try_process_header<'a>(&mut self, line: &'a str) -> Option<&'a str> {
        if let Some(rest) = line.strip_prefix("<control>") {
            self.flush_pending_region();
            self.context = ParserContext::Control;
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix("<global>") {
            self.flush_pending_region();
            self.context = ParserContext::Global;
            self.current_global = SfzRegion::default();
            self.has_active_group = false;
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix("<group>") {
            self.flush_pending_region();
            self.context = ParserContext::Group;
            self.current_group = self.current_global.clone();
            self.has_active_group = true;
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix("<region>") {
            self.flush_pending_region();
            self.context = ParserContext::Region;
            self.current_region = if self.has_active_group {
                self.current_group.clone()
            } else {
                self.current_global.clone()
            };
            self.in_region = true;
            Some(rest.trim())
        } else {
            None
        }
    }

    /// Applies key-value parsing to the region/group/global matching the current context.
    fn apply_to_current_context(&mut self, text: &str) {
        match self.context {
            ParserContext::Control => {
                SfzParser::parse_control_values(text, &mut self.default_path_str);
            }
            ParserContext::Global => {
                SfzParser::parse_key_values(text, &mut self.current_global, &self.default_path_str);
            }
            ParserContext::Group => {
                SfzParser::parse_key_values(text, &mut self.current_group, &self.default_path_str);
            }
            ParserContext::Region if self.in_region => {
                SfzParser::parse_key_values(text, &mut self.current_region, &self.default_path_str);
            }
            // Pre-header lines and inactive `Region` contexts are ignored.
            ParserContext::None | ParserContext::Region => {}
        }
    }
}

#[inline]
const fn is_sfz_opcode_start(slice: &str) -> bool {
    let bytes = slice.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    let mut i = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'=' {
            return true;
        }
        if !(b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
        i += 1;
    }
    false
}

/// Parses an SFZ opcode line into `(key, value)` pairs. Handles single/double-quoted
/// values, inline `//` comments, and unquoted spaces inside `sample=` / `default_path=`
/// filenames extending up to end-of-line, comment, or the next `<opcode>=` token.
fn parse_sfz_opcodes(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut i = 0usize;
    let len = text.len();

    while i < len {
        // Skip leading whitespace between opcodes.
        while let Some(c) = text[i..].chars().next() {
            if c.is_whitespace() {
                i += c.len_utf8();
            } else {
                break;
            }
        }
        if i >= len || text[i..].starts_with("//") {
            break;
        }

        // Read `key=` token.
        let key_start = i;
        let mut eq_pos = None;
        while i < len {
            let Some(c) = text[i..].chars().next() else {
                break;
            };
            if c == '=' {
                eq_pos = Some(i);
                i += 1;
                break;
            }
            if c.is_whitespace() {
                break;
            }
            i += c.len_utf8();
        }
        let Some(eq_idx) = eq_pos else {
            continue;
        };
        let key = &text[key_start..eq_idx];
        if i >= len {
            pairs.push((String::from(key), String::new()));
            break;
        }

        let next_ch = text[i..].chars().next();
        let value = if matches!(next_ch, Some('"' | '\'')) {
            let quote = next_ch.unwrap_or('"');
            i += quote.len_utf8();
            let val_start = i;
            let mut val_end = len;
            while i < len {
                let Some(c) = text[i..].chars().next() else {
                    break;
                };
                if c == quote {
                    val_end = i;
                    i += c.len_utf8();
                    break;
                }
                i += c.len_utf8();
            }
            String::from(&text[val_start..val_end])
        } else if key == "sample" || key == "default_path" {
            // Unquoted SFZ path opcodes may contain spaces until EOL, `//` comment,
            // or whitespace followed immediately by another `opcode=` token.
            let val_start = i;
            let mut val_end = len;
            while i < len {
                if text[i..].starts_with("//") {
                    val_end = i;
                    break;
                }
                let Some(c) = text[i..].chars().next() else {
                    break;
                };
                if c.is_whitespace() {
                    let ws_start = i;
                    while let Some(wc) = text[i..].chars().next() {
                        if wc.is_whitespace() {
                            i += wc.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if i >= len || text[i..].starts_with("//") || is_sfz_opcode_start(&text[i..]) {
                        val_end = ws_start;
                        break;
                    }
                } else {
                    i += c.len_utf8();
                }
            }
            String::from(text[val_start..val_end].trim_end())
        } else {
            let val_start = i;
            while i < len {
                if text[i..].starts_with("//") {
                    break;
                }
                let Some(c) = text[i..].chars().next() else {
                    break;
                };
                if c.is_whitespace() {
                    break;
                }
                i += c.len_utf8();
            }
            String::from(&text[val_start..i])
        };

        pairs.push((String::from(key), value));
    }

    pairs
}

#[derive(Debug, Default, Clone)]
/// A parser for SFZ files.
pub struct SfzParser {
    /// The default path to prepend to sample filenames.
    pub default_path: String,
}

impl SfzParser {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Basic SFZ parser that reads `<region>` tags and parses sample path, lokey, hikey, lovel, hivel.
    /// This metadata maps directly to `SampleZone`s. The actual audio data loading is left to the host.
    #[must_use]
    pub fn parse(sfz_text: &str) -> Vec<SfzRegion> {
        Self::parse_with_resolver(sfz_text, |_path| None)
    }

    /// Parses SFZ text, using the provided resolver to handle `#include` directives.
    #[must_use]
    pub fn parse_with_resolver<F>(sfz_text: &str, mut resolver: F) -> Vec<SfzRegion>
    where
        F: FnMut(&str) -> Option<String>,
    {
        Self::parse_with_resolver_impl(sfz_text, &mut resolver, ParserContext::None)
    }

    fn parse_with_resolver_impl(
        sfz_text: &str,
        resolver: &mut dyn FnMut(&str) -> Option<String>,
        initial_context: ParserContext,
    ) -> Vec<SfzRegion> {
        let mut state = SfzParserState {
            regions: Vec::new(),
            current_global: SfzRegion::default(),
            current_group: SfzRegion::default(),
            has_active_group: false,
            current_region: SfzRegion::default(),
            in_region: false,
            context: initial_context,
            default_path_str: String::new(),
            include_depth: 0,
            resolver,
        };

        for line in sfz_text.lines() {
            state.process_line(line);
        }

        if state.in_region {
            state.regions.push(state.current_region);
        }

        state.regions
    }

    fn parse_control_values(text: &str, default_path: &mut String) {
        for (key, value) in parse_sfz_opcodes(text) {
            if key == "default_path" {
                *default_path = value.replace('\\', "/");
            }
        }
    }

    fn parse_key_values(text: &str, region: &mut SfzRegion, default_path: &str) {
        for (key, value_owned) in parse_sfz_opcodes(text) {
            let value = value_owned.as_str();
            match key.as_str() {
                "sample" => {
                    let value = value.replace('\\', "/");
                    if default_path.is_empty() {
                        region.sample = value;
                    } else {
                        let mut full_path = String::from(default_path);
                        if !full_path.ends_with('/') && !value.starts_with('/') {
                            full_path.push('/');
                        }
                        full_path.push_str(&value);
                        region.sample = full_path;
                    }
                }
                "lokey" => {
                    if let Some(v) = Self::parse_note(value) {
                        region.lokey = v;
                    }
                }
                "hikey" => {
                    if let Some(v) = Self::parse_note(value) {
                        region.hikey = v;
                    }
                }
                "key" => {
                    if let Some(v) = Self::parse_note(value) {
                        region.lokey = v;
                        region.hikey = v;
                        region.pitch_keycenter = v;
                    }
                }
                "lovel" => Self::parse_and_set_val(value, &mut region.lovel),
                "hivel" => Self::parse_and_set_val(value, &mut region.hivel),
                "pitch_keycenter" => {
                    if let Some(v) = Self::parse_note(value) {
                        region.pitch_keycenter = v;
                    }
                }
                "loop_mode" => match value {
                    "no_loop" | "one_shot" => region.loop_mode = crate::graph::LoopMode::Off,
                    "loop_continuous" | "loop_sustain" => {
                        region.loop_mode = crate::graph::LoopMode::Forward;
                    }
                    "loop_bidirectional" => {
                        region.loop_mode = crate::graph::LoopMode::PingPong;
                    }
                    _ => {}
                },
                "offset" => Self::parse_and_set(value, &mut region.offset),
                "end" => Self::parse_and_set(value, &mut region.end),
                "loop_start" => Self::parse_and_set(value, &mut region.loop_start),
                "loop_end" => Self::parse_and_set(value, &mut region.loop_end),
                "tune" => Self::parse_and_set(value, &mut region.tune),
                "transpose" => Self::parse_and_set(value, &mut region.transpose),
                "group" => Self::parse_and_set(value, &mut region.group),
                "off_by" => Self::parse_and_set(value, &mut region.off_by),
                "seq_length" => Self::parse_and_set(value, &mut region.seq_length),
                "seq_position" => Self::parse_and_set(value, &mut region.seq_position),
                "ampeg_attack" => Self::parse_and_set(value, &mut region.ampeg_attack),
                "ampeg_decay" => Self::parse_and_set(value, &mut region.ampeg_decay),
                "ampeg_sustain" => Self::parse_and_set(value, &mut region.ampeg_sustain),
                "ampeg_release" => Self::parse_and_set(value, &mut region.ampeg_release),
                "volume" => Self::parse_and_set(value, &mut region.volume),
                "pan" => Self::parse_and_set(value, &mut region.pan),
                _ => {}
            }
        }
    }

    fn parse_and_set<T: core::str::FromStr>(value: &str, target: &mut Option<T>) {
        // NOLINT: SFZ is lenient — an unparseable value is ignored, leaving the field's existing default.
        if let Ok(v) = value.parse() {
            *target = Some(v);
        }
    }

    fn parse_and_set_val<T: core::str::FromStr>(value: &str, target: &mut T) {
        // NOLINT: SFZ is lenient — an unparseable value is ignored, leaving the field's existing default.
        if let Ok(v) = value.parse() {
            *target = v;
        }
    }

    fn parse_note(value: &str) -> Option<u8> {
        // NOLINT: a non-numeric key falls through to note-name parsing below.
        if let Ok(v) = value.parse::<u8>() {
            return Some(v);
        }

        let s = value.trim().to_uppercase();
        if s.is_empty() {
            return None;
        }

        let mut chars = s.chars();
        let note_char = chars.next()?;

        let base_note = match note_char {
            'C' => crate::theory::SEMITONE_C,
            'D' => crate::theory::SEMITONE_D,
            'E' => crate::theory::SEMITONE_E,
            'F' => crate::theory::SEMITONE_F,
            'G' => crate::theory::SEMITONE_G,
            'A' => crate::theory::SEMITONE_A,
            'B' => crate::theory::SEMITONE_B,
            _ => return None,
        };

        let mut accidental = 0i8;
        let mut next = chars.next();

        if next == Some('#') {
            accidental = 1;
            next = chars.next();
        } else if next == Some('B') {
            accidental = -1;
            next = chars.next();
        }

        let octave: i8 = {
            let c = next?;
            let rest: String = core::iter::once(c).chain(chars).collect();
            // NOLINT: an unparseable octave means an invalid note; returning None is the intended result.
            rest.parse().ok()?
        };

        let midi = (octave + 1) * 12 + (base_note as i8) + accidental;
        if (0..=127).contains(&midi) {
            // NOLINT: `midi` is range-checked to 0..=127 above, so the u8 conversion cannot fail.
            u8::try_from(midi).ok()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
/// Represents a parsed SFZ region.
pub struct SfzRegion {
    /// Path to the sample file (`String` avoids unsized `Arc<str>` exclusive-monitor placement).
    pub sample: String,
    /// Lowest MIDI key this region responds to.
    pub lokey: u8,
    /// Highest MIDI key this region responds to.
    pub hikey: u8,
    /// Lowest velocity this region responds to.
    pub lovel: u8,
    /// Highest velocity this region responds to.
    pub hivel: u8,
    /// The MIDI key that plays the sample at its original pitch.
    pub pitch_keycenter: u8,
    /// Loop mode for the sample.
    pub loop_mode: crate::graph::LoopMode,
    /// Offset into the sample to start playback (in samples).
    pub offset: Option<u32>,
    /// End position in the sample (in samples).
    pub end: Option<u32>,
    /// Start position for the loop (in samples).
    pub loop_start: Option<u32>,
    /// End position for the loop (in samples).
    pub loop_end: Option<u32>,
    /// Fine tuning in cents.
    pub tune: Option<i32>,
    /// Coarse tuning in semitones.
    pub transpose: Option<i32>,
    /// Group number for voice stealing.
    pub group: Option<u32>,
    /// Group number that cuts off this region.
    pub off_by: Option<u32>,
    /// Total round-robin variations in the sequence (`seq_length=<n>`).
    pub seq_length: Option<u8>,
    /// 1-indexed round-robin position (`seq_position=<n>`).
    pub seq_position: Option<u8>,
    /// Attack time for the volume envelope.
    pub ampeg_attack: Option<f32>,
    /// Decay time for the volume envelope.
    pub ampeg_decay: Option<f32>,
    /// Sustain level for the volume envelope in SFZ percent (`0.0..=100.0`).
    pub ampeg_sustain: Option<f32>,
    /// Release time for the volume envelope.
    pub ampeg_release: Option<f32>,
    /// Volume adjustment in dB.
    pub volume: Option<f32>,
    /// Pan position in SFZ percent (`-100.0` left to `+100.0` right).
    pub pan: Option<f32>,
}

impl Default for SfzRegion {
    fn default() -> Self {
        Self {
            sample: String::new(),
            lokey: 0,
            hikey: 127,
            lovel: 0,
            hivel: 127,
            pitch_keycenter: 60,
            loop_mode: crate::graph::LoopMode::Off,
            offset: None,
            end: None,
            loop_start: None,
            loop_end: None,
            tune: None,
            transpose: None,
            group: None,
            off_by: None,
            seq_length: None,
            seq_position: None,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            volume: None,
            pan: None,
        }
    }
}

impl SfzRegion {
    /// Returns SFZ `pan` (`-100.0..=+100.0`) converted into normalized `[-1.0, 1.0]`.
    #[must_use]
    pub fn normalized_pan(&self) -> f32 {
        match self.pan {
            Some(p) if p.is_finite() => {
                (p / SFZ_PERCENT_SCALE).clamp(SFZ_MIN_PAN_NORM, SFZ_MAX_PAN_NORM)
            }
            Some(_) | None => 0.0,
        }
    }

    /// Returns SFZ `ampeg_sustain` (`0.0..=100.0` percent) converted into normalized `[0.0, 1.0]`.
    #[must_use]
    pub fn normalized_sustain(&self) -> Option<f32> {
        self.ampeg_sustain
            .filter(|s| s.is_finite())
            .map(|s| (s / SFZ_PERCENT_SCALE).clamp(SFZ_MIN_SUSTAIN_NORM, SFZ_MAX_SUSTAIN_NORM))
    }

    /// Applies SFZ sample-frame `offset`, `end`, `loop_start`, and `loop_end` as normalized
    /// `[0.0, 1.0]` ratios relative to `total_frames` (`0` frames leaves bounds untouched).
    #[cfg(feature = "super-nodes")]
    pub fn apply_frame_bounds(&self, zone: &mut SampleZone, total_frames: usize) {
        if total_frames == 0 {
            return;
        }
        let inv_total = 1.0_f32 / (total_frames as f32);
        let offset = self
            .offset
            .map_or(0.0, |v| (v as f32 * inv_total).clamp(0.0, 1.0));
        let end = self
            .end
            .map_or(1.0, |v| (v as f32 * inv_total).clamp(offset, 1.0));
        let loop_start = self
            .loop_start
            .map_or(0.0, |v| (v as f32 * inv_total).clamp(0.0, 1.0));
        let loop_end = self
            .loop_end
            .map_or(1.0, |v| (v as f32 * inv_total).clamp(loop_start, 1.0));
        zone.offset = offset;
        zone.end = end;
        zone.loop_start = loop_start;
        zone.loop_end = loop_end;
    }

    /// Converts metadata to a `SampleZone` with SFZ `pan` / `ampeg_sustain` percent scaling.
    /// Audio data must be injected later; call [`Self::apply_frame_bounds`] (or use
    /// [`Self::to_sample_zone_with_frames`]) once `total_frames` is known to propagate
    /// frame-indexed `offset`, `end`, `loop_start`, and `loop_end`.
    #[must_use]
    #[cfg(feature = "super-nodes")]
    pub fn to_sample_zone(&self) -> SampleZone {
        let mut tune_cents: i32 = 0;
        if let Some(coarse) = self.transpose {
            tune_cents = coarse.saturating_mul(100);
        }
        if let Some(fine) = self.tune {
            tune_cents = tune_cents.saturating_add(fine);
        }
        let mut zone = SampleZone {
            note_range: (self.lokey, self.hikey),
            velocity_range: (f32::from(self.lovel) / 127.0, f32::from(self.hivel) / 127.0),
            root_note: self.pitch_keycenter,
            // Defaults to be filled by the host
            data: crate::modules::sampler::SampleData::Ram(alloc::sync::Arc::new(Vec::new())),
            channels: 1,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            loop_mode: self.loop_mode,
            attenuation_db: self.volume.filter(|v| v.is_finite()).unwrap_or(0.0),
            tune_cents,
            ampeg_attack: self.ampeg_attack,
            ampeg_decay: self.ampeg_decay,
            ampeg_sustain: self.normalized_sustain(),
            ampeg_release: self.ampeg_release,
            base_bpm: None,
            pan: self.normalized_pan(),
            layer: 0,
            loop_crossfade_samples: 0,
        };
        // Propagate relative frame bounds immediately when an explicit `end` is provided and the
        // caller hasn't supplied the asset's `total_frames` yet.
        if let Some(ref_end) = self.end.filter(|&e| e > 0) {
            let mut max_frame = ref_end;
            if let Some(loop_end) = self.loop_end
                && loop_end > max_frame
            {
                max_frame = loop_end;
            }
            if self.offset.is_some() || self.loop_start.is_some() || self.loop_end.is_some() {
                self.apply_frame_bounds(&mut zone, max_frame as usize);
            }
        }
        zone
    }

    /// Converts metadata to a `SampleZone` with exact sample-frame `offset`, `end`,
    /// `loop_start`, and `loop_end` normalized against `total_frames`.
    #[must_use]
    #[cfg(feature = "super-nodes")]
    pub fn to_sample_zone_with_frames(&self, total_frames: usize) -> SampleZone {
        let mut zone = self.to_sample_zone();
        self.apply_frame_bounds(&mut zone, total_frames);
        zone
    }

    /// Converts SFZ `group`, `off_by`, `seq_length`, and `seq_position` opcodes into
    /// [`SampleZoneArticulation`].
    #[must_use]
    #[cfg(feature = "super-nodes")]
    pub fn to_sample_zone_articulation(&self) -> SampleZoneArticulation {
        let seq_length = self
            .seq_length
            .unwrap_or(SFZ_DEFAULT_SEQ_LENGTH)
            .max(SFZ_DEFAULT_SEQ_LENGTH);
        let seq_position = self
            .seq_position
            .unwrap_or(SFZ_MIN_SEQ_POSITION)
            .saturating_sub(SFZ_MIN_SEQ_POSITION)
            .min(seq_length.saturating_sub(1));
        SampleZoneArticulation {
            exclusive_group: self.group,
            off_by: self.off_by,
            seq_length,
            seq_position,
            ..SampleZoneArticulation::default()
        }
    }

    /// Converts this region into both a normalized [`SampleZone`] (using `total_frames`) and its
    /// companion [`SampleZoneArticulation`] carrying `group` / `off_by` choke bindings.
    #[must_use]
    #[cfg(feature = "super-nodes")]
    pub fn to_sample_zone_and_articulation(
        &self,
        total_frames: usize,
    ) -> (SampleZone, SampleZoneArticulation) {
        (
            self.to_sample_zone_with_frames(total_frames),
            self.to_sample_zone_articulation(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sfz_include() {
        let main_sfz = "
<region> sample=kick.wav
#include \"snare.sfz\"
<region> sample=hihat.wav
";
        let snare_sfz = "
<region> sample=snare.wav
";

        let regions = SfzParser::parse_with_resolver(main_sfz, |path| {
            if path == "snare.sfz" {
                Some(alloc::string::String::from(snare_sfz))
            } else {
                None
            }
        });

        assert_eq!(regions.len(), 3);
        assert_eq!(regions[0].sample, "kick.wav");
        assert_eq!(regions[1].sample, "snare.wav");
        assert_eq!(regions[2].sample, "hihat.wav");
    }

    #[test]
    fn test_sfz_ampeg() {
        let sfz_text = "
<region> sample=synth.wav ampeg_attack=0.1 ampeg_decay=0.2 ampeg_sustain=0.5 ampeg_release=0.4
";
        let regions = SfzParser::parse(sfz_text);
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].sample, "synth.wav");
        assert_eq!(regions[0].ampeg_attack, Some(0.1));
        assert_eq!(regions[0].ampeg_decay, Some(0.2));
        assert_eq!(regions[0].ampeg_sustain, Some(0.5));
        assert_eq!(regions[0].ampeg_release, Some(0.4));
    }

    #[test]
    fn test_sfz_global_group() {
        let sfz_text = "
<global> volume=-6
<group> lovel=64
<region> sample=kick.wav key=36
<region> sample=snare.wav key=38 lovel=0
<group> lovel=0
<region> sample=hihat.wav key=42
";
        let regions = SfzParser::parse(sfz_text);
        assert_eq!(regions.len(), 3);

        // Region 1: kick.wav
        assert_eq!(regions[0].sample, "kick.wav");
        assert_eq!(regions[0].volume, Some(-6.0)); // Inherited from global
        assert_eq!(regions[0].lovel, 64); // Inherited from group

        // Region 2: snare.wav
        assert_eq!(regions[1].sample, "snare.wav");
        assert_eq!(regions[1].volume, Some(-6.0)); // Inherited from global
        assert_eq!(regions[1].lovel, 0); // Overridden by region

        // Region 3: hihat.wav
        assert_eq!(regions[2].sample, "hihat.wav");
        assert_eq!(regions[2].volume, Some(-6.0)); // Inherited from global
        assert_eq!(regions[2].lovel, 0); // Set by second group
    }

    #[test]
    fn test_sfz_quoted_values() {
        let sfz_text = "
<region> sample=\"kick drum.wav\" volume=-6
<region> sample='snare drum.wav' volume=-12
";
        let regions = SfzParser::parse(sfz_text);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].sample, "kick drum.wav");
        assert_eq!(regions[0].volume, Some(-6.0));
        assert_eq!(regions[1].sample, "snare drum.wav");
        assert_eq!(regions[1].volume, Some(-12.0));
    }

    #[test]
    fn test_sfz_include_inherits_region_and_group_context() {
        let main_sfz = "
<group>
#include \"group_defaults.sfz\"
<region>
#include \"kick_body.sfz\"
#include \"region_env.sfz\"
";
        let regions = SfzParser::parse_with_resolver(main_sfz, |path| match path {
            "group_defaults.sfz" => Some(String::from("lovel=64 volume=-6")),
            "kick_body.sfz" => Some(String::from("sample=kick.wav key=36")),
            "region_env.sfz" => Some(String::from("ampeg_attack=0.05 ampeg_release=0.3")),
            _ => None,
        });

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].sample, "kick.wav");
        assert_eq!(regions[0].lokey, 36);
        assert_eq!(regions[0].hikey, 36);
        assert_eq!(regions[0].pitch_keycenter, 36);
        assert_eq!(regions[0].lovel, 64);
        assert_eq!(regions[0].volume, Some(-6.0));
        assert_eq!(regions[0].ampeg_attack, Some(0.05));
        assert_eq!(regions[0].ampeg_release, Some(0.3));

        // Cyclic includes must terminate cleanly at MAX_SFZ_INCLUDE_DEPTH.
        let cyclic = "<region> sample=loop.wav\n#include \"self.sfz\"";
        let cyclic_regions = SfzParser::parse_with_resolver(cyclic, |path| {
            if path == "self.sfz" {
                Some(String::from("volume=-3\n#include \"self.sfz\""))
            } else {
                None
            }
        });
        assert_eq!(cyclic_regions.len(), 1);
        assert_eq!(cyclic_regions[0].sample, "loop.wav");
        assert_eq!(cyclic_regions[0].volume, Some(-3.0));
    }

    #[cfg(feature = "super-nodes")]
    #[test]
    fn test_sfz_round_robin_and_articulation_conversion() {
        let sfz_text = "
<group> seq_length=3 group=1 off_by=1
<region> sample=hit1.wav seq_position=1 key=60
<region> sample=hit2.wav seq_position=2 key=60
<region> sample=hit3.wav seq_position=3 key=60
";
        let regions = SfzParser::parse(sfz_text);
        assert_eq!(regions.len(), 3);
        for (idx, region) in regions.iter().enumerate() {
            let art = region.to_sample_zone_articulation();
            assert_eq!(art.seq_length, 3);
            assert_eq!(usize::from(art.seq_position), idx);
            assert_eq!(art.exclusive_group, Some(1));
            assert_eq!(art.off_by, Some(1));
        }
    }
}
