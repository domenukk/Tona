part of 'arranger_view_model.dart';

typedef ArrangerMeterSpan =
    ({
      int barNumber,
      double startBeat,
      double beatsPerBar,
      int numerator,
      int denominator,
    });

extension _ArrangerViewModelMeterPrivExt on ArrangerViewModel {
  String _resolveActiveTimeSignatureImpl() {
    if (_explicitTimeSignature != null &&
        _explicitTimeSignature!.trim().isNotEmpty) {
      return _explicitTimeSignature!.trim();
    }
    final ts = store.transportSlice;
    if (ts != null &&
        ts.timeSignatureNumerator > 0 &&
        ts.timeSignatureDenominator > 0) {
      return '${ts.timeSignatureNumerator}/${ts.timeSignatureDenominator}';
    }
    if (_masterTempoMap.isNotEmpty &&
        _masterTempoMap.first.timeSignature.contains('/')) {
      return _masterTempoMap.first.timeSignature.trim();
    }
    return '4/4';
  }

  void _setTripletGridEnabledImpl(bool enabled) {
    TimelineSubdivision? nextOverride = _gridSubdivisionOverride;
    if (nextOverride != null) {
      if (enabled && !nextOverride.isTriplet && nextOverride.beats < 1.0) {
        nextOverride =
            nextOverride == TimelineSubdivision.oneEighth
                ? TimelineSubdivision.oneEighthTriplet
                : TimelineSubdivision.oneSixteenthTriplet;
      } else if (!enabled && nextOverride.isTriplet) {
        nextOverride =
            nextOverride == TimelineSubdivision.oneEighthTriplet
                ? TimelineSubdivision.oneEighth
                : TimelineSubdivision.oneQuarter;
      }
    }
    if (_tripletGridEnabled != enabled ||
        _gridSubdivisionOverride != nextOverride) {
      _tripletGridEnabled = enabled;
      _gridSubdivisionOverride = nextOverride;
      _notifyListenersInternal();
    }
  }

  void _setGridSubdivisionOverrideImpl(TimelineSubdivision? override) {
    final nextTriplet =
        override != null ? override.isTriplet : _tripletGridEnabled;
    if (_gridSubdivisionOverride != override ||
        _tripletGridEnabled != nextTriplet) {
      _gridSubdivisionOverride = override;
      _tripletGridEnabled = nextTriplet;
      _notifyListenersInternal();
    }
  }

  TimelineSubdivision _stepGridSubdivisionImpl({required bool narrower}) {
    final current =
        _gridSubdivisionOverride ??
        TimelineSubdivision.forPxPerBeat(
          _pxPerBeat,
          triplet: _tripletGridEnabled,
        );
    final next = current.stepSubdivision(
      narrower: narrower,
      triplet: _tripletGridEnabled,
    );
    _setGridSubdivisionOverrideImpl(next);
    return next;
  }

  double _snapBeatToMultiBarBoundary(
    double safeRaw, {
    required int barsPerStep,
  }) {
    final spans = _computeSpansUpToBeat(safeRaw + 64.0);
    final meterBars = <int>{for (final m in _songMeterChanges) m.bar};
    double bestBeat = 0.0;
    double bestDist = safeRaw.abs();
    for (final sp in spans) {
      final isStepBoundary =
          ((sp.barNumber - 1) % barsPerStep == 0) ||
          meterBars.contains(sp.barNumber);
      if (!isStepBoundary) continue;
      final dist = (sp.startBeat - safeRaw).abs();
      if (dist < bestDist) {
        bestDist = dist;
        bestBeat = sp.startBeat;
      }
    }
    return bestBeat;
  }

  void _syncGridMeterContextImpl({
    required String timeSignature,
    required List<({int bar, int numerator, int denominator})> meterChanges,
    required bool tripletGridEnabled,
    TimelineSubdivision? gridSubdivisionOverride,
    bool syncSubdivisionOverride = false,
    bool notify = false,
  }) {
    final targetOverride =
        syncSubdivisionOverride
            ? gridSubdivisionOverride
            : _gridSubdivisionOverride;
    bool changed =
        _explicitTimeSignature != timeSignature ||
        _tripletGridEnabled != tripletGridEnabled ||
        _gridSubdivisionOverride != targetOverride ||
        _songMeterChanges.length != meterChanges.length;
    if (!changed) {
      for (int i = 0; i < meterChanges.length; i++) {
        if (_songMeterChanges[i] != meterChanges[i]) {
          changed = true;
          break;
        }
      }
    }
    if (!changed) return;
    _explicitTimeSignature = timeSignature;
    _songMeterChanges =
        List<({int bar, int numerator, int denominator})>.unmodifiable(
          meterChanges,
        );
    _tripletGridEnabled = tripletGridEnabled;
    _gridSubdivisionOverride = targetOverride;
    if (notify) _notifyListenersInternal();
  }

  static bool _isAsciiWordCodeUnit(int cu) =>
      (cu >= 0x30 && cu <= 0x39) ||
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      cu == 0x5F;

  static bool _isWhitespaceCodeUnit(int cu) =>
      cu == 0x20 || cu == 0x09 || cu == 0x0D || cu == 0x0A;

  static String _firstWhitespaceToken(String raw) {
    int start = 0;
    while (start < raw.length && _isWhitespaceCodeUnit(raw.codeUnitAt(start))) {
      start++;
    }
    int end = start;
    while (end < raw.length && !_isWhitespaceCodeUnit(raw.codeUnitAt(end))) {
      end++;
    }
    return raw.substring(start, end);
  }

  static bool _startsWithSongKeyword(String clean) =>
      clean.startsWith('song') &&
      (clean.length == 4 || !_isAsciiWordCodeUnit(clean.codeUnitAt(4)));

  static int _countCodeUnit(String s, int targetCu) {
    int count = 0;
    for (int i = 0; i < s.length; i++) {
      if (s.codeUnitAt(i) == targetCu) count++;
    }
    return count;
  }

  static (int value, int nextIdx)? _readPositiveIntAt(String s, int from) {
    int i = from;
    while (i < s.length && _isWhitespaceCodeUnit(s.codeUnitAt(i))) {
      i++;
    }
    final start = i;
    while (i < s.length) {
      final cu = s.codeUnitAt(i);
      if (cu < 0x30 || cu > 0x39) break;
      i++;
    }
    if (i == start) return null;
    final parsed = int.tryParse(s.substring(start, i));
    if (parsed == null || parsed < 1) return null;
    return (parsed, i);
  }

  static List<({int bar, int numerator, int denominator})>
  _parseMeterPointsOnLine(String rest) {
    final out = <({int bar, int numerator, int denominator})>[];
    int i = 0;
    while (i < rest.length) {
      final cu = rest.codeUnitAt(i);
      if (cu < 0x30 || cu > 0x39) {
        i++;
        continue;
      }
      final barRead = _readPositiveIntAt(rest, i);
      if (barRead == null) {
        i++;
        continue;
      }
      int cursor = barRead.$2;
      while (cursor < rest.length &&
          _isWhitespaceCodeUnit(rest.codeUnitAt(cursor))) {
        cursor++;
      }
      if (cursor >= rest.length || rest.codeUnitAt(cursor) != 0x3A) {
        i = barRead.$2;
        continue;
      }
      final numRead = _readPositiveIntAt(rest, cursor + 1);
      if (numRead == null) {
        i = cursor + 1;
        continue;
      }
      cursor = numRead.$2;
      while (cursor < rest.length &&
          _isWhitespaceCodeUnit(rest.codeUnitAt(cursor))) {
        cursor++;
      }
      if (cursor >= rest.length || rest.codeUnitAt(cursor) != 0x2F) {
        i = numRead.$2;
        continue;
      }
      final denRead = _readPositiveIntAt(rest, cursor + 1);
      if (denRead == null) {
        i = cursor + 1;
        continue;
      }
      out.add((
        bar: barRead.$1,
        numerator: numRead.$1,
        denominator: denRead.$1,
      ));
      i = denRead.$2;
    }
    return out;
  }

  void _syncMeterScheduleFromScript(String code) {
    String? headerSig;
    final changes = <({int bar, int numerator, int denominator})>[];
    bool inSongBlock = false;
    int braceDepth = 0;
    for (final rawLine in code.split('\n')) {
      final commentIdx = rawLine.indexOf('//');
      final clean =
          (commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine).trim();
      if (clean.isEmpty) continue;
      if (!inSongBlock) {
        if (clean.startsWith('meter:') ||
            clean.startsWith('time_sig:') ||
            clean.startsWith('time_signature:')) {
          final colon = clean.indexOf(':');
          final token = _firstWhitespaceToken(clean.substring(colon + 1));
          if (_tryParseFraction(token) != null) {
            headerSig = token;
          }
        }
        if (_startsWithSongKeyword(clean) && clean.contains('{')) {
          inSongBlock = true;
          braceDepth =
              _countCodeUnit(clean, 0x7B) - _countCodeUnit(clean, 0x7D);
          if (braceDepth <= 0) inSongBlock = false;
        }
        continue;
      }
      if (clean.startsWith('meter ') || clean.startsWith('meter\t')) {
        final rest = clean.substring(5).trim();
        for (final entry in _parseMeterPointsOnLine(rest)) {
          final idx = changes.indexWhere((c) => c.bar == entry.bar);
          if (idx >= 0) {
            changes[idx] = entry;
          } else {
            changes.add(entry);
          }
        }
      }
      braceDepth += _countCodeUnit(clean, 0x7B) - _countCodeUnit(clean, 0x7D);
      if (braceDepth <= 0) inSongBlock = false;
    }
    changes.sort((a, b) => a.bar.compareTo(b.bar));
    if (headerSig != null) {
      _explicitTimeSignature = headerSig;
    }
    _songMeterChanges =
        List<({int bar, int numerator, int denominator})>.unmodifiable(changes);
  }

  static (int, int, double)? _tryParseFraction(String raw) {
    final parts = raw.trim().split('/');
    if (parts.length != 2) return null;
    final n = int.tryParse(parts[0].trim());
    final d = int.tryParse(parts[1].trim());
    if (n == null || d == null || n <= 0 || d <= 0) return null;
    return (n, d, (n * (4.0 / d)).clamp(0.25, 64.0));
  }

  (int, int, double) _baseHeaderMeter() =>
      _tryParseFraction(activeTimeSignature) ?? (4, 4, _beatsPerBar);

  List<ArrangerMeterSpan> _computeSpansUpToBeat(double maxBeat) {
    final (baseN, baseD, baseBpb) = _baseHeaderMeter();
    final spans = <ArrangerMeterSpan>[];
    int curN = baseN, curD = baseD, mcIdx = 0, barNum = 1;
    double curBpb = baseBpb, cursorBeat = 0.0;
    final limit = math.max(maxBeat, baseBpb);
    while (cursorBeat <= limit + curBpb && barNum <= 4096) {
      while (mcIdx < _songMeterChanges.length &&
          _songMeterChanges[mcIdx].bar <= barNum) {
        curN = _songMeterChanges[mcIdx].numerator;
        curD = _songMeterChanges[mcIdx].denominator;
        curBpb = (curN * (4.0 / curD)).clamp(0.25, 64.0);
        mcIdx++;
      }
      spans.add((
        barNumber: barNum,
        startBeat: cursorBeat,
        beatsPerBar: curBpb,
        numerator: curN,
        denominator: curD,
      ));
      cursorBeat += curBpb;
      barNum++;
    }
    return spans;
  }

  ArrangerMeterSpan _resolveActiveBarSpanAtBeatImpl(double beat) {
    final safeBeat = math.max(0.0, beat);
    final spans = _computeSpansUpToBeat(safeBeat + 16.0);
    for (final sp in spans) {
      if (safeBeat >= sp.startBeat - 1e-7 &&
          safeBeat < sp.startBeat + sp.beatsPerBar - 1e-6) {
        return sp;
      }
    }
    return spans.isNotEmpty
        ? spans.last
        : (
          barNumber: 1,
          startBeat: 0.0,
          beatsPerBar: 4.0,
          numerator: 4,
          denominator: 4,
        );
  }

  double _beatToMutationBarImpl(double beat) {
    final safeBeat = math.max(0.0, beat);
    if (_songMeterChanges.isEmpty) {
      final bpb = _beatsPerBar > 0.0 ? _beatsPerBar : 4.0;
      return (safeBeat / bpb) + 1.0;
    }
    final (_, _, headerBpb) = _baseHeaderMeter();
    final safeHeaderBpb = headerBpb > 0.0 ? headerBpb : 4.0;
    final sp = _resolveActiveBarSpanAtBeatImpl(safeBeat);
    final rem = (safeBeat - sp.startBeat).clamp(0.0, sp.beatsPerBar);
    if (rem <= 1e-4) return sp.barNumber.toDouble();
    if (rem < safeHeaderBpb - 1e-4) {
      return sp.barNumber + (rem / safeHeaderBpb);
    }
    return sp.barNumber +
        math.min(1.0 - 1e-4, rem / math.max(0.25, sp.beatsPerBar));
  }

  double _beatToContinuousMeterBarImpl(double beat) {
    final safeBeat = math.max(0.0, beat);
    final sp = _resolveActiveBarSpanAtBeatImpl(safeBeat);
    final rem = (safeBeat - sp.startBeat).clamp(0.0, sp.beatsPerBar);
    return sp.barNumber + (rem / math.max(0.25, sp.beatsPerBar));
  }

  double _durationBeatsToBarsAtImpl(double startBeat, double durationBeats) {
    final safeDur = math.max(
      ArrangerViewModel.minClipDurationBeats,
      durationBeats,
    );
    if (_songMeterChanges.isEmpty) {
      final bpb = _beatsPerBar > 0.0 ? _beatsPerBar : 4.0;
      return safeDur / bpb;
    }
    final sBar = _beatToContinuousMeterBarImpl(startBeat);
    final eBar = _beatToContinuousMeterBarImpl(
      math.max(0.0, startBeat) + safeDur,
    );
    return math.max(0.015625, eBar - sBar);
  }

  void _stretchArrangementClipEndImpl(
    String id, {
    required double newEnd,
    bool commit = false,
  }) {
    final b = _findClipBlock(id);
    if (b == null) return;
    final origDur = math.max(
      ArrangerViewModel.minClipDurationBeats,
      _dragStartDur ?? b.durationBeats,
    );
    final newDur = math.max(
      ArrangerViewModel.minClipDurationBeats,
      newEnd - b.startBeat,
    );
    final ratio = (newDur / origDur).clamp(0.0625, 16.0);
    List<NoteEntry>? scaledNotes = b.notes;
    final baseNotes = _dragStretchBaseNotes ?? b.notes;
    if (!b.isAudioClip && baseNotes != null && baseNotes.isNotEmpty) {
      scaledNotes = <NoteEntry>[
        for (final n in baseNotes)
          NoteEntry(
            id: n.id,
            pitch: n.pitch,
            start: Beat(n.start.value * ratio),
            duration: Beat(math.max(0.015625, n.duration.value * ratio)),
            velocity: n.velocity,
          ),
      ];
    }
    final baseLoop = _dragStretchBaseLoopBeats ?? b.loopLengthBeats;
    final nextLoop =
        b.loopEnabled
            ? math.max(ArrangerViewModel.minClipDurationBeats, baseLoop * ratio)
            : newDur;
    final nextWarpMode =
        b.isAudioClip && b.warpMode == ArrangementClipWarpMode.off
            ? ArrangementClipWarpMode.beats
            : b.warpMode;
    final rawBaseBpm = _dragStretchBaseSourceBpm ?? b.clipBpm;
    final baseSrcBpm =
        (rawBaseBpm != null && rawBaseBpm >= 20.0) ? rawBaseBpm : 120.0;
    final nextSrcBpm =
        b.isAudioClip ? (baseSrcBpm / ratio).clamp(20.0, 300.0) : b.clipBpm;
    final updated = b.copyWith(
      durationBeats: newDur,
      lengthBeats: newDur,
      loopLengthBeats: nextLoop,
      notes: scaledNotes,
      warpMode: nextWarpMode,
      clipBpm: nextSrcBpm,
    );
    _replaceClipBlock(updated);
    if (_activeDragClipId == id) {
      _activeDragGestureKind = ClipDragGestureKind.stretchEnd;
    } else if (!commit) {
      _resolveLastWinsOverlaps(b.trackId, id);
    }
    if (commit) {
      _commitStretchedClip(updated, id);
    }
    _notify();
  }

  void _commitStretchedClip(ArrangementClipBlock b, String clipId) {
    _resolveLastWinsOverlaps(b.trackId, clipId);
    final newStartBar = _beatToMutationBarImpl(b.startBeat);
    final newLenBars = _durationBeatsToBarsAtImpl(b.startBeat, b.durationBeats);
    if (onTrimClip != null) {
      onTrimClip!(
        trackId: b.trackId,
        clipId: clipId,
        newStartBar: newStartBar,
        newLengthBars: newLenBars,
      );
    } else {
      _emitCommittedClipIntent(
        StudioIntentTrimClipEnd(
          trackId: _resolveTrackId(b.trackId),
          clipId: _resolveClipId(clipId, trackId: b.trackId),
          newEnd: Beat(b.startBeat + b.durationBeats),
        ),
      );
    }
    if (b.isAudioClip) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'update_clip_properties',
        'track_id': b.trackId,
        'clip_id': clipId,
        'clip_label': b.label,
        'start_beat': b.startBeat,
        'warp_enabled': true,
        'warp_mode': b.warpMode.tonaTag,
        if (b.clipBpm != null) 'source_bpm': b.clipBpm,
      });
    } else if (b.notes != null && b.notes!.isNotEmpty) {
      _persistStretchedMidiNotesToRust(b);
    }
    final postSync = _findClipBlock(clipId);
    if (postSync != null) {
      _replaceClipBlock(
        postSync.copyWith(
          durationBeats: b.durationBeats,
          lengthBeats: b.lengthBeats,
          loopLengthBeats: b.loopLengthBeats,
          notes: b.notes ?? postSync.notes,
          warpMode: b.warpMode,
          clipBpm: b.clipBpm ?? postSync.clipBpm,
        ),
      );
    } else {
      _insertClipBlockImpl(b);
    }
  }

  void _persistStretchedMidiNotesToRust(ArrangementClipBlock b) {
    final stretchedNotes = b.notes;
    if (stretchedNotes == null || stretchedNotes.isEmpty) return;
    final stepBeats =
        (_dragStretchStepBeats != null && _dragStretchStepBeats! > 0.0)
            ? _dragStretchStepBeats!
            : 0.25;
    int maxRequiredStep =
        math.max(1, (b.durationBeats / stepBeats).round()) - 1;
    int maxNoteEndStep = 0;
    for (final n in stretchedNotes) {
      final startStep = math.max(0, (n.start.value / stepBeats).round());
      final durSpan = math.max(1, (n.duration.value / stepBeats).ceil()) - 1;
      final endStep = startStep + durSpan;
      if (endStep > maxNoteEndStep) maxNoteEndStep = endStep;
      if (endStep > maxRequiredStep) maxRequiredStep = endStep;
    }
    final seqIdx = _dragStretchSeqIndex;
    if (seqIdx != null && maxRequiredStep >= (_dragStretchOrigStepCount ?? 0)) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'sync_polyphonic_step',
        'seq_index': seqIdx,
        'step_index': maxRequiredStep,
        'notes': const <Map<String, Object?>>[],
        'probability': 1.0,
      });
    }
    if (seqIdx != null &&
        _dragStretchBaseNotes != null &&
        _dragStretchBaseNotes!.isNotEmpty) {
      final barSteps = math.max(1, (_beatsPerBar / stepBeats).round());
      final replaceEnd = ((maxNoteEndStep ~/ barSteps) + 1) * barSteps;
      final trailingDeletes = <Map<String, Object?>>[
        for (final orig in _dragStretchBaseNotes!)
          if (math.max(0, (orig.start.value / stepBeats).round()) >= replaceEnd)
            <String, Object?>{
              'step_index': math.max(0, (orig.start.value / stepBeats).round()),
              'pitch_midi': orig.pitch,
            },
      ];
      if (trailingDeletes.isNotEmpty) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'delete_polyphonic_notes',
          'seq_index': seqIdx,
          'targets': trailingDeletes,
        });
      }
    }
    final payloadNotes = <Map<String, Object?>>[
      for (final n in stretchedNotes)
        <String, Object?>{
          'midi': n.pitch,
          'start_beat': math.max(0.0, n.start.value),
          'duration_beats': math.max(0.05, n.duration.value),
          'velocity': (n.velocity / 127.0).clamp(0.05, 1.0),
        },
    ];
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'commit_timed_retroactive_midi',
      if (seqIdx != null) 'seq_index': seqIdx,
      'track_id': b.trackId,
      'notes': payloadNotes,
      'note_count': payloadNotes.length,
      'record_mode': 'replace',
      'quantize': false,
    });
  }

  ArrangementClipBlock? _crossTrackDragPreviewForImpl(String trackId) {
    final dragId = _activeDragClipId;
    if (dragId == null ||
        _activeDragGestureKind != ClipDragGestureKind.move ||
        _dragTargetTrackId != trackId ||
        _dragStartTrackId == trackId) {
      return null;
    }
    return _findClipBlock(dragId);
  }

  void _insertClipBlockImpl(ArrangementClipBlock clip) {
    _pendingScriptClipSync = false;
    _hasInsertedDirectiveClipsSinceLoad = true;
    final list = _trackClips.putIfAbsent(
      clip.trackId,
      () => <ArrangementClipBlock>[],
    );
    final idx = list.indexWhere((c) => c.clipId == clip.clipId);
    if (idx >= 0) {
      list[idx] = clip;
    } else if (list.length == 1 &&
        (list.first.clipId.endsWith('_0') ||
            (list.first.clipId.startsWith('clip_') &&
                list.first.clipId.length > 5 &&
                int.tryParse(list.first.clipId.substring(5)) != null)) &&
        (!clip.clipId.startsWith('clip_') ||
            int.tryParse(clip.clipId.substring(5)) == null)) {
      list[0] = clip;
    } else {
      list.add(clip);
    }
    _notifyListenersInternal();
  }

  ArrangementClipBlock? _findClipBlock(String clipId) {
    _restorePreservedMutationClipsIfNeeded();
    for (final l in _trackClips.values) {
      for (final c in l) {
        if (c.clipId == clipId) return c;
      }
    }
    final mixerTracks = store.mixerSlice?.tracks;
    if (mixerTracks != null) {
      for (final t in mixerTracks) {
        clipsForTrack(t.name);
      }
    }
    final arrClips = store.arrangementSlice?.clips;
    if (arrClips != null) {
      for (final s in arrClips) {
        String? ownerTrack;
        if (mixerTracks != null) {
          for (final t in mixerTracks) {
            if (t.id == s.trackId) {
              ownerTrack = t.name;
              break;
            }
          }
        }
        clipsForTrack(ownerTrack ?? s.trackId.value.toString());
      }
    }
    for (final l in _trackClips.values) {
      for (final c in l) {
        if (c.clipId == clipId) return c;
      }
    }
    if (arrClips != null) {
      for (final s in arrClips) {
        if ('clip_${s.id.value}' == clipId ||
            s.id.value.toString() == clipId ||
            s.name == clipId) {
          String? ownerTrack;
          if (mixerTracks != null) {
            for (final t in mixerTracks) {
              if (t.id == s.trackId) {
                ownerTrack = t.name;
                break;
              }
            }
          }
          final trackKey = ownerTrack ?? s.trackId.value.toString();
          final trackList = _trackClips[trackKey];
          if (trackList != null && trackList.isNotEmpty) {
            int matchIdx = trackList.indexWhere(
              (c) => (c.startBeat - s.start.value).abs() < 0.05,
            );
            if (matchIdx < 0) matchIdx = 0;
            final aliased = trackList[matchIdx].copyWith(clipId: clipId);
            trackList[matchIdx] = aliased;
            return aliased;
          }
        }
      }
    }
    return null;
  }

  void _replaceClipBlock(ArrangementClipBlock updated) {
    _inClipMutationDispatch = true;
    for (final list in _trackClips.values) {
      final idx = list.indexWhere((c) => c.clipId == updated.clipId);
      if (idx >= 0) list[idx] = updated;
    }
    for (final pList in _preservedMutationClips.values) {
      final pIdx = pList.indexWhere((c) => c.clipId == updated.clipId);
      if (pIdx >= 0) pList[pIdx] = updated;
    }
  }

  void _notify() {
    _restorePreservedMutationClipsIfNeeded();
    _inClipMutationDispatch = false;
    _notifyListenersInternal();
  }
}
