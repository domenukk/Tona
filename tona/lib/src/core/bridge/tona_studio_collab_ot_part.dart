part of 'tona_studio_deeplink_jj_part.dart';

/// Client-side Jupiter OT queue, Span-OT rebasing, and raw WS frame routing
/// for collaborative editing (`M39.4`, `M39.10`, `M40.2`).
extension TonaStudioCollabOtExt on TonaStudioController {
  /// Client-side queue of unacknowledged local edits waiting for server ack (`M39.10`).
  List<PendingLocalCollabEdit> get unackedLocalCollabEdits =>
      List<PendingLocalCollabEdit>.unmodifiable(
        _collabOtStateFor(this).unackedLocalEdits,
      );

  void clearUnackedLocalCollabEdits() {
    final otState = _collabOtStateFor(this);
    otState.clearEpoch += 1;
    otState.unackedLocalEdits.clear();
    otState.inFlightOpIdByFile.clear();
  }

  void enqueueUnackedLocalCollabEdit(PendingLocalCollabEdit edit) =>
      _collabOtStateFor(this).unackedLocalEdits.add(edit);

  /// Sends at most one in-flight `surgical_edit` per file (Jupiter OT protocol),
  /// ensuring subsequent edits wait until the active op is acked and rebased onto
  /// the exact authoritative server revision.
  void _flushNextInFlightCollabEdit(String relPath) {
    final targetPath = relPath.trim().isEmpty ? 'main.tona' : relPath.trim();
    final otState = _collabOtStateFor(this);
    final activeOpId = otState.inFlightOpIdByFile[targetPath];
    if (activeOpId != null) {
      final stillPending = otState.unackedLocalEdits.any(
        (PendingLocalCollabEdit e) => e.opId == activeOpId,
      );
      if (stillPending) return;
      otState.inFlightOpIdByFile.remove(targetPath);
    }
    PendingLocalCollabEdit? nextEdit;
    for (final e in otState.unackedLocalEdits) {
      final ep =
          e.relativePath.trim().isEmpty ? 'main.tona' : e.relativePath.trim();
      if (ep == targetPath) {
        nextEdit = e;
        break;
      }
    }
    if (nextEdit == null) return;
    otState.inFlightOpIdByFile[targetPath] = nextEdit.opId;
    collab.sendWsMessage(<String, dynamic>{
      'type': 'surgical_edit',
      'op': <String, dynamic>{
        'base_revision': nextEdit.baseRevision,
        'peer_id': localPeerId,
        'relative_path': targetPath,
        'start_byte': nextEdit.startByte,
        'end_byte': nextEdit.endByte,
        'replacement_text': nextEdit.replacementText,
        'description': nextEdit.opId,
      },
    });
  }

  /// Computes minimal UTF-8 byte diff, enqueues it in the client OT queue, and sends
  /// `surgical_edit` with the active `CapabilityToken` (`M39.10`).
  PendingLocalCollabEdit? submitLocalCollabEditWithOt({
    required String oldSource,
    required String newSource,
    String? relativePath,
    int? baseRevision,
    String? opId,
  }) {
    if (oldSource == newSource) return null;
    final targetFile =
        (relativePath != null && relativePath.trim().isNotEmpty)
            ? relativePath.trim()
            : activeTrackFile;
    if (collab.activeSessionRole == SessionRole.readOnlyViewer &&
        !collab.isProjectOwner &&
        collab.capabilityToken == null) {
      const msg =
          'Read-only Viewer role cannot edit this collaborative session.';
      collab.recordPermissionRejection(msg);
      setStatusBanner(msg);
      notifyStudioChanged();
      return null;
    }
    int prefixChars = 0;
    final minLen = math.min(oldSource.length, newSource.length);
    while (prefixChars < minLen &&
        oldSource.codeUnitAt(prefixChars) ==
            newSource.codeUnitAt(prefixChars)) {
      prefixChars++;
    }
    if (prefixChars > 0 &&
        prefixChars < minLen &&
        (oldSource.codeUnitAt(prefixChars - 1) & 0xFC00) == 0xD800) {
      prefixChars--;
    }
    int suffixChars = 0;
    while (suffixChars < (oldSource.length - prefixChars) &&
        suffixChars < (newSource.length - prefixChars) &&
        oldSource.codeUnitAt(oldSource.length - 1 - suffixChars) ==
            newSource.codeUnitAt(newSource.length - 1 - suffixChars)) {
      suffixChars++;
    }
    if (suffixChars > 0 &&
        (oldSource.codeUnitAt(oldSource.length - suffixChars) & 0xFC00) ==
            0xDC00) {
      suffixChars--;
    }
    final startByte = utf8.encode(oldSource.substring(0, prefixChars)).length;
    final endByte =
        startByte +
        utf8
            .encode(
              oldSource.substring(prefixChars, oldSource.length - suffixChars),
            )
            .length;
    final replacementText = newSource.substring(
      prefixChars,
      newSource.length - suffixChars,
    );
    final otState = _collabOtStateFor(this);
    final resolvedOpId =
        opId ?? 'op_${localPeerId}_${++otState.nextLocalOpSeq}';
    final rev = baseRevision ?? revision;
    final pending = PendingLocalCollabEdit(
      opId: resolvedOpId,
      relativePath: targetFile,
      baseRevision: rev,
      startByte: startByte,
      endByte: endByte,
      replacementText: replacementText,
    );
    otState.unackedLocalEdits.add(pending);
    lastSentWsSourceByFile[targetFile] = newSource;
    if (targetFile == 'main.tona') {
      _syncStateFor(this).lastSentWsSource = newSource;
    }
    _flushNextInFlightCollabEdit(targetFile);
    return pending;
  }

  void _finalizeAppliedCollabEdit(
    EditAppliedBridgeEvent effectiveEvent,
    String relPath,
    int? rebasedCursor,
  ) {
    if (_handleLocalSelfEchoCollabEdit(effectiveEvent, relPath)) return;
    lastSentWsSourceByFile[relPath] = effectiveEvent.source;
    if (relPath == 'main.tona') {
      _syncStateFor(this).lastSentWsSource = effectiveEvent.source;
    }
    if (relPath != 'main.tona') {
      _applyRemoteLaneWorkspaceFiles(<String, String>{
        relPath: effectiveEvent.source,
      }, preserveUnackedLanes: false);
      collab.recordRemoteOrHistoryJjSnapshot(
        revision: effectiveEvent.revision,
        sha256Hex: effectiveEvent.sha256Hex,
        authorPeerId: effectiveEvent.authorPeerId,
        description: effectiveEvent.description,
        source: effectiveEvent.source,
        jjChangeId: effectiveEvent.jjChangeId,
        jjCommitId: effectiveEvent.jjCommitId,
        jjUnifiedDiff: effectiveEvent.jjUnifiedDiff,
      );
    } else {
      applyRemoteCollabEditApplied(effectiveEvent);
      if (rebasedCursor != null) {
        updateCursorOffset(rebasedCursor);
      }
    }
    syncMissingCollabSamplesForSource(effectiveEvent.source);
    _flushNextInFlightCollabEdit(relPath);
    notifyStudioChanged();
  }

  ClientEditRebaseResult _disposedCollabRebaseResult(
    String remoteSource,
    int localCursorByte,
  ) {
    final remoteBytes = utf8.encode(remoteSource);
    return ClientEditRebaseResult(
      rebasedCursorByte: _snapUtf8ByteBoundary(remoteBytes, localCursorByte),
      composedSource: remoteSource,
      remainingEdits: const <PendingLocalCollabEdit>[],
      ackedOpIds: const <String>[],
    );
  }

  Future<void> _reconcileAndApplyWebEditApplied(
    EditAppliedBridgeEvent event,
    String relPath,
  ) async {
    if (isDisposed) return;
    if (webBridge != null &&
        !bridge.isNativeFfiBound &&
        hasInFlightBridgeMutation) {
      await awaitInFlightBridgeMutations();
      if (isDisposed) return;
    }
    final stillHasUnacked = _collabOtStateFor(this).unackedLocalEdits.any(
      (PendingLocalCollabEdit e) =>
          (e.relativePath.trim().isEmpty
              ? TonaStudioController.mainWorkspaceFile
              : e.relativePath.trim()) ==
          relPath,
    );
    if (!stillHasUnacked) {
      if (isDisposed) return;
      _finalizeAppliedCollabEdit(event, relPath, null);
      return;
    }
    final rec = await reconcileIncomingRemoteCollabEditAsync(
      remoteSource: event.source,
      relativePath: relPath,
      remoteRevision: event.revision,
      remoteAuthorPeerId: event.authorPeerId,
      remoteOpId: event.description,
      remoteStartByte: event.rebasedStartByte,
      remoteEndByte: event.rebasedEndByte,
      remoteReplacementByteLen: utf8.encode(event.replacementText).length,
      localCursorByte: cursorByteOffset,
    );
    if (isDisposed) return;
    final effectiveEvent = EditAppliedBridgeEvent(
      relativePath: relPath,
      revision: event.revision,
      sha256Hex: event.sha256Hex,
      authorPeerId: event.authorPeerId,
      description: event.description,
      rebasedStartByte: event.rebasedStartByte,
      rebasedEndByte: event.rebasedEndByte,
      replacementText: event.replacementText,
      source: rec.composedSource,
      lens: event.lens,
      jjChangeId: event.jjChangeId,
      jjCommitId: event.jjCommitId,
      jjUnifiedDiff: event.jjUnifiedDiff,
    );
    _finalizeAppliedCollabEdit(effectiveEvent, relPath, rec.rebasedCursorByte);
  }

  /// Reconciles queued unacknowledged local edits via Rust SSOT `rebase_client_pending_edits`
  /// on Web WASM and Native FFI (`M39.10`, `M40.2`).
  Future<ClientEditRebaseResult> reconcileIncomingRemoteCollabEditAsync({
    required String remoteSource,
    required String relativePath,
    required int remoteRevision,
    required String remoteAuthorPeerId,
    String? remoteOpId,
    required int remoteStartByte,
    required int remoteEndByte,
    required int remoteReplacementByteLen,
    required int localCursorByte,
  }) async {
    if (isDisposed) {
      return _disposedCollabRebaseResult(remoteSource, localCursorByte);
    }
    final targetPath =
        relativePath.trim().isEmpty
            ? TonaStudioController.mainWorkspaceFile
            : relativePath.trim();
    final wb = webBridge;
    if (wb != null && !bridge.isNativeFfiBound) {
      final otState = _collabOtStateFor(this);
      final entryClearEpoch = otState.clearEpoch;
      for (
        int pass = 0;
        pass < kMaxAsyncCollabRebaseConvergencePasses;
        pass++
      ) {
        if (isDisposed) {
          return _disposedCollabRebaseResult(remoteSource, localCursorByte);
        }
        final epochAtStart = otState.clearEpoch;
        final snapshot = List<PendingLocalCollabEdit>.of(
          otState.unackedLocalEdits,
        );
        if (snapshot.isEmpty) {
          break;
        }
        final postRemoteOnly =
            epochAtStart != entryClearEpoch &&
            snapshot.every(
              (PendingLocalCollabEdit e) => e.baseRevision >= remoteRevision,
            );
        final req = _buildCollabRebaseClientEditsRequest(
          localPeerId: localPeerId,
          remoteSource: remoteSource,
          relativePath: targetPath,
          remoteRevision: remoteRevision,
          remoteAuthorPeerId: postRemoteOnly ? '' : remoteAuthorPeerId,
          remoteOpId: postRemoteOnly ? null : remoteOpId,
          remoteStartByte: postRemoteOnly ? 0 : remoteStartByte,
          remoteEndByte: postRemoteOnly ? 0 : remoteEndByte,
          remoteReplacementByteLen:
              postRemoteOnly ? 0 : remoteReplacementByteLen,
          localCursorByte: localCursorByte,
          pendingEdits: snapshot,
        );
        Map<String, Object?> resp;
        try {
          resp = await wb.executeCommand(req);
        } on Object catch (err, st) {
          debugPrint(
            '[TonaStudioCollab] Async client OT rebase RPC failed: $err\n$st',
          );
          break;
        }
        if (isDisposed) {
          return _disposedCollabRebaseResult(remoteSource, localCursorByte);
        }
        if (_parseCollabRustRebaseOutcome(resp) == null) {
          break;
        }
        final applied = _applyCollabRustRebaseOutcome(
          this,
          resp,
          expectedClearEpoch: epochAtStart,
          sentSnapshot: snapshot,
        );
        if (applied != null) {
          return applied;
        }
        if (otState.unackedLocalEdits.isEmpty) {
          break;
        }
      }
      if (otState.clearEpoch != entryClearEpoch &&
          otState.unackedLocalEdits.isNotEmpty &&
          otState.unackedLocalEdits.every(
            (PendingLocalCollabEdit e) => e.baseRevision >= remoteRevision,
          )) {
        return reconcileIncomingRemoteCollabEdit(
          remoteSource: remoteSource,
          relativePath: targetPath,
          remoteRevision: remoteRevision,
          remoteAuthorPeerId: '',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: 0,
          localCursorByte: localCursorByte,
        );
      }
    }
    return reconcileIncomingRemoteCollabEdit(
      remoteSource: remoteSource,
      relativePath: targetPath,
      remoteRevision: remoteRevision,
      remoteAuthorPeerId: remoteAuthorPeerId,
      remoteOpId: remoteOpId,
      remoteStartByte: remoteStartByte,
      remoteEndByte: remoteEndByte,
      remoteReplacementByteLen: remoteReplacementByteLen,
      localCursorByte: localCursorByte,
    );
  }

  /// Reconciles queued unacknowledged local edits and local cursor against an incoming remote edit (`M39.10`, `M40.2`).
  ClientEditRebaseResult reconcileIncomingRemoteCollabEdit({
    required String remoteSource,
    required String relativePath,
    required int remoteRevision,
    required String remoteAuthorPeerId,
    String? remoteOpId,
    required int remoteStartByte,
    required int remoteEndByte,
    required int remoteReplacementByteLen,
    required int localCursorByte,
  }) {
    final otState = _collabOtStateFor(this);
    final targetPath =
        relativePath.trim().isEmpty ? 'main.tona' : relativePath.trim();
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(
        _buildCollabRebaseClientEditsRequest(
          localPeerId: localPeerId,
          remoteSource: remoteSource,
          relativePath: targetPath,
          remoteRevision: remoteRevision,
          remoteAuthorPeerId: remoteAuthorPeerId,
          remoteOpId: remoteOpId,
          remoteStartByte: remoteStartByte,
          remoteEndByte: remoteEndByte,
          remoteReplacementByteLen: remoteReplacementByteLen,
          localCursorByte: localCursorByte,
          pendingEdits: otState.unackedLocalEdits,
        ),
      );
      final rustResult = _applyCollabRustRebaseOutcome(this, resp);
      if (rustResult != null) return rustResult;
    }
    final isLocalEcho =
        remoteAuthorPeerId.trim().isNotEmpty &&
        remoteAuthorPeerId.trim().toLowerCase() ==
            localPeerId.trim().toLowerCase();
    final cleanOpId = remoteOpId?.trim() ?? '';
    int ackedIdx = -1;
    if (isLocalEcho) {
      for (int i = 0; i < otState.unackedLocalEdits.length; i++) {
        final e = otState.unackedLocalEdits[i];
        final ep =
            e.relativePath.trim().isEmpty ? 'main.tona' : e.relativePath.trim();
        if (ep != targetPath) continue;
        if (cleanOpId.isNotEmpty) {
          if (e.opId == cleanOpId) {
            ackedIdx = i;
            break;
          }
        } else if (ackedIdx < 0) {
          ackedIdx = i;
        }
      }
    }
    final acked = <String>[];
    final nextQueue = <PendingLocalCollabEdit>[];
    var curRStart = remoteStartByte;
    var curREnd = remoteEndByte;
    final curRLen = remoteReplacementByteLen;
    var hasResidualRemote = true;
    for (int i = 0; i < otState.unackedLocalEdits.length; i++) {
      final edit = otState.unackedLocalEdits[i];
      final editPath =
          edit.relativePath.trim().isEmpty
              ? 'main.tona'
              : edit.relativePath.trim();
      if (i == ackedIdx) {
        acked.add(edit.opId);
        hasResidualRemote = false;
        continue;
      }
      if (editPath != targetPath || !hasResidualRemote) {
        nextQueue.add(
          editPath == targetPath
              ? edit.copyWith(baseRevision: remoteRevision)
              : edit,
        );
        continue;
      }
      final shifted = rebaseSpanAgainstRemoteEdit(
        localStartByte: edit.startByte,
        localEndByte: edit.endByte,
        remoteStartByte: curRStart,
        remoteEndByte: curREnd,
        remoteReplacementByteLen: curRLen,
      );
      final lStart = math.min(edit.startByte, edit.endByte);
      final lEnd = math.max(edit.startByte, edit.endByte);
      final lRepLen = utf8.encode(edit.replacementText).length;
      final lDelta = lRepLen - (lEnd - lStart);
      if (curRStart >= lEnd &&
          !(lStart == lEnd && curRStart == curREnd && lStart == curRStart)) {
        curRStart = math.max(0, curRStart + lDelta);
        curREnd = math.max(curRStart, curREnd + lDelta);
      } else if (lStart < curRStart && curREnd < lEnd) {
        hasResidualRemote = false;
      }
      nextQueue.add(
        edit.copyWith(
          baseRevision: remoteRevision,
          startByte: shifted.startByte,
          endByte: shifted.endByte,
        ),
      );
    }
    var composed = remoteSource;
    for (int i = 0; i < nextQueue.length; i++) {
      final edit = nextQueue[i];
      if ((edit.relativePath.trim().isEmpty
              ? TonaStudioController.mainWorkspaceFile
              : edit.relativePath.trim()) !=
          targetPath) {
        continue;
      }
      final bytes = utf8.encode(composed);
      final s = _snapUtf8ByteBoundary(bytes, edit.startByte);
      final e = math.max(s, _snapUtf8ByteBoundary(bytes, edit.endByte));
      composed = utf8.decode(<int>[
        ...bytes.sublist(0, s),
        ...utf8.encode(edit.replacementText),
        ...bytes.sublist(e),
      ]);
      if (s != edit.startByte || e != edit.endByte) {
        nextQueue[i] = edit.copyWith(startByte: s, endByte: e);
      }
    }
    otState.unackedLocalEdits
      ..clear()
      ..addAll(nextQueue);
    final composedBytes = utf8.encode(composed);
    final rawCursor =
        !hasResidualRemote
            ? localCursorByte
            : rebaseCursorAgainstRemoteEdit(
              cursorByte: localCursorByte,
              remoteStartByte: curRStart,
              remoteEndByte: curREnd,
              remoteReplacementByteLen: curRLen,
            );
    final rebasedCursor = _snapUtf8ByteBoundary(composedBytes, rawCursor);
    return ClientEditRebaseResult(
      rebasedCursorByte: rebasedCursor,
      composedSource: composed,
      remainingEdits: List<PendingLocalCollabEdit>.unmodifiable(nextQueue),
      ackedOpIds: List<String>.unmodifiable(acked),
    );
  }

  /// Processes a raw incoming WS JSON frame (surfacing role rejections as clean status toasts,
  /// hydrating collaborator CAS sample announcements, and forwarding `agent_stream` deltas, `M39.4`, `M39.10`).
  void handleIncomingCollabWsJson(Map<String, dynamic> payload) {
    if (payload['type'] == 'sample_cas_published') {
      final fromPeer = (payload['peer_id'] as String?)?.trim() ?? '';
      if (fromPeer.isEmpty || fromPeer != localPeerId) {
        unawaited(
          handleRemoteSampleCasPublished(Map<String, Object?>.from(payload)),
        );
      }
      return;
    }
    collab.onPermissionRejected ??= (String reason) {
      setStatusBanner(reason);
      notifyStudioChanged();
    };
    collab.onAgentStreamEvent ??= aiChat.ingestAgentStreamJson;
    collab.handleRawWsMessage(payload);
  }
}
