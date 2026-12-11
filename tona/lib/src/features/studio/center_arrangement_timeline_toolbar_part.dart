part of 'center_arrangement_timeline.dart';

final class _TempoNodeDragPreview {
  int? nodeIdx;
  double startBeat = 0.0;
  double startBpm = 120.0;
  double currentBeat = 0.0;
  double currentBpm = 120.0;
  final ValueNotifier<int> tick = ValueNotifier<int>(0);
  void bump() => tick.value++;
}

final Expando<_TempoNodeDragPreview> _tempoDragPreviewByState =
    Expando<_TempoNodeDragPreview>('tempoNodeDragPreview');

extension _CenterArrangementTimelineTracksExt
    on CenterArrangementTimelineState {
  _TempoNodeDragPreview get _tempoDrag =>
      _tempoDragPreviewByState[this] ??= _TempoNodeDragPreview();

  List<TempoAutomationNode> _previewTempoNodes(
    List<TempoAutomationNode> baseNodes,
  ) {
    final idx = _tempoDrag.nodeIdx;
    if (idx == null || idx < 0 || idx >= baseNodes.length) return baseNodes;
    final out = List<TempoAutomationNode>.from(baseNodes);
    final orig = out[idx];
    out[idx] = TempoAutomationNode(
      beat: _tempoDrag.currentBeat,
      bpm: _tempoDrag.currentBpm,
      timeSignature: orig.timeSignature,
      isRamp: orig.isRamp,
    );
    return out;
  }

  bool get _isTimelineLightMode =>
      _effectiveTimelineTheme.mode == StudioThemeMode.abletonLight ||
      _effectiveTimelineTheme.background.computeLuminance() > 0.45;

  bool get _isCompactPhoneTimeline => MediaQuery.sizeOf(context).width < 600.0;
  bool get _effectiveShowOverviewMinimap =>
      _showOverviewMinimapOverride ?? true;
  bool get _effectiveShowMasterTempoLane =>
      _showMasterTempoLaneOverride ?? !_isCompactPhoneTimeline;

  void _applyInitialPhoneZoom() {
    if (!mounted || _didApplyCompactMobileZoom) return;
    _didApplyCompactMobileZoom = true;
    if (_isCompactPhoneTimeline &&
        widget.initialPxPerBeat == 28.0 &&
        (widget.controller.arranger.pxPerBeat - 28.0).abs() < 0.01) {
      widget.controller.arranger.setPxPerBeat(16.0);
    }
  }

  Widget _buildBarBeatAndCommentsRulerRow(
    List<SectionLens> sections,
    double currentBeat,
  ) {
    return Container(
      color: _effectiveTimelineTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          _buildRulerLeftColumn(),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints rulerConstraints) {
                final rulerW = math.max(rulerConstraints.maxWidth, 64.0);
                _lastViewportWidth = rulerW;
                return _buildRulerWithMeterMarkers(
                  sections: sections,
                  rulerW: rulerW,
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildRulerLeftColumn() {
    final timelineTheme = _effectiveTimelineTheme;
    final activePinId = widget.controller.activeOpenCommentPinId;
    final unresolvedPins =
        widget.controller.timelineCommentPins
            .where((TimelineCommentPinData p) => !p.isResolved)
            .toList();
    unresolvedPins.sort((TimelineCommentPinData a, TimelineCommentPinData b) {
      if (a.pinId == activePinId) return -1;
      if (b.pinId == activePinId) return 1;
      return 0;
    });
    final pins = unresolvedPins;
    final bpb = _beatsPerBar;
    final isLightMode = _isTimelineLightMode;
    return Container(
      width: _resolvedLeftColWidth - 8.0,
      height: 32.0,
      padding: const EdgeInsets.only(right: 6.0),
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Tooltip(
              message: 'Double-click to return playhead to bar 1.1',
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => widget.controller.seekToBeat(0.0),
                child: Container(
                  key: const Key('timeline_scrub_ruler_header_badge'),
                  width: 22.0,
                  height: 26.0,
                  padding: const EdgeInsets.symmetric(horizontal: 3.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  alignment: Alignment.center,
                  child: TonaSvgIcon(
                    TonaIcon.followPlayhead,
                    size: 12.0,
                    color: timelineTheme.secondaryText,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 2.0),
            Tooltip(
              message: 'Add Cue Marker at Playhead',
              child: InkWell(
                key: const Key('timeline_add_marker_header_btn'),
                onTap: () {
                  final beat = widget.controller.transport.playheadBeat;
                  widget.controller.upsertMarker(
                    beat,
                    'Cue ${(beat / bpb).floor() + 1}',
                  );
                },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  height: 26.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.flag,
                          size: 12.0,
                          color: timelineTheme.secondaryText,
                        ),
                        const SizedBox(width: 2.5),
                        Text(
                          '+Cue',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: timelineTheme.secondaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            ...pins.map((TimelineCommentPinData pin) {
              final displayAuthor =
                  (pin.authorName.length > 9 && pin.authorName.contains(' '))
                      ? pin.authorName.split(' ').first
                      : pin.authorName;
              final effectivePinColor =
                  (isLightMode && pin.color.computeLuminance() > 0.22)
                      ? Color.lerp(pin.color, const Color(0xFF0F172A), 0.58)!
                      : pin.color;
              return Padding(
                padding: const EdgeInsets.only(left: 2.0),
                child: TonaZeroLatencyTap.ink(
                  gestureKey: Key('timeline_comment_pin_${pin.pinId}'),
                  onTap:
                      () =>
                          widget.controller.toggleCommentPinPopover(pin.pinId),
                  onDoubleTap:
                      () => widget.controller.resolveCommentPin(pin.pinId),
                  borderRadius: BorderRadius.circular(5.0),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 64.0),
                    child: Container(
                      key: Key('timeline_comment_pin_badge_${pin.pinId}'),
                      height: 24.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      decoration: BoxDecoration(
                        color: pin.color.withValues(alpha: 0.18),
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: effectivePinColor.withValues(alpha: 0.55),
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.chatBubble,
                              size: 10.0,
                              color: effectivePinColor,
                            ),
                            const SizedBox(width: 2.0),
                            Flexible(
                              child: Text(
                                displayAuthor,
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
                                  color: effectivePinColor,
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
            }),
          ],
        ),
      ),
    );
  }

  Widget _buildMasterTempoAndPolyrhythmRow(double currentBeat) {
    final timelineTheme = _effectiveTimelineTheme;
    final nodes = widget.controller.masterTempoMap;
    final activeTimeSig =
        widget.controller.transport.timeSignature.isNotEmpty
            ? widget.controller.transport.timeSignature
            : (nodes.isNotEmpty ? nodes.first.timeSignature : '4/4');
    final isLightMode = _isTimelineLightMode;
    final hasTempoAutomation =
        nodes.length > 1 && (nodes.first.bpm - nodes.last.bpm).abs() >= 0.5;
    final tempoColor =
        hasTempoAutomation
            ? (isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber)
            : timelineTheme.secondaryText;
    return Container(
      key: const Key('timeline_master_tempo_lane'),
      height: 18.0,
      color: timelineTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      child: Row(
        children: <Widget>[
          SizedBox(
            width: _resolvedLeftColWidth - 8.0,
            child: Padding(
              padding: const EdgeInsets.only(right: 6.0),
              child: Row(
                children: <Widget>[
                  Tooltip(
                    message:
                        'Master Tempo Automation Lane (${widget.controller.transport.bpm.round()} BPM)',
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: () => widget.controller.setBpm(120.0),
                      child: Container(
                        key: const Key('timeline_master_tempo_badge'),
                        height: 16.0,
                        padding: const EdgeInsets.symmetric(horizontal: 4.0),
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
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              TonaSvgIcon(
                                TonaIcon.metronome,
                                size: 10.5,
                                color: tempoColor,
                              ),
                              const SizedBox(width: 3.5),
                              Text(
                                hasTempoAutomation
                                    ? '${nodes.first.bpm.round()}→${nodes.last.bpm.round()}'
                                    : 'Tempo',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight:
                                      hasTempoAutomation
                                          ? FontWeight.w700
                                          : FontWeight.w500,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: tempoColor,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const Spacer(),
                  Tooltip(
                    message: 'Cycle Time Signature ($activeTimeSig)',
                    child: TonaZeroLatencyTap.ink(
                      gestureKey: const Key('timeline_time_signature_pill'),
                      onTap: () {
                        const sigs = <String>[
                          '4/4',
                          '3/4',
                          '5/4',
                          '6/8',
                          '7/8',
                        ];
                        final nextSig =
                            sigs[(sigs.indexOf(activeTimeSig) + 1) %
                                sigs.length];
                        widget.controller.setTimeSignature(nextSig);
                      },
                      onDoubleTap:
                          () => widget.controller.setTimeSignature('4/4'),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        key: const Key('timeline_time_signature_badge'),
                        width: 28.0,
                        height: 16.0,
                        padding: const EdgeInsets.symmetric(horizontal: 3.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        alignment: Alignment.center,
                        child: Text(
                          activeTimeSig,
                          maxLines: 1,
                          softWrap: false,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: timelineTheme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
          Expanded(
            child: ValueListenableBuilder<int>(
              valueListenable: _tempoDrag.tick,
              builder: (BuildContext context, _, _) {
                final displayNodes = _previewTempoNodes(nodes);
                return LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints tempoBox) {
                    final laneW = math.max(tempoBox.maxWidth, 64.0);
                    final laneH = math.max(tempoBox.maxHeight, 12.0);
                    return Stack(
                      clipBehavior: Clip.hardEdge,
                      children: <Widget>[
                        Positioned.fill(
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onTapUp: (TapUpDetails details) {
                              final beat =
                                  scrollStartBeat +
                                  (details.localPosition.dx / pxPerBeat);
                              final clampedBeat = beat.clamp(
                                0.0,
                                totalTimelineBeats,
                              );
                              final (
                                minB,
                                maxB,
                              ) = MasterTempoLanePainter.resolveBpmBounds(
                                displayNodes,
                              );
                              final span = math.max(1.0, maxB - minB);
                              final normY = (1.0 -
                                      ((details.localPosition.dy - 2.0) /
                                          math.max(1.0, laneH - 4.0)))
                                  .clamp(0.0, 1.0);
                              final bpm = (minB + normY * span).clamp(
                                20.0,
                                300.0,
                              );
                              widget.controller.addOrUpdateTempoNode(
                                clampedBeat,
                                bpm,
                                timeSignature: activeTimeSig,
                              );
                            },
                            child: RepaintBoundary(
                              child: ListenableBuilder(
                                listenable: Listenable.merge(<Listenable>[
                                  widget
                                      .controller
                                      .transport
                                      .playheadBeatNotifier,
                                  widget.controller.telemetryNotifier,
                                ]),
                                builder:
                                    (BuildContext context, _) => CustomPaint(
                                      painter: MasterTempoLanePainter(
                                        nodes: displayNodes,
                                        currentBeat: _liveCurrentBeat,
                                        scrollStartBeat: scrollStartBeat,
                                        pxPerBeat: pxPerBeat,
                                        isLightMode: isLightMode,
                                      ),
                                    ),
                              ),
                            ),
                          ),
                        ),
                        for (int i = 0; i < displayNodes.length; i++)
                          _buildTempoAutomationNodeHandle(
                            nodeIdx: i,
                            node: displayNodes[i],
                            laneW: laneW,
                            laneH: laneH,
                            totalNodes: displayNodes.length,
                          ),
                      ],
                    );
                  },
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildTempoAutomationNodeHandle({
    required int nodeIdx,
    required TempoAutomationNode node,
    required double laneW,
    required double laneH,
    required int totalNodes,
  }) {
    final px = ((node.beat - scrollStartBeat) * pxPerBeat).clamp(
      -10.0,
      laneW + 10.0,
    );
    final (minB, maxB) = MasterTempoLanePainter.resolveBpmBounds(
      widget.controller.masterTempoMap,
    );
    final span = math.max(1.0, maxB - minB);
    final normBpm = ((node.bpm - minB) / span).clamp(0.0, 1.0);
    final py = ((1.0 - normBpm) * (laneH - 4.0) + 2.0).clamp(
      2.0,
      math.max(2.0, laneH - 2.0),
    );
    final activeAccent =
        node.isRamp
            ? (_isTimelineLightMode
                ? const Color(0xFFB45309)
                : AppConstants.accentAmber)
            : (_isTimelineLightMode
                ? const Color(0xFF0369A1)
                : AppConstants.accentCyan);
    return Positioned(
      left: (px - 12.0).clamp(0.0, math.max(0.0, laneW - 24.0)),
      top: (py - 12.0).clamp(0.0, math.max(0.0, laneH - 24.0)),
      width: 24.0,
      height: 24.0,
      child: Tooltip(
        message:
            '${node.bpm.toStringAsFixed(1)} BPM (${node.isRamp ? "#smooth ramp" : "#step"}) · Tap: toggle ramp · Double-tap: 120 BPM · Right-click: delete',
        child: MouseRegion(
          cursor: SystemMouseCursors.precise,
          child: TonaZeroLatencyTap(
            gestureKey: Key('tempo_map_node_$nodeIdx'),
            behavior: HitTestBehavior.opaque,
            onTap: () => widget.controller.toggleTempoNodeRampAtIndex(nodeIdx),
            onSecondaryTap:
                totalNodes > 1
                    ? () => widget.controller.deleteTempoNodeAtIndex(nodeIdx)
                    : null,
            onDoubleTap: () {
              widget.controller.updateTempoNodeAtIndex(
                nodeIdx,
                deltaBeats: 0.0,
                deltaBpm: 120.0 - node.bpm,
              );
            },
            onPanStart: (_) {
              _tempoDrag
                ..nodeIdx = nodeIdx
                ..startBeat = node.beat
                ..startBpm = node.bpm
                ..currentBeat = node.beat
                ..currentBpm = node.bpm
                ..bump();
            },
            onPanUpdate: (DragUpdateDetails details) {
              if (_tempoDrag.nodeIdx != nodeIdx) {
                _tempoDrag
                  ..nodeIdx = nodeIdx
                  ..startBeat = node.beat
                  ..startBpm = node.bpm
                  ..currentBeat = node.beat
                  ..currentBpm = node.bpm;
              }
              final nextBeat = math.max(
                0.0,
                _tempoDrag.currentBeat + details.delta.dx / pxPerBeat,
              );
              final nextBpm = (_tempoDrag.currentBpm +
                      (-details.delta.dy / math.max(1.0, laneH - 4.0)) * span)
                  .clamp(20.0, 300.0);
              _tempoDrag
                ..currentBeat = nextBeat
                ..currentBpm = nextBpm
                ..bump();
              // Coalesce onto drag end: visual preview during drag, 0 .tona commits until onPanEnd.
              if (nodeIdx == 0) {
                widget.controller.setBpmLive(nextBpm);
              }
            },
            onPanEnd: (_) {
              final dBeat = _tempoDrag.currentBeat - _tempoDrag.startBeat;
              final dBpm = _tempoDrag.currentBpm - _tempoDrag.startBpm;
              _tempoDrag
                ..nodeIdx = null
                ..bump();
              widget.controller.updateTempoNodeAtIndex(
                nodeIdx,
                deltaBeats: dBeat,
                deltaBpm: dBpm,
              );
            },
            onPanCancel: () {
              _tempoDrag
                ..nodeIdx = null
                ..bump();
            },
            child: Center(
              child: Container(
                width: 7.0,
                height: 7.0,
                decoration: BoxDecoration(
                  color: activeAccent,
                  shape: node.isRamp ? BoxShape.rectangle : BoxShape.circle,
                  borderRadius: node.isRamp ? BorderRadius.circular(1.5) : null,
                  border: Border.all(
                    color: _isTimelineLightMode ? Colors.white : Colors.black,
                    width: 0.8,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTopToolbarRow(double currentBeat) {
    final isCompactMobile = _isCompactPhoneTimeline;
    return Container(
      height: isCompactMobile ? 36.0 : 28.0,
      color: _effectiveTimelineTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      child: Row(
        children: <Widget>[
          _buildToolbarLeft(currentBeat),
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: _buildToolbarActions(),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildToolbarLeft(double currentBeat) {
    if (widget.showInPlaceMixerColumn) {
      return InPlaceArrangementMixer(
        tracks: widget.controller.arrangementTrackStrips,
        isVisible: true,
        headerOnly: true,
        width: _resolvedLeftColWidth - 8.0,
        masterVolumeDb: widget.controller.masterVolumeDb,
        onMasterVolumeChanged: widget.controller.setMasterVolumeDb,
        masterPeakL: widget.controller.telemetry.peakL,
        masterPeakR: widget.controller.telemetry.peakR,
        onVolumeChanged: widget.controller.updateTrackVolumeLive,
        onVolumeDragEnd: widget.controller.updateTrackVolume,
        onPanChanged: widget.controller.updateTrackPan,
        onToggleMute: widget.controller.toggleTrackMute,
        onToggleSolo: widget.controller.toggleTrackSolo,
        onToggleArm: widget.controller.toggleTrackArm,
        onOutputBusChanged: widget.controller.updateTrackOutputBus,
      );
    }
    final timelineTheme = _effectiveTimelineTheme;
    return SizedBox(
      width: _resolvedLeftColWidth - 8.0,
      child: Align(
        alignment: Alignment.centerLeft,
        child: TonaZeroLatencyTap.ink(
          onTap:
              () => zoomAtCursor(
                cursorPixelX: _lastViewportWidth / 2.0,
                scaleFactor: 1.5,
              ),
          onDoubleTap: () {
            widget.controller.arranger.setPxPerBeat(widget.initialPxPerBeat);
            widget.controller.arranger.scrollToBeat(0.0, userInitiated: true);
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('timeline_subdivision_badge'),
            width: 72.0,
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            alignment: Alignment.center,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.timeline,
                  size: 13.0,
                  color: timelineTheme.secondaryText,
                ),
                const SizedBox(width: 5.0),
                Flexible(
                  child: Text(
                    finestSubdivision.label,
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: timelineTheme.secondaryText,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildToolbarIconPill({
    required Key pillKey,
    required TonaIcon icon,
    required String tooltip,
    required StudioThemeData theme,
    required Color activeCyan,
    required VoidCallback onTap,
    bool isActive = false,
  }) {
    final isCompactMobile = _isCompactPhoneTimeline;
    final pillH = isCompactMobile ? 32.0 : 24.0;
    final minW = isCompactMobile ? 34.0 : 26.0;
    return Tooltip(
      message: tooltip,
      excludeFromSemantics: true,
      child: Semantics(
        button: true,
        label: tooltip,
        child: TonaZeroLatencyTap.ink(
          gestureKey: pillKey,
          onTap: onTap,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            height: pillH,
            constraints: BoxConstraints(minWidth: minW, minHeight: pillH),
            padding: EdgeInsets.symmetric(
              horizontal: isCompactMobile ? 8.0 : 7.0,
            ),
            decoration: BoxDecoration(
              color:
                  isActive
                      ? activeCyan.withValues(alpha: 0.16)
                      : Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: TonaSvgIcon(
                icon,
                size: isCompactMobile ? 14.0 : 12.0,
                color: isActive ? activeCyan : theme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildToolbarActions() {
    final timelineTheme = _effectiveTimelineTheme;
    final activeTrackId = widget.controller.selectedArrangementTrackId;
    final activeCurve =
        activeTrackId != null
            ? widget.controller.trackAutomationCurveShape(activeTrackId)
            : AutomationCurveShape.sCurve;
    final isRazor = widget.controller.activeEditTool == 'razor';
    final isWarpTool = widget.controller.activeEditTool == 'warp';
    final selectedStripId =
        activeTrackId ??
        widget.controller.selectedInstrumentId ??
        widget.controller.arrangementTrackStrips.firstOrNull?.trackId;
    final takesExpanded =
        selectedStripId != null &&
        widget.controller.isTrackTakeLanesExpanded(selectedStripId);
    final isLightMode =
        timelineTheme.mode == StudioThemeMode.abletonLight ||
        timelineTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final snapEnabled = widget.controller.magneticSnapEnabled;
    const double compactMobileWidth = 600.0;
    const double narrowTimelineToolbarWidth = 1180.0;
    final viewportWidth = MediaQuery.sizeOf(context).width;
    final isCompactMobile = viewportWidth < compactMobileWidth;
    final collapseSecondaryTools = viewportWidth < narrowTimelineToolbarWidth;
    return Row(
      children: <Widget>[
        if (!isCompactMobile) ...<Widget>[
          _buildToolbarIconPill(
            pillKey: const Key('timeline_magnetic_snap_btn'),
            icon: TonaIcon.magnet,
            tooltip: snapEnabled ? 'Snap to Grid: On' : 'Snap to Grid: Off',
            theme: timelineTheme,
            activeCyan: activeCyan,
            isActive: snapEnabled,
            onTap: widget.controller.toggleMagneticSnapMode,
          ),
          const SizedBox(width: 4.0),
        ],
        _buildToolbarIconPill(
          pillKey: const Key('timeline_split_clip_btn'),
          icon: TonaIcon.scissors,
          tooltip:
              'Razor Split Tool / Split Clip (${KeymapController.formatDisplayChord('Meta+KeyE')})',
          theme: timelineTheme,
          activeCyan: activeCyan,
          isActive: isRazor,
          onTap: () {
            if (isRazor) {
              widget.controller.selectEditTool('pointer');
              widget.controller.setHoverInfo('Pointer tool active');
              return;
            }
            final activeId = widget.controller.activeClipId;
            final activeClip =
                activeId != null
                    ? widget.controller.arranger.findClipBlock(activeId)
                    : null;
            final playhead = widget.controller.transport.playheadBeat;
            const minDur = ArrangerViewModel.minClipDurationBeats;
            final canSplitAtPlayhead =
                activeClip != null &&
                playhead >= activeClip.startBeat + minDur &&
                playhead <=
                    activeClip.startBeat + activeClip.durationBeats - minDur &&
                (playhead - activeClip.startBeat).abs() > 1e-4;
            if (canSplitAtPlayhead) {
              widget.controller.splitSelectedTrackClipInHalf();
            } else {
              widget.controller.selectEditTool('razor');
              widget.controller.setHoverInfo(
                'Razor tool active — click any clip to split',
              );
            }
          },
        ),
        const SizedBox(width: 4.0),
        _buildToolbarIconPill(
          pillKey: const Key('timeline_hzoom_minus_btn'),
          icon: TonaIcon.zoomOut,
          tooltip: 'Zoom Out Horizontally',
          theme: timelineTheme,
          activeCyan: activeCyan,
          onTap:
              () => zoomAtCursor(
                cursorPixelX: _lastViewportWidth / 2.0,
                scaleFactor: 0.8,
              ),
        ),
        const SizedBox(width: 2.0),
        _buildToolbarIconPill(
          pillKey: const Key('timeline_hzoom_plus_btn'),
          icon: TonaIcon.zoomIn,
          tooltip: 'Zoom In Horizontally (${pxPerBeat.round()} px/beat)',
          theme: timelineTheme,
          activeCyan: activeCyan,
          onTap:
              () => zoomAtCursor(
                cursorPixelX: _lastViewportWidth / 2.0,
                scaleFactor: 1.25,
              ),
        ),
        const SizedBox(width: 2.0),
        _buildToolbarIconPill(
          pillKey: const Key('timeline_hzoom_fit_btn'),
          icon: TonaIcon.fitScreen,
          tooltip: 'Fit Song / Selection (Z · Shift+Z Unzoom)',
          theme: timelineTheme,
          activeCyan: activeCyan,
          onTap: () {
            widget.controller.arranger.scrollToBeat(0.0);
            widget.controller.arranger.setPxPerBeat(
              (_lastViewportWidth / contentEndBeats).clamp(8.0, 256.0),
            );
          },
        ),
        if (!collapseSecondaryTools) ...<Widget>[
          const SizedBox(width: 2.0),
          _buildToolbarIconPill(
            pillKey: const Key('timeline_vzoom_fit_btn'),
            icon: TonaIcon.rowExpand,
            tooltip:
                'Optimize / Reset Track Heights (H · Alt+Scroll to Zoom Vertically)',
            theme: timelineTheme,
            activeCyan: activeCyan,
            isActive: (widget.controller.trackVerticalZoom - 1.0).abs() > 0.05,
            onTap: toggleOptimizeTrackHeights,
          ),
        ],
        const SizedBox(width: 4.0),
        PopupMenuButton<String>(
          key: const Key('timeline_tools_overflow_menu'),
          tooltip: 'Timeline Options',
          padding: EdgeInsets.zero,
          color: timelineTheme.card,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide(color: timelineTheme.divider, width: 0.8),
          ),
          onSelected: (String action) {
            switch (action) {
              case 'snap':
                widget.controller.toggleMagneticSnapMode();
              case 'warp':
                widget.controller.selectEditTool(
                  isWarpTool ? 'pointer' : 'warp',
                );
                widget.controller.setHoverInfo(
                  isWarpTool
                      ? 'Pointer tool active'
                      : 'Warp marker tool active (W)',
                );
              case 'take_lanes':
                if (selectedStripId != null && selectedStripId.isNotEmpty) {
                  widget.controller.toggleTrackTakeLanesExpanded(
                    selectedStripId,
                  );
                  final takes = widget.controller.takeLanesForTrack(
                    selectedStripId,
                  );
                  widget.controller.setHoverInfo(
                    takes.isEmpty
                        ? 'Take lanes ($selectedStripId): no recorded audio takes yet'
                        : (widget.controller.isTrackTakeLanesExpanded(
                              selectedStripId,
                            )
                            ? 'Expanded ${takes.length} take lanes on $selectedStripId'
                            : 'Collapsed take lanes on $selectedStripId'),
                  );
                }
              case 'curve':
                widget.controller.cycleActiveTrackAutomationCurveShape();
                final nextCurve =
                    activeTrackId != null
                        ? widget.controller.trackAutomationCurveShape(
                          activeTrackId,
                        )
                        : AutomationCurveShape.sCurve;
                widget.controller.setHoverInfo(
                  'Automation curve: ${nextCurve.label}',
                );
              case 'follow':
                toggleFollowPlayhead();
              case 'automation':
                widget.controller.toggleAutomationLanes();
              case 'marker':
                final beat = widget.controller.transport.playheadBeat;
                widget.controller.upsertMarker(
                  beat,
                  'Cue ${(beat / _beatsPerBar).floor() + 1}',
                );
              case 'tempo_lane':
                _showMasterTempoLaneOverride = !_effectiveShowMasterTempoLane;
              case 'minimap':
                _showOverviewMinimapOverride = !_effectiveShowOverviewMinimap;
              case 'vzoom_plus':
                zoomTrackHeightsVertically(1.25);
              case 'vzoom_minus':
                zoomTrackHeightsVertically(1.0 / 1.25);
              case 'vzoom_fit':
                toggleOptimizeTrackHeights();
              case 'fold_all':
                toggleFoldAllTracks();
            }
            _requestTimelineRebuild();
          },
          itemBuilder: (BuildContext _) {
            final itemStyle = TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 11.0,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: timelineTheme.primaryText,
            );
            PopupMenuItem<String> entry(String val, String text, {Key? key}) =>
                PopupMenuItem<String>(
                  key: key,
                  value: val,
                  height: 32.0,
                  child: Text(text, style: itemStyle),
                );
            return <PopupMenuEntry<String>>[
              if (isCompactMobile)
                entry(
                  'snap',
                  'Snap to Grid: ${snapEnabled ? 'On' : 'Off'}',
                  key: const Key('timeline_snap_overflow_item'),
                ),
              entry(
                'warp',
                'Warp Marker Tool: ${isWarpTool ? 'On' : 'Off'}  (W)',
                key: const Key('timeline_warp_overflow_item'),
              ),
              entry(
                'take_lanes',
                takesExpanded
                    ? 'Hide Track Take-Comping Lanes'
                    : 'Expand Track Take-Comping Lanes',
                key: const Key('timeline_take_lanes_overflow_item'),
              ),
              entry(
                'curve',
                'Automation Curve: ${activeCurve.label}',
                key: const Key('timeline_curve_overflow_item'),
              ),
              const PopupMenuDivider(height: 8.0),
              entry(
                'follow',
                'Follow Playhead: ${followPlayhead ? 'On' : 'Off'}',
                key: const Key('timeline_follow_playhead_btn'),
              ),
              entry(
                'automation',
                'Automation Lanes: ${widget.controller.automationLanesExpanded ? 'On' : 'Off'}',
              ),
              entry(
                'marker',
                'Add Marker at Playhead',
                key: const Key('timeline_add_marker_menu_item'),
              ),
              const PopupMenuDivider(height: 8.0),
              entry(
                'tempo_lane',
                'Tempo Lane: ${_effectiveShowMasterTempoLane ? 'Shown' : 'Hidden'}',
              ),
              entry(
                'minimap',
                'Overview Map: ${_effectiveShowOverviewMinimap ? 'Shown' : 'Hidden'}',
              ),
              const PopupMenuDivider(height: 8.0),
              entry(
                'vzoom_plus',
                'Taller Tracks  (Alt+Scroll Up)',
                key: const Key('timeline_vzoom_plus_btn'),
              ),
              entry(
                'vzoom_minus',
                'Compact Tracks  (Alt+Scroll Down)',
                key: const Key('timeline_vzoom_minus_btn'),
              ),
              entry(
                'vzoom_fit',
                'Optimize Track Heights  (H)',
                key: const Key('timeline_vzoom_optimize_menu_item'),
              ),
              entry(
                'fold_all',
                'Fold / Unfold All Tracks  (Alt+U)',
                key: const Key('timeline_fold_all_tracks_menu_item'),
              ),
            ];
          },
          child: Container(
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            alignment: Alignment.center,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                for (int i = 0; i < 3; i++)
                  Container(
                    width: 3.0,
                    height: 3.0,
                    margin: const EdgeInsets.symmetric(horizontal: 1.1),
                    decoration: BoxDecoration(
                      color:
                          (isWarpTool || takesExpanded)
                              ? activeCyan
                              : timelineTheme.secondaryText,
                      shape: BoxShape.circle,
                    ),
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}
