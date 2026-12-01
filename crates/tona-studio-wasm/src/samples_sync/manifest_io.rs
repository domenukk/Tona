//! Lightweight v2 sample CAS manifest serialization, migration, and store hydration (`M39.4`, `M40.1`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use tonalang::workspace::compute_sha256_bytes_hex;

use super::{
    DEFAULT_SAMPLE_RATE_HZ, PersistedSampleBlobEntry, SAMPLES_MANIFEST_BLOB_NAME,
    SAMPLES_MANIFEST_VERSION_V2, SamplesManifestDto, decode_hex_bytes,
};
use crate::{idb_store::IdbRecord, opfs_store::normalize_sha256_hex, worker::WasmStudioWorker};

impl WasmStudioWorker {
    /// Serializes lightweight v2 sample CAS metadata (`{ name, sha256, byte_len, sample_rate, channels }`,
    /// ZERO `wav_hex` / `wav_bytes` bloat) and updates OPFS + `IndexedDB` stores (`M39.4`, `M40.1`).
    pub fn save_samples_manifest_json(&mut self) -> String {
        let json = self.build_samples_manifest_json();
        self.write_samples_manifest_json_to_stores(&json);
        json
    }

    pub(crate) fn build_samples_manifest_json(&self) -> String {
        let mut merged: BTreeMap<String, PersistedSampleBlobEntry> = BTreeMap::new();
        if let Some(index) = self.opfs.active_sample_cas_index() {
            for (name, meta) in index {
                merged.insert(
                    name.clone(),
                    PersistedSampleBlobEntry {
                        name: name.clone(),
                        sha256: meta.sha256.clone(),
                        byte_len: meta.byte_len,
                        sample_rate: meta.sample_rate,
                        channels: meta.channels,
                        wav_hex: String::new(),
                        wav_bytes: Vec::new(),
                    },
                );
            }
        }
        for (name, bytes) in &self.sample_wav_blobs {
            if merged.contains_key(name) || bytes.is_empty() {
                continue;
            }
            let sha256 = compute_sha256_bytes_hex(bytes);
            let lower = name.to_ascii_lowercase();
            let meta = self
                .sample_bank
                .get(name)
                .or_else(|| self.sample_bank.get(&lower));
            let sample_rate = meta.map_or(DEFAULT_SAMPLE_RATE_HZ as u32, |b| {
                b.sample_rate.round().max(1.0) as u32
            });
            let channels = meta.map_or(1u16, |b| {
                b.channels.max(1).min(usize::from(u16::MAX)) as u16
            });
            merged.insert(
                name.clone(),
                PersistedSampleBlobEntry {
                    name: name.clone(),
                    sha256,
                    byte_len: bytes.len(),
                    sample_rate,
                    channels,
                    wav_hex: String::new(),
                    wav_bytes: Vec::new(),
                },
            );
        }
        let dto = SamplesManifestDto {
            version: SAMPLES_MANIFEST_VERSION_V2,
            project_id: self.project_id.clone(),
            samples: merged.into_values().collect(),
        };
        serde_json::to_string(&dto).unwrap_or_else(|err| {
            tracing::error!("build_samples_manifest_json serialization error: {err}");
            String::from("{\"version\":2,\"samples\":[]}")
        })
    }

    pub(crate) fn persist_samples_manifest_to_stores(&mut self) {
        let json = self.build_samples_manifest_json();
        self.write_samples_manifest_json_to_stores(&json);
    }

    fn write_samples_manifest_json_to_stores(&mut self, json: &str) {
        if let Err(err) = self
            .opfs
            .save_named_blob(SAMPLES_MANIFEST_BLOB_NAME, json.as_bytes())
        {
            tracing::warn!("persist_samples_manifest_to_stores OPFS error: {err}");
        }
        let idb_key = self.idb.scoped_key("samples_manifest");
        self.idb.put(IdbRecord::new(
            idb_key,
            self.core.state.revision.0,
            json.as_bytes().to_vec(),
            0.0,
        ));
    }

    /// Consumes the dirty flag if sample blobs changed during a worker dispatch and returns the manifest JSON.
    pub(crate) fn take_dirty_samples_manifest_json(&mut self) -> Option<String> {
        if !self.samples_manifest_dirty {
            return None;
        }
        self.samples_manifest_dirty = false;
        Some(self.save_samples_manifest_json())
    }

    /// Returns manifest entries whose binary CAS blob is not yet cached locally in OPFS or `IndexedDB` (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `manifest_json` cannot be parsed as [`SamplesManifestDto`].
    pub fn find_missing_cas_manifest_entries(
        &self,
        manifest_json: &str,
    ) -> Result<Vec<PersistedSampleBlobEntry>, String> {
        let dto = serde_json::from_str::<SamplesManifestDto>(manifest_json.trim())
            .map_err(|err| format!("Invalid samples manifest JSON: {err}"))?;
        let mut missing = Vec::new();
        for entry in dto.samples {
            if !entry.sha256.is_empty()
                && !self.opfs.has_cas_blob(&entry.sha256)
                && !self.idb.has_binary_blob(&entry.sha256)
            {
                missing.push(entry);
            }
        }
        Ok(missing)
    }

    fn lookup_binary_cas_blob(&self, sha256: &str) -> Result<Option<Vec<u8>>, String> {
        if let Some(bytes) = self.opfs.read_cas_blob(sha256)? {
            return Ok(Some(bytes));
        }
        Ok(self
            .idb
            .get_binary_blob(sha256)
            .filter(|rec| rec.bytes.as_slice() != super::IDB_CAS_INDEX_SENTINEL)
            .map(|rec| rec.bytes.clone()))
    }

    /// Restores `.wav` samples from either lightweight v2 binary CAS manifests OR legacy v1 hex manifests
    /// (automatically migrating legacy hex entries into standalone binary CAS blobs, `M39.4`, `M40.1`).
    pub fn load_samples_manifest_json(&mut self, json: &str) -> bool {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut entries_to_load: Vec<(String, Vec<u8>)> = Vec::new();
        let mut migrated_legacy = false;

        match serde_json::from_str::<SamplesManifestDto>(trimmed) {
            Ok(dto) => {
                for item in dto.samples {
                    if item.name.trim().is_empty() {
                        continue;
                    }
                    let bytes = if !item.wav_hex.is_empty() {
                        migrated_legacy = true;
                        match decode_hex_bytes(&item.wav_hex) {
                            Ok(b) => b,
                            Err(err) => {
                                tracing::warn!(
                                    "load_samples_manifest_json legacy hex decode error: {err}"
                                );
                                return false;
                            }
                        }
                    } else if !item.wav_bytes.is_empty() {
                        migrated_legacy = true;
                        item.wav_bytes
                    } else if !item.sha256.is_empty() {
                        let expected_sha = match normalize_sha256_hex(&item.sha256) {
                            Ok(s) => s,
                            Err(err) => {
                                tracing::warn!(
                                    "load_samples_manifest_json invalid sha256 for '{}': {err}",
                                    item.name
                                );
                                return false;
                            }
                        };
                        let found = match self.lookup_binary_cas_blob(&expected_sha) {
                            Ok(opt) => opt,
                            Err(err) => {
                                tracing::warn!(
                                    "load_samples_manifest_json CAS read error for '{}': {err}",
                                    item.name
                                );
                                return false;
                            }
                        };
                        let Some(raw) = found else {
                            tracing::warn!(
                                "load_samples_manifest_json missing binary CAS blob '{expected_sha}' for '{}'",
                                item.name
                            );
                            return false;
                        };
                        let actual_sha = compute_sha256_bytes_hex(&raw);
                        if actual_sha != expected_sha {
                            tracing::warn!(
                                "load_samples_manifest_json SHA-256 mismatch for '{}': expected {expected_sha}, got {actual_sha}",
                                item.name
                            );
                            return false;
                        }
                        raw
                    } else {
                        continue;
                    };
                    if !bytes.is_empty() {
                        entries_to_load.push((item.name, bytes));
                    }
                }
            }
            Err(dto_err) => match serde_json::from_str::<BTreeMap<String, String>>(trimmed) {
                Ok(hex_map) => {
                    migrated_legacy = true;
                    for (name, hex_str) in hex_map {
                        let bytes = match decode_hex_bytes(&hex_str) {
                            Ok(b) => b,
                            Err(err) => {
                                tracing::warn!(
                                    "load_samples_manifest_json legacy hex map decode error: {err}"
                                );
                                return false;
                            }
                        };
                        if !name.trim().is_empty() && !bytes.is_empty() {
                            entries_to_load.push((name, bytes));
                        }
                    }
                }
                Err(map_err) => {
                    tracing::warn!(
                        "load_samples_manifest_json: invalid DTO ({dto_err}) and hex map ({map_err})"
                    );
                    return false;
                }
            },
        }

        for (name, bytes) in entries_to_load {
            if let Err(err) =
                self.register_sample_wav_bytes_with_pending(&name, &bytes, true, migrated_legacy)
            {
                tracing::warn!("load_samples_manifest_json entry '{name}' error: {err}");
                return false;
            }
        }
        if migrated_legacy {
            self.persist_samples_manifest_to_stores();
        }
        self.samples_manifest_dirty = false;
        true
    }

    /// Restores project-scoped samples from [`crate::OpfsStore`] or [`crate::IdbStore`] on project switch.
    pub(crate) fn restore_project_samples_from_stores(&mut self) {
        self.sample_bank.clear();
        self.bump_sample_bank_generation();
        self.sample_wav_blobs.clear();
        self.opfs.clear_active_sample_cas_index();
        self.samples_manifest_dirty = false;
        if let Some(bytes) = self.opfs.read_named_blob(SAMPLES_MANIFEST_BLOB_NAME) {
            match String::from_utf8(bytes) {
                Ok(json_str) => {
                    if self.load_samples_manifest_json(&json_str) {
                        return;
                    }
                }
                Err(err) => {
                    tracing::warn!("restore_project_samples_from_stores OPFS UTF-8 warning: {err}");
                }
            }
        }
        let idb_key = self.idb.scoped_key("samples_manifest");
        if let Some(rec) = self.idb.get(&idb_key) {
            match String::from_utf8(rec.data.clone()) {
                Ok(json_str) => {
                    if !self.load_samples_manifest_json(&json_str) {
                        tracing::warn!(
                            "restore_project_samples_from_stores IDB manifest hydration incomplete"
                        );
                    }
                }
                Err(err) => {
                    tracing::warn!("restore_project_samples_from_stores IDB UTF-8 warning: {err}");
                }
            }
        }
    }
}
