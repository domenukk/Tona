part of 'studio_collab_models.dart';

/// 60 FPS real-time audio engine telemetry frame (`RuntimeTelemetryFrame` in `crates/tonalang/src/runtime/live_control.rs`).
@immutable
/// Cached metadata manifest mapping compact binary AudioWorklet `Float32List` slots to track/device names.
final class BinaryTelemetryManifest {
  const BinaryTelemetryManifest({
    this.trackIds = const <String>[],
    this.compressorSlotKeys = const <String>[],
    this.modRoutes =
        const <({String sourceId, String paramId, double depth})>[],
  });

  static const BinaryTelemetryManifest empty = BinaryTelemetryManifest();

  final List<String> trackIds;
  final List<String> compressorSlotKeys;
  final List<({String sourceId, String paramId, double depth})> modRoutes;

  factory BinaryTelemetryManifest.fromJsonString(String? rawJson) {
    if (rawJson == null || rawJson.trim().isEmpty) return empty;
    try {
      final Object? decoded = jsonDecode(rawJson);
      if (decoded is! Map<Object?, Object?>) return empty;
      final rawTracks = decoded['track_ids'];
      final tracks =
          rawTracks is List<Object?>
              ? <String>[
                for (final t in rawTracks)
                  if (t is String && t.isNotEmpty) t,
              ]
              : const <String>[];
      final rawComp = decoded['compressor_slots'];
      final compKeys = <String>[];
      if (rawComp is List<Object?>) {
        for (int i = 0; i < rawComp.length; i++) {
          final slot = rawComp[i];
          if (slot is Map<Object?, Object?>) {
            final sk = slot['slot_key'];
            compKeys.add(sk is String && sk.isNotEmpty ? sk : 'comp_$i');
          } else {
            compKeys.add('comp_$i');
          }
        }
      }
      final rawMods = decoded['mod_routes'];
      final mods = <({String sourceId, String paramId, double depth})>[];
      if (rawMods is List<Object?>) {
        for (int i = 0; i < rawMods.length; i++) {
          final r = rawMods[i];
          if (r is Map<Object?, Object?>) {
            final src =
                r['source_id'] is String ? r['source_id'] as String : 'lfo_$i';
            final node =
                r['target_node'] is String ? r['target_node'] as String : '';
            final param =
                r['target_param'] is String ? r['target_param'] as String : '';
            final depth =
                r['depth'] is num ? (r['depth'] as num).toDouble() : 0.0;
            mods.add((
              sourceId: src,
              paramId:
                  node.isNotEmpty && param.isNotEmpty
                      ? '$node.$param'
                      : 'mod_$i',
              depth: depth,
            ));
          }
        }
      }
      return BinaryTelemetryManifest(
        trackIds: List<String>.unmodifiable(tracks),
        compressorSlotKeys: List<String>.unmodifiable(compKeys),
        modRoutes: List<
          ({String sourceId, String paramId, double depth})
        >.unmodifiable(mods),
      );
    } on Object catch (err) {
      debugPrint('[BinaryTelemetryManifest] Failed to parse manifest: $err');
      return empty;
    }
  }
}

abstract final class _BinaryTelemetryLayout {
  static const int minLegacyLen = 460;
  static const int extendedLen = 768;
  static const int idxCurrentBeat = 0;
  static const int idxBpm = 1;
  static const int idxPeakL = 2;
  static const int idxPeakR = 3;
  static const int idxRms = 4;
  static const int idxLoopLengthBeats = 7;
  static const int idxPhaseCorrelation = 8;
  static const int idxMomentaryLufs = 9;
  static const int idxShortTermLufs = 10;
  static const int idxIntegratedLufs = 11;
  static const int offsetMonoScope = 12;
  static const int scopeLen = 128;
  static const int offsetLeftScope = 140;
  static const int offsetRightScope = 268;
  static const int offsetSpectrum = 396;
  static const int spectrumLen = 64;
  static const int idxTrackMeterCount = 460;
  static const int idxCompGrCount = 461;
  static const int idxModArcCount = 462;
  static const int offsetTrackPeaks = 464;
  static const int maxTrackMeters = 32;
  static const int offsetCompGr = 528;
  static const int maxCompSlots = 16;
  static const int offsetModArcs = 544;
  static const int maxModArcs = 16;
  static const int offsetTrackEqSpectrum = 608;
  static const double lufsFloor = -70.0;
}

class RuntimeTelemetryFrame {
  const RuntimeTelemetryFrame({
    required this.currentBeat,
    required this.bpm,
    required this.isRunning,
    required this.loopLengthBeats,
    required this.activeSection,
    required this.peakL,
    required this.peakR,
    required this.rmsL,
    required this.rmsR,
    required this.phaseCorrelation,
    required this.scopeSamples,
    required this.spectrumBins,
    this.scopeSamplesL = const <double>[],
    this.scopeSamplesR = const <double>[],
    this.activeModulations = const <ModArcTelemetry>[],
    this.trackPeaks = const <String, (double, double)>{},
    this.activeSourceSpans = const <(int, int, double)>[],
    this.cpuLoadPercent = 0.0,
    this.integratedLufs = -70.0,
    this.momentaryLufs = -70.0,
    this.shortTermLufs = -70.0,
    this.compressorGrDb = const <String, double>{},
    this.trackEqSpectrumBins = const <double>[],
  });

  factory RuntimeTelemetryFrame.fromJson(Map<String, dynamic> json) {
    final rawScope =
        (json['scope_samples'] as List<dynamic>?) ?? const <dynamic>[];
    final rawScopeL =
        (json['scope_samples_l'] as List<dynamic>?) ?? const <dynamic>[];
    final rawScopeR =
        (json['scope_samples_r'] as List<dynamic>?) ?? const <dynamic>[];
    final rawSpec =
        (json['spectrum_bins'] as List<dynamic>?) ?? const <dynamic>[];
    final rawMods =
        (json['active_modulations'] as List<dynamic>?) ?? const <dynamic>[];
    final rawSourceSpans =
        (json['active_source_spans'] as List<dynamic>?) ?? const <dynamic>[];
    final parsedSourceSpans = <(int, int, double)>[];
    for (final item in rawSourceSpans) {
      if (item is Map<String, dynamic>) {
        final startByte = (item['start_byte'] as num?)?.toInt() ?? 0;
        final endByte = (item['end_byte'] as num?)?.toInt() ?? 0;
        final untilBeat = (item['until_beat'] as num?)?.toDouble() ?? 0.0;
        if (endByte > startByte) {
          parsedSourceSpans.add((startByte, endByte, untilBeat));
        }
      } else if (item is List && item.length >= 2) {
        final startByte = (item[0] as num?)?.toInt() ?? 0;
        final endByte = (item[1] as num?)?.toInt() ?? 0;
        final untilBeat =
            item.length >= 3 ? ((item[2] as num?)?.toDouble() ?? 0.0) : 0.0;
        if (endByte > startByte) {
          parsedSourceSpans.add((startByte, endByte, untilBeat));
        }
      }
    }
    final rawTrackPeaks = json['track_peaks'] as Map<String, dynamic>?;
    final parsedTrackPeaks = <String, (double, double)>{};
    if (rawTrackPeaks != null) {
      for (final entry in rawTrackPeaks.entries) {
        final v = entry.value;
        if (v is List && v.length >= 2) {
          final l = (v[0] as num?)?.toDouble() ?? 0.0;
          final r = (v[1] as num?)?.toDouble() ?? 0.0;
          parsedTrackPeaks[entry.key] = (l.clamp(0.0, 1.0), r.clamp(0.0, 1.0));
        }
      }
    }
    final parsedMono = rawScope
        .whereType<num>()
        .map((num e) => e.toDouble())
        .toList(growable: false);
    final parsedL =
        rawScopeL.isNotEmpty
            ? rawScopeL
                .whereType<num>()
                .map((num e) => e.toDouble())
                .toList(growable: false)
            : parsedMono;
    final parsedR =
        rawScopeR.isNotEmpty
            ? rawScopeR
                .whereType<num>()
                .map((num e) => e.toDouble())
                .toList(growable: false)
            : parsedMono;
    final rawCompGr = json['compressor_gr_db'] as Map<String, dynamic>?;
    final parsedCompGr = <String, double>{};
    if (rawCompGr != null) {
      for (final entry in rawCompGr.entries) {
        final v = entry.value;
        if (v is num && v.isFinite) {
          parsedCompGr[entry.key] = v.toDouble().clamp(0.0, 48.0);
        }
      }
    }
    final rawTrackEqSpec =
        (json['track_eq_spectrum_bins'] as List<dynamic>?) ?? const <dynamic>[];
    final parsedTrackEqSpec = rawTrackEqSpec
        .whereType<num>()
        .map((num e) => e.toDouble().clamp(0.0, 1.0))
        .toList(growable: false);
    final parsedSpec = rawSpec
        .whereType<num>()
        .map((num e) => e.toDouble())
        .toList(growable: false);
    final parsedIntegratedLufs =
        (json['integrated_lufs'] as num?)?.toDouble() ??
        (json['short_term_lufs'] as num?)?.toDouble() ??
        -70.0;
    final parsedShortTermLufs =
        (json['short_term_lufs'] as num?)?.toDouble() ?? parsedIntegratedLufs;
    final parsedMomentaryLufs =
        (json['momentary_lufs'] as num?)?.toDouble() ?? parsedShortTermLufs;
    return RuntimeTelemetryFrame(
      currentBeat: (json['current_beat'] as num?)?.toDouble() ?? 0.0,
      bpm: (json['bpm'] as num?)?.toDouble() ?? 128.0,
      isRunning: (json['is_running'] as bool?) ?? true,
      loopLengthBeats: (json['loop_length_beats'] as num?)?.toDouble() ?? 16.0,
      activeSection: json['active_section'] as String?,
      peakL: (json['peak_l'] as num?)?.toDouble() ?? 0.0,
      peakR: (json['peak_r'] as num?)?.toDouble() ?? 0.0,
      rmsL: (json['rms_l'] as num?)?.toDouble() ?? 0.0,
      rmsR: (json['rms_r'] as num?)?.toDouble() ?? 0.0,
      phaseCorrelation: (json['phase_correlation'] as num?)?.toDouble() ?? 1.0,
      scopeSamples: parsedMono,
      scopeSamplesL: parsedL,
      scopeSamplesR: parsedR,
      spectrumBins: parsedSpec,
      activeModulations: rawMods
          .whereType<Map<String, dynamic>>()
          .map(ModArcTelemetry.fromJson)
          .toList(growable: false),
      trackPeaks: parsedTrackPeaks,
      activeSourceSpans: List<(int, int, double)>.unmodifiable(
        parsedSourceSpans,
      ),
      cpuLoadPercent: (json['cpu_load_percent'] as num?)?.toDouble() ?? 0.0,
      integratedLufs: parsedIntegratedLufs,
      momentaryLufs: parsedMomentaryLufs,
      shortTermLufs: parsedShortTermLufs,
      compressorGrDb: Map<String, double>.unmodifiable(parsedCompGr),
      trackEqSpectrumBins:
          parsedTrackEqSpec.isNotEmpty ? parsedTrackEqSpec : parsedSpec,
    );
  }

  /// Decodes a binary `Float32List` AudioWorklet telemetry frame directly with zero JSON serialization.
  ///
  /// When [includeSpectral] is `false`, scope and FFT arrays reuse empty const lists to avoid per-frame allocations.
  factory RuntimeTelemetryFrame.fromBinaryF32(
    Float32List f32, {
    required bool isRunning,
    BinaryTelemetryManifest manifest = BinaryTelemetryManifest.empty,
    double cpuLoadPercent = 0.0,
    String? activeSection,
    bool includeSpectral = false,
  }) {
    if (f32.length < _BinaryTelemetryLayout.minLegacyLen) {
      return RuntimeTelemetryFrame.idle;
    }
    double at(int idx, double fallback) {
      if (idx >= f32.length) return fallback;
      final v = f32[idx];
      return v.isFinite ? v : fallback;
    }

    final rawBpm = at(_BinaryTelemetryLayout.idxBpm, 128.0);
    final rawLoop = at(_BinaryTelemetryLayout.idxLoopLengthBeats, 16.0);
    final peakL = at(_BinaryTelemetryLayout.idxPeakL, 0.0).clamp(0.0, 1.0);
    final peakR = at(_BinaryTelemetryLayout.idxPeakR, 0.0).clamp(0.0, 1.0);
    final rms = at(_BinaryTelemetryLayout.idxRms, 0.0).clamp(0.0, 1.0);
    final rawPhase = at(_BinaryTelemetryLayout.idxPhaseCorrelation, 1.0);
    final rawMom = at(
      _BinaryTelemetryLayout.idxMomentaryLufs,
      _BinaryTelemetryLayout.lufsFloor,
    );
    final rawShort = at(
      _BinaryTelemetryLayout.idxShortTermLufs,
      _BinaryTelemetryLayout.lufsFloor,
    );
    final rawInt = at(
      _BinaryTelemetryLayout.idxIntegratedLufs,
      _BinaryTelemetryLayout.lufsFloor,
    );
    final momLufs =
        rawMom == 0.0 && rms < 1e-5 ? _BinaryTelemetryLayout.lufsFloor : rawMom;
    final shortLufs =
        rawShort == 0.0 && rms < 1e-5
            ? _BinaryTelemetryLayout.lufsFloor
            : rawShort;
    final intLufs =
        rawInt == 0.0 && rms < 1e-5 ? _BinaryTelemetryLayout.lufsFloor : rawInt;

    final hasExt = f32.length >= _BinaryTelemetryLayout.extendedLen;
    Map<String, (double, double)> trackPeaks =
        const <String, (double, double)>{};
    Map<String, double> compGr = const <String, double>{};
    List<ModArcTelemetry> modArcs = const <ModArcTelemetry>[];

    if (hasExt) {
      final trackCount = at(
        _BinaryTelemetryLayout.idxTrackMeterCount,
        0.0,
      ).floor().clamp(0, _BinaryTelemetryLayout.maxTrackMeters);
      if (trackCount > 0 && manifest.trackIds.isNotEmpty) {
        final limit = math.min(trackCount, manifest.trackIds.length);
        final map = <String, (double, double)>{};
        for (int i = 0; i < limit; i++) {
          final base = _BinaryTelemetryLayout.offsetTrackPeaks + i * 2;
          final tl = at(base, 0.0).clamp(0.0, 1.0);
          final tr = at(base + 1, 0.0).clamp(0.0, 1.0);
          if (tl > 1e-5 || tr > 1e-5) {
            map[manifest.trackIds[i]] = (tl, tr);
          }
        }
        if (map.isNotEmpty) trackPeaks = map;
      }
      final compCount = at(
        _BinaryTelemetryLayout.idxCompGrCount,
        0.0,
      ).floor().clamp(0, _BinaryTelemetryLayout.maxCompSlots);
      if (compCount > 0 && manifest.compressorSlotKeys.isNotEmpty) {
        final limit = math.min(compCount, manifest.compressorSlotKeys.length);
        final map = <String, double>{};
        for (int i = 0; i < limit; i++) {
          final gr = at(
            _BinaryTelemetryLayout.offsetCompGr + i,
            0.0,
          ).clamp(0.0, 48.0);
          if (gr > 0.02) map[manifest.compressorSlotKeys[i]] = gr;
        }
        if (map.isNotEmpty) compGr = map;
      }
      final modCount = at(
        _BinaryTelemetryLayout.idxModArcCount,
        0.0,
      ).floor().clamp(0, _BinaryTelemetryLayout.maxModArcs);
      if (modCount > 0 && manifest.modRoutes.isNotEmpty) {
        final limit = math.min(modCount, manifest.modRoutes.length);
        final list = <ModArcTelemetry>[];
        for (int i = 0; i < limit; i++) {
          final base = _BinaryTelemetryLayout.offsetModArcs + i * 4;
          final route = manifest.modRoutes[i];
          final depth = at(base + 2, route.depth);
          final excursion = at(base + 3, 0.0);
          if (excursion.abs() > 1e-4) {
            list.add(
              ModArcTelemetry(
                paramId: route.paramId,
                modulatorName: route.sourceId,
                depth: depth,
                currentExcursion: excursion,
              ),
            );
          }
        }
        if (list.isNotEmpty) modArcs = list;
      }
    }

    List<double> scopeMono = const <double>[];
    List<double> scopeL = const <double>[];
    List<double> scopeR = const <double>[];
    List<double> spec = const <double>[];
    List<double> eqSpec = const <double>[];
    if (includeSpectral) {
      for (int i = 0; i < _BinaryTelemetryLayout.scopeLen; i++) {
        _reusableScopeBuffer[i] = at(
          _BinaryTelemetryLayout.offsetMonoScope + i,
          0.0,
        );
        _reusableScopeBufferL[i] = at(
          _BinaryTelemetryLayout.offsetLeftScope + i,
          0.0,
        );
        _reusableScopeBufferR[i] = at(
          _BinaryTelemetryLayout.offsetRightScope + i,
          0.0,
        );
      }
      for (int i = 0; i < _BinaryTelemetryLayout.spectrumLen; i++) {
        _reusableSpectrumBuffer[i] = at(
          _BinaryTelemetryLayout.offsetSpectrum + i,
          0.0,
        );
        _reusableEqSpectrumBuffer[i] =
            hasExt
                ? at(
                  _BinaryTelemetryLayout.offsetTrackEqSpectrum + i,
                  0.0,
                ).clamp(0.0, 1.0)
                : _reusableSpectrumBuffer[i].clamp(0.0, 1.0);
      }
      scopeMono = _reusableScopeBuffer;
      scopeL = _reusableScopeBufferL;
      scopeR = _reusableScopeBufferR;
      spec = _reusableSpectrumBuffer;
      eqSpec = _reusableEqSpectrumBuffer;
    }

    return RuntimeTelemetryFrame(
      currentBeat: math.max(
        0.0,
        at(_BinaryTelemetryLayout.idxCurrentBeat, 0.0),
      ),
      bpm: rawBpm > 20.0 ? rawBpm : 128.0,
      isRunning: isRunning,
      loopLengthBeats: rawLoop > 0.0 ? rawLoop : 16.0,
      activeSection: activeSection,
      peakL: peakL,
      peakR: peakR,
      rmsL: rms,
      rmsR: rms,
      phaseCorrelation: rawPhase.clamp(-1.0, 1.0),
      scopeSamples: scopeMono,
      scopeSamplesL: scopeL,
      scopeSamplesR: scopeR,
      spectrumBins: spec,
      activeModulations: modArcs,
      trackPeaks: trackPeaks,
      activeSourceSpans: const <(int, int, double)>[],
      cpuLoadPercent:
          cpuLoadPercent.isFinite ? cpuLoadPercent.clamp(0.0, 100.0) : 0.0,
      integratedLufs: intLufs,
      momentaryLufs: momLufs,
      shortTermLufs: shortLufs,
      compressorGrDb: compGr,
      trackEqSpectrumBins: eqSpec,
    );
  }

  static const RuntimeTelemetryFrame idle = RuntimeTelemetryFrame(
    currentBeat: 0.0,
    bpm: 128.0,
    isRunning: false,
    loopLengthBeats: 16.0,
    activeSection: null,
    peakL: 0.0,
    peakR: 0.0,
    rmsL: 0.0,
    rmsR: 0.0,
    phaseCorrelation: 1.0,
    scopeSamples: <double>[],
    spectrumBins: <double>[],
    activeModulations: <ModArcTelemetry>[],
    trackPeaks: <String, (double, double)>{},
    activeSourceSpans: <(int, int, double)>[],
    cpuLoadPercent: 0.0,
    integratedLufs: -70.0,
    momentaryLufs: -70.0,
    shortTermLufs: -70.0,
    compressorGrDb: <String, double>{},
    trackEqSpectrumBins: <double>[],
  );

  final double currentBeat;
  final double bpm;
  final bool isRunning;
  final double loopLengthBeats;
  final String? activeSection;
  final double peakL;
  final double peakR;
  final double rmsL;
  final double rmsR;
  final double phaseCorrelation;
  final List<double> scopeSamples;
  final List<double> scopeSamplesL;
  final List<double> scopeSamplesR;
  final List<double> spectrumBins;
  final List<ModArcTelemetry> activeModulations;
  final Map<String, (double, double)> trackPeaks;
  final List<(int, int, double)> activeSourceSpans;
  final double cpuLoadPercent;
  final double integratedLufs;
  final double momentaryLufs;
  final double shortTermLufs;
  final Map<String, double> compressorGrDb;
  final List<double> trackEqSpectrumBins;

  RuntimeTelemetryFrame copyWith({
    double? currentBeat,
    double? bpm,
    bool? isRunning,
    String? activeSection,
    bool clearActiveSection = false,
    double? peakL,
    double? peakR,
    double? rmsL,
    double? rmsR,
    List<ModArcTelemetry>? activeModulations,
    Map<String, (double, double)>? trackPeaks,
    List<(int, int, double)>? activeSourceSpans,
    double? cpuLoadPercent,
    double? integratedLufs,
    double? momentaryLufs,
    double? shortTermLufs,
    Map<String, double>? compressorGrDb,
    List<double>? trackEqSpectrumBins,
  }) {
    return RuntimeTelemetryFrame(
      currentBeat: currentBeat ?? this.currentBeat,
      bpm: bpm ?? this.bpm,
      isRunning: isRunning ?? this.isRunning,
      loopLengthBeats: loopLengthBeats,
      activeSection:
          clearActiveSection ? null : (activeSection ?? this.activeSection),
      peakL: peakL ?? this.peakL,
      peakR: peakR ?? this.peakR,
      rmsL: rmsL ?? this.rmsL,
      rmsR: rmsR ?? this.rmsR,
      phaseCorrelation: phaseCorrelation,
      scopeSamples: scopeSamples,
      scopeSamplesL: scopeSamplesL,
      scopeSamplesR: scopeSamplesR,
      spectrumBins: spectrumBins,
      activeModulations: activeModulations ?? this.activeModulations,
      trackPeaks: trackPeaks ?? this.trackPeaks,
      activeSourceSpans: activeSourceSpans ?? this.activeSourceSpans,
      cpuLoadPercent: cpuLoadPercent ?? this.cpuLoadPercent,
      integratedLufs: integratedLufs ?? this.integratedLufs,
      momentaryLufs: momentaryLufs ?? this.momentaryLufs,
      shortTermLufs: shortTermLufs ?? this.shortTermLufs,
      compressorGrDb: compressorGrDb ?? this.compressorGrDb,
      trackEqSpectrumBins: trackEqSpectrumBins ?? this.trackEqSpectrumBins,
    );
  }

  static final Float64List _reusableScopeBuffer = Float64List(128);
  static final Float64List _reusableScopeBufferL = Float64List(128);
  static final Float64List _reusableScopeBufferR = Float64List(128);
  static final Float64List _reusableSpectrumBuffer = Float64List(64);
  static final Float64List _reusableEqSpectrumBuffer = Float64List(64);

  RuntimeTelemetryFrame simulateNextTick(
    TonaDocumentLens lens,
    int frames,
    bool playing, {
    double? exactBeat,
  }) {
    final resolvedBpm = lens.bpm > 20.0 ? lens.bpm : 128.0;
    final totalBeats =
        lens.sections.isNotEmpty
            ? math.max(
              16.0,
              lens.sections.last.startBeat + lens.sections.last.durationBeats,
            )
            : 16.0;
    final double newBeat;
    if (exactBeat != null && exactBeat.isFinite) {
      newBeat = ((exactBeat % totalBeats) + totalBeats) % totalBeats;
    } else if (playing) {
      final beatDelta = (frames * (resolvedBpm / 60.0)) / 44100.0;
      newBeat = (currentBeat + beatDelta) % totalBeats;
    } else {
      newBeat = ((currentBeat % totalBeats) + totalBeats) % totalBeats;
    }
    String? currentSec = activeSection;
    for (int s = 0; s < lens.sections.length; s++) {
      final sec = lens.sections[s];
      if (newBeat >= sec.startBeat &&
          newBeat < sec.startBeat + sec.durationBeats) {
        currentSec = sec.name;
        break;
      }
    }

    for (int i = 0; i < 128; i++) {
      _reusableScopeBuffer[i] = 0.0;
      _reusableScopeBufferL[i] = 0.0;
      _reusableScopeBufferR[i] = 0.0;
    }
    for (int i = 0; i < 64; i++) {
      _reusableSpectrumBuffer[i] = 0.0;
    }

    return RuntimeTelemetryFrame(
      currentBeat: newBeat,
      bpm: resolvedBpm,
      isRunning: playing,
      loopLengthBeats: totalBeats,
      activeSection: currentSec,
      peakL: 0.0,
      peakR: 0.0,
      rmsL: 0.0,
      rmsR: 0.0,
      phaseCorrelation: 1.0,
      scopeSamples: _reusableScopeBuffer,
      scopeSamplesL: _reusableScopeBufferL,
      scopeSamplesR: _reusableScopeBufferR,
      spectrumBins: _reusableSpectrumBuffer,
      activeModulations: const <ModArcTelemetry>[],
      trackPeaks: const <String, (double, double)>{},
      activeSourceSpans: activeSourceSpans,
      cpuLoadPercent: 0.0,
      integratedLufs: -70.0,
    );
  }
}
