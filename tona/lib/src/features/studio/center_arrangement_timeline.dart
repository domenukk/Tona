import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/input/keymap_controller.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart' show StudioIntent, TrackId;
import '../../core/view_models/arranger_view_model.dart'
    show ArrangerViewModel, ClipDragGestureKind;
import '../../core/widgets/editor_zoom_surface.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../arranger/sample_timeline_painters.dart'
    show ActiveCompSegment, CompTakeLane;
import '../browser/browser_models.dart';
import '../preferences/theme_manager.dart';
import 'arrangement_clip_painters.dart';
import 'arrangement_minimap.dart';
import 'automation_lanes_view.dart';
import 'instrument_library_picker_dialog.dart';
import 'timeline_comp_and_warp_extension.dart';
import 'timeline_ruler_and_markers.dart';
import 'window_stage_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'arrangement_minimap.dart' show ArrangementOverviewMinimap;

part 'center_arrangement_timeline_marquee_part.dart';
part 'center_arrangement_timeline_take_lanes_part.dart';
part 'center_arrangement_timeline_tracks_part.dart';
part 'center_arrangement_timeline_toolbar_part.dart';

/// Ableton Live 12 / Bitwig 5 Center-Stage Multi-Track Arrangement Timeline (`M3.6`).
///
/// Features cursor-anchored horizontal exponential zoom, horizontal & vertical scrolling,
/// Arrangement Overview Minimap (24 px high), adaptive ruler subdivisions (4 bars -> 1/16),
/// and auto-disengaging follow playhead.
class CenterArrangementTimeline extends StatefulWidget {
  const CenterArrangementTimeline({
    required this.controller,
    required this.studioTheme,
    this.scrollController,
    this.showIntegratedTrackHeaders = true,
    this.showInPlaceMixerColumn = false,
    this.useTrackHeaderColumn = false,
    this.inPlaceMixerWidth = 168.0,
    this.initialPxPerBeat = 28.0,
    this.initialScrollStartBeat = 0.0,
    this.followPlayheadInitial = true,
    this.enableStandaloneShortcuts = true,
    super.key,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final ScrollController? scrollController;
  final bool showIntegratedTrackHeaders;
  final bool showInPlaceMixerColumn;
  final bool useTrackHeaderColumn;
  final double inPlaceMixerWidth;
  final double initialPxPerBeat;
  final double initialScrollStartBeat;
  final bool followPlayheadInitial;
  final bool enableStandaloneShortcuts;

  static const double trackHeaderWidth = 168.0;

  double get effectiveLeftColumnWidth =>
      showInPlaceMixerColumn ? inPlaceMixerWidth : trackHeaderWidth;

  @override
  State<CenterArrangementTimeline> createState() =>
      CenterArrangementTimelineState();
}

class CenterArrangementTimelineState extends State<CenterArrangementTimeline> {
  double _lastViewportWidth = 800.0;
  double _lastLanesViewportHeight = 420.0;
  double? _rulerZoomAnchorBeat;
  double _lastObservedBeat = 0.0;
  String? _lastObservedActiveSection;
  bool? _showOverviewMinimapOverride;
  bool? _showMasterTempoLaneOverride;
  bool _didApplyCompactMobileZoom = false;

  double _lastEmptyLaneTapLocalDx = 0.0;
  final ScrollController _ownedLanesVerticalScroll = ScrollController();
  final ScrollController _headerVerticalScroll = ScrollController();
  bool _isSyncingVerticalScroll = false;

  ScrollController get _effectiveLanesScrollController =>
      widget.scrollController ?? _ownedLanesVerticalScroll;

  void _syncFromLanesScroll() {
    if (_isSyncingVerticalScroll) return;
    final lanes = _effectiveLanesScrollController;
    if (!lanes.hasClients || !_headerVerticalScroll.hasClients) return;
    final maxExt = _headerVerticalScroll.position.maxScrollExtent;
    final target = lanes.offset.clamp(0.0, maxExt);
    if ((_headerVerticalScroll.offset - target).abs() > 0.5) {
      _isSyncingVerticalScroll = true;
      try {
        _headerVerticalScroll.jumpTo(target);
      } finally {
        _isSyncingVerticalScroll = false;
      }
    }
  }

  void _syncFromHeaderScroll() {
    if (_isSyncingVerticalScroll) return;
    final lanes = _effectiveLanesScrollController;
    if (!lanes.hasClients || !_headerVerticalScroll.hasClients) return;
    final maxExt = lanes.position.maxScrollExtent;
    final target = _headerVerticalScroll.offset.clamp(0.0, maxExt);
    if ((lanes.offset - target).abs() > 0.5) {
      _isSyncingVerticalScroll = true;
      try {
        lanes.jumpTo(target);
      } finally {
        _isSyncingVerticalScroll = false;
      }
    }
  }

  final GlobalKey _trackLanesAreaKey = GlobalKey();
  OsFileDropSubscription? _osFileDropSub;
  bool _dropHoverActive = false;
  String? _dropHoverTrackId;
  double? _dropHoverBeat;
  bool _dropHoverIsEmptyLane = false;
  int _dropHoverFileCount = 0;

  double get _resolvedLeftColWidth =>
      MediaQuery.sizeOf(context).width < 480.0
          ? 116.0
          : widget.effectiveLeftColumnWidth;

  StudioThemeData get _effectiveTimelineTheme {
    final mgrTheme = widget.controller.themeManager.theme;
    final preferredExplicit =
        (mgrTheme.mode == StudioThemeMode.abletonLight ||
                    mgrTheme.background.computeLuminance() > 0.45) &&
                widget.studioTheme.background.computeLuminance() <= 0.45
            ? mgrTheme
            : widget.studioTheme;
    return StudioThemeScope.resolveEffective(
      context,
      fallbackPreset: widget.controller.preferences.theme.themePreset,
      explicit: preferredExplicit,
    );
  }

  double get pxPerBeat => widget.controller.arranger.pxPerBeat;
  double get scrollStartBeat => widget.controller.arranger.scrollStartBeat;
  bool get followPlayhead => widget.controller.arranger.followPlayhead;
  double get visibleBeats => _lastViewportWidth / pxPerBeat;
  TimelineSubdivision get finestSubdivision =>
      TimelineSubdivision.forPxPerBeat(pxPerBeat);
  double get _beatsPerBar => TimelineSubdivision.parseBeatsPerBar(
    widget.controller.transport.timeSignature,
  );

  double get _liveCurrentBeat {
    final teleBeat = widget.controller.telemetryNotifier.value.currentBeat;
    if (widget.controller.isPlaying && teleBeat >= 0.0) {
      return teleBeat > 0.0 ? teleBeat : widget.controller.currentBeat;
    }
    return widget.controller.currentBeat;
  }

  double get totalTimelineBeats {
    final bpb = _beatsPerBar;
    double maxClipEnd = 64.0 * bpb; // at least 64 bars in active time signature
    for (final strip in widget.controller.arrangementTrackStrips) {
      for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
        if (clip.startBeat + clip.lengthBeats > maxClipEnd) {
          maxClipEnd = clip.startBeat + clip.lengthBeats + 4.0 * bpb;
        }
      }
    }
    for (final sec in widget.controller.lens.sections) {
      if (sec.startBeat + sec.durationBeats > maxClipEnd) {
        maxClipEnd = sec.startBeat + sec.durationBeats + 4.0 * bpb;
      }
    }
    return maxClipEnd;
  }

  double get contentEndBeats {
    double end = 4.0 * _beatsPerBar;
    for (final strip in widget.controller.arrangementTrackStrips) {
      for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
        if (clip.startBeat + clip.lengthBeats > end) {
          end = clip.startBeat + clip.lengthBeats;
        }
      }
    }
    for (final sec in widget.controller.lens.sections) {
      if (sec.startBeat + sec.durationBeats > end) {
        end = sec.startBeat + sec.durationBeats;
      }
    }
    return end;
  }

  bool isBeatVisible(double beat) =>
      beat >= scrollStartBeat && beat <= scrollStartBeat + visibleBeats;

  @override
  void initState() {
    super.initState();
    _lastObservedBeat = _liveCurrentBeat;
    if (widget.initialPxPerBeat != 28.0) {
      widget.controller.arranger.setPxPerBeat(widget.initialPxPerBeat);
    }
    if (widget.initialScrollStartBeat != 0.0) {
      widget.controller.arranger.scrollToBeat(
        widget.initialScrollStartBeat,
        userInitiated: false,
      );
    }
    if (widget.followPlayheadInitial != true) {
      widget.controller.arranger.setFollowPlayhead(
        widget.followPlayheadInitial,
      );
    }

    _effectiveLanesScrollController.addListener(_syncFromLanesScroll);
    _headerVerticalScroll.addListener(_syncFromHeaderScroll);
    widget.controller.addListener(_onControllerChanged);
    widget.controller.arranger.addListener(_onArrangerChanged);
    widget.controller.arranger.viewportScrollNotifier.addListener(
      _onViewportScrollChanged,
    );
    widget.controller.telemetryNotifier.addListener(_onTelemetryChanged);
    HardwareKeyboard.instance.addHandler(_handleKeyEvent);
    _osFileDropSub = registerOsFileDropListeners(
      onDragOver: _handleOsFileDragOver,
      onDragLeave: _clearDropHover,
      onDrop: _handleOsFileDrop,
    );
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _applyInitialPhoneZoom(),
    );
  }

  @override
  void didUpdateWidget(covariant CenterArrangementTimeline oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.scrollController != oldWidget.scrollController) {
      (oldWidget.scrollController ?? _ownedLanesVerticalScroll).removeListener(
        _syncFromLanesScroll,
      );
      _effectiveLanesScrollController.addListener(_syncFromLanesScroll);
    }
    if (widget.controller != oldWidget.controller) {
      oldWidget.controller.removeListener(_onControllerChanged);
      oldWidget.controller.arranger.removeListener(_onArrangerChanged);
      oldWidget.controller.arranger.viewportScrollNotifier.removeListener(
        _onViewportScrollChanged,
      );
      oldWidget.controller.telemetryNotifier.removeListener(
        _onTelemetryChanged,
      );
      widget.controller.addListener(_onControllerChanged);
      widget.controller.arranger.addListener(_onArrangerChanged);
      widget.controller.arranger.viewportScrollNotifier.addListener(
        _onViewportScrollChanged,
      );
      widget.controller.telemetryNotifier.addListener(_onTelemetryChanged);
    }
  }

  @override
  void dispose() {
    _osFileDropSub?.cancel();
    _osFileDropSub = null;
    _effectiveLanesScrollController.removeListener(_syncFromLanesScroll);
    _headerVerticalScroll.removeListener(_syncFromHeaderScroll);
    _ownedLanesVerticalScroll.dispose();
    _headerVerticalScroll.dispose();
    HardwareKeyboard.instance.removeHandler(_handleKeyEvent);
    widget.controller.removeListener(_onControllerChanged);
    widget.controller.arranger.removeListener(_onArrangerChanged);
    widget.controller.arranger.viewportScrollNotifier.removeListener(
      _onViewportScrollChanged,
    );
    widget.controller.telemetryNotifier.removeListener(_onTelemetryChanged);
    super.dispose();
  }

  void _onControllerChanged() {
    if (mounted) {
      final beat = _liveCurrentBeat;
      if (beat != _lastObservedBeat) {
        _lastObservedBeat = beat;
        if (followPlayhead) {
          widget.controller.arranger.updatePlayhead(
            beat,
            viewportBeats: math.max(visibleBeats, 32.0),
          );
        }
      }
      setState(() {});
    }
  }

  void _requestTimelineRebuild() {
    if (mounted) setState(() {});
  }

  void _onArrangerChanged() {
    _syncMultiClipDragFromArranger();
    if (mounted) {
      setState(() {});
    }
  }

  void _onViewportScrollChanged() {
    if (mounted) setState(() {});
  }

  void _onTelemetryChanged() {
    if (!mounted) return;
    final beat = _liveCurrentBeat;
    bool shouldRebuild = false;
    if (beat != _lastObservedBeat) {
      _lastObservedBeat = beat;
      if (followPlayhead) {
        final prevScroll = scrollStartBeat;
        widget.controller.arranger.updatePlayhead(
          beat,
          viewportBeats: math.max(visibleBeats, 32.0),
        );
        if ((scrollStartBeat - prevScroll).abs() > 1e-6) {
          shouldRebuild = true;
        }
      }
    }
    final activeSec = widget.controller.telemetryNotifier.value.activeSection;
    if (activeSec != _lastObservedActiveSection) {
      _lastObservedActiveSection = activeSec;
      shouldRebuild = true;
    }
    if (shouldRebuild) {
      setState(() {});
    }
  }

  /// Anchored exponential horizontal zoom keeping the beat under [cursorPixelX] stationary.
  void zoomAtCursor({
    required double cursorPixelX,
    required double scaleFactor,
  }) {
    final anchorBeat = scrollStartBeat + (cursorPixelX / pxPerBeat);
    widget.controller.arranger.zoomAtBeat(anchorBeat, scaleFactor);
  }

  /// Pans horizontal view by [deltaPx] pixels. Manual pan auto-disengages follow playhead.
  void panByPixels(double deltaPx) {
    final deltaBeats = -deltaPx / pxPerBeat;
    widget.controller.arranger.scrollByBeats(deltaBeats, userInitiated: true);
  }

  /// Sets horizontal scroll start to [beat].
  void scrollToBeat(double beat) {
    widget.controller.arranger.scrollToBeat(beat, userInitiated: true);
  }

  /// Toggles follow playhead mode.
  void toggleFollowPlayhead() {
    final next = !followPlayhead;
    widget.controller.arranger.toggleFollowPlayhead(next);
    widget.controller.dispatchStudioEvent(<String, Object?>{
      'event_kind': 'toggle_follow_playhead',
      'enabled': next,
    });
    if (next) {
      widget.controller.arranger.updatePlayhead(
        _liveCurrentBeat,
        viewportBeats: visibleBeats,
      );
    }
  }

  void _onMinimapScroll(double newScroll) {
    widget.controller.arranger.scrollToBeat(newScroll, userInitiated: true);
  }

  bool _handleKeyEvent(KeyEvent event) {
    if (!widget.enableStandaloneShortcuts) return false;
    if (_handleStandaloneMultiClipShortcut(event)) return true;
    if (event is KeyDownEvent) {
      if (TextFocusPolicy.isTextInputFocused()) return false;
      final hw = HardwareKeyboard.instance;
      final isCtrlOrMeta = hw.isControlPressed || hw.isMetaPressed;
      final isAlt = hw.isAltPressed;
      final isShift = hw.isShiftPressed;
      if (!isCtrlOrMeta && !isAlt && !isShift) {
        if (event.logicalKey == LogicalKeyboardKey.keyF) {
          toggleFollowPlayhead();
          return true;
        }
        if (event.logicalKey == LogicalKeyboardKey.keyH) {
          toggleOptimizeTrackHeights();
          return true;
        }
      } else if (!isCtrlOrMeta && isAlt && !isShift) {
        if (event.logicalKey == LogicalKeyboardKey.keyU) {
          toggleFoldAllTracks();
          return true;
        }
        if (event.logicalKey == LogicalKeyboardKey.equal) {
          zoomTrackHeightsVertically(1.2);
          return true;
        }
        if (event.logicalKey == LogicalKeyboardKey.minus) {
          zoomTrackHeightsVertically(1.0 / 1.2);
          return true;
        }
      }
    }
    return false;
  }

  /// Scales all arrangement track heights smoothly (including any per-track overrides).
  void zoomTrackHeightsVertically(double factor) {
    widget.controller.arranger.scaleTrackVerticalZoom(factor);
    widget.controller.scaleCustomTrackHeights(factor);
  }

  /// Toggles track heights between crisp default (`56 px`) and fit-to-viewport (`H`).
  void toggleOptimizeTrackHeights() {
    final screenH = MediaQuery.sizeOf(context).height;
    final baseH =
        screenH < 820.0 ? 48.0 : AppConstants.arrangementTrackRowHeight;
    widget.controller.toggleOptimizeTrackHeights(
      viewportHeightPx: _lastLanesViewportHeight,
      baseRowHeightPx: baseH,
    );
  }

  /// Toggles all tracks between folded compact (`44 px`) and default height (`Alt+U`).
  void toggleFoldAllTracks() {
    final screenH = MediaQuery.sizeOf(context).height;
    final baseH =
        screenH < 820.0 ? 48.0 : AppConstants.arrangementTrackRowHeight;
    widget.controller.toggleFoldAllTracks(baseRowHeightPx: baseH);
  }

  @override
  Widget build(BuildContext context) {
    final strips = _visibleOrderedStrips;
    final sections = widget.controller.lens.sections;
    final currentBeat = _liveCurrentBeat;

    final activePin =
        widget.controller.activeOpenCommentPinId == null
            ? null
            : widget.controller.timelineCommentPins
                .where(
                  (TimelineCommentPinData p) =>
                      !p.isResolved &&
                      p.pinId == widget.controller.activeOpenCommentPinId,
                )
                .firstOrNull;

    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.themeManager,
        outerThemeManager,
      ]),
      builder: (BuildContext context, _) {
        final timelineTheme = _effectiveTimelineTheme;
        final effectiveThemeManager =
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager;
        return StudioThemeScope(
          theme: timelineTheme,
          themeManager: effectiveThemeManager,
          child: EditorZoomSurface(
            leftGutterWidth: _resolvedLeftColWidth,
            enableTrackpadPan: true,
            onHorizontalZoom:
                (double cursorPixelX, double scaleFactor) => zoomAtCursor(
                  cursorPixelX: cursorPixelX,
                  scaleFactor: scaleFactor,
                ),
            onVerticalZoom:
                (double _, double vFactor) =>
                    zoomTrackHeightsVertically(vFactor),
            onHorizontalPan: panByPixels,
            child: Container(
              key: const Key('center_stage_multitrack_timeline'),
              color: timelineTheme.background,
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints timelineBox) {
                  final compactVerticalTimeline =
                      timelineBox.maxHeight.isFinite &&
                      timelineBox.maxHeight < 250.0;
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildTopToolbarRow(currentBeat),
                      if (_effectiveShowOverviewMinimap &&
                          !compactVerticalTimeline)
                        RepaintBoundary(
                          child: ListenableBuilder(
                            listenable:
                                widget
                                    .controller
                                    .transport
                                    .playheadBeatNotifier,
                            builder:
                                (BuildContext context, _) =>
                                    ArrangementMinimapRow(
                                      effectiveLeftColumnWidth:
                                          _resolvedLeftColWidth,
                                      scrollStartBeat: scrollStartBeat,
                                      pxPerBeat: pxPerBeat,
                                      totalTimelineBeats: totalTimelineBeats,
                                      strips: strips,
                                      clipsForTrack:
                                          widget.controller.clipsForTrack,
                                      onScrollBeatChanged: _onMinimapScroll,
                                      onZoomAtBeat:
                                          widget.controller.arranger.zoomAtBeat,
                                      currentBeat: _liveCurrentBeat,
                                      studioTheme: timelineTheme,
                                      onSeek:
                                          (double b) => widget.controller
                                              .seekToBeat(b, wrapToLoop: false),
                                      onViewportWidthReported:
                                          (double w) => _lastViewportWidth = w,
                                    ),
                          ),
                        ),
                      _buildBarBeatAndCommentsRulerRow(sections, currentBeat),
                      if ((!compactVerticalTimeline &&
                              _effectiveShowMasterTempoLane) ||
                          widget.controller.masterTempoMap.length > 1 ||
                          widget.controller.songMeterChanges.isNotEmpty)
                        _buildMasterTempoAndPolyrhythmRow(currentBeat),
                      Divider(
                        height: 0.8,
                        thickness: 0.8,
                        color: timelineTheme.divider,
                      ),
                      Expanded(
                        child: LayoutBuilder(
                          builder: (
                            BuildContext context,
                            BoxConstraints lanesBox,
                          ) {
                            if (lanesBox.maxHeight.isFinite &&
                                lanesBox.maxHeight >= 64.0) {
                              _lastLanesViewportHeight = lanesBox.maxHeight;
                            }
                            return DragTarget<BrowserItem>(
                              hitTestBehavior: HitTestBehavior.opaque,
                              onWillAcceptWithDetails:
                                  (DragTargetDetails<BrowserItem> details) =>
                                      true,
                              onMove: (DragTargetDetails<BrowserItem> details) {
                                _updateDropHoverFromGlobalOffset(
                                  details.offset,
                                  fileCount: 1,
                                  clampToBounds: true,
                                );
                              },
                              onLeave: (_) => _clearDropHover(),
                              onAcceptWithDetails:
                                  (DragTargetDetails<BrowserItem> details) =>
                                      _handleBrowserItemDrop(
                                        details.data,
                                        globalOffset: details.offset,
                                      ),
                              builder:
                                  (
                                    BuildContext context,
                                    List<BrowserItem?> candidateData,
                                    List<Object?> rejectedData,
                                  ) => Stack(
                                    key: _trackLanesAreaKey,
                                    children: <Widget>[
                                      if (widget.useTrackHeaderColumn)
                                        Row(
                                          crossAxisAlignment:
                                              CrossAxisAlignment.start,
                                          children: <Widget>[
                                            TrackHeaderColumn(
                                              tracks: strips,
                                              controller: widget.controller,
                                              scrollController:
                                                  _headerVerticalScroll,
                                              selectedIndex: widget
                                                  .controller
                                                  .arrangementTrackStrips
                                                  .indexWhere(
                                                    (ArrangementTrackStrip s) =>
                                                        s.trackId ==
                                                        widget
                                                            .controller
                                                            .selectedInstrumentId,
                                                  ),
                                              expandedTrackId:
                                                  strips
                                                      .where(
                                                        (
                                                          ArrangementTrackStrip
                                                          s,
                                                        ) => widget.controller
                                                            .isTrackAutomationSubLaneExpanded(
                                                              s.trackId,
                                                            ),
                                                      )
                                                      .firstOrNull
                                                      ?.trackId,
                                              expandedTrackIds: <String>{
                                                for (final s in strips)
                                                  if (widget.controller
                                                      .isTrackAutomationSubLaneExpanded(
                                                        s.trackId,
                                                      ))
                                                    s.trackId,
                                              },
                                              peerPresenceFrames:
                                                  widget
                                                      .controller
                                                      .trackPeerPresenceBadges,
                                              headerWidth:
                                                  _resolvedLeftColWidth,
                                              onDispatchIntent:
                                                  widget.controller.postIntent,
                                              onToggleMute:
                                                  widget
                                                      .controller
                                                      .toggleTrackMute,
                                              onToggleSolo:
                                                  widget
                                                      .controller
                                                      .toggleTrackSolo,
                                              onToggleArm:
                                                  widget
                                                      .controller
                                                      .toggleTrackArm,
                                              onBounceInPlace:
                                                  widget
                                                      .controller
                                                      .bounceTrackInPlace,
                                              onToggleAutomation:
                                                  widget
                                                      .controller
                                                      .toggleTrackAutomationSubLane,
                                              onSelectTrack:
                                                  widget
                                                      .controller
                                                      .selectTrackByIndex,
                                            ),
                                            Expanded(
                                              child:
                                                  strips.isEmpty
                                                      ? _buildEmptySongTimelineState(
                                                        context,
                                                        timelineTheme,
                                                      )
                                                      : ListView.separated(
                                                        controller:
                                                            _effectiveLanesScrollController,
                                                        padding:
                                                            EdgeInsets.zero,
                                                        itemCount:
                                                            strips.length,
                                                        separatorBuilder:
                                                            (_, _) => Divider(
                                                              height: 0.8,
                                                              thickness: 0.8,
                                                              color:
                                                                  timelineTheme
                                                                      .divider,
                                                            ),
                                                        itemBuilder:
                                                            (
                                                              BuildContext
                                                              context,
                                                              int idx,
                                                            ) => _buildUnifiedMixerAndTimelineRow(
                                                              strip:
                                                                  strips[idx],
                                                              index: idx,
                                                              isSelected:
                                                                  widget
                                                                      .controller
                                                                      .selectedInstrumentId ==
                                                                  strips[idx]
                                                                      .trackId,
                                                              currentBeat:
                                                                  currentBeat,
                                                            ),
                                                      ),
                                            ),
                                          ],
                                        )
                                      else
                                        Column(
                                          crossAxisAlignment:
                                              CrossAxisAlignment.stretch,
                                          children: <Widget>[
                                            Expanded(
                                              child:
                                                  strips.isEmpty
                                                      ? _buildEmptySongTimelineState(
                                                        context,
                                                        timelineTheme,
                                                      )
                                                      : ListView.separated(
                                                        controller:
                                                            _effectiveLanesScrollController,
                                                        padding:
                                                            EdgeInsets.zero,
                                                        itemCount:
                                                            strips.length,
                                                        separatorBuilder:
                                                            (_, _) => Divider(
                                                              height: 0.8,
                                                              thickness: 0.8,
                                                              color:
                                                                  timelineTheme
                                                                      .divider,
                                                            ),
                                                        itemBuilder:
                                                            (
                                                              BuildContext
                                                              context,
                                                              int idx,
                                                            ) => _buildUnifiedMixerAndTimelineRow(
                                                              strip:
                                                                  strips[idx],
                                                              index: idx,
                                                              isSelected:
                                                                  widget
                                                                      .controller
                                                                      .selectedInstrumentId ==
                                                                  strips[idx]
                                                                      .trackId,
                                                              currentBeat:
                                                                  currentBeat,
                                                            ),
                                                      ),
                                            ),
                                            Divider(
                                              height: 0.8,
                                              thickness: 0.8,
                                              color: timelineTheme.divider,
                                            ),
                                            _buildAddTrackFooterRow(),
                                          ],
                                        ),
                                      _buildMarqueeSelectionOverlay(),
                                      if (widget.showInPlaceMixerColumn)
                                        Positioned(
                                          left: widget.inPlaceMixerWidth - 3.0,
                                          top: 0.0,
                                          bottom: 0.0,
                                          width: 6.0,
                                          child: ZoneSplitterBar(
                                            splitterKey: const Key(
                                              'zone_splitter_left',
                                            ),
                                            axis: Axis.horizontal,
                                            onDelta:
                                                (double dx) => widget
                                                    .controller
                                                    .dockingEngine
                                                    .resizeLeftZone(
                                                      widget
                                                              .controller
                                                              .dockingEngine
                                                              .leftWidth +
                                                          dx,
                                                    ),
                                            onDoubleTapReset:
                                                widget
                                                    .controller
                                                    .dockingEngine
                                                    .resetSplitterDefaults,
                                          ),
                                        ),
                                      if (activePin != null)
                                        Positioned(
                                          top: 6.0,
                                          right: 12.0,
                                          child: TimelineCommentPinPopover(
                                            pin: activePin,
                                            onPreview:
                                                () => widget.controller
                                                    .previewCommentPinRegion(
                                                      activePin.pinId,
                                                    ),
                                            onAgentApply:
                                                () => widget.controller
                                                    .applyCommentPinAgentAction(
                                                      activePin.pinId,
                                                    ),
                                            onResolve:
                                                () => widget.controller
                                                    .resolveCommentPin(
                                                      activePin.pinId,
                                                    ),
                                          ),
                                        ),
                                    ],
                                  ),
                            );
                          },
                        ),
                      ),
                    ],
                  );
                },
              ),
            ),
          ),
        );
      },
    );
  }

  double get _clipLaneLeftInset {
    if (widget.useTrackHeaderColumn) return _resolvedLeftColWidth + 8.0;
    if (widget.showInPlaceMixerColumn) return widget.inPlaceMixerWidth + 8.0;
    if (widget.showIntegratedTrackHeaders) return _resolvedLeftColWidth;
    return 8.0;
  }

  double _computeTrackRowHeight(ArrangementTrackStrip strip) {
    final isExpanded = widget.controller.isTrackAutomationSubLaneExpanded(
      strip.trackId,
    );
    final screenH = MediaQuery.sizeOf(context).height;
    final adaptiveBaseH =
        screenH < 820.0 ? 48.0 : AppConstants.arrangementTrackRowHeight;
    return resolveSyncedTrackRowHeight(
      controller: widget.controller,
      trackId: strip.trackId,
      adaptiveBaseH: adaptiveBaseH,
      vZoom: widget.controller.trackVerticalZoom,
      isExpanded: isExpanded,
    );
  }

  ({String? trackId, double dropBeat, bool isEmptyLaneSpace})?
  _resolveDropTargetAtGlobalOffset(
    Offset globalOffset, {
    bool clampToBounds = false,
  }) {
    final box =
        _trackLanesAreaKey.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize) return null;
    final local = box.globalToLocal(globalOffset);
    final inside =
        local.dx >= 0.0 &&
        local.dx <= box.size.width &&
        local.dy >= 0.0 &&
        local.dy <= box.size.height;
    if (!inside && !clampToBounds) return null;
    final clampedX = local.dx.clamp(0.0, box.size.width);
    final clampedY = local.dy.clamp(0.0, box.size.height);
    final laneLocalX = math.max(0.0, clampedX - _clipLaneLeftInset);
    final safePpb = pxPerBeat > 0.0 ? pxPerBeat : 28.0;
    final rawBeat = math.max(0.0, scrollStartBeat + (laneLocalX / safePpb));
    final dropBeat = widget.controller.arranger.snapBeatToGrid(
      rawBeat,
      magneticSnapEnabled: widget.controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
    );
    final scrollY =
        _effectiveLanesScrollController.hasClients
            ? _effectiveLanesScrollController.offset
            : 0.0;
    final contentY = clampedY + scrollY;
    final strips = _visibleOrderedStrips;
    double cursorY = 0.0;
    for (int i = 0; i < strips.length; i++) {
      final h =
          _computeTrackRowHeight(strips[i]) +
          computeExpandedTrackExtraDrawerHeight(
            widget.controller,
            strips[i].trackId,
          );
      if (contentY >= cursorY && contentY < cursorY + h + 0.8) {
        return (
          trackId: strips[i].trackId,
          dropBeat: dropBeat,
          isEmptyLaneSpace: false,
        );
      }
      cursorY += h + 0.8;
    }
    return (trackId: null, dropBeat: dropBeat, isEmptyLaneSpace: true);
  }

  Widget _buildEmptySongTimelineState(
    BuildContext context,
    StudioThemeData theme,
  ) {
    final isLight =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final accent = isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 24.0, vertical: 16.0),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              'Empty Song',
              style: TextStyle(
                fontFamily: AppConstants.uiFontFamily,
                fontSize: 13.0,
                fontWeight: FontWeight.w600,
                color: theme.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 4.0),
            Text(
              'Add an instrument or import audio files to start building.',
              textAlign: TextAlign.center,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.5,
                color: theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 12.0),
            Wrap(
              alignment: WrapAlignment.center,
              spacing: 8.0,
              runSpacing: 8.0,
              children: <Widget>[
                TonaZeroLatencyTap.ink(
                  gestureKey: const Key('empty_timeline_add_instrument_btn'),
                  onTap: () async {
                    final picked = await InstrumentLibraryPickerDialog.show(
                      context,
                      controller: widget.controller,
                      mode: InstrumentLibraryMode.addTrack,
                      studioTheme: theme,
                    );
                    if (picked != null && mounted) {
                      applyInstrumentLibrarySelection(
                        widget.controller,
                        picked,
                        mode: InstrumentLibraryMode.addTrack,
                      );
                    }
                  },
                  borderRadius: BorderRadius.circular(6.0),
                  child: Container(
                    constraints: const BoxConstraints(minHeight: 36.0),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14.0,
                      vertical: 8.0,
                    ),
                    decoration: BoxDecoration(
                      color: accent.withValues(alpha: isLight ? 0.16 : 0.22),
                      borderRadius: BorderRadius.circular(6.0),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.add,
                          size: 13.0,
                          color: accent,
                          excludeSemantics: true,
                        ),
                        const SizedBox(width: 6.0),
                        Text(
                          'Add Instrument',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
                            fontWeight: FontWeight.w700,
                            color: accent,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                TonaZeroLatencyTap.ink(
                  gestureKey: const Key('empty_timeline_import_audio_btn'),
                  onTap:
                      () => unawaited(
                        widget.controller.importMultipleAudioStems(),
                      ),
                  borderRadius: BorderRadius.circular(6.0),
                  child: Container(
                    constraints: const BoxConstraints(minHeight: 36.0),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14.0,
                      vertical: 8.0,
                    ),
                    decoration: BoxDecoration(
                      color: theme.interactiveSurface,
                      borderRadius: BorderRadius.circular(6.0),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.waveform,
                          size: 13.0,
                          color: theme.primaryText,
                          excludeSemantics: true,
                        ),
                        const SizedBox(width: 6.0),
                        Text(
                          'Import Audio…',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
                            fontWeight: FontWeight.w600,
                            color: theme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  void _updateDropHoverFromGlobalOffset(
    Offset globalOffset, {
    required int fileCount,
    bool clampToBounds = false,
  }) {
    if (!mounted) return;
    final target = _resolveDropTargetAtGlobalOffset(
      globalOffset,
      clampToBounds: clampToBounds,
    );
    if (target == null) {
      _clearDropHover();
      return;
    }
    if (!_dropHoverActive ||
        _dropHoverTrackId != target.trackId ||
        _dropHoverBeat != target.dropBeat ||
        _dropHoverIsEmptyLane != target.isEmptyLaneSpace ||
        _dropHoverFileCount != fileCount) {
      setState(() {
        _dropHoverActive = true;
        _dropHoverTrackId = target.trackId;
        _dropHoverBeat = target.dropBeat;
        _dropHoverIsEmptyLane = target.isEmptyLaneSpace;
        _dropHoverFileCount = fileCount;
      });
    }
  }

  void _clearDropHover() {
    if (!mounted || !_dropHoverActive) return;
    setState(() {
      _dropHoverActive = false;
      _dropHoverTrackId = null;
      _dropHoverBeat = null;
      _dropHoverIsEmptyLane = false;
      _dropHoverFileCount = 0;
    });
  }

  void _handleOsFileDragOver(OsFileDragHoverEvent ev) {
    _updateDropHoverFromGlobalOffset(
      Offset(ev.clientX, ev.clientY),
      fileCount: ev.fileCount,
    );
  }

  void _handleOsFileDrop(OsFileDropEvent ev) {
    final target = _resolveDropTargetAtGlobalOffset(
      Offset(ev.clientX, ev.clientY),
    );
    _clearDropHover();
    if (ev.files.isEmpty) return;
    final hasProjectWideImport = ev.files.any(
      (f) =>
          isSupportedOsMidiFileName(f.fileName) ||
          isSupportedOsProjectBundleFileName(f.fileName),
    );
    if (target == null && !hasProjectWideImport) return;
    unawaited(
      widget.controller.placeDroppedAudioFilesOnTimeline(
        files: ev.files,
        targetTrackId: target?.trackId,
        dropBeat: target?.dropBeat ?? widget.controller.transport.playheadBeat,
      ),
    );
  }

  void _handleBrowserItemDrop(BrowserItem item, {Offset? globalOffset}) {
    final target =
        globalOffset != null
            ? _resolveDropTargetAtGlobalOffset(
              globalOffset,
              clampToBounds: true,
            )
            : null;
    _clearDropHover();
    final c = widget.controller;
    if (item.tab == BrowserTab.effects ||
        const <String>{
          'EQ',
          'Dynamics',
          'Space',
          'Color',
          'Effects',
        }.contains(item.category)) {
      final targetInst =
          target?.trackId ??
          c.selectedInstrumentId ??
          c.selectedArrangementTrackId ??
          c.arrangementTrackStrips.firstOrNull?.trackId ??
          c.lens.instruments.firstOrNull?.instrumentId;
      if (targetInst != null && targetInst.isNotEmpty) {
        c.postIntent(
          StudioIntentInsertDevice(
            trackId: c.resolveTrackIdForDevice(targetInst),
            deviceType: item.name,
            slotIndex: 0,
          ),
        );
      }
    } else if (item.tab == BrowserTab.samples || item.samplePath != null) {
      final rawSample =
          item.samplePath ?? item.normalizedSamplePath ?? item.name;
      c.placeBrowserSampleOnTimeline(
        samplePath: rawSample,
        targetTrackId: target?.trackId,
        dropBeat: target?.dropBeat ?? 0.0,
      );
    } else if (item.tab == BrowserTab.presets || item.category == 'Templates') {
      final matched =
          c.presets
              .where(
                (p) =>
                    p.id == item.id ||
                    p.id == item.moduleType ||
                    p.name.toLowerCase() == item.name.toLowerCase(),
              )
              .firstOrNull;
      if (matched != null && matched.code.trim().isNotEmpty) {
        c.loadScript(matched.code);
      } else {
        c.postIntent(
          StudioIntentAddTrack(name: item.name, trackType: item.trackType),
        );
      }
    } else {
      c.postIntent(
        StudioIntentAddTrack(name: item.name, trackType: item.trackType),
      );
    }
  }
}
