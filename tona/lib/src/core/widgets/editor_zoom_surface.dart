import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

/// Shared multiplier per standard `100 px` mouse-wheel notch for horizontal zoom.
const double kEditorWheelZoomBase = 1.25;

/// Shared multiplier per standard `100 px` mouse-wheel notch for vertical zoom.
const double kEditorWheelVerticalZoomBase = 1.15;

/// Reference vertical scroll delta in logical pixels for one discrete wheel step.
const double kEditorWheelStepDeltaPx = 100.0;

/// Minimum single-event scale multiplier applied from one wheel signal.
const double kEditorWheelMinScaleFactor = 0.65;

/// Maximum single-event scale multiplier applied from one wheel signal.
const double kEditorWheelMaxScaleFactor = 1.55;

/// Exponent matching Flutter Web's `PointerScaleEvent(scale: exp(-deltaY / 200))`
/// to [kEditorWheelZoomBase] per `100 px` notch (`ln(1.25) / 0.5`).
const double kEditorPointerScaleZoomExponent = 0.44628710262841953;

/// Exponential zoom rate per vertical drag pixel when scrubbing a timeline/editor ruler.
const double kEditorRulerDragZoomSensitivity = 0.008;

const double _kScaleRatioEpsilon = 0.001;
const double _kExtentEpsilon = 1e-6;
const double _kScrollJumpEpsilon = 0.5;

/// Converts a vertical [PointerScrollEvent] delta (`dy < 0` zooms in) into a smooth
/// exponential scale multiplier.
///
/// A standard `-100 px` notch yields exactly [base] (and `+100 px` yields `1 / base`),
/// while fine trackpad pinch deltas (`ctrl+wheel` in Chromium) scale proportionally.
double computeWheelZoomScaleFactor(
  double scrollDeltaDy, {
  double base = kEditorWheelZoomBase,
}) {
  if (!scrollDeltaDy.isFinite || scrollDeltaDy == 0.0) return 1.0;
  final raw =
      math.pow(base, -scrollDeltaDy / kEditorWheelStepDeltaPx).toDouble();
  if (!raw.isFinite || raw <= 0.0) return 1.0;
  return raw.clamp(kEditorWheelMinScaleFactor, kEditorWheelMaxScaleFactor);
}

/// Dampens Flutter Web's [PointerScaleEvent.scale] so a discrete `-100 px` `Ctrl+wheel`
/// notch (`exp(0.5) ≈ 1.65`) yields [kEditorWheelZoomBase] (`1.25×`) while preserving
/// smooth, monotonic fine trackpad pinch gestures.
double computePointerScaleZoomFactor(
  double rawScale, {
  double exponent = kEditorPointerScaleZoomExponent,
}) {
  if (!rawScale.isFinite || rawScale <= 0.0 || rawScale == 1.0) return 1.0;
  final shaped = math.pow(rawScale, exponent).toDouble();
  if (!shaped.isFinite || shaped <= 0.0) return 1.0;
  return shaped.clamp(kEditorWheelMinScaleFactor, kEditorWheelMaxScaleFactor);
}

/// Converts a vertical ruler drag delta (`dy > 0` drags downward to zoom in) into a
/// smooth exponential scale multiplier.
double computeRulerDragZoomScaleFactor(double deltaY) {
  if (!deltaY.isFinite || deltaY == 0.0) return 1.0;
  final raw = math.exp(deltaY * kEditorRulerDragZoomSensitivity);
  if (!raw.isFinite || raw <= 0.0) return 1.0;
  return raw.clamp(kEditorWheelMinScaleFactor, kEditorWheelMaxScaleFactor);
}

/// Computes the next scroll offset that keeps the content coordinate under
/// [cursorPixel] stationary when scaling from [oldZoom] to [newZoom].
double computeAnchoredScrollOffset({
  required double currentOffset,
  required double cursorPixel,
  required double oldZoom,
  required double newZoom,
  required double viewportExtent,
  double? oldContentExtent,
  double? newContentExtent,
}) {
  if (viewportExtent <= _kExtentEpsilon) return 0.0;
  final oldSpan = oldContentExtent ?? (viewportExtent * oldZoom);
  final newSpan = newContentExtent ?? (viewportExtent * newZoom);
  if (oldSpan <= _kExtentEpsilon || newSpan <= _kExtentEpsilon) return 0.0;
  final maxScroll = math.max(0.0, newSpan - viewportExtent);
  if (maxScroll <= _kExtentEpsilon) return 0.0;
  final anchorFraction = ((math.max(0.0, currentOffset) +
              cursorPixel.clamp(0.0, viewportExtent)) /
          oldSpan)
      .clamp(0.0, 1.0);
  return (anchorFraction * newSpan - cursorPixel.clamp(0.0, viewportExtent))
      .clamp(0.0, maxScroll);
}

/// Jumps [controller] to [targetOffset] on the next frame once zoomed layout settles.
void jumpScrollAfterLayout(
  ScrollController controller,
  double targetOffset, {
  bool Function()? isMounted,
}) {
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (isMounted != null && !isMounted()) return;
    if (!controller.hasClients || !controller.position.hasContentDimensions) {
      return;
    }
    final clamped = targetOffset.clamp(
      0.0,
      controller.position.maxScrollExtent,
    );
    if ((controller.offset - clamped).abs() > _kScrollJumpEpsilon) {
      controller.jumpTo(clamped);
    }
  });
}

/// Shifts [controller] by [deltaPixels] (positive moves content right / decreases offset).
void panScrollControllerBy(ScrollController controller, double deltaPixels) {
  if (!controller.hasClients ||
      !controller.position.hasContentDimensions ||
      !deltaPixels.isFinite ||
      deltaPixels == 0.0) {
    return;
  }
  final maxScroll = controller.position.maxScrollExtent;
  if (maxScroll <= _kExtentEpsilon) return;
  final next = (controller.offset - deltaPixels).clamp(0.0, maxScroll);
  if ((controller.offset - next).abs() > _kScrollJumpEpsilon) {
    controller.jumpTo(next);
  }
}

/// Shared callback signature for cursor-anchored zoom operations.
typedef CursorZoomCallback =
    void Function(double cursorPixel, double scaleFactor);

/// Per-surface synchronous tracker capturing [PointerScrollEvent.scrollDelta]
/// before descendant [Scrollable] widgets register with [PointerSignalResolver].
final class _ActivePointerScrollTracker {
  Offset? activeScrollDelta;
  Axis? firstAcceptedAxis;

  void clear() {
    activeScrollDelta = null;
    firstAcceptedAxis = null;
  }
}

final class _PreCaptureHitTestTarget implements HitTestTarget {
  _PreCaptureHitTestTarget(this.tracker);

  _ActivePointerScrollTracker tracker;

  @override
  void handleEvent(PointerEvent event, HitTestEntry<HitTestTarget> entry) {
    if (event is PointerScrollEvent) {
      tracker.activeScrollDelta = event.scrollDelta;
      tracker.firstAcceptedAxis = null;
    }
  }
}

final class _PointerScrollPreCapture extends SingleChildRenderObjectWidget {
  const _PointerScrollPreCapture({required this.tracker, required super.child});

  final _ActivePointerScrollTracker tracker;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderPointerScrollPreCapture(tracker);

  @override
  void updateRenderObject(
    BuildContext context,
    covariant _RenderPointerScrollPreCapture renderObject,
  ) {
    renderObject.tracker = tracker;
  }
}

final class _RenderPointerScrollPreCapture extends RenderProxyBox {
  _RenderPointerScrollPreCapture(_ActivePointerScrollTracker tracker)
    : _preCaptureTarget = _PreCaptureHitTestTarget(tracker);

  final _PreCaptureHitTestTarget _preCaptureTarget;

  set tracker(_ActivePointerScrollTracker value) {
    _preCaptureTarget.tracker = value;
  }

  @override
  bool hitTest(BoxHitTestResult result, {required Offset position}) {
    if (!size.contains(position)) return false;
    // Register pre-capture target BEFORE children so it runs first in dispatchEvent.
    result.add(HitTestEntry<HitTestTarget>(_preCaptureTarget));
    final hit =
        hitTestChildren(result, position: position) || hitTestSelf(position);
    if (hit) {
      result.add(BoxHitTestEntry(this, position));
    }
    return hit;
  }
}

final class _ZoomModifierBlockingScrollPhysics extends ScrollPhysics {
  const _ZoomModifierBlockingScrollPhysics({
    required this.blockCtrlMeta,
    required this.blockAlt,
    required this.blockShiftVertical,
    required this.blockHorizontalFromVertical,
    required this.tracker,
    super.parent,
  });

  final bool blockCtrlMeta;
  final bool blockAlt;
  final bool blockShiftVertical;
  final bool blockHorizontalFromVertical;
  final _ActivePointerScrollTracker tracker;

  @override
  _ZoomModifierBlockingScrollPhysics applyTo(ScrollPhysics? ancestor) =>
      _ZoomModifierBlockingScrollPhysics(
        blockCtrlMeta: blockCtrlMeta,
        blockAlt: blockAlt,
        blockShiftVertical: blockShiftVertical,
        blockHorizontalFromVertical: blockHorizontalFromVertical,
        tracker: tracker,
        parent: buildParent(ancestor),
      );

  @override
  bool shouldAcceptUserOffset(ScrollMetrics position) {
    final hw = HardwareKeyboard.instance;
    if (blockCtrlMeta && (hw.isControlPressed || hw.isMetaPressed)) {
      return false;
    }
    if (blockAlt && hw.isAltPressed) {
      return false;
    }
    if (blockShiftVertical &&
        hw.isShiftPressed &&
        position.axis == Axis.vertical) {
      return false;
    }
    final delta = tracker.activeScrollDelta;
    if (delta != null) {
      // Real trackpad horizontal swipes always carry a small non-zero dy.
      // Block vertical scrollables whenever dx dominates so they neither steal
      // the PointerSignalResolver slot nor wobble rows vertically.
      if (blockHorizontalFromVertical &&
          position.axis == Axis.vertical &&
          delta.dx != 0.0 &&
          delta.dx.abs() >= delta.dy.abs()) {
        return false;
      }
    }
    final accepted = super.shouldAcceptUserOffset(position);
    if (accepted && delta != null && position.hasContentDimensions) {
      final double axisDelta =
          position.axis == Axis.horizontal
              ? (delta.dx != 0.0
                  ? delta.dx
                  : (hw.isShiftPressed ? delta.dy : 0.0))
              : delta.dy;
      final bool canScrollInDirection =
          (axisDelta > 0.0 &&
              position.pixels < position.maxScrollExtent - _kExtentEpsilon) ||
          (axisDelta < 0.0 &&
              position.pixels > position.minScrollExtent + _kExtentEpsilon);
      if (canScrollInDirection) {
        tracker.firstAcceptedAxis ??= position.axis;
      }
    }
    return accepted;
  }
}

/// Reusable non-arena pointer zoom & pan surface for DAW detail editors.
///
/// Standardizes:
/// - `Ctrl`/`Cmd + wheel` → cursor-anchored horizontal zoom (suppresses browser zoom).
/// - `Alt + wheel` → cursor-anchored vertical zoom (or horizontal zoom when
///   [onVerticalZoom] is null and [altWheelZoomsHorizontalWhenNoVertical] is true).
/// - Trackpad pinch (`PointerScaleEvent` and `onPointerPanZoomUpdate`) → cursor-anchored zoom.
/// - `Shift + wheel`, horizontal wheel/trackpad (`dx`), diagonal 2D pan, and middle-mouse drag → pan.
class EditorZoomSurface extends StatefulWidget {
  const EditorZoomSurface({
    required this.child,
    this.onHorizontalZoom,
    this.onVerticalZoom,
    this.onHorizontalPan,
    this.onVerticalPan,
    this.leftGutterWidth = 0.0,
    this.altWheelZoomsHorizontalWhenNoVertical = true,
    this.enableMiddleMousePan = true,
    this.enableTrackpadPan = true,
    super.key,
  });

  final Widget child;
  final CursorZoomCallback? onHorizontalZoom;
  final CursorZoomCallback? onVerticalZoom;
  final ValueChanged<double>? onHorizontalPan;
  final ValueChanged<double>? onVerticalPan;
  final double leftGutterWidth;
  final bool altWheelZoomsHorizontalWhenNoVertical;
  final bool enableMiddleMousePan;
  final bool enableTrackpadPan;

  @override
  State<EditorZoomSurface> createState() => _EditorZoomSurfaceState();
}

class _EditorZoomSurfaceState extends State<EditorZoomSurface> {
  final _ActivePointerScrollTracker _scrollTracker =
      _ActivePointerScrollTracker();
  double _lastTrackpadScale = 1.0;
  bool _isMiddleMousePanning = false;
  Offset _lastPanPos = Offset.zero;

  double _relativeX(double localDx) =>
      math.max(0.0, localDx - widget.leftGutterWidth);

  void _registerScroll(PointerScrollEvent event, VoidCallback action) {
    GestureBinding.instance.pointerSignalResolver.register(event, (
      PointerEvent resolved,
    ) {
      action();
      if (resolved is PointerScrollEvent) {
        resolved.respond(allowPlatformDefault: false);
      }
    });
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    final firstAcceptedAxis = _scrollTracker.firstAcceptedAxis;
    _scrollTracker.clear();

    if (event is PointerScrollEvent) {
      final hw = HardwareKeyboard.instance;
      final isCtrlOrCmd = hw.isControlPressed || hw.isMetaPressed;
      final isAlt = hw.isAltPressed;
      final isShift = hw.isShiftPressed;
      final dy = event.scrollDelta.dy;
      final dx = event.scrollDelta.dx;

      if (isCtrlOrCmd && widget.onHorizontalZoom != null && dy != 0.0) {
        final factor = computeWheelZoomScaleFactor(dy);
        final relX = _relativeX(event.localPosition.dx);
        _registerScroll(
          event,
          () => widget.onHorizontalZoom?.call(relX, factor),
        );
        return;
      }
      if (isAlt && dy != 0.0) {
        if (widget.onVerticalZoom != null) {
          final factor = computeWheelZoomScaleFactor(
            dy,
            base: kEditorWheelVerticalZoomBase,
          );
          final localY = math.max(0.0, event.localPosition.dy);
          _registerScroll(
            event,
            () => widget.onVerticalZoom?.call(localY, factor),
          );
          return;
        }
        if (widget.altWheelZoomsHorizontalWhenNoVertical &&
            widget.onHorizontalZoom != null) {
          final factor = computeWheelZoomScaleFactor(dy);
          final relX = _relativeX(event.localPosition.dx);
          _registerScroll(
            event,
            () => widget.onHorizontalZoom?.call(relX, factor),
          );
          return;
        }
      }
      if (isShift && widget.onHorizontalPan != null && dy != 0.0) {
        if (firstAcceptedAxis != Axis.horizontal) {
          _registerScroll(event, () => widget.onHorizontalPan?.call(-dy));
        }
        return;
      }
      if (!isCtrlOrCmd &&
          !isAlt &&
          dx != 0.0 &&
          widget.onHorizontalPan != null) {
        if (firstAcceptedAxis == Axis.horizontal) {
          // Inner horizontal Scrollable already claimed PointerSignalResolver for dx.
          if (dy != 0.0 &&
              dy.abs() > dx.abs() &&
              widget.onVerticalPan != null) {
            widget.onVerticalPan?.call(-dy);
          }
        } else if (firstAcceptedAxis == Axis.vertical) {
          // Diagonal 2D trackpad pan: vertical child handles dy via resolver; apply dx simultaneously.
          widget.onHorizontalPan?.call(-dx);
        } else {
          _registerScroll(event, () => widget.onHorizontalPan?.call(-dx));
        }
      }
    } else if (event is PointerScaleEvent && widget.onHorizontalZoom != null) {
      final factor = computePointerScaleZoomFactor(event.scale);
      if ((factor - 1.0).abs() > _kScaleRatioEpsilon) {
        final relX = _relativeX(event.localPosition.dx);
        GestureBinding.instance.pointerSignalResolver.register(event, (_) {
          widget.onHorizontalZoom?.call(relX, factor);
        });
      }
    }
  }

  void _handlePanZoomStart(PointerPanZoomStartEvent event) {
    _lastTrackpadScale = 1.0;
  }

  void _handlePanZoomUpdate(PointerPanZoomUpdateEvent event) {
    final scale = event.scale;
    if (scale.isFinite && scale > 0.0 && _lastTrackpadScale > 0.0) {
      final ratio = scale / _lastTrackpadScale;
      if ((ratio - 1.0).abs() > _kScaleRatioEpsilon &&
          widget.onHorizontalZoom != null) {
        _lastTrackpadScale = scale;
        widget.onHorizontalZoom?.call(
          _relativeX(event.localPosition.dx),
          ratio,
        );
        return;
      }
    }
    if (widget.enableTrackpadPan &&
        (scale - 1.0).abs() <= _kScaleRatioEpsilon) {
      final delta = event.localPanDelta;
      if (delta.dx != 0.0) widget.onHorizontalPan?.call(delta.dx);
      if (delta.dy != 0.0) widget.onVerticalPan?.call(delta.dy);
    }
  }

  void _handlePanZoomEnd(PointerPanZoomEndEvent event) {
    _lastTrackpadScale = 1.0;
  }

  void _handlePointerDown(PointerDownEvent event) {
    if (widget.enableMiddleMousePan &&
        (event.buttons & kMiddleMouseButton) != 0) {
      _isMiddleMousePanning = true;
      _lastPanPos = event.localPosition;
    }
  }

  void _handlePointerMove(PointerMoveEvent event) {
    if (!_isMiddleMousePanning) return;
    final delta = event.localPosition - _lastPanPos;
    _lastPanPos = event.localPosition;
    if (delta.dx != 0.0) widget.onHorizontalPan?.call(delta.dx);
    if (delta.dy != 0.0) widget.onVerticalPan?.call(delta.dy);
  }

  void _stopMiddleMousePan(PointerEvent _) {
    _isMiddleMousePanning = false;
  }

  @override
  Widget build(BuildContext context) {
    final inherited = ScrollConfiguration.of(context);
    final blockCtrlMeta = widget.onHorizontalZoom != null;
    final blockAlt =
        widget.onVerticalZoom != null ||
        (widget.altWheelZoomsHorizontalWhenNoVertical &&
            widget.onHorizontalZoom != null);
    final blockShiftVertical = widget.onHorizontalPan != null;
    final blockHorizontalFromVertical = widget.onHorizontalPan != null;
    final configuredChild =
        (blockCtrlMeta ||
                blockAlt ||
                blockShiftVertical ||
                blockHorizontalFromVertical)
            ? ScrollConfiguration(
              behavior: inherited.copyWith(
                physics: _ZoomModifierBlockingScrollPhysics(
                  blockCtrlMeta: blockCtrlMeta,
                  blockAlt: blockAlt,
                  blockShiftVertical: blockShiftVertical,
                  blockHorizontalFromVertical: blockHorizontalFromVertical,
                  tracker: _scrollTracker,
                  parent: inherited.getScrollPhysics(context),
                ),
              ),
              child: widget.child,
            )
            : widget.child;

    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerSignal: _handlePointerSignal,
      onPointerPanZoomStart: _handlePanZoomStart,
      onPointerPanZoomUpdate: _handlePanZoomUpdate,
      onPointerPanZoomEnd: _handlePanZoomEnd,
      onPointerDown: _handlePointerDown,
      onPointerMove: _handlePointerMove,
      onPointerUp: _stopMiddleMousePan,
      onPointerCancel: _stopMiddleMousePan,
      child: _PointerScrollPreCapture(
        tracker: _scrollTracker,
        child: configuredChild,
      ),
    );
  }
}
