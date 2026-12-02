import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import 'tona_rack_web_iframe.dart';

/// Non-Web no-op for mirroring live parameter values into an embedded iframe.
void postEmbeddedTonaRackParamImpl(
  String pluginId,
  String param,
  double value,
) {}

/// Non-Web no-op for mirroring live theme updates into an embedded iframe.
void postEmbeddedTonaRackThemeImpl(String pluginId, {required bool isDark}) {}

/// Non-Web / headless widget-test representation of the embedded TonaRack plugin surface.
Widget buildEmbeddedTonaRackSurfaceImpl({
  required String pluginId,
  required String pluginName,
  required Color backgroundColor,
  required Color foregroundColor,
  required Color accentColor,
  String? customSrc,
  String? initialPatchJson,
  bool isPlaying = false,
  double bpm = 120.0,
  double beat = 0.0,
  ValueChanged<String>? onPatchChanged,
}) {
  final targetUrl = resolveTonaRackEmbedUrl(pluginId, customSrc: customSrc);
  final hasPatch = initialPatchJson != null && initialPatchJson.isNotEmpty;
  return Container(
    key: Key('$kTonaRackEmbeddedSurfaceKeyPrefix$pluginId'),
    decoration: BoxDecoration(
      color: backgroundColor,
      borderRadius: BorderRadius.circular(kTonaRackEmbeddedSurfaceRadius),
    ),
    alignment: Alignment.center,
    padding: const EdgeInsets.all(16.0),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        TonaSvgIcon(TonaIcon.sliders, size: 22.0, color: accentColor),
        const SizedBox(height: 8.0),
        Text(
          hasPatch
              ? '$pluginName · Live Modular Rack (Inline Patch)'
              : '$pluginName · Live Modular Rack',
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 11.0,
            fontWeight: FontWeight.w700,
            color: foregroundColor,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
        const SizedBox(height: 4.0),
        Text(
          targetUrl,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            color: foregroundColor.withValues(alpha: 0.72),
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ],
    ),
  );
}
