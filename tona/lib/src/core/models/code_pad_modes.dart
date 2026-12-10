import 'package:flutter/foundation.dart';

/// Layout mode for the Tona Code Pad inside Tondaw.
enum CodePadLayoutMode {
  split('split', 'Split', 'Code beside Arrangement'),
  fullStage('full_stage', 'Code First', 'Full-stage live-coding pad');

  const CodePadLayoutMode(this.wireValue, this.label, this.tooltip);

  /// Canonical serialized identifier.
  final String wireValue;

  /// Concise display label.
  final String label;

  /// Hover tooltip text.
  final String tooltip;

  /// Parses a serialized wire value, defaulting to [split].
  static CodePadLayoutMode fromWire(String? raw) {
    final norm = (raw ?? '').trim().toLowerCase();
    for (final mode in CodePadLayoutMode.values) {
      if (mode.wireValue == norm || mode.name.toLowerCase() == norm) {
        return mode;
      }
    }
    return CodePadLayoutMode.split;
  }
}

/// Pointer interaction mode inside the Tona Code Pad.
enum CodePadInteractionMode {
  edit('edit', 'Edit', 'Type code; drag directly on numbers to scrub'),
  perform(
    'perform',
    'Play',
    'Play / Tweak Lock — slide numbers, tap #tags, audition/transpose notes, and toggle steps without keyboard focus',
  );

  const CodePadInteractionMode(this.wireValue, this.label, this.tooltip);

  /// Canonical serialized identifier.
  final String wireValue;

  /// Concise display label.
  final String label;

  /// Hover tooltip text.
  final String tooltip;

  /// Returns the opposite interaction mode.
  CodePadInteractionMode get toggled =>
      this == CodePadInteractionMode.edit
          ? CodePadInteractionMode.perform
          : CodePadInteractionMode.edit;
}

/// Optional inline visualizer display density for the Tona Code Pad.
///
/// Purely view-layer metadata so `.tona` source files remain untouched.
enum CodePadInlineVizMode {
  off('off', 'Off', 'Inline visualizers hidden'),
  compact(
    'compact',
    'Gauges',
    'Compact end-of-line meters, filter/EQ/ADSR curves, and mini step strips',
  ),
  expanded(
    'expanded',
    'Full',
    'End-of-line gauges plus interactive pattern & filter strip dock',
  );

  const CodePadInlineVizMode(this.wireValue, this.label, this.tooltip);

  /// Canonical serialized identifier stored in `UserPrefs`.
  final String wireValue;

  /// Concise display label.
  final String label;

  /// Hover tooltip text.
  final String tooltip;

  /// Advances `off -> compact -> expanded -> off`.
  CodePadInlineVizMode get next =>
      CodePadInlineVizMode.values[(index + 1) %
          CodePadInlineVizMode.values.length];

  /// Parses a serialized wire value, defaulting to [compact].
  static CodePadInlineVizMode fromWire(String? raw) {
    final norm = (raw ?? '').trim().toLowerCase();
    for (final mode in CodePadInlineVizMode.values) {
      if (mode.wireValue == norm) {
        return mode;
      }
    }
    return CodePadInlineVizMode.compact;
  }
}

/// Active compact master signal view inside the Code Pad playhead strip / dock.
enum CodePadMasterVizKind {
  oscilloscope('Scope', 'Live stereo waveform oscilloscope'),
  spectrum('FFT', 'Live frequency spectrum analyzer');

  const CodePadMasterVizKind(this.label, this.tooltip);

  /// Concise button label.
  final String label;

  /// Hover tooltip text.
  final String tooltip;

  /// Toggles between waveform oscilloscope and FFT spectrum.
  CodePadMasterVizKind get next =>
      this == CodePadMasterVizKind.oscilloscope
          ? CodePadMasterVizKind.spectrum
          : CodePadMasterVizKind.oscilloscope;
}

/// Centralized constants, JSON preference keys, and widget keys for the Tona Code Pad.
abstract final class CodePadConstants {
  /// Canonical `UserPrefs` JSON key for booting Tondaw in Code-First full-stage mode.
  static const String prefKeyStartInCodeFirstMode = 'code_first_mode';

  /// Canonical `UserPrefs` JSON key for the 60 FPS inline code playhead overlay.
  static const String prefKeyInlinePlayhead = 'editor_inline_playhead';

  /// Canonical `UserPrefs` JSON key for [CodePadInlineVizMode].
  static const String prefKeyInlineVizMode = 'editor_inline_viz_mode';

  /// Startup URL query/fragment parameter name for launching directly into Code-First mode (`?mode=code`).
  static const String queryParamMode = 'mode';

  /// Startup URL query/fragment value selecting Code-First mode.
  static const String queryModeCodeValue = 'code';

  /// Widget keys for header toggles, overlays, playhead strip, popovers, and preferences.
  static const Key playLockToggleKey = Key('editor_play_lock_toggle_button');
  static const Key inlinePlayheadToggleKey = Key(
    'editor_inline_playhead_toggle_button',
  );
  static const Key inlineVizToggleKey = Key('editor_inline_viz_toggle_button');
  static const Key codeFirstToggleKey = Key('editor_code_first_toggle_button');
  static const Key playheadStripKey = Key('code_pad_playhead_strip');
  static const Key playheadHairlineKey = Key('code_pad_playhead_hairline');
  static const Key playheadReadoutKey = Key('code_pad_playhead_beat_readout');
  static const Key masterScopeToggleKey = Key('code_pad_master_scope_toggle');
  static const Key playheadOverlayPaintKey = Key(
    'code_pad_playhead_overlay_paint',
  );
  static const Key backdropOverlayPaintKey = Key(
    'code_pad_backdrop_overlay_paint',
  );
  static const Key gutterProgressPaintKey = Key(
    'code_pad_gutter_progress_paint',
  );
  static const Key activeScrubHudKey = Key('code_pad_active_scrub_hud');
  static const Key inlineTagPopoverKey = Key('code_pad_inline_tag_popover');
  static const Key inlineVizDockKey = Key('code_pad_inline_viz_dock');
  static const Key prefCodeFirstSwitchKey = Key(
    'pref_code_pad_start_code_first',
  );
  static const Key prefInlinePlayheadSwitchKey = Key(
    'pref_code_pad_inline_playhead',
  );
  static const Key prefInlineVizDropdownKey = Key('pref_code_pad_inline_viz');

  /// Layout & gesture constants.
  static const double fullStagePlayheadStripHeight = 30.0;
  static const double splitPlayheadHairlineHeight = 4.0;
  static const double beatReadoutWidth = 54.0;
  static const double masterSparklineWidth = 84.0;
  static const double masterSparklineHeight = 20.0;
  static const double eolGaugeGapPx = 14.0;
  static const double eolGaugeRightMarginPx = 6.0;
  static const double eolMeterWidthPx = 42.0;
  static const double eolFilterWidthPx = 44.0;
  static const double eolEqWidthPx = 48.0;
  static const double eolAdsrWidthPx = 38.0;
  static const double eolDrumMinWidthPx = 44.0;
  static const double eolDrumMaxWidthPx = 96.0;
  static const double eolMelodyWidthPx = 88.0;
  static const double eolGaugeHeightPx = 14.0;
  static const double fullStageMaxVizDockHeight = 184.0;
  static const double splitMaxVizDockHeight = 122.0;
  static const double scrubDragSpanPx = 220.0;
  static const double fineScrubMultiplier = 0.1;
  static const double noteTransposePxPerSemitone = 16.0;
  static const double noteVelocityDragSpanPx = 140.0;
  static const double editModeFillBarHeightPx = 2.0;
  static const double minHitboxWidthPx = 14.0;
  static const double minHitboxHeightPx = 18.0;
  static const double performDrumSweepTouchSlopPx = 8.0;
  static const double editorTextFieldBottomPaddingPx = 24.0;
  static const double spectrumDbFloor = -90.0;
  static const int auditionPulseDurationMs = 280;
  static const double defaultBeatsPerBar = 4.0;
  static const double minMidiNote = 0.0;
  static const double maxMidiNote = 127.0;
  static const double defaultAuditionVelocity = 0.84;
  static const int defaultAuditionDurationMs = 280;
  static const double minNormalizedVelocity = 0.05;
  static const double maxNormalizedVelocity = 1.0;
  static const double defaultMinHz = 20.0;
  static const double defaultMaxHz = 20000.0;
  static const double logScaleMinPositiveBound = 0.01;
  static const double logScaleMinRatio = 10.0;
}
