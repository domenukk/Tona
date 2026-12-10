import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

/// Wraps a horizontal scrollable child with a right-edge fade mask only while
/// additional content remains beyond the trailing viewport edge.
///
/// Updates automatically on both scroll offset changes and viewport/content
/// resizes via [ScrollNotification] and [ScrollMetricsNotification].
class HorizontalEdgeFadeMask extends StatefulWidget {
  const HorizontalEdgeFadeMask({
    required this.child,
    this.fadeStartStop = 0.90,
    super.key,
  });

  final Widget child;
  final double fadeStartStop;

  @override
  State<HorizontalEdgeFadeMask> createState() => _HorizontalEdgeFadeMaskState();
}

class _HorizontalEdgeFadeMaskState extends State<HorizontalEdgeFadeMask> {
  static const double _kMinOverflowPx = 0.5;
  static const double _kMinTrailingExtentPx = 1.0;

  final GlobalKey _childKey = GlobalKey();
  bool _hasTrailingOverflow = false;
  bool _pendingRebuild = false;

  void _updateFromMetrics(ScrollMetrics metrics) {
    if (metrics.axis != Axis.horizontal || !metrics.hasContentDimensions) {
      return;
    }
    final next =
        metrics.maxScrollExtent > _kMinOverflowPx &&
        metrics.extentAfter > _kMinTrailingExtentPx;
    if (next == _hasTrailingOverflow || !mounted) {
      return;
    }
    final phase = SchedulerBinding.instance.schedulerPhase;
    if (phase == SchedulerPhase.persistentCallbacks ||
        phase == SchedulerPhase.midFrameMicrotasks) {
      _hasTrailingOverflow = next;
      if (!_pendingRebuild) {
        _pendingRebuild = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          _pendingRebuild = false;
          if (mounted) {
            setState(() {});
          }
        });
      }
      return;
    }
    setState(() => _hasTrailingOverflow = next);
  }

  @override
  Widget build(BuildContext context) {
    final Widget preservedChild = KeyedSubtree(
      key: _childKey,
      child: widget.child,
    );
    final Widget masked =
        _hasTrailingOverflow
            ? ShaderMask(
              shaderCallback:
                  (Rect bounds) => LinearGradient(
                    begin: Alignment.centerLeft,
                    end: Alignment.centerRight,
                    colors: const <Color>[
                      Color(0xFFFFFFFF),
                      Color(0xFFFFFFFF),
                      Color(0x00FFFFFF),
                    ],
                    stops: <double>[
                      0.0,
                      widget.fadeStartStop.clamp(0.5, 0.99),
                      1.0,
                    ],
                  ).createShader(bounds),
              blendMode: BlendMode.dstIn,
              child: preservedChild,
            )
            : preservedChild;

    return NotificationListener<ScrollMetricsNotification>(
      onNotification: (ScrollMetricsNotification notification) {
        _updateFromMetrics(notification.metrics);
        return false;
      },
      child: NotificationListener<ScrollNotification>(
        onNotification: (ScrollNotification notification) {
          _updateFromMetrics(notification.metrics);
          return false;
        },
        child: masked,
      ),
    );
  }
}
