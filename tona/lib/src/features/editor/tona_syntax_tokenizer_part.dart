part of 'tona_code_editor_panel.dart';

class _TonaLexicalTokenizer {
  const _TonaLexicalTokenizer._();

  static const Set<String> keywords = <String>{
    'bpm',
    'root',
    'scale',
    'filter',
    'sample',
    'fn',
    'loop',
    'every',
    'return',
    'module',
    'use',
    'alias',
    'from',
    'as',
    'seq',
    'song',
    'mix',
    'live',
    'import',
    'export',
    'preset',
    'macro',
    'kit',
    'meter',
    'swing',
    'groove',
    'harmony',
    'over',
    'at',
    'last',
    'pickup',
  };

  static const Set<String> numberUnits = <String>{
    'bar',
    'bars',
    'beat',
    'beats',
    'hz',
    'khz',
    'ms',
    's',
    'db',
    'semitone',
    'semitones',
    'octave',
    'octaves',
    'st',
    'bpm',
    'cents',
  };

  static bool isDigit(int c) => c >= 0x30 && c <= 0x39;
  static bool isIdentStart(int c) =>
      (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || c == 0x5F;
  static bool isIdentPart(int c) =>
      isIdentStart(c) || isDigit(c) || c == 0x23 || c == 0x62;

  static bool isNoteToken(String word) {
    if (word.length < 2) return false;
    final c0 = word.codeUnitAt(0);
    if (c0 < 0x41 || c0 > 0x47) return false;
    int idx = 1;
    if (idx < word.length) {
      final acc = word.codeUnitAt(idx);
      if (acc == 0x23 || acc == 0x62 || acc == 0x73 || acc == 0x53) {
        idx++;
      }
    }
    if (idx < word.length && word.codeUnitAt(idx) == 0x2D) {
      idx++;
    }
    if (idx >= word.length) return false;
    final oct = word.codeUnitAt(idx);
    if (oct < 0x30 || oct > 0x38) return false;
    idx++;
    while (idx < word.length) {
      final mod = word.codeUnitAt(idx);
      idx++;
      if (mod == 0x7E) {
        continue;
      } else if (mod == 0x3A || mod == 0x40 || mod == 0x3F) {
        final start = idx;
        while (idx < word.length &&
            (isDigit(word.codeUnitAt(idx)) || word.codeUnitAt(idx) == 0x2E)) {
          idx++;
        }
        if (idx == start) return false;
        if (mod == 0x3A) {
          while (idx < word.length && isIdentStart(word.codeUnitAt(idx))) {
            idx++;
          }
        }
      } else if (mod == 0x2A) {
        final start = idx;
        while (idx < word.length && isDigit(word.codeUnitAt(idx))) {
          idx++;
        }
        if (idx == start) return false;
      } else {
        return false;
      }
    }
    return true;
  }

  static bool isDrumHitToken(String word) {
    if (word.isEmpty) return false;
    final c0 = word.codeUnitAt(0);
    if (c0 != 0x78 && c0 != 0x58 && c0 != 0x6F && c0 != 0x4F) return false;
    if (word.length == 1) return true;
    if (word.codeUnitAt(1) != 0x2A || word.length < 3) return false;
    for (int i = 2; i < word.length; i++) {
      if (!isDigit(word.codeUnitAt(i))) return false;
    }
    return true;
  }

  static bool isNumberUnitToken(String slice) {
    if (slice.isEmpty) return false;
    int idx = 0;
    if (slice.codeUnitAt(0) == 0x2D) idx++;
    final intStart = idx;
    while (idx < slice.length && isDigit(slice.codeUnitAt(idx))) {
      idx++;
    }
    if (idx == intStart) return false;
    if (idx == slice.length) return true;
    if (slice.codeUnitAt(idx) == 0x2E &&
        idx + 1 < slice.length &&
        isDigit(slice.codeUnitAt(idx + 1))) {
      idx++;
      while (idx < slice.length && isDigit(slice.codeUnitAt(idx))) {
        idx++;
      }
      if (idx == slice.length) return true;
    }
    final unit =
        (slice.codeUnitAt(idx) == 0x2E
                ? slice.substring(idx + 1)
                : slice.substring(idx))
            .toLowerCase();
    return numberUnits.contains(unit);
  }

  static bool _isEscapedAt(String line, int index) {
    int backslashes = 0;
    int k = index;
    while (k > 0 && line.codeUnitAt(k - 1) == 0x5C) {
      backslashes++;
      k--;
    }
    return backslashes.isOdd;
  }

  static int? _tripleQuoteUnitAt(String line, int index) {
    if (index + 2 >= line.length || _isEscapedAt(line, index)) return null;
    final ch = line.codeUnitAt(index);
    if ((ch == 0x22 || ch == 0x27) &&
        line.codeUnitAt(index + 1) == ch &&
        line.codeUnitAt(index + 2) == ch) {
      return ch;
    }
    return null;
  }

  static List<SemanticToken> tokenizeSource(String source) {
    if (source.isEmpty) return const <SemanticToken>[];
    final tokens = <SemanticToken>[];
    final lines = source.split('\n');
    int bracketDepth = 0;
    int? activeTripleQuote;

    for (int lineIdx = 0; lineIdx < lines.length; lineIdx++) {
      final line = lines[lineIdx];
      final lineNum = lineIdx + 1;
      int i = 0;
      final n = line.length;

      if (activeTripleQuote != null) {
        int end = 0;
        while (end < n) {
          if (_tripleQuoteUnitAt(line, end) == activeTripleQuote) {
            end += 3;
            activeTripleQuote = null;
            break;
          }
          end++;
        }
        if (end > 0) {
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: 1,
              length: end,
              kind: SemanticTokenKind.string,
            ),
          );
        }
        i = end;
      }

      while (i < n) {
        final ch = line.codeUnitAt(i);
        if (ch == 0x20 || ch == 0x09 || ch == 0x0D) {
          i++;
          continue;
        }
        if (ch == 0x2F && i + 1 < n && line.codeUnitAt(i + 1) == 0x2F) {
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: n - i,
              kind: SemanticTokenKind.comment,
            ),
          );
          break;
        }
        final tripleQuote = _tripleQuoteUnitAt(line, i);
        if (tripleQuote != null) {
          int end = i + 3;
          bool closed = false;
          while (end < n) {
            if (_tripleQuoteUnitAt(line, end) == tripleQuote) {
              end += 3;
              closed = true;
              break;
            }
            end++;
          }
          if (!closed) {
            activeTripleQuote = tripleQuote;
          }
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: end - i,
              kind: SemanticTokenKind.string,
            ),
          );
          i = end;
          continue;
        }
        if (ch == 0x22 || ch == 0x27) {
          int end = i + 1;
          while (end < n) {
            if (line.codeUnitAt(end) == ch && !_isEscapedAt(line, end)) {
              end++;
              break;
            }
            end++;
          }
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: end - i,
              kind: SemanticTokenKind.string,
            ),
          );
          i = end;
          continue;
        }
        if (ch == 0x5B) {
          bracketDepth++;
          i++;
          continue;
        }
        if (ch == 0x5D) {
          if (bracketDepth > 0) bracketDepth--;
          i++;
          continue;
        }
        if (ch == 0x23) {
          int end = i + 1;
          while (end < n && isIdentPart(line.codeUnitAt(end))) {
            end++;
          }
          if (end > i + 1) {
            tokens.add(
              SemanticToken(
                line: lineNum,
                column: i + 1,
                length: end - i,
                kind: SemanticTokenKind.tag,
              ),
            );
            i = end;
            continue;
          }
        }
        if (ch == 0x40 && i + 1 < n && isDigit(line.codeUnitAt(i + 1))) {
          int end = i + 1;
          while (end < n &&
              (isDigit(line.codeUnitAt(end)) || line.codeUnitAt(end) == 0x2E)) {
            end++;
          }
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: end - i,
              kind: SemanticTokenKind.number,
            ),
          );
          i = end;
          continue;
        }
        if ((ch == 0x2D || ch == 0x7E) &&
            i + 1 < n &&
            line.codeUnitAt(i + 1) == 0x3E) {
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: 2,
              kind: SemanticTokenKind.operatorToken,
            ),
          );
          i += 2;
          continue;
        }
        if (ch == 0x3E || ch == 0x3D) {
          tokens.add(
            SemanticToken(
              line: lineNum,
              column: i + 1,
              length: 1,
              kind: SemanticTokenKind.operatorToken,
            ),
          );
          i++;
          continue;
        }
        if (isDigit(ch) ||
            (ch == 0x2D && i + 1 < n && isDigit(line.codeUnitAt(i + 1)))) {
          int end = i + 1;
          while (end < n &&
              (isIdentPart(line.codeUnitAt(end)) ||
                  line.codeUnitAt(end) == 0x2E)) {
            end++;
          }
          final slice = line.substring(i, end);
          if (isNumberUnitToken(slice)) {
            tokens.add(
              SemanticToken(
                line: lineNum,
                column: i + 1,
                length: end - i,
                kind: SemanticTokenKind.number,
              ),
            );
            i = end;
            continue;
          }
        }
        if (isIdentStart(ch)) {
          final prevCh = i > 0 ? line.codeUnitAt(i - 1) : 0;
          int end = i + 1;
          while (end < n) {
            final cu = line.codeUnitAt(end);
            if (isIdentPart(cu)) {
              end++;
              continue;
            }
            if (cu == 0x7E &&
                (end + 1 >= n || line.codeUnitAt(end + 1) != 0x3E)) {
              end++;
              continue;
            }
            if ((bracketDepth > 0 || isNoteToken(line.substring(i, end))) &&
                (cu == 0x2A ||
                    cu == 0x3A ||
                    cu == 0x40 ||
                    cu == 0x3F ||
                    cu == 0x2E)) {
              end++;
              continue;
            }
            break;
          }
          final word = line.substring(i, end);
          int afterWs = end;
          while (afterWs < n && line.codeUnitAt(afterWs) == 0x20) {
            afterWs++;
          }
          final nextCh = afterWs < n ? line.codeUnitAt(afterWs) : 0;

          final SemanticTokenKind kind;
          if (bracketDepth > 0 && isDrumHitToken(word)) {
            kind = SemanticTokenKind.note;
          } else if (isNoteToken(word)) {
            kind = SemanticTokenKind.note;
          } else if (keywords.contains(word)) {
            kind = SemanticTokenKind.keyword;
          } else if (ch >= 0x41 && ch <= 0x5A) {
            kind = SemanticTokenKind.type;
          } else if (nextCh == 0x3A) {
            kind = SemanticTokenKind.property;
          } else if (prevCh == 0x2E || nextCh == 0x28) {
            kind = SemanticTokenKind.functionToken;
          } else {
            kind = SemanticTokenKind.variable;
          }

          if (kind != SemanticTokenKind.variable) {
            tokens.add(
              SemanticToken(
                line: lineNum,
                column: i + 1,
                length: end - i,
                kind: kind,
              ),
            );
          }
          i = end;
          continue;
        }
        i++;
      }
    }
    return tokens;
  }
}
