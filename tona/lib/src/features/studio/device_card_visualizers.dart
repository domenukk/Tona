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

part 'device_card_visualizers_builders_part.dart';
part 'device_card_visualizers_painters_part.dart';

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

  void _updateVisualizerState(VoidCallback fn) => setState(fn);
}
