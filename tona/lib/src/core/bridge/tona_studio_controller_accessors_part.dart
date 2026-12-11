part of 'tona_studio_controller.dart';

Map<String, dynamic> _normalizeBridgeResponseImpl(Map<String, dynamic> resp) {
  if (resp['status'] == 'module_catalog_loaded') {
    return <String, dynamic>{...resp, 'status': 'catalog'};
  }
  if (resp['code_changed'] == true &&
      resp['status'] != 'document_updated' &&
      resp['status'] != 'workspace_updated') {
    return <String, dynamic>{...resp, 'status': 'document_updated'};
  }
  return resp;
}

bool _isStaleLegacyStarterCodeImpl(String? code) {
  if (code == null || code.isEmpty) return false;
  final trimmed = code.trimLeft();
  if (trimmed.startsWith('// Track file:')) return true;
  if (trimmed.startsWith('bpm: 128\nroot: C3\nscale: #minor') &&
      trimmed.contains('clap [x(3, 8)]') &&
      trimmed.contains('lead.cutoff 3.6khz -> 8.8khz over 4bars')) {
    return true;
  }
  return trimmed.contains('#intro 4.bars') &&
      (trimmed.contains('[x . . .') ||
          trimmed.contains('[C2 . C2 .') ||
          trimmed.contains('.clip(id: #'));
}

extension TonaStudioControllerAccessorsExt on TonaStudioController {
  // Public Properties
  String get sourceCode => _sourceCode;
  int get revision => _revision;
  String get sha256Hex => _sha256Hex;
  TonaDocumentLens get lens => _lens;
  RuntimeTelemetryFrame get telemetry => _telemetry;
  List<TouchCompletionItem> get completions => _completions;
  List<ModuleCatalogEntry> get moduleCatalog => _moduleCatalog;
  List<String> get supportedScales => _supportedScales;
  List<TonaPresetEntry> get presets => _presets;
  StudioWorkbenchTab get activeTab => _activeTab;
  int get selectedMelodicSequenceIndex => _selectedMelodicSequenceIndex;
  int get selectedDrumPatternIndex => _selectedDrumPatternIndex;
  String? get selectedInstrumentId => _selectedInstrumentId;
  String? get selectedArrangementTrackId =>
      (_selectedInstrumentId != null &&
              arrangementTrackStrips.any(
                (t) => t.trackId == _selectedInstrumentId,
              ))
          ? _selectedInstrumentId
          : (arrangementTrackStrips.isNotEmpty
              ? arrangementTrackStrips.first.trackId
              : null);
  int get cursorByteOffset => _cursorByteOffset;
  int get activeLineNumber => _activeLineNumber;
  bool get scaleLockEnabled => _scaleLockEnabled;
  bool get inCodeLineFilterEnabled => _inCodeLineFilterEnabled;
  String? get lastStatusBanner => _lastStatusBanner;
  void setStatusBanner(String? value) {
    _pendingSlidieBannerOverride = null;
    _lastStatusBanner = value;
    notifyStudioChanged();
  }

  String get activeTrackFile => _activeTrackFile;
  List<String> get workspaceTrackFiles =>
      List<String>.unmodifiable(_workspaceTrackFiles);
  Map<String, String> get trackFileSources =>
      Map<String, String>.unmodifiable(_workspaceFileSources);
  String get activeFileSourceCode => trackFileSource(_activeTrackFile);
  bool get dualStackedDetailVisible => _dualStackedDetailVisible;
  bool get codeDrawerVisible => _codeDrawerVisible;
  bool get videoStageMode => _videoStageMode;
  CodePadLayoutMode get codePadLayoutMode => _codePadLayoutMode;
  bool get isCodeFirstMode => _codePadLayoutMode == CodePadLayoutMode.fullStage;
  CodePadInteractionMode get codePadInteractionMode => _codePadInteractionMode;
  bool get isCodePadPerformMode =>
      _codePadInteractionMode == CodePadInteractionMode.perform;

  /// Switches the Tona Code Pad between side-by-side [CodePadLayoutMode.split]
  /// and full-stage [CodePadLayoutMode.fullStage], saving and restoring dock
  /// collapse states across transitions.
  void setCodePadLayoutMode(CodePadLayoutMode mode) {
    if (_codePadLayoutMode == mode) {
      if (mode == CodePadLayoutMode.fullStage && !_codeDrawerVisible) {
        _codeDrawerVisible = true;
        notifyStudioChanged();
      }
      return;
    }
    _codePadLayoutMode = mode;
    if (mode == CodePadLayoutMode.fullStage) {
      _preCodeFirstLeftCollapsed = dockingEngine.isLeftCollapsed;
      _preCodeFirstRightCollapsed = dockingEngine.isRightCollapsed;
      _preCodeFirstBottomCollapsed = dockingEngine.isBottomCollapsed;
      if (sessionMatrixMode) {
        toggleArrangementSessionMode();
      }
      if (horizontalMixerDockMode) {
        setHorizontalMixerDockMode(false);
      }
      if (inPlaceMixerVisible) {
        toggleInPlaceMixer();
      }
      _videoStageMode = false;
      if (coProducerDrawerOpen) {
        toggleCoProducerDrawer();
      }
      dockingEngine
        ..dockPanel(StudioPanelId.tonaScriptCodeDrawer, DockZoneId.centerStage)
        ..setLeftCollapsed(true)
        ..setRightCollapsed(true)
        ..setBottomCollapsed(true);
      _codeDrawerVisible = true;
    } else {
      final prevLeft = _preCodeFirstLeftCollapsed;
      final prevRight = _preCodeFirstRightCollapsed;
      final prevBottom = _preCodeFirstBottomCollapsed;
      _preCodeFirstLeftCollapsed = null;
      _preCodeFirstRightCollapsed = null;
      _preCodeFirstBottomCollapsed = null;
      if (prevLeft != null) dockingEngine.setLeftCollapsed(prevLeft);
      if (prevRight != null) dockingEngine.setRightCollapsed(prevRight);
      if (prevBottom != null) dockingEngine.setBottomCollapsed(prevBottom);
    }
    notifyStudioChanged();
  }

  /// Toggles Code-First full-stage mode on or off.
  void toggleCodeFirstMode() => setCodePadLayoutMode(
    isCodeFirstMode ? CodePadLayoutMode.split : CodePadLayoutMode.fullStage,
  );

  /// Updates the active direct-manipulation interaction mode inside the Code Pad.
  void setCodePadInteractionMode(CodePadInteractionMode mode) {
    if (_codePadInteractionMode == mode) return;
    _codePadInteractionMode = mode;
    notifyStudioChanged();
  }

  /// Toggles Play / Tweak Lock inside the Code Pad.
  void toggleCodePadInteractionMode() =>
      setCodePadInteractionMode(_codePadInteractionMode.toggled);

  /// Persists and toggles the 60 FPS inline code playhead overlay.
  Future<void> toggleCodePadInlinePlayhead() =>
      preferencesVm.updateEditorPreferences(
        inlinePlayhead: !preferencesVm.editorInlinePlayhead,
      );

  /// Persists and cycles inline code visualizers (`Off -> Gauges -> Full`).
  Future<void> cycleCodePadInlineVizMode() =>
      preferencesVm.updateEditorPreferences(
        inlineVizMode: preferencesVm.editorInlineVizMode.next,
      );

  bool get leftBrowserVisible => _leftBrowserVisible;
  void toggleLeftBrowser() {
    _leftBrowserVisible = !_leftBrowserVisible;
    _notifyBareListeners();
  }

  void updateSaveState(SaveState state) {
    saveStateNotifier.value = state;
    _notifyBareListeners();
  }

  int get outboxCount =>
      saveState is SaveStateOfflinePending
          ? (saveState as SaveStateOfflinePending).outboxCount
          : 0;
  String get storageBackend => preferencesViewModel.storageBackend;
  bool get isOfflineSession => preferencesViewModel.isOfflineSession;
  DateTime? get lastServerSyncTimestamp => _lastServerSyncAt;
  String get lastServerSyncFormatted {
    final ts = _lastServerSyncAt;
    if (ts == null) return 'Never';
    final elapsed = DateTime.now().difference(ts);
    if (elapsed.inSeconds < 10) return 'Just now';
    if (elapsed.inSeconds < 60) return '${elapsed.inSeconds}s ago';
    if (elapsed.inMinutes < 60) return '${elapsed.inMinutes}m ago';
    return '${elapsed.inHours}h ago';
  }

  void recordServerSync([DateTime? timestamp]) {
    _lastServerSyncAt = timestamp ?? DateTime.now();
  }

  ValueListenable<double> get playheadBeatNotifier =>
      transport.playheadBeatNotifier;

  /// Registers the active code editor's pending debounce-compile flush hook (`M40.10`).
  void registerPendingEditorFlush(VoidCallback? callback) {
    _pendingEditorFlushCallback = callback;
  }

  /// Synchronously flushes any pending debounced code editor edits before transport start (`M40.10`).
  void flushPendingEditorChanges() {
    _pendingEditorFlushCallback?.call();
  }

  /// Whether the user's literal buffer for [path] is still in sync with `main.tona`.
  bool _isUserStemBufferCurrent(String path) =>
      _workspaceFileSources.containsKey(path) &&
      _stemBufferMainSnapshots[path] == _sourceCode;

  /// Stores a workspace lane source unless the user's literal buffer for
  /// [path] is still current (see [_stemBufferMainSnapshots]).
  void _storeProjectedTrackSource(String path, String projected) {
    if (_isUserStemBufferCurrent(path)) return;
    _stemBufferMainSnapshots.remove(path);
    _workspaceFileSources[path] = projected;
  }

  void _handleBridgeMessage(Map<String, dynamic> resp) {
    if (_isDisposed) return;
    _applyBridgeResponse(TonaStudioController._normalizeBridgeResponse(resp));
  }

  String resolveActiveTargetNodeName([String? explicitNode]) {
    if (explicitNode != null &&
        explicitNode.trim().isNotEmpty &&
        explicitNode.trim() != 'global') {
      return explicitNode.trim();
    }
    return selectedInstrumentId ??
        selectedArrangementTrackId ??
        (_lens.instruments.isNotEmpty
            ? _lens.instruments.first.instrumentId
            : 'sub');
  }

  void setLiveNodeParameter(
    String nodeName,
    String paramName,
    double value, {
    int? ccNumber,
  }) {
    if (!value.isFinite) return;
    final targetNode = resolveActiveTargetNodeName(nodeName);
    _webAudio.setNodeParameter(targetNode, paramName, value);
    preferencesViewModel.midiLearnManager.sendFeedbackForParam(
      targetNode,
      paramName,
      value,
    );
    final payload = <String, dynamic>{
      'cmd': 'set_node_parameter',
      'node_name': targetNode,
      'param_name': paramName,
      'value': value,
    };
    if (bridge.isNativeFfiBound) {
      bridge.executeNativeCommandSync(payload);
    } else if (webBridge == null) {
      bridge.nativeExecutor.postCommand(payload);
    }
  }

  AutomationCurveShape trackAutomationCurveShape(String t) =>
      arranger.trackAutomationCurveShape(t);
  void setTrackAutomationCurveShape(String t, AutomationCurveShape s) =>
      arranger.setTrackAutomationCurveShape(t, s);
  void cycleActiveTrackAutomationCurveShape() =>
      arranger.cycleActiveTrackAutomationCurveShape(selectedArrangementTrackId);
  bool isTrackAutomationSubLaneExpanded(String t) =>
      arranger.isTrackAutomationSubLaneExpanded(t);
  void toggleTrackAutomationSubLane(String t) =>
      arranger.toggleTrackAutomationSubLane(t);
  void toggleAutomationLanes() => arranger.toggleAutomationLanes();

  void updateClipAutomationPoint(
    String id,
    int idx,
    Offset p, {
    bool commit = true,
  }) {
    final clip = arranger.findClipBlock(id);
    if (clip == null) return;
    final target = activeAutomationTargetForTrack(clip.trackId);
    final realBeat = clip.startBeat + p.dx.clamp(0.0, 1.0) * clip.lengthBeats;
    final double domainVal =
        target.endsWith('.cutoff')
            ? (20.0 * math.pow(1000.0, p.dy.clamp(0.0, 1.0))).toDouble()
            : p.dy.clamp(0.0, 1.0);
    final pts = List<Offset>.from(clip.automationPoints);
    if (idx >= 0 && idx < pts.length) {
      pts[idx] = p;
      arranger.insertClipBlock(clip.copyWith(automationPoints: pts));
    }
    if (!commit) {
      final (tName, pName, _) = _splitAutomationTarget(target, null);
      setLiveNodeParameter(tName, pName, domainVal);
      return;
    }
    upsertAutomationPointForTarget(
      target,
      pointIndex: idx,
      beat: realBeat,
      value: domainVal,
      curveType: clip.curveShape.tonaTag,
    );
  }

  void updateTrackAutomationPoint(String t, int idx, Offset p) {
    final activeId = arranger.activeClipId;
    final clip =
        (activeId != null && arranger.findClipBlock(activeId)?.trackId == t)
            ? arranger.findClipBlock(activeId)
            : arranger.clipsForTrack(t).firstOrNull;
    if (clip != null) updateClipAutomationPoint(clip.clipId, idx, p);
  }

  void addOrRemoveClipAutomationPoint(
    String id,
    Offset p, {
    int? removePointIdx,
  }) {
    final clip = arranger.findClipBlock(id);
    if (clip == null) return;
    final target = activeAutomationTargetForTrack(clip.trackId);
    final pts = List<Offset>.from(clip.automationPoints);
    final rIdx =
        removePointIdx ??
        pts.indexWhere(
          (Offset pt) =>
              (pt.dx - p.dx).abs() < 0.05 && (pt.dy - p.dy).abs() < 0.05,
        );
    if (rIdx >= 0 && rIdx < pts.length && pts.length > 2) {
      pts.removeAt(rIdx);
      arranger.insertClipBlock(clip.copyWith(automationPoints: pts));
      deleteAutomationPointForTarget(target, pointIndex: rIdx);
      return;
    }
    pts
      ..add(p)
      ..sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
    arranger.insertClipBlock(clip.copyWith(automationPoints: pts));
    final realBeat = clip.startBeat + p.dx.clamp(0.0, 1.0) * clip.lengthBeats;
    final double domainVal =
        target.endsWith('.cutoff')
            ? (20.0 * math.pow(1000.0, p.dy.clamp(0.0, 1.0))).toDouble()
            : p.dy.clamp(0.0, 1.0);
    upsertAutomationPointForTarget(
      target,
      beat: realBeat,
      value: domainVal,
      curveType: clip.curveShape.tonaTag,
    );
  }

  static const Set<String> _kVideoOutOwnerNames = <String>{
    'video',
    'visuals',
    'videoout',
    'video_out',
    'shader',
    'stage',
  };

  static const Set<String> _kNonLiveStructuralParams = <String>{
    'voices',
    'oversample',
    'steps',
    'repeat',
    'bars',
    'beats',
    'length',
    'seed',
    'sample',
    'path',
    'slice',
    'slices',
    'choke',
    'root',
    'meter',
  };

  bool _isAutomationLineInSource(int lineNumber) {
    if (lineNumber < 1) return false;
    final lines = _sourceCode.split('\n');
    if (lineNumber > lines.length) return false;
    final line = lines[lineNumber - 1];
    final commentIdx = line.indexOf('//');
    final codePart = commentIdx >= 0 ? line.substring(0, commentIdx) : line;
    return codePart.contains('->') || codePart.contains(' over ');
  }

  bool _isVideoOwnerLens(InCodeValueLens lens) {
    final owner = lens.ownerId.trim().toLowerCase();
    return _kVideoOutOwnerNames.contains(owner) || owner.startsWith('video');
  }

  bool _isLivePatchableNumericScrub(InCodeValueLens lens) {
    final pLower = lens.paramName.trim().toLowerCase();
    if (pLower.isEmpty || _kNonLiveStructuralParams.contains(pLower)) {
      return false;
    }
    if (pLower == 'bpm' || pLower == 'tempo') return true;
    if (_isAutomationLineInSource(lens.span.line)) return false;
    return true;
  }

  void _disposeControllerResources() {
    _isDisposed = true;
    _releaseInFlightBridgeMutations();
    stopSixtyFpsTelemetry();
    telemetryNotifier.dispose();
    videoStageNotifier.dispose();
    saveStateNotifier.dispose();
    activeCodeAnchorNotifier.dispose();
    pendingIncomingSongPrompt.dispose();
    keymapController.dispose();
    zoomController.dispose();
    dockingEngine.dispose();
    store.dispose();
    transport.dispose();
    arranger.dispose();
    mixer.dispose();
    deviceChain.dispose();
    detailEditor.dispose();
    live.dispose();
    aiChat.dispose();
    collab.dispose();
    preferencesViewModel.dispose();
    _nativeBridgeSub?.cancel();
    _webBridgeSub?.cancel();
    disposeCollabSampleCasBindings();
    webBridge?.dispose();
    bridge.dispose();
  }
}
