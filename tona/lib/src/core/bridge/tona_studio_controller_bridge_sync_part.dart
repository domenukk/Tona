part of 'tona_studio_controller.dart';

extension TonaStudioControllerBridgeSyncExt on TonaStudioController {
  void _applyLoadScriptBridgeResponse(Map<String, dynamic> resp) {
    if (resp['lens'] is Map<String, dynamic> &&
        (resp['lens'] as Map<String, dynamic>).isNotEmpty) {
      _lens = TonaDocumentLens.fromJson(resp['lens'] as Map<String, dynamic>);
    }
    Map<String, dynamic>? metadata;
    if (resp['studio_state'] is Map<String, dynamic>) {
      final st = resp['studio_state'] as Map<String, dynamic>;
      if (st['metadata'] is Map<String, dynamic>) {
        metadata = st['metadata'] as Map<String, dynamic>;
      }
      _syncFromRustStudioState(st);
    }
    _syncAllViewModelsFromLensAndSource(metadata: metadata);
  }

  void _applySyncedRemoteSourceAndLens(
    String newSource,
    TonaDocumentLens incomingLens,
  ) {
    _sourceCode = newSource;
    _stemBufferMainSnapshots.clear();
    _workspaceFileSources['main.tona'] = _sourceCode;
    lastSentWsSourceByFile['main.tona'] = _sourceCode;
    syncLastSentMainSource(_sourceCode);
    if (incomingLens.instruments.isNotEmpty ||
        incomingLens.sections.isNotEmpty ||
        incomingLens.mixRows.isNotEmpty ||
        incomingLens.inCodeValues.isNotEmpty) {
      _lens = incomingLens;
    }
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    arranger.onScriptLoaded(_sourceCode);
    _applyParsedSongClipsToArranger(_sourceCode);
    final parsedBpm = TonaStudioControllerIoScriptDelegates._parseBpmFromSource(
      _sourceCode,
    );
    if (parsedBpm != null) {
      arranger.syncBpm(parsedBpm);
      transport.syncBpmFromScript(parsedBpm);
      _webAudio.setBpm(parsedBpm);
    }
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'load_script',
        'code': _sourceCode,
        'quantized': true,
        'revision': _revision,
        'is_remote': true,
      });
      _applyLoadScriptBridgeResponse(resp);
      final wsResp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'get_workspace_lens',
        'active_file': _activeTrackFile,
      });
      _applyBridgeResponse(wsResp);
    } else if (webBridge != null) {
      unawaited(
        webBridge!
            .executeCommand(<String, dynamic>{
              'cmd': 'load_script',
              'code': _sourceCode,
              'quantized': true,
              'revision': _revision,
              'is_remote': true,
            })
            .then((Map<String, dynamic> resp) {
              _applyLoadScriptBridgeResponse(resp);
              syncStoreSlicesFromCurrentState();
              notifyStudioChanged();
            })
            .catchError(
              (Object err) => debugPrint(
                '[TonaStudioCollab] Failed to sync remote script on webBridge: $err',
              ),
            ),
      );
    }
    _syncAllViewModelsFromLensAndSource();
    _syncWorkspaceTrackFilesFromImports();
    syncStoreSlicesFromCurrentState();
    _webAudio.loadScript(_sourceCode);
    _sequencer.syncLensParameters(
      _lens,
      _webAudio,
      activeSection: _telemetry.activeSection,
      sampleChops: detailEditor.sampleChops,
      sourceCode: _sourceCode,
    );
  }

  void applyRemoteCollabSessionSource(CollabSessionView session) {
    _sessionHash = session.sessionHash;
    final bool hasUnackedMainEdit = unackedLocalCollabEdits.any((
      PendingLocalCollabEdit e,
    ) {
      final String rel = e.relativePath.trim();
      return rel.isEmpty || rel == 'main.tona' || rel == 'main.vs';
    });
    final pendingSeed = pendingShareSessionSeed;
    final bool matchesPendingShareSeed =
        pendingSeed != null &&
        pendingSeed.sessionId == session.sessionHash &&
        pendingSeed.source.trim().isNotEmpty;
    final bool hasRemotePeers = session.peers.any(
      (PeerPresence p) => p.peerId.isNotEmpty && p.peerId != localPeerId,
    );
    final bool remoteLooksUnseededForShare =
        matchesPendingShareSeed &&
        session.revision <= 1 &&
        !hasRemotePeers &&
        (session.source.trim().isEmpty ||
            session.lens.instruments.isEmpty ||
            session.source != pendingSeed.source);
    final bool remoteIsUntouchedStarter =
        session.revision == 0 ||
        session.source.trim().isEmpty ||
        (session.revision == 1 &&
            session.source.trim() == AppConstants.defaultStarterScript.trim());
    if (remoteLooksUnseededForShare ||
        (remoteIsUntouchedStarter &&
            _sourceCode.trim().isNotEmpty &&
            session.source != _sourceCode &&
            (_jjOpCount > 0 ||
                _sourceCode.trim() !=
                    AppConstants.defaultStarterScript.trim()))) {
      final String seedSource =
          matchesPendingShareSeed ? pendingSeed.source : _sourceCode;
      final Map<String, String> seedFiles =
          matchesPendingShareSeed
              ? pendingSeed.files
              : const <String, String>{};
      if (!matchesPendingShareSeed) {
        clearPendingShareSessionSeed(session.sessionHash);
      }
      collab.seedInitialSessionSource(seedSource);
      syncLastSentMainSource(seedSource);
      if (!hasUnackedMainEdit && session.source != seedSource) {
        collab.sendWsMessage(<String, dynamic>{
          'type': 'submit_edit',
          'base_revision': session.revision,
          'new_source': seedSource,
          'description': 'Initial shared session state',
        });
      }
      for (final MapEntry<String, String> entry in seedFiles.entries) {
        if (entry.key == 'main.tona' ||
            entry.key == 'main.vs' ||
            entry.value.trim().isEmpty) {
          continue;
        }
        final String remoteFileVal = session.files[entry.key] ?? '';
        if (remoteFileVal != entry.value) {
          submitLocalCollabEditWithOt(
            oldSource: remoteFileVal,
            newSource: entry.value,
            relativePath: entry.key,
            baseRevision: session.revision,
          );
        }
      }
      return;
    }
    if (matchesPendingShareSeed) {
      clearPendingShareSessionSeed(session.sessionHash);
      for (final MapEntry<String, String> entry in pendingSeed.files.entries) {
        if (entry.key == 'main.tona' ||
            entry.key == 'main.vs' ||
            entry.value.trim().isEmpty) {
          continue;
        }
        final String remoteFileVal = session.files[entry.key] ?? '';
        if (remoteFileVal != entry.value) {
          submitLocalCollabEditWithOt(
            oldSource: remoteFileVal,
            newSource: entry.value,
            relativePath: entry.key,
            baseRevision: session.revision,
          );
        }
      }
    }
    if (hasUnackedMainEdit) {
      return;
    }
    if (session.revision > 0) _revision = session.revision;
    collab.seedInitialSessionSource(
      session.source.trim().isNotEmpty ? session.source : _sourceCode,
    );
    if (session.source.trim().isEmpty || session.source == _sourceCode) return;
    isApplyingRemoteWsUpdate = true;
    try {
      _revision = session.revision;
      _sha256Hex = session.sha256Hex;
      _applySyncedRemoteSourceAndLens(session.source, session.lens);
    } finally {
      isApplyingRemoteWsUpdate = false;
    }
  }

  void applyRemoteCollabEditApplied(EditAppliedBridgeEvent event) {
    if (event.revision > 1) {
      clearPendingShareSessionSeed();
    }
    final oldSource = _sourceCode;
    _revision = event.revision;
    _sha256Hex = event.sha256Hex;
    collab.recordRemoteOrHistoryJjSnapshot(
      revision: event.revision,
      sha256Hex: event.sha256Hex,
      authorPeerId: event.authorPeerId,
      description: event.description,
      source: event.source,
      previousSource: oldSource != event.source ? oldSource : null,
      jjChangeId: event.jjChangeId,
      jjCommitId: event.jjCommitId,
      jjUnifiedDiff: event.jjUnifiedDiff,
    );
    if (event.source.isEmpty || event.source == _sourceCode) {
      syncLastSentMainSource(_sourceCode);
      return;
    }
    isApplyingRemoteWsUpdate = true;
    try {
      rebaseCommentLinesOnRemoteEdit(
        oldSource: oldSource,
        newSource: event.source,
        startByte: event.rebasedStartByte,
        endByte: event.rebasedEndByte,
        replacementText: event.replacementText,
      );
      final startU16 = TonaStudioControllerDelegates.utf16OffsetFromUtf8Byte(
        oldSource,
        event.rebasedStartByte,
      );
      final endU16 = TonaStudioControllerDelegates.utf16OffsetFromUtf8Byte(
        oldSource,
        event.rebasedEndByte,
      );
      if (_cursorByteOffset >= endU16) {
        final delta = event.replacementText.length - (endU16 - startU16);
        _cursorByteOffset = (_cursorByteOffset + delta).clamp(
          0,
          event.source.length,
        );
      } else if (_cursorByteOffset > startU16) {
        _cursorByteOffset = (startU16 + event.replacementText.length).clamp(
          0,
          event.source.length,
        );
      }
      _activeLineNumber =
          1 +
          '\n'.allMatches(event.source.substring(0, _cursorByteOffset)).length;
      _applySyncedRemoteSourceAndLens(event.source, event.lens);
    } finally {
      isApplyingRemoteWsUpdate = false;
    }
  }

  void _applyBridgeResponse(Map<String, dynamic> json) {
    final applyGen = ++_bridgeApplyGeneration;
    final status = (json['status'] as String?) ?? '';
    switch (status) {
      case 'document_updated':
        final prevRev = _revision;
        final prevCode = _sourceCode;
        if (json['_explicit_load'] != true || _sourceCode.isEmpty) {
          _sourceCode = (json['code'] as String?) ?? _sourceCode;
        }
        _holdingLastKnownGood = json['holding_last_known_good'] == true;
        _lastBridgeSyncedSource = _sourceCode;
        _workspaceFileSources['main.tona'] = _sourceCode;
        if (_pendingEditedStemFiles.isNotEmpty) {
          for (final stemFile in _pendingEditedStemFiles) {
            _stemBufferMainSnapshots[stemFile] = _sourceCode;
          }
          _pendingEditedStemFiles.clear();
        }
        if (_pendingLaneFormatFile != null) {
          _stemBufferMainSnapshots.remove(_pendingLaneFormatFile);
        }
        if (_activeTrackFile == 'main.tona') {
          _workspaceFileSources[_activeTrackFile] = _sourceCode;
        } else if (_pendingLaneFormatFile != _activeTrackFile &&
            _stemBufferMainSnapshots[_activeTrackFile] == prevCode) {
          _stemBufferMainSnapshots[_activeTrackFile] = _sourceCode;
        }
        final incomingRev = (json['revision'] as num?)?.toInt();
        if (incomingRev != null) {
          _revision =
              (_sourceCode != prevCode && incomingRev <= prevRev)
                  ? prevRev + 1
                  : math.max(_revision, incomingRev);
        }
        if (bridge.isNativeFfiBound &&
            json['_explicit_load'] != true &&
            json['_undo_redo_sync'] != true &&
            _sourceCode.isNotEmpty &&
            _sourceCode != prevCode) {
          final syncSeq = ++_clientMutationSeq;
          _lastLoadScriptClientSeq = syncSeq;
          bridge.postIntent(
            StudioIntentEditCodeText(newText: _sourceCode),
            clientSeq: ClientSeq(syncSeq),
          );
        }
        _sha256Hex = (json['sha256_hex'] as String?) ?? _sha256Hex;
        final isExplicitLoadResponse = json['_explicit_load'] == true;
        if (!isExplicitLoadResponse &&
            !isApplyingRemoteWsUpdate &&
            isWsSessionConnected &&
            _sourceCode != prevCode) {
          submitLocalCollabEditWithOt(
            oldSource: prevCode,
            newSource: _sourceCode,
            relativePath: 'main.tona',
            baseRevision: prevRev,
          );
        }
        if (webBridge != null && _sourceCode.isNotEmpty) {
          browserStorageSetItem(
            studioStorageCodeKeyForProject(webBridge!.projectId),
            _sourceCode,
          );
          browserStorageSetItem(
            studioStorageRevKeyForProject(webBridge!.projectId),
            '$_revision',
          );
        }
        recordServerSync();
        detailEditor.setSampleChops(
          SampleChopLens.extractFromScript(_sourceCode),
        );
        final rawIncomingArrangementClips =
            (json['studio_state'] is Map<String, dynamic> &&
                    (json['studio_state'] as Map<String, dynamic>)['metadata']
                        is Map<String, dynamic>)
                ? ((json['studio_state'] as Map<String, dynamic>)['metadata']
                    as Map<String, dynamic>)['arrangement_clips']
                : null;
        final hasIncomingArrangementClips =
            rawIncomingArrangementClips is Map &&
            rawIncomingArrangementClips.isNotEmpty;
        if (hasIncomingArrangementClips && json['_explicit_load'] == true) {
          arranger.onScriptLoaded(_sourceCode);
        }
        if (json['lens'] is Map<String, dynamic> &&
            (json['lens'] as Map<String, dynamic>).isNotEmpty) {
          var lensMap = json['lens'] as Map<String, dynamic>;
          final incomingDiags = lensMap['diagnostics'] ?? json['diagnostics'];
          if (json['holding_last_known_good'] == true &&
              bridge.isNativeFfiBound) {
            final ws = bridge.executeNativeCommandSync(const <String, dynamic>{
              'cmd': 'get_workspace_lens',
            });
            final ml =
                (ws['workspace_lens'] as Map<String, dynamic>?)?['master_lens'];
            if (ml is Map<String, dynamic> && ml.isNotEmpty) {
              final mlDiags = ml['diagnostics'];
              lensMap =
                  (incomingDiags is List &&
                          incomingDiags.isNotEmpty &&
                          (mlDiags is! List || mlDiags.isEmpty))
                      ? <String, dynamic>{...ml, 'diagnostics': incomingDiags}
                      : ml;
            }
          }
          _lens = TonaDocumentLens.fromJson(lensMap);
        }
        Map<String, dynamic>? metadata;
        final isExplicitLoad = json['_explicit_load'] == true;
        if (json['studio_state'] is Map<String, dynamic>) {
          final st = json['studio_state'] as Map<String, dynamic>;
          if (st['metadata'] is Map<String, dynamic>) {
            metadata = st['metadata'] as Map<String, dynamic>;
          }
          _syncFromRustStudioState(st, isExplicitLoad: isExplicitLoad);
          if (applyGen != _bridgeApplyGeneration) return;
        }
        final prevTransportBpm = transport.bpm;
        _syncAllViewModelsFromLensAndSource(metadata: metadata);
        if (applyGen != _bridgeApplyGeneration) return;
        if (isExplicitLoad && !_sourceHasTempoOrMeterAutomation(_sourceCode)) {
          arranger.replaceLocalMasterTempoMap(<TempoAutomationNode>[
            TempoAutomationNode(
              beat: 0.0,
              bpm: transport.bpm,
              timeSignature: transport.timeSignature,
            ),
          ]);
        } else if (arranger.masterTempoMap.isNotEmpty &&
            arranger.masterTempoMap.first.timeSignature !=
                transport.timeSignature &&
            _extractHeaderValueAfterColon(_sourceCode, const <String>[
                  'meter',
                ]) !=
                null) {
          final nodes = List<TempoAutomationNode>.from(arranger.masterTempoMap);
          final first = nodes.first;
          nodes[0] = TempoAutomationNode(
            beat: first.beat,
            bpm: first.bpm,
            timeSignature: transport.timeSignature,
            isRamp: first.isRamp,
          );
          arranger.replaceLocalMasterTempoMap(nodes);
        }
        final sigParts = transport.timeSignature.split('/');
        final tsNum =
            sigParts.length == 2 ? (int.tryParse(sigParts[0].trim()) ?? 4) : 4;
        final tsDen =
            sigParts.length == 2 ? (int.tryParse(sigParts[1].trim()) ?? 4) : 4;
        if ((_lens.bpm - prevTransportBpm).abs() >= 0.05 ||
            (_lens.bpm - transport.bpm).abs() >= 0.05 ||
            store.transportSlice == null ||
            store.transportSlice!.timeSignatureNumerator != tsNum ||
            store.transportSlice!.timeSignatureDenominator != tsDen) {
          store.applyDelta(
            StateDelta(
              rev: Rev(_revision),
              changedSlices: <StudioSlice>[
                TransportSlice(
                  sliceVersion: SliceVersion(
                    (store.transportSlice?.sliceVersion.value ?? 0) + 1,
                  ),
                  bpm: _lens.bpm,
                  timeSignatureNumerator: tsNum,
                  timeSignatureDenominator: tsDen,
                  loopStart: Beat(transport.loopStartBeat),
                  loopEnd: Beat(transport.loopEndBeat),
                  loopEnabled: transport.loopEnabled,
                  playhead: Beat(transport.playheadBeat),
                  isPlaying: transport.isPlaying,
                ),
              ],
            ),
          );
        }
        final rawDocTrackSources =
            json['track_sources'] ?? json['workspace_files'];
        if (rawDocTrackSources is Map<Object?, Object?>) {
          _storeRustLaneSources(rawDocTrackSources);
        }
        _pendingLaneFormatFile = null;
        _syncWorkspaceTrackFilesFromImports();
        if (_activeTrackFile != 'main.tona') {
          final stemId =
              (_activeTrackFile.startsWith('tracks/') &&
                      _activeTrackFile.endsWith('.tona'))
                  ? _activeTrackFile.substring(
                    'tracks/'.length,
                    _activeTrackFile.length - '.tona'.length,
                  )
                  : null;
          _applyParsedSongClipsToArranger(
            trackFileSource(_activeTrackFile),
            defaultTrackId: stemId,
          );
        }
        syncStoreSlicesFromCurrentState();
        final codeChanged = _sourceCode != prevCode || prevRev <= 1;
        if (codeChanged) {
          _completions =
              TonaStudioControllerDelegates.computeInstantCompletions(
                activeFileSourceCode,
                _cursorByteOffset,
                modules: _moduleCatalog,
                scales: _supportedScales,
                presets: _presets,
              );
          final learnMgr = preferencesViewModel.midiLearnManager;
          for (final v in _lens.inCodeValues) {
            if (v.numericValue != null) {
              learnMgr.sendFeedbackForParam(
                v.ownerId,
                v.paramName,
                v.numericValue!,
              );
            }
          }
          for (final s in arrangementTrackStrips) {
            learnMgr.sendFeedbackForParam(s.trackId, 'volume', s.volumeDb);
            learnMgr.sendFeedbackForParam(s.trackId, 'pan', s.pan);
          }
        }
        final isLoopOnlyEdit =
            prevCode.trim().isNotEmpty &&
            _stripLoopLines(prevCode) == _stripLoopLines(_sourceCode);
        if (_sourceCode.trim().isNotEmpty &&
            codeChanged &&
            !(isPlaying && isLoopOnlyEdit)) {
          _webAudio.loadScript(_sourceCode);
          _sequencer.syncLensParameters(
            _lens,
            _webAudio,
            activeSection: _telemetry.activeSection,
            sampleChops: detailEditor.sampleChops,
            sourceCode: _sourceCode,
          );
          _syncLiveSoloAndMuteNodes();
        }
        notifyStudioChanged();
      case 'workspace_updated':
        final incomingWsCode = json['code'] as String?;
        final isReadOnlyQuery = json['_read_only_query'] == true;
        if ((!isReadOnlyQuery || _sourceCode.trim().isEmpty) &&
            incomingWsCode != null &&
            incomingWsCode.isNotEmpty &&
            incomingWsCode != _sourceCode) {
          final prevCode = _sourceCode;
          _sourceCode = incomingWsCode;
          _workspaceFileSources['main.tona'] = _sourceCode;
          if (_pendingEditedStemFiles.isNotEmpty) {
            for (final stemFile in _pendingEditedStemFiles) {
              _stemBufferMainSnapshots[stemFile] = _sourceCode;
            }
            _pendingEditedStemFiles.clear();
          } else if (_activeTrackFile != 'main.tona' &&
              _stemBufferMainSnapshots[_activeTrackFile] == prevCode) {
            _stemBufferMainSnapshots[_activeTrackFile] = _sourceCode;
          }
          _webAudio.loadScript(_sourceCode);
        } else if (!isReadOnlyQuery && _pendingEditedStemFiles.isNotEmpty) {
          for (final stemFile in _pendingEditedStemFiles) {
            _stemBufferMainSnapshots[stemFile] = _sourceCode;
          }
          _pendingEditedStemFiles.clear();
        }
        final rawTrackSources = json['track_sources'];
        if (rawTrackSources is Map<Object?, Object?>) {
          _storeRustLaneSources(rawTrackSources);
        }
        final trackFile = json['track_file'] as String?;
        final stemSource = json['stem_source'] as String?;
        if (trackFile != null && stemSource != null && stemSource.isNotEmpty) {
          _storeProjectedTrackSource(trackFile, stemSource);
        }
        _syncWorkspaceTrackFilesFromImports();
        if (_activeTrackFile != 'main.tona') {
          final stemId =
              (_activeTrackFile.startsWith('tracks/') &&
                      _activeTrackFile.endsWith('.tona'))
                  ? _activeTrackFile.substring(
                    'tracks/'.length,
                    _activeTrackFile.length - '.tona'.length,
                  )
                  : null;
          _applyParsedSongClipsToArranger(
            trackFileSource(_activeTrackFile),
            defaultTrackId: stemId,
          );
        }
        if (json['lens'] is Map<String, dynamic> &&
            (json['lens'] as Map<String, dynamic>).isNotEmpty) {
          final prevDiags = _lens.diagnostics;
          final nextLens = TonaDocumentLens.fromJson(
            json['lens'] as Map<String, dynamic>,
          );
          _lens =
              (isReadOnlyQuery &&
                      prevDiags.isNotEmpty &&
                      nextLens.diagnostics.isEmpty)
                  ? nextLens.copyWith(diagnostics: prevDiags)
                  : nextLens;
          _syncAllViewModelsFromLensAndSource();
          syncStoreSlicesFromCurrentState();
        }
        recordServerSync();
        notifyStudioChanged();
      case 'lens_updated':
        if (json['lens'] is Map<String, dynamic> &&
            (json['lens'] as Map<String, dynamic>).isNotEmpty) {
          _lens = TonaDocumentLens.fromJson(
            json['lens'] as Map<String, dynamic>,
          );
          _syncAllViewModelsFromLensAndSource();
          syncStoreSlicesFromCurrentState();
          notifyStudioChanged();
        }
      case 'telemetry':
        if (json['telemetry'] is Map<String, dynamic>) {
          final incoming = RuntimeTelemetryFrame.fromJson(
            json['telemetry'] as Map<String, dynamic>,
          );
          final preserveBeat =
              !isPlaying ||
              (_telemetryTimer != null && !bridge.isNativeFfiBound);
          final effectiveBeat =
              preserveBeat ? transport.playheadBeat : incoming.currentBeat;
          final resolvedSection =
              incoming.activeSection ??
              _resolveSectionNameForClip(beat: effectiveBeat) ??
              _telemetry.activeSection;
          _telemetry =
              preserveBeat
                  ? incoming.copyWith(
                    currentBeat: transport.playheadBeat,
                    isRunning: isPlaying,
                    activeSection: resolvedSection,
                  )
                  : incoming.copyWith(activeSection: resolvedSection);
          telemetryNotifier.value = _telemetry;
          transport.updateTelemetryBeat(_telemetry.currentBeat);
        }
      case 'catalog':
        final rawMods =
            (json['modules'] as List<dynamic>?) ?? const <dynamic>[];
        final rawScales =
            (json['scales'] as List<dynamic>?) ?? const <dynamic>[];
        final rawPresets =
            (json['presets'] as List<dynamic>?) ?? const <dynamic>[];
        _moduleCatalog =
            rawMods
                .whereType<Map<String, dynamic>>()
                .map(ModuleCatalogEntry.fromJson)
                .toList();
        _supportedScales = rawScales.map((e) => e.toString()).toList();
        _presets =
            rawPresets
                .whereType<Map<String, dynamic>>()
                .map(TonaPresetEntry.fromJson)
                .toList();
        if (!bridge.isNativeFfiBound && _moduleCatalog.isNotEmpty) {
          _completions =
              TonaStudioControllerDelegates.computeInstantCompletions(
                activeFileSourceCode,
                _cursorByteOffset,
                modules: _moduleCatalog,
                scales: _supportedScales,
                presets: _presets,
              );
        }
        notifyStudioChanged();
      case 'completions' || 'touch_completions_loaded':
        final rawItems =
            (json['items'] as List<dynamic>?) ??
            (json['completions'] as List<dynamic>?) ??
            const <dynamic>[];
        final parsed =
            rawItems
                .whereType<Map<String, dynamic>>()
                .map(TouchCompletionItem.fromJson)
                .where(
                  (TouchCompletionItem i) =>
                      !TonaStudioControllerDelegates._bannedAppendixBTokens
                          .contains(i.label),
                )
                .toList();
        if (parsed.isNotEmpty || bridge.isNativeFfiBound) {
          _completions = parsed;
        } else if (_completions.isEmpty) {
          _completions =
              TonaStudioControllerDelegates.computeInstantCompletions(
                activeFileSourceCode,
                _cursorByteOffset,
                modules: _moduleCatalog,
                scales: _supportedScales,
                presets: _presets,
              );
        }
        notifyStudioChanged();
      case 'collab_event':
        if (json['event'] is Map<String, dynamic>) {
          final ev = StudioBridgeEvent.fromJson(
            json['event'] as Map<String, dynamic>,
          );
          collab.handleCollabEvent(ev);
          notifyStudioChanged();
        }
      case 'agent_reply':
        final rawTrace =
            (json['tool_trace'] as List<dynamic>?) ?? const <dynamic>[];
        aiChat.recordAgentTurn(
          AgentChatTurn(
            prompt: '',
            mode: AgentTaskMode.fromWire(
              (json['mode'] as String?) ?? aiChat.agentTaskMode.wireValue,
            ),
            reply: (json['reply'] as String?) ?? '',
            proposedCode: json['proposed_code'] as String?,
            toolTrace:
                rawTrace
                    .whereType<Map<String, dynamic>>()
                    .map(AgentToolTraceEntry.fromJson)
                    .toList(),
            model: (json['model'] as String?) ?? 'discovered',
            isError: (json['agent_status'] as String?) == 'error',
          ),
        );
      case 'project_saved':
        final incomingRev = (json['revision'] as num?)?.toInt();
        if (incomingRev != null && incomingRev > 0) {
          _revision = math.max(_revision, incomingRev);
        }
        saveStateNotifier.value =
            isWsSessionConnected
                ? SaveState.synced(
                  rev: _revision,
                  peers: math.max(1, peers.length),
                )
                : SaveState.savedLocal(rev: _revision);
        notifyStudioChanged();
      case 'error':
        final errMsg = (json['message'] as String?) ?? 'Bridge error';
        _lastStatusBanner = errMsg;
        if (webBridge != null && webBridge!.hasWasmError) {
          saveStateNotifier.value = SaveState.error(
            message: errMsg,
            path: bridge.storageDirPath,
          );
        }
        notifyStudioChanged();
    }
  }

  static const Set<String> _kClipOrUndoEventKinds = <String>{
    'move_arrangement_clip',
    'trim_arrangement_clip',
    'batch_clip_mutations',
    'slip_arrangement_clip',
    'split_arrangement_clip',
    'duplicate_arrangement_clip',
    'delete_selection',
    'cut_selection',
    'paste_selection',
    'copy_selection',
    'select_all',
    'set_clip_muted',
    'update_clip_gain_and_tension',
    'update_clip_fade',
    'update_clip_properties',
    'update_clip_automation_point',
    'cycle_clip_automation_curve',
    'jj_undo',
    'redo',
    'jj_restore_op',
  };

  void _recordStudioEvent(Map<String, dynamic> eventPayload) {
    final kind = (eventPayload['event_kind'] as String?) ?? '';
    if (kind != 'redo' && kind != 'jj_undo' && kind != 'jj_restore_op') {
      _jjRedoOpStack.clear();
    }
    if (kind.isNotEmpty && !_kClipOrUndoEventKinds.contains(kind)) {
      arranger.clearPendingClipUndo();
    }
    if (!bridge.isNativeFfiBound) {
      _jjOpCount++;
    }
    final channel =
        (kind == 'duplicate_arrangement_clip' ||
                kind == 'split_arrangement_clip' ||
                kind.startsWith('jj_'))
            ? 'jj_tree_and_cas_keyframe'
            : 'live_web_socket_ephemeral';
    final entry = <String, dynamic>{
      ...eventPayload,
      'sync_channel': channel,
      'timestamp': DateTime.now().millisecondsSinceEpoch,
    };
    _studioEventLog.add(entry);
    if (_studioEventLog.length > 32) {
      _studioEventLog.removeRange(0, _studioEventLog.length - 32);
    }
    if (channel == 'jj_tree_and_cas_keyframe' ||
        kind == 'jj_create_keyframe_snapshot') {
      _lastSyncedJjKeyframeBundle = <String, dynamic>{
        'keyframe_id': 'kf_${_studioEventLog.length}',
        'op_count': _jjOpCount,
        'payload': entry,
      };
    }
  }

  bool _sourceHasTempoOrMeterAutomation(String source) {
    if (source.contains('tempo_ramp')) return true;
    for (final rawLine in source.split('\n')) {
      final t = rawLine.trim();
      if (t.isEmpty || t.startsWith('//')) continue;
      String? afterKey;
      if (t.startsWith('bpm') && t.length > 3) {
        final c = t.codeUnitAt(3);
        if (c == 0x20 || c == 0x09) afterKey = t.substring(4).trimLeft();
      } else if (t.startsWith('meter') && t.length > 5) {
        final c = t.codeUnitAt(5);
        if (c == 0x20 || c == 0x09) afterKey = t.substring(6).trimLeft();
      }
      if (afterKey != null && afterKey.isNotEmpty) {
        final c0 = afterKey.codeUnitAt(0);
        if (c0 >= 0x30 && c0 <= 0x39 && afterKey.contains(':')) {
          return true;
        }
      }
    }
    return false;
  }

  void _syncFromRustStudioState(
    Map<String, dynamic> st, {
    bool isExplicitLoad = false,
  }) {
    final rustOpCount = (st['jj_op_count'] as num?)?.toInt();
    if (rustOpCount != null && rustOpCount >= 1) {
      _jjOpCount = rustOpCount;
    }
    final recent =
        (st['recent_events'] as List<dynamic>?)
            ?.whereType<Map<String, dynamic>>()
            .toList();
    if (recent != null && recent.isNotEmpty) {
      final preservedLocal =
          _studioEventLog
              .where(
                (local) =>
                    !recent.any((r) => r['event_kind'] == local['event_kind']),
              )
              .toList();
      _studioEventLog
        ..clear()
        ..addAll(recent)
        ..addAll(preservedLocal);
    }
    if (st['latest_sync_bundle'] is Map<String, dynamic>) {
      _lastSyncedJjKeyframeBundle =
          st['latest_sync_bundle'] as Map<String, dynamic>;
    }
    final meta = st['metadata'];
    if (st['cell_follow_actions'] is Map<Object?, Object?>) {
      live.hydrateCellFollowActions(
        st['cell_follow_actions'] as Map<Object?, Object?>,
      );
    }
    if (meta is Map<String, dynamic>) {
      final hasTempoAuto = _sourceHasTempoOrMeterAutomation(_sourceCode);
      final allowMultiTempo =
          hasTempoAuto ||
          (!isExplicitLoad && arranger.masterTempoMap.length > 1);
      arranger.syncFromRustMetadata(
        meta,
        allowMultiNodeTempoMap: allowMultiTempo,
        isExplicitLoad: isExplicitLoad,
      );
      ingestRustSampleCasRefs(meta['sample_cas_refs']);
    }
    final themeSpec = st['active_theme_spec'];
    if (themeSpec is Map<String, dynamic> &&
        preferencesViewModel.themeMode == StudioThemeMode.nordicObsidian &&
        themeManager.mode == StudioThemeMode.nordicObsidian) {
      themeManager.applyRustThemeSpec(themeSpec);
    }
    final sessionEnv = st['session_env'];
    if (sessionEnv is Map<String, dynamic>) {
      final activeFile = sessionEnv['active_track_file'] as String?;
      final trimmedActive = activeFile?.trim();
      if (trimmedActive != null && _isRealWorkspaceFile(trimmedActive)) {
        final keepSelectedFile =
            trimmedActive == TonaStudioController.mainWorkspaceFile &&
            _activeTrackFile != TonaStudioController.mainWorkspaceFile &&
            _workspaceTrackFiles.contains(_activeTrackFile) &&
            _isRealWorkspaceFile(_activeTrackFile);
        if (!keepSelectedFile) {
          _activeTrackFile = trimmedActive;
        }
      }
      final playheadBeat = (sessionEnv['playhead_beat'] as num?)?.toDouble();
      if (playheadBeat != null &&
          playheadBeat > 0.0 &&
          _revision <= 1 &&
          !isPlaying &&
          transport.playheadBeat == 0.0) {
        transport.updateTelemetryBeat(playheadBeat);
      }
    }
  }

  bool _isAsciiIdentChar(int c) =>
      (c >= 0x41 && c <= 0x5A) ||
      (c >= 0x61 && c <= 0x7A) ||
      (c >= 0x30 && c <= 0x39) ||
      c == 0x5F;

  String? _extractHeaderValueAfterColon(String source, List<String> keys) {
    for (final rawLine in source.split('\n')) {
      final t = rawLine.trimLeft();
      for (final key in keys) {
        if (t.startsWith(key)) {
          int i = key.length;
          while (i < t.length &&
              (t.codeUnitAt(i) == 0x20 || t.codeUnitAt(i) == 0x09)) {
            i++;
          }
          if (i < t.length && t.codeUnitAt(i) == 0x3A) {
            return t.substring(i + 1).trimLeft();
          }
        }
      }
    }
    return null;
  }

  String _readLeadingNumToken(String s) {
    int i = 0;
    while (i < s.length &&
        ((s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) ||
            s.codeUnitAt(i) == 0x2E)) {
      i++;
    }
    while (i > 0 && s.codeUnitAt(i - 1) == 0x2E) {
      i--;
    }
    return s.substring(0, i);
  }

  String _readLeadingDigits(String s) {
    int i = 0;
    while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
      i++;
    }
    return s.substring(0, i);
  }

  ({double start, double end, bool isOff})? _extractLoopDirective(
    String source,
  ) {
    for (final rawLine in source.split('\n')) {
      final t = rawLine.trimLeft();
      if (!t.startsWith('loop') || t.length <= 4) continue;
      final c4 = t.codeUnitAt(4);
      if (c4 != 0x20 && c4 != 0x09) continue;
      final afterLoop = t.substring(4).trimLeft();
      final dotsIdx = afterLoop.indexOf('..');
      if (dotsIdx <= 0) continue;
      final startStr = _readLeadingNumToken(
        afterLoop.substring(0, dotsIdx).trim(),
      );
      final afterDots = afterLoop.substring(dotsIdx + 2).trimLeft();
      final endStr = _readLeadingNumToken(afterDots);
      final rawStart = double.tryParse(startStr);
      final rawEnd = double.tryParse(endStr);
      if (rawStart == null || rawEnd == null) continue;
      final tail = afterDots.substring(endStr.length).trimLeft();
      final isOff =
          tail.startsWith('off') &&
          (tail.length == 3 || !_isAsciiIdentChar(tail.codeUnitAt(3)));
      return (start: rawStart, end: rawEnd, isOff: isOff);
    }
    return null;
  }

  bool _hasSongBlock(String source) {
    int searchFrom = 0;
    while (searchFrom < source.length) {
      final idx = source.indexOf('song', searchFrom);
      if (idx < 0) return false;
      final beforeOk =
          idx == 0 || !_isAsciiIdentChar(source.codeUnitAt(idx - 1));
      if (beforeOk) {
        int i = idx + 4;
        while (i < source.length) {
          final c = source.codeUnitAt(i);
          if (c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D) {
            i++;
          } else {
            break;
          }
        }
        if (i < source.length && source.codeUnitAt(i) == 0x7B) return true;
      }
      searchFrom = idx + 4;
    }
    return false;
  }

  bool _isLoopDirectiveLine(String line) {
    var t = line.trimLeft();
    if (t.startsWith('//')) t = t.substring(2).trimLeft();
    if (!t.startsWith('loop')) return false;
    return t.length == 4 || !_isAsciiIdentChar(t.codeUnitAt(4));
  }

  String _stripLoopLines(String code) =>
      code
          .split('\n')
          .map((String line) => _isLoopDirectiveLine(line) ? '' : line)
          .join('\n')
          .trim();

  /// Rebuilds the Code-view tab list: `main.tona` (the full song source), every lane file
  /// `main.tona` genuinely `use`s/`import`s, and user-created stem buffers still in sync.
  ///
  /// Instruments without a lane file never get a synthetic `tracks/<id>.tona` tab: Rust's lane
  /// explosion lists one per instrument, but those are projections of `main.tona`, not files.
  void _syncWorkspaceTrackFilesFromImports() {
    const mainFile = TonaStudioController.mainWorkspaceFile;
    _workspaceFileSources[mainFile] = _sourceCode;
    final importedFiles = _filesImportedByMainSource();
    final userStemFiles = _workspaceTrackFiles
        .where(
          (String path) =>
              path != mainFile &&
              !importedFiles.contains(path) &&
              (isWsSessionConnected || _isUserStemBufferCurrent(path)),
        )
        .toList(growable: false);
    _workspaceTrackFiles
      ..clear()
      ..add(mainFile)
      ..addAll(importedFiles)
      ..addAll(userStemFiles);
    if (!_workspaceTrackFiles.contains(_activeTrackFile)) {
      _activeTrackFile = mainFile;
    }
  }

  static const List<String> _importDirectiveKeywords = <String>[
    'import',
    'use',
  ];
  static const String _quote = '"';

  /// Paths quoted by `use "…"` / `import "…"` lines of `main.tona`, in source order.
  List<String> _filesImportedByMainSource() {
    final imported = <String>[];
    for (final rawLine in _sourceCode.split('\n')) {
      final line = rawLine.trim();
      final isImportOrUse = _importDirectiveKeywords.any(
        (String keyword) =>
            line.startsWith('$keyword ') || line.startsWith('$keyword$_quote'),
      );
      if (!isImportOrUse) continue;
      final openQuote = line.indexOf(_quote);
      final closeQuote =
          openQuote >= 0 ? line.indexOf(_quote, openQuote + 1) : -1;
      if (closeQuote > openQuote + 1) {
        final path = line.substring(openQuote + 1, closeQuote);
        if (!imported.contains(path)) imported.add(path);
      }
    }
    return imported;
  }

  /// Whether [path] is a file the Code view may show: `main.tona`, a lane file `main.tona` imports,
  /// or a user-created stem buffer that is still in sync with `main.tona`.
  bool _isRealWorkspaceFile(String path) =>
      path == TonaStudioController.mainWorkspaceFile ||
      _filesImportedByMainSource().contains(path) ||
      _isUserStemBufferCurrent(path);

  /// Stores Rust-projected lane sources (`track_sources` / `workspace_files`, keyed by stem id or
  /// `tracks/<id>.tona`) without turning them into tabs; see [_syncWorkspaceTrackFilesFromImports].
  void _storeRustLaneSources(Map<Object?, Object?> rawSources) {
    for (final entry in rawSources.entries) {
      final key = entry.key.toString();
      if (key == TonaStudioController.mainWorkspaceFile) continue;
      final source = entry.value?.toString() ?? '';
      if (source.isEmpty) continue;
      final lanePath =
          key.startsWith(TonaStudioController.laneFileDirPrefix)
              ? key
              : '${TonaStudioController.laneFileDirPrefix}$key'
                  '${TonaStudioController.tonaScriptFileExtension}';
      _storeProjectedTrackSource(key, source);
      _storeProjectedTrackSource(lanePath, source);
    }
  }

  void _applySaveStatus(SaveStatus status) {
    switch (status) {
      case SaveStatusSaving():
        saveStateNotifier.value = const SaveState.saving();
      case SaveStatusSavedLocal(:final localOpsCount):
        saveStateNotifier.value =
            localOpsCount > 0
                ? SaveState.offlinePending(
                  rev: _revision,
                  outboxCount: localOpsCount,
                )
                : SaveState.savedLocal(rev: _revision);
      case SaveStatusSynced(:final rev, :final peerCount):
        _revision = rev.value;
        saveStateNotifier.value = SaveState.synced(
          rev: rev.value,
          peers: peerCount,
        );
      case SaveStatusOfflinePending(:final rev, :final outboxCount):
        _revision = rev.value;
        saveStateNotifier.value = SaveState.offlinePending(
          rev: rev.value,
          outboxCount: outboxCount,
        );
      case SaveStatusError(:final message):
        _lastStatusBanner = message;
        saveStateNotifier.value = SaveState.error(
          message: message,
          path: bridge.storageDirPath,
        );
    }
    notifyStudioChanged();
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
}
