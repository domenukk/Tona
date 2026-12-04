import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart'
    show VoidCallback, ValueChanged, debugPrint;

import '../protocol/studio_protocol.g.dart';
import 'web_os_file_drop.dart';

@JS('window.addEventListener')
external void _windowAddEventListener(JSString type, JSFunction listener);

@JS('window.removeEventListener')
external void _windowRemoveEventListener(JSString type, JSFunction listener);

@JS('document.createElement')
external JSObject _createElement(JSString tag);

@JS('document.body.appendChild')
external JSAny? _bodyAppendChild(JSObject child);

@JS('document.body.removeChild')
external JSAny? _bodyRemoveChild(JSObject child);

extension type _JsDragEvent(JSObject _) implements JSObject {
  external void preventDefault();
  external double get clientX;
  external double get clientY;
  external _JsDataTransfer? get dataTransfer;
  external JSAny? get relatedTarget;
}

extension type _JsDataTransfer(JSObject _) implements JSObject {
  external set dropEffect(JSString value);
  external JSAny? get types;
  external _JsFileList? get files;
  external _JsDataTransferItemList? get items;
}

extension type _JsDataTransferItemList(JSObject _) implements JSObject {
  external int get length;
  external _JsDataTransferItem? operator [](int index);
}

extension type _JsDataTransferItem(JSObject _) implements JSObject {
  external JSString get kind;
  external _JsFile? getAsFile();
}

extension type _JsFileList(JSObject _) implements JSObject {
  external int get length;
  external _JsFile? item(int index);
  external _JsFile? operator [](int index);
}

extension type _JsFile(JSObject _) implements JSObject {
  external JSString get name;
  external JSString get type;
  external JSPromise<JSArrayBuffer> arrayBuffer();
}

extension type _JsMultiFileInput(JSObject _) implements JSObject {
  external set type(JSString value);
  external set accept(JSString value);
  external set multiple(bool value);
  external set onchange(JSFunction? callback);
  external set oncancel(JSFunction? callback);
  external _JsFileList? get files;
  external void click();
}

const String _kFileItemKind = 'file';
const String _kDomEventDragOver = 'dragover';
const String _kDomEventDragLeave = 'dragleave';
const String _kDomEventDrop = 'drop';
const String _kDropEffectCopy = 'copy';
const String _kDomTagInput = 'input';

const Set<String> _kHtml5FileTransferTypes = <String>{
  'Files',
  'application/x-moz-file',
};

int _countDataTransferFileItems(_JsDataTransfer dt) {
  final items = dt.items;
  if (items != null && items.length > 0) {
    int count = 0;
    for (int i = 0; i < items.length; i++) {
      final entry = items[i];
      if (entry != null && entry.kind.toDart == _kFileItemKind) {
        count += 1;
      }
    }
    return count;
  }
  return 0;
}

bool _dataTransferHasFiles(_JsDataTransfer dt) {
  final rawTypes = dt.types;
  if (rawTypes != null && rawTypes.isA<JSArray>()) {
    try {
      final dartTypes = (rawTypes as JSArray<JSString>).toDart;
      for (int i = 0; i < dartTypes.length; i++) {
        if (_kHtml5FileTransferTypes.contains(dartTypes[i].toDart)) {
          return true;
        }
      }
      return false;
    } on Object catch (err) {
      debugPrint('[web_os_file_drop] DataTransfer.types inspect note: $err');
    }
  }
  return (dt.files?.length ?? 0) > 0 || _countDataTransferFileItems(dt) > 0;
}

List<_JsFile> _extractJsFilesFromDataTransfer(_JsDataTransfer dt) {
  final extracted = <_JsFile>[];
  final fileList = dt.files;
  if (fileList != null && fileList.length > 0) {
    for (int i = 0; i < fileList.length; i++) {
      final file = fileList[i] ?? fileList.item(i);
      if (file != null) {
        extracted.add(file);
      }
    }
    if (extracted.isNotEmpty) return extracted;
  }
  final itemList = dt.items;
  if (itemList != null && itemList.length > 0) {
    for (int i = 0; i < itemList.length; i++) {
      final entry = itemList[i];
      if (entry != null && entry.kind.toDart == _kFileItemKind) {
        final file = entry.getAsFile();
        if (file != null) {
          extracted.add(file);
        }
      }
    }
  }
  return extracted;
}

Future<List<OsDroppedAudioFile>> _readSupportedJsFiles(
  List<_JsFile> rawFiles, {
  required bool allowMidi,
}) async {
  if (rawFiles.isEmpty) {
    return const <OsDroppedAudioFile>[];
  }
  final out = <OsDroppedAudioFile>[];
  for (int i = 0; i < rawFiles.length; i++) {
    final file = rawFiles[i];
    final name = file.name.toDart;
    final supported =
        allowMidi
            ? isSupportedOsDropFileName(name)
            : isSupportedOsAudioFileName(name);
    if (!supported) continue;
    try {
      final ab = await file.arrayBuffer().toDart;
      final bytes = ab.toDart.asUint8List();
      if (bytes.isEmpty) continue;
      final mime = file.type.toDart;
      final fallbackMime = StudioFileExtensions.defaultMimeForFileName(name);
      out.add(
        OsDroppedAudioFile(
          fileName: name,
          bytes: bytes,
          mimeType: mime.isNotEmpty ? mime : fallbackMime,
        ),
      );
    } on Object catch (err) {
      debugPrint(
        '[web_os_file_drop] Failed reading dropped file "$name": $err',
      );
    }
  }
  return out;
}

Future<List<OsDroppedAudioFile>> _readSupportedFilesFromList(
  _JsFileList? list,
) async {
  if (list == null || list.length == 0) {
    return const <OsDroppedAudioFile>[];
  }
  final rawFiles = <_JsFile>[];
  for (int i = 0; i < list.length; i++) {
    final file = list[i] ?? list.item(i);
    if (file != null) {
      rawFiles.add(file);
    }
  }
  return _readSupportedJsFiles(rawFiles, allowMidi: false);
}

final class _WebOsFileDropSubscription implements OsFileDropSubscription {
  _WebOsFileDropSubscription({
    required this.dragOverFn,
    required this.dragLeaveFn,
    required this.dropFn,
  });

  final JSFunction dragOverFn;
  final JSFunction dragLeaveFn;
  final JSFunction dropFn;
  bool _cancelled = false;

  @override
  void cancel() {
    if (_cancelled) return;
    _cancelled = true;
    _windowRemoveEventListener(_kDomEventDragOver.toJS, dragOverFn);
    _windowRemoveEventListener(_kDomEventDragLeave.toJS, dragLeaveFn);
    _windowRemoveEventListener(_kDomEventDrop.toJS, dropFn);
  }
}

/// Attaches HTML5 window `dragover`, `dragleave`, and `drop` listeners using `dart:js_interop`.
OsFileDropSubscription registerPlatformOsFileDropListeners({
  required ValueChanged<OsFileDragHoverEvent> onDragOver,
  required VoidCallback onDragLeave,
  required ValueChanged<OsFileDropEvent> onDrop,
}) {
  final dragOverFn =
      ((JSObject rawEvent) {
        final ev = _JsDragEvent(rawEvent);
        final dt = ev.dataTransfer;
        if (dt == null || !_dataTransferHasFiles(dt)) return;
        ev.preventDefault();
        dt.dropEffect = _kDropEffectCopy.toJS;
        final fileItemsLen = _countDataTransferFileItems(dt);
        final filesLen = dt.files?.length ?? 0;
        final count =
            fileItemsLen > 0 ? fileItemsLen : (filesLen > 0 ? filesLen : 1);
        onDragOver(
          OsFileDragHoverEvent(
            clientX: ev.clientX,
            clientY: ev.clientY,
            fileCount: count,
          ),
        );
      }).toJS;

  final dragLeaveFn =
      ((JSObject rawEvent) {
        final ev = _JsDragEvent(rawEvent);
        if (ev.relatedTarget == null) {
          onDragLeave();
        }
      }).toJS;

  final dropFn =
      ((JSObject rawEvent) {
        final ev = _JsDragEvent(rawEvent);
        final dt = ev.dataTransfer;
        if (dt == null || !_dataTransferHasFiles(dt)) {
          return;
        }
        final droppedJsFiles = _extractJsFilesFromDataTransfer(dt);
        if (droppedJsFiles.isEmpty) {
          onDragLeave();
          return;
        }
        // Only suppress default browser navigation when actual file items are dropped,
        // preserving plain-text / HTML drag-and-drop into code editors and text inputs.
        ev.preventDefault();
        final cx = ev.clientX;
        final cy = ev.clientY;
        unawaited(
          _readSupportedJsFiles(droppedJsFiles, allowMidi: true)
              .then((List<OsDroppedAudioFile> files) {
                if (files.isNotEmpty) {
                  onDrop(
                    OsFileDropEvent(clientX: cx, clientY: cy, files: files),
                  );
                } else {
                  onDragLeave();
                }
              })
              .catchError((Object err) {
                debugPrint('[web_os_file_drop] Drop read failed: $err');
                onDragLeave();
              }),
        );
      }).toJS;

  _windowAddEventListener(_kDomEventDragOver.toJS, dragOverFn);
  _windowAddEventListener(_kDomEventDragLeave.toJS, dragLeaveFn);
  _windowAddEventListener(_kDomEventDrop.toJS, dropFn);

  return _WebOsFileDropSubscription(
    dragOverFn: dragOverFn,
    dragLeaveFn: dragLeaveFn,
    dropFn: dropFn,
  );
}

const String _kDomEventFocus = 'focus';
const Duration _kMultiFilePickerCancelDelay = Duration(milliseconds: 350);

/// Opens a browser `<input type="file" multiple>` dialog and returns all selected audio files.
Future<List<OsDroppedAudioFile>> pickMultiplePlatformOsAudioFiles() {
  final completer = Completer<List<OsDroppedAudioFile>>();
  _JsMultiFileInput? input;
  JSFunction? focusListener;
  Timer? focusFallbackTimer;
  var didAttachToDom = false;

  void cleanup() {
    focusFallbackTimer?.cancel();
    focusFallbackTimer = null;
    if (focusListener != null) {
      try {
        _windowRemoveEventListener(_kDomEventFocus.toJS, focusListener!);
      } on Object catch (err) {
        debugPrint(
          '[web_os_file_drop] removeEventListener(focus) warning: $err',
        );
      }
      focusListener = null;
    }
    if (didAttachToDom && input != null) {
      didAttachToDom = false;
      try {
        _bodyRemoveChild(input);
      } on Object catch (err) {
        debugPrint('[web_os_file_drop] removeChild warning: $err');
      }
    }
  }

  void finish(List<OsDroppedAudioFile> files) {
    cleanup();
    if (!completer.isCompleted) {
      completer.complete(files);
    }
  }

  try {
    final el = _JsMultiFileInput(_createElement(_kDomTagInput.toJS));
    input = el;
    el.type = _kFileItemKind.toJS;
    el.accept = kOsAudioFileAcceptFilter.toJS;
    el.multiple = true;
    final styleProp = el.getProperty<JSAny?>('style'.toJS);
    if (styleProp != null && styleProp.isA<JSObject>()) {
      (styleProp as JSObject).setProperty('display'.toJS, 'none'.toJS);
    }
    _bodyAppendChild(el);
    didAttachToDom = true;
    el.oncancel =
        (() {
          finish(const <OsDroppedAudioFile>[]);
        }).toJS;
    focusListener =
        (() {
          if (completer.isCompleted) return;
          focusFallbackTimer?.cancel();
          focusFallbackTimer = Timer(_kMultiFilePickerCancelDelay, () {
            if (completer.isCompleted) return;
            final list = el.files;
            if (list == null || list.length == 0) {
              finish(const <OsDroppedAudioFile>[]);
            }
          });
        }).toJS;
    _windowAddEventListener(_kDomEventFocus.toJS, focusListener!);
    el.onchange =
        (() {
          focusFallbackTimer?.cancel();
          final fileList = el.files;
          unawaited(
            _readSupportedFilesFromList(fileList).then(finish).catchError((
              Object err,
            ) {
              debugPrint('[web_os_file_drop] Multi-file pick failed: $err');
              finish(const <OsDroppedAudioFile>[]);
            }),
          );
        }).toJS;
    el.click();
  } on Object catch (err) {
    debugPrint('[web_os_file_drop] Failed opening multi-file picker: $err');
    finish(const <OsDroppedAudioFile>[]);
  }
  return completer.future;
}
