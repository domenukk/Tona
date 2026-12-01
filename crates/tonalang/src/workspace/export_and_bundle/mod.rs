//! `.tona` bundle packaging, parallel stem bouncing, Ableton `.als` / `.mid` export, and MIDI capture.

#[cfg(not(feature = "std"))]
extern crate std;

use alloc::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};
use std::io::{Read as _, Write as _};

use audio_engine::{commands::AudioCommand, graph::SendProducer};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod stems_zip;
pub use stems_zip::{
    AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions, AudioNormalizationMode,
    FLAC_STREAM_MAGIC, SUPPORTED_EXPORT_SAMPLE_RATES, ZIP_LOCAL_HEADER_MAGIC,
    apply_audio_export_normalization, apply_tpdf_dither_16bit, build_stems_zip_archive,
    encode_mastered_stereo_audio, encode_stereo_pcm_to_flac, read_stems_zip_entries,
};

use super::TonaWorkspace;
pub use super::export_als_midi::{
    MidiImportMode, append_midi_smf_to_source, decompress_ableton_als_bytes,
    export_workspace_to_ableton_als_bytes, export_workspace_to_ableton_als_xml,
    export_workspace_to_midi_smf, import_midi_smf_to_source, import_midi_smf_to_workspace,
};
use crate::{
    audio_engine_bridge::{is_control_or_utility_module, resolve_canonical_module},
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::Statement,
};

/// Magic 6-byte header for `.tona` version 2 project bundles (`b"TONA\x00\x02"`).
pub const TONA_BUNDLE_MAGIC_V2: [u8; 6] = *b"TONA\x00\x02";

/// Gzip two-byte magic header (`[0x1F, 0x8B]`) used by Ableton Live `.als` containers.
pub const ABLETON_ALS_GZIP_MAGIC: [u8; 2] = [0x1F, 0x8B];

/// Maximum capacity of the lock-free rolling retroactive MIDI capture ring buffer.
pub const MAX_RETROACTIVE_MIDI_EVENTS: usize = 32_768;

/// Block size in frames for single-pass unified stem rendering.
const STEM_RENDER_BLOCK_FRAMES: usize = 256;

/// Lowercase hexadecimal alphabet for SHA-256 digest formatting.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Stereo `(left, right)` PCM buffer pair.
pub type StereoAudioPair = (Vec<f32>, Vec<f32>);

/// Output of [`render_workspace_stems_parallel`]: `(track_stems, pre_master_sum)`.
pub type ParallelStemsOutput = (BTreeMap<String, StereoAudioPair>, StereoAudioPair);

/// Computes the unclipped full-song video/GIF export duration in seconds (`> 120s` supported,
/// zero artificial 120-second truncation, integrating `MasterTempoMap`, `M40.4`, `M41.10`).
#[must_use]
pub fn compute_full_song_video_duration_seconds(
    source: &str,
    graph: &crate::types::CompiledGraph,
) -> f64 {
    const MIN_VIDEO_DURATION_SECONDS: f64 = 0.05;
    const MAX_VIDEO_DURATION_SECONDS: f64 = 7_200.0;
    const FALLBACK_SONG_BPM: f64 = 120.0;

    crate::ffi_offline_render::compute_tempo_map_song_duration_seconds(
        source,
        graph,
        FALLBACK_SONG_BPM,
    )
    .clamp(MIN_VIDEO_DURATION_SECONDS, MAX_VIDEO_DURATION_SECONDS)
}

/// Resolves `(start_beat, duration_seconds)` for scoped (`start_beat`/`end_beat`/`section_name`)
/// or full-song video and animated GIF export via `MasterTempoMap` (`M40.4`, `M41.10`).
#[must_use]
pub fn resolve_scoped_video_export_window(
    source: &str,
    graph: &crate::types::CompiledGraph,
    duration_opt: Option<f64>,
    start_beat_opt: Option<f64>,
    end_beat_opt: Option<f64>,
    section_name_opt: Option<&str>,
) -> (f64, f64) {
    const MIN_VIDEO_DURATION_SECONDS: f64 = 0.05;
    const MAX_VIDEO_DURATION_SECONDS: f64 = 7_200.0;
    const FALLBACK_SONG_BPM: f64 = 120.0;
    const SECONDS_PER_MINUTE: f64 = 60.0;
    const NAIVE_DURATION_TOLERANCE_SECONDS: f64 = 0.05;

    let lens = crate::lens::extract_document_lens(source);
    let clean_start = start_beat_opt.filter(|b| b.is_finite() && *b >= 0.0);
    let start_floor = clean_start.unwrap_or(0.0);
    let clean_end = end_beat_opt.filter(|b| b.is_finite() && *b > start_floor);
    let effective_bpm = if graph.bpm.is_finite() && graph.bpm > 0.0 {
        graph.bpm
    } else if lens.bpm.is_finite() && lens.bpm > 0.0 {
        lens.bpm
    } else {
        FALLBACK_SONG_BPM
    }
    .max(20.0);
    let tempo_map =
        crate::ffi_offline_render::build_tempo_map_with_fallback_bpm(Some(graph), effective_bpm);
    let lens_end = lens
        .sections
        .last()
        .map_or(0.0, |s| s.start_beat + s.duration_beats);
    let graph_loop = if graph.loop_length_beats.is_finite() && graph.loop_length_beats > 0.0 {
        graph.loop_length_beats
    } else {
        0.0
    };
    let total_beats = crate::ffi_offline_render::compute_total_song_beats(&lens, Some(graph));
    let is_naive_const_bpm_dur = |d: f64| -> bool {
        if tempo_map.is_constant() {
            return false;
        }
        [lens_end, graph_loop, total_beats]
            .into_iter()
            .any(|end_b| {
                end_b > start_floor
                    && (d - (end_b - start_floor) * (SECONDS_PER_MINUTE / effective_bpm)).abs()
                        <= NAIVE_DURATION_TOLERANCE_SECONDS
            })
    };
    let explicit_duration_secs = if clean_end.is_some() {
        None
    } else {
        duration_opt.filter(|d| d.is_finite() && *d > 0.0 && !is_naive_const_bpm_dur(*d))
    };
    let (resolved_start, resolved_end, mut dur_secs) =
        crate::ffi_offline_render::resolve_tempo_map_window_duration_seconds(
            &lens,
            Some(graph),
            crate::ffi_offline_render::TempoMapWindowQuery {
                default_bpm: FALLBACK_SONG_BPM,
                explicit_duration_secs,
                start_beat: clean_start,
                end_beat: clean_end,
                section_name: section_name_opt,
            },
        );
    if !tempo_map.is_constant()
        && resolved_end > resolved_start
        && let Some(d) = explicit_duration_secs
    {
        let resolved_naive = (resolved_end - resolved_start) * (SECONDS_PER_MINUTE / effective_bpm);
        if (d - resolved_naive).abs() <= NAIVE_DURATION_TOLERANCE_SECONDS {
            dur_secs = tempo_map.duration_secs_between(resolved_start, resolved_end);
        }
    }
    (
        resolved_start,
        dur_secs.clamp(MIN_VIDEO_DURATION_SECONDS, MAX_VIDEO_DURATION_SECONDS),
    )
}

/// Computes exact per-frame cumulative Bresenham `GIF89a` centisecond delays across
/// `frame_count` frames spanning `duration_seconds` with `<= 1 cs` rounding drift (`M40.4`).
#[must_use]
pub fn compute_bresenham_gif_delays_cs(duration_seconds: f64, frame_count: usize) -> Vec<u16> {
    const GIF_CENTISECS_PER_SEC: f64 = 100.0;
    const MIN_GIF_DELAY_CS: u16 = 1;
    const DEFAULT_GIF_FPS: f64 = 30.0;

    let count = frame_count.max(1);
    let safe_dur = if duration_seconds.is_finite() && duration_seconds > 0.0 {
        duration_seconds
    } else {
        (count as f64) / DEFAULT_GIF_FPS
    };
    let total_target_cs = (safe_dur * GIF_CENTISECS_PER_SEC).round().max(count as f64);
    let mut delays = Vec::with_capacity(count);
    let mut emitted_cs = 0_u64;
    for idx in 0..count {
        let target = (((idx + 1) as f64) * total_target_cs / (count as f64)).round() as u64;
        let delta = target
            .saturating_sub(emitted_cs)
            .clamp(u64::from(MIN_GIF_DELAY_CS), u64::from(u16::MAX)) as u16;
        emitted_cs = emitted_cs.saturating_add(u64::from(delta));
        delays.push(delta);
    }
    delays
}

/// Computes the lowercase 64-character SHA-256 hex digest of raw `bytes`.
#[must_use]
pub fn compute_sha256_bytes_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0F) as usize] as char);
    }
    out
}

/// Serializable container payload inside a `.tona` project bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TonaBundleArchivePayload {
    pub workspace_manifest_json: String,
    pub master_source: String,
    pub track_sources: BTreeMap<String, String>,
    pub scene_sources: BTreeMap<String, String>,
    /// Deduplicated binary sample blobs (`sha256_hex -> raw_sample_bytes`).
    pub deduplicated_samples: BTreeMap<String, Vec<u8>>,
    /// Mapping from sample path/name to its content-addressed SHA-256 hex digest.
    #[serde(default)]
    pub sample_path_to_sha256: BTreeMap<String, String>,
}

/// Bundles and extracts `.tona` project archives (`Track Group AM.1`).
#[derive(Debug, Default, Clone, Copy)]
pub struct TonaBundleArchive;

impl TonaBundleArchive {
    /// Packages a [`TonaWorkspace`] into a portable binary `.tona` container
    /// (`TONA_BUNDLE_MAGIC_V2` + Zlib-compressed JSON payload with content-addressed binary samples).
    #[must_use]
    pub fn create_bundle_bytes(
        workspace: &TonaWorkspace,
        sample_blobs: &[(&str, &[u8])],
    ) -> Vec<u8> {
        let mut deduplicated_samples = BTreeMap::new();
        let mut sample_path_to_sha256 = BTreeMap::new();
        for &(name, bytes) in sample_blobs {
            let hash = compute_sha256_bytes_hex(bytes);
            deduplicated_samples
                .entry(hash.clone())
                .or_insert_with(|| bytes.to_vec());
            sample_path_to_sha256.insert(String::from(name), hash);
        }

        let workspace_manifest_json = match serde_json::to_string(&workspace.manifest) {
            Ok(json) => json,
            Err(err) => {
                audio_engine::logging::warn!("Failed to serialize ProjectManifest: {err}");
                String::new()
            }
        };

        let payload = TonaBundleArchivePayload {
            workspace_manifest_json,
            master_source: workspace.master_source.clone(),
            track_sources: workspace.track_sources.clone(),
            scene_sources: workspace.scene_sources.clone(),
            deduplicated_samples,
            sample_path_to_sha256,
        };
        let json_bytes = match serde_json::to_vec(&payload) {
            Ok(bytes) => bytes,
            Err(err) => {
                audio_engine::logging::warn!("Failed to serialize TonaBundleArchivePayload: {err}");
                Vec::new()
            }
        };

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        if let Err(err) = encoder.write_all(&json_bytes) {
            audio_engine::logging::warn!("Failed to write .tona payload to ZlibEncoder: {err}");
        }
        let compressed = match encoder.finish() {
            Ok(bytes) => bytes,
            Err(err) => {
                audio_engine::logging::warn!("Failed to finish ZlibEncoder for .tona: {err}");
                json_bytes
            }
        };

        let mut out = Vec::with_capacity(TONA_BUNDLE_MAGIC_V2.len() + compressed.len());
        out.extend_from_slice(&TONA_BUNDLE_MAGIC_V2);
        out.extend_from_slice(&compressed);
        out
    }

    /// Extracts a [`TonaWorkspace`] and deduplicated binary sample map from `.tona` bundle bytes.
    ///
    /// # Errors
    ///
    /// Returns an error string if the magic header is invalid or the compressed payload is corrupt.
    pub fn extract_bundle_bytes(
        bundle_bytes: &[u8],
    ) -> Result<(TonaWorkspace, BTreeMap<String, Vec<u8>>), String> {
        if bundle_bytes.len() < TONA_BUNDLE_MAGIC_V2.len()
            || bundle_bytes[..TONA_BUNDLE_MAGIC_V2.len()] != TONA_BUNDLE_MAGIC_V2
        {
            return Err(String::from("Invalid .tona bundle magic header"));
        }
        let compressed_slice = &bundle_bytes[TONA_BUNDLE_MAGIC_V2.len()..];
        let mut decoder = ZlibDecoder::new(compressed_slice);
        let mut decompressed = Vec::new();
        decoder
            .read_to_end(&mut decompressed)
            .map_err(|e| format!("Corrupt compressed .tona bundle stream: {e}"))?;

        let payload: TonaBundleArchivePayload = serde_json::from_slice(&decompressed)
            .map_err(|e| format!("Corrupt .tona bundle payload: {e}"))?;
        let manifest = serde_json::from_str(&payload.workspace_manifest_json)
            .map_err(|e| format!("Corrupt project.json inside .tona bundle: {e}"))?;
        let ws = TonaWorkspace {
            manifest,
            master_source: payload.master_source,
            track_sources: payload.track_sources,
            scene_sources: payload.scene_sources,
            track_cache: BTreeMap::new(),
        };
        Ok((ws, payload.deduplicated_samples))
    }
}

/// Collects the AST node identifiers declared or routed inside a single track's source code.
pub(crate) fn collect_track_ast_node_names(track_source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut lexer = Lexer::new(track_source);
    match lexer.tokenize() {
        Ok(tokens) => {
            let mut parser = Parser::new(tokens);
            let ast = parser.parse();
            for stmt in &ast.body {
                match stmt {
                    Statement::Declaration { name, .. } => {
                        names.insert(name.clone());
                    }
                    Statement::Assignment {
                        target: crate::types::Expression::Identifier { name, .. },
                        ..
                    } => {
                        names.insert(name.to_string());
                    }
                    _ => {}
                }
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Track AST node collection fell back to document lens");
        }
    }
    let lens = crate::lens::extract_document_lens(track_source);
    for inst in &lens.instruments {
        names.insert(inst.instrument_id.clone());
        for fx in &inst.effects {
            names.insert(fx.effect_id.clone());
        }
    }
    names
}

/// Renders all tracks of a [`TonaWorkspace`] into isolated stereo stems plus the summed pre-master mix
/// in a single unified graph pass with active cross-track sidechains (`Track AM.1`).
///
/// # Errors
///
/// Returns an error string if the workspace fails compilation.
pub fn render_workspace_stems_parallel(
    workspace: &TonaWorkspace,
    duration_secs: f64,
    sample_rate: f32,
) -> Result<ParallelStemsOutput, String> {
    let total_frames =
        ((duration_secs * f64::from(sample_rate)).round() as usize).max(STEM_RENDER_BLOCK_FRAMES);

    let full_res = workspace.compile_full_workspace();
    let has_errors = full_res
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);
    let Some(mut full_graph) = full_res.graph else {
        return Err(format!(
            "Workspace failed unified compilation: {:?}",
            full_res.diagnostics
        ));
    };
    if has_errors {
        return Err(format!(
            "Workspace compilation produced errors: {:?}",
            full_res.diagnostics
        ));
    }

    // Map each track to its AST and module-namespaced node names, and silence nodes belonging to muted tracks
    let master_ast_nodes = collect_track_ast_node_names(&workspace.master_source);
    let mut track_node_sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut muted_nodes: BTreeSet<String> = BTreeSet::new();
    let mut all_track_owned_nodes: BTreeSet<String> = BTreeSet::new();

    for track in &workspace.manifest.tracks {
        let src = workspace
            .track_sources
            .get(&track.id)
            .map_or("", String::as_str);
        let raw_set = collect_track_ast_node_names(src);
        let mod_id = super::canonical_track_module_id(&track.id);
        let mod_prefix = format!("{mod_id}__");

        let mut node_set = BTreeSet::new();
        for n in &raw_set {
            let ns_name = format!("{mod_prefix}{n}");
            if full_graph.nodes.contains_key(&ns_name) {
                node_set.insert(ns_name);
            }
            if !master_ast_nodes.contains(n) && full_graph.nodes.contains_key(n) {
                node_set.insert(n.clone());
            }
        }
        for k in full_graph.nodes.keys() {
            if k.starts_with(&mod_prefix) {
                node_set.insert(k.clone());
            }
        }
        all_track_owned_nodes.extend(node_set.iter().cloned());

        if track.is_muted {
            for n in &node_set {
                muted_nodes.insert(n.clone());
            }
        } else {
            track_node_sets.insert(track.id.clone(), node_set);
        }
    }

    if !muted_nodes.is_empty() {
        full_graph
            .events
            .retain(|ev| !muted_nodes.contains(&ev.target_id));
        for muted_id in &muted_nodes {
            if let Some(cfg) = full_graph.nodes.get_mut(muted_id) {
                cfg.params
                    .insert(String::from("gain"), serde_json::json!(0.0));
            }
        }
    }

    // Remove synthetic M2 parallel send FX (__auto_reverb, __auto_delay, __auto_delay_hp) and
    // unconnected starter limiters so the engine mix bus reflects only actual tracks + user return buses
    for auto_id in ["__auto_reverb", "__auto_delay", "__auto_delay_hp"] {
        full_graph.nodes.remove(auto_id);
        full_graph
            .connections
            .retain(|c| c.source_id != auto_id && c.target_id != auto_id);
    }
    let mut active_return_buses: Vec<String> = Vec::new();
    for m_node in &master_ast_nodes {
        if m_node == "out" || m_node == "master" || all_track_owned_nodes.contains(m_node) {
            continue;
        }
        let has_incoming_audio = full_graph.connections.iter().any(|c| {
            !c.is_modulation
                && c.target_param.is_none()
                && c.target_id == *m_node
                && c.source_id != *m_node
        });
        if has_incoming_audio {
            active_return_buses.push(m_node.clone());
        } else {
            full_graph.nodes.remove(m_node);
            full_graph
                .connections
                .retain(|c| c.source_id != *m_node && c.target_id != *m_node);
        }
    }

    // Calibrate __automix to unity gain (1.0) on all channels and master_gain so its output is the exact linear pre-master sum
    if let Some(automix_cfg) = full_graph.nodes.get_mut("__automix") {
        automix_cfg
            .params
            .insert(String::from("master_gain"), serde_json::json!(1.0));
        for ch in 0..18 {
            automix_cfg
                .params
                .insert(format!("gain{ch}"), serde_json::json!(1.0));
        }
    }

    // Identify each unmuted track's terminal audio node(s) in the unified graph
    let mut track_terminal_nodes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (track_id, node_set) in &track_node_sets {
        let mut terminals = Vec::new();
        for node_name in node_set {
            let Some(cfg) = full_graph.nodes.get(node_name) else {
                continue;
            };
            let canonical = resolve_canonical_module(&cfg.module_type);
            if is_control_or_utility_module(&canonical) {
                continue;
            }
            let feeds_same_track_audio = full_graph.connections.iter().any(|c| {
                c.source_id == *node_name
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && node_set.contains(&c.target_id)
            });
            if !feeds_same_track_audio {
                terminals.push(node_name.clone());
            }
        }
        track_terminal_nodes.insert(track_id.clone(), terminals);
    }

    // Also include active auxiliary return buses from master_source as tapped stems
    for ret_bus in &active_return_buses {
        track_terminal_nodes.insert(ret_bus.clone(), vec![ret_bus.clone()]);
    }

    let mut rt = AudioRuntime::new(sample_rate);
    rt.enable_spectrum = false;
    rt.load_graph(full_graph, false);

    // Ensure any MixerNode in the runtime state has unity channel gains (1.0) and master_gain (1.0)
    for node_opt in &mut rt.context.state.nodes {
        if let Some(node_box) = node_opt
            && let Some(mixer) = node_box
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::MixerNode>()
        {
            mixer.master_gain = 1.0;
            mixer.master_gain_smoother = audio_engine::dsp::ParameterSmoother::new(1.0, 0.01);
            mixer.gains.fill(1.0);
            for smoother in &mut mixer.gain_smoothers {
                *smoother = audio_engine::dsp::ParameterSmoother::new(1.0, 0.01);
            }
        }
    }

    // Register lock-free tracking taps on every track's terminal node(s) AND on the engine's __automix pre-master mix bus
    rt.context.state.transport.recording = true;
    let sender = rt.context.command_sender();
    let mut track_consumers: BTreeMap<String, Vec<rtrb::Consumer<f32>>> = BTreeMap::new();
    let mut tap_slot_idx = 10_000usize;

    for (track_id, term_names) in &track_terminal_nodes {
        let mut consumers = Vec::with_capacity(term_names.len());
        for term_name in term_names {
            if let Some(&node_id) = rt.name_to_node_id.get(term_name)
                && let Some(&dense_id) = rt.context.state.node_id_to_dense.get(&node_id)
            {
                // Mark as non-clusterable so JIT chains never elide this terminal node's output tap
                rt.context
                    .state
                    .track_first_fx_nodes
                    .insert(tap_slot_idx, node_id);
                tap_slot_idx += 1;

                let port_name = rt
                    .context
                    .state
                    .node_definitions
                    .get(dense_id)
                    .and_then(|d| d.as_ref())
                    .and_then(|d| d.outputs.first())
                    .map_or_else(|| String::from("out"), |p| p.name.clone());

                let (producer, consumer) = rtrb::RingBuffer::<f32>::new(total_frames * 2 + 2048);
                if let Err(err) = sender.send(AudioCommand::AddTrackingTap {
                    node_id,
                    port_name: Cow::Owned(port_name),
                    producer: SendProducer(producer),
                    target_rate: None,
                }) {
                    audio_engine::logging::warn!(
                        "Failed to register stem tracking tap for '{term_name}': {err:?}"
                    );
                }
                consumers.push(consumer);
            }
        }
        track_consumers.insert(track_id.clone(), consumers);
    }

    let mut pre_master_consumer: Option<rtrb::Consumer<f32>> = None;
    let pre_master_tap_target = rt
        .name_to_node_id
        .get("__automix")
        .or_else(|| rt.name_to_node_id.get("out"))
        .copied();
    if let Some(pm_node_id) = pre_master_tap_target {
        rt.context
            .state
            .track_first_fx_nodes
            .insert(tap_slot_idx, pm_node_id);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(total_frames * 2 + 2048);
        if let Err(err) = sender.send(AudioCommand::AddTrackingTap {
            node_id: pm_node_id,
            port_name: Cow::Borrowed("out"),
            producer: SendProducer(producer),
            target_rate: None,
        }) {
            audio_engine::logging::warn!("Failed to register pre-master tracking tap: {err:?}");
        } else {
            pre_master_consumer = Some(consumer);
        }
    }

    let cmd_rx = sender.receiver();
    rt.context.state.process_incoming_commands(&cmd_rx);
    rt.context.state.pending_rebuild = true;
    rt.play();

    // Run unified graph in 256-frame blocks, recording engine output as fallback if __automix is absent
    let mut frames_rendered = 0usize;
    let mut scratch_l = [0.0f32; STEM_RENDER_BLOCK_FRAMES];
    let mut scratch_r = [0.0f32; STEM_RENDER_BLOCK_FRAMES];
    let mut engine_out_l = Vec::with_capacity(total_frames);
    let mut engine_out_r = Vec::with_capacity(total_frames);
    while frames_rendered < total_frames {
        let chunk = (total_frames - frames_rendered).min(STEM_RENDER_BLOCK_FRAMES);
        rt.process(&mut scratch_l[..chunk], &mut scratch_r[..chunk]);
        engine_out_l.extend_from_slice(&scratch_l[..chunk]);
        engine_out_r.extend_from_slice(&scratch_r[..chunk]);
        frames_rendered += chunk;
    }

    // Collect tapped post-track & return-bus stereo stems
    let mut stems = BTreeMap::new();
    for (track_id, mut consumers) in track_consumers {
        let mut stem_l = vec![0.0f32; total_frames];
        let mut stem_r = vec![0.0f32; total_frames];
        for consumer in &mut consumers {
            for i in 0..total_frames {
                let l = consumer.pop().unwrap_or(0.0);
                let r = consumer.pop().unwrap_or(0.0);
                stem_l[i] += l;
                stem_r[i] += r;
            }
        }
        stems.insert(track_id, (stem_l, stem_r));
    }

    // Read genuine engine pre-master mix bus output from the __automix tracking tap
    let (pre_master_l, pre_master_r) = if let Some(mut pm_rx) = pre_master_consumer {
        let mut pm_l = vec![0.0f32; total_frames];
        let mut pm_r = vec![0.0f32; total_frames];
        for i in 0..total_frames {
            pm_l[i] = pm_rx.pop().unwrap_or(0.0);
            pm_r[i] = pm_rx.pop().unwrap_or(0.0);
        }
        (pm_l, pm_r)
    } else {
        (engine_out_l, engine_out_r)
    };

    Ok((stems, (pre_master_l, pre_master_r)))
}

/// Extracted 16th-note groove template containing both micro-timing offsets (ms)
/// and normalized per-step peak velocity weights in `[0.2, 1.2]` (`Track AL.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedGrooveTemplate {
    pub timing_offsets_ms: Vec<f32>,
    pub velocity_weights: Vec<f32>,
}

impl core::ops::Deref for ExtractedGrooveTemplate {
    type Target = [f32];

    fn deref(&self) -> &Self::Target {
        &self.timing_offsets_ms
    }
}

/// Extracts a [`ExtractedGrooveTemplate`] from an audio drum loop using spectral-flux onset detection (`Track AL.1`).
///
/// Computes 16th-note micro-timing swing offsets in ms and normalized peak velocity weights in `[0.2, 1.2]`.
#[must_use]
pub fn extract_groove_template_from_pcm(
    pcm: &[f32],
    sample_rate: f32,
    bpm: f64,
    num_16th_steps: usize,
) -> ExtractedGrooveTemplate {
    let steps = num_16th_steps.max(1);
    let step_dur_sec = (60.0 / bpm.max(20.0)) * 0.25;
    let step_samples = (step_dur_sec * f64::from(sample_rate)).round() as usize;
    let search_radius = (step_samples / 3).max(1);
    let flux_onsets =
        audio_engine::modules::warp::detect_transients_spectral_flux(pcm, sample_rate, 0.5);
    let mut timing_offsets_ms = Vec::with_capacity(steps);
    let mut raw_peaks = Vec::with_capacity(steps);

    for k in 0..steps {
        let nominal_idx = k * step_samples;
        let start = nominal_idx.saturating_sub(search_radius);
        let end = (nominal_idx + search_radius).min(pcm.len());
        if start >= end {
            timing_offsets_ms.push(0.0);
            raw_peaks.push(0.0);
            continue;
        }
        let nearest_flux_onset = flux_onsets
            .iter()
            .filter(|o| o.sample_frame >= start && o.sample_frame < end)
            .min_by_key(|o| o.sample_frame.abs_diff(nominal_idx));

        let (sub_start, sub_end) = if let Some(onset) = nearest_flux_onset {
            (
                onset.sample_frame.saturating_sub(256).max(start),
                (onset.sample_frame + 256).min(end),
            )
        } else {
            (start, end)
        };

        let mut peak_idx = nominal_idx.min(end - 1);
        let mut max_abs = 0.0f32;
        for (idx, &sample) in pcm.iter().enumerate().take(sub_end).skip(sub_start) {
            let a = sample.abs();
            if a > max_abs {
                max_abs = a;
                peak_idx = idx;
            }
        }
        if max_abs <= 1e-6 {
            for (idx, &sample) in pcm.iter().enumerate().take(end).skip(start) {
                let a = sample.abs();
                if a > max_abs {
                    max_abs = a;
                    peak_idx = idx;
                }
            }
        }
        let delta_samples = (peak_idx as isize) - (nominal_idx as isize);
        let delta_ms = (delta_samples as f32 / sample_rate) * 1000.0;
        timing_offsets_ms.push(delta_ms);
        raw_peaks.push(max_abs);
    }

    let global_peak = raw_peaks.iter().copied().fold(0.0f32, f32::max);
    let velocity_weights = if global_peak <= 1e-6 {
        vec![0.8f32; steps]
    } else {
        raw_peaks
            .into_iter()
            .map(|p| (0.2 + (p / global_peak) * 1.0).clamp(0.2, 1.2))
            .collect()
    };

    ExtractedGrooveTemplate {
        timing_offsets_ms,
        velocity_weights,
    }
}

/// Extracts 16th-note micro-timing swing offsets (ms) and normalized per-step peak velocity weights
/// in `[0.2, 1.2]` from an audio drum loop (`Track AL.1`).
#[must_use]
pub fn extract_groove_offsets_ms_from_pcm(
    pcm: &[f32],
    sample_rate: f32,
    bpm: f64,
    num_16th_steps: usize,
) -> ExtractedGrooveTemplate {
    extract_groove_template_from_pcm(pcm, sample_rate, bpm, num_16th_steps)
}

/// Captured MIDI note event in the 5-minute rolling retroactive buffer (`Track AL.1`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RetroactiveMidiEvent {
    pub timestamp_ms: u64,
    pub midi_note: u8,
    pub velocity: f32,
}

/// Continuous rolling 5-minute lock-free circular retroactive MIDI capture buffer (`Capture MIDI`, `⇧⌘C`).
#[derive(Debug, Clone)]
pub struct RetroactiveMidiCaptureBuffer {
    pub ring: Vec<RetroactiveMidiEvent>,
    pub head: usize,
    pub len: usize,
}

impl Default for RetroactiveMidiCaptureBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl RetroactiveMidiCaptureBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            ring: vec![
                RetroactiveMidiEvent {
                    timestamp_ms: 0,
                    midi_note: 60,
                    velocity: 0.8,
                };
                MAX_RETROACTIVE_MIDI_EVENTS
            ],
            head: 0,
            len: 0,
        }
    }

    /// Records a MIDI note event into the pre-allocated circular ring buffer in $O(1)$ time,
    /// advancing `head` when full without shifting or reallocating.
    #[inline]
    pub fn record_note(&mut self, timestamp_ms: u64, midi_note: u8, velocity: f32) {
        if self.ring.len() < MAX_RETROACTIVE_MIDI_EVENTS {
            self.ring.resize(
                MAX_RETROACTIVE_MIDI_EVENTS,
                RetroactiveMidiEvent {
                    timestamp_ms: 0,
                    midi_note: 60,
                    velocity: 0.8,
                },
            );
        }
        let write_idx = (self.head + self.len) % MAX_RETROACTIVE_MIDI_EVENTS;
        self.ring[write_idx] = RetroactiveMidiEvent {
            timestamp_ms,
            midi_note,
            velocity: velocity.clamp(0.05, 1.0),
        };
        if self.len < MAX_RETROACTIVE_MIDI_EVENTS {
            self.len += 1;
        } else {
            self.head = (self.head + 1) % MAX_RETROACTIVE_MIDI_EVENTS;
        }
    }

    /// Number of MIDI note events currently held in the circular ring buffer.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no MIDI events have been recorded yet.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Iterates over captured MIDI events in chronological order from oldest (`head`) to newest.
    pub fn iter_chronological(&self) -> impl Iterator<Item = &RetroactiveMidiEvent> {
        let cap = self.ring.len().max(1);
        (0..self.len).map(move |i| &self.ring[(self.head + i) % cap])
    }

    /// Estimates the played tempo in BPM from inter-onset intervals and converts captured notes
    /// into a ready-to-insert canonical `Tona` `track [steps]` statement (`Track AL.1`).
    #[must_use]
    pub fn capture_to_tona(&self, target_instrument: &str) -> (f64, String) {
        if self.len < 2 {
            return (120.0, format!("{target_instrument} [C4:1bar]"));
        }

        let ordered: Vec<&RetroactiveMidiEvent> = self.iter_chronological().collect();
        let mut ioi_sum_ms = 0.0f64;
        let mut ioi_count = 0usize;
        for w in ordered.windows(2) {
            let dt = w[1].timestamp_ms.saturating_sub(w[0].timestamp_ms);
            if (100..=1500).contains(&dt) {
                ioi_sum_ms += dt as f64;
                ioi_count += 1;
            }
        }
        let avg_ioi_ms = if ioi_count > 0 {
            ioi_sum_ms / (ioi_count as f64)
        } else {
            500.0
        };
        let mut estimated_bpm = 60_000.0 / avg_ioi_ms;
        for _ in 0..4 {
            if estimated_bpm > 180.0 {
                estimated_bpm *= 0.5;
            } else if estimated_bpm < 65.0 {
                estimated_bpm *= 2.0;
            }
        }
        let rounded_bpm = (estimated_bpm * 2.0).round() / 2.0;

        let note_names = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        let mut tokens = Vec::with_capacity(ordered.len());
        for ev in &ordered {
            let pitch_class = (ev.midi_note % 12) as usize;
            let octave = i32::from(ev.midi_note / 12) - 1;
            tokens.push(format!(
                "{}{}:4@{:.2}",
                note_names[pitch_class], octave, ev.velocity
            ));
        }

        let code = format!("{target_instrument} [{}]", tokens.join(" "));
        (rounded_bpm, code)
    }
}
