import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export '../../core/bridge/tona_studio_collab_tracks_part.dart'
    show AgentPatchStatus, ProposedAgentPatch;
export 'ai_co_producer_drawer.dart';
export 'ai_diff_card.dart';
export 'inline_agent_prompt_modal.dart';
export 'visualizers_and_collab_panel.dart';

part 'visualizers_collab_and_agent_revisions_part.dart';

/// Collaborative Session Modal Dialog (`VS.6.5`).
class CollabSessionDialog extends StatefulWidget {
  const CollabSessionDialog({required this.controller, super.key});
  final TonaStudioController controller;

  @override
  State<CollabSessionDialog> createState() => _CollabSessionDialogState();
}

class _CollabSessionDialogState extends State<CollabSessionDialog> {
  static final BoxDecoration _innerBadgeDeco = BoxDecoration(
    color: Colors.transparent,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: Colors.transparent, width: 0.8),
  );

  late final TextEditingController _hashController = TextEditingController(
    text: widget.controller.activeSessionId,
  );
  late final TextEditingController _snapshotLabelController =
      TextEditingController(text: 'Live Checkpoint');
  static const Duration _kLanSyncPollInterval = Duration(seconds: 2);
  static const double _kVisibleRttThresholdMs = 0.5;

  String _lastShareUrlFragment = '';
  String _lastDeepLinkUri = '';
  bool _copiedLink = false;
  Timer? _lanSyncPollTimer;
  bool _lanSyncPollInFlight = false;

  void _pollLanSyncStatus() {
    if (!mounted || _lanSyncPollInFlight) return;
    final c = widget.controller;
    if (c.bridge.isNativeFfiBound) {
      c.refreshNativeLinkSyncStatus();
      return;
    }
    if (!c.canSyncLanBridgeOverHttp) return;
    _lanSyncPollInFlight = true;
    unawaited(
      c.syncLanBridgeStateOverHttp().whenComplete(() {
        _lanSyncPollInFlight = false;
      }),
    );
  }

  static String _formatLanSyncPillLabel(TonaStudioController c) {
    if (!c.isLinkEnabled) return 'LAN Sync: Off';
    final peers = c.transport.linkPeerCount;
    if (peers <= 0) return 'LAN Sync: On';
    final peerWord = peers == 1 ? 'peer' : 'peers';
    final rttMs = c.transport.linkAvgRttMs;
    if (rttMs >= _kVisibleRttThresholdMs) {
      return 'LAN Sync · $peers $peerWord · ${rttMs.round()} ms';
    }
    return 'LAN Sync · $peers $peerWord';
  }

  void _clearCopiedLinkFlag() => setState(() => _copiedLink = false);

  void _resetDialogInputs(TonaStudioController c) {
    setState(() {
      _hashController.text = c.activeSessionId;
      _snapshotLabelController.text = 'Live Checkpoint';
      _copiedLink = false;
    });
  }

  @override
  void initState() {
    super.initState();
    _lastShareUrlFragment = widget.controller.activeSessionId;
    _lastDeepLinkUri = widget.controller.buildCurrentDeepLink().toUriString();
    if (widget.controller.bridge.isNativeFfiBound) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _pollLanSyncStatus());
    } else {
      _pollLanSyncStatus();
    }
    if (widget.controller.bridge.isNativeFfiBound ||
        widget.controller.canSyncLanBridgeOverHttp) {
      _lanSyncPollTimer = Timer.periodic(
        _kLanSyncPollInterval,
        (_) => _pollLanSyncStatus(),
      );
    }
  }

  @override
  void didUpdateWidget(covariant CollabSessionDialog oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller ||
        widget.controller.activeSessionId != _lastShareUrlFragment) {
      _lastShareUrlFragment = widget.controller.activeSessionId;
      if (_hashController.text != _lastShareUrlFragment) {
        _hashController.text = _lastShareUrlFragment;
      }
    }
    final currentUri = widget.controller.buildCurrentDeepLink().toUriString();
    if (currentUri != _lastDeepLinkUri) {
      _lastDeepLinkUri = currentUri;
      _copiedLink = false;
    }
  }

  @override
  void dispose() {
    _lanSyncPollTimer?.cancel();
    _lanSyncPollTimer = null;
    _hashController.dispose();
    _snapshotLabelController.dispose();
    super.dispose();
  }

  InputDecoration _collabFieldDeco(
    String label,
    StudioThemeData theme,
    Color cyanAccent,
  ) => InputDecoration(
    labelText: label,
    labelStyle: TextStyle(
      fontSize: 11.5,
      color: theme.secondaryText,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    ),
    isDense: true,
    filled: true,
    fillColor: theme.background,
    contentPadding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 9.0),
    border: OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide.none,
    ),
    enabledBorder: OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide.none,
    ),
    focusedBorder: OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide(color: cyanAccent, width: 0.8),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        c,
        c.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        if (c.activeSessionId != _lastShareUrlFragment) {
          _lastShareUrlFragment = c.activeSessionId;
          if (_hashController.text != c.activeSessionId) {
            _hashController.text = c.activeSessionId;
          }
        }
        final currentDeepLinkUri = c.buildCurrentDeepLink().toUriString();
        if (currentDeepLinkUri != _lastDeepLinkUri) {
          _lastDeepLinkUri = currentDeepLinkUri;
          _copiedLink = false;
        }
        final rawTheme = c.themeManager.theme;
        final scope = StudioThemeScope.maybeOf(context);
        bool isLightTheme(StudioThemeData t) =>
            t.mode == StudioThemeMode.abletonLight ||
            t.background.computeLuminance() > 0.45;
        final scopeMgr = scope?.themeManager?.theme, rawScope = scope?.theme;
        final scopedTheme =
            (scopeMgr != null &&
                    (isLightTheme(scopeMgr) ||
                        (rawScope != null &&
                            rawScope.background.computeLuminance() <= 0.45)))
                ? scopeMgr
                : (rawScope ?? scopeMgr);
        final theme =
            (!isLightTheme(rawTheme) &&
                    scopedTheme != null &&
                    (isLightTheme(scopedTheme) ||
                        scopedTheme.mode != rawTheme.mode))
                ? scopedTheme
                : ((scopeMgr != null && isLightTheme(scopeMgr))
                    ? scopeMgr
                    : rawTheme);
        final isLight = isLightTheme(theme);
        final tealAccent =
            isLight && theme.accentTeal.computeLuminance() > 0.22
                ? const Color(0xFF0F766E)
                : theme.accentTeal;
        final amberAccent =
            isLight && theme.accentAmber.computeLuminance() > 0.22
                ? const Color(0xFFB45309)
                : theme.accentAmber;
        final cyanAccent =
            isLight && theme.accentCyan.computeLuminance() > 0.22
                ? const Color(0xFF0369A1)
                : theme.accentCyan;
        final allPeersById = <String, PeerPresence>{
          for (final p in c.peers) p.peerId: p,
          for (final p in c.remotePeers)
            if (!c.peers.any(
              (PeerPresence existing) => existing.peerId == p.peerId,
            ))
              p.peerId: p,
        };
        final activePeers = allPeersById.values.toList(growable: false);
        final isCompact = MediaQuery.sizeOf(context).width < 600.0;
        final isShort = MediaQuery.sizeOf(context).height < 520.0;
        void dismissCollabDialog() {
          Navigator.maybeOf(context)?.maybePop();
        }

        return StudioThemeScope(
          theme: theme,
          themeManager: scope?.themeManager ?? c.themeManager,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.escape):
                  dismissCollabDialog,
            },
            child: Actions(
              actions: <Type, Action<Intent>>{
                DismissIntent: CallbackAction<DismissIntent>(
                  onInvoke: (_) {
                    dismissCollabDialog();
                    return null;
                  },
                ),
              },
              child: FocusTraversalGroup(
                policy: WidgetOrderTraversalPolicy(),
                child: Focus(
                  autofocus: true,
                  skipTraversal: true,
                  child: Dialog(
                    key: const Key('collab_session_dialog'),
                    insetPadding: EdgeInsets.symmetric(
                      horizontal: 14.0,
                      vertical: isShort ? 6.0 : 20.0,
                    ),
                    backgroundColor: theme.surface,
                    surfaceTintColor: Colors.transparent,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(10.0),
                      side: BorderSide.none,
                    ),
                    child: Container(
                      constraints: const BoxConstraints(maxWidth: 640.0),
                      padding: EdgeInsets.symmetric(
                        horizontal: isCompact ? 12.0 : 18.0,
                        vertical: isShort ? 8.0 : (isCompact ? 12.0 : 18.0),
                      ),
                      child: SingleChildScrollView(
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
                                      onDoubleTap: () => _resetDialogInputs(c),
                                      child: Container(
                                        key: const Key(
                                          'collab_dialog_title_badge',
                                        ),
                                        height: 28.0,
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 8.0,
                                        ),
                                        decoration: _innerBadgeDeco,
                                        child: Center(
                                          widthFactor: 1.0,
                                          child: Row(
                                            mainAxisSize: MainAxisSize.min,
                                            children: <Widget>[
                                              TonaSvgIcon(
                                                TonaIcon.hub,
                                                size: 15.0,
                                                color: theme.secondaryText,
                                              ),
                                              const SizedBox(width: 6.0),
                                              Flexible(
                                                child: Text(
                                                  'Share & Collaborate',
                                                  style: TextStyle(
                                                    fontFamily:
                                                        AppConstants
                                                            .monoFontFamily,
                                                    fontSize: 12.0,
                                                    height: 1.0,
                                                    fontWeight: FontWeight.w700,
                                                    fontFeatures: const <
                                                      FontFeature
                                                    >[
                                                      FontFeature.tabularFigures(),
                                                    ],
                                                    color: theme.primaryText,
                                                  ),
                                                  overflow:
                                                      TextOverflow.ellipsis,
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
                                  key: const Key('collab_dialog_close_button'),
                                  borderRadius: BorderRadius.circular(5.0),
                                  onTap: dismissCollabDialog,
                                  child: Container(
                                    width: 28.0,
                                    height: 28.0,
                                    alignment: Alignment.center,
                                    decoration: BoxDecoration(
                                      color: theme.card,
                                      borderRadius: BorderRadius.circular(5.0),
                                    ),
                                    child: TonaSvgIcon(
                                      TonaIcon.close,
                                      size: 14.0,
                                      color: theme.secondaryText,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            SizedBox(height: isShort ? 5.0 : 12.0),
                            Row(
                              children: <Widget>[
                                Expanded(
                                  child: SizedBox(
                                    height: isShort ? 30.0 : 36.0,
                                    child: StudioTextInputRegion(
                                      child: TextField(
                                        key: const Key(
                                          'collab_join_hash_field',
                                        ),
                                        controller: _hashController,
                                        selectionControls:
                                            EmptyTextSelectionControls(),
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 12.5,
                                          color: theme.primaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                        decoration: _collabFieldDeco(
                                          'Session Room',
                                          theme,
                                          cyanAccent,
                                        ),
                                        onSubmitted: (String val) {
                                          final trimmed = val.trim();
                                          if (trimmed.isNotEmpty) {
                                            unawaited(
                                              c.joinSessionFromUrlOrFragment(
                                                trimmed,
                                              ),
                                            );
                                            setState(() => _copiedLink = false);
                                          }
                                        },
                                      ),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 10.0),
                                ElevatedButton(
                                  key: const Key('collab_join_hash_button'),
                                  onPressed: () {
                                    final nextId = _hashController.text.trim();
                                    if (nextId.isNotEmpty) {
                                      unawaited(
                                        c.joinSessionFromUrlOrFragment(nextId),
                                      );
                                    }
                                    setState(() => _copiedLink = false);
                                  },
                                  style: ElevatedButton.styleFrom(
                                    backgroundColor: cyanAccent,
                                    foregroundColor:
                                        isLight ? Colors.white : Colors.black,
                                    minimumSize: Size(0, isShort ? 30.0 : 36.0),
                                    fixedSize: Size.fromHeight(
                                      isShort ? 30.0 : 36.0,
                                    ),
                                    tapTargetSize:
                                        MaterialTapTargetSize.shrinkWrap,
                                    visualDensity: VisualDensity.compact,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 12.0,
                                    ),
                                    shape: RoundedRectangleBorder(
                                      borderRadius: BorderRadius.circular(5.0),
                                      side: BorderSide(
                                        color: cyanAccent,
                                        width: 0.8,
                                      ),
                                    ),
                                  ),
                                  child: Text(
                                    'Join / Sync',
                                    style: TextStyle(
                                      fontSize: 11.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      color:
                                          isLight ? Colors.white : Colors.black,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            SizedBox(height: isShort ? 5.0 : 12.0),
                            Row(
                              children: <Widget>[
                                Expanded(
                                  child: SizedBox(
                                    height: isShort ? 30.0 : 36.0,
                                    child: StudioTextInputRegion(
                                      child: TextField(
                                        key: const Key(
                                          'collab_snapshot_label_field',
                                        ),
                                        controller: _snapshotLabelController,
                                        selectionControls:
                                            EmptyTextSelectionControls(),
                                        style: TextStyle(
                                          fontSize: 12.5,
                                          color: theme.primaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                        decoration: _collabFieldDeco(
                                          'Snapshot Name',
                                          theme,
                                          cyanAccent,
                                        ),
                                        onSubmitted: (String val) {
                                          final msg =
                                              val.trim().isEmpty
                                                  ? 'Live session snapshot'
                                                  : val.trim();
                                          c.createSnapshot(msg);
                                          _snapshotLabelController.clear();
                                          setState(() => _copiedLink = false);
                                        },
                                      ),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 10.0),
                                KeyedSubtree(
                                  key: const Key(
                                    'collab_create_jj_snapshot_btn',
                                  ),
                                  child: ElevatedButton(
                                    key: const Key(
                                      'collab_save_snapshot_button',
                                    ),
                                    onPressed: () {
                                      final l =
                                          _snapshotLabelController.text.trim();
                                      c.createSnapshot(
                                        l.isEmpty ? 'Live session snapshot' : l,
                                      );
                                      setState(() => _copiedLink = false);
                                    },
                                    style: ElevatedButton.styleFrom(
                                      backgroundColor: theme.interactiveSurface,
                                      foregroundColor: theme.primaryText,
                                      elevation: 0.0,
                                      shadowColor: Colors.transparent,
                                      surfaceTintColor: Colors.transparent,
                                      minimumSize: Size(
                                        0,
                                        isShort ? 30.0 : 36.0,
                                      ),
                                      fixedSize: Size.fromHeight(
                                        isShort ? 30.0 : 36.0,
                                      ),
                                      tapTargetSize:
                                          MaterialTapTargetSize.shrinkWrap,
                                      visualDensity: VisualDensity.compact,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 12.0,
                                      ),
                                      shape: RoundedRectangleBorder(
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                        side: BorderSide.none,
                                      ),
                                    ),
                                    child: Text(
                                      'Save Snapshot',
                                      style: TextStyle(
                                        fontSize: 11.5,
                                        height: 1.0,
                                        fontWeight: FontWeight.w600,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: theme.primaryText,
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            SizedBox(height: isShort ? 5.0 : 8.0),
                            Container(
                              key: const Key('collab_current_deeplink_banner'),
                              padding: EdgeInsets.symmetric(
                                horizontal: 8.0,
                                vertical: isShort ? 3.5 : 5.0,
                              ),
                              decoration: _innerBadgeDeco,
                              child: Row(
                                children: <Widget>[
                                  Expanded(
                                    child: Align(
                                      alignment: Alignment.centerLeft,
                                      child: GestureDetector(
                                        behavior: HitTestBehavior.opaque,
                                        onDoubleTap: () {
                                          Clipboard.setData(
                                            ClipboardData(
                                              text:
                                                  c
                                                      .buildCurrentDeepLink()
                                                      .toUriString(),
                                            ),
                                          );
                                          setState(() => _copiedLink = true);
                                        },
                                        child: Container(
                                          key: const Key(
                                            'collab_current_deeplink_text_badge',
                                          ),
                                          height: 22.0,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 6.0,
                                          ),
                                          decoration: _innerBadgeDeco,
                                          child: Center(
                                            widthFactor: 1.0,
                                            child: Row(
                                              mainAxisSize: MainAxisSize.min,
                                              children: <Widget>[
                                                Flexible(
                                                  child: Text(
                                                    c
                                                        .buildCurrentDeepLink()
                                                        .toUriString(),
                                                    key: const Key(
                                                      'collab_current_deeplink_text',
                                                    ),
                                                    maxLines: 1,
                                                    overflow:
                                                        TextOverflow.ellipsis,
                                                    style: TextStyle(
                                                      fontFamily:
                                                          AppConstants
                                                              .monoFontFamily,
                                                      fontSize: 10.5,
                                                      height: 1.0,
                                                      fontFeatures: const <
                                                        FontFeature
                                                      >[
                                                        FontFeature.tabularFigures(),
                                                      ],
                                                      color: cyanAccent,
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
                                  TonaZeroLatencyTap.ink(
                                    gestureKey: const Key(
                                      'collab_copy_deeplink_button',
                                    ),
                                    onTap: () {
                                      Clipboard.setData(
                                        ClipboardData(
                                          text:
                                              c
                                                  .buildCurrentDeepLink()
                                                  .toUriString(),
                                        ),
                                      );
                                      setState(() => _copiedLink = true);
                                    },
                                    onDoubleTap:
                                        () =>
                                            setState(() => _copiedLink = false),
                                    borderRadius: BorderRadius.circular(5.0),
                                    child: Container(
                                      key: const Key(
                                        'collab_copy_deeplink_badge',
                                      ),
                                      height: 24.0,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 8.0,
                                      ),
                                      decoration: BoxDecoration(
                                        color: theme.card,
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                        border:
                                            _copiedLink
                                                ? Border.all(
                                                  color: tealAccent,
                                                  width: 0.8,
                                                )
                                                : null,
                                      ),
                                      child: Center(
                                        widthFactor: 1.0,
                                        child: Row(
                                          mainAxisSize: MainAxisSize.min,
                                          children: <Widget>[
                                            TonaSvgIcon(
                                              _copiedLink
                                                  ? TonaIcon.check
                                                  : TonaIcon.copy,
                                              size: 11.0,
                                              color:
                                                  _copiedLink
                                                      ? tealAccent
                                                      : theme.secondaryText,
                                            ),
                                            const SizedBox(width: 4.0),
                                            Text(
                                              _copiedLink
                                                  ? 'Copied!'
                                                  : 'Copy Link',
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                fontSize: 10.5,
                                                height: 1.0,
                                                fontWeight: FontWeight.w600,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                                color:
                                                    _copiedLink
                                                        ? tealAccent
                                                        : theme.secondaryText,
                                              ),
                                            ),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            SizedBox(height: isShort ? 5.0 : 10.0),
                            Row(
                              children: <Widget>[
                                GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap: () => _resetDialogInputs(c),
                                  child: Container(
                                    key: const Key(
                                      'collab_dialog_peers_rev_badge',
                                    ),
                                    height: 18.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 6.0,
                                    ),
                                    decoration: _innerBadgeDeco,
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        'Peers (${math.max(activePeers.length, c.activeSessionPeerCount)}) · Rev ${c.revision}',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w600,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: theme.secondaryText,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                const Spacer(),
                                Tooltip(
                                  message: 'Toggle UDP LAN peer clock sync',
                                  child: TonaZeroLatencyTap.ink(
                                    gestureKey: const Key(
                                      'collab_lan_sync_toggle_btn',
                                    ),
                                    onTap: c.toggleLinkSync,
                                    borderRadius: BorderRadius.circular(5.0),
                                    child: Container(
                                      height: 22.0,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 8.0,
                                      ),
                                      decoration: BoxDecoration(
                                        color:
                                            c.isLinkEnabled
                                                ? tealAccent.withValues(
                                                  alpha: 0.16,
                                                )
                                                : theme.card,
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                      ),
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: <Widget>[
                                          TonaSvgIcon(
                                            TonaIcon.link,
                                            size: 11.0,
                                            color:
                                                c.isLinkEnabled
                                                    ? tealAccent
                                                    : theme.secondaryText,
                                          ),
                                          const SizedBox(width: 4.0),
                                          Text(
                                            _formatLanSyncPillLabel(c),
                                            style: TextStyle(
                                              fontFamily:
                                                  AppConstants.monoFontFamily,
                                              fontSize: 10.0,
                                              height: 1.0,
                                              fontWeight: FontWeight.w600,
                                              fontFeatures: const <FontFeature>[
                                                FontFeature.tabularFigures(),
                                              ],
                                              color:
                                                  c.isLinkEnabled
                                                      ? tealAccent
                                                      : theme.secondaryText,
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            SizedBox(height: isShort ? 3.0 : 6.0),
                            if (activePeers.isNotEmpty)
                              Wrap(
                                spacing: 8.0,
                                runSpacing: 6.0,
                                children: <Widget>[
                                  for (final peer in activePeers)
                                    GestureDetector(
                                      behavior: HitTestBehavior.opaque,
                                      onDoubleTap: () {
                                        if (peer.activeSection != null &&
                                            peer.activeSection!.isNotEmpty) {
                                          final cleanSec = peer.activeSection!
                                              .replaceFirst('#', '');
                                          for (final s in c.lens.sections) {
                                            if (s.name.replaceFirst('#', '') ==
                                                cleanSec) {
                                              c.seekToBeat(s.startBeat);
                                              break;
                                            }
                                          }
                                        }
                                      },
                                      child: Container(
                                        key: Key(
                                          'collab_dialog_peer_pill_${peer.peerId}',
                                        ),
                                        padding: EdgeInsets.symmetric(
                                          horizontal: 10.0,
                                          vertical: isShort ? 3.0 : 5.0,
                                        ),
                                        decoration: _innerBadgeDeco,
                                        child: Row(
                                          mainAxisSize: MainAxisSize.min,
                                          children: <Widget>[
                                            Container(
                                              width: 8.0,
                                              height: 8.0,
                                              decoration: BoxDecoration(
                                                shape: BoxShape.circle,
                                                color:
                                                    isLight &&
                                                            peer.peerColor
                                                                    .computeLuminance() >
                                                                0.22
                                                        ? Color.lerp(
                                                          peer.peerColor,
                                                          const Color(
                                                            0xFF0F172A,
                                                          ),
                                                          0.45,
                                                        )!
                                                        : peer.peerColor,
                                              ),
                                            ),
                                            const SizedBox(width: 6.0),
                                            Container(
                                              key: Key(
                                                'collab_dialog_peer_name_badge_${peer.peerId}',
                                              ),
                                              height: 18.0,
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 6.0,
                                                  ),
                                              decoration: _innerBadgeDeco,
                                              child: Center(
                                                widthFactor: 1.0,
                                                child: Text(
                                                  '${peer.displayName} · Ln ${peer.resolveLineInSource(c.activeFileSourceCode)}',
                                                  style: TextStyle(
                                                    fontFamily:
                                                        AppConstants
                                                            .monoFontFamily,
                                                    fontSize: 10.5,
                                                    height: 1.0,
                                                    fontWeight: FontWeight.w600,
                                                    fontFeatures: const <
                                                      FontFeature
                                                    >[
                                                      FontFeature.tabularFigures(),
                                                    ],
                                                    color: theme.primaryText,
                                                  ),
                                                ),
                                              ),
                                            ),
                                            if (peer.activeSection != null &&
                                                peer
                                                    .activeSection!
                                                    .isNotEmpty) ...<Widget>[
                                              const SizedBox(width: 6.0),
                                              Container(
                                                key: Key(
                                                  'collab_dialog_peer_section_badge_${peer.peerId}',
                                                ),
                                                height: 16.0,
                                                padding:
                                                    const EdgeInsets.symmetric(
                                                      horizontal: 5.0,
                                                    ),
                                                decoration: _innerBadgeDeco,
                                                child: Center(
                                                  widthFactor: 1.0,
                                                  child: Text(
                                                    '#${peer.activeSection!.replaceFirst("#", "")}',
                                                    style: TextStyle(
                                                      fontFamily:
                                                          AppConstants
                                                              .monoFontFamily,
                                                      fontSize: 10.0,
                                                      height: 1.0,
                                                      fontWeight:
                                                          FontWeight.w700,
                                                      fontFeatures: const <
                                                        FontFeature
                                                      >[
                                                        FontFeature.tabularFigures(),
                                                      ],
                                                      color: tealAccent,
                                                    ),
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ],
                                        ),
                                      ),
                                    ),
                                ],
                              ),
                            ..._buildCollabSnapshotsAndRevisionsSections(
                              context: context,
                              c: c,
                              theme: theme,
                              cyanAccent: cyanAccent,
                              amberAccent: amberAccent,
                              tealAccent: tealAccent,
                              isShort: isShort,
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
