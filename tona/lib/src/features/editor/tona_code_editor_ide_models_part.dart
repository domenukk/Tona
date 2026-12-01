part of 'tona_code_editor_panel.dart';

String _cleanHoverDocText(String raw, String title, {String? detail}) {
  final cleanTitle = title.split('(').first.trim().toLowerCase();
  final hasRangeInDetail =
      detail != null && (detail.contains('..') || detail.contains('default:'));
  final out = <String>[];
  for (final rawLine in raw.split('\n')) {
    final stripped = rawLine.replaceAll('**', '').replaceAll('`', '').trim();
    if (stripped.isEmpty) continue;
    final lower = stripped.toLowerCase();
    if (cleanTitle.isNotEmpty && lower == cleanTitle) continue;
    if (hasRangeInDetail &&
        lower.startsWith('range:') &&
        lower.contains('default:')) {
      continue;
    }
    out.add(stripped);
  }
  return out.join('\n');
}

/// Measured visual line geometry for 1:1 soft-wrap aligned gutter rendering (`M40.6`).
@immutable
class EditorGutterLineLayout {
  const EditorGutterLineLayout({
    required this.lineHeights,
    required this.firstRowHeights,
    required this.singleRowHeight,
    this.wrapWidth = 0.0,
  });

  /// Total rendered vertical height (across all wrapped rows) for each 0-based logical line.
  final List<double> lineHeights;

  /// Height of the first visual row of each 0-based logical line (for top-row badge centering).
  final List<double> firstRowHeights;

  /// Canonical height of an unwrapped single line at the current font style and text scaler.
  final double singleRowHeight;

  /// Active soft-wrap content width in logical pixels (`0.0` when soft-wrap is disabled).
  final double wrapWidth;

  /// Cumulative vertical top offset of 0-based [lineIndex].
  double topOffsetForLine(int lineIndex) {
    final limit = lineIndex.clamp(0, lineHeights.length);
    double sum = 0.0;
    for (int i = 0; i < limit; i++) {
      sum += lineHeights[i];
    }
    return sum;
  }

  /// Resolves content-relative vertical coordinate [dy] to `(lineIndex, wrappedSubRow)`.
  ({int lineIndex, int wrappedSubRow}) locateLineAtOffset(double dy) {
    if (lineHeights.isEmpty) {
      return (lineIndex: 0, wrappedSubRow: 0);
    }
    final clampedY = dy < 0.0 ? 0.0 : dy;
    final rowH = singleRowHeight > 0.0 ? singleRowHeight : 18.0;
    double cumulative = 0.0;
    for (int i = 0; i < lineHeights.length; i++) {
      final next = cumulative + lineHeights[i];
      if (clampedY < next || i == lineHeights.length - 1) {
        final within = math.max(0.0, clampedY - cumulative);
        return (lineIndex: i, wrappedSubRow: (within / rowH).floor());
      }
      cumulative = next;
    }
    return (lineIndex: lineHeights.length - 1, wrappedSubRow: 0);
  }
}

/// Measures exact 1:1 visual heights for every logical line via [TextPainter.computeLineMetrics],
/// matching `RenderEditable`'s exact content width (`maxTextWidth - caretMargin`), font style,
/// ligature/tabular features, syntax spans, strut style, and text scaler (`M40.6`).
EditorGutterLineLayout computeEditorLogicalLineLayout({
  required BuildContext context,
  required TonaSyntaxTextController syntaxController,
  required String source,
  required List<String> lines,
  required int totalCount,
  required TextStyle style,
  required StrutStyle strutStyle,
  required TextScaler textScaler,
  required double maxTextWidth,
  required double caretMargin,
  required bool wordWrap,
}) {
  final singleProbe = TextPainter(
    text: TextSpan(text: 'M', style: style),
    strutStyle: strutStyle,
    textDirection: TextDirection.ltr,
    textScaler: textScaler,
  )..layout();
  final probeMetrics = singleProbe.computeLineMetrics();
  final singleRowHeight =
      probeMetrics.isNotEmpty ? probeMetrics.first.height : singleProbe.height;
  singleProbe.dispose();

  final effectiveWrapWidth = maxTextWidth - caretMargin;
  if (!wordWrap || effectiveWrapWidth <= 20.0 || source.isEmpty) {
    final uniform = List<double>.filled(totalCount, singleRowHeight);
    return EditorGutterLineLayout(
      lineHeights: uniform,
      firstRowHeights: uniform,
      singleRowHeight: singleRowHeight,
    );
  }

  final heights = List<double>.filled(totalCount, singleRowHeight);
  final firstRows = List<double>.filled(totalCount, singleRowHeight);

  final tp = TextPainter(
    text: syntaxController.buildTextSpan(
      context: context,
      style: style,
      withComposing: false,
    ),
    strutStyle: strutStyle,
    textDirection: TextDirection.ltr,
    textScaler: textScaler,
  )..layout(maxWidth: effectiveWrapWidth);

  final visualMetrics = tp.computeLineMetrics();
  int logicalIdx = 0;
  double accumHeight = 0.0;
  double firstVisualHeight = 0.0;
  bool hasRowInLogical = false;

  for (final metric in visualMetrics) {
    if (logicalIdx >= totalCount) break;
    final rowH = metric.height > 0.0 ? metric.height : singleRowHeight;
    if (!hasRowInLogical) {
      firstVisualHeight = rowH;
      hasRowInLogical = true;
    }
    accumHeight += rowH;
    if (metric.hardBreak) {
      heights[logicalIdx] = accumHeight;
      firstRows[logicalIdx] = firstVisualHeight;
      logicalIdx++;
      accumHeight = 0.0;
      firstVisualHeight = 0.0;
      hasRowInLogical = false;
    }
  }
  if (hasRowInLogical && logicalIdx < totalCount) {
    heights[logicalIdx] = accumHeight;
    firstRows[logicalIdx] = firstVisualHeight;
  }
  if (lines.length > 1 &&
      logicalIdx == 0 &&
      visualMetrics.length >= lines.length) {
    int offset = 0;
    for (int i = 0; i < lines.length && i < totalCount; i++) {
      final lineTop =
          tp.getOffsetForCaret(TextPosition(offset: offset), Rect.zero).dy;
      final nextOffset = offset + lines[i].length + 1;
      final lineBottom =
          (i + 1 < lines.length && nextOffset <= source.length)
              ? tp
                  .getOffsetForCaret(
                    TextPosition(offset: nextOffset),
                    Rect.zero,
                  )
                  .dy
              : tp.height;
      final spanH = lineBottom - lineTop;
      if (spanH > 0.5) {
        heights[i] = spanH;
      }
      offset = nextOffset;
    }
  }
  tp.dispose();

  return EditorGutterLineLayout(
    lineHeights: heights,
    firstRowHeights: firstRows,
    singleRowHeight: singleRowHeight,
    wrapWidth: effectiveWrapWidth,
  );
}

/// Returns `true` when [label] denotes an internal compiler/engine symbol hidden from UI lists.
bool isHiddenEditorCompletionLabel(String label) {
  final trimmed = label.trim();
  if (trimmed.isEmpty) return true;
  int start = 0;
  while (start < trimmed.length) {
    final cu = trimmed.codeUnitAt(start);
    if (cu == 0x23 || cu == 0x2E || cu == 0x40 || cu == 0x3A || cu == 0x3F) {
      start++;
    } else {
      break;
    }
  }
  int end = start;
  while (end < trimmed.length) {
    final cu = trimmed.codeUnitAt(end);
    if (cu == 0x28 || cu == 0x7B || cu == 0x5B || cu == 0x3A || cu == 0x20) {
      break;
    }
    end++;
  }
  if (end <= start) return false;
  final stem = trimmed.substring(start, end);
  if (stem.startsWith('__')) return true;
  final lower = stem.toLowerCase();
  return lower == 'frozentrack' || lower == 'frozen_track';
}

/// Strips raw markdown syntax (`#` headings, backticks, `**`/`__` emphasis, and `[text](url)` links)
/// from autocomplete and hover summary strings without using regular expressions (`M40.6`).
String sanitizeEditorCompletionDetail(String raw) {
  if (raw.isEmpty) return '';
  final lines = raw.split('\n');
  bool inFence = false;
  String? fallbackHeading;
  String? chosenLine;

  for (int idx = 0; idx < lines.length; idx++) {
    final trimmed = lines[idx].trim();
    if (trimmed.startsWith('```')) {
      inFence = !inFence;
      continue;
    }
    if (inFence || trimmed.isEmpty) continue;
    if (trimmed.startsWith('#')) {
      if (fallbackHeading == null) {
        int h = 0;
        while (h < trimmed.length && trimmed.codeUnitAt(h) == 0x23) {
          h++;
        }
        fallbackHeading = trimmed.substring(h).trim();
      }
      continue;
    }
    final inlineHash = trimmed.indexOf('# ');
    if (inlineHash > 0 &&
        trimmed.startsWith('[') &&
        trimmed.substring(0, inlineHash).trim().endsWith(']')) {
      final prefixTag = trimmed.substring(0, inlineHash).trim();
      String? nextBody;
      for (int k = idx + 1; k < lines.length; k++) {
        final cand = lines[k].trim();
        if (cand.isNotEmpty &&
            !cand.startsWith('#') &&
            !cand.startsWith('```')) {
          nextBody = cand;
          break;
        }
      }
      chosenLine =
          nextBody != null
              ? '$prefixTag $nextBody'
              : '$prefixTag ${trimmed.substring(inlineHash + 2).trim()}';
      break;
    }
    chosenLine = trimmed;
    break;
  }

  final source = chosenLine ?? fallbackHeading ?? '';
  if (source.isEmpty) return '';
  final buf = StringBuffer();
  bool prevSpace = true;
  int i = 0;
  while (i < source.length) {
    final cu = source.codeUnitAt(i);
    if (cu == 0x60) {
      i++;
      continue;
    }
    if ((cu == 0x2A || cu == 0x5F) &&
        i + 1 < source.length &&
        source.codeUnitAt(i + 1) == cu) {
      i += 2;
      continue;
    }
    if (cu == 0x23 && prevSpace) {
      int j = i;
      while (j < source.length && source.codeUnitAt(j) == 0x23) {
        j++;
      }
      if (j < source.length && source.codeUnitAt(j) == 0x20) {
        i = j + 1;
        continue;
      }
    }
    if (cu == 0x5B) {
      final closeBracket = source.indexOf(']', i + 1);
      if (closeBracket > i &&
          closeBracket + 1 < source.length &&
          source.codeUnitAt(closeBracket + 1) == 0x28) {
        final closeParen = source.indexOf(')', closeBracket + 2);
        if (closeParen > closeBracket + 1) {
          final label = source.substring(i + 1, closeBracket);
          for (int k = 0; k < label.length; k++) {
            final lcu = label.codeUnitAt(k);
            if (lcu == 0x60 || lcu == 0x2A) continue;
            if (lcu <= 0x20) {
              if (!prevSpace) {
                buf.writeCharCode(0x20);
                prevSpace = true;
              }
            } else {
              buf.writeCharCode(lcu);
              prevSpace = false;
            }
          }
          i = closeParen + 1;
          continue;
        }
      }
    }
    if (cu <= 0x20) {
      if (!prevSpace) {
        buf.writeCharCode(0x20);
        prevSpace = true;
      }
    } else {
      buf.writeCharCode(cu);
      prevSpace = false;
    }
    i++;
  }
  return buf.toString().trim();
}

/// Hover documentation model rendered by [TonaCodeEditorPanel] (`M39.10`).
@immutable
class EditorHoverInfo {
  const EditorHoverInfo({
    required this.title,
    required this.contents,
    required this.line,
    required this.column,
    this.detail,
  });

  final String title;
  final String contents;
  final String? detail;
  final int line;
  final int column;
}

/// Go-to-Definition jump target inside the workspace (`M39.10`).
@immutable
class EditorDefinitionTarget {
  const EditorDefinitionTarget({
    required this.filePath,
    required this.symbol,
    required this.kind,
    required this.line,
    required this.column,
    required this.startByte,
    required this.endByte,
    required this.preview,
  });

  final String filePath;
  final String symbol;
  final String kind;
  final int line;
  final int column;
  final int startByte;
  final int endByte;
  final String preview;
}

/// Single Find match range in the editor text (`M39.10`).
@immutable
class EditorFindMatch {
  const EditorFindMatch({required this.start, required this.end});

  final int start;
  final int end;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is EditorFindMatch && other.start == start && other.end == end;

  @override
  int get hashCode => Object.hash(start, end);
}

/// Pure character-loop search finding all non-overlapping matches of [query] in [source].
List<EditorFindMatch> findAllEditorMatches(
  String source,
  String query, {
  bool caseSensitive = false,
}) {
  if (query.isEmpty || source.isEmpty || query.length > source.length) {
    return const <EditorFindMatch>[];
  }
  final haystack = caseSensitive ? source : source.toLowerCase();
  final needle = caseSensitive ? query : query.toLowerCase();
  final matches = <EditorFindMatch>[];
  int pos = 0;
  while (pos <= haystack.length - needle.length) {
    final idx = haystack.indexOf(needle, pos);
    if (idx < 0) break;
    matches.add(EditorFindMatch(start: idx, end: idx + needle.length));
    pos = idx + needle.length;
  }
  return matches;
}

bool _isIdeSymbolChar(int cu) =>
    (cu >= 0x30 && cu <= 0x39) ||
    (cu >= 0x41 && cu <= 0x5A) ||
    (cu >= 0x61 && cu <= 0x7A) ||
    cu == 0x5F ||
    cu == 0x23;

bool _isIdeIdentChar(int cu) =>
    (cu >= 0x30 && cu <= 0x39) ||
    (cu >= 0x41 && cu <= 0x5A) ||
    (cu >= 0x61 && cu <= 0x7A) ||
    cu == 0x5F;

({int start, int end, String word})? _extractSymbolAtOffset(
  String source,
  int offset,
) {
  if (source.isEmpty) return null;
  var pos = offset.clamp(0, source.length);
  if (pos == source.length && pos > 0) pos--;
  if (!_isIdeSymbolChar(source.codeUnitAt(pos)) &&
      pos > 0 &&
      _isIdeSymbolChar(source.codeUnitAt(pos - 1))) {
    pos--;
  }
  if (!_isIdeSymbolChar(source.codeUnitAt(pos))) return null;
  int start = pos;
  while (start > 0 && _isIdeSymbolChar(source.codeUnitAt(start - 1))) {
    start--;
  }
  int end = pos + 1;
  while (end < source.length && _isIdeSymbolChar(source.codeUnitAt(end))) {
    end++;
  }
  return (start: start, end: end, word: source.substring(start, end));
}

EditorDefinitionTarget? _findDefinitionInSingleFile(
  String filePath,
  String source,
  String rawSymbol,
) {
  final sym = rawSymbol.trim();
  if (sym.isEmpty || source.isEmpty) return null;
  final wantsSection = sym.startsWith('#');
  final bare = wantsSection ? sym.substring(1) : sym;
  if (bare.isEmpty) return null;
  final lines = source.split('\n');
  int lineByteOffset = 0;
  const kwPrefixes = <(String, String)>[
    ('fn ', 'function'),
    ('preset ', 'preset'),
    ('macro ', 'macro'),
    ('synth ', 'instrument'),
    ('effect ', 'effect'),
    ('sample ', 'instrument'),
    ('let ', 'binding'),
    ('const ', 'binding'),
  ];
  for (int i = 0; i < lines.length; i++) {
    final rawLine = lines[i];
    final commentPos = rawLine.indexOf('//');
    final codeLine =
        commentPos >= 0 ? rawLine.substring(0, commentPos) : rawLine;
    final trimmed = codeLine.trimLeft();
    final leadingWs = codeLine.length - trimmed.length;
    if (wantsSection) {
      final tag = '#$bare';
      final isSecDecl =
          (trimmed.startsWith('section ') &&
              trimmed.contains(tag) &&
              trimmed.contains('{')) ||
          (trimmed.startsWith(tag) &&
              trimmed.contains('{') &&
              (tag.length >= trimmed.length ||
                  !_isIdeIdentChar(trimmed.codeUnitAt(tag.length))));
      if (isSecDecl) {
        final col0 = codeLine.indexOf(tag);
        if (col0 >= 0) {
          final startByte = lineByteOffset + col0;
          return EditorDefinitionTarget(
            filePath: filePath,
            symbol: tag,
            kind: 'section',
            line: i + 1,
            column: col0 + 1,
            startByte: startByte,
            endByte: startByte + tag.length,
            preview: trimmed.trimRight(),
          );
        }
      }
      lineByteOffset += rawLine.length + 1;
      continue;
    }
    String kind = 'binding';
    String rest = trimmed;
    for (final (String pref, String k) in kwPrefixes) {
      if (trimmed.startsWith(pref)) {
        kind = k;
        rest = trimmed.substring(pref.length).trimLeft();
        break;
      }
    }
    if (rest.startsWith(bare) &&
        (bare.length >= rest.length ||
            !_isIdeIdentChar(rest.codeUnitAt(bare.length)))) {
      final afterWs = rest.substring(bare.length).trimLeft();
      final isDecl =
          (afterWs.startsWith('=') && !afterWs.startsWith('==')) ||
          ((kind == 'function' || kind == 'preset' || kind == 'macro') &&
              afterWs.startsWith('('));
      if (isDecl) {
        final col0 = codeLine.indexOf(bare, leadingWs);
        final resolvedCol = col0 >= 0 ? col0 : leadingWs;
        final startByte = lineByteOffset + resolvedCol;
        return EditorDefinitionTarget(
          filePath: filePath,
          symbol: bare,
          kind: kind,
          line: i + 1,
          column: resolvedCol + 1,
          startByte: startByte,
          endByte: startByte + bare.length,
          preview: trimmed.trimRight(),
        );
      }
    }
    lineByteOffset += rawLine.length + 1;
  }
  return null;
}

/// Computes live per-file syntax diagnostics for `tracks/*.tona` stem buffers (`M40.8f`).
List<TonaDiagnostic> computeTonaTrackFileDiagnostics(String source) {
  if (source.trim().isEmpty) return const <TonaDiagnostic>[];
  final out = <TonaDiagnostic>[];
  final stack = <({int ch, int line, int col})>[];
  int line = 1;
  int col = 1;
  bool inString = false;
  int strStartLine = 1;
  int strStartCol = 1;
  bool inLineComment = false;
  for (int i = 0; i < source.length; i++) {
    final cu = source.codeUnitAt(i);
    if (cu == 0x0A) {
      if (inString) {
        out.add(
          TonaDiagnostic(
            message: 'Unterminated string literal',
            line: strStartLine,
            column: strStartCol,
            severity: 'error',
            suggestion: 'Add a closing quote `"`',
          ),
        );
        inString = false;
      }
      inLineComment = false;
      line++;
      col = 1;
      continue;
    }
    if (inLineComment) {
      col++;
      continue;
    }
    if (inString) {
      if (cu == 0x5C && i + 1 < source.length) {
        i++;
        col += 2;
        continue;
      }
      if (cu == 0x22) {
        inString = false;
      }
      col++;
      continue;
    }
    if (cu == 0x2F &&
        i + 1 < source.length &&
        source.codeUnitAt(i + 1) == 0x2F) {
      inLineComment = true;
      col++;
      continue;
    }
    if (cu == 0x22) {
      inString = true;
      strStartLine = line;
      strStartCol = col;
      col++;
      continue;
    }
    if (cu == 0x28 || cu == 0x5B || cu == 0x7B) {
      stack.add((ch: cu, line: line, col: col));
    } else if (cu == 0x29 || cu == 0x5D || cu == 0x7D) {
      final expectedOpen = cu == 0x29 ? 0x28 : (cu == 0x5D ? 0x5B : 0x7B);
      if (stack.isEmpty || stack.last.ch != expectedOpen) {
        out.add(
          TonaDiagnostic(
            message: 'Unmatched closing `${String.fromCharCode(cu)}`',
            line: line,
            column: col,
            severity: 'error',
            suggestion: 'Check matching brackets or parentheses',
          ),
        );
      } else {
        stack.removeLast();
      }
    }
    col++;
  }
  if (inString) {
    out.add(
      TonaDiagnostic(
        message: 'Unterminated string literal',
        line: strStartLine,
        column: strStartCol,
        severity: 'error',
        suggestion: 'Add a closing quote `"`',
      ),
    );
  }
  for (final open in stack) {
    final closeChar = open.ch == 0x28 ? ')' : (open.ch == 0x5B ? ']' : '}');
    out.add(
      TonaDiagnostic(
        message:
            'Unclosed `${String.fromCharCode(open.ch)}` (missing `$closeChar`)',
        line: open.line,
        column: open.col,
        severity: 'error',
        suggestion: 'Add `$closeChar`',
      ),
    );
  }
  return out;
}

extension _TonaCodeEditorTrackDiagnosticsExt on _TonaCodeEditorPanelState {
  List<TonaDiagnostic> _resolveActiveFileDiagnostics() {
    final c = widget.controller;
    if (c.activeTrackFile == 'main.tona') {
      return c.lens.diagnostics;
    }
    final activeFile = c.activeTrackFile;
    final scopedFromLens = <TonaDiagnostic>[
      for (final d in c.lens.diagnostics)
        if (d.message.contains(activeFile)) d,
    ];
    final localDiags = computeTonaTrackFileDiagnostics(c.activeFileSourceCode);
    if (scopedFromLens.isEmpty) return localDiags;
    return <TonaDiagnostic>[...scopedFromLens, ...localDiags];
  }
}
