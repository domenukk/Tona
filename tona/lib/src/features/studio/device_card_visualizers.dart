import 'dart:math' as math;

import 'package:collection/collection.dart';
import 'package:flutter/gestures.dart'
    show PointerScrollEvent, PointerSignalEvent;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_collab_models.dart';
import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/view_models/device_chain_view_model.dart';
import '../preferences/theme_manager.dart';
import 'hardware_device_rack_strip.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'device_card_visualizer_painters.dart';
export 'package:tona/src/core/widgets/tona_tin_reel.dart';

/// Resolves the accent color for any DSP module or device type.
Color accentForDeviceType(String deviceType, [String? category]) {
  final n = deviceType.toLowerCase(), c = (category ?? '').toLowerCase();
  if (isTapeReelDeviceType(n)) return TonaReelPalette.yellowfinGold;
  if (isSamplerDeviceType(n)) return const Color(0xFF26C6DA);
  if (_containsCsv(n, 'saw,poly,synth,wave,fm,osc') || c == 'synth')
    return AppConstants.accentAmber;
  if (isEqDeviceType(n)) return const Color(0xFF66BB6A);
  if (isFilterDeviceType(n) || c == 'filter') return AppConstants.accentCyan;
  if (isReverbDeviceType(n)) return AppConstants.accentLavender;
  if (_containsCsv(n, 'delay,echo,tap')) return AppConstants.accentTeal;
  if (_containsCsv(n, 'chorus,flange,phas,tremolo') || c == 'modulator')
    return AppConstants.accentRose;
  if (isDynamicsDeviceType(n) || c == 'dynamics' || c == 'mastering')
    return const Color(0xFFFFCA28);
  if (_containsCsv(n, 'drum,kick,snare,hat') || c == 'drum')
    return const Color(0xFFE57373);
  return AppConstants.accentCyan;
}

bool isSamplerDeviceType(String t) =>
    !isTapeReelDeviceType(t) &&
    _containsCsv(
      t.toLowerCase(),
      'sample,audioclip,audio_clip,granular,looper,warp,comping',
    );
bool _containsCsv(String n, String csv) => csv.split(',').any(n.contains);
bool isEqDeviceType(String t) {
  final n = t.toLowerCase();
  return n == 'eq' ||
      n.endsWith('eq') ||
      _containsCsv(
        n,
        '_eq,parametriceq,graphiceq,channeleq,shelfeq,belleq,dynamiceq,dynamic_eq,linearphaseeq,linear_phase_eq,djeq,dj_eq,tilteq,spectralbalancer',
      );
}

bool isFilterDeviceType(String t) => _containsCsv(
  t.toLowerCase().replaceAll('_', '').replaceAll('-', ''),
  'lpf,hpf,bpf,filter,ladder,zdf,svf,comb,formant,highpass,lowpass,bandpass,bandstop,notch,eq',
);
bool isSynthDeviceType(String t) {
  final n = t.toLowerCase();
  return !isSamplerDeviceType(n) &&
      _containsCsv(
        n,
        'saw,sine,pulse,triangle,sub,poly,synth,wave,fm,osc,additive,modal,karplus,nitro,noise,drum,kick,snare,hihat,clap',
      );
}

bool isDynamicsDeviceType(String t) => _containsCsv(
  t.toLowerCase(),
  'compress,limit,gate,transient,demask,deesser,de_esser,maximizer',
);
bool isKeyedDynamicsDeviceType(String t) {
  final n = t.toLowerCase();
  return !n.contains('multiband') &&
      _containsCsv(n, 'compress,gate,demask,dynamiceq,dynamic_eq');
}

bool isReverbDeviceType(String t) => _containsCsv(
  t.toLowerCase(),
  'reverb,space,room,shimmer,spring,convolution',
);
bool isVectorscopeDeviceType(String t) {
  final n = t.toLowerCase();
  return n == 'ms' ||
      _containsCsv(
        n,
        'stereo,imager,widen,midside,mid_side,monomaker,mono_maker,autopan,auto_pan,panner,spatial,ambisonic,atmos,wfs,vectorscope,goniometer,phasescope,visualizer',
      );
}

bool isCombSpringResonatorDeviceType(String t) =>
    _containsCsv(t.toLowerCase(), 'comb,flange,formant,modal,karplus,resonat');
bool isChorusModulatorDeviceType(String t) => _containsCsv(
  t.toLowerCase(),
  'lfo,phas,chorus,tremolo,clock,divider,vibrato',
);
bool isGravityBounceExciterDeviceType(String t) => _containsCsv(
  t.toLowerCase(),
  'drum,kick,snare,hihat,hat_c,hat_o,clap,tom,rim,cymbal,conga,bongo,cowbell,punch',
);
bool isPolygonArpSequencerDeviceType(String t) => _containsCsv(
  t.toLowerCase(),
  'arp,chord,euclid,stepseq,step_seq,markov,turing',
);
bool isFxDeviceType(String t) {
  final n = t.toLowerCase();
  return !isSynthDeviceType(n) &&
      !isSamplerDeviceType(n) &&
      !isFilterDeviceType(n);
}

/// Interactive real-time DSP mini-visualizer embedded inside each hardware device rack card.
class DeviceCardMiniVisualizer extends StatefulWidget {
  const DeviceCardMiniVisualizer({
    required this.trackId,
    required this.trackName,
    required this.device,
    required this.accentColor,
    required this.controller,
    required this.resolveParamValue,
    required this.onParamChanged,
    this.compact = false,
    this.isFrozen = false,
    super.key,
  });

  final TrackId trackId;
  final String trackName;
  final DeviceCardData device;
  final Color accentColor;
  final TonaStudioController controller;
  final double Function(DeviceCardParam param) resolveParamValue;
  final void Function(ParamId paramId, double newValue) onParamChanged;
  final bool compact;
  final bool isFrozen;

  @override
  State<DeviceCardMiniVisualizer> createState() =>
      _DeviceCardMiniVisualizerState();
}

/// Parametric EQ filter shapes rendered by [ParametricEqMiniPainter] (`M40.5`).
enum EqBandShape {
  hpf('HPF', 'HP', 'hpf'),
  lowShelf('Low Shelf', 'LS', 'low_shelf'),
  bell('Bell', 'BL', 'bell'),
  notch('Notch', 'NT', 'notch'),
  highShelf('High Shelf', 'HS', 'high_shelf'),
  lpf('LPF', 'LP', 'lpf');

  const EqBandShape(this.label, this.shortLabel, this.wireSlug);
  final String label;
  final String shortLabel;
  final String wireSlug;

  EqBandShape get next =>
      EqBandShape.values[(index + 1) % EqBandShape.values.length];

  static EqBandShape fromWireTag(
    String raw, {
    EqBandShape fallback = EqBandShape.bell,
  }) {
    final norm =
        raw.trim().replaceFirst('#', '').replaceAll('-', '_').toLowerCase();
    return switch (norm) {
      'hpf' || 'low_cut' || 'lowcut' || 'hp' || '0' => EqBandShape.hpf,
      'low_shelf' || 'lowshelf' || 'ls' || '1' => EqBandShape.lowShelf,
      'bell' || 'peak' || 'peaking' || 'bl' || '2' => EqBandShape.bell,
      'notch' || 'band_stop' || 'bandstop' || 'nt' || '3' => EqBandShape.notch,
      'high_shelf' || 'highshelf' || 'hs' || '4' => EqBandShape.highShelf,
      'lpf' || 'high_cut' || 'highcut' || 'lp' || '5' => EqBandShape.lpf,
      _ => fallback,
    };
  }

  static EqBandShape defaultForBand(String rawBand) {
    final norm = rawBand.toLowerCase().trim();
    if (norm.contains('hpf') || norm.contains('lowcut')) return EqBandShape.hpf;
    if (norm.contains('lpf') || norm.contains('highcut'))
      return EqBandShape.lpf;
    if (norm.contains('notch') || norm.contains('bandstop')) {
      return EqBandShape.notch;
    }
    if (norm == 'low' || norm.contains('low_shelf')) {
      return EqBandShape.lowShelf;
    }
    if (norm == 'high' || norm.contains('high_shelf')) {
      return EqBandShape.highShelf;
    }
    return EqBandShape.bell;
  }

  /// Evaluates the exact analog-prototype magnitude contribution in `dB` at [freqHz]
  /// (`20 Hz..20 kHz`) for a single 2nd-order band tuned to [centerHz], [gainDb], and [q].
  static double responseDb({
    required EqBandShape shape,
    required double freqHz,
    required double centerHz,
    required double gainDb,
    required double q,
  }) {
    final f = freqHz.clamp(20.0, 20000.0);
    final fc = centerHz.clamp(20.0, 20000.0);
    final ratio = f / fc;
    final r2 = ratio * ratio;
    final safeQ = q.clamp(0.1, 12.0);
    switch (shape) {
      case EqBandShape.hpf:
        final denom = math.sqrt(math.pow(1.0 - r2, 2.0) + r2 / (safeQ * safeQ));
        final mag = (r2 / math.max(1e-6, denom)).clamp(1e-4, 16.0);
        return (20.0 * math.log(mag) / math.ln10).clamp(-30.0, 18.0);
      case EqBandShape.lpf:
        final denom = math.sqrt(math.pow(1.0 - r2, 2.0) + r2 / (safeQ * safeQ));
        final mag = (1.0 / math.max(1e-6, denom)).clamp(1e-4, 16.0);
        return (20.0 * math.log(mag) / math.ln10).clamp(-30.0, 18.0);
      case EqBandShape.lowShelf:
        final logDist = math.log(ratio) / math.ln2;
        final slope = (1.4 * safeQ).clamp(0.4, 4.0);
        final weight = 1.0 / (1.0 + math.exp(logDist * slope * 2.4));
        return gainDb * weight;
      case EqBandShape.highShelf:
        final logDist = math.log(ratio) / math.ln2;
        final slope = (1.4 * safeQ).clamp(0.4, 4.0);
        final weight = 1.0 / (1.0 + math.exp(-logDist * slope * 2.4));
        return gainDb * weight;
      case EqBandShape.notch:
        final bw = ratio - 1.0 / ratio;
        final numSq = bw * bw;
        final denSq = numSq + 1.0 / (safeQ * safeQ);
        final mag = math.sqrt(numSq / math.max(1e-9, denSq)).clamp(1e-3, 1.0);
        return (20.0 * math.log(mag) / math.ln10).clamp(-30.0, 0.0);
      case EqBandShape.bell:
        final bw = (ratio - 1.0 / ratio) * safeQ;
        final bellWeight = 1.0 / (1.0 + bw * bw);
        return gainDb * bellWeight;
    }
  }
}

/// Strictly scopes post-EQ RTA FFT spectrum bins to their owning track (`M40.5`).
///
/// Returns `const <double>[]` whenever [trackName] is NOT the monitored EQ track or
/// when real per-track `trackEqSpectrumBins` are unavailable — NEVER silently falls
/// back to the master mix spectrum.
List<double> resolveScopedTrackEqSpectrumBins({
  required String trackName,
  required String? selectedTrackId,
  required RuntimeTelemetryFrame live,
  required RuntimeTelemetryFrame fallback,
}) {
  final normOwner = trackName.trim().toLowerCase();
  final normSelected = (selectedTrackId ?? '').trim().toLowerCase();
  if (normOwner.isEmpty || normSelected.isEmpty || normOwner != normSelected) {
    return const <double>[];
  }
  if (live.trackEqSpectrumBins.isNotEmpty) return live.trackEqSpectrumBins;
  if (fallback.trackEqSpectrumBins.isNotEmpty) {
    return fallback.trackEqSpectrumBins;
  }
  return const <double>[];
}

class _DeviceCardMiniVisualizerState extends State<DeviceCardMiniVisualizer> {
  final Map<int, double> _dragValues = <int, double>{};
  double _reelScrubPhaseRad = 0.0;
  int? _activeEqBandIdx;
  Offset? _eqPointerDownLocal;
  TrackId get trackId => widget.trackId;
  String get trackName => widget.trackName;
  String get _effectiveTrackIdent =>
      trackName.isNotEmpty ? trackName : 'track_${trackId.value}';
  DeviceCardData get device => widget.device;
  Color get accentColor => widget.accentColor;
  TonaStudioController get controller => widget.controller;
  bool get compact => widget.compact;
  bool get isFrozen => widget.isFrozen;
  String get _liveTargetNode =>
      DeviceChainViewModel.resolveLiveDeviceNodeTarget(
        trackName.isNotEmpty ? trackName : 'track_${trackId.value}',
        device.slotIndex,
      );
  double resolveParamValue(DeviceCardParam param) =>
      _dragValues[param.id.value] ?? widget.resolveParamValue(param);
  void onParamChanged(ParamId paramId, double newValue) =>
      widget.onParamChanged(paramId, newValue);

  double get _visualizerWidth => compact ? 64.0 : 96.0;

  double _phaseForBeat(double beat) => isFrozen ? 0.0 : (beat * math.pi * 0.85);

  double _effectiveBeat() => math.max(
    controller.telemetryNotifier.value.currentBeat,
    controller.telemetry.currentBeat,
  );

  Listenable _vizListenable(BuildContext context) =>
      Listenable.merge(<Listenable?>[
        controller,
        controller.telemetryNotifier,
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]);

  static bool _isThemeLight(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  StudioThemeData _resolveStudioTheme(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    final scopeMgrTheme = scope?.themeManager?.theme;
    final scopeTheme = scope?.theme;
    final mgrTheme = controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (_isThemeLight(scopeMgrTheme) || scopeMgrTheme.mode != mgrTheme.mode) &&
        !_isThemeLight(mgrTheme)) {
      return scopeMgrTheme;
    }
    if (scopeTheme != null &&
        (_isThemeLight(scopeTheme) || scopeTheme.mode != mgrTheme.mode) &&
        !_isThemeLight(mgrTheme)) {
      return scopeTheme;
    }
    return scopeMgrTheme != null && _isThemeLight(scopeMgrTheme)
        ? scopeMgrTheme
        : mgrTheme;
  }

  bool _isLight(BuildContext context) =>
      _isThemeLight(_resolveStudioTheme(context));

  Color effectiveAccentColor(BuildContext context) =>
      (!isFrozen && _isLight(context) && accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color _readableAccent(BuildContext context) => effectiveAccentColor(context);

  BoxDecoration _buildVisualizerBoxDecoration(BuildContext context) {
    final studioTheme = _resolveStudioTheme(context);
    return BoxDecoration(
      color: isFrozen ? studioTheme.interactiveSurface : studioTheme.surface,
      borderRadius: BorderRadius.circular(5.0),
      border: Border.all(
        color: studioTheme.divider.withValues(alpha: isFrozen ? 0.24 : 0.38),
        width: 0.8,
      ),
    );
  }

  static double _dspVal(DeviceCardParam p, double v) =>
      p.unit.toLowerCase() == 'khz' ? v * StudioParamBounds.hzPerKhz : v;

  void _resetPair(DeviceCardParam? xParam, DeviceCardParam? yParam) {
    final targetNode = _liveTargetNode;
    for (final DeviceCardParam? p in <DeviceCardParam?>[xParam, yParam]) {
      if (p != null) {
        controller.setLiveNodeParameter(
          targetNode,
          p.name.toLowerCase(),
          _dspVal(p, p.defaultValue),
        );
        onParamChanged(p.id, p.defaultValue);
      }
    }
  }

  String _canonicalTargetForParam(DeviceCardParam p) {
    final targetNode =
        trackName.isNotEmpty ? trackName : 'track_${trackId.value}';
    final pName = p.name.toLowerCase();
    return device.slotIndex > 0
        ? '$targetNode.${device.deviceType.toLowerCase()}.$pName'
        : '$targetNode.$pName';
  }

  Widget _buildVizShell({
    required String kind,
    required DeviceCardParam? xParam,
    required DeviceCardParam? yParam,
    required Widget Function(BuildContext context) builder,
    bool logX = false,
    VoidCallback? onTap,
  }) {
    final w = _visualizerWidth;
    return TonaZeroLatencyTap(
      gestureKey: Key('device_visualizer_${kind}_${device.id.value}'),
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      onDoubleTap: () => _resetPair(xParam, yParam),
      onSecondaryTap: () {
        final targetParam = xParam ?? yParam;
        if (targetParam != null) {
          controller.showAutomationLaneForTarget(
            _canonicalTargetForParam(targetParam),
          );
        }
      },
      onPanUpdate: (details) {
        if (kind == 'tape_reel')
          _reelScrubPhaseRad +=
              details.delta.dx * 0.085 - details.delta.dy * 0.045;
        _scrubPair(details, w, 44.0, xParam, yParam, logX: logX);
      },
      onPanEnd: (_) {
        _reelScrubPhaseRad = 0.0;
        _commitScrubPair(xParam, yParam);
      },
      onPanCancel:
          () => setState(() {
            _reelScrubPhaseRad = 0.0;
            _dragValues.clear();
          }),
      child: Builder(
        builder:
            (BuildContext outerCtx) => ListenableBuilder(
              listenable: _vizListenable(outerCtx),
              builder:
                  (BuildContext context, _) => Container(
                    width: w,
                    margin: const EdgeInsets.symmetric(vertical: 2.0),
                    decoration: _buildVisualizerBoxDecoration(context),
                    child: builder(context),
                  ),
            ),
      ),
    );
  }

  DeviceCardParam? _findParam(List<String> substrings) {
    for (final sub in substrings) {
      final m = device.params.firstWhereOrNull(
        (p) => p.name.toLowerCase().contains(sub),
      );
      if (m != null) return m;
    }
    return null;
  }

  double _norm(DeviceCardParam? p, double fallback) {
    if (p == null) return fallback;
    return ((resolveParamValue(p) - p.min) / math.max(1e-6, p.max - p.min))
        .clamp(0.0, 1.0);
  }

  void _scrubPair(
    DragUpdateDetails details,
    double width,
    double height,
    DeviceCardParam? xParam,
    DeviceCardParam? yParam, {
    bool logX = false,
  }) {
    final targetNode = _liveTargetNode;
    if (xParam != null && width > 8.0) {
      final curX = resolveParamValue(xParam);
      final double nextX =
          (logX && xParam.min > 0.0 && xParam.max > xParam.min)
              ? math.exp(
                math.log(xParam.min) +
                    (((math.log(curX.clamp(xParam.min, xParam.max)) -
                                            math.log(xParam.min)) /
                                        (math.log(xParam.max) -
                                            math.log(xParam.min)))
                                    .clamp(0.0, 1.0) +
                                details.delta.dx / width)
                            .clamp(0.0, 1.0) *
                        (math.log(xParam.max) - math.log(xParam.min)),
              )
              : (curX +
                      (details.delta.dx / width) *
                          (xParam.max - xParam.min).abs())
                  .clamp(xParam.min, xParam.max);
      _dragValues[xParam.id.value] = nextX;
      final dspX = _dspVal(xParam, nextX);
      controller.setLiveNodeParameter(
        targetNode,
        xParam.name.toLowerCase(),
        dspX,
      );
      controller.recordLiveAutomationSample(
        _canonicalTargetForParam(xParam),
        dspX,
      );
    }
    if (yParam != null && height > 8.0) {
      final curY = resolveParamValue(yParam);
      final nextY = (curY -
              (details.delta.dy / height) * (yParam.max - yParam.min).abs())
          .clamp(yParam.min, yParam.max);
      _dragValues[yParam.id.value] = nextY;
      final dspY = _dspVal(yParam, nextY);
      controller.setLiveNodeParameter(
        targetNode,
        yParam.name.toLowerCase(),
        dspY,
      );
      controller.recordLiveAutomationSample(
        _canonicalTargetForParam(yParam),
        dspY,
      );
    }
    setState(() {});
  }

  void _commitScrubPair(DeviceCardParam? xParam, DeviceCardParam? yParam) {
    final xVal = xParam != null ? _dragValues.remove(xParam.id.value) : null;
    final yVal = yParam != null ? _dragValues.remove(yParam.id.value) : null;
    setState(() {});
    if (xParam != null && xVal != null) {
      onParamChanged(xParam.id, xVal);
      controller.commitLiveAutomationPass(
        targetPath: _canonicalTargetForParam(xParam),
      );
    }
    if (yParam != null && yVal != null) {
      onParamChanged(yParam.id, yVal);
      controller.commitLiveAutomationPass(
        targetPath: _canonicalTargetForParam(yParam),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final norm = device.deviceType.toLowerCase();
    if (isTapeReelDeviceType(norm)) return _buildTapeReelVisualizer();
    if (isSamplerDeviceType(norm)) {
      return _buildSamplerVisualizer();
    }
    if (isEqDeviceType(norm)) {
      return _buildEqVisualizer();
    }
    if (isCombSpringResonatorDeviceType(norm)) {
      return _buildCombSpringVisualizer();
    }
    if (isChorusModulatorDeviceType(norm)) {
      return _buildChorusModulationVisualizer();
    }
    if (isGravityBounceExciterDeviceType(norm)) {
      return _buildGravityBounceVisualizer();
    }
    if (isPolygonArpSequencerDeviceType(norm)) {
      return _buildPolygonArpVisualizer();
    }
    if (isFilterDeviceType(norm)) {
      return _buildFilterVisualizer();
    }
    if (isSynthDeviceType(norm)) {
      return _buildSynthVisualizer();
    }
    if (isDynamicsDeviceType(norm)) {
      return _buildDynamicsVisualizer();
    }
    if (isReverbDeviceType(norm)) {
      return _buildReverbVisualizer();
    }
    if (isVectorscopeDeviceType(norm)) {
      return _buildVectorscopeVisualizer();
    }
    return _buildFxVisualizer();
  }

  Widget _buildTapeReelVisualizer() {
    final driveP =
        _findParam(const <String>[
          'drive',
          'sat',
          'warmth',
          'speed',
          'mix',
          'feedback',
        ]) ??
        device.params.firstOrNull;
    final flutterP =
        _findParam(const <String>[
          'flutter',
          'wow',
          'depth',
          'age',
          'rate',
          'length',
        ]) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'tape_reel',
      xParam: driveP,
      yParam: flutterP,
      builder:
          (BuildContext context) => CustomPaint(
            painter: TonaRackReelVisualizerPainter(
              phaseRadians: computeTonaReelPhaseRadians(
                beat: _effectiveBeat(),
                isPlaying: controller.isPlaying,
                isFrozen: isFrozen,
                speedMultiplier: (controller.bpm / 120.0).clamp(0.4, 2.5),
                wowDepth: _norm(flutterP, 0.25),
                flutterDepth: _norm(flutterP, 0.30),
              ),
              scrubPhaseOffset: _reelScrubPhaseRad,
              isScrubbing: _dragValues.isNotEmpty || _reelScrubPhaseRad != 0.0,
              driveNorm: _norm(driveP, 0.45),
              flutterNorm: _norm(flutterP, 0.35),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildCombSpringVisualizer() {
    final freqParam =
        _findParam(const <String>['freq', 'cutoff', 'vowel', 'rate']) ??
        device.params.firstOrNull;
    final fbParam =
        _findParam(const <String>['feedback', 'res', 'depth', 'mix']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'spring',
      xParam: freqParam,
      yParam: fbParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: CombSpringResonatorPainter(
              freqNorm: _norm(freqParam, 0.48),
              feedbackNorm: _norm(fbParam, 0.56),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildChorusModulationVisualizer() {
    final rateParam =
        _findParam(const <String>['rate', 'speed', 'freq', 'div']) ??
        device.params.firstOrNull;
    final depthParam =
        _findParam(const <String>['depth', 'feedback', 'amount']) ??
        device.params.elementAtOrNull(1);
    final mixParam =
        _findParam(const <String>['mix', 'wet', 'width', 'spread']) ??
        device.params.elementAtOrNull(2);
    return _buildVizShell(
      kind: 'modulation',
      xParam: rateParam,
      yParam: depthParam ?? mixParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: StereoChorusModulationPainter(
              rateNorm: _norm(rateParam, 0.42),
              depthNorm: _norm(depthParam, 0.56),
              mixNorm: _norm(mixParam, 0.50),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildGravityBounceVisualizer() {
    final pitchParam =
        _findParam(const <String>['pitch', 'freq', 'tone', 'tune']) ??
        device.params.firstOrNull;
    final decayParam =
        _findParam(const <String>['decay', 'punch', 'sustain', 'gain']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'bounce',
      xParam: pitchParam,
      yParam: decayParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: GravityBounceExciterPainter(
              pitchNorm: _norm(pitchParam, 0.42),
              decayNorm: _norm(decayParam, 0.58),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildPolygonArpVisualizer() {
    final stepsParam =
        _findParam(const <String>['steps', 'pulses', 'rate', 'voices']) ??
        device.params.firstOrNull;
    final spreadParam =
        _findParam(const <String>['spread', 'octave', 'gate', 'mix']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'polygon_arp',
      xParam: stepsParam,
      yParam: spreadParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: PolygonKeyboardArpPainter(
              stepsNorm: _norm(stepsParam, 0.50),
              spreadNorm: _norm(spreadParam, 0.50),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildVectorscopeVisualizer() {
    final widthParam =
        _findParam(const <String>['width', 'stereo', 'spread', 'rate']) ??
        device.params.firstOrNull;
    final panParam =
        _findParam(const <String>['pan', 'balance', 'depth']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'vectorscope',
      xParam: widthParam,
      yParam: panParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final lSamples =
            tele.scopeSamplesL.isNotEmpty
                ? tele.scopeSamplesL
                : (tele.scopeSamples.isNotEmpty
                    ? tele.scopeSamples
                    : (controller.telemetry.scopeSamplesL.isNotEmpty
                        ? controller.telemetry.scopeSamplesL
                        : controller.telemetry.scopeSamples));
        final rSamples =
            tele.scopeSamplesR.isNotEmpty
                ? tele.scopeSamplesR
                : (tele.scopeSamples.isNotEmpty
                    ? tele.scopeSamples
                    : (controller.telemetry.scopeSamplesR.isNotEmpty
                        ? controller.telemetry.scopeSamplesR
                        : controller.telemetry.scopeSamples));
        return CustomPaint(
          painter: StereoVectorscopePainter(
            scopeSamplesL: lSamples,
            scopeSamplesR: rSamples,
            phaseCorrelation: tele.phaseCorrelation,
            primaryNorm: _norm(widthParam, 0.5),
            secondaryNorm: _norm(panParam, 0.5),
            accentColor: _readableAccent(context),
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildSamplerVisualizer() {
    final chop =
        controller.sampleChops.firstWhereOrNull(
          (c) => c.instrumentId == trackName,
        ) ??
        controller.activeSampleChop ??
        controller.sampleChops.firstOrNull;
    final samplePath = chop?.samplePath ?? 'amen_break_168bpm.wav';
    final controllerPeaks = controller.getWaveformPeaksForSample(
      samplePath,
      bucketCount: 48,
    );
    final peaks =
        (controllerPeaks.isEmpty &&
                chop != null &&
                chop.waveformPeaks.isNotEmpty)
            ? chop.waveformPeaks
            : controllerPeaks;
    final startParam = _findParam(const <String>['start', 'offset']);
    final endParam = _findParam(const <String>['end', 'length']);
    final slicesParam = _findParam(const <String>[
      'slices',
      'slice_count',
      'chops',
    ]);
    return _buildVizShell(
      kind: 'sampler',
      xParam: startParam ?? device.params.firstOrNull,
      yParam: endParam ?? device.params.elementAtOrNull(1),
      onTap: () {
        if (chop != null) {
          controller.detailEditor.selectSampleChop(chop.sampleIndex);
          controller.auditionSampleChopSlice(chop, 0);
        }
      },
      builder: (BuildContext context) {
        final isLightMode = _isLight(context);
        final sliceBadgeColor =
            (isLightMode && accentColor.computeLuminance() > 0.22)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.58)!
                : accentColor;
        final startNorm =
            startParam != null
                ? resolveParamValue(startParam).clamp(0.0, 0.95)
                : (chop?.startRatio ?? 0.0);
        final endNorm =
            endParam != null
                ? resolveParamValue(endParam).clamp(startNorm + 0.05, 1.0)
                : (chop?.endRatio ?? 1.0);
        final sliceCount =
            slicesParam != null
                ? resolveParamValue(slicesParam).round().clamp(1, 64)
                : (chop?.sliceCount ?? 8);
        final beat = _effectiveBeat();
        final activeSlice =
            (controller.isPlaying || beat > 0.0)
                ? ((beat * 4.0).floor() % math.max(1, sliceCount)).toInt()
                : -1;
        return Stack(
          children: <Widget>[
            CustomPaint(
              painter: SamplerMiniWaveformPainter(
                peaks: peaks,
                startNorm: startNorm,
                endNorm: endNorm,
                sliceCount: sliceCount,
                activeSlice: activeSlice,
                accentColor: sliceBadgeColor,
                isLightMode: isLightMode,
              ),
              child: const SizedBox.expand(),
            ),
            Positioned(
              right: 2.0,
              top: 2.0,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  if (slicesParam != null) _resetPair(slicesParam, null);
                  if (startParam != null || endParam != null) {
                    _resetPair(startParam, endParam);
                  }
                },
                child: Container(
                  key: Key(
                    'device_visualizer_sampler_slices_badge_${device.id.value}',
                  ),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      '${sliceCount}S',
                      style: TextStyle(
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFamily: AppConstants.monoFontFamily,
                        color: sliceBadgeColor,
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
        );
      },
    );
  }

  DeviceCardParam? _findExactEqParam(List<String> names) {
    for (final n in names) {
      final exact = device.params.firstWhereOrNull(
        (p) => p.name.toLowerCase() == n,
      );
      if (exact != null) return exact;
    }
    return _findParam(names);
  }

  List<
    ({
      String key,
      String qWire,
      String shapeWire,
      EqBandShape defaultShape,
      DeviceCardParam? freq,
      DeviceCardParam? gain,
      DeviceCardParam? q,
      DeviceCardParam? shapeP,
      double fHz,
      double gDb,
      double qVal,
      EqBandShape shape,
    })
  >
  _resolveEqBandSpecs() {
    final trackEq = controller.lens.eqLenses.firstWhereOrNull(
      (e) => e.trackId.toLowerCase() == trackName.toLowerCase(),
    );
    const defs = <
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defShape,
        double defF,
        double defQ,
        List<String> fNames,
        List<String> gNames,
        List<String> qNames,
        List<String> sNames,
      })
    >[
      (
        key: 'low',
        qWire: 'low_q',
        shapeWire: 'low_shape',
        defShape: EqBandShape.lowShelf,
        defF: 100.0,
        defQ: 0.707,
        fNames: <String>['low_freq'],
        gNames: <String>['low_gain', 'low'],
        qNames: <String>['low_q'],
        sNames: <String>['low_shape'],
      ),
      (
        key: 'mid1',
        qWire: 'peak1_q',
        shapeWire: 'peak1_shape',
        defShape: EqBandShape.bell,
        defF: 500.0,
        defQ: 1.0,
        fNames: <String>['peak1_freq', 'mid1_freq', 'mid_freq'],
        gNames: <String>['peak1_gain', 'mid1_gain', 'mid_gain', 'mid'],
        qNames: <String>['peak1_q', 'mid1_q', 'mid_q'],
        sNames: <String>['peak1_shape'],
      ),
      (
        key: 'mid2',
        qWire: 'peak2_q',
        shapeWire: 'peak2_shape',
        defShape: EqBandShape.bell,
        defF: 2500.0,
        defQ: 1.0,
        fNames: <String>['peak2_freq', 'mid2_freq'],
        gNames: <String>['peak2_gain', 'mid2_gain'],
        qNames: <String>['peak2_q', 'mid2_q'],
        sNames: <String>['peak2_shape'],
      ),
      (
        key: 'high',
        qWire: 'high_q',
        shapeWire: 'high_shape',
        defShape: EqBandShape.highShelf,
        defF: 8000.0,
        defQ: 0.707,
        fNames: <String>['high_freq'],
        gNames: <String>['high_gain', 'high'],
        qNames: <String>['high_q'],
        sNames: <String>['high_shape'],
      ),
    ];
    return <
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >[
      for (int i = 0; i < defs.length; i++)
        (() {
          final d = defs[i],
              lb =
                  (trackEq != null && i < trackEq.bands.length)
                      ? trackEq.bands[i]
                      : null;
          final fP = _findExactEqParam(d.fNames),
              gP = _findExactEqParam(d.gNames),
              qP = _findExactEqParam(d.qNames),
              sP = _findExactEqParam(d.sNames);
          final qDragKey = qP?.id.value ?? (-100 - i);
          final fHz =
              (fP != null && _dragValues.containsKey(fP.id.value))
                  ? _dragValues[fP.id.value]!
                  : ((lb != null && lb.freqSpan != null)
                      ? lb.freqHz
                      : (fP != null
                          ? resolveParamValue(fP)
                          : (lb?.freqHz ?? d.defF)));
          final gDb =
              (gP != null && _dragValues.containsKey(gP.id.value))
                  ? _dragValues[gP.id.value]!
                  : ((lb != null && lb.gainSpan != null)
                      ? lb.gainDb
                      : (gP != null
                          ? resolveParamValue(gP)
                          : (lb?.gainDb ?? 0.0)));
          final qVal =
              _dragValues[qDragKey] ??
              ((lb != null && lb.qSpan != null)
                  ? lb.q
                  : (qP != null ? resolveParamValue(qP) : (lb?.q ?? d.defQ)));
          final shape =
              (lb != null &&
                      (lb.shapeSpan != null || (trackEq?.exists ?? false)))
                  ? EqBandShape.fromWireTag(lb.shape, fallback: d.defShape)
                  : (sP != null
                      ? EqBandShape.values[resolveParamValue(
                        sP,
                      ).round().clamp(0, EqBandShape.values.length - 1)]
                      : d.defShape);
          return (
            key: d.key,
            qWire: d.qWire,
            shapeWire: d.shapeWire,
            defaultShape: d.defShape,
            freq: fP,
            gain: gP,
            q: qP,
            shapeP: sP,
            fHz: fHz,
            gDb: gDb,
            qVal: qVal,
            shape: shape,
          );
        })(),
    ];
  }

  void _adjustEqBandQ(
    int bandIdx,
    double delta,
    List<
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >
    specs, {
    required bool commit,
  }) {
    if (specs.isEmpty) return;
    final i = bandIdx.clamp(0, specs.length - 1),
        b = specs[i],
        qParam = b.q,
        qDragKey = qParam?.id.value ?? (-100 - i);
    final nextQ = (b.qVal + delta).clamp(
      qParam?.min ?? 0.1,
      qParam?.max ?? 10.0,
    );
    setState(() => _dragValues[qDragKey] = nextQ);
    controller.setLiveNodeParameter(_liveTargetNode, b.qWire, nextQ);
    if (qParam != null)
      controller.recordLiveAutomationSample(
        _canonicalTargetForParam(qParam),
        nextQ,
      );
    if (commit) {
      setState(() => _dragValues.remove(qDragKey));
      if (qParam != null)
        controller.releaseLiveAutomationTouch(
          _canonicalTargetForParam(qParam),
          fallbackBaselineValue: qParam.defaultValue,
        );
      controller.updateTrackEqBand(
        trackId: _effectiveTrackIdent,
        band: b.key,
        q: nextQ,
      );
    }
  }

  void _cycleEqBandShape(
    int bandIdx,
    List<
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >
    specs,
  ) {
    if (specs.isEmpty) return;
    final b = specs[bandIdx.clamp(0, specs.length - 1)], next = b.shape.next;
    controller.setLiveNodeParameter(
      _liveTargetNode,
      b.shapeWire,
      next.index.toDouble(),
    );
    controller.updateTrackEqBand(
      trackId: _effectiveTrackIdent,
      band: b.key,
      shape: next.wireSlug,
    );
  }

  Widget _buildEqVisualizer() {
    final w = _visualizerWidth;
    return Listener(
      onPointerDown:
          (PointerDownEvent e) => _eqPointerDownLocal = e.localPosition,
      onPointerSignal: (PointerSignalEvent event) {
        if (event is PointerScrollEvent) {
          final specs = _resolveEqBandSpecs();
          final focusIdx = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1);
          _adjustEqBandQ(
            focusIdx,
            -event.scrollDelta.dy * 0.015,
            specs,
            commit: true,
          );
        }
      },
      child: TonaZeroLatencyTap(
        gestureKey: Key('device_visualizer_eq_${device.id.value}'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          final specs = _resolveEqBandSpecs();
          setState(_dragValues.clear);
          for (final b in specs) {
            _resetPair(b.freq, b.gain);
            final defQ = (b.key == 'low' || b.key == 'high') ? 0.707 : 1.0;
            controller.setLiveNodeParameter(_liveTargetNode, b.qWire, defQ);
            controller.setLiveNodeParameter(
              _liveTargetNode,
              b.shapeWire,
              b.defaultShape.index.toDouble(),
            );
            controller.updateTrackEqBand(
              trackId: _effectiveTrackIdent,
              band: b.key,
              q: defQ,
              shape: b.defaultShape.wireSlug,
            );
          }
        },
        onSecondaryTap: () {
          final specs = _resolveEqBandSpecs();
          _cycleEqBandShape(
            (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1),
            specs,
          );
        },
        onPanStart: (DragStartDetails d) {
          final specs = _resolveEqBandSpecs(),
              hitPos = _eqPointerDownLocal ?? d.localPosition;
          int bestIdx = math.min(1, specs.length - 1);
          double bestDist = double.infinity;
          for (int i = 0; i < specs.length; i++) {
            final b = specs[i];
            final nx = (math.log(b.fHz.clamp(20.0, 20000.0) / 20.0) /
                    math.log(1000.0))
                .clamp(0.0, 1.0);
            final ny = (0.5 - (b.gDb / 36.0)).clamp(0.05, 0.95);
            final dist = (Offset(nx * w, ny * 44.0) - hitPos).distance;
            if (dist < bestDist) {
              bestDist = dist;
              bestIdx = i;
            }
          }
          setState(() => _activeEqBandIdx = bestIdx);
        },
        onPanUpdate: (DragUpdateDetails d) {
          final specs = _resolveEqBandSpecs(),
              i = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1);
          if (HardwareKeyboard.instance.isShiftPressed) {
            _adjustEqBandQ(i, -d.delta.dy * 0.08, specs, commit: false);
            return;
          }
          _scrubPair(d, w, 44.0, specs[i].freq, specs[i].gain, logX: true);
        },
        onPanEnd: (_) {
          final specs = _resolveEqBandSpecs(),
              i = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1),
              b = specs[i];
          final qDragKey = b.q?.id.value ?? (-100 - i);
          if (_dragValues.containsKey(qDragKey)) {
            final committedQ = _dragValues.remove(qDragKey);
            if (committedQ != null) {
              if (b.q != null)
                controller.releaseLiveAutomationTouch(
                  _canonicalTargetForParam(b.q!),
                  fallbackBaselineValue: b.q!.defaultValue,
                );
              controller.updateTrackEqBand(
                trackId: _effectiveTrackIdent,
                band: b.key,
                q: committedQ,
              );
            }
          }
          _activeEqBandIdx = null;
          _commitScrubPair(b.freq, b.gain);
        },
        onPanCancel:
            () => setState(() {
              _activeEqBandIdx = null;
              _dragValues.clear();
            }),
        child: Builder(
          builder:
              (BuildContext outerCtx) => ListenableBuilder(
                listenable: _vizListenable(outerCtx),
                builder: (BuildContext context, _) {
                  final specs = _resolveEqBandSpecs();
                  final focusIdx = (_activeEqBandIdx ?? 1).clamp(
                    0,
                    specs.length - 1,
                  );
                  final selectedTrack =
                      controller.selectedInstrumentId ??
                      controller.selectedArrangementTrackId;
                  final spectrum64 = resolveScopedTrackEqSpectrumBins(
                    trackName: trackName,
                    selectedTrackId: selectedTrack,
                    live: controller.telemetryNotifier.value,
                    fallback: controller.telemetry,
                  );
                  final liveBands = <EqBandLens>[
                    for (final b in specs)
                      EqBandLens(
                        band: b.key,
                        freqHz: b.fHz,
                        gainDb: b.gDb,
                        q: b.qVal,
                        shape: b.shape.wireSlug,
                      ),
                  ];
                  final liveShapes = <EqBandShape>[
                    for (final b in specs) b.shape,
                  ];
                  final focusSpec = specs[focusIdx],
                      readable = _readableAccent(context);
                  return Container(
                    width: w,
                    margin: const EdgeInsets.symmetric(vertical: 2.0),
                    decoration: _buildVisualizerBoxDecoration(context),
                    child: Stack(
                      children: <Widget>[
                        CustomPaint(
                          painter: ParametricEqMiniPainter(
                            bands: liveBands,
                            bandShapes: liveShapes,
                            fallbackFreqHz:
                                specs[math.min(1, specs.length - 1)].fHz,
                            fallbackGainDb:
                                specs[math.min(1, specs.length - 1)].gDb,
                            activeBandIndex: _activeEqBandIdx,
                            spectrum64: spectrum64,
                            accentColor: readable,
                            isLightMode: _isLight(context),
                          ),
                          child: const SizedBox.expand(),
                        ),
                        Positioned(
                          left: 0.0,
                          top: 0.0,
                          child: GestureDetector(
                            key: Key('eq_band_shape_badge_${device.id.value}'),
                            behavior: HitTestBehavior.opaque,
                            onTap: () => _cycleEqBandShape(focusIdx, specs),
                            child: ConstrainedBox(
                              constraints: const BoxConstraints(
                                minWidth: 24.0,
                                minHeight: 24.0,
                              ),
                              child: Padding(
                                padding: const EdgeInsets.only(
                                  left: 2.0,
                                  top: 1.5,
                                ),
                                child: Text(
                                  '${focusSpec.shape.shortLabel} Q${focusSpec.qVal.toStringAsFixed(1)}',
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    color: readable.withValues(alpha: 0.85),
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
                  );
                },
              ),
        ),
      ),
    );
  }

  Widget _buildFilterVisualizer() {
    final cutoffParam = _findParam(const <String>['cutoff', 'freq']),
        resParam = _findParam(const <String>['res', 'q']);
    return _buildVizShell(
      kind: 'filter',
      xParam: cutoffParam,
      yParam: resParam,
      logX: true,
      builder: (BuildContext context) {
        final trackFilter = controller.lens.filterLenses.firstWhereOrNull(
          (f) => f.trackId == trackName,
        );
        final cutoffHz =
            cutoffParam != null
                ? resolveParamValue(cutoffParam)
                : (trackFilter?.cutoffHz ?? 1200.0);
        final res =
            resParam != null
                ? resolveParamValue(resParam)
                : (trackFilter?.resonance ?? 0.40);
        final filterMode =
            trackFilter?.filterType ?? device.deviceType.toLowerCase();
        return CustomPaint(
          painter: EqEightFrequencyResponsePainter(
            cutoffHz: cutoffHz,
            resonance: res,
            filterMode: filterMode,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildSynthVisualizer() {
    final driveParam = _findParam(const <String>['drive', 'cutoff', 'gain']),
        detuneParam = _findParam(const <String>['detune', 'res', 'tune']);
    return _buildVizShell(
      kind: 'synth',
      xParam: driveParam,
      yParam: detuneParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final scope =
            tele.scopeSamples.isNotEmpty
                ? tele.scopeSamples
                : controller.telemetry.scopeSamples;
        final adsrLens = controller.lens.adsrLenses.firstWhereOrNull(
          (a) => a.trackId == trackName,
        );
        return CustomPaint(
          painter: Wavetable3DOscilloscopePainter(
            drive: _norm(driveParam, 0.25),
            wavetablePos: _norm(detuneParam, 0.35),
            adsrLens: adsrLens,
            scopeSamples: scope,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildDynamicsVisualizer() {
    final threshParam = _findParam(const <String>[
      'thresh',
      'threshold',
      'ceiling',
    ]);
    final ratioParam = _findParam(const <String>['ratio', 'release', 'attack']);
    return _buildVizShell(
      kind: 'dynamics',
      xParam: threshParam,
      yParam: ratioParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final peakLevel = math.max(
          math.max(tele.peakL, tele.peakR),
          math.max(controller.telemetry.peakL, controller.telemetry.peakR),
        );
        final liveGrDb =
            tele.compressorGrDb[_liveTargetNode] ??
            tele.compressorGrDb[device.name] ??
            controller.telemetry.compressorGrDb[_liveTargetNode] ??
            controller.telemetry.compressorGrDb[device.name];
        return CustomPaint(
          painter: DynamicsTransferPainter(
            thresholdDb:
                threshParam != null ? resolveParamValue(threshParam) : -18.0,
            ratio: ratioParam != null ? resolveParamValue(ratioParam) : 4.0,
            peakLevel: isFrozen ? 0.0 : peakLevel,
            gainReductionDb: isFrozen ? 0.0 : liveGrDb,
            accentColor: _readableAccent(context),
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildReverbVisualizer() {
    final mixParam = _findParam(const <String>['mix', 'wet']);
    final roomParam = _findParam(const <String>['room', 'decay', 'size']);
    return _buildVizShell(
      kind: 'reverb',
      xParam: roomParam,
      yParam: mixParam,
      builder: (BuildContext context) {
        final mixVal = mixParam != null ? resolveParamValue(mixParam) : 0.30;
        final roomVal = roomParam != null ? resolveParamValue(roomParam) : 0.50;
        return CustomPaint(
          painter: ReverbDecaySpectrumPainter(
            mix: mixVal,
            decaySec: 0.5 + roomVal.clamp(0.0, 1.5) * 5.0,
            isFrozen: isFrozen,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildFxVisualizer() {
    final p0 = device.params.firstOrNull;
    final p1 = device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'fx',
      xParam: p0,
      yParam: p1,
      builder:
          (BuildContext context) => CustomPaint(
            painter: ModulationAndEchoPainter(
              deviceType: device.deviceType,
              primaryNorm: _norm(p0, 0.45),
              secondaryNorm: _norm(p1, 0.50),
              accentColor: _readableAccent(context),
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }
}

// ---------------------------------------------------------------------------
// Painters for Device Card Visualizers
// ---------------------------------------------------------------------------

class SamplerMiniWaveformPainter extends CustomPainter {
  const SamplerMiniWaveformPainter({
    required this.peaks,
    required this.startNorm,
    required this.endNorm,
    required this.sliceCount,
    required this.activeSlice,
    required this.accentColor,
    this.isLightMode = false,
  });
  final List<double> peaks;
  final double startNorm, endNorm;
  final int sliceCount, activeSlice;
  final Color accentColor;
  final bool isLightMode;
  Color get effectiveAccentColor =>
      isLightMode && accentColor.computeLuminance() > 0.35
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;
  Color get effectiveSliceMarkerColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final activeAccent = effectiveAccentColor, midY = size.height * 0.5;
    final startX = (startNorm * size.width).clamp(0.0, size.width),
        endX = (endNorm * size.width).clamp(startX + 2.0, size.width);
    canvas.drawRect(
      Rect.fromLTRB(startX, 0.0, endX, size.height),
      Paint()..color = activeAccent.withValues(alpha: 0.10),
    );
    if (peaks.isNotEmpty) {
      final binW = size.width / peaks.length;
      for (int i = 0; i < peaks.length; i++) {
        final x = (i + 0.5) * binW,
            inWindow = x >= startX && x <= endX,
            amp = peaks[i].abs().clamp(0.05, 1.0);
        final topY = (midY - amp * midY * 0.88).clamp(1.0, size.height - 1.0),
            botY = (midY + amp * midY * 0.88).clamp(
              topY + 1.0,
              size.height - 1.0,
            );
        canvas.drawLine(
          Offset(x, topY),
          Offset(x, botY),
          Paint()
            ..color = activeAccent.withValues(alpha: inWindow ? 0.88 : 0.25)
            ..strokeWidth = math.max(1.0, binW * 0.65),
        );
      }
    }
    final slices = sliceCount.clamp(1, 64),
        sliceW = (endX - startX) / slices,
        sliceAmber = effectiveSliceMarkerColor;
    final markerPaint =
        Paint()
          ..color = sliceAmber.withValues(alpha: 0.55)
          ..strokeWidth = 0.8;
    for (int s = 1; s < slices; s++) {
      final sx = startX + s * sliceW;
      canvas.drawLine(
        Offset(sx, 2.0),
        Offset(sx, size.height - 2.0),
        markerPaint,
      );
    }
    if (activeSlice >= 0 && activeSlice < slices) {
      canvas.drawRect(
        Rect.fromLTWH(startX + activeSlice * sliceW, 0.0, sliceW, size.height),
        Paint()..color = sliceAmber.withValues(alpha: 0.24),
      );
    }
  }

  @override
  bool shouldRepaint(covariant SamplerMiniWaveformPainter oldDelegate) =>
      oldDelegate.startNorm != startNorm ||
      oldDelegate.endNorm != endNorm ||
      oldDelegate.sliceCount != sliceCount ||
      oldDelegate.activeSlice != activeSlice ||
      oldDelegate.peaks != peaks ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

class ParametricEqMiniPainter extends CustomPainter {
  const ParametricEqMiniPainter({
    required this.bands,
    required this.fallbackFreqHz,
    required this.fallbackGainDb,
    required this.spectrum64,
    required this.accentColor,
    this.bandShapes,
    this.activeBandIndex,
    this.isLightMode = false,
  });

  final List<EqBandLens> bands;
  final List<EqBandShape>? bandShapes;
  final double fallbackFreqHz;
  final double fallbackGainDb;
  final List<double> spectrum64;
  final Color accentColor;
  final int? activeBandIndex;
  final bool isLightMode;

  EqBandShape shapeForBand(int index) {
    final override = bandShapes;
    if (override != null && index >= 0 && index < override.length)
      return override[index];
    if (index >= 0 && index < bands.length) {
      final b = bands[index], def = EqBandShape.defaultForBand(b.band);
      return b.shape.isNotEmpty
          ? EqBandShape.fromWireTag(b.shape, fallback: def)
          : def;
    }
    return EqBandShape.bell;
  }

  /// Evaluates total composite response across all EQ bands in `dB` at [freqHz].
  double evaluateCompositeDb(double freqHz) {
    if (bands.isEmpty) {
      return EqBandShape.responseDb(
        shape: EqBandShape.bell,
        freqHz: freqHz,
        centerHz: fallbackFreqHz,
        gainDb: fallbackGainDb,
        q: 1.0,
      );
    }
    double total = 0.0;
    for (int i = 0; i < bands.length; i++) {
      final b = bands[i];
      total += EqBandShape.responseDb(
        shape: shapeForBand(i),
        freqHz: freqHz,
        centerHz: b.freqHz,
        gainDb: b.gainDb,
        q: b.q,
      );
    }
    return total.clamp(-30.0, 24.0);
  }

  Color get effectiveAccentColor =>
      (isLightMode && accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final midY = size.height * 0.5, activeAccent = effectiveAccentColor;
    canvas.drawLine(
      Offset(0.0, midY),
      Offset(size.width, midY),
      Paint()
        ..color = activeAccent.withValues(alpha: 0.14)
        ..strokeWidth = 0.6,
    );
    if (spectrum64.isNotEmpty) {
      final barW = size.width / spectrum64.length,
          fftPaint = Paint()..color = activeAccent.withValues(alpha: 0.18);
      for (int i = 0; i < spectrum64.length; i++) {
        final h = (spectrum64[i].clamp(0.0, 1.0) * size.height * 0.85).clamp(
          1.0,
          size.height,
        );
        canvas.drawRect(
          Rect.fromLTWH(i * barW, size.height - h, barW, h),
          fftPaint,
        );
      }
    }
    final curve = Path();
    for (int x = 0; x <= 48; x++) {
      final t = x / 48.0, freq = 20.0 * math.pow(1000.0, t).toDouble();
      final py = (midY - (evaluateCompositeDb(freq) / 18.0) * (midY - 3.0))
          .clamp(2.0, size.height - 2.0);
      if (x == 0) {
        curve.moveTo(0.0, py);
      } else {
        curve.lineTo(t * size.width, py);
      }
    }
    canvas.drawPath(
      curve,
      Paint()
        ..color = activeAccent
        ..strokeWidth = 1.6
        ..style = PaintingStyle.stroke,
    );
    final nodeColor =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    for (int i = 0; i < bands.length; i++) {
      final b = bands[i], shape = shapeForBand(i);
      final bx = ((math.log(b.freqHz.clamp(20.0, 20000.0) / 20.0) /
                      math.log(1000.0))
                  .clamp(0.0, 1.0) *
              size.width)
          .clamp(3.0, size.width - 3.0);
      final nodeDb =
          (shape == EqBandShape.hpf ||
                  shape == EqBandShape.lpf ||
                  shape == EqBandShape.notch)
              ? evaluateCompositeDb(b.freqHz)
              : b.gainDb;
      final by = (midY - (nodeDb / 18.0) * (midY - 3.0)).clamp(
        3.0,
        size.height - 3.0,
      );
      canvas.drawCircle(
        Offset(bx, by),
        activeBandIndex == i ? 3.8 : 2.6,
        Paint()..color = activeBandIndex == i ? activeAccent : nodeColor,
      );
    }
  }

  @override
  bool shouldRepaint(covariant ParametricEqMiniPainter oldDelegate) =>
      oldDelegate.fallbackFreqHz != fallbackFreqHz ||
      oldDelegate.fallbackGainDb != fallbackGainDb ||
      oldDelegate.bands != bands ||
      oldDelegate.bandShapes != bandShapes ||
      oldDelegate.activeBandIndex != activeBandIndex ||
      oldDelegate.spectrum64 != spectrum64 ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.isLightMode != isLightMode;
}

/// Studio-grade multi-voice stereo chorus & phase-modulation wave visualizer (`M40.8g`).
class StereoChorusModulationPainter extends CustomPainter {
  const StereoChorusModulationPainter({
    required this.rateNorm,
    required this.depthNorm,
    required this.mixNorm,
    required this.phaseRad,
    required this.accentColor,
    this.isFrozen = false,
    this.isLightMode = false,
  });
  final double rateNorm, depthNorm, mixNorm, phaseRad;
  final Color accentColor;
  final bool isFrozen, isLightMode;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final midY = size.height * 0.5,
        mono = isLightMode ? const Color(0xFF475569) : const Color(0xFF94A3B8);
    final leadStroke = Color.lerp(mono, accentColor, isFrozen ? 0.0 : 0.45)!;
    canvas.drawLine(
      Offset(0.0, midY),
      Offset(size.width, midY),
      Paint()
        ..color = mono.withValues(alpha: 0.16)
        ..strokeWidth = 0.6,
    );
    final cycles = 1.25 + rateNorm.clamp(0.0, 1.0) * 2.55,
        amp = (0.16 + depthNorm.clamp(0.0, 1.0) * 0.62) * (midY - 3.5);
    final mix = mixNorm.clamp(0.0, 1.0),
        spread = 0.45 + mix * 1.25,
        tPhase =
            isFrozen
                ? 0.0
                : phaseRad * (0.65 + rateNorm.clamp(0.0, 1.0) * 1.35);
    const voices = <
      ({
        double detune,
        double ampMul,
        double phaseMul,
        double width,
        bool primary,
      })
    >[
      (detune: 0.96, ampMul: 0.72, phaseMul: -1.0, width: 1.0, primary: false),
      (detune: 1.04, ampMul: 0.84, phaseMul: 1.0, width: 1.15, primary: false),
      (detune: 1.00, ampMul: 1.00, phaseMul: 0.0, width: 1.5, primary: true),
    ];
    for (final v in voices) {
      final p = Path();
      for (int i = 0; i <= 56; i++) {
        final t = i / 56.0,
            angle =
                t * math.pi * 2.0 * cycles * v.detune +
                tPhase +
                v.phaseMul * spread;
        final y = (midY - math.sin(angle) * amp * v.ampMul).clamp(
          2.0,
          size.height - 2.0,
        );
        if (i == 0) {
          p.moveTo(0.0, y);
        } else {
          p.lineTo(t * size.width, y);
        }
      }
      final alpha =
          isFrozen
              ? (v.primary ? 0.36 : 0.18)
              : (v.primary ? 0.88 : (0.24 + 0.34 * mix));
      canvas.drawPath(
        p,
        Paint()
          ..color = (v.primary ? leadStroke : mono).withValues(alpha: alpha)
          ..strokeWidth = v.width
          ..strokeCap = StrokeCap.round
          ..style = PaintingStyle.stroke,
      );
    }
  }

  @override
  bool shouldRepaint(covariant StereoChorusModulationPainter old) =>
      old.rateNorm != rateNorm ||
      old.depthNorm != depthNorm ||
      old.mixNorm != mixNorm ||
      old.phaseRad != phaseRad ||
      old.accentColor != accentColor ||
      old.isFrozen != isFrozen ||
      old.isLightMode != isLightMode;
}
