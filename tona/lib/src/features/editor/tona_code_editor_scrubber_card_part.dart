part of 'tona_code_editor_panel.dart';

typedef _InCodeValueCard = InCodeValueCard;

class InCodeValueCard extends StatefulWidget {
  const InCodeValueCard({
    required this.index,
    required this.valueLens,
    required this.controller,
    this.compact = false,
    this.overrideWidth,
    super.key,
  });

  final int index;
  final InCodeValueLens valueLens;
  final TonaStudioController controller;
  final bool compact;
  final double? overrideWidth;

  static double computeBaseCardWidth({
    required InCodeValueLens valueLens,
    required String displayTitle,
    required bool compact,
    required bool isTabletViewport,
    required bool isNarrowSplitWithRightDock,
  }) => _InCodeValueCardState.computeBaseCardWidth(
    valueLens: valueLens,
    displayTitle: displayTitle,
    compact: compact,
    isTabletViewport: isTabletViewport,
    isNarrowSplitWithRightDock: isNarrowSplitWithRightDock,
  );

  @override
  State<InCodeValueCard> createState() => _InCodeValueCardState();
}

class _InCodeValueCardState extends State<InCodeValueCard> {
  double? _dragValue;

  @override
  void didUpdateWidget(covariant InCodeValueCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.valueLens.ownerId != widget.valueLens.ownerId ||
        oldWidget.valueLens.paramName != widget.valueLens.paramName ||
        oldWidget.valueLens.numericValue != widget.valueLens.numericValue) {
      _dragValue = null;
    }
  }

  static String _stripTrailingDot(String numText) {
    var out = numText;
    while (out.endsWith('.')) {
      out = out.substring(0, out.length - 1);
    }
    return out;
  }

  static String formatCleanNumericWithUnit(String numText, String? rawUnit) {
    final cleanNum = _stripTrailingDot(numText);
    final cleanUnit =
        rawUnit == null
            ? ''
            : (rawUnit.startsWith('.') ? rawUnit.substring(1) : rawUnit);
    return '$cleanNum$cleanUnit';
  }

  static double computeBaseCardWidth({
    required InCodeValueLens valueLens,
    required String displayTitle,
    required bool compact,
    required bool isTabletViewport,
    required bool isNarrowSplitWithRightDock,
  }) {
    if (compact) {
      if (valueLens.kind == InCodeTokenKind.symbolTag &&
          valueLens.tagValue.length >= 8) {
        return (148.0 + (valueLens.tagValue.length - 6) * 5.5).clamp(
          148.0,
          178.0,
        );
      }
      return 148.0;
    }
    if (valueLens.kind == InCodeTokenKind.symbolTag &&
        (valueLens.paramName == 'waveform' || valueLens.paramName == 'wave')) {
      return displayTitle.length > 15
          ? (212.0 + (displayTitle.length - 15) * 6.5).clamp(212.0, 248.0)
          : 212.0;
    }
    if (valueLens.kind == InCodeTokenKind.symbolTag &&
        valueLens.paramName == 'scale') {
      return isNarrowSplitWithRightDock
          ? 194.0
          : (isTabletViewport ? 168.0 : 172.0);
    }
    if (valueLens.kind == InCodeTokenKind.symbolTag) {
      final headerW =
          (displayTitle.length + valueLens.displayValue.length) * 6.2 + 34.0;
      final activeTagW = (valueLens.tagValue.length + 1) * 6.2 + 104.0;
      final minW = isTabletViewport ? 182.0 : 196.0;
      return math.max(headerW, activeTagW).clamp(minW, 236.0);
    }
    if (valueLens.kind == InCodeTokenKind.noteChord &&
        displayTitle.length <= 8) {
      return isNarrowSplitWithRightDock
          ? 156.0
          : (isTabletViewport ? 128.0 : 132.0);
    }
    final minHeaderFitW =
        (displayTitle.length + valueLens.displayValue.length) * 6.2 + 44.0;
    if (displayTitle.length <= 8) {
      final base =
          isNarrowSplitWithRightDock
              ? 166.0
              : (isTabletViewport ? 136.0 : 142.0);
      return math.max(base, minHeaderFitW).clamp(136.0, 236.0);
    }
    if (displayTitle.length > 10) {
      return math
          .max(176.0 + (displayTitle.length - 10) * 6.0, minHeaderFitW)
          .clamp(176.0, 288.0);
    }
    return math.max(158.0, minHeaderFitW).clamp(158.0, 244.0);
  }

  static String formatInCodeDragReadout(
    InCodeValueLens valueLens,
    double dragVal,
  ) {
    final cleanUnit = (valueLens.unit ?? '').replaceFirst('.', '');
    final parsedUnit = TonaUnit.parse(valueLens.unit);
    if (parsedUnit == TonaUnit.khz &&
        (valueLens.maxVal > TonaUnit.hzMinMaxBoundForKhzHeuristic ||
            dragVal >= TonaUnit.hzMinMaxBoundForKhzHeuristic)) {
      return formatCleanNumericWithUnit(
        (dragVal * TonaUnit.hzToKhzScale).toStringAsFixed(2),
        cleanUnit.isEmpty ? TonaUnit.khz.suffix : cleanUnit,
      );
    }
    if (parsedUnit == TonaUnit.hz &&
        dragVal >= TonaUnit.hzToKhzThreshold &&
        valueLens.displayValue.toLowerCase().contains(TonaUnit.khz.suffix)) {
      return '${(dragVal * TonaUnit.hzToKhzScale).toStringAsFixed(2)}${TonaUnit.khz.suffix}';
    }
    return formatCleanNumericWithUnit(
      dragVal.toStringAsFixed(valueLens.stepVal >= 1.0 ? 0 : 2),
      cleanUnit,
    );
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext ctx, Widget? _) => _buildCardContent(ctx),
    );
  }

  Widget _buildCardContent(BuildContext context) {
    final valueLens = widget.valueLens;
    final controller = widget.controller;
    final index = widget.index;
    final isTagOrNote =
        valueLens.kind == InCodeTokenKind.symbolTag ||
        valueLens.kind == InCodeTokenKind.noteChord;
    final remoteSlidie = controller.remoteActiveSlidies[valueLens.paramName];
    final currentNum = (remoteSlidie?.value ??
            valueLens.numericValue ??
            valueLens.defaultVal)
        .clamp(valueLens.minVal, valueLens.maxVal);
    final effectiveVal = (_dragValue ?? currentNum).clamp(
      valueLens.minVal,
      valueLens.maxVal > valueLens.minVal
          ? valueLens.maxVal
          : valueLens.minVal + 1.0,
    );
    final StudioThemeData studioTheme = StudioThemeScope.resolveEffective(
      context,
      explicit: _resolveCodeEditorTheme(context, controller),
    );
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final rawAccentColor =
        remoteSlidie != null
            ? remoteSlidie.peerColor
            : (valueLens.ownerId == 'sub'
                ? AppConstants.accentTeal
                : valueLens.ownerId == 'lead'
                ? AppConstants.accentCyan
                : valueLens.ownerId == 'chorus'
                ? AppConstants.accentLavender
                : AppConstants.accentAmber);
    final activeAccentColor =
        (isLightMode && rawAccentColor.computeLuminance() > 0.30)
            ? Color.lerp(rawAccentColor, const Color(0xFF0F172A), 0.50)!
            : rawAccentColor;
    final bool isActivelyDragging = _dragValue != null || remoteSlidie != null;
    final Color effectiveDotColor =
        isActivelyDragging ? activeAccentColor : studioTheme.mutedText;
    final Color effectiveReadoutColor =
        isActivelyDragging ? activeAccentColor : studioTheme.primaryText;
    final Color effectiveSliderColor =
        isActivelyDragging ? activeAccentColor : studioTheme.secondaryText;
    final hasDuplicateParamOnOwner =
        valueLens.ownerId != 'global' &&
        controller.lens.inCodeValues
                .where(
                  (InCodeValueLens v) =>
                      v.ownerId == valueLens.ownerId &&
                      v.paramName == valueLens.paramName,
                )
                .length >
            1;
    String? disambiguatedMethod;
    if (hasDuplicateParamOnOwner) {
      final chain =
          controller.lens.deviceChains
              .where(
                (TrackDeviceChainLens c) => c.trackName == valueLens.ownerId,
              )
              .firstOrNull;
      final matchedDev =
          chain?.devices
              .where(
                (ChainedDeviceLens d) =>
                    valueLens.span.startByte >= d.span.startByte &&
                    valueLens.span.endByte <= d.span.endByte,
              )
              .firstOrNull;
      disambiguatedMethod = matchedDev?.methodName;
    }
    final compactOwner =
        valueLens.ownerId.length > 7
            ? valueLens.ownerId.substring(0, 6)
            : valueLens.ownerId;
    final displayTitle =
        valueLens.ownerId == 'global'
            ? (disambiguatedMethod != null
                ? '$disambiguatedMethod.${valueLens.paramName}'
                : valueLens.paramName)
            : (widget.compact
                ? '$compactOwner.${valueLens.paramName}'
                : (disambiguatedMethod != null
                    ? '${valueLens.ownerId}.$disambiguatedMethod.${valueLens.paramName}'
                    : '${valueLens.ownerId}.${valueLens.paramName}'));
    final displayReadout =
        remoteSlidie != null
            ? formatCleanNumericWithUnit(
              remoteSlidie.value.toStringAsFixed(1),
              remoteSlidie.unit,
            )
            : (_dragValue != null
                ? formatInCodeDragReadout(valueLens, _dragValue!)
                : valueLens.displayValue);

    final activeTag = valueLens.tagValue;
    final activeIdx = valueLens.allowedTags.indexWhere(
      (String t) => (t.startsWith('#') ? t.substring(1) : t) == activeTag,
    );
    final rawDisplayTags =
        (activeTag.isNotEmpty && (activeIdx < 0 || activeIdx >= 3))
            ? <String>[
              valueLens.kind == InCodeTokenKind.noteChord
                  ? activeTag
                  : '#$activeTag',
              for (final String t in valueLens.allowedTags)
                if ((t.startsWith('#') ? t.substring(1) : t) != activeTag) t,
            ]
            : valueLens.allowedTags;
    final isFixedTagSet =
        valueLens.kind == InCodeTokenKind.symbolTag &&
        (valueLens.paramName == 'scale' ||
            valueLens.paramName == 'waveform' ||
            valueLens.paramName == 'wave');
    final isWaveformParam =
        valueLens.paramName == 'waveform' || valueLens.paramName == 'wave';
    final maxTagCount =
        isWaveformParam
            ? 4
            : (widget.compact
                ? (activeTag.length >= 8 ? 2 : 3)
                : (valueLens.paramName == 'scale' ? 3 : 4));
    final displayTags =
        ((valueLens.kind == InCodeTokenKind.symbolTag ||
                    valueLens.kind == InCodeTokenKind.noteChord) &&
                rawDisplayTags.length > maxTagCount)
            ? rawDisplayTags.take(maxTagCount).toList(growable: false)
            : rawDisplayTags;
    final screenW = MediaQuery.sizeOf(context).width;
    final isTabletViewport = screenW < 1000.0;
    final isNarrowSplitWithRightDock =
        screenW >= 1000.0 &&
        !controller.dockingEngine.isRightCollapsed &&
        controller.codeDrawerVisible;
    final baseCardWidth = computeBaseCardWidth(
      valueLens: valueLens,
      displayTitle: displayTitle,
      compact: widget.compact,
      isTabletViewport: isTabletViewport,
      isNarrowSplitWithRightDock: isNarrowSplitWithRightDock,
    );
    final cardWidth =
        widget.overrideWidth ??
        (remoteSlidie != null
            ? (baseCardWidth + 52.0).clamp(192.0, 236.0)
            : baseCardWidth);

    final Widget titleBadge = Container(
      key: Key(
        'in_code_value_title_badge_${valueLens.ownerId}_${valueLens.paramName}_$index',
      ),
      height: 16.0,
      padding: const EdgeInsets.symmetric(horizontal: 4.5),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Container(
              width: 5.0,
              height: 5.0,
              margin: const EdgeInsets.only(right: 4.0),
              decoration: BoxDecoration(
                color: effectiveDotColor,
                shape: BoxShape.circle,
              ),
            ),
            Flexible(
              child: Text(
                displayTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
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
          ],
        ),
      ),
    );
    final Widget readoutBadge = Container(
      key: Key(
        'in_code_value_readout_badge_${valueLens.ownerId}_${valueLens.paramName}_$index',
      ),
      height: 16.0,
      padding: const EdgeInsets.symmetric(horizontal: 4.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          displayReadout,
          maxLines: 1,
          softWrap: false,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            color: effectiveReadoutColor,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    );
    void resetToDefaultValue() {
      if (isTagOrNote) {
        if (valueLens.allowedTags.isNotEmpty) {
          final firstRaw = valueLens.allowedTags.first;
          final cleanDefaultTag =
              firstRaw.startsWith('#') ? firstRaw.substring(1) : firstRaw;
          controller.selectInCodeTag(valueLens, cleanDefaultTag);
        }
        return;
      }
      setState(() => _dragValue = null);
      controller.scrubInCodeValue(valueLens, valueLens.defaultVal);
    }

    return RepaintBoundary(
      child: Container(
        key: Key(
          'in_code_value_card_${valueLens.ownerId}_${valueLens.paramName}_$index',
        ),
        width: cardWidth,
        padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 2.0),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            Row(
              children: <Widget>[
                Expanded(
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: resetToDefaultValue,
                      child: titleBadge,
                    ),
                  ),
                ),
                const SizedBox(width: 4.0),
                if (remoteSlidie != null) ...<Widget>[
                  ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 64.0),
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: resetToDefaultValue,
                      child: Container(
                        key: Key('remote_slider_badge_${valueLens.paramName}'),
                        height: 16.0,
                        padding: const EdgeInsets.symmetric(horizontal: 3.0),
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
                            remoteSlidie.displayName.split(' (').first,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              color:
                                  (isLightMode &&
                                          remoteSlidie.peerColor
                                                  .computeLuminance() >
                                              0.35)
                                      ? Color.lerp(
                                        remoteSlidie.peerColor,
                                        const Color(0xFF0F172A),
                                        0.42,
                                      )!
                                      : remoteSlidie.peerColor,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 3.0),
                ],
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: resetToDefaultValue,
                  child: readoutBadge,
                ),
              ],
            ),
            if (isTagOrNote && displayTags.isNotEmpty)
              SizedBox(
                height: 18.0,
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints tagBox) {
                    final hPad =
                        valueLens.kind == InCodeTokenKind.symbolTag
                            ? ((valueLens.paramName == 'waveform' ||
                                    valueLens.paramName == 'wave')
                                ? 3.5
                                : 4.0)
                            : 4.5;
                    double estimatePillW(String rawCandidate) {
                      final clean =
                          rawCandidate.startsWith('#')
                              ? rawCandidate.substring(1)
                              : rawCandidate;
                      final lbl =
                          valueLens.kind == InCodeTokenKind.noteChord
                              ? clean
                              : '#$clean';
                      return math.max(30.0, lbl.length * 6.2 + hPad * 2 + 2.0);
                    }

                    Widget buildTagChip(String rawCandidate) {
                      final cleanCandidate =
                          rawCandidate.startsWith('#')
                              ? rawCandidate.substring(1)
                              : rawCandidate;
                      final selected = cleanCandidate == valueLens.tagValue;
                      final displayLabel =
                          valueLens.kind == InCodeTokenKind.noteChord
                              ? cleanCandidate
                              : '#$cleanCandidate';
                      return TonaZeroLatencyTap.ink(
                        gestureKey: Key(
                          'tag_pill_${valueLens.paramName}_$cleanCandidate',
                        ),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap:
                            () => controller.selectInCodeTag(
                              valueLens,
                              cleanCandidate,
                            ),
                        onDoubleTap: resetToDefaultValue,
                        child: Container(
                          key: Key(
                            'tag_pill_badge_${valueLens.paramName}_$cleanCandidate',
                          ),
                          height: 16.0,
                          constraints: const BoxConstraints(minWidth: 30.0),
                          padding: EdgeInsets.symmetric(horizontal: hPad),
                          decoration: BoxDecoration(
                            color:
                                selected
                                    ? (remoteSlidie != null
                                        ? activeAccentColor.withValues(
                                          alpha: 0.18,
                                        )
                                        : studioTheme.card)
                                    : studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border:
                                selected
                                    ? Border.all(
                                      color:
                                          remoteSlidie != null
                                              ? activeAccentColor.withValues(
                                                alpha: 0.75,
                                              )
                                              : studioTheme.secondaryText
                                                  .withValues(alpha: 0.55),
                                      width: 0.8,
                                    )
                                    : null,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              displayLabel,
                              maxLines: 1,
                              softWrap: false,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                color:
                                    selected
                                        ? (remoteSlidie != null
                                            ? activeAccentColor
                                            : studioTheme.primaryText)
                                        : studioTheme.secondaryText,
                                fontWeight:
                                    selected
                                        ? FontWeight.w700
                                        : FontWeight.w400,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      );
                    }

                    if (isFixedTagSet || !tagBox.maxWidth.isFinite) {
                      return HorizontalEdgeFadeMask(
                        fadeStartStop: 0.86,
                        child: ListView.separated(
                          scrollDirection: Axis.horizontal,
                          itemCount: displayTags.length,
                          separatorBuilder:
                              (_, _) => const SizedBox(width: 3.0),
                          itemBuilder:
                              (_, int tagIdx) =>
                                  buildTagChip(displayTags[tagIdx]),
                        ),
                      );
                    }

                    final availW = tagBox.maxWidth;
                    List<String> ordered = displayTags;
                    List<String> packFitting(List<String> src, double budget) {
                      final out = <String>[];
                      double used = 0.0;
                      for (final raw in src) {
                        final w = estimatePillW(raw);
                        final stride = out.isEmpty ? w : w + 3.0;
                        if (out.isEmpty || used + stride <= budget) {
                          out.add(raw);
                          used += stride;
                        } else {
                          break;
                        }
                      }
                      return out;
                    }

                    var fitted = packFitting(ordered, availW);
                    if (fitted.length < ordered.length) {
                      fitted = packFitting(
                        ordered,
                        math.max(32.0, availW - 23.0),
                      );
                    }
                    final activeClean = activeTag;
                    final activeVisible = fitted.any(
                      (String r) =>
                          (r.startsWith('#') ? r.substring(1) : r) ==
                          activeClean,
                    );
                    if (activeClean.isNotEmpty && !activeVisible) {
                      final activeRaw =
                          valueLens.kind == InCodeTokenKind.noteChord
                              ? activeClean
                              : '#$activeClean';
                      ordered = <String>[
                        activeRaw,
                        for (final String r in ordered)
                          if ((r.startsWith('#') ? r.substring(1) : r) !=
                              activeClean)
                            r,
                      ];
                      fitted = packFitting(
                        ordered,
                        math.max(32.0, availW - 23.0),
                      );
                    }
                    final hasMore = fitted.length < ordered.length;
                    return Row(
                      children: <Widget>[
                        Expanded(
                          child: SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                for (
                                  int ti = 0;
                                  ti < fitted.length;
                                  ti++
                                ) ...<Widget>[
                                  if (ti > 0) const SizedBox(width: 3.0),
                                  buildTagChip(fitted[ti]),
                                ],
                              ],
                            ),
                          ),
                        ),
                        if (hasMore) ...<Widget>[
                          const SizedBox(width: 3.0),
                          PopupMenuButton<String>(
                            key: Key(
                              'tag_pill_overflow_menu_${valueLens.paramName}_$index',
                            ),
                            tooltip: 'All ${valueLens.paramName} tags',
                            padding: EdgeInsets.zero,
                            constraints: const BoxConstraints(minWidth: 120.0),
                            color: studioTheme.card,
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(5.0),
                              side: BorderSide(
                                color: studioTheme.divider,
                                width: 0.8,
                              ),
                            ),
                            onSelected:
                                (String clean) => controller.selectInCodeTag(
                                  valueLens,
                                  clean,
                                ),
                            itemBuilder:
                                (BuildContext _) => <PopupMenuEntry<String>>[
                                  for (final String raw in ordered)
                                    PopupMenuItem<String>(
                                      height: 26.0,
                                      value:
                                          raw.startsWith('#')
                                              ? raw.substring(1)
                                              : raw,
                                      child: Text(
                                        valueLens.kind ==
                                                InCodeTokenKind.noteChord
                                            ? (raw.startsWith('#')
                                                ? raw.substring(1)
                                                : raw)
                                            : (raw.startsWith('#')
                                                ? raw
                                                : '#$raw'),
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: studioTheme.primaryText,
                                        ),
                                      ),
                                    ),
                                ],
                            child: Container(
                              width: 19.0,
                              height: 16.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: TonaSvgIcon(
                                TonaIcon.chevronDown,
                                size: 9.0,
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ],
                      ],
                    );
                  },
                ),
              )
            else
              Builder(
                builder: (BuildContext context) {
                  final safeMax =
                      valueLens.maxVal > valueLens.minVal
                          ? valueLens.maxVal
                          : valueLens.minVal + 1.0;
                  final parsedUnit = TonaUnit.parse(valueLens.unit);
                  final pLower = valueLens.paramName.toLowerCase();
                  final isLogHz =
                      (parsedUnit.isFrequency ||
                          pLower.contains('cutoff') ||
                          pLower.contains('freq')) &&
                      valueLens.minVal >= 10.0 &&
                      safeMax / valueLens.minVal >= 10.0;
                  double toNorm(double val) => (math.log(
                            val.clamp(valueLens.minVal, safeMax) /
                                valueLens.minVal,
                          ) /
                          math.log(safeMax / valueLens.minVal))
                      .clamp(0.0, 1.0);
                  double fromNorm(double norm) => (valueLens.minVal *
                          math.pow(
                            safeMax / valueLens.minVal,
                            norm.clamp(0.0, 1.0),
                          ))
                      .toDouble()
                      .clamp(valueLens.minVal, safeMax);
                  return ClipRect(
                    child: SizedBox(
                      height: 18.0,
                      child: Row(
                        children: <Widget>[
                          _StepNudgeButton(
                            key: Key(
                              'scrub_minus_${valueLens.ownerId}_${valueLens.paramName}_$index',
                            ),
                            label: '-',
                            studioTheme: studioTheme,
                            onTap: () {
                              if (isLogHz) {
                                controller.scrubInCodeValue(
                                  valueLens,
                                  fromNorm(toNorm(currentNum) - 0.05),
                                );
                              } else {
                                final span =
                                    (valueLens.maxVal - valueLens.minVal) *
                                    0.05;
                                controller.scrubInCodeValue(
                                  valueLens,
                                  currentNum -
                                      (span > 0 ? span : valueLens.stepVal),
                                );
                              }
                            },
                          ),
                          Expanded(
                            child: SliderTheme(
                              data: SliderTheme.of(context).copyWith(
                                trackHeight: 2.5,
                                thumbShape: const RoundSliderThumbShape(
                                  enabledThumbRadius: 4.0,
                                ),
                                overlayShape: SliderComponentShape.noOverlay,
                                activeTrackColor: effectiveSliderColor,
                                inactiveTrackColor: studioTheme.divider,
                                thumbColor: effectiveSliderColor,
                              ),
                              child: Slider(
                                key: Key(
                                  'scrub_slider_${valueLens.ownerId}_${valueLens.paramName}_$index',
                                ),
                                value:
                                    isLogHz
                                        ? toNorm(effectiveVal)
                                        : effectiveVal,
                                min: isLogHz ? 0.0 : valueLens.minVal,
                                max: isLogHz ? 1.0 : safeMax,
                                onChanged: (double updated) {
                                  final realVal =
                                      isLogHz ? fromNorm(updated) : updated;
                                  setState(() => _dragValue = realVal);
                                  controller.scrubInCodeValueLive(
                                    valueLens,
                                    realVal,
                                  );
                                },
                                onChangeEnd: (double committed) {
                                  final realVal =
                                      isLogHz ? fromNorm(committed) : committed;
                                  setState(() => _dragValue = null);
                                  controller.scrubInCodeValue(
                                    valueLens,
                                    realVal,
                                  );
                                },
                              ),
                            ),
                          ),
                          _StepNudgeButton(
                            key: Key(
                              'scrub_plus_${valueLens.ownerId}_${valueLens.paramName}_$index',
                            ),
                            label: '+',
                            studioTheme: studioTheme,
                            onTap: () {
                              if (isLogHz) {
                                controller.scrubInCodeValue(
                                  valueLens,
                                  fromNorm(toNorm(currentNum) + 0.05),
                                );
                              } else {
                                final span =
                                    (valueLens.maxVal - valueLens.minVal) *
                                    0.05;
                                controller.scrubInCodeValue(
                                  valueLens,
                                  currentNum +
                                      (span > 0 ? span : valueLens.stepVal),
                                );
                              }
                            },
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
          ],
        ),
      ),
    );
  }
}

class _StepNudgeButton extends StatelessWidget {
  const _StepNudgeButton({
    required this.label,
    required this.studioTheme,
    required this.onTap,
    super.key,
  });
  final String label;
  final StudioThemeData studioTheme;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          mouseCursor: SystemMouseCursors.click,
          onTap: onTap,
          borderRadius: BorderRadius.circular(5.0),
          hoverColor: ((studioTheme.mode == StudioThemeMode.abletonLight ||
                      studioTheme.background.computeLuminance() > 0.45)
                  ? const Color(0xFF0369A1)
                  : AppConstants.accentCyan)
              .withValues(alpha: 0.15),
          child: Container(
            width: 18.0,
            height: 18.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: TonaSvgIcon(
              label == '-' ? TonaIcon.remove : TonaIcon.add,
              size: 10.0,
              color: studioTheme.primaryText,
            ),
          ),
        ),
      ),
    );
  }
}
