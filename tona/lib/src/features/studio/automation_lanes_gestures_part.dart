part of 'automation_lanes_view.dart';

extension _AutomationLanesGesturesExt on _AutomationLanesViewState {
  Set<int> _collectSelectedPointsInLane(AutomationLaneData lane) => <int>{
    if (_selectedLaneId == lane.laneId || _selectedLaneId == null)
      ..._selectedPointIndices.where(
        (int i) => i >= 0 && i < lane.points.length,
      ),
    if ((_selectedLaneId == lane.laneId || _selectedLaneId == null) &&
        _selectedPointIndex != null &&
        _selectedPointIndex! >= 0 &&
        _selectedPointIndex! < lane.points.length)
      _selectedPointIndex!,
  };

  KeyEventResult _handleAutomationKeyEvent(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final hw = HardwareKeyboard.instance;
    final isMetaOrCtrl = hw.isControlPressed || hw.isMetaPressed;
    final key = event.logicalKey;

    if (event is KeyDownEvent &&
        isMetaOrCtrl &&
        !hw.isAltPressed &&
        key == LogicalKeyboardKey.keyA) {
      final lane = _resolveSelectedOrFirstLane();
      if (lane == null || lane.points.isEmpty) {
        return KeyEventResult.ignored;
      }
      _selectedLaneId = lane.laneId;
      _selectedPointIndices
        ..clear()
        ..addAll(List<int>.generate(lane.points.length, (int i) => i));
      _selectedPointIndex = lane.points.length - 1;
      _notifySelectionChanged();
      _updateAutomationLaneState();
      return KeyEventResult.handled;
    }

    if (!isMetaOrCtrl &&
        !hw.isAltPressed &&
        (key == LogicalKeyboardKey.delete ||
            key == LogicalKeyboardKey.backspace)) {
      final lane = _resolveSelectedOrFirstLane();
      if (lane == null) return KeyEventResult.ignored;
      final toRemove = _collectSelectedPointsInLane(lane);
      if (toRemove.isEmpty) return KeyEventResult.ignored;
      if (event is KeyDownEvent) {
        _deleteSelectedPointsInLane(lane, toRemove);
      }
      return KeyEventResult.handled;
    }

    return KeyEventResult.ignored;
  }

  void _deleteSelectedPointsInLane(AutomationLaneData lane, Set<int> toRemove) {
    if (toRemove.isEmpty) return;

    if (toRemove.length == 1 && widget.onReplaceLanePoints == null) {
      _onDeletePoint(toRemove.first, lane);
      return;
    }

    final sortedDesc =
        toRemove.toList()..sort((int a, int b) => b.compareTo(a));
    final minRemoved = sortedDesc.last;
    for (final idx in sortedDesc) {
      lane.points.removeAt(idx);
    }
    _selectedPointIndices.clear();
    _selectedPointIndex =
        lane.points.isEmpty
            ? null
            : math.min(lane.points.length - 1, math.max(0, minRemoved - 1));
    if (_selectedPointIndex != null) {
      _selectedPointIndices.add(_selectedPointIndex!);
    }
    _notifySelectionChanged();

    if (widget.onReplaceLanePoints != null) {
      widget.onReplaceLanePoints!(
        lane,
        List<AutomationPointData>.from(lane.points),
      );
    } else {
      for (final idx in sortedDesc) {
        _dispatchIntent(
          StudioIntentDeleteAutomationPoint(
            trackId: widget.trackId,
            laneId: lane.laneId,
            pointIndex: idx,
          ),
        );
      }
    }
    _sendLaneMidiCc(
      lane,
      lane.points.isNotEmpty ? lane.points.last.value : lane.defaultValue,
    );
    _updateAutomationLaneState();
  }

  void _onCanvasDoubleTap(
    TapDownDetails details,
    AutomationLaneData lane,
    BoxConstraints box,
  ) {
    _requestAutomationFocus();
    final rawBeat = _xToBeat(details.localPosition.dx, box.maxWidth);
    final beat = _snapBeatIfEnabled(rawBeat, _maxTimelineBeat(box.maxWidth));
    final value = _yToValue(details.localPosition.dy, box.maxHeight, lane);

    final existingIdx = lane.points.indexWhere(
      (AutomationPointData p) => (p.beat - beat).abs() < 0.05,
    );
    if (existingIdx >= 0) {
      lane.points[existingIdx] = lane.points[existingIdx].copyWith(
        value: value,
      );
    } else {
      lane.points.add(
        AutomationPointData(
          beat: beat,
          value: value,
          curveType: AutomationSpecCurveTag.smooth.tag,
        ),
      );
      _sortLanePoints(lane);
    }

    _selectedLaneId = lane.laneId;
    final newIdx = lane.points.indexWhere(
      (AutomationPointData p) => (p.beat - beat).abs() < 0.05,
    );
    _selectedPointIndex = newIdx >= 0 ? newIdx : null;
    _selectedPointIndices
      ..clear()
      ..addAll(<int>[if (_selectedPointIndex != null) _selectedPointIndex!]);
    _notifySelectionChanged();

    _dispatchIntent(
      StudioIntentUpsertAutomationPoint(
        trackId: widget.trackId,
        laneId: lane.laneId,
        position: Beat(beat),
        value: value,
      ),
    );
    _sendLaneMidiCc(lane, value);
    _updateAutomationLaneState();
  }

  void _onCanvasMarqueeStart(
    DragStartDetails details,
    AutomationLaneData lane,
  ) {
    _requestAutomationFocus();
    final keepExisting =
        HardwareKeyboard.instance.isShiftPressed &&
        _selectedLaneId == lane.laneId;
    _marqueeLaneId = lane.laneId;
    _marqueeOrigin = details.localPosition;
    _marqueeCurrent = details.localPosition;
    _marqueeSeedSelection =
        keepExisting ? Set<int>.from(_selectedPointIndices) : <int>{};
    _selectedLaneId = lane.laneId;
    if (!keepExisting) {
      _selectedPointIndices.clear();
      _selectedPointIndex = null;
      _notifySelectionChanged();
    }
    _updateAutomationLaneState();
  }

  void _onCanvasMarqueeUpdate(
    DragUpdateDetails details,
    AutomationLaneData lane,
    BoxConstraints box,
  ) {
    if (_marqueeLaneId != lane.laneId || _marqueeOrigin == null) return;
    _marqueeCurrent = details.localPosition;
    final rect = Rect.fromPoints(
      _marqueeOrigin!,
      _marqueeCurrent!,
    ).inflate(4.0);
    final hits = <int>{..._marqueeSeedSelection};
    for (int i = 0; i < lane.points.length; i++) {
      final pt = lane.points[i];
      final pos = Offset(
        _beatToX(pt.beat, box.maxWidth),
        _valueToY(pt.value, box.maxHeight, lane),
      );
      if (rect.contains(pos)) {
        hits.add(i);
      }
    }
    _selectedLaneId = lane.laneId;
    _selectedPointIndices
      ..clear()
      ..addAll(hits);
    _selectedPointIndex =
        _selectedPointIndices.isEmpty ? null : _selectedPointIndices.last;
    _notifySelectionChanged();
    _updateAutomationLaneState();
  }

  void _onCanvasMarqueeEnd() {
    _marqueeLaneId = null;
    _marqueeOrigin = null;
    _marqueeCurrent = null;
    _marqueeSeedSelection = <int>{};
    _updateAutomationLaneState();
  }

  void _onPointTapped(int pointIdx, AutomationLaneData lane) {
    _requestAutomationFocus();
    if (pointIdx < 0 || pointIdx >= lane.points.length) return;
    final isShift = HardwareKeyboard.instance.isShiftPressed;
    if (isShift) {
      if (_selectedLaneId != lane.laneId) {
        _selectedLaneId = lane.laneId;
        _selectedPointIndices.clear();
      }
      if (_selectedPointIndices.contains(pointIdx)) {
        _selectedPointIndices.remove(pointIdx);
        _selectedPointIndex =
            _selectedPointIndices.isEmpty ? null : _selectedPointIndices.last;
      } else {
        _selectedPointIndices.add(pointIdx);
        _selectedPointIndex = pointIdx;
      }
    } else {
      _selectedLaneId = lane.laneId;
      _selectedPointIndices
        ..clear()
        ..add(pointIdx);
      _selectedPointIndex = pointIdx;
    }
    _notifySelectionChanged();
    _updateAutomationLaneState();
  }

  void _onPointDragStart(
    int pointIdx,
    AutomationLaneData lane,
    BoxConstraints box,
  ) {
    _requestAutomationFocus();
    if (pointIdx < 0 || pointIdx >= lane.points.length) return;
    final alreadyMultiSelected =
        _selectedLaneId == lane.laneId &&
        _selectedPointIndices.contains(pointIdx);
    if (!alreadyMultiSelected) {
      if (HardwareKeyboard.instance.isShiftPressed) {
        if (_selectedLaneId != lane.laneId) _selectedPointIndices.clear();
        _selectedPointIndices.add(pointIdx);
      } else {
        _selectedPointIndices
          ..clear()
          ..add(pointIdx);
      }
    }
    _selectedLaneId = lane.laneId;
    _selectedPointIndex = pointIdx;
    _draggingPointLaneId = lane.laneId;
    _draggingPointIndex = pointIdx;
    _draggingOriginalPointIndex = pointIdx;
    _dragStartBeat = lane.points[pointIdx].beat;
    _dragStartY = _valueToY(lane.points[pointIdx].value, box.maxHeight, lane);
    _dragRawDeltaX = 0.0;
    _dragRawDeltaY = 0.0;
    final sortedSel = _selectedPointIndices.toList()..sort();
    final selectedOrigSet = <int>{
      for (final idx in sortedSel)
        if (idx >= 0 && idx < lane.points.length) idx,
    };
    _dragGroupSnapshots = <_DraggedPointSnapshot>[
      for (final idx in sortedSel)
        if (idx >= 0 && idx < lane.points.length)
          (
            originalIndex: idx,
            point: lane.points[idx],
            startY: _valueToY(lane.points[idx].value, box.maxHeight, lane),
          ),
    ];
    _dragUnselectedPoints = <AutomationPointData>[
      for (int i = 0; i < lane.points.length; i++)
        if (!selectedOrigSet.contains(i)) lane.points[i],
    ];
    _notifySelectionChanged();
  }

  void _onPointDragged(
    int pointIdx,
    DragUpdateDetails details,
    AutomationLaneData lane,
    BoxConstraints box,
  ) {
    if (_draggingPointLaneId != lane.laneId ||
        _draggingOriginalPointIndex == null) {
      _onPointDragStart(pointIdx, lane, box);
    }
    final isShift = HardwareKeyboard.instance.isShiftPressed;
    _dragRawDeltaX += details.delta.dx;
    _dragRawDeltaY += details.delta.dy * (isShift ? 0.35 : 1.0);

    final startX = _beatToX(_dragStartBeat, box.maxWidth);
    final rawAnchorBeat = _xToBeat(startX + _dragRawDeltaX, box.maxWidth);
    final maxBeat = _maxTimelineBeat(box.maxWidth);
    final snappedAnchorBeat = _snapBeatIfEnabled(rawAnchorBeat, maxBeat);
    final anchorNewValue = _yToValue(
      _dragStartY + _dragRawDeltaY,
      box.maxHeight,
      lane,
    );

    if (_dragGroupSnapshots.length > 1) {
      final minGroupBeat = _dragGroupSnapshots
          .map((_DraggedPointSnapshot s) => s.point.beat)
          .reduce(math.min);
      final maxGroupBeat = _dragGroupSnapshots
          .map((_DraggedPointSnapshot s) => s.point.beat)
          .reduce(math.max);
      final lowerDelta = -minGroupBeat;
      final upperDelta = math.max(lowerDelta, maxBeat - maxGroupBeat);
      final deltaBeat = (snappedAnchorBeat - _dragStartBeat).clamp(
        lowerDelta,
        upperDelta,
      );
      AutomationPointData? movedAnchorRef;
      final movedRefs = <AutomationPointData>[];
      for (final s in _dragGroupSnapshots) {
        final movedPt = s.point.copyWith(
          beat: (s.point.beat + deltaBeat).clamp(0.0, maxBeat),
          value: _yToValue(s.startY + _dragRawDeltaY, box.maxHeight, lane),
        );
        movedRefs.add(movedPt);
        if (s.originalIndex == _draggingOriginalPointIndex) {
          movedAnchorRef = movedPt;
        }
      }
      lane.points
        ..clear()
        ..addAll(_dragUnselectedPoints)
        ..addAll(movedRefs);
      _sortLanePoints(lane);
      _selectedPointIndices.clear();
      for (final moved in movedRefs) {
        final idx = lane.points.indexOf(moved);
        if (idx >= 0) _selectedPointIndices.add(idx);
      }
      final anchorSortedIdx =
          movedAnchorRef != null ? lane.points.indexOf(movedAnchorRef) : -1;
      _selectedPointIndex =
          anchorSortedIdx >= 0
              ? anchorSortedIdx
              : (_selectedPointIndices.isEmpty
                  ? null
                  : _selectedPointIndices.last);
      _draggingPointIndex = _selectedPointIndex;
    } else {
      final activeIdx =
          (_draggingPointLaneId == lane.laneId && _draggingPointIndex != null)
              ? _draggingPointIndex!
              : pointIdx;
      if (activeIdx < 0 || activeIdx >= lane.points.length) return;
      final updatedPt = lane.points[activeIdx].copyWith(
        beat: snappedAnchorBeat,
        value: anchorNewValue,
      );
      lane.points[activeIdx] = updatedPt;
      _sortLanePoints(lane);
      final sortedIdx = lane.points.indexOf(updatedPt);
      _draggingPointIndex = sortedIdx >= 0 ? sortedIdx : activeIdx;
      _selectedLaneId = lane.laneId;
      _selectedPointIndex = _draggingPointIndex;
      _selectedPointIndices
        ..clear()
        ..add(_draggingPointIndex!);
    }

    widget.onLivePreview?.call(lane, anchorNewValue);
    _sendLaneMidiCc(lane, anchorNewValue);
    _notifySelectionChanged();
    _updateAutomationLaneState();
  }

  void _onPointDragEnd(int fallbackIdx, AutomationLaneData lane) {
    final wasMultiDrag = _dragGroupSnapshots.length > 1;
    final activeIdx =
        (_draggingPointLaneId == lane.laneId && _draggingPointIndex != null)
            ? _draggingPointIndex!
            : fallbackIdx;
    final commitIdx =
        (_draggingPointLaneId == lane.laneId &&
                _draggingOriginalPointIndex != null)
            ? _draggingOriginalPointIndex!
            : activeIdx;
    _draggingPointLaneId = null;
    _draggingPointIndex = null;
    _draggingOriginalPointIndex = null;
    _dragGroupSnapshots = <_DraggedPointSnapshot>[];
    _dragUnselectedPoints = <AutomationPointData>[];

    if (wasMultiDrag && widget.onReplaceLanePoints != null) {
      widget.onReplaceLanePoints!(
        lane,
        List<AutomationPointData>.from(lane.points),
      );
      _updateAutomationLaneState();
      return;
    }
    if (activeIdx < 0 || activeIdx >= lane.points.length) return;
    final pt = lane.points[activeIdx];
    _dispatchIntent(
      StudioIntentMoveAutomationPoint(
        trackId: widget.trackId,
        laneId: lane.laneId,
        pointIndex: commitIdx,
        newPosition: Beat(pt.beat),
        newValue: pt.value,
      ),
    );
    _sendLaneMidiCc(lane, pt.value);
    _updateAutomationLaneState();
  }

  void _onResetPointValue(int pointIdx, AutomationLaneData lane) {
    if (pointIdx < 0 || pointIdx >= lane.points.length) return;
    final pt = lane.points[pointIdx];
    lane.points[pointIdx] = pt.copyWith(value: lane.defaultValue);
    _selectedLaneId = lane.laneId;
    _selectedPointIndex = pointIdx;
    _selectedPointIndices
      ..clear()
      ..add(pointIdx);
    _notifySelectionChanged();

    _dispatchIntent(
      StudioIntentMoveAutomationPoint(
        trackId: widget.trackId,
        laneId: lane.laneId,
        pointIndex: pointIdx,
        newPosition: Beat(pt.beat),
        newValue: lane.defaultValue,
      ),
    );
    _sendLaneMidiCc(lane, lane.defaultValue);
    _updateAutomationLaneState();
  }

  void _onResetEntireLaneAtomic(AutomationLaneData lane) {
    _requestAutomationFocus();
    if (lane.points.isEmpty) return;
    for (int i = 0; i < lane.points.length; i++) {
      lane.points[i] = lane.points[i].copyWith(
        value: lane.defaultValue,
        curveType: AutomationSpecCurveTag.smooth.tag,
        tension: 0.0,
      );
    }
    _selectedLaneId = lane.laneId;
    if (widget.onReplaceLanePoints != null) {
      widget.onReplaceLanePoints!(
        lane,
        List<AutomationPointData>.from(lane.points),
      );
    } else {
      _dispatchIntent(
        StudioIntentMoveAutomationPoint(
          trackId: widget.trackId,
          laneId: lane.laneId,
          pointIndex: 0,
          newPosition: Beat(lane.points.first.beat),
          newValue: lane.defaultValue,
        ),
      );
    }
    widget.onLivePreview?.call(lane, lane.defaultValue);
    _sendLaneMidiCc(lane, lane.defaultValue);
    _updateAutomationLaneState();
  }

  void _onDeletePoint(int pointIdx, AutomationLaneData lane) {
    _requestAutomationFocus();
    if (pointIdx < 0 || pointIdx >= lane.points.length) return;
    lane.points.removeAt(pointIdx);
    _selectedPointIndices.clear();
    _selectedPointIndex =
        lane.points.isEmpty ? null : math.max(0, pointIdx - 1);
    if (_selectedPointIndex != null) {
      _selectedPointIndices.add(_selectedPointIndex!);
    }
    _notifySelectionChanged();

    _dispatchIntent(
      StudioIntentDeleteAutomationPoint(
        trackId: widget.trackId,
        laneId: lane.laneId,
        pointIndex: pointIdx,
      ),
    );
    _sendLaneMidiCc(
      lane,
      lane.points.isNotEmpty ? lane.points.last.value : lane.defaultValue,
    );
    _updateAutomationLaneState();
  }

  void _onMidpointDragged(
    int segmentIdx,
    DragUpdateDetails details,
    AutomationLaneData lane,
    BoxConstraints box,
  ) {
    _requestAutomationFocus();
    if (segmentIdx < 0 || segmentIdx >= lane.points.length - 1) return;
    final pt = lane.points[segmentIdx];
    final isNewMidpointDrag =
        _draggingMidpointLaneId != lane.laneId ||
        _draggingMidpointIndex != segmentIdx ||
        _draggingMidpointTension == null;
    final seedTension =
        isNewMidpointDrag
            ? (pt.tension.abs() > 1e-4
                ? pt.tension
                : AutomationSpecCurveTag.fromRaw(
                  pt.curveType,
                ).seedMidpointTension)
            : _draggingMidpointTension!;
    final deltaTension =
        -details.delta.dy / math.max(box.maxHeight * 0.25, 10.0);
    final newTension = (seedTension + deltaTension).clamp(-1.0, 1.0);
    final mappedShape = AutomationSpecCurveTag.fromMidpointTension(newTension);

    lane.points[segmentIdx] = pt.copyWith(
      curveType: mappedShape.tag,
      tension: newTension,
    );
    _draggingMidpointLaneId = lane.laneId;
    _draggingMidpointIndex = segmentIdx;
    _draggingMidpointTension = newTension;
    _sendLaneMidiCc(lane, pt.value);
    _updateAutomationLaneState();
  }

  void _onMidpointDragEnd(int segmentIdx, AutomationLaneData lane) {
    final idx =
        (_draggingMidpointLaneId == lane.laneId &&
                _draggingMidpointIndex != null)
            ? _draggingMidpointIndex!
            : segmentIdx;
    _draggingMidpointLaneId = null;
    _draggingMidpointIndex = null;
    _draggingMidpointTension = null;
    if (idx < 0 || idx >= lane.points.length - 1) return;
    final pt = lane.points[idx];
    final canonicalTag = AutomationSpecCurveTag.fromRaw(pt.curveType).tag;
    lane.points[idx] = pt.copyWith(curveType: canonicalTag);
    _dispatchIntent(
      StudioIntentSetAutomationCurve(
        trackId: widget.trackId,
        laneId: lane.laneId,
        segmentIndex: idx,
        curveType: canonicalTag,
        tension: pt.tension,
      ),
    );
    _sendLaneMidiCc(lane, pt.value);
    _updateAutomationLaneState();
  }

  void _onSelectCurveType(String curveType, AutomationLaneData lane) {
    _requestAutomationFocus();
    final canonicalTag = AutomationSpecCurveTag.fromRaw(curveType).tag;
    final idx =
        (_selectedLaneId == lane.laneId &&
                _selectedPointIndex != null &&
                _selectedPointIndex! >= 0 &&
                _selectedPointIndex! < lane.points.length)
            ? _selectedPointIndex!
            : 0;
    if (lane.points.isEmpty || idx < 0 || idx >= lane.points.length) return;

    final pt = lane.points[idx];
    lane.points[idx] = pt.copyWith(curveType: canonicalTag, tension: 0.0);
    final effectiveSegIdx =
        (idx == lane.points.length - 1 && lane.points.length >= 2)
            ? idx - 1
            : idx;
    if (effectiveSegIdx != idx) {
      lane.points[effectiveSegIdx] = lane.points[effectiveSegIdx].copyWith(
        curveType: canonicalTag,
        tension: 0.0,
      );
    }

    _dispatchIntent(
      StudioIntentSetAutomationCurve(
        trackId: widget.trackId,
        laneId: lane.laneId,
        segmentIndex: effectiveSegIdx,
        curveType: canonicalTag,
        tension: 0.0,
      ),
    );
    _sendLaneMidiCc(lane, pt.value);
    _updateAutomationLaneState();
  }
}
