part of 'tona_studio_controller.dart';

final Expando<StudioSampleWaveformDecoder> _sampleWaveformDecoderExpando =
    Expando<StudioSampleWaveformDecoder>('TonaSampleWaveformDecoder');

List<double> _samplePeaksFromPyramid(
  ClipWaveformPyramidData pyramid,
  int bucketCount,
) {
  final target = bucketCount.clamp(1, 2048);
  final lod =
      pyramid.mid256.isNotEmpty
          ? pyramid.mid256
          : pyramid.overview4096.isNotEmpty
          ? pyramid.overview4096
          : pyramid.detail16;
  if (lod.isEmpty) return const <double>[];
  final out = List<double>.filled(target, 0.0);
  final step = lod.length / target;
  for (int i = 0; i < target; i++) {
    final start = (i * step).floor().clamp(0, lod.length - 1);
    final end = math
        .max(start + 1, ((i + 1) * step).ceil())
        .clamp(start + 1, lod.length);
    double peak = 0.0;
    for (int j = start; j < end; j++) {
      final b = lod[j];
      final l = math.max(b.minL.abs(), b.maxL.abs());
      final r = math.max(b.minR.abs(), b.maxR.abs());
      final m = math.max(l, r);
      if (m > peak) peak = m;
    }
    out[i] = peak.clamp(0.0, 1.0);
  }
  return List<double>.unmodifiable(out);
}

extension TonaStudioControllerSampleWaveformDelegates on TonaStudioController {
  void _storeCachedSamplePeaks(String key, List<double> peaks) {
    final clean = key.trim();
    if (clean.isEmpty || peaks.isEmpty) return;
    (_inMemoryPeaksExpando[this] ??=
        <String, List<double>>{})[clean] = List<double>.unmodifiable(peaks);
    detailEditor.cacheSampleWaveformPeaks(clean, peaks);
  }

  List<double> _lookupInMemorySamplePeaks(
    String raw,
    String normalized,
    int bucketCount,
  ) {
    final map = _inMemoryPeaksExpando[this];
    final baseName = audioSampleBasename(raw);
    if (map != null) {
      final hit =
          map[raw] ??
          (normalized.isNotEmpty ? map[normalized] : null) ??
          (baseName.isNotEmpty ? map[baseName] : null);
      if (hit != null && hit.isNotEmpty) {
        return resampleWaveformPeakBuckets(hit, bucketCount);
      }
    }
    for (final chop in detailEditor.sampleChops) {
      if ((chop.samplePath == raw ||
              audioSampleBasename(chop.samplePath) == baseName) &&
          chop.waveformPeaks.isNotEmpty) {
        return resampleWaveformPeakBuckets(chop.waveformPeaks, bucketCount);
      }
    }
    return kIsWeb
        ? SampleWaveformDecoder.decodePeaksSync(raw, bucketCount: bucketCount)
        : const <double>[];
  }

  /// Controller-bound RIFF WAV peak & signed-PCM sample decoder (`M41.9`).
  StudioSampleWaveformDecoder get sampleWaveformDecoder =>
      _sampleWaveformDecoderExpando[this] ??= StudioSampleWaveformDecoder(
        webWavLookup: (String path) {
          final raw = _webAudio.getSampleWavBytes(path);
          if (raw == null || raw.isEmpty) return null;
          return raw is Uint8List ? raw : Uint8List.fromList(raw);
        },
      );

  /// Hydrates real decoded waveform peaks & mipmap pyramids for a CAS/recorded/built-in sample
  /// under both its raw and normalized path keys without triggering spurious HTTP 404 fetches (`M40.3`).
  List<double> hydrateSamplePeaksFromCas(
    String samplePath, {
    Uint8List? wavBytes,
    ClipWaveformPyramidData? pyramid,
    int bucketCount = 64,
  }) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return const <double>[];
    final normalized = normalizeBuiltinSamplePath(clean);
    final baseName = audioSampleBasename(clean);
    ClipWaveformPyramidData? resolvedPyramid = pyramid;
    List<double> peaks = const <double>[];
    if (resolvedPyramid == null && wavBytes != null && wavBytes.isNotEmpty) {
      resolvedPyramid = ClipWaveformPyramidData.tryFromWavBytes(wavBytes);
      peaks = sampleWaveformDecoder.registerSampleBytes(
        clean,
        wavBytes,
        bucketCount: math.max(bucketCount, 256),
      );
      if (normalized.isNotEmpty && normalized != clean) {
        sampleWaveformDecoder.registerSampleBytes(
          normalized,
          wavBytes,
          bucketCount: math.max(bucketCount, 256),
        );
      }
    }
    if (resolvedPyramid != null && !resolvedPyramid.isEmpty) {
      ClipWaveformPyramidCache.put(clean, resolvedPyramid);
      if (normalized.isNotEmpty && normalized != clean) {
        ClipWaveformPyramidCache.put(normalized, resolvedPyramid);
      }
      if (peaks.isEmpty) {
        peaks = _samplePeaksFromPyramid(
          resolvedPyramid,
          math.max(bucketCount, 256),
        );
      }
    }
    if (peaks.isNotEmpty) {
      _storeCachedSamplePeaks(clean, peaks);
      if (normalized.isNotEmpty && normalized != clean) {
        _storeCachedSamplePeaks(normalized, peaks);
      }
      if (baseName.isNotEmpty && baseName != clean && baseName != normalized) {
        _storeCachedSamplePeaks(baseName, peaks);
      }
      return resampleWaveformPeakBuckets(peaks, bucketCount);
    }
    return const <double>[];
  }

  List<double> getWaveformPeaksForSample(String p, {int bucketCount = 64}) {
    final raw = p.trim();
    if (raw.isEmpty) return const <double>[];
    final normalized = normalizeBuiltinSamplePath(raw);
    final pyramid =
        ClipWaveformPyramidCache.lookup(raw) ??
        (normalized.isNotEmpty
            ? ClipWaveformPyramidCache.lookup(normalized)
            : null);
    if (pyramid != null && !pyramid.isEmpty) {
      final fromPyramid = _samplePeaksFromPyramid(pyramid, bucketCount);
      if (fromPyramid.isNotEmpty) return fromPyramid;
    }
    final webCachedWav =
        _webAudio.getSampleWavBytes(raw) ??
        (normalized.isNotEmpty
            ? _webAudio.getSampleWavBytes(normalized)
            : null);
    if (webCachedWav != null && webCachedWav.isNotEmpty) {
      final bytes = Uint8List.fromList(webCachedWav);
      final parsedPyramid = ClipWaveformPyramidData.tryFromWavBytes(bytes);
      if (parsedPyramid != null && !parsedPyramid.isEmpty) {
        sampleWaveformDecoder.registerSampleBytes(
          raw,
          bytes,
          bucketCount: bucketCount,
        );
        ClipWaveformPyramidCache.put(raw, parsedPyramid);
        if (normalized.isNotEmpty && normalized != raw) {
          ClipWaveformPyramidCache.put(normalized, parsedPyramid);
        }
        return _samplePeaksFromPyramid(parsedPyramid, bucketCount);
      }
      return sampleWaveformDecoder.registerSampleBytes(
        raw,
        bytes,
        bucketCount: bucketCount,
      );
    }
    final isLocalOrCas = isLocalOrSessionCasSample(raw);
    // Never issue a spurious HTTP GET /samples/<path> on Web for local recorded, session CAS, or non-audio tokens.
    if ((isLocalOrCas || resolveSamplePyramidWebFetchUrl(raw) == null) &&
        (kIsWeb || webBridge != null)) {
      return _lookupInMemorySamplePeaks(raw, normalized, bucketCount);
    }
    final lookupKey = normalized.isNotEmpty && !isLocalOrCas ? normalized : raw;
    return detailEditor.getWaveformPeaksForSample(
      lookupKey,
      bucketCount: bucketCount,
    );
  }

  /// Plays a non-mutating full-sample preview up to [maxDurationSec] (`<= 4.0 s`) without
  /// clobbering any live `Sampler` track `cutoff`, `start`, or `end` parameters (`M41.4`).
  void previewBrowserSample(String sampleName, {double maxDurationSec = 4.0}) {
    final raw = sampleName.trim();
    if (raw.isEmpty) return;
    final clean =
        raw.startsWith('assets/samples/')
            ? raw.substring('assets/samples/'.length)
            : raw.startsWith('/samples/')
            ? raw.substring('/samples/'.length)
            : raw.startsWith('samples/')
            ? raw.substring('samples/'.length)
            : raw;
    final clampedDur = maxDurationSec.clamp(0.05, 4.0).toDouble();
    if (webBridge != null) {
      unawaited(
        webBridge!.executeCommand(<String, Object?>{
          'cmd': 'preview_sample',
          'sample_name': clean,
          'duration_seconds': clampedDur,
        }),
      );
      return;
    }
    if (bridge.isNativeFfiBound) {
      bridge.executeNativeCommandSync(<String, Object?>{
        'cmd': 'preview_sample',
        'sample_name': clean,
        'duration_seconds': clampedDur,
      });
      return;
    }
    _webAudio.previewSample(clean, maxDurationSec: clampedDur);
  }

  void auditionSampleChopSlice(
    Object chopOrPath,
    int sliceIndex, {
    int repeatCount = 1,
    bool reverse = false,
    double stepPitchSemitones = 0.0,
    double velocity = 0.90,
  }) {
    final isWebSinglePath =
        kIsWeb || (webBridge != null && _webAudio.usesLookaheadScheduler);
    if (chopOrPath is SampleChopLens) {
      _sequencer.auditionSampleSlice(
        chopOrPath,
        _webAudio,
        sliceIndex: sliceIndex,
        repeatCount: repeatCount,
        isReversed: reverse,
        stepPitchSemitones: stepPitchSemitones,
        velocity: velocity,
      );
      if (isWebSinglePath) return;
    } else if (isWebSinglePath) {
      previewBrowserSample(chopOrPath.toString());
      return;
    }
    detailEditor.auditionSampleChopSlice(
      chopOrPath,
      sliceIndex,
      repeatCount: repeatCount,
      reverse: reverse,
      stepPitchSemitones: stepPitchSemitones,
      velocity: velocity,
    );
  }

  void sliceSampleToDrumPattern({
    required String sampleVar,
    required int sliceCount,
  }) {
    final targetVar =
        sampleVar.trim().isNotEmpty
            ? sampleVar.trim()
            : (activeSampleChop?.instrumentId ?? '');
    if (targetVar.isEmpty) {
      return;
    }
    final count = sliceCount.clamp(1, 64);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'slice_sample_to_drum_pattern',
      'sample_var': targetVar,
      'slice_count': count,
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    setHoverInfo('Sliced $targetVar ($count slices) to drum pattern');
  }
}
