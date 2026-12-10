import 'package:flutter/foundation.dart' show VoidCallback, ValueChanged;

import '../../features/preferences/studio_export_file_saver.dart';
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

/// Opens the native multi-file OS picker on Android, iOS, macOS, Linux, and Windows.
Future<List<OsDroppedAudioFile>> pickMultiplePlatformOsAudioFiles() async {
  final picked = await StudioExportFileSaver.pickMultipleFilesWithMetadata(
    accept: kOsAudioFileAcceptFilter,
  );
  return picked
      .map((file) => OsDroppedAudioFile(fileName: file.name, bytes: file.bytes))
      .toList(growable: false);
}
