part of 'piano_roll_and_drums_panel.dart';

String _stripDigitsAndDash(String s) {
  final buf = StringBuffer();
  for (int i = 0; i < s.length; i++) {
    final cu = s.codeUnitAt(i);
    if ((cu < 0x30 || cu > 0x39) && cu != 0x2D) buf.writeCharCode(cu);
  }
  return buf.toString();
}

int _extractRootMidiPitchClass(String root) => switch (_stripDigitsAndDash(
  root.trim(),
)) {
  'C' => 0,
  'C#' || 'Db' => 1,
  'D' => 2,
  'D#' || 'Eb' => 3,
  'E' || 'Fb' => 4,
  'F' => 5,
  'F#' || 'Gb' => 6,
  'G' => 7,
  'G#' || 'Ab' => 8,
  'A' => 9,
  'A#' || 'Bb' => 10,
  'B' || 'Cb' => 11,
  _ => 0,
};

double _resolvePianoRollBeatsPerBar(String ts) {
  final int slash = ts.indexOf('/');
  final int numVal =
      slash > 0 ? (int.tryParse(ts.substring(0, slash).trim()) ?? 4) : 4;
  final int denVal =
      slash > 0 ? (int.tryParse(ts.substring(slash + 1).trim()) ?? 4) : 4;
  return ((numVal > 0 && denVal > 0) ? numVal * (4.0 / denVal) : 4.0).clamp(
    1.0,
    16.0,
  );
}

/// Smooth VSync-interpolated `1.5 px` continuous vertical playhead cursor painter for Piano Roll (`M41.3`).
class PianoRollContinuousPlayheadPainter
    extends PianoRollSmoothPlayheadPainter {
  PianoRollContinuousPlayheadPainter({
    required this.playheadNotifier,
    required this.controller,
    required this.sectionStartBeat,
    required this.stepsCount,
    required this.beatsPerStep,
    required super.color,
    this.showTopCap = false,
  }) : super(
         repaint: playheadNotifier,
         resolveNormalizedProgress:
             () => _computeNormalizedProgress(
               playheadNotifier: playheadNotifier,
               controller: controller,
               sectionStartBeat: sectionStartBeat,
               stepsCount: stepsCount,
               beatsPerStep: beatsPerStep,
             ),
       );

  final ChangeNotifier playheadNotifier;
  final TonaStudioController controller;
  final double sectionStartBeat;
  final int stepsCount;
  final double beatsPerStep;
  final bool showTopCap;

  static double? _computeNormalizedProgress({
    required ChangeNotifier playheadNotifier,
    required TonaStudioController controller,
    required double sectionStartBeat,
    required int stepsCount,
    required double beatsPerStep,
  }) {
    if (stepsCount <= 0 || beatsPerStep <= 0.0) return null;
    final double beat =
        playheadNotifier is _PianoRollVsyncPlayheadNotifier
            ? playheadNotifier.currentBeat
            : controller.currentBeat;
    if (!controller.isPlaying && beat <= 0.0) return null;
    final totalSeqBeats = math.max(0.25, stepsCount * beatsPerStep);
    final relBeat = math.max(0.0, beat - sectionStartBeat);
    return (relBeat % totalSeqBeats) / totalSeqBeats;
  }

  double? resolvePlayheadX(double width) {
    if (width <= 1.0) return null;
    final progress = resolveNormalizedProgress();
    if (progress == null || !progress.isFinite) return null;
    return (progress * width).clamp(0.0, width);
  }

  @override
  void paint(Canvas canvas, Size size) {
    final x = resolvePlayheadX(size.width);
    if (x == null) return;
    final linePaint =
        Paint()
          ..color = color
          ..strokeWidth = 1.5;
    canvas.drawLine(Offset(x, 0.0), Offset(x, size.height), linePaint);
    if (showTopCap) {
      final cap =
          Path()
            ..moveTo(x - 4.0, 0.0)
            ..lineTo(x + 4.0, 0.0)
            ..lineTo(x, 5.0)
            ..close();
      canvas.drawPath(cap, Paint()..color = color);
    }
  }

  @override
  bool shouldRepaint(covariant PianoRollSmoothPlayheadPainter oldDelegate) {
    if (oldDelegate is! PianoRollContinuousPlayheadPainter) return true;
    return oldDelegate.playheadNotifier != playheadNotifier ||
        oldDelegate.sectionStartBeat != sectionStartBeat ||
        oldDelegate.stepsCount != stepsCount ||
        oldDelegate.beatsPerStep != beatsPerStep ||
        oldDelegate.color != color ||
        oldDelegate.showTopCap != showTopCap;
  }
}

extension _PianoRollMatrixPart on _PianoRollTouchStudioState {
  double _effectiveBeat() => math.max(
    controller.telemetryNotifier.value.currentBeat,
    controller.telemetry.currentBeat,
  );

  Widget _buildTimelineBeatRuler(
    MelodicSequenceLens seq, {
    bool compactVerticalTray = false,
  }) {
    final denseRuler = _liveKeysDeckOpen || compactVerticalTray;
    final steps = seq.steps;
    final explicitGrid = isSequentialExplicitDurationGrid(steps);
    final beatsPerStep =
        (explicitGrid && steps.isNotEmpty)
            ? (explicitGridTotalBeats(steps) / steps.length)
            : _resolveStepBeats(steps.length, seq.stepDurationBeats);
    final secStartBeat =
        controller.lens.sections
            .where(
              (SectionLens sec) =>
                  sec.name.replaceFirst('#', '').toLowerCase() ==
                  seq.sectionName.replaceFirst('#', '').toLowerCase(),
            )
            .firstOrNull
            ?.startBeat ??
        0.0;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.transport,
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        const int activePlayheadStep = -1;
        final studioTheme = _effectivePianoRollTheme(context);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        return Container(
          height: denseRuler ? 18.0 : 22.0,
          color: studioTheme.background,
          child: Row(
            children: <Widget>[
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('piano_roll_jump_section_btn'),
                onTap: () => controller.jumpToSection(seq.sectionName),
                onDoubleTap: () => controller.seekToBeat(secStartBeat),
                child: Container(
                  width: kPianoKeyboardColumnWidth,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 3.0,
                    vertical: 1.5,
                  ),
                  decoration: BoxDecoration(
                    color: studioTheme.surface,
                    border: Border(
                      right: BorderSide(color: studioTheme.divider, width: 0.8),
                    ),
                  ),
                  child: Center(
                    child: Container(
                      key: const Key('piano_roll_jump_section_badge'),
                      height: denseRuler ? 15.0 : 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      decoration: BoxDecoration(
                        color: studioTheme.card,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: activeCyan.withValues(alpha: 0.45),
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.play,
                              size: 8.5,
                              color: activeCyan,
                            ),
                            const SizedBox(width: 3.0),
                            Flexible(
                              child: Text(
                                _shortSectionLabel(seq.sectionName, maxLen: 6),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  letterSpacing: -0.35,
                                  fontWeight: FontWeight.w700,
                                  color: activeCyan,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              Expanded(
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints rulerBox) {
                    final rulerRow = Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        for (int s = 0; s < steps.length; s++)
                          Expanded(
                            child: TonaZeroLatencyTap(
                              behavior: HitTestBehavior.opaque,
                              onTap: () {
                                controller.selectPianoRollStep(s);
                                final targetBeat =
                                    explicitGrid
                                        ? explicitGridStepStartBeats(steps, s)
                                        : s * beatsPerStep;
                                controller.seekToBeat(
                                  secStartBeat + targetBeat,
                                );
                              },
                              onDoubleTap:
                                  () => controller.seekToBeat(secStartBeat),
                              child: LayoutBuilder(
                                builder: (
                                  BuildContext context,
                                  BoxConstraints stepBox,
                                ) {
                                  final showStepSubLabel =
                                      stepBox.maxWidth >= 104.0 &&
                                      _horizontalZoom <= 1.001;
                                  final bpb = _resolvePianoRollBeatsPerBar(
                                    controller.transport.timeSignature,
                                  );
                                  final beatOffset =
                                      explicitGrid
                                          ? explicitGridStepStartBeats(steps, s)
                                          : s * beatsPerStep;
                                  final activeBeatIdx =
                                      (bpb > 4.0 && steps.length == 16)
                                          ? (s * bpb / steps.length).floor()
                                          : beatOffset.floor();
                                  final isDownbeat =
                                      (bpb > 4.0 && steps.length == 16)
                                          ? s ==
                                              ((activeBeatIdx * steps.length) /
                                                      bpb)
                                                  .ceil()
                                          : (((beatOffset -
                                                              beatOffset
                                                                  .floor()) *
                                                          4.0)
                                                      .round() %
                                                  4) ==
                                              0;
                                  final isBarStart =
                                      isDownbeat &&
                                      ((beatOffset % bpb).abs() < 0.02);
                                  return Container(
                                    key: Key('piano_roll_ruler_step_$s'),
                                    decoration: BoxDecoration(
                                      color:
                                          s == activePlayheadStep
                                              ? activeCyan.withValues(
                                                alpha:
                                                    isLightMode ? 0.15 : 0.18,
                                              )
                                              : activeBeatIdx.isEven
                                              ? studioTheme.background
                                              : studioTheme.surface,
                                      border: Border(
                                        left: BorderSide(
                                          color:
                                              isBarStart
                                                  ? AppConstants.accentAmber
                                                      .withValues(alpha: 0.50)
                                                  : (isDownbeat
                                                      ? studioTheme
                                                          .secondaryText
                                                          .withValues(
                                                            alpha: 0.35,
                                                          )
                                                      : studioTheme.divider),
                                          width:
                                              isBarStart
                                                  ? 1.1
                                                  : (isDownbeat ? 0.8 : 0.5),
                                        ),
                                        bottom: BorderSide(
                                          color:
                                              s == activePlayheadStep
                                                  ? activeCyan
                                                  : Colors.transparent,
                                          width: 2.0,
                                        ),
                                      ),
                                    ),
                                    padding: EdgeInsets.symmetric(
                                      horizontal:
                                          stepBox.maxWidth < 30.0
                                              ? 0.0
                                              : (stepBox.maxWidth < 56.0
                                                  ? 1.5
                                                  : 4.0),
                                    ),
                                    child: Row(
                                      mainAxisAlignment:
                                          showStepSubLabel
                                              ? MainAxisAlignment.spaceBetween
                                              : MainAxisAlignment.center,
                                      children: <Widget>[
                                        Flexible(
                                          flex: 3,
                                          child: Container(
                                            key: Key(
                                              'piano_roll_beat_ruler_step_$s',
                                            ),
                                            height: denseRuler ? 14.0 : 16.0,
                                            padding: EdgeInsets.symmetric(
                                              horizontal:
                                                  stepBox.maxWidth < 30.0
                                                      ? 0.0
                                                      : (stepBox.maxWidth < 56.0
                                                          ? 1.5
                                                          : 4.0),
                                            ),
                                            decoration: _prClearDeco(),
                                            child: Center(
                                              widthFactor: 1.0,
                                              child: Text(
                                                _formatStepBeatRulerLabel(
                                                  s,
                                                  steps.length,
                                                  seq.stepDurationBeats,
                                                  cellWidth: stepBox.maxWidth,
                                                  gridDivision:
                                                      seq.gridDivisionLabel,
                                                  beatOffsetOverride:
                                                      explicitGrid
                                                          ? beatOffset
                                                          : null,
                                                ),
                                                overflow: TextOverflow.clip,
                                                maxLines: 1,
                                                style: _prMonoStyle(
                                                  s == activePlayheadStep
                                                      ? activeCyan
                                                      : (isBarStart
                                                          ? AppConstants
                                                              .accentAmber
                                                          : (isDownbeat
                                                              ? studioTheme
                                                                  .primaryText
                                                              : studioTheme
                                                                  .secondaryText)),
                                                  fontSize:
                                                      stepBox.maxWidth < 30.0
                                                          ? 9.0
                                                          : 10.0,
                                                  fontWeight:
                                                      isDownbeat
                                                          ? FontWeight.w700
                                                          : FontWeight.w500,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                        if (showStepSubLabel)
                                          Flexible(
                                            flex: 2,
                                            child: Container(
                                              key: Key(
                                                'piano_roll_ruler_step_badge_$s',
                                              ),
                                              height: denseRuler ? 14.0 : 16.0,
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 4.0,
                                                  ),
                                              decoration: _prClearDeco(),
                                              child: Center(
                                                widthFactor: 1.0,
                                                child: Text(
                                                  '',
                                                  overflow: TextOverflow.clip,
                                                  maxLines: 1,
                                                  style: _prMonoStyle(
                                                    s == activePlayheadStep
                                                        ? activeCyan
                                                        : studioTheme
                                                            .secondaryText,
                                                  ),
                                                ),
                                              ),
                                            ),
                                          ),
                                      ],
                                    ),
                                  );
                                },
                              ),
                            ),
                          ),
                      ],
                    );
                    final rulerStack = Stack(
                      fit: StackFit.passthrough,
                      children: <Widget>[
                        rulerRow,
                        Positioned.fill(
                          child: IgnorePointer(
                            child: CustomPaint(
                              key: const Key('piano_roll_ruler_vsync_playhead'),
                              painter: PianoRollContinuousPlayheadPainter(
                                playheadNotifier: _vsyncPlayhead,
                                controller: controller,
                                sectionStartBeat: secStartBeat,
                                stepsCount: steps.length,
                                beatsPerStep: beatsPerStep,
                                color: activeCyan,
                                showTopCap: true,
                              ),
                            ),
                          ),
                        ),
                      ],
                    );
                    final effectiveRulerZoom = _resolveEffectiveHorizontalZoom(
                      context,
                      rulerBox.maxWidth,
                      steps.length,
                    );
                    final rulerContent =
                        effectiveRulerZoom <= 1.001
                            ? rulerStack
                            : SingleChildScrollView(
                              controller: _rulerHorizontalScroll,
                              scrollDirection: Axis.horizontal,
                              child: SizedBox(
                                width: rulerBox.maxWidth * effectiveRulerZoom,
                                height: rulerBox.maxHeight,
                                child: rulerStack,
                              ),
                            );
                    return _wrapRulerWithVerticalDragZoom(child: rulerContent);
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildPitchStepMatrix(
    MelodicSequenceLens seq,
    List<PianoRollPitch> rowPitches,
    Set<int> scalePitchMidis,
    List<MelodicSequenceLens> ghostSequences,
  ) {
    final steps = seq.steps;
    final explicitGrid = isSequentialExplicitDurationGrid(steps);
    final beatsPerStep =
        (explicitGrid && steps.isNotEmpty)
            ? (explicitGridTotalBeats(steps) / steps.length)
            : _resolveStepBeats(steps.length, seq.stepDurationBeats);
    final secStartBeat =
        controller.lens.sections
            .where(
              (SectionLens sec) =>
                  sec.name.replaceFirst('#', '').toLowerCase() ==
                  seq.sectionName.replaceFirst('#', '').toLowerCase(),
            )
            .firstOrNull
            ?.startBeat ??
        0.0;
    final rootPitchClass = _extractRootMidiPitchClass(controller.lens.root);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        const int activePlayheadStep = -1;
        final studioTheme = _effectivePianoRollTheme(context);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        return LayoutBuilder(
          builder: (BuildContext context, BoxConstraints constraints) {
            final rowSpan = _computeSequenceRowSpan(seq, rowPitches);
            final minRowIdx = rowSpan.minRowIdx;
            final noteSpanRows = rowSpan.noteSpanRows;
            final isPhoneViewport =
                MediaQuery.sizeOf(context).width < kPianoRollPhoneBreakpointPx;
            final baseRowH =
                isPhoneViewport
                    ? kPianoRollPhoneBaseRowHeightPx
                    : (constraints.maxHeight < 140.0 ? 24.0 : 26.0);
            final desiredRowH = (baseRowH * _verticalZoom).clamp(
              kPianoRollMinRowHeightPx,
              kPianoRollMaxRowHeightPx,
            );
            int visibleRows =
                (rowPitches.isEmpty || constraints.maxHeight <= 40.0)
                    ? 4
                    : ((_foldToActiveNotes &&
                            rowPitches.length <= 10 &&
                            constraints.maxHeight / rowPitches.length >= 16.0)
                        ? rowPitches.length
                        : (constraints.maxHeight < 140.0 &&
                                (_verticalZoom - 1.0).abs() < 0.05
                            ? (constraints.maxHeight < 115.0
                                ? math.min(4, rowPitches.length)
                                : math.min(5, rowPitches.length))
                            : (constraints.maxHeight / desiredRowH)
                                .round()
                                .clamp(1, rowPitches.length)));
            const double minAutoFitRowHeightPx = 8.5;
            if ((_verticalZoom - 1.0).abs() < 0.05 &&
                noteSpanRows > visibleRows &&
                noteSpanRows <= 16 &&
                constraints.maxHeight / noteSpanRows >= minAutoFitRowHeightPx) {
              visibleRows = noteSpanRows;
            }
            final targetRowHeight =
                constraints.maxHeight > 40.0
                    ? (constraints.maxHeight / visibleRows)
                    : desiredRowH;
            final sig =
                '${seq.sequenceIndex}_${seq.sectionName}_${rowPitches.length}_${visibleRows}_${constraints.maxHeight.round()}_${seq.instrumentId}';
            if (_lastScrollSignature != sig || _pitchScrollController == null) {
              _lastScrollSignature = sig;
              _pitchScrollController?.dispose();
              final snappedOffset = _resolvePitchScrollOffset(
                seq: seq,
                rowPitches: rowPitches,
                targetRowHeight: targetRowHeight,
                viewportHeight: constraints.maxHeight,
                noteSpanRows: noteSpanRows,
                minRowIdx: minRowIdx,
              );
              _pitchScrollController = ScrollController(
                initialScrollOffset: snappedOffset,
              );
              WidgetsBinding.instance.addPostFrameCallback((_) {
                final ctrl = _pitchScrollController;
                if (!mounted || ctrl == null || !ctrl.hasClients) return;
                final clamped = snappedOffset.clamp(
                  0.0,
                  ctrl.position.maxScrollExtent,
                );
                if ((ctrl.offset - clamped).abs() > 0.5) {
                  ctrl.jumpTo(clamped);
                }
              });
            }
            final gridAreaWidth = math.max(
              80.0,
              constraints.maxWidth - kPianoKeyboardColumnWidth,
            );
            _lastMatrixGridWidth = gridAreaWidth;
            _lastMatrixViewportHeight = math.max(40.0, constraints.maxHeight);
            _lastMatrixRowHeight = targetRowHeight;
            final toolMode = controller.detailEditor.pianoRollToolMode;
            final double effectiveHZoom = _resolveEffectiveHorizontalZoom(
              context,
              gridAreaWidth,
              steps.length,
            );
            final double effectiveGridW = gridAreaWidth * effectiveHZoom;
            final double stepWidthPx =
                steps.isEmpty ? 0.0 : effectiveGridW / steps.length;

            void paintAtGridLocal(Offset localPos) {
              if (steps.isEmpty || rowPitches.isEmpty) return;
              final stepW = effectiveGridW / steps.length;
              final stepIdx = (localPos.dx / math.max(1.0, stepW))
                  .floor()
                  .clamp(0, steps.length - 1);
              final rowIdx = (localPos.dy / math.max(1.0, targetRowHeight))
                  .floor()
                  .clamp(0, rowPitches.length - 1);
              _paintCellWithBrush(
                seq: seq,
                stepIndex: stepIdx,
                pitch: rowPitches[rowIdx],
              );
            }

            Widget wrapGridOverlay(Widget gridChild) {
              return GestureDetector(
                key: const Key('piano_roll_grid_interaction_layer'),
                behavior: HitTestBehavior.translucent,
                onPanStart:
                    toolMode == PianoRollToolMode.pencil
                        ? (DragStartDetails details) {
                          if (!HardwareKeyboard.instance.isShiftPressed) return;
                          if (!_pianoRollFocusNode.hasFocus) {
                            _pianoRollFocusNode.requestFocus();
                          }
                          _refreshPianoRollState(() {
                            _marqueeStart = details.localPosition;
                            _marqueeRect = Rect.fromPoints(
                              details.localPosition,
                              details.localPosition,
                            );
                          });
                        }
                        : null,
                onPanUpdate:
                    toolMode == PianoRollToolMode.pencil
                        ? (DragUpdateDetails details) {
                          final start = _marqueeStart;
                          if (start == null) return;
                          final rect = Rect.fromPoints(
                            start,
                            details.localPosition,
                          );
                          _refreshPianoRollState(() => _marqueeRect = rect);
                          _selectNotesIntersectingMarquee(
                            rect,
                            seq,
                            rowPitches,
                            targetRowHeight,
                            gridAreaWidth,
                          );
                        }
                        : null,
                onPanEnd:
                    toolMode == PianoRollToolMode.pencil
                        ? (_) {
                          if (_marqueeRect != null) {
                            _selectNotesIntersectingMarquee(
                              _marqueeRect!,
                              seq,
                              rowPitches,
                              targetRowHeight,
                              gridAreaWidth,
                            );
                            _refreshPianoRollState(() {
                              _marqueeStart = null;
                              _marqueeRect = null;
                            });
                          }
                        }
                        : null,
                child: Stack(
                  children: <Widget>[
                    gridChild,
                    if (toolMode == PianoRollToolMode.select)
                      Positioned.fill(
                        child: Listener(
                          key: const Key('piano_roll_marquee_surface'),
                          behavior: HitTestBehavior.translucent,
                          onPointerDown: (PointerDownEvent e) {
                            if (!_pianoRollFocusNode.hasFocus) {
                              _pianoRollFocusNode.requestFocus();
                            }
                            final cols = math.max(1, seq.steps.length);
                            final stepW =
                                (gridAreaWidth * _horizontalZoom) / cols;
                            final rowIdx =
                                targetRowHeight > 0.0
                                    ? (e.localPosition.dy / targetRowHeight)
                                        .floor()
                                    : -1;
                            final stepIdx =
                                stepW > 0.0
                                    ? (e.localPosition.dx / stepW).floor()
                                    : -1;
                            bool hitExistingNote = false;
                            if (rowIdx >= 0 &&
                                rowIdx < rowPitches.length &&
                                stepIdx >= 0 &&
                                stepIdx < seq.steps.length) {
                              final rowPitch = rowPitches[rowIdx];
                              for (int s = 0; s <= stepIdx; s++) {
                                final st = seq.steps[s];
                                if (st.isRest || st.isTie) continue;
                                for (final p in st.pitches) {
                                  if (p.midi == rowPitch.midi ||
                                      p.noteName == rowPitch.noteName) {
                                    final span =
                                        explicitGrid
                                            ? 1.0
                                            : math.max(
                                              1.0,
                                              p.durationSteps ??
                                                  st.durationSteps,
                                            );
                                    if (stepIdx < s + span) {
                                      hitExistingNote = true;
                                      break;
                                    }
                                  }
                                }
                                if (hitExistingNote) break;
                              }
                            }
                            if (hitExistingNote) {
                              _marqueeStart = null;
                              return;
                            }
                            _refreshPianoRollState(() {
                              _marqueeStart = e.localPosition;
                              _marqueeRect = Rect.fromPoints(
                                e.localPosition,
                                e.localPosition,
                              );
                            });
                          },
                          onPointerMove: (PointerMoveEvent e) {
                            if (_marqueeStart != null) {
                              final rect = Rect.fromPoints(
                                _marqueeStart!,
                                e.localPosition,
                              );
                              _refreshPianoRollState(() => _marqueeRect = rect);
                              _selectNotesIntersectingMarquee(
                                rect,
                                seq,
                                rowPitches,
                                targetRowHeight,
                                gridAreaWidth,
                              );
                            }
                          },
                          onPointerUp: (PointerUpEvent e) {
                            if (_marqueeStart != null) {
                              final finalRect = Rect.fromPoints(
                                _marqueeStart!,
                                e.localPosition,
                              );
                              _selectNotesIntersectingMarquee(
                                finalRect,
                                seq,
                                rowPitches,
                                targetRowHeight,
                                gridAreaWidth,
                              );
                              _refreshPianoRollState(() {
                                _marqueeStart = null;
                                _marqueeRect = null;
                              });
                            }
                          },
                          onPointerCancel: (_) {
                            if (_marqueeStart != null || _marqueeRect != null) {
                              _refreshPianoRollState(() {
                                _marqueeStart = null;
                                _marqueeRect = null;
                              });
                            }
                          },
                        ),
                      ),
                    if (toolMode == PianoRollToolMode.brush)
                      Positioned.fill(
                        child: Listener(
                          key: const Key('piano_roll_brush_surface'),
                          behavior: HitTestBehavior.opaque,
                          onPointerDown: (PointerDownEvent e) {
                            if (!_pianoRollFocusNode.hasFocus) {
                              _pianoRollFocusNode.requestFocus();
                            }
                            _brushPaintedCells.clear();
                            _pendingBrushStrokeCells.clear();
                            paintAtGridLocal(e.localPosition);
                          },
                          onPointerMove: (PointerMoveEvent e) {
                            paintAtGridLocal(e.localPosition);
                          },
                          onPointerUp: (_) {
                            _commitPendingBrushStroke();
                          },
                          onPointerCancel: (_) {
                            _pendingBrushStrokeCells.clear();
                            _brushPaintedCells.clear();
                            _refreshPianoRollState(() {});
                          },
                        ),
                      ),
                    if (_marqueeRect != null)
                      Positioned.fill(
                        child: IgnorePointer(
                          child: CustomPaint(
                            key: const Key('piano_roll_marquee_box'),
                            painter: _PianoRollMarqueePainter(
                              rect: _marqueeRect!,
                              color: AppConstants.accentCyan,
                            ),
                          ),
                        ),
                      ),
                    Positioned.fill(
                      child: PianoRollDragGhostOverlay(
                        previewNotifier: _noteDragPreviewNotifier,
                        seq: seq,
                        rowPitches: rowPitches,
                        rowHeight: targetRowHeight,
                        totalSteps: steps.length,
                        studioTheme: _effectivePianoRollTheme(context),
                        pendingBrushCells: _pendingBrushStrokeCells,
                      ),
                    ),
                    Positioned.fill(
                      child: IgnorePointer(
                        child: RepaintBoundary(
                          child: CustomPaint(
                            key: const Key('piano_roll_grid_vsync_playhead'),
                            painter: PianoRollContinuousPlayheadPainter(
                              playheadNotifier: _vsyncPlayhead,
                              controller: controller,
                              sectionStartBeat: secStartBeat,
                              stepsCount: steps.length,
                              beatsPerStep: beatsPerStep,
                              color: activeCyan,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              );
            }

            final bool useVirtualList =
                effectiveHZoom <= 1.001 &&
                toolMode == PianoRollToolMode.pencil &&
                _marqueeRect == null;
            if (useVirtualList) {
              return GestureDetector(
                onScaleStart: (ScaleStartDetails d) {
                  if (d.pointerCount >= 2) {
                    _pinchBaseHZoom = _horizontalZoom;
                    _pinchBaseVZoom = _verticalZoom;
                  }
                },
                onScaleUpdate: (ScaleUpdateDetails d) {
                  if (d.pointerCount >= 2) {
                    _applyPianoRollZoom(
                      nextHZoom: _pinchBaseHZoom * d.horizontalScale,
                      nextVZoom: _pinchBaseVZoom * d.verticalScale,
                    );
                  }
                },
                child: SizedBox(
                  key: AppConstants.pianoRollCanvasKey,
                  width: constraints.maxWidth,
                  height: constraints.maxHeight,
                  child: Stack(
                    fit: StackFit.expand,
                    children: <Widget>[
                      RepaintBoundary(
                        child: ListView.builder(
                          key: ValueKey<String>('piano_roll_scroll_$sig'),
                          controller: _pitchScrollController,
                          padding: EdgeInsets.zero,
                          itemExtent: targetRowHeight,
                          itemCount: rowPitches.length,
                          itemBuilder:
                              (BuildContext ctx, int row) => _buildPitchRow(
                                seq: seq,
                                pitch: rowPitches[row],
                                steps: steps,
                                activePlayheadStep: activePlayheadStep,
                                rowHeight: targetRowHeight,
                                rootPitchClass: rootPitchClass,
                                scalePitchMidis: scalePitchMidis,
                                ghostSequences: ghostSequences,
                                stepWidthPx: stepWidthPx,
                              ),
                        ),
                      ),
                      Positioned(
                        left: kPianoKeyboardColumnWidth,
                        right: 0.0,
                        top: 0.0,
                        bottom: 0.0,
                        child: PianoRollDragGhostOverlay(
                          previewNotifier: _noteDragPreviewNotifier,
                          seq: seq,
                          rowPitches: rowPitches,
                          rowHeight: targetRowHeight,
                          totalSteps: steps.length,
                          studioTheme: _effectivePianoRollTheme(context),
                          verticalScrollController: _pitchScrollController,
                          pendingBrushCells: _pendingBrushStrokeCells,
                        ),
                      ),
                      Positioned(
                        left: kPianoKeyboardColumnWidth,
                        right: 0.0,
                        top: 0.0,
                        bottom: 0.0,
                        child: IgnorePointer(
                          child: RepaintBoundary(
                            child: CustomPaint(
                              key: const Key('piano_roll_grid_vsync_playhead'),
                              painter: PianoRollContinuousPlayheadPainter(
                                playheadNotifier: _vsyncPlayhead,
                                controller: controller,
                                sectionStartBeat: secStartBeat,
                                stepsCount: steps.length,
                                beatsPerStep: beatsPerStep,
                                color: activeCyan,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              );
            }

            final Widget keyboardColumn = PianoRollKeyboardGlissandoColumn(
              controller: controller,
              instrumentId: seq.instrumentId,
              rowPitches: rowPitches,
              rowHeight: targetRowHeight,
              child: Column(
                children: <Widget>[
                  for (int row = 0; row < rowPitches.length; row++)
                    SizedBox(
                      height: targetRowHeight,
                      child: DawPianoKeyboardKey(
                        controller: controller,
                        seq: seq,
                        pitch: rowPitches[row],
                        isBlackKey: _isBlackKeyPitchClass(
                          rowPitches[row].midi % 12,
                        ),
                        isRootPitch:
                            (rowPitches[row].midi % 12) == rootPitchClass,
                        isInScale: scalePitchMidis.contains(
                          rowPitches[row].midi % 12,
                        ),
                        degreeLabel: _intervalDegreeBadge(
                          (rowPitches[row].midi % 12 - rootPitchClass + 12) %
                              12,
                        ),
                        enableSingleTapAudition: false,
                      ),
                    ),
                ],
              ),
            );

            final Widget gridRowsColumn = wrapGridOverlay(
              Column(
                children: <Widget>[
                  for (int row = 0; row < rowPitches.length; row++)
                    _buildPitchRow(
                      seq: seq,
                      pitch: rowPitches[row],
                      steps: steps,
                      activePlayheadStep: activePlayheadStep,
                      rowHeight: targetRowHeight,
                      rootPitchClass: rootPitchClass,
                      scalePitchMidis: scalePitchMidis,
                      ghostSequences: ghostSequences,
                      includeLeftKey: false,
                      stepWidthPx: stepWidthPx,
                    ),
                ],
              ),
            );

            return GestureDetector(
              onScaleStart: (ScaleStartDetails d) {
                if (d.pointerCount >= 2) {
                  _pinchBaseHZoom = _horizontalZoom;
                  _pinchBaseVZoom = _verticalZoom;
                }
              },
              onScaleUpdate: (ScaleUpdateDetails d) {
                if (d.pointerCount >= 2) {
                  _applyPianoRollZoom(
                    nextHZoom: _pinchBaseHZoom * d.horizontalScale,
                    nextVZoom: _pinchBaseVZoom * d.verticalScale,
                  );
                }
              },
              child: SingleChildScrollView(
                key: ValueKey<String>('piano_roll_scroll_$sig'),
                controller: _pitchScrollController,
                child: SizedBox(
                  key: AppConstants.pianoRollCanvasKey,
                  width: constraints.maxWidth,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      keyboardColumn,
                      Expanded(
                        child:
                            effectiveHZoom <= 1.001
                                ? gridRowsColumn
                                : SingleChildScrollView(
                                  key: const Key(
                                    'piano_roll_horizontal_scroll',
                                  ),
                                  controller: _gridHorizontalScroll,
                                  scrollDirection: Axis.horizontal,
                                  child: SizedBox(
                                    width: effectiveGridW,
                                    child: gridRowsColumn,
                                  ),
                                ),
                      ),
                    ],
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }

  Widget _buildPitchRow({
    required MelodicSequenceLens seq,
    required PianoRollPitch pitch,
    required List<PianoRollStep> steps,
    required int activePlayheadStep,
    required double rowHeight,
    required int rootPitchClass,
    required Set<int> scalePitchMidis,
    required List<MelodicSequenceLens> ghostSequences,
    bool includeLeftKey = true,
    double stepWidthPx = 0.0,
  }) {
    final pc = pitch.midi % 12;
    final isBlackKey = _isBlackKeyPitchClass(pc);
    final isRootPitch = pc == rootPitchClass;
    final isInScale = scalePitchMidis.contains(pc);
    final intervalSemitones = (pc - rootPitchClass + 12) % 12;
    final degreeLabel = _intervalDegreeBadge(intervalSemitones);

    final studioTheme = _effectivePianoRollTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return Container(
      height: rowHeight,
      decoration: BoxDecoration(
        color:
            isRootPitch
                ? activeTeal.withValues(alpha: isLightMode ? 0.12 : 0.08)
                : isBlackKey
                ? studioTheme.background
                : studioTheme.surface,
        border: Border(
          bottom: BorderSide(
            color:
                (pc == 0 || pc == 5)
                    ? studioTheme.secondaryText.withValues(alpha: 0.28)
                    : studioTheme.divider,
            width: (pc == 0 || pc == 5) ? 0.8 : 0.5,
          ),
        ),
      ),
      child: Row(
        children: <Widget>[
          if (includeLeftKey)
            DawPianoKeyboardKey(
              controller: controller,
              seq: seq,
              pitch: pitch,
              isBlackKey: isBlackKey,
              isRootPitch: isRootPitch,
              isInScale: isInScale,
              degreeLabel: degreeLabel,
            ),
          ..._buildRowStepCells(
            seq: seq,
            pitch: pitch,
            steps: steps,
            activePlayheadStep: activePlayheadStep,
            ghostSequences: ghostSequences,
            rowHeight: rowHeight,
            stepWidthPx: stepWidthPx,
          ),
        ],
      ),
    );
  }

  static const List<String> _kIntervalDegreeLabels = <String>[
    'R',
    'b2',
    '2',
    'b3',
    '3',
    '4',
    'b5',
    '5',
    'b6',
    '6',
    'b7',
    '7',
  ];

  bool _isBlackKeyPitchClass(int pc) =>
      pc == 1 || pc == 3 || pc == 6 || pc == 8 || pc == 10;

  String _intervalDegreeBadge(int semitones) =>
      _kIntervalDegreeLabels[semitones % 12];
}
