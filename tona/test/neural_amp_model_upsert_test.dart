import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/features/studio/device_rack_controls.dart';

final class _FakeNamPlatformFile extends PlatformFile {
  _FakeNamPlatformFile({required this.name, required Uint8List bytes})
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

final class _FakeNamFilePickerPlatform extends FilePickerPlatform {
  _FakeNamFilePickerPlatform(this.result);

  final PlatformFile? result;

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
    return result;
  }
}

Uint8List _validNamBytes() {
  return Uint8List.fromList(
    utf8.encode(
      jsonEncode(<String, Object?>{
        'architecture': 'WaveNet',
        'config': <String, Object?>{'layers': 1},
        'weights': <double>[0.1, 0.2],
      }),
    ),
  );
}

Future<TonaStudioController> _createController() async {
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(
      explicitLibraryPath: '/nonexistent/stub.so',
      serverBaseUrl: 'http://127.0.0.1:1',
    ),
  );
  await controller.initialize(startTelemetryLoop: false);
  return controller;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late FilePickerPlatform previousPlatform;

  setUp(() {
    previousPlatform = FilePickerPlatform.instance;
    FilePickerPlatform.instance = _FakeNamFilePickerPlatform(
      _FakeNamPlatformFile(name: 'Plexi Drive.NAM', bytes: _validNamBytes()),
    );
  });

  tearDown(() {
    FilePickerPlatform.instance = previousPlatform;
  });

  group('pickAndAttachNeuralAmpModel source upsert', () {
    test(
      'replaces registered path: alias without duplicate positional arg',
      () async {
        final controller = await _createController();
        addTearDown(controller.dispose);
        controller.loadScript(
          'gtr = synth.saw()\n'
          '  .nam(path: "models/old.nam", drive: 4db)\n',
        );

        final relPath = await controller.pickAndAttachNeuralAmpModel('gtr');
        expect(relPath, 'models/plexi_drive.nam');
        expect(
          controller.sourceCode,
          'gtr = synth.saw()\n'
          '  .nam(path: "models/plexi_drive.nam", drive: 4db)\n',
        );
        expect(controller.lastStatusBanner, 'Loaded models/plexi_drive.nam');
      },
    );

    test(
      'handles nested parentheses and multi-line model: / model_path: / path:',
      () async {
        final controller = await _createController();
        addTearDown(controller.dispose);
        controller.loadScript(
          'gtr = synth.saw()\n'
          '  .nam(\n'
          '    drive: clamp(4, 0, 10),\n'
          '    // path: "models/commented.nam"\n'
          '    model_path: "models/old.nam",\n'
          '  )\n',
        );

        final relPath = await controller.pickAndAttachNeuralAmpModel('gtr');
        expect(relPath, 'models/plexi_drive.nam');
        expect(
          controller.sourceCode,
          'gtr = synth.saw()\n'
          '  .nam(\n'
          '    drive: clamp(4, 0, 10),\n'
          '    // path: "models/commented.nam"\n'
          '    model_path: "models/plexi_drive.nam",\n'
          '  )\n',
        );
        expect(controller.lastStatusBanner, 'Loaded models/plexi_drive.nam');
      },
    );

    test(
      'updates NeuralAmp(...) with nested parens before model: alias',
      () async {
        final controller = await _createController();
        addTearDown(controller.dispose);
        controller.loadScript(
          'amp = NeuralAmp(drive: max(1, 2), model: "models/old.nam")\n',
        );

        await controller.pickAndAttachNeuralAmpModel('amp');
        expect(
          controller.sourceCode,
          'amp = NeuralAmp(drive: max(1, 2), model: "models/plexi_drive.nam")\n',
        );
      },
    );

    test('updates positional, empty, and non-path .nam(...) calls', () async {
      final controller = await _createController();
      addTearDown(controller.dispose);

      controller.loadScript(
        'g1 = synth.saw().nam("models/old.nam", drive: 2db)\n',
      );
      await controller.pickAndAttachNeuralAmpModel('g1');
      expect(
        controller.sourceCode,
        'g1 = synth.saw().nam("models/plexi_drive.nam", drive: 2db)\n',
      );

      controller.loadScript('g2 = synth.saw().nam()\n');
      await controller.pickAndAttachNeuralAmpModel('g2');
      expect(
        controller.sourceCode,
        'g2 = synth.saw().nam("models/plexi_drive.nam")\n',
      );

      controller.loadScript('g3 = synth.saw().nam(drive: clamp(3, 0, 6))\n');
      await controller.pickAndAttachNeuralAmpModel('g3');
      expect(
        controller.sourceCode,
        'g3 = synth.saw().nam("models/plexi_drive.nam", drive: clamp(3, 0, 6))\n',
      );
    });

    test(
      'reports clear banner when no matching .nam(...) call is found',
      () async {
        final controller = await _createController();
        addTearDown(controller.dispose);
        controller.loadScript('bass = synth.sine()\n');

        final relPath = await controller.pickAndAttachNeuralAmpModel('bass');
        expect(relPath, 'models/plexi_drive.nam');
        expect(controller.sourceCode, 'bass = synth.sine()\n');
        expect(
          controller.lastStatusBanner,
          'Saved models/plexi_drive.nam (no .nam(...) call found for "bass")',
        );
      },
    );
  });

  group('formatDeviceParamLabel dBu casing', () {
    test('formats compound *_dbu parameter names with dBu symbol', () {
      expect(formatDeviceParamLabel('custom_dbu'), 'Custom dBu');
      expect(formatDeviceParamLabel('ref_level_dbu'), 'Ref Level dBu');
    });
  });
}
