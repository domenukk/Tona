//! Assembles the listening report from bar energies, mute-one renders and the song's notes.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    arrangement::{
        RepeatedSection, SectionSpan, StaticStretch, bar_patterns_with_grid, repeated_sections,
        section_spans_with_grid, static_stretches,
    },
    balance::{PartLevel, bar_ratio_db, part_level_with_solo},
    findings::{Finding, FindingInputs, derive_findings_with_grid},
    harmony::{Clash, KeyEstimate, bar_roughness_with_grid, estimate_key, find_clashes_with_grid},
    meter::{BAND_CENTERS_HZ, BarEnergy, BarEnergyTrack, SILENCE_DB, SongMeterGrid},
    notes::{PartNotes, PartRole},
};
use crate::{
    runtime::subsystems_and_video::MasterTempoMap, theory::midi_to_note_name, types::CompiledGraph,
};

const REFERENCE_BAND_HZ: f32 = 1_000.0;
const HF_SLOPE_BANDS_HZ: [f32; 4] = [1_000.0, 2_000.0, 4_000.0, 8_000.0];
const LOW_MID_BANDS_HZ: [f32; 2] = [250.0, 500.0];
const PRESENCE_BANDS_HZ: [f32; 2] = [1_000.0, 2_000.0];
const AIR_BAND_HZ: f32 = 16_000.0;

/// Everything a listening report is built from.
#[derive(Debug)]
pub struct ListeningInputs<'a> {
    pub graph: &'a CompiledGraph,
    pub parts: &'a [PartNotes],
    /// Full-mix bar energies.
    pub mix: &'a BarEnergyTrack,
    /// Mute-one bar energies per part (same order as `parts`); `None` when not rendered.
    pub rests: &'a [Option<BarEnergyTrack>],
    /// Isolated solo bar energies per part (full active span for melody parts, loudest section
    /// for non-melody parts); empty or `None` when skipped.
    pub solos: &'a [Option<BarEnergyTrack>],
}

/// Octave-band tone of a section, relative to 1 kHz (pink noise reads 0 dB everywhere).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionTone {
    pub band_rel_db: Vec<(f32, f64)>,
    pub hf_slope_db_per_oct: f64,
    pub low_mid_excess_db: f64,
    pub air_rel_db: f64,
}

/// Velocity spread of one part inside one section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartDynamics {
    pub part: String,
    pub notes: usize,
    pub velocity_min: f32,
    pub velocity_max: f32,
}

/// What one section sounds like and who is heard in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionProfile {
    pub span: SectionSpan,
    pub start_secs: f64,
    pub loudness_lufs: f64,
    /// Loudness change against the previous section (LU).
    pub loudness_change_lu: Option<f64>,
    pub stereo_width: f64,
    pub crest_db: Option<f64>,
    pub tone: Option<SectionTone>,
    pub parts_playing: Vec<String>,
    pub onsets_per_bar: f64,
    pub roughness: Option<f64>,
    pub key: Option<KeyEstimate>,
    /// Part levels against the rest, strongest first.
    pub levels: Vec<PartLevel>,
    pub part_dynamics: Vec<PartDynamics>,
}

/// One part across the whole song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartSummary {
    pub id: String,
    pub role: PartRole,
    pub module: String,
    pub notes: usize,
    pub lowest: Option<String>,
    pub highest: Option<String>,
    pub velocity_min: f32,
    pub velocity_max: f32,
    pub bars_playing: usize,
    /// Different note-for-note bar patterns the part plays.
    pub distinct_bar_patterns: usize,
    pub rendered: bool,
    /// Isolated solo loudness (LUFS) on the part's loudest section.
    #[serde(default)]
    pub solo_lufs: Option<f64>,
    /// Isolated solo L/R phase correlation in `[-1.0, 1.0]` on the part's loudest section.
    #[serde(default)]
    pub solo_correlation: Option<f64>,
}

/// One bar of the full mix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarSummary {
    pub bar: usize,
    pub loudness_lufs: f64,
    pub stereo_width: f64,
    pub parts_playing: usize,
    pub roughness: Option<f64>,
}

/// The complete listening report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListeningReport {
    pub bpm: f64,
    pub first_bar: usize,
    pub end_bar: usize,
    pub duration_secs: f64,
    pub loudness_lufs: f64,
    pub sections: Vec<SectionProfile>,
    pub bars: Vec<BarSummary>,
    pub parts: Vec<PartSummary>,
    /// `part_bar_levels[part][bar - first_bar]`: level against the rest in the part's strongest
    /// band, `None` where the part is silent or adds nothing measurable.
    pub part_bar_levels: Vec<Vec<Option<f64>>>,
    /// `part_bars_playing[part][bar - first_bar]`: the part sounds in that bar.
    pub part_bars_playing: Vec<Vec<bool>>,
    pub clashes: Vec<Clash>,
    pub static_stretches: Vec<StaticStretch>,
    pub repeated_sections: Vec<RepeatedSection>,
    pub findings: Vec<Finding>,
}

/// Builds the report. Pure: no rendering, no I/O.
#[must_use]
pub fn build_listening_report(inputs: &ListeningInputs<'_>) -> ListeningReport {
    let (first_bar, end_bar) = (inputs.mix.first_bar, inputs.mix.end_bar());
    let grid = SongMeterGrid::from_graph(inputs.graph);
    let spans = section_spans_with_grid(inputs.graph, &grid, first_bar, end_bar);
    let patterns = bar_patterns_with_grid(inputs.parts, first_bar, end_bar, &grid);
    let roughness: Vec<(usize, f64)> = (first_bar..end_bar)
        .filter_map(|bar| bar_roughness_with_grid(inputs.parts, bar, &grid).map(|r| (bar, r)))
        .collect();
    let clashes = find_clashes_with_grid(inputs.parts, &grid);
    let tempo_map = MasterTempoMap::from_graph(inputs.graph);

    let mut sections: Vec<SectionProfile> = spans
        .iter()
        .map(|span| section_profile(inputs, span, &grid, &roughness, &tempo_map))
        .collect();
    for index in 1..sections.len() {
        let change = sections[index].loudness_lufs - sections[index - 1].loudness_lufs;
        sections[index].loudness_change_lu = Some(change);
    }
    let parts: Vec<PartSummary> = inputs
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| part_summary(inputs, index, part, &spans, &patterns, &grid))
        .collect();
    let part_bars_playing: Vec<Vec<bool>> = inputs
        .parts
        .iter()
        .map(|part| {
            (first_bar..end_bar)
                .map(|bar| {
                    let (start, end) = grid.bar_beat_span(bar);
                    part.sounds_in(start, end)
                })
                .collect()
        })
        .collect();
    let stretches = static_stretches(&patterns);
    let repeats = repeated_sections(&spans, &patterns);
    let mut findings = derive_findings_with_grid(
        &FindingInputs {
            sections: &sections,
            parts: &parts,
            part_bars_playing: &part_bars_playing,
            events: &inputs.graph.events,
            first_bar,
            clashes: &clashes,
            bar_roughness: &roughness,
            static_stretches: &stretches,
            repeated_sections: &repeats,
        },
        &grid,
    );
    for m in super::harmony::find_section_harmonic_rhythm_mismatches(
        Some(inputs.graph),
        inputs.parts,
        &spans,
    ) {
        let already_reported = findings.iter().any(|f| {
            f.kind == super::findings::FindingKind::HarmonicRhythmMismatch
                && f.section.as_deref() == Some(m.section.as_str())
                && f.parts.contains(&m.part_a)
        });
        if !already_reported && let Some(sec) = sections.iter().find(|s| s.span.name == m.section) {
            let (bar_num, beat_in_bar) = grid.bar_and_beat_1based(m.first_disagree_beat);
            let root_a_name = audio_engine::stem_separation::PITCH_CLASS_NAMES
                .get(usize::from(m.root_a % 12))
                .copied()
                .unwrap_or("?");
            let root_b_name = audio_engine::stem_separation::PITCH_CLASS_NAMES
                .get(usize::from(m.root_b % 12))
                .copied()
                .unwrap_or("?");
            findings.push(super::findings::Finding {
                kind: super::findings::FindingKind::HarmonicRhythmMismatch,
                severity: super::findings::Severity::Warning,
                section: Some(sec.span.name.clone()),
                bars: (sec.span.start_bar + 1, sec.span.end_bar),
                parts: alloc::vec![m.part_a.clone(), m.part_b.clone()],
                detail: alloc::format!(
                    "{} (period {:.1} beats) and {} (period {:.1} beats) disagree on chord root at bar {} beat {:.1} ({} vs {})",
                    m.part_a,
                    m.period_a_beats,
                    m.part_b,
                    m.period_b_beats,
                    bar_num,
                    beat_in_bar,
                    root_a_name,
                    root_b_name
                ),
                advice: super::findings::FindingKind::HarmonicRhythmMismatch
                    .advice()
                    .into(),
            });
        }
    }
    findings.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.bars.0.cmp(&b.bars.0)));
    let total = inputs.mix.span(first_bar, end_bar);
    let duration_secs =
        tempo_map.duration_secs_between(grid.bar_to_beat(first_bar), grid.bar_to_beat(end_bar));

    ListeningReport {
        bpm: inputs.graph.bpm,
        first_bar,
        end_bar,
        duration_secs,
        loudness_lufs: total.loudness_lufs(),
        bars: bar_summaries(inputs, &grid, &roughness),
        part_bar_levels: part_bar_levels(inputs, &grid),
        part_bars_playing,
        sections,
        parts,
        clashes,
        static_stretches: stretches,
        repeated_sections: repeats,
        findings,
    }
}

fn bars_playing(
    part: &PartNotes,
    start_bar: usize,
    end_bar: usize,
    grid: &SongMeterGrid,
) -> Vec<usize> {
    (start_bar..end_bar)
        .filter(|&bar| {
            let (start, end) = grid.bar_beat_span(bar);
            part.sounds_in(start, end)
        })
        .collect()
}

fn section_profile(
    inputs: &ListeningInputs<'_>,
    span: &SectionSpan,
    grid: &SongMeterGrid,
    roughness: &[(usize, f64)],
    tempo_map: &MasterTempoMap,
) -> SectionProfile {
    let energy = inputs.mix.span(span.start_bar, span.end_bar);
    let (start_beat, end_beat) = (
        grid.bar_to_beat(span.start_bar),
        grid.bar_to_beat(span.end_bar),
    );
    let mut levels = Vec::new();
    let mut parts_playing = Vec::new();
    let mut part_dynamics = Vec::new();
    let mut onsets = 0usize;
    for (index, (part, rest)) in inputs.parts.iter().zip(inputs.rests).enumerate() {
        let bars = bars_playing(part, span.start_bar, span.end_bar, grid);
        if bars.is_empty() {
            continue;
        }
        parts_playing.push(part.id.clone());
        let notes: Vec<_> = part.notes_starting_in(start_beat, end_beat).collect();
        onsets += notes.len();
        if part.role.is_pitched() && !notes.is_empty() {
            part_dynamics.push(PartDynamics {
                part: part.id.clone(),
                notes: notes.len(),
                velocity_min: notes.iter().map(|n| n.velocity).fold(f32::MAX, f32::min),
                velocity_max: notes.iter().map(|n| n.velocity).fold(f32::MIN, f32::max),
            });
        }
        let solo = inputs.solos.get(index).and_then(Option::as_ref);
        if let Some(rest) = rest {
            levels.push(part_level_with_solo(
                &part.id, part.role, inputs.mix, rest, solo, &bars,
            ));
        }
    }
    levels.sort_by(|a, b| {
        b.main_ratio_db
            .unwrap_or(f64::MIN)
            .total_cmp(&a.main_ratio_db.unwrap_or(f64::MIN))
    });
    let section_roughness: Vec<f64> = roughness
        .iter()
        .filter(|(bar, _)| (span.start_bar..span.end_bar).contains(bar))
        .map(|(_, value)| *value)
        .collect();
    let origin_beat = grid.bar_to_beat(inputs.mix.first_bar.min(span.start_bar));
    SectionProfile {
        span: span.clone(),
        start_secs: tempo_map.duration_secs_between(origin_beat, start_beat),
        loudness_lufs: energy.loudness_lufs(),
        loudness_change_lu: None,
        stereo_width: energy.stereo_width(),
        crest_db: energy.crest_db(),
        tone: section_tone(&energy),
        parts_playing,
        onsets_per_bar: onsets as f64 / span.bars().max(1) as f64,
        roughness: (!section_roughness.is_empty())
            .then(|| section_roughness.iter().sum::<f64>() / section_roughness.len() as f64),
        key: estimate_key(inputs.parts, start_beat, end_beat),
        levels,
        part_dynamics,
    }
}

fn band_index(center_hz: f32) -> Option<usize> {
    BAND_CENTERS_HZ.iter().position(|&c| c == center_hz)
}

fn section_tone(energy: &BarEnergy) -> Option<SectionTone> {
    let level = |hz: f32| band_index(hz).and_then(|band| energy.band_db(band));
    let reference = level(REFERENCE_BAND_HZ)?;
    let mean = |bands: &[f32]| -> Option<f64> {
        let values: Option<Vec<f64>> = bands.iter().map(|&hz| level(hz)).collect();
        values.map(|v| v.iter().sum::<f64>() / v.len() as f64)
    };
    let slope_points: Option<Vec<(f64, f64)>> = HF_SLOPE_BANDS_HZ
        .iter()
        .map(|&hz| level(hz).map(|db| (f64::from(hz).log2(), db)))
        .collect();
    Some(SectionTone {
        band_rel_db: BAND_CENTERS_HZ
            .iter()
            .enumerate()
            .filter_map(|(band, &hz)| energy.band_db(band).map(|db| (hz, db - reference)))
            .collect(),
        hf_slope_db_per_oct: least_squares_slope(&slope_points?),
        low_mid_excess_db: mean(&LOW_MID_BANDS_HZ)? - mean(&PRESENCE_BANDS_HZ)?,
        air_rel_db: level(AIR_BAND_HZ).unwrap_or(SILENCE_DB) - reference,
    })
}

fn least_squares_slope(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    let mean_x = points.iter().map(|(x, _)| x).sum::<f64>() / n;
    let mean_y = points.iter().map(|(_, y)| y).sum::<f64>() / n;
    let covariance: f64 = points
        .iter()
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    let variance: f64 = points.iter().map(|(x, _)| (x - mean_x).powi(2)).sum();
    if variance > 0.0 {
        covariance / variance
    } else {
        0.0
    }
}

fn part_summary(
    inputs: &ListeningInputs<'_>,
    index: usize,
    part: &PartNotes,
    spans: &[SectionSpan],
    patterns: &super::arrangement::BarPatterns,
    grid: &SongMeterGrid,
) -> PartSummary {
    let bars = bars_playing(part, inputs.mix.first_bar, inputs.mix.end_bar(), grid);
    let mut distinct: Vec<&Vec<(u16, i16, u16)>> = Vec::new();
    for &bar in &bars {
        if let Some(pattern) = patterns.bar(bar).and_then(|parts| parts.get(index))
            && !pattern.is_empty()
            && !distinct.contains(&pattern)
        {
            distinct.push(pattern);
        }
    }
    let pitched = part.role.is_pitched();
    let lowest = part.notes.iter().map(|n| n.midi).fold(f32::MAX, f32::min);
    let highest = part.notes.iter().map(|n| n.midi).fold(f32::MIN, f32::max);
    let has_notes = !part.notes.is_empty();
    let solo_energy = inputs
        .solos
        .get(index)
        .and_then(Option::as_ref)
        .and_then(|track| {
            let best_section = spans
                .iter()
                .filter(|sec| {
                    part.sounds_in(
                        grid.bar_to_beat(sec.start_bar),
                        grid.bar_to_beat(sec.end_bar),
                    ) && track.span(sec.start_bar, sec.end_bar).frames > 0
                })
                .max_by(|a, b| {
                    inputs
                        .mix
                        .span(a.start_bar, a.end_bar)
                        .loudness_lufs()
                        .total_cmp(&inputs.mix.span(b.start_bar, b.end_bar).loudness_lufs())
                });
            let energy = best_section.map_or_else(
                || track.span(track.first_bar, track.end_bar()),
                |sec| track.span(sec.start_bar, sec.end_bar),
            );
            (energy.frames > 0).then_some(energy)
        });
    PartSummary {
        id: part.id.clone(),
        role: part.role,
        module: part.module.clone(),
        notes: part.notes.len(),
        lowest: (pitched && has_notes).then(|| midi_to_note_name(f64::from(lowest))),
        highest: (pitched && has_notes).then(|| midi_to_note_name(f64::from(highest))),
        velocity_min: if has_notes {
            part.notes
                .iter()
                .map(|n| n.velocity)
                .fold(f32::MAX, f32::min)
        } else {
            0.0
        },
        velocity_max: part.notes.iter().map(|n| n.velocity).fold(0.0, f32::max),
        bars_playing: bars.len(),
        distinct_bar_patterns: distinct.len(),
        rendered: inputs.rests.get(index).is_some_and(Option::is_some),
        solo_lufs: solo_energy.map(|energy| energy.loudness_lufs()),
        solo_correlation: solo_energy.map(|energy| energy.stereo_correlation()),
    }
}

fn bar_summaries(
    inputs: &ListeningInputs<'_>,
    grid: &SongMeterGrid,
    roughness: &[(usize, f64)],
) -> Vec<BarSummary> {
    (inputs.mix.first_bar..inputs.mix.end_bar())
        .map(|bar| {
            let energy = inputs
                .mix
                .bar(bar)
                .copied()
                .unwrap_or_else(BarEnergy::default);
            let (start, end) = grid.bar_beat_span(bar);
            BarSummary {
                bar,
                loudness_lufs: energy.loudness_lufs(),
                stereo_width: energy.stereo_width(),
                parts_playing: inputs
                    .parts
                    .iter()
                    .filter(|part| part.sounds_in(start, end))
                    .count(),
                roughness: roughness.iter().find(|(b, _)| *b == bar).map(|(_, r)| *r),
            }
        })
        .collect()
}

fn part_bar_levels(inputs: &ListeningInputs<'_>, grid: &SongMeterGrid) -> Vec<Vec<Option<f64>>> {
    inputs
        .parts
        .iter()
        .zip(inputs.rests)
        .map(|(part, rest)| {
            (inputs.mix.first_bar..inputs.mix.end_bar())
                .map(|bar| {
                    let (start, end) = grid.bar_beat_span(bar);
                    let rest = rest.as_ref()?;
                    part.sounds_in(start, end)
                        .then(|| bar_ratio_db(inputs.mix, rest, bar))
                        .flatten()
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::listening::{
        findings::{FindingKind, ROUGH_VOICING_THRESHOLD, Severity},
        meter::silent_track,
        notes::extract_parts,
    };

    fn read_repo_example(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn reference_examples_emit_zero_continuity_or_warning_findings() {
        let example_names = [
            "velvet_hours_deep_house.tona",
            "copper_kettle_pluck_parade.tona",
            "marina_afterglow_synth_ballad.tona",
            "tidal_sequence_space_synth.tona",
            "baroque_nebula_space_synth.tona",
            "first_light_processional.tona",
            "quasar_fanfare_cosmic_synth.tona",
        ];
        for name in example_names {
            let source = read_repo_example(name);
            let compiled = crate::compile(&source);
            let unexpected: Vec<_> = compiled
                .diagnostics
                .iter()
                .filter(|d| d.code != Some(crate::types::DiagnosticCode::RemovedSpelling))
                .collect();
            assert!(
                unexpected.is_empty(),
                "{name} unexpected diagnostics: {unexpected:?}"
            );
            let graph = compiled.graph.expect("example compiles");
            let parts = extract_parts(&graph);
            let total_bars =
                SongMeterGrid::from_graph(&graph).total_bars_for_beats(graph.loop_length_beats);
            let mix = silent_track(0, total_bars);
            let rests = alloc::vec![None; parts.len()];
            let report = build_listening_report(&ListeningInputs {
                graph: &graph,
                parts: &parts,
                mix: &mix,
                rests: &rests,
                solos: &[],
            });
            let warnings: Vec<_> = report
                .findings
                .iter()
                .filter(|f| {
                    f.severity == Severity::Warning
                        && matches!(
                            f.kind,
                            FindingKind::HarmonyDropout | FindingKind::AbruptFilterJump
                        )
                })
                .collect();
            assert!(
                warnings.is_empty(),
                "{name} emitted unexpected continuity warnings: {warnings:?}"
            );
        }
    }

    #[test]
    fn eurodance_example_has_zero_clashes_and_clean_voicing_roughness() {
        let source = read_repo_example("every_heartbeat_tonight_eurodance.tona");
        let compiled = crate::compile(&source);
        let unexpected: Vec<_> = compiled
            .diagnostics
            .iter()
            .filter(|d| d.code != Some(crate::types::DiagnosticCode::RemovedSpelling))
            .collect();
        assert!(
            unexpected.is_empty(),
            "unexpected diagnostics: {unexpected:?}"
        );
        let graph = compiled.graph.expect("eurodance compiles");
        let parts = extract_parts(&graph);
        let total_bars =
            SongMeterGrid::from_graph(&graph).total_bars_for_beats(graph.loop_length_beats);
        let mix = silent_track(0, total_bars);
        let rests = alloc::vec![None; parts.len()];
        let report = build_listening_report(&ListeningInputs {
            graph: &graph,
            parts: &parts,
            mix: &mix,
            rests: &rests,
            solos: &[],
        });
        assert_eq!(report.sections.len(), 12);
        assert!(
            report.clashes.is_empty(),
            "unexpected held clashes: {:?}",
            report.clashes
        );
        assert!(
            report.repeated_sections.is_empty(),
            "unexpected repeated sections: {:?}",
            report.repeated_sections
        );
        for section in &report.sections {
            if let Some(roughness) = section.roughness {
                assert!(
                    roughness < ROUGH_VOICING_THRESHOLD,
                    "section {} roughness {roughness:.4} >= {ROUGH_VOICING_THRESHOLD}",
                    section.span.name
                );
            }
        }
    }
}
