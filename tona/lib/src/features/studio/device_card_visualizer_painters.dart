import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';

Color _daylightAccent(Color c, bool isLight) =>
    isLight && c.computeLuminance() > 0.35
        ? Color.lerp(c, const Color(0xFF0F172A), 0.38)!
        : c;

Color _frozenOrDaylightAccent(Color c, bool isFrozen, bool isLight) =>
    isFrozen
        ? Color.lerp(c, const Color(0xFF565E70), 0.72)!
        : _daylightAccent(c, isLight);

Paint _strokePaint(Color c, double w) =>
    Paint()
      ..color = c
      ..strokeWidth = w
      ..style = PaintingStyle.stroke;

/// 3D Wavetable + Live PCM Oscilloscope + ADSR Envelope Overlay Painter.
class Wavetable3DOscilloscopePainter extends CustomPainter {
  const Wavetable3DOscilloscopePainter({
    required this.drive,
    this.wavetablePos = 0.35,
    this.adsrLens,
    this.scopeSamples = const <double>[],
    this.isLightMode = false,
  });

  final double drive, wavetablePos;
  final TrackAdsrLens? adsrLens;
  final List<double> scopeSamples;
  final bool isLightMode;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
  Color get activeAmberColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final cyan = activeCyanColor, amber = activeAmberColor;
    for (int layer = 0; layer < 3; layer++) {
      final frac = layer / 2.0;
      final col = Color.lerp(
        cyan,
        amber,
        frac,
      )!.withValues(alpha: 0.25 + frac * 0.25);
      final paint = _strokePaint(col, 1.1);
      final path = Path();
      final yCenter = h * (0.28 + frac * 0.44);
      for (int x = 0; x <= 28; x++) {
        final t = x / 28.0, px = t * w;
        final n = scopeSamples.length;
        final sampleMod =
            n == 0 ? 0.0 : scopeSamples[(x * n ~/ 29).clamp(0, n - 1)] * 0.35;
        final wave =
            math.sin(t * math.pi * 2.0 + layer * 0.45 + wavetablePos * 3.14) +
            (drive + 0.2) * 0.45 * math.sin(t * math.pi * 6.0) +
            sampleMod;
        final py = (yCenter - wave * h * 0.16).clamp(2.0, h - 2.0);
        x == 0 ? path.moveTo(px, py) : path.lineTo(px, py);
      }
      canvas.drawPath(path, paint);
    }

    if (scopeSamples.isNotEmpty) {
      final scopePath = Path();
      final midY = h * 0.5, n = scopeSamples.length;
      for (int i = 0; i < n; i++) {
        final px = (n == 1 ? 0.5 : i / (n - 1)) * w;
        final py = (midY - scopeSamples[i].clamp(-1.0, 1.0) * h * 0.40).clamp(
          2.0,
          h - 2.0,
        );
        i == 0 ? scopePath.moveTo(px, py) : scopePath.lineTo(px, py);
      }
      canvas.drawPath(
        scopePath,
        _strokePaint(cyan.withValues(alpha: 0.95), 1.6),
      );
    }

    if (adsrLens != null) {
      final a = (adsrLens!.attackMs / 1000.0).clamp(0.001, 5.0);
      final d = (adsrLens!.decayMs / 1000.0).clamp(0.01, 5.0);
      final s = adsrLens!.sustain.clamp(0.0, 1.0);
      final r = (adsrLens!.releaseMs / 1000.0).clamp(0.01, 8.0);
      final total = (a + d + r + 0.35).clamp(0.1, 18.0);
      final ax = ((a / total) * w).clamp(3.0, w * 0.35);
      final dx = (ax + (d / total) * w).clamp(ax + 3.0, w * 0.65);
      final sx = (w - (r / total) * w).clamp(dx + 4.0, w - 3.0);
      final sy = (h - 2.0 - s * (h - 5.0)).clamp(3.0, h - 2.0);
      final envStroke =
          Path()
            ..moveTo(0.0, h - 2.0)
            ..lineTo(ax, 3.0)
            ..lineTo(dx, sy)
            ..lineTo(sx, sy)
            ..lineTo(w, h - 2.0);
      final envFill = Path.from(envStroke)..close();
      canvas.drawPath(envFill, Paint()..color = amber.withValues(alpha: 0.16));
      canvas.drawPath(envStroke, _strokePaint(amber, 1.4));
    }

    final hx = (drive * (w - 8.0) + 4.0).clamp(4.0, w - 4.0);
    final hy = ((1.0 - wavetablePos) * (h - 8.0) + 4.0).clamp(4.0, h - 4.0);
    canvas.drawCircle(Offset(hx, hy), 3.4, Paint()..color = amber);
  }

  @override
  bool shouldRepaint(covariant Wavetable3DOscilloscopePainter oldDelegate) =>
      oldDelegate.drive != drive ||
      oldDelegate.wavetablePos != wavetablePos ||
      oldDelegate.adsrLens != adsrLens ||
      oldDelegate.scopeSamples != scopeSamples ||
      oldDelegate.isLightMode != isLightMode;
}

/// Compact live Lissajous Stereo Vectorscope & Phase Correlation meter widget.
class StereoVectorscopeWidget extends StatelessWidget {
  const StereoVectorscopeWidget({
    required this.controller,
    this.width = 48.0,
    this.height = 44.0,
    super.key,
  });

  final TonaStudioController controller;
  final double width;
  final double height;

  static bool _isThemeLight(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  static List<double> _pickScope(
    List<double> a,
    List<double> b,
    List<double> c,
    List<double> d,
  ) => a.isNotEmpty ? a : (b.isNotEmpty ? b : (c.isNotEmpty ? c : d));

  @override
  Widget build(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller.telemetryNotifier,
        controller.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final s = StudioThemeScope.maybeOf(context);
        final mgrTheme = controller.themeManager.theme;
        final sMgr = s?.themeManager?.theme;
        final scoped =
            (sMgr != null &&
                    (_isThemeLight(sMgr) || sMgr.mode != mgrTheme.mode))
                ? sMgr
                : s?.theme;
        final studioTheme =
            (scoped != null &&
                    (_isThemeLight(scoped) || scoped.mode != mgrTheme.mode) &&
                    !_isThemeLight(mgrTheme))
                ? scoped
                : mgrTheme;
        final isLightMode = _isThemeLight(studioTheme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final live = controller.telemetryNotifier.value;
        final fallback = controller.telemetry;
        final left = _pickScope(
          live.scopeSamplesL,
          live.scopeSamples,
          fallback.scopeSamplesL,
          fallback.scopeSamples,
        );
        final right = _pickScope(
          live.scopeSamplesR,
          live.scopeSamples,
          fallback.scopeSamplesR,
          fallback.scopeSamples,
        );
        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            controller.setLiveNodeParameter('master', 'stereo_width', 1.0);
            controller.setLiveNodeParameter('master', 'pan', 0.0);
          },
          child: Container(
            key: const Key('stereo_vectorscope_container'),
            width: width,
            height: height,
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: activeCyan.withValues(alpha: 0.35),
                width: 0.8,
              ),
            ),
            child: CustomPaint(
              painter: StereoVectorscopePainter(
                scopeSamplesL: left,
                scopeSamplesR: right,
                phaseCorrelation:
                    live.scopeSamplesL.isNotEmpty
                        ? live.phaseCorrelation
                        : fallback.phaseCorrelation,
                accentColor: activeCyan,
                isLightMode: isLightMode,
              ),
              child: const SizedBox.expand(),
            ),
          ),
        );
      },
    );
  }
}

/// Polar Mid/Side & L/R Lissajous Stereo Vectorscope with Pearson phase correlation bar.
class StereoVectorscopePainter extends CustomPainter {
  const StereoVectorscopePainter({
    this.scopeSamplesL = const <double>[],
    this.scopeSamplesR = const <double>[],
    this.phaseCorrelation = 1.0,
    this.primaryNorm = 0.5,
    this.secondaryNorm = 0.5,
    this.accentColor = AppConstants.accentCyan,
    this.isLightMode = false,
  });

  final List<double> scopeSamplesL, scopeSamplesR;
  final double phaseCorrelation, primaryNorm, secondaryNorm;
  final Color accentColor;
  final bool isLightMode;

  Color get effectiveAccentColor => _daylightAccent(accentColor, isLightMode);
  Color get effectiveGridColor =>
      isLightMode
          ? const Color(0xFF94A3B8).withValues(alpha: 0.55)
          : AppConstants.subtleDivider.withValues(alpha: 0.45);

  /// Computes the Pearson stereo phase correlation coefficient $r \in [-1.0, +1.0]$.
  static double computePhaseCorrelation(
    List<double> left,
    List<double> right, {
    double fallback = 1.0,
  }) {
    final count = math.min(left.length, right.length);
    if (count <= 0) return fallback.clamp(-1.0, 1.0);
    double sumLR = 0.0, sumL2 = 0.0, sumR2 = 0.0;
    for (int i = 0; i < count; i++) {
      final l = left[i], r = right[i];
      sumLR += l * r;
      sumL2 += l * l;
      sumR2 += r * r;
    }
    final denom = math.sqrt(sumL2 * sumR2);
    if (denom <= 1e-12) return fallback.clamp(-1.0, 1.0);
    return (sumLR / denom).clamp(-1.0, 1.0);
  }

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final cx = w * 0.5, cy = (h - 5.0) * 0.5;
    final radius = math.min(cx, cy) - 2.0;
    if (radius <= 1.0) return;
    final activeAccent = effectiveAccentColor;
    final gridPaint = _strokePaint(effectiveGridColor, 0.8);
    canvas.drawCircle(Offset(cx, cy), radius, gridPaint);
    canvas.drawLine(
      Offset(cx - radius, cy),
      Offset(cx + radius, cy),
      gridPaint,
    );
    canvas.drawLine(
      Offset(cx, cy - radius),
      Offset(cx, cy + radius),
      gridPaint,
    );
    final d = radius * 0.70710678;
    canvas.drawLine(Offset(cx - d, cy - d), Offset(cx + d, cy + d), gridPaint);
    canvas.drawLine(Offset(cx - d, cy + d), Offset(cx + d, cy - d), gridPaint);

    final count = math.min(scopeSamplesL.length, scopeSamplesR.length);
    if (count > 0) {
      final path = Path();
      for (int i = 0; i < count; i++) {
        final l = scopeSamplesL[i].clamp(-1.0, 1.0);
        final r = scopeSamplesR[i].clamp(-1.0, 1.0);
        final mid = (l + r) * 0.70710678, side = (l - r) * 0.70710678;
        final px = (cx + side * radius).clamp(1.0, w - 1.0);
        final py = (cy - mid * radius).clamp(1.0, h - 6.0);
        i == 0 ? path.moveTo(px, py) : path.lineTo(px, py);
      }
      canvas.drawPath(
        path,
        _strokePaint(activeAccent.withValues(alpha: 0.90), 1.3),
      );
    } else {
      final spread = 0.20 + primaryNorm.clamp(0.0, 1.0) * 0.68;
      final panBias = (secondaryNorm.clamp(0.0, 1.0) - 0.5) * 0.65;
      final path = Path();
      for (int i = 0; i <= 48; i++) {
        final theta = (i / 48.0) * 2.0 * math.pi;
        final mid = math.cos(theta) * 0.78;
        final side = math.sin(theta) * spread + panBias * 0.45;
        final px = (cx + side * radius).clamp(2.0, w - 2.0);
        final py = (cy - mid * radius).clamp(2.0, h - 6.0);
        i == 0 ? path.moveTo(px, py) : path.lineTo(px, py);
      }
      path.close();
      canvas.drawPath(
        path,
        Paint()..color = activeAccent.withValues(alpha: 0.16),
      );
      canvas.drawPath(
        path,
        _strokePaint(activeAccent.withValues(alpha: 0.88), 1.3),
      );
      final dotX = (cx + panBias * radius * 0.85).clamp(3.0, w - 3.0);
      canvas.drawCircle(
        Offset(dotX, cy - radius * 0.35),
        2.2,
        Paint()..color = activeAccent,
      );
    }

    final corr = computePhaseCorrelation(
      scopeSamplesL,
      scopeSamplesR,
      fallback: phaseCorrelation,
    );
    final barY = h - 2.5;
    canvas.drawLine(Offset(2.0, barY), Offset(w - 2.0, barY), gridPaint);
    final corrCol =
        corr >= 0.0
            ? (isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen)
            : (isLightMode
                ? const Color(0xFFB45309)
                : AppConstants.accentAmber);
    canvas.drawLine(
      Offset(cx, barY),
      Offset(cx + corr * (cx - 2.0), barY),
      _strokePaint(corrCol, 2.2),
    );
  }

  @override
  bool shouldRepaint(covariant StereoVectorscopePainter oldDelegate) =>
      oldDelegate.scopeSamplesL != scopeSamplesL ||
      oldDelegate.scopeSamplesR != scopeSamplesR ||
      oldDelegate.phaseCorrelation != phaseCorrelation ||
      oldDelegate.primaryNorm != primaryNorm ||
      oldDelegate.secondaryNorm != secondaryNorm ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

class EqEightFrequencyResponsePainter extends CustomPainter {
  const EqEightFrequencyResponsePainter({
    required this.cutoffHz,
    required this.resonance,
    this.filterMode = 'lpf',
    this.isLightMode = false,
  });

  final double cutoffHz;
  final double resonance;
  final String filterMode;
  final bool isLightMode;
  static const double lowShelfFreqNorm = 0.28;
  static const double lowShelfGainNorm = 0.52;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
  Color get activeAmberColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  static double resolveCutoffNorm(double cutoffHz) =>
      (math.log(cutoffHz.clamp(40.0, 18000.0) / 40.0) /
              math.log(18000.0 / 40.0))
          .clamp(0.15, 0.90);

  static double resolvePeakY(Size size, double resonance) =>
      (size.height * (0.48 - resonance.clamp(0.0, 1.0) * 0.34))
          .clamp(4.0, size.height - 6.0)
          .toDouble();

  static double computeCurveY(
    double xNorm,
    Size size, {
    required double cutoffHz,
    required double resonance,
    String filterMode = 'lpf',
  }) {
    final cutoffNorm = resolveCutoffNorm(cutoffHz);
    final peakY = resolvePeakY(size, resonance);
    final passY = (size.height * 0.48).clamp(4.0, size.height - 6.0).toDouble();
    final stopY = (size.height * 0.92).clamp(4.0, size.height - 4.0).toDouble();
    final normMode = filterMode
        .toLowerCase()
        .replaceAll('_', '')
        .replaceAll('-', '')
        .replaceAll(' ', '');
    final isNotch = normMode.contains('notch') || normMode.contains('bandstop');
    final isLowShelf = normMode.contains('lowshelf');
    final isHighShelf = normMode.contains('highshelf');
    final isBell = normMode.contains('bell') || normMode.contains('peak');
    final isHpf =
        !isHighShelf && (normMode.contains('hpf') || normMode.contains('high'));
    final isBpf =
        !isNotch &&
        !isBell &&
        (normMode.contains('bpf') || normMode.contains('band'));

    if (isLowShelf) {
      final w = 1.0 / (1.0 + math.exp((xNorm - cutoffNorm) * 14.0));
      return (passY - (passY - peakY) * w).clamp(3.0, size.height - 3.0);
    }
    if (isHighShelf) {
      final w = 1.0 / (1.0 + math.exp(-(xNorm - cutoffNorm) * 14.0));
      return (passY - (passY - peakY) * w).clamp(3.0, size.height - 3.0);
    }
    if (isBell) {
      final width = (0.18 - resonance.clamp(0.0, 1.0) * 0.11).clamp(0.04, 0.25);
      final dist = (xNorm - cutoffNorm) / width;
      return (passY - (passY - peakY) * math.exp(-dist * dist)).clamp(
        3.0,
        size.height - 3.0,
      );
    }

    if (isNotch) {
      final width = 0.16 - resonance.clamp(0.0, 1.0) * 0.08;
      final dist = (xNorm - cutoffNorm) / width;
      final dip = math.exp(-dist * dist);
      return (passY + (stopY - passY) * dip).clamp(3.0, size.height - 3.0);
    }
    if (isBpf) {
      final dist = (xNorm - cutoffNorm) / 0.14;
      final bell = math.exp(-dist * dist);
      return (stopY - (stopY - peakY) * bell).clamp(3.0, size.height - 3.0);
    }
    if (isHpf) {
      if (xNorm <= cutoffNorm) {
        final u = ((cutoffNorm - xNorm) / math.max(0.08, cutoffNorm)).clamp(
          0.0,
          1.0,
        );
        final roll = 1.0 - math.exp(-u * u * 4.5);
        return (peakY + (stopY - peakY) * roll).clamp(3.0, size.height - 3.0);
      }
      final d = (xNorm - cutoffNorm) / 0.11;
      return (passY - (passY - peakY) * math.exp(-d * d)).clamp(
        3.0,
        size.height - 3.0,
      );
    }
    if (xNorm <= cutoffNorm) {
      final d = (cutoffNorm - xNorm) / 0.11;
      return (passY - (passY - peakY) * math.exp(-d * d)).clamp(
        3.0,
        size.height - 3.0,
      );
    }
    final u = ((xNorm - cutoffNorm) / math.max(0.08, 1.0 - cutoffNorm)).clamp(
      0.0,
      1.0,
    );
    final roll = 1.0 - math.exp(-u * u * 4.5);
    return (peakY + (stopY - peakY) * roll).clamp(3.0, size.height - 3.0);
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final cyan = activeCyanColor;
    final amber = activeAmberColor;
    final cutoffNorm = resolveCutoffNorm(cutoffHz);
    final cutX = cutoffNorm * size.width;
    final samples = <double>[for (int i = 0; i <= 64; i++) i / 64.0, cutoffNorm]
      ..sort();
    double yAt(double xNorm) => computeCurveY(
      xNorm,
      size,
      cutoffHz: cutoffHz,
      resonance: resonance,
      filterMode: filterMode,
    );
    final curve = Path()..moveTo(0.0, yAt(0.0));
    for (int i = 1; i < samples.length; i++) {
      final xNorm = samples[i];
      curve.lineTo(xNorm * size.width, yAt(xNorm));
    }

    final fill =
        Path.from(curve)
          ..lineTo(size.width, size.height)
          ..lineTo(0.0, size.height)
          ..close();

    canvas.drawPath(
      fill,
      Paint()
        ..color = cyan.withValues(alpha: 0.18)
        ..style = PaintingStyle.fill,
    );
    canvas.drawPath(
      curve,
      Paint()
        ..color = cyan
        ..strokeWidth = 1.6
        ..style = PaintingStyle.stroke,
    );
    canvas.drawCircle(
      Offset(cutX, yAt(cutoffNorm)),
      3.8,
      Paint()..color = amber,
    );
  }

  @override
  bool shouldRepaint(covariant EqEightFrequencyResponsePainter oldDelegate) =>
      oldDelegate.cutoffHz != cutoffHz ||
      oldDelegate.resonance != resonance ||
      oldDelegate.filterMode != filterMode ||
      oldDelegate.isLightMode != isLightMode;
}

class ReverbDecaySpectrumPainter extends CustomPainter {
  const ReverbDecaySpectrumPainter({
    required this.mix,
    this.decaySec = 2.8,
    this.isFrozen = false,
    this.isLightMode = false,
  });

  final double mix;
  final double decaySec;
  final bool isFrozen;
  final bool isLightMode;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    const bars = 18;
    final dx = size.width / bars;
    final dampRate = (0.28 / math.max(decaySec, 0.4)).clamp(0.04, 0.35);
    final effectiveMix = isFrozen ? mix * 0.25 : mix;
    for (int i = 0; i < bars; i++) {
      final decay = math.exp(-i * dampRate) * (0.45 + effectiveMix * 0.55);
      final h = (decay * (size.height - 6.0)).clamp(2.0, size.height - 4.0);
      final rawColor =
          Color.lerp(
            AppConstants.accentAmber,
            AppConstants.accentLavender,
            i / bars,
          )!;
      final baseColor =
          (!isFrozen && isLightMode)
              ? Color.lerp(rawColor, const Color(0xFF0F172A), 0.35)!
              : rawColor;
      final paint =
          Paint()
            ..color = (isFrozen
                    ? Color.lerp(baseColor, const Color(0xFF4B5263), 0.72)!
                    : baseColor)
                .withValues(alpha: isFrozen ? 0.42 : 0.82);
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(i * dx + 1.0, size.height - h - 1.0, dx - 1.8, h),
          const Radius.circular(1.2),
        ),
        paint,
      );
    }
    final hx = (((decaySec - 0.4) / 7.6) * (size.width - 8.0) + 4.0).clamp(
      4.0,
      size.width - 4.0,
    );
    final hy = ((1.0 - mix) * (size.height - 8.0) + 4.0).clamp(
      4.0,
      size.height - 4.0,
    );
    final nodeColor =
        isFrozen
            ? const Color(0xFF7B8398)
            : (isLightMode ? const Color(0xFF0F172A) : Colors.white);
    canvas.drawCircle(Offset(hx, hy), 3.4, Paint()..color = nodeColor);
    canvas.drawCircle(
      Offset(hx, hy),
      3.4,
      Paint()
        ..color = isLightMode ? Colors.white : const Color(0xFF0F172A)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.8,
    );
  }

  @override
  bool shouldRepaint(covariant ReverbDecaySpectrumPainter oldDelegate) =>
      oldDelegate.mix != mix ||
      oldDelegate.decaySec != decaySec ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isLightMode != isLightMode;
}

/// TEMBRO Blocks Archetype 1: Damped Coiled Spring + Comb Tooth Resonance Spectrum
/// for physical-modeling, comb, flanger, and formant resonator devices.
class CombSpringResonatorPainter extends CustomPainter {
  const CombSpringResonatorPainter({
    required this.freqNorm,
    required this.feedbackNorm,
    this.phaseRad = 0.0,
    this.accentColor = AppConstants.accentCyan,
    this.isFrozen = false,
    this.isLightMode = false,
  });

  final double freqNorm, feedbackNorm, phaseRad;
  final Color accentColor;
  final bool isFrozen, isLightMode;

  Color get effectivePrimaryColor =>
      _frozenOrDaylightAccent(accentColor, isFrozen, isLightMode);

  Color get effectiveSecondaryColor =>
      isFrozen
          ? const Color(0xFF6B7280)
          : (isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final activeColor = effectivePrimaryColor;
    final secondaryColor = effectiveSecondaryColor;

    // 1. 12-band Comb Tooth Harmonic Bars in the background
    const toothCount = 12;
    final barSlotW = w / toothCount;
    final pitchShift = freqNorm.clamp(0.0, 1.0) * 0.35;
    final fb = feedbackNorm.clamp(0.05, 0.98);
    for (int i = 0; i < toothCount; i++) {
      final normIdx = i / (toothCount - 1);
      final combPeak =
          (0.35 + 0.65 * fb) *
          math.exp(-i * (1.0 - fb * 0.72) * 0.16) *
          (0.65 + 0.35 * math.cos((normIdx - pitchShift) * math.pi * 4.0));
      final barH = ((isFrozen ? combPeak * 0.45 : combPeak) * (h - 8.0)).clamp(
        2.0,
        h - 6.0,
      );
      final rect = Rect.fromLTWH(
        i * barSlotW + 1.2,
        h - barH - 2.0,
        math.max(1.5, barSlotW - 2.4),
        barH,
      );
      canvas.drawRRect(
        RRect.fromRectAndRadius(rect, const Radius.circular(1.0)),
        Paint()..color = activeColor.withValues(alpha: isFrozen ? 0.20 : 0.28),
      );
    }

    // 2. Coiled Helical Spring Waveform across the center
    final coils = 5.0 + freqNorm.clamp(0.0, 1.0) * 6.0;
    final phase = isFrozen ? 0.0 : phaseRad;
    final springPath = Path();
    final midY = h * 0.46;
    final maxAmp = h * (isFrozen ? 0.16 : (0.18 + fb * 0.22));
    const segments = 64;
    for (int i = 0; i <= segments; i++) {
      final t = i / segments;
      final env = math.sin(t * math.pi) * math.exp(-t * (1.15 - fb * 0.85));
      final theta = t * coils * 2.0 * math.pi - phase;
      final px = (t * (w - 8.0) + 4.0 + math.cos(theta) * (2.2 + fb * 2.0))
          .clamp(2.0, w - 2.0);
      final py = (midY - math.sin(theta) * maxAmp * env).clamp(2.0, h - 3.0);
      i == 0 ? springPath.moveTo(px, py) : springPath.lineTo(px, py);
    }
    canvas.drawPath(
      springPath,
      _strokePaint(activeColor.withValues(alpha: isFrozen ? 0.55 : 0.94), 1.55),
    );

    // 3. Interactive (freqNorm, feedbackNorm) control node
    final hx = (freqNorm.clamp(0.0, 1.0) * (w - 8.0) + 4.0).clamp(4.0, w - 4.0);
    final hy = ((1.0 - fb) * (h - 8.0) + 4.0).clamp(4.0, h - 4.0);
    canvas.drawCircle(Offset(hx, hy), 3.4, Paint()..color = secondaryColor);
  }

  @override
  bool shouldRepaint(covariant CombSpringResonatorPainter oldDelegate) =>
      oldDelegate.freqNorm != freqNorm ||
      oldDelegate.feedbackNorm != feedbackNorm ||
      oldDelegate.phaseRad != phaseRad ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isLightMode != isLightMode;
}

/// TEMBRO Blocks Archetype 3: Dual Parabolic Gravity-Bounce Spheres + 4-Pad
/// Trigger Floor for Drum, Kick, Snare, Tom, Conga, and Transient Exciter devices.
class GravityBounceExciterPainter extends CustomPainter {
  const GravityBounceExciterPainter({
    required this.pitchNorm,
    required this.decayNorm,
    this.phaseRad = 0.0,
    this.accentColor = AppConstants.accentAmber,
    this.isFrozen = false,
    this.isLightMode = false,
  });

  final double pitchNorm, decayNorm, phaseRad;
  final Color accentColor;
  final bool isFrozen, isLightMode;

  Color get effectivePrimaryColor =>
      _frozenOrDaylightAccent(accentColor, isFrozen, isLightMode);

  Color get effectiveSecondaryColor =>
      isFrozen
          ? const Color(0xFF6B7280)
          : (isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final primaryColor = effectivePrimaryColor;
    final secondaryColor = effectiveSecondaryColor;

    final floorY = h - 4.5;
    final maxBounceH = (h - 11.0) * (0.42 + decayNorm.clamp(0.0, 1.0) * 0.52);

    // 4-Pad segmented velocity trigger floor
    const padCount = 4;
    final padW = (w - 6.0) / padCount;
    final t1 = isFrozen ? 0.0 : ((phaseRad / (2.0 * math.pi)) % 1.0);
    final t2 =
        isFrozen ? 0.0 : (((phaseRad * 1.5 + 0.35) / (2.0 * math.pi)) % 1.0);
    final h1 = isFrozen ? 0.0 : 4.0 * t1 * (1.0 - t1);
    final h2 = isFrozen ? 0.0 : 4.0 * t2 * (1.0 - t2);
    final hitPadColor = (isLightMode ? const Color(0xFF0F172A) : Colors.white)
        .withValues(alpha: 0.92);

    for (int i = 0; i < padCount; i++) {
      final px = 3.0 + i * padW;
      final isHit =
          !isFrozen && ((i == 1 && h1 < 0.18) || (i == 2 && h2 < 0.18));
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(px, floorY, math.max(2.0, padW - 1.8), 2.6),
          const Radius.circular(1.0),
        ),
        Paint()
          ..color =
              isHit
                  ? hitPadColor
                  : primaryColor.withValues(alpha: isFrozen ? 0.28 : 0.48),
      );
    }

    // Parabolic guide arcs
    final x1 = w * (0.26 + pitchNorm.clamp(0.0, 1.0) * 0.16);
    final x2 = w * (0.64 + pitchNorm.clamp(0.0, 1.0) * 0.14);
    final y1 = (floorY - 3.2 - h1 * maxBounceH).clamp(4.0, floorY - 3.0);
    final y2 = (floorY - 3.0 - h2 * maxBounceH * 0.76).clamp(4.0, floorY - 3.0);

    final guidePaint = _strokePaint(
      primaryColor.withValues(alpha: isFrozen ? 0.18 : 0.32),
      1.0,
    );
    canvas.drawLine(Offset(x1, floorY - 1.0), Offset(x1, y1), guidePaint);
    canvas.drawLine(Offset(x2, floorY - 1.0), Offset(x2, y2), guidePaint);

    canvas.drawCircle(Offset(x1, y1), 3.4, Paint()..color = primaryColor);
    canvas.drawCircle(Offset(x2, y2), 2.8, Paint()..color = secondaryColor);
  }

  @override
  bool shouldRepaint(covariant GravityBounceExciterPainter oldDelegate) =>
      oldDelegate.pitchNorm != pitchNorm ||
      oldDelegate.decayNorm != decayNorm ||
      oldDelegate.phaseRad != phaseRad ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isLightMode != isLightMode;
}

/// TEMBRO Blocks Archetype 4: Rotating N-Gon Polygon + 1-Octave Mini Keyboard
/// Strip for Arpeggiator, Chordifier, Euclidean, and Markov sequencer devices.
class PolygonKeyboardArpPainter extends CustomPainter {
  const PolygonKeyboardArpPainter({
    required this.stepsNorm,
    required this.spreadNorm,
    this.phaseRad = 0.0,
    this.accentColor = AppConstants.accentLavender,
    this.isFrozen = false,
    this.isLightMode = false,
  });

  final double stepsNorm, spreadNorm, phaseRad;
  final Color accentColor;
  final bool isFrozen, isLightMode;

  Color get effectivePrimaryColor =>
      _frozenOrDaylightAccent(accentColor, isFrozen, isLightMode);

  Color get effectiveHighlightColor =>
      isFrozen
          ? const Color(0xFF7B8398)
          : (isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final primaryColor = effectivePrimaryColor;
    final highlightColor = effectiveHighlightColor;

    final kbHeight = math.min(9.0, h * 0.24);
    final kbTop = h - kbHeight - 1.5;
    final polyCy = (kbTop - 1.0) * 0.52, polyCx = w * 0.50;
    final polyR = math.max(3.5, math.min(polyCx - 4.0, polyCy - 2.5));

    final vertices = (3 + (stepsNorm.clamp(0.0, 1.0) * 5.0).round()).clamp(
      3,
      8,
    );
    final rot = isFrozen ? -math.pi * 0.5 : phaseRad * 0.65 - math.pi * 0.5;

    // Outer pitch ring
    canvas.drawCircle(
      Offset(polyCx, polyCy),
      polyR,
      _strokePaint(primaryColor.withValues(alpha: isFrozen ? 0.20 : 0.30), 0.9),
    );

    final polyPath = Path();
    final activeVertex =
        isFrozen
            ? 0
            : ((phaseRad * 1.8 / (2.0 * math.pi) * vertices).floor() %
                vertices);
    for (int i = 0; i < vertices; i++) {
      final a = rot + (i / vertices) * 2.0 * math.pi;
      final vx = polyCx + math.cos(a) * polyR,
          vy = polyCy + math.sin(a) * polyR;
      i == 0 ? polyPath.moveTo(vx, vy) : polyPath.lineTo(vx, vy);
    }
    polyPath.close();
    canvas.drawPath(
      polyPath,
      Paint()..color = primaryColor.withValues(alpha: isFrozen ? 0.12 : 0.22),
    );
    canvas.drawPath(
      polyPath,
      _strokePaint(
        primaryColor.withValues(alpha: isFrozen ? 0.52 : 0.92),
        1.35,
      ),
    );

    for (int i = 0; i < vertices; i++) {
      final a = rot + (i / vertices) * 2.0 * math.pi;
      final vx = polyCx + math.cos(a) * polyR,
          vy = polyCy + math.sin(a) * polyR;
      canvas.drawCircle(
        Offset(vx, vy),
        i == activeVertex ? 2.6 : 1.7,
        Paint()..color = i == activeVertex ? highlightColor : primaryColor,
      );
    }

    // Bottom 7-white-key mini keyboard strip with active chord notes highlighted
    const keyCount = 7;
    final keyW = (w - 4.0) / keyCount;
    final stride = 1 + (spreadNorm.clamp(0.0, 1.0) * 2.0).round();
    final inactiveKeyColor = (isLightMode
            ? const Color(0xFFCBD5E1)
            : const Color(0xFF232834))
        .withValues(alpha: 0.78);
    for (int k = 0; k < keyCount; k++) {
      final isChordTone = (k % stride == 0) || (k == activeVertex % keyCount);
      final kx = 2.0 + k * keyW;
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(kx, kbTop, math.max(1.5, keyW - 1.2), kbHeight),
          const Radius.circular(1.0),
        ),
        Paint()
          ..color =
              isChordTone
                  ? (k == activeVertex % keyCount
                          ? highlightColor
                          : primaryColor)
                      .withValues(alpha: isFrozen ? 0.42 : 0.86)
                  : inactiveKeyColor,
      );
    }
  }

  @override
  bool shouldRepaint(covariant PolygonKeyboardArpPainter oldDelegate) =>
      oldDelegate.stepsNorm != stepsNorm ||
      oldDelegate.spreadNorm != spreadNorm ||
      oldDelegate.phaseRad != phaseRad ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isLightMode != isLightMode;
}

class DynamicsTransferPainter extends CustomPainter {
  const DynamicsTransferPainter({
    required this.thresholdDb,
    required this.ratio,
    required this.peakLevel,
    required this.accentColor,
    this.gainReductionDb,
    this.isLightMode = false,
  });

  final double thresholdDb, ratio, peakLevel;
  final double? gainReductionDb;
  final Color accentColor;
  final bool isLightMode;

  Color get effectiveAccentColor => _daylightAccent(accentColor, isLightMode);
  Color get effectiveKneeDotColor =>
      isLightMode ? const Color(0xFF0F172A) : Colors.white;
  Color get effectiveGainReductionColor =>
      isLightMode ? const Color(0xFFB91C1C) : const Color(0xFFFF5252);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final threshNorm = ((thresholdDb.clamp(-60.0, 0.0) + 60.0) / 60.0).clamp(
      0.15,
      0.85,
    );
    final kneeX = threshNorm * (w - 10.0), kneeY = (1.0 - threshNorm) * h;
    final slope = 1.0 / ratio.clamp(1.0, 20.0);
    final endY = (kneeY - (1.0 - threshNorm) * slope * h).clamp(3.0, h - 3.0);

    final path =
        Path()
          ..moveTo(0.0, h)
          ..lineTo(kneeX, kneeY)
          ..lineTo(w - 10.0, endY);
    canvas.drawPath(path, _strokePaint(effectiveAccentColor, 1.6));
    canvas.drawCircle(
      Offset(kneeX, kneeY),
      3.2,
      Paint()..color = effectiveKneeDotColor,
    );

    final grNorm =
        gainReductionDb != null
            ? (gainReductionDb!.clamp(0.0, 24.0) / 24.0).clamp(0.0, 0.95)
            : (peakLevel.clamp(0.0, 1.0) * (1.0 - slope)).clamp(0.05, 0.92);
    final grH = grNorm * (h - 4.0);
    if (grH > 0.5) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(w - 6.0, 2.0, 4.0, grH),
          const Radius.circular(1.5),
        ),
        Paint()..color = effectiveGainReductionColor,
      );
    }
  }

  @override
  bool shouldRepaint(covariant DynamicsTransferPainter oldDelegate) =>
      oldDelegate.thresholdDb != thresholdDb ||
      oldDelegate.ratio != ratio ||
      oldDelegate.peakLevel != peakLevel ||
      oldDelegate.gainReductionDb != gainReductionDb ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

class ModulationAndEchoPainter extends CustomPainter {
  const ModulationAndEchoPainter({
    required this.deviceType,
    required this.primaryNorm,
    required this.secondaryNorm,
    required this.accentColor,
    this.isLightMode = false,
  });

  final String deviceType;
  final double primaryNorm, secondaryNorm;
  final Color accentColor;
  final bool isLightMode;

  Color get effectiveAccentColor => _daylightAccent(accentColor, isLightMode);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final activeAccent = effectiveAccentColor;
    final norm = deviceType.toLowerCase();
    if (norm.contains('delay') ||
        norm.contains('echo') ||
        norm.contains('tap')) {
      const taps = 6;
      final spacing = (w - 8.0) / taps * (0.45 + primaryNorm * 0.55);
      for (int i = 0; i < taps; i++) {
        final gain = math.pow(0.35 + secondaryNorm * 0.55, i).toDouble();
        final barH = (gain * (h - 6.0)).clamp(2.0, h - 4.0);
        final x = (4.0 + i * spacing).clamp(2.0, w - 4.0);
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(x, h - barH - 2.0, 3.2, barH),
            const Radius.circular(1.2),
          ),
          Paint()..color = activeAccent.withValues(alpha: 0.9 - i * 0.12),
        );
      }
      return;
    }

    final path = Path();
    final cycles = 1.0 + primaryNorm * 2.5;
    final amp = (0.25 + secondaryNorm * 0.65) * (h * 0.42);
    final midY = h * 0.5;
    for (int x = 0; x <= 28; x++) {
      final t = x / 28.0, px = t * w;
      final py = (midY - math.sin(t * math.pi * 2.0 * cycles) * amp).clamp(
        2.0,
        h - 2.0,
      );
      x == 0 ? path.moveTo(px, py) : path.lineTo(px, py);
    }
    canvas.drawPath(path, _strokePaint(activeAccent, 1.5));
  }

  @override
  bool shouldRepaint(covariant ModulationAndEchoPainter oldDelegate) =>
      oldDelegate.primaryNorm != primaryNorm ||
      oldDelegate.secondaryNorm != secondaryNorm ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}
