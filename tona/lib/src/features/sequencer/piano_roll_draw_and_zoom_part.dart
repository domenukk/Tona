part of 'piano_roll_and_drums_panel.dart';

/// Piano Roll horizontal and vertical zoom bounds and interaction constants.
const double kPianoRollMinHorizontalZoom = 1.0;
const double kPianoRollMaxHorizontalZoom = 12.0;
const double kPianoRollMinVerticalZoom = 0.55;
const double kPianoRollMaxVerticalZoom = 3.0;
const double kPianoRollMinRowHeightPx = 10.0;
const double kPianoRollMaxRowHeightPx = 64.0;
const double kPianoRollPhoneBreakpointPx = 600.0;
const double kPianoRollPhoneMinStepWidthPx = 24.0;
const double kPianoRollPhoneBaseRowHeightPx = 30.0;
const double kPianoRollZoomButtonHFactor = 1.25;
const double kPianoRollZoomButtonVFactor = 1.15;
const double kPianoRollDefaultDrawVelocity = 0.80;
const double _kPianoRollZoomDeltaEpsilon = 1e-4;
const double _kPianoRollZoomActiveThreshold = 1.001;

/// Resolved start step and inclusive length in steps for a click-and-drag note draw.
@immutable
class PianoRollDrawnNoteSpan {
  const PianoRollDrawnNoteSpan({
    required this.startStep,
    required this.durationSteps,
  });

  final int startStep;
  final int durationSteps;
}

/// Pure span computation from the cell where drag started (`anchorStepIndex`) and
/// the pointer's X coordinate relative to that cell's left edge (`localDx`).
PianoRollDrawnNoteSpan computePianoRollDrawnNoteSpan({
  required int anchorStepIndex,
  required double localDx,
  required double stepWidthPx,
  required int totalSteps,
}) {
  if (totalSteps <= 0) {
    return const PianoRollDrawnNoteSpan(startStep: 0, durationSteps: 1);
  }
  final clampedAnchor = anchorStepIndex.clamp(0, totalSteps - 1);
  final safeStepW = math.max(1.0, stepWidthPx);
  final stepDelta = localDx.isFinite ? (localDx / safeStepW).floor() : 0;
  final cursorStep = (clampedAnchor + stepDelta).clamp(0, totalSteps - 1);
  final startStep = math.min(clampedAnchor, cursorStep);
  final endStep = math.max(clampedAnchor, cursorStep);
  final durationSteps = (endStep - startStep + 1).clamp(
    1,
    totalSteps - startStep,
  );
  return PianoRollDrawnNoteSpan(
    startStep: startStep,
    durationSteps: durationSteps,
  );
}

final class _PianoRollNoteDrawSession {
  _PianoRollNoteDrawSession({
    required this.seq,
    required this.anchorStepIndex,
    required this.startStepIndex,
    required this.durationSteps,
    required this.pitch,
    required this.stepWidthPx,
  });

  final MelodicSequenceLens seq;
  final int anchorStepIndex;
  int startStepIndex;
  int durationSteps;
  final PianoRollPitch pitch;
  final double stepWidthPx;
}

final class _PianoRollVerticalZoomAnchor {
  const _PianoRollVerticalZoomAnchor({
    required this.sequenceKey,
    required this.cursorY,
    required this.rowFraction,
  });

  final String sequenceKey;
  final double cursorY;
  final double rowFraction;
}

extension _PianoRollDrawAndZoomExt on _PianoRollTouchStudioState {
  double _resolveEffectiveHorizontalZoom(
    BuildContext context,
    double viewportWidth,
    int stepsCount,
  ) {
    final isPhone =
        MediaQuery.sizeOf(context).width < kPianoRollPhoneBreakpointPx;
    if (!isPhone ||
        _phoneZoomFitRequested ||
        stepsCount <= 0 ||
        viewportWidth <= 1.0) {
      return _horizontalZoom;
    }
    final minPhoneZoom = ((stepsCount * kPianoRollPhoneMinStepWidthPx) /
            viewportWidth)
        .clamp(kPianoRollMinHorizontalZoom, kPianoRollMaxHorizontalZoom);
    return math.max(_horizontalZoom, minPhoneZoom);
  }

  String _pitchSequenceIdentity(MelodicSequenceLens seq) =>
      '${seq.sequenceIndex}_${seq.sectionName}_${seq.instrumentId}';

  void _emitDrawPreview(_PianoRollNoteDrawSession session) {
    _noteDragPreviewNotifier.value = PianoRollNoteDragPreview(
      kind: PianoRollNoteDragKind.draw,
      seqIndex: session.seq.sequenceIndex,
      sourceStepIndex: session.startStepIndex,
      sourceMidi: session.pitch.midi,
      sourcePitchName: session.pitch.noteName,
      sourceSpanSteps: session.durationSteps,
      deltaSteps: 0,
      deltaSemitones: 0,
      previewDurationSteps: session.durationSteps.toDouble(),
      velocity: kPianoRollDefaultDrawVelocity,
      isChordNote: false,
    );
  }

  void _beginEmptyCellNoteDraw({
    required MelodicSequenceLens seq,
    required int stepIndex,
    required PianoRollPitch pitch,
    required double stepWidthPx,
    required double localDx,
  }) {
    if (seq.steps.isEmpty) return;
    if (!_pianoRollFocusNode.hasFocus) {
      _pianoRollFocusNode.requestFocus();
    }
    final span = computePianoRollDrawnNoteSpan(
      anchorStepIndex: stepIndex,
      localDx: localDx,
      stepWidthPx: stepWidthPx,
      totalSteps: seq.steps.length,
    );
    final session = _PianoRollNoteDrawSession(
      seq: seq,
      anchorStepIndex: stepIndex,
      startStepIndex: span.startStep,
      durationSteps: span.durationSteps,
      pitch: pitch,
      stepWidthPx: stepWidthPx,
    );
    _activeNoteDraw = session;
    controller.selectPianoRollStep(span.startStep);
    controller.auditionNote(
      instrumentId: seq.instrumentId,
      noteName: pitch.noteName,
      velocity: kPianoRollDefaultDrawVelocity,
    );
    _emitDrawPreview(session);
  }

  void _updateEmptyCellNoteDraw(double localDx) {
    final session = _activeNoteDraw;
    if (session == null) return;
    final span = computePianoRollDrawnNoteSpan(
      anchorStepIndex: session.anchorStepIndex,
      localDx: localDx,
      stepWidthPx: session.stepWidthPx,
      totalSteps: session.seq.steps.length,
    );
    if (span.startStep == session.startStepIndex &&
        span.durationSteps == session.durationSteps) {
      return;
    }
    session.startStepIndex = span.startStep;
    session.durationSteps = span.durationSteps;
    _emitDrawPreview(session);
  }

  void _commitEmptyCellNoteDraw() {
    final session = _activeNoteDraw;
    _activeNoteDraw = null;
    _noteDragPreviewNotifier.value = null;
    if (session == null) return;

    final seq = session.seq;
    final steps = seq.steps;
    if (steps.isEmpty) return;
    final startStep = session.startStepIndex.clamp(0, steps.length - 1);
    final duration = session.durationSteps.clamp(1, steps.length - startStep);
    final pitch = session.pitch;
    final seqSig = _sequenceLensSig(seq);

    final coveredDeletes = <({int stepIndex, int pitchMidi})>[];
    for (int k = 1; k < duration && startStep + k < steps.length; k++) {
      final covered = steps[startStep + k];
      if (!covered.isRest &&
          !covered.isTie &&
          covered.pitches.any((PianoRollPitch p) => p.midi == pitch.midi)) {
        coveredDeletes.add((
          stepIndex: covered.stepIndex,
          pitchMidi: pitch.midi,
        ));
      }
    }

    _refreshPianoRollState(() {
      for (final target in coveredDeletes) {
        _optimisticNoteOverrides['${seq.sequenceIndex}_${target.stepIndex}_${target.pitchMidi}'] =
            OptimisticPianoRollNoteOverride(
              seqIndex: seq.sequenceIndex,
              stepIndex: target.stepIndex,
              midi: target.pitchMidi,
              pitchName: pitch.noteName,
              isActive: false,
              velocity: kPianoRollDefaultDrawVelocity,
              durationSteps: 1.0,
              sourceLensSignature: seqSig,
            );
      }
      _optimisticNoteOverrides['${seq.sequenceIndex}_${startStep}_${pitch.midi}'] =
          OptimisticPianoRollNoteOverride(
            seqIndex: seq.sequenceIndex,
            stepIndex: startStep,
            midi: pitch.midi,
            pitchName: pitch.noteName,
            isActive: true,
            velocity: kPianoRollDefaultDrawVelocity,
            durationSteps: duration.toDouble(),
            sourceLensSignature: seqSig,
          );
    });

    if (coveredDeletes.isNotEmpty) {
      controller.deletePolyphonicPianoRollNotes(
        seqIndex: seq.sequenceIndex,
        targets: coveredDeletes,
      );
    }
    controller.upsertPolyphonicPianoRollNote(
      seqIndex: seq.sequenceIndex,
      stepIndex: startStep,
      noteName: pitch.noteName,
      velocity: kPianoRollDefaultDrawVelocity,
      durationSteps: duration.toDouble(),
      audition: false,
    );
  }

  void _cancelEmptyCellNoteDraw() {
    if (_activeNoteDraw == null &&
        _noteDragPreviewNotifier.value?.kind != PianoRollNoteDragKind.draw) {
      return;
    }
    _activeNoteDraw = null;
    _noteDragPreviewNotifier.value = null;
  }

  double _currentHorizontalScrollOffset() {
    if (_gridHorizontalScroll.hasClients) return _gridHorizontalScroll.offset;
    if (_rulerHorizontalScroll.hasClients) return _rulerHorizontalScroll.offset;
    if (_velocityHorizontalScroll.hasClients) {
      return _velocityHorizontalScroll.offset;
    }
    return 0.0;
  }

  void _scheduleSyncedHorizontalJump(double targetOffset) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _isSyncingHorizontalScroll = true;
      for (final ctrl in <ScrollController>[
        _gridHorizontalScroll,
        _rulerHorizontalScroll,
        _velocityHorizontalScroll,
      ]) {
        if (!ctrl.hasClients || !ctrl.position.hasContentDimensions) continue;
        final clamped = targetOffset.clamp(0.0, ctrl.position.maxScrollExtent);
        if ((ctrl.offset - clamped).abs() > 0.5) {
          ctrl.jumpTo(clamped);
        }
      }
      _isSyncingHorizontalScroll = false;
    });
  }

  void _applyPianoRollZoom({
    double? nextHZoom,
    double? nextVZoom,
    double? cursorPixelX,
    double? cursorPixelY,
    bool fitToView = false,
  }) {
    final oldH = _horizontalZoom;
    final oldV = _verticalZoom;
    final targetH = (nextHZoom ?? oldH).clamp(
      kPianoRollMinHorizontalZoom,
      kPianoRollMaxHorizontalZoom,
    );
    final targetV = (nextVZoom ?? oldV).clamp(
      kPianoRollMinVerticalZoom,
      kPianoRollMaxVerticalZoom,
    );
    final hChanged = (targetH - oldH).abs() >= _kPianoRollZoomDeltaEpsilon;
    final vChanged = (targetV - oldV).abs() >= _kPianoRollZoomDeltaEpsilon;
    final nextFitFlag =
        fitToView
            ? true
            : (targetH > _kPianoRollZoomActiveThreshold
                ? false
                : _phoneZoomFitRequested);
    final fitChanged = nextFitFlag != _phoneZoomFitRequested;
    if (!hChanged && !vChanged && !fitChanged) return;

    final double? nextHOffset =
        hChanged
            ? computeAnchoredScrollOffset(
              currentOffset: _currentHorizontalScrollOffset(),
              cursorPixel: cursorPixelX ?? (_lastMatrixGridWidth * 0.5),
              oldZoom: oldH,
              newZoom: targetH,
              viewportExtent: _lastMatrixGridWidth,
            )
            : null;

    final vCtrl = _pitchScrollController;
    final double? preservedVOffset =
        (vCtrl != null && vCtrl.hasClients) ? vCtrl.offset : null;
    final activeSeq = controller.activeMelodicSequence;
    if (vChanged && preservedVOffset != null && activeSeq != null) {
      final anchorY = cursorPixelY ?? (_lastMatrixViewportHeight * 0.5);
      _pendingVerticalZoomAnchor = _PianoRollVerticalZoomAnchor(
        sequenceKey: _pitchSequenceIdentity(activeSeq),
        cursorY: anchorY,
        rowFraction:
            (preservedVOffset + anchorY) / math.max(1.0, _lastMatrixRowHeight),
      );
    }

    final crossedVirtualThreshold =
        (oldH <= _kPianoRollZoomActiveThreshold) !=
        (targetH <= _kPianoRollZoomActiveThreshold);
    _refreshPianoRollState(() {
      _horizontalZoom = targetH;
      _verticalZoom = targetV;
      _phoneZoomFitRequested = nextFitFlag;
    });

    if (nextHOffset != null && targetH > _kPianoRollZoomActiveThreshold) {
      _scheduleSyncedHorizontalJump(nextHOffset);
    }
    if (crossedVirtualThreshold &&
        !vChanged &&
        preservedVOffset != null &&
        vCtrl != null) {
      jumpScrollAfterLayout(vCtrl, preservedVOffset, isMounted: () => mounted);
    }
  }

  void _zoomPianoRollHorizontalAtCursor(
    double cursorPixelX,
    double scaleFactor,
  ) {
    final stepsLen = controller.activeMelodicSequence?.steps.length ?? 0;
    final currentEffective = _resolveEffectiveHorizontalZoom(
      context,
      _lastMatrixGridWidth,
      stepsLen,
    );
    _applyPianoRollZoom(
      nextHZoom: currentEffective * scaleFactor,
      cursorPixelX: cursorPixelX,
    );
  }

  void _zoomPianoRollVerticalAtCursor(double cursorPixelY, double scaleFactor) {
    _applyPianoRollZoom(
      nextVZoom: _verticalZoom * scaleFactor,
      cursorPixelY: cursorPixelY,
    );
  }

  void _panPianoRollHorizontal(double deltaPixels) {
    if (_gridHorizontalScroll.hasClients) {
      panScrollControllerBy(_gridHorizontalScroll, deltaPixels);
    } else if (_rulerHorizontalScroll.hasClients) {
      panScrollControllerBy(_rulerHorizontalScroll, deltaPixels);
    } else if (_velocityHorizontalScroll.hasClients) {
      panScrollControllerBy(_velocityHorizontalScroll, deltaPixels);
    }
  }

  void _panPianoRollVertical(double deltaPixels) {
    final ctrl = _pitchScrollController;
    if (ctrl != null) panScrollControllerBy(ctrl, deltaPixels);
  }

  double _resolvePitchScrollOffset({
    required MelodicSequenceLens seq,
    required List<PianoRollPitch> rowPitches,
    required double targetRowHeight,
    required double viewportHeight,
    required int noteSpanRows,
    required int minRowIdx,
  }) {
    final maxScroll = math.max(
      0.0,
      rowPitches.length * targetRowHeight - viewportHeight,
    );
    final anchor = _pendingVerticalZoomAnchor;
    if (anchor != null && anchor.sequenceKey == _pitchSequenceIdentity(seq)) {
      _pendingVerticalZoomAnchor = null;
      return (anchor.rowFraction * targetRowHeight - anchor.cursorY).clamp(
        0.0,
        maxScroll,
      );
    }
    _pendingVerticalZoomAnchor = null;
    final rawOffset =
        (noteSpanRows > 0 &&
                noteSpanRows <= (viewportHeight / targetRowHeight).round() &&
                minRowIdx >= 0)
            ? (minRowIdx * targetRowHeight).clamp(0.0, maxScroll)
            : computePianoRollInitialScrollOffset(
              seq: seq,
              rowPitches: rowPitches,
              rowHeight: targetRowHeight,
              viewportHeight: viewportHeight,
            );
    return targetRowHeight > 0.0
        ? ((rawOffset / targetRowHeight).roundToDouble() * targetRowHeight)
            .clamp(0.0, maxScroll)
        : rawOffset;
  }

  Widget _wrapRulerWithVerticalDragZoom({required Widget child}) =>
      GestureDetector(
        key: const Key('piano_roll_ruler_drag_zoom'),
        behavior: HitTestBehavior.translucent,
        onVerticalDragStart: (DragStartDetails details) {
          _rulerZoomAnchorX = details.localPosition.dx;
        },
        onVerticalDragUpdate: (DragUpdateDetails details) {
          final dy = details.delta.dy;
          if (dy == 0.0) return;
          _zoomPianoRollHorizontalAtCursor(
            _rulerZoomAnchorX ?? details.localPosition.dx,
            computeRulerDragZoomScaleFactor(dy),
          );
        },
        onVerticalDragEnd: (_) => _rulerZoomAnchorX = null,
        onVerticalDragCancel: () => _rulerZoomAnchorX = null,
        child: child,
      );

  Widget _buildStepCellGesture({
    required Key cellKey,
    required MelodicSequenceLens seq,
    required int stepIndex,
    required PianoRollPitch pitch,
    required bool isNoteActive,
    required bool explicitMusicalDuration,
    required double stepWidthPx,
    required VoidCallback onTap,
    required VoidCallback? onLongPress,
    required Widget child,
  }) {
    final canDraw =
        !isNoteActive &&
        !explicitMusicalDuration &&
        stepWidthPx > 0.0 &&
        controller.detailEditor.pianoRollToolMode == PianoRollToolMode.pencil;
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      key: cellKey,
      onTap: onTap,
      onLongPress: onLongPress,
      onHorizontalDragStart:
          canDraw
              ? (DragStartDetails d) => _beginEmptyCellNoteDraw(
                seq: seq,
                stepIndex: stepIndex,
                pitch: pitch,
                stepWidthPx: stepWidthPx,
                localDx: d.localPosition.dx,
              )
              : null,
      onHorizontalDragUpdate:
          canDraw
              ? (DragUpdateDetails d) =>
                  _updateEmptyCellNoteDraw(d.localPosition.dx)
              : null,
      onHorizontalDragEnd: canDraw ? (_) => _commitEmptyCellNoteDraw() : null,
      onHorizontalDragCancel: canDraw ? _cancelEmptyCellNoteDraw : null,
      child: child,
    );
  }

  Widget _buildEmptyMelodicClipState(
    BuildContext context,
    StudioThemeData theme,
  ) {
    final isTouch =
        MediaQuery.sizeOf(context).width < kPianoRollPhoneBreakpointPx;
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints box) {
        final compactH = box.maxHeight.isFinite && box.maxHeight < 76.0;
        final badge = Container(
          key: const Key('piano_roll_empty_state_badge'),
          height: 26.0,
          padding: const EdgeInsets.symmetric(horizontal: 10.0),
          decoration: _prClearDeco(),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              'No melodic clip on this track',
              style: _prMonoStyle(theme.secondaryText, fontSize: 11.5),
            ),
          ),
        );
        final createBtn = InkWell(
          key: const Key('piano_roll_create_clip_btn'),
          borderRadius: BorderRadius.circular(6.0),
          onTap: _createMelodicClipFromEmptyState,
          child: Container(
            height: compactH ? 26.0 : (isTouch ? 44.0 : 32.0),
            padding: const EdgeInsets.symmetric(horizontal: 14.0),
            decoration: BoxDecoration(
              color: theme.interactiveSurface,
              borderRadius: BorderRadius.circular(6.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                '+ Create Clip',
                style: _prMonoStyle(
                  theme.primaryText,
                  fontSize: 11.0,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ),
        );
        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _createMelodicClipFromEmptyState,
          child: Center(
            child: SingleChildScrollView(
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12.0,
                  vertical: 2.0,
                ),
                child: Wrap(
                  alignment: WrapAlignment.center,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: 8.0,
                  runSpacing: compactH ? 4.0 : 8.0,
                  children: <Widget>[badge, createBtn],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
