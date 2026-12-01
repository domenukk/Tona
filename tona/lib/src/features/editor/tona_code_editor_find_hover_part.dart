part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorFindHoverIdeExt on _TonaCodeEditorPanelState {
  static bool _isIncrementalKeystrokeEdit(String prev, String next) =>
      isIncrementalKeystrokeEdit(prev, next);

  ({String text, int cursor}) _composePendingLocalEditOntoRemoteWithCursor({
    required String baseCode,
    required String localCode,
    required String remoteCode,
    required int localCursor,
  }) => composePendingLocalEditOntoRemoteWithCursor(
    baseCode: baseCode,
    localCode: localCode,
    remoteCode: remoteCode,
    localCursor: localCursor,
  );

  void _scheduleOrFlushEditorCompile(String prevText, String updated) {
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    final rapidBurst =
        _compileDebounceTimer != null ||
        (nowMs - _lastEditTimestampMs) <
            TonaCodeEditorPanel.compileDebounceDuration.inMilliseconds;
    _lastEditTimestampMs = nowMs;
    final activeFile = widget.controller.activeTrackFile;
    if (_pendingDebouncedCode != null &&
        _pendingDebounceFile != null &&
        _pendingDebounceFile != activeFile) {
      _flushDebouncedCompile(quantized: false);
    }
    final shouldDebounce =
        _isIncrementalKeystrokeEdit(prevText, updated) || rapidBurst;
    if (!shouldDebounce) {
      _compileDebounceTimer?.cancel();
      _compileDebounceTimer = null;
      final baseCode = _pendingDebounceBaseCode ?? prevText;
      final baseRev =
          _pendingDebounceBaseRevision ?? widget.controller.revision;
      final targetFile = _pendingDebounceFile ?? activeFile;
      _pendingDebouncedCode = null;
      _pendingDebounceFile = null;
      _pendingDebounceBaseCode = null;
      _pendingDebounceBaseRevision = null;
      _commitCodeCompile(
        updated,
        quantized: true,
        targetFile: targetFile,
        baseSource: baseCode,
        baseRevision: baseRev,
      );
      return;
    }
    if (_pendingDebouncedCode == null) {
      _pendingDebounceFile = activeFile;
      _pendingDebounceBaseCode = prevText;
      _pendingDebounceBaseRevision = widget.controller.revision;
    }
    _pendingDebouncedCode = updated;
    _compileDebounceTimer?.cancel();
    _compileDebounceTimer = Timer(
      TonaCodeEditorPanel.compileDebounceDuration,
      () => _flushDebouncedCompile(quantized: true),
    );
  }

  void _flushDebouncedCompile({bool quantized = true}) {
    _compileDebounceTimer?.cancel();
    _compileDebounceTimer = null;
    final pending = _pendingDebouncedCode;
    final targetFile = _pendingDebounceFile;
    final baseCode = _pendingDebounceBaseCode;
    final baseRev = _pendingDebounceBaseRevision;
    _pendingDebouncedCode = null;
    _pendingDebounceFile = null;
    _pendingDebounceBaseCode = null;
    _pendingDebounceBaseRevision = null;
    if (pending == null || !mounted) return;
    _commitCodeCompile(
      pending,
      quantized: quantized,
      targetFile: targetFile,
      baseSource: baseCode,
      baseRevision: baseRev,
    );
  }

  void _commitCodeCompile(
    String updated, {
    required bool quantized,
    String? targetFile,
    String? baseSource,
    int? baseRevision,
  }) {
    _internalChange = true;
    widget.controller.updateActiveFileSourceCode(
      updated,
      quantized: quantized,
      filePath: targetFile,
      baseSourceOverride: baseSource,
      baseRevisionOverride: baseRevision,
    );
    final cursor = _textController.selection.baseOffset;
    if (cursor >= 0 &&
        (targetFile == null ||
            targetFile == widget.controller.activeTrackFile)) {
      widget.controller.updateCursorOffset(cursor);
    }
    _internalChange = false;
    _rebuildEditor();
  }

  KeyEventResult _handleEditorIdeShortcuts(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final isCtrlOrMeta =
        HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed;
    final key = event.logicalKey;

    if (isCtrlOrMeta &&
        !HardwareKeyboard.instance.isShiftPressed &&
        !HardwareKeyboard.instance.isAltPressed &&
        key == LogicalKeyboardKey.keyF) {
      _openFindBar(showReplace: false);
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta && key == LogicalKeyboardKey.keyH) {
      _openFindBar(showReplace: true);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.f12) {
      final offset =
          _textController.selection.isValid
              ? _textController.selection.baseOffset
              : widget.controller.cursorByteOffset;
      triggerGoToDefinitionAtOffset(offset);
      return KeyEventResult.handled;
    }
    if (isCtrlOrMeta &&
        (key == LogicalKeyboardKey.enter ||
            key == LogicalKeyboardKey.numpadEnter)) {
      _pendingDebouncedCode = _textController.text;
      _flushDebouncedCompile(quantized: false);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.escape) {
      if (_activeHoverInfo != null) {
        _dismissHoverTooltip();
        return KeyEventResult.handled;
      }
      if (_findBarVisible) {
        _closeFindBar();
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  void _openFindBar({bool showReplace = false}) {
    final sel = _textController.selection;
    if (sel.isValid && !sel.isCollapsed) {
      final s = math
          .min(sel.start, sel.end)
          .clamp(0, _textController.text.length);
      final e = math
          .max(sel.start, sel.end)
          .clamp(s, _textController.text.length);
      final selectedText = _textController.text.substring(s, e);
      if (selectedText.isNotEmpty && !selectedText.contains('\n')) {
        _findQueryController.text = selectedText;
      }
    }
    _rebuildEditor(() {
      _findBarVisible = true;
      _replaceRowVisible = showReplace || _replaceRowVisible;
    });
    _recomputeFindMatches(jumpToNearest: true);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _findFocusNode.requestFocus();
    });
  }

  void _closeFindBar() {
    _textController.updateFindHighlights(
      matches: const <EditorFindMatch>[],
      activeIndex: -1,
    );
    _rebuildEditor(() {
      _findBarVisible = false;
      _replaceRowVisible = false;
      _findMatches = const <EditorFindMatch>[];
      _activeFindMatchIndex = -1;
    });
  }

  void _recomputeFindMatches({bool jumpToNearest = false}) {
    final matches = findAllEditorMatches(
      _textController.text,
      _findQueryController.text,
      caseSensitive: _findCaseSensitive,
    );
    int nextIdx = -1;
    if (matches.isNotEmpty) {
      if (jumpToNearest) {
        final curPos =
            _textController.selection.isValid
                ? _textController.selection.baseOffset
                : 0;
        nextIdx = matches.indexWhere((EditorFindMatch m) => m.start >= curPos);
        if (nextIdx < 0) nextIdx = 0;
      } else {
        nextIdx = _activeFindMatchIndex.clamp(0, matches.length - 1);
      }
    }
    _findMatches = matches;
    _activeFindMatchIndex = nextIdx;
    _textController.updateFindHighlights(
      matches: matches,
      activeIndex: nextIdx,
    );
    if (jumpToNearest && nextIdx >= 0) {
      _selectEditorRange(matches[nextIdx].start, matches[nextIdx].end);
    }
    _rebuildEditor();
  }

  void _stepFindMatch(int delta) {
    if (_findMatches.isEmpty) {
      _recomputeFindMatches(jumpToNearest: true);
      return;
    }
    final nextIdx =
        (_activeFindMatchIndex + delta + _findMatches.length) %
        _findMatches.length;
    _activeFindMatchIndex = nextIdx;
    _textController.updateFindHighlights(
      matches: _findMatches,
      activeIndex: nextIdx,
    );
    final match = _findMatches[nextIdx];
    _selectEditorRange(match.start, match.end);
    _rebuildEditor();
  }

  void _replaceCurrentMatch() {
    if (_findMatches.isEmpty || _activeFindMatchIndex < 0) return;
    final idx = _activeFindMatchIndex.clamp(0, _findMatches.length - 1);
    final match = _findMatches[idx];
    final replacement = _replaceController.text;
    final src = _textController.text;
    if (match.start < 0 || match.end > src.length || match.start > match.end) {
      return;
    }
    final nextText = src.replaceRange(match.start, match.end, replacement);
    _applyImmediateEditorMutation(nextText, match.start + replacement.length);
    _recomputeFindMatches(jumpToNearest: true);
  }

  void _replaceAllMatches() {
    if (_findMatches.isEmpty) return;
    final src = _textController.text;
    final replacement = _replaceController.text;
    final buf = StringBuffer();
    int cursor = 0;
    for (final m in _findMatches) {
      if (m.start < cursor || m.end > src.length) continue;
      buf.write(src.substring(cursor, m.start));
      buf.write(replacement);
      cursor = m.end;
    }
    buf.write(src.substring(cursor));
    final nextText = buf.toString();
    _applyImmediateEditorMutation(
      nextText,
      math.min(
        nextText.length,
        _textController.selection.baseOffset.clamp(0, nextText.length),
      ),
    );
    _recomputeFindMatches(jumpToNearest: false);
  }

  void _applyImmediateEditorMutation(String nextText, int nextCursor) {
    _compileDebounceTimer?.cancel();
    _compileDebounceTimer = null;
    _pendingDebouncedCode = null;
    _pendingDebounceFile = null;
    _pendingDebounceBaseCode = null;
    _pendingDebounceBaseRevision = null;
    final clamped = nextCursor.clamp(0, nextText.length);
    _lastSeenFieldText = nextText;
    _internalChange = true;
    _textController.value = TextEditingValue(
      text: nextText,
      selection: TextSelection.collapsed(offset: clamped),
    );
    widget.controller.updateActiveFileSourceCode(nextText, quantized: false);
    widget.controller.updateCursorOffset(clamped);
    _internalChange = false;
    _rebuildEditor();
  }

  void _selectEditorRange(int start, int end) {
    final len = _textController.text.length;
    final s = start.clamp(0, len);
    final e = end.clamp(s, len);
    _textController.selection = TextSelection(baseOffset: s, extentOffset: e);
    widget.controller.updateCursorOffset(s);
    final line = _lineNumberForOffset(_textController.text, s);
    _scrollToEditorLine(line);
  }

  static int _lineNumberForOffset(String source, int offset) {
    final clamped = offset.clamp(0, source.length);
    int line = 1;
    for (int i = 0; i < clamped; i++) {
      if (source.codeUnitAt(i) == 0x0A) line++;
    }
    return line;
  }

  void _scrollToEditorLine(int lineNum) {
    if (!_editorVerticalScroll.hasClients) return;
    final pos = _editorVerticalScroll.position;
    final anchorIdx = (lineNum - 2).clamp(0, 10000);
    final layout = _cachedGutterLayout;
    final rawTarget =
        layout != null
            ? layout.topOffsetForLine(anchorIdx)
            : anchorIdx *
                (widget.controller.preferencesVm.editorFontSize * 1.5)
                    .roundToDouble();
    final target = rawTarget.clamp(0.0, pos.maxScrollExtent);
    _editorVerticalScroll.jumpTo(target);
    _syncGutterScroll();
  }

  /// Moves the editor cursor to 1-indexed ([line], [column]) and scrolls it into view (`M39.10`).
  void _jumpToLineAndColumn(int line, int column) {
    final source = _textController.text;
    final lines = source.split('\n');
    final targetLineIdx =
        (line - 1).clamp(0, math.max(0, lines.length - 1)).toInt();
    int offset = 0;
    for (int i = 0; i < targetLineIdx; i++) {
      offset += lines[i].length + 1;
    }
    final lineLen =
        targetLineIdx < lines.length ? lines[targetLineIdx].length : 0;
    final colOffset = (column - 1).clamp(0, lineLen).toInt();
    final targetOffset = (offset + colOffset).clamp(0, source.length);
    _textController.selection = TextSelection.collapsed(offset: targetOffset);
    widget.controller.updateCursorOffset(targetOffset);
    _scrollToEditorLine(line);
    _rebuildEditor();
  }

  static EditorDefinitionTarget? _parseRustDefinitionResponse(
    Map<String, dynamic> resp,
    String filePath,
  ) {
    if (resp['status'] != 'definition_span' || resp['found'] != true) {
      return null;
    }
    final rawDef = resp['definition'];
    if (rawDef is! Map<Object?, Object?>) return null;
    return EditorDefinitionTarget(
      filePath: filePath,
      symbol: rawDef['symbol']?.toString() ?? '',
      kind: rawDef['kind']?.toString() ?? 'binding',
      line: (rawDef['line'] as num?)?.toInt() ?? 1,
      column: (rawDef['column'] as num?)?.toInt() ?? 1,
      startByte: (rawDef['start_byte'] as num?)?.toInt() ?? 0,
      endByte: (rawDef['end_byte'] as num?)?.toInt() ?? 0,
      preview: rawDef['preview']?.toString() ?? '',
    );
  }

  static EditorHoverInfo? _parseRustHoverResponse(
    Map<String, dynamic> resp,
    int line,
    int column,
  ) {
    if (resp['status'] != 'hover_info' || resp['found'] != true) return null;
    return EditorHoverInfo(
      title: (resp['title'] as String?) ?? '',
      contents: (resp['contents'] as String?) ?? '',
      detail: resp['detail'] as String?,
      line: line,
      column: column,
    );
  }

  List<(String, String)> _candidateDefinitionFiles(
    String activeFile,
    String activeSource,
  ) {
    final files = <(String, String)>[(activeFile, activeSource)];
    if (activeFile != 'main.tona') {
      files.add(('main.tona', widget.controller.sourceCode));
    }
    for (final fp in widget.controller.workspaceTrackFiles) {
      if (fp != activeFile && fp != 'main.tona') {
        files.add((fp, widget.controller.trackFileSource(fp)));
      }
    }
    return files;
  }

  /// Resolves Go-to-Definition via Rust SSOT `get_definition_span` on Native FFI
  /// (with offline fallback when unbound) (`M39.10`).
  EditorDefinitionTarget? resolveDefinitionAtOffset(int charOffset) {
    final activeFile = widget.controller.activeTrackFile;
    final activeSource = _textController.text;
    final extracted = _extractSymbolAtOffset(activeSource, charOffset);
    if (extracted == null) return null;
    final candidates = _candidateDefinitionFiles(activeFile, activeSource);
    if (widget.controller.bridge.isNativeFfiBound) {
      final clamped = charOffset.clamp(0, activeSource.length);
      final line = _lineNumberForOffset(activeSource, clamped);
      final lineStart =
          activeSource.lastIndexOf('\n', math.max(0, clamped - 1)) + 1;
      final col = (clamped - lineStart) + 1;
      for (int i = 0; i < candidates.length; i++) {
        final (String filePath, String src) = candidates[i];
        final resp = widget.controller.bridge.executeNativeCommandSync(
          <String, dynamic>{
            'cmd': 'dispatch_studio_event',
            'event': <String, dynamic>{
              'event_kind': 'get_definition_span',
              if (i == 0) 'line': line,
              if (i == 0) 'column': col,
              if (i > 0) 'symbol': extracted.word,
              'source': src,
            },
          },
        );
        final target = _parseRustDefinitionResponse(resp, filePath);
        if (target != null) return target;
      }
      return null;
    }
    for (final (String filePath, String src) in candidates) {
      final found = _findDefinitionInSingleFile(filePath, src, extracted.word);
      if (found != null) return found;
    }
    return null;
  }

  /// Queries Rust SSOT `get_definition_span` on BOTH Web WASM and Native FFI (`M39.10`).
  Future<EditorDefinitionTarget?> queryDefinitionAtOffset(
    int charOffset,
  ) async {
    if (widget.controller.bridge.isNativeFfiBound) {
      return resolveDefinitionAtOffset(charOffset);
    }
    final activeFile = widget.controller.activeTrackFile;
    final activeSource = _textController.text;
    final extracted = _extractSymbolAtOffset(activeSource, charOffset);
    if (extracted == null) return null;
    final candidates = _candidateDefinitionFiles(activeFile, activeSource);
    if (widget.controller.webBridge != null) {
      final clamped = charOffset.clamp(0, activeSource.length);
      final line = _lineNumberForOffset(activeSource, clamped);
      final lineStart =
          activeSource.lastIndexOf('\n', math.max(0, clamped - 1)) + 1;
      final col = (clamped - lineStart) + 1;
      try {
        for (int i = 0; i < candidates.length; i++) {
          final (String filePath, String src) = candidates[i];
          final resp = await widget.controller.webBridge!.executeCommand(
            <String, dynamic>{
              'cmd': 'dispatch_studio_event',
              'event': <String, dynamic>{
                'event_kind': 'get_definition_span',
                if (i == 0) 'line': line,
                if (i == 0) 'column': col,
                if (i > 0) 'symbol': extracted.word,
                'source': src,
              },
            },
          );
          final target = _parseRustDefinitionResponse(resp, filePath);
          if (target != null) return target;
        }
        return null;
      } on Object catch (err) {
        debugPrint('[EditorDef] webBridge get_definition_span fallback: $err');
      }
    }
    return resolveDefinitionAtOffset(charOffset);
  }

  bool _applyDefinitionJump(EditorDefinitionTarget? target) {
    if (target == null) return false;
    if (target.filePath != widget.controller.activeTrackFile) {
      widget.controller.selectTrackFile(target.filePath);
    }
    _selectEditorRange(target.startByte, target.endByte);
    widget.controller.setHoverInfo(
      '${target.symbol} (${target.kind}) · ${target.filePath}:${target.line}:${target.column}',
    );
    return true;
  }

  /// Async Go-to-Definition querying Rust SSOT on both Web WASM and Native FFI (`M39.10`).
  Future<bool> triggerGoToDefinitionAtOffsetAsync(int charOffset) async {
    final target = await queryDefinitionAtOffset(charOffset);
    if (!mounted) return false;
    return _applyDefinitionJump(target);
  }

  /// Jumps straight to the declaration of the symbol under [charOffset] (`Cmd/Ctrl+Click` or `F12`, `M39.10`).
  bool triggerGoToDefinitionAtOffset(int charOffset) {
    if (widget.controller.webBridge != null &&
        !widget.controller.bridge.isNativeFfiBound) {
      if (_extractSymbolAtOffset(_textController.text, charOffset) == null) {
        return false;
      }
      unawaited(triggerGoToDefinitionAtOffsetAsync(charOffset));
      return true;
    }
    return _applyDefinitionJump(resolveDefinitionAtOffset(charOffset));
  }

  /// Queries Rust SSOT `get_hover_info` on BOTH Native FFI and Web WASM (`M39.10`).
  Future<EditorHoverInfo?> queryHoverInfoAtLineColumn(
    int line,
    int column,
  ) async {
    final source = _textController.text;
    final req = <String, dynamic>{
      'cmd': 'dispatch_studio_event',
      'event': <String, dynamic>{
        'event_kind': 'get_hover_info',
        'line': line,
        'column': column,
        'source': source,
      },
    };
    if (widget.controller.bridge.isNativeFfiBound) {
      final resp = widget.controller.bridge.executeNativeCommandSync(req);
      if (resp['status'] == 'hover_info') {
        return _parseRustHoverResponse(resp, line, column);
      }
    }
    if (widget.controller.webBridge != null) {
      try {
        final resp = await widget.controller.webBridge!.executeCommand(req);
        if (resp['status'] == 'hover_info') {
          return _parseRustHoverResponse(resp, line, column);
        }
      } on Object catch (err) {
        debugPrint('[EditorHover] webBridge get_hover_info fallback: $err');
      }
    }
    return _resolveLocalHoverInfoFallback(source, line, column);
  }

  EditorHoverInfo? _resolveLocalHoverInfoFallback(
    String source,
    int line,
    int column,
  ) {
    final lines = source.split('\n');
    if (line < 1 || line > lines.length) return null;
    final targetLine = lines[line - 1];
    int offset = 0;
    for (int i = 0; i < line - 1; i++) {
      offset += lines[i].length + 1;
    }
    final charOffset = offset + (column - 1).clamp(0, targetLine.length);
    final extracted = _extractSymbolAtOffset(source, charOffset);
    if (extracted == null) return null;
    final word = extracted.word;
    final clean = word.startsWith('#') ? word.substring(1) : word;

    // 1. Check ModuleCatalogEntry (module name or parameter with range/unit)
    for (final mod in widget.controller.moduleCatalog) {
      if (mod.canonicalName.toLowerCase() == clean.toLowerCase() ||
          mod.aliases.any(
            (String a) => a.toLowerCase() == clean.toLowerCase(),
          )) {
        final params = mod.parameters
            .take(4)
            .map(
              (ModuleParameterSpec p) =>
                  '${p.name}: ${p.minValue}..${p.maxValue}${p.unit}',
            )
            .join(', ');
        return EditorHoverInfo(
          title: '${mod.canonicalName} (${mod.category})',
          detail: 'DSP Module · ${mod.category}',
          contents:
              params.isEmpty
                  ? mod.description
                  : '${mod.description}\nParams: $params',
          line: line,
          column: column,
        );
      }
      for (final param in mod.parameters) {
        if (param.name.toLowerCase() == clean.toLowerCase() ||
            param.aliases.any(
              (String a) => a.toLowerCase() == clean.toLowerCase(),
            )) {
          final unit = param.unit.isEmpty ? '' : ' ${param.unit}';
          return EditorHoverInfo(
            title: '${mod.canonicalName}.${param.name} (parameter)',
            detail:
                '${param.minValue}..${param.maxValue}$unit (default: ${param.defaultValue}$unit)',
            contents:
                'Range: ${param.minValue}..${param.maxValue}$unit · Default: ${param.defaultValue}$unit',
            line: line,
            column: column,
          );
        }
      }
    }

    // 2. Check Lens in-code values for parameter ranges
    for (final lv in widget.controller.lens.inCodeValues) {
      if (lv.paramName.toLowerCase() == clean.toLowerCase()) {
        final unit = lv.unit ?? '';
        return EditorHoverInfo(
          title: '${lv.ownerId}.${lv.paramName} (parameter)',
          detail: '${lv.minVal}..${lv.maxVal}$unit',
          contents:
              'Range: ${lv.minVal}..${lv.maxVal}$unit · Default: ${lv.defaultVal}$unit',
          line: line,
          column: column,
        );
      }
    }

    // 3. Check user-declared variable / instrument / section
    final def = resolveDefinitionAtOffset(charOffset);
    if (def != null) {
      return EditorHoverInfo(
        title: '${def.symbol} (${def.kind})',
        detail: '${def.filePath}:${def.line}:${def.column}',
        contents: def.preview,
        line: line,
        column: column,
      );
    }

    // 4. Check completion catalog fallback
    for (final item in widget.controller.completions) {
      if (item.label.toLowerCase() == clean.toLowerCase() ||
          item.label.toLowerCase() == word.toLowerCase()) {
        return EditorHoverInfo(
          title: '${item.label} (${item.kind})',
          detail: item.kind,
          contents: item.detail.isNotEmpty ? item.detail : item.label,
          line: line,
          column: column,
        );
      }
    }
    return null;
  }

  /// Explicitly triggers and displays the floating hover tooltip card for [charOffset] (`M39.10`).
  Future<void> showHoverInfoAtOffset(
    int charOffset, {
    Offset? anchorPosition,
  }) async {
    final source = _textController.text;
    final clamped = charOffset.clamp(0, source.length);
    final line = _lineNumberForOffset(source, clamped);
    final lineStart = source.lastIndexOf('\n', math.max(0, clamped - 1)) + 1;
    final col = (clamped - lineStart) + 1;
    final info = await queryHoverInfoAtLineColumn(line, col);
    if (!mounted) return;
    _rebuildEditor(() {
      _activeHoverInfo = info;
      _hoverAnchorOffset =
          anchorPosition ?? Offset(64.0, (line * 20.0).clamp(16.0, 220.0));
    });
  }

  void _dismissHoverTooltip() {
    _hoverDebounceTimer?.cancel();
    _hoverDebounceTimer = null;
    if (_activeHoverInfo != null) {
      _rebuildEditor(() => _activeHoverInfo = null);
    }
  }

  void _handleEditorPointerHover(
    PointerHoverEvent event,
    TextStyle editorStyle,
  ) {
    final lineH =
        ((editorStyle.fontSize ?? 13.5) * (editorStyle.height ?? 1.5))
            .roundToDouble();
    final charW = (editorStyle.fontSize ?? 13.5) * 0.60;
    final scrollY =
        _editorVerticalScroll.hasClients ? _editorVerticalScroll.offset : 0.0;
    final scrollX =
        (!_wordWrapEnabled && _editorHorizontalScroll.hasClients)
            ? _editorHorizontalScroll.offset
            : 0.0;
    final relY = math.max(0.0, event.localPosition.dy + scrollY - 8.0);
    final relX = math.max(0.0, event.localPosition.dx + scrollX - 8.0);
    final lines = _linesForSource(_textController.text);
    final layout = _cachedGutterLayout;
    final int lineIdx;
    final int colIdx;
    if (layout != null && layout.lineHeights.isNotEmpty) {
      final hit = layout.locateLineAtOffset(relY);
      lineIdx = hit.lineIndex.clamp(0, math.max(0, lines.length - 1)).toInt();
      final colsPerRow =
          (_wordWrapEnabled && layout.wrapWidth > charW)
              ? math.max(1, (layout.wrapWidth / charW).floor())
              : 0;
      final rawCol = hit.wrappedSubRow * colsPerRow + (relX / charW).floor();
      colIdx = rawCol.clamp(0, lines[lineIdx].length).toInt();
    } else {
      lineIdx =
          (relY / lineH)
              .floor()
              .clamp(0, math.max(0, lines.length - 1))
              .toInt();
      colIdx = (relX / charW).floor().clamp(0, lines[lineIdx].length).toInt();
    }
    int charOffset = 0;
    for (int i = 0; i < lineIdx; i++) {
      charOffset += lines[i].length + 1;
    }
    charOffset += colIdx;
    _hoverDebounceTimer?.cancel();
    _hoverDebounceTimer = Timer(const Duration(milliseconds: 240), () {
      if (mounted) {
        unawaited(
          showHoverInfoAtOffset(
            charOffset,
            anchorPosition: event.localPosition,
          ),
        );
      }
    });
  }
}
