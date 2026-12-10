import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;

import '../../features/studio/timeline_ruler_and_markers.dart';
import '../../features/studio/track_header_column.dart';
import '../../features/studio/web_embed_player_card.dart';
import '../constants/app_constants.dart';
import '../models/studio_models.dart';
import '../models/studio_preferences_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../view_models/collab_view_model.dart';
import 'studio_bridge_web.dart' show preserveBrowserUrlFragment;
import 'tona_studio_controller.dart';

part 'tona_studio_collab_ot_part.dart';
part 'tona_studio_collab_presence_part.dart';
part 'tona_studio_collab_sample_cas_part.dart';
part 'tona_studio_collab_transport_part.dart';
part 'tona_studio_jj_multifile_part.dart';

/// Per-peer transport synchronization mode (`M8.4`).
enum CollabTransportSyncMode {
  /// Local Play/Stop/Seek broadcasts a room [CollabTransportKeyframe] and incoming room keyframes drive local playback.
  followSessionTransport('follow_session_transport', 'Follow Session'),

  /// Local Play/Stop/Seek/Solo stays strictly local (`Independent Audition`) and incoming room keyframes do not override local playback.
  independentAudition('independent_audition', 'Independent Audition');

  const CollabTransportSyncMode(this.wireValue, this.label);
  final String wireValue;
  final String label;

  static CollabTransportSyncMode fromWire(String? raw) {
    if (raw == independentAudition.wireValue) {
      return independentAudition;
    }
    return followSessionTransport;
  }
}

/// Shared session transport playback state (`M8.4`).
enum CollabTransportSyncState {
  playing('playing'),
  stopped('stopped'),
  paused('paused');

  const CollabTransportSyncState(this.wireValue);
  final String wireValue;

  static CollabTransportSyncState fromWire(String? raw) {
    switch (raw) {
      case 'playing':
        return playing;
      case 'paused':
        return paused;
      default:
        return stopped;
    }
  }
}

/// 8-sample sliding-window median NTP clock-offset estimator (`M8.4`).
class NtpClockOffsetEstimator {
  NtpClockOffsetEstimator({this.windowSize = 8});

  final int windowSize;
  final ListQueue<double> _offsetsMs = ListQueue<double>();
  final ListQueue<double> _rttsMs = ListQueue<double>();

  /// Records a `(t0ClientMs, serverTsMs, t1ClientMs)` sample into the 8-sample window
  /// and returns the updated median clock offset in milliseconds (`\hat{\theta}`).
  double recordSample({
    required int t0ClientMs,
    required int serverTsMs,
    required int t1ClientMs,
  }) {
    final theta = serverTsMs.toDouble() - ((t0ClientMs + t1ClientMs) * 0.5);
    final rtt = math.max(0, t1ClientMs - t0ClientMs).toDouble();
    if (_offsetsMs.length >= windowSize) {
      _offsetsMs.removeFirst();
    }
    if (_rttsMs.length >= windowSize) {
      _rttsMs.removeFirst();
    }
    _offsetsMs.addLast(theta);
    _rttsMs.addLast(rtt);
    return medianOffsetMs;
  }

  /// Number of samples currently in the sliding window (`0..8`).
  int get sampleCount => _offsetsMs.length;

  /// Sliding-window median clock offset `\hat{\theta}` in milliseconds.
  double get medianOffsetMs {
    if (_offsetsMs.isEmpty) {
      return 0.0;
    }
    final sorted = _offsetsMs.toList(growable: false)..sort();
    final mid = sorted.length ~/ 2;
    if (sorted.length.isEven) {
      return (sorted[mid - 1] + sorted[mid]) * 0.5;
    }
    return sorted[mid];
  }

  /// Minimum observed round-trip time in milliseconds across the current window.
  double get minRttMs {
    if (_rttsMs.isEmpty) {
      return 0.0;
    }
    return _rttsMs.reduce(math.min);
  }

  /// Converts a local client timestamp `localClientMs` into estimated server time (`local + \hat{\theta}`).
  double estimatedServerTimeMs(int localClientMs) {
    return localClientMs.toDouble() + medianOffsetMs;
  }
}

/// Type alias matching M8.4 specification for [NtpClockOffsetEstimator].
typedef NtpClockEstimator = NtpClockOffsetEstimator;

/// Authoritative room transport keyframe broadcast when a peer in `FollowSessionTransport` mode presses Play, Stop, or Seek (`M8.4`).
@immutable
class CollabTransportKeyframe {
  const CollabTransportKeyframe({
    required this.state,
    required this.anchorBeat,
    required this.anchorServerMs,
    required this.bpm,
    required this.initiatedBy,
    this.loopRegion,
  });

  factory CollabTransportKeyframe.fromJson(Map<String, dynamic> json) {
    (double, double)? parsedLoop;
    final rawLoop = json['loop_region'];
    if (rawLoop is List && rawLoop.length >= 2) {
      final start = (rawLoop[0] as num?)?.toDouble();
      final end = (rawLoop[1] as num?)?.toDouble();
      if (start != null && end != null) {
        parsedLoop = (start, end);
      }
    }
    return CollabTransportKeyframe(
      state: CollabTransportSyncState.fromWire(json['state'] as String?),
      anchorBeat: (json['anchor_beat'] as num?)?.toDouble() ?? 0.0,
      anchorServerMs: (json['anchor_server_ms'] as num?)?.toInt() ?? 0,
      bpm: (json['bpm'] as num?)?.toDouble() ?? 128.0,
      initiatedBy: (json['initiated_by'] as String?) ?? '',
      loopRegion: parsedLoop,
    );
  }

  final CollabTransportSyncState state;
  final double anchorBeat;
  final int anchorServerMs;
  final double bpm;
  final (double, double)? loopRegion;
  final String initiatedBy;

  /// Computes the exact clock-offset-compensated beat position at `serverNowMs`.
  double computeCompensatedBeatAtServerMs(double serverNowMs) {
    if (state != CollabTransportSyncState.playing || bpm <= 0.0) {
      return math.max(0.0, anchorBeat);
    }
    final elapsedMs = serverNowMs - anchorServerMs.toDouble();
    final rawBeat = anchorBeat + (elapsedMs / 60000.0) * bpm;
    final loop = loopRegion;
    if (loop != null && loop.$2 > loop.$1 && rawBeat >= loop.$2) {
      final span = loop.$2 - loop.$1;
      final wrapped = (rawBeat - loop.$1) % span;
      return loop.$1 + (wrapped < 0.0 ? wrapped + span : wrapped);
    }
    return math.max(0.0, rawBeat);
  }

  /// Computes the exact clock-offset-compensated beat position for a peer at `localClientMs`
  /// using the peer's [NtpClockOffsetEstimator].
  double computeCompensatedBeatAt(
    int localClientMs,
    NtpClockOffsetEstimator estimator,
  ) {
    final estServerMs = estimator.estimatedServerTimeMs(localClientMs);
    return computeCompensatedBeatAtServerMs(estServerMs);
  }

  /// Converts a beat discrepancy between two peers at `bpm` into milliseconds of transport skew.
  static double beatSkewMs(double beatA, double beatB, double bpm) {
    if (bpm <= 0.0) {
      return 0.0;
    }
    return ((beatA - beatB).abs() / bpm) * 60000.0;
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'state': state.wireValue,
    'anchor_beat': anchorBeat,
    'anchor_server_ms': anchorServerMs,
    'bpm': bpm,
    if (loopRegion != null)
      'loop_region': <double>[loopRegion!.$1, loopRegion!.$2],
    'initiated_by': initiatedBy,
  };
}

/// Ephemeral live knob scrub payload embedded in an [EphemeralPeerPresenceFrame] (`M8.3`).
@immutable
class ActiveKnobScrubState {
  const ActiveKnobScrubState({
    required this.trackId,
    required this.deviceIdx,
    required this.paramId,
    required this.normalizedValue,
    required this.formattedValue,
  });

  factory ActiveKnobScrubState.fromJson(Map<String, dynamic> json) {
    return ActiveKnobScrubState(
      trackId: (json['track_id'] as String?) ?? '',
      deviceIdx: (json['device_idx'] as num?)?.toInt() ?? 0,
      paramId: (json['param_id'] as String?) ?? '',
      normalizedValue: ((json['normalized_value'] as num?)?.toDouble() ?? 0.0)
          .clamp(0.0, 1.0),
      formattedValue: (json['formatted_value'] as String?) ?? '',
    );
  }

  final String trackId;
  final int deviceIdx;
  final String paramId;
  final double normalizedValue;
  final String formattedValue;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'track_id': trackId,
    'device_idx': deviceIdx,
    'param_id': paramId,
    'normalized_value': normalizedValue.clamp(0.0, 1.0),
    'formatted_value': formattedValue,
  };
}

/// Lightweight 30 Hz (`33 ms` throttle) ephemeral presence frame (`M8.3`).
@immutable
class EphemeralPeerPresenceFrame {
  const EphemeralPeerPresenceFrame({
    required this.peerId,
    required this.displayName,
    required this.colorHex,
    this.avatarHead = '',
    this.cursorLine = 1,
    this.cursorCol = 1,
    this.selectedTrackId,
    this.selectedClipId,
    this.activeKnobDrag,
  });

  factory EphemeralPeerPresenceFrame.fromJson(Map<String, dynamic> json) {
    final rawKnob = json['active_knob_drag'];
    return EphemeralPeerPresenceFrame(
      peerId: (json['peer_id'] as String?) ?? '',
      displayName: (json['display_name'] as String?) ?? '',
      colorHex: (json['color_hex'] as String?) ?? '#38BDF8',
      avatarHead: (json['avatar_head'] as String?) ?? '',
      cursorLine: (json['cursor_line'] as num?)?.toInt() ?? 1,
      cursorCol: (json['cursor_col'] as num?)?.toInt() ?? 1,
      selectedTrackId: json['selected_track_id'] as String?,
      selectedClipId: json['selected_clip_id'] as String?,
      activeKnobDrag:
          rawKnob is Map<String, dynamic>
              ? ActiveKnobScrubState.fromJson(rawKnob)
              : null,
    );
  }

  final String peerId;
  final String displayName;
  final String colorHex;
  final String avatarHead;
  final int cursorLine;
  final int cursorCol;
  final String? selectedTrackId;
  final String? selectedClipId;
  final ActiveKnobScrubState? activeKnobDrag;

  String get resolvedAvatarHead {
    final trimmed = avatarHead.trim();
    if (trimmed.isNotEmpty) {
      return trimmed;
    }
    final trimmedName = displayName.trim();
    final clean =
        trimmedName.startsWith('@') ? trimmedName.substring(1) : trimmedName;
    if (clean.isNotEmpty) {
      return clean.substring(0, 1).toUpperCase();
    }
    return '?';
  }

  Color get resolvedColor => parseTrackColorHex(colorHex);

  TrackPeerPresenceBadgeData toTrackBadgeData() {
    return TrackPeerPresenceBadgeData(
      peerId: peerId,
      displayName: displayName,
      colorHex: colorHex,
      avatarHead: resolvedAvatarHead,
      selectedTrackId: selectedTrackId,
      selectedClipId: selectedClipId,
      cursorLine: cursorLine,
      cursorCol: cursorCol,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'peer_id': peerId,
    'display_name': displayName,
    'color_hex': colorHex,
    'avatar_head': avatarHead,
    'cursor_line': cursorLine,
    'cursor_col': cursorCol,
    if (selectedTrackId != null) 'selected_track_id': selectedTrackId,
    if (selectedClipId != null) 'selected_clip_id': selectedClipId,
    if (activeKnobDrag != null) 'active_knob_drag': activeKnobDrag!.toJson(),
  };
}

class _ControllerCollabSyncState {
  String? connectedSessionId;
  String? connectedWsPath;
  String? lastCopiedShareUrl;
  CollabTransportSyncMode transportSyncMode =
      CollabTransportSyncMode.followSessionTransport;
  final NtpClockOffsetEstimator ntpEstimator = NtpClockOffsetEstimator();
  CollabTransportKeyframe? lastRoomKeyframe;
  int? lastPresenceBroadcastMs;
  final Map<String, EphemeralPeerPresenceFrame> presenceFramesByPeer =
      <String, EphemeralPeerPresenceFrame>{};
  Map<String, EphemeralPeerPresenceFrame> get remotePeers =>
      presenceFramesByPeer;
  final Set<String> localAuditionSoloTracks = <String>{};
  final List<CollabChatMessage> chatMessages = <CollabChatMessage>[];
  bool isApplyingRemoteWsUpdate = false;
  bool isInsideSynchronizedTransport = false;
  String? lastSentWsSource;
  String? pendingShareSeedSessionId;
  String? pendingShareSeedSource;
  Map<String, String> pendingShareSeedFiles = const <String, String>{};
  final List<Map<String, Object?>> dispatchedSessionCreatePayloads =
      <Map<String, Object?>>[];
  http.Client Function()? sessionHttpClientFactory;
  int chatSeq = 0;
}

typedef CollabSessionRuntimeState = _ControllerCollabSyncState;

final Expando<_ControllerCollabSyncState> _collabSyncStateExpando =
    Expando<_ControllerCollabSyncState>('TonaStudioCollabSyncState');

_ControllerCollabSyncState _syncStateFor(TonaStudioController controller) {
  return _collabSyncStateExpando[controller] ??= _ControllerCollabSyncState();
}

String _normalizeSessionId(String raw, {String? fallback}) {
  var clean = raw.trim();
  final hashIdx = clean.indexOf('#');
  if (hashIdx >= 0) {
    clean = clean.substring(hashIdx + 1);
  }
  if (clean.startsWith('s=')) {
    clean = clean.substring(2);
  }
  final ampIdx = clean.indexOf('&');
  if (ampIdx >= 0) {
    clean = clean.substring(0, ampIdx);
  }
  final buf = StringBuffer();
  for (int i = 0; i < clean.length; i++) {
    final c = clean.codeUnitAt(i);
    if ((c >= 0x30 && c <= 0x39) ||
        (c >= 0x41 && c <= 0x5A) ||
        (c >= 0x61 && c <= 0x7A) ||
        c == 0x5F ||
        c == 0x2D) {
      buf.writeCharCode(c);
    }
  }
  final filtered = buf.toString();
  if (filtered.isNotEmpty && filtered != 'local') {
    return filtered;
  }
  if (fallback != null && fallback.isNotEmpty && fallback != 'local') {
    return fallback;
  }
  return CollabViewModel.generateFreshSessionSlug();
}

/// Web-aware [TonaDeepLink] subclass emitting clickable `http(s)://<host>[:port]/#s=<hash>&...`
/// share URLs on Web or HTTP(S) `Uri.base` origins (`M25.4`).
@immutable
class TonaWebOrNativeDeepLink extends TonaDeepLink {
  const TonaWebOrNativeDeepLink({
    required super.sessionHash,
    super.revisionChangeId,
    super.trackId,
    super.bar,
    super.beat,
    super.timeSeconds,
    super.pinId,
    super.mode,
    this.webOriginBaseUrl,
  });

  final String? webOriginBaseUrl;

  static String? resolveHttpOriginBaseUrl([Uri? candidate]) {
    final base = candidate ?? Uri.base;
    if ((base.scheme == 'http' || base.scheme == 'https') &&
        base.host.isNotEmpty) {
      final portPart =
          (base.hasPort && base.port != 80 && base.port != 443)
              ? ':${base.port}'
              : '';
      return '${base.scheme}://${base.host}$portPart';
    }
    if (kIsWeb) {
      return AppConstants.defaultServerBaseUrl;
    }
    return null;
  }

  @override
  String toUriString() {
    final origin = webOriginBaseUrl;
    if (origin == null || origin.isEmpty) {
      return super.toUriString();
    }
    final cleanHash = _normalizeSessionId(sessionHash);
    final fragParts = <String>['s=$cleanHash'];
    if (revisionChangeId != null && revisionChangeId!.isNotEmpty) {
      fragParts.add('rev=${Uri.encodeQueryComponent(revisionChangeId!)}');
    }
    if (trackId != null && trackId!.isNotEmpty) {
      fragParts.add('track=${Uri.encodeQueryComponent(trackId!)}');
    }
    if (bar != null) {
      fragParts.add('bar=${bar!.toStringAsFixed(1)}');
    } else if (beat != null) {
      fragParts.add('beat=${beat!.toStringAsFixed(1)}');
    }
    if (timeSeconds != null) {
      final roundedSec = (timeSeconds! * 100.0).round() / 100.0;
      final mins = (roundedSec / 60.0).floor();
      final remSec = math.max(0.0, roundedSec - mins * 60.0);
      final secStr =
          (remSec - remSec.roundToDouble()).abs() <= 1e-3
              ? '${remSec.round()}'
              : remSec.toStringAsFixed(2);
      fragParts.add(mins > 0 ? 't=${mins}m${secStr}s' : 't=${secStr}s');
    }
    if (pinId != null && pinId!.isNotEmpty) {
      fragParts.add('pin=${Uri.encodeQueryComponent(pinId!)}');
    }
    fragParts.add('mode=${mode.wireValue}');
    final trimmedOrigin =
        origin.endsWith('/') ? origin.substring(0, origin.length - 1) : origin;
    return '$trimmedOrigin/#${fragParts.join('&')}';
  }
}

/// Client-side unacknowledged local edit waiting for server ack (`M39.10`).
@immutable
class PendingLocalCollabEdit {
  const PendingLocalCollabEdit({
    required this.opId,
    required this.relativePath,
    required this.baseRevision,
    required this.startByte,
    required this.endByte,
    required this.replacementText,
  });

  final String opId, relativePath, replacementText;
  final int baseRevision, startByte, endByte;

  PendingLocalCollabEdit copyWith({
    int? baseRevision,
    int? startByte,
    int? endByte,
  }) => PendingLocalCollabEdit(
    opId: opId,
    relativePath: relativePath,
    baseRevision: baseRevision ?? this.baseRevision,
    startByte: startByte ?? this.startByte,
    endByte: endByte ?? this.endByte,
    replacementText: replacementText,
  );
}

/// Outcome of rebasing queued unacked local edits against an incoming remote edit (`M39.10`).
@immutable
class ClientEditRebaseResult {
  const ClientEditRebaseResult({
    required this.rebasedCursorByte,
    required this.composedSource,
    required this.remainingEdits,
    required this.ackedOpIds,
  });

  final int rebasedCursorByte;
  final String composedSource;
  final List<PendingLocalCollabEdit> remainingEdits;
  final List<String> ackedOpIds;
}

/// Maximum async Rust SSOT `rebase_client_pending_edits` passes before falling
/// back to synchronous Span-OT when new local edits arrive mid-await.
const int kMaxAsyncCollabRebaseConvergencePasses = 4;

const int _kUtf8ContinuationMask = 0xC0;
const int _kUtf8ContinuationTag = 0x80;

class _CollabClientOtState {
  final List<PendingLocalCollabEdit> unackedLocalEdits =
      <PendingLocalCollabEdit>[];
  final Map<String, String> inFlightOpIdByFile = <String, String>{};
  int nextLocalOpSeq = 0;
  int clearEpoch = 0;
  int lastReplayedWsEpoch = -1;
  Future<void> webReconcileQueue = Future<void>.value();
  int inFlightWebReconciles = 0;
}

final Expando<_CollabClientOtState> _collabClientOtExpando =
    Expando<_CollabClientOtState>('TonaCollabClientOtState');

_CollabClientOtState _collabOtStateFor(TonaStudioController controller) =>
    _collabClientOtExpando[controller] ??= _CollabClientOtState();

Map<String, dynamic> _buildCollabRebaseClientEditsRequest({
  required String localPeerId,
  required String remoteSource,
  required String relativePath,
  required int remoteRevision,
  required String remoteAuthorPeerId,
  String? remoteOpId,
  required int remoteStartByte,
  required int remoteEndByte,
  required int remoteReplacementByteLen,
  required int localCursorByte,
  required List<PendingLocalCollabEdit> pendingEdits,
}) => <String, dynamic>{
  'cmd': 'dispatch_studio_event',
  'event': <String, dynamic>{
    'event_kind': 'rebase_client_pending_edits',
    'remote_source': remoteSource,
    'relative_path': relativePath,
    'remote_revision': remoteRevision,
    'remote_author_peer_id': remoteAuthorPeerId,
    if (remoteOpId != null && remoteOpId.trim().isNotEmpty)
      'remote_op_id': remoteOpId.trim(),
    'local_peer_id': localPeerId,
    'remote_start_byte': remoteStartByte,
    'remote_end_byte': remoteEndByte,
    'remote_replacement_len': remoteReplacementByteLen,
    'local_cursor_byte': localCursorByte,
    'pending_edits': pendingEdits
        .map(
          (PendingLocalCollabEdit e) => <String, dynamic>{
            'op_id': e.opId,
            'relative_path': e.relativePath,
            'base_revision': e.baseRevision,
            'start_byte': e.startByte,
            'end_byte': e.endByte,
            'replacement_text': e.replacementText,
          },
        )
        .toList(growable: false),
  },
};

int _snapUtf8ByteBoundary(List<int> utf8Bytes, int byteOffset) {
  var idx = byteOffset.clamp(0, utf8Bytes.length);
  while (idx > 0 &&
      idx < utf8Bytes.length &&
      (utf8Bytes[idx] & _kUtf8ContinuationMask) == _kUtf8ContinuationTag) {
    idx -= 1;
  }
  return idx;
}

bool _pendingCollabQueueMatchesSnapshot(
  List<PendingLocalCollabEdit> current,
  List<PendingLocalCollabEdit> snapshot,
) {
  if (current.length != snapshot.length) return false;
  for (int i = 0; i < current.length; i++) {
    final cur = current[i];
    final snap = snapshot[i];
    if (cur.opId != snap.opId ||
        cur.relativePath != snap.relativePath ||
        cur.baseRevision != snap.baseRevision ||
        cur.startByte != snap.startByte ||
        cur.endByte != snap.endByte ||
        cur.replacementText != snap.replacementText) {
      return false;
    }
  }
  return true;
}

ClientEditRebaseResult? _parseCollabRustRebaseOutcome(
  Map<String, Object?> resp,
) {
  if (resp['status'] != 'rebased_client_edits') return null;
  final rawOutcome = resp['outcome'];
  if (rawOutcome is! Map<Object?, Object?>) return null;
  final rawPending = rawOutcome['rebased_pending_edits'];
  final nextQueue = <PendingLocalCollabEdit>[];
  if (rawPending is List<Object?>) {
    for (final item in rawPending) {
      if (item is! Map<Object?, Object?>) continue;
      nextQueue.add(
        PendingLocalCollabEdit(
          opId: item['op_id']?.toString() ?? '',
          relativePath:
              item['relative_path']?.toString() ??
              TonaStudioController.mainWorkspaceFile,
          baseRevision: (item['base_revision'] as num?)?.toInt() ?? 1,
          startByte: (item['start_byte'] as num?)?.toInt() ?? 0,
          endByte: (item['end_byte'] as num?)?.toInt() ?? 0,
          replacementText: item['replacement_text']?.toString() ?? '',
        ),
      );
    }
  }
  final rawAcked = rawOutcome['acked_op_ids'];
  final acked =
      rawAcked is List<Object?>
          ? rawAcked.map((Object? e) => e.toString()).toList(growable: false)
          : const <String>[];
  final composed = rawOutcome['composed_source']?.toString() ?? '';
  return ClientEditRebaseResult(
    rebasedCursorByte:
        (rawOutcome['rebased_cursor_byte'] as num?)?.toInt() ?? 0,
    composedSource: composed,
    remainingEdits: List<PendingLocalCollabEdit>.unmodifiable(nextQueue),
    ackedOpIds: List<String>.unmodifiable(acked),
  );
}

ClientEditRebaseResult? _applyCollabRustRebaseOutcome(
  TonaStudioController controller,
  Map<String, Object?> resp, {
  int? expectedClearEpoch,
  List<PendingLocalCollabEdit>? sentSnapshot,
}) {
  final parsed = _parseCollabRustRebaseOutcome(resp);
  if (parsed == null) return null;
  final otState = _collabOtStateFor(controller);
  if (expectedClearEpoch != null && otState.clearEpoch != expectedClearEpoch) {
    return null;
  }
  if (sentSnapshot != null &&
      !_pendingCollabQueueMatchesSnapshot(
        otState.unackedLocalEdits,
        sentSnapshot,
      )) {
    return null;
  }
  otState.unackedLocalEdits
    ..clear()
    ..addAll(parsed.remainingEdits);
  return parsed;
}

/// Exact Span-OT transformation of a local UTF-8 byte span against a concurrent remote edit (`M39.10`).
({int startByte, int endByte}) rebaseSpanAgainstRemoteEdit({
  required int localStartByte,
  required int localEndByte,
  required int remoteStartByte,
  required int remoteEndByte,
  required int remoteReplacementByteLen,
}) {
  final lStart = math.min(localStartByte, localEndByte);
  final lEnd = math.max(localStartByte, localEndByte);
  final rStart = math.min(remoteStartByte, remoteEndByte);
  final rEnd = math.max(remoteStartByte, remoteEndByte);
  final delta = remoteReplacementByteLen - (rEnd - rStart);
  int shift(int pos) => math.max(0, pos + delta);
  if (lStart == lEnd && rStart == rEnd && lStart == rStart) {
    final shifted = lStart + remoteReplacementByteLen;
    return (startByte: shifted, endByte: shifted);
  }
  if (rStart >= lEnd) return (startByte: lStart, endByte: lEnd);
  if (rEnd <= lStart) return (startByte: shift(lStart), endByte: shift(lEnd));
  if (rStart <= lStart && rEnd >= lEnd) {
    final collapsed = rStart + remoteReplacementByteLen;
    return (startByte: collapsed, endByte: collapsed);
  }
  if (rStart < lStart && rEnd > lStart && rEnd < lEnd) {
    final ns = rStart + remoteReplacementByteLen;
    return (startByte: ns, endByte: math.max(ns, shift(lEnd)));
  }
  if (rStart >= lStart && rStart < lEnd && rEnd >= lEnd) {
    return (startByte: lStart, endByte: rStart);
  }
  return (startByte: lStart, endByte: math.max(lStart, shift(lEnd)));
}

/// Transforms a client cursor UTF-8 byte offset against an incoming remote edit (`M39.10`).
int rebaseCursorAgainstRemoteEdit({
  required int cursorByte,
  required int remoteStartByte,
  required int remoteEndByte,
  required int remoteReplacementByteLen,
}) {
  final rStart = math.min(remoteStartByte, remoteEndByte);
  final rEnd = math.max(remoteStartByte, remoteEndByte);
  if (cursorByte <= rStart) {
    return (cursorByte == rStart && rStart == rEnd)
        ? cursorByte + remoteReplacementByteLen
        : cursorByte;
  }
  if (cursorByte >= rEnd) {
    return math.max(0, cursorByte + remoteReplacementByteLen - (rEnd - rStart));
  }
  return rStart + remoteReplacementByteLen;
}

/// Read-only HTTP `GET /api/sessions/<hash>` hydration helper on [TonaStudioController].
extension TonaStudioRemoteSessionFetchExt on TonaStudioController {
  /// Fetches an existing collaborative session snapshot via HTTP `GET /api/sessions/<hash>`.
  /// Returns `null` when offline, not found (`404`), or malformed.
  Future<CollabSessionView?> fetchRemoteSessionOverHttp(
    String sessionHash,
  ) async {
    final cleanHash = sessionHash.trim();
    if (cleanHash.isEmpty || cleanHash == 'local') return null;
    final st = _syncStateFor(this);
    final customFactory = st.sessionHttpClientFactory;
    final canContactServer =
        customFactory != null ||
        kIsWeb ||
        bridge.hasExplicitWsBaseUrl ||
        !bridge.hasExplicitStorageDir;
    if (!canContactServer) return null;
    final baseUrl = bridge.serverBaseUrl.trim();
    if (baseUrl.isEmpty) return null;
    final client = customFactory != null ? customFactory() : http.Client();
    try {
      final uri = Uri.parse(
        '$baseUrl/api/sessions/${Uri.encodeComponent(cleanHash)}',
      );
      final token = collab.authToken.trim();
      final headers = <String, String>{
        'Accept': 'application/json',
        if (token.isNotEmpty)
          AppConstants.headerAuthorization:
              '${AppConstants.headerBearerPrefix}$token',
      };
      final resp = await client
          .get(uri, headers: headers)
          .timeout(const Duration(seconds: 5));
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        return null;
      }
      final decoded = jsonDecode(utf8.decode(resp.bodyBytes));
      if (decoded is! Map<String, dynamic>) return null;
      return CollabSessionView.fromJson(decoded);
    } on Object catch (err) {
      debugPrint(
        '[TonaStudioCollab] GET /api/sessions/$cleanHash warning: $err',
      );
      return null;
    } finally {
      client.close();
    }
  }
}
