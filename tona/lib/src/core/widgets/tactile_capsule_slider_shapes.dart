import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../features/preferences/theme_manager.dart';
import '../constants/app_constants.dart';

/// Tactile rounded capsule slider track with a subtle default-value tick mark.
class TactileCapsuleSliderTrackShape extends RoundedRectSliderTrackShape {
  const TactileCapsuleSliderTrackShape({
    required this.defaultValue,
    required this.tickColor,
    this.horizontalInset = _kHorizontalInset,
  });

  final double defaultValue;
  final Color tickColor;
  final double horizontalInset;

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
    final trackLeft = offset.dx + horizontalInset;
    final trackTop = offset.dy + (parentBox.size.height - trackHeight) / 2.0;
    final trackWidth = math.max(
      0.0,
      parentBox.size.width - horizontalInset * 2.0,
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
  const TactileCapsuleSliderThumbShape({
    required this.coreColor,
    this.radius = _kRadius,
    this.coreRadius = _kCoreRadius,
  });

  final Color coreColor;
  final double radius;
  final double coreRadius;
  static const double _kRadius = 6.5;
  static const double _kCoreRadius = 2.2;

  @override
  Size getPreferredSize(bool isEnabled, bool isDiscrete) =>
      Size.square(radius * 2.0);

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
        radius + 4.5 * activationAnimation.value,
        Paint()..color = thumbColor.withValues(alpha: 0.24),
      );
    }
    context.canvas.drawCircle(
      center,
      radius + activeBoost,
      Paint()..color = thumbColor,
    );
    context.canvas.drawCircle(
      center,
      coreRadius,
      Paint()..color = coreColor.withValues(alpha: 0.85),
    );
  }
}

/// Reusable tactile DAW parameter slider tile supporting desktop wheel-scrub,
/// double-tap label reset, and fat-finger touch sizing on `< 1024 px` viewports.
class TactileShaderSliderTile extends StatelessWidget {
  const TactileShaderSliderTile({
    super.key,
    required this.index,
    required this.label,
    required this.paramName,
    required this.value,
    required this.defaultValue,
    required this.tileWidth,
    required this.tileHeight,
    required this.isTouchSizing,
    required this.studioTheme,
    required this.isLightMode,
    required this.activeCyan,
    required this.onChanged,
    required this.onChangeEnd,
    required this.onReset,
    this.wheelStep = 0.02,
    this.labelKey,
    this.badgeKey,
    this.sliderKey,
  });

  final int index;
  final String label;
  final String paramName;
  final double value;
  final double defaultValue;
  final double tileWidth;
  final double tileHeight;
  final bool isTouchSizing;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final Color activeCyan;
  final ValueChanged<double> onChanged;
  final ValueChanged<double> onChangeEnd;
  final VoidCallback onReset;
  final double wheelStep;
  final Key? labelKey;
  final Key? badgeKey;
  final Key? sliderKey;

  @override
  Widget build(BuildContext context) {
    final isZero = value <= 0.005;
    final sliderAccent = isZero ? studioTheme.secondaryText : activeCyan;
    final trackBg =
        isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF0F172A);
    final tickColor =
        isLightMode
            ? const Color(0xFF64748B).withValues(alpha: 0.55)
            : Colors.white.withValues(alpha: 0.28);
    final bool compactTouch = isTouchSizing && tileWidth < 280.0;
    final double trackHeight =
        isTouchSizing ? (compactTouch ? 8.0 : 10.0) : 6.0;
    final double thumbRadius =
        isTouchSizing ? (compactTouch ? 9.0 : 10.0) : 6.5;
    final double coreRadius = isTouchSizing ? (compactTouch ? 2.8 : 3.2) : 2.2;
    final double horizontalInset =
        isTouchSizing ? (compactTouch ? 10.0 : 11.0) : 7.0;
    final double fontSize = isTouchSizing ? (compactTouch ? 10.5 : 11.0) : 10.0;
    final double innerGap = isTouchSizing && !compactTouch ? 6.0 : 4.0;
    final Widget labelWidget = Container(
      key: Key('shader_param_label_badge_p$index'),
      height: isTouchSizing ? 28.0 : 22.0,
      constraints: BoxConstraints(
        minWidth: isTouchSizing && !compactTouch ? 62.0 : 54.0,
        minHeight: 20.0,
      ),
      padding: const EdgeInsets.symmetric(horizontal: 2.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      alignment: Alignment.centerLeft,
      child: Text(
        label,
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.clip,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: fontSize,
          height: 1.0,
          letterSpacing: -0.2,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          color: isZero ? studioTheme.secondaryText : studioTheme.primaryText,
        ),
      ),
    );
    return Tooltip(
      message:
          '$label ($paramName) · Drag, scroll wheel, or double-tap label to reset',
      child: SizedBox(
        width: tileWidth,
        height: tileHeight,
        child: Row(
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: onReset,
              child:
                  labelKey != null
                      ? KeyedSubtree(
                        key: labelKey,
                        child: KeyedSubtree(key: badgeKey, child: labelWidget),
                      )
                      : labelWidget,
            ),
            SizedBox(width: innerGap),
            Expanded(
              child: Listener(
                onPointerSignal: (PointerSignalEvent event) {
                  if (event is! PointerScrollEvent ||
                      HardwareKeyboard.instance.isShiftPressed) {
                    return;
                  }
                  final dy = event.scrollDelta.dy;
                  if (dy.abs() < 0.1 || dy.abs() < event.scrollDelta.dx.abs()) {
                    return;
                  }
                  final step = dy < 0.0 ? wheelStep : -wheelStep;
                  final rounded =
                      ((value + step).clamp(0.0, 1.0) * 100.0).round() / 100.0;
                  onChanged(rounded);
                  onChangeEnd(rounded);
                },
                child: Builder(
                  builder: (BuildContext tileCtx) {
                    final slider = Slider(
                      key: Key('shader_param_p$index'),
                      value: value,
                      onChanged: onChanged,
                      onChangeEnd: onChangeEnd,
                    );
                    return SliderTheme(
                      data: SliderTheme.of(tileCtx).copyWith(
                        trackHeight: trackHeight,
                        trackShape: TactileCapsuleSliderTrackShape(
                          defaultValue: defaultValue,
                          tickColor: tickColor,
                          horizontalInset: horizontalInset,
                        ),
                        thumbShape: TactileCapsuleSliderThumbShape(
                          coreColor:
                              isLightMode
                                  ? Colors.white
                                  : studioTheme.background,
                          radius: thumbRadius,
                          coreRadius: coreRadius,
                        ),
                        overlayShape: SliderComponentShape.noOverlay,
                        activeTrackColor: sliderAccent.withValues(
                          alpha: isZero ? 0.45 : 0.85,
                        ),
                        inactiveTrackColor: trackBg,
                        thumbColor: sliderAccent,
                      ),
                      child:
                          sliderKey != null
                              ? KeyedSubtree(key: sliderKey, child: slider)
                              : slider,
                    );
                  },
                ),
              ),
            ),
            SizedBox(width: innerGap),
            SizedBox(
              width: isTouchSizing && !compactTouch ? 36.0 : 32.0,
              child: Text(
                '${(value * 100).round()}%',
                textAlign: TextAlign.right,
                maxLines: 1,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: fontSize,
                  height: 1.0,
                  fontWeight: isZero ? FontWeight.w400 : FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      isZero
                          ? studioTheme.secondaryText.withValues(alpha: 0.68)
                          : studioTheme.primaryText,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
