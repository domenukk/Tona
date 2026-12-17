part of 'studio_collab_models.dart';

final Expando<int> _drumPatternEuclideanRotationExpando = Expando<int>(
  'drumPatternEuclideanRotation',
);
final Expando<({bool muted, bool soloed})> _drumRackPadMuteSoloExpando =
    Expando<({bool muted, bool soloed})>('drumRackPadMuteSolo');

/// Rust `DrumPatternLens.euclidean_rotation` projection (`M41.9`).
extension DrumPatternLensEuclideanExt on DrumPatternLens {
  int? get euclideanRotation => _drumPatternEuclideanRotationExpando[this];
}

/// Rust `DrumRackPadLens` per-pad `muted` / `soloed` projection (`M41.9`).
extension DrumRackPadMuteSoloExt on DrumRackPadLens {
  bool get muted => _drumRackPadMuteSoloExpando[this]?.muted ?? false;
  bool get soloed => _drumRackPadMuteSoloExpando[this]?.soloed ?? false;
}

/// Direct-AST projection of a single chained device call on a track declaration.
@immutable
class ChainedDeviceLens {
  const ChainedDeviceLens({
    required this.slotIndex,
    required this.methodName,
    required this.argsText,
    required this.fullCall,
    required this.isBypassed,
    required this.span,
  });

  factory ChainedDeviceLens.fromJson(Map<String, dynamic> json) {
    return ChainedDeviceLens(
      slotIndex: (json['slot_index'] as num?)?.toInt() ?? 0,
      methodName: (json['method_name'] as String?) ?? '',
      argsText: (json['args_text'] as String?) ?? '',
      fullCall: (json['full_call'] as String?) ?? '',
      isBypassed: (json['is_bypassed'] as bool?) ?? false,
      span: SourceByteSpan.fromJson(
        (json['span'] as Map<String, dynamic>?) ?? const <String, dynamic>{},
      ),
    );
  }

  final int slotIndex;
  final String methodName;
  final String argsText;
  final String fullCall;
  final bool isBypassed;
  final SourceByteSpan span;
}

/// Direct-AST projection of a track declaration and its full chained device chain.
@immutable
class TrackDeviceChainLens {
  const TrackDeviceChainLens({
    required this.trackName,
    required this.baseConstructor,
    required this.baseSpan,
    required this.declarationSpan,
    required this.isMultiline,
    required this.devices,
  });

  factory TrackDeviceChainLens.fromJson(Map<String, dynamic> json) {
    final rawDevices = (json['devices'] as List<dynamic>?) ?? const <dynamic>[];
    return TrackDeviceChainLens(
      trackName: (json['track_name'] as String?) ?? '',
      baseConstructor: (json['base_constructor'] as String?) ?? '',
      baseSpan: SourceByteSpan.fromJson(
        (json['base_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      declarationSpan: SourceByteSpan.fromJson(
        (json['declaration_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      isMultiline: (json['is_multiline'] as bool?) ?? false,
      devices: rawDevices
          .whereType<Map<String, dynamic>>()
          .map(ChainedDeviceLens.fromJson)
          .toList(growable: false),
    );
  }

  final String trackName;
  final String baseConstructor;
  final SourceByteSpan baseSpan;
  final SourceByteSpan declarationSpan;
  final bool isMultiline;
  final List<ChainedDeviceLens> devices;
}

SourceByteSpan? _optSpan(Object? raw) =>
    raw is Map<String, dynamic> ? SourceByteSpan.fromJson(raw) : null;

/// Direct-AST projection of a single band in a 4-band Parametric EQ.
@immutable
class EqBandLens {
  const EqBandLens({
    required this.band,
    required this.freqHz,
    required this.gainDb,
    required this.q,
    this.shape = 'bell',
    this.freqSpan,
    this.gainSpan,
    this.qSpan,
    this.shapeSpan,
  });

  factory EqBandLens.fromJson(Map<String, dynamic> json) {
    final rawBand = (json['band'] as String?) ?? 'low';
    final defaultShape = switch (rawBand.trim().toLowerCase()) {
      'low' => 'low_shelf',
      'high' => 'high_shelf',
      _ => 'bell',
    };
    return EqBandLens(
      band: rawBand,
      freqHz: (json['freq_hz'] as num?)?.toDouble() ?? 100.0,
      gainDb: (json['gain_db'] as num?)?.toDouble() ?? 0.0,
      q: (json['q'] as num?)?.toDouble() ?? 0.707,
      shape: (json['shape'] as String?) ?? defaultShape,
      freqSpan: _optSpan(json['freq_span']),
      gainSpan: _optSpan(json['gain_span']),
      qSpan: _optSpan(json['q_span']),
      shapeSpan: _optSpan(json['shape_span']),
    );
  }

  final String band;
  final double freqHz;
  final double gainDb;
  final double q;
  final String shape;
  final SourceByteSpan? freqSpan;
  final SourceByteSpan? gainSpan;
  final SourceByteSpan? qSpan;
  final SourceByteSpan? shapeSpan;
}

/// Direct-AST projection of a track's 4-band Parametric EQ device.
@immutable
class TrackEqLens {
  const TrackEqLens({
    required this.trackId,
    required this.bands,
    required this.exists,
    this.callSpan,
  });

  factory TrackEqLens.fromJson(Map<String, dynamic> json) {
    final rawBands = (json['bands'] as List<dynamic>?) ?? const <dynamic>[];
    return TrackEqLens(
      trackId: (json['track_id'] as String?) ?? '',
      bands: rawBands
          .whereType<Map<String, dynamic>>()
          .map(EqBandLens.fromJson)
          .toList(growable: false),
      exists: (json['exists'] as bool?) ?? false,
      callSpan: _optSpan(json['call_span']),
    );
  }

  final String trackId;
  final List<EqBandLens> bands;
  final bool exists;
  final SourceByteSpan? callSpan;
}

/// Direct-AST projection of a track's filter frequency response.
@immutable
class TrackFilterLens {
  const TrackFilterLens({
    required this.trackId,
    required this.filterType,
    required this.cutoffHz,
    required this.resonance,
    required this.exists,
    this.cutoffSpan,
    this.resonanceSpan,
    this.callSpan,
  });

  factory TrackFilterLens.fromJson(Map<String, dynamic> json) =>
      TrackFilterLens(
        trackId: (json['track_id'] as String?) ?? '',
        filterType: (json['filter_type'] as String?) ?? 'lpf',
        cutoffHz: (json['cutoff_hz'] as num?)?.toDouble() ?? 1200.0,
        resonance: (json['resonance'] as num?)?.toDouble() ?? 0.3,
        exists: (json['exists'] as bool?) ?? false,
        cutoffSpan: _optSpan(json['cutoff_span']),
        resonanceSpan: _optSpan(json['resonance_span']),
        callSpan: _optSpan(json['call_span']),
      );

  final String trackId;
  final String filterType;
  final double cutoffHz;
  final double resonance;
  final bool exists;
  final SourceByteSpan? cutoffSpan;
  final SourceByteSpan? resonanceSpan;
  final SourceByteSpan? callSpan;
}

/// Direct-AST projection of a track's ADSR envelope.
@immutable
class TrackAdsrLens {
  const TrackAdsrLens({
    required this.trackId,
    required this.attackMs,
    required this.decayMs,
    required this.sustain,
    required this.releaseMs,
    required this.exists,
    this.attackSpan,
    this.decaySpan,
    this.sustainSpan,
    this.releaseSpan,
    this.callSpan,
  });

  factory TrackAdsrLens.fromJson(Map<String, dynamic> json) => TrackAdsrLens(
    trackId: (json['track_id'] as String?) ?? '',
    attackMs: (json['attack_ms'] as num?)?.toDouble() ?? 12.0,
    decayMs: (json['decay_ms'] as num?)?.toDouble() ?? 180.0,
    sustain: (json['sustain'] as num?)?.toDouble() ?? 0.65,
    releaseMs: (json['release_ms'] as num?)?.toDouble() ?? 320.0,
    exists: (json['exists'] as bool?) ?? false,
    attackSpan: _optSpan(json['attack_span']),
    decaySpan: _optSpan(json['decay_span']),
    sustainSpan: _optSpan(json['sustain_span']),
    releaseSpan: _optSpan(json['release_span']),
    callSpan: _optSpan(json['call_span']),
  );

  final String trackId;
  final double attackMs;
  final double decayMs;
  final double sustain;
  final double releaseMs;
  final bool exists;
  final SourceByteSpan? attackSpan;
  final SourceByteSpan? decaySpan;
  final SourceByteSpan? sustainSpan;
  final SourceByteSpan? releaseSpan;
  final SourceByteSpan? callSpan;
}

/// Strongly-typed AST projection of a `send(bus, gain_db)` routing entry in `mix { }`.
@immutable
class MixSendLens {
  const MixSendLens({required this.bus, required this.gainDb});

  final String bus;
  final double gainDb;
}

/// Direct-AST projection of a channel strip row in `mix { }` (`MixRow` in `crates/tonalang/src/ast.rs`).
@immutable
class MixRowLens {
  const MixRowLens({
    required this.target,
    this.gainDb,
    this.pan,
    this.isMuted = false,
    this.isSoloed = false,
    this.colorTag,
    this.sendADb,
    this.sendBDb,
    this.sends = const <MixSendLens>[],
  });

  factory MixRowLens.fromJson(Map<String, dynamic> json) {
    final target = (json['target'] as String?) ?? '';
    final gainDb =
        (json['gain_db'] as num?)?.toDouble() ??
        (json['volume_db'] as num?)?.toDouble();
    double? pan = (json['pan'] as num?)?.toDouble();
    bool isMuted =
        (json['muted'] as bool?) ?? (json['is_muted'] as bool?) ?? false;
    final bool isSoloed =
        (json['soloed'] as bool?) ?? (json['is_soloed'] as bool?) ?? false;
    String? colorTag = json['color'] as String?;
    double? sendADb;
    double? sendBDb;
    final sends = <MixSendLens>[];

    final rawProps = (json['props'] as List<dynamic>?) ?? const <dynamic>[];
    int sendIdx = 0;
    for (final prop in rawProps) {
      if (prop is Map<String, dynamic>) {
        if (prop['Pan'] is Map<String, dynamic>) {
          pan =
              ((prop['Pan'] as Map<String, dynamic>)['value'] as num?)
                  ?.toDouble() ??
              pan;
        } else if (prop.containsKey('Mute')) {
          isMuted = true;
        } else if (prop['Color'] is Map<String, dynamic>) {
          colorTag =
              ((prop['Color'] as Map<String, dynamic>)['tag'] as String?) ??
              colorTag;
        } else if (prop['Send'] is Map<String, dynamic>) {
          final sendMap = prop['Send'] as Map<String, dynamic>;
          final rawBus = (sendMap['bus'] as String?)?.trim() ?? '';
          final bus = rawBus.toLowerCase();
          final sendGain = (sendMap['gain_db'] as num?)?.toDouble();
          if (sendGain != null) {
            if (rawBus.isNotEmpty) {
              sends.add(MixSendLens(bus: rawBus, gainDb: sendGain));
            }
            if (bus == 'send_2' || bus == 'send_b') {
              sendBDb = sendGain;
            } else if (bus == 'send_1' || bus == 'send_a') {
              sendADb = sendGain;
            } else if (sendIdx == 0) {
              sendADb = sendGain;
            } else if (sendIdx == 1) {
              sendBDb = sendGain;
            }
            sendIdx++;
          }
        }
      } else if (prop == 'Mute') {
        isMuted = true;
      }
    }

    return MixRowLens(
      target: target,
      gainDb: gainDb,
      pan: pan,
      isMuted: isMuted,
      isSoloed: isSoloed,
      colorTag: colorTag,
      sendADb: sendADb,
      sendBDb: sendBDb,
      sends: List<MixSendLens>.unmodifiable(sends),
    );
  }

  final String target;
  final double? gainDb;
  final double? pan;
  final bool isMuted;
  final bool isSoloed;
  final String? colorTag;
  final double? sendADb;
  final double? sendBDb;
  final List<MixSendLens> sends;

  bool get isMaster => target.toLowerCase() == 'master';

  static bool _isIdentStart(int c) =>
      (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x5F;

  static bool _isIdentChar(int c) =>
      _isIdentStart(c) || (c >= 0x30 && c <= 0x39);

  static String? _extractMixBlockBody(String source) {
    final len = source.length;
    int i = 0;
    while (i < len) {
      final cu = source.codeUnitAt(i);
      if (cu == 0x2F && i + 1 < len && source.codeUnitAt(i + 1) == 0x2F) {
        i += 2;
        while (i < len && source.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (cu == 0x22) {
        i++;
        while (i < len) {
          if (source.codeUnitAt(i) == 0x22 &&
              source.codeUnitAt(i - 1) != 0x5C) {
            i++;
            break;
          }
          i++;
        }
        continue;
      }
      if (source.startsWith('mix', i) &&
          (i == 0 || !_isIdentChar(source.codeUnitAt(i - 1))) &&
          (i + 3 >= len || !_isIdentChar(source.codeUnitAt(i + 3)))) {
        int p = i + 3;
        while (p < len && source.codeUnitAt(p) <= 0x20) {
          p++;
        }
        if (p < len && source.codeUnitAt(p) == 0x7B) {
          int depth = 1, k = p + 1;
          while (k < len && depth > 0) {
            final ch = source.codeUnitAt(k);
            if (ch == 0x2F && k + 1 < len && source.codeUnitAt(k + 1) == 0x2F) {
              k += 2;
              while (k < len && source.codeUnitAt(k) != 0x0A) {
                k++;
              }
              continue;
            }
            if (ch == 0x7B) depth++;
            if (ch == 0x7D) {
              depth--;
              if (depth == 0) return source.substring(p + 1, k);
            }
            k++;
          }
        }
      }
      i++;
    }
    return null;
  }

  static List<String> _splitLinesAndSemicolons(String body) {
    final out = <String>[];
    int start = 0;
    for (int i = 0; i < body.length; i++) {
      final c = body.codeUnitAt(i);
      if (c == 0x0A || c == 0x3B) {
        out.add(body.substring(start, i));
        start = i + 1;
      }
    }
    if (start <= body.length) out.add(body.substring(start));
    return out;
  }

  static ({String numStr, int endIdx})? _readSignedNumberAt(
    String s,
    int startIdx,
  ) {
    int i = startIdx;
    if (i < s.length && (s.codeUnitAt(i) == 0x2B || s.codeUnitAt(i) == 0x2D)) {
      i++;
    }
    final dStart = i;
    while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
      i++;
    }
    if (i == dStart) return null;
    if (i < s.length &&
        s.codeUnitAt(i) == 0x2E &&
        i + 1 < s.length &&
        s.codeUnitAt(i + 1) >= 0x30 &&
        s.codeUnitAt(i + 1) <= 0x39) {
      i++;
      while (i < s.length &&
          s.codeUnitAt(i) >= 0x30 &&
          s.codeUnitAt(i) <= 0x39) {
        i++;
      }
    }
    return (numStr: s.substring(startIdx, i), endIdx: i);
  }

  static bool _hasWord(String s, String word) {
    int from = 0;
    while (from < s.length) {
      final idx = s.indexOf(word, from);
      if (idx < 0) return false;
      final beforeOk = idx == 0 || !_isIdentChar(s.codeUnitAt(idx - 1));
      final end = idx + word.length;
      final afterOk = end >= s.length || !_isIdentChar(s.codeUnitAt(end));
      if (beforeOk && afterOk) return true;
      from = idx + word.length;
    }
    return false;
  }

  static double? _extractKeyedNumber(String rest, List<String> keys) {
    for (final key in keys) {
      int from = 0;
      while (from < rest.length) {
        final idx = rest.indexOf(key, from);
        if (idx < 0) break;
        final beforeOk = idx == 0 || !_isIdentChar(rest.codeUnitAt(idx - 1));
        int i = idx + key.length;
        final afterKeyOk =
            i >= rest.length || !_isIdentChar(rest.codeUnitAt(i));
        if (beforeOk && afterKeyOk) {
          while (i < rest.length &&
              (rest.codeUnitAt(i) == 0x20 || rest.codeUnitAt(i) == 0x09)) {
            i++;
          }
          if (i < rest.length && rest.codeUnitAt(i) == 0x3A) i++;
          while (i < rest.length &&
              (rest.codeUnitAt(i) == 0x20 || rest.codeUnitAt(i) == 0x09)) {
            i++;
          }
          final numMatch = _readSignedNumberAt(rest, i);
          if (numMatch != null) return double.tryParse(numMatch.numStr);
        }
        from = idx + key.length;
      }
    }
    return null;
  }

  /// Extracts `mix { ... }` rows directly from `.tona` source text as a synchronous fallback.
  static List<MixRowLens> extractFromScript(String source) {
    final rows = <MixRowLens>[];
    final body = _extractMixBlockBody(source);
    if (body == null) return rows;
    for (final rawLine in _splitLinesAndSemicolons(body)) {
      final commentIdx = rawLine.indexOf('//');
      final line =
          (commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine).trim();
      if (line.isEmpty || !_isIdentStart(line.codeUnitAt(0))) continue;
      int idEnd = 1;
      while (idEnd < line.length && _isIdentChar(line.codeUnitAt(idEnd))) {
        idEnd++;
      }
      final target = line.substring(0, idEnd);
      final rest = line.substring(idEnd);
      double? gainDb;
      int leadIdx = 0;
      while (leadIdx < rest.length &&
          (rest.codeUnitAt(leadIdx) == 0x20 ||
              rest.codeUnitAt(leadIdx) == 0x09)) {
        leadIdx++;
      }
      if (leadIdx < rest.length && rest.codeUnitAt(leadIdx) == 0x3A) leadIdx++;
      while (leadIdx < rest.length &&
          (rest.codeUnitAt(leadIdx) == 0x20 ||
              rest.codeUnitAt(leadIdx) == 0x09)) {
        leadIdx++;
      }
      final leadNum = _readSignedNumberAt(rest, leadIdx);
      final hasDotDb =
          leadNum != null &&
          rest.startsWith('.db', leadNum.endIdx) &&
          (leadNum.endIdx + 3 >= rest.length ||
              !_isIdentChar(rest.codeUnitAt(leadNum.endIdx + 3)));
      final hasDotlessDb =
          leadNum != null &&
          rest.startsWith('db', leadNum.endIdx) &&
          (leadNum.endIdx + 2 >= rest.length ||
              !_isIdentChar(rest.codeUnitAt(leadNum.endIdx + 2)));
      if (hasDotDb || hasDotlessDb) {
        gainDb = double.tryParse(leadNum.numStr);
      } else {
        gainDb = _extractKeyedNumber(rest, const <String>[
          'gain',
          'vol',
          'volume',
        ]);
      }
      final pan = _extractKeyedNumber(rest, const <String>['pan']);
      final isMuted = _hasWord(rest, 'mute');
      final isSoloed = _hasWord(rest, 'solo');
      String? colorTag;
      final colorIdx = rest.indexOf('color:');
      if (colorIdx >= 0 &&
          (colorIdx == 0 || !_isIdentChar(rest.codeUnitAt(colorIdx - 1)))) {
        int ci = colorIdx + 6;
        while (ci < rest.length &&
            (rest.codeUnitAt(ci) == 0x20 || rest.codeUnitAt(ci) == 0x09)) {
          ci++;
        }
        if (ci < rest.length && rest.codeUnitAt(ci) == 0x23) ci++;
        final cStart = ci;
        while (ci < rest.length && _isIdentChar(rest.codeUnitAt(ci))) {
          ci++;
        }
        if (ci > cStart) colorTag = rest.substring(cStart, ci);
      }
      double? sendADb;
      double? sendBDb;
      final sends = <MixSendLens>[];
      int sendIdx = 0;
      int sPos = 0;
      while (sPos < rest.length) {
        while (sPos < rest.length && !_isIdentStart(rest.codeUnitAt(sPos))) {
          sPos++;
        }
        if (sPos >= rest.length) break;
        final kStart = sPos;
        while (sPos < rest.length && _isIdentChar(rest.codeUnitAt(sPos))) {
          sPos++;
        }
        final rawKey = rest.substring(kStart, sPos);
        final key = rawKey.toLowerCase();
        if (key == 'send' &&
            sPos < rest.length &&
            rest.codeUnitAt(sPos) == 0x28) {
          final closeParen = rest.indexOf(')', sPos + 1);
          if (closeParen > sPos + 1) {
            final callArgs = rest.substring(sPos + 1, closeParen).split(',');
            if (callArgs.length >= 2) {
              final sendBus = callArgs[0].trim();
              final sendArg = callArgs[1].trim();
              final numMatch = _readSignedNumberAt(sendArg, 0);
              final val =
                  numMatch != null ? double.tryParse(numMatch.numStr) : null;
              if (sendBus.isNotEmpty && val != null) {
                sends.add(MixSendLens(bus: sendBus, gainDb: val));
                final busLow = sendBus.toLowerCase();
                if (busLow == 'send_2' || busLow == 'send_b') {
                  sendBDb = val;
                } else if (busLow == 'send_1' || busLow == 'send_a') {
                  sendADb = val;
                } else if (sendIdx == 0) {
                  sendADb = val;
                } else if (sendIdx == 1) {
                  sendBDb = val;
                }
                sendIdx++;
              }
            }
            sPos = closeParen + 1;
            continue;
          }
        }
        if (sPos < rest.length && rest.codeUnitAt(sPos) == 0x3A) {
          sPos++;
          while (sPos < rest.length &&
              (rest.codeUnitAt(sPos) == 0x20 ||
                  rest.codeUnitAt(sPos) == 0x09)) {
            sPos++;
          }
          final numMatch = _readSignedNumberAt(rest, sPos);
          final hasSendDotDb =
              numMatch != null &&
              rest.startsWith('.db', numMatch.endIdx) &&
              (numMatch.endIdx + 3 >= rest.length ||
                  !_isIdentChar(rest.codeUnitAt(numMatch.endIdx + 3)));
          final hasSendDotlessDb =
              numMatch != null &&
              rest.startsWith('db', numMatch.endIdx) &&
              (numMatch.endIdx + 2 >= rest.length ||
                  !_isIdentChar(rest.codeUnitAt(numMatch.endIdx + 2)));
          if (hasSendDotDb || hasSendDotlessDb) {
            if (key != 'gain' &&
                key != 'vol' &&
                key != 'volume' &&
                key != 'pan') {
              final val = double.tryParse(numMatch.numStr);
              if (val != null) {
                sends.add(MixSendLens(bus: rawKey, gainDb: val));
                if (key == 'send_2' || key == 'send_b') {
                  sendBDb = val;
                } else if (key == 'send_1' || key == 'send_a') {
                  sendADb = val;
                } else if (sendIdx == 0) {
                  sendADb = val;
                } else if (sendIdx == 1) {
                  sendBDb = val;
                }
                sendIdx++;
              }
            }
            sPos = numMatch.endIdx + (hasSendDotDb ? 3 : 2);
          }
        }
      }
      rows.add(
        MixRowLens(
          target: target,
          gainDb: gainDb,
          pan: pan,
          isMuted: isMuted,
          isSoloed: isSoloed,
          colorTag: colorTag,
          sendADb: sendADb,
          sendBDb: sendBDb,
          sends: List<MixSendLens>.unmodifiable(sends),
        ),
      );
    }
    return rows;
  }
}

typedef StudioDocumentLens = TonaDocumentLens;

/// Direct-AST projection of a `VideoOut(...)` stage declaration (`VideoStageLens` in `crates/tonalang/src/lens/mod.rs`).
@immutable
class VideoStageLens {
  const VideoStageLens({
    this.scene,
    this.spectrumMode,
    this.scopeMode,
    this.colorTheme,
    this.mirrorMode,
    this.bloom,
    this.kaleidoscope,
    this.reactivity,
    this.zoom,
    this.aberration,
    this.strobe,
  });

  factory VideoStageLens.fromJson(Map<String, dynamic> json) {
    return VideoStageLens(
      scene: json['scene'] as String?,
      spectrumMode: json['spectrum_mode'] as String?,
      scopeMode: json['scope_mode'] as String?,
      colorTheme: json['color_theme'] as String?,
      mirrorMode: json['mirror_mode'] as String?,
      bloom: (json['bloom'] as num?)?.toDouble(),
      kaleidoscope: (json['kaleidoscope'] as num?)?.toDouble(),
      reactivity: (json['reactivity'] as num?)?.toDouble(),
      zoom: (json['zoom'] as num?)?.toDouble(),
      aberration: (json['aberration'] as num?)?.toDouble(),
      strobe: (json['strobe'] as num?)?.toDouble(),
    );
  }

  final String? scene;
  final String? spectrumMode;
  final String? scopeMode;
  final String? colorTheme;
  final String? mirrorMode;
  final double? bloom;
  final double? kaleidoscope;
  final double? reactivity;
  final double? zoom;
  final double? aberration;
  final double? strobe;
}

/// Direct-AST projection of a per-track modulator declaration and its routing.
@immutable
class TrackModulatorLens {
  const TrackModulatorLens({
    required this.name,
    required this.kind,
    this.targetParam,
    this.depthText,
  });

  factory TrackModulatorLens.fromJson(Map<String, dynamic> json) {
    return TrackModulatorLens(
      name: (json['name'] as String?) ?? '',
      kind: (json['kind'] as String?) ?? 'Lfo',
      targetParam: json['target_param'] as String?,
      depthText: json['depth_text'] as String?,
    );
  }

  final String name;
  final String kind;
  final String? targetParam;
  final String? depthText;
}

/// Direct-AST projection of a folder `Bus(...)` or scoped `kit { }` track group.
@immutable
class TrackGroupLens {
  const TrackGroupLens({
    required this.busId,
    required this.members,
    this.isScopedKit = false,
  });

  factory TrackGroupLens.fromJson(Map<String, dynamic> json) {
    final rawMembers = (json['members'] as List<dynamic>?) ?? const <dynamic>[];
    return TrackGroupLens(
      busId: (json['bus_id'] as String?) ?? '',
      members: rawMembers
          .whereType<String>()
          .map((String s) => s.trim())
          .where((String s) => s.isNotEmpty)
          .toList(growable: false),
      isScopedKit: (json['is_scoped_kit'] as bool?) ?? false,
    );
  }

  final String busId;
  final List<String> members;
  final bool isScopedKit;
}

/// Complete Direct-AST Document Lens (`TonaDocumentLens` in `crates/tonalang/src/lens/mod.rs`).
@immutable
class TonaDocumentLens {
  const TonaDocumentLens({
    required this.bpm,
    required this.root,
    required this.scale,
    required this.scalePitches,
    required this.chromaticPitches,
    required this.semanticTokens,
    required this.diagnostics,
    required this.inCodeValues,
    required this.melodicSequences,
    required this.drumPatterns,
    this.drumRacks = const <DrumRackLens>[],
    this.sampleChops = const <SampleChopLens>[],
    required this.sections,
    required this.instruments,
    this.deviceChains = const <TrackDeviceChainLens>[],
    this.eqLenses = const <TrackEqLens>[],
    this.filterLenses = const <TrackFilterLens>[],
    this.adsrLenses = const <TrackAdsrLens>[],
    this.mixRows = const <MixRowLens>[],
    this.trackModulators = const <TrackModulatorLens>[],
    this.trackGroups = const <TrackGroupLens>[],
    this.markers = const <(double, String)>[],
    this.videoStage,
    this.loopRegionBeats,
    this.loopEnabled = true,
  });

  factory TonaDocumentLens.fromJson(Map<String, dynamic> json) {
    final rawScalePitches =
        (json['scale_pitches'] as List<dynamic>?) ?? const <dynamic>[];
    final rawChromaticPitches =
        (json['chromatic_pitches'] as List<dynamic>?) ?? const <dynamic>[];
    final rawTokens =
        (json['semantic_tokens'] as List<dynamic>?) ?? const <dynamic>[];
    final rawDiags =
        (json['diagnostics'] as List<dynamic>?) ?? const <dynamic>[];
    final rawValues =
        (json['in_code_values'] as List<dynamic>?) ?? const <dynamic>[];
    final rawMelodic =
        (json['melodic_sequences'] as List<dynamic>?) ?? const <dynamic>[];
    final rawDrums =
        (json['drum_patterns'] as List<dynamic>?) ?? const <dynamic>[];
    final rawDrumRacks =
        (json['drum_racks'] as List<dynamic>?) ?? const <dynamic>[];
    final rawSampleChops =
        (json['sample_chops'] as List<dynamic>?) ?? const <dynamic>[];
    final rawSections =
        (json['sections'] as List<dynamic>?) ?? const <dynamic>[];
    final rawInst =
        (json['instruments'] as List<dynamic>?) ?? const <dynamic>[];
    final rawDeviceChains =
        (json['device_chains'] as List<dynamic>?) ?? const <dynamic>[];
    final rawEqLenses =
        (json['eq_lenses'] as List<dynamic>?) ?? const <dynamic>[];
    final rawFilterLenses =
        (json['filter_lenses'] as List<dynamic>?) ?? const <dynamic>[];
    final rawAdsrLenses =
        (json['adsr_lenses'] as List<dynamic>?) ?? const <dynamic>[];
    final rawMixRows =
        (json['mix_rows'] as List<dynamic>?) ?? const <dynamic>[];
    final rawTrackModulators =
        (json['track_modulators'] as List<dynamic>?) ?? const <dynamic>[];
    final rawTrackGroups =
        (json['track_groups'] as List<dynamic>?) ?? const <dynamic>[];
    final rawMarkers = (json['markers'] as List<dynamic>?) ?? const <dynamic>[];
    final parsedMarkers = <(double, String)>[];
    for (final m in rawMarkers) {
      if (m is List && m.length >= 2) {
        final b = (m[0] as num?)?.toDouble();
        final lbl = m[1]?.toString() ?? '';
        if (b != null && lbl.isNotEmpty) parsedMarkers.add((b, lbl));
      } else if (m is Map<String, dynamic>) {
        final b = (m['beat'] as num?)?.toDouble();
        final lbl = (m['name'] as String?) ?? (m['label'] as String?) ?? '';
        if (b != null && lbl.isNotEmpty) parsedMarkers.add((b, lbl));
      }
    }
    final rawVideoStage = json['video_stage'];
    final parsedVideoStage =
        rawVideoStage is Map<String, dynamic>
            ? VideoStageLens.fromJson(rawVideoStage)
            : null;
    final rawLoop = json['loop_region_beats'];
    (double, double)? parsedLoop;
    if (rawLoop is List && rawLoop.length >= 2) {
      final lStart = (rawLoop[0] as num?)?.toDouble();
      final lEnd = (rawLoop[1] as num?)?.toDouble();
      if (lStart != null && lEnd != null && lEnd > lStart) {
        parsedLoop = (lStart, lEnd);
      }
    }

    return TonaDocumentLens(
      bpm: (json['bpm'] as num?)?.toDouble() ?? 128.0,
      root: (json['root'] as String?) ?? 'C3',
      scale: (json['scale'] as String?) ?? 'minor',
      scalePitches: rawScalePitches
          .whereType<Map<String, dynamic>>()
          .map(PianoRollPitch.fromJson)
          .toList(growable: false),
      chromaticPitches: rawChromaticPitches
          .whereType<Map<String, dynamic>>()
          .map(PianoRollPitch.fromJson)
          .toList(growable: false),
      semanticTokens: rawTokens
          .whereType<Map<String, dynamic>>()
          .map(SemanticToken.fromJson)
          .toList(growable: false),
      diagnostics: rawDiags
          .whereType<Map<String, dynamic>>()
          .map(TonaDiagnostic.fromJson)
          .toList(growable: false),
      inCodeValues: rawValues
          .whereType<Map<String, dynamic>>()
          .map(InCodeValueLens.fromJson)
          .toList(growable: false),
      melodicSequences: rawMelodic
          .whereType<Map<String, dynamic>>()
          .map(MelodicSequenceLens.fromJson)
          .toList(growable: false),
      drumPatterns: rawDrums
          .whereType<Map<String, dynamic>>()
          .map((Map<String, dynamic> dJson) {
            final pat = DrumPatternLens.fromJson(dJson);
            final rot = (dJson['euclidean_rotation'] as num?)?.toInt();
            if (rot != null) _drumPatternEuclideanRotationExpando[pat] = rot;
            return pat;
          })
          .toList(growable: false),
      drumRacks: rawDrumRacks
          .whereType<Map<String, dynamic>>()
          .map((Map<String, dynamic> rJson) {
            final rack = DrumRackLens.fromJson(rJson);
            final rawPads =
                (rJson['pads'] as List<dynamic>?)
                    ?.whereType<Map<String, dynamic>>()
                    .toList(growable: false) ??
                const <Map<String, dynamic>>[];
            for (int i = 0; i < rack.pads.length && i < rawPads.length; i++) {
              final muted = (rawPads[i]['muted'] as bool?) ?? false;
              final soloed = (rawPads[i]['soloed'] as bool?) ?? false;
              if (muted || soloed) {
                _drumRackPadMuteSoloExpando[rack.pads[i]] = (
                  muted: muted,
                  soloed: soloed,
                );
              }
            }
            return rack;
          })
          .toList(growable: false),
      sampleChops: rawSampleChops
          .whereType<Map<String, dynamic>>()
          .map(SampleChopLens.fromJson)
          .toList(growable: false),
      sections: rawSections
          .whereType<Map<String, dynamic>>()
          .map(SectionLens.fromJson)
          .toList(growable: false),
      instruments: rawInst
          .whereType<Map<String, dynamic>>()
          .map(InstrumentRoutingLens.fromJson)
          .toList(growable: false),
      deviceChains: rawDeviceChains
          .whereType<Map<String, dynamic>>()
          .map(TrackDeviceChainLens.fromJson)
          .toList(growable: false),
      eqLenses: rawEqLenses
          .whereType<Map<String, dynamic>>()
          .map(TrackEqLens.fromJson)
          .toList(growable: false),
      filterLenses: rawFilterLenses
          .whereType<Map<String, dynamic>>()
          .map(TrackFilterLens.fromJson)
          .toList(growable: false),
      adsrLenses: rawAdsrLenses
          .whereType<Map<String, dynamic>>()
          .map(TrackAdsrLens.fromJson)
          .toList(growable: false),
      mixRows: rawMixRows
          .whereType<Map<String, dynamic>>()
          .map(MixRowLens.fromJson)
          .toList(growable: false),
      trackModulators: rawTrackModulators
          .whereType<Map<String, dynamic>>()
          .map(TrackModulatorLens.fromJson)
          .toList(growable: false),
      trackGroups: rawTrackGroups
          .whereType<Map<String, dynamic>>()
          .map(TrackGroupLens.fromJson)
          .where((TrackGroupLens g) => g.busId.isNotEmpty)
          .toList(growable: false),
      markers: parsedMarkers,
      videoStage: parsedVideoStage,
      loopRegionBeats: parsedLoop,
      loopEnabled: (json['loop_enabled'] as bool?) ?? true,
    );
  }

  static const TonaDocumentLens empty = TonaDocumentLens(
    bpm: 128.0,
    root: 'C3',
    scale: 'minor',
    scalePitches: <PianoRollPitch>[],
    chromaticPitches: <PianoRollPitch>[],
    semanticTokens: <SemanticToken>[],
    diagnostics: <TonaDiagnostic>[],
    inCodeValues: <InCodeValueLens>[],
    melodicSequences: <MelodicSequenceLens>[],
    drumPatterns: <DrumPatternLens>[],
    drumRacks: <DrumRackLens>[],
    sampleChops: <SampleChopLens>[],
    sections: <SectionLens>[],
    instruments: <InstrumentRoutingLens>[],
    deviceChains: <TrackDeviceChainLens>[],
    eqLenses: <TrackEqLens>[],
    filterLenses: <TrackFilterLens>[],
    adsrLenses: <TrackAdsrLens>[],
    mixRows: <MixRowLens>[],
    trackModulators: <TrackModulatorLens>[],
    trackGroups: <TrackGroupLens>[],
    markers: <(double, String)>[],
  );

  final double bpm;
  final String root;
  final String scale;
  final List<PianoRollPitch> scalePitches;
  final List<PianoRollPitch> chromaticPitches;
  final List<SemanticToken> semanticTokens;
  final List<TonaDiagnostic> diagnostics;
  final List<InCodeValueLens> inCodeValues;
  final List<MelodicSequenceLens> melodicSequences;
  final List<DrumPatternLens> drumPatterns;
  final List<DrumRackLens> drumRacks;
  final List<SampleChopLens> sampleChops;
  final List<SectionLens> sections;
  final List<InstrumentRoutingLens> instruments;
  final List<TrackDeviceChainLens> deviceChains;
  final List<TrackEqLens> eqLenses;
  final List<TrackFilterLens> filterLenses;
  final List<TrackAdsrLens> adsrLenses;
  final List<MixRowLens> mixRows;
  final List<TrackModulatorLens> trackModulators;
  final List<TrackGroupLens> trackGroups;
  final List<(double, String)> markers;
  final VideoStageLens? videoStage;
  final (double, double)? loopRegionBeats;
  final bool loopEnabled;

  bool get hasErrors => diagnostics.any((TonaDiagnostic d) => d.isError);

  TonaDocumentLens copyWith({
    double? bpm,
    String? root,
    String? scale,
    List<PianoRollPitch>? scalePitches,
    List<PianoRollPitch>? chromaticPitches,
    List<SemanticToken>? semanticTokens,
    List<TonaDiagnostic>? diagnostics,
    List<InCodeValueLens>? inCodeValues,
    List<MelodicSequenceLens>? melodicSequences,
    List<DrumPatternLens>? drumPatterns,
    List<DrumRackLens>? drumRacks,
    List<SampleChopLens>? sampleChops,
    List<SectionLens>? sections,
    List<InstrumentRoutingLens>? instruments,
    List<TrackDeviceChainLens>? deviceChains,
    List<TrackEqLens>? eqLenses,
    List<TrackFilterLens>? filterLenses,
    List<TrackAdsrLens>? adsrLenses,
    List<MixRowLens>? mixRows,
    List<TrackModulatorLens>? trackModulators,
    List<TrackGroupLens>? trackGroups,
    List<(double, String)>? markers,
    VideoStageLens? videoStage,
    (double, double)? loopRegionBeats,
    bool? loopEnabled,
  }) {
    return TonaDocumentLens(
      bpm: bpm ?? this.bpm,
      root: root ?? this.root,
      scale: scale ?? this.scale,
      scalePitches: scalePitches ?? this.scalePitches,
      chromaticPitches: chromaticPitches ?? this.chromaticPitches,
      semanticTokens: semanticTokens ?? this.semanticTokens,
      diagnostics: diagnostics ?? this.diagnostics,
      inCodeValues: inCodeValues ?? this.inCodeValues,
      melodicSequences: melodicSequences ?? this.melodicSequences,
      drumPatterns: drumPatterns ?? this.drumPatterns,
      drumRacks: drumRacks ?? this.drumRacks,
      sampleChops: sampleChops ?? this.sampleChops,
      sections: sections ?? this.sections,
      instruments: instruments ?? this.instruments,
      deviceChains: deviceChains ?? this.deviceChains,
      eqLenses: eqLenses ?? this.eqLenses,
      filterLenses: filterLenses ?? this.filterLenses,
      adsrLenses: adsrLenses ?? this.adsrLenses,
      mixRows: mixRows ?? this.mixRows,
      trackModulators: trackModulators ?? this.trackModulators,
      trackGroups: trackGroups ?? this.trackGroups,
      markers: markers ?? this.markers,
      videoStage: videoStage ?? this.videoStage,
      loopRegionBeats: loopRegionBeats ?? this.loopRegionBeats,
      loopEnabled: loopEnabled ?? this.loopEnabled,
    );
  }

  /// Returns the dynamic pitch rows for the Piano Roll (high to low MIDI),
  /// combining Rust's scale/chromatic pitch table with any active pitches in [sequence]
  /// and centering the visible pitch window around the sequence's register.
  List<PianoRollPitch> activeRowPitches({
    required bool scaleLock,
    MelodicSequenceLens? sequence,
  }) {
    final baseList = scaleLock ? scalePitches : chromaticPitches;
    final byMidi = <int, PianoRollPitch>{for (final p in baseList) p.midi: p};
    int? minSeqMidi;
    int? maxSeqMidi;
    if (sequence != null) {
      for (final step in sequence.steps) {
        for (final p in step.pitches) {
          byMidi[p.midi] = p;
          if (minSeqMidi == null || p.midi < minSeqMidi) {
            minSeqMidi = p.midi;
          }
          if (maxSeqMidi == null || p.midi > maxSeqMidi) {
            maxSeqMidi = p.midi;
          }
        }
      }
    }
    if (byMidi.isEmpty) {
      const fallback = <PianoRollPitch>[
        PianoRollPitch(noteName: 'C5', midi: 72, freqHz: 523.25),
        PianoRollPitch(noteName: 'Bb4', midi: 70, freqHz: 466.16),
        PianoRollPitch(noteName: 'G4', midi: 67, freqHz: 392.00),
        PianoRollPitch(noteName: 'F4', midi: 65, freqHz: 349.23),
        PianoRollPitch(noteName: 'Eb4', midi: 63, freqHz: 311.13),
        PianoRollPitch(noteName: 'D4', midi: 62, freqHz: 293.66),
        PianoRollPitch(noteName: 'C4', midi: 60, freqHz: 261.63),
        PianoRollPitch(noteName: 'Bb3', midi: 58, freqHz: 233.08),
        PianoRollPitch(noteName: 'G3', midi: 55, freqHz: 196.00),
        PianoRollPitch(noteName: 'F3', midi: 53, freqHz: 174.61),
        PianoRollPitch(noteName: 'Eb3', midi: 51, freqHz: 155.56),
        PianoRollPitch(noteName: 'D3', midi: 50, freqHz: 146.83),
        PianoRollPitch(noteName: 'C3', midi: 48, freqHz: 130.81),
        PianoRollPitch(noteName: 'G2', midi: 43, freqHz: 98.00),
        PianoRollPitch(noteName: 'Eb2', midi: 39, freqHz: 77.78),
        PianoRollPitch(noteName: 'C2', midi: 36, freqHz: 65.41),
      ];
      return fallback;
    }
    final merged = byMidi.values.toList(growable: false)
      ..sort((PianoRollPitch a, PianoRollPitch b) => b.midi.compareTo(a.midi));
    if (minSeqMidi != null && maxSeqMidi != null && merged.length > 12) {
      int highIdx = merged.indexWhere(
        (PianoRollPitch p) => p.midi <= maxSeqMidi!,
      );
      int lowIdx = merged.lastIndexWhere(
        (PianoRollPitch p) => p.midi >= minSeqMidi!,
      );
      if (highIdx < 0) highIdx = 0;
      if (lowIdx < highIdx) lowIdx = highIdx;

      const int targetRows = 12;
      int startIdx = (highIdx - 2).clamp(0, merged.length - 1);
      int endIdx = (lowIdx + 1).clamp(startIdx, merged.length - 1);

      while ((endIdx - startIdx + 1) < targetRows &&
          (startIdx > 0 || endIdx < merged.length - 1)) {
        if (startIdx > 0) {
          startIdx--;
        }
        if ((endIdx - startIdx + 1) < targetRows &&
            endIdx < merged.length - 1) {
          endIdx++;
        }
      }
      return merged.sublist(startIdx, endIdx + 1);
    }
    return merged;
  }
}

/// 60 FPS Bitwig-style modulation ring arc telemetry (`ModArcTelemetry` in `crates/tonband/src/modulation/`).
@immutable
class ModArcTelemetry {
  const ModArcTelemetry({
    required this.paramId,
    required this.modulatorName,
    required this.depth,
    required this.currentExcursion,
  });

  factory ModArcTelemetry.fromJson(Map<String, dynamic> json) {
    return ModArcTelemetry(
      paramId: (json['param_id'] as String?) ?? '',
      modulatorName: (json['modulator_name'] as String?) ?? 'LFO 1',
      depth: (json['depth'] as num?)?.toDouble() ?? 0.25,
      currentExcursion: (json['current_excursion'] as num?)?.toDouble() ?? 0.0,
    );
  }

  final String paramId;
  final String modulatorName;
  final double depth;
  final double currentExcursion;
}
