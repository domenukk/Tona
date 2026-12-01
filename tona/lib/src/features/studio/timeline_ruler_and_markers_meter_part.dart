part of 'timeline_ruler_and_markers.dart';

/// Ruler painter extending [TimelineRulerPainter] with mid-song `meter` change, `/8` pulse ticks, & triplet minor ticks.
class MeterAwareTimelineRulerPainter extends TimelineRulerPainter {
  const MeterAwareTimelineRulerPainter({
    required super.scrollStartBeat,
    required super.pxPerBeat,
    required super.totalBeats,
    required super.currentBeat,
    required super.finestSubdivision,
    super.beatsPerBar = 4.0,
    super.hoverBeat,
    super.isLightMode = false,
    this.timeSignature = '4/4',
    this.meterChanges = const <({int bar, int numerator, int denominator})>[],
    this.tripletGridEnabled = false,
    this.gridSubdivisionOverride,
  });

  final String timeSignature;
  final List<({int bar, int numerator, int denominator})> meterChanges;
  final bool tripletGridEnabled;
  final TimelineSubdivision? gridSubdivisionOverride;

  TimelineSubdivision get effectiveSubdivision =>
      gridSubdivisionOverride ?? finestSubdivision;

  static TextStyle _rulerMono(Color color, FontWeight weight) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: 10.0,
    height: 1.0,
    fontWeight: weight,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    color: color,
  );

  @override
  List<double> computeBarStartBeats(Size size) {
    final visibleBeats = pxPerBeat > 0.0 ? size.width / pxPerBeat : 32.0;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final spans = computeMeterAwareBarSpans(
      maxEndBeat: endBeat,
      baseTimeSignature: timeSignature,
      meterChanges: meterChanges,
    );
    return <double>[
      for (final sp in spans)
        if (sp.startBeat + sp.beatsPerBar >= scrollStartBeat &&
            sp.startBeat <= endBeat)
          sp.startBeat,
    ];
  }

  /// Computes bar-local sub-beat pulse ticks (`beatUnit = 4.0 / sp.denominator`) and optional triplet ticks.
  List<({double beat, String? label, bool isPulse})> computeSubBeatTicks(
    Size size,
  ) {
    final activeSub = effectiveSubdivision;
    final forcedFineGrid =
        gridSubdivisionOverride != null &&
        activeSub.beats <= 1.0 &&
        pxPerBeat >= 20.0;
    if ((!forcedFineGrid && pxPerBeat < 80.0) || size.width <= 1.0) {
      return const <({double beat, String? label, bool isPulse})>[];
    }
    final visibleBeats = size.width / pxPerBeat;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final spans = computeMeterAwareBarSpans(
      maxEndBeat: endBeat,
      baseTimeSignature: timeSignature,
      meterChanges: meterChanges,
    );
    final useTriplet = tripletGridEnabled || activeSub.isTriplet;
    final ticks = <({double beat, String? label, bool isPulse})>[];
    for (final sp in spans) {
      if (sp.startBeat + sp.beatsPerBar < scrollStartBeat - 1.0) continue;
      if (sp.startBeat > endBeat + 1.0) break;
      final beatUnit = 4.0 / math.max(1, sp.denominator);
      final pulseCount = math.max(1, sp.numerator);
      for (int pulse = 0; pulse < pulseCount; pulse++) {
        if (pulse >= 1) {
          final subBeat = sp.startBeat + pulse * beatUnit;
          if (subBeat < sp.startBeat + sp.beatsPerBar - 1e-5) {
            ticks.add((
              beat: subBeat,
              label: '${sp.barNumber}.${pulse + 1}',
              isPulse: true,
            ));
          }
        }
        if (useTriplet) {
          for (int t = 1; t <= 2; t++) {
            final tBeat = sp.startBeat + (pulse + t / 3.0) * beatUnit;
            if (tBeat < sp.startBeat + sp.beatsPerBar - 1e-5) {
              ticks.add((beat: tBeat, label: null, isPulse: false));
            }
          }
        }
      }
    }
    return ticks;
  }

  void _drawBarLabelPill(
    Canvas canvas,
    String label,
    TextStyle style,
    double x,
    double bandTop,
    double canvasWidth,
    bool highlight,
  ) {
    final tp = TextPainter(
      text: TextSpan(text: label, style: style),
      textDirection: TextDirection.ltr,
    )..layout();
    final pillW = tp.width + 6.0;
    if (!canFitRulerPillAtX(x, pillW, canvasWidth)) return;
    if (highlight) {
      final rrect = RRect.fromRectAndRadius(
        Rect.fromLTWH(x + 2.0, bandTop - 1.0, pillW, 11.5),
        const Radius.circular(3.0),
      );
      canvas.drawRRect(
        rrect,
        Paint()..color = activeCyanColor.withValues(alpha: 0.16),
      );
      canvas.drawRRect(
        rrect,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = barPillBorderWidth
          ..color = activeCyanColor.withValues(alpha: 0.65),
      );
    }
    tp.paint(canvas, Offset(x + 5.0, bandTop));
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (pxPerBeat <= 0.0 || size.width <= 1.0) return;
    final visibleBeats = size.width / pxPerBeat;
    final endBeat = math.max(totalBeats, scrollStartBeat + visibleBeats + 1.0);
    final bandTop = barNumberBandTop(size);
    final tickPaint =
        Paint()
          ..color =
              isLightMode ? const Color(0xFF94A3B8) : const Color(0xFF2E3B50)
          ..strokeWidth = 1.0;
    final subTickPaint =
        Paint()
          ..color =
              isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF1E293B)
          ..strokeWidth = 0.8;
    final tripletTickPaint =
        Paint()
          ..color = (isLightMode
                  ? const Color(0xFFCBD5E1)
                  : const Color(0xFF1E293B))
              .withValues(alpha: 0.65)
          ..strokeWidth = 0.6;
    final textStyle = _rulerMono(
      isLightMode ? const Color(0xFF475569) : AppConstants.mutedText,
      FontWeight.w500,
    );
    final activeTextStyle = _rulerMono(
      isLightMode ? const Color(0xFF0F172A) : AppConstants.primaryText,
      FontWeight.w600,
    );
    final spans = computeMeterAwareBarSpans(
      maxEndBeat: endBeat,
      baseTimeSignature: timeSignature,
      meterChanges: meterChanges,
    );
    final meterBars = <int>{for (final m in meterChanges) m.bar};
    for (final sp in spans) {
      final x = (sp.startBeat - scrollStartBeat) * pxPerBeat;
      if (x >= -24.0 && x <= size.width + 24.0) {
        canvas.drawLine(
          Offset(x, math.max(bandTop, size.height - 8.0)),
          Offset(x, size.height),
          tickPaint,
        );
        final showLabel = switch (effectiveSubdivision) {
          TimelineSubdivision.fourBars =>
            ((sp.barNumber - 1) % 4 == 0) || meterBars.contains(sp.barNumber),
          TimelineSubdivision.twoBars =>
            ((sp.barNumber - 1) % 2 == 0) || meterBars.contains(sp.barNumber),
          _ => true,
        };
        if (showLabel) {
          final isPlayheadBar =
              currentBeat >= sp.startBeat &&
              currentBeat < sp.startBeat + sp.beatsPerBar;
          _drawBarLabelPill(
            canvas,
            '${sp.barNumber}.1',
            isPlayheadBar ? activeTextStyle : textStyle,
            x,
            bandTop,
            size.width,
            isPlayheadBar,
          );
        }
      }
    }
    for (final sub in computeSubBeatTicks(size)) {
      final sx = (sub.beat - scrollStartBeat) * pxPerBeat;
      if (sx < -12.0 || sx > size.width + 12.0) continue;
      canvas.drawLine(
        Offset(sx, size.height - (sub.isPulse ? 5.0 : 3.0)),
        Offset(sx, size.height),
        sub.isPulse ? subTickPaint : tripletTickPaint,
      );
      if (sub.label != null) {
        _drawBarLabelPill(
          canvas,
          sub.label!,
          textStyle,
          sx,
          bandTop,
          size.width,
          false,
        );
      }
    }
    final phX = (currentBeat - scrollStartBeat) * pxPerBeat;
    if (phX >= -6.0 && phX <= size.width + 6.0) {
      final cap =
          Path()
            ..moveTo(phX - 4.5, size.height - 6.0)
            ..lineTo(phX + 4.5, size.height - 6.0)
            ..lineTo(phX, size.height)
            ..close();
      canvas.drawPath(cap, Paint()..color = activeCyanColor);
    }
  }

  @override
  bool shouldRepaint(covariant TimelineRulerPainter oldDelegate) {
    if (super.shouldRepaint(oldDelegate)) return true;
    if (oldDelegate is! MeterAwareTimelineRulerPainter) return true;
    if (oldDelegate.timeSignature != timeSignature ||
        oldDelegate.tripletGridEnabled != tripletGridEnabled ||
        oldDelegate.gridSubdivisionOverride != gridSubdivisionOverride ||
        oldDelegate.meterChanges.length != meterChanges.length) {
      return true;
    }
    for (int i = 0; i < meterChanges.length; i++) {
      if (oldDelegate.meterChanges[i] != meterChanges[i]) return true;
    }
    return false;
  }
}

/// Unified presentation model for cue markers displayed on the marker band.
class CueMarkerData {
  const CueMarkerData({
    required this.id,
    required this.beat,
    required this.label,
    this.color = AppConstants.accentAmber,
    this.beatsPerBar = 4.0,
    this.isReviewComment = false,
    this.timeSignature,
    this.meterChanges = const <({int bar, int numerator, int denominator})>[],
  });

  final String id, label;
  final double beat, beatsPerBar;
  final Color color;
  final bool isReviewComment;
  final String? timeSignature;
  final List<({int bar, int numerator, int denominator})> meterChanges;

  int get barNumber {
    if (timeSignature != null || meterChanges.isNotEmpty) {
      return resolveMeterBarSpanAtBeat(
        beat: beat,
        baseTimeSignature:
            timeSignature ?? inferMeterSignatureFromBeatsPerBar(beatsPerBar),
        meterChanges: meterChanges,
      ).barNumber;
    }
    return (beat / (beatsPerBar > 0.0 ? beatsPerBar : 4.0) + 1e-6).floor() + 1;
  }
}

/// Interactive timeline ruler, loop brace (`loop start..end`), cue markers (`marker pos "name"`), and playback scrubbing (`M3.7`, `M8.7`).
class TimelineRulerAndMarkers extends StatefulWidget {
  const TimelineRulerAndMarkers({
    super.key,
    required this.controller,
    this.scrollStartBeat,
    this.pxPerBeat,
    this.totalBeats,
    this.finestSubdivision,
    this.loopBraceHeight = 14.0,
    this.rulerHeight = 30.0,
    this.markerLaneHeight = 18.0,
    this.sections,
    this.onSeek,
    this.onLoopRegionChanged,
    this.onMarkerCreated,
  });

  final TonaStudioController controller;
  final double? scrollStartBeat, pxPerBeat, totalBeats;
  final TimelineSubdivision? finestSubdivision;
  final double loopBraceHeight, rulerHeight, markerLaneHeight;
  final List<SectionLens>? sections;
  final void Function(double beat)? onSeek;
  final void Function(double start, double end)? onLoopRegionChanged;
  final void Function(double beat, String name)? onMarkerCreated;

  @override
  State<TimelineRulerAndMarkers> createState() =>
      _TimelineRulerAndMarkersState();
}
