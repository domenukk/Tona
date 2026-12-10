import 'dart:async';
import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:ui_web' as ui_web;

import 'package:flutter/foundation.dart';

import 'studio_bridge_web.dart';

@JS('Worker')
@staticInterop
class WebWorkerJS {
  external factory WebWorkerJS(JSString scriptUrl);
}

extension WebWorkerJSExtension on WebWorkerJS {
  external void postMessage(JSAny? message, [JSArray<JSAny>? transfer]);
  external void terminate();
  external set onmessage(JSFunction? callback);
  external set onerror(JSFunction? callback);
}

@JS()
@staticInterop
class WebWorkerMessageEventJS {}

extension WebWorkerMessageEventJSExtension on WebWorkerMessageEventJS {
  external JSAny? get data;
}

@JS('JSON.stringify')
external JSString? _jsJsonStringify(JSAny? value);

@JS('JSON.parse')
external JSAny? _jsJsonParse(JSString text);

@JS('window.localStorage.getItem')
external JSString? _jsLocalStorageGetItem(JSString key);

@JS('window.localStorage.setItem')
external void _jsLocalStorageSetItem(JSString key, JSString value);

@JS('window.localStorage.removeItem')
external void _jsLocalStorageRemoveItem(JSString key);

@JS('window.localStorage.clear')
external void _jsLocalStorageClear();

/// Retrieves a value from browser localStorage.
String? browserStorageGetItem(String key) {
  try {
    return _jsLocalStorageGetItem(key.toJS)?.toDart;
  } catch (err) {
    debugPrint('[BrowserStorage] getItem error: $err');
    return null;
  }
}

/// Stores a value in browser localStorage.
void browserStorageSetItem(String key, String value) {
  try {
    _jsLocalStorageSetItem(key.toJS, value.toJS);
  } catch (err) {
    debugPrint('[BrowserStorage] setItem error: $err');
  }
}

/// Removes a value from browser localStorage.
void browserStorageRemoveItem(String key) {
  try {
    _jsLocalStorageRemoveItem(key.toJS);
  } catch (err) {
    debugPrint('[BrowserStorage] removeItem error: $err');
  }
}

/// Clears browser localStorage.
void browserStorageClear() {
  try {
    _jsLocalStorageClear();
  } catch (err) {
    debugPrint('[BrowserStorage] clear error: $err');
  }
}

JSObject? _takeAudioPortJs() {
  try {
    final bridgeProp = globalContext.getProperty<JSAny?>('TonbandBridge'.toJS);
    if (bridgeProp != null && bridgeProp.isA<JSObject>()) {
      final bridgeObj = bridgeProp as JSObject;
      if (bridgeObj.hasProperty('takeStudioWorkerAudioPort'.toJS).toDart) {
        final rawPort = bridgeObj.callMethod<JSAny?>(
          'takeStudioWorkerAudioPort'.toJS,
        );
        if (rawPort != null && rawPort.isA<JSObject>()) {
          return rawPort as JSObject;
        }
      }
    }
  } on Object catch (err) {
    debugPrint('[BrowserStorage] takeStudioWorkerAudioPort error: $err');
  }
  return null;
}

/// Claims the AudioWorklet `MessagePort` from `window.TonbandBridge.takeStudioWorkerAudioPort()` if available (`M25.4`).
Object? takeStudioWorkerAudioPort() => _takeAudioPortJs();

/// Disables Flutter Web's default [ui_web.HashUrlStrategy] before binding
/// initialization so `#s=<hash>` deep-link session fragments in
/// `window.location.hash` are never overwritten by `MaterialApp` routing (`M25.5`).
void configureWebBrowserUrlStrategy() {
  try {
    ui_web.urlStrategy = null;
  } on Object catch (err) {
    debugPrint('[BrowserUrlStrategy] urlStrategy configuration note: $err');
  }
}

/// Ensures `window.location.hash` preserves [fragment] (e.g. `s=m25e2esess01`)
/// via `window.history.replaceState` without triggering navigation (`M25.5`).
void preserveBrowserUrlFragment(String fragment) {
  final trimmed = fragment.trim();
  if (trimmed.isEmpty) return;
  final normalizedHash = trimmed.startsWith('#') ? trimmed : '#$trimmed';
  try {
    final locAny = globalContext.getProperty<JSAny?>('location'.toJS);
    final histAny = globalContext.getProperty<JSAny?>('history'.toJS);
    if (locAny != null &&
        locAny.isA<JSObject>() &&
        histAny != null &&
        histAny.isA<JSObject>()) {
      final locObj = locAny as JSObject;
      final currentHash =
          locObj.getProperty<JSString?>('hash'.toJS)?.toDart ?? '';
      if (currentHash == normalizedHash) return;
      final pathname =
          locObj.getProperty<JSString?>('pathname'.toJS)?.toDart ?? '/';
      final search = locObj.getProperty<JSString?>('search'.toJS)?.toDart ?? '';
      final histObj = histAny as JSObject;
      histObj.callMethodVarArgs<JSAny?>('replaceState'.toJS, <JSAny?>[
        JSObject(),
        ''.toJS,
        '$pathname$search$normalizedHash'.toJS,
      ]);
    }
  } on Object catch (err) {
    debugPrint('[BrowserUrlStrategy] preserveBrowserUrlFragment error: $err');
  }
}

/// Removes `auth_token` / `token` query or fragment parameters from `window.location`
/// via `history.replaceState` once captured in memory so credentials never leak in
/// browser history, screenshots, or copied URLs (`P1-2`).
void stripAuthTokenFromBrowserUrl() {
  try {
    final locAny = globalContext.getProperty<JSAny?>('location'.toJS);
    final histAny = globalContext.getProperty<JSAny?>('history'.toJS);
    if (locAny == null ||
        !locAny.isA<JSObject>() ||
        histAny == null ||
        !histAny.isA<JSObject>()) {
      return;
    }
    final locObj = locAny as JSObject;
    final pathname =
        locObj.getProperty<JSString?>('pathname'.toJS)?.toDart ?? '/';
    final search = locObj.getProperty<JSString?>('search'.toJS)?.toDart ?? '';
    final hash = locObj.getProperty<JSString?>('hash'.toJS)?.toDart ?? '';
    String filterParams(String raw) => raw
        .split('&')
        .where((String p) {
          final eq = p.indexOf('=');
          final k = (eq >= 0 ? p.substring(0, eq) : p).trim().toLowerCase();
          return k.isNotEmpty && k != 'auth_token' && k != 'token';
        })
        .join('&');
    final nextSearch =
        search.startsWith('?')
            ? () {
              final cleaned = filterParams(search.substring(1));
              return cleaned.isEmpty ? '' : '?$cleaned';
            }()
            : search;
    final nextHash =
        hash.startsWith('#')
            ? () {
              final raw = hash.substring(1);
              final qIdx = raw.indexOf('?');
              if (qIdx >= 0) {
                final prefix = raw.substring(0, qIdx);
                final cleaned = filterParams(raw.substring(qIdx + 1));
                if (cleaned.isEmpty) return prefix.isEmpty ? '' : '#$prefix';
                return prefix.isEmpty ? '#$cleaned' : '#$prefix?$cleaned';
              }
              final cleaned = filterParams(raw);
              return cleaned.isEmpty ? '' : '#$cleaned';
            }()
            : hash;
    if (nextSearch == search && nextHash == hash) return;
    final histObj = histAny as JSObject;
    histObj.callMethodVarArgs<JSAny?>('replaceState'.toJS, <JSAny?>[
      JSObject(),
      ''.toJS,
      '$pathname$nextSearch$nextHash'.toJS,
    ]);
  } on Object catch (err) {
    debugPrint('[BrowserUrlStrategy] stripAuthTokenFromBrowserUrl error: $err');
  }
}

/// Removes `?embed=...` query parameters from `window.location` via
/// `history.replaceState` when the user clicks "Open in Tona" so reloading stays
/// in the full studio shell (`P1-embed`).
void stripEmbedParamFromBrowserUrl() {
  try {
    final locAny = globalContext.getProperty<JSAny?>('location'.toJS);
    final histAny = globalContext.getProperty<JSAny?>('history'.toJS);
    if (locAny == null ||
        !locAny.isA<JSObject>() ||
        histAny == null ||
        !histAny.isA<JSObject>()) {
      return;
    }
    final locObj = locAny as JSObject;
    final pathname =
        locObj.getProperty<JSString?>('pathname'.toJS)?.toDart ?? '/';
    final search = locObj.getProperty<JSString?>('search'.toJS)?.toDart ?? '';
    final hash = locObj.getProperty<JSString?>('hash'.toJS)?.toDart ?? '';
    if (!search.startsWith('?')) return;
    final cleaned = search
        .substring(1)
        .split('&')
        .where((String p) {
          final eq = p.indexOf('=');
          final k = (eq >= 0 ? p.substring(0, eq) : p).trim().toLowerCase();
          return k.isNotEmpty && k != 'embed';
        })
        .join('&');
    final nextSearch = cleaned.isEmpty ? '' : '?$cleaned';
    if (nextSearch == search) return;
    final histObj = histAny as JSObject;
    histObj.callMethodVarArgs<JSAny?>('replaceState'.toJS, <JSAny?>[
      JSObject(),
      ''.toJS,
      '$pathname$nextSearch$hash'.toJS,
    ]);
  } on Object catch (err) {
    debugPrint(
      '[BrowserUrlStrategy] stripEmbedParamFromBrowserUrl error: $err',
    );
  }
}

/// Updates the browser address bar to reflect [sessionHash] (or clears incoming `?s`/`?tona`
/// query params & hash when [sessionHash] is null/local) via `history.replaceState`.
void replaceBrowserUrlToSession(String? sessionHash) {
  try {
    final locAny = globalContext.getProperty<JSAny?>('location'.toJS);
    final histAny = globalContext.getProperty<JSAny?>('history'.toJS);
    if (locAny == null ||
        !locAny.isA<JSObject>() ||
        histAny == null ||
        !histAny.isA<JSObject>()) {
      return;
    }
    final locObj = locAny as JSObject;
    final pathname =
        locObj.getProperty<JSString?>('pathname'.toJS)?.toDart ?? '/';
    final search = locObj.getProperty<JSString?>('search'.toJS)?.toDart ?? '';
    final cleanedSearch =
        search.startsWith('?')
            ? () {
              final kept = search
                  .substring(1)
                  .split('&')
                  .where((String p) {
                    final eq = p.indexOf('=');
                    final k =
                        (eq >= 0 ? p.substring(0, eq) : p).trim().toLowerCase();
                    return k.isNotEmpty &&
                        k != 's' &&
                        k != 'session' &&
                        k != 'tona' &&
                        k != 'title';
                  })
                  .join('&');
              return kept.isEmpty ? '' : '?$kept';
            }()
            : search;
    final cleanHash = sessionHash?.trim() ?? '';
    final nextHash =
        cleanHash.isEmpty ||
                cleanHash == 'local' ||
                cleanHash == 'default_project'
            ? ''
            : '#s=${Uri.encodeQueryComponent(cleanHash)}';
    final histObj = histAny as JSObject;
    histObj.callMethodVarArgs<JSAny?>('replaceState'.toJS, <JSAny?>[
      JSObject(),
      ''.toJS,
      '$pathname$cleanedSearch$nextHash'.toJS,
    ]);
  } on Object catch (err) {
    debugPrint('[BrowserUrlStrategy] replaceBrowserUrlToSession error: $err');
  }
}

/// Subscribes to live browser `hashchange` and `popstate` navigations so pasting or
/// opening a `#s=...` / `#tona=...` URL in an open tab triggers song-load handling.
void Function() subscribeBrowserUrlChanges(void Function(Uri uri) onUrlChange) {
  try {
    final jsListener =
        ((JSAny? _) {
          final locAny = globalContext.getProperty<JSAny?>('location'.toJS);
          if (locAny == null || !locAny.isA<JSObject>()) return;
          final href =
              (locAny as JSObject)
                  .getProperty<JSString?>('href'.toJS)
                  ?.toDart ??
              '';
          final parsed = Uri.tryParse(href);
          if (parsed != null) {
            onUrlChange(parsed);
          }
        }).toJS;
    globalContext.callMethodVarArgs<JSAny?>('addEventListener'.toJS, <JSAny?>[
      'hashchange'.toJS,
      jsListener,
    ]);
    globalContext.callMethodVarArgs<JSAny?>('addEventListener'.toJS, <JSAny?>[
      'popstate'.toJS,
      jsListener,
    ]);
    return () {
      try {
        globalContext.callMethodVarArgs<JSAny?>(
          'removeEventListener'.toJS,
          <JSAny?>['hashchange'.toJS, jsListener],
        );
        globalContext.callMethodVarArgs<JSAny?>(
          'removeEventListener'.toJS,
          <JSAny?>['popstate'.toJS, jsListener],
        );
      } on Object catch (err) {
        debugPrint(
          '[BrowserUrlStrategy] removeEventListener cleanup warning: $err',
        );
      }
    };
  } on Object catch (err) {
    debugPrint('[BrowserUrlStrategy] subscribeBrowserUrlChanges error: $err');
    return () {};
  }
}

Future<Uint8List?> _runWebCompressionStream(
  Uint8List input, {
  required bool compress,
}) async {
  try {
    final ctorName = compress ? 'CompressionStream' : 'DecompressionStream';
    final ctor = globalContext.getProperty<JSAny?>(ctorName.toJS);
    final respCtor = globalContext.getProperty<JSAny?>('Response'.toJS);
    if (ctor == null ||
        !ctor.isA<JSFunction>() ||
        respCtor == null ||
        !respCtor.isA<JSFunction>()) {
      debugPrint('[EmbeddedTonaCodec] Browser lacks $ctorName/Response APIs');
      return null;
    }
    final stream = (ctor as JSFunction).callAsConstructor<JSObject>(
      'deflate-raw'.toJS,
    );
    final inputResp = (respCtor as JSFunction).callAsConstructor<JSObject>(
      input.toJS,
    );
    final body = inputResp.getProperty<JSAny?>('body'.toJS);
    if (body == null || !body.isA<JSObject>()) return null;
    final piped = (body as JSObject).callMethod<JSAny?>(
      'pipeThrough'.toJS,
      stream,
    );
    final outResp = (respCtor).callAsConstructor<JSObject>(piped);
    final abPromise = outResp.callMethod<JSPromise<JSArrayBuffer>>(
      'arrayBuffer'.toJS,
    );
    final ab = await abPromise.toDart;
    return ab.toDart.asUint8List();
  } on Object catch (err) {
    debugPrint(
      '[EmbeddedTonaCodec] ${compress ? 'compress' : 'decompress'} error: $err',
    );
    return null;
  }
}

/// Encodes `.tona` UTF-8 source into a URL-safe RFC 1951 raw-DEFLATE base64url token
/// for self-contained `#tona=<payload>` links that work without a server.
Future<String> encodeEmbeddedTonaPayload(String source) async {
  final rawBytes = Uint8List.fromList(utf8.encode(source));
  final compressed = await _runWebCompressionStream(rawBytes, compress: true);
  if (compressed == null) {
    throw StateError('Browser CompressionStream(deflate-raw) unavailable');
  }
  return base64Url.encode(compressed).replaceAll('=', '');
}

/// Decodes a `#tona=<payload>` RFC 1951 raw-DEFLATE base64url token back into UTF-8 `.tona` source.
Future<String?> decodeEmbeddedTonaPayload(String encoded) async {
  final clean = encoded.trim();
  if (clean.isEmpty) return null;
  try {
    final normalized = base64Url.normalize(clean);
    final compressed = Uint8List.fromList(base64Url.decode(normalized));
    final raw = await _runWebCompressionStream(compressed, compress: false);
    if (raw == null) return null;
    return utf8.decode(raw);
  } on Object catch (err) {
    debugPrint('[EmbeddedTonaCodec] Failed to decode #tona payload: $err');
    return null;
  }
}

const List<String> _kTransferableByteFields = <String>[
  'wav_bytes',
  'flac_bytes',
  'zip_bytes',
  'audio_bytes',
  'bundle_bytes',
  'midi_bytes',
  'als_bytes',
  'video_bytes',
  'rgba_bytes',
  'bmp_bytes',
];

const List<String> _kTransferableFloatFields = <String>['left', 'right'];

Map<String, Object?>? _tryDecodeTransferableBridgeResponse(JSAny rawData) {
  if (!rawData.isA<JSObject>()) return null;
  final outer = rawData as JSObject;
  final msgType = outer.getProperty<JSString?>('type'.toJS)?.toDart;
  if (msgType != 'bridge_response') return null;
  final innerAny = outer.getProperty<JSAny?>('response'.toJS);
  if (innerAny == null || !innerAny.isA<JSObject>()) return null;
  final inner = innerAny as JSObject;
  final extracted = <String, Object?>{};
  final stripped = JSObject();
  var foundBinary = false;
  for (final key in _kTransferableByteFields) {
    final val = inner.getProperty<JSAny?>(key.toJS);
    if (val != null && val.isA<JSUint8Array>()) {
      extracted[key] = (val as JSUint8Array).toDart;
      foundBinary = true;
    }
  }
  for (final key in _kTransferableFloatFields) {
    final val = inner.getProperty<JSAny?>(key.toJS);
    if (val != null && val.isA<JSFloat32Array>()) {
      extracted[key] = (val as JSFloat32Array).toDart;
      foundBinary = true;
    }
  }
  if (!foundBinary) return null;
  final jsKeys = (globalContext.getProperty<JSObject>(
    'Object'.toJS,
  )).callMethod<JSArray<JSString>>('keys'.toJS, inner);
  for (final jsKey in jsKeys.toDart) {
    final key = jsKey.toDart;
    if (extracted.containsKey(key)) continue;
    stripped.setProperty(jsKey, inner.getProperty<JSAny?>(jsKey));
  }
  final metaJson = _jsJsonStringify(stripped)?.toDart ?? '{}';
  final decodedMeta = jsonDecode(metaJson);
  final responseMap =
      decodedMeta is Map<String, Object?>
          ? Map<String, Object?>.from(decodedMeta)
          : <String, Object?>{};
  responseMap.addAll(extracted);
  return <String, Object?>{
    'type': 'bridge_response',
    'requestId': outer.getProperty<JSString?>('requestId'.toJS)?.toDart,
    'response': responseMap,
  };
}

const List<String> _kOutboundBinaryByteFields = <String>[
  'midi_bytes',
  'bundle_bytes',
  'zip_bytes',
  'als_bytes',
  'flac_bytes',
  'wav_bytes',
  'wavBytes',
  'byte_data',
  'bytes',
];

JSUint8Array _toTransferableJsUint8(Uint8List src, List<JSAny> transfers) {
  final ownedCopy = Uint8List.fromList(src);
  final jsArr = ownedCopy.toJS;
  final bufAny = jsArr.getProperty<JSAny?>('buffer'.toJS);
  if (bufAny != null) {
    transfers.add(bufAny);
  }
  return jsArr;
}

Map<String, Object?> _stripBinaryFieldsFromMap(
  Map<Object?, Object?> rawMap,
  Map<String, Uint8List> extracted,
) {
  final stripped = <String, Object?>{};
  for (final entry in rawMap.entries) {
    final key = entry.key?.toString() ?? '';
    final val = entry.value;
    if (val is Uint8List && _kOutboundBinaryByteFields.contains(key)) {
      extracted[key] = val;
    } else {
      stripped[key] = val;
    }
  }
  return stripped;
}

({JSObject payload, JSArray<JSAny> transfer})? _tryEncodeBinaryWorkerMessage(
  Object message,
) {
  if (message is! Map<Object?, Object?>) return null;
  final topBytes = <String, Uint8List>{};
  final reqBytes = <String, Uint8List>{};
  final evBytes = <String, Uint8List>{};
  final topStripped = _stripBinaryFieldsFromMap(message, topBytes);
  final rawReq = topStripped['request'];
  if (rawReq is Map<Object?, Object?>) {
    final reqStripped = _stripBinaryFieldsFromMap(rawReq, reqBytes);
    final rawEv = reqStripped['event'];
    if (rawEv is Map<Object?, Object?>) {
      reqStripped['event'] = _stripBinaryFieldsFromMap(rawEv, evBytes);
    }
    topStripped['request'] = reqStripped;
  }
  if (topBytes.isEmpty && reqBytes.isEmpty && evBytes.isEmpty) {
    return null;
  }
  final parsed = _jsJsonParse(jsonEncode(topStripped).toJS);
  if (parsed == null || !parsed.isA<JSObject>()) return null;
  final rootObj = parsed as JSObject;
  final transfers = <JSAny>[];
  for (final entry in topBytes.entries) {
    rootObj.setProperty(
      entry.key.toJS,
      _toTransferableJsUint8(entry.value, transfers),
    );
  }
  if (reqBytes.isNotEmpty || evBytes.isNotEmpty) {
    final reqAny = rootObj.getProperty<JSAny?>('request'.toJS);
    if (reqAny != null && reqAny.isA<JSObject>()) {
      final reqObj = reqAny as JSObject;
      for (final entry in reqBytes.entries) {
        reqObj.setProperty(
          entry.key.toJS,
          _toTransferableJsUint8(entry.value, transfers),
        );
      }
      if (evBytes.isNotEmpty) {
        final evAny = reqObj.getProperty<JSAny?>('event'.toJS);
        if (evAny != null && evAny.isA<JSObject>()) {
          final evObj = evAny as JSObject;
          for (final entry in evBytes.entries) {
            evObj.setProperty(
              entry.key.toJS,
              _toTransferableJsUint8(entry.value, transfers),
            );
          }
        }
      }
    }
  }
  return (payload: rootObj, transfer: transfers.toJS);
}

/// Physical browser Web Worker transport backed by `dart:js_interop`.
class BrowserWebWorkerTransport implements WebWorkerTransport {
  BrowserWebWorkerTransport({this.workerScript = 'tona_studio_worker.js'}) {
    _initWorker();
  }

  final String workerScript;
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();
  WebWorkerJS? _worker;
  bool _terminated = false;

  void _initWorker() {
    try {
      final worker = WebWorkerJS(workerScript.toJS);
      _worker = worker;
      worker.onmessage =
          ((WebWorkerMessageEventJS event) {
            if (_terminated) return;
            final rawData = event.data;
            if (rawData == null) return;
            if (rawData.isA<JSString>()) {
              _controller.add((rawData as JSString).toDart);
            } else {
              final binaryMsg = _tryDecodeTransferableBridgeResponse(rawData);
              if (binaryMsg != null) {
                _controller.add(binaryMsg);
                return;
              }
              final jsonStr = _jsJsonStringify(rawData)?.toDart;
              if (jsonStr != null) {
                _controller.add(jsonStr);
              }
            }
          }).toJS;
      worker.onerror =
          ((JSObject event) {
            debugPrint('[BrowserWebWorkerTransport] Worker onerror: $event');
          }).toJS;
    } catch (err) {
      debugPrint(
        '[BrowserWebWorkerTransport] Failed to start Web Worker: $err',
      );
    }
  }

  @override
  Stream<Object?> get onMessage => _controller.stream;

  void postInitWithAudioPort(Map<String, Object?> initMessage, Object port) {
    final worker = _worker;
    if (_terminated || worker == null) return;
    try {
      final jsPayload = _jsJsonParse(jsonEncode(initMessage).toJS);
      final jsPort = port as JSAny;
      if (jsPayload != null &&
          jsPayload.isA<JSObject>() &&
          jsPort.isA<JSObject>()) {
        final jsObj = jsPayload as JSObject;
        jsObj.setProperty('audioPort'.toJS, jsPort);
        worker.postMessage(jsObj, <JSAny>[jsPort].toJS);
        return;
      }
      postMessage(initMessage);
    } catch (err) {
      debugPrint(
        '[BrowserWebWorkerTransport] postInitWithAudioPort failed: $err',
      );
      postMessage(initMessage);
    }
  }

  @override
  void postMessage(Object message) {
    final worker = _worker;
    if (_terminated || worker == null) return;
    try {
      final binaryEncoded = _tryEncodeBinaryWorkerMessage(message);
      if (binaryEncoded != null) {
        worker.postMessage(binaryEncoded.payload, binaryEncoded.transfer);
        return;
      }
      final jsonStr = message is String ? message : jsonEncode(message);
      final jsPayload = _jsJsonParse(jsonStr.toJS) ?? jsonStr.toJS;
      if (message is Map &&
          message['type'] == 'init' &&
          jsPayload.isA<JSObject>()) {
        final claimedPort = _takeAudioPortJs();
        if (claimedPort != null) {
          final jsObj = jsPayload as JSObject;
          jsObj.setProperty('audioPort'.toJS, claimedPort);
          worker.postMessage(jsObj, <JSAny>[claimedPort].toJS);
          return;
        }
      }
      worker.postMessage(jsPayload);
    } catch (err) {
      debugPrint('[BrowserWebWorkerTransport] postMessage failed: $err');
    }
  }

  @override
  void terminate() {
    _terminated = true;
    _worker?.terminate();
    _worker = null;
    _controller.close();
  }
}
