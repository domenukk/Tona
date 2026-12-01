import 'dart:typed_data';

import 'package:flutter/foundation.dart' show VoidCallback, ValueChanged;

import 'web_os_file_drop_stub.dart'
    if (dart.library.js_interop) 'web_os_file_drop_web.dart'
    as impl;

/// Supported audio file extensions for OS drag-and-drop and multi-stem import.
const Set<String> kSupportedOsAudioExtensions = <String>{
  'wav',
  'mp3',
  'flac',
  'ogg',
  'aac',
  'm4a',
  'aiff',
  'aif',
};

/// Supported MIDI file extensions for OS drag-and-drop import.
const Set<String> kSupportedOsMidiExtensions = <String>{'mid', 'midi'};

/// Supported project bundle file extensions for OS drag-and-drop import (`.tona`, `.als`).
const Set<String> kSupportedOsProjectBundleExtensions = <String>{
  'tona',
  'vibe',
  'als',
};

/// Accept filter string for `<input type="file" multiple>` multi-stem audio pickers.
const String kOsAudioFileAcceptFilter =
    'audio/*,.wav,.mp3,.flac,.ogg,.aac,.m4a,.aiff,.aif';

String _extractLowercaseFileExtension(String fileName) {
  final trimmed = fileName.trim();
  final dot = trimmed.lastIndexOf('.');
  if (dot < 0 || dot >= trimmed.length - 1) return '';
  return trimmed.substring(dot + 1).toLowerCase();
}

/// Returns `true` when [fileName] ends with a supported audio file extension.
bool isSupportedOsAudioFileName(String fileName) => kSupportedOsAudioExtensions
    .contains(_extractLowercaseFileExtension(fileName));

/// Returns `true` when [fileName] ends with a Standard MIDI File extension (`.mid` / `.midi`).
bool isSupportedOsMidiFileName(String fileName) => kSupportedOsMidiExtensions
    .contains(_extractLowercaseFileExtension(fileName));

/// Returns `true` when [fileName] ends with a `.tona` (or legacy `.vibe`) project bundle extension.
bool isSupportedOsTonaBundleFileName(String fileName) {
  final ext = _extractLowercaseFileExtension(fileName);
  return ext == 'tona' || ext == 'vibe';
}

/// Returns `true` when [fileName] ends with an Ableton Live Set `.als` extension.
bool isSupportedOsAbletonAlsFileName(String fileName) =>
    _extractLowercaseFileExtension(fileName) == 'als';

/// Returns `true` when [fileName] ends with a supported project bundle extension (`.tona` / `.als`).
bool isSupportedOsProjectBundleFileName(String fileName) =>
    kSupportedOsProjectBundleExtensions.contains(
      _extractLowercaseFileExtension(fileName),
    );

/// Returns `true` when [fileName] is a supported OS drag-and-drop audio, MIDI, or project bundle asset.
bool isSupportedOsDropFileName(String fileName) =>
    isSupportedOsAudioFileName(fileName) ||
    isSupportedOsMidiFileName(fileName) ||
    isSupportedOsProjectBundleFileName(fileName);

/// One OS audio file delivered via HTML5 drag-and-drop or multi-file picker.
final class OsDroppedAudioFile {
  const OsDroppedAudioFile({
    required this.fileName,
    required this.bytes,
    this.mimeType = 'audio/wav',
  });

  final String fileName;
  final Uint8List bytes;
  final String mimeType;
}

/// Pointer coordinates and file count emitted during an OS audio file `dragover`.
final class OsFileDragHoverEvent {
  const OsFileDragHoverEvent({
    required this.clientX,
    required this.clientY,
    required this.fileCount,
  });

  final double clientX;
  final double clientY;
  final int fileCount;
}

/// Pointer coordinates and decoded file payloads emitted on OS audio file `drop`.
final class OsFileDropEvent {
  const OsFileDropEvent({
    required this.clientX,
    required this.clientY,
    required this.files,
  });

  final double clientX;
  final double clientY;
  final List<OsDroppedAudioFile> files;
}

/// Subscription handle returned by [registerOsFileDropListeners].
abstract interface class OsFileDropSubscription {
  void cancel();
}

final class _RegisteredOsDropListener {
  const _RegisteredOsDropListener({
    required this.onDragOver,
    required this.onDragLeave,
    required this.onDrop,
  });

  final ValueChanged<OsFileDragHoverEvent> onDragOver;
  final VoidCallback onDragLeave;
  final ValueChanged<OsFileDropEvent> onDrop;
}

final List<_RegisteredOsDropListener> _activeDropListeners =
    <_RegisteredOsDropListener>[];

/// Optional override for multi-stem audio file picker in widget/integration tests.
Future<List<OsDroppedAudioFile>> Function()?
pickMultipleOsAudioFilesOverrideForTesting;

final class _CompositeOsDropSubscription implements OsFileDropSubscription {
  _CompositeOsDropSubscription(this._listener, this._platformSub);

  final _RegisteredOsDropListener _listener;
  final OsFileDropSubscription _platformSub;
  bool _cancelled = false;

  @override
  void cancel() {
    if (_cancelled) return;
    _cancelled = true;
    _activeDropListeners.remove(_listener);
    _platformSub.cancel();
  }
}

/// Registers OS-level HTML5 `dragover` / `dragleave` / `drop` listeners on Web
/// (and programmatic test dispatch listeners on all platforms).
OsFileDropSubscription registerOsFileDropListeners({
  required ValueChanged<OsFileDragHoverEvent> onDragOver,
  required VoidCallback onDragLeave,
  required ValueChanged<OsFileDropEvent> onDrop,
}) {
  final entry = _RegisteredOsDropListener(
    onDragOver: onDragOver,
    onDragLeave: onDragLeave,
    onDrop: onDrop,
  );
  _activeDropListeners.add(entry);
  final platformSub = impl.registerPlatformOsFileDropListeners(
    onDragOver: onDragOver,
    onDragLeave: onDragLeave,
    onDrop: onDrop,
  );
  return _CompositeOsDropSubscription(entry, platformSub);
}

/// Opens a multi-stem (`input.multiple = true`) OS audio file picker.
Future<List<OsDroppedAudioFile>> pickMultipleOsAudioFiles() async {
  final override = pickMultipleOsAudioFilesOverrideForTesting;
  if (override != null) {
    return override();
  }
  return impl.pickMultiplePlatformOsAudioFiles();
}

/// Dispatches an OS file `dragover` event into mounted drop listeners (for widget/E2E tests).
void dispatchOsFileDragOverForTesting(OsFileDragHoverEvent event) {
  for (final listener in List<_RegisteredOsDropListener>.of(
    _activeDropListeners,
  )) {
    listener.onDragOver(event);
  }
}

/// Dispatches an OS file `dragleave` event into mounted drop listeners (for widget/E2E tests).
void dispatchOsFileDragLeaveForTesting() {
  for (final listener in List<_RegisteredOsDropListener>.of(
    _activeDropListeners,
  )) {
    listener.onDragLeave();
  }
}

/// Dispatches an OS file `drop` event into mounted drop listeners (for widget/E2E tests).
void dispatchOsFileDropForTesting(OsFileDropEvent event) {
  for (final listener in List<_RegisteredOsDropListener>.of(
    _activeDropListeners,
  )) {
    listener.onDrop(event);
  }
}
