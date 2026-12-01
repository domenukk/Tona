import 'dart:math' as math;

import 'package:flutter/foundation.dart' show setEquals;
import 'package:flutter/gestures.dart' show DragStartBehavior;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

import '../../core/bridge/tona_studio_controller.dart'
    show StudioAutomationRecordMode;
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../midi/midi.dart';
import '../preferences/theme_manager.dart';
import 'automation_lanes_spec_helpers.dart';

export '../../core/bridge/tona_studio_controller.dart'
    show StudioAutomationRecordMode;
export 'automation_lanes_spec_helpers.dart';
export 'automation_lanes_tray_widgets.dart';

part 'automation_lanes_gestures_part.dart';
part 'automation_lanes_handles_part.dart';
part 'automation_lanes_painter_part.dart';

void _sendLaneMidiCc(AutomationLaneData lane, double rawVal) {
  final span = (lane.maxValue - lane.minValue).abs();
  final norm =
      span > 1e-6 ? ((rawVal - lane.minValue) / span).clamp(0.0, 1.0) : 0.5;
  MidiLearnManager.instance.sendFeedbackForTarget(lane.parameterPath, norm);
}

/// Per-parameter automation lanes view with collapsible parameter strips,
/// double-click to add points, magnetic beat-grid snap (`Shift` free micro-timing),
/// empty-space marquee + `Shift+Click` multi-selection, local `Delete`/`Cmd+A` focus,
/// and `SPEC.md`-compliant curve editing (`#smooth`, `#lin`, `#exp`, `#step`).
class AutomationLanesView extends StatefulWidget {
  const AutomationLanesView({
    super.key,
    required this.trackId,
    this.totalTimelineBeats = 32.0,
    this.beatsPerBar = 4.0,
    this.scrollStartBeat = 0.0,
    this.pxPerBeat,
    required this.lanes,
    this.onIntent,
    this.onReplaceLanePoints,
    this.onSelectedPointChanged,
    this.selectedPointIndex,
    this.selectedPointIndices,
    this.magneticSnapEnabled = true,
    this.snapGridBeats = 1.0,
    this.playheadRepaint,
    this.resolvePlayheadBeat,
    this.onLivePreview,
    this.recordMode = StudioAutomationRecordMode.read,
    this.onRecordModeChanged,
    this.laneHeight = 110.0,
    this.currentBeat,
    this.showHeader = true,
    this.showRuler,
    this.onSeekBeat,
    this.cardMargin,
  });

  static const double yAxisBadgeRightInset = 36.0;

  final TrackId trackId;
  final double totalTimelineBeats;
  final double beatsPerBar;
  final double scrollStartBeat;
  final double? pxPerBeat;
  final List<AutomationLaneData> lanes;
  final void Function(StudioIntent intent)? onIntent;
  final void Function(
    AutomationLaneData lane,
    List<AutomationPointData> points,
  )?
  onReplaceLanePoints;
  final void Function(int? primaryPointIndex, Set<int> selectedPointIndices)?
  onSelectedPointChanged;
  final int? selectedPointIndex;
  final Set<int>? selectedPointIndices;
  final bool magneticSnapEnabled;
  final double snapGridBeats;
  final Listenable? playheadRepaint;
  final double Function()? resolvePlayheadBeat;
  final void Function(AutomationLaneData lane, double domainValue)?
  onLivePreview;
  final StudioAutomationRecordMode recordMode;
  final ValueChanged<StudioAutomationRecordMode>? onRecordModeChanged;
  final double laneHeight;
  final double? currentBeat;
  final bool showHeader;
  final bool? showRuler;
  final ValueChanged<double>? onSeekBeat;
  final EdgeInsetsGeometry? cardMargin;

  @override
  State<AutomationLanesView> createState() => _AutomationLanesViewState();
}

typedef _DraggedPointSnapshot =
    ({int originalIndex, AutomationPointData point, double startY});

class _AutomationLanesViewState extends State<AutomationLanesView> {
  final FocusNode _automationFocusNode = FocusNode(
    debugLabel: 'automation_lanes_focus',
  );
  int? _selectedLaneId;
  int? _selectedPointIndex;
  final Set<int> _selectedPointIndices = <int>{};
  int? _marqueeLaneId;
  Offset? _marqueeOrigin;
  Offset? _marqueeCurrent;
  Set<int> _marqueeSeedSelection = <int>{};

  int? _draggingPointLaneId;
  int? _draggingPointIndex;
  int? _draggingOriginalPointIndex;
  double _dragStartBeat = 0.0;
  double _dragStartY = 0.0;
  double _dragRawDeltaX = 0.0;
  double _dragRawDeltaY = 0.0;
  List<_DraggedPointSnapshot> _dragGroupSnapshots = <_DraggedPointSnapshot>[];
  List<AutomationPointData> _dragUnselectedPoints = <AutomationPointData>[];

  int? _draggingMidpointLaneId;
  int? _draggingMidpointIndex;
  double? _draggingMidpointTension;

  @override
  void initState() {
    super.initState();
    _syncExternalSelectionIfProvided();
  }

  @override
  void didUpdateWidget(covariant AutomationLanesView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.selectedPointIndex != oldWidget.selectedPointIndex ||
        !setEquals(
          widget.selectedPointIndices,
          oldWidget.selectedPointIndices,
        )) {
      _syncExternalSelectionIfProvided();
    }
    _pruneOutOfBoundsSelection();
  }

  @override
  void dispose() {
    _automationFocusNode.dispose();
    super.dispose();
  }

  void _syncExternalSelectionIfProvided() {
    if (widget.selectedPointIndices != null) {
      _selectedPointIndices
        ..clear()
        ..addAll(widget.selectedPointIndices!);
      _selectedPointIndex =
          widget.selectedPointIndex ??
          (_selectedPointIndices.isEmpty ? null : _selectedPointIndices.last);
      if (_selectedPointIndices.isNotEmpty && widget.lanes.isNotEmpty) {
        _selectedLaneId ??= widget.lanes.first.laneId;
      }
    } else if (widget.selectedPointIndex != null) {
      _selectedPointIndex = widget.selectedPointIndex;
      _selectedPointIndices
        ..clear()
        ..add(widget.selectedPointIndex!);
      if (widget.lanes.isNotEmpty) {
        _selectedLaneId ??= widget.lanes.first.laneId;
      }
    }
  }

  void _pruneOutOfBoundsSelection() {
    final active = _resolveSelectedOrFirstLane();
    if (active == null) return;
    _selectedPointIndices.removeWhere(
      (int idx) => idx < 0 || idx >= active.points.length,
    );
    if (_selectedPointIndex != null &&
        (_selectedPointIndex! < 0 ||
            _selectedPointIndex! >= active.points.length)) {
      _selectedPointIndex =
          _selectedPointIndices.isEmpty ? null : _selectedPointIndices.last;
    }
  }

  void _requestAutomationFocus() {
    if (mounted && !_automationFocusNode.hasFocus) {
      _automationFocusNode.requestFocus();
    }
  }

  void _notifySelectionChanged() {
    widget.onSelectedPointChanged?.call(
      _selectedPointIndex,
      Set<int>.unmodifiable(_selectedPointIndices),
    );
  }

  AutomationLaneData? _resolveSelectedOrFirstLane() {
    if (widget.lanes.isEmpty) return null;
    if (_selectedLaneId != null) {
      for (final l in widget.lanes) {
        if (l.laneId == _selectedLaneId) return l;
      }
    }
    return widget.lanes.first;
  }

  void _dispatchIntent(StudioIntent intent) {
    widget.onIntent?.call(intent);
  }

  void _updateAutomationLaneState([VoidCallback? fn]) {
    if (mounted) {
      setState(fn ?? () {});
    }
  }

  void _sortLanePoints(AutomationLaneData lane) {
    lane.points.sort(
      (AutomationPointData a, AutomationPointData b) =>
          a.beat.compareTo(b.beat),
    );
  }

  double _maxTimelineBeat(double width) {
    final explicitPpb = widget.pxPerBeat;
    if (explicitPpb != null && explicitPpb > 0.0) {
      return math.max(
        widget.totalTimelineBeats,
        widget.scrollStartBeat + (math.max(0.0, width) / explicitPpb),
      );
    }
    return math.max(0.0, widget.totalTimelineBeats);
  }

  double _snapBeatIfEnabled(double rawBeat, double maxBeat) {
    final clamped = rawBeat.clamp(0.0, maxBeat);
    final bypassSnap = HardwareKeyboard.instance.isShiftPressed;
    if (bypassSnap ||
        !widget.magneticSnapEnabled ||
        widget.snapGridBeats <= 0.0) {
      return clamped;
    }
    final grid = widget.snapGridBeats;
    return ((clamped / grid).round() * grid).clamp(0.0, maxBeat);
  }

  double _beatToX(double beat, double width) {
    final explicitPpb = widget.pxPerBeat;
    if (explicitPpb != null && explicitPpb > 0.0) {
      return (beat - widget.scrollStartBeat) * explicitPpb;
    }
    if (widget.totalTimelineBeats <= 0) return 0.0;
    final margin = width > 40.0 ? 10.0 : 0.0;
    final usableW = math.max(1.0, width - margin * 2.0);
    return margin +
        (((beat - widget.scrollStartBeat) / widget.totalTimelineBeats) *
                usableW)
            .clamp(0.0, usableW);
  }

  double _xToBeat(double x, double width) {
    final explicitPpb = widget.pxPerBeat;
    if (explicitPpb != null && explicitPpb > 0.0) {
      return (widget.scrollStartBeat + (x / explicitPpb)).clamp(
        0.0,
        _maxTimelineBeat(width),
      );
    }
    if (width <= 0) return 0.0;
    final margin = width > 40.0 ? 10.0 : 0.0;
    final usableW = math.max(1.0, width - margin * 2.0);
    return (widget.scrollStartBeat +
            (((x - margin).clamp(0.0, usableW) / usableW) *
                widget.totalTimelineBeats))
        .clamp(0.0, widget.totalTimelineBeats);
  }

  double _valueToY(double val, double height, AutomationLaneData lane) {
    final usableH = math.max(height - 16.0, 1.0);
    double norm;
    if (lane.unit == AutomationUnit.hz &&
        lane.minValue > 0.0 &&
        lane.maxValue > 0.0) {
      final minLog = math.log(lane.minValue);
      final maxLog = math.log(lane.maxValue);
      final valClamped = val.clamp(lane.minValue, lane.maxValue);
      norm = (math.log(valClamped) - minLog) / (maxLog - minLog);
    } else {
      final range = lane.maxValue - lane.minValue;
      norm = range.abs() > 1e-6 ? (val - lane.minValue) / range : 0.5;
    }
    return (1.0 - norm.clamp(0.0, 1.0)) * usableH + 8.0;
  }

  double _yToValue(double y, double height, AutomationLaneData lane) {
    final usableH = math.max(height - 16.0, 1.0);
    final clampedY = (y - 8.0).clamp(0.0, usableH);
    final norm = (1.0 - (clampedY / usableH)).clamp(0.0, 1.0);
    if (lane.unit == AutomationUnit.hz &&
        lane.minValue > 0.0 &&
        lane.maxValue > 0.0) {
      final minLog = math.log(lane.minValue);
      final maxLog = math.log(lane.maxValue);
      return math.exp(minLog + norm * (maxLog - minLog));
    }
    return lane.minValue + norm * (lane.maxValue - lane.minValue);
  }

  bool _isLightTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return TapRegion(
      onTapOutside: (_) {
        if (_automationFocusNode.hasFocus) {
          _automationFocusNode.unfocus();
        }
      },
      child: Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown: (_) => _requestAutomationFocus(),
        child: Focus(
          key: const ValueKey<String>('automation_lanes_focus_scope'),
          focusNode: _automationFocusNode,
          onKeyEvent: _handleAutomationKeyEvent,
          child: ListenableBuilder(
            listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
            builder: (BuildContext context, _) {
              final scoped = StudioThemeScope.maybeOf(context)?.theme;
              final mgrTheme =
                  StudioThemeScope.maybeOf(context)?.themeManager?.theme;
              final studioTheme =
                  (mgrTheme != null &&
                          (_isLightTheme(mgrTheme) ||
                              (scoped == null || !_isLightTheme(scoped))))
                      ? mgrTheme
                      : ((scoped != null &&
                              (_isLightTheme(scoped) ||
                                  (mgrTheme != null &&
                                      scoped.mode != mgrTheme.mode)) &&
                              (mgrTheme == null || !_isLightTheme(mgrTheme)))
                          ? scoped
                          : (mgrTheme ??
                              scoped ??
                              StudioThemeData.nordicObsidian));
              return Container(
                color: studioTheme.background,
                child: ListView.separated(
                  shrinkWrap: true,
                  physics: const ClampingScrollPhysics(),
                  itemCount: widget.lanes.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 2.0),
                  itemBuilder:
                      (BuildContext ctx, int i) =>
                          _buildLaneCard(widget.lanes[i], studioTheme),
                ),
              );
            },
          ),
        ),
      ),
    );
  }

  Widget _buildLaneCard(AutomationLaneData lane, StudioThemeData studioTheme) {
    return Container(
      key: ValueKey<String>('automation_lane_card_${lane.laneId}'),
      margin:
          widget.cardMargin ??
          const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (widget.showHeader) _buildLaneHeader(lane, studioTheme),
          if (lane.isExpanded && (widget.showRuler ?? widget.showHeader))
            _buildSyncedRulerRow(lane, studioTheme),
          if (lane.isExpanded)
            SizedBox(
              height: widget.laneHeight,
              child: LayoutBuilder(
                builder:
                    (BuildContext ctx, BoxConstraints box) =>
                        _buildLaneCanvas(lane, box, studioTheme),
              ),
            ),
        ],
      ),
    );
  }
}
