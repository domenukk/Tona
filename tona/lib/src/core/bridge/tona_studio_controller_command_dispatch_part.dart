part of 'tona_studio_controller.dart';

extension TonaStudioControllerCommandDispatchExt on TonaStudioController {
  Future<void> _initializeController({
    bool startTelemetryLoop = false,
    String? initialSessionHash,
    bool restoreFromDisk = false,
  }) async {
    final Future<void> midiInitFuture = MidiHardwareService.instance
        .initialize()
        .timeout(TonaStudioController.midiHardwareInitTimeout, onTimeout: () {})
        .catchError((Object err) {
          debugPrint('[TonaStudioController] MIDI init skipped: $err');
        });
    if (kIsWeb) {
      unawaited(midiInitFuture);
    }
    if (!restoreFromDisk &&
        !bridge.hasExplicitStorageDir &&
        !_hasCustomPreferencesStore) {
      await preferencesViewModel.preferencesStore.resetToDefaults();
    }
    await preferencesViewModel.preferencesStore.initialize();
    _syncTelemetryTimerFromPreferences();
    _webAudio.init();
    _webAudio.loadScript(_sourceCode);
    if (webBridge != null) {
      if (initialSessionHash != null && initialSessionHash.trim().isNotEmpty) {
        webBridge!.setProjectId(initialSessionHash);
      }
      final scopedCodeKey = studioStorageCodeKeyForProject(
        webBridge!.projectId,
      );
      final scopedRevKey = studioStorageRevKeyForProject(webBridge!.projectId);
      unawaited(_webBridgeSub?.cancel());
      _webBridgeSub = webBridge!.serverEvents.listen(handleServerEnvelope);
      bindWebBridgeCollabSampleCasEvents();
      if (webBridge!.hasWasmError) {
        final diag =
            'WASM initialization error: ${webBridge!.wasmErrorMessage}';
        _lastStatusBanner = diag;
        saveStateNotifier.value = SaveState.error(
          message: diag,
          path: bridge.storageDirPath,
        );
      }
      final rawStoredCode = browserStorageGetItem(scopedCodeKey);
      final storedCode =
          TonaStudioController._isStaleLegacyStarterCode(rawStoredCode)
              ? null
              : rawStoredCode;
      final storedRev = int.tryParse(browserStorageGetItem(scopedRevKey) ?? '');
      final existing = await webBridge!.executeCommand(const <String, dynamic>{
        'cmd': 'get_studio_state',
      });
      final rawExistingCode =
          (existing['code'] as String?) ??
          (existing['source'] as String?) ??
          '';
      final existingCode =
          TonaStudioController._isStaleLegacyStarterCode(rawExistingCode)
              ? ''
              : rawExistingCode;
      final existingRev = (existing['revision'] as num?)?.toInt() ?? 0;
      final hasExplicitCustomInitial =
          _sourceCode.trim().isNotEmpty &&
          _sourceCode.trim() != AppConstants.defaultStarterScript.trim();
      if (storedCode != null &&
          storedCode.trim().isNotEmpty &&
          (existingCode.trim().isEmpty ||
              (storedRev != null &&
                  storedRev >= existingRev &&
                  storedCode != existingCode))) {
        _sourceCode = storedCode;
        if (storedRev != null) _revision = storedRev;
        _lastSyncedJjKeyframeBundle ??= <String, dynamic>{'restored': true};
        _applyBridgeResponse(
          await webBridge!.executeCommand(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
            'revision': _revision,
          }),
        );
        _webAudio.loadScript(_sourceCode);
      } else if (!hasExplicitCustomInitial && existingCode.trim().isNotEmpty) {
        _lastSyncedJjKeyframeBundle ??= <String, dynamic>{'restored': true};
        _applyBridgeResponse(existing);
        _webAudio.loadScript(_sourceCode);
      } else {
        browserStorageSetItem(scopedCodeKey, _sourceCode);
        _applyBridgeResponse(
          await webBridge!.executeCommand(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
          }),
        );
      }
      if (bridge.isNativeFfiBound) {
        bridge.executeNativeCommandSync(<String, dynamic>{
          'cmd': 'load_script',
          'code': _sourceCode,
          'quantized': false,
        });
      }
      final parallelResults = await Future.wait<Map<String, dynamic>>(
        <Future<Map<String, dynamic>>>[
          webBridge!.executeCommand(const <String, dynamic>{
            'cmd': 'get_module_catalog',
          }),
          webBridge!.executeCommand(<String, dynamic>{
            'cmd': 'get_touch_completions',
            'cursor_byte': _cursorByteOffset,
          }),
          webBridge!.executeCommand(const <String, dynamic>{
            'cmd': 'get_workspace_lens',
          }),
          webBridge!.executeCommand(const <String, dynamic>{
            'cmd': 'list_user_device_presets',
          }),
          webBridge!.executeCommand(const <String, dynamic>{
            'cmd': 'list_user_song_presets',
          }),
        ],
      );
      _applyBridgeResponse(
        TonaStudioController._normalizeBridgeResponse(parallelResults[0]),
      );
      _applyBridgeResponse(parallelResults[1]);
      if (parallelResults.length > 2) {
        final lensResp = parallelResults[2];
        if (lensResp['status'] == 'lens_updated' &&
            lensResp['lens'] is Map<String, dynamic> &&
            (lensResp['lens'] as Map<String, dynamic>).isNotEmpty) {
          _applyBridgeResponse(<String, dynamic>{
            ...lensResp,
            'status': 'document_updated',
            'code':
                (lensResp['code'] as String?)?.isNotEmpty == true
                    ? lensResp['code']
                    : _sourceCode,
          });
        } else {
          _applyBridgeResponse(lensResp);
        }
      }
      if (parallelResults.length > 3) {
        _applyBridgeResponse(parallelResults[3]);
      }
      if (parallelResults.length > 4) {
        _applyBridgeResponse(parallelResults[4]);
      }
      if (kIsWeb && _lens.instruments.isEmpty) {
        _applyBridgeResponse(
          await webBridge!.executeCommand(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
            'revision': _revision,
          }),
        );
      } else if (_lens.instruments.isEmpty && bridge.isNativeFfiBound) {
        _applyBridgeResponse(
          bridge.executeNativeCommandSync(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
            'revision': _revision,
          }),
        );
      }
    } else if (bridge.isNativeFfiBound) {
      unawaited(_nativeBridgeSub?.cancel());
      _nativeBridgeSub = bridge.serverEvents.listen(handleServerEnvelope);
      final existing = bridge.executeNativeCommandSync(const <String, dynamic>{
        'cmd': 'get_studio_state',
      });
      final existingCode =
          (existing['code'] as String?) ??
          (existing['source'] as String?) ??
          '';
      if ((restoreFromDisk ||
              bridge.hasExplicitStorageDir ||
              initialSessionHash != null) &&
          existingCode.trim().isNotEmpty) {
        _lastSyncedJjKeyframeBundle ??= <String, dynamic>{'restored': true};
        _applyBridgeResponse(existing);
        _webAudio.loadScript(_sourceCode);
      } else if (restoreFromDisk || bridge.hasExplicitStorageDir) {
        _lastSyncedJjKeyframeBundle ??= <String, dynamic>{'restored': true};
        _applyBridgeResponse(
          bridge.executeNativeCommandSync(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
          }),
        );
      } else {
        if (initialSessionHash == null) {
          bridge.executeNativeCommandSync(const <String, dynamic>{
            'cmd': 'dispatch_studio_event',
            'event': <String, dynamic>{
              'event_kind': 'reset_project_to_starter',
            },
          });
        }
        _applyBridgeResponse(
          bridge.executeNativeCommandSync(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
          }),
        );
      }
      _applyBridgeResponse(
        TonaStudioController._normalizeBridgeResponse(
          bridge.executeNativeCommandSync(const <String, dynamic>{
            'cmd': 'get_module_catalog',
          }),
        ),
      );
      _applyBridgeResponse(
        bridge.executeNativeCommandSync(const <String, dynamic>{
          'cmd': 'list_user_device_presets',
        }),
      );
      _applyBridgeResponse(
        bridge.executeNativeCommandSync(const <String, dynamic>{
          'cmd': 'list_user_song_presets',
        }),
      );
      final explicitEmptyInitial =
          !restoreFromDisk &&
          !bridge.hasExplicitStorageDir &&
          initialSessionHash == null &&
          _sourceCode.trim().isEmpty;
      final collabResp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'collab_create_or_join',
        'session_hash': initialSessionHash ?? sessionHash,
        'title': collab.sessionTitle,
        'peer_id': localPeerId,
        'display_name': localDisplayName,
        'color_hex': localColorHex,
      });
      if (explicitEmptyInitial) {
        _applyBridgeResponse(
          bridge.executeNativeCommandSync(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
          }),
        );
      } else {
        _applyBridgeResponse(collabResp);
      }
      _applyBridgeResponse(
        bridge.executeNativeCommandSync(<String, dynamic>{
          'cmd': 'get_touch_completions',
          'cursor_byte': _cursorByteOffset,
        }),
      );
      if (_lens.instruments.isEmpty || _workspaceFileSources.isEmpty) {
        _applyBridgeResponse(
          bridge.executeNativeCommandSync(const <String, dynamic>{
            'cmd': 'get_workspace_lens',
          }),
        );
      }
      if (bridge.storageDirPath.trim().isNotEmpty) {
        final openSeq = ++_clientMutationSeq;
        _lastLoadScriptClientSeq = openSeq;
        bridge.postCommand(
          StudioCommandOpenProject(path: bridge.storageDirPath),
          clientSeq: ClientSeq(openSeq),
          baseRev: Rev(_revision),
        );
      }
      final initSeedSeq = ++_clientMutationSeq;
      _lastLoadScriptClientSeq = initSeedSeq;
      bridge.postIntent(
        StudioIntentEditCodeText(newText: _sourceCode),
        clientSeq: ClientSeq(initSeedSeq),
      );
    } else {
      final existing = await bridge.executeCommand(const <String, dynamic>{
        'cmd': 'get_studio_state',
      });
      final existingCode =
          (existing['code'] as String?) ??
          (existing['source'] as String?) ??
          '';
      if (existingCode.trim().isNotEmpty) {
        _lastSyncedJjKeyframeBundle ??= <String, dynamic>{'restored': true};
        _applyBridgeResponse(existing);
        _webAudio.loadScript(_sourceCode);
      } else {
        _applyBridgeResponse(
          await bridge.executeCommand(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': false,
          }),
        );
      }
      _applyBridgeResponse(
        TonaStudioController._normalizeBridgeResponse(
          await bridge.executeCommand(const <String, dynamic>{
            'cmd': 'get_module_catalog',
          }),
        ),
      );
      _applyBridgeResponse(
        await bridge.executeCommand(<String, dynamic>{
          'cmd': 'get_touch_completions',
          'cursor_byte': _cursorByteOffset,
        }),
      );
      _applyBridgeResponse(
        await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'get_workspace_lens',
        }),
      );
      _applyBridgeResponse(
        await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'list_user_device_presets',
        }),
      );
      _applyBridgeResponse(
        await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'list_user_song_presets',
        }),
      );
    }
    unawaited(loadBundledExamplesCatalog());
    if (_completions.isEmpty) {
      _completions = TonaStudioControllerDelegates.computeInstantCompletions(
        _sourceCode,
        _cursorByteOffset,
        modules: _moduleCatalog,
        scales: _supportedScales,
        presets: _presets,
      );
    }
    if (initialSessionHash != null &&
        initialSessionHash.trim().isNotEmpty &&
        initialSessionHash != 'local') {
      connectSessionWebSocket(initialSessionHash);
    }
    if (!isPlaying &&
        !restoreFromDisk &&
        !bridge.hasExplicitStorageDir &&
        initialSessionHash == null &&
        transport.playheadBeat > 0.0 &&
        transport.playheadBeat < 0.25) {
      transport.updateTelemetryBeat(0.0);
    }
    if (_lens.bpm >= 20.0 && _lens.bpm <= 300.0) {
      arranger.syncBpm(_lens.bpm);
      _webAudio.setBpm(_lens.bpm);
      syncStoreSlicesFromCurrentState();
    }
    _workspaceFileSources['main.tona'] = _sourceCode;
    _syncWorkspaceTrackFilesFromImports();
    if (_sourceCode.isNotEmpty) {
      collab.jjOperationLog
        ..clear()
        ..add(
          JjOperationEntry(
            sourceSnapshot: _sourceCode,
            opId: _jjOpCount,
            changeId: collab.jjWorkingCopyChangeId,
            commitId: 'commit_$_jjOpCount',
            timestampUnixMs: DateTime.now().millisecondsSinceEpoch,
          ),
        );
    }
    if (!kIsWeb) {
      await midiInitFuture;
    }
    registerStandardMidiLearnTargets();
    _bindHardwareMidiCallbacks();
    bindExtendedHardwareMidiControls();
    if (startTelemetryLoop) {
      _syncTelemetryTimerFromPreferences(forceStart: true);
    }
  }

  bool _postIntentImpl(StudioIntent intent, {ClientSeq? clientSeq}) {
    if (_isApplyingStudioIntentLocally) return true;
    _jjRedoOpStack.clear();
    final seq = clientSeq ?? ClientSeq(++_clientMutationSeq);
    final handledByLowering =
        intent is StudioIntentEditCodeText ||
        intent is StudioIntentAddTrack ||
        intent is StudioIntentRenameTrack ||
        intent is StudioIntentDuplicateTrack ||
        intent is StudioIntentDeleteTrack ||
        intent is StudioIntentReorderTrack ||
        intent is StudioIntentSetTrackColor ||
        intent is StudioIntentInsertDevice ||
        intent is StudioIntentRemoveDevice ||
        intent is StudioIntentReorderDevice ||
        intent is StudioIntentToggleDeviceBypass ||
        intent is StudioIntentSetDeviceParam ||
        intent is StudioIntentSetTrackVolumeDb ||
        intent is StudioIntentSetTrackPan ||
        intent is StudioIntentSetTrackSendLevel ||
        intent is StudioIntentToggleTrackMute ||
        intent is StudioIntentToggleTrackSolo ||
        intent is StudioIntentToggleTrackArm ||
        intent is StudioIntentAddModulator ||
        intent is StudioIntentSetModulationDepth ||
        intent is StudioIntentRemoveModulator ||
        intent is StudioIntentMoveClip ||
        intent is StudioIntentTrimClipStart ||
        intent is StudioIntentTrimClipEnd ||
        intent is StudioIntentSlipClipContent ||
        intent is StudioIntentSplitClip ||
        intent is StudioIntentDuplicateClip ||
        intent is StudioIntentDeleteClips ||
        intent is StudioIntentPasteClips ||
        intent is StudioIntentSetClipColor ||
        intent is StudioIntentRenameClip ||
        intent is StudioIntentToggleClipMute ||
        intent is StudioIntentUpsertAutomationPoint ||
        intent is StudioIntentMoveAutomationPoint ||
        intent is StudioIntentDeleteAutomationPoint ||
        intent is StudioIntentSetAutomationCurve ||
        intent is StudioIntentSetTimeSignature ||
        intent is StudioIntentToggleLoop ||
        intent is StudioIntentSetLoopRegion ||
        intent is StudioIntentSetSceneFollowAction;
    if (webBridge != null) {
      if (!handledByLowering) webBridge!.postIntent(intent, clientSeq: seq);
    } else if (bridge.isNativeFfiBound) {
      if (handledByLowering) {
        _lastLoadScriptClientSeq = math.max(
          _lastLoadScriptClientSeq,
          seq.value,
        );
      } else {
        bridge.postIntent(intent, clientSeq: seq);
      }
    }
    _isApplyingStudioIntentLocally = true;
    try {
      if (intent is StudioIntentDuplicateTrack) {
        final trackName = _resolveTrackNameForIntent(intent.trackId);
        if (trackName.isNotEmpty) {
          duplicateTrackFullFidelity(trackName);
        }
      } else if (intent is StudioIntentReorderTrack) {
        final trackName = _resolveTrackNameForIntent(intent.trackId);
        if (trackName.isNotEmpty) {
          reorderTrackToIndex(trackName, intent.newIndex);
        }
      } else {
        applyStudioIntentLocally(intent);
      }
    } finally {
      _isApplyingStudioIntentLocally = false;
    }
    return true;
  }

  bool _postCommandImpl(StudioCommand command, {ClientSeq? clientSeq}) {
    final seq = clientSeq ?? ClientSeq(++_clientMutationSeq);
    if (webBridge != null) {
      return webBridge!.postCommand(
        command,
        clientSeq: seq,
        baseRev: Rev(_revision),
      );
    }
    if (bridge.isNativeFfiBound) {
      if (command is StudioCommandUndo || command is StudioCommandRedo) {
        _lastLoadScriptClientSeq = math.max(
          _lastLoadScriptClientSeq,
          seq.value,
        );
      }
      return bridge.postCommand(
        command,
        clientSeq: seq,
        baseRev: Rev(_revision),
      );
    }
    return false;
  }

  void _dispatchStudioEventImpl(Map<String, dynamic> rawEventPayload) {
    final eventPayload = recordAndForwardStudioEvent(rawEventPayload);
    final kind = (eventPayload['event_kind'] as String?) ?? '';
    Map<String, dynamic> enrichedPayload = eventPayload;
    switch (kind) {
      case '':
        return;
      case 'set_video_shader_param':
      case 'update_video_stage':
        _skipNextWebAudioReloadVisualOnly = true;
        break;
      case 'copy_selection':
        copyMultiSelectedClips();
        return;
      case 'cut_selection':
        if (eventPayload['_from_multi_cut'] != true) {
          if (_handledClipActionInTurn == 'cut_selection') {
            _handledClipActionInTurn = null;
            return;
          }
          cutMultiSelectedClips();
          return;
        }
        break;
      case 'paste_selection':
        if (eventPayload['_from_multi_paste'] != true) {
          if (_handledClipActionInTurn == 'paste_selection') {
            _handledClipActionInTurn = null;
            return;
          }
          pasteMultiSelectedClipsAtBeat(transport.playheadBeat);
          return;
        }
        break;
      case 'delete_selection':
        if (eventPayload['_from_multi_delete'] != true) {
          if (_handledClipActionInTurn == 'delete_selection') {
            _handledClipActionInTurn = null;
            return;
          }
          deleteMultiSelectedClips();
          return;
        }
        break;
      case 'select_all':
        selectAllClips();
        syncArrangerSelectionFromController();
        return;
      case 'start_take_recording':
        final recTrack = _resolveActiveRecordingTrackId(
          eventPayload['track_id'] as String?,
        );
        _webAudio.startInputRecording(recTrack, transport.playheadBeat);
        if (bridge.isNativeFfiBound) {
          bridge.postCommand(
            const StudioCommandTransport(
              TransportCommandSetRecording(enabled: true),
            ),
            clientSeq: ClientSeq(++_clientMutationSeq),
            baseRev: Rev(_revision),
          );
          // Do NOT fall through to synchronous `libtonalang` silent-stub take_recording.rs (`P0-4`).
          notifyStudioChanged();
          return;
        }
        break;
      case 'stop_take_recording':
        final recTrack = _resolveActiveRecordingTrackId(
          eventPayload['track_id'] as String?,
        );
        _webAudio.stopInputRecording(
          trackId: recTrack,
          endBeat: transport.playheadBeat,
        );
        if (bridge.isNativeFfiBound) {
          bridge.postCommand(
            const StudioCommandTransport(
              TransportCommandSetRecording(enabled: false),
            ),
            clientSeq: ClientSeq(++_clientMutationSeq),
            baseRev: Rev(_revision),
          );
          // Real CPAL audio take is committed asynchronously by `tona-studio-native` (`P0-4`).
          notifyStudioChanged();
          return;
        }
        break;
      case 'toggle_metronome':
        final enabled =
            (eventPayload['enabled'] as bool?) ?? !_metronomeEnabled;
        _metronomeEnabled = enabled;
        final explicitDb = (eventPayload['volume_db'] as num?)?.toDouble();
        final savedDb =
            (explicitDb ?? preferences.warp.metronomeVolumeDb)
                .clamp(-60.0, 0.0)
                .toDouble();
        _webAudio.setMetronome(enabled, volumeDb: enabled ? savedDb : -60.0);
        if (explicitDb != null) {
          updatePreferences(
            preferences.copyWith(
              warp: preferences.warp.copyWith(metronomeVolumeDb: savedDb),
            ),
          );
        }
        break;
      case 'commit_agent_mutation' || 'commit_agent_patch':
        final code =
            (eventPayload['code'] as String?) ??
            (eventPayload['proposed_code'] as String?);
        if (code != null && code.trim().isNotEmpty) {
          loadScript(code, quantized: true);
        }
        return;
      case 'revert_agent_patch':
        if (eventPayload['skip_undo'] != true) {
          undoLastOperation();
        }
        return;
      case 'consolidate_selection':
        final explicitTid = (eventPayload['track_id'] as String?)?.trim();
        if (eventPayload['_from_multi_consolidate'] != true &&
            (explicitTid == null || explicitTid.isEmpty)) {
          final rawIds = eventPayload['clip_ids'];
          final parsedIds = <String>[
            if (rawIds is Iterable<Object?>)
              for (final item in rawIds)
                if (item != null && item.toString().trim().isNotEmpty)
                  item.toString().trim(),
          ];
          final tracksSeen = <String>{
            for (final cid in parsedIds)
              if (_findArrangementClipBlockById(cid) case final blk?)
                blk.trackId,
          };
          if (tracksSeen.length > 1) {
            consolidateSelectedArrangementClips(explicitClipIds: parsedIds);
            return;
          }
          final resolvedTid = resolveSelectedClipsTrackId();
          if (resolvedTid != null && resolvedTid.isNotEmpty) {
            enrichedPayload = <String, Object?>{
              ...eventPayload,
              'track_id': resolvedTid,
            };
          }
        }
        break;
      case 'note_off':
        final targetInst =
            (eventPayload['instrument_id'] as String?) ??
            resolveActiveTargetNodeName();
        final pitch = (eventPayload['pitch'] as num?)?.toInt();
        if (pitch != null) {
          _dispatchCommand(<String, dynamic>{
            'cmd': 'note_off',
            'instrument_id': targetInst,
            'pitch': pitch,
          });
        }
        notifyStudioChanged();
        return;
      case 'live_midi_recorded_step' || 'live_drum_recorded_step':
        notifyStudioChanged();
        return;
      case 'move_arrangement_clip' ||
          'trim_arrangement_clip' ||
          'duplicate_arrangement_clip':
        final trackId = eventPayload['track_id'] as String?;
        final targetTrackId = eventPayload['target_track_id'] as String?;
        final clipId = eventPayload['clip_id'] as String?;
        _syncLaneFileAfterClipEdit(clipId: clipId, trackId: trackId);
        if (targetTrackId != null && targetTrackId != trackId) {
          _syncLaneFileAfterClipEdit(clipId: clipId, trackId: targetTrackId);
        }
        break;
      case 'split_arrangement_clip':
        if (!eventPayload.containsKey('track_id') ||
            !eventPayload.containsKey('clip_id')) {
          return;
        }
        _syncLaneFileAfterClipEdit(
          clipId: eventPayload['clip_id'] as String?,
          trackId: eventPayload['track_id'] as String?,
        );
    }
    final cleanWire =
        (enrichedPayload.containsKey('_from_multi_delete') ||
                enrichedPayload.containsKey('_from_multi_paste') ||
                enrichedPayload.containsKey('_from_multi_cut') ||
                enrichedPayload.containsKey('_from_multi_consolidate') ||
                enrichedPayload.containsKey('_suppress_consolidate_snapshot'))
            ? (Map<String, dynamic>.from(enrichedPayload)
              ..remove('_from_multi_delete')
              ..remove('_from_multi_paste')
              ..remove('_from_multi_cut')
              ..remove('_from_multi_consolidate')
              ..remove('_suppress_consolidate_snapshot'))
            : enrichedPayload;
    final wireEvent =
        (kind == 'upsert_automation_point' || kind == 'set_automation_curve')
            ? cleanWire
            : _translateNativeAutomationEventIfNeeded(cleanWire);
    final bool shouldSnapshotAfterConsolidate =
        kind == 'consolidate_selection' &&
        eventPayload['_suppress_consolidate_snapshot'] != true;
    _dispatchCommand(
      <String, dynamic>{'cmd': 'dispatch_studio_event', 'event': wireEvent},
      onApplied:
          shouldSnapshotAfterConsolidate
              ? () {
                createSnapshot('Consolidated Selection');
                syncStoreSlicesFromCurrentState();
              }
              : null,
    );
    if (kind == 'stop_take_recording' && hasActiveCollabSampleSyncSession) {
      final takePaths = extractReferencedAudioPathsFromScript(_sourceCode)
          .where((p) => p.contains('audio/rec/') && p.contains('_take'))
          .toList(growable: false);
      if (takePaths.isNotEmpty) {
        unawaited(publishRecordedOrCompedCollabAsset(takePaths.last));
      }
    }
    if (!bridge.isNativeFfiBound &&
        (TonaStudioControllerBridgeSyncExt._kClipOrUndoEventKinds.contains(
              kind,
            ) ||
            kind == 'upsert_tempo_node' ||
            kind == 'upsert_automation_point' ||
            kind == 'delete_automation_point')) {
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
    }
  }

  void _dispatchCommand(
    Map<String, dynamic> request, {
    VoidCallback? onApplied,
  }) {
    final cmdName = request['cmd'] as String? ?? '';
    final isExplicitLoad = cmdName == 'load_script';
    final isReadOnlyLensQuery =
        cmdName == 'get_workspace_lens' || cmdName == 'get_lens';
    final evKind =
        (request['event'] is Map)
            ? ((request['event'] as Map<Object?, Object?>)['event_kind']
                    ?.toString() ??
                '')
            : '';
    final isUndoRedoCmd =
        cmdName == 'jj_undo' ||
        cmdName == 'undo' ||
        cmdName == 'redo' ||
        evKind == 'jj_undo' ||
        evKind == 'undo' ||
        evKind == 'redo';
    if (bridge.isNativeFfiBound) {
      if (isUndoRedoCmd) {
        final isRedo = cmdName == 'redo' || evKind == 'redo';
        final undoSeq = ++_clientMutationSeq;
        _lastLoadScriptClientSeq = undoSeq;
        bridge.postCommand(
          isRedo ? const StudioCommandRedo() : const StudioCommandUndo(),
          clientSeq: ClientSeq(undoSeq),
          baseRev: Rev(_revision),
        );
      }
      if (cmdName == 'run_co_producer_agent') {
        final turnGen = aiChat.activeTurnGeneration;
        unawaited(_runNativeAgentCommand(request, turnGen, onApplied));
        return;
      }
      final savedBeat = transport.playheadBeat;
      final wasPlaying = isPlaying;
      final resp = bridge.executeNativeCommandSync(request);
      if (isExplicitLoad && request['code'] is String) {
        final loadSeq = ++_clientMutationSeq;
        _lastLoadScriptClientSeq = loadSeq;
        bridge.postIntent(
          StudioIntentEditCodeText(newText: request['code'] as String),
          clientSeq: ClientSeq(loadSeq),
        );
      }
      if (isNonDocumentPreferencesResponse(request, resp)) {
        onApplied?.call();
        return;
      }
      final normalized = TonaStudioController._normalizeBridgeResponse(resp);
      _applyBridgeResponse(
        isReadOnlyLensQuery || isExplicitLoad || isUndoRedoCmd
            ? <String, dynamic>{
              ...normalized,
              if (isReadOnlyLensQuery) '_read_only_query': true,
              if (isExplicitLoad) '_explicit_load': true,
              if (isUndoRedoCmd) '_undo_redo_sync': true,
            }
            : normalized,
      );
      if (!wasPlaying &&
          cmdName != 'seek_to_beat' &&
          cmdName != 'seek_to_beat_warm') {
        final drift = (transport.playheadBeat - savedBeat).abs();
        if (drift > 1e-6 && drift < 0.25) {
          transport.updateTelemetryBeat(savedBeat);
          syncStoreSlicesFromCurrentState();
        }
      }
      onApplied?.call();
    } else if (webBridge != null) {
      final wb = webBridge!;
      unawaited(
        _runTrackedBridgeCommand(
          cmdName: cmdName,
          isExplicitLoad: isExplicitLoad,
          isReadOnlyLensQuery: isReadOnlyLensQuery,
          persistWebDocument: true,
          execute: () => wb.executeCommand(request),
          onApplied: onApplied,
        ),
      );
    } else {
      unawaited(
        _runTrackedBridgeCommand(
          cmdName: cmdName,
          isExplicitLoad: false,
          isReadOnlyLensQuery: false,
          persistWebDocument: false,
          execute: () => bridge.executeCommand(request),
          onApplied: onApplied,
        ),
      );
    }
  }

  Future<void> _runNativeAgentCommand(
    Map<String, Object?> request,
    int turnGen,
    VoidCallback? onApplied,
  ) async {
    try {
      final resp = await bridge.executeNativeCommandAsync(request);
      if (_isDisposed || turnGen != aiChat.activeTurnGeneration) return;
      _applyBridgeResponse(TonaStudioController._normalizeBridgeResponse(resp));
      onApplied?.call();
    } on Object catch (err, st) {
      debugPrint(
        '[TonaStudioController] Native co-producer agent command failed: $err\n$st',
      );
    }
  }

  Future<void> _runTrackedBridgeCommand({
    required String cmdName,
    required bool isExplicitLoad,
    required bool isReadOnlyLensQuery,
    required bool persistWebDocument,
    required Future<Map<String, Object?>> Function() execute,
    VoidCallback? onApplied,
  }) async {
    final seq = ++_clientMutationSeq;
    final tracked = _beginInFlightBridgeMutation();
    try {
      final resp = await execute();
      if (_isDisposed) return;
      if (seq < _acknowledgedMutationSeq) return;
      _acknowledgedMutationSeq = seq;
      final normalized = TonaStudioController._normalizeBridgeResponse(resp);
      final tagged =
          isReadOnlyLensQuery || isExplicitLoad
              ? <String, Object?>{
                ...normalized,
                if (isReadOnlyLensQuery) '_read_only_query': true,
                if (isExplicitLoad) '_explicit_load': true,
              }
              : normalized;
      final wb = webBridge;
      if (persistWebDocument &&
          wb != null &&
          !isReadOnlyLensQuery &&
          !isExplicitLoad &&
          tagged['status'] == 'document_updated' &&
          tagged['code'] is String) {
        final updatedCode = tagged['code'] as String;
        if (updatedCode.isNotEmpty) {
          final rev = (tagged['revision'] as num?)?.toInt() ?? _revision;
          wb.persistCodeSnapshot(updatedCode, rev);
        }
      }
      _applyBridgeResponse(tagged);
      onApplied?.call();
    } on Object catch (err, st) {
      debugPrint(
        '[TonaStudioController] Bridge command "$cmdName" (seq=$seq) failed: $err\n$st',
      );
    } finally {
      _endInFlightBridgeMutation(tracked);
    }
  }

  bool _beginInFlightBridgeMutation() {
    if (_isDisposed) return false;
    _inFlightBridgeMutations += 1;
    final drain = _inFlightBridgeDrainCompleter ??= Completer<void>();
    _pendingWebMutationDrain = drain.future;
    return true;
  }

  void _endInFlightBridgeMutation(bool wasTracked) {
    if (!wasTracked) return;
    if (_isDisposed) {
      _releaseInFlightBridgeMutations();
      return;
    }
    if (_inFlightBridgeMutations > 0) {
      _inFlightBridgeMutations -= 1;
    }
    if (_inFlightBridgeMutations == 0) {
      _releaseInFlightBridgeMutations();
    }
  }

  void _releaseInFlightBridgeMutations() {
    _inFlightBridgeMutations = 0;
    final drain = _inFlightBridgeDrainCompleter;
    _inFlightBridgeDrainCompleter = null;
    _pendingWebMutationDrain = Future<void>.value();
    if (drain != null && !drain.isCompleted) {
      drain.complete();
    }
  }

  /// Suspends until all active async bridge mutation RPCs settle (or [dispose] runs)
  /// without issuing polling `get_studio_state` commands.
  Future<void> awaitInFlightBridgeMutations() async {
    while (!_isDisposed && _inFlightBridgeMutations > 0) {
      await _pendingWebMutationDrain;
    }
  }

  /// Monotonic client mutation sequence watermark issued for causal ordering.
  int get clientMutationSeq => _clientMutationSeq;

  /// Highest async bridge command sequence acknowledged so far (monotonic).
  int get acknowledgedMutationSeq => _acknowledgedMutationSeq;

  /// Exact count of currently executing async bridge mutation RPCs.
  int get inFlightBridgeMutationCount =>
      _isDisposed ? 0 : _inFlightBridgeMutations;

  /// Whether at least one dispatched async bridge mutation RPC is still in flight.
  bool get hasInFlightBridgeMutation =>
      !_isDisposed && _inFlightBridgeMutations > 0;

  /// Resolves a track's `TonaRack` patch JSON (from `patches/<track>.tonarack.json` or inline JSON)
  /// directly via the Rust bridge (zero `.tona` parsing in Dart).
  Future<String?> getTonaRackPatch(String trackName) async {
    final trimmed = trackName.trim();
    if (_isDisposed || trimmed.isEmpty) return null;
    final req = <String, Object?>{
      'cmd': StudioEmbeddedPluginKeys.cmdGetTonaRackPatch,
      StudioEmbeddedPluginKeys.reqFieldTrackName: trimmed,
    };
    try {
      final resp =
          webBridge != null
              ? await webBridge!.executeCommand(req)
              : await bridge.executeCommand(req);
      final raw = resp[StudioEmbeddedPluginKeys.respFieldPatchJson];
      return (raw is String && raw.trim().isNotEmpty) ? raw : null;
    } on Object catch (err) {
      debugPrint(
        '[TonaStudioController] getTonaRackPatch("$trimmed") failed: $err',
      );
      return null;
    }
  }

  /// Validates and persists [patchJson] to `patches/<track>.tonarack.json` via Rust, keeping
  /// `main.tona` a canonical single line (`patch: "patches/<track>.tonarack.json"`).
  Future<void> saveTonaRackPatch(String trackName, String patchJson) async {
    final trimmedTrack = trackName.trim();
    if (_isDisposed || trimmedTrack.isEmpty || patchJson.trim().isEmpty) return;
    final req = <String, Object?>{
      'cmd': StudioEmbeddedPluginKeys.cmdSaveTonaRackPatch,
      StudioEmbeddedPluginKeys.reqFieldTrackName: trimmedTrack,
      StudioEmbeddedPluginKeys.msgFieldPatchJson: patchJson,
    };
    final prevSource = _sourceCode;
    _dispatchCommand(req);
    await awaitInFlightBridgeMutations();
    if (!_isDisposed && webBridge != null && _sourceCode == prevSource) {
      _webAudio.reloadScript(_sourceCode);
    }
  }
}
