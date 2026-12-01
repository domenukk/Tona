//! Markdown rendering of the listening report, laid out for a reader who cannot hear the song:
//! findings first, then the arc, then who is heard in each section.

use alloc::{format, string::String, vec::Vec};
use core::fmt::{Arguments, Write as _};

use super::{
    harmony::Clash,
    meter::SILENCE_DB,
    report::{ListeningReport, SectionProfile},
};
use crate::theory::midi_to_note_name;

/// Characters of the per-bar loudness strip, quiet to loud.
const LEVEL_GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Glyph for silent bars in the loudness strip.
const SILENT_GLYPH: char = '·';
/// Glyph marking a section boundary in the loudness strip.
const BOUNDARY_GLYPH: char = '|';
/// Loudness range (LU below the loudest bar) spread over the strip glyphs.
const STRIP_RANGE_LU: f64 = 24.0;
/// Clashes listed in the clash table.
const LISTED_CLASHES: usize = 12;
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Levels below this read as "absent" in tables.
const SILENT_TABLE_DB: f64 = SILENCE_DB + 1.0;

fn push_fmt_line(out: &mut String, args: Arguments<'_>) {
    match out.write_fmt(args) {
        Ok(()) => out.push('\n'),
        Err(err) => tracing::debug!(%err, "in-memory string formatting failed"),
    }
}

fn push_str_line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!(
        "{}:{:02}",
        total / SECONDS_PER_MINUTE as u64,
        total % SECONDS_PER_MINUTE as u64
    )
}

fn db(value: f64) -> String {
    if value <= SILENT_TABLE_DB {
        String::from("silent")
    } else {
        format!("{value:.1}")
    }
}

/// Renders the full report. `title` names the song, `files` lists written artefacts.
#[must_use]
pub fn format_listening_markdown(
    report: &ListeningReport,
    title: &str,
    files: &[String],
) -> String {
    let mut out = String::new();
    push_fmt_line(&mut out, format_args!("# Listening report: {title}\n"));
    push_fmt_line(
        &mut out,
        format_args!(
            "{:.0} BPM, bars {}-{} ({}), {} LUFS overall. Part levels come from one extra render per \
             part with that part muted: the level is what the part adds against everything else, in \
             its strongest octave band. Findings are prompts for listening, not a score.\n",
            report.bpm,
            report.first_bar + 1,
            report.end_bar,
            clock(report.duration_secs),
            db(report.loudness_lufs)
        ),
    );
    write_findings(&mut out, report);
    write_arc(&mut out, report);
    for section in &report.sections {
        write_section(&mut out, section);
    }
    write_parts(&mut out, report);
    write_clashes(&mut out, &report.clashes);
    if !files.is_empty() {
        push_str_line(&mut out, "## Files\n");
        for file in files {
            push_fmt_line(&mut out, format_args!("- `{file}`"));
        }
        out.push('\n');
    }
    out
}

fn write_findings(out: &mut String, report: &ListeningReport) {
    push_fmt_line(
        out,
        format_args!("## Findings ({})\n", report.findings.len()),
    );
    if report.findings.is_empty() {
        push_str_line(
            out,
            "Nothing stood out in the measurements. Listen anyway.\n",
        );
        return;
    }
    for (index, finding) in report.findings.iter().enumerate() {
        let place = finding.section.as_ref().map_or_else(
            || format!("bars {}-{}", finding.bars.0, finding.bars.1),
            |section| format!("{section} (bars {}-{})", finding.bars.0, finding.bars.1),
        );
        push_fmt_line(
            out,
            format_args!(
                "{}. **{} · {}** · {place}: {}. *Try:* {}.",
                index + 1,
                finding.severity.label(),
                finding.kind.label(),
                finding.detail,
                finding.advice
            ),
        );
    }
    out.push('\n');
}

fn loudness_strip(report: &ListeningReport) -> String {
    let loudest = report
        .bars
        .iter()
        .map(|bar| bar.loudness_lufs)
        .fold(SILENCE_DB, f64::max);
    let boundaries: Vec<usize> = report.sections.iter().map(|s| s.span.start_bar).collect();
    let mut strip = String::new();
    for bar in &report.bars {
        if bar.bar != report.first_bar && boundaries.contains(&bar.bar) {
            strip.push(BOUNDARY_GLYPH);
        }
        let below = loudest - bar.loudness_lufs;
        if bar.loudness_lufs <= SILENT_TABLE_DB || below >= STRIP_RANGE_LU {
            strip.push(SILENT_GLYPH);
        } else {
            let fraction = 1.0 - below / STRIP_RANGE_LU;
            let index = ((fraction * LEVEL_GLYPHS.len() as f64).ceil() as usize)
                .clamp(1, LEVEL_GLYPHS.len())
                - 1;
            strip.push(LEVEL_GLYPHS[index]);
        }
    }
    strip
}

fn write_arc(out: &mut String, report: &ListeningReport) {
    push_str_line(out, "## Arc\n");
    push_fmt_line(
        out,
        format_args!(
            "Loudness per bar (top glyph = loudest bar, `·` = {STRIP_RANGE_LU:.0} LU or more below, `|` = section start):\n"
        ),
    );
    push_fmt_line(out, format_args!("```\n{}\n```\n", loudness_strip(report)));
    push_str_line(
        out,
        "| section | bars | start | LUFS | change | width | crest dB | parts | onsets/bar | key | roughness |",
    );
    push_str_line(out, "|---|---|---|---|---|---|---|---|---|---|---|");
    for section in &report.sections {
        push_fmt_line(
            out,
            format_args!(
                "| {} | {}-{} | {} | {} | {} | {:.2} | {} | {} | {:.1} | {} | {} |",
                section.span.name,
                section.span.start_bar + 1,
                section.span.end_bar,
                clock(section.start_secs),
                db(section.loudness_lufs),
                section
                    .loudness_change_lu
                    .map_or_else(|| String::from("-"), |c| format!("{c:+.1}")),
                section.stereo_width,
                section
                    .crest_db
                    .map_or_else(|| String::from("-"), |c| format!("{c:.1}")),
                section.parts_playing.len(),
                section.onsets_per_bar,
                section
                    .key
                    .as_ref()
                    .map_or_else(|| String::from("-"), |k| k.name.clone()),
                section
                    .roughness
                    .map_or_else(|| String::from("-"), |r| format!("{r:.3}")),
            ),
        );
    }
    out.push('\n');
}

fn write_section(out: &mut String, section: &SectionProfile) {
    push_fmt_line(out, format_args!("## {}\n", section.span.label()));
    if let Some(tone) = &section.tone {
        let bands: Vec<String> = tone
            .band_rel_db
            .iter()
            .map(|(hz, rel)| format!("{hz}:{rel:+.1}"))
            .collect();
        push_fmt_line(
            out,
            format_args!(
                "Tone vs 1 kHz: {} | 1-8 kHz slope {:+.1} dB/oct | low-mid excess {:+.1} dB | air {:+.1} dB\n",
                bands.join(" "),
                tone.hf_slope_db_per_oct,
                tone.low_mid_excess_db,
                tone.air_rel_db
            ),
        );
    }
    if section.levels.is_empty() {
        push_fmt_line(
            out,
            format_args!("Parts playing: {}\n", section.parts_playing.join(", ")),
        );
        return;
    }
    push_str_line(
        out,
        "| part | role | bars | main band Hz | vs rest dB | heard as | mute drop LU | solo LUFS | solo corr |",
    );
    push_str_line(out, "|---|---|---|---|---|---|---|---|---|");
    for level in &section.levels {
        push_fmt_line(
            out,
            format_args!(
                "| {} | {} | {} | {} | {} | {} | {:.1} | {} | {} |",
                level.part,
                level.role.label(),
                level.bars_playing,
                level
                    .main_band_hz
                    .map_or_else(|| String::from("-"), |hz| format!("{hz}")),
                level
                    .main_ratio_db
                    .map_or_else(|| String::from("-"), |r| format!("{r:+.1}")),
                level.audibility.label(),
                level.loudness_share_lu,
                level.solo_lufs.map_or_else(|| String::from("-"), db),
                level
                    .solo_correlation
                    .map_or_else(|| String::from("-"), |c| format!("{c:+.2}")),
            ),
        );
    }
    out.push('\n');
}

fn write_parts(out: &mut String, report: &ListeningReport) {
    push_str_line(out, "## Parts\n");
    push_str_line(
        out,
        "| part | role | module | notes | range | velocity | bars | distinct bar patterns | solo LUFS | solo corr |",
    );
    push_str_line(out, "|---|---|---|---|---|---|---|---|---|---|");
    for part in &report.parts {
        let range = match (&part.lowest, &part.highest) {
            (Some(low), Some(high)) => format!("{low}-{high}"),
            _ => String::from("-"),
        };
        push_fmt_line(
            out,
            format_args!(
                "| {} | {} | {} | {} | {range} | {:.2}-{:.2} | {} | {} | {} | {} |",
                part.id,
                part.role.label(),
                part.module,
                part.notes,
                part.velocity_min,
                part.velocity_max,
                part.bars_playing,
                part.distinct_bar_patterns,
                part.solo_lufs.map_or_else(|| String::from("-"), db),
                part.solo_correlation
                    .map_or_else(|| String::from("-"), |c| format!("{c:+.2}")),
            ),
        );
    }
    out.push('\n');
}

fn write_clashes(out: &mut String, clashes: &[Clash]) {
    let mut ranked: Vec<&Clash> = clashes.iter().filter(|c| !c.voicing_rub).collect();
    if ranked.is_empty() {
        return;
    }
    ranked.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    push_fmt_line(
        out,
        format_args!(
            "## Held clashes ({} total, heaviest {})\n",
            ranked.len(),
            LISTED_CLASHES.min(ranked.len())
        ),
    );
    push_str_line(out, "| bar | parts | notes | interval | held beats |");
    push_str_line(out, "|---|---|---|---|---|");
    for clash in ranked.into_iter().take(LISTED_CLASHES) {
        push_fmt_line(
            out,
            format_args!(
                "| {} | {} / {} | {} / {} | {} | {:.2} |",
                clash.bar() + 1,
                clash.part_a,
                clash.part_b,
                midi_to_note_name(f64::from(clash.midi_a)),
                midi_to_note_name(f64::from(clash.midi_b)),
                clash.interval.label(),
                clash.overlap_beats
            ),
        );
    }
    out.push('\n');
}
