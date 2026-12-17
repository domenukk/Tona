part of 'tona_studio_controller.dart';

extension TonaStudioControllerIoScriptDelegates on TonaStudioController {
  void updateSourceCode(
    String newCode, {
    bool quantized = true,
    bool isProjectSwitch = false,
  }) => loadScript(
    newCode,
    quantized: quantized,
    isProjectSwitch: isProjectSwitch,
  );

  void updateAndEvaluate(
    String newCode, {
    bool quantized = true,
    bool preserveCommentPins = true,
    bool isProjectSwitch = false,
  }) => loadScript(
    newCode,
    quantized: quantized,
    preserveCommentPins: preserveCommentPins,
    isProjectSwitch: isProjectSwitch,
  );

  void loadScript(
    String newCode, {
    bool quantized = true,
    bool preserveCommentPins = false,
    bool isProjectSwitch = false,
    Map<String, String>? workspaceFiles,
  }) {
    if (_lastStatusBanner != null &&
        _lastStatusBanner!.startsWith('Loaded preset ')) {
      _lastStatusBanner = null;
    }
    final bool preventedSelfLockout =
        isProjectOwner && activeSessionRole != SessionRole.owner;
    if (preventedSelfLockout) {
      setActiveSessionRole(SessionRole.owner);
      _lastStatusBanner =
          'Project owner self-lockout prevented; restored Owner role';
    }
    final prevRev = _revision;
    final bool detectedProjectSwitch =
        isProjectSwitch ||
        collab.sessionHash != _sessionHash ||
        _activePresetName != _lastLoadedPresetName;
    _sessionHash = collab.sessionHash;
    _lastLoadedPresetName = _activePresetName;
    final isFreshScript = _sourceCode.isEmpty || detectedProjectSwitch;
    if (detectedProjectSwitch) {
      stopAllActiveRecordingsForProjectTransition();
      _selectedClipIds.clear();
      _selectedInstrumentId = null;
      _selectedMelodicSequenceIndex = 0;
      _selectedDrumPatternIndex = 0;
      _pinnedMelodicInstrumentId = null;
      _pinnedMelodicSectionName = null;
      _pinnedDrumInstrumentId = null;
      _pinnedDrumSectionName = null;
      _cursorByteOffset = 0;
      _activeLineNumber = 1;
      arrangerSelection.clearSelection();
      clearCollabSampleCasForProjectSwitch();
      clipWarpControllerHooksExpando[this]?.clearAll();
    }
    if (isFreshScript) {
      if (!preventedSelfLockout) {
        _lastStatusBanner = null;
      }
      setHoverInfo('');
      _stemBufferMainSnapshots.clear();
      _autoState.committedLanePoints.clear();
      _ergonomics.trackOrderOverride.clear();
      _workspaceFileSources.removeWhere((k, _) => k != 'main.tona');
      _workspaceTrackFiles.removeWhere((p) => p != 'main.tona');
      _activeTrackFile = 'main.tona';
      if (collab.jjSnapshots.length == 1 &&
          collab.jjSnapshots.first.description == 'Initial Working Copy') {
        collab.jjSnapshots.clear();
        collab.createJjSnapshot(
          'Initial Working Copy',
          currentSourceCode: newCode,
        );
      }
    }
    final preservedTrackFiles =
        isFreshScript
            ? const <String>[]
            : List<String>.from(_workspaceTrackFiles);
    final preservedFileSources =
        isFreshScript
            ? const <String, String>{}
            : Map<String, String>.from(_workspaceFileSources);
    final preservedActiveFile = _activeTrackFile;
    _sourceCode = newCode;
    _workspaceFileSources['main.tona'] = newCode;
    if (workspaceFiles != null && workspaceFiles.isNotEmpty) {
      for (final MapEntry<String, String> entry in workspaceFiles.entries) {
        if (entry.key != 'main.tona' && entry.value.isNotEmpty) {
          _workspaceFileSources[entry.key] = entry.value;
        }
      }
    }
    if (!isFreshScript) {
      for (final path in preservedTrackFiles) {
        if (path != 'main.tona') {
          _stemBufferMainSnapshots[path] = _sourceCode;
        }
      }
    }
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(newCode));
    broadcastLocalSourceEditOverWsIfNeeded(newCode, baseRevision: prevRev);
    arranger.clearPendingClipUndo();
    if (bridge.isNativeFfiBound || isFreshScript) {
      arranger.onScriptLoaded(newCode, clearExistingClips: isFreshScript);
    } else if (webBridge == null) {
      arranger.onScriptLoaded(newCode, clearExistingClips: false);
    }
    _syncAllViewModelsFromLensAndSource();
    _syncWorkspaceTrackFilesFromImports();
    _applyParsedSongClipsToArranger(newCode);
    if (newCode.trim().isEmpty) {
      if (_activePresetName.isNotEmpty) {
        _activePresetName = '';
        _lastLoadedPresetName = '';
      }
      _webAudio.loadScript('bpm: ${bpm.round()}\n');
    } else {
      if (isFreshScript &&
          _lens.instruments.isEmpty &&
          _activePresetName == AppConstants.defaultStarterProjectName) {
        _activePresetName = '';
        _lastLoadedPresetName = '';
      }
      if (workspaceFiles == null || workspaceFiles.isEmpty) {
        _webAudio.loadScript(newCode);
      }
    }
    if (detectedProjectSwitch) {
      _selectedInstrumentId = null;
      _selectedMelodicSequenceIndex = 0;
      _selectedDrumPatternIndex = 0;
      _pinnedMelodicInstrumentId = null;
      _pinnedMelodicSectionName = null;
      _pinnedDrumInstrumentId = null;
      _pinnedDrumSectionName = null;
    }
    final hasExtraFiles = workspaceFiles != null && workspaceFiles.isNotEmpty;
    _dispatchCommand(<String, Object?>{
      'cmd': 'load_script',
      'code': newCode,
      'quantized': quantized,
      if (isProjectSwitch) 'is_project_switch': true,
      if (hasExtraFiles) 'workspace_files': workspaceFiles,
    });
    _dispatchCommand(const <String, Object?>{'cmd': 'get_workspace_lens'});
    if (!isFreshScript && preservedTrackFiles.isNotEmpty) {
      for (final entry in preservedFileSources.entries) {
        if (entry.key != 'main.tona') {
          _workspaceFileSources[entry.key] = entry.value;
        }
      }
      for (final path in preservedTrackFiles) {
        if (path != 'main.tona') {
          _stemBufferMainSnapshots[path] = _sourceCode;
          if (!_workspaceTrackFiles.contains(path)) {
            _workspaceTrackFiles.add(path);
          }
        }
      }
      if (_workspaceTrackFiles.contains(preservedActiveFile)) {
        _activeTrackFile = preservedActiveFile;
      }
    }
    if (_lens.instruments.isEmpty) {
      _selectedInstrumentId = null;
    } else if (_selectedInstrumentId != null &&
        !_lens.instruments.any(
          (i) => i.instrumentId == _selectedInstrumentId,
        )) {
      _selectedInstrumentId = _lens.instruments.first.instrumentId;
      deviceChain.syncFromLensAndSource(
        _lens,
        _sourceCode,
        selectedTrackId: _selectedInstrumentId,
      );
    }
    syncStoreSlicesFromCurrentState();
    final parsedBpm = _parseBpmFromSource(newCode);
    if (parsedBpm != null) {
      arranger.syncBpm(parsedBpm);
      transport.syncBpmFromScript(parsedBpm);
      _webAudio.setBpm(parsedBpm);
    }
    if (!preserveCommentPins &&
        isFreshScript &&
        !newCode.contains('// pin:') &&
        !newCode.contains('@comment')) {
      collab.clearCommentPins();
      clearReviewComments();
    }
    notifyStudioChanged();
  }

  static double? _parseBpmFromSource(String code) {
    int idx = 0;
    while (true) {
      final found = code.indexOf('bpm', idx);
      if (found < 0) return null;
      int k = found + 3;
      while (k < code.length &&
          (code.codeUnitAt(k) == 0x20 || code.codeUnitAt(k) == 0x09)) {
        k++;
      }
      if (k < code.length &&
          (code.codeUnitAt(k) == 0x3A || code.codeUnitAt(k) == 0x3D)) {
        k++;
        while (k < code.length &&
            (code.codeUnitAt(k) == 0x20 || code.codeUnitAt(k) == 0x09)) {
          k++;
        }
        int end = k;
        bool seenDot = false;
        while (end < code.length) {
          final c = code.codeUnitAt(end);
          if (c >= 0x30 && c <= 0x39) {
            end++;
          } else if (c == 0x2E && !seenDot) {
            seenDot = true;
            end++;
          } else {
            break;
          }
        }
        if (end > k) {
          final b = double.tryParse(code.substring(k, end));
          if (b != null) return b;
        }
      }
      idx = found + 3;
    }
  }

  /// Restores the exact UTF-8 source synced for a remote collaborative lane file so subsequent
  /// `surgical_edit` byte offsets stay aligned with `lastSentWsSourceByFile` after tab switches.
  void syncRemoteLaneFileSourceVerbatim(String filePath, String source) {
    final clean = filePath.trim();
    if (clean.isEmpty || clean == TonaStudioController.mainWorkspaceFile) {
      return;
    }
    _workspaceFileSources[clean] = source;
    _stemBufferMainSnapshots[clean] = _sourceCode;
  }

  void spawnTrackFile(String filePath, {String? initialSource}) {
    final clean = filePath.trim();
    if (clean.isEmpty) return;
    if (!_workspaceTrackFiles.contains(clean)) _workspaceTrackFiles.add(clean);
    final savedNonMainStems = <String, String>{
      for (final entry in _workspaceFileSources.entries)
        if (entry.key != 'main.tona' && entry.value.trim().isNotEmpty)
          entry.key: entry.value,
    };
    final existingNonEmpty =
        (_workspaceFileSources[clean]?.trim().isNotEmpty ?? false)
            ? _workspaceFileSources[clean]
            : null;
    final preservedSource = initialSource ?? existingNonEmpty;
    if (preservedSource != null) {
      _workspaceFileSources[clean] = preservedSource;
      if (clean != 'main.tona') {
        savedNonMainStems[clean] = preservedSource;
      }
    } else {
      final stem = clean.split('/').last.replaceAll('.tona', '');
      _workspaceFileSources[clean] = _buildDefaultLaneSource(stem, 'PolySynth');
    }
    _stemBufferMainSnapshots[clean] = _sourceCode;
    _activeTrackFile = clean;
    _dispatchCommand(<String, Object?>{
      'cmd': 'get_workspace_lens',
      'active_file': clean,
    });
    _workspaceFileSources.addAll(savedNonMainStems);
    if (preservedSource != null && preservedSource.trim().isNotEmpty) {
      _workspaceFileSources[clean] = preservedSource;
    }
    if (!_workspaceTrackFiles.contains(clean)) _workspaceTrackFiles.add(clean);
    _activeTrackFile = clean;
    notifyStudioChanged();
  }

  void updateActiveFileSourceCode(
    String code, {
    bool quantized = true,
    String? filePath,
    String? baseSourceOverride,
    int? baseRevisionOverride,
  }) {
    arranger.clearPendingClipUndo();
    final activeFile = filePath ?? _activeTrackFile;
    final prevCode =
        baseSourceOverride ??
        (activeFile == 'main.tona'
            ? _sourceCode
            : (_workspaceFileSources[activeFile] ?? ''));
    final prevRev = baseRevisionOverride ?? _revision;
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate && prevCode != code) {
      final pending = submitLocalCollabEditWithOt(
        oldSource: prevCode,
        newSource: code,
        relativePath: activeFile,
        baseRevision: prevRev,
      );
      if (pending == null &&
          collab.activeSessionRole == SessionRole.readOnlyViewer &&
          !collab.isProjectOwner &&
          collab.capabilityToken == null) {
        return;
      }
    }
    _workspaceFileSources[activeFile] = code;
    final stemId =
        (activeFile.startsWith('tracks/') && activeFile.endsWith('.tona'))
            ? activeFile.substring(
              'tracks/'.length,
              activeFile.length - '.tona'.length,
            )
            : null;
    if (activeFile == 'main.tona') {
      loadScript(code, quantized: quantized);
    } else {
      final prevMainSource = _sourceCode;
      final savedStems = Map<String, String>.from(_workspaceFileSources);
      if (!bridge.isNativeFfiBound) {
        _pendingEditedStemFiles.add(activeFile);
      }
      _dispatchCommand(<String, Object?>{
        'cmd': 'apply_workspace_file_edit',
        'relative_path': activeFile,
        'content': code,
      });
      if (bridge.isNativeFfiBound && _sourceCode.isNotEmpty) {
        arranger.onScriptLoaded(_sourceCode);
        if (_sourceCode != prevMainSource) {
          final loadSeq = ++_clientMutationSeq;
          _lastLoadScriptClientSeq = loadSeq;
          bridge.postIntent(
            StudioIntentEditCodeText(newText: _sourceCode),
            clientSeq: ClientSeq(loadSeq),
          );
        }
      }
      if (filePath == null) {
        _activeTrackFile = activeFile;
      }
      _workspaceFileSources
        ..addAll(savedStems)
        ..['main.tona'] = _sourceCode
        ..[activeFile] = code;
      if (bridge.isNativeFfiBound) {
        for (final k in savedStems.keys) {
          if (k != 'main.tona') {
            _stemBufferMainSnapshots[k] = _sourceCode;
          }
        }
        _stemBufferMainSnapshots[activeFile] = _sourceCode;
      }
      _applyParsedSongClipsToArranger(code, defaultTrackId: stemId);
      syncStoreSlicesFromCurrentState();
      notifyStudioChanged();
    }
  }

  void setVisualizerDeckExpanded(bool expanded) {
    _visualizerDeckExpanded = expanded;
    _videoSubsystemEnabled = expanded;
    setLiveNodeParameter('video', 'subsystem_enabled', expanded ? 1.0 : 0.0);
    notifyStudioChanged();
  }

  void setVideoSubsystemEnabled(bool enabled) {
    _videoSubsystemEnabled = enabled;
    setLiveNodeParameter('video', 'subsystem_enabled', enabled ? 1.0 : 0.0);
    _dispatchCommand(<String, Object?>{
      'cmd': 'set_video_subsystem_enabled',
      'enabled': enabled,
    });
    notifyStudioChanged();
  }

  void updateVideoOutStageLive(TonaVideoStageState newState) {
    _videoStageState = newState;
    if (videoStageNotifier.value != newState) {
      videoStageNotifier.value = newState;
    }
    if (!kIsWeb) {
      setLiveNodeParameter('video', 'bloom', newState.bloom);
      setLiveNodeParameter('video', 'kaleidoscope', newState.kaleidoscope);
      setLiveNodeParameter('video', 'reactivity', newState.reactivity);
      setLiveNodeParameter('video', 'zoom', newState.zoom);
      setLiveNodeParameter('video', 'aberration', newState.aberration);
      setLiveNodeParameter('video', 'strobe', newState.strobe);
      setLiveNodeParameter(
        'video',
        'scene_index',
        newState.scene.index.toDouble(),
      );
      setLiveNodeParameter(
        'video',
        'theme_index',
        newState.colorTheme.index.toDouble(),
      );
    }
  }

  void updateVideoOutStage(TonaVideoStageState newState) {
    updateVideoOutStageLive(newState);
    _skipNextWebAudioReloadVisualOnly = true;
    final inst =
        _lens.instruments.where((i) => i.moduleType == 'VideoOut').firstOrNull;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'update_video_out_stage',
      'var_name': inst?.instrumentId ?? 'stage',
      'scene': newState.scene.tag,
      'spectrum_mode': newState.spectrumMode.tag,
      'scope_mode': newState.scopeMode.tag,
      'color_theme': newState.colorTheme.tag,
      'mirror_mode': newState.mirrorMode.tag,
      'bloom': newState.bloom,
      'strobe': newState.strobe,
    });
    notifyStudioChanged();
  }

  Future<void> retrySave() async {
    _recordStudioEvent(const <String, Object?>{'event_kind': 'retry_save'});
    updateSaveState(const SaveState.saving());
    _dispatchCommand(const <String, Object?>{'cmd': 'retry_save'});
    notifyStudioChanged();
  }

  Future<void> syncOutbox() async {
    _recordStudioEvent(const <String, Object?>{'event_kind': 'sync_outbox'});
    _dispatchCommand(const <String, Object?>{'cmd': 'sync_outbox'});
    notifyStudioChanged();
  }

  // Device Chain View Model Delegates
  MacroRackRoutingMode get activeMacroRackMode =>
      deviceChain.activeMacroRackMode;
  double get activeDeviceDrive => deviceChain.activeDeviceDrive;
  double get activeDeviceResonance => deviceChain.activeDeviceResonance;
  double get activeDeviceReverbMix => deviceChain.activeDeviceReverbMix;
  double get activeTrackFilterCutoffHz => deviceChain.activeTrackFilterCutoffHz;
  double get activeAdsrAttackNorm => deviceChain.activeAdsrAttackNorm;
  double get activeAdsrDecayNorm => deviceChain.activeAdsrDecayNorm;
  double get activeAdsrSustainNorm => deviceChain.activeAdsrSustainNorm;
  double get activeAdsrReleaseNorm => deviceChain.activeAdsrReleaseNorm;
  int get activeAdsrAttackMs => deviceChain.activeAdsrAttackMs;
  int get activeAdsrDecayMs => deviceChain.activeAdsrDecayMs;
  double get activeAdsrSustainDb => deviceChain.activeAdsrSustainDb;
  int get activeAdsrReleaseMs => deviceChain.activeAdsrReleaseMs;
  double get activeEqLowShelfFreqNorm => deviceChain.activeEqLowShelfFreqNorm;
  double get activeEqLowShelfGainNorm => deviceChain.activeEqLowShelfGainNorm;
  String get activeSynthWaveform => deviceChain.activeSynthWaveform;
  double get activeSynthWavetablePos => deviceChain.activeSynthWavetablePos;
  double get activeReverbDecaySec => deviceChain.activeReverbDecaySec;
  bool isModuleBypassed(String id) => deviceChain.isModuleBypassed(id);

  TrackId resolveTrackIdForDevice(String trackOrDeviceId) {
    final direct = int.tryParse(trackOrDeviceId);
    if (direct != null) return TrackId(direct);

    final trimmed = trackOrDeviceId.trim();
    if (trimmed.isNotEmpty) {
      final strips = arrangementTrackStrips;
      final idx = strips.indexWhere((s) => s.trackId == trimmed);
      if (idx >= 0) return TrackId(idx + 1);
      final instIdx = lens.instruments.indexWhere(
        (i) => i.instrumentId == trimmed,
      );
      if (instIdx >= 0) return TrackId(instIdx + 1);
      final mixerTrack =
          store.tracksMixerSlice?.tracks
              .where((t) => t.name == trimmed)
              .firstOrNull;
      if (mixerTrack != null) return mixerTrack.id;
    }

    final sel = selectedArrangementTrackId ?? selectedInstrumentId;
    if (sel != null) {
      final parsedSel = int.tryParse(sel);
      if (parsedSel != null) return TrackId(parsedSel);
      final strips = arrangementTrackStrips;
      final idx = strips.indexWhere((s) => s.trackId == sel);
      if (idx >= 0) return TrackId(idx + 1);
      final instIdx = lens.instruments.indexWhere((i) => i.instrumentId == sel);
      if (instIdx >= 0) return TrackId(instIdx + 1);
    }

    final slice = store.devicesSlice;
    if (slice != null) {
      for (final t in slice.trackDevices) {
        if (t.devices.any(
          (d) =>
              d.id.value.toString() == trackOrDeviceId ||
              d.deviceType.toLowerCase() == trackOrDeviceId.toLowerCase(),
        )) {
          return t.trackId;
        }
      }
      if (slice.trackDevices.isNotEmpty) {
        return slice.trackDevices.first.trackId;
      }
    }

    for (int i = 0; i < trackOrDeviceId.length; i++) {
      final c = trackOrDeviceId.codeUnitAt(i);
      if (c >= 0x30 && c <= 0x39) {
        int end = i + 1;
        while (end < trackOrDeviceId.length &&
            trackOrDeviceId.codeUnitAt(end) >= 0x30 &&
            trackOrDeviceId.codeUnitAt(end) <= 0x39) {
          end++;
        }
        final parsed = int.tryParse(trackOrDeviceId.substring(i, end));
        if (parsed != null) return TrackId(parsed);
        break;
      }
    }

    return const TrackId(1);
  }

  DeviceId resolveDeviceIdForModule(
    String id,
    TrackId trackId, {
    int? deviceIndex,
  }) {
    if (deviceIndex != null) {
      final slice = store.devicesSlice;
      if (slice != null) {
        final trackEntry =
            slice.trackDevices.where((t) => t.trackId == trackId).firstOrNull;
        if (trackEntry != null &&
            deviceIndex >= 0 &&
            deviceIndex < trackEntry.devices.length) {
          return trackEntry.devices[deviceIndex].id;
        }
      }
      return DeviceId(deviceIndex + 100);
    }
    final direct = int.tryParse(id);
    if (direct != null) return DeviceId(direct);

    final slice = store.devicesSlice;
    if (slice != null) {
      final trackEntry =
          slice.trackDevices.where((t) => t.trackId == trackId).firstOrNull;
      if (trackEntry != null) {
        final dev =
            trackEntry.devices
                .where((d) => d.deviceType.toLowerCase() == id.toLowerCase())
                .firstOrNull;
        if (dev != null) return dev.id;
      }
    }

    return DeviceId(id.hashCode.abs() % 100000);
  }

  void toggleModuleBypass(
    String id, {
    TrackId? trackId,
    DeviceId? deviceId,
    int? deviceIndex,
    bool? bypass,
  }) {
    deviceChain.toggleModuleBypass(id);
    setLiveNodeParameter(
      id,
      StudioParamKeys.bypass,
      (bypass ?? isModuleBypassed(id))
          ? StudioParamBounds.maxUnit
          : StudioParamBounds.minUnit,
    );
    final targetTrackId = trackId ?? resolveTrackIdForDevice(id);
    final targetDeviceId =
        deviceId ??
        resolveDeviceIdForModule(id, targetTrackId, deviceIndex: deviceIndex);
    postIntent(
      StudioIntentToggleDeviceBypass(
        trackId: targetTrackId,
        deviceId: targetDeviceId,
      ),
    );
  }

  void insertEffect({
    required String instrumentId,
    String? effectId,
    String? effectModule,
    int? slotIndex,
  }) {
    deviceChain.insertEffect(
      instrumentId: instrumentId,
      effectId: effectId,
      effectModule: effectModule,
      slotIndex: slotIndex,
    );
  }

  void insertEffectIntoTrack({
    required String trackId,
    String? effectId,
    String? effectModule,
    int slotIndex = -1,
  }) {
    _recordStudioEvent(<String, Object?>{
      'event_kind': 'insert_effect_into_track',
      'track_id': trackId,
      'effect_module': effectModule ?? effectId ?? 'effect',
      'slot_index': slotIndex,
    });
    deviceChain.insertEffectIntoTrack(
      trackId: trackId,
      effectId: effectId,
      effectModule: effectModule,
      slotIndex: slotIndex,
    );
  }

  void removeEffect({required String instrumentId, required String effectId}) {
    deviceChain.removeEffect(instrumentId: instrumentId, effectId: effectId);
  }

  void spawnInstrument({required String varName, required String moduleType}) {
    final cleanName = varName.trim();
    if (cleanName.isEmpty) return;
    final lanePath = 'tracks/$cleanName.tona';
    final template = _buildDefaultLaneSource(cleanName, moduleType);
    final savedFiles = Map<String, String>.from(_workspaceFileSources);
    if (!_workspaceTrackFiles.contains(lanePath)) {
      _workspaceTrackFiles.add(lanePath);
    }
    _workspaceFileSources.putIfAbsent(lanePath, () => template);
    if (!kIsWeb &&
        !bridge.isNativeFfiBound &&
        !_sourceCode.contains('$cleanName =') &&
        !_sourceCode.contains('let $cleanName') &&
        !_sourceCode.contains('synth $cleanName')) {
      final decl = template;
      _sourceCode =
          _sourceCode.endsWith('\n')
              ? '$_sourceCode$decl'
              : '$_sourceCode\n$decl';
      _workspaceFileSources['main.tona'] = _sourceCode;
      _revision++;
    }
    _selectedInstrumentId = cleanName;
    deviceChain.spawnInstrument(varName: cleanName, moduleType: moduleType);
    final trimmedModule = moduleType.trim();
    if (trimmedModule.startsWith('Sample(') ||
        trimmedModule.toLowerCase() == 'sample' ||
        trimmedModule.toLowerCase() == 'sampler') {
      final extractedChops = SampleChopLens.extractFromScript(_sourceCode);
      detailEditor.setSampleChops(extractedChops);
      final matchIdx = extractedChops.indexWhere(
        (SampleChopLens c) =>
            c.instrumentId.toLowerCase() == cleanName.toLowerCase(),
      );
      if (matchIdx >= 0) {
        selectSampleChop(matchIdx);
      }
    }
    for (final entry in savedFiles.entries) {
      _workspaceFileSources.putIfAbsent(entry.key, () => entry.value);
    }
    if (!_workspaceTrackFiles.contains(lanePath)) {
      _workspaceTrackFiles.add(lanePath);
    }
    if ((_workspaceFileSources[lanePath]?.trim().isEmpty ?? true)) {
      _workspaceFileSources[lanePath] = template;
    }
    _ensureTrackPresentInTimelineAndLens(cleanName, moduleType);
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  void addTrack(String name, {String? moduleType, String trackType = 'Synth'}) {
    final clean = name.trim();
    if (clean.isEmpty) return;
    final resolvedModule =
        moduleType ??
        (trackType.toLowerCase().contains('drum')
            ? 'DrumMachine'
            : (trackType.toLowerCase().contains('sample') ||
                    trackType.toLowerCase().contains('audio')
                ? 'Sampler'
                : 'PolySynth'));
    spawnInstrument(varName: clean, moduleType: resolvedModule);
  }

  List<ArrangementClipBlock> get arrangementClips {
    final seenIds = <String>{};
    final out = <ArrangementClipBlock>[];
    for (final strip in arrangementTrackStrips) {
      for (final c in arranger.clipsForTrack(strip.trackId)) {
        if (seenIds.add(c.clipId)) out.add(c);
      }
    }
    for (final inst in _lens.instruments) {
      for (final c in arranger.clipsForTrack(inst.instrumentId)) {
        if (seenIds.add(c.clipId)) out.add(c);
      }
    }
    for (final path in _workspaceTrackFiles) {
      if (path.startsWith('tracks/') && path.endsWith('.tona')) {
        final tid = path.substring(
          'tracks/'.length,
          path.length - '.tona'.length,
        );
        for (final c in arranger.clipsForTrack(tid)) {
          if (seenIds.add(c.clipId)) out.add(c);
        }
      }
    }
    return out;
  }

  void _ensureTrackPresentInTimelineAndLens(String trackId, String moduleType) {
    final existsInLens = _lens.instruments.any(
      (i) => i.instrumentId == trackId,
    );
    if (!existsInLens) {
      final declLine = 1 + '\n'.allMatches(_sourceCode).length;
      final newInst = InstrumentRoutingLens(
        instrumentId: trackId,
        moduleType: moduleType,
        declarationSpan: SourceByteSpan(
          startByte: _sourceCode.length,
          endByte: _sourceCode.length,
          line: declLine,
          column: 1,
        ),
        pipeSpan: null,
        effects: const [],
      );
      _lens = TonaDocumentLens(
        bpm: _lens.bpm,
        scale: _lens.scale,
        root: _lens.root,
        scalePitches: _lens.scalePitches,
        chromaticPitches: _lens.chromaticPitches,
        inCodeValues: _lens.inCodeValues,
        melodicSequences: _lens.melodicSequences,
        drumPatterns: _lens.drumPatterns,
        instruments: <InstrumentRoutingLens>[..._lens.instruments, newInst],
        sections: _lens.sections,
        diagnostics: _lens.diagnostics,
        semanticTokens: _lens.semanticTokens,
      );
    }
  }

  String _buildDefaultLaneSource(String trackId, String moduleType) {
    final trimmed = moduleType.trim();
    final lowerMod = trimmed.toLowerCase();
    final isDrum = lowerMod.contains('drum') && !trimmed.startsWith('Sample(');
    final isSample = lowerMod == 'sample' || lowerMod == 'sampler';
    final isClap = lowerMod == 'clap' || lowerMod == 'clapplugin';
    final isVst3 = const {
      'vst3',
      'vst3plugin',
      'sandboxedvst3',
    }.contains(lowerMod);
    final decl =
        trimmed.startsWith('Sample("') && trimmed.endsWith('")')
            ? '$trackId = $trimmed'
            : switch ((isClap, isVst3, isSample, isDrum)) {
              (true, _, _, _) =>
                '$trackId = Clap("TonaRack.clap", cutoff: 2.2khz, res: 0.35, detune: 0.18, drive: 0.20)',
              (_, true, _, _) =>
                '$trackId = Vst3("TonaRack.vst3", cutoff: 1.8khz, res: 0.40, detune: 0.22, release: 350ms)',
              (_, _, true, _) => '$trackId = Sample()',
              (_, _, _, true) => '$trackId = Drum(#kick)',
              _ => '$trackId = $trimmed()',
            };
    return '$decl\n';
  }

  ({int line, int? byteOffset}) _resolveTrackDeclarationInActiveFile(
    String trackId,
  ) {
    final src = activeFileSourceCode;
    final lines = src.split('\n');
    int runningByte = 0;
    for (int i = 0; i < lines.length; i++) {
      final lineText = lines[i].trimLeft();
      if (TonaStudioControllerDelegates._lineDeclaresTrackIdent(
            lineText,
            trackId,
          ) ||
          lineText.startsWith('$trackId.') ||
          lineText.startsWith('$trackId:')) {
        return (line: i + 1, byteOffset: runningByte);
      }
      runningByte += lines[i].length + 1;
    }
    if (_activeTrackFile == 'main.tona') {
      final inst =
          _lens.instruments.where((i) => i.instrumentId == trackId).firstOrNull;
      if (inst != null && inst.declarationSpan.line >= 1) {
        return (
          line: inst.declarationSpan.line,
          byteOffset:
              inst.declarationSpan.endByte > 0
                  ? TonaCodeMap.utf16OffsetFromUtf8Byte(
                    _sourceCode,
                    inst.declarationSpan.startByte,
                  )
                  : null,
        );
      }
    }
    return (line: 1, byteOffset: 0);
  }
}

/// Snapshot entry in the Jujutsu (`jj`) operation log (`collab.jjOperationLog`).
class JjOperationEntry {
  const JjOperationEntry({
    required this.sourceSnapshot,
    this.opId = 0,
    this.changeId = '',
    this.commitId = '',
    this.description = 'Studio Edit',
    this.timestampUnixMs = 0,
  });

  final String sourceSnapshot;
  final int opId;
  final String changeId;
  final String commitId;
  final String description;
  final int timestampUnixMs;

  String get code => sourceSnapshot;
  String get source => sourceSnapshot;
}

final Expando<List<JjOperationEntry>> _collabJjOpLogExpando =
    Expando<List<JjOperationEntry>>('collabJjOperationLog');

extension CollabViewModelJjOperationLogExt on CollabViewModel {
  List<JjOperationEntry> get jjOperationLog =>
      _collabJjOpLogExpando[this] ??= <JjOperationEntry>[];
}

final class _StudioTrackErgonomicsState {
  final Map<String, double> customTrackHeights = <String, double>{};
  final Set<String> collapsedFolderBuses = <String>{};
  final List<String> trackOrderOverride = <String>[];
  final Set<String> multiSelectedTrackIds = <String>{};
  String? multiSelectAnchorTrackId;
}

final Expando<_StudioTrackErgonomicsState> _trackErgonomicsByController =
    Expando<_StudioTrackErgonomicsState>('tonaTrackErgonomicsState');

/// Track-level ergonomics: custom lane heights, instrument swapping, drag-reorder,
/// folder buses, non-destructive freeze/unfreeze, full-fidelity duplicate, and
/// mid-song meter changes (`M39.6`).
extension TonaStudioControllerTrackErgonomicsExt on TonaStudioController {
  static const double minTrackRowHeightPx = 44.0;
  static const double maxTrackRowHeightPx = 240.0;

  _StudioTrackErgonomicsState get _ergonomics =>
      _trackErgonomicsByController[this] ??= _StudioTrackErgonomicsState();

  double? customTrackHeightFor(String trackId) =>
      _ergonomics.customTrackHeights[trackId];

  void setCustomTrackHeight(String trackId, double heightPx) {
    final clamped =
        heightPx.clamp(minTrackRowHeightPx, maxTrackRowHeightPx).toDouble();
    final prev = _ergonomics.customTrackHeights[trackId];
    if (prev != null && (prev - clamped).abs() < 0.25) return;
    _ergonomics.customTrackHeights[trackId] = clamped;
    notifyStudioChanged();
  }

  void resetCustomTrackHeight(String trackId) {
    if (_ergonomics.customTrackHeights.remove(trackId) != null) {
      notifyStudioChanged();
    }
  }

  /// Sets every track in [trackIds] to [heightPx] uniformly (Ableton `Alt+Drag` resize).
  void setAllCustomTrackHeights(Iterable<String> trackIds, double heightPx) {
    final clamped =
        heightPx.clamp(minTrackRowHeightPx, maxTrackRowHeightPx).toDouble();
    bool changed = false;
    for (final id in trackIds) {
      final prev = _ergonomics.customTrackHeights[id];
      if (prev == null || (prev - clamped).abs() >= 0.25) {
        _ergonomics.customTrackHeights[id] = clamped;
        changed = true;
      }
    }
    if (changed) notifyStudioChanged();
  }

  /// Scales all active per-track custom height overrides by [factor] alongside vertical zoom.
  void scaleCustomTrackHeights(double factor) {
    if (!factor.isFinite || factor <= 0.0) return;
    if (_ergonomics.customTrackHeights.isEmpty) return;
    for (final key in _ergonomics.customTrackHeights.keys.toList()) {
      final cur = _ergonomics.customTrackHeights[key]!;
      _ergonomics.customTrackHeights[key] =
          (cur * factor)
              .clamp(minTrackRowHeightPx, maxTrackRowHeightPx)
              .toDouble();
    }
    notifyStudioChanged();
  }

  /// Clears all per-track custom height overrides so every track tracks `trackVerticalZoom`.
  void resetAllCustomTrackHeights() {
    if (_ergonomics.customTrackHeights.isNotEmpty) {
      _ergonomics.customTrackHeights.clear();
      notifyStudioChanged();
    }
  }

  /// Toggles all track heights between default (`56 px`) and fit-to-viewport (`H` shortcut).
  void toggleOptimizeTrackHeights({
    required double viewportHeightPx,
    double baseRowHeightPx = AppConstants.arrangementTrackRowHeight,
  }) {
    final strips = visibleOrderedTrackStrips();
    final count = math.max(1, strips.length);
    final safeBase = baseRowHeightPx > 1.0 ? baseRowHeightPx : 56.0;
    final usableH = math.max(
      minTrackRowHeightPx,
      viewportHeightPx - (count * 0.8) - 28.0,
    );
    final targetRowH = (usableH / count).clamp(minTrackRowHeightPx, 160.0);
    final targetZoom = (targetRowH / safeBase).clamp(0.5, 4.0);
    final alreadyOptimized =
        _ergonomics.customTrackHeights.isEmpty &&
        (arranger.trackVerticalZoom - targetZoom).abs() < 0.06 &&
        (arranger.trackVerticalZoom - 1.0).abs() >= 0.06;
    _ergonomics.customTrackHeights.clear();
    arranger.setTrackVerticalZoom(alreadyOptimized ? 1.0 : targetZoom);
    notifyStudioChanged();
  }

  /// Toggles all tracks between folded compact (`44 px`) and default height (`Alt+U`).
  void toggleFoldAllTracks({
    double baseRowHeightPx = AppConstants.arrangementTrackRowHeight,
  }) {
    final safeBase = baseRowHeightPx > 1.0 ? baseRowHeightPx : 56.0;
    final foldedZoom = (minTrackRowHeightPx / safeBase).clamp(0.5, 1.0);
    final isFolded =
        _ergonomics.customTrackHeights.isEmpty &&
        (arranger.trackVerticalZoom - foldedZoom).abs() < 0.04;
    _ergonomics.customTrackHeights.clear();
    arranger.setTrackVerticalZoom(isFolded ? 1.0 : foldedZoom);
    notifyStudioChanged();
  }

  /// Ordered tracks honoring any drag-to-reorder sequence, clustering folder bus members
  /// directly beneath their parent folder bus, and hiding collapsed folder children.
  List<ArrangementTrackStrip> visibleOrderedTrackStrips([
    List<ArrangementTrackStrip>? sourceStrips,
  ]) {
    final base = List<ArrangementTrackStrip>.from(
      sourceStrips ?? arrangementTrackStrips,
    );
    final order = _ergonomics.trackOrderOverride;
    if (order.isNotEmpty) {
      base.sort((ArrangementTrackStrip a, ArrangementTrackStrip b) {
        final ia = order.indexOf(a.trackId);
        final ib = order.indexOf(b.trackId);
        if (ia >= 0 && ib >= 0) return ia.compareTo(ib);
        if (ia >= 0) return -1;
        if (ib >= 0) return 1;
        return 0;
      });
    } else {
      final groups = folderBusChildrenMap;
      if (groups.isNotEmpty) {
        final byLower = <String, ArrangementTrackStrip>{
          for (final strip in base) strip.trackId.toLowerCase(): strip,
        };
        final emittedLower = <String>{};
        final visitingGroups = <String>{};
        final clustered = <ArrangementTrackStrip>[];
        String canonicalGroupKey(String id) {
          final low = id.toLowerCase();
          return groups.keys.firstWhere(
            (String k) => k.toLowerCase() == low,
            orElse: () => id,
          );
        }

        String rootAncestorBusFor(String trackOrBusId) {
          String root = trackOrBusId;
          final seen = <String>{trackOrBusId.toLowerCase()};
          String? p = parentFolderBusForTrack(root);
          while (p != null && seen.add(p.toLowerCase())) {
            root = p;
            p = parentFolderBusForTrack(root);
          }
          return canonicalGroupKey(root);
        }

        void emitGroup(String busId) {
          final canonicalBus = canonicalGroupKey(busId);
          final busLower = canonicalBus.toLowerCase();
          if (!visitingGroups.add(busLower)) return;
          final busStrip = byLower[busLower];
          if (busStrip != null && emittedLower.add(busLower)) {
            clustered.add(busStrip);
          }
          final members = groups[canonicalBus] ?? const <String>[];
          for (final member in members) {
            final memberLower = member.toLowerCase();
            if (isFolderBusTrack(member)) {
              emitGroup(member);
            } else {
              final memberStrip = byLower[memberLower];
              if (memberStrip != null && emittedLower.add(memberLower)) {
                clustered.add(memberStrip);
              }
            }
          }
          visitingGroups.remove(busLower);
        }

        for (final strip in base) {
          final lower = strip.trackId.toLowerCase();
          if (emittedLower.contains(lower)) continue;
          final parentBus = parentFolderBusForTrack(strip.trackId);
          if (parentBus != null) {
            emitGroup(rootAncestorBusFor(parentBus));
          } else if (isFolderBusTrack(strip.trackId)) {
            emitGroup(rootAncestorBusFor(strip.trackId));
          } else if (emittedLower.add(lower)) {
            clustered.add(strip);
          }
        }
        base
          ..clear()
          ..addAll(clustered);
      }
    }
    return base
        .where(
          (ArrangementTrackStrip s) =>
              !isTrackHiddenByCollapsedFolder(s.trackId),
        )
        .toList(growable: false);
  }

  /// Projects `<bus> = Bus(child1, child2)` and scoped `kit { }` groups from Rust `TonaDocumentLens`,
  /// falling back to multi-line `Bus(...)` scanning only before the initial lens sync completes.
  Map<String, List<String>> get folderBusChildrenMap {
    if (_lens.trackGroups.isNotEmpty) {
      return <String, List<String>>{
        for (final TrackGroupLens g in _lens.trackGroups)
          if (g.busId.isNotEmpty && g.members.isNotEmpty) g.busId: g.members,
      };
    }
    if (_lens.instruments.isNotEmpty ||
        _lens.sections.isNotEmpty ||
        _lens.mixRows.isNotEmpty) {
      return const <String, List<String>>{};
    }
    return _scanFolderBusesFromRawSource(_sourceCode);
  }

  void swapTrackInstrument(
    String trackId,
    String instrumentExpr, {
    bool pinFx = true,
  }) {
    final cleanId = trackId.trim();
    final cleanExpr = instrumentExpr.trim();
    if (cleanId.isEmpty || cleanExpr.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'swap_track_instrument',
      'track_id': cleanId,
      'instrument_expr': cleanExpr,
      'pin_fx': pinFx,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  void duplicateTrackFullFidelity(String trackId) {
    final cleanId = trackId.trim();
    if (cleanId.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'duplicate_track',
      'track_id': cleanId,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  void reorderTrackToIndex(String trackId, int newIndex) {
    final cleanId = trackId.trim();
    if (cleanId.isEmpty) return;
    final currentOrder =
        _ergonomics.trackOrderOverride.isNotEmpty
            ? List<String>.from(_ergonomics.trackOrderOverride)
            : arrangementTrackStrips.map((s) => s.trackId).toList();
    final fromIdx = currentOrder.indexOf(cleanId);
    if (fromIdx >= 0 && currentOrder.length >= 2) {
      final toIdx = newIndex.clamp(0, currentOrder.length - 1);
      if (fromIdx != toIdx) {
        final moved = currentOrder.removeAt(fromIdx);
        currentOrder.insert(toIdx, moved);
        _ergonomics.trackOrderOverride
          ..clear()
          ..addAll(currentOrder);
      }
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'reorder_track',
      'track_id': cleanId,
      'new_index': newIndex,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }
}
