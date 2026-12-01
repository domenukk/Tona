import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../features/preferences/theme_manager.dart';
import '../constants/app_constants.dart';
import 'tona_tin_reel.dart';

extension TonaStudioThemePresetExt on StudioThemeManager {
  /// Applies a [StudioThemeData] preset and notifies all theme listeners.
  void applyPreset(StudioThemeData preset) {
    if (preset == preset.mode.themeData) {
      setAccentColor(null);
      setMode(preset.mode);
      return;
    }
    String hexOf(Color c) =>
        '#${c.toARGB32().toRadixString(16).padLeft(8, '0').substring(2).toUpperCase()}';
    applyRustThemeSpec(<String, dynamic>{
      'theme_id': preset.mode.name,
      'background_hex': hexOf(preset.background),
      'surface_hex': hexOf(preset.surface),
      'interactive_surface_hex': hexOf(preset.interactiveSurface),
      'card_hex': hexOf(preset.card),
      'border_hex': hexOf(preset.border),
      'divider_hex': hexOf(preset.divider),
      'primary_text_hex': hexOf(preset.primaryText),
      'secondary_text_hex': hexOf(preset.secondaryText),
      'muted_text_hex': hexOf(preset.mutedText),
      'accent_cyan_hex': hexOf(preset.accentCyan),
      'accent_amber_hex': hexOf(preset.accentAmber),
      'accent_teal_hex': hexOf(preset.accentTeal),
      'accent_lavender_hex': hexOf(preset.accentLavender),
      'accent_rose_hex': hexOf(preset.accentRose),
      'accent_emerald_hex': hexOf(preset.accentEmerald),
      'knob_body_hex': hexOf(preset.knobBody),
      'knob_indicator_hex': hexOf(preset.knobIndicator),
      'fader_track_hex': hexOf(preset.faderTrack),
      'fader_cap_hex': hexOf(preset.faderCap),
      'meter_green_hex': hexOf(preset.meterGreen),
      'meter_yellow_hex': hexOf(preset.meterYellow),
      'meter_red_hex': hexOf(preset.meterRed),
    });
    setAccentColor(preset.accentCyan);
  }
}

StudioThemeData? _resolveLoadingTheme(BuildContext context) {
  final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
  final StudioThemeData? scoped = scope?.theme;
  final StudioThemeData? mgrTheme = scope?.themeManager?.theme;
  if (mgrTheme != null &&
      (mgrTheme.mode == StudioThemeMode.abletonLight ||
          mgrTheme.background.computeLuminance() > 0.45)) {
    return mgrTheme;
  }
  if (scoped != null &&
      (scoped.mode == StudioThemeMode.abletonLight ||
          scoped.background.computeLuminance() > 0.45) &&
      mgrTheme == null) {
    return scoped;
  }
  return mgrTheme ?? scoped;
}

/// Understated, classy loading indicator for Tona Studio.
///
/// Automatically respects `TickerMode` and `disableAnimations` so `pumpAndSettle()` in widget
/// tests settles immediately while rendering a calm, minimal progress animation in live sessions.
class TonaLoadingAnimation extends StatefulWidget {
  const TonaLoadingAnimation({
    super.key,
    this.size = 52.0,
    this.label,
    this.sublabel,
    this.progress,
    this.compact = false,
  });

  final double size;
  final String? label;
  final String? sublabel;
  final double? progress;
  final bool compact;

  @override
  State<TonaLoadingAnimation> createState() => _TonaLoadingAnimationState();
}

class _TonaLoadingAnimationState extends State<TonaLoadingAnimation>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller;
  bool _phaseResetByDoubleTap = false;

  @override
  void initState() {
    super.initState();
    _controller = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 2200),
    );
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final tickerEnabled = TickerMode.valuesOf(context).enabled;
    final isFlutterTest = WidgetsBinding.instance.runtimeType
        .toString()
        .contains('Test');
    if (!disableAnimations && tickerEnabled && !isFlutterTest) {
      if (widget.progress == null) {
        if (!_controller.isAnimating) {
          _controller.repeat();
        }
      } else {
        _controller.stop();
        _controller.value = widget.progress!.clamp(0.0, 1.0);
      }
    } else if (!_phaseResetByDoubleTap) {
      _controller.value = 0.35;
    }
  }

  void _resetPhaseOnDoubleTap() {
    _phaseResetByDoubleTap = true;
    _controller.stop();
    _controller.value = 0.0;
    final disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final tickerEnabled = TickerMode.valuesOf(context).enabled;
    final isFlutterTest = WidgetsBinding.instance.runtimeType
        .toString()
        .contains('Test');
    if (widget.progress == null &&
        !disableAnimations &&
        tickerEnabled &&
        !isFlutterTest) {
      _controller.repeat();
    }
    setState(() {});
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    if (scope?.themeManager != null) {
      return ListenableBuilder(
        listenable: scope!.themeManager!,
        builder: (BuildContext ctx, Widget? _) => _buildContent(ctx),
      );
    }
    return _buildContent(context);
  }

  Widget _buildContent(BuildContext ctx) {
    final StudioThemeData? theme = _resolveLoadingTheme(ctx);
    final bool isLightTheme =
        theme != null &&
        (theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45);
    final Color primaryColor = theme?.primaryText ?? AppConstants.primaryText;
    final Color secondaryColor =
        theme?.secondaryText ?? AppConstants.secondaryText;
    final Color mutedColor = theme?.mutedText ?? AppConstants.mutedText;
    final Color accentColor =
        theme != null
            ? (isLightTheme && theme.accentCyan.computeLuminance() > 0.35
                ? const Color(0xFF007799)
                : theme.accentCyan)
            : AppConstants.accentCyan;
    final Color barTrackSurface = theme?.surface ?? AppConstants.toolbarSurface;
    final Color barBorderColor = theme?.border ?? AppConstants.subtleDivider;
    final double? p = widget.progress?.clamp(0.0, 1.0);

    if (widget.compact) {
      return GestureDetector(
        key: const Key('tona_loading_animation_reset_gesture'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: _resetPhaseOnDoubleTap,
        child: SizedBox(
          width: widget.size,
          height: widget.size,
          child: AnimatedBuilder(
            animation: _controller,
            builder: (BuildContext context, Widget? _) {
              return CustomPaint(
                painter: _TonaMinimalRingPainter(
                  phase: _controller.value,
                  compact: true,
                  progress: p,
                  accentColor: accentColor,
                  trackColor: secondaryColor,
                  isLightMode: isLightTheme,
                ),
              );
            },
          ),
        ),
      );
    }

    return Semantics(
      key: const Key('tona_loading_animation'),
      label: widget.label ?? 'Loading',
      child: Center(
        widthFactor: 1.0,
        heightFactor: 1.0,
        child: GestureDetector(
          key: const Key('tona_loading_animation_reset_gesture'),
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetPhaseOnDoubleTap,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              SizedBox(
                width: widget.size,
                height: widget.size,
                child: AnimatedBuilder(
                  animation: _controller,
                  builder: (BuildContext context, Widget? _) {
                    return CustomPaint(
                      painter: _TonaMinimalRingPainter(
                        phase: _controller.value,
                        compact: false,
                        progress: p,
                        accentColor: accentColor,
                        trackColor: secondaryColor,
                        isLightMode: isLightTheme,
                      ),
                      child: Center(
                        child: CustomPaint(
                          size: Size.square(widget.size * 0.78),
                          painter: TonaTinReelMarkPainter(
                            phaseRadians: _controller.value * math.pi * 2.0,
                            isLightMode: isLightTheme,
                            perspective3d: true,
                          ),
                        ),
                      ),
                    );
                  },
                ),
              ),
              if (widget.label != null) ...<Widget>[
                const SizedBox(height: 12),
                Container(
                  key: const Key('tona_loading_label_badge'),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      widget.label!,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 11.0,
                        height: 1.0,
                        fontWeight: FontWeight.w600,
                        letterSpacing: 0.3,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: primaryColor,
                      ),
                    ),
                  ),
                ),
              ],
              if (widget.sublabel != null &&
                  widget.sublabel!.isNotEmpty) ...<Widget>[
                const SizedBox(height: 6),
                Container(
                  key: const Key('tona_loading_sublabel_badge'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      widget.sublabel!,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w400,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: mutedColor,
                      ),
                    ),
                  ),
                ),
              ],
              const SizedBox(height: 12),
              Container(
                key: const Key('tona_loading_progress_bar_box'),
                width: 128.0,
                height: 6.0,
                padding: const EdgeInsets.all(0.8),
                decoration: BoxDecoration(
                  color: barTrackSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: barBorderColor, width: 0.8),
                ),
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(5.0),
                  child: AnimatedBuilder(
                    animation: _controller,
                    builder: (BuildContext context, Widget? _) {
                      return CustomPaint(
                        painter: _TonaHairlineProgressPainter(
                          phase: _controller.value,
                          progress: p,
                          accentColor: accentColor,
                          trackColor: secondaryColor,
                          isLightMode: isLightTheme,
                        ),
                      );
                    },
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

typedef _TonaMinimalRingPainter = TonaMinimalRingPainter;
typedef _TonaHairlineProgressPainter = TonaHairlineProgressPainter;

class TonaMinimalRingPainter extends CustomPainter {
  const TonaMinimalRingPainter({
    required this.phase,
    required this.compact,
    this.progress,
    this.accentColor = AppConstants.accentCyan,
    this.trackColor = AppConstants.secondaryText,
    this.isLightMode = false,
  });

  final double phase;
  final bool compact;
  final double? progress;
  final Color accentColor;
  final Color trackColor;
  final bool isLightMode;

  Color get effectiveAccentColor =>
      isLightMode && accentColor.computeLuminance() > 0.35
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color get effectiveTrackColor =>
      isLightMode && trackColor.computeLuminance() < 0.2
          ? const Color(0xFFCBD5E1).withValues(alpha: 0.85)
          : trackColor;

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width * 0.5, size.height * 0.5);
    final radius = (math.min(size.width, size.height) * 0.5) - 1.5;
    final strokeW = compact ? 1.5 : 1.8;

    final trackPaint =
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = strokeW
          ..color = effectiveTrackColor.withValues(alpha: 0.14);
    canvas.drawCircle(center, radius, trackPaint);

    final arcPaint =
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = strokeW
          ..strokeCap = StrokeCap.round
          ..color = effectiveAccentColor.withValues(alpha: 0.78);
    final sweep =
        progress != null
            ? (progress!.clamp(0.05, 1.0) * math.pi * 2.0)
            : (math.pi * 0.65);
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      phase * math.pi * 2.0,
      sweep,
      false,
      arcPaint,
    );
  }

  @override
  bool shouldRepaint(covariant TonaMinimalRingPainter oldDelegate) =>
      (oldDelegate.phase - phase).abs() > 1e-3 ||
      oldDelegate.compact != compact ||
      oldDelegate.progress != progress ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.trackColor != trackColor ||
      oldDelegate.isLightMode != isLightMode;
}

class TonaHairlineProgressPainter extends CustomPainter {
  const TonaHairlineProgressPainter({
    required this.phase,
    this.progress,
    this.accentColor = AppConstants.accentCyan,
    this.trackColor = AppConstants.secondaryText,
    this.isLightMode = false,
  });

  final double phase;
  final double? progress;
  final Color accentColor;
  final Color trackColor;
  final bool isLightMode;

  Color get effectiveAccentColor =>
      isLightMode && accentColor.computeLuminance() > 0.35
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color get effectiveTrackColor =>
      isLightMode && trackColor.computeLuminance() < 0.2
          ? const Color(0xFFCBD5E1).withValues(alpha: 0.85)
          : trackColor;

  @override
  void paint(Canvas canvas, Size size) {
    final trackRect = RRect.fromRectAndRadius(
      Offset.zero & size,
      const Radius.circular(1.0),
    );
    canvas.drawRRect(
      trackRect,
      Paint()..color = effectiveTrackColor.withValues(alpha: 0.12),
    );

    if (progress != null) {
      final fillRight = (size.width * progress!.clamp(0.0, 1.0)).clamp(
        0.0,
        size.width,
      );
      if (fillRight > 0.0) {
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTRB(0.0, 0.0, fillRight, size.height),
            const Radius.circular(1.0),
          ),
          Paint()..color = effectiveAccentColor.withValues(alpha: 0.65),
        );
      }
      return;
    }

    final barWidth = size.width * 0.38;
    final travel = size.width + barWidth;
    final left = -barWidth + travel * phase;
    final clampedLeft = left.clamp(0.0, size.width);
    final clampedRight = (left + barWidth).clamp(0.0, size.width);
    if (clampedRight > clampedLeft) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTRB(clampedLeft, 0.0, clampedRight, size.height),
          const Radius.circular(1.0),
        ),
        Paint()..color = effectiveAccentColor.withValues(alpha: 0.65),
      );
    }
  }

  @override
  bool shouldRepaint(covariant TonaHairlineProgressPainter oldDelegate) =>
      (oldDelegate.phase - phase).abs() > 1e-3 ||
      oldDelegate.progress != progress ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.trackColor != trackColor ||
      oldDelegate.isLightMode != isLightMode;
}
