import 'dart:typed_data';

/// Headless / non-web stub for browser file downloads.
String? triggerWebDownload(String filename, List<int> bytes, String mimeType) =>
    null;

/// Headless / non-web stub for registering the browser E2E download hook.
void registerWebDownloadBridgeHook() {}

/// Headless / non-web stub for browser `<input type="file">` file picking.
Future<(String, Uint8List)?> pickWebFile(String accept) async => null;

/// Headless / non-web stub for browser `fetch()` GET requests.
Future<String?> fetchWebUrlText(String url, {String? authToken}) async => null;

/// Headless / non-web stub for browser muxed audio+video export.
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
}) {
  throw UnsupportedError(
    'Browser video muxer is only available on Web targets',
  );
}
