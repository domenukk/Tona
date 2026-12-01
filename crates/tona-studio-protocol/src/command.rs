use alloc::string::String;

use serde::{Deserialize, Serialize};

use crate::{
    ids::{Beat, ClientSeq, ClipId, Rev, TrackId},
    intent::StudioIntent,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientEnvelope {
    pub client_seq: ClientSeq,
    pub base_rev: Rev,
    pub command: StudioCommand,
}

impl ClientEnvelope {
    #[inline]
    #[must_use]
    pub const fn new(client_seq: ClientSeq, base_rev: Rev, command: StudioCommand) -> Self {
        Self {
            client_seq,
            base_rev,
            command,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioCommand {
    OpenProject {
        path: String,
    },
    SaveProject {
        path: Option<String>,
        force: bool,
    },
    ExportFile {
        format: String,
        output_path: String,
        sample_rate: u32,
    },
    ApplyIntent(StudioIntent),
    Undo,
    Redo,
    Transport(TransportCommand),
    UpdatePreferences {
        preferences_json: String,
    },
    BindShortcut {
        action: String,
        key_combination: String,
    },
    AgentChat(AgentCommand),
    Collab(CollabCommand),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportCommand {
    Play,
    Pause,
    Stop,
    TogglePlay,
    Seek {
        position: Beat,
    },
    SetLoop {
        start: Beat,
        end: Beat,
        enabled: bool,
    },
    ToggleLoop,
    SetBpm {
        bpm: f64,
    },
    SetRecording {
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentCommand {
    Prompt {
        prompt: String,
        context_clip_id: Option<ClipId>,
    },
    Cancel {
        request_id: String,
    },
    AcceptDiff {
        request_id: String,
    },
    RejectDiff {
        request_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollabCommand {
    Join {
        peer_id: String,
        display_name: String,
        color_hex: String,
    },
    Leave {
        peer_id: String,
    },
    Heartbeat {
        peer_id: String,
        cursor_byte: u32,
        active_section: Option<String>,
        active_track: Option<TrackId>,
    },
    SendChat {
        text: String,
        reply_to_id: Option<String>,
    },
}
