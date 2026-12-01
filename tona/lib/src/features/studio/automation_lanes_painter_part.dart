part of 'automation_lanes_view.dart';

typedef _AutomationCurveCanvasPainter = AutomationCurveCanvasPainter;

class AutomationCurveCanvasPainter extends CustomPainter {
  AutomationCurveCanvasPainter({
    required this.lane,
    required this.totalBeats,
    this.beatsPerBar = 4.0,
    required this.beatToX,
    required this.valToY,
    this.currentBeat,
    this.resolvePlayheadBeat,
    super.repaint,
    this.marqueeRect,
    this.isLightMode = false,
  }) : _snapshotPoints = List<AutomationPointData>.of(
         lane.points,
         growable: false,
       );

  final AutomationLaneData lane;
  final double totalBeats;
  final double beatsPerBar;
  final double Function(double) beatToX;
  final double Function(double) valToY;
  final double? currentBeat;
  final double Function()? resolvePlayheadBeat;
  final Rect? marqueeRect;
  final bool isLightMode;
  final List<AutomationPointData> _snapshotPoints;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

  Color get effectiveGridColor =>
      isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF1E2530);

  Color get effectiveHorizontalGridColor =>
      isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF18202C);

  @override
  void paint(Canvas canvas, Size size) {
    _drawGridLines(canvas, size);
    if (lane.points.isNotEmpty) {
      final path = _buildCurvePath(size);
      final linePaint =
          Paint()
            ..color = activeCyanColor
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2.0;
      canvas.drawPath(path, linePaint);

      final fillPath =
          Path.from(path)
            ..lineTo(size.width, size.height)
            ..lineTo(0.0, size.height)
            ..close();
      final fillPaint =
          Paint()
            ..shader = LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: <Color>[
                activeCyanColor.withValues(alpha: 0.18),
                activeCyanColor.withValues(alpha: 0.0),
              ],
            ).createShader(Offset.zero & size);
      canvas.drawPath(fillPath, fillPaint);
    }
    if (marqueeRect != null) {
      final rect = marqueeRect!;
      canvas.drawRect(
        rect,
        Paint()
          ..color = activeCyanColor.withValues(alpha: 0.14)
          ..style = PaintingStyle.fill,
      );
      canvas.drawRect(
        rect,
        Paint()
          ..color = activeCyanColor.withValues(alpha: 0.85)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 0.9,
      );
    }
    final liveBeat =
        resolvePlayheadBeat != null ? resolvePlayheadBeat!() : currentBeat;
    if (liveBeat != null && liveBeat >= 0.0) {
      final playheadX = beatToX(liveBeat);
      final playheadPaint =
          Paint()
            ..color = activeCyanColor
            ..strokeWidth = 1.6;
      canvas.drawLine(
        Offset(playheadX, 0.0),
        Offset(playheadX, size.height),
        playheadPaint,
      );
      final capPath =
          Path()
            ..moveTo(playheadX - 4.5, 0.0)
            ..lineTo(playheadX + 4.5, 0.0)
            ..lineTo(playheadX, 6.0)
            ..close();
      canvas.drawPath(capPath, Paint()..color = activeCyanColor);
    }
  }

  void _drawGridLines(Canvas canvas, Size size) {
    final gridPaint =
        Paint()
          ..color = effectiveGridColor
          ..strokeWidth = 0.8;
    final barBeats = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    final totalBars = (totalBeats / barBeats).ceil();
    for (int b = 0; b <= totalBars; b++) {
      final x = beatToX(b * barBeats);
      canvas.drawLine(Offset(x, 0.0), Offset(x, size.height), gridPaint);
    }
    final hGridPaint =
        Paint()
          ..color = effectiveHorizontalGridColor
          ..strokeWidth = 0.7;
    for (final frac in const <double>[0.25, 0.50, 0.75]) {
      final y = size.height * frac;
      canvas.drawLine(Offset(0.0, y), Offset(size.width, y), hGridPaint);
    }
  }

  Path _buildCurvePath(Size size) {
    final path = Path();
    final first = lane.points.first;
    final startX = beatToX(first.beat);
    final startY = valToY(first.value);
    path.moveTo(0.0, startY);
    path.lineTo(startX, startY);

    for (int i = 0; i < lane.points.length - 1; i++) {
      _appendSegmentPath(path, lane.points[i], lane.points[i + 1], size);
    }

    final last = lane.points.last;
    final lastY = valToY(last.value);
    path.lineTo(size.width, lastY);
    return path;
  }

  void _appendSegmentPath(
    Path path,
    AutomationPointData p0,
    AutomationPointData p1,
    Size size,
  ) {
    final x0 = beatToX(p0.beat);
    final y0 = valToY(p0.value);
    final x1 = beatToX(p1.beat);
    final y1 = valToY(p1.value);
    final shape = AutomationSpecCurveTag.fromRaw(p0.curveType);
    final effectiveTension =
        p0.tension.abs() > 1e-4 ? p0.tension : shape.seedMidpointTension;
    final tensionOffset = -effectiveTension * (size.height * 0.25);

    switch (shape) {
      case AutomationSpecCurveTag.step:
        path.lineTo(x1, y0);
        path.lineTo(x1, y1);
      case AutomationSpecCurveTag.lin:
        if (p0.tension.abs() > 0.05) {
          path.quadraticBezierTo(
            (x0 + x1) * 0.5,
            (((y0 + y1) * 0.5) + tensionOffset).clamp(2.0, size.height - 2.0),
            x1,
            y1,
          );
        } else {
          path.lineTo(x1, y1);
        }
      case AutomationSpecCurveTag.exp:
        if (p0.curveType.trim().toLowerCase().contains('log')) {
          path.quadraticBezierTo(
            x0 + (x1 - x0) * 0.25,
            (y1 + tensionOffset).clamp(2.0, size.height - 2.0),
            x1,
            y1,
          );
        } else {
          path.quadraticBezierTo(
            x0 + (x1 - x0) * 0.72,
            (((y0 + y1) * 0.5) + tensionOffset).clamp(2.0, size.height - 2.0),
            x1,
            y1,
          );
        }
      case AutomationSpecCurveTag.smooth:
        final midX = (x0 + x1) * 0.5;
        path.cubicTo(
          midX,
          (y0 + tensionOffset).clamp(2.0, size.height - 2.0),
          midX,
          (y1 + tensionOffset).clamp(2.0, size.height - 2.0),
          x1,
          y1,
        );
    }
  }

  @override
  bool shouldRepaint(covariant AutomationCurveCanvasPainter oldDelegate) {
    if (oldDelegate.isLightMode != isLightMode ||
        oldDelegate.currentBeat != currentBeat ||
        oldDelegate.marqueeRect != marqueeRect ||
        oldDelegate.totalBeats != totalBeats ||
        oldDelegate.beatsPerBar != beatsPerBar ||
        oldDelegate.lane.laneId != lane.laneId ||
        oldDelegate.lane.parameterPath != lane.parameterPath ||
        oldDelegate.lane.unit != lane.unit ||
        oldDelegate.lane.minValue != lane.minValue ||
        oldDelegate.lane.maxValue != lane.maxValue ||
        oldDelegate.lane.points.length != lane.points.length ||
        oldDelegate._snapshotPoints.length != lane.points.length) {
      return true;
    }
    for (int i = 0; i < lane.points.length; i++) {
      final oldPt = oldDelegate._snapshotPoints[i];
      final pt = lane.points[i];
      if (oldPt.beat != pt.beat ||
          oldPt.value != pt.value ||
          oldPt.curveType != pt.curveType ||
          oldPt.tension != pt.tension) {
        return true;
      }
    }
    return false;
  }
}

/// Synchronized bar/beat ruler painter aligned 1:1 with [AutomationLanesView]
/// beat projection (`beatToX`), showing bar numbers, beat subdivisions, and live playhead (`M40.3`).
class AutomationSyncedRulerPainter extends CustomPainter {
  const AutomationSyncedRulerPainter({
    required this.totalBeats,
    required this.beatsPerBar,
    required this.scrollStartBeat,
    this.pxPerBeat,
    required this.beatToX,
    this.currentBeat,
    this.resolvePlayheadBeat,
    super.repaint,
    required this.textColor,
    required this.tickColor,
    required this.accentColor,
  });

  final double totalBeats;
  final double beatsPerBar;
  final double scrollStartBeat;
  final double? pxPerBeat;
  final double Function(double) beatToX;
  final double? currentBeat;
  final double Function()? resolvePlayheadBeat;
  final Color textColor;
  final Color tickColor;
  final Color accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final bpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    final safeTotal = math.max(bpb, totalBeats);
    final totalBars = (safeTotal / bpb).ceil();
    final barTickPaint =
        Paint()
          ..color = tickColor
          ..strokeWidth = 0.9;
    final beatTickPaint =
        Paint()
          ..color = tickColor.withValues(alpha: 0.45)
          ..strokeWidth = 0.7;
    final approxBarPx =
        pxPerBeat != null && pxPerBeat! > 0.0
            ? pxPerBeat! * bpb
            : (size.width / math.max(1, totalBars));
    final barLabelStep =
        approxBarPx >= 40.0
            ? 1
            : (approxBarPx >= 20.0 ? 2 : (approxBarPx >= 10.0 ? 4 : 8));
    final showBeatTicks = approxBarPx >= 48.0;
    final startBar =
        pxPerBeat != null && pxPerBeat! > 0.0
            ? math.max(0, (scrollStartBeat / bpb).floor())
            : 0;
    final maxVisibleBeat =
        pxPerBeat != null && pxPerBeat! > 0.0
            ? scrollStartBeat + (size.width / pxPerBeat!) + bpb
            : safeTotal;
    final endBar = math.min(totalBars, (maxVisibleBeat / bpb).ceil());
    for (int bar = startBar; bar <= endBar; bar++) {
      final barBeat = bar * bpb;
      final x = beatToX(barBeat);
      if (x < -1.0 || x > size.width + 1.0) continue;
      canvas.drawLine(
        Offset(x, size.height - 10.0),
        Offset(x, size.height),
        barTickPaint,
      );
      if (bar % barLabelStep == 0 && x + 18.0 <= size.width + 8.0) {
        final tp = TextPainter(
          text: TextSpan(
            text: '${bar + 1}',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              color: textColor,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          textDirection: TextDirection.ltr,
        )..layout();
        tp.paint(canvas, Offset(x + 3.0, 2.5));
      }
      if (showBeatTicks && bar < endBar) {
        final beatsCount = bpb.floor();
        for (int sub = 1; sub < beatsCount; sub++) {
          final sx = beatToX(barBeat + sub);
          if (sx >= 0.0 && sx <= size.width) {
            canvas.drawLine(
              Offset(sx, size.height - 4.5),
              Offset(sx, size.height),
              beatTickPaint,
            );
          }
        }
      }
    }
    final liveBeat =
        resolvePlayheadBeat != null ? resolvePlayheadBeat!() : currentBeat;
    if (liveBeat != null && liveBeat >= 0.0) {
      final phX = beatToX(liveBeat);
      if (phX >= -6.0 && phX <= size.width + 6.0) {
        final tri =
            Path()
              ..moveTo(phX - 4.0, size.height - 7.0)
              ..lineTo(phX + 4.0, size.height - 7.0)
              ..lineTo(phX, size.height)
              ..close();
        canvas.drawPath(tri, Paint()..color = accentColor);
      }
    }
  }

  @override
  bool shouldRepaint(covariant AutomationSyncedRulerPainter oldDelegate) =>
      oldDelegate.totalBeats != totalBeats ||
      oldDelegate.beatsPerBar != beatsPerBar ||
      oldDelegate.scrollStartBeat != scrollStartBeat ||
      oldDelegate.pxPerBeat != pxPerBeat ||
      oldDelegate.currentBeat != currentBeat ||
      oldDelegate.textColor != textColor ||
      oldDelegate.tickColor != tickColor ||
      oldDelegate.accentColor != accentColor;
}

extension _AutomationSyncedRulerRowExt on _AutomationLanesViewState {
  Widget _buildSyncedRulerRow(
    AutomationLaneData lane,
    StudioThemeData studioTheme,
  ) {
    final isLightMode = _isLightTheme(studioTheme);
    final accent =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return SizedBox(
      height: 18.0,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints box) {
          final w = math.max(box.maxWidth, 1.0);
          return GestureDetector(
            key: ValueKey<String>(
              lane.laneId == widget.lanes.first.laneId
                  ? 'automation_synced_bar_beat_ruler'
                  : 'automation_synced_bar_beat_ruler_${lane.laneId}',
            ),
            behavior: HitTestBehavior.opaque,
            onTapDown: (TapDownDetails d) {
              widget.onSeekBeat?.call(_xToBeat(d.localPosition.dx, w));
            },
            onHorizontalDragUpdate: (DragUpdateDetails d) {
              widget.onSeekBeat?.call(_xToBeat(d.localPosition.dx, w));
            },
            child: Container(
              color: studioTheme.surface.withValues(alpha: 0.72),
              child: RepaintBoundary(
                child: CustomPaint(
                  size: Size(w, 18.0),
                  painter: AutomationSyncedRulerPainter(
                    totalBeats: widget.totalTimelineBeats,
                    beatsPerBar: widget.beatsPerBar,
                    scrollStartBeat: widget.scrollStartBeat,
                    pxPerBeat: widget.pxPerBeat,
                    beatToX: (double b) => _beatToX(b, w),
                    currentBeat: widget.currentBeat,
                    resolvePlayheadBeat: widget.resolvePlayheadBeat,
                    repaint: widget.playheadRepaint,
                    textColor: studioTheme.secondaryText,
                    tickColor: studioTheme.divider,
                    accentColor: accent,
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}
