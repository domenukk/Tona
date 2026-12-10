import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';

part 'code_pad_geometry_layout_part.dart';

/// Canonical FNV-1a fallback palette matching Tondaw's mud-free clip hues.
const List<Color> _kFallbackTrackPalette = <Color>[
  Color(0xFF22D3EE),
  Color(0xFFFF8A5B),
  Color(0xFFFB7185),
  Color(0xFFA78BFA),
  Color(0xFF34D399),
  Color(0xFFF472B6),
  Color(0xFF38BDF8),
  Color(0xFFF4B83A),
];

const List<String> _kCanonicalPitchNames = <String>[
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

const int _kFnvOffsetBasis32 = 0x811C9DC5;
const int _kFnvPrime32 = 0x01000193;
const int _kUint32Mask = 0xFFFFFFFF;
const double _kLightModeLuminanceThreshold = 0.34;
const double _kLightModeDarkenFactor = 0.44;
const Color _kLightModeInkTarget = Color(0xFF0F172A);
const int _kDefaultMinPatternSteps = 1;
const double _kDefaultQuarterStepWeight = 4.0;
const double _kDefaultSixteenthStepWeight = 1.0;
const double _kSixteenthsPerBeat = 4.0;
const double _kDefaultSectionMinBeats = 1.0;

/// Converts a UTF-8 [byteOffset] emitted by Rust lenses/telemetry into an exact
/// UTF-16 code-unit index inside Dart [source] via [TonaCodeMap].
int utf8ByteToUtf16Offset(String source, int byteOffset) =>
    TonaCodeMap.utf16OffsetFromUtf8Byte(source, byteOffset);

/// Adapts a saturated studio accent color for crisp legibility on light themes.
Color adaptCodePadAccent(Color raw, {required bool isLightMode}) {
  if (isLightMode && raw.computeLuminance() > _kLightModeLuminanceThreshold) {
    return Color.lerp(raw, _kLightModeInkTarget, _kLightModeDarkenFactor)!;
  }
  return raw;
}

/// Resolves a deterministic track/owner accent color from live track strips or FNV-1a hash.
Color resolveCodePadOwnerAccent(
  String ownerId,
  Map<String, Color> stripColorsById, {
  required bool isLightMode,
}) {
  final norm = ownerId.trim().toLowerCase();
  if (norm.isEmpty || norm == 'global') {
    return adaptCodePadAccent(
      AppConstants.accentAmber,
      isLightMode: isLightMode,
    );
  }
  final direct = stripColorsById[norm];
  if (direct != null) {
    return adaptCodePadAccent(direct, isLightMode: isLightMode);
  }
  int hash = _kFnvOffsetBasis32;
  for (int i = 0; i < norm.length; i++) {
    hash ^= norm.codeUnitAt(i);
    hash = (hash * _kFnvPrime32) & _kUint32Mask;
  }
  final picked = _kFallbackTrackPalette[hash % _kFallbackTrackPalette.length];
  return adaptCodePadAccent(picked, isLightMode: isLightMode);
}

/// Returns `true` when [lens] should scrub logarithmically (frequency, ms envelopes, filter Q).
bool isLogarithmicInCodeLens(InCodeValueLens lens) {
  final safeMax = lens.maxVal > lens.minVal ? lens.maxVal : lens.minVal + 1.0;
  if (lens.minVal < CodePadConstants.logScaleMinPositiveBound ||
      safeMax / lens.minVal < CodePadConstants.logScaleMinRatio) {
    return false;
  }
  final unit = TonaUnit.parse(lens.unit);
  if (unit.isFrequency || unit == TonaUnit.ms) {
    return true;
  }
  final p = lens.paramName.toLowerCase();
  return p.contains('cutoff') ||
      p.contains('freq') ||
      p == 'q' ||
      p.endsWith('_q') ||
      p == 'attack' ||
      p == 'decay' ||
      p == 'release';
}

/// Converts a `khz` literal (`e.g. 2.0`) into Hz (`2000.0`) when [lens] bounds are in Hz,
/// matching `TonaStudioController.scrubInCodeValue`'s `isKhzPassedAsHz` contract 1:1.
double effectiveInCodeLensValue(InCodeValueLens lens, double value) {
  if (TonaUnit.parse(lens.unit) == TonaUnit.khz &&
      lens.maxVal > TonaUnit.hzMinMaxBoundForKhzHeuristic &&
      value < TonaUnit.hzMinMaxBoundForKhzHeuristic) {
    return value * TonaUnit.khzToHzScale;
  }
  return value;
}

/// Formats a quarter-note transport [beat] as `BB.P.S` respecting [timeSignature] (e.g. `4/4`, `3/4`, `7/8`).
String formatCodePadBarBeat(double beat, String timeSignature) {
  final raw = timeSignature.trim();
  final slash = raw.indexOf('/');
  final int numVal =
      slash > 0 ? (int.tryParse(raw.substring(0, slash).trim()) ?? 4) : 4;
  final int denVal =
      slash > 0 ? (int.tryParse(raw.substring(slash + 1).trim()) ?? 4) : 4;
  final safeNum = numVal > 0 ? numVal : 4;
  final safeDen = denVal > 0 ? denVal : 4;
  final double pulseBeats = 4.0 / safeDen;
  final double barBeats = safeNum * pulseBeats;
  final safeBeat = beat.isFinite && beat >= 0.0 ? beat : 0.0;
  final int bar = (safeBeat / barBeats).floor() + 1;
  final double withinBar = safeBeat - (bar - 1) * barBeats;
  final int pulse = ((withinBar / pulseBeats).floor() + 1).clamp(1, safeNum);
  final double withinPulse = withinBar - (pulse - 1) * pulseBeats;
  final int subsPerPulse = safeDen >= 8 ? 2 : 4;
  final int sub = (((withinPulse / pulseBeats) * subsPerPulse).floor() + 1)
      .clamp(1, subsPerPulse);
  return '${bar.toString().padLeft(2, '0')}.$pulse.$sub';
}

/// Normalizes a physical parameter [value] into `[0.0, 1.0]` using [lens] bounds and curve.
double normalizeInCodeValue(InCodeValueLens lens, double value) {
  final safeMax = lens.maxVal > lens.minVal ? lens.maxVal : lens.minVal + 1.0;
  final clamped = effectiveInCodeLensValue(
    lens,
    value,
  ).clamp(lens.minVal, safeMax);
  if (isLogarithmicInCodeLens(lens)) {
    final logSpan = math.log(safeMax / lens.minVal);
    if (logSpan <= 1e-9) return 0.0;
    return (math.log(clamped / lens.minVal) / logSpan).clamp(0.0, 1.0);
  }
  return ((clamped - lens.minVal) / (safeMax - lens.minVal)).clamp(0.0, 1.0);
}

/// Denormalizes `[0.0, 1.0]` back into physical units for [lens].
double denormalizeInCodeValue(InCodeValueLens lens, double norm) {
  final safeMax = lens.maxVal > lens.minVal ? lens.maxVal : lens.minVal + 1.0;
  final clampedNorm = norm.clamp(0.0, 1.0);
  if (isLogarithmicInCodeLens(lens)) {
    return (lens.minVal * math.pow(safeMax / lens.minVal, clampedNorm))
        .toDouble()
        .clamp(lens.minVal, safeMax);
  }
  return (lens.minVal + clampedNorm * (safeMax - lens.minVal)).clamp(
    lens.minVal,
    safeMax,
  );
}

/// Computes the next numeric parameter value after dragging [deltaPx] logical pixels.
double scrubLensValueForDelta({
  required InCodeValueLens lens,
  required double currentValue,
  required double deltaPx,
  required bool finePrecision,
}) {
  final scale = finePrecision ? CodePadConstants.fineScrubMultiplier : 1.0;
  final curNorm = normalizeInCodeValue(lens, currentValue);
  final nextNorm = (curNorm +
          (deltaPx * scale) / CodePadConstants.scrubDragSpanPx)
      .clamp(0.0, 1.0);
  final raw = denormalizeInCodeValue(lens, nextNorm);
  if (!isLogarithmicInCodeLens(lens) && lens.stepVal >= 1.0) {
    final snapped = (raw / lens.stepVal).roundToDouble() * lens.stepVal;
    final safeMax = lens.maxVal > lens.minVal ? lens.maxVal : lens.minVal + 1.0;
    return snapped.clamp(lens.minVal, safeMax);
  }
  return raw;
}

/// Cycles a drum step cell cleanly on single tap (`off -> hit -> accent -> ghost -> off`).
DrumStepState nextDrumStepState(DrumStepState current) => switch (current) {
  DrumStepState.off => DrumStepState.hit,
  DrumStepState.hit => DrumStepState.accent,
  DrumStepState.accent => DrumStepState.ghost,
  DrumStepState.ghost => DrumStepState.off,
  DrumStepState.roll2 => DrumStepState.off,
  DrumStepState.roll4 => DrumStepState.off,
};

/// Formats a MIDI note index (`0..127`) after transposing by [semitoneDelta].
String transposeMidiToNoteName(int midiPitch, int semitoneDelta) {
  final clamped = (midiPitch + semitoneDelta).clamp(
    CodePadConstants.minMidiNote.toInt(),
    CodePadConstants.maxMidiNote.toInt(),
  );
  final name = _kCanonicalPitchNames[clamped % _kCanonicalPitchNames.length];
  final octave = (clamped ~/ _kCanonicalPitchNames.length) - 1;
  return '$name$octave';
}

/// Exact content-space glyph box for a single step token inside a `[ ... ]` pattern.
@immutable
final class CodePadStepGlyphRect {
  const CodePadStepGlyphRect({
    required this.stepIndex,
    required this.utf16Start,
    required this.utf16End,
    required this.rect,
    required this.startBeatInPattern,
    required this.durationBeats,
  });

  final int stepIndex;
  final int utf16Start;
  final int utf16End;
  final Rect rect;
  final double startBeatInPattern;
  final double durationBeats;
}

/// Exact glyph-indexed span entry used to map telemetry `active_source_spans` without retaining native paragraphs.
@immutable
final class CodePadIndexedSpanRect {
  const CodePadIndexedSpanRect({
    required this.utf16Start,
    required this.utf16End,
    required this.rect,
    required this.accentColor,
  });

  final int utf16Start;
  final int utf16End;
  final Rect rect;
  final Color accentColor;
}

/// Exact 1-based logical line span for a `#section` block and its timing window.
@immutable
final class CodePadSectionRange {
  const CodePadSectionRange({
    required this.cleanName,
    required this.startLine,
    required this.endLine,
    required this.startBeat,
    required this.durationBeats,
    required this.topY,
    required this.bottomY,
  });

  final String cleanName;
  final int startLine;
  final int endLine;
  final double startBeat;
  final double durationBeats;
  final double topY;
  final double bottomY;
}

/// Resolved playback timing frame used by 60 FPS overlay painters and strips.
@immutable
final class CodePadActiveBeatContext {
  const CodePadActiveBeatContext({
    required this.isPlaying,
    required this.songBeat,
    required this.wrappedBeat,
    required this.totalSongBeats,
    required this.activeSection,
    required this.sectionLocalBeat,
    required this.sectionProgress,
  });

  final bool isPlaying;
  final double songBeat;
  final double wrappedBeat;
  final double totalSongBeats;
  final CodePadSectionRange? activeSection;
  final double sectionLocalBeat;
  final double sectionProgress;
}

/// Resolves current song beat, active section, and normalized section progress (`0..1`).
CodePadActiveBeatContext resolveCodePadActiveBeatContext({
  required List<CodePadSectionRange> sections,
  required RuntimeTelemetryFrame telemetry,
  required bool controllerIsPlaying,
  required double controllerBeat,
}) {
  final isPlaying = controllerIsPlaying || telemetry.isRunning;
  final rawBeat =
      (isPlaying && telemetry.currentBeat > 0.0)
          ? telemetry.currentBeat
          : (telemetry.currentBeat > 0.0
              ? telemetry.currentBeat
              : controllerBeat);
  final safeBeat = rawBeat.isFinite && rawBeat >= 0.0 ? rawBeat : 0.0;

  double totalBeats = 0.0;
  for (final sec in sections) {
    final end = sec.startBeat + sec.durationBeats;
    if (end > totalBeats) totalBeats = end;
  }
  if (totalBeats <= 0.0) {
    totalBeats =
        telemetry.loopLengthBeats.isFinite && telemetry.loopLengthBeats > 0.0
            ? telemetry.loopLengthBeats
            : CodePadConstants.defaultBeatsPerBar;
  }
  final wrapped = totalBeats > 0.0 ? (safeBeat % totalBeats) : safeBeat;

  final rawSecName =
      (telemetry.activeSection ?? '')
          .trim()
          .replaceFirst('#', '')
          .toLowerCase();
  CodePadSectionRange? matched;
  if (rawSecName.isNotEmpty) {
    for (final sec in sections) {
      if (sec.cleanName.toLowerCase() == rawSecName) {
        matched = sec;
        break;
      }
    }
  }
  if (matched == null && sections.isNotEmpty) {
    for (final sec in sections) {
      final dur = math.max(_kDefaultSectionMinBeats, sec.durationBeats);
      if (wrapped >= sec.startBeat && wrapped < sec.startBeat + dur) {
        matched = sec;
        break;
      }
    }
    matched ??= sections.first;
  }

  final double secDur =
      matched != null
          ? math.max(_kDefaultSectionMinBeats, matched.durationBeats)
          : totalBeats;
  final double rawLocal =
      matched != null ? (wrapped - matched.startBeat) : wrapped;
  final double localBeat = ((rawLocal % secDur) + secDur) % secDur;
  final double progress = (localBeat / secDur).clamp(0.0, 1.0);

  return CodePadActiveBeatContext(
    isPlaying: isPlaying,
    songBeat: safeBeat,
    wrappedBeat: wrapped,
    totalSongBeats: totalBeats,
    activeSection: matched,
    sectionLocalBeat: localBeat,
    sectionProgress: progress,
  );
}

/// Interactive code token rendered directly over its exact glyph bounds.
@immutable
sealed class CodePadInteractiveToken {
  const CodePadInteractiveToken({
    required this.tokenKey,
    required this.utf16Start,
    required this.utf16End,
    required this.contentRect,
    required this.accentColor,
    required this.specificityRank,
  });

  final String tokenKey;
  final int utf16Start;
  final int utf16End;
  final Rect contentRect;
  final Color accentColor;

  /// Higher specificity tokens stack above broader spans (e.g. param lock number over step).
  final int specificityRank;

  int get spanLength => math.max(1, utf16End - utf16Start);
}

/// Scrubbable numeric/unit literal (`420hz`, `0.75`, `-6db`, `124`).
@immutable
final class CodePadNumericToken extends CodePadInteractiveToken {
  const CodePadNumericToken({
    required super.tokenKey,
    required super.utf16Start,
    required super.utf16End,
    required super.contentRect,
    required super.accentColor,
    required this.lens,
  }) : super(specificityRank: 3);

  final InCodeValueLens lens;
}

/// Tappable `#tag` enum literal (`#saw`, `#minor`, `#kick`).
@immutable
final class CodePadTagToken extends CodePadInteractiveToken {
  const CodePadTagToken({
    required super.tokenKey,
    required super.utf16Start,
    required super.utf16End,
    required super.contentRect,
    required super.accentColor,
    required this.lens,
  }) : super(specificityRank: 3);

  final InCodeValueLens lens;
}

/// Auditionable and (when inside a sequence) vertically transposable note/chord token.
@immutable
final class CodePadNoteToken extends CodePadInteractiveToken {
  const CodePadNoteToken({
    required super.tokenKey,
    required super.utf16Start,
    required super.utf16End,
    required super.contentRect,
    required super.accentColor,
    required this.noteLabel,
    required this.trackId,
    required this.pitches,
    required this.isRest,
    required this.velocity,
    this.valueLens,
    this.sequence,
    this.stepIndex,
    this.step,
  }) : super(specificityRank: valueLens != null ? 3 : 2);

  final String noteLabel;
  final String trackId;
  final List<PianoRollPitch> pitches;
  final bool isRest;
  final double velocity;
  final InCodeValueLens? valueLens;
  final MelodicSequenceLens? sequence;
  final int? stepIndex;
  final PianoRollStep? step;
}

/// Tappable / drag-paintable drum pattern step token (`X`, `x`, `o`, `_`).
@immutable
final class CodePadDrumStepToken extends CodePadInteractiveToken {
  const CodePadDrumStepToken({
    required super.tokenKey,
    required super.utf16Start,
    required super.utf16End,
    required super.contentRect,
    required super.accentColor,
    required this.pattern,
    required this.stepIndex,
    required this.cell,
  }) : super(specificityRank: 2);

  final DrumPatternLens pattern;
  final int stepIndex;
  final DrumStepCell cell;
}

/// Tappable `#section` header token that seeks transport to the section start beat.
@immutable
final class CodePadSectionHeaderToken extends CodePadInteractiveToken {
  const CodePadSectionHeaderToken({
    required super.tokenKey,
    required super.utf16Start,
    required super.utf16End,
    required super.contentRect,
    required super.accentColor,
    required this.sectionName,
    required this.startBeat,
  }) : super(specificityRank: 1);

  final String sectionName;
  final double startBeat;
}

/// Measured geometry of a `[ ... ]` bracket pattern for smooth 60 FPS playhead sweeping.
@immutable
final class CodePadPatternSpanRect {
  const CodePadPatternSpanRect({
    required this.trackId,
    required this.sectionName,
    required this.bracketRects,
    required this.stepRects,
    required this.totalBeats,
    required this.accentColor,
    required this.isDrum,
  });

  final String trackId;
  final String sectionName;
  final List<Rect> bracketRects;
  final List<CodePadStepGlyphRect> stepRects;
  final double totalBeats;
  final Color accentColor;
  final bool isDrum;
}

/// Compact end-of-line inline visualizer anchor derived strictly from Rust `TonaDocumentLens`.
@immutable
sealed class CodePadLineGauge {
  const CodePadLineGauge({
    required this.vizId,
    required this.logicalLineIndex,
    required this.lineTopY,
    required this.lineHeight,
    required this.textRightX,
    required this.width,
    required this.trackId,
    required this.accentColor,
    required this.tooltip,
    required this.isExpandable,
  });

  final String vizId;
  final int logicalLineIndex;
  final double lineTopY;
  final double lineHeight;
  final double textRightX;
  final double width;
  final String trackId;
  final Color accentColor;
  final String tooltip;
  final bool isExpandable;

  /// Globally unique suffix for widget keys inside the EOL overlay stack.
  String get widgetKeyId => vizId;
}

/// Live stereo peak meter beside a track declaration line.
@immutable
final class CodePadTrackMeterGauge extends CodePadLineGauge {
  const CodePadTrackMeterGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
  }) : super(width: CodePadConstants.eolMeterWidthPx, isExpandable: true);

  @override
  String get widgetKeyId => 'meter_${trackId}_$logicalLineIndex';
}

/// Compact Bode frequency-response preview beside a filter line.
@immutable
final class CodePadFilterCurveGauge extends CodePadLineGauge {
  const CodePadFilterCurveGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
    required this.filterLens,
  }) : super(width: CodePadConstants.eolFilterWidthPx, isExpandable: true);

  final TrackFilterLens filterLens;
}

/// Compact 4-band EQ response sparkline beside an `.eq(...)` line.
@immutable
final class CodePadEqCurveGauge extends CodePadLineGauge {
  const CodePadEqCurveGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
    required this.eqLens,
  }) : super(width: CodePadConstants.eolEqWidthPx, isExpandable: false);

  final TrackEqLens eqLens;
}

/// Compact ADSR envelope sparkline beside an envelope line.
@immutable
final class CodePadAdsrCurveGauge extends CodePadLineGauge {
  const CodePadAdsrCurveGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
    required this.adsrLens,
  }) : super(width: CodePadConstants.eolAdsrWidthPx, isExpandable: false);

  final TrackAdsrLens adsrLens;
}

/// Compact mini step bar beside a drum pattern line (click to expand full interactive strip).
@immutable
final class CodePadDrumMiniStripGauge extends CodePadLineGauge {
  const CodePadDrumMiniStripGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.width,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
    required this.pattern,
  }) : super(isExpandable: true);

  final DrumPatternLens pattern;
}

/// Compact mini piano-roll sparkline beside a melodic sequence line (click to expand).
@immutable
final class CodePadMelodyMiniRollGauge extends CodePadLineGauge {
  const CodePadMelodyMiniRollGauge({
    required super.vizId,
    required super.logicalLineIndex,
    required super.lineTopY,
    required super.lineHeight,
    required super.textRightX,
    required super.trackId,
    required super.accentColor,
    required super.tooltip,
    required this.sequence,
  }) : super(width: CodePadConstants.eolMelodyWidthPx, isExpandable: true);

  final MelodicSequenceLens sequence;
}

/// Immutable cached layout snapshot mapping Rust AST spans to exact `TextPainter` glyph rects.
@immutable
final class CodePadGeometrySnapshot {
  const CodePadGeometrySnapshot({
    required this.source,
    required this.singleRowHeight,
    required this.monoCharWidth,
    required this.lineStartUtf16,
    required this.lineTopYs,
    required this.lineHeights,
    required this.tokens,
    required this.patterns,
    required this.sections,
    required this.gauges,
    required this.indexedSpans,
  });

  static const CodePadGeometrySnapshot empty = CodePadGeometrySnapshot(
    source: '',
    singleRowHeight: 18.0,
    monoCharWidth: 8.1,
    lineStartUtf16: <int>[0],
    lineTopYs: <double>[0.0],
    lineHeights: <double>[18.0],
    tokens: <CodePadInteractiveToken>[],
    patterns: <CodePadPatternSpanRect>[],
    sections: <CodePadSectionRange>[],
    gauges: <CodePadLineGauge>[],
    indexedSpans: <CodePadIndexedSpanRect>[],
  );

  final String source;
  final double singleRowHeight;
  final double monoCharWidth;
  final List<int> lineStartUtf16;
  final List<double> lineTopYs;
  final List<double> lineHeights;
  final List<CodePadInteractiveToken> tokens;
  final List<CodePadPatternSpanRect> patterns;
  final List<CodePadSectionRange> sections;
  final List<CodePadLineGauge> gauges;
  final List<CodePadIndexedSpanRect> indexedSpans;

  /// Resolves a Rust UTF-8 byte span `(startByte, endByte)` to a content-space glyph [Rect].
  CodePadIndexedSpanRect? resolveActiveSourceSpan(
    int startByte,
    int endByte,
    Color fallbackAccent,
  ) {
    if (source.isEmpty || endByte <= startByte) return null;
    final uStart = utf8ByteToUtf16Offset(source, startByte);
    final uEnd = utf8ByteToUtf16Offset(source, endByte);
    if (uEnd <= uStart || uStart >= source.length) return null;

    CodePadIndexedSpanRect? best;
    int bestDiff = 1 << 30;
    for (final entry in indexedSpans) {
      if (entry.utf16Start <= uEnd && uStart <= entry.utf16End) {
        final diff =
            (entry.utf16Start - uStart).abs() + (entry.utf16End - uEnd).abs();
        if (diff == 0) return entry;
        if (diff < bestDiff) {
          bestDiff = diff;
          best = entry;
        }
      }
    }
    if (best != null && bestDiff <= 4) return best;

    int lo = 0;
    int hi = lineStartUtf16.length - 1;
    while (lo < hi) {
      final mid = (lo + hi + 1) >> 1;
      if (lineStartUtf16[mid] <= uStart) {
        lo = mid;
      } else {
        hi = mid - 1;
      }
    }
    final col = math.max(0, uStart - lineStartUtf16[lo]);
    final charLen = math.max(1, uEnd - uStart);
    final top = lo < lineTopYs.length ? lineTopYs[lo] : lo * singleRowHeight;
    return CodePadIndexedSpanRect(
      utf16Start: uStart,
      utf16End: uEnd,
      rect: Rect.fromLTWH(
        col * monoCharWidth,
        top,
        charLen * monoCharWidth,
        singleRowHeight,
      ),
      accentColor: fallbackAccent,
    );
  }

  /// Finds the narrowest highest-priority interactive token containing [contentPos].
  CodePadInteractiveToken? hitTestToken(Offset contentPos) {
    CodePadInteractiveToken? best;
    for (final tok in tokens) {
      if (!tok.contentRect.inflate(2.0).contains(contentPos)) continue;
      if (best == null ||
          tok.specificityRank > best.specificityRank ||
          (tok.specificityRank == best.specificityRank &&
              tok.spanLength < best.spanLength)) {
        best = tok;
      }
    }
    return best;
  }
}
