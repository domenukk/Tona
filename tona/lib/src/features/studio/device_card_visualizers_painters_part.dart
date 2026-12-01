part of 'device_card_visualizers.dart';

// ---------------------------------------------------------------------------
// Painters for Device Card Visualizers
// ---------------------------------------------------------------------------

class SamplerMiniWaveformPainter extends CustomPainter {
  const SamplerMiniWaveformPainter({
    required this.peaks,
    required this.startNorm,
    required this.endNorm,
    required this.sliceCount,
    required this.activeSlice,
    required this.accentColor,
    this.isLightMode = false,
  });
  final List<double> peaks;
  final double startNorm, endNorm;
  final int sliceCount, activeSlice;
  final Color accentColor;
  final bool isLightMode;
  Color get effectiveAccentColor =>
      isLightMode && accentColor.computeLuminance() > 0.35
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;
  Color get effectiveSliceMarkerColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final activeAccent = effectiveAccentColor, midY = size.height * 0.5;
    final startX = (startNorm * size.width).clamp(0.0, size.width),
        endX = (endNorm * size.width).clamp(startX + 2.0, size.width);
    canvas.drawRect(
      Rect.fromLTRB(startX, 0.0, endX, size.height),
      Paint()..color = activeAccent.withValues(alpha: 0.10),
    );
    if (peaks.isNotEmpty) {
      final binW = size.width / peaks.length;
      for (int i = 0; i < peaks.length; i++) {
        final x = (i + 0.5) * binW,
            inWindow = x >= startX && x <= endX,
            amp = peaks[i].abs().clamp(0.05, 1.0);
        final topY = (midY - amp * midY * 0.88).clamp(1.0, size.height - 1.0),
            botY = (midY + amp * midY * 0.88).clamp(
              topY + 1.0,
              size.height - 1.0,
            );
        canvas.drawLine(
          Offset(x, topY),
          Offset(x, botY),
          Paint()
            ..color = activeAccent.withValues(alpha: inWindow ? 0.88 : 0.25)
            ..strokeWidth = math.max(1.0, binW * 0.65),
        );
      }
    }
    final slices = sliceCount.clamp(1, 64),
        sliceW = (endX - startX) / slices,
        sliceAmber = effectiveSliceMarkerColor;
    final markerPaint =
        Paint()
          ..color = sliceAmber.withValues(alpha: 0.55)
          ..strokeWidth = 0.8;
    for (int s = 1; s < slices; s++) {
      final sx = startX + s * sliceW;
      canvas.drawLine(
        Offset(sx, 2.0),
        Offset(sx, size.height - 2.0),
        markerPaint,
      );
    }
    if (activeSlice >= 0 && activeSlice < slices) {
      canvas.drawRect(
        Rect.fromLTWH(startX + activeSlice * sliceW, 0.0, sliceW, size.height),
        Paint()..color = sliceAmber.withValues(alpha: 0.24),
      );
    }
  }

  @override
  bool shouldRepaint(covariant SamplerMiniWaveformPainter oldDelegate) =>
      oldDelegate.startNorm != startNorm ||
      oldDelegate.endNorm != endNorm ||
      oldDelegate.sliceCount != sliceCount ||
      oldDelegate.activeSlice != activeSlice ||
      oldDelegate.peaks != peaks ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

class ParametricEqMiniPainter extends CustomPainter {
  const ParametricEqMiniPainter({
    required this.bands,
    required this.fallbackFreqHz,
    required this.fallbackGainDb,
    required this.spectrum64,
    required this.accentColor,
    this.bandShapes,
    this.activeBandIndex,
    this.isLightMode = false,
  });

  final List<EqBandLens> bands;
  final List<EqBandShape>? bandShapes;
  final double fallbackFreqHz;
  final double fallbackGainDb;
  final List<double> spectrum64;
  final Color accentColor;
  final int? activeBandIndex;
  final bool isLightMode;

  EqBandShape shapeForBand(int index) {
    final override = bandShapes;
    if (override != null && index >= 0 && index < override.length) {
      return override[index];
    }
    if (index >= 0 && index < bands.length) {
      final b = bands[index], def = EqBandShape.defaultForBand(b.band);
      return b.shape.isNotEmpty
          ? EqBandShape.fromWireTag(b.shape, fallback: def)
          : def;
    }
    return EqBandShape.bell;
  }

  /// Evaluates total composite response across all EQ bands in `dB` at [freqHz].
  double evaluateCompositeDb(double freqHz) {
    if (bands.isEmpty) {
      return EqBandShape.responseDb(
        shape: EqBandShape.bell,
        freqHz: freqHz,
        centerHz: fallbackFreqHz,
        gainDb: fallbackGainDb,
        q: 1.0,
      );
    }
    double total = 0.0;
    for (int i = 0; i < bands.length; i++) {
      final b = bands[i];
      total += EqBandShape.responseDb(
        shape: shapeForBand(i),
        freqHz: freqHz,
        centerHz: b.freqHz,
        gainDb: b.gainDb,
        q: b.q,
      );
    }
    return total.clamp(-30.0, 24.0);
  }

  Color get effectiveAccentColor =>
      (isLightMode && accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final midY = size.height * 0.5, activeAccent = effectiveAccentColor;
    canvas.drawLine(
      Offset(0.0, midY),
      Offset(size.width, midY),
      Paint()
        ..color = activeAccent.withValues(alpha: 0.14)
        ..strokeWidth = 0.6,
    );
    if (spectrum64.isNotEmpty) {
      final barW = size.width / spectrum64.length,
          fftPaint = Paint()..color = activeAccent.withValues(alpha: 0.18);
      for (int i = 0; i < spectrum64.length; i++) {
        final h = (spectrum64[i].clamp(0.0, 1.0) * size.height * 0.85).clamp(
          1.0,
          size.height,
        );
        canvas.drawRect(
          Rect.fromLTWH(i * barW, size.height - h, barW, h),
          fftPaint,
        );
      }
    }
    final curve = Path();
    for (int x = 0; x <= 48; x++) {
      final t = x / 48.0, freq = 20.0 * math.pow(1000.0, t).toDouble();
      final py = (midY - (evaluateCompositeDb(freq) / 18.0) * (midY - 3.0))
          .clamp(2.0, size.height - 2.0);
      if (x == 0) {
        curve.moveTo(0.0, py);
      } else {
        curve.lineTo(t * size.width, py);
      }
    }
    canvas.drawPath(
      curve,
      Paint()
        ..color = activeAccent
        ..strokeWidth = 1.6
        ..style = PaintingStyle.stroke,
    );
    final nodeColor =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    for (int i = 0; i < bands.length; i++) {
      final b = bands[i], shape = shapeForBand(i);
      final bx = ((math.log(b.freqHz.clamp(20.0, 20000.0) / 20.0) /
                      math.log(1000.0))
                  .clamp(0.0, 1.0) *
              size.width)
          .clamp(3.0, size.width - 3.0);
      final nodeDb =
          (shape == EqBandShape.hpf ||
                  shape == EqBandShape.lpf ||
                  shape == EqBandShape.notch)
              ? evaluateCompositeDb(b.freqHz)
              : b.gainDb;
      final by = (midY - (nodeDb / 18.0) * (midY - 3.0)).clamp(
        3.0,
        size.height - 3.0,
      );
      canvas.drawCircle(
        Offset(bx, by),
        activeBandIndex == i ? 3.8 : 2.6,
        Paint()..color = activeBandIndex == i ? activeAccent : nodeColor,
      );
    }
  }

  @override
  bool shouldRepaint(covariant ParametricEqMiniPainter oldDelegate) =>
      oldDelegate.fallbackFreqHz != fallbackFreqHz ||
      oldDelegate.fallbackGainDb != fallbackGainDb ||
      oldDelegate.bands != bands ||
      oldDelegate.bandShapes != bandShapes ||
      oldDelegate.activeBandIndex != activeBandIndex ||
      oldDelegate.spectrum64 != spectrum64 ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

/// Studio-grade multi-voice stereo chorus & phase-modulation wave visualizer (`M40.8g`).
class StereoChorusModulationPainter extends CustomPainter {
  const StereoChorusModulationPainter({
    required this.rateNorm,
    required this.depthNorm,
    required this.mixNorm,
    required this.phaseRad,
    required this.accentColor,
    this.isFrozen = false,
    this.isLightMode = false,
  });
  final double rateNorm, depthNorm, mixNorm, phaseRad;
  final Color accentColor;
  final bool isFrozen, isLightMode;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final midY = size.height * 0.5,
        mono = isLightMode ? const Color(0xFF475569) : const Color(0xFF94A3B8);
    final leadStroke = Color.lerp(mono, accentColor, isFrozen ? 0.0 : 0.45)!;
    canvas.drawLine(
      Offset(0.0, midY),
      Offset(size.width, midY),
      Paint()
        ..color = mono.withValues(alpha: 0.16)
        ..strokeWidth = 0.6,
    );
    final cycles = 1.25 + rateNorm.clamp(0.0, 1.0) * 2.55,
        amp = (0.16 + depthNorm.clamp(0.0, 1.0) * 0.62) * (midY - 3.5);
    final mix = mixNorm.clamp(0.0, 1.0),
        spread = 0.45 + mix * 1.25,
        tPhase =
            isFrozen
                ? 0.0
                : phaseRad * (0.65 + rateNorm.clamp(0.0, 1.0) * 1.35);
    const voices = <
      ({
        double detune,
        double ampMul,
        double phaseMul,
        double width,
        bool primary,
      })
    >[
      (detune: 0.96, ampMul: 0.72, phaseMul: -1.0, width: 1.0, primary: false),
      (detune: 1.04, ampMul: 0.84, phaseMul: 1.0, width: 1.15, primary: false),
      (detune: 1.00, ampMul: 1.00, phaseMul: 0.0, width: 1.5, primary: true),
    ];
    for (final v in voices) {
      final p = Path();
      for (int i = 0; i <= 56; i++) {
        final t = i / 56.0,
            angle =
                t * math.pi * 2.0 * cycles * v.detune +
                tPhase +
                v.phaseMul * spread;
        final y = (midY - math.sin(angle) * amp * v.ampMul).clamp(
          2.0,
          size.height - 2.0,
        );
        if (i == 0) {
          p.moveTo(0.0, y);
        } else {
          p.lineTo(t * size.width, y);
        }
      }
      final alpha =
          isFrozen
              ? (v.primary ? 0.36 : 0.18)
              : (v.primary ? 0.88 : (0.24 + 0.34 * mix));
      canvas.drawPath(
        p,
        Paint()
          ..color = (v.primary ? leadStroke : mono).withValues(alpha: alpha)
          ..strokeWidth = v.width
          ..strokeCap = StrokeCap.round
          ..style = PaintingStyle.stroke,
      );
    }
  }

  @override
  bool shouldRepaint(covariant StereoChorusModulationPainter old) =>
      old.rateNorm != rateNorm ||
      old.depthNorm != depthNorm ||
      old.mixNorm != mixNorm ||
      old.phaseRad != phaseRad ||
      old.accentColor != accentColor ||
      old.isFrozen != isFrozen ||
      old.isLightMode != isLightMode;
}
