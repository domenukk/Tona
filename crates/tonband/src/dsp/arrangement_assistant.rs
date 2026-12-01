//! Smart Arrangement Assistant
//!
//! Suggests arrangement sections based on analyzing existing clips.

use alloc::{string::String, vec::Vec};

use crate::modules::ArrangerState;

/// Represents a suggested arrangement section.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangementSuggestion {
    /// The start position in beats.
    pub start_beat: f64,
    /// The end position in beats.
    pub end_beat: f64,
    /// The type of section suggested.
    pub section_type: SectionType,
    /// A description of why this section was suggested.
    pub description: String,
}

/// Types of arrangement sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionType {
    Intro,
    Verse,
    Chorus,
    Bridge,
    Outro,
    Transition,
}

/// Suggests arrangement sections based on clip density.
///
/// Analyzes the distribution of clips to identify high-density regions (potential Chorus)
/// and low-density regions (potential Verse/Intro).
#[must_use]
pub fn suggest_arrangement(state: &ArrangerState) -> Vec<ArrangementSuggestion> {
    const BIN_SIZE: f64 = 4.0;
    if state.clips.is_empty() {
        return Vec::new();
    }

    let mut max_beat = 0.0;
    for clip in &state.clips {
        let end = clip.start_beat + clip.length_beats;
        if end > max_beat {
            max_beat = end;
        }
    }

    let density = compute_density_bins(&state.clips, max_beat, BIN_SIZE);
    if density.is_empty() {
        return Vec::new();
    }

    classify_sections(&density, max_beat, BIN_SIZE)
}

/// Computes clip density per bin (each bin spans `bin_size` beats).
fn compute_density_bins(
    clips: &[crate::data_model::arranger::Clip],
    max_beat: f64,
    bin_size: f64,
) -> Vec<usize> {
    let num_bins = libm::ceil(max_beat / bin_size) as usize;
    if num_bins == 0 {
        return Vec::new();
    }

    let mut density = alloc::vec![0; num_bins];
    for clip in clips {
        let start_bin = (clip.start_beat / bin_size) as usize;
        let end_bin = ((clip.start_beat + clip.length_beats) / bin_size) as usize;
        for d in density.iter_mut().take(end_bin + 1).skip(start_bin) {
            *d += 1;
        }
    }
    density
}

/// Classifies density bins into arrangement sections (Chorus, Verse, Intro, Outro).
fn classify_sections(
    density: &[usize],
    max_beat: f64,
    bin_size: f64,
) -> Vec<ArrangementSuggestion> {
    /// Minimum section length in beats before a new section can start.
    const MIN_SECTION_BEATS: f64 = 8.0;
    let mut suggestions = Vec::new();
    let total_density: usize = density.iter().sum();
    let avg_density = total_density as f32 / density.len() as f32;

    let classify = |d: usize| -> SectionType {
        if d as f32 > avg_density * 1.2 {
            SectionType::Chorus
        } else if d > 0 {
            SectionType::Verse
        } else {
            SectionType::Outro
        }
    };

    let mut current_section_start = 0.0;
    let mut current_type = if density[0] as f32 > avg_density {
        SectionType::Chorus
    } else if density[0] > 0 {
        SectionType::Verse
    } else {
        SectionType::Intro
    };

    for i in 1..density.len() {
        let beat = i as f64 * bin_size;
        let next_type = classify(density[i]);

        if next_type != current_type && (beat - current_section_start) >= MIN_SECTION_BEATS {
            suggestions.push(ArrangementSuggestion {
                start_beat: current_section_start,
                end_beat: beat,
                section_type: current_type,
                description: alloc::format!("Suggested based on density ({})", density[i - 1]),
            });
            current_section_start = beat;
            current_type = next_type;
        }
    }

    suggestions.push(ArrangementSuggestion {
        start_beat: current_section_start,
        end_beat: max_beat,
        section_type: current_type,
        description: alloc::format!(
            "Suggested based on density ({})",
            density.last().unwrap_or(&0)
        ),
    });

    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::arranger::{Clip, ClipData, WarpMode};

    fn make_clip(start_beat: f64, length_beats: f64) -> Clip {
        Clip {
            start_beat,
            length_beats,
            start_bar: 0,
            length_bars: 1,
            track_target: 0,
            data: ClipData::Pattern(0),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::default(),
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        }
    }

    #[test]
    fn test_suggest_arrangement_empty_clips() {
        let state = ArrangerState::default();
        let suggestions = suggest_arrangement(&state);
        assert!(
            suggestions.is_empty(),
            "empty clips should yield no suggestions"
        );
    }

    #[test]
    fn test_suggest_arrangement_single_clip() {
        let mut state = ArrangerState::default();
        state.clips.push(make_clip(0.0, 16.0));

        let suggestions = suggest_arrangement(&state);
        assert!(
            !suggestions.is_empty(),
            "single clip should produce at least one suggestion"
        );
        // Should cover from 0.0 to 16.0
        let last = suggestions.last().unwrap();
        assert!(
            libm::fabs(last.end_beat - 16.0) < 0.01,
            "last suggestion should end at clip end"
        );
    }

    #[test]
    fn test_suggest_arrangement_covers_full_range() {
        let mut state = ArrangerState::default();
        // Place several clips across a 64-beat range
        state.clips.push(make_clip(0.0, 16.0));
        state.clips.push(make_clip(16.0, 16.0));
        state.clips.push(make_clip(32.0, 32.0));

        let suggestions = suggest_arrangement(&state);
        assert_ne!(suggestions.len(), 0);

        // First suggestion should start at 0
        assert!(
            suggestions[0].start_beat < 0.01,
            "first suggestion should start near 0"
        );
        // Last suggestion should end at 64
        let last = suggestions.last().unwrap();
        assert!(
            libm::fabs(last.end_beat - 64.0) < 0.01,
            "last suggestion should end near 64"
        );
    }

    #[test]
    fn test_section_type_variants() {
        // Ensure all section types are distinct
        let types = [
            SectionType::Intro,
            SectionType::Verse,
            SectionType::Chorus,
            SectionType::Bridge,
            SectionType::Outro,
            SectionType::Transition,
        ];
        for (i, a) in types.iter().enumerate() {
            for (j, b) in types.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b);
                }
            }
        }
    }

    #[test]
    fn test_suggest_arrangement_high_density_produces_chorus() {
        let mut state = ArrangerState::default();
        // Create a high-density region: many overlapping clips in one area
        for i in 0..10 {
            state.clips.push(make_clip(0.0, 32.0 + i as f64));
        }

        let suggestions = suggest_arrangement(&state);
        assert!(
            !suggestions.is_empty(),
            "High density should produce suggestions"
        );
        // With many overlapping clips, at least one section should be Chorus
        let has_chorus = suggestions
            .iter()
            .any(|s| s.section_type == SectionType::Chorus);
        assert!(
            has_chorus,
            "High density region should produce at least one Chorus section"
        );
    }
}
