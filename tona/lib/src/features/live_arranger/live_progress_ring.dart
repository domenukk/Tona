import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../preferences/theme_manager.dart';

/// Progress ring status for a live clip slot.
enum ClipSlotRingStatus { idle, queued, playing }

/// Circular progress ring displaying clip playback progress and launch status (`SPEC.md` §16).
class ClipSlotProgressRing extends StatelessWidget {
  const ClipSlotProgressRing({
    super.key,
    required this.status,
    this.progress = 0.0,
    this.accentColor = AppConstants.accentCyan,
    this.size = 20.0,
    this.onDoubleTapReset,
  });

  final ClipSlotRingStatus status;
  final double progress;
  final Color accentColor;
  final double size;
  final VoidCallback? onDoubleTapReset;

  static StudioThemeData? _resolveTheme(StudioThemeScope? scope) {
    if (scope == null) return null;
    final StudioThemeData? mgrTheme = scope.themeManager?.theme;
    final StudioThemeData scopedTheme = scope.theme;
    if (mgrTheme != null &&
        (mgrTheme.mode == StudioThemeMode.abletonLight ||
            mgrTheme.background.computeLuminance() > 0.45 ||
            scopedTheme.background.computeLuminance() <= 0.45)) {
      return mgrTheme;
    }
    return scopedTheme;
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    if (scope?.themeManager != null) {
      return ListenableBuilder(
        listenable: scope!.themeManager!,
        builder: (BuildContext context, Widget? child) {
          return _buildRing(_resolveTheme(scope));
        },
      );
    }
    return _buildRing(_resolveTheme(scope));
  }

  Widget _buildRing(StudioThemeData? theme) {
    final bool isLightMode =
        theme != null &&
        (theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45);
    final Color effectiveAccent =
        isLightMode && accentColor.computeLuminance() > 0.35
            ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.45)!
            : accentColor;
    final Color effectiveQueuedColor =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final Color effectiveIdleColor =
        theme != null
            ? (isLightMode ? const Color(0xFF475569) : theme.mutedText)
            : AppConstants.mutedText;
    final Color effectiveTrackRingColor =
        theme != null
            ? (isLightMode ? const Color(0xFFCBD5E1) : theme.divider)
            : const Color(0xFF222B3D);

    final Widget ringBox = SizedBox(
      width: size,
      height: size,
      child: CustomPaint(
        painter: ProgressRingPainter(
          status: status,
          progress: progress.clamp(0.0, 1.0),
          accentColor: effectiveAccent,
          trackColor: effectiveTrackRingColor,
          queuedColor: effectiveQueuedColor,
          isLightMode: isLightMode,
        ),
        child: Center(
          child: _buildCenterIcon(
            effectiveAccent: effectiveAccent,
            effectiveQueuedColor: effectiveQueuedColor,
            effectiveIdleColor: effectiveIdleColor,
          ),
        ),
      ),
    );
    if (onDoubleTapReset != null) {
      return GestureDetector(
        key: const Key('clip_slot_progress_ring_reset_gesture'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: onDoubleTapReset,
        child: ringBox,
      );
    }
    return ringBox;
  }

  Widget _buildCenterIcon({
    required Color effectiveAccent,
    required Color effectiveQueuedColor,
    required Color effectiveIdleColor,
  }) {
    switch (status) {
      case ClipSlotRingStatus.playing:
        return TonaSvgIcon(
          TonaIcon.play,
          size: size * 0.6,
          color: effectiveAccent,
        );
      case ClipSlotRingStatus.queued:
        return TonaSvgIcon(
          TonaIcon.hourglass,
          size: size * 0.5,
          color: effectiveQueuedColor,
        );
      case ClipSlotRingStatus.idle:
        return TonaSvgIcon(
          TonaIcon.play,
          size: size * 0.5,
          color: effectiveIdleColor,
        );
    }
  }
}

/// Custom painter for [ClipSlotProgressRing] exposing resolved ring colors for testing.
class ProgressRingPainter extends CustomPainter {
  const ProgressRingPainter({
    required this.status,
    required this.progress,
    required this.accentColor,
    this.trackColor = const Color(0xFF222B3D),
    this.queuedColor = AppConstants.accentAmber,
    this.isLightMode = false,
  });

  final ClipSlotRingStatus status;
  final double progress;
  final Color accentColor;
  final Color trackColor;
  final Color queuedColor;
  final bool isLightMode;

  Color get effectiveAccentColor =>
      isLightMode && accentColor.computeLuminance() > 0.35
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color get effectiveQueuedColor =>
      isLightMode && queuedColor.computeLuminance() > 0.35
          ? Color.lerp(queuedColor, const Color(0xFF0F172A), 0.38)!
          : queuedColor;

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2.0, size.height / 2.0);
    final radius = (size.width - 2.5) / 2.0;

    final bgPaint =
        Paint()
          ..color = trackColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.0;

    canvas.drawCircle(center, radius, bgPaint);

    if (status == ClipSlotRingStatus.playing) {
      final ringPaint =
          Paint()
            ..color = effectiveAccentColor
            ..style = PaintingStyle.stroke
            ..strokeCap = StrokeCap.round
            ..strokeWidth = 2.5;

      final sweepAngle = 2.0 * math.pi * (progress > 0.0 ? progress : 0.05);
      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius),
        -math.pi / 2.0,
        sweepAngle,
        false,
        ringPaint,
      );
    } else if (status == ClipSlotRingStatus.queued) {
      final queuedPaint =
          Paint()
            ..color = effectiveQueuedColor
            ..style = PaintingStyle.stroke
            ..strokeCap = StrokeCap.round
            ..strokeWidth = 2.0;

      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius),
        -math.pi / 2.0,
        1.5 * math.pi,
        false,
        queuedPaint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant ProgressRingPainter oldDelegate) {
    return oldDelegate.status != status ||
        oldDelegate.progress != progress ||
        oldDelegate.accentColor != accentColor ||
        oldDelegate.trackColor != trackColor ||
        oldDelegate.queuedColor != queuedColor ||
        oldDelegate.isLightMode != isLightMode;
  }
}
