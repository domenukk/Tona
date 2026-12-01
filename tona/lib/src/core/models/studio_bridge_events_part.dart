part of 'studio_bridge_events.dart';

final Expando<Map<String, String>> _collabSessionViewFilesExpando =
    Expando<Map<String, String>>('CollabSessionViewFiles');

/// Multi-file lane workspace extension on [CollabSessionView] (`M13.7`).
extension CollabSessionViewLaneFilesExt on CollabSessionView {
  /// Multi-file lane workspace map (`relative_path -> source`, `M13.7`).
  Map<String, String> get files {
    final attached = _collabSessionViewFilesExpando[this];
    if (attached != null && attached.isNotEmpty) {
      return attached;
    }
    if (source.isNotEmpty) {
      return Map<String, String>.unmodifiable(<String, String>{
        'main.tona': source,
      });
    }
    return const <String, String>{};
  }

  /// Attaches parsed `files` map from a `CollabSessionView` JSON payload (`M13.7`).
  void attachWorkspaceFilesFromJson(Object? rawFiles) {
    final map = <String, String>{if (source.isNotEmpty) 'main.tona': source};
    if (rawFiles is Map) {
      for (final entry in rawFiles.entries) {
        final key = entry.key.toString().trim();
        final val = entry.value?.toString() ?? '';
        if (key.isNotEmpty) {
          map[key] = val;
        }
      }
    }
    try {
      _collabSessionViewFilesExpando[this] = Map<String, String>.unmodifiable(
        map,
      );
    } catch (err) {
      debugPrint(
        '[CollabSessionViewLaneFilesExt] Failed to attach workspace files: $err',
      );
    }
  }
}

/// Sealed class hierarchy for `CollabServerEvent` envelopes (`crates/tonalang/src/collab/types.rs`).
sealed class StudioBridgeEvent {
  const StudioBridgeEvent();

  factory StudioBridgeEvent.fromJson(Map<String, dynamic> json) {
    final type = (json['type'] as String?) ?? '';
    switch (type) {
      case 'session_state':
        final sessionMap =
            (json['session'] as Map<String, dynamic>?) ??
            const <String, dynamic>{};
        final view = CollabSessionView.fromJson(sessionMap)
          ..attachWorkspaceFilesFromJson(sessionMap['files']);
        return SessionStateBridgeEvent(view);
      case 'edit_applied':
        final spanMap = json['span'] as Map<String, dynamic>?;
        final rawPath = (json['relative_path'] as String?)?.trim();
        return EditAppliedBridgeEvent(
          relativePath:
              (rawPath != null && rawPath.isNotEmpty) ? rawPath : 'main.tona',
          revision: (json['revision'] as num?)?.toInt() ?? 1,
          sha256Hex: (json['sha256_hex'] as String?) ?? '',
          authorPeerId:
              (json['author_peer_id'] as String?) ??
              (json['peer_id'] as String?) ??
              '',
          description:
              (json['description'] as String?) ??
              (json['summary'] as String?) ??
              '',
          rebasedStartByte:
              (json['rebased_start_byte'] as num?)?.toInt() ??
              (spanMap?['start'] as num?)?.toInt() ??
              0,
          rebasedEndByte:
              (json['rebased_end_byte'] as num?)?.toInt() ??
              (spanMap?['end'] as num?)?.toInt() ??
              0,
          replacementText:
              (json['replacement_text'] as String?) ??
              (json['replacement'] as String?) ??
              '',
          source: (json['source'] as String?) ?? '',
          lens:
              json['lens'] is Map<String, dynamic>
                  ? TonaDocumentLens.fromJson(
                    json['lens'] as Map<String, dynamic>,
                  )
                  : TonaDocumentLens.empty,
          jjChangeId: (json['jj_change_id'] as String?) ?? '',
          jjCommitId: (json['jj_commit_id'] as String?) ?? '',
          jjUnifiedDiff: (json['jj_unified_diff'] as String?) ?? '',
        );
      case 'peer_presence_updated':
      case 'update_cursor':
      case 'cursor_updated':
        final rawPeers = json['peers'];
        if (rawPeers is List<dynamic>) {
          return PeerPresenceUpdatedBridgeEvent(
            rawPeers
                .whereType<Map<String, dynamic>>()
                .map(PeerPresence.fromJson)
                .toList(growable: false),
          );
        }
        return PeerPresenceUpdatedBridgeEvent(<PeerPresence>[
          PeerPresence.fromJson(json),
        ]);
      case 'transport_updated':
        return TransportUpdatedBridgeEvent(
          currentBeat: (json['current_beat'] as num?)?.toDouble() ?? 0.0,
          activeSection: json['active_section'] as String?,
          triggeredBy: (json['triggered_by'] as String?) ?? '',
        );
      case 'section_morph_started':
        return SectionMorphStartedBridgeEvent(
          sectionName: (json['section_name'] as String?) ?? '',
          startBeat: (json['start_beat'] as num?)?.toDouble() ?? 0.0,
          endBeat: (json['end_beat'] as num?)?.toDouble() ?? 0.0,
          triggeredBy: (json['triggered_by'] as String?) ?? '',
        );
      case 'punch_in_fx_updated':
        return PunchInFxUpdatedBridgeEvent(
          fx: PunchInFxKind.fromWire((json['fx'] as String?) ?? 'stutter16'),
          active: (json['active'] as bool?) ?? false,
          intensity: (json['intensity'] as num?)?.toDouble() ?? 0.85,
          triggeredBy: (json['triggered_by'] as String?) ?? '',
        );
      case 'snapshot_saved':
        return SnapshotSavedBridgeEvent(
          revision: (json['revision'] as num?)?.toInt() ?? 1,
          sha256Hex: (json['sha256_hex'] as String?) ?? '',
          label: (json['label'] as String?) ?? '',
          cloudSynced: (json['cloud_synced'] as bool?) ?? false,
        );
      case 'telemetry_tick':
        return TelemetryTickBridgeEvent(
          RuntimeTelemetryFrame.fromJson(
            (json['telemetry'] as Map<String, dynamic>?) ??
                const <String, dynamic>{},
          ),
        );
      case 'slider_slidie_updated':
        return SliderSlidieUpdatedBridgeEvent(
          peerId: (json['peer_id'] as String?) ?? '',
          paramName: (json['param_name'] as String?) ?? '',
          value: (json['value'] as num?)?.toDouble() ?? 0.0,
          unit: (json['unit'] as String?) ?? '',
        );
      case 'timing_keyframe':
        return TimingKeyframeBridgeEvent(
          sessionHash: (json['session_hash'] as String?) ?? '',
          leaderPeerId: (json['leader_peer_id'] as String?) ?? '',
          masterBeat: (json['master_beat'] as num?)?.toDouble() ?? 0.0,
          bpm: (json['bpm'] as num?)?.toDouble() ?? 128.0,
          serverTimestampMs:
              (json['server_timestamp_ms'] as num?)?.toInt() ?? 0,
          revision: (json['revision'] as num?)?.toInt() ?? 1,
          sha256Hex: (json['sha256_hex'] as String?) ?? '',
        );
      case 'presence_frame_broadcast':
      case 'presence_frame':
        return PresenceFrameBroadcastBridgeEvent(
          (json['frame'] as Map<String, dynamic>?) ?? json,
        );
      case 'clock_pong':
        return ClockPongBridgeEvent(
          t0ClientMs: (json['t0_client_ms'] as num?)?.toInt() ?? 0,
          serverTsMs: (json['server_ts_ms'] as num?)?.toInt() ?? 0,
          t1ClientMs: DateTime.now().millisecondsSinceEpoch,
        );
      case 'sample_cas_published':
        return SampleCasPublishedBridgeEvent(
          peerId: (json['peer_id'] as String?) ?? '',
          logicalPath: (json['logical_path'] as String?) ?? '',
          sha256Hex: (json['sha256_hex'] as String?) ?? '',
          byteLen: (json['byte_len'] as num?)?.toInt() ?? 0,
        );
      case 'transport_keyframe_broadcast':
      case 'transport_keyframe':
      case 'broadcast_transport_keyframe':
        return TransportKeyframeBroadcastBridgeEvent(
          (json['keyframe'] as Map<String, dynamic>?) ?? json,
        );
      case 'transport_sync_mode_updated':
        return TransportSyncModeUpdatedBridgeEvent(
          peerId: (json['peer_id'] as String?) ?? '',
          mode: (json['mode'] as String?) ?? 'follow_session_transport',
        );
      case 'comment_thread_updated':
        return CommentThreadUpdatedBridgeEvent(
          (json['thread'] as Map<String, dynamic>?) ?? json,
        );
      case 'chat_message_broadcast':
      case 'chat_message':
        return ChatMessageBroadcastBridgeEvent(
          CollabChatMessage.fromJson(
            (json['message'] as Map<String, dynamic>?) ?? json,
          ),
        );
      default:
        return BridgeErrorEvent(
          (json['message'] as String?) ?? 'Unknown bridge event: $type',
        );
    }
  }
}

final class SampleCasPublishedBridgeEvent extends StudioBridgeEvent {
  const SampleCasPublishedBridgeEvent({
    required this.peerId,
    required this.logicalPath,
    required this.sha256Hex,
    required this.byteLen,
  });

  final String peerId;
  final String logicalPath;
  final String sha256Hex;
  final int byteLen;
}

final class SliderSlidieUpdatedBridgeEvent extends StudioBridgeEvent {
  const SliderSlidieUpdatedBridgeEvent({
    required this.peerId,
    required this.paramName,
    required this.value,
    required this.unit,
  });

  final String peerId;
  final String paramName;
  final double value;
  final String unit;
}

final class TimingKeyframeBridgeEvent extends StudioBridgeEvent {
  const TimingKeyframeBridgeEvent({
    required this.sessionHash,
    required this.leaderPeerId,
    required this.masterBeat,
    required this.bpm,
    required this.serverTimestampMs,
    required this.revision,
    required this.sha256Hex,
  });

  final String sessionHash;
  final String leaderPeerId;
  final double masterBeat;
  final double bpm;
  final int serverTimestampMs;
  final int revision;
  final String sha256Hex;
}

final class SessionStateBridgeEvent extends StudioBridgeEvent {
  const SessionStateBridgeEvent(this.session);
  final CollabSessionView session;
}

final class EditAppliedBridgeEvent extends StudioBridgeEvent {
  const EditAppliedBridgeEvent({
    this.relativePath = 'main.tona',
    required this.revision,
    required this.sha256Hex,
    required this.authorPeerId,
    required this.description,
    required this.rebasedStartByte,
    required this.rebasedEndByte,
    required this.replacementText,
    required this.source,
    required this.lens,
    this.jjChangeId = '',
    this.jjCommitId = '',
    this.jjUnifiedDiff = '',
  });

  final String relativePath;
  final int revision;
  final String sha256Hex;
  final String authorPeerId;
  final String description;
  final int rebasedStartByte;
  final int rebasedEndByte;
  final String replacementText;
  final String source;
  final TonaDocumentLens lens;
  final String jjChangeId;
  final String jjCommitId;
  final String jjUnifiedDiff;
}

final class PeerPresenceUpdatedBridgeEvent extends StudioBridgeEvent {
  const PeerPresenceUpdatedBridgeEvent(this.peers);
  final List<PeerPresence> peers;
}

final class TransportUpdatedBridgeEvent extends StudioBridgeEvent {
  const TransportUpdatedBridgeEvent({
    required this.currentBeat,
    required this.activeSection,
    required this.triggeredBy,
  });

  final double currentBeat;
  final String? activeSection;
  final String triggeredBy;
}

/// A peer started a live morph into [sectionName]; the playhead keeps running.
final class SectionMorphStartedBridgeEvent extends StudioBridgeEvent {
  const SectionMorphStartedBridgeEvent({
    required this.sectionName,
    required this.startBeat,
    required this.endBeat,
    required this.triggeredBy,
  });

  final String sectionName;
  final double startBeat;
  final double endBeat;
  final String triggeredBy;
}

final class PunchInFxUpdatedBridgeEvent extends StudioBridgeEvent {
  const PunchInFxUpdatedBridgeEvent({
    required this.fx,
    required this.active,
    required this.intensity,
    required this.triggeredBy,
  });

  final PunchInFxKind fx;
  final bool active;
  final double intensity;
  final String triggeredBy;
}

final class SnapshotSavedBridgeEvent extends StudioBridgeEvent {
  const SnapshotSavedBridgeEvent({
    required this.revision,
    required this.sha256Hex,
    required this.label,
    required this.cloudSynced,
  });

  final int revision;
  final String sha256Hex;
  final String label;
  final bool cloudSynced;
}

final class TelemetryTickBridgeEvent extends StudioBridgeEvent {
  const TelemetryTickBridgeEvent(this.telemetry);
  final RuntimeTelemetryFrame telemetry;
}

final class PresenceFrameBroadcastBridgeEvent extends StudioBridgeEvent {
  const PresenceFrameBroadcastBridgeEvent(this.frameJson);
  final Map<String, dynamic> frameJson;
}

final class ClockPongBridgeEvent extends StudioBridgeEvent {
  const ClockPongBridgeEvent({
    required this.t0ClientMs,
    required this.serverTsMs,
    required this.t1ClientMs,
  });

  final int t0ClientMs;
  final int serverTsMs;
  final int t1ClientMs;
}

final class TransportKeyframeBroadcastBridgeEvent extends StudioBridgeEvent {
  const TransportKeyframeBroadcastBridgeEvent(this.keyframeJson);
  final Map<String, dynamic> keyframeJson;
}

final class TransportSyncModeUpdatedBridgeEvent extends StudioBridgeEvent {
  const TransportSyncModeUpdatedBridgeEvent({
    required this.peerId,
    required this.mode,
  });

  final String peerId;
  final String mode;
}

final class CommentThreadUpdatedBridgeEvent extends StudioBridgeEvent {
  const CommentThreadUpdatedBridgeEvent(this.threadJson);
  final Map<String, dynamic> threadJson;
}

final class ChatMessageBroadcastBridgeEvent extends StudioBridgeEvent {
  const ChatMessageBroadcastBridgeEvent(this.message);
  final CollabChatMessage message;
}

final class BridgeErrorEvent extends StudioBridgeEvent {
  const BridgeErrorEvent(this.message);
  final String message;
}
