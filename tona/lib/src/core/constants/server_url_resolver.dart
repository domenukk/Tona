import 'package:flutter/foundation.dart';

/// Shared server URL, WebSocket URL, auth token, and native library path resolvers
/// delegated from [AppConstants].
abstract final class StudioServerUrlResolver {
  static const int defaultServerPort = 8089;
  static const String queryParamAuthToken = 'auth_token';
  static const String queryParamToken = 'token';

  /// Candidate relative and workspace paths for loading `tonalang` native cdylib via `dart:ffi`.
  static const List<String> desktopLibrarySearchPaths = <String>[
    '../target/release/tonalang.dll',
    '../target/debug/tonalang.dll',
    'target/release/tonalang.dll',
    'target/debug/tonalang.dll',
    '../target/release/deps/tonalang.dll',
    '../target/debug/deps/tonalang.dll',
    'target/release/deps/tonalang.dll',
    'target/debug/deps/tonalang.dll',
    'tonalang.dll',
    '../target/release/libtonalang.dylib',
    '../target/debug/libtonalang.dylib',
    'target/release/libtonalang.dylib',
    'target/debug/libtonalang.dylib',
    '../target/release/deps/libtonalang.dylib',
    '../target/debug/deps/libtonalang.dylib',
    'target/release/deps/libtonalang.dylib',
    'target/debug/deps/libtonalang.dylib',
    'libtonalang.dylib',
    '../target/release/libtonalang.so',
    '../target/debug/libtonalang.so',
    'target/release/libtonalang.so',
    'target/debug/libtonalang.so',
    '../target/release/deps/libtonalang.so',
    '../target/debug/deps/libtonalang.so',
    'target/release/deps/libtonalang.so',
    'target/debug/deps/libtonalang.so',
    'libtonalang.so',
  ];

  static bool _hasHttpOrigin(Uri uri) =>
      (uri.scheme == 'http' || uri.scheme == 'https') && uri.host.isNotEmpty;

  static String _stripTrailingSlashes(String raw) {
    var trimmed = raw.trim();
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    return trimmed;
  }

  static bool isLegacyDefaultServerUrl(String? rawUrl) {
    if (rawUrl == null) return true;
    final trimmed = _stripTrailingSlashes(rawUrl);
    if (trimmed.isEmpty) return true;
    final lower = trimmed.toLowerCase();
    return lower == 'http://127.0.0.1:$defaultServerPort' ||
        lower == 'http://localhost:$defaultServerPort' ||
        lower == 'ws://127.0.0.1:$defaultServerPort' ||
        lower == 'ws://localhost:$defaultServerPort';
  }

  static String resolveServerBaseUrl({Uri? baseUri}) {
    final base = baseUri ?? Uri.base;
    if (_hasHttpOrigin(base)) {
      final portPart = base.hasPort ? ':${base.port}' : '';
      return '${base.scheme}://${base.host}$portPart';
    }
    return 'http://127.0.0.1:$defaultServerPort';
  }

  static String resolveWsBaseUrl({Uri? baseUri}) {
    final base = baseUri ?? Uri.base;
    if (_hasHttpOrigin(base)) {
      final wsScheme = base.scheme == 'https' ? 'wss' : 'ws';
      final portPart = base.hasPort ? ':${base.port}' : '';
      return '$wsScheme://${base.host}$portPart';
    }
    return 'ws://127.0.0.1:$defaultServerPort';
  }

  static String resolveEffectiveServerHttpUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) {
    final trimmed = _stripTrailingSlashes(configuredUrl ?? '');
    if (trimmed.isEmpty) return resolveServerBaseUrl(baseUri: baseUri);
    final base = baseUri ?? Uri.base;
    if (isLegacyDefaultServerUrl(trimmed) &&
        _hasHttpOrigin(base) &&
        (kIsWeb || base.port != defaultServerPort)) {
      return resolveServerBaseUrl(baseUri: base);
    }
    return trimmed;
  }

  static String resolveEffectiveServerWsUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) {
    final trimmed = _stripTrailingSlashes(configuredUrl ?? '');
    if (trimmed.isEmpty) return resolveWsBaseUrl(baseUri: baseUri);
    final base = baseUri ?? Uri.base;
    if (isLegacyDefaultServerUrl(trimmed) &&
        _hasHttpOrigin(base) &&
        (kIsWeb || base.port != defaultServerPort)) {
      return resolveWsBaseUrl(baseUri: base);
    }
    return trimmed;
  }

  static String deriveWsBaseUrlFromServerUrl(String rawUrl) {
    final trimmed = _stripTrailingSlashes(rawUrl);
    if (trimmed.isEmpty) return resolveWsBaseUrl();
    final lower = trimmed.toLowerCase();
    if (lower.startsWith('https://')) {
      return 'wss://${trimmed.substring('https://'.length)}';
    }
    if (lower.startsWith('http://')) {
      return 'ws://${trimmed.substring('http://'.length)}';
    }
    if (lower.startsWith('wss://') || lower.startsWith('ws://')) {
      return trimmed;
    }
    return 'ws://$trimmed';
  }

  static String resolveInitialServerAuthToken({Uri? baseUri}) {
    final Uri? source = baseUri ?? (kIsWeb ? Uri.base : null);
    if (source == null || !source.hasQuery) return '';
    for (final String segment in source.query.split('&')) {
      String? rawVal;
      if (segment.startsWith('$queryParamAuthToken=')) {
        rawVal = segment.substring(queryParamAuthToken.length + 1);
      } else if (segment.startsWith('$queryParamToken=')) {
        rawVal = segment.substring(queryParamToken.length + 1);
      }
      if (rawVal != null) {
        try {
          final decoded = Uri.decodeComponent(rawVal).trim();
          if (decoded.isNotEmpty) return decoded;
        } on ArgumentError catch (err) {
          debugPrint('[AppConstants] Malformed auth token query segment: $err');
        }
      }
    }
    return '';
  }
}
