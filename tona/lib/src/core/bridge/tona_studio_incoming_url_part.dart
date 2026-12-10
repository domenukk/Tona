part of 'tona_studio_controller.dart';

/// Origin type of an incoming URL song target (`?s=`/`#s=` server session vs `#tona=` embedded link).
enum IncomingSongSourceKind {
  sharedSession('Shared Session'),
  embeddedLink('Song Link');

  const IncomingSongSourceKind(this.label);
  final String label;
}

/// Pending user confirmation payload when opening a URL song while a different song is already open.
@immutable
class IncomingSongLoadRequest {
  const IncomingSongLoadRequest({
    required this.sourceKind,
    required this.incomingTitle,
    required this.incomingSource,
    required this.currentTitle,
    required this.deepLink,
    this.sessionHash,
    this.revision = 0,
    this.files = const <String, String>{},
    this.sha256Hex = '',
    this.remoteSession,
  });

  final IncomingSongSourceKind sourceKind;
  final String incomingTitle;
  final String incomingSource;
  final String currentTitle;
  final TonaDeepLink deepLink;
  final String? sessionHash;
  final int revision;
  final Map<String, String> files;
  final String sha256Hex;
  final CollabSessionView? remoteSession;
}

/// Universal URL song loading (`?s=`/`#s=` HTTP+WS hydration and serverless `#tona=` compressed links)
/// with conflict-safe user confirmation before replacing existing work.
extension TonaStudioIncomingUrlExt on TonaStudioController {
  /// Returns `true` when [code] represents real user/loaded song code rather than empty or starter code.
  static bool isSubstantialSongCode(String? code) {
    if (code == null) return false;
    final trimmed = code.trim();
    if (trimmed.isEmpty) return false;
    if (trimmed == AppConstants.defaultStarterScript.trim()) return false;
    if (TonaStudioController._isStaleLegacyStarterCode(trimmed)) return false;
    return true;
  }

  /// Resolves a clean human-readable display title for a song from explicit metadata, source header, or fallback id.
  static String resolveSongDisplayTitle({
    String? explicitTitle,
    required String source,
    String? fallbackId,
  }) {
    final cleanExplicit = explicitTitle?.trim() ?? '';
    final isPlaceholderExplicit =
        cleanExplicit.isEmpty ||
        cleanExplicit == 'default_project' ||
        cleanExplicit == 'local' ||
        kPlaceholderSessionTitles.any(
          (String p) => p.toLowerCase() == cleanExplicit.toLowerCase(),
        );
    if (!isPlaceholderExplicit) {
      return cleanExplicit;
    }
    final fromHeader = TonaDeepLink.extractSongTitleFromSource(source);
    if (fromHeader != null && fromHeader.isNotEmpty) {
      return fromHeader;
    }
    final cleanFallback = fallbackId?.trim() ?? '';
    if (cleanFallback.isNotEmpty &&
        cleanFallback != 'default_project' &&
        cleanFallback != 'local') {
      return cleanFallback.replaceAll('_', ' ').replaceAll('-', ' ');
    }
    return 'Untitled Song';
  }

  /// Resolves the previously active project ID and persisted code from browser storage (if any).
  static ({String projectId, String code})? findPersistedExistingLocalSong() {
    final lastActive =
        browserStorageGetItem(kStudioStorageActiveProjectKey)?.trim() ?? '';
    final candidates = <String>[
      if (lastActive.isNotEmpty) lastActive,
      'default_project',
    ];
    for (final pid in candidates) {
      final stored = browserStorageGetItem(studioStorageCodeKeyForProject(pid));
      if (isSubstantialSongCode(stored)) {
        return (projectId: pid, code: stored!);
      }
    }
    return null;
  }

  /// Handles an incoming browser URL (`?s=...`, `#s=...`, or `#tona=<deflate-base64url>`).
  ///
  /// When [promptIfReplacingExisting] is `true` and the studio already has a different
  /// non-starter song open, populates [pendingIncomingSongPrompt] so the UI asks the user
  /// before replacing their current song. Otherwise loads immediately.
  Future<bool> handleIncomingUrlTarget(
    Uri uri, {
    required bool promptIfReplacingExisting,
  }) async {
    final deepLink = TonaDeepLink.parse(uri.toString());
    if (!deepLink.hasActionableTarget) return false;

    final currentCodeTrimmed = _sourceCode.trim();
    final currentHasSubstantialWork = isSubstantialSongCode(_sourceCode);
    final currentTitle = resolveSongDisplayTitle(
      explicitTitle: collab.sessionTitle,
      source: _sourceCode,
      fallbackId: activeSessionId,
    );

    if (deepLink.hasEmbeddedSong) {
      final decoded = await decodeEmbeddedTonaPayload(
        deepLink.embeddedTonaPayload!,
      );
      if (decoded == null || decoded.trim().isEmpty) {
        _lastStatusBanner = 'Could not decode embedded song link.';
        notifyStudioChanged();
        return false;
      }
      if (decoded.trim() == currentCodeTrimmed) {
        return true;
      }
      final incomingTitle = resolveSongDisplayTitle(
        explicitTitle: deepLink.songTitle,
        source: decoded,
      );
      final req = IncomingSongLoadRequest(
        sourceKind: IncomingSongSourceKind.embeddedLink,
        incomingTitle: incomingTitle,
        incomingSource: decoded,
        currentTitle: currentTitle,
        deepLink: deepLink,
      );
      if (promptIfReplacingExisting && currentHasSubstantialWork) {
        pendingIncomingSongPrompt.value = req;
        notifyStudioChanged();
        return false;
      }
      await applyIncomingSongLoadRequest(req);
      return true;
    }

    if (deepLink.sessionHash.isNotEmpty && deepLink.sessionHash != 'local') {
      final remote = await fetchRemoteSessionOverHttp(deepLink.sessionHash);
      if (remote != null && remote.source.trim().isNotEmpty) {
        final sameSource = remote.source.trim() == currentCodeTrimmed;
        if (sameSource) {
          webBridge?.setProjectId(deepLink.sessionHash);
          browserStorageSetItem(
            kStudioStorageActiveProjectKey,
            deepLink.sessionHash,
          );
          await joinSessionFromUrlOrFragment(uri.toString());
          return true;
        }
        final incomingTitle = resolveSongDisplayTitle(
          explicitTitle:
              deepLink.songTitle?.isNotEmpty == true
                  ? deepLink.songTitle
                  : remote.title,
          source: remote.source,
          fallbackId: deepLink.sessionHash,
        );
        final req = IncomingSongLoadRequest(
          sourceKind: IncomingSongSourceKind.sharedSession,
          incomingTitle: incomingTitle,
          incomingSource: remote.source,
          currentTitle: currentTitle,
          deepLink: deepLink,
          sessionHash: deepLink.sessionHash,
          revision: remote.revision,
          files: remote.files,
          sha256Hex: remote.sha256Hex,
          remoteSession: remote,
        );
        if (promptIfReplacingExisting && currentHasSubstantialWork) {
          pendingIncomingSongPrompt.value = req;
          notifyStudioChanged();
          return false;
        }
        await applyIncomingSongLoadRequest(req);
        return true;
      }

      // Remote session wasn't reachable over HTTP (e.g. offline/new room).
      // Never clobber an existing different song without confirmation.
      if (promptIfReplacingExisting &&
          currentHasSubstantialWork &&
          deepLink.sessionHash != activeSessionId) {
        final fallbackTitle = resolveSongDisplayTitle(
          explicitTitle: deepLink.songTitle,
          source: '',
          fallbackId: deepLink.sessionHash,
        );
        pendingIncomingSongPrompt.value = IncomingSongLoadRequest(
          sourceKind: IncomingSongSourceKind.sharedSession,
          incomingTitle: fallbackTitle,
          incomingSource: '',
          currentTitle: currentTitle,
          deepLink: deepLink,
          sessionHash: deepLink.sessionHash,
        );
        notifyStudioChanged();
        return false;
      }

      webBridge?.setProjectId(deepLink.sessionHash);
      browserStorageSetItem(
        kStudioStorageActiveProjectKey,
        deepLink.sessionHash,
      );
      await joinSessionFromUrlOrFragment(uri.toString());
      return true;
    }

    await applyDeepLink(deepLink);
    return true;
  }

  /// Applies a resolved [IncomingSongLoadRequest] into the editor, WASM audio engine,
  /// persistent storage, and (for shared sessions) live WebSocket room without echoing edits.
  Future<void> applyIncomingSongLoadRequest(
    IncomingSongLoadRequest request,
  ) async {
    pendingIncomingSongPrompt.value = null;
    clearPendingShareSessionSeed();

    final targetProjectId =
        (request.sessionHash != null &&
                request.sessionHash!.trim().isNotEmpty &&
                request.sessionHash != 'local')
            ? request.sessionHash!.trim()
            : 'default_project';
    webBridge?.setProjectId(targetProjectId);
    browserStorageSetItem(kStudioStorageActiveProjectKey, targetProjectId);

    if (request.incomingSource.trim().isNotEmpty) {
      isApplyingRemoteWsUpdate = true;
      try {
        _revision = math.max(1, request.revision);
        if (request.sha256Hex.isNotEmpty) {
          _sha256Hex = request.sha256Hex;
        }
        if (request.sessionHash != null && request.sessionHash!.isNotEmpty) {
          _sessionHash = request.sessionHash!;
          collab.setSessionHash(request.sessionHash!);
          bridge.activeSessionHash = request.sessionHash!;
        } else {
          _sessionHash = 'local';
          collab.setSessionHash('local');
          bridge.activeSessionHash = 'local';
        }
        collab.setSessionTitle(request.incomingTitle);
        collab.seedInitialSessionSource(request.incomingSource);
        syncLastSentMainSource(request.incomingSource);
        if (request.files.isNotEmpty) {
          _workspaceFileSources
            ..clear()
            ..addAll(request.files);
        }
        _applySyncedRemoteSourceAndLens(
          request.incomingSource,
          request.remoteSession?.lens ?? _lens,
        );
        browserStorageSetItem(
          studioStorageCodeKeyForProject(targetProjectId),
          request.incomingSource,
        );
        browserStorageSetItem(
          studioStorageRevKeyForProject(targetProjectId),
          '$_revision',
        );
      } finally {
        isApplyingRemoteWsUpdate = false;
      }
    }

    if (request.sourceKind == IncomingSongSourceKind.sharedSession &&
        request.sessionHash != null &&
        request.sessionHash!.isNotEmpty) {
      replaceBrowserUrlToSession(request.sessionHash);
      await joinSessionFromUrlOrFragment('#s=${request.sessionHash}');
    } else if (request.deepLink.hasActionableTarget) {
      await applyDeepLink(request.deepLink);
    }

    _lastStatusBanner = 'Loaded "${request.incomingTitle}"';
    notifyStudioChanged();
  }

  /// User accepted the incoming-song confirmation dialog: replaces the active song cleanly.
  Future<void> confirmPendingIncomingSongLoad() async {
    final pending = pendingIncomingSongPrompt.value;
    if (pending == null) return;
    await applyIncomingSongLoadRequest(pending);
  }

  /// User declined the incoming-song confirmation dialog: keeps current song & restores URL.
  void dismissPendingIncomingSongLoad() {
    if (pendingIncomingSongPrompt.value == null) return;
    pendingIncomingSongPrompt.value = null;
    replaceBrowserUrlToSession(_sessionHash == 'local' ? null : _sessionHash);
    notifyStudioChanged();
  }

  /// Builds a self-contained `#tona=<deflate-base64url>` link for the current song
  /// that opens any non-example `.tona` song without requiring a running server.
  Future<String> buildSelfContainedSongShareUrl({Uri? baseUri}) async {
    final compressed = await encodeEmbeddedTonaPayload(_sourceCode);
    final title = resolveSongDisplayTitle(
      explicitTitle: collab.sessionTitle,
      source: _sourceCode,
      fallbackId: activeSessionId,
    );
    final frag = TonaDeepLink.buildEmbeddedSongFragment(
      compressedPayload: compressed,
      title: title,
    );
    final base = baseUri ?? Uri.base;
    if ((base.scheme == 'http' || base.scheme == 'https') &&
        base.host.isNotEmpty) {
      final portPart = base.hasPort ? ':${base.port}' : '';
      final pathPart = base.path.isEmpty ? '/' : base.path;
      return '${base.scheme}://${base.host}$portPart$pathPart#$frag';
    }
    return '${bridge.serverBaseUrl}/#$frag';
  }
}
