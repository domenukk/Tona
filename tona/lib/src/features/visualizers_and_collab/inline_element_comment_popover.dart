import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../preferences/theme_manager.dart';
import '../studio/timeline_ruler_and_markers.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'inline_element_comment_dialog_part.dart';

/// Formats a snake_case UI element kind into a human-readable header label (`M11.45`).
String formatCommentElementKindLabel(String rawKind) => switch (rawKind) {
  'track_header' => 'Track',
  'device_card' => 'Device',
  'arrangement_clip' => 'Clip',
  'pattern_header' => 'Pattern',
  'code_line' => 'Code Line',
  'timeline_bar' => 'Timeline Bar',
  _ => () {
    final parts = rawKind.split('_').where((String p) => p.isNotEmpty);
    return parts.isEmpty
        ? rawKind
        : parts
            .map((String p) => '${p[0].toUpperCase()}${p.substring(1)}')
            .join(' ');
  }(),
};

/// Computes the 0-indexed character/byte offset for the start of 1-based [line1Based] in [source].
int resolveByteOffsetForScriptLine(String source, int line1Based) {
  if (line1Based <= 1 || source.isEmpty) return 0;
  int currentLine = 1;
  for (int i = 0; i < source.length; i++) {
    if (source.codeUnitAt(i) == 0x0A && ++currentLine == line1Based) {
      return (i + 1).clamp(0, source.length);
    }
  }
  return source.length;
}

/// Resolves the active remote peer `(displayName, color, detail)` touching the given UI element or `.tona` line (`M8.10`).
(String, Color, String)? resolveRemoteActiveEditPeer(
  TonaStudioController? controller, {
  String? elementKind,
  String? trackId,
  String? clipId,
  String? deviceId,
  double? barBeat,
  int? line,
}) {
  if (controller == null) return null;
  final targetLine =
      line ??
      ((elementKind != null ||
              trackId != null ||
              deviceId != null ||
              barBeat != null)
          ? controller.resolveScriptLineForUiElement(
            elementKind: elementKind,
            trackId: trackId,
            deviceId: deviceId,
            barBeat: barBeat,
          )
          : null);
  final edit = controller.lastRemoteEdit;
  if (edit != null) {
    final editLine = edit.resolveLineInSource(controller.activeFileSourceCode);
    final isGlobal =
        elementKind == null &&
        trackId == null &&
        clipId == null &&
        deviceId == null &&
        barBeat == null &&
        line == null;
    bool lineMatchesTrack = false;
    if (trackId != null && controller.activeFileSourceCode.isNotEmpty) {
      final srcLines = controller.activeFileSourceCode.split('\n');
      if (editLine >= 1 && editLine <= srcLines.length) {
        final editedText = srcLines[editLine - 1];
        lineMatchesTrack = editedText.contains(trackId);
        if (!lineMatchesTrack &&
            (editedText.startsWith(' ') || editedText.startsWith('\t'))) {
          final assignPattern = RegExp(
            r'^' + RegExp.escape(trackId) + r'(?:\s*=|\.)',
          );
          for (int idx = editLine - 2; idx >= 0; idx--) {
            final prev = srcLines[idx];
            if (prev.trim().isEmpty) break;
            if (!prev.startsWith(' ') && !prev.startsWith('\t')) {
              lineMatchesTrack = assignPattern.hasMatch(prev.trimLeft());
              break;
            }
          }
        }
      }
    }
    if (isGlobal ||
        (targetLine != null && editLine == targetLine) ||
        lineMatchesTrack) {
      return (edit.displayName, edit.peerColor, 'Ln $editLine');
    }
  }
  for (final frame in controller.remotePresenceFrames) {
    if (clipId != null && frame.selectedClipId == clipId) {
      return (frame.displayName, frame.resolvedColor, clipId);
    }
    final scrub = frame.activeKnobDrag;
    if (deviceId != null && scrub != null) {
      final trackOk =
          trackId == null ||
          scrub.trackId.isEmpty ||
          scrub.trackId.toLowerCase() == trackId.toLowerCase();
      if (trackOk &&
          (scrub.paramId.toLowerCase().contains(deviceId.toLowerCase()) ||
              frame.selectedTrackId == trackId)) {
        return (frame.displayName, frame.resolvedColor, scrub.paramId);
      }
    }
    if (targetLine != null && frame.cursorLine == targetLine) {
      return (frame.displayName, frame.resolvedColor, 'Ln $targetLine');
    }
    if (trackId != null &&
        (frame.selectedTrackId == trackId || scrub?.trackId == trackId)) {
      return (
        frame.displayName,
        frame.resolvedColor,
        scrub?.paramId ?? trackId,
      );
    }
  }
  return null;
}

/// Resolves the highlight [Color] when a remote peer is actively editing or focusing an element (`M8.10`).
Color? resolveRemoteActiveEditColor(
  TonaStudioController? controller, {
  String? elementKind,
  String? trackId,
  String? clipId,
  String? deviceId,
  double? barBeat,
  int? line,
}) =>
    resolveRemoteActiveEditPeer(
      controller,
      elementKind: elementKind,
      trackId: trackId,
      clipId: clipId,
      deviceId: deviceId,
      barBeat: barBeat,
      line: line,
    )?.$2;

final BoxDecoration _kTransparentBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

TextStyle _monoText(
  double size,
  Color color, [
  FontWeight weight = FontWeight.w400,
]) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: size,
  height: 1.0,
  fontWeight: weight,
  color: color,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
);

bool _isLightCommentTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

/// Resolves the active [StudioThemeData] for inline comment widgets, preferring a non-default
/// [StudioThemeScope] theme when `controller.themeManager` is still on a default dark theme.
StudioThemeData _resolveInlineCommentTheme(
  BuildContext context,
  TonaStudioController controller,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final mgr = scope?.themeManager?.theme, raw = scope?.theme;
  final scoped =
      (mgr != null &&
              (_isLightCommentTheme(mgr) ||
                  (raw != null && raw.background.computeLuminance() <= 0.45)))
          ? mgr
          : (raw ?? mgr);
  final ctrl = controller.themeManager.theme;
  return (!_isLightCommentTheme(ctrl) &&
          scoped != null &&
          (_isLightCommentTheme(scoped) || scoped.mode != ctrl.mode))
      ? scoped
      : ((mgr != null && _isLightCommentTheme(mgr)) ? mgr : ctrl);
}

/// Convenience alias extension for resolving an inline element comment thread (`M14.468`).
extension InlineElementCommentControllerExt on TonaStudioController {
  void resolveElementComment(String threadId) => resolveReviewComment(threadId);
}

/// Compact glowing pill rendered when a remote peer actively edits or focuses a track or `.tona` line (`M8.10`).
class RemoteActiveEditPill extends StatelessWidget {
  const RemoteActiveEditPill({
    required this.controller,
    this.trackId,
    this.line,
    this.deviceId,
    this.clipId,
    this.compact = false,
    super.key,
  });

  final TonaStudioController controller;
  final String? trackId, deviceId, clipId;
  final int? line;
  final bool compact;

  static String _compactPeerLabel(String peerName) {
    final trimmed = peerName.trim();
    if (trimmed.length <= 5) return trimmed;
    final parts = trimmed.split(' ').where((s) => s.isNotEmpty).toList();
    if (parts.length >= 2) {
      final firstChar = parts.first[0].toUpperCase();
      final tail = parts.last;
      if (tail.length <= 4) return '$firstChar$tail';
    }
    return trimmed.substring(0, 5);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final active = resolveRemoteActiveEditPeer(
        controller,
        trackId: trackId,
        clipId: clipId,
        deviceId: deviceId,
        line: line,
      );
      if (active == null) return const SizedBox.shrink();
      final studioTheme = _resolveInlineCommentTheme(context, controller);
      final isLightMode = _isLightCommentTheme(studioTheme);
      final (peerName, rawPeerColor, detail) = active;
      final peerColor =
          (isLightMode && rawPeerColor.computeLuminance() > 0.22)
              ? Color.lerp(rawPeerColor, const Color(0xFF0F172A), 0.58)!
              : rawPeerColor;
      final keySuffix = trackId ?? line ?? 'global';
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          if (trackId != null && trackId!.isNotEmpty) {
            controller.selectInstrument(trackId);
          } else if (line != null) {
            final off = resolveByteOffsetForScriptLine(
              controller.activeFileSourceCode,
              line!,
            );
            controller.setCodeDrawerVisible(true);
            controller.updateCursorOffset(off);
          }
        },
        child: Tooltip(
          message: '$peerName · $detail',
          child: Container(
            key: Key('remote_active_edit_pill_$keySuffix'),
            height: 18.0,
            constraints: compact ? const BoxConstraints(maxWidth: 44.0) : null,
            padding: EdgeInsets.symmetric(
              horizontal: compact ? 3.0 : 4.5,
              vertical: 1.0,
            ),
            decoration: _kTransparentBadgeDeco,
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Container(
                    width: 5.0,
                    height: 5.0,
                    decoration: BoxDecoration(
                      color: peerColor,
                      shape: BoxShape.circle,
                    ),
                  ),
                  const SizedBox(width: 2.5),
                  Flexible(
                    child: Text(
                      compact
                          ? _compactPeerLabel(peerName)
                          : (trackId != null &&
                                  deviceId == null &&
                                  clipId == null &&
                                  line == null
                              ? peerName
                              : '$peerName · $detail'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: _monoText(10.0, peerColor, FontWeight.w700),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// Reusable inline `.tona`-line-mapped comment badge and popover trigger (`M8.10`).
class InlineElementCommentBadge extends StatelessWidget {
  const InlineElementCommentBadge({
    required this.controller,
    required this.elementKind,
    required this.elementId,
    this.trackId,
    this.deviceId,
    this.barBeat,
    this.explicitLine,
    this.compact = true,
    this.showLineNumber = true,
    super.key,
  });

  final TonaStudioController controller;
  final String elementKind, elementId;
  final String? trackId, deviceId;
  final double? barBeat;
  final int? explicitLine;
  final bool compact;
  final bool showLineNumber;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveInlineCommentTheme(context, controller);
      final isLightMode = _isLightCommentTheme(studioTheme);
      final activeAmber =
          isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
      final resolvedLine = controller.resolveScriptLineForUiElement(
        elementKind: elementKind,
        trackId: trackId,
        deviceId: deviceId,
        barBeat: barBeat,
        explicitLine: explicitLine,
      );
      final openComments = controller
          .commentsForElement(
            elementKind: elementKind,
            elementId: elementId,
            line: resolvedLine,
            trackId: trackId,
            deviceId: deviceId,
            barBeat: barBeat,
          )
          .where((ReviewCommentThread t) => !t.isResolved)
          .toList(growable: false);
      final activePeer = resolveRemoteActiveEditPeer(
        controller,
        trackId: trackId,
        deviceId: deviceId,
        line: resolvedLine,
      );
      final hasComments = openComments.isNotEmpty;
      final rawPeerColor = activePeer?.$2;
      final peerColor =
          (rawPeerColor != null &&
                  isLightMode &&
                  rawPeerColor.computeLuminance() > 0.22)
              ? Color.lerp(rawPeerColor, const Color(0xFF0F172A), 0.45)!
              : rawPeerColor;
      final showLine =
          showLineNumber &&
          elementKind != 'track_header' &&
          resolvedLine != null;

      return Tooltip(
        message:
            hasComments
                ? '${openComments.length} comment(s) on $elementId (Ln ${resolvedLine ?? 1})'
                : 'Add comment on $elementId (Ln ${resolvedLine ?? 1})',
        child: TonaZeroLatencyTap.ink(
          gestureKey: Key('inline_comment_badge_${elementKind}_$elementId'),
          onTap:
              () => showInlineElementCommentDialog(
                context,
                controller: controller,
                elementKind: elementKind,
                elementId: elementId,
                trackId: trackId,
                deviceId: deviceId,
                barBeat: barBeat,
                explicitLine: explicitLine,
              ),
          onDoubleTap:
              hasComments
                  ? () {
                    for (final thread in openComments) {
                      controller.resolveElementComment(thread.id);
                    }
                  }
                  : null,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            height: 18.0,
            padding: EdgeInsets.symmetric(
              horizontal: hasComments ? (showLine ? 4.0 : 3.0) : 3.5,
            ),
            decoration: BoxDecoration(
              color:
                  hasComments
                      ? activeAmber.withValues(alpha: 0.18)
                      : (peerColor != null
                          ? peerColor.withValues(alpha: 0.16)
                          : studioTheme.interactiveSurface.withValues(
                            alpha: 0.45,
                          )),
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color:
                    hasComments
                        ? activeAmber
                        : (peerColor ?? studioTheme.divider),
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (peerColor != null)
                    Container(
                      width: 4.5,
                      height: 4.5,
                      margin: const EdgeInsets.only(right: 2.0),
                      decoration: BoxDecoration(
                        color: peerColor,
                        shape: BoxShape.circle,
                      ),
                    ),
                  TonaSvgIcon(
                    TonaIcon.chatBubble,
                    size: hasComments ? 9.5 : 10.5,
                    color:
                        hasComments
                            ? activeAmber
                            : (peerColor ?? studioTheme.mutedText),
                  ),
                  if (hasComments) ...<Widget>[
                    const SizedBox(width: 1.5),
                    Text(
                      '${openComments.length}',
                      style: _monoText(10.0, activeAmber, FontWeight.w800),
                    ),
                    if (showLine) ...<Widget>[
                      const SizedBox(width: 2.5),
                      Text(
                        'Ln $resolvedLine',
                        style: _monoText(
                          10.0,
                          studioTheme.secondaryText,
                          FontWeight.w600,
                        ),
                      ),
                    ],
                  ],
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// Opens the interactive `.tona`-line-mapped comment thread dialog for any studio UI element (`M8.10`).
Future<void> showInlineElementCommentDialog(
  BuildContext context, {
  required TonaStudioController controller,
  required String elementKind,
  required String elementId,
  String? trackId,
  String? deviceId,
  double? barBeat,
  int? explicitLine,
}) {
  final scoped = StudioThemeScope.maybeOf(context);
  return showDialog<void>(
    context: context,
    builder: (BuildContext ctx) {
      final dialog = InlineElementCommentDialog(
        controller: controller,
        elementKind: elementKind,
        elementId: elementId,
        trackId: trackId,
        deviceId: deviceId,
        barBeat: barBeat,
        explicitLine: explicitLine,
      );
      return scoped != null
          ? StudioThemeScope(
            theme: scoped.theme,
            themeManager: scoped.themeManager,
            child: dialog,
          )
          : dialog;
    },
  );
}

class InlineElementCommentDialog extends StatefulWidget {
  const InlineElementCommentDialog({
    required this.controller,
    required this.elementKind,
    required this.elementId,
    this.trackId,
    this.deviceId,
    this.barBeat,
    this.explicitLine,
    super.key,
  });

  final TonaStudioController controller;
  final String elementKind, elementId;
  final String? trackId, deviceId;
  final double? barBeat;
  final int? explicitLine;

  @override
  State<InlineElementCommentDialog> createState() =>
      _InlineElementCommentDialogState();
}

class _InlineElementCommentDialogState
    extends State<InlineElementCommentDialog> {
  final TextEditingController _newCommentCtrl = TextEditingController();
  final FocusNode _newCommentFocusNode = FocusNode();
  final Map<String, TextEditingController> _replyCtrls =
      <String, TextEditingController>{};

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _newCommentFocusNode.requestFocus();
    });
  }

  @override
  void dispose() {
    _newCommentFocusNode.dispose();
    _newCommentCtrl.dispose();
    for (final c in _replyCtrls.values) {
      c.dispose();
    }
    super.dispose();
  }

  TextEditingController _replyCtrlFor(String threadId) =>
      _replyCtrls.putIfAbsent(threadId, TextEditingController.new);

  void _submitNewComment(int? resolvedLine) {
    final text = _newCommentCtrl.text.trim();
    if (text.isEmpty) return;
    final prevActiveFile = widget.controller.activeTrackFile;
    widget.controller.pinElementComment(
      elementKind: widget.elementKind,
      elementId: widget.elementId,
      message: text,
      line: resolvedLine,
      filePath: prevActiveFile.isNotEmpty ? prevActiveFile : 'main.tona',
      trackId: widget.trackId,
      deviceId: widget.deviceId,
      barBeat: widget.barBeat,
    );
    if (prevActiveFile.isNotEmpty &&
        widget.controller.activeTrackFile != prevActiveFile) {
      widget.controller.selectTrackFile(
        prevActiveFile,
        syncTrackSelection: false,
      );
    }
    _newCommentCtrl.clear();
    _newCommentFocusNode.requestFocus();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveInlineCommentTheme(
        context,
        widget.controller,
      );
      final isLightMode = _isLightCommentTheme(studioTheme);
      final resolvedLine = widget.controller.resolveScriptLineForUiElement(
        elementKind: widget.elementKind,
        trackId: widget.trackId,
        deviceId: widget.deviceId,
        barBeat: widget.barBeat,
        explicitLine: widget.explicitLine,
      );
      final lineNum = resolvedLine ?? 1;
      final threads = widget.controller
          .commentsForElement(
            elementKind: widget.elementKind,
            elementId: widget.elementId,
            line: resolvedLine,
            trackId: widget.trackId,
            deviceId: widget.deviceId,
            barBeat: widget.barBeat,
          )
          .where((ReviewCommentThread t) => !t.isResolved)
          .toList(growable: false);

      return StudioThemeScope(
        theme: studioTheme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager,
        child: Dialog(
          key: Key(
            'inline_comment_dialog_${widget.elementKind}_${widget.elementId}',
          ),
          insetPadding: const EdgeInsets.symmetric(
            horizontal: 14.0,
            vertical: 20.0,
          ),
          backgroundColor: studioTheme.surface,
          surfaceTintColor: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10.0),
            side: const BorderSide(color: Colors.transparent, width: 0.8),
          ),
          child: Container(
            constraints: const BoxConstraints(maxWidth: 480.0),
            padding: EdgeInsets.all(
              MediaQuery.sizeOf(context).width < 600.0 ? 10.0 : 14.0,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildCommentDialogHeader(
                  context,
                  lineNum,
                  threads,
                  studioTheme,
                  isLightMode,
                ),
                const SizedBox(height: 10.0),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxHeight: 260.0),
                  child:
                      threads.isEmpty
                          ? Align(
                            alignment: Alignment.centerLeft,
                            heightFactor: 1.0,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: _clearNewCommentInput,
                              child: Container(
                                key: const Key('inline_comment_empty_badge'),
                                height: 24.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 10.0,
                                ),
                                decoration: _kTransparentBadgeDeco,
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    'No active comments on this element yet.',
                                    style: _monoText(
                                      10.5,
                                      studioTheme.mutedText,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          )
                          : ListView.separated(
                            shrinkWrap: true,
                            itemCount: threads.length,
                            separatorBuilder:
                                (_, _) => const SizedBox(height: 8.0),
                            itemBuilder:
                                (BuildContext context, int idx) =>
                                    _buildCommentThreadCard(
                                      context,
                                      threads[idx],
                                      resolvedLine,
                                      studioTheme,
                                      isLightMode,
                                    ),
                          ),
                ),
                const SizedBox(height: 10.0),
                _buildNewInlineCommentRow(
                  resolvedLine,
                  studioTheme,
                  isLightMode,
                ),
              ],
            ),
          ),
        ),
      );
    },
  );

  void _refreshCommentDialogState() => setState(() {});

  void _clearNewCommentInput() => setState(() => _newCommentCtrl.clear());

  void _clearAllCommentInputs() {
    setState(() {
      _newCommentCtrl.clear();
      for (final ctrl in _replyCtrls.values) {
        ctrl.clear();
      }
    });
  }

  void _prependMentionToReply(TextEditingController replyCtrl, String author) {
    final mention = '@$author ';
    if (!replyCtrl.text.startsWith(mention)) {
      setState(() {
        replyCtrl.text = '$mention${replyCtrl.text}';
        replyCtrl.selection = TextSelection.collapsed(
          offset: replyCtrl.text.length,
        );
      });
    }
  }
}
