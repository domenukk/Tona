part of 'center_arrangement_timeline.dart';

final class _TakeLaneBrushDrag {
  String? trackId;
  String? takeId;
  double anchorBeat = 0.0;
  double currentBeat = 0.0;
  double rawAnchorBeat = 0.0;
  double rawCurrentBeat = 0.0;
}

/// Clamps and intersects a take-lane tap or horizontal brush drag with
/// `[takeStartBeat, takeStartBeat + takeLengthBeats]` so clicking or dragging
/// anywhere on a take row reliably creates a valid comp slice (`M40.8h`).
({double startBeat, double endBeat})? resolveTakeCompSelectionSpan({
  required double takeStartBeat,
  required double takeLengthBeats,
  required double rawStartBeat,
  required double rawEndBeat,
  double? snappedStartBeat,
  double? snappedEndBeat,
  double defaultSliceBeats = 4.0,
  bool isTap = false,
}) {
  final safeLen = math.max(0.25, takeLengthBeats);
  final takeEnd = takeStartBeat + safeLen;
  if (isTap) {
    final sliceLen = math.min(defaultSliceBeats, safeLen);
    if (rawStartBeat < takeStartBeat || rawStartBeat >= takeEnd) {
      return (startBeat: takeStartBeat, endBeat: takeStartBeat + sliceLen);
    }
    final relIdx = ((rawStartBeat - takeStartBeat) / sliceLen).floor();
    final segStart =
        (takeStartBeat + relIdx * sliceLen)
            .clamp(takeStartBeat, math.max(takeStartBeat, takeEnd - 0.25))
            .toDouble();
    final segEnd = math.min(takeEnd, segStart + sliceLen);
    return segEnd > segStart ? (startBeat: segStart, endBeat: segEnd) : null;
  }

  final rawMin = math.min(rawStartBeat, rawEndBeat);
  final rawMax = math.max(rawStartBeat, rawEndBeat);
  if (rawMax <= takeStartBeat || rawMin >= takeEnd) {
    return (
      startBeat: takeStartBeat,
      endBeat: math.min(
        takeEnd,
        takeStartBeat + math.min(defaultSliceBeats, safeLen),
      ),
    );
  }
  double start =
      math
          .min(snappedStartBeat ?? rawMin, snappedEndBeat ?? rawMax)
          .clamp(takeStartBeat, takeEnd)
          .toDouble();
  double end =
      math
          .max(snappedStartBeat ?? rawMin, snappedEndBeat ?? rawMax)
          .clamp(takeStartBeat, takeEnd)
          .toDouble();
  if (end - start < 0.25) {
    start = rawMin.clamp(takeStartBeat, takeEnd).toDouble();
    end = rawMax.clamp(takeStartBeat, takeEnd).toDouble();
  }
  if (end - start < 0.25) {
    final minSlice = math.min(safeLen, 1.0);
    end = math.min(takeEnd, start + minSlice);
    if (end - start < 0.25) {
      start = math.max(takeStartBeat, end - minSlice);
    }
  }
  return end > start ? (startBeat: start, endBeat: end) : null;
}

final Expando<_TakeLaneBrushDrag> _takeBrushByTimelineState =
    Expando<_TakeLaneBrushDrag>('takeLaneBrushDrag');

final class _CrossfadeDragState {
  _CrossfadeDragState({required this.initialFadeBeats})
    : rawFadeBeats = initialFadeBeats,
      quantizedFadeBeats = initialFadeBeats;

  final double initialFadeBeats;
  double rawFadeBeats;
  double quantizedFadeBeats;
  double cumulativeDxPx = 0.0;
}

final Expando<Map<String, _CrossfadeDragState>> _crossfadeDragByTimelineState =
    Expando<Map<String, _CrossfadeDragState>>('crossfadeDragState');

extension _CenterArrangementTimelineTakeLanesExt
    on CenterArrangementTimelineState {
  static const double _kTakeLaneRowHeight = 32.0;
  static const double _kTakeHeaderHeight = 24.0;
  static const double _kCrossfadeAdjacencyGapBeats = 0.5;
  static const double _kDefaultTakeSliceBeats = 4.0;
  static const double _kDefaultCompCrossfadeMs = 4.0;
  static const double _kMinCrossfadeDragActivationPx = 4.0;
  static const double _kCrossfadeSnapGridBeats = 0.0625;
  static const double _kCrossfadeFineStepBeats = 0.05;

  _TakeLaneBrushDrag get _takeBrush =>
      _takeBrushByTimelineState[this] ??= _TakeLaneBrushDrag();

  Map<String, _CrossfadeDragState> get _liveCrossfadeDragStates =>
      _crossfadeDragByTimelineState[this] ??= <String, _CrossfadeDragState>{};

  double _quantizeCrossfadeBeats(double rawBeats, double maxAllowed) {
    final clamped = rawBeats.clamp(0.0, math.max(0.0, maxAllowed)).toDouble();
    if (clamped <= 1e-4) return 0.0;
    final step =
        (widget.controller.magneticSnapEnabled &&
                !HardwareKeyboard.instance.isShiftPressed)
            ? _kCrossfadeSnapGridBeats
            : _kCrossfadeFineStepBeats;
    final snapped = (clamped / step).round() * step;
    final rounded = (snapped * 10000.0).round() / 10000.0;
    return rounded.clamp(0.0, math.max(0.0, maxAllowed)).toDouble();
  }

  Widget _buildExpandedTrackTakeCompLanesRow({
    required ArrangementTrackStrip strip,
  }) {
    final theme = _effectiveTimelineTheme;
    final isLight = _isTimelineLightMode;
    final accent = isLight ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final compAccent =
        isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final takes = widget.controller.takeLanesForTrack(strip.trackId);
    final activeSegs = widget.controller.activeCompSegmentsForTrack(
      strip.trackId,
    );
    final leftInset =
        widget.useTrackHeaderColumn
            ? 0.0
            : (widget.showInPlaceMixerColumn
                ? widget.inPlaceMixerWidth
                : (widget.showIntegratedTrackHeaders
                    ? _resolvedLeftColWidth
                    : 0.0));

    return Container(
      key: Key('timeline_take_lanes_drawer_${strip.trackId}'),
      color: theme.surface.withValues(alpha: isLight ? 0.96 : 0.88),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _buildTakeLanesHeaderRow(
            strip: strip,
            takeCount: takes.length,
            sliceCount: activeSegs.length,
            accent: accent,
            compAccent: compAccent,
            leftInset: leftInset,
            theme: theme,
          ),
          if (takes.isEmpty)
            Container(
              key: Key('timeline_take_lanes_empty_${strip.trackId}'),
              height: 28.0,
              padding: const EdgeInsets.symmetric(horizontal: 12.0),
              alignment: Alignment.centerLeft,
              child: Text(
                'No takes recorded for ${strip.name} yet — arm & loop-record or register takes to comp slices.',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  color: theme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            )
          else
            for (final CompTakeLane take in takes)
              _buildSingleTakeLaneRow(
                strip: strip,
                take: take,
                activeSegs: activeSegs,
                leftInset: leftInset,
                accent: accent,
                compAccent: compAccent,
                theme: theme,
              ),
        ],
      ),
    );
  }

  Widget _buildTakeLanesHeaderRow({
    required ArrangementTrackStrip strip,
    required int takeCount,
    required int sliceCount,
    required Color accent,
    required Color compAccent,
    required double leftInset,
    required StudioThemeData theme,
  }) {
    final canCommit = sliceCount > 0;
    return Container(
      height: _kTakeHeaderHeight,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      color: theme.background.withValues(alpha: 0.45),
      child: Row(
        children: <Widget>[
          SizedBox(
            width: math.max(96.0, leftInset - 8.0),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.layers,
                  size: 11.0,
                  color: canCommit ? accent : theme.secondaryText,
                ),
                const SizedBox(width: 4.0),
                Flexible(
                  child: Text(
                    'Takes ($takeCount)',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w700,
                      color: theme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
          Text(
            sliceCount == 0
                ? 'Drag on any take lane to comp'
                : '$sliceCount comp ${sliceCount == 1 ? 'slice' : 'slices'} · 4.0ms xfade',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              color: theme.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          const Spacer(),
          if (sliceCount > 0)
            Padding(
              padding: const EdgeInsets.only(right: 6.0),
              child: TonaZeroLatencyTap.ink(
                gestureKey: Key('timeline_clear_comp_btn_${strip.trackId}'),
                onTap:
                    () =>
                        widget.controller.clearTakeCompSegments(strip.trackId),
                borderRadius: BorderRadius.circular(5.0),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6.0,
                    vertical: 3.0,
                  ),
                  child: Text(
                    'Clear',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w600,
                      color: theme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          TonaZeroLatencyTap.ink(
            gestureKey: Key('timeline_commit_comp_btn_${strip.trackId}'),
            onTap:
                canCommit
                    ? () {
                      unawaited(
                        widget.controller
                            .commitMultiTakeCompAsync(
                              trackId: strip.trackId,
                              crossfadeMs: _kDefaultCompCrossfadeMs,
                            )
                            .then((String? compPath) {
                              if (compPath != null && mounted) {
                                _requestTimelineRebuild();
                              }
                            }),
                      );
                    }
                    : null,
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 7.0),
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color:
                    canCommit
                        ? compAccent.withValues(alpha: 0.20)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Text(
                'Commit Comp',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color:
                      canCommit
                          ? compAccent
                          : theme.secondaryText.withValues(alpha: 0.48),
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(width: 4.0),
          TonaZeroLatencyTap.ink(
            gestureKey: Key('timeline_take_lanes_close_${strip.trackId}'),
            onTap:
                () => widget.controller.toggleTrackTakeLanesExpanded(
                  strip.trackId,
                  expanded: false,
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: SizedBox(
              width: 24.0,
              height: 24.0,
              child: Center(
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 10.0,
                  color: theme.secondaryText,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSingleTakeLaneRow({
    required ArrangementTrackStrip strip,
    required CompTakeLane take,
    required List<ActiveCompSegment> activeSegs,
    required double leftInset,
    required Color accent,
    required Color compAccent,
    required StudioThemeData theme,
  }) {
    final matchingSegs = activeSegs
        .where((ActiveCompSegment s) => s.takeId == take.takeId)
        .toList(growable: false);
    final isBrushingThis =
        _takeBrush.trackId == strip.trackId && _takeBrush.takeId == take.takeId;
    final takeSamplePath = widget.controller.resolveTakeSamplePath(
      strip.trackId,
      take.takeId,
    );
    final peaks = widget.controller.getWaveformPeaksForSample(
      takeSamplePath,
      bucketCount: 96,
    );
    final hasSelection = matchingSegs.isNotEmpty;

    double snapTakeBeat(double rawBeat) =>
        widget.controller.arranger.snapBeatToGrid(
          rawBeat.clamp(take.startBeat, take.startBeat + take.lengthBeats),
          magneticSnapEnabled: widget.controller.magneticSnapEnabled,
          bypassSnap: HardwareKeyboard.instance.isShiftPressed,
        );

    return Container(
      height: _kTakeLaneRowHeight,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      color:
          hasSelection
              ? compAccent.withValues(alpha: 0.06)
              : Colors.transparent,
      child: Row(
        children: <Widget>[
          SizedBox(
            width: math.max(96.0, leftInset - 8.0),
            child: Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    take.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight:
                          hasSelection ? FontWeight.w700 : FontWeight.w500,
                      color: hasSelection ? compAccent : theme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
                TonaZeroLatencyTap.ink(
                  gestureKey: Key(
                    'timeline_take_promote_btn_${strip.trackId}_${take.takeId}',
                  ),
                  onTap: () {
                    widget.controller.selectTakeCompSegment(
                      trackId: strip.trackId,
                      segment: ActiveCompSegment(
                        takeId: take.takeId,
                        startBeat: take.startBeat,
                        endBeat: take.startBeat + take.lengthBeats,
                        sampleOffsetBeats: take.sampleOffsetBeats,
                        crossfadeMs: _kDefaultCompCrossfadeMs,
                      ),
                    );
                  },
                  borderRadius: BorderRadius.circular(5.0),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 4.0,
                      vertical: 2.0,
                    ),
                    child: Text(
                      'All',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        fontWeight: FontWeight.w600,
                        color: hasSelection ? compAccent : theme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                final laneW = math.max(box.maxWidth, 16.0);
                final safePpb = pxPerBeat > 0.0 ? pxPerBeat : 28.0;
                final takeLeft = (take.startBeat - scrollStartBeat) * safePpb;
                final takeWidth = math.max(4.0, take.lengthBeats * safePpb);
                final brushStart =
                    isBrushingThis
                        ? math.min(
                          _takeBrush.anchorBeat,
                          _takeBrush.currentBeat,
                        )
                        : null;
                final brushEnd =
                    isBrushingThis
                        ? math.max(
                          _takeBrush.anchorBeat,
                          _takeBrush.currentBeat,
                        )
                        : null;

                return GestureDetector(
                  key: Key(
                    'timeline_take_lane_${strip.trackId}_${take.takeId}',
                  ),
                  behavior: HitTestBehavior.opaque,
                  onTapUp: (TapUpDetails d) {
                    final beat =
                        scrollStartBeat + (d.localPosition.dx / safePpb);
                    final resolved = resolveTakeCompSelectionSpan(
                      takeStartBeat: take.startBeat,
                      takeLengthBeats: take.lengthBeats,
                      rawStartBeat: beat,
                      rawEndBeat: beat,
                      defaultSliceBeats: _kDefaultTakeSliceBeats,
                      isTap: true,
                    );
                    if (resolved != null) {
                      widget.controller.selectTakeCompSegment(
                        trackId: strip.trackId,
                        segment: ActiveCompSegment(
                          takeId: take.takeId,
                          startBeat: resolved.startBeat,
                          endBeat: resolved.endBeat,
                          sampleOffsetBeats:
                              take.sampleOffsetBeats +
                              (resolved.startBeat - take.startBeat),
                          crossfadeMs: _kDefaultCompCrossfadeMs,
                        ),
                      );
                    }
                  },
                  onHorizontalDragStart: (DragStartDetails d) {
                    final rawBeat =
                        scrollStartBeat + (d.localPosition.dx / safePpb);
                    final snapped = snapTakeBeat(rawBeat);
                    _takeBrush
                      ..trackId = strip.trackId
                      ..takeId = take.takeId
                      ..rawAnchorBeat = rawBeat
                      ..rawCurrentBeat = rawBeat
                      ..anchorBeat = snapped
                      ..currentBeat = snapped;
                    _requestTimelineRebuild();
                  },
                  onHorizontalDragUpdate: (DragUpdateDetails d) {
                    if (_takeBrush.takeId != take.takeId) return;
                    final rawBeat =
                        scrollStartBeat + (d.localPosition.dx / safePpb);
                    _takeBrush
                      ..rawCurrentBeat = rawBeat
                      ..currentBeat = snapTakeBeat(rawBeat);
                    _requestTimelineRebuild();
                  },
                  onHorizontalDragEnd: (_) {
                    final resolved = resolveTakeCompSelectionSpan(
                      takeStartBeat: take.startBeat,
                      takeLengthBeats: take.lengthBeats,
                      rawStartBeat: _takeBrush.rawAnchorBeat,
                      rawEndBeat: _takeBrush.rawCurrentBeat,
                      snappedStartBeat: _takeBrush.anchorBeat,
                      snappedEndBeat: _takeBrush.currentBeat,
                      defaultSliceBeats: _kDefaultTakeSliceBeats,
                    );
                    _takeBrush
                      ..trackId = null
                      ..takeId = null;
                    if (resolved != null) {
                      widget.controller.selectTakeCompSegment(
                        trackId: strip.trackId,
                        segment: ActiveCompSegment(
                          takeId: take.takeId,
                          startBeat: resolved.startBeat,
                          endBeat: resolved.endBeat,
                          sampleOffsetBeats:
                              take.sampleOffsetBeats +
                              (resolved.startBeat - take.startBeat),
                          crossfadeMs: _kDefaultCompCrossfadeMs,
                        ),
                      );
                    } else {
                      _requestTimelineRebuild();
                    }
                  },
                  onHorizontalDragCancel: () {
                    _takeBrush
                      ..trackId = null
                      ..takeId = null;
                    _requestTimelineRebuild();
                  },
                  child: SizedBox(
                    width: laneW,
                    height: _kTakeLaneRowHeight,
                    child: CustomPaint(
                      painter: TimelineTakeLanePainter(
                        takeLeft: takeLeft,
                        takeWidth: takeWidth,
                        peaks: peaks,
                        scrollStartBeat: scrollStartBeat,
                        pxPerBeat: safePpb,
                        activeSegments: matchingSegs,
                        previewStartBeat: brushStart,
                        previewEndBeat: brushEnd,
                        baseColor: strip.color,
                        activeColor: accent,
                        dimColor: theme.secondaryText,
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  /// Builds interactive clip-boundary crossfade handles across adjacent/overlapping
  /// same-track clips inside `_buildTrackLaneStack` (`M40.3`).
  List<Widget> _buildAdjacentClipCrossfadeOverlays({
    required ArrangementTrackStrip strip,
    required List<ArrangementClipBlock> clips,
    required double rowHeight,
    required bool isExpanded,
  }) {
    if (clips.length < 2) return const <Widget>[];
    final sorted = List<ArrangementClipBlock>.from(clips)..sort(
      (ArrangementClipBlock a, ArrangementClipBlock b) =>
          a.startBeat.compareTo(b.startBeat),
    );
    final safePpb = pxPerBeat > 0.0 ? pxPerBeat : 28.0;
    final isLight = _isTimelineLightMode;
    final xfadeColor =
        isLight ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final out = <Widget>[];
    for (int i = 0; i < sorted.length - 1; i++) {
      final left = sorted[i];
      final right = sorted[i + 1];
      if (left.clipId == right.clipId) continue;
      final leftEnd = left.startBeat + left.lengthBeats;
      final gap = right.startBeat - leftEnd;
      if (gap > _kCrossfadeAdjacencyGapBeats) continue;
      final pairKey = '${left.clipId}::${right.clipId}';
      final activeFade =
          _liveCrossfadeDragStates[pairKey]?.quantizedFadeBeats ??
          math.max(left.fadeOutBeats, right.fadeInBeats);
      final junctionBeat =
          gap < 0.0 ? (leftEnd + right.startBeat) * 0.5 : right.startBeat;
      final junctionX = (junctionBeat - scrollStartBeat) * safePpb;
      final zoneWidthPx = math.max(
        22.0,
        (math.max(activeFade, gap < 0.0 ? -gap : 0.0) * 2.0) * safePpb,
      );
      final zoneLeft = junctionX - (zoneWidthPx * 0.5);
      final bottomInset = isExpanded ? 15.0 : 1.0;

      if (activeFade > 0.01) {
        out.add(
          Positioned(
            key: ValueKey<String>(
              'clip_crossfade_zone_${left.clipId}_${right.clipId}',
            ),
            left: zoneLeft,
            width: zoneWidthPx,
            top: 18.0,
            bottom: bottomInset,
            child: IgnorePointer(
              child: CustomPaint(
                painter: _ClipCrossfadeJunctionPainter(
                  hasActiveCrossfade: true,
                  fadeWidthPx: activeFade * safePpb,
                  accentColor: xfadeColor,
                  curveShape: left.fadeOutCurve ?? left.curveShape,
                  drawDiamondOnly: false,
                ),
              ),
            ),
          ),
        );
      }
      // >= 24x24 px top-lip pointer hit target wrapping a sleek 16x12 diamond paint, keeping
      // adjacent clip_trim_left / clip_trim_right mid/lower body handles unoccluded (`M40.8c`).
      const double minHitSize = 24.0;
      const double diamondPaintWidth = 16.0;
      const double diamondPaintHeight = 12.0;
      out.add(
        Positioned(
          left: junctionX - (minHitSize * 0.5),
          width: minHitSize,
          top: 0.0,
          height: minHitSize,
          child: MouseRegion(
            cursor: SystemMouseCursors.resizeLeftRight,
            child: Tooltip(
              message:
                  activeFade > 0.01
                      ? 'Crossfade ${activeFade.toStringAsFixed(2)} beats (${(left.fadeOutCurve ?? left.curveShape).label}) · Drag to resize · Double-tap to clear'
                      : 'Drag horizontally to crossfade ${left.label} / ${right.label}',
              child: GestureDetector(
                key: Key(
                  'clip_crossfade_handle_${left.clipId}_${right.clipId}',
                ),
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  _liveCrossfadeDragStates.remove(pairKey);
                  widget.controller.applyAdjacentClipCrossfade(
                    outgoingClip: left,
                    incomingClip: right,
                    crossfadeBeats: 0.0,
                    commit: true,
                  );
                },
                onSecondaryTap: () {
                  final nextShape = switch (left.fadeOutCurve) {
                    AutomationCurveShape.sCurve => AutomationCurveShape.linear,
                    AutomationCurveShape.linear =>
                      AutomationCurveShape.exponential,
                    _ => AutomationCurveShape.sCurve,
                  };
                  widget.controller.applyAdjacentClipCrossfade(
                    outgoingClip: left,
                    incomingClip: right,
                    crossfadeBeats: activeFade > 0.05 ? activeFade : 0.5,
                    curveShape: nextShape,
                    commit: true,
                  );
                },
                onHorizontalDragStart: (_) {
                  final initialFade = math.max(
                    left.fadeOutBeats,
                    right.fadeInBeats,
                  );
                  _liveCrossfadeDragStates[pairKey] = _CrossfadeDragState(
                    initialFadeBeats: initialFade,
                  );
                  _requestTimelineRebuild();
                },
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  final state =
                      _liveCrossfadeDragStates[pairKey] ??= _CrossfadeDragState(
                        initialFadeBeats: activeFade,
                      );
                  state.cumulativeDxPx += d.delta.dx;
                  final maxAllowed = math.min(
                    left.durationBeats - left.fadeInBeats,
                    right.durationBeats - right.fadeOutBeats,
                  );
                  if (state.initialFadeBeats <= 1e-4 &&
                      state.cumulativeDxPx.abs() <
                          _kMinCrossfadeDragActivationPx) {
                    return;
                  }
                  final deltaBeats = d.delta.dx / safePpb;
                  state.rawFadeBeats =
                      (state.rawFadeBeats + deltaBeats)
                          .clamp(0.0, math.max(0.0, maxAllowed))
                          .toDouble();
                  final next = _quantizeCrossfadeBeats(
                    state.rawFadeBeats,
                    maxAllowed,
                  );
                  state.quantizedFadeBeats = next;
                  widget.controller.applyAdjacentClipCrossfade(
                    outgoingClip: left,
                    incomingClip: right,
                    crossfadeBeats: next,
                    commit: false,
                  );
                },
                onHorizontalDragEnd: (_) {
                  final state = _liveCrossfadeDragStates.remove(pairKey);
                  if (state == null) return;
                  final committed = state.quantizedFadeBeats;
                  if (state.initialFadeBeats <= 1e-4 && committed <= 1e-4) {
                    _requestTimelineRebuild();
                    return;
                  }
                  if ((committed - state.initialFadeBeats).abs() <= 1e-4) {
                    _requestTimelineRebuild();
                    return;
                  }
                  widget.controller.applyAdjacentClipCrossfade(
                    outgoingClip: left,
                    incomingClip: right,
                    crossfadeBeats: committed,
                    commit: true,
                  );
                },
                onHorizontalDragCancel: () {
                  _liveCrossfadeDragStates.remove(pairKey);
                  _requestTimelineRebuild();
                },
                child: ConstrainedBox(
                  constraints: const BoxConstraints(
                    minWidth: minHitSize,
                    minHeight: minHitSize,
                  ),
                  child: Align(
                    alignment: Alignment.topCenter,
                    child: Padding(
                      padding: const EdgeInsets.only(top: 1.0),
                      child: SizedBox(
                        width: diamondPaintWidth,
                        height: diamondPaintHeight,
                        child: CustomPaint(
                          painter: _ClipCrossfadeJunctionPainter(
                            hasActiveCrossfade: activeFade > 0.01,
                            fadeWidthPx: activeFade * safePpb,
                            accentColor: xfadeColor,
                            curveShape: left.fadeOutCurve ?? left.curveShape,
                            drawDiamondOnly: true,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    }
    return out;
  }
}

final class TimelineTakeLanePainter extends CustomPainter {
  const TimelineTakeLanePainter({
    required this.takeLeft,
    required this.takeWidth,
    required this.peaks,
    required this.scrollStartBeat,
    required this.pxPerBeat,
    required this.activeSegments,
    required this.previewStartBeat,
    required this.previewEndBeat,
    required this.baseColor,
    required this.activeColor,
    required this.dimColor,
  });

  final double takeLeft;
  final double takeWidth;
  final List<double> peaks;
  final double scrollStartBeat;
  final double pxPerBeat;
  final List<ActiveCompSegment> activeSegments;
  final double? previewStartBeat;
  final double? previewEndBeat;
  final Color baseColor;
  final Color activeColor;
  final Color dimColor;

  @override
  void paint(Canvas canvas, Size size) {
    final clipRect = Rect.fromLTWH(
      takeLeft,
      3.0,
      takeWidth,
      math.max(4.0, size.height - 6.0),
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(clipRect, const Radius.circular(5.0)),
      Paint()..color = baseColor.withValues(alpha: 0.12),
    );
    final midY = clipRect.center.dy;
    if (peaks.isNotEmpty) {
      final pPaint =
          Paint()
            ..color = dimColor.withValues(alpha: 0.48)
            ..strokeWidth = 1.0;
      final step = takeWidth / peaks.length;
      for (int i = 0; i < peaks.length; i++) {
        final x = takeLeft + (i + 0.5) * step;
        if (x < 0.0 || x > size.width) continue;
        final h = (peaks[i].abs().clamp(0.0, 1.0)) * (clipRect.height * 0.42);
        canvas.drawLine(Offset(x, midY - h), Offset(x, midY + h), pPaint);
      }
    } else {
      canvas.drawLine(
        Offset(clipRect.left, midY),
        Offset(clipRect.right, midY),
        Paint()
          ..color = dimColor.withValues(alpha: 0.25)
          ..strokeWidth = 0.8,
      );
    }

    for (final ActiveCompSegment seg in activeSegments) {
      final sx = (seg.startBeat - scrollStartBeat) * pxPerBeat;
      final sw = math.max(2.0, (seg.endBeat - seg.startBeat) * pxPerBeat);
      final r = Rect.fromLTWH(sx, 2.0, sw, math.max(4.0, size.height - 4.0));
      canvas.drawRRect(
        RRect.fromRectAndRadius(r, const Radius.circular(5.0)),
        Paint()..color = activeColor.withValues(alpha: 0.26),
      );
      canvas.drawRRect(
        RRect.fromRectAndRadius(r, const Radius.circular(5.0)),
        Paint()
          ..color = activeColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2,
      );
      // Equal-power crossfade edge diamond ticks at both comp slice boundaries.
      final dPaint = Paint()..color = activeColor;
      for (final edgeX in <double>[sx, sx + sw]) {
        final diamond =
            Path()
              ..moveTo(edgeX, 2.0)
              ..lineTo(edgeX + 3.0, 5.0)
              ..lineTo(edgeX, 8.0)
              ..lineTo(edgeX - 3.0, 5.0)
              ..close();
        canvas.drawPath(diamond, dPaint);
      }
    }

    if (previewStartBeat != null &&
        previewEndBeat != null &&
        previewEndBeat! > previewStartBeat!) {
      final px = (previewStartBeat! - scrollStartBeat) * pxPerBeat;
      final pw = math.max(
        2.0,
        (previewEndBeat! - previewStartBeat!) * pxPerBeat,
      );
      final pr = Rect.fromLTWH(px, 2.0, pw, math.max(4.0, size.height - 4.0));
      canvas.drawRect(pr, Paint()..color = activeColor.withValues(alpha: 0.18));
    }
  }

  static bool _peaksDiffer(List<double> a, List<double> b) {
    if (identical(a, b)) return false;
    if (a.length != b.length) return true;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return true;
    }
    return false;
  }

  @override
  bool shouldRepaint(covariant TimelineTakeLanePainter oldDelegate) =>
      oldDelegate.takeLeft != takeLeft ||
      oldDelegate.takeWidth != takeWidth ||
      oldDelegate.scrollStartBeat != scrollStartBeat ||
      oldDelegate.pxPerBeat != pxPerBeat ||
      oldDelegate.activeSegments.length != activeSegments.length ||
      oldDelegate.previewStartBeat != previewStartBeat ||
      oldDelegate.previewEndBeat != previewEndBeat ||
      _peaksDiffer(oldDelegate.peaks, peaks);
}

final class _ClipCrossfadeJunctionPainter extends CustomPainter {
  const _ClipCrossfadeJunctionPainter({
    required this.hasActiveCrossfade,
    required this.fadeWidthPx,
    required this.accentColor,
    required this.curveShape,
    required this.drawDiamondOnly,
  });

  final bool hasActiveCrossfade;
  final double fadeWidthPx;
  final Color accentColor;
  final AutomationCurveShape curveShape;
  final bool drawDiamondOnly;

  @override
  void paint(Canvas canvas, Size size) {
    final centerX = size.width * 0.5;
    const double topY = 2.0;
    final bottomY = size.height - 2.0;
    if (!drawDiamondOnly && hasActiveCrossfade) {
      final halfSpan = math.min(size.width * 0.48, math.max(6.0, fadeWidthPx));
      final leftX = centerX - halfSpan;
      final rightX = centerX + halfSpan;
      final fillRect = Rect.fromLTRB(leftX, topY, rightX, bottomY);
      canvas.drawRect(
        fillRect,
        Paint()..color = accentColor.withValues(alpha: 0.14),
      );
      final curvePaint =
          Paint()
            ..color = accentColor.withValues(alpha: 0.90)
            ..strokeWidth = 1.4
            ..style = PaintingStyle.stroke;
      final outPath = Path()..moveTo(leftX, topY);
      final inPath = Path()..moveTo(leftX, bottomY);
      if (curveShape == AutomationCurveShape.linear) {
        outPath.lineTo(rightX, bottomY);
        inPath.lineTo(rightX, topY);
      } else {
        outPath.quadraticBezierTo(centerX, topY, rightX, bottomY);
        inPath.quadraticBezierTo(centerX, topY, rightX, topY);
      }
      canvas.drawPath(outPath, curvePaint);
      canvas.drawPath(inPath, curvePaint);
      return;
    }
    if (!drawDiamondOnly) return;
    // Compact pill knob right at the top lip of the seam between adjacent clips.
    final handleBg =
        Paint()
          ..color = accentColor.withValues(
            alpha: hasActiveCrossfade ? 0.92 : 0.45,
          );
    final midY = size.height * 0.5;
    final diamond =
        Path()
          ..moveTo(centerX, midY - 4.0)
          ..lineTo(centerX + 4.0, midY)
          ..lineTo(centerX, midY + 4.0)
          ..lineTo(centerX - 4.0, midY)
          ..close();
    canvas.drawPath(diamond, handleBg);
  }

  @override
  bool shouldRepaint(covariant _ClipCrossfadeJunctionPainter oldDelegate) =>
      oldDelegate.hasActiveCrossfade != hasActiveCrossfade ||
      oldDelegate.fadeWidthPx != fadeWidthPx ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.curveShape != curveShape ||
      oldDelegate.drawDiamondOnly != drawDiamondOnly;
}
