part of 'arrangement_minimap.dart';

/// Compact fluid pill button widget for timeline toolbar and action overlays.
class TimelineCompactPillButton extends StatelessWidget {
  const TimelineCompactPillButton({
    required this.pillKey,
    required this.label,
    required this.borderColor,
    required this.textColor,
    required this.onTap,
    this.onDoubleTap,
    this.icon,
    this.iconOnly = false,
    super.key,
  });

  final Key pillKey;
  final String label;
  final Color borderColor, textColor;
  final VoidCallback onTap;
  final VoidCallback? onDoubleTap;
  final TonaIcon? icon;
  final bool iconOnly;

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolveMinimapTheme(context, null);
        final isLightMode = _isDaylightTheme(studioTheme);
        final showIconOnly = iconOnly && icon != null;
        final isHighlighted =
            borderColor == AppConstants.accentCyan ||
            borderColor == AppConstants.accentTeal ||
            borderColor == AppConstants.accentAmber ||
            borderColor == AppConstants.statusGreen ||
            borderColor == const Color(0xFF0369A1) ||
            borderColor == const Color(0xFF0F766E) ||
            borderColor == const Color(0xFFB45309) ||
            borderColor == const Color(0xFF15803D);
        final effectiveTextColor =
            (isLightMode &&
                    isHighlighted &&
                    textColor.computeLuminance() > 0.22)
                ? Color.lerp(textColor, const Color(0xFF0F172A), 0.58)!
                : ((textColor == AppConstants.secondaryText ||
                        textColor == AppConstants.primaryText)
                    ? studioTheme.secondaryText
                    : textColor);
        final button = TonaZeroLatencyTap.ink(
          gestureKey: pillKey,
          onTap: onTap,
          onDoubleTap: onDoubleTap,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            height: 24.0,
            constraints: const BoxConstraints(minWidth: 26.0, minHeight: 24.0),
            padding: EdgeInsets.symmetric(horizontal: showIconOnly ? 7.0 : 8.0),
            decoration: BoxDecoration(
              color:
                  isHighlighted
                      ? borderColor.withValues(alpha: 0.18)
                      : studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color:
                    isHighlighted
                        ? effectiveTextColor.withValues(alpha: 0.65)
                        : studioTheme.divider,
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child:
                  showIconOnly
                      ? TonaSvgIcon(
                        icon!,
                        size: 12.5,
                        color: effectiveTextColor,
                      )
                      : Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          if (icon != null) ...<Widget>[
                            TonaSvgIcon(
                              icon!,
                              size: 10.5,
                              color: effectiveTextColor,
                            ),
                            const SizedBox(width: 3.5),
                          ],
                          Text(label, style: _mono10(effectiveTextColor)),
                        ],
                      ),
            ),
          ),
        );
        return label.isNotEmpty
            ? Tooltip(message: label, child: button)
            : button;
      },
    );
  }
}

/// Collaborative comment pin popover preview card.
class TimelineCommentPinPopover extends StatelessWidget {
  const TimelineCommentPinPopover({
    required this.pin,
    required this.onPreview,
    required this.onAgentApply,
    required this.onResolve,
    super.key,
  });

  final TimelineCommentPinData pin;
  final VoidCallback onPreview, onAgentApply, onResolve;

  static String _fmtBeat(double b) =>
      (b - b.roundToDouble()).abs() < 1e-3
          ? b.toStringAsFixed(0)
          : b.toStringAsFixed(1);

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolveMinimapTheme(context, null);
        final isLightMode = _isDaylightTheme(studioTheme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeAmber =
            isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
        final activeGreen =
            isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen;
        final pinTextColor =
            (isLightMode && pin.color.computeLuminance() > 0.22)
                ? Color.lerp(pin.color, const Color(0xFF0F172A), 0.58)!
                : pin.color;
        final startStr = _fmtBeat(pin.startBeat),
            endStr = _fmtBeat(pin.endBeat);
        final authorBadge = GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: onPreview,
          child: Container(
            key: Key('comment_popover_author_badge_${pin.pinId}'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                  TonaSvgIcon(
                    TonaIcon.chatBubble,
                    size: 10.0,
                    color: pinTextColor,
                  ),
                  const SizedBox(width: 4.0),
                  Flexible(
                    child: Text(
                      '${pin.authorName.startsWith("@") ? pin.authorName : "@${pin.authorName}"} · ${pin.trackId} · $startStr–${endStr}b',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: _mono10(pinTextColor, FontWeight.w800),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        final previewButton = TimelineCompactPillButton(
          pillKey: Key('comment_popover_preview_${pin.pinId}'),
          icon: TonaIcon.play,
          label: '1-Bar Preview',
          borderColor: activeCyan,
          textColor: activeCyan,
          onTap: onPreview,
        );
        final agentButton = TimelineCompactPillButton(
          pillKey: Key('comment_popover_agent_${pin.pinId}'),
          icon: TonaIcon.sparkles,
          label: '@Agent Apply',
          borderColor: activeAmber,
          textColor: activeAmber,
          onTap: onAgentApply,
        );
        final resolveButton = TimelineCompactPillButton(
          pillKey: Key('comment_popover_resolve_${pin.pinId}'),
          icon: TonaIcon.check,
          label: 'Resolve',
          borderColor: activeGreen,
          textColor: activeGreen,
          onTap: onResolve,
        );
        return Container(
          key: Key('timeline_comment_popover_${pin.pinId}'),
          constraints: const BoxConstraints(maxWidth: 580.0),
          padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 7.0),
          decoration: BoxDecoration(
            color: studioTheme.surface.withValues(alpha: 0.96),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: pinTextColor, width: 0.8),
            boxShadow: <BoxShadow>[
              BoxShadow(
                color:
                    isLightMode
                        ? const Color(0x260F172A)
                        : const Color(0x99000000),
                blurRadius: 12.0,
                offset: const Offset(0.0, 4.0),
              ),
            ],
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              LayoutBuilder(
                builder: (BuildContext context, BoxConstraints headerBox) {
                  if (headerBox.maxWidth < 460.0) {
                    return Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        authorBadge,
                        const SizedBox(height: 5.0),
                        Wrap(
                          spacing: 4.0,
                          runSpacing: 4.0,
                          children: <Widget>[
                            previewButton,
                            agentButton,
                            resolveButton,
                          ],
                        ),
                      ],
                    );
                  }
                  return Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Flexible(child: authorBadge),
                      const SizedBox(width: 6.0),
                      previewButton,
                      const SizedBox(width: 4.0),
                      agentButton,
                      const SizedBox(width: 4.0),
                      resolveButton,
                    ],
                  );
                },
              ),
              const SizedBox(height: 5.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: onResolve,
                child: Container(
                  key: Key('comment_popover_body_card_${pin.pinId}'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8.0,
                    vertical: 5.0,
                  ),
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
                        Flexible(
                          child: Text(
                            pin.commentText,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: _mono10(
                              studioTheme.primaryText,
                              FontWeight.w600,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

typedef _SyncedTimelineGridContext =
    ({
      String timeSignature,
      double baseBeatsPerBar,
      List<({int bar, int numerator, int denominator})> meterChanges,
      bool tripletGridEnabled,
      TimelineSubdivision? gridSubdivisionOverride,
    });

/// Paints adaptive grid lines (4 bars, 2 bars, 1 bar, 1 beat, 1/8, 1/4, 1/32, 1/64, 1/8T, 1/16T) across a track lane.
class TimelineGridPainter extends CustomPainter {
  TimelineGridPainter({
    required this.scrollStartBeat,
    required this.pxPerBeat,
    required this.totalBeats,
    required this.finestSubdivision,
    this.beatsPerBar = 4.0,
    this.isLightMode = false,
    this.timeSignature,
    this.meterChanges = const <({int bar, int numerator, int denominator})>[],
    this.tripletGridEnabled,
    this.gridSubdivisionOverride,
  }) : _capturedContext = _syncedTimelineContext;

  final double scrollStartBeat, pxPerBeat, totalBeats, beatsPerBar;
  final TimelineSubdivision finestSubdivision;
  final bool isLightMode;
  final String? timeSignature;
  final List<({int bar, int numerator, int denominator})> meterChanges;
  final bool? tripletGridEnabled;
  final TimelineSubdivision? gridSubdivisionOverride;
  final _SyncedTimelineGridContext? _capturedContext;

  static _SyncedTimelineGridContext? _syncedTimelineContext;

  static void syncActiveMeterContext({
    required String timeSignature,
    required List<({int bar, int numerator, int denominator})> meterChanges,
    required bool tripletGridEnabled,
    TimelineSubdivision? gridSubdivisionOverride,
  }) {
    final (_, _, baseBpb) = parseMeterSignatureString(timeSignature);
    _syncedTimelineContext = (
      timeSignature: timeSignature,
      baseBeatsPerBar: baseBpb,
      meterChanges:
          List<({int bar, int numerator, int denominator})>.unmodifiable(
            meterChanges,
          ),
      tripletGridEnabled: tripletGridEnabled,
      gridSubdivisionOverride: gridSubdivisionOverride,
    );
  }

  static void clearActiveMeterContext() {
    _syncedTimelineContext = null;
  }

  static Paint _linePaint(Color c, double w) =>
      Paint()
        ..color = c
        ..strokeWidth = w;

  String get effectiveTimeSignature {
    if (timeSignature != null && timeSignature!.trim().isNotEmpty) {
      return timeSignature!.trim();
    }
    final ctx = _capturedContext;
    if (ctx != null && (ctx.baseBeatsPerBar - beatsPerBar).abs() < 1e-3) {
      return ctx.timeSignature;
    }
    return inferMeterSignatureFromBeatsPerBar(beatsPerBar);
  }

  List<({int bar, int numerator, int denominator})> get effectiveMeterChanges {
    if (meterChanges.isNotEmpty || timeSignature != null) {
      return meterChanges;
    }
    final ctx = _capturedContext;
    if (ctx != null && (ctx.baseBeatsPerBar - beatsPerBar).abs() < 1e-3) {
      return ctx.meterChanges;
    }
    return const <({int bar, int numerator, int denominator})>[];
  }

  TimelineSubdivision? get effectiveSubdivisionOverride {
    if (gridSubdivisionOverride != null) return gridSubdivisionOverride;
    if (timeSignature != null) return null;
    final ctx = _capturedContext;
    if (ctx != null && (ctx.baseBeatsPerBar - beatsPerBar).abs() < 1e-3) {
      return ctx.gridSubdivisionOverride;
    }
    return null;
  }

  bool get effectiveTripletGrid {
    if (tripletGridEnabled != null) return tripletGridEnabled!;
    final subOverride = effectiveSubdivisionOverride;
    if (subOverride != null) return subOverride.isTriplet;
    if (finestSubdivision.isTriplet) return true;
    final ctx = _capturedContext;
    return ctx != null &&
        (ctx.baseBeatsPerBar - beatsPerBar).abs() < 1e-3 &&
        ctx.tripletGridEnabled;
  }

  TimelineSubdivision get effectiveFinestSubdivision {
    final subOverride = effectiveSubdivisionOverride;
    if (subOverride != null) return subOverride;
    final useTriplet = effectiveTripletGrid;
    if (useTriplet && !finestSubdivision.isTriplet) {
      return TimelineSubdivision.forPxPerBeat(pxPerBeat, triplet: true);
    }
    return finestSubdivision;
  }

  /// Computes visible grid line positions `(beat, level)` bar-locally across odd meters & mid-song `meter` changes.
  List<({double beat, int level})> computeVisibleGridLines(Size size) {
    if (pxPerBeat <= 0.0 || size.width <= 0.0) {
      return const <({double beat, int level})>[];
    }
    final visibleBeats = size.width / pxPerBeat;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final startBeat = math.max(0.0, scrollStartBeat);
    final changes = effectiveMeterChanges;
    final spans = computeMeterAwareBarSpans(
      maxEndBeat: endBeat,
      baseTimeSignature: effectiveTimeSignature,
      meterChanges: changes,
    );
    final meterChangeBars = <int>{for (final m in changes) m.bar};
    final useTriplet = effectiveTripletGrid;
    final activeSub = effectiveFinestSubdivision;
    final lines = <({double beat, int level})>[];
    for (final sp in spans) {
      final barEnd = sp.startBeat + sp.beatsPerBar;
      if (barEnd < startBeat - 1e-6) continue;
      if (sp.startBeat > endBeat + 1e-6) break;
      final isFourBarBoundary =
          ((sp.barNumber - 1) % 4 == 0) ||
          meterChangeBars.contains(sp.barNumber);
      final isTwoBarBoundary =
          ((sp.barNumber - 1) % 2 == 0) || isFourBarBoundary;
      final drawBarline = switch (activeSub) {
        TimelineSubdivision.fourBars => isFourBarBoundary,
        TimelineSubdivision.twoBars => isTwoBarBoundary,
        _ => true,
      };
      if (drawBarline &&
          sp.startBeat >= startBeat - 1e-6 &&
          sp.startBeat <= endBeat + 1e-6) {
        lines.add((beat: sp.startBeat, level: isFourBarBoundary ? 0 : 1));
      }
      final pulseBeats = 4.0 / math.max(1, sp.denominator);
      final double localStep = switch (activeSub) {
        TimelineSubdivision.fourBars ||
        TimelineSubdivision.twoBars ||
        TimelineSubdivision.oneBar => 0.0,
        TimelineSubdivision.oneBeat => pulseBeats,
        TimelineSubdivision.oneEighth => 0.5,
        TimelineSubdivision.oneEighthTriplet => 1.0 / 3.0,
        TimelineSubdivision.oneQuarter => 0.25,
        TimelineSubdivision.oneSixteenthTriplet => 1.0 / 6.0,
        TimelineSubdivision.oneThirtySecond => 0.125,
        TimelineSubdivision.oneSixteenth ||
        TimelineSubdivision.oneSixtyFourth => 0.0625,
      };
      if (localStep > 0.0) {
        int subIdx = 1;
        while (true) {
          final offset = subIdx * localStep;
          if (offset >= sp.beatsPerBar - 1e-5) break;
          final beat = sp.startBeat + offset;
          if (beat >= startBeat - 1e-6 && beat <= endBeat + 1e-6) {
            final isPulse =
                (offset % pulseBeats).abs() < 1e-4 ||
                (pulseBeats - (offset % pulseBeats)).abs() < 1e-4;
            final isQuarterSub =
                !useTriplet &&
                ((offset % 0.25).abs() < 1e-4 ||
                    (0.25 - (offset % 0.25)).abs() < 1e-4);
            lines.add((
              beat: beat,
              level: isPulse ? 2 : (isQuarterSub ? 3 : 4),
            ));
          }
          subIdx++;
        }
      }
    }
    return lines;
  }

  @override
  void paint(Canvas canvas, Size size) {
    final paints = <Paint>[
      _linePaint(
        isLightMode ? const Color(0xFF94A3B8) : const Color(0xFF263248),
        1.2,
      ),
      _linePaint(
        isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF1B2434),
        1.0,
      ),
      _linePaint(
        isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF151C28),
        0.75,
      ),
      _linePaint(
        isLightMode ? const Color(0xFFF1F5F9) : const Color(0xFF121722),
        0.5,
      ),
      _linePaint(
        isLightMode ? const Color(0xFFF1F5F9) : const Color(0xFF0F131C),
        0.5,
      ),
    ];
    for (final line in computeVisibleGridLines(size)) {
      final x = (line.beat - scrollStartBeat) * pxPerBeat;
      if (x < 0.0 || x > size.width) continue;
      canvas.drawLine(
        Offset(x, 0.0),
        Offset(x, size.height),
        paints[line.level],
      );
    }
  }

  @override
  bool shouldRepaint(covariant TimelineGridPainter oldDelegate) {
    if (oldDelegate.scrollStartBeat != scrollStartBeat ||
        oldDelegate.pxPerBeat != pxPerBeat ||
        oldDelegate.finestSubdivision != finestSubdivision ||
        oldDelegate.beatsPerBar != beatsPerBar ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.effectiveTimeSignature != effectiveTimeSignature ||
        oldDelegate.effectiveTripletGrid != effectiveTripletGrid ||
        oldDelegate.effectiveSubdivisionOverride !=
            effectiveSubdivisionOverride ||
        oldDelegate.effectiveFinestSubdivision != effectiveFinestSubdivision) {
      return true;
    }
    final curMc = effectiveMeterChanges,
        oldMc = oldDelegate.effectiveMeterChanges;
    if (curMc.length != oldMc.length) return true;
    for (int i = 0; i < curMc.length; i++) {
      if (curMc[i] != oldMc[i]) return true;
    }
    return false;
  }
}

/// Custom painter for the adaptive timeline ruler bar/beat ticks and numbers.
class TimelineRulerPainter extends CustomPainter {
  const TimelineRulerPainter({
    required this.scrollStartBeat,
    required this.pxPerBeat,
    required this.totalBeats,
    required this.currentBeat,
    required this.finestSubdivision,
    this.beatsPerBar = 4.0,
    this.hoverBeat,
    this.isLightMode = false,
  });

  final double scrollStartBeat, pxPerBeat, totalBeats, currentBeat, beatsPerBar;
  final TimelineSubdivision finestSubdivision;
  final double? hoverBeat;
  final bool isLightMode;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

  /// Border width for bar/beat number pill badges on the timeline ruler (`M14.206`).
  double get barPillBorderWidth => 0.8;

  /// Returns true when a bar/beat pill of [pillWidth] at [x] fits completely inside [canvasWidth] without right-edge clipping.
  bool canFitRulerPillAtX(double x, double pillWidth, double canvasWidth) =>
      x + 2.0 + pillWidth <= canvasWidth - 1.0;

  /// Top Y coordinate reserved for the Bar/Beat number & tick band so section badges never overlap.
  double barNumberBandTop(Size size) =>
      size.height >= 36.0
          ? math.max(26.0, size.height - 14.0)
          : math.max(17.5, size.height - 12.5);

  /// Computes visible bar start beats aligned to [beatsPerBar] for [size].
  List<double> computeBarStartBeats(Size size) {
    final safeBeatsPerBar = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    final visibleBeats = size.width / pxPerBeat;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final startBeat = math.max(0.0, scrollStartBeat);
    final firstBar = (startBeat / safeBeatsPerBar).floor();
    final lastBar = (endBeat / safeBeatsPerBar).ceil();
    return <double>[
      for (int b = firstBar; b <= lastBar; b++) b * safeBeatsPerBar,
    ];
  }

  void _paintRulerPill(
    Canvas canvas,
    TextPainter tp,
    double x,
    double xOffset,
    double textOffset,
    double pillPad,
    double bandTop,
    double canvasWidth,
    Color fillColor,
    Color strokeColor,
  ) {
    final pillW = tp.width + pillPad;
    if (!canFitRulerPillAtX(x, pillW, canvasWidth)) return;
    if (fillColor.a > 0.0 || strokeColor.a > 0.0) {
      final rrect = RRect.fromRectAndRadius(
        Rect.fromLTWH(x + xOffset, bandTop - 1.0, pillW, 11.5),
        const Radius.circular(3.0),
      );
      if (fillColor.a > 0.0) {
        canvas.drawRRect(rrect, Paint()..color = fillColor);
      }
      if (strokeColor.a > 0.0) {
        canvas.drawRRect(
          rrect,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = barPillBorderWidth
            ..color = strokeColor,
        );
      }
    }
    tp.paint(canvas, Offset(x + textOffset, bandTop));
  }

  @override
  void paint(Canvas canvas, Size size) {
    final safeBeatsPerBar = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    final fourBarsBeats = safeBeatsPerBar * 4.0;
    final visibleBeats = size.width / pxPerBeat;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final startBeat = math.max(0.0, scrollStartBeat);
    final bandTop = barNumberBandTop(size);
    final tickPaint =
        Paint()
          ..color =
              isLightMode ? const Color(0xFF94A3B8) : const Color(0xFF2E3B50)
          ..strokeWidth = 1.0;
    final textStyle = _mono10(
      isLightMode ? const Color(0xFF475569) : AppConstants.mutedText,
      FontWeight.w500,
    );
    final activeTextStyle = _mono10(
      isLightMode ? const Color(0xFF0F172A) : AppConstants.primaryText,
      FontWeight.w600,
    );
    final labelStep = switch (finestSubdivision) {
      TimelineSubdivision.fourBars => fourBarsBeats,
      TimelineSubdivision.twoBars => safeBeatsPerBar * 2.0,
      TimelineSubdivision.oneBar => safeBeatsPerBar,
      _ => pxPerBeat >= 80.0 ? 1.0 : safeBeatsPerBar,
    };
    final firstBar = (startBeat / safeBeatsPerBar).floor();
    final lastBar = (endBeat / safeBeatsPerBar).ceil();
    for (int b = firstBar; b <= lastBar; b++) {
      final barBeat = b * safeBeatsPerBar;
      final x = (barBeat - scrollStartBeat) * pxPerBeat;
      if (x >= -20.0 && x <= size.width + 20.0) {
        canvas.drawLine(
          Offset(x, math.max(bandTop, size.height - 8.0)),
          Offset(x, size.height),
          tickPaint,
        );
        if ((barBeat % labelStep).abs() < 1e-4) {
          final isPlayheadBar =
              currentBeat >= barBeat && currentBeat < barBeat + safeBeatsPerBar;
          final tp = TextPainter(
            text: TextSpan(
              text: '${b + 1}.1',
              style: isPlayheadBar ? activeTextStyle : textStyle,
            ),
            textDirection: TextDirection.ltr,
            maxLines: 1,
          )..layout();
          _paintRulerPill(
            canvas,
            tp,
            x,
            5.0,
            7.5,
            6.0,
            bandTop,
            size.width,
            Colors.transparent,
            Colors.transparent,
          );
        }
      }
      if (pxPerBeat >= 40.0) {
        final beatsInBar = safeBeatsPerBar.ceil();
        for (int beatIdx = 1; beatIdx < beatsInBar; beatIdx++) {
          final beatBeat = barBeat + beatIdx;
          if (beatBeat >= barBeat + safeBeatsPerBar) break;
          final beatX = (beatBeat - scrollStartBeat) * pxPerBeat;
          if (beatX >= 0.0 && beatX <= size.width) {
            canvas.drawLine(
              Offset(beatX, size.height - 5.0),
              Offset(beatX, size.height),
              tickPaint,
            );
            if (pxPerBeat >= 80.0 && (beatBeat % labelStep).abs() < 1e-4) {
              final isPlayheadBeat =
                  currentBeat >= beatBeat && currentBeat < beatBeat + 1.0;
              final beatTp = TextPainter(
                text: TextSpan(
                  text: '${b + 1}.${beatIdx + 1}',
                  style: _mono10(
                    isPlayheadBeat
                        ? (isLightMode
                            ? const Color(0xFF0F172A)
                            : AppConstants.primaryText)
                        : (isLightMode
                            ? const Color(0xFF64748B)
                            : AppConstants.mutedText),
                    isPlayheadBeat ? FontWeight.w600 : FontWeight.w500,
                  ),
                ),
                textDirection: TextDirection.ltr,
                maxLines: 1,
              )..layout();
              _paintRulerPill(
                canvas,
                beatTp,
                beatX,
                1.5,
                4.0,
                5.0,
                bandTop,
                size.width,
                Colors.transparent,
                Colors.transparent,
              );
            }
            if (pxPerBeat >= 80.0) {
              for (int q = 1; q < 4; q++) {
                final qX = beatX + q * (pxPerBeat / 4.0);
                if (qX >= 0.0 && qX <= size.width) {
                  canvas.drawLine(
                    Offset(qX, size.height - 3.0),
                    Offset(qX, size.height),
                    tickPaint,
                  );
                }
              }
            }
          }
        }
      }
    }
    final capTop = playheadCapTop(size);
    if (hoverBeat != null) {
      final snappedHover = (hoverBeat! * 4.0).round() / 4.0;
      final hx = (snappedHover - scrollStartBeat) * pxPerBeat;
      if (hx >= 0.0 && hx <= size.width) {
        canvas.drawLine(
          Offset(hx, capTop),
          Offset(hx, size.height),
          Paint()
            ..color = activeCyanColor.withValues(alpha: 0.45)
            ..strokeWidth = 1.2,
        );
        final ghostCap =
            Path()
              ..moveTo(hx - 4.5, capTop)
              ..lineTo(hx + 4.5, capTop)
              ..lineTo(hx, capTop + 6.0)
              ..close();
        canvas.drawPath(
          ghostCap,
          Paint()..color = activeCyanColor.withValues(alpha: 0.55),
        );
        final hBar = (snappedHover / safeBeatsPerBar).floor() + 1;
        final hBeat = ((snappedHover % safeBeatsPerBar).floor()) + 1;
        final hTp = TextPainter(
          text: TextSpan(
            text: '▸ $hBar.$hBeat',
            style: _mono10(activeCyanColor, FontWeight.w800),
          ),
          textDirection: TextDirection.ltr,
          maxLines: 1,
        )..layout();
        final pillW = hTp.width + 8.0;
        final pillX =
            (hx + 4.0)
                .clamp(1.0, math.max(1.0, size.width - pillW - 1.0))
                .toDouble();
        final hoverRRect = RRect.fromRectAndRadius(
          Rect.fromLTWH(pillX, bandTop - 1.0, pillW, 11.5),
          const Radius.circular(3.0),
        );
        canvas.drawRRect(
          hoverRRect,
          Paint()
            ..color =
                isLightMode ? const Color(0xFFF8FAFC) : const Color(0xFF0F172A),
        );
        canvas.drawRRect(
          hoverRRect,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 0.8
            ..color = activeCyanColor,
        );
        hTp.paint(canvas, Offset(pillX + 4.0, bandTop));
      }
    }
    final playheadX = (currentBeat - scrollStartBeat) * pxPerBeat;
    if (playheadX >= -6.0 && playheadX <= size.width + 6.0) {
      canvas.drawLine(
        Offset(playheadX, capTop),
        Offset(playheadX, size.height),
        Paint()
          ..color = activeCyanColor
          ..strokeWidth = 1.8,
      );
      final capPath =
          Path()
            ..moveTo(playheadX - 4.5, capTop)
            ..lineTo(playheadX + 4.5, capTop)
            ..lineTo(playheadX, capTop + 5.5)
            ..close();
      canvas.drawPath(capPath, Paint()..color = activeCyanColor);
    }
  }

  /// Top Y coordinate for the playhead triangle cap (`▼`) so it sits cleanly below `12.0px` section flags.
  double playheadCapTop(Size size) => size.height >= 24.0 ? 14.5 : 0.0;

  @override
  bool shouldRepaint(covariant TimelineRulerPainter oldDelegate) =>
      oldDelegate.scrollStartBeat != scrollStartBeat ||
      oldDelegate.pxPerBeat != pxPerBeat ||
      oldDelegate.totalBeats != totalBeats ||
      oldDelegate.currentBeat != currentBeat ||
      oldDelegate.finestSubdivision != finestSubdivision ||
      oldDelegate.beatsPerBar != beatsPerBar ||
      oldDelegate.hoverBeat != hoverBeat ||
      oldDelegate.isLightMode != isLightMode;
}
