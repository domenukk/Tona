part of 'tona_studio_controller.dart';

String _sanitizeTrackIdentifier(String raw) {
  final lower = raw.trim().toLowerCase();
  final buf = StringBuffer();
  bool lastWasUnderscore = false;
  for (int i = 0; i < lower.length; i++) {
    final cu = lower.codeUnitAt(i);
    final isAlphaNum = (cu >= 0x61 && cu <= 0x7A) || (cu >= 0x30 && cu <= 0x39);
    if (isAlphaNum) {
      buf.writeCharCode(cu);
      lastWasUnderscore = false;
    } else if (!lastWasUnderscore && buf.isNotEmpty) {
      buf.write('_');
      lastWasUnderscore = true;
    }
  }
  var result = buf.toString();
  while (result.endsWith('_')) {
    result = result.substring(0, result.length - 1);
  }
  return result;
}

bool _startsWithAsciiDigit(String s) {
  if (s.isEmpty) return false;
  final cu = s.codeUnitAt(0);
  return cu >= 0x30 && cu <= 0x39;
}

bool _hasReturnBusDeclaration(String src, String busId) {
  for (final rawLine in src.split('\n')) {
    final trimmed = rawLine.trimLeft();
    if (trimmed.isEmpty ||
        trimmed.startsWith('//') ||
        trimmed.startsWith('#')) {
      continue;
    }
    final afterLet =
        trimmed.startsWith('let ') ? trimmed.substring(4).trimLeft() : trimmed;
    if (afterLet.startsWith(busId)) {
      final rest = afterLet.substring(busId.length).trimLeft();
      if (rest.startsWith('=') && !rest.startsWith('==')) {
        return true;
      }
    }
  }
  return false;
}

bool _startsWithTopLevelBlock(String trimmed, String keyword) {
  if (!trimmed.startsWith(keyword)) return false;
  final rest = trimmed.substring(keyword.length).trimLeft();
  return rest.startsWith('{');
}

String _ensureReturnBusDeclared(String src, int sendIndex) {
  final busId = sendIndex == 0 ? 'send_1' : 'send_2';
  if (_hasReturnBusDeclaration(src, busId)) return src;
  final declLine =
      sendIndex == 0
          ? 'send_1 = Reverb(decay: 0.85, mix: 1.0)'
          : 'send_2 = Delay(time: 0.25, feedback: 0.45, mix: 1.0)';
  final lines = src.split('\n');
  int braceDepth = 0;
  int parenDepth = 0;
  int bracketDepth = 0;
  int insertIdx = -1;
  for (int i = 0; i < lines.length; i++) {
    final raw = lines[i];
    final commentPos = raw.indexOf('//');
    final codePart = commentPos >= 0 ? raw.substring(0, commentPos) : raw;
    final trimmed = codePart.trimLeft();
    if (braceDepth == 0 &&
        parenDepth == 0 &&
        bracketDepth == 0 &&
        (trimmed.startsWith('#') ||
            _startsWithTopLevelBlock(trimmed, 'mix') ||
            _startsWithTopLevelBlock(trimmed, 'song') ||
            _startsWithTopLevelBlock(trimmed, 'arrangement'))) {
      insertIdx = i;
      break;
    }
    for (int c = 0; c < codePart.length; c++) {
      final cu = codePart.codeUnitAt(c);
      if (cu == 0x7B) {
        braceDepth++;
      } else if (cu == 0x7D && braceDepth > 0) {
        braceDepth--;
      } else if (cu == 0x28) {
        parenDepth++;
      } else if (cu == 0x29 && parenDepth > 0) {
        parenDepth--;
      } else if (cu == 0x5B) {
        bracketDepth++;
      } else if (cu == 0x5D && bracketDepth > 0) {
        bracketDepth--;
      }
    }
  }
  if (insertIdx >= 0) {
    lines.insert(insertIdx, declLine);
    return lines.join('\n');
  }
  return '${src.trimRight()}\n$declLine\n';
}

extension TonaStudioControllerIntentLoweringMixExt on TonaStudioController {
  void _applyMixAndArrangerIntentLocally(StudioIntent intent) {
    switch (intent) {
      case StudioIntentRemoveModulator(:final trackId, :final modulatorId):
        final trackName = _resolveTrackNameForIntent(trackId);
        var paramName = 'cutoff';
        var targetDevId = const DeviceId(0);
        var targetParamId = const ParamId(1);
        final currentSlice = store.devicesSlice;
        if (currentSlice != null) {
          for (final entry in currentSlice.trackDevices) {
            if (entry.trackId == trackId) {
              for (final m in entry.modulators) {
                if (m.id == modulatorId) {
                  targetDevId = m.targetDeviceId;
                  targetParamId = m.targetParamId;
                  paramName = _resolveDeviceParamName(
                    trackId,
                    targetDevId,
                    targetParamId,
                  );
                  break;
                }
              }
            }
          }
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in currentSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: entry.devices,
                  modulators:
                      entry.modulators
                          .where((m) => m.id != modulatorId)
                          .toList(),
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'remove_modulator',
          'track_id': trackName,
          'param_name': paramName,
          'modulator_id': modulatorId,
          'target_device_id': targetDevId.value,
          'target_param_id': targetParamId.value,
        });
      case StudioIntentDeleteAutomationPoint(
        :final trackId,
        :final laneId,
        :final pointIndex,
      ):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : 'track_${trackId.value}';
        final currentSlice = store.devicesSlice;
        if (currentSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in currentSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: entry.devices,
                  modulators: entry.modulators,
                  automationLanes: <AutomationLaneEntry>[
                    for (final lane in entry.automationLanes)
                      if (lane.laneId == laneId)
                        AutomationLaneEntry(
                          laneId: lane.laneId,
                          points: <AutomationPointEntry>[
                            for (int i = 0; i < lane.points.length; i++)
                              if (i != pointIndex) lane.points[i],
                          ],
                        )
                      else
                        lane,
                  ],
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'delete_automation_point',
          'track_id': trackName,
          'lane_id': laneId,
          'point_index': pointIndex,
        });
      case StudioIntentSetSceneFollowAction(
        :final sceneIndex,
        :final action,
        :final durationBeats,
      ):
        live.syncSceneFollowActionLocally(sceneIndex, action);
        final secName =
            (sceneIndex >= 0 && sceneIndex < _lens.sections.length)
                ? _lens.sections[sceneIndex].name.replaceFirst('#', '')
                : 'intro';
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_scene_follow_action',
          'scene_index': sceneIndex,
          'section_name': secName,
          'action': action,
          'duration_beats': durationBeats.value,
        });
        syncStoreSlicesFromCurrentState();
      case StudioIntentExecuteLiveCommand(:final command):
        executeLiveCommand(command);
        syncStoreSlicesFromCurrentState();
      case StudioIntentSetTimeSignature(:final numerator, :final denominator):
        final num = numerator.clamp(1, 32);
        final den = denominator.clamp(1, 32);
        transport.syncTimeSignatureFromScript('$num/$den');
        final lStart = transport.loopStartBeat;
        final lEnd = transport.loopEndBeat;
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_time_signature',
          'numerator': num,
          'denominator': den,
        });
        transport.syncLoopFromScript(
          startBeat: lStart,
          endBeat: lEnd,
          enabled: transport.loopEnabled,
        );
        syncStoreSlicesFromCurrentState();
      case StudioIntentSetTempoBpm(:final bpm):
        final clamped = bpm.clamp(20.0, 300.0);
        if (bridge.isNativeFfiBound || webBridge == null) {
          final bpmLens =
              _lens.inCodeValues
                  .where(
                    (InCodeValueLens v) =>
                        v.ownerId == 'global' &&
                        (v.paramName.toLowerCase() == 'bpm' ||
                            v.paramName.toLowerCase() == 'tempo'),
                  )
                  .firstOrNull;
          if (bpmLens != null) {
            scrubInCodeValue(bpmLens, clamped);
          } else {
            dispatchStudioEvent(<String, dynamic>{
              'event_kind': 'set_bpm',
              'bpm': clamped,
            });
          }
        }
        _lens = _lens.copyWith(bpm: clamped);
        arranger.syncBpm(clamped);
        _webAudio.setBpm(clamped);
        syncStoreSlicesFromCurrentState();
      case StudioIntentToggleLoop(:final enabled):
        final lStart = transport.loopStartBeat;
        final lEnd = transport.loopEndBeat;
        final lEnabled = enabled ?? transport.loopEnabled;
        final startBar = beatToContinuousBar(lStart);
        final endBar = beatToContinuousBar(lEnd);
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_loop_region',
          'start_beats': lStart,
          'end_beats': lEnd,
          'start_bar': startBar,
          'end_bar': endBar,
          'length_bars': math.max(0.0, endBar - startBar),
          'enabled': lEnabled,
        });
        if (lEnd > lStart) {
          transport.syncLoopFromScript(
            startBeat: lStart,
            endBeat: lEnd,
            enabled: lEnabled,
          );
          _webAudio.setLoop(lStart, lEnabled ? (lEnd - lStart) : 2048.0);
        }
        syncStoreSlicesFromCurrentState();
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
      case StudioIntentSetLoopRegion(:final start, :final end):
        final lStart = math.max(0.0, start.value);
        final lEnd = math.max(lStart + 1.0, end.value);
        final lEnabled = transport.loopEnabled;
        final startBar = beatToContinuousBar(lStart);
        final endBar = beatToContinuousBar(lEnd);
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_loop_region',
          'start_beats': lStart,
          'end_beats': lEnd,
          'start_bar': startBar,
          'end_bar': endBar,
          'length_bars': math.max(0.0, endBar - startBar),
          'enabled': lEnabled,
        });
        transport.syncLoopFromScript(
          startBeat: lStart,
          endBeat: lEnd,
          enabled: lEnabled,
        );
        _webAudio.setLoop(lStart, lEnabled ? (lEnd - lStart) : 2048.0);
        syncStoreSlicesFromCurrentState();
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
      case StudioIntentDeleteClips(:final trackId, :final clipIds):
        final tIdx =
            (trackId.value - 1)
                .clamp(0, math.max<int>(0, _lens.instruments.length - 1))
                .toInt();
        final fallbackTrack =
            (_lens.instruments.isNotEmpty && tIdx < _lens.instruments.length)
                ? _lens.instruments[tIdx].instrumentId
                : (selectedArrangementTrackId ??
                    selectedInstrumentId ??
                    'track_${trackId.value}');
        final resolvedClipStrings = <String>[];
        final items = <Map<String, Object?>>[];
        String resolvedTrack = fallbackTrack;
        for (final cid in clipIds) {
          ArrangementClipBlock? matchedBlock;
          for (final strip in arrangementTrackStrips) {
            final block =
                arranger
                    .clipsForTrack(strip.trackId)
                    .where(
                      (b) =>
                          deterministicStudioClipId(strip.trackId, b.clipId) ==
                              cid.value ||
                          b.clipId == '${strip.trackId}_c${cid.value}' ||
                          b.clipId == 'clip_${cid.value}',
                    )
                    .firstOrNull;
            if (block != null) {
              matchedBlock = block;
              resolvedTrack = strip.trackId;
              break;
            }
          }
          final resolvedCid =
              matchedBlock?.clipId ?? '${resolvedTrack}_c${cid.value}';
          final itemTid = matchedBlock?.trackId ?? resolvedTrack;
          resolvedClipStrings.add(resolvedCid);
          items.add(<String, Object?>{
            'track_id': itemTid,
            'clip_id': resolvedCid,
            'target_track_id': itemTid,
            'target_beat': matchedBlock?.startBeat ?? 0.0,
          });
        }
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'delete_selection',
          'track_id': resolvedTrack,
          'clip_id':
              resolvedClipStrings.isNotEmpty ? resolvedClipStrings.first : null,
          'clip_ids': resolvedClipStrings,
          'items': items,
        });
        syncStoreSlicesFromCurrentState();
      case StudioIntentPasteClips(
        :final targetTrackId,
        :final pasteAt,
        :final clipIds,
      ):
        final tIdx =
            (targetTrackId.value - 1)
                .clamp(0, math.max<int>(0, _lens.instruments.length - 1))
                .toInt();
        final resolvedTrack =
            (_lens.instruments.isNotEmpty && tIdx < _lens.instruments.length)
                ? _lens.instruments[tIdx].instrumentId
                : (selectedArrangementTrackId ??
                    selectedInstrumentId ??
                    'track_${targetTrackId.value}');
        final matchedBlocks = <ArrangementClipBlock>[];
        for (final cid in clipIds) {
          for (final strip in arrangementTrackStrips) {
            final blk =
                arranger
                    .clipsForTrack(strip.trackId)
                    .where(
                      (b) =>
                          deterministicStudioClipId(strip.trackId, b.clipId) ==
                              cid.value ||
                          b.clipId == '${strip.trackId}_c${cid.value}' ||
                          b.clipId == 'clip_${cid.value}',
                    )
                    .firstOrNull;
            if (blk != null) {
              matchedBlocks.add(blk);
              break;
            }
          }
        }
        final activeCid =
            matchedBlocks.isNotEmpty
                ? matchedBlocks.first.clipId
                : (activeClipId ??
                    (clipIds.isNotEmpty
                        ? '${resolvedTrack}_c${clipIds.first.value}'
                        : (arranger.clipsForTrack(resolvedTrack).isNotEmpty
                            ? arranger.clipsForTrack(resolvedTrack).first.clipId
                            : '${resolvedTrack}_intro')));
        final minStart =
            matchedBlocks.isNotEmpty
                ? matchedBlocks.map((b) => b.startBeat).reduce(math.min)
                : 0.0;
        final items =
            matchedBlocks.isNotEmpty
                ? <Map<String, Object?>>[
                  for (final blk in matchedBlocks)
                    <String, Object?>{
                      'track_id': blk.trackId,
                      'clip_id': blk.clipId,
                      'target_track_id':
                          matchedBlocks.length > 1
                              ? blk.trackId
                              : resolvedTrack,
                      'target_beat': math.max(
                        0.0,
                        pasteAt.value + (blk.startBeat - minStart),
                      ),
                    },
                ]
                : <Map<String, Object?>>[
                  <String, Object?>{
                    'track_id': resolvedTrack,
                    'clip_id': activeCid,
                    'target_track_id': resolvedTrack,
                    'target_beat': math.max(0.0, pasteAt.value),
                  },
                ];
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'paste_selection',
          'track_id': resolvedTrack,
          'clip_id': activeCid,
          'clip_ids':
              matchedBlocks.isNotEmpty
                  ? <String>[for (final b in matchedBlocks) b.clipId]
                  : <String>[activeCid],
          'target_beat': pasteAt.value,
          'items': items,
        });
        syncStoreSlicesFromCurrentState();
      case StudioIntentQuantizeNotes(
        :final trackId,
        :final clipId,
        :final noteIds,
        :final grid,
      ):
        final currentSlice = store.patternEditorSlice;
        if (currentSlice != null) {
          final step = grid.value > 0.0 ? grid.value : 0.25;
          final quantizedNotes = <NoteEntry>[
            for (final n in currentSlice.notes)
              if (noteIds.isEmpty || noteIds.contains(n.id))
                NoteEntry(
                  id: n.id,
                  pitch: n.pitch,
                  start: Beat(
                    math.max(
                      0.0,
                      (n.start.value / step).roundToDouble() * step,
                    ),
                  ),
                  duration: Beat(
                    math.max(
                      step,
                      (n.duration.value / step).roundToDouble() * step,
                    ),
                  ),
                  velocity: n.velocity,
                )
              else
                n,
          ];
          store.patternEditorSliceNotifier.value = PatternEditorSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            activeTrackId:
                trackId.value > 0 ? trackId : currentSlice.activeTrackId,
            activeClipId: clipId.value > 0 ? clipId : currentSlice.activeClipId,
            notes: quantizedNotes,
            drumPatterns: currentSlice.drumPatterns,
          );
        }
        syncStoreSlicesFromCurrentState();
      default:
        _lowerClipOrMixerIntent(intent);
    }
  }

  void setActiveTrackRootNote(String root) {
    _lens = _lens.copyWith(root: root);
    setProjectRootNote(root);
    notifyStudioChanged();
  }

  void setActiveTrackScale(String scale) {
    _lens = _lens.copyWith(scale: scale);
    selectMusicalScale(scale);
    notifyStudioChanged();
  }

  String _resolveDeviceParamName(
    TrackId trackId,
    DeviceId targetDeviceId,
    ParamId targetParamId,
  ) {
    final slice = store.devicesSlice;
    final trackEntry =
        slice?.trackDevices.where((t) => t.trackId == trackId).firstOrNull;
    final dev =
        trackEntry?.devices.where((d) => d.id == targetDeviceId).firstOrNull;
    final tIdx = trackId.value - 1;
    final inst =
        (tIdx >= 0 && tIdx < _lens.instruments.length)
            ? _lens.instruments[tIdx]
            : null;
    final trackName = inst?.instrumentId;
    String rawParam = 'cutoff';
    if (dev != null) {
      final slotValues = resolveSlotInCodeValues(
        entry: dev,
        lens: _lens,
        trackName: trackName,
      );
      final pIdx = targetParamId.value - 1;
      if (pIdx >= 0 &&
          pIdx < slotValues.length &&
          slotValues[pIdx].paramName.isNotEmpty) {
        rawParam = slotValues[pIdx].paramName;
      } else {
        final specs = lookupDeviceParamSpecs(dev.deviceType, moduleCatalog);
        final spec = findDeviceParamSpec(specs, targetParamId.value);
        if (spec.aliases.isNotEmpty) {
          rawParam = spec.aliases.first;
        } else if (spec.name.isNotEmpty) {
          rawParam = spec.name.toLowerCase();
        }
      }
    } else {
      rawParam =
          targetParamId.value == 2
              ? 'resonance'
              : (targetParamId.value == 3
                  ? 'gain'
                  : (targetParamId.value == 4 ? 'pan' : 'cutoff'));
    }
    if (dev != null && dev.slotIndex > 0) {
      final chain =
          _lens.deviceChains.where((c) => c.trackName == trackName).firstOrNull;
      final effectDevs =
          chain?.devices
              .where(
                (d) =>
                    d.methodName.toLowerCase() != 'slice' &&
                    d.methodName.toLowerCase() != 'chop',
              )
              .toList();
      final stageName =
          (effectDevs != null &&
                  dev.slotIndex - 1 < effectDevs.length &&
                  effectDevs[dev.slotIndex - 1].methodName.isNotEmpty)
              ? effectDevs[dev.slotIndex - 1].methodName.toLowerCase()
              : dev.deviceType.toLowerCase();
      if (rawParam.startsWith('$stageName.') ||
          rawParam.startsWith('$stageName#')) {
        return rawParam;
      }
      final sameTypeDevs =
          trackEntry?.devices
              .where(
                (d) =>
                    d.slotIndex > 0 &&
                    d.deviceType.toLowerCase() == dev.deviceType.toLowerCase(),
              )
              .toList() ??
          <DeviceEntry>[];
      if (sameTypeDevs.length > 1) {
        final occIdx = sameTypeDevs.indexWhere((d) => d.id == dev.id) + 1;
        final prefix = occIdx > 0 ? '$stageName#$occIdx' : stageName;
        return '$prefix.$rawParam';
      }
      return '$stageName.$rawParam';
    }
    return rawParam;
  }

  // Mixer View Model Delegates
  List<ArrangementTrackStrip> get arrangementTrackStrips =>
      mixer.deriveTrackStrips(_lens);
  double get masterVolumeDb => mixer.masterVolumeDb;
  bool get inPlaceMixerVisible => mixer.inPlaceMixerVisible;
  bool get horizontalMixerDockMode => mixer.horizontalMixerDockMode;
  void toggleInPlaceMixer() {
    mixer.toggleInPlaceMixer();
  }

  void setHorizontalMixerDockMode(bool e) {
    mixer.setHorizontalMixerDockMode(e);
  }

  void toggleHorizontalMixerDockMode() {
    mixer.toggleHorizontalMixerDockMode();
  }

  void setMasterVolumeDb(double db) {
    setLiveNodeParameter('master', 'gain_db', db.clamp(-60.0, 12.0));
    mixer.setMasterVolumeDb(db);
    _webAudio.setMasterVolumeDb(db);
    syncStoreSlicesFromCurrentState();
  }

  double get masterLimiterCeilingDb {
    for (final line in sourceCode.split('\n')) {
      final t = line.trim();
      if (t.startsWith('limiter_ceiling:')) {
        return double.tryParse(
              t
                  .substring('limiter_ceiling:'.length)
                  .toLowerCase()
                  .replaceAll(',', '')
                  .replaceAll('.db', '')
                  .replaceAll('db', '')
                  .trim(),
            ) ??
            -1.0;
      }
    }
    return -1.0;
  }

  void setMasterLimiterCeiling(double ceilingDb) {
    final clamped = ceilingDb.clamp(-24.0, 0.0);
    setLiveNodeParameter('master', 'ceiling_db', clamped);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_master_limiter',
      'ceiling_db': clamped,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  void _syncWebScheduleAfterMixEdit() {
    if (_webAudio.usesLookaheadScheduler) {
      _webAudio.syncSchedule(
        _sequencer.buildLookaheadScheduleJson(
          _lens,
          activeSection: _telemetry.activeSection,
          sampleChops: detailEditor.sampleChops,
        ),
      );
    }
  }

  WebAudioStepSequencer get sequencer => _sequencer;
  void updateTrackVolumeLive(String id, double db) {
    final clampedDb = db.clamp(-60.0, 12.0);
    setLiveNodeParameter(id, 'gain_db', clampedDb);
    mixer.updateTrackVolumeLive(id, clampedDb);
    final currentStates = Map<String, SequencerTrackMixState>.from(
      _sequencer.trackMixStates,
    );
    final prev = currentStates[id];
    currentStates[id] = SequencerTrackMixState(
      volumeDb: clampedDb,
      pan: prev?.pan ?? 0.0,
      isMuted: prev?.isMuted ?? false,
      isSoloed: prev?.isSoloed ?? false,
      clipWindows: prev?.clipWindows ?? const <SequencerClipWindow>[],
    );
    _sequencer.updateTrackMixStates(
      currentStates,
      masterVolumeDb: masterVolumeDb,
    );
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      final sentPresence = scrubTrackDeviceKnobLive(
        trackId: id,
        deviceIdx: 0,
        paramId: 'volume_db',
        normalizedValue: ((clampedDb + 60.0) / 72.0).clamp(0.0, 1.0),
        formattedValue: '${clampedDb.toStringAsFixed(1)} dB',
      );
      if (sentPresence) {
        sendSliderSlidie('$id.volume_db', clampedDb, 'dB');
      }
    }
  }

  void updateTrackVolume(String id, double db) {
    final clampedDb = db.clamp(-60.0, 12.0);
    setLiveNodeParameter(id, 'gain_db', clampedDb);
    mixer.updateTrackVolume(id, clampedDb);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void setMasterVolumeDbLive(double db) {
    final clamped = db.clamp(-60.0, 12.0);
    setLiveNodeParameter('master', 'gain_db', clamped);
    _webAudio.setMasterVolumeDb(clamped);
    mixer.setMasterVolumeDbLive(clamped);
    notifyStudioChanged();
  }

  void updateTrackPanLive(String id, double pan) {
    final clampedPan = pan.clamp(-1.0, 1.0);
    setLiveNodeParameter(id, 'pan', clampedPan);
    mixer.updateTrackPanLive(id, clampedPan);
    final currentStates = Map<String, SequencerTrackMixState>.from(
      _sequencer.trackMixStates,
    );
    final prev = currentStates[id];
    currentStates[id] = SequencerTrackMixState(
      volumeDb: prev?.volumeDb ?? 0.0,
      pan: clampedPan,
      isMuted: prev?.isMuted ?? false,
      isSoloed: prev?.isSoloed ?? false,
      clipWindows: prev?.clipWindows ?? const <SequencerClipWindow>[],
    );
    _sequencer.updateTrackMixStates(
      currentStates,
      masterVolumeDb: masterVolumeDb,
    );
  }

  void updateTrackPan(String id, double pan) {
    final clampedPan = pan.clamp(-1.0, 1.0);
    setLiveNodeParameter(id, 'pan', clampedPan);
    mixer.updateTrackPan(id, clampedPan);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void _syncLiveSoloAndMuteNodes() {
    final strips = arrangementTrackStrips;
    final workletOwnsSoloGraph = _webAudio.usesLookaheadScheduler;
    for (final strip in strips) {
      final mutedForDriver =
          workletOwnsSoloGraph
              ? strip.isMuted
              : !isTrackEffectivelyAudible(strip.trackId, strips: strips);
      _webAudio.setNodeParameter(
        strip.trackId,
        'muted',
        mutedForDriver ? 1.0 : 0.0,
      );
      _webAudio.setTrackSolo(strip.trackId, solo: strip.isSoloed);
    }
  }

  void toggleTrackMute(String id) {
    mixer.toggleTrackMute(id);
    final muted = mixer.trackMixOverrides[id]?.isMuted ?? false;
    setLiveNodeParameter(id, 'muted', muted ? 1.0 : 0.0);
    _syncLiveSoloAndMuteNodes();
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void toggleTrackSolo(String id) {
    mixer.toggleTrackSolo(id);
    final soloed = mixer.trackMixOverrides[id]?.isSoloed ?? false;
    _webAudio.setTrackSolo(id, solo: soloed);
    setLiveNodeParameter(id, 'soloed', soloed ? 1.0 : 0.0);
    _syncLiveSoloAndMuteNodes();
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void toggleTrackArm(String id) {
    mixer.toggleTrackArm(id);
    final armed = mixer.trackMixOverrides[id]?.isArmed ?? false;
    _webAudio.armAudioInput(
      armed,
      trackId: id,
      deviceId:
          preferencesViewModel.preferencesStore.deviceConfig.audioInputDeviceId,
    );
    syncStoreSlicesFromCurrentState();
  }

  void bounceTrackInPlace(
    String id, {
    double? startBeat,
    double? durationBeats,
  }) {
    double derivedStart = 0.0;
    double derivedDur =
        4.0 * (_activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0);
    final selectedOnTrack = <ArrangementClipBlock>[
      for (final cid in _selectedClipIds)
        if (_findArrangementClipBlockById(cid) case final blk?)
          if (blk.trackId == id) blk,
    ];
    if (selectedOnTrack.isEmpty && activeClipId != null) {
      final activeBlk = _findArrangementClipBlockById(activeClipId!);
      if (activeBlk != null && activeBlk.trackId == id) {
        selectedOnTrack.add(activeBlk);
      }
    }
    if (selectedOnTrack.isNotEmpty) {
      final minS = selectedOnTrack.map((c) => c.startBeat).reduce(math.min);
      final maxE = selectedOnTrack
          .map((c) => c.startBeat + c.lengthBeats)
          .reduce(math.max);
      derivedStart = minS;
      derivedDur = math.max(0.25, maxE - minS);
    } else if (transport.loopEnabled &&
        transport.loopEndBeat > transport.loopStartBeat) {
      derivedStart = transport.loopStartBeat;
      derivedDur = transport.loopEndBeat - transport.loopStartBeat;
    } else {
      final trackClips = arranger.clipsForTrack(id);
      if (trackClips.isNotEmpty) {
        final minS = trackClips.map((c) => c.startBeat).reduce(math.min);
        final maxE = trackClips
            .map((c) => c.startBeat + c.lengthBeats)
            .reduce(math.max);
        derivedStart = minS;
        derivedDur = math.max(0.25, maxE - minS);
      } else if (_lens.sections.isNotEmpty) {
        derivedStart = 0.0;
        derivedDur = _lens.sections
            .map((s) => s.startBeat + s.durationBeats)
            .reduce(math.max);
      }
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'bounce_in_place',
      'track_id': id,
      'start_beat': math.max(0.0, startBeat ?? derivedStart),
      'duration_beats': math.max(0.25, durationBeats ?? derivedDur),
    });
  }

  void setTrackColor(String id, Color color) => updateTrackColor(id, color);

  void updateScale({required String root, required String scale}) {
    final cleanRoot = root.trim();
    final trimmedScale = scale.trim();
    final cleanScale =
        trimmedScale.startsWith('#') ? trimmedScale.substring(1) : trimmedScale;
    preferencesViewModel.setProjectRootNote(cleanRoot);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_scale',
      'root': cleanRoot,
      'scale': cleanScale,
    });
  }

  void setTrackSend(String id, int sendIndex, double levelDb) {
    final clamped = levelDb.clamp(
      StudioParamBounds.muteFloorDb,
      StudioParamBounds.maxFaderDb,
    );
    final slot = SendBusSlot.fromIndex(sendIndex) ?? SendBusSlot.sendA;
    if (sourceCode.trim().isNotEmpty) {
      final withBus = _ensureReturnBusDeclared(sourceCode, sendIndex);
      if (withBus != sourceCode) {
        loadScript(withBus, quantized: false);
      }
    }
    setLiveNodeParameter(id, slot.levelDbParam, clamped);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_send',
      'track_id': id,
      'send_index': sendIndex,
      'level_db': clamped,
    });
    mixer.updateTrackSend(id, sendIndex, clamped);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    notifyStudioChanged();
  }

  void updateTrackOutputBus(String id, HardwareOutputBus b) {
    mixer.updateTrackOutputBus(id, b);
  }

  void updateTrackColor(String id, Color color) {
    mixer.updateTrackColor(id, color);
    syncStoreSlicesFromCurrentState();
  }

  void applyMultiTouchFaderDelta(int p, int idx, double db) =>
      mixer.applyMultiTouchFaderDelta(
        p,
        idx,
        db,
        trackStrips: arrangementTrackStrips,
      );

  void toggleTempoNodeRampAtIndex(int idx) {
    final nodes = List<TempoAutomationNode>.from(arranger.masterTempoMap);
    if (idx < 0 || idx >= nodes.length) return;
    final node = nodes[idx];
    final nextRamp = !node.isRamp;
    nodes[idx] = TempoAutomationNode(
      beat: node.beat,
      bpm: node.bpm,
      timeSignature: node.timeSignature,
      isRamp: nextRamp,
    );
    arranger.replaceLocalMasterTempoMap(nodes);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'set_tempo_node_curve',
      'segment_index': idx,
      'curve_type': nextRamp ? '#smooth' : '#step',
      'target': 'bpm',
    });
  }

  void deleteTempoNodeAtIndex(int idx) {
    final nodes = List<TempoAutomationNode>.from(arranger.masterTempoMap);
    if (idx < 0 || idx >= nodes.length || nodes.length <= 1) return;
    nodes.removeAt(idx);
    arranger.replaceLocalMasterTempoMap(nodes);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'delete_tempo_node',
      'point_index': idx,
      'target': 'bpm',
    });
    setHoverInfo(
      'Deleted tempo node #${idx + 1} (${_activeMeterBeatsPerBar.toStringAsFixed(0)} beats/bar)',
    );
  }

  void setTrackVerticalZoom(double z) => arranger.setTrackVerticalZoom(z);
  void adjustTrackVerticalZoom(double d) => arranger.adjustTrackVerticalZoom(d);

  void addOrUpdateTempoNode(
    Object nodeOrBeat,
    num? bpm, {
    String timeSignature = '4/4',
    bool isRamp = false,
  }) {
    final double beatVal = switch (nodeOrBeat) {
      final TempoAutomationNode node => node.beat,
      final num beat => beat.toDouble(),
      _ =>
        throw ArgumentError.value(
          nodeOrBeat,
          'nodeOrBeat',
          'Expected TempoAutomationNode or num',
        ),
    };
    final double bpmVal = switch (nodeOrBeat) {
      final TempoAutomationNode node => node.bpm,
      _ => bpm?.toDouble() ?? 120.0,
    };
    if (beatVal <= 0.05) {
      setBpm(bpmVal);
    }
    arranger.addOrUpdateTempoNode(
      nodeOrBeat,
      bpm,
      timeSignature: timeSignature,
      isRamp: isRamp,
    );
  }

  void updateTempoNodeAtIndex(
    int i, {
    double deltaBeats = 0,
    double deltaBpm = 0,
    bool cycleTimeSignature = false,
  }) {
    arranger.updateTempoNodeAtIndex(
      i,
      deltaBeats: deltaBeats,
      deltaBpm: deltaBpm,
      cycleTimeSignature: cycleTimeSignature,
    );
  }

  void splitTimelineClipAtBeat({
    TimelineAudioClipData? clip,
    String? clipId,
    double? beat,
    double? splitBeat,
  }) {
    final cid = clipId ?? clip?.clipId ?? '0';
    final targetBeat =
        splitBeat ??
        beat ??
        (clip != null ? clip.startBeat + clip.lengthBeats / 2 : 0.0);
    if (clip != null && arranger.findClipBlock(cid) == null) {
      arranger.insertClipBlock(
        ArrangementClipBlock(
          clipId: clip.clipId,
          trackId: clip.trackId,
          label: clip.name,
          startBeat: clip.startBeat,
          lengthBeats: clip.lengthBeats,
          durationBeats: clip.lengthBeats,
          isAudioClip: true,
        ),
      );
    }
    arranger.splitArrangementClipAtBeat(cid, targetBeat);
  }

  void slipTimelineClipOffset({
    TimelineAudioClipData? clip,
    String? clipId,
    int? deltaOffsetBeats,
    int? newSampleOffsetFrames,
  }) {
    final cid = clipId ?? clip?.clipId ?? '0';
    final delta =
        (deltaOffsetBeats != null)
            ? deltaOffsetBeats.toDouble()
            : (clip != null && newSampleOffsetFrames != null)
            ? (newSampleOffsetFrames - clip.sampleOffsetFrames) / 44100.0 * 2.0
            : 0.0;
    arranger.slipArrangementClipContent(cid, delta);
  }

  void updateTimelineClipFadesAndGain({
    TimelineAudioClipData? clip,
    String? clipId,
    double? fadeInBeats,
    double? fadeOutBeats,
    double? gainDb,
  }) {
    final cid = clipId ?? clip?.clipId ?? '0';
    final inBeats = fadeInBeats ?? clip?.fadeInBeats,
        outBeats = fadeOutBeats ?? clip?.fadeOutBeats,
        gDb = gainDb ?? clip?.gainDb;
    if (inBeats != null) arranger.updateArrangementClipFadeIn(cid, inBeats);
    if (outBeats != null) arranger.updateArrangementClipFadeOut(cid, outBeats);
    if (gDb != null) {
      arranger.updateArrangementClipGainDb(cid, gDb.clamp(-24.0, 12.0));
    }
  }

  void captureRetroactiveMidiToScript() {
    final events = transport.drainCapturedMidiEvents(),
        target = selectedInstrumentId;
    if (events.isEmpty || target == null) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'capture_retroactive_midi',
      'track_id': target,
      'notes': <List<Object>>[
        for (final e in events) <Object>[e.noteName, e.velocity],
      ],
    });
  }
}
