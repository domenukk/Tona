import 'dart:math' as math;
import 'dart:ui' show Offset;

/// Canonical automation breakpoint with beat coordinate, domain value, and curve tag.
typedef AutomationLaneKeyframe = ({double beat, double value, String curve});

/// Result emitted when a live automation recording pass (`Touch`, `Latch`, or `Write`)
/// commits to the Rust SSOT script/backend (`M40.3`).
final class AutomationCommitBatch {
  const AutomationCommitBatch({
    required this.target,
    required this.modeKey,
    required this.points,
    this.keyframes = const <AutomationLaneKeyframe>[],
    this.returnToValue,
    this.overwriteStartBeat,
    this.overwriteEndBeat,
  });

  final String target;
  final String modeKey;
  final List<Offset> points;
  final List<AutomationLaneKeyframe> keyframes;

  List<AutomationLaneKeyframe> get resolvedKeyframes =>
      keyframes.isNotEmpty
          ? keyframes
          : <AutomationLaneKeyframe>[
            for (final Offset p in points)
              (beat: p.dx, value: p.dy, curve: '#smooth'),
          ];

  /// Non-null after a `Touch` release that returned smoothly to the underlying curve.
  final double? returnToValue;

  /// Populated for `Write` commits showing the exact overwritten beat range.
  final double? overwriteStartBeat;
  final double? overwriteEndBeat;
}

/// Pure, strongly-typed automation recording engine implementing distinct
/// `Read`, `Touch`, `Latch`, and `Write` pass semantics (`M40.3`).
final class AutomationRecordingEngine {
  static const double _kBeatSnapEpsilon = 0.05;
  static const double _kBeatMergeEpsilon = 1e-3;
  static const double defaultTouchReturnRampBeats = 0.25;

  final Map<String, List<Offset>> livePoints = <String, List<Offset>>{};
  final Map<String, double> latchedValues = <String, double>{};
  final Set<String> latchedTargets = <String>{};
  final Set<String> activeTouchTargets = <String>{};
  final Map<String, double> touchStartBeat = <String, double>{};
  final Map<String, double> writeStartBeat = <String, double>{};
  final Map<String, double> writeEndBeat = <String, double>{};
  final Map<String, double> writeHeldValues = <String, double>{};
  final Map<String, List<AutomationLaneKeyframe>> committedCurves =
      <String, List<AutomationLaneKeyframe>>{};
  final List<AutomationCommitBatch> _pendingWrapBatches =
      <AutomationCommitBatch>[];

  double lastPlayheadBeat = 0.0;
  bool listenerAttached = false;
  bool wasPlaying = false;

  /// Drains any pre-wrap automation batches flushed when the playhead wrapped across a loop boundary (`M40.8f`).
  List<AutomationCommitBatch> drainPendingWrapBatches() {
    if (_pendingWrapBatches.isEmpty) return const <AutomationCommitBatch>[];
    final out = List<AutomationCommitBatch>.unmodifiable(_pendingWrapBatches);
    _pendingWrapBatches.clear();
    return out;
  }

  void _handleLoopWraparound({
    required String modeKey,
    required double newLoopStartBeat,
  }) {
    final preWrapEndBeat = lastPlayheadBeat;
    final prevTouchValues = <String, double>{
      for (final target in activeTouchTargets)
        if (livePoints[target]?.isNotEmpty == true)
          target: livePoints[target]!.last.dy,
    };
    final prevLatched = <String, double>{
      for (final target in latchedTargets)
        if (latchedValues[target] != null) target: latchedValues[target]!,
    };
    final prevWrite = Map<String, double>.from(writeHeldValues);
    final flushed = flushAll(modeKey: modeKey, stopBeat: preWrapEndBeat);
    if (flushed.isNotEmpty) {
      _pendingWrapBatches.addAll(flushed);
    }
    lastPlayheadBeat = newLoopStartBeat;
    for (final entry in prevTouchValues.entries) {
      activeTouchTargets.add(entry.key);
      touchStartBeat[entry.key] = newLoopStartBeat;
      livePoints[entry.key] = <Offset>[Offset(newLoopStartBeat, entry.value)];
    }
    if (modeKey == 'latch') {
      for (final entry in prevLatched.entries) {
        latchedTargets.add(entry.key);
        latchedValues[entry.key] = entry.value;
        livePoints.putIfAbsent(
          entry.key,
          () => <Offset>[Offset(newLoopStartBeat, entry.value)],
        );
      }
    } else if (modeKey == 'write') {
      for (final entry in prevWrite.entries) {
        writeStartBeat[entry.key] = newLoopStartBeat;
        writeEndBeat[entry.key] = newLoopStartBeat;
        writeHeldValues[entry.key] = entry.value;
        latchedValues[entry.key] = entry.value;
        livePoints[entry.key] = <Offset>[Offset(newLoopStartBeat, entry.value)];
      }
    }
  }

  /// Evaluates the underlying committed automation curve for [target] at [beat].
  double? evaluateUnderlyingAt(String target, double beat) {
    final pts = committedCurves[target];
    if (pts == null || pts.isEmpty) return null;
    if (beat <= pts.first.beat) return pts.first.value;
    if (beat >= pts.last.beat) return pts.last.value;
    for (int i = 0; i < pts.length - 1; i++) {
      final a = pts[i];
      final b = pts[i + 1];
      if (beat >= a.beat && beat <= b.beat) {
        if (a.curve.toLowerCase().contains('step')) {
          return a.value;
        }
        final span = b.beat - a.beat;
        if (span <= 1e-6) return b.value;
        final t = ((beat - a.beat) / span).clamp(0.0, 1.0);
        return a.value + (b.value - a.value) * t;
      }
    }
    return pts.last.value;
  }

  /// Replaces the underlying reference curve for [target] sorted ascending by beat.
  void seedUnderlyingCurve(String target, List<AutomationLaneKeyframe> points) {
    final copy = List<AutomationLaneKeyframe>.from(points)..sort(
      (AutomationLaneKeyframe a, AutomationLaneKeyframe b) =>
          a.beat.compareTo(b.beat),
    );
    committedCurves[target] = copy;
  }

  /// Buffers a live automation sample according to [modeKey] (`read`/`touch`/`latch`/`write`).
  bool recordSample({
    required String target,
    required String modeKey,
    required double beat,
    required double domainValue,
  }) {
    if (modeKey == 'read' || !domainValue.isFinite || target.isEmpty) {
      return false;
    }
    final safeBeat = math.max(0.0, beat);
    if (safeBeat + 0.25 < lastPlayheadBeat) {
      _handleLoopWraparound(modeKey: modeKey, newLoopStartBeat: safeBeat);
    }
    lastPlayheadBeat = safeBeat;
    final buf = livePoints.putIfAbsent(target, () => <Offset>[]);
    _upsertLivePoint(buf, safeBeat, domainValue);
    activeTouchTargets.add(target);
    touchStartBeat.putIfAbsent(target, () => safeBeat);
    if (modeKey == 'latch') {
      latchedTargets.add(target);
      latchedValues[target] = domainValue;
    } else if (modeKey == 'write') {
      final prevStart = writeStartBeat[target];
      writeStartBeat[target] =
          prevStart == null ? safeBeat : math.min(prevStart, safeBeat);
      final prevEnd = writeEndBeat[target];
      writeEndBeat[target] =
          prevEnd == null ? safeBeat : math.max(prevEnd, safeBeat);
      writeHeldValues[target] = domainValue;
      latchedValues[target] = domainValue;
    }
    return true;
  }

  /// Arms [target] for continuous `Write` overwrite before any knob drag occurs.
  void armWriteTarget({
    required String target,
    required double beat,
    required double currentValue,
  }) {
    if (target.isEmpty || !currentValue.isFinite) return;
    final safeBeat = math.max(0.0, beat);
    writeStartBeat.putIfAbsent(target, () => safeBeat);
    writeEndBeat[target] = math.max(writeEndBeat[target] ?? safeBeat, safeBeat);
    writeHeldValues[target] = currentValue;
    final buf = livePoints.putIfAbsent(target, () => <Offset>[]);
    if (buf.isEmpty) {
      buf.add(Offset(safeBeat, currentValue));
    }
  }

  /// Advances playhead during playback, extending `Latch` held values and `Write` spans.
  /// Returns target -> held domain values to push straight to live DSP nodes.
  Map<String, double> advancePlayhead({
    required String modeKey,
    required double currentBeat,
  }) {
    final safeBeat = math.max(0.0, currentBeat);
    if (safeBeat + 0.25 < lastPlayheadBeat) {
      _handleLoopWraparound(modeKey: modeKey, newLoopStartBeat: safeBeat);
    }
    lastPlayheadBeat = safeBeat;
    final dspUpdates = <String, double>{};
    if (modeKey == 'latch') {
      for (final target in latchedTargets) {
        final held = latchedValues[target];
        if (held == null) continue;
        final buf = livePoints.putIfAbsent(target, () => <Offset>[]);
        _extendFlatEndpoint(buf, safeBeat, held);
        dspUpdates[target] = held;
      }
    } else if (modeKey == 'write') {
      for (final target in writeHeldValues.keys) {
        final held = writeHeldValues[target];
        if (held == null) continue;
        writeStartBeat.putIfAbsent(target, () => safeBeat);
        writeEndBeat[target] = math.max(
          writeEndBeat[target] ?? safeBeat,
          safeBeat,
        );
        final buf = livePoints.putIfAbsent(target, () => <Offset>[]);
        _extendFlatEndpoint(buf, safeBeat, held);
        dspUpdates[target] = held;
      }
    }
    return dspUpdates;
  }

  /// Handles user pointer/knob release on [target]:
  /// - `touch`: immediately appends return-to-underlying-curve point and emits batch.
  /// - `latch`: holds latched value while [isPlaying] (`null`); flushes when stopped.
  /// - `write`: continues overwriting played span while [isPlaying] (`null`); flushes when stopped.
  AutomationCommitBatch? handleGestureRelease({
    required String target,
    required String modeKey,
    required bool isPlaying,
    double? releaseBeat,
    double returnRampBeats = defaultTouchReturnRampBeats,
    double? fallbackBaselineValue,
  }) {
    activeTouchTargets.remove(target);
    if (modeKey == 'read') return null;
    if (modeKey == 'touch') {
      final raw = livePoints.remove(target);
      final spanStart = touchStartBeat.remove(target);
      latchedValues.remove(target);
      if (raw == null || raw.isEmpty) return null;
      final points = List<Offset>.from(raw)
        ..sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
      final tailBeat = math.max(points.last.dx, releaseBeat ?? points.last.dx);
      final ramp = math.max(0.02, returnRampBeats);
      final returnBeat = tailBeat + ramp;
      final baseline =
          evaluateUnderlyingAt(target, returnBeat) ?? fallbackBaselineValue;
      if (baseline != null && baseline.isFinite) {
        if ((points.last.dx - tailBeat).abs() > _kBeatMergeEpsilon) {
          points.add(Offset(tailBeat, points.last.dy));
        }
        points.add(Offset(returnBeat, baseline));
      }
      final merged = _mergeIntoCommitted(
        target: target,
        newPoints: points,
        replaceFromBeat: spanStart ?? points.first.dx,
        replaceToBeat: baseline != null ? returnBeat : points.last.dx,
      );
      return AutomationCommitBatch(
        target: target,
        modeKey: 'touch',
        points: List<Offset>.unmodifiable(merged.points),
        keyframes: List<AutomationLaneKeyframe>.unmodifiable(merged.keyframes),
        returnToValue: baseline,
      );
    }
    if (isPlaying) {
      // Both Latch & Write hold through playback after knob release; committed on stop.
      if (releaseBeat != null && modeKey == 'latch') {
        final held = latchedValues[target];
        if (held != null) {
          final buf = livePoints.putIfAbsent(target, () => <Offset>[]);
          _extendFlatEndpoint(buf, math.max(0.0, releaseBeat), held);
        }
      }
      if (releaseBeat != null && modeKey == 'write') {
        writeEndBeat[target] = math.max(
          writeEndBeat[target] ?? releaseBeat,
          releaseBeat,
        );
      }
      return null;
    }
    return flushTarget(target: target, modeKey: modeKey, stopBeat: releaseBeat);
  }

  /// Commits a specific [target] immediately (explicit flush or transport stop).
  AutomationCommitBatch? flushTarget({
    required String target,
    required String modeKey,
    double? stopBeat,
  }) {
    final raw = livePoints.remove(target);
    final heldLatch = latchedValues.remove(target);
    final wasLatched = latchedTargets.remove(target);
    final wStart = writeStartBeat.remove(target);
    final wEnd = writeEndBeat.remove(target);
    final heldWrite = writeHeldValues.remove(target);
    touchStartBeat.remove(target);
    activeTouchTargets.remove(target);
    final effectiveMode = modeKey == 'read' ? 'touch' : modeKey;
    final pts = <Offset>[if (raw != null) ...raw];
    if (effectiveMode == 'latch' && wasLatched && heldLatch != null) {
      final endBeat = math.max(
        pts.isEmpty ? 0.0 : pts.last.dx,
        stopBeat ?? lastPlayheadBeat,
      );
      _extendFlatEndpoint(pts, endBeat, heldLatch);
    } else if (effectiveMode == 'write' && heldWrite != null) {
      final endBeat = math.max(
        pts.isEmpty ? (wEnd ?? 0.0) : pts.last.dx,
        stopBeat ?? wEnd ?? lastPlayheadBeat,
      );
      final startBeat = math.min(
        wStart ?? (pts.isEmpty ? endBeat : pts.first.dx),
        endBeat,
      );
      if (pts.isEmpty) {
        pts.add(Offset(startBeat, heldWrite));
      }
      _extendFlatEndpoint(pts, endBeat, heldWrite);
      pts.sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
      final merged = _mergeIntoCommitted(
        target: target,
        newPoints: pts,
        replaceFromBeat: startBeat,
        replaceToBeat: endBeat,
      );
      return AutomationCommitBatch(
        target: target,
        modeKey: 'write',
        points: List<Offset>.unmodifiable(merged.points),
        keyframes: List<AutomationLaneKeyframe>.unmodifiable(merged.keyframes),
        overwriteStartBeat: startBeat,
        overwriteEndBeat: endBeat,
      );
    }
    if (pts.isEmpty) return null;
    pts.sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
    final merged = _mergeIntoCommitted(
      target: target,
      newPoints: pts,
      replaceFromBeat: pts.first.dx,
      replaceToBeat: pts.last.dx,
    );
    return AutomationCommitBatch(
      target: target,
      modeKey: effectiveMode,
      points: List<Offset>.unmodifiable(merged.points),
      keyframes: List<AutomationLaneKeyframe>.unmodifiable(merged.keyframes),
    );
  }

  /// Flushes every buffered/latched/write target at [stopBeat] (transport stop / mode exit).
  List<AutomationCommitBatch> flushAll({
    required String modeKey,
    double? stopBeat,
  }) {
    final keys = <String>{
      ...livePoints.keys,
      ...latchedTargets,
      ...writeHeldValues.keys,
    }.toList(growable: false);
    final batches = <AutomationCommitBatch>[];
    for (final k in keys) {
      final batch = flushTarget(
        target: k,
        modeKey: modeKey,
        stopBeat: stopBeat,
      );
      if (batch != null) batches.add(batch);
    }
    return batches;
  }

  void clearVolatileState() {
    livePoints.clear();
    latchedValues.clear();
    latchedTargets.clear();
    activeTouchTargets.clear();
    touchStartBeat.clear();
    writeStartBeat.clear();
    writeEndBeat.clear();
    writeHeldValues.clear();
    _pendingWrapBatches.clear();
  }

  void _upsertLivePoint(List<Offset> buf, double beat, double value) {
    final existingIdx = buf.indexWhere(
      (Offset p) => (p.dx - beat).abs() < _kBeatSnapEpsilon,
    );
    if (existingIdx >= 0) {
      buf[existingIdx] = Offset(beat, value);
    } else {
      buf
        ..add(Offset(beat, value))
        ..sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
    }
  }

  void _extendFlatEndpoint(List<Offset> buf, double beat, double heldValue) {
    if (buf.isEmpty) {
      buf.add(Offset(beat, heldValue));
      return;
    }
    buf.sort((Offset a, Offset b) => a.dx.compareTo(b.dx));
    final last = buf.last;
    if (beat <= last.dx + _kBeatMergeEpsilon) return;
    if (buf.length >= 2) {
      final prev = buf[buf.length - 2];
      if ((prev.dy - heldValue).abs() < 1e-6 &&
          (last.dy - heldValue).abs() < 1e-6) {
        buf[buf.length - 1] = Offset(beat, heldValue);
        return;
      }
    }
    buf.add(Offset(beat, heldValue));
  }

  /// Maps a MIDI-learn binding `targetId` (e.g. `track:lead:volume`,
  /// `master:filter_cutoff`, `lead.cutoff`, `macro.energy`) to its canonical
  /// `.tona` automation parameter path (`M40.3`).
  static String resolveMidiLearnTarget(
    String rawTargetId, {
    String activeTrack = '',
  }) {
    final trimmed = rawTargetId.trim();
    if (trimmed.isEmpty) return '';
    final lower = trimmed.toLowerCase();
    if (lower == 'master:volume' || lower == 'master.volume') {
      return 'master.gain';
    }
    if (lower == 'transport:bpm' ||
        lower == 'master:bpm' ||
        lower == 'master.bpm' ||
        lower == 'bpm') {
      return 'bpm';
    }
    if (lower == 'master:filter_cutoff' || lower == 'master.filter_cutoff') {
      final track = activeTrack.trim();
      return track.isNotEmpty ? '$track.cutoff' : 'master.cutoff';
    }
    if (trimmed.contains(':')) {
      final parts = trimmed
          .split(':')
          .map((String s) => s.trim())
          .where((String s) => s.isNotEmpty)
          .toList(growable: false);
      if (parts.length >= 3 && parts.first.toLowerCase() == 'track') {
        final rawParam = parts.sublist(2).join('.');
        final param = rawParam.toLowerCase() == 'volume' ? 'gain' : rawParam;
        return '${parts[1]}.$param';
      }
      if (parts.length >= 2) {
        final rawParam = parts.sublist(1).join('.');
        final param = rawParam.toLowerCase() == 'volume' ? 'gain' : rawParam;
        return '${parts.first}.$param';
      }
    }
    return trimmed;
  }

  ({List<Offset> points, List<AutomationLaneKeyframe> keyframes})
  _mergeIntoCommitted({
    required String target,
    required List<Offset> newPoints,
    required double replaceFromBeat,
    required double replaceToBeat,
  }) {
    final existing =
        committedCurves[target] ?? const <AutomationLaneKeyframe>[];
    final lo = math.min(replaceFromBeat, replaceToBeat) - _kBeatMergeEpsilon;
    final hi = math.max(replaceFromBeat, replaceToBeat) + _kBeatMergeEpsilon;
    final merged = <AutomationLaneKeyframe>[
      for (final p in existing)
        if (p.beat < lo || p.beat > hi) p,
      for (final p in newPoints) (beat: p.dx, value: p.dy, curve: '#smooth'),
    ]..sort(
      (AutomationLaneKeyframe a, AutomationLaneKeyframe b) =>
          a.beat.compareTo(b.beat),
    );
    committedCurves[target] = merged;
    return (
      points: <Offset>[for (final p in merged) Offset(p.beat, p.value)],
      keyframes: merged,
    );
  }
}
