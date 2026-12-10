part of 'tona_code_editor_panel.dart';

/// Height of one row in the floating completion list.
const double _completionRowExtent = 24.0;

/// Rows visible before the completion list starts scrolling.
const int _maxVisibleCompletionRows = 6;

/// Vertical padding above and below the completion rows.
const double _completionListVerticalPadding = 2.0;

extension _TonaCodeEditorAutocompleteAndActionsExt
    on _TonaCodeEditorPanelState {
  static const Map<String, String> _autoClosePairs = <String, String>{
    '{': '}',
    '[': ']',
    '(': ')',
    '"': '"',
  };

  /// ASCII code unit for `'0'`, used to detect numeric/unit tokens before cursor.
  static const int _asciiDigitZero = 0x30;

  /// ASCII code unit for `'9'`, used to detect numeric/unit tokens before cursor.
  static const int _asciiDigitNine = 0x39;

  void _updateAutocompleteVisibilityOnEdit(String text, int cursor) {
    _autocompletePopupVisible = AutocompleteTrigger.shouldOpen(text, cursor);
    _selectedCompletionIndex = 0;
    _scrollSelectedCompletionIntoView();
  }

  /// Keeps the keyboard-selected completion row inside the scrollable popup viewport.
  void _scrollSelectedCompletionIntoView() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_autocompleteListScroll.hasClients) return;
      final position = _autocompleteListScroll.position;
      final rowTop = _selectedCompletionIndex * _completionRowExtent;
      final rowBottom = rowTop + _completionRowExtent;
      final viewportHeight = position.viewportDimension;
      final double target;
      if (rowTop < position.pixels) {
        target = rowTop;
      } else if (rowBottom > position.pixels + viewportHeight) {
        target = rowBottom - viewportHeight;
      } else {
        return;
      }
      _autocompleteListScroll.jumpTo(
        target.clamp(position.minScrollExtent, position.maxScrollExtent),
      );
    });
  }

  void _moveCompletionSelection(int delta, int completionCount) {
    _rebuildEditor(() {
      _selectedCompletionIndex =
          (_selectedCompletionIndex + delta + completionCount) %
          completionCount;
    });
    _scrollSelectedCompletionIntoView();
  }

  void _ensureCaretLineVisible() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_editorVerticalScroll.hasClients) return;
      final text = _textController.text;
      final sel = _textController.selection;
      final cursor =
          sel.isValid
              ? sel.baseOffset.clamp(0, text.length)
              : widget.controller.cursorByteOffset.clamp(0, text.length);
      int lineZero = 0;
      for (int i = 0; i < cursor; i++) {
        if (text.codeUnitAt(i) == 0x0A) lineZero++;
      }
      final layout = _cachedGutterLayout;
      final rowH =
          (layout != null && layout.singleRowHeight > 0.0)
              ? layout.singleRowHeight
              : (widget.controller.preferencesVm.editorFontSize * 1.4);
      final caretBottom =
          6.0 +
          (layout != null
              ? layout.topOffsetForLine(lineZero + 1)
              : (lineZero + 1) * rowH) +
          rowH;
      final pos = _editorVerticalScroll.position;
      if (caretBottom > pos.pixels + pos.viewportDimension) {
        final target = (caretBottom - pos.viewportDimension).clamp(
          pos.minScrollExtent,
          pos.maxScrollExtent,
        );
        _editorVerticalScroll.jumpTo(target);
        _syncGutterScroll();
      }
    });
  }

  void _applyEditorEdit(String newText, int newCursorOffset) {
    _compileDebounceTimer?.cancel();
    _compileDebounceTimer = null;
    _pendingDebouncedCode = null;
    final clampedCursor = newCursorOffset.clamp(0, newText.length);
    _lastSeenFieldText = newText;
    _cachedLineCount = _TonaCodeEditorPanelState._countLines(newText);
    _internalChange = true;
    _textController.value = TextEditingValue(
      text: newText,
      selection: TextSelection.collapsed(offset: clampedCursor),
    );
    widget.controller.updateActiveFileSourceCode(newText, quantized: true);
    widget.controller.updateCursorOffset(
      clampedCursor,
      sourceOverride: newText,
    );
    _updateAutocompleteVisibilityOnEdit(newText, clampedCursor);
    _internalChange = false;
    _ensureCaretLineVisible();
    _rebuildEditor();
  }

  void _acceptCompletion(TouchCompletionItem item) {
    _compileDebounceTimer?.cancel();
    _compileDebounceTimer = null;
    _pendingDebouncedCode = null;
    _autocompletePopupVisible = false;
    _selectedCompletionIndex = 0;
    final currentText = _textController.text;
    final currentCursor =
        _textController.selection.isValid
            ? _textController.selection.baseOffset.clamp(0, currentText.length)
            : widget.controller.cursorByteOffset.clamp(0, currentText.length);
    _internalChange = true;
    if (currentText != widget.controller.activeFileSourceCode) {
      widget.controller.updateActiveFileSourceCode(
        currentText,
        quantized: true,
      );
    }
    widget.controller.updateCursorOffset(
      currentCursor,
      sourceOverride: currentText,
    );
    widget.controller.applyCompletionItem(item);
    final appliedText = widget.controller.activeFileSourceCode;
    final appliedCursor = widget.controller.cursorByteOffset.clamp(
      0,
      appliedText.length,
    );
    _lastSeenFieldText = appliedText;
    _cachedLineCount = _TonaCodeEditorPanelState._countLines(appliedText);
    _textController.value = TextEditingValue(
      text: appliedText,
      selection: TextSelection.collapsed(offset: appliedCursor),
    );
    _internalChange = false;
    _ensureCaretLineVisible();
    _rebuildEditor();
  }

  List<TouchCompletionItem> _filteredPopupCompletions() {
    final rawNonBanned = widget.controller.completions
        .where(
          (TouchCompletionItem item) =>
              !TouchAutocompleteBar._bannedAppendixBTokens.contains(
                item.label,
              ) &&
              !isHiddenEditorCompletionLabel(item.label),
        )
        .map(
          (TouchCompletionItem item) => TouchCompletionItem(
            label: item.label,
            kind: item.kind,
            detail: sanitizeEditorCompletionDetail(item.detail),
          ),
        )
        .toList(growable: false);
    final pascalNorms = <String>{
      for (final item in rawNonBanned)
        if (item.label.isNotEmpty &&
            item.label.codeUnitAt(0) >= 0x41 &&
            item.label.codeUnitAt(0) <= 0x5A)
          TouchAutocompleteBar._normalizeAlphaNumLower(item.label),
    };
    final activeInstIds = <String>{
      for (final inst in widget.controller.lens.instruments) inst.instrumentId,
    };
    final sourceCode = widget.controller.activeFileSourceCode;
    final seenDedupeKeys = <String>{};
    final nonBanned = rawNonBanned
        .where((TouchCompletionItem item) {
          final lbl = item.label;
          if (lbl.isEmpty) return false;
          final c0 = lbl.codeUnitAt(0);
          if (c0 >= 0x61 &&
              c0 <= 0x7A &&
              lbl.contains('_') &&
              pascalNorms.contains(
                TouchAutocompleteBar._normalizeAlphaNumLower(lbl),
              )) {
            return false;
          }
          if ((item.kind == 'variable' || lbl == 'pops' || lbl == 'pop') &&
              !activeInstIds.contains(lbl) &&
              !TouchAutocompleteBar._containsIdentifierInSource(
                sourceCode,
                lbl,
              )) {
            return false;
          }
          final dedupeKey =
              item.kind.toLowerCase() == 'glyph' ? lbl : lbl.toLowerCase();
          return seenDedupeKeys.add(dedupeKey);
        })
        .toList(growable: false);
    if (nonBanned.isEmpty) return nonBanned;
    final cursor =
        _textController.selection.isValid
            ? _textController.selection.baseOffset.clamp(
              0,
              _textController.text.length,
            )
            : 0;
    final rawPrefix = AutocompleteTrigger.wordPrefixBeforeCursor(
      _textController.text,
      cursor,
    );
    final lastDotIdx = rawPrefix.lastIndexOf('.');
    if (rawPrefix.isNotEmpty && !rawPrefix.endsWith('.')) {
      final matchPrefix =
          (lastDotIdx >= 0 ? rawPrefix.substring(lastDotIdx + 1) : rawPrefix)
              .toLowerCase();
      final startsWithAsciiDigit =
          matchPrefix.isNotEmpty &&
          matchPrefix.codeUnitAt(0) >= _asciiDigitZero &&
          matchPrefix.codeUnitAt(0) <= _asciiDigitNine;
      if (matchPrefix.isNotEmpty && !startsWithAsciiDigit) {
        String cleanLabel(String raw) =>
            (raw.startsWith('.') && lastDotIdx >= 0 ? raw.substring(1) : raw)
                .toLowerCase();
        final exact = <TouchCompletionItem>[];
        final prefix = <TouchCompletionItem>[];
        final contains = <TouchCompletionItem>[];
        for (final item in nonBanned) {
          final norm = cleanLabel(item.label);
          final stem =
              norm.endsWith(':') ? norm.substring(0, norm.length - 1) : norm;
          if (stem == matchPrefix || norm == matchPrefix) {
            exact.add(item);
          } else if (norm.startsWith(matchPrefix)) {
            prefix.add(item);
          } else if (norm.contains(matchPrefix)) {
            contains.add(item);
          }
        }
        return <TouchCompletionItem>[...exact, ...prefix, ...contains];
      }
    }
    return nonBanned;
  }

  KeyEventResult _handleEditorKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final isCtrlOrMeta =
        HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed;
    final isShift = HardwareKeyboard.instance.isShiftPressed;
    final key = event.logicalKey;
    final completions = _filteredPopupCompletions();

    if (isCtrlOrMeta && key == LogicalKeyboardKey.keyI) {
      _openInlineAgentPrompt();
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta && key == LogicalKeyboardKey.space) {
      final cursor = _textController.selection.baseOffset.clamp(
        0,
        _textController.text.length,
      );
      widget.controller.refreshCompletions(
        cursor,
        sourceOverride: _textController.text,
      );
      _rebuildEditor(() {
        _autocompletePopupVisible = true;
        _selectedCompletionIndex = 0;
      });
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta &&
        !isShift &&
        !HardwareKeyboard.instance.isAltPressed &&
        key == LogicalKeyboardKey.keyS) {
      _flushDebouncedCompile(quantized: false);
      unawaited(widget.controller.saveProject());
      return KeyEventResult.handled;
    }
    if (isShift &&
        (HardwareKeyboard.instance.isAltPressed || isCtrlOrMeta) &&
        key == LogicalKeyboardKey.keyF) {
      _flushDebouncedCompile(quantized: true);
      widget.controller.formatScript();
      return KeyEventResult.handled;
    }
    if (HardwareKeyboard.instance.isAltPressed &&
        !isCtrlOrMeta &&
        !isShift &&
        key == LogicalKeyboardKey.keyZ) {
      _rebuildEditor(() => _wordWrapEnabled = !_wordWrapEnabled);
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta && key == LogicalKeyboardKey.slash) {
      _toggleLineComment();
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta && key == LogicalKeyboardKey.keyD) {
      _duplicateSelectionOrLine();
      return KeyEventResult.handled;
    }

    if (_autocompletePopupVisible &&
        (key == LogicalKeyboardKey.home ||
            key == LogicalKeyboardKey.end ||
            key == LogicalKeyboardKey.arrowLeft ||
            key == LogicalKeyboardKey.arrowRight ||
            key == LogicalKeyboardKey.pageUp ||
            key == LogicalKeyboardKey.pageDown)) {
      _rebuildEditor(() => _autocompletePopupVisible = false);
      return KeyEventResult.ignored;
    }

    if (_autocompletePopupVisible && key == LogicalKeyboardKey.escape) {
      _rebuildEditor(() => _autocompletePopupVisible = false);
      return KeyEventResult.handled;
    }

    if (_autocompletePopupVisible && completions.isNotEmpty) {
      if (key == LogicalKeyboardKey.arrowDown) {
        _moveCompletionSelection(1, completions.length);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.arrowUp) {
        _moveCompletionSelection(-1, completions.length);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.enter ||
          key == LogicalKeyboardKey.numpadEnter ||
          (key == LogicalKeyboardKey.tab && !isShift)) {
        final idx = _selectedCompletionIndex.clamp(0, completions.length - 1);
        _acceptCompletion(completions[idx]);
        return KeyEventResult.handled;
      }
    }

    if (key == LogicalKeyboardKey.tab) {
      _indentOrOutdentSelection(outdent: isShift);
      return KeyEventResult.handled;
    }

    if ((key == LogicalKeyboardKey.enter ||
            key == LogicalKeyboardKey.numpadEnter) &&
        !isCtrlOrMeta &&
        !isShift) {
      if (_handleSmartEnter()) {
        return KeyEventResult.handled;
      }
    }

    final ch = event.character;
    if (!isCtrlOrMeta && ch != null && ch.length == 1) {
      if (_handleAutoPairOrSkipChar(ch)) {
        return KeyEventResult.handled;
      }
    }

    return KeyEventResult.ignored;
  }

  bool _handleSmartEnter() {
    final sel = _textController.selection;
    if (!sel.isValid || !sel.isCollapsed) return false;
    final text = _textController.text;
    final cursor = sel.baseOffset.clamp(0, text.length);
    final lineStart = text.lastIndexOf('\n', math.max(0, cursor - 1)) + 1;
    final lineBeforeCursor = text.substring(lineStart, cursor);
    int indentLen = 0;
    while (indentLen < lineBeforeCursor.length) {
      final cu = lineBeforeCursor.codeUnitAt(indentLen);
      if (cu != 0x20 && cu != 0x09) break;
      indentLen++;
    }
    final baseIndent = lineBeforeCursor.substring(0, indentLen);
    final trimmedBefore = lineBeforeCursor.trimRight();
    final opensBlock =
        trimmedBefore.endsWith('{') ||
        trimmedBefore.endsWith('[') ||
        trimmedBefore.endsWith('(');
    final charAfter = cursor < text.length ? text[cursor] : '';
    final closesBlock =
        (trimmedBefore.endsWith('{') && charAfter == '}') ||
        (trimmedBefore.endsWith('[') && charAfter == ']') ||
        (trimmedBefore.endsWith('(') && charAfter == ')');

    if (closesBlock) {
      final innerIndent = '$baseIndent  ';
      final insertion = '\n$innerIndent\n$baseIndent';
      final nextText = text.replaceRange(cursor, cursor, insertion);
      _applyEditorEdit(nextText, cursor + 1 + innerIndent.length);
      return true;
    }

    final nextIndent = opensBlock ? '$baseIndent  ' : baseIndent;
    final insertion = '\n$nextIndent';
    final nextText = text.replaceRange(cursor, cursor, insertion);
    _applyEditorEdit(nextText, cursor + insertion.length);
    return true;
  }

  static const Map<String, String> _closingToOpeningDelimiter =
      <String, String>{'}': '{', ']': '[', ')': '('};

  static bool _hasUnmatchedOpeningBeforeCursor(
    String text,
    int cursor,
    String closingChar,
  ) {
    if (closingChar == '"') {
      int quoteCount = 0;
      for (int i = 0; i < cursor; i++) {
        if (text.codeUnitAt(i) == 0x22 &&
            (i == 0 || text.codeUnitAt(i - 1) != 0x5C)) {
          quoteCount++;
        }
      }
      return quoteCount.isOdd;
    }
    final openingChar = _closingToOpeningDelimiter[closingChar];
    if (openingChar == null) return false;
    final openCu = openingChar.codeUnitAt(0);
    final closeCu = closingChar.codeUnitAt(0);
    int depth = 0;
    for (int i = 0; i < cursor; i++) {
      final cu = text.codeUnitAt(i);
      if (cu == openCu) {
        depth++;
      } else if (cu == closeCu && depth > 0) {
        depth--;
      }
    }
    return depth > 0;
  }

  /// Computes the edited [TextEditingValue] when a single delimiter [ch] is typed at [cursor],
  /// or `null` when normal character insertion should proceed (`M41.10b`).
  static TextEditingValue? computeDelimiterAutoPairOrSkipEdit(
    String text,
    int cursor,
    String ch,
  ) {
    final safeCursor = cursor.clamp(0, text.length);
    final nextChar = safeCursor < text.length ? text[safeCursor] : '';

    if (ch == '}' || ch == ']' || ch == ')' || ch == '"') {
      if (nextChar == ch &&
          _hasUnmatchedOpeningBeforeCursor(text, safeCursor, ch)) {
        return TextEditingValue(
          text: text,
          selection: TextSelection.collapsed(offset: safeCursor + 1),
        );
      }
      if (ch == '}' && _hasUnmatchedOpeningBeforeCursor(text, safeCursor, ch)) {
        final lineStart =
            text.lastIndexOf('\n', math.max(0, safeCursor - 1)) + 1;
        bool blankLineBeforeCursor = lineStart > 0;
        for (int i = lineStart; i < safeCursor; i++) {
          final cu = text.codeUnitAt(i);
          if (cu != 0x20 && cu != 0x09) {
            blankLineBeforeCursor = false;
            break;
          }
        }
        if (blankLineBeforeCursor) {
          int scan = safeCursor;
          while (scan < text.length &&
              (text.codeUnitAt(scan) == 0x20 ||
                  text.codeUnitAt(scan) == 0x09)) {
            scan++;
          }
          if (scan < text.length && text.codeUnitAt(scan) == 0x0A) {
            int nextLineScan = scan + 1;
            while (nextLineScan < text.length &&
                (text.codeUnitAt(nextLineScan) == 0x20 ||
                    text.codeUnitAt(nextLineScan) == 0x09)) {
              nextLineScan++;
            }
            if (nextLineScan < text.length &&
                text.codeUnitAt(nextLineScan) == 0x7D) {
              final collapsed = text.replaceRange(lineStart - 1, scan, '');
              final newOffset = nextLineScan - (scan - (lineStart - 1)) + 1;
              return TextEditingValue(
                text: collapsed,
                selection: TextSelection.collapsed(
                  offset: newOffset.clamp(0, collapsed.length),
                ),
              );
            }
          }
        }
      }
      return null;
    }

    final closing = _autoClosePairs[ch];
    if (closing != null) {
      final atBoundary =
          nextChar.isEmpty ||
          nextChar == ' ' ||
          nextChar == '\t' ||
          nextChar == '\n' ||
          nextChar == ')' ||
          nextChar == ']' ||
          nextChar == '}' ||
          nextChar == ',';
      if (atBoundary) {
        final nextText = text.replaceRange(
          safeCursor,
          safeCursor,
          '$ch$closing',
        );
        return TextEditingValue(
          text: nextText,
          selection: TextSelection.collapsed(offset: safeCursor + 1),
        );
      }
    }
    return null;
  }

  bool _handleAutoPairOrSkipChar(String ch) {
    final sel = _textController.selection;
    if (!sel.isValid || !sel.isCollapsed) return false;
    final text = _textController.text;
    final cursor = sel.baseOffset.clamp(0, text.length);
    final edited = computeDelimiterAutoPairOrSkipEdit(text, cursor, ch);
    if (edited == null) return false;
    final nextCursor = edited.selection.baseOffset.clamp(0, edited.text.length);
    if (edited.text == text) {
      _internalChange = true;
      _textController.selection = TextSelection.collapsed(offset: nextCursor);
      widget.controller.updateCursorOffset(nextCursor, sourceOverride: text);
      _autocompletePopupVisible = false;
      _internalChange = false;
      _rebuildEditor();
      return true;
    }
    _applyEditorEdit(edited.text, nextCursor);
    return true;
  }

  void _indentOrOutdentSelection({required bool outdent}) {
    final text = _textController.text;
    final sel = _textController.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final selStart = math.min(sel.start, sel.end).clamp(0, text.length);
      final selEnd = math.max(sel.start, sel.end).clamp(0, text.length);
      final firstLineStart =
          text.lastIndexOf('\n', math.max(0, selStart - 1)) + 1;
      final effectiveEnd =
          (selEnd > firstLineStart && text.codeUnitAt(selEnd - 1) == 0x0A)
              ? selEnd - 1
              : selEnd;
      final lastLineEndIdx = text.indexOf('\n', effectiveEnd);
      final lastLineEnd = lastLineEndIdx < 0 ? text.length : lastLineEndIdx;
      final selectedLines = text
          .substring(firstLineStart, lastLineEnd)
          .split('\n');
      final transformedLines = <String>[
        for (final String line in selectedLines)
          if (outdent)
            line.startsWith('  ')
                ? line.substring(2)
                : (line.startsWith(' ') ? line.substring(1) : line)
          else
            '  $line',
      ];
      final replacedBlock = transformedLines.join('\n');
      final nextText = text.replaceRange(
        firstLineStart,
        lastLineEnd,
        replacedBlock,
      );
      final newSelectionEnd = firstLineStart + replacedBlock.length;
      _compileDebounceTimer?.cancel();
      _compileDebounceTimer = null;
      _pendingDebouncedCode = null;
      _lastSeenFieldText = nextText;
      _cachedLineCount = _TonaCodeEditorPanelState._countLines(nextText);
      _internalChange = true;
      _textController.value = TextEditingValue(
        text: nextText,
        selection: TextSelection(
          baseOffset: firstLineStart,
          extentOffset: newSelectionEnd,
        ),
      );
      widget.controller.updateActiveFileSourceCode(nextText, quantized: true);
      widget.controller.updateCursorOffset(
        newSelectionEnd,
        sourceOverride: nextText,
      );
      _internalChange = false;
      _rebuildEditor();
      return;
    }
    final cursor = sel.isValid ? sel.baseOffset.clamp(0, text.length) : 0;
    final lineStart = text.lastIndexOf('\n', math.max(0, cursor - 1)) + 1;
    if (outdent) {
      if (text.startsWith('  ', lineStart)) {
        final nextText = text.replaceRange(lineStart, lineStart + 2, '');
        _applyEditorEdit(nextText, math.max(lineStart, cursor - 2));
      } else if (text.startsWith(' ', lineStart)) {
        final nextText = text.replaceRange(lineStart, lineStart + 1, '');
        _applyEditorEdit(nextText, math.max(lineStart, cursor - 1));
      }
    } else {
      final nextText = text.replaceRange(lineStart, lineStart, '  ');
      _applyEditorEdit(nextText, cursor + 2);
    }
  }

  void _toggleLineComment() {
    final text = _textController.text;
    final sel = _textController.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final selStart = math.min(sel.start, sel.end).clamp(0, text.length);
      final selEnd = math.max(sel.start, sel.end).clamp(0, text.length);
      final firstLineStart =
          text.lastIndexOf('\n', math.max(0, selStart - 1)) + 1;
      final effectiveEnd =
          (selEnd > firstLineStart && text.codeUnitAt(selEnd - 1) == 0x0A)
              ? selEnd - 1
              : selEnd;
      final lastLineEndIdx = text.indexOf('\n', effectiveEnd);
      final lastLineEnd = lastLineEndIdx < 0 ? text.length : lastLineEndIdx;
      final selectedLines = text
          .substring(firstLineStart, lastLineEnd)
          .split('\n');
      final nonEmptyLines =
          selectedLines.where((String l) => l.trim().isNotEmpty).toList();
      final allCommented =
          nonEmptyLines.isNotEmpty &&
          nonEmptyLines.every((String l) => l.trimLeft().startsWith('//'));
      final transformedLines = <String>[
        for (final String line in selectedLines)
          if (line.trim().isEmpty)
            line
          else if (allCommented)
            () {
              final trimmedLeft = line.trimLeft();
              final leadingLen = line.length - trimmedLeft.length;
              final prefix = line.substring(0, leadingLen);
              final rest =
                  trimmedLeft.startsWith('// ')
                      ? trimmedLeft.substring(3)
                      : trimmedLeft.substring(2);
              return '$prefix$rest';
            }()
          else
            () {
              final trimmedLeft = line.trimLeft();
              final leadingLen = line.length - trimmedLeft.length;
              final prefix = line.substring(0, leadingLen);
              return '$prefix// $trimmedLeft';
            }(),
      ];
      final replacedBlock = transformedLines.join('\n');
      final nextText = text.replaceRange(
        firstLineStart,
        lastLineEnd,
        replacedBlock,
      );
      final newSelectionEnd = firstLineStart + replacedBlock.length;
      _compileDebounceTimer?.cancel();
      _compileDebounceTimer = null;
      _pendingDebouncedCode = null;
      _lastSeenFieldText = nextText;
      _cachedLineCount = _TonaCodeEditorPanelState._countLines(nextText);
      _internalChange = true;
      _textController.value = TextEditingValue(
        text: nextText,
        selection: TextSelection(
          baseOffset: firstLineStart,
          extentOffset: newSelectionEnd,
        ),
      );
      widget.controller.updateActiveFileSourceCode(nextText, quantized: true);
      widget.controller.updateCursorOffset(
        newSelectionEnd,
        sourceOverride: nextText,
      );
      _internalChange = false;
      _rebuildEditor();
      return;
    }
    final cursor = sel.isValid ? sel.baseOffset.clamp(0, text.length) : 0;
    final lineStart = text.lastIndexOf('\n', math.max(0, cursor - 1)) + 1;
    final lineEndIdx = text.indexOf('\n', cursor);
    final lineEnd = lineEndIdx < 0 ? text.length : lineEndIdx;
    final line = text.substring(lineStart, lineEnd);
    final trimmedLeft = line.trimLeft();
    final leadingSpaces = line.length - trimmedLeft.length;
    final commentPos = lineStart + leadingSpaces;
    if (trimmedLeft.startsWith('// ')) {
      final nextText = text.replaceRange(commentPos, commentPos + 3, '');
      _applyEditorEdit(nextText, math.max(lineStart, cursor - 3));
    } else if (trimmedLeft.startsWith('//')) {
      final nextText = text.replaceRange(commentPos, commentPos + 2, '');
      _applyEditorEdit(nextText, math.max(lineStart, cursor - 2));
    } else {
      final nextText = text.replaceRange(commentPos, commentPos, '// ');
      _applyEditorEdit(nextText, cursor + 3);
    }
  }

  void _duplicateSelectionOrLine() {
    final text = _textController.text;
    final sel = _textController.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final selStart = math.min(sel.start, sel.end).clamp(0, text.length);
      final selEnd = math.max(sel.start, sel.end).clamp(0, text.length);
      final firstLineStart =
          text.lastIndexOf('\n', math.max(0, selStart - 1)) + 1;
      final effectiveEnd =
          (selEnd > firstLineStart && text.codeUnitAt(selEnd - 1) == 0x0A)
              ? selEnd - 1
              : selEnd;
      final lastLineEndIdx = text.indexOf('\n', effectiveEnd);
      final lastLineEnd = lastLineEndIdx < 0 ? text.length : lastLineEndIdx;
      final block = text.substring(firstLineStart, lastLineEnd);
      final insertion = '\n$block';
      final nextText = text.replaceRange(lastLineEnd, lastLineEnd, insertion);
      _applyEditorEdit(nextText, lastLineEnd + insertion.length);
      return;
    }
    final cursor = sel.isValid ? sel.baseOffset.clamp(0, text.length) : 0;
    final lineStart = text.lastIndexOf('\n', math.max(0, cursor - 1)) + 1;
    final lineEndIdx = text.indexOf('\n', cursor);
    final lineEnd = lineEndIdx < 0 ? text.length : lineEndIdx;
    final line = text.substring(lineStart, lineEnd);
    final insertion = '\n$line';
    final nextText = text.replaceRange(lineEnd, lineEnd, insertion);
    _applyEditorEdit(nextText, cursor + insertion.length);
  }
}

Color _badgeColorForKind(String kind) => switch (kind.toLowerCase()) {
  'module' || 'bus' => AppConstants.accentCyan,
  'parameter' || 'slice' || 'unit' || 'port' => AppConstants.accentTeal,
  'method' || 'curve' || 'transition' => AppConstants.accentLavender,
  'tag' ||
  'scale' ||
  'waveform' ||
  'kit' ||
  'preset' ||
  'section' => AppConstants.accentAmber,
  'drum_type' ||
  'glyph' ||
  'euclid' ||
  'subdivision' ||
  'snippet' ||
  'keyword' => AppConstants.accentCoral,
  'pitch' ||
  'degree' ||
  'chord' ||
  'relative_step' ||
  'pattern' => AppConstants.accentTeal,
  'variable' ||
  'instrument' ||
  'track' ||
  'effect' ||
  'modulator' => AppConstants.accentCyan,
  _ => AppConstants.secondaryText,
};

String _shortKindBadge(String kind) => switch (kind.toLowerCase()) {
  'module' => 'MOD',
  'parameter' => 'PRM',
  'method' => 'FN',
  'tag' => 'TAG',
  'scale' => 'SCL',
  'waveform' => 'WAV',
  'kit' => 'KIT',
  'preset' => 'PRE',
  'drum_type' => 'DRM',
  'section' => 'SEC',
  'pattern' => 'PAT',
  'bus' => 'BUS',
  'curve' => 'CRV',
  'transition' => 'TRN',
  'glyph' => 'STP',
  'pitch' => 'NTE',
  'slice' => 'SLC',
  'euclid' => 'EUC',
  'subdivision' => 'SUB',
  'degree' => 'DEG',
  'chord' => 'CHD',
  'relative_step' => 'REL',
  'snippet' => 'SNIP',
  'keyword' => 'KW',
  'variable' || 'instrument' || 'track' => 'TRK',
  'effect' => 'FX',
  'modulator' => 'LFO',
  'unit' => 'UNIT',
  'port' => 'PORT',
  _ => 'SYM',
};
