import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../features/midi/midi_learn_manager.dart';
import '../../features/midi/midi_models.dart';
import '../../features/preferences/theme_manager.dart';
import '../constants/app_constants.dart';
import '../icons/tona_icons.dart';
import 'tactile_rotary_knob.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

StudioThemeData _resolveControlStudioTheme(BuildContext context) {
  final scope = StudioThemeScope.maybeOf(context);
  final scoped = scope?.theme;
  final mgrTheme = scope?.themeManager?.theme;
  if (scoped != null &&
      (scoped.mode == StudioThemeMode.abletonLight ||
          scoped.background.computeLuminance() > 0.45 ||
          (mgrTheme != null && scoped.mode != mgrTheme.mode)) &&
      (mgrTheme == null ||
          (mgrTheme.mode != StudioThemeMode.abletonLight &&
              mgrTheme.background.computeLuminance() <= 0.45))) {
    return scoped;
  }
  return mgrTheme ?? scoped ?? StudioThemeData.nordicObsidian;
}

/// Shared, theme-aware tactile arcade-pop rotary encoder knob used across
/// Device Chains, Macro Racks, Mixer Strips, and Inspector panels.
class TonaRotaryKnob extends StatefulWidget {
  const TonaRotaryKnob({
    super.key,
    required this.label,
    required this.normalizedValue,
    required this.formattedValue,
    required this.accentColor,
    required this.onChanged,
    this.onChangeEnd,
    this.formatDragValue,
    this.paramId,
    this.size = 38.0,
    this.isBipolar = false,
    this.onResetToDefault,
    this.onHoverInfo,
    this.peerGhostValue,
    this.peerGhostColor,
    this.peerGhostName,
    this.showValueText = true,
    this.horizontalCompact = false,
  });

  final String label;
  final double normalizedValue;
  final String formattedValue;
  final Color accentColor;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;
  final String Function(double normalized)? formatDragValue;
  final String? paramId;
  final double size;
  final bool isBipolar;
  final VoidCallback? onResetToDefault;
  final ValueChanged<String>? onHoverInfo;
  final double? peerGhostValue;
  final Color? peerGhostColor;
  final String? peerGhostName;
  final bool showValueText;
  final bool horizontalCompact;

  @override
  State<TonaRotaryKnob> createState() => _TonaRotaryKnobState();
}

class _TonaRotaryKnobState extends State<TonaRotaryKnob> {
  double? _dragNormalized;
  bool _isDragging = false;

  @override
  void didUpdateWidget(covariant TonaRotaryKnob oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.normalizedValue != widget.normalizedValue && !_isDragging) {
      _dragNormalized = null;
    }
  }

  @override
  Widget build(BuildContext context) {
    final midiLearn = MidiLearnManager.instance;
    final themeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    final listenable =
        themeManager != null
            ? Listenable.merge(<Listenable>[midiLearn, themeManager])
            : midiLearn;
    final effectiveId = widget.paramId ?? widget.label.toLowerCase();
    final effectiveNorm = (_dragNormalized ?? widget.normalizedValue).clamp(
      0.0,
      1.0,
    );
    final effectiveFormatted =
        (_dragNormalized != null && widget.formatDragValue != null)
            ? widget.formatDragValue!(effectiveNorm)
            : widget.formattedValue;
    final learnTarget = MidiLearnTarget(
      id: effectiveId,
      label: widget.label,
      category: 'Knob',
      minValue: 0.0,
      maxValue: 1.0,
      defaultValue: 0.5,
      currentValueGetter: () => effectiveNorm,
      onValueChanged: (double v) {
        widget.onChanged(v);
        widget.onChangeEnd?.call(v);
      },
    );

    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final theme = _resolveControlStudioTheme(context);
        final isTarget = midiLearn.selectedTarget?.id == effectiveId;
        final learnedBinding = midiLearn.getBindingForTarget(effectiveId);
        final isLightMode =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final effectiveAccent =
            (isLightMode && widget.accentColor.computeLuminance() > 0.20)
                ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.65)!
                : widget.accentColor;
        final effectivePeerGhostColor =
            (isLightMode &&
                    widget.peerGhostColor != null &&
                    widget.peerGhostColor!.computeLuminance() > 0.35)
                ? Color.lerp(
                  widget.peerGhostColor!,
                  const Color(0xFF0F172A),
                  0.45,
                )!
                : widget.peerGhostColor;
        final targetAmber =
            (isLightMode && theme.accentAmber.computeLuminance() > 0.22)
                ? Color.lerp(theme.accentAmber, const Color(0xFF0F172A), 0.58)!
                : theme.accentAmber;

        final dialStack = Stack(
          alignment: Alignment.center,
          clipBehavior: Clip.none,
          children: <Widget>[
            SizedBox(
              width: widget.size,
              height: widget.size,
              child: CustomPaint(
                painter: _TonaRotaryKnobPainter(
                  normalizedValue: effectiveNorm,
                  accentColor: effectiveAccent,
                  knobBodyColor:
                      isLightMode && theme.knobBody.computeLuminance() <= 0.45
                          ? theme.card
                          : theme.knobBody,
                  trackColor:
                      isLightMode && theme.faderTrack.computeLuminance() <= 0.45
                          ? theme.interactiveSurface
                          : theme.faderTrack,
                  borderColor: theme.border,
                  isBipolar: widget.isBipolar,
                  isLightMode: isLightMode,
                  peerGhostValue: widget.peerGhostValue,
                  peerGhostColor: effectivePeerGhostColor,
                ),
              ),
            ),
            if (learnedBinding != null)
              Positioned(
                bottom: -2.0,
                right: -2.0,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => midiLearn.unbindTarget(effectiveId),
                  onSecondaryTap: () => midiLearn.unbindTarget(effectiveId),
                  child: Container(
                    key: Key('rotary_knob_cc_badge_$effectiveId'),
                    height: 16.0,
                    padding: const EdgeInsets.symmetric(horizontal: 3.5),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'CC${learnedBinding.cc}',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w800,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              isLightMode &&
                                      theme.accentCyan.computeLuminance() > 0.20
                                  ? Color.lerp(
                                    theme.accentCyan,
                                    const Color(0xFF0F172A),
                                    0.65,
                                  )!
                                  : theme.accentCyan,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
          ],
        );

        return RepaintBoundary(
          child: MouseRegion(
            cursor: SystemMouseCursors.resizeUpDown,
            onEnter:
                (_) => widget.onHoverInfo?.call(
                  '${widget.label} ($effectiveFormatted)',
                ),
            onExit: (_) => widget.onHoverInfo?.call(''),
            child: TonaZeroLatencyTap(
              behavior: HitTestBehavior.opaque,
              onTap:
                  midiLearn.isLearnModeActive
                      ? () => midiLearn.selectTarget(learnTarget)
                      : null,
              onSecondaryTap: () {
                if (!midiLearn.isLearnModeActive) {
                  midiLearn.toggleLearnMode(true);
                }
                midiLearn.selectTarget(learnTarget);
              },
              onDoubleTap: () {
                if (!TactileRotaryKnob.activeDefaultDoubleClickReset) {
                  return;
                }
                setState(() {
                  _isDragging = false;
                  _dragNormalized = null;
                });
                widget.onResetToDefault?.call();
                midiLearn.sendFeedbackForTarget(
                  effectiveId,
                  learnTarget.defaultValue,
                );
              },
              onVerticalDragStart: (_) {
                setState(() {
                  _isDragging = true;
                  _dragNormalized = widget.normalizedValue.clamp(0.0, 1.0);
                });
              },
              onVerticalDragUpdate: (details) {
                final base = (_dragNormalized ?? widget.normalizedValue).clamp(
                  0.0,
                  1.0,
                );
                final sweep =
                    HardwareKeyboard.instance.isShiftPressed ? 1100.0 : 110.0;
                final delta = -details.delta.dy / sweep;
                final nextNorm = (base + delta).clamp(0.0, 1.0);
                setState(() => _dragNormalized = nextNorm);
                widget.onChanged(nextNorm);
                midiLearn.sendFeedbackForTarget(effectiveId, nextNorm);
                final fmt =
                    widget.formatDragValue?.call(nextNorm) ??
                    widget.formattedValue;
                widget.onHoverInfo?.call('${widget.label} ($fmt)');
              },
              onVerticalDragEnd: (_) {
                final endNorm = (_dragNormalized ?? widget.normalizedValue)
                    .clamp(0.0, 1.0);
                setState(() {
                  _isDragging = false;
                  _dragNormalized = null;
                });
                widget.onChangeEnd?.call(endNorm);
              },
              onVerticalDragCancel: () {
                final endNorm = (_dragNormalized ?? widget.normalizedValue)
                    .clamp(0.0, 1.0);
                setState(() {
                  _isDragging = false;
                  _dragNormalized = null;
                });
                widget.onChangeEnd?.call(endNorm);
              },
              child: Tooltip(
                message: '${widget.label}: $effectiveFormatted',
                waitDuration: const Duration(milliseconds: 350),
                child: Container(
                  padding:
                      widget.horizontalCompact
                          ? const EdgeInsets.symmetric(
                            horizontal: 2.0,
                            vertical: 1.0,
                          )
                          : const EdgeInsets.symmetric(
                            horizontal: 3.0,
                            vertical: 2.0,
                          ),
                  decoration:
                      isTarget
                          ? BoxDecoration(
                            color: targetAmber.withValues(alpha: 0.18),
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(color: targetAmber, width: 0.8),
                          )
                          : null,
                  child:
                      widget.horizontalCompact
                          ? Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              dialStack,
                              const SizedBox(width: 4.0),
                              Column(
                                mainAxisSize: MainAxisSize.min,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Container(
                                    key: Key(
                                      'rotary_knob_label_badge_${widget.paramId ?? widget.label.toLowerCase()}',
                                    ),
                                    height: 13.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 3.5,
                                    ),
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        widget.label,
                                        maxLines: 1,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w700,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: theme.secondaryText,
                                        ),
                                      ),
                                    ),
                                  ),
                                  if (widget.showValueText)
                                    Container(
                                      key: Key(
                                        'rotary_knob_value_badge_${widget.paramId ?? widget.label.toLowerCase()}',
                                      ),
                                      height:
                                          widget.horizontalCompact
                                              ? 14.0
                                              : 16.0,
                                      padding: EdgeInsets.symmetric(
                                        horizontal:
                                            widget.horizontalCompact
                                                ? 4.0
                                                : 5.0,
                                      ),
                                      decoration: BoxDecoration(
                                        color: Colors.transparent,
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                        border: Border.all(
                                          color: Colors.transparent,
                                          width: 0.8,
                                        ),
                                      ),
                                      child: Center(
                                        widthFactor: 1.0,
                                        child: Text(
                                          effectiveFormatted,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            fontFamily:
                                                AppConstants.monoFontFamily,
                                            fontSize: 10.0,
                                            height: 1.0,
                                            fontWeight: FontWeight.w700,
                                            fontFeatures: const <FontFeature>[
                                              FontFeature.tabularFigures(),
                                            ],
                                            color: effectiveAccent,
                                          ),
                                        ),
                                      ),
                                    ),
                                ],
                              ),
                            ],
                          )
                          : Column(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              dialStack,
                              const SizedBox(height: 1.0),
                              Container(
                                key: Key(
                                  'rotary_knob_label_badge_${widget.paramId ?? widget.label.toLowerCase()}',
                                ),
                                height: 14.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 4.0,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: Colors.transparent,
                                    width: 0.8,
                                  ),
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    widget.label,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: theme.secondaryText,
                                    ),
                                  ),
                                ),
                              ),
                              if (widget.showValueText)
                                Container(
                                  key: Key(
                                    'rotary_knob_value_badge_${widget.paramId ?? widget.label.toLowerCase()}',
                                  ),
                                  height:
                                      widget.horizontalCompact ? 14.0 : 15.0,
                                  padding: EdgeInsets.symmetric(
                                    horizontal:
                                        widget.horizontalCompact ? 4.0 : 5.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color: Colors.transparent,
                                    borderRadius: BorderRadius.circular(5.0),
                                    border: Border.all(
                                      color: Colors.transparent,
                                      width: 0.8,
                                    ),
                                  ),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      effectiveFormatted,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w700,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: effectiveAccent,
                                      ),
                                    ),
                                  ),
                                ),
                            ],
                          ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class TonaRotaryKnobPainter extends CustomPainter {
  const TonaRotaryKnobPainter({
    required this.normalizedValue,
    required this.accentColor,
    this.knobBodyColor = const Color(0xFF151922),
    this.trackColor = const Color(0xFF202632),
    this.borderColor = const Color(0xFF2E384D),
    this.isBipolar = false,
    this.isLightMode = false,
    this.peerGhostValue,
    this.peerGhostColor,
  });

  final double normalizedValue;
  final Color accentColor;
  final Color knobBodyColor;
  final Color trackColor;
  final Color borderColor;
  final bool isBipolar;
  final bool isLightMode;
  final double? peerGhostValue;
  final Color? peerGhostColor;

  Color get effectiveAccentColor =>
      ((isLightMode || trackColor.computeLuminance() > 0.45) &&
              accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color? get effectivePeerGhostColor =>
      peerGhostColor == null
          ? null
          : (((isLightMode || trackColor.computeLuminance() > 0.45) &&
                  peerGhostColor!.computeLuminance() > 0.35)
              ? Color.lerp(peerGhostColor!, const Color(0xFF0F172A), 0.38)!
              : peerGhostColor);

  Color get effectiveTrackColor =>
      (isLightMode && trackColor.computeLuminance() < 0.25)
          ? const Color(0xFFE2E8F0)
          : trackColor;

  Color get effectiveKnobBodyColor =>
      (isLightMode && knobBodyColor.computeLuminance() < 0.25)
          ? Colors.white
          : knobBodyColor;

  Color get effectiveBorderColor =>
      (isLightMode && borderColor.computeLuminance() < 0.30)
          ? const Color(0xFFCBD5E1)
          : borderColor;

  @override
  void paint(Canvas canvas, Size size) {
    final resolvedAccent = effectiveAccentColor;
    final resolvedGhost = effectivePeerGhostColor;
    final center = Offset(size.width * 0.5, size.height * 0.5);
    final radius = (math.min(size.width, size.height) * 0.5) - 3.0;
    const startAngle = math.pi * 0.75;
    const totalSweep = math.pi * 1.5;

    final trackPaint =
        Paint()
          ..color = effectiveTrackColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.0
          ..strokeCap = StrokeCap.round;
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      startAngle,
      totalSweep,
      false,
      trackPaint,
    );

    if (peerGhostValue != null && resolvedGhost != null) {
      final ghostPaint =
          Paint()
            ..color = resolvedGhost.withValues(alpha: 0.45)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 4.5
            ..strokeCap = StrokeCap.round;
      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius + 1.5),
        startAngle,
        totalSweep * peerGhostValue!.clamp(0.0, 1.0),
        false,
        ghostPaint,
      );
    }

    final valPaint =
        Paint()
          ..color = resolvedAccent
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.0
          ..strokeCap = StrokeCap.round;

    if (isBipolar) {
      const centerAngle = startAngle + (totalSweep * 0.5);
      final deltaSweep = (normalizedValue - 0.5) * totalSweep;
      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius),
        centerAngle,
        deltaSweep,
        false,
        valPaint,
      );
    } else {
      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius),
        startAngle,
        totalSweep * normalizedValue,
        false,
        valPaint,
      );
    }

    // Tactile rotary encoder cap
    final capRadius = radius - 3.6;
    canvas.drawCircle(
      center,
      capRadius,
      Paint()..color = effectiveKnobBodyColor,
    );
    canvas.drawCircle(
      center,
      capRadius,
      Paint()
        ..color = resolvedAccent.withValues(alpha: 0.35)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.1,
    );

    // Pointer notch
    final angle = startAngle + (totalSweep * normalizedValue);
    final innerPt = Offset(
      center.dx + math.cos(angle) * (capRadius * 0.28),
      center.dy + math.sin(angle) * (capRadius * 0.28),
    );
    final outerPt = Offset(
      center.dx + math.cos(angle) * (capRadius * 0.86),
      center.dy + math.sin(angle) * (capRadius * 0.86),
    );
    canvas.drawLine(
      innerPt,
      outerPt,
      Paint()
        ..color = resolvedAccent
        ..strokeWidth = 2.0
        ..strokeCap = StrokeCap.round,
    );
  }

  @override
  bool shouldRepaint(covariant TonaRotaryKnobPainter oldDelegate) {
    return oldDelegate.normalizedValue != normalizedValue ||
        oldDelegate.accentColor != accentColor ||
        oldDelegate.knobBodyColor != knobBodyColor ||
        oldDelegate.trackColor != trackColor ||
        oldDelegate.borderColor != borderColor ||
        oldDelegate.isBipolar != isBipolar ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.peerGhostValue != peerGhostValue ||
        oldDelegate.peerGhostColor != peerGhostColor;
  }
}

typedef _TonaRotaryKnobPainter = TonaRotaryKnobPainter;

/// Shared, theme-aware horizontal touch ribbon slider used across In-Code Scrubbers,
/// Inspector Parameters, Punch-In Intensity, and AI Style Mutation sliders.
class TonaParamSlider extends StatefulWidget {
  const TonaParamSlider({
    super.key,
    required this.label,
    required this.normalizedValue,
    required this.formattedValue,
    required this.accentColor,
    required this.onChanged,
    this.onChangeEnd,
    this.formatDragValue,
    this.onResetToDefault,
    this.height = 24.0,
  });

  final String label;
  final double normalizedValue;
  final String formattedValue;
  final Color accentColor;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;
  final String Function(double normalized)? formatDragValue;
  final VoidCallback? onResetToDefault;
  final double height;

  @override
  State<TonaParamSlider> createState() => _TonaParamSliderState();
}

class _TonaParamSliderState extends State<TonaParamSlider> {
  double? _dragNormalized;
  bool _isDragging = false;

  @override
  void didUpdateWidget(covariant TonaParamSlider oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.normalizedValue != widget.normalizedValue && !_isDragging) {
      _dragNormalized = null;
    }
  }

  double _normFromDx(double dx, double width) {
    if (width <= 0.0) return widget.normalizedValue.clamp(0.0, 1.0);
    return (dx / width).clamp(0.0, 1.0);
  }

  @override
  Widget build(BuildContext context) {
    final themeListener =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: themeListener,
      builder: (BuildContext context, _) {
        final theme = _resolveControlStudioTheme(context);
        final isLightMode =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final effectiveAccent =
            (isLightMode && widget.accentColor.computeLuminance() > 0.20)
                ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.65)!
                : widget.accentColor;
        final clamped = (_dragNormalized ?? widget.normalizedValue).clamp(
          0.0,
          1.0,
        );
        final effectiveFormatted =
            (_dragNormalized != null && widget.formatDragValue != null)
                ? widget.formatDragValue!(clamped)
                : widget.formattedValue;

        return RepaintBoundary(
          child: LayoutBuilder(
            builder: (context, constraints) {
              final maxW =
                  constraints.maxWidth.isFinite ? constraints.maxWidth : 140.0;
              return MouseRegion(
                cursor: SystemMouseCursors.resizeLeftRight,
                child: TonaZeroLatencyTap(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    setState(() {
                      _isDragging = false;
                      _dragNormalized = null;
                    });
                    widget.onResetToDefault?.call();
                  },
                  onTapDown: (d) {
                    final nextNorm = _normFromDx(d.localPosition.dx, maxW);
                    setState(() => _dragNormalized = nextNorm);
                    widget.onChanged(nextNorm);
                  },
                  onTapUp: (d) {
                    final endNorm = (_dragNormalized ??
                            _normFromDx(d.localPosition.dx, maxW))
                        .clamp(0.0, 1.0);
                    setState(() {
                      _isDragging = false;
                      _dragNormalized = null;
                    });
                    widget.onChangeEnd?.call(endNorm);
                  },
                  onTapCancel: () {
                    setState(() {
                      _isDragging = false;
                      _dragNormalized = null;
                    });
                  },
                  onHorizontalDragStart: (d) {
                    final nextNorm = _normFromDx(d.localPosition.dx, maxW);
                    setState(() {
                      _isDragging = true;
                      _dragNormalized = nextNorm;
                    });
                    widget.onChanged(nextNorm);
                  },
                  onHorizontalDragUpdate: (d) {
                    final nextNorm = _normFromDx(d.localPosition.dx, maxW);
                    setState(() => _dragNormalized = nextNorm);
                    widget.onChanged(nextNorm);
                  },
                  onHorizontalDragEnd: (_) {
                    final endNorm = (_dragNormalized ?? widget.normalizedValue)
                        .clamp(0.0, 1.0);
                    setState(() {
                      _isDragging = false;
                      _dragNormalized = null;
                    });
                    widget.onChangeEnd?.call(endNorm);
                  },
                  onHorizontalDragCancel: () {
                    final endNorm = (_dragNormalized ?? widget.normalizedValue)
                        .clamp(0.0, 1.0);
                    setState(() {
                      _isDragging = false;
                      _dragNormalized = null;
                    });
                    widget.onChangeEnd?.call(endNorm);
                  },
                  child: Container(
                    height: widget.height,
                    decoration: BoxDecoration(
                      color:
                          isLightMode &&
                                  theme.faderTrack.computeLuminance() <= 0.45
                              ? theme.interactiveSurface
                              : theme.faderTrack,
                      borderRadius: BorderRadius.circular(5.0),
                      border:
                          _isDragging
                              ? Border.all(
                                color: effectiveAccent.withValues(alpha: 0.65),
                                width: 0.8,
                              )
                              : null,
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: Stack(
                      alignment: Alignment.centerLeft,
                      children: <Widget>[
                        FractionallySizedBox(
                          widthFactor: clamped,
                          heightFactor: 1.0,
                          child: Container(
                            decoration: BoxDecoration(
                              gradient: LinearGradient(
                                colors: <Color>[
                                  effectiveAccent.withValues(
                                    alpha: isLightMode ? 0.24 : 0.38,
                                  ),
                                  effectiveAccent.withValues(
                                    alpha: isLightMode ? 0.12 : 0.18,
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 5.0),
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: <Widget>[
                              Flexible(
                                child: Container(
                                  key: Key(
                                    'param_slider_label_badge_${widget.label.toLowerCase()}',
                                  ),
                                  height: 16.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 4.5,
                                  ),
                                  decoration: BoxDecoration(
                                    color: Colors.transparent,
                                    borderRadius: BorderRadius.circular(5.0),
                                    border: Border.all(
                                      color: Colors.transparent,
                                      width: 0.8,
                                    ),
                                  ),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      widget.label,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w700,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: theme.primaryText,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(width: 4.0),
                              Container(
                                key: Key(
                                  'param_slider_value_badge_${widget.label.toLowerCase()}',
                                ),
                                height: 16.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 4.5,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: Colors.transparent,
                                    width: 0.8,
                                  ),
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    effectiveFormatted,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w800,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: effectiveAccent,
                                    ),
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              );
            },
          ),
        );
      },
    );
  }
}

/// Shared, tactile SVG icon button with optional compact badge or semantic label.
/// Replaces verbose text buttons across toolbars and headers.
class TonaIconButton extends StatelessWidget {
  const TonaIconButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.onTap,
    this.onDoubleTap,
    this.isActive = false,
    this.accentColor,
    this.badgeText,
    this.size = 28.0,
    this.iconSize = 14.0,
  });

  final TonaIcon icon;
  final String tooltip;
  final VoidCallback onTap;
  final VoidCallback? onDoubleTap;
  final bool isActive;
  final Color? accentColor;
  final String? badgeText;
  final double size;
  final double iconSize;

  @override
  Widget build(BuildContext context) {
    final themeListener =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: themeListener,
      builder: (BuildContext context, _) {
        final theme = _resolveControlStudioTheme(context);
        final isLightMode =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final rawCol = accentColor ?? theme.accentCyan;
        final activeCol =
            (isLightMode && rawCol.computeLuminance() > 0.22)
                ? Color.lerp(rawCol, const Color(0xFF0F172A), 0.58)!
                : rawCol;
        final fg = isActive ? activeCol : theme.secondaryText;

        return Tooltip(
          message: tooltip,
          waitDuration: const Duration(milliseconds: 300),
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: TonaZeroLatencyTap(
              behavior: HitTestBehavior.opaque,
              onTap: onTap,
              onDoubleTap: onDoubleTap,
              child: Container(
                key: Key('tona_icon_btn_box_$tooltip'),
                height: size,
                constraints: BoxConstraints(minWidth: size),
                padding: EdgeInsets.symmetric(
                  horizontal: badgeText != null ? 7.0 : 5.0,
                ),
                decoration: BoxDecoration(
                  color:
                      isActive
                          ? activeCol.withValues(alpha: 0.20)
                          : theme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      isActive
                          ? Border.all(
                            color: activeCol.withValues(alpha: 0.85),
                            width: 0.8,
                          )
                          : null,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      TonaSvgIcon(icon, size: iconSize, color: fg),
                      if (badgeText != null &&
                          badgeText!.isNotEmpty) ...<Widget>[
                        const SizedBox(width: 4.0),
                        Text(
                          badgeText!,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: isActive ? theme.primaryText : fg,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
