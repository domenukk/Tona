import 'dart:async' show unawaited;
import 'dart:convert' show utf8;
import 'dart:io' as io show Directory, File, HttpClient, Platform;

import 'package:flutter/foundation.dart';

import '../../core/constants/app_constants.dart';

import 'studio_export_file_saver_stub.dart'
    if (dart.library.js_interop) 'studio_export_file_saver_web.dart'
    as web_download;

/// Picked file payload returned from browser/phone `<input type="file">` or native disk picker.
class PickedStudioFile {
  const PickedStudioFile({required this.name, required this.bytes});

  final String name;
  final Uint8List bytes;
}

/// Playable muxed audio+video artifact produced by `web_video_muxer.ts` (`M39.9`).
class MuxedWebVideoArtifact {
  const MuxedWebVideoArtifact({
    required this.bytes,
    required this.extension,
    required this.mimeType,
  });

  final Uint8List bytes;
  final String extension;
  final String mimeType;
}

/// Handles browser `<a download>` file downloads, `<input type="file">` browser/phone file picking,
/// and local disk saves on desktop/mobile.
class StudioExportFileSaver {
  static void Function(String filename, List<int> bytes, String mimeType)?
  onFileSavedForTesting;
  static String? Function(String filename, Uint8List bytes, String mimeType)?
  webDownloadOverrideForTesting;
  static Future<PickedStudioFile?> Function(String accept)?
  filePickerOverrideForTesting;
  static Future<MuxedWebVideoArtifact> Function({
    required int width,
    required int height,
    required double fps,
    required double durationSeconds,
    required Float32List audioLeft,
    required Float32List audioRight,
    required int sampleRate,
    required String preset,
    required String preferredFormat,
  })?
  muxedVideoOverrideForTesting;
  static Map<String, Object?>? lastMuxedVideoOptionsForTesting;
  static String? lastWebDownloadObjectUrl;
  static final List<Map<String, Object?>> exportHistoryForTesting =
      <Map<String, Object?>>[];

  static void clearHistoryForTesting() {
    exportHistoryForTesting.clear();
    filePickerOverrideForTesting = null;
    webDownloadOverrideForTesting = null;
    muxedVideoOverrideForTesting = null;
    lastMuxedVideoOptionsForTesting = null;
    lastWebDownloadObjectUrl = null;
  }

  static const String _forbiddenFilenameChars = '\\/:*?"<>|';

  /// Sanitizes a user session/track name into a cross-platform safe export filename stem.
  static String sanitizeExportFileStem(
    String raw, {
    String fallback = 'project',
  }) {
    final buf = StringBuffer();
    var lastWasUnderscore = false;
    for (final rune in raw.trim().runes) {
      final isControl = rune <= 0x1F || rune == 0x7F;
      final ch = String.fromCharCode(rune);
      final isForbidden =
          isControl ||
          _forbiddenFilenameChars.contains(ch) ||
          ch.trim().isEmpty;
      if (isForbidden) {
        if (!lastWasUnderscore && buf.isNotEmpty) {
          buf.write('_');
          lastWasUnderscore = true;
        }
      } else {
        buf.write(ch.toLowerCase());
        lastWasUnderscore = false;
      }
    }
    var cleaned = buf.toString();
    while (cleaned.startsWith('.') || cleaned.startsWith('_')) {
      cleaned = cleaned.substring(1);
    }
    while (cleaned.endsWith('.') || cleaned.endsWith('_')) {
      cleaned = cleaned.substring(0, cleaned.length - 1);
    }
    return cleaned.isEmpty ? fallback : cleaned;
  }

  /// Muxes rendered stereo PCM + live Tona shader frames via `web_video_muxer.ts` (`M39.9`, `M40.4`).
  static Future<MuxedWebVideoArtifact> exportMuxedWebVideo({
    required int width,
    required int height,
    required double fps,
    required double durationSeconds,
    required Float32List audioLeft,
    required Float32List audioRight,
    required int sampleRate,
    String? preset,
    String preferredFormat = 'webm',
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
    final normalizedPreset =
        (preset != null && preset.trim().isNotEmpty) ? preset.trim() : null;
    lastMuxedVideoOptionsForTesting = <String, Object?>{
      'width': width,
      'height': height,
      'fps': fps,
      'durationSeconds': durationSeconds,
      'sampleRate': sampleRate,
      'audioFrames': audioLeft.length,
      'preset': normalizedPreset,
      'preferredFormat': preferredFormat,
      if (startBeat != null) 'startBeat': startBeat,
      if (bpm != null) 'bpm': bpm,
      if (sourceCode != null) 'sourceCode': sourceCode,
      if (shaderSource != null) 'shaderSource': shaderSource,
      if (compiledGlslEs300 != null) 'compiledGlslEs300': compiledGlslEs300,
      if (shaderParams != null) 'shaderParams': shaderParams,
      if (bloom != null) 'bloom': bloom,
      if (strobe != null) 'strobe': strobe,
      if (sceneIndex != null) 'sceneIndex': sceneIndex,
    };
    final override = muxedVideoOverrideForTesting;
    if (override != null) {
      return override(
        width: width,
        height: height,
        fps: fps,
        durationSeconds: durationSeconds,
        audioLeft: audioLeft,
        audioRight: audioRight,
        sampleRate: sampleRate,
        preset: normalizedPreset ?? '',
        preferredFormat: preferredFormat,
      );
    }
    final (bytes, ext, mime) = await web_download.exportMuxedWebVideo(
      width: width,
      height: height,
      fps: fps,
      durationSeconds: durationSeconds,
      audioLeft: audioLeft,
      audioRight: audioRight,
      sampleRate: sampleRate,
      preset: normalizedPreset,
      preferredFormat: preferredFormat,
      startBeat: startBeat,
      bpm: bpm,
      sourceCode: sourceCode,
      shaderSource: shaderSource,
      compiledGlslEs300: compiledGlslEs300,
      shaderParams: shaderParams,
      bloom: bloom,
      strobe: strobe,
      sceneIndex: sceneIndex,
    );
    return MuxedWebVideoArtifact(bytes: bytes, extension: ext, mimeType: mime);
  }

  static void ensureWebDownloadHookRegistered() {
    if (kIsWeb) {
      web_download.registerWebDownloadBridgeHook();
    }
  }

  static String? triggerWebBlobDownload(
    String filename,
    List<int> bytes, {
    String mimeType = 'application/octet-stream',
  }) {
    final payload = bytes is Uint8List ? bytes : Uint8List.fromList(bytes);
    final url =
        webDownloadOverrideForTesting != null
            ? webDownloadOverrideForTesting!(filename, payload, mimeType)
            : web_download.triggerWebDownload(filename, payload, mimeType);
    lastWebDownloadObjectUrl = url;
    return url;
  }

  static void saveExportedBytes(
    String filename,
    List<int> bytes, {
    String mimeType = 'application/octet-stream',
    String? desktopStorageDir,
  }) {
    unawaited(
      saveOrDownload(
        filename: filename,
        bytes: bytes,
        mimeType: mimeType,
        desktopStorageDir: desktopStorageDir,
      ),
    );
  }

  static Future<String?> saveOrDownload({
    required String filename,
    required List<int> bytes,
    String mimeType = 'application/octet-stream',
    String? desktopStorageDir,
  }) async {
    final bool useWebBlobPath = kIsWeb || webDownloadOverrideForTesting != null;
    final String? blobUrl =
        useWebBlobPath
            ? triggerWebBlobDownload(filename, bytes, mimeType: mimeType)
            : null;
    exportHistoryForTesting.add(<String, Object?>{
      'filename': filename,
      'bytes': bytes,
      'mimeType': mimeType,
      if (blobUrl != null) 'objectUrl': blobUrl,
      'timestamp': DateTime.now().millisecondsSinceEpoch,
    });
    if (onFileSavedForTesting != null) {
      onFileSavedForTesting!(filename, bytes, mimeType);
    }
    if (useWebBlobPath) {
      return (blobUrl != null && blobUrl.isNotEmpty) ? filename : null;
    } else {
      return _saveNativeDesktop(filename, bytes, desktopStorageDir);
    }
  }

  /// Opens the browser/phone file manager (`<input type="file">`) on Web, or checks test override
  /// and candidate native paths on desktop/mobile IO.
  static Future<PickedStudioFile?> pickFileWithMetadata({
    required String accept,
    List<String> candidateDesktopPaths = const <String>[],
  }) async {
    if (filePickerOverrideForTesting != null) {
      return filePickerOverrideForTesting!(accept);
    }
    if (kIsWeb) {
      final picked = await web_download.pickWebFile(accept);
      if (picked == null) return null;
      return PickedStudioFile(name: picked.$1, bytes: picked.$2);
    }
    try {
      for (final p in candidateDesktopPaths) {
        final f = io.File(p);
        if (f.existsSync()) {
          final bytes = await f.readAsBytes();
          final name =
              f.uri.pathSegments.isNotEmpty ? f.uri.pathSegments.last : p;
          return PickedStudioFile(name: name, bytes: bytes);
        }
      }
    } catch (e) {
      debugPrint('[StudioExportFileSaver] Native pickFile error: $e');
    }
    return null;
  }

  static Future<Uint8List?> pickFileBytes({
    required String accept,
    List<String> candidateDesktopPaths = const <String>[],
  }) async {
    final picked = await pickFileWithMetadata(
      accept: accept,
      candidateDesktopPaths: candidateDesktopPaths,
    );
    return picked?.bytes;
  }

  static Future<String?> fetchWebText(String url, {String? authToken}) async {
    if (kIsWeb) {
      return web_download.fetchWebUrlText(url, authToken: authToken);
    }
    final uri = Uri.tryParse(url);
    if (uri == null || !uri.hasScheme || uri.host.isEmpty) {
      return web_download.fetchWebUrlText(url, authToken: authToken);
    }
    final client =
        io.HttpClient()..connectionTimeout = const Duration(milliseconds: 1500);
    try {
      final req = await client.getUrl(uri);
      final cleanToken = authToken?.trim() ?? '';
      if (cleanToken.isNotEmpty) {
        req.headers.set(
          AppConstants.headerAuthorization,
          '${AppConstants.headerBearerPrefix}$cleanToken',
        );
      }
      final resp = await req.close().timeout(
        const Duration(milliseconds: 1500),
      );
      if (resp.statusCode != 200) return null;
      return await resp.transform(utf8.decoder).join();
    } on Object catch (err) {
      debugPrint(
        '[StudioExportFileSaver] IO fetchWebText failed for "$url": $err',
      );
      return null;
    } finally {
      client.close(force: true);
    }
  }

  static String? _saveNativeDesktop(
    String filename,
    List<int> bytes,
    String? desktopStorageDir,
  ) {
    try {
      final dirPath =
          desktopStorageDir != null && desktopStorageDir.isNotEmpty
              ? desktopStorageDir
              : (io.Platform.environment['HOME'] != null
                  ? '${io.Platform.environment['HOME']}/Downloads'
                  : io.Directory.systemTemp.path);
      final dir = io.Directory(dirPath);
      if (!dir.existsSync()) {
        dir.createSync(recursive: true);
      }
      final file = io.File('$dirPath/$filename');
      file.writeAsBytesSync(bytes);
      return file.path;
    } catch (e) {
      debugPrint('[StudioExportFileSaver] Native save error: $e');
      return null;
    }
  }
}
