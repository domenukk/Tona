use std::fmt::Write;

pub fn append_intents(out: &mut String, part_b: bool) {
    let intent_defs = [
        (
            "EditCodeText",
            "edit_code_text",
            vec![("newText", "String", "new_text", false)],
        ),
        (
            "MoveClip",
            "move_clip",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("newStart", "Beat", "new_start", false),
                ("targetTrackId", "TrackId", "target_track_id", true),
            ],
        ),
        (
            "TrimClipStart",
            "trim_clip_start",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("newStart", "Beat", "new_start", false),
            ],
        ),
        (
            "TrimClipEnd",
            "trim_clip_end",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("newEnd", "Beat", "new_end", false),
            ],
        ),
        (
            "SlipClipContent",
            "slip_clip_content",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("offset", "Beat", "offset", false),
            ],
        ),
        (
            "SplitClip",
            "split_clip",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("splitAt", "Beat", "split_at", false),
            ],
        ),
        (
            "DuplicateClip",
            "duplicate_clip",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("targetStart", "Beat", "target_start", true),
            ],
        ),
        (
            "PasteClips",
            "paste_clips",
            vec![
                ("targetTrackId", "TrackId", "target_track_id", false),
                ("pasteAt", "Beat", "paste_at", false),
                ("clipIds", "List<ClipId>", "clip_ids", false),
            ],
        ),
        (
            "DeleteClips",
            "delete_clips",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipIds", "List<ClipId>", "clip_ids", false),
            ],
        ),
        (
            "SetClipGainDb",
            "set_clip_gain_db",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("gain", "Db", "gain", false),
            ],
        ),
        (
            "SetClipFade",
            "set_clip_fade",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("fadeIn", "Beat", "fade_in", false),
                ("fadeOut", "Beat", "fade_out", false),
            ],
        ),
        (
            "ToggleClipMute",
            "toggle_clip_mute",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
            ],
        ),
        (
            "RenameClip",
            "rename_clip",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("name", "String", "name", false),
            ],
        ),
        (
            "SetClipColor",
            "set_clip_color",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("colorHex", "String", "color_hex", false),
            ],
        ),
        (
            "SetLoopRegion",
            "set_loop_region",
            vec![
                ("start", "Beat", "start", false),
                ("end", "Beat", "end", false),
            ],
        ),
        (
            "ToggleLoop",
            "toggle_loop",
            vec![("enabled", "bool", "enabled", true)],
        ),
        (
            "UpsertMarker",
            "upsert_marker",
            vec![
                ("markerId", "MarkerId", "marker_id", true),
                ("position", "Beat", "position", false),
                ("label", "String", "label", false),
                ("colorHex", "String", "color_hex", true),
            ],
        ),
        (
            "DeleteMarker",
            "delete_marker",
            vec![("markerId", "MarkerId", "marker_id", false)],
        ),
        (
            "SetTempoBpm",
            "set_tempo_bpm",
            vec![("bpm", "double", "bpm", false)],
        ),
        (
            "SetTimeSignature",
            "set_time_signature",
            vec![
                ("numerator", "int", "numerator", false),
                ("denominator", "int", "denominator", false),
            ],
        ),
        (
            "AddTrack",
            "add_track",
            vec![
                ("name", "String", "name", false),
                ("trackType", "String", "track_type", false),
            ],
        ),
        (
            "DuplicateTrack",
            "duplicate_track",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "DeleteTrack",
            "delete_track",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "RenameTrack",
            "rename_track",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("name", "String", "name", false),
            ],
        ),
        (
            "ReorderTrack",
            "reorder_track",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("newIndex", "int", "new_index", false),
            ],
        ),
        (
            "SetTrackColor",
            "set_track_color",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("colorHex", "String", "color_hex", false),
            ],
        ),
        (
            "SetTrackVolumeDb",
            "set_track_volume_db",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("volume", "Db", "volume", false),
            ],
        ),
        (
            "SetTrackPan",
            "set_track_pan",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("pan", "Pan", "pan", false),
            ],
        ),
        (
            "ToggleTrackMute",
            "toggle_track_mute",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "ToggleTrackSolo",
            "toggle_track_solo",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "ToggleTrackArm",
            "toggle_track_arm",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "SetTrackSendLevel",
            "set_track_send_level",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("sendIndex", "int", "send_index", false),
                ("levelDb", "Db", "level_db", false),
            ],
        ),
        (
            "InsertDevice",
            "insert_device",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", true),
                ("deviceType", "String", "device_type", false),
                ("slotIndex", "int", "slot_index", false),
            ],
        ),
        (
            "RemoveDevice",
            "remove_device",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", false),
            ],
        ),
        (
            "ReorderDevice",
            "reorder_device",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", false),
                ("newSlotIndex", "int", "new_slot_index", false),
            ],
        ),
        (
            "ToggleDeviceBypass",
            "toggle_device_bypass",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", false),
            ],
        ),
        (
            "SetDeviceParam",
            "set_device_param",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", false),
                ("paramId", "ParamId", "param_id", false),
                ("value", "double", "value", false),
            ],
        ),
        (
            "ResetDeviceParam",
            "reset_device_param",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("deviceId", "DeviceId", "device_id", false),
                ("paramId", "ParamId", "param_id", false),
            ],
        ),
        (
            "AddModulator",
            "add_modulator",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("modulatorType", "String", "modulator_type", false),
                ("targetDeviceId", "DeviceId", "target_device_id", false),
                ("targetParamId", "ParamId", "target_param_id", false),
            ],
        ),
        (
            "SetModulationDepth",
            "set_modulation_depth",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("modulatorId", "int", "modulator_id", false),
                ("depth", "double", "depth", false),
            ],
        ),
        (
            "RemoveModulator",
            "remove_modulator",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("modulatorId", "int", "modulator_id", false),
            ],
        ),
        (
            "UpsertAutomationPoint",
            "upsert_automation_point",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("laneId", "int", "lane_id", false),
                ("position", "Beat", "position", false),
                ("value", "double", "value", false),
            ],
        ),
        (
            "MoveAutomationPoint",
            "move_automation_point",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("laneId", "int", "lane_id", false),
                ("pointIndex", "int", "point_index", false),
                ("newPosition", "Beat", "new_position", false),
                ("newValue", "double", "new_value", false),
            ],
        ),
        (
            "DeleteAutomationPoint",
            "delete_automation_point",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("laneId", "int", "lane_id", false),
                ("pointIndex", "int", "point_index", false),
            ],
        ),
        (
            "SetAutomationCurve",
            "set_automation_curve",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("laneId", "int", "lane_id", false),
                ("segmentIndex", "int", "segment_index", false),
                ("curveType", "String", "curve_type", false),
                ("tension", "double", "tension", false),
            ],
        ),
        (
            "ToggleDrumStep",
            "toggle_drum_step",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("patternIndex", "int", "pattern_index", false),
                ("voice", "int", "voice", false),
                ("step", "int", "step", false),
            ],
        ),
        (
            "SetDrumStepVelocity",
            "set_drum_step_velocity",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("patternIndex", "int", "pattern_index", false),
                ("voice", "int", "voice", false),
                ("step", "int", "step", false),
                ("velocity", "int", "velocity", false),
            ],
        ),
        (
            "SetDrumEuclid",
            "set_drum_euclid",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("patternIndex", "int", "pattern_index", false),
                ("voice", "int", "voice", false),
                ("hits", "int", "hits", false),
                ("steps", "int", "steps", false),
                ("rotation", "int", "rotation", false),
            ],
        ),
        (
            "AddNote",
            "add_note",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteId", "NoteId", "note_id", true),
                ("pitch", "int", "pitch", false),
                ("start", "Beat", "start", false),
                ("duration", "Beat", "duration", false),
                ("velocity", "int", "velocity", false),
            ],
        ),
        (
            "MoveNotes",
            "move_notes",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteIds", "List<NoteId>", "note_ids", false),
                ("deltaPitch", "int", "delta_pitch", false),
                ("deltaStart", "Beat", "delta_start", false),
            ],
        ),
        (
            "ResizeNotes",
            "resize_notes",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteIds", "List<NoteId>", "note_ids", false),
                ("deltaDuration", "Beat", "delta_duration", false),
            ],
        ),
        (
            "DeleteNotes",
            "delete_notes",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteIds", "List<NoteId>", "note_ids", false),
            ],
        ),
        (
            "SetNoteVelocity",
            "set_note_velocity",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteIds", "List<NoteId>", "note_ids", false),
                ("velocity", "int", "velocity", false),
            ],
        ),
        (
            "SetNoteExpression",
            "set_note_expression",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteId", "NoteId", "note_id", false),
                ("expressionKind", "String", "expression_kind", false),
                ("value", "double", "value", false),
            ],
        ),
        (
            "QuantizeNotes",
            "quantize_notes",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("clipId", "ClipId", "clip_id", false),
                ("noteIds", "List<NoteId>", "note_ids", false),
                ("grid", "Beat", "grid", false),
            ],
        ),
        (
            "LaunchScene",
            "launch_scene",
            vec![("sceneIndex", "int", "scene_index", false)],
        ),
        (
            "LaunchClipSlot",
            "launch_clip_slot",
            vec![
                ("trackId", "TrackId", "track_id", false),
                ("slotIndex", "int", "slot_index", false),
            ],
        ),
        (
            "StopClipTrack",
            "stop_clip_track",
            vec![("trackId", "TrackId", "track_id", false)],
        ),
        (
            "ReturnToArrangement",
            "return_to_arrangement",
            vec![("trackId", "TrackId", "track_id", true)],
        ),
        (
            "SetSceneFollowAction",
            "set_scene_follow_action",
            vec![
                ("sceneIndex", "int", "scene_index", false),
                ("action", "String", "action", false),
                ("durationBeats", "Beat", "duration_beats", false),
            ],
        ),
        (
            "ExecuteLiveCommand",
            "execute_live_command",
            vec![("command", "String", "command", false)],
        ),
        (
            "AddSection",
            "add_section",
            vec![
                ("name", "String", "name", false),
                ("lengthBars", "double", "length_bars", false),
            ],
        ),
        (
            "ResizeSection",
            "resize_section",
            vec![
                ("sectionId", "SectionId", "section_id", false),
                ("newLengthBars", "double", "new_length_bars", false),
            ],
        ),
        (
            "RenameSection",
            "rename_section",
            vec![
                ("sectionId", "SectionId", "section_id", false),
                ("newName", "String", "new_name", false),
            ],
        ),
        (
            "DuplicateSection",
            "duplicate_section",
            vec![("sectionId", "SectionId", "section_id", false)],
        ),
        (
            "DeleteSection",
            "delete_section",
            vec![("sectionId", "SectionId", "section_id", false)],
        ),
    ];

    let split_idx = intent_defs.len() / 2;
    let slice = if part_b {
        &intent_defs[split_idx..]
    } else {
        &intent_defs[..split_idx]
    };

    for (class_suffix, wire_tag, fields) in slice {
        let class_name = format!("StudioIntent{class_suffix}");
        let field_decls_str = if fields.is_empty() {
            String::new()
        } else {
            let decls: Vec<String> = fields
                .iter()
                .map(|(f_name, f_type, _, is_opt)| {
                    let opt_str = if *is_opt { "?" } else { "" };
                    format!("final {f_type}{opt_str} {f_name};")
                })
                .collect();
            format!("{} ", decls.join(" "))
        };
        let ctor_params: Vec<String> = fields
            .iter()
            .map(|(f_name, _, _, is_opt)| {
                if *is_opt {
                    format!("this.{f_name}")
                } else {
                    format!("required this.{f_name}")
                }
            })
            .collect();
        let ctor_str = if ctor_params.is_empty() {
            String::new()
        } else {
            format!("{{{}}}", ctor_params.join(", "))
        };
        let to_json_entries: Vec<String> = fields
            .iter()
            .map(|(f_name, f_type, json_key, is_opt)| {
                let val_expr = match *f_type {
                    "int" | "double" | "String" | "bool" => f_name.to_string(),
                    "List<ClipId>" | "List<NoteId>" => {
                        format!("{f_name}.map((e) => e.toJson()).toList()")
                    }
                    _ => {
                        if *is_opt {
                            format!("{f_name}?.toJson()")
                        } else {
                            format!("{f_name}.toJson()")
                        }
                    }
                };
                format!("'{json_key}': {val_expr}")
            })
            .collect();
        let map_content = to_json_entries.join(", ");
        let from_json_args: Vec<String> = fields
            .iter()
            .map(|(f_name, f_type, json_key, is_opt)| {
                let parse_expr = match *f_type {
                    "int" => if *is_opt { format!("j['{json_key}'] != null ? (j['{json_key}'] as num).toInt() : null") } else { format!("(j['{json_key}'] as num).toInt()") },
                    "double" => if *is_opt { format!("j['{json_key}'] != null ? (j['{json_key}'] as num).toDouble() : null") } else { format!("(j['{json_key}'] as num).toDouble()") },
                    "String" => if *is_opt { format!("j['{json_key}'] as String?") } else { format!("j['{json_key}'] as String") },
                    "bool" => if *is_opt { format!("j['{json_key}'] as bool?") } else { format!("j['{json_key}'] as bool") },
                    "List<ClipId>" => format!("(j['{json_key}'] as List<Object?>).map((e) => ClipId.fromJson(e)).toList()"),
                    "List<NoteId>" => format!("(j['{json_key}'] as List<Object?>).map((e) => NoteId.fromJson(e)).toList()"),
                    newtype => if *is_opt { format!("j['{json_key}'] != null ? {newtype}.fromJson(j['{json_key}']) : null") } else { format!("{newtype}.fromJson(j['{json_key}'])") },
                };
                format!("{f_name}: {parse_expr}")
            })
            .collect();
        let args_str = from_json_args.join(", ");
        let eq_clauses: Vec<String> = fields
            .iter()
            .map(|(f_name, f_type, _, _)| {
                if f_type.starts_with("List<") {
                    format!("_listEquals(other.{f_name}, {f_name})")
                } else {
                    format!("other.{f_name} == {f_name}")
                }
            })
            .collect();
        let eq_expr = if eq_clauses.is_empty() {
            "true".into()
        } else {
            eq_clauses.join(" && ")
        };
        let hash_expr = if fields.is_empty() {
            format!("{}.hashCode", class_name.len())
        } else if fields.len() == 1 {
            let (f_name, f_type, _, _) = &fields[0];
            if f_type.starts_with("List<") {
                format!("Object.hashAll({f_name})")
            } else {
                format!("{f_name}.hashCode")
            }
        } else {
            let hashes: Vec<String> = fields
                .iter()
                .map(|(f_name, f_type, _, _)| {
                    if f_type.starts_with("List<") {
                        format!("Object.hashAll({f_name})")
                    } else {
                        f_name.to_string()
                    }
                })
                .collect();
            format!("Object.hash({})", hashes.join(", "))
        };
        write!(
            out,
            "final class {class_name} extends StudioIntent {{\n  {field_decls_str}const {class_name}({ctor_str}); @override Map<String, Object?> toJson() => <String, Object?>{{'{wire_tag}': <String, Object?>{{{map_content}}}}}; factory {class_name}.fromJson(Map<String, Object?> j) => {class_name}({args_str}); @override bool operator ==(Object other) => identical(this, other) || other is {class_name} && {eq_expr}; @override int get hashCode => {hash_expr};\n}}\n"
        ).unwrap();
    }
}

pub fn append_sync_protocol(out: &mut String) {
    out.push_str(r"
// Sync Protocol & Handshake
enum SyncState {
  localOffline, connecting, handshaking, rebasingOutbox, onlineSynced, conflictPending;
  String toJson() => switch (this) {
    localOffline => 'local_offline', connecting => 'connecting', handshaking => 'handshaking',
    rebasingOutbox => 'rebasing_outbox', onlineSynced => 'online_synced', conflictPending => 'conflict_pending',
  };
  static SyncState fromJson(Object? j) => switch (j as String?) {
    'local_offline' => localOffline, 'connecting' => connecting, 'handshaking' => handshaking,
    'rebasing_outbox' => rebasingOutbox, 'online_synced' => onlineSynced, 'conflict_pending' => conflictPending,
    _ => throw FormatException('Unknown SyncState: $j'),
  };
}

enum ConflictResolution {
  keepMine, keepRemote, openDiff;
  String toJson() => switch (this) {
    keepMine => 'keep_mine', keepRemote => 'keep_remote', openDiff => 'open_diff',
  };
  static ConflictResolution fromJson(Object? j) => switch (j as String?) {
    'keep_mine' => keepMine, 'keep_remote' => keepRemote, 'open_diff' => openDiff,
    _ => throw FormatException('Unknown ConflictResolution: $j'),
  };
}

final class OpLogRecord {
  final OpId opId; final Rev baseRev; final ClientSeq clientSeq; final StudioIntent intent; final String? patch; final int timestampMs;
  const OpLogRecord({required this.opId, required this.baseRev, required this.clientSeq, required this.intent, this.patch, this.timestampMs = 0});
  Map<String, Object?> toJson() => <String, Object?>{'op_id': opId.toJson(), 'base_rev': baseRev.toJson(), 'client_seq': clientSeq.toJson(), 'intent': intent.toJson(), if (patch != null) 'patch': patch, 'timestamp_ms': timestampMs};
  factory OpLogRecord.fromJson(Map<String, Object?> j) => OpLogRecord(opId: OpId.fromJson(j['op_id']), baseRev: Rev.fromJson(j['base_rev']), clientSeq: ClientSeq.fromJson(j['client_seq']), intent: StudioIntent.fromJson(j['intent'] as Map<String, Object?>), patch: j['patch'] as String?, timestampMs: (j['timestamp_ms'] as num?)?.toInt() ?? 0);
  @override bool operator ==(Object other) => identical(this, other) || other is OpLogRecord && other.opId == opId && other.baseRev == baseRev && other.clientSeq == clientSeq && other.intent == intent && other.patch == patch && other.timestampMs == timestampMs; @override int get hashCode => Object.hash(opId, baseRev, clientSeq, intent, patch, timestampMs);
}

final class Hello {
  final String sessionId; final String clientId; final Rev lastSeenServerRev; final int outboxLen;
  const Hello({required this.sessionId, required this.clientId, required this.lastSeenServerRev, required this.outboxLen});
  Map<String, Object?> toJson() => <String, Object?>{'session_id': sessionId, 'client_id': clientId, 'last_seen_server_rev': lastSeenServerRev.toJson(), 'outbox_len': outboxLen};
  factory Hello.fromJson(Map<String, Object?> j) => Hello(sessionId: j['session_id'] as String, clientId: j['client_id'] as String, lastSeenServerRev: Rev.fromJson(j['last_seen_server_rev']), outboxLen: (j['outbox_len'] as num).toInt());
  @override bool operator ==(Object other) => identical(this, other) || other is Hello && other.sessionId == sessionId && other.clientId == clientId && other.lastSeenServerRev == lastSeenServerRev && other.outboxLen == outboxLen; @override int get hashCode => Object.hash(sessionId, clientId, lastSeenServerRev, outboxLen);
}

final class ServerCatchUp {
  final Rev currentRev; final List<OpLogRecord> missedOps; final int serverEpoch;
  const ServerCatchUp({required this.currentRev, required this.missedOps, required this.serverEpoch});
  Map<String, Object?> toJson() => <String, Object?>{'current_rev': currentRev.toJson(), 'missed_ops': missedOps.map((e) => e.toJson()).toList(), 'server_epoch': serverEpoch};
  factory ServerCatchUp.fromJson(Map<String, Object?> j) => ServerCatchUp(currentRev: Rev.fromJson(j['current_rev']), missedOps: (j['missed_ops'] as List<Object?>).map((e) => OpLogRecord.fromJson(e as Map<String, Object?>)).toList(), serverEpoch: (j['server_epoch'] as num).toInt());
  @override bool operator ==(Object other) => identical(this, other) || other is ServerCatchUp && other.currentRev == currentRev && _listEquals(other.missedOps, missedOps) && other.serverEpoch == serverEpoch; @override int get hashCode => Object.hash(currentRev, Object.hashAll(missedOps), serverEpoch);
}

final class ClientCatchUpAck {
  final List<OpLogRecord> rebasedOps;
  const ClientCatchUpAck({required this.rebasedOps});
  Map<String, Object?> toJson() => <String, Object?>{'rebased_ops': rebasedOps.map((e) => e.toJson()).toList()};
  factory ClientCatchUpAck.fromJson(Map<String, Object?> j) => ClientCatchUpAck(rebasedOps: (j['rebased_ops'] as List<Object?>).map((e) => OpLogRecord.fromJson(e as Map<String, Object?>)).toList());
  @override bool operator ==(Object other) => identical(this, other) || other is ClientCatchUpAck && _listEquals(other.rebasedOps, rebasedOps); @override int get hashCode => Object.hashAll(rebasedOps);
}

final class ForkBookmark {
  final String name; final String peerId; final int timestampMs; final Rev baseRev;
  const ForkBookmark({required this.name, required this.peerId, required this.timestampMs, required this.baseRev});
  Map<String, Object?> toJson() => <String, Object?>{'name': name, 'peer_id': peerId, 'timestamp_ms': timestampMs, 'base_rev': baseRev.toJson()};
  factory ForkBookmark.fromJson(Map<String, Object?> j) => ForkBookmark(name: j['name'] as String, peerId: j['peer_id'] as String, timestampMs: (j['timestamp_ms'] as num).toInt(), baseRev: Rev.fromJson(j['base_rev']));
  @override bool operator ==(Object other) => identical(this, other) || other is ForkBookmark && other.name == name && other.peerId == peerId && other.timestampMs == timestampMs && other.baseRev == baseRev; @override int get hashCode => Object.hash(name, peerId, timestampMs, baseRev);
}

final class ConflictRecord {
  final String conflictId; final ForkBookmark bookmark; final OpLogRecord localOp; final OpLogRecord remoteOp; final ConflictResolution resolution; final String targetKey;
  const ConflictRecord({required this.conflictId, required this.bookmark, required this.localOp, required this.remoteOp, required this.resolution, required this.targetKey});
  Map<String, Object?> toJson() => <String, Object?>{'conflict_id': conflictId, 'bookmark': bookmark.toJson(), 'local_op': localOp.toJson(), 'remote_op': remoteOp.toJson(), 'resolution': resolution.toJson(), 'target_key': targetKey};
  factory ConflictRecord.fromJson(Map<String, Object?> j) => ConflictRecord(conflictId: j['conflict_id'] as String, bookmark: ForkBookmark.fromJson(j['bookmark'] as Map<String, Object?>), localOp: OpLogRecord.fromJson(j['local_op'] as Map<String, Object?>), remoteOp: OpLogRecord.fromJson(j['remote_op'] as Map<String, Object?>), resolution: ConflictResolution.fromJson(j['resolution']), targetKey: j['target_key'] as String);
  @override bool operator ==(Object other) => identical(this, other) || other is ConflictRecord && other.conflictId == conflictId && other.bookmark == bookmark && other.localOp == localOp && other.remoteOp == remoteOp && other.resolution == resolution && other.targetKey == targetKey; @override int get hashCode => Object.hash(conflictId, bookmark, localOp, remoteOp, resolution, targetKey);
}

sealed class SyncMessage {
  const SyncMessage();
  Map<String, Object?> toJson();
  static SyncMessage fromJson(Map<String, Object?> j) {
    final tag = j.keys.first;
    final payload = j[tag] as Map<String, Object?>;
    return switch (tag) {
      'hello' => SyncMessageHello(Hello.fromJson(payload)),
      'server_catch_up' => SyncMessageServerCatchUp(ServerCatchUp.fromJson(payload)),
      'client_catch_up_ack' => SyncMessageClientCatchUpAck(ClientCatchUpAck.fromJson(payload)),
      _ => throw FormatException('Unknown SyncMessage tag: $tag'),
    };
  }
}
final class SyncMessageHello extends SyncMessage {
  final Hello hello; const SyncMessageHello(this.hello);
  @override Map<String, Object?> toJson() => <String, Object?>{'hello': hello.toJson()};
  @override bool operator ==(Object other) => identical(this, other) || other is SyncMessageHello && other.hello == hello; @override int get hashCode => hello.hashCode;
}
final class SyncMessageServerCatchUp extends SyncMessage {
  final ServerCatchUp catchUp; const SyncMessageServerCatchUp(this.catchUp);
  @override Map<String, Object?> toJson() => <String, Object?>{'server_catch_up': catchUp.toJson()};
  @override bool operator ==(Object other) => identical(this, other) || other is SyncMessageServerCatchUp && other.catchUp == catchUp; @override int get hashCode => catchUp.hashCode;
}
final class SyncMessageClientCatchUpAck extends SyncMessage {
  final ClientCatchUpAck ack; const SyncMessageClientCatchUpAck(this.ack);
  @override Map<String, Object?> toJson() => <String, Object?>{'client_catch_up_ack': ack.toJson()};
  @override bool operator ==(Object other) => identical(this, other) || other is SyncMessageClientCatchUpAck && other.ack == ack; @override int get hashCode => ack.hashCode;
}
");
}
