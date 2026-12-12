import 'dart:io' as io;
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show TargetPlatform;
import 'package:flutter/services.dart'
    show MissingPluginException, PlatformException;
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/web_os_file_drop.dart';
import 'package:tona/src/features/preferences/studio_export_file_saver.dart';

final class _FakePlatformFile extends PlatformFile {
  _FakePlatformFile({required this.name, required Uint8List bytes})
    : _bytes = bytes;

  @override
  final String name;

  final Uint8List _bytes;

  @override
  Uri get uri => Uri.dataFromBytes(_bytes);

  @override
  Never get xFile => throw UnimplementedError('Not used in test');

  @override
  int? lengthSync() => _bytes.length;

  @override
  Future<int?> length() async => _bytes.length;

  @override
  Future<Uint8List> readAsBytes() async => _bytes;

  @override
  Stream<Uint8List> readAsByteStream() => Stream<Uint8List>.value(_bytes);
}

final class _FakeFilePickerPlatform extends FilePickerPlatform {
  _FakeFilePickerPlatform({
    this.singleResult,
    this.multiResult = const <PlatformFile>[],
    this.saveResult,
    this.throwMissingPlugin = false,
    this.platformError,
  });

  final PlatformFile? singleResult;
  final List<PlatformFile> multiResult;
  final Uri? saveResult;
  final bool throwMissingPlugin;
  final PlatformException? platformError;

  FileType? lastType;
  List<String>? lastAllowedExtensions;
  String? lastSavedFileName;
  Uint8List? lastSavedBytes;
  String? lastSavedMimeType;
  int singleCalls = 0;
  int multiCalls = 0;
  int saveCalls = 0;

  @override
  Future<PlatformFile?> pickFile({
    String? dialogTitle,
    String? initialDirectory,
    FileType type = FileType.any,
    List<String>? allowedExtensions,
    void Function(FilePickerStatus)? onFileLoading,
    int compressionQuality = 0,
    AndroidOptions androidOptions = const AndroidOptions(),
    DarwinOptions darwinOptions = const DarwinOptions(),
    WindowsOptions windowsOptions = const WindowsOptions(),
    LinuxOptions linuxOptions = const LinuxOptions(),
    WebOptions webOptions = const WebOptions(),
  }) async {
    singleCalls++;
    lastType = type;
    lastAllowedExtensions = allowedExtensions;
    if (throwMissingPlugin) {
      throw MissingPluginException('No implementation found');
    }
    if (platformError != null) {
      throw platformError!;
    }
    return singleResult;
  }

  @override
  Future<List<PlatformFile>> pickFiles({
    String? dialogTitle,
    String? initialDirectory,
    FileType type = FileType.any,
    List<String>? allowedExtensions,
    void Function(FilePickerStatus)? onFileLoading,
    int compressionQuality = 0,
    AndroidOptions androidOptions = const AndroidOptions(),
    DarwinOptions darwinOptions = const DarwinOptions(),
    WindowsOptions windowsOptions = const WindowsOptions(),
    LinuxOptions linuxOptions = const LinuxOptions(),
    WebOptions webOptions = const WebOptions(),
  }) async {
    multiCalls++;
    lastType = type;
    lastAllowedExtensions = allowedExtensions;
    if (throwMissingPlugin) {
      throw MissingPluginException('No implementation found');
    }
    if (platformError != null) {
      throw platformError!;
    }
    return multiResult;
  }

  @override
  Future<Uri?> saveFile({
    required String fileName,
    required Uint8List bytes,
    String mimeType = 'application/octet-stream',
    String? dialogTitle,
    String? initialDirectory,
    FileType type = FileType.any,
    List<String>? allowedExtensions,
    void Function(FilePickerStatus)? onFileSaving,
    DarwinOptions darwinOptions = const DarwinOptions(),
    WindowsOptions windowsOptions = const WindowsOptions(),
    LinuxOptions linuxOptions = const LinuxOptions(),
    WebOptions webOptions = const WebOptions(),
  }) async {
    saveCalls++;
    lastSavedFileName = fileName;
    lastSavedBytes = bytes;
    lastSavedMimeType = mimeType;
    if (throwMissingPlugin) {
      throw MissingPluginException('No implementation found');
    }
    if (platformError != null) {
      throw platformError!;
    }
    return saveResult;
  }
}

void main() {
  late FilePickerPlatform originalInstance;

  setUp(() {
    originalInstance = FilePickerPlatform.instance;
    StudioExportFileSaver.clearHistoryForTesting();
    pickMultipleOsAudioFilesOverrideForTesting = null;
  });

  tearDown(() {
    FilePickerPlatform.instance = originalInstance;
    StudioExportFileSaver.clearHistoryForTesting();
    pickMultipleOsAudioFilesOverrideForTesting = null;
  });

  group('StudioExportFileSaver.resolveNativeFilePickerFilter', () {
    test('maps custom extensions cleanly on desktop', () {
      final nam = StudioExportFileSaver.resolveNativeFilePickerFilter(
        '.nam,application/json',
        platform: TargetPlatform.linux,
      );
      expect(nam.type, FileType.custom);
      expect(nam.allowedExtensions, <String>['nam']);

      final audio = StudioExportFileSaver.resolveNativeFilePickerFilter(
        'audio/*,.wav,.flac,.mp3,.ogg,.aiff,.m4a',
        platform: TargetPlatform.macOS,
      );
      expect(audio.type, FileType.custom);
      expect(audio.allowedExtensions, <String>[
        'wav',
        'flac',
        'mp3',
        'ogg',
        'aiff',
        'm4a',
      ]);

      final bundle = StudioExportFileSaver.resolveNativeFilePickerFilter(
        '.tona,.vibe,.als,.zip',
        platform: TargetPlatform.windows,
      );
      expect(bundle.type, FileType.custom);
      expect(bundle.allowedExtensions, <String>['tona', 'vibe', 'als', 'zip']);
    });

    test('widens unregistered extensions and audio/* on Android and iOS', () {
      for (final mobile in <TargetPlatform>[
        TargetPlatform.android,
        TargetPlatform.iOS,
      ]) {
        final bundle = StudioExportFileSaver.resolveNativeFilePickerFilter(
          '.tona,.vibe,.als,.zip',
          platform: mobile,
        );
        expect(bundle.type, FileType.any);
        expect(bundle.allowedExtensions, isNull);

        final nam = StudioExportFileSaver.resolveNativeFilePickerFilter(
          '.nam,application/json',
          platform: mobile,
        );
        expect(nam.type, FileType.any);
        expect(nam.allowedExtensions, isNull);

        final audio = StudioExportFileSaver.resolveNativeFilePickerFilter(
          'audio/*,.wav,.flac,.mp3,.ogg,.aiff,.m4a',
          platform: mobile,
        );
        expect(audio.type, FileType.audio);
        expect(audio.allowedExtensions, isNull);

        final midi = StudioExportFileSaver.resolveNativeFilePickerFilter(
          '.mid,.midi,audio/midi',
          platform: mobile,
        );
        expect(midi.type, FileType.custom);
        expect(midi.allowedExtensions, <String>['mid', 'midi']);
      }
    });

    test('maps audio/* and */* wildcards appropriately', () {
      final audioOnly = StudioExportFileSaver.resolveNativeFilePickerFilter(
        'audio/*',
        platform: TargetPlatform.linux,
      );
      expect(audioOnly.type, FileType.audio);
      expect(audioOnly.allowedExtensions, isNull);

      final any = StudioExportFileSaver.resolveNativeFilePickerFilter(
        '*/*',
        platform: TargetPlatform.linux,
      );
      expect(any.type, FileType.any);
      expect(any.allowedExtensions, isNull);

      final empty = StudioExportFileSaver.resolveNativeFilePickerFilter(
        '',
        platform: TargetPlatform.linux,
      );
      expect(empty.type, FileType.any);
      expect(empty.allowedExtensions, isNull);
    });
  });

  group('Native OS file picker wiring', () {
    test(
      'pickFileWithMetadata invokes FilePicker.pickFile and reads bytes',
      () async {
        final payload = Uint8List.fromList(<int>[1, 2, 3, 4]);
        final fake = _FakeFilePickerPlatform(
          singleResult: _FakePlatformFile(name: 'crunch.nam', bytes: payload),
        );
        FilePickerPlatform.instance = fake;

        final picked = await StudioExportFileSaver.pickFileWithMetadata(
          accept: '.nam,application/json',
        );
        expect(fake.singleCalls, 1);
        expect(StudioExportFileSaver.lastPickerError, isNull);
        expect(picked, isNotNull);
        expect(picked!.name, 'crunch.nam');
        expect(picked.bytes, payload);
      },
    );

    test(
      'user cancel returns null without setting error or reading fallback',
      () async {
        final tmpDir = await io.Directory.systemTemp.createTemp('tona_pick_');
        addTearDown(() async => tmpDir.delete(recursive: true));
        final candidate = io.File('${tmpDir.path}/fallback.mid');
        await candidate.writeAsBytes(<int>[9, 9, 9]);

        final fake = _FakeFilePickerPlatform(singleResult: null);
        FilePickerPlatform.instance = fake;

        final picked = await StudioExportFileSaver.pickFileWithMetadata(
          accept: '.mid,.midi,audio/midi',
          candidateDesktopPaths: <String>[candidate.path],
        );
        expect(fake.singleCalls, 1);
        expect(picked, isNull);
        expect(StudioExportFileSaver.lastPickerError, isNull);
      },
    );

    test('PlatformException records lastPickerError for UI feedback', () async {
      final fake = _FakeFilePickerPlatform(
        platformError: PlatformException(
          code: 'read_failed',
          message: 'Permission denied',
        ),
      );
      FilePickerPlatform.instance = fake;

      final picked = await StudioExportFileSaver.pickFileWithMetadata(
        accept: '.wav',
      );
      expect(picked, isNull);
      expect(StudioExportFileSaver.lastPickerError, 'Permission denied');
    });

    test(
      'MissingPluginException falls back to candidateDesktopPaths',
      () async {
        final tmpDir = await io.Directory.systemTemp.createTemp('tona_pick_');
        addTearDown(() async => tmpDir.delete(recursive: true));
        final candidate = io.File('${tmpDir.path}/fallback.mid');
        await candidate.writeAsBytes(<int>[7, 8, 9]);

        final fake = _FakeFilePickerPlatform(throwMissingPlugin: true);
        FilePickerPlatform.instance = fake;

        final picked = await StudioExportFileSaver.pickFileWithMetadata(
          accept: '.mid,.midi,audio/midi',
          candidateDesktopPaths: <String>[candidate.path],
        );
        expect(fake.singleCalls, 1);
        expect(picked, isNotNull);
        expect(picked!.name, 'fallback.mid');
        expect(picked.bytes, Uint8List.fromList(<int>[7, 8, 9]));
      },
    );

    test(
      'pickMultipleOsAudioFiles invokes native FilePicker.pickFiles',
      () async {
        final fake = _FakeFilePickerPlatform(
          multiResult: <PlatformFile>[
            _FakePlatformFile(
              name: 'kick.wav',
              bytes: Uint8List.fromList(<int>[10, 20]),
            ),
            _FakePlatformFile(
              name: 'snare.flac',
              bytes: Uint8List.fromList(<int>[30, 40]),
            ),
          ],
        );
        FilePickerPlatform.instance = fake;

        final picked = await pickMultipleOsAudioFiles();
        expect(fake.multiCalls, 1);
        expect(picked.length, 2);
        expect(picked[0].fileName, 'kick.wav');
        expect(picked[0].bytes, Uint8List.fromList(<int>[10, 20]));
        expect(picked[1].fileName, 'snare.flac');
        expect(picked[1].bytes, Uint8List.fromList(<int>[30, 40]));
      },
    );

    test(
      'saveOrDownload uses native FilePicker.saveFile when no dir given',
      () async {
        final fake = _FakeFilePickerPlatform(
          saveResult: Uri.parse('file:///tmp/my_song.zip'),
        );
        FilePickerPlatform.instance = fake;

        final saved = await StudioExportFileSaver.saveOrDownload(
          filename: 'my_song.zip',
          bytes: <int>[1, 2, 3],
          mimeType: 'application/zip',
        );
        expect(fake.saveCalls, 1);
        expect(fake.lastSavedFileName, 'my_song.zip');
        expect(fake.lastSavedBytes, Uint8List.fromList(<int>[1, 2, 3]));
        expect(fake.lastSavedMimeType, 'application/zip');
        expect(saved, 'file:///tmp/my_song.zip');
      },
    );
  });
}
