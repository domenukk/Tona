part of 'automation_lanes_view.dart';

extension _AutomationLanesHandlesExt on _AutomationLanesViewState {
  Widget _buildCurveChips(
    AutomationLaneData lane,
    StudioThemeData studioTheme,
  ) {
    final isLightMode = _isLightTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final idx =
        (_selectedLaneId == lane.laneId &&
                _selectedPointIndex != null &&
                _selectedPointIndex! >= 0 &&
                _selectedPointIndex! < lane.points.length)
            ? _selectedPointIndex!
            : 0;
    final segIdx =
        (idx == lane.points.length - 1 && lane.points.length >= 2)
            ? idx - 1
            : idx;
    final activePt =
        (lane.points.isNotEmpty && segIdx < lane.points.length)
            ? lane.points[segIdx]
            : null;
    final activeCurve = AutomationSpecCurveTag.fromRaw(activePt?.curveType);

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: AutomationSpecCurveTag.values
          .map((AutomationSpecCurveTag item) {
            final c = item.tag;
            final isSelected = activeCurve == item;
            final fg = isSelected ? activeCyan : studioTheme.secondaryText;
            return Padding(
              padding: const EdgeInsets.symmetric(horizontal: 2.0),
              child: KeyedSubtree(
                key:
                    (lane.laneId == 0 && item == AutomationSpecCurveTag.exp)
                        ? const Key('automation_curve_type_pill')
                        : null,
                child: Tooltip(
                  message: item.tooltip,
                  child: TonaZeroLatencyTap.ink(
                    gestureKey: ValueKey<String>(
                      'curve_type_chip_${lane.laneId}_$c',
                    ),
                    onTap: () => _onSelectCurveType(c, lane),
                    onDoubleTap:
                        () => _onSelectCurveType(
                          AutomationSpecCurveTag.smooth.tag,
                          lane,
                        ),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: ValueKey<String>(
                        'curve_type_badge_${lane.laneId}_$c',
                      ),
                      height: 22.0,
                      padding: const EdgeInsets.symmetric(horizontal: 5.5),
                      decoration: BoxDecoration(
                        color:
                            isSelected
                                ? activeCyan.withValues(
                                  alpha: isLightMode ? 0.16 : 0.25,
                                )
                                : studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: isSelected ? activeCyan : studioTheme.divider,
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(item.icon, size: 11.5, color: fg),
                            const SizedBox(width: 3.0),
                            Text(
                              item.label,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    isSelected
                                        ? FontWeight.w700
                                        : FontWeight.w500,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: fg,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            );
          })
          .toList(growable: false),
    );
  }

  Widget _buildYAxisBadge(
    String keyId,
    String text,
    StudioThemeData studioTheme,
  ) => Container(
    key: ValueKey<String>(keyId),
    height: 16.0,
    padding: const EdgeInsets.symmetric(horizontal: 5.0),
    decoration: BoxDecoration(
      color: Colors.transparent,
      borderRadius: BorderRadius.circular(5.0),
      border: Border.all(color: Colors.transparent, width: 0.8),
    ),
    child: Center(
      widthFactor: 1.0,
      child: Text(
        text,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 10.0,
          height: 1.0,
          fontWeight: FontWeight.w600,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          color: studioTheme.secondaryText,
        ),
      ),
    ),
  );

  Widget _buildLaneCanvas(
    AutomationLaneData lane,
    BoxConstraints box,
    StudioThemeData studioTheme,
  ) {
    final midVal =
        (lane.unit == AutomationUnit.hz &&
                lane.minValue > 0.0 &&
                lane.maxValue > lane.minValue)
            ? (lane.minValue * math.pow(lane.maxValue / lane.minValue, 0.5))
                .toDouble()
            : (lane.minValue + (lane.maxValue - lane.minValue) * 0.5);
    final marqueeRect =
        (_marqueeLaneId == lane.laneId &&
                _marqueeOrigin != null &&
                _marqueeCurrent != null)
            ? Rect.fromPoints(_marqueeOrigin!, _marqueeCurrent!)
            : null;
    return Stack(
      clipBehavior: Clip.hardEdge,
      children: <Widget>[
        Positioned.fill(
          child: GestureDetector(
            key: ValueKey<String>('automation_canvas_${lane.laneId}'),
            behavior: HitTestBehavior.opaque,
            dragStartBehavior: DragStartBehavior.down,
            onDoubleTapDown:
                (TapDownDetails details) =>
                    _onCanvasDoubleTap(details, lane, box),
            onPanStart:
                (DragStartDetails details) =>
                    _onCanvasMarqueeStart(details, lane),
            onPanUpdate:
                (DragUpdateDetails details) =>
                    _onCanvasMarqueeUpdate(details, lane, box),
            onPanEnd: (_) => _onCanvasMarqueeEnd(),
            onPanCancel: _onCanvasMarqueeEnd,
            child: RepaintBoundary(
              child: CustomPaint(
                key: ValueKey<(double, double?)>((
                  widget.scrollStartBeat,
                  widget.pxPerBeat,
                )),
                size: Size(box.maxWidth, box.maxHeight),
                painter: _AutomationCurveCanvasPainter(
                  lane: lane,
                  totalBeats: widget.totalTimelineBeats,
                  beatsPerBar: widget.beatsPerBar,
                  beatToX: (double b) => _beatToX(b, box.maxWidth),
                  valToY: (double v) => _valueToY(v, box.maxHeight, lane),
                  currentBeat: widget.currentBeat,
                  resolvePlayheadBeat: widget.resolvePlayheadBeat,
                  repaint: widget.playheadRepaint,
                  marqueeRect: marqueeRect,
                  isLightMode: _isLightTheme(studioTheme),
                ),
              ),
            ),
          ),
        ),
        if (box.maxHeight >= 48.0) ...<Widget>[
          Positioned(
            right: AutomationLanesView.yAxisBadgeRightInset,
            top: 3.0,
            child: IgnorePointer(
              child: _buildYAxisBadge(
                'automation_yaxis_max_badge_${lane.laneId}',
                lane.unit.formatValue(lane.maxValue),
                studioTheme,
              ),
            ),
          ),
          if (box.maxHeight >= 56.0)
            Positioned(
              right: AutomationLanesView.yAxisBadgeRightInset,
              top: box.maxHeight * 0.5 - 8.0,
              child: IgnorePointer(
                child: _buildYAxisBadge(
                  'automation_yaxis_mid_badge_${lane.laneId}',
                  lane.unit.formatValue(midVal),
                  studioTheme,
                ),
              ),
            ),
          Positioned(
            right: AutomationLanesView.yAxisBadgeRightInset,
            bottom: 3.0,
            child: IgnorePointer(
              child: _buildYAxisBadge(
                'automation_yaxis_min_badge_${lane.laneId}',
                lane.unit.formatValue(lane.minValue),
                studioTheme,
              ),
            ),
          ),
        ],
        ..._buildPointHandles(lane, box, studioTheme),
        ..._buildMidpointHandles(lane, box, studioTheme),
      ],
    );
  }

  List<Widget> _buildPointHandles(
    AutomationLaneData lane,
    BoxConstraints box,
    StudioThemeData studioTheme,
  ) {
    final isLightMode = _isLightTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeCoral =
        isLightMode ? const Color(0xFFC2410C) : AppConstants.accentCoral;
    final ringBorder = isLightMode ? const Color(0xFF0F172A) : Colors.white;
    final laneMatchesSelection =
        _selectedLaneId == lane.laneId ||
        (_selectedLaneId == null &&
            widget.lanes.isNotEmpty &&
            lane.laneId == widget.lanes.first.laneId);
    final widgets = <Widget>[];
    for (int i = 0; i < lane.points.length; i++) {
      final pt = lane.points[i];
      final px = _beatToX(pt.beat, box.maxWidth);
      if (widget.pxPerBeat != null &&
          (px < -12.0 || px > box.maxWidth + 12.0)) {
        continue;
      }
      final py = _valueToY(pt.value, box.maxHeight, lane);
      final isSelected =
          laneMatchesSelection &&
          (_selectedPointIndices.contains(i) || _selectedPointIndex == i);

      widgets.add(
        Positioned(
          left:
              widget.pxPerBeat != null
                  ? (px - 10.0)
                  : (px - 10.0).clamp(0.0, math.max(0.0, box.maxWidth - 20.0)),
          top: (py - 10.0).clamp(0.0, math.max(0.0, box.maxHeight - 20.0)),
          width: 20.0,
          height: 20.0,
          child: TonaZeroLatencyTap(
            key: ValueKey<String>('zlt_point_handle_${lane.laneId}_$i'),
            gestureKey: ValueKey<String>('point_handle_${lane.laneId}_$i'),
            behavior: HitTestBehavior.opaque,
            onPanStart: (_) => _onPointDragStart(i, lane, box),
            onPanUpdate:
                (DragUpdateDetails d) => _onPointDragged(i, d, lane, box),
            onPanEnd: (_) => _onPointDragEnd(i, lane),
            onPanCancel: () {
              _draggingPointLaneId = null;
              _draggingPointIndex = null;
              _draggingOriginalPointIndex = null;
              _dragGroupSnapshots = <_DraggedPointSnapshot>[];
              _dragUnselectedPoints = <AutomationPointData>[];
            },
            onDoubleTap: () => _onResetPointValue(i, lane),
            onSecondaryTap: () => _onDeletePoint(i, lane),
            onTap: () => _onPointTapped(i, lane),
            child: Container(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: isSelected ? activeCoral : activeCyan,
                border: Border.all(color: ringBorder, width: 0.8),
                boxShadow: const <BoxShadow>[
                  BoxShadow(color: Colors.black45, blurRadius: 2.0),
                ],
              ),
            ),
          ),
        ),
      );

      final double delLeft =
          (px + 28.0 > box.maxWidth)
              ? (px - 28.0).clamp(0.0, math.max(0.0, box.maxWidth - 24.0))
              : (px + 4.0).clamp(0.0, math.max(0.0, box.maxWidth - 24.0));
      widgets.add(
        Positioned(
          left: delLeft,
          top: (py - 24.0).clamp(0.0, math.max(0.0, box.maxHeight - 24.0)),
          width: 24.0,
          height: 24.0,
          child: GestureDetector(
            key: ValueKey<String>('delete_point_${lane.laneId}_$i'),
            behavior: HitTestBehavior.opaque,
            onTap: () => _onDeletePoint(i, lane),
            child: Center(
              child: Container(
                width: 14.0,
                height: 14.0,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: studioTheme.interactiveSurface,
                  border: Border.all(color: studioTheme.divider, width: 0.8),
                ),
                child: Center(
                  child: TonaSvgIcon(
                    TonaIcon.close,
                    size: 8.0,
                    color: studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    }
    return widgets;
  }

  List<Widget> _buildMidpointHandles(
    AutomationLaneData lane,
    BoxConstraints box,
    StudioThemeData studioTheme,
  ) {
    final isLightMode = _isLightTheme(studioTheme);
    final widgets = <Widget>[];
    if (lane.points.length < 2) return widgets;

    for (int i = 0; i < lane.points.length - 1; i++) {
      final p0 = lane.points[i];
      final p1 = lane.points[i + 1];

      final x0 = _beatToX(p0.beat, box.maxWidth);
      final y0 = _valueToY(p0.value, box.maxHeight, lane);
      final x1 = _beatToX(p1.beat, box.maxWidth);
      final y1 = _valueToY(p1.value, box.maxHeight, lane);

      final midX = (x0 + x1) * 0.5;
      final effectiveTension =
          p0.tension.abs() > 1e-4
              ? p0.tension
              : AutomationSpecCurveTag.fromRaw(
                p0.curveType,
              ).seedMidpointTension;
      final tensionOffset = -effectiveTension * (box.maxHeight * 0.25);
      final midY = (((y0 + y1) * 0.5) + tensionOffset).clamp(
        8.0,
        box.maxHeight - 8.0,
      );

      widgets.add(
        Positioned(
          left: (midX - 12.0).clamp(0.0, math.max(0.0, box.maxWidth - 24.0)),
          top: (midY - 12.0).clamp(0.0, math.max(0.0, box.maxHeight - 24.0)),
          width: 24.0,
          height: 24.0,
          child: GestureDetector(
            key: ValueKey<String>('midpoint_handle_${lane.laneId}_$i'),
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              final resetTag = AutomationSpecCurveTag.smooth.tag;
              lane.points[i] = p0.copyWith(curveType: resetTag, tension: 0.0);
              _dispatchIntent(
                StudioIntentSetAutomationCurve(
                  trackId: widget.trackId,
                  laneId: lane.laneId,
                  segmentIndex: i,
                  curveType: resetTag,
                  tension: 0.0,
                ),
              );
              _sendLaneMidiCc(lane, p0.value);
              _updateAutomationLaneState();
            },
            onPanUpdate:
                (DragUpdateDetails d) => _onMidpointDragged(i, d, lane, box),
            onPanEnd: (_) => _onMidpointDragEnd(i, lane),
            onPanCancel: () {
              _draggingMidpointLaneId = null;
              _draggingMidpointIndex = null;
              _draggingMidpointTension = null;
            },
            child: Center(
              child: Container(
                width: 14.0,
                height: 14.0,
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(5.0),
                  color:
                      isLightMode
                          ? const Color(0xFFB45309)
                          : AppConstants.accentAmber,
                  border: Border.all(
                    color: isLightMode ? const Color(0xFF0F172A) : Colors.white,
                    width: 0.8,
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    }
    return widgets;
  }

  Widget _buildLaneHeader(
    AutomationLaneData lane,
    StudioThemeData studioTheme,
  ) {
    final isLightMode = _isLightTheme(studioTheme);
    final activeIdx =
        (_selectedLaneId == lane.laneId &&
                _selectedPointIndex != null &&
                _selectedPointIndex! >= 0 &&
                _selectedPointIndex! < lane.points.length)
            ? _selectedPointIndex!
            : (lane.points.isNotEmpty ? lane.points.length - 1 : null);
    final lastVal =
        activeIdx != null ? lane.points[activeIdx].value : lane.defaultValue;
    final formattedVal = lane.unit.formatValue(lastVal);

    return Container(
      height: 28.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      color: studioTheme.surface,
      child: Row(
        children: <Widget>[
          TonaZeroLatencyTap.ink(
            gestureKey: ValueKey<String>('collapse_toggle_${lane.laneId}'),
            borderRadius: BorderRadius.circular(5.0),
            onTap:
                () => _updateAutomationLaneState(
                  () => lane.isExpanded = !lane.isExpanded,
                ),
            onDoubleTap:
                () => _updateAutomationLaneState(() {
                  for (final l in widget.lanes) {
                    l.isExpanded = true;
                  }
                }),
            child: Container(
              key: ValueKey<String>('collapse_toggle_box_${lane.laneId}'),
              width: 20.0,
              height: 20.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: TonaSvgIcon(
                lane.isExpanded ? TonaIcon.chevronDown : TonaIcon.chevronRight,
                size: 13.0,
                color: studioTheme.secondaryText,
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child: Align(
              alignment: Alignment.centerLeft,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => _onResetEntireLaneAtomic(lane),
                child: Container(
                  key: ValueKey<String>(
                    'automation_lane_path_badge_${lane.laneId}',
                  ),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 7.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Flexible(
                          child: Text(
                            lane.parameterPath,
                            key: ValueKey<String>(
                              'automation_lane_path_${lane.laneId}',
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.5,
                              height: 1.0,
                              fontWeight: FontWeight.w600,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.primaryText,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                activeIdx != null
                    ? () => _onResetPointValue(activeIdx, lane)
                    : null,
            child: Container(
              key: ValueKey<String>('automation_lane_value_${lane.laneId}'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  formattedVal,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color:
                        (_draggingPointLaneId == lane.laneId ||
                                widget.recordMode !=
                                    StudioAutomationRecordMode.read)
                            ? (isLightMode
                                ? const Color(0xFFB45309)
                                : AppConstants.accentAmber)
                            : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          _buildRecordModePill(lane, studioTheme),
          const SizedBox(width: 4.0),
          Flexible(
            flex: 0,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 260.0),
              child: SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: _buildCurveChips(lane, studioTheme),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildRecordModePill(
    AutomationLaneData lane,
    StudioThemeData studioTheme,
  ) {
    final mode = widget.recordMode;
    final isRecording = mode != StudioAutomationRecordMode.read;
    final isLightMode = _isLightTheme(studioTheme);
    final Color activeColor = switch (mode) {
      StudioAutomationRecordMode.read => studioTheme.secondaryText,
      StudioAutomationRecordMode.touch =>
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber,
      StudioAutomationRecordMode.latch =>
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender,
      StudioAutomationRecordMode.write =>
        isLightMode ? const Color(0xFFBE123C) : AppConstants.accentCoral,
    };
    return Tooltip(
      message:
          'Automation Mode: ${mode.label} (Tap to cycle Read/Touch/Latch/Write)',
      child: TonaZeroLatencyTap.ink(
        gestureKey: ValueKey<String>(
          lane.laneId == 0
              ? 'automation_record_mode_pill'
              : 'automation_record_mode_pill_${lane.laneId}',
        ),
        borderRadius: BorderRadius.circular(5.0),
        onTap: () => widget.onRecordModeChanged?.call(mode.next),
        onDoubleTap:
            () => widget.onRecordModeChanged?.call(
              StudioAutomationRecordMode.read,
            ),
        child: Container(
          height: 22.0,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          decoration: BoxDecoration(
            color:
                isRecording
                    ? activeColor.withValues(alpha: isLightMode ? 0.16 : 0.24)
                    : studioTheme.interactiveSurface,
            borderRadius: BorderRadius.circular(5.0),
            border:
                isRecording ? Border.all(color: activeColor, width: 0.8) : null,
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              mode.label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: isRecording ? FontWeight.w700 : FontWeight.w500,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: activeColor,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
