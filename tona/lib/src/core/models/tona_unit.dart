/// Strongly typed single source of truth for numerical, physical, and musical
/// units across Tondaw (device cards, inline code scrubbers, and automation lanes).
enum TonaUnit {
  hz('hz', 'Hz', 'Frequency (Hz)', 20.0, 20000.0, 1.0),
  khz(
    'khz',
    'kHz',
    'Frequency (kHz)',
    0.02,
    20.0,
    0.01,
    aliases: <String>['k'],
  ),
  ms('ms', 'ms', 'Milliseconds (ms)', 0.1, 5000.0, 1.0),
  seconds('s', 's', 'Seconds (s)', 0.0, 30.0, 0.01, aliases: <String>['sec']),
  db('db', 'dB', 'Decibels (dB)', -60.0, 12.0, 0.1),
  dbu('dbu', 'dBu', 'Decibels unloaded (dBu)', -60.0, 60.0, 0.5),
  percent('%', '%', 'Percentage (%)', 0.0, 100.0, 1.0),
  bpm('bpm', 'BPM', 'Tempo (BPM)', 20.0, 300.0, 0.5),
  beats('beats', 'beats', 'Rhythmic Beats', 0.125, 64.0, 0.25),
  bars('bars', 'bars', 'Musical Bars', 1.0, 128.0, 1.0),
  semitones(
    'st',
    'st',
    'Semitones (Pitch)',
    -48.0,
    48.0,
    1.0,
    aliases: <String>['semitone', 'semitones'],
  ),
  cents(
    'cents',
    'cents',
    'Cents (Fine Pitch)',
    -100.0,
    100.0,
    1.0,
    aliases: <String>['cent', 'ct'],
  ),
  normalized('', '', 'Normalized Scalar', 0.0, 1.0, 0.01),
  other('', '', 'Custom Unit', 0.0, 1.0, 0.01);

  const TonaUnit(
    this.suffix,
    this.symbol,
    this.description,
    this.minValue,
    this.maxValue,
    this.stepSize, {
    this.aliases = const <String>[],
  });

  /// Canonical lowercase code/catalog unit token (e.g. `'hz'`, `'khz'`, `'db'`).
  final String suffix;

  /// Canonical human-readable display symbol (e.g. `'Hz'`, `'kHz'`, `'dB'`).
  final String symbol;

  /// Human-readable unit description for tooltips and accessibility.
  final String description;

  /// Default minimum scrubbing bound for inline code literals.
  final double minValue;

  /// Default maximum scrubbing bound for inline code literals.
  final double maxValue;

  /// Default scrubbing increment step for inline code literals.
  final double stepSize;

  /// Accepted lowercase aliases when parsing raw catalog unit strings.
  final List<String> aliases;

  /// Shared unit-conversion and heuristic constants.
  static const double secondsMinBoundForMsHeuristic = 0.05;
  static const double secondsMaxBoundForMsHeuristic = 30.0;
  static const double secondsToMsScale = 1000.0;
  static const double msToSecondsScale = 0.001;
  static const double msToSecondsThreshold = 1000.0;
  static const double hzMinMaxBoundForKhzHeuristic = 100.0;
  static const double hzToKhzThreshold = 1000.0;
  static const double hzToKhzScale = 0.001;
  static const double khzToHzScale = 1000.0;
  static const double percentToUnitScale = 0.01;
  static const double semitoneToCentsScale = 100.0;
  static const double centsToSemitoneScale = 0.01;
  static const double identityScale = 1.0;

  static const List<TonaUnit> _orderedBySuffixLengthDesc = <TonaUnit>[
    TonaUnit.beats,
    TonaUnit.cents,
    TonaUnit.bars,
    TonaUnit.khz,
    TonaUnit.bpm,
    TonaUnit.dbu,
    TonaUnit.hz,
    TonaUnit.db,
    TonaUnit.ms,
    TonaUnit.semitones,
    TonaUnit.seconds,
    TonaUnit.percent,
  ];

  static bool _isAsciiDigit(int codeUnit) =>
      codeUnit >= 0x30 && codeUnit <= 0x39;

  /// Whether this unit represents a frequency (`hz` or `khz`).
  bool get isFrequency => this == TonaUnit.hz || this == TonaUnit.khz;

  /// Whether a normalized `[0, 1]` catalog parameter carrying this unit should
  /// suppress the raw unit suffix and format as a percentage.
  bool get suppressesNormalizedCatalogUnit => switch (this) {
    TonaUnit.ms || TonaUnit.hz || TonaUnit.semitones => true,
    TonaUnit.khz ||
    TonaUnit.seconds ||
    TonaUnit.db ||
    TonaUnit.dbu ||
    TonaUnit.percent ||
    TonaUnit.bpm ||
    TonaUnit.beats ||
    TonaUnit.bars ||
    TonaUnit.cents ||
    TonaUnit.normalized ||
    TonaUnit.other => false,
  };

  /// Parses a raw unit identifier (e.g. `'Hz'`, `'kHz'`, `'sec'`, `'semitones'`).
  ///
  /// Returns [TonaUnit.normalized] for null/empty strings and [TonaUnit.other]
  /// for non-empty unrecognized unit labels.
  static TonaUnit parse(String? raw) {
    final trimmed = (raw ?? '').trim().toLowerCase();
    final normalizedKey =
        trimmed.startsWith('.') ? trimmed.substring(1) : trimmed;
    if (normalizedKey.isEmpty) {
      return TonaUnit.normalized;
    }
    for (final unit in TonaUnit.values) {
      if (unit == TonaUnit.normalized || unit == TonaUnit.other) {
        continue;
      }
      if (unit.suffix == normalizedKey ||
          unit.aliases.contains(normalizedKey)) {
        return unit;
      }
    }
    return TonaUnit.other;
  }

  /// Parses the unit suffix from an inline Tona number literal
  /// (e.g. `'2.4khz'` -> [TonaUnit.khz], `'1420hz'` -> [TonaUnit.hz]).
  static TonaUnit fromToken(String text) {
    final lower = text.toLowerCase().trim();
    for (final unit in _orderedBySuffixLengthDesc) {
      final sfx = unit.suffix;
      if (sfx.isEmpty) continue;
      final dotSfx = '.$sfx';
      if (lower.endsWith(dotSfx)) {
        final prevIdx = lower.length - dotSfx.length - 1;
        if (prevIdx >= 0 && _isAsciiDigit(lower.codeUnitAt(prevIdx))) {
          return unit;
        }
      } else if (lower.endsWith(sfx)) {
        final prevIdx = lower.length - sfx.length - 1;
        if (prevIdx >= 0 && _isAsciiDigit(lower.codeUnitAt(prevIdx))) {
          return unit;
        }
      }
    }
    return TonaUnit.normalized;
  }

  /// Formats a raw numeric value into its human-readable representation for
  /// automation lanes and compact readouts.
  String formatValue(double val) {
    return switch (this) {
      TonaUnit.hz =>
        val >= hzToKhzThreshold
            ? '${(val * hzToKhzScale).toStringAsFixed(1)} ${TonaUnit.khz.symbol}'
            : '${val.toStringAsFixed(0)} $symbol',
      TonaUnit.khz => '${val.toStringAsFixed(1)} $symbol',
      TonaUnit.db => '${val > 0 ? '+' : ''}${val.toStringAsFixed(1)} $symbol',
      TonaUnit.dbu => '${val.toStringAsFixed(1)} $symbol',
      TonaUnit.percent => '${val.toStringAsFixed(1)}$symbol',
      TonaUnit.bpm => '${val.toStringAsFixed(1)} $symbol',
      TonaUnit.ms =>
        (val >= 1.0 && (val - val.roundToDouble()).abs() < 0.05)
            ? '${val.round()} $symbol'
            : '${val.toStringAsFixed(1)} $symbol',
      TonaUnit.seconds => '${val.toStringAsFixed(2)} $symbol',
      TonaUnit.cents => '${val.toStringAsFixed(0)} $symbol',
      TonaUnit.semitones => '${val.toStringAsFixed(0)} $symbol',
      TonaUnit.beats || TonaUnit.bars => '${val.toStringAsFixed(2)} $symbol',
      TonaUnit.normalized || TonaUnit.other => val.toStringAsFixed(2),
    };
  }
}
