part of 'tona_studio_controller.dart';

extension TonaStudioControllerTimelineClipsExt on TonaStudioController {
  void _syncBridgeServerUrlsFromPreferences() {
    final collabPrefs = preferences.collab;
    final configuredToken = collabPrefs.serverAuthToken.trim();
    final token =
        configuredToken.isNotEmpty ? configuredToken : collab.authToken.trim();
    collab.setAuthToken(token);
    if (webBridge != null) {
      webBridge!.transport.postMessage(<String, Object?>{
        'type': 'set_collab_auth',
        'authToken': token,
      });
    }
    final hasUserCustomUrl = collabPrefs.hasCustomServerUrl;
    if (hasUserCustomUrl ||
        collabPrefs.backendMode == StudioBackendMode.customRemoteServer) {
      bridge.applyCustomServerUrls(
        customHttpUrl: collabPrefs.customServerHttpUrl,
        customWsUrl: collabPrefs.customServerWsUrl,
        authToken: token,
        forceOverrideExplicit: hasUserCustomUrl,
      );
    } else {
      bridge.applyCustomServerUrls(authToken: token);
    }
  }

  void _onZoomControllerChanged() {
    if (_isDisposed || _isSyncingZoom) return;
    _isSyncingZoom = true;
    try {
      arranger.setPxPerBeat(zoomController.pixelsPerBeat);
      _lastObservedArrangerPxPerBeat = arranger.pxPerBeat;
      notifyStudioChanged();
    } finally {
      _isSyncingZoom = false;
    }
  }

  String _resolveActiveRecordingTrackId([String? explicitTrackId]) {
    if (explicitTrackId != null && explicitTrackId.trim().isNotEmpty) {
      return explicitTrackId.trim();
    }
    final armedStrip =
        arrangementTrackStrips.where((s) => s.isArmed).firstOrNull;
    return armedStrip?.trackId ?? selectedInstrumentId ?? 'master';
  }

  /// Normalizes any curve tag or alias into one of the four valid `SPEC.md` curve tags
  /// (`#smooth`, `#lin`, `#exp`, `#step`).
  static String normalizeSpecAutomationCurveTag(String? raw) {
    if (raw == null) return '#smooth';
    final trimmed = raw.trim().toLowerCase();
    if (trimmed.isEmpty) return '#smooth';
    final stripped = trimmed.startsWith('#') ? trimmed.substring(1) : trimmed;
    return switch (stripped) {
      'lin' || 'linear' => '#lin',
      'exp' || 'exponential' || 'log' || 'logarithmic' => '#exp',
      'step' || 'hold' || 'instant' => '#step',
      _ => '#smooth',
    };
  }

  Map<String, dynamic> translateAutomationEventForNativeFfi(
    Map<String, dynamic> payload,
  ) => _translateNativeAutomationEventIfNeeded(payload, forceNativeFfi: true);

  Map<String, dynamic> _translateNativeAutomationEventIfNeeded(
    Map<String, dynamic> eventPayload, {
    bool forceNativeFfi = false,
  }) {
    final kind = eventPayload['event_kind'] as String?;
    if (kind == 'delete_automation_point') {
      final existingTarget = (eventPayload['target'] as String?)?.trim() ?? '';
      if (existingTarget.isEmpty) {
        final rawTrack = (eventPayload['track_id'] as String?)?.trim() ?? '';
        final laneId = (eventPayload['lane_id'] as num?)?.toInt() ?? 0;
        final resolvedTrackId =
            rawTrack.isEmpty || rawTrack.toLowerCase() == 'master'
                ? const TrackId(0)
                : resolveTrackIdForDevice(rawTrack);
        return <String, dynamic>{
          ...eventPayload,
          'target': resolveAutomationTargetForLane(resolvedTrackId, laneId),
        };
      }
      return eventPayload;
    }
    if ((!forceNativeFfi && !bridge.isNativeFfiBound) ||
        (kind != 'upsert_automation_point' && kind != 'set_automation_curve')) {
      return eventPayload;
    }
    final target = _canonicalizeStudioAutomationTarget(
      (eventPayload['target'] as String?) ?? '',
    );
    if (target.isEmpty ||
        (kind == 'upsert_automation_point' &&
            eventPayload['curve_only'] != true &&
            target.endsWith('.gain'))) {
      return eventPayload;
    }
    final beat = ((eventPayload['beat'] as num?)?.toDouble() ?? 0.0).clamp(
      0.0,
      10000.0,
    );
    final rawVal = (eventPayload['value'] as num?)?.toDouble() ?? 0.5;
    final curve = normalizeSpecAutomationCurveTag(
      eventPayload['curve_type'] as String?,
    );
    if (target == 'bpm') {
      final bpmVal =
          rawVal <= 2.0 ? (60.0 + rawVal.clamp(0.0, 1.0) * 160.0) : rawVal;
      return <String, dynamic>{
        'event_kind': 'upsert_tempo_node',
        'bar': beatToContinuousBar(beat),
        'beat': beat,
        'bpm': bpmVal.clamp(40.0, 240.0),
        'curve_to_next': curve,
      };
    }
    final dotIdx = target.indexOf('.');
    if (dotIdx <= 0 || dotIdx + 1 >= target.length) {
      return eventPayload;
    }
    final trackName = target.substring(0, dotIdx);
    final paramName = target.substring(dotIdx + 1);
    final laneId = (eventPayload['lane_id'] as num?)?.toInt();
    double toDomain(double v) =>
        paramName.endsWith('cutoff') && v <= 1.0
            ? (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0))).toDouble()
            : v;
    final segIdx =
        (eventPayload['segment_index'] as num?)?.toInt() ??
        (eventPayload['point_index'] as num?)?.toInt();
    final isCurveOnly =
        eventPayload['curve_only'] == true || kind == 'set_automation_curve';
    final pts = <List<Object>>[];
    if (laneId != null && store.devicesSlice != null) {
      for (final td in store.devicesSlice!.trackDevices) {
        if (_resolveTrackNameForIntent(td.trackId) == trackName) {
          final lane =
              td.automationLanes.where((l) => l.laneId == laneId).firstOrNull;
          if (lane != null && lane.points.isNotEmpty) {
            for (int i = 0; i < lane.points.length; i++) {
              final p = lane.points[i];
              final tag =
                  (isCurveOnly && segIdx == i)
                      ? curve
                      : normalizeSpecAutomationCurveTag(p.curveType);
              pts.add(<Object>[p.position.value, toDomain(p.value), tag]);
            }
          }
          break;
        }
      }
    }
    if (pts.isEmpty) {
      final merged = <({double beat, double value, String curve})>[];
      void upsertMerged(double b, double domVal, String tag) {
        final idx = merged.indexWhere((e) => (e.beat - b).abs() < 1e-3);
        if (idx >= 0) {
          merged[idx] = (beat: b, value: domVal, curve: tag);
        } else {
          merged.add((beat: b, value: domVal, curve: tag));
        }
      }

      final cached = _autoState.committedLanePoints[target];
      if (cached != null && cached.isNotEmpty) {
        for (final p in cached) {
          upsertMerged(
            p.beat,
            p.value,
            normalizeSpecAutomationCurveTag(p.curve),
          );
        }
      }
      if (store.devicesSlice != null) {
        for (final td in store.devicesSlice!.trackDevices) {
          if (_resolveTrackNameForIntent(td.trackId) == trackName) {
            for (final lane in td.automationLanes) {
              if (resolveAutomationTargetForLane(td.trackId, lane.laneId) ==
                  target) {
                for (final p in lane.points) {
                  upsertMerged(
                    p.position.value,
                    toDomain(p.value),
                    normalizeSpecAutomationCurveTag(p.curveType),
                  );
                }
              }
            }
            break;
          }
        }
      }
      final clipTarget = activeAutomationTargetForTrack(trackName);
      if (target == clipTarget) {
        for (final clip in arranger.clipsForTrack(trackName)) {
          final cPts = clip.automationPoints;
          if (cPts.isEmpty) continue;
          final isFlatBaseline =
              cPts.length <= 2 &&
              cPts.every((pt) => (pt.dy - cPts.first.dy).abs() < 1e-6);
          if (isFlatBaseline) continue;
          final clipCurveTag = switch (clip.curveShape) {
            AutomationCurveShape.linear => '#lin',
            AutomationCurveShape.exponential => '#exp',
            AutomationCurveShape.stepHold => '#step',
            _ => '#smooth',
          };
          for (final pt in cPts) {
            final ptBeat =
                clip.startBeat + pt.dx.clamp(0.0, 1.0) * clip.lengthBeats;
            upsertMerged(ptBeat, toDomain(pt.dy), clipCurveTag);
          }
        }
      }
      merged.sort((a, b) => a.beat.compareTo(b.beat));
      if (isCurveOnly) {
        if (segIdx != null && segIdx >= 0 && segIdx < merged.length) {
          final prev = merged[segIdx];
          merged[segIdx] = (beat: prev.beat, value: prev.value, curve: curve);
        }
      } else {
        upsertMerged(beat, toDomain(rawVal), curve);
        merged.sort((a, b) => a.beat.compareTo(b.beat));
      }
      if (merged.isNotEmpty) {
        _autoState.committedLanePoints[target] =
            List<({double beat, double value, String curve})>.from(merged);
        for (final m in merged) {
          pts.add(<Object>[m.beat, m.value, m.curve]);
        }
      }
    }
    if (pts.isEmpty) return eventPayload;
    return <String, dynamic>{
      'event_kind': 'commit_touch_automation_envelope',
      'track_id': trackName,
      'param_name': paramName,
      'target': target,
      'points': pts,
    };
  }

  /// Resolves `(trackId, laneId)` to the canonical Tona `song { ... }` automation target path (`M39.2`).
  String resolveAutomationTargetForLane(TrackId trackId, int laneId) {
    final registered =
        _autoState.registeredLaneTargets['${trackId.value}:$laneId'];
    if (registered != null && registered.isNotEmpty) {
      return registered;
    }
    final strips = arrangementTrackStrips;
    final idx = trackId.value - 1;
    final rawTrackName =
        trackId.value <= 0
            ? 'master'
            : ((idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (_lens.instruments.isNotEmpty &&
                        idx >= 0 &&
                        idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : 'track_${trackId.value}'));
    final lowerTrack = rawTrackName.trim().toLowerCase();
    if (lowerTrack == 'tempo' || lowerTrack == 'bpm' || laneId == 6) {
      return 'bpm';
    }
    const defaults = AppConstants.defaultAutomationLaneParams;
    String paramName;
    if (laneId >= 0 && laneId < defaults.length) {
      paramName = defaults[laneId];
    } else {
      final dynamicParams =
          <String>{
            for (final v in _lens.inCodeValues)
              if (v.numericValue != null &&
                  (v.ownerId == rawTrackName ||
                      _selectedInstrumentId == null) &&
                  v.paramName.trim().isNotEmpty)
                v.paramName.trim().toLowerCase(),
          }.toList();
      final extraIdx = laneId - defaults.length;
      paramName =
          (extraIdx >= 0 && extraIdx < dynamicParams.length)
              ? dynamicParams[extraIdx]
              : 'gain';
    }
    if (paramName == 'bpm' || paramName == 'tempo') return 'bpm';
    if (lowerTrack == 'master') {
      return paramName == 'gain' ? 'master.gain' : 'bpm';
    }
    return '$rawTrackName.$paramName';
  }

  void _upsertLocalDevicesSliceAutomationPoint({
    required TrackId trackId,
    required int laneId,
    int? pointIndex,
    Beat? position,
    double? value,
    int? segmentIndex,
    String? curveType,
    double? tension,
  }) {
    final currentSlice = store.devicesSlice;
    if (currentSlice == null) return;
    final hasTrack = currentSlice.trackDevices.any((e) => e.trackId == trackId);
    final baseTracks =
        hasTrack
            ? currentSlice.trackDevices
            : <TrackDevicesEntry>[
              ...currentSlice.trackDevices,
              TrackDevicesEntry(
                trackId: trackId,
                devices: const <DeviceEntry>[],
                modulators: const <ModulatorEntry>[],
                automationLanes: const <AutomationLaneEntry>[],
              ),
            ];
    final updatedTracks = <TrackDevicesEntry>[];
    for (final entry in baseTracks) {
      if (entry.trackId != trackId) {
        updatedTracks.add(entry);
        continue;
      }
      final existingLane =
          entry.automationLanes.where((l) => l.laneId == laneId).firstOrNull;
      final pts = List<AutomationPointEntry>.from(
        existingLane?.points ?? const <AutomationPointEntry>[],
      );
      if (segmentIndex != null && curveType != null) {
        final normalizedCurve = normalizeSpecAutomationCurveTag(curveType);
        if (segmentIndex >= 0 && segmentIndex < pts.length) {
          final prev = pts[segmentIndex];
          pts[segmentIndex] = AutomationPointEntry(
            position: prev.position,
            value: prev.value,
            curveType: normalizedCurve,
            tension: tension ?? prev.tension,
          );
        } else if (pts.isEmpty) {
          pts.add(
            AutomationPointEntry(
              position: const Beat(0.0),
              value: 0.5,
              curveType: normalizedCurve,
              tension: tension ?? 0.0,
            ),
          );
        }
      } else if (position != null && value != null) {
        final normalizedCurve =
            curveType != null
                ? normalizeSpecAutomationCurveTag(curveType)
                : null;
        final targetIdx =
            (pointIndex != null && pointIndex >= 0 && pointIndex < pts.length)
                ? pointIndex
                : (pointIndex == null
                    ? pts.indexWhere(
                      (p) => (p.position.value - position.value).abs() < 1e-4,
                    )
                    : -1);
        if (targetIdx >= 0) {
          final prev = pts[targetIdx];
          pts[targetIdx] = AutomationPointEntry(
            position: position,
            value: value,
            curveType:
                normalizedCurve ??
                normalizeSpecAutomationCurveTag(prev.curveType),
            tension: tension ?? prev.tension,
          );
        } else {
          pts.add(
            AutomationPointEntry(
              position: position,
              value: value,
              curveType: normalizedCurve ?? '#smooth',
              tension: tension ?? 0.0,
            ),
          );
        }
        pts.sort((a, b) => a.position.value.compareTo(b.position.value));
      }
      final updatedLanes = <AutomationLaneEntry>[
        for (final l in entry.automationLanes)
          if (l.laneId == laneId)
            AutomationLaneEntry(laneId: laneId, points: pts)
          else
            l,
        if (existingLane == null)
          AutomationLaneEntry(laneId: laneId, points: pts),
      ];
      updatedTracks.add(
        TrackDevicesEntry(
          trackId: entry.trackId,
          devices: entry.devices,
          modulators: entry.modulators,
          automationLanes: updatedLanes,
        ),
      );
    }
    store.devicesSliceNotifier.value = DevicesSlice(
      sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
      trackDevices: updatedTracks,
    );
  }

  void _replaceLocalDevicesSliceAutomationLane({
    required TrackId trackId,
    required int laneId,
    required List<
      ({double beat, double value, String curveType, double tension})
    >
    points,
  }) {
    final currentSlice = store.devicesSlice;
    if (currentSlice == null) return;
    final hasTrack = currentSlice.trackDevices.any((e) => e.trackId == trackId);
    final baseTracks =
        hasTrack
            ? currentSlice.trackDevices
            : <TrackDevicesEntry>[
              ...currentSlice.trackDevices,
              TrackDevicesEntry(
                trackId: trackId,
                devices: const <DeviceEntry>[],
                modulators: const <ModulatorEntry>[],
                automationLanes: const <AutomationLaneEntry>[],
              ),
            ];
    final sortedPts = <AutomationPointEntry>[
      for (final p in points)
        AutomationPointEntry(
          position: Beat(p.beat),
          value: p.value,
          curveType: normalizeSpecAutomationCurveTag(p.curveType),
          tension: p.tension,
        ),
    ]..sort((a, b) => a.position.value.compareTo(b.position.value));
    final updatedTracks = <TrackDevicesEntry>[];
    for (final entry in baseTracks) {
      if (entry.trackId != trackId) {
        updatedTracks.add(entry);
        continue;
      }
      final hadLane = entry.automationLanes.any((l) => l.laneId == laneId);
      final updatedLanes = <AutomationLaneEntry>[
        for (final l in entry.automationLanes)
          if (l.laneId == laneId)
            AutomationLaneEntry(laneId: laneId, points: sortedPts)
          else
            l,
        if (!hadLane) AutomationLaneEntry(laneId: laneId, points: sortedPts),
      ];
      updatedTracks.add(
        TrackDevicesEntry(
          trackId: entry.trackId,
          devices: entry.devices,
          modulators: entry.modulators,
          automationLanes: updatedLanes,
        ),
      );
    }
    store.devicesSliceNotifier.value = DevicesSlice(
      sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
      trackDevices: updatedTracks,
    );
  }

  /// Persists segment [segmentIndex]'s `SPEC.md` curve shape via `set_automation_curve`
  /// (materializing the lane in 1 step if not yet present in `song { ... }`).
  void persistAutomationSegmentCurveForTarget(
    String canonicalTarget, {
    required int segmentIndex,
    required String curveType,
    double tension = 0.0,
    TrackId? trackId,
    int? laneId,
    List<({double beat, double value, String curveType, double tension})>?
    fallbackPoints,
    bool hasExistingSongLane = true,
  }) {
    final target = _canonicalizeStudioAutomationTarget(canonicalTarget);
    if (target.isEmpty) return;
    final normalizedCurve = normalizeSpecAutomationCurveTag(curveType);
    final (trackName, _, resolvedTrackId) = _splitAutomationTarget(
      target,
      trackId,
    );
    if (laneId != null) {
      registerAutomationLaneTarget(resolvedTrackId, laneId, target);
      _upsertLocalDevicesSliceAutomationPoint(
        trackId: resolvedTrackId,
        laneId: laneId,
        segmentIndex: segmentIndex,
        curveType: normalizedCurve,
        tension: tension,
      );
    }
    final existingCommitted = _autoState.committedLanePoints[target];
    if (existingCommitted != null &&
        segmentIndex >= 0 &&
        segmentIndex < existingCommitted.length) {
      final updated = List<({double beat, double value, String curve})>.from(
        existingCommitted,
      );
      final prev = updated[segmentIndex];
      updated[segmentIndex] = (
        beat: prev.beat,
        value: prev.value,
        curve: normalizedCurve,
      );
      _autoState.committedLanePoints[target] = updated;
    }
    if (!hasExistingSongLane &&
        fallbackPoints != null &&
        fallbackPoints.isNotEmpty) {
      commitAutomationLanePointsAtomic(
        target,
        points: fallbackPoints,
        trackId: resolvedTrackId,
        laneId: laneId,
      );
      return;
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_automation_curve',
      'curve_only': true,
      'track_id': trackName,
      if (laneId != null) 'lane_id': laneId,
      'target': target,
      'segment_index': segmentIndex,
      'curve_type': normalizedCurve,
      'curve_tension': tension,
    });
  }

  /// Replaces all breakpoints on [canonicalTarget] in **1** single atomic undo step.
  void commitAutomationLanePointsAtomic(
    String canonicalTarget, {
    required List<
      ({double beat, double value, String curveType, double tension})
    >
    points,
    int previousPointCount = 0,
    (int, int)? removeRowByteSpan,
    TrackId? trackId,
    int? laneId,
  }) {
    final target = _canonicalizeStudioAutomationTarget(canonicalTarget);
    if (target.isEmpty) return;
    final (trackName, paramName, resolvedTrackId) = _splitAutomationTarget(
      target,
      trackId,
    );
    final sorted = List<
      ({double beat, double value, String curveType, double tension})
    >.from(points)..sort((a, b) => a.beat.compareTo(b.beat));
    if (laneId != null) {
      registerAutomationLaneTarget(resolvedTrackId, laneId, target);
      _replaceLocalDevicesSliceAutomationLane(
        trackId: resolvedTrackId,
        laneId: laneId,
        points: sorted,
      );
    }
    if (sorted.isEmpty) {
      _autoState.committedLanePoints.remove(target);
      if (previousPointCount <= 1) {
        deleteAutomationPointForTarget(
          target,
          pointIndex: 0,
          trackId: resolvedTrackId,
          laneId: laneId,
        );
      } else if (removeRowByteSpan != null &&
          removeRowByteSpan.$2 > removeRowByteSpan.$1) {
        _dispatchCommand(<String, dynamic>{
          'cmd': 'apply_workspace_surgical_edit',
          'relative_path': 'main.tona',
          'start_byte': removeRowByteSpan.$1,
          'end_byte': removeRowByteSpan.$2,
          'replacement_text': '',
        });
      }
      notifyStudioChanged();
      return;
    }
    _autoState.committedLanePoints[target] =
        <({double beat, double value, String curve})>[
          for (final p in sorted)
            (
              beat: p.beat,
              value: p.value,
              curve: normalizeSpecAutomationCurveTag(p.curveType),
            ),
        ];
    setLiveNodeParameter(trackName, paramName, sorted.last.value);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'commit_touch_automation_envelope',
      'track_id': trackName,
      'param_name': paramName,
      'target': target,
      'points': <List<Object>>[
        for (final p in sorted)
          <Object>[
            p.beat,
            p.value,
            normalizeSpecAutomationCurveTag(p.curveType),
          ],
      ],
    });
  }

  ArrangementClipBlock? _resolveClipBlockForIntent(
    TrackId trackId,
    ClipId clipId,
  ) {
    final sliceClips = store.arrangementSlice?.clips ?? const <ClipSummary>[];
    final matchedSummary =
        sliceClips
            .where((c) => c.id == clipId && c.trackId == trackId)
            .firstOrNull ??
        sliceClips.where((c) => c.id == clipId).firstOrNull;
    final effectiveTrackId = matchedSummary?.trackId ?? trackId;
    final trackName = _resolveTrackNameForIntent(effectiveTrackId);

    if (!arranger.hasTrackClipsFor(trackName)) {
      final trackSliceClips =
          sliceClips.where((c) => c.trackId == effectiveTrackId).toList();
      for (int i = 0; i < trackSliceClips.length; i++) {
        final s = trackSliceClips[i];
        final cid = s.name.isNotEmpty ? s.name : '${trackName}_c${i + 1}';
        arranger.insertClipBlock(
          ArrangementClipBlock(
            clipId: cid,
            trackId: trackName,
            label: s.name.isNotEmpty ? s.name : cid,
            startBeat: s.start.value,
            lengthBeats: s.duration.value,
            durationBeats: s.duration.value,
            slipOffsetBeats: s.slipOffset.value,
            gainDb: s.gain.value,
            fadeInBeats: s.fadeIn.value,
            fadeOutBeats: s.fadeOut.value,
            isMuted: s.muted,
            colorHex: s.colorHex.isNotEmpty ? s.colorHex : null,
          ),
        );
      }
    }

    final trackBlocks = arranger.clipsForTrack(trackName);
    for (final b in trackBlocks) {
      if (deterministicStudioClipId(trackName, b.clipId) == clipId.value) {
        return b;
      }
    }
    if (matchedSummary != null) {
      final trackSliceClips =
          sliceClips.where((c) => c.trackId == effectiveTrackId).toList();
      final idxInTrack = trackSliceClips.indexWhere((c) => c.id == clipId);
      if (idxInTrack >= 0 && idxInTrack < trackBlocks.length) {
        return trackBlocks[idxInTrack];
      }
      final bySpanOrLabel =
          trackBlocks
              .where(
                (b) =>
                    b.clipId == matchedSummary.name ||
                    ((b.startBeat - matchedSummary.start.value).abs() < 1e-3 &&
                        (b.durationBeats - matchedSummary.duration.value)
                                .abs() <
                            1e-3),
              )
              .firstOrNull;
      if (bySpanOrLabel != null) return bySpanOrLabel;
    }

    final directIdx = clipId.value - 1;
    if (directIdx >= 0 && directIdx < trackBlocks.length) {
      return trackBlocks[directIdx];
    }
    for (final strip in arrangementTrackStrips) {
      for (final b in arranger.clipsForTrack(strip.trackId)) {
        if (deterministicStudioClipId(strip.trackId, b.clipId) ==
                clipId.value ||
            b.clipId == '${strip.trackId}_c${clipId.value}' ||
            b.clipId == 'clip_${clipId.value}') {
          return b;
        }
      }
    }
    return trackBlocks.firstOrNull;
  }

  bool _handleCommittedClipGuard() {
    if (!arranger.isEmittingCommittedClipIntent) return false;
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    return true;
  }

  void _lowerClipOrMixerIntent(StudioIntent intent) {
    switch (intent) {
      case StudioIntentLaunchScene(:final sceneIndex):
        for (final strip in arrangementTrackStrips) {
          _restoreTrackLiveMuteFromStrip(strip.trackId);
        }
        if (sceneIndex >= 0 && sceneIndex < _lens.sections.length) {
          live.jumpToSection(_lens.sections[sceneIndex].name);
        }
        syncStoreSlicesFromCurrentState();
      case StudioIntentLaunchClipSlot(:final trackId, :final slotIndex):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : _resolveTrackNameForIntent(trackId);
        _restoreTrackLiveMuteFromStrip(trackName);
        final clips = arranger.clipsForTrack(trackName);
        ArrangementClipBlock? matchedClip;
        if (slotIndex >= 0 && slotIndex < _lens.sections.length) {
          final sec = _lens.sections[slotIndex];
          final secStart = sec.startBeat;
          final secEnd = sec.startBeat + sec.durationBeats;
          matchedClip =
              clips
                  .where(
                    (c) =>
                        (c.startBeat - secStart).abs() < 0.05 ||
                        (c.startBeat < secEnd - 1e-3 &&
                            c.startBeat + c.durationBeats > secStart + 1e-3),
                  )
                  .firstOrNull;
        }
        matchedClip ??=
            (slotIndex >= 0 && slotIndex < clips.length)
                ? clips[slotIndex]
                : null;
        selectInstrument(trackName);
        if (matchedClip != null) {
          selectArrangementClip(matchedClip.clipId, trackId: trackName);
        }
        syncStoreSlicesFromCurrentState();
      case StudioIntentStopClipTrack(:final trackId):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        if (idx >= 0 && idx < strips.length) {
          setLiveNodeParameter(strips[idx].trackId, 'muted', 1.0);
        }
        syncStoreSlicesFromCurrentState();
      case StudioIntentUpsertAutomationPoint(
        :final trackId,
        :final laneId,
        :final position,
        :final value,
      ):
        upsertAutomationPointForTarget(
          resolveAutomationTargetForLane(trackId, laneId),
          beat: position.value,
          value: value,
          trackId: trackId,
          laneId: laneId,
        );
      case StudioIntentMoveAutomationPoint(
        :final trackId,
        :final laneId,
        :final pointIndex,
        :final newPosition,
        :final newValue,
      ):
        upsertAutomationPointForTarget(
          resolveAutomationTargetForLane(trackId, laneId),
          pointIndex: pointIndex,
          beat: newPosition.value,
          value: newValue,
          trackId: trackId,
          laneId: laneId,
        );
      case StudioIntentSetAutomationCurve(
        :final trackId,
        :final laneId,
        :final segmentIndex,
        :final curveType,
        :final tension,
      ):
        persistAutomationSegmentCurveForTarget(
          resolveAutomationTargetForLane(trackId, laneId),
          segmentIndex: segmentIndex,
          curveType: curveType,
          tension: tension,
          trackId: trackId,
          laneId: laneId,
        );
      case StudioIntentSetTrackVolumeDb(:final trackId, :final volume):
        if (trackId.value <= 0) {
          mixer.setMasterVolumeDb(volume.value);
          _webAudio.setMasterVolumeDb(mixer.masterVolumeDb);
          syncStoreSlicesFromCurrentState();
          _syncWebScheduleAfterMixEdit();
        } else {
          updateTrackVolume(_resolveTrackNameForIntent(trackId), volume.value);
        }
      case StudioIntentSetTrackPan(:final trackId, :final pan):
        updateTrackPan(_resolveTrackNameForIntent(trackId), pan.value);
      case StudioIntentToggleTrackMute(:final trackId):
        toggleTrackMute(_resolveTrackNameForIntent(trackId));
      case StudioIntentToggleTrackSolo(:final trackId):
        toggleTrackSolo(_resolveTrackNameForIntent(trackId));
      case StudioIntentToggleTrackArm(:final trackId):
        final tName = _resolveTrackNameForIntent(trackId);
        toggleTrackArm(tName);
        if (isPlaying) _armActiveTrackForWriteMode(trackOverride: tName);
      case StudioIntentDuplicateClip(
        :final trackId,
        :final clipId,
        :final targetStart,
      ):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          duplicateArrangementClip(
            b.clipId,
            targetStartBeat: targetStart?.value,
          );
        }
      case StudioIntentSplitClip(:final trackId, :final clipId, :final splitAt):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          splitArrangementClipAtBeat(b.clipId, splitAt.value);
        }
      case StudioIntentMoveClip(
        :final trackId,
        :final clipId,
        :final newStart,
        :final targetTrackId,
      ):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          moveArrangementClipToBeat(
            b.clipId,
            newStart.value,
            trackId:
                targetTrackId != null
                    ? _resolveTrackNameForIntent(targetTrackId)
                    : b.trackId,
            commit: true,
          );
        }
      case StudioIntentTrimClipStart(
        :final trackId,
        :final clipId,
        :final newStart,
      ):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          trimArrangementClipStart(
            b.clipId,
            newStart.value - b.startBeat,
            commit: true,
          );
        }
      case StudioIntentTrimClipEnd(
        :final trackId,
        :final clipId,
        :final newEnd,
      ):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          trimArrangementClipEnd(
            b.clipId,
            newEnd.value - (b.startBeat + b.durationBeats),
            commit: true,
          );
        }
      case StudioIntentSlipClipContent(
        :final trackId,
        :final clipId,
        :final offset,
      ):
        if (_handleCommittedClipGuard()) return;
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          slipArrangementClipContent(
            b.clipId,
            offset.value - b.slipOffsetBeats,
            commit: true,
          );
        }
      case StudioIntentSetClipColor(
        :final trackId,
        :final clipId,
        :final colorHex,
      ):
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          updateArrangementClipColor(
            b.clipId,
            colorHex,
            trackId:
                b.trackId.isNotEmpty
                    ? b.trackId
                    : _resolveTrackNameForIntent(trackId),
          );
        } else if (webBridge != null) {
          webBridge!.postIntent(intent);
        }
      case StudioIntentRenameClip(:final trackId, :final clipId, :final name):
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null && name.trim().isNotEmpty) {
          renameArrangementClip(
            b.clipId,
            name.trim(),
            trackId:
                b.trackId.isNotEmpty
                    ? b.trackId
                    : _resolveTrackNameForIntent(trackId),
          );
        } else if (webBridge != null && name.trim().isNotEmpty) {
          webBridge!.postIntent(intent);
        }
      case StudioIntentToggleClipMute(:final trackId, :final clipId):
        final b = _resolveClipBlockForIntent(trackId, clipId);
        if (b != null) {
          toggleArrangementClipMute(b.clipId);
        } else if (webBridge != null) {
          webBridge!.postIntent(intent);
        }
      default:
        break;
    }
  }
}
