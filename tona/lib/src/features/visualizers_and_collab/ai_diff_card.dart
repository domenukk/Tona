import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export '../../core/bridge/tona_studio_collab_tracks_part.dart'
    show AgentPatchStatus, ProposedAgentPatch;

part 'ai_diff_card_controller_part.dart';

/// Syntax-highlighted unified diff card with Audition, Apply, Reject, and Undo (`M7.4`).
class ProposedAgentDiffCard extends StatelessWidget {
  const ProposedAgentDiffCard({
    required this.patch,
    required this.controller,
    this.compact = false,
    this.showActions = true,
    super.key,
  });

  final ProposedAgentPatch patch;
  final TonaStudioController controller;
  final bool compact;
  final bool showActions;

  void _resetOrRevertPatch() {
    if (controller.isAuditioningPatch(patch.patchId)) {
      controller.stopAgentAudition();
    } else if (controller.getPatchStatus(patch.patchId) ==
        AgentPatchStatus.applied) {
      controller.undoLastAgentPatch(patchId: patch.patchId);
    } else if (controller.getPatchStatus(patch.patchId) ==
        AgentPatchStatus.rejected) {
      controller.resetRejectedAgentPatch(patch);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, Widget? child) {
        final scope = StudioThemeScope.maybeOf(context);
        final scopeMgrTheme = scope?.themeManager?.theme;
        final scopeTheme = scope?.theme;
        final mgrTheme = controller.themeManager.theme;
        final studioTheme =
            (scopeMgrTheme != null &&
                    (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                        scopeMgrTheme.background.computeLuminance() > 0.45 ||
                        (scopeTheme != null &&
                            scopeTheme.background.computeLuminance() <= 0.45 &&
                            mgrTheme.background.computeLuminance() <= 0.45)))
                ? scopeMgrTheme
                : ((scopeTheme != null &&
                        (scopeTheme.mode == StudioThemeMode.abletonLight ||
                            scopeTheme.background.computeLuminance() > 0.45 ||
                            scopeTheme.mode != mgrTheme.mode) &&
                        mgrTheme.background.computeLuminance() <= 0.45)
                    ? scopeTheme
                    : mgrTheme);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeAmber =
            isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeCoral =
            isLightMode ? const Color(0xFFB91C1C) : AppConstants.accentCoral;
        final status = controller.getPatchStatus(patch.patchId);
        final isAuditioning = controller.isAuditioningPatch(patch.patchId);
        final borderColor =
            isAuditioning
                ? activeAmber
                : status == AgentPatchStatus.applied
                ? activeCyan
                : status == AgentPatchStatus.rejected
                ? activeCoral
                : studioTheme.divider;

        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? controller.themeManager,
          child: Container(
            key: Key('agent_diff_card_${patch.patchId}'),
            margin: const EdgeInsets.symmetric(vertical: 4.0),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: borderColor, width: 0.8),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Container(
                  key: Key('agent_diff_header_${patch.patchId}'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 5.0,
                  ),
                  decoration: BoxDecoration(
                    color: studioTheme.card,
                    borderRadius: const BorderRadius.vertical(
                      top: Radius.circular(5.0),
                    ),
                    border: Border(
                      bottom: BorderSide(
                        color: studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                  ),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: _resetOrRevertPatch,
                            child: Container(
                              key: Key(
                                'agent_diff_target_badge_${patch.patchId}',
                              ),
                              height: 20.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 6.0,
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
                                      TonaIcon.sparkles,
                                      size: 12.0,
                                      color: activeAmber,
                                    ),
                                    const SizedBox(width: 5.0),
                                    Flexible(
                                      child: Text(
                                        '${patch.path} : ln ${patch.startLine}-${patch.endLine}',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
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
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 6.0),
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _resetOrRevertPatch,
                        child: Container(
                          key: Key('agent_diff_rev_badge_${patch.patchId}'),
                          height: 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                              'rev ${patch.baseRev}',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.mutedText,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 6.0),
                      _buildStatusBadge(status, isAuditioning, isLightMode),
                    ],
                  ),
                ),
                if (patch.explanation.isNotEmpty)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: _resetOrRevertPatch,
                      child: Container(
                        key: Key(
                          'agent_diff_explanation_badge_${patch.patchId}',
                        ),
                        margin: const EdgeInsets.fromLTRB(8.0, 6.0, 8.0, 0.0),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8.0,
                          vertical: 4.0,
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
                          child: Text(
                            patch.explanation,
                            maxLines: compact ? 1 : 2,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.5,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.primaryText,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                Flexible(
                  child: Container(
                    key: Key('agent_diff_content_${patch.patchId}'),
                    margin: EdgeInsets.fromLTRB(
                      8.0,
                      compact ? 4.0 : 8.0,
                      8.0,
                      compact ? 4.0 : 8.0,
                    ),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6.0,
                      vertical: 4.0,
                    ),
                    constraints: BoxConstraints(
                      maxHeight: compact ? 153.0 : 217.0,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: SingleChildScrollView(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          for (final line in (patch.unifiedDiff.endsWith('\n')
                                  ? patch.unifiedDiff.substring(
                                    0,
                                    patch.unifiedDiff.length - 1,
                                  )
                                  : patch.unifiedDiff)
                              .split('\n'))
                            _buildDiffLine(line, studioTheme, isLightMode),
                        ],
                      ),
                    ),
                  ),
                ),
                if (showActions)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(8.0, 0.0, 8.0, 8.0),
                    child: Wrap(
                      spacing: 6.0,
                      runSpacing: 4.0,
                      alignment: WrapAlignment.end,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: <Widget>[
                        InkWell(
                          key: const Key('agent_diff_audition_button'),
                          onTap: () => controller.auditionAgentPatch(patch),
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: Key(
                              'agent_diff_audition_badge_${patch.patchId}',
                            ),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
                            decoration: BoxDecoration(
                              color:
                                  isAuditioning
                                      ? activeAmber.withValues(alpha: 0.25)
                                      : studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color:
                                    isAuditioning
                                        ? activeAmber
                                        : studioTheme.divider,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    isAuditioning
                                        ? TonaIcon.pause
                                        : TonaIcon.play,
                                    size: 12.0,
                                    color:
                                        isAuditioning
                                            ? activeAmber
                                            : studioTheme.secondaryText,
                                  ),
                                  const SizedBox(width: 4.0),
                                  Text(
                                    isAuditioning
                                        ? 'Auditioning (Click to return)'
                                        : 'Audition',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w600,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color:
                                          isAuditioning
                                              ? activeAmber
                                              : studioTheme.primaryText,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        InkWell(
                          key: const Key('agent_diff_apply_button'),
                          onTap:
                              status == AgentPatchStatus.applied
                                  ? null
                                  : () => controller.applyAgentPatch(patch),
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: Key('agent_diff_apply_badge_${patch.patchId}'),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
                            decoration: BoxDecoration(
                              color:
                                  status == AgentPatchStatus.applied
                                      ? studioTheme.interactiveSurface
                                      : activeCyan,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color:
                                    status == AgentPatchStatus.applied
                                        ? studioTheme.divider
                                        : activeCyan,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.checkCircle,
                                    size: 12.0,
                                    color:
                                        status == AgentPatchStatus.applied
                                            ? studioTheme.secondaryText
                                            : (isLightMode
                                                ? Colors.white
                                                : AppConstants
                                                    .workbenchBackground),
                                  ),
                                  const SizedBox(width: 4.0),
                                  Text(
                                    status == AgentPatchStatus.applied
                                        ? 'Applied'
                                        : 'Apply',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color:
                                          status == AgentPatchStatus.applied
                                              ? studioTheme.secondaryText
                                              : (isLightMode
                                                  ? Colors.white
                                                  : AppConstants
                                                      .workbenchBackground),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        TonaZeroLatencyTap.ink(
                          gestureKey: const Key('agent_diff_reject_button'),
                          onTap:
                              status == AgentPatchStatus.rejected
                                  ? null
                                  : () => controller.rejectAgentPatch(patch),
                          onDoubleTap:
                              status == AgentPatchStatus.rejected
                                  ? _resetOrRevertPatch
                                  : null,
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: Key(
                              'agent_diff_reject_badge_${patch.patchId}',
                            ),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
                            decoration: BoxDecoration(
                              color: studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: studioTheme.divider,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.close,
                                    size: 12.0,
                                    color: studioTheme.mutedText,
                                  ),
                                  const SizedBox(width: 4.0),
                                  Text(
                                    status == AgentPatchStatus.rejected
                                        ? 'Rejected'
                                        : 'Reject',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w600,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color:
                                          status == AgentPatchStatus.rejected
                                              ? activeCoral
                                              : studioTheme.mutedText,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        if (status == AgentPatchStatus.applied)
                          InkWell(
                            key: const Key('agent_diff_undo_button'),
                            onTap:
                                () => controller.undoLastAgentPatch(
                                  patchId: patch.patchId,
                                ),
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              key: Key(
                                'agent_diff_undo_badge_${patch.patchId}',
                              ),
                              height: 28.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10.0,
                              ),
                              decoration: BoxDecoration(
                                color: studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: activeAmber,
                                  width: 0.8,
                                ),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    TonaSvgIcon(
                                      TonaIcon.undo,
                                      size: 12.0,
                                      color: activeAmber,
                                    ),
                                    const SizedBox(width: 4.0),
                                    Text(
                                      'Undo (Cmd/Ctrl+Z)',
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.5,
                                        height: 1.0,
                                        fontWeight: FontWeight.w600,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: activeAmber,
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
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildStatusBadge(
    AgentPatchStatus status,
    bool isAuditioning,
    bool isLightMode,
  ) {
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final (String label, Color badgeColor) =
        isAuditioning
            ? ('AUDITIONING', activeAmber)
            : switch (status) {
              AgentPatchStatus.applied => (
                'APPLIED',
                isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal,
              ),
              AgentPatchStatus.rejected => (
                'REJECTED',
                isLightMode
                    ? const Color(0xFFB91C1C)
                    : AppConstants.accentCoral,
              ),
              AgentPatchStatus.reverted => ('REVERTED', activeAmber),
              AgentPatchStatus.proposed => (
                'PROPOSED',
                isLightMode
                    ? const Color(0xFF6D28D9)
                    : AppConstants.accentLavender,
              ),
            };
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: _resetOrRevertPatch,
      child: Container(
        key: Key('agent_diff_status_badge_${patch.patchId}'),
        height: 20.0,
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
              fontWeight: FontWeight.w700,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: badgeColor,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildDiffLine(
    String line,
    StudioThemeData studioTheme,
    bool isLightMode,
  ) {
    Color textColor = studioTheme.primaryText;
    Color? bgColor;
    FontWeight fontWeight = FontWeight.w400;

    if (line.startsWith('+++') || line.startsWith('---')) {
      textColor = studioTheme.secondaryText;
      fontWeight = FontWeight.w600;
    } else if (line.startsWith('@@')) {
      textColor =
          isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
      fontWeight = FontWeight.w700;
    } else if (line.startsWith('+')) {
      textColor =
          isLightMode ? const Color(0xFF15803D) : const Color(0xFF4ADE80);
      bgColor = const Color(0x2222C55E);
    } else if (line.startsWith('-')) {
      textColor =
          isLightMode ? const Color(0xFFB91C1C) : const Color(0xFFF87171);
      bgColor = const Color(0x22EF4444);
    }

    return Container(
      height: 16.0,
      alignment: Alignment.centerLeft,
      color: bgColor,
      padding: const EdgeInsets.symmetric(horizontal: 4.0),
      child: Text(
        line,
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 11.0,
          color: textColor,
          fontWeight: fontWeight,
          height: 1.0,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
    );
  }
}
