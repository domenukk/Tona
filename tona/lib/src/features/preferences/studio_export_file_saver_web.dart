import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show debugPrint;

@JS('document.createElement')
external JSObject _createElement(JSString tag);

@JS('document.body.appendChild')
external void _appendChild(JSObject element);

@JS('document.body.removeChild')
external void _removeChild(JSObject element);

@JS('URL.createObjectURL')
external JSString _createObjectUrl(JSObject blob);

@JS('URL.revokeObjectURL')
external void _revokeObjectUrl(JSString url);

extension type JSBlobPropertyBag._(JSObject _) implements JSObject {
  external factory JSBlobPropertyBag({JSString type});
}

@JS('Blob')
extension type JSBlob._(JSObject _) implements JSObject {
  external factory JSBlob(
    JSArray<JSAny?> blobParts, [
    JSBlobPropertyBag options,
  ]);
  external int get size;
  external JSString get type;
}

/// JS interop representation of HTMLAnchorElement for triggering real downloads.
extension type HTMLAnchorElementJS(JSObject _) implements JSObject {
  external set href(JSString value);
  external set download(JSString value);
  external void click();
}

/// JS interop representation of HTMLInputElement for `<input type="file">` picking on web/mobile browsers.
extension type HTMLInputElementJS(JSObject _) implements JSObject {
  external set type(JSString value);
  external set accept(JSString value);
  external set onchange(JSFunction? callback);
  external set oncancel(JSFunction? callback);
  external JSFileList? get files;
  external void click();
}

@JS('window.addEventListener')
external void _addWindowEventListener(JSString type, JSFunction listener);

@JS('window.removeEventListener')
external void _removeWindowEventListener(JSString type, JSFunction listener);

extension type JSFileList(JSObject _) implements JSObject {
  external int get length;
  external JSFile? item(int index);
}

extension type JSFile(JSObject _) implements JSObject {
  external JSString get name;
  external JSPromise<JSArrayBuffer> arrayBuffer();
}

bool _webDownloadHookRegistered = false;

/// Exposes `__tonaTriggerWebDownload(filename, uint8Array, mimeType)` on `window`
/// so browser E2E verification can exercise the compiled Dart `Blob` + `URL.createObjectURL` path.
void registerWebDownloadBridgeHook() {
  if (_webDownloadHookRegistered) return;
  _webDownloadHookRegistered = true;
  try {
    globalContext.setProperty(
      '__tonaTriggerWebDownload'.toJS,
      ((JSString filename, JSUint8Array bytes, JSString mimeType) {
        final url = triggerWebDownload(
          filename.toDart,
          bytes.toDart,
          mimeType.toDart,
        );
        return (url ?? '').toJS;
      }).toJS,
    );
  } on Object catch (err) {
    debugPrint('registerWebDownloadBridgeHook failed: $err');
  }
}

/// Triggers a real browser file download using a `Blob` + `URL.createObjectURL`
/// (bypassing Chromium's 2 MB `data:` URI navigation limit for large WAV/stem/`.tona` exports).
String? triggerWebDownload(String filename, List<int> bytes, String mimeType) {
  try {
    final payload =
        (bytes is Uint8List ? bytes : Uint8List.fromList(bytes)).toJS;
    final blob = JSBlob(
      <JSAny?>[payload].toJS,
      JSBlobPropertyBag(type: mimeType.toJS),
    );
    final objectUrl = _createObjectUrl(blob);
    final anchor = HTMLAnchorElementJS(_createElement('a'.toJS));
    anchor.href = objectUrl;
    anchor.download = filename.toJS;
    _appendChild(anchor);
    try {
      anchor.click();
    } finally {
      _removeChild(anchor);
    }
    Timer(const Duration(seconds: 30), () {
      try {
        _revokeObjectUrl(objectUrl);
      } on Object catch (err) {
        debugPrint('URL.revokeObjectURL failed for "$filename": $err');
      }
    });
    return objectUrl.toDart;
  } on Object catch (err, stackTrace) {
    debugPrint('triggerWebDownload failed for "$filename": $err\n$stackTrace');
    return null;
  }
}

@JS('fetch')
external JSPromise<JSResponse> _jsFetch(JSString url, [JSRequestInit options]);

extension type JSRequestInit._(JSObject _) implements JSObject {
  external factory JSRequestInit({JSObject headers});
}

extension type JSResponse(JSObject _) implements JSObject {
  external bool get ok;
  external int get status;
  external JSPromise<JSString> text();
}

/// Fetches UTF-8 text from [url] via the browser `fetch()` API on Web, attaching
/// an optional `Authorization: Bearer <token>` header when [authToken] is non-empty.
Future<String?> fetchWebUrlText(String url, {String? authToken}) async {
  try {
    final cleanToken = authToken?.trim() ?? '';
    final JSPromise<JSResponse> fetchPromise;
    if (cleanToken.isNotEmpty) {
      final headersObj = JSObject();
      headersObj.setProperty('Authorization'.toJS, 'Bearer $cleanToken'.toJS);
      fetchPromise = _jsFetch(url.toJS, JSRequestInit(headers: headersObj));
    } else {
      fetchPromise = _jsFetch(url.toJS);
    }
    final resp = await fetchPromise.toDart.timeout(
      const Duration(milliseconds: 1500),
    );
    if (!resp.ok || resp.status != 200) return null;
    final jsText = await resp.text().toDart.timeout(
      const Duration(milliseconds: 1500),
    );
    return jsText.toDart;
  } on Object catch (err) {
    debugPrint('fetchWebUrlText failed for "$url": $err');
    return null;
  }
}

/// Opens the browser / mobile phone file manager via `<input type="file">` and reads `(fileName, bytes)`.
///
/// Wires both the native `oncancel` event and a guarded `window.focus` fallback so cancelling
/// the OS file dialog always resolves cleanly to `null` and never leaves callers stuck (`M39.9`).
Future<(String, Uint8List)?> pickWebFile(String accept) {
  final completer = Completer<(String, Uint8List)?>();
  HTMLInputElementJS? input;
  JSFunction? focusListener;
  Timer? focusFallbackTimer;
  var didAttachToDom = false;

  void cleanup() {
    focusFallbackTimer?.cancel();
    focusFallbackTimer = null;
    if (focusListener != null) {
      try {
        _removeWindowEventListener('focus'.toJS, focusListener!);
      } on Object catch (err) {
        debugPrint('pickWebFile removeEventListener(focus) warning: $err');
      }
      focusListener = null;
    }
    if (didAttachToDom && input != null) {
      didAttachToDom = false;
      try {
        _removeChild(input);
      } on Object catch (err) {
        debugPrint('pickWebFile removeChild warning: $err');
      }
    }
  }

  void finish((String, Uint8List)? result) {
    cleanup();
    if (!completer.isCompleted) {
      completer.complete(result);
    }
  }

  try {
    final el = HTMLInputElementJS(_createElement('input'.toJS));
    input = el;
    el.type = 'file'.toJS;
    el.accept = accept.toJS;
    final styleProp = el.getProperty<JSAny?>('style'.toJS);
    if (styleProp != null && styleProp.isA<JSObject>()) {
      (styleProp as JSObject).setProperty('display'.toJS, 'none'.toJS);
    }
    _appendChild(el);
    didAttachToDom = true;

    el.oncancel =
        (() {
          finish(null);
        }).toJS;

    focusListener =
        (() {
          if (completer.isCompleted) return;
          focusFallbackTimer?.cancel();
          focusFallbackTimer = Timer(const Duration(milliseconds: 350), () {
            if (completer.isCompleted) return;
            final list = el.files;
            if (list == null || list.length == 0) {
              finish(null);
            }
          });
        }).toJS;
    _addWindowEventListener('focus'.toJS, focusListener!);

    el.onchange =
        (() {
          focusFallbackTimer?.cancel();
          final list = el.files;
          if (list == null || list.length == 0) {
            finish(null);
            return;
          }
          final file = list.item(0);
          if (file == null) {
            finish(null);
            return;
          }
          final name = file.name.toDart;
          file
              .arrayBuffer()
              .toDart
              .then((JSArrayBuffer ab) {
                finish((name, ab.toDart.asUint8List()));
              })
              .catchError((Object err) {
                debugPrint('pickWebFile arrayBuffer failed: $err');
                finish(null);
              });
        }).toJS;
    el.click();
  } on Object catch (err) {
    debugPrint('pickWebFile failed: $err');
    finish(null);
  }
  return completer.future;
}

/// Invokes `window.TonbandBridge.exportMuxedAudioVideo(...)` (backed by `web_video_muxer.ts`)
/// to render a genuinely playable muxed audio+video container on Web (`M39.9`).
Future<(Uint8List, String, String)> exportMuxedWebVideo({
  required int width,
  required int height,
  required double fps,
  required double durationSeconds,
  required Float32List audioLeft,
  required Float32List audioRight,
  required int sampleRate,
  String? preset,
  required String preferredFormat,
  double? startBeat,
  double? bpm,
  String? sourceCode,
  String? shaderSource,
  String? compiledGlslEs300,
  List<double>? shaderParams,
  double? bloom,
  double? strobe,
  int? sceneIndex,
}) async {
  final bridgeProp = globalContext.getProperty<JSAny?>('TonbandBridge'.toJS);
  if (bridgeProp == null || !bridgeProp.isA<JSObject>()) {
    throw StateError('TonbandBridge is unavailable for browser video muxing');
  }
  final bridgeObj = bridgeProp as JSObject;
  if (!bridgeObj.hasProperty('exportMuxedAudioVideo'.toJS).toDart) {
    throw StateError(
      'Browser video muxer is unavailable; reload the studio or export GIF/FLAC.',
    );
  }
  final opts = JSObject();
  opts.setProperty('width'.toJS, width.toJS);
  opts.setProperty('height'.toJS, height.toJS);
  opts.setProperty('fps'.toJS, fps.toJS);
  opts.setProperty('durationSeconds'.toJS, durationSeconds.toJS);
  opts.setProperty('audioLeft'.toJS, audioLeft.toJS);
  opts.setProperty('audioRight'.toJS, audioRight.toJS);
  opts.setProperty('sampleRate'.toJS, sampleRate.toJS);
  if (preset != null && preset.trim().isNotEmpty) {
    opts.setProperty('preset'.toJS, preset.trim().toJS);
  }
  if (startBeat != null && startBeat.isFinite && startBeat > 0) {
    opts.setProperty('startBeat'.toJS, startBeat.toJS);
  }
  opts.setProperty(
    'preferredFormat'.toJS,
    (preferredFormat.toLowerCase() == 'mp4' ? 'mp4' : 'webm').toJS,
  );
  if (bpm != null && bpm.isFinite && bpm > 0) {
    opts.setProperty('bpm'.toJS, bpm.toJS);
  }
  if (sourceCode != null && sourceCode.isNotEmpty) {
    opts.setProperty('sourceCode'.toJS, sourceCode.toJS);
  }
  if (shaderSource != null && shaderSource.isNotEmpty) {
    opts.setProperty('shaderSource'.toJS, shaderSource.toJS);
  }
  if (compiledGlslEs300 != null && compiledGlslEs300.isNotEmpty) {
    opts.setProperty('compiledGlslEs300'.toJS, compiledGlslEs300.toJS);
  }
  if (shaderParams != null && shaderParams.isNotEmpty) {
    opts.setProperty(
      'shaderParams'.toJS,
      Float32List.fromList(shaderParams).toJS,
    );
  }
  if (bloom != null && bloom.isFinite) {
    opts.setProperty('bloom'.toJS, bloom.toJS);
  }
  if (strobe != null && strobe.isFinite) {
    opts.setProperty('strobe'.toJS, strobe.toJS);
  }
  if (sceneIndex != null) {
    opts.setProperty('sceneIndex'.toJS, sceneIndex.toJS);
  }
  final rawPromise = bridgeObj.callMethod<JSPromise<JSAny?>>(
    'exportMuxedAudioVideo'.toJS,
    opts,
  );
  final resolved = await rawPromise.toDart;
  if (resolved == null || !resolved.isA<JSObject>()) {
    throw StateError('Browser video muxer returned empty result');
  }
  final resObj = resolved as JSObject;
  final rawBytes = resObj.getProperty<JSAny?>('bytes'.toJS);
  if (rawBytes == null || !rawBytes.isA<JSUint8Array>()) {
    throw StateError('Browser video muxer returned invalid bytes buffer');
  }
  final bytes = (rawBytes as JSUint8Array).toDart;
  final ext = resObj.getProperty<JSString?>('extension'.toJS)?.toDart ?? 'webm';
  final mime =
      resObj.getProperty<JSString?>('mimeType'.toJS)?.toDart ?? 'video/webm';
  return (bytes, ext, mime);
}
