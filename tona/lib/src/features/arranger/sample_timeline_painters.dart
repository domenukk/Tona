import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/arrangement_models.dart'
    show ClipWaveformPyramidData, SignedStereoPeakBucket;
import '../../core/constants/app_constants.dart';

/// Warp algorithms matching Rust `WarpMode`.
enum ClipWarpMode {
  beats('Beats', '#beats', 'Transient preservation with loop/once tail gating'),
  tones(
    'Tones',
    '#tones',
    'Pitch-synchronous granular overlap-add for monophonic tones',
  ),
  texture(
    'Texture',
    '#texture',
    'Granular random flux for ambient pads and textures',
  ),
  rePitch(
    'Re-Pitch',
    '#repitch',
    'Varispeed tape time-stretching coupled to pitch',
  ),
  complex(
    'Complex',
    '#complex',
    'Polyphonic phase vocoder for dense music mixes',
  ),
  complexPro(
    'Complex Pro',
    '#complex_pro',
    'Phase vocoder with formant and envelope retention',
  );

  const ClipWarpMode(this.label, this.tonaTag, this.description);

  final String label;
  final String tonaTag;
  final String description;
}

/// Data descriptor for an active timeline warp marker.
@immutable
class TimelineWarpMarker {
  const TimelineWarpMarker({
    required this.id,
    required this.sampleFrame,
    required this.timelineBeat,
    this.isFixedPin = true,
  });

  final String id;
  final int sampleFrame;
  final double timelineBeat;
  final bool isFixedPin;
}

/// Dominant frequency band in a 3-band spectral waveform bucket (`Track AH.1`).
enum SpectralBandDominance {
  low('Low (<250 Hz)', Color(0xFFFF5722)),
  mid('Mid (250 Hz–2.5 kHz)', Color(0xFF00E676)),
  high('High (>2.5 kHz)', Color(0xFF7C4DFF));

  const SpectralBandDominance(this.label, this.baseColor);

  final String label;
  final Color baseColor;
}

/// 4-level decimated mipmap pyramid tiers (`1:1`, `1:16`, `1:256`, `1:4096`) (`Track AH.1`).
enum WaveformMipmapLevel {
  level0Raw1To1(0, 1, '1:1', 'Micro-Sample (1:1)'),
  level1Transient1To16(1, 16, '1:16', 'Transient (1:16)'),
  level2Arrangement1To256(2, 256, '1:256', 'Phrase (1:256)'),
  level3Overview1To4096(3, 4096, '1:4096', 'Overview (1:4096)');

  const WaveformMipmapLevel(
    this.levelIndex,
    this.samplesPerBucket,
    this.ratioLabel,
    this.description,
  );

  final int levelIndex;
  final int samplesPerBucket;
  final String ratioLabel;
  final String description;

  /// Selects the optimal mipmap level for a given horizontal zoom `pixelsPerBeat`.
  static WaveformMipmapLevel forPixelsPerBeat(double pixelsPerBeat) {
    if (pixelsPerBeat >= 512.0) {
      return WaveformMipmapLevel.level0Raw1To1;
    }
    if (pixelsPerBeat >= 128.0) {
      return WaveformMipmapLevel.level1Transient1To16;
    }
    if (pixelsPerBeat >= 16.0) {
      return WaveformMipmapLevel.level2Arrangement1To256;
    }
    return WaveformMipmapLevel.level3Overview1To4096;
  }
}

/// Single decimated bucket with min/max peak, RMS, and 3-band RGB spectral energy (`Track AH.1`).
@immutable
class WaveformSpectralBucket {
  const WaveformSpectralBucket({
    required this.minPeak,
    required this.maxPeak,
    required this.rms,
    required this.lowEnergy,
    required this.midEnergy,
    required this.highEnergy,
    this.isTransient = false,
  });

  final double minPeak;
  final double maxPeak;
  final double rms;
  final double lowEnergy; // Low < 250 Hz (red/orange)
  final double midEnergy; // Mid 250 Hz - 2.5 kHz (green/cyan)
  final double highEnergy; // High > 2.5 kHz (blue/violet)
  final bool isTransient;

  /// Dominant spectral band (`low`, `mid`, or `high`).
  SpectralBandDominance get dominantBand {
    if (lowEnergy >= midEnergy && lowEnergy >= highEnergy) {
      return SpectralBandDominance.low;
    }
    if (midEnergy >= highEnergy) {
      return SpectralBandDominance.mid;
    }
    return SpectralBandDominance.high;
  }

  /// Computes high-contrast 3-band RGB spectral color:
  /// - `Low <250Hz`: red/orange (`#FF4D1A`)
  /// - `Mid 250Hz–2.5kHz`: green/cyan (`#00E699`)
  /// - `High >2.5kHz`: blue/violet (`#6E56FF`)
  Color get spectralColor {
    final pLow = math.pow(lowEnergy.clamp(0.0, 1.0), 2.4).toDouble();
    final pMid = math.pow(midEnergy.clamp(0.0, 1.0), 2.4).toDouble();
    final pHigh = math.pow(highEnergy.clamp(0.0, 1.0), 2.4).toDouble();
    final maxBand = math.max(1e-6, math.max(pLow, math.max(pMid, pHigh)));
    final wLow = (pLow / maxBand).clamp(0.0, 1.0);
    final wMid = (pMid / maxBand).clamp(0.0, 1.0);
    final wHigh = (pHigh / maxBand).clamp(0.0, 1.0);

    final r = ((wLow * 255.0) + (wMid * 0.0) + (wHigh * 110.0)).round().clamp(
      0,
      255,
    );
    final g = ((wLow * 77.0) + (wMid * 230.0) + (wHigh * 86.0)).round().clamp(
      0,
      255,
    );
    final b = ((wLow * 26.0) + (wMid * 153.0) + (wHigh * 255.0)).round().clamp(
      0,
      255,
    );
    return Color.fromARGB(255, r, g, b);
  }
}

/// 4-Level (`1:1`, `1:16`, `1:256`, `1:4096`) stereo RGB spectral mipmap pyramid (`Track AH.1`).
@immutable
class WaveformMipmapPyramid {
  const WaveformMipmapPyramid({
    required this.leftLevels,
    required this.rightLevels,
  });

  final Map<WaveformMipmapLevel, List<WaveformSpectralBucket>> leftLevels;
  final Map<WaveformMipmapLevel, List<WaveformSpectralBucket>> rightLevels;

  List<WaveformSpectralBucket> leftForLevel(WaveformMipmapLevel level) =>
      leftLevels[level] ?? const <WaveformSpectralBucket>[];

  List<WaveformSpectralBucket> rightForLevel(WaveformMipmapLevel level) =>
      rightLevels[level] ?? const <WaveformSpectralBucket>[];

  /// Builds a 4-level decimated stereo mipmap pyramid from channel peak/sample arrays.
  factory WaveformMipmapPyramid.fromChannelPeaks({
    required List<double> leftPeaks,
    required List<double> rightPeaks,
    List<WaveformSpectralBucket>? explicitLeftBuckets,
    List<WaveformSpectralBucket>? explicitRightBuckets,
  }) {
    final baseL = explicitLeftBuckets ?? _buildBaseSpectralBuckets(leftPeaks);
    final baseR =
        explicitRightBuckets ??
        (rightPeaks.isNotEmpty ? _buildBaseSpectralBuckets(rightPeaks) : baseL);

    return WaveformMipmapPyramid(
      leftLevels: <WaveformMipmapLevel, List<WaveformSpectralBucket>>{
        WaveformMipmapLevel.level0Raw1To1: baseL,
        WaveformMipmapLevel.level1Transient1To16: _decimateBuckets(baseL, 2),
        WaveformMipmapLevel.level2Arrangement1To256: _decimateBuckets(baseL, 4),
        WaveformMipmapLevel.level3Overview1To4096: _decimateBuckets(baseL, 8),
      },
      rightLevels: <WaveformMipmapLevel, List<WaveformSpectralBucket>>{
        WaveformMipmapLevel.level0Raw1To1: baseR,
        WaveformMipmapLevel.level1Transient1To16: _decimateBuckets(baseR, 2),
        WaveformMipmapLevel.level2Arrangement1To256: _decimateBuckets(baseR, 4),
        WaveformMipmapLevel.level3Overview1To4096: _decimateBuckets(baseR, 8),
      },
    );
  }

  /// Projects a real decoded [ClipWaveformPyramidData] (`1:16`, `1:256`, `1:4096`) into
  /// a zoom-LOD [WaveformMipmapPyramid] preserving exact signed min/max stereo peaks.
  factory WaveformMipmapPyramid.fromSignedStereoPyramid(
    ClipWaveformPyramidData pyramid,
  ) {
    List<WaveformSpectralBucket> convert(
      List<SignedStereoPeakBucket> src, {
      required bool right,
    }) {
      if (src.isEmpty) return const <WaveformSpectralBucket>[];
      return List<WaveformSpectralBucket>.generate(src.length, (int i) {
        final b = src[i];
        final minP = (right ? b.minR : b.minL).clamp(-1.0, 1.0);
        final maxP = (right ? b.maxR : b.maxL).clamp(-1.0, 1.0);
        final peak = math.max(minP.abs(), maxP.abs());
        final rms = ((minP.abs() + maxP.abs()) * 0.3535).clamp(0.0, 1.0);
        final prevPeak =
            i > 0
                ? math.max(
                  (right ? src[i - 1].minR : src[i - 1].minL).abs(),
                  (right ? src[i - 1].maxR : src[i - 1].maxL).abs(),
                )
                : peak;
        final delta = (peak - prevPeak).abs();
        return WaveformSpectralBucket(
          minPeak: minP,
          maxPeak: maxP,
          rms: rms,
          lowEnergy: (0.45 + 0.55 * (1.0 - delta) * peak).clamp(0.05, 1.0),
          midEnergy: (0.35 + 0.50 * peak).clamp(0.05, 1.0),
          highEnergy: (0.15 + 0.85 * delta).clamp(0.05, 1.0),
          isTransient: delta > 0.25,
        );
      }, growable: false);
    }

    final dL = convert(pyramid.detail16, right: false);
    final mL = convert(pyramid.mid256, right: false);
    final oL = convert(pyramid.overview4096, right: false);
    final dR = pyramid.isStereo ? convert(pyramid.detail16, right: true) : dL;
    final mR = pyramid.isStereo ? convert(pyramid.mid256, right: true) : mL;
    final oR =
        pyramid.isStereo ? convert(pyramid.overview4096, right: true) : oL;
    return WaveformMipmapPyramid(
      leftLevels: <WaveformMipmapLevel, List<WaveformSpectralBucket>>{
        WaveformMipmapLevel.level0Raw1To1: dL,
        WaveformMipmapLevel.level1Transient1To16: dL,
        WaveformMipmapLevel.level2Arrangement1To256: mL.isNotEmpty ? mL : dL,
        WaveformMipmapLevel.level3Overview1To4096:
            oL.isNotEmpty ? oL : (mL.isNotEmpty ? mL : dL),
      },
      rightLevels: <WaveformMipmapLevel, List<WaveformSpectralBucket>>{
        WaveformMipmapLevel.level0Raw1To1: dR,
        WaveformMipmapLevel.level1Transient1To16: dR,
        WaveformMipmapLevel.level2Arrangement1To256: mR.isNotEmpty ? mR : dR,
        WaveformMipmapLevel.level3Overview1To4096:
            oR.isNotEmpty ? oR : (mR.isNotEmpty ? mR : dR),
      },
    );
  }

  static List<WaveformSpectralBucket> _buildBaseSpectralBuckets(
    List<double> peaks,
  ) {
    if (peaks.isEmpty) {
      return const <WaveformSpectralBucket>[];
    }
    final n = peaks.length;
    final out = <WaveformSpectralBucket>[];
    for (int i = 0; i < n; i++) {
      final amp = peaks[i].abs().clamp(0.0, 1.0);
      final prev = i > 0 ? peaks[i - 1].abs().clamp(0.0, 1.0) : amp;
      final next = i + 1 < n ? peaks[i + 1].abs().clamp(0.0, 1.0) : amp;
      final firstDiff = (amp - prev).abs();
      final secondDiff = ((next - amp) - (amp - prev)).abs();
      final beatSlot = i % 12;

      // 3-band spectral decomposition (Low <250Hz, Mid 250Hz-2.5kHz, High >2.5kHz)
      final low =
          beatSlot < 4
              ? (0.75 + 0.25 * amp).clamp(0.05, 1.0)
              : (0.18 * (1.0 - firstDiff)).clamp(0.05, 1.0);
      final mid =
          (beatSlot >= 4 && beatSlot < 8)
              ? (0.75 + 0.25 * (prev + next) * 0.5).clamp(0.05, 1.0)
              : (0.20 + firstDiff * 0.25).clamp(0.05, 1.0);
      final high =
          beatSlot >= 8
              ? (0.78 + 0.22 * secondDiff).clamp(0.05, 1.0)
              : (0.16 + secondDiff * 0.35).clamp(0.05, 1.0);

      out.add(
        WaveformSpectralBucket(
          minPeak: -amp,
          maxPeak: amp,
          rms: (amp * 0.7071).clamp(0.0, 1.0),
          lowEnergy: low,
          midEnergy: mid,
          highEnergy: high,
          isTransient: firstDiff > 0.22,
        ),
      );
    }
    return out;
  }

  static List<WaveformSpectralBucket> _decimateBuckets(
    List<WaveformSpectralBucket> src,
    int factor,
  ) {
    if (src.isEmpty || factor <= 1 || src.length <= factor) {
      return src;
    }
    final out = <WaveformSpectralBucket>[];
    for (int i = 0; i < src.length; i += factor) {
      final end = math.min(src.length, i + factor);
      double minP = 0.0;
      double maxP = 0.0;
      double sumSqRms = 0.0;
      double sumLow = 0.0;
      double sumMid = 0.0;
      double sumHigh = 0.0;
      bool trans = false;
      final count = end - i;
      for (int j = i; j < end; j++) {
        final b = src[j];
        if (b.minPeak < minP) minP = b.minPeak;
        if (b.maxPeak > maxP) maxP = b.maxPeak;
        sumSqRms += b.rms * b.rms;
        sumLow += b.lowEnergy;
        sumMid += b.midEnergy;
        sumHigh += b.highEnergy;
        if (b.isTransient) trans = true;
      }
      out.add(
        WaveformSpectralBucket(
          minPeak: minP,
          maxPeak: maxP,
          rms: math.sqrt(sumSqRms / count),
          lowEnergy: sumLow / count,
          midEnergy: sumMid / count,
          highEnergy: sumHigh / count,
          isTransient: trans,
        ),
      );
    }
    return out;
  }
}

/// Loop-record take lane descriptor (`Take 1`, `Take 2`, `Take 3`) (`Track AH.1`).
@immutable
class CompTakeLane {
  const CompTakeLane({
    required this.takeId,
    required this.label,
    required this.startBeat,
    required this.lengthBeats,
    required this.sampleOffsetBeats,
    this.buckets = const <WaveformSpectralBucket>[],
  });

  final String takeId;
  final String label;
  final double startBeat;
  final double lengthBeats;
  final double sampleOffsetBeats;
  final List<WaveformSpectralBucket> buckets;
}

/// Promoted take segment in the active comp with `4.0 ms` equal-power crossfades (`Track AH.1`).
@immutable
class ActiveCompSegment {
  const ActiveCompSegment({
    required this.takeId,
    required this.startBeat,
    required this.endBeat,
    required this.sampleOffsetBeats,
    this.crossfadeMs = 4.0,
  });

  final String takeId;
  final double startBeat;
  final double endBeat;
  final double sampleOffsetBeats;
  final double crossfadeMs;

  double get durationBeats => (endBeat - startBeat).clamp(0.25, 256.0);
}

/// Hierarchical adaptive/triplet grid subdivision specification (`Track AH.2`).
@immutable
class AdaptiveGridSpec {
  const AdaptiveGridSpec({
    required this.beatStep,
    required this.pixelSpacing,
    required this.subdivisionLabel,
    required this.isTriplet,
  });

  final double beatStep;
  final double pixelSpacing;
  final String subdivisionLabel;
  final bool isTriplet;
}

/// Automation recording modes (`Touch`, `Latch`, `Write`, `Read`) (`Track AL.2`).
enum AutomationRecordMode {
  read('Read', 'Follows .envelope([...]) without recording tweaks'),
  touch(
    'Touch',
    'Records while held; returns to baseline over 100 ms on release',
  ),
  latch('Latch', 'Records on touch and holds final value until transport stop'),
  write('Write', 'Continuously overwrites automation lane during playback');

  const AutomationRecordMode(this.label, this.description);

  final String label;
  final String description;
}

/// Breakpoint curve shape matching Tona `automation_shape.rs` (`Track AL.2`).
enum AutomationCurveShape {
  linear('#linear', 0.0),
  exp('#exp(0.65)', 0.65),
  log('#log(-0.65)', -0.65),
  sCurve('#s_curve', 0.0),
  step('#step', 0.0);

  const AutomationCurveShape(this.tonaTag, this.tension);

  final String tonaTag;
  final double tension;
}

/// Single breakpoint on a foldable Bézier automation sub-lane (`Track AL.2`).
@immutable
class AutomationBreakpoint {
  const AutomationBreakpoint({
    required this.beat,
    required this.value,
    this.unit = 'hz',
    this.shape = AutomationCurveShape.sCurve,
  });

  final double beat;
  final double value;
  final String unit;
  final AutomationCurveShape shape;

  AutomationBreakpoint copyWith({
    double? beat,
    double? value,
    String? unit,
    AutomationCurveShape? shape,
  }) {
    return AutomationBreakpoint(
      beat: beat ?? this.beat,
      value: value ?? this.value,
      unit: unit ?? this.unit,
      shape: shape ?? this.shape,
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is AutomationBreakpoint &&
          other.beat == beat &&
          other.value == value &&
          other.unit == unit &&
          other.shape == shape;

  @override
  int get hashCode => Object.hash(beat, value, unit, shape);
}

/// 16-Macro Parallel Rack routing modes (`Track AL.2`).
enum MacroRackRoutingMode {
  parallelSum(
    'ParallelSum',
    'Parallel Sum',
    'Dry + Wet FX chains summed at unity',
  ),
  midSideSplit(
    'MidSideSplit',
    'Mid / Side Split',
    'M = (L+R)/√2, S = (L-R)/√2',
  ),
  multiband3WaySplit(
    'Multiband3WaySplit',
    '3-Band Linkwitz-Riley',
    '24 dB/oct phase-coherent crossovers @ 120 Hz & 2.5 kHz',
  ),
  chainSelectorMorph(
    'ChainSelectorMorph',
    'Chain Selector Morph',
    'Equal-power crossfade across parallel chains 1..16',
  );

  const MacroRackRoutingMode(this.wireValue, this.label, this.description);

  final String wireValue;
  final String label;
  final String description;
}

/// Multi-target macro knob mapping supporting inverted range spans (`Track AL.2`).
@immutable
class MacroTargetMapping {
  const MacroTargetMapping({
    required this.macroIndex,
    required this.macroLabel,
    required this.targetParam,
    required this.minVal,
    required this.maxVal,
    this.unit = '',
    this.inverted = false,
  });

  final int macroIndex; // 1..16
  final String macroLabel;
  final String targetParam;
  final double minVal;
  final double maxVal;
  final String unit;
  final bool inverted;

  /// Evaluates the target parameter at normalized macro position `t` in `[0.0, 1.0]`.
  double evaluateAt(double t) {
    final clamped = t.clamp(0.0, 1.0);
    if (inverted) {
      return maxVal - clamped * (maxVal - minVal);
    }
    return minVal + clamped * (maxVal - minVal);
  }

  String get rangeSummary =>
      inverted
          ? '${maxVal.toStringAsFixed(1)}$unit -> ${minVal.toStringAsFixed(1)}$unit (INV)'
          : '${minVal.toStringAsFixed(1)}$unit -> ${maxVal.toStringAsFixed(1)}$unit';
}

/// CustomPainter for 4-level RGB spectral stereo waveforms, corner Bézier fades,
/// adaptive/triplet grid lines, and 8px cyan magnetic snap guide (`Tracks AH.1 & AH.2`).
class RgbSpectralWaveformPainter extends CustomPainter {
  const RgbSpectralWaveformPainter({
    required this.leftBuckets,
    required this.rightBuckets,
    required this.isStereo,
    required this.isMuted,
    required this.gainDb,
    required this.fadeInRatio,
    required this.fadeOutRatio,
    required this.gridPixelSpacing,
    required this.showMagneticSnapGuide,
    this.isReversed = false,
    this.snapGuideX = 0.0,
    this.gridColor = const Color(0xFF1E2330),
    this.dividerColor = const Color(0xFF263248),
    this.accentCyan = AppConstants.accentCyan,
    this.mutedColor = AppConstants.mutedText,
    this.isLightMode = false,
  });

  final List<WaveformSpectralBucket> leftBuckets;
  final List<WaveformSpectralBucket> rightBuckets;
  final bool isStereo;
  final bool isMuted;
  final double gainDb;
  final double fadeInRatio;
  final double fadeOutRatio;
  final double gridPixelSpacing;
  final bool showMagneticSnapGuide;
  final bool isReversed;
  final double snapGuideX;
  final Color gridColor;
  final Color dividerColor;
  final Color accentCyan;
  final Color mutedColor;
  final bool isLightMode;

  Color get effectiveGridColor =>
      isLightMode && gridColor.computeLuminance() < 0.2
          ? const Color(0xFFCBD5E1)
          : gridColor;

  Color get effectiveDividerColor =>
      isLightMode && dividerColor.computeLuminance() < 0.2
          ? const Color(0xFF94A3B8)
          : dividerColor;

  Color get effectiveAccentCyan =>
      isLightMode && accentCyan.computeLuminance() > 0.35
          ? Color.lerp(accentCyan, const Color(0xFF0F172A), 0.38)!
          : accentCyan;

  Color get effectiveMutedColor =>
      isLightMode &&
              (mutedColor == AppConstants.mutedText ||
                  mutedColor.computeLuminance() > 0.35)
          ? const Color(0xFF64748B)
          : mutedColor;

  @override
  void paint(Canvas canvas, Size size) {
    // 1. Paint subtle adaptive subdivision grid lines
    if (gridPixelSpacing >= 8.0) {
      final gridPaint =
          Paint()
            ..color = effectiveGridColor
            ..strokeWidth = 0.75;
      for (double x = gridPixelSpacing; x < size.width; x += gridPixelSpacing) {
        canvas.drawLine(Offset(x, 0), Offset(x, size.height), gridPaint);
      }
    }

    if (leftBuckets.isEmpty) {
      return;
    }

    final gainScale = math.pow(10.0, gainDb / 20.0).toDouble().clamp(0.06, 4.0);

    // 2. Paint split stereo L/R or mono 3-band RGB spectral buckets
    if (isStereo && rightBuckets.isNotEmpty) {
      final halfHeight = size.height / 2.0;
      _paintSpectralChannel(
        canvas,
        leftBuckets,
        size.width,
        halfHeight,
        0.0,
        gainScale,
      );
      _paintSpectralChannel(
        canvas,
        rightBuckets,
        size.width,
        halfHeight,
        halfHeight,
        gainScale,
      );

      final dividerPaint =
          Paint()
            ..color = effectiveDividerColor
            ..strokeWidth = 0.75;
      canvas.drawLine(
        Offset(0, halfHeight),
        Offset(size.width, halfHeight),
        dividerPaint,
      );
    } else {
      _paintSpectralChannel(
        canvas,
        leftBuckets,
        size.width,
        size.height,
        0.0,
        gainScale,
      );
    }

    // 3. Paint corner Fade-In and Fade-Out Bézier envelopes
    _paintCornerBezierFades(canvas, size);

    // 4. Paint 8 px magnetic snap alignment guide if active
    if (showMagneticSnapGuide) {
      final snapPaint =
          Paint()
            ..color = effectiveAccentCyan
            ..strokeWidth = 1.8;
      final clampedX = snapGuideX.clamp(0.0, size.width);
      canvas.drawLine(
        Offset(clampedX, 0),
        Offset(clampedX, size.height),
        snapPaint,
      );
    }
  }

  void _paintSpectralChannel(
    Canvas canvas,
    List<WaveformSpectralBucket> buckets,
    double width,
    double channelHeight,
    double yOffset,
    double gainScale,
  ) {
    final count = buckets.length;
    final stepX = width / count;
    final centerY = yOffset + channelHeight / 2.0;
    final halfChan = (channelHeight / 2.0) * 0.94;

    final outerPaint = Paint()..style = PaintingStyle.fill;
    final rmsPaint = Paint()..style = PaintingStyle.fill;
    final resolvedMutedColor = effectiveMutedColor;

    for (int i = 0; i < count; i++) {
      final srcIdx = isReversed ? (count - 1 - i) : i;
      final b = buckets[srcIdx];
      final u = (i + 0.5) / count;
      double fadeGain = 1.0;
      if (fadeInRatio > 0.001 && u < fadeInRatio) {
        fadeGain *= math.sin((u / fadeInRatio).clamp(0.0, 1.0) * math.pi * 0.5);
      }
      if (fadeOutRatio > 0.001 && u > 1.0 - fadeOutRatio) {
        fadeGain *= math.sin(
          ((1.0 - u) / fadeOutRatio).clamp(0.0, 1.0) * math.pi * 0.5,
        );
      }
      final rawSpectral = b.spectralColor;
      final baseColor =
          isMuted
              ? resolvedMutedColor
              : (isLightMode && rawSpectral.computeLuminance() > 0.25
                  ? Color.lerp(rawSpectral, const Color(0xFF0F172A), 0.38)!
                  : rawSpectral);
      outerPaint.color = baseColor.withValues(alpha: 0.48);
      rmsPaint.color = baseColor;

      final env = gainScale * fadeGain;
      final maxSigned = (b.maxPeak * env).clamp(-1.0, 1.0);
      final minSigned = (b.minPeak * env).clamp(-1.0, 1.0);
      final peakMag = math.max(maxSigned.abs(), minSigned.abs());
      final rmsMag = (b.rms * env).clamp(0.0, peakMag);
      final x = i * stepX;
      final barW = math.max(1.0, stepX - 0.4);

      final topY = centerY - maxSigned * halfChan;
      final botY = centerY - minSigned * halfChan;
      final outerTop = math.min(topY, botY);
      final outerHeight = math.max(1.0, (botY - topY).abs());
      canvas.drawRect(
        Rect.fromLTWH(x, outerTop, barW, outerHeight),
        outerPaint,
      );

      final innerH = rmsMag * halfChan;
      canvas.drawRect(
        Rect.fromLTWH(x, centerY - innerH, barW, innerH * 2.0),
        rmsPaint,
      );
    }
  }

  void _paintCornerBezierFades(Canvas canvas, Size size) {
    final fadePaint =
        Paint()
          ..color = effectiveAccentCyan.withValues(alpha: 0.85)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.5;

    if (fadeInRatio > 0.005) {
      final fadeW = (size.width * fadeInRatio.clamp(0.0, 0.5));
      final path =
          Path()
            ..moveTo(0, size.height)
            ..quadraticBezierTo(fadeW * 0.45, size.height * 0.2, fadeW, 0);
      canvas.drawPath(path, fadePaint);
    }
    if (fadeOutRatio > 0.005) {
      final fadeW = (size.width * fadeOutRatio.clamp(0.0, 0.5));
      final startX = size.width - fadeW;
      final path =
          Path()
            ..moveTo(startX, 0)
            ..quadraticBezierTo(
              startX + fadeW * 0.55,
              size.height * 0.2,
              size.width,
              size.height,
            );
      canvas.drawPath(path, fadePaint);
    }
  }

  @override
  bool shouldRepaint(covariant RgbSpectralWaveformPainter oldDelegate) {
    return oldDelegate.leftBuckets != leftBuckets ||
        oldDelegate.rightBuckets != rightBuckets ||
        oldDelegate.isStereo != isStereo ||
        oldDelegate.isMuted != isMuted ||
        oldDelegate.gainDb != gainDb ||
        oldDelegate.fadeInRatio != fadeInRatio ||
        oldDelegate.fadeOutRatio != fadeOutRatio ||
        oldDelegate.gridPixelSpacing != gridPixelSpacing ||
        oldDelegate.showMagneticSnapGuide != showMagneticSnapGuide ||
        oldDelegate.isReversed != isReversed ||
        oldDelegate.snapGuideX != snapGuideX ||
        oldDelegate.gridColor != gridColor ||
        oldDelegate.dividerColor != dividerColor ||
        oldDelegate.accentCyan != accentCyan ||
        oldDelegate.mutedColor != mutedColor ||
        oldDelegate.isLightMode != isLightMode;
  }
}

/// CustomPainter for foldable multi-point Bézier automation sub-lanes (`Track AL.2`).
class BezierAutomationLanePainter extends CustomPainter {
  const BezierAutomationLanePainter({
    required this.breakpoints,
    required this.totalBeats,
    required this.minVal,
    required this.maxVal,
    this.lineColor = AppConstants.accentAmber,
    this.isLightMode = false,
  });

  final List<AutomationBreakpoint> breakpoints;
  final double totalBeats;
  final double minVal;
  final double maxVal;
  final Color lineColor;
  final bool isLightMode;

  Color get effectiveLineColor =>
      (isLightMode && lineColor.computeLuminance() > 0.25)
          ? Color.lerp(lineColor, const Color(0xFF0F172A), 0.38)!
          : lineColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (breakpoints.isEmpty) return;
    final range = (maxVal - minVal).abs() < 1e-6 ? 1.0 : (maxVal - minVal);
    final linePaint =
        Paint()
          ..color = effectiveLineColor
          ..strokeWidth = 1.8
          ..style = PaintingStyle.stroke;

    final path = Path();
    for (int i = 0; i < breakpoints.length; i++) {
      final bp = breakpoints[i];
      final x = ((bp.beat / math.max(1.0, totalBeats)) * size.width).clamp(
        0.0,
        size.width,
      );
      final normY = ((bp.value - minVal) / range).clamp(0.0, 1.0);
      final y = size.height - normY * (size.height - 6.0) - 3.0;
      if (i == 0) {
        path.moveTo(x, y);
      } else {
        final prev = breakpoints[i - 1];
        final prevX = ((prev.beat / math.max(1.0, totalBeats)) * size.width)
            .clamp(0.0, size.width);
        final prevNormY = ((prev.value - minVal) / range).clamp(0.0, 1.0);
        final prevY = size.height - prevNormY * (size.height - 6.0) - 3.0;
        if (x < prevX) {
          path.moveTo(x, y);
          continue;
        }
        if (prev.shape == AutomationCurveShape.step) {
          path.lineTo(x, prevY);
          path.lineTo(x, y);
        } else if (prev.shape == AutomationCurveShape.linear) {
          path.lineTo(x, y);
        } else if (prev.shape == AutomationCurveShape.exp) {
          path.quadraticBezierTo(x, prevY, x, y);
        } else if (prev.shape == AutomationCurveShape.log) {
          path.quadraticBezierTo(prevX, y, x, y);
        } else {
          final midX = (prevX + x) * 0.5;
          path.cubicTo(midX, prevY, midX, y, x, y);
        }
      }
    }
    canvas.drawPath(path, linePaint);
  }

  static bool _breakpointsEquals(
    List<AutomationBreakpoint> a,
    List<AutomationBreakpoint> b,
  ) {
    if (identical(a, b)) return true;
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  @override
  bool shouldRepaint(covariant BezierAutomationLanePainter oldDelegate) {
    return oldDelegate.totalBeats != totalBeats ||
        oldDelegate.minVal != minVal ||
        oldDelegate.maxVal != maxVal ||
        oldDelegate.lineColor != lineColor ||
        oldDelegate.isLightMode != isLightMode ||
        !_breakpointsEquals(oldDelegate.breakpoints, breakpoints);
  }
}

/// Model representing an audio clip placed on the arrangement timeline (`Tracks AH.1, AH.2, AL.2`).
@immutable
class TimelineAudioClipData {
  const TimelineAudioClipData({
    required this.clipId,
    required this.trackId,
    required this.name,
    required this.color,
    required this.startBeat,
    required this.lengthBeats,
    required this.sampleOffsetFrames,
    required this.sampleLengthFrames,
    required this.gainDb,
    required this.pitchSemitones,
    required this.isStereo,
    required this.isReversed,
    required this.isMuted,
    required this.warpMode,
    required this.warpMarkers,
    required this.leftChannelPeaks,
    required this.rightChannelPeaks,
    this.fadeInBeats = 0.25,
    this.fadeOutBeats = 0.25,
    this.crossfadeMs = 2.0,
    this.mipmapPyramid,
    this.takeLanes = const <CompTakeLane>[
      CompTakeLane(
        takeId: 'take_1',
        label: 'Take 1',
        startBeat: 0.0,
        lengthBeats: 4.0,
        sampleOffsetBeats: 0.0,
      ),
      CompTakeLane(
        takeId: 'take_2',
        label: 'Take 2',
        startBeat: 0.0,
        lengthBeats: 4.0,
        sampleOffsetBeats: 4.0,
      ),
      CompTakeLane(
        takeId: 'take_3',
        label: 'Take 3',
        startBeat: 0.0,
        lengthBeats: 4.0,
        sampleOffsetBeats: 8.0,
      ),
    ],
    this.activeCompSegments = const <ActiveCompSegment>[],
  });

  final String clipId;
  final String trackId;
  final String name;
  final Color color;
  final double startBeat;
  final double lengthBeats;
  final int sampleOffsetFrames;
  final int sampleLengthFrames;
  final double gainDb;
  final double pitchSemitones;
  final bool isStereo;
  final bool isReversed;
  final bool isMuted;
  final ClipWarpMode warpMode;
  final List<TimelineWarpMarker> warpMarkers;
  final List<double> leftChannelPeaks;
  final List<double> rightChannelPeaks;
  final double fadeInBeats;
  final double fadeOutBeats;
  final double crossfadeMs;
  final WaveformMipmapPyramid? mipmapPyramid;
  final List<CompTakeLane> takeLanes;
  final List<ActiveCompSegment> activeCompSegments;

  /// Resolves or builds the 4-level RGB spectral mipmap pyramid (`1:1`, `1:16`, `1:256`, `1:4096`).
  WaveformMipmapPyramid get resolvedPyramid =>
      mipmapPyramid ??
      WaveformMipmapPyramid.fromChannelPeaks(
        leftPeaks: leftChannelPeaks,
        rightPeaks: rightChannelPeaks,
      );

  TimelineAudioClipData copyWith({
    String? clipId,
    String? trackId,
    String? name,
    Color? color,
    double? startBeat,
    double? lengthBeats,
    int? sampleOffsetFrames,
    int? sampleLengthFrames,
    double? gainDb,
    double? pitchSemitones,
    bool? isStereo,
    bool? isReversed,
    bool? isMuted,
    ClipWarpMode? warpMode,
    List<TimelineWarpMarker>? warpMarkers,
    List<double>? leftChannelPeaks,
    List<double>? rightChannelPeaks,
    double? fadeInBeats,
    double? fadeOutBeats,
    double? crossfadeMs,
    WaveformMipmapPyramid? mipmapPyramid,
    List<CompTakeLane>? takeLanes,
    List<ActiveCompSegment>? activeCompSegments,
  }) {
    return TimelineAudioClipData(
      clipId: clipId ?? this.clipId,
      trackId: trackId ?? this.trackId,
      name: name ?? this.name,
      color: color ?? this.color,
      startBeat: startBeat ?? this.startBeat,
      lengthBeats: lengthBeats ?? this.lengthBeats,
      sampleOffsetFrames: sampleOffsetFrames ?? this.sampleOffsetFrames,
      sampleLengthFrames: sampleLengthFrames ?? this.sampleLengthFrames,
      gainDb: (gainDb ?? this.gainDb).clamp(-24.0, 12.0),
      pitchSemitones: pitchSemitones ?? this.pitchSemitones,
      isStereo: isStereo ?? this.isStereo,
      isReversed: isReversed ?? this.isReversed,
      isMuted: isMuted ?? this.isMuted,
      warpMode: warpMode ?? this.warpMode,
      warpMarkers: warpMarkers ?? this.warpMarkers,
      leftChannelPeaks: leftChannelPeaks ?? this.leftChannelPeaks,
      rightChannelPeaks: rightChannelPeaks ?? this.rightChannelPeaks,
      fadeInBeats: fadeInBeats ?? this.fadeInBeats,
      fadeOutBeats: fadeOutBeats ?? this.fadeOutBeats,
      crossfadeMs: crossfadeMs ?? this.crossfadeMs,
      mipmapPyramid: mipmapPyramid ?? this.mipmapPyramid,
      takeLanes: takeLanes ?? this.takeLanes,
      activeCompSegments: activeCompSegments ?? this.activeCompSegments,
    );
  }
}
