part of 'timeline_ruler_and_markers.dart';

/// VSync-interpolated playhead notifier driving `CustomPainter(repaint: ...)` with zero widget `setState` (`M41.3`).
final class TimelineVsyncPlayheadNotifier extends ChangeNotifier {
  TimelineVsyncPlayheadNotifier({
    required this.controller,
    required TickerProvider vsync,
  }) {
    _ticker = vsync.createTicker(_onTick);
    _syncAnchor();
    controller.transport.addListener(_onSourceChanged);
    controller.transport.playheadBeatNotifier.addListener(_onSourceChanged);
    controller.telemetryNotifier.addListener(_onSourceChanged);
  }

  static const Duration _kMaxExtrapolationWindow = Duration(milliseconds: 180);

  final TonaStudioController controller;
  late final Ticker _ticker;
  double _anchorBeat = 0.0, _interpolatedBeat = 0.0;
  Duration? _anchorTickElapsed;
  Duration _lastTickElapsed = Duration.zero;
  bool _disposed = false;

  double get currentBeat => _interpolatedBeat;

  double _readAuthoritativeBeat() {
    final teleBeat = math.max(
      controller.telemetryNotifier.value.currentBeat,
      controller.telemetry.currentBeat,
    );
    final transportBeat = math.max(
      controller.transport.playheadBeat,
      controller.transport.playheadBeatNotifier.value,
    );
    return (controller.isPlaying || transportBeat <= 0.0)
        ? math.max(transportBeat, teleBeat)
        : transportBeat;
  }

  void _syncAnchor() {
    _anchorBeat = _interpolatedBeat = _readAuthoritativeBeat();
    _anchorTickElapsed = _ticker.isActive ? _lastTickElapsed : null;
    if (controller.isPlaying && !_ticker.isActive) {
      _ticker.start();
    } else if (!controller.isPlaying && _ticker.isActive) {
      _ticker.stop();
    }
  }

  void _onSourceChanged() {
    if (_disposed) return;
    _syncAnchor();
    notifyListeners();
  }

  void _onTick(Duration elapsed) {
    if (_disposed) return;
    _lastTickElapsed = elapsed;
    final dt = elapsed - (_anchorTickElapsed ??= elapsed);
    if (!controller.isPlaying || dt >= _kMaxExtrapolationWindow) {
      _ticker.stop();
      return;
    }
    final rawBpm =
        controller.lens.bpm > 0.0
            ? controller.lens.bpm
            : controller.transport.bpm;
    final bpm = (rawBpm > 0.0 ? rawBpm : 120.0).clamp(20.0, 300.0);
    double nextBeat =
        _anchorBeat + (dt.inMicroseconds / 1000000.0) * (bpm / 60.0);
    if (controller.transport.loopEnabled) {
      final lStart = controller.transport.loopStartBeat;
      final lEnd = controller.transport.loopEndBeat;
      if (lEnd > lStart + 0.01 && nextBeat >= lEnd) {
        nextBeat = lStart + ((nextBeat - lStart) % (lEnd - lStart));
      }
    }
    if ((nextBeat - _interpolatedBeat).abs() > 1e-6) {
      _interpolatedBeat = nextBeat;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    controller.transport.removeListener(_onSourceChanged);
    controller.transport.playheadBeatNotifier.removeListener(_onSourceChanged);
    controller.telemetryNotifier.removeListener(_onSourceChanged);
    _ticker.dispose();
    super.dispose();
  }
}

/// Crisp `1.5 px` continuous vertical playhead cursor + cap painted directly via `repaint:` (`M41.3`).
class TimelineRulerVsyncPlayheadPainter extends CustomPainter {
  TimelineRulerVsyncPlayheadPainter({
    required this.playheadNotifier,
    required this.scrollStartBeat,
    required this.pxPerBeat,
    required this.isLightMode,
  }) : super(repaint: playheadNotifier);

  final TimelineVsyncPlayheadNotifier playheadNotifier;
  final double scrollStartBeat;
  final double pxPerBeat;
  final bool isLightMode;

  double resolvePlayheadX() =>
      (playheadNotifier.currentBeat - scrollStartBeat) * pxPerBeat;

  @override
  void paint(Canvas canvas, Size size) {
    if (pxPerBeat <= 0.0 || size.width <= 1.0) return;
    final phX = resolvePlayheadX();
    if (phX < -6.0 || phX > size.width + 6.0) return;
    final color =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    canvas.drawLine(
      Offset(phX, 0.0),
      Offset(phX, size.height),
      Paint()
        ..color = color
        ..strokeWidth = 1.5,
    );
    final cap =
        Path()
          ..moveTo(phX - 4.5, size.height - 6.0)
          ..lineTo(phX + 4.5, size.height - 6.0)
          ..lineTo(phX, size.height)
          ..close();
    canvas.drawPath(cap, Paint()..color = color);
  }

  @override
  bool shouldRepaint(covariant TimelineRulerVsyncPlayheadPainter oldDelegate) =>
      oldDelegate.playheadNotifier != playheadNotifier ||
      oldDelegate.scrollStartBeat != scrollStartBeat ||
      oldDelegate.pxPerBeat != pxPerBeat ||
      oldDelegate.isLightMode != isLightMode;
}

class _TimelineRulerAndMarkersState extends State<TimelineRulerAndMarkers>
    with SingleTickerProviderStateMixin {
  final List<CueMarkerData> _localMarkers = <CueMarkerData>[];
  final Map<String, Duration> _rulerSectionTapTimestamps = <String, Duration>{};
  Duration _lastRulerSectionPointerDown = Duration.zero;
  double? _dragMarkerOrigBeat, _dragMarkerRawBeat, _dragMarkerPreviewBeat;
  double? _dragLoopRawStart, _dragLoopRawEnd, _dragLoopOrigDur;
  String? _dragMarkerId, _dragMarkerOrigLabel;
  late TimelineVsyncPlayheadNotifier _vsyncPlayhead;
  bool _isSyncingMeterContext = false;
  bool _hasSyncedOnce = false;
  String? _lastSyncedSig;
  List<({int bar, int numerator, int denominator})> _lastSyncedMeterChanges =
      const <({int bar, int numerator, int denominator})>[];
  bool? _lastSyncedTriplet;
  TimelineSubdivision? _lastSyncedSubOverride;

  void _requestRulerStateRebuild() {
    if (mounted) setState(() {});
  }

  static bool _meterListsEqual(
    List<({int bar, int numerator, int denominator})> a,
    List<({int bar, int numerator, int denominator})> b,
  ) {
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  void _syncPainterStaticContextOnly() {
    TimelineGridPainter.syncActiveMeterContext(
      timeSignature: widget.controller.transport.timeSignature,
      meterChanges: widget.controller.songMeterChanges,
      tripletGridEnabled: widget.controller.tripletGridEnabled,
      gridSubdivisionOverride:
          widget.controller.arranger.gridSubdivisionOverride,
    );
  }

  void _syncMeterAndTripletContext({bool notifyArranger = false}) {
    if (_isSyncingMeterContext) return;
    final sig = widget.controller.transport.timeSignature;
    final changes = widget.controller.songMeterChanges;
    final triplet = widget.controller.tripletGridEnabled;
    final subOverride = widget.controller.arranger.gridSubdivisionOverride;
    final contextChanged =
        !_hasSyncedOnce ||
        _lastSyncedSig != sig ||
        _lastSyncedTriplet != triplet ||
        _lastSyncedSubOverride != subOverride ||
        !_meterListsEqual(_lastSyncedMeterChanges, changes);
    _hasSyncedOnce = true;
    _lastSyncedSig = sig;
    _lastSyncedMeterChanges =
        List<({int bar, int numerator, int denominator})>.unmodifiable(changes);
    _lastSyncedTriplet = triplet;
    _lastSyncedSubOverride = subOverride;
    TimelineGridPainter.syncActiveMeterContext(
      timeSignature: sig,
      meterChanges: changes,
      tripletGridEnabled: triplet,
      gridSubdivisionOverride: subOverride,
    );
    _isSyncingMeterContext = true;
    try {
      widget.controller.arranger.syncGridMeterContext(
        timeSignature: sig,
        meterChanges: changes,
        tripletGridEnabled: triplet,
        gridSubdivisionOverride: subOverride,
        syncSubdivisionOverride: true,
        notify: false,
      );
      if (notifyArranger && contextChanged) {
        widget.controller.arranger.notifyGridContextChanged();
      }
    } finally {
      _isSyncingMeterContext = false;
    }
  }

  bool _consumeRulerSectionDoubleTap(String secKey) {
    final now =
        _lastRulerSectionPointerDown > Duration.zero
            ? _lastRulerSectionPointerDown
            : SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final prev = _rulerSectionTapTimestamps[secKey];
    if (prev != null &&
        now > prev &&
        (now - prev) <= const Duration(milliseconds: 300)) {
      _rulerSectionTapTimestamps.remove(secKey);
      return true;
    }
    _rulerSectionTapTimestamps[secKey] = now;
    return false;
  }

  @override
  void initState() {
    super.initState();
    _vsyncPlayhead = TimelineVsyncPlayheadNotifier(
      controller: widget.controller,
      vsync: this,
    );
    _syncMeterAndTripletContext();
    _subscribe();
  }

  @override
  void didUpdateWidget(covariant TimelineRulerAndMarkers oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _unsubscribe(oldWidget.controller);
      _vsyncPlayhead.dispose();
      _vsyncPlayhead = TimelineVsyncPlayheadNotifier(
        controller: widget.controller,
        vsync: this,
      );
      _syncMeterAndTripletContext();
      _subscribe();
    }
  }

  @override
  void dispose() {
    _unsubscribe(widget.controller);
    _vsyncPlayhead.dispose();
    TimelineGridPainter.clearActiveMeterContext();
    super.dispose();
  }

  void _subscribe() {
    widget.controller.addListener(_onControllerUpdated);
    widget.controller.transport.addListener(_onControllerUpdated);
    widget.controller.arranger.addListener(_onControllerUpdated);
    widget.controller.themeManager.addListener(_onControllerUpdated);
    widget.controller.preferencesViewModel.addListener(_onControllerUpdated);
  }

  void _unsubscribe(TonaStudioController c) {
    c.removeListener(_onControllerUpdated);
    c.transport.removeListener(_onControllerUpdated);
    c.arranger.removeListener(_onControllerUpdated);
    c.themeManager.removeListener(_onControllerUpdated);
    c.preferencesViewModel.removeListener(_onControllerUpdated);
  }

  void _onControllerUpdated() {
    _syncMeterAndTripletContext(notifyArranger: true);
    if (mounted) setState(() {});
  }

  double get _scrollStartBeat =>
      widget.scrollStartBeat ?? widget.controller.arranger.scrollStartBeat;
  double get _pxPerBeat =>
      widget.pxPerBeat ?? widget.controller.arranger.pxPerBeat;
  double get _totalBeats {
    if (widget.totalBeats != null) return widget.totalBeats!;
    double maxBeat = 32.0;
    final sections = widget.sections ?? widget.controller.lens.sections;
    for (final sec in sections) {
      maxBeat = math.max(maxBeat, sec.startBeat + sec.durationBeats);
    }
    for (final strip in widget.controller.arrangementTrackStrips) {
      for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
        maxBeat = math.max(maxBeat, clip.startBeat + clip.lengthBeats);
      }
    }
    return maxBeat;
  }

  double get _beatsPerBar => TimelineSubdivision.parseBeatsPerBar(
    widget.controller.transport.timeSignature,
  );
  TimelineSubdivision get _finestSubdivision =>
      widget.finestSubdivision ??
      widget.controller.arranger.gridSubdivisionOverride ??
      TimelineSubdivision.forPxPerBeat(
        _pxPerBeat,
        triplet: widget.controller.tripletGridEnabled,
      );
  double get _loopStartBeat => widget.controller.transport.loopStartBeat;
  double get _loopEndBeat => widget.controller.transport.loopEndBeat;

  bool get _loopEnabled => widget.controller.transport.loopEnabled;
  double get _currentBeat {
    final teleBeat = math.max(
      widget.controller.telemetryNotifier.value.currentBeat,
      widget.controller.telemetry.currentBeat,
    );
    return (widget.controller.isPlaying ||
            widget.controller.transport.playheadBeat <= 0.0)
        ? math.max(widget.controller.transport.playheadBeat, teleBeat)
        : widget.controller.transport.playheadBeat;
  }

  void _updateLoopLive(double start, double end) {
    final clampedStart = math.max(0.0, start);
    final clampedEnd = math.max(clampedStart + 1.0, end);
    final length = math.max(1.0, clampedEnd - clampedStart);
    widget.controller.setLoopRegionLive(clampedStart, length);
    widget.onLoopRegionChanged?.call(clampedStart, clampedEnd);
    if (mounted) setState(() {});
  }

  void _commitLoop() {
    _dragLoopRawStart = null;
    _dragLoopRawEnd = null;
    _dragLoopOrigDur = null;
    final clampedStart = math.max(0.0, _loopStartBeat);
    final length = math.max(1.0, _loopEndBeat - clampedStart);
    widget.controller.setLoopRegion(clampedStart, length);
    widget.onLoopRegionChanged?.call(clampedStart, clampedStart + length);
    if (mounted) setState(() {});
  }

  void _resetLoopBraceToDefault() {
    final defaultEnd = 4.0 * (_beatsPerBar > 0.0 ? _beatsPerBar : 4.0);
    _updateLoopLive(0.0, defaultEnd);
    _commitLoop();
  }

  void _beginLeftHandleDrag(DragStartDetails _) {
    _dragLoopRawStart = _loopStartBeat;
    _dragLoopRawEnd = _loopEndBeat;
  }

  void _beginRightHandleDrag(DragStartDetails _) {
    _dragLoopRawStart = _loopStartBeat;
    _dragLoopRawEnd = _loopEndBeat;
  }

  void _beginBodyDrag(DragStartDetails _) {
    _dragLoopRawStart = _loopStartBeat;
    _dragLoopOrigDur = math.max(1.0, _loopEndBeat - _loopStartBeat);
  }

  void _onLeftHandleDrag(DragUpdateDetails d) {
    final anchorEnd = _dragLoopRawEnd ?? _loopEndBeat;
    final nextRaw = math.max(
      0.0,
      (_dragLoopRawStart ?? _loopStartBeat) +
          d.delta.dx / math.max(1.0, _pxPerBeat),
    );
    _dragLoopRawStart = nextRaw;
    final snapped = widget.controller.arranger.snapBeatToGrid(
      nextRaw,
      magneticSnapEnabled: widget.controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
      tripletGridEnabled: widget.controller.tripletGridEnabled,
    );
    final start = snapped.clamp(0.0, math.max(0.0, anchorEnd - 1.0)).toDouble();
    _updateLoopLive(start, math.max(start + 1.0, anchorEnd));
  }

  void _onRightHandleDrag(DragUpdateDetails d) {
    final anchorStart = _dragLoopRawStart ?? _loopStartBeat;
    final nextRaw = math.max(
      anchorStart + 1.0,
      (_dragLoopRawEnd ?? _loopEndBeat) +
          d.delta.dx / math.max(1.0, _pxPerBeat),
    );
    _dragLoopRawEnd = nextRaw;
    final snapped = widget.controller.arranger.snapBeatToGrid(
      nextRaw,
      magneticSnapEnabled: widget.controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
      tripletGridEnabled: widget.controller.tripletGridEnabled,
    );
    final end = math.max(anchorStart + 1.0, snapped);
    _updateLoopLive(anchorStart, end);
  }

  void _onBodyDrag(DragUpdateDetails d) {
    final dur =
        _dragLoopOrigDur ?? math.max(1.0, _loopEndBeat - _loopStartBeat);
    final nextRaw = math.max(
      0.0,
      (_dragLoopRawStart ?? _loopStartBeat) +
          d.delta.dx / math.max(1.0, _pxPerBeat),
    );
    _dragLoopRawStart = nextRaw;
    final start = math.max(
      0.0,
      widget.controller.arranger.snapBeatToGrid(
        nextRaw,
        magneticSnapEnabled: widget.controller.magneticSnapEnabled,
        bypassSnap: HardwareKeyboard.instance.isShiftPressed,
        tripletGridEnabled: widget.controller.tripletGridEnabled,
      ),
    );
    _updateLoopLive(start, start + dur);
  }

  Future<void> _exportLoopRegionWav() async {
    final bytes = await widget.controller.exportLoopRegionWav();
    final sBar = (_loopStartBeat / _beatsPerBar + 1.0).toStringAsFixed(0);
    final eBar = (_loopEndBeat / _beatsPerBar + 1.0).toStringAsFixed(0);
    StudioExportFileSaver.saveExportedBytes(
      'tona_loop_${sBar}_to_$eBar.wav',
      bytes,
      mimeType: 'audio/wav',
    );
  }

  Future<void> _exportSectionWav(String sectionName) async {
    final clean = sectionName.trim().replaceFirst('#', '');
    final bytes = await widget.controller.exportSectionWav(clean);
    StudioExportFileSaver.saveExportedBytes(
      'tona_section_$clean.wav',
      bytes,
      mimeType: 'audio/wav',
    );
  }

  void _seekAtPixel(double localDx, {bool snap = true}) {
    final safePpb = math.max(1.0, _pxPerBeat);
    if (!snap) {
      final box = context.findRenderObject() as RenderBox?;
      if (box != null && box.hasSize) {
        if (localDx > box.size.width) {
          widget.controller.arranger.scrollByBeats(
            (localDx - box.size.width) / safePpb,
            userInitiated: true,
          );
        } else if (localDx < 0.0) {
          widget.controller.arranger.scrollByBeats(
            localDx / safePpb,
            userInitiated: true,
          );
        }
      }
    }
    final target =
        (_scrollStartBeat + localDx / safePpb)
            .clamp(0.0, _totalBeats)
            .toDouble();
    final finalBeat =
        snap
            ? widget.controller.arranger
                .snapBeatToGrid(
                  target,
                  magneticSnapEnabled: widget.controller.magneticSnapEnabled,
                  bypassSnap: HardwareKeyboard.instance.isShiftPressed,
                  tripletGridEnabled: widget.controller.tripletGridEnabled,
                )
                .clamp(0.0, _totalBeats)
                .toDouble()
            : target;
    widget.controller.seekToBeat(finalBeat, wrapToLoop: false);
    if (widget.onSeek != null &&
        widget.onSeek != widget.controller.seekToBeat) {
      widget.onSeek!(finalBeat);
    }
    if (mounted) setState(() {});
  }

  void _createMarkerAtPixel(double localDx) {
    final rawBeat = math.max(
      0.0,
      _scrollStartBeat + localDx / math.max(1.0, _pxPerBeat),
    );
    final snappedBeat = widget.controller.arranger.snapBeatToGrid(
      rawBeat,
      magneticSnapEnabled: widget.controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
      tripletGridEnabled: widget.controller.tripletGridEnabled,
    );
    final name = 'Marker ${_gatherAllMarkers().length + 1}';
    widget.controller.upsertMarker(snappedBeat, name);
    widget.onMarkerCreated?.call(snappedBeat, name);
    if (mounted) setState(() {});
  }

  bool _isLightTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  bool get _isScopeLightMode {
    final scoped = ArrangementOverviewMinimap.maybeScopedTheme(context);
    if (scoped != null) {
      return _isLightTheme(scoped);
    }
    final scaffoldBg =
        Scaffold.maybeOf(context)?.widget.backgroundColor ??
        Theme.of(context).scaffoldBackgroundColor;
    return scaffoldBg.computeLuminance() > 0.45;
  }

  @override
  Widget build(BuildContext context) {
    _syncPainterStaticContextOnly();
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.themeManager,
        widget.controller.preferencesViewModel,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = ArrangementOverviewMinimap.resolveEffectiveTheme(
          context,
          widget.controller.themeManager.theme,
          isScopeLightMode: _isScopeLightMode,
        );
        final totalHeight =
            widget.loopBraceHeight +
            widget.rulerHeight +
            widget.markerLaneHeight;
        return Container(
          height: totalHeight,
          color: studioTheme.background,
          child: Column(
            children: <Widget>[
              _buildLoopBraceBand(),
              _buildRulerTickBand(),
              _buildMarkerLaneBand(),
            ],
          ),
        );
      },
    );
  }

  static TextStyle _rulerMonoStyle(
    Color color, {
    FontWeight weight = FontWeight.w700,
  }) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: 10.0,
    height: 1.0,
    fontWeight: weight,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    color: color,
  );

  static const BoxDecoration _clearBadgeDeco = BoxDecoration(
    color: Colors.transparent,
    borderRadius: BorderRadius.all(Radius.circular(5.0)),
    border: Border.fromBorderSide(
      BorderSide(color: Colors.transparent, width: 0.8),
    ),
  );

  Widget _buildLoopBraceBand() {
    final studioTheme = ArrangementOverviewMinimap.resolveEffectiveTheme(
      context,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final isLightMode = _isLightTheme(studioTheme);
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final loopStartX = (_loopStartBeat - _scrollStartBeat) * _pxPerBeat;
    final loopEndX = (_loopEndBeat - _scrollStartBeat) * _pxPerBeat;

    return Container(
      key: const Key('timeline_loop_brace_band'),
      height: widget.loopBraceHeight,
      color: studioTheme.surface,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints constraints) {
          const double minLoopBarWidth = 16.0;
          const double loopHandleWidth = 22.0;
          const double loopEdgeOverflowEpsilon = 2.0;
          final maxW = math.max(0.0, constraints.maxWidth);
          final double clampedStartX =
              maxW <= minLoopBarWidth
                  ? 0.0
                  : loopStartX.clamp(0.0, maxW - minLoopBarWidth);
          final double clampedEndX =
              maxW <= 0.0
                  ? 0.0
                  : loopEndX.clamp(
                    math.min(maxW, clampedStartX + minLoopBarWidth),
                    maxW,
                  );
          final displayW = math.max(0.0, clampedEndX - clampedStartX);
          final maxHandleLeft = math.max(0.0, maxW - loopHandleWidth);
          final leftHandleOffscreen = loopStartX < -loopEdgeOverflowEpsilon;
          final rightHandleOffscreen =
              loopEndX > maxW + loopEdgeOverflowEpsilon;

          return Stack(
            clipBehavior: Clip.hardEdge,
            children: <Widget>[
              Positioned.fill(
                child: GestureDetector(
                  behavior: HitTestBehavior.translucent,
                  excludeFromSemantics: true,
                  onTapDown:
                      (TapDownDetails d) =>
                          _seekAtPixel(d.localPosition.dx, snap: true),
                  onHorizontalDragUpdate:
                      (DragUpdateDetails d) =>
                          _seekAtPixel(d.localPosition.dx, snap: false),
                ),
              ),
              Positioned(
                left: clampedStartX,
                width: displayW,
                top: 0.0,
                bottom: 0.0,
                child: TonaZeroLatencyTap(
                  gestureKey: const Key('timeline_loop_brace_body'),
                  behavior: HitTestBehavior.opaque,
                  dragStartBehavior: DragStartBehavior.down,
                  onTap: widget.controller.toggleLoop,
                  onDoubleTap: _resetLoopBraceToDefault,
                  onSecondaryTapUp: (_) => _exportLoopRegionWav(),
                  onLongPress: _exportLoopRegionWav,
                  onHorizontalDragStart: _beginBodyDrag,
                  onHorizontalDragUpdate: _onBodyDrag,
                  onHorizontalDragEnd: (_) => _commitLoop(),
                  onHorizontalDragCancel: _commitLoop,
                  child: Container(
                    decoration: BoxDecoration(
                      color: activeAmber.withValues(
                        alpha: _loopEnabled ? 0.28 : 0.10,
                      ),
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    alignment: Alignment.centerLeft,
                    child: Padding(
                      padding: const EdgeInsets.only(left: 18.0),
                      child: Container(
                        key: const Key('timeline_loop_brace_label_badge'),
                        height: 12.0,
                        padding: const EdgeInsets.symmetric(horizontal: 5.0),
                        decoration: _clearBadgeDeco,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.repeatLoop,
                              size: 9.0,
                              color:
                                  isLightMode
                                      ? const Color(0xFF92400E)
                                      : AppConstants.accentAmber,
                            ),
                            const SizedBox(width: 3.0),
                            Text(
                              '${leftHandleOffscreen ? '← ' : ''}${widget.controller.formatLoopBarRangeLabel()}${rightHandleOffscreen ? ' →' : ''}',
                              maxLines: 1,
                              overflow: TextOverflow.clip,
                              style: _rulerMonoStyle(
                                isLightMode
                                    ? const Color(0xFF92400E)
                                    : AppConstants.accentAmber,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              _buildLoopHandle(
                left: (loopStartX - 8.0).clamp(0.0, maxHandleLeft),
                gestureKey: const Key('timeline_loop_brace_handle_left'),
                badgeKey: const Key('timeline_loop_brace_handle_left_badge'),
                activeAmber:
                    leftHandleOffscreen
                        ? activeAmber.withValues(alpha: 0.45)
                        : activeAmber,
                onDoubleTap: () {
                  _updateLoopLive(0.0, math.max(1.0, _loopEndBeat));
                  _commitLoop();
                },
                onDragStart: _beginLeftHandleDrag,
                onDragUpdate: _onLeftHandleDrag,
              ),
              _buildLoopHandle(
                left: (loopEndX - 14.0).clamp(0.0, maxHandleLeft),
                gestureKey: const Key('timeline_loop_brace_handle_right'),
                badgeKey: const Key('timeline_loop_brace_handle_right_badge'),
                activeAmber:
                    rightHandleOffscreen
                        ? activeAmber.withValues(alpha: 0.45)
                        : activeAmber,
                onDoubleTap: () {
                  _updateLoopLive(
                    _loopStartBeat,
                    math.max(_loopStartBeat + _beatsPerBar, 4.0 * _beatsPerBar),
                  );
                  _commitLoop();
                },
                onDragStart: _beginRightHandleDrag,
                onDragUpdate: _onRightHandleDrag,
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildLoopHandle({
    required double left,
    required Key gestureKey,
    required Key badgeKey,
    required Color activeAmber,
    required VoidCallback onDoubleTap,
    required GestureDragStartCallback onDragStart,
    required GestureDragUpdateCallback onDragUpdate,
  }) => Positioned(
    left: left,
    width: 22.0,
    top: 0.0,
    bottom: 0.0,
    child: GestureDetector(
      key: gestureKey,
      behavior: HitTestBehavior.opaque,
      dragStartBehavior: DragStartBehavior.down,
      onDoubleTap: onDoubleTap,
      onHorizontalDragStart: onDragStart,
      onHorizontalDragUpdate: onDragUpdate,
      onHorizontalDragEnd: (_) => _commitLoop(),
      onHorizontalDragCancel: _commitLoop,
      child: Center(
        child: Container(
          key: badgeKey,
          width: 10.0,
          height: widget.loopBraceHeight - 2.0,
          decoration: BoxDecoration(
            color: activeAmber,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: activeAmber.withValues(alpha: 0.85),
              width: 0.8,
            ),
          ),
        ),
      ),
    ),
  );

  Widget _buildSectionPill(
    List<SectionLens> sections,
    int secIdx,
    SectionLens sec,
    double effectiveLeft,
    String cleanSecName,
    String labelText,
    Color activeLavender,
    bool isLightMode,
  ) => Positioned(
    left: effectiveLeft,
    top: 1.0,
    height: 12.0,
    child: Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (e) => _lastRulerSectionPointerDown = e.timeStamp,
      child: GestureDetector(
        key: Key('timeline_ruler_section_$cleanSecName'),
        behavior: HitTestBehavior.opaque,
        onTap: () {
          if (_consumeRulerSectionDoubleTap(cleanSecName)) {
            final secEnd = sec.startBeat + math.max(1.0, sec.durationBeats);
            _updateLoopLive(sec.startBeat, secEnd);
            _commitLoop();
            if (!widget.controller.transport.loopEnabled) {
              widget.controller.toggleLoop();
            }
            return;
          }
          widget.controller.jumpToSection(sec.name);
          widget.onSeek?.call(sec.startBeat);
        },
        onSecondaryTapUp:
            (d) => unawaited(
              _openSectionContextMenu(
                context,
                d.globalPosition,
                sections,
                secIdx,
                sec,
              ),
            ),
        onLongPressStart:
            (d) => unawaited(
              _openSectionContextMenu(
                context,
                d.globalPosition,
                sections,
                secIdx,
                sec,
              ),
            ),
        child: Container(
          key: Key('timeline_ruler_section_badge_$cleanSecName'),
          padding: const EdgeInsets.symmetric(horizontal: 5.0),
          decoration: BoxDecoration(
            color: activeLavender.withValues(alpha: isLightMode ? 0.16 : 0.25),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: activeLavender.withValues(alpha: 0.55),
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(labelText, style: _rulerMonoStyle(activeLavender)),
          ),
        ),
      ),
    ),
  );

  Widget _buildRulerTickBand() {
    final studioTheme = ArrangementOverviewMinimap.resolveEffectiveTheme(
      context,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final isLightMode = _isLightTheme(studioTheme);
    final activeLavender =
        isLightMode ? const Color(0xFF5B21B6) : AppConstants.accentLavender;
    final sections = widget.sections ?? widget.controller.lens.sections;
    final positionedSections = <Widget>[];
    if (sections.isNotEmpty) {
      double lastRightEdge = -1000.0;
      for (int secIdx = 0; secIdx < sections.length; secIdx++) {
        final sec = sections[secIdx];
        if (sec.startBeat >= _scrollStartBeat - _beatsPerBar &&
            sec.startBeat <= _scrollStartBeat + _totalBeats) {
          final rawLeft = (sec.startBeat - _scrollStartBeat) * _pxPerBeat + 8.0;
          final effectiveLeft = math.max(rawLeft, lastRightEdge + 4.0);
          final cleanSecName = sec.name.replaceFirst('#', '').trim();
          final labelText = '#$cleanSecName';
          lastRightEdge = effectiveLeft + labelText.length * 6.2 + 12.0;
          positionedSections.add(
            _buildSectionPill(
              sections,
              secIdx,
              sec,
              effectiveLeft,
              cleanSecName,
              labelText,
              activeLavender,
              isLightMode,
            ),
          );
        }
      }
    }
    return Container(
      key: const Key('timeline_ruler_tick_band'),
      height: widget.rulerHeight,
      color: studioTheme.card,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown:
              (PointerDownEvent e) =>
                  _lastRulerSectionPointerDown = e.timeStamp,
          child: GestureDetector(
            key: const Key('timeline_bar_beat_scrub_ruler'),
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: true,
            onTapDown: (TapDownDetails details) {
              if (_consumeRulerSectionDoubleTap('__scrub_ruler__')) {
                if (widget.controller.transport.loopEnabled &&
                    widget.controller.transport.loopStartBeat > 0.0) {
                  widget.controller.toggleLoop();
                }
                widget.controller.seekToBeat(0.0);
                widget.onSeek?.call(0.0);
                if (mounted) setState(() {});
                return;
              }
              _seekAtPixel(details.localPosition.dx, snap: true);
            },
            onHorizontalDragUpdate:
                (DragUpdateDetails details) =>
                    _seekAtPixel(details.localPosition.dx, snap: false),
            onSecondaryTapUp:
                (TapUpDetails d) => unawaited(
                  _openGridSubdivisionContextMenu(
                    context,
                    d.globalPosition,
                    localDx: d.localPosition.dx,
                  ),
                ),
            child: Stack(
              clipBehavior: Clip.hardEdge,
              children: <Widget>[
                Positioned.fill(
                  child: RepaintBoundary(
                    child: CustomPaint(
                      painter: MeterAwareTimelineRulerPainter(
                        scrollStartBeat: _scrollStartBeat,
                        pxPerBeat: _pxPerBeat,
                        totalBeats: _totalBeats,
                        currentBeat:
                            widget.controller.isPlaying
                                ? -1000.0
                                : _currentBeat,
                        finestSubdivision: _finestSubdivision,
                        beatsPerBar: _beatsPerBar,
                        hoverBeat: null,
                        isLightMode: isLightMode,
                        timeSignature:
                            widget.controller.transport.timeSignature,
                        meterChanges: widget.controller.songMeterChanges,
                        tripletGridEnabled:
                            widget.controller.tripletGridEnabled,
                        gridSubdivisionOverride:
                            widget.controller.arranger.gridSubdivisionOverride,
                      ),
                    ),
                  ),
                ),
                ...positionedSections,
                Positioned.fill(
                  child: IgnorePointer(
                    child: RepaintBoundary(
                      child: CustomPaint(
                        key: const Key('timeline_ruler_vsync_playhead'),
                        painter: TimelineRulerVsyncPlayheadPainter(
                          playheadNotifier: _vsyncPlayhead,
                          scrollStartBeat: _scrollStartBeat,
                          pxPerBeat: _pxPerBeat,
                          isLightMode: isLightMode,
                        ),
                      ),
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
}
