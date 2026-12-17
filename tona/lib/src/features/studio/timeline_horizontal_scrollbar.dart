import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';

import '../../core/widgets/tona_scroll_behavior.dart';
import '../preferences/theme_manager.dart';

const double _kScrollbarHitHeightPx = 12.0;
const double _kMinThumbWidthPx = 28.0;
const double _kScrollableBeatsEpsilon = 0.5;
const double _kWheelPixelStepScale = 1.0;
const double _kCompactMobileViewportWidthPx = 600.0;

/// Borderless, hover-reactive horizontal scrollbar aligned with the
/// [CenterArrangementTimeline] clip lane viewport.
///
/// Renders only when [totalBeats] exceeds [visibleBeats], matching Tondaw's
/// subtle [buildTonaScrollbarTheme] tokens with zero extraneous borders.
class TimelineHorizontalScrollbar extends StatefulWidget {
  const TimelineHorizontalScrollbar({
    required this.scrollStartBeat,
    required this.visibleBeats,
    required this.totalBeats,
    required this.pxPerBeat,
    required this.leftInset,
    required this.studioTheme,
    required this.onScrollBeatChanged,
    super.key,
  });

  final double scrollStartBeat;
  final double visibleBeats;
  final double totalBeats;
  final double pxPerBeat;
  final double leftInset;
  final StudioThemeData studioTheme;
  final ValueChanged<double> onScrollBeatChanged;

  @override
  State<TimelineHorizontalScrollbar> createState() =>
      _TimelineHorizontalScrollbarState();
}

final class _ScrollbarThumbMetrics {
  const _ScrollbarThumbMetrics({
    required this.thumbLeft,
    required this.thumbWidth,
    required this.travelPx,
  });

  final double thumbLeft;
  final double thumbWidth;
  final double travelPx;
}

class _TimelineHorizontalScrollbarState
    extends State<TimelineHorizontalScrollbar> {
  bool _isHovered = false;
  bool _isDragging = false;
  double _dragGrabOffsetInThumbPx = 0.0;

  double get _maxScrollBeat =>
      math.max(0.0, widget.totalBeats - math.max(1.0, widget.visibleBeats));

  _ScrollbarThumbMetrics _computeThumbMetrics(double trackWidth) {
    final safeTotal = math.max(1.0, widget.totalBeats);
    final safeVisible = widget.visibleBeats.clamp(1.0, safeTotal).toDouble();
    final thumbWidth =
        ((safeVisible / safeTotal) * trackWidth)
            .clamp(math.min(_kMinThumbWidthPx, trackWidth), trackWidth)
            .toDouble();
    final travelPx = math.max(0.0, trackWidth - thumbWidth);
    final maxBeat = _maxScrollBeat;
    final fraction =
        maxBeat > 1e-6
            ? (widget.scrollStartBeat / maxBeat).clamp(0.0, 1.0).toDouble()
            : 0.0;
    return _ScrollbarThumbMetrics(
      thumbLeft: fraction * travelPx,
      thumbWidth: thumbWidth,
      travelPx: travelPx,
    );
  }

  void _jumpOrBeginDrag(double localDx, double trackWidth) {
    final m = _computeThumbMetrics(trackWidth);
    if (localDx >= m.thumbLeft && localDx <= m.thumbLeft + m.thumbWidth) {
      _dragGrabOffsetInThumbPx = localDx - m.thumbLeft;
    } else {
      _dragGrabOffsetInThumbPx = m.thumbWidth * 0.5;
      _applyThumbLeft(localDx - _dragGrabOffsetInThumbPx, m.travelPx);
    }
  }

  void _applyThumbLeft(double desiredThumbLeft, double travelPx) {
    if (travelPx <= 1e-6) {
      widget.onScrollBeatChanged(0.0);
      return;
    }
    final fraction = (desiredThumbLeft / travelPx).clamp(0.0, 1.0);
    widget.onScrollBeatChanged(fraction * _maxScrollBeat);
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent) return;
    final rawDeltaPx =
        event.scrollDelta.dx.abs() >= event.scrollDelta.dy.abs() &&
                event.scrollDelta.dx != 0.0
            ? event.scrollDelta.dx
            : event.scrollDelta.dy;
    if (rawDeltaPx == 0.0) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (
      PointerEvent resolved,
    ) {
      final safePpb = math.max(1.0, widget.pxPerBeat);
      final deltaBeats = (rawDeltaPx * _kWheelPixelStepScale) / safePpb;
      final next = (widget.scrollStartBeat + deltaBeats).clamp(
        0.0,
        _maxScrollBeat,
      );
      widget.onScrollBeatChanged(next);
      if (resolved is PointerScrollEvent) {
        resolved.respond(allowPlatformDefault: false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    if (MediaQuery.sizeOf(context).width < _kCompactMobileViewportWidthPx ||
        widget.totalBeats <= widget.visibleBeats + _kScrollableBeatsEpsilon) {
      return const SizedBox.shrink();
    }
    final active = _isHovered || _isDragging;
    final barThickness =
        active ? kTonaScrollbarActiveThickness : kTonaScrollbarIdleThickness;
    final alpha =
        _isDragging
            ? kTonaScrollbarDraggedAlpha
            : (_isHovered
                ? kTonaScrollbarHoveredAlpha
                : kTonaScrollbarIdleAlpha);
    final thumbColor = widget.studioTheme.primaryText.withValues(alpha: alpha);

    return Container(
      height: _kScrollbarHitHeightPx,
      color: widget.studioTheme.background,
      padding: EdgeInsets.only(left: widget.leftInset, right: 8.0),
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints box) {
          final trackWidth = math.max(0.0, box.maxWidth);
          if (trackWidth <= _kMinThumbWidthPx) {
            return const SizedBox.shrink();
          }
          final m = _computeThumbMetrics(trackWidth);
          return Listener(
            behavior: HitTestBehavior.opaque,
            onPointerSignal: _handlePointerSignal,
            child: MouseRegion(
              cursor: SystemMouseCursors.click,
              onEnter: (_) => setState(() => _isHovered = true),
              onExit: (_) => setState(() => _isHovered = false),
              child: GestureDetector(
                key: const Key('timeline_horizontal_scrollbar'),
                behavior: HitTestBehavior.opaque,
                dragStartBehavior: DragStartBehavior.down,
                onHorizontalDragDown: (DragDownDetails d) {
                  _jumpOrBeginDrag(d.localPosition.dx, trackWidth);
                },
                onHorizontalDragStart: (_) {
                  setState(() => _isDragging = true);
                },
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  final cur = _computeThumbMetrics(trackWidth);
                  _applyThumbLeft(
                    d.localPosition.dx - _dragGrabOffsetInThumbPx,
                    cur.travelPx,
                  );
                },
                onHorizontalDragEnd: (_) => setState(() => _isDragging = false),
                onHorizontalDragCancel:
                    () => setState(() => _isDragging = false),
                child: Stack(
                  alignment: Alignment.centerLeft,
                  children: <Widget>[
                    Positioned(
                      left: m.thumbLeft,
                      width: m.thumbWidth,
                      height: barThickness,
                      child: DecoratedBox(
                        key: const Key('timeline_horizontal_scrollbar_thumb'),
                        decoration: BoxDecoration(
                          color: thumbColor,
                          borderRadius: BorderRadius.circular(
                            kTonaScrollbarRadius,
                          ),
                        ),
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
  }
}
