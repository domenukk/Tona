import 'dart:convert';
import 'dart:ffi' as ffi;
import 'dart:io';
import 'dart:isolate';

import 'package:ffi/ffi.dart';
import 'package:flutter/foundation.dart';

import '../constants/app_constants.dart';
import '../protocol/studio_protocol.g.dart';
import 'native_push_port_executor.dart';
import 'tona_native_executor_stub.dart';

export 'native_push_port_executor.dart';
export 'tona_native_executor_stub.dart' show TonaNativeExecutor;

typedef _TonaStudioCreateNative =
    ffi.Pointer<ffi.Void> Function(
      ffi.Double sampleRate,
      ffi.Pointer<Utf8> storageDir,
    );
typedef _TonaStudioCreateDart =
    ffi.Pointer<ffi.Void> Function(
      double sampleRate,
      ffi.Pointer<Utf8> storageDir,
    );

typedef _TonaStudioDestroyNative =
    ffi.Void Function(ffi.Pointer<ffi.Void> instance);
typedef _TonaStudioDestroyDart = void Function(ffi.Pointer<ffi.Void> instance);

typedef _TonaStudioExecuteCommandNative =
    ffi.Pointer<Utf8> Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<Utf8> commandJson,
    );
typedef _TonaStudioExecuteCommandDart =
    ffi.Pointer<Utf8> Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<Utf8> commandJson,
    );

typedef _TonaStudioFreeStringNative = ffi.Void Function(ffi.Pointer<Utf8> str);
typedef _TonaStudioFreeStringDart = void Function(ffi.Pointer<Utf8> str);

/// Native C-ABI implementation of TonaNativeExecutor for Desktop & Mobile platforms.
class IoNativeExecutor implements TonaNativeExecutor {
  IoNativeExecutor._({
    required ffi.Pointer<ffi.Void> handle,
    required this.libraryPath,
    required this.sampleRate,
    required this.storageDirPath,
    required _TonaStudioDestroyDart destroyFn,
    required _TonaStudioExecuteCommandDart execFn,
    required _TonaStudioFreeStringDart freeStringFn,
    NativePushPortExecutor? pushPortExecutor,
  }) : _handle = handle,
       _destroyFn = destroyFn,
       _execFn = execFn,
       _freeStringFn = freeStringFn,
       _pushPortExecutor = pushPortExecutor;

  ffi.Pointer<ffi.Void>? _handle;
  final String libraryPath;
  final double sampleRate;
  @override
  final String storageDirPath;
  final _TonaStudioDestroyDart _destroyFn;
  final _TonaStudioExecuteCommandDart _execFn;
  final _TonaStudioFreeStringDart _freeStringFn;
  final NativePushPortExecutor? _pushPortExecutor;
  bool _disposed = false;

  @override
  bool get isAvailable =>
      !_disposed && _handle != null && _handle != ffi.nullptr;

  /// Active push-port executor providing 60 Hz telemetry and async ServerEnvelope streams.
  NativePushPortExecutor? get pushPort => _pushPortExecutor;

  /// Stream of server envelopes received asynchronously over the native push port.
  @override
  Stream<ServerEnvelope> get serverEvents =>
      _pushPortExecutor?.serverEvents ?? const Stream<ServerEnvelope>.empty();

  /// Posts a command or intent non-blockingly over the native push port.
  @override
  bool postCommand(Object? command) =>
      _pushPortExecutor?.postCommand(command) ?? false;

  /// Dispatches a strongly-typed `ClientEnvelope` non-blockingly over the native push port.
  bool postClientEnvelope(ClientEnvelope envelope) =>
      _pushPortExecutor?.postClientEnvelope(envelope) ?? false;

  /// Dispatches a strongly-typed `StudioIntent` non-blockingly over the native push port.
  @override
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) => _pushPortExecutor?.postIntent(intent, clientSeq: clientSeq) ?? false;

  static final ffi.Pointer<Utf8> _cachedStepTelemetry512Ptr =
      '{"cmd":"step_audio_and_capture_telemetry","frames":512}'.toNativeUtf8();
  static final ffi.Pointer<Utf8> _cachedStepTelemetry256Ptr =
      '{"cmd":"step_audio_and_capture_telemetry","frames":256}'.toNativeUtf8();
  static final Converter<List<int>, Object?> _utf8JsonDecoder = utf8.decoder
      .fuse(json.decoder);

  static int _utf8ByteLength(ffi.Pointer<ffi.Uint8> codeUnits) {
    var len = 0;
    while (codeUnits[len] != 0) {
      len++;
    }
    return len;
  }

  static const Set<String> _kLiveAuditionKinds = <String>{
    'audition_note',
    'play_note',
    'audition_drum',
    'play_drum',
    'note_off',
    'audition_sample_slice',
    'play_sample_slice',
    'preview_sample',
    'preview_instrument',
    'set_node_parameter',
    'set_param',
  };

  static const Set<String> _kProjectTransitionCmds = <String>{
    'create_project',
    'switch_project',
    'open_saved_project',
    'save_project_as',
    'delete_project',
    'import_tona_file',
  };

  void _forwardLiveAuditionOrProjectSyncIfNeeded(
    Map<String, dynamic> request,
    Map<String, dynamic> response,
  ) {
    final push = _pushPortExecutor;
    if (push == null) return;
    final cmd = (request['cmd'] as String? ?? '').trim();
    if (_kLiveAuditionKinds.contains(cmd)) {
      push.postCommand(request);
      return;
    }
    if (cmd == 'dispatch_studio_event' && request['event'] is Map) {
      final ev = request['event'] as Map<Object?, Object?>;
      final evKind = (ev['event_kind']?.toString() ?? '').trim();
      if (_kLiveAuditionKinds.contains(evKind)) {
        push.postCommand(request);
        return;
      }
    }
    if (_kProjectTransitionCmds.contains(cmd) &&
        response['status'] != 'error' &&
        storageDirPath.trim().isNotEmpty) {
      final activeProjId = response['active_project_id']?.toString().trim();
      final openPath =
          (activeProjId != null && activeProjId.isNotEmpty)
              ? '$storageDirPath${Platform.pathSeparator}$activeProjId.tona'
              : storageDirPath;
      push.postClientEnvelope(
        ClientEnvelope(
          clientSeq: const ClientSeq(0),
          baseRev: const Rev(0),
          command: StudioCommandOpenProject(path: openPath),
        ),
      );
    }
  }

  Map<String, dynamic> _invokeRawFfiJson(
    ffi.Pointer<ffi.Void> h,
    Map<String, dynamic> request,
  ) {
    final ffi.Pointer<Utf8> reqPtr;
    final bool mustFreeReq;
    if (request.length == 2 &&
        request['cmd'] == 'step_audio_and_capture_telemetry' &&
        request['frames'] == 512) {
      reqPtr = _cachedStepTelemetry512Ptr;
      mustFreeReq = false;
    } else if (request.length == 2 &&
        request['cmd'] == 'step_audio_and_capture_telemetry' &&
        request['frames'] == 256) {
      reqPtr = _cachedStepTelemetry256Ptr;
      mustFreeReq = false;
    } else {
      reqPtr = jsonEncode(request).toNativeUtf8();
      mustFreeReq = true;
    }

    final respPtr = _execFn(h, reqPtr);
    if (mustFreeReq) {
      malloc.free(reqPtr);
    }

    if (respPtr == ffi.nullptr) {
      return <String, dynamic>{
        'status': 'error',
        'message':
            'Null pointer returned by Rust tona_studio_execute_command_json',
      };
    }

    try {
      final codeUnits = respPtr.cast<ffi.Uint8>();
      final len = _utf8ByteLength(codeUnits);
      final bytes = codeUnits.asTypedList(len);
      final decoded = _utf8JsonDecoder.convert(bytes);
      if (decoded is Map<String, dynamic>) {
        _forwardLiveAuditionOrProjectSyncIfNeeded(request, decoded);
        return decoded;
      } else if (decoded is Map) {
        final typed = Map<String, dynamic>.from(decoded);
        _forwardLiveAuditionOrProjectSyncIfNeeded(request, typed);
        return typed;
      }
      return <String, dynamic>{
        'status': 'error',
        'message': 'Invalid JSON response from Rust FFI: $decoded',
      };
    } catch (err) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'Failed to parse JSON response from Rust FFI: $err',
      };
    } finally {
      _freeStringFn(respPtr);
    }
  }

  Map<String, dynamic> _executeVideoExportWithDesktopParity(
    ffi.Pointer<ffi.Void> h,
    Map<String, dynamic> request,
  ) {
    final rawFmt =
        (request['format']?.toString() ?? 'mp4').trim().toLowerCase();
    final isWebm = rawFmt == 'webm';
    final isGif = rawFmt == 'gif';
    final codeText =
        (request['code'] as String?) ?? (request['source'] as String?) ?? '';
    final requestedSr = ((request['sample_rate'] as num?)?.toInt() ??
            sampleRate.round())
        .clamp(8000, 192000);
    final rawMode =
        (request['mode'] as String?) ?? (request['normalize'] as String?);
    final needsMasteredAudioPass =
        isWebm ||
        request['track_id'] != null ||
        request['workspace_files'] != null ||
        (!isGif &&
            (request['sample_rate'] != null ||
                (rawMode != null && rawMode != 'off')));

    Uint8List? renderedWavBytes;
    double? resolvedTempoDuration;
    if (needsMasteredAudioPass) {
      final rawEv = request['event'];
      final audioEv = <String, Object?>{
        if (rawEv is Map)
          for (final MapEntry<Object?, Object?> e in rawEv.entries)
            if (e.key != null) e.key.toString(): e.value,
        if (rawMode != null) 'normalize': rawMode,
        if (request['workspace_files'] != null)
          'workspace_files': request['workspace_files'],
      };
      final audioReq = <String, dynamic>{
        'cmd': 'render_offline_audio',
        if (codeText.isNotEmpty) 'code': codeText,
        if (request['duration_seconds'] != null)
          'duration_seconds': request['duration_seconds'],
        if (request['start_beat'] != null) 'start_beat': request['start_beat'],
        if (request['end_beat'] != null) 'end_beat': request['end_beat'],
        if (request['section_name'] != null)
          'section_name': request['section_name'],
        if (request['track_id'] != null) 'track_id': request['track_id'],
        'sample_rate': requestedSr,
        'bit_depth': 24,
        if (rawMode != null) 'mode': rawMode,
        if (audioEv.isNotEmpty) 'event': audioEv,
      };
      final audioResp = _invokeRawFfiJson(h, audioReq);
      if (audioResp['status'] == 'offline_audio_rendered') {
        resolvedTempoDuration =
            (audioResp['duration_seconds'] as num?)?.toDouble();
        if (isWebm) {
          renderedWavBytes = _extractNativeBinaryBytes(audioResp['wav_bytes']);
        }
      }
    }

    final videoReq = Map<String, dynamic>.from(request);
    final rawWsFiles = request['workspace_files'];
    if (rawWsFiles is Map &&
        (codeText.contains('use ') || codeText.contains('import '))) {
      for (final MapEntry<Object?, Object?> entry in rawWsFiles.entries) {
        final key = entry.key?.toString() ?? '';
        final val = entry.value?.toString() ?? '';
        final isTonaTrack = key.endsWith('.tona');
        final isLegacyVsTrack = key.endsWith('.vs');
        if (!key.startsWith('tracks/') ||
            (!isTonaTrack && !isLegacyVsTrack) ||
            val.isEmpty) {
          continue;
        }
        final extLen = isTonaTrack ? '.tona'.length : '.vs'.length;
        final tid = key.substring('tracks/'.length, key.length - extLen);
        _invokeRawFfiJson(h, <String, Object?>{
          'cmd': 'dispatch_studio_event',
          'event': <String, Object?>{
            'event_kind': 'spawn_track_file',
            'file_path': key,
            'track_id': tid,
            'track_name': tid,
            'color_hex': '#38BDF8',
            'initial_source': val,
          },
        });
      }
    }
    videoReq['format'] = isGif ? 'gif' : 'mp4';
    if (resolvedTempoDuration != null && resolvedTempoDuration > 0.0) {
      videoReq['duration_seconds'] = resolvedTempoDuration;
      videoReq.remove('end_beat');
      final rawEv = videoReq['event'];
      if (rawEv is Map) {
        final evCopy = Map<String, Object?>.from(rawEv);
        evCopy['duration_seconds'] = resolvedTempoDuration;
        evCopy.remove('end_beat');
        videoReq['event'] = evCopy;
      }
    }
    final videoResp = _invokeRawFfiJson(h, videoReq);
    if (videoResp['status'] != 'video_exported') {
      return videoResp;
    }
    if (!isWebm) {
      return <String, dynamic>{
        ...videoResp,
        if (!isGif) 'sample_rate': requestedSr,
        if (!isGif && rawMode != null) 'normalize': rawMode,
      };
    }

    final mp4Bytes = _extractNativeBinaryBytes(videoResp['video_bytes']);
    final webmBytes = _transmuxMp4AndWavToWebmSync(
      mp4Bytes: mp4Bytes,
      wavBytes: renderedWavBytes,
      sampleRate: requestedSr,
    );
    if (webmBytes == null || webmBytes.isEmpty) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'Native desktop WebM video muxing failed via ffmpeg',
      };
    }
    return <String, dynamic>{
      ...videoResp,
      'video_bytes': webmBytes,
      'format': 'webm',
      'mime_type': 'video/webm',
      'sample_rate': requestedSr,
      if (rawMode != null) 'normalize': rawMode,
    };
  }

  @override
  Map<String, dynamic> executeCommandSync(Map<String, dynamic> request) {
    final h = _handle;
    if (!isAvailable || h == null) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'Native FFI handle is not bound',
      };
    }
    if (request['cmd'] == 'export_video') {
      return _executeVideoExportWithDesktopParity(h, request);
    }
    if (request['cmd'] == 'set_missing_policy') {
      _pushPortExecutor?.postCommand(request);
    }
    return _invokeRawFfiJson(h, request);
  }

  @override
  Future<Map<String, dynamic>> executeCommandAsync(
    Map<String, dynamic> request,
  ) {
    if (!isAvailable) {
      return Future<Map<String, dynamic>>.value(<String, dynamic>{
        'status': 'error',
        'message': 'Native FFI handle is not bound',
      });
    }
    final libPath = libraryPath;
    final sr = sampleRate;
    final srcStorageDir = storageDirPath;
    final reqJson = jsonEncode(request);
    final seedCode =
        request['code'] is String
            ? request['code'] as String
            : (request['source'] is String ? request['source'] as String : '');
    return Isolate.run<Map<String, dynamic>>(
      () => _executeNativeCommandInBackgroundIsolate(
        libraryPath: libPath,
        sampleRate: sr,
        sourceStorageDirPath: srcStorageDir,
        requestJson: reqJson,
        seedCode: seedCode,
      ),
    );
  }

  @override
  void dispose() {
    if (_disposed) {
      return;
    }
    _disposed = true;
    _pushPortExecutor?.dispose();
    final h = _handle;
    _handle = null;
    if (h != null && h != ffi.nullptr) {
      _destroyFn(h);
    }
  }
}

Uint8List _extractNativeBinaryBytes(Object? raw) {
  if (raw is Uint8List) return raw;
  if (raw is List<int>) return Uint8List.fromList(raw);
  if (raw is List<Object?>) {
    return Uint8List.fromList(<int>[
      for (final Object? item in raw)
        if (item is num) item.toInt() & 0xFF,
    ]);
  }
  return Uint8List(0);
}

Uint8List? _transmuxMp4AndWavToWebmSync({
  required Uint8List mp4Bytes,
  required Uint8List? wavBytes,
  required int sampleRate,
}) {
  if (mp4Bytes.isEmpty) return null;
  final tmpDir = Directory.systemTemp.createTempSync('vibe_webm_mux_');
  try {
    final sep = Platform.pathSeparator;
    final mp4Path = '${tmpDir.path}${sep}video.mp4';
    final webmPath = '${tmpDir.path}${sep}output.webm';
    File(mp4Path).writeAsBytesSync(mp4Bytes, flush: true);
    final hasWav = wavBytes != null && wavBytes.length > 44;
    final wavPath = '${tmpDir.path}${sep}audio.wav';
    if (hasWav) {
      File(wavPath).writeAsBytesSync(wavBytes, flush: true);
    }
    final args = <String>[
      '-y',
      '-v',
      'error',
      '-i',
      mp4Path,
      if (hasWav) ...<String>['-i', wavPath],
      '-map',
      '0:v:0',
      if (hasWav) ...<String>['-map', '1:a:0'],
      '-c:v',
      'libvpx-vp9',
      '-deadline',
      'realtime',
      '-cpu-used',
      '8',
      '-row-mt',
      '1',
      '-pix_fmt',
      'yuv420p',
      if (hasWav) ...<String>[
        '-c:a',
        'libopus',
        '-b:a',
        '192k',
        '-ar',
        '${sampleRate == 48000 || sampleRate == 24000 ? sampleRate : 48000}',
        '-shortest',
      ],
      webmPath,
    ];
    final res = Process.runSync('ffmpeg', args);
    if (res.exitCode != 0) {
      debugPrint('[IoNativeExecutor] ffmpeg WebM mux error: ${res.stderr}');
      return null;
    }
    final out = File(webmPath);
    if (!out.existsSync()) return null;
    return out.readAsBytesSync();
  } on Object catch (err) {
    debugPrint('[IoNativeExecutor] WebM mux exception: $err');
    return null;
  } finally {
    try {
      if (tmpDir.existsSync()) {
        tmpDir.deleteSync(recursive: true);
      }
    } on Object catch (cleanupErr) {
      debugPrint('[IoNativeExecutor] WebM temp cleanup note: $cleanupErr');
    }
  }
}

void _copyTonaMetadataIfPresent(String sourceDirPath, Directory destDir) {
  if (sourceDirPath.trim().isEmpty) return;
  try {
    final sep = Platform.pathSeparator;
    final srcTona = Directory('$sourceDirPath$sep.tona');
    final srcLegacy = Directory('$sourceDirPath$sep.vibe');
    final srcMeta = srcTona.existsSync() ? srcTona : srcLegacy;
    if (!srcMeta.existsSync()) return;
    final dstTona = Directory('${destDir.path}$sep.tona')
      ..createSync(recursive: true);
    for (final String name in const <String>[
      'jj_repo.json',
      'bookmarks.json',
    ]) {
      final f = File('${srcMeta.path}$sep$name');
      if (f.existsSync()) {
        f.copySync('${dstTona.path}$sep$name');
      }
    }
  } on Object catch (err) {
    debugPrint('[IoNativeExecutor] Metadata staging note: $err');
  }
}

Map<String, dynamic> _executeNativeCommandInBackgroundIsolate({
  required String libraryPath,
  required double sampleRate,
  required String sourceStorageDirPath,
  required String requestJson,
  required String seedCode,
}) {
  final tempDir = Directory.systemTemp.createTempSync('tona_coproducer_iso_');
  try {
    _copyTonaMetadataIfPresent(sourceStorageDirPath, tempDir);
    final dylib = ffi.DynamicLibrary.open(libraryPath);
    final createFn = dylib
        .lookupFunction<_TonaStudioCreateNative, _TonaStudioCreateDart>(
          'tona_studio_create',
        );
    final destroyFn = dylib
        .lookupFunction<_TonaStudioDestroyNative, _TonaStudioDestroyDart>(
          'tona_studio_destroy',
        );
    final execFn = dylib.lookupFunction<
      _TonaStudioExecuteCommandNative,
      _TonaStudioExecuteCommandDart
    >('tona_studio_execute_command_json');
    final freeStringFn = dylib
        .lookupFunction<_TonaStudioFreeStringNative, _TonaStudioFreeStringDart>(
          'tona_studio_free_string',
        );

    final storagePtr = tempDir.absolute.path.toNativeUtf8();
    final handle = createFn(sampleRate, storagePtr);
    malloc.free(storagePtr);
    if (handle == ffi.nullptr) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'Failed to create isolated TonaNativeStudioInstance',
      };
    }

    try {
      if (seedCode.trim().isNotEmpty) {
        final loadPtr =
            jsonEncode(<String, Object?>{
              'cmd': 'load_script',
              'code': seedCode,
              'quantized': false,
            }).toNativeUtf8();
        final loadRespPtr = execFn(handle, loadPtr);
        malloc.free(loadPtr);
        if (loadRespPtr != ffi.nullptr) {
          freeStringFn(loadRespPtr);
        }
      }

      final reqPtr = requestJson.toNativeUtf8();
      final respPtr = execFn(handle, reqPtr);
      malloc.free(reqPtr);
      if (respPtr == ffi.nullptr) {
        return <String, dynamic>{
          'status': 'error',
          'message':
              'Null pointer returned by Rust tona_studio_execute_command_json',
        };
      }
      try {
        final decoded = jsonDecode(respPtr.toDartString());
        if (decoded is Map<String, dynamic>) {
          return decoded;
        } else if (decoded is Map) {
          return Map<String, dynamic>.from(decoded);
        }
        return <String, dynamic>{
          'status': 'error',
          'message': 'Invalid JSON response from Rust FFI: $decoded',
        };
      } finally {
        freeStringFn(respPtr);
      }
    } finally {
      destroyFn(handle);
    }
  } on Object catch (err) {
    return <String, dynamic>{
      'status': 'error',
      'message': 'Background native FFI execution error: $err',
    };
  } finally {
    try {
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
    } on Object catch (cleanupErr) {
      debugPrint('[IoNativeExecutor] Temp dir cleanup note: $cleanupErr');
    }
  }
}

/// Resolves the persistent disk directory for the default studio project.
String resolveDefaultPersistentStorageDir() {
  try {
    final home =
        Platform.environment['HOME'] ??
        Platform.environment['USERPROFILE'] ??
        Directory.systemTemp.path;
    final subDir =
        Platform.environment['FLUTTER_TEST'] == 'true'
            ? 'test_pid_$pid'
            : 'default';
    final sep = Platform.pathSeparator;
    final path = '$home$sep.tona_studio_projects$sep$subDir';
    final dir = Directory(path);
    if (!dir.existsSync()) {
      dir.createSync(recursive: true);
    }
    return dir.absolute.path;
  } catch (e) {
    debugPrint('[resolveDefaultPersistentStorageDir] systemTemp fallback: $e');
    return Directory.systemTemp.path;
  }
}

/// Returns candidate native library search paths matching the current host OS.
List<String> _platformDesktopLibrarySearchPaths() {
  final String expectedExt =
      Platform.isWindows
          ? '.dll'
          : Platform.isMacOS
          ? '.dylib'
          : '.so';
  return <String>[
    for (final String rel in AppConstants.desktopLibrarySearchPaths)
      if (rel.endsWith(expectedExt)) rel,
  ];
}

/// Factory function instantiating the real C-ABI FFI executor on IO platforms.
TonaNativeExecutor createNativeExecutor({
  required double sampleRate,
  String? storageDirPath,
  String? explicitLibraryPath,
}) {
  final resolvedStorageDir =
      (storageDirPath != null && storageDirPath.trim().isNotEmpty)
          ? storageDirPath.trim()
          : resolveDefaultPersistentStorageDir();

  final bool enablePushPort =
      (explicitLibraryPath != null &&
          explicitLibraryPath.contains('tona_studio_native')) ||
      (explicitLibraryPath == null &&
          Platform.environment['FLUTTER_TEST'] != 'true');
  final pushPortExecutor =
      enablePushPort
          ? createNativePushPortExecutor(
            explicitLibraryPath: explicitLibraryPath,
          )
          : null;
  if (pushPortExecutor != null && resolvedStorageDir.isNotEmpty) {
    pushPortExecutor.postClientEnvelope(
      ClientEnvelope(
        clientSeq: const ClientSeq(0),
        baseRev: const Rev(0),
        command: StudioCommandOpenProject(path: resolvedStorageDir),
      ),
    );
  }

  final bundleLibName =
      Platform.isMacOS
          ? 'libtonalang.dylib'
          : Platform.isWindows
          ? 'tonalang.dll'
          : 'libtonalang.so';
  final bundleCandidates = <String>[];
  try {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final sep = Platform.pathSeparator;
    bundleCandidates.add('$exeDir${sep}lib$sep$bundleLibName');
    bundleCandidates.add('$exeDir$sep$bundleLibName');
    if (Platform.isMacOS) {
      bundleCandidates.add('$exeDir/../Frameworks/$bundleLibName');
    }
  } on Object catch (err) {
    debugPrint('[TonaRustBridge] Bundle path probe skipped: $err');
  }
  final workspaceFiles =
      kDebugMode
          ? (<File>[
            for (final String rel in _platformDesktopLibrarySearchPaths())
              if (File(rel).existsSync()) File(rel),
          ]..sort(
            (File a, File b) =>
                b.lastModifiedSync().compareTo(a.lastModifiedSync()),
          ))
          : const <File>[];
  final searchFiles = <File>[
    for (final String rel in bundleCandidates)
      if (File(rel).existsSync()) File(rel),
    ...workspaceFiles,
  ];
  final candidatePaths =
      (explicitLibraryPath != null && explicitLibraryPath.isNotEmpty)
          ? <String>[explicitLibraryPath]
          : <String>[
            if (Platform.environment['TONALANG_LIB_PATH'] != null)
              Platform.environment['TONALANG_LIB_PATH']!,
            if (Platform.isAndroid) 'libtonalang.so',
            for (final File f in searchFiles) f.path,
          ];

  for (final candidate in candidatePaths) {
    final isBareSoname = Platform.isAndroid && !candidate.contains('/');
    final String absLibPath;
    if (isBareSoname) {
      absLibPath = candidate;
    } else {
      final file = File(candidate);
      if (!file.existsSync()) {
        continue;
      }
      absLibPath = file.absolute.path;
    }
    try {
      final dylib = ffi.DynamicLibrary.open(absLibPath);
      final createFn = dylib
          .lookupFunction<_TonaStudioCreateNative, _TonaStudioCreateDart>(
            'tona_studio_create',
          );
      final destroyFn = dylib
          .lookupFunction<_TonaStudioDestroyNative, _TonaStudioDestroyDart>(
            'tona_studio_destroy',
          );
      final execFn = dylib.lookupFunction<
        _TonaStudioExecuteCommandNative,
        _TonaStudioExecuteCommandDart
      >('tona_studio_execute_command_json');
      final freeStringFn = dylib.lookupFunction<
        _TonaStudioFreeStringNative,
        _TonaStudioFreeStringDart
      >('tona_studio_free_string');

      final storagePtr = resolvedStorageDir.toNativeUtf8();
      final handle = createFn(sampleRate, storagePtr);
      malloc.free(storagePtr);

      if (handle != ffi.nullptr) {
        return IoNativeExecutor._(
          handle: handle,
          libraryPath: absLibPath,
          sampleRate: sampleRate,
          storageDirPath: resolvedStorageDir,
          destroyFn: destroyFn,
          execFn: execFn,
          freeStringFn: freeStringFn,
          pushPortExecutor: pushPortExecutor,
        );
      }
    } on Object catch (err) {
      debugPrint('[TonaRustBridge] Failed to open $candidate: $err');
    }
  }

  return StubNativeExecutor(storageDirPath: resolvedStorageDir);
}
