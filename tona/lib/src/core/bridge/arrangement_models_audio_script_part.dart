part of 'arrangement_models.dart';

/// Offline WAV render output returned by `TonaRustBridgeOfflineAudio`.
class OfflineAudioRenderResult {
  const OfflineAudioRenderResult({
    required this.wavBytes,
    required this.left,
    required this.right,
    required this.sampleRate,
    required this.bitDepth,
    required this.durationSeconds,
  });

  final Uint8List wavBytes;
  final List<double> left;
  final List<double> right;
  final int sampleRate;
  final int bitDepth;
  final double durationSeconds;

  double get rmsLeft =>
      left.isEmpty
          ? 0.0
          : math.sqrt(
            left.fold<double>(0.0, (s, x) => s + x * x) / left.length,
          );
  double get peakLeft => left.fold<double>(0.0, (m, x) => math.max(m, x.abs()));
  bool get isNonSilent => rmsLeft > 0.001 && peakLeft > 0.01;
}

/// Decoded PCM WAV audio buffer used for duration calculation and waveform pyramid generation.
class DecodedWavAudio {
  DecodedWavAudio({
    required this.sampleRate,
    required this.channels,
    required this.bitDepth,
    required this.left,
    required this.right,
  });

  final int sampleRate;
  final int channels;
  final int bitDepth;
  final List<double> left;
  final List<double> right;

  double get rmsLeft =>
      left.isEmpty
          ? 0.0
          : math.sqrt(
            left.fold<double>(0.0, (s, x) => s + x * x) / left.length,
          );
  double get peakLeft => left.fold<double>(0.0, (m, x) => math.max(m, x.abs()));
  bool get isNonSilent => rmsLeft > 0.001 && peakLeft > 0.01;

  factory DecodedWavAudio.fromBytes(List<int> bytes) {
    if (bytes.length < 44 ||
        bytes[0] != 0x52 ||
        bytes[1] != 0x49 ||
        bytes[2] != 0x46 ||
        bytes[3] != 0x46 ||
        bytes[8] != 0x57 ||
        bytes[9] != 0x41 ||
        bytes[10] != 0x56 ||
        bytes[11] != 0x45) {
      throw const FormatException('Invalid or incomplete RIFF/WAVE header');
    }
    final bd = ByteData.sublistView(Uint8List.fromList(bytes));
    int? channels, sampleRate, bitDepth, dataOffset, dataLength;
    var offset = 12;
    while (offset + 8 <= bytes.length) {
      final chunkId = String.fromCharCodes(bytes.sublist(offset, offset + 4));
      final chunkSize = bd.getUint32(offset + 4, Endian.little);
      if (chunkId == 'fmt ') {
        channels = bd.getUint16(offset + 10, Endian.little);
        sampleRate = bd.getUint32(offset + 12, Endian.little);
        bitDepth = bd.getUint16(offset + 22, Endian.little);
      } else if (chunkId == 'data') {
        dataOffset = offset + 8;
        dataLength = chunkSize;
        break;
      }
      offset += 8 + chunkSize;
    }
    if (channels == null ||
        sampleRate == null ||
        bitDepth == null ||
        dataOffset == null) {
      throw const FormatException('Incomplete WAV header');
    }
    final effLen = math.min(
      dataLength ?? (bytes.length - dataOffset),
      bytes.length - dataOffset,
    );
    final blockAlign = channels * (bitDepth ~/ 8);
    if (blockAlign <= 0) {
      throw const FormatException('Invalid WAV blockAlign');
    }
    final totalFrames = effLen ~/ blockAlign;
    final left = List<double>.filled(totalFrames, 0.0);
    final right = List<double>.filled(totalFrames, 0.0);
    var cur = dataOffset;
    if (bitDepth == 24) {
      const scale = 8388607.0;
      for (var i = 0; i < totalFrames; i++) {
        var sL = bytes[cur] | (bytes[cur + 1] << 8) | (bytes[cur + 2] << 16);
        if ((sL & 0x800000) != 0) sL |= ~0xFFFFFF;
        left[i] = sL / scale;
        cur += 3;
        if (channels > 1) {
          var sR = bytes[cur] | (bytes[cur + 1] << 8) | (bytes[cur + 2] << 16);
          if ((sR & 0x800000) != 0) sR |= ~0xFFFFFF;
          right[i] = sR / scale;
          cur += 3;
        } else {
          right[i] = left[i];
        }
      }
    } else if (bitDepth == 32) {
      for (var i = 0; i < totalFrames; i++) {
        left[i] = bd.getFloat32(cur, Endian.little).clamp(-1.0, 1.0);
        cur += 4;
        right[i] =
            (channels > 1)
                ? bd.getFloat32(cur, Endian.little).clamp(-1.0, 1.0)
                : left[i];
        if (channels > 1) cur += 4;
      }
    } else {
      const scale = 32767.0;
      for (var i = 0; i < totalFrames; i++) {
        left[i] = bd.getInt16(cur, Endian.little) / scale;
        cur += 2;
        right[i] =
            (channels > 1) ? bd.getInt16(cur, Endian.little) / scale : left[i];
        if (channels > 1) cur += 2;
      }
    }
    return DecodedWavAudio(
      sampleRate: sampleRate,
      channels: channels,
      bitDepth: bitDepth,
      left: left,
      right: right,
    );
  }
}

/// Extracts the display basename (e.g. `"take1.wav"`) from a sample path.
String audioSampleBasename(String path) {
  final trimmed = path.trim().replaceAll('"', '');
  final slash = math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  if (slash >= 0 && slash < trimmed.length - 1) {
    return trimmed.substring(slash + 1);
  }
  return trimmed;
}

/// Derives a canonical lowercase snake_case Tona track identifier from a sample filename.
String deriveAudioTrackBaseIdent(String samplePath) {
  final base = audioSampleBasename(samplePath);
  final dot = base.lastIndexOf('.');
  final stem = dot > 0 ? base.substring(0, dot) : base;
  final buf = StringBuffer();
  bool prevUnderscore = false;
  for (int i = 0; i < stem.length; i++) {
    final c = stem.codeUnitAt(i);
    final isUpper = c >= 0x41 && c <= 0x5A;
    final isLower = c >= 0x61 && c <= 0x7A;
    final isDigit = c >= 0x30 && c <= 0x39;
    if (isUpper) {
      buf.writeCharCode(c + 32);
      prevUnderscore = false;
    } else if (isLower || isDigit) {
      buf.writeCharCode(c);
      prevUnderscore = false;
    } else if (!prevUnderscore && buf.isNotEmpty) {
      buf.writeCharCode(0x5F);
      prevUnderscore = true;
    }
  }
  var out = buf.toString();
  while (out.endsWith('_')) {
    out = out.substring(0, out.length - 1);
  }
  if (out.isEmpty) return 'audio';
  final first = out.codeUnitAt(0);
  if (first >= 0x30 && first <= 0x39) return 'audio_$out';
  return out;
}

bool _isScriptIdentChar(int c) =>
    (c >= 0x41 && c <= 0x5A) ||
    (c >= 0x61 && c <= 0x7A) ||
    (c >= 0x30 && c <= 0x39) ||
    c == 0x5F;

/// Returns all declared `<ident> = ...` track identifiers in [source] (read-only display helper).
Set<String> extractDeclaredTrackIdentifiers(String source) {
  final out = <String>{};
  for (final rawLine in source.split('\n')) {
    final t = rawLine.trimLeft();
    if (t.isEmpty || t.startsWith('//') || t.startsWith('#')) continue;
    final clean = t.startsWith('let ') ? t.substring(4).trimLeft() : t;
    int end = 0;
    while (end < clean.length && _isScriptIdentChar(clean.codeUnitAt(end))) {
      end++;
    }
    if (end == 0) continue;
    final ident = clean.substring(0, end);
    int k = end;
    while (k < clean.length &&
        (clean.codeUnitAt(k) == 0x20 || clean.codeUnitAt(k) == 0x09)) {
      k++;
    }
    if (k < clean.length && clean.codeUnitAt(k) == 0x3D) {
      if (ident != 'bpm' && ident != 'root' && ident != 'scale') {
        out.add(ident);
      }
    }
  }
  return out;
}

/// Returns declared `<ident> = Audio(...)` / `AudioIn(...)` track identifiers in [source] (read-only helper).
Set<String> extractDeclaredAudioTrackIds(String source) {
  final out = <String>{};
  for (final rawLine in source.split('\n')) {
    final t = rawLine.trimLeft();
    if (t.isEmpty || t.startsWith('//') || t.startsWith('#')) continue;
    final clean = t.startsWith('let ') ? t.substring(4).trimLeft() : t;
    final eq = clean.indexOf('=');
    if (eq <= 0) continue;
    final ident = clean.substring(0, eq).trim();
    if (ident.isEmpty) continue;
    final rhs = clean.substring(eq + 1).trimLeft();
    if (rhs.startsWith('Audio(') || rhs.startsWith('AudioIn(')) {
      out.add(ident);
    }
  }
  return out;
}

/// Sanitizes an uploaded or dropped audio filename to safe ASCII characters.
String sanitizeAudioSampleFileName(String raw) {
  final buf = StringBuffer();
  for (int i = 0; i < raw.length; i++) {
    final c = raw.codeUnitAt(i);
    if ((c >= 0x30 && c <= 0x39) ||
        (c >= 0x41 && c <= 0x5A) ||
        (c >= 0x61 && c <= 0x7A) ||
        c == 0x5F ||
        c == 0x2E ||
        c == 0x2D) {
      buf.writeCharCode(c);
    } else {
      buf.writeCharCode(0x5F);
    }
  }
  return buf.toString();
}

/// Decodes raw WAV bytes into interleaved PCM, duration, sample rate, channels, and signed pyramid.
({
  double durationSec,
  Float32List? interleavedPcm,
  int sampleRate,
  int channels,
  ClipWaveformPyramidData? pyramid,
})
decodeWavBytesForSampleBank(Uint8List uint8) {
  double durationSec = 2.0;
  Float32List? interleavedPcm;
  int sampleRate = 44100;
  int channels = 1;
  ClipWaveformPyramidData? pyramid = ClipWaveformPyramidData.tryFromWavBytes(
    uint8,
  );
  try {
    final decoded = DecodedWavAudio.fromBytes(uint8);
    if (decoded.sampleRate > 0 && decoded.left.isNotEmpty) {
      durationSec = decoded.left.length / decoded.sampleRate;
      sampleRate = decoded.sampleRate;
      final hasRight = decoded.right.length == decoded.left.length;
      channels = hasRight ? 2 : 1;
      if (hasRight) {
        final buf = Float32List(decoded.left.length * 2);
        for (int i = 0; i < decoded.left.length; i++) {
          buf[i * 2] = decoded.left[i];
          buf[i * 2 + 1] = decoded.right[i];
        }
        interleavedPcm = buf;
      } else {
        interleavedPcm = Float32List.fromList(decoded.left);
      }
      pyramid ??= ClipWaveformPyramidData.fromInterleavedPcm(
        interleavedPcm,
        channels: channels,
        sampleRate: sampleRate.toDouble(),
      );
    }
  } on FormatException catch (err) {
    debugPrint('[decodeWavBytesForSampleBank] non-WAV format fallback: $err');
  } on RangeError catch (err) {
    debugPrint('[decodeWavBytesForSampleBank] truncated header fallback: $err');
  }
  return (
    durationSec: durationSec,
    interleavedPcm: interleavedPcm,
    sampleRate: sampleRate,
    channels: channels,
    pyramid: pyramid,
  );
}

/// Parses legacy `// track: start..end` clip range directives from lane comment headers.
List<({String section, String trackId, double startBar, double endBar})>
parseLegacySongClipDirectives(String code) {
  final results =
      <({String section, String trackId, double startBar, double endBar})>[];
  int searchFrom = 0;
  while (searchFrom < code.length) {
    final dotsIdx = code.indexOf('..', searchFrom);
    if (dotsIdx < 0) break;
    searchFrom = dotsIdx + 2;
    var left = code.substring(0, dotsIdx).trimRight();
    for (final suffix in const <String>['.bars', '.bar', 'bars', 'bar']) {
      if (left.endsWith(suffix)) {
        final prevIdx = left.length - suffix.length - 1;
        final valid =
            suffix.startsWith('.') ||
            (prevIdx >= 0 &&
                left.codeUnitAt(prevIdx) >= 0x30 &&
                left.codeUnitAt(prevIdx) <= 0x39);
        if (valid) {
          left = left.substring(0, left.length - suffix.length).trimRight();
          break;
        }
      }
    }
    int numStart = left.length;
    while (numStart > 0) {
      final cu = left.codeUnitAt(numStart - 1);
      if ((cu >= 0x30 && cu <= 0x39) || cu == 0x2E) {
        numStart--;
      } else {
        break;
      }
    }
    if (numStart == left.length) continue;
    final startBar = double.tryParse(left.substring(numStart));
    if (startBar == null) continue;
    final beforeNum = left.substring(0, numStart).trimRight();
    if (!beforeNum.endsWith(':')) continue;
    final beforeColon =
        beforeNum.substring(0, beforeNum.length - 1).trimRight();
    int idStart = beforeColon.length;
    while (idStart > 0 &&
        _isScriptIdentChar(beforeColon.codeUnitAt(idStart - 1))) {
      idStart--;
    }
    if (idStart == beforeColon.length) continue;
    final trackId = beforeColon.substring(idStart);
    final right = code.substring(dotsIdx + 2).trimLeft();
    int endIdx = 0;
    while (endIdx < right.length &&
        ((right.codeUnitAt(endIdx) >= 0x30 &&
                right.codeUnitAt(endIdx) <= 0x39) ||
            right.codeUnitAt(endIdx) == 0x2E)) {
      endIdx++;
    }
    while (endIdx > 0 && right.codeUnitAt(endIdx - 1) == 0x2E) {
      endIdx--;
    }
    final endBar = double.tryParse(right.substring(0, endIdx));
    if (endBar == null || endBar <= startBar) continue;
    String section = 'loop';
    final atIdx = beforeColon.lastIndexOf('@');
    if (atIdx >= 0 && atIdx + 1 < beforeColon.length) {
      int secEnd = atIdx + 1;
      while (secEnd < beforeColon.length &&
          _isScriptIdentChar(beforeColon.codeUnitAt(secEnd))) {
        secEnd++;
      }
      if (secEnd > atIdx + 1) {
        section = beforeColon.substring(atIdx + 1, secEnd);
      }
    }
    results.add((
      section: section,
      trackId: trackId,
      startBar: startBar,
      endBar: endBar,
    ));
  }
  return results;
}

/// Lifecycle hooks bound lazily by `TonaStudioTimelineCompWarpExt` so controller
/// project transitions and `Ctrl+Z` undo/redo invalidate or clear warp-marker state
/// without introducing cross-feature circular imports (`M40.8f`).
final Expando<({void Function() clearAll, void Function() invalidateHydration})>
clipWarpControllerHooksExpando =
    Expando<({void Function() clearAll, void Function() invalidateHydration})>(
      'TonaClipWarpControllerHooks',
    );
