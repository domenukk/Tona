part of 'piano_roll_and_drums_panel.dart';

/// Crisp translucent rubber-band marquee selection rectangle painter (`M39.8`).
class _PianoRollMarqueePainter extends CustomPainter {
  const _PianoRollMarqueePainter({required this.rect, required this.color});

  final Rect rect;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final fillPaint =
        Paint()
          ..color = color.withValues(alpha: 0.16)
          ..style = PaintingStyle.fill;
    final strokePaint =
        Paint()
          ..color = color.withValues(alpha: 0.85)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2;
    canvas.drawRRect(
      RRect.fromRectAndRadius(rect, const Radius.circular(3.0)),
      fillPaint,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(rect, const Radius.circular(3.0)),
      strokePaint,
    );
  }

  @override
  bool shouldRepaint(covariant _PianoRollMarqueePainter oldDelegate) =>
      oldDelegate.rect != rect || oldDelegate.color != color;
}

extension _PianoRollMarqueeAndToolsExt on _PianoRollTouchStudioState {
  /// Resolves independent polyphonic pitches for [step] directly from the Rust `TonaDocumentLens`,
  /// overlaying any uncommitted in-flight Brush stroke cells for instant live visual feedback (`M40.8f`).
  List<PolyphonicPitchSpec> _resolveStepPolyPitches(
    MelodicSequenceLens seq,
    PianoRollStep step,
  ) {
    final base = PolyphonicPianoRollCodec.stepPitchesFromLens(step);
    if (_pendingBrushStrokeCells.isEmpty) return base;
    final matching = <PianoRollPitch>[
      for (final c in _pendingBrushStrokeCells)
        if (c.seqIndex == seq.sequenceIndex &&
            c.stepIndex == step.stepIndex &&
            base.every((PolyphonicPitchSpec p) => p.midi != c.pitch.midi))
          c.pitch,
    ];
    if (matching.isEmpty) return base;
    return <PolyphonicPitchSpec>[
      ...base,
      for (final p in matching)
        PolyphonicPitchSpec(
          noteName: p.noteName,
          midi: p.midi,
          velocity: 0.82,
          durationSteps: 1.0,
        ),
    ];
  }

  /// Updates the rubber-band marquee rect and selects all intersecting notes.
  void _selectNotesIntersectingMarquee(
    Rect rect,
    MelodicSequenceLens seq,
    List<PianoRollPitch> rowPitches,
    double rowHeight,
    double gridAreaWidth,
  ) {
    if (seq.steps.isEmpty || rowPitches.isEmpty || gridAreaWidth <= 0.0) return;
    final stepWidth = (gridAreaWidth * _horizontalZoom) / seq.steps.length;
    final nextSelected = <String>{};
    for (int r = 0; r < rowPitches.length; r++) {
      final pitch = rowPitches[r];
      final rowTop = r * rowHeight;
      final rowBottom = rowTop + rowHeight;
      if (rowBottom < rect.top || rowTop > rect.bottom) continue;
      for (int s = 0; s < seq.steps.length; s++) {
        final step = seq.steps[s];
        if (step.isRest || step.isTie) continue;
        final polyPitches = _resolveStepPolyPitches(seq, step);
        for (final p in polyPitches) {
          if (p.midi != pitch.midi) continue;
          final noteLeft = s * stepWidth;
          final noteRight =
              noteLeft + math.max(1.0, p.durationSteps) * stepWidth;
          if (noteRight >= rect.left && noteLeft <= rect.right) {
            nextSelected.add('${seq.sequenceIndex}_${s}_${pitch.noteName}');
          }
        }
      }
    }
    _refreshPianoRollState(() {
      _selectedNoteKeys
        ..clear()
        ..addAll(nextSelected);
    });
  }

  /// Copies all currently selected notes into the Piano Roll multi-note clipboard.
  void _copySelectedNotes(MelodicSequenceLens? activeSeq) {
    if (activeSeq == null || _selectedNoteKeys.isEmpty) return;
    final entries =
        <
          ({
            int stepIndex,
            int midi,
            String noteName,
            double velocity,
            double durationSteps,
            int ratchet,
            double nudgeBeats,
            String? paramLocks,
          })
        >[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final stepIdx = int.tryParse(parts[1]);
      final noteName = parts.sublist(2).join('_');
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(noteName);
      if (stepIdx == null ||
          midi == null ||
          stepIdx < 0 ||
          stepIdx >= activeSeq.steps.length) {
        continue;
      }
      final poly = _resolveStepPolyPitches(activeSeq, activeSeq.steps[stepIdx]);
      final match =
          poly.where((PolyphonicPitchSpec p) => p.midi == midi).firstOrNull;
      if (match != null) {
        entries.add((
          stepIndex: stepIdx,
          midi: match.midi,
          noteName: match.noteName,
          velocity: match.velocity,
          durationSteps: match.durationSteps,
          ratchet: match.ratchet,
          nudgeBeats: match.nudgeBeats,
          paramLocks: match.paramLocks,
        ));
      }
    }
    if (entries.isEmpty) return;
    final minStep = entries
        .map((e) => e.stepIndex)
        .reduce((int a, int b) => a < b ? a : b);
    _refreshPianoRollState(() {
      _copiedNotes = <
        ({
          int relStep,
          int midi,
          String noteName,
          double velocity,
          double durationSteps,
          int ratchet,
          double nudgeBeats,
          String? paramLocks,
        })
      >[
        for (final e in entries)
          (
            relStep: e.stepIndex - minStep,
            midi: e.midi,
            noteName: e.noteName,
            velocity: e.velocity,
            durationSteps: e.durationSteps,
            ratchet: e.ratchet,
            nudgeBeats: e.nudgeBeats,
            paramLocks: e.paramLocks,
          ),
      ];
    });
  }

  /// Pastes clipboard notes starting at the selected step / playhead offset in **1** undo step.
  void _pasteCopiedNotes(MelodicSequenceLens? activeSeq) {
    if (activeSeq == null || _copiedNotes.isEmpty) return;
    final int maxStep = math.max(0, activeSeq.steps.length - 1);
    final int rawAnchor = controller.selectedPianoRollStepIndex;
    final int anchorStep =
        rawAnchor < 0 ? 0 : (rawAnchor > maxStep ? maxStep : rawAnchor);
    final inserts = <({int stepIndex, PolyphonicPitchSpec note})>[];
    final newSelection = <String>{};
    for (final item in _copiedNotes) {
      final int targetStep = anchorStep + item.relStep;
      inserts.add((
        stepIndex: targetStep,
        note: PolyphonicPitchSpec(
          noteName: item.noteName,
          midi: item.midi,
          velocity: item.velocity,
          durationSteps: item.durationSteps,
          ratchet: item.ratchet,
          nudgeBeats: item.nudgeBeats,
          paramLocks: item.paramLocks,
        ),
      ));
      newSelection.add(
        '${activeSeq.sequenceIndex}_${targetStep}_${item.noteName}',
      );
    }
    controller.pastePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      inserts: inserts,
    );
    _refreshPianoRollState(() {
      _selectedNoteKeys
        ..clear()
        ..addAll(newSelection);
    });
  }

  /// Deletes all currently selected notes in **1** undo step while preserving unselected siblings.
  void _deleteSelectedNotes(MelodicSequenceLens? activeSeq) {
    if (activeSeq == null || _selectedNoteKeys.isEmpty) return;
    final targets = <({int stepIndex, int pitchMidi})>[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final stepIdx = int.tryParse(parts[1]);
      final noteName = parts.sublist(2).join('_');
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(noteName);
      if (stepIdx != null &&
          midi != null &&
          stepIdx >= 0 &&
          stepIdx < activeSeq.steps.length) {
        targets.add((stepIndex: stepIdx, pitchMidi: midi));
      }
    }
    controller.deletePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      targets: targets,
    );
    _refreshPianoRollState(() {
      _selectedNoteKeys.clear();
    });
  }

  /// Moves ALL selected notes together by [deltaSemitones] and/or [deltaSteps] in **1** undo step.
  void _moveSelectedNotesGroup(
    MelodicSequenceLens activeSeq, {
    int deltaSemitones = 0,
    int deltaSteps = 0,
  }) {
    if (_selectedNoteKeys.isEmpty || (deltaSemitones == 0 && deltaSteps == 0)) {
      return;
    }
    final moves =
        <
          ({
            int fromStep,
            int fromMidi,
            int toStep,
            int deltaSemitones,
            double? nudgeBeats,
          })
        >[];
    final nextKeys = <String>{};
    final int maxStep = math.max(0, activeSeq.steps.length - 1);
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final oldStep = int.tryParse(parts[1]);
      final oldName = parts.sublist(2).join('_');
      final oldMidi = PolyphonicPianoRollCodec.parseNoteNameToMidi(oldName);
      if (oldStep == null ||
          oldMidi == null ||
          oldStep < 0 ||
          oldStep >= activeSeq.steps.length) {
        continue;
      }
      final poly = _resolveStepPolyPitches(activeSeq, activeSeq.steps[oldStep]);
      final match =
          poly.where((PolyphonicPitchSpec p) => p.midi == oldMidi).firstOrNull;
      if (match == null) continue;
      final int rawNewStep = oldStep + deltaSteps;
      final int newStep =
          rawNewStep < 0 ? 0 : (rawNewStep > maxStep ? maxStep : rawNewStep);
      final newName =
          deltaSemitones == 0
              ? match.noteName
              : transposePitchName(match.noteName, deltaSemitones);
      moves.add((
        fromStep: oldStep,
        fromMidi: oldMidi,
        toStep: newStep,
        deltaSemitones: deltaSemitones,
        nudgeBeats: null,
      ));
      final nextKey = '${activeSeq.sequenceIndex}_${newStep}_$newName';
      final cachedVel = _mutedNoteVelocityCache.remove(key);
      if (cachedVel != null) {
        _mutedNoteVelocityCache[nextKey] = cachedVel;
      }
      nextKeys.add(nextKey);
    }
    if (moves.isEmpty) return;
    controller.movePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      moves: moves,
    );
    _refreshPianoRollState(() {
      _selectedNoteKeys
        ..clear()
        ..addAll(nextKeys);
    });
  }

  /// Resizes ALL selected notes together by [deltaDurationSteps] in **1** undo step.
  void _resizeSelectedNotesGroup(
    MelodicSequenceLens activeSeq,
    double deltaDurationSteps,
  ) {
    if (_selectedNoteKeys.isEmpty || deltaDurationSteps.abs() < 0.01) return;
    final resizes = <({int stepIndex, int pitchMidi, double durationSteps})>[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final stepIdx = int.tryParse(parts[1]);
      final noteName = parts.sublist(2).join('_');
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(noteName);
      if (stepIdx == null ||
          midi == null ||
          stepIdx < 0 ||
          stepIdx >= activeSeq.steps.length) {
        continue;
      }
      final poly = _resolveStepPolyPitches(activeSeq, activeSeq.steps[stepIdx]);
      final cur =
          poly.where((PolyphonicPitchSpec p) => p.midi == midi).firstOrNull;
      if (cur == null) continue;
      final nextDur = (cur.durationSteps + deltaDurationSteps).clamp(0.5, 16.0);
      resizes.add((
        stepIndex: stepIdx,
        pitchMidi: midi,
        durationSteps: nextDur,
      ));
    }
    controller.resizePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      resizes: resizes,
    );
  }

  /// Smooth Brush paint stroke: buffers painted cells during pointer drag and commits once on release (`M40.8f`).
  void _paintCellWithBrush({
    required MelodicSequenceLens seq,
    required int stepIndex,
    required PianoRollPitch pitch,
  }) {
    final cellKey = '${seq.sequenceIndex}_${stepIndex}_${pitch.midi}';
    if (_brushPaintedCells.contains(cellKey)) return;
    _brushPaintedCells.add(cellKey);
    _pendingBrushStrokeCells.add((
      seqIndex: seq.sequenceIndex,
      stepIndex: stepIndex,
      pitch: pitch,
    ));
    controller.selectPianoRollStep(stepIndex);
    controller.auditionNote(
      instrumentId: seq.instrumentId,
      noteName: pitch.noteName,
      velocity: 0.82,
    );
    _refreshPianoRollState(() {});
  }

  void _commitPendingBrushStroke() {
    if (_pendingBrushStrokeCells.isEmpty) {
      _brushPaintedCells.clear();
      return;
    }
    final stroke =
        List<({int seqIndex, int stepIndex, PianoRollPitch pitch})>.from(
          _pendingBrushStrokeCells,
        );
    _pendingBrushStrokeCells.clear();
    _brushPaintedCells.clear();
    if (stroke.length == 1) {
      final only = stroke.single;
      controller.upsertPolyphonicPianoRollNote(
        seqIndex: only.seqIndex,
        stepIndex: only.stepIndex,
        noteName: only.pitch.noteName,
        velocity: 0.82,
        durationSteps: 1.0,
        audition: false,
      );
      return;
    }
    controller.pastePolyphonicPianoRollNotes(
      seqIndex: stroke.first.seqIndex,
      inserts: <({int stepIndex, PolyphonicPitchSpec note})>[
        for (final cell in stroke)
          (
            stepIndex: cell.stepIndex,
            note: PolyphonicPitchSpec(
              noteName: cell.pitch.noteName,
              midi: cell.pitch.midi,
              velocity: 0.82,
              durationSteps: 1.0,
            ),
          ),
      ],
    );
  }

  ({int stepIndex, int? pitchMidi, PolyphonicPitchSpec? spec})
  _resolveInspectedNote(MelodicSequenceLens seq) {
    if (_selectedNoteKeys.isNotEmpty) {
      final parts = _selectedNoteKeys.first.split('_');
      if (parts.length >= 3) {
        final s = int.tryParse(parts[1]);
        final name = parts.sublist(2).join('_');
        final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(name);
        if (s != null && s >= 0 && s < seq.steps.length) {
          final poly = _resolveStepPolyPitches(seq, seq.steps[s]);
          final match =
              midi != null
                  ? poly
                      .where((PolyphonicPitchSpec p) => p.midi == midi)
                      .firstOrNull
                  : poly.firstOrNull;
          return (stepIndex: s, pitchMidi: match?.midi ?? midi, spec: match);
        }
      }
    }
    final stepIdx = _resolveSelectedStepIndex(seq);
    if (stepIdx >= 0 && stepIdx < seq.steps.length) {
      final poly = _resolveStepPolyPitches(seq, seq.steps[stepIdx]);
      return (
        stepIndex: stepIdx,
        pitchMidi: poly.firstOrNull?.midi,
        spec: poly.firstOrNull,
      );
    }
    return (stepIndex: 0, pitchMidi: null, spec: null);
  }

  void _selectAllNotesInSequence(MelodicSequenceLens activeSeq) {
    final nextSelected = <String>{};
    for (int s = 0; s < activeSeq.steps.length; s++) {
      final step = activeSeq.steps[s];
      if (step.isRest || step.isTie) continue;
      final poly = _resolveStepPolyPitches(activeSeq, step);
      for (final p in poly) {
        nextSelected.add('${activeSeq.sequenceIndex}_${s}_${p.noteName}');
      }
    }
    _refreshPianoRollState(() {
      _selectedNoteKeys
        ..clear()
        ..addAll(nextSelected);
    });
  }

  void _duplicateSelectedNotesAfterMaxEnd(MelodicSequenceLens activeSeq) {
    if (_selectedNoteKeys.isEmpty) return;
    final entries = <({int stepIndex, PolyphonicPitchSpec spec})>[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final stepIdx = int.tryParse(parts[1]);
      final noteName = parts.sublist(2).join('_');
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(noteName);
      if (stepIdx == null ||
          midi == null ||
          stepIdx < 0 ||
          stepIdx >= activeSeq.steps.length) {
        continue;
      }
      final poly = _resolveStepPolyPitches(activeSeq, activeSeq.steps[stepIdx]);
      final match =
          poly.where((PolyphonicPitchSpec p) => p.midi == midi).firstOrNull;
      if (match != null) {
        entries.add((stepIndex: stepIdx, spec: match));
      }
    }
    if (entries.isEmpty) return;
    final minStartStep = entries.map((e) => e.stepIndex).reduce(math.min);
    final maxEndStep = entries
        .map((e) => (e.stepIndex + math.max(1.0, e.spec.durationSteps)).ceil())
        .reduce(math.max);
    final spanSteps = math.max(1, maxEndStep - minStartStep);
    final inserts = <({int stepIndex, PolyphonicPitchSpec note})>[];
    final nextSelection = <String>{};
    for (final e in entries) {
      final targetStep = e.stepIndex + spanSteps;
      inserts.add((stepIndex: targetStep, note: e.spec));
      nextSelection.add(
        '${activeSeq.sequenceIndex}_${targetStep}_${e.spec.noteName}',
      );
    }
    controller.pastePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      inserts: inserts,
    );
    _refreshPianoRollState(() {
      _selectedNoteKeys
        ..clear()
        ..addAll(nextSelection);
    });
  }

  void _toggleMuteSelectedNotesVelocity(MelodicSequenceLens activeSeq) {
    if (_selectedNoteKeys.isEmpty) return;
    final entries = <({String key, int stepIndex, PolyphonicPitchSpec spec})>[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final stepIdx = int.tryParse(parts[1]);
      final noteName = parts.sublist(2).join('_');
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(noteName);
      if (stepIdx == null ||
          midi == null ||
          stepIdx < 0 ||
          stepIdx >= activeSeq.steps.length) {
        continue;
      }
      final poly = _resolveStepPolyPitches(activeSeq, activeSeq.steps[stepIdx]);
      final match =
          poly.where((PolyphonicPitchSpec p) => p.midi == midi).firstOrNull;
      if (match != null) {
        entries.add((key: key, stepIndex: stepIdx, spec: match));
      }
    }
    if (entries.isEmpty) return;
    final allMuted = entries.every((e) => e.spec.velocity <= 0.02);
    final inserts = <({int stepIndex, PolyphonicPitchSpec note})>[];
    for (final e in entries) {
      final double nextVel;
      if (allMuted) {
        nextVel = (_mutedNoteVelocityCache.remove(e.key) ?? 0.85).clamp(
          0.10,
          1.0,
        );
      } else {
        if (e.spec.velocity > 0.02) {
          _mutedNoteVelocityCache[e.key] = e.spec.velocity;
        }
        nextVel = 0.01;
      }
      inserts.add((
        stepIndex: e.stepIndex,
        note: PolyphonicPitchSpec(
          noteName: e.spec.noteName,
          midi: e.spec.midi,
          velocity: nextVel,
          durationSteps: e.spec.durationSteps,
          ratchet: e.spec.ratchet,
          nudgeBeats: e.spec.nudgeBeats,
          paramLocks: e.spec.paramLocks,
        ),
      ));
    }
    controller.pastePolyphonicPianoRollNotes(
      seqIndex: activeSeq.sequenceIndex,
      inserts: inserts,
    );
    _refreshPianoRollState(() {});
  }

  KeyEventResult _handlePianoRollShortcutKey(
    FocusNode node,
    KeyEvent event,
    MelodicSequenceLens? activeSeq,
  ) {
    if (event is! KeyDownEvent ||
        activeSeq == null ||
        TextFocusPolicy.isTextInputFocused()) {
      return KeyEventResult.ignored;
    }
    if (!_pianoRollFocusNode.hasPrimaryFocus) {
      _pianoRollFocusNode.requestFocus();
    }
    final hw = HardwareKeyboard.instance;
    final isMod = hw.isMetaPressed || hw.isControlPressed;
    final isAlt = hw.isAltPressed;
    final isShift = hw.isShiftPressed;
    final key = event.logicalKey;

    if (isMod && !isAlt) {
      if (key == LogicalKeyboardKey.keyA) {
        _selectAllNotesInSequence(activeSeq);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.keyC) {
        _copySelectedNotes(activeSeq);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.keyX) {
        if (_selectedNoteKeys.isNotEmpty) {
          _copySelectedNotes(activeSeq);
          _deleteSelectedNotes(activeSeq);
          return KeyEventResult.handled;
        }
      }
      if (key == LogicalKeyboardKey.keyV) {
        _pasteCopiedNotes(activeSeq);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.keyD) {
        if (_selectedNoteKeys.isNotEmpty) {
          _duplicateSelectedNotesAfterMaxEnd(activeSeq);
          return KeyEventResult.handled;
        }
      }
      if (key == LogicalKeyboardKey.equal ||
          key == LogicalKeyboardKey.add ||
          key == LogicalKeyboardKey.numpadAdd) {
        _applyPianoRollZoom(
          nextHZoom: _horizontalZoom * kPianoRollZoomButtonHFactor,
        );
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.minus ||
          key == LogicalKeyboardKey.numpadSubtract) {
        _applyPianoRollZoom(
          nextHZoom: _horizontalZoom / kPianoRollZoomButtonHFactor,
        );
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.digit0 ||
          key == LogicalKeyboardKey.numpad0) {
        _setPianoRollZoom(1.0, 1.0, fitToView: true);
        return KeyEventResult.handled;
      }
    }

    if (!isMod && !isAlt) {
      if (key == LogicalKeyboardKey.delete ||
          key == LogicalKeyboardKey.backspace) {
        if (_selectedNoteKeys.isNotEmpty) {
          _deleteSelectedNotes(activeSeq);
          return KeyEventResult.handled;
        }
      }
      if (key == LogicalKeyboardKey.digit0 ||
          key == LogicalKeyboardKey.numpad0) {
        if (_selectedNoteKeys.isNotEmpty) {
          _toggleMuteSelectedNotesVelocity(activeSeq);
          return KeyEventResult.handled;
        }
      }
      if (_selectedNoteKeys.isNotEmpty) {
        if (key == LogicalKeyboardKey.arrowUp) {
          _moveSelectedNotesGroup(activeSeq, deltaSemitones: isShift ? 12 : 1);
          return KeyEventResult.handled;
        }
        if (key == LogicalKeyboardKey.arrowDown) {
          _moveSelectedNotesGroup(
            activeSeq,
            deltaSemitones: isShift ? -12 : -1,
          );
          return KeyEventResult.handled;
        }
        if (key == LogicalKeyboardKey.arrowLeft) {
          _moveSelectedNotesGroup(activeSeq, deltaSteps: -1);
          return KeyEventResult.handled;
        }
        if (key == LogicalKeyboardKey.arrowRight) {
          _moveSelectedNotesGroup(activeSeq, deltaSteps: 1);
          return KeyEventResult.handled;
        }
      }
    }
    return KeyEventResult.ignored;
  }

  double _resolveStepBeats(int totalSteps, double stepDurationBeats) =>
      totalSteps <= 8
          ? 1.0
          : (stepDurationBeats > 0.0 ? stepDurationBeats : 0.25);

  String _formatStepBeatRulerLabel(
    int stepIndex,
    int totalSteps,
    double stepDurationBeats, {
    double cellWidth = 64.0,
    String? gridDivision,
    double? beatOffsetOverride,
  }) {
    final activeGrid = (gridDivision ?? '').toUpperCase();
    if (activeGrid == '1/8T' || activeGrid == '1/16T') {
      final int stepsPerBeat = activeGrid == '1/8T' ? 3 : 6;
      final int beatIdx = stepIndex ~/ stepsPerBeat;
      final int sub = (stepIndex % stepsPerBeat) + 1;
      final int bar = (beatIdx ~/ 4) + 1;
      final int beatInBar = (beatIdx % 4) + 1;
      if (sub == 1) return cellWidth < 30.0 ? '$beatInBar' : '$bar.$beatInBar';
      return cellWidth < 30.0 ? 't' : '.${sub}t';
    }
    final ts = controller.transport.timeSignature;
    final slash = ts.indexOf('/');
    final tsNum =
        slash > 0 ? (int.tryParse(ts.substring(0, slash).trim()) ?? 4) : 4;
    final bpb = _resolvePianoRollBeatsPerBar(ts);
    if (tsNum > 4 && totalSteps == 16) {
      final beatIdx = (stepIndex * tsNum / totalSteps).floor();
      final beatInBar = beatIdx + 1;
      final firstStepOfBeat = ((beatIdx * totalSteps) / tsNum).ceil();
      if (stepIndex == firstStepOfBeat) {
        return cellWidth < 30.0 ? '$beatInBar' : '1.$beatInBar';
      }
      final sub = (stepIndex - firstStepOfBeat) + 1;
      if (cellWidth < 30.0) return '·';
      return cellWidth < 52.0 ? '.$sub' : '1.$beatInBar.$sub';
    }
    final beatOffset =
        beatOffsetOverride ??
        (stepIndex * _resolveStepBeats(totalSteps, stepDurationBeats));
    final bar = (beatOffset / bpb).floor() + 1;
    final beatInBar = (beatOffset % bpb).floor() + 1;
    final sixteenth =
        (((beatOffset - beatOffset.floor()) * 4.0).round() % 4) + 1;
    if (cellWidth < 30.0) {
      if (sixteenth != 1) return '·';
      final isMultiBar =
          (totalSteps * _resolveStepBeats(totalSteps, stepDurationBeats)) >
          bpb + 1e-4;
      if (isMultiBar) {
        return beatInBar == 1
            ? (cellWidth >= 22.0 ? '$bar.1' : '$bar')
            : '.$beatInBar';
      }
      return '$beatInBar';
    }
    if (sixteenth == 1) return '$bar.$beatInBar';
    if (cellWidth < 52.0) return '.$sixteenth';
    return '$bar.$beatInBar.$sixteenth';
  }

  static bool _isMelodicInstrumentModule(String rawType) {
    final t = rawType.toLowerCase();
    return !t.contains('drum') &&
        !t.contains('audio') &&
        !t.contains('sampler') &&
        !t.contains('bus') &&
        !t.contains('return');
  }

  void _createMelodicClipFromEmptyState() {
    final controller = widget.controller;
    String? targetTrack;
    final selectedId = controller.selectedInstrumentId?.trim();
    if (selectedId != null && selectedId.isNotEmpty) {
      final selectedInst =
          controller.lens.instruments
              .where(
                (i) => i.instrumentId.toLowerCase() == selectedId.toLowerCase(),
              )
              .firstOrNull;
      if (selectedInst != null &&
          _isMelodicInstrumentModule(selectedInst.moduleType)) {
        targetTrack = selectedInst.instrumentId;
      }
    }
    targetTrack ??=
        controller.lens.instruments
            .where((i) => _isMelodicInstrumentModule(i.moduleType))
            .firstOrNull
            ?.instrumentId;
    if (targetTrack != null) {
      final sigParts = controller.transport.timeSignature.split('/');
      final numVal =
          sigParts.length == 2 ? int.tryParse(sigParts[0].trim()) : null;
      final denVal =
          sigParts.length == 2 ? int.tryParse(sigParts[1].trim()) : null;
      final barBeats =
          (numVal != null && denVal != null && numVal > 0 && denVal > 0)
              ? numVal * (4.0 / denVal)
              : 4.0;
      controller.createEmptyLaneClip(
        trackId: targetTrack,
        startBeat: controller.currentBeat,
        durationBeats: barBeats,
      );
    } else {
      controller.spawnInstrument(varName: 'lead', moduleType: 'PolySynth');
    }
  }
}
