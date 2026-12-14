part of 'tona_studio_controller.dart';

extension TonaStudioControllerNavigationDelegates on TonaStudioController {
  static int _presenceSeqMs = 0;

  int _nextUnthrottledPresenceMs() {
    final now = DateTime.now().millisecondsSinceEpoch;
    _presenceSeqMs = math.max(now, _presenceSeqMs + 40);
    return _presenceSeqMs;
  }

  static int _lineStartByteOffset(String src, int targetLine) =>
      TonaCodeMap.lineStartUtf16Offset(src, targetLine);

  void focusScriptAtLineAndBroadcast(
    int? line, {
    int? byteOffset,
    String? trackId,
    String? clipId,
  }) {
    final activeSrc = activeFileSourceCode;
    final resolvedLine = (line ?? 1).clamp(1, 100000);
    _activeLineNumber = resolvedLine;
    _cursorByteOffset = (byteOffset ??
            _lineStartByteOffset(activeSrc, resolvedLine))
        .clamp(0, activeSrc.length);
    _explicitFocusScriptSeq++;
    final lc = TonaCodeMap.lineAndColumnAtUtf16(activeSrc, _cursorByteOffset);
    broadcastLocalPresenceFrame(
      cursorLine: _activeLineNumber,
      cursorCol: lc.column,
      selectedTrackId: trackId ?? _selectedInstrumentId,
      selectedClipId: clipId ?? activeClipId,
      nowMs: _nextUnthrottledPresenceMs(),
    );
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'update_cursor',
        'peer_id': localPeerId,
        'cursor_byte': TonaCodeMap.utf8ByteOffsetOf(
          activeSrc,
          _cursorByteOffset,
        ),
        'active_section': _telemetry.activeSection,
        'active_instrument': trackId ?? _selectedInstrumentId,
      });
    }
    notifyStudioChanged();
  }

  String? _resolveSectionNameForClip({
    double? beat,
    String? clipId,
    String? label,
  }) {
    if (beat != null) {
      for (final s in _lens.sections) {
        if (beat >= s.startBeat - 0.1 &&
            beat < s.startBeat + s.durationBeats - 0.1) {
          return s.name.replaceFirst('#', '');
        }
      }
    }
    final hay = '${clipId ?? ''} ${label ?? ''}'.toLowerCase();
    for (final s in _lens.sections) {
      final clean = s.name.replaceFirst('#', '').toLowerCase();
      if (clean.isNotEmpty &&
          (hay.contains('_$clean') ||
              hay.contains('#$clean') ||
              hay.endsWith(clean))) {
        return s.name.replaceFirst('#', '');
      }
    }
    return null;
  }

  void _syncClipSelectionForTrackAndSection(
    String trackId,
    String? sectionName,
  ) {
    final clips = arranger.clipsForTrack(trackId);
    if (clips.isEmpty) return;
    final normSec = sectionName?.replaceFirst('#', '').toLowerCase();
    final matched =
        (normSec != null && normSec.isNotEmpty)
            ? clips
                .where(
                  (c) =>
                      _resolveSectionNameForClip(
                        beat: c.startBeat,
                        clipId: c.clipId,
                        label: c.label,
                      )?.toLowerCase() ==
                      normSec,
                )
                .firstOrNull
            : null;
    final target = matched ?? clips.first;
    _selectedClipIds
      ..clear()
      ..add(target.clipId);
    arranger.selectClip(target.clipId, trackId: trackId);
  }

  void _syncDetailEditorForTrack(
    String id, {
    String? sectionName,
    bool switchTabOnClipSelect = false,
  }) {
    final normSec = sectionName?.replaceFirst('#', '').trim().toLowerCase();
    int findIdx<T>(
      List<T> items,
      String Function(T) instOf,
      String Function(T) secOf,
    ) {
      if (normSec != null && normSec.isNotEmpty) {
        final bySec = items.indexWhere(
          (x) =>
              instOf(x) == id &&
              secOf(x).replaceFirst('#', '').toLowerCase() == normSec,
        );
        if (bySec >= 0) return bySec;
      }
      return items.indexWhere((x) => instOf(x) == id);
    }

    final seqIdx = findIdx(
      _lens.melodicSequences,
      (s) => s.instrumentId,
      (s) => s.sectionName,
    );
    final drumIdx = findIdx(
      _lens.drumPatterns,
      (d) => d.instrumentId,
      (d) => d.sectionName,
    );
    final chopIdx = findIdx(
      detailEditor.sampleChops,
      (c) => c.instrumentId,
      (c) => c.sectionName,
    );
    if (seqIdx >= 0) _setActiveMelodicSeqIndex(seqIdx);
    if (drumIdx >= 0) {
      _selectedDrumPatternIndex = drumIdx;
      _capturePinnedDrumAnchor(drumIdx);
    }
    if (chopIdx >= 0) detailEditor.selectSampleChop(chopIdx);
    if (normSec != null &&
        normSec.isNotEmpty &&
        !isPlaying &&
        _telemetry.activeSection != normSec) {
      _telemetry = _telemetry.copyWith(activeSection: normSec);
      telemetryNotifier.value = _telemetry;
    }
    final isPatternTab =
        _activeTab == StudioWorkbenchTab.pianoRoll ||
        _activeTab == StudioWorkbenchTab.drumMatrix ||
        _activeTab == StudioWorkbenchTab.samplerChops;
    if (switchTabOnClipSelect || isPatternTab) {
      if (seqIdx >= 0) {
        _activeTab = StudioWorkbenchTab.pianoRoll;
      } else if (chopIdx >= 0) {
        _activeTab = StudioWorkbenchTab.samplerChops;
      } else if (drumIdx >= 0) {
        _activeTab = StudioWorkbenchTab.drumMatrix;
      } else if (switchTabOnClipSelect) {
        _activeTab = _resolveFallbackWorkbenchTabForTrack(id);
      }
    }
  }

  // Navigation & Workspace Selection
  void selectWorkbenchTab(StudioWorkbenchTab tab) {
    _activeTab = tab;
    notifyStudioChanged();
  }

  void _setActiveMelodicSeqIndex(int idx) {
    if (_selectedMelodicSequenceIndex != idx) {
      detailEditor.selectPianoRollStep(0);
    }
    _selectedMelodicSequenceIndex = idx;
    _capturePinnedMelodicAnchor(idx);
  }

  void selectMelodicSequence(
    int idx, {
    bool focusScript = true,
    bool syncClipSelection = true,
  }) {
    _setActiveMelodicSeqIndex(idx);
    if (idx >= 0 && idx < _lens.melodicSequences.length) {
      final seq = _lens.melodicSequences[idx];
      if (seq.instrumentId.isNotEmpty) {
        _selectedInstrumentId = seq.instrumentId;
        _webAudio.setSelectedTrack(seq.instrumentId);
        deviceChain.syncFromLensAndSource(
          _lens,
          _sourceCode,
          selectedTrackId: seq.instrumentId,
        );
        if (syncClipSelection) {
          _syncClipSelectionForTrackAndSection(
            seq.instrumentId,
            seq.sectionName,
          );
        }
      }
      if (!focusScript) {
        notifyStudioChanged();
        return;
      }
      final line =
          seq.arraySpan.line >= 1
              ? seq.arraySpan.line
              : (resolveScriptLineForUiElement(
                    elementKind: 'pattern_header',
                    trackId: seq.instrumentId,
                  ) ??
                  1);
      focusScriptAtLineAndBroadcast(
        line,
        byteOffset: _lineStartByteOffset(activeFileSourceCode, line),
        trackId: seq.instrumentId,
      );
      return;
    }
    notifyStudioChanged();
  }

  void selectDrumPattern(int idx) {
    _selectedDrumPatternIndex = idx;
    _capturePinnedDrumAnchor(idx);
    if (idx >= 0 && idx < _lens.drumPatterns.length) {
      final drum = _lens.drumPatterns[idx];
      if (drum.instrumentId.isNotEmpty) {
        _selectedInstrumentId = drum.instrumentId;
        _webAudio.setSelectedTrack(drum.instrumentId);
        deviceChain.syncFromLensAndSource(
          _lens,
          _sourceCode,
          selectedTrackId: drum.instrumentId,
        );
        _syncClipSelectionForTrackAndSection(
          drum.instrumentId,
          drum.sectionName,
        );
      }
      final line =
          drum.callSpan.line >= 1
              ? drum.callSpan.line
              : (resolveScriptLineForUiElement(
                    elementKind: 'pattern_header',
                    trackId: drum.instrumentId,
                  ) ??
                  1);
      final activeSrc = activeFileSourceCode;
      final byteOff =
          drum.callSpan.endByte > 0
              ? TonaCodeMap.utf16OffsetFromUtf8Byte(
                activeSrc,
                drum.callSpan.startByte,
              )
              : _lineStartByteOffset(activeSrc, line);
      focusScriptAtLineAndBroadcast(
        line,
        byteOffset: byteOff,
        trackId: drum.instrumentId,
      );
      return;
    }
    notifyStudioChanged();
  }

  void selectInstrument(String? id, {bool switchTab = false}) {
    if (_selectedInstrumentId != id &&
        preferencesVm.hoverInfoNotifier.value.startsWith('Sidechain:')) {
      setHoverInfo('');
    }
    _selectedInstrumentId = id;
    deviceChain.syncFromLensAndSource(_lens, _sourceCode, selectedTrackId: id);
    if (id != null && id.isNotEmpty) {
      _webAudio.setSelectedTrack(id);
      final editingSec = currentEditingSectionName;
      _syncClipSelectionForTrackAndSection(id, editingSec);
      _syncDetailEditorForTrack(
        id,
        sectionName: editingSec,
        switchTabOnClipSelect: switchTab,
      );
      final decl =
          _activeTrackFile == TonaStudioController.mainWorkspaceFile
              ? _mainSourceDeclarationFocus(id)
              : _resolveTrackDeclarationInActiveFile(id);
      focusScriptAtLineAndBroadcast(
        decl.line,
        byteOffset: decl.byteOffset,
        trackId: id,
      );
      return;
    }
    broadcastLocalPresenceFrame(
      selectedTrackId: id,
      nowMs: _nextUnthrottledPresenceMs(),
    );
    notifyStudioChanged();
  }

  /// Declaration line/byte of track [id] inside `main.tona`, taken from the lens spans.
  ({int line, int? byteOffset}) _mainSourceDeclarationFocus(String id) {
    final inst =
        _lens.instruments.where((i) => i.instrumentId == id).firstOrNull;
    final line =
        (inst != null && inst.declarationSpan.line >= 1)
            ? inst.declarationSpan.line
            : (resolveScriptLineForUiElement(
                  elementKind: 'track_header',
                  trackId: id,
                ) ??
                1);
    final byteOffset =
        (inst != null && inst.declarationSpan.endByte > 0)
            ? TonaCodeMap.utf16OffsetFromUtf8Byte(
              _sourceCode,
              inst.declarationSpan.startByte,
            )
            : _lineStartByteOffset(_sourceCode, line);
    return (line: line, byteOffset: byteOffset);
  }

  void toggleScaleLock() {
    _scaleLockEnabled = !_scaleLockEnabled;
    notifyStudioChanged();
  }

  void toggleInCodeLineFilter() {
    _inCodeLineFilterEnabled = !_inCodeLineFilterEnabled;
    _recordStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_in_code_line_filter',
      'enabled': _inCodeLineFilterEnabled,
    });
    notifyStudioChanged();
  }

  void dismissStatusBanner() {
    _lastStatusBanner = null;
    notifyStudioChanged();
  }

  void toggleDualStackedDetail() {
    _dualStackedDetailVisible = !_dualStackedDetailVisible;
    notifyStudioChanged();
  }

  void toggleCodeDrawer() {
    _codeDrawerVisible = !_codeDrawerVisible;
    notifyStudioChanged();
  }

  void setCodeDrawerVisible(bool v) {
    _codeDrawerVisible = v;
    notifyStudioChanged();
  }

  void setVideoStageMode(bool v) {
    if (_videoStageMode == v) return;
    _videoStageMode = v;
    notifyStudioChanged();
  }
}
