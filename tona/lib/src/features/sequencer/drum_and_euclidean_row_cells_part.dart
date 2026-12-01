part of 'drum_and_euclidean_matrix_panel.dart';

extension _DrumPatternRowCellsExt on _DrumPatternRowState {
  void _handleStepTap(ExtendedDrumStep cell, int totalPatternSteps) {
    final pattern = widget.pattern;
    final controller = widget.controller;
    final isAlt = HardwareKeyboard.instance.isAltPressed;
    if (isAlt) {
      controller.setDrumStepFlam(
        patternIndex: pattern.patternIndex,
        stepIndex: cell.stepIndex,
        isFlam: !cell.isFlam,
        instrumentId: pattern.instrumentId,
        sectionName: pattern.sectionName,
      );
      return;
    }

    final isShift = HardwareKeyboard.instance.isShiftPressed;
    if (isShift) {
      DrumStepState ratchetState;
      if (cell.subdivision == 2 || cell.state == DrumStepState.roll2) {
        ratchetState = DrumStepState.roll4;
      } else if (cell.subdivision >= 4 || cell.state == DrumStepState.roll4) {
        ratchetState = DrumStepState.hit;
      } else {
        ratchetState = DrumStepState.roll2;
      }
      controller.setExtendedDrumStep(
        patternIndex: pattern.patternIndex,
        stepIndex: cell.stepIndex,
        state: ratchetState,
        velocity: ratchetState.defaultVelocity,
        probability: cell.probability,
        subdivision:
            ratchetState == DrumStepState.roll4
                ? 4
                : (ratchetState == DrumStepState.roll2 ? 2 : 1),
        isFlam: cell.isFlam,
        instrumentId: pattern.instrumentId,
        sectionName: pattern.sectionName,
      );
      return;
    }

    DrumStepState nextState;
    switch (cell.state) {
      case DrumStepState.off:
        nextState = DrumStepState.hit;
      case DrumStepState.hit:
        nextState = DrumStepState.accent;
      case DrumStepState.accent:
        nextState = DrumStepState.ghost;
      case DrumStepState.ghost:
      case DrumStepState.roll2:
      case DrumStepState.roll4:
        nextState = DrumStepState.off;
    }

    controller.setExtendedDrumStep(
      patternIndex: pattern.patternIndex,
      stepIndex: cell.stepIndex,
      state: nextState,
      velocity: nextState.defaultVelocity,
      probability: nextState == DrumStepState.off ? 1.0 : cell.probability,
      subdivision: nextState == DrumStepState.off ? 1 : cell.subdivision,
      isFlam: nextState == DrumStepState.off ? false : cell.isFlam,
      instrumentId: pattern.instrumentId,
      sectionName: pattern.sectionName,
    );
  }

  void _clearStep(ExtendedDrumStep cell) {
    widget.controller.setExtendedDrumStep(
      patternIndex: widget.pattern.patternIndex,
      stepIndex: cell.stepIndex,
      state: DrumStepState.off,
      velocity: 0.0,
      probability: 1.0,
      subdivision: 1,
      isFlam: false,
      instrumentId: widget.pattern.instrumentId,
      sectionName: widget.pattern.sectionName,
    );
  }

  void _onStepVerticalDragStart(ExtendedDrumStep cell) {
    final isAlt = HardwareKeyboard.instance.isAltPressed;
    final initialVel =
        cell.velocity > 0 ? cell.velocity : cell.state.defaultVelocity;
    final initialState =
        (!isAlt && cell.state == DrumStepState.off)
            ? DrumStepState.hit
            : cell.state;
    _updateRowState(() {
      _dragStepIndex = cell.stepIndex;
      _dragIsProbability = isAlt;
      _dragPreviewProbability = cell.probability;
      _dragPreviewVelocity = initialVel;
      _dragPreviewState = initialState;
    });
  }

  void _onStepVerticalDragUpdate(
    ExtendedDrumStep cell,
    DragUpdateDetails details,
  ) {
    final delta = -(details.primaryDelta ?? 0.0) / 80.0;
    if (_dragStepIndex != cell.stepIndex) {
      _onStepVerticalDragStart(cell);
    }
    _updateRowState(() {
      if (_dragIsProbability) {
        _dragPreviewProbability =
            ((_dragPreviewProbability ?? cell.probability) + delta).clamp(
              0.0,
              1.0,
            );
      } else {
        final baseVel =
            _dragPreviewVelocity ??
            (cell.velocity > 0 ? cell.velocity : cell.state.defaultVelocity);
        _dragPreviewVelocity = (baseVel + delta).clamp(0.01, 1.0);
        _dragPreviewState =
            cell.state == DrumStepState.off ? DrumStepState.hit : cell.state;
      }
    });
  }

  void _onStepVerticalDragEnd(ExtendedDrumStep cell) {
    if (_dragStepIndex != cell.stepIndex) return;
    final isProb = _dragIsProbability;
    final finalProb = _dragPreviewProbability ?? cell.probability;
    final finalVel =
        _dragPreviewVelocity ??
        (cell.velocity > 0 ? cell.velocity : cell.state.defaultVelocity);
    final finalState =
        _dragPreviewState ??
        (cell.state == DrumStepState.off ? DrumStepState.hit : cell.state);
    _updateRowState(() {
      _dragStepIndex = null;
      _dragPreviewVelocity = null;
      _dragPreviewProbability = null;
      _dragPreviewState = null;
    });
    if (isProb) {
      widget.controller.setExtendedDrumStep(
        patternIndex: widget.pattern.patternIndex,
        stepIndex: cell.stepIndex,
        state: cell.state == DrumStepState.off ? DrumStepState.hit : cell.state,
        velocity:
            cell.velocity > 0 ? cell.velocity : cell.state.defaultVelocity,
        probability: finalProb,
        subdivision: cell.subdivision,
        isFlam: cell.isFlam,
        instrumentId: widget.pattern.instrumentId,
        sectionName: widget.pattern.sectionName,
      );
    } else {
      widget.controller.setExtendedDrumStep(
        patternIndex: widget.pattern.patternIndex,
        stepIndex: cell.stepIndex,
        state: finalState,
        velocity: finalVel,
        probability: cell.probability,
        subdivision: cell.subdivision,
        isFlam: cell.isFlam,
        instrumentId: widget.pattern.instrumentId,
        sectionName: widget.pattern.sectionName,
      );
    }
  }

  void _onStepVerticalDragCancel() {
    if (_dragStepIndex == null) return;
    _updateRowState(() {
      _dragStepIndex = null;
      _dragPreviewVelocity = null;
      _dragPreviewProbability = null;
      _dragPreviewState = null;
    });
  }

  Widget _buildEuclidSlidersBar({
    required BuildContext context,
    required bool isWide,
    required int hits,
    required int totalSteps,
    required int rotation,
    required double maxRot,
    required int rotDivisions,
    required bool canRotate,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
    required Color activeTeal,
  }) {
    final pattern = widget.pattern;
    return SizedBox(
      height: isWide ? 24.0 : 20.0,
      child: Container(
        key: Key('drum_euclid_sliders_bar_$_rowKeySlug'),
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => _updateEuclidean(
                    hits: 4.clamp(0, totalSteps),
                    steps: totalSteps,
                    rotate: rotation,
                  ),
              child: Container(
                key: Key('drum_euclid_hits_badge_${pattern.instrumentId}'),
                height: 16.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Hits: $hits',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.0,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 4.5,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                  tickMarkShape: SliderTickMarkShape.noTickMark,
                ),
                child: _EuclideanDeferredCommitSlider(
                  sliderKey: Key('drum_euclid_hits_slider_$_rowKeySlug'),
                  min: 0.0,
                  max: totalSteps.toDouble().clamp(1.0, 32.0),
                  divisions: totalSteps.clamp(1, 32),
                  value: hits.toDouble().clamp(0.0, totalSteps.toDouble()),
                  activeColor: activeCyan,
                  inactiveColor: studioTheme.divider,
                  onScrub:
                      (double val) => _scrubEuclideanLive(
                        hits: val.round(),
                        steps: totalSteps,
                        rotate: rotation,
                      ),
                  onScrubEnd: _clearEuclideanLivePreview,
                  onCommit:
                      (double val) => _updateEuclidean(
                        hits: val.round(),
                        steps: totalSteps,
                        rotate: rotation,
                      ),
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => _updateEuclidean(
                    hits: hits.clamp(0, 16),
                    steps: 16,
                    rotate: rotation.clamp(0, 15),
                  ),
              child: Container(
                key: Key('drum_euclid_steps_badge_${pattern.instrumentId}'),
                height: 16.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Steps: $totalSteps',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.0,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 4.5,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                  tickMarkShape: SliderTickMarkShape.noTickMark,
                ),
                child: _EuclideanDeferredCommitSlider(
                  sliderKey: Key('drum_euclid_steps_slider_$_rowKeySlug'),
                  min: 1.0,
                  max: 32.0,
                  divisions: 31,
                  value: totalSteps.toDouble().clamp(1.0, 32.0),
                  activeColor: activeTeal,
                  inactiveColor: studioTheme.divider,
                  onScrub:
                      (double val) => _scrubEuclideanLive(
                        hits: hits.clamp(0, val.round()),
                        steps: val.round(),
                        rotate: rotation,
                      ),
                  onScrubEnd: _clearEuclideanLivePreview,
                  onCommit:
                      (double val) => _updateEuclidean(
                        hits: hits.clamp(0, val.round()),
                        steps: val.round(),
                        rotate: rotation,
                      ),
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => _updateEuclidean(
                    hits: hits,
                    steps: totalSteps,
                    rotate: 0,
                  ),
              child: Container(
                key: Key('drum_euclid_rot_badge_${pattern.instrumentId}'),
                height: 16.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Rot: $rotation',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.0,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 4.5,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                  tickMarkShape: SliderTickMarkShape.noTickMark,
                ),
                child: _EuclideanDeferredCommitSlider(
                  sliderKey: Key('drum_euclid_rotation_slider_$_rowKeySlug'),
                  min: 0.0,
                  max: maxRot,
                  divisions: rotDivisions,
                  value: rotation.toDouble().clamp(0.0, maxRot),
                  activeColor:
                      isLightMode
                          ? const Color(0xFFB45309)
                          : AppConstants.accentAmber,
                  inactiveColor: studioTheme.divider,
                  onScrub:
                      canRotate
                          ? (double val) => _scrubEuclideanLive(
                            hits: hits,
                            steps: totalSteps,
                            rotate: val.round(),
                          )
                          : null,
                  onScrubEnd: canRotate ? _clearEuclideanLivePreview : null,
                  onCommit:
                      canRotate
                          ? (double val) => _updateEuclidean(
                            hits: hits,
                            steps: totalSteps,
                            rotate: val.round(),
                          )
                          : null,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildDrumStepCellsRow({
    required List<ExtendedDrumStep> extSteps,
    required List<ExtendedDrumStep> visibleSteps,
    required int pageStart,
    required double approxCellWidth,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
  }) {
    final pattern = widget.pattern;
    final controller = widget.controller;
    return SizedBox(
      height: widget.stepRowHeight ?? (widget.compactVertical ? 18.0 : 24.0),
      child: RepaintBoundary(
        child: ValueListenableBuilder<int>(
          valueListenable: widget.sixteenthStepNotifier,
          builder: (BuildContext context, int globalSixteenth, _) {
            final playheadStep =
                (globalSixteenth >= 0 && extSteps.isNotEmpty)
                    ? globalSixteenth % extSteps.length
                    : -1;
            return Row(
              children: <Widget>[
                for (final rawCell in visibleSteps)
                  Expanded(
                    child: _buildSingleDrumStepCell(
                      rawCell: rawCell,
                      totalPatternSteps: extSteps.length,
                      pageStart: pageStart,
                      playheadStep: playheadStep,
                      approxCellWidth: approxCellWidth,
                      pattern: pattern,
                      controller: controller,
                      studioTheme: studioTheme,
                      isLightMode: isLightMode,
                      activeCyan: activeCyan,
                    ),
                  ),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _buildSingleDrumStepCell({
    required ExtendedDrumStep rawCell,
    required int totalPatternSteps,
    required int pageStart,
    required int playheadStep,
    required double approxCellWidth,
    required DrumPatternLens pattern,
    required TonaStudioController controller,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
  }) {
    final isPreviewing = _dragStepIndex == rawCell.stepIndex;
    final cell =
        isPreviewing
            ? ExtendedDrumStep(
              stepIndex: rawCell.stepIndex,
              state: _dragPreviewState ?? rawCell.state,
              velocity: _dragPreviewVelocity ?? rawCell.velocity,
              subdivision: rawCell.subdivision,
              probability: _dragPreviewProbability ?? rawCell.probability,
              isFlam: rawCell.isFlam,
            )
            : rawCell;
    final hasExtraModBadge =
        approxCellWidth >= 32.0 &&
        cell.state != DrumStepState.off &&
        (cell.isFlam ||
            (cell.subdivision > 1 &&
                cell.state != DrumStepState.roll2 &&
                cell.state != DrumStepState.roll4) ||
            cell.probability < 1.0);

    return Padding(
      padding: EdgeInsets.only(
        left:
            (cell.stepIndex % 4 == 0 && cell.stepIndex > pageStart) ? 4.0 : 1.0,
        right: 1.0,
      ),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: GestureDetector(
          onTap: () => _handleStepTap(rawCell, totalPatternSteps),
          onSecondaryTap: () => _clearStep(rawCell),
          onLongPress: () => _clearStep(rawCell),
          onVerticalDragStart: (_) => _onStepVerticalDragStart(rawCell),
          onVerticalDragUpdate:
              (DragUpdateDetails d) => _onStepVerticalDragUpdate(rawCell, d),
          onVerticalDragEnd: (_) => _onStepVerticalDragEnd(rawCell),
          onVerticalDragCancel: _onStepVerticalDragCancel,
          child: Material(
            color: Colors.transparent,
            child: InkWell(
              key: Key('drum_step_cell_${_rowKeySlug}_${cell.stepIndex}'),
              onTap: () => _handleStepTap(rawCell, totalPatternSteps),
              onSecondaryTap: () => _clearStep(rawCell),
              onLongPress: () => _clearStep(rawCell),
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                decoration: BoxDecoration(
                  color:
                      (() {
                        if (cell.state == DrumStepState.off) {
                          return cell.stepIndex == playheadStep
                              ? activeCyan.withValues(
                                alpha: isLightMode ? 0.18 : 0.22,
                              )
                              : studioTheme.interactiveSurface;
                        }
                        final stripColor =
                            controller.arrangementTrackStrips
                                .where((s) => s.trackId == pattern.instrumentId)
                                .firstOrNull
                                ?.color;
                        final baseColor = stripColor ?? cell.state.color;
                        if (cell.state == DrumStepState.ghost) {
                          return baseColor.withValues(alpha: 0.45);
                        }
                        if (cell.state == DrumStepState.accent) {
                          return baseColor;
                        }
                        return baseColor.withValues(alpha: 0.85);
                      })(),
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      cell.state != DrumStepState.off
                          ? Border.all(
                            color: studioTheme.primaryText,
                            width: 0.8,
                          )
                          : (cell.stepIndex == playheadStep
                              ? Border.all(color: activeCyan, width: 0.8)
                              : null),
                ),
                child: Stack(
                  children: <Widget>[
                    if (cell.state != DrumStepState.off && cell.velocity > 0)
                      Align(
                        alignment: Alignment.bottomCenter,
                        child: FractionallySizedBox(
                          heightFactor: cell.velocity.clamp(0.1, 1.0),
                          widthFactor: 1.0,
                          child: Container(
                            decoration: BoxDecoration(
                              color: Colors.white.withValues(alpha: 0.2),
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
                          hasExtraModBadge && !cell.isFlam
                              ? Alignment.centerLeft
                              : Alignment.center,
                      child: Padding(
                        padding: EdgeInsets.only(
                          left: hasExtraModBadge && !cell.isFlam ? 5.0 : 0.0,
                        ),
                        child: Container(
                          key: Key(
                            'drum_step_symbol_badge_${_rowKeySlug}_${cell.stepIndex}',
                          ),
                          height: 14.0,
                          padding: EdgeInsets.symmetric(
                            horizontal: approxCellWidth < 28.0 ? 2.5 : 4.0,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              cell.state == DrumStepState.off
                                  ? '_'
                                  : (approxCellWidth < 28.0 &&
                                      (cell.state == DrumStepState.roll2 ||
                                          cell.state == DrumStepState.roll4))
                                  ? 'x'
                                  : cell.state.tokenSymbol,
                              maxLines: 1,
                              softWrap: false,
                              overflow: TextOverflow.clip,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                color:
                                    cell.state == DrumStepState.off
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
                    if (hasExtraModBadge)
                      Positioned(
                        top: 1.5,
                        right: 1.5,
                        child: Container(
                          key: Key(
                            cell.isFlam
                                ? 'drum_step_flam_badge_${_rowKeySlug}_${cell.stepIndex}'
                                : 'drum_step_mod_badge_${_rowKeySlug}_${cell.stepIndex}',
                          ),
                          height: 12.0,
                          padding: const EdgeInsets.symmetric(horizontal: 2.5),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              cell.isFlam
                                  ? 'FL'
                                  : (cell.subdivision > 1 &&
                                      cell.state != DrumStepState.roll2 &&
                                      cell.state != DrumStepState.roll4)
                                  ? '*${cell.subdivision}'
                                  : '${(cell.probability * 100).round()}%',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                color:
                                    (cell.isFlam || cell.probability < 1.0)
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
      ),
    );
  }
}
