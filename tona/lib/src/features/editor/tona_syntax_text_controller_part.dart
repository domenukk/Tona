part of 'tona_code_editor_panel.dart';

/// Custom `TextEditingController` that renders real-time syntax highlighting
/// powered by Rust's `SemanticToken` stream (with instant lexical fallback for
/// stem files and in-flight keystrokes), inline diagnostic underlines, and
/// remote peer surgical edit span highlights.
class TonaSyntaxTextController extends TextEditingController {
  TonaSyntaxTextController({super.text});

  /// Fast lexical fallback tokenizer so stem files (`tracks/*.tona`) and live
  /// un-acknowledged keystrokes on Web always render full syntax colors.
  static List<SemanticToken> tokenizeSource(String source) =>
      _TonaLexicalTokenizer.tokenizeSource(source);

  static bool _isIdentStart(int c) => _TonaLexicalTokenizer.isIdentStart(c);
  static bool _isIdentPart(int c) => _TonaLexicalTokenizer.isIdentPart(c);

  List<SemanticToken> _tokens = const <SemanticToken>[];
  List<SemanticToken> _sortedTokens = const <SemanticToken>[];
  String? _tokensSource;
  String? _cachedLexicalSource;
  List<SemanticToken> _cachedLexicalTokens = const <SemanticToken>[];
  List<SemanticToken> _cachedLexicalNotes = const <SemanticToken>[];
  List<TonaDiagnostic> _diagnostics = const <TonaDiagnostic>[];
  RemotePeerEditHighlight? _remoteEdit;
  (int, int)? _activeSectionLines;
  int? _activeSixteenthStep;
  double? _activeSectionBeat;
  List<(int, int, double)> _activeSourceSpans = const <(int, int, double)>[];
  bool _isPlaying = false;
  List<EditorFindMatch> _findMatches = const <EditorFindMatch>[];
  int _activeFindMatchIndex = -1;

  /// Updates Find/Replace highlight ranges inside the editor (`M39.10`).
  void updateFindHighlights({
    required List<EditorFindMatch> matches,
    required int activeIndex,
  }) {
    final sameLen = _findMatches.length == matches.length;
    var same = sameLen && _activeFindMatchIndex == activeIndex;
    if (same) {
      for (int i = 0; i < matches.length; i++) {
        if (_findMatches[i] != matches[i]) {
          same = false;
          break;
        }
      }
    }
    if (same) return;
    _findMatches = List<EditorFindMatch>.unmodifiable(matches);
    _activeFindMatchIndex = activeIndex;
    _cachedTextSpan = null;
    notifyListeners();
  }

  (int, int)? get activeSectionLines => _activeSectionLines;
  int? get activeSixteenthStep => _activeSixteenthStep;
  double? get activeSectionBeat => _activeSectionBeat;
  List<(int, int, double)> get activeSourceSpans => _activeSourceSpans;
  bool get isPlaying => _isPlaying;

  String? _cachedSource;
  TextStyle? _cachedStyle;
  TextSpan? _cachedTextSpan;
  String? _cachedLineStartsSource;
  List<int> _cachedLineStarts = const <int>[0];
  List<(int, int, int)> _cachedActiveStepTokens = const <(int, int, int)>[];
  int _spanComputationCount = 0;

  /// Number of times `buildTextSpan` actually recomputed spans (exposed for zero-alloc benchmarks).
  int get spanComputationCount => _spanComputationCount;

  List<int> _lineStartsFor(String source) {
    if (_cachedLineStartsSource == source) return _cachedLineStarts;
    final starts = <int>[0];
    for (int i = 0; i < source.length; i++) {
      if (source.codeUnitAt(i) == 0x0A) starts.add(i + 1);
    }
    _cachedLineStartsSource = source;
    _cachedLineStarts = starts;
    return starts;
  }

  static bool _sameStepTokens(
    List<(int, int, int)> a,
    List<(int, int, int)> b,
  ) {
    if (identical(a, b)) return true;
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  /// Updates the live playback section line range, 16th-note step index, and engine `source_spans` for real-time code highlighting (`M20.1`).
  void updateLivePlaybackHighlight({
    required (int, int)? activeSectionLines,
    required int? activeSixteenthStep,
    required bool isPlaying,
    double? activeSectionBeat,
    List<(int, int, double)>? activeSourceSpans,
  }) {
    final resolvedSpans = activeSourceSpans ?? const <(int, int, double)>[];
    _activeSixteenthStep = activeSixteenthStep;
    _activeSectionBeat = activeSectionBeat;
    _activeSourceSpans = resolvedSpans;
    final src = text;
    final nextStepTokens =
        (isPlaying && src.isNotEmpty)
            ? _resolveActiveEventSpans(
              source: src,
              lineStarts: _lineStartsFor(src),
              sectionLines: activeSectionLines,
              activeSixteenthStep: activeSixteenthStep,
              activeSectionBeat: activeSectionBeat,
              activeSourceSpans: resolvedSpans,
            )
            : const <(int, int, int)>[];
    if (_activeSectionLines == activeSectionLines &&
        _isPlaying == isPlaying &&
        _sameStepTokens(_cachedActiveStepTokens, nextStepTokens)) {
      return;
    }
    _activeSectionLines = activeSectionLines;
    _isPlaying = isPlaying;
    _cachedActiveStepTokens = nextStepTokens;
    _cachedTextSpan = null;
    notifyListeners();
  }

  static int? _parseExplicitSixteenthStepWeight(String tokText) {
    if (tokText.length > 1 && tokText.codeUnitAt(0) == 0x5F) {
      final tail = tokText.substring(1);
      final restSteps = int.tryParse(tail);
      if (restSteps != null && restSteps > 0) {
        return restSteps.clamp(1, 512);
      }
    }
    final parenIdx = tokText.indexOf('(');
    final head = parenIdx >= 0 ? tokText.substring(0, parenIdx) : tokText;
    final colonIdx = head.lastIndexOf(':');
    if (colonIdx <= 0 || colonIdx + 1 >= head.length) return null;
    final rawAfterColon = head.substring(colonIdx + 1).toLowerCase();
    var endIdx = rawAfterColon.length;
    for (int i = 0; i < rawAfterColon.length; i++) {
      final cu = rawAfterColon.codeUnitAt(i);
      if (cu == 0x40 || cu == 0x3F || cu == 0x2A || cu == 0x5E || cu == 0x2D) {
        endIdx = i;
        break;
      }
    }
    final durSpec = rawAfterColon.substring(0, endIdx);
    if (durSpec.isEmpty) return null;
    if (durSpec.endsWith('bars') || durSpec.endsWith('bar')) {
      final suffixLen = durSpec.endsWith('bars') ? 4 : 3;
      var numStr = durSpec.substring(0, durSpec.length - suffixLen);
      if (numStr.endsWith('.')) {
        numStr = numStr.substring(0, numStr.length - 1);
      }
      final bars = double.tryParse(numStr);
      if (bars != null && bars > 0) {
        return (bars * 16.0).round().clamp(1, 512);
      }
    } else if (durSpec.endsWith('beats') || durSpec.endsWith('beat')) {
      final suffixLen = durSpec.endsWith('beats') ? 5 : 4;
      var numStr = durSpec.substring(0, durSpec.length - suffixLen);
      if (numStr.endsWith('.')) {
        numStr = numStr.substring(0, numStr.length - 1);
      }
      final beats = double.tryParse(numStr);
      if (beats != null && beats > 0) {
        return (beats * 4.0).round().clamp(1, 512);
      }
    } else {
      final steps = double.tryParse(durSpec);
      if (steps != null && steps > 0) {
        return steps.round().clamp(1, 512);
      }
    }
    return null;
  }

  static (int, int, int) _byteRangeToLineColLen(
    List<int> lineStarts,
    int startByte,
    int endByte,
  ) {
    int low = 0;
    int high = lineStarts.length - 1;
    while (low < high) {
      final mid = (low + high + 1) >> 1;
      if (lineStarts[mid] <= startByte) {
        low = mid;
      } else {
        high = mid - 1;
      }
    }
    final lineNum = low + 1;
    final colNum = (startByte - lineStarts[low]) + 1;
    final len = math.max(0, endByte - startByte);
    return (lineNum, colNum, len);
  }

  static int? _findMatchingCloseBracket(
    String source,
    int openByte,
    int limitByte,
  ) {
    final end = math.min(limitByte, source.length);
    if (openByte < 0 ||
        openByte >= end ||
        source.codeUnitAt(openByte) != 0x5B) {
      return null;
    }
    int depth = 0;
    bool inString = false;
    for (int i = openByte; i < end; i++) {
      final cu = source.codeUnitAt(i);
      if (inString) {
        if (cu == 0x22 && (i == 0 || source.codeUnitAt(i - 1) != 0x5C)) {
          inString = false;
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
        inString = true;
        continue;
      }
      if (cu == 0x5B) {
        depth++;
      } else if (cu == 0x5D) {
        depth--;
        if (depth == 0) {
          return i;
        }
      }
    }
    return null;
  }

  static (int, int, int)? _resolveBracketActiveStepSpan({
    required String source,
    required List<int> lineStarts,
    required int openBracketByte,
    required int closeBracketByte,
    required double posSixteenths,
    required bool isSubGroup,
  }) {
    if (closeBracketByte <= openBracketByte + 1 ||
        closeBracketByte > source.length) {
      return null;
    }
    // Each entry: (startByte, endByte, innerOpen, innerClose, explicitWeight, tieExtraWeight)
    final entries = <(int, int, int?, int?, int?, double)>[];
    bool hasExplicitDur = false;
    bool hasTies = false;
    bool hasSubGroups = false;

    int i = openBracketByte + 1;
    while (i < closeBracketByte) {
      final cu = source.codeUnitAt(i);
      if (cu == 0x20 || cu == 0x09 || cu == 0x0D || cu == 0x0A || cu == 0x2C) {
        i++;
        continue;
      }
      if (cu == 0x2F &&
          i + 1 < closeBracketByte &&
          source.codeUnitAt(i + 1) == 0x2F) {
        while (i < closeBracketByte && source.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (cu == 0x7C) {
        i++;
        continue;
      }
      if (cu == 0x5B) {
        final subClose = _findMatchingCloseBracket(source, i, closeBracketByte);
        if (subClose != null) {
          int suffixEnd = subClose + 1;
          while (suffixEnd < closeBracketByte) {
            final scu = source.codeUnitAt(suffixEnd);
            if (scu == 0x20 ||
                scu == 0x09 ||
                scu == 0x0D ||
                scu == 0x0A ||
                scu == 0x2C ||
                scu == 0x7C ||
                scu == 0x5B ||
                scu == 0x5D) {
              break;
            }
            suffixEnd++;
          }
          final suffixText = source.substring(subClose + 1, suffixEnd);
          final explicitW = _parseExplicitSixteenthStepWeight('g$suffixText');
          if (explicitW != null) hasExplicitDur = true;
          hasSubGroups = true;
          entries.add((i, suffixEnd, i, subClose, explicitW, 0.0));
          i = suffixEnd;
          continue;
        }
      }

      final tokStart = i;
      int parenDepth = 0;
      int angleDepth = 0;
      while (i < closeBracketByte) {
        final c = source.codeUnitAt(i);
        if (parenDepth == 0 && angleDepth == 0) {
          if (c == 0x20 ||
              c == 0x09 ||
              c == 0x0D ||
              c == 0x0A ||
              c == 0x2C ||
              c == 0x7C ||
              c == 0x5B ||
              c == 0x5D ||
              (c == 0x2F &&
                  i + 1 < closeBracketByte &&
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
      final tokEnd = i;
      if (tokEnd <= tokStart) {
        i++;
        continue;
      }
      final tokText = source.substring(tokStart, tokEnd);
      if (tokText == '~' || tokText.startsWith('~*')) {
        hasTies = true;
        double tieSteps = 1.0;
        if (tokText.startsWith('~*')) {
          tieSteps = double.tryParse(tokText.substring(2)) ?? 1.0;
        }
        if (entries.isNotEmpty) {
          final last = entries.removeLast();
          entries.add((
            last.$1,
            last.$2,
            last.$3,
            last.$4,
            last.$5,
            last.$6 + tieSteps,
          ));
        }
        continue;
      }
      final explicitW = _parseExplicitSixteenthStepWeight(tokText);
      if (explicitW != null) hasExplicitDur = true;
      entries.add((tokStart, tokEnd, null, null, explicitW, 0.0));
    }

    if (entries.isEmpty) return null;

    final bool useQuarterNoteGrid =
        !isSubGroup &&
        !hasExplicitDur &&
        !hasTies &&
        !hasSubGroups &&
        (entries.length == 4 || entries.length == 8);
    final double defaultWeight = useQuarterNoteGrid ? 4.0 : 1.0;

    double totalUnits = 0.0;
    final weights = <double>[];
    for (final e in entries) {
      final w = (e.$5?.toDouble() ?? defaultWeight) + e.$6;
      weights.add(w);
      totalUnits += w;
    }
    if (totalUnits <= 0.0) return null;

    final double wrappedPos =
        isSubGroup
            ? (posSixteenths.clamp(0.0, 0.999999) * totalUnits)
            : (((posSixteenths % totalUnits) + totalUnits) % totalUnits);
    double cursor = 0.0;
    int chosenIdx = entries.length - 1;
    for (int idx = 0; idx < entries.length; idx++) {
      final nextCursor = cursor + weights[idx];
      if (wrappedPos < nextCursor - 1e-6) {
        chosenIdx = idx;
        break;
      }
      cursor = nextCursor;
    }

    final chosen = entries[chosenIdx];
    final chosenWeight = weights[chosenIdx];
    if (chosen.$3 != null && chosen.$4 != null && chosenWeight > 0.0) {
      final subRel = ((wrappedPos - cursor) / chosenWeight).clamp(
        0.0,
        0.999999,
      );
      return _resolveBracketActiveStepSpan(
        source: source,
        lineStarts: lineStarts,
        openBracketByte: chosen.$3!,
        closeBracketByte: chosen.$4!,
        posSixteenths: subRel,
        isSubGroup: true,
      );
    }
    return _byteRangeToLineColLen(lineStarts, chosen.$1, chosen.$2);
  }

  static List<(int, int, int)> _resolveActiveEventSpans({
    required String source,
    required List<int> lineStarts,
    required (int, int)? sectionLines,
    required int? activeSixteenthStep,
    required double? activeSectionBeat,
    required List<(int, int, double)> activeSourceSpans,
  }) {
    if (activeSourceSpans.isNotEmpty) {
      final resolved = <(int, int, int)>[];
      for (final (int startByte, int endByte, double _) in activeSourceSpans) {
        final clampedStart = startByte.clamp(0, source.length);
        final clampedEnd = endByte.clamp(clampedStart, source.length);
        if (clampedEnd <= clampedStart) continue;
        final span = _byteRangeToLineColLen(
          lineStarts,
          clampedStart,
          clampedEnd,
        );
        if (span.$3 > 0 && !resolved.contains(span)) {
          resolved.add(span);
        }
      }
      return resolved;
    }
    if (sectionLines == null || activeSixteenthStep == null) {
      return const <(int, int, int)>[];
    }

    // Collect top-level instrument declarations (`acid = Saw(...)`) and named pattern bindings (`acid_riff = [...]`).
    final instrumentDecls = <String, (int, int, int)>{};
    final namedPatterns = <String, (int, int)>{};
    for (int lineIdx = 0; lineIdx < lineStarts.length; lineIdx++) {
      final lineNum = lineIdx + 1;
      if (lineNum >= sectionLines.$1 && lineNum <= sectionLines.$2) continue;
      final lineStart = lineStarts[lineIdx];
      final lineEnd =
          (lineIdx + 1 < lineStarts.length)
              ? lineStarts[lineIdx + 1] - 1
              : source.length;
      if (lineEnd <= lineStart) continue;
      final rawLine = source.substring(lineStart, lineEnd);
      final commentIdx = rawLine.indexOf('//');
      final codeLine =
          commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine;
      final eqIdx = codeLine.indexOf('=');
      if (eqIdx <= 0) continue;
      if (eqIdx + 1 < codeLine.length &&
          codeLine.codeUnitAt(eqIdx + 1) == 0x3D) {
        continue;
      }
      final lhs = codeLine.substring(0, eqIdx).trim();
      if (lhs.isEmpty) continue;
      final lhsParts = lhs.split(' ');
      final name = lhsParts.last.trim();
      if (name.isEmpty || !_isIdentStart(name.codeUnitAt(0))) continue;
      if (name == 'bpm' || name == 'root' || name == 'scale') continue;
      final nameIdx = codeLine.indexOf(name);
      if (nameIdx < 0) continue;
      final rhsStart = lineStart + eqIdx + 1;
      int scan = rhsStart;
      while (scan < source.length &&
          (source.codeUnitAt(scan) == 0x20 ||
              source.codeUnitAt(scan) == 0x09)) {
        scan++;
      }
      if (scan < source.length && source.codeUnitAt(scan) == 0x5B) {
        final closeBracket = _findMatchingCloseBracket(
          source,
          scan,
          source.length,
        );
        if (closeBracket != null) {
          namedPatterns[name] = (scan, closeBracket);
        }
      } else {
        instrumentDecls[name] = (lineNum, nameIdx + 1, name.length);
      }
    }

    final result = <(int, int, int)>[];
    void addUnique((int, int, int) span) {
      if (span.$3 > 0 && !result.contains(span)) {
        result.add(span);
      }
    }

    final double posSixteenths =
        activeSectionBeat != null
            ? (activeSectionBeat * 4.0)
            : activeSixteenthStep.toDouble();
    final startLine = math.max(1, sectionLines.$1);
    final endLine = math.min(lineStarts.length, sectionLines.$2);
    for (int lineNum = startLine; lineNum <= endLine; lineNum++) {
      final lineIdx = lineNum - 1;
      final lineStart = lineStarts[lineIdx];
      final lineEnd =
          (lineIdx + 1 < lineStarts.length)
              ? lineStarts[lineIdx + 1] - 1
              : source.length;
      if (lineEnd <= lineStart) continue;
      final lineSlice = source.substring(lineStart, lineEnd);
      final commentIdx = lineSlice.indexOf('//');
      final codeSlice =
          commentIdx >= 0 ? lineSlice.substring(0, commentIdx) : lineSlice;

      // Extract leading track identifier on the line
      int c = 0;
      while (c < codeSlice.length &&
          (codeSlice.codeUnitAt(c) == 0x20 ||
              codeSlice.codeUnitAt(c) == 0x09)) {
        c++;
      }
      final trackStart = c;
      while (c < codeSlice.length && _isIdentPart(codeSlice.codeUnitAt(c))) {
        c++;
      }
      final trackId = c > trackStart ? codeSlice.substring(trackStart, c) : '';

      final openRelIdx = codeSlice.indexOf('[');
      if (openRelIdx >= 0) {
        final openByte = lineStart + openRelIdx;
        final closeByte = _findMatchingCloseBracket(source, openByte, lineEnd);
        if (closeByte != null && closeByte > openByte + 1) {
          final stepSpan = _resolveBracketActiveStepSpan(
            source: source,
            lineStarts: lineStarts,
            openBracketByte: openByte,
            closeBracketByte: closeByte,
            posSixteenths: posSixteenths,
            isSubGroup: false,
          );
          if (stepSpan != null) {
            addUnique(stepSpan);
            if (trackId.isNotEmpty && instrumentDecls.containsKey(trackId)) {
              addUnique(instrumentDecls[trackId]!);
            }
          }
        }
        continue;
      }

      // Check for named pattern reference on the line (e.g. `acid acid_riff` or `acid.play(acid_riff)`)
      if (trackId.isNotEmpty && namedPatterns.isNotEmpty) {
        int scan = c;
        while (scan < codeSlice.length) {
          while (scan < codeSlice.length &&
              !_isIdentStart(codeSlice.codeUnitAt(scan))) {
            scan++;
          }
          final idStart = scan;
          while (scan < codeSlice.length &&
              _isIdentPart(codeSlice.codeUnitAt(scan))) {
            scan++;
          }
          if (scan > idStart) {
            final candidate = codeSlice.substring(idStart, scan);
            final patBounds = namedPatterns[candidate];
            if (patBounds != null) {
              final stepSpan = _resolveBracketActiveStepSpan(
                source: source,
                lineStarts: lineStarts,
                openBracketByte: patBounds.$1,
                closeBracketByte: patBounds.$2,
                posSixteenths: posSixteenths,
                isSubGroup: false,
              );
              if (stepSpan != null) {
                addUnique(stepSpan);
              }
              addUnique((lineNum, idStart + 1, candidate.length));
              if (instrumentDecls.containsKey(trackId)) {
                addUnique(instrumentDecls[trackId]!);
              }
              break;
            }
          }
        }
      }
    }
    return result;
  }

  /// Updates the semantic token stream, diagnostics, and remote peer edit highlight.
  void updateSyntaxMetadata({
    required List<SemanticToken> tokens,
    required List<TonaDiagnostic> diagnostics,
    RemotePeerEditHighlight? remoteEdit,
    String? source,
  }) {
    if (identical(_tokens, tokens) &&
        _tokensSource == source &&
        identical(_diagnostics, diagnostics) &&
        _remoteEdit == remoteEdit) {
      return;
    }
    if (!identical(_tokens, tokens) || _tokensSource != source) {
      _tokens = tokens;
      _tokensSource = source;
      _sortedTokens = List<SemanticToken>.from(tokens)
        ..sort((SemanticToken a, SemanticToken b) {
          final cmpLine = a.line.compareTo(b.line);
          return cmpLine != 0 ? cmpLine : a.column.compareTo(b.column);
        });
    }
    _diagnostics = diagnostics;
    _remoteEdit = remoteEdit;
    _cachedTextSpan = null;
    notifyListeners();
  }

  List<SemanticToken> _lexicalTokensFor(String source) {
    if (_cachedLexicalSource == source) return _cachedLexicalTokens;
    final all = tokenizeSource(source);
    _cachedLexicalSource = source;
    _cachedLexicalTokens = all;
    _cachedLexicalNotes = all
        .where((SemanticToken t) => t.kind == SemanticTokenKind.note)
        .toList(growable: false);
    return all;
  }

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    final source = text;
    if (_cachedTextSpan != null &&
        _cachedSource == source &&
        _cachedStyle == style) {
      return _cachedTextSpan!;
    }
    _spanComputationCount++;
    _cachedSource = source;
    _cachedStyle = style;

    if (source.isEmpty) {
      final span = TextSpan(style: style, text: source);
      _cachedTextSpan = span;
      return span;
    }

    final tokensMatchSource = _tokensSource == null || _tokensSource == source;
    final hasRichRustTokens =
        tokensMatchSource &&
        _sortedTokens.any(
          (SemanticToken t) =>
              t.kind == SemanticTokenKind.property ||
              t.kind == SemanticTokenKind.functionToken ||
              t.kind == SemanticTokenKind.comment,
        );
    List<SemanticToken> effectiveTokens;
    if (hasRichRustTokens) {
      _lexicalTokensFor(source);
      final lexicalNotes = _cachedLexicalNotes;
      if (lexicalNotes.isEmpty) {
        effectiveTokens = _sortedTokens;
      } else {
        final merged = <SemanticToken>[
          for (final SemanticToken t in _sortedTokens)
            if (!lexicalNotes.any(
              (SemanticToken n) =>
                  n.line == t.line &&
                  t.column < n.column + n.length &&
                  n.column < t.column + t.length,
            ))
              t,
          ...lexicalNotes,
        ]..sort((SemanticToken a, SemanticToken b) {
          final cmpLine = a.line.compareTo(b.line);
          return cmpLine != 0 ? cmpLine : a.column.compareTo(b.column);
        });
        effectiveTokens = merged;
      }
    } else {
      effectiveTokens =
          (tokensMatchSource && _sortedTokens.isNotEmpty && source.length <= 32)
              ? _sortedTokens
              : _lexicalTokensFor(source);
    }

    final lineStarts = _lineStartsFor(source);

    final activeStepTokens =
        _isPlaying
            ? _resolveActiveEventSpans(
              source: source,
              lineStarts: lineStarts,
              sectionLines: _activeSectionLines,
              activeSixteenthStep: _activeSixteenthStep,
              activeSectionBeat: _activeSectionBeat,
              activeSourceSpans: _activeSourceSpans,
            )
            : const <(int, int, int)>[];

    if (activeStepTokens.isNotEmpty) {
      final withActive = <SemanticToken>[
        for (final SemanticToken t in effectiveTokens)
          if (!activeStepTokens.any(
            ((int, int, int) a) =>
                a.$1 == t.line &&
                t.column < a.$2 + a.$3 &&
                a.$2 < t.column + t.length,
          ))
            t,
        for (final (int ln, int col, int len) in activeStepTokens)
          SemanticToken(
            line: ln,
            column: col,
            length: len,
            kind: SemanticTokenKind.note,
          ),
      ]..sort((SemanticToken a, SemanticToken b) {
        final cmpLine = a.line.compareTo(b.line);
        return cmpLine != 0 ? cmpLine : a.column.compareTo(b.column);
      });
      effectiveTokens = withActive;
    }

    if (effectiveTokens.isEmpty) {
      final span = TextSpan(style: style, text: source);
      _cachedTextSpan = span;
      return span;
    }

    // M39.10: Compute column-accurate diagnostic squiggle spans `(start, end, isError)`.
    final diagRanges = <(int, int, bool)>[];
    for (final d in _diagnostics) {
      if (d.line < 1 || d.line > lineStarts.length) continue;
      final lineIdx = d.line - 1;
      final lineStart = lineStarts[lineIdx];
      final lineEnd =
          (lineIdx + 1 < lineStarts.length)
              ? math.max(lineStart, lineStarts[lineIdx + 1] - 1)
              : source.length;
      if (lineStart >= source.length) continue;
      int s =
          (lineStart + math.max(0, d.column - 1))
              .clamp(lineStart, lineEnd)
              .toInt();
      if (s >= lineEnd && lineEnd > lineStart) {
        s = lineEnd - 1;
      }
      int e = s;
      if (e < lineEnd) {
        if (_isIdentPart(source.codeUnitAt(e)) ||
            source.codeUnitAt(e) == 0x23) {
          while (e < lineEnd &&
              (_isIdentPart(source.codeUnitAt(e)) ||
                  source.codeUnitAt(e) == 0x23 ||
                  source.codeUnitAt(e) == 0x2E)) {
            e++;
          }
        } else {
          while (e < lineEnd &&
              source.codeUnitAt(e) != 0x20 &&
              source.codeUnitAt(e) != 0x09) {
            e++;
          }
        }
      }
      if (e <= s && s < lineEnd) {
        e = s + 1;
      } else if (e <= s && lineStart < lineEnd) {
        s = lineStart;
        e = lineEnd;
      }
      if (e > s) {
        diagRanges.add((s, e, d.isError));
      }
    }

    final scope = StudioThemeScope.maybeOf(context);
    final scopeTheme = scope?.themeManager?.theme ?? scope?.theme;
    final isLightBg =
        style?.color != null
            ? style!.color!.computeLuminance() < 0.35
            : (scopeTheme != null &&
                (scopeTheme.mode == StudioThemeMode.abletonLight ||
                    scopeTheme.background.computeLuminance() > 0.45));
    final errSquiggleColor =
        isLightBg ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final warnSquiggleColor =
        isLightBg ? const Color(0xFFB45309) : AppConstants.statusWarning;
    final baseStyle =
        style ??
        const TextStyle(
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        );

    final spans = <InlineSpan>[];
    int cursor = 0;
    final remoteEdit = _remoteEdit;

    void appendRangeWithDecorations(
      int rangeStart,
      int rangeEnd,
      TextStyle rangeStyle,
    ) {
      if (rangeEnd <= rangeStart) return;
      final cuts = <int>{rangeStart, rangeEnd};
      for (final (int ds, int de, bool _) in diagRanges) {
        if (de > rangeStart && ds < rangeEnd) {
          cuts.add(ds.clamp(rangeStart, rangeEnd));
          cuts.add(de.clamp(rangeStart, rangeEnd));
        }
      }
      for (final m in _findMatches) {
        if (m.end > rangeStart && m.start < rangeEnd) {
          cuts.add(m.start.clamp(rangeStart, rangeEnd));
          cuts.add(m.end.clamp(rangeStart, rangeEnd));
        }
      }
      final sortedCuts = cuts.toList(growable: false)..sort();
      for (int c = 0; c + 1 < sortedCuts.length; c++) {
        final segS = sortedCuts[c];
        final segE = sortedCuts[c + 1];
        if (segE <= segS) continue;
        bool hasErr = false;
        bool hasWarn = false;
        for (final (int ds, int de, bool isErr) in diagRanges) {
          if (segS >= ds && segE <= de) {
            if (isErr) {
              hasErr = true;
            } else {
              hasWarn = true;
            }
          }
        }
        bool isFindMatch = false;
        bool isActiveFind = false;
        for (int mi = 0; mi < _findMatches.length; mi++) {
          final m = _findMatches[mi];
          if (segS >= m.start && segE <= m.end) {
            isFindMatch = true;
            if (mi == _activeFindMatchIndex) isActiveFind = true;
            break;
          }
        }
        var effectiveStyle = rangeStyle;
        if (hasErr || hasWarn) {
          effectiveStyle = effectiveStyle.copyWith(
            decoration: TextDecoration.underline,
            decorationColor: hasErr ? errSquiggleColor : warnSquiggleColor,
            decorationStyle: TextDecorationStyle.wavy,
          );
        }
        if (isFindMatch && effectiveStyle.backgroundColor == null) {
          effectiveStyle = effectiveStyle.copyWith(
            backgroundColor: (isActiveFind
                    ? AppConstants.accentAmber
                    : AppConstants.accentCyan)
                .withValues(alpha: isActiveFind ? 0.36 : 0.18),
          );
        }
        spans.add(
          TextSpan(text: source.substring(segS, segE), style: effectiveStyle),
        );
      }
    }

    for (final tok in effectiveTokens) {
      if (tok.line < 1) continue;
      final rawLineIdx = tok.line - 1;
      if (rawLineIdx >= lineStarts.length) break;
      final lineStartOffset = lineStarts[rawLineIdx];
      if (lineStartOffset >= source.length) break;
      final startOffset = (lineStartOffset + (tok.column - 1)).clamp(
        0,
        source.length,
      );
      final endOffset = (startOffset + tok.length).clamp(
        startOffset,
        source.length,
      );

      if (startOffset < cursor) continue;
      if (startOffset > cursor) {
        appendRangeWithDecorations(cursor, startOffset, baseStyle);
        cursor = startOffset;
      }
      if (endOffset > startOffset) {
        final overlapsRemoteEdit =
            remoteEdit != null &&
            remoteEdit.endByte > remoteEdit.startByte &&
            startOffset < remoteEdit.endByte &&
            endOffset > remoteEdit.startByte;
        final isSoundingStep = activeStepTokens.any(
          ((int, int, int) a) =>
              a.$1 == tok.line && a.$2 == tok.column && a.$3 == tok.length,
        );
        final tokenColor =
            isSoundingStep
                ? (isLightBg ? const Color(0xFF0F172A) : Colors.white)
                : (isLightBg
                    ? switch (tok.kind) {
                      SemanticTokenKind.variable ||
                      SemanticTokenKind
                          .operatorToken => const Color(0xFF1E293B),
                      SemanticTokenKind.property => const Color(0xFF334155),
                      SemanticTokenKind.keyword ||
                      SemanticTokenKind
                          .functionToken => const Color(0xFF0369A1),
                      SemanticTokenKind.type ||
                      SemanticTokenKind.tag ||
                      SemanticTokenKind.string => const Color(0xFF0F766E),
                      SemanticTokenKind.number ||
                      SemanticTokenKind.note => const Color(0xFFB45309),
                      SemanticTokenKind.chord => const Color(0xFF6D28D9),
                      SemanticTokenKind.comment => const Color(0xFF64748B),
                    }
                    : tok.kind.color);
        final tokStyle = baseStyle.copyWith(
          color: tokenColor,
          fontWeight: isSoundingStep ? FontWeight.w800 : tok.kind.fontWeight,
          backgroundColor:
              isSoundingStep
                  ? (isLightBg
                          ? const Color(0xFF0369A1)
                          : AppConstants.accentCyan)
                      .withValues(alpha: isLightBg ? 0.22 : 0.38)
                  : (overlapsRemoteEdit
                      ? ((isLightBg &&
                              remoteEdit.peerColor.computeLuminance() > 0.35)
                          ? Color.lerp(
                            remoteEdit.peerColor,
                            const Color(0xFF0F172A),
                            0.38,
                          )!.withValues(alpha: 0.22)
                          : remoteEdit.peerColor.withValues(alpha: 0.24))
                      : null),
        );
        appendRangeWithDecorations(startOffset, endOffset, tokStyle);
        cursor = endOffset;
      }
    }

    if (cursor < source.length) {
      appendRangeWithDecorations(cursor, source.length, baseStyle);
    }

    final built = TextSpan(style: style, children: spans);
    _cachedTextSpan = built;
    return built;
  }
}
