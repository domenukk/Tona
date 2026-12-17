pub mod payloads;

pub use payloads::*;
use serde::{Deserialize, Serialize};

pub use crate::ffi_studio_events::ffi_studio_events_ext::{
    AudioStemPlacementInput, CompTakeSegmentInput, TouchAutomationPointInput,
};
use crate::{
    ffi_studio_events::ffi_studio_events_ext::{
        AddSectionEventInput, ClipSelectionItemDto, DeleteSectionEventInput,
        DuplicateSectionEventInput, PasteArrangementClipInput, RenameArrangementClipInput,
        RenameSectionEventInput, ReorderSectionsEventInput, ResizeSectionEventInput,
        SetClipColorInput, default_2_f64, default_4_f32, default_4_f64, default_4_u8,
        default_05_f64,
    },
    ffi_studio_state::{JjSyncBundle, default_time_signature, deserialize_string_or_number},
};

/// Unified strongly-typed domain event for all Studio UI interactions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event_kind", rename_all = "snake_case", remote = "Self")]
pub enum StudioDomainEvent {
    SetTrackMix {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "gain_db", alias = "volume")]
        volume_db: Option<f64>,
        #[serde(default)]
        pan: Option<f64>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        soloed: Option<bool>,
        #[serde(default)]
        armed: Option<bool>,
        #[serde(default)]
        send_reverb: Option<f64>,
        #[serde(default)]
        send_delay: Option<f64>,
        #[serde(default, alias = "bus")]
        output_bus: Option<String>,
    },
    /// dB-unit track mix update separating `send_a_db`/`send_b_db` (dB, `0.0` = unity `0db`) from
    /// legacy linear `send_reverb`/`send_delay` (`0.0` = `-60db`).
    SetTrackMixDb {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "gain_db", alias = "volume")]
        volume_db: Option<f64>,
        #[serde(default)]
        pan: Option<f64>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        soloed: Option<bool>,
        #[serde(default)]
        armed: Option<bool>,
        #[serde(default, alias = "send_a")]
        send_a_db: Option<f64>,
        #[serde(default, alias = "send_b")]
        send_b_db: Option<f64>,
        #[serde(default)]
        send_reverb: Option<f64>,
        #[serde(default)]
        send_delay: Option<f64>,
        #[serde(default, alias = "bus")]
        output_bus: Option<String>,
    },
    SetTrackColor {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "color", alias = "color_tag")]
        color_hex: String,
    },
    SetTrackVolume {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "gain_db", alias = "volume", alias = "value")]
        volume_db: f64,
    },
    SetTrackPan {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "value")]
        pan: f64,
    },
    SetTrackSend {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        send_index: usize,
        #[serde(
            default,
            alias = "send_db",
            alias = "send_a_db",
            alias = "send_b_db",
            alias = "value"
        )]
        level_db: f64,
        #[serde(default)]
        send_target: Option<String>,
    },
    SetTrackOutputBus {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "bus", alias = "value")]
        output_bus: String,
    },
    SetMasterVolume {
        #[serde(default, alias = "gain_db", alias = "volume", alias = "value")]
        volume_db: f64,
    },
    SetBpm {
        #[serde(default, alias = "value", alias = "tempo")]
        bpm: f64,
    },
    SetQuantizedLaunch {
        #[serde(default, alias = "quantize", alias = "value", alias = "grid")]
        quantization: Option<String>,
        #[serde(default, alias = "beats")]
        quantize_beats: Option<f64>,
        #[serde(default)]
        enabled: Option<bool>,
    },
    ToggleTrackMute {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        muted: Option<bool>,
    },
    ToggleTrackSolo {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        soloed: Option<bool>,
    },
    SplitArrangementClip {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        clip_id: String,
        #[serde(default, alias = "playhead", alias = "playhead_beat", alias = "bar")]
        split_bar: f64,
    },
    #[serde(alias = "resize_arrangement_clip")]
    TrimArrangementClip {
        track_id: String,
        clip_id: String,
        new_start_bar: f64,
        new_length_bars: f64,
    },
    MoveArrangementClip {
        track_id: String,
        clip_id: String,
        new_start_bar: f64,
        #[serde(default)]
        target_track_id: Option<String>,
    },
    SlipArrangementClip {
        track_id: String,
        clip_id: String,
        new_slip_offset_beats: f64,
    },
    UpdateClipFade {
        track_id: String,
        clip_id: String,
        fade_in_beats: f64,
        fade_out_beats: f64,
    },
    UpdateClipGainAndTension {
        track_id: String,
        clip_id: String,
        #[serde(default)]
        gain_db: f64,
        #[serde(default, alias = "tension")]
        curve_tension: f64,
    },
    SetClipMuted {
        track_id: String,
        clip_id: String,
        muted: bool,
    },
    DuplicateArrangementClip {
        track_id: String,
        clip_id: String,
    },
    #[serde(alias = "add_automation_point", alias = "set_automation_curve")]
    UpsertAutomationPoint(payloads::UpsertAutomationPointEventPayload),
    UpdateClipAutomationPoint {
        track_id: String,
        #[serde(default)]
        clip_id: String,
        #[serde(default, alias = "segment_index")]
        point_index: usize,
        #[serde(default, alias = "beat", alias = "position")]
        beat_offset: f64,
        #[serde(default, alias = "value")]
        normalized_value: f64,
        #[serde(default, alias = "curve_type", alias = "curve")]
        curve_to_next: Option<String>,
        #[serde(default, alias = "curve_tension")]
        tension: Option<f64>,
    },
    CycleClipAutomationCurve {
        track_id: String,
        clip_id: String,
        #[serde(default)]
        point_index: usize,
    },
    UpsertTempoNode {
        bar: f64,
        bpm: f64,
        curve_to_next: String,
        #[serde(default = "default_time_signature")]
        time_signature: String,
    },
    AddCommentPin {
        pin_id: String,
        track_id: String,
        bar_position: f64,
        author_name: String,
        author_color_hex: String,
        summary: String,
    },
    ReplyCommentPin {
        pin_id: String,
        author_name: String,
        author_color_hex: String,
        body: String,
        is_agent: bool,
        proposed_code: Option<String>,
    },
    SetCommentPinResolved {
        pin_id: String,
        resolved: bool,
    },
    SpawnTrackFile {
        file_path: String,
        track_id: String,
        track_name: String,
        color_hex: String,
        initial_source: String,
    },
    SavePreferences {
        #[serde(default)]
        preferences_json: String,
    },
    RegisterSampleCasAsset {
        logical_path: String,
        sha256_hex: String,
        #[serde(default)]
        byte_data: Option<Vec<u8>>,
    },
    #[serde(alias = "undo")]
    JjUndo,
    #[serde(alias = "jj_redo")]
    Redo,
    JjRestoreOp {
        op_id: usize,
    },
    JjForkProject {
        #[serde(default)]
        new_author_peer_id: String,
        #[serde(default)]
        new_author_name: String,
        #[serde(default)]
        upstream_session_hash: String,
    },
    JjCreateKeyframeSnapshot {
        label: String,
    },
    JjCreateNamedSnapshot {
        bookmark_name: String,
        description: String,
    },
    JjCheckoutRevision {
        #[serde(
            default,
            alias = "change_id",
            alias = "revision",
            alias = "commit_id",
            deserialize_with = "deserialize_string_or_number"
        )]
        target_rev: String,
    },
    #[serde(alias = "jj_diff", alias = "compute_jj_diff")]
    DiffJjCommits {
        #[serde(
            default,
            alias = "target_rev",
            alias = "change_id",
            alias = "commit_id",
            alias = "bookmark_name",
            deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number_opt"
        )]
        from_rev: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number_opt"
        )]
        to_rev: Option<String>,
        #[serde(default, alias = "files")]
        workspace_files: alloc::collections::BTreeMap<String, String>,
    },
    ApplyDeepLink {
        uri: String,
    },
    MergeJjCommits {
        base_commit_id: String,
        side_a_commit_id: String,
        side_b_commit_id: String,
    },
    #[serde(alias = "audition_conflict_side")]
    AuditionMergeConflictSide {
        #[serde(default, alias = "conflict_id")]
        file_path: String,
        #[serde(default)]
        side_index: usize,
    },
    ResolveMergeConflict {
        file_path: String,
        chosen_side_index: usize,
    },
    ResolveMusicalConflict {
        #[serde(default)]
        conflict_id: Option<String>,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        kept_side: Option<String>,
        #[serde(default)]
        chosen_side_index: Option<usize>,
        #[serde(default)]
        expression: Option<String>,
    },
    PreviewStyleMutation {
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        track_file: Option<String>,
        #[serde(default, alias = "humanize_pct")]
        humanize: Option<f32>,
        #[serde(default, alias = "harmonic_tension_pct")]
        harmonic_tension: Option<f32>,
        #[serde(default)]
        strum_ms: Option<f32>,
        #[serde(default)]
        euclidean_density: Option<f32>,
        #[serde(default, alias = "syncopation_pct")]
        syncopation: Option<f32>,
    },
    #[serde(alias = "commit_agent_patch")]
    CommitAgentMutation {
        #[serde(default, alias = "code", alias = "new_source", alias = "proposed_code")]
        mutated_source: Option<String>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default, alias = "humanize")]
        humanize_pct: Option<f32>,
        #[serde(default, alias = "harmonic_tension")]
        harmonic_tension_pct: Option<f32>,
        #[serde(default)]
        strum_ms: Option<f32>,
        #[serde(default)]
        euclidean_density: Option<u32>,
        #[serde(default, alias = "syncopation")]
        syncopation_pct: Option<f32>,
    },
    CopySelection {
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_events::ffi_studio_events_ext::deserialize_string_or_number_vec"
        )]
        clip_ids: Vec<String>,
    },
    CutSelection {
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_events::ffi_studio_events_ext::deserialize_string_or_number_vec"
        )]
        clip_ids: Vec<String>,
        #[serde(default)]
        items: Vec<ClipSelectionItemDto>,
    },
    BatchClipMutations {
        #[serde(default)]
        mutations: Vec<crate::ffi_studio_events::ffi_studio_events_ext::selection_and_sections::BatchClipMutationItemDto>,
    },
    PasteSelection {
        #[serde(default, alias = "target_track_id")]
        track_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_events::ffi_studio_events_ext::deserialize_string_or_number_vec"
        )]
        clip_ids: Vec<String>,
        #[serde(default, alias = "paste_at", alias = "playhead_beat", alias = "beat")]
        target_beat: Option<f64>,
        #[serde(default)]
        items: Vec<ClipSelectionItemDto>,
    },
    DeleteSelection {
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_events::ffi_studio_events_ext::deserialize_string_or_number_vec"
        )]
        clip_ids: Vec<String>,
        #[serde(default)]
        items: Vec<ClipSelectionItemDto>,
    },
    SelectAll {
        #[serde(default)]
        track_id: Option<String>,
    },
    ConsolidateSelection {
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_events::ffi_studio_events_ext::deserialize_string_or_number_vec"
        )]
        clip_ids: Vec<String>,
        #[serde(default)]
        start_beat: Option<f64>,
        #[serde(default)]
        duration_beats: Option<f64>,
    },
    ToggleMetronome {
        #[serde(default, alias = "active")]
        enabled: Option<bool>,
    },
    ApplySurgicalEdit {
        #[serde(alias = "start")]
        start_byte: usize,
        #[serde(alias = "end")]
        end_byte: usize,
        #[serde(alias = "new_text", alias = "replacement", alias = "text")]
        replacement_text: String,
        #[serde(default)]
        relative_path: Option<String>,
    },
    PlayTestTone {
        #[serde(default, alias = "enabled")]
        active: Option<bool>,
        #[serde(default, alias = "freq_hz")]
        frequency_hz: Option<f32>,
        #[serde(default, alias = "gain_db")]
        level_db: Option<f32>,
        #[serde(default)]
        driver: Option<String>,
        #[serde(default)]
        output_device: Option<String>,
    },
    GetMusicalConflicts,
    AudioRouteEvent {
        event_type: String,
        device_name: String,
        #[serde(default)]
        input_device: Option<String>,
        #[serde(default)]
        is_bluetooth_a2dp: Option<bool>,
        #[serde(default)]
        sample_rate: Option<u32>,
        #[serde(default)]
        buffer_frames: Option<u32>,
        #[serde(default)]
        channels: Option<usize>,
        #[serde(default)]
        output_latency_ms: Option<f32>,
    },
    JjImportSyncBundle {
        bundle: JjSyncBundle,
    },
    ResetProjectToStarter,
    BounceInPlace {
        track_id: String,
        #[serde(default)]
        start_beat: f64,
        #[serde(default)]
        duration_beats: f64,
    },
    StartTakeRecording {
        #[serde(default)]
        timestamp_ms: i64,
    },
    StopTakeRecording {
        #[serde(default)]
        timestamp_ms: i64,
    },
    RenderCompTakes {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        comp_path: Option<String>,
        #[serde(default = "default_4_f32")]
        crossfade_ms: f32,
        #[serde(default)]
        segments: Vec<CompTakeSegmentInput>,
    },
    #[serde(alias = "toggle_track_arm")]
    SetTrackArm {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        armed: bool,
    },
    SetScale {
        root: String,
        scale: String,
    },
    SetLoopRegion {
        #[serde(default)]
        start_beats: f64,
        #[serde(default)]
        end_beats: f64,
        #[serde(default)]
        enabled: Option<bool>,
    },
    ApplyWorkspaceFileEdit {
        #[serde(default, alias = "track_file", alias = "path")]
        relative_path: String,
        #[serde(default, alias = "stem_source", alias = "code", alias = "text")]
        content: Option<String>,
        #[serde(default, alias = "start")]
        start_byte: Option<usize>,
        #[serde(default, alias = "end")]
        end_byte: Option<usize>,
        #[serde(default, alias = "new_text", alias = "replacement")]
        replacement_text: Option<String>,
    },
    SetSidechainSource {
        target_track: String,
        #[serde(default)]
        source_track: String,
        #[serde(default)]
        target_device: Option<String>,
    },
    SetTimeSignature {
        #[serde(default = "default_4_u8")]
        numerator: u8,
        #[serde(default = "default_4_u8")]
        denominator: u8,
    },
    DeleteTrack {
        #[serde(default)]
        track_id: String,
    },
    RenameTrack {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "name")]
        new_name: String,
    },
    DuplicateTrack {
        #[serde(default)]
        track_id: String,
    },
    ReorderTrack {
        #[serde(default)]
        track_id: String,
        #[serde(default, alias = "to_index", alias = "index")]
        new_index: usize,
        #[serde(default)]
        direction: Option<i32>,
    },
    UpsertMarker {
        #[serde(default)]
        marker_id: Option<u32>,
        #[serde(default, alias = "beat", alias = "position")]
        position_beats: f64,
        #[serde(default, alias = "name")]
        label: String,
        #[serde(default)]
        old_position_beats: Option<f64>,
        #[serde(default)]
        old_label: Option<String>,
    },
    DeleteMarker {
        #[serde(default)]
        marker_id: Option<u32>,
        #[serde(default, alias = "beat", alias = "position")]
        position_beats: Option<f64>,
        #[serde(default, alias = "name")]
        label: Option<String>,
    },
    UpdateClipProperties(payloads::UpdateClipPropertiesEventPayload),
    PlaceAudioClipOnTimeline {
        #[serde(default, alias = "target_track")]
        track_id: Option<String>,
        #[serde(default, alias = "beat")]
        start_beat: f64,
        #[serde(default, alias = "sample_name")]
        sample_path: String,
        #[serde(default, alias = "dur_beats")]
        duration_beats: Option<f64>,
        #[serde(default, alias = "bpm")]
        clip_bpm: Option<f64>,
    },
    PlaceMultiStemAudioClips {
        #[serde(default, alias = "beat")]
        start_beat: f64,
        #[serde(default)]
        stems: Vec<AudioStemPlacementInput>,
    },
    UpdateAudioClipProperties {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        clip_id: String,
        #[serde(default, alias = "label")]
        clip_label: Option<String>,
        #[serde(default)]
        start_beat: Option<f64>,
        #[serde(default)]
        gain_db: Option<f64>,
        #[serde(default)]
        fade_in_beats: Option<f64>,
        #[serde(default)]
        fade_out_beats: Option<f64>,
        #[serde(default)]
        fade_curve: Option<String>,
        #[serde(default)]
        loop_enabled: Option<bool>,
        #[serde(default)]
        loop_length_beats: Option<f64>,
        #[serde(default, alias = "warp")]
        warp_mode: Option<String>,
        #[serde(default, alias = "bpm")]
        source_bpm: Option<f64>,
        #[serde(default, alias = "pitch")]
        pitch_semitones: Option<f64>,
        #[serde(default, alias = "is_reversed")]
        reverse: Option<bool>,
    },
    SetTrackRoleLock(payloads::SetTrackRoleLockEventPayload),
    SetProjectSwing(payloads::SetProjectSwingEventPayload),
    SetMasterLimiter(payloads::SetMasterLimiterEventPayload),
    SetSamplerBounds(payloads::SetSamplerBoundsEventPayload),
    SetVideoShaderParam(payloads::SetVideoShaderParamEventPayload),
    SetTrackAdsr(payloads::SetTrackAdsrEventPayload),
    SetTrackEqLowShelf(payloads::SetTrackEqLowShelfEventPayload),
    SetTrackFilterCutoffResonance(payloads::SetTrackFilterCutoffResonanceEventPayload),
    #[serde(rename = "set_track_wavetable_2d", alias = "set_track_wavetable2_d")]
    SetTrackWavetable2D(payloads::SetTrackWavetable2DEventPayload),
    #[serde(rename = "set_track_drive")]
    SetTrackDrive(payloads::SetTrackDriveEventPayload),
    #[serde(rename = "set_track_reverb_2d", alias = "set_track_reverb2_d")]
    SetTrackReverb2D(payloads::SetTrackReverb2DEventPayload),
    SetTrackSampleReverse(payloads::SetTrackSampleReverseEventPayload),
    SetTrackMacroRackMode(payloads::SetTrackMacroRackModeEventPayload),
    CommitTouchAutomationEnvelope(payloads::CommitTouchAutomationEnvelopeEventPayload),
    SetPianoRollStepLock(payloads::SetPianoRollStepLockEventPayload),
    SetTrackWaveform {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        waveform: String,
    },
    SliceSampleToDrumPattern(payloads::SliceSampleToDrumPatternEventPayload),
    CommitXyMorphPad(payloads::CommitXyMorphPadEventPayload),
    UpdateVideoOutStage(payloads::UpdateVideoOutStageEventPayload),
    CaptureRetroactiveMidi(payloads::CaptureRetroactiveMidiEventPayload),
    SpawnSampleChop(payloads::SpawnSampleChopEventPayload),
    ReplaceSampleChopSteps(payloads::ReplaceSampleChopStepsEventPayload),
    UpdateSampleChopParams(payloads::UpdateSampleChopParamsEventPayload),
    ApplyCompletionItem(payloads::ApplyCompletionItemEventPayload),
    AssignModulator {
        #[serde(default, deserialize_with = "deserialize_string_or_number")]
        track_id: String,
        #[serde(default, alias = "id")]
        modulator_id: Option<u32>,
        #[serde(default)]
        modulator_type: String,
        #[serde(default, alias = "device_id")]
        target_device_id: u32,
        #[serde(default, alias = "param_id")]
        target_param_id: u32,
        #[serde(default)]
        param_name: Option<String>,
        #[serde(default = "default_05_f64")]
        depth: f64,
        #[serde(default = "default_2_f64")]
        rate_hz: f64,
        #[serde(default)]
        rate_expr: Option<String>,
        #[serde(default)]
        shape: Option<String>,
        #[serde(default)]
        sidechain_source: Option<String>,
    },
    SetModDepth {
        #[serde(default, deserialize_with = "deserialize_string_or_number")]
        track_id: String,
        #[serde(default, alias = "id")]
        modulator_id: u32,
        #[serde(default)]
        param_name: Option<String>,
        #[serde(default)]
        depth: f64,
    },
    RemoveModulator {
        #[serde(default, deserialize_with = "deserialize_string_or_number")]
        track_id: String,
        #[serde(default, alias = "id")]
        modulator_id: u32,
        #[serde(default)]
        param_name: Option<String>,
    },
    DeleteAutomationPoint {
        #[serde(default, deserialize_with = "deserialize_string_or_number")]
        track_id: String,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        lane_id: usize,
        #[serde(default)]
        point_index: usize,
    },
    SetTempoNodeCurve {
        #[serde(default, alias = "point_index")]
        segment_index: usize,
        #[serde(default, alias = "curve_to_next")]
        curve_type: Option<String>,
    },
    DeleteTempoNode {
        #[serde(default)]
        point_index: usize,
    },
    #[serde(alias = "set_follow_action")]
    SetSceneFollowAction {
        #[serde(default)]
        scene_index: usize,
        #[serde(default)]
        section_name: Option<String>,
        #[serde(default)]
        action: String,
        #[serde(default)]
        repeats: Option<u32>,
        #[serde(default)]
        duration_beats: Option<f64>,
    },
    RouteTrackToBus(payloads::RouteTrackToBusEventPayload),
    SetTrackStereoWidth(payloads::SetTrackStereoWidthEventPayload),
    SetTrackPhaseInvert(payloads::SetTrackPhaseInvertEventPayload),
    SetTrackSendPreFader(payloads::SetTrackSendPreFaderEventPayload),
    SaveUserDevicePreset(payloads::SaveUserDevicePresetEventPayload),
    DeleteUserDevicePreset(payloads::DeleteUserDevicePresetEventPayload),
    ListUserDevicePresets,
    SaveUserSongPreset(payloads::SaveUserSongPresetEventPayload),
    DeleteUserSongPreset(payloads::DeleteUserSongPresetEventPayload),
    ListUserSongPresets,
    ApplyDevicePreset(payloads::ApplyDevicePresetEventPayload),
    ToggleDeviceBypass(payloads::ToggleDeviceBypassEventPayload),
    UpsertUserMacro(payloads::UpsertUserMacroEventPayload),
    RenameUserMacro(payloads::RenameUserMacroEventPayload),
    RemoveUserMacro(payloads::RemoveUserMacroEventPayload),
    CreateEmptyLaneClip {
        #[serde(default)]
        track_id: String,
        #[serde(default)]
        start_beat: f64,
        #[serde(default = "default_4_f64", alias = "length_beats")]
        duration_beats: f64,
    },
    SwapTrackInstrument(payloads::SwapTrackInstrumentEventPayload),
    GroupTracksIntoFolderBus(payloads::GroupTracksIntoFolderBusEventPayload),
    UngroupFolderBus(payloads::UngroupFolderBusEventPayload),
    RemoveTrackFromFolderBus(payloads::RemoveTrackFromFolderBusEventPayload),
    SetTracksColor(payloads::SetTracksColorEventPayload),
    DeleteTracks(payloads::DeleteTracksEventPayload),
    UnmuteAllTracks,
    CreateSectionVariation(payloads::CreateSectionVariationEventPayload),
    FreezeTrack(payloads::FreezeTrackEventPayload),
    UnfreezeTrack(payloads::UnfreezeTrackEventPayload),
    UpsertMeterChange(payloads::UpsertMeterChangeEventPayload),
    DeleteMeterChange(payloads::DeleteMeterChangeEventPayload),
    CommitSessionRecording(crate::ffi_studio_state::CommitSessionRecordingInput),
    BakePunchInFxAtBeat(crate::ffi_studio_state::BakePunchInFxAtBeatInput),
    LaunchClipSlot(crate::ffi_studio_state::LaunchClipSlotInput),
    LaunchScene(crate::ffi_studio_state::LaunchSceneInput),
    StopClipTrack(crate::ffi_studio_state::StopClipTrackInput),
    MorphToSection(crate::ffi_studio_state::MorphToSectionInput),
    #[serde(alias = "return_to_arrangement")]
    BackToArrangement(crate::ffi_studio_state::BackToArrangementInput),
    SetPunchInPad(crate::ffi_studio_state::SetPunchInPadInput),
    UpsertPolyphonicNote(crate::ffi_studio_state::UpsertPolyphonicNoteInput),
    UpdatePolyphonicNoteFields(crate::ffi_studio_state::UpdatePolyphonicNoteFieldsInput),
    RemovePolyphonicNote(crate::ffi_studio_state::RemovePolyphonicNoteInput),
    SyncPolyphonicStep(crate::ffi_studio_state::SyncPolyphonicStepInput),
    SetMelodicGridDivision(crate::ffi_studio_state::SetMelodicGridDivisionInput),
    SetStepMicroTimingNudge(crate::ffi_studio_state::SetStepMicroTimingNudgeInput),
    SetStepMelodicRatchet(crate::ffi_studio_state::SetStepMelodicRatchetInput),
    #[serde(alias = "commit_timed_retroactive_midi")]
    RecordPolyphonicMidiNotes(crate::ffi_studio_state::RecordPolyphonicMidiNotesInput),
    SetDrumPatternBars(crate::ffi_studio_state::SetDrumPatternBarsInput),
    SetExtendedDrumStep(crate::ffi_studio_state::SetExtendedDrumStepInput),
    SetDrumStepFlam(crate::ffi_studio_state::SetDrumStepFlamInput),
    SetDrumPatternSwing(crate::ffi_studio_state::SetDrumPatternSwingInput),
    SetDrumGrooveTemplate(crate::ffi_studio_state::SetDrumGrooveTemplateInput),
    BindDrumRackPadSample(crate::ffi_studio_state::BindDrumRackPadSampleInput),
    SetDrumRackPadParam(crate::ffi_studio_state::SetDrumRackPadParamInput),
    SetSessionRecordingArmed(super::SetSessionRecordingArmedInput),
    MovePolyphonicNotes(super::MovePolyphonicNotesInput),
    DeletePolyphonicNotes(super::DeletePolyphonicNotesInput),
    ResizePolyphonicNotes(super::ResizePolyphonicNotesInput),
    PastePolyphonicNotes(super::PastePolyphonicNotesInput),
    HumanizeMelodicSequence(super::HumanizeMelodicSequenceInput),
    StrumMelodicSequence(super::StrumMelodicSequenceInput),
    LegatoMelodicSequence(super::LegatoMelodicSequenceInput),
    ApplyExpressionCurveToSequence(super::ApplyExpressionCurveToSequenceInput),
    NoteOff(super::NoteOffEventInput),
    SetCellFollowAction(super::SetCellFollowActionInput),
    #[serde(alias = "set_track_eq_band")]
    UpdateTrackEqBand(super::UpdateTrackEqBandInput),
    ListProjects,
    CreateProject(Box<crate::ffi_studio_state::CreateProjectInput>),
    #[serde(alias = "open_saved_project")]
    SwitchProject(Box<crate::ffi_studio_state::SwitchProjectInput>),
    SaveProjectAs(Box<crate::ffi_studio_state::SaveProjectAsInput>),
    RenameProject(Box<crate::ffi_studio_state::RenameProjectInput>),
    DeleteProject(Box<crate::ffi_studio_state::DeleteProjectInput>),
    ImportTonaFile(Box<crate::ffi_studio_state::ImportTonaFileInput>),
    ExportFlacAudio(Box<crate::ffi_studio_state::ExportFlacAudioInput>),
    ExportStemsZip(Box<crate::ffi_studio_state::ExportStemsZipInput>),
    GetHoverInfo(Box<crate::ffi_studio_state::HoverOrDefinitionInput>),
    GetDefinitionSpan(Box<crate::ffi_studio_state::HoverOrDefinitionInput>),
    RebaseClientPendingEdits(Box<crate::ffi_studio_state::RebaseClientPendingEditsInput>),
    PasteArrangementClip(PasteArrangementClipInput),
    SetClipColor(SetClipColorInput),
    #[serde(alias = "rename_clip")]
    RenameArrangementClip(RenameArrangementClipInput),
    AddSection(AddSectionEventInput),
    RenameSection(RenameSectionEventInput),
    DeleteSection(DeleteSectionEventInput),
    ResizeSection(ResizeSectionEventInput),
    DuplicateSection(DuplicateSectionEventInput),
    ReorderSections(ReorderSectionsEventInput),
    AddWarpMarker(super::ClipWarpMarkerMutationInput),
    MoveWarpMarker(super::ClipWarpMarkerMutationInput),
    RemoveWarpMarker(super::ClipWarpMarkerMutationInput),
    SetClipCrossfade(super::SetClipCrossfadeInput),
    GetClipWarpMarkers,
    #[serde(other)]
    UnrecognizedEvent,
}

impl serde::Serialize for StudioDomainEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if matches!(self, Self::SetTrackMixDb { .. }) {
            let mut val = Self::serialize(self, serde_json::value::Serializer)
                .map_err(serde::ser::Error::custom)?;
            if let serde_json::Value::Object(ref mut map) = val {
                map.insert(
                    String::from("event_kind"),
                    serde_json::Value::String(String::from("set_track_mix")),
                );
            }
            return val.serialize(serializer);
        }
        Self::serialize(self, serializer)
    }
}

impl<'de> serde::Deserialize<'de> for StudioDomainEvent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut val = serde_json::Value::deserialize(deserializer)?;
        if let serde_json::Value::Object(ref mut map) = val {
            let kind = map
                .get("event_kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if kind == "set_track_mix"
                && ["send_a_db", "send_a", "send_b_db", "send_b"]
                    .iter()
                    .any(|k| map.get(*k).is_some_and(|v| !v.is_null()))
            {
                map.insert(
                    String::from("event_kind"),
                    serde_json::Value::String(String::from("set_track_mix_db")),
                );
            } else if kind == "set_automation_curve" {
                map.insert(String::from("curve_only"), serde_json::Value::Bool(true));
            }
        }
        Self::deserialize(val).map_err(serde::de::Error::custom)
    }
}
