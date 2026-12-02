import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;

import '../../features/browser/browser_models.dart';

export '../../features/browser/browser_models.dart'
    show
        isLocalCasOrRecordedSamplePath,
        kBuiltinSamplePathPrefixes,
        kLocalCasOrRecordedPrefixes,
        normalizeBuiltinSamplePath,
        resolveBuiltinSampleWebUrl,
        sanitizeCompTrackIdent;

/// Controller-bound RIFF WAV peak & signed-PCM sample resolver backed by [SampleWaveformDecoder]
/// and the live audio driver's registered custom sample bank (`M41.9`).
@immutable
final class StudioSampleWaveformDecoder {
  const StudioSampleWaveformDecoder({this.webWavLookup});

  final Uint8List? Function(String samplePath)? webWavLookup;

  /// Registers raw RIFF WAV [wavBytes] for [samplePath], caching both overview peaks and
  /// sample-accurate signed mono PCM samples (`[-1.0..1.0]`) for zero-crossing snap.
  List<double> registerSampleBytes(
    String samplePath,
    Uint8List wavBytes, {
    int bucketCount = 64,
  }) => SampleWaveformDecoder.registerSampleBytes(
    samplePath,
    wavBytes,
    bucketCount: bucketCount,
  );

  /// Returns cached signed mono PCM samples (`[-1.0..1.0]`) for [samplePath] in $O(1)$ across
  /// 60-Hz slice marker drags, hydrating once from in-memory WAV cache, Web sample bank, or disk.
  List<double> getSignedPcmSamplesForSample(String samplePath) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return const <double>[];
    final cached = SampleWaveformDecoder.getSignedPcmSamplesSync(clean);
    if (cached.isNotEmpty) return cached;
    final lookup = webWavLookup;
    if (lookup != null) {
      final normalized = normalizeBuiltinSamplePath(clean);
      final webBytes =
          lookup(clean) ?? (normalized.isNotEmpty ? lookup(normalized) : null);
      if (webBytes != null && webBytes.isNotEmpty) {
        SampleWaveformDecoder.registerSampleBytes(clean, webBytes);
        return SampleWaveformDecoder.getSignedPcmSamplesSync(clean);
      }
    }
    return const <double>[];
  }
}

/// Real RIFF WAV PCM/IEEE-float decoder for sampler waveforms and signed zero-crossing snap
/// without synthetic fallbacks (`M41.9`).
abstract final class SampleWaveformDecoder {
  /// Full sample-accurate resolution up to 10 seconds @ 48 kHz (`480,000` frames); longer multi-minute
  /// stems stride cleanly while preserving exact signed polarity.
  static const int kMaxSignedPcmFrames = 480000;

  static final Map<String, Uint8List> _webWavBytesCache = <String, Uint8List>{};
  static final Map<String, List<double>> _signedPcmCache =
      <String, List<double>>{};
  static final Set<String> _missingSignedPcmPaths = <String>{};
  static final Map<String, Future<Uint8List?>> _inFlightWebFetches =
      <String, Future<Uint8List?>>{};

  static List<String> _candidatePaths(String samplePath) {
    final normalized = normalizeBuiltinSamplePath(samplePath);
    final baseName = samplePath.split('/').last;
    final lower = baseName.toLowerCase();
    final names = <String>[
      samplePath,
      if (normalized.isNotEmpty && normalized != samplePath) normalized,
      if (baseName.isNotEmpty &&
          baseName != samplePath &&
          baseName != normalized)
        baseName,
      if (baseName == 'amen_break_168bpm.wav' ||
          samplePath == 'amen_break_168bpm.wav' ||
          lower.contains('amen')) ...<String>[
        'amen_break.wav',
        'breaks/amen.wav',
      ],
      if (baseName == 'acid_stab_c2.wav' ||
          samplePath == 'acid_stab_c2.wav' ||
          lower.contains('acid'))
        'analog_bass_C2.wav',
    ];
    final paths = <String>[];
    for (final name in names) {
      paths.addAll(<String>[
        name,
        '.tona/samples/$name',
        'public/samples/$name',
        '../public/samples/$name',
        'assets/samples/$name',
        '../assets/samples/$name',
        'dist-playground/samples/$name',
        '../dist-playground/samples/$name',
      ]);
    }
    return paths;
  }

  static Uint8List? _lookupCachedWavBytes(String samplePath) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return null;
    final normalized = normalizeBuiltinSamplePath(clean);
    final base = clean.split('/').last;
    return _webWavBytesCache[clean] ??
        (normalized.isNotEmpty ? _webWavBytesCache[normalized] : null) ??
        (base.isNotEmpty ? _webWavBytesCache[base] : null);
  }

  static void _storeWavAndSignedPcm(String samplePath, Uint8List wavBytes) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return;
    _missingSignedPcmPaths.clear();
    final normalized = normalizeBuiltinSamplePath(clean);
    final base = clean.split('/').last;
    _webWavBytesCache[clean] = wavBytes;
    if (normalized.isNotEmpty) {
      _webWavBytesCache[normalized] = wavBytes;
    }
    if (base.isNotEmpty) {
      _webWavBytesCache[base] = wavBytes;
    }
    final signedPcm = decodeSignedPcmWavBytes(wavBytes);
    if (signedPcm.isNotEmpty) {
      _signedPcmCache[clean] = signedPcm;
      if (normalized.isNotEmpty) {
        _signedPcmCache[normalized] = signedPcm;
      }
      if (base.isNotEmpty) {
        _signedPcmCache[base] = signedPcm;
      }
    } else {
      _signedPcmCache.remove(clean);
      if (normalized.isNotEmpty) _signedPcmCache.remove(normalized);
      if (base.isNotEmpty) _signedPcmCache.remove(base);
    }
  }

  /// Resolves the exact web HTTP fetch URL for [samplePath] (`null` for local CAS/recorded paths).
  static String? resolveWebFetchUrl(
    String samplePath, {
    String? webUrlOverride,
  }) {
    final clean = samplePath.trim();
    if (clean.isEmpty || isLocalCasOrRecordedSamplePath(clean)) {
      return null;
    }
    final override = webUrlOverride?.trim() ?? '';
    if (override.isNotEmpty && !isLocalCasOrRecordedSamplePath(override)) {
      return override;
    }
    final url = resolveBuiltinSampleWebUrl(clean);
    return url.isEmpty ? null : url;
  }

  static List<double> registerSampleBytes(
    String samplePath,
    Uint8List wavBytes, {
    int bucketCount = 64,
  }) {
    _storeWavAndSignedPcm(samplePath, wavBytes);
    return decodeWavBytes(wavBytes, bucketCount: bucketCount);
  }

  /// Resolves cached signed mono PCM samples (`[-1.0..1.0]`) synchronously from memory or local disk,
  /// memoizing the decoded buffer so 60-Hz slice marker drags perform $O(1)$ map lookups.
  static List<double> getSignedPcmSamplesSync(String samplePath) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return const <double>[];
    final direct = _signedPcmCache[clean];
    if (direct != null) return direct;

    final normalized = normalizeBuiltinSamplePath(clean);
    final base = clean.split('/').last;
    final aliasHit =
        (normalized.isNotEmpty ? _signedPcmCache[normalized] : null) ??
        (base.isNotEmpty ? _signedPcmCache[base] : null);
    if (aliasHit != null) {
      _signedPcmCache[clean] = aliasHit;
      return aliasHit;
    }

    final cachedBytes = _lookupCachedWavBytes(clean);
    if (cachedBytes != null) {
      final decoded = decodeSignedPcmWavBytes(cachedBytes);
      if (decoded.isNotEmpty) {
        _signedPcmCache[clean] = decoded;
        if (normalized.isNotEmpty) _signedPcmCache[normalized] = decoded;
        if (base.isNotEmpty) _signedPcmCache[base] = decoded;
      }
      return decoded;
    }

    if (kIsWeb || _missingSignedPcmPaths.contains(clean)) {
      return const <double>[];
    }

    File? resolved;
    for (final c in _candidatePaths(clean)) {
      final f = File(c);
      if (f.existsSync()) {
        resolved = f;
        break;
      }
    }
    if (resolved == null) {
      _missingSignedPcmPaths.add(clean);
      return const <double>[];
    }
    try {
      final bytes = resolved.readAsBytesSync();
      _storeWavAndSignedPcm(clean, bytes);
      final pcm = _signedPcmCache[clean];
      if (pcm == null || pcm.isEmpty) {
        _missingSignedPcmPaths.add(clean);
        return const <double>[];
      }
      return pcm;
    } catch (e) {
      debugPrint(
        '[SampleWaveformDecoder.getSignedPcmSamplesSync] read error: $e',
      );
      _missingSignedPcmPaths.add(clean);
      return const <double>[];
    }
  }

  static List<double> decodePeaksSync(
    String samplePath, {
    int bucketCount = 64,
  }) {
    final cachedBytes = _lookupCachedWavBytes(samplePath);
    if (cachedBytes != null) {
      return decodeWavBytes(cachedBytes, bucketCount: bucketCount);
    }
    if (kIsWeb) return const <double>[];
    File? resolved;
    for (final c in _candidatePaths(samplePath)) {
      final f = File(c);
      if (f.existsSync()) {
        resolved = f;
        break;
      }
    }
    if (resolved == null) return const <double>[];
    try {
      final bytes = resolved.readAsBytesSync();
      _storeWavAndSignedPcm(samplePath, bytes);
      return decodeWavBytes(bytes, bucketCount: bucketCount);
    } catch (e) {
      debugPrint('[SampleWaveformDecoder.decodePeaksSync] read error: $e');
      return const <double>[];
    }
  }

  static Future<List<double>> decodePeaks(
    String samplePath, {
    int bucketCount = 64,
    String? webUrlOverride,
  }) async {
    final cachedBytes = _lookupCachedWavBytes(samplePath);
    if (cachedBytes != null) {
      return decodeWavBytes(cachedBytes, bucketCount: bucketCount);
    }
    if (!kIsWeb) {
      return decodePeaksSync(samplePath, bucketCount: bucketCount);
    }
    final canonicalUrl = resolveWebFetchUrl(
      samplePath,
      webUrlOverride: webUrlOverride,
    );
    if (canonicalUrl == null) {
      return const <double>[];
    }
    final Future<Uint8List?> fetchFuture = _inFlightWebFetches.putIfAbsent(
      canonicalUrl,
      () => _fetchWebWavBytes(samplePath, canonicalUrl: canonicalUrl),
    );
    final bytes = await fetchFuture;
    if (bytes == null) return const <double>[];
    return decodeWavBytes(bytes, bucketCount: bucketCount);
  }

  static Future<Uint8List?> _fetchWebWavBytes(
    String samplePath, {
    required String canonicalUrl,
  }) async {
    try {
      final uri = resolveStaticAssetUri(canonicalUrl);
      final response = await http.get(uri);
      if (response.statusCode == 200 && response.bodyBytes.length >= 44) {
        _storeWavAndSignedPcm(samplePath, response.bodyBytes);
        return response.bodyBytes;
      }
      return null;
    } catch (err) {
      debugPrint(
        '[SampleWaveformDecoder] Failed fetching $canonicalUrl for $samplePath: $err',
      );
      return null;
    } finally {
      _inFlightWebFetches.removeWhere((String k, _) => k == canonicalUrl);
    }
  }

  static ({
    int audioFormat,
    int channels,
    int bitsPerSample,
    int blockAlign,
    int dataOffset,
    int endOffset,
  })?
  _parseWavHeader(Uint8List bytes) {
    if (bytes.length < 44) return null;
    int audioFormat = 1;
    int channels = 1;
    int bitsPerSample = 16;
    int blockAlign = 2;
    int dataOffset = -1;
    int dataLength = 0;

    final isRiffWave =
        bytes[0] == 0x52 &&
        bytes[1] == 0x49 &&
        bytes[2] == 0x46 &&
        bytes[3] == 0x46 &&
        bytes[8] == 0x57 &&
        bytes[9] == 0x41 &&
        bytes[10] == 0x56 &&
        bytes[11] == 0x45;

    if (isRiffWave) {
      int pos = 12;
      while (pos + 8 <= bytes.length) {
        final c0 = bytes[pos];
        final c1 = bytes[pos + 1];
        final c2 = bytes[pos + 2];
        final c3 = bytes[pos + 3];
        final chunkHdr = ByteData.sublistView(bytes, pos + 4, pos + 8);
        final chunkSize = chunkHdr.getUint32(0, Endian.little);
        final payloadStart = pos + 8;
        if (c0 == 0x66 && c1 == 0x6D && c2 == 0x74 && c3 == 0x20) {
          if (chunkSize >= 16 && payloadStart + 16 <= bytes.length) {
            final fmt = ByteData.sublistView(
              bytes,
              payloadStart,
              math.min(bytes.length, payloadStart + chunkSize),
            );
            int tag = fmt.getUint16(0, Endian.little);
            channels = fmt.getUint16(2, Endian.little).clamp(1, 32);
            blockAlign = fmt.getUint16(12, Endian.little);
            bitsPerSample = fmt.getUint16(14, Endian.little);
            if (tag == 0xFFFE && fmt.lengthInBytes >= 26) {
              tag = fmt.getUint16(24, Endian.little);
            }
            audioFormat = tag;
          }
        } else if (c0 == 0x64 && c1 == 0x61 && c2 == 0x74 && c3 == 0x61) {
          dataOffset = payloadStart;
          dataLength = chunkSize;
          break;
        }
        if (chunkSize > bytes.length - payloadStart) break;
        pos = payloadStart + chunkSize + (chunkSize.isOdd ? 1 : 0);
      }
    }

    if (dataOffset == -1) {
      for (int i = 12; i <= bytes.length - 8; i++) {
        if (bytes[i] == 0x64 &&
            bytes[i + 1] == 0x61 &&
            bytes[i + 2] == 0x74 &&
            bytes[i + 3] == 0x61) {
          final bd = ByteData.sublistView(bytes, i + 4, i + 8);
          dataLength = bd.getUint32(0, Endian.little);
          dataOffset = i + 8;
          break;
        }
      }
    }
    if (dataOffset == -1 || dataOffset >= bytes.length) {
      dataOffset = math.min(44, bytes.length);
      dataLength = bytes.length - dataOffset;
    }
    final endOffset =
        dataLength > bytes.length - dataOffset
            ? bytes.length
            : math.min(dataOffset + dataLength, bytes.length);
    return (
      audioFormat: audioFormat,
      channels: channels,
      bitsPerSample: bitsPerSample,
      blockAlign: blockAlign,
      dataOffset: dataOffset,
      endOffset: endOffset,
    );
  }

  static double _readChannelSample(
    Uint8List bytes,
    ByteData bd,
    int dataOffset,
    int relByteOffset,
    int audioFormat,
    int bitsPerSample,
  ) {
    if (bitsPerSample == 8) {
      return ((bytes[dataOffset + relByteOffset] - 128) / 128.0).clamp(
        -1.0,
        1.0,
      );
    }
    if (bitsPerSample == 24) {
      final absPos = dataOffset + relByteOffset;
      int raw24 =
          bytes[absPos] | (bytes[absPos + 1] << 8) | (bytes[absPos + 2] << 16);
      if (raw24 >= 0x800000) raw24 -= 0x1000000;
      return (raw24 / 8388608.0).clamp(-1.0, 1.0);
    }
    if (bitsPerSample == 32) {
      if (audioFormat == 3) {
        final v = bd.getFloat32(relByteOffset, Endian.little);
        return v.isFinite ? v.clamp(-1.0, 1.0) : 0.0;
      }
      return (bd.getInt32(relByteOffset, Endian.little) / 2147483648.0).clamp(
        -1.0,
        1.0,
      );
    }
    return (bd.getInt16(relByteOffset, Endian.little) / 32768.0).clamp(
      -1.0,
      1.0,
    );
  }

  /// Extracts real signed mono PCM samples (`[-1.0..1.0]`) from RIFF WAV [bytes], supporting
  /// 8/16/24/32-bit PCM (`formatTag == 1`) and 32-bit IEEE float (`formatTag == 3`) mono/stereo
  /// chunks at full sample accuracy up to [maxFrames] (`480,000` frames = `10s @ 48 kHz`).
  static List<double> decodeSignedPcmWavBytes(
    Uint8List bytes, {
    int maxFrames = kMaxSignedPcmFrames,
  }) {
    final hdr = _parseWavHeader(bytes);
    if (hdr == null || maxFrames <= 0) return const <double>[];
    final validBits =
        hdr.bitsPerSample == 8 ||
        hdr.bitsPerSample == 16 ||
        hdr.bitsPerSample == 24 ||
        hdr.bitsPerSample == 32;
    final validFmt =
        hdr.audioFormat == 1 ||
        (hdr.audioFormat == 3 && hdr.bitsPerSample == 32);
    if (!validBits || !validFmt) return const <double>[];

    final bytesPerCh = hdr.bitsPerSample ~/ 8;
    final minFrameBytes = hdr.channels * bytesPerCh;
    final frameBytes =
        hdr.blockAlign >= minFrameBytes ? hdr.blockAlign : minFrameBytes;
    final availableBytes = hdr.endOffset - hdr.dataOffset;
    if (frameBytes <= 0 || availableBytes < minFrameBytes) {
      return const <double>[];
    }
    final totalFrames = availableBytes ~/ frameBytes;
    if (totalFrames <= 0) return const <double>[];

    final outFrames = math.min(totalFrames, maxFrames);
    final bd = ByteData.sublistView(bytes, hdr.dataOffset, hdr.endOffset);
    final mono = Float64List(outFrames);
    final invChannels = 1.0 / hdr.channels;

    if (outFrames == totalFrames) {
      for (int f = 0; f < totalFrames; f++) {
        final frameBase = f * frameBytes;
        double sum = 0.0;
        for (int ch = 0; ch < hdr.channels; ch++) {
          sum += _readChannelSample(
            bytes,
            bd,
            hdr.dataOffset,
            frameBase + ch * bytesPerCh,
            hdr.audioFormat,
            hdr.bitsPerSample,
          );
        }
        mono[f] = (sum * invChannels).clamp(-1.0, 1.0);
      }
    } else {
      final denom = outFrames - 1;
      final lastFrame = totalFrames - 1;
      for (int i = 0; i < outFrames; i++) {
        final f = denom <= 0 ? 0 : ((i * lastFrame) / denom).round();
        final frameBase = f * frameBytes;
        double sum = 0.0;
        for (int ch = 0; ch < hdr.channels; ch++) {
          sum += _readChannelSample(
            bytes,
            bd,
            hdr.dataOffset,
            frameBase + ch * bytesPerCh,
            hdr.audioFormat,
            hdr.bitsPerSample,
          );
        }
        mono[i] = (sum * invChannels).clamp(-1.0, 1.0);
      }
    }
    return mono.asUnmodifiableView();
  }

  static List<double> decodeWavBytes(Uint8List bytes, {int bucketCount = 64}) {
    if (bucketCount <= 0) return const <double>[];
    final hdr = _parseWavHeader(bytes);
    if (hdr == null) return const <double>[];
    final validBits =
        hdr.bitsPerSample == 8 ||
        hdr.bitsPerSample == 16 ||
        hdr.bitsPerSample == 24 ||
        hdr.bitsPerSample == 32;
    final validFmt =
        hdr.audioFormat == 1 ||
        (hdr.audioFormat == 3 && hdr.bitsPerSample == 32);
    final bytesPerCh = validBits ? (hdr.bitsPerSample ~/ 8) : 2;
    final channels = validBits && validFmt ? hdr.channels : 1;
    final fmtTag = validBits && validFmt ? hdr.audioFormat : 1;
    final bits = validBits && validFmt ? hdr.bitsPerSample : 16;
    final minFrameBytes = channels * bytesPerCh;
    final frameBytes =
        (validBits && validFmt && hdr.blockAlign >= minFrameBytes)
            ? hdr.blockAlign
            : minFrameBytes;
    final frameCount = (hdr.endOffset - hdr.dataOffset) ~/ frameBytes;
    if (frameCount <= 0) return const <double>[];

    final bd = ByteData.sublistView(bytes, hdr.dataOffset, hdr.endOffset);
    final buckets = List<double>.filled(bucketCount, 0.0);
    final framesPerBucket = frameCount / bucketCount;

    for (int b = 0; b < bucketCount; b++) {
      final startFrame = (b * framesPerBucket).floor();
      final endFrame = ((b + 1) * framesPerBucket).floor().clamp(
        startFrame + 1,
        frameCount,
      );
      double maxAmp = 0.0;
      for (int f = startFrame; f < endFrame; f++) {
        final frameBase = f * frameBytes;
        for (int ch = 0; ch < channels; ch++) {
          final amp =
              _readChannelSample(
                bytes,
                bd,
                hdr.dataOffset,
                frameBase + ch * bytesPerCh,
                fmtTag,
                bits,
              ).abs();
          if (amp > maxAmp) maxAmp = amp;
        }
      }
      buckets[b] = maxAmp;
    }
    return buckets;
  }
}
