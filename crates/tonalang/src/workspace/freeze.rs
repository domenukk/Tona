//! Reproducible `audio_lock` stamping, drift/integrity auditing, instrument-output 24-bit FLAC track
//! freezing, `.tona` v3 bundle packaging, and verified frozen-stem graph substitution.
//!
//! Single Source of Truth shared across `tona-render`, native embedders, and `tona-studio-wasm`.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    AudioLockAudit, AudioLockManifest, FROZEN_STEMS_SUBDIR_PREFIX, FrozenStemAuditEntry,
    FrozenStemLock, FrozenStemStatus, LockedVocalModel, PROJECT_MANIFEST_FILENAME, ProjectManifest,
    ProjectTreeSnapshot, SeekableTonaBundle, TONA_ENGINE_VERSION, TONA_VOCAL_DSP_PROFILE_VERSION,
    compute_project_source_digest, compute_sha256_bytes_hex, compute_track_dependency_digest,
    manifest::DEFAULT_MASTER_SOURCE, node_tap::render_node_output_tap, sanitize_project_tree_slug,
};
use crate::{
    capabilities::{RequiredCapabilities, classify_voice_tag},
    types::{
        AudioNodeConfig, CompiledGraph, ScheduledEvent,
        constants::{
            EVENT_NOTE_ON, MODULE_SAMPLER, PARAM_ATTACK, PARAM_DECAY, PARAM_DURATION_BEATS,
            PARAM_GAIN, PARAM_MUTED, PARAM_NOTE, PARAM_RELEASE, PARAM_SAMPLE, PARAM_SUSTAIN,
            PARAM_TYPE, PARAM_VELOCITY,
        },
    },
};

const FROZEN_FLAC_BITS_PER_SAMPLE: u16 = 24;
const FROZEN_STEM_CHANNELS: u16 = 2;
const FROZEN_SAMPLE_PREFIX: &str = "@frozen/";
pub(crate) const FROZEN_NODE_PREFIX: &str = "__frozen_stem_";
const SECONDS_PER_MINUTE: f64 = 60.0;
const PARAM_WARP: &str = "warp";
const WARP_OFF_TAG: &str = "#off";
const FROZEN_NOTE_UNITY_MIDI: f64 = 60.0;
const FROZEN_RELEASE_SECS: f64 = 0.015;
/// Sampler gain that reproduces a stereo stem at exactly its recorded level: the sampler applies
/// a constant-power pan law (`cos(pi/4)` per channel at center), which this cancels.
const FROZEN_SAMPLER_UNITY_GAIN: f64 = core::f64::consts::SQRT_2;
const FROZEN_DECAY_TAIL_SECS: f64 = 2.0;
const MIN_FREEZE_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MIN_FREEZE_DURATION_SECS: f32 = 0.05;
const MIN_FREEZE_LOOP_BEATS: f64 = 0.25;

/// Parses the `project.json` [`ProjectManifest`] inside `tree`.
///
/// # Errors
/// Returns an error string if `tree.manifest_json` is malformed JSON.
pub fn parse_tree_manifest(tree: &ProjectTreeSnapshot) -> Result<ProjectManifest, String> {
    serde_json::from_str::<ProjectManifest>(&tree.manifest_json)
        .map_err(|err| format!("Invalid {PROJECT_MANIFEST_FILENAME}: {err}"))
}

fn write_tree_manifest(
    tree: &mut ProjectTreeSnapshot,
    manifest: &ProjectManifest,
) -> Result<(), String> {
    tree.manifest_json = serde_json::to_string_pretty(manifest)
        .map_err(|err| format!("Failed to serialize {PROJECT_MANIFEST_FILENAME}: {err}"))?;
    Ok(())
}

/// Builds an [`AudioLockManifest`] stamped with the running engine version, vocal DSP profile
/// version, and exact SHA-256 locks for every locally installed neural vocal model referenced in
/// `caps`.
#[cfg(feature = "std")]
#[must_use]
pub fn build_audio_lock_for_capabilities(caps: &RequiredCapabilities) -> AudioLockManifest {
    let mut lock = AudioLockManifest::current_header();
    for req in &caps.vocal_models {
        match crate::vocal_models::VocalModelKind::parse_id(&req.kind_id) {
            Ok(kind) => {
                if let Some(model_lock) = crate::vocal_models::capture_local_vocal_model_lock(kind)
                    && !lock.models.iter().any(|m| m.kind_id == model_lock.kind_id)
                {
                    lock.models.push(model_lock);
                }
            }
            Err(err) => {
                tracing::warn!(
                    kind_id = %req.kind_id,
                    error = %err,
                    "Skipping unrecognized vocal model id while building audio_lock"
                );
            }
        }
    }
    lock
}

/// `no_std` header-only variant of `build_audio_lock_for_capabilities` (zero local filesystem model probes).
#[cfg(not(feature = "std"))]
#[must_use]
pub fn build_audio_lock_for_capabilities(_caps: &RequiredCapabilities) -> AudioLockManifest {
    AudioLockManifest::current_header()
}

/// Updates `tree.manifest_json`'s `audio_lock` header and pinned vocal model entries while
/// preserving any existing `frozen_stems` metadata.
///
/// # Errors
/// Returns an error string if `project.json` cannot be parsed or serialized.
pub fn stamp_tree_audio_lock(
    tree: &mut ProjectTreeSnapshot,
    caps: &RequiredCapabilities,
) -> Result<AudioLockManifest, String> {
    let mut manifest = parse_tree_manifest(tree)?;
    let existing_stems = manifest.audio_lock.frozen_stems;
    let mut updated = build_audio_lock_for_capabilities(caps);
    // Preserve existing pinned model entries for models not currently installed on this host so
    // re-exporting a locked bundle on a lightweight machine does not erase upstream pins.
    for prev_model in manifest.audio_lock.models {
        if !updated
            .models
            .iter()
            .any(|m| m.kind_id == prev_model.kind_id)
            && caps
                .vocal_models
                .iter()
                .any(|req| req.kind_id == prev_model.kind_id)
        {
            updated.models.push(prev_model);
        }
    }
    updated.frozen_stems = existing_stems;
    manifest.audio_lock = updated.clone();
    write_tree_manifest(tree, &manifest)?;
    Ok(updated)
}

/// Whole-project digest across `main.tona`, every track file, and every sidecar patch.
///
/// Per-track frozen-stem freshness uses [`compute_track_dependency_digest`] (`SPEC.md` §21.3);
/// this whole-project digest serves as the fail-closed fallback when any `.tona` file fails to
/// lex or parse cleanly.
#[must_use]
pub fn project_source_digest(tree: &ProjectTreeSnapshot) -> String {
    let sources = tree.track_files.iter().chain(tree.patch_files.iter());
    compute_project_source_digest(
        core::iter::once((DEFAULT_MASTER_SOURCE, tree.main_source.as_str()))
            .chain(sources.map(|(path, content)| (path.as_str(), content.as_str()))),
    )
}

fn current_model_fingerprint_for_lock(
    lock: &AudioLockManifest,
    installed: &[LockedVocalModel],
    stem: &FrozenStemLock,
) -> Option<String> {
    stem.model_fingerprint_hex.as_ref()?;
    if let Some(ref kind_id) = stem.model_kind_id {
        if let Some(local) = installed.iter().find(|m| m.kind_id == *kind_id) {
            return Some(local.content_fingerprint_hex());
        }
        return lock
            .models
            .iter()
            .find(|m| m.kind_id == *kind_id)
            .map(LockedVocalModel::content_fingerprint_hex);
    }
    // Legacy stems without `model_kind_id`: compare strictly against `installed` whenever any
    // local model is installed so local model upgrades/swaps are never masked by `lock.models`.
    let sources: &[LockedVocalModel] = if installed.is_empty() {
        &lock.models
    } else {
        installed
    };
    for candidate in sources {
        let fp = candidate.content_fingerprint_hex();
        if stem
            .model_fingerprint_hex
            .as_deref()
            .is_some_and(|locked| locked.eq_ignore_ascii_case(&fp))
        {
            return Some(fp);
        }
    }
    sources
        .first()
        .map(LockedVocalModel::content_fingerprint_hex)
}

/// Audits a [`ProjectTreeSnapshot`]'s embedded `audio_lock` for engine, DSP profile, pinned model
/// revision/digest drift, and frozen stem integrity/freshness.
///
/// # Errors
/// Returns an error string if `tree.manifest_json` is invalid JSON.
pub fn audit_tree_audio_lock(tree: &ProjectTreeSnapshot) -> Result<AudioLockAudit, String> {
    let manifest = parse_tree_manifest(tree)?;
    if manifest.audio_lock.is_empty() {
        return Ok(AudioLockAudit::default());
    }

    #[cfg(feature = "std")]
    let installed = crate::vocal_models::collect_installed_vocal_model_locks();
    #[cfg(not(feature = "std"))]
    let installed: Vec<LockedVocalModel> = Vec::new();

    let drifts = manifest.audio_lock.check_drift(
        TONA_ENGINE_VERSION,
        TONA_VOCAL_DSP_PROFILE_VERSION,
        &installed,
    );

    let mut frozen_stems = Vec::with_capacity(manifest.audio_lock.frozen_stems.len());
    for (track_id, stem) in &manifest.audio_lock.frozen_stems {
        let Some(bytes) = tree.samples.get(&stem.sample_path) else {
            frozen_stems.push(FrozenStemAuditEntry {
                track_id: track_id.clone(),
                sample_path: stem.sample_path.clone(),
                status: FrozenStemStatus::MissingFile,
                message: format!(
                    "Frozen stem for track '{track_id}' is missing at '{}'",
                    stem.sample_path
                ),
            });
            continue;
        };
        let actual_audio_sha = compute_sha256_bytes_hex(bytes);
        if !actual_audio_sha.eq_ignore_ascii_case(stem.audio_sha256_hex.trim()) {
            frozen_stems.push(FrozenStemAuditEntry {
                track_id: track_id.clone(),
                sample_path: stem.sample_path.clone(),
                status: FrozenStemStatus::DigestMismatch,
                message: format!(
                    "Frozen stem '{}' for track '{track_id}' failed SHA-256 check (expected {}, got {actual_audio_sha})",
                    stem.sample_path, stem.audio_sha256_hex
                ),
            });
            continue;
        }
        let cur_src_sha = compute_track_dependency_digest(tree, track_id);
        let cur_model_fp =
            current_model_fingerprint_for_lock(&manifest.audio_lock, &installed, stem);
        if stem.is_stale(&cur_src_sha, cur_model_fp.as_deref()) {
            frozen_stems.push(FrozenStemAuditEntry {
                track_id: track_id.clone(),
                sample_path: stem.sample_path.clone(),
                status: FrozenStemStatus::Stale,
                message: format!(
                    "Frozen stem '{}' for track '{track_id}' is stale (track dependencies, song settings, or model changed since it was frozen; refreeze on a host that renders '{track_id}' live)",
                    stem.sample_path
                ),
            });
            continue;
        }
        frozen_stems.push(FrozenStemAuditEntry {
            track_id: track_id.clone(),
            sample_path: stem.sample_path.clone(),
            status: FrozenStemStatus::Fresh,
            message: format!(
                "Frozen stem '{}' for track '{track_id}' is verified and fresh",
                stem.sample_path
            ),
        });
    }

    Ok(AudioLockAudit {
        drifts,
        frozen_stems,
    })
}

/// Returns sorted node/track IDs in `graph` that rely on non-portable host assets (external
/// `Vst3`/`Clap` plugins other than embedded `TonaRack`, or neural `Voice(model: ...)` tracks).
#[must_use]
pub fn select_nonportable_track_ids(
    graph: &CompiledGraph,
    caps: &RequiredCapabilities,
) -> Vec<String> {
    let mut ids = BTreeSet::new();
    for plugin in &caps.plugins {
        if !plugin.is_embedded_tonarack {
            ids.insert(plugin.node_id.clone());
        }
    }
    for (node_id, node) in &graph.nodes {
        let requested = node
            .params
            .get("voice_requested_model")
            .or_else(|| node.params.get("voice_model"))
            .and_then(serde_json::Value::as_str);
        if requested.and_then(classify_voice_tag).is_some() {
            ids.insert(node_id.clone());
        }
    }
    ids.into_iter().collect()
}

fn track_model_lock_info(
    graph: &CompiledGraph,
    track_id: &str,
    lock: &AudioLockManifest,
) -> (Option<String>, Option<String>) {
    let Some(node) = graph.nodes.get(track_id) else {
        return (None, None);
    };
    let Some(raw_model) = node
        .params
        .get("voice_requested_model")
        .or_else(|| node.params.get("voice_model"))
        .and_then(serde_json::Value::as_str)
    else {
        return (None, None);
    };
    let Some((kind_id, _)) = classify_voice_tag(raw_model) else {
        return (None, None);
    };
    let fp = lock
        .models
        .iter()
        .find(|m| m.kind_id == kind_id)
        .map(LockedVocalModel::content_fingerprint_hex);
    (Some(String::from(kind_id)), fp)
}

/// Captures each requested track node's own output to 24-bit FLAC (`frozen/<track>.flac`).
///
/// The capture is taken inside the full mix (see [`render_node_output_tap`]), so parameter
/// modulation and automation on the node are baked in while downstream inserts, sends, sidechain
/// compressors, and the master chain stay live. The bytes are embedded in `tree.samples` and
/// `tree.manifest_json`'s `audio_lock` is updated.
///
/// # Errors
/// Returns an error string if a track does not exist in `graph`, `flacenc` is disabled, duration
/// or sample rate is invalid, or manifest serialization fails.
pub fn freeze_tracks_into_tree(
    tree: &mut ProjectTreeSnapshot,
    graph: &CompiledGraph,
    caps: &RequiredCapabilities,
    track_ids: &[String],
    sample_rate: f32,
    duration_secs: f32,
) -> Result<Vec<String>, String> {
    if track_ids.is_empty() {
        return Ok(Vec::new());
    }
    if !sample_rate.is_finite() || sample_rate < MIN_FREEZE_SAMPLE_RATE_HZ {
        return Err(format!("Invalid freeze sample rate: {sample_rate} Hz"));
    }
    if !duration_secs.is_finite() || duration_secs < MIN_FREEZE_DURATION_SECS {
        return Err(format!("Invalid freeze duration: {duration_secs} s"));
    }

    let unavailable = tracks_unavailable_on_host(graph, caps);
    let mut dedup_tracks = Vec::with_capacity(track_ids.len());
    for raw in track_ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if !graph.nodes.contains_key(id) {
            return Err(format!(
                "Cannot freeze unknown track '{id}': node not found in compiled graph"
            ));
        }
        if unavailable.contains(id) {
            return Err(format!(
                "Cannot freeze track '{id}': its plugin or neural model is unavailable on this host, so the stem would record a stand-in. Freeze on a host that renders it live."
            ));
        }
        if !dedup_tracks.iter().any(|existing: &String| existing == id) {
            dedup_tracks.push(id.to_string());
        }
    }

    let stamped_lock = stamp_tree_audio_lock(tree, caps)?;
    let mut manifest = parse_tree_manifest(tree)?;
    manifest.audio_lock = stamped_lock;
    let sr_u32 = sample_rate.round() as u32;
    let mut written_paths = Vec::with_capacity(dedup_tracks.len());
    let mut used_paths_lower: BTreeSet<String> = manifest
        .audio_lock
        .frozen_stems
        .iter()
        .filter(|(existing_tid, _)| !dedup_tracks.iter().any(|t| t == *existing_tid))
        .map(|(_, entry)| entry.sample_path.to_ascii_lowercase())
        .collect();

    for track_id in &dedup_tracks {
        let capture = render_node_output_tap(graph, track_id, sample_rate, duration_secs)?;
        let (left, right) = (capture.left, capture.right);
        let flac_bytes = super::export_and_bundle::encode_stereo_pcm_to_flac(
            &left,
            &right,
            sr_u32,
            FROZEN_FLAC_BITS_PER_SAMPLE,
        )?;
        let base_slug = sanitize_project_tree_slug(Some(track_id));
        let mut rel_path = format!("{FROZEN_STEMS_SUBDIR_PREFIX}{base_slug}.flac");
        let mut suffix = 2_usize;
        while used_paths_lower.contains(&rel_path.to_ascii_lowercase()) {
            rel_path = format!("{FROZEN_STEMS_SUBDIR_PREFIX}{base_slug}_{suffix}.flac");
            suffix += 1;
        }
        used_paths_lower.insert(rel_path.to_ascii_lowercase());
        if let Some(prev) = manifest.audio_lock.frozen_stems.get(track_id)
            && prev.sample_path != rel_path
        {
            tree.samples.remove(&prev.sample_path);
        }
        let source_sha256_hex = compute_track_dependency_digest(tree, track_id);
        let audio_sha256_hex = compute_sha256_bytes_hex(&flac_bytes);
        let (model_kind_id, model_fingerprint_hex) =
            track_model_lock_info(graph, track_id, &manifest.audio_lock);

        let entry = FrozenStemLock {
            sample_path: rel_path.clone(),
            source_sha256_hex,
            engine_version: String::from(TONA_ENGINE_VERSION),
            dsp_profile_version: String::from(TONA_VOCAL_DSP_PROFILE_VERSION),
            model_kind_id,
            model_fingerprint_hex,
            sample_rate_hz: sr_u32,
            channels: FROZEN_STEM_CHANNELS,
            frames: left.len() as u64,
            audio_sha256_hex,
        };
        tree.samples.insert(rel_path.clone(), flac_bytes);
        manifest
            .audio_lock
            .frozen_stems
            .insert(track_id.clone(), entry);
        written_paths.push(rel_path);
    }

    write_tree_manifest(tree, &manifest)?;
    Ok(written_paths)
}

/// Returns every track that cannot render live on this host: its native plugin cannot be
/// loaded, or its neural model is missing (whether or not a fallback renders instead).
#[must_use]
pub fn tracks_unavailable_on_host(
    graph: &CompiledGraph,
    caps: &RequiredCapabilities,
) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for plugin in &caps.plugins {
        if !plugin.available && !plugin.is_embedded_tonarack {
            ids.insert(plugin.node_id.clone());
        }
    }
    for (node_id, node) in &graph.nodes {
        if node.params.contains_key("voice_requested_model") {
            ids.insert(node_id.clone());
            continue;
        }
        let active_model = node
            .params
            .get("voice_model")
            .and_then(serde_json::Value::as_str);
        if let Some((kind_id, _)) = active_model.and_then(classify_voice_tag)
            && caps
                .vocal_models
                .iter()
                .any(|m| m.kind_id == kind_id && !m.installed)
        {
            ids.insert(node_id.clone());
        }
    }
    ids
}

/// Substitutes SHA-256-verified `frozen/<track>.flac` stems into `graph` for unavailable tracks.
///
/// A track qualifies when its native plugin (`Vst3`/`Clap`) or primary neural `Voice` model is
/// unavailable on this host. A sampler playing the stem takes over every outgoing audio and
/// sidechain connection of the original node, so the rest of the signal path is unchanged.
/// Returns the substituted `(track_id, sample_path)` pairs.
///
/// Stale, missing, or corrupt frozen stems are never substituted silently.
///
/// # Errors
/// Returns an error string if `project.json` is invalid JSON or a verified FLAC stem fails to
/// decode.
pub fn apply_verified_frozen_stems_for_unavailable_tracks(
    graph: &mut CompiledGraph,
    tree: &ProjectTreeSnapshot,
    caps: &RequiredCapabilities,
) -> Result<Vec<(String, String)>, String> {
    let audit = audit_tree_audio_lock(tree)?;
    if audit.frozen_stems.is_empty() {
        return Ok(Vec::new());
    }
    let unavailable = tracks_unavailable_on_host(graph, caps);
    if unavailable.is_empty() {
        return Ok(Vec::new());
    }

    let fresh_by_track: BTreeMap<&str, &str> = audit
        .frozen_stems
        .iter()
        .filter(|entry| entry.status == FrozenStemStatus::Fresh)
        .map(|entry| (entry.track_id.as_str(), entry.sample_path.as_str()))
        .collect();

    let loop_beats = graph.loop_length_beats.max(MIN_FREEZE_LOOP_BEATS);
    let mut substituted = Vec::new();

    for track_id in unavailable {
        let Some(&sample_path) = fresh_by_track.get(track_id.as_str()) else {
            continue;
        };
        let Some(flac_bytes) = tree.samples.get(sample_path) else {
            continue;
        };
        let decoded = decode_frozen_flac_to_sample_buffer(flac_bytes, sample_path)?;
        let frame_count = decoded.data.len() / decoded.channels.max(1);
        let dur_secs = if decoded.sample_rate > 0.0 {
            f64::from(frame_count as f32 / decoded.sample_rate)
        } else {
            0.0
        };

        // Silence and disconnect the unavailable track's live generator node.
        if let Some(orig) = graph.nodes.get_mut(&track_id) {
            orig.params.remove(PARAM_SAMPLE);
            orig.params
                .insert(String::from(PARAM_MUTED), serde_json::Value::Bool(true));
            orig.params
                .insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0));
        }
        let frozen_node_id = format!("{FROZEN_NODE_PREFIX}{track_id}");
        for conn in &mut graph.connections {
            if !conn.is_modulation && conn.source_id == track_id {
                conn.source_id.clone_from(&frozen_node_id);
                conn.source_port = None;
            }
        }
        graph
            .events
            .retain(|ev| ev.target_id != track_id || ev.event_type != EVENT_NOTE_ON);

        let buffer_key = format!("{FROZEN_SAMPLE_PREFIX}{track_id}");
        graph.sample_buffers.insert(buffer_key.clone(), decoded);

        let stem_beats = if dur_secs > 0.0 {
            dur_secs * (graph.bpm.max(1.0) / SECONDS_PER_MINUTE)
        } else {
            loop_beats
        };
        let clip_beats = loop_beats.max(stem_beats);

        let mut params = HashMap::new();
        params.insert(
            String::from(PARAM_SAMPLE),
            serde_json::Value::String(buffer_key.clone()),
        );
        params.insert(
            String::from(PARAM_TYPE),
            serde_json::Value::from(PARAM_SAMPLE),
        );
        params.insert(String::from(PARAM_ATTACK), serde_json::Value::from(0.0));
        params.insert(
            String::from(PARAM_DECAY),
            serde_json::Value::from(dur_secs + FROZEN_DECAY_TAIL_SECS),
        );
        params.insert(String::from(PARAM_SUSTAIN), serde_json::Value::from(1.0));
        params.insert(
            String::from(PARAM_RELEASE),
            serde_json::Value::from(FROZEN_RELEASE_SECS),
        );
        params.insert(
            String::from(PARAM_GAIN),
            serde_json::Value::from(FROZEN_SAMPLER_UNITY_GAIN),
        );

        graph.nodes.insert(
            frozen_node_id.clone(),
            AudioNodeConfig {
                id: frozen_node_id.clone(),
                module_type: String::from(MODULE_SAMPLER),
                params,
            },
        );
        let mut ev_params = HashMap::new();
        ev_params.insert(
            String::from(PARAM_SAMPLE),
            serde_json::Value::String(buffer_key),
        );
        ev_params.insert(
            String::from(PARAM_WARP),
            serde_json::Value::from(WARP_OFF_TAG),
        );
        ev_params.insert(
            String::from(PARAM_NOTE),
            serde_json::Value::from(FROZEN_NOTE_UNITY_MIDI),
        );
        ev_params.insert(String::from(PARAM_VELOCITY), serde_json::Value::from(1.0));
        ev_params.insert(
            String::from(PARAM_DURATION_BEATS),
            serde_json::Value::from(clip_beats),
        );
        graph.events.push(ScheduledEvent {
            time_in_beats: 0.0,
            target_id: frozen_node_id,
            event_type: String::from(EVENT_NOTE_ON),
            params: ev_params,
            source_spans: Vec::new(),
        });

        substituted.push((track_id, sample_path.to_string()));
    }

    Ok(substituted)
}

#[cfg(all(feature = "std", feature = "symphonia"))]
fn decode_frozen_flac_to_sample_buffer(
    flac_bytes: &[u8],
    sample_path: &str,
) -> Result<crate::runtime::SampleBuffer, String> {
    let reader = audio_engine::io::AudioFileReader::from_bytes(flac_bytes, Some("flac"))
        .map_err(|err| format!("Failed decoding frozen stem '{sample_path}': {err}"))?;
    if reader.data.is_empty() {
        return Err(format!("Frozen stem '{sample_path}' decoded zero samples"));
    }
    Ok(crate::runtime::SampleBuffer {
        sample_rate: reader.sample_rate as f32,
        channels: usize::from(reader.channels.max(1)),
        data: reader.data,
        slices: Vec::new(),
    })
}

#[cfg(not(all(feature = "std", feature = "symphonia")))]
fn decode_frozen_flac_to_sample_buffer(
    _flac_bytes: &[u8],
    sample_path: &str,
) -> Result<crate::runtime::SampleBuffer, String> {
    Err(format!(
        "Cannot decode frozen FLAC stem '{sample_path}' without Cargo features `std` and `symphonia`"
    ))
}

/// Packages a [`ProjectTreeSnapshot`] (including `project.json` `audio_lock`, sidecar
/// `patches/*.tonarack.json`, `samples/*`, and `frozen/*.flac`) into a seekable `.tona` v3 bundle.
///
/// # Errors
/// Returns an error string if Zstd compression or V3 header/TOC encoding fails.
pub fn package_project_tree_bundle_v3(tree: &ProjectTreeSnapshot) -> Result<Vec<u8>, String> {
    let ws = tree.to_tona_workspace();
    SeekableTonaBundle::package_v3_with_patches(&ws, &tree.patch_files, &tree.samples)
}

#[cfg(all(
    test,
    feature = "std",
    feature = "flacenc",
    feature = "symphonia",
    feature = "pack-archive"
))]
mod tests {
    use super::*;
    use crate::{
        compile,
        runtime::AudioRuntime,
        workspace::{
            TonaBundleCompression, TonaBundleReader, build_canonical_project_tree,
            unpack_tona_bundle_v3_to_tree,
        },
    };

    const NULL_TEST_SAMPLE_RATE: f32 = 24_000.0;
    const NULL_TEST_ONE_LOOP_SECS: f32 = 2.0;
    const NULL_TEST_TWO_LOOPS_SECS: f32 = 4.0;
    /// 24-bit FLAC quantization sits near -125 dB relative; leave margin above it.
    const NULL_RESIDUAL_CEILING_DB: f64 = -100.0;
    /// Across a loop restart the stem replays from its start, so only release tails differ.
    const LOOP_RESTART_RESIDUAL_CEILING_DB: f64 = -30.0;
    const NULL_TEST_TRACK: &str = "lead";

    const NULL_SRC_SOLO: &str = r#"
bpm: 120
lead = Saw(cutoff: 1400hz)
#intro 1bar {
    lead [C4@0.9:4 E4@0.9:4 G4@0.9:4 C5@0.9:4]
}
"#;
    const NULL_SRC_TWO_TRACKS: &str = r#"
bpm: 120
kick = Drum()
lead = Saw(cutoff: 1400hz)
#intro 1bar {
    kick [X _ X _]
    lead [C4@0.9:4 E4@0.9:4 G4@0.9:4 C5@0.9:4]
}
"#;
    const NULL_SRC_INSERT_AND_SIDECHAIN: &str = r#"
bpm: 120
kick = Drum()
lead = Saw(cutoff: 1400hz).reverb(mix: 0.3)
kick.duck(lead, amount: 0.7, release: 100ms)
#intro 1bar {
    kick [X _ X _]
    lead [C4@0.9:4 E4@0.9:4 G4@0.9:4 C5@0.9:4]
}
"#;

    fn rms(samples: &[f32]) -> f64 {
        (samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
    }

    /// Marks `track` as needing a neural model this host lacks, the same graph state the
    /// compiler emits when a `Voice(model:, fallback:)` falls back.
    fn mark_track_unavailable(graph: &mut CompiledGraph, track: &str) {
        graph
            .nodes
            .get_mut(track)
            .expect("track node exists")
            .params
            .insert(
                String::from("voice_requested_model"),
                serde_json::Value::from("flm_rvq"),
            );
    }

    /// Returns the full-mix residual of frozen-stem playback against the live render, in dB
    /// relative to the live mix level.
    fn frozen_vs_live_residual_db(src: &str, secs: f32) -> f64 {
        let compiled = compile(src);
        let caps = compiled.required_capabilities();
        let graph = compiled.graph.expect("graph compiles");
        let mut tree =
            build_canonical_project_tree(src, &BTreeMap::new(), &BTreeMap::new(), Some("null"))
                .expect("build project tree");
        freeze_tracks_into_tree(
            &mut tree,
            &graph,
            &caps,
            &[String::from(NULL_TEST_TRACK)],
            NULL_TEST_SAMPLE_RATE,
            secs,
        )
        .expect("freeze track");

        let mut live_rt = AudioRuntime::new(NULL_TEST_SAMPLE_RATE);
        live_rt.load_graph(graph.clone(), false);
        let (live_l, live_r) = live_rt.render_offline(secs);

        let mut frozen_graph = graph;
        mark_track_unavailable(&mut frozen_graph, NULL_TEST_TRACK);
        let swapped =
            apply_verified_frozen_stems_for_unavailable_tracks(&mut frozen_graph, &tree, &caps)
                .expect("substitute frozen stem");
        assert_eq!(swapped.len(), 1);
        let mut frozen_rt = AudioRuntime::new(NULL_TEST_SAMPLE_RATE);
        frozen_rt.load_graph(frozen_graph, false);
        let (frozen_l, frozen_r) = frozen_rt.render_offline(secs);

        let live_level = rms(&live_l).max(rms(&live_r));
        assert!(live_level > 0.01, "live mix must be audible: {live_level}");
        let diff_l: Vec<f32> = live_l.iter().zip(&frozen_l).map(|(a, b)| a - b).collect();
        let diff_r: Vec<f32> = live_r.iter().zip(&frozen_r).map(|(a, b)| a - b).collect();
        let residual = rms(&diff_l).max(rms(&diff_r));
        20.0 * (residual / live_level).max(f64::MIN_POSITIVE).log10()
    }

    #[test]
    fn frozen_stem_playback_nulls_against_live_mix() {
        for (label, src) in [
            ("solo", NULL_SRC_SOLO),
            ("two_tracks", NULL_SRC_TWO_TRACKS),
            ("insert_and_sidechain", NULL_SRC_INSERT_AND_SIDECHAIN),
        ] {
            let one_loop = frozen_vs_live_residual_db(src, NULL_TEST_ONE_LOOP_SECS);
            let two_loops = frozen_vs_live_residual_db(src, NULL_TEST_TWO_LOOPS_SECS);
            println!("{label}: one loop {one_loop:.1} dB, two loops {two_loops:.1} dB");
            assert!(
                one_loop < NULL_RESIDUAL_CEILING_DB,
                "{label}: frozen playback must null against live, residual {one_loop:.1} dB"
            );
            assert!(
                two_loops < LOOP_RESTART_RESIDUAL_CEILING_DB,
                "{label}: frozen playback drifts across loop restart, residual {two_loops:.1} dB"
            );
        }
    }

    #[test]
    fn freeze_bundle_v3_roundtrip_substitution_and_stale_corrupt_rejection() {
        let src = r#"
bpm: 120
lead = Saw(cutoff: 1400hz)
#intro 1bar {
    lead [C4@0.9:4 E4@0.9:4 G4@0.9:4 C5@0.9:4]
}
"#;
        let compiled = compile(src);
        let caps = compiled.required_capabilities();
        let graph = compiled.graph.expect("graph compiles");
        let mut tree = build_canonical_project_tree(
            src,
            &BTreeMap::new(),
            &BTreeMap::new(),
            Some("freeze_rt"),
        )
        .expect("build project tree");

        let frozen = freeze_tracks_into_tree(
            &mut tree,
            &graph,
            &caps,
            &[String::from("lead")],
            24_000.0,
            2.0,
        )
        .expect("freeze lead track");
        assert_eq!(frozen, vec![String::from("frozen/lead.flac")]);

        let bundle_bytes = package_project_tree_bundle_v3(&tree).expect("package v3 bundle");
        let reader = TonaBundleReader::open(&bundle_bytes).expect("open v3 TOC");
        let toc_entry = reader
            .index
            .entries
            .iter()
            .find(|e| e.name == "frozen/lead.flac")
            .expect("frozen/lead.flac must exist in TOC");
        assert_eq!(toc_entry.compression, TonaBundleCompression::LosslessFlac24);

        let mut unpacked =
            unpack_tona_bundle_v3_to_tree(&bundle_bytes).expect("unpack v3 bundle cleanly");
        assert!(unpacked.samples.contains_key("frozen/lead.flac"));
        let audit = audit_tree_audio_lock(&unpacked).expect("audit fresh lock");
        assert!(!audit.has_issues(), "expected clean audit, got: {audit:?}");
        assert_eq!(audit.frozen_stems.len(), 1);
        assert_eq!(audit.frozen_stems[0].status, FrozenStemStatus::Fresh);

        // Simulate a host where `lead` is an unavailable native plugin and verify substitution plays real audio.
        let mut unavailable_graph = graph.clone();
        mark_track_unavailable(&mut unavailable_graph, "lead");
        let swapped = apply_verified_frozen_stems_for_unavailable_tracks(
            &mut unavailable_graph,
            &unpacked,
            &caps,
        )
        .expect("substitute fresh frozen stem");
        assert_eq!(
            swapped,
            vec![(String::from("lead"), String::from("frozen/lead.flac"))]
        );

        let mut rt = AudioRuntime::new(24_000.0);
        rt.load_graph(unavailable_graph, false);
        let (l, r) = rt.render_offline(2.0);
        let rms_l =
            (l.iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / l.len() as f64).sqrt();
        let rms_r =
            (r.iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / r.len() as f64).sqrt();
        assert!(
            rms_l > 0.01 && rms_r > 0.01,
            "frozen playback must be audible: L={rms_l}, R={rms_r}"
        );

        // Mutate track source -> must detect Stale and refuse substitution.
        if let Some(track_src) = unpacked.track_files.get_mut("tracks/lead.tona") {
            *track_src = track_src.replace("C4", "D4");
        } else {
            unpacked.main_source = unpacked.main_source.replace("C4", "D4");
        }
        let stale_audit = audit_tree_audio_lock(&unpacked).expect("audit stale lock");
        assert!(stale_audit.has_issues());
        assert_eq!(stale_audit.frozen_stems[0].status, FrozenStemStatus::Stale);

        // Corrupt FLAC bytes -> must detect DigestMismatch.
        if let Some(bytes) = unpacked.samples.get_mut("frozen/lead.flac") {
            bytes[0] ^= 0xFF;
        }
        let corrupt_audit = audit_tree_audio_lock(&unpacked).expect("audit corrupt lock");
        assert_eq!(
            corrupt_audit.frozen_stems[0].status,
            FrozenStemStatus::DigestMismatch
        );
    }

    #[test]
    fn swapped_local_model_marks_stem_stale_and_colliding_track_slugs_disambiguate() {
        let old_model = LockedVocalModel {
            kind_id: String::from("pocket_tts"),
            repo_id: String::from("kyutai/pocket-tts-without-voice-cloning"),
            revision: String::from("rev_old"),
            files: BTreeMap::from([(
                String::from("tts_b6369a24.safetensors"),
                String::from("1111"),
            )]),
        };
        let upgraded_model = LockedVocalModel {
            kind_id: String::from("pocket_tts"),
            repo_id: String::from("kyutai/pocket-tts-without-voice-cloning"),
            revision: String::from("rev_new"),
            files: BTreeMap::from([(
                String::from("tts_b6369a24.safetensors"),
                String::from("2222"),
            )]),
        };
        let mut lock = AudioLockManifest::current_header();
        lock.models.push(old_model.clone());
        let src_sha =
            compute_project_source_digest([("main.tona", "vox = Voice(model: #pocket_tts)")]);
        let stem = FrozenStemLock {
            sample_path: String::from("frozen/vox.flac"),
            source_sha256_hex: src_sha.clone(),
            engine_version: String::from(TONA_ENGINE_VERSION),
            dsp_profile_version: String::from(TONA_VOCAL_DSP_PROFILE_VERSION),
            model_kind_id: Some(String::from("pocket_tts")),
            model_fingerprint_hex: Some(old_model.content_fingerprint_hex()),
            sample_rate_hz: 24_000,
            channels: 2,
            frames: 24_000,
            audio_sha256_hex: String::from("abcd"),
        };

        // Offline host with 0 installed models falls back to `lock.models` -> Fresh.
        let offline_fp = current_model_fingerprint_for_lock(&lock, &[], &stem);
        assert!(!stem.is_stale(&src_sha, offline_fp.as_deref()));

        // Host with upgraded local model MUST report new fingerprint -> Stale (not masked by `lock.models`).
        let upgraded_fp = current_model_fingerprint_for_lock(&lock, &[upgraded_model], &stem);
        assert!(
            stem.is_stale(&src_sha, upgraded_fp.as_deref()),
            "local model upgrade must mark frozen stem stale instead of falling back to lock.models"
        );

        // Colliding slugs (`vox_1` and `vox-1` or case variants) must disambiguate instead of overwriting.
        let src = r#"
bpm: 120
Lead = Saw(cutoff: 1200hz)
lead = Saw(cutoff: 1600hz)
#intro 1bar {
    Lead [C4 _ _ _]
    lead [G4 _ _ _]
}
"#;
        let compiled = compile(src);
        let caps = compiled.required_capabilities();
        let graph = compiled.graph.expect("graph compiles");
        let mut tree = build_canonical_project_tree(
            src,
            &BTreeMap::new(),
            &BTreeMap::new(),
            Some("slug_collide"),
        )
        .expect("build tree");
        let paths = freeze_tracks_into_tree(
            &mut tree,
            &graph,
            &caps,
            &[String::from("Lead"), String::from("lead")],
            24_000.0,
            1.0,
        )
        .expect("freeze colliding tracks");
        assert_eq!(
            paths,
            vec![
                String::from("frozen/lead.flac"),
                String::from("frozen/lead_2.flac"),
            ]
        );
        let audit = audit_tree_audio_lock(&tree).expect("audit both stems");
        assert!(
            !audit.has_issues(),
            "both colliding tracks must verify fresh: {audit:?}"
        );
        assert_eq!(audit.frozen_stems.len(), 2);
    }
}
