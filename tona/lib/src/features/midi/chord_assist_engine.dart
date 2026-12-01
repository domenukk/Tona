import 'package:flutter/foundation.dart';

/// Base chord quality modifier for one-finger Chord-Assist performance (`Dim / Min / Maj / Sus`).
enum ChordAssistQuality {
  dim('Dim', 'dim', <int>[0, 3, 6]),
  minor('Min', 'm', <int>[0, 3, 7]),
  major('Maj', '', <int>[0, 4, 7]),
  sus('Sus', 'sus4', <int>[0, 5, 7]);

  const ChordAssistQuality(this.label, this.symbolSuffix, this.intervals);

  final String label;
  final String symbolSuffix;
  final List<int> intervals;
}

/// Stackable harmonic extension modifier (`6 / m7 / M7 / 9`) matching `tonband::ChordExtension`.
enum ChordAssistExtension {
  none('Triad', ''),
  sixth('6', '6'),
  minor7('m7', '7'),
  major7('M7', 'maj7'),
  ninth('9', '9');

  const ChordAssistExtension(this.label, this.symbolSuffix);

  final String label;
  final String symbolSuffix;
}

/// Diatonic scale family used by `Key Lock` to snap played roots and auto-select triad quality.
enum ChordAssistKeyScale {
  major('Maj'),
  minor('Min');

  const ChordAssistKeyScale(this.label);

  final String label;

  static ChordAssistKeyScale fromScaleName(String raw) {
    final low = raw.trim().replaceFirst('#', '').toLowerCase();
    return low.contains('min') ||
            low.contains('dorian') ||
            low.contains('phrygian') ||
            low.contains('aeolian') ||
            low.contains('locrian')
        ? ChordAssistKeyScale.minor
        : ChordAssistKeyScale.major;
  }
}

/// Resolved chord voicing output ready for MIDI audition, OLED readout, and `.tona` recording.
@immutable
class ChordAssistResolvedChord {
  const ChordAssistResolvedChord({
    required this.symbol,
    required this.rootMidi,
    required this.chordNotes,
    this.bassNote,
  });

  /// Canonical `.tona` chord symbol (e.g. `Cm9`, `Fmaj7`, `Csus4`, `Cmaj7/E`).
  final String symbol;

  /// Effective root MIDI note after optional `Key Lock` snapping.
  final int rootMidi;

  /// Voiced upper-structure MIDI notes sorted ascending.
  final List<int> chordNotes;

  /// Optional independent root-following bass split MIDI note (`C1..C4`).
  final int? bassNote;

  /// All distinct sounding MIDI notes (`bassNote` first if enabled).
  List<int> get allMidiNotes {
    final result = <int>[];
    if (bassNote != null) {
      result.add(bassNote!);
    }
    for (final n in chordNotes) {
      if (!result.contains(n)) {
        result.add(n);
      }
    }
    return List<int>.unmodifiable(result);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ChordAssistResolvedChord &&
          symbol == other.symbol &&
          rootMidi == other.rootMidi &&
          bassNote == other.bassNote &&
          listEquals(chordNotes, other.chordNotes);

  @override
  int get hashCode =>
      Object.hash(symbol, rootMidi, bassNote, Object.hashAll(chordNotes));
}

/// Pure, strongly-typed one-finger Chord-Assist voicing engine mirroring `tonband::modules::chordifier::voicing`.
abstract final class ChordAssistEngine {
  static const int voicingOctaveSpan = 3;
  static const int minBassMidi = 24;
  static const int maxBassMidi = 60;
  static const int semitonesPerOctave = 12;

  static const List<String> _sharpPitchNames = <String>[
    'C',
    'C#',
    'D',
    'Eb',
    'E',
    'F',
    'F#',
    'G',
    'Ab',
    'A',
    'Bb',
    'B',
  ];

  static const List<(int, ChordAssistQuality)> _majorDegrees =
      <(int, ChordAssistQuality)>[
        (0, ChordAssistQuality.major),
        (2, ChordAssistQuality.minor),
        (4, ChordAssistQuality.minor),
        (5, ChordAssistQuality.major),
        (7, ChordAssistQuality.major),
        (9, ChordAssistQuality.minor),
        (11, ChordAssistQuality.dim),
      ];

  static const List<(int, ChordAssistQuality)> _minorDegrees =
      <(int, ChordAssistQuality)>[
        (0, ChordAssistQuality.minor),
        (2, ChordAssistQuality.dim),
        (3, ChordAssistQuality.major),
        (5, ChordAssistQuality.minor),
        (7, ChordAssistQuality.minor),
        (8, ChordAssistQuality.major),
        (10, ChordAssistQuality.major),
      ];

  /// Parses a song root token (`C3`, `F#2`, `Bb1`, `Eb`) into its pitch class (`0..11`).
  static int parsePitchClass(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return 0;
    final letter = trimmed[0].toUpperCase();
    final base = switch (letter) {
      'C' => 0,
      'D' => 2,
      'E' => 4,
      'F' => 5,
      'G' => 7,
      'A' => 9,
      'B' => 11,
      _ => 0,
    };
    var accidental = 0;
    if (trimmed.length >= 2) {
      final second = trimmed[1];
      if (second == '#') {
        accidental = 1;
      } else if (second == 'b' || second == '♭') {
        accidental = -1;
      }
    }
    return (base + accidental) % semitonesPerOctave;
  }

  /// Snaps `rootMidi` to `(keyRootPc, keyScale)` and selects the diatonic triad quality.
  static (int, ChordAssistQuality) snapToKey(
    int rootMidi,
    int keyRootPc,
    ChordAssistKeyScale keyScale,
  ) {
    final table =
        keyScale == ChordAssistKeyScale.major ? _majorDegrees : _minorDegrees;
    final normKey = keyRootPc % semitonesPerOctave;
    final relPc = (rootMidi - normKey) % semitonesPerOctave;
    var bestDelta = semitonesPerOctave;
    var bestQuality = table.first.$2;
    for (final (degPc, quality) in table) {
      var delta = degPc - relPc;
      if (delta > 6) {
        delta -= semitonesPerOctave;
      } else if (delta < -6) {
        delta += semitonesPerOctave;
      }
      if (delta.abs() < bestDelta.abs()) {
        bestDelta = delta;
        bestQuality = quality;
      }
    }
    return ((rootMidi + bestDelta).clamp(0, 127), bestQuality);
  }

  /// Continuously rotates `notes` one voice at a time across `±voicingOctaveSpan` octaves.
  static List<int> applyContinuousVoicing(List<int> baseNotes, double voicing) {
    if (baseNotes.isEmpty) return const <int>[];
    final sorted = List<int>.from(baseNotes)..sort();
    if (!voicing.isFinite) {
      return sorted
          .where((int n) => n >= 0 && n <= 127)
          .toList(growable: false);
    }
    final clamped = voicing.clamp(-1.0, 1.0);
    final maxSteps = sorted.length * voicingOctaveSpan;
    final steps = (clamped * maxSteps).round();
    if (steps == 0) {
      return sorted
          .where((int n) => n >= 0 && n <= 127)
          .toList(growable: false);
    }
    final len = sorted.length;
    if (steps > 0) {
      final octaves = steps ~/ len;
      final shifts = steps % len;
      for (var i = 0; i < len; i++) {
        sorted[i] += octaves * semitonesPerOctave;
      }
      for (var i = 0; i < shifts; i++) {
        sorted[i] += semitonesPerOctave;
      }
    } else {
      final absSteps = steps.abs();
      final octaves = absSteps ~/ len;
      final shifts = absSteps % len;
      for (var i = 0; i < len; i++) {
        sorted[i] -= octaves * semitonesPerOctave;
      }
      for (var i = 0; i < shifts; i++) {
        sorted[len - 1 - i] -= semitonesPerOctave;
      }
    }
    sorted.sort();
    return sorted.where((int n) => n >= 0 && n <= 127).toList(growable: false);
  }

  /// Computes an independent root-following (or chord-tone rotated) bass MIDI note (`C1..C4`).
  static int? computeBassNote(
    int rootMidi,
    List<int> baseNotes,
    double bassVoicing,
  ) {
    if (!bassVoicing.isFinite) {
      return null;
    }
    final bv = bassVoicing.clamp(-2.0, 2.0);
    int rawPitch;
    if (bv <= 0.0 || baseNotes.isEmpty) {
      final octShift = bv < -1.25 ? -2 : (bv < -0.25 ? -1 : 0);
      rawPitch = rootMidi + octShift * semitonesPerOctave;
    } else {
      final idx = ((bv * 0.5) * (baseNotes.length - 1)).round().clamp(
        0,
        baseNotes.length - 1,
      );
      final pc = baseNotes[idx] % semitonesPerOctave;
      final targetOct =
          ((rootMidi - semitonesPerOctave) / semitonesPerOctave).floor();
      rawPitch = targetOct * semitonesPerOctave + pc;
    }
    var folded = rawPitch;
    while (folded > maxBassMidi) {
      folded -= semitonesPerOctave;
    }
    while (folded < minBassMidi) {
      folded += semitonesPerOctave;
    }
    return folded.clamp(0, 127);
  }

  /// Formats a canonical `.tona` chord symbol (`Cm9`, `Fmaj7`, `Csus4`, `Cmaj7/E`).
  static String formatChordSymbol({
    required int rootMidi,
    required ChordAssistQuality quality,
    required ChordAssistExtension extension,
    int? bassNote,
  }) {
    final rootName = _sharpPitchNames[rootMidi % semitonesPerOctave];
    final body = switch ((quality, extension)) {
      (ChordAssistQuality.major, ChordAssistExtension.none) => 'maj',
      (ChordAssistQuality.minor, ChordAssistExtension.none) => 'm',
      (ChordAssistQuality.dim, ChordAssistExtension.none) => 'dim',
      (ChordAssistQuality.sus, ChordAssistExtension.none) => 'sus4',
      (ChordAssistQuality.major, ChordAssistExtension.sixth) => 'maj6',
      (ChordAssistQuality.minor, ChordAssistExtension.sixth) => 'm6',
      (ChordAssistQuality.dim, ChordAssistExtension.sixth) => 'dim7',
      (ChordAssistQuality.sus, ChordAssistExtension.sixth) => '6sus4',
      (ChordAssistQuality.major, ChordAssistExtension.minor7) => 'dom7',
      (ChordAssistQuality.minor, ChordAssistExtension.minor7) => 'm7',
      (ChordAssistQuality.dim, ChordAssistExtension.minor7) => 'm7b5',
      (ChordAssistQuality.sus, ChordAssistExtension.minor7) => '7sus4',
      (ChordAssistQuality.major, ChordAssistExtension.major7) => 'maj7',
      (ChordAssistQuality.minor, ChordAssistExtension.major7) => 'mMaj7',
      (ChordAssistQuality.dim, ChordAssistExtension.major7) => 'mMaj7b5',
      (ChordAssistQuality.sus, ChordAssistExtension.major7) => 'maj7sus4',
      (ChordAssistQuality.major, ChordAssistExtension.ninth) => 'dom9',
      (ChordAssistQuality.minor, ChordAssistExtension.ninth) => 'm9',
      (ChordAssistQuality.dim, ChordAssistExtension.ninth) => 'm9b5',
      (ChordAssistQuality.sus, ChordAssistExtension.ninth) => '9sus4',
    };
    if (bassNote != null &&
        (bassNote % semitonesPerOctave) != (rootMidi % semitonesPerOctave)) {
      final bassName = _sharpPitchNames[bassNote % semitonesPerOctave];
      return '$rootName$body/$bassName';
    }
    return '$rootName$body';
  }

  /// Resolves the complete chord voicing and canonical symbol for an input MIDI trigger.
  static ChordAssistResolvedChord resolve({
    required int inputMidi,
    ChordAssistQuality? explicitQuality,
    required ChordAssistExtension extension,
    required bool keyLock,
    required int keyRootPc,
    required ChordAssistKeyScale keyScale,
    required double voicing,
    required bool bassSplit,
    required double bassVoicing,
  }) {
    final (effRoot, diatonicQuality) =
        keyLock
            ? snapToKey(inputMidi, keyRootPc, keyScale)
            : (inputMidi.clamp(0, 127), ChordAssistQuality.major);
    final effQuality = explicitQuality ?? diatonicQuality;
    final base = <int>[
      for (final interval in effQuality.intervals) effRoot + interval,
    ];
    switch (extension) {
      case ChordAssistExtension.none:
        break;
      case ChordAssistExtension.sixth:
        base.add(effRoot + 9);
      case ChordAssistExtension.minor7:
        base.add(effRoot + 10);
      case ChordAssistExtension.major7:
        base.add(effRoot + 11);
      case ChordAssistExtension.ninth:
        base.add(effRoot + 10);
        base.add(effRoot + 14);
    }
    final uniqueBase = base.toSet().toList()..sort();
    final voiced = applyContinuousVoicing(uniqueBase, voicing);
    final bass =
        bassSplit ? computeBassNote(effRoot, uniqueBase, bassVoicing) : null;
    final symbol = formatChordSymbol(
      rootMidi: effRoot,
      quality: effQuality,
      extension: extension,
      bassNote: bass,
    );
    return ChordAssistResolvedChord(
      symbol: symbol,
      rootMidi: effRoot,
      chordNotes: voiced,
      bassNote: bass,
    );
  }
}

/// Reactive state holder for live QWERTY/touch Chord-Assist controls & OLED readout.
class ChordAssistController extends ChangeNotifier {
  bool _enabled = false;
  bool _keyLock = true;
  bool _bassSplit = false;
  ChordAssistQuality? _explicitQuality;
  ChordAssistExtension _extension = ChordAssistExtension.none;
  double _voicing = 0.0;
  double _bassVoicing = -1.0;
  int _keyRootPc = 0;
  ChordAssistKeyScale _keyScale = ChordAssistKeyScale.minor;
  String _lastChordSymbol = '—';
  ChordAssistResolvedChord? _lastResolvedChord;

  bool get enabled => _enabled;
  bool get keyLock => _keyLock;
  bool get bassSplit => _bassSplit;
  ChordAssistQuality? get explicitQuality => _explicitQuality;
  ChordAssistExtension get extension => _extension;
  double get voicing => _voicing;
  double get bassVoicing => _bassVoicing;
  int get keyRootPc => _keyRootPc;
  ChordAssistKeyScale get keyScale => _keyScale;
  String get lastChordSymbol => _lastChordSymbol;
  ChordAssistResolvedChord? get lastResolvedChord => _lastResolvedChord;

  void setEnabled(bool value) {
    if (_enabled == value) return;
    _enabled = value;
    if (!value) {
      _lastChordSymbol = '—';
      _lastResolvedChord = null;
    }
    notifyListeners();
  }

  void setKeyLock(bool value) {
    if (_keyLock == value) return;
    _keyLock = value;
    notifyListeners();
  }

  void setBassSplit(bool value) {
    if (_bassSplit == value) return;
    _bassSplit = value;
    notifyListeners();
  }

  void setExplicitQuality(ChordAssistQuality? quality) {
    if (_explicitQuality == quality) return;
    _explicitQuality = quality;
    notifyListeners();
  }

  void toggleQuality(ChordAssistQuality quality) {
    _explicitQuality = _explicitQuality == quality ? null : quality;
    notifyListeners();
  }

  void toggleExtension(ChordAssistExtension ext) {
    _extension = _extension == ext ? ChordAssistExtension.none : ext;
    notifyListeners();
  }

  void setVoicing(double value) {
    if (!value.isFinite) return;
    final clamped = value.clamp(-1.0, 1.0);
    if ((_voicing - clamped).abs() < 1e-4) return;
    _voicing = clamped;
    notifyListeners();
  }

  void setBassVoicing(double value) {
    if (!value.isFinite) return;
    final clamped = value.clamp(-2.0, 2.0);
    if ((_bassVoicing - clamped).abs() < 1e-4) return;
    _bassVoicing = clamped;
    notifyListeners();
  }

  void syncSongKey(String rootToken, String scaleToken) {
    final nextPc = ChordAssistEngine.parsePitchClass(rootToken);
    final nextScale = ChordAssistKeyScale.fromScaleName(scaleToken);
    if (nextPc == _keyRootPc && nextScale == _keyScale) return;
    _keyRootPc = nextPc;
    _keyScale = nextScale;
    notifyListeners();
  }

  ChordAssistResolvedChord resolveTrigger(int inputMidi) {
    final resolved = ChordAssistEngine.resolve(
      inputMidi: inputMidi,
      explicitQuality: _explicitQuality,
      extension: _extension,
      keyLock: _keyLock,
      keyRootPc: _keyRootPc,
      keyScale: _keyScale,
      voicing: _voicing,
      bassSplit: _bassSplit,
      bassVoicing: _bassVoicing,
    );
    if (_lastChordSymbol != resolved.symbol || _lastResolvedChord != resolved) {
      _lastChordSymbol = resolved.symbol;
      _lastResolvedChord = resolved;
      notifyListeners();
    }
    return resolved;
  }
}
