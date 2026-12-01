import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../protocol/studio_protocol.g.dart';

part 'sample_chop_lens_part.dart';
part 'sample_chop_peaks_part.dart';

/// Built-in studio & disk sample catalog entry for searching and spawning sliced samples.
@immutable
class StudioSampleCatalogEntry {
  const StudioSampleCatalogEntry({
    required this.fileName,
    required this.title,
    required this.category,
    required this.nativeBpm,
    required this.defaultSlices,
    required this.description,
  });

  final String fileName;
  final String title;
  final String category;
  final double nativeBpm;
  final int defaultSlices;
  final String description;

  static const List<StudioSampleCatalogEntry>
  defaultCatalog = <StudioSampleCatalogEntry>[
    StudioSampleCatalogEntry(
      fileName: 'drum_break_120bpm.wav',
      title: 'Classic Funk Break 120',
      category: 'Breaks',
      nativeBpm: 120.0,
      defaultSlices: 16,
      description:
          'Punchy acoustic breakbeat ready for 16th-note slice reordering & stutter chops.',
    ),
    StudioSampleCatalogEntry(
      fileName: 'amen_break_168bpm.wav',
      title: 'Jungle Amen Break 168',
      category: 'Breaks',
      nativeBpm: 168.0,
      defaultSlices: 16,
      description:
          'High-energy jungle break with crisp ride transients and snare rolls.',
    ),
    StudioSampleCatalogEntry(
      fileName: 'cyber_synth_chop.wav',
      title: 'Cyber Synth & Bass Chop',
      category: 'Synth Chops',
      nativeBpm: 128.0,
      defaultSlices: 8,
      description:
          'Cyberpunk complextro bass and metallic stab phrase for French Electro slicing.',
    ),
    StudioSampleCatalogEntry(
      fileName: 'vocal_chop_1.wav',
      title: 'Soul Vocal Hook Chop',
      category: 'Vocals',
      nativeBpm: 126.0,
      defaultSlices: 8,
      description:
          'Formant-rich melodic vocal phrase ideal for pitched slice melodies and .rev flips.',
    ),
    StudioSampleCatalogEntry(
      fileName: 'vintage_epiano_chord.wav',
      title: 'Vintage Tine Chord Bed',
      category: 'Chords',
      nativeBpm: 120.0,
      defaultSlices: 8,
      description:
          'Warm electric piano harmonic progression for lofi and house reslicing.',
    ),
    StudioSampleCatalogEntry(
      fileName: 'acid_stab_c2.wav',
      title: 'Resonant Acid Riff',
      category: 'Bass',
      nativeBpm: 135.0,
      defaultSlices: 16,
      description: 'Squelchy resonant saw phrase for techno slice permutation.',
    ),
  ];
}

/// Filter mode for a sliced `Sample("...")` instrument chain (`LowPass`, `HighPass`, `BandPass`).
enum SampleFilterMode {
  lowPass('lowpass', 'LowPass', 'LPF'),
  highPass('highpass', 'HighPass', 'HPF'),
  bandPass('bandpass', 'BandPass', 'BPF');

  const SampleFilterMode(
    this.webAudioType,
    this.tonaScriptModule,
    this.shortLabel,
  );

  /// BiquadFilterNode type string consumed by `web/tonband.js`.
  final String webAudioType;

  /// Canonical Tona filter module identifier (`LowPass`, `HighPass`, `BandPass`).
  final String tonaScriptModule;

  /// Short studio badge label (`LPF`, `HPF`, `BPF`).
  final String shortLabel;

  /// Canonical Tona filter method chain name (`lpf`, `hpf`, `bpf`).
  String get methodChainName => switch (this) {
    SampleFilterMode.lowPass => 'lpf',
    SampleFilterMode.highPass => 'hpf',
    SampleFilterMode.bandPass => 'bpf',
  };

  static SampleFilterMode fromTonalangModule(String raw) {
    final norm = raw.trim().toLowerCase();
    if (norm.contains('high') || norm == 'hpf') {
      return SampleFilterMode.highPass;
    }
    if (norm.contains('band') || norm == 'bpf') {
      return SampleFilterMode.bandPass;
    }
    return SampleFilterMode.lowPass;
  }
}

/// Curated 1-click studio chop patterns for `SampleChopLens`.
enum SampleChopPresetPattern {
  straight16(
    'straight_16',
    '1..16 Straight',
    'Plays slices 0..15 sequentially across 1 bar.',
  ),
  jungleAmen(
    'jungle_amen',
    'Jungle Amen',
    'Syncopated breakbeat with *2 flams, *4 snare rolls, and .rev turnaround.',
  ),
  frenchElectro(
    'french_electro',
    'French Electro',
    'Pitched complextro stabs (+3/-2 semitones) with reverse fills.',
  ),
  reverseFlip(
    'reverse_flip',
    'Reverse Flip',
    'Alternates forward transients and .rev time-flipped tails.',
  ),
  stutterDrill(
    'stutter_drill',
    'Stutter Drill',
    'Rapid *2 and *4 slice repeats with pitched turnaround.',
  ),
  halftimeGroove(
    'halftime_groove',
    'Halftime Chop',
    'Spacious halftime pocket with pitched vocal/chord chops.',
  );

  const SampleChopPresetPattern(this.id, this.label, this.description);

  final String id;
  final String label;
  final String description;

  /// Builds a 16-step `SampleChopStep` pattern adapted to [sliceCount].
  List<SampleChopStep> buildSteps(int sliceCount) {
    final n = sliceCount.clamp(1, 64);
    int wrap(int idx) => idx % n;
    switch (this) {
      case SampleChopPresetPattern.straight16:
        return List<SampleChopStep>.generate(
          16,
          (int i) => SampleChopStep(stepIndex: i, sliceIndex: wrap(i)),
          growable: false,
        );
      case SampleChopPresetPattern.jungleAmen:
        const slices = <int>[
          0,
          1,
          4,
          4,
          2,
          3,
          6,
          7,
          0,
          2,
          4,
          10,
          12,
          13,
          14,
          15,
        ];
        return List<SampleChopStep>.generate(16, (int i) {
          return SampleChopStep(
            stepIndex: i,
            sliceIndex: wrap(slices[i]),
            repeatCount: i == 3 ? 2 : (i == 11 ? 4 : (i == 15 ? 2 : 1)),
            isReversed: i == 7 || i == 15,
            pitchSemitones: i == 14 ? 3.0 : 0.0,
          );
        }, growable: false);
      case SampleChopPresetPattern.frenchElectro:
        const slices = <int>[
          0,
          3,
          2,
          5,
          4,
          7,
          6,
          1,
          0,
          5,
          4,
          8,
          10,
          11,
          12,
          15,
        ];
        const pitches = <double>[
          0,
          3,
          0,
          -2,
          0,
          5,
          0,
          0,
          0,
          3,
          -2,
          0,
          4,
          7,
          -5,
          0,
        ];
        return List<SampleChopStep>.generate(16, (int i) {
          return SampleChopStep(
            stepIndex: i,
            sliceIndex: wrap(slices[i]),
            repeatCount: (i == 6 || i == 13) ? 2 : 1,
            isReversed: i == 7 || i == 15,
            pitchSemitones: pitches[i],
          );
        }, growable: false);
      case SampleChopPresetPattern.reverseFlip:
        return List<SampleChopStep>.generate(16, (int i) {
          return SampleChopStep(
            stepIndex: i,
            sliceIndex: wrap(i),
            repeatCount: i % 4 == 3 ? 2 : 1,
            isReversed: i.isOdd,
          );
        }, growable: false);
      case SampleChopPresetPattern.stutterDrill:
        return List<SampleChopStep>.generate(16, (int i) {
          return SampleChopStep(
            stepIndex: i,
            sliceIndex: wrap((i ~/ 2) * 2),
            repeatCount: i % 4 == 2 ? 4 : (i.isOdd ? 2 : 1),
            isReversed: i == 7 || i == 15,
            pitchSemitones: i == 14 ? 5.0 : (i == 15 ? -3.0 : 0.0),
          );
        }, growable: false);
      case SampleChopPresetPattern.halftimeGroove:
        const slices = <int>[
          0,
          -1,
          2,
          3,
          4,
          -1,
          7,
          -1,
          0,
          1,
          -1,
          6,
          4,
          -1,
          11,
          15,
        ];
        return List<SampleChopStep>.generate(16, (int i) {
          final s = slices[i];
          if (s < 0) {
            return SampleChopStep(stepIndex: i, sliceIndex: -1);
          }
          return SampleChopStep(
            stepIndex: i,
            sliceIndex: wrap(s),
            repeatCount: i == 11 ? 2 : 1,
            isReversed: i == 6 || i == 15,
            pitchSemitones: i == 14 ? 3.0 : 0.0,
          );
        }, growable: false);
    }
  }
}

/// Single step in a `SampleChopLens` sequence (`[0 1 2*2 3.rev 4^+3 5.rev*2 _]`).
@immutable
class SampleChopStep {
  const SampleChopStep({
    required this.stepIndex,
    required this.sliceIndex,
    this.repeatCount = 1,
    this.isReversed = false,
    this.pitchSemitones = 0.0,
    this.velocity = 0.90,
  });

  final int stepIndex;

  /// Zero-based slice index (`0..sliceCount-1`), or `-1` when this step is a rest (`_`).
  final int sliceIndex;

  /// Sub-step repeat count (`1` normal, `2` for `*2` flam/repeat, `4` for `*4` stutter).
  final int repeatCount;

  /// True when the slice token has `.rev` time-flip modifier (`0.rev`, `2^+3.rev*2`).
  final bool isReversed;

  /// Per-step pitch shift in semitones (`0.0` normal, `+3.0` for `2^+3`, `-2.0` for `4^-2`).
  final double pitchSemitones;

  /// Step normalized velocity (`0.05..1.0`).
  final double velocity;

  bool get isRest => sliceIndex < 0;

  SampleChopStep copyWith({
    int? sliceIndex,
    int? repeatCount,
    bool? isReversed,
    double? pitchSemitones,
    double? velocity,
  }) {
    return SampleChopStep(
      stepIndex: stepIndex,
      sliceIndex: sliceIndex ?? this.sliceIndex,
      repeatCount: repeatCount ?? this.repeatCount,
      isReversed: isReversed ?? this.isReversed,
      pitchSemitones: pitchSemitones ?? this.pitchSemitones,
      velocity: velocity ?? this.velocity,
    );
  }

  /// Formats this step back into canonical Tona pattern syntax (`0`, `2*2`, `3.rev`, `2^+3.rev*2`, `_`).
  String toTokenString() {
    if (sliceIndex < 0) {
      return '_';
    }
    final buf = StringBuffer('$sliceIndex');
    if (pitchSemitones.abs() >= 0.05) {
      final rounded = pitchSemitones.roundToDouble();
      final isInt = (pitchSemitones - rounded).abs() < 0.05;
      final formatted =
          isInt
              ? rounded.toInt().toString()
              : pitchSemitones.toStringAsFixed(1);
      final sign = pitchSemitones > 0 ? '+' : '';
      buf.write('^$sign$formatted');
    }
    if (isReversed) {
      buf.write('.rev');
    }
    if (repeatCount > 1) {
      buf.write('*$repeatCount');
    }
    return buf.toString();
  }

  static SampleChopStep parseToken(int stepIndex, String rawToken) {
    final token = rawToken.trim();
    if (token.isEmpty || token == '.' || token == '_' || token == '-') {
      return SampleChopStep(stepIndex: stepIndex, sliceIndex: -1);
    }
    double vel = 0.90;
    String core = token;
    final atIdx = core.indexOf('@');
    if (atIdx > 0) {
      vel = double.tryParse(core.substring(atIdx + 1)) ?? 0.90;
      core = core.substring(0, atIdx);
    }
    int repeat = 1;
    final starIdx = core.indexOf('*');
    if (starIdx > 0) {
      repeat = int.tryParse(core.substring(starIdx + 1)) ?? 1;
      core = core.substring(0, starIdx);
    }
    bool rev = false;
    if (core.contains('.rev')) {
      rev = true;
      core = core.replaceAll('.rev', '');
    }
    double pitch = 0.0;
    final caretIdx = core.indexOf('^');
    if (caretIdx > 0) {
      pitch = double.tryParse(core.substring(caretIdx + 1)) ?? 0.0;
      core = core.substring(0, caretIdx);
    }
    final sliceIdx = int.tryParse(core) ?? -1;
    return SampleChopStep(
      stepIndex: stepIndex,
      sliceIndex: sliceIdx,
      repeatCount: repeat.clamp(1, 8),
      isReversed: rev,
      pitchSemitones: pitch.clamp(-24.0, 24.0),
      velocity: vel.clamp(0.05, 1.0),
    );
  }
}
