import 'package:flutter/foundation.dart' show VoidCallback, ValueChanged;

import 'web_os_file_drop.dart';

final class _NoopOsFileDropSubscription implements OsFileDropSubscription {
  const _NoopOsFileDropSubscription();

  @override
  void cancel() {}
}

/// Non-web stub for platform OS drag-and-drop registration.
OsFileDropSubscription registerPlatformOsFileDropListeners({
  required ValueChanged<OsFileDragHoverEvent> onDragOver,
  required VoidCallback onDragLeave,
  required ValueChanged<OsFileDropEvent> onDrop,
}) {
  return const _NoopOsFileDropSubscription();
}

/// Non-web stub for multi-stem audio file picking.
Future<List<OsDroppedAudioFile>> pickMultiplePlatformOsAudioFiles() async =>
    const <OsDroppedAudioFile>[];
