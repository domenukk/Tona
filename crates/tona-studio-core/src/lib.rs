#![no_std]

extern crate alloc;

pub mod agent_threads;
pub mod intents;
pub mod slices;
pub mod state;
pub mod sync_engine;
pub mod user_undo;

use alloc::string::String;

pub use agent_threads::{
    AGENT_THREADS_RELATIVE_PATH, AgentDiffStatus, AgentMessage, AgentRole, AgentThreadJournal,
    AgentToolCall, JsonlCorruptionRecord, JsonlParseReport, ToolExecutionStatus,
    apply_unified_diff_to_source, resolve_accepted_diff_source,
};
pub use intents::{DomainKind, Reject, StateDelta, reduce_intent, sync_state_from_code_lens};
#[cfg(feature = "tonalang")]
pub use intents::{sync_state_with_document_lens, validate_ui_intent_candidate_source};
use serde::{Deserialize, Serialize};
pub use slices::{
    extract_agent_chat_slice, extract_all_slices, extract_arrangement_slice, extract_collab_slice,
    extract_devices_slice, extract_live_slice, extract_pattern_editor_slice,
    extract_preferences_slice, extract_tracks_mixer_slice, extract_transport_slice,
    extract_workspace_slice,
};
pub use state::{
    AutomationLaneState, AutomationPointState, ClipSlotState, ClipState, DEFAULT_MAX_HISTORY,
    DeviceState, DrumPatternState, DrumStepState, EuclidConfig, FollowActionState, MarkerState,
    ModulatorState, NoteState, SceneState, SectionState, SliceVersions, StudioCore, StudioState,
    TrackState, TransportState, apply_shortcut_binding_json, merge_preferences_json,
};
pub use sync_engine::{
    CatchUpOutcome, OUTBOX_FRAME_HEADER_SIZE, OUTBOX_FRAME_MAGIC, OUTBOX_FRAME_VERSION, SyncEngine,
    SyncEngineError, decode_framed_records, detect_intent_conflict, encode_framed_record,
    intent_touches_track,
};
use tona_studio_protocol::{ids::OpId, intent::StudioIntent, server::SaveStatus};
pub use user_undo::{
    DEFAULT_MAX_USER_HISTORY, PerUserUndoStack, SelectiveUndoPolicy, SelectiveUndoResult,
    UserUndoEntry, UserUndoManager, invert_intent, invert_intent_with_post,
};

/// Extension trait wiring [`SyncEngine`] operations directly into [`StudioCore`].
pub trait StudioCoreSyncExt {
    /// Applies a domain mutation intent, automatically committing to the given [`SyncEngine`].
    ///
    /// # Errors
    /// Returns [`Reject`] if intent validation fails.
    fn apply_intent_synced(
        &mut self,
        sync_engine: &mut SyncEngine,
        intent: StudioIntent,
    ) -> Result<StateDelta, Reject>;
}

impl StudioCoreSyncExt for StudioCore {
    fn apply_intent_synced(
        &mut self,
        sync_engine: &mut SyncEngine,
        intent: StudioIntent,
    ) -> Result<StateDelta, Reject> {
        let base_rev = sync_engine.last_seen_server_rev;
        if sync_engine.is_outbox_empty() && sync_engine.base_state().is_none() {
            sync_engine.set_base_state(self.state.clone());
        }
        let delta = self.apply_intent(intent.clone())?;
        let op_id = delta.op_id.unwrap_or(OpId(0));
        sync_engine.on_intent_applied(op_id, base_rev, intent, delta.patch.clone());
        Ok(delta)
    }
}

/// Unified studio core state machine coupled with an offline outbox and OT rebase sync engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncStudioCore {
    /// Underlying in-memory studio state machine and history.
    pub core: StudioCore,
    /// 6-state sync lifecycle and outbox engine.
    pub sync_engine: SyncEngine,
}

impl SyncStudioCore {
    /// Constructs a new [`SyncStudioCore`] in `LocalOffline` state.
    #[must_use]
    pub fn new(session_id: impl Into<String>, client_id: impl Into<String>) -> Self {
        Self {
            core: StudioCore::new(),
            sync_engine: SyncEngine::new(session_id, client_id),
        }
    }

    /// Constructs a [`SyncStudioCore`] wrapping an existing [`StudioCore`] and [`SyncEngine`].
    #[must_use]
    pub const fn with_core_and_sync(core: StudioCore, sync_engine: SyncEngine) -> Self {
        Self { core, sync_engine }
    }

    /// Applies a mutation intent to the studio state and automatically queues to sync outbox.
    ///
    /// # Errors
    /// Returns [`Reject`] if intent validation fails.
    pub fn apply_intent(&mut self, intent: StudioIntent) -> Result<StateDelta, Reject> {
        self.core.apply_intent_synced(&mut self.sync_engine, intent)
    }

    /// Derives the high-level save status from the sync engine and peer count.
    #[must_use]
    pub fn save_status(&self) -> SaveStatus {
        self.sync_engine
            .save_status(self.core.state.collab_peers.len() as u32)
    }

    /// Immutable reference to the inner [`StudioCore`].
    #[must_use]
    pub const fn core(&self) -> &StudioCore {
        &self.core
    }

    /// Mutable reference to the inner [`StudioCore`].
    pub const fn core_mut(&mut self) -> &mut StudioCore {
        &mut self.core
    }

    /// Immutable reference to the inner [`SyncEngine`].
    #[must_use]
    pub const fn sync_engine(&self) -> &SyncEngine {
        &self.sync_engine
    }

    /// Mutable reference to the inner [`SyncEngine`].
    pub const fn sync_engine_mut(&mut self) -> &mut SyncEngine {
        &mut self.sync_engine
    }
}

/// Extracts the complete [`tonalang::lens::TonaDocumentLens`] for `code` and serializes it to JSON.
#[cfg(feature = "tonalang")]
#[must_use]
pub fn extract_document_lens_json(code: &str) -> String {
    serde_json::to_string(&tonalang::lens::extract_document_lens(code))
        .unwrap_or_else(|err| alloc::format!(r#"{{"error":{:?}}}"#, alloc::format!("{err}")))
}

/// Fallback stub when the `tonalang` feature is disabled.
#[cfg(not(feature = "tonalang"))]
#[must_use]
pub fn extract_document_lens_json(_code: &str) -> String {
    String::from("{}")
}

#[cfg(feature = "tonalang")]
#[derive(Serialize)]
struct ModuleCatalogResponseDto<M, S, P, L> {
    status: &'static str,
    modules: M,
    scales: S,
    presets: P,
    library: L,
}

/// Extracts the full 157-module DSP catalog, supported scales, presets, and stdlib catalog as a JSON string.
#[must_use]
pub fn extract_module_catalog_json() -> String {
    #[cfg(feature = "tonalang")]
    {
        let dto = ModuleCatalogResponseDto {
            status: "catalog",
            modules: tonalang::lens::get_module_library_catalog(),
            scales: tonalang::lens::get_supported_scales(),
            presets: tonalang::presets::get_presets(),
            library: tonalang::stdlib::catalog(),
        };
        serde_json::to_string(&dto).unwrap_or_else(|_err| {
            String::from(
                r#"{"status":"catalog","modules":[],"scales":[],"presets":[],"library":[]}"#,
            )
        })
    }
    #[cfg(not(feature = "tonalang"))]
    {
        String::from(r#"{"status":"catalog","modules":[],"scales":[],"presets":[],"library":[]}"#)
    }
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use tona_studio_protocol::{
        ids::{Db, ParamId},
        intent::StudioIntent,
    };

    use super::*;

    #[test]
    fn test_mc2_bidirectional_lens_sync_and_intent_lowering() {
        let mut core = StudioCore::new();
        let initial_code = "\
bpm: 128
kick = Drum(#kick)
lead = PolySynth(cutoff: 420hz)
kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
#intro 8bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
mix {
    kick -3db pan: 0.0
    lead -6db pan: 0.25
    master 0db
}
";
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(initial_code),
        })
        .expect("EditCodeText should succeed");

        assert_eq!(core.state().transport.bpm, 128.0);
        let kick_track = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "kick")
            .expect("kick track derived from lens");
        assert_eq!(kick_track.volume, Db(-3.0));
        let kick_id = kick_track.id;

        let lead_track = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .expect("lead track derived from lens");
        let lead_id = lead_track.id;

        assert!(
            core.state()
                .sections
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case("intro") && (s.length_bars - 8.0).abs() < 1e-6)
        );

        // Lower SetTempoBpm to canonical .tona code_text
        core.apply_intent(StudioIntent::SetTempoBpm { bpm: 140.0 })
            .expect("SetTempoBpm should succeed");
        assert!(core.state().code_text.contains("bpm: 140"));

        // Lower SetTrackVolumeDb to canonical .tona mix block
        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: kick_id,
            volume: Db(-4.5),
        })
        .expect("SetTrackVolumeDb should succeed");
        assert!(
            core.state().code_text.contains("-4.5db"),
            "Expected canonical -4.5db in code_text, got:\n{}",
            core.state().code_text
        );
        assert!(!core.state().code_text.contains("-4.5.db"));

        // Lower InsertDevice + SetDeviceParam to canonical .tona code_text
        let insert_delta = core
            .apply_intent(StudioIntent::InsertDevice {
                track_id: lead_id,
                device_id: None,
                device_type: String::from("Reverb"),
                slot_index: 0,
            })
            .expect("InsertDevice should succeed");
        assert!(insert_delta.op_id.is_some());
        let poly_synth = tonalang::audio_engine_bridge::resolve_canonical_module("PolySynth");
        let synth_dev_id = core
            .state()
            .find_track(lead_id)
            .unwrap()
            .devices
            .iter()
            .find(|device| {
                tonalang::audio_engine_bridge::resolve_canonical_module(&device.device_type)
                    == poly_synth
            })
            .expect("lead PolySynth source device")
            .id;
        let cutoff_index = tonalang::lens::module_param_schema("PolySynth")
            .expect("PolySynth registered")
            .iter()
            .position(|param| param.name == "cutoff")
            .expect("PolySynth declares cutoff");
        let cutoff_param = ParamId(u16::try_from(cutoff_index + 1).expect("small schema"));
        let code_before = core.state().code_text.clone();
        assert!(code_before.contains("cutoff: 420hz"));
        core.apply_intent(StudioIntent::SetDeviceParam {
            track_id: lead_id,
            device_id: synth_dev_id,
            param_id: cutoff_param,
            value: 880.0,
        })
        .expect("SetDeviceParam should succeed");
        assert_eq!(
            core.state().code_text,
            code_before.replace("cutoff: 420hz", "cutoff: 880hz")
        );
    }

    #[test]
    fn test_function_def_preset_script_updates_code_text_on_mixer_intents_and_catalog_has_library()
    {
        let catalog_json = extract_module_catalog_json();
        let catalog_val: serde_json::Value =
            serde_json::from_str(&catalog_json).expect("valid catalog json");
        assert!(
            catalog_val["presets"]
                .as_array()
                .is_some_and(|arr| !arr.is_empty()),
            "catalog must expose presets"
        );
        assert!(
            catalog_val["library"]
                .as_array()
                .is_some_and(|arr| !arr.is_empty()),
            "catalog must expose stdlib library"
        );

        let titan = tonalang::presets::get_presets()
            .into_iter()
            .find(|p| p.id == "titan_protocol")
            .expect("titan_protocol preset must exist");
        let fn_script = alloc::format!(
            "fn boost_gain(x) {{\n    return x * 0.9\n}}\n\n{}",
            titan.code
        );
        assert!(
            fn_script.contains("fn "),
            "test script must contain fn definition"
        );

        let mut core = StudioCore::new();
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: fn_script,
        })
        .expect("EditCodeText titan_protocol with fn should succeed");

        let first_track = core
            .state()
            .tracks
            .iter()
            .find(|t| !t.name.eq_ignore_ascii_case("master"))
            .expect("titan_protocol must derive tracks")
            .clone();
        let prev_code = core.state().code_text.clone();
        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: first_track.id,
            volume: Db(-7.5),
        })
        .expect("SetTrackVolumeDb on fn-containing script should succeed");
        assert_ne!(
            core.state().code_text,
            prev_code,
            "fn-containing script must update code_text on mixer intents"
        );
        assert!(
            core.state().code_text.contains("-7.5db"),
            "Expected -7.5db in updated titan_protocol code_text"
        );
    }
}
