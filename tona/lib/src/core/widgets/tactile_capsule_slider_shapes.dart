import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../constants/app_constants.dart';

/// Tactile rounded capsule slider track with a subtle default-value tick mark.
class TactileCapsuleSliderTrackShape extends RoundedRectSliderTrackShape {
  const TactileCapsuleSliderTrackShape({
    required this.defaultValue,
    required this.tickColor,
  });

  final double defaultValue;
  final Color tickColor;

  static const double _kDefaultTrackHeight = 6.0;
  static const double _kHorizontalInset = 7.0;
  static const double _kTickOverhang = 1.5;

  @override
  Rect getPreferredRect({
    required RenderBox parentBox,
    Offset offset = Offset.zero,
    required SliderThemeData sliderTheme,
    bool isEnabled = false,
    bool isDiscrete = false,
  }) {
    final trackHeight = sliderTheme.trackHeight ?? _kDefaultTrackHeight;
    final trackLeft = offset.dx + _kHorizontalInset;
    final trackTop = offset.dy + (parentBox.size.height - trackHeight) / 2.0;
    final trackWidth = math.max(
      0.0,
      parentBox.size.width - _kHorizontalInset * 2.0,
    );
    return Rect.fromLTWH(trackLeft, trackTop, trackWidth, trackHeight);
  }

  @override
  void paint(
    PaintingContext context,
    Offset offset, {
    required RenderBox parentBox,
    required SliderThemeData sliderTheme,
    required Animation<double> enableAnimation,
    required Offset thumbCenter,
    Offset? secondaryOffset,
    bool isDiscrete = false,
    bool isEnabled = false,
    required TextDirection textDirection,
    double additionalActiveTrackHeight = 0.0,
  }) {
    super.paint(
      context,
      offset,
      parentBox: parentBox,
      sliderTheme: sliderTheme,
      enableAnimation: enableAnimation,
      thumbCenter: thumbCenter,
      secondaryOffset: secondaryOffset,
      isDiscrete: isDiscrete,
      isEnabled: isEnabled,
      textDirection: textDirection,
      additionalActiveTrackHeight: additionalActiveTrackHeight,
    );
    if (defaultValue > 0.01 && defaultValue < 0.99) {
      final rect = getPreferredRect(
        parentBox: parentBox,
        offset: offset,
        sliderTheme: sliderTheme,
      );
      final tickX = rect.left + rect.width * defaultValue;
      context.canvas.drawLine(
        Offset(tickX, rect.top - _kTickOverhang),
        Offset(tickX, rect.bottom + _kTickOverhang),
        Paint()
          ..color = tickColor
          ..strokeWidth = 1.2,
      );
    }
  }
}

/// Touch-friendly circular DAW slider thumb with inner contrast core and press halo.
class TactileCapsuleSliderThumbShape extends SliderComponentShape {
  const TactileCapsuleSliderThumbShape({required this.coreColor});

  final Color coreColor;
  static const double _kRadius = 6.5;
  static const double _kCoreRadius = 2.2;

  @override
  Size getPreferredSize(bool isEnabled, bool isDiscrete) =>
      const Size.square(_kRadius * 2.0);

  @override
  void paint(
    PaintingContext context,
    Offset center, {
    required Animation<double> activationAnimation,
    required Animation<double> enableAnimation,
    required bool isDiscrete,
    required TextPainter labelPainter,
    required RenderBox parentBox,
    required TextDirection textDirection,
    required double value,
    required double textScaleFactor,
    required Size sizeWithOverflow,
    required SliderThemeData sliderTheme,
  }) {
    final thumbColor = sliderTheme.thumbColor ?? AppConstants.accentCyan;
    final activeBoost = activationAnimation.value * 1.5;
    if (activationAnimation.value > 0.05) {
      context.canvas.drawCircle(
        center,
        _kRadius + 3.5 * activationAnimation.value,
        Paint()..color = thumbColor.withValues(alpha: 0.22),
      );
    }
    context.canvas.drawCircle(
      center,
      _kRadius + activeBoost,
      Paint()..color = thumbColor,
    );
    context.canvas.drawCircle(
      center,
      _kCoreRadius,
      Paint()..color = coreColor.withValues(alpha: 0.85),
    );
  }
}
