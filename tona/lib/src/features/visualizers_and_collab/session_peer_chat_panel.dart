import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../preferences/theme_manager.dart';
import '../studio/track_header_column.dart';
import 'inline_element_comment_popover.dart';

String _formatSessionRoleLabel(SessionRole role) => switch (role) {
  SessionRole.owner => 'Owner',
  SessionRole.producer => 'Producer',
  SessionRole.commentOnly => 'Commenter',
  SessionRole.readOnlyViewer => 'Viewer',
};

bool _isAsciiDigit(int c) => c >= 0x30 && c <= 0x39;

bool _isIdentChar(int c) =>
    (c >= 0x30 && c <= 0x39) ||
    (c >= 0x41 && c <= 0x5A) ||
    (c >= 0x61 && c <= 0x7A) ||
    c == 0x5F;

String _stripTokenWithBoundary(
  String input,
  String token, {
  required bool caseInsensitive,
  required bool Function(int nextCodeUnit) isContinuationChar,
}) {
  if (token.isEmpty || input.length < token.length) return input;
  final haystack = caseInsensitive ? input.toLowerCase() : input;
  final needle = caseInsensitive ? token.toLowerCase() : token;
  final sb = StringBuffer();
  int cursor = 0;
  while (cursor < input.length) {
    final idx = haystack.indexOf(needle, cursor);
    if (idx < 0) {
      sb.write(input.substring(cursor));
      break;
    }
    final endIdx = idx + token.length;
    final hasCont =
        endIdx < input.length && isContinuationChar(input.codeUnitAt(endIdx));
    sb.write(input.substring(cursor, hasCont ? endIdx : idx));
    cursor = endIdx;
  }
  return sb.toString();
}

/// Strips inline `@line:<N>` and `#<trackId>` reference tokens from [text] using
/// token-boundary checks so longer numbers (`@line:120`) or track IDs (`#sub_bass`)
/// are never corrupted (`M14.435`).
String stripChatReferenceTokens(
  String text, {
  int? referencedLine,
  String? referencedTrackId,
}) {
  var s = text;
  if (referencedLine != null) {
    s = _stripTokenWithBoundary(
      s,
      '@line:$referencedLine',
      caseInsensitive: true,
      isContinuationChar: _isAsciiDigit,
    );
  }
  if (referencedTrackId != null && referencedTrackId.isNotEmpty) {
    s = _stripTokenWithBoundary(
      s,
      '#$referencedTrackId',
      caseInsensitive: false,
      isContinuationChar: _isIdentChar,
    );
  }
  while (s.contains('  ')) {
    s = s.replaceAll('  ', ' ');
  }
  final cleaned = s.trim();
  return cleaned.isNotEmpty ? cleaned : text;
}

/// Opens the modal Community Dialog hosting [SessionPeerChatPanel] (`M8.10`).
Future<void> showSessionCommunityDialog(
  BuildContext context,
  TonaStudioController controller,
) {
  final scoped = StudioThemeScope.maybeOf(context);
  return showDialog<void>(
    context: context,
    builder: (BuildContext _) {
      final dlg = SessionCommunityDialog(controller: controller);
      return scoped == null
          ? dlg
          : StudioThemeScope(
            theme: scoped.theme,
            themeManager: scoped.themeManager,
            child: dlg,
          );
    },
  );
}

StudioThemeData _resolvePeerChatTheme(
  BuildContext context,
  TonaStudioController controller,
) => StudioThemeScope.resolveEffective(
  context,
  explicit: controller.themeManager.theme,
);

/// Modal dialog widget hosting the community title badge and [SessionPeerChatPanel] (`M8.10`).
class SessionCommunityDialog extends StatelessWidget {
  const SessionCommunityDialog({
    required this.controller,
    super.key = const Key('session_community_dialog'),
  });

  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolvePeerChatTheme(context, controller);
      final isLightMode =
          studioTheme.mode == StudioThemeMode.abletonLight ||
          studioTheme.background.computeLuminance() > 0.45;
      final activeCyan =
          (isLightMode && studioTheme.accentCyan.computeLuminance() > 0.22)
              ? const Color(0xFF0369A1)
              : studioTheme.accentCyan;
      return StudioThemeScope(
        theme: studioTheme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            controller.themeManager,
        child: Dialog(
          insetPadding: const EdgeInsets.symmetric(
            horizontal: 14.0,
            vertical: 20.0,
          ),
          backgroundColor: studioTheme.surface,
          surfaceTintColor: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10.0),
            side: BorderSide(color: studioTheme.divider, width: 0.8),
          ),
          child: Container(
            constraints: const BoxConstraints(maxWidth: 520.0),
            padding: EdgeInsets.all(
              MediaQuery.sizeOf(context).width < 600.0 ? 10.0 : 14.0,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () => controller.createOrJoinSession(
                                sessionHash: controller.shareUrlFragment,
                              ),
                          child: Container(
                            key: const Key('session_community_title_badge'),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.chatBubble,
                                    size: 14.0,
                                    color: activeCyan,
                                  ),
                                  const SizedBox(width: 6.0),
                                  Flexible(
                                    child: Text(
                                      'Session Chat & Peers (${controller.activeSessionId})',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 11.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w700,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: studioTheme.primaryText,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8.0),
                    InkWell(
                      key: const Key('session_community_close_button'),
                      borderRadius: BorderRadius.circular(5.0),
                      onTap: () {
                        if (Navigator.of(context).canPop()) {
                          Navigator.of(context).pop();
                        }
                      },
                      child: Container(
                        width: 28.0,
                        height: 28.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: studioTheme.card,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                        ),
                        child: TonaSvgIcon(
                          TonaIcon.close,
                          size: 14.0,
                          color: studioTheme.secondaryText,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8.0),
                SessionPeerChatPanel(
                  controller: controller,
                  maxChatHeight: 240.0,
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class _PeerBadgeEntry {
  const _PeerBadgeEntry({
    required this.peerId,
    required this.displayName,
    required this.color,
    required this.roleLabel,
    required this.focusLabel,
  });

  final String peerId;
  final String displayName;
  final Color color;
  final String roleLabel;
  final String focusLabel;
}

/// Real-Time Session Peer Chat, Online Active Users Strip, and Live Active Edit Banner (`M8.10`).
class SessionPeerChatPanel extends StatefulWidget {
  const SessionPeerChatPanel({
    required this.controller,
    this.maxChatHeight = 150.0,
    super.key = const Key('session_peer_chat_panel'),
  });

  final TonaStudioController controller;
  final double maxChatHeight;

  @override
  State<SessionPeerChatPanel> createState() => _SessionPeerChatPanelState();
}

class _SessionPeerChatPanelState extends State<SessionPeerChatPanel> {
  final TextEditingController _chatInputCtrl = TextEditingController();

  @override
  void dispose() {
    _chatInputCtrl.dispose();
    super.dispose();
  }

  List<_PeerBadgeEntry> _collectActivePeers(TonaStudioController c) {
    final entries = <_PeerBadgeEntry>[
      _PeerBadgeEntry(
        peerId: c.localPeerId,
        displayName: c.localDisplayName,
        color: parseTrackColorHex(c.localColorHex),
        roleLabel:
            c.isProjectOwner
                ? 'Owner'
                : _formatSessionRoleLabel(c.activeSessionRole),
        focusLabel:
            c.selectedInstrumentId != null
                ? 'Track: ${c.selectedInstrumentId}'
                : 'Ln ${c.activeLineNumber}',
      ),
    ];
    final seenIds = <String>{c.localPeerId};
    final framesByPeer = c.peerPresenceFramesByPeer;
    final collabPeerIds = <String>{
      for (final p in c.collab.remotePeers) p.peerId,
    };

    for (final frame in c.remotePresenceFrames) {
      if (collabPeerIds.contains(frame.peerId)) continue;
      if (!seenIds.add(frame.peerId)) continue;
      final focus =
          frame.activeKnobDrag != null
              ? frame.activeKnobDrag!.paramId
              : (frame.selectedTrackId != null &&
                      frame.selectedTrackId!.isNotEmpty
                  ? 'Track: ${frame.selectedTrackId}'
                  : 'Ln ${frame.cursorLine}');
      entries.add(
        _PeerBadgeEntry(
          peerId: frame.peerId,
          displayName: frame.displayName,
          color: frame.resolvedColor,
          roleLabel: 'Peer',
          focusLabel: focus,
        ),
      );
    }

    for (final peer in c.remotePeers) {
      if (!seenIds.add(peer.peerId)) continue;
      final frame = framesByPeer[peer.peerId];
      final hasByteCursor = collabPeerIds.contains(peer.peerId);
      final resolvedLine =
          hasByteCursor
              ? peer.resolveLineInSource(c.activeFileSourceCode)
              : (frame?.cursorLine ??
                  peer.resolveLineInSource(c.activeFileSourceCode));
      final focus =
          frame?.activeKnobDrag != null
              ? frame!.activeKnobDrag!.paramId
              : (peer.activeInstrument != null &&
                      peer.activeInstrument!.isNotEmpty
                  ? 'Track: ${peer.activeInstrument}'
                  : 'Ln $resolvedLine');
      entries.add(
        _PeerBadgeEntry(
          peerId: peer.peerId,
          displayName: peer.displayName,
          color: peer.peerColor,
          roleLabel: 'Peer',
          focusLabel: focus,
        ),
      );
    }
    return entries;
  }

  void _submitMessage() {
    final text = _chatInputCtrl.text.trim();
    if (text.isEmpty) return;
    widget.controller.sendSessionChatMessage(text);
    _chatInputCtrl.clear();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final c = widget.controller;
        final peers = _collectActivePeers(c);
        final lastEdit = c.lastRemoteEdit;
        final messages = c.sessionChatMessages;

        return StudioThemeScope(
          theme: _resolvePeerChatTheme(context, c),
          themeManager:
              StudioThemeScope.maybeOf(context)?.themeManager ?? c.themeManager,
          child: Container(
            key: const Key('session_peer_chat_panel_card'),
            padding: const EdgeInsets.all(8.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildActiveUsersStrip(peers),
                if (lastEdit != null) ...<Widget>[
                  const SizedBox(height: 6.0),
                  _buildLastRemoteEditBanner(c, lastEdit),
                ],
                const SizedBox(height: 6.0),
                _buildChatMessagesList(c, messages),
                const SizedBox(height: 6.0),
                _buildChatInputBar(),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildActiveUsersStrip(List<_PeerBadgeEntry> peers) {
    final studioTheme = _resolvePeerChatTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return Container(
      key: const Key('session_active_users_strip'),
      padding: const EdgeInsets.symmetric(vertical: 2.0),
      child: Wrap(
        spacing: 6.0,
        runSpacing: 4.0,
        children: <Widget>[
          for (final peer in peers)
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => setState(() => _chatInputCtrl.clear()),
              child: Container(
                key: Key('session_active_user_pill_${peer.peerId}'),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Container(
                        key: Key('session_peer_avatar_${peer.peerId}'),
                        width: 14.0,
                        height: 14.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            peer.displayName.isNotEmpty
                                ? peer.displayName[0].toUpperCase()
                                : 'P',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w800,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  (isLightMode &&
                                          peer.color.computeLuminance() > 0.22)
                                      ? Color.lerp(
                                        peer.color,
                                        const Color(0xFF0F172A),
                                        0.58,
                                      )!
                                      : peer.color,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      Flexible(
                        child: Container(
                          key: Key('session_peer_name_badge_${peer.peerId}'),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.5),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              peer.displayName,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.primaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      Flexible(
                        child: Container(
                          key: Key('session_peer_role_badge_${peer.peerId}'),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.5),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              peer.roleLabel,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      Flexible(
                        child: Container(
                          key: Key('session_peer_focus_badge_${peer.peerId}'),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.5),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              peer.focusLabel,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w500,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.mutedText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildLastRemoteEditBanner(
    TonaStudioController c,
    RemotePeerEditHighlight edit,
  ) {
    final studioTheme = _resolvePeerChatTheme(context, c);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final peerColor =
        (isLightMode && edit.peerColor.computeLuminance() > 0.22)
            ? Color.lerp(edit.peerColor, const Color(0xFF0F172A), 0.58)!
            : edit.peerColor;
    final editLine = edit.resolveLineInSource(c.activeFileSourceCode);
    return Container(
      key: const Key('session_last_remote_edit_banner'),
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Row(
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              final offset = resolveByteOffsetForScriptLine(
                c.activeFileSourceCode,
                editLine,
              );
              c.setCodeDrawerVisible(true);
              c.updateCursorOffset(offset);
            },
            child: Container(
              key: const Key('session_remote_edit_label_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(TonaIcon.bolt, size: 11.0, color: peerColor),
                    const SizedBox(width: 4.0),
                    Flexible(
                      child: Text(
                        'Live Edit: ${edit.displayName} modified Ln $editLine',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: peerColor,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const Spacer(),
          InkWell(
            key: const Key('session_remote_edit_jump_button'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: () {
              final offset = resolveByteOffsetForScriptLine(
                c.activeFileSourceCode,
                editLine,
              );
              c.setCodeDrawerVisible(true);
              c.updateCursorOffset(offset);
              if (Navigator.of(context).canPop()) {
                Navigator.of(context).pop();
              }
            },
            child: Container(
              key: const Key('session_remote_edit_jump_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 7.0),
              decoration: BoxDecoration(
                color: studioTheme.card,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color: peerColor.withValues(alpha: 0.65),
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Ln $editLine',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: peerColor,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildChatMessagesList(
    TonaStudioController c,
    List<CollabChatMessage> messages,
  ) {
    final studioTheme = _resolvePeerChatTheme(context, c);
    return ConstrainedBox(
      key: const Key('session_chat_messages_list'),
      constraints: BoxConstraints(
        minHeight: 48.0,
        maxHeight: widget.maxChatHeight < 112.0 ? 112.0 : widget.maxChatHeight,
      ),
      child:
          messages.isEmpty
              ? Align(
                alignment: Alignment.centerLeft,
                heightFactor: 1.0,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => setState(() => _chatInputCtrl.clear()),
                  child: Container(
                    key: const Key('session_chat_empty_badge'),
                    constraints: const BoxConstraints(minHeight: 24.0),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8.0,
                      vertical: 4.5,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Flexible(
                            child: Text(
                              'No chat messages yet. Reference @line:12 or #lead in chat!',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.25,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              )
              : ListView.separated(
                shrinkWrap: true,
                itemCount: messages.length,
                separatorBuilder: (_, _) => const SizedBox(height: 4.0),
                itemBuilder:
                    (BuildContext context, int idx) =>
                        _buildChatMessageRow(c, messages[idx]),
              ),
    );
  }

  Widget _buildChatMessageRow(TonaStudioController c, CollabChatMessage msg) {
    final studioTheme = _resolvePeerChatTheme(context, c);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final authorColor =
        (isLightMode && msg.peerColor.computeLuminance() > 0.22)
            ? Color.lerp(msg.peerColor, const Color(0xFF0F172A), 0.58)!
            : msg.peerColor;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    return Container(
      key: Key('session_chat_msg_${msg.id}'),
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Wrap(
        spacing: 5.0,
        runSpacing: 3.0,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () =>
                    setState(() => _chatInputCtrl.text = '@${msg.authorName} '),
            child: Container(
              key: Key('session_chat_author_badge_${msg.id}'),
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 5.5),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  '${msg.authorName}:',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: authorColor,
                  ),
                ),
              ),
            ),
          ),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () =>
                    setState(() => _chatInputCtrl.text = '@${msg.authorName} '),
            child: Container(
              key: Key('session_chat_text_badge_${msg.id}'),
              constraints: const BoxConstraints(minHeight: 20.0),
              padding: const EdgeInsets.symmetric(
                horizontal: 6.0,
                vertical: 3.0,
              ),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Text(
                stripChatReferenceTokens(
                  msg.text,
                  referencedLine: msg.referencedLine,
                  referencedTrackId: msg.referencedTrackId,
                ),
                maxLines: 8,
                softWrap: true,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.5,
                  height: 1.3,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.primaryText,
                ),
              ),
            ),
          ),
          if (msg.referencedLine != null)
            InkWell(
              key: Key('chat_msg_line_ref_${msg.id}'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () {
                final offset = resolveByteOffsetForScriptLine(
                  c.activeFileSourceCode,
                  msg.referencedLine!,
                );
                c.setCodeDrawerVisible(true);
                c.updateCursorOffset(offset);
                setState(
                  () => _chatInputCtrl.text = '@line:${msg.referencedLine} ',
                );
                if (Navigator.of(context).canPop()) {
                  Navigator.of(context).pop();
                }
              },
              child: Container(
                key: Key('chat_msg_line_ref_badge_${msg.id}'),
                height: 20.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.5),
                decoration: BoxDecoration(
                  color: activeCyan.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: activeCyan, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '@line:${msg.referencedLine}',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: activeCyan,
                    ),
                  ),
                ),
              ),
            ),
          if (msg.referencedTrackId != null &&
              msg.referencedTrackId!.isNotEmpty)
            InkWell(
              key: Key('chat_msg_track_ref_${msg.id}'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () {
                c.selectInstrument(msg.referencedTrackId);
                setState(
                  () => _chatInputCtrl.text = '#${msg.referencedTrackId} ',
                );
                if (Navigator.of(context).canPop()) {
                  Navigator.of(context).pop();
                }
              },
              child: Container(
                key: Key('chat_msg_track_ref_badge_${msg.id}'),
                height: 20.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.5),
                decoration: BoxDecoration(
                  color: activeAmber.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: activeAmber, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '#${msg.referencedTrackId}',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: activeAmber,
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildChatInputBar() {
    final studioTheme = _resolvePeerChatTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final hasChatText = _chatInputCtrl.text.trim().isNotEmpty;
    final sendBg = hasChatText ? activeCyan : studioTheme.interactiveSurface;
    final sendBorder = hasChatText ? activeCyan : studioTheme.divider;
    final sendFg =
        hasChatText
            ? (isLightMode ? Colors.white : Colors.black)
            : studioTheme.secondaryText;
    return Row(
      children: <Widget>[
        Expanded(
          child: StudioTextInputRegion(
            child: SizedBox(
              height: 28.0,
              child: TextField(
                key: const Key('session_chat_input_field'),
                controller: _chatInputCtrl,
                selectionControls: EmptyTextSelectionControls(),
                onChanged: (_) => setState(() {}),
                onSubmitted: (_) => _submitMessage(),
                style: TextStyle(
                  fontSize: 10.5,
                  color: studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
                decoration: InputDecoration(
                  hintText: 'Chat with session peers (@line:12, #lead)...',
                  hintStyle: TextStyle(
                    fontFamily: 'Roboto',
                    fontSize: 10.0,
                    letterSpacing: -0.45,
                    color: studioTheme.mutedText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                  isDense: true,
                  filled: true,
                  fillColor: studioTheme.card,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 8.0,
                    vertical: 6.0,
                  ),
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide(
                      color: studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  enabledBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide(
                      color: studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  focusedBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide(color: activeCyan, width: 0.8),
                  ),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 6.0),
        ElevatedButton(
          key: const Key('session_chat_send_button'),
          onPressed: _submitMessage,
          style: ElevatedButton.styleFrom(
            backgroundColor: sendBg,
            foregroundColor: sendFg,
            elevation: 0.0,
            shadowColor: Colors.transparent,
            surfaceTintColor: Colors.transparent,
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            minimumSize: const Size(0, 28.0),
            fixedSize: const Size.fromHeight(28.0),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            visualDensity: VisualDensity.compact,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(5.0),
              side: BorderSide(color: sendBorder, width: 0.8),
            ),
          ),
          child: Text(
            'Send',
            style: TextStyle(
              fontSize: 10.0,
              height: 1.0,
              fontWeight: hasChatText ? FontWeight.w700 : FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: sendFg,
            ),
          ),
        ),
      ],
    );
  }
}
