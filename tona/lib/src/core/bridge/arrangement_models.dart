import 'dart:convert' show utf8;
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show debugPrint;
import 'package:flutter/painting.dart';

import '../protocol/studio_protocol.g.dart';
import 'web_os_file_drop.dart' show isSupportedOsAudioFileName;

export 'web_os_file_drop.dart';

part 'arrangement_models_audio_script_part.dart';

/// Deterministic 32-bit FNV-1a `ClipId` over UTF-8 bytes of `'$trackName:$sourceClipId'`.
int deterministicStudioClipId(String trackName, String sourceClipId) {
  final bytes = utf8.encode('$trackName:$sourceClipId');
  int h = 0x811c9dc5;
  for (final byte in bytes) {
    final x = (h ^ byte).toUnsigned(32);
    final lo = (x & 0xFFFF) * 0x01000193;
    final hi = (((x >>> 16) * 0x01000193) & 0xFFFF) * 0x10000;
    h = (lo + hi).toUnsigned(32);
  }
  return (h % 900000000) + 1;
}

/// Supported automation curve shapes for clips and automation lanes (`Track AS.1`).
enum AutomationCurveShape {
  linear('Linear', 'linear'),
  sCurve('S-Curve', 's_curve'),
  sineLfo('Sine LFO', 'sine_lfo'),
  exponential('Exponential', 'exponential'),
  logarithmic('Logarithmic', 'logarithmic'),
  stepHold('Step/Hold', 'step_hold');

  const AutomationCurveShape(this.label, this.tonaTag);
  final String label;
  final String tonaTag;

  AutomationCurveShape get nextShape {
    final idx = AutomationCurveShape.values.indexOf(this);
    return AutomationCurveShape.values[(idx + 1) %
        AutomationCurveShape.values.length];
  }

  /// Canonical fade-curve tag matching `SPEC.md` §13.3 (`#smooth`, `#lin`, `#exp`).
  String get fadeTonaTag => switch (this) {
    AutomationCurveShape.linear => '#lin',
    AutomationCurveShape.exponential => '#exp',
    _ => '#smooth',
  };

  static AutomationCurveShape? tryParseFadeCurve(String? raw) {
    if (raw == null || raw.trim().isEmpty) return null;
    final clean = raw.trim().toLowerCase().replaceFirst('#', '');
    return switch (clean) {
      'lin' || 'linear' => AutomationCurveShape.linear,
      'exp' || 'exponential' => AutomationCurveShape.exponential,
      'log' || 'logarithmic' => AutomationCurveShape.logarithmic,
      'smooth' ||
      's_curve' ||
      'scurve' ||
      'sine' => AutomationCurveShape.sCurve,
      _ => null,
    };
  }
}

/// Canonical `SPEC.md` §14.2 audio clip warp modes (`#off`, `#beats`, `#complex`, `#complex_pro`).
enum ArrangementClipWarpMode {
  off('Off', '#off', 'OFF'),
  beats('Beats', '#beats', 'BEATS'),
  complex('Complex', '#complex', 'CPLX'),
  complexPro('Complex Pro', '#complex_pro', 'PRO');

  const ArrangementClipWarpMode(this.label, this.tonaTag, this.compactBadge);
  final String label;
  final String tonaTag;
  final String compactBadge;

  bool get isEnabled => this != ArrangementClipWarpMode.off;

  static ArrangementClipWarpMode fromWire(
    String? raw, {
    ArrangementClipWarpMode fallback = ArrangementClipWarpMode.beats,
  }) {
    if (raw == null || raw.trim().isEmpty) return fallback;
    final clean = raw
        .trim()
        .toLowerCase()
        .replaceFirst('#', '')
        .replaceFirst(':', '');
    return switch (clean) {
      'off' || 'false' => ArrangementClipWarpMode.off,
      'beats' || 'true' => ArrangementClipWarpMode.beats,
      'complex' => ArrangementClipWarpMode.complex,
      'complex_pro' || 'complexpro' => ArrangementClipWarpMode.complexPro,
      _ => fallback,
    };
  }
}

/// Signed stereo min/max peak summary for one zoom-LOD mipmap pyramid bucket.
final class SignedStereoPeakBucket {
  const SignedStereoPeakBucket({
    required this.minL,
    required this.maxL,
    required this.minR,
    required this.maxR,
  });

  final double minL;
  final double maxL;
  final double minR;
  final double maxR;
}

/// Multi-LOD signed stereo waveform pyramid matching Rust `MipmapWaveformPyramid` (`1:16`, `1:256`, `1:4096`).
final class ClipWaveformPyramidData {
  const ClipWaveformPyramidData({
    required this.sampleRate,
    required this.totalFrames,
    required this.channels,
    required this.detail16,
    required this.mid256,
    required this.overview4096,
  });

  final double sampleRate;
  final int totalFrames;
  final int channels;
  final List<SignedStereoPeakBucket> detail16;
  final List<SignedStereoPeakBucket> mid256;
  final List<SignedStereoPeakBucket> overview4096;

  bool get isStereo => channels >= 2;
  bool get isEmpty =>
      detail16.isEmpty && mid256.isEmpty && overview4096.isEmpty;
  double get durationSeconds =>
      sampleRate > 0.0 ? totalFrames / sampleRate : 0.0;

  /// Selects the optimal LOD bucket list for `samplesPerPixel`, mirroring Rust
  /// `MipmapWaveformPyramid::select_level_for_zoom`.
  List<SignedStereoPeakBucket> selectBucketsForZoom({
    required double samplesPerPixel,
  }) {
    if (samplesPerPixel >= 4096.0 && overview4096.isNotEmpty) {
      return overview4096;
    }
    if (samplesPerPixel >= 256.0 && mid256.isNotEmpty) {
      return mid256;
    }
    if (detail16.isNotEmpty) return detail16;
    if (mid256.isNotEmpty) return mid256;
    return overview4096;
  }

  /// Downsamples to a compact magnitude peak array (`<= maxBins`).
  List<double> toOverviewPeaks({int maxBins = 64}) {
    final src =
        mid256.isNotEmpty
            ? mid256
            : (detail16.isNotEmpty ? detail16 : overview4096);
    if (src.isEmpty || maxBins <= 0) return const <double>[];
    final bins = math.min(src.length, maxBins);
    final out = List<double>.filled(bins, 0.0);
    for (int b = 0; b < bins; b++) {
      final start = (b * src.length) ~/ bins;
      final end = math.min(
        src.length,
        math.max(start + 1, ((b + 1) * src.length) ~/ bins),
      );
      double peak = 0.0;
      for (int i = start; i < end; i++) {
        final item = src[i];
        final mag = math.max(
          math.max(item.minL.abs(), item.maxL.abs()),
          math.max(item.minR.abs(), item.maxR.abs()),
        );
        if (mag > peak) peak = mag;
      }
      out[b] = peak.clamp(0.0, 1.0);
    }
    return out;
  }

  static List<SignedStereoPeakBucket> _decimate(
    List<SignedStereoPeakBucket> src,
    int factor,
  ) {
    if (src.isEmpty) return const <SignedStereoPeakBucket>[];
    final out = <SignedStereoPeakBucket>[];
    for (int i = 0; i < src.length; i += factor) {
      final end = math.min(src.length, i + factor);
      double minL = 1.0, maxL = -1.0, minR = 1.0, maxR = -1.0;
      for (int j = i; j < end; j++) {
        final b = src[j];
        if (b.minL < minL) minL = b.minL;
        if (b.maxL > maxL) maxL = b.maxL;
        if (b.minR < minR) minR = b.minR;
        if (b.maxR > maxR) maxR = b.maxR;
      }
      out.add(
        SignedStereoPeakBucket(minL: minL, maxL: maxL, minR: minR, maxR: maxR),
      );
    }
    return out;
  }

  /// Builds a 3-level signed stereo pyramid (`1:16`, `1:256`, `1:4096`) from interleaved PCM.
  factory ClipWaveformPyramidData.fromInterleavedPcm(
    Float32List pcm, {
    required int channels,
    required double sampleRate,
  }) {
    final ch = math.max(1, channels);
    final totalFrames = pcm.length ~/ ch;
    if (totalFrames <= 0) {
      return ClipWaveformPyramidData(
        sampleRate: sampleRate > 0.0 ? sampleRate : 44100.0,
        totalFrames: 0,
        channels: ch,
        detail16: const <SignedStereoPeakBucket>[],
        mid256: const <SignedStereoPeakBucket>[],
        overview4096: const <SignedStereoPeakBucket>[],
      );
    }
    final detail = <SignedStereoPeakBucket>[];
    for (int f = 0; f < totalFrames; f += 16) {
      final end = math.min(totalFrames, f + 16);
      double minL = 1.0, maxL = -1.0, minR = 1.0, maxR = -1.0;
      for (int i = f; i < end; i++) {
        final base = i * ch;
        final l = pcm[base].clamp(-1.0, 1.0);
        final r = (ch >= 2 ? pcm[base + 1] : pcm[base]).clamp(-1.0, 1.0);
        if (l < minL) minL = l;
        if (l > maxL) maxL = l;
        if (r < minR) minR = r;
        if (r > maxR) maxR = r;
      }
      detail.add(
        SignedStereoPeakBucket(minL: minL, maxL: maxL, minR: minR, maxR: maxR),
      );
    }
    final mid = _decimate(detail, 16);
    final overview = _decimate(mid, 16);
    return ClipWaveformPyramidData(
      sampleRate: sampleRate > 0.0 ? sampleRate : 44100.0,
      totalFrames: totalFrames,
      channels: ch,
      detail16: detail,
      mid256: mid,
      overview4096: overview,
    );
  }

  /// Decodes WAV bytes and builds a real signed stereo pyramid, or returns `null` if non-WAV.
  static ClipWaveformPyramidData? tryFromWavBytes(Uint8List wavBytes) {
    try {
      final decoded = DecodedWavAudio.fromBytes(wavBytes);
      if (decoded.left.isEmpty || decoded.sampleRate <= 0) return null;
      final frames = decoded.left.length;
      final stereo = decoded.channels >= 2 && decoded.right.length == frames;
      final pcm = Float32List(frames * (stereo ? 2 : 1));
      if (stereo) {
        for (int i = 0; i < frames; i++) {
          pcm[i * 2] = decoded.left[i];
          pcm[i * 2 + 1] = decoded.right[i];
        }
      } else {
        for (int i = 0; i < frames; i++) {
          pcm[i] = decoded.left[i];
        }
      }
      return ClipWaveformPyramidData.fromInterleavedPcm(
        pcm,
        channels: stereo ? 2 : 1,
        sampleRate: decoded.sampleRate.toDouble(),
      );
    } on FormatException {
      return null;
    } on RangeError {
      return null;
    }
  }

  static List<SignedStereoPeakBucket> _parseCompactBucketList(Object? raw) {
    if (raw is! List<dynamic>) return const <SignedStereoPeakBucket>[];
    final out = <SignedStereoPeakBucket>[];
    for (final item in raw) {
      if (item is Map<String, dynamic>) {
        out.add(
          SignedStereoPeakBucket(
            minL: (item['min_l'] as num?)?.toDouble() ?? 0.0,
            maxL: (item['max_l'] as num?)?.toDouble() ?? 0.0,
            minR: (item['min_r'] as num?)?.toDouble() ?? 0.0,
            maxR: (item['max_r'] as num?)?.toDouble() ?? 0.0,
          ),
        );
      }
    }
    return out;
  }

  static List<SignedStereoPeakBucket> _pairEngineChannelLevels(
    Object? leftRaw,
    Object? rightRaw,
  ) {
    if (leftRaw is! List<dynamic>) return const <SignedStereoPeakBucket>[];
    final rightList = rightRaw is List<dynamic> ? rightRaw : leftRaw;
    final out = <SignedStereoPeakBucket>[];
    for (int i = 0; i < leftRaw.length; i++) {
      final l = leftRaw[i];
      if (l is! Map<String, dynamic>) continue;
      final rRaw = i < rightList.length ? rightList[i] : l;
      final r = rRaw is Map<String, dynamic> ? rRaw : l;
      out.add(
        SignedStereoPeakBucket(
          minL: (l['min_peak'] as num?)?.toDouble() ?? 0.0,
          maxL: (l['max_peak'] as num?)?.toDouble() ?? 0.0,
          minR: (r['min_peak'] as num?)?.toDouble() ?? 0.0,
          maxR: (r['max_peak'] as num?)?.toDouble() ?? 0.0,
        ),
      );
    }
    return out;
  }

  /// Parses either `CompactClipWaveformPyramid` JSON or `MipmapWaveformPyramid` JSON from Rust.
  static ClipWaveformPyramidData? tryFromRustJson(Object? raw) {
    if (raw is! Map<String, dynamic>) return null;
    final sr = (raw['sample_rate'] as num?)?.toDouble() ?? 44100.0;
    final totalFrames = (raw['total_frames'] as num?)?.toInt() ?? 0;
    if (raw.containsKey('detail_16') || raw.containsKey('mid_256')) {
      final channels = (raw['channels'] as num?)?.toInt() ?? 1;
      final detail = _parseCompactBucketList(raw['detail_16']);
      final mid = _parseCompactBucketList(raw['mid_256']);
      final overview = _parseCompactBucketList(raw['overview_4096']);
      if (detail.isEmpty && mid.isEmpty && overview.isEmpty) return null;
      return ClipWaveformPyramidData(
        sampleRate: sr,
        totalFrames: totalFrames,
        channels: channels,
        detail16: detail,
        mid256: mid,
        overview4096: overview,
      );
    }
    final channelsList = raw['channels'];
    if (channelsList is List<dynamic> && channelsList.isNotEmpty) {
      final leftMap = channelsList[0];
      if (leftMap is! Map<String, dynamic>) return null;
      final rightMap =
          channelsList.length > 1 && channelsList[1] is Map<String, dynamic>
              ? channelsList[1] as Map<String, dynamic>
              : leftMap;
      final detail = _pairEngineChannelLevels(
        leftMap['level1_16'],
        rightMap['level1_16'],
      );
      final mid = _pairEngineChannelLevels(
        leftMap['level2_256'],
        rightMap['level2_256'],
      );
      final overview = _pairEngineChannelLevels(
        leftMap['level3_4096'],
        rightMap['level3_4096'],
      );
      if (detail.isEmpty && mid.isEmpty && overview.isEmpty) return null;
      return ClipWaveformPyramidData(
        sampleRate: sr,
        totalFrames: totalFrames,
        channels: channelsList.length,
        detail16: detail,
        mid256: mid,
        overview4096: overview,
      );
    }
    return null;
  }
}

/// Normalized path cache of decoded [ClipWaveformPyramidData] instances shared across timeline clips.
abstract final class ClipWaveformPyramidCache {
  static final Map<String, ClipWaveformPyramidData> _byKey =
      <String, ClipWaveformPyramidData>{};

  static List<String> _keysFor(String rawPath) {
    final clean = rawPath.trim().replaceAll('"', '');
    if (clean.isEmpty) return const <String>[];
    final lower = clean.toLowerCase();
    final base = audioSampleBasename(lower);
    final keys = <String>[lower];
    for (final prefix in const <String>['samples/', 'audio/', './']) {
      if (lower.startsWith(prefix)) {
        keys.add(lower.substring(prefix.length));
      }
    }
    if (base.isNotEmpty && !keys.contains(base)) {
      keys.add(base);
    }
    return keys;
  }

  static void put(String samplePath, ClipWaveformPyramidData pyramid) {
    if (pyramid.isEmpty) return;
    for (final key in _keysFor(samplePath)) {
      _byKey[key] = pyramid;
    }
  }

  static ClipWaveformPyramidData? lookup(String? samplePath) {
    if (samplePath == null || samplePath.trim().isEmpty) return null;
    for (final key in _keysFor(samplePath)) {
      final hit = _byKey[key];
      if (hit != null) return hit;
    }
    return null;
  }

  static void clear() => _byKey.clear();
}

/// Tempo and meter node on the master tempo automation track (`Track AS.1`).
class TempoAutomationNode {
  const TempoAutomationNode({
    required this.beat,
    required this.bpm,
    this.timeSignature = '4/4',
    this.isRamp = false,
  });

  final double beat;
  final double bpm;
  final String timeSignature;
  final bool isRamp;

  TempoAutomationNode copyWith({
    double? beat,
    double? bpm,
    String? timeSignature,
    bool? isRamp,
  }) => TempoAutomationNode(
    beat: beat ?? this.beat,
    bpm: bpm ?? this.bpm,
    timeSignature: timeSignature ?? this.timeSignature,
    isRamp: isRamp ?? this.isRamp,
  );
}

/// Collaborative comment/cue marker pin anchored to timeline beat position (`Track AS.1`).
class TimelineCommentPinData {
  const TimelineCommentPinData({
    required this.pinId,
    this.trackId = 'main',
    required this.startBeat,
    double? durationBeats,
    double? endBeat,
    this.authorPeerId = '',
    String? authorDisplayName,
    String? authorName,
    this.authorColorHex = '#5B9BD5',
    Color? color,
    this.commentText = '',
    this.suggestedTonaScript = '',
    this.isResolved = false,
  }) : durationBeats =
           durationBeats ??
           ((endBeat != null && endBeat > startBeat)
               ? endBeat - startBeat
               : 4.0),
       authorDisplayName = authorDisplayName ?? authorName ?? 'Producer',
       color = color ?? const Color(0xFF5B9BD5);

  final String pinId;
  final String trackId;
  final double startBeat;
  final double durationBeats;
  final String authorPeerId;
  final String authorDisplayName;
  final String authorColorHex;
  final String commentText;
  final String suggestedTonaScript;
  final bool isResolved;
  final Color color;

  double get endBeat => startBeat + durationBeats;
  String get authorName => authorDisplayName;
  String get text => commentText;
}

/// Presentation block representing an audio/MIDI clip on the arrangement timeline (`Track AS.1`).
class ArrangementClipBlock {
  const ArrangementClipBlock({
    required this.clipId,
    required this.trackId,
    this.label = '',
    double startBeat = 0.0,
    double lengthBeats = 4.0,
    double loopLengthBeats = 4.0,
    this.polymeterBadge = '',
    this.isAudioClip = false,
    this.isMuted = false,
    double fadeInBeats = 0.0,
    double fadeOutBeats = 0.0,
    this.gainDb = 0.0,
    this.slipOffsetBeats = 0.0,
    this.curveShape = AutomationCurveShape.sCurve,
    this.curveTension = 0.35,
    this.automationPoints = const <Offset>[],
    this.previewSteps = const <double>[],
    this.notes,
    this.audioPeaks,
    this.samplePath,
    this.sampleDisplayName,
    this.warpMode = ArrangementClipWarpMode.beats,
    this.clipBpm,
    this.pitchSemitones = 0.0,
    this.isReversed = false,
    bool? loopEnabled,
    this.fadeInCurve,
    this.fadeOutCurve,
    this.waveformPyramid,
    this.sourceDurationBeats,
    this.colorHex,
    String? name,
    double? durationBeats,
    double? tension,
  }) : startBeat = startBeat < 0.0 ? 0.0 : startBeat,
       lengthBeats =
           lengthBeats <= 0.0
               ? 0.25
               : (lengthBeats < 0.0625 ? 0.0625 : lengthBeats),
       loopLengthBeats =
           loopLengthBeats <= 0.0
               ? 0.25
               : (loopLengthBeats < 0.0625 ? 0.0625 : loopLengthBeats),
       fadeInBeats = fadeInBeats < 0.0 ? 0.0 : fadeInBeats,
       fadeOutBeats = fadeOutBeats < 0.0 ? 0.0 : fadeOutBeats,
       loopEnabled = loopEnabled ?? !isAudioClip,
       name = name ?? label,
       durationBeats =
           durationBeats ??
           (lengthBeats <= 0.0
               ? 0.25
               : (lengthBeats < 0.0625 ? 0.0625 : lengthBeats)),
       tension = tension ?? curveTension;

  final String clipId;
  final String trackId;
  final String label;
  final String name;
  final double startBeat;
  final double lengthBeats;
  final double durationBeats;
  final String polymeterBadge;
  final double loopLengthBeats;
  final bool isAudioClip;
  final bool isMuted;
  final double fadeInBeats;
  final double fadeOutBeats;
  final double gainDb;
  final double slipOffsetBeats;
  final AutomationCurveShape curveShape;
  final double curveTension;
  final double tension;
  final List<Offset> automationPoints;
  final List<double> previewSteps;
  final List<NoteEntry>? notes;
  final List<double>? audioPeaks;
  final String? samplePath;
  final String? sampleDisplayName;
  final ArrangementClipWarpMode warpMode;
  final double? clipBpm;
  final double pitchSemitones;
  final bool isReversed;
  final bool loopEnabled;
  final AutomationCurveShape? fadeInCurve;
  final AutomationCurveShape? fadeOutCurve;
  final ClipWaveformPyramidData? waveformPyramid;
  final double? sourceDurationBeats;
  final String? colorHex;

  double get endBeat => startBeat + lengthBeats;

  ArrangementClipBlock copyWith({
    String? clipId,
    String? trackId,
    String? label,
    double? startBeat,
    double? lengthBeats,
    double? loopLengthBeats,
    String? polymeterBadge,
    bool? isAudioClip,
    bool? isMuted,
    double? fadeInBeats,
    double? fadeOutBeats,
    double? gainDb,
    double? slipOffsetBeats,
    AutomationCurveShape? curveShape,
    double? curveTension,
    List<Offset>? automationPoints,
    List<double>? previewSteps,
    List<NoteEntry>? notes,
    List<double>? audioPeaks,
    String? samplePath,
    String? sampleDisplayName,
    ArrangementClipWarpMode? warpMode,
    double? clipBpm,
    double? pitchSemitones,
    bool? isReversed,
    bool? loopEnabled,
    AutomationCurveShape? fadeInCurve,
    AutomationCurveShape? fadeOutCurve,
    ClipWaveformPyramidData? waveformPyramid,
    double? sourceDurationBeats,
    String? colorHex,
    String? name,
    double? durationBeats,
    double? tension,
  }) {
    final effectiveLabel = label ?? name ?? this.label;
    final effectiveLength = lengthBeats ?? durationBeats ?? this.lengthBeats;
    final effectiveTension = curveTension ?? tension ?? this.curveTension;
    return ArrangementClipBlock(
      clipId: clipId ?? this.clipId,
      trackId: trackId ?? this.trackId,
      label: effectiveLabel,
      startBeat: startBeat ?? this.startBeat,
      lengthBeats: effectiveLength,
      loopLengthBeats: loopLengthBeats ?? this.loopLengthBeats,
      polymeterBadge: polymeterBadge ?? this.polymeterBadge,
      isAudioClip: isAudioClip ?? this.isAudioClip,
      isMuted: isMuted ?? this.isMuted,
      fadeInBeats: fadeInBeats ?? this.fadeInBeats,
      fadeOutBeats: fadeOutBeats ?? this.fadeOutBeats,
      gainDb: gainDb ?? this.gainDb,
      slipOffsetBeats: slipOffsetBeats ?? this.slipOffsetBeats,
      curveShape: curveShape ?? this.curveShape,
      curveTension: effectiveTension,
      automationPoints: automationPoints ?? this.automationPoints,
      previewSteps: previewSteps ?? this.previewSteps,
      notes: notes ?? this.notes,
      audioPeaks: audioPeaks ?? this.audioPeaks,
      samplePath: samplePath ?? this.samplePath,
      sampleDisplayName: sampleDisplayName ?? this.sampleDisplayName,
      warpMode: warpMode ?? this.warpMode,
      clipBpm: clipBpm ?? this.clipBpm,
      pitchSemitones: pitchSemitones ?? this.pitchSemitones,
      isReversed: isReversed ?? this.isReversed,
      loopEnabled: loopEnabled ?? this.loopEnabled,
      fadeInCurve: fadeInCurve ?? this.fadeInCurve,
      fadeOutCurve: fadeOutCurve ?? this.fadeOutCurve,
      waveformPyramid: waveformPyramid ?? this.waveformPyramid,
      sourceDurationBeats: sourceDurationBeats ?? this.sourceDurationBeats,
      colorHex: colorHex ?? this.colorHex,
      name: effectiveLabel,
      durationBeats: effectiveLength,
      tension: effectiveTension,
    );
  }

  Map<String, Object?> toJson() => <String, Object?>{
    'clip_id': clipId,
    'track_id': trackId,
    'label': label,
    'start_beat': startBeat,
    'length_beats': lengthBeats,
    'loop_length_beats': loopLengthBeats,
    'is_midi': !isAudioClip,
    'muted': isMuted,
    'fade_in_beats': fadeInBeats,
    'fade_out_beats': fadeOutBeats,
    'gain_db': gainDb,
    'slip_offset_beats': slipOffsetBeats,
    'curve_shape': curveShape.tonaTag,
    'curve_tension': curveTension,
    if (colorHex != null) 'color_hex': colorHex,
    if (samplePath != null) 'sample_path': samplePath,
    if (sampleDisplayName != null) 'sample_display_name': sampleDisplayName,
  };
}

/// Snapshot entry for Jujutsu (`jj`) revision keyframe timeline (`Track AT.1`).
class JjSnapshotEntry {
  const JjSnapshotEntry({
    required this.changeId,
    required this.commitId,
    required this.author,
    required this.timestampUnixMs,
    required this.description,
    required this.opCount,
    required this.diffSummary,
    this.isKeyframe = false,
  });

  final String changeId;
  final String commitId;
  final String author;
  final int timestampUnixMs;
  final String description;
  final int opCount;
  final String diffSummary;
  final bool isKeyframe;

  String get label => description;
}

/// Semantic merge conflict model across concurrent AST branches (`Track AT.1`).
class StudioMergeConflict {
  const StudioMergeConflict({
    required this.conflictId,
    required this.trackId,
    String? targetProperty,
    String? parameterName,
    String? takeALabel,
    String? sideALabel,
    String? takeACode,
    String? sideAExpression,
    String? takeBLabel,
    String? sideBLabel,
    String? takeBCode,
    String? sideBExpression,
    this.diffSummary = '',
  }) : targetProperty = targetProperty ?? parameterName ?? '',
       takeALabel = takeALabel ?? sideALabel ?? 'Take A',
       takeACode = takeACode ?? sideAExpression ?? '',
       takeBLabel = takeBLabel ?? sideBLabel ?? 'Take B',
       takeBCode = takeBCode ?? sideBExpression ?? '';

  final String conflictId;
  final String trackId;
  final String targetProperty;
  final String takeALabel;
  final String takeACode;
  final String takeBLabel;
  final String takeBCode;
  final String diffSummary;

  String get parameterName => targetProperty;
  String get sideALabel => takeALabel;
  String get sideAExpression => takeACode;
  String get sideBLabel => takeBLabel;
  String get sideBExpression => takeBCode;
}

double _beatsPerBarFromSignatureString(String raw, double fallback) {
  final parts = raw.trim().split('/');
  if (parts.length == 2) {
    final n = int.tryParse(parts[0].trim());
    final d = int.tryParse(parts[1].trim());
    if (n != null && d != null && n > 0 && d > 0) {
      return n * (4.0 / d);
    }
  }
  return fallback > 0.0 ? fallback : 4.0;
}

Map<String, List<ArrangementClipBlock>>? parseArrangementClipsFromMetadata(
  Object? clipsMap, {
  double beatsPerBar = 4.0,
}) {
  if (clipsMap is! Map<Object?, Object?>) return null;
  final bpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
  final result = <String, List<ArrangementClipBlock>>{};
  for (final entry in clipsMap.entries) {
    final tid = entry.key?.toString() ?? '';
    if (tid.isEmpty) continue;
    final rawList = entry.value;
    if (rawList is! List<Object?>) continue;
    final parsedClips = <ArrangementClipBlock>[];
    for (final rawClip in rawList) {
      if (rawClip is! Map<Object?, Object?>) continue;
      final clipId = (rawClip['clip_id'] as String?) ?? '';
      if (clipId.isEmpty) continue;
      final startBar = (rawClip['start_bar'] as num?)?.toDouble() ?? 1.0;
      final lenBars = (rawClip['length_bars'] as num?)?.toDouble() ?? 4.0;
      final loopBars =
          (rawClip['loop_length_bars'] as num?)?.toDouble() ?? lenBars;
      final shapeWire = (rawClip['curve_shape'] as String?) ?? 's_curve';
      final resolvedShape =
          AutomationCurveShape.values
              .where(
                (s) =>
                    s.name == shapeWire ||
                    s.tonaTag == shapeWire ||
                    (shapeWire == 's_curve' &&
                        s == AutomationCurveShape.sCurve),
              )
              .firstOrNull ??
          AutomationCurveShape.sCurve;
      final rawPoints = rawClip['automation_points'];
      final parsedPoints = <Offset>[
        if (rawPoints is List<Object?>)
          for (final pt in rawPoints)
            if (pt is Map<Object?, Object?>)
              Offset(
                ((pt['beat_offset'] as num?)?.toDouble() ?? 0.0).clamp(
                  0.0,
                  1.0,
                ),
                ((pt['normalized_value'] as num?)?.toDouble() ?? 0.5).clamp(
                  0.0,
                  1.0,
                ),
              ),
      ];
      final rawPeaks = rawClip['waveform_peaks'];
      final parsedPeaks = <double>[
        if (rawPeaks is List<Object?>)
          for (final pk in rawPeaks)
            if (pk is num) pk.toDouble(),
      ];
      final rawLabel = (rawClip['label'] as String?) ?? clipId;
      final rawColorHex = (rawClip['color_hex'] as String?)?.trim();
      final colorHex =
          (rawColorHex != null && rawColorHex.isNotEmpty) ? rawColorHex : null;
      final samplePath = rawClip['sample_path'] as String?;
      final sampleDisplayName =
          (rawClip['sample_display_name'] as String?) ??
          (samplePath != null
              ? audioSampleBasename(samplePath)
              : (isSupportedOsAudioFileName(rawLabel)
                  ? audioSampleBasename(rawLabel)
                  : null));
      final isAudio =
          !((rawClip['is_midi'] as bool?) ?? true) ||
          samplePath != null ||
          sampleDisplayName != null;
      final pyramid =
          ClipWaveformPyramidData.tryFromRustJson(
            rawClip['waveform_pyramid'],
          ) ??
          ClipWaveformPyramidCache.lookup(samplePath ?? sampleDisplayName);
      if (pyramid != null && (samplePath ?? sampleDisplayName) != null) {
        ClipWaveformPyramidCache.put(samplePath ?? sampleDisplayName!, pyramid);
      }
      final warpMode = ArrangementClipWarpMode.fromWire(
        (rawClip['warp_mode'] as String?) ?? (rawClip['warp'] as String?),
      );
      final clipBpm =
          (rawClip['clip_bpm'] as num?)?.toDouble() ??
          (rawClip['bpm'] as num?)?.toDouble();
      final pitchSemi = (rawClip['pitch_semitones'] as num?)?.toDouble() ?? 0.0;
      final isRev =
          (rawClip['is_reversed'] as bool?) ??
          (rawClip['reverse'] as bool?) ??
          false;
      final explicitLoopEnabled = rawClip['loop_enabled'] as bool?;
      final fadeInCurve = AutomationCurveShape.tryParseFadeCurve(
        rawClip['fade_in_curve'] as String?,
      );
      final fadeOutCurve = AutomationCurveShape.tryParseFadeCurve(
        rawClip['fade_out_curve'] as String?,
      );
      final effectiveBpm =
          (clipBpm != null && clipBpm > 20.0) ? clipBpm : 120.0;
      final srcDurBeats =
          (pyramid != null && pyramid.durationSeconds > 0.0)
              ? pyramid.durationSeconds * (effectiveBpm / 60.0)
              : null;
      parsedClips.add(
        ArrangementClipBlock(
          clipId: clipId,
          trackId: (rawClip['track_id'] as String?) ?? tid,
          label: rawLabel,
          startBeat: ((startBar - 1.0) * bpb).clamp(0.0, 10000.0),
          lengthBeats: (lenBars * bpb).clamp(0.0625, 10000.0),
          loopLengthBeats: (loopBars * bpb).clamp(0.0625, 10000.0),
          polymeterBadge:
              (rawClip['polymeter_badge'] as String?) ?? '4/4 · 16b',
          isAudioClip: isAudio,
          isMuted: (rawClip['muted'] as bool?) ?? false,
          fadeInBeats: (rawClip['fade_in_beats'] as num?)?.toDouble() ?? 0.0,
          fadeOutBeats: (rawClip['fade_out_beats'] as num?)?.toDouble() ?? 0.0,
          gainDb: (rawClip['gain_db'] as num?)?.toDouble() ?? 0.0,
          slipOffsetBeats:
              (rawClip['slip_offset_beats'] as num?)?.toDouble() ?? 0.0,
          curveShape: fadeInCurve ?? fadeOutCurve ?? resolvedShape,
          curveTension: (rawClip['curve_tension'] as num?)?.toDouble() ?? 0.35,
          automationPoints: parsedPoints,
          previewSteps: parsedPeaks,
          audioPeaks: parsedPeaks.isNotEmpty ? parsedPeaks : null,
          samplePath: samplePath,
          sampleDisplayName: sampleDisplayName,
          warpMode: warpMode,
          clipBpm: clipBpm,
          pitchSemitones: pitchSemi,
          isReversed: isRev,
          loopEnabled: explicitLoopEnabled ?? !isAudio,
          fadeInCurve: fadeInCurve,
          fadeOutCurve: fadeOutCurve,
          waveformPyramid: pyramid,
          sourceDurationBeats: srcDurBeats,
          colorHex: colorHex,
        ),
      );
    }
    result[tid] = parsedClips;
  }
  return result;
}

List<TempoAutomationNode>? parseTempoMapFromMetadata(
  Object? tempoList, {
  double beatsPerBar = 4.0,
}) {
  if (tempoList is! List<Object?> || tempoList.isEmpty) return null;
  final rawNodes = <({double bar, double bpm, String ts, bool isRamp})>[];
  for (final item in tempoList) {
    if (item is Map<Object?, Object?>) {
      final bar = (item['bar'] as num?)?.toDouble() ?? 1.0;
      final bpm = (item['bpm'] as num?)?.toDouble() ?? 128.0;
      final ts = (item['time_signature'] as String?) ?? '4/4';
      final rawCurve =
          ((item['curve_to_next'] as String?) ??
                  (item['curve_shape'] as String?) ??
                  'linear')
              .trim()
              .toLowerCase();
      final isStep = rawCurve == 'step' || rawCurve == '#step';
      rawNodes.add((
        bar: bar,
        bpm: bpm.clamp(20.0, 300.0),
        ts: ts,
        isRamp: !isStep,
      ));
    }
  }
  if (rawNodes.isEmpty) return null;
  rawNodes.sort((a, b) => a.bar.compareTo(b.bar));
  final parsedTempo = <TempoAutomationNode>[];
  double prevBar = 1.0;
  double cumulativeBeat = 0.0;
  double activeBpb = _beatsPerBarFromSignatureString(
    rawNodes.first.ts,
    beatsPerBar,
  );
  for (final node in rawNodes) {
    final effectiveBar = math.max(1.0, node.bar);
    if (effectiveBar > prevBar) {
      cumulativeBeat += (effectiveBar - prevBar) * activeBpb;
      prevBar = effectiveBar;
    }
    activeBpb = _beatsPerBarFromSignatureString(node.ts, activeBpb);
    parsedTempo.add(
      TempoAutomationNode(
        beat: cumulativeBeat.clamp(0.0, 10000.0),
        bpm: node.bpm,
        timeSignature: node.ts,
        isRamp: node.isRamp,
      ),
    );
  }
  return parsedTempo;
}
