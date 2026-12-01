/// Pure rules deciding when the code editor opens its completion popup while typing.
library;

/// Why the popup opened for the text before the cursor.
enum AutocompleteTriggerReason {
  /// A word prefix long enough (or a `#tag` / `.method` sigil) was typed.
  wordPrefix,

  /// The cursor sits on the right-hand side of `name = ` (node declaration).
  assignmentValue,

  /// The cursor sits right after `(` or `,` inside an open call.
  callArgument,
}

/// Decides whether typing at a cursor position should open the completion popup.
abstract final class AutocompleteTrigger {
  /// Minimum length of a bare word before completions open on their own.
  static const int minWordPrefixLength = 2;

  /// Sigils that open completions after a single character (`#saw`, `.lpf`).
  static const List<String> instantSigils = <String>['#', '.'];

  static const int _lineFeed = 0x0A;
  static const int _openParen = 0x28;
  static const int _closeParen = 0x29;
  static const int _comma = 0x2C;
  static const int _equals = 0x3D;

  static bool _isAsciiWhitespace(int cu) =>
      cu == 0x20 ||
      cu == 0x09 ||
      cu == 0x0A ||
      cu == 0x0B ||
      cu == 0x0C ||
      cu == 0x0D;

  static bool _isIdentStartCodeUnit(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) || (cu >= 0x61 && cu <= 0x7A) || cu == 0x5F;

  static bool _isAsciiDigitCodeUnit(int cu) => cu >= 0x30 && cu <= 0x39;

  static bool _isIdentPartCodeUnit(int cu) =>
      _isIdentStartCodeUnit(cu) || _isAsciiDigitCodeUnit(cu);

  static bool _isWordCodeUnit(int cu) =>
      _isIdentPartCodeUnit(cu) || cu == 0x23 || cu == 0x2E;

  static bool _isNumericTokenChar(int cu) =>
      _isIdentPartCodeUnit(cu) || cu == 0x2E || cu == 0x25;

  /// Returns `true` when the token immediately preceding [cursor] is a numeric literal
  /// (`122`, `0.5`, `.5`) or numeric+unit literal (`120bpm`, `800hz`, `-6db`, `4bars`).
  /// Implemented purely with ASCII code-unit checks (`0` regular expressions, `M41.10b`).
  static bool isNumericOrUnitLiteralBeforeCursor(String text, int cursor) {
    final safeCursor = cursor.clamp(0, text.length);
    if (safeCursor <= 0) return false;
    int start = safeCursor;
    while (start > 0 && _isNumericTokenChar(text.codeUnitAt(start - 1))) {
      start--;
    }
    if (start == safeCursor) return false;
    var effectiveStart = start;
    if (effectiveStart > 0) {
      final signCu = text.codeUnitAt(effectiveStart - 1);
      if (signCu == 0x2D || signCu == 0x2B) {
        final beforeSign =
            effectiveStart >= 2 ? text.codeUnitAt(effectiveStart - 2) : 0x20;
        if (_isAsciiWhitespace(beforeSign) ||
            beforeSign == 0x3A ||
            beforeSign == _openParen ||
            beforeSign == _comma ||
            beforeSign == _equals ||
            beforeSign == 0x5B) {
          effectiveStart--;
        }
      }
    }
    int pos = effectiveStart;
    if (pos < safeCursor &&
        (text.codeUnitAt(pos) == 0x2D || text.codeUnitAt(pos) == 0x2B)) {
      pos++;
    }
    if (pos >= safeCursor) return false;
    final first = text.codeUnitAt(pos);
    if (_isAsciiDigitCodeUnit(first)) {
      return true;
    }
    if (first == 0x2E &&
        pos + 1 < safeCursor &&
        _isAsciiDigitCodeUnit(text.codeUnitAt(pos + 1))) {
      return true;
    }
    return false;
  }

  static String? _matchAssignmentBinding(String linePrefix) {
    final len = linePrefix.length;
    int i = 0;
    while (i < len && _isAsciiWhitespace(linePrefix.codeUnitAt(i))) {
      i++;
    }
    if (linePrefix.startsWith('let', i) &&
        i + 3 < len &&
        _isAsciiWhitespace(linePrefix.codeUnitAt(i + 3))) {
      int afterLet = i + 3;
      while (afterLet < len &&
          _isAsciiWhitespace(linePrefix.codeUnitAt(afterLet))) {
        afterLet++;
      }
      if (afterLet < len &&
          _isIdentStartCodeUnit(linePrefix.codeUnitAt(afterLet))) {
        i = afterLet;
      }
    }
    if (i >= len || !_isIdentStartCodeUnit(linePrefix.codeUnitAt(i))) {
      return null;
    }
    final identStart = i;
    while (i < len && _isIdentPartCodeUnit(linePrefix.codeUnitAt(i))) {
      i++;
    }
    final identEnd = i;
    while (i < len && _isAsciiWhitespace(linePrefix.codeUnitAt(i))) {
      i++;
    }
    if (i >= len || linePrefix.codeUnitAt(i) != _equals) {
      return null;
    }
    i++;
    if (i < len && linePrefix.codeUnitAt(i) == _equals) {
      return null;
    }
    while (i < len && _isAsciiWhitespace(linePrefix.codeUnitAt(i))) {
      i++;
    }
    if (i < len && !_isIdentStartCodeUnit(linePrefix.codeUnitAt(i))) {
      return null;
    }
    while (i < len && _isIdentPartCodeUnit(linePrefix.codeUnitAt(i))) {
      i++;
    }
    return i == len ? linePrefix.substring(identStart, identEnd) : null;
  }

  static bool _endsAfterCallArgumentSeparator(String linePrefix) {
    int i = linePrefix.length - 1;
    while (i >= 0 && _isAsciiWhitespace(linePrefix.codeUnitAt(i))) {
      i--;
    }
    if (i < 0) return false;
    final cu = linePrefix.codeUnitAt(i);
    return cu == _openParen || cu == _comma;
  }

  /// Returns the identifier / `#tag` / `.method` prefix ending at [cursor].
  static String wordPrefixBeforeCursor(String text, int cursor) {
    final safeCursor = cursor.clamp(0, text.length);
    int start = safeCursor;
    while (start > 0 && _isWordCodeUnit(text.codeUnitAt(start - 1))) {
      start--;
    }
    return text.substring(start, safeCursor);
  }

  /// Returns the text of the current line up to [cursor].
  static String linePrefixBeforeCursor(String text, int cursor) {
    final safeCursor = cursor.clamp(0, text.length);
    int start = safeCursor;
    while (start > 0 && text.codeUnitAt(start - 1) != _lineFeed) {
      start--;
    }
    return text.substring(start, safeCursor);
  }

  static bool _hasUnclosedParen(String linePrefix) {
    int depth = 0;
    for (int i = 0; i < linePrefix.length; i++) {
      final cu = linePrefix.codeUnitAt(i);
      if (cu == _openParen) {
        depth++;
      } else if (cu == _closeParen && depth > 0) {
        depth--;
      }
    }
    return depth > 0;
  }

  /// Name declared by `[let] name = ` when [cursor] sits on its right-hand side, else `null`.
  static String? assignmentBindingAt(String text, int cursor) =>
      _matchAssignmentBinding(linePrefixBeforeCursor(text, cursor));

  /// Returns why the popup should open at [cursor] in [text], or `null` to keep it hidden.
  static AutocompleteTriggerReason? reasonAt(String text, int cursor) {
    if (isNumericOrUnitLiteralBeforeCursor(text, cursor)) {
      return null;
    }
    if (assignmentBindingAt(text, cursor) != null) {
      return AutocompleteTriggerReason.assignmentValue;
    }
    final linePrefix = linePrefixBeforeCursor(text, cursor);
    if (_endsAfterCallArgumentSeparator(linePrefix) &&
        _hasUnclosedParen(linePrefix)) {
      return AutocompleteTriggerReason.callArgument;
    }
    final prefix = wordPrefixBeforeCursor(text, cursor);
    if (prefix.isNotEmpty) {
      final firstCu = prefix.codeUnitAt(0);
      if (firstCu >= 0x30 && firstCu <= 0x39) {
        return null;
      }
    }
    final opensOnWord =
        prefix.length >= minWordPrefixLength ||
        instantSigils.any(prefix.startsWith) ||
        prefix.endsWith('.');
    return (prefix.isNotEmpty && opensOnWord)
        ? AutocompleteTriggerReason.wordPrefix
        : null;
  }

  /// Whether the popup should be visible after an edit leaving the cursor at [cursor].
  static bool shouldOpen(String text, int cursor) =>
      reasonAt(text, cursor) != null;

  /// Canonical FX chain methods (`label`, `detail`) offered immediately on `.` before WASM responds.
  static const List<(String, String)> canonicalDotMethodSpecs =
      <(String, String)>[
        ('lpf', 'Add low-pass filter (e.g. .lpf(1400hz, res: 0.3))'),
        ('hpf', 'Add high-pass filter (e.g. .hpf(80hz))'),
        ('gain', 'Set output gain level (e.g. .gain(-6db))'),
        ('reverb', 'Add stereo reverb effect'),
        ('delay', 'Add tempo-synced stereo delay effect'),
        ('chorus', 'Add stereo chorus modulation'),
        ('comp', 'Add dynamics compressor'),
        ('eq', 'Add parametric equalizer'),
        ('drive', 'Add overdrive saturation'),
        ('tape', 'Add analog tape warmth saturation'),
        ('duck', 'Sidechain duck against trigger'),
        ('limiter', 'Add peak limiter'),
      ];
}
