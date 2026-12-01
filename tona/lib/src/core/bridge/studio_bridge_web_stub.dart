import 'dart:async';

import 'studio_bridge_web.dart';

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
