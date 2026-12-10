//! Master project manifest specification for multi-file `Tona` workspaces (`project.json`).

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::audio_lock::AudioLockManifest;

pub const DEFAULT_PROJECT_VERSION: u32 = 2;
pub const DEFAULT_MASTER_SOURCE: &str = "main.tona";
pub const DEFAULT_MASTER_BUS: &str = "out";

/// Master manifest describing a multi-track modular `Tona` project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectManifest {
    #[serde(default = "default_version")]
    pub version: u32,
    pub metadata: ProjectMetadata,
    #[serde(default)]
    pub master: MasterTrackManifest,
    #[serde(default)]
    pub tracks: Vec<TrackManifestEntry>,
    /// Optional reproducible audio version lock (engine, DSP profile, pinned models, frozen stems).
    #[serde(default, skip_serializing_if = "AudioLockManifest::is_empty")]
    pub audio_lock: AudioLockManifest,
}

const fn default_version() -> u32 {
    DEFAULT_PROJECT_VERSION
}

/// Metadata attributes of the composition project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectMetadata {
    pub title: String,
    pub artist: String,
    pub bpm: f64,
    pub time_signature: (u8, u8),
    pub root_key: String,
    pub scale: String,
    #[serde(default = "default_tuning")]
    pub tuning_system: String,
    pub created_at_ms: u64,
    pub modified_at_ms: u64,
}

fn default_tuning() -> String {
    String::from("12-TET")
}

impl Default for ProjectMetadata {
    fn default() -> Self {
        Self {
            title: String::from("Untitled Project"),
            artist: String::from("Tona Producer"),
            bpm: 128.0,
            time_signature: (4, 4),
            root_key: String::from("C"),
            scale: String::from("minor"),
            tuning_system: default_tuning(),
            created_at_ms: 0,
            modified_at_ms: 0,
        }
    }
}

/// Master bus and FX send return configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MasterTrackManifest {
    #[serde(default = "default_master_source_str")]
    pub source_file: String,
    #[serde(default = "default_master_bus_str")]
    pub bus_name: String,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub sends: Vec<SendReturnManifestEntry>,
}

fn default_master_source_str() -> String {
    String::from(DEFAULT_MASTER_SOURCE)
}

fn default_master_bus_str() -> String {
    String::from(DEFAULT_MASTER_BUS)
}

impl Default for MasterTrackManifest {
    fn default() -> Self {
        Self {
            source_file: default_master_source_str(),
            bus_name: default_master_bus_str(),
            sends: Vec::new(),
            volume_db: 0.0,
        }
    }
}

/// Send return bus definition (e.g. shared Space Reverb or Tape Delay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReturnManifestEntry {
    pub id: String,
    pub name: String,
    pub bus_name: String,
    pub color_hex: String,
}

/// Individual track lane manifest entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackManifestEntry {
    pub id: String,
    pub index: usize,
    pub name: String,
    pub color_hex: String,
    pub source_file: String,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub is_soloed: bool,
    #[serde(default)]
    pub is_armed: bool,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub pan: f32,
    #[serde(default = "default_master_bus_str")]
    pub output_routing: String,
}

impl ProjectManifest {
    /// Creates a minimal starter project with master bus and default metadata.
    #[must_use]
    pub fn new_starter(title: &str, bpm: f64) -> Self {
        Self {
            version: DEFAULT_PROJECT_VERSION,
            metadata: ProjectMetadata {
                title: String::from(title),
                artist: String::from("Producer"),
                bpm,
                time_signature: (4, 4),
                root_key: String::from("C"),
                scale: String::from("minor"),
                tuning_system: default_tuning(),
                created_at_ms: 0,
                modified_at_ms: 0,
            },
            master: MasterTrackManifest::default(),
            tracks: Vec::new(),
            audio_lock: AudioLockManifest::default(),
        }
    }

    /// Finds a track by its unique ID.
    #[must_use]
    pub fn find_track(&self, track_id: &str) -> Option<&TrackManifestEntry> {
        self.tracks.iter().find(|t| t.id == track_id)
    }

    /// Finds a mutable track by its unique ID.
    pub fn find_track_mut(&mut self, track_id: &str) -> Option<&mut TrackManifestEntry> {
        self.tracks.iter_mut().find(|t| t.id == track_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_project_manifest_serialization_roundtrip() {
        let mut proj = ProjectManifest::new_starter("Cyber Odyssey", 138.0);
        proj.tracks.push(TrackManifestEntry {
            id: String::from("track_kick"),
            index: 0,
            name: String::from("Kick Drum"),
            color_hex: String::from("#F43F5E"),
            source_file: String::from("tracks/01_kick.tona"),
            is_muted: false,
            is_soloed: false,
            is_armed: false,
            volume_db: 0.0,
            pan: 0.0,
            output_routing: String::from("out"),
        });

        let json = serde_json::to_string_pretty(&proj).expect("Serialize manifest");
        let parsed: ProjectManifest = serde_json::from_str(&json).expect("Deserialize manifest");
        assert_eq!(parsed.metadata.title, "Cyber Odyssey");
        assert_eq!(parsed.metadata.bpm, 138.0);
        assert_eq!(parsed.tracks.len(), 1);
        assert_eq!(parsed.tracks[0].id, "track_kick");
    }
}
