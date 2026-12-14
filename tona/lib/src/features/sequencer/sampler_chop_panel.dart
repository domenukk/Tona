import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/widgets/editor_zoom_surface.dart';
import '../preferences/theme_manager.dart';
import 'sampler_chop_widgets.dart' as chop_widgets;
import 'sampler_chop_widgets.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'sampler_chop_panel_pads_part.dart';
part 'sampler_chop_panel_sequencer_part.dart';
part 'sampler_chop_panel_transients_part.dart';
part 'sampler_chop_panel_trim_part.dart';

enum _TrimDragTarget {
  none,
  startHandle,
  endHandle,
  loopStartHandle,
  loopEndHandle,
  fadeInHandle,
  fadeOutHandle,
  sliceMarker,
}

/// Dedicated Tona Sampler & Slice Chopping Studio (`StudioWorkbenchTab.samplerChops`).
///
/// Provides disk sample search, browser/device `.wav` audio upload, real-time PCM peak
/// waveform visualization with interactive `start:`/`end:` trim handles, directional
/// `.rev` playhead sweep, `LPF`/`HPF`/`BPF` resonant filter controls, pitch shifting,
/// 16 MPC slice audition pads (with `REV AUDITION` mode), 6 studio chop presets, and a
/// 16-step chopper sequencer supporting slice repeats (`3*2`, `7*4`), reverse (`0.rev`,
/// `0.rev*2`), and per-step pitch offsets (`2^+3`) bi-directionally synced with Tona.
/// Minimum horizontal zoom factor shared across Sampler and Clip & Takes editors.
const double kSamplerMinWaveformZoom = 0.5;

/// Maximum horizontal zoom factor shared across Sampler and Clip & Takes editors.
const double kSamplerMaxWaveformZoom = 32.0;

class SamplerChopStudioPanel extends StatefulWidget {
  const SamplerChopStudioPanel({
    required this.controller,
    this.zoomFactor = 1.0,
    this.onZoomChanged,
    this.showTransients = true,
    this.showTitleText = true,
    super.key,
  });

  final TonaStudioController controller;
  final double zoomFactor;
  final ValueChanged<double>? onZoomChanged;
  final bool showTransients;
  final bool showTitleText;

  /// Detects transient slice markers from the audio waveform envelope [peaks]
  /// within `[startRatio, endRatio]` using half-wave rectified energy-flux onset
  /// detection ($O[k] = \max(0, p[k]^2 - p[k-1]^2) + 0.35 \max(0, |p[k]| - |p[k-1]|)$),
  /// adaptive thresholding ($\mu_O + (1 - \text{sensitivity}) \cdot 2 \sigma_O$),
  /// and non-maximum suppression peak picking.
  static List<double> detectSampleTransients({
    required List<double> peaks,
    required int sliceCount,
    required double sensitivity,
    double startRatio = 0.0,
    double endRatio = 1.0,
  }) => _detectSampleTransientsImpl(
    peaks: peaks,
    sliceCount: sliceCount,
    sensitivity: sensitivity,
    startRatio: startRatio,
    endRatio: endRatio,
  );

  static int resolveTappedSliceIndex({
    required double normX,
    required SampleChopLens chop,
    required List<double> sliceMarkers,
    required bool showTransients,
  }) {
    final maxIdx = math.max(0, chop.sliceCount - 1);
    if (showTransients && sliceMarkers.isNotEmpty) {
      if (normX < sliceMarkers.first) return 0;
      int matched = 0;
      for (int i = 0; i < sliceMarkers.length; i++) {
        if (normX >= sliceMarkers[i]) {
          matched = i;
        }
      }
      return matched.clamp(0, maxIdx);
    }
    final winWidth = (chop.endRatio - chop.startRatio).clamp(0.05, 1.0);
    final relX = ((normX - chop.startRatio) / winWidth).clamp(0.0, 0.9999);
    return (relX * chop.sliceCount).floor().clamp(0, maxIdx);
  }

  /// Snaps [rawRatio] to the nearest PCM zero-crossing (or rectified valley), bypassed when [bypassSnap] (`Shift`) is true (`M41.9`).
  static double snapRatioToNearestZeroCrossing({
    required double rawRatio,
    required List<double> samples,
    double searchWindowRatio = 0.025,
    double minRatio = 0.0,
    double maxRatio = 1.0,
    bool bypassSnap = false,
  }) => chop_widgets.snapRatioToNearestZeroCrossing(
    rawRatio: rawRatio,
    samples: samples,
    searchWindowRatio: searchWindowRatio,
    minRatio: minRatio,
    maxRatio: maxRatio,
    bypassSnap: bypassSnap,
  );

  @override
  State<SamplerChopStudioPanel> createState() => _SamplerChopStudioPanelState();
}

class _SamplerChopStudioPanelState extends State<SamplerChopStudioPanel> {
  String _searchQuery = '';
  String _selectedCategory = 'All';
  int _selectedBrushSlice = 0;
  bool _showDiskCatalog = false;
  bool _reverseAuditionMode = false;
  double _transientSensitivity = 0.65;
  double _loopStartRatio = 0.0;
  double _loopEndRatio = 1.0;
  double _fadeInRatio = 0.0;
  double _fadeOutRatio = 0.0;
  List<double> _sliceMarkers = <double>[];
  List<double>? _cachedMinMaxSourcePeaks;
  List<WaveformMinMaxPeak> _cachedMinMaxPeaks = const <WaveformMinMaxPeak>[];
  String _cachedDefaultMarkersKey = '';
  List<double>? _cachedDefaultMarkersSourcePeaks;
  List<double> _cachedDefaultSliceMarkers = const <double>[];
  String _lastSyncedBoundsKey = '';
  int? _draggingMarkerIndex;
  double _rawDragRatio = 0.0;
  _TrimDragTarget _activeTrimDrag = _TrimDragTarget.none;
  final ScrollController _waveformScrollController = ScrollController();
  double _localZoomFactor = 1.0;
  double _lastWaveformViewportWidth = 320.0;
  bool _pendingCursorAnchoredZoom = false;

  @override
  void initState() {
    super.initState();
    _localZoomFactor = widget.zoomFactor.clamp(
      kSamplerMinWaveformZoom,
      kSamplerMaxWaveformZoom,
    );
  }

  @override
  void didUpdateWidget(covariant SamplerChopStudioPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((widget.zoomFactor - oldWidget.zoomFactor).abs() > 1e-4) {
      if (widget.onZoomChanged == null) {
        _localZoomFactor = widget.zoomFactor.clamp(
          kSamplerMinWaveformZoom,
          kSamplerMaxWaveformZoom,
        );
      } else if (!_pendingCursorAnchoredZoom) {
        _anchorWaveformScrollForZoomChange(
          oldZoom: oldWidget.zoomFactor,
          newZoom: widget.zoomFactor,
          cursorPixelX: _lastWaveformViewportWidth * 0.5,
          viewportWidth: _lastWaveformViewportWidth,
        );
      }
      _pendingCursorAnchoredZoom = false;
    }
  }

  @override
  void dispose() {
    _waveformScrollController.dispose();
    super.dispose();
  }

  static const List<String> _categories = <String>[
    'All',
    'Breaks',
    'Vocals',
    'Bass',
    'Synth Chops',
    'Chords',
    'Uploaded',
  ];

  static const List<double> _stepPitchCycle = <double>[
    0.0,
    3.0,
    7.0,
    12.0,
    -5.0,
    -2.0,
  ];

  void _updatePanelState(VoidCallback fn) => setState(fn);

  StudioThemeData _effectiveSamplerTheme(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    final scopeMgrTheme = scope?.themeManager?.theme;
    final scoped = scope?.theme;
    final mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scoped != null &&
                scoped.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scoped != null &&
        (scoped.mode == StudioThemeMode.abletonLight ||
            scoped.background.computeLuminance() > 0.45 ||
            scoped.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scoped;
    }
    return mgrTheme;
  }

  List<StudioSampleCatalogEntry> _filteredSamples() {
    final all = widget.controller.allAvailableSamples;
    return all
        .where((StudioSampleCatalogEntry entry) {
          if (_selectedCategory != 'All' &&
              entry.category != _selectedCategory) {
            return false;
          }
          if (_searchQuery.isEmpty) return true;
          final q = _searchQuery.toLowerCase();
          return entry.title.toLowerCase().contains(q) ||
              entry.fileName.toLowerCase().contains(q) ||
              entry.category.toLowerCase().contains(q) ||
              entry.description.toLowerCase().contains(q);
        })
        .toList(growable: false);
  }

  static final SampleChopLens _defaultPreviewChop = SampleChopLens(
    sampleIndex: 0,
    instrumentId: '',
    samplePath: 'drum_break_120bpm.wav',
    sliceCount: 16,
    startRatio: 0.0,
    endRatio: 1.0,
    pitchSemitones: 0.0,
    cutoffHz: 5200.0,
    resonanceQ: 0.35,
    sectionName: 'intro',
    steps: List<SampleChopStep>.generate(16, (int i) {
      return SampleChopStep(
        stepIndex: i,
        sliceIndex: i,
        repeatCount: (i == 4 || i == 12) ? 2 : 1,
        isReversed: i == 15,
        velocity: 0.90,
      );
    }, growable: false),
    waveformPeaks: const <double>[],
  );

  void _syncChopBoundsIfNeeded(SampleChopLens chop) {
    if (_activeTrimDrag != _TrimDragTarget.none) return;
    final key =
        '${chop.instrumentId}|${chop.samplePath}|${chop.startRatio}|${chop.endRatio}|${chop.fadeInRatio}|${chop.fadeOutRatio}|${chop.sliceCount}';
    if (_lastSyncedBoundsKey != key) {
      _lastSyncedBoundsKey = key;
      _loopStartRatio = chop.startRatio;
      _loopEndRatio = chop.endRatio;
      _fadeInRatio = chop.fadeInRatio;
      _fadeOutRatio = chop.fadeOutRatio;
      final persisted = widget.controller.customSliceMarkersForTrack(
        chop.instrumentId,
      );
      final targetCount = chop.sliceCount.clamp(1, 64);
      _sliceMarkers =
          (persisted != null && persisted.length == targetCount)
              ? List<double>.from(persisted)
              : <double>[];
      if (_selectedBrushSlice >= chop.sliceCount) {
        _selectedBrushSlice = math.max(0, chop.sliceCount - 1);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) => _buildChopStudioContent(context),
    );
  }

  Widget _buildChopStudioContent(BuildContext context) {
    final chops = widget.controller.sampleChops;
    final activeChop = widget.controller.activeSampleChop;
    final effectiveChop = activeChop ?? _defaultPreviewChop;
    _syncChopBoundsIfNeeded(effectiveChop);
    final studioTheme = _effectiveSamplerTheme(context);
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    final unloadedSamplerId = _resolveSelectedUnloadedSamplerTrackId(chops);

    return StudioThemeScope(
      theme: studioTheme,
      themeManager: scopedThemeMgr ?? widget.controller.themeManager,
      child: Container(
        key: const Key('sampler_chop_studio_panel'),
        color: studioTheme.background,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            SamplerStudioTopToolbar(
              controller: widget.controller,
              chops: chops,
              activeChop: activeChop,
              showDiskCatalog: _showDiskCatalog,
              showTitleText: widget.showTitleText,
              onToggleDiskCatalog:
                  () => setState(() => _showDiskCatalog = !_showDiskCatalog),
            ),
            Divider(height: 0.8, thickness: 0.8, color: studioTheme.divider),
            Expanded(
              child:
                  (unloadedSamplerId != null && !_showDiskCatalog)
                      ? _buildUnloadedSamplerEmptyState(
                        trackId: unloadedSamplerId,
                        studioTheme: studioTheme,
                      )
                      : LayoutBuilder(
                        builder: (
                          BuildContext context,
                          BoxConstraints constraints,
                        ) {
                          final isMobileWidth =
                              MediaQuery.sizeOf(context).width < 480.0;
                          final isShortTray = constraints.maxHeight < 250.0;
                          final isWideShortTray =
                              isShortTray && constraints.maxWidth >= 680.0;
                          final isCompactLayout =
                              constraints.maxHeight < 420.0 ||
                              (_showDiskCatalog &&
                                  constraints.maxHeight < 560.0) ||
                              isMobileWidth;
                          final gap =
                              isShortTray
                                  ? 2.0
                                  : (isCompactLayout ? 5.0 : 10.0);
                          return SingleChildScrollView(
                            padding: EdgeInsets.fromLTRB(
                              isCompactLayout ? 8.0 : 10.0,
                              isShortTray
                                  ? 1.5
                                  : (isCompactLayout ? 4.0 : 10.0),
                              isCompactLayout ? 8.0 : 10.0,
                              isShortTray
                                  ? 10.0
                                  : (isCompactLayout ? 10.0 : 14.0),
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: <Widget>[
                                if (_showDiskCatalog &&
                                    !isShortTray) ...<Widget>[
                                  SamplerDiskBrowserCard(
                                    controller: widget.controller,
                                    activeChop: activeChop,
                                    categories: _categories,
                                    selectedCategory: _selectedCategory,
                                    filteredSamples: _filteredSamples(),
                                    onSearchChanged:
                                        (String v) =>
                                            setState(() => _searchQuery = v),
                                    onCategorySelected:
                                        (String cat) => setState(
                                          () => _selectedCategory = cat,
                                        ),
                                  ),
                                  SizedBox(height: gap),
                                ],
                                if (isWideShortTray)
                                  ConstrainedBox(
                                    constraints: BoxConstraints(
                                      minHeight: math.max(
                                        0.0,
                                        constraints.maxHeight - 4.0,
                                      ),
                                    ),
                                    child: Row(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: <Widget>[
                                        Expanded(
                                          flex: 6,
                                          child: Column(
                                            crossAxisAlignment:
                                                CrossAxisAlignment.stretch,
                                            children: <Widget>[
                                              _buildWaveformAndSliceView(
                                                effectiveChop,
                                                compact: isCompactLayout,
                                                shortTray: true,
                                              ),
                                              SizedBox(height: gap),
                                              _buildTrimAndFilterControls(
                                                effectiveChop,
                                                shortTray: true,
                                              ),
                                            ],
                                          ),
                                        ),
                                        const SizedBox(width: 8.0),
                                        Expanded(
                                          flex: 5,
                                          child: _buildSlicePadsGrid(
                                            effectiveChop,
                                            compact: isCompactLayout,
                                          ),
                                        ),
                                      ],
                                    ),
                                  )
                                else ...<Widget>[
                                  _buildWaveformAndSliceView(
                                    effectiveChop,
                                    compact: isCompactLayout,
                                    shortTray: isShortTray,
                                  ),
                                  SizedBox(height: gap),
                                  _buildTrimAndFilterControls(
                                    effectiveChop,
                                    shortTray: isShortTray,
                                  ),
                                  SizedBox(height: gap),
                                  _buildSlicePadsGrid(
                                    effectiveChop,
                                    compact: isCompactLayout,
                                  ),
                                ],
                                if (_showDiskCatalog &&
                                    isShortTray) ...<Widget>[
                                  SizedBox(height: gap),
                                  SamplerDiskBrowserCard(
                                    controller: widget.controller,
                                    activeChop: activeChop,
                                    categories: _categories,
                                    selectedCategory: _selectedCategory,
                                    filteredSamples: _filteredSamples(),
                                    onSearchChanged:
                                        (String v) =>
                                            setState(() => _searchQuery = v),
                                    onCategorySelected:
                                        (String cat) => setState(
                                          () => _selectedCategory = cat,
                                        ),
                                  ),
                                ],
                                SizedBox(height: isShortTray ? 12.0 : gap),
                                _buildStepChopperSequencer(
                                  effectiveChop,
                                  compact: isCompactLayout,
                                ),
                                if (!_showDiskCatalog &&
                                    !isMobileWidth &&
                                    activeChop == null) ...<Widget>[
                                  SizedBox(height: gap),
                                  SamplerDiskBrowserCard(
                                    controller: widget.controller,
                                    activeChop: activeChop,
                                    categories: _categories,
                                    selectedCategory: _selectedCategory,
                                    filteredSamples: _filteredSamples(),
                                    onSearchChanged:
                                        (String v) =>
                                            setState(() => _searchQuery = v),
                                    onCategorySelected:
                                        (String cat) => setState(
                                          () => _selectedCategory = cat,
                                        ),
                                  ),
                                ],
                              ],
                            ),
                          );
                        },
                      ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildWaveformAndSliceView(
    SampleChopLens chop, {
    bool compact = false,
    bool shortTray = false,
  }) {
    final waveformH = shortTray ? 34.0 : (compact ? 52.0 : 110.0);
    final controllerPeaks = widget.controller.getWaveformPeaksForSample(
      chop.samplePath,
    );
    final peaks =
        controllerPeaks.isNotEmpty ? controllerPeaks : chop.waveformPeaks;
    final effectiveMarkers = _effectiveSliceMarkers(chop);
    if (!identical(_cachedMinMaxSourcePeaks, peaks)) {
      _cachedMinMaxSourcePeaks = peaks;
      _cachedMinMaxPeaks = List<WaveformMinMaxPeak>.unmodifiable(
        List<WaveformMinMaxPeak>.generate(
          peaks.length,
          (int i) => WaveformMinMaxPeak(
            min: -peaks[i].clamp(0.0, 1.0),
            max: peaks[i].clamp(0.0, 1.0),
            rms: peaks[i].clamp(0.0, 1.0) * 0.707,
          ),
          growable: false,
        ),
      );
    }
    final minMaxPeaks = _cachedMinMaxPeaks;
    final studioTheme = _effectiveSamplerTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

    void resetTransientSensitivity() {
      _transientSensitivity = 0.65;
      final computed = _computeDefaultSliceMarkers(chop);
      setState(() => _sliceMarkers = computed);
      widget.controller.setCustomSliceMarkersForTrack(
        chop.instrumentId,
        computed,
      );
    }

    final List<Widget> waveformHeaderItems = <Widget>[
      GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          widget.controller.clearCustomSliceMarkersForTrack(chop.instrumentId);
          setState(() {
            _loopStartRatio = 0.0;
            _loopEndRatio = 1.0;
            _fadeInRatio = 0.0;
            _fadeOutRatio = 0.0;
            _sliceMarkers = <double>[];
          });
          widget.controller.updateActiveSampleParameters(
            startRatio: 0.0,
            endRatio: 1.0,
            fadeInRatio: 0.0,
            fadeOutRatio: 0.0,
          );
        },
        child: Container(
          key: const Key('sampler_waveform_sample_badge'),
          height: 24.0,
          constraints: BoxConstraints(maxWidth: shortTray ? 88.0 : 240.0),
          padding: EdgeInsets.symmetric(horizontal: shortTray ? 4.0 : 6.0),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              (shortTray || compact || MediaQuery.sizeOf(context).width < 480.0)
                  ? chop.samplePath.split('/').last
                  : '${chop.samplePath} (${(chop.startRatio * 100).round()}%–${(chop.endRatio * 100).round()}%)',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w700,
                color: activeCyan,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ),
      const SizedBox(width: 4.0),
      Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          for (final count in const <int>[4, 8, 16, 32])
            Padding(
              padding: const EdgeInsets.only(right: 3.0),
              child: TonaZeroLatencyTap.ink(
                gestureKey: Key('sampler_slice_count_btn_$count'),
                onTap: () {
                  widget.controller.clearCustomSliceMarkersForTrack(
                    chop.instrumentId,
                  );
                  setState(() {
                    _sliceMarkers = <double>[];
                    if (_selectedBrushSlice >= count) {
                      _selectedBrushSlice = count - 1;
                    }
                  });
                  widget.controller.updateActiveSampleParameters(
                    sliceCount: count,
                  );
                },
                onDoubleTap: () {
                  widget.controller.clearCustomSliceMarkersForTrack(
                    chop.instrumentId,
                  );
                  setState(() {
                    _sliceMarkers = <double>[];
                    if (_selectedBrushSlice >= 16) {
                      _selectedBrushSlice = 15;
                    }
                  });
                  widget.controller.updateActiveSampleParameters(
                    sliceCount: 16,
                  );
                },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('sampler_slice_count_badge_$count'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  decoration: BoxDecoration(
                    color:
                        chop.sliceCount == count
                            ? studioTheme.card
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border:
                        chop.sliceCount == count
                            ? Border.all(color: activeCyan, width: 0.8)
                            : null,
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      (shortTray || MediaQuery.sizeOf(context).width < 480.0)
                          ? '$count sl'
                          : '$count slices',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight:
                            chop.sliceCount == count
                                ? FontWeight.w700
                                : FontWeight.w400,
                        color:
                            chop.sliceCount == count
                                ? activeCyan
                                : studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
      if (MediaQuery.sizeOf(context).width >= 480.0) ...<Widget>[
        if (!shortTray) ...<Widget>[
          const SizedBox(width: 2.0),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: resetTransientSensitivity,
                child: Container(
                  key: const Key('sampler_transient_label_badge'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Transient',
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
              ),
              const SizedBox(width: 3.0),
              SizedBox(
                width: 48.0,
                height: 18.0,
                child: SliderTheme(
                  data: SliderTheme.of(context).copyWith(
                    trackHeight: 2.0,
                    thumbShape: const RoundSliderThumbShape(
                      enabledThumbRadius: 4.0,
                    ),
                    overlayShape: SliderComponentShape.noOverlay,
                  ),
                  child: Slider(
                    key: const Key('sampler_transient_threshold_slider'),
                    value: _transientSensitivity,
                    min: 0.0,
                    max: 1.0,
                    activeColor: activeCyan,
                    inactiveColor: studioTheme.divider,
                    onChanged: (double val) {
                      _transientSensitivity = val;
                      final computed = _computeDefaultSliceMarkers(chop);
                      setState(() => _sliceMarkers = computed);
                      widget.controller.setCustomSliceMarkersForTrack(
                        chop.instrumentId,
                        computed,
                        persist: false,
                      );
                      widget.controller.setHoverInfo(
                        'Transient threshold: ${(val * 100).round()}%',
                      );
                    },
                    onChangeEnd: (double val) {
                      _transientSensitivity = val;
                      final computed = _computeDefaultSliceMarkers(chop);
                      setState(() => _sliceMarkers = computed);
                      widget.controller.setCustomSliceMarkersForTrack(
                        chop.instrumentId,
                        computed,
                        persist: true,
                      );
                    },
                  ),
                ),
              ),
              const SizedBox(width: 3.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: resetTransientSensitivity,
                child: SizedBox(
                  width: 34.0,
                  height: 18.0,
                  child: Container(
                    key: const Key('sampler_transient_sensitivity_badge'),
                    alignment: Alignment.centerRight,
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Text(
                      '${(_transientSensitivity * 100).round()}%',
                      key: const Key('sampler_transient_sensitivity_value'),
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color:
                            _transientSensitivity <= 0.005
                                ? studioTheme.secondaryText
                                : activeCyan,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ],
        const SizedBox(width: 4.0),
        InkWell(
          key: const Key('sampler_slice_to_drum_pattern_btn'),
          onTap:
              () => widget.controller.sliceSampleToDrumPattern(
                sampleVar: chop.instrumentId,
                sliceCount:
                    effectiveMarkers.isNotEmpty
                        ? effectiveMarkers.length
                        : chop.sliceCount,
              ),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('sampler_slice_to_drums_btn'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.grid,
                    size: 12.0,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 4.0),
                  Text(
                    shortTray ? 'To Drums' : 'Slice to Drum Pattern',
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
                ],
              ),
            ),
          ),
        ),
        const SizedBox(width: 4.0),
        InkWell(
          key: const Key('sampler_slice_to_drum_rack_btn'),
          onTap:
              () => widget.controller.sliceSampleToDrumRack(
                sampleVar: chop.instrumentId,
                sliceCount:
                    effectiveMarkers.isNotEmpty
                        ? effectiveMarkers.length
                        : chop.sliceCount,
                customMarkers:
                    _sliceMarkers.isNotEmpty ? _sliceMarkers : const <double>[],
              ),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('sampler_slice_to_midi_btn'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.drum,
                    size: 12.0,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 4.0),
                  Text(
                    shortTray ? 'To Rack' : 'Slice to DrumRack',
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
                ],
              ),
            ),
          ),
        ),
      ],
    ];
    return Container(
      key: const Key('sampler_waveform_card'),
      padding: EdgeInsets.symmetric(
        horizontal: compact ? 8.0 : 10.0,
        vertical: shortTray ? 1.5 : (compact ? 3.0 : 6.0),
      ),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (shortTray)
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  for (
                    int i = 0;
                    i < waveformHeaderItems.length;
                    i++
                  ) ...<Widget>[
                    if (i > 0) const SizedBox(width: 4.0),
                    waveformHeaderItems[i],
                  ],
                ],
              ),
            )
          else
            Wrap(
              spacing: 4.0,
              runSpacing: 3.0,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: waveformHeaderItems,
            ),
          SizedBox(height: shortTray ? 2.0 : 4.0),
          SizedBox(
            height: waveformH,
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints constraints) {
                final viewportW = math.max(1.0, constraints.maxWidth);
                _lastWaveformViewportWidth = viewportW;
                final zoom = _effectiveWaveformZoom;
                final canvasW = math.max(1.0, viewportW * zoom);
                final canvasConstraints = BoxConstraints.tightFor(
                  width: canvasW,
                  height: waveformH,
                );
                final canvasGesture = GestureDetector(
                  key: const Key('sampler_waveform_canvas'),
                  onTapDown: (TapDownDetails details) {
                    if (canvasW <= 0) return;
                    final normX = (details.localPosition.dx / canvasW).clamp(
                      0.0,
                      0.9999,
                    );
                    final sliceIdx =
                        SamplerChopStudioPanel.resolveTappedSliceIndex(
                          normX: normX,
                          chop: chop,
                          sliceMarkers: effectiveMarkers,
                          showTransients: widget.showTransients,
                        );
                    setState(() => _selectedBrushSlice = sliceIdx);
                    widget.controller.auditionSampleChopSlice(
                      chop,
                      sliceIdx,
                      reverse: _reverseAuditionMode,
                    );
                  },
                  onHorizontalDragStart:
                      (DragStartDetails details) => _onWaveformDragStart(
                        details,
                        canvasConstraints,
                        chop,
                      ),
                  onHorizontalDragUpdate:
                      (DragUpdateDetails details) => _onWaveformDragUpdate(
                        details,
                        canvasConstraints,
                        chop,
                      ),
                  onHorizontalDragEnd: (_) => _onWaveformDragEnd(chop),
                  child: RepaintBoundary(
                    child: ValueListenableBuilder<RuntimeTelemetryFrame>(
                      valueListenable: widget.controller.telemetryNotifier,
                      builder: (
                        BuildContext context,
                        RuntimeTelemetryFrame tele,
                        _,
                      ) {
                        final liveBeat = math.max(
                          tele.currentBeat,
                          widget.controller.telemetry.currentBeat,
                        );
                        final advancing =
                            widget.controller.isPlaying || liveBeat > 0.0;
                        final rawStepPos = liveBeat * 4.0;
                        final stepLen =
                            chop.steps.isEmpty ? 16 : chop.steps.length;
                        final currentStep = rawStepPos.floor() % stepLen;
                        final subStepProgress =
                            (rawStepPos - rawStepPos.floor()).clamp(0.0, 1.0);
                        final activeStepObj =
                            (currentStep >= 0 &&
                                    currentStep < chop.steps.length)
                                ? chop.steps[currentStep]
                                : null;
                        final playingSliceIdx =
                            (advancing &&
                                    activeStepObj != null &&
                                    !activeStepObj.isRest)
                                ? activeStepObj.sliceIndex
                                : null;
                        final playingReversed =
                            advancing && (activeStepObj?.isReversed ?? false);
                        return CustomPaint(
                          size: Size(canvasW, waveformH),
                          painter: SamplerWaveformSlicePainter(
                            peaks: peaks,
                            minMaxPeaks: minMaxPeaks,
                            sliceCount: chop.sliceCount,
                            startRatio: chop.startRatio,
                            endRatio: chop.endRatio,
                            loopStartRatio: _loopStartRatio,
                            loopEndRatio: _loopEndRatio,
                            fadeInRatio: _fadeInRatio,
                            fadeOutRatio: _fadeOutRatio,
                            sliceMarkers:
                                widget.showTransients
                                    ? effectiveMarkers
                                    : const <double>[],
                            selectedSlice: _selectedBrushSlice,
                            playingSlice: playingSliceIdx,
                            playingSliceReversed: playingReversed,
                            playingSubSliceProgress: subStepProgress,
                            backgroundColor: studioTheme.surface,
                          ),
                        );
                      },
                    ),
                  ),
                );
                final canvasStack = Stack(
                  clipBehavior: Clip.none,
                  children: <Widget>[
                    canvasGesture,
                    if (widget.showTransients)
                      for (int i = 1; i < effectiveMarkers.length; i++)
                        Positioned(
                          left: (effectiveMarkers[i] * canvasW - 8.0).clamp(
                            0.0,
                            math.max(0.0, canvasW - 16.0),
                          ),
                          top: 0.0,
                          bottom: 0.0,
                          width: 16.0,
                          child: GestureDetector(
                            key: Key('slice_marker_$i'),
                            behavior: HitTestBehavior.translucent,
                            onHorizontalDragStart: (_) {
                              if (_sliceMarkers.length !=
                                  chop.sliceCount.clamp(1, 64)) {
                                _sliceMarkers = List<double>.from(
                                  effectiveMarkers,
                                );
                              }
                              _activeTrimDrag = _TrimDragTarget.sliceMarker;
                              _draggingMarkerIndex = i;
                              _rawDragRatio =
                                  i < _sliceMarkers.length
                                      ? _sliceMarkers[i]
                                      : effectiveMarkers[i];
                            },
                            onHorizontalDragUpdate: (DragUpdateDetails d) {
                              if (canvasW <= 0) return;
                              const double minSliceGap = 0.015;
                              final updated = List<double>.from(
                                _sliceMarkers.length == effectiveMarkers.length
                                    ? _sliceMarkers
                                    : effectiveMarkers,
                              );
                              if (i >= updated.length) return;
                              _rawDragRatio += d.delta.dx / canvasW;
                              final minBound =
                                  i <= 0
                                      ? chop.startRatio
                                      : (updated[i - 1] + minSliceGap);
                              final maxBound =
                                  i >= updated.length - 1
                                      ? (chop.endRatio - minSliceGap)
                                      : (updated[i + 1] - minSliceGap);
                              final snapSamples = widget.controller
                                  .getDecodedPcmOrPeaksForSample(
                                    chop.samplePath,
                                    fallbackPeaks: peaks,
                                  );
                              updated[i] =
                                  SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
                                    rawRatio: _rawDragRatio,
                                    samples: snapSamples,
                                    minRatio: minBound,
                                    maxRatio: math.max(minBound, maxBound),
                                    bypassSnap:
                                        HardwareKeyboard
                                            .instance
                                            .isShiftPressed,
                                  );
                              setState(() {
                                _sliceMarkers = updated;
                                _selectedBrushSlice = i.clamp(
                                  0,
                                  chop.sliceCount - 1,
                                );
                              });
                              widget.controller.setCustomSliceMarkersForTrack(
                                chop.instrumentId,
                                updated,
                                persist: false,
                              );
                            },
                            onHorizontalDragEnd:
                                (_) => _onWaveformDragEnd(chop),
                            child: const SizedBox.expand(),
                          ),
                        ),
                  ],
                );
                return _buildZoomableWaveformViewport(
                  canvasStack: canvasStack,
                  zoom: zoom,
                  viewportWidth: viewportW,
                  canvasWidth: canvasW,
                  waveformHeight: waveformH,
                  trackColor: studioTheme.interactiveSurface,
                  thumbColor: activeCyan,
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
