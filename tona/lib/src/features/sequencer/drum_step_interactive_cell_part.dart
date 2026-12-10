part of 'drum_and_euclidean_matrix_panel.dart';

/// Stateful interactive step pad for [_DrumPatternRow].
///
/// Renders instant optimistic state changes on click and smooth 60-FPS local
/// velocity/chance previews while vertically dragging, committing once to Rust
/// on drag release rather than firing an AST compile on every pointer pixel.
class _DrumStepInteractiveCell extends StatefulWidget {
  const _DrumStepInteractiveCell({
    required this.pattern,
    required this.cell,
    required this.totalPatternSteps,
    required this.playheadStep,
    required this.approxCellWidth,
    required this.isLightMode,
    required this.activeCyan,
    required this.studioTheme,
    required this.controller,
    required this.onTapStep,
    required this.onClearStep,
  });

  final DrumPatternLens pattern;
  final ExtendedDrumStep cell;
  final int totalPatternSteps;
  final int playheadStep;
  final double approxCellWidth;
  final bool isLightMode;
  final Color activeCyan;
  final StudioThemeData studioTheme;
  final TonaStudioController controller;
  final VoidCallback onTapStep;
  final VoidCallback onClearStep;

  @override
  State<_DrumStepInteractiveCell> createState() =>
      _DrumStepInteractiveCellState();
}

class _DrumStepInteractiveCellState extends State<_DrumStepInteractiveCell> {
  DrumStepState? _optimisticState;
  double? _optimisticVelocity;
  double? _optimisticProbability;
  bool _isDragging = false;
  bool _dragIsAltChance = false;
  double _dragStartValue = 0.85;
  double _dragCurrentValue = 0.85;
  double _dragAccumDy = 0.0;
  Timer? _clearTimer;

  @override
  void didUpdateWidget(covariant _DrumStepInteractiveCell oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_isDragging &&
        (oldWidget.cell.state != widget.cell.state ||
            (oldWidget.cell.velocity - widget.cell.velocity).abs() > 0.005 ||
            (oldWidget.cell.probability - widget.cell.probability).abs() >
                0.005 ||
            oldWidget.cell.subdivision != widget.cell.subdivision ||
            oldWidget.cell.isFlam != widget.cell.isFlam)) {
      _clearTimer?.cancel();
      _optimisticState = null;
      _optimisticVelocity = null;
      _optimisticProbability = null;
    }
  }

  @override
  void dispose() {
    _clearTimer?.cancel();
    super.dispose();
  }

  void _armOptimisticSafetyTimer() {
    _clearTimer?.cancel();
    _clearTimer = Timer(const Duration(milliseconds: 600), () {
      if (!mounted || _isDragging) return;
      setState(() {
        _optimisticState = null;
        _optimisticVelocity = null;
        _optimisticProbability = null;
      });
    });
  }

  DrumStepState _predictNextTapState(DrumStepState current) {
    if (HardwareKeyboard.instance.isShiftPressed) {
      if (widget.cell.subdivision == 2 || current == DrumStepState.roll2) {
        return DrumStepState.roll4;
      }
      if (widget.cell.subdivision >= 4 || current == DrumStepState.roll4) {
        return DrumStepState.hit;
      }
      return DrumStepState.roll2;
    }
    return switch (current) {
      DrumStepState.off => DrumStepState.hit,
      DrumStepState.hit => DrumStepState.accent,
      DrumStepState.accent => DrumStepState.ghost,
      DrumStepState.ghost ||
      DrumStepState.roll2 ||
      DrumStepState.roll4 => DrumStepState.off,
    };
  }

  void _handleOptimisticTap() {
    if (!HardwareKeyboard.instance.isAltPressed) {
      final baseState = _optimisticState ?? widget.cell.state;
      final predicted = _predictNextTapState(baseState);
      setState(() {
        _optimisticState = predicted;
        _optimisticVelocity = predicted.defaultVelocity;
      });
      _armOptimisticSafetyTimer();
    }
    widget.onTapStep();
  }

  void _handleOptimisticClear() {
    setState(() {
      _optimisticState = DrumStepState.off;
      _optimisticVelocity = 0.0;
    });
    _armOptimisticSafetyTimer();
    widget.onClearStep();
  }

  void _handleVerticalDragStart(DragStartDetails _) {
    _clearTimer?.cancel();
    _dragIsAltChance = HardwareKeyboard.instance.isAltPressed;
    _dragAccumDy = 0.0;
    final cell = widget.cell;
    if (_dragIsAltChance) {
      _dragStartValue = (_optimisticProbability ?? cell.probability).clamp(
        0.0,
        1.0,
      );
      _dragCurrentValue = _dragStartValue;
      setState(() {
        _isDragging = true;
        _optimisticProbability = _dragStartValue;
      });
    } else {
      final baseState = _optimisticState ?? cell.state;
      final baseVel =
          _optimisticVelocity ??
          (cell.velocity > 0 ? cell.velocity : baseState.defaultVelocity);
      _dragStartValue = baseVel.clamp(0.01, 1.0);
      _dragCurrentValue = _dragStartValue;
      setState(() {
        _isDragging = true;
        _optimisticState =
            baseState == DrumStepState.off ? DrumStepState.hit : baseState;
        _optimisticVelocity = _dragStartValue;
      });
    }
  }

  void _handleVerticalDragUpdate(DragUpdateDetails details) {
    if (!_isDragging) return;
    _dragAccumDy += details.primaryDelta ?? details.delta.dy;
    final minVal = _dragIsAltChance ? 0.0 : 0.01;
    final nextVal = (_dragStartValue - _dragAccumDy / 80.0).clamp(minVal, 1.0);
    if ((nextVal - _dragCurrentValue).abs() < 0.005) return;
    _dragCurrentValue = nextVal;
    setState(() {
      if (_dragIsAltChance) {
        _optimisticProbability = nextVal;
      } else {
        _optimisticVelocity = nextVal;
      }
    });
  }

  void _commitVerticalDrag() {
    if (!_isDragging) return;
    final isAlt = _dragIsAltChance;
    final committedVal = _dragCurrentValue;
    final changed = (committedVal - _dragStartValue).abs() >= 0.005;
    final cell = widget.cell;
    final nextState =
        (_optimisticState ?? cell.state) == DrumStepState.off
            ? DrumStepState.hit
            : (_optimisticState ?? cell.state);
    setState(() => _isDragging = false);
    if (!changed && !(!isAlt && cell.state == DrumStepState.off)) {
      setState(() {
        _optimisticState = null;
        _optimisticVelocity = null;
        _optimisticProbability = null;
      });
      return;
    }
    _armOptimisticSafetyTimer();
    final useExt =
        widget.totalPatternSteps > 16 || cell.stepIndex >= 16 || cell.isFlam;
    if (isAlt) {
      if (useExt) {
        widget.controller.setExtendedDrumStep(
          patternIndex: widget.pattern.patternIndex,
          stepIndex: cell.stepIndex,
          probability: committedVal,
        );
      } else {
        widget.controller.setDrumStepModifiers(
          patternIndex: widget.pattern.patternIndex,
          stepIndex: cell.stepIndex,
          chance: committedVal,
        );
      }
    } else {
      if (useExt) {
        widget.controller.setExtendedDrumStep(
          patternIndex: widget.pattern.patternIndex,
          stepIndex: cell.stepIndex,
          state: nextState,
          velocity: committedVal,
        );
      } else {
        widget.controller.setDrumStep(
          patternIndex: widget.pattern.patternIndex,
          stepIndex: cell.stepIndex,
          state: nextState,
          velocity: committedVal,
        );
      }
    }
  }

  void _cancelVerticalDrag() {
    if (!_isDragging) return;
    setState(() {
      _isDragging = false;
      _optimisticState = null;
      _optimisticVelocity = null;
      _optimisticProbability = null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final cell = widget.cell;
    final effectiveState = _optimisticState ?? cell.state;
    final effectiveVelocity = _optimisticVelocity ?? cell.velocity;
    final effectiveProbability = _optimisticProbability ?? cell.probability;
    final studioTheme = widget.studioTheme;
    final isPlayhead = cell.stepIndex == widget.playheadStep;
    final bool hasModifierBadge =
        cell.isFlam ||
        (cell.subdivision > 1 &&
            effectiveState != DrumStepState.roll2 &&
            effectiveState != DrumStepState.roll4) ||
        effectiveProbability < 1.0 ||
        (_isDragging && !_dragIsAltChance);
    final bool alignLeftForBadge =
        widget.approxCellWidth >= 32.0 &&
        effectiveState != DrumStepState.off &&
        hasModifierBadge;

    Color resolveFill() {
      if (effectiveState == DrumStepState.off) {
        if (isPlayhead) {
          return widget.activeCyan.withValues(
            alpha: widget.isLightMode ? 0.18 : 0.22,
          );
        }
        final isAltBeatGroup = ((cell.stepIndex ~/ 4) % 2) == 1;
        return isAltBeatGroup
            ? Color.lerp(
              studioTheme.interactiveSurface,
              studioTheme.card,
              widget.isLightMode ? 0.45 : 0.65,
            )!
            : studioTheme.interactiveSurface;
      }
      final stripColor =
          widget.controller.arrangementTrackStrips
              .where((s) => s.trackId == widget.pattern.instrumentId)
              .firstOrNull
              ?.color;
      final baseColor = stripColor ?? effectiveState.color;
      if (effectiveState == DrumStepState.ghost) {
        return baseColor.withValues(alpha: 0.45);
      }
      if (effectiveState == DrumStepState.accent) {
        return baseColor;
      }
      return baseColor.withValues(alpha: 0.85);
    }

    final String modBadgeLabel =
        (_isDragging && !_dragIsAltChance)
            ? '${(effectiveVelocity * 100).round()}%'
            : cell.isFlam
            ? 'FL'
            : (cell.subdivision > 1 &&
                effectiveState != DrumStepState.roll2 &&
                effectiveState != DrumStepState.roll4)
            ? '*${cell.subdivision}'
            : '${(effectiveProbability * 100).round()}%';

    return MouseRegion(
      cursor:
          _isDragging
              ? SystemMouseCursors.resizeUpDown
              : SystemMouseCursors.click,
      child: GestureDetector(
        dragStartBehavior: DragStartBehavior.down,
        onVerticalDragStart: _handleVerticalDragStart,
        onVerticalDragUpdate: _handleVerticalDragUpdate,
        onVerticalDragEnd: (_) => _commitVerticalDrag(),
        onVerticalDragCancel: _cancelVerticalDrag,
        child: Material(
          color: Colors.transparent,
          child: InkWell(
            key: Key(
              'drum_step_cell_${widget.pattern.patternIndex}_${cell.stepIndex}',
            ),
            onTap: _handleOptimisticTap,
            onSecondaryTap: _handleOptimisticClear,
            onLongPress: _handleOptimisticClear,
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              decoration: BoxDecoration(
                color: resolveFill(),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color:
                      _isDragging
                          ? Colors.white
                          : effectiveState != DrumStepState.off
                          ? studioTheme.primaryText
                          : isPlayhead
                          ? widget.activeCyan
                          : studioTheme.divider,
                  width: _isDragging ? 1.2 : 0.8,
                ),
              ),
              child: Stack(
                children: <Widget>[
                  if (effectiveState != DrumStepState.off &&
                      effectiveVelocity > 0)
                    Align(
                      alignment: Alignment.bottomCenter,
                      child: FractionallySizedBox(
                        heightFactor: effectiveVelocity.clamp(0.1, 1.0),
                        widthFactor: 1.0,
                        child: Container(
                          decoration: BoxDecoration(
                            color: Colors.white.withValues(
                              alpha: _isDragging ? 0.34 : 0.2,
                            ),
                            borderRadius: const BorderRadius.only(
                              bottomLeft: Radius.circular(4.0),
                              bottomRight: Radius.circular(4.0),
                            ),
                          ),
                        ),
                      ),
                    ),
                  Align(
                    alignment:
                        alignLeftForBadge
                            ? Alignment.centerLeft
                            : Alignment.center,
                    child: Padding(
                      padding: EdgeInsets.only(
                        left: alignLeftForBadge ? 5.0 : 0.0,
                      ),
                      child: Container(
                        key: Key(
                          'drum_step_symbol_badge_${widget.pattern.patternIndex}_${cell.stepIndex}',
                        ),
                        height: 14.0,
                        padding: EdgeInsets.symmetric(
                          horizontal: widget.approxCellWidth < 28.0 ? 2.5 : 4.0,
                        ),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            (effectiveState == DrumStepState.roll2 ||
                                    effectiveState == DrumStepState.roll4)
                                ? effectiveState.tokenSymbol
                                : '',
                            maxLines: 1,
                            softWrap: false,
                            overflow: TextOverflow.clip,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              color:
                                  effectiveState == DrumStepState.off
                                      ? studioTheme.secondaryText
                                      : Colors.white,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (widget.approxCellWidth >= 32.0 &&
                      effectiveState != DrumStepState.off &&
                      hasModifierBadge)
                    Positioned(
                      top: 1.5,
                      right: 1.5,
                      child: Container(
                        key: Key(
                          cell.isFlam
                              ? 'drum_step_flam_badge_${widget.pattern.patternIndex}_${cell.stepIndex}'
                              : 'drum_step_mod_badge_${widget.pattern.patternIndex}_${cell.stepIndex}',
                        ),
                        height: 12.0,
                        padding: const EdgeInsets.symmetric(horizontal: 2.5),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            modBadgeLabel,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              color:
                                  (cell.isFlam ||
                                          effectiveProbability < 1.0 ||
                                          _isDragging)
                                      ? AppConstants.accentAmber
                                      : Colors.white,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _DrumSectionLoopButton extends StatelessWidget {
  const _DrumSectionLoopButton({
    required this.controller,
    required this.sectionName,
    required this.studioTheme,
    required this.isLightMode,
    required this.compact,
  });

  final TonaStudioController controller;
  final String sectionName;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final secClean = sectionName.replaceAll('#', '').trim();
    final isLooped = controller.isSectionLooped(secClean);
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final fg = isLooped ? activeAmber : studioTheme.secondaryText;
    return Tooltip(
      message:
          isLooped
              ? 'Looping #$secClean (click to turn off)'
              : 'Loop #$secClean while editing',
      child: InkWell(
        key: const Key('drum_matrix_loop_section_btn'),
        onTap: () => controller.toggleLoopSection(secClean),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          height: 24.0,
          padding: EdgeInsets.symmetric(horizontal: compact ? 5.0 : 6.5),
          decoration: BoxDecoration(
            color:
                isLooped
                    ? activeAmber.withValues(alpha: isLightMode ? 0.16 : 0.20)
                    : studioTheme.interactiveSurface,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              TonaSvgIcon(TonaIcon.repeatLoop, size: 11.5, color: fg),
              if (!compact) ...<Widget>[
                const SizedBox(width: 3.5),
                Text(
                  'Loop',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: isLooped ? FontWeight.w700 : FontWeight.w500,
                    color: fg,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
