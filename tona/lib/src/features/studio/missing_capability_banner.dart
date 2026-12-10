import 'dart:async' show unawaited;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';

/// Clean, borderless prompt bar surfaced below the top studio header whenever a project references
/// missing neural vocal models or unavailable native plugins (`SPEC.md` §21.2).
///
/// Offers one-click **Download** (for neural vocal models), **Ignore** (pure silence), **Replace**
/// (best-effort `#formant` / built-in synth / dry bypass), or returning to **Strict** (`error`).
class MissingCapabilityBanner extends StatelessWidget {
  const MissingCapabilityBanner({required this.controller, super.key});

  static const Key bannerKey = Key('missing_capability_banner');
  static const Key downloadButtonKey = Key('missing_capability_download_btn');
  static const Key ignoreButtonKey = Key('missing_policy_ignore_btn');
  static const Key replaceButtonKey = Key('missing_policy_replace_btn');
  static const Key strictButtonKey = Key('missing_policy_error_btn');
  static const Key dismissButtonKey = Key('dismiss_missing_capability_btn');

  final TonaStudioController controller;

  StudioThemeData _resolveTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        fallbackPreset: controller.preferences.theme.themePreset,
        explicit: controller.themeManager.theme,
      );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      if (!controller.shouldShowMissingCapabilityBanner) {
        return const SizedBox.shrink();
      }
      final theme = _resolveTheme(context);
      final isLight =
          theme.mode == StudioThemeMode.abletonLight ||
          theme.background.computeLuminance() > 0.45;
      final isBlocking = controller.blockingMissingCapabilityErrors.isNotEmpty;
      final isDownloading = controller.isDownloadingVocalModel;
      final isQuietFrozen = controller.isQuietFrozenStemInfoBanner;
      final canDownload =
          !isDownloading &&
          controller.missingDownloadableVocalModels.isNotEmpty;
      final activePolicy = controller.missingCapabilityPolicy;
      final toneColor =
          isBlocking
              ? (isLight ? const Color(0xFFB45309) : AppConstants.accentAmber)
              : theme.secondaryText;
      final barBg =
          isBlocking
              ? toneColor.withValues(alpha: isLight ? 0.10 : 0.12)
              : theme.card;

      return Container(
        key: bannerKey,
        height: 30.0,
        color: barBg,
        padding: const EdgeInsets.symmetric(
          horizontal: AppConstants.horizontalPadding,
        ),
        child: Row(
          children: <Widget>[
            TonaSvgIcon(
              isDownloading ? TonaIcon.arrowDown : TonaIcon.warning,
              size: 13.0,
              color: isBlocking ? toneColor : theme.secondaryText,
            ),
            const SizedBox(width: 8.0),
            Expanded(
              child: Text(
                controller.missingCapabilitySummaryText,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 11.5,
                  height: 1.1,
                  fontWeight: FontWeight.w500,
                  color: theme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
            if (!isDownloading) ...<Widget>[
              if (canDownload) ...<Widget>[
                const SizedBox(width: 6.0),
                _buildActionChip(
                  key: downloadButtonKey,
                  label: 'Download',
                  tooltip: 'Download pinned vocal model',
                  isPrimary: true,
                  isSelected: false,
                  theme: theme,
                  onTap:
                      () => unawaited(controller.downloadMissingVocalModels()),
                ),
              ],
              if (!isQuietFrozen) ...<Widget>[
                const SizedBox(width: 4.0),
                _buildActionChip(
                  key: ignoreButtonKey,
                  label: MissingCapabilityPolicy.ignore.actionLabel,
                  tooltip: MissingCapabilityPolicy.ignore.description,
                  isPrimary: false,
                  isSelected: activePolicy == MissingCapabilityPolicy.ignore,
                  theme: theme,
                  onTap:
                      () => unawaited(
                        controller.setMissingCapabilityPolicy(
                          MissingCapabilityPolicy.ignore,
                        ),
                      ),
                ),
                const SizedBox(width: 4.0),
                _buildActionChip(
                  key: replaceButtonKey,
                  label: MissingCapabilityPolicy.replace.actionLabel,
                  tooltip: MissingCapabilityPolicy.replace.description,
                  isPrimary: false,
                  isSelected: activePolicy == MissingCapabilityPolicy.replace,
                  theme: theme,
                  onTap:
                      () => unawaited(
                        controller.setMissingCapabilityPolicy(
                          MissingCapabilityPolicy.replace,
                        ),
                      ),
                ),
              ],
              if (activePolicy != MissingCapabilityPolicy.error) ...<Widget>[
                const SizedBox(width: 4.0),
                _buildActionChip(
                  key: strictButtonKey,
                  label: MissingCapabilityPolicy.error.actionLabel,
                  tooltip: MissingCapabilityPolicy.error.description,
                  isPrimary: false,
                  isSelected: false,
                  theme: theme,
                  onTap:
                      () => unawaited(
                        controller.setMissingCapabilityPolicy(
                          MissingCapabilityPolicy.error,
                        ),
                      ),
                ),
              ],
              const SizedBox(width: 6.0),
              Tooltip(
                message: 'Dismiss',
                child: InkWell(
                  key: dismissButtonKey,
                  borderRadius: BorderRadius.circular(5.0),
                  onTap: controller.dismissMissingCapabilityBanner,
                  child: Padding(
                    padding: const EdgeInsets.all(4.0),
                    child: TonaSvgIcon(
                      TonaIcon.close,
                      size: 11.0,
                      color: theme.secondaryText,
                    ),
                  ),
                ),
              ),
            ],
          ],
        ),
      );
    },
  );

  Widget _buildActionChip({
    required Key key,
    required String label,
    required String tooltip,
    required bool isPrimary,
    required bool isSelected,
    required StudioThemeData theme,
    required VoidCallback onTap,
  }) {
    final Color bg;
    final Color fg;
    if (isPrimary) {
      bg = theme.accentCyan.withValues(alpha: 0.18);
      fg = theme.accentCyan;
    } else if (isSelected) {
      bg = theme.interactiveSurface;
      fg = theme.primaryText;
    } else {
      bg = Colors.transparent;
      fg = theme.secondaryText;
    }

    return Tooltip(
      message: tooltip,
      child: InkWell(
        key: key,
        borderRadius: BorderRadius.circular(5.0),
        onTap: onTap,
        child: Container(
          height: 22.0,
          padding: const EdgeInsets.symmetric(horizontal: 8.0),
          decoration: BoxDecoration(
            color: bg,
            borderRadius: BorderRadius.circular(5.0),
          ),
          alignment: Alignment.center,
          child: Text(
            label,
            style: TextStyle(
              fontSize: 11.0,
              height: 1.0,
              fontWeight:
                  (isPrimary || isSelected) ? FontWeight.w600 : FontWeight.w500,
              color: fg,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }
}
