import 'package:flutter/material.dart';

import '../constants/app_constants.dart';

/// Restrained backlit phosphor hardware visual constants shared across TonaDAW widgets.
abstract final class PhosphorStyle {
  /// Pitch-black recessed OLED display well color.
  static const Color oledWellBackground = Color(0xFF070707);

  /// Subtle warm recessed rim around OLED wells.
  static const Color oledWellBorder = Color(0xFF2E2A24);

  /// Warm phosphor amber primary glow token (`#F5CF58`).
  static const Color phosphorAmber = Color(0xFFF5CF58);

  /// Hot cream-amber inner core highlight for backlit keycaps.
  static const Color phosphorAmberCore = Color(0xFFFFF2B2);

  /// Burnt coral secondary backlit accent (`#E86A38`).
  static const Color phosphorCoral = Color(0xFFE86A38);

  /// Unlit recessed tally pip well.
  static const Color inactivePipFill = Color(0xFF2A261E);

  /// Unlit segmented LED bar cell.
  static const Color inactiveSegmentFill = Color(0xFF242019);

  /// Returns a restrained single-layer backlit shadow list when [active] in dark themes.
  static List<BoxShadow> backlitGlow({
    required Color color,
    required bool active,
    required bool isLightTheme,
    double blurRadius = 11.0,
    double alpha = 0.28,
  }) {
    if (!active || isLightTheme) {
      return const <BoxShadow>[];
    }
    return <BoxShadow>[
      BoxShadow(
        color: color.withValues(alpha: alpha),
        blurRadius: blurRadius,
        spreadRadius: 0.5,
      ),
    ];
  }
}

/// Tiny `5×5 px` hardware status LED tally pip (monochrome/recessed when off, glowing when lit).
class PhosphorLedPip extends StatelessWidget {
  const PhosphorLedPip({
    super.key,
    required this.active,
    this.activeColor = PhosphorStyle.phosphorAmber,
    this.isLightTheme = false,
    this.size = 5.5,
  });

  final bool active;
  final Color activeColor;
  final bool isLightTheme;
  final double size;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color:
            active
                ? activeColor
                : (isLightTheme
                    ? const Color(0xFFB8B8B8)
                    : PhosphorStyle.inactivePipFill),
        borderRadius: BorderRadius.circular(1.5),
        boxShadow: PhosphorStyle.backlitGlow(
          color: activeColor,
          active: active,
          isLightTheme: isLightTheme,
          blurRadius: 6.0,
          alpha: 0.45,
        ),
      ),
    );
  }
}

/// Recessed `#070707` glass OLED readout well (e.g., live sounding chord `Csus`, `Cm9`).
class PhosphorOledWell extends StatelessWidget {
  const PhosphorOledWell({
    super.key,
    required this.text,
    this.width = 68.0,
    this.height = 24.0,
    this.fontSize = 12.0,
    this.textColor = const Color(0xFFF8F4EA),
    this.glowColor = PhosphorStyle.phosphorAmber,
    this.isActive = false,
  });

  final String text;
  final double width;
  final double height;
  final double fontSize;
  final Color textColor;
  final Color glowColor;
  final bool isActive;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: width,
      height: height,
      alignment: Alignment.center,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: BoxDecoration(
        color: PhosphorStyle.oledWellBackground,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color:
              isActive
                  ? glowColor.withValues(alpha: 0.55)
                  : PhosphorStyle.oledWellBorder,
          width: 0.8,
        ),
      ),
      child: Text(
        text,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: fontSize,
          height: 1.0,
          fontWeight: FontWeight.w700,
          color: textColor,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          shadows:
              isActive
                  ? <Shadow>[
                    Shadow(
                      color: glowColor.withValues(alpha: 0.42),
                      blurRadius: 6.0,
                    ),
                  ]
                  : const <Shadow>[],
        ),
      ),
    );
  }
}

/// Segmented phosphor LED bar-ladder indicator with subtle bleed onto the next unlit segment.
class SegmentedPhosphorBar extends StatelessWidget {
  const SegmentedPhosphorBar({
    super.key,
    required this.normalizedValue,
    this.segments = 10,
    this.width = 22.0,
    this.height = 48.0,
    this.activeColor = PhosphorStyle.phosphorAmber,
    this.isLightTheme = false,
    this.axis = Axis.vertical,
  });

  final double normalizedValue;
  final int segments;
  final double width;
  final double height;
  final Color activeColor;
  final bool isLightTheme;
  final Axis axis;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: width,
      height: height,
      child: CustomPaint(
        painter: _SegmentedPhosphorBarPainter(
          normalizedValue: normalizedValue.clamp(0.0, 1.0),
          segments: segments.clamp(2, 24),
          activeColor: activeColor,
          isLightTheme: isLightTheme,
          axis: axis,
        ),
      ),
    );
  }
}

class _SegmentedPhosphorBarPainter extends CustomPainter {
  const _SegmentedPhosphorBarPainter({
    required this.normalizedValue,
    required this.segments,
    required this.activeColor,
    required this.isLightTheme,
    required this.axis,
  });

  final double normalizedValue;
  final int segments;
  final Color activeColor;
  final bool isLightTheme;
  final Axis axis;

  static const double _mullionPx = 1.5;

  @override
  void paint(Canvas canvas, Size size) {
    final exactLit = normalizedValue * segments;
    final fullLit = exactLit.floor();
    final unlitColor =
        isLightTheme
            ? const Color(0xFFD0D0D0)
            : PhosphorStyle.inactiveSegmentFill;
    final hotCore =
        Color.lerp(activeColor, PhosphorStyle.phosphorAmberCore, 0.35) ??
        activeColor;

    if (axis == Axis.vertical) {
      final segH =
          (size.height - _mullionPx * (segments - 1)) / segments.toDouble();
      if (segH <= 0.5) return;
      for (var i = 0; i < segments; i++) {
        final top = size.height - (i + 1) * segH - i * _mullionPx;
        final rect = RRect.fromRectAndRadius(
          Rect.fromLTWH(0.0, top, size.width, segH),
          const Radius.circular(1.0),
        );
        _paintSegment(canvas, rect, i, fullLit, exactLit, unlitColor, hotCore);
      }
    } else {
      final segW =
          (size.width - _mullionPx * (segments - 1)) / segments.toDouble();
      if (segW <= 0.5) return;
      for (var i = 0; i < segments; i++) {
        final left = i * (segW + _mullionPx);
        final rect = RRect.fromRectAndRadius(
          Rect.fromLTWH(left, 0.0, segW, size.height),
          const Radius.circular(1.0),
        );
        _paintSegment(canvas, rect, i, fullLit, exactLit, unlitColor, hotCore);
      }
    }
  }

  void _paintSegment(
    Canvas canvas,
    RRect rect,
    int index,
    int fullLit,
    double exactLit,
    Color unlitColor,
    Color hotCore,
  ) {
    if (index < fullLit) {
      final t = (index + 1) / segments.toDouble();
      final fill = Color.lerp(activeColor, hotCore, t * 0.6) ?? activeColor;
      if (!isLightTheme && index == fullLit - 1) {
        canvas.drawRRect(
          rect,
          Paint()
            ..color = activeColor.withValues(alpha: 0.30)
            ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 4.0),
        );
      }
      canvas.drawRRect(rect, Paint()..color = fill);
    } else if (index == fullLit && exactLit - fullLit > 0.08) {
      final frac = (exactLit - fullLit).clamp(0.0, 1.0);
      final fill = Color.lerp(unlitColor, activeColor, frac) ?? activeColor;
      canvas.drawRRect(rect, Paint()..color = fill);
    } else if (!isLightTheme && index == fullLit && fullLit > 0) {
      // Subtle ambient phosphor bleed onto the first unlit neighbor cell.
      final bleed = Color.lerp(unlitColor, activeColor, 0.14) ?? unlitColor;
      canvas.drawRRect(rect, Paint()..color = bleed);
    } else {
      canvas.drawRRect(rect, Paint()..color = unlitColor);
    }
  }

  @override
  bool shouldRepaint(covariant _SegmentedPhosphorBarPainter oldDelegate) {
    return oldDelegate.normalizedValue != normalizedValue ||
        oldDelegate.segments != segments ||
        oldDelegate.activeColor != activeColor ||
        oldDelegate.isLightTheme != isLightTheme ||
        oldDelegate.axis != axis;
  }
}
