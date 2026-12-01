import 'package:flutter/foundation.dart' show debugPrint, immutable;
import 'package:flutter/painting.dart';

import 'studio_models.dart';

part 'studio_bridge_events_part.dart';

int _utf16OffsetFromUtf8Bytes(String source, int utf8ByteOffset) {
  if (utf8ByteOffset <= 0 || source.isEmpty) return 0;
  int bytes = 0;
  int idx = 0;
  while (idx < source.length) {
    final unit = source.codeUnitAt(idx);
    int charBytes;
    int step = 1;
    if (unit < 0x80) {
      charBytes = 1;
    } else if (unit < 0x800) {
      charBytes = 2;
    } else if (unit >= 0xD800 &&
        unit <= 0xDBFF &&
        idx + 1 < source.length &&
        (source.codeUnitAt(idx + 1) & 0xFC00) == 0xDC00) {
      charBytes = 4;
      step = 2;
    } else {
      charBytes = 3;
    }
    if (bytes + charBytes > utf8ByteOffset) break;
    bytes += charBytes;
    idx += step;
  }
  return idx;
}

Color _parsePeerHexColor(String hex) {
  final clean = hex.replaceAll('#', '').trim();
  if (clean.length == 6) {
    final val = int.tryParse('FF$clean', radix: 16);
    if (val != null) {
      return Color(val);
    }
  }
  return const Color(0xFF38BDF8);
}

/// Collaborator peer presence (`PeerPresence` in `crates/tonalang/src/collab/types.rs`).
@immutable
class PeerPresence {
  const PeerPresence({
    required this.peerId,
    required this.displayName,
    required this.colorHex,
    required this.cursorByte,
    required this.activeSection,
    required this.activeInstrument,
    required this.lastSeenUnixMs,
  });

  factory PeerPresence.fromJson(Map<String, dynamic> json) {
    return PeerPresence(
      peerId: (json['peer_id'] as String?) ?? '',
      displayName: (json['display_name'] as String?) ?? 'Peer',
      colorHex: (json['color_hex'] as String?) ?? '#38BDF8',
      cursorByte: (json['cursor_byte'] as num?)?.toInt() ?? 0,
      activeSection: json['active_section'] as String?,
      activeInstrument: json['active_instrument'] as String?,
      lastSeenUnixMs: (json['last_seen_unix_ms'] as num?)?.toInt() ?? 0,
    );
  }

  final String peerId;
  final String displayName;
  final String colorHex;
  final int cursorByte;
  final String? activeSection;
  final String? activeInstrument;
  final int lastSeenUnixMs;

  Color get peerColor => _parsePeerHexColor(colorHex);

  /// Computes the 1-indexed line number of UTF-8 [cursorByte] within [source].
  int resolveLineInSource(String source) {
    final limit = _utf16OffsetFromUtf8Bytes(source, cursorByte);
    int line = 1;
    for (int i = 0; i < limit && i < source.length; i++) {
      if (source.codeUnitAt(i) == 0x0A) {
        line++;
      }
    }
    return line;
  }
}

/// Live highlight metadata for the most recent surgical edit applied by a remote peer.
@immutable
class RemotePeerEditHighlight {
  const RemotePeerEditHighlight({
    required this.peerId,
    required this.displayName,
    required this.colorHex,
    required this.revision,
    required this.startByte,
    required this.endByte,
    required this.description,
  });

  final String peerId;
  final String displayName;
  final String colorHex;
  final int revision;
  final int startByte;
  final int endByte;
  final String description;

  Color get peerColor => _parsePeerHexColor(colorHex);

  /// Computes the 1-indexed line number of UTF-8 [startByte] within [source].
  int resolveLineInSource(String source) {
    final limit = _utf16OffsetFromUtf8Bytes(source, startByte);
    int line = 1;
    for (int i = 0; i < limit && i < source.length; i++) {
      if (source.codeUnitAt(i) == 0x0A) {
        line++;
      }
    }
    return line;
  }
}

/// Real-time collaborative chat message broadcast across a session (`M8.9`).
@immutable
class CollabChatMessage {
  const CollabChatMessage({
    required this.id,
    required this.sessionHash,
    required this.authorPeerId,
    required this.authorName,
    required this.authorColor,
    required this.text,
    required this.timestampMs,
    this.referencedLine,
    this.referencedTrackId,
  });

  factory CollabChatMessage.fromJson(Map<String, dynamic> json) {
    return CollabChatMessage(
      id: (json['id'] as String?) ?? '',
      sessionHash: (json['session_hash'] as String?) ?? 'local',
      authorPeerId: (json['author_peer_id'] as String?) ?? '',
      authorName: (json['author_name'] as String?) ?? 'Peer',
      authorColor: (json['author_color'] as String?) ?? '#38BDF8',
      text: (json['text'] as String?) ?? '',
      timestampMs: (json['timestamp_ms'] as num?)?.toInt() ?? 0,
      referencedLine: (json['referenced_line'] as num?)?.toInt(),
      referencedTrackId: json['referenced_track_id'] as String?,
    );
  }

  final String id;
  final String sessionHash;
  final String authorPeerId;
  final String authorName;
  final String authorColor;
  final String text;
  final int timestampMs;
  final int? referencedLine;
  final String? referencedTrackId;

  Color get peerColor => _parsePeerHexColor(authorColor);

  Map<String, Object?> toJson() => <String, Object?>{
    'id': id,
    'session_hash': sessionHash,
    'author_peer_id': authorPeerId,
    'author_name': authorName,
    'author_color': authorColor,
    'text': text,
    'timestamp_ms': timestampMs,
    'referenced_line': referencedLine,
    'referenced_track_id': referencedTrackId,
  };
}

/// Real-time remote peer slider adjustment ("slider slidie") state for a parameter.
@immutable
class RemoteSliderSlidieState {
  const RemoteSliderSlidieState({
    required this.peerId,
    required this.displayName,
    required this.colorHex,
    required this.paramName,
    required this.value,
    required this.unit,
  });

  final String peerId;
  final String displayName;
  final String colorHex;
  final String paramName;
  final double value;
  final String unit;

  Color get peerColor => _parsePeerHexColor(colorHex);

  String get formattedValue =>
      '${value.toStringAsFixed(value.truncateToDouble() == value ? 0 : 1)}$unit';
}

/// Revision log entry (`SessionRevisionEntry` in `crates/tonalang/src/collab/types.rs`).
@immutable
class SessionRevisionEntry {
  const SessionRevisionEntry({
    required this.revision,
    required this.sha256Hex,
    required this.authorPeerId,
    required this.timestampUnixMs,
    required this.description,
    required this.editStartByte,
    required this.editEndByte,
    required this.replacementLen,
    required this.sourceSnapshot,
    this.jjChangeId = '',
    this.jjCommitId = '',
    this.jjUnifiedDiff = '',
  });

  factory SessionRevisionEntry.fromJson(Map<String, dynamic> json) {
    return SessionRevisionEntry(
      revision: (json['revision'] as num?)?.toInt() ?? 1,
      sha256Hex: (json['sha256_hex'] as String?) ?? '',
      authorPeerId: (json['author_peer_id'] as String?) ?? 'system',
      timestampUnixMs: (json['timestamp_unix_ms'] as num?)?.toInt() ?? 0,
      description: (json['description'] as String?) ?? '',
      editStartByte: (json['edit_start_byte'] as num?)?.toInt() ?? 0,
      editEndByte: (json['edit_end_byte'] as num?)?.toInt() ?? 0,
      replacementLen: (json['replacement_len'] as num?)?.toInt() ?? 0,
      sourceSnapshot: (json['source_snapshot'] as String?) ?? '',
      jjChangeId: (json['jj_change_id'] as String?) ?? '',
      jjCommitId: (json['jj_commit_id'] as String?) ?? '',
      jjUnifiedDiff: (json['jj_unified_diff'] as String?) ?? '',
    );
  }

  final int revision;
  final String sha256Hex;
  final String authorPeerId;
  final int timestampUnixMs;
  final String description;
  final int editStartByte;
  final int editEndByte;
  final int replacementLen;
  final String sourceSnapshot;
  final String jjChangeId;
  final String jjCommitId;
  final String jjUnifiedDiff;
}

/// Complete collaborative session view (`CollabSessionView` in `crates/tonalang/src/collab/types.rs`).
@immutable
class CollabSessionView {
  const CollabSessionView({
    required this.sessionHash,
    required this.shareUrlFragment,
    required this.title,
    required this.revision,
    required this.sha256Hex,
    required this.source,
    required this.lens,
    required this.peers,
    required this.history,
    required this.telemetry,
    this.commentThreads = const <Map<String, dynamic>>[],
    this.chatMessages = const <CollabChatMessage>[],
    this.sampleCasRefs = const <String, String>{},
  });

  factory CollabSessionView.fromJson(Map<String, dynamic> json) {
    final rawPeers = (json['peers'] as List<dynamic>?) ?? const <dynamic>[];
    final rawHist = (json['history'] as List<dynamic>?) ?? const <dynamic>[];
    final rawComments = json['comment_threads'];
    final parsedComments = <Map<String, dynamic>>[
      if (rawComments is List)
        ...rawComments.whereType<Map<String, dynamic>>()
      else if (rawComments is Map)
        ...rawComments.values.whereType<Map<String, dynamic>>(),
    ];
    final rawChats =
        (json['chat_messages'] as List<dynamic>?) ?? const <dynamic>[];
    final rawCas = json['sample_cas_refs'];
    final parsedCas = <String, String>{
      if (rawCas is Map)
        for (final entry in rawCas.entries)
          if (entry.key != null && entry.value != null)
            entry.key.toString().trim(): entry.value.toString().trim(),
    };
    return CollabSessionView(
      sessionHash: (json['session_hash'] as String?) ?? 'default00001',
      shareUrlFragment:
          (json['share_url_fragment'] as String?) ?? '#s=default00001',
      title: (json['title'] as String?) ?? 'Live Tona Session',
      revision: (json['revision'] as num?)?.toInt() ?? 1,
      sha256Hex: (json['sha256_hex'] as String?) ?? '',
      source: (json['source'] as String?) ?? '',
      lens:
          json['lens'] is Map<String, dynamic>
              ? TonaDocumentLens.fromJson(json['lens'] as Map<String, dynamic>)
              : TonaDocumentLens.empty,
      peers: rawPeers
          .whereType<Map<String, dynamic>>()
          .map(PeerPresence.fromJson)
          .toList(growable: false),
      history: rawHist
          .whereType<Map<String, dynamic>>()
          .map(SessionRevisionEntry.fromJson)
          .toList(growable: false),
      telemetry:
          json['telemetry'] is Map<String, dynamic>
              ? RuntimeTelemetryFrame.fromJson(
                json['telemetry'] as Map<String, dynamic>,
              )
              : RuntimeTelemetryFrame.idle,
      commentThreads: List<Map<String, dynamic>>.unmodifiable(parsedComments),
      chatMessages: rawChats
          .whereType<Map<String, dynamic>>()
          .map(CollabChatMessage.fromJson)
          .toList(growable: false),
      sampleCasRefs: Map<String, String>.unmodifiable(parsedCas),
    );
  }

  final String sessionHash;
  final String shareUrlFragment;
  final String title;
  final int revision;
  final String sha256Hex;
  final String source;
  final TonaDocumentLens lens;
  final List<PeerPresence> peers;
  final List<SessionRevisionEntry> history;
  final RuntimeTelemetryFrame telemetry;
  final List<Map<String, dynamic>> commentThreads;
  final List<CollabChatMessage> chatMessages;
  final Map<String, String> sampleCasRefs;
}

/// Tool call trace entry returned by `get_session_tool_trace()` (`AgentToolTraceEntry`).
@immutable
class AgentToolTraceEntry {
  const AgentToolTraceEntry({
    required this.toolName,
    required this.argumentsJson,
    required this.outputSummary,
  });

  factory AgentToolTraceEntry.fromJson(Map<String, dynamic> json) {
    return AgentToolTraceEntry(
      toolName:
          (json['tool_name'] as String?) ?? (json['tool'] as String?) ?? '',
      argumentsJson:
          (json['arguments_json'] as String?) ??
          (json['detail'] as String?) ??
          '',
      outputSummary:
          (json['output_summary'] as String?) ??
          (json['status'] as String?) ??
          'ok',
    );
  }

  final String toolName;
  final String argumentsJson;
  final String outputSummary;
}

/// Single conversation turn in the AI Co-Producer Drawer.
@immutable
class AgentChatTurn {
  const AgentChatTurn({
    required this.prompt,
    required this.mode,
    required this.reply,
    required this.proposedCode,
    required this.toolTrace,
    required this.model,
    required this.isError,
  });

  final String prompt;
  final AgentTaskMode mode;
  final String reply;
  final String? proposedCode;
  final List<AgentToolTraceEntry> toolTrace;
  final String model;
  final bool isError;
}
