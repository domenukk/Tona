part of 'center_arrangement_timeline.dart';

typedef _MultiClipDragSnapshot =
    ({String trackId, double startBeat, double lengthBeats});

final class _TimelineMarqueeAndMultiState {
  bool isMarqueeDragging = false;
  Offset? emptyLanePointerDownGlobal;
  Offset? marqueeAnchorLocal;
  Offset? marqueeCurrentLocal;

  Set<String>? shiftPreSelection;
  String? shiftTargetClipId;
  String? shiftTargetTrackId;
  Offset? shiftDownGlobalPos;

  Map<String, _MultiClipDragSnapshot>? activeMultiDragSnapshots;
  Map<String, double>? activeMultiDragSlipOffsets;
  String? activeMultiDragLeadClipId;
  ClipDragGestureKind activeMultiDragGestureKind = ClipDragGestureKind.none;
  double lastLeadDeltaStartBeats = 0.0;
  double lastLeadDeltaLengthBeats = 0.0;
  bool observedLeadDragActive = false;
  bool isSyncingMultiDrag = false;
}

final Expando<_TimelineMarqueeAndMultiState> _marqueeStateByTimeline =
    Expando<_TimelineMarqueeAndMultiState>('timelineMarqueeAndMultiState');

extension _CenterArrangementTimelineMarqueeExt
    on CenterArrangementTimelineState {
  _TimelineMarqueeAndMultiState get _marqueeState =>
      _marqueeStateByTimeline[this] ??= _TimelineMarqueeAndMultiState();

  List<ArrangementTrackStrip> get _visibleOrderedStrips =>
      widget.controller.visibleOrderedTrackStrips();

  Offset? _globalToTrackLanesLocal(Offset globalPos) {
    final box =
        _trackLanesAreaKey.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize) return null;
    return box.globalToLocal(globalPos);
  }

  (double beat, int trackIndex) _lanesLocalToBeatAndTrack(Offset localPos) {
    final safePpb = pxPerBeat > 0.0 ? pxPerBeat : 28.0;
    final laneX = math.max(0.0, localPos.dx - _clipLaneLeftInset);
    final beat = math.max(0.0, scrollStartBeat + (laneX / safePpb));
    final scrollY =
        _effectiveLanesScrollController.hasClients
            ? _effectiveLanesScrollController.offset
            : 0.0;
    final contentY = math.max(0.0, localPos.dy + scrollY);
    final strips = _visibleOrderedStrips;
    double cursorY = 0.0;
    for (int i = 0; i < strips.length; i++) {
      final h =
          _computeTrackRowHeight(strips[i]) +
          computeExpandedTrackExtraDrawerHeight(
            widget.controller,
            strips[i].trackId,
          ) +
          0.8;
      if (contentY < cursorY + h || i == strips.length - 1) {
        return (beat, i);
      }
      cursorY += h;
    }
    return (beat, 0);
  }

  void _recordEmptyLanePointerDown(Offset globalPos) {
    _marqueeState.emptyLanePointerDownGlobal = globalPos;
  }

  void _startMarqueeDragAtGlobal(Offset globalPos) {
    final anchorGlobal = _marqueeState.emptyLanePointerDownGlobal ?? globalPos;
    final anchorLocal = _globalToTrackLanesLocal(anchorGlobal);
    final curLocal = _globalToTrackLanesLocal(globalPos) ?? anchorLocal;
    if (anchorLocal == null || curLocal == null) return;
    final (startBeat, trackIdx) = _lanesLocalToBeatAndTrack(anchorLocal);
    final st = _marqueeState;
    st
      ..isMarqueeDragging = true
      ..marqueeAnchorLocal = anchorLocal
      ..marqueeCurrentLocal = curLocal;
    widget.controller.arrangerSelection.startMarquee(
      startBeat: startBeat,
      trackIndex: trackIdx,
      screenOffset: anchorLocal,
    );
    if ((curLocal - anchorLocal).distance > 1.0) {
      _updateMarqueeDragAtGlobal(globalPos);
      return;
    }
    if (mounted) _requestTimelineRebuild();
  }

  void _updateMarqueeDragAtGlobal(Offset globalPos) {
    final st = _marqueeState;
    if (!st.isMarqueeDragging) return;
    final local = _globalToTrackLanesLocal(globalPos);
    if (local == null) return;
    st.marqueeCurrentLocal = local;
    final anchor = st.marqueeAnchorLocal ?? local;
    final (b1, t1) = _lanesLocalToBeatAndTrack(anchor);
    final (b2, t2) = _lanesLocalToBeatAndTrack(local);
    final minBeat = math.min(b1, b2);
    final maxBeat = math.max(b1, b2);
    final minTrack = math.min(t1, t2);
    final maxTrack = math.max(t1, t2);

    final strips = _visibleOrderedStrips;
    final trackOrder = <TrackId>[
      for (int i = 0; i < strips.length; i++)
        widget.controller.resolveTrackIdForDevice(strips[i].trackId),
    ];
    final hitIds = <String>[];
    if (HardwareKeyboard.instance.isShiftPressed) {
      hitIds.addAll(widget.controller.selectedClipIds);
    }
    for (int i = minTrack; i <= maxTrack && i < strips.length; i++) {
      if (i < 0) continue;
      for (final clip in widget.controller.clipsForTrack(strips[i].trackId)) {
        final cStart = clip.startBeat;
        final cEnd = cStart + clip.lengthBeats;
        if (cStart < maxBeat &&
            cEnd > minBeat &&
            !hitIds.contains(clip.clipId)) {
          hitIds.add(clip.clipId);
        }
      }
    }
    widget.controller.arrangerSelection.updateMarquee(
      currentBeat: b2,
      currentTrackIndex: t2,
      screenOffset: local,
      trackOrder: trackOrder,
      addToExisting: HardwareKeyboard.instance.isShiftPressed,
    );
    widget.controller.setSelectedArrangementClipIds(hitIds);
    if (mounted) _requestTimelineRebuild();
  }

  void _endMarqueeDrag() {
    final st = _marqueeState;
    st.emptyLanePointerDownGlobal = null;
    if (!st.isMarqueeDragging) return;
    st
      ..isMarqueeDragging = false
      ..marqueeAnchorLocal = null
      ..marqueeCurrentLocal = null;
    widget.controller.arrangerSelection.endMarquee();
    if (mounted) _requestTimelineRebuild();
  }

  Widget _buildMarqueeSelectionOverlay() {
    final st = _marqueeState;
    if (!st.isMarqueeDragging ||
        st.marqueeAnchorLocal == null ||
        st.marqueeCurrentLocal == null) {
      return const SizedBox.shrink();
    }
    final rect = Rect.fromPoints(
      st.marqueeAnchorLocal!,
      st.marqueeCurrentLocal!,
    );
    final accent =
        _isTimelineLightMode
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;
    return Positioned.fromRect(
      rect: rect,
      child: IgnorePointer(
        child: Container(
          key: const Key('timeline_marquee_selection_rect'),
          decoration: BoxDecoration(
            color: accent.withValues(alpha: 0.14),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: accent.withValues(alpha: 0.85),
              width: 0.8,
            ),
          ),
        ),
      ),
    );
  }

  Widget _wrapClipCardForMultiSelect({
    required ArrangementTrackStrip strip,
    required ArrangementClipBlock clip,
    required Widget child,
  }) {
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (PointerDownEvent ev) {
        final st = _marqueeState;
        final isShift = HardwareKeyboard.instance.isShiftPressed;
        if (isShift) {
          final pre = Set<String>.from(widget.controller.selectedClipIds);
          if (pre.isEmpty && widget.controller.activeClipId != null) {
            pre.add(widget.controller.activeClipId!);
          }
          st
            ..shiftPreSelection = pre
            ..shiftTargetClipId = clip.clipId
            ..shiftTargetTrackId = strip.trackId
            ..shiftDownGlobalPos = ev.position;
          return;
        }
        final sel = widget.controller.selectedClipIds;
        if (sel.length > 1 && sel.contains(clip.clipId)) {
          final snaps = <String, _MultiClipDragSnapshot>{};
          final slips = <String, double>{};
          for (final cid in sel) {
            final blk = _findClipAnywhere(cid);
            if (blk != null) {
              if (widget.controller.arranger.findClipBlock(cid) == null) {
                for (final tc in widget.controller.clipsForTrack(blk.trackId)) {
                  if (widget.controller.arranger.findClipBlock(tc.clipId) ==
                      null) {
                    widget.controller.arranger.insertClipBlock(tc);
                  }
                }
              }
              snaps[cid] = (
                trackId: blk.trackId,
                startBeat: blk.startBeat,
                lengthBeats: blk.lengthBeats,
              );
              slips[cid] = blk.slipOffsetBeats;
            }
          }
          if (snaps.length > 1) {
            widget.controller.arranger.suppressSingleLeadCommitForMultiDrag =
                true;
            st
              ..activeMultiDragSnapshots = snaps
              ..activeMultiDragSlipOffsets = slips
              ..activeMultiDragLeadClipId = clip.clipId
              ..activeMultiDragGestureKind = ClipDragGestureKind.none
              ..lastLeadDeltaStartBeats = 0.0
              ..lastLeadDeltaLengthBeats = 0.0
              ..observedLeadDragActive = false;
          } else {
            widget.controller.arranger.suppressSingleLeadCommitForMultiDrag =
                false;
          }
        } else {
          widget.controller.arranger.suppressSingleLeadCommitForMultiDrag =
              false;
          st
            ..activeMultiDragSnapshots = null
            ..activeMultiDragSlipOffsets = null
            ..activeMultiDragLeadClipId = null
            ..activeMultiDragGestureKind = ClipDragGestureKind.none
            ..lastLeadDeltaStartBeats = 0.0
            ..lastLeadDeltaLengthBeats = 0.0
            ..observedLeadDragActive = false;
        }
      },
      onPointerUp: (PointerUpEvent ev) {
        final st = _marqueeState;
        final targetCid = st.shiftTargetClipId;
        final pre = st.shiftPreSelection;
        final downPos = st.shiftDownGlobalPos;
        if (targetCid == clip.clipId && pre != null && downPos != null) {
          final dist = (ev.position - downPos).distance;
          final targetTid = st.shiftTargetTrackId;
          st
            ..shiftPreSelection = null
            ..shiftTargetClipId = null
            ..shiftTargetTrackId = null
            ..shiftDownGlobalPos = null;
          if (dist < 10.0) {
            final cid = clip.clipId;
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (!mounted) return;
              final next = Set<String>.from(pre);
              if (!next.remove(cid)) {
                next.add(cid);
              }
              widget.controller.setSelectedArrangementClipIds(
                next,
                primaryClipId:
                    next.contains(cid)
                        ? cid
                        : (next.isNotEmpty ? next.last : null),
              );
              if (targetTid != null && next.contains(cid)) {
                widget.controller.selectInstrument(targetTid, switchTab: true);
              }
            });
          }
        }
      },
      child: child,
    );
  }

  ArrangementClipBlock? _findClipAnywhere(String clipId) {
    final direct = widget.controller.arranger.findClipBlock(clipId);
    if (direct != null) return direct;
    for (final strip in widget.controller.arrangementTrackStrips) {
      for (final c in widget.controller.clipsForTrack(strip.trackId)) {
        if (c.clipId == clipId) return c;
      }
    }
    return null;
  }

  String _resolvePostCommitClipId({
    required String trackId,
    required String originalClipId,
    required double expectedStartBeat,
  }) {
    if (_findClipAnywhere(originalClipId) != null) return originalClipId;
    for (final c in widget.controller.clipsForTrack(trackId)) {
      if ((c.startBeat - expectedStartBeat).abs() < 0.05) {
        return c.clipId;
      }
    }
    return originalClipId;
  }

  void _trimStartMultiSelectedClipsCoherently({
    required Map<String, _MultiClipDragSnapshot> snapshots,
    required Map<String, double>? slipOffsets,
    required String leadClipId,
    required double deltaStartBeats,
    required bool commit,
  }) {
    final pendingBatch = <Map<String, Object?>>[];
    final pendingResolve =
        <({String trackId, String origId, double nextStart})>[];
    String? resolvedLeadId;
    double leadNextStart = 0.0;
    String? leadTrackId;
    for (final entry in snapshots.entries) {
      final snap = entry.value;
      final origEnd = snap.startBeat + snap.lengthBeats;
      final maxStart = math.max(0.0, origEnd - 0.25);
      final nextStart = math.max(
        0.0,
        math.min(snap.startBeat + deltaStartBeats, maxStart),
      );
      final actualDelta = nextStart - snap.startBeat;
      final nextLen = math.max(0.25, origEnd - nextStart);
      if (entry.key == leadClipId) {
        leadNextStart = nextStart;
        leadTrackId = snap.trackId;
        resolvedLeadId = entry.key;
      } else {
        final cur = _findClipAnywhere(entry.key);
        if (cur != null) {
          final origSlip = slipOffsets?[entry.key] ?? cur.slipOffsetBeats;
          widget.controller.arranger.insertClipBlock(
            cur.copyWith(
              startBeat: nextStart,
              lengthBeats: nextLen,
              durationBeats: nextLen,
              slipOffsetBeats: origSlip + actualDelta,
            ),
          );
        }
        pendingResolve.add((
          trackId: snap.trackId,
          origId: entry.key,
          nextStart: nextStart,
        ));
      }
      if (commit) {
        final newStartBar = widget.controller.beatToContinuousBar(nextStart);
        final newEndBar = widget.controller.beatToContinuousBar(
          nextStart + nextLen,
        );
        pendingBatch.add(<String, Object?>{
          'kind': 'trim',
          'track_id': snap.trackId,
          'clip_id': entry.key,
          'new_start_bar': newStartBar,
          'new_length_bars': math.max(0.0625, newEndBar - newStartBar),
        });
      }
    }
    if (commit && pendingBatch.isNotEmpty) {
      widget.controller.dispatchStudioEvent(<String, Object?>{
        'event_kind': 'batch_clip_mutations',
        'mutations': pendingBatch,
      });
    }
    final resolvedIds = <String>[];
    if (leadTrackId != null) {
      resolvedLeadId =
          commit
              ? _resolvePostCommitClipId(
                trackId: leadTrackId,
                originalClipId: leadClipId,
                expectedStartBeat: leadNextStart,
              )
              : leadClipId;
      resolvedIds.add(resolvedLeadId);
    }
    for (final item in pendingResolve) {
      resolvedIds.add(
        commit
            ? _resolvePostCommitClipId(
              trackId: item.trackId,
              originalClipId: item.origId,
              expectedStartBeat: item.nextStart,
            )
            : item.origId,
      );
    }
    widget.controller.setSelectedArrangementClipIds(
      resolvedIds,
      primaryClipId: resolvedLeadId ?? leadClipId,
    );
    if (commit) {
      widget.controller.syncStoreSlicesFromCurrentState();
    }
  }

  void _dispatchMultiClipDragByKind({
    required ClipDragGestureKind kind,
    required Map<String, _MultiClipDragSnapshot> snaps,
    required Map<String, double>? slipOffsets,
    required String leadId,
    required double dStart,
    required double dLen,
    required bool commit,
  }) {
    switch (kind) {
      case ClipDragGestureKind.trimStart:
        if (dStart.abs() > 1e-4) {
          _trimStartMultiSelectedClipsCoherently(
            snapshots: snaps,
            slipOffsets: slipOffsets,
            leadClipId: leadId,
            deltaStartBeats: dStart,
            commit: commit,
          );
        }
      case ClipDragGestureKind.trimEnd:
        if (dLen.abs() > 1e-4) {
          widget.controller.trimEndMultiSelectedClipsCoherently(
            snapshots: snaps,
            leadClipId: leadId,
            deltaLengthBeats: dLen,
            commit: commit,
          );
        }
      case ClipDragGestureKind.move:
        if (dStart.abs() > 1e-4) {
          widget.controller.moveMultiSelectedClipsCoherently(
            snapshots: snaps,
            leadClipId: leadId,
            deltaBeats: dStart,
            commit: commit,
          );
        }
      case ClipDragGestureKind.slip:
      case ClipDragGestureKind.loop:
      case ClipDragGestureKind.none:
        break;
    }
  }

  void _syncMultiClipDragFromArranger() {
    final st = _marqueeState;
    if (st.isSyncingMultiDrag) return;
    final snaps = st.activeMultiDragSnapshots;
    final leadId = st.activeMultiDragLeadClipId;
    if (snaps == null || leadId == null || snaps.length <= 1) return;
    final leadOrig = snaps[leadId];
    if (leadOrig == null) return;

    final dragId = widget.controller.arranger.activeDragClipId;
    final curKind = widget.controller.arranger.activeDragGestureKind;
    if (dragId == leadId) {
      final leadCur = _findClipAnywhere(leadId);
      if (leadCur == null) return;
      st.observedLeadDragActive = true;
      if (curKind != ClipDragGestureKind.none) {
        st.activeMultiDragGestureKind = curKind;
      }
      final kind = st.activeMultiDragGestureKind;
      final dStart = leadCur.startBeat - leadOrig.startBeat;
      final dLen = leadCur.lengthBeats - leadOrig.lengthBeats;
      st
        ..lastLeadDeltaStartBeats = dStart
        ..lastLeadDeltaLengthBeats = dLen;
      st.isSyncingMultiDrag = true;
      try {
        _dispatchMultiClipDragByKind(
          kind: kind,
          snaps: snaps,
          slipOffsets: st.activeMultiDragSlipOffsets,
          leadId: leadId,
          dStart: dStart,
          dLen: dLen,
          commit: false,
        );
      } finally {
        st.isSyncingMultiDrag = false;
      }
    } else if (dragId == null && st.observedLeadDragActive) {
      final leadCur = _findClipAnywhere(leadId);
      final kind =
          curKind != ClipDragGestureKind.none
              ? curKind
              : st.activeMultiDragGestureKind;
      final slipOffsets = st.activeMultiDragSlipOffsets;
      final dStart =
          leadCur != null
              ? leadCur.startBeat - leadOrig.startBeat
              : st.lastLeadDeltaStartBeats;
      final dLen =
          leadCur != null
              ? leadCur.lengthBeats - leadOrig.lengthBeats
              : st.lastLeadDeltaLengthBeats;
      widget.controller.arranger.suppressSingleLeadCommitForMultiDrag = false;
      st
        ..activeMultiDragSnapshots = null
        ..activeMultiDragSlipOffsets = null
        ..activeMultiDragLeadClipId = null
        ..activeMultiDragGestureKind = ClipDragGestureKind.none
        ..lastLeadDeltaStartBeats = 0.0
        ..lastLeadDeltaLengthBeats = 0.0
        ..observedLeadDragActive = false
        ..isSyncingMultiDrag = true;
      try {
        _dispatchMultiClipDragByKind(
          kind: kind,
          snaps: snaps,
          slipOffsets: slipOffsets,
          leadId: leadId,
          dStart: dStart,
          dLen: dLen,
          commit: true,
        );
      } finally {
        st.isSyncingMultiDrag = false;
      }
    } else if (dragId == null && !st.observedLeadDragActive) {
      widget.controller.arranger.suppressSingleLeadCommitForMultiDrag = false;
    }
  }

  bool _handleStandaloneMultiClipShortcut(KeyEvent event) {
    if (event is! KeyDownEvent) return false;
    if (TextFocusPolicy.isTextInputFocused()) return false;
    final isCmdOrCtrl =
        HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed;
    final key = event.logicalKey;
    if (isCmdOrCtrl && key == LogicalKeyboardKey.keyC) {
      widget.controller.copyMultiSelectedClips();
      return true;
    }
    if (isCmdOrCtrl && key == LogicalKeyboardKey.keyV) {
      widget.controller.pasteMultiSelectedClipsAtBeat(_liveCurrentBeat);
      return true;
    }
    if (isCmdOrCtrl && key == LogicalKeyboardKey.keyD) {
      final isShift = HardwareKeyboard.instance.isShiftPressed;
      final isAlt = HardwareKeyboard.instance.isAltPressed;
      if (!isShift && !isAlt) {
        final selIds = widget.controller.selectedClipIds.toList(
          growable: false,
        );
        if (selIds.length > 1) {
          widget.controller.duplicateMultiSelectedClips();
          return true;
        }
        if (selIds.length == 1) {
          widget.controller.duplicateArrangementClip(selIds.first);
          return true;
        }
        final activeId =
            widget.controller.selectedArrangementClipId ??
            widget.controller.activeClipId;
        if (activeId != null && activeId.isNotEmpty) {
          widget.controller.duplicateArrangementClip(activeId);
          return true;
        }
      }
    }
    if (isCmdOrCtrl && key == LogicalKeyboardKey.keyJ) {
      widget.controller.consolidateSelectedArrangementClips();
      return true;
    }
    if (!isCmdOrCtrl &&
        (key == LogicalKeyboardKey.delete ||
            key == LogicalKeyboardKey.backspace)) {
      if (widget.controller.selectedClipIds.isNotEmpty ||
          widget.controller.activeClipId != null) {
        widget.controller.deleteMultiSelectedClips();
        return true;
      }
    }
    return false;
  }

  bool _isFolderOrBusStrip(ArrangementTrackStrip strip) {
    final tid = strip.trackId.trim();
    if (tid.isEmpty) return false;
    if (widget.controller.isFolderBusTrack(tid)) return true;
    final tidLower = tid.toLowerCase();
    for (final inst in widget.controller.lens.instruments) {
      if (inst.instrumentId.toLowerCase() == tidLower) {
        final m = inst.moduleType.toLowerCase();
        if (m == 'bus' || m == 'folderbus' || m == 'busgroup') return true;
      }
    }
    final mixerTracks = widget.controller.store.tracksMixerSlice?.tracks;
    if (mixerTracks != null) {
      for (final t in mixerTracks) {
        if (t.name.toLowerCase() == tidLower &&
            t.trackType.toLowerCase().contains('bus')) {
          return true;
        }
      }
    }
    return false;
  }

  void _selectCanonicalTrackStrip(
    ArrangementTrackStrip strip,
    int fallbackIdx,
  ) {
    final fullIdx = widget.controller.arrangementTrackStrips.indexWhere(
      (s) => s.trackId == strip.trackId,
    );
    widget.controller.selectTrackByIndex(fullIdx >= 0 ? fullIdx : fallbackIdx);
  }

  Widget _buildExpandedTrackInlineAutomationSubRow({
    required ArrangementTrackStrip strip,
    required double currentBeat,
  }) {
    final clips = widget.controller.clipsForTrack(strip.trackId);
    final cutHz =
        widget.controller.cutoffLensForTrack(strip.trackId)?.frequencyHzValue;
    final isHz = cutHz != null;
    final minVal = isHz ? 20.0 : -36.0;
    final maxVal = isHz ? 20000.0 : 6.0;
    final defaultVal = isHz ? cutHz : strip.volumeDb.clamp(-36.0, 6.0);
    final points = <AutomationPointData>[];
    final curveShape = widget.controller.trackAutomationCurveShape(
      strip.trackId,
    );
    final curveTag =
        curveShape == AutomationCurveShape.linear
            ? '#lin'
            : (curveShape == AutomationCurveShape.exponential
                ? '#exp'
                : '#smooth');
    for (final c in clips) {
      for (final pt in c.automationPoints) {
        final beat = c.startBeat + pt.dx.clamp(0.0, 1.0) * c.lengthBeats;
        final val =
            isHz
                ? (minVal * math.pow(maxVal / minVal, pt.dy.clamp(0.0, 1.0)))
                    .toDouble()
                : (minVal + pt.dy.clamp(0.0, 1.0) * (maxVal - minVal));
        points.add(
          AutomationPointData(beat: beat, value: val, curveType: curveTag),
        );
      }
    }
    if (points.isEmpty) {
      points.add(
        AutomationPointData(beat: 0.0, value: defaultVal, curveType: curveTag),
      );
    }
    final lane = AutomationLaneData(
      laneId: strip.trackId.hashCode.abs() % 10000,
      parameterPath: '${strip.trackId}.${isHz ? 'cutoff' : 'volume'}',
      unit: isHz ? TonaUnit.hz : TonaUnit.db,
      minValue: minVal,
      maxValue: maxVal,
      defaultValue: defaultVal,
      points: points,
    );
    final tid = widget.controller.resolveTrackIdForDevice(strip.trackId);
    return Container(
      height: 44.0,
      color: _effectiveTimelineTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 2.0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (!widget.useTrackHeaderColumn &&
              (widget.showInPlaceMixerColumn ||
                  widget.showIntegratedTrackHeaders))
            SizedBox(
              width:
                  widget.showInPlaceMixerColumn
                      ? widget.inPlaceMixerWidth - 8.0
                      : _resolvedLeftColWidth,
            ),
          Expanded(
            child: AutomationLanesView(
              trackId: tid,
              totalTimelineBeats: totalTimelineBeats,
              beatsPerBar: _beatsPerBar,
              scrollStartBeat: scrollStartBeat,
              pxPerBeat: pxPerBeat,
              currentBeat: currentBeat,
              laneHeight: 38.0,
              showHeader: false,
              cardMargin: EdgeInsets.zero,
              recordMode: widget.controller.automationRecordMode,
              onRecordModeChanged: widget.controller.setAutomationRecordMode,
              lanes: <AutomationLaneData>[lane],
              onIntent:
                  (StudioIntent intent) => widget.controller.postIntent(intent),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildRulerWithMeterMarkers({
    required List<SectionLens> sections,
    required double rulerW,
  }) {
    final meterChanges = widget.controller.songMeterChanges;
    final baseSig = widget.controller.transport.timeSignature;
    final st = _effectiveTimelineTheme;
    final accent =
        _isTimelineLightMode
            ? const Color(0xFFB45309)
            : AppConstants.accentAmber;
    return GestureDetector(
      key: const Key('timeline_bar_ruler_meter_menu_zone'),
      behavior: HitTestBehavior.translucent,
      excludeFromSemantics: true,
      onVerticalDragStart: (DragStartDetails d) {
        _rulerZoomAnchorBeat = math.max(
          0.0,
          scrollStartBeat + (d.localPosition.dx / math.max(1.0, pxPerBeat)),
        );
      },
      onVerticalDragUpdate: (DragUpdateDetails d) {
        if (d.delta.dy == 0.0) return;
        final anchor =
            _rulerZoomAnchorBeat ??
            math.max(
              0.0,
              scrollStartBeat + (d.localPosition.dx / math.max(1.0, pxPerBeat)),
            );
        final factor = math.exp(d.delta.dy * 0.015).clamp(0.5, 2.0);
        widget.controller.arranger.zoomAtBeat(anchor, factor);
      },
      onVerticalDragEnd: (_) => _rulerZoomAnchorBeat = null,
      onVerticalDragCancel: () => _rulerZoomAnchorBeat = null,
      onSecondaryTapUp: (TapUpDetails d) {
        final beat = math.max(
          0.0,
          scrollStartBeat + (d.localPosition.dx / math.max(1.0, pxPerBeat)),
        );
        final bar =
            resolveMeterBarSpanAtBeat(
              beat: beat,
              baseTimeSignature: baseSig,
              meterChanges: meterChanges,
            ).barNumber;
        unawaited(_openRulerMeterContextMenu(context, d.globalPosition, bar));
      },
      child: Stack(
        clipBehavior: Clip.none,
        children: <Widget>[
          TimelineRulerAndMarkers(
            controller: widget.controller,
            scrollStartBeat: scrollStartBeat,
            pxPerBeat: pxPerBeat,
            totalBeats: totalTimelineBeats,
            finestSubdivision: finestSubdivision,
            sections: sections,
            onSeek:
                (double b) =>
                    widget.controller.seekToBeat(b, wrapToLoop: false),
          ),
          for (final mc in meterChanges)
            Builder(
              builder: (BuildContext ctx) {
                final barBeat = computeStartBeatForMeterBar(
                  targetBar: mc.bar,
                  baseTimeSignature: baseSig,
                  meterChanges: meterChanges,
                );
                final x = (barBeat - scrollStartBeat) * pxPerBeat;
                if (x < -36.0 || x > rulerW + 12.0) {
                  return const SizedBox.shrink();
                }
                return Positioned(
                  left: x.clamp(0.0, math.max(0.0, rulerW - 32.0)),
                  top: 1.0,
                  child: GestureDetector(
                    key: Key('timeline_meter_marker_bar_${mc.bar}'),
                    behavior: HitTestBehavior.opaque,
                    onTap:
                        () => unawaited(_showMidSongMeterDialog(ctx, mc.bar)),
                    onSecondaryTap:
                        () => widget.controller.deleteSongMeterChange(mc.bar),
                    child: Container(
                      height: 15.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      decoration: BoxDecoration(
                        color: st.surface.withValues(alpha: 0.94),
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: accent.withValues(alpha: 0.8),
                          width: 0.8,
                        ),
                      ),
                      alignment: Alignment.center,
                      child: Text(
                        '${mc.numerator}/${mc.denominator}',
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
                  ),
                );
              },
            ),
        ],
      ),
    );
  }

  Future<void> _openRulerMeterContextMenu(
    BuildContext ctx,
    Offset globalPos,
    int bar,
  ) async {
    final overlay =
        Overlay.of(ctx, rootOverlay: true).context.findRenderObject()
            as RenderBox?;
    if (overlay == null) return;
    final st = _effectiveTimelineTheme;
    final hasExisting = widget.controller.songMeterChanges.any(
      (m) => m.bar == bar,
    );
    final action = await showMenu<String>(
      context: ctx,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        globalPos & const Size(1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        PopupMenuItem<String>(
          key: const Key('ruler_add_meter_change_item'),
          value: 'add',
          height: 28.0,
          child: Text(
            hasExisting
                ? 'Edit Time Signature at Bar $bar…'
                : 'Add Time Signature Change at Bar $bar…',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              fontWeight: FontWeight.w600,
              color: st.primaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
        if (hasExisting)
          PopupMenuItem<String>(
            key: const Key('ruler_delete_meter_change_item'),
            value: 'delete',
            height: 28.0,
            child: Text(
              'Delete Time Signature at Bar $bar',
              style: const TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.5,
                fontWeight: FontWeight.w600,
                color: AppConstants.accentCoral,
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
      ],
    );
    if (!ctx.mounted || action == null) return;
    if (action == 'delete') {
      widget.controller.deleteSongMeterChange(bar);
    } else if (action == 'add') {
      await _showMidSongMeterDialog(ctx, bar);
    }
  }

  Future<void> _showMidSongMeterDialog(BuildContext ctx, int bar) async {
    final st = _effectiveTimelineTheme;
    const presets = <(int, int)>[
      (3, 4),
      (4, 4),
      (5, 4),
      (6, 8),
      (7, 8),
      (12, 8),
    ];
    final chosen = await showDialog<(int, int)>(
      context: ctx,
      builder:
          (BuildContext dialogCtx) => AlertDialog(
            key: const Key('timeline_mid_song_meter_dialog'),
            backgroundColor: st.surface,
            surfaceTintColor: Colors.transparent,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10.0),
              side: BorderSide(color: st.divider, width: 0.8),
            ),
            title: Text(
              'Time Signature at Bar $bar',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 12.0,
                fontWeight: FontWeight.w700,
                color: st.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            content: Wrap(
              spacing: 6.0,
              runSpacing: 6.0,
              children: <Widget>[
                for (final (int n, int d) in presets)
                  InkWell(
                    key: Key('meter_preset_${n}_$d'),
                    onTap: () => Navigator.of(dialogCtx).pop((n, d)),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10.0,
                        vertical: 6.0,
                      ),
                      decoration: BoxDecoration(
                        color: st.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(color: st.divider, width: 0.8),
                      ),
                      child: Text(
                        '$n/$d',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 11.0,
                          fontWeight: FontWeight.w700,
                          color: st.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(dialogCtx).pop(),
                style: TextButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    side: BorderSide(color: st.divider, width: 0.8),
                  ),
                ),
                child: Text(
                  'Cancel',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: st.secondaryText,
                  ),
                ),
              ),
            ],
          ),
    );
    if (chosen != null) {
      widget.controller.upsertSongMeterChange(
        bar: bar,
        numerator: chosen.$1,
        denominator: chosen.$2,
      );
    }
  }
}
