import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../midi/midi.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

/// Centralized styling tokens for sidechain picker surfaces.
abstract final class SidechainPickerTokens {
  static const Color darkCardBackground = Color(0xFF141720);
  static const Color darkDropdownBackground = Color(0xFF1A1E29);
  static const Color borderColor = Color(0xFF2C3242);
  static const Color activeGreen = Color(0xFF00E676);
  static const Color duckingYellow = Color(0xFFFFD600);
  static const Color inactiveMuted = Color(0xFF6B7280);
  static const Color cyanAccent = Color(0xFF00E5FF);
  static const Color primaryText = Color(0xFFF3F4F6);
  static const Color secondaryText = Color(0xFF9CA3AF);
  static const double borderRadius = 5.0;
}

/// Interactive picker widget for assigning cross-track sidechain routing
/// on keyed dynamics processors such as `compress` and `gate`.
class SidechainSourcePicker extends StatelessWidget {
  const SidechainSourcePicker({
    this.targetTrack = '',
    this.targetDevice = '',
    required this.availableSources,
    String? currentSource,
    String? selectedSource,
    this.isDucking = false,
    this.compact = false,
    this.onSourceChanged,
    this.studioTheme,
    super.key,
  }) : currentSource = selectedSource ?? currentSource;

  /// The receiving track being keyed (e.g. `'bass'`).
  final String targetTrack;

  /// The keyed device identifier on the receiving track (e.g. `'compress'`, `'gate'`).
  final String targetDevice;

  /// Available trigger source tracks declared in the script.
  final List<String> availableSources;

  /// Currently configured sidechain trigger track, or `null` if unrouted.
  final String? currentSource;

  /// Alias for [currentSource] providing compatibility with selectedSource callers.
  String? get selectedSource => currentSource;

  /// Whether ducking / gain reduction is actively engaged in real time.
  final bool isDucking;

  /// Whether to render a compact label (`SC:`) and condensed dropdown for narrow docks.
  final bool compact;

  /// Invoked when the user selects a new trigger track or clears the routing to `null`.
  final ValueChanged<String?>? onSourceChanged;

  /// Optional active studio theme tokens.
  final StudioThemeData? studioTheme;

  /// Clean, deduplicated list of candidate source tracks excluding empty, `'None'`, and self (`targetTrack`).
  List<String> get resolvedSources {
    final selfTrack = targetTrack.trim();
    final seen = <String>{};
    final result = <String>[];
    for (final raw in availableSources) {
      final src = raw.trim();
      if (src.isEmpty || src == 'None') continue;
      if (selfTrack.isNotEmpty && src == selfTrack) continue;
      if (seen.add(src)) {
        result.add(src);
      }
    }
    return result;
  }

  bool get isRouted =>
      currentSource != null &&
      currentSource!.trim().isNotEmpty &&
      currentSource!.trim() != 'None' &&
      resolvedSources.contains(currentSource!.trim());

  void _clearSidechainRouting() {
    onSourceChanged?.call(null);
    MidiLearnManager.instance.sendFeedbackForTarget(
      '${targetTrack.isEmpty ? "track" : targetTrack}.sidechain_enabled',
      0.0,
    );
  }

  void _toggleOrClearSidechainRouting() {
    if (isRouted) {
      _clearSidechainRouting();
      return;
    }
    final sources = resolvedSources;
    if (sources.isNotEmpty) {
      onSourceChanged?.call(sources.first);
      MidiLearnManager.instance.sendFeedbackForTarget(
        '${targetTrack.isEmpty ? "track" : targetTrack}.sidechain_enabled',
        1.0,
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final scoped = StudioThemeScope.maybeOf(context);
        final theme =
            (scoped?.themeManager != null &&
                    (scoped!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scoped.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        ((studioTheme == null ||
                                studioTheme!.background.computeLuminance() <=
                                    0.45) &&
                            scoped.theme.background.computeLuminance() <=
                                0.45)))
                ? scoped.themeManager!.theme
                : (studioTheme ??
                    scoped?.theme ??
                    StudioThemeData.nordicObsidian);
        final isLightMode =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final activeColor =
            isLightMode
                ? (isDucking
                    ? const Color(0xFF92400E)
                    : const Color(0xFF047857))
                : (isDucking
                    ? SidechainPickerTokens.duckingYellow
                    : SidechainPickerTokens.activeGreen);

        return StudioThemeScope(
          theme: theme,
          themeManager: scoped?.themeManager,
          child: Container(
            key: const Key('sidechain_source_picker_bar'),
            padding: EdgeInsets.symmetric(
              horizontal: compact ? 4.0 : 6.0,
              vertical: compact ? 2.5 : 4.0,
            ),
            decoration: BoxDecoration(
              color: theme.interactiveSurface.withValues(alpha: 0.35),
              borderRadius: BorderRadius.circular(
                SidechainPickerTokens.borderRadius,
              ),
              border: Border.all(
                color: theme.border.withValues(alpha: 0.6),
                width: 0.8,
              ),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: _toggleOrClearSidechainRouting,
                  child: Container(
                    key: const Key('sidechain_source_label_badge'),
                    height: 24.0,
                    padding: EdgeInsets.symmetric(
                      horizontal: compact ? 4.5 : 6.0,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        compact ? 'SC:' : 'Sidechain From:',
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          fontFamily: AppConstants.monoFontFamily,
                          color: theme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                SizedBox(width: compact ? 3.5 : 5.0),
                _buildDropdown(context, theme),
                SizedBox(width: compact ? 3.5 : 5.0),
                _buildActiveIndicator(theme, activeColor),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildDropdown(BuildContext context, StudioThemeData theme) {
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeCyan = isLightMode ? const Color(0xFF0369A1) : theme.accentCyan;
    final validSources = resolvedSources;
    final trimmedCurrent = currentSource?.trim();
    final effectiveValue =
        (trimmedCurrent != null &&
                trimmedCurrent.isNotEmpty &&
                trimmedCurrent != 'None' &&
                validSources.contains(trimmedCurrent))
            ? trimmedCurrent
            : null;

    final items = <DropdownMenuItem<String?>>[
      DropdownMenuItem<String?>(
        key: const Key('sidechain_item_none'),
        value: null,
        child: Container(
          key: const Key('sidechain_item_badge_none'),
          height: 16.0,
          padding: const EdgeInsets.symmetric(horizontal: 5.0),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              compact ? 'None' : 'None (Off)',
              style: TextStyle(
                fontSize: 10.0,
                height: 1.0,
                fontFamily: AppConstants.monoFontFamily,
                color: theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ),
      for (final src in validSources)
        DropdownMenuItem<String?>(
          key: Key('sidechain_item_$src'),
          value: src,
          child: Container(
            key: Key('sidechain_item_badge_$src'),
            height: 16.0,
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                src,
                style: TextStyle(
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  fontFamily: AppConstants.monoFontFamily,
                  color: activeCyan,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
        ),
    ];

    return Container(
      height: 24.0,
      alignment: Alignment.centerLeft,
      padding: const EdgeInsets.symmetric(horizontal: 5.0),
      decoration: BoxDecoration(
        color: theme.card,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color:
              effectiveValue != null
                  ? activeCyan.withValues(alpha: 0.6)
                  : theme.divider,
          width: 0.8,
        ),
      ),
      child: DropdownButtonHideUnderline(
        child: DropdownButton<String?>(
          key: const Key('sidechain_picker_dropdown'),
          isDense: true,
          borderRadius: BorderRadius.circular(5.0),
          value: effectiveValue,
          icon: TonaSvgIcon(
            TonaIcon.chevronDown,
            size: 12.0,
            color: theme.secondaryText,
          ),
          dropdownColor: theme.card,
          style: TextStyle(
            fontSize: 10.5,
            height: 1.0,
            fontFamily: AppConstants.monoFontFamily,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: theme.primaryText,
          ),
          items: items,
          onChanged: (String? newSource) {
            onSourceChanged?.call(newSource);
            final isAct =
                newSource != null &&
                newSource.isNotEmpty &&
                newSource != 'None';
            MidiLearnManager.instance.sendFeedbackForTarget(
              '${targetTrack.isEmpty ? "track" : targetTrack}.sidechain_enabled',
              isAct ? 1.0 : 0.0,
            );
          },
        ),
      ),
    );
  }

  Widget _buildActiveIndicator(StudioThemeData theme, Color indicatorColor) {
    final statusColor = isRouted ? indicatorColor : theme.mutedText;
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: _toggleOrClearSidechainRouting,
      child: Container(
        key: const Key('sidechain_active_indicator'),
        height: 24.0,
        padding: EdgeInsets.symmetric(horizontal: compact ? 3.0 : 6.0),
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
                width: 6.0,
                height: 6.0,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: statusColor,
                ),
              ),
              SizedBox(width: compact ? 2.5 : 4.0),
              Text(
                isRouted ? (compact ? 'ON' : 'ACTIVE') : 'OFF',
                style: TextStyle(
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.bold,
                  fontFamily: AppConstants.monoFontFamily,
                  color: statusColor,
                  letterSpacing: compact ? 0.0 : 0.5,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Standalone studio device card wrapping [SidechainSourcePicker] with device metadata header.
class SidechainPickerCard extends StatelessWidget {
  const SidechainPickerCard({
    this.targetTrack = '',
    this.targetDevice = '',
    required this.availableSources,
    String? currentSource,
    String? selectedSource,
    this.isDucking = false,
    this.onSourceChanged,
    this.studioTheme,
    super.key,
  }) : currentSource = selectedSource ?? currentSource;

  final String targetTrack;
  final String targetDevice;
  final List<String> availableSources;
  final String? currentSource;

  /// Alias for [currentSource] providing compatibility with selectedSource callers.
  String? get selectedSource => currentSource;
  final bool isDucking;
  final ValueChanged<String?>? onSourceChanged;
  final StudioThemeData? studioTheme;

  /// Clean, deduplicated list of candidate source tracks excluding empty, `'None'`, and self (`targetTrack`).
  List<String> get resolvedSources {
    final selfTrack = targetTrack.trim();
    final seen = <String>{};
    final result = <String>[];
    for (final raw in availableSources) {
      final src = raw.trim();
      if (src.isEmpty || src == 'None') continue;
      if (selfTrack.isNotEmpty && src == selfTrack) continue;
      if (seen.add(src)) {
        result.add(src);
      }
    }
    return result;
  }

  bool get isRouted =>
      currentSource != null &&
      currentSource!.trim().isNotEmpty &&
      currentSource!.trim() != 'None' &&
      resolvedSources.contains(currentSource!.trim());

  void _clearSidechainRouting() {
    onSourceChanged?.call(null);
    MidiLearnManager.instance.sendFeedbackForTarget(
      '${targetTrack.isEmpty ? "track" : targetTrack}.sidechain_enabled',
      0.0,
    );
  }

  void _toggleOrClearSidechainRouting() {
    if (isRouted) {
      _clearSidechainRouting();
      return;
    }
    final sources = resolvedSources;
    if (sources.isNotEmpty) {
      onSourceChanged?.call(sources.first);
      MidiLearnManager.instance.sendFeedbackForTarget(
        '${targetTrack.isEmpty ? "track" : targetTrack}.sidechain_enabled',
        1.0,
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final scoped = StudioThemeScope.maybeOf(context);
        final theme =
            (scoped?.themeManager != null &&
                    (scoped!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scoped.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        ((studioTheme == null ||
                                studioTheme!.background.computeLuminance() <=
                                    0.45) &&
                            scoped.theme.background.computeLuminance() <=
                                0.45)))
                ? scoped.themeManager!.theme
                : (studioTheme ??
                    scoped?.theme ??
                    StudioThemeData.nordicObsidian);

        return StudioThemeScope(
          theme: theme,
          themeManager: scoped?.themeManager,
          child: Container(
            key: const Key('sidechain_picker_card_surface'),
            margin: const EdgeInsets.all(4.0),
            padding: const EdgeInsets.all(8.0),
            decoration: BoxDecoration(
              color: theme.surface,
              borderRadius: BorderRadius.circular(
                SidechainPickerTokens.borderRadius,
              ),
              border: Border.all(color: theme.divider, width: 0.8),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                _buildHeader(theme),
                const SizedBox(height: 8.0),
                SidechainSourcePicker(
                  targetTrack: targetTrack,
                  targetDevice: targetDevice,
                  availableSources: availableSources,
                  currentSource: currentSource,
                  isDucking: isDucking,
                  onSourceChanged: onSourceChanged,
                  studioTheme: theme,
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildHeader(StudioThemeData theme) {
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeCyan = isLightMode ? const Color(0xFF0369A1) : theme.accentCyan;
    final clearColor = isLightMode ? const Color(0xFFB91C1C) : Colors.redAccent;
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: <Widget>[
        Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: _toggleOrClearSidechainRouting,
              child: Container(
                key: const Key('sidechain_header_title_badge'),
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
                      TonaSvgIcon(
                        TonaIcon.altRoute,
                        size: 12.0,
                        color: activeCyan,
                      ),
                      const SizedBox(width: 4.5),
                      Text(
                        'SIDECHAIN ROUTING',
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.bold,
                          fontFamily: AppConstants.monoFontFamily,
                          color: theme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: _toggleOrClearSidechainRouting,
              child: Container(
                key: const Key('sidechain_target_badge'),
                height: 22.0,
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '$targetTrack.$targetDevice',
                    style: TextStyle(
                      fontSize: 10.0,
                      height: 1.0,
                      fontFamily: AppConstants.monoFontFamily,
                      color: activeCyan,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
        if (isRouted)
          Tooltip(
            message: 'Clear Sidechain Routing',
            child: TonaZeroLatencyTap.ink(
              gestureKey: const Key('sidechain_quick_clear_btn'),
              onTap: _clearSidechainRouting,
              onDoubleTap: _clearSidechainRouting,
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: const Key('sidechain_clear_btn'),
                height: 22.0,
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: BoxDecoration(
                  color: clearColor.withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: clearColor.withValues(alpha: 0.65),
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
                        size: 10.5,
                        color: clearColor,
                      ),
                      const SizedBox(width: 3.0),
                      Text(
                        'CLEAR',
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFamily: AppConstants.monoFontFamily,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: clearColor,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}
