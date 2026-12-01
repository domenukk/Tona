part of 'sampler_chop_panel.dart';

final Expando<Map<int, Duration>> _slicePadTapTimestampsByState =
    Expando<Map<int, Duration>>('sampler_slice_pad_tap_timestamps');
final Expando<Duration> _slicePadLastPointerDownByState = Expando<Duration>(
  'sampler_slice_pad_last_pointer_down',
);

extension _SamplerChopStudioPanelPadsExt on _SamplerChopStudioPanelState {
  bool _consumeSlicePadDoubleTap(int padIdx) {
    final pointerTs = _slicePadLastPointerDownByState[this];
    final now =
        (pointerTs != null && pointerTs > Duration.zero)
            ? pointerTs
            : SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final map = _slicePadTapTimestampsByState[this] ??= <int, Duration>{};
    final prev = map[padIdx];
    if (prev != null &&
        now > prev &&
        (now - prev) <= const Duration(milliseconds: 300)) {
      map.remove(padIdx);
      return true;
    }
    map[padIdx] = now;
    return false;
  }

  List<double> _effectiveSliceMarkers(SampleChopLens chop) {
    final targetCount = chop.sliceCount.clamp(1, 64);
    if (_sliceMarkers.length == targetCount) return _sliceMarkers;
    final persisted = widget.controller.customSliceMarkersForTrack(
      chop.instrumentId,
    );
    if (persisted != null && persisted.length == targetCount) {
      _sliceMarkers = List<double>.from(persisted);
      return _sliceMarkers;
    }
    final controllerPeaks = widget.controller.getWaveformPeaksForSample(
      chop.samplePath,
      bucketCount: 256,
    );
    final peaks =
        controllerPeaks.isNotEmpty ? controllerPeaks : chop.waveformPeaks;
    final cacheKey =
        '${chop.samplePath}|${chop.sliceCount}|${chop.startRatio}|${chop.endRatio}|$_transientSensitivity';
    if (_cachedDefaultMarkersKey != cacheKey ||
        !identical(_cachedDefaultMarkersSourcePeaks, peaks)) {
      _cachedDefaultMarkersKey = cacheKey;
      _cachedDefaultMarkersSourcePeaks = peaks;
      _cachedDefaultSliceMarkers = List<double>.unmodifiable(
        SamplerChopStudioPanel.detectSampleTransients(
          peaks: peaks,
          sliceCount: chop.sliceCount,
          sensitivity: _transientSensitivity,
          startRatio: chop.startRatio,
          endRatio: chop.endRatio,
        ),
      );
    }
    return _cachedDefaultSliceMarkers;
  }

  List<double> _computeDefaultSliceMarkers(
    SampleChopLens chop, {
    double? startOverride,
    double? endOverride,
  }) {
    final controllerPeaks = widget.controller.getWaveformPeaksForSample(
      chop.samplePath,
      bucketCount: 256,
    );
    final peaks =
        controllerPeaks.isNotEmpty ? controllerPeaks : chop.waveformPeaks;
    return SamplerChopStudioPanel.detectSampleTransients(
      peaks: peaks,
      sliceCount: chop.sliceCount,
      sensitivity: _transientSensitivity,
      startRatio: startOverride ?? chop.startRatio,
      endRatio: endOverride ?? chop.endRatio,
    );
  }

  void _onWaveformDragStart(
    DragStartDetails details,
    BoxConstraints constraints,
    SampleChopLens chop,
  ) {
    if (constraints.maxWidth <= 0) return;
    final normX = (details.localPosition.dx / constraints.maxWidth).clamp(
      0.0,
      1.0,
    );
    final winWidth = (chop.endRatio - chop.startRatio).clamp(0.05, 1.0);
    if (_sliceMarkers.length != chop.sliceCount.clamp(1, 64)) {
      _sliceMarkers = _computeDefaultSliceMarkers(chop);
    }

    final distStart = (normX - chop.startRatio).abs(),
        distEnd = (normX - chop.endRatio).abs();
    final touchRadius = math.max(0.045, 22.0 / constraints.maxWidth);
    if (distStart <= distEnd && distStart < touchRadius) {
      _activeTrimDrag = _TrimDragTarget.startHandle;
      _rawDragRatio = chop.startRatio;
      return;
    }
    if (distEnd < touchRadius) {
      _activeTrimDrag = _TrimDragTarget.endHandle;
      _rawDragRatio = chop.endRatio;
      return;
    }

    int bestMarkerIdx = -1;
    double bestMarkerDist = touchRadius;
    for (int i = 1; i < _sliceMarkers.length; i++) {
      final d = (normX - _sliceMarkers[i]).abs();
      if (d < bestMarkerDist) {
        bestMarkerDist = d;
        bestMarkerIdx = i;
      }
    }
    if (bestMarkerIdx >= 0) {
      _activeTrimDrag = _TrimDragTarget.sliceMarker;
      _draggingMarkerIndex = bestMarkerIdx;
      _rawDragRatio = _sliceMarkers[bestMarkerIdx];
      return;
    }
    if (distStart <= distEnd && distStart < touchRadius * 1.35) {
      _activeTrimDrag = _TrimDragTarget.startHandle;
      _rawDragRatio = chop.startRatio;
      return;
    }
    if (distEnd < touchRadius * 1.35) {
      _activeTrimDrag = _TrimDragTarget.endHandle;
      _rawDragRatio = chop.endRatio;
      return;
    }
    if ((normX - _loopStartRatio).abs() < touchRadius * 1.15) {
      _activeTrimDrag = _TrimDragTarget.loopStartHandle;
      _rawDragRatio = _loopStartRatio;
      return;
    }
    if ((normX - _loopEndRatio).abs() < touchRadius * 1.15) {
      _activeTrimDrag = _TrimDragTarget.loopEndHandle;
      _rawDragRatio = _loopEndRatio;
      return;
    }
    final fadeInX = chop.startRatio + winWidth * _fadeInRatio,
        fadeOutX = chop.endRatio - winWidth * _fadeOutRatio;
    if ((normX - fadeInX).abs() < touchRadius * 1.15) {
      _activeTrimDrag = _TrimDragTarget.fadeInHandle;
      return;
    }
    _activeTrimDrag =
        (normX - fadeOutX).abs() < touchRadius * 1.15
            ? _TrimDragTarget.fadeOutHandle
            : _TrimDragTarget.none;
  }

  void _onWaveformDragEnd(SampleChopLens chop) {
    final target = _activeTrimDrag, draggedMarker = _draggingMarkerIndex;
    _activeTrimDrag = _TrimDragTarget.none;
    _draggingMarkerIndex = null;
    if (target == _TrimDragTarget.none) return;
    if (target == _TrimDragTarget.sliceMarker) {
      if (_sliceMarkers.isNotEmpty) {
        widget.controller.setCustomSliceMarkersForTrack(
          chop.instrumentId,
          _sliceMarkers,
          persist: true,
        );
      }
      if (draggedMarker != null) {
        widget.controller.auditionSampleChopSlice(
          chop,
          draggedMarker.clamp(0, chop.sliceCount - 1),
          reverse: _reverseAuditionMode,
        );
      }
      return;
    }
    widget.controller.updateActiveSampleParameters(
      startRatio: _loopStartRatio,
      endRatio: _loopEndRatio,
      fadeInRatio: _fadeInRatio,
      fadeOutRatio: _fadeOutRatio,
    );
  }

  void _onWaveformDragUpdate(
    DragUpdateDetails details,
    BoxConstraints constraints,
    SampleChopLens chop,
  ) {
    if (constraints.maxWidth <= 0 || _activeTrimDrag == _TrimDragTarget.none) {
      return;
    }
    final normX = (details.localPosition.dx / constraints.maxWidth).clamp(
      0.0,
      1.0,
    );
    final bypassSnap = HardwareKeyboard.instance.isShiftPressed;
    final snapSamples = widget.controller.getDecodedPcmOrPeaksForSample(
      chop.samplePath,
      fallbackPeaks: chop.waveformPeaks,
    );
    final winWidth = (chop.endRatio - chop.startRatio).clamp(0.05, 1.0);
    switch (_activeTrimDrag) {
      case _TrimDragTarget.startHandle || _TrimDragTarget.loopStartHandle:
        final maxStart = math.max(0.0, _loopEndRatio - 0.05);
        final newStart = SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
          rawRatio: normX,
          samples: snapSamples,
          minRatio: 0.0,
          maxRatio: maxStart,
          bypassSnap: bypassSnap,
        );
        _updatePanelState(() {
          _loopStartRatio = newStart;
          _sliceMarkers = _computeDefaultSliceMarkers(
            chop,
            startOverride: newStart,
          );
        });
        widget.controller.clearCustomSliceMarkersForTrack(chop.instrumentId);
        widget.controller.setLiveNodeParameter(
          chop.instrumentId,
          'start_ratio',
          newStart,
        );
      case _TrimDragTarget.endHandle || _TrimDragTarget.loopEndHandle:
        final minEnd = math.min(1.0, _loopStartRatio + 0.05);
        final newEnd = SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
          rawRatio: normX,
          samples: snapSamples,
          minRatio: minEnd,
          maxRatio: 1.0,
          bypassSnap: bypassSnap,
        );
        _updatePanelState(() {
          _loopEndRatio = newEnd;
          _sliceMarkers = _computeDefaultSliceMarkers(
            chop,
            endOverride: newEnd,
          );
        });
        widget.controller.clearCustomSliceMarkersForTrack(chop.instrumentId);
        widget.controller.setLiveNodeParameter(
          chop.instrumentId,
          'end_ratio',
          newEnd,
        );
      case _TrimDragTarget.fadeInHandle:
        final f = ((normX - chop.startRatio) / winWidth).clamp(0.0, 0.5);
        _updatePanelState(() => _fadeInRatio = f);
        widget.controller.setLiveNodeParameter(chop.instrumentId, 'fade_in', f);
      case _TrimDragTarget.fadeOutHandle:
        final f = ((chop.endRatio - normX) / winWidth).clamp(0.0, 0.5);
        _updatePanelState(() => _fadeOutRatio = f);
        widget.controller.setLiveNodeParameter(
          chop.instrumentId,
          'fade_out',
          f,
        );
      case _TrimDragTarget.sliceMarker:
        if (_draggingMarkerIndex != null &&
            _draggingMarkerIndex! < _sliceMarkers.length) {
          const double minSliceGap = 0.015;
          final idx = _draggingMarkerIndex!;
          final updated = List<double>.from(_sliceMarkers);
          final minBound =
              idx <= 0 ? chop.startRatio : (updated[idx - 1] + minSliceGap);
          final maxBound =
              idx >= updated.length - 1
                  ? (chop.endRatio - minSliceGap)
                  : (updated[idx + 1] - minSliceGap);
          updated[idx] = SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
            rawRatio: normX,
            samples: snapSamples,
            minRatio: minBound,
            maxRatio: math.max(minBound, maxBound),
            bypassSnap: bypassSnap,
          );
          _updatePanelState(() {
            _sliceMarkers = updated;
            _selectedBrushSlice = idx.clamp(0, chop.sliceCount - 1);
          });
          widget.controller.setCustomSliceMarkersForTrack(
            chop.instrumentId,
            updated,
            persist: false,
          );
        }
      case _TrimDragTarget.none:
        break;
    }
  }

  StudioThemeData _resolvePadsTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        explicit: _effectiveSamplerTheme(context),
      );

  Widget _buildSlicePadsGrid(SampleChopLens chop, {bool compact = false}) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    if (scope?.themeManager != null) {
      return ListenableBuilder(
        listenable: Listenable.merge(<Listenable?>[
          widget.controller,
          widget.controller.themeManager,
          scope!.themeManager,
        ]),
        builder:
            (BuildContext ctx, Widget? _) =>
                _buildSlicePadsGridBody(ctx, chop, compact: compact),
      );
    }
    return _buildSlicePadsGridBody(context, chop, compact: compact);
  }

  Widget _buildSlicePadsGridBody(
    BuildContext context,
    SampleChopLens chop, {
    bool compact = false,
  }) {
    final padCount = chop.sliceCount.clamp(4, 32);
    final effectiveMarkers = _effectiveSliceMarkers(chop);
    final studioTheme = _resolvePadsTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    final padColors =
        isLightMode
            ? const <Color>[
              Color(0xFF0369A1),
              Color(0xFF0F766E),
              Color(0xFFB45309),
              Color(0xFF6D28D9),
              Color(0xFFBE123C),
            ]
            : const <Color>[
              AppConstants.accentCyan,
              AppConstants.accentTeal,
              AppConstants.accentAmber,
              AppConstants.accentLavender,
              AppConstants.accentRose,
            ];
    const clearDeco = BoxDecoration(
      color: Colors.transparent,
      borderRadius: BorderRadius.all(Radius.circular(5.0)),
    );

    Widget buildPadCell(int idx, double cellWidth, bool denseRow) {
      final isSel = _selectedBrushSlice == idx;
      final accent = padColors[idx % padColors.length];
      final ratio =
          (idx < effectiveMarkers.length)
              ? effectiveMarkers[idx]
              : (chop.startRatio +
                  (chop.endRatio - chop.startRatio) * (idx / padCount));
      final padBadge = '#$idx';
      return Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown:
            (PointerDownEvent e) =>
                _slicePadLastPointerDownByState[this] = e.timeStamp,
        child: InkWell(
          key: Key('sampler_slice_pad_$idx'),
          onTap: () {
            if (_consumeSlicePadDoubleTap(idx)) {
              _updatePanelState(() {
                _selectedBrushSlice = 0;
                _reverseAuditionMode = false;
              });
              return;
            }
            _updatePanelState(() => _selectedBrushSlice = idx);
            widget.controller.auditionSampleChopSlice(
              chop,
              idx,
              reverse: _reverseAuditionMode,
            );
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            width: cellWidth,
            height: denseRow ? 29.0 : 38.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color:
                  isSel
                      ? accent.withValues(alpha: isLightMode ? 0.16 : 0.24)
                      : studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: isSel ? Border.all(color: accent, width: 0.8) : null,
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Container(
                  key: Key('sampler_slice_pad_title_badge_$idx'),
                  height: 13.0,
                  padding: const EdgeInsets.symmetric(horizontal: 3.0),
                  decoration: clearDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      padBadge,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color: isSel ? accent : studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
                SizedBox(height: denseRow ? 0.0 : 1.5),
                Container(
                  key: Key('sampler_slice_pad_pct_badge_$idx'),
                  height: 12.0,
                  padding: const EdgeInsets.symmetric(horizontal: 3.0),
                  decoration: clearDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      '${(ratio * 100).toStringAsFixed(0)}%',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        color: studioTheme.secondaryText,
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
        ),
      );
    }

    return Container(
      key: const Key('sampler_slice_pads_card'),
      padding: EdgeInsets.symmetric(
        horizontal: compact ? 8.0 : 10.0,
        vertical: compact ? 3.0 : 8.0,
      ),
      decoration: clearDeco,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap:
                    () => _updatePanelState(() {
                      _selectedBrushSlice = 0;
                      _reverseAuditionMode = false;
                    }),
                child: Container(
                  key: const Key('sampler_slice_pads_title_badge'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: clearDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Slice Pads ($padCount)',
                      maxLines: 1,
                      style: TextStyle(
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 8.0),
              Expanded(
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        () => _updatePanelState(() {
                          _selectedBrushSlice = 0;
                          _reverseAuditionMode = false;
                        }),
                    child: Container(
                      key: const Key('sampler_active_slice_badge'),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      decoration: clearDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          _reverseAuditionMode
                              ? '#$_selectedBrushSlice · rev'
                              : '',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('sampler_rev_audition_toggle'),
                onTap: () {
                  _updatePanelState(
                    () => _reverseAuditionMode = !_reverseAuditionMode,
                  );
                },
                onDoubleTap:
                    !_reverseAuditionMode
                        ? null
                        : () {
                          _updatePanelState(() => _reverseAuditionMode = false);
                        },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: const Key('sampler_reverse_slice_btn'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: BoxDecoration(
                    color:
                        _reverseAuditionMode
                            ? activeLavender.withValues(
                              alpha: isLightMode ? 0.16 : 0.22,
                            )
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border:
                        _reverseAuditionMode
                            ? Border.all(color: activeLavender, width: 0.8)
                            : null,
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.undo,
                          size: 11.0,
                          color:
                              _reverseAuditionMode
                                  ? activeLavender
                                  : studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 4.0),
                        Text(
                          'Reverse',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color:
                                _reverseAuditionMode
                                    ? activeLavender
                                    : studioTheme.secondaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
          SizedBox(height: compact ? 3.0 : 6.0),
          LayoutBuilder(
            builder: (BuildContext context, BoxConstraints padConstraints) {
              final availW =
                  padConstraints.maxWidth.isFinite
                      ? padConstraints.maxWidth
                      : 320.0;
              final cols =
                  padCount <= 4
                      ? padCount
                      : ((availW >= 540.0 && padCount >= 8) ? 8 : 4);
              final hSpacing = compact ? 4.0 : 6.0;
              final vSpacing = compact ? 3.0 : 5.0;
              final cellW = ((availW - (cols - 1) * hSpacing) / cols)
                  .floorToDouble()
                  .clamp(44.0, 140.0);
              final rowCount = (padCount + cols - 1) ~/ cols;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  for (int r = 0; r < rowCount; r++) ...<Widget>[
                    if (r > 0) SizedBox(height: vSpacing),
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        for (
                          int c = 0;
                          c < cols && (r * cols + c) < padCount;
                          c++
                        ) ...<Widget>[
                          if (c > 0) SizedBox(width: hSpacing),
                          buildPadCell(
                            r * cols + c,
                            cellW,
                            compact || rowCount >= 4,
                          ),
                        ],
                      ],
                    ),
                  ],
                ],
              );
            },
          ),
        ],
      ),
    );
  }
}
