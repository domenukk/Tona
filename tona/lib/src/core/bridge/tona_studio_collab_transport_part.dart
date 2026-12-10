part of 'tona_studio_deeplink_jj_part.dart';

/// NTP-Synchronized vs Independent Audition Transport (`M8.4`) extension on [TonaStudioController].
extension TonaStudioCollabTransportSyncExt on TonaStudioController {
  /// Current per-peer transport synchronization mode (`FollowSessionTransport` vs `IndependentAudition`, `M8.4`).
  CollabTransportSyncMode get transportSyncMode =>
      _syncStateFor(this).transportSyncMode;

  /// Returns `true` when `Independent Audition` is active (`M8.4`).
  bool get isIndependentAudition =>
      _syncStateFor(this).transportSyncMode ==
      CollabTransportSyncMode.independentAudition;

  /// 8-sample sliding window NTP clock-offset estimator (`M8.4`).
  NtpClockOffsetEstimator get ntpClockEstimator =>
      _syncStateFor(this).ntpEstimator;

  /// Latest room [CollabTransportKeyframe] received from the session (`M8.4`).
  CollabTransportKeyframe? get lastRoomTransportKeyframe =>
      _syncStateFor(this).lastRoomKeyframe;

  /// Locally soloed tracks during `Independent Audition` (`M8.4`).
  Set<String> get localAuditionSoloTracks =>
      Set<String>.unmodifiable(_syncStateFor(this).localAuditionSoloTracks);

  /// Records a `ClockPong` sample into [ntpClockEstimator] and returns the median offset in ms (`M8.4`).
  double recordClockPongSample({
    required int t0ClientMs,
    required int serverTsMs,
    required int t1ClientMs,
  }) {
    final median = _syncStateFor(this).ntpEstimator.recordSample(
      t0ClientMs: t0ClientMs,
      serverTsMs: serverTsMs,
      t1ClientMs: t1ClientMs,
    );
    notifyStudioChanged();
    return median;
  }

  /// Switches between [CollabTransportSyncMode.followSessionTransport] and
  /// [CollabTransportSyncMode.independentAudition] (`M8.4`).
  void setCollabTransportSyncMode(
    CollabTransportSyncMode mode, {
    int? localNowMs,
  }) {
    final state = _syncStateFor(this);
    state.transportSyncMode = mode;
    collab.sendWsMessage(<String, dynamic>{
      'type': 'set_transport_sync_mode',
      'peer_id': localPeerId,
      'mode': mode.wireValue,
    });
    if (mode == CollabTransportSyncMode.followSessionTransport) {
      state.localAuditionSoloTracks.clear();
      final roomKf = state.lastRoomKeyframe;
      if (roomKf != null) {
        _applyRoomKeyframeToLocal(
          roomKf,
          _resolveKeyframeLocalNowMs(roomKf, localNowMs),
        );
      }
    }
    notifyStudioChanged();
  }

  /// Toggles 1-click `Independent Audition` mode in the top bar (`M8.4`).
  void toggleIndependentAudition({int? localNowMs}) {
    final nextMode =
        isIndependentAudition
            ? CollabTransportSyncMode.followSessionTransport
            : CollabTransportSyncMode.independentAudition;
    setCollabTransportSyncMode(nextMode, localNowMs: localNowMs);
  }

  /// Sets a local-only track solo during `Independent Audition` (`M8.4`).
  void setLocalAuditionTrackSolo(String trackId, bool solo) {
    final state = _syncStateFor(this);
    if (solo) {
      state.localAuditionSoloTracks.add(trackId);
    } else {
      state.localAuditionSoloTracks.remove(trackId);
    }
    notifyStudioChanged();
  }

  /// Triggers a local Play/Stop/Pause/Seek action at `localNowMs` (`M8.4`).
  ///
  /// - In `FollowSessionTransport` mode, updates local playback and broadcasts a
  ///   [CollabTransportKeyframe] stamped with the NTP-compensated `anchorServerMs` to all room peers.
  /// - In `IndependentAudition` mode, updates local playback only and returns `null` (never broadcasts).
  CollabTransportKeyframe? triggerSynchronizedTransport({
    required CollabTransportSyncState state,
    required double anchorBeat,
    int? localNowMs,
    double? bpmOverride,
    (double, double)? loopRegion,
  }) {
    final syncState = _syncStateFor(this);
    final nowMs = localNowMs ?? DateTime.now().millisecondsSinceEpoch;
    final effectiveBpm = bpmOverride ?? (bpm > 0.0 ? bpm : 128.0);
    if (bpmOverride != null && bpmOverride > 0.0) {
      setBpm(bpmOverride);
    }
    final clampedAnchor = math.max(0.0, anchorBeat);
    syncState.isInsideSynchronizedTransport = true;
    try {
      if (loopRegion != null && loopRegion.$2 > loopRegion.$1) {
        setLoopRegion(loopRegion.$1, loopRegion.$2 - loopRegion.$1);
        if (!transport.loopEnabled) {
          toggleLoop();
        }
      }
      seekToBeat(clampedAnchor);
      if (state == CollabTransportSyncState.playing) {
        play();
      } else if (state == CollabTransportSyncState.paused) {
        pause();
      } else {
        stop();
      }
    } finally {
      syncState.isInsideSynchronizedTransport = false;
    }

    if (syncState.transportSyncMode ==
        CollabTransportSyncMode.independentAudition) {
      notifyStudioChanged();
      return null;
    }

    final effectiveLoopRegion =
        loopRegion ??
        (transport.loopEnabled
            ? (transport.loopStartBeat, transport.loopEndBeat)
            : null);
    final anchorServerMs =
        syncState.ntpEstimator.estimatedServerTimeMs(nowMs).round();
    final keyframe = CollabTransportKeyframe(
      state: state,
      anchorBeat: clampedAnchor,
      anchorServerMs: anchorServerMs,
      bpm: effectiveBpm,
      loopRegion: effectiveLoopRegion,
      initiatedBy: localPeerId,
    );
    syncState.lastRoomKeyframe = keyframe;
    collab.sendWsMessage(<String, dynamic>{
      'type': 'broadcast_transport_keyframe',
      'keyframe': keyframe.toJson(),
    });
    notifyStudioChanged();
    return keyframe;
  }

  /// Automatically broadcasts a [CollabTransportKeyframe] when local transport
  /// (`play`, `pause`, `stop`, `seekToBeat`) is invoked while connected to a
  /// collaborative WebSocket session in `FollowSessionTransport` mode (`M8.4`).
  void maybeBroadcastLocalTransportKeyframe({
    required CollabTransportSyncState state,
    required double anchorBeat,
  }) {
    final syncState = _syncStateFor(this);
    if (!isWsSessionConnected ||
        isApplyingRemoteWsUpdate ||
        isIndependentAudition ||
        syncState.isInsideSynchronizedTransport) {
      return;
    }
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    final anchorServerMs =
        syncState.ntpEstimator.estimatedServerTimeMs(nowMs).round();
    final keyframe = CollabTransportKeyframe(
      state: state,
      anchorBeat: math.max(0.0, anchorBeat),
      anchorServerMs: anchorServerMs,
      bpm: bpm > 0.0 ? bpm : 128.0,
      loopRegion:
          transport.loopEnabled
              ? (transport.loopStartBeat, transport.loopEndBeat)
              : null,
      initiatedBy: localPeerId,
    );
    syncState.lastRoomKeyframe = keyframe;
    collab.sendWsMessage(<String, dynamic>{
      'type': 'broadcast_transport_keyframe',
      'keyframe': keyframe.toJson(),
    });
  }

  /// Handles an incoming room [CollabTransportKeyframe] at `localNowMs` (`M8.4`).
  ///
  /// Returns `true` if applied to local transport (`FollowSessionTransport`), or `false`
  /// if ignored because `IndependentAudition` is active.
  bool receiveRoomTransportKeyframe(
    CollabTransportKeyframe keyframe, {
    int? localNowMs,
  }) {
    final syncState = _syncStateFor(this);
    syncState.lastRoomKeyframe = keyframe;
    if (syncState.transportSyncMode ==
        CollabTransportSyncMode.independentAudition) {
      notifyStudioChanged();
      return false;
    }
    final nowMs = _resolveKeyframeLocalNowMs(keyframe, localNowMs);
    _applyRoomKeyframeToLocal(keyframe, nowMs);
    notifyStudioChanged();
    return true;
  }

  int _resolveKeyframeLocalNowMs(
    CollabTransportKeyframe keyframe,
    int? localNowMs,
  ) {
    final syncState = _syncStateFor(this);
    var nowMs = localNowMs ?? DateTime.now().millisecondsSinceEpoch;
    final estServerMs = syncState.ntpEstimator.estimatedServerTimeMs(nowMs);
    if (localNowMs == null &&
        keyframe.anchorServerMs > 0 &&
        (estServerMs - keyframe.anchorServerMs).abs() > 3600000) {
      nowMs =
          (keyframe.anchorServerMs - syncState.ntpEstimator.medianOffsetMs)
              .round();
    }
    return nowMs;
  }

  static const String _kLanSyncBridgePeerId = 'lan_sync_bridge';

  void _applyRoomKeyframeToLocal(
    CollabTransportKeyframe keyframe,
    int localNowMs,
  ) {
    final syncState = _syncStateFor(this);
    final compensatedBeat = keyframe.computeCompensatedBeatAt(
      localNowMs,
      syncState.ntpEstimator,
    );
    final prevRemoteFlag = syncState.isApplyingRemoteWsUpdate;
    syncState.isApplyingRemoteWsUpdate = true;
    try {
      if (keyframe.bpm > 0.0) {
        arranger.syncBpm(keyframe.bpm);
        transport.syncBpmFromRemoteKeyframe(keyframe.bpm);
        webAudio.setBpm(keyframe.bpm);
      }
      final loop = keyframe.loopRegion;
      if (loop != null && loop.$2 > loop.$1) {
        final span = (loop.$2 - loop.$1).clamp(1.0, 2048.0);
        transport.setLoopRegionLive(loop.$1, span);
        if (!transport.loopEnabled) {
          transport.toggleLoop();
        }
        webAudio.setLoop(transport.loopStartBeat, span);
      } else if (loop == null &&
          transport.loopEnabled &&
          keyframe.initiatedBy != _kLanSyncBridgePeerId) {
        transport.toggleLoop();
        webAudio.setLoop(0.0, 2048.0);
      }
      if (keyframe.state == CollabTransportSyncState.playing) {
        webAudio.resumeContext();
        seekToBeat(compensatedBeat);
        play();
      } else if (keyframe.state == CollabTransportSyncState.paused) {
        pause();
        seekToBeat(compensatedBeat);
      } else {
        stop();
        seekToBeat(compensatedBeat);
      }
    } finally {
      syncState.isApplyingRemoteWsUpdate = prevRemoteFlag;
    }
  }

  void _syncRemotePeerFramesFromPeerList(List<PeerPresence> peerList) {
    final state = _syncStateFor(this);
    final activeIds = <String>{
      for (final p in peerList)
        if (p.peerId.isNotEmpty && p.peerId != localPeerId) p.peerId,
    };
    state.presenceFramesByPeer.removeWhere(
      (String pid, _) => !activeIds.contains(pid),
    );
    for (final p in peerList) {
      if (p.peerId.isEmpty || p.peerId == localPeerId) continue;
      final existing = state.presenceFramesByPeer[p.peerId];
      state.presenceFramesByPeer[p.peerId] = EphemeralPeerPresenceFrame(
        peerId: p.peerId,
        displayName:
            p.displayName.isNotEmpty
                ? p.displayName
                : (existing?.displayName ?? 'Peer'),
        colorHex:
            p.colorHex.isNotEmpty
                ? p.colorHex
                : (existing?.colorHex ?? '#38BDF8'),
        avatarHead: existing?.avatarHead ?? '',
        cursorLine: existing?.cursorLine ?? p.resolveLineInSource(sourceCode),
        cursorCol: existing?.cursorCol ?? 1,
        selectedTrackId: p.activeInstrument ?? existing?.selectedTrackId,
        selectedClipId: existing?.selectedClipId,
        activeKnobDrag: existing?.activeKnobDrag,
      ).withLaneFocus(
        file: existing?.file,
        selectionRange: existing?.selectionRange,
        focus: existing?.focus,
      );
    }
  }

  void _applyRemoteLaneWorkspaceFiles(
    Map<String, String> filesToSync, {
    bool preserveUnackedLanes = true,
  }) {
    final prevActive = activeTrackFile;
    final prevRemote = isApplyingRemoteWsUpdate;
    final otState = _collabOtStateFor(this);
    isApplyingRemoteWsUpdate = true;
    try {
      for (final entry in filesToSync.entries) {
        if (entry.key == 'main.tona' ||
            (TonaStudioDeepLinkAndCollabSyncExt.isRedundantInlineTrackProjection(
                  sourceCode,
                  entry.key,
                ) &&
                (entry.value.trim().isEmpty ||
                    entry.value.trim() == trackFileSource(entry.key).trim()))) {
          continue;
        }
        if (preserveUnackedLanes) {
          final hasUnackedForLane = otState.unackedLocalEdits.any(
            (PendingLocalCollabEdit e) => e.relativePath.trim() == entry.key,
          );
          if (hasUnackedForLane) continue;
        }
        lastSentWsSourceByFile[entry.key] = entry.value;
        spawnTrackFile(entry.key, initialSource: entry.value);
        updateActiveFileSourceCode(
          entry.value,
          quantized: false,
          filePath: entry.key,
        );
      }
      if (activeTrackFile != prevActive) {
        spawnTrackFile(prevActive);
      }
    } finally {
      isApplyingRemoteWsUpdate = prevRemote;
    }
  }

  /// Handles incoming WebSocket or bridge [StudioBridgeEvent]s for M8.1, M8.3, M8.4, M8.9, and M13.7.
  void handleIncomingCollabBridgeEvent(StudioBridgeEvent event) {
    if (isDisposed) return;
    final state = _syncStateFor(this);
    switch (event) {
      case SessionStateBridgeEvent(:final session):
        _syncRemotePeerFramesFromPeerList(session.peers);
        for (final threadJson in session.commentThreads) {
          ingestRemoteCommentThreadJson(threadJson);
        }
        for (final msg in session.chatMessages) {
          final idx = state.chatMessages.indexWhere((m) => m.id == msg.id);
          if (idx >= 0) {
            state.chatMessages[idx] = msg;
          } else {
            state.chatMessages.add(msg);
          }
        }
        final bool hadPendingShareSeed =
            pendingShareSessionSeed?.sessionId == session.sessionHash;
        applyRemoteCollabSessionSource(session);
        if (session.files.isNotEmpty && !hadPendingShareSeed) {
          _applyRemoteLaneWorkspaceFiles(session.files);
        }
        unawaited(
          syncSessionSampleCasManifest(
            session.sampleCasRefs,
            source: session.source,
            extraSources: session.files.values,
          ),
        );
        final otState = _collabOtStateFor(this);
        final currentEpoch = collab.wsConnectionEpoch;
        if (otState.unackedLocalEdits.isNotEmpty &&
            otState.lastReplayedWsEpoch != currentEpoch) {
          otState.lastReplayedWsEpoch = currentEpoch;
          otState.inFlightOpIdByFile.clear();
          final pendingFiles = <String>{
            for (final e in otState.unackedLocalEdits)
              e.relativePath.trim().isEmpty
                  ? 'main.tona'
                  : e.relativePath.trim(),
          };
          for (final file in pendingFiles) {
            _flushNextInFlightCollabEdit(file);
          }
        }
        notifyStudioChanged();
      case PeerPresenceUpdatedBridgeEvent(:final peers):
        _syncRemotePeerFramesFromPeerList(peers);
        notifyStudioChanged();
      case EditAppliedBridgeEvent():
        final relPath =
            event.relativePath.trim().isEmpty
                ? 'main.tona'
                : event.relativePath.trim();
        final otState = _collabOtStateFor(this);
        final hasUnacked = otState.unackedLocalEdits.any(
          (PendingLocalCollabEdit e) =>
              (e.relativePath.trim().isEmpty
                  ? 'main.tona'
                  : e.relativePath.trim()) ==
              relPath,
        );
        final hasInFlightWebMutation = hasInFlightBridgeMutation;
        if ((hasUnacked ||
                hasInFlightWebMutation ||
                otState.inFlightWebReconciles > 0) &&
            webBridge != null &&
            !bridge.isNativeFfiBound) {
          otState.inFlightWebReconciles += 1;
          otState.webReconcileQueue = otState.webReconcileQueue
              .then((_) {
                if (isDisposed) return Future<void>.value();
                return _reconcileAndApplyWebEditApplied(event, relPath);
              })
              .catchError((Object err, StackTrace st) {
                debugPrint(
                  '[TonaStudioCollab] Web OT reconcile failed: $err\n$st',
                );
              })
              .whenComplete(() {
                otState.inFlightWebReconciles = math.max(
                  0,
                  otState.inFlightWebReconciles - 1,
                );
              });
          return;
        }
        var effectiveEvent = event;
        int? rebasedCursor;
        if (hasUnacked) {
          final rec = reconcileIncomingRemoteCollabEdit(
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
          rebasedCursor = rec.rebasedCursorByte;
          effectiveEvent = EditAppliedBridgeEvent(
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
        }
        if (!_handleLocalSelfEchoCollabEdit(effectiveEvent, relPath)) {
          _finalizeAppliedCollabEdit(effectiveEvent, relPath, rebasedCursor);
        }
      case CommentThreadUpdatedBridgeEvent(:final threadJson):
        ingestRemoteCommentThreadJson(threadJson);
      case ChatMessageBroadcastBridgeEvent(:final message):
        if (message.id.isNotEmpty) {
          final idx = state.chatMessages.indexWhere((m) => m.id == message.id);
          if (idx >= 0) {
            state.chatMessages[idx] = message;
          } else {
            state.chatMessages.add(message);
          }
          notifyStudioChanged();
        }
      case PresenceFrameBroadcastBridgeEvent(:final frameJson):
        final rawPeers = frameJson['peers'];
        if (rawPeers is List<dynamic>) {
          final parsedPeers = rawPeers
              .whereType<Map<String, dynamic>>()
              .map(PeerPresence.fromJson)
              .toList(growable: false);
          _syncRemotePeerFramesFromPeerList(parsedPeers);
        }
        final rawSlidies = frameJson['slider_slidies'];
        if (rawSlidies is List<dynamic>) {
          for (final item in rawSlidies.whereType<Map<String, dynamic>>()) {
            sendWsMessageForTesting(<String, dynamic>{
              'type': 'slider_slidie_updated',
              ...item,
            });
          }
        }
        final frame = EphemeralPeerPresenceFrameLaneExt.fromWireJson(frameJson);
        if (frame.peerId.isNotEmpty && frame.peerId != localPeerId) {
          ingestRemotePresenceFrame(frame);
        } else {
          notifyStudioChanged();
        }
      case SliderSlidieUpdatedBridgeEvent(
        :final peerId,
        :final paramName,
        :final value,
        :final unit,
      ):
        final cleanParam = paramName.trim();
        final lowerParam = cleanParam.toLowerCase();
        final lowerUnit = unit.trim().toLowerCase();
        final resolved = _resolveRemoteSlidieTarget(peerId, cleanParam);
        final genTarget = resolveGeneratorNodeTargetForTrack(
          resolved.targetNode,
          rawParamName: cleanParam,
          preferSrcWhenFxChained: true,
        );
        final leafLower = resolved.leafParam.toLowerCase();
        final isFreqParam =
            lowerParam.contains(StudioParamKeys.cutoff) ||
            leafLower == 'freq' ||
            leafLower == 'frequency' ||
            leafLower == 'hpf' ||
            leafLower == 'lpf';
        if (lowerParam == StudioParamKeys.bpm || lowerParam == 'tempo') {
          final bpm =
              (lowerUnit != StudioParamKeys.bpm && value >= 0.0 && value <= 1.0)
                  ? (StudioParamBounds.minBpm +
                      value *
                          (StudioParamBounds.maxBpm - StudioParamBounds.minBpm))
                  : value.clamp(
                    StudioParamBounds.minBpm,
                    StudioParamBounds.maxBpm,
                  );
          transport.setBpmLive(bpm);
          webAudio.setBpm(bpm);
        } else if (lowerParam == StudioParamKeys.volumeDb ||
            lowerParam == StudioParamKeys.gainDb ||
            lowerParam.endsWith('.${StudioParamKeys.volumeDb}') ||
            lowerParam.endsWith('.${StudioParamKeys.gainDb}')) {
          final db =
              (lowerUnit != 'db' && value >= 0.0 && value <= 1.0)
                  ? (StudioParamBounds.muteFloorDb +
                      value *
                          (StudioParamBounds.maxFaderDb -
                              StudioParamBounds.muteFloorDb))
                  : value.clamp(
                    StudioParamBounds.muteFloorDb,
                    StudioParamBounds.maxFaderDb,
                  );
          if (StudioNodeKeys.isMasterNode(resolved.targetNode)) {
            mixer.setMasterVolumeDbLive(db);
          } else {
            mixer.updateTrackVolumeLive(resolved.targetNode, db);
          }
          setLiveNodeParameter(
            resolved.targetNode,
            StudioParamKeys.volumeDb,
            db,
          );
        } else if (lowerParam == StudioParamKeys.pan ||
            lowerParam.endsWith('.${StudioParamKeys.pan}')) {
          final pan = value.clamp(
            StudioParamBounds.minPan,
            StudioParamBounds.maxPan,
          );
          mixer.updateTrackPanLive(resolved.targetNode, pan);
          setLiveNodeParameter(resolved.targetNode, StudioParamKeys.pan, pan);
        } else if (isFreqParam) {
          final hz = mapNormalizedCollabFrequencyHz(value, rawUnit: unit);
          final dspParam =
              lowerParam.contains(StudioParamKeys.cutoff)
                  ? StudioParamKeys.cutoff
                  : resolved.leafParam;
          if (resolved.shouldUpdateActiveDeviceChain &&
              dspParam == StudioParamKeys.cutoff) {
            deviceChain.updateActiveTrackFilterCutoffHzLive(hz);
            webAudio.setFilterCutoff(hz);
          }
          setLiveNodeParameter(genTarget, dspParam, hz);
        } else if (lowerParam.contains(StudioParamKeys.resonance) ||
            leafLower == 'res') {
          final res = value.clamp(
            StudioParamBounds.minUnit,
            StudioParamBounds.maxUnit,
          );
          if (resolved.shouldUpdateActiveDeviceChain) {
            deviceChain.updateActiveDeviceResonanceLive(res);
            webAudio.setResonance(res * 10.0);
          }
          setLiveNodeParameter(genTarget, StudioParamKeys.resonance, res);
        } else if (lowerParam.contains(StudioParamKeys.drive)) {
          final drv = value.clamp(
            StudioParamBounds.minUnit,
            StudioParamBounds.maxUnit,
          );
          if (resolved.shouldUpdateActiveDeviceChain) {
            deviceChain.updateActiveDeviceDriveLive(drv);
          }
          setLiveNodeParameter(genTarget, StudioParamKeys.drive, drv);
        } else if (lowerParam == StudioParamKeys.mix ||
            lowerParam == 'reverb_mix' ||
            lowerParam.endsWith('.${StudioParamKeys.mix}') ||
            lowerParam.endsWith('.reverb_mix')) {
          final mix = value.clamp(
            StudioParamBounds.minUnit,
            StudioParamBounds.maxUnit,
          );
          if (resolved.shouldUpdateActiveDeviceChain) {
            deviceChain.updateActiveDeviceReverbMixLive(mix);
          }
          setLiveNodeParameter(resolved.targetNode, StudioParamKeys.mix, mix);
        } else {
          setLiveNodeParameter(genTarget, resolved.leafParam, value);
        }
        final formattedReadout = formatCollabSlidieValue(
          cleanParam,
          value,
          rawUnit: unit,
        );
        recordFormattedSlidieBanner('$cleanParam = $formattedReadout');
        notifyStudioChanged();
      case SampleCasPublishedBridgeEvent(
        :final peerId,
        :final logicalPath,
        :final sha256Hex,
      ):
        if (logicalPath.isNotEmpty && sha256Hex.isNotEmpty) {
          registerCollabSampleCasRef(logicalPath, sha256Hex);
          if (peerId != localPeerId) {
            unawaited(
              fetchAndHydrateCollabSampleAsset(
                logicalPath: logicalPath,
                sha256Hex: sha256Hex,
              ),
            );
          }
        }
      case TransportUpdatedBridgeEvent(
        :final currentBeat,
        :final activeSection,
        :final triggeredBy,
      ):
        if (triggeredBy != localPeerId &&
            state.transportSyncMode ==
                CollabTransportSyncMode.followSessionTransport) {
          final prev = state.isApplyingRemoteWsUpdate;
          state.isApplyingRemoteWsUpdate = true;
          try {
            if (activeSection != null && activeSection.trim().isNotEmpty) {
              jumpToSection(activeSection);
            } else {
              seekToBeat(currentBeat);
            }
          } finally {
            state.isApplyingRemoteWsUpdate = prev;
          }
        }
      case SectionMorphStartedBridgeEvent(
        :final sectionName,
        :final triggeredBy,
      ):
        if (triggeredBy != localPeerId &&
            sectionName.trim().isNotEmpty &&
            state.transportSyncMode ==
                CollabTransportSyncMode.followSessionTransport) {
          final prev = state.isApplyingRemoteWsUpdate;
          state.isApplyingRemoteWsUpdate = true;
          try {
            morphToSection(sectionName);
          } finally {
            state.isApplyingRemoteWsUpdate = prev;
          }
        }
      case ClockPongBridgeEvent(
        :final t0ClientMs,
        :final serverTsMs,
        :final t1ClientMs,
      ):
        recordClockPongSample(
          t0ClientMs: t0ClientMs,
          serverTsMs: serverTsMs,
          t1ClientMs: t1ClientMs,
        );
      case TransportKeyframeBroadcastBridgeEvent(:final keyframeJson):
        final keyframe = CollabTransportKeyframe.fromJson(keyframeJson);
        if (keyframe.initiatedBy != localPeerId) {
          receiveRoomTransportKeyframe(keyframe);
        }
      case TransportSyncModeUpdatedBridgeEvent(:final peerId, :final mode):
        if (peerId == localPeerId) {
          state.transportSyncMode = CollabTransportSyncMode.fromWire(mode);
          notifyStudioChanged();
        }
      case PunchInFxUpdatedBridgeEvent(
        :final fx,
        :final active,
        :final intensity,
        :final triggeredBy,
      ):
        if (triggeredBy != localPeerId) {
          live.triggerPunchInFx(fx, active: active, intensity: intensity);
          webAudio.setPunchInFx(
            fx.wireValue,
            active: active,
            intensity: intensity,
          );
          notifyStudioChanged();
        }
      case BridgeErrorEvent(:final message):
        final lower = message.toLowerCase();
        if (lower.contains('permission') ||
            lower.contains('viewer') ||
            lower.contains('read-only') ||
            lower.contains('locked') ||
            lower.contains('capability')) {
          clearUnackedLocalCollabEdits();
          collab.recordPermissionRejection(message);
          setStatusBanner(message);
          final lastGood = _syncStateFor(this).lastSentWsSource;
          if (lastGood != null &&
              lastGood.isNotEmpty &&
              lastGood != sourceCode) {
            isApplyingRemoteWsUpdate = true;
            try {
              loadScript(lastGood, quantized: false);
            } finally {
              isApplyingRemoteWsUpdate = false;
            }
          }
          notifyStudioChanged();
        } else if (lower.contains('surgical') ||
            lower.contains('out of bounds') ||
            lower.contains('char boundary') ||
            lower.contains('overlaps') ||
            lower.contains('revision')) {
          clearUnackedLocalCollabEdits();
          debugPrint(
            '[TonaStudioCollab] Cleared rejected pending edits and requesting resync: $message',
          );
          if (isWsSessionConnected) {
            collab.sendWsMessage(<String, dynamic>{
              'type': 'join',
              'session_id': activeSessionId,
              'peer_id': localPeerId,
              'client_id': localPeerId,
              'display_name': localDisplayName,
              'color_hex': localColorHex,
            });
          }
        }
      default:
        break;
    }
  }

  bool _handleLocalSelfEchoCollabEdit(
    EditAppliedBridgeEvent effectiveEvent,
    String relPath,
  ) {
    final isLocalSelfEcho =
        effectiveEvent.authorPeerId.trim().isNotEmpty &&
        effectiveEvent.authorPeerId.trim().toLowerCase() ==
            localPeerId.trim().toLowerCase();
    if (!isLocalSelfEcho) return false;
    if (effectiveEvent.revision > 1) {
      clearPendingShareSessionSeed();
    }
    final prevLastSent =
        lastSentWsSourceByFile[relPath] ??
        ((relPath == 'main.tona' || relPath == 'main.vs')
            ? _syncStateFor(this).lastSentWsSource
            : null);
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
    lastSentWsSourceByFile[relPath] = effectiveEvent.source;
    if (relPath == 'main.tona' || relPath == 'main.vs') {
      _syncStateFor(this).lastSentWsSource = effectiveEvent.source;
    }
    final hasRemainingForFile = _collabOtStateFor(this).unackedLocalEdits.any(
      (PendingLocalCollabEdit e) =>
          (e.relativePath.trim().isEmpty
              ? 'main.tona'
              : e.relativePath.trim()) ==
          relPath,
    );
    final currentLocal =
        (relPath == 'main.tona' || relPath == 'main.vs')
            ? sourceCode
            : (trackFileSources[relPath] ?? '');
    final hasDirtyUnsentLocal =
        prevLastSent != null && currentLocal != prevLastSent;
    if (!hasRemainingForFile &&
        currentLocal.isNotEmpty &&
        currentLocal != effectiveEvent.source) {
      if (hasDirtyUnsentLocal) {
        submitLocalCollabEditWithOt(
          oldSource: effectiveEvent.source,
          newSource: currentLocal,
          relativePath: relPath,
          baseRevision: effectiveEvent.revision,
        );
      } else if (relPath == 'main.tona' || relPath == 'main.vs') {
        applyRemoteCollabEditApplied(effectiveEvent);
      } else {
        _applyRemoteLaneWorkspaceFiles(<String, String>{
          relPath: effectiveEvent.source,
        });
      }
    } else {
      _flushNextInFlightCollabEdit(relPath);
    }
    notifyStudioChanged();
    return true;
  }

  ({String targetNode, String leafParam, bool shouldUpdateActiveDeviceChain})
  _resolveRemoteSlidieTarget(String peerId, String rawParamName) {
    final peerFrame = _syncStateFor(this).presenceFramesByPeer[peerId];
    final frameTrack =
        peerFrame?.activeKnobDrag?.trackId.trim() ??
        peerFrame?.selectedTrackId?.trim();
    return resolveRemoteSlidieTarget(
      peerId: peerId,
      rawParamName: rawParamName,
      presenceTrackHint: frameTrack,
    );
  }
}
