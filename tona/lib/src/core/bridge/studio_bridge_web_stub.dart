import 'dart:async';
import 'dart:convert';
import 'dart:io' show ZLibCodec;

import 'package:flutter/foundation.dart';

import 'studio_bridge_web.dart';

final ZLibCodec _kRawDeflateCodec = ZLibCodec(raw: true);
final Map<String, String> _stubLocalStorage = <String, String>{};

/// In-memory stub for browser localStorage getItem.
String? browserStorageGetItem(String key) => _stubLocalStorage[key];

/// In-memory stub for browser localStorage setItem.
void browserStorageSetItem(String key, String value) {
  _stubLocalStorage[key] = value;
}

/// In-memory stub for browser localStorage removeItem.
void browserStorageRemoveItem(String key) {
  _stubLocalStorage.remove(key);
}

/// In-memory stub for browser localStorage clear.
void browserStorageClear() {
  _stubLocalStorage.clear();
}

/// Stub returning null on non-web platforms where AudioWorklet MessagePort is unused.
Object? takeStudioWorkerAudioPort() => null;

/// No-op URL strategy configuration on non-web platforms (`M25.5`).
void configureWebBrowserUrlStrategy() {}

/// No-op URL hash fragment preservation on non-web platforms (`M25.5`).
void preserveBrowserUrlFragment(String fragment) {}

/// No-op auth token URL stripping on non-web platforms (`P1-2`).
void stripAuthTokenFromBrowserUrl() {}

/// No-op embed query parameter stripping on non-web platforms.
void stripEmbedParamFromBrowserUrl() {}

/// Replaces query/fragment on non-web platforms (no-op).
void replaceBrowserUrlToSession(String? sessionHash) {}

/// Subscribes to browser URL (`hashchange` / `popstate`) navigations (no-op on non-web).
void Function() subscribeBrowserUrlChanges(void Function(Uri uri) onUrlChange) {
  return () {};
}

/// Encodes `.tona` UTF-8 source into a URL-safe RFC 1951 raw-DEFLATE base64url token
/// for self-contained `#tona=<payload>` links that work without a server.
Future<String> encodeEmbeddedTonaPayload(String source) async {
  final compressed = _kRawDeflateCodec.encode(utf8.encode(source));
  return base64Url.encode(compressed).replaceAll('=', '');
}

/// Decodes a `#tona=<payload>` RFC 1951 raw-DEFLATE base64url token back into UTF-8 `.tona` source.
Future<String?> decodeEmbeddedTonaPayload(String encoded) async {
  final clean = encoded.trim();
  if (clean.isEmpty) return null;
  try {
    final normalized = base64Url.normalize(clean);
    final compressed = base64Url.decode(normalized);
    final raw = _kRawDeflateCodec.decode(compressed);
    return utf8.decode(raw);
  } on Object catch (err) {
    debugPrint('[EmbeddedTonaCodec] Failed to decode #tona payload: $err');
    return null;
  }
}

/// Fallback stub for [BrowserWebWorkerTransport] on non-web platforms.
class BrowserWebWorkerTransport implements WebWorkerTransport {
  BrowserWebWorkerTransport({this.workerScript = 'tona_studio_worker.js'});

  final String workerScript;
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();

  @override
  Stream<Object?> get onMessage => _controller.stream;

  void postInitWithAudioPort(Map<String, Object?> initMessage, Object port) {
    postMessage(initMessage);
  }

  @override
  void postMessage(Object message) {
    throw UnsupportedError(
      'BrowserWebWorkerTransport requires a web browser runtime with dart:js_interop. '
      'Inject an explicit WebWorkerTransport in non-web unit tests.',
    );
  }

  @override
  void terminate() {
    _controller.close();
  }
}
