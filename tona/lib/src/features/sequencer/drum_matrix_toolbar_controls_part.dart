part of 'drum_and_euclidean_matrix_panel.dart';

const double _kDrumZoomButtonStepIn = 1.25;
const double _kDrumZoomButtonStepOut = 0.8;
const double _kDrumZoomToolbarBtnHeight = 24.0;
const double _kDrumZoomToolbarBtnMinWidthDesktop = 26.0;
const double _kDrumZoomToolbarBtnMinWidthCompact = 32.0;
const double _kDrumZoomCompactBreakpoint = 600.0;
const double _kDrumFillMenuItemHeight = 42.0;
const double _kDrumFillMenuMinWidth = 320.0;
const String _kDefaultDrumFillVoice = 'snare';
const String _kDefaultDrumFillSectionHeader = '#main 1bar {';
const String _kDefaultDrumFillBpmHeader = 'bpm: 120';

final RegExp _kValidTonaIdentPattern = RegExp(r'^[A-Za-z_][A-Za-z0-9_]*$');

/// Inserts or replaces a drum voice line with a `tonalang::stdlib` pattern fill
/// (for example `snare fill_snare`, `snare roll16`) inside [source].
///
/// Reuses the active [sectionName] block when present (falling back to the first
/// section block or appending a `#main 1bar { ... }` block on blank songs) and
/// avoids duplicate instrument declarations when [voiceAlreadyDeclared] is true
/// or a `kit:` directive is already present.
String applyStdlibDrumFillToSource(
  String source, {
  required String voiceId,
  required String fillName,
  String? sectionName,
  bool voiceAlreadyDeclared = false,
}) {
  final cleanVoice = voiceId.trim();
  final cleanFill = fillName.trim();
  if (!_kValidTonaIdentPattern.hasMatch(cleanVoice) ||
      !_kValidTonaIdentPattern.hasMatch(cleanFill)) {
    return source;
  }

  final normalized = source.replaceAll('\r\n', '\n');
  final lines =
      normalized.isEmpty ? <String>[] : normalized.split('\n').toList();
  while (lines.isNotEmpty && lines.last.isEmpty) {
    lines.removeLast();
  }

  final hasBpm = lines.any((String line) {
    final trimmed = line.trimLeft();
    return trimmed.startsWith('bpm:') || trimmed.startsWith('bpm =');
  });
  final hasKit = lines.any((String line) {
    final trimmed = line.trimLeft();
    return trimmed.startsWith('kit:') || trimmed.startsWith('kit =');
  });
  final hasDecl =
      voiceAlreadyDeclared ||
      hasKit ||
      lines.any(
        (String line) => _lineDeclaresVoice(line.trimLeft(), cleanVoice),
      );

  if (lines.isEmpty || !hasBpm && normalized.trim().isEmpty) {
    lines.add(_kDefaultDrumFillBpmHeader);
  }

  if (!hasDecl) {
    final insertDeclAt = _findVoiceDeclarationInsertIndex(lines);
    lines.insert(insertDeclAt, '$cleanVoice = Drum(#$cleanVoice)');
    _insertMixRowIfPresent(lines, cleanVoice);
  }

  final targetSection =
      _findSectionBounds(lines, sectionName) ?? _findSectionBounds(lines, null);
  if (targetSection != null) {
    final existingLineIdx = _findVoicePatternLineInRange(
      lines,
      startLine: targetSection.openLine + 1,
      endLine: targetSection.closeLine,
      voiceId: cleanVoice,
    );
    if (existingLineIdx != null) {
      final indent = _leadingWhitespace(lines[existingLineIdx]);
      lines[existingLineIdx] = '$indent$cleanVoice $cleanFill';
    } else {
      final bodyIndent = _inferSectionBodyIndent(
        lines,
        targetSection.openLine,
        targetSection.closeLine,
      );
      lines.insert(
        targetSection.closeLine,
        '$bodyIndent$cleanVoice $cleanFill',
      );
    }
  } else {
    if (lines.isNotEmpty && lines.last.trim().isNotEmpty) {
      lines.add('');
    }
    lines.add(_kDefaultDrumFillSectionHeader);
    lines.add('    $cleanVoice $cleanFill');
    lines.add('}');
  }

  return '${lines.join('\n')}\n';
}

bool _lineDeclaresVoice(String trimmedLeft, String voiceId) {
  if (!trimmedLeft.startsWith(voiceId)) return false;
  if (trimmedLeft.length <= voiceId.length) return false;
  final after = trimmedLeft.substring(voiceId.length).trimLeft();
  return after.startsWith('=') && !after.startsWith('==');
}

int _findVoiceDeclarationInsertIndex(List<String> lines) {
  int insertAt = 0;
  for (int i = 0; i < lines.length; i++) {
    final trimmed = lines[i].trimLeft();
    if (trimmed.isEmpty ||
        trimmed.startsWith('//') ||
        trimmed.startsWith('bpm:') ||
        trimmed.startsWith('bpm =') ||
        trimmed.startsWith('scale:') ||
        trimmed.startsWith('root:') ||
        trimmed.startsWith('meter:') ||
        trimmed.startsWith('groove:') ||
        trimmed.startsWith('swing:') ||
        trimmed.startsWith('kit:') ||
        trimmed.startsWith('import ')) {
      insertAt = i + 1;
      continue;
    }
    if (trimmed.startsWith('#') ||
        trimmed.startsWith('section ') ||
        trimmed.startsWith('mix ') ||
        trimmed.startsWith('mix{') ||
        trimmed.startsWith('song ') ||
        trimmed.startsWith('song{')) {
      return i;
    }
    insertAt = i + 1;
  }
  return insertAt;
}

void _insertMixRowIfPresent(List<String> lines, String voiceId) {
  int? mixOpenLine;
  for (int i = 0; i < lines.length; i++) {
    final trimmed = lines[i].trimLeft();
    if ((trimmed.startsWith('mix ') || trimmed.startsWith('mix{')) &&
        trimmed.contains('{')) {
      mixOpenLine = i;
      break;
    }
  }
  if (mixOpenLine == null) return;
  int depth = 0;
  for (int i = mixOpenLine; i < lines.length; i++) {
    final line = lines[i];
    final trimmed = line.trimLeft();
    if (i > mixOpenLine &&
        depth == 1 &&
        _lineStartsWithIdent(trimmed, voiceId)) {
      return;
    }
    depth += _braceDeltaIgnoringComments(line);
    if (depth <= 0 && i > mixOpenLine) {
      final indent = _inferSectionBodyIndent(lines, mixOpenLine, i);
      lines.insert(i, '$indent$voiceId 0db');
      return;
    }
  }
}

final class _DrumSectionLineBounds {
  const _DrumSectionLineBounds({
    required this.openLine,
    required this.closeLine,
  });

  final int openLine;
  final int closeLine;
}

_DrumSectionLineBounds? _findSectionBounds(
  List<String> lines,
  String? targetSectionName,
) {
  final wanted = targetSectionName?.replaceFirst('#', '').trim().toLowerCase();
  for (int i = 0; i < lines.length; i++) {
    final headerName = _parseSectionHeaderName(lines[i].trimLeft());
    if (headerName == null) continue;
    if (wanted != null && wanted.isNotEmpty && headerName != wanted) {
      continue;
    }
    int depth = _braceDeltaIgnoringComments(lines[i]);
    if (depth <= 0) continue;
    for (int j = i + 1; j < lines.length; j++) {
      depth += _braceDeltaIgnoringComments(lines[j]);
      if (depth <= 0) {
        return _DrumSectionLineBounds(openLine: i, closeLine: j);
      }
    }
  }
  return null;
}

String? _parseSectionHeaderName(String trimmedLeft) {
  if (!trimmedLeft.contains('{')) return null;
  String rest = trimmedLeft;
  if (rest.startsWith('section ')) {
    rest = rest.substring('section '.length).trimLeft();
  }
  if (!rest.startsWith('#')) return null;
  final body = rest.substring(1);
  int end = 0;
  while (end < body.length && _isIdentCodeUnit(body.codeUnitAt(end))) {
    end++;
  }
  if (end == 0) return null;
  return body.substring(0, end).toLowerCase();
}

int? _findVoicePatternLineInRange(
  List<String> lines, {
  required int startLine,
  required int endLine,
  required String voiceId,
}) {
  int nestedDepth = 0;
  for (int i = startLine; i < endLine; i++) {
    final line = lines[i];
    final trimmed = line.trimLeft();
    if (nestedDepth == 0 && _lineStartsWithIdent(trimmed, voiceId)) {
      final after = trimmed.substring(voiceId.length).trimLeft();
      if (after.isNotEmpty &&
          !after.startsWith('=') &&
          !after.startsWith('.')) {
        return i;
      }
    }
    nestedDepth += _braceDeltaIgnoringComments(line);
  }
  return null;
}

bool _lineStartsWithIdent(String trimmedLeft, String ident) {
  if (!trimmedLeft.startsWith(ident)) return false;
  if (trimmedLeft.length == ident.length) return true;
  return !_isIdentCodeUnit(trimmedLeft.codeUnitAt(ident.length));
}

bool _isIdentCodeUnit(int cu) =>
    (cu >= 0x30 && cu <= 0x39) ||
    (cu >= 0x41 && cu <= 0x5A) ||
    (cu >= 0x61 && cu <= 0x7A) ||
    cu == 0x5F;

int _braceDeltaIgnoringComments(String line) {
  final commentIdx = line.indexOf('//');
  final code = commentIdx >= 0 ? line.substring(0, commentIdx) : line;
  int delta = 0;
  bool inString = false;
  for (int i = 0; i < code.length; i++) {
    final cu = code.codeUnitAt(i);
    if (cu == 0x22 && (i == 0 || code.codeUnitAt(i - 1) != 0x5C)) {
      inString = !inString;
    } else if (!inString) {
      if (cu == 0x7B) delta++;
      if (cu == 0x7D) delta--;
    }
  }
  return delta;
}

String _leadingWhitespace(String line) {
  int i = 0;
  while (i < line.length && (line[i] == ' ' || line[i] == '\t')) {
    i++;
  }
  return line.substring(0, i);
}

String _inferSectionBodyIndent(
  List<String> lines,
  int openLine,
  int closeLine,
) {
  for (int i = openLine + 1; i < closeLine; i++) {
    if (lines[i].trim().isNotEmpty) {
      final existing = _leadingWhitespace(lines[i]);
      if (existing.isNotEmpty) return existing;
    }
  }
  return '${_leadingWhitespace(lines[openLine])}    ';
}

String _formatDrumFillDisplayName(String rawName) {
  final parts = rawName.trim().split('_').where((String p) => p.isNotEmpty);
  return parts
      .map(
        (String p) =>
            '${p[0].toUpperCase()}${p.length > 1 ? p.substring(1) : ''}',
      )
      .join(' ');
}

extension _DrumMatrixToolbarControlsExt on _DrumMatrixTouchStudioState {
  void _applyZoomReset() {
    _resetHorizontalAndVerticalZoom();
  }

  Widget _buildDrumZoomIconButton({
    required Key buttonKey,
    required TonaIcon icon,
    required String tooltip,
    required StudioThemeData studioTheme,
    required Color activeCyan,
    required double minWidth,
    required VoidCallback onTap,
    bool isActive = false,
  }) {
    return Tooltip(
      message: tooltip,
      excludeFromSemantics: true,
      child: Semantics(
        button: true,
        label: tooltip,
        child: TonaZeroLatencyTap.ink(
          gestureKey: buttonKey,
          onTap: onTap,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            height: _kDrumZoomToolbarBtnHeight,
            constraints: BoxConstraints(
              minWidth: minWidth,
              minHeight: _kDrumZoomToolbarBtnHeight,
            ),
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color:
                  isActive
                      ? activeCyan.withValues(alpha: 0.16)
                      : Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            alignment: Alignment.center,
            child: TonaSvgIcon(
              icon,
              size: 12.0,
              color: isActive ? activeCyan : studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _buildDrumZoomAndFillControls({
    required BuildContext context,
    required StudioThemeData studioTheme,
    required Color activeCyan,
    required DrumPatternLens? targetPat,
    required String? activeSec,
  }) {
    final isCompact =
        MediaQuery.sizeOf(context).width < _kDrumZoomCompactBreakpoint;
    final minBtnW =
        isCompact
            ? _kDrumZoomToolbarBtnMinWidthCompact
            : _kDrumZoomToolbarBtnMinWidthDesktop;
    final isZoomed =
        _horizontalZoom > _DrumMatrixTouchStudioState._kZoomActiveThreshold ||
        (_verticalZoom - 1.0).abs() > 0.02;
    final patternEntries = controller.stdlibCatalog
        .where(
          (StdlibCatalogEntry entry) =>
              entry.kind == StdlibEntryKind.pattern &&
              entry.name.trim().isNotEmpty,
        )
        .toList(growable: false);
    final voiceId =
        (targetPat?.instrumentId.trim().isNotEmpty ?? false)
            ? targetPat!.instrumentId.trim()
            : _kDefaultDrumFillVoice;

    return <Widget>[
      if (patternEntries.isNotEmpty) ...<Widget>[
        const SizedBox(width: 6.0),
        PopupMenuButton<String>(
          key: const Key('drum_matrix_fill_picker_btn'),
          tooltip: 'Insert stdlib fill into $voiceId',
          padding: EdgeInsets.zero,
          constraints: const BoxConstraints(minWidth: _kDrumFillMenuMinWidth),
          color: studioTheme.card,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide(color: studioTheme.divider, width: 0.8),
          ),
          onSelected: (String fillName) {
            final declared = controller.lens.instruments.any(
              (InstrumentRoutingLens inst) =>
                  inst.instrumentId.toLowerCase() == voiceId.toLowerCase(),
            );
            final updated = applyStdlibDrumFillToSource(
              controller.sourceCode,
              voiceId: voiceId,
              fillName: fillName,
              sectionName: activeSec,
              voiceAlreadyDeclared: declared,
            );
            controller.loadScript(updated);
            controller.setHoverInfo('Applied $fillName to $voiceId');
          },
          itemBuilder: (BuildContext _) {
            return <PopupMenuEntry<String>>[
              for (final entry in patternEntries)
                PopupMenuItem<String>(
                  key: Key('drum_matrix_fill_item_${entry.name}'),
                  value: entry.name,
                  height: _kDrumFillMenuItemHeight,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      Text(
                        '${_formatDrumFillDisplayName(entry.name)}  ($voiceId ${entry.name})',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.5,
                          fontWeight: FontWeight.w700,
                          color: studioTheme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                      if (entry.summary.isNotEmpty)
                        Text(
                          entry.summary,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            color: studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                    ],
                  ),
                ),
            ];
          },
          child: Container(
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'Fill',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    fontWeight: FontWeight.w600,
                    color: studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
                const SizedBox(width: 2.5),
                TonaSvgIcon(
                  TonaIcon.chevronDown,
                  size: 11.0,
                  color: studioTheme.secondaryText,
                ),
              ],
            ),
          ),
        ),
      ],
      const SizedBox(width: 6.0),
      _buildDrumZoomIconButton(
        buttonKey: const Key('drum_matrix_zoom_out_btn'),
        icon: TonaIcon.zoomOut,
        tooltip: 'Zoom Out Drum Grid',
        studioTheme: studioTheme,
        activeCyan: activeCyan,
        minWidth: minBtnW,
        onTap:
            () => _zoomHorizontallyAtCursor(
              _lastListViewportWidth * 0.5,
              _kDrumZoomButtonStepOut,
            ),
      ),
      const SizedBox(width: 1.5),
      _buildDrumZoomIconButton(
        buttonKey: const Key('drum_matrix_zoom_in_btn'),
        icon: TonaIcon.zoomIn,
        tooltip: 'Zoom In Drum Grid (${_horizontalZoom.toStringAsFixed(1)}x)',
        studioTheme: studioTheme,
        activeCyan: activeCyan,
        minWidth: minBtnW,
        onTap:
            () => _zoomHorizontallyAtCursor(
              _lastListViewportWidth * 0.5,
              _kDrumZoomButtonStepIn,
            ),
      ),
      const SizedBox(width: 1.5),
      _buildDrumZoomIconButton(
        buttonKey: const Key('drum_matrix_zoom_fit_btn'),
        icon: TonaIcon.fitScreen,
        tooltip: 'Fit Drum Grid',
        studioTheme: studioTheme,
        activeCyan: activeCyan,
        minWidth: minBtnW,
        isActive: isZoomed,
        onTap: _applyZoomReset,
      ),
    ];
  }
}
