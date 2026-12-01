part of 'arranger_view_model.dart';

extension ArrangerViewModelSyncExt on ArrangerViewModel {
  AutomationCurveShape trackAutomationCurveShape(String trackId) =>
      _trackCurveShapes[trackId] ?? AutomationCurveShape.sCurve;

  void setTrackAutomationCurveShape(
    String trackId,
    AutomationCurveShape shape,
  ) {
    _trackCurveShapes[trackId] = shape;
    final activeOnTrack =
        _activeClipId != null &&
                _findClipBlock(_activeClipId!)?.trackId == trackId
            ? _activeClipId
            : null;
    final resolvedClipId =
        activeOnTrack ?? clipsForTrack(trackId).firstOrNull?.clipId ?? '';
    dispatchStudioEvent({
      'event_kind': 'cycle_clip_automation_curve',
      'track_id': trackId,
      'clip_id': resolvedClipId,
      'point_index': 0,
      'curve_shape': shape.tonaTag,
    });
    _notify();
  }

  void cycleActiveTrackAutomationCurveShape([String? trackId]) {
    final tid =
        trackId ??
        (_activeClipId != null
            ? _findClipBlock(_activeClipId!)?.trackId
            : null) ??
        _trackClips.keys.firstOrNull;
    if (tid != null) {
      setTrackAutomationCurveShape(
        tid,
        trackAutomationCurveShape(tid).nextShape,
      );
    }
  }

  bool isTrackAutomationSubLaneExpanded(String trackId) =>
      _expandedTrackAutomationIds.contains(trackId);

  void toggleTrackAutomationSubLane(String trackId) {
    if (!_expandedTrackAutomationIds.remove(trackId)) {
      _expandedTrackAutomationIds.add(trackId);
    }
    _notify();
  }

  void toggleAutomationLanes() {
    _automationLanesExpanded = !_automationLanesExpanded;
    _notify();
  }

  void updateClipAutomationPoint(String clipId, int idx, Offset normPos) {
    final b = _findClipBlock(clipId);
    if (b != null && idx >= 0 && idx < b.automationPoints.length) {
      final pts = List<Offset>.from(b.automationPoints)..[idx] = normPos;
      _replaceClipBlock(b.copyWith(automationPoints: pts));
      dispatchStudioEvent({
        'event_kind': 'update_clip_automation_point',
        'track_id': b.trackId,
        'clip_id': clipId,
        'point_index': idx,
        'beat_offset': normPos.dx,
        'normalized_value': normPos.dy,
      });
      _notify();
    }
  }

  void updateTrackAutomationPoint(String trackId, int idx, Offset normPos) {
    if (_activeClipId != null &&
        _findClipBlock(_activeClipId!)?.trackId == trackId) {
      updateClipAutomationPoint(_activeClipId!, idx, normPos);
      return;
    }
    final trackClips = clipsForTrack(trackId);
    if (trackClips.isNotEmpty) {
      updateClipAutomationPoint(trackClips.first.clipId, idx, normPos);
    }
  }

  void addOrRemoveClipAutomationPoint(
    String clipId,
    Offset normPos, {
    int? removePointIdx,
  }) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    final pts = List<Offset>.from(b.automationPoints);
    final rIdx =
        removePointIdx ??
        pts.indexWhere(
          (p) =>
              (p.dx - normPos.dx).abs() < 0.05 &&
              (p.dy - normPos.dy).abs() < 0.05,
        );
    int syncIdx = 0;
    Offset syncPos = normPos;
    if (rIdx >= 0 && rIdx < pts.length && pts.length > 2) {
      pts.removeAt(rIdx);
      syncIdx = (rIdx - 1).clamp(0, pts.length - 1);
      syncPos = pts[syncIdx];
    } else if (removePointIdx == null) {
      pts
        ..add(normPos)
        ..sort((a, b) => a.dx.compareTo(b.dx));
      syncIdx = pts.indexOf(normPos).clamp(0, pts.length - 1);
    }
    _replaceClipBlock(b.copyWith(automationPoints: pts));
    dispatchStudioEvent({
      'event_kind': 'update_clip_automation_point',
      'track_id': b.trackId,
      'clip_id': clipId,
      'point_index': syncIdx,
      'beat_offset': syncPos.dx,
      'normalized_value': syncPos.dy,
    });
    _notify();
  }

  static const double minTrackVerticalZoom = 0.5;
  static const double maxTrackVerticalZoom = 4.0;

  void setTrackVerticalZoom(double zoom) {
    final clamped = zoom.clamp(minTrackVerticalZoom, maxTrackVerticalZoom);
    if ((_trackVerticalZoom - clamped).abs() < 1e-4) return;
    _trackVerticalZoom = clamped;
    _notify();
  }

  void adjustTrackVerticalZoom(double delta) =>
      setTrackVerticalZoom(_trackVerticalZoom + delta);

  void scaleTrackVerticalZoom(double factor) {
    if (!factor.isFinite || factor <= 0.0) return;
    setTrackVerticalZoom(_trackVerticalZoom * factor);
  }

  /// Replaces the local master tempo map without emitting a studio mutation event.
  void replaceLocalMasterTempoMap(List<TempoAutomationNode> nodes) {
    if (nodes.isEmpty) return;
    _masterTempoMap
      ..clear()
      ..addAll(nodes)
      ..sort((a, b) => a.beat.compareTo(b.beat));
    _notify();
  }

  void addOrUpdateTempoNode(
    Object? nodeOrBeat,
    Object? bpm, {
    String timeSignature = '4/4',
    bool isRamp = false,
  }) {
    final double beatVal =
        nodeOrBeat is TempoAutomationNode
            ? nodeOrBeat.beat
            : ((nodeOrBeat as num?)?.toDouble() ?? 0.0);
    final double bpmVal =
        nodeOrBeat is TempoAutomationNode
            ? nodeOrBeat.bpm
            : ((bpm as num?)?.toDouble() ?? 120.0);
    final String sig =
        nodeOrBeat is TempoAutomationNode
            ? nodeOrBeat.timeSignature
            : timeSignature;
    final bool ramp =
        nodeOrBeat is TempoAutomationNode ? nodeOrBeat.isRamp : isRamp;
    final cBeat = math.max(0.0, beatVal), cBpm = bpmVal.clamp(20.0, 300.0);
    dispatchStudioEvent({
      'event_kind': 'upsert_tempo_node',
      'bar': (cBeat / _beatsPerBar) + 1.0,
      'bpm': cBpm,
      'curve_to_next': ramp ? 'linear' : 'step',
      'time_signature': sig,
    });
    _masterTempoMap
      ..removeWhere((n) => (n.beat - cBeat).abs() < 0.5)
      ..add(
        TempoAutomationNode(
          beat: cBeat,
          bpm: cBpm,
          timeSignature: sig,
          isRamp: ramp,
        ),
      )
      ..sort((a, b) => a.beat.compareTo(b.beat));
    _notify();
  }

  void updateTempoNodeAtIndex(
    int idx, {
    double deltaBeats = 0.0,
    double deltaBpm = 0.0,
    bool cycleTimeSignature = false,
  }) {
    if (idx < 0 || idx >= _masterTempoMap.length) return;
    // Remove the dragged node first so moving it by > 0.5 beats replaces it instead of duplicating it.
    final c = _masterTempoMap.removeAt(idx);
    final sig =
        cycleTimeSignature
            ? const ['4/4', '3/4', '6/8', '7/8'][(const [
                      '4/4',
                      '3/4',
                      '6/8',
                      '7/8',
                    ].indexOf(c.timeSignature) +
                    1) %
                4]
            : c.timeSignature;
    addOrUpdateTempoNode(
      math.max(0.0, c.beat + deltaBeats),
      (c.bpm + deltaBpm).clamp(20.0, 300.0),
      timeSignature: sig,
      isRamp: c.isRamp,
    );
  }

  void syncFromRustMetadata(
    Map<String, Object?> meta, {
    bool allowMultiNodeTempoMap = true,
    bool isExplicitLoad = false,
  }) {
    final tempo = parseTempoMapFromMetadata(
      meta['master_tempo_map'],
      beatsPerBar: _beatsPerBar,
    );
    if (tempo != null && tempo.isNotEmpty) {
      if (allowMultiNodeTempoMap || tempo.length == 1) {
        _masterTempoMap
          ..clear()
          ..addAll(tempo);
      }
    }
    // Rust `StudioArrangementClipState` encodes `start_bar` / `length_bars` / `loop_length_bars`
    // in quarter-note bars (`METADATA_BEATS_PER_BAR = 4.0`) regardless of the active song meter.
    final clips = parseArrangementClipsFromMetadata(meta['arrangement_clips']);
    if (clips != null && !isDraggingClip) {
      _pendingScriptClipSync = false;
      final incomingKeys = clips.keys.toSet();
      final prevKeys = _trackClips.keys.toSet();
      if (trackOrderOverride.isNotEmpty &&
          (trackOrderOverride.length != incomingKeys.length ||
              !trackOrderOverride.every(incomingKeys.contains))) {
        trackOrderOverride.clear();
      }
      if (prevKeys.length != incomingKeys.length ||
          !prevKeys.containsAll(incomingKeys)) {
        trackOrderOverride.clear();
      }
      final prevByClipKey = <String, ArrangementClipBlock>{
        for (final list in _trackClips.values)
          for (final c in list) '${c.trackId}::${c.clipId}': c,
      };
      onTracksReconciled?.call(incomingKeys);
      _authoritativeRustSyncedTracks
        ..clear()
        ..addAll(incomingKeys);
      _trackClips.removeWhere(
        (k, _) => !clips.containsKey(k) || (clips[k]?.isEmpty ?? true),
      );
      const defaultRustTension = 0.35;
      for (final e in clips.entries) {
        if (e.value.isEmpty) {
          _trackClips.remove(e.key);
        } else {
          _trackClips[e.key] = <ArrangementClipBlock>[
            for (final incoming in e.value)
              () {
                final prev =
                    prevByClipKey['${incoming.trackId}::${incoming.clipId}'];
                var merged = incoming;
                if (prev != null) {
                  if ((merged.curveTension - defaultRustTension).abs() < 1e-4 &&
                      (prev.curveTension - defaultRustTension).abs() >= 1e-4) {
                    merged = merged.copyWith(
                      curveTension: prev.curveTension,
                      tension: prev.curveTension,
                    );
                  }
                  if (!isExplicitLoad &&
                      merged.slipOffsetBeats.abs() < 1e-4 &&
                      prev.slipOffsetBeats.abs() >= 1e-4) {
                    merged = merged.copyWith(
                      slipOffsetBeats: prev.slipOffsetBeats,
                    );
                  }
                }
                return merged;
              }(),
          ];
        }
      }
      if (_trackClips.isEmpty) {
        final prevArr = store.arrangementSlice;
        if (prevArr != null && prevArr.clips.isNotEmpty) {
          store.applyDelta(
            StateDelta(
              rev: const Rev(0),
              changedSlices: <StudioSlice>[
                ArrangementSlice(
                  sliceVersion: SliceVersion(prevArr.sliceVersion.value + 1),
                  clips: const <ClipSummary>[],
                  markers: prevArr.markers,
                  sections: prevArr.sections,
                ),
              ],
            ),
          );
        }
      }
    }
    _notify();
  }

  List<double> synthesizeAudioPeaksFromNotes(
    List<NoteEntry> notes, {
    double lengthBeats = 4.0,
    int bucketCount = 32,
  }) {
    if (notes.isEmpty) return const <double>[];
    final buckets = List<double>.filled(bucketCount, 0.0);
    final beatsPerBucket =
        (lengthBeats <= 0.0 ? 4.0 : lengthBeats) / bucketCount;

    for (int b = 0; b < bucketCount; b++) {
      final bucketStart = b * beatsPerBucket;
      final bucketEnd = (b + 1) * beatsPerBucket;
      double maxAmp = 0.0;
      for (final note in notes) {
        final nStart = note.start.value;
        final nEnd = nStart + note.duration.value;
        if (nStart < bucketEnd && nEnd > bucketStart) {
          final progress = ((bucketStart - nStart) /
                  (note.duration.value > 0 ? note.duration.value : 1.0))
              .clamp(0.0, 1.0);
          final envelope = math.exp(-progress * 2.0);
          final amp = (note.velocity / 127.0) * envelope;
          if (amp > maxAmp) maxAmp = amp;
        }
      }
      buckets[b] = (maxAmp.clamp(0.0, 1.0) * 1000).round() / 1000.0;
    }
    return buckets;
  }

  List<NoteEntry> synthesizeNotesForTrackAndDuration(
    String trackId,
    double durationBeats, {
    int startNoteId = 1,
  }) {
    // Strictly SSOT: no mock note synthesis in Dart. Return authentic notes from PatternEditorSlice if available.
    final pe = store.patternEditorSlice;
    if (pe != null &&
        pe.activeTrackId?.value.toString() == trackId &&
        pe.notes.isNotEmpty) {
      return pe.notes;
    }
    return const <NoteEntry>[];
  }
}
