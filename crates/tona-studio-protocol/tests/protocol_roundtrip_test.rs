use serde::{Deserialize, Serialize};
use tona_studio_protocol::*;

extern crate alloc;

fn assert_roundtrip<T>(val: &T)
where
    T: Serialize + for<'de> Deserialize<'de> + PartialEq + core::fmt::Debug,
{
    // Test postcard roundtrip
    let bin = serialize_postcard(val).expect("postcard serialization failed");
    let decoded_bin: T = deserialize_postcard(&bin).expect("postcard deserialization failed");
    assert_eq!(val, &decoded_bin, "postcard roundtrip mismatch");

    // Test JSON roundtrip
    let json_str = serialize_json(val).expect("json serialization failed");
    let decoded_json: T = deserialize_json(&json_str).expect("json deserialization failed");
    assert_eq!(val, &decoded_json, "json roundtrip mismatch");
}

#[test]
fn test_all_newtypes_roundtrip() {
    assert_roundtrip(&ClientSeq(42));
    assert_roundtrip(&Rev(100));
    assert_roundtrip(&SliceVersion(7));
    assert_roundtrip(&TrackId(1));
    assert_roundtrip(&ClipId(2));
    assert_roundtrip(&DeviceId(3));
    assert_roundtrip(&NodeId(4));
    assert_roundtrip(&ParamId(5));
    assert_roundtrip(&MarkerId(6));
    assert_roundtrip(&SectionId(7));
    assert_roundtrip(&NoteId(8));
    assert_roundtrip(&OpId(0x1234_5678_9abc_def0_1234_5678_9abc_def0));
    assert_roundtrip(&Beat(16.5));
    assert_roundtrip(&Db(-6.0));
    assert_roundtrip(&Pan(0.25));
}

fn sample_intents() -> alloc::vec::Vec<StudioIntent> {
    alloc::vec![
        StudioIntent::EditCodeText {
            new_text: "bpm: 120\n".into(),
        },
        StudioIntent::MoveClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_start: Beat(4.0),
            target_track_id: Some(TrackId(2)),
        },
        StudioIntent::TrimClipStart {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_start: Beat(2.0),
        },
        StudioIntent::TrimClipEnd {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_end: Beat(8.0),
        },
        StudioIntent::SlipClipContent {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            offset: Beat(1.0),
        },
        StudioIntent::SplitClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            split_at: Beat(6.0),
        },
        StudioIntent::DuplicateClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            target_start: Some(Beat(12.0)),
        },
        StudioIntent::PasteClips {
            target_track_id: TrackId(2),
            paste_at: Beat(16.0),
            clip_ids: alloc::vec![ClipId(2), ClipId(3)],
        },
        StudioIntent::DeleteClips {
            track_id: TrackId(1),
            clip_ids: alloc::vec![ClipId(2)],
        },
        StudioIntent::SetClipGainDb {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            gain: Db(-3.5),
        },
        StudioIntent::SetClipFade {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            fade_in: Beat(0.5),
            fade_out: Beat(1.0),
        },
        StudioIntent::ToggleClipMute {
            track_id: TrackId(1),
            clip_id: ClipId(2),
        },
        StudioIntent::RenameClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            name: "Main Lead".into(),
        },
        StudioIntent::SetClipColor {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            color_hex: "#38BDF8".into(),
        },
        StudioIntent::SetLoopRegion {
            start: Beat(4.0),
            end: Beat(12.0),
        },
        StudioIntent::ToggleLoop {
            enabled: Some(true),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(1)),
            position: Beat(16.0),
            label: "Verse 1".into(),
            color_hex: Some("#F43F5E".into()),
        },
        StudioIntent::DeleteMarker {
            marker_id: MarkerId(1),
        },
        StudioIntent::SetTempoBpm { bpm: 128.0 },
        StudioIntent::SetTimeSignature {
            numerator: 4,
            denominator: 4,
        },
        StudioIntent::AddTrack {
            name: "Bass 808".into(),
            track_type: "synth".into(),
        },
        StudioIntent::DeleteTrack {
            track_id: TrackId(3),
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(1),
            name: "Drums".into(),
        },
        StudioIntent::ReorderTrack {
            track_id: TrackId(2),
            new_index: 0,
        },
        StudioIntent::SetTrackColor {
            track_id: TrackId(1),
            color_hex: "#10B981".into(),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(0.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(1),
            pan: Pan(-0.2),
        },
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(1),
        },
        StudioIntent::ToggleTrackSolo {
            track_id: TrackId(1),
        },
        StudioIntent::ToggleTrackArm {
            track_id: TrackId(1),
        },
        StudioIntent::SetTrackSendLevel {
            track_id: TrackId(1),
            send_index: 0,
            level_db: Db(-12.0),
        },
        StudioIntent::InsertDevice {
            track_id: TrackId(1),
            device_id: Some(DeviceId(10)),
            device_type: "Reverb".into(),
            slot_index: 1,
        },
        StudioIntent::RemoveDevice {
            track_id: TrackId(1),
            device_id: DeviceId(10),
        },
        StudioIntent::ReorderDevice {
            track_id: TrackId(1),
            device_id: DeviceId(10),
            new_slot_index: 0,
        },
        StudioIntent::ToggleDeviceBypass {
            track_id: TrackId(1),
            device_id: DeviceId(10),
        },
        StudioIntent::SetDeviceParam {
            track_id: TrackId(1),
            device_id: DeviceId(10),
            param_id: ParamId(1),
            value: 0.75,
        },
        StudioIntent::ResetDeviceParam {
            track_id: TrackId(1),
            device_id: DeviceId(10),
            param_id: ParamId(1),
        },
        StudioIntent::AddModulator {
            track_id: TrackId(1),
            modulator_type: "LFO".into(),
            target_device_id: DeviceId(10),
            target_param_id: ParamId(1),
        },
        StudioIntent::SetModulationDepth {
            track_id: TrackId(1),
            modulator_id: 1,
            depth: 0.5,
        },
        StudioIntent::RemoveModulator {
            track_id: TrackId(1),
            modulator_id: 1,
        },
        StudioIntent::UpsertAutomationPoint {
            track_id: TrackId(1),
            lane_id: 2,
            position: Beat(4.0),
            value: 0.6,
        },
        StudioIntent::MoveAutomationPoint {
            track_id: TrackId(1),
            lane_id: 2,
            point_index: 0,
            new_position: Beat(5.0),
            new_value: 0.8,
        },
        StudioIntent::DeleteAutomationPoint {
            track_id: TrackId(1),
            lane_id: 2,
            point_index: 0,
        },
        StudioIntent::SetAutomationCurve {
            track_id: TrackId(1),
            lane_id: 2,
            segment_index: 0,
            curve_type: "s_curve".into(),
            tension: 0.4,
        },
        StudioIntent::ToggleDrumStep {
            track_id: TrackId(1),
            pattern_index: 0,
            voice: 0,
            step: 4,
        },
        StudioIntent::SetDrumStepVelocity {
            track_id: TrackId(1),
            pattern_index: 0,
            voice: 0,
            step: 4,
            velocity: 110,
        },
        StudioIntent::SetDrumEuclid {
            track_id: TrackId(1),
            pattern_index: 0,
            voice: 0,
            hits: 5,
            steps: 16,
            rotation: 2,
        },
        StudioIntent::AddNote {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_id: Some(NoteId(100)),
            pitch: 60,
            start: Beat(0.0),
            duration: Beat(1.0),
            velocity: 100,
        },
        StudioIntent::MoveNotes {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_ids: alloc::vec![NoteId(100)],
            delta_pitch: 2,
            delta_start: Beat(1.0),
        },
        StudioIntent::ResizeNotes {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_ids: alloc::vec![NoteId(100)],
            delta_duration: Beat(0.5),
        },
        StudioIntent::DeleteNotes {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_ids: alloc::vec![NoteId(100)],
        },
        StudioIntent::SetNoteVelocity {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_ids: alloc::vec![NoteId(100)],
            velocity: 120,
        },
        StudioIntent::SetNoteExpression {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_id: NoteId(100),
            expression_kind: "pressure".into(),
            value: 0.9,
        },
        StudioIntent::QuantizeNotes {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            note_ids: alloc::vec![NoteId(100)],
            grid: Beat(0.25),
        },
        StudioIntent::LaunchScene { scene_index: 1 },
        StudioIntent::LaunchClipSlot {
            track_id: TrackId(1),
            slot_index: 0,
        },
        StudioIntent::StopClipTrack {
            track_id: TrackId(1),
        },
        StudioIntent::ReturnToArrangement {
            track_id: Some(TrackId(1)),
        },
        StudioIntent::SetSceneFollowAction {
            scene_index: 1,
            action: "next".into(),
            duration_beats: Beat(16.0),
        },
        StudioIntent::AddSection {
            name: "Chorus".into(),
            length_bars: 8.0,
        },
        StudioIntent::ResizeSection {
            section_id: SectionId(1),
            new_length_bars: 16.0,
        },
        StudioIntent::RenameSection {
            section_id: SectionId(1),
            new_name: "Outro".into(),
        },
        StudioIntent::DuplicateSection {
            section_id: SectionId(1),
        },
        StudioIntent::DeleteSection {
            section_id: SectionId(1),
        },
    ]
}

#[test]
fn test_all_64_intents_roundtrip() {
    let intents = sample_intents();
    assert_eq!(intents.len(), 64, "Must test exactly 64 intent variants");

    for (idx, intent) in intents.iter().enumerate() {
        assert_roundtrip(intent);

        // Also test wrapped in ClientEnvelope
        let env = ClientEnvelope {
            client_seq: ClientSeq(idx as u64 + 1),
            base_rev: Rev(10),
            command: StudioCommand::ApplyIntent(intent.clone()),
        };
        assert_roundtrip(&env);
    }
}

#[test]
fn test_all_studio_commands_roundtrip() {
    let commands = alloc::vec![
        StudioCommand::OpenProject {
            path: "/path/to/song.tona".into(),
        },
        StudioCommand::SaveProject {
            path: Some("/path/to/song.tona".into()),
            force: true,
        },
        StudioCommand::SaveProject {
            path: None,
            force: false,
        },
        StudioCommand::ExportFile {
            format: "wav".into(),
            output_path: "/out.wav".into(),
            sample_rate: 48000,
        },
        StudioCommand::ApplyIntent(StudioIntent::ToggleLoop { enabled: None }),
        StudioCommand::Undo,
        StudioCommand::Redo,
        StudioCommand::Transport(TransportCommand::Play),
        StudioCommand::Transport(TransportCommand::Pause),
        StudioCommand::Transport(TransportCommand::Stop),
        StudioCommand::Transport(TransportCommand::TogglePlay),
        StudioCommand::Transport(TransportCommand::Seek {
            position: Beat(32.0),
        }),
        StudioCommand::Transport(TransportCommand::SetLoop {
            start: Beat(16.0),
            end: Beat(32.0),
            enabled: true,
        }),
        StudioCommand::Transport(TransportCommand::ToggleLoop),
        StudioCommand::Transport(TransportCommand::SetBpm { bpm: 140.0 }),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: true }),
        StudioCommand::UpdatePreferences {
            preferences_json: "{\"theme\":\"dark\"}".into(),
        },
        StudioCommand::BindShortcut {
            action: "play_pause".into(),
            key_combination: "Space".into(),
        },
        StudioCommand::AgentChat(AgentCommand::Prompt {
            prompt: "add a synth lead".into(),
            context_clip_id: Some(ClipId(3)),
        }),
        StudioCommand::AgentChat(AgentCommand::Cancel {
            request_id: "req_123".into(),
        }),
        StudioCommand::AgentChat(AgentCommand::AcceptDiff {
            request_id: "req_123".into(),
        }),
        StudioCommand::AgentChat(AgentCommand::RejectDiff {
            request_id: "req_123".into(),
        }),
        StudioCommand::Collab(CollabCommand::Join {
            peer_id: "peer_1".into(),
            display_name: "Alice".into(),
            color_hex: "#F43F5E".into(),
        }),
        StudioCommand::Collab(CollabCommand::Leave {
            peer_id: "peer_1".into(),
        }),
        StudioCommand::Collab(CollabCommand::Heartbeat {
            peer_id: "peer_1".into(),
            cursor_byte: 120,
            active_section: Some("Chorus".into()),
            active_track: Some(TrackId(1)),
        }),
        StudioCommand::Collab(CollabCommand::SendChat {
            text: "Sounds great!".into(),
            reply_to_id: None,
        }),
    ];

    for (seq, cmd) in commands.into_iter().enumerate() {
        assert_roundtrip(&cmd);
        let envelope = ClientEnvelope::new(ClientSeq(seq as u64 + 1), Rev(5), cmd);
        assert_roundtrip(&envelope);
    }
}

#[test]
fn test_all_server_envelopes_roundtrip() {
    let envelopes = alloc::vec![
        ServerEnvelope::Snapshot {
            rev: Rev(10),
            epoch_ms: 1_700_000_000_000,
            source: r#"bpm: 128
kick = Drum(#kick)"#
                .into(),
            slice_version: SliceVersion(2),
        },
        ServerEnvelope::Delta {
            rev: Rev(11),
            op_id: OpId(999),
            client_seq: Some(ClientSeq(42)),
            description: "Move clip 2 to beat 4".into(),
            patch: "@@ -1,1 +1,1 @@".into(),
        },
        ServerEnvelope::Delta {
            rev: Rev(12),
            op_id: OpId(1000),
            client_seq: None,
            description: "Remote peer op".into(),
            patch: String::new(),
        },
        ServerEnvelope::Reject {
            client_seq: ClientSeq(42),
            code: 4001,
            reason: "Invalid note duration".into(),
        },
        ServerEnvelope::CompileDiagnostics {
            rev: Rev(11),
            diagnostics: alloc::vec![
                DiagnosticItem::new(
                    DiagnosticSeverity::Error,
                    "Unknown identifier 'foo'".into(),
                    10,
                    13,
                    2,
                    5,
                ),
                DiagnosticItem::new(
                    DiagnosticSeverity::Warning,
                    "Unused track 'lead'".into(),
                    20,
                    24,
                    3,
                    1,
                ),
            ],
        },
        ServerEnvelope::RealtimeTelemetry {
            playhead_beat: Beat(16.25),
            bpm: 128.0,
            is_playing: true,
            cpu_load: 0.125,
            peak_db: Db(-1.2),
            rms_db: Db(-8.4),
            peak_l: None,
            peak_r: None,
            lufs: None,
            track_peaks: alloc::collections::BTreeMap::new(),
            active_source_spans: alloc::vec![],
        },
        ServerEnvelope::RealtimeTelemetry {
            playhead_beat: Beat(4.5),
            bpm: 128.0,
            is_playing: true,
            cpu_load: 0.25,
            peak_db: Db(-3.0),
            rms_db: Db(-9.0),
            peak_l: Some(0.707),
            peak_r: Some(0.5),
            lufs: Some(-14.2),
            track_peaks: alloc::collections::BTreeMap::from([(
                "lead".into(),
                [0.65_f32, 0.48_f32],
            )]),
            active_source_spans: alloc::vec![ActiveSourceSpanDto::new(12, 28, 5.0)],
        },
        ServerEnvelope::AgentStream {
            request_id: "agent_req_42".into(),
            chunk: "Adding reverb to track 1...".into(),
            is_done: false,
            error: None,
        },
        ServerEnvelope::AgentStream {
            request_id: "agent_req_42".into(),
            chunk: "Done".into(),
            is_done: true,
            error: Some("partial warning".into()),
        },
        ServerEnvelope::SaveStatusChanged {
            status: SaveStatus::Saving,
        },
        ServerEnvelope::SaveStatusChanged {
            status: SaveStatus::SavedLocal { local_ops_count: 5 },
        },
        ServerEnvelope::SaveStatusChanged {
            status: SaveStatus::Synced {
                rev: Rev(15),
                peer_count: 3,
            },
        },
        ServerEnvelope::SaveStatusChanged {
            status: SaveStatus::Error {
                message: "Disk quota exceeded".into(),
            },
        },
    ];

    for env in &envelopes {
        assert_roundtrip(env);
    }
}
