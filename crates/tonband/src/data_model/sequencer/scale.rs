#[cfg(feature = "bevy")]
use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Musical scales for quantization.
pub enum Scale {
    #[default]
    /// No quantization.
    Chromatic,
    Major,
    Minor,
    MajorPentatonic,
    MinorPentatonic,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
    Blues,
    HarmonicMinor,
    MelodicMinor,
    WholeTone,
    Diminished,
}

impl Scale {
    /// Returns the intervals for this scale.
    #[must_use]
    pub const fn intervals(&self) -> &'static [u8] {
        match self {
            Self::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Self::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::Locrian => &[0, 1, 3, 5, 6, 8, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::MelodicMinor => &[0, 2, 3, 5, 7, 9, 11],
            Self::WholeTone => &[0, 2, 4, 6, 8, 10],
            Self::Diminished => &[0, 2, 3, 5, 6, 8, 9, 11],
        }
    }

    /// Maps a pad index to a MIDI note based on the scale and root note.
    #[must_use]
    pub fn pad_to_note(&self, pad: u8, root: u8, semitone_offset: i8) -> u8 {
        let intervals = self.intervals();
        let len = intervals.len() as u8;
        if len == 0 {
            return root;
        }

        let scale_note = intervals[(pad % len) as usize];
        let octave_offset = i32::from(pad / len);

        let note = i32::from(root)
            + i32::from(scale_note)
            + octave_offset * 12
            + i32::from(semitone_offset);

        note.clamp(0, 127) as u8
    }

    /// Clamps an arbitrary MIDI note to the nearest note in this scale given a root note.
    #[must_use]
    pub fn clamp_note(&self, note: u8, root: u8) -> u8 {
        if *self == Self::Chromatic {
            return note;
        }
        let intervals = self.intervals();
        if intervals.is_empty() {
            return note;
        }
        let relative_note = ((i32::from(note) - i32::from(root)) % 12 + 12) % 12; // 0..11

        let mut best_interval = intervals[0];
        let mut min_diff = 12;
        for &interval in intervals {
            let diff = (i32::from(interval) - relative_note).abs();
            if diff < min_diff {
                min_diff = diff;
                best_interval = interval;
            }
        }

        let diff = i32::from(best_interval) - relative_note;
        let clamped = i32::from(note) + diff;
        clamped.clamp(0, 127) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chromatic_scale_has_12_intervals() {
        let intervals = Scale::Chromatic.intervals();
        assert_eq!(intervals.len(), 12);
        for (i, &v) in intervals.iter().enumerate() {
            assert_eq!(v, i as u8);
        }
    }

    #[test]
    fn test_major_scale_intervals() {
        let intervals = Scale::Major.intervals();
        assert_eq!(intervals, &[0, 2, 4, 5, 7, 9, 11]);
    }

    #[test]
    fn test_pad_to_note_root() {
        // Pad 0 with root 60 should give note 60 (middle C)
        let note = Scale::Major.pad_to_note(0, 60, 0);
        assert_eq!(note, 60);
    }

    #[test]
    fn test_pad_to_note_octave_wrap() {
        // In major scale (7 intervals), pad 7 should be next octave
        let note = Scale::Major.pad_to_note(7, 60, 0);
        assert_eq!(note, 72, "pad 7 in major should be root + 12");
    }

    #[test]
    fn test_pad_to_note_semitone_offset() {
        let note = Scale::Major.pad_to_note(0, 60, 2);
        assert_eq!(note, 62, "semitone offset +2 should shift note up by 2");
    }

    #[test]
    fn test_pad_to_note_clamps_high() {
        // Very high pad should be clamped to 127
        let note = Scale::Chromatic.pad_to_note(200, 60, 0);
        assert!(note <= 127, "note should be clamped to 127, got {note}");
    }

    #[test]
    fn test_pad_to_note_clamps_low() {
        // Negative offset should clamp to 0
        let note = Scale::Chromatic.pad_to_note(0, 0, -10);
        assert_eq!(note, 0, "note should be clamped to 0, got {note}");
    }

    #[test]
    fn test_clamp_note_chromatic_passthrough() {
        // Chromatic should return the note unchanged
        for n in 0..=127_u8 {
            assert_eq!(Scale::Chromatic.clamp_note(n, 60), n);
        }
    }

    #[test]
    fn test_clamp_note_major_scale() {
        // Note 61 (C#) should be clamped to C (60) or D (62) in C major
        let clamped = Scale::Major.clamp_note(61, 60);
        let intervals = Scale::Major.intervals();
        let relative = ((clamped as i32 - 60) % 12 + 12) % 12;
        assert!(
            intervals.contains(&(relative as u8)),
            "clamped note {clamped} (relative {relative}) should be in major scale"
        );
    }

    #[test]
    fn test_clamp_note_boundary_values() {
        // Test at MIDI boundaries
        let clamped_low = Scale::Major.clamp_note(0, 60);
        assert!(clamped_low <= 127);
        let clamped_high = Scale::Major.clamp_note(127, 60);
        assert!(clamped_high <= 127);
    }

    #[test]
    fn test_all_scales_have_nonempty_intervals() {
        let scales = [
            Scale::Chromatic,
            Scale::Major,
            Scale::Minor,
            Scale::MajorPentatonic,
            Scale::MinorPentatonic,
            Scale::Dorian,
            Scale::Phrygian,
            Scale::Lydian,
            Scale::Mixolydian,
            Scale::Locrian,
            Scale::Blues,
            Scale::HarmonicMinor,
            Scale::MelodicMinor,
            Scale::WholeTone,
            Scale::Diminished,
        ];
        for scale in &scales {
            assert!(
                !scale.intervals().is_empty(),
                "{scale:?} should have non-empty intervals"
            );
            // All intervals should be < 12
            for &i in scale.intervals() {
                assert!(i < 12, "{scale:?} interval {i} should be < 12");
            }
        }
    }
}
