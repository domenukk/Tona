part of 'tona_studio_controller.dart';

typedef ClientCommandUndo = StudioCommandUndo;
typedef ClientCommandRedo = StudioCommandRedo;
typedef StudioArrangementClip = ArrangementClipBlock;

class _TakeRecordingControlState {
  bool isRecording = false;
  bool inputMonitoringEnabled = false;
  int countInBars = 0;
  bool autoPunchEnabled = false;
  double latencyCompOffsetMs = 0.0;
  String? inputDeviceId;
}

final Expando<_TakeRecordingControlState> _takeRecControlExpando =
    Expando<_TakeRecordingControlState>('TonaTakeRecordingControlState');

extension StudioArrangementClipBarExt on ArrangementClipBlock {
  double get startBar => startBeat / TonaStudioController.beatsPerBar;
  double get lengthBars => durationBeats / TonaStudioController.beatsPerBar;
  double get endBar =>
      (startBeat + durationBeats) / TonaStudioController.beatsPerBar;
}

extension TonaStudioControllerIoDelegates on TonaStudioController {
  // Live View Model & Session Launcher Delegates (`M39.7`)
  bool get sessionMatrixMode => live.sessionMatrixMode;
  Map<int, String> get sceneFollowActions => live.sceneFollowActions;
  bool get hasSessionOverrides => live.hasSessionOverrides;
  bool get sessionRecordArmed => live.sessionRecordArmed;
  List<LiveSessionRecordedSpan> get recordedSessionSpans =>
      live.recordedSessionSpans;
  LiveTrackSessionState trackSessionState(String trackId) =>
      live.trackSessionState(trackId);
  Set<PunchInFxKind> get activePunchInPads => live.activePunchInPads;
  double get punchInIntensity => live.punchInIntensity;
  Offset get xyMorphPadPosition => live.xyMorphPadPosition;
  Offset get lastHeldXyMorphPosition => live.lastHeldXyMorphPosition;
  bool get xyMorphPadHeld => live.xyMorphPadHeld;
  bool get xyMorphRecordArmed => live.xyMorphRecordArmed;
  void toggleArrangementSessionMode() => live.toggleArrangementSessionMode();
  void reorderSections({required int fromIdx, required int toIdx}) =>
      live.reorderSections(fromIdx: fromIdx, toIdx: toIdx);
  void resizeSection({
    required int sectionIdx,
    double? newLengthBars,
    double? newDurationBeats,
  }) => live.resizeSection(
    sectionIdx: sectionIdx,
    newLengthBars: newLengthBars,
    newDurationBeats: newDurationBeats,
  );
  void duplicateSection({required int sectionIdx, required String newName}) =>
      live.duplicateSection(sectionIdx: sectionIdx, newName: newName);
  double get _liveCurrentBeat => math.max(
    transport.playheadBeat,
    math.max(telemetryNotifier.value.currentBeat, _telemetry.currentBeat),
  );

  String _resolveLiveTrack(String t) {
    final strips = arrangementTrackStrips;
    final parsedIdx = int.tryParse(t);
    return (parsedIdx != null && parsedIdx > 0 && parsedIdx <= strips.length)
        ? strips[parsedIdx - 1].trackId
        : t;
  }

  void _syncSectionSelectionAndSeek(
    String rawSectionName, {
    bool seekTransport = true,
  }) {
    final clean = rawSectionName.replaceFirst('#', '').trim();
    if (clean.isEmpty) return;
    final sec =
        _lens.sections
            .where(
              (s) =>
                  s.name.replaceFirst('#', '').toLowerCase() ==
                  clean.toLowerCase(),
            )
            .firstOrNull;
    final targetBeat =
        seekTransport && sec != null ? sec.startBeat : _telemetry.currentBeat;
    _telemetry = _telemetry.copyWith(
      activeSection: clean,
      currentBeat: targetBeat,
    );
    telemetryNotifier.value = _telemetry;
    if (seekTransport && sec != null) {
      _anchorBeat = sec.startBeat;
      _totalRealtimeMicros = 0;
      transport.seekToBeat(sec.startBeat);
      _webAudio.seekToBeat(sec.startBeat);
    }
    final targetTrack =
        _selectedInstrumentId ??
        (_lens.instruments.isNotEmpty
            ? _lens.instruments.first.instrumentId
            : null);
    if (targetTrack != null && targetTrack.isNotEmpty) {
      _syncDetailEditorForTrack(targetTrack, sectionName: clean);
      _syncClipSelectionForTrackAndSection(targetTrack, clean);
    }
    if (sec != null && sec.statementSpan.line >= 1) {
      final lowerTag = '#${clean.toLowerCase()}';
      if (_activeTrackFile != TonaStudioController.mainWorkspaceFile &&
          !activeFileSourceCode.toLowerCase().contains(lowerTag)) {
        selectTrackFile(
          TonaStudioController.mainWorkspaceFile,
          syncTrackSelection: false,
        );
      }
      focusScriptAtLineAndBroadcast(
        sec.statementSpan.line,
        trackId: targetTrack,
      );
    } else {
      notifyStudioChanged();
    }
  }

  StudioWorkbenchTab _resolveFallbackWorkbenchTabForTrack(String id) {
    final rawMod =
        _lens.instruments
            .where((i) => i.instrumentId == id)
            .firstOrNull
            ?.moduleType ??
        id;
    final mod = rawMod.toLowerCase();
    final lowerId = id.toLowerCase();
    final isClapPlugin =
        rawMod == 'Clap' ||
        rawMod == 'ClapPlugin' ||
        mod.contains('tonarack_clap') ||
        mod.contains('clap_plugin') ||
        mod.contains('clapplugin') ||
        mod.contains('.clap') ||
        lowerId.contains('tonarack_clap') ||
        lowerId.contains('clap_plugin') ||
        lowerId.contains('clapplugin');
    const exactDrumMods = <String>{
      'tom',
      'rim',
      'rimshot',
      'cowbell',
      'shaker',
      'crash',
      'ride',
      'clapsynth',
    };
    const exactAudioMods = <String>{'audio', 'audiotrack', 'audioclip'};
    final isDrumMod =
        mod.contains('drum') ||
        mod.contains('kick') ||
        mod.contains('snare') ||
        mod.contains('hat') ||
        exactDrumMods.contains(mod) ||
        (!isClapPlugin && lowerId.contains('clap'));
    if (isDrumMod) return StudioWorkbenchTab.drumMatrix;
    final isAudioOrSampleMod =
        mod.contains('sample') ||
        mod.contains('chop') ||
        exactAudioMods.contains(mod) ||
        mod.startsWith('audio(');
    return isAudioOrSampleMod
        ? StudioWorkbenchTab.samplerChops
        : StudioWorkbenchTab.pianoRoll;
  }

  void jumpToSection(String s, {double quantizedBeats = 0.0}) {
    live.jumpToSection(s, quantizedBeats: quantizedBeats);
    _syncSectionSelectionAndSeek(s);
  }

  void morphToSection(
    String s, {
    double morphBars = 4.0,
    double quantizedBeats = 4.0,
  }) {
    live.morphToSection(
      s,
      morphBars: morphBars,
      quantizedBeats: quantizedBeats,
    );
    _syncSectionSelectionAndSeek(s, seekTransport: false);
  }

  void setLiveQuantizeDivision(String label, double beats) =>
      live.setQuantizeDivision(label);

  void setSceneFollowAction(int idx, String actionLabel, {int repeats = 1}) {
    final secName =
        (idx >= 0 && idx < _lens.sections.length)
            ? _lens.sections[idx].name
            : null;
    live.setSceneFollowAction(
      idx,
      actionLabel,
      sectionName: secName,
      repeats: repeats,
    );
    notifyStudioChanged();
  }

  void _restoreTrackLiveMuteFromStrip(String trackId) {
    final strips = arrangementTrackStrips;
    final anySolo = strips.any((ArrangementTrackStrip s) => s.isSoloed);
    final strip =
        strips
            .where((ArrangementTrackStrip s) => s.trackId == trackId)
            .firstOrNull;
    final effectiveMuted =
        (strip?.isMuted ?? false) || (anySolo && !(strip?.isSoloed ?? false));
    setLiveNodeParameter(trackId, 'muted', effectiveMuted ? 1.0 : 0.0);
  }

  void launchScene(int idx, {bool now = false}) {
    final strips = arrangementTrackStrips;
    final secName =
        (idx >= 0 && idx < _lens.sections.length)
            ? _lens.sections[idx].name
            : null;
    live.launchScene(
      idx,
      sectionName: secName,
      trackIds: strips.map((s) => s.trackId),
      currentBeat: _liveCurrentBeat,
      now: now,
    );
    for (final strip in strips) {
      _restoreTrackLiveMuteFromStrip(strip.trackId);
    }
    if (secName != null) {
      _syncSectionSelectionAndSeek(secName, seekTransport: now);
    }
  }

  void launchClipSlot(String t, int idx, {bool now = false}) {
    final resolvedTrack = _resolveLiveTrack(t);
    final secName =
        (idx >= 0 && idx < _lens.sections.length)
            ? _lens.sections[idx].name
            : _telemetry.activeSection;
    live.launchClipSlot(
      resolvedTrack,
      idx,
      sectionName: secName,
      currentBeat: _liveCurrentBeat,
      now: now,
    );
    if (resolvedTrack.isNotEmpty) {
      _restoreTrackLiveMuteFromStrip(resolvedTrack);
      _selectedInstrumentId = resolvedTrack;
      _syncDetailEditorForTrack(
        resolvedTrack,
        sectionName: secName,
        switchTabOnClipSelect: true,
      );
      _syncClipSelectionForTrackAndSection(resolvedTrack, secName);
      notifyStudioChanged();
    }
  }

  void stopClipTrack(String t, {bool now = false}) {
    live.stopClipTrack(
      _resolveLiveTrack(t),
      currentBeat: _liveCurrentBeat,
      now: now,
    );
    notifyStudioChanged();
  }

  void backToArrangement({bool now = true}) {
    live.backToArrangement(currentBeat: _liveCurrentBeat, now: now);
    for (final strip in arrangementTrackStrips) {
      _restoreTrackLiveMuteFromStrip(strip.trackId);
    }
    notifyStudioChanged();
  }

  void setSessionRecordArmed(bool armed) {
    if (armed) {
      live.setSessionRecordArmed(true, currentBeat: _liveCurrentBeat);
      if (_webAudio.usesLookaheadScheduler) {
        unawaited(_webAudio.setSessionRecordingArmed(true));
      } else if (bridge.isNativeFfiBound) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_session_recording_armed',
          'armed': true,
          'current_beat': _liveCurrentBeat,
          'commit_spans': false,
        });
      }
      notifyStudioChanged();
    } else {
      unawaited(stopSessionRecordingAndCommit());
    }
  }

  void toggleSessionRecording() => setSessionRecordArmed(!sessionRecordArmed);

  Future<void> stopSessionRecordingAndCommit() async {
    final localSpans = live.stopSessionRecordingAndCollectSpans(
      endBeat: _liveCurrentBeat,
      loopLengthBeats: _telemetry.loopLengthBeats,
    );
    List<Map<String, Object?>> resolvedSpans = const <Map<String, Object?>>[];
    if (_webAudio.usesLookaheadScheduler) {
      final rawJson = await _webAudio.setSessionRecordingArmed(false);
      if (rawJson != null && rawJson.isNotEmpty) {
        try {
          final decoded = jsonDecode(rawJson);
          if (decoded is List<Object?>) {
            resolvedSpans = decoded
                .whereType<Map<Object?, Object?>>()
                .map(
                  (Map<Object?, Object?> item) => <String, Object?>{
                    for (final e in item.entries) e.key.toString(): e.value,
                  },
                )
                .toList(growable: false);
          }
        } on Object catch (err) {
          debugPrint(
            '[stopSessionRecordingAndCommit] Invalid recordedSpansJson: $err',
          );
        }
      }
    } else if (bridge.isNativeFfiBound) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'set_session_recording_armed',
        'armed': false,
        'current_beat': _liveCurrentBeat,
        'commit_spans': localSpans.isEmpty,
      });
    }
    if (resolvedSpans.isEmpty && localSpans.isNotEmpty) {
      resolvedSpans = localSpans.map((s) => s.toJson()).toList(growable: false);
    }
    if (resolvedSpans.isEmpty) {
      notifyStudioChanged();
      return;
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'commit_session_recording',
      'spans': resolvedSpans,
    });
    notifyStudioChanged();
  }

  void triggerPunchInFx(
    PunchInFxKind fx, {
    bool momentary = false,
    bool? active,
    double intensity = 0.85,
  }) {
    live.triggerPunchInFx(
      fx,
      momentary: momentary,
      active: active,
      intensity: intensity,
    );
    final isNowActive = live.activePunchInPads.contains(fx);
    _webAudio.setPunchInFx(
      fx.wireValue,
      active: isNowActive,
      intensity: live.punchInIntensity,
    );
    if (isWsSessionConnected) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'punch_in_fx',
        'peer_id': localPeerId,
        'fx': fx.wireValue,
        'fx_kind': fx.wireValue,
        'active': isNowActive,
        'intensity': live.punchInIntensity,
      });
    }
  }

  void bakePunchInFx(
    PunchInFxKind fx, {
    String? targetId,
    int? sectionIdx,
    double? liveBeat,
    double durationBeats = 2.0,
  }) {
    final beat = liveBeat ?? _liveCurrentBeat;
    live.bakePunchInFx(
      fx,
      targetId: targetId,
      sectionIdx: sectionIdx,
      liveBeat: beat,
      durationBeats: durationBeats,
    );
    notifyStudioChanged();
  }

  void setPunchInIntensity(double val) {
    live.setPunchInIntensity(val);
    for (final fx in live.activePunchInPads) {
      _webAudio.setPunchInFx(
        fx.wireValue,
        active: true,
        intensity: live.punchInIntensity,
      );
    }
  }

  void clearActivePunchInFx() {
    for (final fx in live.activePunchInPads.toList()) {
      _webAudio.setPunchInFx(
        fx.wireValue,
        active: false,
        intensity: live.punchInIntensity,
      );
      if (isWsSessionConnected) {
        collab.sendWsMessage(<String, dynamic>{
          'type': 'punch_in_fx',
          'peer_id': localPeerId,
          'fx': fx.wireValue,
          'fx_kind': fx.wireValue,
          'active': false,
          'intensity': 0.0,
        });
      }
    }
    live.clearActivePunchInFx();
  }

  void togglePunchInPad(PunchInFxKind fx) => triggerPunchInFx(
    fx,
    active: !live.activePunchInPads.contains(fx),
    intensity: live.punchInIntensity,
  );
  void armXyMorphRecording() => setXyMorphRecordArmed(true);
  void disarmXyMorphRecording() => setXyMorphRecordArmed(false);
  void setXyMorphRecordArmed(bool armed) => live.setXyMorphRecordArmed(armed);
  void updateXyMorphPosition(Offset pos) => live.updateXyMorphPosition(pos);

  void updateXyMorphPadPosition(Offset pos, {bool isHeld = true}) {
    live.updateXyMorphPadPosition(pos, isHeld: isHeld);
    if (isHeld) {
      updateActiveTrackFilterCutoffHzLive(
        20.0 * math.pow(1000.0, pos.dx.clamp(0.0, 1.0)).toDouble(),
      );
      updateActiveDeviceResonanceLive(pos.dy.clamp(0.0, 1.0));
    }
  }

  void releaseXyMorphPad() {
    final inst =
        selectedInstrumentId ??
        (_lens.instruments.isNotEmpty
            ? _lens.instruments.first.instrumentId
            : arrangementTrackStrips.firstOrNull?.trackId);
    if (live.xyMorphRecordArmed) {
      final pos = live.lastHeldXyMorphPosition;
      if (inst != null && inst.isNotEmpty) {
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'commit_xy_morph_pad',
          'track_id': inst,
          'x': pos.dx,
          'y': pos.dy,
          'return_ms': 100,
        });
      }
    } else {
      updateActiveTrackFilterCutoffHzLive(
        20.0 * math.pow(1000.0, 0.5).toDouble(),
      );
      updateActiveDeviceResonanceLive(0.5);
    }
    live.releaseXyMorphPad();
  }

  // AI Chat View Model Delegates
  bool get coProducerDrawerOpen => aiChat.coProducerDrawerOpen;
  void toggleCoProducerDrawer() => aiChat.toggleCoProducerDrawer();
  bool get agentBusy => aiChat.agentBusy;
  bool get isAgentGenerating => aiChat.isAgentGenerating;
  List<AgentChatTurn> get agentHistory => aiChat.agentHistory;
  void setAgentBusy(bool busy) => aiChat.setAgentBusy(busy);
  void cancelActiveAgentTurn() => aiChat.cancelActiveAgentTurn();
  void runCoProducerAgent(String prompt) {
    aiChat.setAgentBusy(true);
    _recordStudioEvent(<String, dynamic>{
      'event_kind': 'run_co_producer_agent',
      'prompt': prompt,
      'mode': agentTaskMode.wireValue,
    });
    unawaited(submitAgentPromptVerified(prompt));
  }

  List<AgentChatTurn> get chatHistory => aiChat.chatHistory;
  AgentTaskMode get agentTaskMode => aiChat.agentTaskMode;
  bool get isAgentBusy => aiChat.isAgentBusy;
  AgentChatTurn? get currentAgentTurn => aiChat.currentAgentTurn;
  void setAgentTaskMode(AgentTaskMode mode) {
    aiChat.setAgentTaskMode(mode);
  }

  void cycleAgentTaskMode() {
    aiChat.cycleAgentTaskMode();
  }

  void submitAgentPrompt(String prompt) => runCoProducerAgent(prompt);
  void applyAgentProposedCode() {
    final code = aiChat.currentAgentTurn?.proposedCode;
    if (code != null) {
      loadScript(code, quantized: true);
    }
  }

  void cancelAgentTask() => aiChat.cancelAgentTask();
  void recordAgentTurn(AgentChatTurn turn) => aiChat.recordAgentTurn(turn);

  // Collab View Model Delegates
  String get sessionTitle {
    ensureSavedProjectsHydratedOnce();
    return collab.sessionTitle;
  }

  String get shareUrlFragment => collab.shareUrlFragment;
  List<PeerPresence> get peers => collab.peers;
  List<PeerPresence> get remotePeers {
    final byId = <String, PeerPresence>{
      for (final p in collab.remotePeers)
        if (p.peerId.isNotEmpty && p.peerId != localPeerId) p.peerId: p,
    };
    for (final f in remotePresenceFrames) {
      if (f.peerId.isNotEmpty && f.peerId != localPeerId) {
        byId.putIfAbsent(
          f.peerId,
          () => PeerPresence(
            peerId: f.peerId,
            displayName: f.displayName,
            colorHex: f.colorHex,
            cursorByte: 0,
            activeSection: null,
            activeInstrument: f.selectedTrackId,
            lastSeenUnixMs: 0,
          ),
        );
      }
    }
    return byId.values.toList(growable: false);
  }

  ForkOriginMetadata? get forkOriginMetadata => collab.forkOriginMetadata;
  RemixProposal createRemixProposal(String title) =>
      collab.createRemixProposal(title);
  int get localWalRevision => switch (saveState) {
    SaveStateSavedLocal(:final rev) => rev,
    SaveStateSynced(:final rev) => rev,
    SaveStateOfflinePending(:final rev) => rev,
    _ => _revision,
  };
  void toggleCalibrationTestTone() =>
      preferencesViewModel.toggleCalibrationTestTone();
  List<SessionRevisionEntry> get revisionHistory => collab.revisionHistory;
  RemotePeerEditHighlight? get lastRemoteEdit => collab.lastRemoteEdit;
  Map<String, RemoteSliderSlidieState> get remoteActiveSlidies =>
      collab.remoteActiveSlidies;
  SessionRole get activeSessionRole => collab.activeSessionRole;
  bool get isProjectOwner => collab.isProjectOwner;
  List<TimelineCommentPinData> get timelineCommentPins =>
      collab.timelineCommentPins;
  List<String> get commentPins => collab.commentPins;
  List<JjSnapshotEntry> get jjSnapshots => collab.jjSnapshots;
  List<JjOperationEntry> get jjOperationLog => collab.jjOperationLog;
  List<StudioMergeConflict> get activeMusicalConflicts =>
      collab.activeMusicalConflicts;
  String get jjWorkingCopyChangeId => collab.jjWorkingCopyChangeId;
  int get forkCount => collab.forkCount;
  int get jjOpCount => _jjOpCount;
  List<Map<String, dynamic>> get studioEventLog =>
      List<Map<String, dynamic>>.unmodifiable(_studioEventLog);
  Map<String, dynamic>? get lastSyncedJjKeyframeBundle =>
      _lastSyncedJjKeyframeBundle;
  void setIsProjectOwner(bool v) => collab.setIsProjectOwner(v);
  void setActiveSessionRole(SessionRole r) {
    collab.setActiveSessionRole(r);
  }

  void cycleActiveSessionRole() {
    collab.cycleActiveSessionRole();
  }

  void resetSessionRoleToProducer() => collab.resetSessionRoleToProducer();
  void resetSessionRoleToOwner() => collab.resetSessionRoleToOwner();
  void createOrJoinSession({String? sessionHash, String? title}) =>
      collab.createOrJoinSession(sessionHash: sessionHash, title: title);
  void connectWebSocketSession(String hash, {String? customWsBaseUrl}) =>
      collab.connectWebSocketSession(hash, customWsBaseUrl: customWsBaseUrl);
  void sendWsMessage(Map<String, dynamic> msg) => collab.sendWsMessage(msg);
  void _recordSnapshotAndBroadcast(String label) {
    _lastStatusBanner = 'Snapshot "$label" saved';
    collab.createJjSnapshot(label, currentSourceCode: _sourceCode);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      sendWsMessage(<String, dynamic>{
        'type': 'create_snapshot',
        'label': label,
        'peer_id': localPeerId,
      });
    }
  }

  Future<void> saveProject([String label = 'Project Saved']) async {
    await _autoFormatBeforeSave();
    saveStateNotifier.value = const SaveState.saving();
    _recordSnapshotAndBroadcast(label);
    final seq = ClientSeq(++_clientMutationSeq);
    if (webBridge != null) {
      webBridge!.saveProject(force: true);
      saveStateNotifier.value = SaveState.savedLocal(rev: _revision);
    } else if (bridge.isNativeFfiBound) {
      final savePath =
          bridge.storageDirPath.trim().isNotEmpty
              ? bridge.storageDirPath
              : null;
      bridge.postCommand(
        StudioCommandSaveProject(path: savePath, force: true),
        clientSeq: seq,
        baseRev: Rev(_revision),
      );
      final resp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'save_project',
        'code': _sourceCode,
        'revision': _revision,
      });
      if (resp['status'] == 'error') {
        saveStateNotifier.value = SaveState.error(
          message: (resp['message'] as String?) ?? 'Failed to save project',
          path: bridge.storageDirPath,
        );
      } else {
        final savedRev = (resp['revision'] as num?)?.toInt();
        if (savedRev != null && savedRev > _revision) {
          _revision = savedRev;
        }
        saveStateNotifier.value = SaveState.savedLocal(rev: _revision);
      }
    } else {
      final resp = await bridge.executeCommand(<String, dynamic>{
        'cmd': 'save_project',
        'code': _sourceCode,
        'revision': _revision,
      });
      if (resp['status'] == 'error') {
        saveStateNotifier.value = SaveState.error(
          message: (resp['message'] as String?) ?? 'Failed to save project',
        );
      } else {
        final savedRev = (resp['revision'] as num?)?.toInt();
        if (savedRev != null && savedRev > _revision) {
          _revision = savedRev;
        }
        saveStateNotifier.value = SaveState.savedLocal(rev: _revision);
      }
    }
    notifyStudioChanged();
  }

  void createSnapshot(String l) {
    _recordSnapshotAndBroadcast(l);
    if (webBridge != null) {
      webBridge!.saveProject(force: true);
      saveStateNotifier.value = SaveState.savedLocal(rev: _revision);
    } else if (bridge.isNativeFfiBound) {
      final savePath =
          bridge.storageDirPath.trim().isNotEmpty
              ? bridge.storageDirPath
              : null;
      bridge.postCommand(
        StudioCommandSaveProject(path: savePath, force: true),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
      _dispatchCommand(<String, dynamic>{
        'cmd': 'save_project',
        'code': _sourceCode,
        'revision': _revision,
      });
    } else {
      _dispatchCommand(<String, dynamic>{
        'cmd': 'save_project',
        'code': _sourceCode,
        'revision': _revision,
      });
      saveStateNotifier.value = SaveState.savedLocal(rev: _revision);
    }
    notifyStudioChanged();
  }

  void restoreRevision(int r) => collab.restoreRevision(r);
  bool createCommentPin(
    String t, {
    String? pinId,
    String? trackId,
    double? startBeat,
    double? endBeat,
    double? beatPosition,
    String? suggestedTonaScript,
    bool broadcastOverWs = true,
  }) {
    final ok = collab.createCommentPin(
      t,
      pinId: pinId,
      trackId: trackId,
      startBeat: startBeat,
      endBeat: endBeat,
      beatPosition: beatPosition,
      suggestedTonaScript: suggestedTonaScript,
    );
    if (ok) {
      if (broadcastOverWs &&
          isWsSessionConnected &&
          !isApplyingRemoteWsUpdate) {
        final sBeat = startBeat ?? beatPosition ?? 0.0;
        final eBeat =
            (endBeat != null && endBeat > sBeat) ? endBeat : (sBeat + 4.0);
        final resolvedPinId =
            pinId ?? 'pin_${DateTime.now().millisecondsSinceEpoch}';
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        sendWsMessage(<String, dynamic>{
          'type': 'create_comment_pin',
          'thread': <String, dynamic>{
            'id': resolvedPinId,
            'session_hash': activeSessionId,
            'author_peer_id': localPeerId,
            'author_name': localDisplayName,
            'author_color': localColorHex,
            'created_at_ms': nowMs,
            'anchor': <String, dynamic>{
              'type': 'timeline',
              'start_beat': sBeat,
              'end_beat': eBeat,
              if (trackId != null && trackId.isNotEmpty) 'track_id': trackId,
            },
            'anchor_beat': sBeat,
            'audio_preview_id': null,
            if (trackId != null && trackId.isNotEmpty) 'track_id': trackId,
            'bar_beat': sBeat,
            'status': 'open',
            'messages': <Map<String, dynamic>>[
              <String, dynamic>{
                'id': 'msg_${resolvedPinId}_0',
                'author_peer_id': localPeerId,
                'author_name': localDisplayName,
                'content_markdown': t,
                'timestamp_ms': nowMs,
                'mentioned_peer_ids': const <String>[],
              },
            ],
          },
        });
      }
    }
    return ok;
  }

  void resolveCommentPin(String id) {
    if (_activeOpenCommentPinId == id) {
      _activeOpenCommentPinId = null;
    }
    final matchingPin =
        collab.timelineCommentPins
            .where((TimelineCommentPinData p) => p.pinId == id)
            .firstOrNull;
    collab.resolveCommentPin(id);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      sendWsMessage(<String, dynamic>{
        'type': 'resolve_comment_thread',
        'thread_id': id,
        'peer_id': localPeerId,
      });
    }
    for (final thread in List<ReviewCommentThread>.from(reviewCommentThreads)) {
      if (!thread.isResolved &&
          (thread.id == id ||
              (matchingPin != null &&
                  thread.barBeat == matchingPin.startBeat &&
                  thread.messages.isNotEmpty &&
                  thread.messages.first.contentMarkdown ==
                      matchingPin.commentText))) {
        resolveReviewComment(thread.id);
      }
    }
    notifyStudioChanged();
  }

  void previewCommentPinRegion(String id) {
    final pin =
        collab.timelineCommentPins
            .where((TimelineCommentPinData p) => p.pinId == id)
            .firstOrNull;
    if (pin != null) {
      final previewStart = math.max(0.0, pin.startBeat);
      final previewLen = math.max(4.0, pin.durationBeats);
      setLoopRegion(previewStart, previewLen);
      if (!transport.loopEnabled) {
        toggleLoop();
      }
      seekToBeat(previewStart);
      if (pin.trackId.isNotEmpty &&
          pin.trackId != 'main' &&
          _lens.instruments.any((i) => i.instrumentId == pin.trackId)) {
        selectInstrument(pin.trackId);
      }
    }
    collab.previewCommentPinRegion(id);
    setHoverInfo('1-Bar Audio Preview · $id');
  }

  void applyCommentPinAgentAction(String id) {
    collab.applyCommentPinAgentAction(id);
    final pin =
        collab.timelineCommentPins.where((p) => p.pinId == id).firstOrNull;
    if (pin != null) {
      if (pin.suggestedTonaScript.trim().isNotEmpty) {
        applyCommentSuggestion(id);
      } else {
        submitAgentPromptVerified(
          '@agent Address timeline comment on track "${pin.trackId}" at beat ${pin.startBeat.toStringAsFixed(2)}: ${pin.commentText}',
        );
      }
    }
  }

  void applyCommentSuggestion(String id) {
    final pin =
        collab.timelineCommentPins
            .where((TimelineCommentPinData p) => p.pinId == id)
            .firstOrNull;
    if (pin != null && pin.suggestedTonaScript.trim().isNotEmpty) {
      updateAndEvaluate(
        _mergeCommentSuggestionIntoSource(_sourceCode, pin.suggestedTonaScript),
      );
    }
    resolveCommentPin(id);
  }

  static String _mergeCommentSuggestionIntoSource(
    String existing,
    String suggested,
  ) {
    final trimmedSuggestion = suggested.trim();
    final hasBpmHeader = trimmedSuggestion
        .split('\n')
        .map((String l) => l.trimLeft())
        .any(
          (String l) =>
              l.startsWith('bpm:') ||
              l.startsWith('bpm =') ||
              l.startsWith('bpm='),
        );
    if (existing.trim().isEmpty ||
        hasBpmHeader ||
        trimmedSuggestion.contains('song {')) {
      return suggested;
    }
    if (existing.contains(trimmedSuggestion)) return existing;
    final lines = existing.split('\n');
    for (int i = 0; i < lines.length; i++) {
      final line = lines[i].trim();
      final isSectionHeader = line.startsWith('#') && line.endsWith('{');
      if (isSectionHeader ||
          line.startsWith('mix {') ||
          line.startsWith('song {')) {
        final before = lines.sublist(0, i).join('\n').trimRight();
        final after = lines.sublist(i).join('\n');
        return '$before\n$trimmedSuggestion\n\n$after';
      }
    }
    return '${existing.trimRight()}\n$trimmedSuggestion\n';
  }

  void toggleCommentPinPopover(String id) {
    _activeOpenCommentPinId = (_activeOpenCommentPinId == id) ? null : id;
    collab.toggleCommentPinPopover(id);
    notifyStudioChanged();
  }

  /// Cleanly halts active microphone take recording, session recording, and live
  /// automation passes before switching, creating, deleting, or importing a project (`M40.8f`).
  void stopAllActiveRecordingsForProjectTransition() {
    if (_takeRecState.isRecording) {
      stopTakeRecordingOnce();
    } else {
      _webAudio.stopInputRecording(
        trackId: _resolveActiveRecordingTrackId(),
        endBeat: transport.playheadBeat,
      );
    }
    if (live.sessionRecordArmed) {
      setSessionRecordArmed(false);
    }
    if (live.xyMorphRecordArmed) {
      setXyMorphRecordArmed(false);
    }
    if (_autoState.recordMode != StudioAutomationRecordMode.read) {
      flushLiveAutomationOnTransportStop(stopBeat: transport.playheadBeat);
      _autoState.engine.clearVolatileState();
    }
    if (isPlaying) {
      stop();
    }
  }

  void undoLastOperation() {
    clipWarpControllerHooksExpando[this]?.invalidateHydration();
    if (_jjOpCount >= 2) {
      _jjRedoOpStack.add(_jjOpCount - 1);
    }
    if (arranger.hasPendingClipUndo) {
      arranger.undoLastAction();
    }
    if (bridge.isNativeFfiBound || webBridge != null) {
      // Single-step undo across Web & Native: dispatch ONLY jj_undo (never both
      // ClientCommandUndo and jj_undo) and never overwrite undone clips with stale preservedClips.
      dispatchStudioEvent(const <String, dynamic>{'event_kind': 'jj_undo'});
    } else {
      clipWarpControllerHooksExpando[this]?.clearAll();
      collab.undoLastStudioAction();
    }
    syncStoreSlicesFromCurrentState();
  }

  void undoLastStudioAction() => undoLastOperation();

  void redoLastOperation() {
    clipWarpControllerHooksExpando[this]?.invalidateHydration();
    if (arranger.hasPendingClipRedo) {
      arranger.redoLastAction();
    }
    if (bridge.isNativeFfiBound || webBridge != null) {
      // Single-step redo across Web & Native: dispatch ONLY redo (never both
      // ClientCommandRedo and redo) and never overwrite redone clips with stale preservedClips.
      dispatchStudioEvent(const <String, dynamic>{'event_kind': 'redo'});
    } else if (_jjRedoOpStack.isNotEmpty) {
      final targetOpId = _jjRedoOpStack.removeLast();
      collab.restoreStudioJjOp(targetOpId);
    }
    syncStoreSlicesFromCurrentState();
  }

  void redoLastStudioAction() => redoLastOperation();
  void restoreStudioJjOp(int opId) => collab.restoreStudioJjOp(opId);
  void createJjKeyframeSnapshot(String l) {
    _lastSyncedJjKeyframeBundle = <String, dynamic>{
      'keyframe_id': 'kf_${DateTime.now().millisecondsSinceEpoch}',
      'label': l,
      'op_count': _jjOpCount,
    };
    collab.createJjSnapshot(l, currentSourceCode: _sourceCode);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      sendWsMessage(<String, dynamic>{
        'type': 'create_snapshot',
        'label': l,
        'peer_id': localPeerId,
      });
    }
  }

  JjSnapshotEntry createJjSnapshot(String label) {
    final snap = collab.createJjSnapshot(label, currentSourceCode: _sourceCode);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      sendWsMessage(<String, dynamic>{
        'type': 'create_snapshot',
        'label': label,
        'peer_id': localPeerId,
      });
    }
    return snap;
  }

  bool checkoutJjRevision(String id) {
    final code = collab.checkoutJjRevisionWithCode(id);
    if (code != null) {
      loadScript(code, quantized: true);
    }
    return true;
  }

  void forkProjectCopyOnWrite() => collab.forkProjectCopyOnWrite();
  void registerMusicalConflict(StudioMergeConflict c) =>
      collab.registerMusicalConflict(c);
  void clearMusicalConflicts() => collab.clearMusicalConflicts();
  void auditionConflictSide(String id, {required bool useSideA}) {
    collab.auditionConflictSide(id, useSideA: useSideA);
    auditionMergeConflictSide(id, useSideA ? 'ours' : 'theirs');
  }

  void auditionMergeConflictSide(String id, String side) {
    final useSideA = side.toLowerCase() == 'ours' || side.toLowerCase() == 'a';
    final conflict =
        activeMusicalConflicts.where((c) => c.conflictId == id).firstOrNull ??
        activeMusicalConflicts.firstOrNull;
    if (conflict != null) {
      final previewCode = useSideA ? conflict.takeACode : conflict.takeBCode;
      if (previewCode.trim().isNotEmpty) {
        _webAudio.loadScript(previewCode);
      }
    }
    setHoverInfo('Auditioning conflict $id ($side)');
  }

  void resolveMusicalConflict(String id, {required bool keepSideA}) =>
      collab.resolveMusicalConflict(id, keepSideA: keepSideA);
  void resolveConflictKeepA({
    String? conflictId,
    required String trackId,
    required String takeACode,
  }) {
    if (takeACode.isNotEmpty) loadScript(takeACode, quantized: true);
    collab.resolveConflictKeepA(
      conflictId: conflictId,
      trackId: trackId,
      takeACode: takeACode,
    );
  }

  void resolveConflictKeepB({
    String? conflictId,
    required String trackId,
    required String takeBCode,
  }) {
    if (takeBCode.isNotEmpty) loadScript(takeBCode, quantized: true);
    collab.resolveConflictKeepB(
      conflictId: conflictId,
      trackId: trackId,
      takeBCode: takeBCode,
    );
  }

  void sendTimingSync() => collab.sendTimingSync();
  String trackFileSource(String path) =>
      _workspaceFileSources[path] ?? (path == 'main.tona' ? _sourceCode : '');
  void cacheWorkspaceTrackFileSource(String path, String source) {
    final clean = path.trim();
    if (clean.isEmpty || clean == 'main.tona') return;
    if (!_workspaceTrackFiles.contains(clean)) _workspaceTrackFiles.add(clean);
    _workspaceFileSources[clean] = source;
  }

  void sendWsMessageForTesting(Map<String, dynamic> rawEvent) {
    collab.handleCollabEvent(StudioBridgeEvent.fromJson(rawEvent));
    final type = rawEvent['type'] as String?;
    if (type == 'slider_slidie_updated') {
      final p = rawEvent['param_name'] ?? '';
      final v = (rawEvent['value'] as num?)?.toDouble() ?? 0.0;
      final u = rawEvent['unit'] ?? '';
      _lastStatusBanner = '$p = ${v.toStringAsFixed(1)}$u';
    } else if (type == 'timing_keyframe') {
      final b = (rawEvent['master_beat'] as num?)?.toDouble() ?? 0.0;
      final bpm = (rawEvent['bpm'] as num?)?.toDouble() ?? _telemetry.bpm;
      _telemetry = _telemetry.copyWith(currentBeat: b, bpm: bpm);
      telemetryNotifier.value = _telemetry;
    }
    notifyStudioChanged();
  }

  // Preferences View Model Delegates
  StudioPreferences get preferencesData => preferencesViewModel.preferences;

  bool isNonDocumentPreferencesResponse(
    Map<String, dynamic> request,
    Map<String, dynamic> resp,
  ) {
    if (request['cmd'] != 'dispatch_studio_event' ||
        resp['code_changed'] == true) {
      return false;
    }
    final event = request['event'];
    final kind = event is Map ? (event['event_kind'] as String? ?? '') : '';
    return kind == 'save_preferences' ||
        kind == 'configure_audio_device' ||
        kind == 'set_exclusive_audio_mode';
  }

  void forwardPreferencesUpdateCommand({String? preferencesJson}) {
    final encoded =
        (preferencesJson != null && preferencesJson.trim().isNotEmpty)
            ? preferencesJson
            : jsonEncode(preferences.toJson());
    postCommand(StudioCommandUpdatePreferences(preferencesJson: encoded));
  }
}
