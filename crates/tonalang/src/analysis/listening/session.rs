//! Runs the renders behind a listening report and writes its files.
//!
//! One full-mix render plus one render per sounding part with that part muted. Mute-one renders
//! run on a small worker pool; each worker owns its engine, so renders never share state.

use alloc::{string::String, vec::Vec};
use core::convert::Infallible;
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

use super::{
    BarMeter, ListeningInputs, ListeningReport,
    arrangement::{SectionSpan, section_spans_with_grid},
    build_listening_report, charts, format_listening_markdown,
    meter::{BarEnergyTrack, SongMeterGrid},
    notes::{PartNotes, PartRole, extract_parts},
};
use crate::{
    render_output::{EncodedAudioSink, RenderOutputError},
    runtime::{
        AudioRuntime, offline_render::DEFAULT_OFFLINE_CHUNK_FRAMES,
        subsystems_and_video::MasterTempoMap,
    },
    stem_export::{build_isolated_track_graph, build_muted_track_graph},
    types::CompiledGraph,
};

/// Mute-one renders running at once (bounded so a report never saturates a shared host).
pub const MAX_PARALLEL_RENDERS: usize = 4;
/// Report file names inside the output directory.
pub const REPORT_JSON_FILE: &str = "listen_report.json";
pub const REPORT_MARKDOWN_FILE: &str = "listen_report.md";
pub const ARRANGEMENT_CHART_FILE: &str = "arrangement.png";
pub const SPECTRUM_CHART_FILE: &str = "spectrum.png";
/// Directory of per-section listening excerpts.
pub const SECTIONS_DIR: &str = "sections";
/// File extension of per-section listening excerpts (`"mp3"` with opt-in `mp3`, lossless `"flac"` by default).
#[cfg(feature = "mp3")]
const EXCERPT_EXTENSION: &str = "mp3";
/// File extension of per-section listening excerpts (lossless `"flac"` when opt-in `mp3` is disabled).
#[cfg(not(feature = "mp3"))]
const EXCERPT_EXTENSION: &str = "flac";
/// Default warm pre-roll in beats applied to mid-song section solos (`start_beat > 0`) so reverbs,
/// delays, compressors, sustained pads/clips, and prior automations converge before metering.
const DEFAULT_SOLO_WARM_TAIL_BEATS: f64 = 4.0;
const SLUG_SEPARATOR: char = '_';

/// What to analyse and where to write the result.
#[derive(Debug)]
pub struct ListenRequest<'a> {
    pub graph: &'a CompiledGraph,
    pub title: &'a str,
    pub sample_rate: f32,
    /// `(start_beat, end_beat, warm_tail_beats)`; `None` analyses the whole song.
    pub window: Option<(f64, f64, f64)>,
    pub out_dir: &'a Path,
}

/// The report and every file written for it.
#[derive(Debug)]
pub struct ListenOutcome {
    pub report: ListeningReport,
    pub files: Vec<PathBuf>,
}

/// Why a listening session failed.
#[derive(Debug)]
pub enum ListenError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Encode {
        path: PathBuf,
        source: RenderOutputError,
    },
    Serialize(serde_json::Error),
    Chart {
        path: PathBuf,
        message: String,
    },
    RenderWorkerPanicked,
}

impl fmt::Display for ListenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot write '{}': {source}", path.display()),
            Self::Encode { path, source } => {
                write!(f, "cannot encode '{}': {source}", path.display())
            }
            Self::Serialize(err) => write!(f, "cannot serialise the listening report: {err}"),
            Self::Chart { path, message } => {
                write!(f, "cannot draw '{}': {message}", path.display())
            }
            Self::RenderWorkerPanicked => write!(f, "a mute-one render worker panicked"),
        }
    }
}

impl std::error::Error for ListenError {}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ListenError + '_ {
    move |source| ListenError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Beat span and timing of the renders.
#[derive(Debug, Clone, Copy)]
struct RenderSpan {
    start_beat: f64,
    end_beat: f64,
    warm_tail_beats: f64,
    windowed: bool,
}

impl RenderSpan {
    fn new(graph: &CompiledGraph, window: Option<(f64, f64, f64)>) -> Self {
        window.map_or_else(
            || Self {
                start_beat: graph.entry_beat.max(0.0),
                end_beat: graph.loop_length_beats.max(graph.entry_beat),
                warm_tail_beats: 0.0,
                windowed: false,
            },
            |(start_beat, end_beat, warm_tail_beats)| Self {
                start_beat,
                end_beat: end_beat.max(start_beat),
                warm_tail_beats,
                windowed: true,
            },
        )
    }

    fn duration_secs(&self, tempo_map: &MasterTempoMap) -> f64 {
        tempo_map.duration_secs_between(self.start_beat, self.end_beat)
    }
}

type StereoChannels = (Vec<f32>, Vec<f32>);

/// Stereo audio of the full mix, kept for excerpts and the spectrum chart.
#[derive(Debug)]
pub struct MixAudio {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub sample_rate: f32,
    pub start_beat: f64,
    pub bpm: f64,
    pub tempo_map: MasterTempoMap,
}

impl MixAudio {
    /// Frame index of song beat `beat` (clamped to the render), integrating piecewise BPM curves.
    #[must_use]
    pub fn frame_at_beat(&self, beat: f64) -> usize {
        let seconds = if beat >= self.start_beat {
            self.tempo_map.duration_secs_between(self.start_beat, beat)
        } else {
            0.0
        };
        ((seconds * f64::from(self.sample_rate)).round().max(0.0) as usize).min(self.left.len())
    }
}

fn render(
    graph: CompiledGraph,
    grid: &SongMeterGrid,
    tempo_map: &MasterTempoMap,
    span: RenderSpan,
    sample_rate: f32,
    keep_audio: bool,
) -> (BarEnergyTrack, Option<StereoChannels>) {
    let bpm = graph.bpm;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);
    runtime.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    let mut meter = BarMeter::from_grid_and_tempo(
        sample_rate,
        bpm,
        span.start_beat,
        grid.clone(),
        tempo_map.clone(),
    );
    if span.windowed {
        let (left, right) =
            runtime.render_offline_window(span.start_beat, span.end_beat, span.warm_tail_beats);
        meter.push(&left, &right);
        return (meter.finish(), keep_audio.then_some((left, right)));
    }
    let mut kept: Option<(Vec<f32>, Vec<f32>)> = keep_audio.then(|| (Vec::new(), Vec::new()));
    let streamed = runtime.render_offline_streaming(
        span.duration_secs(tempo_map) as f32,
        DEFAULT_OFFLINE_CHUNK_FRAMES,
        |left, right| {
            meter.push(left, right);
            if let Some((kept_left, kept_right)) = kept.as_mut() {
                kept_left.extend_from_slice(left);
                kept_right.extend_from_slice(right);
            }
            Ok::<(), Infallible>(())
        },
    );
    if let Err(never) = streamed {
        match never {}
    }
    (meter.finish(), kept)
}

/// Renders the song once per part that sounds in the span, with that part muted.
fn render_mute_one(
    graph: &CompiledGraph,
    grid: &SongMeterGrid,
    tempo_map: &MasterTempoMap,
    parts: &[PartNotes],
    span: RenderSpan,
    sample_rate: f32,
) -> Result<Vec<Option<BarEnergyTrack>>, ListenError> {
    let jobs: Vec<usize> = (0..parts.len())
        .filter(|&index| parts[index].sounds_in(span.start_beat, span.end_beat))
        .collect();
    let results: Mutex<Vec<Option<BarEnergyTrack>>> = Mutex::new(alloc::vec![None; parts.len()]);
    let next_job = AtomicUsize::new(0);
    let workers = MAX_PARALLEL_RENDERS.min(jobs.len()).max(1);
    let outcome = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let job = next_job.fetch_add(1, Ordering::Relaxed);
                        let Some(&part_index) = jobs.get(job) else {
                            break;
                        };
                        let part = &parts[part_index];
                        let started = Instant::now();
                        let muted = build_muted_track_graph(graph, &part.id);
                        let (track, _) = render(muted, grid, tempo_map, span, sample_rate, false);
                        println!(
                            "  mute-one {}/{}: {} ({:.1} s)",
                            job + 1,
                            jobs.len(),
                            part.id,
                            started.elapsed().as_secs_f64()
                        );
                        match results.lock() {
                            Ok(mut slots) => slots[part_index] = Some(track),
                            Err(poisoned) => poisoned.into_inner()[part_index] = Some(track),
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(thread::ScopedJoinHandle::join)
            .collect::<Vec<_>>()
    });
    if outcome.iter().any(Result::is_err) {
        return Err(ListenError::RenderWorkerPanicked);
    }
    Ok(match results.into_inner() {
        Ok(slots) => slots,
        Err(poisoned) => poisoned.into_inner(),
    })
}

fn solo_span_for_part(
    part: &PartNotes,
    spans: &[SectionSpan],
    grid: &SongMeterGrid,
    mix: &BarEnergyTrack,
    span: RenderSpan,
) -> Option<RenderSpan> {
    let playing_sections: Vec<&SectionSpan> = spans
        .iter()
        .filter(|sec| {
            part.sounds_in(
                grid.bar_to_beat(sec.start_bar),
                grid.bar_to_beat(sec.end_bar),
            )
        })
        .collect();
    if playing_sections.is_empty() {
        return None;
    }
    if part.role == PartRole::Melody {
        let last_end_bar = playing_sections.iter().map(|sec| sec.end_bar).max()?;
        let last_end_beat = grid.bar_to_beat(last_end_bar).min(span.end_beat);
        if span.windowed {
            let first_start_bar = playing_sections.iter().map(|sec| sec.start_bar).min()?;
            let start_beat = grid.bar_to_beat(first_start_bar).max(span.start_beat);
            let warm_tail_beats = if start_beat > 0.0 {
                span.warm_tail_beats.max(DEFAULT_SOLO_WARM_TAIL_BEATS)
            } else {
                0.0
            };
            return Some(RenderSpan {
                start_beat,
                end_beat: last_end_beat.max(start_beat),
                warm_tail_beats,
                windowed: true,
            });
        }
        return Some(RenderSpan {
            start_beat: span.start_beat,
            end_beat: last_end_beat.max(span.start_beat),
            warm_tail_beats: 0.0,
            windowed: false,
        });
    }
    let best_section = playing_sections.into_iter().max_by(|a, b| {
        mix.span(a.start_bar, a.end_bar)
            .loudness_lufs()
            .total_cmp(&mix.span(b.start_bar, b.end_bar).loudness_lufs())
    })?;
    let start_beat = grid.bar_to_beat(best_section.start_bar);
    let end_beat = grid.bar_to_beat(best_section.end_bar);
    let warm_tail_beats = if start_beat > 0.0 {
        span.warm_tail_beats.max(DEFAULT_SOLO_WARM_TAIL_BEATS)
    } else {
        0.0
    };
    Some(RenderSpan {
        start_beat,
        end_beat,
        warm_tail_beats,
        windowed: start_beat > 0.0 || span.windowed,
    })
}

/// Renders each sounding part in isolation for solo LUFS and L/R correlation.
///
/// `PartRole::Melody` parts render once across their active song span so every section where they
/// play receives per-section `solo_lufs` / `solo_correlation` from `BarEnergyTrack` bar windows;
/// non-melody parts render only their loudest mix section to keep solo render cost bounded.
fn render_part_solos(
    graph: &CompiledGraph,
    grid: &SongMeterGrid,
    tempo_map: &MasterTempoMap,
    parts: &[PartNotes],
    mix: &BarEnergyTrack,
    span: RenderSpan,
    sample_rate: f32,
) -> Result<Vec<Option<BarEnergyTrack>>, ListenError> {
    let spans = section_spans_with_grid(graph, grid, mix.first_bar, mix.end_bar());
    let jobs: Vec<(usize, RenderSpan)> = (0..parts.len())
        .filter_map(|part_index| {
            let solo_span = solo_span_for_part(&parts[part_index], &spans, grid, mix, span)?;
            Some((part_index, solo_span))
        })
        .collect();
    let results: Mutex<Vec<Option<BarEnergyTrack>>> = Mutex::new(alloc::vec![None; parts.len()]);
    let next_job = AtomicUsize::new(0);
    let workers = MAX_PARALLEL_RENDERS.min(jobs.len()).max(1);
    let outcome = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let job = next_job.fetch_add(1, Ordering::Relaxed);
                        let Some(&(part_index, solo_span)) = jobs.get(job) else {
                            break;
                        };
                        let part = &parts[part_index];
                        let started = Instant::now();
                        let isolated =
                            build_isolated_track_graph(graph, core::slice::from_ref(&part.id));
                        let (track, _) =
                            render(isolated, grid, tempo_map, solo_span, sample_rate, false);
                        println!(
                            "  solo {}/{}: {} ({:.1} s)",
                            job + 1,
                            jobs.len(),
                            part.id,
                            started.elapsed().as_secs_f64()
                        );
                        match results.lock() {
                            Ok(mut slots) => slots[part_index] = Some(track),
                            Err(poisoned) => poisoned.into_inner()[part_index] = Some(track),
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(thread::ScopedJoinHandle::join)
            .collect::<Vec<_>>()
    });
    if outcome.iter().any(Result::is_err) {
        return Err(ListenError::RenderWorkerPanicked);
    }
    Ok(match results.into_inner() {
        Ok(slots) => slots,
        Err(poisoned) => poisoned.into_inner(),
    })
}

/// File-name slug of a section name (`Pre-Chorus 1` -> `pre_chorus_1`).
#[must_use]
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with(SLUG_SEPARATOR) && !slug.is_empty() {
            slug.push(SLUG_SEPARATOR);
        }
    }
    slug.trim_end_matches(SLUG_SEPARATOR).into()
}

fn write_excerpts(
    report: &ListeningReport,
    grid: &SongMeterGrid,
    audio: &MixAudio,
    out_dir: &Path,
) -> Result<Vec<PathBuf>, ListenError> {
    let dir = out_dir.join(SECTIONS_DIR);
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    let mut files = Vec::new();
    for (index, section) in report.sections.iter().enumerate() {
        let start = audio.frame_at_beat(grid.bar_to_beat(section.span.start_bar));
        let end = audio.frame_at_beat(grid.bar_to_beat(section.span.end_bar));
        if end <= start {
            continue;
        }
        let path = dir.join(alloc::format!(
            "{:02}_{}.{EXCERPT_EXTENSION}",
            index + 1,
            slug(&section.span.name)
        ));
        let encode_error = |source| ListenError::Encode {
            path: path.clone(),
            source,
        };
        let mut sink =
            EncodedAudioSink::create(&path, audio.sample_rate as u32).map_err(encode_error)?;
        sink.write_stereo(&audio.left[start..end], &audio.right[start..end])
            .map_err(encode_error)?;
        sink.finalize().map_err(encode_error)?;
        files.push(path);
    }
    Ok(files)
}

fn write_text(path: &Path, text: &str) -> Result<(), ListenError> {
    fs::write(path, text).map_err(io_error(path))
}

/// Renders, measures and writes the listening report for `request`.
///
/// # Errors
///
/// Fails when an output file cannot be written or encoded, or a render worker panics.
pub fn run_listening_session(request: &ListenRequest<'_>) -> Result<ListenOutcome, ListenError> {
    fs::create_dir_all(request.out_dir).map_err(io_error(request.out_dir))?;
    let graph = request.graph;
    let grid = SongMeterGrid::from_graph(graph);
    let tempo_map = MasterTempoMap::from_graph(graph);
    let parts = extract_parts(graph);
    let span = RenderSpan::new(graph, request.window);
    let started = Instant::now();
    let (mix, kept) = render(
        graph.clone(),
        &grid,
        &tempo_map,
        span,
        request.sample_rate,
        true,
    );
    println!(
        "  full mix: {:.1} s of audio in {:.1} s",
        span.duration_secs(&tempo_map),
        started.elapsed().as_secs_f64()
    );
    let rests = render_mute_one(graph, &grid, &tempo_map, &parts, span, request.sample_rate)?;
    let solos = render_part_solos(
        graph,
        &grid,
        &tempo_map,
        &parts,
        &mix,
        span,
        request.sample_rate,
    )?;
    let report = build_listening_report(&ListeningInputs {
        graph,
        parts: &parts,
        mix: &mix,
        rests: &rests,
        solos: &solos,
    });

    let (left, right) = kept.unwrap_or_else(|| (Vec::new(), Vec::new()));
    let audio = MixAudio {
        left,
        right,
        sample_rate: request.sample_rate,
        start_beat: span.start_beat,
        bpm: graph.bpm,
        tempo_map,
    };
    let mut files = write_excerpts(&report, &grid, &audio, request.out_dir)?;
    let arrangement_path = request.out_dir.join(ARRANGEMENT_CHART_FILE);
    charts::write_arrangement_chart(&report, &arrangement_path)?;
    files.push(arrangement_path);
    let spectrum_path = request.out_dir.join(SPECTRUM_CHART_FILE);
    charts::write_spectrum_chart_with_grid(&report, &audio, &grid, &spectrum_path)?;
    files.push(spectrum_path);

    let json_path = request.out_dir.join(REPORT_JSON_FILE);
    let markdown_path = request.out_dir.join(REPORT_MARKDOWN_FILE);
    files.push(json_path.clone());
    files.push(markdown_path.clone());
    let listed: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
    write_text(
        &json_path,
        &serde_json::to_string_pretty(&report).map_err(ListenError::Serialize)?,
    )?;
    write_text(
        &markdown_path,
        &format_listening_markdown(&report, request.title, &listed),
    )?;
    Ok(ListenOutcome { report, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_names_become_file_slugs() {
        assert_eq!(slug("Pre-Chorus 1"), "pre_chorus_1");
        assert_eq!(slug("  Big  Drop!! "), "big_drop");
        assert_eq!(slug("Outro"), "outro");
    }
}
