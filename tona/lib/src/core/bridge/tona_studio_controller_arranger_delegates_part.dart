part of 'tona_studio_controller.dart';

extension InCodeValueLensHzExt on InCodeValueLens {
  double? get frequencyHzValue {
    final val = numericValue;
    if (val == null) return null;
    final parsedUnit = TonaUnit.parse(unit);
    if (parsedUnit == TonaUnit.khz) return val * TonaUnit.khzToHzScale;
    if (parsedUnit == TonaUnit.hz &&
        val > 0.0 &&
        val < 20.0 &&
        paramName != 'rate') {
      return val * TonaUnit.khzToHzScale;
    }
    return val;
  }
}

extension TonaStudioControllerArrangerDelegates on TonaStudioController {
  InCodeValueLens? _findTrackParamLens(
    String paramSubstring, {
    String? trackIdOverride,
  }) {
    final targetId =
        trackIdOverride ??
        _selectedInstrumentId ??
        _lens.instruments.firstOrNull?.instrumentId;
    if (targetId == null) {
      return _lens.inCodeValues
          .where((v) => v.paramName.contains(paramSubstring))
          .firstOrNull;
    }
    final inst =
        _lens.instruments.where((i) => i.instrumentId == targetId).firstOrNull;
    final chain =
        _lens.deviceChains.where((c) => c.trackName == targetId).firstOrNull;
    return _lens.inCodeValues.where((v) {
      final pLower = v.paramName.toLowerCase();
      final uLower = (v.unit ?? '').toLowerCase();
      final isPositionalCutoff =
          paramSubstring == 'cutoff' &&
          (pLower == 'lpf' ||
              pLower == 'hpf' ||
              pLower == 'filter' ||
              (pLower.startsWith('param_') && uLower.contains('hz')));
      final matchesParam =
          (paramSubstring == 'res' || paramSubstring == 'q')
              ? (pLower == paramSubstring || pLower == 'resonance')
              : pLower.contains(paramSubstring);
      if (!matchesParam && !isPositionalCutoff) return false;
      final parsedUnit = TonaUnit.parse(v.unit);
      if ((paramSubstring == 'resonance' ||
              paramSubstring == 'res' ||
              paramSubstring == 'q') &&
          ((v.numericValue ?? 0.0) < 0.0 ||
              (v.numericValue ?? 0.0) > 20.0 ||
              parsedUnit == TonaUnit.db)) {
        return false;
      }
      if (paramSubstring == 'cutoff' &&
          (v.numericValue ?? 0.0) < 20.0 &&
          parsedUnit != TonaUnit.khz) {
        return false;
      }
      if (v.ownerId == targetId) return true;
      if (inst != null) {
        if ((inst.declarationSpan.line > 0 &&
                v.span.line == inst.declarationSpan.line) ||
            (inst.declarationSpan.endByte > inst.declarationSpan.startByte &&
                v.span.startByte >= inst.declarationSpan.startByte &&
                v.span.endByte <= inst.declarationSpan.endByte)) {
          return true;
        }
        final pipe = inst.pipeSpan;
        if (pipe != null &&
            pipe.endByte > pipe.startByte &&
            v.span.startByte >= pipe.startByte &&
            v.span.endByte <= pipe.endByte) {
          return true;
        }
        if (inst.effects.any(
          (fx) =>
              (fx.hopSpan.endByte > fx.hopSpan.startByte && v.span.endByte > 0)
                  ? (v.span.startByte >= fx.hopSpan.startByte &&
                      v.span.endByte <= fx.hopSpan.endByte)
                  : ((fx.hopSpan.line > 0 && v.span.line > 0)
                      ? (v.span.line == fx.hopSpan.line)
                      : ((inst.declarationSpan.line > 0 && v.span.line > 0)
                          ? (v.span.line == inst.declarationSpan.line)
                          : (fx.effectId == v.ownerId ||
                              fx.moduleType.toLowerCase() ==
                                  v.ownerId.toLowerCase()))),
        )) {
          return true;
        }
      }
      if (chain != null && v.span.endByte > 0) {
        if (v.span.startByte >= chain.baseSpan.startByte &&
            v.span.endByte <= chain.baseSpan.endByte) {
          return true;
        }
        if (chain.devices.any(
          (d) =>
              v.span.startByte >= d.span.startByte &&
              v.span.endByte <= d.span.endByte,
        )) {
          return true;
        }
      }
      return false;
    }).lastOrNull;
  }

  InCodeValueLens? cutoffLensForTrack(String? trackId) =>
      _findTrackParamLens('cutoff', trackIdOverride: trackId);
  InCodeValueLens? get activeCutoffLens => _findTrackParamLens('cutoff');
  InCodeValueLens? get activeResonanceLens =>
      _findTrackParamLens('resonance') ??
      _findTrackParamLens('res') ??
      _findTrackParamLens('q');

  List<InCodeValueLens> get focusedInCodeValues {
    final onLine =
        _lens.inCodeValues
            .where((v) => v.span.line == _activeLineNumber)
            .toList();
    final sel = _selectedInstrumentId;
    final forTrack =
        (sel != null && sel.isNotEmpty)
            ? _lens.inCodeValues.where((v) => v.ownerId == sel).toList()
            : const <InCodeValueLens>[];
    if (onLine.isNotEmpty) {
      if (forTrack.isNotEmpty && onLine.every((v) => v.ownerId == 'global')) {
        return <InCodeValueLens>[...onLine, ...forTrack];
      }
      return onLine;
    }
    if (forTrack.isNotEmpty) return forTrack;
    return _lens.inCodeValues;
  }

  MelodicSequenceLens? get activeMelodicSequence =>
      _lens.melodicSequences.isEmpty
          ? null
          : _lens.melodicSequences[_selectedMelodicSequenceIndex.clamp(
            0,
            _lens.melodicSequences.length - 1,
          )];
  DrumPatternLens? get activeDrumPattern =>
      _lens.drumPatterns.isEmpty
          ? null
          : _lens.drumPatterns[_selectedDrumPatternIndex.clamp(
            0,
            _lens.drumPatterns.length - 1,
          )];

  void scrubInCodeValueLive(InCodeValueLens lensItem, double newValue) {
    final isKhzPassedAsHz =
        TonaUnit.parse(lensItem.unit) == TonaUnit.khz && newValue >= 20.0;
    final clamped =
        isKhzPassedAsHz
            ? newValue.clamp(20.0, 20000.0)
            : newValue.clamp(lensItem.minVal, lensItem.maxVal);
    if (lensItem.paramName == 'bpm' || lensItem.paramName == 'tempo') {
      setBpmLive(clamped);
      return;
    }
    if (lensItem.paramName == 'cutoff' ||
        lensItem.paramName.contains('cutoff')) {
      deviceChain.updateActiveTrackFilterCutoffHzLive(clamped);
    } else if (lensItem.paramName == 'resonance') {
      deviceChain.updateActiveDeviceResonanceLive(clamped);
    } else if (lensItem.paramName == 'drive') {
      deviceChain.updateActiveDeviceDriveLive(clamped);
    } else if (lensItem.paramName == 'mix') {
      deviceChain.updateActiveDeviceReverbMixLive(clamped);
    }
    setLiveNodeParameter(lensItem.ownerId, lensItem.paramName, clamped);
    if (isCollabConnected && !isApplyingRemoteWsUpdate) {
      final paramPath =
          lensItem.ownerId.isNotEmpty &&
                  lensItem.ownerId != 'global' &&
                  lensItem.ownerId != 'macro' &&
                  lensItem.ownerId != lensItem.paramName
              ? '${lensItem.ownerId}.${lensItem.paramName}'
              : lensItem.paramName;
      var shouldSendSlidie = true;
      if (isWsSessionConnected) {
        final spanRange =
            (lensItem.maxVal - lensItem.minVal).abs() > 1e-6
                ? (lensItem.maxVal - lensItem.minVal)
                : 1.0;
        shouldSendSlidie = scrubTrackDeviceKnobLive(
          trackId: lensItem.ownerId,
          deviceIdx: 0,
          paramId: lensItem.paramName,
          normalizedValue: ((clamped - lensItem.minVal) / spanRange).clamp(
            0.0,
            1.0,
          ),
          formattedValue:
              '${clamped.toStringAsFixed(clamped.truncateToDouble() == clamped ? 0 : 1)}${lensItem.unit ?? ''}',
        );
      }
      if (shouldSendSlidie) {
        sendSliderSlidie(paramPath, clamped, lensItem.unit ?? '');
      }
    }
    // Do NOT call _dispatchCommand('scrub_in_code_value') or notifyStudioChanged() during live drag!
  }

  void scrubValueAtCursor(num lineOrDelta, [num? col, double? delta]) {
    final targetLine =
        (col != null && delta != null)
            ? lineOrDelta.toInt()
            : _activeLineNumber;
    final effectiveDelta =
        (col != null && delta != null) ? delta : lineOrDelta.toDouble();
    final numericLenses =
        _lens.inCodeValues.where((v) => v.numericValue != null).toList();
    final candidates =
        numericLenses.isNotEmpty ? numericLenses : _lens.inCodeValues;
    if (candidates.isEmpty) return;
    final onLine = candidates.where((v) => v.span.line == targetLine).toList();
    final pool =
        onLine.isNotEmpty ? onLine : List<InCodeValueLens>.from(candidates);
    pool.sort(
      (a, b) => (a.span.startByte - _cursorByteOffset).abs().compareTo(
        (b.span.startByte - _cursorByteOffset).abs(),
      ),
    );
    final targetLens = pool.first;
    scrubInCodeValue(
      targetLens,
      (targetLens.numericValue ?? 0.0) + effectiveDelta,
    );
  }

  void scrubInCodeValue(Object arg1, [double? arg2, double? arg3]) {
    arranger.clearPendingClipUndo();
    if (arg1 is InCodeValueLens && arg2 != null) {
      final isKhzPassedAsHz =
          TonaUnit.parse(arg1.unit) == TonaUnit.khz && arg2 >= 20.0;
      final effectiveUnit =
          isKhzPassedAsHz
              ? (arg2 < TonaUnit.hzToKhzThreshold
                  ? TonaUnit.hz.suffix
                  : TonaUnit.khz.suffix)
              : arg1.unit;
      final clamped =
          isKhzPassedAsHz
              ? (arg2 < 1000.0
                  ? arg2.clamp(20.0, 20000.0)
                  : (arg2 / 1000.0).clamp(0.02, 20.0))
              : arg2.clamp(arg1.minVal, arg1.maxVal);
      if (_isVideoOwnerLens(arg1)) {
        _skipNextWebAudioReloadVisualOnly = true;
      } else if (_isLivePatchableNumericScrub(arg1)) {
        _skipNextWebAudioReloadIfPlaying = true;
      }
      if (arg1.paramName == 'bpm' || arg1.paramName == 'tempo') {
        transport.syncBpmFromScript(clamped);
        webAudio.setBpm(clamped);
        setLiveNodeParameter('master', 'bpm', clamped);
      } else {
        setLiveNodeParameter(
          arg1.ownerId,
          arg1.paramName,
          isKhzPassedAsHz ? arg2.clamp(20.0, 20000.0) : clamped,
        );
      }
      _dispatchCommand(<String, dynamic>{
        'cmd': 'scrub_in_code_value',
        'target_id': arg1.ownerId,
        'var_name': arg1.paramName,
        'line': arg1.span.line,
        'col': arg1.span.column,
        'start_byte': arg1.span.startByte,
        'end_byte': arg1.span.endByte,
        'new_value': clamped,
        if (effectiveUnit != null) 'unit': effectiveUnit,
      });
      notifyStudioChanged();
    } else if (arg1 is num && arg2 != null && arg3 != null) {
      scrubValueAtCursor(arg1.toInt(), arg2.toInt(), arg3);
    } else if (arg1 is num && arg2 == null && arg3 == null) {
      scrubValueAtCursor(arg1.toDouble());
    }
  }

  void selectInCodeTag(InCodeValueLens valueLens, String newTag) {
    final tagIdx =
        math.max(0, valueLens.allowedTags.indexOf(newTag)).toDouble();
    setLiveNodeParameter(valueLens.ownerId, valueLens.paramName, tagIdx);
    _dispatchCommand(<String, dynamic>{
      'cmd': 'select_in_code_tag',
      'start_byte': valueLens.span.startByte,
      'end_byte': valueLens.span.endByte,
      'new_tag': newTag,
    });
    notifyStudioChanged();
  }

  void applyCompletionItem(TouchCompletionItem item) {
    final targetSrc = activeFileSourceCode;
    final safeCursor = _cursorByteOffset.clamp(0, targetSrc.length);
    int start = safeCursor;
    while (start > 0 &&
        TonaStudioControllerDelegates._isApplyCompletionTokenChar(
          targetSrc.codeUnitAt(start - 1),
        )) {
      start--;
    }
    if (item.label.startsWith('.') &&
        item.label.length > 1 &&
        start > 0 &&
        targetSrc[start - 1] == '.') {
      start--;
    }
    final String insertText;
    if (item.kind == 'parameter') {
      final hasColonAhead =
          safeCursor < targetSrc.length && targetSrc[safeCursor] == ':';
      final hasSpaceAhead =
          safeCursor < targetSrc.length && targetSrc[safeCursor] == ' ';
      if (item.label.endsWith(':')) {
        insertText =
            hasColonAhead
                ? item.label.substring(0, item.label.length - 1)
                : (hasSpaceAhead ? item.label : '${item.label} ');
      } else {
        insertText = hasColonAhead ? item.label : '${item.label}: ';
      }
    } else {
      insertText = item.label;
    }
    final bool hadTypedPrefix = start < safeCursor;
    int replaceEnd = safeCursor;
    if (hadTypedPrefix) {
      while (replaceEnd < targetSrc.length &&
          TonaStudioControllerDelegates._isApplyCompletionTokenChar(
            targetSrc.codeUnitAt(replaceEnd),
          )) {
        replaceEnd++;
      }
    }
    final bool needsTrailingSpace =
        !hadTypedPrefix &&
        insertText.isNotEmpty &&
        TonaStudioControllerDelegates._isApplyCompletionTokenChar(
          insertText.codeUnitAt(insertText.length - 1),
        ) &&
        replaceEnd < targetSrc.length &&
        TonaStudioControllerDelegates._isApplyCompletionTokenChar(
          targetSrc.codeUnitAt(replaceEnd),
        );
    final effectiveInsert = needsTrailingSpace ? '$insertText ' : insertText;
    final updated =
        '${targetSrc.substring(0, start)}$effectiveInsert${targetSrc.substring(replaceEnd)}';
    _cursorByteOffset = start + effectiveInsert.length;
    if (_activeTrackFile == 'main.tona') {
      loadScript(updated, quantized: true);
    } else {
      updateActiveFileSourceCode(updated, quantized: true);
    }
    refreshCompletions(_cursorByteOffset);
    _recordStudioEvent(<String, dynamic>{
      'event_kind': 'apply_completion_item',
      'label': item.label,
      'kind': item.kind,
    });
  }

  void formatScript() {
    flushPendingCodeEditorSync();
    if (_activeTrackFile == TonaStudioController.mainWorkspaceFile &&
        bridge.isNativeFfiBound &&
        _sourceCode.trim().isNotEmpty &&
        _lastBridgeSyncedSource != _sourceCode) {
      _dispatchCommand(<String, Object?>{
        'cmd': 'load_script',
        'code': _sourceCode,
        'quantized': true,
      });
    }
    _recordStudioEvent(const <String, Object?>{'event_kind': 'format_script'});
    if (_activeTrackFile != TonaStudioController.mainWorkspaceFile) {
      _pendingLaneFormatFile = _activeTrackFile;
      _stemBufferMainSnapshots.remove(_activeTrackFile);
    }
    _dispatchCommand(<String, Object?>{
      'cmd': 'format_script',
      if (_activeTrackFile != TonaStudioController.mainWorkspaceFile)
        'relative_path': _activeTrackFile,
    });
  }

  void loadPreset(TonaPresetEntry preset) {
    _activePresetName = preset.name;
    selectMelodicSequence(0);
    selectDrumPattern(0);
    selectInstrument(null);
    _lastStatusBanner =
        'Loaded preset "${preset.name}" (${preset.bpm.toStringAsFixed(0)} BPM · ${preset.genre})';
    arranger.onScriptLoaded(preset.code);
    loadScript(
      preset.code,
      quantized: false,
      isProjectSwitch: true,
      workspaceFiles:
          preset.workspaceFiles.isEmpty ? null : preset.workspaceFiles,
    );
    final inlineSeqs = _lens.melodicSequences
        .where(
          (s) => _lens.sections.any(
            (sec) =>
                sec.statementSpan.line > 0 &&
                s.arraySpan.line >= sec.statementSpan.line,
          ),
        )
        .toList(growable: false);
    if (inlineSeqs.isNotEmpty &&
        inlineSeqs.length < _lens.melodicSequences.length) {
      _lens = _lens.copyWith(melodicSequences: inlineSeqs);
    }
    if (_lens.melodicSequences.isNotEmpty) {
      _selectedInstrumentId = _lens.melodicSequences.first.instrumentId;
    } else if (_lens.instruments.isNotEmpty) {
      _selectedInstrumentId = _lens.instruments.first.instrumentId;
    }
    notifyStudioChanged();
  }

  void togglePlayPause() => togglePlayback();
  void stopPlayback() => stop();

  // Transport View Model Delegates
  bool get isPlaying => transport.isPlaying;
  double get bpm => transport.bpm;
  double get currentBeat =>
      transport.playheadBeat > 0.0
          ? transport.playheadBeat
          : telemetry.currentBeat;
  bool get metronomeEnabled => _metronomeEnabled;
  void setMetronomeEnabled(bool enabled) => toggleMetronome(enabled);
  void toggleMetronome([bool? enabled]) {
    final next = enabled ?? !_metronomeEnabled;
    _metronomeEnabled = next;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_metronome',
      'enabled': next,
    });
    if (bridge.isNativeFfiBound) {
      bridge.postCommand(
        StudioCommandUpdatePreferences(
          preferencesJson: jsonEncode(preferences.toJson()),
        ),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
    }
  }

  void play() {
    flushPendingCodeEditorSync();
    flushPendingEditorChanges();
    transport.play();
    if (bridge.isNativeFfiBound) {
      bridge.postCommand(
        const StudioCommandTransport(TransportCommandPlay()),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
    }
    _sequencer.syncLiveAudioEngine(
      _lens,
      _webAudio,
      sourceCode: _sourceCode,
      activeSection: _telemetry.activeSection,
      sampleChops: detailEditor.sampleChops,
    );
    _webAudio.setPlaying(true, bpm);
    if (preferencesViewModel.isMidiClockSyncEnabled) {
      MidiHardwareService.instance.sendRawBytes(const <int>[
        0xFA,
      ], targetDeviceId: 'MidiClock');
    }
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state: CollabTransportSyncState.playing,
        anchorBeat: transport.playheadBeat,
      );
    }
  }

  void pause() {
    transport.pause();
    if (bridge.isNativeFfiBound) {
      bridge.postCommand(
        const StudioCommandTransport(TransportCommandPause()),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
    }
    _telemetry = _telemetry.copyWith(
      isRunning: false,
      peakL: 0.0,
      peakR: 0.0,
      rmsL: 0.0,
      rmsR: 0.0,
      cpuLoadPercent: 0.0,
      momentaryLufs: -70.0,
      shortTermLufs: -70.0,
      trackPeaks: const <String, (double, double)>{},
      compressorGrDb: const <String, double>{},
    );
    telemetryNotifier.value = _telemetry;
    _webAudio.setPlaying(false, bpm);
    if (preferencesViewModel.isMidiClockSyncEnabled) {
      MidiHardwareService.instance.sendRawBytes(const <int>[
        0xFC,
      ], targetDeviceId: 'MidiClock');
    }
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state: CollabTransportSyncState.paused,
        anchorBeat: transport.playheadBeat,
      );
    }
  }

  void togglePlayback() => isPlaying ? pause() : play();
  void stop() {
    transport.stop();
    if (bridge.isNativeFfiBound) {
      bridge.postCommand(
        const StudioCommandTransport(TransportCommandStop()),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
    }
    _anchorBeat = 0.0;
    _totalRealtimeMicros = 0;
    _telemetry = _telemetry.copyWith(
      currentBeat: 0.0,
      isRunning: false,
      peakL: 0.0,
      peakR: 0.0,
      rmsL: 0.0,
      rmsR: 0.0,
      cpuLoadPercent: 0.0,
      momentaryLufs: -70.0,
      shortTermLufs: -70.0,
      trackPeaks: const <String, (double, double)>{},
      compressorGrDb: const <String, double>{},
    );
    telemetryNotifier.value = _telemetry;
    _webAudio.setPlaying(false, bpm);
    _webAudio.seekToBeat(0.0);
    if (preferencesViewModel.isMidiClockSyncEnabled) {
      MidiHardwareService.instance.sendRawBytes(const <int>[
        0xFC,
      ], targetDeviceId: 'MidiClock');
    }
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state: CollabTransportSyncState.stopped,
        anchorBeat: 0.0,
      );
    }
  }

  void seekToBeat(double beat, {bool wrapToLoop = true}) {
    final isCueSolo =
        transport.syncParticipationMode == SyncParticipationMode.freeCueSolo;
    final wrapped =
        (isCueSolo || !wrapToLoop)
            ? (beat < 0.0 ? 0.0 : beat)
            : transport.wrapBeatIfLooping(beat);
    _anchorBeat = wrapped;
    _totalRealtimeMicros = 0;
    transport.seekToBeat(wrapped, wrapToLoop: false);
    if (bridge.isNativeFfiBound && !isCueSolo) {
      bridge.postCommand(
        StudioCommandTransport(TransportCommandSeek(position: Beat(wrapped))),
        clientSeq: ClientSeq(++_clientMutationSeq),
        baseRev: Rev(_revision),
      );
    }
    _webAudio.seekToBeat(wrapped);
    final sec = _resolveSectionNameForClip(beat: wrapped);
    _telemetry = _telemetry.copyWith(
      currentBeat: wrapped,
      activeSection: sec ?? _telemetry.activeSection,
    );
    telemetryNotifier.value = _telemetry;
    // Never hijack the user's pinned Piano Roll / Drum Matrix sequence on transport seek;
    // only explicit clip, sequence-pill, or section-pill clicks switch the edited pattern.
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state:
            isPlaying
                ? CollabTransportSyncState.playing
                : CollabTransportSyncState.paused,
        anchorBeat: wrapped,
      );
    }
  }

  void setBpmLive(double val) {
    final clamped = val.clamp(20.0, 300.0);
    transport.setBpmLive(clamped);
    _webAudio.setBpm(clamped);
    preferencesViewModel.midiLearnManager.sendFeedbackForParam(
      'master',
      'bpm',
      clamped,
    );
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      scrubTrackDeviceKnobLive(
        trackId: 'global',
        deviceIdx: 0,
        paramId: 'bpm',
        normalizedValue: ((clamped - 20.0) / 280.0).clamp(0.0, 1.0),
        formattedValue: '${clamped.toStringAsFixed(1)} BPM',
      );
    }
  }

  void setBpm(double val) {
    final clamped = val.clamp(20.0, 300.0);
    transport.setBpm(clamped);
    _webAudio.setBpm(bpm);
    preferencesViewModel.midiLearnManager.sendFeedbackForParam(
      'master',
      'bpm',
      clamped,
    );
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state:
            isPlaying
                ? CollabTransportSyncState.playing
                : CollabTransportSyncState.paused,
        anchorBeat: transport.playheadBeat,
      );
    }
  }

  void setTimeSignature(String nextSig) {
    final parts = nextSig.trim().split('/');
    final num = parts.isNotEmpty ? (int.tryParse(parts[0].trim()) ?? 4) : 4;
    final den = parts.length > 1 ? (int.tryParse(parts[1].trim()) ?? 4) : 4;
    postIntent(StudioIntentSetTimeSignature(numerator: num, denominator: den));
    final span = (transport.loopEndBeat - transport.loopStartBeat).clamp(
      1.0,
      2048.0,
    );
    _webAudio.setLoop(
      transport.loopStartBeat,
      transport.loopEnabled ? span : 2048.0,
    );
  }

  void toggleLoopRegion() => toggleLoop();
  void toggleLoop() {
    transport.toggleLoop();
    final span = (transport.loopEndBeat - transport.loopStartBeat).clamp(
      1.0,
      2048.0,
    );
    _webAudio.setLoop(
      transport.loopStartBeat,
      transport.loopEnabled ? span : 2048.0,
    );
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state:
            isPlaying
                ? CollabTransportSyncState.playing
                : CollabTransportSyncState.paused,
        anchorBeat: transport.playheadBeat,
      );
    }
  }

  void setLoopEnabledLive(bool enabled) {
    transport.setLoopEnabledLive(enabled);
    final span = (transport.loopEndBeat - transport.loopStartBeat).clamp(
      0.25,
      2048.0,
    );
    _webAudio.setLoop(
      transport.loopStartBeat,
      transport.loopEnabled ? span : 2048.0,
    );
  }

  void setLoopRegionLive(double start, double length, {bool? enabled}) {
    transport.setLoopRegionLive(start, length, enabled: enabled);
    final span = (transport.loopEndBeat - transport.loopStartBeat).clamp(
      0.25,
      2048.0,
    );
    _webAudio.setLoop(
      transport.loopStartBeat,
      transport.loopEnabled ? span : 2048.0,
    );
  }

  void setLoopRegion(double start, double length, {bool? enableLoop}) {
    transport.setLoopRegion(start, length, enableLoop: enableLoop);
    final span = (transport.loopEndBeat - transport.loopStartBeat).clamp(
      1.0,
      2048.0,
    );
    _webAudio.setLoop(
      transport.loopStartBeat,
      transport.loopEnabled ? span : 2048.0,
    );
    if (isWsSessionConnected &&
        !isApplyingRemoteWsUpdate &&
        !isIndependentAudition) {
      maybeBroadcastLocalTransportKeyframe(
        state:
            isPlaying
                ? CollabTransportSyncState.playing
                : CollabTransportSyncState.paused,
        anchorBeat: transport.playheadBeat,
      );
    }
  }

  bool get isLinkEnabled => transport.isLinkEnabled;
  void toggleLinkSync([bool? enabled]) {
    transport.toggleLinkSync(enabled);
    final next = transport.isLinkEnabled;
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'set_link_enabled',
        'enabled': next,
      });
      transport.applyLinkStatusJson(resp);
    } else {
      unawaited(
        syncLanBridgeStateOverHttp(
          enabled: next,
          bpm: bpm,
          isPlaying: isPlaying,
          beat: currentBeat,
        ),
      );
    }
  }

  void refreshNativeLinkSyncStatus() {
    if (!bridge.isNativeFfiBound) return;
    final prevEnabled = transport.isLinkEnabled;
    final prevPeers = transport.linkPeerCount;
    final prevRtt = transport.linkAvgRttMs;
    final resp = bridge.executeNativeCommandSync(const <String, dynamic>{
      'cmd': 'get_link_status',
    });
    transport.applyLinkStatusJson(resp);
    if (transport.isLinkEnabled != prevEnabled ||
        transport.linkPeerCount != prevPeers ||
        transport.linkAvgRttMs != prevRtt) {
      notifyStudioChanged();
    }
  }

  SyncParticipationMode get syncParticipationMode =>
      transport.syncParticipationMode;
  void setSyncParticipationMode(SyncParticipationMode m) {
    transport.setSyncParticipationMode(m);
  }

  double get masterLockstepBeat => transport.masterLockstepBeat;
  double get cueSoloBeat => transport.cueSoloBeat;
  void seekCueSolo(double beat) {
    transport.seekCueSolo(beat);
  }

  bool get agentAuditionCueActive => transport.agentAuditionCueActive;
  void setAgentAuditionCueActive(bool a) {
    transport.setAgentAuditionCueActive(a);
  }

  bool get cueBusEnabled => transport.cueBusEnabled;
  String get cueOutputBusLabel => transport.cueOutputBusLabel;

  LinkSyncTelemetry get syncTelemetry {
    final sigParts = transport.timeSignature.split('/');
    final sigNum =
        sigParts.isNotEmpty ? (int.tryParse(sigParts[0].trim()) ?? 4) : 4;
    final sigDen =
        sigParts.length > 1 ? (int.tryParse(sigParts[1].trim()) ?? 4) : 4;
    final resolvedQuantum = (sigNum.clamp(1, 32) * (4.0 / sigDen.clamp(1, 32)))
        .clamp(0.5, 32.0);
    final resolvedBeat = currentBeat;
    final resolvedPhase = ((resolvedBeat % resolvedQuantum) / resolvedQuantum)
        .clamp(0.0, 1.0);
    final resolvedTempo =
        (transport.bpm - telemetry.bpm).abs() > 1e-4
            ? transport.bpm
            : telemetry.bpm;
    return LinkSyncTelemetry(
      isLinkEnabled: transport.isLinkEnabled,
      peerCount: math.max(collab.peers.length, transport.linkPeerCount),
      tempo: resolvedTempo,
      quantum: resolvedQuantum,
      phase: resolvedPhase,
      beat: resolvedBeat,
      transportMode:
          transport.syncParticipationMode == SyncParticipationMode.freeCueSolo
              ? SyncTransportMode.localCueSolo
              : SyncTransportMode.globalLockstep,
      participationMode: transport.syncParticipationMode,
      cueBusEnabled: transport.cueBusEnabled,
      masterLockstepBeat: transport.masterLockstepBeat,
      cueSoloBeat: transport.cueSoloBeat,
      activePeers:
          collab.peers
              .map(
                (p) => RemotePeerPresence(
                  peerId: p.peerId,
                  name: p.displayName,
                  color: p.peerColor,
                  activeTrack:
                      p.activeInstrument ?? (p.activeSection ?? 'Main'),
                  isCueSolo: false,
                  pingMs: 8,
                ),
              )
              .toList(),
    );
  }

  // Arranger View Model Delegates
  String? get activeClipId => arranger.activeClipId;
  String? get selectedArrangementClipId => arranger.activeClipId;
  Set<String> get selectedClipIds => Set<String>.unmodifiable(_selectedClipIds);
  String? get activeDragClipId => arranger.activeDragClipId;
  double get trackVerticalZoom => arranger.trackVerticalZoom;
  bool get automationLanesExpanded => arranger.automationLanesExpanded;
  List<TempoAutomationNode> get masterTempoMap => arranger.masterTempoMap;
  List<ArrangementClipBlock> clipsForTrack(String t) =>
      arranger.clipsForTrack(t);
  void selectArrangementClip(String id, {String? trackId}) {
    _selectedClipIds
      ..clear()
      ..add(id);
    arranger.selectClip(id, trackId: trackId);
    ArrangementClipBlock? clip = arranger.findClipBlock(id);
    if (clip == null) {
      for (final strip in arrangementTrackStrips) {
        for (final c in arranger.clipsForTrack(strip.trackId)) {
          if (c.clipId == id) {
            clip = c;
            break;
          }
        }
        if (clip != null) break;
      }
    }
    final resolvedTrack = trackId ?? clip?.trackId ?? _selectedInstrumentId;
    final clipSection = _resolveSectionNameForClip(
      beat: clip?.startBeat,
      clipId: id,
      label: clip?.label,
    );
    if (resolvedTrack != null && resolvedTrack.isNotEmpty) {
      _selectedInstrumentId = resolvedTrack;
      _syncDetailEditorForTrack(
        resolvedTrack,
        sectionName: clipSection,
        switchTabOnClipSelect: true,
      );
    }
    int? seqOrDrumLine;
    if (resolvedTrack != null) {
      final activeSeq = activeMelodicSequence;
      if (_activeTab == StudioWorkbenchTab.pianoRoll &&
          activeSeq != null &&
          activeSeq.instrumentId == resolvedTrack &&
          activeSeq.arraySpan.line >= 1) {
        seqOrDrumLine = activeSeq.arraySpan.line;
      } else if (_activeTab == StudioWorkbenchTab.drumMatrix) {
        final activeDrum = activeDrumPattern;
        if (activeDrum != null &&
            activeDrum.instrumentId == resolvedTrack &&
            activeDrum.callSpan.line >= 1) {
          seqOrDrumLine = activeDrum.callSpan.line;
        }
      }
    }
    final line =
        seqOrDrumLine ??
        resolveScriptLineForUiElement(
          elementKind: 'arrangement_clip',
          trackId: resolvedTrack,
          barBeat: clip?.startBeat,
        ) ??
        resolveScriptLineForUiElement(
          elementKind: 'track_header',
          trackId: resolvedTrack,
        ) ??
        1;
    focusScriptAtLineAndBroadcast(line, trackId: resolvedTrack, clipId: id);
  }

  void copySelectedClips() {
    if (_selectedClipIds.isNotEmpty) {
      copyMultiSelectedClips();
    } else {
      arranger.copyActiveClip();
    }
  }

  void cutSelectedClips() {
    cutMultiSelectedClips();
  }

  void deleteSelectedClips() {
    if (_selectedClipIds.isNotEmpty) {
      deleteMultiSelectedClips();
      return;
    }
    final activeId = activeClipId;
    final targetBlock =
        activeId != null ? arranger.findClipBlock(activeId) : null;
    if (targetBlock != null) {
      _selectedClipIds
        ..clear()
        ..add(targetBlock.clipId);
      deleteMultiSelectedClips();
      return;
    }
    final targetTrack = selectedInstrumentId;
    _handledClipActionInTurn = 'delete_selection';
    scheduleMicrotask(() => _handledClipActionInTurn = null);
    arranger.deleteActiveClip();
    if (targetTrack != null) _syncLaneFileAfterClipEdit(trackId: targetTrack);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void pasteClipsAtBeat(double beat) {
    if (_multiClipboard.length > 1) {
      pasteMultiSelectedClipsAtBeat(beat);
      return;
    }
    _handledClipActionInTurn = 'paste_selection';
    scheduleMicrotask(() => _handledClipActionInTurn = null);
    arranger.pasteClipboardClip(
      playheadBeat: beat,
      targetTrackId: selectedInstrumentId,
    );
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void selectAllClips() {
    _selectedClipIds.clear();
    for (final strip in arrangementTrackStrips) {
      for (final clip in clipsForTrack(strip.trackId)) {
        _selectedClipIds.add(clip.clipId);
      }
    }
    arranger.selectAllClipsOnTrack(
      selectedInstrumentId ??
          (arrangementTrackStrips.isNotEmpty
              ? arrangementTrackStrips.first.trackId
              : null),
    );
  }

  void splitArrangementClipAtBar({
    required String trackId,
    required String clipId,
    required double splitBar,
  }) {
    final splitBeat = continuousBarToBeat(splitBar).clamp(0.0, 10000.0);
    final bpb = _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    final beat = splitBeat > 0.0 ? splitBeat : bpb;
    arranger.splitArrangementClipAtBeat(clipId, beat);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void beginArrangementClipDrag(String id) =>
      arranger.beginArrangementClipDrag(id);
  void endArrangementClipDrag(String id, {bool commit = true}) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.endArrangementClipDrag(id, commit: commit);
    if (commit) _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void commitArrangementClipBounds(String id) =>
      arranger.commitArrangementClipBounds(id);
  void moveArrangementClipToBeat(
    String id,
    double b, {
    String? trackId,
    bool commit = true,
  }) {
    arranger.moveArrangementClipToBeat(id, b, trackId: trackId, commit: commit);
    if (commit) {
      _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
    }
  }

  void moveArrangementClip(
    String id,
    double d, {
    String? trackId,
    bool commit = true,
  }) {
    arranger.moveArrangementClip(id, d, trackId: trackId, commit: commit);
    if (commit) {
      _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
    }
  }

  void snapArrangementClipToGrid(String id, {bool commit = false}) =>
      arranger.snapArrangementClipToGrid(id, commit: commit);
  void splitArrangementClipAtBeat(String id, double b) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.splitArrangementClipAtBeat(id, b);
    _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void splitSelectedTrackClipInHalf() {
    arranger.splitSelectedTrackClipInHalf(atBeat: transport.playheadBeat);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void resizeArrangementClip(
    String id,
    double s,
    double d, {
    bool commit = true,
  }) => arranger.resizeArrangementClip(id, s, d, commit: commit);
  void resizeArrangementClipRight(String id, double d) =>
      arranger.resizeArrangementClipRight(id, d);
  void resizeArrangementClipLeft(String id, double d) =>
      arranger.resizeArrangementClipLeft(id, d);
  void trimArrangementClipStart(String id, double d, {bool commit = true}) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.trimArrangementClipStart(id, d, commit: commit);
    _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void trimArrangementClipEnd(String id, double d, {bool commit = true}) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.trimArrangementClipEnd(id, d, commit: commit);
    _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void slipArrangementClipContent(String id, double d, {bool commit = true}) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.slipArrangementClipContent(id, d, commit: commit);
    _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void duplicateArrangementClip(String id, {double? targetStartBeat}) {
    final trackId = arranger.findClipBlock(id)?.trackId;
    arranger.duplicateArrangementClip(id, targetStartBeat: targetStartBeat);
    _syncLaneFileAfterClipEdit(clipId: id, trackId: trackId);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void toggleArrangementClipMute(String id) {
    arranger.toggleArrangementClipMute(id);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void updateArrangementClipGainDb(String id, double g) {
    arranger.updateArrangementClipGainDb(id, g);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void updateArrangementClipFadeIn(String id, double d) {
    arranger.updateArrangementClipFadeIn(id, d);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void updateArrangementClipFadeOut(String id, double d) {
    arranger.updateArrangementClipFadeOut(id, d);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void updateArrangementClipTensionAndGain(
    String id, {
    double deltaTension = 0,
    double deltaGainDb = 0,
    bool commit = true,
  }) => arranger.updateArrangementClipTensionAndGain(
    id,
    deltaTension: deltaTension,
    deltaGainDb: deltaGainDb,
    commit: commit,
  );

  void commitArrangementClipGainAndTension(String id) =>
      arranger.commitArrangementClipGainAndTension(id);

  /// Updates an arrangement clip's color tag/hex across both local arranger state and `.tona` SSOT (`M40.8f`).
  void updateArrangementClipColor(
    String clipId,
    String colorHex, {
    String? trackId,
  }) {
    final cleanColor = colorHex.trim();
    if (cleanColor.isEmpty) return;
    final b = _findArrangementClipBlockById(clipId);
    final resolvedTrackId =
        trackId ?? b?.trackId ?? resolveSelectedClipsTrackId() ?? '';
    if (b != null) {
      arranger.insertClipBlock(b.copyWith(colorHex: cleanColor));
    }
    if (resolvedTrackId.isNotEmpty) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'set_clip_color',
        'track_id': resolvedTrackId,
        'clip_id': clipId,
        'color_hex': cleanColor,
      });
    }
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Renames an arrangement clip across both local arranger state and `.tona` SSOT (`M40.8f`).
  void renameArrangementClip(String clipId, String newName, {String? trackId}) {
    final cleanName = newName.trim();
    if (cleanName.isEmpty) return;
    final b = _findArrangementClipBlockById(clipId);
    final resolvedTrackId =
        trackId ?? b?.trackId ?? resolveSelectedClipsTrackId() ?? '';
    if (b != null) {
      arranger.insertClipBlock(b.copyWith(label: cleanName));
    }
    if (resolvedTrackId.isNotEmpty) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'rename_arrangement_clip',
        'track_id': resolvedTrackId,
        'clip_id': clipId,
        'new_name': cleanName,
      });
    }
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }
}
