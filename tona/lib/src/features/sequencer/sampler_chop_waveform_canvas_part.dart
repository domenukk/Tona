part of 'sampler_chop_widgets.dart';

/// Renders the 128-bin PCM waveform envelope, start/end trim brackets, slice grid,
/// and directional slice playhead cursor (sweeping right-to-left on `.rev` steps).
class SamplerWaveformSlicePainter extends CustomPainter {
  const SamplerWaveformSlicePainter({
    required this.peaks,
    required this.sliceCount,
    required this.startRatio,
    required this.endRatio,
    required this.selectedSlice,
    required this.playingSlice,
    this.playingSliceReversed = false,
    this.playingSubSliceProgress = 0.0,
    this.minMaxPeaks,
    this.loopStartRatio = 0.0,
    this.loopEndRatio = 1.0,
    this.fadeInRatio = 0.0,
    this.fadeOutRatio = 0.0,
    this.sliceMarkers = const <double>[],
    this.backgroundColor = AppConstants.canvasSurface,
  });

  final List<double> peaks;
  final int sliceCount;
  final double startRatio;
  final double endRatio;
  final int selectedSlice;
  final int? playingSlice;
  final bool playingSliceReversed;
  final double playingSubSliceProgress;
  final List<WaveformMinMaxPeak>? minMaxPeaks;
  final double loopStartRatio;
  final double loopEndRatio;
  final double fadeInRatio;
  final double fadeOutRatio;
  final List<double> sliceMarkers;
  final Color backgroundColor;

  @override
  void paint(Canvas canvas, Size size) {
    _paintBackground(canvas, size);

    final startX = (startRatio.clamp(0.0, 1.0)) * size.width;
    final endX = (endRatio.clamp(0.0, 1.0)) * size.width;
    final activeWidth = (endX - startX).clamp(1.0, size.width);
    final clampedSlices = sliceCount.clamp(1, 64);
    final sliceWidth = activeWidth / clampedSlices;

    _paintTrimShades(canvas, size, startX, endX);
    _paintSelectedAndPlayingSlices(canvas, size, clampedSlices);
    _paintWaveform(canvas, size, startX, endX);
    _paintSliceGrid(canvas, size, startX, sliceWidth, clampedSlices);
    _paintFadeRamps(canvas, size, startX, endX, activeWidth);
    _paintLoopHandles(canvas, size);
    _paintTrimHandles(canvas, size, startX, endX);
  }

  void _paintBackground(Canvas canvas, Size size) {
    final bgPaint = Paint()..color = backgroundColor;
    canvas.drawRRect(
      RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(6.0)),
      bgPaint,
    );
  }

  void _paintTrimShades(Canvas canvas, Size size, double startX, double endX) {
    final trimShadePaint = Paint()..color = trimmedShadeColor;
    if (startX > 0.5) {
      canvas.drawRect(Rect.fromLTWH(0, 0, startX, size.height), trimShadePaint);
    }
    if (endX < size.width - 0.5) {
      canvas.drawRect(
        Rect.fromLTWH(endX, 0, size.width - endX, size.height),
        trimShadePaint,
      );
    }
  }

  (double, double) resolveSliceBoundsPx(Size size, int sliceIdx) {
    if (sliceMarkers.isNotEmpty &&
        sliceIdx >= 0 &&
        sliceIdx < sliceMarkers.length) {
      final leftRatio = sliceMarkers[sliceIdx].clamp(0.0, 1.0);
      final rightRatio = (sliceIdx + 1 < sliceMarkers.length
              ? sliceMarkers[sliceIdx + 1]
              : endRatio)
          .clamp(leftRatio, 1.0);
      return (
        leftRatio * size.width,
        math.max(1.0, (rightRatio - leftRatio) * size.width),
      );
    }
    final startX = (startRatio.clamp(0.0, 1.0)) * size.width;
    final endX = (endRatio.clamp(0.0, 1.0)) * size.width;
    final activeWidth = (endX - startX).clamp(1.0, size.width);
    final clampedSlices = sliceCount.clamp(1, 64);
    final sliceWidth = activeWidth / clampedSlices;
    return (startX + sliceIdx * sliceWidth, sliceWidth);
  }

  void _paintSelectedAndPlayingSlices(
    Canvas canvas,
    Size size,
    int clampedSlices,
  ) {
    if (selectedSlice >= 0 && selectedSlice < clampedSlices) {
      final (selLeft, selWidth) = resolveSliceBoundsPx(size, selectedSlice);
      final selPaint = Paint()..color = activeCyanColor.withValues(alpha: 0.14);
      canvas.drawRect(
        Rect.fromLTWH(selLeft, 0, selWidth, size.height),
        selPaint,
      );
    }

    if (playingSlice != null &&
        playingSlice! >= 0 &&
        playingSlice! < clampedSlices) {
      final (sliceLeft, curSliceWidth) = resolveSliceBoundsPx(
        size,
        playingSlice!,
      );
      final playColor =
          playingSliceReversed ? activeLavenderColor : activeGreenColor;
      final playPaint = Paint()..color = playColor.withValues(alpha: 0.22);
      canvas.drawRect(
        Rect.fromLTWH(sliceLeft, 0, curSliceWidth, size.height),
        playPaint,
      );

      final frac = playingSubSliceProgress.clamp(0.0, 1.0);
      final cursorX =
          sliceLeft +
          (playingSliceReversed ? (1.0 - frac) : frac) * curSliceWidth;
      final cursorPaint =
          Paint()
            ..color = playColor
            ..strokeWidth = 2.0;
      canvas.drawLine(
        Offset(cursorX, 0),
        Offset(cursorX, size.height),
        cursorPaint,
      );
    }
  }

  void _paintWaveform(Canvas canvas, Size size, double startX, double endX) {
    final midY = size.height * 0.5;
    if ((minMaxPeaks != null && minMaxPeaks!.isNotEmpty) || peaks.isNotEmpty) {
      _paintWaveformBars(canvas, size, startX, endX, midY);
    } else {
      _paintGraticule(canvas, size, midY);
    }
  }

  void _paintWaveformBars(
    Canvas canvas,
    Size size,
    double startX,
    double endX,
    double midY,
  ) {
    final activeBarPaint = Paint()..color = activeWaveformColor;
    final trimmedBarPaint = Paint()..color = trimmedWaveformColor;
    if (minMaxPeaks != null && minMaxPeaks!.isNotEmpty) {
      final mPeaks = minMaxPeaks!;
      final binWidth = size.width / mPeaks.length;
      final rmsPaint = Paint()..color = activeTealColor.withValues(alpha: 0.7);

      for (int i = 0; i < mPeaks.length; i++) {
        final x = i * binWidth;
        final inActiveRegion = x >= startX && x <= endX;
        final p = mPeaks[i];
        final topY = midY - (p.max.clamp(0.0, 1.0) * (size.height * 0.44));
        final botY = midY - (p.min.clamp(-1.0, 0.0) * (size.height * 0.44));
        final barHeight = (botY - topY).clamp(1.0, size.height);
        final w = (binWidth - 0.5).clamp(1.0, binWidth);

        canvas.drawRect(
          Rect.fromLTWH(x, topY, w, barHeight),
          inActiveRegion ? activeBarPaint : trimmedBarPaint,
        );

        if (p.rms > 0.02 && inActiveRegion) {
          final rmsH = (p.rms * (size.height * 0.44) * 2.0).clamp(
            1.0,
            barHeight,
          );
          canvas.drawRect(
            Rect.fromLTWH(x, midY - rmsH * 0.5, w, rmsH),
            rmsPaint,
          );
        }
      }
      return;
    }

    final binWidth = size.width / peaks.length;
    for (int i = 0; i < peaks.length; i++) {
      final x = i * binWidth;
      final inActiveRegion = x >= startX && x <= endX;
      final amp = peaks[i].clamp(0.04, 1.0) * (size.height * 0.43);
      canvas.drawRect(
        Rect.fromLTWH(
          x,
          midY - amp,
          (binWidth - 1.0).clamp(1.0, binWidth),
          amp * 2.0,
        ),
        inActiveRegion ? activeBarPaint : trimmedBarPaint,
      );
    }
  }

  void _paintGraticule(Canvas canvas, Size size, double midY) {
    final graticulePaint =
        Paint()
          ..color = graticuleLineColor
          ..strokeWidth = 1.0;
    canvas.drawLine(Offset(0, midY), Offset(size.width, midY), graticulePaint);
  }

  void _paintSliceGrid(
    Canvas canvas,
    Size size,
    double startX,
    double sliceWidth,
    int clampedSlices,
  ) {
    final endX = (endRatio.clamp(0.0, 1.0)) * size.width;
    if (sliceMarkers.isNotEmpty) {
      final markerLinePaint =
          Paint()
            ..color = activeTealColor.withValues(alpha: 0.75)
            ..strokeWidth = 1.2;
      final markerFlagPaint = Paint()..color = activeTealColor;

      for (int s = 0; s < sliceMarkers.length; s++) {
        final mx = (sliceMarkers[s].clamp(0.0, 1.0)) * size.width;
        final nextX =
            (s + 1 < sliceMarkers.length)
                ? (sliceMarkers[s + 1].clamp(0.0, 1.0)) * size.width
                : endX;
        canvas.drawLine(
          Offset(mx, 0),
          Offset(mx, size.height),
          markerLinePaint,
        );
        final flagPath =
            Path()
              ..moveTo(mx - 4.5, 0)
              ..lineTo(mx + 4.5, 0)
              ..lineTo(mx, 7.5)
              ..close();
        canvas.drawPath(flagPath, markerFlagPaint);
        _paintSliceLabel(canvas, s, mx, nextX);
      }
    } else {
      final gridPaint =
          Paint()
            ..color = activeTealColor.withValues(alpha: 0.42)
            ..strokeWidth = 1.0;
      for (int s = 0; s <= clampedSlices; s++) {
        final sx = startX + s * sliceWidth;
        canvas.drawLine(Offset(sx, 0), Offset(sx, size.height), gridPaint);
        if (s < clampedSlices) {
          _paintSliceLabel(canvas, s, sx, sx + sliceWidth);
        }
      }
    }
  }

  double get sliceLabelPillBorderWidth => 0.8;

  bool get _isLightBg => backgroundColor.computeLuminance() > 0.45;
  bool get isLightMode => _isLightBg;

  Color get activeCyanColor =>
      _isLightBg ? const Color(0xFF0369A1) : AppConstants.accentCyan;
  Color get activeWaveformColor => activeCyanColor;
  Color get activeTealColor =>
      _isLightBg ? const Color(0xFF0F766E) : AppConstants.accentTeal;
  Color get activeAmberColor =>
      _isLightBg ? const Color(0xFFB45309) : AppConstants.accentAmber;
  Color get activeLavenderColor =>
      _isLightBg ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
  Color get activeRoseColor =>
      _isLightBg ? const Color(0xFFBE123C) : AppConstants.accentRose;
  Color get activeGreenColor =>
      _isLightBg ? const Color(0xFF15803D) : AppConstants.statusGreen;
  Color get trimmedShadeColor =>
      _isLightBg
          ? const Color(0xFFE2E8F0).withValues(alpha: 0.65)
          : Colors.black.withValues(alpha: 0.38);
  Color get trimmedWaveformColor =>
      _isLightBg
          ? const Color(0xFF64748B).withValues(alpha: 0.45)
          : AppConstants.mutedText.withValues(alpha: 0.35);
  Color get graticuleLineColor =>
      _isLightBg
          ? const Color(0xFF94A3B8).withValues(alpha: 0.55)
          : AppConstants.subtleDivider.withValues(alpha: 0.5);

  bool canFitSliceLabelPill(
    double leftX,
    double padX,
    double pillW,
    double rightX,
  ) => leftX + padX + pillW <= rightX - 5.0;

  TextStyle buildSliceLabelTextStyle(int s) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: 10.0,
    height: 1.0,
    fontWeight: FontWeight.w700,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    color: s == selectedSlice ? activeAmberColor : activeTealColor,
  );

  void _paintSliceLabel(Canvas canvas, int s, double leftX, double rightX) {
    final padX = s == 0 ? 12.0 : 5.5;
    final isSel = s == selectedSlice;
    final tp = TextPainter(
      text: TextSpan(text: '$s', style: buildSliceLabelTextStyle(s)),
      textDirection: TextDirection.ltr,
    )..layout();
    final pillW = tp.width + 6.0;
    if (!canFitSliceLabelPill(leftX, padX, pillW, rightX)) return;
    final rrect = RRect.fromRectAndRadius(
      Rect.fromLTWH(leftX + padX, 2.0, pillW, 13.0),
      const Radius.circular(3.0),
    );
    canvas.drawRRect(
      rrect,
      Paint()
        ..color =
            _isLightBg ? const Color(0xF2F8FAFC) : const Color(0xE6111622),
    );
    canvas.drawRRect(
      rrect,
      Paint()
        ..color = (isSel ? activeAmberColor : activeTealColor).withValues(
          alpha: 0.65,
        )
        ..style = PaintingStyle.stroke
        ..strokeWidth = sliceLabelPillBorderWidth,
    );
    tp.paint(canvas, Offset(leftX + padX + 3.0, 3.5));
  }

  void _paintFadeRamps(
    Canvas canvas,
    Size size,
    double startX,
    double endX,
    double activeWidth,
  ) {
    if (fadeInRatio > 0.001) {
      final fadeLength = activeWidth * fadeInRatio.clamp(0.0, 0.5);
      final fadeInX = (startX + fadeLength).clamp(startX, endX);
      final fadeInPaint =
          Paint()
            ..color = activeCyanColor.withValues(alpha: 0.65)
            ..strokeWidth = 1.5
            ..style = PaintingStyle.stroke;
      canvas.drawLine(
        Offset(startX, size.height),
        Offset(fadeInX, 0),
        fadeInPaint,
      );
      canvas.drawCircle(
        Offset(fadeInX, 5.0),
        4.0,
        Paint()..color = activeCyanColor,
      );
    }

    if (fadeOutRatio > 0.001) {
      final fadeLength = activeWidth * fadeOutRatio.clamp(0.0, 0.5);
      final fadeOutX = (endX - fadeLength).clamp(startX, endX);
      final fadeOutPaint =
          Paint()
            ..color = activeRoseColor.withValues(alpha: 0.65)
            ..strokeWidth = 1.5
            ..style = PaintingStyle.stroke;
      canvas.drawLine(
        Offset(fadeOutX, 0),
        Offset(endX, size.height),
        fadeOutPaint,
      );
      canvas.drawCircle(
        Offset(fadeOutX, 5.0),
        4.0,
        Paint()..color = activeRoseColor,
      );
    }
  }

  void _paintLoopHandles(Canvas canvas, Size size) {
    if (loopStartRatio > 0.001 || loopEndRatio < 0.999) {
      final loopStartX = (loopStartRatio.clamp(0.0, 1.0)) * size.width;
      final loopEndX = (loopEndRatio.clamp(0.0, 1.0)) * size.width;
      final loopPaint =
          Paint()
            ..color = activeLavenderColor.withValues(alpha: 0.75)
            ..strokeWidth = 1.4;
      canvas.drawLine(
        Offset(loopStartX, 0),
        Offset(loopStartX, size.height),
        loopPaint,
      );
      canvas.drawLine(
        Offset(loopEndX, 0),
        Offset(loopEndX, size.height),
        loopPaint,
      );

      final loopTabPaint = Paint()..color = activeLavenderColor;
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(loopStartX, size.height - 12.0, 8.0, 12.0),
          const Radius.circular(2.0),
        ),
        loopTabPaint,
      );
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(
            (loopEndX - 8.0).clamp(0.0, size.width - 8.0),
            size.height - 12.0,
            8.0,
            12.0,
          ),
          const Radius.circular(2.0),
        ),
        loopTabPaint,
      );
    }
  }

  void _paintTrimHandles(Canvas canvas, Size size, double startX, double endX) {
    final handlePaint =
        Paint()
          ..color = activeAmberColor
          ..strokeWidth = 2.2;
    canvas.drawLine(
      Offset(startX, 0),
      Offset(startX, size.height),
      handlePaint,
    );
    canvas.drawLine(Offset(endX, 0), Offset(endX, size.height), handlePaint);

    final handleTabPaint = Paint()..color = activeAmberColor;
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(startX, 0, 10.0, 16.0),
        const Radius.circular(2.0),
      ),
      handleTabPaint,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(
          (endX - 10.0).clamp(0.0, size.width - 10.0),
          0,
          10.0,
          16.0,
        ),
        const Radius.circular(2.0),
      ),
      handleTabPaint,
    );
  }

  static bool _doubleListEquals(List<double> a, List<double> b) {
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  @override
  bool shouldRepaint(covariant SamplerWaveformSlicePainter oldDelegate) =>
      oldDelegate.backgroundColor != backgroundColor ||
      !_doubleListEquals(oldDelegate.peaks, peaks) ||
      oldDelegate.minMaxPeaks != minMaxPeaks ||
      oldDelegate.sliceCount != sliceCount ||
      oldDelegate.startRatio != startRatio ||
      oldDelegate.endRatio != endRatio ||
      oldDelegate.loopStartRatio != loopStartRatio ||
      oldDelegate.loopEndRatio != loopEndRatio ||
      oldDelegate.fadeInRatio != fadeInRatio ||
      oldDelegate.fadeOutRatio != fadeOutRatio ||
      !_doubleListEquals(oldDelegate.sliceMarkers, sliceMarkers) ||
      oldDelegate.selectedSlice != selectedSlice ||
      oldDelegate.playingSlice != playingSlice ||
      oldDelegate.playingSliceReversed != playingSliceReversed ||
      oldDelegate.playingSubSliceProgress != playingSubSliceProgress;
}
