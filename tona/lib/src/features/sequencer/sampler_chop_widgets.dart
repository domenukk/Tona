import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'sampler_chop_widgets_browser_part.dart';
part 'sampler_chop_widgets_sliders_part.dart';
part 'sampler_chop_widgets_toolbar_part.dart';
part 'sampler_chop_waveform_canvas_part.dart';

final Expando<Map<String, ({List<double> markers, String sourceSnapshot})>>
_customSliceMarkersExpando =
    Expando<Map<String, ({List<double> markers, String sourceSnapshot})>>(
      'customSliceMarkersByTrack',
    );
final Expando<Map<String, ({SampleWarpMode mode, String sourceSnapshot})>>
_sampleWarpModeExpando =
    Expando<Map<String, ({SampleWarpMode mode, String sourceSnapshot})>>(
      'sampleWarpModeByTrack',
    );

/// Snaps [rawRatio] (`0.0..1.0`) to the nearest PCM zero-crossing (or rectified waveform
/// amplitude minimum when only non-negative envelope peaks are present) within
/// `±searchWindowRatio`, respecting `[minRatio, maxRatio]` and bypassing snap when
/// [bypassSnap] (`Shift`) is held (`M41.9`).
double snapRatioToNearestZeroCrossing({
  required double rawRatio,
  required List<double> samples,
  double searchWindowRatio = 0.025,
  double minRatio = 0.0,
  double maxRatio = 1.0,
  bool bypassSnap = false,
}) {
  final lo = minRatio.clamp(0.0, 1.0);
  final hi = math.max(lo, maxRatio.clamp(0.0, 1.0));
  final clampedRaw = rawRatio.clamp(lo, hi);
  if (bypassSnap || samples.length < 4 || searchWindowRatio <= 0.0) {
    return clampedRaw;
  }

  final n = samples.length;
  final radius = math.max(1, (searchWindowRatio * (n - 1)).round());
  final centerIdx = (clampedRaw * (n - 1)).round().clamp(0, n - 1);
  final minIdx = (lo * (n - 1)).ceil().clamp(0, n - 1);
  final maxIdx = (hi * (n - 1)).floor().clamp(minIdx, n - 1);
  final startIdx = math.max(minIdx, centerIdx - radius);
  final endIdx = math.min(maxIdx, centerIdx + radius);
  if (endIdx <= startIdx) {
    return clampedRaw;
  }

  final hasSignedSamples = samples.any((double s) => s < -1e-6);
  if (hasSignedSamples) {
    double? bestZcRatio;
    double bestDist = double.infinity;
    for (int k = startIdx; k < endIdx; k++) {
      final s0 = samples[k];
      final s1 = samples[k + 1];
      double? candidate;
      if (s0 == 0.0) {
        candidate = (k / (n - 1)).clamp(lo, hi);
      } else if ((s0 < 0.0 && s1 >= 0.0) || (s0 > 0.0 && s1 <= 0.0)) {
        final denom = (s0 - s1).abs();
        final frac = denom > 1e-9 ? (s0.abs() / denom).clamp(0.0, 1.0) : 0.0;
        candidate = ((k + frac) / (n - 1)).clamp(lo, hi);
      }
      if (candidate != null) {
        final dist = (candidate - clampedRaw).abs();
        if (dist < bestDist) {
          bestDist = dist;
          bestZcRatio = candidate;
        }
      }
    }
    if (bestZcRatio != null) {
      return bestZcRatio;
    }
    int bestAbsIdx = centerIdx;
    double bestAbs = samples[centerIdx].abs();
    for (int k = startIdx; k <= endIdx; k++) {
      final a = samples[k].abs();
      if (a < bestAbs) {
        bestAbs = a;
        bestAbsIdx = k;
      }
    }
    if (bestAbs <= 0.02 && bestAbs < samples[centerIdx].abs()) {
      return (bestAbsIdx / (n - 1)).clamp(lo, hi);
    }
    return clampedRaw;
  }

  // Unsigned magnitude peak envelope: snap to nearest local amplitude valley / zero trough.
  final centerAmp = samples[centerIdx].abs();
  int? bestValleyIdx;
  double bestValleyAmp = centerAmp;
  double bestValleyDist = double.infinity;
  for (int k = startIdx; k <= endIdx; k++) {
    final amp = samples[k].abs();
    final leftOk = k == startIdx || amp <= samples[k - 1].abs();
    final rightOk = k == endIdx || amp <= samples[k + 1].abs();
    if (!leftOk || !rightOk) continue;
    final ratioK = k / (n - 1);
    final dist = (ratioK - clampedRaw).abs();
    if (amp + 1e-4 < bestValleyAmp ||
        ((amp - bestValleyAmp).abs() <= 1e-4 && dist < bestValleyDist)) {
      bestValleyAmp = amp;
      bestValleyDist = dist;
      bestValleyIdx = k;
    }
  }
  if (bestValleyIdx != null &&
      (bestValleyAmp <= 0.05 || bestValleyAmp <= centerAmp * 0.80)) {
    return (bestValleyIdx / (n - 1)).clamp(lo, hi);
  }
  return clampedRaw;
}

StudioThemeData _resolveSamplerWidgetTheme(
  BuildContext context,
  TonaStudioController c,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgrTheme = c.themeManager.theme;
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

/// Persists custom slice markers, zero-crossing PCM caches, `Slice to DrumRack`, and warp modes
/// per sampler track on [TonaStudioController] via Rust SSOT (`M41.9`).
extension TonaStudioControllerCustomSliceMarkersExt on TonaStudioController {
  static const List<String> kSamplerWarpModes = <String>[
    'Beats',
    'Tones',
    'Texture',
    'Re-Pitch',
  ];

  static String _formatSliceRatio(double v) {
    final clamped = v.clamp(0.0, 1.0);
    if (clamped.abs() < 1e-6) return '0';
    if ((clamped - 1.0).abs() < 1e-6) return '1';
    var s = clamped.toStringAsFixed(6);
    while (s.endsWith('0')) {
      s = s.substring(0, s.length - 1);
    }
    if (s.endsWith('.')) {
      s = s.substring(0, s.length - 1);
    }
    return s;
  }

  /// Resolves real decoded signed PCM samples (`[-1.0..1.0]`) from [sampleWaveformDecoder]
  /// (falling back to high-resolution waveform peaks only when no WAV bytes exist) (`M41.9`).
  List<double> getDecodedPcmOrPeaksForSample(
    String samplePath, {
    List<double> fallbackPeaks = const <double>[],
  }) {
    final clean = samplePath.trim();
    if (clean.isNotEmpty) {
      final signedPcm = sampleWaveformDecoder.getSignedPcmSamplesForSample(
        clean,
      );
      if (signedPcm.isNotEmpty) return signedPcm;
      final hiRes = getWaveformPeaksForSample(clean, bucketCount: 512);
      if (hiRes.isNotEmpty) return hiRes;
    }
    return fallbackPeaks;
  }

  List<double>? customSliceMarkersForTrack(String trackId) {
    final stored = _customSliceMarkersExpando[this]?[trackId];
    if (stored != null && stored.sourceSnapshot == sourceCode) {
      return List<double>.unmodifiable(stored.markers);
    }
    final projected =
        lens.sampleChops
            .where((SampleChopLens c) => c.instrumentId == trackId)
            .firstOrNull
            ?.customSliceMarkers;
    if (projected != null && projected.isNotEmpty) {
      return projected;
    }
    return sampleChops
        .where((SampleChopLens c) => c.instrumentId == trackId)
        .firstOrNull
        ?.customSliceMarkers;
  }

  void setCustomSliceMarkersForTrack(
    String trackId,
    List<double> markers, {
    bool persist = true,
  }) {
    final immutable = List<double>.unmodifiable(markers);
    if (persist && trackId.trim().isNotEmpty && immutable.isNotEmpty) {
      final formattedList = '[${immutable.map(_formatSliceRatio).join(', ')}]';
      detailEditor.dispatchCommand(<String, dynamic>{
        'cmd': 'bake_punch_in_fx',
        'target_id': trackId.trim(),
        'fx_method': 'set_sample_slice_markers',
        'args_code': formattedList,
      });
    }
    final map =
        _customSliceMarkersExpando[this] ??=
            <String, ({List<double> markers, String sourceSnapshot})>{};
    map[trackId] = (markers: immutable, sourceSnapshot: sourceCode);
  }

  void clearCustomSliceMarkersForTrack(String trackId) {
    _customSliceMarkersExpando[this]?.remove(trackId);
  }

  /// Generates a 16-pad `DrumRack` (`<sampleVar>_rack`) and chromatic MIDI slice sequence
  /// (`[C1 C#1 D1 ...]`) from [sampleVar]'s active slice markers via Rust SSOT (`M41.9`).
  void sliceSampleToDrumRack({
    required String sampleVar,
    required int sliceCount,
    List<double> customMarkers = const <double>[],
  }) {
    final targetVar =
        sampleVar.trim().isNotEmpty
            ? sampleVar.trim()
            : (activeSampleChop?.instrumentId ?? '');
    if (targetVar.isEmpty) return;
    final count = sliceCount.clamp(1, 64);
    if (customMarkers.isNotEmpty) {
      setCustomSliceMarkersForTrack(targetVar, customMarkers, persist: true);
    }
    detailEditor.dispatchCommand(<String, dynamic>{
      'cmd': 'bake_punch_in_fx',
      'target_id': targetVar,
      'fx_method': 'slice_to_drum_rack',
      'args_code': '$count',
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(sourceCode));
    setHoverInfo('Sliced $targetVar ($count slices) to DrumRack');
  }

  SampleWarpMode _resolveTrackSampleWarpMode(String trackId) {
    final pending = _sampleWarpModeExpando[this]?[trackId];
    if (pending != null && pending.sourceSnapshot == sourceCode) {
      return pending.mode;
    }
    final projectedChop =
        lens.sampleChops
            .where((SampleChopLens c) => c.instrumentId == trackId)
            .firstOrNull;
    if (projectedChop != null) {
      return projectedChop.warpMode;
    }
    final warpLens =
        lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  v.ownerId == trackId &&
                  (v.paramName == 'warp' || v.paramName == 'warp_mode'),
            )
            .firstOrNull;
    if (warpLens != null) {
      return SampleWarpMode.fromLabelOrTag(warpLens.rawText);
    }
    final chop =
        sampleChops
            .where((SampleChopLens c) => c.instrumentId == trackId)
            .firstOrNull;
    if (chop != null) {
      return chop.warpMode;
    }
    return pending?.mode ?? SampleWarpMode.beats;
  }

  bool _persistSampleWarpModeToSource(
    String trackId,
    SampleWarpMode targetMode,
  ) {
    final chain =
        lens.deviceChains
            .where((TrackDeviceChainLens c) => c.trackName == trackId)
            .firstOrNull;
    final ctor = chain?.baseConstructor.trimLeft().toLowerCase() ?? '';
    final isSampleOrAudioChain =
        chain == null ||
        ctor.startsWith('sample') ||
        ctor.startsWith('audio') ||
        lens.sampleChops.any((SampleChopLens c) => c.instrumentId == trackId) ||
        sampleChops.any((SampleChopLens c) => c.instrumentId == trackId);
    final beforeSource = sourceCode;
    detailEditor.dispatchCommand(<String, dynamic>{
      'cmd': 'bake_punch_in_fx',
      'target_id': trackId,
      'fx_method': 'set_sample_warp_mode',
      'args_code': targetMode.tonaTag,
    });
    if (sourceCode != beforeSource) {
      detailEditor.setSampleChops(SampleChopLens.extractFromScript(sourceCode));
    }
    if (!bridge.isNativeFfiBound && sourceCode == beforeSource) {
      return isSampleOrAudioChain;
    }
    final projectedMatch =
        lens.sampleChops
            .where((SampleChopLens c) => c.instrumentId == trackId)
            .firstOrNull
            ?.warpMode ==
        targetMode;
    final inCodeMatch = lens.inCodeValues.any(
      (InCodeValueLens v) =>
          v.ownerId == trackId &&
          (v.paramName == 'warp' || v.paramName == 'warp_mode') &&
          SampleWarpMode.fromLabelOrTag(v.rawText) == targetMode,
    );
    return projectedMatch || inCodeMatch;
  }

  String _applySampleWarpModeForTrack(
    String trackId,
    SampleWarpMode targetMode,
  ) {
    final hasChain = lens.deviceChains.any(
      (TrackDeviceChainLens c) => c.trackName == trackId,
    );
    final persisted = _persistSampleWarpModeToSource(trackId, targetMode);
    if (persisted || !hasChain) {
      final map =
          _sampleWarpModeExpando[this] ??=
              <String, ({SampleWarpMode mode, String sourceSnapshot})>{};
      map[trackId] = (mode: targetMode, sourceSnapshot: sourceCode);
    } else {
      _sampleWarpModeExpando[this]?.remove(trackId);
    }
    final resolvedMode = _resolveTrackSampleWarpMode(trackId);
    setLiveNodeParameter(trackId, 'warp_mode', resolvedMode.engineIndex);
    setHoverInfo('Warp Mode ($trackId): ${resolvedMode.label}');
    notifyStudioChanged();
    return resolvedMode.label;
  }

  String sampleWarpModeForTrack(String trackId) =>
      _resolveTrackSampleWarpMode(trackId).label;

  String cycleSampleWarpModeForTrack(String trackId) =>
      _applySampleWarpModeForTrack(
        trackId,
        _resolveTrackSampleWarpMode(trackId).next,
      );

  void resetSampleWarpModeForTrack(String trackId) {
    _applySampleWarpModeForTrack(trackId, SampleWarpMode.beats);
  }
}
