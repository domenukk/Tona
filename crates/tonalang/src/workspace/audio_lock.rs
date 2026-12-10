//! Reproducible audio version locking and content-addressed frozen stem metadata (`project.json`).
//!
//! Tracks `engine_version`, vocal DSP profile version, pinned neural model repository revisions
//! and file SHA-256 digests, plus optional frozen `LosslessFlac24` track stems stored under
//! `frozen/<track>.flac` inside modular project trees and `.tona` v3 bundles.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::compute_sha256_bytes_hex;

/// Directory prefix for content-addressed frozen stems inside a project tree / `.tona` v3 bundle.
pub const FROZEN_STEMS_SUBDIR_PREFIX: &str = "frozen/";
/// Current `tonalang` crate / engine semantic version string.
pub const TONA_ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Current built-in vocal DSP cache/profile identifier (`#formant` + `TechSinger` SVS schema).
pub const TONA_VOCAL_DSP_PROFILE_VERSION: &str = "formant_v7+svs_v19";

/// Pinned neural vocal model entry stored inside [`AudioLockManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedVocalModel {
    /// Canonical model identifier (`pocket_tts`, `techsinger_svs`).
    pub kind_id: String,
    /// Hugging Face `<owner>/<repo>` identifier.
    pub repo_id: String,
    /// Pinned Git revision (40-char commit SHA recommended for reproducibility).
    pub revision: String,
    /// Sorted map of repository-relative file path -> lowercase 64-char hex SHA-256 digest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

impl LockedVocalModel {
    /// Computes a deterministic 64-char SHA-256 fingerprint over `repo_id`, `revision`, and all
    /// pinned `(rel_path, sha256_hex)` pairs.
    #[must_use]
    pub fn content_fingerprint_hex(&self) -> String {
        let mut payload = Vec::with_capacity(
            self.kind_id.len() + self.repo_id.len() + self.revision.len() + self.files.len() * 80,
        );
        payload.extend_from_slice(self.kind_id.as_bytes());
        payload.push(0);
        payload.extend_from_slice(self.repo_id.as_bytes());
        payload.push(0);
        payload.extend_from_slice(self.revision.as_bytes());
        payload.push(0);
        for (path, digest) in &self.files {
            payload.extend_from_slice(path.as_bytes());
            payload.push(b'=');
            payload.extend_from_slice(digest.as_bytes());
            payload.push(b'\n');
        }
        compute_sha256_bytes_hex(&payload)
    }
}

/// Metadata for a single frozen track stem stored inside a project tree / `.tona` v3 bundle.
///
/// Allows hosts lacking a native VST3/CLAP/AU plugin or a large neural vocal checkpoint (such as
/// browsers, mobile devices, or offline machines) to play back the exact rendered stem while
/// flagging staleness whenever the project source or model digest changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenStemLock {
    /// Relative asset path inside the project tree / bundle (e.g. `frozen/lead_vox.flac`).
    pub sample_path: String,
    /// [`super::compute_track_dependency_digest`] over song-wide settings/structure, the track's
    /// transitive upstream dependencies, referenced patches, and referenced audio samples when
    /// frozen (falling back to [`compute_project_source_digest`] if parsing fails).
    pub source_sha256_hex: String,
    /// Engine version used to render this stem.
    pub engine_version: String,
    /// Built-in vocal DSP profile version used when frozen.
    pub dsp_profile_version: String,
    /// Optional canonical neural model kind identifier (e.g. `pocket_tts` or `techsinger_svs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_kind_id: Option<String>,
    /// Optional neural model fingerprint (`LockedVocalModel::content_fingerprint_hex`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_fingerprint_hex: Option<String>,
    /// Output sample rate in Hz (e.g. `48_000`).
    pub sample_rate_hz: u32,
    /// Channel count (`1` = mono, `2` = stereo).
    pub channels: u16,
    /// Number of audio sample frames in the frozen stem.
    pub frames: u64,
    /// SHA-256 hex digest of the stored audio file bytes.
    pub audio_sha256_hex: String,
}

impl FrozenStemLock {
    /// Returns `true` when the frozen stem no longer matches the current project source digest
    /// or model fingerprint.
    #[must_use]
    pub fn is_stale(
        &self,
        current_source_sha256: &str,
        current_model_fingerprint: Option<&str>,
    ) -> bool {
        if !self
            .source_sha256_hex
            .eq_ignore_ascii_case(current_source_sha256.trim())
        {
            return true;
        }
        match (
            self.model_fingerprint_hex.as_deref(),
            current_model_fingerprint,
        ) {
            (Some(locked), Some(cur)) => !locked.eq_ignore_ascii_case(cur.trim()),
            (Some(_), None) | (None, Some(_)) => true,
            (None, None) => false,
        }
    }
}

/// Classification of a reproducibility mismatch between a locked manifest and the current runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioVersionDriftKind {
    EngineVersionMismatch,
    DspProfileMismatch,
    ModelMissing,
    ModelRevisionMismatch,
    ModelDigestMismatch,
}

/// Single version or digest drift finding reported by [`AudioLockManifest::check_drift`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioVersionDrift {
    pub kind: AudioVersionDriftKind,
    pub subject: String,
    pub expected: String,
    pub actual: String,
    pub message: String,
}

/// Reproducible audio version lock embedded optionally inside `project.json` ([`super::ProjectManifest`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioLockManifest {
    /// `tonalang` engine version that saved or locked this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_version: Option<String>,
    /// Built-in vocal DSP profile version (e.g. `formant_v7+svs_v19`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsp_profile_version: Option<String>,
    /// Pinned neural model checkpoints referenced by the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<LockedVocalModel>,
    /// Optional content-addressed frozen track stems (`track_id -> FrozenStemLock`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub frozen_stems: BTreeMap<String, FrozenStemLock>,
}

impl AudioLockManifest {
    /// Returns `true` when no version header, model lock, or frozen stem is recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.engine_version.is_none()
            && self.dsp_profile_version.is_none()
            && self.models.is_empty()
            && self.frozen_stems.is_empty()
    }

    /// Creates an [`AudioLockManifest`] stamped with the running engine and DSP profile versions.
    #[must_use]
    pub fn current_header() -> Self {
        Self {
            engine_version: Some(String::from(TONA_ENGINE_VERSION)),
            dsp_profile_version: Some(String::from(TONA_VOCAL_DSP_PROFILE_VERSION)),
            models: Vec::new(),
            frozen_stems: BTreeMap::new(),
        }
    }

    /// Compares this lock manifest against the active engine version, DSP profile version, and
    /// locally installed model locks, returning every detected drift item.
    #[must_use]
    pub fn check_drift(
        &self,
        current_engine: &str,
        current_dsp: &str,
        installed_models: &[LockedVocalModel],
    ) -> Vec<AudioVersionDrift> {
        let mut drifts = Vec::new();
        if let Some(ref locked_engine) = self.engine_version
            && locked_engine != current_engine
        {
            drifts.push(AudioVersionDrift {
                kind: AudioVersionDriftKind::EngineVersionMismatch,
                subject: String::from("engine_version"),
                expected: locked_engine.clone(),
                actual: String::from(current_engine),
                message: format!(
                    "Project locked for engine {locked_engine}, running {current_engine}"
                ),
            });
        }
        if let Some(ref locked_dsp) = self.dsp_profile_version
            && locked_dsp != current_dsp
        {
            drifts.push(AudioVersionDrift {
                kind: AudioVersionDriftKind::DspProfileMismatch,
                subject: String::from("dsp_profile_version"),
                expected: locked_dsp.clone(),
                actual: String::from(current_dsp),
                message: format!(
                    "Project locked for vocal DSP profile '{locked_dsp}', running '{current_dsp}'"
                ),
            });
        }
        for locked in &self.models {
            let Some(active) = installed_models
                .iter()
                .find(|m| m.kind_id == locked.kind_id)
            else {
                drifts.push(AudioVersionDrift {
                    kind: AudioVersionDriftKind::ModelMissing,
                    subject: locked.kind_id.clone(),
                    expected: format!("{}@{}", locked.repo_id, locked.revision),
                    actual: String::from("<missing>"),
                    message: format!(
                        "Locked vocal model '{}' ({}@{}) is not installed locally",
                        locked.kind_id, locked.repo_id, locked.revision
                    ),
                });
                continue;
            };
            if active.revision != locked.revision {
                drifts.push(AudioVersionDrift {
                    kind: AudioVersionDriftKind::ModelRevisionMismatch,
                    subject: locked.kind_id.clone(),
                    expected: locked.revision.clone(),
                    actual: active.revision.clone(),
                    message: format!(
                        "Vocal model '{}' revision changed: locked {}, active {}",
                        locked.kind_id, locked.revision, active.revision
                    ),
                });
            }
            for (rel_path, expected_sha) in &locked.files {
                match active.files.get(rel_path) {
                    Some(actual_sha) if actual_sha.eq_ignore_ascii_case(expected_sha) => {}
                    Some(actual_sha) => {
                        drifts.push(AudioVersionDrift {
                            kind: AudioVersionDriftKind::ModelDigestMismatch,
                            subject: format!("{}:{rel_path}", locked.kind_id),
                            expected: expected_sha.clone(),
                            actual: actual_sha.clone(),
                            message: format!(
                                "Digest drift on '{}/{rel_path}': expected {expected_sha}, got {actual_sha}",
                                locked.kind_id
                            ),
                        });
                    }
                    None => {
                        drifts.push(AudioVersionDrift {
                            kind: AudioVersionDriftKind::ModelDigestMismatch,
                            subject: format!("{}:{rel_path}", locked.kind_id),
                            expected: expected_sha.clone(),
                            actual: String::from("<missing>"),
                            message: format!(
                                "Locked model file '{}/{rel_path}' missing locally",
                                locked.kind_id
                            ),
                        });
                    }
                }
            }
        }
        drifts
    }
}

/// Verification status of a single frozen stem inside a project tree or `.tona` v3 bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrozenStemStatus {
    /// Bundled FLAC exists, matches its SHA-256 digest, and matches the current track source + model.
    Fresh,
    /// Bundled FLAC is intact, but the track's source or locked model fingerprint has changed.
    Stale,
    /// `project.json` lists the frozen stem, but the audio file is absent from the project tree.
    MissingFile,
    /// Bundled FLAC bytes failed SHA-256 integrity verification.
    DigestMismatch,
}

/// Audit outcome for a single frozen track stem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenStemAuditEntry {
    pub track_id: String,
    pub sample_path: String,
    pub status: FrozenStemStatus,
    pub message: String,
}

/// Complete verification summary of a project's [`AudioLockManifest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioLockAudit {
    /// Engine, DSP profile, and neural model revision/digest drift items.
    pub drifts: Vec<AudioVersionDrift>,
    /// Integrity and staleness results for every recorded frozen stem.
    pub frozen_stems: Vec<FrozenStemAuditEntry>,
}

impl AudioLockAudit {
    /// Returns `true` when any version/digest drift or non-fresh frozen stem was detected.
    #[must_use]
    pub fn has_issues(&self) -> bool {
        !self.drifts.is_empty()
            || self
                .frozen_stems
                .iter()
                .any(|entry| entry.status != FrozenStemStatus::Fresh)
    }

    /// Returns human-readable warning lines for every drift item and non-fresh frozen stem.
    #[must_use]
    pub fn issue_messages(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.drifts.len() + self.frozen_stems.len());
        for d in &self.drifts {
            out.push(d.message.clone());
        }
        for s in &self.frozen_stems {
            if s.status != FrozenStemStatus::Fresh {
                out.push(s.message.clone());
            }
        }
        out
    }
}

/// Domain-separation prefix for [`compute_project_source_digest`].
const PROJECT_SOURCE_DIGEST_DOMAIN: &[u8] = b"tona-project-source-v1\0";

/// Computes the SHA-256 hex digest of a project's complete source.
///
/// `files` are `(relative path, content)` pairs for every `.tona` source and patch file. Paths
/// and contents are length-prefixed and sorted by path, so the digest is independent of
/// iteration order and unambiguous for any combination of names and contents.
#[must_use]
pub fn compute_project_source_digest<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let mut sorted: Vec<(&str, &str)> = files.into_iter().collect();
    sorted.sort_unstable();
    let mut buf = Vec::from(PROJECT_SOURCE_DIGEST_DOMAIN);
    for (path, content) in sorted {
        buf.extend_from_slice(&(path.len() as u64).to_le_bytes());
        buf.extend_from_slice(path.as_bytes());
        buf.extend_from_slice(&(content.len() as u64).to_le_bytes());
        buf.extend_from_slice(content.as_bytes());
    }
    compute_sha256_bytes_hex(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_lock_detects_engine_dsp_model_and_stem_drift() {
        let mut files = BTreeMap::new();
        files.insert(
            String::from("tts_b6369a24.safetensors"),
            String::from("aaaa"),
        );
        let locked_model = LockedVocalModel {
            kind_id: String::from("pocket_tts"),
            repo_id: String::from("kyutai/pocket-tts-without-voice-cloning"),
            revision: String::from("0fc18535ef60b43603130f82832a2b6dbbe6b04b"),
            files,
        };
        let lock = AudioLockManifest {
            engine_version: Some(String::from("0.1.0")),
            dsp_profile_version: Some(String::from("formant_v6+svs_v19")),
            models: vec![locked_model.clone()],
            frozen_stems: BTreeMap::new(),
        };
        assert!(!lock.is_empty());

        let clean = lock.check_drift(
            "0.1.0",
            "formant_v6+svs_v19",
            std::slice::from_ref(&locked_model),
        );
        assert!(clean.is_empty(), "expected zero drift, got: {clean:?}");

        let mut modified_model = locked_model.clone();
        modified_model.revision = String::from("deadbeef");
        modified_model.files.insert(
            String::from("tts_b6369a24.safetensors"),
            String::from("bbbb"),
        );
        let drifts = lock.check_drift("0.2.0", "formant_v7+svs_v19", &[modified_model]);
        assert_eq!(drifts.len(), 4);
        assert_eq!(drifts[0].kind, AudioVersionDriftKind::EngineVersionMismatch);
        assert_eq!(drifts[1].kind, AudioVersionDriftKind::DspProfileMismatch);
        assert_eq!(drifts[2].kind, AudioVersionDriftKind::ModelRevisionMismatch);
        assert_eq!(drifts[3].kind, AudioVersionDriftKind::ModelDigestMismatch);

        let src_hash = compute_project_source_digest([("main.tona", "lead_vox = Voice()")]);
        assert_eq!(
            compute_project_source_digest([("a.tona", "x"), ("b.tona", "y")]),
            compute_project_source_digest([("b.tona", "y"), ("a.tona", "x")]),
            "digest must not depend on iteration order"
        );
        assert_ne!(
            compute_project_source_digest([("a.tona", "xy"), ("b.tona", "")]),
            compute_project_source_digest([("a.tona", "x"), ("b.tona", "y")]),
            "content must not be able to shift between files"
        );
        let stem = FrozenStemLock {
            sample_path: format!("{FROZEN_STEMS_SUBDIR_PREFIX}lead_vox.flac"),
            source_sha256_hex: src_hash.clone(),
            engine_version: String::from("0.1.0"),
            dsp_profile_version: String::from("formant_v7+svs_v19"),
            model_kind_id: Some(locked_model.kind_id.clone()),
            model_fingerprint_hex: Some(locked_model.content_fingerprint_hex()),
            sample_rate_hz: 48_000,
            channels: 2,
            frames: 96_000,
            audio_sha256_hex: String::from("cccc"),
        };
        assert!(!stem.is_stale(&src_hash, Some(&locked_model.content_fingerprint_hex())));
        assert!(stem.is_stale("different", Some(&locked_model.content_fingerprint_hex())));
        assert!(stem.is_stale(&src_hash, Some("other_model_fp")));
        assert!(stem.is_stale(&src_hash, None));
    }
}
