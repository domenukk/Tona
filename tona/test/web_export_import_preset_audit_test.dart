import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_studio_controller.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/studio/preset_browser_dialog.dart';

void main() {
  group('Web export/import & device preset JSON audit (#4, #14, #16)', () {
    test('DevicePreset JSON round-trips single, BOM, envelope, and array', () {
      const preset = DevicePreset(
        name: 'Warm Tape Pad',
        deviceType: 'Reverb',
        args: 'mix: 0.42, decay: 2.8',
        category: 'User',
        description: 'Lush hall tail',
        isUser: true,
      );
      final encoded = utf8.decode(preset.toJsonBytes());
      final parsedSingle = DevicePreset.parseJsonList(
        '\u{FEFF}$encoded',
        fallbackDeviceType: 'Reverb',
      );
      expect(parsedSingle, hasLength(1));
      expect(parsedSingle.first.name, 'Warm Tape Pad');
      expect(parsedSingle.first.deviceType, 'Reverb');
      expect(parsedSingle.first.args, 'mix: 0.42, decay: 2.8');
      expect(parsedSingle.first.isUser, isTrue);

      final parsedEnvelope = DevicePreset.parseJsonList(
        jsonEncode(<String, Object?>{
          'presets': <Object?>[
            <String, Object?>{
              'name': 'Snappy Room',
              'device_type': 'Reverb',
              'args_code': 'mix: 0.18',
            },
          ],
        }),
        fallbackDeviceType: 'Fallback',
      );
      expect(parsedEnvelope, hasLength(1));
      expect(parsedEnvelope.first.name, 'Snappy Room');
      expect(parsedEnvelope.first.args, 'mix: 0.18');

      expect(
        () => DevicePreset.parseJsonList(
          '{"args":"mix: 0.5"}',
          fallbackDeviceType: 'Reverb',
        ),
        throwsFormatException,
      );
      expect(
        () => DevicePreset.parseJsonList(
          'not-json',
          fallbackDeviceType: 'Reverb',
        ),
        throwsFormatException,
      );
    });

    test('distinguishes binary .tona v3 bundles from plain-text scripts', () {
      expect(
        isBinaryTonaBundleBytes(<int>[0x54, 0x4F, 0x4E, 0x41, 0x03]),
        isTrue,
      );
      expect(
        isBinaryTonaBundleBytes(<int>[0x56, 0x49, 0x42, 0x45, 0x01]),
        isTrue,
      );
      expect(
        isBinaryTonaBundleBytes(<int>[0x28, 0xB5, 0x2F, 0xFD, 0x00]),
        isTrue,
      );
      final scriptBytes = utf8.encode(
        'bpm = 128\nsong {\n  lead = sine()\n}\n',
      );
      expect(isBinaryTonaBundleBytes(scriptBytes), isFalse);
      expect(tryDecodePlainTonaScript(scriptBytes), isNotNull);

      expect(
        tryDecodePlainTonaScript(<int>[0x54, 0x4F, 0x4E, 0x41, 0x03]),
        isNull,
      );
      expect(tryDecodePlainTonaScript(<int>[0xFF, 0xFE, 0x00, 0x01]), isNull);
      expect(tryDecodePlainTonaScript(utf8.encode('corrupt garbage')), isNull);
    });

    test('every built-in browser samplePath exists in web/samples/', () {
      final sampleItems = defaultBrowserCatalog
          .where((item) => item.samplePath != null)
          .toList(growable: false);
      expect(sampleItems.length, greaterThanOrEqualTo(6));
      for (final item in sampleItems) {
        final raw = item.samplePath!;
        const prefix = 'assets/samples/';
        expect(raw.startsWith(prefix), isTrue, reason: raw);
        final relName = raw.substring(prefix.length);
        final file = File('web/samples/$relName');
        expect(
          file.existsSync(),
          isTrue,
          reason: 'Missing bundled web sample: web/samples/$relName',
        );
      }
    });
  });
}
