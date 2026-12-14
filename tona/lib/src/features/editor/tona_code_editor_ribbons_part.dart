part of 'tona_code_editor_panel.dart';

/// Touch-friendly In-Code Value Scrubbing Ribbon (`VS.6.2`).
///
/// Prioritizes active-line and synth/effect sound-design parameters (`cutoff`,
/// `resonance`, `detune`, `rate`, `depth`, `mix`, `punch`, `snap`) in a single
/// sleek horizontal strip.
class InCodeValueTouchRibbon extends StatelessWidget {
  const InCodeValueTouchRibbon({
    required this.controller,
    this.onToggleCompletions,
    this.completionsActive = false,
    super.key,
  });

  final TonaStudioController controller;
  final VoidCallback? onToggleCompletions;
  final bool completionsActive;

  static double get desktopSixCardMaxStripWidth => 1160.0;

  /// Returns `true` when [v] is a `macro <name> = <0..1>` declaration (`M20.2`).
  static bool isMacroDeclarationValue(InCodeValueLens v) =>
      v.kind == InCodeTokenKind.numberUnit &&
      ((v.ownerId.isNotEmpty &&
              v.ownerId.toLowerCase() == v.paramName.toLowerCase()) ||
          v.ownerId.toLowerCase() == 'macro');

  /// Returns `true` when [v] is a `macro` declaration or a unitless `0..1` normalized scalar (`M20.2`).
  static bool isMacroOrNormalizedValue(InCodeValueLens v) =>
      isMacroDeclarationValue(v) ||
      (v.kind == InCodeTokenKind.numberUnit &&
          (v.unit == null || v.unit!.isEmpty) &&
          (v.minVal - 0.0).abs() < 1e-6 &&
          (v.maxVal - 1.0).abs() < 1e-6);

  static String _stripLeadingDigitsUnderscore(String s) {
    int i = 0;
    while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
      i++;
    }
    return (i > 0 && i < s.length && s.codeUnitAt(i) == 0x5F)
        ? s.substring(i + 1)
        : s;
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
      builder:
          (BuildContext context, _) => LayoutBuilder(
            builder: (BuildContext context, BoxConstraints ribbonConstraints) {
              final allValues = controller.lens.inCodeValues;
              final stemKey =
                  _stripLeadingDigitsUnderscore(
                    controller.activeTrackFile
                        .split('/')
                        .last
                        .replaceAll('.tona', ''),
                  ).toLowerCase();
              final selectedOwner =
                  controller.selectedInstrumentId?.toLowerCase();
              final isExactInstrumentStem =
                  controller.activeTrackFile != 'main.tona' &&
                  controller.lens.instruments.any(
                    (i) => i.instrumentId.toLowerCase() == stemKey,
                  );
              final baseValues =
                  controller.inCodeLineFilterEnabled
                      ? controller.focusedInCodeValues
                      : allValues;
              final exactInst =
                  isExactInstrumentStem
                      ? controller.lens.instruments
                          .where((i) => i.instrumentId.toLowerCase() == stemKey)
                          .firstOrNull
                      : null;
              final exactFxOwners = <String>{
                if (exactInst != null) ...<String>[
                  exactInst.moduleType.toLowerCase(),
                  for (final fx in exactInst.effects) fx.effectId.toLowerCase(),
                  for (final fx in exactInst.effects)
                    fx.moduleType.toLowerCase(),
                ],
              };
              final stemFiltered =
                  controller.activeTrackFile == 'main.tona'
                      ? baseValues
                      : baseValues.where((v) {
                        if (isMacroDeclarationValue(v)) return true;
                        final owner = v.ownerId.toLowerCase();
                        if (isExactInstrumentStem) {
                          if (owner == 'global' ||
                              owner == stemKey ||
                              exactFxOwners.contains(owner)) {
                            return true;
                          }
                          return exactInst != null &&
                              v.span.line == exactInst.declarationSpan.line;
                        }
                        if (owner == 'global' ||
                            owner == stemKey ||
                            owner == selectedOwner) {
                          return true;
                        }
                        if (stemKey.contains('drum') &&
                            (owner.contains('kick') ||
                                owner.contains('snare') ||
                                owner.contains('hat') ||
                                owner.contains('drum'))) {
                          return true;
                        }
                        if (stemKey.contains('bass') &&
                            (owner.contains('sub') || owner.contains('bass'))) {
                          return true;
                        }
                        if (stemKey.contains('chord') &&
                            (owner.contains('lead') ||
                                owner.contains('chord') ||
                                owner.contains('pad') ||
                                owner.contains('chorus'))) {
                          return true;
                        }
                        return false;
                      }).toList();
              final rawValues =
                  stemFiltered.isNotEmpty ? stemFiltered : baseValues;
              final viewport = MediaQuery.sizeOf(context);
              final effectiveRibbonWidth =
                  ribbonConstraints.maxWidth.isFinite
                      ? ribbonConstraints.maxWidth
                      : viewport.width;
              final isCompact = effectiveRibbonWidth < 600.0;
              final seenGlobalParams = <String>{};
              final indexed = <(int, InCodeValueLens)>[
                for (final v in rawValues)
                  if (controller.inCodeLineFilterEnabled ||
                      v.ownerId != 'global' ||
                      seenGlobalParams.add(v.paramName.toLowerCase()))
                    (allValues.indexOf(v), v),
              ];
              if (!controller.inCodeLineFilterEnabled) {
                final activeLine = controller.activeLineNumber;
                final focusedSet = controller.focusedInCodeValues.toSet();
                final activeLineOwners = <String>{
                  for (final v in allValues)
                    if (v.span.line == activeLine && v.ownerId != 'global')
                      v.ownerId.toLowerCase(),
                  for (final inst in controller.lens.instruments)
                    if (inst.declarationSpan.line == activeLine)
                      inst.instrumentId.toLowerCase(),
                };
                int rankOf(InCodeValueLens lens) {
                  if (controller.remoteActiveSlidies.containsKey(
                    lens.paramName,
                  )) {
                    return 0;
                  }
                  if (lens.span.line == activeLine) return 1;
                  final lower = lens.ownerId.toLowerCase();
                  if (activeLineOwners.contains(lower)) return 2;
                  if (focusedSet.contains(lens) && lower != 'global') return 3;
                  if (isMacroDeclarationValue(lens)) return 4;
                  if (selectedOwner != null &&
                      selectedOwner.isNotEmpty &&
                      lower == selectedOwner) {
                    return 5;
                  }
                  if (isCompact && lower == 'global') return 7;
                  return 6;
                }

                indexed.sort((
                  (int, InCodeValueLens) a,
                  (int, InCodeValueLens) b,
                ) {
                  final rA = rankOf(a.$2);
                  final rB = rankOf(b.$2);
                  if (rA != rB) return rA.compareTo(rB);
                  return a.$1.compareTo(b.$1);
                });
              }

              final studioTheme = _resolveCodeEditorTheme(context, controller);
              final isLightMode =
                  studioTheme.mode == StudioThemeMode.abletonLight ||
                  studioTheme.background.computeLuminance() > 0.45;
              final activeCyan =
                  isLightMode
                      ? const Color(0xFF0369A1)
                      : AppConstants.accentCyan;
              return StudioThemeScope(
                theme: studioTheme,
                themeManager: scopedThemeMgr ?? controller.themeManager,
                child: Container(
                  key: AppConstants.inCodeValueRibbonKey,
                  height: 46.0,
                  color: studioTheme.surface,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6.0,
                    vertical: 2.0,
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      if (onToggleCompletions != null) ...<Widget>[
                        Tooltip(
                          message: 'Toggle Touch Completions',
                          child: TonaZeroLatencyTap.ink(
                            gestureKey: const Key(
                              'editor_completions_toggle_button',
                            ),
                            onTap: onToggleCompletions,
                            onDoubleTap: () {
                              if (completionsActive) {
                                onToggleCompletions?.call();
                              }
                            },
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              width: 28.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color:
                                    completionsActive
                                        ? studioTheme.card
                                        : studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                                border:
                                    completionsActive
                                        ? Border.all(
                                          color: activeCyan,
                                          width: 0.8,
                                        )
                                        : null,
                              ),
                              child: TonaSvgIcon(
                                TonaIcon.bolt,
                                size: 13.0,
                                color:
                                    completionsActive
                                        ? activeCyan
                                        : studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 4.0),
                      ],
                      Tooltip(
                        message:
                            controller.inCodeLineFilterEnabled
                                ? 'Showing current line parameters only'
                                : 'Filter to current line parameters',
                        child: InkWell(
                          key: AppConstants.inCodeFilterToggleKey,
                          onTap: controller.toggleInCodeLineFilter,
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 28.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color:
                                  controller.inCodeLineFilterEnabled
                                      ? studioTheme.card
                                      : studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border:
                                  controller.inCodeLineFilterEnabled
                                      ? Border.all(
                                        color: activeCyan,
                                        width: 0.8,
                                      )
                                      : null,
                            ),
                            child: TonaSvgIcon(
                              controller.inCodeLineFilterEnabled
                                  ? TonaIcon.locate
                                  : TonaIcon.sliders,
                              size: 13.0,
                              color:
                                  controller.inCodeLineFilterEnabled
                                      ? activeCyan
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.5),
                      Center(
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: () {
                            if (controller.inCodeLineFilterEnabled) {
                              controller.toggleInCodeLineFilter();
                            }
                          },
                          child: Container(
                            key: const Key('in_code_ribbon_title_badge'),
                            height: 24.0,
                            padding: EdgeInsets.symmetric(
                              horizontal: isCompact ? 4.5 : 7.0,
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
                                isCompact ? 'Scrub' : 'Param Scrubbers',
                                maxLines: 1,
                                softWrap: false,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: studioTheme.secondaryText,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.5),
                      ..._buildWholePillMacroStripSection(
                        indexed: indexed,
                        effectiveRibbonWidth: effectiveRibbonWidth,
                        isCompact: isCompact,
                        hasCompletionsToggle: onToggleCompletions != null,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        activeCyan: activeCyan,
                      ),
                      Expanded(
                        child:
                            indexed.isEmpty
                                ? Center(
                                  child: TonaSvgIcon(
                                    TonaIcon.sliders,
                                    size: 15.0,
                                    color: studioTheme.secondaryText,
                                  ),
                                )
                                : LayoutBuilder(
                                  builder: (
                                    BuildContext context,
                                    BoxConstraints stripBox,
                                  ) {
                                    final screenW =
                                        MediaQuery.sizeOf(context).width;
                                    final isTablet = screenW < 1000.0;
                                    final isNarrowRightDock =
                                        screenW >= 1000.0 &&
                                        !controller
                                            .dockingEngine
                                            .isRightCollapsed &&
                                        controller.codeDrawerVisible;
                                    double cardNaturalWidth(InCodeValueLens v) {
                                      final hasDup =
                                          v.ownerId != 'global' &&
                                          controller.lens.inCodeValues
                                                  .where(
                                                    (InCodeValueLens o) =>
                                                        o.ownerId ==
                                                            v.ownerId &&
                                                        o.paramName ==
                                                            v.paramName,
                                                  )
                                                  .length >
                                              1;
                                      String? disambig;
                                      if (hasDup) {
                                        final chain =
                                            controller.lens.deviceChains
                                                .where(
                                                  (TrackDeviceChainLens c) =>
                                                      c.trackName == v.ownerId,
                                                )
                                                .firstOrNull;
                                        disambig =
                                            chain?.devices
                                                .where(
                                                  (ChainedDeviceLens d) =>
                                                      v.span.startByte >=
                                                          d.span.startByte &&
                                                      v.span.endByte <=
                                                          d.span.endByte,
                                                )
                                                .firstOrNull
                                                ?.methodName;
                                      }
                                      final title =
                                          v.ownerId == 'global'
                                              ? (disambig != null
                                                  ? '$disambig.${v.paramName}'
                                                  : v.paramName)
                                              : (disambig != null
                                                  ? '${v.ownerId}.$disambig.${v.paramName}'
                                                  : '${v.ownerId}.${v.paramName}');
                                      final baseW =
                                          InCodeValueCard.computeBaseCardWidth(
                                            valueLens: v,
                                            displayTitle: title,
                                            compact: isCompact,
                                            isTabletViewport: isTablet,
                                            isNarrowSplitWithRightDock:
                                                isNarrowRightDock,
                                          );
                                      return (!isCompact &&
                                              controller.remoteActiveSlidies[v
                                                      .paramName] !=
                                                  null)
                                          ? (baseW + 52.0).clamp(192.0, 236.0)
                                          : baseW;
                                    }

                                    final hasLongDesktopTitles = indexed
                                        .take(6)
                                        .any(
                                          ((int, InCodeValueLens) e) =>
                                              '${e.$2.ownerId}.${e.$2.paramName}'
                                                  .length >
                                              14,
                                        );
                                    final List<(int, InCodeValueLens)>
                                    visibleIndexed = indexed;
                                    final overrideWidths = <double>[];
                                    if (stripBox.maxWidth.isFinite &&
                                        stripBox.maxWidth > 0.0 &&
                                        visibleIndexed.isNotEmpty) {
                                      final naturalWidths = <double>[];
                                      double totalNaturalW = 0.0;
                                      for (
                                        int idx = 0;
                                        idx < visibleIndexed.length;
                                        idx++
                                      ) {
                                        final cardW = cardNaturalWidth(
                                          visibleIndexed[idx].$2,
                                        );
                                        naturalWidths.add(cardW);
                                        totalNaturalW +=
                                            idx == 0 ? cardW : cardW + 4.5;
                                      }
                                      if (totalNaturalW > stripBox.maxWidth) {
                                        double usedW = 0.0;
                                        int fitCount = 0;
                                        final fitCap =
                                            isCompact
                                                ? visibleIndexed.length
                                                : (stripBox.maxWidth < 760.0
                                                    ? 4
                                                    : (stripBox.maxWidth <=
                                                            desktopSixCardMaxStripWidth
                                                        ? ((stripBox.maxWidth <
                                                                    1080.0 ||
                                                                hasLongDesktopTitles)
                                                            ? 5
                                                            : 6)
                                                        : visibleIndexed
                                                            .length));
                                        for (final double cardW
                                            in naturalWidths) {
                                          final stride =
                                              fitCount == 0
                                                  ? cardW
                                                  : cardW + 4.5;
                                          if (fitCount == 0 ||
                                              (fitCount < fitCap &&
                                                  usedW + stride <=
                                                      stripBox.maxWidth)) {
                                            usedW += stride;
                                            fitCount++;
                                          } else {
                                            break;
                                          }
                                        }
                                        if (fitCount >= 1 &&
                                            fitCount <= naturalWidths.length) {
                                          if (fitCount == 1 &&
                                              naturalWidths.first >
                                                  stripBox.maxWidth) {
                                            overrideWidths.add(
                                              math.max(
                                                isCompact ? 96.0 : 120.0,
                                                stripBox.maxWidth,
                                              ),
                                            );
                                          } else if (usedW <=
                                              stripBox.maxWidth) {
                                            final rem =
                                                stripBox.maxWidth - usedW;
                                            final addEach =
                                                (rem / fitCount)
                                                    .floorToDouble();
                                            double assignedSum = 0.0;
                                            for (int k = 0; k < fitCount; k++) {
                                              if (k < fitCount - 1) {
                                                final w =
                                                    naturalWidths[k] + addEach;
                                                overrideWidths.add(w);
                                                assignedSum += w + 4.5;
                                              } else {
                                                overrideWidths.add(
                                                  stripBox.maxWidth -
                                                      assignedSum,
                                                );
                                              }
                                            }
                                          }
                                        }
                                      }
                                    }
                                    return ShaderMask(
                                      shaderCallback:
                                          (Rect bounds) => const LinearGradient(
                                            begin: Alignment.centerLeft,
                                            end: Alignment.centerRight,
                                            colors: <Color>[
                                              Colors.white,
                                              Colors.white,
                                              Colors.transparent,
                                            ],
                                            stops: <double>[0.0, 0.94, 1.0],
                                          ).createShader(bounds),
                                      blendMode: BlendMode.dstIn,
                                      child: _HorizontalWheelScroller(
                                        requireShiftForVerticalWheel: false,
                                        builder:
                                            (
                                              BuildContext context,
                                              ScrollController scrollController,
                                            ) => ListView.separated(
                                              key: ValueKey<String>(
                                                'ribbon_${controller.activeTrackFile}_${selectedOwner ?? "none"}',
                                              ),
                                              controller: scrollController,
                                              scrollDirection: Axis.horizontal,
                                              padding: const EdgeInsets.only(
                                                right: 14.0,
                                              ),
                                              scrollCacheExtent:
                                                  const ScrollCacheExtent.pixels(
                                                    800.0,
                                                  ),
                                              itemCount: visibleIndexed.length,
                                              separatorBuilder:
                                                  (_, _) => const SizedBox(
                                                    width: 4.5,
                                                  ),
                                              itemBuilder: (
                                                BuildContext context,
                                                int i,
                                              ) {
                                                final entry = visibleIndexed[i];
                                                return _InCodeValueCard(
                                                  index:
                                                      entry.$1 >= 0
                                                          ? entry.$1
                                                          : i,
                                                  valueLens: entry.$2,
                                                  controller: controller,
                                                  compact: isCompact,
                                                  overrideWidth:
                                                      i < overrideWidths.length
                                                          ? overrideWidths[i]
                                                          : null,
                                                );
                                              },
                                            ),
                                      ),
                                    );
                                  },
                                ),
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
    );
  }

  static const double _kMacroPillGap = 4.5;
  static const double _kMacroParamStripGap = 8.0;
  static const double _kRibbonHorizontalPad = 12.0;
  static const double _kCompletionsToggleWidth = 32.0;
  static const double _kFilterToggleWidth = 32.5;
  static const double _kCompactTitleBadgeWidth = 46.5;
  static const double _kDesktopTitleBadgeWidth = 114.5;
  static const double _kCompactMinParamStripWidth = 156.0;
  static const double _kDesktopMinParamStripWidth = 210.0;
  static const double _kCompactMaxMacroBudget = 280.0;
  static const double _kDesktopMinMacroBudget = 460.0;
  static const double _kDesktopMacroBudgetRatio = 0.48;
  static const double _kFallbackMinMacroWidth = 116.0;
  static const double _kFallbackParamReserveWidth = 140.0;
  static const double _kSnapBudgetEpsilon = 0.5;

  List<Widget> _buildWholePillMacroStripSection({
    required List<(int, InCodeValueLens)> indexed,
    required double effectiveRibbonWidth,
    required bool isCompact,
    required bool hasCompletionsToggle,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
  }) {
    final List<InCodeValueLens> macroLenses = <InCodeValueLens>[
      for (final (int _, InCodeValueLens v) in indexed)
        if (isMacroDeclarationValue(v)) v,
    ];
    if (macroLenses.isEmpty) return const <Widget>[];

    final double leftChromeW =
        _kRibbonHorizontalPad +
        (hasCompletionsToggle ? _kCompletionsToggleWidth : 0.0) +
        _kFilterToggleWidth +
        (isCompact ? _kCompactTitleBadgeWidth : _kDesktopTitleBadgeWidth);
    final double minParamStripW =
        isCompact ? _kCompactMinParamStripWidth : _kDesktopMinParamStripWidth;
    final double maxByRemaining = math.max(
      0.0,
      effectiveRibbonWidth -
          leftChromeW -
          minParamStripW -
          _kMacroParamStripGap,
    );
    final double rawMacroBudget =
        isCompact
            ? math.min(_kCompactMaxMacroBudget, maxByRemaining)
            : math.min(
              math.max(
                _kDesktopMinMacroBudget,
                effectiveRibbonWidth * _kDesktopMacroBudgetRatio,
              ),
              maxByRemaining,
            );

    final List<double> pillWidths = <double>[
      for (final InCodeValueLens macroLens in macroLenses)
        _RibbonInlineMacroScrubberPill.measureWidth(
          macroLens.paramName,
          compact: isCompact,
        ),
    ];

    double snappedMacroW = 0.0;
    int fitCount = 0;
    for (int i = 0; i < pillWidths.length; i++) {
      final double candidateW =
          snappedMacroW + (i == 0 ? 0.0 : _kMacroPillGap) + pillWidths[i];
      if (candidateW <= rawMacroBudget + _kSnapBudgetEpsilon) {
        snappedMacroW = candidateW;
        fitCount = i + 1;
      } else {
        break;
      }
    }
    if (fitCount == 0) {
      snappedMacroW = math.min(
        pillWidths.first,
        math.max(
          _kFallbackMinMacroWidth,
          effectiveRibbonWidth -
              leftChromeW -
              _kFallbackParamReserveWidth -
              _kMacroParamStripGap,
        ),
      );
    }

    return <Widget>[
      _WholePillMacroScrubberStrip(
        width: snappedMacroW,
        pillGap: _kMacroPillGap,
        macroLenses: macroLenses,
        pillWidths: pillWidths,
        controller: controller,
        studioTheme: studioTheme,
        isLightMode: isLightMode,
        activeCyan: activeCyan,
        compact: isCompact,
      ),
      const SizedBox(width: _kMacroParamStripGap),
    ];
  }
}

class _HorizontalWheelScroller extends StatefulWidget {
  const _HorizontalWheelScroller({
    required this.builder,
    required this.requireShiftForVerticalWheel,
    this.controller,
  });

  final Widget Function(BuildContext context, ScrollController controller)
  builder;
  final bool requireShiftForVerticalWheel;
  final ScrollController? controller;

  @override
  State<_HorizontalWheelScroller> createState() =>
      _HorizontalWheelScrollerState();
}

class _HorizontalWheelScrollerState extends State<_HorizontalWheelScroller> {
  ScrollController? _ownedController;

  ScrollController get _scrollController =>
      widget.controller ?? (_ownedController ??= ScrollController());

  @override
  void dispose() {
    _ownedController?.dispose();
    super.dispose();
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || !_scrollController.hasClients) return;
    final dx = event.scrollDelta.dx;
    final dy = event.scrollDelta.dy;
    final double delta;
    if (dx.abs() > 0.1) {
      delta = dx;
    } else if (!widget.requireShiftForVerticalWheel ||
        HardwareKeyboard.instance.isShiftPressed) {
      delta = dy;
    } else {
      return;
    }
    final pos = _scrollController.position;
    if (pos.maxScrollExtent <= 0.0) return;
    final target = (pos.pixels + delta).clamp(
      pos.minScrollExtent,
      pos.maxScrollExtent,
    );
    _scrollController.jumpTo(target);
  }

  @override
  Widget build(BuildContext context) => Listener(
    onPointerSignal: _handlePointerSignal,
    child: widget.builder(context, _scrollController),
  );
}
