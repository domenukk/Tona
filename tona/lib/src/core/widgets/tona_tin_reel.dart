import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';

import '../bridge/tona_studio_controller.dart';
import '../constants/app_constants.dart';
import '../../features/preferences/theme_manager.dart';
import 'tona_zero_latency_tap.dart';

/// Canonical brand & rack palette constants for the Tona Tin-Reel mark.
abstract final class TonaReelPalette {
  static const Color abyssNavy = Color(0xFF0F2233);
  static const Color tapeWellDark = Color(0xFF142536);
  static const Color oceanCobalt = Color(0xFF175C85);
  static const Color oceanCobaltHighlight = Color(0xFF2376A6);
  static const Color brushedSteelRim = Color(0xFFC2CFD9);
  static const Color brushedSteelHighlight = Color(0xFFF2F5F8);
  static const Color yellowfinGold = Color(0xFFF4B83A);
  static const Color ferricOxide = Color(0xFFE8623C);
  static const Color creamFlange = Color(0xFFFAF4E8);
  static const Color daylightFlange = Color(0xFFFDFBF7);
  static const Color frozenSlate = Color(0xFF64748B);
  static const Color recordTallyRed = Color(0xFFFF4D4D);
}

/// Returns `true` when [deviceType] is a tape, reel, tonband, cassette, looper, vinyl, or lo-fi deck module.
bool isTapeReelDeviceType(String deviceType) {
  final String normalized = deviceType
      .trim()
      .toLowerCase()
      .replaceAll('-', '_')
      .replaceAll(' ', '_');
  if (normalized.isEmpty) return false;
  const List<String> tokens = <String>[
    'tape',
    'reel',
    'tonband',
    'cassette',
    'lofi',
    'lo_fi',
    'wow',
    'flutter',
    'looper',
    'vinyl',
  ];
  for (final String tok in tokens) {
    if (normalized.contains(tok)) return true;
  }
  return false;
}

/// Computes deterministic reel flange angle in radians from beat position and tape modulation.
double computeTonaReelPhaseRadians({
  required double beat,
  required bool isPlaying,
  bool isFrozen = false,
  double speedMultiplier = 1.0,
  double wowDepth = 0.0,
  double flutterDepth = 0.0,
}) {
  if (isFrozen || !beat.isFinite) return 0.0;
  final double clampedSpeed = speedMultiplier.clamp(0.15, 3.0);
  final double baseAngle = beat * math.pi * 0.75 * clampedSpeed;
  if (!isPlaying) {
    return baseAngle % (math.pi * 2.0);
  }
  final double wowOffset =
      wowDepth.clamp(0.0, 1.0) * 0.22 * math.sin(beat * math.pi * 0.9);
  final double flutterOffset =
      flutterDepth.clamp(0.0, 1.0) * 0.09 * math.sin(beat * math.pi * 5.5);
  return (baseAngle + wowOffset + flutterOffset) % (math.pi * 2.0);
}

/// Live-linked Tona Tin-Reel brand/rack emblem driven by [TonaStudioController] telemetry.
class LiveTonaTinReelBadge extends StatelessWidget {
  const LiveTonaTinReelBadge({
    required this.controller,
    this.size = 22.0,
    this.perspective3d = true,
    this.tooltip = 'Tona',
    this.onReset,
    super.key,
  });

  final TonaStudioController controller;
  final double size;
  final bool perspective3d;
  final String tooltip;
  final VoidCallback? onReset;

  static bool _isThemeLight(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    return RepaintBoundary(
      child: ListenableBuilder(
        listenable: Listenable.merge(<Listenable?>[
          controller,
          controller.telemetryNotifier,
          controller.themeManager,
          scope?.themeManager,
        ]),
        builder: (BuildContext ctx, Widget? _) {
          final StudioThemeData theme =
              StudioThemeScope.maybeOf(ctx)?.themeManager?.theme ??
              controller.themeManager.theme;
          final bool isLightMode = _isThemeLight(theme);
          final live = controller.telemetryNotifier.value;
          final fallback = controller.telemetry;
          final bool isPlaying =
              controller.isPlaying || controller.transport.isPlaying;
          final bool isRecording =
              controller.isTakeRecordingActive || controller.sessionRecordArmed;
          final double beat = math.max(live.currentBeat, fallback.currentBeat);
          final double phaseRad = computeTonaReelPhaseRadians(
            beat: beat,
            isPlaying: isPlaying,
            speedMultiplier: (controller.bpm / 120.0).clamp(0.4, 2.5),
          );
          final Widget painted = Tooltip(
            message: tooltip,
            excludeFromSemantics: true,
            child: Semantics(
              label: tooltip,
              child: CustomPaint(
                key: const Key('tona_tin_reel_badge_paint'),
                size: Size(size, size),
                painter: TonaTinReelMarkPainter(
                  phaseRadians: phaseRad,
                  isLightMode: isLightMode,
                  isRecording: isRecording,
                  perspective3d: perspective3d,
                ),
              ),
            ),
          );
          if (onReset != null) {
            return TonaZeroLatencyTap(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: onReset,
              child: painted,
            );
          }
          return painted;
        },
      ),
    );
  }
}

/// Vector painter for the Tona Studio Tin-Reel brand emblem (2.5D perspective or flat top-down).
///
/// The brushed-steel & ocean-cobalt tuna tin, yellowfin-gold label band, riveted ring-pull
/// tonearm tab, upright golden `♪` center medallion, and flowing ferric-oxide tuna-tail tape
/// stay anchored while the dual ferric-oxide tape arcs and acoustic groove arcs spin by [phaseRadians].
class TonaTinReelMarkPainter extends CustomPainter {
  const TonaTinReelMarkPainter({
    this.phaseRadians = 0.0,
    this.isLightMode = false,
    this.isFrozen = false,
    this.isRecording = false,
    this.perspective3d = true,
  });

  final double phaseRadians;
  final bool isLightMode;
  final bool isFrozen;
  final bool isRecording;
  final bool perspective3d;

  static void _drawEighthNoteGlyph(
    Canvas canvas, {
    required double scale,
    required Color color,
  }) {
    canvas.save();
    canvas.scale(scale, scale);

    final Paint notePaint = Paint()..color = color;

    // Tilted notehead ellipse centered at (-4.4, 9.4)
    canvas.save();
    canvas.translate(-4.4, 9.4);
    canvas.rotate(-22.0 * math.pi / 180.0);
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 17.6, height: 13.0),
      notePaint,
    );
    canvas.restore();

    // Vertical note stem
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(1.0, -16.8, 5.4, 26.0),
        const Radius.circular(2.3),
      ),
      notePaint,
    );

    // Sweeping single eighth-note flag
    final Path flag =
        Path()
          ..moveTo(3.8, -16.8)
          ..cubicTo(11.8, -15.2, 17.2, -9.8, 17.2, -2.0)
          ..cubicTo(17.2, 1.8, 15.0, 4.6, 12.6, 6.0)
          ..cubicTo(11.7, 6.5, 10.7, 5.6, 11.2, 4.5)
          ..cubicTo(12.4, 1.6, 11.9, -3.2, 6.0, -7.2)
          ..close();
    canvas.drawPath(flag, notePaint);

    canvas.restore();
  }

  static void drawStudioMusicalTapePlatter(
    Canvas canvas, {
    required double flangeRadius,
    required double phaseRadians,
    required Color flangeColor,
    required Color hubGoldColor,
    required Color abyssColor,
    required Color oxideColor,
    bool foreshortened25d = false,
  }) {
    // 1. Brushed-ivory inner tin flange rim + deep studio dubplate/tape well
    canvas.drawCircle(Offset.zero, flangeRadius, Paint()..color = flangeColor);
    canvas.drawCircle(
      Offset.zero,
      flangeRadius * 0.896,
      Paint()..color = TonaReelPalette.tapeWellDark,
    );

    // 2. Rotating dual ferric-oxide tape arcs + staggered brushed-ivory acoustic groove arcs
    canvas.save();
    canvas.rotate(phaseRadians);

    final double oxideR = flangeRadius * 0.688;
    final Paint oxideArcPaint =
        Paint()
          ..color = oxideColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = flangeRadius * 0.132
          ..strokeCap = StrokeCap.round;
    final Rect oxideRect = Rect.fromCircle(center: Offset.zero, radius: oxideR);
    const double degToRad = math.pi / 180.0;
    canvas.drawArc(
      oxideRect,
      -78.0 * degToRad,
      134.0 * degToRad,
      false,
      oxideArcPaint,
    );
    canvas.drawArc(
      oxideRect,
      102.0 * degToRad,
      134.0 * degToRad,
      false,
      oxideArcPaint,
    );

    final double grooveR = flangeRadius * 0.528;
    final Paint grooveArcPaint =
        Paint()
          ..color = flangeColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = flangeRadius * 0.074
          ..strokeCap = StrokeCap.round;
    final Rect grooveRect = Rect.fromCircle(
      center: Offset.zero,
      radius: grooveR,
    );
    canvas.drawArc(
      grooveRect,
      -45.0 * degToRad,
      78.0 * degToRad,
      false,
      grooveArcPaint,
    );
    canvas.drawArc(
      grooveRect,
      135.0 * degToRad,
      78.0 * degToRad,
      false,
      grooveArcPaint,
    );

    canvas.restore();

    // 3. Stationary upright warm-gold studio center label + bold eighth-note (♪)
    final double hubR = flangeRadius * 0.375;
    canvas.drawCircle(Offset.zero, hubR, Paint()..color = hubGoldColor);

    canvas.save();
    if (foreshortened25d) {
      // Partially counter-scale the parent 0.66 Y foreshortening so the ♪ stays balanced
      canvas.translate(flangeRadius * 0.006, 0.0);
      canvas.scale(0.92, 0.78 / 0.66);
    } else {
      canvas.translate(flangeRadius * 0.007, flangeRadius * 0.007);
    }
    _drawEighthNoteGlyph(canvas, scale: hubR / 30.0, color: abyssColor);
    canvas.restore();
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 2.0 || size.height <= 2.0) return;
    final Color cobalt =
        isFrozen ? TonaReelPalette.frozenSlate : TonaReelPalette.oceanCobalt;
    final Color gold =
        isFrozen
            ? Color.lerp(
              TonaReelPalette.yellowfinGold,
              TonaReelPalette.frozenSlate,
              0.65,
            )!
            : TonaReelPalette.yellowfinGold;
    final Color oxide =
        isFrozen
            ? Color.lerp(
              TonaReelPalette.ferricOxide,
              TonaReelPalette.frozenSlate,
              0.70,
            )!
            : TonaReelPalette.ferricOxide;
    final Color flange =
        isLightMode
            ? TonaReelPalette.daylightFlange
            : TonaReelPalette.creamFlange;

    final double scale = math.min(size.width, size.height) / 256.0;
    canvas.save();
    canvas.translate(
      (size.width - 256.0 * scale) * 0.5,
      (size.height - 256.0 * scale) * 0.5,
    );
    canvas.scale(scale, scale);

    if (perspective3d) {
      _paintPerspectiveTinReel(
        canvas,
        cobalt: cobalt,
        gold: gold,
        oxide: oxide,
        flange: flange,
      );
    } else {
      _paintFlatTinReel(
        canvas,
        cobalt: cobalt,
        gold: gold,
        oxide: oxide,
        flange: flange,
      );
    }

    canvas.restore();
  }

  void _paintPerspectiveTinReel(
    Canvas canvas, {
    required Color cobalt,
    required Color gold,
    required Color oxide,
    required Color flange,
  }) {
    // 1. Tangent ferric-oxide magnetic tape forked tuna-tail emerging right
    final Path tail =
        Path()
          ..moveTo(178.0, 138.0)
          ..cubicTo(200.0, 137.0, 214.0, 127.0, 232.0, 97.0)
          ..cubicTo(235.5, 91.0, 243.0, 94.5, 240.5, 101.5)
          ..cubicTo(234.5, 117.0, 228.0, 131.0, 222.5, 142.0)
          ..cubicTo(229.5, 150.5, 237.0, 162.5, 243.0, 176.5)
          ..cubicTo(245.5, 183.0, 238.0, 187.0, 234.0, 181.0)
          ..cubicTo(214.0, 154.0, 199.0, 154.0, 176.0, 155.0)
          ..close();
    canvas.drawPath(tail, Paint()..color = oxide);

    // 2. Bottom rolled brushed-steel seam + cylindrical tin body
    final Rect bottomOval = Rect.fromCenter(
      center: const Offset(114.0, 158.0),
      width: 176.0,
      height: 116.0,
    );
    final Path bottomSeam =
        Path()
          ..moveTo(26.0, 147.0)
          ..lineTo(26.0, 158.0)
          ..arcTo(bottomOval, math.pi, -math.pi, false)
          ..lineTo(202.0, 147.0)
          ..close();
    canvas.drawPath(
      bottomSeam,
      Paint()..color = TonaReelPalette.brushedSteelRim,
    );

    final Rect bodyBottomOval = Rect.fromCenter(
      center: const Offset(114.0, 149.0),
      width: 176.0,
      height: 116.0,
    );
    final Path wall =
        Path()
          ..moveTo(26.0, 104.0)
          ..lineTo(26.0, 149.0)
          ..arcTo(bodyBottomOval, math.pi, -math.pi, false)
          ..lineTo(202.0, 104.0)
          ..close();
    canvas.drawPath(wall, Paint()..color = cobalt);

    // 3. Yellowfin-gold label band across front of tin
    final Rect bandTop = Rect.fromCenter(
      center: const Offset(114.0, 117.0),
      width: 176.0,
      height: 116.0,
    );
    final Rect bandBot = Rect.fromCenter(
      center: const Offset(114.0, 137.0),
      width: 176.0,
      height: 116.0,
    );
    final Path goldBand =
        Path()
          ..moveTo(26.0, 117.0)
          ..arcTo(bandTop, math.pi, -math.pi, false)
          ..lineTo(202.0, 137.0)
          ..arcTo(bandBot, 0.0, math.pi, false)
          ..close();
    canvas.drawPath(goldBand, Paint()..color = gold);

    // Miniature tuna silhouette on front gold band
    final Path miniTuna =
        Path()
          ..moveTo(92.0, 178.5)
          ..lineTo(102.5, 183.2)
          ..cubicTo(111.5, 177.5, 125.5, 177.5, 135.5, 185.0)
          ..cubicTo(125.5, 192.5, 111.5, 192.5, 102.5, 186.8)
          ..lineTo(92.0, 191.5)
          ..lineTo(96.2, 185.0)
          ..close();
    canvas.drawPath(miniTuna, Paint()..color = TonaReelPalette.abyssNavy);

    // 4. Top rolled double-seam tin rim
    canvas.drawOval(
      Rect.fromCenter(
        center: const Offset(114.0, 104.0),
        width: 182.0,
        height: 120.2,
      ),
      Paint()..color = TonaReelPalette.brushedSteelRim,
    );
    canvas.drawOval(
      Rect.fromCenter(
        center: const Offset(114.0, 104.0),
        width: 176.0,
        height: 116.2,
      ),
      Paint()..color = TonaReelPalette.brushedSteelHighlight,
    );
    canvas.drawOval(
      Rect.fromCenter(
        center: const Offset(114.0, 104.0),
        width: 164.0,
        height: 108.2,
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );

    // 5. Foreshortened musical dubplate-tape platter + upright ♪ medallion inside top lid
    canvas.save();
    canvas.translate(114.0, 104.0);
    canvas.scale(1.0, 0.66);
    drawStudioMusicalTapePlatter(
      canvas,
      flangeRadius: 78.0,
      phaseRadians: phaseRadians,
      flangeColor: flange,
      hubGoldColor: gold,
      abyssColor: TonaReelPalette.abyssNavy,
      oxideColor: oxide,
      foreshortened25d: true,
    );
    canvas.restore();

    // 6. Riveted tin-can ring-pull tonearm tab on upper-left rim
    canvas.save();
    canvas.translate(62.0, 69.0);
    canvas.rotate(-33.0 * math.pi / 180.0);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(-25.0, -15.0, 42.0, 30.0),
        const Radius.circular(14.0),
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(-21.0, -11.0, 34.0, 22.0),
        const Radius.circular(10.0),
      ),
      Paint()..color = gold,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(-15.0, -6.0, 15.0, 12.0),
        const Radius.circular(5.5),
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );
    if (isRecording && !isFrozen) {
      canvas.drawCircle(
        const Offset(6.0, 0.0),
        10.5,
        Paint()
          ..shader = ui.Gradient.radial(const Offset(6.0, 0.0), 10.5, <Color>[
            TonaReelPalette.recordTallyRed.withValues(alpha: 0.72),
            TonaReelPalette.recordTallyRed.withValues(alpha: 0.0),
          ]),
      );
    }
    canvas.drawCircle(
      const Offset(6.0, 0.0),
      4.0,
      Paint()
        ..color =
            (isRecording && !isFrozen)
                ? TonaReelPalette.recordTallyRed
                : TonaReelPalette.abyssNavy,
    );
    canvas.restore();
  }

  void _paintFlatTinReel(
    Canvas canvas, {
    required Color cobalt,
    required Color gold,
    required Color oxide,
    required Color flange,
  }) {
    // Flowing acoustic-wave ferric-oxide magnetic tape flaring into compact tuna tail
    final Path tail =
        Path()
          ..moveTo(114.0, 196.0)
          ..cubicTo(142.0, 196.0, 154.0, 190.0, 168.0, 190.0)
          ..cubicTo(182.0, 190.0, 194.0, 182.0, 206.0, 164.0)
          ..cubicTo(209.5, 158.5, 217.5, 161.5, 215.5, 168.0)
          ..cubicTo(212.0, 179.0, 207.5, 187.5, 203.0, 194.5)
          ..cubicTo(208.5, 200.5, 214.0, 208.5, 218.5, 218.0)
          ..cubicTo(221.0, 223.5, 213.5, 227.5, 209.0, 222.5)
          ..cubicTo(196.0, 209.5, 184.0, 206.5, 168.0, 206.5)
          ..cubicTo(154.0, 206.5, 142.0, 212.0, 114.0, 212.0)
          ..close();
    canvas.drawPath(tail, Paint()..color = oxide);

    final Path tailHighlight =
        Path()
          ..moveTo(146.0, 201.0)
          ..cubicTo(160.0, 197.0, 176.0, 197.0, 194.0, 184.0);
    canvas.drawPath(
      tailHighlight,
      Paint()
        ..color = gold
        ..style = PaintingStyle.stroke
        ..strokeWidth = 3.2
        ..strokeCap = StrokeCap.round,
    );

    canvas.drawCircle(
      const Offset(114.0, 128.0),
      84.0,
      Paint()..color = cobalt,
    );

    canvas.save();
    canvas.translate(114.0, 128.0);
    canvas.rotate(-135.0 * math.pi / 180.0);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(46.0, -24.0, 62.0, 48.0),
        const Radius.circular(22.0),
      ),
      Paint()..color = cobalt,
    );
    canvas.restore();

    canvas.drawCircle(
      const Offset(114.0, 128.0),
      76.5,
      Paint()..color = TonaReelPalette.abyssNavy,
    );

    canvas.save();
    canvas.translate(114.0, 128.0);
    drawStudioMusicalTapePlatter(
      canvas,
      flangeRadius: 72.0,
      phaseRadians: phaseRadians,
      flangeColor: flange,
      hubGoldColor: gold,
      abyssColor: TonaReelPalette.abyssNavy,
      oxideColor: oxide,
    );
    canvas.restore();

    // Riveted -135 deg pull-ring / tonearm headshell tab
    canvas.save();
    canvas.translate(114.0, 128.0);
    canvas.rotate(-135.0 * math.pi / 180.0);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(50.0, -20.0, 54.0, 40.0),
        const Radius.circular(18.0),
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(54.0, -16.0, 46.0, 32.0),
        const Radius.circular(14.0),
      ),
      Paint()..color = gold,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(70.0, -9.0, 21.0, 18.0),
        const Radius.circular(8.0),
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );
    if (isRecording && !isFrozen) {
      canvas.drawCircle(
        const Offset(61.0, 0.0),
        12.0,
        Paint()
          ..shader = ui.Gradient.radial(const Offset(61.0, 0.0), 12.0, <Color>[
            TonaReelPalette.recordTallyRed.withValues(alpha: 0.72),
            TonaReelPalette.recordTallyRed.withValues(alpha: 0.0),
          ]),
      );
    }
    canvas.drawCircle(
      const Offset(61.0, 0.0),
      4.8,
      Paint()
        ..color =
            (isRecording && !isFrozen)
                ? TonaReelPalette.recordTallyRed
                : TonaReelPalette.abyssNavy,
    );
    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant TonaTinReelMarkPainter oldDelegate) =>
      oldDelegate.phaseRadians != phaseRadians ||
      oldDelegate.isLightMode != isLightMode ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isRecording != isRecording ||
      oldDelegate.perspective3d != perspective3d;
}

/// Interactive Hardware Device Rack visualizer painter for Tape / Reel / Looper / Lo-Fi / Cassette cards.
///
/// Renders a rotating Tona Tin-Reel supply wheel on the left feeding live wow/flutter-modulated
/// ferric-oxide tape across a glowing bias head and pinch roller into a compact forked tuna-tail
/// guide on the right, with direct finger-scrub flange coupling.
class TonaRackReelVisualizerPainter extends CustomPainter {
  const TonaRackReelVisualizerPainter({
    required this.phaseRadians,
    required this.driveNorm,
    required this.flutterNorm,
    this.scrubPhaseOffset = 0.0,
    this.isScrubbing = false,
    this.accentColor = AppConstants.accentAmber,
    this.isFrozen = false,
    this.isLightMode = false,
  });

  final double phaseRadians;
  final double driveNorm;
  final double flutterNorm;
  final double scrubPhaseOffset;
  final bool isScrubbing;
  final Color accentColor;
  final bool isFrozen;
  final bool isLightMode;

  double get effectivePhaseRadians =>
      isFrozen ? 0.0 : (phaseRadians + scrubPhaseOffset) % (math.pi * 2.0);

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    if (w <= 8.0 || h <= 8.0) return;

    final double effectivePhase = effectivePhaseRadians;
    final Color oxide =
        isFrozen
            ? TonaReelPalette.frozenSlate
            : Color.lerp(
              TonaReelPalette.ferricOxide,
              const Color(0xFFFF8A4C),
              (driveNorm.clamp(0.0, 1.0) * 0.55 + (isScrubbing ? 0.18 : 0.0))
                  .clamp(0.0, 1.0),
            )!;
    final Color cobalt =
        isFrozen ? TonaReelPalette.frozenSlate : TonaReelPalette.oceanCobalt;
    final Color gold =
        isFrozen ? TonaReelPalette.frozenSlate : TonaReelPalette.yellowfinGold;
    final Color flange =
        isLightMode
            ? TonaReelPalette.daylightFlange
            : TonaReelPalette.creamFlange;

    final double reelDiameter = math.min(h * 0.88, w * 0.56);
    final Offset reelCenter = Offset(reelDiameter * 0.56 + 3.0, h * 0.50);
    final double outerR = reelDiameter * 0.46;

    // 1. Live oxide tape ribbon from bottom of supply reel across bias head -> forked tuna tail
    final double tapeStartY = reelCenter.dy + outerR * 0.78;
    final double headX = (reelCenter.dx +
            outerR +
            (w - reelCenter.dx - outerR) * 0.45)
        .clamp(reelCenter.dx + outerR + 4.0, w - 12.0);
    final double tailBaseX = (w - 13.0).clamp(headX + 3.0, w - 6.0);
    final double waveAmp =
        isFrozen
            ? 0.0
            : (isScrubbing ? 0.35 : (0.6 + flutterNorm.clamp(0.0, 1.0) * 2.4));
    final double midWave = waveAmp * math.sin(effectivePhase * 3.0);

    final Paint tapeRibbonPaint =
        Paint()
          ..color = oxide
          ..style = PaintingStyle.stroke
          ..strokeWidth = isScrubbing ? 2.5 : 2.2
          ..strokeCap = StrokeCap.round;
    final Path tapeSpan =
        Path()
          ..moveTo(reelCenter.dx, tapeStartY)
          ..quadraticBezierTo(
            (reelCenter.dx + headX) * 0.5,
            tapeStartY + midWave,
            headX,
            h * 0.66,
          )
          ..quadraticBezierTo(
            (headX + tailBaseX) * 0.5,
            h * 0.56 - midWave * 0.7,
            tailBaseX,
            h * 0.50,
          );
    canvas.drawPath(tapeSpan, tapeRibbonPaint);

    // Compact forked tuna-tail tape guide at right edge
    final Path miniTail =
        Path()
          ..moveTo(tailBaseX - 2.0, h * 0.47)
          ..quadraticBezierTo(tailBaseX + 3.5, h * 0.42, w - 3.5, h * 0.30)
          ..lineTo(tailBaseX + 2.2, h * 0.50)
          ..lineTo(w - 3.5, h * 0.70)
          ..quadraticBezierTo(
            tailBaseX + 3.5,
            h * 0.58,
            tailBaseX - 2.0,
            h * 0.53,
          )
          ..close();
    canvas.drawPath(miniTail, Paint()..color = oxide);

    // Magnetic bias/saturation head block + capstan roller
    final double headGlowAlpha =
        isFrozen
            ? 0.0
            : (0.16 +
                    driveNorm.clamp(0.0, 1.0) * 0.38 +
                    (isScrubbing ? 0.22 : 0.0))
                .clamp(0.0, 0.85);
    if (headGlowAlpha > 0.0) {
      canvas.drawCircle(
        Offset(headX, h * 0.66),
        isScrubbing ? 8.0 : 6.5,
        Paint()
          ..shader = ui.Gradient.radial(
            Offset(headX, h * 0.66),
            isScrubbing ? 8.0 : 6.5,
            <Color>[
              gold.withValues(alpha: headGlowAlpha),
              gold.withValues(alpha: 0.0),
            ],
          ),
      );
    }
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromCenter(
          center: Offset(headX, h * 0.72),
          width: 7.5,
          height: 5.5,
        ),
        const Radius.circular(1.6),
      ),
      Paint()..color = cobalt,
    );

    // 2. Stationary ocean-cobalt tuna tin rim
    canvas.drawCircle(reelCenter, outerR, Paint()..color = cobalt);
    canvas.drawCircle(
      reelCenter,
      outerR * 0.90,
      Paint()..color = TonaReelPalette.abyssNavy,
    );

    // 3. Rotating dual-arc musical dubplate-tape platter + upright ♪ medallion
    canvas.save();
    canvas.translate(reelCenter.dx, reelCenter.dy);
    TonaTinReelMarkPainter.drawStudioMusicalTapePlatter(
      canvas,
      flangeRadius: outerR * 0.84,
      phaseRadians: effectivePhase,
      flangeColor: flange,
      hubGoldColor: gold,
      abyssColor: TonaReelPalette.abyssNavy,
      oxideColor: oxide,
    );
    canvas.restore();

    // 4. Riveted -135 deg pull-ring / tonearm headshell tab on top of outer rim
    canvas.save();
    canvas.translate(reelCenter.dx, reelCenter.dy);
    canvas.rotate(-135.0 * math.pi / 180.0);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(
          outerR * 0.58,
          -outerR * 0.24,
          outerR * 0.64,
          outerR * 0.48,
        ),
        Radius.circular(outerR * 0.21),
      ),
      Paint()..color = TonaReelPalette.abyssNavy,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(
          outerR * 0.64,
          -outerR * 0.18,
          outerR * 0.52,
          outerR * 0.36,
        ),
        Radius.circular(outerR * 0.15),
      ),
      Paint()..color = gold,
    );
    canvas.restore();

    // 5. Interactive X/Y parameter scrub dot (drive vs wow/flutter)
    final Color handleColor =
        (!isFrozen && isLightMode && accentColor.computeLuminance() > 0.35)
            ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
            : (isFrozen ? TonaReelPalette.frozenSlate : accentColor);
    final double hx = (driveNorm.clamp(0.0, 1.0) * (w - 10.0) + 5.0).clamp(
      5.0,
      w - 5.0,
    );
    final double hy = ((1.0 - flutterNorm.clamp(0.0, 1.0)) * (h - 10.0) + 5.0)
        .clamp(5.0, h - 5.0);
    canvas.drawCircle(
      Offset(hx, hy),
      isScrubbing ? 3.8 : 3.0,
      Paint()..color = handleColor,
    );
  }

  @override
  bool shouldRepaint(covariant TonaRackReelVisualizerPainter oldDelegate) =>
      oldDelegate.phaseRadians != phaseRadians ||
      oldDelegate.scrubPhaseOffset != scrubPhaseOffset ||
      oldDelegate.isScrubbing != isScrubbing ||
      oldDelegate.driveNorm != driveNorm ||
      oldDelegate.flutterNorm != flutterNorm ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isFrozen != isFrozen ||
      oldDelegate.isLightMode != isLightMode;
}
