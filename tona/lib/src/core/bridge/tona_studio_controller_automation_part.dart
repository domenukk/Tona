part of 'tona_studio_controller.dart';

/// Live automation recording transport mode (`Read` / `Touch` / `Latch` / `Write`).
enum StudioAutomationRecordMode {
  read('Read', 'R'),
  touch('Touch', 'T'),
  latch('Latch', 'L'),
  write('Write', 'W');

  const StudioAutomationRecordMode(this.label, this.shortLabel);
  final String label;
  final String shortLabel;

  StudioAutomationRecordMode get next =>
      StudioAutomationRecordMode.values[(index + 1) %
          StudioAutomationRecordMode.values.length];
}

final class _StudioAutomationRuntimeState {
  final Map<String, String> registeredLaneTargets = <String, String>{};
  final Map<String, String> activeTrackTargets = <String, String>{};
  final AutomationRecordingEngine engine = AutomationRecordingEngine();
  Map<String, List<AutomationLaneKeyframe>> get committedLanePoints =>
      engine.committedCurves;
  StudioAutomationRecordMode recordMode = StudioAutomationRecordMode.read;
  String? pendingShowAutomationTarget;
  int lastSeededDevicesSliceVer = -1;
}

final Expando<_StudioAutomationRuntimeState> _automationStateByController =
    Expando<_StudioAutomationRuntimeState>('studioAutomationRuntimeState');

extension TonaStudioControllerTimelineClipsPart on TonaStudioController {
  _StudioAutomationRuntimeState get _autoState =>
      _automationStateByController[this] ??= _StudioAutomationRuntimeState();

  double _resolveLiveAutomationPlayheadBeat() {
    final engine = _autoState.engine;
    final teleBeat = telemetryNotifier.value.currentBeat;
    final frameBeat = telemetry.currentBeat;
    final transBeat = transport.playheadBeat;
    if (isPlaying && engine.lastPlayheadBeat > 0.25) {
      if (teleBeat >= 0.0 && teleBeat + 0.25 < engine.lastPlayheadBeat) {
        return teleBeat;
      }
      if (transBeat >= 0.0 && transBeat + 0.25 < engine.lastPlayheadBeat) {
        return transBeat;
      }
      if (frameBeat >= 0.0 && frameBeat + 0.25 < engine.lastPlayheadBeat) {
        return frameBeat;
      }
    }
    if (isPlaying && teleBeat > 0.0) {
      return teleBeat;
    }
    return math.max(transBeat, math.max(teleBeat, frameBeat));
  }

  void _ensureAutomationTransportHooks() {
    final engine = _autoState.engine;
    if (engine.listenerAttached) return;
    engine.listenerAttached = true;
    engine.wasPlaying = isPlaying;
    void onTransportOrTelemetry() {
      if (_isDisposed) return;
      final playing = isPlaying;
      final beat = _resolveLiveAutomationPlayheadBeat();
      if (playing &&
          !engine.wasPlaying &&
          _autoState.recordMode == StudioAutomationRecordMode.write) {
        _armActiveTrackForWriteMode(beatOverride: beat);
      }
      if (playing && _autoState.recordMode != StudioAutomationRecordMode.read) {
        advanceLiveAutomationPlayhead(beat);
      } else if (engine.wasPlaying && !playing) {
        flushLiveAutomationOnTransportStop();
      }
      engine.wasPlaying = playing;
    }

    transport.addListener(onTransportOrTelemetry);
    telemetryNotifier.addListener(onTransportOrTelemetry);
    store.devicesSliceNotifier.addListener(
      _syncUnderlyingAutomationFromDevicesSlice,
    );
    _syncUnderlyingAutomationFromDevicesSlice();
    _bindMidiLearnAutomationHook();
  }

  void _syncUnderlyingAutomationFromDevicesSlice() {
    if (_isDisposed) return;
    final slice = store.devicesSlice;
    if (slice == null ||
        slice.sliceVersion.value == _autoState.lastSeededDevicesSliceVer) {
      return;
    }
    _autoState.lastSeededDevicesSliceVer = slice.sliceVersion.value;
    final eng = _autoState.engine;
    for (final td in slice.trackDevices) {
      for (final lane in td.automationLanes) {
        if (lane.points.isEmpty) continue;
        final target = _canonicalizeAutomationTarget(
          resolveAutomationTargetForLane(td.trackId, lane.laneId),
        );
        if (target.isEmpty ||
            eng.activeTouchTargets.contains(target) ||
            eng.latchedTargets.contains(target) ||
            eng.writeHeldValues.containsKey(target)) {
          continue;
        }
        final isCutoff = target.toLowerCase().endsWith('.cutoff');
        seedUnderlyingAutomationLane(target, <AutomationLaneKeyframe>[
          for (final p in lane.points)
            (
              beat: p.position.value,
              value:
                  (isCutoff && p.value >= 0.0 && p.value <= 1.0)
                      ? (20.0 * math.pow(1000.0, p.value)).toDouble()
                      : p.value,
              curve: p.curveType.isEmpty ? '#smooth' : p.curveType,
            ),
        ]);
      }
    }
  }

  void _armActiveTrackForWriteMode({
    String? trackOverride,
    double? beatOverride,
  }) {
    if (_autoState.recordMode != StudioAutomationRecordMode.write) return;
    final track =
        trackOverride ??
        selectedInstrumentId ??
        selectedArrangementTrackId ??
        arrangementTrackStrips.firstOrNull?.trackId ??
        '';
    final target = activeAutomationTargetForTrack(track);
    if (target.isEmpty) return;
    final beat = beatOverride ?? _resolveLiveAutomationPlayheadBeat();
    final baseline =
        evaluateUnderlyingAutomationValueAt(target, beat) ??
        (target.toLowerCase().endsWith('.cutoff')
            ? activeTrackFilterCutoffHz
            : 0.5);
    armWriteAutomationTarget(target, baseline, beatOverride: beat);
  }

  void _bindMidiLearnAutomationHook() {
    void onMidiCc(MidiBinding binding, double newValue) {
      if (_isDisposed ||
          _autoState.recordMode == StudioAutomationRecordMode.read) {
        return;
      }
      final target = AutomationRecordingEngine.resolveMidiLearnTarget(
        binding.targetId,
        activeTrack: resolveActiveTargetNodeName(),
      );
      if (target.isNotEmpty) recordLiveAutomationSample(target, newValue);
    }

    preferencesViewModel.midiLearnManager.onParameterUpdated = onMidiCc;
    MidiLearnManager.instance.onParameterUpdated = onMidiCc;
  }

  void _emitAutomationCommitBatch(AutomationCommitBatch batch) {
    final (String trackName, String paramName, _) = _splitAutomationTarget(
      batch.target,
      null,
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'commit_touch_automation_envelope',
      'track_id': trackName,
      'param_name': paramName,
      'target': batch.target,
      'points': <List<Object>>[
        for (final p in batch.resolvedKeyframes)
          <Object>[p.beat, p.value, p.curve],
      ],
    });
    final ret = batch.returnToValue;
    if (ret != null) {
      setLiveNodeParameter(trackName, paramName, ret);
      final lowerParam = paramName.toLowerCase();
      final sendSlot = SendBusSlot.fromLevelDbParam(lowerParam);
      if (lowerParam == StudioParamKeys.gain ||
          lowerParam == StudioParamKeys.gainDb ||
          lowerParam == StudioParamKeys.volumeDb) {
        if (StudioNodeKeys.isMasterNode(trackName)) {
          setMasterVolumeDbLive(ret);
        } else {
          updateTrackVolumeLive(trackName, ret);
        }
      } else if (lowerParam == StudioParamKeys.pan) {
        updateTrackPanLive(trackName, ret);
      } else if (sendSlot != null) {
        mixer.updateTrackSend(trackName, sendSlot.bitIndex, ret);
      } else if (batch.target == StudioParamKeys.bpm) {
        setBpmLive(ret);
      }
      notifyStudioChanged();
    }
  }

  double get _activeMeterBeatsPerBar {
    final parts = transport.timeSignature.trim().split('/');
    if (parts.length == 2) {
      final num = double.tryParse(parts[0].trim());
      final den = double.tryParse(parts[1].trim());
      if (num != null && den != null && num > 0 && den > 0) {
        return num * (4.0 / den);
      }
    }
    return 4.0;
  }

  StudioAutomationRecordMode get automationRecordMode => _autoState.recordMode;

  void setAutomationRecordMode(StudioAutomationRecordMode mode) {
    final prev = _autoState.recordMode;
    if (prev == mode) return;
    _ensureAutomationTransportHooks();
    if (mode != StudioAutomationRecordMode.read) _bindMidiLearnAutomationHook();
    if (prev != StudioAutomationRecordMode.read && mode != prev) {
      commitLiveAutomationPass();
    }
    _autoState.recordMode = mode;
    if (mode == StudioAutomationRecordMode.read) {
      _autoState.engine.clearVolatileState();
    } else if (mode == StudioAutomationRecordMode.write && isPlaying) {
      _armActiveTrackForWriteMode();
    }
    notifyStudioChanged();
  }

  void registerAutomationLaneTarget(
    TrackId trackId,
    int laneId,
    String canonicalTarget,
  ) {
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return;
    _autoState.registeredLaneTargets['${trackId.value}:$laneId'] = clean;
    final dot = clean.indexOf('.');
    if (dot > 0) {
      _autoState.activeTrackTargets[clean.substring(0, dot)] = clean;
    } else if (clean == 'bpm') {
      _autoState.activeTrackTargets['master'] = 'bpm';
    }
  }

  String activeAutomationTargetForTrack(String trackId) {
    final clean = trackId.trim();
    final existing = _autoState.activeTrackTargets[clean];
    if (existing != null && existing.isNotEmpty) return existing;
    if (clean.isEmpty || clean.toLowerCase() == 'master') return 'bpm';
    return '$clean.cutoff';
  }

  void setActiveAutomationTargetForTrack(
    String trackId,
    String canonicalTarget,
  ) {
    final cleanTrack = trackId.trim();
    final cleanTarget = _canonicalizeAutomationTarget(canonicalTarget);
    if (cleanTrack.isEmpty || cleanTarget.isEmpty) return;
    _autoState.activeTrackTargets[cleanTrack] = cleanTarget;
  }

  void showAutomationLaneForTarget(String canonicalTarget) {
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return;
    _autoState.pendingShowAutomationTarget = clean;
    final dot = clean.indexOf('.');
    if (dot > 0) {
      final trackName = clean.substring(0, dot);
      _autoState.activeTrackTargets[trackName] = clean;
      if (trackName != 'master') {
        selectInstrument(trackName);
      }
    }
    final curSlice = store.devicesSlice;
    if (curSlice != null) {
      store.devicesSliceNotifier.value = DevicesSlice(
        sliceVersion: SliceVersion(curSlice.sliceVersion.value + 1),
        trackDevices: curSlice.trackDevices,
      );
    }
    notifyStudioChanged();
  }

  String? consumePendingShowAutomationTarget() {
    final target = _autoState.pendingShowAutomationTarget;
    _autoState.pendingShowAutomationTarget = null;
    return target;
  }

  List<Offset> bufferedLiveAutomationPointsFor(String canonicalTarget) {
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    final pts = _autoState.engine.livePoints[clean];
    return pts == null ? const <Offset>[] : List<Offset>.unmodifiable(pts);
  }

  /// Last latched value held by `Latch` / `Write` recording for [canonicalTarget], if active.
  double? latchedAutomationValueFor(String canonicalTarget) =>
      _autoState.engine.latchedValues[_canonicalizeAutomationTarget(
        canonicalTarget,
      )];

  /// Whether [canonicalTarget] is currently latched and holding past knob release (`Latch` mode).
  bool isAutomationTargetLatched(String canonicalTarget) => _autoState
      .engine
      .latchedTargets
      .contains(_canonicalizeAutomationTarget(canonicalTarget));

  /// Seeds the underlying automation reference curve for [canonicalTarget] (`Touch`/`Write` baseline).
  void seedUnderlyingAutomationLane(
    String canonicalTarget,
    List<AutomationLaneKeyframe> points,
  ) {
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return;
    _autoState.engine.seedUnderlyingCurve(clean, points);
  }

  /// Returns committed automation breakpoints stored for [canonicalTarget].
  List<AutomationLaneKeyframe> committedAutomationPointsFor(
    String canonicalTarget,
  ) => List<AutomationLaneKeyframe>.unmodifiable(
    _autoState.engine.committedCurves[_canonicalizeAutomationTarget(
          canonicalTarget,
        )] ??
        const <AutomationLaneKeyframe>[],
  );

  /// Evaluates the underlying committed lane value for [canonicalTarget] at [beat].
  double? evaluateUnderlyingAutomationValueAt(
    String canonicalTarget,
    double beat,
  ) => _autoState.engine.evaluateUnderlyingAt(
    _canonicalizeAutomationTarget(canonicalTarget),
    beat,
  );

  /// Arms [canonicalTarget] for continuous `Write`-mode overwrite at [beatOverride].
  void armWriteAutomationTarget(
    String canonicalTarget,
    double currentValue, {
    double? beatOverride,
  }) {
    if (_autoState.recordMode != StudioAutomationRecordMode.write) return;
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return;
    _ensureAutomationTransportHooks();
    final beat = beatOverride ?? _resolveLiveAutomationPlayheadBeat();
    _autoState.engine.armWriteTarget(
      target: clean,
      beat: beat,
      currentValue: currentValue,
    );
  }

  void recordLiveAutomationSample(
    String canonicalTarget,
    double domainValue, {
    double? beatOverride,
  }) {
    final mode = _autoState.recordMode;
    if (mode == StudioAutomationRecordMode.read || !domainValue.isFinite) {
      return;
    }
    _ensureAutomationTransportHooks();
    final currentBeat = beatOverride ?? _resolveLiveAutomationPlayheadBeat();
    if (!isPlaying && beatOverride == null && currentBeat <= 0.0) return;
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return;
    final didRecord = _autoState.engine.recordSample(
      target: clean,
      modeKey: mode.name,
      beat: currentBeat,
      domainValue: domainValue,
    );
    for (final wrapBatch in _autoState.engine.drainPendingWrapBatches()) {
      _emitAutomationCommitBatch(wrapBatch);
    }
    if (didRecord) notifyStudioChanged();
  }

  /// Called on knob/slider pointer release:
  /// - `Read`: no-op.
  /// - `Touch`: returns smoothly to underlying curve & commits immediately.
  /// - `Latch`: holds last touched value through playback (flushes on transport stop).
  /// - `Write`: continues overwriting the played span until transport stop.
  bool releaseLiveAutomationTouch(
    String canonicalTarget, {
    double? releaseBeat,
    double returnRampBeats =
        AutomationRecordingEngine.defaultTouchReturnRampBeats,
    double? fallbackBaselineValue,
  }) {
    final mode = _autoState.recordMode;
    if (mode == StudioAutomationRecordMode.read) return false;
    final clean = _canonicalizeAutomationTarget(canonicalTarget);
    if (clean.isEmpty) return false;
    final batch = _autoState.engine.handleGestureRelease(
      target: clean,
      modeKey: mode.name,
      isPlaying: isPlaying,
      releaseBeat: releaseBeat,
      returnRampBeats: returnRampBeats,
      fallbackBaselineValue: fallbackBaselineValue,
    );
    if (batch != null) {
      _emitAutomationCommitBatch(batch);
      notifyStudioChanged();
      return true;
    }
    final isHolding =
        isPlaying &&
        (_autoState.engine.latchedTargets.contains(clean) ||
            _autoState.engine.writeHeldValues.containsKey(clean));
    notifyStudioChanged();
    return isHolding;
  }

  /// Advances active `Latch`/`Write` recording passes to [currentBeat] during playback.
  void advanceLiveAutomationPlayhead(double currentBeat) {
    final mode = _autoState.recordMode;
    if (mode == StudioAutomationRecordMode.read) return;
    final updates = _autoState.engine.advancePlayhead(
      modeKey: mode.name,
      currentBeat: currentBeat,
    );
    for (final wrapBatch in _autoState.engine.drainPendingWrapBatches()) {
      _emitAutomationCommitBatch(wrapBatch);
    }
    for (final entry in updates.entries) {
      final (String trackName, String paramName, _) = _splitAutomationTarget(
        entry.key,
        null,
      );
      setLiveNodeParameter(trackName, paramName, entry.value);
    }
  }

  /// Flushes all active `Latch`/`Write`/`Touch` passes when transport stops or pauses.
  void flushLiveAutomationOnTransportStop({double? stopBeat}) {
    final mode = _autoState.recordMode;
    final batches = _autoState.engine.flushAll(
      modeKey: mode.name,
      stopBeat: stopBeat,
    );
    if (batches.isEmpty) return;
    for (final batch in batches) {
      _emitAutomationCommitBatch(batch);
    }
    notifyStudioChanged();
  }

  bool commitLiveAutomationPass({
    String? targetPath,
    double? fallbackBaselineValue,
  }) {
    final mode = _autoState.recordMode;
    if (mode == StudioAutomationRecordMode.read) return false;
    if (targetPath != null) {
      if (mode == StudioAutomationRecordMode.touch ||
          (isPlaying &&
              (mode == StudioAutomationRecordMode.latch ||
                  mode == StudioAutomationRecordMode.write))) {
        return releaseLiveAutomationTouch(
          targetPath,
          fallbackBaselineValue: fallbackBaselineValue,
        );
      }
      final batch = _autoState.engine.flushTarget(
        target: _canonicalizeAutomationTarget(targetPath),
        modeKey: mode.name,
      );
      if (batch != null) {
        _emitAutomationCommitBatch(batch);
        return true;
      }
      return false;
    }
    final flushed = _autoState.engine.flushAll(modeKey: mode.name);
    for (final batch in flushed) {
      _emitAutomationCommitBatch(batch);
    }
    return flushed.isNotEmpty;
  }

  static String _canonicalizeAutomationTarget(String raw) =>
      _canonicalizeStudioAutomationTarget(raw);
}

String _canonicalizeStudioAutomationTarget(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return '';
  final lower = trimmed.toLowerCase();
  if (lower == 'bpm' ||
      lower == 'tempo' ||
      lower == 'master.bpm' ||
      lower == 'master.tempo') {
    return 'bpm';
  }
  return trimmed;
}

extension TonaStudioControllerAutomationSplitExt on TonaStudioController {
  (String trackName, String paramName, TrackId trackId) _splitAutomationTarget(
    String target,
    TrackId? overrideTrackId,
  ) {
    final dot = target.indexOf('.');
    final trackName =
        target == 'bpm'
            ? 'master'
            : (dot > 0 ? target.substring(0, dot) : 'master');
    final paramName =
        target == 'bpm'
            ? 'bpm'
            : (dot > 0 ? target.substring(dot + 1) : target);
    final resolvedTrackId =
        overrideTrackId ??
        (target == 'bpm'
            ? const TrackId(0)
            : resolveTrackIdForDevice(trackName));
    return (trackName, paramName, resolvedTrackId);
  }

  void upsertAutomationPointForTarget(
    String canonicalTarget, {
    required double beat,
    required double value,
    String curveType = '#smooth',
    int? pointIndex,
    TrackId? trackId,
    int? laneId,
  }) {
    final target = _canonicalizeStudioAutomationTarget(canonicalTarget);
    if (target.isEmpty) return;
    final (trackName, paramName, resolvedTrackId) = _splitAutomationTarget(
      target,
      trackId,
    );
    if (laneId != null) {
      registerAutomationLaneTarget(resolvedTrackId, laneId, target);
      _upsertLocalDevicesSliceAutomationPoint(
        trackId: resolvedTrackId,
        laneId: laneId,
        pointIndex: pointIndex,
        position: Beat(beat),
        value: value,
        curveType: curveType,
      );
    }
    setLiveNodeParameter(trackName, paramName, value);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'upsert_automation_point',
      'track_id': trackName,
      if (laneId != null) 'lane_id': laneId,
      'target': target,
      if (pointIndex != null) 'point_index': pointIndex,
      'beat': beat,
      'bar': 1.0 + (beat / _activeMeterBeatsPerBar),
      'value': value,
      'curve_type': curveType,
    });
  }

  void setAutomationCurveForTarget(
    String canonicalTarget, {
    required int segmentIndex,
    required String curveType,
    double tension = 0.0,
    TrackId? trackId,
    int? laneId,
  }) {
    final target = _canonicalizeStudioAutomationTarget(canonicalTarget);
    if (target.isEmpty) return;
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
        curveType: curveType,
        tension: tension,
      );
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'upsert_automation_point',
      'curve_only': true,
      'track_id': trackName,
      if (laneId != null) 'lane_id': laneId,
      'target': target,
      'segment_index': segmentIndex,
      'curve_type': curveType,
      'curve_tension': tension,
    });
  }

  void deleteAutomationPointForTarget(
    String canonicalTarget, {
    required int pointIndex,
    TrackId? trackId,
    int? laneId,
  }) {
    final target = _canonicalizeStudioAutomationTarget(canonicalTarget);
    if (target.isEmpty) return;
    final (trackName, _, resolvedTrackId) = _splitAutomationTarget(
      target,
      trackId,
    );
    if (laneId != null) {
      registerAutomationLaneTarget(resolvedTrackId, laneId, target);
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'delete_automation_point',
      'track_id': trackName,
      if (laneId != null) 'lane_id': laneId,
      'target': target,
      'point_index': pointIndex,
    });
  }
}
