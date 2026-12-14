import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../preferences/theme_manager.dart';

/// Assignable 2D XY Spring-to-Center Performance Morph Pad (`Track AK.2`).
///
/// Resting center is `(0.5, 0.5)`. Dragging modulates assigned X/Y parameters
/// (`Cutoff` / `Resonance` or `VideoOut` shader macros). Releasing the pointer
/// springs smoothly back to `(0.5, 0.5)` over `100 ms` and bakes held gestures
/// into `.tona` source when Record is armed.
class XySpringMorphPad extends StatefulWidget {
  const XySpringMorphPad({required this.controller, super.key});

  final TonaStudioController controller;

  /// Computes the cosine spring-to-center interpolation at `elapsedMs` over `100 ms`.
  static Offset computeSpringToCenterOffset({
    required Offset releasedFrom,
    required double elapsedMs,
    double springDurationMs = 100.0,
  }) {
    const center = Offset(0.5, 0.5);
    if (springDurationMs <= 0.0 || elapsedMs >= springDurationMs) {
      return center;
    }
    if (elapsedMs <= 0.0) {
      return releasedFrom;
    }
    final phase = (elapsedMs / springDurationMs).clamp(0.0, 1.0);
    final weight = 0.5 * (1.0 - math.cos(math.pi * phase));
    return Offset(
      releasedFrom.dx + (center.dx - releasedFrom.dx) * weight,
      releasedFrom.dy + (center.dy - releasedFrom.dy) * weight,
    );
  }

  @override
  State<XySpringMorphPad> createState() => _XySpringMorphPadState();
}

class _XySpringMorphPadState extends State<XySpringMorphPad>
    with SingleTickerProviderStateMixin {
  late final AnimationController _springAnimController;
  Offset _releaseOrigin = const Offset(0.5, 0.5);
  Timer? _recordArmDoubleTapTimer;

  @override
  void initState() {
    super.initState();
    _springAnimController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 100),
    )..addListener(() {
      final nextPos = XySpringMorphPad.computeSpringToCenterOffset(
        releasedFrom: _releaseOrigin,
        elapsedMs: _springAnimController.value * 100.0,
      );
      widget.controller.updateXyMorphPadPosition(nextPos, isHeld: false);
    });
  }

  @override
  void didUpdateWidget(covariant XySpringMorphPad oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _springAnimController.stop();
      _releaseOrigin = const Offset(0.5, 0.5);
    }
  }

  @override
  void dispose() {
    _recordArmDoubleTapTimer?.cancel();
    _springAnimController.dispose();
    super.dispose();
  }

  void _handleDoubleTapReset() {
    _springAnimController.stop();
    _releaseOrigin = const Offset(0.5, 0.5);
    widget.controller.updateXyMorphPadPosition(
      const Offset(0.5, 0.5),
      isHeld: false,
    );
  }

  void _updateFromLocalPosition(Offset localPos, Size size) {
    _springAnimController.stop();
    final normX = (localPos.dx / math.max(1.0, size.width)).clamp(0.0, 1.0);
    final normY = (1.0 - (localPos.dy / math.max(1.0, size.height))).clamp(
      0.0,
      1.0,
    );
    widget.controller.updateXyMorphPadPosition(
      Offset(normX, normY),
      isHeld: true,
    );
  }

  void _handlePointerRelease() {
    _releaseOrigin = widget.controller.xyMorphPadPosition;
    widget.controller.releaseXyMorphPad();
    _springAnimController.forward(from: 0.0);
  }

  StudioThemeData _resolveStudioTheme(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? scopeTheme = scope?.theme;
    final StudioThemeData mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scopeTheme != null &&
                scopeTheme.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scopeTheme != null &&
        (scopeTheme.mode == StudioThemeMode.abletonLight ||
            scopeTheme.background.computeLuminance() > 0.45 ||
            scopeTheme.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scopeTheme;
    }
    return mgrTheme;
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeManager? scopedThemeManager =
        StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        scopedThemeManager,
      ]),
      builder: (BuildContext context, Widget? _) {
        final pos = widget.controller.xyMorphPadPosition;
        final recordArmed = widget.controller.xyMorphRecordArmed;
        final StudioThemeData studioTheme = _resolveStudioTheme(context);
        final bool isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final Color activeRose =
            isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose;

        return StudioThemeScope(
          theme: studioTheme,
          themeManager:
              StudioThemeScope.maybeOf(context)?.themeManager ??
              widget.controller.themeManager,
          child: Container(
            key: const Key('xy_spring_morph_pad_card'),
            width: 112.0,
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: recordArmed ? activeRose : studioTheme.divider,
                width: 0.8,
              ),
            ),
            padding: const EdgeInsets.all(4.0),
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints constraints) {
                final padSize = Size(
                  constraints.maxWidth,
                  constraints.maxHeight,
                );
                return Stack(
                  children: <Widget>[
                    Positioned.fill(
                      child: GestureDetector(
                        key: const Key('xy_spring_morph_pad'),
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _handleDoubleTapReset,
                        onPanDown:
                            (DragDownDetails details) =>
                                _updateFromLocalPosition(
                                  details.localPosition,
                                  padSize,
                                ),
                        onPanUpdate:
                            (DragUpdateDetails details) =>
                                _updateFromLocalPosition(
                                  details.localPosition,
                                  padSize,
                                ),
                        onPanEnd: (_) => _handlePointerRelease(),
                        onPanCancel: _handlePointerRelease,
                        child: CustomPaint(
                          painter: _XyMorphPadCrosshairPainter(
                            position: pos,
                            isHeld: widget.controller.xyMorphPadHeld,
                            isRecordArmed: recordArmed,
                            isLightMode: isLightMode,
                            gridColor: studioTheme.divider,
                            puckBorderColor: studioTheme.background,
                          ),
                        ),
                      ),
                    ),
                    Positioned(
                      top: 2.0,
                      left: 3.0,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _handleDoubleTapReset,
                        child: Container(
                          key: const Key('xy_morph_pad_title_badge'),
                          height: 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 5.0),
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
                              'XY Morph',
                              key: const Key('xy_morph_pad_title_label'),
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    Positioned(
                      bottom: 2.0,
                      left: 3.0,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _handleDoubleTapReset,
                        child: KeyedSubtree(
                          key: const Key('xy_morph_pad_axis_badge'),
                          child: Container(
                            key: const Key('xy_morph_footer_badge'),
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
                                'X: Cut · Y: Res',
                                key: const Key('xy_morph_pad_axis_label'),
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: studioTheme.mutedText,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    Positioned(
                      top: 2.0,
                      right: 2.0,
                      child: Tooltip(
                        message:
                            recordArmed
                                ? '2D XY Morph Recording Armed'
                                : 'Arm 2D XY Morph Recording',
                        child: InkWell(
                          key: const Key('xy_morph_record_arm_toggle'),
                          onTap: () {
                            if (_recordArmDoubleTapTimer?.isActive ?? false) {
                              _recordArmDoubleTapTimer?.cancel();
                              _recordArmDoubleTapTimer = null;
                              widget.controller.setXyMorphRecordArmed(false);
                              _handleDoubleTapReset();
                              return;
                            }
                            _recordArmDoubleTapTimer = Timer(
                              const Duration(milliseconds: 85),
                              () {},
                            );
                            widget.controller.setXyMorphRecordArmed(
                              !widget.controller.xyMorphRecordArmed,
                            );
                          },
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 28.0,
                            height: 28.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color:
                                  recordArmed
                                      ? activeRose
                                      : studioTheme.interactiveSurface
                                          .withValues(alpha: 0.72),
                              borderRadius: BorderRadius.circular(5.0),
                              border:
                                  recordArmed
                                      ? Border.all(
                                        color: activeRose,
                                        width: 0.8,
                                      )
                                      : null,
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.recordDot,
                              size: 10.0,
                              color: recordArmed ? Colors.white : activeRose,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        );
      },
    );
  }
}

typedef _XyMorphPadCrosshairPainter = XyMorphPadCrosshairPainter;

class XyMorphPadCrosshairPainter extends CustomPainter {
  const XyMorphPadCrosshairPainter({
    required this.position,
    required this.isHeld,
    required this.isRecordArmed,
    this.isLightMode = false,
    this.gridColor = const Color(0xFF1E2330),
    this.puckBorderColor = Colors.black,
  });

  final Offset position;
  final bool isHeld;
  final bool isRecordArmed;
  final bool isLightMode;
  final Color gridColor;
  final Color puckBorderColor;

  Color get effectiveGridColor =>
      isLightMode && gridColor.computeLuminance() < 0.2
          ? const Color(0xFFCBD5E1)
          : gridColor;

  Color get effectivePuckBorderColor =>
      isLightMode && puckBorderColor == Colors.black
          ? Colors.white
          : puckBorderColor;

  Color get effectiveAccentColor =>
      isRecordArmed
          ? (isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose)
          : (isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan);

  @override
  void paint(Canvas canvas, Size size) {
    final gridPaint =
        Paint()
          ..color = effectiveGridColor
          ..strokeWidth = 0.8;

    final midX = size.width * 0.5;
    final midY = size.height * 0.5;
    canvas.drawLine(Offset(midX, 0), Offset(midX, size.height), gridPaint);
    canvas.drawLine(Offset(0, midY), Offset(size.width, midY), gridPaint);

    final puckX = (position.dx.clamp(0.0, 1.0) * size.width);
    final puckY = ((1.0 - position.dy.clamp(0.0, 1.0)) * size.height);
    final puckOffset = Offset(puckX, puckY);

    final accent = effectiveAccentColor;

    final springLinePaint =
        Paint()
          ..color = accent.withValues(alpha: 0.45)
          ..strokeWidth = 1.2;
    canvas.drawLine(Offset(midX, midY), puckOffset, springLinePaint);

    final crosshairPaint =
        Paint()
          ..color = accent.withValues(alpha: 0.30)
          ..strokeWidth = 0.8;
    canvas.drawLine(
      Offset(puckX, 0),
      Offset(puckX, size.height),
      crosshairPaint,
    );
    canvas.drawLine(
      Offset(0, puckY),
      Offset(size.width, puckY),
      crosshairPaint,
    );

    final haloPaint =
        Paint()
          ..color = accent.withValues(alpha: isHeld ? 0.32 : 0.16)
          ..style = PaintingStyle.fill;
    canvas.drawCircle(puckOffset, isHeld ? 10.0 : 7.0, haloPaint);

    final puckPaint =
        Paint()
          ..color = accent
          ..style = PaintingStyle.fill;
    canvas.drawCircle(puckOffset, 4.0, puckPaint);
    canvas.drawCircle(
      puckOffset,
      4.0,
      Paint()
        ..color = effectivePuckBorderColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.8,
    );
  }

  @override
  bool shouldRepaint(covariant XyMorphPadCrosshairPainter oldDelegate) {
    return oldDelegate.position != position ||
        oldDelegate.isHeld != isHeld ||
        oldDelegate.isRecordArmed != isRecordArmed ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.gridColor != gridColor ||
        oldDelegate.puckBorderColor != puckBorderColor;
  }
}
