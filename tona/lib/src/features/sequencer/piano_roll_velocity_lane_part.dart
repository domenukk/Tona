part of 'piano_roll_widgets.dart';

/// Switchable bottom Note Property & Continuous MIDI CC/Expression Lanes (`M40.5`).
enum PianoRollPropertyLane {
  velocity('Velocity', 'velocity', false),
  chance('Chance', 'chance', false),
  pan('Pan', 'pan', true),
  cutoff('Cutoff', 'cutoff', false),
  mpePitch('Pitch Bend', 'bend', true),
  cc1Mod('CC1 Mod', 'timbre', false),
  cc64Sustain('CC64 Sust', 'sustain', false),
  expression('Expr CC11', 'pressure', false);

  const PianoRollPropertyLane(this.label, this.wireKey, this.isBipolar);
  final String label;
  final String wireKey;
  final bool isBipolar;

  bool get isContinuousCurve =>
      this != PianoRollPropertyLane.velocity &&
      this != PianoRollPropertyLane.chance;
}

/// Proportional DAW Step Velocity (`@vel`), Gate (`:dur`), Tie (`-`) & Note Property
/// Articulation Lane with 92px scale legend and sleek pin-head velocity stalks.
class DawVelocityAndArticulationLane extends StatefulWidget {
  const DawVelocityAndArticulationLane({
    required this.seq,
    required this.controller,
    this.horizontalScrollController,
    this.horizontalZoom = 1.0,
    super.key,
  });

  final MelodicSequenceLens seq;
  final TonaStudioController controller;
  final ScrollController? horizontalScrollController;
  final double horizontalZoom;

  @override
  State<DawVelocityAndArticulationLane> createState() =>
      _DawVelocityAndArticulationLaneState();
}

class _DawVelocityAndArticulationLaneState
    extends State<DawVelocityAndArticulationLane> {
  PianoRollPropertyLane _activeProperty = PianoRollPropertyLane.velocity;
  final Map<int, double> _pendingSwipeCurve = <int, double>{};

  MelodicSequenceLens get seq => widget.seq;
  TonaStudioController get controller => widget.controller;

  void _commitPendingSwipeCurve() {
    if (_pendingSwipeCurve.isEmpty) return;
    final pts = <({int stepIndex, double normalizedValue})>[
      for (final e in _pendingSwipeCurve.entries)
        (stepIndex: e.key, normalizedValue: e.value.clamp(0.0, 1.0)),
    ];
    setState(_pendingSwipeCurve.clear);
    controller.applyExpressionCurveToSequence(
      seqIndex: seq.sequenceIndex,
      lane: _activeProperty.wireKey,
      points: pts,
    );
  }

  static PianoRollPropertyLane _laneFromString(String raw) {
    final norm = raw.trim().toLowerCase();
    if (norm.contains('chance') || norm.contains('prob')) {
      return PianoRollPropertyLane.chance;
    }
    if (norm.contains('pan')) return PianoRollPropertyLane.pan;
    if (norm.contains('cutoff') || norm.contains('filter')) {
      return PianoRollPropertyLane.cutoff;
    }
    if (norm.contains('cc1') ||
        norm.contains('mod') ||
        norm.contains('timbre')) {
      return PianoRollPropertyLane.cc1Mod;
    }
    if (norm.contains('cc64') || norm.contains('sust')) {
      return PianoRollPropertyLane.cc64Sustain;
    }
    if (norm.contains('cc11') ||
        norm.contains('expr') ||
        norm.contains('press')) {
      return PianoRollPropertyLane.expression;
    }
    if (norm.contains('mpe') ||
        norm.contains('pitch') ||
        norm.contains('bend')) {
      return PianoRollPropertyLane.mpePitch;
    }
    return PianoRollPropertyLane.velocity;
  }

  static String _laneToWireString(PianoRollPropertyLane lane) => lane.wireKey;

  void _syncActivePropertyFromController() {
    final fromCtrl = _laneFromString(controller.activePianoRollExpressionLane);
    if (fromCtrl != _activeProperty && mounted) {
      setState(() => _activeProperty = fromCtrl);
    }
  }

  void _onThemeChanged() {
    if (mounted) setState(() {});
  }

  void _resetToVelocityLane() {
    setState(() => _activeProperty = PianoRollPropertyLane.velocity);
    controller.setActivePianoRollExpressionLane(
      _laneToWireString(PianoRollPropertyLane.velocity),
    );
    controller.setHoverInfo('');
  }

  @override
  void initState() {
    super.initState();
    _activeProperty = _laneFromString(controller.activePianoRollExpressionLane);
    controller.addListener(_syncActivePropertyFromController);
    controller.themeManager.addListener(_onThemeChanged);
  }

  @override
  void didUpdateWidget(covariant DawVelocityAndArticulationLane oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_syncActivePropertyFromController);
      oldWidget.controller.themeManager.removeListener(_onThemeChanged);
      widget.controller.addListener(_syncActivePropertyFromController);
      widget.controller.themeManager.addListener(_onThemeChanged);
    }
    _activeProperty = _laneFromString(controller.activePianoRollExpressionLane);
  }

  @override
  void dispose() {
    controller.removeListener(_syncActivePropertyFromController);
    controller.themeManager.removeListener(_onThemeChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolvePianoRollWidgetsTheme(context, controller);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeAmber =
            isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
        final activeTeal =
            isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedThemeMgr ?? controller.themeManager,
          child: Container(
            key: AppConstants.velocityLaneCanvasKey,
            color: studioTheme.background,
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints outerBox) {
                final isCompactHeader = outerBox.maxWidth < 460.0;
                final headerHeight = (outerBox.maxHeight * 0.40).clamp(
                  14.0,
                  24.0,
                );
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Container(
                      height: headerHeight,
                      padding: EdgeInsets.symmetric(
                        horizontal:
                            isCompactHeader
                                ? 8.0
                                : AppConstants.horizontalPadding,
                      ),
                      color: studioTheme.surface,
                      child: Row(
                        children: <Widget>[
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: _resetToVelocityLane,
                            child: Container(
                              key: const Key(
                                'velocity_lane_header_title_badge',
                              ),
                              height: (headerHeight - 2.0).clamp(13.0, 20.0),
                              padding: EdgeInsets.symmetric(
                                horizontal: isCompactHeader ? 4.5 : 6.0,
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
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    TonaSvgIcon(
                                      TonaIcon.equalizer,
                                      size: headerHeight < 18.0 ? 11.0 : 12.0,
                                      color: studioTheme.secondaryText,
                                      excludeSemantics: true,
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          SizedBox(width: isCompactHeader ? 6.0 : 8.0),
                          Expanded(
                            child: HorizontalEdgeFadeMask(
                              fadeStartStop: 0.88,
                              child: TonaNoScrollbar(
                                child: SingleChildScrollView(
                                  scrollDirection: Axis.horizontal,
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      for (final lane
                                          in PianoRollPropertyLane.values)
                                        Padding(
                                          padding: EdgeInsets.only(
                                            right: isCompactHeader ? 2.5 : 4.0,
                                          ),
                                          child: TonaZeroLatencyTap.ink(
                                            gestureKey: Key(
                                              'piano_roll_prop_lane_${lane.name}',
                                            ),
                                            onTap: () {
                                              setState(
                                                () => _activeProperty = lane,
                                              );
                                              controller
                                                  .setActivePianoRollExpressionLane(
                                                    _laneToWireString(lane),
                                                  );
                                              controller.setHoverInfo('');
                                            },
                                            onDoubleTap: _resetToVelocityLane,
                                            borderRadius: BorderRadius.circular(
                                              5.0,
                                            ),
                                            child: Container(
                                              key: Key(
                                                'piano_roll_prop_lane_badge_${lane.name}',
                                              ),
                                              padding: EdgeInsets.symmetric(
                                                horizontal:
                                                    isCompactHeader ? 4.5 : 6.5,
                                                vertical:
                                                    headerHeight < 18.0
                                                        ? 0.5
                                                        : 2.0,
                                              ),
                                              decoration: BoxDecoration(
                                                color:
                                                    _activeProperty == lane
                                                        ? activeAmber
                                                            .withValues(
                                                              alpha:
                                                                  isLightMode
                                                                      ? 0.16
                                                                      : 0.24,
                                                            )
                                                        : Colors.transparent,
                                                borderRadius:
                                                    BorderRadius.circular(5.0),
                                              ),
                                              child: Center(
                                                widthFactor: 1.0,
                                                child: Text(
                                                  lane.label,
                                                  style: TextStyle(
                                                    fontFamily:
                                                        AppConstants
                                                            .monoFontFamily,
                                                    fontSize: 10.0,
                                                    height: 1.0,
                                                    fontFeatures: const <
                                                      FontFeature
                                                    >[
                                                      FontFeature.tabularFigures(),
                                                    ],
                                                    fontWeight: FontWeight.w700,
                                                    color:
                                                        _activeProperty == lane
                                                            ? activeAmber
                                                            : studioTheme
                                                                .secondaryText,
                                                  ),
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
                        ],
                      ),
                    ),
                    Expanded(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          // Left scale legend aligned with the 92px Piano Keyboard column
                          Container(
                            width: kPianoKeyboardColumnWidth,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 3.0,
                              vertical: 2.0,
                            ),
                            decoration: BoxDecoration(
                              color: studioTheme.surface,
                              border: Border(
                                right: BorderSide(
                                  color: studioTheme.divider,
                                  width: 0.8,
                                ),
                              ),
                            ),
                            child: Center(
                              child: GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onDoubleTap: _resetToVelocityLane,
                                child: Container(
                                  key: const Key(
                                    'velocity_lane_left_legend_badge',
                                  ),
                                  height: 18.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 5.0,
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
                                      _activeProperty !=
                                              PianoRollPropertyLane.velocity
                                          ? _activeProperty.label
                                          : 'Vel',
                                      key: const Key(
                                        'velocity_lane_left_legend_label',
                                      ),
                                      maxLines: 1,
                                      overflow: TextOverflow.clip,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w700,
                                        color: activeTeal,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                          Expanded(
                            child: LayoutBuilder(
                              builder: (
                                BuildContext context,
                                BoxConstraints stalkBox,
                              ) {
                                final effectiveWidth =
                                    widget.horizontalZoom <= 1.001
                                        ? stalkBox.maxWidth
                                        : stalkBox.maxWidth *
                                            widget.horizontalZoom;
                                final stalkRow = Listener(
                                  key: const Key('velocity_lane_swipe_surface'),
                                  behavior: HitTestBehavior.translucent,
                                  onPointerMove: (PointerMoveEvent event) {
                                    if (!event.down || seq.steps.isEmpty) {
                                      return;
                                    }
                                    final stepIdx = ((event.localPosition.dx /
                                                math.max(1.0, effectiveWidth)) *
                                            seq.steps.length)
                                        .floor()
                                        .clamp(0, seq.steps.length - 1);
                                    final minVal =
                                        _activeProperty.isContinuousCurve
                                            ? 0.0
                                            : 0.05;
                                    final normVal = (1.0 -
                                            (event.localPosition.dy /
                                                math.max(
                                                  1.0,
                                                  stalkBox.maxHeight,
                                                )))
                                        .clamp(minVal, 1.0);
                                    if (_activeProperty !=
                                        PianoRollPropertyLane.velocity) {
                                      setState(
                                        () =>
                                            _pendingSwipeCurve[stepIdx] =
                                                normVal,
                                      );
                                      return;
                                    }
                                    _VelocityStalkCell.applyExpressionToStep(
                                      seq: seq,
                                      step: seq.steps[stepIdx],
                                      controller: controller,
                                      activeProperty: _activeProperty,
                                      val: normVal,
                                    );
                                  },
                                  onPointerUp:
                                      (_) => _commitPendingSwipeCurve(),
                                  onPointerCancel:
                                      (_) => setState(_pendingSwipeCurve.clear),
                                  child: Stack(
                                    fit: StackFit.expand,
                                    children: <Widget>[
                                      if (_activeProperty.isContinuousCurve &&
                                          seq.steps.isNotEmpty)
                                        IgnorePointer(
                                          child: CustomPaint(
                                            key: Key(
                                              'piano_roll_cc_curve_canvas_${_activeProperty.name}',
                                            ),
                                            painter: _ContinuousExpressionCurvePainter(
                                              values: <double>[
                                                for (final s in seq.steps)
                                                  _pendingSwipeCurve[s
                                                          .stepIndex] ??
                                                      _VelocityStalkCell.stepExpressionValue(
                                                        seq,
                                                        s,
                                                        _activeProperty,
                                                      ),
                                              ],
                                              activeFlags: <bool>[
                                                for (final s in seq.steps)
                                                  !s.isRest && !s.isTie,
                                              ],
                                              lane: _activeProperty,
                                              color:
                                                  _VelocityStalkCell.laneAccentColor(
                                                    _activeProperty,
                                                    isLightMode,
                                                  ),
                                              dividerColor: studioTheme.divider,
                                            ),
                                          ),
                                        ),
                                      Row(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.stretch,
                                        children: <Widget>[
                                          for (final step in seq.steps)
                                            Expanded(
                                              child: _VelocityStalkCell(
                                                seq: seq,
                                                step: step,
                                                controller: controller,
                                                activeProperty: _activeProperty,
                                              ),
                                            ),
                                        ],
                                      ),
                                    ],
                                  ),
                                );
                                if (widget.horizontalZoom <= 1.001) {
                                  return stalkRow;
                                }
                                return TonaNoScrollbar(
                                  child: SingleChildScrollView(
                                    controller:
                                        widget.horizontalScrollController,
                                    scrollDirection: Axis.horizontal,
                                    child: SizedBox(
                                      width: effectiveWidth,
                                      height: stalkBox.maxHeight,
                                      child: stalkRow,
                                    ),
                                  ),
                                );
                              },
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        );
      },
    );
  }
}

class _VelocityStalkCell extends StatefulWidget {
  const _VelocityStalkCell({
    required this.seq,
    required this.step,
    required this.controller,
    required this.activeProperty,
  });

  final MelodicSequenceLens seq;
  final PianoRollStep step;
  final TonaStudioController controller;
  final PianoRollPropertyLane activeProperty;

  static Color laneAccentColor(PianoRollPropertyLane lane, bool isLightMode) {
    final raw = switch (lane) {
      PianoRollPropertyLane.velocity => AppConstants.accentAmber,
      PianoRollPropertyLane.chance => AppConstants.accentTeal,
      PianoRollPropertyLane.cutoff => const Color(0xFFF97316),
      PianoRollPropertyLane.pan => AppConstants.accentCyan,
      PianoRollPropertyLane.mpePitch => AppConstants.accentLavender,
      PianoRollPropertyLane.cc1Mod => const Color(0xFF38BDF8),
      PianoRollPropertyLane.cc64Sustain => AppConstants.statusGreen,
      PianoRollPropertyLane.expression => AppConstants.accentRose,
    };
    return (isLightMode && raw.computeLuminance() > 0.25)
        ? Color.lerp(raw, const Color(0xFF0F172A), 0.35)!
        : raw;
  }

  static void applyExpressionToStep({
    required MelodicSequenceLens seq,
    required PianoRollStep step,
    required TonaStudioController controller,
    required PianoRollPropertyLane activeProperty,
    required double val,
  }) {
    final clamped = val.clamp(0.0, 1.0);
    if (activeProperty != PianoRollPropertyLane.velocity) {
      final emitted =
          activeProperty == PianoRollPropertyLane.cc64Sustain
              ? (clamped >= 0.5 ? 1.0 : 0.0)
              : clamped;
      controller.applyExpressionCurveToSequence(
        seqIndex: seq.sequenceIndex,
        lane: activeProperty.wireKey,
        points: <({int stepIndex, double normalizedValue})>[
          (stepIndex: step.stepIndex, normalizedValue: emitted),
        ],
      );
      return;
    }
    controller.updatePianoRollStepProperty(
      seqIndex: seq.sequenceIndex,
      stepIndex: step.stepIndex,
      propertyName: activeProperty.label,
      step: step,
      normalizedValue: clamped.clamp(0.05, 1.0),
    );
  }

  static double stepExpressionValue(
    MelodicSequenceLens seq,
    PianoRollStep step,
    PianoRollPropertyLane prop,
  ) {
    if (prop == PianoRollPropertyLane.chance) {
      return step.probability.clamp(0.05, 1.0);
    }
    if (prop == PianoRollPropertyLane.velocity) {
      return step.velocity.clamp(0.05, 1.0);
    }
    final rustVal = seq.expressionValueAt(prop.wireKey, step.stepIndex);
    if (rustVal != null) {
      return switch (prop) {
        PianoRollPropertyLane.cutoff ||
        PianoRollPropertyLane.pan => rustVal.clamp(0.05, 1.0),
        PianoRollPropertyLane.cc64Sustain => rustVal >= 0.5 ? 1.0 : 0.0,
        _ => rustVal.clamp(0.0, 1.0),
      };
    }
    return switch (prop) {
      PianoRollPropertyLane.cc1Mod || PianoRollPropertyLane.cc64Sustain => 0.0,
      PianoRollPropertyLane.expression => 0.85,
      _ => 0.5,
    };
  }

  @override
  State<_VelocityStalkCell> createState() => _VelocityStalkCellState();
}

class _VelocityStalkCellState extends State<_VelocityStalkCell> {
  double? _previewValue;
  bool _isDragging = false;
  double _dragStartVal = 0.8;
  double _dragAccumDy = 0.0;
  Timer? _clearTimer;

  MelodicSequenceLens get seq => widget.seq;
  PianoRollStep get step => widget.step;
  TonaStudioController get controller => widget.controller;
  PianoRollPropertyLane get activeProperty => widget.activeProperty;

  @override
  void didUpdateWidget(covariant _VelocityStalkCell oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_isDragging) return;
    final oldVal = _VelocityStalkCell.stepExpressionValue(
      oldWidget.seq,
      oldWidget.step,
      oldWidget.activeProperty,
    );
    final newVal = _VelocityStalkCell.stepExpressionValue(
      widget.seq,
      widget.step,
      widget.activeProperty,
    );
    if (oldWidget.activeProperty != widget.activeProperty ||
        (oldVal - newVal).abs() > 0.004) {
      _clearTimer?.cancel();
      _previewValue = null;
    }
  }

  @override
  void dispose() {
    _clearTimer?.cancel();
    super.dispose();
  }

  double get _minBound =>
      (activeProperty == PianoRollPropertyLane.cc1Mod ||
              activeProperty == PianoRollPropertyLane.cc64Sustain ||
              activeProperty == PianoRollPropertyLane.expression)
          ? 0.0
          : 0.05;

  void _armSafetyClear() {
    _clearTimer?.cancel();
    _clearTimer = Timer(const Duration(milliseconds: 600), () {
      if (mounted && !_isDragging) {
        setState(() => _previewValue = null);
      }
    });
  }

  void _applyExpressionValue(double val) {
    final clamped = val.clamp(_minBound, 1.0);
    setState(() => _previewValue = clamped);
    _armSafetyClear();
    _VelocityStalkCell.applyExpressionToStep(
      seq: seq,
      step: step,
      controller: controller,
      activeProperty: activeProperty,
      val: clamped,
    );
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = _resolvePianoRollWidgetsTheme(context, controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeVal =
        _previewValue ??
        _VelocityStalkCell.stepExpressionValue(seq, step, activeProperty);
    final vel = (step.isRest || step.isTie) ? 0.0 : activeVal;
    final isBeatBoundary = step.stepIndex % 2 == 0;
    final Color rawStalkColor =
        step.isTie
            ? AppConstants.accentTeal
            : step.isRest
            ? studioTheme.secondaryText.withValues(alpha: 0.28)
            : activeProperty == PianoRollPropertyLane.cutoff
            ? const Color(0xFFF97316)
            : activeProperty == PianoRollPropertyLane.pan
            ? AppConstants.accentCyan
            : activeProperty == PianoRollPropertyLane.mpePitch
            ? AppConstants.accentLavender
            : activeProperty == PianoRollPropertyLane.cc1Mod
            ? const Color(0xFF38BDF8)
            : activeProperty == PianoRollPropertyLane.cc64Sustain
            ? AppConstants.statusGreen
            : activeProperty == PianoRollPropertyLane.expression
            ? AppConstants.accentRose
            : vel >= 0.90
            ? AppConstants.accentAmber
            : vel >= 0.65
            ? const Color(0xFF38BDF8)
            : AppConstants.accentTeal;
    final Color stalkColor =
        (isLightMode && !step.isRest && rawStalkColor.computeLuminance() > 0.25)
            ? Color.lerp(rawStalkColor, const Color(0xFF0F172A), 0.35)!
            : rawStalkColor;

    final int panDelta = ((vel - 0.5).abs() * 100).round();
    final String activeExprLabel = switch (activeProperty) {
      PianoRollPropertyLane.velocity ||
      PianoRollPropertyLane.chance ||
      PianoRollPropertyLane.cutoff ||
      PianoRollPropertyLane.cc1Mod ||
      PianoRollPropertyLane.expression => '${(vel * 100).round()}%',
      PianoRollPropertyLane.cc64Sustain => vel >= 0.5 ? 'ON' : 'OFF',
      PianoRollPropertyLane.pan =>
        panDelta == 0 ? 'C' : '$panDelta${vel < 0.5 ? 'L' : 'R'}',
      PianoRollPropertyLane.mpePitch => '${((vel - 0.5) * 24).round()}st',
    };
    final String gateBadge =
        step.isTie
            ? 'Tie'
            : step.isRest
            ? '·'
            : step.durationSteps > 1.05
            ? '${step.durationSteps.toStringAsFixed(step.durationSteps.truncateToDouble() == step.durationSteps ? 0 : 1)}st'
            : activeExprLabel;

    return MouseRegion(
      cursor: SystemMouseCursors.resizeUpDown,
      child: TonaZeroLatencyTap(
        behavior: HitTestBehavior.opaque,
        dragStartBehavior: DragStartBehavior.down,
        gestureKey: Key(
          'velocity_stalk_${seq.sequenceIndex}_${step.stepIndex}',
        ),
        onTap: () {
          if (activeProperty == PianoRollPropertyLane.cc64Sustain) {
            _applyExpressionValue(vel >= 0.5 ? 0.0 : 1.0);
            return;
          }
          final nextVal =
              vel >= 0.92
                  ? 0.45
                  : vel >= 0.70
                  ? 0.96
                  : (activeProperty == PianoRollPropertyLane.cutoff
                      ? 0.5
                      : 0.78);
          _applyExpressionValue(nextVal);
        },
        onDoubleTap: () {
          final defaultVal = switch (activeProperty) {
            PianoRollPropertyLane.velocity => 0.80,
            PianoRollPropertyLane.chance => 1.0,
            PianoRollPropertyLane.cc1Mod ||
            PianoRollPropertyLane.cc64Sustain => 0.0,
            PianoRollPropertyLane.expression => 0.85,
            PianoRollPropertyLane.pan ||
            PianoRollPropertyLane.cutoff ||
            PianoRollPropertyLane.mpePitch => 0.5,
          };
          _applyExpressionValue(defaultVal);
        },
        onVerticalDragStart: (_) {
          _clearTimer?.cancel();
          _dragStartVal =
              _previewValue ??
              _VelocityStalkCell.stepExpressionValue(seq, step, activeProperty);
          _dragAccumDy = 0.0;
          setState(() {
            _isDragging = true;
            _previewValue = _dragStartVal;
          });
        },
        onVerticalDragUpdate: (DragUpdateDetails details) {
          _dragAccumDy += details.delta.dy;
          final nextVal = (_dragStartVal - _dragAccumDy / 56.0).clamp(
            _minBound,
            1.0,
          );
          if (_previewValue == null ||
              (nextVal - _previewValue!).abs() >= 0.004) {
            setState(() => _previewValue = nextVal);
          }
        },
        onVerticalDragEnd: (_) {
          final committed = _previewValue ?? _dragStartVal;
          setState(() => _isDragging = false);
          if ((committed - _dragStartVal).abs() >= 0.004) {
            _applyExpressionValue(committed);
          } else {
            setState(() => _previewValue = null);
          }
        },
        onVerticalDragCancel: () {
          setState(() {
            _isDragging = false;
            _previewValue = null;
          });
        },
        child: Container(
          decoration: BoxDecoration(
            border: Border(
              left: BorderSide(
                color:
                    isBeatBoundary
                        ? studioTheme.secondaryText.withValues(alpha: 0.28)
                        : studioTheme.divider.withValues(alpha: 0.65),
                width: 0.8,
              ),
            ),
          ),
          padding: const EdgeInsets.symmetric(horizontal: 2.0, vertical: 2.0),
          child: LayoutBuilder(
            builder: (BuildContext context, BoxConstraints cellBox) {
              final showGatePill =
                  cellBox.maxHeight >= 40.0 && cellBox.maxWidth >= 28.0;
              return Column(
                mainAxisAlignment: MainAxisAlignment.end,
                children: <Widget>[
                  Expanded(
                    child: LayoutBuilder(
                      builder: (BuildContext context, BoxConstraints box) {
                        final maxH = math.max(0.0, box.maxHeight);
                        final dotSize =
                            maxH < 14.0
                                ? math.max(4.0, maxH * 0.55)
                                : (maxH < 22.0 ? 8.5 : 10.5);
                        final factor =
                            step.isRest ? 0.14 : (step.isTie ? 0.55 : vel);
                        final stalkHeight =
                            (maxH * factor)
                                .clamp(math.min(dotSize, maxH), maxH)
                                .toDouble();
                        return Stack(
                          alignment: Alignment.bottomCenter,
                          children: <Widget>[
                            Positioned(
                              top: maxH * 0.50,
                              left: 0,
                              right: 0,
                              child: Container(
                                height: 0.8,
                                color: studioTheme.divider,
                              ),
                            ),
                            SizedBox(
                              height: stalkHeight,
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Container(
                                    key: Key(
                                      'velocity_stalk_dot_${seq.sequenceIndex}_${step.stepIndex}',
                                    ),
                                    width: dotSize,
                                    height: dotSize,
                                    decoration: BoxDecoration(
                                      color: stalkColor,
                                      shape: BoxShape.circle,
                                      border: Border.all(
                                        color:
                                            isLightMode
                                                ? stalkColor.withValues(
                                                  alpha: 0.85,
                                                )
                                                : Colors.black54,
                                        width: 0.8,
                                      ),
                                      boxShadow:
                                          step.isRest
                                              ? null
                                              : <BoxShadow>[
                                                BoxShadow(
                                                  color: stalkColor.withValues(
                                                    alpha:
                                                        isLightMode
                                                            ? 0.30
                                                            : 0.55,
                                                  ),
                                                  blurRadius: 4.0,
                                                ),
                                              ],
                                    ),
                                  ),
                                  Expanded(
                                    child: Container(
                                      key: Key(
                                        'velocity_stalk_bar_${seq.sequenceIndex}_${step.stepIndex}',
                                      ),
                                      width: 4.5,
                                      decoration: BoxDecoration(
                                        color: stalkColor.withValues(
                                          alpha: 0.72,
                                        ),
                                        borderRadius: BorderRadius.circular(
                                          1.5,
                                        ),
                                        border: Border.all(
                                          color:
                                              isLightMode
                                                  ? stalkColor.withValues(
                                                    alpha: 0.85,
                                                  )
                                                  : Colors.black54,
                                          width: 0.8,
                                        ),
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ],
                        );
                      },
                    ),
                  ),
                  if (showGatePill) ...<Widget>[
                    const SizedBox(height: 1.5),
                    TonaZeroLatencyTap.ink(
                      gestureKey: Key(
                        'piano_roll_gate_pill_${seq.sequenceIndex}_${step.stepIndex}',
                      ),
                      borderRadius: BorderRadius.circular(5.0),
                      onTap: () {
                        final nextDur =
                            step.durationSteps < 1.5
                                ? 2.0
                                : (step.durationSteps < 2.5
                                    ? 3.0
                                    : (step.durationSteps < 3.5 ? 4.0 : 1.0));
                        final notes =
                            step.noteNames.isEmpty
                                ? <String>[controller.lens.root]
                                : step.noteNames;
                        controller.updatePianoRollStep(
                          seqIndex: seq.sequenceIndex,
                          stepIndex: step.stepIndex,
                          noteNames: notes,
                          velocity: step.velocity,
                          durationSteps: nextDur,
                          probability: step.probability,
                        );
                      },
                      onDoubleTap: () {
                        final notes =
                            step.noteNames.isEmpty
                                ? <String>[controller.lens.root]
                                : step.noteNames;
                        controller.updatePianoRollStep(
                          seqIndex: seq.sequenceIndex,
                          stepIndex: step.stepIndex,
                          noteNames: notes,
                          velocity: step.velocity,
                          durationSteps: 1.0,
                          probability: step.probability,
                        );
                      },
                      child: Container(
                        key: Key(
                          'piano_roll_gate_badge_${seq.sequenceIndex}_${step.stepIndex}',
                        ),
                        height: 18.0,
                        padding: const EdgeInsets.symmetric(horizontal: 3.5),
                        decoration: BoxDecoration(
                          color: studioTheme.card,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color:
                                step.durationSteps > 1.05
                                    ? (isLightMode
                                        ? const Color(
                                          0xFF0F766E,
                                        ).withValues(alpha: 0.55)
                                        : AppConstants.accentTeal.withValues(
                                          alpha: 0.55,
                                        ))
                                    : studioTheme.divider,
                            width: 0.8,
                          ),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            gateBadge,
                            overflow: TextOverflow.clip,
                            maxLines: 1,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  step.durationSteps > 1.05
                                      ? (isLightMode
                                          ? const Color(0xFF0F766E)
                                          : AppConstants.accentTeal)
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Renders a continuous envelope curve / stepped damper overlay across the active Piano Roll
/// expression lane (`Pitch Bend`, `CC1 Mod`, `CC64 Sustain`, `Expr CC11`, `Cutoff`, `Pan`).
class _ContinuousExpressionCurvePainter extends CustomPainter {
  const _ContinuousExpressionCurvePainter({
    required this.values,
    required this.activeFlags,
    required this.lane,
    required this.color,
    required this.dividerColor,
  });

  final List<double> values;
  final List<bool> activeFlags;
  final PianoRollPropertyLane lane;
  final Color color;
  final Color dividerColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (values.isEmpty || size.width <= 4.0 || size.height <= 4.0) return;
    final colW = size.width / values.length;
    final baseY = lane.isBipolar ? size.height * 0.5 : size.height;
    if (lane.isBipolar) {
      canvas.drawLine(
        Offset(0.0, baseY),
        Offset(size.width, baseY),
        Paint()
          ..color = dividerColor.withValues(alpha: 0.75)
          ..strokeWidth = 0.8,
      );
    }
    final isStepped = lane == PianoRollPropertyLane.cc64Sustain;
    final curve = Path();
    final fill = Path();
    final points = <Offset>[];
    double lastVal =
        lane.isBipolar
            ? 0.5
            : (lane == PianoRollPropertyLane.expression ? 0.85 : 0.0);
    for (int i = 0; i < values.length; i++) {
      final hasNote = i < activeFlags.length && activeFlags[i];
      if (hasNote) lastVal = values[i].clamp(0.0, 1.0);
      final x = (i + 0.5) * colW;
      final y = (size.height * (1.0 - lastVal)).clamp(2.0, size.height - 2.0);
      points.add(Offset(x, y));
    }
    if (points.isEmpty) return;
    curve.moveTo(0.0, points.first.dy);
    fill.moveTo(0.0, baseY);
    fill.lineTo(0.0, points.first.dy);
    for (int i = 0; i < points.length; i++) {
      final pt = points[i];
      if (isStepped && i > 0) {
        final prev = points[i - 1];
        final edgeX = i * colW;
        curve.lineTo(edgeX, prev.dy);
        curve.lineTo(edgeX, pt.dy);
        fill.lineTo(edgeX, prev.dy);
        fill.lineTo(edgeX, pt.dy);
      } else {
        curve.lineTo(pt.dx, pt.dy);
        fill.lineTo(pt.dx, pt.dy);
      }
    }
    curve.lineTo(size.width, points.last.dy);
    fill
      ..lineTo(size.width, points.last.dy)
      ..lineTo(size.width, baseY)
      ..close();
    canvas.drawPath(
      fill,
      Paint()
        ..color = color.withValues(alpha: 0.14)
        ..style = PaintingStyle.fill,
    );
    canvas.drawPath(
      curve,
      Paint()
        ..color = color.withValues(alpha: 0.82)
        ..strokeWidth = 1.6
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..style = PaintingStyle.stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _ContinuousExpressionCurvePainter oldDelegate) {
    if (oldDelegate.lane != lane ||
        oldDelegate.color != color ||
        oldDelegate.dividerColor != dividerColor ||
        oldDelegate.values.length != values.length) {
      return true;
    }
    for (int i = 0; i < values.length; i++) {
      if ((oldDelegate.values[i] - values[i]).abs() > 1e-4) return true;
    }
    return false;
  }
}
