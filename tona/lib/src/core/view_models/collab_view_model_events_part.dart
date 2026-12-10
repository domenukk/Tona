part of 'collab_view_model.dart';

extension CollabViewModelEventsExt on CollabViewModel {
  void forkProjectCopyOnWrite() {
    final upstreamChangeId =
        _jjWorkingCopyChangeId.isNotEmpty
            ? _jjWorkingCopyChangeId
            : CollabViewModel.deriveInitialChangeId(
              _latestAppliedSourceCode.isNotEmpty
                  ? _latestAppliedSourceCode
                  : _sessionHash,
            );
    _forkCount++;
    _jjWorkingCopyChangeId = 'remix${(1000000 + _forkCount * 12345)}';
    _activeSessionRole = SessionRole.owner;
    _isProjectOwner = true;
    _forkOriginMetadata = ForkOriginMetadata(
      upstreamSessionHash: _sessionHash,
      upstreamChangeId: upstreamChangeId,
      forkedChangeId: _jjWorkingCopyChangeId,
      copiedSampleBytes: 0,
    );
    if (_latestAppliedSourceCode.isNotEmpty) {
      _snapshotSourceCodes[_jjWorkingCopyChangeId] = _latestAppliedSourceCode;
    }
    final upstreamCode = _snapshotSourceCodes[upstreamChangeId];
    if (upstreamCode != null && upstreamCode.isNotEmpty) {
      _snapshotParentSourceCodes[_jjWorkingCopyChangeId] = upstreamCode;
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'jj_fork_project',
      'new_author_peer_id': localPeerId,
      'new_author_name': localDisplayName,
      'upstream_session_hash': _sessionHash,
    });
    _notifyCollabChanged();
  }

  RemixProposal createRemixProposal(String title) {
    final resolvedTargetChangeId =
        _forkOriginMetadata?.upstreamChangeId ??
        (_jjSnapshots.isNotEmpty
            ? _jjSnapshots.first.changeId
            : CollabViewModel.deriveInitialChangeId(
              _latestAppliedSourceCode.isNotEmpty
                  ? _latestAppliedSourceCode
                  : _sessionHash,
            ));
    final baseSrc =
        _snapshotSourceCodes[resolvedTargetChangeId] ??
        _snapshotParentSourceCodes[_jjWorkingCopyChangeId] ??
        '';
    final wsSrc = store.workspaceSlice?.codeText ?? '';
    final currentSrc =
        (wsSrc.isNotEmpty && wsSrc != baseSrc)
            ? wsSrc
            : (_latestAppliedSourceCode.isNotEmpty
                ? _latestAppliedSourceCode
                : (wsSrc.isNotEmpty
                    ? wsSrc
                    : (_snapshotSourceCodes[_jjWorkingCopyChangeId] ?? '')));
    int resolvedDiffLines = 3;
    if (currentSrc.isNotEmpty && baseSrc.isNotEmpty && currentSrc != baseSrc) {
      final curLines = currentSrc.split('\n');
      final baseLines = baseSrc.split('\n');
      final maxLen = math.max(curLines.length, baseLines.length);
      int changed = 0;
      for (int i = 0; i < maxLen; i++) {
        final a = i < curLines.length ? curLines[i] : null;
        final b = i < baseLines.length ? baseLines[i] : null;
        if (a != b) changed++;
      }
      resolvedDiffLines = math.max(1, changed);
    }
    return RemixProposal(
      proposalId: 'prop_$_forkCount',
      title: title,
      sourceChangeId: _jjWorkingCopyChangeId,
      targetChangeId: resolvedTargetChangeId,
      modifiedFiles: const <String>['main.tona'],
      diffLineCount: resolvedDiffLines,
    );
  }

  void registerMusicalConflict(StudioMergeConflict conflict) {
    _activeMusicalConflicts.removeWhere(
      (c) => c.conflictId == conflict.conflictId,
    );
    _activeMusicalConflicts.add(conflict);
    _notifyCollabChanged();
  }

  void clearMusicalConflicts() {
    _activeMusicalConflicts.clear();
    _notifyCollabChanged();
  }

  void auditionConflictSide(String conflictId, {required bool useSideA}) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'audition_conflict_side',
      'conflict_id': conflictId,
      'side': useSideA ? 'ours' : 'theirs',
      'use_side_a': useSideA,
    });
    _notifyCollabChanged();
  }

  void resolveMusicalConflict(String conflictId, {required bool keepSideA}) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'resolve_musical_conflict',
      'conflict_id': conflictId,
      'keep_side_a': keepSideA,
    });
    _activeMusicalConflicts.removeWhere((c) => c.conflictId == conflictId);
    _notifyCollabChanged();
  }

  void resolveConflictKeepA({
    String? conflictId,
    required String trackId,
    required String takeACode,
  }) => resolveMusicalConflict(conflictId ?? 'conflict_0', keepSideA: true);

  void resolveConflictKeepB({
    String? conflictId,
    required String trackId,
    required String takeBCode,
  }) => resolveMusicalConflict(conflictId ?? 'conflict_0', keepSideA: false);

  void sendSliderSlidie(String paramName, double value, [String unit = '']) {
    sendWsMessage(<String, dynamic>{
      'type': 'slider_slidie',
      'peer_id': localPeerId,
      'param_name': paramName,
      'param': paramName,
      'value': value,
      'unit': unit,
    });
  }

  void sendTimingSync({double currentBeat = 0.0, double bpm = 120.0}) {
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    sendWsMessage(<String, dynamic>{
      'type': 'timing_sync',
      'peer_id': localPeerId,
      'current_beat': currentBeat,
      'bpm': bpm,
      'client_timestamp_ms': nowMs,
      'timestamp': nowMs,
    });
  }

  void handleCollabEvent(
    StudioBridgeEvent event, {
    bool fromWebSocket = false,
  }) {
    switch (event) {
      case SessionStateBridgeEvent(:final session):
        _sessionHash = session.sessionHash;
        final rawIncomingTitle = session.title.trim();
        final inferredFromSource =
            kPlaceholderSessionTitles.contains(rawIncomingTitle)
                ? (TonaDeepLink.extractSongTitleFromSource(session.source) ??
                    '')
                : '';
        final incomingTitle =
            inferredFromSource.isNotEmpty
                ? inferredFromSource
                : rawIncomingTitle;
        final localTitle = _sessionTitle.trim();
        if (incomingTitle.isNotEmpty &&
            (!kPlaceholderSessionTitles.contains(incomingTitle) ||
                kPlaceholderSessionTitles.contains(localTitle))) {
          _sessionTitle = incomingTitle;
        }
        final bool preserveAuthoritativeWsPeers =
            !fromWebSocket &&
            isWsConnected &&
            _sessionHash == session.sessionHash &&
            _peers.length > 1 &&
            session.peers.length <= 1;
        if (!preserveAuthoritativeWsPeers) {
          _peers = session.peers;
        }
        _revisionHistory = session.history;
        if (session.source.isNotEmpty && _latestAppliedSourceCode.isEmpty) {
          _latestAppliedSourceCode = session.source;
        }
        for (final revEntry in session.history) {
          recordRemoteOrHistoryJjSnapshot(
            revision: revEntry.revision,
            sha256Hex: revEntry.sha256Hex,
            authorPeerId: revEntry.authorPeerId,
            description: revEntry.description,
            source: revEntry.sourceSnapshot,
            jjChangeId: revEntry.jjChangeId,
            jjCommitId: revEntry.jjCommitId,
            jjUnifiedDiff: revEntry.jjUnifiedDiff,
            timestampUnixMs:
                revEntry.timestampUnixMs > 0 ? revEntry.timestampUnixMs : null,
          );
        }
      case PeerPresenceUpdatedBridgeEvent(:final peers):
        if (peers.length == 1 && _peers.length > 1) {
          final updated = peers.first;
          final idx = _peers.indexWhere((p) => p.peerId == updated.peerId);
          if (idx >= 0) {
            final merged = List<PeerPresence>.from(_peers);
            final prev = merged[idx];
            merged[idx] = PeerPresence(
              peerId: updated.peerId,
              displayName:
                  updated.displayName != 'Peer'
                      ? updated.displayName
                      : prev.displayName,
              colorHex:
                  updated.colorHex != '#38BDF8'
                      ? updated.colorHex
                      : prev.colorHex,
              cursorByte: updated.cursorByte,
              activeSection: updated.activeSection ?? prev.activeSection,
              activeInstrument:
                  updated.activeInstrument ?? prev.activeInstrument,
              lastSeenUnixMs:
                  updated.lastSeenUnixMs > 0
                      ? updated.lastSeenUnixMs
                      : prev.lastSeenUnixMs,
            );
            _peers = List<PeerPresence>.unmodifiable(merged);
          } else {
            _peers = List<PeerPresence>.unmodifiable(<PeerPresence>[
              ..._peers,
              updated,
            ]);
          }
        } else {
          _peers = peers;
        }
      case EditAppliedBridgeEvent(
        :final revision,
        :final sha256Hex,
        :final authorPeerId,
        :final description,
        :final rebasedStartByte,
        :final rebasedEndByte,
        :final source,
        :final jjChangeId,
        :final jjCommitId,
        :final jjUnifiedDiff,
      ):
        final p = _peers.firstWhere(
          (x) => x.peerId == authorPeerId,
          orElse:
              () => PeerPresence.fromJson(<String, dynamic>{
                'peer_id': authorPeerId,
                'display_name': authorPeerId,
                'color_hex': '#2DD4BF',
              }),
        );
        _lastRemoteEdit = RemotePeerEditHighlight(
          peerId: authorPeerId,
          displayName: p.displayName,
          colorHex: p.colorHex,
          revision: revision,
          startByte: rebasedStartByte,
          endByte: rebasedEndByte,
          description: description,
        );
        recordRemoteOrHistoryJjSnapshot(
          revision: revision,
          sha256Hex: sha256Hex,
          authorPeerId: authorPeerId,
          description: description,
          source: source,
          jjChangeId: jjChangeId,
          jjCommitId: jjCommitId,
          jjUnifiedDiff: jjUnifiedDiff,
          isKeyframe: jjChangeId.isNotEmpty,
        );
      case SliderSlidieUpdatedBridgeEvent(
        :final peerId,
        :final paramName,
        :final value,
        :final unit,
      ):
        final p = _peers.firstWhere(
          (x) => x.peerId == peerId,
          orElse:
              () => PeerPresence.fromJson(<String, dynamic>{
                'peer_id': peerId,
                'display_name': peerId,
                'color_hex': '#2DD4BF',
              }),
        );
        final isNormalizedCutoff =
            paramName.toLowerCase().contains('cutoff') &&
            value >= 0.0 &&
            value <= 1.0;
        final displayValue =
            isNormalizedCutoff
                ? 20.0 * math.pow(1000.0, value.clamp(0.0, 1.0)).toDouble()
                : value;
        final displayUnit = (unit.isEmpty && isNormalizedCutoff) ? 'Hz' : unit;
        _remoteActiveSlidies[paramName] = RemoteSliderSlidieState(
          peerId: peerId,
          displayName: p.displayName,
          colorHex: p.colorHex,
          paramName: paramName,
          value: displayValue,
          unit: displayUnit,
        );
      case PunchInFxUpdatedBridgeEvent():
        break;
      default:
        break;
    }
    onCollabBridgeEvent?.call(event);
    _notifyCollabChanged();
  }
}
