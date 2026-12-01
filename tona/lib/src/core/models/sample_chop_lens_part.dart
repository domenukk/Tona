part of 'sample_chop_models.dart';

/// Canonical Tona time-stretch / warp mode for `Sample(...)` and `Audio(...)` tracks.
enum SampleWarpMode {
  beats('Beats', '#beats', 0.0),
  tones('Tones', '#complex', 1.0),
  texture('Texture', '#complex_pro', 2.0),
  rePitch('Re-Pitch', '#off', 3.0);

  const SampleWarpMode(this.label, this.tonaTag, this.engineIndex);

  final String label;
  final String tonaTag;
  final double engineIndex;

  SampleWarpMode get next =>
      SampleWarpMode.values[(index + 1) % SampleWarpMode.values.length];

  static SampleWarpMode fromLabelOrTag(String? raw) {
    if (raw == null || raw.trim().isEmpty) return SampleWarpMode.beats;
    final clean = raw.trim().toLowerCase();
    final stripped = clean.startsWith('#') ? clean.substring(1) : clean;
    return switch (stripped) {
      'beats' || 'beat' || 'drums' => SampleWarpMode.beats,
      'complex' || 'tones' || 'tone' || 'melodic' => SampleWarpMode.tones,
      'complex_pro' ||
      'complexpro' ||
      'texture' ||
      'ambient' ||
      'grain' => SampleWarpMode.texture,
      'off' ||
      'none' ||
      're-pitch' ||
      'repitch' ||
      'false' => SampleWarpMode.rePitch,
      _ => SampleWarpMode.beats,
    };
  }
}

/// First-class AST Lens for a `Sample("...").slice(N, start: ..., end: ..., pitch: ...)`
/// instrument and its slice sequence.
@immutable
class SampleChopLens {
  const SampleChopLens({
    required this.sampleIndex,
    required this.instrumentId,
    required this.samplePath,
    required this.sliceCount,
    required this.startRatio,
    required this.endRatio,
    required this.pitchSemitones,
    required this.cutoffHz,
    required this.resonanceQ,
    required this.sectionName,
    required this.steps,
    required this.waveformPeaks,
    this.filterMode = SampleFilterMode.lowPass,
    this.warpMode = SampleWarpMode.beats,
    this.customSliceMarkers,
    this.fadeInRatio = 0.0,
    this.fadeOutRatio = 0.0,
  });

  factory SampleChopLens.fromJson(Map<String, dynamic> json) {
    final rawMarkers = json['custom_slice_markers'];
    List<double>? parsedMarkers;
    if (rawMarkers is List) {
      final vals = <double>[];
      for (final item in rawMarkers) {
        if (item is num && item.isFinite) {
          vals.add(item.toDouble().clamp(0.0, 1.0));
        }
      }
      if (vals.isNotEmpty) {
        parsedMarkers = List<double>.unmodifiable(vals);
      }
    }
    final rawWarp = json['warp_mode'] as String?;
    final sliceCount =
        (json['slice_count'] as num?)?.toInt() ?? parsedMarkers?.length ?? 16;
    return SampleChopLens(
      sampleIndex: (json['sample_index'] as num?)?.toInt() ?? 0,
      instrumentId: (json['instrument_id'] as String?) ?? '',
      samplePath: (json['sample_path'] as String?) ?? 'drum_break_120bpm.wav',
      sliceCount: sliceCount.clamp(1, 64),
      startRatio: (json['start_ratio'] as num?)?.toDouble() ?? 0.0,
      endRatio: (json['end_ratio'] as num?)?.toDouble() ?? 1.0,
      pitchSemitones: (json['pitch_semitones'] as num?)?.toDouble() ?? 0.0,
      cutoffHz: (json['cutoff_hz'] as num?)?.toDouble() ?? 6500.0,
      resonanceQ: (json['resonance_q'] as num?)?.toDouble() ?? 0.35,
      filterMode: SampleFilterMode.fromTonalangModule(
        (json['filter_mode'] as String?) ?? 'lpf',
      ),
      warpMode: SampleWarpMode.fromLabelOrTag(rawWarp),
      customSliceMarkers: parsedMarkers,
      fadeInRatio: (json['fade_in_ratio'] as num?)?.toDouble() ?? 0.0,
      fadeOutRatio: (json['fade_out_ratio'] as num?)?.toDouble() ?? 0.0,
      sectionName: (json['section_name'] as String?) ?? 'global',
      steps: const <SampleChopStep>[],
      waveformPeaks: const <double>[],
    );
  }

  final int sampleIndex;
  final String instrumentId;
  final String samplePath;
  final int sliceCount;
  final double startRatio;
  final double endRatio;
  final double pitchSemitones;
  final double cutoffHz;
  final double resonanceQ;
  final SampleFilterMode filterMode;
  final SampleWarpMode warpMode;
  final List<double>? customSliceMarkers;
  final double fadeInRatio;
  final double fadeOutRatio;
  final String sectionName;
  final List<SampleChopStep> steps;
  final List<double> waveformPeaks;

  SampleChopLens copyWith({
    int? sampleIndex,
    String? instrumentId,
    String? samplePath,
    int? sliceCount,
    double? startRatio,
    double? endRatio,
    double? pitchSemitones,
    double? cutoffHz,
    double? resonanceQ,
    SampleFilterMode? filterMode,
    SampleWarpMode? warpMode,
    List<double>? customSliceMarkers,
    bool clearCustomSliceMarkers = false,
    double? fadeInRatio,
    double? fadeOutRatio,
    String? sectionName,
    List<SampleChopStep>? steps,
    List<double>? waveformPeaks,
  }) {
    return SampleChopLens(
      sampleIndex: sampleIndex ?? this.sampleIndex,
      instrumentId: instrumentId ?? this.instrumentId,
      samplePath: samplePath ?? this.samplePath,
      sliceCount: sliceCount ?? this.sliceCount,
      startRatio: startRatio ?? this.startRatio,
      endRatio: endRatio ?? this.endRatio,
      pitchSemitones: pitchSemitones ?? this.pitchSemitones,
      cutoffHz: cutoffHz ?? this.cutoffHz,
      resonanceQ: resonanceQ ?? this.resonanceQ,
      filterMode: filterMode ?? this.filterMode,
      warpMode: warpMode ?? this.warpMode,
      customSliceMarkers:
          clearCustomSliceMarkers
              ? null
              : (customSliceMarkers ?? this.customSliceMarkers),
      fadeInRatio: fadeInRatio ?? this.fadeInRatio,
      fadeOutRatio: fadeOutRatio ?? this.fadeOutRatio,
      sectionName: sectionName ?? this.sectionName,
      steps: steps ?? this.steps,
      waveformPeaks: waveformPeaks ?? this.waveformPeaks,
    );
  }

  static bool _isIdentStart(int c) =>
      (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x5F;

  static bool _isIdentChar(int c) =>
      _isIdentStart(c) || (c >= 0x30 && c <= 0x39);

  static bool _isDigit(int c) => c >= 0x30 && c <= 0x39;

  static Map<
    String,
    ({double loopStart, double loopEnd, double fadeIn, double fadeOut})
  >
  _parseSamplerBoundsComments(String sourceCode) {
    final boundsMap =
        <
          String,
          ({double loopStart, double loopEnd, double fadeIn, double fadeOut})
        >{};
    for (final line in sourceCode.split('\n')) {
      final cIdx = line.indexOf('//');
      if (cIdx < 0) continue;
      final comment = line.substring(cIdx + 2).trimLeft();
      if (!comment.startsWith('sampler_bounds:')) continue;
      final rest = comment.substring(15).trimLeft();
      if (rest.isEmpty || !_isIdentStart(rest.codeUnitAt(0))) continue;
      int idEnd = 1;
      while (idEnd < rest.length && _isIdentChar(rest.codeUnitAt(idEnd))) {
        idEnd++;
      }
      final bid = rest.substring(0, idEnd);
      final loopIdx = rest.indexOf('loop=', idEnd);
      final fadeIdx = rest.indexOf('fade=', idEnd);
      if (loopIdx < 0 || fadeIdx < 0) continue;
      final loopPair = _parseDotDotRange(rest, loopIdx + 5);
      final fadePair = _parseDotDotRange(rest, fadeIdx + 5);
      if (loopPair == null || fadePair == null) continue;
      boundsMap[bid] = (
        loopStart: loopPair.$1.clamp(0.0, 0.99),
        loopEnd: loopPair.$2.clamp(0.01, 1.0),
        fadeIn: fadePair.$1.clamp(0.0, 0.5),
        fadeOut: fadePair.$2.clamp(0.0, 0.5),
      );
    }
    return boundsMap;
  }

  static (double, double)? _parseDotDotRange(String text, int startIdx) {
    int end = startIdx;
    while (end < text.length && text.codeUnitAt(end) > 0x20) {
      end++;
    }
    final token = text.substring(startIdx, end);
    final dots = token.indexOf('..');
    if (dots <= 0) return null;
    final a = double.tryParse(token.substring(0, dots));
    final b = double.tryParse(token.substring(dots + 2));
    if (a == null || b == null) return null;
    return (a, b);
  }

  static int _findClosingParen(String text, int fromIdx) {
    int depth = 1;
    bool inQuotes = false;
    for (int i = fromIdx; i < text.length; i++) {
      final cu = text.codeUnitAt(i);
      if (cu == 0x22 && (i == 0 || text.codeUnitAt(i - 1) != 0x5C)) {
        inQuotes = !inQuotes;
      } else if (!inQuotes) {
        if (cu == 0x28) {
          depth++;
        } else if (cu == 0x29) {
          depth--;
          if (depth == 0) return i;
        }
      }
    }
    return -1;
  }

  static SampleWarpMode? _extractNamedWarpMode(String text) {
    for (final key in const <String>['warp_mode', 'warp']) {
      int from = 0;
      while (from < text.length) {
        final idx = text.indexOf(key, from);
        if (idx < 0) break;
        final beforeOk = idx == 0 || !_isIdentChar(text.codeUnitAt(idx - 1));
        int i = idx + key.length;
        final afterOk = i >= text.length || !_isIdentChar(text.codeUnitAt(i));
        if (beforeOk && afterOk) {
          while (i < text.length &&
              (text.codeUnitAt(i) == 0x20 || text.codeUnitAt(i) == 0x09)) {
            i++;
          }
          if (i < text.length && text.codeUnitAt(i) == 0x3A) {
            i++;
            while (i < text.length &&
                (text.codeUnitAt(i) == 0x20 || text.codeUnitAt(i) == 0x09)) {
              i++;
            }
            if (i < text.length) {
              final vStart = i;
              if (text.codeUnitAt(i) == 0x23) i++;
              while (i < text.length &&
                  (_isIdentChar(text.codeUnitAt(i)) ||
                      text.codeUnitAt(i) == 0x2D)) {
                i++;
              }
              if (i > vStart) {
                return SampleWarpMode.fromLabelOrTag(text.substring(vStart, i));
              }
            }
          }
        }
        from = idx + key.length;
      }
    }
    return null;
  }

  static int _skipSampleWsAndComments(String s, int from) {
    final n = s.length;
    int i = from;
    while (i < n) {
      final c = s.codeUnitAt(i);
      if (c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D) {
        i++;
        continue;
      }
      if (c == 0x2F && i + 1 < n && s.codeUnitAt(i + 1) == 0x2F) {
        i += 2;
        while (i < n && s.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (c == 0x2F && i + 1 < n && s.codeUnitAt(i + 1) == 0x2A) {
        i += 2;
        while (i + 1 < n &&
            !(s.codeUnitAt(i) == 0x2A && s.codeUnitAt(i + 1) == 0x2F)) {
          i++;
        }
        i = (i + 2).clamp(0, n);
        continue;
      }
      break;
    }
    return i;
  }

  static int _collectMethodChainEnd(String s, int afterBaseClose) {
    final n = s.length;
    int chainEnd = afterBaseClose;
    while (true) {
      final dotPos = _skipSampleWsAndComments(s, chainEnd);
      if (dotPos >= n || s.codeUnitAt(dotPos) != 0x2E) break;
      final mStart = _skipSampleWsAndComments(s, dotPos + 1);
      int mEnd = mStart;
      while (mEnd < n && _isIdentChar(s.codeUnitAt(mEnd))) {
        mEnd++;
      }
      if (mEnd <= mStart) break;
      final openP = _skipSampleWsAndComments(s, mEnd);
      if (openP < n && s.codeUnitAt(openP) == 0x28) {
        final closeP = _findClosingParen(s, openP + 1);
        if (closeP > openP) {
          chainEnd = closeP + 1;
          continue;
        }
        break;
      }
      chainEnd = mEnd;
    }
    return chainEnd;
  }

  static List<({String id, String path, String ctorArgs, String chainSuffix})>
  _scanSampleDeclarations(String sourceCode) {
    final out =
        <({String id, String path, String ctorArgs, String chainSuffix})>[];
    final n = sourceCode.length;
    int i = 0;
    while (i < n) {
      i = _skipSampleWsAndComments(sourceCode, i);
      if (i >= n) break;
      final cu = sourceCode.codeUnitAt(i);
      if (cu == 0x22) {
        i++;
        while (i < n) {
          if (sourceCode.codeUnitAt(i) == 0x22 &&
              sourceCode.codeUnitAt(i - 1) != 0x5C) {
            i++;
            break;
          }
          i++;
        }
        continue;
      }
      if (!_isIdentStart(cu)) {
        i++;
        continue;
      }
      int idStart = i;
      if (sourceCode.startsWith('let ', i) &&
          i + 4 < n &&
          !_isIdentChar(sourceCode.codeUnitAt(i + 3))) {
        idStart = _skipSampleWsAndComments(sourceCode, i + 3);
      }
      int idEnd = idStart;
      while (idEnd < n && _isIdentChar(sourceCode.codeUnitAt(idEnd))) {
        idEnd++;
      }
      if (idEnd <= idStart) {
        i++;
        continue;
      }
      final id = sourceCode.substring(idStart, idEnd);
      final eqIdx = _skipSampleWsAndComments(sourceCode, idEnd);
      if (eqIdx >= n ||
          sourceCode.codeUnitAt(eqIdx) != 0x3D ||
          (eqIdx + 1 < n &&
              (sourceCode.codeUnitAt(eqIdx + 1) == 0x3D ||
                  sourceCode.codeUnitAt(eqIdx + 1) == 0x3E))) {
        i = idEnd;
        continue;
      }
      final rhs = _skipSampleWsAndComments(sourceCode, eqIdx + 1);
      int kwLen = 0;
      if (sourceCode.startsWith('Sampler', rhs) &&
          (rhs + 7 >= n || !_isIdentChar(sourceCode.codeUnitAt(rhs + 7)))) {
        kwLen = 7;
      } else if (sourceCode.startsWith('Sample', rhs) &&
          (rhs + 6 >= n || !_isIdentChar(sourceCode.codeUnitAt(rhs + 6)))) {
        kwLen = 6;
      }
      if (kwLen == 0) {
        i = rhs;
        continue;
      }
      final openPos = _skipSampleWsAndComments(sourceCode, rhs + kwLen);
      if (openPos < n && sourceCode.codeUnitAt(openPos) == 0x28) {
        final closeP = _findClosingParen(sourceCode, openPos + 1);
        if (closeP > openPos) {
          final inside = sourceCode.substring(openPos + 1, closeP);
          final qStart = inside.indexOf('"');
          final qEnd = qStart >= 0 ? inside.indexOf('"', qStart + 1) : -1;
          if (qStart >= 0 && qEnd > qStart) {
            final path = inside.substring(qStart + 1, qEnd);
            final suffixEnd = _collectMethodChainEnd(sourceCode, closeP + 1);
            out.add((
              id: id,
              path: path.isEmpty ? 'drum_break_120bpm.wav' : path,
              ctorArgs: inside.substring(qEnd + 1),
              chainSuffix: sourceCode.substring(closeP + 1, suffixEnd),
            ));
            i = suffixEnd;
            continue;
          }
        }
      } else if (openPos < n && sourceCode.codeUnitAt(openPos) == 0x7B) {
        final closeBrace = sourceCode.indexOf('}', openPos + 1);
        if (closeBrace > openPos) {
          final block = sourceCode.substring(openPos + 1, closeBrace);
          final sampleKey = block.indexOf('sample');
          if (sampleKey >= 0) {
            final colonIdx = block.indexOf(':', sampleKey + 6);
            final qStart =
                colonIdx >= 0 ? block.indexOf('"', colonIdx + 1) : -1;
            final qEnd = qStart >= 0 ? block.indexOf('"', qStart + 1) : -1;
            if (qStart >= 0 && qEnd > qStart) {
              final path = block.substring(qStart + 1, qEnd);
              final suffixEnd = _collectMethodChainEnd(
                sourceCode,
                closeBrace + 1,
              );
              out.add((
                id: id,
                path: path.isEmpty ? 'drum_break_120bpm.wav' : path,
                ctorArgs: block,
                chainSuffix: sourceCode.substring(closeBrace + 1, suffixEnd),
              ));
              i = suffixEnd;
              continue;
            }
          }
        }
      }
      i = rhs + kwLen;
    }
    return out;
  }

  static List<double> _parseSliceArrayMarkers(String bracketInner) {
    final vals = <double>[];
    int i = 0;
    final n = bracketInner.length;
    while (i < n) {
      while (i < n &&
          (bracketInner.codeUnitAt(i) <= 0x20 ||
              bracketInner.codeUnitAt(i) == 0x2C)) {
        i++;
      }
      if (i >= n) break;
      final start = i;
      while (i < n &&
          bracketInner.codeUnitAt(i) > 0x20 &&
          bracketInner.codeUnitAt(i) != 0x2C) {
        i++;
      }
      final v = double.tryParse(bracketInner.substring(start, i));
      if (v != null && v.isFinite) {
        vals.add(v.clamp(0.0, 1.0));
      }
    }
    return vals.isEmpty ? const <double>[] : List<double>.unmodifiable(vals);
  }

  static ({
    String? leadingDigits,
    List<double>? customMarkers,
    String namedArgs,
  })?
  _extractSliceOrChopCall(String chainSuffix) {
    final sIdx = chainSuffix.indexOf('.slice(');
    final cIdx = chainSuffix.indexOf('.chop(');
    int callIdx = -1;
    int prefixLen = 0;
    if (sIdx >= 0 && (cIdx < 0 || sIdx <= cIdx)) {
      callIdx = sIdx;
      prefixLen = 7;
    } else if (cIdx >= 0) {
      callIdx = cIdx;
      prefixLen = 6;
    }
    if (callIdx < 0) return null;
    final argsStart = callIdx + prefixLen;
    final argsEnd = chainSuffix.indexOf(')', argsStart);
    if (argsEnd < argsStart) return null;
    final inside = chainSuffix.substring(argsStart, argsEnd).trimLeft();
    if (inside.isNotEmpty && inside.codeUnitAt(0) == 0x5B) {
      final closeBracket = inside.indexOf(']', 1);
      if (closeBracket > 0) {
        final markers = _parseSliceArrayMarkers(
          inside.substring(1, closeBracket),
        );
        return (
          leadingDigits: markers.isNotEmpty ? '${markers.length}' : null,
          customMarkers: markers.isNotEmpty ? markers : null,
          namedArgs: inside.substring(closeBracket + 1),
        );
      }
    }
    int dEnd = 0;
    while (dEnd < inside.length && _isDigit(inside.codeUnitAt(dEnd))) {
      dEnd++;
    }
    return (
      leadingDigits: dEnd > 0 ? inside.substring(0, dEnd) : null,
      customMarkers: null,
      namedArgs: inside.substring(dEnd),
    );
  }

  static (String, String)? _extractTrimOrWindowCall(String chainSuffix) {
    final tIdx = chainSuffix.indexOf('.trim(');
    final wIdx = chainSuffix.indexOf('.window(');
    int callIdx = -1;
    int prefixLen = 0;
    if (tIdx >= 0 && (wIdx < 0 || tIdx <= wIdx)) {
      callIdx = tIdx;
      prefixLen = 6;
    } else if (wIdx >= 0) {
      callIdx = wIdx;
      prefixLen = 8;
    }
    if (callIdx < 0) return null;
    final argsStart = callIdx + prefixLen;
    final argsEnd = chainSuffix.indexOf(')', argsStart);
    if (argsEnd < argsStart) return null;
    final inside = chainSuffix.substring(argsStart, argsEnd);
    final comma = inside.indexOf(',');
    if (comma <= 0) return null;
    return (
      inside.substring(0, comma).trim(),
      inside.substring(comma + 1).trim(),
    );
  }

  static String? _extractNamedArgNumber(
    String text,
    List<String> keys, {
    bool allowNegative = false,
  }) {
    for (final key in keys) {
      int from = 0;
      while (from < text.length) {
        final idx = text.indexOf(key, from);
        if (idx < 0) break;
        final beforeOk = idx == 0 || !_isIdentChar(text.codeUnitAt(idx - 1));
        int i = idx + key.length;
        final afterKeyOk =
            i >= text.length || !_isIdentChar(text.codeUnitAt(i));
        if (beforeOk && afterKeyOk) {
          while (i < text.length &&
              (text.codeUnitAt(i) == 0x20 || text.codeUnitAt(i) == 0x09)) {
            i++;
          }
          if (i < text.length && text.codeUnitAt(i) == 0x3A) {
            i++;
            while (i < text.length &&
                (text.codeUnitAt(i) == 0x20 || text.codeUnitAt(i) == 0x09)) {
              i++;
            }
            final nStart = i;
            if (allowNegative &&
                i < text.length &&
                text.codeUnitAt(i) == 0x2D) {
              i++;
            }
            final dStart = i;
            while (i < text.length &&
                (_isDigit(text.codeUnitAt(i)) || text.codeUnitAt(i) == 0x2E)) {
              i++;
            }
            if (i > dStart) return text.substring(nStart, i);
          }
        }
        from = idx + key.length;
      }
    }
    return null;
  }

  static List<
    ({
      int start,
      int? overrideSlices,
      List<double>? overrideMarkers,
      String rawPattern,
    })
  >
  _scanPlayMatches(String sourceCode, String id) {
    final matches =
        <
          ({
            int start,
            int? overrideSlices,
            List<double>? overrideMarkers,
            String rawPattern,
          })
        >[];
    int searchFrom = 0;
    final n = sourceCode.length;
    while (searchFrom < n) {
      final idx = sourceCode.indexOf(id, searchFrom);
      if (idx < 0) break;
      searchFrom = idx + id.length;
      if (idx > 0 && _isIdentChar(sourceCode.codeUnitAt(idx - 1))) continue;
      int cur = idx + id.length;
      if (cur < n && _isIdentChar(sourceCode.codeUnitAt(cur))) continue;

      int? overrideSlices;
      List<double>? overrideMarkers;
      if (sourceCode.startsWith('.slice(', cur) ||
          sourceCode.startsWith('.chop(', cur)) {
        final openParen = sourceCode.indexOf('(', cur);
        final closeParen = sourceCode.indexOf(')', openParen + 1);
        if (closeParen > openParen) {
          final inside =
              sourceCode.substring(openParen + 1, closeParen).trimLeft();
          if (inside.isNotEmpty && inside.codeUnitAt(0) == 0x5B) {
            final closeBracket = inside.indexOf(']', 1);
            if (closeBracket > 0) {
              final markers = _parseSliceArrayMarkers(
                inside.substring(1, closeBracket),
              );
              if (markers.isNotEmpty) {
                overrideSlices = markers.length;
                overrideMarkers = markers;
                cur = closeParen + 1;
              }
            }
          } else {
            int dEnd = 0;
            while (dEnd < inside.length && _isDigit(inside.codeUnitAt(dEnd))) {
              dEnd++;
            }
            if (dEnd > 0) {
              overrideSlices = int.tryParse(inside.substring(0, dEnd));
              cur = closeParen + 1;
            }
          }
        }
      }
      if (sourceCode.startsWith('.play', cur) &&
          (cur + 5 >= n || !_isIdentChar(sourceCode.codeUnitAt(cur + 5)))) {
        cur += 5;
      }
      while (cur < n) {
        final c = sourceCode.codeUnitAt(cur);
        if (c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D) {
          cur++;
        } else {
          break;
        }
      }
      if (cur < n && sourceCode.codeUnitAt(cur) == 0x5B) {
        final closeB = sourceCode.indexOf(']', cur + 1);
        if (closeB > cur + 1) {
          matches.add((
            start: idx,
            overrideSlices: overrideSlices,
            overrideMarkers: overrideMarkers,
            rawPattern: sourceCode.substring(cur + 1, closeB),
          ));
          searchFrom = closeB + 1;
        }
      } else if (cur < n && sourceCode.codeUnitAt(cur) == 0x28) {
        int q = cur + 1;
        while (q < n &&
            (sourceCode.codeUnitAt(q) == 0x20 ||
                sourceCode.codeUnitAt(q) == 0x09)) {
          q++;
        }
        if (q < n && sourceCode.codeUnitAt(q) == 0x22) {
          final qEnd = sourceCode.indexOf('"', q + 1);
          if (qEnd > q + 1) {
            int pClose = qEnd + 1;
            while (pClose < n &&
                (sourceCode.codeUnitAt(pClose) == 0x20 ||
                    sourceCode.codeUnitAt(pClose) == 0x09)) {
              pClose++;
            }
            if (pClose < n && sourceCode.codeUnitAt(pClose) == 0x29) {
              matches.add((
                start: idx,
                overrideSlices: overrideSlices,
                overrideMarkers: overrideMarkers,
                rawPattern: sourceCode.substring(q + 1, qEnd),
              ));
              searchFrom = pClose + 1;
            }
          }
        }
      }
    }
    return matches;
  }

  static List<String> _splitPatternTokens(String rawPattern) {
    final tokens = <String>[];
    int i = 0;
    final n = rawPattern.length;
    while (i < n) {
      while (i < n &&
          (rawPattern.codeUnitAt(i) <= 0x20 ||
              rawPattern.codeUnitAt(i) == 0x2C)) {
        i++;
      }
      if (i >= n) break;
      final start = i;
      while (i < n &&
          rawPattern.codeUnitAt(i) > 0x20 &&
          rawPattern.codeUnitAt(i) != 0x2C) {
        i++;
      }
      tokens.add(rawPattern.substring(start, i));
    }
    return tokens;
  }

  /// Alias for [extractFromScript] to extract all sample chop lenses from [sourceCode].
  static List<SampleChopLens> extractAll(String sourceCode) =>
      extractFromScript(sourceCode);

  /// Extracts all `Sample("...")` instruments and their slice patterns from [sourceCode].
  static List<SampleChopLens> extractFromScript(String sourceCode) {
    final results = <SampleChopLens>[];
    final boundsMap = _parseSamplerBoundsComments(sourceCode);
    final declMap =
        <
          String,
          ({
            String path,
            int slices,
            List<double>? customMarkers,
            double start,
            double end,
            double pitch,
            double cutoff,
            double res,
            SampleFilterMode filterMode,
            SampleWarpMode warpMode,
            double fadeIn,
            double fadeOut,
          })
        >{};

    for (final decl in _scanSampleDeclarations(sourceCode)) {
      final id = decl.id;
      final path = decl.path;
      final chainSuffix = decl.chainSuffix;
      final resolvedWarpMode =
          _extractNamedWarpMode(decl.ctorArgs) ??
          _extractNamedWarpMode(chainSuffix) ??
          SampleWarpMode.beats;

      final sliceCall = _extractSliceOrChopCall(chainSuffix);
      final slices = int.tryParse(sliceCall?.leadingDigits ?? '') ?? 16;
      final customMarkers = sliceCall?.customMarkers;
      final sliceNamedArgs = sliceCall?.namedArgs ?? '';
      final trimCall = _extractTrimOrWindowCall(chainSuffix);

      final startNamed = _extractNamedArgNumber(sliceNamedArgs, const <String>[
        'start',
        'from',
        'start_ratio',
      ]);
      final endNamed = _extractNamedArgNumber(sliceNamedArgs, const <String>[
        'end',
        'to',
        'end_ratio',
      ]);
      final pitchNamed = _extractNamedArgNumber(sliceNamedArgs, const <String>[
        'pitch',
        'transpose',
        'pitch_shift',
      ], allowNegative: true);

      final bounds = boundsMap[id];
      final resolvedStart =
          double.tryParse(startNamed ?? trimCall?.$1 ?? '') ??
          bounds?.loopStart ??
          0.0;
      final resolvedEnd =
          double.tryParse(endNamed ?? trimCall?.$2 ?? '') ??
          bounds?.loopEnd ??
          1.0;
      final resolvedPitch = double.tryParse(pitchNamed ?? '') ?? 0.0;

      declMap[id] = (
        path: path,
        slices: slices.clamp(1, 64),
        customMarkers: customMarkers,
        start: resolvedStart.clamp(0.0, 0.99),
        end: resolvedEnd.clamp((resolvedStart + 0.01).clamp(0.01, 1.0), 1.0),
        pitch: resolvedPitch.clamp(-24.0, 24.0),
        cutoff: _extractFilterCutoff(chainSuffix, 6500.0),
        res: _extractFilterResonance(chainSuffix, 0.35),
        filterMode: _extractFilterMode(chainSuffix),
        warpMode: resolvedWarpMode,
        fadeIn: bounds?.fadeIn ?? 0.0,
        fadeOut: bounds?.fadeOut ?? 0.0,
      );
    }

    int sampleIdx = 0;
    for (final entry in declMap.entries) {
      final id = entry.key;
      final meta = entry.value;
      final playMatches = _scanPlayMatches(sourceCode, id);
      if (playMatches.isEmpty) {
        final defaultSteps = List<SampleChopStep>.generate(
          16,
          (int i) => SampleChopStep(
            stepIndex: i,
            sliceIndex: i < meta.slices ? i : i % meta.slices,
          ),
          growable: false,
        );
        results.add(
          SampleChopLens(
            sampleIndex: sampleIdx++,
            instrumentId: id,
            samplePath: meta.path,
            sliceCount: meta.slices,
            startRatio: meta.start,
            endRatio: meta.end,
            pitchSemitones: meta.pitch,
            cutoffHz: meta.cutoff,
            resonanceQ: meta.res,
            filterMode: meta.filterMode,
            warpMode: meta.warpMode,
            customSliceMarkers: meta.customMarkers,
            fadeInRatio: meta.fadeIn,
            fadeOutRatio: meta.fadeOut,
            sectionName: 'global',
            steps: defaultSteps,
            waveformPeaks: const <double>[],
          ),
        );
      } else {
        for (final pm in playMatches) {
          final tokens = _splitPatternTokens(pm.rawPattern);
          final steps = <SampleChopStep>[];
          for (int i = 0; i < tokens.length; i++) {
            steps.add(SampleChopStep.parseToken(i, tokens[i]));
          }
          while (steps.length < 8) {
            steps.add(SampleChopStep(stepIndex: steps.length, sliceIndex: -1));
          }
          results.add(
            SampleChopLens(
              sampleIndex: sampleIdx++,
              instrumentId: id,
              samplePath: meta.path,
              sliceCount: pm.overrideSlices ?? meta.slices,
              startRatio: meta.start,
              endRatio: meta.end,
              pitchSemitones: meta.pitch,
              cutoffHz: meta.cutoff,
              resonanceQ: meta.res,
              filterMode: meta.filterMode,
              warpMode: meta.warpMode,
              customSliceMarkers: pm.overrideMarkers ?? meta.customMarkers,
              fadeInRatio: meta.fadeIn,
              fadeOutRatio: meta.fadeOut,
              sectionName: _findEnclosingSection(sourceCode, pm.start),
              steps: steps,
              waveformPeaks: const <double>[],
            ),
          );
        }
      }
    }
    return results;
  }

  static String _findEnclosingSection(String sourceCode, int byteOffset) {
    String current = 'global';
    int searchFrom = 0;
    final limit = byteOffset.clamp(0, sourceCode.length);
    while (searchFrom < limit) {
      final hashIdx = sourceCode.indexOf('#', searchFrom);
      if (hashIdx < 0 || hashIdx > limit) break;
      searchFrom = hashIdx + 1;
      if (hashIdx + 1 >= sourceCode.length ||
          !_isIdentStart(sourceCode.codeUnitAt(hashIdx + 1))) {
        continue;
      }
      int idEnd = hashIdx + 2;
      while (idEnd < sourceCode.length &&
          _isIdentChar(sourceCode.codeUnitAt(idEnd))) {
        idEnd++;
      }
      final secName = sourceCode.substring(hashIdx + 1, idEnd);
      int p = idEnd;
      while (p < sourceCode.length &&
          (sourceCode.codeUnitAt(p) == 0x20 ||
              sourceCode.codeUnitAt(p) == 0x09)) {
        p++;
      }
      if (p == idEnd) continue;
      final numStart = p;
      while (p < sourceCode.length &&
          (_isDigit(sourceCode.codeUnitAt(p)) ||
              sourceCode.codeUnitAt(p) == 0x2E)) {
        p++;
      }
      if (p > numStart && sourceCode.startsWith('bars', p)) {
        p += 4;
        while (p < sourceCode.length &&
            (sourceCode.codeUnitAt(p) == 0x20 ||
                sourceCode.codeUnitAt(p) == 0x09 ||
                sourceCode.codeUnitAt(p) == 0x0A ||
                sourceCode.codeUnitAt(p) == 0x0D)) {
          p++;
        }
        if (p < sourceCode.length && sourceCode.codeUnitAt(p) == 0x7B) {
          current = secName;
        }
      }
    }
    return current;
  }

  static ({String mode, String args})? _findFilterCall(String chainSuffix) {
    int bestIdx = -1;
    String bestMode = '';
    for (final mode in const <String>['lpf', 'hpf', 'bpf']) {
      final idx = chainSuffix.indexOf('.$mode(');
      if (idx >= 0 && (bestIdx < 0 || idx < bestIdx)) {
        bestIdx = idx;
        bestMode = mode;
      }
    }
    if (bestIdx < 0) return null;
    final argsStart = bestIdx + bestMode.length + 2;
    final argsEnd = chainSuffix.indexOf(')', argsStart);
    final args =
        argsEnd >= argsStart
            ? chainSuffix.substring(argsStart, argsEnd)
            : chainSuffix.substring(argsStart);
    return (mode: bestMode, args: args);
  }

  static SampleFilterMode _extractFilterMode(String chainSuffix) {
    final call = _findFilterCall(chainSuffix);
    if (call != null) {
      return SampleFilterMode.fromTonalangModule(call.mode);
    }
    return SampleFilterMode.lowPass;
  }

  static double _extractFilterCutoff(String chainSuffix, double fallback) {
    final call = _findFilterCall(chainSuffix);
    if (call == null) return fallback;
    var t = call.args.trimLeft();
    if (t.startsWith('cutoff')) {
      t = t.substring(6).trimLeft();
      if (t.startsWith(':')) t = t.substring(1).trimLeft();
    }
    int dEnd = 0;
    while (dEnd < t.length &&
        (_isDigit(t.codeUnitAt(dEnd)) || t.codeUnitAt(dEnd) == 0x2E)) {
      dEnd++;
    }
    while (dEnd > 0 && t.codeUnitAt(dEnd - 1) == 0x2E) {
      dEnd--;
    }
    if (dEnd > 0) {
      final parsed = double.tryParse(t.substring(0, dEnd));
      if (parsed != null) {
        final unitTail = t.substring(dEnd).trimLeft().toLowerCase();
        return unitTail.startsWith('khz') ? parsed * 1000.0 : parsed;
      }
    }
    return fallback;
  }

  static double _extractFilterResonance(String chainSuffix, double fallback) {
    final call = _findFilterCall(chainSuffix);
    if (call == null) return fallback;
    final resStr = _extractNamedArgNumber(call.args, const <String>[
      'res',
      'resonance',
      'q',
    ]);
    if (resStr != null) {
      return double.tryParse(resStr) ?? fallback;
    }
    return fallback;
  }

  /// Generates a structured [StudioIntent] for declaring a new sampler track.
  StudioIntent toAddTrackIntent() {
    return StudioIntentAddTrack(name: instrumentId, trackType: 'sampler');
  }

  /// Generates structured [StudioIntent]s for sample chopping parameter adjustments
  /// (start/end windowing, pitch transpose, filter cutoff, resonance).
  List<StudioIntent> toParameterIntents({
    required TrackId trackId,
    required DeviceId samplerDeviceId,
    DeviceId? filterDeviceId,
    double? startRatio,
    double? endRatio,
    double? pitchSemitones,
    double? cutoffHz,
    double? resonanceQ,
  }) => _buildSampleParameterIntents(
    trackId: trackId,
    samplerDeviceId: samplerDeviceId,
    filterDeviceId: filterDeviceId,
    startRatio: startRatio,
    endRatio: endRatio,
    pitchSemitones: pitchSemitones,
    cutoffHz: cutoffHz,
    resonanceQ: resonanceQ,
  );

  /// Generates a structured [StudioIntentSetDrumStepVelocity] or [StudioIntentToggleDrumStep]
  /// for a sample chop step.
  StudioIntent toStepIntent({
    required TrackId trackId,
    required int stepIndex,
    required SampleChopStep step,
    int patternIndex = 0,
  }) => _buildSampleStepIntent(
    trackId: trackId,
    stepIndex: stepIndex,
    step: step,
    patternIndex: patternIndex,
  );
}
