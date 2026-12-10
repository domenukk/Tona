import 'package:flutter/material.dart';

import '../constants/app_constants.dart';
import '../icons/tona_icons.dart';

export 'code_pad_modes.dart';
export 'missing_capability_models.dart';
export 'sample_chop_models.dart';
export 'studio_collab_models.dart';
export 'tona_code_map.dart';
export 'tona_unit.dart';
export '../icons/tona_icons.dart';

part 'studio_lenses_part.dart';

/// Enhanced enum mapping Rust `SemanticToken.token_type` strings to studio syntax colors.
enum SemanticTokenKind {
  keyword('keyword', AppConstants.accentCyan, FontWeight.w600),
  note('note', AppConstants.accentAmber, FontWeight.w600),
  chord('chord', AppConstants.accentLavender, FontWeight.w600),
  tag('tag', AppConstants.accentTeal, FontWeight.w500),
  number('number', Color(0xFF60A5FA), FontWeight.w500),
  string('string', Color(0xFF34D399), FontWeight.w400),
  operatorToken('operator', AppConstants.secondaryText, FontWeight.w500),
  type('type', AppConstants.accentTeal, FontWeight.w600),
  functionToken('function', AppConstants.accentCyan, FontWeight.w500),
  property('property', Color(0xFF93C5FD), FontWeight.w400),
  variable('variable', AppConstants.primaryText, FontWeight.w400),
  comment('comment', AppConstants.mutedText, FontWeight.w400);

  const SemanticTokenKind(this.wireValue, this.color, this.fontWeight);

  /// Wire string emitted by `crates/tonalang/src/completion/hover_and_tokens.rs`.
  final String wireValue;

  /// Foreground syntax highlight color.
  final Color color;

  /// Font weight for this token class.
  final FontWeight fontWeight;

  /// Parses the Rust wire string into a strongly-typed [SemanticTokenKind].
  static SemanticTokenKind fromWire(String raw) {
    final normalized = raw.trim().toLowerCase();
    for (final kind in SemanticTokenKind.values) {
      if (kind.wireValue == normalized) {
        return kind;
      }
    }
    if (normalized == 'symbol' ||
        normalized == 'enum' ||
        normalized == 'symbol_tag') {
      return SemanticTokenKind.tag;
    }
    if (normalized == 'pitch') {
      return SemanticTokenKind.note;
    }
    return SemanticTokenKind.variable;
  }
}

/// Enhanced enum mapping Rust `InCodeTokenKind` (`number_unit`, `symbol_tag`, `note_chord`).
enum InCodeTokenKind {
  numberUnit('number_unit', 'Numeric Parameter'),
  symbolTag('symbol_tag', 'Tag Option'),
  noteChord('note_chord', 'Note / Chord');

  const InCodeTokenKind(this.wireValue, this.label);

  /// Wire string emitted by Rust `InCodeTokenKind`.
  final String wireValue;

  /// Human-readable badge label.
  final String label;

  /// Parses the Rust wire string into an [InCodeTokenKind].
  static InCodeTokenKind fromWire(String raw) {
    for (final kind in InCodeTokenKind.values) {
      if (kind.wireValue == raw) {
        return kind;
      }
    }
    if (raw == 'tag_option') {
      return InCodeTokenKind.symbolTag;
    }
    return InCodeTokenKind.numberUnit;
  }
}

/// Enhanced enum mapping Rust `DrumStepState` (`off`, `hit`, `accent`, `ghost`, `roll2`, `roll4`).
enum DrumStepState {
  off('off', '_', 'Off', 0.0, AppConstants.interactiveSurface),
  hit('hit', 'x', 'Hit', 0.80, AppConstants.accentCyan),
  accent('accent', 'X', 'Accent', 1.0, AppConstants.accentAmber),
  ghost('ghost', 'o', 'Ghost', 0.35, AppConstants.accentTeal),
  roll2('roll2', 'x*2', 'Roll 2x', 0.85, AppConstants.accentLavender),
  roll4('roll4', 'x*4', 'Roll 4x', 0.92, AppConstants.accentRose);

  const DrumStepState(
    this.wireValue,
    this.tokenSymbol,
    this.label,
    this.defaultVelocity,
    this.color,
  );

  /// Wire string serialized by Rust `DrumStepState`.
  final String wireValue;

  /// Tona pattern token (`'.'`, `'x'`, `'X'`, `'o'`, `'x*2'`, `'x*4'`).
  final String tokenSymbol;

  /// Display label.
  final String label;

  /// Default normalized velocity (`0.0..1.0`).
  final double defaultVelocity;

  /// Accent color for the step cell.
  final Color color;

  /// Cycles to the next state on a single touch tap (`Off -> Hit -> Accent -> Ghost -> Roll2 -> Roll4 -> Off`).
  DrumStepState get nextCycleState {
    switch (this) {
      case DrumStepState.off:
        return DrumStepState.hit;
      case DrumStepState.hit:
        return DrumStepState.accent;
      case DrumStepState.accent:
        return DrumStepState.ghost;
      case DrumStepState.ghost:
        return DrumStepState.roll2;
      case DrumStepState.roll2:
        return DrumStepState.roll4;
      case DrumStepState.roll4:
        return DrumStepState.off;
    }
  }

  /// Parses the Rust wire string into a [DrumStepState].
  static DrumStepState fromWire(String raw) {
    for (final state in DrumStepState.values) {
      if (state.wireValue == raw) {
        return state;
      }
    }
    return DrumStepState.off;
  }
}

/// Enhanced enum for the bottom/right interactive studio workbench tabs.
enum StudioWorkbenchTab {
  pianoRoll('piano_roll', 'Piano Roll & Velocity', TonaIcon.piano),
  drumMatrix('drum_matrix', 'Drums & Euclidean', TonaIcon.grid),
  arranger('arranger', 'Live Arranger', TonaIcon.timeline),
  fxAndPunchIn('fx_punch_in', 'FX Chain & Punch-In', TonaIcon.sliders),
  moduleLibrary('module_library', '157 DSP Library', TonaIcon.widgets),
  samplerChops('sampler_chops', 'Sampler & Chops', TonaIcon.waveform);

  const StudioWorkbenchTab(this.id, this.label, this.icon);

  /// Alias for [fxAndPunchIn] used when focusing the device chain tray from the mixer console.
  static const StudioWorkbenchTab devices = fxAndPunchIn;

  /// Stable tab identifier.
  final String id;

  /// Tab title shown in the workbench navigation strip.
  final String label;

  /// Bespoke vector icon for the tab button.
  final TonaIcon icon;
}

/// Enhanced enum mapping Rust `PunchInFxKind` (`crates/tonalang/src/runtime/live_control.rs`).
/// Progress shape of a live section morph (`MorphCurve` in `crates/tonalang/src/morph.rs`).
enum MorphCurve {
  /// Slow start and finish, fast middle.
  scurve('scurve'),

  /// Even progress.
  linear('linear');

  const MorphCurve(this.wireValue);

  /// Serialized name sent to the Rust runtime.
  final String wireValue;
}

enum PunchInFxKind {
  stutter16(
    'stutter16',
    'Stutter 1/16',
    '1/16th beat repeat',
    'stutter',
    '1/16, dur: 1bar',
    AppConstants.accentCyan,
  ),
  stutter32(
    'stutter32',
    'Stutter 1/32',
    '1/32nd drill repeat',
    'stutter',
    '1/32, dur: 2beats',
    AppConstants.accentCyan,
  ),
  tapeStop(
    'tape_stop',
    'Tape Stop',
    'Vinyl motor brake',
    'tape_stop',
    'dur: 2beats',
    AppConstants.accentRose,
  ),
  spinUp(
    'spin_up',
    'Spin Up',
    'Pitch & filter riser',
    'spin_up',
    'dur: 2beats',
    AppConstants.accentAmber,
  ),
  djFilterLp(
    'dj_filter_lp',
    'DJ Filter LP',
    'Resonant lowpass sweep',
    'lpf',
    'from: 4.2khz, to: 280hz, dur: 4beats',
    AppConstants.accentTeal,
  ),
  djFilterHp(
    'dj_filter_hp',
    'DJ Filter HP',
    'Resonant highpass wash',
    'hpf',
    'from: 80hz, to: 1.8khz, dur: 4beats',
    AppConstants.accentTeal,
  ),
  spaceWash(
    'space_wash',
    'Space Wash',
    'Hall reverb & dub throw',
    'wash',
    'mix: 0.75, dur: 4beats',
    AppConstants.accentLavender,
  ),
  freeze(
    'freeze',
    'Freeze',
    'Infinite tail freeze',
    'freeze',
    'dur: 4beats',
    AppConstants.accentLavender,
  ),
  bitCrush(
    'bit_crush',
    'BitCrush',
    'Lo-fi 6-bit downsample',
    'crush',
    'bits: 6, dur: 2beats',
    AppConstants.accentAmber,
  ),
  rhythmicGate(
    'rhythmic_gate',
    'Trance Gate',
    '1/16th chopper gate',
    'gate',
    '1/16, dur: 1bar',
    AppConstants.accentCyan,
  ),
  subDrop(
    'sub_drop',
    'Sub Drop',
    'Deep sub impact dive',
    'sub_drop',
    'from: 90hz, to: 32hz, dur: 2beats',
    AppConstants.accentRose,
  );

  const PunchInFxKind(
    this.wireValue,
    this.label,
    this.subtitle,
    this.bakeMethod,
    this.defaultBakeArgs,
    this.color,
  );

  /// Wire string matching `crates/tonalang/src/runtime/live_control.rs`.
  final String wireValue;

  /// Short pad title.
  final String label;

  /// Brief description displayed on the performance pad.
  final String subtitle;

  /// Method name emitted when baking into a `.tona` script.
  final String bakeMethod;

  /// Default arguments emitted when baking into a `.tona` script.
  final String defaultBakeArgs;

  /// Active pad glow/border color.
  final Color color;

  /// Bespoke SVG icon representing this performance effect.
  TonaIcon get icon => switch (this) {
    PunchInFxKind.stutter16 => TonaIcon.fxStutter,
    PunchInFxKind.stutter32 => TonaIcon.fxStutter,
    PunchInFxKind.tapeStop => TonaIcon.fxTapeStop,
    PunchInFxKind.spinUp => TonaIcon.fxSpinUp,
    PunchInFxKind.djFilterLp => TonaIcon.fxFilterLp,
    PunchInFxKind.djFilterHp => TonaIcon.fxFilterHp,
    PunchInFxKind.spaceWash => TonaIcon.fxSpaceWash,
    PunchInFxKind.freeze => TonaIcon.fxFreeze,
    PunchInFxKind.bitCrush => TonaIcon.fxBitCrush,
    PunchInFxKind.rhythmicGate => TonaIcon.fxGate,
    PunchInFxKind.subDrop => TonaIcon.fxSubDrop,
  };

  /// Compact glyph badge shown next to the SVG icon when space permits.
  String get shortBadge => switch (this) {
    PunchInFxKind.stutter16 => '1/16',
    PunchInFxKind.stutter32 => '1/32',
    PunchInFxKind.tapeStop => 'STOP',
    PunchInFxKind.spinUp => 'RISE',
    PunchInFxKind.djFilterLp => 'LPF',
    PunchInFxKind.djFilterHp => 'HPF',
    PunchInFxKind.spaceWash => 'WASH',
    PunchInFxKind.freeze => 'FRZ',
    PunchInFxKind.bitCrush => 'BIT',
    PunchInFxKind.rhythmicGate => 'GATE',
    PunchInFxKind.subDrop => 'SUB',
  };

  /// Parses the Rust wire string into a [PunchInFxKind].
  static PunchInFxKind fromWire(String raw) {
    for (final fx in PunchInFxKind.values) {
      if (fx.wireValue == raw) {
        return fx;
      }
    }
    return PunchInFxKind.stutter16;
  }
}

/// Enhanced enum mapping `md-tmpl` `AgentTaskMode` in `prompts/coproducer_system.tmpl.md`.
enum AgentTaskMode {
  compose('Compose', 'Compose', 'Write melodies, chords & counter-lines'),
  soundDesign('SoundDesign', 'Sound Design', 'Sculpt synths, FM & modulation'),
  mixMaster('MixMaster', 'Mix & Master', 'Fix mud, sidechain & loudness'),
  arrange('Arrange', 'Arrange', 'Build intro, drop & transitions'),
  fixErrors('FixErrors', 'Fix Errors', 'Repair syntax & routing diagnostics');

  const AgentTaskMode(this.wireValue, this.label, this.description);

  /// Wire string matching `AgentTaskMode` serde representation.
  final String wireValue;

  /// Display pill label.
  final String label;

  /// Tooltip / subtitle description.
  final String description;

  /// Parses the Rust wire string into an [AgentTaskMode].
  static AgentTaskMode fromWire(String raw) {
    for (final mode in AgentTaskMode.values) {
      if (mode.wireValue.toLowerCase() == raw.toLowerCase()) {
        return mode;
      }
    }
    return AgentTaskMode.compose;
  }
}
