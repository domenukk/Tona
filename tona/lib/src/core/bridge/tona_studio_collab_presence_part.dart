part of 'tona_studio_deeplink_jj_part.dart';

/// Real Multi-User Collaboration (`M8.1`) and 30 Hz Ephemeral Presence (`M8.3`)
/// extension on [TonaStudioController].
extension TonaStudioDeepLinkAndCollabSyncExt on TonaStudioController {
  /// Minimum interval in milliseconds between 30 Hz presence broadcasts (`33 ms`).
  static const int presenceBroadcastIntervalMs = 33;

  /// Normalized active session identifier (without `#s=`).
  String get activeSessionId => _normalizeSessionId(shareUrlFragment);

  /// Connected WebSocket path (`/ws/session/<id>`) if a session WebSocket is active.
  String? get connectedWsSessionPath => _syncStateFor(this).connectedWsPath;

  /// Whether `/ws/session/<id>` has been connected for the current session.
  bool get isWsSessionConnected => _syncStateFor(this).connectedWsPath != null;

  /// Last `http://<host>:<port>/#s=<session_id>` share link generated or copied via `Share`.
  String? get lastCopiedShareUrl => _syncStateFor(this).lastCopiedShareUrl;

  /// Pluggable HTTP client factory for `POST /api/sessions` workspace seeding (`M41.13`).
  void setSessionCreateHttpClientFactory(http.Client Function()? factory) {
    _syncStateFor(this).sessionHttpClientFactory = factory;
  }

  /// Recorded `POST /api/sessions` payloads dispatched by `Share Session` (`M41.13`).
  List<Map<String, Object?>> get dispatchedSessionCreatePayloads =>
      List<Map<String, Object?>>.unmodifiable(
        _syncStateFor(this).dispatchedSessionCreatePayloads,
      );

  /// Active pending `Share Session` seed snapshot `(sessionId, source, files)` if awaiting initial WS state (`M41.13`).
  ({String sessionId, String source, Map<String, String> files})?
  get pendingShareSessionSeed {
    final st = _syncStateFor(this);
    final sid = st.pendingShareSeedSessionId;
    final src = st.pendingShareSeedSource;
    if (sid == null || src == null) return null;
    return (sessionId: sid, source: src, files: st.pendingShareSeedFiles);
  }

  /// Clears any pending `Share Session` workspace seed after synchronization (`M41.13`).
  void clearPendingShareSessionSeed([String? matchingSessionId]) {
    final st = _syncStateFor(this);
    if (matchingSessionId != null &&
        st.pendingShareSeedSessionId != matchingSessionId) {
      return;
    }
    st.pendingShareSeedSessionId = null;
    st.pendingShareSeedSource = null;
    st.pendingShareSeedFiles = const <String, String>{};
  }

  /// Seeds `/api/sessions` over HTTP with the active local `.tona` source and multi-file workspace (`M41.13`).
  Future<bool> seedSharedSessionOverHttp({
    required String sessionId,
    required String source,
    required Map<String, String> files,
    String? title,
  }) async {
    final st = _syncStateFor(this);
    final payload = <String, Object?>{
      'hash': sessionId,
      if (title != null && title.trim().isNotEmpty) 'title': title.trim(),
      'code': source,
      'source': source,
      if (files.isNotEmpty) 'files': files,
    };
    st.dispatchedSessionCreatePayloads.add(
      Map<String, Object?>.unmodifiable(payload),
    );
    final customFactory = st.sessionHttpClientFactory;
    final shouldDispatchNetwork =
        customFactory != null ||
        bridge.hasExplicitWsBaseUrl ||
        !bridge.hasExplicitStorageDir;
    if (!shouldDispatchNetwork) {
      return false;
    }
    final client = customFactory != null ? customFactory() : http.Client();
    try {
      final uri = Uri.parse('${bridge.serverBaseUrl}/api/sessions');
      final token = collab.authToken.trim();
      final roleWire = switch (collab.activeSessionRole) {
        SessionRole.readOnlyViewer => 'read_only_viewer',
        SessionRole.commentOnly => 'comment_only',
        SessionRole.producer => 'producer',
        SessionRole.owner => 'owner',
      };
      final capToken = collab.capabilityToken;
      final headers = <String, String>{
        'Content-Type': 'application/json',
        'X-Tona-Role': roleWire,
        if (capToken != null && capToken.signatureHex.isNotEmpty)
          'X-Tona-Capability': jsonEncode(capToken.toJson()),
        if (token.isNotEmpty)
          AppConstants.headerAuthorization:
              '${AppConstants.headerBearerPrefix}$token',
      };
      final resp = await client
          .post(uri, headers: headers, body: jsonEncode(payload))
          .timeout(const Duration(seconds: 5));
      return resp.statusCode >= 200 && resp.statusCode < 300;
    } on Object catch (err) {
      debugPrint('[TonaStudioCollab] POST /api/sessions seed warning: $err');
      return false;
    } finally {
      client.close();
    }
  }

  /// Total number of peers in the active collaborative session (`2` when two clients join `#s=<id>`).
  int get activeSessionPeerCount {
    final remoteIds = <String>{
      for (final p in peers)
        if (p.peerId.isNotEmpty && p.peerId != localPeerId) p.peerId,
      for (final p in _syncStateFor(this).presenceFramesByPeer.keys)
        if (p.isNotEmpty && p != localPeerId) p,
    };
    if (remoteIds.isNotEmpty) {
      return remoteIds.length + 1;
    }
    if (peers.isNotEmpty) {
      return peers.length;
    }
    return isWsSessionConnected ? 1 : 0;
  }

  /// Session chat messages received or sent during the active session (`M8.9`).
  List<CollabChatMessage> get sessionChatMessages =>
      List<CollabChatMessage>.unmodifiable(_syncStateFor(this).chatMessages);

  /// Whether a remote WebSocket update is currently being applied (`M8.9`).
  bool get isApplyingRemoteWsUpdate =>
      _syncStateFor(this).isApplyingRemoteWsUpdate;
  set isApplyingRemoteWsUpdate(bool value) =>
      _syncStateFor(this).isApplyingRemoteWsUpdate = value;

  /// Sends a live peer chat message, auto-parsing `@line:<n>` / `Ln <n>` and `#<track>` (`M8.9`).
  CollabChatMessage sendSessionChatMessage(
    String text, {
    int? referencedLine,
    String? referencedTrackId,
  }) {
    final state = _syncStateFor(this);
    final resolvedLine = referencedLine ?? _parseChatReferencedLine(text);
    final resolvedTrack = referencedTrackId ?? _parseChatReferencedTrack(text);
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    final msg = CollabChatMessage(
      id: 'chat_${localPeerId}_${nowMs}_${++state.chatSeq}',
      sessionHash: activeSessionId,
      authorPeerId: localPeerId,
      authorName: localDisplayName,
      authorColor: localColorHex,
      text: text,
      timestampMs: nowMs,
      referencedLine: resolvedLine,
      referencedTrackId: resolvedTrack,
    );
    state.chatMessages.add(msg);
    if (isWsSessionConnected) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'send_chat_message',
        'message': msg.toJson(),
      });
    }
    notifyStudioChanged();
    return msg;
  }

  static bool _isChatIdentChar(int c) =>
      (c >= 0x30 && c <= 0x39) ||
      (c >= 0x41 && c <= 0x5A) ||
      (c >= 0x61 && c <= 0x7A) ||
      c == 0x5F;

  static int? _parseChatReferencedLine(String text) {
    final lower = text.toLowerCase();
    for (int i = 0; i < lower.length; i++) {
      int numStart = -1;
      if (lower.startsWith('@line:', i)) {
        numStart = i + 6;
      } else if (i == 0 || !_isChatIdentChar(lower.codeUnitAt(i - 1))) {
        int prefixEnd = -1;
        if (lower.startsWith('line', i) &&
            (i + 4 >= lower.length ||
                !_isChatIdentChar(lower.codeUnitAt(i + 4)))) {
          prefixEnd = i + 4;
        } else if (lower.startsWith('ln', i) &&
            (i + 2 >= lower.length ||
                !_isChatIdentChar(lower.codeUnitAt(i + 2)))) {
          prefixEnd = i + 2;
        }
        if (prefixEnd >= 0) {
          int k = prefixEnd;
          while (k < lower.length &&
              (lower.codeUnitAt(k) == 0x20 || lower.codeUnitAt(k) == 0x09)) {
            k++;
          }
          if (k < lower.length && lower.codeUnitAt(k) == 0x3A) {
            k++;
          }
          while (k < lower.length &&
              (lower.codeUnitAt(k) == 0x20 || lower.codeUnitAt(k) == 0x09)) {
            k++;
          }
          numStart = k;
        }
      }
      if (numStart >= 0 && numStart < lower.length) {
        int end = numStart;
        while (end < lower.length &&
            lower.codeUnitAt(end) >= 0x30 &&
            lower.codeUnitAt(end) <= 0x39) {
          end++;
        }
        if (end > numStart) {
          return int.tryParse(text.substring(numStart, end));
        }
      }
    }
    return null;
  }

  static String? _parseChatReferencedTrack(String text) {
    for (int i = 0; i < text.length; i++) {
      if (text.codeUnitAt(i) == 0x23) {
        int end = i + 1;
        while (end < text.length && _isChatIdentChar(text.codeUnitAt(end))) {
          end++;
        }
        if (end > i + 1) {
          return text.substring(i + 1, end);
        }
      }
    }
    return null;
  }

  /// Per-file last sent WebSocket source snapshot map (`relative_path -> source`, `M13.7`).
  Map<String, String> get lastSentWsSourceByFile =>
      _lastSentWsSourceByFileExpando[this] ??= <String, String>{};

  /// Updates the tracked last-sent WS snapshot for `main.tona` without sending a frame.
  void syncLastSentMainSource(String source) {
    _syncStateFor(this).lastSentWsSource = source;
    lastSentWsSourceByFile['main.tona'] = source;
  }

  /// Computes minimal UTF-8 byte diff `(startByte, endByte, replacementText)` and sends tracked `surgical_edit` over WS (`M8.9`, `M13.7`, `M39.10`).
  void broadcastLocalSourceEditOverWsIfNeeded(
    String newCode, {
    int? baseRevision,
    String? relativePath,
  }) {
    final state = _syncStateFor(this);
    if (state.isApplyingRemoteWsUpdate) {
      return;
    }
    final targetFile =
        (relativePath != null && relativePath.trim().isNotEmpty)
            ? relativePath.trim()
            : activeTrackFile;
    final byFile = lastSentWsSourceByFile;
    final prevSource =
        byFile[targetFile] ??
        (targetFile == 'main.tona'
            ? (state.lastSentWsSource ?? newCode)
            : (trackFileSources[targetFile] ?? newCode));
    if (!isWsSessionConnected || prevSource == newCode) {
      byFile[targetFile] = newCode;
      if (targetFile == 'main.tona') {
        state.lastSentWsSource = newCode;
      }
      return;
    }
    if (targetFile != 'main.tona') {
      cacheWorkspaceTrackFileSource(targetFile, newCode);
    }
    submitLocalCollabEditWithOt(
      oldSource: prevSource,
      newSource: newCode,
      relativePath: targetFile,
      baseRevision: baseRevision ?? revision,
    );
  }

  /// Builds a full `http://<host>:<port>/#s=<session_id>` shareable session URL (`M8.1`, `M25.4`).
  String buildShareableSessionUrl({
    String? sessionId,
    String? host,
    int? port,
  }) {
    final resolvedId = _normalizeSessionId(
      sessionId ?? activeSessionId,
      fallback: collab.sessionHash,
    );
    Uri baseUri;
    try {
      baseUri = Uri.parse(bridge.serverBaseUrl);
    } catch (e) {
      debugPrint(
        '[buildShareableSessionUrl] Invalid serverBaseUrl fallback: $e',
      );
      baseUri = Uri.parse('http://127.0.0.1:${AppConstants.defaultServerPort}');
    }
    final resolvedScheme =
        (baseUri.scheme == 'https' || baseUri.scheme == 'http')
            ? baseUri.scheme
            : 'http';
    final resolvedHost =
        (host != null && host.trim().isNotEmpty)
            ? host.trim()
            : (baseUri.host.isNotEmpty ? baseUri.host : '127.0.0.1');
    final resolvedPort =
        port ??
        (baseUri.hasPort ? baseUri.port : AppConstants.defaultServerPort);
    final omitStandardPort =
        port == null &&
        ((resolvedScheme == 'http' && resolvedPort == 80) ||
            (resolvedScheme == 'https' && resolvedPort == 443));
    final portSuffix = omitStandardPort ? '' : ':$resolvedPort';
    return '$resolvedScheme://$resolvedHost$portSuffix/#s=$resolvedId';
  }

  /// Applies a startup [Uri] (defaulting to [Uri.base]), synchronizing `collab.sessionHash`
  /// and `bridge.activeSessionHash` when `#s=<hash>` or `?s=<hash>` is present (`M25.4`).
  Future<void> applyStartupDeepLinkUri([Uri? startupUri]) async {
    final targetUri = startupUri ?? Uri.base;
    final extractedHash = CollabViewModel.extractSessionHashFromUri(targetUri);
    if (extractedHash != null) {
      clearPendingShareSessionSeed();
      collab.setSessionHash(extractedHash);
      bridge.activeSessionHash = extractedHash;
    }
    final parsed = TonaDeepLink.tryParse(targetUri.toString());
    if (parsed != null && parsed.hasActionableTarget) {
      await applyDeepLink(parsed);
    }
  }

  /// Connects `/ws/session/<sessionId>` automatically and registers this client in the session room (`M8.1`).
  void connectSessionWebSocket(
    String sessionId, {
    String? customWsBaseUrl,
    String? preservedTitle,
  }) {
    final resolvedId = _normalizeSessionId(
      sessionId,
      fallback: collab.sessionHash,
    );
    final activeTitle = (preservedTitle ?? collab.sessionTitle).trim();
    final titleToKeep =
        (activeTitle.isNotEmpty && activeTitle != 'Live Studio Session')
            ? activeTitle
            : null;
    final state = _syncStateFor(this);
    final alreadyConnectedSameRoom =
        collab.isWsConnected &&
        state.connectedSessionId == resolvedId &&
        customWsBaseUrl == null;
    collab.setSessionHash(resolvedId);
    bridge.activeSessionHash = resolvedId;
    final preserveForShareSeed =
        state.pendingShareSeedSessionId == resolvedId &&
        (state.pendingShareSeedSource?.trim().isNotEmpty ?? false);
    webBridge?.setProjectId(
      resolvedId,
      preserveCurrentSource: preserveForShareSeed,
    );
    state.connectedSessionId = resolvedId;
    state.connectedWsPath = '/ws/session/$resolvedId';
    state.lastSentWsSource = sourceCode;
    lastSentWsSourceByFile['main.tona'] = sourceCode;
    for (final entry in trackFileSources.entries) {
      lastSentWsSourceByFile[entry.key] = entry.value;
    }

    if (preferences.collab.backendMode == StudioBackendMode.localOfflineOnly) {
      updatePreferences(
        preferences.copyWith(
          collab: preferences.collab.copyWith(
            backendMode: StudioBackendMode.customRemoteServer,
          ),
        ),
      );
    }

    createOrJoinSession(sessionHash: resolvedId, title: titleToKeep);
    if (titleToKeep != null && collab.sessionTitle.trim() != titleToKeep) {
      collab.setSessionTitle(titleToKeep);
    }
    if (!alreadyConnectedSameRoom &&
        (customWsBaseUrl != null ||
            bridge.hasExplicitWsBaseUrl ||
            !bridge.hasExplicitStorageDir)) {
      connectWebSocketSession(
        resolvedId,
        customWsBaseUrl: customWsBaseUrl ?? bridge.wsBaseUrl,
      );
    }
    notifyStudioChanged();
  }

  static final RegExp _inlineTrackStemPattern = RegExp(r'^[A-Za-z0-9_]+$');

  /// Returns `true` when [relPath] is a synthetic `<stem>`, `tracks/<stem>`, or
  /// `tracks/<stem>.tona`/`.vs` projection of an instrument already declared inline
  /// in [mainSource] without an explicit `use`.
  static bool isRedundantInlineTrackProjection(
    String mainSource,
    String relPath,
  ) {
    final norm = relPath.trim().replaceAll('\\', '/');
    var fileName = norm;
    while (fileName.startsWith('tracks/')) {
      fileName = fileName.substring('tracks/'.length);
    }
    if (fileName.isEmpty || fileName.contains('/')) return false;
    final String stem =
        fileName.endsWith('.tona')
            ? fileName.substring(0, fileName.length - '.tona'.length)
            : (fileName.endsWith('.vs')
                ? fileName.substring(0, fileName.length - '.vs'.length)
                : fileName);
    if (stem.isEmpty ||
        stem == 'main' ||
        !_inlineTrackStemPattern.hasMatch(stem)) {
      return false;
    }
    for (final candidate in <String>[
      'tracks/$stem.tona',
      'tracks/$stem.vs',
      '$stem.tona',
      '$stem.vs',
    ]) {
      if (mainSource.contains('use "$candidate"') ||
          mainSource.contains("use '$candidate'")) {
        return false;
      }
    }
    for (final rawLine in mainSource.split('\n')) {
      final trimmed = rawLine.trimLeft();
      if (!trimmed.startsWith(stem)) continue;
      final rest = trimmed.substring(stem.length).trimLeft();
      if (rest.startsWith('=') && !rest.startsWith('==')) {
        return true;
      }
    }
    return false;
  }

  static Map<String, String> _filterRedundantInlineTrackFiles(
    String mainSource,
    Map<String, String> rawFiles,
  ) {
    final filtered = <String, String>{};
    for (final entry in rawFiles.entries) {
      final norm = entry.key.trim().replaceAll('\\', '/');
      if (norm.isEmpty || norm == 'main.vs') continue;
      if (norm == 'main.tona') {
        filtered['main.tona'] = entry.value;
        continue;
      }
      if (isRedundantInlineTrackProjection(mainSource, norm)) continue;
      var rel = norm;
      while (rel.startsWith('tracks/')) {
        rel = rel.substring('tracks/'.length);
      }
      if (rel.isEmpty) continue;
      final hasExt = rel.endsWith('.tona') || rel.endsWith('.vs');
      final canonicalKey = hasExt ? 'tracks/$rel' : 'tracks/$rel.tona';
      filtered.putIfAbsent(canonicalKey, () => entry.value);
    }
    filtered['main.tona'] = mainSource;
    return Map<String, String>.unmodifiable(filtered);
  }

  /// Whether this controller is configured to contact `tona-server`'s `/api/sync/lan` endpoint.
  bool get canSyncLanBridgeOverHttp {
    final st = _syncStateFor(this);
    final canContactServer =
        st.sessionHttpClientFactory != null ||
        bridge.hasExplicitWsBaseUrl ||
        !bridge.hasExplicitStorageDir;
    return canContactServer && bridge.serverBaseUrl.trim().isNotEmpty;
  }

  /// Queries (`GET`) or updates (`POST`) `tona-server`'s UDP LAN sync bridge (`/api/sync/lan`).
  Future<void> syncLanBridgeStateOverHttp({
    bool? enabled,
    double? bpm,
    bool? isPlaying,
    double? beat,
  }) async {
    if (!canSyncLanBridgeOverHttp) {
      return;
    }
    final customFactory = _syncStateFor(this).sessionHttpClientFactory;
    final client = customFactory != null ? customFactory() : http.Client();
    try {
      final uri = Uri.parse('${bridge.serverBaseUrl}/api/sync/lan');
      final token = collab.authToken.trim();
      final headers = <String, String>{
        'Content-Type': 'application/json',
        if (token.isNotEmpty)
          AppConstants.headerAuthorization:
              '${AppConstants.headerBearerPrefix}$token',
      };
      final isPost =
          enabled != null || bpm != null || isPlaying != null || beat != null;
      final resp =
          isPost
              ? await client
                  .post(
                    uri,
                    headers: headers,
                    body: jsonEncode(<String, Object?>{
                      if (enabled != null) 'enabled': enabled,
                      if (bpm != null && bpm.isFinite) 'bpm': bpm,
                      if (isPlaying != null) 'is_playing': isPlaying,
                      if (beat != null && beat.isFinite) 'beat': beat,
                    }),
                  )
                  .timeout(const Duration(seconds: 4))
              : await client
                  .get(uri, headers: headers)
                  .timeout(const Duration(seconds: 4));
      if (resp.statusCode >= 200 && resp.statusCode < 300 && !isDisposed) {
        final decoded = jsonDecode(resp.body);
        if (decoded is Map<String, dynamic>) {
          final prevEnabled = transport.isLinkEnabled;
          final prevPeers = transport.linkPeerCount;
          final prevRtt = transport.linkAvgRttMs;
          transport.applyLinkStatusJson(decoded);
          if (transport.isLinkEnabled != prevEnabled ||
              transport.linkPeerCount != prevPeers ||
              transport.linkAvgRttMs != prevRtt) {
            notifyStudioChanged();
          }
        }
      }
    } on Object catch (err) {
      debugPrint('[TonaStudioCollab] /api/sync/lan warning: $err');
    } finally {
      client.close();
    }
  }

  /// Creates/joins the active session, connects `/ws/session/<session_id>`, copies the
  /// `http://<host>:<port>/#s=<session_id>` share URL to the clipboard, and returns it (`M8.1`).
  String createOrCopyShareSessionLink({
    String? sessionId,
    String? host,
    int? port,
  }) {
    final preservedTitle = collab.sessionTitle.trim();
    final capturedSource = sourceCode;
    final capturedFiles = _filterRedundantInlineTrackFiles(
      capturedSource,
      captureJjWorkspaceFiles(),
    );
    final resolvedId = _normalizeSessionId(
      sessionId ?? activeSessionId,
      fallback: collab.sessionHash,
    );
    final st = _syncStateFor(this);
    final url = buildShareableSessionUrl(
      sessionId: resolvedId,
      host: host,
      port: port,
    );
    String? explicitWsBase;
    if (host != null && host.trim().isNotEmpty) {
      final wsScheme = url.startsWith('https://') ? 'wss' : 'ws';
      final portPart = port != null ? ':$port' : '';
      explicitWsBase = '$wsScheme://${host.trim()}$portPart';
    }
    void finishConnect() {
      if (isDisposed) return;
      connectSessionWebSocket(
        resolvedId,
        customWsBaseUrl: explicitWsBase,
        preservedTitle: preservedTitle,
      );
      if (capturedSource.trim().isNotEmpty) {
        st.pendingShareSeedSessionId = resolvedId;
        st.pendingShareSeedSource = capturedSource;
        st.pendingShareSeedFiles = capturedFiles;
      }
      if (preservedTitle.isNotEmpty &&
          preservedTitle != 'Live Studio Session' &&
          collab.sessionTitle.trim() != preservedTitle) {
        collab.setSessionTitle(preservedTitle);
      }
      notifyStudioChanged();
    }

    final shouldDispatchNetwork =
        st.sessionHttpClientFactory != null ||
        bridge.hasExplicitWsBaseUrl ||
        !bridge.hasExplicitStorageDir;
    if (capturedSource.trim().isNotEmpty) {
      st.pendingShareSeedSessionId = resolvedId;
      st.pendingShareSeedSource = capturedSource;
      st.pendingShareSeedFiles = capturedFiles;
      final effectiveTitle =
          (preservedTitle.isNotEmpty && preservedTitle != 'Live Studio Session')
              ? preservedTitle
              : activePresetName.trim();
      final seedFuture = seedSharedSessionOverHttp(
        sessionId: resolvedId,
        source: capturedSource,
        files: capturedFiles,
        title: effectiveTitle.isNotEmpty ? effectiveTitle : null,
      );
      if (kIsWeb && shouldDispatchNetwork) {
        unawaited(seedFuture.whenComplete(finishConnect));
      } else {
        unawaited(seedFuture);
        finishConnect();
      }
    } else {
      finishConnect();
    }
    _syncStateFor(this).lastCopiedShareUrl = url;
    preserveBrowserUrlFragment('s=$resolvedId');
    Clipboard.setData(ClipboardData(text: url)).catchError((Object err) {
      debugPrint(
        '[TonaStudioCollab] Clipboard copy unavailable on HTTP origin: $err',
      );
    });
    notifyStudioChanged();
    return url;
  }

  /// Parses a `#s=<session_id>` fragment or full `http://<host>:<port>/#s=<session_id>` URL,
  /// automatically connects `/ws/session/<session_id>`, and joins the collaborative session (`M8.1`).
  Future<String> joinSessionFromUrlOrFragment(
    String urlOrFragment, {
    String? customWsBaseUrl,
  }) async {
    final deepLink = TonaDeepLink.tryParse(urlOrFragment);
    final resolvedId =
        (deepLink != null &&
                deepLink.sessionHash.isNotEmpty &&
                deepLink.sessionHash != 'local')
            ? _normalizeSessionId(
              deepLink.sessionHash,
              fallback: collab.sessionHash,
            )
            : _normalizeSessionId(urlOrFragment, fallback: collab.sessionHash);
    clearPendingShareSessionSeed();
    collab.setSessionHash(resolvedId);
    bridge.activeSessionHash = resolvedId;
    if (deepLink != null) {
      await applyDeepLink(deepLink);
    }
    final alreadyConnectedThisRoom =
        connectedWsSessionPath == '/ws/session/$resolvedId' &&
        collab.isWsConnected &&
        customWsBaseUrl == null;
    if (!alreadyConnectedThisRoom) {
      connectSessionWebSocket(resolvedId, customWsBaseUrl: customWsBaseUrl);
    }
    return resolvedId;
  }

  /// Latest ephemeral 30 Hz [EphemeralPeerPresenceFrame]s indexed by `peerId` (`M8.3`).
  Map<String, EphemeralPeerPresenceFrame> get peerPresenceFramesByPeer =>
      Map<String, EphemeralPeerPresenceFrame>.unmodifiable(
        _syncStateFor(this).presenceFramesByPeer,
      );

  /// Latest ephemeral 30 Hz [EphemeralPeerPresenceFrame]s for remote peers (`M8.3`).
  List<EphemeralPeerPresenceFrame> get remotePresenceFrames =>
      _syncStateFor(this).presenceFramesByPeer.values
          .where((f) => f.peerId != localPeerId)
          .toList(growable: false);

  /// Remote peer presence badges formatted for [TrackHeaderColumn] (`M8.3`).
  List<TrackPeerPresenceBadgeData> get trackPeerPresenceBadges =>
      remotePresenceFrames
          .map((f) => f.toTrackBadgeData())
          .toList(growable: false);

  /// Returns all remote peers currently viewing/editing `relativePath` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersInFile(String relativePath) {
    final target = relativePath.trim();
    return remotePresenceFrames
        .where((f) => f.file == target)
        .toList(growable: false);
  }

  /// Returns all remote peers whose cursor or selection covers 1-indexed `line` in `relativePath` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersOnCodeLine(
    String relativePath,
    int line,
  ) {
    return peersInFile(relativePath)
        .where((f) {
          if (f.cursorLine == line) return true;
          final sel = f.selectionRange;
          return sel != null && line >= sel.$1 && line <= sel.$2;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing lane `trackId` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingLane(String trackId) {
    final laneFile = 'tracks/$trackId.tona';
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          if (focus != null && focus.track == trackId) return true;
          if (f.selectedTrackId == trackId) return true;
          if (f.file == laneFile) return true;
          return false;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing `trackId` (`M8.3`, `M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingTrack(String trackId) =>
      peersFocusingLane(trackId);

  /// Returns all remote peers currently focusing device `(trackId, slot)` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingDevice(
    String trackId,
    int slot,
  ) {
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          if (focus != null &&
              (focus.kind == PeerFocusKind.device ||
                  focus.kind == PeerFocusKind.param) &&
              focus.track == trackId &&
              focus.slot == slot) {
            return true;
          }
          final scrub = f.activeKnobDrag;
          if (scrub != null &&
              scrub.trackId == trackId &&
              scrub.deviceIdx == slot) {
            return true;
          }
          return false;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing parameter `(trackId, slot, paramName)` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingParam(
    String trackId,
    int slot,
    String paramName,
  ) {
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          return focus != null &&
              focus.kind == PeerFocusKind.param &&
              focus.track == trackId &&
              focus.slot == slot &&
              focus.name == paramName;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing clip on `trackId` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingClip(
    String trackId, {
    String? clipId,
    double? startBeat,
  }) {
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          if (focus != null &&
              focus.kind == PeerFocusKind.clip &&
              focus.track == trackId) {
            if (startBeat == null) return true;
            final beat = focus.startBeat;
            if (beat != null && (beat - startBeat).abs() < 1e-4) return true;
          }
          if (clipId != null &&
              clipId.isNotEmpty &&
              f.selectedClipId == clipId &&
              (f.selectedTrackId == null || f.selectedTrackId == trackId)) {
            return true;
          }
          return false;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing section `sectionTag` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingSection(String sectionTag) {
    final clean = _cleanFocusSectionTag(sectionTag);
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          return focus != null &&
              focus.kind == PeerFocusKind.section &&
              _cleanFocusSectionTag(focus.tag ?? '') == clean;
        })
        .toList(growable: false);
  }

  /// Returns all remote peers currently focusing pattern step `(trackId, section, step)` (`M13.7`).
  List<EphemeralPeerPresenceFrame> peersFocusingPatternStep(
    String trackId,
    String section,
    int step,
  ) {
    final cleanSec = _cleanFocusSectionTag(section);
    return remotePresenceFrames
        .where((f) {
          final focus = f.focus;
          return focus != null &&
              focus.kind == PeerFocusKind.patternStep &&
              focus.track == trackId &&
              _cleanFocusSectionTag(focus.section ?? '') == cleanSec &&
              focus.step == step;
        })
        .toList(growable: false);
  }

  static String _cleanFocusSectionTag(String raw) {
    final t = raw.trim();
    return t.startsWith('#') ? t.substring(1).trim() : t;
  }

  /// Resolves the remote peer and [ActiveKnobScrubState] currently scrubbing `(trackId, deviceIdx, paramId)` (`M8.3`).
  (EphemeralPeerPresenceFrame, ActiveKnobScrubState)? activePeerKnobScrubFor({
    String? trackId,
    int? deviceIdx,
    required String paramId,
  }) {
    final targetParam = paramId.trim().toLowerCase();
    for (final frame in remotePresenceFrames) {
      final scrub = frame.activeKnobDrag;
      if (scrub == null) continue;
      final paramMatches =
          scrub.paramId.trim().toLowerCase() == targetParam ||
          scrub.paramId.toLowerCase().endsWith('.$targetParam');
      if (!paramMatches) continue;
      if (trackId != null &&
          trackId.isNotEmpty &&
          scrub.trackId.isNotEmpty &&
          scrub.trackId.toLowerCase() != trackId.toLowerCase()) {
        continue;
      }
      if (deviceIdx != null && scrub.deviceIdx != deviceIdx) {
        continue;
      }
      return (frame, scrub);
    }
    return null;
  }

  /// Broadcasts an ephemeral 30 Hz (`33 ms` throttle) [EphemeralPeerPresenceFrame] to all session peers
  /// over WebSocket without writing to the `.wal` log (`M8.3`, `M13.7`).
  bool broadcastLocalPresenceFrame({
    int cursorLine = 1,
    int cursorCol = 1,
    String? file,
    (int, int)? selectionRange,
    PeerFocusState? focus,
    String? selectedTrackId,
    String? selectedClipId,
    ActiveKnobScrubState? activeKnobDrag,
    int? nowMs,
    bool forceImmediate = false,
  }) {
    final state = _syncStateFor(this);
    final effectiveNowMs = nowMs ?? DateTime.now().millisecondsSinceEpoch;
    final lastMs = state.lastPresenceBroadcastMs;
    if (!forceImmediate &&
        lastMs != null &&
        effectiveNowMs - lastMs < presenceBroadcastIntervalMs) {
      return false;
    }
    state.lastPresenceBroadcastMs = effectiveNowMs;

    final trimmedLocal = localDisplayName.trim();
    final cleanLocal =
        trimmedLocal.startsWith('@') ? trimmedLocal.substring(1) : trimmedLocal;
    final resolvedFile =
        (file != null && file.trim().isNotEmpty)
            ? file.trim()
            : activeTrackFile;
    final resolvedTrackId =
        selectedTrackId ?? focus?.track ?? selectedInstrumentId;
    final frame = EphemeralPeerPresenceFrame(
      peerId: localPeerId,
      displayName: localDisplayName,
      colorHex: localColorHex,
      avatarHead: cleanLocal.isNotEmpty ? cleanLocal[0].toUpperCase() : 'P',
      cursorLine: cursorLine,
      cursorCol: cursorCol,
      selectedTrackId: resolvedTrackId,
      selectedClipId: selectedClipId ?? activeClipId,
      activeKnobDrag: activeKnobDrag,
    ).withLaneFocus(
      file: resolvedFile,
      selectionRange: selectionRange,
      focus: focus,
    );

    state.presenceFramesByPeer[localPeerId] = frame;
    collab.sendWsMessage(<String, dynamic>{
      'type': 'presence_frame',
      'frame': frame.toLaneWireJson(),
    });
    notifyStudioChanged();
    return true;
  }

  /// Ingests an incoming remote [EphemeralPeerPresenceFrame] without touching the `.wal` log (`M8.3`).
  void ingestRemotePresenceFrame(EphemeralPeerPresenceFrame frame) {
    final state = _syncStateFor(this);
    state.presenceFramesByPeer[frame.peerId] = frame;
    final scrub = frame.activeKnobDrag;
    if (scrub != null) {
      final rawTrack = scrub.trackId.trim();
      final rawParam = scrub.paramId.trim();
      final lowerTrack = rawTrack.toLowerCase();
      final lowerParam = rawParam.toLowerCase();
      // Only synthesize normalized `slider_slidie_updated` for parameters with
      // well-defined normalized denormalization (cutoff, resonance, drive, mix, bpm)
      // so raw-unit parameters like pan (-1..1) or delay time never fight with
      // explicit typed `slider_slidie` frames (`H11`).
      final supportsNormalizedSlidie =
          lowerParam.contains(StudioParamKeys.cutoff) ||
          lowerParam.contains(StudioParamKeys.resonance) ||
          lowerParam.contains(StudioParamKeys.drive) ||
          lowerParam == StudioParamKeys.mix ||
          lowerParam.endsWith('.${StudioParamKeys.mix}') ||
          lowerParam == StudioParamKeys.bpm;
      if (supportsNormalizedSlidie) {
        final targetNode =
            (rawTrack.isNotEmpty && scrub.deviceIdx > 0)
                ? StudioNodeKeys.fxSlotNode(rawTrack, scrub.deviceIdx)
                : rawTrack;
        final qualifiedParam =
            (targetNode.isNotEmpty &&
                    lowerTrack != 'global' &&
                    lowerParam != 'bpm' &&
                    lowerParam != 'tempo' &&
                    !lowerParam.startsWith('${targetNode.toLowerCase()}.'))
                ? '$targetNode.$rawParam'
                : rawParam;
        sendWsMessageForTesting(<String, dynamic>{
          'type': 'slider_slidie_updated',
          'peer_id': frame.peerId,
          'track_id': targetNode,
          'param_name': qualifiedParam,
          'value': scrub.normalizedValue,
          'unit': '',
        });
      } else {
        notifyStudioChanged();
      }
    } else {
      notifyStudioChanged();
    }
  }

  /// Scrubs a device rack knob (e.g. `lead.lpf.cutoff`) and broadcasts a 30 Hz ephemeral
  /// [EphemeralPeerPresenceFrame] carrying [ActiveKnobScrubState] (`M8.3`).
  bool scrubTrackDeviceKnobLive({
    required String trackId,
    int deviceIdx = 0,
    required String paramId,
    required double normalizedValue,
    String? formattedValue,
    int? nowMs,
  }) {
    final clamped = normalizedValue.clamp(0.0, 1.0);
    final scrub = ActiveKnobScrubState(
      trackId: trackId,
      deviceIdx: deviceIdx,
      paramId: paramId,
      normalizedValue: clamped,
      formattedValue:
          formattedValue ?? '${(clamped * 100.0).toStringAsFixed(0)}%',
    );
    return broadcastLocalPresenceFrame(
      selectedTrackId: trackId,
      activeKnobDrag: scrub,
      nowMs: nowMs,
    );
  }
}

class _FrameLaneFocusMeta {
  const _FrameLaneFocusMeta({
    this.file = 'main.tona',
    this.selectionRange,
    this.focus,
  });

  final String file;
  final (int, int)? selectionRange;
  final PeerFocusState? focus;
}

final Expando<_FrameLaneFocusMeta> _frameLaneFocusExpando =
    Expando<_FrameLaneFocusMeta>('EphemeralPeerPresenceFrameLaneFocus');

final Expando<Map<String, String>> _lastSentWsSourceByFileExpando =
    Expando<Map<String, String>>('TonaStudioLastSentWsSourceByFile');

/// Lane workspace file, selection range, and typed [PeerFocusState] extension on [EphemeralPeerPresenceFrame] (`M13.7`).
extension EphemeralPeerPresenceFrameLaneExt on EphemeralPeerPresenceFrame {
  /// Relative path of the workspace file currently viewed/edited by this peer (defaults to `'main.tona'`, `M13.7`).
  String get file => _frameLaneFocusExpando[this]?.file ?? 'main.tona';

  /// Optional 1-indexed `(startLine, endLine)` selection range in [file] (`M13.7`).
  (int, int)? get selectionRange =>
      _frameLaneFocusExpando[this]?.selectionRange;

  /// Optional typed [PeerFocusState] (`lane`, `device`, `param`, `clip`, `section`, `patternStep`, `M13.7`).
  PeerFocusState? get focus => _frameLaneFocusExpando[this]?.focus;

  /// Returns a fresh [EphemeralPeerPresenceFrame] carrying `file`, `selectionRange`, and `focus` (`M13.7`).
  EphemeralPeerPresenceFrame withLaneFocus({
    String? file,
    (int, int)? selectionRange,
    PeerFocusState? focus,
  }) {
    final prev = _frameLaneFocusExpando[this];
    final nextFile =
        (file != null && file.trim().isNotEmpty)
            ? file.trim()
            : (prev?.file ?? 'main.tona');
    final nextSelection = selectionRange ?? prev?.selectionRange;
    final nextFocus = focus ?? prev?.focus;
    final copy = EphemeralPeerPresenceFrame(
      peerId: peerId,
      displayName: displayName,
      colorHex: colorHex,
      avatarHead: avatarHead,
      cursorLine: cursorLine,
      cursorCol: cursorCol,
      selectedTrackId: selectedTrackId ?? nextFocus?.track,
      selectedClipId: selectedClipId,
      activeKnobDrag: activeKnobDrag,
    );
    _frameLaneFocusExpando[copy] = _FrameLaneFocusMeta(
      file: nextFile,
      selectionRange: nextSelection,
      focus: nextFocus,
    );
    return copy;
  }

  /// Parses an [EphemeralPeerPresenceFrame] from wire JSON including `file`, `selection_range`, and `focus` (`M13.7`).
  static EphemeralPeerPresenceFrame fromWireJson(Map<String, dynamic> json) {
    final base = EphemeralPeerPresenceFrame.fromJson(json);
    final rawFile = (json['file'] as String?)?.trim();
    (int, int)? parsedRange;
    final rawRange = json['selection_range'];
    if (rawRange is List && rawRange.length >= 2) {
      final s = (rawRange[0] as num?)?.toInt();
      final e = (rawRange[1] as num?)?.toInt();
      if (s != null && e != null) {
        parsedRange = (s, e);
      }
    }
    final parsedFocus = PeerFocusState.tryFromJson(json['focus']);
    return base.withLaneFocus(
      file: (rawFile != null && rawFile.isNotEmpty) ? rawFile : 'main.tona',
      selectionRange: parsedRange,
      focus: parsedFocus,
    );
  }

  /// Serializes this [EphemeralPeerPresenceFrame] to wire JSON including `file`, `selection_range`, and `focus` (`M13.7`).
  Map<String, dynamic> toLaneWireJson() {
    final map = toJson();
    map['file'] = file;
    final sel = selectionRange;
    if (sel != null) {
      map['selection_range'] = <int>[sel.$1, sel.$2];
    }
    final f = focus;
    if (f != null) {
      map['focus'] = f.toJson();
    }
    return map;
  }
}
