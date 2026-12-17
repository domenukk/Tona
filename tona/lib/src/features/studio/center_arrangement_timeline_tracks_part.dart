part of 'center_arrangement_timeline.dart';

extension _CenterArrangementTimelineTracksRowsExt
    on CenterArrangementTimelineState {
  Widget _buildUnifiedMixerAndTimelineRow({
    required ArrangementTrackStrip strip,
    required int index,
    required bool isSelected,
    required double currentBeat,
  }) {
    final isExpanded = widget.controller.isTrackAutomationSubLaneExpanded(
      strip.trackId,
    );
    final rowHeight = _computeTrackRowHeight(strip);
    final isDropTargetLane =
        _dropHoverActive && _dropHoverTrackId == strip.trackId;
    final dropAccent =
        _isTimelineLightMode
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;

    final focusedTrackPeers = widget.controller.trackPeerPresenceBadges
        .where((b) => b.selectedTrackId == strip.trackId)
        .toList(growable: false);

    final canonicalIndex = widget.controller.arrangementTrackStrips.indexWhere(
      (ArrangementTrackStrip s) => s.trackId == strip.trackId,
    );
    final effectiveStripIndex = canonicalIndex >= 0 ? canonicalIndex : index;
    final effectiveSelected =
        isSelected || widget.controller.isTrackMultiSelected(strip.trackId);
    final mainRow = Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        if (widget.showInPlaceMixerColumn)
          InPlaceTrackStripRowCell(
            track: strip,
            index: effectiveStripIndex,
            width: widget.inPlaceMixerWidth,
            height: rowHeight,
            showRightBorder: true,
            peerBadges: TrackHeaderPresenceBadges(
              trackId: strip.trackId,
              focusedPeers: focusedTrackPeers,
            ),
            onVolumeChanged: widget.controller.updateTrackVolumeLive,
            onVolumeDragEnd: widget.controller.updateTrackVolume,
            onPanChanged: widget.controller.updateTrackPan,
            onToggleMute: widget.controller.toggleTrackMute,
            onToggleSolo: widget.controller.toggleTrackSolo,
            onToggleArm: widget.controller.toggleTrackArm,
            onOutputBusChanged: widget.controller.updateTrackOutputBus,
            onSelectTrack: widget.controller.selectTrackByIndex,
          ),
        Expanded(
          child: GestureDetector(
            key: Key('timeline_track_lane_${strip.trackId}'),
            behavior: HitTestBehavior.opaque,
            onTap: () {
              if (mounted) _selectCanonicalTrackStrip(strip, index);
            },
            child: Container(
              height: rowHeight,
              decoration: BoxDecoration(
                color:
                    isDropTargetLane
                        ? dropAccent.withValues(alpha: 0.14)
                        : (effectiveSelected
                            ? _effectiveTimelineTheme.interactiveSurface
                            : (index.isEven
                                ? _effectiveTimelineTheme.background
                                : _effectiveTimelineTheme.surface)),
                border:
                    isDropTargetLane
                        ? Border.all(
                          color: dropAccent.withValues(alpha: 0.72),
                          width: 0.8,
                        )
                        : null,
              ),
              padding: const EdgeInsets.symmetric(
                horizontal: 8.0,
                vertical: 3.0,
              ),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  if (!widget.useTrackHeaderColumn &&
                      !widget.showInPlaceMixerColumn &&
                      widget.showIntegratedTrackHeaders)
                    TimelineIntegratedTrackHeader(
                      strip: strip,
                      index: index,
                      isSelected: effectiveSelected,
                      isExpanded: isExpanded,
                      controller: widget.controller,
                      focusedPeers: focusedTrackPeers,
                      headerWidth: _resolvedLeftColWidth,
                      wrapWithErgonomicsShell: true,
                      rowHeight: rowHeight,
                      onDispatchIntent: widget.controller.postIntent,
                      onToggleMute:
                          () =>
                              widget.controller.toggleTrackMute(strip.trackId),
                      onToggleSolo:
                          () =>
                              widget.controller.toggleTrackSolo(strip.trackId),
                      onToggleArm:
                          () => widget.controller.toggleTrackArm(strip.trackId),
                      onBounceInPlace:
                          () => widget.controller.bounceTrackInPlace(
                            strip.trackId,
                          ),
                      onToggleAutomation:
                          () => widget.controller.toggleTrackAutomationSubLane(
                            strip.trackId,
                          ),
                    ),
                  Expanded(
                    child: LayoutBuilder(
                      builder: (
                        BuildContext context,
                        BoxConstraints constraints,
                      ) {
                        final viewportW = math.max(constraints.maxWidth, 64.0);
                        _lastViewportWidth = viewportW;
                        return _buildTrackLaneStack(
                          strip: strip,
                          index: index,
                          viewportW: viewportW,
                          currentBeat: currentBeat,
                          isExpanded: isExpanded,
                          rowHeight: rowHeight,
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
    final isTakesExpanded = widget.controller.isTrackTakeLanesExpanded(
      strip.trackId,
    );
    if (isExpanded || isTakesExpanded) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          mainRow,
          if (isExpanded)
            _buildExpandedTrackInlineAutomationSubRow(
              strip: strip,
              currentBeat: currentBeat,
            ),
          if (isTakesExpanded)
            _buildExpandedTrackTakeCompLanesRow(strip: strip),
        ],
      );
    }
    return mainRow;
  }

  void _createClipOnEmptyLaneAtDx(ArrangementTrackStrip strip, double localDx) {
    final safePpb = pxPerBeat > 0.0 ? pxPerBeat : 28.0;
    final rawBeat = math.max(0.0, scrollStartBeat + (localDx / safePpb));
    final existingOnTrack = widget.controller.clipsForTrack(strip.trackId);
    for (final existing in existingOnTrack) {
      final existingEnd = existing.startBeat + existing.lengthBeats;
      if (rawBeat >= existing.startBeat && rawBeat < existingEnd) {
        widget.controller.selectArrangementClip(
          existing.clipId,
          trackId: strip.trackId,
        );
        return;
      }
    }
    if (_isFolderOrBusStrip(strip)) return;
    final meterSpan = resolveMeterBarSpanAtBeat(
      beat: rawBeat,
      baseTimeSignature: widget.controller.transport.timeSignature,
      meterChanges: widget.controller.songMeterChanges,
    );
    final barStartBeat = meterSpan.startBeat;
    final barLenBeats =
        meterSpan.beatsPerBar > 0.0 ? meterSpan.beatsPerBar : 4.0;
    final snapOn =
        widget.controller.magneticSnapEnabled &&
        !HardwareKeyboard.instance.isShiftPressed;
    final gridStep = widget.controller.arranger.effectiveSnapGridBeats(
      magneticSnapEnabled: snapOn,
    );
    double targetStart =
        snapOn
            ? widget.controller.arranger.snapBeatToGrid(
              rawBeat,
              magneticSnapEnabled: true,
            )
            : rawBeat;
    if (snapOn) {
      for (final existing in existingOnTrack) {
        final existingEnd = existing.startBeat + existing.lengthBeats;
        if (existing.startBeat <= targetStart && existingEnd > targetStart) {
          final step = gridStep > 0.0 ? gridStep : 1.0;
          targetStart = (existingEnd / step).ceil() * step;
        }
      }
    }
    double maxAvailLen =
        (targetStart > barStartBeat && targetStart < barStartBeat + barLenBeats)
            ? (barStartBeat + barLenBeats - targetStart)
            : barLenBeats;
    for (final existing in existingOnTrack) {
      if (existing.startBeat > targetStart) {
        maxAvailLen = math.min(maxAvailLen, existing.startBeat - targetStart);
      }
    }
    final clipLen = math.max(0.25, maxAvailLen);
    widget.controller.createEmptyLaneClip(
      trackId: strip.trackId,
      startBeat: targetStart,
      durationBeats: clipLen,
    );
  }

  Widget _buildTrackLaneStack({
    required ArrangementTrackStrip strip,
    required int index,
    required double viewportW,
    required double currentBeat,
    required bool isExpanded,
    required double rowHeight,
  }) {
    final clips = widget.controller.clipsForTrack(strip.trackId);
    final isFolderBus = widget.controller.isFolderBusTrack(strip.trackId);
    final isFolderCollapsed =
        isFolderBus && widget.controller.isFolderBusCollapsed(strip.trackId);
    final folderSummarySpans =
        (isFolderBus && clips.isEmpty)
            ? widget.controller.folderSummaryBeatSpansForBus(strip.trackId)
            : const <FolderSummaryBeatSpan>[];
    final dragGhost = widget.controller.arranger.crossTrackDragPreviewFor(
      strip.trackId,
    );
    final trackPins = widget.controller.timelineCommentPins
        .where(
          (TimelineCommentPinData p) =>
              !p.isResolved && p.trackId == strip.trackId,
        )
        .toList(growable: false);

    return Stack(
      clipBehavior: Clip.hardEdge,
      children: <Widget>[
        Positioned.fill(
          child: Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown:
                (PointerDownEvent ev) =>
                    _recordEmptyLanePointerDown(ev.position),
            child: TonaZeroLatencyTap.gesture(
              key: Key('timeline_empty_lane_grid_${strip.trackId}'),
              behavior: HitTestBehavior.opaque,
              onTapDown:
                  (TapDownDetails details) =>
                      _lastEmptyLaneTapLocalDx = details.localPosition.dx,
              onTap: () {
                _selectCanonicalTrackStrip(strip, index);
                if (!HardwareKeyboard.instance.isShiftPressed &&
                    widget.controller.activeEditTool != 'pencil') {
                  widget.controller.clearArrangementClipSelection();
                }
                if (widget.controller.activeEditTool == 'pencil') {
                  _createClipOnEmptyLaneAtDx(strip, _lastEmptyLaneTapLocalDx);
                }
              },
              onDoubleTap:
                  () => _createClipOnEmptyLaneAtDx(
                    strip,
                    _lastEmptyLaneTapLocalDx,
                  ),
              onPanStart:
                  (DragStartDetails d) =>
                      _startMarqueeDragAtGlobal(d.globalPosition),
              onPanUpdate:
                  (DragUpdateDetails d) =>
                      _updateMarqueeDragAtGlobal(d.globalPosition),
              onPanEnd: (_) => _endMarqueeDrag(),
              onPanCancel: _endMarqueeDrag,
              child: CustomPaint(
                key: Key(
                  'timeline_grid_subdivision_${finestSubdivision.keySuffix}',
                ),
                painter: TimelineGridPainter(
                  scrollStartBeat: scrollStartBeat,
                  pxPerBeat: pxPerBeat,
                  totalBeats: totalTimelineBeats,
                  finestSubdivision: finestSubdivision,
                  beatsPerBar: _beatsPerBar,
                  isLightMode: _isTimelineLightMode,
                ),
              ),
            ),
          ),
        ),
        ...trackPins.map((TimelineCommentPinData pin) {
          final effectivePinColor =
              (_isTimelineLightMode && pin.color.computeLuminance() > 0.22)
                  ? Color.lerp(pin.color, const Color(0xFF0F172A), 0.58)!
                  : pin.color;
          return Positioned(
            left: (pin.startBeat - scrollStartBeat) * pxPerBeat,
            width: math.max(2.0, (pin.endBeat - pin.startBeat) * pxPerBeat),
            top: 1.0,
            bottom: 1.0,
            child: Container(
              key: Key('timeline_track_pin_region_${pin.pinId}'),
              decoration: BoxDecoration(
                color: effectivePinColor.withValues(
                  alpha: _isTimelineLightMode ? 0.14 : 0.09,
                ),
                border: Border.symmetric(
                  vertical: BorderSide(
                    color: effectivePinColor.withValues(alpha: 0.55),
                    width: 0.8,
                  ),
                ),
              ),
            ),
          );
        }),
        if (folderSummarySpans.isNotEmpty)
          for (int sIdx = 0; sIdx < folderSummarySpans.length; sIdx++)
            Positioned(
              left:
                  (folderSummarySpans[sIdx].startBeat - scrollStartBeat) *
                  pxPerBeat,
              width: math.max(
                6.0,
                folderSummarySpans[sIdx].lengthBeats * pxPerBeat,
              ),
              top: isFolderCollapsed ? 4.0 : 5.0,
              height:
                  isFolderCollapsed
                      ? math.max(12.0, rowHeight - (isExpanded ? 22.0 : 10.0))
                      : 8.0,
              child: IgnorePointer(
                child: DecoratedBox(
                  key: Key('folder_summary_bar_${strip.trackId}_$sIdx'),
                  decoration: BoxDecoration(
                    color: strip.color.withValues(
                      alpha:
                          isFolderCollapsed
                              ? (_isTimelineLightMode ? 0.30 : 0.26)
                              : (_isTimelineLightMode ? 0.18 : 0.15),
                    ),
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                ),
              ),
            ),
        for (final (int clipIdx, ArrangementClipBlock clip)
            in <ArrangementClipBlock>[
              ...clips.where(
                (ArrangementClipBlock c) =>
                    c.clipId != widget.controller.activeClipId,
              ),
              ...clips.where(
                (ArrangementClipBlock c) =>
                    c.clipId == widget.controller.activeClipId,
              ),
            ].indexed)
          Positioned(
            key: ValueKey<String>(
              clips
                          .where(
                            (ArrangementClipBlock c) => c.clipId == clip.clipId,
                          )
                          .length >
                      1
                  ? 'positioned_clip_${clip.clipId}${clipIdx == 0 ? '' : '_$clipIdx'}'
                  : 'positioned_clip_${clip.clipId}',
            ),
            left: (clip.startBeat - scrollStartBeat) * pxPerBeat,
            width: math.max(4.0, clip.lengthBeats * pxPerBeat),
            top: 1.0,
            bottom: isExpanded ? 15.0 : 1.0,
            child: _wrapClipCardForMultiSelect(
              strip: strip,
              clip: clip,
              child: RepaintBoundary(
                child: InteractiveArrangementClipCard(
                  controller: widget.controller,
                  strip: strip,
                  clip: clip,
                  timelineTotalWidth: totalTimelineBeats * pxPerBeat,
                  totalTimelineBeats: totalTimelineBeats,
                  trackRowHeight: rowHeight,
                  visibleWidth: (viewportW -
                          math.max(
                            0.0,
                            (clip.startBeat - scrollStartBeat) * pxPerBeat,
                          ))
                      .clamp(4.0, math.max(4.0, clip.lengthBeats * pxPerBeat)),
                ),
              ),
            ),
          ),
        if (dragGhost != null)
          Positioned(
            key: ValueKey<String>('clip_drag_ghost_${dragGhost.clipId}'),
            left: (dragGhost.startBeat - scrollStartBeat) * pxPerBeat,
            width: math.max(4.0, dragGhost.lengthBeats * pxPerBeat),
            top: 1.0,
            bottom: isExpanded ? 15.0 : 1.0,
            child: IgnorePointer(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: strip.color.withValues(alpha: 0.18),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: strip.color, width: 0.8),
                ),
              ),
            ),
          ),
        ..._buildAdjacentClipCrossfadeOverlays(
          strip: strip,
          clips: clips,
          rowHeight: rowHeight,
          isExpanded: isExpanded,
        ),
        if (isExpanded && clips.isNotEmpty)
          Positioned(
            left: 0.0,
            right: 0.0,
            bottom: 0.0,
            height: 14.0,
            child: _buildAutomationSubLaneFooter(strip, clips.first),
          ),
        if (_dropHoverActive &&
            _dropHoverBeat != null &&
            (_dropHoverTrackId == strip.trackId || _dropHoverIsEmptyLane))
          _buildDropPlayheadOverlay(
            strip: strip,
            viewportW: viewportW,
            showBadge: _dropHoverTrackId == strip.trackId,
          ),
        Positioned.fill(
          child: IgnorePointer(
            child: RepaintBoundary(
              child: CustomPaint(
                painter: TimelinePlayheadPainter(
                  playheadX: (currentBeat - scrollStartBeat) * pxPerBeat,
                  resolvePlayheadX:
                      () => (_liveCurrentBeat - scrollStartBeat) * pxPerBeat,
                  repaint: Listenable.merge(<Listenable>[
                    widget.controller.transport.playheadBeatNotifier,
                    widget.controller.telemetryNotifier,
                  ]),
                  viewportWidth: viewportW,
                  color:
                      _isTimelineLightMode
                          ? const Color(0xFF0369A1)
                          : AppConstants.accentCyan,
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildAutomationSubLaneFooter(
    ArrangementTrackStrip strip,
    ArrangementClipBlock firstClip,
  ) {
    final cutHz =
        widget.controller.cutoffLensForTrack(strip.trackId)?.frequencyHzValue;
    final cutLabel =
        cutHz != null
            ? (cutHz >= 1000.0
                ? 'Cutoff ${(cutHz / 1000.0).toStringAsFixed(1)} kHz'
                : 'Cutoff ${cutHz.round()} Hz')
            : 'Cutoff';
    final bpb = _beatsPerBar;
    final effectiveLoopBeats =
        (bpb != 4.0 && (firstClip.loopLengthBeats - 16.0).abs() < 0.01)
            ? 4.0 * bpb
            : firstClip.loopLengthBeats;
    final loopLabel =
        (effectiveLoopBeats - effectiveLoopBeats.roundToDouble()).abs() < 0.05
            ? '${effectiveLoopBeats.round()}b'
            : '${effectiveLoopBeats.toStringAsFixed(1)}b';
    final curveLabel =
        widget.controller.trackAutomationCurveShape(strip.trackId).label;
    return Align(
      alignment: Alignment.centerLeft,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap:
            () => widget.controller.toggleTrackAutomationSubLane(strip.trackId),
        child: Container(
          key: Key('timeline_automation_sublane_footer_badge_${strip.trackId}'),
          height: 14.0,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              '$cutLabel · $curveLabel · $loopLabel',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: _effectiveTimelineTheme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildDropPlayheadOverlay({
    required ArrangementTrackStrip strip,
    required double viewportW,
    required bool showBadge,
  }) {
    final beat = _dropHoverBeat ?? 0.0;
    final bpb = _beatsPerBar > 0.0 ? _beatsPerBar : 4.0;
    final x = ((beat - scrollStartBeat) * pxPerBeat).clamp(
      0.0,
      viewportW - 2.0,
    );
    final accent =
        _isTimelineLightMode
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;
    final bar = (beat / bpb).floor() + 1;
    final beatInBar = (beat % bpb).floor() + 1;
    final badgeText =
        _dropHoverFileCount > 1
            ? '$bar.$beatInBar · $_dropHoverFileCount stems'
            : '$bar.$beatInBar';
    return Positioned(
      left: x,
      top: 0.0,
      bottom: 0.0,
      child: IgnorePointer(
        child: Row(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Container(
              key: Key('timeline_drop_playhead_guide_${strip.trackId}'),
              width: 1.8,
              color: accent,
            ),
            if (showBadge)
              Container(
                key: const Key('timeline_drop_playhead_badge'),
                margin: const EdgeInsets.only(left: 3.0, top: 2.0),
                padding: const EdgeInsets.symmetric(
                  horizontal: 5.0,
                  vertical: 1.5,
                ),
                decoration: BoxDecoration(
                  color: _effectiveTimelineTheme.surface.withValues(
                    alpha: 0.94,
                  ),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: accent, width: 0.8),
                ),
                child: Text(
                  badgeText,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: accent,
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _buildAddTrackFooterRow() {
    final accent =
        _isTimelineLightMode
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;
    final showEmptyDropZone = _dropHoverActive && _dropHoverIsEmptyLane;
    return Container(
      key:
          showEmptyDropZone
              ? const Key('timeline_drop_new_audio_track_zone')
              : null,
      height: 36.0,
      decoration:
          showEmptyDropZone
              ? BoxDecoration(
                color: accent.withValues(alpha: 0.12),
                border: Border.all(
                  color: accent.withValues(alpha: 0.72),
                  width: 0.8,
                ),
              )
              : null,
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
      child: Row(
        children: <Widget>[
          SizedBox(
            width: _resolvedLeftColWidth - 8.0,
            child: AddTrackButton(
              onDispatchIntent: widget.controller.postIntent,
              controller: widget.controller,
            ),
          ),
          if (showEmptyDropZone) ...<Widget>[
            const SizedBox(width: 8.0),
            Text(
              _dropHoverFileCount > 1
                  ? 'Drop $_dropHoverFileCount audio files to create Audio() tracks'
                  : 'Drop audio file to create Audio() track',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                fontWeight: FontWeight.w600,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: accent,
              ),
            ),
          ],
        ],
      ),
    );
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
}
