//! Video track timelines, crossfaded scenes, shader functions, and clip schedules (`SPEC.md` §15).

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};
use serde::{Deserialize, Serialize};

use super::video_shader::{build_shader_env_from_ast, compile_schedule_shaders_and_wire_stems};
use crate::{
    ast::{
        Expression, Program, SongBlock, SongClipContent, SongClipProp, SongDuration, SongRow,
        Statement,
    },
    types::{AudioNodeConfig, CompiledGraph, ScheduledEvent},
};

/// Crossfade and morph transition style between video scenes (`SPEC.md` §15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoTransitionStyle {
    Crossfade,
    Portal,
    Wipe,
    Dissolve,
    Vortex,
    Shockwave,
    LumaBurn,
}

impl VideoTransitionStyle {
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        let clean = tag.trim().trim_start_matches('#').to_ascii_lowercase();
        match clean.as_str() {
            "crossfade" | "blend" | "smooth" | "auto" | "default" => Some(Self::Crossfade),
            "portal" | "iris" | "singularity" | "wormhole" => Some(Self::Portal),
            "wipe" | "slide" => Some(Self::Wipe),
            "dissolve" => Some(Self::Dissolve),
            "vortex" | "spiral" | "twist" | "swirl" => Some(Self::Vortex),
            "shockwave" | "wave" | "ripple" | "ring" => Some(Self::Shockwave),
            "luma_burn" | "luma" | "burn" | "plasma_melt" | "melt" => Some(Self::LumaBurn),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Crossfade => "crossfade",
            Self::Portal => "portal",
            Self::Wipe => "wipe",
            Self::Dissolve => "dissolve",
            Self::Vortex => "vortex",
            Self::Shockwave => "shockwave",
            Self::LumaBurn => "luma_burn",
        }
    }
}

/// Source of visual content for a video timeline entry (`SPEC.md` §15).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum VideoSceneSource {
    /// Built-in scene tag (e.g. `#plasma_aurora`, `#minimal_spline`).
    BuiltinScene(String),
    /// User shader function name (e.g. `rings`, `tunnel`).
    ShaderFunction(String),
    /// Video clip file path (e.g. `"clips/city_loop.mp4"`).
    VideoClip(String),
}

impl VideoSceneSource {
    #[must_use]
    pub const fn display_name(&self) -> &str {
        match self {
            Self::BuiltinScene(s) | Self::ShaderFunction(s) | Self::VideoClip(s) => s.as_str(),
        }
    }

    #[must_use]
    pub const fn type_str(&self) -> &'static str {
        match self {
            Self::BuiltinScene(_) => "builtin",
            Self::ShaderFunction(_) => "shader",
            Self::VideoClip(_) => "clip",
        }
    }

    #[must_use]
    pub const fn is_builtin(&self) -> bool {
        matches!(self, Self::BuiltinScene(_))
    }

    #[must_use]
    pub const fn is_shader(&self) -> bool {
        matches!(self, Self::ShaderFunction(_))
    }

    #[must_use]
    pub const fn is_clip(&self) -> bool {
        matches!(self, Self::VideoClip(_))
    }
}

/// A scheduled scene, shader, or clip on a video track timeline (`SPEC.md` §15).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoTimelineEntry {
    pub track: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub source: VideoSceneSource,
    pub fade_in_beats: f64,
    pub transition: VideoTransitionStyle,
}

impl VideoTimelineEntry {
    #[must_use]
    pub fn end_beat(&self) -> f64 {
        self.start_beat + self.duration_beats
    }
}

/// Active visual scene evaluated at an instantaneous beat or time position (`SPEC.md` §15).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveVideoScene {
    /// Currently incoming / dominant scene source.
    pub current_source: VideoSceneSource,
    /// Outgoing scene source if currently in a crossfade transition.
    pub previous_source: Option<VideoSceneSource>,
    /// Transition blend weight: 0.0 at transition start -> 1.0 when fully faded in.
    pub blend_weight: f32,
    /// Active transition style.
    pub transition: VideoTransitionStyle,
}

/// Authoritative schedule of all video timeline events on a `VideoOut` track (`SPEC.md` §15).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoTrackSchedule {
    pub track: String,
    pub entries: Vec<VideoTimelineEntry>,
}

impl VideoTrackSchedule {
    #[must_use]
    pub fn new(track: impl Into<String>) -> Self {
        Self {
            track: track.into(),
            entries: Vec::new(),
        }
    }

    pub fn add_entry(&mut self, entry: VideoTimelineEntry) {
        self.entries.push(entry);
        self.sort_entries();
    }

    pub fn sort_entries(&mut self) {
        self.entries.sort_by(|a, b| {
            a.start_beat
                .partial_cmp(&b.start_beat)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
    }

    #[must_use]
    pub fn evaluate_at_beat(&self, beat: f64) -> Option<ActiveVideoScene> {
        if self.entries.is_empty() {
            return None;
        }

        let mut candidate_idx = None;
        for (i, entry) in self.entries.iter().enumerate() {
            if beat >= entry.start_beat - 1e-6 {
                candidate_idx = Some(i);
            } else {
                break;
            }
        }

        let idx = candidate_idx?;
        let current = &self.entries[idx];
        if beat >= current.end_beat() - 1e-6 && idx + 1 == self.entries.len() {
            // Past the end of the last entry: clamp to the end of the last scene
        } else if beat >= current.end_beat() - 1e-6 {
            // Inside a rest or unassigned gap between entries
            return None;
        }

        let elapsed = (beat - current.start_beat).max(0.0);
        if current.fade_in_beats > 1e-6 && elapsed < current.fade_in_beats {
            let t = (elapsed / current.fade_in_beats).clamp(0.0, 1.0) as f32;
            let prev = if idx > 0 {
                Some(self.entries[idx - 1].source.clone())
            } else {
                None
            };
            Some(ActiveVideoScene {
                current_source: current.source.clone(),
                previous_source: prev,
                blend_weight: t,
                transition: current.transition,
            })
        } else {
            Some(ActiveVideoScene {
                current_source: current.source.clone(),
                previous_source: None,
                blend_weight: 1.0_f32,
                transition: current.transition,
            })
        }
    }

    #[must_use]
    pub fn evaluate_at_time(&self, time_seconds: f64, bpm: f64) -> Option<ActiveVideoScene> {
        let valid_bpm = if bpm > 0.0 { bpm } else { 120.0 };
        let beat = time_seconds * (valid_bpm / 60.0);
        self.evaluate_at_beat(beat)
    }

    #[must_use]
    pub fn from_compiled_graph(graph: &CompiledGraph, track: &str) -> Option<Self> {
        let node = graph.nodes.get(track)?;
        let val = node.params.get("video_schedule")?;
        match serde_json::from_value(val.clone()) {
            Ok(schedule) => Some(schedule),
            Err(err) => {
                tracing::warn!(track = %track, error = %err, "Failed to deserialize VideoTrackSchedule from compiled graph");
                None
            }
        }
    }
}

/// Returns true if `s` names an audio or video file with a video container extension.
#[must_use]
pub fn is_video_clip_path(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let path = std::path::Path::new(&lower);
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && matches!(ext, "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v")
    {
        return true;
    }
    lower.starts_with("clips/") || lower.starts_with("video/") || lower.starts_with("assets/video/")
}

/// Returns true if `s` is one of the 19 standard built-in visual scenes (`SPEC.md` §15).
#[must_use]
pub fn is_builtin_scene(s: &str) -> bool {
    let clean = s.trim().trim_start_matches('#').to_ascii_lowercase();
    matches!(
        clean.as_str(),
        "cyberpunk_spectrum"
            | "cyberpunk"
            | "spectrum_default"
            | "cyberpunk_default"
            | "bars"
            | "studio_meters"
            | "studio"
            | "meters"
            | "waterfall"
            | "spectrogram"
            | "analyzer"
            | "lissajous_oscilloscope"
            | "lissajous"
            | "oscilloscope"
            | "vector"
            | "xy"
            | "crt"
            | "neon_tunnel"
            | "tunnel"
            | "warp_tunnel"
            | "hyper_tunnel"
            | "cyber_tunnel"
            | "warp"
            | "fractal_mandala"
            | "mandala"
            | "fractal"
            | "kaleidoscope"
            | "kleinian"
            | "mandelbulb"
            | "crystal"
            | "plasma_aurora"
            | "aurora"
            | "plasma"
            | "nebula"
            | "ferrofluid"
            | "metaballs"
            | "radial_harmonics"
            | "radial"
            | "polar_harmonics"
            | "circular"
            | "rings"
            | "harmonic_ring"
            | "chladni_cymatics"
            | "cymatics"
            | "chladni"
            | "nodal"
            | "standing_wave"
            | "resonator"
            | "synthwave_canyon"
            | "canyon"
            | "synthwave"
            | "wireframe_canyon"
            | "mountains"
            | "valley"
            | "voronoi_caustics"
            | "voronoi"
            | "caustics"
            | "cells"
            | "bioluminescent"
            | "cellular"
            | "reef"
            | "quantum_attractor"
            | "quantum"
            | "attractor"
            | "lorenz"
            | "orbitals"
            | "strange_attractor"
            | "blackhole_gravitational"
            | "blackhole"
            | "black_hole"
            | "gravitational"
            | "singularity"
            | "gargantua"
            | "event_horizon"
            | "accretion"
            | "cyber_city_rain"
            | "cyber_city"
            | "city_rain"
            | "neon_city"
            | "tokyo_rain"
            | "skyline"
            | "metropolis"
            | "crystal_cavern"
            | "cavern"
            | "amethyst"
            | "crystal_cave"
            | "geode"
            | "crystals"
            | "solar_eclipse"
            | "eclipse"
            | "corona"
            | "solar_corona"
            | "diamond_ring"
            | "totality"
            | "lotus_zen_garden"
            | "lotus"
            | "zen_garden"
            | "zen"
            | "sacred_lotus"
            | "water_lily"
            | "pond"
            | "celestial_magnetosphere"
            | "itunes_magnetosphere"
            | "magnetosphere"
            | "itunes"
            | "cosmos"
            | "space_ribbon"
            | "celestial"
            | "minimal_spline"
            | "minimal_curve"
            | "minimal"
            | "spline"
            | "black_curve"
            | "curve"
            | "op1"
            | "braun"
            | "monochrome_curve"
            | "clean_curve"
            | "custom"
            | "custom_shader"
            | "user"
            | "user_shader"
    )
}

/// Parses a string representation into a strongly typed `VideoSceneSource`.
#[must_use]
pub fn parse_video_scene_source(raw: &str) -> VideoSceneSource {
    let trimmed = raw.trim();
    let clean = trimmed.trim_matches('"').trim_matches('\'');
    if is_video_clip_path(clean) {
        VideoSceneSource::VideoClip(clean.to_string())
    } else if clean.starts_with('#') {
        VideoSceneSource::BuiltinScene(clean.to_string())
    } else {
        VideoSceneSource::ShaderFunction(clean.to_string())
    }
}

/// Converts a `SongDuration` to beats using the provided meter and tempo hints.
#[must_use]
fn duration_to_beats(d: &SongDuration, bpb: f64, bpm: f64) -> f64 {
    match d.unit.to_ascii_lowercase().as_str() {
        "bar" | "bars" => d.value * bpb,
        "ms" => (d.value / 1000.0) * (bpm / 60.0),
        "s" | "sec" | "secs" => d.value * (bpm / 60.0),
        _ => d.value,
    }
}

/// Extracts video timeline entries declared inside `song { }` timeline blocks.
#[must_use]
pub fn extract_video_entries_from_song_block(
    song: &SongBlock,
    bpb: f64,
    bpm: f64,
    total_song_beats: f64,
    video_tracks: &HashSet<String>,
) -> HashMap<String, Vec<VideoTimelineEntry>> {
    let mut entries_by_track: HashMap<String, Vec<VideoTimelineEntry>> = HashMap::new();

    for row in &song.rows {
        let SongRow::Track(trk) = row else {
            continue;
        };

        let is_video = video_tracks.contains(&trk.track)
            || trk.track == "visuals"
            || trk.track == "video"
            || trk.track == "scene"
            || matches!(trk.content, SongClipContent::SceneTag(_))
            || trk.props.iter().any(|p| {
                matches!(&p.prop, SongClipProp::Custom { key, .. } if key == "transition" || key == "transition_mode")
            });

        if !is_video {
            continue;
        }

        let start_beat = trk.pos.to_beats(bpb);
        let fade_in_beats = trk
            .fade_in()
            .map_or(0.0, |(d, _)| duration_to_beats(d, bpb, bpm));

        let mut transition = VideoTransitionStyle::Crossfade;
        for prop_entry in &trk.props {
            if let SongClipProp::Custom { key, val } = &prop_entry.prop
                && matches!(
                    key.to_ascii_lowercase().as_str(),
                    "transition" | "transition_mode" | "morph_style"
                )
                && let Some(trans) = VideoTransitionStyle::from_tag(val)
            {
                transition = trans;
            }
        }
        if let Some((_, Some(curve))) = trk.fade_in()
            && let Some(trans) = VideoTransitionStyle::from_tag(curve)
        {
            transition = trans;
        }

        let source = match &trk.content {
            SongClipContent::SceneTag(tag) => VideoSceneSource::BuiltinScene(tag.clone()),
            SongClipContent::AudioFile(path) => parse_video_scene_source(path),
            SongClipContent::SectionRef(name) | SongClipContent::PatternOrFn(name) => {
                parse_video_scene_source(name)
            }
            SongClipContent::Rest => continue,
        };

        let explicit_dur = trk.dur().map(|d| duration_to_beats(d, bpb, bpm));
        entries_by_track
            .entry(trk.track.clone())
            .or_default()
            .push(VideoTimelineEntry {
                track: trk.track.clone(),
                start_beat,
                duration_beats: explicit_dur.unwrap_or(0.0),
                source,
                fade_in_beats,
                transition,
            });
    }

    for entries in entries_by_track.values_mut() {
        entries.sort_by(|a, b| {
            a.start_beat
                .partial_cmp(&b.start_beat)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        let len = entries.len();
        for i in 0..len {
            if entries[i].duration_beats <= 1e-6 {
                let next_start = if i + 1 < len {
                    entries[i + 1].start_beat
                } else {
                    total_song_beats.max(entries[i].start_beat + 4.0 * bpb)
                };
                entries[i].duration_beats = (next_start - entries[i].start_beat).max(bpb);
            }
        }
    }

    entries_by_track
}

/// Helper that inspects a block expression and returns an optional video scene source.
fn inspect_statement_for_video(
    stmt: &Statement,
    next_stmt: Option<&Statement>,
    track_name: &str,
) -> Option<VideoSceneSource> {
    match stmt {
        Statement::ExpressionStatement { expression, .. } => match expression {
            Expression::Identifier { name, .. } if name == track_name || name == "visuals" => {
                if let Some(Statement::ExpressionStatement {
                    expression: next_expr,
                    ..
                }) = next_stmt
                {
                    match next_expr {
                        Expression::SymbolTag { tag, .. } => {
                            Some(VideoSceneSource::BuiltinScene(tag.clone()))
                        }
                        Expression::Identifier { name: sname, .. } => {
                            Some(parse_video_scene_source(sname))
                        }
                        Expression::StringLiteral { value, .. } => {
                            Some(parse_video_scene_source(value))
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
            Expression::MethodCall {
                object,
                method,
                args,
                ..
            } if method == "play"
                || method == "scene"
                || method == "preset"
                || method == "palette" =>
            {
                let obj_name = match &**object {
                    Expression::Identifier { name, .. } => name.as_str(),
                    _ => "",
                };
                if obj_name == track_name || obj_name == "visuals" {
                    match args.first() {
                        Some(Expression::StringLiteral { value, .. }) => {
                            Some(parse_video_scene_source(value))
                        }
                        Some(Expression::SymbolTag { tag, .. }) => {
                            Some(VideoSceneSource::BuiltinScene(tag.clone()))
                        }
                        Some(Expression::Identifier { name, .. }) => {
                            Some(parse_video_scene_source(name))
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
            Expression::FunctionCall { callee, args, .. }
                if callee == track_name || callee == "visuals" =>
            {
                match args.first() {
                    Some(Expression::StringLiteral { value, .. }) => {
                        Some(parse_video_scene_source(value))
                    }
                    Some(Expression::SymbolTag { tag, .. }) => {
                        Some(VideoSceneSource::BuiltinScene(tag.clone()))
                    }
                    Some(Expression::Identifier { name, .. }) => {
                        Some(parse_video_scene_source(name))
                    }
                    _ => None,
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// Extracts video timeline entries declared inside sequential sections (`SPEC.md` §15).
#[must_use]
pub fn extract_video_entries_from_sections(
    recorded_sections: &HashMap<String, (f64, f64)>,
    section_bodies: &HashMap<String, Expression>,
    video_tracks: &HashSet<String>,
) -> HashMap<String, Vec<VideoTimelineEntry>> {
    let mut entries_by_track: HashMap<String, Vec<VideoTimelineEntry>> = HashMap::new();
    let mut sorted_sections: Vec<_> = recorded_sections.iter().collect();
    sorted_sections.sort_by(|a, b| {
        a.1.0
            .partial_cmp(&b.1.0)
            .unwrap_or(core::cmp::Ordering::Equal)
    });

    for (sec_name, &(start_beat, dur_beats)) in sorted_sections {
        let clean_sec = sec_name
            .trim_start_matches('#')
            .trim_start_matches(':')
            .to_ascii_lowercase();
        let Some(body_expr) = section_bodies.get(&clean_sec) else {
            continue;
        };
        for (trk, src) in extract_sources_from_body(body_expr, video_tracks) {
            entries_by_track
                .entry(trk.clone())
                .or_default()
                .push(VideoTimelineEntry {
                    track: trk,
                    start_beat,
                    duration_beats: dur_beats,
                    source: src,
                    fade_in_beats: 0.0,
                    transition: VideoTransitionStyle::Crossfade,
                });
        }
    }

    entries_by_track
}

fn extract_sources_from_body(
    body_expr: &Expression,
    video_tracks: &HashSet<String>,
) -> Vec<(String, VideoSceneSource)> {
    let statements = match body_expr {
        Expression::Block { statements, .. } => statements.as_slice(),
        Expression::Lambda { body, .. } => match &**body {
            Expression::Block { statements, .. } => statements.as_slice(),
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for (i, stmt) in statements.iter().enumerate() {
        let next_stmt = statements.get(i + 1);
        for trk in video_tracks {
            if let Some(src) = inspect_statement_for_video(stmt, next_stmt, trk) {
                out.push((trk.clone(), src));
            }
        }
        if !video_tracks.contains("visuals")
            && let Some(src) = inspect_statement_for_video(stmt, next_stmt, "visuals")
        {
            out.push(("visuals".to_string(), src));
        }
    }
    out
}

fn collect_section_metadata(
    ast: &Program,
    evaluator: &crate::evaluator::Evaluator,
    bpb: f64,
) -> (HashMap<String, String>, HashMap<String, f64>) {
    let mut inherits = HashMap::new();
    let mut durations: HashMap<String, f64> = evaluator
        .recorded_sections
        .iter()
        .map(|(k, &(_, d))| (k.trim_start_matches(['#', ':']).to_ascii_lowercase(), d))
        .collect();

    for stmt in &ast.body {
        let Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                },
            ..
        } = stmt
        else {
            continue;
        };
        if callee != "section"
            && !crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str())
        {
            continue;
        }
        let sec_name_opt = match args.first() {
            Some(Expression::StringLiteral { value, .. }) => Some(value.as_str()),
            Some(Expression::SymbolTag { tag, .. }) => Some(tag.as_str()),
            Some(Expression::Identifier { name, .. }) => Some(name.as_str()),
            _ => (callee != "section").then_some(callee.as_str()),
        };
        let Some(raw_sec) = sec_name_opt else {
            continue;
        };
        let clean_sec = raw_sec.trim_start_matches(['#', ':']).to_ascii_lowercase();
        if let Some(na) = named_args
            && let Some(inh_expr) = na.get("inherit")
        {
            let base_raw = match inh_expr {
                Expression::StringLiteral { value, .. } => value.as_str(),
                Expression::SymbolTag { tag, .. } => tag.as_str(),
                Expression::Identifier { name, .. } => name.as_str(),
                _ => "",
            };
            let clean_base = base_raw.trim_start_matches(['#', ':']).to_ascii_lowercase();
            if !clean_base.is_empty() {
                inherits.insert(clean_sec.clone(), clean_base);
            }
        }
        if let Some(Expression::NumberLiteral { value, unit, .. }) = args.get(1) {
            let dur_b = match unit.as_deref() {
                Some("bar" | "bars") => *value * bpb,
                _ => *value,
            };
            if dur_b > 0.0 {
                durations.insert(clean_sec, dur_b);
            }
        }
    }
    (inherits, durations)
}

fn resolve_section_video_map(
    sec_name: &str,
    section_bodies: &HashMap<String, Expression>,
    inherits: &HashMap<String, String>,
    video_tracks: &HashSet<String>,
    depth: usize,
) -> HashMap<String, VideoSceneSource> {
    if depth > 8 {
        return HashMap::new();
    }
    let clean = sec_name.trim_start_matches(['#', ':']).to_ascii_lowercase();
    let mut map = if let Some(base) = inherits.get(&clean) {
        resolve_section_video_map(base, section_bodies, inherits, video_tracks, depth + 1)
    } else {
        HashMap::new()
    };
    if let Some(body) = section_bodies.get(&clean) {
        for (trk, src) in extract_sources_from_body(body, video_tracks) {
            map.insert(trk, src);
        }
    }
    map
}

fn overlay_video_entry(entries: &mut Vec<VideoTimelineEntry>, new_entry: VideoTimelineEntry) {
    let (s, e) = (new_entry.start_beat, new_entry.end_beat());
    let mut updated = Vec::new();
    for mut c in entries.drain(..) {
        let ce = c.end_beat();
        if ce <= s + 1e-6 || c.start_beat >= e - 1e-6 {
            updated.push(c);
        } else if (c.start_beat - s).abs() < 1e-6 || (s <= c.start_beat + 1e-6 && e >= ce - 1e-6) {
            // Fully replaced or starts at the same beat
        } else if s > c.start_beat + 1e-6 {
            c.duration_beats = s - c.start_beat;
            updated.push(c);
        } else {
            c.duration_beats = ce - e;
            c.start_beat = e;
            updated.push(c);
        }
    }
    updated.push(new_entry);
    updated.sort_by(|a, b| {
        a.start_beat
            .partial_cmp(&b.start_beat)
            .unwrap_or(core::cmp::Ordering::Equal)
    });
    *entries = updated;
}

/// Authoritative compilation finalizer: resolves video schedules, attaches metadata,
/// and schedules video scene events (`SPEC.md` §15).
pub fn finalize_compiled_video_schedules(
    ast: &Program,
    evaluator: &crate::evaluator::Evaluator,
    graph: &mut CompiledGraph,
) {
    let mut video_tracks = HashSet::new();
    for (node_id, config) in &graph.nodes {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&config.module_type);
        if canonical == audio_engine::modules::names::MODULE_VIDEO_OUT {
            video_tracks.insert(node_id.clone());
        }
    }

    let song_opt = ast.body.iter().find_map(|s| match s {
        Statement::Song(sb) => Some(sb),
        _ => None,
    });

    let bpb = if graph.bpm > 0.0 && evaluator.beats_per_bar > 0.0 {
        evaluator.beats_per_bar
    } else {
        4.0
    };
    let bpm = if graph.bpm > 0.0 { graph.bpm } else { 120.0 };
    let (sec_inherits, sec_durations) = collect_section_metadata(ast, evaluator, bpb);

    let mut entries_by_track: HashMap<String, Vec<VideoTimelineEntry>> = HashMap::new();
    if let Some(song_block) = song_opt {
        let mut cursor_beat = 0.0_f64;
        for row in &song_block.rows {
            if let SongRow::Section(sec) = row {
                let start_beat = sec.pos.as_ref().map_or(cursor_beat, |p| p.to_beats(bpb));
                let clean_sec = sec
                    .section_name
                    .trim_start_matches(['#', ':'])
                    .to_ascii_lowercase();
                let base_dur = if let Some(d) = &sec.dur {
                    duration_to_beats(d, bpb, bpm)
                } else if let Some(&d) = sec_durations.get(&clean_sec) {
                    d
                } else {
                    8.0 * bpb
                };
                let repeats = sec.repeats.max(1) as usize;
                let sec_map = resolve_section_video_map(
                    &clean_sec,
                    &evaluator.section_bodies,
                    &sec_inherits,
                    &video_tracks,
                    0,
                );
                for rep in 0..repeats {
                    let rep_start = start_beat + (rep as f64 * base_dur);
                    for (trk, src) in &sec_map {
                        entries_by_track
                            .entry(trk.clone())
                            .or_default()
                            .push(VideoTimelineEntry {
                                track: trk.clone(),
                                start_beat: rep_start,
                                duration_beats: base_dur,
                                source: src.clone(),
                                fade_in_beats: 0.0,
                                transition: VideoTransitionStyle::Crossfade,
                            });
                    }
                }
                cursor_beat = start_beat + (repeats as f64 * base_dur);
            }
        }

        let track_entries = extract_video_entries_from_song_block(
            song_block,
            bpb,
            bpm,
            graph.loop_length_beats,
            &video_tracks,
        );
        for (trk, t_entries) in track_entries {
            let dest = entries_by_track.entry(trk).or_default();
            for te in t_entries {
                overlay_video_entry(dest, te);
            }
        }
    } else {
        let mut sorted_sections: Vec<_> = evaluator.recorded_sections.iter().collect();
        sorted_sections.sort_by(|a, b| {
            a.1.0
                .partial_cmp(&b.1.0)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        for (sec_name, &(start_beat, dur_beats)) in sorted_sections {
            let sec_map = resolve_section_video_map(
                sec_name,
                &evaluator.section_bodies,
                &sec_inherits,
                &video_tracks,
                0,
            );
            for (trk, src) in sec_map {
                entries_by_track
                    .entry(trk.clone())
                    .or_default()
                    .push(VideoTimelineEntry {
                        track: trk,
                        start_beat,
                        duration_beats: dur_beats,
                        source: src,
                        fade_in_beats: 0.0,
                        transition: VideoTransitionStyle::Crossfade,
                    });
            }
        }
    }

    // Ensure recognized tracks exist in video_tracks
    for trk in entries_by_track.keys() {
        video_tracks.insert(trk.clone());
    }

    let shader_env = build_shader_env_from_ast(ast);

    for trk in &video_tracks {
        let mut schedule = VideoTrackSchedule::new(trk.clone());
        if let Some(entries) = entries_by_track.get(trk) {
            schedule.entries.clone_from(entries);
            schedule.sort_entries();
        }

        // Fallback: If no timeline rows set content, check node config for default preset/shader
        if schedule.entries.is_empty()
            && let Some(node) = graph.nodes.get(trk)
        {
            let def_source = if let Some(p) = node.params.get("palette").and_then(|v| v.as_str()) {
                Some(parse_video_scene_source(p))
            } else if let Some(s) = node.params.get("scene").and_then(|v| v.as_str()) {
                Some(parse_video_scene_source(s))
            } else if node.params.contains_key("custom_wgsl") {
                Some(VideoSceneSource::ShaderFunction(
                    "custom_shader".to_string(),
                ))
            } else {
                Some(VideoSceneSource::BuiltinScene(
                    "#cyberpunk_spectrum".to_string(),
                ))
            };

            if let Some(src) = def_source {
                schedule.add_entry(VideoTimelineEntry {
                    track: trk.clone(),
                    start_beat: 0.0,
                    duration_beats: graph.loop_length_beats.max(4.0 * bpb),
                    source: src,
                    fade_in_beats: 0.0,
                    transition: VideoTransitionStyle::Crossfade,
                });
            }
        }

        if !graph.nodes.contains_key(trk) {
            let mut params = HashMap::new();
            params.insert(
                "palette".to_string(),
                serde_json::json!("#cyberpunk_spectrum"),
            );
            graph.nodes.insert(
                trk.clone(),
                AudioNodeConfig {
                    id: trk.clone(),
                    module_type: audio_engine::modules::names::MODULE_VIDEO_OUT.to_string(),
                    params,
                },
            );
        }

        compile_schedule_shaders_and_wire_stems(trk, &schedule, &shader_env, graph);

        if let Some(node) = graph.nodes.get_mut(trk) {
            match serde_json::to_value(&schedule) {
                Ok(json_val) => {
                    node.params.insert("video_schedule".to_string(), json_val);
                }
                Err(err) => {
                    tracing::debug!(
                        track_id = %trk,
                        error = %err,
                        "Failed serializing video_schedule parameter"
                    );
                }
            }
        }

        for entry in &schedule.entries {
            let mut params = HashMap::new();
            params.insert(
                "scene".to_string(),
                serde_json::json!(entry.source.display_name()),
            );
            params.insert(
                "source_type".to_string(),
                serde_json::json!(entry.source.type_str()),
            );
            params.insert(
                "duration".to_string(),
                serde_json::json!(entry.duration_beats),
            );
            params.insert(
                "fade_in".to_string(),
                serde_json::json!(entry.fade_in_beats),
            );
            params.insert(
                "transition".to_string(),
                serde_json::json!(entry.transition.as_str()),
            );
            graph.events.push(ScheduledEvent {
                time_in_beats: entry.start_beat,
                target_id: trk.clone(),
                event_type: "video_scene".to_string(),
                params,
                source_spans: alloc::vec::Vec::new(),
            });
        }
    }
}
