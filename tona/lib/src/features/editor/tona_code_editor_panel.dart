import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show DeviceGestureSettings, PointerScrollEvent, PointerSignalEvent;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show ScrollCacheExtent;
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../../core/protocol/studio_protocol.g.dart' show TrackId;
import '../../core/widgets/editor_zoom_surface.dart';
import '../../core/widgets/horizontal_edge_fade_mask.dart';
import '../../core/widgets/tona_scroll_behavior.dart';
import '../browser/browser_models.dart';
import '../export/project_file_tree_dialog.dart';
import '../preferences/theme_manager.dart';
import '../studio/timeline_ruler_and_markers.dart';
import '../visualizers_and_collab/inline_element_comment_popover.dart';
import '../visualizers_and_collab/visualizers_collab_and_agent_panel.dart';
import 'autocomplete_trigger.dart';
import 'code_pad_geometry.dart';
import 'code_pad_inline_viz_widgets.dart';
import 'code_pad_painters.dart';
import 'tona_code_editor_ot_composition.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export '../visualizers_and_collab/inline_element_comment_popover.dart';
export '../visualizers_and_collab/session_peer_chat_panel.dart';
export 'code_pad_geometry.dart';
export 'code_pad_inline_viz_widgets.dart';
export 'code_pad_painters.dart';

part 'tona_code_editor_autocomplete_part.dart';
part 'tona_code_editor_autocomplete_overlay_part.dart';
part 'tona_code_editor_canvas_part.dart';
part 'tona_code_editor_diagnostics_part.dart';
part 'tona_code_editor_ide_models_part.dart';
part 'tona_code_editor_find_hover_part.dart';
part 'tona_code_editor_find_hover_widgets_part.dart';
part 'tona_code_editor_live_pad_part.dart';
part 'tona_code_editor_live_pad_hitboxes_part.dart';
part 'tona_code_editor_macro_strip_part.dart';
part 'tona_code_editor_ribbons_part.dart';
part 'tona_code_editor_scrubber_card_part.dart';
part 'tona_code_editor_header_part.dart';
part 'tona_syntax_text_controller_part.dart';
part 'tona_syntax_tokenizer_part.dart';

StudioThemeData _resolveCodeEditorTheme(
  BuildContext context,
  TonaStudioController c,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgrTheme = c.themeManager.theme;
  if (scopeMgrTheme != null &&
      (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
          scopeMgrTheme.background.computeLuminance() > 0.45 ||
          (scoped != null &&
              scoped.background.computeLuminance() <= 0.45 &&
              mgrTheme.background.computeLuminance() <= 0.45))) {
    return scopeMgrTheme;
  }
  if (scoped != null &&
      (scoped.mode == StudioThemeMode.abletonLight ||
          scoped.background.computeLuminance() > 0.45 ||
          scoped.mode != mgrTheme.mode) &&
      mgrTheme.background.computeLuminance() <= 0.45) {
    return scoped;
  }
  return mgrTheme;
}

/// Complete Tona Code Editor panel with syntax highlighting, 1:1 word-wrap
/// aligned line numbers, configurable word wrap, peer cursors, Touch Autocomplete
/// strip, and In-Code Value Touch Scrub Ribbon (`VS.6.2`).
class TonaCodeEditorPanel extends StatefulWidget {
  const TonaCodeEditorPanel({
    required this.controller,
    this.showTrackFileTabs = true,
    this.initialWordWrap = false,
    super.key,
  });

  final TonaStudioController controller;
  final bool showTrackFileTabs;
  final bool initialWordWrap;

  /// Debounce duration applied to rapid incremental typing compiles (`M39.10`).
  static const Duration compileDebounceDuration = Duration(milliseconds: 180);

  static String formatInCodeDragReadout(
    InCodeValueLens valueLens,
    double dragVal,
  ) => _InCodeValueCardState.formatInCodeDragReadout(valueLens, dragVal);

  /// Triggers the floating `get_hover_info` tooltip for [charOffset] inside a mounted [TonaCodeEditorPanel] (`M39.10`).
  static Future<void> triggerHoverAtOffset(
    BuildContext context,
    int charOffset,
  ) async {
    final state = context.findAncestorStateOfType<_TonaCodeEditorPanelState>();
    if (state != null) {
      await state.triggerHoverAtOffset(charOffset);
    }
  }

  /// Triggers Go-to-Definition for the symbol at [charOffset] inside a mounted [TonaCodeEditorPanel] (`M39.10`).
  static bool triggerGoToDefinitionAtOffset(
    BuildContext context,
    int charOffset,
  ) {
    final state = context.findAncestorStateOfType<_TonaCodeEditorPanelState>();
    return state?.triggerGoToDefinition(charOffset) ?? false;
  }

  /// Async Go-to-Definition querying Rust SSOT on both Web WASM and Native FFI (`M39.10`).
  static Future<bool> triggerGoToDefinitionAtOffsetAsync(
    BuildContext context,
    int charOffset,
  ) async {
    final state = context.findAncestorStateOfType<_TonaCodeEditorPanelState>();
    if (state == null) return false;
    return state.triggerGoToDefinitionAtOffsetAsync(charOffset);
  }

  @override
  State<TonaCodeEditorPanel> createState() => _TonaCodeEditorPanelState();
}

class _TonaCodeEditorPanelState extends State<TonaCodeEditorPanel> {
  late final TonaSyntaxTextController _textController;
  final ScrollController _editorVerticalScroll = ScrollController();
  final ScrollController _gutterVerticalScroll = ScrollController();
  final ScrollController _editorHorizontalScroll = ScrollController();
  final ScrollController _autocompleteListScroll = ScrollController();
  final TextEditingController _findQueryController = TextEditingController();
  final TextEditingController _replaceController = TextEditingController();
  final FocusNode _editorFocusNode = FocusNode();
  final FocusNode _findFocusNode = FocusNode();
  bool _hadDiagnosticsVisible = false;
  int _lastExplicitFocusScriptSeq = 0;
  bool _internalChange = false;
  late bool _wordWrapEnabled;
  bool _autocompletePopupVisible = false;
  int _selectedCompletionIndex = 0;

  // M39.10 IDE state: Find & Replace, Hover Tooltip, Multi-Error Problems, & Debounced Compiles
  bool _findBarVisible = false;
  bool _replaceRowVisible = false;
  bool _findCaseSensitive = false;
  List<EditorFindMatch> _findMatches = const <EditorFindMatch>[];
  int _activeFindMatchIndex = -1;
  bool? _problemsExpandedOverride;
  Timer? _compileDebounceTimer;
  String? _pendingDebouncedCode;
  String? _pendingDebounceFile;
  String? _pendingDebounceBaseCode;
  int? _pendingDebounceBaseRevision;
  int _lastEditTimestampMs = 0;
  String _lastSeenFieldText = '';
  Timer? _hoverDebounceTimer;
  EditorHoverInfo? _activeHoverInfo;
  Offset _hoverAnchorOffset = Offset.zero;

  /// Triggers the floating hover tooltip card for [charOffset] (exposed for keyboard/tests, `M39.10`).
  Future<void> triggerHoverAtOffset(int charOffset) =>
      showHoverInfoAtOffset(charOffset);

  /// Triggers Go-to-Definition for the symbol under [charOffset] (`M39.10`).
  bool triggerGoToDefinition(int charOffset) =>
      triggerGoToDefinitionAtOffset(charOffset);

  /// Jumps the cursor directly to 1-indexed ([line], [column]) (`M39.10`).
  void jumpToProblemLocation(int line, int column) =>
      _jumpToLineAndColumn(line, column);

  String _lastSourceCode = '';
  String _lastActiveTrackFile = '';
  int _lastRevision = -1;
  int _lastCursorByteOffset = -1;
  int _lastActiveLineNumber = -1;
  bool _lastInCodeLineFilterEnabled = false;
  List<SemanticToken> _lastSemanticTokens = const <SemanticToken>[];
  List<TonaDiagnostic> _lastDiagnostics = const <TonaDiagnostic>[];
  List<TouchCompletionItem> _lastCompletions = const <TouchCompletionItem>[];
  RemotePeerEditHighlight? _lastRemoteEdit;
  List<PeerPresence> _lastPeers = const <PeerPresence>[];
  int _lastRemoteSlidiesSignature = 0;
  int _lastPresenceFramesSig = 0;
  int _lastWorkspaceTrackFilesSig = 0;
  int _cachedLineCount = 1;
  int _lastReviewCommentsSig = 0;
  String? _lastOpenCommentThreadId;
  double _lastEditorFontSize = 13.5;
  bool _lastEditorLigatures = true;
  bool _lastEditorRelativeLineNumbers = false;
  CodePadLayoutMode _lastCodePadLayoutMode = CodePadLayoutMode.split;
  CodePadInteractionMode _lastCodePadInteractionMode =
      CodePadInteractionMode.edit;
  bool _lastEditorInlinePlayhead = true;
  CodePadInlineVizMode _lastEditorInlineVizMode = CodePadInlineVizMode.compact;
  TonaDocumentLens? _lastDocumentLens;
  int _lastThemePresetIndex = -1;

  // Live Code Pad direct-manipulation & inline visualizer state
  final ValueNotifier<CodePadAuditionPulse?> _auditionPulseNotifier =
      ValueNotifier<CodePadAuditionPulse?>(null);
  final ValueNotifier<String?> _hoveredPadTokenKeyNotifier =
      ValueNotifier<String?>(null);
  final ValueNotifier<CodePadLiveScrubOverride?> _activeScrubOverrideNotifier =
      ValueNotifier<CodePadLiveScrubOverride?>(null);
  final ValueNotifier<_CodePadActiveHudState?> _activeScrubHudNotifier =
      ValueNotifier<_CodePadActiveHudState?>(null);
  final ValueNotifier<int> _scrollBucketNotifier = ValueNotifier<int>(0);
  bool _desktopQuickTokensVisible = false;
  Timer? _auditionPulseTimer;
  Offset? _activeScrubPointerDownGlobal;
  double? _activeScrubValue;
  _CodePadTagPopoverState? _activeTagPopover;
  Offset _noteDragTotalDelta = Offset.zero;
  _NoteDragAxis _noteDragAxis = _NoteDragAxis.undecided;
  int _noteDragSemitones = 0;
  double? _noteDragVelocity;
  DrumStepState? _drumPaintTargetState;
  int? _drumPaintLastStep;
  double? _drumPaintLastContentX;
  final Set<String> _pinnedVizIds = <String>{};
  CodePadMasterVizKind _masterVizKind = CodePadMasterVizKind.oscilloscope;

  String? _cachedPadSource;
  TextStyle? _cachedPadStyle;
  double _cachedPadWidth = -1.0;
  bool _cachedPadWrap = true;
  bool _cachedPadLightMode = false;
  bool _cachedPadMainSynced = false;
  TextScaler? _cachedPadScaler;
  TonaDocumentLens? _cachedPadLens;
  CodePadGeometrySnapshot? _cachedCodePadGeometry;

  /// Standard `TextField` cursor width and `RenderEditable` trailing caret gap (`cursorWidth + 1.0`).
  static const double _editorCursorWidth = 2.0;
  static const double _renderEditableCaretGap = 1.0;

  String? _cachedLayoutSource;
  TextStyle? _cachedLayoutStyle;
  double _cachedLayoutWidth = -1.0;
  bool _cachedLayoutWrap = true;
  int _cachedLayoutTotalCount = -1;
  TextScaler? _cachedLayoutScaler;
  List<SemanticToken>? _cachedLayoutTokens;
  EditorGutterLineLayout? _cachedGutterLayout;

  StudioThemeData _effectiveEditorTheme(BuildContext context) =>
      _resolveCodeEditorTheme(context, widget.controller);

  int _computeThemePresetSignature(TonaStudioController c) {
    final t = c.themeManager.theme;
    return Object.hash(
      c.preferencesVm.themePreset.index,
      c.themeManager.mode.index,
      c.themeManager.isHighContrastOled,
      t.background,
      t.surface,
      t.interactiveSurface,
      t.card,
      t.divider,
      t.primaryText,
      t.secondaryText,
      t.accentCyan,
    );
  }

  static int _countLines(String s) {
    int count = 1;
    for (int i = 0; i < s.length; i++) {
      if (s.codeUnitAt(i) == 0x0A) count++;
    }
    return count;
  }

  void _rebuildEditor([VoidCallback? fn]) {
    if (mounted) {
      setState(fn ?? () {});
    }
  }

  int _computeReviewCommentsSig(TonaStudioController c) => Object.hashAll(
    c.reviewCommentThreads.map(
      (ReviewCommentThread t) =>
          Object.hash(t.id, t.isResolved, t.messages.length),
    ),
  );

  int _computePresenceFramesSig(TonaStudioController c) => Object.hashAll(
    c.remotePresenceFrames.map(
      (EphemeralPeerPresenceFrame f) =>
          Object.hash(f.peerId, f.cursorLine, f.cursorCol, f.selectedTrackId),
    ),
  );

  void _captureEditorSnapshot() {
    final c = widget.controller;
    final activeCode = c.activeFileSourceCode;
    if (_lastSourceCode != activeCode) {
      _cachedLineCount = _countLines(activeCode);
    }
    _lastSourceCode = activeCode;
    _lastActiveTrackFile = c.activeTrackFile;
    _lastRevision = c.revision;
    _lastCursorByteOffset = c.cursorByteOffset;
    _lastActiveLineNumber = c.activeLineNumber;
    _lastInCodeLineFilterEnabled = c.inCodeLineFilterEnabled;
    _lastSemanticTokens = c.lens.semanticTokens;
    _lastDiagnostics = c.lens.diagnostics;
    _lastCompletions = c.completions;
    _lastRemoteEdit = c.lastRemoteEdit;
    _lastPeers = c.peers;
    _lastRemoteSlidiesSignature = Object.hashAll(
      c.remoteActiveSlidies.values.map(
        (RemoteSliderSlidieState s) => Object.hash(s.paramName, s.value),
      ),
    );
    _lastPresenceFramesSig = _computePresenceFramesSig(c);
    _lastWorkspaceTrackFilesSig = Object.hashAll(c.workspaceTrackFiles);
    _lastReviewCommentsSig = _computeReviewCommentsSig(c);
    _lastOpenCommentThreadId = c.activeOpenCommentThreadId;
    final p = c.preferencesVm;
    _lastEditorFontSize = p.editorFontSize;
    _lastEditorLigatures = p.editorLigaturesEnabled;
    _lastEditorRelativeLineNumbers = p.editorRelativeLineNumbers;
    _lastCodePadLayoutMode = c.codePadLayoutMode;
    _lastCodePadInteractionMode = c.codePadInteractionMode;
    _lastEditorInlinePlayhead = p.editorInlinePlayhead;
    _lastEditorInlineVizMode = p.editorInlineVizMode;
    _lastDocumentLens = c.lens;
    _lastThemePresetIndex = _computeThemePresetSignature(c);
  }

  bool _hasEditorRelevantChange() {
    final c = widget.controller;
    final slidiesSig = Object.hashAll(
      c.remoteActiveSlidies.values.map(
        (RemoteSliderSlidieState s) => Object.hash(s.paramName, s.value),
      ),
    );
    final p = c.preferencesVm;
    return _lastSourceCode != c.activeFileSourceCode ||
        _lastActiveTrackFile != c.activeTrackFile ||
        _lastRevision != c.revision ||
        _lastCursorByteOffset != c.cursorByteOffset ||
        _lastExplicitFocusScriptSeq != c.explicitFocusScriptSeq ||
        _lastActiveLineNumber != c.activeLineNumber ||
        _lastInCodeLineFilterEnabled != c.inCodeLineFilterEnabled ||
        !identical(_lastSemanticTokens, c.lens.semanticTokens) ||
        !identical(_lastDiagnostics, c.lens.diagnostics) ||
        !identical(_lastCompletions, c.completions) ||
        _lastRemoteEdit != c.lastRemoteEdit ||
        !identical(_lastPeers, c.peers) ||
        _lastRemoteSlidiesSignature != slidiesSig ||
        _lastPresenceFramesSig != _computePresenceFramesSig(c) ||
        _lastWorkspaceTrackFilesSig != Object.hashAll(c.workspaceTrackFiles) ||
        _lastReviewCommentsSig != _computeReviewCommentsSig(c) ||
        _lastOpenCommentThreadId != c.activeOpenCommentThreadId ||
        _lastEditorFontSize != p.editorFontSize ||
        _lastEditorLigatures != p.editorLigaturesEnabled ||
        _lastEditorRelativeLineNumbers != p.editorRelativeLineNumbers ||
        _lastCodePadLayoutMode != c.codePadLayoutMode ||
        _lastCodePadInteractionMode != c.codePadInteractionMode ||
        _lastEditorInlinePlayhead != p.editorInlinePlayhead ||
        _lastEditorInlineVizMode != p.editorInlineVizMode ||
        !identical(_lastDocumentLens, c.lens) ||
        _lastThemePresetIndex != _computeThemePresetSignature(c);
  }

  static const double _kHitboxScrollBucketPx = 240.0;

  void _syncGutterScroll() {
    if (_editorVerticalScroll.hasClients) {
      final scrollY = safeCodePadScrollOffset(_editorVerticalScroll);
      final nextBucket = (scrollY / _kHitboxScrollBucketPx).floor();
      if (_scrollBucketNotifier.value != nextBucket) {
        _scrollBucketNotifier.value = nextBucket;
      }
      if (_gutterVerticalScroll.hasClients) {
        final maxOffset = _gutterVerticalScroll.position.maxScrollExtent;
        final target = scrollY.clamp(0.0, maxOffset);
        if ((_gutterVerticalScroll.offset - target).abs() > 0.5) {
          _gutterVerticalScroll.jumpTo(target);
        }
      }
    }
  }

  void _flushPendingEditorSyncOnTransportPlay() {
    if (_pendingDebouncedCode == null &&
        mounted &&
        _textController.text != widget.controller.activeFileSourceCode) {
      _pendingDebouncedCode = _textController.text;
    }
    _flushDebouncedCompile(quantized: false);
  }

  @override
  void initState() {
    super.initState();
    _wordWrapEnabled = widget.initialWordWrap;
    final initialCode = widget.controller.activeFileSourceCode;
    _lastSeenFieldText = initialCode;
    _textController = TonaSyntaxTextController(text: initialCode);
    _textController.selection = TextSelection.collapsed(
      offset: widget.controller.cursorByteOffset.clamp(0, initialCode.length),
    );
    final isMainFile = widget.controller.activeTrackFile == 'main.tona';
    final initialActiveCode = widget.controller.activeFileSourceCode;
    _textController.updateSyntaxMetadata(
      tokens:
          isMainFile
              ? widget.controller.lens.semanticTokens
              : TonaSyntaxTextController.tokenizeSource(initialActiveCode),
      diagnostics: _resolveActiveFileDiagnostics(),
      remoteEdit: isMainFile ? widget.controller.lastRemoteEdit : null,
      source: initialActiveCode,
    );
    _cachedLineCount = _countLines(initialActiveCode);
    _captureEditorSnapshot();
    _syncLivePlaybackCodeHighlight(notifyRebuild: false);
    _editorVerticalScroll.addListener(_syncGutterScroll);
    widget.controller.registerPendingCodeEditorSyncFlush(
      _flushPendingEditorSyncOnTransportPlay,
    );
    widget.controller.addListener(_onStudioControllerChanged);
    widget.controller.preferencesVm.addListener(_onStudioControllerChanged);
    widget.controller.themeManager.addListener(_onStudioControllerChanged);
    widget.controller.telemetryNotifier.addListener(_onTelemetryTick);
    widget.controller.registerPendingEditorFlush(
      () => _flushDebouncedCompile(quantized: false),
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      if (widget.controller.completions.isEmpty) {
        widget.controller.refreshCompletions(
          widget.controller.cursorByteOffset,
        );
      }
      if (_editorVerticalScroll.hasClients &&
          _editorVerticalScroll.offset > 0.0 &&
          (widget.controller.activeLineNumber <= 8 ||
              _editorVerticalScroll.position.maxScrollExtent <= 40.0)) {
        _editorVerticalScroll.jumpTo(0.0);
        _syncGutterScroll();
      }
    });
  }

  (int, int)? _activeSectionLineRange;
  String _activeSectionName = 'intro';
  bool _lastIsPlaying = false;
  String? _cachedSplitSource;
  List<String> _cachedSplitLines = const <String>[''];
  final Map<String, (int, int)?> _cachedSectionRangeMap =
      <String, (int, int)?>{};

  List<String> _linesForSource(String source) {
    if (_cachedSplitSource == source) return _cachedSplitLines;
    _cachedSplitSource = source;
    _cachedSplitLines =
        source.isEmpty ? const <String>[''] : source.split('\n');
    _cachedSectionRangeMap.clear();
    return _cachedSplitLines;
  }

  (int, int)? _resolveCachedSectionLineRange(
    String source,
    String sectionName,
    int? hintLine,
  ) {
    if (source.isEmpty) return null;
    final lines = _linesForSource(source);
    final cacheKey = '${sectionName.toLowerCase()}|${hintLine ?? -1}';
    if (_cachedSectionRangeMap.containsKey(cacheKey)) {
      return _cachedSectionRangeMap[cacheKey];
    }
    final resolved = _resolveSectionLineRangeFromLines(
      lines,
      sectionName,
      hintLine,
    );
    _cachedSectionRangeMap[cacheKey] = resolved;
    return resolved;
  }

  static (int, int)? _resolveSectionLineRangeFromLines(
    List<String> lines,
    String sectionName,
    int? hintLine,
  ) {
    if (lines.isEmpty) return null;
    final targetTag = '#${sectionName.toLowerCase()}';
    int startIdx = -1;
    if (hintLine != null && hintLine >= 1 && hintLine <= lines.length) {
      final candidate = lines[hintLine - 1].toLowerCase();
      if (candidate.contains(targetTag) || candidate.contains('{')) {
        startIdx = hintLine - 1;
      }
    }
    if (startIdx < 0) {
      for (int i = 0; i < lines.length; i++) {
        final raw = lines[i];
        final commentPos = raw.indexOf('//');
        final codePart =
            (commentPos >= 0 ? raw.substring(0, commentPos) : raw)
                .toLowerCase();
        final tagIdx = codePart.indexOf(targetTag);
        if (tagIdx >= 0 && codePart.contains('{')) {
          final afterIdx = tagIdx + targetTag.length;
          final validBoundary =
              afterIdx >= codePart.length ||
              !TonaSyntaxTextController._isIdentPart(
                codePart.codeUnitAt(afterIdx),
              );
          if (validBoundary) {
            startIdx = i;
            break;
          }
        }
      }
    }
    if (startIdx < 0) return null;
    int braceDepth = 0;
    bool seenOpenBrace = false;
    for (int i = startIdx; i < lines.length; i++) {
      final raw = lines[i];
      final commentPos = raw.indexOf('//');
      final codePart = commentPos >= 0 ? raw.substring(0, commentPos) : raw;
      for (int c = 0; c < codePart.length; c++) {
        final cu = codePart.codeUnitAt(c);
        if (cu == 0x7B) {
          braceDepth++;
          seenOpenBrace = true;
        } else if (cu == 0x7D) {
          braceDepth--;
          if (seenOpenBrace && braceDepth <= 0) {
            return (startIdx + 1, i + 1);
          }
        }
      }
    }
    return (startIdx + 1, lines.length);
  }

  void _onTelemetryTick() => _syncLivePlaybackCodeHighlight();

  void _syncLivePlaybackCodeHighlight({bool notifyRebuild = true}) {
    final c = widget.controller;
    final tele = c.telemetryNotifier.value;
    final isPlaying = c.isPlaying;
    final beat =
        isPlaying && tele.currentBeat > 0.0 ? tele.currentBeat : c.currentBeat;
    final rawSec = (tele.activeSection ?? '').trim();
    SectionLens? matchedSec;
    final sections = c.lens.sections;
    if (rawSec.isNotEmpty) {
      final clean = rawSec.startsWith('#') ? rawSec.substring(1) : rawSec;
      for (final sec in sections) {
        final secClean =
            sec.name.startsWith('#') ? sec.name.substring(1) : sec.name;
        if (secClean.toLowerCase() == clean.toLowerCase()) {
          matchedSec = sec;
          break;
        }
      }
    }
    double totalSongBeats = 0.0;
    for (final sec in sections) {
      final end = sec.startBeat + sec.durationBeats;
      if (end > totalSongBeats) totalSongBeats = end;
    }
    final wrappedBeat = totalSongBeats > 0.0 ? (beat % totalSongBeats) : beat;
    if (matchedSec == null && sections.isNotEmpty) {
      for (final sec in sections) {
        if (wrappedBeat >= sec.startBeat &&
            wrappedBeat < sec.startBeat + math.max(1.0, sec.durationBeats)) {
          matchedSec = sec;
          break;
        }
      }
      matchedSec ??= sections.first;
    }
    final resolvedSecName =
        matchedSec != null
            ? (matchedSec.name.startsWith('#')
                ? matchedSec.name.substring(1)
                : matchedSec.name)
            : (rawSec.startsWith('#')
                ? rawSec.substring(1)
                : (rawSec.isNotEmpty ? rawSec : 'intro'));
    final isMainFile = c.activeTrackFile == 'main.tona';
    final nextRange =
        isMainFile
            ? _resolveCachedSectionLineRange(
              _textController.text,
              resolvedSecName,
              matchedSec?.statementSpan.line,
            )
            : null;
    final gutterOrPlayStateChanged =
        _activeSectionLineRange != nextRange || _lastIsPlaying != isPlaying;
    final highlightChanged =
        gutterOrPlayStateChanged || _activeSectionName != resolvedSecName;
    _activeSectionName = resolvedSecName;
    if (!highlightChanged) return;
    _activeSectionLineRange = nextRange;
    _lastIsPlaying = isPlaying;
    // Keep code text completely calm during playback (no rapid per-step token blinking
    // or repeated full-document TextSpan relayouts).
    _textController.updateLivePlaybackHighlight(
      activeSectionLines: isPlaying ? nextRange : null,
      activeSixteenthStep: null,
      activeSectionBeat: null,
      activeSourceSpans: const <(int, int, double)>[],
      isPlaying: false,
    );
    if (notifyRebuild && gutterOrPlayStateChanged && mounted) {
      setState(() {});
    }
  }

  @override
  void didUpdateWidget(covariant TonaCodeEditorPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialWordWrap != widget.initialWordWrap) {
      _wordWrapEnabled = widget.initialWordWrap;
    }
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.unregisterPendingCodeEditorSyncFlush(
        _flushPendingEditorSyncOnTransportPlay,
      );
      oldWidget.controller.registerPendingEditorFlush(null);
      oldWidget.controller.removeListener(_onStudioControllerChanged);
      oldWidget.controller.preferencesVm.removeListener(
        _onStudioControllerChanged,
      );
      oldWidget.controller.themeManager.removeListener(
        _onStudioControllerChanged,
      );
      oldWidget.controller.telemetryNotifier.removeListener(_onTelemetryTick);
      widget.controller.registerPendingCodeEditorSyncFlush(
        _flushPendingEditorSyncOnTransportPlay,
      );
      widget.controller.registerPendingEditorFlush(
        () => _flushDebouncedCompile(quantized: false),
      );
      widget.controller.addListener(_onStudioControllerChanged);
      widget.controller.preferencesVm.addListener(_onStudioControllerChanged);
      widget.controller.themeManager.addListener(_onStudioControllerChanged);
      widget.controller.telemetryNotifier.addListener(_onTelemetryTick);
      _onStudioControllerChanged();
    }
  }

  @override
  void dispose() {
    widget.controller.unregisterPendingCodeEditorSyncFlush(
      _flushPendingEditorSyncOnTransportPlay,
    );
    _compileDebounceTimer?.cancel();
    _hoverDebounceTimer?.cancel();
    _auditionPulseTimer?.cancel();
    _auditionPulseNotifier.dispose();
    _hoveredPadTokenKeyNotifier.dispose();
    _activeScrubOverrideNotifier.dispose();
    _activeScrubHudNotifier.dispose();
    _scrollBucketNotifier.dispose();
    _editorVerticalScroll.removeListener(_syncGutterScroll);
    _editorVerticalScroll.dispose();
    _gutterVerticalScroll.dispose();
    _editorHorizontalScroll.dispose();
    _autocompleteListScroll.dispose();
    _findQueryController.dispose();
    _replaceController.dispose();
    _editorFocusNode.dispose();
    _findFocusNode.dispose();
    widget.controller.removeListener(_onStudioControllerChanged);
    widget.controller.preferencesVm.removeListener(_onStudioControllerChanged);
    widget.controller.themeManager.removeListener(_onStudioControllerChanged);
    widget.controller.telemetryNotifier.removeListener(_onTelemetryTick);
    widget.controller.registerPendingEditorFlush(null);
    _textController.dispose();
    super.dispose();
  }

  void _onStudioControllerChanged() {
    _syncLivePlaybackCodeHighlight();
    if (!_hasEditorRelevantChange()) return;
    final fileOrSourceChanged =
        _lastActiveTrackFile != widget.controller.activeTrackFile ||
        _lastSourceCode != widget.controller.activeFileSourceCode;
    if (fileOrSourceChanged) {
      _activeTagPopover = null;
      _hoveredPadTokenKeyNotifier.value = null;
      _activeScrubOverrideNotifier.value = null;
      _activeScrubHudNotifier.value = null;
    }
    _captureEditorSnapshot();
    final isMainFile = widget.controller.activeTrackFile == 'main.tona';
    final activeCode = widget.controller.activeFileSourceCode;
    final activeDiagnostics = _resolveActiveFileDiagnostics();
    _textController.updateSyntaxMetadata(
      tokens:
          isMainFile
              ? widget.controller.lens.semanticTokens
              : TonaSyntaxTextController.tokenizeSource(activeCode),
      diagnostics: activeDiagnostics,
      remoteEdit: isMainFile ? widget.controller.lastRemoteEdit : null,
      source: activeCode,
    );
    final diagnosticsNowVisible = activeDiagnostics.isNotEmpty;
    final diagnosticsJustAppeared =
        diagnosticsNowVisible && !_hadDiagnosticsVisible;
    _hadDiagnosticsVisible = diagnosticsNowVisible;
    final explicitFocusSeq = widget.controller.explicitFocusScriptSeq;
    final hasExplicitCursorJump =
        explicitFocusSeq != _lastExplicitFocusScriptSeq;
    _lastExplicitFocusScriptSeq = explicitFocusSeq;
    final targetOffset = widget.controller.cursorByteOffset.clamp(
      0,
      activeCode.length,
    );
    final currentActiveFile = widget.controller.activeTrackFile;
    if (!_internalChange &&
        _pendingDebouncedCode != null &&
        _pendingDebounceFile != null &&
        _pendingDebounceFile != currentActiveFile) {
      // Tab switched during debounce window: flush the pending edit onto its original file
      // instead of grafting its diff onto the newly selected file (`H6`).
      _flushDebouncedCompile(quantized: false);
    }
    if (!_internalChange &&
        _pendingDebouncedCode != null &&
        _pendingDebounceBaseCode != null &&
        (_pendingDebounceFile == null ||
            _pendingDebounceFile == currentActiveFile) &&
        activeCode != _pendingDebounceBaseCode &&
        activeCode != _pendingDebouncedCode) {
      final composedRes = _composePendingLocalEditOntoRemoteWithCursor(
        baseCode: _pendingDebounceBaseCode!,
        localCode: _pendingDebouncedCode!,
        remoteCode: activeCode,
        localCursor: _textController.selection.baseOffset,
      );
      _pendingDebounceBaseCode = activeCode;
      _pendingDebounceBaseRevision = widget.controller.revision;
      _pendingDebouncedCode = composedRes.text;
      _lastSeenFieldText = composedRes.text;
      final clampedSel = composedRes.cursor.clamp(0, composedRes.text.length);
      _textController.value = TextEditingValue(
        text: composedRes.text,
        selection: TextSelection.collapsed(offset: clampedSel),
      );
      _syncLivePlaybackCodeHighlight(notifyRebuild: false);
    } else if (!_internalChange &&
        _pendingDebouncedCode == null &&
        _textController.text != activeCode) {
      _lastSeenFieldText = activeCode;
      _textController.value = TextEditingValue(
        text: activeCode,
        selection: TextSelection.collapsed(offset: targetOffset),
      );
      _syncLivePlaybackCodeHighlight(notifyRebuild: false);
    } else if (!_internalChange &&
        (!_editorFocusNode.hasFocus || hasExplicitCursorJump) &&
        _pendingDebouncedCode == null &&
        _textController.selection.baseOffset != targetOffset) {
      _textController.selection = TextSelection.collapsed(offset: targetOffset);
    }
    if (diagnosticsJustAppeared && _editorFocusNode.hasFocus) {
      _ensureCaretLineVisible();
    } else if (!_internalChange && hasExplicitCursorJump) {
      final jumpLine = widget.controller.activeLineNumber;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        _scrollToEditorLine(jumpLine);
      });
    }
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) => _buildCodeEditorRoot(context);
}
