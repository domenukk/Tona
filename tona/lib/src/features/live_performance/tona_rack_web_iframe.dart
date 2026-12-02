import 'package:flutter/material.dart';

import '../../core/protocol/studio_protocol.g.dart';
import 'tona_rack_web_iframe_stub.dart'
    if (dart.library.js_interop) 'tona_rack_web_iframe_web.dart'
    as impl;

/// Default same-origin URL served by `tona-server` for the live TonaRack WebGL2 canvas
/// (generated from `crates/tona-studio-protocol/src/params.rs`).
const String kDefaultTonaRackEmbedPath =
    StudioEmbeddedPluginKeys.tonaRackEmbedPath;

/// Widget key prefix for embedded TonaRack surfaces.
const String kTonaRackEmbeddedSurfaceKeyPrefix = 'tonarack_embedded_surface_';

/// Shared border radius for the embedded TonaRack surface container.
const double kTonaRackEmbeddedSurfaceRadius = 6.0;

/// Returns `true` when [deviceName]/[deviceType]/[trackName] (or [trackName]'s declaration line in
/// [sourceCode]) references the embedded TonaRack modular plugin.
bool isEmbeddedTonaRackPluginDeclaration({
  required String deviceName,
  required String deviceType,
  required String? trackName,
  required String sourceCode,
}) {
  if (StudioEmbeddedPluginKeys.isTonaRackReference(
    '$deviceName $deviceType ${trackName ?? ''}',
  )) {
    return true;
  }
  final tid = trackName?.trim();
  if (tid == null || tid.isEmpty) return false;
  for (final line in sourceCode.split('\n')) {
    final t = line.trimLeft();
    if ((t.startsWith('$tid ') || t.startsWith('$tid=')) &&
        StudioEmbeddedPluginKeys.isTonaRackReference(t)) {
      return true;
    }
  }
  return false;
}

/// Resolves the canonical same-origin iframe URL for [pluginId] with initial theme query state.
String resolveTonaRackEmbedUrl(
  String pluginId, {
  String? customSrc,
  bool isDark = true,
}) =>
    customSrc ??
    StudioEmbeddedPluginKeys.buildTonaRackEmbedUrl(pluginId, isDark: isDark);

/// Mirrors a live parameter mutation into an active embedded TonaRack iframe (Web no-op elsewhere).
void postEmbeddedTonaRackParam(String pluginId, String param, double value) =>
    impl.postEmbeddedTonaRackParamImpl(pluginId, param, value);

/// Mirrors a live host theme change (`dark` / `light`) into an active embedded TonaRack iframe.
void postEmbeddedTonaRackTheme(String pluginId, {required bool isDark}) =>
    impl.postEmbeddedTonaRackThemeImpl(pluginId, isDark: isDark);

/// Builds the live interactive embedded TonaRack modular synthesizer surface on Web,
/// or a clean native-host indicator card on headless/desktop widget tests.
Widget buildEmbeddedTonaRackSurface({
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
}) => impl.buildEmbeddedTonaRackSurfaceImpl(
  pluginId: pluginId,
  pluginName: pluginName,
  backgroundColor: backgroundColor,
  foregroundColor: foregroundColor,
  accentColor: accentColor,
  customSrc: customSrc,
  initialPatchJson: initialPatchJson,
  isPlaying: isPlaying,
  bpm: bpm,
  beat: beat,
  onPatchChanged: onPatchChanged,
);
