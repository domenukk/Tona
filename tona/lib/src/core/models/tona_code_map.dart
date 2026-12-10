import 'dart:convert' show utf8;
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show immutable;

import 'studio_models.dart';

/// Semantic target class resolved at a code cursor offset, piano-roll/drum step,
/// or playback beat via [TonaCodeMap].
enum TonaCodeTargetKind {
  melodicStep,
  melodicSequence,
  drumStep,
  drumPattern,
  effectHop,
  instrumentDeclaration,
  sampleChop,
  sectionHeader,
  sectionBody,
  none,
}

/// Measured UTF-16 token range inside a `[...]` bracket pattern expression.
@immutable
final class BracketStepTokenRange {
  const BracketStepTokenRange({
    required this.utf16Start,
    required this.utf16End,
    required this.isTie,
  });

  final int utf16Start;
  final int utf16End;
  final bool isTie;
}

/// Immutable bidirectional anchor linking a `.tona` source location (both exact
/// Dart UTF-16 code-unit offsets and Rust UTF-8 byte offsets) to its track,
/// section, effect hop, piano-roll/drum step, and arrangement timeline beat.
@immutable
final class TonaCodeSelectionAnchor {
  const TonaCodeSelectionAnchor({
    required this.kind,
    required this.line,
    required this.column,
    required this.utf16Start,
    required this.utf16End,
    required this.utf8Start,
    required this.utf8End,
    this.trackId,
    this.sectionName,
    this.effectId,
    this.effectModuleType,
    this.sequenceIndex,
    this.drumPatternIndex,
    this.sampleChopIndex,
    this.stepIndex,
    this.beatInSong,
    this.stepDurationBeats,
  });

  final TonaCodeTargetKind kind;
  final int line;
  final int column;
  final int utf16Start;
  final int utf16End;
  final int utf8Start;
  final int utf8End;
  final String? trackId;
  final String? sectionName;
  final String? effectId;
  final String? effectModuleType;
  final int? sequenceIndex;
  final int? drumPatternIndex;
  final int? sampleChopIndex;
  final int? stepIndex;
  final double? beatInSong;
  final double? stepDurationBeats;

  bool get isMapped => kind != TonaCodeTargetKind.none;

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) return true;
    return other is TonaCodeSelectionAnchor &&
        other.kind == kind &&
        other.line == line &&
        other.column == column &&
        other.utf16Start == utf16Start &&
        other.utf16End == utf16End &&
        other.utf8Start == utf8Start &&
        other.utf8End == utf8End &&
        other.trackId == trackId &&
        other.sectionName == sectionName &&
        other.effectId == effectId &&
        other.effectModuleType == effectModuleType &&
        other.sequenceIndex == sequenceIndex &&
        other.drumPatternIndex == drumPatternIndex &&
        other.sampleChopIndex == sampleChopIndex &&
        other.stepIndex == stepIndex &&
        other.beatInSong == beatInSong &&
        other.stepDurationBeats == stepDurationBeats;
  }

  @override
  int get hashCode => Object.hash(
    kind,
    line,
    column,
    utf16Start,
    utf16End,
    utf8Start,
    utf8End,
    trackId,
    sectionName,
    effectId,
    effectModuleType,
    sequenceIndex,
    drumPatternIndex,
    sampleChopIndex,
    stepIndex,
    beatInSong,
    stepDurationBeats,
  );
}

/// Single source of truth for bidirectional mapping between `.tona` source code
/// (UTF-16 editor offsets & Rust UTF-8 byte spans) and Tondaw UI targets
/// (instruments, effect hops, piano roll steps, drum steps, sections, and playhead beats).
abstract final class TonaCodeMap {
  static const int _kLeadSurrogateMin = 0xD800;
  static const int _kLeadSurrogateMax = 0xDBFF;
  static const int _kTrailSurrogateMin = 0xDC00;
  static const int _kTrailSurrogateMax = 0xDFFF;
  static const int _kMinPatternSteps = 1;
  static const double _kQuarterStepBeats = 1.0;
  static const double _kSixteenthStepBeats = 0.25;
  static const double _kMinMelodicStepBeats = 0.0625;
  static const double _kBeatEpsilon = 1e-6;
  static const String _kGlobalSectionName = 'global';

  static bool _isLeadSurrogate(int cu) =>
      cu >= _kLeadSurrogateMin && cu <= _kLeadSurrogateMax;

  static bool _isTrailSurrogate(int cu) =>
      cu >= _kTrailSurrogateMin && cu <= _kTrailSurrogateMax;

  static bool _isIdentChar(int cu) =>
      (cu >= 0x30 && cu <= 0x39) ||
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      cu == 0x5F;

  static bool _isBracketDelim(int cu) =>
      cu == 0x20 ||
      cu == 0x09 ||
      cu == 0x0D ||
      cu == 0x0A ||
      cu == 0x2C ||
      cu == 0x7C ||
      cu == 0x5B ||
      cu == 0x5D;

  /// Converts a Flutter UTF-16 code-unit index in [text] into the exact UTF-8 byte
  /// offset expected by Rust lenses, without splitting a surrogate pair.
  static int utf8ByteOffsetOf(String text, int utf16Offset) {
    var safeOffset = utf16Offset.clamp(0, text.length);
    if (safeOffset > 0 &&
        safeOffset < text.length &&
        _isLeadSurrogate(text.codeUnitAt(safeOffset - 1))) {
      safeOffset--;
    }
    return utf8.encode(text.substring(0, safeOffset)).length;
  }

  /// Converts a Rust UTF-8 byte offset in [text] into a safe Flutter UTF-16
  /// code-unit offset without splitting a UTF-16 surrogate pair.
  static int utf16OffsetFromUtf8Byte(String text, int byteOffset) {
    if (byteOffset <= 0 || text.isEmpty) return 0;
    int utf8Count = 0;
    int u16 = 0;
    final len = text.length;
    while (u16 < len && utf8Count < byteOffset) {
      final cu = text.codeUnitAt(u16);
      if (cu <= 0x7F) {
        utf8Count += 1;
        u16 += 1;
      } else if (cu <= 0x7FF) {
        if (utf8Count + 2 > byteOffset) break;
        utf8Count += 2;
        u16 += 1;
      } else if (_isLeadSurrogate(cu) &&
          u16 + 1 < len &&
          _isTrailSurrogate(text.codeUnitAt(u16 + 1))) {
        if (utf8Count + 4 > byteOffset) break;
        utf8Count += 4;
        u16 += 2;
      } else {
        if (utf8Count + 3 > byteOffset) break;
        utf8Count += 3;
        u16 += 1;
      }
    }
    return u16.clamp(0, len);
  }

  /// Computes 1-based `(line, column)` at UTF-16 [utf16Offset] in [source].
  static ({int line, int column}) lineAndColumnAtUtf16(
    String source,
    int utf16Offset,
  ) {
    final safe = utf16Offset.clamp(0, source.length);
    int line = 1;
    int col = 1;
    for (int i = 0; i < safe; i++) {
      if (source.codeUnitAt(i) == 0x0A) {
        line++;
        col = 1;
      } else {
        col++;
      }
    }
    return (line: line, column: col);
  }

  /// Returns the UTF-16 code-unit start offset of 1-based [targetLine].
  static int lineStartUtf16Offset(String source, int targetLine) {
    if (targetLine <= 1 || source.isEmpty) return 0;
    int currentLine = 1;
    for (int i = 0; i < source.length; i++) {
      if (source.codeUnitAt(i) == 0x0A && ++currentLine == targetLine) {
        return (i + 1).clamp(0, source.length);
      }
    }
    return source.length;
  }

  /// Finds the matching `]` for an opening `[` at [openIdx], skipping strings and `//` comments.
  static int? findCloseBracket(String source, int openIdx, int limitIdx) {
    final end = math.min(limitIdx, source.length);
    if (openIdx < 0 || openIdx >= end || source.codeUnitAt(openIdx) != 0x5B) {
      return null;
    }
    int depth = 0;
    bool inStr = false;
    for (int i = openIdx; i < end; i++) {
      final cu = source.codeUnitAt(i);
      if (inStr) {
        if (cu == 0x22 && (i == 0 || source.codeUnitAt(i - 1) != 0x5C)) {
          inStr = false;
        }
        continue;
      }
      if (cu == 0x2F && i + 1 < end && source.codeUnitAt(i + 1) == 0x2F) {
        while (i < end && source.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (cu == 0x22) {
        inStr = true;
        continue;
      }
      if (cu == 0x5B) {
        depth++;
      } else if (cu == 0x5D) {
        depth--;
        if (depth == 0) return i;
      }
    }
    return null;
  }

  /// Scans top-level token spans inside `[openIdx .. closeIdx]` for melodic and drum patterns.
  static List<BracketStepTokenRange> scanBracketStepRanges(
    String source,
    int openIdx,
    int closeIdx,
  ) {
    final out = <BracketStepTokenRange>[];
    int i = openIdx + 1;
    while (i < closeIdx) {
      final cu = source.codeUnitAt(i);
      if (cu == 0x20 ||
          cu == 0x09 ||
          cu == 0x0D ||
          cu == 0x0A ||
          cu == 0x2C ||
          cu == 0x7C) {
        i++;
        continue;
      }
      if (cu == 0x2F && i + 1 < closeIdx && source.codeUnitAt(i + 1) == 0x2F) {
        while (i < closeIdx && source.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (cu == 0x5B) {
        final subClose = findCloseBracket(source, i, closeIdx);
        if (subClose != null) {
          int tail = subClose + 1;
          while (tail < closeIdx && !_isBracketDelim(source.codeUnitAt(tail))) {
            tail++;
          }
          out.add(
            BracketStepTokenRange(utf16Start: i, utf16End: tail, isTie: false),
          );
          i = tail;
          continue;
        }
      }
      final tokStart = i;
      int parenDepth = 0;
      int angleDepth = 0;
      while (i < closeIdx) {
        final c = source.codeUnitAt(i);
        if (parenDepth == 0 && angleDepth == 0) {
          if (_isBracketDelim(c) ||
              (c == 0x2F &&
                  i + 1 < closeIdx &&
                  source.codeUnitAt(i + 1) == 0x2F)) {
            break;
          }
        }
        if (c == 0x28) {
          parenDepth++;
        } else if (c == 0x29 && parenDepth > 0) {
          parenDepth--;
        } else if (c == 0x3C) {
          angleDepth++;
        } else if (c == 0x3E && angleDepth > 0) {
          angleDepth--;
        }
        i++;
      }
      if (i > tokStart) {
        final slice = source.substring(tokStart, i);
        final isTie = slice == '~' || slice.startsWith('~*');
        out.add(
          BracketStepTokenRange(
            utf16Start: tokStart,
            utf16End: i,
            isTie: isTie,
          ),
        );
      } else {
        i++;
      }
    }
    return out;
  }

  static String _normalizeSectionName(String raw) {
    final trimmed = raw.trim();
    final stripped = trimmed.startsWith('#') ? trimmed.substring(1) : trimmed;
    return stripped.toLowerCase();
  }

  static SectionLens? _findSectionByName(
    List<SectionLens> sections,
    String rawSectionName,
  ) {
    final norm = _normalizeSectionName(rawSectionName);
    if (norm.isEmpty || norm == _kGlobalSectionName) return null;
    for (final sec in sections) {
      if (_normalizeSectionName(sec.name) == norm) {
        return sec;
      }
    }
    return null;
  }

  static SectionLens? _findEnclosingSection(
    List<SectionLens> sections,
    int utf8Offset,
    int line,
  ) {
    for (final sec in sections) {
      final span = sec.statementSpan;
      if (span.endByte > span.startByte &&
          utf8Offset >= span.startByte &&
          utf8Offset <= span.endByte) {
        return sec;
      }
      if (span.line >= 1 && span.line == line) {
        return sec;
      }
    }
    return null;
  }

  static bool _matchesByteSpan(SourceByteSpan span, int utf8Offset, int line) {
    if (span.endByte > span.startByte &&
        utf8Offset >= span.startByte &&
        utf8Offset <= span.endByte) {
      return true;
    }
    return span.line >= 1 && span.line == line;
  }

  static bool _lineDeclaresTrackIdent(String trimmedLine, String trackId) {
    if (trackId.isEmpty || !trimmedLine.startsWith(trackId)) return false;
    final rest = trimmedLine.substring(trackId.length);
    if (rest.isNotEmpty && _isIdentChar(rest.codeUnitAt(0))) return false;
    final trimmedRest = rest.trimLeft();
    return trimmedRest.startsWith('=') && !trimmedRest.startsWith('==');
  }

  static ({int openIdx, int closeIdx})? _bracketBoundsForMelodic(
    String source,
    MelodicSequenceLens seq,
  ) {
    final arrStart = utf16OffsetFromUtf8Byte(source, seq.arraySpan.startByte);
    final openIdx =
        (arrStart < source.length && source.codeUnitAt(arrStart) == 0x5B)
            ? arrStart
            : source.indexOf('[', arrStart);
    if (openIdx < 0 || openIdx >= source.length) return null;
    final closeIdx = findCloseBracket(source, openIdx, source.length);
    if (closeIdx == null || closeIdx <= openIdx + 1) return null;
    return (openIdx: openIdx, closeIdx: closeIdx);
  }

  static ({int openIdx, int closeIdx})? _bracketBoundsForDrum(
    String source,
    DrumPatternLens pat,
  ) {
    final callStart = utf16OffsetFromUtf8Byte(source, pat.callSpan.startByte);
    final lineEndRaw = source.indexOf('\n', callStart);
    final lineEnd = lineEndRaw < 0 ? source.length : lineEndRaw;
    final searchLimit = math
        .max(lineEnd, utf16OffsetFromUtf8Byte(source, pat.callSpan.endByte))
        .clamp(callStart, source.length);
    final openIdx = source.indexOf('[', callStart);
    if (openIdx < 0 || openIdx >= searchLimit) return null;
    final closeIdx = findCloseBracket(source, openIdx, source.length);
    if (closeIdx == null || closeIdx <= openIdx + 1) return null;
    return (openIdx: openIdx, closeIdx: closeIdx);
  }

  static double _drumStepDurationBeats(DrumPatternLens pat) {
    final stepCount = math.max(_kMinPatternSteps, pat.steps.length);
    return (stepCount == 4 || stepCount == 8)
        ? _kQuarterStepBeats
        : _kSixteenthStepBeats;
  }

  static TonaCodeSelectionAnchor _anchorFromUtf16Range({
    required String source,
    required TonaCodeTargetKind kind,
    required int utf16Start,
    required int utf16End,
    String? trackId,
    String? sectionName,
    String? effectId,
    String? effectModuleType,
    int? sequenceIndex,
    int? drumPatternIndex,
    int? sampleChopIndex,
    int? stepIndex,
    double? beatInSong,
    double? stepDurationBeats,
  }) {
    final safeStart = utf16Start.clamp(0, source.length);
    final safeEnd = utf16End.clamp(safeStart, source.length);
    final lc = lineAndColumnAtUtf16(source, safeStart);
    return TonaCodeSelectionAnchor(
      kind: kind,
      line: lc.line,
      column: lc.column,
      utf16Start: safeStart,
      utf16End: safeEnd,
      utf8Start: utf8ByteOffsetOf(source, safeStart),
      utf8End: utf8ByteOffsetOf(source, safeEnd),
      trackId: trackId,
      sectionName: sectionName,
      effectId: effectId,
      effectModuleType: effectModuleType,
      sequenceIndex: sequenceIndex,
      drumPatternIndex: drumPatternIndex,
      sampleChopIndex: sampleChopIndex,
      stepIndex: stepIndex,
      beatInSong: beatInSong,
      stepDurationBeats: stepDurationBeats,
    );
  }

  /// Resolves the most specific semantic DAW target at Dart UTF-16 [utf16Offset].
  static TonaCodeSelectionAnchor resolveAtUtf16Offset({
    required String source,
    required TonaDocumentLens lens,
    required int utf16Offset,
    List<SampleChopLens> sampleChops = const <SampleChopLens>[],
  }) {
    final safeU16 = utf16Offset.clamp(0, source.length);
    final utf8Offset = utf8ByteOffsetOf(source, safeU16);
    final lc = lineAndColumnAtUtf16(source, safeU16);
    final enclosingSec = _findEnclosingSection(
      lens.sections,
      utf8Offset,
      lc.line,
    );
    final enclosingSecName = enclosingSec?.name.replaceFirst('#', '').trim();

    // 1. Melodic sequence & exact step token under cursor.
    for (int i = 0; i < lens.melodicSequences.length; i++) {
      final seq = lens.melodicSequences[i];
      if (!_matchesByteSpan(seq.arraySpan, utf8Offset, lc.line)) continue;
      final sec =
          _findSectionByName(lens.sections, seq.sectionName) ?? enclosingSec;
      final secName =
          sec?.name.replaceFirst('#', '').trim() ??
          (seq.sectionName != _kGlobalSectionName ? seq.sectionName : null);
      final secStart = sec?.startBeat ?? 0.0;
      final bounds = _bracketBoundsForMelodic(source, seq);
      if (bounds != null) {
        final rawRanges = scanBracketStepRanges(
          source,
          bounds.openIdx,
          bounds.closeIdx,
        );
        final stepDur =
            seq.stepDurationBeats > 0.0
                ? seq.stepDurationBeats
                : _kSixteenthStepBeats;
        double beatCursor = 0.0;
        final pairCount = math.min(rawRanges.length, seq.steps.length);
        for (int s = 0; s < pairCount; s++) {
          final rr = rawRanges[s];
          final step = seq.steps[s];
          final durBeats = math.max(
            _kMinMelodicStepBeats,
            step.durationSteps * stepDur,
          );
          if (safeU16 >= rr.utf16Start && safeU16 <= rr.utf16End) {
            return _anchorFromUtf16Range(
              source: source,
              kind: TonaCodeTargetKind.melodicStep,
              utf16Start: rr.utf16Start,
              utf16End: rr.utf16End,
              trackId: seq.instrumentId.isNotEmpty ? seq.instrumentId : null,
              sectionName: secName,
              sequenceIndex: i,
              stepIndex: step.stepIndex,
              beatInSong: secStart + beatCursor,
              stepDurationBeats: durBeats,
            );
          }
          beatCursor += durBeats;
        }
      }
      final uStart = utf16OffsetFromUtf8Byte(source, seq.arraySpan.startByte);
      final uEnd = utf16OffsetFromUtf8Byte(source, seq.arraySpan.endByte);
      return _anchorFromUtf16Range(
        source: source,
        kind: TonaCodeTargetKind.melodicSequence,
        utf16Start: uStart,
        utf16End: math.max(uStart, uEnd),
        trackId: seq.instrumentId.isNotEmpty ? seq.instrumentId : null,
        sectionName: secName,
        sequenceIndex: i,
        beatInSong: sec?.startBeat,
      );
    }

    // 2. Drum pattern & exact step glyph under cursor.
    for (int i = 0; i < lens.drumPatterns.length; i++) {
      final pat = lens.drumPatterns[i];
      if (!_matchesByteSpan(pat.callSpan, utf8Offset, lc.line)) continue;
      final sec =
          _findSectionByName(lens.sections, pat.sectionName) ?? enclosingSec;
      final secName =
          sec?.name.replaceFirst('#', '').trim() ??
          (pat.sectionName != _kGlobalSectionName ? pat.sectionName : null);
      final secStart = sec?.startBeat ?? 0.0;
      final bounds = _bracketBoundsForDrum(source, pat);
      if (bounds != null) {
        final rawRanges = scanBracketStepRanges(
          source,
          bounds.openIdx,
          bounds.closeIdx,
        ).where((BracketStepTokenRange r) => !r.isTie).toList(growable: false);
        final stepBeats = _drumStepDurationBeats(pat);
        final pairCount = math.min(rawRanges.length, pat.steps.length);
        for (int s = 0; s < pairCount; s++) {
          final rr = rawRanges[s];
          final cell = pat.steps[s];
          if (safeU16 >= rr.utf16Start && safeU16 <= rr.utf16End) {
            return _anchorFromUtf16Range(
              source: source,
              kind: TonaCodeTargetKind.drumStep,
              utf16Start: rr.utf16Start,
              utf16End: rr.utf16End,
              trackId: pat.instrumentId.isNotEmpty ? pat.instrumentId : null,
              sectionName: secName,
              drumPatternIndex: i,
              stepIndex: cell.stepIndex,
              beatInSong: secStart + (s * stepBeats),
              stepDurationBeats: stepBeats,
            );
          }
        }
      }
      final uStart = utf16OffsetFromUtf8Byte(source, pat.callSpan.startByte);
      final uEnd = utf16OffsetFromUtf8Byte(source, pat.callSpan.endByte);
      return _anchorFromUtf16Range(
        source: source,
        kind: TonaCodeTargetKind.drumPattern,
        utf16Start: uStart,
        utf16End: math.max(uStart, uEnd),
        trackId: pat.instrumentId.isNotEmpty ? pat.instrumentId : null,
        sectionName: secName,
        drumPatternIndex: i,
        beatInSong: sec?.startBeat,
      );
    }

    // 3. Chained effect hops (checked before instrument declaration so `.reverb()` wins on the same track).
    for (final inst in lens.instruments) {
      for (final fx in inst.effects) {
        final matchesExactBytes =
            fx.hopSpan.endByte > fx.hopSpan.startByte &&
            utf8Offset >= fx.hopSpan.startByte &&
            utf8Offset <= fx.hopSpan.endByte;
        final matchesDistinctLine =
            fx.hopSpan.line >= 1 &&
            fx.hopSpan.line == lc.line &&
            fx.hopSpan.line != inst.declarationSpan.line;
        if (matchesExactBytes || matchesDistinctLine) {
          final uStart = utf16OffsetFromUtf8Byte(source, fx.hopSpan.startByte);
          final uEnd = utf16OffsetFromUtf8Byte(source, fx.hopSpan.endByte);
          return _anchorFromUtf16Range(
            source: source,
            kind: TonaCodeTargetKind.effectHop,
            utf16Start: uStart,
            utf16End: math.max(uStart, uEnd),
            trackId: inst.instrumentId,
            sectionName: enclosingSecName,
            effectId: fx.effectId,
            effectModuleType: fx.moduleType,
          );
        }
      }
    }

    // 4. Instrument declaration span.
    for (final inst in lens.instruments) {
      if (_matchesByteSpan(inst.declarationSpan, utf8Offset, lc.line)) {
        final uStart = utf16OffsetFromUtf8Byte(
          source,
          inst.declarationSpan.startByte,
        );
        final uEnd = utf16OffsetFromUtf8Byte(
          source,
          inst.declarationSpan.endByte,
        );
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.instrumentDeclaration,
          utf16Start: uStart,
          utf16End: math.max(uStart, uEnd),
          trackId: inst.instrumentId,
          sectionName: enclosingSecName,
        );
      }
    }

    // 5. Fallback line-text matching for sample chops, method calls, and declarations without byte spans.
    final lineStart = lineStartUtf16Offset(source, lc.line);
    final lineEndRaw = source.indexOf('\n', lineStart);
    final lineEnd = lineEndRaw < 0 ? source.length : lineEndRaw;
    final trimmedLine = source.substring(lineStart, lineEnd).trimLeft();
    for (int i = 0; i < sampleChops.length; i++) {
      final chop = sampleChops[i];
      if (_lineDeclaresTrackIdent(trimmedLine, chop.instrumentId)) {
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.sampleChop,
          utf16Start: lineStart,
          utf16End: lineEnd,
          trackId: chop.instrumentId,
          sectionName: enclosingSecName,
          sampleChopIndex: i,
        );
      }
    }
    for (int i = 0; i < lens.melodicSequences.length; i++) {
      final seq = lens.melodicSequences[i];
      if (seq.instrumentId.isNotEmpty &&
          trimmedLine.startsWith('${seq.instrumentId}.${seq.methodName}')) {
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.melodicSequence,
          utf16Start: lineStart,
          utf16End: lineEnd,
          trackId: seq.instrumentId,
          sectionName: enclosingSecName,
          sequenceIndex: i,
          beatInSong: enclosingSec?.startBeat,
        );
      }
    }
    for (int i = 0; i < lens.drumPatterns.length; i++) {
      final pat = lens.drumPatterns[i];
      if (pat.instrumentId.isNotEmpty &&
          trimmedLine.startsWith('${pat.instrumentId}.${pat.methodName}')) {
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.drumPattern,
          utf16Start: lineStart,
          utf16End: lineEnd,
          trackId: pat.instrumentId,
          sectionName: enclosingSecName,
          drumPatternIndex: i,
          beatInSong: enclosingSec?.startBeat,
        );
      }
    }
    for (final inst in lens.instruments) {
      if (_lineDeclaresTrackIdent(trimmedLine, inst.instrumentId)) {
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.instrumentDeclaration,
          utf16Start: lineStart,
          utf16End: lineEnd,
          trackId: inst.instrumentId,
          sectionName: enclosingSecName,
        );
      }
    }

    // 6. Enclosing section header or body.
    if (enclosingSec != null) {
      final isHeader = enclosingSec.statementSpan.line == lc.line;
      return _anchorFromUtf16Range(
        source: source,
        kind:
            isHeader
                ? TonaCodeTargetKind.sectionHeader
                : TonaCodeTargetKind.sectionBody,
        utf16Start: lineStart,
        utf16End: lineEnd,
        sectionName: enclosingSecName,
        beatInSong: enclosingSec.startBeat,
      );
    }

    return TonaCodeSelectionAnchor(
      kind: TonaCodeTargetKind.none,
      line: lc.line,
      column: lc.column,
      utf16Start: safeU16,
      utf16End: safeU16,
      utf8Start: utf8Offset,
      utf8End: utf8Offset,
    );
  }

  /// Resolves the exact source token anchor for [stepIndex] inside a [MelodicSequenceLens].
  static TonaCodeSelectionAnchor? resolveSpanForMelodicStep({
    required String source,
    required MelodicSequenceLens sequence,
    required int stepIndex,
    List<SectionLens> sections = const <SectionLens>[],
  }) {
    final bounds = _bracketBoundsForMelodic(source, sequence);
    if (bounds == null) return null;
    final rawRanges = scanBracketStepRanges(
      source,
      bounds.openIdx,
      bounds.closeIdx,
    );
    final sec = _findSectionByName(sections, sequence.sectionName);
    final secName =
        sec?.name.replaceFirst('#', '').trim() ??
        (sequence.sectionName != _kGlobalSectionName
            ? sequence.sectionName
            : null);
    final secStart = sec?.startBeat ?? 0.0;
    final stepDur =
        sequence.stepDurationBeats > 0.0
            ? sequence.stepDurationBeats
            : _kSixteenthStepBeats;
    double beatCursor = 0.0;
    final pairCount = math.min(rawRanges.length, sequence.steps.length);
    for (int s = 0; s < pairCount; s++) {
      final step = sequence.steps[s];
      final durBeats = math.max(
        _kMinMelodicStepBeats,
        step.durationSteps * stepDur,
      );
      if (step.stepIndex == stepIndex) {
        final rr = rawRanges[s];
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.melodicStep,
          utf16Start: rr.utf16Start,
          utf16End: rr.utf16End,
          trackId:
              sequence.instrumentId.isNotEmpty ? sequence.instrumentId : null,
          sectionName: secName,
          sequenceIndex: sequence.sequenceIndex,
          stepIndex: step.stepIndex,
          beatInSong: secStart + beatCursor,
          stepDurationBeats: durBeats,
        );
      }
      beatCursor += durBeats;
    }
    return null;
  }

  /// Resolves the exact source token anchor for [stepIndex] inside a [DrumPatternLens].
  static TonaCodeSelectionAnchor? resolveSpanForDrumStep({
    required String source,
    required DrumPatternLens pattern,
    required int stepIndex,
    List<SectionLens> sections = const <SectionLens>[],
  }) {
    final bounds = _bracketBoundsForDrum(source, pattern);
    if (bounds == null) return null;
    final rawRanges = scanBracketStepRanges(
      source,
      bounds.openIdx,
      bounds.closeIdx,
    ).where((BracketStepTokenRange r) => !r.isTie).toList(growable: false);
    final sec = _findSectionByName(sections, pattern.sectionName);
    final secName =
        sec?.name.replaceFirst('#', '').trim() ??
        (pattern.sectionName != _kGlobalSectionName
            ? pattern.sectionName
            : null);
    final secStart = sec?.startBeat ?? 0.0;
    final stepBeats = _drumStepDurationBeats(pattern);
    final pairCount = math.min(rawRanges.length, pattern.steps.length);
    for (int s = 0; s < pairCount; s++) {
      final cell = pattern.steps[s];
      if (cell.stepIndex == stepIndex) {
        final rr = rawRanges[s];
        return _anchorFromUtf16Range(
          source: source,
          kind: TonaCodeTargetKind.drumStep,
          utf16Start: rr.utf16Start,
          utf16End: rr.utf16End,
          trackId:
              pattern.instrumentId.isNotEmpty ? pattern.instrumentId : null,
          sectionName: secName,
          drumPatternIndex: pattern.patternIndex,
          stepIndex: cell.stepIndex,
          beatInSong: secStart + (s * stepBeats),
          stepDurationBeats: stepBeats,
        );
      }
    }
    return null;
  }

  /// Maps a global arrangement playback [beat] onto the currently sounding step token
  /// (for [preferredTrackId] if present in the active section, else the first mapped track),
  /// falling back to the active `#section` header.
  static TonaCodeSelectionAnchor? resolveSpanForPlayheadBeat({
    required String source,
    required TonaDocumentLens lens,
    required double beat,
    String? preferredTrackId,
  }) {
    if (!beat.isFinite || beat < 0.0) return null;
    SectionLens? activeSec;
    for (final sec in lens.sections) {
      if (beat + _kBeatEpsilon >= sec.startBeat &&
          beat < sec.startBeat + sec.durationBeats - _kBeatEpsilon) {
        activeSec = sec;
        break;
      }
    }
    final activeSecNorm =
        activeSec != null ? _normalizeSectionName(activeSec.name) : null;
    final localBeat =
        activeSec != null ? math.max(0.0, beat - activeSec.startBeat) : beat;
    final prefNorm = preferredTrackId?.trim().toLowerCase();

    bool sectionMatches(String rawSec) {
      if (activeSecNorm == null) return true;
      return _normalizeSectionName(rawSec) == activeSecNorm;
    }

    // Prefer melodic sequence for preferred track (or first matching in section).
    MelodicSequenceLens? matchSeq;
    for (final seq in lens.melodicSequences) {
      if (!sectionMatches(seq.sectionName)) continue;
      if (prefNorm != null &&
          prefNorm.isNotEmpty &&
          seq.instrumentId.toLowerCase() == prefNorm) {
        matchSeq = seq;
        break;
      }
      matchSeq ??= seq;
    }
    if (matchSeq != null && matchSeq.steps.isNotEmpty) {
      final stepDur =
          matchSeq.stepDurationBeats > 0.0
              ? matchSeq.stepDurationBeats
              : _kSixteenthStepBeats;
      double totalBeats = 0.0;
      for (final step in matchSeq.steps) {
        totalBeats += math.max(
          _kMinMelodicStepBeats,
          step.durationSteps * stepDur,
        );
      }
      if (totalBeats > 0.0) {
        final wrapped = localBeat % totalBeats;
        double acc = 0.0;
        for (final step in matchSeq.steps) {
          final dur = math.max(
            _kMinMelodicStepBeats,
            step.durationSteps * stepDur,
          );
          if (wrapped + _kBeatEpsilon >= acc && wrapped < acc + dur) {
            final anchor = resolveSpanForMelodicStep(
              source: source,
              sequence: matchSeq,
              stepIndex: step.stepIndex,
              sections: lens.sections,
            );
            if (anchor != null) return anchor;
          }
          acc += dur;
        }
      }
    }

    // Otherwise check drum pattern for preferred track (or first matching in section).
    DrumPatternLens? matchDrum;
    for (final pat in lens.drumPatterns) {
      if (!sectionMatches(pat.sectionName)) continue;
      if (prefNorm != null &&
          prefNorm.isNotEmpty &&
          pat.instrumentId.toLowerCase() == prefNorm) {
        matchDrum = pat;
        break;
      }
      matchDrum ??= pat;
    }
    if (matchDrum != null && matchDrum.steps.isNotEmpty) {
      final stepBeats = _drumStepDurationBeats(matchDrum);
      final totalBeats = matchDrum.steps.length * stepBeats;
      if (totalBeats > 0.0) {
        final wrapped = localBeat % totalBeats;
        final idx = (wrapped / stepBeats).floor().clamp(
          0,
          matchDrum.steps.length - 1,
        );
        final anchor = resolveSpanForDrumStep(
          source: source,
          pattern: matchDrum,
          stepIndex: matchDrum.steps[idx].stepIndex,
          sections: lens.sections,
        );
        if (anchor != null) return anchor;
      }
    }

    if (activeSec != null) {
      final uStart = utf16OffsetFromUtf8Byte(
        source,
        activeSec.statementSpan.startByte,
      );
      final uEnd = utf16OffsetFromUtf8Byte(
        source,
        activeSec.statementSpan.endByte,
      );
      return _anchorFromUtf16Range(
        source: source,
        kind: TonaCodeTargetKind.sectionHeader,
        utf16Start: uStart,
        utf16End: math.max(uStart, uEnd),
        sectionName: activeSec.name.replaceFirst('#', '').trim(),
        beatInSong: activeSec.startBeat,
      );
    }
    return null;
  }
}
