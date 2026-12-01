//! Remote VST Streaming, Stem Freezing & Hybrid Fallback Subsystem.

pub mod freeze;
pub mod gui_codec;
pub mod host_session;
pub mod streamer;

pub use freeze::{
    TrackIdleBakeTracker, VSTEM_IDLE_FREEZE_THRESHOLD_MICROS, VstemContainer, VstemMetadata,
};
pub use gui_codec::{
    DIRTY_TILE_SIZE, DirtyTileFrameDifferencer, GuiFramePacket, GuiStreamDecoder, GuiStreamEncoder,
    GuiStreamStats, GuiTileDelta, QualityProfile, RemoteGuiDragArbitrator, TileCodingMode,
    map_letterboxed_gui_coords,
};
pub use host_session::{
    ActiveTier, HostTickBundle, OfflineSectionRenderer, RemoteClientViewport, RemoteHostCommand,
    RemoteHostSession,
};
pub use streamer::{
    AudioPayloadType, RemoteAudioPacket, RemoteParamEvent, RemoteStemReceiver, RemoteStemStreamer,
};
