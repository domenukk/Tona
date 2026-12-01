part of 'studio_models.dart';

/// Exact byte and line/column span in a `.tona` document (`crates/tonalang/src/lens/mod.rs`).
@immutable
class SourceByteSpan {
  const SourceByteSpan({
    required this.startByte,
    required this.endByte,
    required this.line,
    required this.column,
  });

  factory SourceByteSpan.fromJson(Map<String, dynamic> json) {
    return SourceByteSpan(
      startByte: (json['start_byte'] as num?)?.toInt() ?? 0,
      endByte: (json['end_byte'] as num?)?.toInt() ?? 0,
      line:
          (json['line'] as num?)?.toInt() ??
          (json['start_line'] as num?)?.toInt() ??
          1,
      column:
          (json['column'] as num?)?.toInt() ??
          (json['start_col'] as num?)?.toInt() ??
          1,
    );
  }

  final int startByte;
  final int endByte;
  final int line;
  final int column;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'start_byte': startByte,
    'end_byte': endByte,
    'line': line,
    'column': column,
  };
}

/// Semantic syntax token from Rust `get_semantic_tokens` (`crates/tonalang/src/types/graph.rs`).
@immutable
class SemanticToken {
  const SemanticToken({
    required this.line,
    required this.column,
    required this.length,
    required this.kind,
  });

  factory SemanticToken.fromJson(Map<String, dynamic> json) {
    final rawType =
        (json['token_type'] as String?) ??
        (json['kind'] as String?) ??
        'variable';
    return SemanticToken(
      line: (json['line'] as num?)?.toInt() ?? 1,
      column: (json['column'] as num?)?.toInt() ?? 1,
      length: (json['length'] as num?)?.toInt() ?? 0,
      kind: SemanticTokenKind.fromWire(rawType),
    );
  }

  final int line;
  final int column;
  final int length;
  final SemanticTokenKind kind;
}

/// Interactive in-code value lens (`InCodeValueLens` in `crates/tonalang/src/lens/values.rs`).
@immutable
class InCodeValueLens {
  const InCodeValueLens({
    required this.span,
    required this.kind,
    required this.rawText,
    required this.numericValue,
    required this.unit,
    required this.ownerId,
    required this.paramName,
    required this.minVal,
    required this.maxVal,
    required this.stepVal,
    required this.defaultVal,
    required this.allowedTags,
  });

  factory InCodeValueLens.fromJson(Map<String, dynamic> json) {
    final rawTags =
        (json['allowed_tags'] as List<dynamic>?) ?? const <dynamic>[];
    return InCodeValueLens(
      span: SourceByteSpan.fromJson(
        (json['span'] as Map<String, dynamic>?) ?? const <String, dynamic>{},
      ),
      kind: InCodeTokenKind.fromWire(
        (json['kind'] as String?) ?? 'number_unit',
      ),
      rawText: (json['raw_text'] as String?) ?? '',
      numericValue: (json['numeric_value'] as num?)?.toDouble(),
      unit: json['unit'] as String?,
      ownerId: (json['owner_id'] as String?) ?? 'global',
      paramName: (json['param_name'] as String?) ?? 'value',
      minVal:
          (json['min_value'] as num?)?.toDouble() ??
          (json['min_val'] as num?)?.toDouble() ??
          0.0,
      maxVal:
          (json['max_value'] as num?)?.toDouble() ??
          (json['max_val'] as num?)?.toDouble() ??
          1.0,
      stepVal: (json['step_value'] as num?)?.toDouble() ?? 0.01,
      defaultVal:
          (json['default_value'] as num?)?.toDouble() ??
          (json['default_val'] as num?)?.toDouble() ??
          0.5,
      allowedTags: rawTags
          .map((Object? e) => e.toString())
          .toList(growable: false),
    );
  }

  final SourceByteSpan span;
  final InCodeTokenKind kind;
  final String rawText;
  final double? numericValue;
  final String? unit;
  final String ownerId;
  final String paramName;
  final double minVal;
  final double maxVal;
  final double stepVal;
  final double defaultVal;
  final List<String> allowedTags;

  /// Tag string without leading `#` when `kind == InCodeTokenKind.symbolTag`.
  String get tagValue =>
      rawText.startsWith('#') ? rawText.substring(1) : rawText;

  /// Formatted display string for the current value (`420hz`, `0db`, `0.85`, `#saw`).
  String get displayValue {
    if (kind != InCodeTokenKind.numberUnit) {
      return rawText;
    }
    final v = numericValue ?? defaultVal;
    final cleanUnit =
        unit == null
            ? ''
            : (unit!.startsWith('.') ? unit!.substring(1) : unit!);
    final hasUnit = cleanUnit.isNotEmpty;
    final isWhole = (v - v.roundToDouble()).abs() < 1e-6;
    final isSingleDecimal =
        (v * 10.0 - (v * 10.0).roundToDouble()).abs() < 1e-4;
    String formatted;
    if (isWhole && (v.abs() >= 10.0 || (hasUnit && !rawText.contains('.0')))) {
      formatted = v.round().toString();
    } else if (hasUnit && isSingleDecimal) {
      formatted = v.toStringAsFixed(1);
    } else {
      formatted = v.toStringAsFixed(2);
    }
    while (formatted.endsWith('.')) {
      formatted = formatted.substring(0, formatted.length - 1);
    }
    if (hasUnit) {
      return '$formatted$cleanUnit';
    }
    return formatted;
  }
}

/// Resolved pitch inside a `PianoRollStep` (`PianoRollPitch` in `crates/tonalang/src/lens/piano_roll/mod.rs`).
@immutable
class PianoRollPitch {
  const PianoRollPitch({
    required this.noteName,
    required this.midi,
    required this.freqHz,
    this.velocity,
    this.durationSteps,
    this.ratchet,
    this.nudgeBeats,
    this.paramLocks,
  });

  factory PianoRollPitch.fromJson(Map<String, dynamic> json) {
    return PianoRollPitch(
      noteName: (json['note_name'] as String?) ?? 'C4',
      midi: (json['midi'] as num?)?.toInt() ?? 60,
      freqHz: (json['freq_hz'] as num?)?.toDouble() ?? 261.63,
      velocity: (json['velocity'] as num?)?.toDouble(),
      durationSteps: (json['duration_steps'] as num?)?.toDouble(),
      ratchet: (json['ratchet'] as num?)?.toInt(),
      nudgeBeats: (json['nudge_beats'] as num?)?.toDouble(),
      paramLocks: json['param_locks'] as String?,
    );
  }

  final String noteName;
  final int midi;
  final double freqHz;
  final double? velocity;
  final double? durationSteps;
  final int? ratchet;
  final double? nudgeBeats;
  final String? paramLocks;

  double effectiveVelocity(double stepVelocity) =>
      (velocity ?? stepVelocity).clamp(0.01, 1.0);

  double effectiveDuration(double stepDuration) =>
      (durationSteps ?? stepDuration).clamp(0.125, 128.0);

  int effectiveRatchet(int stepRatchet) => (ratchet ?? stepRatchet).clamp(1, 8);

  double effectiveNudge(double stepNudge) =>
      (nudgeBeats ?? stepNudge).clamp(-0.45, 0.45);
}

/// Single step inside a `MelodicSequenceLens` (`PianoRollStep` in `crates/tonalang/src/lens/piano_roll/mod.rs`).
@immutable
class PianoRollStep {
  const PianoRollStep({
    required this.stepIndex,
    required this.isRest,
    this.isTie = false,
    required this.pitches,
    required this.chordSymbol,
    required this.velocity,
    required this.durationSteps,
    required this.probability,
    this.ratchet = 1,
    this.nudgeBeats = 0.0,
    this.paramLocks,
  });

  factory PianoRollStep.fromJson(Map<String, dynamic> json) {
    final rawPitches = (json['pitches'] as List<dynamic>?) ?? const <dynamic>[];
    return PianoRollStep(
      stepIndex: (json['step_index'] as num?)?.toInt() ?? 0,
      isRest: (json['is_rest'] as bool?) ?? false,
      isTie: (json['is_tie'] as bool?) ?? false,
      pitches: rawPitches
          .whereType<Map<String, dynamic>>()
          .map(PianoRollPitch.fromJson)
          .toList(growable: false),
      chordSymbol: json['chord_symbol'] as String?,
      velocity: (json['velocity'] as num?)?.toDouble() ?? 0.80,
      durationSteps: (json['duration_steps'] as num?)?.toDouble() ?? 1.0,
      probability: (json['probability'] as num?)?.toDouble() ?? 1.0,
      ratchet: ((json['ratchet'] as num?)?.toInt() ?? 1).clamp(1, 8),
      nudgeBeats: (json['nudge_beats'] as num?)?.toDouble() ?? 0.0,
      paramLocks: json['param_locks'] as String?,
    );
  }

  final int stepIndex;
  final bool isRest;
  final bool isTie;
  final List<PianoRollPitch> pitches;
  final String? chordSymbol;
  final double velocity;
  final double durationSteps;
  final double probability;
  final int ratchet;
  final double nudgeBeats;
  final String? paramLocks;

  /// Note names on this step (`["C4"]`, `["C4", "Eb4"]`, or `[]` when rest).
  List<String> get noteNames =>
      pitches.map((PianoRollPitch p) => p.noteName).toList(growable: false);

  /// Primary MIDI note number for monophonic display, or `null` if rest.
  int? get primaryMidi => pitches.isEmpty ? null : pitches.first.midi;
}

/// Melodic or harmonic sequence extracted from `.play(...)` / `.melody(...)` (`MelodicSequenceLens`).
@immutable
class MelodicSequenceLens {
  const MelodicSequenceLens({
    required this.sequenceIndex,
    required this.instrumentId,
    required this.methodName,
    required this.sectionName,
    required this.stepDurationBeats,
    this.gridSuffix,
    required this.arraySpan,
    this.expressionSpan,
    required this.steps,
    this.expressionCurves = const <String, Map<int, double>>{},
  });

  factory MelodicSequenceLens.fromJson(Map<String, dynamic> json) {
    final rawSteps = (json['steps'] as List<dynamic>?) ?? const <dynamic>[];
    final rawExprSpan = json['expression_span'];
    final rawCurves = json['expression_curves'];
    final parsedCurves = <String, Map<int, double>>{};
    if (rawCurves is Map<Object?, Object?>) {
      for (final entry in rawCurves.entries) {
        final laneKey = entry.key?.toString().trim().toLowerCase() ?? '';
        final rawPts = entry.value;
        if (laneKey.isEmpty || rawPts is! List<Object?>) continue;
        final ptsMap = <int, double>{};
        for (final pt in rawPts) {
          if (pt is List<Object?> && pt.length >= 2) {
            final idx = (pt[0] as num?)?.toInt();
            final val = (pt[1] as num?)?.toDouble();
            if (idx != null && val != null && val.isFinite) {
              ptsMap[idx] = val.clamp(0.0, 1.0);
            }
          }
        }
        if (ptsMap.isNotEmpty) {
          parsedCurves[laneKey] = Map<int, double>.unmodifiable(ptsMap);
        }
      }
    }
    return MelodicSequenceLens(
      sequenceIndex: (json['sequence_index'] as num?)?.toInt() ?? 0,
      instrumentId: (json['instrument_id'] as String?) ?? '',
      methodName: (json['method_name'] as String?) ?? 'melody',
      sectionName: (json['section_name'] as String?) ?? 'global',
      stepDurationBeats:
          (json['step_duration_beats'] as num?)?.toDouble() ?? 0.25,
      gridSuffix: json['grid_suffix'] as String?,
      arraySpan: SourceByteSpan.fromJson(
        (json['array_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      expressionSpan:
          rawExprSpan is Map<String, dynamic>
              ? SourceByteSpan.fromJson(rawExprSpan)
              : null,
      steps: rawSteps
          .whereType<Map<String, dynamic>>()
          .map(PianoRollStep.fromJson)
          .toList(growable: false),
      expressionCurves: Map<String, Map<int, double>>.unmodifiable(
        parsedCurves,
      ),
    );
  }

  final int sequenceIndex;
  final String instrumentId;
  final String methodName;
  final String sectionName;
  final double stepDurationBeats;
  final String? gridSuffix;
  final SourceByteSpan arraySpan;
  final SourceByteSpan? expressionSpan;
  final List<PianoRollStep> steps;
  final Map<String, Map<int, double>> expressionCurves;

  /// Looks up a Rust-derived normalized continuous expression/CC value (`0.0..=1.0`) for
  /// [wireKey] (`'bend'`, `'timbre'`, `'sustain'`, `'pressure'`, `'cutoff'`, `'pan'`) at [stepIndex].
  double? expressionValueAt(String wireKey, int stepIndex) =>
      expressionCurves[wireKey.trim().toLowerCase()]?[stepIndex];

  /// Canonical UI display label (`'1/8'`, `'1/16'`, `'1/32'`, `'1/8T'`, `'1/16T'`) derived from Rust SSOT.
  String get gridDivisionLabel {
    final suf = gridSuffix?.trim().toLowerCase();
    if (suf != null && suf.isNotEmpty) {
      final clean = suf.startsWith('/') ? suf.substring(1) : suf;
      switch (clean) {
        case '8t':
        case '8triplet':
          return '1/8T';
        case '16t':
        case '16triplet':
          return '1/16T';
        case '8':
          return '1/8';
        case '32':
          return '1/32';
        case '4':
          return '1/4';
      }
    }
    if ((stepDurationBeats - (1.0 / 3.0)).abs() < 0.01) return '1/8T';
    if ((stepDurationBeats - (1.0 / 6.0)).abs() < 0.01) return '1/16T';
    if ((stepDurationBeats - 0.5).abs() < 0.01) return '1/8';
    if ((stepDurationBeats - 0.125).abs() < 0.01) return '1/32';
    return '1/16';
  }

  /// Display label for the sequence selector pill.
  String get selectorLabel =>
      (methodName == 'bare' || methodName == 'play')
          ? '$instrumentId ($sectionName)'
          : '$instrumentId.$methodName ($sectionName)';
}

/// Single step cell in a `DrumPatternLens` (`DrumStepCell` in `crates/tonalang/src/lens/drums/mod.rs`).
@immutable
class DrumStepCell {
  const DrumStepCell({
    required this.stepIndex,
    required this.state,
    required this.velocity,
    required this.subdivision,
    required this.probability,
    this.isFlam = false,
  });

  factory DrumStepCell.fromJson(Map<String, dynamic> json) {
    return DrumStepCell(
      stepIndex: (json['step_index'] as num?)?.toInt() ?? 0,
      state: DrumStepState.fromWire((json['state'] as String?) ?? 'off'),
      velocity: (json['velocity'] as num?)?.toDouble() ?? 0.0,
      subdivision: (json['subdivision'] as num?)?.toInt() ?? 1,
      probability: (json['probability'] as num?)?.toDouble() ?? 1.0,
      isFlam: (json['is_flam'] as bool?) ?? false,
    );
  }

  final int stepIndex;
  final DrumStepState state;
  final double velocity;
  final int subdivision;
  final double probability;
  final bool isFlam;
}

/// Drum/percussion pattern call (`DrumPatternLens` in `crates/tonalang/src/lens/drums/mod.rs`).
@immutable
class DrumPatternLens {
  const DrumPatternLens({
    required this.patternIndex,
    required this.instrumentId,
    required this.methodName,
    required this.sectionName,
    required this.euclideanHits,
    required this.euclideanSteps,
    this.swing,
    this.groove,
    required this.callSpan,
    required this.steps,
  });

  factory DrumPatternLens.fromJson(Map<String, dynamic> json) {
    final rawSteps =
        (json['cells'] as List<dynamic>?) ??
        (json['steps'] as List<dynamic>?) ??
        const <dynamic>[];
    return DrumPatternLens(
      patternIndex: (json['pattern_index'] as num?)?.toInt() ?? 0,
      instrumentId: (json['instrument_id'] as String?) ?? '',
      methodName: (json['method_name'] as String?) ?? 'step',
      sectionName: (json['section_name'] as String?) ?? 'global',
      euclideanHits: (json['euclidean_hits'] as num?)?.toInt(),
      euclideanSteps: (json['euclidean_steps'] as num?)?.toInt(),
      swing: (json['swing'] as num?)?.toDouble(),
      groove: json['groove'] as String?,
      callSpan: SourceByteSpan.fromJson(
        (json['call_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      steps: rawSteps
          .whereType<Map<String, dynamic>>()
          .map(DrumStepCell.fromJson)
          .toList(growable: false),
    );
  }

  final int patternIndex;
  final String instrumentId;
  final String methodName;
  final String sectionName;
  final int? euclideanHits;
  final int? euclideanSteps;
  final double? swing;
  final String? groove;
  final SourceByteSpan callSpan;
  final List<DrumStepCell> steps;

  bool get isEuclidean => euclideanHits != null && euclideanSteps != null;

  String get displayTitle =>
      methodName == 'bare'
          ? '$instrumentId · $sectionName'
          : '$instrumentId.$methodName · $sectionName';
}

/// Single pad inside a 16-pad `DrumRackLens` projected directly from Rust (`M39.8`).
@immutable
class DrumRackPadLens {
  const DrumRackPadLens({
    required this.padIndex,
    required this.midiNote,
    required this.noteName,
    required this.voiceName,
    this.samplePath,
    required this.chokeGroup,
    required this.gain,
    required this.pan,
    required this.tune,
  });

  factory DrumRackPadLens.fromJson(Map<String, dynamic> json) {
    return DrumRackPadLens(
      padIndex: (json['pad_index'] as num?)?.toInt() ?? 0,
      midiNote: (json['midi_note'] as num?)?.toInt() ?? 36,
      noteName: (json['note_name'] as String?) ?? 'C1',
      voiceName: (json['voice_name'] as String?) ?? '',
      samplePath: json['sample_path'] as String?,
      chokeGroup: (json['choke_group'] as num?)?.toInt() ?? 0,
      gain: (json['gain'] as num?)?.toDouble() ?? 1.0,
      pan: (json['pan'] as num?)?.toDouble() ?? 0.0,
      tune: (json['tune'] as num?)?.toDouble() ?? 0.5,
    );
  }

  final int padIndex;
  final int midiNote;
  final String noteName;
  final String voiceName;
  final String? samplePath;
  final int chokeGroup;
  final double gain;
  final double pan;
  final double tune;
}

/// Multi-pad `DrumRack` declaration projected directly from Rust `extract_drum_racks` (`M39.8`).
@immutable
class DrumRackLens {
  const DrumRackLens({
    required this.instrumentId,
    required this.declarationSpan,
    required this.pads,
  });

  factory DrumRackLens.fromJson(Map<String, dynamic> json) {
    final rawPads = (json['pads'] as List<dynamic>?) ?? const <dynamic>[];
    return DrumRackLens(
      instrumentId: (json['instrument_id'] as String?) ?? '',
      declarationSpan: SourceByteSpan.fromJson(
        (json['declaration_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      pads: rawPads
          .whereType<Map<String, dynamic>>()
          .map(DrumRackPadLens.fromJson)
          .toList(growable: false),
    );
  }

  final String instrumentId;
  final SourceByteSpan declarationSpan;
  final List<DrumRackPadLens> pads;
}
