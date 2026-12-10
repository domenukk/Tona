part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorLivePadHitboxesExt on _TonaCodeEditorPanelState {
  Widget _buildTokenHitbox({
    required CodePadInteractiveToken tok,
    required CodePadGeometrySnapshot geometry,
    required bool isPerform,
  }) {
    final cursor = switch (tok) {
      CodePadNumericToken() => SystemMouseCursors.resizeLeftRight,
      CodePadTagToken() =>
        isPerform ? SystemMouseCursors.click : SystemMouseCursors.text,
      CodePadNoteToken() =>
        isPerform ? SystemMouseCursors.click : SystemMouseCursors.text,
      CodePadDrumStepToken() =>
        isPerform ? SystemMouseCursors.click : SystemMouseCursors.text,
      CodePadSectionHeaderToken() =>
        isPerform ? SystemMouseCursors.click : SystemMouseCursors.text,
    };

    Widget body;
    switch (tok) {
      case CodePadNumericToken(
        :final lens,
        :final accentColor,
        :final tokenKey,
      ):
        void startScrub(DragStartDetails d) {
          _dismissInlineTagPopover();
          _dismissHoverTooltip();
          final baseVal = effectiveInCodeLensValue(
            lens,
            lens.numericValue ?? lens.defaultVal,
          );
          final down = _activeScrubPointerDownGlobal;
          final initDelta =
              down != null
                  ? (d.globalPosition.dx - down.dx) -
                      (d.globalPosition.dy - down.dy)
                  : 0.0;
          final cur =
              initDelta.abs() > 0.5
                  ? scrubLensValueForDelta(
                    lens: lens,
                    currentValue: baseVal,
                    deltaPx: initDelta,
                    finePrecision: _isShiftPressed(),
                  )
                  : baseVal;
          _activeScrubValue = cur;
          if (initDelta.abs() > 0.5) {
            widget.controller.scrubInCodeValueLive(lens, cur);
          }
          _activeScrubOverrideNotifier.value = CodePadLiveScrubOverride(
            tokenKey: tokenKey,
            normalizedValue: normalizeInCodeValue(lens, cur),
          );
          _activeScrubHudNotifier.value = _CodePadActiveHudState(
            title:
                lens.ownerId == 'global'
                    ? lens.paramName
                    : '${lens.ownerId}.${lens.paramName}',
            valueText: TonaCodeEditorPanel.formatInCodeDragReadout(lens, cur),
            normalized: normalizeInCodeValue(lens, cur),
            anchorContentRect: tok.contentRect,
            accentColor: accentColor,
          );
        }

        void updateScrub(DragUpdateDetails d) {
          final cur =
              _activeScrubValue ??
              effectiveInCodeLensValue(
                lens,
                lens.numericValue ?? lens.defaultVal,
              );
          final delta = d.delta.dx - d.delta.dy;
          final next = scrubLensValueForDelta(
            lens: lens,
            currentValue: cur,
            deltaPx: delta,
            finePrecision: _isShiftPressed(),
          );
          _activeScrubValue = next;
          widget.controller.scrubInCodeValueLive(lens, next);
          _activeScrubOverrideNotifier.value = CodePadLiveScrubOverride(
            tokenKey: tokenKey,
            normalizedValue: normalizeInCodeValue(lens, next),
          );
          _activeScrubHudNotifier.value = _CodePadActiveHudState(
            title:
                lens.ownerId == 'global'
                    ? lens.paramName
                    : '${lens.ownerId}.${lens.paramName}',
            valueText: TonaCodeEditorPanel.formatInCodeDragReadout(lens, next),
            normalized: normalizeInCodeValue(lens, next),
            anchorContentRect: tok.contentRect,
            accentColor: accentColor,
          );
        }

        void endScrub() {
          final committed = _activeScrubValue;
          _activeScrubValue = null;
          _activeScrubPointerDownGlobal = null;
          _activeScrubOverrideNotifier.value = null;
          _activeScrubHudNotifier.value = null;
          if (committed != null) {
            widget.controller.scrubInCodeValue(lens, committed);
          }
        }

        void resetNumeric() {
          _activeScrubValue = null;
          _activeScrubPointerDownGlobal = null;
          final resetVal = effectiveInCodeLensValue(lens, lens.defaultVal);
          _emitAuditionPulse(tok.contentRect, accentColor);
          widget.controller.scrubInCodeValueLive(lens, resetVal);
          widget.controller.scrubInCodeValue(lens, resetVal);
        }

        body = Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown: (PointerDownEvent ev) {
            _activeScrubPointerDownGlobal = ev.position;
            if (!isPerform && _isAltPressed()) {
              resetNumeric();
            }
          },
          child: GestureDetector(
            key: Key(tokenKey),
            behavior:
                isPerform
                    ? HitTestBehavior.opaque
                    : HitTestBehavior.translucent,
            onDoubleTap: isPerform ? resetNumeric : null,
            onPanStart: startScrub,
            onPanUpdate: updateScrub,
            onPanEnd: (_) => endScrub(),
            onPanCancel: endScrub,
            child: const SizedBox.expand(),
          ),
        );

      case CodePadTagToken(:final lens, :final accentColor, :final tokenKey):
        void openPicker() {
          if (lens.allowedTags.isEmpty) return;
          _dismissHoverTooltip();
          _rebuildEditor(() {
            _activeTagPopover = _CodePadTagPopoverState(
              lens: lens,
              anchorContentRect: tok.contentRect,
              accentColor: accentColor,
            );
          });
        }

        void resetTag() {
          if (lens.allowedTags.isEmpty) return;
          final clean = lens.allowedTags.first.replaceFirst('#', '');
          _dismissInlineTagPopover();
          widget.controller.selectInCodeTag(lens, clean);
        }

        body =
            isPerform
                ? TonaZeroLatencyTap.gesture(
                  key: Key(tokenKey),
                  behavior: HitTestBehavior.opaque,
                  onTap: openPicker,
                  onDoubleTap: resetTag,
                  child: const SizedBox.expand(),
                )
                : Listener(
                  key: Key(tokenKey),
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: (_) {
                    if (_isAltPressed()) openPicker();
                  },
                  child: const SizedBox.expand(),
                );

      case CodePadNoteToken(:final tokenKey, :final accentColor):
        if (!isPerform) {
          body = Listener(
            key: Key(tokenKey),
            behavior: HitTestBehavior.translucent,
            onPointerDown: (_) {
              if (_isAltPressed()) _auditionNoteToken(tok);
            },
            child: const SizedBox.expand(),
          );
        } else {
          final canDragSeqStep =
              !tok.isRest &&
              tok.sequence != null &&
              tok.stepIndex != null &&
              tok.step != null &&
              tok.pitches.isNotEmpty;
          void applyNoteDragDelta(Offset delta) {
            _noteDragTotalDelta += delta;
            if (_noteDragAxis == _NoteDragAxis.undecided &&
                _noteDragTotalDelta.distance >= 6.0) {
              _noteDragAxis =
                  _noteDragTotalDelta.dy.abs() >= _noteDragTotalDelta.dx.abs()
                      ? _NoteDragAxis.pitch
                      : _NoteDragAxis.velocity;
            }
            if (_noteDragAxis == _NoteDragAxis.pitch) {
              final semi = (-_noteDragTotalDelta.dy /
                      CodePadConstants.noteTransposePxPerSemitone)
                  .round()
                  .clamp(-36, 36);
              if (semi != _noteDragSemitones) {
                _noteDragSemitones = semi;
                for (final p in tok.pitches) {
                  final nextName = transposeMidiToNoteName(p.midi, semi);
                  widget.controller.auditionNote(
                    pitch: (p.midi + semi).clamp(0, 127),
                    noteName: nextName,
                    instrumentId: tok.trackId,
                    velocity: p.effectiveVelocity(tok.velocity),
                    durationMs: 180,
                  );
                }
              }
              final preview = transposeMidiToNoteName(
                tok.pitches.first.midi,
                _noteDragSemitones,
              );
              final sign = _noteDragSemitones >= 0 ? '+' : '';
              _activeScrubHudNotifier.value = _CodePadActiveHudState(
                title: tok.trackId,
                valueText: '$preview ($sign$_noteDragSemitones st)',
                normalized: null,
                anchorContentRect: tok.contentRect,
                accentColor: accentColor,
              );
            } else if (_noteDragAxis == _NoteDragAxis.velocity) {
              final nextVel = (tok.velocity +
                      _noteDragTotalDelta.dx /
                          CodePadConstants.noteVelocityDragSpanPx)
                  .clamp(
                    CodePadConstants.minNormalizedVelocity,
                    CodePadConstants.maxNormalizedVelocity,
                  );
              _noteDragVelocity = nextVel;
              _activeScrubHudNotifier.value = _CodePadActiveHudState(
                title: '${tok.trackId} vel',
                valueText: '${(nextVel * 100).round()}%',
                normalized: nextVel,
                anchorContentRect: tok.contentRect,
                accentColor: accentColor,
              );
            }
          }

          body = Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown: (PointerDownEvent ev) {
              _activeScrubPointerDownGlobal = ev.position;
            },
            child: GestureDetector(
              key: Key(tokenKey),
              behavior: HitTestBehavior.opaque,
              onTap: () => _auditionNoteToken(tok),
              onPanStart:
                  canDragSeqStep
                      ? (DragStartDetails d) {
                        _noteDragTotalDelta = Offset.zero;
                        _noteDragAxis = _NoteDragAxis.undecided;
                        _noteDragSemitones = 0;
                        _noteDragVelocity = tok.velocity.clamp(
                          CodePadConstants.minNormalizedVelocity,
                          CodePadConstants.maxNormalizedVelocity,
                        );
                        final down = _activeScrubPointerDownGlobal;
                        if (down != null) {
                          final initial = d.globalPosition - down;
                          if (initial.distance > 0.5) {
                            applyNoteDragDelta(initial);
                          }
                        }
                      }
                      : null,
              onPanUpdate:
                  canDragSeqStep
                      ? (DragUpdateDetails d) => applyNoteDragDelta(d.delta)
                      : null,
              onPanEnd:
                  canDragSeqStep
                      ? (_) {
                        final axis = _noteDragAxis;
                        final semi = _noteDragSemitones;
                        final vel = _noteDragVelocity;
                        _noteDragAxis = _NoteDragAxis.undecided;
                        _noteDragSemitones = 0;
                        _noteDragVelocity = null;
                        _activeScrubPointerDownGlobal = null;
                        _activeScrubHudNotifier.value = null;
                        if (axis == _NoteDragAxis.pitch && semi != 0) {
                          final names = tok.pitches
                              .map(
                                (PianoRollPitch p) =>
                                    transposeMidiToNoteName(p.midi, semi),
                              )
                              .toList(growable: false);
                          widget.controller.updatePianoRollStep(
                            seqIndex: tok.sequence!.sequenceIndex,
                            stepIndex: tok.stepIndex!,
                            noteNames: names,
                            velocity: tok.step!.velocity,
                            durationSteps: tok.step!.durationSteps,
                            probability: tok.step!.probability,
                            audition: false,
                          );
                        } else if (axis == _NoteDragAxis.velocity &&
                            vel != null &&
                            (vel - tok.velocity).abs() > 0.01) {
                          widget.controller.updatePianoRollStepProperty(
                            seqIndex: tok.sequence!.sequenceIndex,
                            stepIndex: tok.stepIndex!,
                            property: 'velocity',
                            value: vel,
                            step: tok.step,
                          );
                        }
                      }
                      : null,
              onPanCancel:
                  canDragSeqStep
                      ? () {
                        _noteDragAxis = _NoteDragAxis.undecided;
                        _noteDragSemitones = 0;
                        _noteDragVelocity = null;
                        _activeScrubPointerDownGlobal = null;
                        _activeScrubHudNotifier.value = null;
                      }
                      : null,
              child: const SizedBox.expand(),
            ),
          );
        }

      case CodePadDrumStepToken(:final tokenKey, :final pattern):
        final hitLeft =
            tok.contentRect.center.dx -
            math.max(
                  CodePadConstants.minHitboxWidthPx,
                  tok.contentRect.width + 4.0,
                ) *
                0.5;
        body =
            isPerform
                ? MediaQuery(
                  data: MediaQuery.of(context).copyWith(
                    gestureSettings: const DeviceGestureSettings(
                      touchSlop: CodePadConstants.performDrumSweepTouchSlopPx,
                    ),
                  ),
                  child: Listener(
                    behavior: HitTestBehavior.translucent,
                    onPointerDown: (PointerDownEvent ev) {
                      _drumPaintLastContentX = hitLeft + ev.localPosition.dx;
                    },
                    child: GestureDetector(
                      key: Key(tokenKey),
                      behavior: HitTestBehavior.opaque,
                      onTap: () => _toggleDrumStepToken(tok),
                      onHorizontalDragStart: (DragStartDetails d) {
                        _drumPaintTargetState = null;
                        _drumPaintLastStep = null;
                        final curX = hitLeft + d.localPosition.dx;
                        final startX = _drumPaintLastContentX ?? curX;
                        _paintDrumStepsBetweenContentX(
                          geometry,
                          pattern.patternIndex,
                          startX,
                          curX,
                        );
                        _drumPaintLastContentX = curX;
                      },
                      onHorizontalDragUpdate: (DragUpdateDetails d) {
                        final curX = hitLeft + d.localPosition.dx;
                        final prevX = _drumPaintLastContentX ?? curX;
                        _paintDrumStepsBetweenContentX(
                          geometry,
                          pattern.patternIndex,
                          prevX,
                          curX,
                        );
                        _drumPaintLastContentX = curX;
                      },
                      onHorizontalDragEnd: (_) {
                        _drumPaintTargetState = null;
                        _drumPaintLastStep = null;
                        _drumPaintLastContentX = null;
                      },
                      onHorizontalDragCancel: () {
                        _drumPaintTargetState = null;
                        _drumPaintLastStep = null;
                        _drumPaintLastContentX = null;
                      },
                      child: const SizedBox.expand(),
                    ),
                  ),
                )
                : Listener(
                  key: Key(tokenKey),
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: (_) {
                    if (_isAltPressed()) _toggleDrumStepToken(tok);
                  },
                  child: const SizedBox.expand(),
                );

      case CodePadSectionHeaderToken(
        :final tokenKey,
        :final startBeat,
        :final accentColor,
      ):
        body =
            isPerform
                ? GestureDetector(
                  key: Key(tokenKey),
                  behavior: HitTestBehavior.opaque,
                  onTap: () {
                    _emitAuditionPulse(tok.contentRect, accentColor);
                    widget.controller.seekToBeat(startBeat);
                  },
                  child: const SizedBox.expand(),
                )
                : Listener(
                  key: Key(tokenKey),
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: (_) {
                    if (_isAltPressed()) {
                      _emitAuditionPulse(tok.contentRect, accentColor);
                      widget.controller.seekToBeat(startBeat);
                    }
                  },
                  child: const SizedBox.expand(),
                );
    }

    return MouseRegion(
      opaque: false,
      cursor: cursor,
      onEnter: (_) {
        if (_hoveredPadTokenKeyNotifier.value != tok.tokenKey) {
          _hoveredPadTokenKeyNotifier.value = tok.tokenKey;
        }
      },
      onExit: (_) {
        if (_hoveredPadTokenKeyNotifier.value == tok.tokenKey) {
          _hoveredPadTokenKeyNotifier.value = null;
        }
      },
      child: body,
    );
  }

  Widget _buildFloatingScrubHud({
    required _CodePadActiveHudState hud,
    required double viewportWidth,
    required StudioThemeData studioTheme,
  }) {
    final scrollY = safeCodePadScrollOffset(_editorVerticalScroll);
    final scrollX =
        _wordWrapEnabled
            ? 0.0
            : safeCodePadScrollOffset(_editorHorizontalScroll);
    final anchor = hud.anchorContentRect.shift(Offset(-scrollX, -scrollY));
    const double hudWidth = 148.0;
    const double hudHeight = 28.0;
    final double left =
        (anchor.center.dx - hudWidth * 0.5)
            .clamp(4.0, math.max<double>(4.0, viewportWidth - hudWidth - 4.0))
            .toDouble();
    final top =
        anchor.top >= hudHeight + 6.0
            ? anchor.top - hudHeight - 5.0
            : anchor.bottom + 5.0;

    return Positioned(
      left: left,
      top: top,
      child: IgnorePointer(
        child: Material(
          color: Colors.transparent,
          elevation: 6.0,
          shadowColor: Colors.black.withValues(alpha: 0.32),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: CodePadConstants.activeScrubHudKey,
            width: hudWidth,
            padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.5),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        hud.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          color: studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(width: 6.0),
                    Text(
                      hud.valueText,
                      maxLines: 1,
                      softWrap: false,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color: hud.accentColor,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ],
                ),
                if (hud.normalized != null) ...<Widget>[
                  const SizedBox(height: 3.5),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(2.0),
                    child: SizedBox(
                      height: 3.0,
                      child: Stack(
                        children: <Widget>[
                          Positioned.fill(
                            child: ColoredBox(
                              color: studioTheme.interactiveSurface,
                            ),
                          ),
                          FractionallySizedBox(
                            widthFactor: hud.normalized!.clamp(0.0, 1.0),
                            heightFactor: 1.0,
                            child: ColoredBox(color: hud.accentColor),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildFloatingInlineTagPopover({
    required _CodePadTagPopoverState popover,
    required double viewportWidth,
    required double viewportHeight,
    required StudioThemeData studioTheme,
  }) {
    final scrollY = safeCodePadScrollOffset(_editorVerticalScroll);
    final scrollX =
        _wordWrapEnabled
            ? 0.0
            : safeCodePadScrollOffset(_editorHorizontalScroll);
    final anchor = popover.anchorContentRect.shift(Offset(-scrollX, -scrollY));
    final maxPopW = math.min(248.0, math.max(120.0, viewportWidth - 8.0));
    final double left =
        anchor.left
            .clamp(4.0, math.max<double>(4.0, viewportWidth - maxPopW - 4.0))
            .toDouble();
    final preferBelow = anchor.bottom + 96.0 <= viewportHeight;
    final top =
        preferBelow ? anchor.bottom + 4.0 : math.max(4.0, anchor.top - 92.0);
    final activeClean = popover.lens.tagValue;
    final isNote = popover.lens.kind == InCodeTokenKind.noteChord;

    return Positioned(
      left: left,
      top: top,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxPopW, maxHeight: 112.0),
        child: Material(
          color: studioTheme.card,
          elevation: 8.0,
          shadowColor: Colors.black.withValues(alpha: 0.38),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: CodePadConstants.inlineTagPopoverKey,
            padding: const EdgeInsets.all(6.0),
            child: SingleChildScrollView(
              child: Wrap(
                spacing: 4.0,
                runSpacing: 4.0,
                children: <Widget>[
                  for (final raw in popover.lens.allowedTags)
                    Builder(
                      builder: (BuildContext context) {
                        final clean = raw.replaceFirst('#', '');
                        final selected = clean == activeClean;
                        final label = isNote ? clean : '#$clean';
                        return InkWell(
                          key: Key(
                            'code_pad_tag_option_${popover.lens.paramName}_$clean',
                          ),
                          borderRadius: BorderRadius.circular(5.0),
                          onTap: () {
                            _dismissInlineTagPopover();
                            widget.controller.selectInCodeTag(
                              popover.lens,
                              clean,
                            );
                          },
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6.5,
                              vertical: 3.5,
                            ),
                            decoration: BoxDecoration(
                              color:
                                  selected
                                      ? popover.accentColor.withValues(
                                        alpha: 0.20,
                                      )
                                      : studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: Text(
                              label,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    selected
                                        ? FontWeight.w700
                                        : FontWeight.w500,
                                color:
                                    selected
                                        ? popover.accentColor
                                        : studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        );
                      },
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
