part of 'piano_roll_and_drums_panel.dart';

/// Read-only UI projection of a single independent pitch inside a polyphonic Piano Roll step (`M39.8`).
///
/// All `.tona` parsing and mutation lives exclusively in Rust SSOT (`crates/tonalang/src/lens/piano_roll/`).
@immutable
class PolyphonicPitchSpec {
  const PolyphonicPitchSpec({
    required this.noteName,
    required this.midi,
    required this.velocity,
    required this.durationSteps,
    this.ratchet = 1,
    this.nudgeBeats = 0.0,
    this.paramLocks,
  });

  factory PolyphonicPitchSpec.fromLensPitch(
    PianoRollPitch pitch,
    PianoRollStep step,
  ) => PolyphonicPitchSpec(
    noteName: pitch.noteName,
    midi: pitch.midi,
    velocity: pitch.effectiveVelocity(step.velocity),
    durationSteps: pitch.effectiveDuration(step.durationSteps),
    ratchet: pitch.effectiveRatchet(step.ratchet),
    nudgeBeats: pitch.effectiveNudge(step.nudgeBeats),
    paramLocks: pitch.paramLocks ?? step.paramLocks,
  );

  final String noteName;
  final int midi;
  final double velocity;
  final double durationSteps;
  final int ratchet;
  final double nudgeBeats;
  final String? paramLocks;

  PolyphonicPitchSpec copyWith({
    String? noteName,
    int? midi,
    double? velocity,
    double? durationSteps,
    int? ratchet,
    double? nudgeBeats,
    String? paramLocks,
    bool clearLocks = false,
  }) => PolyphonicPitchSpec(
    noteName: noteName ?? this.noteName,
    midi: midi ?? this.midi,
    velocity: velocity ?? this.velocity,
    durationSteps: durationSteps ?? this.durationSteps,
    ratchet: ratchet ?? this.ratchet,
    nudgeBeats: nudgeBeats ?? this.nudgeBeats,
    paramLocks: clearLocks ? null : (paramLocks ?? this.paramLocks),
  );
}

/// Pure UI display/projection helpers for polyphonic Piano Roll steps backed by Rust `TonaDocumentLens` (`M39.8`).
abstract final class PolyphonicPianoRollCodec {
  static const List<String> gridDivisions = <String>[
    '1/8',
    '1/16',
    '1/32',
    '1/8T',
    '1/16T',
  ];

  static int? parseNoteNameToMidi(String raw) {
    final base = raw.split('->').first.trim();
    final parsed = _parsePianoRollPitchAndOctave(base);
    if (parsed == null) return null;
    final pc = _extractRootMidiPitchClass(parsed.$1);
    return ((parsed.$2 + 1) * 12 + pc).clamp(0, 127);
  }

  static String midiToNoteName(int midi) {
    final clamped = midi.clamp(12, 108);
    final pc = clamped % 12;
    final oct = (clamped ~/ 12) - 1;
    return '${PianoRollTouchStudio._canonicalPitchNames[pc]}$oct';
  }

  /// Projects all independent polyphonic pitches on [step] directly from the Rust `TonaDocumentLens`.
  static List<PolyphonicPitchSpec> stepPitchesFromLens(PianoRollStep step) {
    if (step.isRest || step.isTie) {
      return const <PolyphonicPitchSpec>[];
    }
    return <PolyphonicPitchSpec>[
      for (final p in step.pitches) PolyphonicPitchSpec.fromLensPitch(p, step),
    ];
  }
}
