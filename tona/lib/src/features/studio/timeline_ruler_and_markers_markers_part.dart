part of 'timeline_ruler_and_markers.dart';

extension _TimelineRulerMarkersBandExt on _TimelineRulerAndMarkersState {
  void _onMarkerTapped(CueMarkerData m) {
    widget.controller.seekToBeat(m.beat);
    widget.onSeek?.call(m.beat);
    widget.controller.activeOpenCommentThreadId = m.id;
    _requestRulerStateRebuild();
  }

  void _resolveMarker(CueMarkerData marker) {
    _localMarkers.removeWhere(
      (loc) =>
          loc.id == marker.id ||
          (loc.beat == marker.beat && loc.label == marker.label),
    );
    for (final t in widget.controller.reviewCommentThreads) {
      if (!t.isResolved &&
          (t.id == marker.id ||
              (t.barBeat == marker.beat &&
                  t.messages.isNotEmpty &&
                  t.messages.first.contentMarkdown == marker.label))) {
        widget.controller.resolveReviewComment(t.id);
      }
    }
    for (final p in widget.controller.timelineCommentPins) {
      if (!p.isResolved &&
          (p.pinId == marker.id ||
              (p.startBeat == marker.beat && p.commentText == marker.label))) {
        widget.controller.resolveCommentPin(p.pinId);
      }
    }
    final sliceMarkers = widget.controller.store.arrangementSlice?.markers;
    if (sliceMarkers != null) {
      final matching =
          sliceMarkers
              .where(
                (m) =>
                    '${m.id.value}' == marker.id ||
                    (m.position.value == marker.beat &&
                        m.label == marker.label),
              )
              .toList();
      if (matching.isNotEmpty) {
        for (final m in matching) {
          widget.controller.deleteMarker(
            m.position.value,
            m.label,
            markerId: '${m.id.value}',
          );
        }
        final afterArr = widget.controller.store.arrangementSlice;
        if (afterArr != null && afterArr.markers.isNotEmpty) {
          final remaining =
              afterArr.markers
                  .where(
                    (m) =>
                        '${m.id.value}' != marker.id &&
                        !(m.position.value == marker.beat &&
                            m.label == marker.label),
                  )
                  .toList();
          if (remaining.length != afterArr.markers.length) {
            widget
                .controller
                .store
                .arrangementSliceNotifier
                .value = ArrangementSlice(
              sliceVersion: SliceVersion(afterArr.sliceVersion.value + 1),
              clips: afterArr.clips,
              markers: remaining,
              sections: afterArr.sections,
            );
          }
        }
      } else {
        widget.controller.resolveReviewComment(marker.id);
      }
    } else {
      widget.controller.resolveReviewComment(marker.id);
    }
    widget.controller.activeOpenCommentThreadId = null;
    _requestRulerStateRebuild();
  }

  List<CueMarkerData> _gatherAllMarkers() {
    final result = <CueMarkerData>[];
    final seen = <String>{};
    final bpb = _beatsPerBar;
    final sig = widget.controller.transport.timeSignature;
    final changes = widget.controller.songMeterChanges;
    void addUnique(CueMarkerData m) {
      if (seen.add('${m.beat}_${m.label}')) result.add(m);
    }

    for (final t in widget.controller.reviewCommentThreads) {
      if (!t.isResolved && t.barBeat != null) {
        final txt =
            t.messages.isNotEmpty
                ? t.messages.first.contentMarkdown
                : t.authorName;
        addUnique(
          CueMarkerData(
            id: t.id,
            beat: t.barBeat!,
            label: txt,
            color: AppConstants.accentCyan,
            beatsPerBar: bpb,
            isReviewComment: true,
            timeSignature: sig,
            meterChanges: changes,
          ),
        );
      }
    }

    final sliceMarkers = widget.controller.store.arrangementSlice?.markers;
    if (sliceMarkers != null) {
      for (final m in sliceMarkers) {
        final beat =
            (_dragMarkerId == '${m.id.value}' && _dragMarkerPreviewBeat != null)
                ? _dragMarkerPreviewBeat!
                : m.position.value;
        if (!result.any(
          (e) => e.label == m.label && (e.beat - beat).abs() <= bpb,
        )) {
          Color c = AppConstants.accentAmber;
          if (m.colorHex != null && m.colorHex!.startsWith('#')) {
            final hex = m.colorHex!.substring(1);
            final val = int.tryParse(hex, radix: 16);
            if (val != null) {
              c = Color(hex.length == 6 ? 0xFF000000 | val : val);
            }
          }
          addUnique(
            CueMarkerData(
              id: '${m.id.value}',
              beat: beat,
              label: m.label,
              color: c,
              beatsPerBar: bpb,
              timeSignature: sig,
              meterChanges: changes,
            ),
          );
        }
      }
    }

    for (final p in widget.controller.timelineCommentPins) {
      if (!p.isResolved) {
        addUnique(
          CueMarkerData(
            id: p.pinId,
            beat: p.startBeat,
            label:
                p.commentText.isNotEmpty ? p.commentText : p.authorDisplayName,
            color: p.color,
            beatsPerBar: bpb,
            isReviewComment: true,
            timeSignature: sig,
            meterChanges: changes,
          ),
        );
      }
    }

    for (final loc in _localMarkers) {
      final beat =
          (_dragMarkerId == loc.id && _dragMarkerPreviewBeat != null)
              ? _dragMarkerPreviewBeat!
              : loc.beat;
      addUnique(
        CueMarkerData(
          id: loc.id,
          beat: beat,
          label: loc.label,
          color: loc.color,
          beatsPerBar: bpb,
          timeSignature: sig,
          meterChanges: changes,
        ),
      );
    }

    result.sort((a, b) => a.beat.compareTo(b.beat));
    return result;
  }

  void _beginMarkerDrag(CueMarkerData m) {
    _dragMarkerId = m.id;
    _dragMarkerOrigBeat = m.beat;
    _dragMarkerOrigLabel = m.label;
    _dragMarkerRawBeat = m.beat;
    _dragMarkerPreviewBeat = m.beat;
    _requestRulerStateRebuild();
  }

  void _updateMarkerDrag(CueMarkerData m, DragUpdateDetails d) {
    final nextRaw = math.max(
      0.0,
      (_dragMarkerRawBeat ?? m.beat) + d.delta.dx / math.max(1.0, _pxPerBeat),
    );
    final snapped = widget.controller.arranger.snapBeatToGrid(
      nextRaw,
      magneticSnapEnabled: widget.controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
      tripletGridEnabled: widget.controller.tripletGridEnabled,
    );
    _dragMarkerRawBeat = nextRaw;
    _dragMarkerPreviewBeat = math.max(0.0, snapped);
    _requestRulerStateRebuild();
  }

  void _endMarkerDrag(CueMarkerData m, {required bool commit}) {
    final origBeat = _dragMarkerOrigBeat ?? m.beat;
    final origLabel = _dragMarkerOrigLabel ?? m.label;
    final finalBeat = _dragMarkerPreviewBeat ?? origBeat;
    _dragMarkerId = _dragMarkerOrigLabel = null;
    _dragMarkerOrigBeat = _dragMarkerRawBeat = _dragMarkerPreviewBeat = null;
    _requestRulerStateRebuild();
    if (commit) {
      widget.controller.upsertMarker(
        finalBeat,
        origLabel,
        oldBeat: origBeat,
        oldLabel: origLabel,
      );
    }
  }

  Widget _buildMarkerChip({
    required CueMarkerData m,
    required double effectiveLeft,
    required Color markerFgColor,
    required bool isLightMode,
  }) {
    final chipBeatInt =
        (_dragMarkerId == m.id && _dragMarkerOrigBeat != null
                ? _dragMarkerOrigBeat!
                : m.beat)
            .toInt();
    return Positioned(
      key: ValueKey<String>('marker_slot_${m.id}'),
      left: effectiveLeft,
      top: 1.0,
      height: 16.0,
      child: Builder(
        builder:
            (BuildContext chipCtx) => TonaZeroLatencyTap(
              key: ValueKey<String>('marker_zlt_${m.id}'),
              gestureKey: Key('timeline_marker_chip_$chipBeatInt'),
              behavior: HitTestBehavior.opaque,
              dragStartBehavior: DragStartBehavior.down,
              onTap: () => _onMarkerTapped(m),
              onDoubleTap: () {
                if (m.isReviewComment) {
                  _resolveMarker(m);
                } else {
                  final box = chipCtx.findRenderObject() as RenderBox?;
                  final pos =
                      box != null
                          ? box.localToGlobal(Offset(0.0, box.size.height))
                          : Offset.zero;
                  unawaited(_openMarkerContextMenu(chipCtx, pos, m));
                }
              },
              onSecondaryTapUp:
                  (d) =>
                      m.isReviewComment
                          ? _resolveMarker(m)
                          : unawaited(
                            _openMarkerContextMenu(
                              chipCtx,
                              d.globalPosition,
                              m,
                            ),
                          ),
              onHorizontalDragStart:
                  m.isReviewComment ? null : (_) => _beginMarkerDrag(m),
              onHorizontalDragUpdate:
                  m.isReviewComment ? null : (d) => _updateMarkerDrag(m, d),
              onHorizontalDragEnd:
                  m.isReviewComment
                      ? null
                      : (_) => _endMarkerDrag(m, commit: true),
              onHorizontalDragCancel:
                  m.isReviewComment
                      ? null
                      : () => _endMarkerDrag(m, commit: false),
              child: Container(
                key: Key('timeline_comment_pin_${m.id}'),
                child: Container(
                  key: Key('timeline_marker_${m.label}'),
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  decoration: BoxDecoration(
                    color: markerFgColor.withValues(
                      alpha: isLightMode ? 0.16 : 0.22,
                    ),
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color: markerFgColor.withValues(alpha: 0.65),
                      width: 0.8,
                    ),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      key: Key('timeline_comment_bar_${m.barNumber}'),
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.flag,
                          size: 8.5,
                          color: markerFgColor,
                        ),
                        const SizedBox(width: 2.0),
                        Text(
                          m.label,
                          style: _TimelineRulerAndMarkersState._rulerMonoStyle(
                            markerFgColor,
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
  }

  Widget _buildActiveMarkerPopover({
    required CueMarkerData activeMarker,
    required StudioThemeData studioTheme,
    required Color activeCyan,
    required Color activeTeal,
  }) => Positioned(
    right: 8.0,
    top: 1.0,
    height: 16.0,
    child: Container(
      key: Key('timeline_comment_popover_${activeMarker.id}'),
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: activeCyan, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _resolveMarker(activeMarker),
              child: Container(
                key: Key('review_comment_popover_${activeMarker.id}'),
                height: 14.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                decoration: _TimelineRulerAndMarkersState._clearBadgeDeco,
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Bar ${activeMarker.barNumber}: ${activeMarker.label}',
                    style: _TimelineRulerAndMarkersState._rulerMonoStyle(
                      studioTheme.primaryText,
                      weight: FontWeight.w500,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 5.0),
            InkWell(
              key: Key('resolve_comment_button_${activeMarker.id}'),
              onTap: () => _resolveMarker(activeMarker),
              child: Container(
                height: 14.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                decoration: BoxDecoration(
                  color: activeTeal.withValues(alpha: 0.20),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: activeTeal.withValues(alpha: 0.55),
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Resolve',
                    style: _TimelineRulerAndMarkersState._rulerMonoStyle(
                      activeTeal,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    ),
  );

  Widget _buildMarkerLaneBand() {
    final studioTheme = ArrangementOverviewMinimap.resolveEffectiveTheme(
      context,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final isLightMode = _isLightTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final markers = _gatherAllMarkers();
    final activeId = widget.controller.activeOpenCommentThreadId;
    final activeMarker =
        activeId != null
            ? markers.where((m) => m.id == activeId).firstOrNull
            : null;

    return Container(
      key: const Key('timeline_marker_lane_band'),
      height: widget.markerLaneHeight,
      color: studioTheme.surface,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints constraints) {
          final maxW =
              constraints.maxWidth.isFinite ? constraints.maxWidth : 800.0;
          final positionedMarkers = <Widget>[];
          double lastMarkerRightEdge = -1000.0;
          for (final m in markers) {
            final approxW =
                (m.label.length * 6.6 + 24.0)
                    .clamp(44.0, maxW - 8.0)
                    .toDouble();
            final rawLeft =
                ((m.beat - _scrollStartBeat) * _pxPerBeat)
                    .clamp(4.0, math.max(4.0, maxW - approxW - 8.0))
                    .toDouble();
            final effectiveLeft = math.max(rawLeft, lastMarkerRightEdge + 6.0);
            lastMarkerRightEdge = effectiveLeft + approxW;
            final markerFgColor =
                (isLightMode && m.color.computeLuminance() > 0.22)
                    ? Color.lerp(m.color, const Color(0xFF0F172A), 0.58)!
                    : m.color;
            positionedMarkers.add(
              _buildMarkerChip(
                m: m,
                effectiveLeft: effectiveLeft,
                markerFgColor: markerFgColor,
                isLightMode: isLightMode,
              ),
            );
          }
          return Stack(
            clipBehavior: Clip.none,
            children: <Widget>[
              Positioned.fill(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  excludeFromSemantics: true,
                  onTapDown:
                      (TapDownDetails d) =>
                          _seekAtPixel(d.localPosition.dx, snap: true),
                  onHorizontalDragUpdate:
                      (DragUpdateDetails d) =>
                          _seekAtPixel(d.localPosition.dx, snap: false),
                  onDoubleTapDown:
                      (TapDownDetails details) =>
                          _createMarkerAtPixel(details.localPosition.dx),
                ),
              ),
              ...positionedMarkers,
              if (activeMarker != null)
                _buildActiveMarkerPopover(
                  activeMarker: activeMarker,
                  studioTheme: studioTheme,
                  activeCyan: activeCyan,
                  activeTeal: activeTeal,
                ),
            ],
          );
        },
      ),
    );
  }
}
