import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../bridge/arrangement_models.dart';
import '../constants/app_constants.dart';
import '../models/studio_bridge_events.dart';
import '../models/studio_collab_models.dart';
import '../models/studio_models.dart';
import '../models/studio_preferences_models.dart';
import '../store/studio_store.dart';
import '../../features/studio/web_embed_player_card.dart';
import 'view_model_types.dart';
import 'ws_channel_state_stub.dart'
    if (dart.library.js_interop) 'ws_channel_state_web.dart';

part 'collab_view_model_events_part.dart';

/// Centralized placeholder session titles that must never overwrite a custom project title (`M40.8c`).
const Set<String> kPlaceholderSessionTitles = <String>{
  '',
  'Untitled Tona Session',
  'Untitled Vibe Session',
  'Untitled Session',
  'Live Tona Session',
  'Live Studio Session',
  'Untitled Project',
};

/// Signed capability token attached to outbound WS collab edits (`M39.10`).
@immutable
class CapabilityTokenPayload {
  const CapabilityTokenPayload({
    required this.sessionHash,
    required this.role,
    required this.expiresUnixS,
    required this.signatureHex,
  });

  factory CapabilityTokenPayload.fromJson(Map<String, dynamic> json) =>
      CapabilityTokenPayload(
        sessionHash: (json['session_hash'] as String?) ?? '',
        role: (json['role'] as String?) ?? 'read_only_viewer',
        expiresUnixS: (json['expires_unix_s'] as num?)?.toInt() ?? 0,
        signatureHex: (json['signature_hex'] as String?) ?? '',
      );

  final String sessionHash, role, signatureHex;
  final int expiresUnixS;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'session_hash': sessionHash,
    'role': role,
    'expires_unix_s': expiresUnixS,
    'signature_hex': signatureHex,
  };
}

/// Focused ViewModel for Real-Time Collaboration, Peer Presence, and Jujutsu VCS (`Track MC.6`).
class CollabViewModel extends ChangeNotifier {
  CollabViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    this.localPeerId = 'peer_studio_live',
    this.localDisplayName = 'Live Producer',
    this.localColorHex = '#38BDF8',
    String? initialSessionHash,
    String? initialAuthToken,
    Uri? startupUri,
  }) : _startupUri = startupUri,
       _authToken =
           initialAuthToken?.trim() ??
           AppConstants.resolveInitialServerAuthToken(baseUri: startupUri),
       _sessionHash = resolveInitialSessionHash(
         explicitHash: initialSessionHash,
         uri: startupUri ?? Uri.base,
       );

  static final math.Random _sessionSlugRng = math.Random();
  static int _sessionSlugCounter = 0;

  /// Deterministically derives an 8-char Jujutsu-style (`k`..`z`) change ID from [seed].
  static String deriveInitialChangeId(String seed) {
    final trimmed = seed.trim();
    if (trimmed.isEmpty) return '';
    int hash = 0x811c9dc5;
    for (int i = 0; i < trimmed.length; i++) {
      hash ^= trimmed.codeUnitAt(i);
      hash = (hash * 0x01000193) & 0xFFFFFFFF;
    }
    const jjAlphabet = 'zyxwvutsrqponmlk';
    final buf = StringBuffer();
    var v = hash;
    for (int i = 0; i < 8; i++) {
      buf.write(jjAlphabet[v & 0x0F]);
      v >>>= 4;
    }
    return buf.toString();
  }

  static String _sanitizeSessionSlug(String raw) {
    var clean = raw.trim();
    final hashIdx = clean.indexOf('#');
    if (hashIdx >= 0) clean = clean.substring(hashIdx + 1);
    if (clean.startsWith('s=')) clean = clean.substring(2);
    final ampIdx = clean.indexOf('&');
    if (ampIdx >= 0) clean = clean.substring(0, ampIdx);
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
    return buf.toString();
  }

  /// Extracts `#s=<hash>` or `?s=<hash>` from [uri], or null if none is present.
  static String? extractSessionHashFromUri(Uri uri) {
    final frag = uri.fragment.trim();
    if (frag.isNotEmpty) {
      for (final part in frag.split('&')) {
        if (part.startsWith('s=')) {
          final slug = _sanitizeSessionSlug(part.substring(2));
          if (slug.isNotEmpty && slug != 'local') return slug;
        } else if (part.startsWith('session=')) {
          final slug = _sanitizeSessionSlug(part.substring(8));
          if (slug.isNotEmpty && slug != 'local') return slug;
        }
      }
    }
    final qpSession =
        uri.queryParameters['s'] ?? uri.queryParameters['session'];
    if (qpSession != null) {
      final slug = _sanitizeSessionSlug(qpSession);
      if (slug.isNotEmpty && slug != 'local') return slug;
    }
    if (uri.scheme == 'tona' &&
        uri.host == 's' &&
        uri.pathSegments.isNotEmpty) {
      final slug = _sanitizeSessionSlug(uri.pathSegments.first);
      if (slug.isNotEmpty && slug != 'local') return slug;
    }
    return null;
  }

  /// Generates a fresh 12-char lowercase hex session slug so unrelated sessions never share a room.
  static String generateFreshSessionSlug() {
    final tsPart = ((DateTime.now().microsecondsSinceEpoch ^
                (++_sessionSlugCounter)) &
            0xFFFFFF)
        .toRadixString(16)
        .padLeft(6, '0');
    final rndPart = _sessionSlugRng
        .nextInt(0x1000000)
        .toRadixString(16)
        .padLeft(6, '0');
    return '$tsPart$rndPart';
  }

  /// Resolves the initial session hash from [explicitHash], [uri], or a fresh unique session slug.
  static String resolveInitialSessionHash({String? explicitHash, Uri? uri}) {
    if (explicitHash != null) {
      final clean = _sanitizeSessionSlug(explicitHash);
      if (clean.isNotEmpty && clean != 'local') return clean;
    }
    if (uri != null) {
      final fromUri = extractSessionHashFromUri(uri);
      if (fromUri != null) return fromUri;
    }
    return generateFreshSessionSlug();
  }

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;
  final Uri? _startupUri;

  final String localPeerId;
  final String localDisplayName;
  final String localColorHex;
  void Function(StudioBridgeEvent event)? onCollabBridgeEvent;
  void Function(String message)? onPermissionRejected;
  void Function(Map<String, dynamic> frame)? onAgentStreamEvent;

  String _sessionHash;
  String _sessionTitle = 'Live Studio Session';
  List<PeerPresence> _peers = const <PeerPresence>[];
  List<SessionRevisionEntry> _revisionHistory = const <SessionRevisionEntry>[];
  RemotePeerEditHighlight? _lastRemoteEdit;
  final Map<String, RemoteSliderSlidieState> _remoteActiveSlidies =
      <String, RemoteSliderSlidieState>{};

  SessionRole _activeSessionRole = SessionRole.owner;
  bool _isProjectOwner = true;
  CapabilityTokenPayload? _capabilityToken;
  String? _lastPermissionRejection;
  final List<Map<String, dynamic>> _sentWsMessages = <Map<String, dynamic>>[];

  CapabilityTokenPayload? get capabilityToken => _capabilityToken;
  String? get lastPermissionRejection => _lastPermissionRejection;
  List<Map<String, dynamic>> get sentWsMessages =>
      List<Map<String, dynamic>>.unmodifiable(_sentWsMessages);

  void setCapabilityToken(CapabilityTokenPayload? token) {
    _capabilityToken = token;
    notifyListeners();
  }

  void recordPermissionRejection(String reason) {
    final trimmed = reason.trim();
    if (trimmed.isEmpty) return;
    _lastPermissionRejection = trimmed;
    onPermissionRejected?.call(trimmed);
    notifyListeners();
  }

  void clearPermissionRejection() {
    if (_lastPermissionRejection == null) return;
    _lastPermissionRejection = null;
    notifyListeners();
  }

  void clearSentWsMessages() => _sentWsMessages.clear();

  static String _wireRoleName(SessionRole role) => switch (role) {
    SessionRole.readOnlyViewer => 'read_only_viewer',
    SessionRole.commentOnly => 'comment_only',
    SessionRole.producer => 'producer',
    SessionRole.owner => 'owner',
  };

  final List<TimelineCommentPinData> _timelineCommentPins =
      <TimelineCommentPinData>[];
  final List<String> _commentPins = <String>[];
  final List<JjSnapshotEntry> _jjSnapshots = <JjSnapshotEntry>[];
  final List<StudioMergeConflict> _activeMusicalConflicts =
      <StudioMergeConflict>[];
  final Map<String, String> _snapshotSourceCodes = <String, String>{};
  final Map<String, String> _snapshotParentSourceCodes = <String, String>{};
  String _latestAppliedSourceCode = '';

  String _jjWorkingCopyChangeId = '';
  int _forkCount = 0;
  int _jjOpCount = 1;
  ForkOriginMetadata? _forkOriginMetadata;

  WebSocketChannel? _wsChannel;
  Uri? _lastResolvedWsUri;
  int _wsConnectionEpoch = 0;
  String _authToken;
  bool _isDisposed = false;

  bool get isWsConnected => _wsChannel != null;
  int get wsConnectionEpoch => _wsConnectionEpoch;
  Uri? get lastResolvedWsUri => _lastResolvedWsUri;
  String get authToken => _authToken;

  void setAuthToken(String? rawToken) {
    _authToken = rawToken?.trim() ?? '';
  }

  String get sessionHash => _sessionHash;
  String get sessionTitle => _sessionTitle;
  String get shareUrlFragment => '#s=$_sessionHash';

  void setSessionHash(String rawHash) {
    final clean = _sanitizeSessionSlug(rawHash);
    if (clean.isEmpty || clean == 'local' || clean == _sessionHash) return;
    _sessionHash = clean;
    notifyListeners();
  }

  void setSessionTitle(String rawTitle) {
    final clean = rawTitle.trim();
    if (clean.isEmpty || clean == _sessionTitle) return;
    _sessionTitle = clean;
    notifyListeners();
  }

  List<PeerPresence> get peers => _peers;
  List<PeerPresence> get remotePeers =>
      _peers.where((p) => p.peerId != localPeerId).toList();
  List<SessionRevisionEntry> get revisionHistory => _revisionHistory;
  RemotePeerEditHighlight? get lastRemoteEdit => _lastRemoteEdit;
  Map<String, RemoteSliderSlidieState> get remoteActiveSlidies =>
      Map<String, RemoteSliderSlidieState>.unmodifiable(_remoteActiveSlidies);

  SessionRole get activeSessionRole => _activeSessionRole;
  bool get isProjectOwner => _isProjectOwner;
  List<TimelineCommentPinData> get timelineCommentPins =>
      List<TimelineCommentPinData>.unmodifiable(_timelineCommentPins);
  List<String> get commentPins => List<String>.unmodifiable(_commentPins);
  List<JjSnapshotEntry> get jjSnapshots =>
      List<JjSnapshotEntry>.unmodifiable(_jjSnapshots);
  List<StudioMergeConflict> get activeMusicalConflicts =>
      List<StudioMergeConflict>.unmodifiable(_activeMusicalConflicts);

  String get jjWorkingCopyChangeId => _jjWorkingCopyChangeId;
  int get forkCount => _forkCount;
  int get jjOpCount => _jjOpCount;
  ForkOriginMetadata? get forkOriginMetadata => _forkOriginMetadata;

  void setIsProjectOwner(bool value) {
    _isProjectOwner = value;
    if (value && _activeSessionRole == SessionRole.readOnlyViewer) {
      _activeSessionRole = SessionRole.owner;
    }
    notifyListeners();
  }

  void setActiveSessionRole(SessionRole role) {
    _activeSessionRole = role;
    notifyListeners();
  }

  void cycleActiveSessionRole() {
    if (_isProjectOwner && _activeSessionRole == SessionRole.readOnlyViewer) {
      setActiveSessionRole(SessionRole.owner);
      return;
    }
    const values = SessionRole.values;
    final nextIdx = (values.indexOf(_activeSessionRole) + 1) % values.length;
    setActiveSessionRole(values[nextIdx]);
  }

  void resetSessionRoleToProducer() => setActiveSessionRole(
    _isProjectOwner ? SessionRole.owner : SessionRole.producer,
  );
  void resetSessionRoleToOwner() => setActiveSessionRole(SessionRole.owner);

  void createOrJoinSession({String? sessionHash, String? title}) {
    if (sessionHash != null) _sessionHash = sessionHash;
    if (title != null) _sessionTitle = title;
    dispatchCommand(<String, dynamic>{
      'cmd': 'collab_create_or_join',
      'session_hash': _sessionHash,
      'title': _sessionTitle,
      'peer_id': localPeerId,
      'display_name': localDisplayName,
      'color_hex': localColorHex,
    });
    notifyListeners();
  }

  Uri buildSessionWebSocketUri(
    String hash, {
    String? customWsBaseUrl,
    String? authToken,
    Uri? baseUri,
  }) {
    final effectiveBase = AppConstants.resolveEffectiveServerWsUrl(
      customWsBaseUrl,
      baseUri: baseUri ?? _startupUri,
    );
    final parsedBase = Uri.parse(effectiveBase);
    final baseSegments = parsedBase.pathSegments.where(
      (String s) => s.isNotEmpty,
    );
    final mergedSegments = <String>[...baseSegments, 'ws', 'session', hash];
    final effectiveToken = (authToken ?? _authToken).trim();
    final queryParts = <String>[
      for (final MapEntry<String, String> entry
          in parsedBase.queryParameters.entries)
        if (entry.key != AppConstants.queryParamAuthToken)
          '${Uri.encodeComponent(entry.key)}=${Uri.encodeComponent(entry.value)}',
      if (effectiveToken.isNotEmpty)
        '${AppConstants.queryParamAuthToken}=${Uri.encodeComponent(effectiveToken)}',
      if (_activeSessionRole != SessionRole.owner)
        'role=${Uri.encodeComponent(_wireRoleName(_activeSessionRole))}',
    ];
    final cleanBase =
        parsedBase.hasQuery || parsedBase.hasFragment
            ? Uri(
              scheme: parsedBase.scheme,
              userInfo:
                  parsedBase.userInfo.isEmpty ? null : parsedBase.userInfo,
              host: parsedBase.host,
              port: parsedBase.hasPort ? parsedBase.port : null,
            )
            : parsedBase;
    return cleanBase.replace(
      pathSegments: mergedSegments,
      query: queryParts.isEmpty ? null : queryParts.join('&'),
    );
  }

  void connectWebSocketSession(
    String hash, {
    String? customWsBaseUrl,
    String? authToken,
    bool resetBackoff = true,
  }) {
    _sessionHash = hash;
    _lastCustomWsBaseUrl = customWsBaseUrl;
    _manualWsDisconnect = false;
    _wsReconnectTimer?.cancel();
    _wsReconnectTimer = null;
    _cancelClockPingTimer();
    if (resetBackoff) {
      _wsReconnectAttempt = 0;
    }
    if (authToken != null) {
      _authToken = authToken.trim();
    }
    try {
      _wsConnectionEpoch += 1;
      final prevChannel = _wsChannel;
      _wsChannel = null;
      _closeWsChannelSafely(prevChannel);
      final wsUri = buildSessionWebSocketUri(
        hash,
        customWsBaseUrl: customWsBaseUrl,
      );
      _lastResolvedWsUri = wsUri;
      final channelFactory = _wsChannelFactory;
      final Zone wsZone = _effectiveWsTimerZone;
      wsZone.run(() {
        final channel =
            channelFactory != null
                ? channelFactory(wsUri)
                : connectPlatformWebSocketChannel(wsUri);
        _wsChannel = channel;
        bool handshakeCompleted = false;
        channel.ready.then(
          (_) {
            handshakeCompleted = true;
            if (!_isDisposed && identical(_wsChannel, channel)) {
              _startPeriodicClockPingTimer();
            }
          },
          onError: (Object err) {
            debugPrint('[CollabViewModel] WebSocket handshake failed: $err');
            if (!_isDisposed && identical(_wsChannel, channel)) {
              _wsChannel = null;
              _cancelClockPingTimer();
              _scheduleWsReconnectIfEligible();
              notifyListeners();
            }
          },
        );
        channel.sink.done.catchError((Object err) {
          debugPrint('[CollabViewModel] WS sink done error: $err');
        });
        channel.stream.listen(
          (Object? raw) {
            if (_isDisposed) return;
            handshakeCompleted = true;
            _wsReconnectAttempt = 0;
            if (raw is String) {
              try {
                final decoded = jsonDecode(raw);
                if (decoded is Map<String, dynamic>) {
                  handleRawWsMessage(decoded);
                }
              } catch (err) {
                debugPrint('[CollabViewModel] WS message decode error: $err');
              }
            }
          },
          onError: (Object err) {
            if (!handshakeCompleted) {
              debugPrint('[CollabViewModel] WebSocket handshake failed: $err');
            } else {
              debugPrint('[CollabViewModel] WS stream error: $err');
            }
            if (!_isDisposed && identical(_wsChannel, channel)) {
              _wsChannel = null;
              _cancelClockPingTimer();
              _scheduleWsReconnectIfEligible();
              notifyListeners();
            }
          },
          onDone: () {
            debugPrint('[CollabViewModel] WS stream closed for $_sessionHash');
            if (!_isDisposed && identical(_wsChannel, channel)) {
              _wsChannel = null;
              _cancelClockPingTimer();
              _scheduleWsReconnectIfEligible();
              notifyListeners();
            }
          },
        );
      });
      final joinTitle = _sessionTitle.trim();
      sendWsMessage(<String, Object?>{
        'type': 'join',
        'session_id': hash,
        'peer_id': localPeerId,
        'client_id': localPeerId,
        'display_name': localDisplayName,
        'color_hex': localColorHex,
        'role': _wireRoleName(_activeSessionRole),
        if (!kPlaceholderSessionTitles.contains(joinTitle)) 'title': joinTitle,
      });
      sendClockPing();
    } catch (e) {
      debugPrint('[CollabViewModel] WS connection error: $e');
      _cancelClockPingTimer();
      _scheduleWsReconnectIfEligible();
    }
    notifyListeners();
  }

  static const int maxWsReconnectAttempts = 8;
  static const Duration clockPingInterval = Duration(seconds: 30);
  Timer? _wsReconnectTimer;
  Timer? _wsClockPingTimer;
  int _wsReconnectAttempt = 0;
  bool _manualWsDisconnect = false;
  String? _lastCustomWsBaseUrl;
  WebSocketChannel Function(Uri)? _wsChannelFactory;

  /// Overrides WebSocket channel creation for deterministic disconnect/reconnect tests (`M40.8f`).
  @visibleForTesting
  set wsChannelFactoryForTesting(WebSocketChannel Function(Uri)? factory) {
    _wsChannelFactory = factory;
  }

  /// Active reconnect attempt counter (`0` when connected or idle).
  int get wsReconnectAttemptCount => _wsReconnectAttempt;

  Zone get _effectiveWsTimerZone =>
      _wsChannelFactory != null ? Zone.current : _wsSocketZone;

  static final Zone _wsSocketZone = Zone.root.fork(
    specification: ZoneSpecification(
      handleUncaughtError: (
        Zone self,
        ZoneDelegate parent,
        Zone zone,
        Object error,
        StackTrace stackTrace,
      ) {
        debugPrint('[CollabViewModel] Uncaught WS async error: $error');
      },
    ),
  );

  static void _closeWsChannelSafely(WebSocketChannel? channel) {
    if (channel == null) return;
    try {
      channel.sink.close().catchError((Object err) {
        debugPrint('[CollabViewModel] WS close error: $err');
      });
    } catch (err) {
      debugPrint('[CollabViewModel] WS close error: $err');
    }
  }

  void _cancelClockPingTimer() {
    _wsClockPingTimer?.cancel();
    _wsClockPingTimer = null;
  }

  void _startPeriodicClockPingTimer() {
    _cancelClockPingTimer();
    if (_isDisposed || _wsChannel == null) return;
    _wsClockPingTimer = _effectiveWsTimerZone.run(
      () => Timer.periodic(clockPingInterval, (_) {
        if (_isDisposed || _wsChannel == null) {
          _cancelClockPingTimer();
          return;
        }
        sendClockPing();
      }),
    );
  }

  /// Explicitly closes the active WebSocket session without auto-reconnecting (`M40.8f`).
  void disconnectWebSocketSession() {
    _manualWsDisconnect = true;
    _wsReconnectTimer?.cancel();
    _wsReconnectTimer = null;
    _cancelClockPingTimer();
    _wsReconnectAttempt = 0;
    final active = _wsChannel;
    _wsChannel = null;
    _closeWsChannelSafely(active);
    if (!_isDisposed) {
      notifyListeners();
    }
  }

  void _scheduleWsReconnectIfEligible() {
    _cancelClockPingTimer();
    if (_isDisposed ||
        _manualWsDisconnect ||
        _sessionHash.trim().isEmpty ||
        _sessionHash == 'local') {
      return;
    }
    if (_wsReconnectTimer != null) {
      return;
    }
    final shift = _wsReconnectAttempt.clamp(0, 7);
    final delayMs = math.min(30000, 250 * (1 << shift));
    _wsReconnectAttempt++;
    final targetHash = _sessionHash;
    final targetBase = _lastCustomWsBaseUrl;
    _wsReconnectTimer = _effectiveWsTimerZone.run(
      () => Timer(Duration(milliseconds: delayMs), () {
        _wsReconnectTimer = null;
        if (_isDisposed ||
            _manualWsDisconnect ||
            _wsChannel != null ||
            _sessionHash != targetHash) {
          return;
        }
        connectWebSocketSession(
          targetHash,
          customWsBaseUrl: targetBase,
          resetBackoff: false,
        );
      }),
    );
  }

  void sendClockPing({int? t0ClientMs}) {
    sendWsMessage(<String, dynamic>{
      'type': 'clock_ping',
      'peer_id': localPeerId,
      't0_client_ms': t0ClientMs ?? DateTime.now().millisecondsSinceEpoch,
    });
  }

  static const Set<String> _kCapabilityProtectedMsgTypes = <String>{
    'join',
    'surgical_edit',
    'submit_op',
    'multi_file_edit',
    'touch_start',
    'touch_move',
    'touch_end',
    'restore_revision',
    'create_snapshot',
    'create_comment_pin',
    'reply_comment_thread',
    'resolve_comment_thread',
    'send_chat_message',
    'live_seek',
    'jump_to_section',
    'morph_to_section',
    'punch_in_fx',
    'slider_slidie',
    'sample_cas_published',
    'broadcast_transport_keyframe',
  };

  void sendWsMessage(Map<String, dynamic> msg) {
    final msgType = (msg['type'] as String?) ?? '';
    final payload = Map<String, dynamic>.from(msg);
    if (msgType == 'join') {
      final joinTitle = _sessionTitle.trim();
      if (!kPlaceholderSessionTitles.contains(joinTitle)) {
        payload.putIfAbsent('title', () => joinTitle);
      }
    }
    if (_kCapabilityProtectedMsgTypes.contains(msgType)) {
      payload.putIfAbsent('role', () => _wireRoleName(_activeSessionRole));
      if (_capabilityToken != null &&
          !payload.containsKey('capability_token')) {
        payload['capability_token'] = _capabilityToken!.toJson();
      }
    }
    _sentWsMessages.add(Map<String, dynamic>.unmodifiable(payload));
    if (_sentWsMessages.length > 64) {
      _sentWsMessages.removeRange(0, _sentWsMessages.length - 64);
    }
    final channel = _wsChannel;
    if (channel == null) return;
    if (isWebSocketChannelClosed(channel)) {
      _wsChannel = null;
      _scheduleWsReconnectIfEligible();
      return;
    }
    try {
      final Zone wsZone =
          _wsChannelFactory != null ? Zone.current : _wsSocketZone;
      wsZone.run(() {
        channel.sink.add(jsonEncode(payload));
      });
    } catch (err) {
      debugPrint('[CollabViewModel] WS send error: $err');
    }
  }

  /// Processes a raw decoded WebSocket JSON frame, handling `permission_denied`,
  /// `reject`, and `agent_stream` envelopes before delegating to [handleCollabEvent] (`M39.10`).
  void handleRawWsMessage(Map<String, dynamic> decoded) {
    final type = ((decoded['type'] as String?) ?? '').trim().toLowerCase();
    if (type == 'permission_denied' || type == 'reject') {
      final rawReason =
          (decoded['reason'] as String?) ??
          (decoded['message'] as String?) ??
          'Read-only Viewer cannot edit this collaborative session.';
      recordPermissionRejection(rawReason);
      onCollabBridgeEvent?.call(BridgeErrorEvent(rawReason));
      return;
    }
    if (type == 'agent_stream') {
      onAgentStreamEvent?.call(decoded);
      return;
    }
    handleCollabEvent(StudioBridgeEvent.fromJson(decoded), fromWebSocket: true);
  }

  JjSnapshotEntry createJjSnapshot(
    String label, {
    String? currentSourceCode,
    int? timestampUnixMs,
  }) {
    final idx = _jjSnapshots.where((s) => s.isKeyframe).length + 1;
    final clean =
        String.fromCharCodes(
          label.codeUnits.where(
            (int cu) =>
                (cu >= 0x30 && cu <= 0x39) ||
                (cu >= 0x41 && cu <= 0x5A) ||
                (cu >= 0x61 && cu <= 0x7A),
          ),
        ).toLowerCase();
    final seed = clean.isEmpty ? 'snap' : clean;
    final cid = '${seed.substring(0, math.min(seed.length, 6))}_$idx';
    final entry = JjSnapshotEntry(
      changeId: cid,
      commitId: 'commit_$cid',
      author: localDisplayName,
      timestampUnixMs: timestampUnixMs ?? DateTime.now().millisecondsSinceEpoch,
      description: label,
      opCount: _jjOpCount++,
      diffSummary: label,
      isKeyframe: true,
    );
    final effectiveSource =
        currentSourceCode ??
        ((store.workspaceSlice?.codeText ?? '').isNotEmpty
            ? store.workspaceSlice!.codeText
            : null);
    String? parentCode;
    for (int i = _jjSnapshots.length - 1; i >= 0; i--) {
      final prev = _snapshotSourceCodes[_jjSnapshots[i].changeId];
      if (prev != null && prev.isNotEmpty && prev != effectiveSource) {
        parentCode = prev;
        break;
      }
    }
    if (parentCode == null &&
        _latestAppliedSourceCode.isNotEmpty &&
        _latestAppliedSourceCode != effectiveSource) {
      parentCode = _latestAppliedSourceCode;
    }
    _jjSnapshots.add(entry);
    _jjWorkingCopyChangeId = entry.changeId;
    if (effectiveSource != null) {
      _snapshotSourceCodes[entry.changeId] = effectiveSource;
      if (parentCode != null) {
        _snapshotParentSourceCodes[entry.changeId] = parentCode;
      }
      _latestAppliedSourceCode = effectiveSource;
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'jj_create_keyframe_snapshot',
      'label': label,
      'change_id': entry.changeId,
    });
    notifyListeners();
    return entry;
  }

  void createSnapshot(String label) => createJjSnapshot(label);

  void restoreRevision(int targetRevision) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'collab_restore_revision',
      'revision': targetRevision,
    });
    notifyListeners();
  }

  void clearCommentPins() {
    _timelineCommentPins.clear();
    _commentPins.clear();
    notifyListeners();
  }

  bool createCommentPin(
    String commentText, {
    String? pinId,
    String? trackId,
    double? startBeat,
    double? endBeat,
    double? beatPosition,
    String? suggestedTonaScript,
  }) {
    if (_activeSessionRole == SessionRole.readOnlyViewer) {
      if (_isProjectOwner) {
        _activeSessionRole = SessionRole.owner;
      } else {
        return false;
      }
    }
    final id = pinId ?? 'pin_${DateTime.now().millisecondsSinceEpoch}';
    final sBeat = startBeat ?? beatPosition ?? 0.0;
    final dur =
        endBeat != null ? (endBeat - sBeat).clamp(0.25, double.infinity) : 4.0;
    final pin = TimelineCommentPinData(
      pinId: id,
      trackId: trackId ?? 'main',
      startBeat: sBeat,
      durationBeats: dur,
      authorPeerId: localPeerId,
      authorDisplayName: localDisplayName,
      authorColorHex: localColorHex,
      commentText: commentText,
      suggestedTonaScript: suggestedTonaScript ?? '',
    );
    _timelineCommentPins.add(pin);
    _commentPins.add(id);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'add_comment_pin',
      'pin_id': id,
      'track_id': pin.trackId,
      'bar_position': (pin.startBeat / 4.0) + 1.0,
      'author_name': localDisplayName,
      'author_color_hex': localColorHex,
      'summary': commentText,
    });
    notifyListeners();
    return true;
  }

  void resolveCommentPin(String pinId) {
    final idx = _timelineCommentPins.indexWhere((p) => p.pinId == pinId);
    if (idx >= 0) {
      final p = _timelineCommentPins[idx];
      _timelineCommentPins[idx] = TimelineCommentPinData(
        pinId: p.pinId,
        trackId: p.trackId,
        startBeat: p.startBeat,
        durationBeats: p.durationBeats,
        authorPeerId: p.authorPeerId,
        authorDisplayName: p.authorDisplayName,
        authorColorHex: p.authorColorHex,
        commentText: p.commentText,
        suggestedTonaScript: p.suggestedTonaScript,
        isResolved: true,
      );
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_comment_pin_resolved',
        'pin_id': pinId,
        'resolved': true,
      });
      notifyListeners();
    }
  }

  void previewCommentPinRegion(String pinId) {}
  void applyCommentPinAgentAction(String pinId) {}
  void applyCommentSuggestion(String pinId) => resolveCommentPin(pinId);
  void toggleCommentPinPopover(String pinId) {}

  void undoLastStudioAction() {
    dispatchStudioEvent(const <String, dynamic>{'event_kind': 'jj_undo'});
    notifyListeners();
  }

  void restoreStudioJjOp(int opId) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'jj_restore_op',
      'op_id': opId,
    });
    notifyListeners();
  }

  void createJjKeyframeSnapshot(String label) => createSnapshot(label);

  bool checkoutJjRevision(String changeId) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'jj_checkout_revision',
      'change_id': changeId,
    });
    notifyListeners();
    return true;
  }

  String? peekJjSnapshotCode(String changeId) {
    final snapCode = _snapshotSourceCodes[changeId];
    if (snapCode != null &&
        snapCode == _latestAppliedSourceCode &&
        _snapshotParentSourceCodes.containsKey(changeId)) {
      return _snapshotParentSourceCodes[changeId];
    }
    return snapCode;
  }

  String? checkoutJjRevisionWithCode(String changeId) {
    checkoutJjRevision(changeId);
    return peekJjSnapshotCode(changeId);
  }

  void seedInitialSessionSource(String source) {
    if (source.isNotEmpty && _latestAppliedSourceCode.isEmpty) {
      _latestAppliedSourceCode = source;
      if (_jjWorkingCopyChangeId.isEmpty) {
        _jjWorkingCopyChangeId = deriveInitialChangeId(source);
        if (_jjWorkingCopyChangeId.isNotEmpty) {
          _snapshotSourceCodes[_jjWorkingCopyChangeId] = source;
        }
      }
    }
  }

  JjSnapshotEntry recordRemoteOrHistoryJjSnapshot({
    required int revision,
    required String sha256Hex,
    required String authorPeerId,
    required String description,
    required String source,
    String? previousSource,
    String jjChangeId = '',
    String jjCommitId = '',
    String jjUnifiedDiff = '',
    int? timestampUnixMs,
    bool isKeyframe = false,
  }) {
    final resolvedChangeId =
        jjChangeId.isNotEmpty
            ? jjChangeId
            : 'rev_${revision}_${sha256Hex.isNotEmpty ? sha256Hex.substring(0, math.min(6, sha256Hex.length)) : revision}';
    final resolvedCommitId =
        jjCommitId.isNotEmpty
            ? jjCommitId
            : (sha256Hex.isNotEmpty ? sha256Hex : 'commit_$resolvedChangeId');
    final peer = _peers.where((p) => p.peerId == authorPeerId).firstOrNull;
    final authorName =
        (peer != null && peer.displayName.isNotEmpty)
            ? peer.displayName
            : (authorPeerId.isNotEmpty ? authorPeerId : localDisplayName);
    final resolvedDesc =
        description.isNotEmpty ? description : 'Revision $revision';
    final resolvedDiff =
        jjUnifiedDiff.isNotEmpty ? jjUnifiedDiff : resolvedDesc;
    final entry = JjSnapshotEntry(
      changeId: resolvedChangeId,
      commitId: resolvedCommitId,
      author: authorName,
      timestampUnixMs: timestampUnixMs ?? DateTime.now().millisecondsSinceEpoch,
      description: resolvedDesc,
      opCount: math.max(_jjOpCount++, revision),
      diffSummary: resolvedDiff,
      isKeyframe: isKeyframe,
    );
    final existingIdx = _jjSnapshots.indexWhere(
      (s) => s.changeId == resolvedChangeId || s.commitId == resolvedCommitId,
    );
    if (existingIdx >= 0) {
      _jjSnapshots[existingIdx] = entry;
    } else {
      _jjSnapshots.add(entry);
    }
    if (isKeyframe) {
      _jjWorkingCopyChangeId = resolvedChangeId;
    }
    if (source.isNotEmpty) {
      final prev =
          (previousSource != null && previousSource.isNotEmpty)
              ? previousSource
              : (_latestAppliedSourceCode.isNotEmpty
                  ? _latestAppliedSourceCode
                  : null);
      if (prev != null && prev != source) {
        _snapshotParentSourceCodes[resolvedChangeId] = prev;
        _snapshotParentSourceCodes[resolvedCommitId] = prev;
      }
      _snapshotSourceCodes[resolvedChangeId] = source;
      _snapshotSourceCodes[resolvedCommitId] = source;
      _latestAppliedSourceCode = source;
    }
    return entry;
  }

  void _notifyCollabChanged() => notifyListeners();

  @override
  void dispose() {
    _isDisposed = true;
    _manualWsDisconnect = true;
    _wsReconnectTimer?.cancel();
    _wsReconnectTimer = null;
    _cancelClockPingTimer();
    final activeChannel = _wsChannel;
    _wsChannel = null;
    _closeWsChannelSafely(activeChannel);
    super.dispose();
  }
}
