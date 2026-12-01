//! Arrangement view for the listening report: section spans, which parts play in each bar, and
//! where the music literally repeats itself.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    meter::SongMeterGrid,
    notes::{PartNotes, PartRole},
};
use crate::types::CompiledGraph;

/// Bars per synthetic section when a song declares no sections.
pub const PHRASE_BARS: usize = 8;
/// Bars in the phrase compared for literal repeats (one 4-bar chord loop).
pub const LOOP_BARS: usize = 4;
/// A stretch where the same 4-bar phrase plays this many times in a row is flagged as static.
pub const STATIC_REPEATS: usize = 4;
/// Share of a section's bars that must replay an earlier section note for note to flag it.
pub const REPEATED_SECTION_MIN_SHARE: f64 = 0.75;
/// 16th-note steps per beat used to quantise note onsets for repeat detection.
const STEPS_PER_BEAT: f64 = 4.0;

/// A named span of whole bars `[start_bar, end_bar)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionSpan {
    pub name: String,
    pub start_bar: usize,
    pub end_bar: usize,
}

impl SectionSpan {
    #[must_use]
    pub const fn bars(&self) -> usize {
        self.end_bar - self.start_bar
    }

    /// Human label `name (bars a-b)` with 1-based bar numbers.
    #[must_use]
    pub fn label(&self) -> String {
        format!(
            "{} (bars {}-{})",
            self.name,
            self.start_bar + 1,
            self.end_bar
        )
    }
}

fn gap_span(start_bar: usize, end_bar: usize) -> SectionSpan {
    SectionSpan {
        name: format!("bars {}-{}", start_bar + 1, end_bar),
        start_bar,
        end_bar,
    }
}

/// Declared sections clipped to `[first_bar, end_bar)`, sorted, with uncovered bars filled by
/// unnamed spans. Songs without sections are cut into [`PHRASE_BARS`]-bar phrases.
#[must_use]
pub fn section_spans(graph: &CompiledGraph, first_bar: usize, end_bar: usize) -> Vec<SectionSpan> {
    let grid = SongMeterGrid::from_graph(graph);
    section_spans_with_grid(graph, &grid, first_bar, end_bar)
}

/// Builds section spans using a pre-computed [`SongMeterGrid`].
#[must_use]
pub fn section_spans_with_grid(
    graph: &CompiledGraph,
    grid: &SongMeterGrid,
    first_bar: usize,
    end_bar: usize,
) -> Vec<SectionSpan> {
    let mut declared: Vec<SectionSpan> = graph
        .sections
        .iter()
        .map(|(name, &(start_beat, duration_beats))| SectionSpan {
            name: name.clone(),
            start_bar: grid.beat_to_nearest_bar(start_beat),
            end_bar: grid.beat_to_nearest_bar(start_beat + duration_beats),
        })
        .map(|span| SectionSpan {
            start_bar: span.start_bar.max(first_bar),
            end_bar: span.end_bar.min(end_bar),
            ..span
        })
        .filter(|span| span.end_bar > span.start_bar)
        .collect();
    declared.sort_by(|a, b| {
        a.start_bar
            .cmp(&b.start_bar)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut spans = Vec::new();
    let mut cursor = first_bar;
    for span in declared {
        if span.start_bar > cursor {
            push_phrases(&mut spans, cursor, span.start_bar);
        }
        let start_bar = span.start_bar.max(cursor);
        if span.end_bar > start_bar {
            cursor = span.end_bar;
            spans.push(SectionSpan { start_bar, ..span });
        }
    }
    if cursor < end_bar {
        push_phrases(&mut spans, cursor, end_bar);
    }
    spans
}

fn push_phrases(spans: &mut Vec<SectionSpan>, start_bar: usize, end_bar: usize) {
    let mut bar = start_bar;
    while bar < end_bar {
        let phrase_end = (bar + PHRASE_BARS).min(end_bar);
        spans.push(gap_span(bar, phrase_end));
        bar = phrase_end;
    }
}

/// Quantised notes one part starts in one bar: `(16th step, rounded pitch, length in 16ths)`.
type PartBarPattern = Vec<(u16, i16, u16)>;

/// Note-for-note content of every bar: one pattern per part (velocity ignored).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BarPatterns {
    pub first_bar: usize,
    /// `bars[bar - first_bar][part]`.
    pub bars: Vec<Vec<PartBarPattern>>,
}

impl BarPatterns {
    /// Patterns of song bar `bar`, `None` outside the analysed span.
    #[must_use]
    pub fn bar(&self, bar: usize) -> Option<&Vec<PartBarPattern>> {
        bar.checked_sub(self.first_bar)
            .and_then(|i| self.bars.get(i))
    }

    /// True when both bars exist and every part plays the same notes in both.
    #[must_use]
    pub fn same(&self, bar_a: usize, bar_b: usize) -> bool {
        match (self.bar(bar_a), self.bar(bar_b)) {
            (Some(a), Some(b)) => a == b && a.iter().any(|part| !part.is_empty()),
            _ => false,
        }
    }
}

/// Builds the per-bar patterns of all non-effect parts over `[first_bar, end_bar)` in 4/4.
#[must_use]
pub fn bar_patterns(parts: &[PartNotes], first_bar: usize, end_bar: usize) -> BarPatterns {
    bar_patterns_with_grid(parts, first_bar, end_bar, &SongMeterGrid::four_four())
}

/// Builds the per-bar patterns of all non-effect parts over `[first_bar, end_bar)` on `grid`.
#[must_use]
pub fn bar_patterns_with_grid(
    parts: &[PartNotes],
    first_bar: usize,
    end_bar: usize,
    grid: &SongMeterGrid,
) -> BarPatterns {
    let bars = (first_bar..end_bar)
        .map(|bar| {
            let (bar_start, bar_end) = grid.bar_beat_span(bar);
            parts
                .iter()
                .map(|part| {
                    if part.role == PartRole::Effects {
                        return Vec::new();
                    }
                    let mut pattern: PartBarPattern = part
                        .notes_starting_in(bar_start, bar_end)
                        .map(|note| {
                            (
                                ((note.start_beat - bar_start) * STEPS_PER_BEAT).round() as u16,
                                note.midi.round() as i16,
                                ((note.end_beat - note.start_beat) * STEPS_PER_BEAT).round() as u16,
                            )
                        })
                        .collect();
                    pattern.sort_unstable();
                    pattern
                })
                .collect()
        })
        .collect();
    BarPatterns { first_bar, bars }
}

/// A stretch where the same 4-bar phrase keeps repeating with no change in any part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticStretch {
    pub start_bar: usize,
    pub end_bar: usize,
    /// How many times the 4-bar phrase plays back to back.
    pub repeats: usize,
}

/// Finds stretches where the same [`LOOP_BARS`]-bar phrase plays at least [`STATIC_REPEATS`]
/// times in a row note for note.
#[must_use]
pub fn static_stretches(patterns: &BarPatterns) -> Vec<StaticStretch> {
    let end_bar = patterns.first_bar + patterns.bars.len();
    let mut stretches = Vec::new();
    let mut run_start: Option<usize> = None;
    for bar in patterns.first_bar + LOOP_BARS..=end_bar {
        let repeats = bar < end_bar && patterns.same(bar, bar - LOOP_BARS);
        match (repeats, run_start) {
            (true, None) => run_start = Some(bar - LOOP_BARS),
            (false, Some(start)) => {
                let repeat_count = (bar - start) / LOOP_BARS;
                if repeat_count >= STATIC_REPEATS {
                    stretches.push(StaticStretch {
                        start_bar: start,
                        end_bar: bar,
                        repeats: repeat_count,
                    });
                }
                run_start = None;
            }
            _ => {}
        }
    }
    stretches
}

/// A section that replays an earlier one note for note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatedSection {
    pub section: String,
    pub earlier_section: String,
    /// First bar of the matching material inside the earlier section.
    pub earlier_start_bar: usize,
    /// Share of the section's bars that replay the earlier section exactly.
    pub identical_share: f64,
}

/// Sections whose bars replay an earlier section (aligned on 4-bar phrases) for at least
/// [`REPEATED_SECTION_MIN_SHARE`] of their length.
#[must_use]
pub fn repeated_sections(spans: &[SectionSpan], patterns: &BarPatterns) -> Vec<RepeatedSection> {
    let mut repeats = Vec::new();
    for (index, section) in spans.iter().enumerate() {
        let best = spans[..index]
            .iter()
            .flat_map(|earlier| {
                (earlier.start_bar..earlier.end_bar)
                    .step_by(LOOP_BARS)
                    .map(move |offset| (earlier, offset))
            })
            .map(|(earlier, offset)| {
                let identical = (0..section.bars())
                    .filter(|i| {
                        offset + i < earlier.end_bar
                            && patterns.same(section.start_bar + i, offset + i)
                    })
                    .count();
                (
                    earlier,
                    offset,
                    identical as f64 / section.bars().max(1) as f64,
                )
            })
            .max_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((earlier, offset, share)) = best
            && share >= REPEATED_SECTION_MIN_SHARE
        {
            repeats.push(RepeatedSection {
                section: section.name.clone(),
                earlier_section: earlier.name.clone(),
                earlier_start_bar: offset,
                identical_share: share,
            });
        }
    }
    repeats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analysis::listening::notes::SongNote, stem_export::BEATS_PER_BAR};

    fn looped_part(bars: usize, phrase: &[f32]) -> PartNotes {
        let notes = (0..bars)
            .map(|bar| SongNote {
                start_beat: bar as f64 * BEATS_PER_BAR,
                end_beat: bar as f64 * BEATS_PER_BAR + 1.0,
                midi: phrase[bar % phrase.len()],
                velocity: 0.8,
            })
            .collect();
        PartNotes {
            id: "keys".into(),
            module: "PolySynth".into(),
            role: PartRole::Harmony,
            transpose_semitones: 0.0,
            notes,
        }
    }

    fn graph_with_sections(sections: &[(&str, f64, f64)]) -> CompiledGraph {
        let mut graph = crate::compile("bpm: 120")
            .graph
            .expect("empty script compiles");
        graph.sections = sections
            .iter()
            .map(|&(name, start, dur)| (name.into(), (start, dur)))
            .collect();
        graph
    }

    #[test]
    fn sections_are_sorted_clipped_and_gaps_are_filled() {
        let graph = graph_with_sections(&[("Drop", 32.0, 32.0), ("Intro", 0.0, 16.0)]);
        let spans = section_spans(&graph, 0, 20);
        let names: Vec<&str> = spans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Intro", "bars 5-8", "Drop", "bars 17-20"]);
        assert_eq!((spans[2].start_bar, spans[2].end_bar), (8, 16));
    }

    #[test]
    fn songs_without_sections_are_cut_into_phrases() {
        let graph = graph_with_sections(&[]);
        let spans = section_spans(&graph, 0, 20);
        let bars: Vec<usize> = spans.iter().map(SectionSpan::bars).collect();
        assert_eq!(bars, [8, 8, 4]);
    }

    #[test]
    fn four_identical_phrases_are_a_static_stretch() {
        let part = looped_part(16, &[62.0, 58.0, 65.0, 60.0]);
        let patterns = bar_patterns(&[part], 0, 16);
        let stretches = static_stretches(&patterns);
        assert_eq!(
            stretches,
            [StaticStretch {
                start_bar: 0,
                end_bar: 16,
                repeats: 4
            }]
        );
    }

    #[test]
    fn three_phrases_are_not_static() {
        let part = looped_part(12, &[62.0, 58.0, 65.0, 60.0]);
        assert!(
            static_stretches(&bar_patterns(&[part], 0, 12)).is_empty(),
            "expected empty"
        );
    }

    #[test]
    fn a_section_that_replays_an_earlier_one_is_reported() {
        let part = looped_part(16, &[62.0, 58.0, 65.0, 60.0]);
        let patterns = bar_patterns(&[part], 0, 16);
        let spans = [
            SectionSpan {
                name: "A".into(),
                start_bar: 0,
                end_bar: 8,
            },
            SectionSpan {
                name: "B".into(),
                start_bar: 8,
                end_bar: 16,
            },
        ];
        let repeats = repeated_sections(&spans, &patterns);
        assert_eq!(repeats.len(), 1);
        assert_eq!(repeats[0].earlier_section, "A");
        assert!((repeats[0].identical_share - 1.0).abs() < 1e-9);
    }
}
