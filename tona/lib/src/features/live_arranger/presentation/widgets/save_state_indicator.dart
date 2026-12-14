import 'dart:async' show unawaited;

import 'package:flutter/material.dart';

import '../../../../core/bridge/tona_studio_controller.dart';
import '../../../../core/constants/app_constants.dart';
import '../../../../core/icons/tona_icons.dart';
import '../../../../core/widgets/tona_loading_animation.dart';
import '../../../preferences/studio_export_file_saver.dart';
import '../../../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

Future<void> _exportAndDownloadTonaBundle(
  TonaStudioController controller,
) async {
  try {
    final bytes = await controller.exportTonaBundleV3();
    if (bytes.isEmpty) {
      throw StateError('Exported .tona bundle was empty');
    }
    final stem = StudioExportFileSaver.sanitizeExportFileStem(
      controller.sessionTitle,
    );
    await StudioExportFileSaver.saveOrDownload(
      filename: '$stem.tona',
      bytes: bytes,
      mimeType: 'application/octet-stream',
      desktopStorageDir: controller.bridge.storageDirPath,
    );
  } on Object catch (err) {
    controller.setStatusBanner('Export .tona failed: $err');
  }
}

// ---------------------------------------------------------------------------
// Strongly-typed SaveState sealed hierarchy (§MC.9)
// ---------------------------------------------------------------------------

sealed class SaveState {
  const SaveState();

  const factory SaveState.saving() = SaveStateSaving;
  const factory SaveState.savedLocal({required int rev}) = SaveStateSavedLocal;
  const factory SaveState.synced({required int rev, required int peers}) =
      SaveStateSynced;
  const factory SaveState.offlinePending({
    required int rev,
    required int outboxCount,
  }) = SaveStateOfflinePending;
  const factory SaveState.error({required String message, String? path}) =
      SaveStateError;

  bool get isSaving => this is SaveStateSaving;
  bool get isSavedLocal => this is SaveStateSavedLocal;
  bool get isSynced => this is SaveStateSynced;
  bool get isOfflinePending => this is SaveStateOfflinePending;
  bool get isError => this is SaveStateError;

  int? get revision => switch (this) {
    SaveStateSavedLocal(:final rev) => rev,
    SaveStateSynced(:final rev) => rev,
    SaveStateOfflinePending(:final rev) => rev,
    _ => null,
  };

  String get displayLabel => switch (this) {
    SaveStateSaving() => 'Saving...',
    SaveStateSavedLocal(:final rev) => 'Saved locally (rev $rev)',
    SaveStateSynced(:final rev, :final peers) =>
      peers > 0
          ? 'Synced · rev $rev ($peers ${peers == 1 ? "peer" : "peers"})'
          : 'Synced · rev $rev',
    SaveStateOfflinePending(:final rev, :final outboxCount) =>
      'Offline · rev $rev ($outboxCount ops)',
    SaveStateError(:final message) => 'Error · $message',
  };
}

final class SaveStateSaving extends SaveState {
  const SaveStateSaving();
  @override
  String toString() => 'SaveState.saving()';
  @override
  bool operator ==(Object other) =>
      identical(this, other) || other is SaveStateSaving;
  @override
  int get hashCode => 42;
}

final class SaveStateSavedLocal extends SaveState {
  final int rev;
  const SaveStateSavedLocal({required this.rev});
  @override
  String toString() => 'SaveState.savedLocal(rev: $rev)';
  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SaveStateSavedLocal && other.rev == rev;
  @override
  int get hashCode => rev.hashCode;
}

final class SaveStateSynced extends SaveState {
  final int rev;
  final int peers;
  const SaveStateSynced({required this.rev, required this.peers});
  @override
  String toString() => 'SaveState.synced(rev: $rev, peers: $peers)';
  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SaveStateSynced && other.rev == rev && other.peers == peers;
  @override
  int get hashCode => Object.hash(rev, peers);
}

final class SaveStateOfflinePending extends SaveState {
  final int rev;
  final int outboxCount;
  const SaveStateOfflinePending({required this.rev, required this.outboxCount});
  @override
  String toString() =>
      'SaveState.offlinePending(rev: $rev, outboxCount: $outboxCount)';
  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SaveStateOfflinePending &&
          other.rev == rev &&
          other.outboxCount == outboxCount;
  @override
  int get hashCode => Object.hash(rev, outboxCount);
}

final class SaveStateError extends SaveState {
  final String message;
  final String? path;
  const SaveStateError({required this.message, this.path});
  @override
  String toString() => 'SaveState.error(message: $message, path: $path)';
  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SaveStateError && other.message == message && other.path == path;
  @override
  int get hashCode => Object.hash(message, path);
}

// ---------------------------------------------------------------------------
// Keys for testing (§MC.9)
// ---------------------------------------------------------------------------

abstract final class SaveStateKeys {
  static const Key indicatorPill = Key('save_state_indicator_pill');
  static const Key spinner = Key('save_state_spinner');
  static const Key checkIcon = Key('save_state_check_icon');
  static const Key peerBadge = Key('save_state_peer_badge');
  static const Key amberBadge = Key('save_state_amber_badge');
  static const Key redAlertBadge = Key('save_state_red_alert_badge');
  static const Key retryButton = Key('save_state_retry_button');
  static const Key exportTonaButton = Key('save_state_export_tona_button');
  static const Key popover = Key('save_state_popover');
  static const Key popoverCloseButton = Key('save_state_popover_close_button');
  static const Key popoverSyncButton = Key('save_state_popover_sync_button');
  static const Key popoverExportButton = Key(
    'save_state_popover_export_button',
  );
  static const Key popoverRetryButton = Key('save_state_popover_retry_button');
}

// ---------------------------------------------------------------------------
// SaveState & Offline Sync Indicator Widget (§MC.9)
// ---------------------------------------------------------------------------

class SaveStateIndicator extends StatelessWidget {
  final TonaStudioController controller;
  final bool compact;
  final bool showPeerBadge;

  const SaveStateIndicator({
    super.key,
    required this.controller,
    this.compact = false,
    this.showPeerBadge = true,
  });

  void _handleDoubleTapReset(SaveState state) {
    if (state is SaveStateError) {
      controller.retrySave();
      return;
    }
    controller.syncOutbox();
    if (state case SaveStateOfflinePending(:final rev)) {
      final int peerCount =
          controller.peers.isNotEmpty ? controller.peers.length : 1;
      controller.updateSaveState(SaveState.synced(rev: rev, peers: peerCount));
    }
  }

  void _openPopover(BuildContext context) {
    if (Navigator.maybeOf(context) == null) return;
    final scoped = StudioThemeScope.maybeOf(context);
    showDialog<void>(
      context: context,
      builder: (BuildContext ctx) {
        final dialog = SaveStatePopoverDialog(controller: controller);
        if (scoped == null) return dialog;
        return StudioThemeScope(
          theme: scoped.theme,
          themeManager: scoped.themeManager,
          child: dialog,
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? outerScope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.saveStatusListenable,
        controller.themeManager,
        outerScope?.themeManager,
      ]),
      builder: (BuildContext ctx, Widget? child) {
        final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
        final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
        final StudioThemeData? scopedTheme = scope?.theme;
        final StudioThemeData ctrlMgrTheme = controller.themeManager.theme;
        final StudioThemeData studioTheme =
            (scopeMgrTheme != null &&
                    (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                        scopeMgrTheme.background.computeLuminance() > 0.45 ||
                        ((scopedTheme?.background.computeLuminance() ?? 0.0) <=
                                0.45 &&
                            ctrlMgrTheme.background.computeLuminance() <=
                                0.45)))
                ? scopeMgrTheme
                : (ctrlMgrTheme.mode == StudioThemeMode.abletonLight ||
                    ctrlMgrTheme.background.computeLuminance() > 0.45)
                ? ctrlMgrTheme
                : (scopedTheme ?? ctrlMgrTheme);
        final state = controller.saveStatusListenable.value;
        return _buildPill(context, studioTheme, state);
      },
    );
  }

  Widget _buildPill(
    BuildContext context,
    StudioThemeData studioTheme,
    SaveState state,
  ) {
    final bool isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final statusGreen =
        isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen;
    final statusAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final statusCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final statusError =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;

    Color borderColor;
    Color bgColor;

    switch (state) {
      case SaveStateSaving():
        borderColor = statusCyan.withValues(alpha: 0.35);
        bgColor = statusCyan.withValues(alpha: 0.08);
      case SaveStateSavedLocal():
        borderColor = statusGreen.withValues(alpha: 0.35);
        bgColor = statusGreen.withValues(alpha: 0.10);
      case SaveStateSynced():
        borderColor = statusGreen.withValues(alpha: 0.35);
        bgColor = statusGreen.withValues(alpha: 0.10);
      case SaveStateOfflinePending():
        borderColor = statusAmber.withValues(alpha: 0.40);
        bgColor = statusAmber.withValues(alpha: 0.12);
      case SaveStateError():
        borderColor = statusError.withValues(alpha: 0.50);
        bgColor = statusError.withValues(alpha: 0.16);
    }

    return Tooltip(
      message: _tooltipForState(state),
      child: Material(
        color: Colors.transparent,
        child: AnimatedContainer(
          key: const Key('save_state_indicator_pill_box'),
          duration: const Duration(milliseconds: 200),
          height: 28.0,
          padding: EdgeInsets.symmetric(horizontal: compact ? 5.0 : 8.0),
          decoration: BoxDecoration(
            color: bgColor,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: borderColor, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaZeroLatencyTap.ink(
                  gestureKey: SaveStateKeys.indicatorPill,
                  onTap: () => _openPopover(context),
                  onDoubleTap: () => _handleDoubleTapReset(state),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      ..._buildContentForState(context, studioTheme, state),
                    ],
                  ),
                ),
                if (state is SaveStateError)
                  ..._buildErrorActionButtons(
                    context,
                    statusAmber,
                    statusError,
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  String _tooltipForState(SaveState state) {
    return switch (state) {
      SaveStateSaving() => 'Writing mutations to local WAL / OPFS storage...',
      SaveStateSavedLocal(:final rev) => 'Saved locally (rev $rev)',
      SaveStateSynced(:final rev, :final peers) =>
        'Synced · rev $rev · $peers ${peers == 1 ? 'peer' : 'peers'}. Click for sync details.',
      SaveStateOfflinePending(:final rev, :final outboxCount) =>
        'Offline · rev $rev · $outboxCount pending ${outboxCount == 1 ? 'operation' : 'operations'} in outbox.',
      SaveStateError(:final message, :final path) =>
        'Save Error: $message${path != null ? " ($path)" : ""}. Click to retry or export.',
    };
  }

  Widget _buildStatusTextBadge(String text, Color color, {double? maxWidth}) {
    return Container(
      key: const Key('save_state_status_text_badge'),
      height: 18.0,
      constraints: maxWidth != null ? BoxConstraints(maxWidth: maxWidth) : null,
      padding: EdgeInsets.symmetric(horizontal: compact ? 4.0 : 5.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          text,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            letterSpacing: compact ? -0.25 : 0.0,
            fontWeight: FontWeight.w600,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: color,
          ),
        ),
      ),
    );
  }

  List<Widget> _buildContentForState(
    BuildContext context,
    StudioThemeData studioTheme,
    SaveState state,
  ) {
    final bool isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final statusGreen =
        isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen;
    final statusAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final statusCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final statusError =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;

    switch (state) {
      case SaveStateSaving():
        return <Widget>[
          const SizedBox(
            key: SaveStateKeys.spinner,
            width: 13.0,
            height: 13.0,
            child: TonaLoadingAnimation(compact: true, size: 13.0),
          ),
          const SizedBox(width: 5.0),
          _buildStatusTextBadge('Saving…', statusCyan),
        ];

      case SaveStateSavedLocal():
        return <Widget>[
          TonaSvgIcon(
            TonaIcon.check,
            key: SaveStateKeys.checkIcon,
            size: 13.0,
            color: statusGreen,
          ),
          SizedBox(width: compact ? 3.0 : 4.0),
          _buildStatusTextBadge('Saved locally', statusGreen),
        ];

      case SaveStateSynced(:final rev, :final peers):
        return <Widget>[
          TonaSvgIcon(
            TonaIcon.check,
            key: SaveStateKeys.checkIcon,
            size: 13.0,
            color: statusGreen,
          ),
          SizedBox(width: compact ? 3.0 : 4.0),
          _buildStatusTextBadge('Synced · rev $rev', statusGreen),
          if (showPeerBadge && peers > 0) ...<Widget>[
            SizedBox(width: compact ? 3.0 : 5.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _openPopover(context),
              child: Container(
                key: SaveStateKeys.peerBadge,
                height: 18.0,
                padding: EdgeInsets.symmetric(horizontal: compact ? 4.0 : 5.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '$peers ${peers == 1 ? 'peer' : 'peers'}',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: statusGreen,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ];

      case SaveStateOfflinePending(:final outboxCount):
        return <Widget>[
          Container(
            key: SaveStateKeys.amberBadge,
            child: TonaSvgIcon(
              TonaIcon.cloudOff,
              size: 13.0,
              color: statusAmber,
            ),
          ),
          const SizedBox(width: 4.0),
          _buildStatusTextBadge(
            'Offline · $outboxCount ${outboxCount == 1 ? 'edit' : 'edits'} saved locally',
            statusAmber,
          ),
        ];

      case SaveStateError(:final message):
        return <Widget>[
          Container(
            key: SaveStateKeys.redAlertBadge,
            child: TonaSvgIcon(
              TonaIcon.warning,
              size: 13.0,
              color: statusError,
            ),
          ),
          const SizedBox(width: 4.0),
          _buildStatusTextBadge(
            compact ? 'Save Error' : 'Save Error: $message',
            statusError,
            maxWidth: compact ? 68.0 : 210.0,
          ),
        ];
    }
  }

  List<Widget> _buildErrorActionButtons(
    BuildContext context,
    Color statusAmber,
    Color statusError,
  ) {
    return <Widget>[
      const SizedBox(width: 6.0),
      TonaZeroLatencyTap.ink(
        gestureKey: SaveStateKeys.retryButton,
        onTap: controller.retrySave,
        onDoubleTap: () => _openPopover(context),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('save_state_retry_badge'),
          height: 20.0,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          decoration: BoxDecoration(
            color: statusError.withValues(alpha: 0.25),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: statusError.withValues(alpha: 0.65),
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.refresh, size: 10.0, color: statusError),
                const SizedBox(width: 3.0),
                Text(
                  'Retry',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: statusError,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
      const SizedBox(width: 4.0),
      TonaZeroLatencyTap.ink(
        gestureKey: SaveStateKeys.exportTonaButton,
        onTap: () => unawaited(_exportAndDownloadTonaBundle(controller)),
        onDoubleTap: () => _openPopover(context),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('save_state_export_tona_badge'),
          height: 20.0,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          decoration: BoxDecoration(
            color: statusAmber.withValues(alpha: 0.25),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: statusAmber.withValues(alpha: 0.65),
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.download, size: 10.0, color: statusAmber),
                const SizedBox(width: 3.0),
                Text(
                  'Export .tona',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: statusAmber,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    ];
  }
}

// ---------------------------------------------------------------------------
// Compact SaveState & Sync Popover Dialog (§MC.9)
// ---------------------------------------------------------------------------

class SaveStatePopoverDialog extends StatelessWidget {
  final TonaStudioController controller;

  const SaveStatePopoverDialog({super.key, required this.controller});

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? outerScope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.saveStatusListenable,
        controller.themeManager,
        outerScope?.themeManager,
      ]),
      builder: (BuildContext context, Widget? _) {
        final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
        final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
        final StudioThemeData? scopedTheme = scope?.theme;
        final StudioThemeData ctrlMgrTheme = controller.themeManager.theme;
        final StudioThemeData studioTheme =
            (scopeMgrTheme != null &&
                    (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                        scopeMgrTheme.background.computeLuminance() > 0.45 ||
                        ((scopedTheme?.background.computeLuminance() ?? 0.0) <=
                                0.45 &&
                            ctrlMgrTheme.background.computeLuminance() <=
                                0.45)))
                ? scopeMgrTheme
                : (ctrlMgrTheme.mode == StudioThemeMode.abletonLight ||
                    ctrlMgrTheme.background.computeLuminance() > 0.45)
                ? ctrlMgrTheme
                : (scopedTheme ?? ctrlMgrTheme);
        final bool isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final statusGreen =
            isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen;
        final statusAmber =
            isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
        final statusCyan =
            isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
        final statusError =
            isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
        final buttonFg =
            isLightMode ? Colors.white : AppConstants.canvasSurface;

        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? controller.themeManager,
          child: Dialog(
            key: SaveStateKeys.popover,
            backgroundColor: studioTheme.surface,
            surfaceTintColor: Colors.transparent,
            elevation: 8.0,
            insetPadding: const EdgeInsets.symmetric(
              horizontal: 14.0,
              vertical: 20.0,
            ),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10.0),
              side: BorderSide(color: studioTheme.border, width: 0.8),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 380.0),
              child: Padding(
                padding: const EdgeInsets.all(16.0),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () =>
                                  controller.saveState is SaveStateError
                                      ? controller.retrySave()
                                      : controller.syncOutbox(),
                          child: Container(
                            key: const Key('save_state_popover_title_badge'),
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
                                    TonaIcon.oscilloscope,
                                    size: 14.0,
                                    color: statusCyan,
                                  ),
                                  const SizedBox(width: 6.0),
                                  Text(
                                    'Persistence & Offline Sync',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 11.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: studioTheme.primaryText,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        const Spacer(),
                        InkWell(
                          borderRadius: BorderRadius.circular(5.0),
                          onTap: () {
                            if (Navigator.of(context).canPop()) {
                              Navigator.of(context).pop();
                            }
                          },
                          child: Container(
                            key: SaveStateKeys.popoverCloseButton,
                            width: 28.0,
                            height: 28.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: studioTheme.border,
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
                    const SizedBox(height: 12.0),
                    Divider(
                      color: studioTheme.border,
                      height: 0.8,
                      thickness: 0.8,
                    ),
                    const SizedBox(height: 12.0),
                    _buildDetailRow(
                      label: 'Local WAL Revision',
                      value: 'rev ${controller.localWalRevision}',
                      valueColor: statusCyan,
                      studioTheme: studioTheme,
                      onDoubleTap: controller.syncOutbox,
                    ),
                    const SizedBox(height: 8.0),
                    _buildDetailRow(
                      label: 'Last Server Sync',
                      value: controller.lastServerSyncFormatted,
                      valueColor: studioTheme.primaryText,
                      studioTheme: studioTheme,
                      onDoubleTap: controller.syncOutbox,
                    ),
                    const SizedBox(height: 8.0),
                    _buildDetailRow(
                      label: 'Outbox Queue Count',
                      value: '${controller.outboxCount} ops',
                      valueColor:
                          controller.outboxCount > 0
                              ? statusAmber
                              : statusGreen,
                      studioTheme: studioTheme,
                      onDoubleTap: controller.syncOutbox,
                    ),
                    const SizedBox(height: 8.0),
                    _buildDetailRow(
                      label: 'Storage Backend',
                      value: controller.storageBackend,
                      valueColor: statusAmber,
                      studioTheme: studioTheme,
                      onDoubleTap:
                          () => unawaited(
                            _exportAndDownloadTonaBundle(controller),
                          ),
                    ),
                    const SizedBox(height: 8.0),
                    _buildDetailRow(
                      label: 'Current Status',
                      value: controller.saveState.displayLabel,
                      valueColor:
                          controller.saveState is SaveStateError
                              ? statusError
                              : studioTheme.secondaryText,
                      studioTheme: studioTheme,
                      onDoubleTap:
                          () =>
                              controller.saveState is SaveStateError
                                  ? controller.retrySave()
                                  : controller.syncOutbox(),
                    ),
                    const SizedBox(height: 16.0),
                    Divider(
                      color: studioTheme.border,
                      height: 0.8,
                      thickness: 0.8,
                    ),
                    const SizedBox(height: 14.0),
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: OutlinedButton.icon(
                            key: SaveStateKeys.popoverExportButton,
                            icon: TonaSvgIcon(
                              TonaIcon.download,
                              size: 13.0,
                              color: statusAmber,
                            ),
                            label: const Text(
                              'Export .tona',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.5,
                                height: 1.0,
                                fontFeatures: <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                            style: OutlinedButton.styleFrom(
                              foregroundColor: statusAmber,
                              minimumSize: const Size(0, 28.0),
                              fixedSize: const Size.fromHeight(28.0),
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              visualDensity: VisualDensity.compact,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10.0,
                              ),
                              side: BorderSide(
                                color: statusAmber.withValues(alpha: 0.45),
                                width: 0.8,
                              ),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(5.0),
                                side: BorderSide(
                                  color: statusAmber.withValues(alpha: 0.45),
                                  width: 0.8,
                                ),
                              ),
                            ),
                            onPressed: () async {
                              await _exportAndDownloadTonaBundle(controller);
                              if (context.mounted &&
                                  Navigator.of(context).canPop()) {
                                Navigator.of(context).pop();
                              }
                            },
                          ),
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: KeyedSubtree(
                            key: const Key('save_state_sync_now_btn'),
                            child: ElevatedButton.icon(
                              key: SaveStateKeys.popoverSyncButton,
                              icon: TonaSvgIcon(
                                TonaIcon.sync,
                                size: 13.0,
                                color: buttonFg,
                              ),
                              label: Text(
                                'Sync Outbox',
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.5,
                                  height: 1.0,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: buttonFg,
                                ),
                              ),
                              style: ElevatedButton.styleFrom(
                                backgroundColor: statusCyan,
                                foregroundColor: buttonFg,
                                minimumSize: const Size(0, 28.0),
                                fixedSize: const Size.fromHeight(28.0),
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                visualDensity: VisualDensity.compact,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 10.0,
                                ),
                                side: BorderSide(
                                  color: statusCyan.withValues(alpha: 0.85),
                                  width: 0.8,
                                ),
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.circular(5.0),
                                  side: BorderSide(
                                    color: statusCyan.withValues(alpha: 0.85),
                                    width: 0.8,
                                  ),
                                ),
                              ),
                              onPressed: () async {
                                await controller.syncOutbox();
                                if (context.mounted &&
                                    Navigator.of(context).canPop()) {
                                  Navigator.of(context).pop();
                                }
                              },
                            ),
                          ),
                        ),
                      ],
                    ),
                    if (controller.saveState is SaveStateError) ...<Widget>[
                      const SizedBox(height: 8.0),
                      SizedBox(
                        width: double.infinity,
                        child: ElevatedButton.icon(
                          key: SaveStateKeys.popoverRetryButton,
                          icon: TonaSvgIcon(
                            TonaIcon.refresh,
                            size: 13.0,
                            color: buttonFg,
                          ),
                          label: Text(
                            'Retry WAL fsync',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.5,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: buttonFg,
                            ),
                          ),
                          style: ElevatedButton.styleFrom(
                            backgroundColor: statusError,
                            foregroundColor: buttonFg,
                            minimumSize: const Size(0, 28.0),
                            fixedSize: const Size.fromHeight(28.0),
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            visualDensity: VisualDensity.compact,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
                            side: BorderSide(
                              color: statusError.withValues(alpha: 0.85),
                              width: 0.8,
                            ),
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(5.0),
                              side: BorderSide(
                                color: statusError.withValues(alpha: 0.85),
                                width: 0.8,
                              ),
                            ),
                          ),
                          onPressed: () async {
                            await controller.retrySave();
                            if (context.mounted &&
                                Navigator.of(context).canPop()) {
                              Navigator.of(context).pop();
                            }
                          },
                        ),
                      ),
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

  Widget _buildDetailRow({
    required String label,
    required String value,
    required Color valueColor,
    required StudioThemeData studioTheme,
    VoidCallback? onDoubleTap,
  }) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: onDoubleTap,
          child: Container(
            key: Key('save_state_detail_label_badge_$label'),
            height: 18.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                label,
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
        const SizedBox(width: 8.0),
        Flexible(
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: onDoubleTap,
            child: Container(
              key: Key('save_state_detail_badge_$label'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  value,
                  textAlign: TextAlign.end,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: valueColor,
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}
