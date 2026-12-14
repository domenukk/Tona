part of 'tona_code_editor_panel.dart';

class _WholePillMacroScrubberStrip extends StatefulWidget {
  const _WholePillMacroScrubberStrip({
    required this.width,
    required this.pillGap,
    required this.macroLenses,
    required this.pillWidths,
    required this.controller,
    required this.studioTheme,
    required this.isLightMode,
    required this.activeCyan,
    required this.compact,
  });

  final double width;
  final double pillGap;
  final List<InCodeValueLens> macroLenses;
  final List<double> pillWidths;
  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final Color activeCyan;
  final bool compact;

  static const double _kScrollFadeThresholdPx = 0.5;
  static const List<double> _kEdgeFadeStops = <double>[0.0, 0.06, 0.94, 1.0];

  @override
  State<_WholePillMacroScrubberStrip> createState() =>
      _WholePillMacroScrubberStripState();
}

class _WholePillMacroScrubberStripState
    extends State<_WholePillMacroScrubberStrip> {
  final ScrollController _scrollController = ScrollController();
  bool _fadeLeft = false;
  bool _fadeRight = false;

  @override
  void initState() {
    super.initState();
    _scrollController.addListener(_onScrollChanged);
  }

  @override
  void dispose() {
    _scrollController.removeListener(_onScrollChanged);
    _scrollController.dispose();
    super.dispose();
  }

  void _onScrollChanged() {
    if (!_scrollController.hasClients) return;
    final pos = _scrollController.position;
    const threshold = _WholePillMacroScrubberStrip._kScrollFadeThresholdPx;
    final nextLeft = pos.pixels > threshold;
    final nextRight =
        pos.pixels > threshold &&
        (pos.maxScrollExtent - pos.pixels) > threshold;
    if (nextLeft != _fadeLeft || nextRight != _fadeRight) {
      setState(() {
        _fadeLeft = nextLeft;
        _fadeRight = nextRight;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    Widget content = ClipRect(
      child: _HorizontalWheelScroller(
        controller: _scrollController,
        requireShiftForVerticalWheel: true,
        builder:
            (BuildContext context, ScrollController scrollController) =>
                SingleChildScrollView(
                  controller: scrollController,
                  scrollDirection: Axis.horizontal,
                  clipBehavior: Clip.hardEdge,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      for (
                        int i = 0;
                        i < widget.macroLenses.length;
                        i++
                      ) ...<Widget>[
                        if (i > 0) SizedBox(width: widget.pillGap),
                        Center(
                          child: _RibbonInlineMacroScrubberPill(
                            valueLens: widget.macroLenses[i],
                            controller: widget.controller,
                            studioTheme: widget.studioTheme,
                            isLightMode: widget.isLightMode,
                            activeCyan: widget.activeCyan,
                            compact: widget.compact,
                            fixedWidth: widget.pillWidths[i],
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
      ),
    );
    if (_fadeLeft || _fadeRight) {
      content = ShaderMask(
        blendMode: BlendMode.dstIn,
        shaderCallback:
            (Rect bounds) => LinearGradient(
              begin: Alignment.centerLeft,
              end: Alignment.centerRight,
              colors: <Color>[
                _fadeLeft ? Colors.transparent : Colors.white,
                Colors.white,
                Colors.white,
                _fadeRight ? Colors.transparent : Colors.white,
              ],
              stops: _WholePillMacroScrubberStrip._kEdgeFadeStops,
            ).createShader(bounds),
        child: content,
      );
    }
    return SizedBox(
      key: const Key('in_code_macro_strip_viewport'),
      width: widget.width,
      child: content,
    );
  }
}

class _RibbonInlineMacroScrubberPill extends StatefulWidget {
  const _RibbonInlineMacroScrubberPill({
    required this.valueLens,
    required this.controller,
    required this.studioTheme,
    required this.isLightMode,
    required this.activeCyan,
    this.compact = false,
    this.fixedWidth,
  });

  final InCodeValueLens valueLens;
  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final Color activeCyan;
  final bool compact;
  final double? fixedWidth;

  static const double _kCompactInlineSliderWidth = 36.0;
  static const double _kDesktopInlineSliderWidth = 44.0;
  static const double _kCompactOuterPadH = 6.0;
  static const double _kDesktopOuterPadH = 6.5;
  static const double _kCompactLabelPadH = 3.0;
  static const double _kDesktopLabelPadH = 4.5;
  static const double _kLabelRightMargin = 4.0;
  static const double _kSliderRightGap = 4.0;
  static const double _kValueBadgeMinWidth = 34.0;
  static const double _kValueBadgePadH = 2.0;
  static const double _kValueBadgeBorderWidth = 0.8;
  static const double _kMeasureSafetyMarginPx = 2.0;
  static const double _kWheelStep = 0.02;
  static const double _kTrackTapHitPaddingPx = 8.0;

  static double measureWidth(String paramName, {required bool compact}) {
    final labelPainter = TextPainter(
      text: TextSpan(
        text: paramName,
        style: const TextStyle(
          fontSize: 10.0,
          height: 1.0,
          fontFamily: AppConstants.monoFontFamily,
          fontWeight: FontWeight.w600,
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
      maxLines: 1,
      textDirection: TextDirection.ltr,
    )..layout();
    final double labelWidth = labelPainter.width.ceilToDouble();
    labelPainter.dispose();

    final valuePainter = TextPainter(
      text: const TextSpan(
        text: '0.00',
        style: TextStyle(
          fontSize: 10.5,
          height: 1.0,
          fontFamily: AppConstants.monoFontFamily,
          fontWeight: FontWeight.w700,
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
      maxLines: 1,
      textDirection: TextDirection.ltr,
    )..layout();
    const double valueChrome =
        2.0 * (_kValueBadgePadH + _kValueBadgeBorderWidth);
    final double valueBadgeWidth = math.max(
      _kValueBadgeMinWidth,
      (valuePainter.width + valueChrome).ceilToDouble(),
    );
    valuePainter.dispose();

    final double outerPad =
        2.0 * (compact ? _kCompactOuterPadH : _kDesktopOuterPadH);
    final double labelPad =
        2.0 * (compact ? _kCompactLabelPadH : _kDesktopLabelPadH);
    final double sliderW =
        compact ? _kCompactInlineSliderWidth : _kDesktopInlineSliderWidth;
    return (outerPad +
            labelPad +
            _kLabelRightMargin +
            labelWidth +
            sliderW +
            _kSliderRightGap +
            valueBadgeWidth +
            _kMeasureSafetyMarginPx)
        .ceilToDouble();
  }

  @override
  State<_RibbonInlineMacroScrubberPill> createState() =>
      _RibbonInlineMacroScrubberPillState();
}

class _RibbonInlineMacroScrubberPillState
    extends State<_RibbonInlineMacroScrubberPill> {
  final GlobalKey _sliderTrackKey = GlobalKey();
  late final double _initialValue = (widget.valueLens.numericValue ??
          widget.valueLens.defaultVal)
      .clamp(0.0, 1.0);
  late double _currentValue = _initialValue;
  bool _isDragging = false;
  bool _isHovered = false;

  @override
  void didUpdateWidget(covariant _RibbonInlineMacroScrubberPill oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_isDragging) {
      _currentValue = (widget.valueLens.numericValue ??
              widget.valueLens.defaultVal)
          .clamp(0.0, 1.0);
    }
  }

  void _endDrag() {
    if (!_isDragging) return;
    setState(() => _isDragging = false);
    widget.controller.scrubInCodeValue(widget.valueLens, _currentValue);
  }

  void _commitDirectValue(double next) {
    final rounded = ((next.clamp(0.0, 1.0)) * 100.0).round() / 100.0;
    setState(() => _currentValue = rounded);
    widget.controller.scrubInCodeValueLive(widget.valueLens, rounded);
    widget.controller.scrubInCodeValue(widget.valueLens, rounded);
  }

  void _handleTrackTapUp(TapUpDetails details) {
    final renderObj = _sliderTrackKey.currentContext?.findRenderObject();
    if (renderObj is! RenderBox || renderObj.size.width <= 0.0) return;
    final local = renderObj.globalToLocal(details.globalPosition);
    const pad = _RibbonInlineMacroScrubberPill._kTrackTapHitPaddingPx;
    if (local.dx < -pad || local.dx > renderObj.size.width + pad) return;
    _commitDirectValue(local.dx / renderObj.size.width);
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent ||
        HardwareKeyboard.instance.isShiftPressed) {
      return;
    }
    final dy = event.scrollDelta.dy;
    if (dy.abs() < 0.1 || dy.abs() < event.scrollDelta.dx.abs()) return;
    final step =
        dy < 0.0
            ? _RibbonInlineMacroScrubberPill._kWheelStep
            : -_RibbonInlineMacroScrubberPill._kWheelStep;
    _commitDirectValue(_currentValue + step);
  }

  @override
  Widget build(BuildContext context) {
    final param = widget.valueLens.paramName;
    final keySuffix = '${param}_${widget.valueLens.span.line}';
    final remoteSlidie = widget.controller.remoteActiveSlidies[param];
    final effectiveVal = (remoteSlidie?.value ?? _currentValue).clamp(0.0, 1.0);
    final fillColor = remoteSlidie?.peerColor ?? widget.activeCyan;
    final trackBg =
        widget.isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF0F172A);

    return Tooltip(
      message:
          '$param (${effectiveVal.toStringAsFixed(2)}) · Drag, click slider, scroll wheel, or double-click to reset',
      waitDuration: const Duration(milliseconds: 450),
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeLeftRight,
        onEnter: (_) => setState(() => _isHovered = true),
        onExit: (_) => setState(() => _isHovered = false),
        child: Listener(
          onPointerSignal: _handlePointerSignal,
          child: TonaZeroLatencyTap.gesture(
            gestureKey: Key('in_code_scrubber_$keySuffix'),
            behavior: HitTestBehavior.opaque,
            onTapUp: _handleTrackTapUp,
            onHorizontalDragStart: (_) => setState(() => _isDragging = true),
            onHorizontalDragUpdate: (DragUpdateDetails d) {
              final next = (_currentValue + d.delta.dx / 300.0).clamp(0.0, 1.0);
              setState(() => _currentValue = next);
              widget.controller.scrubInCodeValueLive(widget.valueLens, next);
            },
            onHorizontalDragEnd: (_) => _endDrag(),
            onHorizontalDragCancel: _endDrag,
            onDoubleTap: () => _commitDirectValue(_initialValue),
            child: Container(
              width: widget.fixedWidth,
              height: 28.0,
              padding: EdgeInsets.symmetric(
                horizontal:
                    widget.compact
                        ? _RibbonInlineMacroScrubberPill._kCompactOuterPadH
                        : _RibbonInlineMacroScrubberPill._kDesktopOuterPadH,
              ),
              decoration: BoxDecoration(
                color:
                    (_isDragging || _isHovered)
                        ? widget.studioTheme.card
                        : widget.studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
                border:
                    _isDragging
                        ? Border.all(color: fillColor, width: 0.8)
                        : null,
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Container(
                    key: Key('in_code_scrubber_label_badge_$keySuffix'),
                    height: 20.0,
                    padding: EdgeInsets.symmetric(
                      horizontal:
                          widget.compact
                              ? _RibbonInlineMacroScrubberPill
                                  ._kCompactLabelPadH
                              : _RibbonInlineMacroScrubberPill
                                  ._kDesktopLabelPadH,
                    ),
                    margin: const EdgeInsets.only(
                      right: _RibbonInlineMacroScrubberPill._kLabelRightMargin,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        param,
                        maxLines: 1,
                        softWrap: false,
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontFamily: AppConstants.monoFontFamily,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: widget.studioTheme.secondaryText,
                        ),
                      ),
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.only(
                      right: _RibbonInlineMacroScrubberPill._kSliderRightGap,
                    ),
                    child: KeyedSubtree(
                      key: _sliderTrackKey,
                      child: SizedBox(
                        width:
                            widget.compact
                                ? _RibbonInlineMacroScrubberPill
                                    ._kCompactInlineSliderWidth
                                : _RibbonInlineMacroScrubberPill
                                    ._kDesktopInlineSliderWidth,
                        height: 22.0,
                        child: Center(
                          child: Container(
                            key: Key(
                              'in_code_scrubber_inline_slider_$keySuffix',
                            ),
                            width:
                                widget.compact
                                    ? _RibbonInlineMacroScrubberPill
                                        ._kCompactInlineSliderWidth
                                    : _RibbonInlineMacroScrubberPill
                                        ._kDesktopInlineSliderWidth,
                            height: 10.0,
                            decoration: BoxDecoration(
                              color: trackBg,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: Stack(
                              alignment: Alignment.centerLeft,
                              children: <Widget>[
                                FractionallySizedBox(
                                  key: Key(
                                    'in_code_scrubber_inline_slider_fill_$keySuffix',
                                  ),
                                  widthFactor: effectiveVal,
                                  heightFactor: 1.0,
                                  child: Container(
                                    decoration: BoxDecoration(
                                      color: fillColor.withValues(
                                        alpha:
                                            (_isDragging || _isHovered)
                                                ? 0.88
                                                : 0.65,
                                      ),
                                      borderRadius: BorderRadius.circular(5.0),
                                    ),
                                  ),
                                ),
                                if (_initialValue > 0.02 &&
                                    _initialValue < 0.98)
                                  Align(
                                    alignment: Alignment(
                                      _initialValue * 2.0 - 1.0,
                                      0.0,
                                    ),
                                    child: Container(
                                      width: 1.0,
                                      height: 8.0,
                                      color:
                                          widget.isLightMode
                                              ? const Color(
                                                0xFF475569,
                                              ).withValues(alpha: 0.45)
                                              : Colors.white.withValues(
                                                alpha: 0.25,
                                              ),
                                    ),
                                  ),
                                Align(
                                  alignment: Alignment(
                                    effectiveVal * 2.0 - 1.0,
                                    0.0,
                                  ),
                                  child: Container(
                                    key: Key(
                                      'in_code_scrubber_inline_slider_thumb_$keySuffix',
                                    ),
                                    width: 10.0,
                                    height: 10.0,
                                    decoration: BoxDecoration(
                                      color:
                                          widget.isLightMode
                                              ? Colors.white
                                              : fillColor,
                                      shape: BoxShape.circle,
                                      border: Border.all(
                                        color:
                                            widget.isLightMode
                                                ? fillColor
                                                : widget.studioTheme.background,
                                        width: 0.8,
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
                  Container(
                    key: Key('in_code_scrubber_value_badge_$keySuffix'),
                    constraints: const BoxConstraints(
                      minWidth:
                          _RibbonInlineMacroScrubberPill._kValueBadgeMinWidth,
                    ),
                    height: 16.0,
                    padding: const EdgeInsets.symmetric(
                      horizontal:
                          _RibbonInlineMacroScrubberPill._kValueBadgePadH,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        effectiveVal.toStringAsFixed(2),
                        maxLines: 1,
                        softWrap: false,
                        style: TextStyle(
                          fontSize: 10.5,
                          height: 1.0,
                          fontFamily: AppConstants.monoFontFamily,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: fillColor,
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
