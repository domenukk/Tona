//! Strongly-typed `StudioBridgeRequest` command envelope shared by Native Flutter FFI and HTTP/WebSocket.

use serde::{Deserialize, Serialize};

use crate::{
    collab::SurgicalSpanEditOp, lens::DrumStepState, morph::MorphCurve, prompts::AgentTaskMode,
    runtime::PunchInFxKind,
};

/// Strongly-typed command envelope shared identically by Native Flutter FFI and HTTP/WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "cmd", rename_all = "snake_case")]
pub enum StudioBridgeRequest {
    /// Replaces or initializes the active `.tona` script and hot-swaps the audio graph.
    LoadScript {
        code: String,
        #[serde(default)]
        quantized: bool,
    },
    /// Replaces the active `.tona` script together with in-memory companion module files
    /// (`lib/*.tona`, `visuals/*.tona`, `movements/*.tona`, `patches/*.json`).
    LoadScriptWithFiles {
        code: String,
        #[serde(default)]
        quantized: bool,
        #[serde(default)]
        workspace_files: alloc::collections::BTreeMap<String, String>,
        #[serde(default)]
        is_project_switch: bool,
    },
    /// Applies a remote collaborative peer's script update (`is_remote: true`) without pushing
    /// onto local `jj_repo` undo or letting `JjUndo` revert the peer's edit (`P0-3`).
    LoadRemoteScript {
        code: String,
        #[serde(default)]
        quantized: bool,
    },
    /// Formats the active `.tona` script into canonical `Tona` style (`vibe fmt`, SPEC §0.8).
    FormatScript,
    /// Returns the current `DocumentUpdated` snapshot (`code`, `lens`, `telemetry`).
    GetLens,
    /// Returns the multi-file `TonaWorkspaceLens` snapshot (`Track S.2`).
    GetWorkspaceLens,
    /// Loads a multi-file `.tona` workspace (`main.tona` + `tracks/*.tona`) and hot-swaps the audio graph (`Track S.2`).
    LoadWorkspaceFiles {
        master_source: String,
        track_sources: alloc::collections::BTreeMap<String, String>,
    },
    /// Applies a span-preserving surgical byte replacement to a specific file in the workspace (`Track S.2`).
    ApplyWorkspaceSurgicalEdit {
        relative_path: String,
        start_byte: usize,
        end_byte: usize,
        replacement_text: String,
    },
    /// Surgically scrubs a numeric literal (`420.hz`, `0.75`, `138`) by byte span.
    ScrubInCodeValue {
        #[serde(default)]
        start_byte: usize,
        #[serde(default)]
        end_byte: usize,
        #[serde(default)]
        new_value: f64,
        #[serde(default)]
        unit: Option<String>,
    },
    /// Surgically scrubs a numeric literal by byte span or line/col/delta.
    ScrubInCodeValueAtLine {
        #[serde(default)]
        start_byte: Option<usize>,
        #[serde(default)]
        end_byte: Option<usize>,
        #[serde(default)]
        new_value: Option<f64>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        line: Option<usize>,
        #[serde(default)]
        col: Option<usize>,
        #[serde(default)]
        delta: Option<f64>,
    },
    /// Surgically replaces a `#tag` literal (`#saw`, `#dorian`) by byte span.
    SelectInCodeTag {
        #[serde(default)]
        start_byte: usize,
        #[serde(default)]
        end_byte: usize,
        #[serde(default, alias = "tag")]
        new_tag: String,
    },
    /// Surgically replaces a `#tag` literal by byte span or line.
    SelectInCodeTagAtLine {
        #[serde(default)]
        start_byte: usize,
        #[serde(default)]
        end_byte: usize,
        #[serde(default)]
        line: Option<usize>,
        #[serde(default, alias = "tag")]
        new_tag: String,
    },
    /// Queries context-aware touch completions at `cursor_byte`.
    GetTouchCompletions { cursor_byte: usize },
    /// Surgically edits a step in a melodic Piano Roll sequence.
    UpdatePianoRollStep {
        #[serde(default)]
        seq_index: usize,
        #[serde(default)]
        step_index: usize,
        #[serde(default)]
        note_names: Vec<String>,
        #[serde(default = "default_step_velocity")]
        velocity: f32,
        #[serde(default = "default_step_duration")]
        duration_steps: f32,
        #[serde(default = "default_step_probability")]
        probability: f32,
    },
    /// Appends a new note step to a melodic Piano Roll sequence.
    AppendPianoRollStep {
        #[serde(default)]
        seq_index: usize,
        #[serde(default)]
        note_name: String,
        #[serde(default)]
        root_note: Option<String>,
        #[serde(default)]
        chord_quality: Option<String>,
        #[serde(default = "default_step_velocity")]
        velocity: f32,
    },
    /// Transposes all pitched notes in a melodic sequence by `semitones`.
    TransposeSequence { seq_index: usize, semitones: i32 },
    /// Auditions a single note immediately on `instrument_id` in the live `AudioRuntime`.
    AuditionNote {
        #[serde(default)]
        instrument_id: String,
        #[serde(default)]
        note_name: String,
        #[serde(default = "default_step_velocity")]
        velocity: f32,
    },
    /// Auditions a sample slice on `instrument_id` in the live `AudioRuntime`.
    AuditionSampleSlice {
        #[serde(default, alias = "sample_path")]
        instrument_id: String,
        #[serde(default)]
        slice_index: usize,
        #[serde(default = "default_step_velocity")]
        velocity: f32,
    },
    /// Surgically sets a cell in a 16/32-step drum pattern.
    SetDrumStep {
        #[serde(default)]
        pattern_index: usize,
        #[serde(default)]
        step_index: usize,
        state: DrumStepState,
        #[serde(default = "default_step_velocity")]
        velocity: f32,
    },
    /// Surgically updates optional modifiers on a drum pattern step.
    SetDrumStepModifiers {
        #[serde(default)]
        pattern_index: usize,
        #[serde(default)]
        step_index: usize,
        #[serde(default)]
        velocity: Option<f32>,
        #[serde(default)]
        chance: Option<f32>,
        #[serde(default)]
        ratchet: Option<u8>,
    },
    /// Surgically rewrites a drum pattern to `.euclid(hits, steps)` with optional rotation.
    SetDrumEuclidean {
        pattern_index: usize,
        hits: usize,
        steps: usize,
        #[serde(default, alias = "rotate")]
        rotation: Option<usize>,
    },
    /// Converts a Euclidean drum pattern to explicit step cells.
    ConvertDrumEuclideanToSteps { pattern_index: usize },
    /// Adds a new drum voice row to a section or document.
    AddDrumVoice {
        section_index: usize,
        voice_name: String,
    },
    /// Reorders two song sections in the `.tona` script.
    ReorderSections { from_idx: usize, to_idx: usize },
    /// Resizes a song section's duration in beats.
    ResizeSection {
        section_idx: usize,
        new_duration_beats: f64,
    },
    /// Duplicates a song section under `new_name`.
    DuplicateSection {
        section_idx: usize,
        new_name: String,
    },
    /// Inserts explicit `* N` repeat multipliers on any multi-chord clips flagged with `ProgressionLoopsInSection`.
    FixProgressionLoops,
    /// Expands or shrinks melodic sequence `seq_index` to `length_bars` (`1..=8` bars).
    SetMelodicBarCount {
        seq_index: usize,
        length_bars: usize,
    },
    /// Enables or disables Tona's UDP LAN peer sync.
    SetLinkEnabled { enabled: bool },
    /// Returns the current first-party UDP LAN peer sync status snapshot.
    GetLinkStatus,
    /// Inserts a DSP effect module into `instrument_id`'s signal chain (`>` or `.fx()`).
    InsertEffect {
        #[serde(default, alias = "target_id", alias = "track_id")]
        instrument_id: String,
        #[serde(default, alias = "module_type", alias = "effect_id")]
        effect_module: String,
        #[serde(default)]
        slot_index: Option<usize>,
    },
    /// Inserts a DSP effect module at a specific `slot_index` in `instrument_id`'s chain.
    InsertEffectAtSlot {
        #[serde(default, alias = "target_id", alias = "track_id")]
        instrument_id: String,
        #[serde(default, alias = "module_type", alias = "effect_id")]
        effect_module: String,
        #[serde(default)]
        slot_index: Option<usize>,
    },
    /// Removes an effect hop from `instrument_id`'s signal chain.
    RemoveEffect {
        instrument_id: String,
        effect_id: String,
        #[serde(default)]
        slot_index: Option<usize>,
    },
    /// Reorders a device in `instrument_id`'s signal chain from `from_index` to `to_index`.
    #[serde(alias = "reorder_device")]
    ReorderDeviceInChain {
        #[serde(alias = "track_id")]
        instrument_id: String,
        #[serde(alias = "old_index")]
        from_index: usize,
        #[serde(alias = "new_index", alias = "new_slot_index")]
        to_index: usize,
    },
    /// Spawns a new instrument declaration and routes it to `out`.
    SpawnInstrument {
        var_name: String,
        module_type: String,
    },
    /// Spawns a `Sampler` instrument in `.tona` with optional sample path and slice count.
    SpawnSampleChop {
        #[serde(default, alias = "instrument_id", alias = "new_name")]
        var_name: String,
        #[serde(default)]
        sample_path: Option<String>,
        #[serde(default)]
        slice_count: Option<usize>,
    },
    /// Consolidates arrangement clips on `track_id` into a single clip entry in `.tona`.
    ConsolidateClips {
        #[serde(default)]
        track_id: Option<String>,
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
    /// Retries persisting the current studio state to disk.
    #[serde(alias = "save_project")]
    RetrySave,
    /// Synchronizes and flushes any pending outbox mutations to disk.
    SyncOutbox,
    /// Bakes a live punch-in effect call into the `.tona` script.
    BakePunchInFx {
        target_id: String,
        fx_method: String,
        args_code: String,
        section_idx: Option<usize>,
    },
    /// Seeks the live `AudioRuntime` playhead to `target_beat`.
    SeekToBeat { target_beat: f64 },
    /// Seeks the live `AudioRuntime` playhead to `target_beat` with bounded warm pre-roll.
    SeekToBeatWarm { target_beat: f64, tail_beats: f64 },
    /// Computes a quantized look-ahead peer join schedule (`QuantizedJoinPlan`).
    PlanQuantizedPeerJoin {
        master_beat: f64,
        network_one_way_ms: f64,
        quantize_beats: f64,
        min_headroom_ms: f64,
        max_tail_beats: f64,
    },
    /// Quantized or immediate jump to a named song section.
    JumpToSection {
        section_name: String,
        quantized_beats: f64,
    },
    /// Morphs from the playhead into a named section over a number of bars.
    MorphToSection {
        section_name: String,
        morph_bars: f64,
        #[serde(default)]
        curve: MorphCurve,
        quantized_beats: f64,
    },
    /// Updates a live DSP node parameter in-place without recompiling the full graph.
    SetNodeParameter {
        node_name: String,
        param_name: String,
        value: f32,
    },
    /// Engages or releases a momentary live punch-in performance FX pad.
    TriggerPunchInFx {
        fx: PunchInFxKind,
        active: bool,
        intensity: f32,
    },
    /// Renders `frames` audio samples on the live `AudioRuntime` and captures 60 FPS telemetry.
    StepAudioAndCaptureTelemetry { frames: usize },
    /// Queries the full 157-module DSP catalog and supported scales.
    GetModuleCatalog,
    /// Creates or joins a hash-addressed collaborative session (`#s=<hash>`).
    CollabCreateOrJoin {
        session_hash: Option<String>,
        title: Option<String>,
        peer_id: String,
        display_name: String,
        color_hex: String,
    },
    /// Submits a span-rebased collaborative surgical edit.
    CollabSurgicalEdit {
        session_hash: String,
        op: SurgicalSpanEditOp,
    },
    /// Updates collaborator cursor & active section presence.
    CollabUpdateCursor {
        session_hash: String,
        peer_id: String,
        cursor_byte: usize,
        active_section: Option<String>,
        active_instrument: Option<String>,
    },
    /// Saves a named content-addressed snapshot for `session_hash` and `TonaJjRepo`.
    CollabCreateSnapshot {
        session_hash: String,
        peer_id: String,
        label: String,
    },
    /// Restores `session_hash` to `target_revision`.
    CollabRestoreRevision {
        session_hash: String,
        peer_id: String,
        target_revision: u64,
    },
    /// Invokes the `md-tmpl` + `#[llm_tool]` + `agy-bridge` Co-Producer Agent.
    #[serde(alias = "send_agent_prompt")]
    RunCoProducerAgent {
        #[serde(default, alias = "text")]
        prompt: String,
        #[serde(default)]
        mode: Option<AgentTaskMode>,
        #[serde(default)]
        source: Option<String>,
        #[serde(default, alias = "session_id")]
        session_hash: Option<String>,
        #[serde(default, alias = "endpoint")]
        endpoint_url: Option<String>,
        #[serde(default, alias = "model_name")]
        model: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number_opt"
        )]
        context_clip_id: Option<String>,
        #[serde(default, alias = "turn_id")]
        request_id: Option<String>,
    },
    /// Cancels an active Co-Producer Agent turn for `session_hash` / `request_id`.
    #[serde(alias = "cancel_agent_prompt", alias = "cancel_co_producer")]
    CancelCoProducerAgent {
        #[serde(default, alias = "session_id")]
        session_hash: Option<String>,
        #[serde(default, alias = "turn_id")]
        request_id: Option<String>,
    },
    /// Ingests a 4-timestamp NTP `TimingSync` ping/pong exchange into `ClockSyncFilter`.
    IngestTimingSyncSample {
        client_send_ms: f64,
        server_recv_ms: f64,
        server_send_ms: f64,
        client_recv_ms: f64,
    },
    /// Returns the full authoritative `DocumentUpdated` + `StudioStateSnapshot` from Rust.
    #[serde(alias = "get_state")]
    GetStudioState,
    /// Dispatches a strongly-typed `StudioDomainEvent`.
    DispatchStudioEvent {
        event: crate::ffi_studio_state::StudioDomainEvent,
    },
    /// Applies a deterministic AST style mutation (`StyleMutation`) via `AgentBootstrapper::mutate_track_style` (`Track AU.2`).
    MutateTrackStyle {
        #[serde(default)]
        track_id: Option<String>,
        humanize_pct: f32,
        harmonic_tension_pct: f32,
        strum_ms: f32,
        euclidean_density: u32,
        syncopation_pct: f32,
    },
    /// Decodes 16/24/32-bit PCM `.wav` bytes, stores in CAS and `AudioRuntime::sample_bank`, and computes a `MipmapWaveformPyramid` (`Track AV.1`).
    LoadCustomSampleWav {
        sample_name: String,
        wav_bytes: Vec<u8>,
    },
    /// Renders or retrieves a 3-level `MipmapWaveformPyramid` (`16`, `256`, `4096` samples/bucket) for `track_id` (`Track AV.1`).
    GetMipmapWaveformPyramid {
        track_id: String,
        #[serde(default)]
        duration_beats: Option<f64>,
    },
    /// Enables or disables the GPU video subsystem (`RenderSubsystemMask::LIVE_VIDEO`, `Track AW.1`).
    SetVideoSubsystemEnabled { enabled: bool },
    /// Packages the current workspace, `jj` commit DAG, and CAS assets into a `.tona` v3 binary archive (`Track AW.1`).
    #[serde(alias = "export_tona_bundle", alias = "export_tona_bundle_v3")]
    ExportSeekableTonaBundleV3 {
        #[serde(default)]
        session_hash: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number_opt"
        )]
        revision: Option<String>,
    },
    /// Parses a `.tona` v3 binary archive (`TONA_BUNDLE_MAGIC_V3`) via `TonaBundleReader` and restores the workspace (`Track AW.1`).
    ImportSeekableTonaBundleV3 { bundle_bytes: Vec<u8> },
    /// Packages the current project as a canonical plain-text multi-file tree `.zip` (`main.tona`, `tracks/*.tona`, `project.json`, `samples/*`).
    #[serde(alias = "export_project_tree")]
    ExportProjectTreeZip {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        session_hash: Option<String>,
    },
    /// Imports a plain-text multi-file project tree `.zip` (rooted or flat) and restores sources and bundled samples.
    #[serde(alias = "import_project_tree")]
    ImportProjectTreeZip { zip_bytes: Vec<u8> },
    /// Returns the canonical exploded multi-file tree preview (`main.tona`, `tracks/*.tona`, `project.json`, `samples/*`) without mutating session state.
    #[serde(alias = "get_project_tree")]
    GetProjectTreeSnapshot {
        #[serde(default)]
        title: Option<String>,
    },
    /// Queries the authoritative `AudioRouteManager` status, subsystem mask, and spatial state (`Track AX.2`).
    GetAudioRouteStatus,
    /// Reconfigures audio output/input devices, sample rate, buffer size, multi-channel routing, and WASM plugins (`Track AX.2`, `M40.6`).
    #[serde(rename = "configure_audio_device")]
    ConfigureAudioDevice {
        #[serde(default)]
        output_device_id: Option<String>,
        #[serde(default)]
        input_device_id: Option<String>,
        #[serde(default)]
        sample_rate: Option<u32>,
        #[serde(default)]
        buffer_size: Option<u32>,
        #[serde(default)]
        monitor_trim_db: Option<f32>,
        #[serde(default, alias = "input_channels")]
        input_channel_count: Option<u16>,
        #[serde(default)]
        input_route: Option<String>,
        #[serde(default)]
        track_input_routes: Option<alloc::collections::BTreeMap<String, String>>,
        #[serde(default)]
        loaded_wasm_plugins: Option<Vec<crate::studio_preferences::PersistedWasmPluginDescriptor>>,
    },
    /// Enables or disables a calibration test tone on the live audio output (`Track AX.2`).
    #[serde(alias = "play_test_tone")]
    SetCalibrationTestTone {
        #[serde(default = "default_true", alias = "active")]
        enabled: bool,
        #[serde(default)]
        frequency_hz: Option<f32>,
        #[serde(default, alias = "gain")]
        level_db: Option<f32>,
        #[serde(default)]
        driver: Option<String>,
        #[serde(default)]
        output_device: Option<String>,
    },
    /// Exports an Ableton Live Set (`.als`) XML project via the Rust bridge (`Track AX.2`).
    #[serde(alias = "export_als_xml", alias = "export_ableton_als")]
    ExportAbletonAls {
        #[serde(default)]
        bpm: Option<f64>,
    },
    /// Exports a Standard MIDI File (`.mid` SMF Format 1) via the Rust bridge (`Track AX.2`).
    #[serde(alias = "export_smf_midi", alias = "export_midi_smf")]
    ExportMidiSmf {
        #[serde(default)]
        bpm: Option<f64>,
    },
    /// Exports an audio-reactive MP4 or GIF video rendered with the GPU compute pipeline (`Track AV.1`).
    #[serde(alias = "export_video")]
    ExportVideo {
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        fps: Option<f32>,
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        duration_seconds: Option<f64>,
        #[serde(default)]
        start_beat: Option<f64>,
        #[serde(default)]
        end_beat: Option<f64>,
        #[serde(default)]
        section_name: Option<String>,
    },
    /// Renders a single real-time audio-reactive video frame on the GPU compute pipeline (`Track AV.1`).
    #[serde(alias = "render_video_stage_frame")]
    RenderVideoStageFrame {
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        shader_params: Option<Vec<f32>>,
    },
    /// Generates a real AST mutation diff preview on the active track (`Track AY.1`).
    #[serde(alias = "preview_style_mutation")]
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
    /// Resolves an algebraic 3-way musical conflict on a track file (`Track AX.1`).
    #[serde(alias = "resolve_merge_conflict", alias = "resolve_musical_conflict")]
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
    /// Checks out a `jj` revision by `change_id`, `commit_id`, or bookmark.
    #[serde(alias = "jj_checkout_revision")]
    JjCheckoutRevision {
        #[serde(
            default,
            alias = "change_id",
            alias = "revision",
            alias = "commit_id",
            deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number_opt"
        )]
        target_rev: Option<String>,
    },
    /// Queries all active 3-way musical conflicts.
    #[serde(alias = "get_musical_conflicts")]
    GetMusicalConflicts,
    /// Imports a MIDI SMF (`.mid`) byte array into the workspace (replacing or appending tracks).
    #[serde(alias = "import_midi_bytes")]
    ImportMidiBytes {
        #[serde(alias = "bytes")]
        midi_bytes: Vec<u8>,
        #[serde(default)]
        append: Option<bool>,
        #[serde(default)]
        mode: Option<String>,
    },
    /// Imports an Ableton Live Set (.als) XML or gzip-compressed file into the workspace.
    #[serde(alias = "import_als_xml")]
    ImportAlsXml {
        #[serde(default, alias = "xml")]
        als_xml: Option<String>,
        #[serde(default, alias = "bytes")]
        als_bytes: Option<Vec<u8>>,
    },
    /// Applies a surgical replacement to the active script.
    #[serde(alias = "apply_surgical_edit")]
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
    /// Updates 3D head-tracking orientation (`yaw`, `pitch`, `roll` in radians) and spatial output mode (`Track AY.1`).
    SetSpatialHeadTracking {
        yaw_rad: f32,
        pitch_rad: f32,
        roll_rad: f32,
        #[serde(default)]
        output_mode: Option<String>,
    },
    /// Queries the 3-tier `RemoteHostSession` snapshot for `track_id` (`Track AX.2`).
    GetRemoteVstSessionSnapshot { track_id: String },
    /// Dispatches a `RemoteHostCommand` or idle-advance tick to `RemoteHostSession` (`Track AX.2`).
    DispatchRemoteVstEvent {
        track_id: String,
        event_kind: String,
        #[serde(default)]
        index_or_note: Option<u32>,
        #[serde(default)]
        value: Option<f32>,
        #[serde(default)]
        active: Option<bool>,
        #[serde(default)]
        advance_micros: Option<u64>,
    },
    /// Renders offline audio for master or track stem, optionally scoped to a beat range or `#section` (`M5.9`).
    #[serde(alias = "render_offline_audio")]
    RenderOfflineAudio {
        #[serde(default)]
        duration_seconds: Option<f32>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        bit_depth: Option<u16>,
        #[serde(default)]
        sample_rate: Option<u32>,
        #[serde(default)]
        start_beat: Option<f64>,
        #[serde(default)]
        end_beat: Option<f64>,
        #[serde(default)]
        section_name: Option<String>,
    },
    /// Focuses a workspace file (`main.tona` or `tracks/<lane>.tona`) and snapshots the multi-file workspace (`M13.5`).
    #[serde(alias = "select_workspace_file")]
    FocusWorkspaceFile {
        #[serde(alias = "relative_path")]
        track_file: String,
        #[serde(default)]
        main_source: Option<String>,
    },
    /// Applies a full-file or byte-range edit to a workspace file (`main.tona` or `tracks/<lane>.tona`) and re-joins the workspace (`M13.5`).
    #[serde(alias = "apply_workspace_file_edit")]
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
        #[serde(default)]
        main_source: Option<String>,
    },
    /// Lists all durably saved projects in the studio storage directory (`M39.9`).
    ListProjects,
    /// Creates a new durable project in the studio storage directory (`M39.9`).
    CreateProject(Box<crate::ffi_studio_state::CreateProjectInput>),
    /// Switches the active workspace to a durably saved project (`M39.9`).
    #[serde(alias = "open_saved_project")]
    SwitchProject(Box<crate::ffi_studio_state::SwitchProjectInput>),
    /// Duplicates the active project under a new title and durable ID (`M39.9`).
    SaveProjectAs(Box<crate::ffi_studio_state::SaveProjectAsInput>),
    /// Renames a durably saved project's title without touching its `.tona` source (`M39.9`).
    RenameProject(Box<crate::ffi_studio_state::RenameProjectInput>),
    /// Deletes a durably saved project from disk and catalog (`M39.9`).
    DeleteProject(Box<crate::ffi_studio_state::DeleteProjectInput>),
    /// Imports a `.tona` script as a new project or into the active project (`M39.9`).
    ImportTonaFile(Box<crate::ffi_studio_state::ImportTonaFileInput>),
    /// Exports lossless FLAC (`fLaC`) audio with mastering options (`M39.9`).
    ExportFlacAudio(Box<crate::ffi_studio_state::ExportFlacAudioInput>),
    /// Exports master + all instrument stems into a single standard `.zip` archive (`M39.9`).
    ExportStemsZip(Box<crate::ffi_studio_state::ExportStemsZipInput>),
    /// Renders mastered offline WAV audio with optional dither, normalization, or source override (`M39.9`).
    RenderMasteredOfflineAudio(Box<crate::ffi_studio_state::ExportFlacAudioInput>),
    /// Queries Rust SSOT hover documentation at `(line, column)` (`M39.10`).
    GetHoverInfo(Box<crate::ffi_studio_state::HoverOrDefinitionInput>),
    /// Queries Rust SSOT Go-to-Definition span for `symbol` or `(line, column)` (`M39.10`).
    GetDefinitionSpan(Box<crate::ffi_studio_state::HoverOrDefinitionInput>),
    /// Rebases client unacknowledged local edits against an incoming remote edit (`M39.10`).
    RebaseClientPendingEdits(Box<crate::ffi_studio_state::RebaseClientPendingEditsInput>),
    /// Returns the resolved `TonaRack` patch JSON and sidecar path for `track_name`.
    #[serde(rename = "get_tonarack_patch")]
    GetTonaRackPatch { track_name: String },
    /// Validates and saves `patch_json` to `patches/<track>.tonarack.json` and updates `.tona`.
    #[serde(rename = "save_tonarack_patch")]
    SaveTonaRackPatch {
        track_name: String,
        patch_json: String,
    },
    /// Sets the active `MissingPolicy` (`error`, `ignore`, `replace`) and reloads the composition (`ML.107`).
    #[serde(rename = "set_missing_policy")]
    SetMissingPolicy { policy: String },
    /// Returns required host capabilities and the active `MissingPolicy` (`ML.107`).
    #[serde(
        rename = "get_missing_capabilities",
        alias = "get_required_capabilities"
    )]
    GetMissingCapabilities {
        #[serde(default, alias = "source")]
        code: Option<String>,
    },
    /// Downloads and verifies a pinned neural vocal model (`pocket_tts`, `techsinger_svs`) (`ML.107`).
    #[serde(rename = "pull_vocal_model")]
    PullVocalModel {
        #[serde(alias = "model")]
        kind: String,
    },
}

impl Serialize for StudioBridgeRequest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::LoadRemoteScript { code, quantized } => {
                use serde::ser::SerializeMap as _;
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("cmd", "load_script")?;
                map.serialize_entry("code", code)?;
                map.serialize_entry("quantized", quantized)?;
                map.serialize_entry("is_remote", &true)?;
                map.end()
            }
            _ => Self::serialize(self, serializer),
        }
    }
}

impl<'de> Deserialize<'de> for StudioBridgeRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let val = serde_json::Value::deserialize(deserializer)?;
        let mut normalized =
            crate::ffi_studio_events::ffi_studio_events_ext::normalize_studio_bridge_request_json(
                val,
            );
        if let Some(obj) = normalized.as_object_mut()
            && obj.get("cmd").and_then(serde_json::Value::as_str) == Some("load_script")
        {
            if obj
                .remove("is_remote")
                .and_then(|v| v.as_bool())
                .is_some_and(|flag| flag)
            {
                obj.insert(
                    alloc::string::String::from("cmd"),
                    serde_json::Value::String(alloc::string::String::from("load_remote_script")),
                );
            } else if obj.contains_key("workspace_files") || obj.contains_key("is_project_switch") {
                obj.insert(
                    alloc::string::String::from("cmd"),
                    serde_json::Value::String(alloc::string::String::from(
                        "load_script_with_files",
                    )),
                );
            }
        }
        Self::deserialize(normalized).map_err(serde::de::Error::custom)
    }
}

const fn default_step_velocity() -> f32 {
    0.8
}
const fn default_step_duration() -> f32 {
    1.0
}
const fn default_step_probability() -> f32 {
    1.0
}
const fn default_true() -> bool {
    true
}

impl StudioBridgeRequest {
    /// Returns `true` when this request is strictly read-only and safe for `ReadOnlyViewer`
    /// and `CommentOnly` roles on `POST /api/tona/command`.
    #[must_use]
    pub const fn is_viewer_read_only_command(&self) -> bool {
        matches!(
            self,
            Self::GetStudioState
                | Self::GetLens
                | Self::GetWorkspaceLens
                | Self::GetTouchCompletions { .. }
                | Self::GetModuleCatalog
                | Self::GetHoverInfo(_)
                | Self::GetDefinitionSpan(_)
                | Self::GetTonaRackPatch { .. }
        )
    }

    /// Returns `true` when this request performs expensive offline audio/video rendering that
    /// must be gated by the server's render rate and concurrency limiters.
    #[must_use]
    pub const fn is_server_rate_limited_render_command(&self) -> bool {
        use crate::ffi_studio_state::StudioDomainEvent;
        matches!(
            self,
            Self::RenderOfflineAudio { .. }
                | Self::RenderMasteredOfflineAudio(_)
                | Self::ExportVideo { .. }
                | Self::ExportFlacAudio(_)
                | Self::ExportStemsZip(_)
                | Self::StepAudioAndCaptureTelemetry { .. }
                | Self::GetMipmapWaveformPyramid { .. }
                | Self::RenderVideoStageFrame { .. }
                | Self::ConsolidateClips { .. }
                | Self::DispatchStudioEvent {
                    event: StudioDomainEvent::BounceInPlace { .. }
                        | StudioDomainEvent::FreezeTrack { .. }
                        | StudioDomainEvent::ConsolidateSelection { .. }
                        | StudioDomainEvent::RenderCompTakes { .. }
                }
        )
    }

    /// Returns `true` when this request is unconditionally forbidden for [`crate::collab::SessionRole::Jammer`].
    #[must_use]
    pub const fn is_jammer_unconditionally_forbidden(&self) -> bool {
        use crate::ffi_studio_state::StudioDomainEvent;
        matches!(
            self,
            Self::CollabRestoreRevision { .. }
                | Self::JjCheckoutRevision { .. }
                | Self::ImportTonaFile(_)
                | Self::ImportSeekableTonaBundleV3 { .. }
                | Self::ImportProjectTreeZip { .. }
                | Self::ImportAlsXml { .. }
                | Self::ImportMidiBytes { .. }
                | Self::SwitchProject(_)
                | Self::CreateProject(_)
                | Self::DeleteProject(_)
                | Self::DispatchStudioEvent {
                    event: StudioDomainEvent::DeleteTrack { .. }
                        | StudioDomainEvent::JjRestoreOp { .. }
                        | StudioDomainEvent::JjCheckoutRevision { .. }
                        | StudioDomainEvent::JjUndo
                        | StudioDomainEvent::Redo
                        | StudioDomainEvent::ResetProjectToStarter
                        | StudioDomainEvent::JjImportSyncBundle { .. }
                }
        )
    }

    /// Returns `true` when this request mutates host audio hardware state that must never
    /// be exposed to remote clients on `tona-server`.
    #[must_use]
    pub const fn is_host_hardware_command(&self) -> bool {
        matches!(
            self,
            Self::ConfigureAudioDevice { .. }
                | Self::SetCalibrationTestTone { .. }
                | Self::DispatchStudioEvent {
                    event: crate::ffi_studio_state::StudioDomainEvent::PlayTestTone { .. }
                        | crate::ffi_studio_state::StudioDomainEvent::AudioRouteEvent { .. }
                }
        )
    }

    /// Returns `true` when this command carries an internal `session_hash` target that must
    /// match the caller's bound request session rather than implicitly switching slots.
    #[must_use]
    pub const fn requires_strict_caller_session_binding(&self) -> bool {
        matches!(
            self,
            Self::CancelCoProducerAgent { .. }
                | Self::CollabSurgicalEdit { .. }
                | Self::CollabRestoreRevision { .. }
                | Self::CollabCreateSnapshot { .. }
                | Self::CollabUpdateCursor { .. }
                | Self::CollabCreateOrJoin { .. }
        )
    }

    /// Binds and validates any embedded `session_hash` field against `caller_session_id`,
    /// rejecting cross-session tampering attempts on shared server instances.
    ///
    /// # Errors
    ///
    /// Returns an error message when an explicit non-empty `session_hash` does not match
    /// the normalized `caller_session_id`.
    pub fn enforce_server_session_isolation(
        &mut self,
        caller_session_id: &str,
    ) -> Result<(), String> {
        let expected = crate::collab::normalize_session_hash(caller_session_id);
        match self {
            Self::CollabSurgicalEdit { session_hash, .. }
            | Self::CollabRestoreRevision { session_hash, .. }
            | Self::CollabCreateSnapshot { session_hash, .. }
            | Self::CollabUpdateCursor { session_hash, .. } => {
                let candidate = crate::collab::normalize_session_hash(session_hash);
                if candidate != expected {
                    return Err(alloc::format!(
                        "Cross-session bridge command rejected: session_hash '{candidate}' does not match caller session '{expected}'"
                    ));
                }
                *session_hash = expected;
                Ok(())
            }
            Self::CancelCoProducerAgent { session_hash, .. }
            | Self::RunCoProducerAgent { session_hash, .. }
            | Self::CollabCreateOrJoin { session_hash, .. }
            | Self::ExportSeekableTonaBundleV3 { session_hash, .. }
            | Self::ExportProjectTreeZip { session_hash, .. } => {
                if let Some(raw) = session_hash.as_deref().map(str::trim)
                    && !raw.is_empty()
                {
                    let candidate = crate::collab::normalize_session_hash(raw);
                    if candidate != expected {
                        return Err(alloc::format!(
                            "Cross-session bridge command rejected: session_hash '{candidate}' does not match caller session '{expected}'"
                        ));
                    }
                }
                *session_hash = Some(expected);
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
