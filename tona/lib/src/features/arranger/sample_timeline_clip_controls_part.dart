part of 'sample_timeline_clip_view.dart';

extension _SampleTimelineClipViewControlsPart on _SampleTimelineClipViewState {
  bool get _isLightMode =>
      _studioTheme.mode == StudioThemeMode.abletonLight ||
      _studioTheme.background.computeLuminance() > 0.45;
  Color get _activeAmber =>
      _isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
  Color get _activeCyan =>
      _isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
  Color get _activeLavender =>
      _isLightMode ? const Color(0xFF5B21B6) : AppConstants.accentLavender;
  Color get _activeTeal =>
      _isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
  Color get _activeRose =>
      _isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose;

  void _resetClipGain(TimelineAudioClipData clip) {
    _refreshClipViewState(() => _localGainDb = 0.0);
    widget.onClipGainChanged?.call(0.0);
    widget.controller?.updateTimelineClipFadesAndGain(
      clip: clip,
      gainDb: 0.0,
      fadeInBeats: _localFadeInBeats,
      fadeOutBeats: _localFadeOutBeats,
    );
  }

  void _resetClipAllEdits(TimelineAudioClipData clip) {
    _refreshClipViewState(() {
      _localGainDb = 0.0;
      _localFadeInBeats = 0.0;
      _localFadeOutBeats = 0.0;
      _localOffsetFrames = 0;
    });
    widget.onClipGainChanged?.call(0.0);
    widget.onClipFadesChanged?.call(0.0, 0.0);
    widget.onClipSlipped?.call(0);
    widget.controller?.updateTimelineClipFadesAndGain(
      clip: clip,
      gainDb: 0.0,
      fadeInBeats: 0.0,
      fadeOutBeats: 0.0,
    );
    widget.controller?.slipTimelineClipOffset(
      clip: clip,
      newSampleOffsetFrames: 0,
    );
  }

  Widget _buildClipHeader(
    TimelineAudioClipData clip,
    WaveformMipmapLevel mipmapLevel,
    AdaptiveGridSpec gridSpec,
  ) {
    return Positioned(
      top: 2,
      left: 14,
      right: 14,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _resetClipAllEdits(clip),
              child: Container(
                key: Key('sample_timeline_clip_name_badge_${clip.clipId}'),
                height: 18.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.5),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    clip.name,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color:
                          clip.isMuted
                              ? _studioTheme.mutedText
                              : _studioTheme.primaryText,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 4),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _resetClipAllEdits(clip),
              child: _buildClipHeaderPill(
                key: Key('sample_timeline_clip_warp_badge_${clip.clipId}'),
                label: clip.warpMode.label,
                textColor: _activeAmber,
                borderColor: _activeAmber.withValues(alpha: 0.45),
              ),
            ),
            const SizedBox(width: 4),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _resetClipAllEdits(clip),
              child: _buildClipHeaderPill(
                key: Key('clip_mipmap_badge_${clip.clipId}'),
                label: mipmapLevel.ratioLabel,
                textColor: _activeCyan,
                borderColor: _activeCyan.withValues(alpha: 0.35),
              ),
            ),
            const SizedBox(width: 4),
            _buildClipHeaderPill(
              key: const Key('timeline_triplet_grid_toggle'),
              label: gridSpec.subdivisionLabel,
              textColor:
                  _tripletGrid ? _activeLavender : _studioTheme.secondaryText,
              borderColor:
                  _tripletGrid
                      ? _activeLavender.withValues(alpha: 0.55)
                      : _studioTheme.divider,
              bgColor:
                  _tripletGrid
                      ? _activeLavender.withValues(alpha: 0.18)
                      : _studioTheme.interactiveSurface,
              onTap: () {
                final next = !_tripletGrid;
                _refreshClipViewState(() => _tripletGrid = next);
              },
              onDoubleTap: () {
                _refreshClipViewState(() => _tripletGrid = false);
              },
            ),
            const SizedBox(width: 4),
            if (_localGainDb != 0.0)
              Padding(
                padding: const EdgeInsets.only(right: 4),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => _resetClipGain(clip),
                  child: _buildClipHeaderPill(
                    key: Key('clip_gain_readout_badge_${clip.clipId}'),
                    label:
                        '${_localGainDb >= 0 ? "+" : ""}${_localGainDb.toStringAsFixed(1)}dB',
                    textColor: _activeTeal,
                    borderColor: _activeTeal.withValues(alpha: 0.45),
                  ),
                ),
              ),
            GestureDetector(
              key: Key('clip_gain_slider_${clip.clipId}'),
              onDoubleTap: () => _resetClipGain(clip),
              onVerticalDragUpdate: (DragUpdateDetails details) {
                final nextDb = (_localGainDb - details.delta.dy * 0.25).clamp(
                  -24.0,
                  12.0,
                );
                _refreshClipViewState(() => _localGainDb = nextDb);
                widget.onClipGainChanged?.call(nextDb);
                widget.controller?.updateTimelineClipFadesAndGain(
                  clip: clip,
                  gainDb: nextDb,
                  fadeInBeats: _localFadeInBeats,
                  fadeOutBeats: _localFadeOutBeats,
                );
              },
              child: _buildClipHeaderPill(
                label: 'Gain',
                textColor:
                    _localGainDb.abs() >= 0.05
                        ? _activeTeal
                        : _studioTheme.secondaryText,
                borderColor:
                    _localGainDb.abs() >= 0.05
                        ? _activeTeal.withValues(alpha: 0.45)
                        : Colors.transparent,
                isInteractive: true,
              ),
            ),
            const SizedBox(width: 4),
            _buildClipHeaderPill(
              key: Key('clip_takes_toggle_${clip.clipId}'),
              label: 'Takes',
              textColor:
                  _showTakeLanes ? _activeCyan : _studioTheme.secondaryText,
              borderColor:
                  _showTakeLanes
                      ? _activeCyan.withValues(alpha: 0.55)
                      : Colors.transparent,
              bgColor:
                  _showTakeLanes
                      ? _activeCyan.withValues(alpha: 0.16)
                      : _studioTheme.interactiveSurface,
              onTap: () {
                final next = !_showTakeLanes;
                _refreshClipViewState(() => _showTakeLanes = next);
              },
              onDoubleTap: () {
                _refreshClipViewState(() => _showTakeLanes = false);
              },
            ),
            const SizedBox(width: 4),
            _buildClipHeaderPill(
              key: const Key('timeline_automation_lane_toggle'),
              label: 'Auto (A)',
              textColor:
                  _showAutomationLane
                      ? _activeAmber
                      : _studioTheme.secondaryText,
              borderColor:
                  _showAutomationLane
                      ? _activeAmber.withValues(alpha: 0.55)
                      : Colors.transparent,
              bgColor:
                  _showAutomationLane
                      ? _activeAmber.withValues(alpha: 0.16)
                      : _studioTheme.interactiveSurface,
              onTap: () {
                final next = !_showAutomationLane;
                _refreshClipViewState(() => _showAutomationLane = next);
              },
              onDoubleTap: () {
                _refreshClipViewState(() => _showAutomationLane = false);
              },
            ),
            const SizedBox(width: 4),
            _buildClipHeaderPill(
              key: const Key('timeline_macro_rack_toggle'),
              label: 'Macros',
              textColor:
                  _showMacroRack ? _activeLavender : _studioTheme.secondaryText,
              borderColor:
                  _showMacroRack
                      ? _activeLavender.withValues(alpha: 0.55)
                      : Colors.transparent,
              bgColor:
                  _showMacroRack
                      ? _activeLavender.withValues(alpha: 0.16)
                      : _studioTheme.interactiveSurface,
              onTap: () {
                final next = !_showMacroRack;
                _refreshClipViewState(() => _showMacroRack = next);
              },
              onDoubleTap: () {
                _refreshClipViewState(() => _showMacroRack = false);
              },
            ),
          ],
        ),
      ),
    );
  }

  List<Widget> _buildWarpMarkerWidgets(
    TimelineAudioClipData clip,
    double clipWidth,
  ) {
    return clip.warpMarkers
        .where((TimelineWarpMarker marker) {
          final markerX =
              (marker.timelineBeat - clip.startBeat) * widget.pixelsPerBeat;
          return markerX >= 0 && markerX <= clipWidth;
        })
        .map((TimelineWarpMarker marker) {
          final markerX =
              (marker.timelineBeat - clip.startBeat) * widget.pixelsPerBeat;
          final isFixed = marker.isFixedPin;
          final markerColor = isFixed ? _activeAmber : _activeCyan;

          return Positioned(
            left: markerX - 4,
            bottom: 2,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => widget.onWarpMarkerMoved(marker.id, marker.sourceBeat),
              onHorizontalDragUpdate: (DragUpdateDetails details) {
                final newBeat =
                    marker.timelineBeat +
                    details.delta.dx / widget.pixelsPerBeat;
                widget.onWarpMarkerMoved(marker.id, newBeat);
              },
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Container(
                    key: Key('clip_warp_marker_badge_${marker.id}'),
                    width: 14.0,
                    height: 14.0,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: _studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: markerColor, width: 0.8),
                    ),
                    child: TonaSvgIcon(
                      isFixed ? TonaIcon.userPin : TonaIcon.flag,
                      size: 9,
                      color: markerColor,
                    ),
                  ),
                  Container(width: 0.8, height: 8, color: markerColor),
                ],
              ),
            ),
          );
        })
        .toList();
  }

  Widget _buildTrimAndFadeHandles(TimelineAudioClipData clip) {
    return Stack(
      children: <Widget>[
        Positioned(
          left: 0,
          top: 0,
          width: 12,
          height: 12,
          child: GestureDetector(
            key: Key('clip_fade_in_handle_${clip.clipId}'),
            onDoubleTap: () {
              _refreshClipViewState(() => _localFadeInBeats = 0.0);
              widget.onClipFadesChanged?.call(
                _localFadeInBeats,
                _localFadeOutBeats,
              );
              widget.controller?.updateTimelineClipFadesAndGain(
                clip: clip,
                gainDb: _localGainDb,
                fadeInBeats: _localFadeInBeats,
                fadeOutBeats: _localFadeOutBeats,
              );
            },
            onHorizontalDragUpdate: (DragUpdateDetails details) {
              final deltaBeats = details.delta.dx / widget.pixelsPerBeat;
              final nextIn = (_localFadeInBeats + deltaBeats).clamp(
                0.0,
                clip.lengthBeats * 0.45,
              );
              _refreshClipViewState(() => _localFadeInBeats = nextIn);
              widget.onClipFadesChanged?.call(
                _localFadeInBeats,
                _localFadeOutBeats,
              );
              widget.controller?.updateTimelineClipFadesAndGain(
                clip: clip,
                gainDb: _localGainDb,
                fadeInBeats: _localFadeInBeats,
                fadeOutBeats: _localFadeOutBeats,
              );
            },
            child: Container(
              decoration: BoxDecoration(
                color: _activeCyan.withValues(alpha: 0.4),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: _activeCyan, width: 0.8),
              ),
            ),
          ),
        ),
        Positioned(
          right: 0,
          top: 0,
          width: 12,
          height: 12,
          child: GestureDetector(
            key: Key('clip_fade_out_handle_${clip.clipId}'),
            onDoubleTap: () {
              _refreshClipViewState(() => _localFadeOutBeats = 0.0);
              widget.onClipFadesChanged?.call(
                _localFadeInBeats,
                _localFadeOutBeats,
              );
              widget.controller?.updateTimelineClipFadesAndGain(
                clip: clip,
                gainDb: _localGainDb,
                fadeInBeats: _localFadeInBeats,
                fadeOutBeats: _localFadeOutBeats,
              );
            },
            onHorizontalDragUpdate: (DragUpdateDetails details) {
              final deltaBeats = -details.delta.dx / widget.pixelsPerBeat;
              final nextOut = (_localFadeOutBeats + deltaBeats).clamp(
                0.0,
                clip.lengthBeats * 0.45,
              );
              _refreshClipViewState(() => _localFadeOutBeats = nextOut);
              widget.onClipFadesChanged?.call(
                _localFadeInBeats,
                _localFadeOutBeats,
              );
              widget.controller?.updateTimelineClipFadesAndGain(
                clip: clip,
                gainDb: _localGainDb,
                fadeInBeats: _localFadeInBeats,
                fadeOutBeats: _localFadeOutBeats,
              );
            },
            child: Container(
              decoration: BoxDecoration(
                color: _activeCyan.withValues(alpha: 0.4),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: _activeCyan, width: 0.8),
              ),
            ),
          ),
        ),
        Positioned(
          left: 0,
          top: 12,
          bottom: 0,
          width: 6,
          child: GestureDetector(
            onDoubleTap: () => _resetClipAllEdits(clip),
            onHorizontalDragUpdate: (DragUpdateDetails details) {
              final deltaBeats = details.delta.dx / widget.pixelsPerBeat;
              final clipEnd = clip.startBeat + clip.lengthBeats;
              final newStart =
                  (clip.startBeat + deltaBeats)
                      .clamp(0.0, math.max(0.0, clipEnd - 0.25))
                      .toDouble();
              final newLength = math.max(0.25, clipEnd - newStart);
              widget.onClipTrimmed(newStart, newLength);
            },
            child: Container(
              key: Key('sample_clip_left_trim_handle_${clip.clipId}'),
              decoration:
                  widget.isSelected
                      ? BoxDecoration(
                        color: _activeCyan.withValues(alpha: 0.28),
                        borderRadius: const BorderRadius.only(
                          bottomLeft: Radius.circular(5.0),
                        ),
                        border: Border.all(color: _activeCyan, width: 0.8),
                      )
                      : const BoxDecoration(color: Colors.transparent),
            ),
          ),
        ),
        Positioned(
          right: 0,
          top: 12,
          bottom: 0,
          width: 6,
          child: GestureDetector(
            onDoubleTap: () => _resetClipAllEdits(clip),
            onHorizontalDragUpdate: (DragUpdateDetails details) {
              final deltaBeats = details.delta.dx / widget.pixelsPerBeat;
              final newLength = math.max(0.25, clip.lengthBeats + deltaBeats);
              widget.onClipTrimmed(clip.startBeat, newLength);
            },
            child: Container(
              key: Key('sample_clip_right_trim_handle_${clip.clipId}'),
              decoration:
                  widget.isSelected
                      ? BoxDecoration(
                        color: _activeCyan.withValues(alpha: 0.28),
                        borderRadius: const BorderRadius.only(
                          bottomRight: Radius.circular(5.0),
                        ),
                        border: Border.all(color: _activeCyan, width: 0.8),
                      )
                      : const BoxDecoration(color: Colors.transparent),
            ),
          ),
        ),
      ],
    );
  }

  void _selectCompLaneRange(
    TimelineAudioClipData clip,
    CompTakeLane take, {
    double? rangeStartBeat,
    double? rangeEndBeat,
  }) {
    final start =
        (rangeStartBeat ?? take.startBeat)
            .clamp(take.startBeat, take.startBeat + take.lengthBeats)
            .toDouble();
    final end =
        (rangeEndBeat ?? (take.startBeat + take.lengthBeats))
            .clamp(
              start + 0.25,
              take.startBeat + math.max(0.25, take.lengthBeats),
            )
            .toDouble();
    final offsetDelta = start - take.startBeat;
    final seg = ActiveCompSegment(
      takeId: take.takeId,
      startBeat: start,
      endBeat: end,
      sampleOffsetBeats: take.sampleOffsetBeats + offsetDelta,
      crossfadeMs: 4.0,
    );
    widget.controller?.selectTakeCompSegment(
      trackId: clip.trackId,
      segment: seg,
    );
    _promoteTakeToComp(take);
  }

  Widget _buildTakeCompingLanes(TimelineAudioClipData clip) {
    final activeSegs =
        widget.controller?.activeCompSegmentsForTrack(clip.trackId) ??
        const <ActiveCompSegment>[];
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        ...clip.takeLanes.map((CompTakeLane take) {
          final isSelectedInComp = activeSegs.any(
            (ActiveCompSegment s) => s.takeId == take.takeId,
          );
          return GestureDetector(
            key: Key('comp_take_lane_${take.takeId}'),
            onTap: () => _selectCompLaneRange(clip, take),
            onHorizontalDragEnd: (_) => _selectCompLaneRange(clip, take),
            child: Container(
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color:
                    isSelectedInComp
                        ? _activeTeal.withValues(alpha: 0.14)
                        : _studioTheme.interactiveSurface,
                border: Border(
                  top: BorderSide(color: _studioTheme.divider, width: 0.8),
                ),
              ),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: () => _selectCompLaneRange(clip, take),
                            child: _buildClipHeaderPill(
                              key: Key('comp_take_label_badge_${take.takeId}'),
                              label: take.label,
                              textColor:
                                  isSelectedInComp ? _activeTeal : _activeCyan,
                              borderColor: (isSelectedInComp
                                      ? _activeTeal
                                      : _activeCyan)
                                  .withValues(alpha: 0.45),
                            ),
                          ),
                          const SizedBox(width: 6.0),
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: () => _selectCompLaneRange(clip, take),
                            child: _buildClipHeaderPill(
                              key: Key('comp_take_xfade_badge_${take.takeId}'),
                              label: '4ms xfade',
                              textColor: _studioTheme.mutedText,
                              borderColor: _studioTheme.divider,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(width: 4.0),
                  _buildClipHeaderPill(
                    key: Key('comp_take_promote_${take.takeId}'),
                    label: isSelectedInComp ? 'Active' : 'Comp',
                    textColor: _activeTeal,
                    borderColor: _activeTeal.withValues(
                      alpha: isSelectedInComp ? 0.75 : 0.45,
                    ),
                    bgColor:
                        isSelectedInComp
                            ? _activeTeal.withValues(alpha: 0.18)
                            : null,
                    onTap: () => _selectCompLaneRange(clip, take),
                    onDoubleTap: () => _selectCompLaneRange(clip, take),
                  ),
                ],
              ),
            ),
          );
        }),
        if (clip.takeLanes.isNotEmpty)
          Container(
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: _studioTheme.surface,
              border: Border(
                top: BorderSide(color: _studioTheme.divider, width: 0.8),
              ),
            ),
            child: LayoutBuilder(
              builder: (BuildContext _, BoxConstraints box) {
                final commitPill = _buildClipHeaderPill(
                  key: Key('comp_takes_commit_${clip.clipId}'),
                  label: 'Commit Comp (4ms xfade)',
                  textColor:
                      activeSegs.isNotEmpty
                          ? _activeTeal
                          : _studioTheme.secondaryText,
                  borderColor:
                      activeSegs.isNotEmpty
                          ? _activeTeal.withValues(alpha: 0.55)
                          : _studioTheme.divider,
                  onTap: () {
                    if (activeSegs.isEmpty && clip.takeLanes.isNotEmpty) {
                      _selectCompLaneRange(clip, clip.takeLanes.first);
                    }
                    widget.controller?.commitMultiTakeComp(
                      trackId: clip.trackId,
                      crossfadeMs: 4.0,
                    );
                  },
                );
                if (box.maxWidth < 200.0) {
                  return SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[commitPill],
                    ),
                  );
                }
                return Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        activeSegs.isEmpty
                            ? 'Select take slices to comp'
                            : '${activeSegs.length} comp ${activeSegs.length == 1 ? 'slice' : 'slices'} staged',
                        maxLines: 1,
                        softWrap: false,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: _studioTheme.secondaryText,
                        ),
                      ),
                    ),
                    const SizedBox(width: 6.0),
                    commitPill,
                  ],
                );
              },
            ),
          ),
      ],
    );
  }

  Widget _buildFoldableAutomationSubLane(TimelineAudioClipData clip) {
    return Container(
      key: const Key('timeline_foldable_automation_sublane'),
      height: 54.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: _studioTheme.surface,
        border: Border(
          top: BorderSide(color: _studioTheme.divider, width: 0.8),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: <Widget>[
                for (final mode in AutomationRecordMode.values)
                  Padding(
                    padding: const EdgeInsets.only(right: 4.0),
                    child: _buildClipHeaderPill(
                      key: Key('automation_mode_${mode.name}'),
                      label: mode.label,
                      textColor:
                          _automationMode == mode
                              ? _activeAmber
                              : _studioTheme.secondaryText,
                      borderColor:
                          _automationMode == mode
                              ? _activeAmber.withValues(alpha: 0.55)
                              : _studioTheme.divider,
                      bgColor:
                          _automationMode == mode
                              ? _activeAmber.withValues(alpha: 0.25)
                              : _studioTheme.interactiveSurface,
                      onTap:
                          () => _refreshClipViewState(
                            () => _automationMode = mode,
                          ),
                      onDoubleTap:
                          () => _refreshClipViewState(
                            () => _automationMode = AutomationRecordMode.touch,
                          ),
                    ),
                  ),
                const SizedBox(width: 4.0),
                _buildClipHeaderPill(
                  key: const Key('automation_touch_release_btn'),
                  label:
                      'Release 100ms (${_touchParameterHz.toStringAsFixed(0)}Hz)',
                  textColor: _activeCyan,
                  borderColor: _activeCyan.withValues(alpha: 0.45),
                  onTap: _triggerTouchAutomationRelease,
                  onDoubleTap: _triggerTouchAutomationRelease,
                ),
              ],
            ),
          ),
          const SizedBox(height: 2.0),
          Expanded(
            child: CustomPaint(
              painter: BezierAutomationLanePainter(
                breakpoints: _breakpoints,
                totalBeats: clip.lengthBeats,
                minVal: 20.0,
                maxVal: 4000.0,
                lineColor: _activeAmber,
                isLightMode: _isLightMode,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildMacroParallelRackStrip(TimelineAudioClipData clip) {
    return Container(
      key: const Key('timeline_macro_parallel_rack_strip'),
      height: 48.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: _studioTheme.interactiveSurface,
        border: Border(
          top: BorderSide(color: _studioTheme.divider, width: 0.8),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: <Widget>[
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: <Widget>[
                for (final mode in MacroRackRoutingMode.values)
                  Padding(
                    padding: const EdgeInsets.only(right: 4.0),
                    child: _buildClipHeaderPill(
                      key: Key('macro_rack_mode_${mode.wireValue}'),
                      containerKey:
                          mode == MacroRackRoutingMode.parallelSum
                              ? const Key('macro_rack_mode_parallel_sum')
                              : mode == MacroRackRoutingMode.midSideSplit
                              ? const Key('macro_rack_mode_mid_side')
                              : Key('macro_rack_mode_${mode.name}'),
                      label: mode.wireValue,
                      textColor:
                          _macroRackMode == mode
                              ? _activeLavender
                              : _studioTheme.secondaryText,
                      borderColor:
                          _macroRackMode == mode
                              ? _activeLavender.withValues(alpha: 0.55)
                              : _studioTheme.divider,
                      bgColor:
                          _macroRackMode == mode
                              ? _activeLavender.withValues(alpha: 0.25)
                              : _studioTheme.surface,
                      onTap: () {
                        _refreshClipViewState(() => _macroRackMode = mode);
                        widget.controller?.setMacroRackMode(
                          trackId: clip.trackId,
                          mode: mode,
                        );
                      },
                      onDoubleTap: () {
                        _refreshClipViewState(
                          () =>
                              _macroRackMode = MacroRackRoutingMode.parallelSum,
                        );
                        widget.controller?.setMacroRackMode(
                          trackId: clip.trackId,
                          mode: MacroRackRoutingMode.parallelSum,
                        );
                      },
                    ),
                  ),
              ],
            ),
          ),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: <Widget>[
                for (final mapping in _activeMacroMappings)
                  Padding(
                    padding: const EdgeInsets.only(right: 8.0),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: () {
                            _refreshClipViewState(() {
                              _macro1Normalized = 0.5;
                              _macroRackMode = MacroRackRoutingMode.parallelSum;
                            });
                            widget.controller?.setMacroRackMode(
                              trackId: clip.trackId,
                              mode: MacroRackRoutingMode.parallelSum,
                            );
                          },
                          child: _buildClipHeaderPill(
                            key: Key(
                              'macro_target_readout_badge_${mapping.targetParam}',
                            ),
                            label:
                                '${mapping.targetParam}: ${mapping.evaluateAt(_macro1Normalized).toStringAsFixed(1)}${mapping.unit}',
                            textColor: _studioTheme.primaryText,
                            borderColor: _studioTheme.divider,
                            bgColor: _studioTheme.surface,
                          ),
                        ),
                        if (mapping.inverted) ...<Widget>[
                          const SizedBox(width: 3.0),
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: () {
                              _refreshClipViewState(() {
                                _macro1Normalized = 0.5;
                                _macroRackMode =
                                    MacroRackRoutingMode.parallelSum;
                              });
                              widget.controller?.setMacroRackMode(
                                trackId: clip.trackId,
                                mode: MacroRackRoutingMode.parallelSum,
                              );
                            },
                            child: Container(
                              key: Key(
                                'macro_target_inverted_badge_${mapping.targetParam}',
                              ),
                              height: 18.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 4.0,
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
                                  mapping.rangeSummary,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: _activeRose,
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
