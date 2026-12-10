part of 'code_pad_inline_viz_widgets.dart';

final class _StripLabelColumn extends StatelessWidget {
  const _StripLabelColumn({
    required this.title,
    required this.subtitle,
    required this.accentColor,
    required this.studioTheme,
  });

  final String title;
  final String subtitle;
  final Color accentColor;
  final StudioThemeData studioTheme;

  @override
  Widget build(BuildContext context) => SizedBox(
    width: 108.0,
    child: Column(
      mainAxisAlignment: MainAxisAlignment.center,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            Container(
              width: 5.0,
              height: 5.0,
              decoration: BoxDecoration(
                color: accentColor,
                shape: BoxShape.circle,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 2.0),
        Text(
          subtitle,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            color: studioTheme.secondaryText,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ],
    ),
  );
}

final class _StripActionButton extends StatelessWidget {
  const _StripActionButton({
    required this.label,
    required this.onTap,
    required this.studioTheme,
    this.tooltip,
    super.key,
  });

  final String label;
  final VoidCallback onTap;
  final StudioThemeData studioTheme;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    final btn = InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        height: 20.0,
        padding: const EdgeInsets.symmetric(horizontal: 5.0),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Text(
          label,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w600,
            color: studioTheme.secondaryText,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    );
    return tooltip != null ? Tooltip(message: tooltip!, child: btn) : btn;
  }
}

final class _InteractiveDrumPatternStrip extends StatefulWidget {
  const _InteractiveDrumPatternStrip({
    required this.controller,
    required this.pattern,
    required this.sections,
    required this.accentColor,
    required this.studioTheme,
    this.onClose,
  });

  final TonaStudioController controller;
  final DrumPatternLens pattern;
  final List<CodePadSectionRange> sections;
  final Color accentColor;
  final StudioThemeData studioTheme;
  final VoidCallback? onClose;

  @override
  State<_InteractiveDrumPatternStrip> createState() =>
      _InteractiveDrumPatternStripState();
}

final class _InteractiveDrumPatternStripState
    extends State<_InteractiveDrumPatternStrip> {
  DrumStepState? _paintState;
  int? _lastPaintedStep;
  double? _pointerDownLocalX;

  DrumPatternLens _currentPattern() {
    for (final p in widget.controller.lens.drumPatterns) {
      if (p.patternIndex == widget.pattern.patternIndex) return p;
    }
    return widget.pattern;
  }

  void _paintRangeX(double fromX, double toX, double width) {
    final pat = _currentPattern();
    final steps = pat.steps;
    if (steps.isEmpty || width <= 1.0) return;
    final i0 = ((fromX / width) * steps.length).floor().clamp(
      0,
      steps.length - 1,
    );
    final i1 = ((toX / width) * steps.length).floor().clamp(
      0,
      steps.length - 1,
    );
    final dir = i1 >= i0 ? 1 : -1;
    for (int idx = i0; ; idx += dir) {
      if (idx != _lastPaintedStep) {
        final liveSteps = _currentPattern().steps;
        if (idx >= 0 && idx < liveSteps.length) {
          final cell = liveSteps[idx];
          final target =
              _paintState ??
              (cell.state == DrumStepState.off
                  ? DrumStepState.hit
                  : DrumStepState.off);
          _paintState = target;
          _lastPaintedStep = idx;
          if (cell.state != target) {
            widget.controller.setDrumStep(
              patternIndex: pat.patternIndex,
              stepIndex: cell.stepIndex,
              state: target,
              velocity: target.defaultVelocity,
            );
          }
        }
      }
      if (idx == i1) break;
    }
  }

  @override
  Widget build(BuildContext context) {
    final pat = widget.pattern;
    final repaint = Listenable.merge(<Listenable>[
      widget.controller.telemetryNotifier,
      widget.controller.playheadBeatNotifier,
    ]);
    return Container(
      key: Key('code_pad_viz_strip_drum_${pat.patternIndex}'),
      height: 36.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: widget.studioTheme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Row(
        children: <Widget>[
          _StripLabelColumn(
            title: pat.instrumentId,
            subtitle:
                pat.isEuclidean
                    ? 'euclid ${pat.euclideanHits}/${pat.euclideanSteps}'
                    : '#${pat.sectionName.replaceFirst('#', '')} · ${pat.steps.length}st',
            accentColor: widget.accentColor,
            studioTheme: widget.studioTheme,
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child: LayoutBuilder(
              builder:
                  (BuildContext context, BoxConstraints box) => Listener(
                    behavior: HitTestBehavior.translucent,
                    onPointerDown: (PointerDownEvent ev) {
                      _pointerDownLocalX = ev.localPosition.dx;
                    },
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onHorizontalDragStart: (DragStartDetails d) {
                        _paintState = null;
                        _lastPaintedStep = null;
                        final startX = _pointerDownLocalX ?? d.localPosition.dx;
                        _paintRangeX(startX, d.localPosition.dx, box.maxWidth);
                        _pointerDownLocalX = d.localPosition.dx;
                      },
                      onHorizontalDragUpdate: (DragUpdateDetails d) {
                        final prevX = _pointerDownLocalX ?? d.localPosition.dx;
                        _paintRangeX(prevX, d.localPosition.dx, box.maxWidth);
                        _pointerDownLocalX = d.localPosition.dx;
                      },
                      onHorizontalDragEnd: (_) {
                        _paintState = null;
                        _lastPaintedStep = null;
                        _pointerDownLocalX = null;
                      },
                      onHorizontalDragCancel: () {
                        _paintState = null;
                        _lastPaintedStep = null;
                        _pointerDownLocalX = null;
                      },
                      child: Stack(
                        children: <Widget>[
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              for (int i = 0; i < pat.steps.length; i++)
                                Expanded(
                                  child: Padding(
                                    padding: EdgeInsets.only(
                                      right:
                                          i + 1 < pat.steps.length ? 2.0 : 0.0,
                                    ),
                                    child: GestureDetector(
                                      key: Key(
                                        'code_pad_viz_drum_step_${pat.patternIndex}_${pat.steps[i].stepIndex}',
                                      ),
                                      behavior: HitTestBehavior.opaque,
                                      onTap: () {
                                        final cell = pat.steps[i];
                                        final next = nextDrumStepState(
                                          cell.state,
                                        );
                                        widget.controller.setDrumStep(
                                          patternIndex: pat.patternIndex,
                                          stepIndex: cell.stepIndex,
                                          state: next,
                                          velocity: next.defaultVelocity,
                                        );
                                      },
                                      child: Align(
                                        alignment: Alignment.bottomCenter,
                                        child: FractionallySizedBox(
                                          widthFactor: 1.0,
                                          heightFactor:
                                              pat.steps[i].state ==
                                                      DrumStepState.off
                                                  ? 0.28
                                                  : (0.42 +
                                                      pat.steps[i].velocity
                                                              .clamp(0.0, 1.0) *
                                                          0.56),
                                          child: DecoratedBox(
                                            decoration: BoxDecoration(
                                              color:
                                                  pat.steps[i].state ==
                                                          DrumStepState.off
                                                      ? widget.studioTheme.card
                                                          .withValues(
                                                            alpha:
                                                                i % 4 == 0
                                                                    ? 0.95
                                                                    : 0.55,
                                                          )
                                                      : widget.accentColor.withValues(
                                                        alpha:
                                                            pat.steps[i].state ==
                                                                    DrumStepState
                                                                        .accent
                                                                ? 0.96
                                                                : 0.72,
                                                      ),
                                              borderRadius:
                                                  BorderRadius.circular(2.5),
                                            ),
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                            ],
                          ),
                          IgnorePointer(
                            child: RepaintBoundary(
                              child: CustomPaint(
                                painter: _StripPlayheadPainter(
                                  controller: widget.controller,
                                  sections: widget.sections,
                                  sectionName: pat.sectionName,
                                  totalBeats:
                                      pat.steps.length *
                                      ((pat.steps.length == 4 ||
                                              pat.steps.length == 8)
                                          ? 1.0
                                          : 0.25),
                                  accentColor: widget.accentColor,
                                  repaint: repaint,
                                ),
                                child: const SizedBox.expand(),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
            ),
          ),
          if (pat.isEuclidean) ...<Widget>[
            const SizedBox(width: 6.0),
            _StripActionButton(
              label: '-hit',
              studioTheme: widget.studioTheme,
              onTap: () {
                final steps = pat.euclideanSteps ?? 16;
                final hits = math.max(1, (pat.euclideanHits ?? 1) - 1);
                widget.controller.setDrumEuclidean(
                  patternIndex: pat.patternIndex,
                  hits: hits,
                  steps: steps,
                  rotate: pat.euclideanRotation ?? 0,
                );
              },
            ),
            const SizedBox(width: 3.0),
            _StripActionButton(
              label: '+hit',
              studioTheme: widget.studioTheme,
              onTap: () {
                final steps = pat.euclideanSteps ?? 16;
                final hits = math.min(steps, (pat.euclideanHits ?? 1) + 1);
                widget.controller.setDrumEuclidean(
                  patternIndex: pat.patternIndex,
                  hits: hits,
                  steps: steps,
                  rotate: pat.euclideanRotation ?? 0,
                );
              },
            ),
          ],
          if (widget.onClose != null) ...<Widget>[
            const SizedBox(width: 4.0),
            InkWell(
              onTap: widget.onClose,
              borderRadius: BorderRadius.circular(5.0),
              child: Padding(
                padding: const EdgeInsets.all(3.0),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 10.5,
                  color: widget.studioTheme.secondaryText,
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

final class _InteractiveMelodyPatternStrip extends StatelessWidget {
  const _InteractiveMelodyPatternStrip({
    required this.controller,
    required this.sequence,
    required this.sections,
    required this.accentColor,
    required this.studioTheme,
    this.onClose,
  });

  final TonaStudioController controller;
  final MelodicSequenceLens sequence;
  final List<CodePadSectionRange> sections;
  final Color accentColor;
  final StudioThemeData studioTheme;
  final VoidCallback? onClose;

  @override
  Widget build(BuildContext context) {
    final repaint = Listenable.merge(<Listenable>[
      controller.telemetryNotifier,
      controller.playheadBeatNotifier,
    ]);
    double totalUnits = 0.0;
    for (final st in sequence.steps) {
      totalUnits += math.max(0.25, st.durationSteps);
    }
    return Container(
      key: Key('code_pad_viz_strip_mel_${sequence.sequenceIndex}'),
      height: 40.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: studioTheme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Row(
        children: <Widget>[
          _StripLabelColumn(
            title: sequence.instrumentId,
            subtitle:
                '#${sequence.sectionName.replaceFirst('#', '')} · ${sequence.gridDivisionLabel}',
            accentColor: accentColor,
            studioTheme: studioTheme,
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child: LayoutBuilder(
              builder:
                  (BuildContext context, BoxConstraints box) => MouseRegion(
                    cursor: SystemMouseCursors.click,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTapDown: (TapDownDetails d) {
                        if (box.maxWidth <= 1.0 || totalUnits <= 0.0) return;
                        final targetUnit =
                            (d.localPosition.dx / box.maxWidth).clamp(
                              0.0,
                              1.0,
                            ) *
                            totalUnits;
                        double cur = 0.0;
                        for (final st in sequence.steps) {
                          final dur = math.max(0.25, st.durationSteps);
                          if (targetUnit <= cur + dur) {
                            for (final p in st.pitches) {
                              controller.auditionNote(
                                pitch: p.midi,
                                noteName: p.noteName,
                                instrumentId: sequence.instrumentId,
                                velocity: p.effectiveVelocity(st.velocity),
                                durationMs:
                                    CodePadConstants.defaultAuditionDurationMs,
                              );
                            }
                            break;
                          }
                          cur += dur;
                        }
                      },
                      child: RepaintBoundary(
                        child: CustomPaint(
                          painter: CodePadMiniMelodyRollPainter(
                            sequence: sequence,
                            sections: sections,
                            controller: controller,
                            accentColor: accentColor,
                            bgColor: studioTheme.card.withValues(alpha: 0.65),
                            repaint: repaint,
                          ),
                          child: const SizedBox.expand(),
                        ),
                      ),
                    ),
                  ),
            ),
          ),
          const SizedBox(width: 6.0),
          _StripActionButton(
            key: Key('code_pad_viz_mel_down_${sequence.sequenceIndex}'),
            label: '-1',
            tooltip: 'Transpose down 1 semitone',
            studioTheme: studioTheme,
            onTap:
                () => controller.transposeSequence(
                  seqIndex: sequence.sequenceIndex,
                  semitones: -1,
                ),
          ),
          const SizedBox(width: 2.5),
          _StripActionButton(
            key: Key('code_pad_viz_mel_up_${sequence.sequenceIndex}'),
            label: '+1',
            tooltip: 'Transpose up 1 semitone',
            studioTheme: studioTheme,
            onTap:
                () => controller.transposeSequence(
                  seqIndex: sequence.sequenceIndex,
                  semitones: 1,
                ),
          ),
          if (onClose != null) ...<Widget>[
            const SizedBox(width: 4.0),
            Tooltip(
              message: 'Close inline preview',
              child: InkWell(
                onTap: onClose,
                borderRadius: BorderRadius.circular(5.0),
                child: Padding(
                  padding: const EdgeInsets.all(3.0),
                  child: TonaSvgIcon(
                    TonaIcon.close,
                    size: 10.5,
                    color: studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

final class _InteractiveFilterCurveStrip extends StatefulWidget {
  const _InteractiveFilterCurveStrip({
    required this.controller,
    required this.filterLens,
    required this.accentColor,
    required this.studioTheme,
    required this.isLightMode,
    this.onClose,
  });

  final TonaStudioController controller;
  final TrackFilterLens filterLens;
  final Color accentColor;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final VoidCallback? onClose;

  @override
  State<_InteractiveFilterCurveStrip> createState() =>
      _InteractiveFilterCurveStripState();
}

final class _InteractiveFilterCurveStripState
    extends State<_InteractiveFilterCurveStrip> {
  double? _liveCutoffHz;
  double? _liveRes;

  TrackFilterLens _currentFilterLens() {
    final trackLower = widget.filterLens.trackId.toLowerCase();
    for (final flt in widget.controller.lens.filterLenses) {
      if (flt.exists && flt.trackId.toLowerCase() == trackLower) {
        return flt;
      }
    }
    return widget.filterLens;
  }

  InCodeValueLens? _findMatchingLens(
    SourceByteSpan? span,
    String fallbackParam,
  ) {
    final values = widget.controller.lens.inCodeValues;
    if (span != null) {
      for (final v in values) {
        if (v.span.startByte == span.startByte &&
            v.span.endByte == span.endByte) {
          return v;
        }
      }
    }
    final trackLower = widget.filterLens.trackId.toLowerCase();
    for (final v in values.reversed) {
      if (v.ownerId.toLowerCase() == trackLower &&
          v.paramName.toLowerCase().contains(fallbackParam)) {
        return v;
      }
    }
    return null;
  }

  void _updateFromLocal(Offset pos, Size size) {
    if (size.width <= 1.0 || size.height <= 1.0) return;
    // Exact inverse of EqEightFrequencyResponsePainter.resolveCutoffNorm (40..18000 Hz mapped over 0.15..0.90)
    final rawX = (pos.dx / size.width).clamp(0.15, 0.90);
    final hz = (40.0 * math.pow(18000.0 / 40.0, rawX)).toDouble().clamp(
      CodePadConstants.defaultMinHz,
      CodePadConstants.defaultMaxHz,
    );
    // Inverse of resolvePeakY: y = h * (0.48 - res * 0.34), extended smoothly across widget height
    final yFrac = (pos.dy / size.height).clamp(0.0, 1.0);
    final res = ((0.56 - yFrac) / 0.44).clamp(0.0, 0.98);
    setState(() {
      _liveCutoffHz = hz;
      _liveRes = res;
    });
    final flt = _currentFilterLens();
    final cutLens = _findMatchingLens(flt.cutoffSpan, 'cutoff');
    if (cutLens != null) {
      widget.controller.scrubInCodeValueLive(cutLens, hz);
    }
    final resLens = _findMatchingLens(flt.resonanceSpan, 'res');
    if (resLens != null) {
      widget.controller.scrubInCodeValueLive(resLens, res);
    }
  }

  void _commitDrag() {
    final hz = _liveCutoffHz;
    final res = _liveRes;
    final baseFlt = _currentFilterLens();
    setState(() {
      _liveCutoffHz = null;
      _liveRes = null;
    });
    if (hz != null && (hz - baseFlt.cutoffHz).abs() > 0.5) {
      final cutLens = _findMatchingLens(baseFlt.cutoffSpan, 'cutoff');
      if (cutLens != null) {
        widget.controller.scrubInCodeValue(cutLens, hz);
      }
    }
    if (res != null && (res - baseFlt.resonance).abs() > 0.005) {
      // Re-resolve freshly after cutoff rewrite so byte spans reflect the updated source.
      final freshFlt = _currentFilterLens();
      final resLens = _findMatchingLens(freshFlt.resonanceSpan, 'res');
      if (resLens != null) {
        widget.controller.scrubInCodeValue(resLens, res);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final hz = _liveCutoffHz ?? widget.filterLens.cutoffHz;
    final res = _liveRes ?? widget.filterLens.resonance;
    final hzLabel =
        hz >= TonaUnit.hzToKhzThreshold
            ? '${(hz * TonaUnit.hzToKhzScale).toStringAsFixed(1)}kHz'
            : '${hz.round()}Hz';
    return Container(
      key: Key('code_pad_viz_strip_filter_${widget.filterLens.trackId}'),
      height: 46.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: widget.studioTheme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Row(
        children: <Widget>[
          _StripLabelColumn(
            title:
                '${widget.filterLens.trackId}.${widget.filterLens.filterType}',
            subtitle: '$hzLabel Q${res.toStringAsFixed(2)}',
            accentColor: widget.accentColor,
            studioTheme: widget.studioTheme,
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                final size = Size(box.maxWidth, box.maxHeight);
                return MouseRegion(
                  cursor: SystemMouseCursors.grab,
                  child: GestureDetector(
                    key: Key(
                      'code_pad_viz_filter_canvas_${widget.filterLens.trackId}',
                    ),
                    behavior: HitTestBehavior.opaque,
                    onTapDown:
                        (TapDownDetails d) =>
                            _updateFromLocal(d.localPosition, size),
                    onTapUp: (_) => _commitDrag(),
                    onTapCancel: _commitDrag,
                    onPanStart:
                        (DragStartDetails d) =>
                            _updateFromLocal(d.localPosition, size),
                    onPanUpdate:
                        (DragUpdateDetails d) =>
                            _updateFromLocal(d.localPosition, size),
                    onPanEnd: (_) => _commitDrag(),
                    onPanCancel: _commitDrag,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: widget.studioTheme.card.withValues(alpha: 0.65),
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: CustomPaint(
                        painter: EqEightFrequencyResponsePainter(
                          cutoffHz: hz,
                          resonance: res,
                          filterMode: widget.filterLens.filterType,
                          isLightMode: widget.isLightMode,
                        ),
                        child: const SizedBox.expand(),
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          if (widget.onClose != null) ...<Widget>[
            const SizedBox(width: 4.0),
            InkWell(
              onTap: widget.onClose,
              borderRadius: BorderRadius.circular(5.0),
              child: Padding(
                padding: const EdgeInsets.all(3.0),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 10.5,
                  color: widget.studioTheme.secondaryText,
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

final class _InteractiveMasterScopeStrip extends StatelessWidget {
  const _InteractiveMasterScopeStrip({
    required this.controller,
    required this.studioTheme,
    required this.isLightMode,
    required this.kind,
    required this.onToggleKind,
    this.onClose,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final CodePadMasterVizKind kind;
  final VoidCallback onToggleKind;
  final VoidCallback? onClose;

  @override
  Widget build(BuildContext context) {
    final accent = adaptCodePadAccent(
      AppConstants.accentCyan,
      isLightMode: isLightMode,
    );
    return Container(
      key: const Key('code_pad_viz_strip_scope_master'),
      height: 36.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: studioTheme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Row(
        children: <Widget>[
          _StripLabelColumn(
            title: 'master',
            subtitle: kind.label.toLowerCase(),
            accentColor: accent,
            studioTheme: studioTheme,
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: studioTheme.card.withValues(alpha: 0.65),
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 4.0,
                  vertical: 2.0,
                ),
                child: _CodePadSpectralScopeCanvas(
                  controller: controller,
                  kind: kind,
                  accentColor: accent,
                  mutedColor: studioTheme.mutedText,
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          _StripActionButton(
            label: kind.next.label,
            tooltip: 'Switch to ${kind.next.tooltip}',
            studioTheme: studioTheme,
            onTap: onToggleKind,
          ),
          if (onClose != null) ...<Widget>[
            const SizedBox(width: 4.0),
            Tooltip(
              message: 'Close inline preview',
              child: InkWell(
                onTap: onClose,
                borderRadius: BorderRadius.circular(5.0),
                child: Padding(
                  padding: const EdgeInsets.all(3.0),
                  child: TonaSvgIcon(
                    TonaIcon.close,
                    size: 10.5,
                    color: studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

final class _StripPlayheadPainter extends CustomPainter {
  _StripPlayheadPainter({
    required this.controller,
    required this.sections,
    required this.sectionName,
    required this.totalBeats,
    required this.accentColor,
    super.repaint,
  });

  final TonaStudioController controller;
  final List<CodePadSectionRange> sections;
  final String sectionName;
  final double totalBeats;
  final Color accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );
    if (!ctx.isPlaying && ctx.songBeat <= 1e-4) return;
    final cleanSec = sectionName.replaceFirst('#', '').toLowerCase();
    final activeSec = ctx.activeSection?.cleanName.toLowerCase();
    if (activeSec != null && cleanSec != 'global' && cleanSec != activeSec) {
      return;
    }
    final dur = math.max(0.25, totalBeats);
    final norm = ((ctx.sectionLocalBeat % dur) / dur).clamp(0.0, 1.0);
    final px = norm * size.width;
    canvas.drawLine(
      Offset(px, 0.0),
      Offset(px, size.height),
      Paint()
        ..color = accentColor.withValues(alpha: ctx.isPlaying ? 0.95 : 0.55)
        ..strokeWidth = 1.6,
    );
  }

  @override
  bool shouldRepaint(covariant _StripPlayheadPainter oldDelegate) =>
      oldDelegate.controller != controller ||
      !identical(oldDelegate.sections, sections) ||
      oldDelegate.sectionName != sectionName ||
      oldDelegate.totalBeats != totalBeats ||
      oldDelegate.accentColor != accentColor;
}
