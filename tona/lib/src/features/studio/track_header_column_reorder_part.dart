part of 'track_header_column.dart';

/// Wraps a track header with drag-to-reorder handle + drop target and a bottom
/// per-track height resize splitter (`44..240 px`, `M39.6`).
class _TrackHeaderErgonomicsShell extends StatefulWidget {
  const _TrackHeaderErgonomicsShell({
    required this.trackId,
    required this.trackIndex,
    required this.trackName,
    required this.rowHeight,
    required this.studioTheme,
    required this.child,
    this.controller,
    this.onDispatchIntent,
  });

  final String trackId;
  final int trackIndex;
  final String trackName;
  final double rowHeight;
  final StudioThemeData studioTheme;
  final Widget child;
  final TonaStudioController? controller;
  final ValueChanged<StudioIntent>? onDispatchIntent;

  @override
  State<_TrackHeaderErgonomicsShell> createState() =>
      _TrackHeaderErgonomicsShellState();
}

class _TrackHeaderErgonomicsShellState
    extends State<_TrackHeaderErgonomicsShell> {
  bool _isDropHovered = false;
  double? _dragStartHeight;
  double _dragAccumDy = 0.0;

  void _handleTrackReorderDrop(String draggedTrackId) {
    setState(() => _isDropHovered = false);
    if (draggedTrackId == widget.trackId) return;
    final c = widget.controller;
    if (c != null) {
      c.reorderTrackToIndex(draggedTrackId, widget.trackIndex);
    } else if (widget.onDispatchIntent != null) {
      final tid = TrackId(int.tryParse(draggedTrackId) ?? 1);
      widget.onDispatchIntent!(
        StudioIntentReorderTrack(trackId: tid, newIndex: widget.trackIndex),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final st = widget.studioTheme;
    final accent =
        _isLightTrackTheme(st)
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;
    final c = widget.controller;
    return DragTarget<String>(
      key: Key('track_reorder_drop_target_${widget.trackId}'),
      onWillAcceptWithDetails: (DragTargetDetails<String> d) {
        final accept = d.data != widget.trackId;
        if (accept && !_isDropHovered) {
          setState(() => _isDropHovered = true);
        }
        return accept;
      },
      onLeave: (_) {
        if (_isDropHovered) setState(() => _isDropHovered = false);
      },
      onAcceptWithDetails:
          (DragTargetDetails<String> d) => _handleTrackReorderDrop(d.data),
      builder:
          (
            BuildContext context,
            List<String?> candidates,
            List<Object?> rejected,
          ) => Stack(
            children: <Widget>[
              Positioned.fill(child: widget.child),
              if (_isDropHovered)
                Positioned(
                  left: 0.0,
                  right: 0.0,
                  top: 0.0,
                  height: 2.0,
                  child: IgnorePointer(child: ColoredBox(color: accent)),
                ),
              Positioned(
                left: 0.0,
                top: 2.0,
                bottom: 6.0,
                width: 10.0,
                child: MouseRegion(
                  cursor: SystemMouseCursors.grab,
                  child: Draggable<String>(
                    key: Key('track_reorder_handle_${widget.trackId}'),
                    data: widget.trackId,
                    axis: Axis.vertical,
                    feedback: Material(
                      color: Colors.transparent,
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8.0,
                          vertical: 4.0,
                        ),
                        decoration: BoxDecoration(
                          color: st.surface.withValues(alpha: 0.94),
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(color: accent, width: 0.8),
                        ),
                        child: Text(
                          widget.trackName,
                          style: _mono(10.5, st.primaryText, FontWeight.w700),
                        ),
                      ),
                    ),
                    childWhenDragging: ColoredBox(
                      color: accent.withValues(alpha: 0.35),
                    ),
                    child: const ColoredBox(
                      color: Colors.transparent,
                      child: SizedBox.expand(),
                    ),
                  ),
                ),
              ),
              if (c != null)
                Positioned(
                  left: 0.0,
                  right: 0.0,
                  bottom: 0.0,
                  height: 5.0,
                  child: MouseRegion(
                    cursor: SystemMouseCursors.resizeRow,
                    child: GestureDetector(
                      key: Key('track_height_splitter_${widget.trackId}'),
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: () {
                        if (HardwareKeyboard.instance.isAltPressed) {
                          c.resetAllCustomTrackHeights();
                        } else {
                          c.resetCustomTrackHeight(widget.trackId);
                        }
                      },
                      onVerticalDragStart: (_) {
                        _dragStartHeight =
                            c.customTrackHeightFor(widget.trackId) ??
                            widget.rowHeight;
                        _dragAccumDy = 0.0;
                      },
                      onVerticalDragUpdate: (DragUpdateDetails d) {
                        _dragAccumDy += d.delta.dy;
                        final base = _dragStartHeight ?? widget.rowHeight;
                        if (HardwareKeyboard.instance.isAltPressed) {
                          c.setAllCustomTrackHeights(
                            c.visibleOrderedTrackStrips().map((s) => s.trackId),
                            base + _dragAccumDy,
                          );
                        } else {
                          c.setCustomTrackHeight(
                            widget.trackId,
                            base + _dragAccumDy,
                          );
                        }
                      },
                      onVerticalDragEnd: (_) {
                        _dragStartHeight = null;
                        _dragAccumDy = 0.0;
                      },
                      child: const SizedBox.expand(),
                    ),
                  ),
                ),
            ],
          ),
    );
  }
}

/// Resolves the synced vertical lane height for [strip] across both
/// [TrackHeaderColumn] and [CenterArrangementTimeline] (`M39.6`).
double resolveSyncedTrackRowHeight({
  required TonaStudioController? controller,
  required String trackId,
  required double adaptiveBaseH,
  required double vZoom,
  required bool isExpanded,
}) {
  final custom = controller?.customTrackHeightFor(trackId);
  final base =
      custom != null
          ? custom.clamp(
            TonaStudioControllerTrackErgonomicsExt.minTrackRowHeightPx,
            TonaStudioControllerTrackErgonomicsExt.maxTrackRowHeightPx,
          )
          : (adaptiveBaseH * vZoom).clamp(
            TonaStudioControllerTrackErgonomicsExt.minTrackRowHeightPx,
            TonaStudioControllerTrackErgonomicsExt.maxTrackRowHeightPx,
          );
  return base + (isExpanded ? 16.0 : 0.0);
}

/// Computes the extra drawer height rendered beneath a track row when inline
/// automation (`+44px`) and/or take-comping lanes are expanded (`M40.8f`).
double computeExpandedTrackExtraDrawerHeight(
  TonaStudioController? controller,
  String trackId,
) {
  if (controller == null) return 0.0;
  var extra = 0.0;
  if (controller.isTrackAutomationSubLaneExpanded(trackId)) {
    extra += 44.0;
  }
  if (controller.isTrackTakeLanesExpanded(trackId)) {
    final takes = controller.takeLanesForTrack(trackId);
    extra += 24.0 + (takes.isEmpty ? 28.0 : takes.length * 32.0);
  }
  return extra;
}
