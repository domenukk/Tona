part of 'bottom_detail_tray.dart';

TextStyle _trayMonoStyle(
  Color color, {
  double fontSize = 10.0,
  FontWeight fontWeight = FontWeight.w500,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: 1.0,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

final Expando<List<String>> _extraAutomationTargetsByTray =
    Expando<List<String>>('extraAutomationTargets');
final Expando<Set<int>> _selectedPointIndicesByTray = Expando<Set<int>>(
  'selectedAutomationPointIndices',
);
final Expando<String> _lastAutomationSourceByTray = Expando<String>(
  'lastAutomationSourceByTray',
);

extension _BottomDetailTrayAutomationPartExt on BottomDetailTrayState {
  bool _isTrayLightTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  List<String> get _extraTargets =>
      _extraAutomationTargetsByTray[this] ??= <String>[];

  Set<int> get _selectedAutomationIndices =>
      _selectedPointIndicesByTray[this] ??= <int>{};

  List<AutomationLaneSpec> get _automationLaneSpecs =>
      resolveTrackAutomationLaneSpecs(
        controller: widget.controller,
        targetTrackId: _effectiveTrackId,
        extraTargets: _extraTargets,
        defaultLaneLabels: BottomDetailTrayState._defaultAutomationLanes,
      );

  List<String> get _automationLanes =>
      _automationLaneSpecs.map((AutomationLaneSpec s) => s.label).toList();

  AutomationLaneSpec get _activeLaneSpec {
    final specs = _automationLaneSpecs;
    return specs[_activeLaneIndex.clamp(0, specs.length - 1)];
  }

  double get _totalAutomationBeats {
    double maxB = 0.0;
    for (final c in widget.controller.clipsForTrack(_effectiveTrackId)) {
      final end = c.startBeat + c.lengthBeats;
      if (end > maxB) maxB = end;
    }
    for (final s in widget.controller.lens.sections) {
      final end = s.startBeat + s.durationBeats;
      if (end > maxB) maxB = end;
    }
    final bpb = TimelineSubdivision.parseBeatsPerBar(
      widget.controller.transport.timeSignature,
    );
    return maxB > 0.0 ? maxB : 4.0 * bpb;
  }

  String get _effectiveTrackId {
    final raw =
        widget.controller.selectedInstrumentId ??
        widget.controller.selectedArrangementTrackId ??
        (widget.controller.arrangementTrackStrips.isNotEmpty
            ? widget.controller.arrangementTrackStrips.first.trackId
            : '1');
    if (widget.controller.selectedInstrumentId == null &&
        _activeTab == BottomDetailTab.automation &&
        _activeLaneIndex == 0 &&
        widget.controller.cutoffLensForTrack(raw) == null) {
      final fallback = widget.controller.activeCutoffLens?.ownerId;
      if (fallback != null && fallback.isNotEmpty && fallback != 'global') {
        return fallback;
      }
    }
    return raw;
  }

  String get _activeLaneParamName => _activeLaneSpec.paramName;

  int get _activeTrackNumericId =>
      widget.controller.resolveTrackIdForDevice(_effectiveTrackId).value;

  void _invalidateLaneCacheIfSourceChanged() {
    final currentSource = widget.controller.sourceCode;
    if (_lastAutomationSourceByTray[this] != currentSource) {
      _lastAutomationSourceByTray[this] = currentSource;
      _laneAutomationCache.clear();
    }
  }

  void _syncAutomationPointsFromController() {
    _invalidateLaneCacheIfSourceChanged();
    final pendingTarget =
        widget.controller.consumePendingShowAutomationTarget();
    if (pendingTarget != null && pendingTarget.isNotEmpty) {
      if (!_extraTargets.contains(pendingTarget)) {
        _extraTargets.add(pendingTarget);
      }
      _activeTab = BottomDetailTab.automation;
      _isExpanded = true;
      final specs = _automationLaneSpecs;
      final matchIdx = specs.indexWhere(
        (AutomationLaneSpec s) =>
            s.targetPath.toLowerCase() == pendingTarget.toLowerCase(),
      );
      if (matchIdx >= 0) {
        _activeLaneIndex = matchIdx;
      }
    }
    final trackId = _effectiveTrackId;
    final specs = _automationLaneSpecs;
    if (_activeLaneIndex >= specs.length) _activeLaneIndex = 0;
    final activeSpec = specs[_activeLaneIndex];
    widget.controller.registerAutomationLaneTarget(
      TrackId(_activeTrackNumericId),
      _activeLaneIndex,
      activeSpec.targetPath,
    );
    final cacheKey = activeSpec.targetPath.toLowerCase();
    final liveBuf = widget.controller.bufferedLiveAutomationPointsFor(
      activeSpec.targetPath,
    );
    if (liveBuf.isNotEmpty) {
      _automationPoints =
          liveBuf
              .map(
                (Offset p) => AutomationCurvePoint(
                  beat: p.dx,
                  value: automationDomainToNorm(
                    p.dy,
                    activeSpec.unit,
                    activeSpec.minVal,
                    activeSpec.maxVal,
                  ),
                ),
              )
              .toList();
      _laneAutomationCache[cacheKey] = List<AutomationCurvePoint>.from(
        _automationPoints,
      );
      return;
    }

    final bpb = TimelineSubdivision.parseBeatsPerBar(
      widget.controller.transport.timeSignature,
    );
    final parsedFromSource = parseSongAutomationLaneFromSource(
      widget.controller.sourceCode,
      activeSpec.targetPath,
      beatsPerBar: bpb,
    );
    if (parsedFromSource.isNotEmpty) {
      _automationPoints = <AutomationCurvePoint>[
        for (final AutomationPointData p in parsedFromSource)
          AutomationCurvePoint(
            beat: p.beat,
            value: automationDomainToNorm(
              p.value,
              activeSpec.unit,
              activeSpec.minVal,
              activeSpec.maxVal,
            ),
            curveType: p.curveType,
          ),
      ];
      _laneAutomationCache[cacheKey] = List<AutomationCurvePoint>.from(
        _automationPoints,
      );
      return;
    }

    if (_laneAutomationCache.containsKey(cacheKey)) {
      _automationPoints = List<AutomationCurvePoint>.from(
        _laneAutomationCache[cacheKey]!,
      );
      return;
    }

    final committedPts = widget.controller.committedAutomationPointsFor(
      activeSpec.targetPath,
    );
    if (committedPts.isNotEmpty &&
        hasSongAutomationLaneInSource(
          widget.controller.sourceCode,
          activeSpec.targetPath,
        )) {
      _automationPoints = <AutomationCurvePoint>[
        for (final p in committedPts)
          AutomationCurvePoint(
            beat: p.beat,
            value: automationDomainToNorm(
              p.value,
              activeSpec.unit,
              activeSpec.minVal,
              activeSpec.maxVal,
            ),
            curveType: AutomationSpecCurveTag.fromRaw(p.curve).tag,
          ),
      ];
      _laneAutomationCache[cacheKey] = List<AutomationCurvePoint>.from(
        _automationPoints,
      );
      return;
    }

    final activeClipId = widget.controller.arranger.activeClipId;
    final clip =
        (activeClipId != null
            ? widget.controller.arranger.findClipBlock(activeClipId)
            : null) ??
        widget.controller.clipsForTrack(trackId).firstOrNull;
    final double baseNorm = resolveBaseAutomationNormForTrack(
      widget.controller,
      trackId,
      _activeLaneParamName,
    );
    final totalBeats = _totalAutomationBeats;
    if (clip != null && clip.automationPoints.length >= 2) {
      final spanBeats = clip.lengthBeats > 0 ? clip.lengthBeats : totalBeats;
      final minDy = clip.automationPoints
          .map((Offset p) => p.dy)
          .reduce(math.min);
      final maxDy = clip.automationPoints
          .map((Offset p) => p.dy)
          .reduce(math.max);
      if ((maxDy - minDy).abs() >= 1e-4) {
        _automationPoints =
            clip.automationPoints
                .map(
                  (Offset pt) => AutomationCurvePoint(
                    beat: (clip.startBeat + pt.dx * spanBeats).clamp(
                      0.0,
                      totalBeats,
                    ),
                    value: pt.dy.clamp(0.0, 1.0),
                    curveType:
                        AutomationSpecCurveTag.fromRaw(
                          clip.curveShape.tonaTag,
                        ).tag,
                    tension: clip.tension,
                  ),
                )
                .toList();
        return;
      }
    }
    _automationPoints = <AutomationCurvePoint>[
      AutomationCurvePoint(beat: 0.0, value: baseNorm),
      AutomationCurvePoint(beat: totalBeats, value: baseNorm),
    ];
  }

  Future<void> _openTrayDevicePresets(
    BuildContext context,
    TrackId trackId,
    DeviceCardData device,
  ) => HardwareDeviceRackStrip.openDevicePresetBrowser(
    context: context,
    controller: widget.controller,
    trackId: trackId,
    device: device,
  );

  Widget _buildSplitPaneDeviceRack(StudioThemeData theme) => LayoutBuilder(
    builder:
        (BuildContext ctx, BoxConstraints box) => SingleChildScrollView(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minWidth: box.maxWidth,
              maxWidth: box.maxWidth,
              minHeight: math.max(168.0, box.maxHeight),
            ),
            child: HardwareDeviceRackStrip(
              controller: widget.controller,
              studioTheme: theme,
              compactSplitPane: true,
              onOpenDevicePresets: _openTrayDevicePresets,
            ),
          ),
        ),
  );

  Widget _buildSplitRackCollapseRail(
    StudioThemeData theme, {
    required bool collapsed,
  }) => Tooltip(
    message:
        collapsed ? 'Expand Mini Device Rack' : 'Collapse Mini Device Rack',
    child: InkWell(
      key: const Key('bottom_detail_split_rack_toggle'),
      onTap: () => _updateTrayState(() => _splitRackCollapsed = !collapsed),
      child: Container(
        width: collapsed ? 20.0 : 12.0,
        color: collapsed ? theme.card : theme.divider.withValues(alpha: 0.45),
        alignment: Alignment.center,
        child: TonaSvgIcon(
          collapsed ? TonaIcon.chevronRight : TonaIcon.chevronLeft,
          size: 10.0,
          color: theme.secondaryText,
        ),
      ),
    ),
  );

  Widget _buildDevicesTab(BuildContext context, StudioThemeData theme) =>
      LayoutBuilder(
        builder:
            (BuildContext ctx, BoxConstraints box) => SingleChildScrollView(
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  minWidth: box.maxWidth,
                  maxWidth: box.maxWidth,
                  minHeight: math.max(168.0, box.maxHeight),
                ),
                child: HardwareDeviceRackStrip(
                  controller: widget.controller,
                  studioTheme: theme,
                  expandedGraphicalRack: true,
                  onOpenDevicePresets: _openTrayDevicePresets,
                ),
              ),
            ),
      );

  Widget _buildActiveTabContent(BuildContext context, StudioThemeData theme) =>
      switch (_activeTab) {
        BottomDetailTab.devices => _buildDevicesTab(context, theme),
        BottomDetailTab.pattern =>
          _patternSubMode == PatternSubMode.pianoRoll
              ? PianoRollTouchStudio(controller: widget.controller)
              : DrumMatrixTouchStudio(controller: widget.controller),
        BottomDetailTab.audio => Column(
          key: BottomDetailTrayKeys.audioWaveformEditor,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _buildAudioToolbar(),
            Expanded(
              child:
                  _audioSubMode == AudioDetailSubMode.clipAndTakes
                      ? _buildAudioClipAndTakesEditor(theme)
                      : SamplerChopStudioPanel(
                        controller: widget.controller,
                        zoomFactor: _audioZoomFactor,
                        onZoomChanged: _setAudioZoom,
                        showTransients: _audioShowTransients,
                        showTitleText: false,
                      ),
            ),
          ],
        ),
        BottomDetailTab.video => VideoStagePanel(controller: widget.controller),
        BottomDetailTab.automation => Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _buildAutomationToolbar(theme),
            Expanded(child: _buildAutomationCanvas()),
          ],
        ),
      };

  static const double _kAutomationMinZoom = 1.0;
  static const double _kAutomationMaxZoom = 16.0;
  static const double _kAutomationZoomActiveThreshold = 1.001;

  void _setAudioZoom(double nextZoom) {
    final clamped = nextZoom.clamp(
      kSamplerMinWaveformZoom,
      kSamplerMaxWaveformZoom,
    );
    _updateTrayState(() => _audioZoomFactor = clamped);
    widget.controller.dispatchStudioEvent(<String, Object?>{
      'event_kind': 'set_audio_waveform_zoom',
      'track_id': _effectiveTrackId,
      'zoom_factor': _audioZoomFactor,
    });
  }

  void _zoomAutomationAtCursor(double cursorPixelX, double scaleFactor) {
    final totalBeats = math.max(1.0, _totalAutomationBeats);
    final viewportW = math.max(1.0, _lastAutomationViewportWidth);
    final oldZoom = _automationZoomFactor;
    final newZoom = (oldZoom * scaleFactor).clamp(
      _kAutomationMinZoom,
      _kAutomationMaxZoom,
    );
    if ((newZoom - oldZoom).abs() < 1e-4) return;
    final oldPpb = (viewportW * oldZoom) / totalBeats;
    final newPpb = (viewportW * newZoom) / totalBeats;
    final clampedX = cursorPixelX.clamp(0.0, viewportW);
    final anchorBeat = _automationScrollStartBeat + (clampedX / oldPpb);
    final maxStart = math.max(0.0, totalBeats - (viewportW / newPpb));
    final nextStart =
        newZoom <= _kAutomationZoomActiveThreshold
            ? 0.0
            : (anchorBeat - (clampedX / newPpb)).clamp(0.0, maxStart);
    _updateTrayState(() {
      _automationZoomFactor = newZoom;
      _automationScrollStartBeat = nextStart;
    });
  }

  void _setAutomationZoom(double nextZoom) {
    final clamped = nextZoom.clamp(_kAutomationMinZoom, _kAutomationMaxZoom);
    if (clamped <= _kAutomationZoomActiveThreshold) {
      _updateTrayState(() {
        _automationZoomFactor = _kAutomationMinZoom;
        _automationScrollStartBeat = 0.0;
      });
      return;
    }
    _zoomAutomationAtCursor(
      _lastAutomationViewportWidth * 0.5,
      clamped / math.max(_kAutomationMinZoom, _automationZoomFactor),
    );
  }

  void _panAutomationByPixels(double deltaPx) {
    if (_automationZoomFactor <= _kAutomationZoomActiveThreshold) return;
    final totalBeats = math.max(1.0, _totalAutomationBeats);
    final viewportW = math.max(1.0, _lastAutomationViewportWidth);
    final ppb = (viewportW * _automationZoomFactor) / totalBeats;
    final maxStart = math.max(0.0, totalBeats - (viewportW / ppb));
    final next = (_automationScrollStartBeat - (deltaPx / ppb)).clamp(
      0.0,
      maxStart,
    );
    if ((next - _automationScrollStartBeat).abs() > 1e-4) {
      _updateTrayState(() => _automationScrollStartBeat = next);
    }
  }

  void _toggleAudioTransients() {
    _updateTrayState(() => _audioShowTransients = !_audioShowTransients);
    widget.controller.dispatchStudioEvent(<String, Object?>{
      'event_kind': 'toggle_audio_transients',
      'track_id': _effectiveTrackId,
      'enabled': _audioShowTransients,
    });
  }

  Widget _buildAudioToolbar() {
    final theme = _effectiveTrayTheme(context);
    return BottomDetailAudioToolbarBar(
      theme: theme,
      subModeSelector: _buildAudioSubModeSelector(theme),
      zoomFactor: _audioZoomFactor,
      showTransients: _audioShowTransients,
      zoomInKey: BottomDetailTrayKeys.audioZoomInBtn,
      zoomOutKey: BottomDetailTrayKeys.audioZoomOutBtn,
      zoomResetKey: BottomDetailTrayKeys.audioZoomResetBtn,
      transientToggleKey: BottomDetailTrayKeys.audioTransientToggle,
      onSetZoom: _setAudioZoom,
      onToggleTransients: _toggleAudioTransients,
    );
  }

  Widget _buildAutomationToolbar(StudioThemeData theme) =>
      BottomDetailAutomationToolbarBar(
        theme: theme,
        lanes: _automationLanes,
        activeLaneIndex: _activeLaneIndex,
        laneSelectorKey: BottomDetailTrayKeys.automationLaneSelector,
        addPointBtnKey: BottomDetailTrayKeys.automationAddPointBtn,
        deletePointBtnKey: BottomDetailTrayKeys.automationDeletePointBtn,
        onResetLaneZero: () {
          _updateTrayState(() {
            _activeLaneIndex = 0;
            _selectedPointIndex = null;
            _selectedAutomationIndices.clear();
            _syncAutomationPointsFromController();
          });
        },
        onLaneChanged: (int newLane) {
          _updateTrayState(() {
            _activeLaneIndex = newLane;
            _selectedPointIndex = null;
            _selectedAutomationIndices.clear();
            _syncAutomationPointsFromController();
          });
          widget.controller.dispatchStudioEvent(<String, Object?>{
            'event_kind': 'select_automation_lane',
            'track_id': _effectiveTrackId,
            'lane_index': newLane,
          });
        },
        onAddPoint: _addAutomationPoint,
        onDeletePoint: _deleteSelectedAutomationPoint,
        zoomFactor: _automationZoomFactor,
        zoomInKey: BottomDetailTrayKeys.automationZoomInBtn,
        zoomOutKey: BottomDetailTrayKeys.automationZoomOutBtn,
        zoomResetKey: BottomDetailTrayKeys.automationZoomResetBtn,
        onSetZoom: _setAutomationZoom,
      );

  void _handleAutomationLivePreview(
    AutomationLaneData lane,
    AutomationLaneSpec spec,
    double domainVal,
  ) {
    final dot = lane.parameterPath.indexOf('.');
    final isBpm = lane.parameterPath == StudioParamKeys.bpm;
    widget.controller.setLiveNodeParameter(
      isBpm
          ? StudioNodeKeys.master
          : (dot > 0
              ? lane.parameterPath.substring(0, dot)
              : _effectiveTrackId),
      isBpm
          ? StudioParamKeys.bpm
          : (dot > 0 ? lane.parameterPath.substring(dot + 1) : spec.paramName),
      domainVal,
    );
  }

  List<({double beat, double value, String curveType, double tension})>
  _domainTuplesFromTrayPoints(AutomationLaneSpec spec) =>
      <({double beat, double value, String curveType, double tension})>[
        for (final AutomationCurvePoint p in _automationPoints)
          (
            beat: p.beat,
            value: normToAutomationDomain(
              p.value,
              spec.unit,
              spec.minVal,
              spec.maxVal,
            ),
            curveType: AutomationSpecCurveTag.fromRaw(p.curveType).tag,
            tension: p.tension,
          ),
      ];

  void _recordUpdatedTrayPoints(
    AutomationLaneSpec spec,
    List<AutomationPointData> domainPoints,
  ) {
    _updateTrayState(() {
      _automationPoints
        ..clear()
        ..addAll(
          domainPoints.map(
            (AutomationPointData p) => AutomationCurvePoint(
              beat: p.beat,
              value: automationDomainToNorm(
                p.value,
                spec.unit,
                spec.minVal,
                spec.maxVal,
              ),
              curveType: AutomationSpecCurveTag.fromRaw(p.curveType).tag,
              tension: p.tension,
            ),
          ),
        );
    });
  }

  void _syncTrayCacheWithCurrentSource(AutomationLaneSpec spec) {
    _lastAutomationSourceByTray[this] = widget.controller.sourceCode;
    _laneAutomationCache[spec.targetPath
        .toLowerCase()] = List<AutomationCurvePoint>.from(_automationPoints);
  }

  void _handleReplaceLanePointsAtomic(
    AutomationLaneData laneData,
    List<AutomationPointData> nextPoints,
    AutomationLaneSpec spec,
    TrackId trackId,
  ) {
    final prevCount = _automationPoints.length;
    final removeSpan =
        nextPoints.isEmpty
            ? findSongAutomationLaneByteSpan(
              widget.controller.sourceCode,
              spec.targetPath,
            )
            : null;
    _recordUpdatedTrayPoints(spec, nextPoints);
    widget.controller.commitAutomationLanePointsAtomic(
      spec.targetPath,
      points: <({double beat, double value, String curveType, double tension})>[
        for (final AutomationPointData p in nextPoints)
          (
            beat: p.beat,
            value: p.value,
            curveType: AutomationSpecCurveTag.fromRaw(p.curveType).tag,
            tension: p.tension,
          ),
      ],
      previousPointCount: prevCount,
      removeRowByteSpan: removeSpan,
      trackId: trackId,
      laneId: _activeLaneIndex,
    );
    _syncTrayCacheWithCurrentSource(spec);
  }

  void _handleAutomationCanvasIntent(
    StudioIntent intent,
    AutomationLaneData laneData,
    AutomationLaneSpec spec,
    TrackId trackId,
  ) {
    final hadSongLane = hasSongAutomationLaneInSource(
      widget.controller.sourceCode,
      spec.targetPath,
    );
    _recordUpdatedTrayPoints(spec, laneData.points);
    final domainPoints = _domainTuplesFromTrayPoints(spec);
    switch (intent) {
      case StudioIntentUpsertAutomationPoint(:final position, :final value):
        if (!hadSongLane && domainPoints.isNotEmpty) {
          widget.controller.commitAutomationLanePointsAtomic(
            spec.targetPath,
            points: domainPoints,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        } else {
          widget.controller.upsertAutomationPointForTarget(
            spec.targetPath,
            beat: position.value,
            value: value,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        }
      case StudioIntentMoveAutomationPoint(
        :final pointIndex,
        :final newPosition,
        :final newValue,
      ):
        if (!hadSongLane && domainPoints.isNotEmpty) {
          widget.controller.commitAutomationLanePointsAtomic(
            spec.targetPath,
            points: domainPoints,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        } else {
          widget.controller.upsertAutomationPointForTarget(
            spec.targetPath,
            pointIndex: pointIndex,
            beat: newPosition.value,
            value: newValue,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        }
      case StudioIntentSetAutomationCurve(
        :final segmentIndex,
        :final curveType,
        :final tension,
      ):
        widget.controller.persistAutomationSegmentCurveForTarget(
          spec.targetPath,
          segmentIndex: segmentIndex,
          curveType: curveType,
          tension: tension,
          trackId: trackId,
          laneId: _activeLaneIndex,
          fallbackPoints: domainPoints,
          hasExistingSongLane: hadSongLane,
        );
      case StudioIntentDeleteAutomationPoint(:final pointIndex):
        if (!hadSongLane && domainPoints.isNotEmpty) {
          widget.controller.commitAutomationLanePointsAtomic(
            spec.targetPath,
            points: domainPoints,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        } else {
          widget.controller.deleteAutomationPointForTarget(
            spec.targetPath,
            pointIndex: pointIndex,
            trackId: trackId,
            laneId: _activeLaneIndex,
          );
        }
      default:
        widget.controller.postIntent(intent);
    }
    _syncTrayCacheWithCurrentSource(spec);
  }

  Widget _buildAutomationCanvas() {
    return KeyedSubtree(
      key: BottomDetailTrayKeys.automationCurveCanvas,
      child: ListenableBuilder(
        listenable: widget.controller,
        builder: (BuildContext context, _) {
          if (_lastAutomationSourceByTray[this] !=
              widget.controller.sourceCode) {
            _syncAutomationPointsFromController();
          }
          final spec = _activeLaneSpec;
          final defaultVal = switch (spec.unit) {
            TonaUnit.hz => AppConstants.defaultAutoFilterCutoffHz.clamp(
              spec.minVal,
              spec.maxVal,
            ),
            TonaUnit.db => StudioParamBounds.minUnit.clamp(
              spec.minVal,
              spec.maxVal,
            ),
            TonaUnit.bpm => widget.controller.transport.bpm.clamp(
              spec.minVal,
              spec.maxVal,
            ),
            _ => ((spec.minVal + spec.maxVal) * 0.5).clamp(
              spec.minVal,
              spec.maxVal,
            ),
          };
          final trackId = TrackId(_activeTrackNumericId);
          widget.controller.registerAutomationLaneTarget(
            trackId,
            _activeLaneIndex,
            spec.targetPath,
          );
          final laneData = AutomationLaneData(
            laneId: _activeLaneIndex,
            parameterPath: spec.targetPath,
            unit: spec.unit,
            minValue: spec.minVal,
            maxValue: spec.maxVal,
            defaultValue: defaultVal,
            points: <AutomationPointData>[
              for (final AutomationCurvePoint p in _automationPoints)
                AutomationPointData(
                  beat: p.beat,
                  value: normToAutomationDomain(
                    p.value,
                    spec.unit,
                    spec.minVal,
                    spec.maxVal,
                  ),
                  curveType: AutomationSpecCurveTag.fromRaw(p.curveType).tag,
                  tension: p.tension,
                ),
            ],
          );
          return LayoutBuilder(
            builder: (BuildContext context, BoxConstraints autoBox) {
              final viewportW = math.max(1.0, autoBox.maxWidth);
              _lastAutomationViewportWidth = viewportW;
              final totalBeats = math.max(1.0, _totalAutomationBeats);
              final isZoomed =
                  _automationZoomFactor > _kAutomationZoomActiveThreshold;
              final double? explicitPpb =
                  isZoomed
                      ? (viewportW * _automationZoomFactor) / totalBeats
                      : null;
              final maxStart =
                  explicitPpb != null
                      ? math.max(0.0, totalBeats - (viewportW / explicitPpb))
                      : 0.0;
              final scrollStartBeat =
                  isZoomed
                      ? _automationScrollStartBeat.clamp(0.0, maxStart)
                      : 0.0;
              return EditorZoomSurface(
                key: const Key('automation_canvas_zoom_surface'),
                enableTrackpadPan: true,
                onHorizontalZoom: _zoomAutomationAtCursor,
                onHorizontalPan: _panAutomationByPixels,
                child: AutomationLanesView(
                  trackId: trackId,
                  totalTimelineBeats: _totalAutomationBeats,
                  scrollStartBeat: scrollStartBeat,
                  pxPerBeat: explicitPpb,
                  beatsPerBar: TimelineSubdivision.parseBeatsPerBar(
                    widget.controller.transport.timeSignature,
                  ),
                  currentBeat: widget.controller.telemetry.currentBeat,
                  playheadRepaint: widget.controller.telemetryNotifier,
                  resolvePlayheadBeat:
                      () => math.max(
                        widget.controller.telemetryNotifier.value.currentBeat,
                        widget.controller.telemetry.currentBeat,
                      ),
                  magneticSnapEnabled: widget.controller.magneticSnapEnabled,
                  selectedPointIndex: _selectedPointIndex,
                  selectedPointIndices: Set<int>.unmodifiable(
                    _selectedAutomationIndices,
                  ),
                  onSelectedPointChanged: (
                    int? primaryIdx,
                    Set<int> selectedSet,
                  ) {
                    _selectedPointIndex = primaryIdx;
                    _selectedAutomationIndices
                      ..clear()
                      ..addAll(selectedSet);
                  },
                  recordMode: widget.controller.automationRecordMode,
                  onRecordModeChanged:
                      widget.controller.setAutomationRecordMode,
                  showRuler: true,
                  onSeekBeat: widget.controller.seekToBeat,
                  onLivePreview:
                      (AutomationLaneData l, double v) =>
                          _handleAutomationLivePreview(l, spec, v),
                  lanes: <AutomationLaneData>[laneData],
                  onReplaceLanePoints:
                      (AutomationLaneData l, List<AutomationPointData> pts) =>
                          _handleReplaceLanePointsAtomic(l, pts, spec, trackId),
                  onIntent:
                      (StudioIntent i) => _handleAutomationCanvasIntent(
                        i,
                        laneData,
                        spec,
                        trackId,
                      ),
                ),
              );
            },
          );
        },
      ),
    );
  }

  void _addAutomationPoint() {
    final totalBeats = _totalAutomationBeats;
    double nextBeat = 0.0, nextVal = 0.5;
    if (_automationPoints.isNotEmpty) {
      if (_automationPoints.last.beat < totalBeats - 0.1) {
        nextBeat = (_automationPoints.last.beat + 2.0).clamp(0.0, totalBeats);
        nextVal = (_automationPoints.last.value + 0.08).clamp(0.05, 0.95);
      } else if (_automationPoints.length >= 2) {
        int bestIdx = 0;
        double maxGap = -1.0;
        for (int i = 0; i < _automationPoints.length - 1; i++) {
          final gap = _automationPoints[i + 1].beat - _automationPoints[i].beat;
          if (gap > maxGap) {
            maxGap = gap;
            bestIdx = i;
          }
        }
        final p0 = _automationPoints[bestIdx],
            p1 = _automationPoints[bestIdx + 1];
        nextBeat = (0.5 * (p0.beat + p1.beat)).clamp(0.0, totalBeats);
        nextVal = (0.5 * (p0.value + p1.value) + 0.18).clamp(0.10, 0.90);
      } else {
        nextBeat = (0.5 * totalBeats).clamp(0.0, totalBeats);
        nextVal = (_automationPoints.first.value + 0.18).clamp(0.10, 0.90);
      }
    }
    final newPoint = AutomationCurvePoint(
      beat: nextBeat,
      value: nextVal,
      curveType: AutomationSpecCurveTag.smooth.tag,
    );
    final spec = _activeLaneSpec;
    final hadSongLane = hasSongAutomationLaneInSource(
      widget.controller.sourceCode,
      spec.targetPath,
    );
    _updateTrayState(() {
      _automationPoints
        ..add(newPoint)
        ..sort((a, b) => a.beat.compareTo(b.beat));
      final idx = _automationPoints.indexOf(newPoint);
      _selectedPointIndex = idx >= 0 ? idx : null;
      _selectedAutomationIndices
        ..clear()
        ..addAll(<int>[if (_selectedPointIndex != null) _selectedPointIndex!]);
    });
    if (!hadSongLane && _automationPoints.length >= 2) {
      widget.controller.commitAutomationLanePointsAtomic(
        spec.targetPath,
        points: _domainTuplesFromTrayPoints(spec),
        previousPointCount: 0,
        trackId: TrackId(_activeTrackNumericId),
        laneId: _activeLaneIndex,
      );
    } else {
      widget.controller.upsertAutomationPointForTarget(
        spec.targetPath,
        beat: newPoint.beat,
        value: normToAutomationDomain(
          newPoint.value,
          spec.unit,
          spec.minVal,
          spec.maxVal,
        ),
        curveType: newPoint.curveType,
        trackId: TrackId(_activeTrackNumericId),
        laneId: _activeLaneIndex,
      );
    }
    _syncTrayCacheWithCurrentSource(spec);
  }

  void _deleteSelectedAutomationPoint() {
    if (_automationPoints.isEmpty) return;
    final prevCount = _automationPoints.length;
    final validMulti =
        _selectedAutomationIndices
            .where((int i) => i >= 0 && i < _automationPoints.length)
            .toSet();
    final Set<int> toDelete;
    if (validMulti.isNotEmpty) {
      toDelete = validMulti;
    } else if (_selectedPointIndex != null &&
        _selectedPointIndex! >= 0 &&
        _selectedPointIndex! < _automationPoints.length) {
      toDelete = <int>{_selectedPointIndex!};
    } else {
      toDelete = <int>{_automationPoints.length - 1};
    }

    final spec = _activeLaneSpec;
    final hadSongLane = hasSongAutomationLaneInSource(
      widget.controller.sourceCode,
      spec.targetPath,
    );
    final removeSpan = findSongAutomationLaneByteSpan(
      widget.controller.sourceCode,
      spec.targetPath,
    );
    final sortedDesc =
        toDelete.toList()..sort((int a, int b) => b.compareTo(a));
    final minRemoved = sortedDesc.last;

    _updateTrayState(() {
      for (final idx in sortedDesc) {
        _automationPoints.removeAt(idx);
      }
      _selectedAutomationIndices.clear();
      _selectedPointIndex =
          _automationPoints.isEmpty
              ? null
              : math.min(
                _automationPoints.length - 1,
                math.max(0, minRemoved - 1),
              );
      if (_selectedPointIndex != null) {
        _selectedAutomationIndices.add(_selectedPointIndex!);
      }
    });

    if (sortedDesc.length == 1 && hadSongLane && _automationPoints.isEmpty) {
      widget.controller.deleteAutomationPointForTarget(
        spec.targetPath,
        pointIndex: sortedDesc.first,
        trackId: TrackId(_activeTrackNumericId),
        laneId: _activeLaneIndex,
      );
    } else {
      widget.controller.commitAutomationLanePointsAtomic(
        spec.targetPath,
        points: _domainTuplesFromTrayPoints(spec),
        previousPointCount: prevCount,
        removeRowByteSpan: _automationPoints.isEmpty ? removeSpan : null,
        trackId: TrackId(_activeTrackNumericId),
        laneId: _activeLaneIndex,
      );
    }
    _syncTrayCacheWithCurrentSource(spec);
  }

  void _openAuxWorkbenchTab(StudioWorkbenchTab tab) {
    _updateTrayState(() => _auxiliaryWorkbenchTab = tab);
    _lastWorkbenchTab = tab;
    widget.controller.selectWorkbenchTab(tab);
  }

  Widget _buildShellMoreMenuButton({bool compact = false}) {
    final studioTheme = _effectiveTrayTheme(context);
    final String? activeOverflowLabel =
        _auxiliaryWorkbenchTab != null
            ? switch (_auxiliaryWorkbenchTab!) {
              StudioWorkbenchTab.fxAndPunchIn => 'Punch-In',
              StudioWorkbenchTab.arranger => 'Sections',
              StudioWorkbenchTab.moduleLibrary => 'Library',
              _ => null,
            }
            : switch (_activeTab) {
              BottomDetailTab.audio => 'Audio',
              BottomDetailTab.video => 'Video',
              BottomDetailTab.automation => 'Automation',
              _ => null,
            };
    return BottomDetailShellMoreMenu(
      studioTheme: studioTheme,
      activeOverflowLabel: activeOverflowLabel,
      compact: compact,
      primaryChoices: <BottomDetailMoreMenuChoice>[
        for (final (k, v, t) in <(Key, String, BottomDetailTab)>[
          (BottomDetailTrayKeys.tabAudio, 'audio', BottomDetailTab.audio),
          (BottomDetailTrayKeys.tabVideo, 'video', BottomDetailTab.video),
          (
            BottomDetailTrayKeys.tabAutomation,
            'automation',
            BottomDetailTab.automation,
          ),
        ])
          (
            key: k,
            value: v,
            icon: t.icon,
            label: t.label,
            selected: _auxiliaryWorkbenchTab == null && _activeTab == t,
          ),
      ],
      auxChoices: <BottomDetailMoreMenuChoice>[
        for (final (k, v, t, l) in <(Key, String, StudioWorkbenchTab, String)>[
          (
            const Key('workbench_tab_fx_and_punch_in'),
            'punch_in',
            StudioWorkbenchTab.fxAndPunchIn,
            'Punch-In',
          ),
          (
            const Key('workbench_tab_arranger'),
            'sections',
            StudioWorkbenchTab.arranger,
            'Sections',
          ),
          (
            const Key('workbench_tab_module_library'),
            'library',
            StudioWorkbenchTab.moduleLibrary,
            'Library',
          ),
        ])
          (
            key: k,
            value: v,
            icon: t.icon,
            label: l,
            selected: _auxiliaryWorkbenchTab == t,
          ),
      ],
      onSelected: (String value) {
        switch (value) {
          case 'audio':
            setTab(BottomDetailTab.audio);
          case 'video':
            setTab(BottomDetailTab.video);
          case 'automation':
            setTab(BottomDetailTab.automation);
          case 'punch_in':
            _openAuxWorkbenchTab(StudioWorkbenchTab.fxAndPunchIn);
          case 'sections':
            _openAuxWorkbenchTab(StudioWorkbenchTab.arranger);
          case 'library':
            _openAuxWorkbenchTab(StudioWorkbenchTab.moduleLibrary);
        }
      },
    );
  }

  Widget _buildMoreMenuRow(
    StudioThemeData studioTheme,
    TonaIcon icon,
    String label,
    bool isSelected,
  ) {
    final activeCyan =
        _isTrayLightTheme(studioTheme)
            ? const Color(0xFF0369A1)
            : studioTheme.accentCyan;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        TonaSvgIcon(
          icon,
          size: 12.0,
          color: isSelected ? activeCyan : studioTheme.secondaryText,
        ),
        const SizedBox(width: 8.0),
        Flexible(
          child: Text(
            label,
            overflow: TextOverflow.ellipsis,
            style: _trayMonoStyle(
              isSelected ? activeCyan : studioTheme.primaryText,
              fontSize: 10.5,
              fontWeight: isSelected ? FontWeight.w700 : FontWeight.w500,
            ),
          ),
        ),
      ],
    );
  }
}
