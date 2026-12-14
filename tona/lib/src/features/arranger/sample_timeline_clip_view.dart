import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart' hide AutomationCurveShape;
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_preferences_models.dart' show TextFocusPolicy;
import '../preferences/theme_manager.dart';
import 'sample_timeline_painters.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'sample_timeline_painters.dart';
export '../studio/timeline_comp_and_warp_extension.dart';

part 'sample_timeline_clip_controls_part.dart';

/// Unwarped source beat (`sampleFrame / 22050.0`) for a [TimelineWarpMarker].
extension TimelineWarpMarkerSourceBeatExt on TimelineWarpMarker {
  double get sourceBeat => sampleFrame / 22050.0;
}

/// Interactive timeline waveform clip view with 4-level RGB spectral mipmaps,
/// multi-take comping lanes, Razor/Slip/Shuffle clip surgery, adaptive/triplet grid,
/// foldable Bézier automation sub-lanes, and 16-Macro parallel racks (`Tracks AH.1, AH.2, AL.2`).
class SampleTimelineClipView extends StatefulWidget {
  const SampleTimelineClipView({
    super.key,
    required this.clip,
    required this.pixelsPerBeat,
    required this.height,
    required this.isSelected,
    required this.isRazorToolActive,
    required this.onClipMoved,
    required this.onClipTrimmed,
    required this.onClipSplit,
    required this.onWarpMarkerMoved,
    required this.onSelectClip,
    this.controller,
    this.initialShowTakeLanes = false,
    this.initialShowAutomationLane = false,
    this.initialShowMacroRack = false,
    this.initialTripletGrid = false,
    this.onClipSlipped,
    this.onClipShuffled,
    this.onClipGainChanged,
    this.onClipFadesChanged,
    this.onTakeCompPromoted,
  });

  final TimelineAudioClipData clip;
  final double pixelsPerBeat;
  final double height;
  final bool isSelected;
  final bool isRazorToolActive;
  final void Function(double newStartBeat) onClipMoved;
  final void Function(double newStartBeat, double newLengthBeats) onClipTrimmed;
  final void Function(double splitBeat) onClipSplit;
  final void Function(String markerId, double newTimelineBeat)
  onWarpMarkerMoved;
  final VoidCallback onSelectClip;
  final TonaStudioController? controller;
  final bool initialShowTakeLanes;
  final bool initialShowAutomationLane;
  final bool initialShowMacroRack;
  final bool initialTripletGrid;
  final void Function(int newSampleOffsetFrames)? onClipSlipped;
  final void Function(double newStartBeat)? onClipShuffled;
  final void Function(double newGainDb)? onClipGainChanged;
  final void Function(double fadeInBeats, double fadeOutBeats)?
  onClipFadesChanged;
  final void Function(ActiveCompSegment compSegment)? onTakeCompPromoted;

  /// Computes hierarchical adaptive or triplet grid spacing so adjacent lines stay in `[16.0, 96.0]` px (`Track AH.2`).
  static AdaptiveGridSpec computeAdaptiveGridSpacing({
    required double pixelsPerBeat,
    bool tripletMode = false,
  }) {
    final safePpb = pixelsPerBeat.clamp(1.0, 8192.0);
    if (tripletMode) {
      const tripletCandidates = <(double, String)>[
        (32.0 / 3.0, '2 Bars T'),
        (16.0 / 3.0, '1 Bar T'),
        (8.0 / 3.0, '1/2T'),
        (4.0 / 3.0, '1/3T'),
        (2.0 / 3.0, '1/6T'),
        (1.0 / 3.0, '1/12T'),
        (1.0 / 6.0, '1/24T'),
        (1.0 / 12.0, '1/48T'),
        (1.0 / 24.0, '1/96T'),
        (1.0 / 48.0, '1/192T'),
      ];
      for (final (step, label) in tripletCandidates) {
        final px = step * safePpb;
        if (px >= 16.0 && px <= 96.0) {
          return AdaptiveGridSpec(
            beatStep: step,
            pixelSpacing: px,
            subdivisionLabel: label,
            isTriplet: true,
          );
        }
      }
      final fallbackStep = (48.0 / safePpb);
      return AdaptiveGridSpec(
        beatStep: fallbackStep,
        pixelSpacing: 48.0,
        subdivisionLabel: '1/12T',
        isTriplet: true,
      );
    }

    const binaryCandidates = <(double, String)>[
      (32.0, '8 Bars'),
      (16.0, '4 Bars'),
      (8.0, '2 Bars'),
      (4.0, '1 Bar'),
      (2.0, '1/2'),
      (1.0, '1/4'),
      (0.5, '1/8'),
      (0.25, '1/16'),
      (0.125, '1/32'),
      (0.0625, '1/64'),
      (0.03125, '1/128'),
      (0.015625, '1/256'),
    ];
    for (final (step, label) in binaryCandidates) {
      final px = step * safePpb;
      if (px >= 16.0 && px <= 96.0) {
        return AdaptiveGridSpec(
          beatStep: step,
          pixelSpacing: px,
          subdivisionLabel: label,
          isTriplet: false,
        );
      }
    }
    final fallbackStep = (48.0 / safePpb);
    return AdaptiveGridSpec(
      beatStep: fallbackStep,
      pixelSpacing: 48.0,
      subdivisionLabel: '1/16',
      isTriplet: false,
    );
  }

  /// Snaps `rawBeat` within `snapRadiusPx` (`8.0 px`) to the active grid unless `altBypassSnap` is true (`Track AH.2`).
  static ({double snappedBeat, bool didSnap}) snapBeatToGrid({
    required double rawBeat,
    required double pixelsPerBeat,
    required double gridStepBeats,
    bool altBypassSnap = false,
    double snapRadiusPx = 8.0,
  }) {
    if (altBypassSnap || gridStepBeats <= 0.0) {
      return (snappedBeat: math.max(0.0, rawBeat), didSnap: false);
    }
    final nearestGridBeat =
        (rawBeat / gridStepBeats).roundToDouble() * gridStepBeats;
    final distancePx = (rawBeat - nearestGridBeat).abs() * pixelsPerBeat;
    if (distancePx <= snapRadiusPx) {
      return (snappedBeat: math.max(0.0, nearestGridBeat), didSnap: true);
    }
    return (snappedBeat: math.max(0.0, rawBeat), didSnap: false);
  }

  /// Computes `4 ms` equal-power crossfade weights ($w_{\text{out}}^2 + w_{\text{in}}^2 = 1.0$) (`Track AH.1`).
  static ({double weightOut, double weightIn})
  computeEqualPowerCrossfadeWeights(double normalizedPos) {
    final t = normalizedPos.clamp(0.0, 1.0);
    final angle = t * (math.pi * 0.5);
    return (weightOut: math.cos(angle), weightIn: math.sin(angle));
  }

  /// Computes the `100 ms` cosine touch-automation release return value (`Track AL.2`).
  static double computeTouchReleaseRampValue({
    required double releasedValue,
    required double baselineValue,
    required double elapsedMs,
    double releaseWindowMs = 100.0,
  }) {
    if (releaseWindowMs <= 0.0 || elapsedMs >= releaseWindowMs) {
      return baselineValue;
    }
    if (elapsedMs <= 0.0) {
      return releasedValue;
    }
    final phase = (elapsedMs / releaseWindowMs).clamp(0.0, 1.0);
    final smoothWeight = 0.5 * (1.0 - math.cos(math.pi * phase));
    return releasedValue + (baselineValue - releasedValue) * smoothWeight;
  }

  /// Splits `clip` at `splitBeat` into two contiguous clips with a `2.0 ms` crossfade (`Track AH.2`).
  static (TimelineAudioClipData, TimelineAudioClipData) splitClipAtBeat(
    TimelineAudioClipData clip,
    double splitBeat,
  ) {
    final safeLen = math.max(0.001, clip.lengthBeats);
    final edgeMargin = math.min(0.25, safeLen * 0.5);
    final minSplit = clip.startBeat + edgeMargin;
    final maxSplit = math.max(minSplit, clip.startBeat + safeLen - edgeMargin);
    final clampedSplit = splitBeat.clamp(minSplit, maxSplit);
    final leftLen = clampedSplit - clip.startBeat;
    final rightLen = (clip.startBeat + safeLen) - clampedSplit;
    final ratio = (leftLen / safeLen).clamp(0.0, 1.0);
    final frameDelta = (clip.sampleLengthFrames * ratio).round();

    final leftClip = clip.copyWith(
      clipId: '${clip.clipId}_L',
      lengthBeats: leftLen,
      sampleLengthFrames: frameDelta,
      crossfadeMs: 2.0,
    );
    final rightClip = clip.copyWith(
      clipId: '${clip.clipId}_R',
      startBeat: clampedSplit,
      lengthBeats: rightLen,
      sampleOffsetFrames: clip.sampleOffsetFrames + frameDelta,
      sampleLengthFrames: clip.sampleLengthFrames - frameDelta,
      crossfadeMs: 2.0,
    );
    return (leftClip, rightClip);
  }

  /// Slips `clip`'s internal sample offset while keeping timeline `startBeat` and `lengthBeats` locked (`Track AH.2`).
  static TimelineAudioClipData slipClipOffset(
    TimelineAudioClipData clip,
    int deltaSampleFrames,
  ) {
    final nextOffset = math.max(0, clip.sampleOffsetFrames + deltaSampleFrames);
    return clip.copyWith(sampleOffsetFrames: nextOffset);
  }

  /// Swaps two adjacent clips contiguously in Shuffle mode (`⌘+Drag`) (`Track AH.2`).
  static (TimelineAudioClipData, TimelineAudioClipData) shuffleSwapClips(
    TimelineAudioClipData first,
    TimelineAudioClipData second,
  ) {
    final anchorBeat = math.min(first.startBeat, second.startBeat);
    final movedSecond = second.copyWith(startBeat: anchorBeat);
    final movedFirst = first.copyWith(
      startBeat: anchorBeat + second.lengthBeats,
    );
    return (movedSecond, movedFirst);
  }

  @override
  State<SampleTimelineClipView> createState() => _SampleTimelineClipViewState();
}

class _SampleTimelineClipViewState extends State<SampleTimelineClipView> {
  void _refreshClipViewState(VoidCallback fn) => setState(fn);
  void _onThemeChanged() {
    if (mounted) setState(() {});
  }

  StudioThemeData get _studioTheme {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? scopeTheme = scope?.theme;
    final StudioThemeData? ctrlMgrTheme = widget.controller?.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scopeTheme != null &&
                scopeTheme.background.computeLuminance() <= 0.45 &&
                (ctrlMgrTheme == null ||
                    ctrlMgrTheme.background.computeLuminance() <= 0.45)))) {
      return scopeMgrTheme;
    }
    if (scopeTheme != null &&
        (scopeTheme.mode == StudioThemeMode.abletonLight ||
            scopeTheme.background.computeLuminance() > 0.45 ||
            (ctrlMgrTheme != null && scopeTheme.mode != ctrlMgrTheme.mode)) &&
        (ctrlMgrTheme == null ||
            ctrlMgrTheme.background.computeLuminance() <= 0.45)) {
      return scopeTheme;
    }
    if (ctrlMgrTheme != null &&
        (ctrlMgrTheme.mode == StudioThemeMode.abletonLight ||
            ctrlMgrTheme.background.computeLuminance() > 0.45) &&
        (scopeTheme == null ||
            scopeTheme.background.computeLuminance() <= 0.45)) {
      return ctrlMgrTheme;
    }
    return scopeTheme ??
        scopeMgrTheme ??
        ctrlMgrTheme ??
        StudioThemeData.nordicObsidian;
  }

  late bool _showTakeLanes = widget.initialShowTakeLanes;
  late bool _showAutomationLane = widget.initialShowAutomationLane;
  late bool _showMacroRack = widget.initialShowMacroRack;
  late bool _tripletGrid = widget.initialTripletGrid;
  bool _showSnapGuide = false;
  double _snapGuideX = 0.0;
  late double _localGainDb = widget.clip.gainDb;
  late double _localFadeInBeats = widget.clip.fadeInBeats;
  late double _localFadeOutBeats = widget.clip.fadeOutBeats;
  late int _localOffsetFrames = widget.clip.sampleOffsetFrames;
  AutomationRecordMode _automationMode = AutomationRecordMode.touch;
  MacroRackRoutingMode _macroRackMode = MacroRackRoutingMode.parallelSum;
  double _macro1Normalized = 0.5;
  double? _touchParameterHzOverride;
  List<AutomationBreakpoint>? _committedTouchBreakpoints;
  final Map<String, Timer> _pillDoubleTapTimers = <String, Timer>{};

  double get _baselineParameterHz =>
      widget.controller
          ?.cutoffLensForTrack(widget.clip.trackId)
          ?.frequencyHzValue ??
      widget.controller?.activeTrackFilterCutoffHz ??
      1000.0;

  double get _touchParameterHz =>
      _touchParameterHzOverride ??
      (_baselineParameterHz * (20.0 / 7.0)).roundToDouble();

  double get _peakTouchParameterHz =>
      (_baselineParameterHz * (40.0 / 7.0)).roundToDouble();

  List<AutomationBreakpoint> get _breakpoints {
    final override = _committedTouchBreakpoints;
    if (override != null && override.isNotEmpty) return override;
    final ctrlPts = widget.controller?.committedAutomationPointsFor(
      '${widget.clip.trackId}.cutoff',
    );
    if (ctrlPts != null && ctrlPts.isNotEmpty) {
      return <AutomationBreakpoint>[
        for (final pt in ctrlPts)
          AutomationBreakpoint(
            beat: pt.beat,
            value: pt.value,
            unit: 'hz',
            shape: AutomationCurveShape.sCurve,
          ),
      ];
    }
    final base = _baselineParameterHz;
    final peak = _peakTouchParameterHz;
    final clipEnd = math.max(1.0, widget.clip.lengthBeats);
    return <AutomationBreakpoint>[
      AutomationBreakpoint(
        beat: 0.0,
        value: base,
        unit: 'hz',
        shape: AutomationCurveShape.linear,
      ),
      AutomationBreakpoint(
        beat: clipEnd * 0.5,
        value: peak,
        unit: 'hz',
        shape: AutomationCurveShape.exp,
      ),
      AutomationBreakpoint(
        beat: clipEnd,
        value: base,
        unit: 'hz',
        shape: AutomationCurveShape.sCurve,
      ),
    ];
  }

  static double _parseExprHzOrScalar(String expr, double fallback) {
    final clean = expr.trim().toLowerCase();
    if (clean.endsWith('khz')) {
      final raw = double.tryParse(clean.substring(0, clean.length - 3).trim());
      return raw != null ? raw * StudioParamBounds.hzPerKhz : fallback;
    }
    if (clean.endsWith('hz')) {
      return double.tryParse(clean.substring(0, clean.length - 2).trim()) ??
          fallback;
    }
    return double.tryParse(clean) ?? fallback;
  }

  List<MacroTargetMapping> get _activeMacroMappings {
    final macros = widget.controller?.deviceChain.userMacros;
    if (macros != null && macros.isNotEmpty) {
      final first = macros.first;
      final mapped = <MacroTargetMapping>[];
      for (final m in first.mappings) {
        final lo = _parseExprHzOrScalar(m.minExpr, 0.0);
        final hi = _parseExprHzOrScalar(m.maxExpr, 1.0);
        mapped.add(
          MacroTargetMapping(
            macroIndex: 1,
            macroLabel: first.name,
            targetParam: m.target,
            minVal: math.min(lo, hi),
            maxVal: math.max(lo, hi),
            unit: m.minExpr.toLowerCase().contains('hz') ? 'Hz' : '',
            inverted: lo > hi,
          ),
        );
      }
      if (mapped.isNotEmpty) return mapped;
    }
    final base = _baselineParameterHz;
    return <MacroTargetMapping>[
      MacroTargetMapping(
        macroIndex: 1,
        macroLabel: 'Macro 1',
        targetParam: 'cutoff',
        minVal: math.max(20.0, base * 0.5),
        maxVal: math.min(20000.0, base * 12.0),
        unit: 'Hz',
        inverted: false,
      ),
      const MacroTargetMapping(
        macroIndex: 1,
        macroLabel: 'Macro 1',
        targetParam: 'reverb.mix',
        minVal: 0.08,
        maxVal: 0.65,
        unit: '',
        inverted: true,
      ),
    ];
  }

  @override
  void initState() {
    super.initState();
    widget.controller?.themeManager.addListener(_onThemeChanged);
  }

  @override
  void didUpdateWidget(covariant SampleTimelineClipView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller?.themeManager != widget.controller?.themeManager) {
      oldWidget.controller?.themeManager.removeListener(_onThemeChanged);
      widget.controller?.themeManager.addListener(_onThemeChanged);
    }
    if (oldWidget.initialShowTakeLanes != widget.initialShowTakeLanes) {
      _showTakeLanes = widget.initialShowTakeLanes;
    }
    if (oldWidget.initialShowAutomationLane !=
        widget.initialShowAutomationLane) {
      _showAutomationLane = widget.initialShowAutomationLane;
    }
    if (oldWidget.initialShowMacroRack != widget.initialShowMacroRack) {
      _showMacroRack = widget.initialShowMacroRack;
    }
    if (oldWidget.initialTripletGrid != widget.initialTripletGrid) {
      _tripletGrid = widget.initialTripletGrid;
    }
    if (oldWidget.clip.gainDb != widget.clip.gainDb) {
      _localGainDb = widget.clip.gainDb;
    }
    if (oldWidget.clip.fadeInBeats != widget.clip.fadeInBeats) {
      _localFadeInBeats = widget.clip.fadeInBeats;
    }
    if (oldWidget.clip.fadeOutBeats != widget.clip.fadeOutBeats) {
      _localFadeOutBeats = widget.clip.fadeOutBeats;
    }
    if (oldWidget.clip.sampleOffsetFrames != widget.clip.sampleOffsetFrames) {
      _localOffsetFrames = widget.clip.sampleOffsetFrames;
    }
  }

  @override
  void dispose() {
    for (final timer in _pillDoubleTapTimers.values) {
      timer.cancel();
    }
    _pillDoubleTapTimers.clear();
    widget.controller?.themeManager.removeListener(_onThemeChanged);
    super.dispose();
  }

  void _promoteTakeToComp(CompTakeLane take) {
    final seg = ActiveCompSegment(
      takeId: take.takeId,
      startBeat: take.startBeat,
      endBeat: take.startBeat + take.lengthBeats,
      sampleOffsetBeats: take.sampleOffsetBeats,
      crossfadeMs: 4.0,
    );
    widget.onTakeCompPromoted?.call(seg);
    widget.controller?.promoteTakeSliceToComp(
      trackId: widget.clip.trackId,
      takeId: take.takeId,
      startBeat: seg.startBeat,
      durationBeats: seg.durationBeats,
      offsetBeats: seg.sampleOffsetBeats,
      crossfadeMs: seg.crossfadeMs,
    );
  }

  void _triggerTouchAutomationRelease() {
    if (_automationMode == AutomationRecordMode.touch) {
      final base = _baselineParameterHz;
      final peak = _peakTouchParameterHz;
      final midBeat = math.max(1.0, widget.clip.lengthBeats) * 0.5;
      final returned = SampleTimelineClipView.computeTouchReleaseRampValue(
        releasedValue: _touchParameterHz,
        baselineValue: base,
        elapsedMs: 100.0,
      );
      setState(() {
        _touchParameterHzOverride = returned;
        _committedTouchBreakpoints = <AutomationBreakpoint>[
          AutomationBreakpoint(
            beat: 0.0,
            value: base,
            unit: 'hz',
            shape: AutomationCurveShape.linear,
          ),
          AutomationBreakpoint(
            beat: midBeat,
            value: peak,
            unit: 'hz',
            shape: AutomationCurveShape.exp,
          ),
          AutomationBreakpoint(
            beat: midBeat + 0.2,
            value: returned,
            unit: 'hz',
            shape: AutomationCurveShape.sCurve,
          ),
        ];
      });
      widget.controller?.commitTouchAutomationEnvelope(
        targetId: widget.clip.trackId,
        paramName: 'cutoff',
        breakpoints: _breakpoints,
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final clip = widget.clip;
    final safeLen = math.max(0.001, clip.lengthBeats);
    final clipWidth = math.max(48.0, clip.lengthBeats * widget.pixelsPerBeat);
    final mipmapLevel = WaveformMipmapLevel.forPixelsPerBeat(
      widget.pixelsPerBeat,
    );
    final pyramid = clip.resolvedPyramid;
    final leftBuckets = pyramid.leftForLevel(mipmapLevel);
    final rightBuckets = pyramid.rightForLevel(mipmapLevel);
    final gridSpec = SampleTimelineClipView.computeAdaptiveGridSpacing(
      pixelsPerBeat: widget.pixelsPerBeat,
      tripletMode: _tripletGrid,
    );

    final extraTakeHeight =
        _showTakeLanes && clip.takeLanes.isNotEmpty
            ? ((clip.takeLanes.length + 1) * 22.0)
            : 0.0;
    final extraAutoHeight = _showAutomationLane ? 54.0 : 0.0;
    final extraMacroHeight = _showMacroRack ? 48.0 : 0.0;
    final totalHeight =
        widget.height + extraTakeHeight + extraAutoHeight + extraMacroHeight;
    final StudioThemeManager? scopedThemeMgr =
        StudioThemeScope.maybeOf(context)?.themeManager;

    return Positioned(
      left: clip.startBeat * widget.pixelsPerBeat,
      width: clipWidth,
      height: totalHeight,
      child: ListenableBuilder(
        listenable: Listenable.merge(<Listenable?>[
          scopedThemeMgr,
          widget.controller?.themeManager,
        ]),
        builder: (BuildContext _, Widget? _) {
          final effectiveClipColor =
              (_isLightMode && clip.color.computeLuminance() > 0.35)
                  ? Color.lerp(clip.color, const Color(0xFF0F172A), 0.42)!
                  : clip.color;
          return StudioThemeScope(
            theme: _studioTheme,
            themeManager: scopedThemeMgr ?? widget.controller?.themeManager,
            child: Focus(
              onKeyEvent: (FocusNode _, KeyEvent event) {
                if (event is KeyDownEvent &&
                    event.logicalKey == LogicalKeyboardKey.keyA) {
                  if (HardwareKeyboard.instance.isControlPressed ||
                      HardwareKeyboard.instance.isMetaPressed ||
                      HardwareKeyboard.instance.isAltPressed ||
                      TextFocusPolicy.isTextInputFocused()) {
                    return KeyEventResult.ignored;
                  }
                  setState(() => _showAutomationLane = !_showAutomationLane);
                  return KeyEventResult.handled;
                }
                return KeyEventResult.ignored;
              },
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  SizedBox(
                    height: widget.height,
                    child: GestureDetector(
                      onTap: () {
                        if (widget.isRazorToolActive) {
                          final splitBeat =
                              clip.startBeat + clip.lengthBeats / 2.0;
                          widget.onClipSplit(splitBeat);
                          widget.controller?.splitTimelineClipAtBeat(
                            clip: clip,
                            splitBeat: splitBeat,
                          );
                          return;
                        }
                        final cardTapKey = '__clip_card_${clip.clipId}__';
                        final activeTimer = _pillDoubleTapTimers[cardTapKey];
                        if (activeTimer?.isActive ?? false) {
                          activeTimer?.cancel();
                          _pillDoubleTapTimers.remove(cardTapKey);
                          _resetClipAllEdits(clip);
                          return;
                        }
                        _pillDoubleTapTimers[cardTapKey] = Timer(
                          const Duration(milliseconds: 85),
                          () {},
                        );
                        widget.onSelectClip();
                      },
                      onHorizontalDragUpdate:
                          widget.isRazorToolActive
                              ? null
                              : (DragUpdateDetails details) {
                                final isAlt =
                                    HardwareKeyboard.instance.isAltPressed;
                                final isMeta =
                                    HardwareKeyboard.instance.isMetaPressed ||
                                    HardwareKeyboard.instance.isControlPressed;
                                final deltaBeats =
                                    details.delta.dx / widget.pixelsPerBeat;
                                if (isAlt) {
                                  // Slip Edit (⌥+Drag): shift sampleOffsetFrames, lock startBeat
                                  final deltaFrames =
                                      (deltaBeats * 22050.0).round();
                                  setState(() {
                                    _localOffsetFrames = math.max(
                                      0,
                                      _localOffsetFrames + deltaFrames,
                                    );
                                  });
                                  widget.onClipSlipped?.call(
                                    _localOffsetFrames,
                                  );
                                  widget.controller?.slipTimelineClipOffset(
                                    clip: clip,
                                    newSampleOffsetFrames: _localOffsetFrames,
                                  );
                                  return;
                                }
                                final rawStart = math.max(
                                  0.0,
                                  clip.startBeat + deltaBeats,
                                );
                                final snapRes =
                                    SampleTimelineClipView.snapBeatToGrid(
                                      rawBeat: rawStart,
                                      pixelsPerBeat: widget.pixelsPerBeat,
                                      gridStepBeats: gridSpec.beatStep,
                                      altBypassSnap: isAlt,
                                    );
                                setState(() {
                                  _showSnapGuide = snapRes.didSnap;
                                  _snapGuideX =
                                      (snapRes.snappedBeat - clip.startBeat)
                                          .abs() *
                                      widget.pixelsPerBeat;
                                });
                                if (isMeta) {
                                  widget.onClipShuffled?.call(
                                    snapRes.snappedBeat,
                                  );
                                }
                                widget.onClipMoved(snapRes.snappedBeat);
                              },
                      onHorizontalDragEnd: (_) {
                        if (_showSnapGuide) {
                          setState(() => _showSnapGuide = false);
                        }
                      },
                      child: Container(
                        key: Key('sample_timeline_clip_card_${clip.clipId}'),
                        decoration: BoxDecoration(
                          color:
                              clip.isMuted
                                  ? _studioTheme.interactiveSurface.withValues(
                                    alpha: 0.55,
                                  )
                                  : _studioTheme.surface,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color:
                                widget.isSelected
                                    ? _activeCyan
                                    : (clip.isMuted
                                        ? _studioTheme.divider
                                        : effectiveClipColor),
                            width: 0.8,
                          ),
                        ),
                        child: Stack(
                          children: <Widget>[
                            Positioned.fill(
                              top: 18,
                              bottom: 12,
                              child: CustomPaint(
                                key: Key(
                                  'clip_rgb_waveform_paint_${clip.clipId}',
                                ),
                                painter: RgbSpectralWaveformPainter(
                                  leftBuckets: leftBuckets,
                                  rightBuckets: rightBuckets,
                                  isStereo: clip.isStereo,
                                  isMuted: clip.isMuted,
                                  gainDb: _localGainDb,
                                  fadeInRatio: (_localFadeInBeats / safeLen)
                                      .clamp(0.0, 0.45),
                                  fadeOutRatio: (_localFadeOutBeats / safeLen)
                                      .clamp(0.0, 0.45),
                                  gridPixelSpacing: gridSpec.pixelSpacing,
                                  showMagneticSnapGuide: _showSnapGuide,
                                  isReversed: clip.isReversed,
                                  snapGuideX: _snapGuideX,
                                  gridColor: _studioTheme.divider,
                                  dividerColor: _studioTheme.divider,
                                  accentCyan: _activeCyan,
                                  mutedColor: _studioTheme.mutedText,
                                  isLightMode: _isLightMode,
                                ),
                              ),
                            ),
                            _buildClipHeader(clip, mipmapLevel, gridSpec),
                            ..._buildWarpMarkerWidgets(clip, clipWidth),
                            _buildTrimAndFadeHandles(clip),
                          ],
                        ),
                      ),
                    ),
                  ),
                  if (_showTakeLanes) _buildTakeCompingLanes(clip),
                  if (_showAutomationLane)
                    _buildFoldableAutomationSubLane(clip),
                  if (_showMacroRack) _buildMacroParallelRackStrip(clip),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Widget _buildClipHeaderPill({
    Key? key,
    Key? containerKey,
    required String label,
    required Color textColor,
    required Color borderColor,
    Color? bgColor,
    VoidCallback? onTap,
    VoidCallback? onDoubleTap,
    bool isInteractive = false,
  }) {
    final resolvedBgColor = bgColor ?? _studioTheme.interactiveSurface;
    final isStatic = onTap == null && onDoubleTap == null && !isInteractive;
    final pill = Container(
      key: (onTap == null && onDoubleTap == null) ? key : containerKey,
      height: 18.0,
      padding: const EdgeInsets.symmetric(horizontal: 5.5),
      decoration:
          isStatic
              ? BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              )
              : BoxDecoration(
                color: resolvedBgColor,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: borderColor, width: 0.8),
              ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          label,
          style: TextStyle(
            fontSize: 10.0,
            fontFamily: AppConstants.monoFontFamily,
            fontWeight: FontWeight.w700,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: textColor,
          ),
        ),
      ),
    );
    if (onTap == null && onDoubleTap == null) return pill;
    if (onTap != null && onDoubleTap != null) {
      final pillId =
          (key ?? containerKey ?? ValueKey<String>(label)).toString();
      return InkWell(
        key: key,
        borderRadius: BorderRadius.circular(5.0),
        onTap: () {
          final activeTimer = _pillDoubleTapTimers[pillId];
          if (activeTimer?.isActive ?? false) {
            activeTimer?.cancel();
            _pillDoubleTapTimers.remove(pillId);
            onDoubleTap();
            return;
          }
          _pillDoubleTapTimers[pillId] = Timer(
            const Duration(milliseconds: 85),
            () {},
          );
          onTap();
        },
        child: pill,
      );
    }
    return TonaZeroLatencyTap.ink(
      gestureKey: key,
      borderRadius: BorderRadius.circular(5.0),
      onTap: onTap,
      onDoubleTap: onDoubleTap,
      child: pill,
    );
  }
}
